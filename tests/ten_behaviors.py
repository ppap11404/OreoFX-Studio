# SPDX-License-Identifier: GPL-3.0-only
"""End-to-end tests and editable example builder for the v10 behavior library.

Use an already-built standalone OreoFX-MCP executable. The test uses the
public CLI in an isolated workspace, never starts a game or changes settings.
"""
import argparse
import json
import math
import shutil
import struct
import subprocess
import tempfile
import zlib
from pathlib import Path

TEN = Path(__file__).resolve().parents[1] / "examples" / "Ten"
LIB = TEN / "Behaviors"
NAMES = (
    "magnetic_capture", "burning_debris", "evaporating_drops", "molten_metal",
    "ground_shock", "surface_current", "smoke_discharge", "region_trigger",
    "thermal_trigger", "water_crossing",
)


def step(tool, **args):
    return {"name": tool, "arguments": args}


def use(module):
    return [{"op": "call", "module": module}]


def uniform(channel, keys):
    return step("field_write", channel=channel, shape="uniform", grid=8, hold=True,
                keys=[{"frame": f, "value": [v]} for f, v in keys])


def child(event, color, **edits):
    return {"name": event + "_fx", "on": event, "source": "source",
            "color": color, "size": 0.015, "life": 7, "speed": 0.018,
            "renderers": [{"kind": "sprite", "fade_out": 0.85}], **edits}


def example(name):
    """Return a patch, any field setup and the inspection / last frame."""
    blue, amber = [0.11, 0.54, 1.85, 1], [2.1, 0.68, 0.15, 1]
    haze = [{"kind": "volume", "fade_out": 0.85, "material": {"softness": 0.72}}]
    streak = [{"kind": "ribbon", "taper": 0.42, "end_width": 0.08,
               "material": {"glow": 0.55, "blend": "add"}}, {"kind": "sprite"}]
    sensor = {"name": "source", "life": 48, "size": 0.018}
    emitters = [sensor]
    patch = {"emitters": emitters}
    fields = []
    if name == "magnetic_capture":
        sensor.update(count=18, shape="ring", position=[0, -0.24, 0], radius=0.24,
                      color=blue, trail=7, renderers=streak,
                      update=use(name), after=use("magnetic_hold"))
        patch["system_update"] = [{"op": "set", "target": "system.mag_center.x",
                                   "value": 0.68, "when": "frame == 20"}]
        emitters.append(child("mag_capture", [0.7, 0.9, 1.5, 1]))
        picture, last = 5, 22
    elif name == "burning_debris":
        sensor.update(count=12, shape="ring", position=[0, -0.04, 0], radius=0.12,
                      speed=0.012, velocity=[0, 0.022, 0], gravity=[0, -0.0016, 0],
                      spin=[0.09, 0.06, 0.014], trail=8, update=use(name),
                      color=amber, collision=use("burning_impact"),
                      renderers=[{"kind": "mesh", "primitive": "shard", "scale": 1.7},
                                 {"kind": "ribbon", "scale": 0.6, "taper": 0.6}])
        emitters.extend([child("burn_spark", amber, size=0.007, count=2),
                         child("burn_smoke", [0.21, 0.19, 0.15, 0.65], speed=0.004,
                               velocity=[0, 0.008, 0], size=0.044, renderers=haze)])
        picture, last = 10, 36
    elif name == "evaporating_drops":
        fields.append(uniform("temperature", [(0, 1)]))
        sensor.update(count=12, shape="ring", radius=0.14, color=blue,
                      size=0.026, position=[0, -0.18, 0], update=use(name))
        emitters.append(child("drop_steam", [0.68, 0.84, 0.93, 0.72], count=3,
                              size=0.046, speed=0.018, spread=40, renderers=haze))
        picture, last = 9, 13
    elif name == "molten_metal":
        fields.append(uniform("temperature", [(0, 1), (7, 1), (8, 0)]))
        sensor.update(count=18, shape="ring", radius=0.15, position=[0, 0.08, 0],
                      spin=[0.08, 0.14, 0], size=0.035, update=use(name),
                      renderers=[{"kind": "mesh", "primitive": "rock",
                                  "material": {"illuminate": 0.62, "roughness": 0.35}}])
        emitters.append(child("metal_freeze", amber, size=0.008))
        picture, last = 7, 17
    elif name == "ground_shock":
        sensor.update(position=[0, -0.36, 0], count=72, spawn=use(name), after=use(name),
                      color=[0.75, 0.86, 0.95, 1], life=22, renderers=haze)
        emitters.append(child("shock_lift", [0.81, 0.9, 1, 0.75], speed=0.028,
                              spread=42, size=0.036, life=10, renderers=haze))
        picture, last = 7, 19
    elif name == "surface_current":
        patch["colliders"] = [{"shape": "plane", "center": [0, -0.22, 0],
                               "velocity": [0, 0.002, 0]}]
        fields.append(step("field_bake", source="colliders", grid=9, first=0, last=12,
                           step=3, hold=True, channels=["normal", "velocity", "distance"]))
        sensor.update(count=12, position=[0, -0.17, 0], shape="ring", radius=0.055,
                      speed=0.02, size=0.006, trail=10, spawn=use(name), after=use(name),
                      renderers=streak)
        emitters.append(child("arc_branch", blue, size=0.006, count=2, trail=5,
                              speed=0.027, renderers=streak))
        picture, last = 9, 12
    elif name == "smoke_discharge":
        fields.append(uniform("density", [(0, 0), (2, 0), (3, 1), (14, 1), (15, 0)]))
        sensor.update(count=16, visible=False, shape="sphere", radius=0.17,
                      position=[0, -0.12, 0], after=use(name))
        emitters.append({"name": "cloud", "shape": "sphere", "radius": 0.1, "count": 12,
                         "position": [0, -0.12, 0], "color": [0.14, 0.15, 0.21, 0.28],
                         "size": 0.14, "renderers": haze})
        emitters.append(child("smoke_flash", blue, size=0.0045, inherit_attributes=True,
                              speed=0, life=3, renderers=[{
                                  "kind": "beam", "target_attr": "smoke_tip", "segments": 28,
                                  "jitter": 0.017, "branches": 3, "fade_out": 0.78,
                                  "material": {"blend": "add", "glow": 1.35, "emission": 1.8}
                              }]))
        picture, last = 7, 20
    elif name == "region_trigger":
        sensor.update(count=2, position=[-0.26, -0.28, 0],
                      velocities=[[0.055, 0, 0], [0.52, 0, 0]],
                      spawn=use("region_prime") + [{"op": "set", "target": "life",
                                                    "value": 2, "when": "index == 1"}],
                      after=use(name), trail=7, renderers=streak, color=blue)
        emitters.extend([child("zone_enter", amber, count=16), child("zone_leave", blue, count=16)])
        picture, last = 5, 10
    elif name == "thermal_trigger":
        fields.append(uniform("temperature", list(enumerate(
            [0.1, 0.8, 0.65, 0.71, 0.49, 0.43, 0.63, 0.85, 0.79, 0.2]))))
        sensor.update(visible=False, update=use(name))
        emitters.extend([child("thermal_high", amber, count=24, speed=0.04),
                         child("thermal_low", blue, count=24, speed=0.04)])
        picture, last = 8, 11
    elif name == "water_crossing":
        sensor.update(position=[0, -0.25, 0], velocity=[0, -0.04, 0], color=blue,
                      spawn=use(name), after=use(name), trail=5, renderers=streak,
                      update=[{"op": "set", "target": "velocity.y", "value": 0.04,
                               "when": "age == 5"}])
        emitters.extend([child("water_enter", blue, count=24, speed=0.043, spread=65),
                         child("water_exit", [0.65, 0.91, 1, 1], count=14, spread=45)])
        picture, last = 7, 9
    else:
        raise ValueError(name)
    return patch, fields, picture, last


def require(ok, *message):
    if not ok:
        raise AssertionError(" ".join(str(m) for m in message))


def near(a, b, tolerance=0.0001):
    require(math.isclose(a, b, abs_tol=tolerance), a, "!=", b)


def load(name):
    return json.loads((LIB / (name + ".json")).read_text(encoding="utf-8-sig"))


def cli(exe, root, label, steps):
    file = root / (label + ".steps.json")
    file.write_text(json.dumps(steps, ensure_ascii=False, indent=2), encoding="utf-8")
    result = subprocess.run([str(exe), "--batch", file.name, "--root", str(root)],
                            capture_output=True, timeout=90, cwd=root)
    require(result.returncode == 0, label, result.stderr.decode("utf-8", "replace")[:1500])
    report = json.loads(result.stdout)
    require(len(report) == len(steps), label, "partial CLI response")
    (root / (label + ".report.json")).write_bytes(result.stdout)
    return report


def alpha_pixels(file):
    """Check actual RGBA pixel coverage without third-party imaging packages."""
    raw = file.read_bytes()
    require(raw.startswith(b"\x89PNG\r\n\x1a\n"), file, "not PNG")
    pos, data = 8, bytearray()
    while pos + 12 <= len(raw):
        n, kind = struct.unpack_from(">I4s", raw, pos)
        block = raw[pos+8:pos+8+n]
        pos += 12+n
        if kind == b"IHDR":
            width, height, depth, fmt, _, _, interlace = struct.unpack(">IIBBBBB", block)
            require((width, height, depth, fmt, interlace) == (192, 192, 8, 6, 0),
                    file, "unexpected PNG format")
        if kind == b"IDAT":
            data.extend(block)
    decompressed = zlib.decompress(data)
    require(len(decompressed) == height*(1+width*4), file, "incomplete RGBA")
    previous = [0] * width
    visible = 0
    # The same color lane in the previous pixel predicts each alpha byte.
    for y in range(height):
        offset = y * (1 + width*4)
        mode = decompressed[offset]
        row = []
        for x in range(width):
            a = row[x-1] if x else 0
            b = previous[x]
            c = previous[x-1] if x else 0
            p = a+b-c
            paeth = min((a, b, c), key=lambda predictor: abs(p-predictor))
            predictor = (0, a, b, (a+b)//2, paeth)[mode]
            alpha = (decompressed[offset+4*x+4] + predictor) & 255
            visible += alpha > 8
            row.append(alpha)
        previous = row
    require(visible >= 5, file, "no visible particle pixels")
    return visible


def demo(exe, root, name, source, gpu):
    patch, fields, picture, last = example(name)
    base = {"backend": "cpu", "seed": 713}
    library = load(name)
    path = name + ".json"
    label = source + "-" + name
    args = {"preset": name} if source == "preset" else {"path": path}
    zoom, offset = {
        "magnetic_capture": (2.8, -0.57), "burning_debris": (1.6, 0.13),
        "evaporating_drops": (3.4, -0.4), "molten_metal": (3.5, 0.12),
        "ground_shock": (1.8, -0.55), "surface_current": (1.55, -0.28),
        "smoke_discharge": (2.8, -0.29), "region_trigger": (1.45, -0.35),
        "thermal_trigger": (2.6, 0), "water_crossing": (2.3, -0.64),
    }[name]
    steps = [
        step("project_create", preset=0),
        step("timeline_set", frames=last+1, first=0, last=last, size=256),
        step("parameter_set", values={"zoom": zoom, "offset": offset}),
        step("simulation_graph_set", system=base, particles_only=True),
        step("module_load", **args),
        step("simulation_patch", values=patch),
        *fields,
    ]
    cursor = len(steps)
    steps.extend([
        step("module_compile", sample=picture),
        step("simulation_graph_get", compact=False),
        step("particle_trace", id=1, last=last),
        step("event_trace", emitter="source", last=last, limit=2048),
        step("particle_inspect", frame=picture, limit=512),
        step("simulation_validate", last=last),
    ])
    if source == "preset":
        steps.append(step("project_save", path=name + ".project.json"))
        steps.append({**step("render_passes", width=192, frame=picture), "out": name + ".png"})
    if gpu:
        other = {**base, **patch, "backend": "gpu", "attributes": library["attributes"],
                 "modules": library["modules"],
                 "parameters": {**library["parameters"], **patch.get("parameters", {})}}
        steps.append(step("simulation_compare", other=other, last=last, tolerance=0.0001))
    result = cli(exe, root, label, steps)
    compiled, graph, trace, events, snapshot, validation = result[cursor:cursor+6]
    require(compiled["valid"] and compiled["sample"]["live"] > 0, name, "cannot sample")
    require(validation["valid"] and not validation["warning_frames"], name,
            validation["issues"], validation["warning_frames"])
    require(not events["truncated"] and not trace["truncated"], name, "increase test limits")
    for key in ("modules", "attributes", "parameters"):
        require(graph["system"][key] == library[key], name, "declaration mismatch", key)
    if gpu:
        require(result[-1]["same"], name, "CPU/GPU disagreement",
                [r for r in result[-1]["frames"] if not r["same"]][:2])
    if source == "preset":
        pixels = alpha_pixels(root / (name + ".png"))
        print(f"{name:20s}  frame {picture:2d}  {pixels:4d} visible pixels")
    return trace["trace"], events["events"], snapshot["particles"]


def verify(name, trace, events, live):
    def frames(kind, particle=None):
        return [e["frame"] for e in events if e["event"] == kind and
                (particle is None or e["id"] == particle)]

    def attr(key, index):
        return trace[index]["attributes"][key]

    if name == "magnetic_capture":
        require(frames("mag_capture") == [8]*18 and frames("mag_release") == [20]*18, name)
        require(attr("mag_locked", 19) and not attr("mag_locked", 20), name)
        near(math.dist(trace[12]["position"], [0, -0.24, 0]), 0)
        near(trace[12]["speed"], 0)
    elif name == "burning_debris":
        require(frames("burn_smoke") and frames("burn_spark"), name)
        require(all(len(frames("burn_out", i)) == 1 for i in range(1, 13)), name)
        require(attr("burn_lit", 10) and not attr("burn_lit", -1), name)
        require(trace[1]["color"][0] > 2 and trace[-1]["color"][0] < 0.2, name)
        near(attr("burn_heat", -1), 0)
    elif name == "evaporating_drops":
        require(frames("drop_steam") == [7]*12 and frames("death") == [7]*12, name)
        require(all(b["size"] < a["size"] for a, b in zip(trace, trace[1:])), name)
        for q in trace[1:]:
            near((q["size"]/0.026)**2, q["attributes"]["drop_mass"])
        require(len(live) == 36 and {q["parent"] for q in live} == set(range(1, 13)), name)
    elif name == "molten_metal":
        require(frames("metal_melt") == [5]*18 and frames("metal_freeze") == [12]*18, name)
        require(attr("metal_liquid", 7) and not attr("metal_liquid", 13), name)
        require(trace[7]["position"][1] < trace[1]["position"][1], name)
        require(trace[7]["color"][0] > 3 and trace[16]["color"][0] < 0.3, name)
    elif name == "ground_shock":
        require(frames("shock_lift") == [1]*72, name)
        radii = [q["attributes"]["shock_radius"] for q in trace]
        increments = [b-a for a, b in zip(radii, radii[1:])]
        require(all(0 < b < a for a, b in zip(increments, increments[1:])), name)
        near(trace[-1]["position"][1], -0.36)
        require(trace[5]["position"][1] > -0.33 and trace[-1]["color"][3] < 0.05, name)
        require(len({tuple(q["attributes"]["shock_axis"]) for q in live if q["emitter"] == "source"}) == 72, name)
    elif name == "surface_current":
        require(frames("arc_branch"), name)
        for q in trace:
            near(q["position"][1], -0.22+q["frame"]*0.002+0.008)
            near(math.dist(q["velocity"], q["attributes"]["arc_flow"]), 0.036)
            near(q["attributes"]["arc_normal"][1], 1)
        near(trace[-1]["velocity"][1], 0.002)
    elif name == "smoke_discharge":
        flashes = [e for e in events if e["event"] == "smoke_flash"]
        require(len(flashes) >= 4 and len({e["frame"] for e in flashes}) > 1, name)
        for e in flashes:
            require(5 <= e["frame"] <= 14 and e["attributes"]["smoke_density"] > 0.16, name)
            require(0.0839 <= math.dist(e["position"], e["attributes"]["smoke_tip"]) <= 0.1401, name)
        for i in range(1, 17):
            times = frames("smoke_flash", i)
            require(all(b-a >= 4 for a, b in zip(times, times[1:])), name, "cooldown")
        bolts = [q for q in live if q["emitter"] == "smoke_flash_fx"]
        require(bolts, name, "no beam in preview")
        for bolt in bolts:
            require(any(e["id"] == bolt["parent"] and
                        e["attributes"]["smoke_tip"] == bolt["attributes"]["smoke_tip"]
                        for e in flashes), name, "lost endpoint")
    elif name == "region_trigger":
        require(frames("zone_enter", 1) == [3] and frames("zone_leave", 1) == [8], name)
        require(frames("zone_enter", 2) == [1] and frames("zone_leave", 2) == [1], name, "fast pass")
        require(attr("zone_inside", 5) and not attr("zone_inside", 8), name)
    elif name == "thermal_trigger":
        require(frames("thermal_high") == [1, 7] and frames("thermal_low") == [5, 9], name)
        require(attr("thermal_hot", 4) and not attr("thermal_hot", 6), name, "hysteresis")
    elif name == "water_crossing":
        require(frames("water_enter") == [3] and frames("water_exit") == [6], name)
        require(attr("water_wet", 5) and not attr("water_wet", 6), name)
    else:
        raise ValueError(name)


def marker_test(exe, root):
    shutil.copyfile(TEN / "Models" / "Ardent.glb", root / "probe.glb")
    sensor = {"name": "sensor", "life": 10, "visible": False,
              "marker": "probe/model", "follow": True,
              "spawn": use("region_prime"), "after": use("region_trigger")}
    light = child("zone_enter", [1.4, 0.6, 0.25, 1], count=12, speed=0.04, source="sensor")
    steps = [
        step("project_create", preset=0),
        step("scene_object", id="probe", path="probe.glb", role="model", keys={
            "0": {"translation": [-0.24, 0, 0]}, "8": {"translation": [0.24, 0, 0]}}),
        step("simulation_graph_set", system={}, particles_only=True),
        step("module_load", preset="region_trigger"),
        step("simulation_patch", values={"parameters": {"zone_sphere": [0, 0, 0, 0.14]},
                                         "emitters": [sensor, light]}),
        step("stage_info", frame=3),
        step("particle_trace", id=1, last=8),
        step("event_trace", emitter="sensor", last=8),
        step("project_save", path="moving_sensor.project.json"),
    ]
    info, trace, events = cli(exe, root, "moving_sensor", steps)[5:8]
    near(math.dist(info["pose"]["markers"]["probe/model"]["fx"], trace["trace"][3]["position"]), 0)
    observed = [(e["event"], e["frame"]) for e in events["events"] if e["event"] != "birth"]
    require(observed == [("zone_enter", 3), ("zone_leave", 6)], "moving marker", observed)


def contact_tests(exe, root):
    water = [{"shape": "water", "center": [0, -0.36, 0]}]
    ember = {"name": "hot", "collide": True, "position": [0, -0.27, 0],
             "velocity": [0, -0.05, 0], "bounce": 0, "update": use("burning_debris"),
             "collision": use("burning_impact")}
    rising = {"name": "bubble", "position": [0, -0.44, 0], "velocity": [0, 0.03, 0],
              "spawn": use("water_field_crossing"), "after": use("water_field_crossing")}
    steps = [
        step("project_create", preset=0),
        step("simulation_graph_set", particles_only=True, system={"colliders": water}),
        step("module_load", preset="burning_debris"),
        step("module_load", preset="water_crossing"),
        step("simulation_patch", values={"emitters": [ember, rising]}),
        step("field_bake", source="colliders", grid=12, first=0, last=1,
             hold=True, channels=["distance"]),
        step("event_trace", last=6),
        step("particle_inspect", frame=5),
    ]
    log, state = cli(exe, root, "water_contacts", steps)[-2:]
    events = [(e["event"], e["frame"]) for e in log["events"]]
    require(("water", 2) in events and ("burn_out", 2) in events, "extinguish", events)
    require(("water_exit", 3) in events and not any(k == "water_enter" for k, _ in events),
            "submerged birth", events)
    require(not state["particles"][0]["attributes"]["burn_lit"], "wet ember is still burning")


def merged_test(exe, root):
    steps = [step("project_create", preset=0), step("simulation_graph_get", vocabulary=True, compact=True)]
    for name in NAMES:
        steps.extend([step("module_load", path=name+".json"), step("module_load", preset=name)])
    steps.extend([step("module_compile"), step("behavior_save", names=["region_trigger"],
                                              path="region_closure.json")])
    reports = cli(exe, root, "all_libraries", steps)
    require(set(NAMES) <= set(reports[1]["behavior_presets"]), "missing menu entries")
    for key in ("modules", "attributes", "parameters"):
        all_names = [n for name in NAMES for n in load(name)[key]]
        require(len(all_names) == len(set(all_names)), "duplicate declaration", key)
        require(set(reports[-2][key]) == set(all_names), "missing definitions", key)
    require(set(reports[-1]["names"]) == set(load("region_trigger")["modules"]), "incomplete closure")


def run(exe, root, gpu):
    for name in NAMES:
        shutil.copyfile(LIB / (name+".json"), root / (name+".json"))
    merged_test(exe, root)
    for name in NAMES:
        from_file = demo(exe, root, name, "path", False)
        from_preset = demo(exe, root, name, "preset", gpu)
        require(from_file == from_preset, name, "file and preset disagree")
        verify(name, *from_preset)
    marker_test(exe, root)
    contact_tests(exe, root)
    print("PASS. Ten standalone libraries, merged module set, moving marker and water contacts.")
    if gpu:
        print("All ten example trajectories and events agree with strict GPU at tolerance 1e-4.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, required=True, help="Path to OreoFX-MCP")
    parser.add_argument("--gpu", action="store_true", help="Also require strict GPU parity")
    parser.add_argument("--out", type=Path, help="Keep projects, scripts, reports and PNGs in a new subdirectory")
    args = parser.parse_args()
    exe = args.exe.resolve(strict=True)
    if args.out:
        args.out.mkdir(parents=True, exist_ok=True)
        root = Path(tempfile.mkdtemp(prefix="behaviors-", dir=args.out.resolve()))
        print("Workspace", root)
        run(exe, root, args.gpu)
    else:
        with tempfile.TemporaryDirectory(prefix="oreofx-behaviors-") as directory:
            run(exe, Path(directory), args.gpu)


if __name__ == "__main__":
    main()
