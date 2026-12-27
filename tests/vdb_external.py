# SPDX-License-Identifier: GPL-3.0-only
"""Independent OpenVDB fixture for the Rust import test, run in a fresh folder."""
import os
import sys
from pathlib import Path

if os.name == "nt":
    shared = Path(sys.executable).resolve().parents[3] / "blender.shared"
    if shared.is_dir():
        _dll = os.add_dll_directory(str(shared))

import numpy as np
try:
    import openvdb as vdb
except ModuleNotFoundError:
    import pyopenvdb as vdb

for index in range(3):
    # The arrays stay in place. All movement comes from per-frame transforms.
    grids = []
    for name, value in (("effect.smoke", 0.5), ("heat", 1300.0), ("fire", 0.35)):
        field = vdb.FloatGrid()
        field.name = name
        transform = vdb.createLinearTransform(voxelSize=0.25)
        transform.postTranslate((2.0 * index, 0.0, 1.0 * index))
        field.transform = transform
        field.copyFromArray(np.full((5, 5, 5), value, dtype=np.float32))
        grids.append(field)
    path = Path(f"external_{index}.vdb")
    assert not path.exists()
    vdb.write(str(path), grids)
