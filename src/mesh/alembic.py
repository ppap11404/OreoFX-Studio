# SPDX-License-Identifier: GPL-3.0-only

"""Blender background bridge. Evaluate world transforms and Alembic deformation."""
import bpy, sys, struct, array
src, dst, fps = sys.argv[sys.argv.index("--")+1:]
bpy.ops.wm.read_factory_settings(use_empty=True)
scene=bpy.context.scene
scene.render.fps=int(fps)
scene.render.fps_base=1
if 'FINISHED' not in bpy.ops.wm.alembic_import(filepath=src,as_background_job=False,set_frame_range=True):
    raise RuntimeError("Alembic import failed")
objects=[o for o in scene.objects if o.type=='MESH']
if not objects:
    raise ValueError("ABC has no polygon mesh")
first,last=scene.frame_start,scene.frame_end
if not 1<=last-first+1<=20480:
    raise ValueError("ABC frame range exceeds 20480")
with open(dst,'wb') as out:
    for f in range(first,last+1):
        scene.frame_set(f)
        graph=bpy.context.evaluated_depsgraph_get()
        vs=array.array('f')
        ids=array.array('I')
        for ob in objects:
            obj=ob.evaluated_get(graph)
            m=obj.to_mesh()
            try:
                m.calc_loop_triangles()
                base=len(vs)//3
                if base+len(m.vertices)>600000 or len(ids)//3+len(m.loop_triangles)>200000:
                    raise ValueError("Simplify mesh to 200000 triangles")
                for v in m.vertices:
                    x,y,z=obj.matrix_world@v.co
                    vs.extend((x,z,-y))
                for tri in m.loop_triangles:
                    ids.extend(i+base for i in tri.vertices)
            finally:
                obj.to_mesh_clear()
        if out.tell()+8+4*(len(vs)+len(ids))>192*1024*1024:
            raise ValueError("ABC exceeds 192 MiB baked geometry")
        out.write(struct.pack('<II',len(vs)//3,len(ids)//3))
        vs.tofile(out)
        ids.tofile(out)
