# SPDX-License-Identifier: GPL-3.0-only

"""Create deterministic mesh fixtures in Blender background mode."""
from pathlib import Path
import sys

import bpy

only_missing = '--missing-only' in sys.argv
base=Path(__file__).resolve().parents[1]/'test-output'
base.mkdir(exist_ok=True)
bpy.ops.wm.read_factory_settings(use_empty=True)
s=bpy.context.scene
s.frame_start=1
s.frame_end=13
s.render.fps=30
bpy.ops.mesh.primitive_cube_add(size=1)
obj=bpy.context.object
for t,x,angle in [(1,0,0),(7,.38,.38),(13,.7,1.15)]:
    obj.location.x=x
    obj.rotation_euler.z=angle
    obj.keyframe_insert(data_path='location',frame=t)
    obj.keyframe_insert(data_path='rotation_euler',frame=t)
s.frame_set(1)
if not only_missing or not (base / 'travel.glb').exists():
    bpy.ops.export_scene.gltf(filepath=str(base/'travel.glb'),export_format='GLB',export_animations=True)
obj.shape_key_add(name='Basis')
key=obj.shape_key_add(name='Taper')
for vert in key.data:
    if vert.co.z>0:
        vert.co.z*=1.9
        vert.co.x*=.25
for t,x in [(1,0.),(7,1.),(13,.4)]:
    key.value=x
    key.keyframe_insert(data_path='value',frame=t)
if not only_missing or not (base / 'deform.abc').exists():
    bpy.ops.wm.alembic_export(filepath=str(base/'deform.abc'),start=1,end=13,as_background_job=False)
