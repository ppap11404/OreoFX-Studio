# SPDX-License-Identifier: GPL-3.0-only
"""Blender 5.3 headless pass. Import Sculta --scene GLB, weld each part,
bake contact shading into vertex colors, assign PBR + Oreo remap classes,
rig moving parts and export the merged, self-contained animated GLB.
Use Blender --background --factory-startup --python finish.py -- Catenary source_dir output_dir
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
parser.add_argument("asset",choices=("Catenary",))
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
scene.frame_end=55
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

paint.update({
    "copper":("C5723E",.39,.61,0),"coil":("F3A45F",.34,.68,0),
    "enamel":("E3E4D8",.36,.27,0),"ceramic":("A8B4B4",.29,.18,0),
    "insulator":("2F5059",.37,.32,0),"ember":("F29150",.35,.16,2),
    "arc":("9CD8FF",.24,.22,2),"electric":("3C97F4",.28,.19,2),
    "steel":("B5C1C3",.35,.57,0),"iron":("505B62",.53,.42,0),
    "burnt":("59302E",.62,.19,0),"nickel":("D9D9BF",.31,.65,0),
    "zinc":("CBC2A7",.53,.25,0),"paving":("B4AB99",.76,.09,0),
})
axes={"Base":((0,0,0),None),"Anvil":((0,0,6.071),"Base"),
      "Jaws":((0,0,6.327),"Anvil"),"Core":((0,0,7.021),"Anvil")}
sockets=[
    ("Anode",(-1.219,-.181,8.895),"Jaws"),
    ("Cathode",(1.219,.181,8.895),"Jaws"),
    ("Corona",(0,0,9.329),"Core"),
    ("Feed",(-.717,.738,7.726),"Core"),
    ("Coupler",(0,0,6.49),"Anvil"),
    ("Junction",(-1.392,1.117,2.733),"Base"),
    ("Earth",(0,0,.04),"Base")]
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
distance=.52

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


# Elevation before the first discharge, recoil on each double stroke.
animate("Anvil",[(f,(0,0,z),(0,0,0)) for f,z in [
    (0,0),(2,.012),(6,.12),(8,.185),(9,.13),(12,.18),
    (13,.12),(16,.134),(19,.192),(20,.139),(25,.177),
    (27,.14),(31,.22),(32,.152),(35,.207),(36,.144),
    (39,.21),(40,.137),(42,.096),(45,.058),(49,.008),(55,0)]])
animate("Jaws",[(f,(0,0,0),(0,0,yaw)) for f,yaw in [
    (0,54),(2,52),(5,28),(8,13),(12,-5),(19,-13),(23,-17),(29,-9),
    (35,4),(40,11),(45,21),(51,46),(55,54)]])
animate("Core",[(f,(0,0,z),(0,0,spin)) for f,z,spin in [
    (0,0,0),(4,.04,5),(8,.16,12),(12,.071,17),(19,.142,26),
    (24,.045,36),(31,.164,43),(36,.113,52),(39,.187,58),
    (44,.095,62),(50,.028,70),(55,0,75)]])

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
    ob.rotation_euler=(Vector((0,0,4.25))-Vector(pos)).to_track_quat("-Z","Y").to_euler()
light("Key",(-7,5,11),1680,(1.0,.92,.78),5.)
light("Rim",(5,-7,9),1720,(.62,.83,1.),4.5)
light("Bounce",(4,4,3),295,(.87,.90,1.),6.)
camera=bpy.data.cameras.new("Shop camera")
camera.type="ORTHO"
camera.ortho_scale=12.5
cam=bpy.data.objects.new("Shop camera",camera)
scene.collection.objects.link(cam)
center=Vector((0,0,4.51))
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
