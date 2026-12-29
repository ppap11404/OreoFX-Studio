# SPDX-License-Identifier: GPL-3.0-only
"""Verify a full gallery.py run and create a seekable offline review page.

No third party libraries. Uses the unmodified, independently compressed full
frames written by the native RGBA APNG exporter. No recompression, network
server, game, browser extension or file:// fetch access is needed.
"""
import argparse
import base64
import hashlib
import json
import math
import re
import struct
import zlib
from pathlib import Path

from gallery import SCENES, MODELS, check

LABELS = {
    "Twin": ("双炮交替", "两门炮独立后坐，观察抛壳、烟气脱离与固定世界光。"),
    "Naval": ("舰侧水爆", "破水后水柱向外翻卷，蒸汽、碎片和回落水滴分开衰减。"),
    "Collapse": ("雷达塔坍塌", "从塔座到天线分段失效，沿断面检查飞散和落地扬尘。"),
    "Armor": ("燃烧装甲", "追踪炽热碎片向气体注入热量、碰地和逐渐冷却。"),
    "Tesla": ("特斯拉电弧", "定格第 8、9 帧，看同一路径白闪转黑，再看电弧绕过塔身。"),
    "Chrono": ("超时空传送", "能量环聚合，载具由下至上重构。对照显形边缘和光丝遮挡。"),
    "Mushroom": ("电暴蘑菇云", "留意环状热源上卷、伞盖放电，以及尾段由浓烟转为薄雾。"),
    "Salvo": ("导弹齐射", "多枚导弹错帧点火，在第一枚命中后对照其余尾迹。"),
    "Weapon": ("蓄能炮", "分件共享原始时间轴。查看蓄能、闪光、弹道、触地爆燃与余烟。"),
}
PARTS = dict(charge="蓄能", fire="炮焰", flash="闪光", impact="命中",
             round="弹丸", shell="抛壳", smoke="残烟", sparks="火星", trail="尾迹")
SIGNATURE = b"\x89PNG\r\n\x1a\n"


def chunk(kind, data):
    return (struct.pack(">I", len(data)) + kind + data
            + struct.pack(">I", zlib.crc32(kind + data)))


def unpack(blob, frames, fps, side=512):
    check(blob.startswith(SIGNATURE), "Missing PNG signature")
    pos, seq, result, image = 8, 0, [], []
    header = None
    count = end = False
    while pos < len(blob):
        length, kind = struct.unpack_from(">I4s", blob, pos)
        pos += 8
        data = blob[pos:pos + length]
        expected = struct.unpack_from(">I", blob, pos + length)[0]
        check(zlib.crc32(kind + data) == expected and not end, "Bad PNG chunk or trailing data")
        pos += length + 4
        if kind == b"IHDR":
            check(header is None and struct.unpack(">IIBBBBB", data) ==
                  (side, side, 8, 6, 0, 0, 0), f"Expected native {side} px RGBA")
            header = SIGNATURE + chunk(kind, data)
        elif kind == b"acTL":
            check(not count and struct.unpack(">II", data)[0] == frames, "Wrong APNG length")
            count = True
        elif kind in (b"fcTL", b"fdAT"):
            check(count and struct.unpack_from(">I", data)[0] == seq, "APNG sequence gap")
            seq += 1
            if kind == b"fdAT":
                check(len(result) > 0 and image, "Out of order fdAT")
                image.append(chunk(b"IDAT", data[4:]))
        if kind in (b"fcTL", b"IEND"):
            if image:
                check(len(image) > 1, "Missing frame payload")
                result.append(base64.b64encode(b"".join(image) + chunk(b"IEND", b"")).decode("ascii"))
            if kind == b"IEND":
                end = True
            else:
                w, h, x, y, num, den, discard, blend = struct.unpack_from(">IIIIHHBB", data, 4)
                check((w, h, x, y, discard, blend) == (side, side, 0, 0, 0, 0)
                      and num > 0 and math.isclose((den or 100) / num, fps), "Non-native APNG timing")
                image = [header]
        elif kind == b"IDAT":
            check(image and not result, "Out of order IDAT")
            image.append(chunk(kind, data))
    check(end and count and len(result) == frames, "Incomplete APNG")
    return result


def render(root, with_game, scaled=False):
    def read(p):
        return json.loads((root / p).read_bytes())

    def safe(p):
        check(isinstance(p, str) and re.fullmatch(r"[A-Za-z0-9_./-]+", p)
              and ".." not in p and (root / p).resolve(strict=True).is_relative_to(root),
              f"Invalid local gallery path {p}")
        return p

    server = read("server.json")
    stats = dict(clips=0, frames=0, primary=0, views=0, captures=0, warnings=[])
    side, game_pixels = 512, None
    rows = {}
    scenes = SCENES
    variants = [(8, "angle"), (16, "angle"), (32, "angle"), (8, "isolate")]
    if scaled:
        manifest = read("clips.json")
        game_pixels = manifest["pixels"]
        check(game_pixels in (128, 192, 256) and manifest["divisor"] == 2, "Bad PictureSize")
        side = 2 * game_pixels
        for row in manifest["clips"]:
            path = safe(row["file"])
            check(path not in rows and row["size"] == side and
                  row["picture_size"] == [game_pixels] * 2, f"Bad clip metadata {path}")
            rows[path] = row
        scenes = {k: v for k, v in SCENES.items() if f"Export/{k}.png" in rows}
        check(scenes, "No game-size clips")
        counts = [n for n in (8, 16, 32) if f"Twin_{n}/D00.png" in rows]
        check(len(counts) <= 1, "Multiple game-scale angle sets")
        variants = [(n, kind) for n in counts for kind in ("angle", "isolate")]
    cache = root / "Player"
    cache.mkdir(exist_ok=True)
    entries, seen, angles = [], {}, {}
    for tag, (hero, keys) in scenes.items():
        if scaled:
            project = read(f"{tag}.json")
            valid = read(f"Reports/{tag}.simulation.json")
            plan = read(f"Reports/{tag}.scale.json")
            check(plan["pixels"] == game_pixels and project["size"] == side and
                  not plan["audit"]["optimized"]["lost_frames"], f"Scale mismatch {tag}")
        else:
            info = read(f"Reports/{tag}.json")
            valid, project = info["simulation_validate"], info["project"]
            check(not info["field_info"].get("stale_channels"), f"Stale fields {tag}")
            check(not info["analyze_quality"]["clipped_frames"], f"Clipping {tag}")
        n, fps = project["frames"], project["fps"]
        check(valid["valid"] and not valid["sampled_drops"] and
              not valid["sampled_fallback_frames"], f"Invalid simulation {tag}")
        stats["primary"] += n
        entry = dict(id=tag, name=LABELS[tag][0], detail=LABELS[tag][1], hero=hero, keys=keys,
                     frames=n, fps=fps, peak=valid["sampled_peak_live"], clips=[], game=[],
                     project=safe(f"{tag}.json"),
                     proof=safe(f"Proof/{tag}-scale.png" if scaled else f"Proof/{tag}.png"))
        entries.append(entry)

        def verified(label):
            state = read(f"Reports/{label}.render.json")
            check(state["state"] == "completed" and not state["clipped"]
                  and not state["render_audit"]["degraded"], f"Degraded {label}")
            decoded(label)

        def decoded(label):
            report = read(f"Reports/{label}.decode.json")
            check(report["valid"] and not report.get("clipped") and not report.get("mismatches"),
                  f"Decode error {label}")
            for issue in report.get("issues", []):
                stats["warnings"].append([label, issue["code"], issue.get("frame")])

        def clip(path, kind, label, frame=hero, **extra):
            blob = (root / safe(path)).read_bytes()
            digest = hashlib.sha256(blob).hexdigest()
            if scaled:
                row = rows.pop(path)
                source = tag + ("FX" if kind in ("fx", "isolate") else "") + ".json"
                check(row["sha256"] == digest and row["frames"] == n and row["fps"] == fps
                      and row["project"] == source and row["angle"] == extra.get("angle"),
                      f"Stale or changed game clip {path}")
            ident = digest[:24]
            if digest not in seen:
                images = unpack(blob, n, fps, side)
                if kind == "base":
                    (cache / f"{tag}.png").write_bytes(base64.b64decode(images[hero]))
                script = 'window.oreoClip("' + ident + '",' + json.dumps(images) + ');\n'
                (cache / f"{ident}.js").write_text(script, encoding="ascii")
                seen[digest] = ident
            entry["clips"].append(dict(kind=kind, label=label, path=path, file=ident,
                                       frame=frame, sha256=digest, **extra))
            stats["frames"] += n
            stats["clips"] += 1
            return digest

        verified(tag)
        clip(f"Export/{tag}.png", "base", "合成")
        if tag in MODELS:
            verified(tag + "FX")
            clip(f"Export/{tag}FX.png", "fx", "纯特效", project=safe(tag + "FX.json"))
        if tag == "Weapon" and not scaled:
            manifest = read("WeaponParts/manifest.json")
            check(not manifest["clipped"] and not manifest["degraded"] and
                  not manifest["empty_components"] and len(manifest["components"]) == len(PARTS)
                  and set(PARTS) == {c["name"] for c in manifest["components"]}, "Invalid components")
            for part in manifest["components"]:
                name, start, last = part["name"], part["first_visible"], part["last_visible"]
                check(not part["render_audit"]["degraded"] and part["visible_frames"] > 0
                      and not part["clipped"] and not part["empty"], f"Missing part {name}")
                decoded("part-" + name)
                clip("WeaponParts/" + part["path"], "part", PARTS[name],
                     (start + last) // 2, first=start, last=last)

        directional = tag == "Twin" and bool(variants)
        if directional:
            for size, kind in variants:
                folder = ("Twin_" if kind == "angle" else "TwinFX_") + str(size)
                verified(folder)
                d = read(f"{folder}/directions.json")
                check(len(d["directions"]) == size and d["first"] == 0 and d["last"] == n-1
                      and d["fps"] == fps and d["size"] == side, f"Invalid manifest {folder}")
                if "sun" not in entry:
                    entry["sun"] = d["sun_degrees"]
                check(d["sun_degrees"] == entry["sun"], "Light direction changed")
                for i, item in enumerate(d["directions"]):
                    angle = item["angle"] % 360
                    check(item["index"] == i and math.isclose(
                        angle, (d["directions"][0]["angle"] + (1 if d["clockwise"] else -1)
                                * i * 360 / size) % 360), f"Face order {folder}")
                    digest = clip(folder + "/" + item["file"], kind, f"{angle:g}°",
                                  size=size, index=i, angle=angle)
                    old = angles.setdefault((kind, angle), digest)
                    check(old == digest, f"Same heading differs at {angle} degrees")
            expected = 2 * variants[0][0] if scaled else 40
            check(len(angles) == expected, "Missing or misaligned directions")
            if scaled:
                full = {a for k, a in angles if k == "angle"}
                isolated = {a for k, a in angles if k == "isolate"}
                check(full == isolated, "FX layer and model headings disagree")
        if with_game:
            base = f"InGame/{tag}"
            actual = read(f"{base}/report.json")
            views = actual["results"]
            check(actual["valid"] and actual["muted"] and actual["offline"]
                  and len(views) == (8 if directional else 1), f"Bad game report for {tag}")
            selection = [c for c in entry["clips"] if c["kind"] == "angle"
                         and c["size"] == variants[0][0]] if directional else [entry["clips"][0]]
            selection = selection[::max(len(selection) // 8, 1)]
            check({v["input"] for v in views} == {c["path"] for c in selection},
                  f"Missing or repeated game view for {tag}")
            for v in views:
                item = next(c for c in selection if c["path"] == v["input"])
                check(v["valid"] and v["sha256"].lower() == item["sha256"]
                      and v["canvas"] == [side, side] and v["frames"] == n
                      and (not scaled or v["picture_size"] == [game_pixels] * 2),
                      f"Wrong game input {v['input']}")
                phases = {c["phase"] for c in v["captures"]}
                check({"before", "sample", "after"} <= phases, f"Missing game phase {tag}")
                for c in v["captures"]:
                    path = root / safe(base + "/" + c["file"])
                    check(hashlib.sha256(path.read_bytes()).hexdigest() == c["sha256"].lower(),
                          f"Screenshot differs from original game capture {path.name}")
                captures = [dict(frame=c["frame"], pixels=c["pixels"], path=safe(base + "/" + c["file"]))
                            for c in v["captures"] if c["phase"] == "sample"]
                check(captures and any(c["pixels"] for c in captures), f"Empty game view {tag}")
                entry["game"].append(dict(path=safe(base + "/" + v["screenshot"]),
                                          label=item["label"], size=v["picture_size"][0],
                                          input=item["path"],
                                          captures=captures))
                stats["views"] += 1
                stats["captures"] += len(captures)
    check(not rows, "Unreferenced game-size clips")
    result = dict(entries=entries, stats=stats, server=server["server"], side=side,
                  game_pixels=game_pixels)
    payload = json.dumps(result, ensure_ascii=False, separators=(",", ":")).replace("<", r"\u003c")
    template = Path(__file__).with_name("review.html").read_text(encoding="utf8")
    check(template.count("/*OREO_DATA*/null") == 1, "Invalid viewer template")
    (root / "index.html").write_text(template.replace("/*OREO_DATA*/null", payload), encoding="utf8")
    (root / "review.json").write_text(json.dumps(result, ensure_ascii=False, indent=2), encoding="utf8")
    print("PASS", stats, flush=True)
    print(root / "index.html")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path, help="full gallery with --parts --angles 8 16 32")
    parser.add_argument("--game", action="store_true", help="also verify and show existing Oreo captures")
    parser.add_argument("--scaled", action="store_true", help="review output from game_size.py")
    args = parser.parse_args()
    render(args.directory.resolve(strict=True), args.game, args.scaled)
