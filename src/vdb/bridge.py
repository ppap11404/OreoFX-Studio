# SPDX-License-Identifier: GPL-3.0-only
"""OpenVDB worker for Oreo FX. Only the two ASCII names below reach native file IO.

Rust starts an isolated Blender Python once per transfer. Each JSON command
and status line may be followed by exact-length, x-fastest RGBA8 buffers.
"""

import itertools
import json
import math
import os
import sys
from pathlib import Path

SOURCE = "source.vdb"
OUTPUT = "output.vdb"
SCHEMA = "oreofx.rgba8.v1"
MAX_VOXELS = 512**3
MAX_BYTES = 1024**3
MAX_AXIS = 8192
ALIASES = {
    "density": ("density", "smoke", "soot", "fog"),
    "temperature": ("temperature", "temp", "heat"),
    "flame": ("flame", "flames", "fire", "emission"),
    "fuel": ("fuel",),
    "oreofx_marker": ("oreofx_marker",),
    "oreofx_path": ("oreofx_path",),
}


def load_modules():
    global np, vdb, _dll
    exe = Path(sys.executable).resolve()
    if os.name == "nt" and len(exe.parents) >= 4:
        deps = exe.parents[3] / "blender.shared"
        if deps.is_dir():
            _dll = os.add_dll_directory(str(deps))
    import numpy as np
    try:
        import openvdb as vdb
    except ModuleNotFoundError:
        import pyopenvdb as vdb


def bbox(grid):
    """Check before densifying. A small sparse file can span billions of cells."""
    info = grid.metadata
    if (info.get("file_mem_bytes", 0) > MAX_BYTES or
            info.get("file_voxel_count", 0) > MAX_VOXELS):
        raise ValueError("单个 VDB 通道过大，请先裁切或降低采样率")
    if not grid.transform.isLinear:
        raise ValueError("请先将非线性 VDB 转为规则体素")
    if "file_bbox_min" in info and "file_bbox_max" in info:
        a, b = info["file_bbox_min"], info["file_bbox_max"]
    else:
        a, b = vdb.read(SOURCE, grid.name).evalActiveVoxelBoundingBox()
    return check_box(a, b)


def check_box(a, b):
    lo = np.asarray(a, dtype=np.int64)
    hi = np.asarray(b, dtype=np.int64)
    if lo.shape != (3,) or hi.shape != (3,):
        raise ValueError("VDB 包围盒数据无效")
    dim = hi - lo + 1
    if (dim <= 0).any():
        return None
    if ((np.abs(lo) > 2**30).any() or (np.abs(hi) > 2**30).any()
            or dim.max() > MAX_AXIS or math.prod(map(int, dim)) > MAX_VOXELS):
        raise ValueError("VDB 有效区域超过 512³ 体素预算，请先裁切或降低采样率")
    return lo, hi


def channels():
    metas = vdb.readAllGridMetadata(SOURCE)
    if len(metas) > 128:
        raise ValueError("VDB 通道数超过 128")
    result = {}
    for key, aliases in ALIASES.items():
        path = key == "oreofx_path"
        valid = [g for g in metas
                 if (g.valueTypeName in ("vec3s", "vec3d") if path else
                     g.valueTypeName in ("float", "double", "int32", "int64"))
                 and g.gridClass != vdb.GridClass.LEVEL_SET]
        # Some exporters add a namespace, e.g. shape.density. Prefer an
        # exact match if multiple channels have the same suffix.
        for suffix in (False, True):
            for alias in aliases:
                for g in valid:
                    name = g.name.strip().lower()
                    if name == alias or (suffix and name.endswith(
                            tuple(sep + alias for sep in "/.:_"))):
                        result[key] = g
                        break
                if key in result:
                    break
            if key in result:
                break
    if not any(s in result for s in ("density", "temperature", "flame")):
        fog = [g for g in metas if g.gridClass == vdb.GridClass.FOG_VOLUME
               and g.valueTypeName in ("float", "double")]
        if len(fog) != 1:
            raise ValueError("需要 density、temperature、flame 或唯一的标量雾体积")
        result["density"] = fog[0]
    return result


def is_native(items):
    metadata = vdb.readMetadata(SOURCE)
    grid = metadata.get("oreofx:grid")
    return (metadata.get("oreofx:schema") == SCHEMA
            and metadata.get("oreofx:up") == "Z"
            and metadata.get("oreofx:domain") == "[-1,1]"
            and isinstance(grid, int) and 0 < grid <= 512
            and all(key in items and items[key].name == key and
                    items[key].valueTypeName == ("vec3s" if key == "oreofx_path" else "float")
                    for key in ALIASES))


def inspect():
    items = channels()
    native = is_native(items)
    corners = []
    for g in items.values():
        box = bbox(g)
        if box is None:
            continue
        lo, hi = box
        limits = zip(lo - 0.5, hi + 0.5)
        corners.extend(g.transform.indexToWorld(p) for p in itertools.product(*limits))
    if native:
        # The simulator has a persistent, known domain. A single active
        # spark in a corner must not expand to fill the entire frame.
        return dict(native=True, bounds=[-1, -1, -1, 1, 1, 1])
    if not corners:
        return dict(native=False, bounds=None)
    world = np.array(corners, dtype=float)
    if not np.isfinite(world).all():
        raise ValueError("VDB 变换矩阵无效")
    return dict(native=False, bounds=[*world.min(axis=0), *world.max(axis=0)])


def resample_axis(a, axis, pos):
    """Linear sampling against a black background, with edge coverage."""
    first = np.floor(pos).astype(np.int32)
    t = (pos - first).astype(np.float32)
    count = a.shape[axis]
    shape = [1] * a.ndim
    shape[axis] = len(pos)
    result = np.zeros(a.shape[:axis] + (len(pos),) + a.shape[axis + 1:], np.float32)
    for index, weight in ((first, 1 - t), (first + 1, t)):
        weight *= (index >= 0) & (index < count)
        values = np.take(a, index, axis=axis, mode="clip")
        values *= weight.reshape(shape)
        result += values
        del values
    return result


def affine(a, step, start, n):
    # General affine transform, including rotation and shear. Bounded slabs
    # keep index and interpolation work arrays independent of scene depth.
    extra = a.shape[3:]
    result = np.zeros((n, n, n) + extra, np.float32)
    y, z = np.ogrid[:n, :n]
    yz = np.asarray([start[i] + step[i, 1]*y + step[i, 2]*z for i in range(3)])
    for layer in range(n):
        p = yz + layer * step[:, 0, None, None]
        if any(p[i].max() <= -1 or p[i].min() >= a.shape[i] for i in range(3)):
            continue
        base = np.floor(p).astype(np.int64)
        frac = (p - base).astype(np.float32)
        for pick in itertools.product((0, 1), repeat=3):
            weight = np.ones((n, n), np.float32)
            idx = []
            for i, bit in enumerate(pick):
                k = base[i] + bit
                weight *= (k >= 0) & (k < a.shape[i])
                weight *= frac[i] if bit else 1 - frac[i]
                idx.append(np.clip(k, 0, a.shape[i]-1))
            sample = a[tuple(idx)]
            result[layer] += sample * (weight[..., None] if extra else weight)
    return result


def sample(meta, start, pitch, n):
    # Native and external grids can have different transforms within a file.
    # All are sampled in the same world-space box across the entire clip.
    bbox(meta)
    grid = vdb.read(SOURCE, meta.name)
    actual = check_box(*grid.evalActiveVoxelBoundingBox())
    extra = (3,) if grid.valueTypeName.startswith("vec3") else ()
    if actual is None:
        return np.zeros((n, n, n) + extra, np.float32)
    lo, hi = actual
    if extra and math.prod(map(int, hi - lo + 1)) * 12 > MAX_BYTES:
        raise ValueError("VDB 路径通道过大，请降低采样率")
    transform = grid.transform
    base = np.asarray(transform.worldToIndex(tuple(start)), dtype=float)
    step = np.stack([np.asarray(transform.worldToIndex(tuple(start + v))) - base
                     for v in np.eye(3) * pitch], axis=1)
    if (not np.isfinite(step).all() or not np.isfinite(base).all()
            or np.abs(step).max() > 1e10 or np.abs(base).max() > 1e13):
        raise ValueError("VDB 空间尺度不兼容")
    if np.allclose(base, 0, atol=1e-6) and np.allclose(step, np.eye(3), atol=1e-7, rtol=0):
        data = np.zeros((n, n, n) + extra, np.float32)
        grid.copyToArray(data)
    else:
        data = np.empty(tuple(map(int, hi - lo + 1)) + extra, np.float32)
        grid.copyToArray(data, ijk=tuple(map(int, lo)))
        base -= lo
        if np.max(np.abs(step - np.diag(np.diag(step)))) < 1e-9:
            # Downsize larger dimensions first. This also handles nonuniform
            # scales and mirrored transforms without creating a giant cube.
            for i in sorted(range(3), key=lambda k: -data.shape[k]):
                pos = np.clip(base[i] + np.arange(n) * step[i, i], -2, data.shape[i]+1)
                data = resample_axis(data, i, pos)
        else:
            data = affine(data, step, base, n)
    return np.nan_to_num(data, copy=False, nan=0., posinf=0., neginf=0.)


def file_view(rgba, y_up=False):
    # Studio x-fastest storage is [z, y, x, channel] and Y-up.
    # OpenVDB's numpy interface expects [x, y, z, channel]. Blender is
    # Z-up, so the world rotation is (x, y, z) -> (x, -z, y).
    return rgba.transpose(2, 1, 0, 3) if y_up else rgba[::-1].transpose(2, 0, 1, 3)


def encode(data, scale):
    np.clip(data, 0., 1. / scale, out=data)
    data *= scale
    np.sqrt(data, out=data)
    data *= 255
    np.rint(data, out=data)
    return data


def decode_file(n, domain, y_up):
    start = np.array(domain[:3])
    pitch = domain[3]
    main = np.zeros((n, n, n, 4), np.uint8)
    trail = np.empty_like(main)
    trail[...] = (128, 128, 128, 0)
    items = channels()
    native = is_native(items)
    y_up = y_up and not native
    rgba, history = file_view(main, y_up), file_view(trail, y_up)

    def get(key):
        return sample(items[key], start, pitch, n)

    if "density" in items:
        rgba[..., 0] = encode(get("density"), 0.5)
    if "flame" in items:
        flame = get("flame")
        np.clip(flame, 0, 1, out=flame)
        history[..., 3] = np.rint(flame * 255.)
        if "temperature" not in items:
            rgba[..., 1] = encode(flame * 1.8, 0.33)
        if not native:
            # External fire caches often have no smoke in the hottest cells.
            np.maximum(rgba[..., 0], encode(flame, 0.45), out=rgba[..., 0],
                       casting="unsafe")
        del flame
    if "temperature" in items:
        heat = get("temperature")
        if not native and heat.max() > 100:
            # Absolute temperatures in Kelvin rather than relative intensities.
            heat -= 300.
            heat /= 1000.
        if "density" not in items and "flame" not in items:
            rgba[..., 0] = encode(heat * 0.48, 0.5)
        rgba[..., 1] = encode(heat, 0.33)
        del heat
    for key, channel in (("fuel", 2), ("oreofx_marker", 3)):
        if key in items:
            rgba[..., channel] = encode(get(key), 0.5)
    if "oreofx_path" in items:
        path = get("oreofx_path")
        components = [(0, 1), (1, 1), (2, 1)] if y_up else [(0, 1), (2, 1), (1, -1)]
        for i, (k, sign) in enumerate(components):
            val = path[..., k]
            np.clip(val, -1, 1, out=val)
            val *= sign * 382.5
            val += 128
            np.rint(val, out=val)
            history[..., i] = np.clip(val, 0, 255)
    return main, trail


def write_file(raw, trail, n):
    fields = file_view(raw)
    history = file_view(trail) if trail is not None else None
    transform = vdb.createLinearTransform(voxelSize=2.0/n)
    transform.postTranslate((-1. + 1./n,) * 3)
    grids = []

    def append(name, data):
        grid = vdb.FloatGrid() if data.ndim == 3 else vdb.Vec3SGrid()
        grid.name = name
        grid.creator = "Oreo FX Studio"
        grid.transform = transform
        if name in ("density", "flame"):
            grid.gridClass = vdb.GridClass.FOG_VOLUME
        if name == "oreofx_path":
            grid.vectorType = vdb.VectorType.CONTRAVARIANT_RELATIVE
        grid.copyFromArray(np.ascontiguousarray(data))
        grids.append(grid)

    for k, (name, scale) in enumerate((("density", 0.5), ("temperature", 0.33),
                                       ("fuel", 0.5), ("oreofx_marker", 0.5))):
        val = np.ascontiguousarray(fields[..., k], dtype=np.float32)
        val *= 1. / 255.
        np.square(val, out=val)
        val /= scale
        append(name, val)
        del val
    if history is not None:
        flame = np.ascontiguousarray(history[..., 3], dtype=np.float32)
        flame *= 1./255.
    else:
        # A caller with no combustion history still gets a usable emission grid.
        flame = np.ascontiguousarray(fields[..., 1], dtype=np.float32)
        flame *= 1./255.
        np.square(flame, out=flame)
    append("flame", flame)
    del flame
    if history is not None and any((history[..., i] != 128).any() for i in range(3)):
        path = np.empty((n, n, n, 3), np.float32)
        for i, (k, sign) in enumerate(((0, 1), (2, -1), (1, 1))):
            path[..., i] = history[..., k]
            path[..., i] -= 128
            path[..., i] *= sign / 382.5
        append("oreofx_path", path)
        del path
    else:
        # An empty field still belongs to the native six-grid schema. A
        # one-voxel zero input creates a sparse tree with no active leaves.
        append("oreofx_path", np.zeros((1, 1, 1, 3), dtype=np.float32))
    vdb.write(OUTPUT, grids, metadata={"oreofx:schema": SCHEMA, "oreofx:grid": n,
                                      "oreofx:up": "Z", "oreofx:domain": "[-1,1]"})


def read_rgba(src, n):
    data = np.empty((n, n, n, 4), np.uint8)
    if src.readinto(memoryview(data).cast("B")) != data.nbytes:
        raise EOFError("体素缓冲区不完整")
    return data


def serve():
    src, dst = sys.stdin.buffer, sys.stdout.buffer

    def status(info):
        dst.write((json.dumps(info, allow_nan=False) + "\n").encode())
        dst.flush()

    for command in src:
        try:
            req = json.loads(command)
            op = req["op"]
            if op == "init":
                load_modules()
                version = vdb.LIBRARY_VERSION
                if isinstance(version, tuple):
                    version = ".".join(map(str, version))
                status({"version": str(version)})
            elif op == "inspect":
                status(inspect())
            elif op in ("read", "write"):
                n = req["grid"]
                if not isinstance(n, int) or not 1 <= n <= 512:
                    raise ValueError("网格分辨率无效")
                if op == "write":
                    main = read_rgba(src, n)
                    trail = read_rgba(src, n) if req["history"] else None
                    write_file(main, trail, n)
                    status({"ok": True})
                else:
                    main, trail = decode_file(n, req["domain"], req["y_up"])
                    status({"ok": True})
                    dst.write(memoryview(main).cast("B"))
                    dst.write(memoryview(trail).cast("B"))
                    dst.flush()
                del main, trail
            else:
                raise ValueError("未知 VDB 请求")
        except Exception as exc:
            status({"error": (type(exc).__name__ + ": " + str(exc))[:600]})
            return


if __name__ == "__main__":
    serve()
