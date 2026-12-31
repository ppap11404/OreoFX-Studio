# SPDX-License-Identifier: GPL-3.0-only
"""Validate a fresh Workbench bake through a user-selected Oreo Forge (no game)."""

import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import sys


def require(condition, detail):
    if not condition:
        raise ValueError(detail)


def verify_input(folder, tier):
    # Treat the receipt as data, never as permission to follow arbitrary paths.
    expected = tier["files"]
    actual = set()
    for path in folder.rglob("*"):
        require(not path.is_symlink() and path.resolve().is_relative_to(folder),
                f"Redirected path {path}")
        if path.is_file():
            name = path.relative_to(folder).as_posix()
            require(name in expected, f"Unexpected file {path}")
            info = expected[name]
            require(path.stat().st_size == info["bytes"] <= 16 << 20, f"Invalid size {path}")
            require(hashlib.sha256(path.read_bytes()).hexdigest() == info["sha256"],
                    f"Changed file {path}")
            actual.add(name)
    require(actual == set(expected), f"Missing files in {folder}")


def check(studio, folder, tier, effect, package):
    verify_input(folder, tier)

    def rpc(method, **params):
        request = {"jsonrpc": "2.0", "id": 1, "method": method, "params": params}
        p = subprocess.run(
            [str(studio), "--mod", str(folder), "--rpc", "-"],
            input=(json.dumps(request) + "\n").encode("utf-8"), capture_output=True,
            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0), timeout=180)
        require(p.returncode == 0, (method, p.returncode, p.stderr[-800:], p.stdout[-800:]))
        data = json.loads(p.stdout)
        require(data.get("id") == 1 and "result" in data, (method, data.get("error")))
        return data["result"]

    validated = rpc("fx.validate")
    require(validated["ok"] and effect in validated["effects"], "Effect rejected")
    index = rpc("project.index")
    inspected = rpc("fx.inspect")
    require(not inspected["missing"] and inspected["revision"] == index["revision"],
            "Changed project or missing resources")
    profiles = [rpc("fx.profile", effect=effect, quality=q) for q in range(3)]
    for p in profiles:
        require(not p["overInstanceBudget"] and not p["overVisitBudget"], "Over runtime budget")
    result = {"validated": validated, "profiles": profiles, "revision": index["revision"]}
    if package:
        built = rpc("pack.build", base=index["revision"])
        checked = rpc("pack.verify", id=built["id"])
        require(checked["verified"] and checked["id"] == built["id"], "Invalid .oreopak")
        # Forge compiles the two plugin manifests into OGC. All visual inputs
        # must arrive byte for byte, including optional high-resolution pages.
        for name, info in tier["files"].items():
            if not name.startswith("Plugins/"):
                require(checked["files"].get(name) == info, f"Pack mismatch {name}")
        result["package"] = {"verified": True, "id": checked["id"], "path": built["path"],
                             "bytes": checked["bytes"], "files": checked["fileCount"]}
    return result


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--studio", required=True, type=Path, help="Trusted OreoStudio.exe")
    ap.add_argument("--bake", required=True, type=Path, help="Folder containing Bake.json")
    ap.add_argument("--tier", choices=["high", "medium", "low"], action="append")
    ap.add_argument("--pack", action="store_true", help="Build and verify local .oreopak files")
    args = ap.parse_args()
    studio = args.studio.resolve(strict=True)
    require(studio.is_file() and studio.name.lower() == "oreostudio.exe", "Expected OreoStudio.exe")
    root = args.bake.resolve(strict=True)
    report = json.loads((root / "Bake.json").read_bytes())
    require(report["schema"] == "oreofx.bake/1", "Expected Workbench BattleFX bake")
    result = {}
    for name in args.tier or list(report["tiers"]):
        require(name in ["high", "medium", "low"] and name in report["tiers"], "Invalid tier")
        folder = root / name
        require(folder.is_dir() and folder.resolve() == folder, f"Missing or redirected {folder}")
        result[name] = check(studio, folder, report["tiers"][name], report["effect"], args.pack)
    require(result, "No tiers to inspect")
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as exc:
        print(f"Forge validation failed: {exc}", file=sys.stderr)
        sys.exit(1)
