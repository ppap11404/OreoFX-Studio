# SPDX-License-Identifier: GPL-3.0-only
"""Exercise FX recipes through the real headless application in a new workspace."""

import argparse
import binascii
import json
import shutil
import struct
import subprocess
import tempfile
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
SAMPLES = {
    "radial-ignition": [2, 5, 9, 12, 16, 21, 28, 36, 45, 54],
    "jade-vortex": [3, 7, 11, 15, 20, 24, 29, 36, 45, 54],
    "cobalt-sweep": [2, 5, 9, 14, 18, 21, 25, 30, 38, 52],
}


def apng_frames(path, size):
    with path.open("rb") as f:
        assert f.read(8) == b"\x89PNG\r\n\x1a\n"
        declared = None
        frames = 0
        while True:
            n, kind = struct.unpack(">I4s", f.read(8))
            chunk = f.read(n)
            assert struct.unpack(">I", f.read(4))[0] == binascii.crc32(kind + chunk)
            if kind == b"IHDR":
                assert struct.unpack(">II", chunk[:8]) == (size, size)
            if kind == b"acTL":
                declared = struct.unpack(">I", chunk[:4])[0]
            if kind == b"fcTL":
                frames += 1
            if kind == b"IEND":
                break
        assert frames == declared
        return frames


def execute(args, d, file, batch):
    path = d / f"{file}.json"
    path.write_text(json.dumps(batch, ensure_ascii=False, indent=2), encoding="utf-8")
    proc = subprocess.run(
        [args.exe, "--batch", str(path), "--root", str(d)], cwd=d,
        capture_output=True, timeout=900,
    )
    (d / f"{file}-stdout.json").write_bytes(proc.stdout)
    (d / f"{file}-stderr.log").write_bytes(proc.stderr)
    if proc.returncode:
        raise RuntimeError(proc.stderr.decode("utf-8", "replace")[-1800:])
    return json.loads(proc.stdout)


def run(args, root, name):
    d = root / name
    d.mkdir()
    print(d, flush=True)
    shutil.copyfile(ROOT / "examples/scripts" / f"{name}.json", d / "recipe.json")
    batch = [
        {"name": "project_create", "arguments": {"preset": 0}},
        {"name": "project_get"},
        {"name": "parameter_list"},
        {"name": "simulation_set", "arguments": {"grid": args.grid}},
        {"name": "timeline_set", "arguments": {"frames": 72, "fps": 30, "size": args.size}},
        {"name": "procedural_check", "arguments": {"path": "recipe.json"}},
        {"name": "procedural_apply", "arguments": {"path": "recipe.json"}},
        {"name": "project_save", "arguments": {"path": "compiled.json"}},
        {"name": "project_open", "arguments": {"path": "compiled.json"}},
        {"name": "preview_sheet", "arguments": {
            "width": 256, "columns": 5, "frames": SAMPLES[name]}, "out": "sheet.png"},
        {"name": "analyze_animation", "arguments": {"width": min(args.size, 512)}},
    ]
    r = execute(args, d, "batch", batch)
    assert r[5]["dry_run"] and not r[6]["dry_run"] and r[6]["changed"]
    assert r[5]["stats"] == r[6]["stats"] and r[5]["created"] == r[6]["created"]
    assert r[6]["warnings"] == []
    assert (d / "sheet.png").stat().st_size > 3000
    assert len(r[9]["frames"]) == len(SAMPLES[name])
    assert r[9]["grid"] == args.grid
    quality = r[10]
    print(json.dumps({"counts": r[6]["stats"], "analysis": quality}), flush=True)
    assert quality["peak_frame"] is not None
    assert quality["max_width"] > 65 and quality["max_height"] > 35
    assert not quality["clipped_frames"], quality["clipped_frames"]
    last = min(quality["last"], quality["last_visible_frame"] + 2)
    assert all(n > quality["last_visible_frame"] for n in quality["empty_frames"])
    export = [
        {"name": "project_open", "arguments": {"path": "compiled.json"}},
        {"name": "timeline_set", "arguments": {"first": 0, "last": last}},
        {"name": "project_save", "arguments": {"path": "project.json"}},
    ]
    if args.render:
        export.append({"name": "render_animation", "arguments": {
            "format": "apng", "path": "animation.png", "size": args.size,
            "first": 0, "last": last}})
    result = execute(args, d, "export", export)
    if args.render:
        assert result[-1]["state"] == "completed"
        assert apng_frames(d / "animation.png", args.size) == last + 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--exe", type=Path, default=ROOT / "target/release/oreofx-mcp.exe")
    parser.add_argument("--out", type=Path, help="parent directory of a fresh isolated run")
    parser.add_argument("--name", choices=tuple(SAMPLES))
    parser.add_argument("--grid", type=int, choices=(128, 192, 256, 320, 384), default=128)
    parser.add_argument("--size", type=int, choices=(256, 384, 512, 768, 1000, 1024), default=384)
    parser.add_argument("--render", action="store_true", help="also render and verify APNGs")
    args = parser.parse_args()
    args.exe = args.exe.resolve(strict=True)
    if args.out:
        args.out.mkdir(exist_ok=True, parents=True)
    root = Path(tempfile.mkdtemp(prefix="creative-", dir=args.out)).resolve()
    failures = []
    for name in [args.name] if args.name else SAMPLES:
        try:
            run(args, root, name)
        except (AssertionError, RuntimeError) as e:
            failures.append(f"{name} {type(e).__name__} {e}")
            print(failures[-1], flush=True)
    if failures:
        raise RuntimeError(failures)
    print(f"Passed {root}")


if __name__ == "__main__":
    main()
