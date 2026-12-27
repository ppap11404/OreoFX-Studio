# SPDX-License-Identifier: GPL-3.0-only
"""Blender background acceptance check for a Studio VDB. No original scene needed."""

from pathlib import Path
import sys

import bpy
import openvdb as vdb

path = Path(sys.argv[sys.argv.index("--")+1]).resolve()
assert path.is_file(), path
volume = bpy.data.volumes.new("Studio smoke")
volume.filepath = str(path)
volume.grids.load()
assert volume.grids.is_loaded, volume.grids.error_message
grids = {g.name: g.data_type for g in volume.grids}
for name in ("density", "temperature", "flame", "fuel", "oreofx_marker"):
    assert grids.get(name) == "FLOAT", grids
assert grids.get("oreofx_path") == "VECTOR_FLOAT", grids
print("Blender volume", grids)
if str(path).isascii():
    fields = {g.name: g for g in vdb.readAllGridMetadata(str(path))}
    n = vdb.readMetadata(str(path))["oreofx:grid"]
    for name, field in fields.items():
        assert all(abs(a-2./n)<1e-6 for a in field.transform.voxelSize()), name
        pos = field.transform.indexToWorld((0, 0, 0))
        assert all(abs(a+1.-1./n)<1e-6 for a in pos), name
    grid = vdb.read(str(path), "density")
    assert grid.gridClass == vdb.GridClass.FOG_VOLUME
    print("Grid size", n, "occupied", grid.activeVoxelCount(),
          "domain", grid.evalActiveVoxelBoundingBox())
bpy.data.volumes.remove(volume)
print("Blender + OpenVDB PASS")
