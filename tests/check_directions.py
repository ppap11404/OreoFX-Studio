# SPDX-License-Identifier: GPL-3.0-only

"""Check actual files emitted by scene_test::gpu_scene, including all APNG frames."""
from pathlib import Path
from PIL import Image, ImageDraw
import hashlib, json
root=Path("test-output")
folder=max((p for p in root.glob('views-*') if (p/'thirtytwo').exists()),key=lambda p:p.stat().st_mtime_ns)
sheet=Image.new("RGB",(1024,512),(27,32,40))
draw=ImageDraw.Draw(sheet)
for path,n,step in [('eight',8,45),('sixteen',16,-22.5),('thirtytwo',32,-11.25)]:
    d=folder/path
    manifest=json.loads((d/'directions.json').read_bytes())
    assert len(manifest['directions'])==n
    assert not (folder/'cancel').exists()
    hashes=set()
    for i,entry in enumerate(manifest['directions']):
        assert entry['angle']==(i*step)%360
        f=d/entry['file']
        files=sorted(f.glob('FX_*.png')) if n==16 else [f]
        assert len(files)==(3 if n==16 else 1)
        for file in files:
            with Image.open(file) as im:
                assert im.mode=='RGBA' and im.size==(256,256)
                assert getattr(im,'n_frames',1)==(24 if n==8 else 1)
                for k in range(getattr(im,'n_frames',1)):
                    im.seek(k)
                    im.load()
                    if n==8 and k==7:
                        x,y=i%4*256,i//4*256
                        sheet.paste(im,(x,y),im)
                        draw.text((x+14,y+13),f'D{i:02}    {i*45} deg',fill=(209,218,232))
                    if (n==8 and k==6) or (n!=8 and file==files[-1]):
                        assert im.getbbox()
                        hashes.add(hashlib.sha256(im.tobytes()).hexdigest())
    assert len(hashes)==n
    print(path,len(hashes),'distinct directions')
sheet.save(root/'directions.png')
for name in ['Node-motion','Baked-motion']:
    with Image.open(root/(name+'.png')) as im:
        assert im.n_frames==30
        frames=[]
        for i in range(im.n_frames):
            im.seek(i)
            frames.append(im.tobytes())
        assert frames[1]!=frames[11]
        print(name,len(frames),'frames')
