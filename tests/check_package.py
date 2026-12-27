# SPDX-License-Identifier: GPL-3.0-only
"""Extract and exercise the exact portable release, without changing dist/."""
from pathlib import Path
import hashlib
import json
import subprocess
import tempfile
import zipfile

from PIL import Image

name = "OreoFX-Studio-v1.6.0-win64"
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
assert ion['electric']['enabled'] and len(ion['curves']) == 73 and ion['frames'] == 79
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
exe = root / "OreoFX-MCP.exe"


def cli(*args):
    data = subprocess.check_output([exe, *args], cwd=root, timeout=180)
    return json.loads(data)


config = cli("--config")["mcpServers"]["oreofx"]
assert Path(config["command"]).samefile(exe)
assert cli("--tools") == json.loads((root / "MCP/tools.json").read_text("utf-8"))
for demo in ("orange", "directions", "shp"):
    steps = cli("--batch", f"MCP/examples/{demo}.json")
    assert steps[-1]["state"] == "completed" and not steps[-1]["clipped"], steps[-1]
    print(demo, steps[-1], flush=True)
folder = root / "MCP/examples"
assert Image.open(folder / "orange.png").n_frames == 48
assert len(list((folder / "directions").glob("D*.png"))) == 8
assert (folder / "smoke-sprite/FX.pal").stat().st_size == 768
assert (folder / "smoke-sprite/FX.shp").stat().st_size > 8 + 49 * 24
print("Archive, hashes, config and examples PASS", flush=True)
subprocess.run(["node", "tests/mcp.mjs", str(exe)], check=True, timeout=220)
subprocess.run(["python", "tests/check_shp.py"], check=True, timeout=30)
