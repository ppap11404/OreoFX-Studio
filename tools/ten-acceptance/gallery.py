# SPDX-License-Identifier: GPL-3.0-only
"""Reproduce Workbench 10 sample deliveries through the public MCP process.

Only the Python standard library is required. Files are created in a new,
non-shared workspace. No game executable or network connection is used.
"""
from __future__ import annotations

import argparse
import base64
import json
import subprocess
import time
import queue
import threading
from pathlib import Path

# Frames start at zero. Hold a press, its inverse and the late dissolve separately.
SCENES = {
    "Twin": (9, [2, 3, 5, 7, 9, 13, 20, 32]),
    "Naval": (14, [1, 5, 8, 14, 20, 28, 39, 55]),
    "Collapse": (24, [2, 6, 12, 19, 24, 31, 42, 63]),
    "Armor": (12, [0, 3, 7, 12, 20, 29, 38, 52]),
    "Tesla": (8, [0, 5, 8, 9, 13, 20, 21, 40]),
    "Chrono": (40, [7, 15, 22, 30, 40, 52, 64, 74]),
    "Mushroom": (23, [4, 9, 16, 23, 31, 41, 59, 79]),
    "Salvo": (34, [4, 10, 15, 20, 26, 34, 41, 53]),
    "Weapon": (30, [2, 7, 9, 14, 20, 26, 30, 42]),
}
MODELS = {"Twin", "Naval", "Collapse", "Tesla", "Chrono"}


def write(path, data):
    with path.open("x", encoding="utf-8") as f:
        json.dump(data, f, indent=1, ensure_ascii=False)


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


class Client:
    def __init__(self, exe, root):
        self.root, self.serial = root, 0
        self.transcript = (root / "rpc.jsonl").open("x", encoding="utf-8")
        self.err = (root / "server.log").open("xb")
        self.process = subprocess.Popen(
            [str(exe), "--stdio", "--root", str(root)],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=self.err)
        self.lines = queue.Queue()
        threading.Thread(target=self.read, daemon=True).start()

    def read(self):
        try:
            for line in self.process.stdout:
                self.lines.put(line)
        finally:
            self.lines.put(None)

    def request(self, method, params=None, notify=False):
        self.serial += 1
        msg = dict(jsonrpc="2.0", method=method)
        if params is not None:
            msg["params"] = params
        if not notify:
            msg["id"] = self.serial
        self.process.stdin.write(json.dumps(msg, separators=(",", ":")).encode() + b"\n")
        self.process.stdin.flush()
        if notify:
            return
        while True:
            try:
                line = self.lines.get(timeout=600)
            except queue.Empty as exc:
                raise TimeoutError(method + " did not respond in 600s") from exc
            check(line is not None, "Unexpected MCP EOF. See server.log")
            reply = json.loads(line)
            if "id" not in reply:
                continue
            check(reply["id"] == self.serial, f"Unexpected MCP reply to {method}")
            check("result" in reply, str(reply.get("error")))
            return reply["result"]

    def initialize(self):
        info = self.request("initialize", {
            "protocolVersion": "2025-06-18", "capabilities": {},
            "clientInfo": {"name": "workbench-gallery", "version": "10.1.0"}})
        self.request("notifications/initialized", notify=True)
        catalog = self.request("tools/list", {})
        names = [t["name"] for t in catalog["tools"]]
        check(len(names) == len(set(names)) and len(names) >= 168, "Need Workbench 10")
        check("weapon_export" in names and "field_bake" in names, "Need writable server")
        write(self.root / "server.json", dict(server=info["serverInfo"], tools=names))
        self.call("session_info")
        self.call("effect_info")
        meta = self.call("simulation_graph_get", vocabulary=True, compact=True)
        check(len(meta["behavior_presets"]) >= 13, "Missing behavior modules")

    def call(self, tool, image=None, **args):
        msg = dict(name=tool, arguments=args)
        if tool != "render_status":
            print(json.dumps(msg), file=self.transcript, flush=True)
        result = self.request("tools/call", msg)
        content = result.get("content", [])
        if result.get("isError"):
            raise RuntimeError(f"{tool} {args} " + str(content)[:720])
        if image is not None:
            pictures = [item for item in content if item["type"] == "image"]
            check(len(pictures) == 1, f"{tool} did not return a single image")
            data = base64.b64decode(pictures[0]["data"], validate=True)
            check(data[:8] == b"\x89PNG\r\n\x1a\n", f"{tool} returned unexpected format")
            with (self.root / image).open("xb") as out:
                out.write(data)
        return result["structuredContent"]

    def export(self, tool, **args):
        state = self.call(tool, **args)
        deadline = time.monotonic() + 3600
        job = state["job"]
        while state["state"] == "running":
            if time.monotonic() > deadline:
                self.call("render_cancel", job=job)
                raise TimeoutError(f"Export exceeded one hour: {tool}")
            time.sleep(.12)
            state = self.call("render_status", job=job)
            check(job == state["job"], "Render job changed")
        check(state["state"] == "completed", str(state)[:780])
        check(not state.get("clipped"), f"Clipping reported on {args['path']}")
        check(not state.get("render_audit", {}).get("degraded"), f"Degraded render {state}")
        check(not state.get("result", {}).get("degraded"), f"Degraded render {state}")
        return state

    def __enter__(self):
        return self

    def __exit__(self, *_):
        try:
            self.process.stdin.close()
            self.process.wait(10)
        except (subprocess.TimeoutExpired, BrokenPipeError):
            self.process.terminate()
            self.process.wait(10)
        finally:
            self.err.close()
            self.transcript.close()


def validate(client, label, path, count, fps, faces=1, fade=True):
    expected = dict(frames=count, width=512, height=512, fps=fps)
    if faces > 1:
        expected["directions"] = faces
    result = client.call("export_validate", path=path, expected=expected, expect_fade=fade)
    write(client.root / "Reports" / (label + ".decode.json"), result)
    check(result["valid"], f"Invalid export {path}: {result.get('issues')}")


def clip(client, label, count, fps):
    path = f"Export/{label}.png"
    state = client.export("render_animation", path=path, size=512, format="apng")
    write(client.root / "Reports" / (label + ".render.json"), state)
    validate(client, label, path, count, fps)


def scene(client, tag, full=False, parts=False):
    start = time.monotonic()
    hero, frames = SCENES[tag]
    print(f"{tag}: opening Ten{tag}", flush=True)
    client.call("project_create", example="Ten" + tag)
    project = client.call("project_get", compact=True)["project"]
    n, fps = project["frames"], project["fps"]
    root = client.root
    report = {"project": project}

    def capture(tool, **kw):
        result = client.call(tool, **kw)
        report[tool] = result
        return result

    capture("simulation_graph_get", compact=True)
    capture("weapon_inspect")
    capture("module_compile", sample=hero)
    bank = capture("field_info")
    check(not bank.get("stale_channels"), f"{tag}: stale channels")
    interval = dict(first=0, last=n-1)
    valid = capture("simulation_validate", **interval)
    check(valid["valid"] and valid["sampled_peak_live"] > 0, f"{tag}: invalid simulation")
    check(valid["sampled_drops"] == 0 and valid["sampled_fallback_frames"] == 0,
          f"{tag}: resource budget reached")
    capture("performance_profile", **interval)
    capture("event_trace", **interval, limit=48)
    first = capture("particle_inspect", frame=hero, limit=2)
    if first["particles"]:
        capture("particle_trace", id=first["particles"][0]["id"], **interval)
    capture("render_passes", image=f"Proof/{tag}-motion.png", frame=hero,
            width=320, **{"pass": "velocity"})
    if tag in MODELS:
        capture("stage_info", frame=hero)
        capture("scene_pass", image=f"Proof/{tag}-depth.png", frame=hero,
                width=320, **{"pass": "depth"})
    if tag == "Mushroom":
        capture("field_slice", image=f"Proof/{tag}-heat.png", frame=31,
                source="gas", channel="temperature", size=320)
    if tag == "Twin":
        capture("preview_directions", image="Proof/Twin-angles.png",
                directions=8, frame=hero, width=192, background=[31, 35, 43])
    capture("preview_sheet", image=f"Proof/{tag}.png", width=256, frames=frames,
            columns=4, background=[31, 35, 43])
    client.call("project_save", path=tag + ".json")
    if full:
        capture("analyze_quality", stride=1, width=192, expect_fade=True)
        capture("effect_phases", image=f"Proof/{tag}-phases.png", samples=n,
                width=192, game_px=128, sheet=True)
        capture("sprite_optimize", image=f"Proof/{tag}-indexed.png", pixels=128,
                indexed=True, diffusion=30, frames=frames[2:6], audit=True,
                dry_run=True, preview=True)
    write(root / "Reports" / f"{tag}.json", report)
    if full:
        clip(client, tag, n, fps)
        if tag in MODELS:
            client.call("stage_update", output="effects")
            client.call("project_save", path=f"{tag}FX.json")
            clip(client, tag + "FX", n, fps)
    if parts and tag == "Weapon":
        parts_dir = "WeaponParts"
        result = client.export("weapon_export", path=parts_dir, size=512, format="apng")
        write(root / "Reports" / "components.json", result)
        manifest = result["result"]
        check(not manifest["empty_components"] and not manifest["clipped"], str(manifest))
        for entry in manifest["components"]:
            validate(client, "part-" + entry["name"], parts_dir + "/" + entry["path"],
                     n, fps, fade=False)
    print(f"{tag}: {n} frames, {valid['sampled_peak_live']} peak particles, "
          f"{time.monotonic()-start:.1f}s", flush=True)


def directions(client, tag, faces):
    print(f"{tag}: exporting {faces} directions", flush=True)
    client.call("project_open", path=tag + ".json")
    project = client.call("project_get", compact=True)["project"]
    label = f"{tag}_{faces}"
    result = client.export("render_directions", path=label, size=512,
                           format="apng", directions=faces, first=0, last=project["frames"]-1)
    write(client.root / "Reports" / f"{label}.render.json", result)
    validate(client, label, label, project["frames"], project["fps"], faces)
    print(f"{label}: decoded all directions", flush=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("exe", type=Path)
    ap.add_argument("directory", type=Path, help="new workspace directory")
    ap.add_argument("--scenes", nargs="+", choices=SCENES, default=list(SCENES))
    ap.add_argument("--full", action="store_true", help="render APNG and run game-size checks")
    ap.add_argument("--parts", action="store_true", help="render all Weapon components")
    ap.add_argument("--angles", type=int, choices=[8, 16, 32], nargs="+")
    opt = ap.parse_args()
    exe, root = opt.exe.resolve(strict=True), opt.directory.resolve()
    if opt.angles:
        check("Twin" in opt.scenes and opt.full, "Angles require --full with Twin")
    root.mkdir(parents=True)
    for sub in ("Proof", "Export", "Reports"):
        (root / sub).mkdir()
    with Client(exe, root) as client:
        client.initialize()
        for tag in opt.scenes:
            scene(client, tag, opt.full, opt.parts)
        if opt.angles:
            for faces in dict.fromkeys(opt.angles):
                directions(client, "Twin", faces)
            directions(client, "TwinFX", 8)
    print("PASS:", root, flush=True)


if __name__ == "__main__":
    main()
