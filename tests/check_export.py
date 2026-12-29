# SPDX-License-Identifier: GPL-3.0-only

"""Run with Python and Pillow after oreofx-studio.exe --test."""
import json
import sys
from pathlib import Path
from PIL import Image, ImageChops

base = Path(sys.argv[1]) if len(sys.argv)>1 else Path("test-output")
orange = json.loads(Path("src/orange.json").read_bytes())
orange['curves'].extend([[] for _ in range(97-len(orange['curves']))])
orange['fluid'].update(advanced=False,transport=1.,cascade=1.,mixing=1.,scattering=1.,reconstruction=1.,sparse=True,refinement=0.,chemistry=0.,diffusion=0.,soot=0.,
    material="standard",adaptive_steps=1,courant=2.5,front=0.,micro_roll=0.,
    scatter_passes=1,phase=0.,volume_blur=0.,grain=0.)
assert json.loads((base / "FX_01.json").read_bytes()) == orange
sequence = max(base.glob("sequence-*"), key=lambda p:p.stat().st_mtime_ns)
assert len(list(sequence.glob("*.png"))) == 6
for k in range(6):
    with Image.open(base / f"FX_{k+1:02}.png") as anim:
        assert anim.n_frames == 96 and anim.mode == "RGBA" and anim.size == (512,512)
        active = []
        cooling = {}
        for i in range(96):
            anim.seek(i)
            assert abs(anim.info["duration"]-1000/30)<0.1
            alpha = anim.getchannel("A")
            box = alpha.point(lambda v: 255 if v>3 else 0).getbbox()
            if box:
                assert min(box[:2])>0 and max(box[2:])<512,(k,i,box)
            if alpha.getbbox():
                active.append(i)
            if i in [0,4,9,15,22,34,45,54,59,71,84,95]:
                assert Image.open(base / f"p{k}-{i}.png").tobytes() == anim.tobytes(), (k,i)
            if k == 0 and 8 <= i <= 13:
                assert Image.open(sequence / f"FX_{i-8:03}.png").tobytes() == anim.tobytes()
            if k == 0 and i == 9:
                assert Image.open(base / "still.png").tobytes() == anim.tobytes()
            if k in (1, 2) and i in (9, 16, 24, 34):
                # Measure visible red light and coverage separately so a fade
                # to transparent cannot masquerade as a transition to smoke.
                red = ImageChops.multiply(anim.getchannel("R"), alpha)
                cooling[i] = (sum(red.histogram()[128:]), sum(alpha.histogram()[64:]))
            if i == 9:
                assert sum(bool(x) for x in alpha.histogram()) > 180
        assert active == list(range(len(active))) and 46 <= active[-1] <= 52, (k, active)
        if k == 0:
            assert active[-1] == 52, "orange smoke fades to zero on frame 53"
        if cooling:
            bright, mixed, embers, smoke = (cooling[i] for i in (9, 16, 24, 34))
            assert bright[0] > mixed[0] > embers[0], (k, cooling)
            assert mixed[0] > 200 and mixed[1] > mixed[0], (k, cooling)
            assert smoke[0] < bright[0] * 0.05 and smoke[1] > 1000, (k, cooling)
        print(f"preset {k}: {len(active)} visible frames, 96 frames checked")
for n in (256,384,512,768,1000,1024):
    im = Image.open(base/f"angle-{n}.png")
    assert im.size == (n,n) and im.getbbox()
assert not list(base.glob("*.tmp"))
print("6 animations passed")
with Image.open(base / 'repacked.png') as packed:
    assert packed.n_frames == 6
    for i in range(6):
        packed.seek(i)
        assert packed.tobytes()==Image.open(sequence/f'FX_{i:03}.png').tobytes()
print("Repacked sequence in correct order")
for i in range(5):
    with Image.open(base/f"layer-{i}.png") as im:
        assert bool(im.getbbox()) == (i != 3)
        if i != 3:
            assert im.getchannel("A").getextrema()[1] > 40
        empty = im.getchannel("A").point(lambda a: 255 if a==0 else 0)
        for chan in "RGB":
            assert ImageChops.multiply(empty,im.getchannel(chan)).getbbox() is None
print("Layers and alpha OK")
with Image.open(base / "long.png") as anim, Image.open(base / "rewind.png") as rewind:
    assert anim.n_frames==320 and rewind.n_frames==11
    for i in range(70,81):
        anim.seek(i)
        rewind.seek(i-70)
        assert anim.tobytes()==rewind.tobytes()
    anim.seek(270)
    assert anim.tobytes()==Image.open(base/"late.png").tobytes()
    anim.seek(319)
    assert anim.getbbox() is None
print("Late burst and rewind match original 320-frame animation")
variants = set()
for n in [128,192,256,320,384,512]:
    with Image.open(base/f"grid-{n}.png") as anim:
        assert anim.n_frames == 48 and anim.size == (384,384)
        anim.seek(9)
        assert anim.tobytes() == Image.open(base/f"grid-{n}-9.png").tobytes()
        variants.add(anim.tobytes())
        anim.seek(47)
        assert not anim.getbbox()
assert len(variants)==6
print("All six grids produce unique output and exact seek results.")
