"""Checks exported robots against the rules the web page relies on. Standard library only.

python3 art/robot/check.py web/assets/robot-*.glb
"""
import json
import struct
import sys
from pathlib import Path

PARENTS = {
    "robot": None, "body": "robot", "head": "body", "eye_l": "head", "eye_r": "head", "antenna_light": "head",
    "arm_l": "body", "arm_r": "body", "leg_l": "body", "leg_r": "body", "backpack": "body", "hand_anchor": "body", "core": "backpack",
    **{f"bolt_{i}": "backpack" for i in range(1, 9)},
}
MATERIALS = {"paint", "spark", "bolt", "glass", "shell", "visor", "metal", "glow"}
HEIGHT, MAX_TRIANGLES, MAX_BYTES = 2.65, 12_000, 400_000


def load(path):
    data = path.read_bytes()
    magic, version, _ = struct.unpack_from("<4sII", data)
    size, kind = struct.unpack_from("<I4s", data, 12)
    if magic != b"glTF" or version != 2 or kind != b"JSON":
        raise ValueError("not a glTF 2 binary file")
    return json.loads(data[20:20 + size]), len(data)


def problems(path):
    try:
        doc, size = load(path)
    except (OSError, ValueError, struct.error) as e:
        return [f"cannot be read: {e}"]
    out, nodes = [], doc.get("nodes", [])
    index = {n.get("name"): i for i, n in enumerate(nodes)}
    parent = {c: i for i, n in enumerate(nodes) for c in n.get("children", [])}
    for name, above in PARENTS.items():
        if name not in index:
            out.append(f"part '{name}' is missing")
            continue
        got = nodes[parent[index[name]]].get("name") if index[name] in parent else None
        if got != above:
            out.append(f"part '{name}' sits under '{got}', expected '{above}'")
    low, high, triangles, used = 1e9, -1e9, 0, set()
    names = [m.get("name") for m in doc.get("materials", [])]
    for i, node in enumerate(nodes):
        if "rotation" in node or "scale" in node or "matrix" in node:
            out.append(f"part '{node.get('name')}' has its own rotation or scale; joints must be plain")
        if "mesh" not in node:
            continue
        y, up = 0.0, i
        while up is not None:
            y += nodes[up].get("translation", [0, 0, 0])[1]
            up = parent.get(up)
        for prim in doc["meshes"][node["mesh"]]["primitives"]:
            box = doc["accessors"][prim["attributes"]["POSITION"]]
            low, high = min(low, y + box["min"][1]), max(high, y + box["max"][1])
            triangles += doc["accessors"][prim["indices"]]["count"] // 3
            used.add(names[prim["material"]] if "material" in prim else "none")
    if set(names) != MATERIALS or used != MATERIALS:
        out.append(f"materials are {sorted(map(str, used))}, expected {sorted(MATERIALS)}")
    if abs(high - low - HEIGHT) > 0.02 or abs(low) > 0.01:
        out.append(f"stands from {low:.3f} to {high:.3f}, expected 0 to {HEIGHT}")
    if triangles > MAX_TRIANGLES:
        out.append(f"{triangles} triangles, limit {MAX_TRIANGLES}")
    if size > MAX_BYTES:
        out.append(f"{size} bytes, limit {MAX_BYTES}")
    if doc.get("extensionsRequired"):
        out.append(f"needs {doc['extensionsRequired']}, which the page may not have")
    if doc.get("textures") or doc.get("images"):
        out.append("has textures")
    print(f"{path.name}: {triangles} triangles, {size // 1000} KB, {len(nodes)} nodes")
    return out


if __name__ == "__main__":
    files = [Path(p) for p in sys.argv[1:]]
    found = {f: problems(f) for f in files}
    for f, list_ in found.items():
        for p in list_:
            print(f"  FAIL {f.name}: {p}")
    if len(files) != 6 or any(found.values()):
        sys.exit(f"{len(files)} files given, 6 expected" if len(files) != 6 else 1)
    print("All six robots pass.")
