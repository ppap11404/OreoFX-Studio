# SPDX-License-Identifier: GPL-3.0-only
"""Build a second set of original, editable Oreo clips at their in-game scale.

Use Studio's own render and verification tools. No external image resizing,
model downloads, game launch or automatic edits to existing projects.
"""
import argparse
import hashlib
import json
from pathlib import Path

from gallery import Client, MODELS, SCENES, check, write


def emit(client, label, source, pixels, count, fps, directions=1):
    folder = directions != 1
    path = f"{label}_{directions}" if folder else f"Export/{label}.png"
    options = dict(path=path, size=pixels * 2, format="apng")
    expected = dict(width=pixels * 2, height=pixels * 2, fps=fps, frames=count)
    if folder:
        expected["directions"] = options["directions"] = directions
    state = client.export("render_directions" if folder else "render_animation", **options)
    check(state["frames"] == count * directions, f"Incorrect count in {path}")
    result = client.call("export_validate", path=path, expected=expected, expect_fade=True)
    report = f"Reports/{label}" + (f"_{directions}" if folder else "")
    write(client.root / (report + ".render.json"), state)
    write(client.root / (report + ".decode.json"), result)
    check(result["valid"] and not result["clipped"], f"Invalid export {path}")
    files = []
    if folder:
        manifest = json.loads((client.root / path / "directions.json").read_bytes())
        check(len(manifest["directions"]) == directions, f"Missing views of {label}")
        for d in manifest["directions"]:
            files.append((path + "/" + d["file"], d["angle"]))
    else:
        files.append((path, None))
    records = []
    for file, angle in files:
        records.append(dict(project=source, file=file, angle=angle, frames=count, fps=fps,
                            size=pixels * 2, picture_size=[pixels, pixels],
                            sha256=hashlib.sha256((client.root / file).read_bytes()).hexdigest()))
    print(f"{path}   {count} frames x {directions}", flush=True)
    return records


def produce(client, name, pixels, strength, faces):
    hero, samples = SCENES[name]
    client.call("project_create", example="Ten" + name)
    before = client.call("project_get", compact=True)["project"]
    count, fps = before["frames"], before["fps"]
    client.call("timeline_set", size=pixels * 2)
    # Include adjacent frames around the peak to detect abrupt temporal changes.
    frames = sorted(set(samples + [hero-1, hero, hero+1]))
    params = dict(pixels=pixels, strength=strength, indexed=False)
    plan = client.call("sprite_optimize", **params, dry_run=True, audit=True,
                       preview=True, frames=frames, image=f"Proof/{name}-scale.png")
    write(client.root / f"Reports/{name}.scale.json", plan)
    stats = plan["audit"]
    check(not stats["optimized"]["lost_frames"], f"{name} loses visible frames")
    applied = client.call("sprite_optimize", **params)
    check(not applied["dry_run"], f"{name} was not updated")
    check(all(applied.get(k) == v for k, v in plan.items() if k not in ("audit", "dry_run")),
          f"{name} changed between preview and application")
    check(not client.call("field_info").get("stale_channels"), f"Stale fields in {name}")
    after = client.call("project_get", compact=True)["project"]
    check(all(before[k] == after[k] for k in ("first", "last", "fps", "frames", "seed")),
          f"Changed timing or seed in {name}")
    check(after["size"] == pixels * 2, f"Output size mismatch for {name}")
    sim = client.call("simulation_validate", first=0, last=count-1)
    write(client.root / f"Reports/{name}.simulation.json", sim)
    check(sim["valid"] and not sim["sampled_drops"] and not sim["sampled_fallback_frames"],
          f"Invalid simulation or resource budget in {name}")
    records = []
    for fx in ([False, True] if name in MODELS else [False]):
        label = name + ("FX" if fx else "")
        if fx:
            client.call("stage_update", output="effects")
        project = label + ".json"
        client.call("project_save", path=project)
        records.extend(emit(client, label, project, pixels, count, fps))
        if name == "Twin" and faces:
            records.extend(emit(client, label, project, pixels, count, fps, faces))
    return records


def playtest(root, scenes, faces):
    # Only produce a plan. Running a local game is a separate, explicit step.
    template = json.loads(Path(__file__).with_name("playtest.json").read_bytes())
    steps = [{"name": "session_info", "arguments": {}}, {"name": "game_test_info", "arguments": {}}]
    for entry in template:
        if entry["name"] != "effect_game_test":
            continue
        original = entry["arguments"]
        tag = original["out"].split("/")[-1]
        if tag not in scenes:
            continue
        options = dict(path=f"Export/{tag}.png", out="InGame/" + tag, frames=original["frames"],
                       terrain=original["terrain"], mount="cell", divisor=2, performance=False)
        if tag == "Twin" and faces:
            options.update(path=f"Twin_{faces}", views=list(range(0, faces, faces // 8)))
        steps.extend([dict(name="effect_game_test", arguments=options),
                      dict(name="game_test_info", arguments=dict(path=options["out"]))])
    check(len(steps) == 2 + 2 * len(set(scenes)), "Incomplete game test template")
    write(root / "playtest.json", steps)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("directory", type=Path, help="a new directory")
    parser.add_argument("--scenes", nargs="+", choices=SCENES, default=list(SCENES))
    parser.add_argument("--pixels", type=int, choices=(128, 192, 256), default=128,
                        help="Oreo PictureSize, with 2x source APNG")
    parser.add_argument("--strength", type=float, default=0.8)
    parser.add_argument("--faces", type=int, choices=(0, 8, 16, 32), default=8,
                        help="additional Twin facings, 0 to disable")
    args = parser.parse_args()
    check(0 <= args.strength <= 1, "Expected strength in [0, 1]")
    exe = args.exe.resolve(strict=True)
    root = args.directory.resolve()
    root.mkdir(parents=True)
    for folder in ("Export", "Proof", "Reports"):
        (root / folder).mkdir()
    entries = []
    with Client(exe, root) as client:
        client.initialize()
        for tag in dict.fromkeys(args.scenes):
            print(f"{tag}   {args.pixels} game pixels", flush=True)
            entries.extend(produce(client, tag, args.pixels, args.strength, args.faces))
    write(root / "clips.json", dict(strength=args.strength, pixels=args.pixels,
                                    divisor=2, clips=entries))
    playtest(root, args.scenes, args.faces)
    print("Complete:", len(entries), "clips in", root)


if __name__ == "__main__":
    main()
