# SPDX-License-Identifier: GPL-3.0-only
"""Decode exports independently of the Rust encoder."""
from pathlib import Path
from struct import unpack_from
from PIL import Image

root = max(Path("test-output").glob("ai-??????"), key=lambda p:p.stat().st_mtime_ns)
for folder, side in (("sprite",128),("custom",256)):
    d = root / folder
    pal = (d / "FX.pal").read_bytes()
    assert len(pal)==768 and max(pal)<=63
    data = (d / "FX.shp").read_bytes()
    assert unpack_from("<4H",data)==(0,side,side,12)
    pos=8+24*12
    sizes=[]
    for i in range(12):
        x,y,w,h,fmt,radar,res,off=unpack_from("<4H4I",data,8+24*i)
        assert fmt==3 and res==0 and pos==off and 0<w<=side-x and 0<h<=side-y
        frame=bytearray(side*side)
        for row in range(y,y+h):
            end=pos+unpack_from("<H",data,pos)[0]
            pos+=2
            line=bytearray()
            while pos<end:
                v=data[pos]
                pos+=1
                if v: line.append(v)
                else:
                    assert data[pos]>0
                    line.extend(bytes(data[pos]))
                    pos+=1
            assert pos==end and len(line)==w
            frame[row*side+x:row*side+x+w]=line
        sizes.append(sum(v!=0 for v in frame))
        if i==6:
            img=Image.frombytes("P",(side,side),bytes(frame))
            img.putpalette(bytes(v*4 for v in pal))
            img.save(d/"decoded.png",transparency=0)
    assert pos==len(data) and max(sizes)>400
    print(folder, "12 frames, maximum opaque pixels",max(sizes),"PASS")
