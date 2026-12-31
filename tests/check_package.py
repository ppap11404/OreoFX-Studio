# SPDX-License-Identifier: GPL-3.0-only
"""Extract and exercise the exact portable release, without changing dist/."""
from pathlib import Path
import argparse
import shutil
import hashlib
import json
import subprocess
import sys
import tempfile
import zipfile

from PIL import Image

parser = argparse.ArgumentParser()
parser.add_argument("--archives", type=Path, default=Path("dist"))
parser.add_argument("--stage", type=Path, default=Path("test-output"))
args = parser.parse_args()
args.stage.mkdir(exist_ok=True, parents=True)
name = "Oreo-Workbench-v10.1.0-win64"
stage = Path(tempfile.mkdtemp(prefix="portable-", dir=args.stage)).resolve()
with zipfile.ZipFile(args.archives / (name + ".zip")) as bundle:
    assert bundle.testzip() is None
    assert all(n.startswith(name + "/") and ".." not in Path(n).parts for n in bundle.namelist())
    assert not any(n.lower().endswith((".local.json",".log",".tmp",".bak")) for n in bundle.namelist())
    bundle.extractall(stage)
root = stage / name
print(root, flush=True)
listed = set()
for line in (root / "SHA256.txt").read_text("utf-8-sig").splitlines():
    digest, rel = line.split("  ", 1)
    assert (root / rel).resolve().is_relative_to(root)
    assert root / rel not in listed
    listed.add(root / rel)
    assert hashlib.sha256((root / rel).read_bytes()).hexdigest().lower() == digest.lower(), rel
assert listed == {item for item in root.rglob("*") if item.is_file() and item.name != "SHA256.txt"}
ion = json.loads((root / "Examples/IonBloom.json").read_bytes())
assert ion['electric']['enabled'] and len(ion['curves']) == 92 and ion['frames'] == 79
orb = json.loads((root / "Examples/ChronoOrb.json").read_bytes())
assert orb["orb"]["enabled"] and orb["frames"] == 85 and orb["size"] == 1000
storm = json.loads((root / "Examples/StormBank.json").read_bytes())
assert storm["frames"] == 100 and storm["electric"]["cloud"] > 0 and not storm["scene"]["wire"]
crown = json.loads((root / "Examples/Crown61.json").read_bytes())
assert crown["frames"] == 61 and crown["shading"]["mushroom"] and not crown["electric"]["enabled"]
mist = json.loads((root / "Examples/Mist91.json").read_bytes())
assert mist["frames"] == 91 and mist["last"] == 90 and mist["shading"]["mist_tail"] == 30
for name, frames in (("WhiteSurge", 54), ("GroundSurge", 36)):
    wave = json.loads((root / "Examples" / (name + ".json")).read_bytes())
    assert wave["frames"] == frames and wave["fx"]["wave"] and wave["fx"]["vapor"]
    assert (wave["fx"]["vapor_lift"] == 0) == (name == "GroundSurge")
for stem, frames, added in (("EmberDrift", 76, 6), ("CrownStorm", 91, 4), ("ChronoGate", 85, 3), ("Vortex", 72, 8)):
    p = json.loads((root / "Examples" / (stem + ".json")).read_bytes())
    assert p["version"] == 8 and p["frames"] == frames and len(p["stack"]["layers"]) == added
    if stem == "ChronoGate":
        assert p["stack"]["graph"]["enabled"]
    assert (root / "Examples" / (stem + ".json")).read_bytes() == (Path("examples") / (stem + ".json")).read_bytes()
assert not (root / "OreoFX-Game.local.json").exists()
for script in ("tools/ten-acceptance/gallery.py", "tools/ten-acceptance/game_size.py",
               "tools/battlefx/verify_forge.py", "MCP/examples/battlefx.json",
               "docs/BATTLEFX.md", "Skills/oreofx-studio/references/battlefx.md",
               "tools/ten-acceptance/review.py",
               "tools/ten-acceptance/review.html", "tools/ten-acceptance/playtest.json", "tests/ten_behaviors.py"):
    assert (root / script).read_bytes() == Path(script).read_bytes()
assert (root / "tools/oreo-game-test/Test-OreoFXWater.ps1").is_file()
for stem, length in (("Splash",74),("Underwater",85),("Stream",89)):
    raw=(root/"Examples"/f"{stem}.json").read_bytes()
    assert raw==(Path("examples")/f"{stem}.json").read_bytes()
    p=json.loads(raw)
    assert p["frames"]==length and p["size"]==768 and p["fps"]==30
    assert "Liquid" in p["stack"]["layers"][0]["content"]
jet=json.loads((root/"Examples/JetMist.json").read_bytes())
assert jet["stack"]["events"]["generated"][0]["at"]==21 and jet["size"]==512
assert jet["stack"]["layers"][0]["content"]["Liquid"]["source"]["mesh"]=="travel.glb"
for doc in ("TEN", "BEHAVIORS", "PHASE", "SPRITE", "FIELDS", "SIMULATION", "WORKBENCH", "STUDIO4", "LIQUID", "FITTING", "GAME_TEST", "SOLVER", "STUDIO", "Particles", "Reference", "NODES", "BATCH", "TIMELINE", "VDB", "CACHE", "CREATIVE", "VISION", "AI"):
    assert (root / "docs" / (doc + ".md")).stat().st_size > 700
exe = root / "OreoFX-MCP.exe"


def cli(*args):
    data = subprocess.check_output([exe, *args], cwd=root, timeout=180)
    return json.loads(data)


config = cli("--config")["mcpServers"]["oreofx"]
assert Path(config["command"]).samefile(exe)
assert cli("--tools") == json.loads((root / "MCP/tools.json").read_text("utf-8"))
assert len(cli("--tools")) == 168
assert len(cli("--tools", "--read-only")) == 69
for relative in ["Skills/oreofx-studio", "examples/Ten", "examples/scripts", "examples/Studio3", "examples/Workbench", "MCP/examples"]:
    for item in Path(relative).rglob("*"):
        if item.is_file():
            assert (root / item).read_bytes() == item.read_bytes(), item
assert (root / "Licenses/KinemIQ.txt").read_bytes() == Path("assets/motion/KinemIQ.txt").read_bytes()
assert (root / "Oreo-Workbench.exe").is_file()
assert all("Game.local" not in f.name for f in root.rglob("*"))
# Exercise the scaled workflow entirely from the extracted archive.
kit = root / "tools/ten-acceptance"
scaled = root / "SmallShots"
subprocess.run([sys.executable, "-B", str(kit/"game_size.py"), str(exe), str(scaled),
                "--scenes", "Weapon", "--pixels", "128"], cwd=root, check=True, timeout=300)
review = [sys.executable, "-B", str(kit/"review.py"), str(scaled), "--scaled"]
subprocess.run(review, cwd=root, check=True, timeout=60)
preview = json.loads((scaled/"review.json").read_bytes())
assert preview["side"] == 256 and preview["game_pixels"] == 128
assert preview["stats"]["frames"] == 66 and preview["stats"]["clips"] == 1
assert preview["stats"]["views"] == 0 and not (scaled/"InGame").exists()
steps = json.loads((scaled/"playtest.json").read_bytes())
assert len(steps) == 4 and steps[2]["arguments"]["divisor"] == 2
assert steps[2]["arguments"]["path"] == "Export/Weapon.png"
manifest = scaled / "clips.json"
original = manifest.read_bytes()
changed = json.loads(original)
changed["clips"][0]["sha256"] = "0" * 64
try:
    manifest.write_text(json.dumps(changed), encoding="utf-8")
    rejected = subprocess.run(review, cwd=root, capture_output=True, timeout=60)
    assert rejected.returncode and b"Stale or changed game clip" in rejected.stderr
finally:
    manifest.write_bytes(original)
print("Game-scale project, local player, capture plan and stale file detection PASS", flush=True)
ten = cli("--batch", "MCP/examples/ten.json")
assert ten[3]["ai_interface"] == "5.1" and ten[3]["version"] == "10.1.0"
assert len(ten[3]["weapon_families"]) == len(ten[3]["system_examples"]) == 9
for entry in ten[3]["system_examples"]:
    scene = root / "Examples/Ten/Scenes" / (entry["example"] + ".json")
    p = json.loads(scene.read_bytes())
    assert p["simulation"]["emitters"] and p["frames"] > entry["frame"]
assert ten[-4]["valid"] and ten[-1]["valid"]
assert ten[-2]["state"] == "completed" and not ten[-2]["result"]["empty_components"]
shots = root / "MCP/examples"
forge = cli("--batch", "MCP/examples/battlefx.json")
assert forge[3]["ai_interface"] == "5.1" and "battlefx_bake" in forge[3]["features"]
assert forge[5]["source"] == "project"
assert forge[6]["state"] == "completed" and forge[6]["verified"]
assert forge[7]["verified"] and forge[7]["sources_checked"] == 96
assert not forge[7]["render_audit"]["degraded"]
assert forge[8]["visible"] and Image.open(shots / "Battlefield.png").getbbox()
home = shots / "Battlefield"
for level in ["low", "medium", "high"]:
    index = home / level / "BattleFX.json"
    spec = json.loads(index.read_bytes())
    assert spec["bindings"] == [{"event": "start", "effect": "Volcanic", "cell": [48,48], "delay": 12}]
    assert all("detail" not in m for m in spec["materials"].values())
    assert (index.parent / "Plugins/BakedFX/game.json").is_file()
home.rename(shots / "Moved")
check = cli("--root", str(shots), "--call", "battlefx_check",
            '{"path":"Moved","verify_sources":true}', "--read-only")
assert check["verified"] and check["sources_checked"] == 96
print("Offline BattleFX bake, three standalone mods, decoded preview and portable sources PASS", flush=True)
stream = cli("--batch", "MCP/examples/battlefx-hd.json")
detail = stream[7]["tiers"]["high"]["detail"]
report = json.loads((shots / "BattlefieldHD/Bake.json").read_bytes())
first, last = report["sources"][0]["visible_range"]
assert detail["budget"]["mode"] == "all_frames"
assert detail["tiles"][0]["source_frames"] == min(last+1, 95)-first+1
assert detail["pages"] <= 96 and detail["pixels"] <= 96<<20
assert detail["all_png_bytes"] <= 120<<20
assert stream[8]["samples"][0]["detail"] and not stream[9]["samples"][0].get("detail")
assert stream[8]["anchor"] == stream[9]["anchor"]
assert (shots / "Enhanced.png").read_bytes() != (shots / "Fallback.png").read_bytes()
print("Full source coverage, HD streaming sheets and spatially matched fallback PASS", flush=True)
assert Image.open(shots / "TwinArdent.png").n_frames == 42
assert Image.open(shots / "TwinEight.png").size == (768, 384)
parts = json.loads((shots / "TwinParts/manifest.json").read_bytes())["components"]
assert len(parts) == 5
for part in parts:
    assert not part["clipped"] and not part["empty"] and part["visible_frames"] > 0
    assert Image.open(shots / "TwinParts" / part["path"]).n_frames == 42
assert len(list((root / "Examples/Ten/Behaviors").glob("*.json"))) == 10
assert len(list((root / "Examples/Ten/Models").glob("*.glb"))) == 4
assert all(not part["render_audit"]["degraded"] for part in parts)
shutil.copytree(root / "Examples/Ten/Models", shots / "Models")
arrival = cli("--batch", "MCP/examples/ten-arrival.json")
assert not arrival[-1]["clipped_frames"] and arrival[-6]["valid"]
assert (shots / "Arrival.json").read_bytes() == (root / "Examples/Ten/Scenes/TenChrono.json").read_bytes()
rebake = cli("--batch", "MCP/examples/ten-rebake.json")
assert rebake[-1]["stale_channels"] == []
assert all(v["has_recipe"] for v in rebake[-1]["channels"].values())
print("Nine systems, visible GLB phase, fresh channels and five synchronized weapon parts PASS", flush=True)
work = cli("--batch", "MCP/examples/workbench.json")
assert work[4]["count"] == 35 and work[7]["triangles"] > 100
assert work[11]["frames"] == 29 and work[21]["mode"] == "assembly"
nodes = work[24]["nodes"]
joint = next(n for n in nodes if n["name"] == "Oreo_Mount")
assert nodes[joint["parent"]]["name"] == "hand_r"
assert work[-1]["valid"] and work[-1]["verified_hashes"] and work[-1]["complete"]
assert work[-2]["stages"]["validate"]["comparison"]["changed_pixels"] == 0
for name, size in [("8", (832,416)), ("Stages",(960,240))]:
    assert Image.open(root / "MCP/examples" / f"Pulse-{name}.png").size == size
assert Image.open(root / "MCP/examples/Pulse-Delivery/Pulse.png").n_frames == 29
bench = root / "Examples/Workbench"
for name, count in [("Depth",85),("Quench",60),("Spindrift",74),("Pulse",29),("Verdigris",89),("Flashpoint",64)]:
    p = json.loads((bench / f"{name}.json").read_bytes())
    assert p["last"] - p["first"] + 1 == count and p["brief"]
assert json.loads((bench / "Quench.json").read_bytes())["exchange"]["options"]["passes"] == 2
print("Motion, GLB assembly, FLIP, eight facings and verified delivery PASS",flush=True)
water=cli("--batch", "MCP/examples/studio4.json")
assert water[4]["total"] == 3
assert water[7]["plan"]["generated"][0]["at"] == water[6]["samples"][-1]["breakout"]
assert water[9]["completed"] == 6
assert water[-1]["complete"] and water[-1]["valid"]
assert water[-2]["stages"]["validate"]["comparison"]["changed_pixels"] == 0
sample=root / "MCP/examples/Water-Delivery"
assert Image.open(sample/"Underwater.png").n_frames==85
assert Image.open(sample/"Scene.png").n_frames==85
assert (sample.parent/"Water-Review.png").is_file()
print("Water, review, linked breakout and verified delivery PASS", flush=True)
ai = cli("--batch", "MCP/examples/ai.json")
assert ai[-1]["valid"], ai[-1].get("issues")
assert ai[-1]["comparison"]["changed_pixels"] == 0
assert (root / "MCP/examples/Ion-Choices/gallery.json").is_file()
assert Image.open(root / "MCP/examples/Ion-Scene.apng").n_frames == 24
print("AI review, saved project and actual export verified", flush=True)
show = cli("--batch", "MCP/examples/studio3.json")
assert show[3]["total"] == 5
assert show[-2]["valid"] and len(show[-2]["views"]) == 8
assert all(v["comparison"]["changed_pixels"] == 0 for v in show[-2]["views"])
assert not show[-1]["issues"] and show[-1]["poster_frame"] == 3
assert all(v["max_lost_alpha"] == 0 for v in show[-1]["scenes"])
examples = root / "MCP/examples"
assert Image.open(examples / "cannon-preview.apng").n_frames == 20
assert Image.open(examples / "cannon-scene.apng").n_frames == 20
# Check exactly the files in this package with two fresh v10 processes.
# Avoid guessing default values for fields omitted by the example author.
paths = sorted((root / "Examples/Studio3").glob("*.json"))
steps = []
for example in paths:
    steps += [
        {"name": "project_open", "arguments": {"path": "Examples/Studio3/" + example.name}},
        {"name": "project_get", "arguments": {"compact": True}},
        {"name": "project_open", "arguments": {"path": "MCP/examples/" + example.stem + "-editable.json"}},
        {"name": "project_get", "arguments": {"compact": True}},
    ]
(root / "check-roundtrip.json").write_text(json.dumps(steps), "utf-8")
roundtrip = cli("--batch", "check-roundtrip.json")
assert len(paths) == 5 and len(roundtrip) == 4 * len(paths)
for i in range(len(paths)):
    assert roundtrip[4*i+1]["revision"] == roundtrip[4*i+3]["revision"], paths[i]
print("Five embedded projects and eight-direction muzzle sequence PASS", flush=True)
for demo in ("orange", "directions", "shp", "layers"):
    steps = cli("--batch", f"MCP/examples/{demo}.json")
    assert steps[-1]["state"] == "completed" and not steps[-1]["clipped"], steps[-1]
    print(demo, steps[-1], flush=True)
folder = root / "MCP/examples"
assert Image.open(folder / "orange.png").n_frames == 48
assert Image.open(folder / "layers.png").n_frames == 32
assert len(list((folder / "directions").glob("D*.png"))) == 8
assert (folder / "smoke-sprite/FX.pal").stat().st_size == 768
assert (folder / "smoke-sprite/FX.shp").stat().st_size > 8 + 49 * 24
print("Archive, hashes, config and examples PASS", flush=True)
subprocess.run(["node", "tests/mcp.mjs", str(exe)], check=True, timeout=540)
subprocess.run(["python", "tests/check_shp.py"], check=True, timeout=30)
subprocess.run(["python", "tests/jet_impact.py", str(exe)], check=True, timeout=300)
