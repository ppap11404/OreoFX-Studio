# SPDX-License-Identifier: GPL-3.0-only
"""Validate actual full-size APNG files. Optionally render the gallery via the portable CLI."""
import argparse
import json
import subprocess
import tempfile
from pathlib import Path

from PIL import Image, ImageChops

GALLERY = {
    "EmberDrift": (768, 76, 14),
    "CrownStorm": (768, 91, 33),
    "ChronoGate": (768, 85, 35),
    "Vortex": (512, 72, 9),
    "Splash": (768, 74, 18),
    "Underwater": (768, 85, 32),
    "Stream": (768, 89, 37),
}


def render(exe: Path) -> Path:
    folder = Path(tempfile.mkdtemp(prefix="gallery-", dir="test-output")).resolve()
    steps = [{"name": name} for name in ("session_info", "workspace_list", "project_get", "parameter_list")]
    for name in GALLERY:
        steps += [
            {"name": "project_create", "arguments": {"example": name}},
            {"name": "project_get"},
            {"name": "parameter_list"},
            {"name": "project_save", "arguments": {"path": name + ".json"}},
            {"name": "render_animation", "arguments": {"path": name + ".png"}},
        ]
    batch = folder / "make.json"
    batch.write_text(json.dumps(steps), "utf-8")
    print(folder, flush=True)
    answer = json.loads(subprocess.check_output([exe.resolve(), "--batch", batch], timeout=1200))
    jobs = [s for s in answer if "job" in s and "state" in s]
    assert len(jobs) == len(GALLERY) and all(j["state"] == "completed" and not j["clipped"] for j in jobs), jobs
    # A fresh process in a different order should yield exactly the same frame.
    # This used to catch a stale fluid texture leaking into analytic clouds.
    reopen = []
    for name, (size, _, focus) in reversed(GALLERY.items()):
        reopen += [
            {"name": "project_open", "arguments": {"path": name + ".json"}},
            {"name": "project_get"},
            {"name": "parameter_list"},
            {"name": "preview_frame", "arguments": {"frame": focus, "width": size, "draft": False},
             "out": "check-" + name + ".png"},
        ]
    batch = folder / "reopen.json"
    batch.write_text(json.dumps(reopen), "utf-8")
    subprocess.check_output([exe.resolve(), "--batch", batch], timeout=600)
    return folder


def total(alpha):
    return sum(k * n for k, n in enumerate(alpha.histogram()))


def check(folder):
    for name, (size, length, focus) in GALLERY.items():
        project = json.loads((folder / (name + ".json")).read_bytes())
        assert (project["frames"], project["first"], project["last"]) == (length, 0, length - 1)
        assert (project["fps"], project["size"]) == (30, size)
        repeating = name == "Vortex"
        assert project["stack"].get("apng_loop", False) == repeating
        margins = [size] * 4
        levels, changes = [], []
        first = previous = None
        with Image.open(folder / (name + ".png")) as anim:
            assert anim.format == "PNG" and anim.mode == "RGBA" and anim.is_animated
            assert anim.size == (size, size) and anim.n_frames == length
            assert anim.info.get("loop") == int(not repeating), (name, anim.info.get("loop"))
            for i in range(anim.n_frames):
                anim.seek(i)
                assert abs(anim.info["duration"] - 1000 / 30) < 0.01
                snapshot = folder / ("check-" + name + ".png")
                if i == focus and snapshot.is_file():
                    with Image.open(snapshot) as still:
                        assert still.mode == anim.mode and still.size == anim.size
                        assert anim.tobytes() == still.tobytes(), (name, i, "reopen differs from animation")
                    print(name, "fresh session exact RGBA match at", focus)
                a = anim.getchannel("A")
                levels.append(total(a))
                visible = a.point([0] * 4 + [255] * 252).getbbox()
                if visible:
                    x, y, right, bottom = visible
                    margins = list(map(min, margins, (x, y, size - right, size - bottom)))
                if previous is None:
                    first = a.copy()
                else:
                    changes.append(total(ImageChops.difference(a, previous)))
                previous = a
        assert levels[focus] > size * size and min(margins) > 0, (name, margins)
        assert sum(d > 0 for d in changes) >= length * 0.75, (name, "frozen frames")
        print(name, length, "frames, alpha >= 4 margins", margins, "peak", levels.index(max(levels)))
        if repeating:
            seam = total(ImageChops.difference(first, previous)) * len(changes) / sum(changes)
            assert min(levels) > 0 and 0.65 < seam < 1.35, seam
            print("Loop alpha delta / mean adjacent delta", round(seam, 4))
        else:
            assert levels[-1] < max(levels) * 0.01, (name, "smoke/energy not fading out")
    print("Full-resolution gallery PASS")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    modes = parser.add_mutually_exclusive_group(required=True)
    modes.add_argument("--render", type=Path, metavar="MCP_EXE")
    modes.add_argument("--folder", type=Path, metavar="GALLERY")
    args = parser.parse_args()
    check(render(args.render) if args.render else args.folder)
