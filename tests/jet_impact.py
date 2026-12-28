# SPDX-License-Identifier: GPL-3.0-only
"""Build a moving GLB nozzle, check the impact cue, and compare lossless review frames."""
import json
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path
from PIL import Image

exe = Path(sys.argv[1] if len(sys.argv)>1 else "target/release/oreofx-mcp.exe").resolve()
root = Path(tempfile.mkdtemp(prefix="impact-",dir="test-output")).resolve()
print(root,flush=True)
shutil.copy("test-output/travel.glb",root)
def step(name,**args):
    return {"name":name,"arguments":args}
def batch(name,steps,fail=False):
    (root/name).write_text(json.dumps(steps),encoding="utf-8")
    result=subprocess.run([exe,"--batch",name,"--root",root],capture_output=True,timeout=300)
    if fail:
        assert result.returncode and b"effect_review" in result.stderr, result.stderr
        return
    assert result.returncode == 0, result.stderr.decode("utf-8",errors="replace")[:900]
    return json.loads(result.stdout)

project=[
    step("session_info"),step("project_get",compact=True),step("parameter_list",names=["seed","zoom"]),
    step("effect_create",family="jet",seed=712693,size=512,grid=128,fps=30),
    step("mesh_import",path="travel.glb",role="Emit"),
    step("mesh_animation",clip=0,speed=0.34,start=0,looping=False),
    step("mesh_transform",scale=0.07,offset=[-0.58,0.145,0],power=1),
    step("layer_update",id=1,values=dict(source=dict(mesh="travel.glb",normals=False,inherit=0),
        heading=0,pitch=34,spread=0.42,turbulence=0.62,spray=0.85,mist=0.6,foam=0.74,glint=1.18)),
    step("liquid_info",layer=1,frames=[0,10,16,19,22,30,45,68]),
    step("event_apply",events=[dict(id="landingMist",layer=1,trigger="contact",kind="vapor",duration=9,scale=0.34,
         follow=True,tint=[241,251,255])]),
    step("project_save",path="JetMist.json"),
    {**step("preview_sheet",frames=[0,10,16,19,21,24,27,32,45,58,69,84],width=224,columns=4,
        background=[22,42,64],draft=False),"out":"motion.png"},
]
trial=batch("source.json",project)
info=trial[8]
assert info["mesh_source"]["ready"]
hit=trial[9]["plan"]["generated"][0]
last=info["samples"][-1]
print("impact",hit["at"],"point",hit["position"],"water contacts",last["water_contacts"],flush=True)
assert 18 <= hit["at"] <= 26 and hit["position"][0]>0.35,hit
assert last["impact_frame"]==hit["at"]
assert abs(last["impact_position"][0]-hit["position"][0])<1e-5
assert any(s["water_contacts"] and s["impact_frame"] is None for s in info["samples"]),info["samples"]
steps=project[:3]+[
    step("project_open",path="JetMist.json"),
    step("effect_improve",path="Choices",layer=1,count=2,rounds=1,width=144,
         frames=[0,9,16,19,21,24,27,32,39,47,55,63,76,88],poster=24,terrains=["water","night"],
         continuous=True,draft=False,bounds=dict(glint=[0.75,1.24],foam=[0.5,1.1])),
    {**step("effect_review",path="Choices",samples=6),"out":"compare.png"},
    {**step("effect_review",path="Choices",animation=True),"out":"compare.apng"}
]
batch("bad-suffix.json",steps[:-1]+[{**steps[-1],"out":"compare.mov"}],True)
assert not (root/"Choices").exists()
out=batch("candidates.json",steps)
with Image.open(root/"compare.apng") as anim:
    assert anim.n_frames==14
    for i in range(anim.n_frames):
        anim.seek(i)
        anim.load()
    assert out[-1]["format"]=="apng"
print("GLB + spray + primary contact + animated APNG review PASS",flush=True)
