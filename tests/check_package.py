# SPDX-License-Identifier: GPL-3.0-only
"""Extract and exercise the exact portable release, without changing dist/."""
from pathlib import Path
import hashlib
import json
import subprocess
import tempfile
import zipfile

from PIL import Image

name = "Oreo-Workbench-v6.0.0-win64"
stage = Path(tempfile.mkdtemp(prefix="portable-", dir="test-output")).resolve()
with zipfile.ZipFile(Path("dist") / (name + ".zip")) as bundle:
    assert bundle.testzip() is None
    bundle.extractall(stage)
root = stage / name
print(root, flush=True)
for line in (root / "SHA256.txt").read_text("ascii").splitlines():
    digest, rel = line.split("  ", 1)
    assert hashlib.sha256((root / rel).read_bytes()).hexdigest().lower() == digest.lower(), rel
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
for doc in ("WORKBENCH", "STUDIO4", "LIQUID", "FITTING", "GAME_TEST", "SOLVER", "STUDIO", "Particles", "Reference", "NODES", "BATCH", "TIMELINE", "VDB", "CACHE", "CREATIVE", "VISION", "AI"):
    assert (root / "docs" / (doc + ".md")).stat().st_size > 700
exe = root / "OreoFX-MCP.exe"


def cli(*args):
    data = subprocess.check_output([exe, *args], cwd=root, timeout=180)
    return json.loads(data)


config = cli("--config")["mcpServers"]["oreofx"]
assert Path(config["command"]).samefile(exe)
assert cli("--tools") == json.loads((root / "MCP/tools.json").read_text("utf-8"))
assert len(cli("--tools")) == 136
assert len(cli("--tools", "--read-only")) == 51
for relative in ["Skills/oreofx-studio", "examples/scripts", "examples/Studio3", "examples/Workbench", "MCP/examples"]:
    for item in Path(relative).rglob("*"):
        if item.is_file():
            assert (root / item).read_bytes() == item.read_bytes(), item
assert (root / "Licenses/KinemIQ.txt").read_bytes() == Path("assets/motion/KinemIQ.txt").read_bytes()
assert (root / "Oreo-Workbench.exe").is_file()
assert all("Game.local" not in f.name for f in root.rglob("*"))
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
def canonical_fields(obj):
    if isinstance(obj, list):
        return [canonical_fields(x) for x in obj]
    if not isinstance(obj,dict):
        return obj
    if "shading" in obj and isinstance(obj.get("curves"),list):
        obj["curves"].extend([[] for _ in range(97-len(obj["curves"]))])
        extras=dict(advanced=False,transport=1.,cascade=1.,mixing=1.,scattering=1.,reconstruction=1.,sparse=True,refinement=0.,chemistry=0.,diffusion=0.,soot=0.)
        obj["fluid"]={**extras,**obj["fluid"]}
    return {key:canonical_fields(value) for key,value in obj.items()}

for p in (root / "Examples/Studio3").glob("*.json"):
    assert canonical_fields(json.loads(p.read_bytes())) == json.loads((examples / (p.stem + "-editable.json")).read_bytes()),p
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
