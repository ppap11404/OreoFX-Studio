# SPDX-License-Identifier: GPL-3.0-only
"""Blender 5.3 headless pass. Import Sculta --scene GLB, weld each part,
bake contact shading into vertex colors, assign PBR + Oreo remap classes,
rig moving parts and export the merged, self-contained animated GLB.
Use Blender --background --factory-startup --python finish.py -- Ardent source_dir output_dir
"""
import argparse
import math
import sys
import struct
import zlib
from collections import defaultdict
from math import cos, sin, pi, radians
from pathlib import Path

import bpy
from mathutils import Vector
from mathutils.bvhtree import BVHTree

parser=argparse.ArgumentParser()
parser.add_argument("asset",choices=("Ardent","Breakwater","Kestrel"))
parser.add_argument("source",type=Path)
parser.add_argument("dest",type=Path)
parser.add_argument("--render",action="store_true")
args=parser.parse_args(sys.argv[sys.argv.index("--")+1:])
name=args.asset
folder=args.source.resolve()
out=args.dest.resolve()
out.mkdir(exist_ok=True,parents=True)
bpy.ops.wm.read_factory_settings(use_empty=True)
scene=bpy.context.scene
scene.render.fps=30
scene.frame_start=0
scene.frame_end={"Ardent":28,"Breakwater":59,"Kestrel":47}[name]
scene.render.film_transparent=True

# display sRGB, roughness, metallic, swatch (0 dark / 1 team / 2 unlit / 3 team lamp)
paint={
    "black":("151419",.69,.16,0),
    "shadow":("29292C",.67,.20,0),
    "carbon":("383B40",.59,.43,0),
    "dark":("272930",.52,.37,0),
    "rubber":("262329",.85,.04,0),
    "track":("565352",.54,.61,0),
    "rim":("727579",.49,.55,0),
    "steel":("B6B8BB",.40,.59,0),
    "green":("8C8265",.57,.23,0),
    "sage":("B8AA88",.53,.22,0),
    "team":("E74733",.46,.29,1),
    "scarlet":("A62B25",.55,.28,1),
    "ivory":("E9DBB9",.43,.31,0),
    "brass":("D49D52",.47,.53,0),
    "cyan":("75E5FA",.31,.08,2),
    "redlight":("FF4526",.30,.08,2),
    "lamp":("FFE79E",.31,.04,2),
    "hot":("FFB449",.30,.08,3),
    "oxide":("853B32",.63,.24,0),
    "navy":("475669",.56,.30,0),
    "slate":("63748A",.55,.29,0),
    "ice":("B3C4CC",.49,.27,0),
    "blue":("658BB2",.48,.23,1),
    "deck":("697786",.62,.30,0),
    "chalk":("D4DADD",.58,.20,0),
    "glass":("3A6777",.25,.32,0),
    "copper":("9C5F3F",.48,.40,0),
    "sand":("D8B46C",.52,.20,0),
    "yellow":("F1B539",.47,.25,0),
    "concrete":("A59C8D",.83,.02,0),
}
axes={}
sockets=[]
# Each pivot and attachment is specified in the untransformed Sculta frame.
if name=="Ardent":
    axes={"Hull":((0,0,0),None),"Turn":((0,-.38,1.65),"Hull"),
          "GunL":((-.595,1.41,2.15),"Turn"),"GunR":((.595,1.41,2.15),"Turn")}
    for short,d in (("L",-1),("R",1)):
        sockets.append(("Muzzle_"+short,(d*.595,5.695,2.15),"Gun"+short))
        sockets.append(("Vent_"+short,(d*1.23,-3.15,1.17),"Hull"))
    sockets.append(("Command",(0,-.48,2.76),"Turn"))

elif name=="Kestrel":
    axes={"KBase":((0,0,0),None),"Legs":((-.91,0,.93),"KBase"),
          "Lift":((0,0,3.58),"KBase"),"Cabin":((0,0,5.58),"KBase"),
          "Dish":((0,-.16,7.76),"KBase")}
    sockets=[
        ("Charge",(-.98,.98,1.29),"Legs"),
        ("Relay",(-.825,.909,4.973),"Lift"),
        ("Bearing",(0,-.16,7.73),"Cabin"),
        ("Receiver",(-.052,1.103,9.102),"Dish"),
        ("Impact",(3.17,1.12,.09),"KBase"),
        ("Dust",(0,0,.08),"KBase")]

elif name=="Breakwater":
    axes={"Ship":((0,0,0),None),"Fore":((0,3.917,1.025),"Ship"),
          "Scan":((0,.714,3.141),"Ship")}
    sockets=[
        ("Impact",(-1.324,.115,.027),"Ship"),
        ("Opposite",(1.324,.115,.027),"Ship"),
        ("Bow",(0,6.083,.015),"Ship"),
        ("Bridge",(0,1.786,2.22),"Ship"),
        ("Magazine",(0,2.697,1.038),"Ship"),
        ("Funnel",(0,-.865,2.477),"Ship"),
        ("Landing",(0,-4.576,.92),"Ship"),
        ("Radar",(0,.714,3.794),"Scan")]
    for short,d in (("L",-1),("R",1)):
        sockets.append(("Wake_"+short,(.796*d,-5.921,.012),"Ship"))
        sockets.append(("Muzzle_"+short,(.154*d,5.731,1.34),"Fore"))

def linear(c):
    c/=255.
    return c/12.92 if c<=.04045 else ((c+.055)/1.055)**2.4

def rgb(s):
    return tuple(linear(b) for b in bytes.fromhex(s))

def swatches(path):
    # Four unambiguous, noninterpolating UV islands. The first component
    # remaps ownership, the second disables normal scene lighting.
    def chunk(tag,buf):
        return struct.pack(">I",len(buf))+tag+buf+struct.pack(">I",zlib.crc32(tag+buf))
    palette=[(0,0,0),(255,0,0),(0,255,0),(255,255,0)]
    row=bytes([0])+b"".join(bytes(c)*8 for c in palette)
    png=b"\x89PNG\r\n\x1a\n"+chunk(b"IHDR",struct.pack(">IIBBBBB",32,8,8,2,0,0,0))
    path.write_bytes(png+chunk(b"IDAT",zlib.compress(row*8))+chunk(b"IEND",b""))

def material(kind):
    hexcode,roughness,metallic,swatch=paint[kind]
    mat=bpy.data.materials.new(kind)
    mat.use_nodes=True
    color=rgb(hexcode)
    mat.diffuse_color=(*color,1.)
    node=mat.node_tree.nodes.get("Principled BSDF")
    node.inputs["Metallic"].default_value=metallic
    node.inputs["Roughness"].default_value=roughness
    node.inputs["Base Color"].default_value=(1.,1.,1.,1.)
    vertex=mat.node_tree.nodes.new("ShaderNodeVertexColor")
    vertex.layer_name="Surface"
    vertex.location=(-490,350)
    mat.node_tree.links.new(vertex.outputs["Color"],node.inputs["Base Color"])
    if swatch==2:
        node.inputs["Emission Color"].default_value=(*color,1.)
        node.inputs["Emission Strength"].default_value=.95
    return mat

# Extract analytic faces from the verified white model. Collapse only
# within a part: neighboring panels must retain a crisp separate silhouette.
status=bpy.ops.import_scene.gltf(filepath=str(folder/f"{name}.white.glb"),merge_vertices=False)
assert "FINISHED" in status
groups=defaultdict(lambda:[[],[],[]])
all_points=[]
all_faces=[]
for ob in sorted(bpy.context.scene.objects,key=lambda o:o.name):
    if ob.type!="MESH":continue
    group,kind,label=ob.name.split("__",2)
    assert group in axes and kind in paint,(group,kind)
    points,faces,slots=groups[group]
    m=ob.matrix_world
    lookup={}
    vertices=[]
    for vert in ob.data.vertices:
        co=m@vert.co
        k=tuple(round(c,6) for c in co)
        if k not in lookup:
            lookup[k]=len(points)
            points.append(Vector(k))
        vertices.append(lookup[k])
    for poly in ob.data.polygons:
        tri=tuple(vertices[k] for k in poly.vertices)
        if len(set(tri))<3:continue
        a,b,c=(points[k] for k in tri[:3])
        if (b-a).cross(c-a).length_squared<1e-18:continue
        faces.append(tri)
        slots.append(kind)
for ob in list(scene.objects):
    bpy.data.objects.remove(ob,do_unlink=True)
for g,(points,faces,slots) in groups.items():
    offset=len(all_points)
    all_points.extend(points)
    all_faces.extend([tuple(i+offset for i in face) for face in faces])
bvh=BVHTree.FromPolygons(all_points,all_faces,all_triangles=True,epsilon=0.00001)
mats={kind:material(kind) for kind in sorted(set(k for _,_,slots in groups.values() for k in slots))}
objects={}
distance={"Ardent":.52,"Kestrel":.74,"Breakwater":.63}[name]

def ambient(p,n):
    tangent=n.orthogonal().normalized()
    bitangent=n.cross(tangent)
    ao=0.
    for i in range(7):
        a=i*2.39996323
        h=(i+.55)/7.
        r=math.sqrt(1.-h*h)
        direction=n*h+(tangent*cos(a)+bitangent*sin(a))*r
        _,_,_,t=bvh.ray_cast(p+n*.004,direction,distance)
        if t is not None:
            ao+=1.-t/distance
    return max(.25,1.-.107*ao)

for g,(pivot,parent) in axes.items():
    points,faces,slots=groups[g]
    mesh=bpy.data.meshes.new(g+"_welded")
    mesh.from_pydata([v-Vector(pivot) for v in points],[],faces)
    mesh.validate(verbose=True)
    mesh.update()
    assert len(mesh.polygons)==len(slots)
    obj=bpy.data.objects.new(g,mesh)
    scene.collection.objects.link(obj)
    objects[g]=obj
    if parent:
        obj.parent=objects[parent]
    obj.location=Vector(pivot)-(Vector(axes[parent][0]) if parent else Vector())
    palette=sorted(set(slots))
    for key in palette:
        mesh.materials.append(mats[key])
    # UV0 encodes ownership and emissive classes; COLOR_0 carries per-face
    # pigment + cavity shading. No external image references in the GLB.
    uv=mesh.uv_layers.new(name="Owner")
    attr=mesh.color_attributes.new(name="Surface",type="FLOAT_COLOR",domain="CORNER")
    mesh.color_attributes.active_color=attr
    mesh.color_attributes.render_color_index=mesh.color_attributes.active_color_index
    shading={}
    for face,slot in zip(mesh.polygons,slots):
        face.material_index=palette.index(slot)
        n=face.normal.copy()
        color=rgb(paint[slot][0])
        swatch=paint[slot][3]
        for loopno in face.loop_indices:
            v=mesh.loops[loopno].vertex_index
            p=points[v]
            uv.data[loopno].uv=((swatch+.5)/4.,.5)
            cache_key=(v,tuple(round(c,3) for c in n))
            if cache_key not in shading:
                # Inset probes reduce false silhouettes at shared creases.
                inner=p.lerp(face.center+Vector(pivot),.11)
                shade=ambient(inner,n)
                grime=1.-.042*(1.+sin(p.x*9+p.y*6+p.z*3))
                shading[cache_key]=min(1.,(.96+.04*n.z)*shade*grime)
            k=1. if swatch>1 else shading[cache_key]
            attr.data[loopno].color=(*(c*k for c in color),1.)
    # Continuous shading for tubes and pipework, abrupt breaks at folded armor.
    if hasattr(mesh,"set_sharp_from_angle"):
        for face in mesh.polygons: face.use_smooth=True
        mesh.set_sharp_from_angle(angle=radians(32))
    mesh.update()

for label,pt,group in sockets:
    ob=bpy.data.objects.new(label,None)
    ob.empty_display_type="ARROWS"
    ob.empty_display_size=.08
    scene.collection.objects.link(ob)
    ob.parent=objects[group]
    ob.location=Vector(pt)-Vector(axes[group][0])
    objects[label]=ob

def animate(label,keys):
    obj=objects[label]
    origin=obj.location.copy()
    obj.rotation_mode="XYZ"
    for frame,pos,rot in keys:
        obj.location=origin+Vector(pos)
        obj.rotation_euler=tuple(radians(v) for v in rot)
        obj.keyframe_insert(data_path="location",frame=frame)
        obj.keyframe_insert(data_path="rotation_euler",frame=frame)
    for layer in obj.animation_data.action.layers:
        for strip in layer.strips:
            for bag in strip.channelbags:
                for curve in bag.fcurves:
                    for point in curve.keyframe_points:
                        point.interpolation="LINEAR"

if name=="Ardent":
    for group,at in (("GunL",3),("GunR",7)):
        animate(group,[(i,(0,-dy,0),(0,0,0)) for i,dy in (
            (0,0),(at,0),(at+1,.282),(at+2,.32),(at+5,.21),(at+8,.058),(at+11,0),(28,0))])
    animate("Turn",[(i,(0,dy,0),(0,0,0)) for i,dy in (
        (0,0),(3,0),(4,-.062),(7,0),(8,-.062),(12,0),(28,0))])

elif name=="Kestrel":
    # The base remains at grade. Shear the lift at both flanges. The
    # separate cabin and antenna carry angular momentum beyond separation.
    zero=(0,0,0)
    animate("Legs",[(0,zero,zero),(6,zero,zero),
        (8,(0,0,-.038),(-.4,-1.1,0)),(11,zero,(.3,-.8,0)),
        (14,(0,0,-.062),(1.6,-4,-1)),(17,(0,0,-.13),(3,-12,-3)),
        (20,(0,0,-.17),(6,-27,-4)),(23,(0,0,-.4),(7,-49,-8)),
        (26,(0,0,-.596),(8,-76,-11)),(28,(0,0,-.511),(6,-72,-11)),
        (31,(0,0,-.62),(7,-76,-12)),(47,(0,0,-.62),(7,-76,-12))])
    animate("Lift",[(0,zero,zero),(6,zero,zero),
        (8,(-.057,.019,-.069),(-.3,-.7,0)),(11,(-.033,0,-.024),(0,-.7,0)),
        (14,(-.172,-.054,-.095),(1.5,-1.3,-1)),
        (17,(-.48,-.18,-.21),(3,-1.5,-2)),
        (20,(-.97,-.44,-.52),(7,14,-8)),
        (23,(-1.54,-.83,-.99),(10,38,-16)),
        (26,(-2.02,-1.41,-1.34),(14,63,-28)),
        (29,(-2.35,-1.83,-2.192),(15,86,-33)),
        (32,(-2.41,-1.94,-2.068),(15,82,-33)),
        (35,(-2.44,-2.01,-2.194),(15,87,-34)),
        (47,(-2.44,-2.01,-2.194),(15,87,-34))])
    animate("Cabin",[(0,zero,zero),(7,zero,zero),
        (9,(-.052,.01,-.03),(-.4,-.8,0)),(12,(-.043,0,-.021),(0,-.4,0)),
        (14,(-.13,-.065,-.088),(.8,-.17,-.6)),
        (17,(-.113,-.08,-.177),(.1,2.8,-2)),
        (20,(.142,.022,-.39),(-1.8,7.6,-3)),
        (23,(.57,.228,-.914),(-3.9,15.5,-5)),
        (26,(1.047,.466,-1.817),(-6.6,26.9,-6.5)),
        (29,(1.573,.737,-3.051),(-9,41,-7.1)),
        (31,(1.92,.916,-3.982),(-10.7,53.4,-7.5)),
        (33,(2.074,.973,-3.648),(-11.3,58.7,-9.4)),
        (36,(2.22,1.067,-3.855),(-11.7,64.8,-10.9)),
        (39,(2.27,1.118,-3.802),(-11.2,63.2,-10.1)),
        (42,(2.284,1.119,-3.855),(-11.4,64.2,-10.8)),
        (47,(2.284,1.119,-3.855),(-11.4,64.2,-10.8))])
    animate("Dish",[(0,zero,zero),(7,zero,zero),
        (9,(-.082,.025,-.026),(-.4,-.8,0)),(12,(-.058,0,-.021),(0,-.4,0)),
        (14,(-.14,-.09,-.086),(.8,-.17,-.6)),
        (17,(-.002,-.08,-.17),(.1,2.8,-2)),
        (20,(.425,.08,-.399),(-1.8,7.6,-3)),
        (22,(.643,.337,-.431),(-8.9,11.5,-7.1)),
        (25,(.412,.984,-.764),(-33.8,14.8,-22)),
        (28,(.058,1.668,-1.506),(-76,23,-42)),
        (31,(-.279,2.361,-2.711),(-118,26,-59)),
        (34,(-.621,3.048,-4.353),(-157,22,-73)),
        (36,(-.885,3.491,-6.091),(-182,16,-86)),
        (38,(-.91,3.714,-5.93),(-196,8,-96)),
        (41,(-.995,3.886,-6.317),(-213,.8,-104)),
        (43,(-1.01,3.984,-6.308),(-216,-1.1,-106)),
        (47,(-1.018,4.005,-6.381),(-218,-1.34,-107))])

elif name=="Breakwater":
    # A seamless 60-frame orbit. The closing pose follows F59, never
    # duplicate F0. Roll and pitch use different periods and phases.
    orbit=[2*pi*i/60 for i in range(60)]
    animate("Ship",[(i,(0,0,.041*sin(t)),(.42*sin(t*2),1.52*sin(t),0))
                    for i,t in enumerate(orbit)])
    animate("Scan",[(i,(0,0,0),(0,0,6.*i)) for i in range(60)])
    animate("Fore",[(i,(0,0,0),(0,0,7.25*sin(t))) for i,t in enumerate(orbit)])

scene.frame_set(0)
bpy.context.view_layer.update()
bpy.ops.object.select_all(action="DESELECT")
for ob in objects.values():ob.select_set(True)
bpy.context.view_layer.objects.active=next(iter(objects.values()))
print("Rig",name,"parts",len(groups),"source triangles",len(all_faces),"materials",len(mats))
status=bpy.ops.export_scene.gltf(filepath=str(out/f"{name}.glb"),check_existing=False,
    export_format="GLB",use_selection=True,export_texcoords=True,export_normals=True,
    export_materials="EXPORT",export_vertex_color="ACTIVE",export_active_vertex_color_when_no_material=True,
    export_animations=True,export_frame_range=True,export_force_sampling=True,export_animation_mode="SCENE", export_anim_scene_split_object=False,
    export_frame_step=1,export_optimize_animation_size=True,export_morph=False,export_yup=True,
    export_cameras=False,export_lights=False,export_extras=False,export_copyright="Oreo FX Studio contributors, GPL-3.0-only")
assert "FINISHED" in status
swatches(out/f"{name}.mask.png")

# Save a well-lit, orthographic working scene beside the individual white parts.
scene.world=bpy.data.worlds.new("Soft studio")
scene.world.use_nodes=True
scene.world.node_tree.nodes.get("Background").inputs["Color"].default_value=(.57,.69,.84,1)
scene.world.node_tree.nodes.get("Background").inputs["Strength"].default_value=.42
def light(label,pos,energy,color,radius):
    data=bpy.data.lights.new(label,"AREA")
    data.energy=energy
    data.color=color
    data.shape="DISK"
    data.size=radius
    ob=bpy.data.objects.new(label,data)
    scene.collection.objects.link(ob)
    ob.location=pos
    ob.rotation_euler=(Vector((0,0,1.5))-Vector(pos)).to_track_quat("-Z","Y").to_euler()
light("Key",(-7,5,11),1680,(1.0,.92,.78),5.)
light("Rim",(5,-7,9),1720,(.62,.83,1.),4.5)
light("Bounce",(4,4,3),295,(.87,.90,1.),6.)
camera=bpy.data.cameras.new("Shop camera")
camera.type="ORTHO"
camera.ortho_scale={"Ardent":10.7,"Kestrel":12.7,"Breakwater":15.2}[name]
cam=bpy.data.objects.new("Shop camera",camera)
scene.collection.objects.link(cam)
center=Vector({"Ardent":(0,.64,1.32),"Kestrel":(0,0,4.7),"Breakwater":(0,.18,1.1)}[name])
cam.location=center+Vector((-11,14,10))
cam.rotation_euler=(center-cam.location).to_track_quat("-Z","Y").to_euler()
scene.camera=cam
scene.render.resolution_x=896
scene.render.resolution_y=896
scene.render.resolution_percentage=100
scene.view_settings.view_transform="AgX"
scene.view_settings.look="AgX - Medium High Contrast"
scene.render.engine="CYCLES"
scene.cycles.samples=16
scene.cycles.use_denoising=True
prefs=bpy.context.preferences.addons["cycles"].preferences
for backend in ("OPTIX","CUDA"):
    try:
        prefs.compute_device_type=backend
        prefs.get_devices()
        cards=[d for d in prefs.devices if d.type==backend]
        if cards:
            for d in prefs.devices: d.use=d in cards
            scene.cycles.device="GPU"
            break
    except (TypeError,RuntimeError): pass
scene.render.image_settings.file_format="PNG"
scene.render.filepath=str(folder/f"{name}-beauty.png")
bpy.context.preferences.filepaths.save_version=0
bpy.context.preferences.filepaths.file_preview_type="NONE"
bpy.ops.wm.save_as_mainfile(filepath=str(folder/f"{name}.blend"),compress=True)
if args.render:
    bpy.ops.render.render(write_still=True)
