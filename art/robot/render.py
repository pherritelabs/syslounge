"""Render six robots from both sides in colour, at rest and at room scale."""
import argparse
import math
import os
import sys

import bpy
from mathutils import Vector

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
sys.dont_write_bytecode = True
from build import VARIANTS, build, clear, srgb  # noqa: E402

TINTS = ("f0763a", "2fc0ae", "9d86ee", "f0ac34", "448dec", "e95289")


def studio(samples):
    s = bpy.context.scene
    s.render.engine = "CYCLES"
    s.cycles.samples = samples
    s.cycles.use_denoising = True
    prefs = bpy.context.preferences.addons["cycles"].preferences
    for kind in ("OPTIX", "CUDA"):
        try:
            prefs.compute_device_type = kind
            prefs.get_devices()
        except TypeError:
            continue
        found = [d for d in prefs.devices if d.type == kind]
        if found:
            for d in prefs.devices:
                d.use = d in found[:1]
            s.cycles.device = "GPU"
            break
    s.view_settings.view_transform = "AgX"
    s.view_settings.look = "AgX - Medium High Contrast"
    w = bpy.data.worlds.new("studio")
    s.world = w
    w.use_nodes = True
    w.node_tree.nodes["Background"].inputs[0].default_value = (*srgb("3a4650"), 1)
    w.node_tree.nodes["Background"].inputs[1].default_value = 0.55
    floor = bpy.data.materials.new("floor")
    floor.use_nodes = True
    b = floor.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = (*srgb("2c353c"), 1)
    b.inputs["Roughness"].default_value = 0.45
    bpy.ops.mesh.primitive_plane_add(size=200)
    bpy.context.object.data.materials.append(floor)
    for at, size, power, color in (((-7, -9, 11), 6, 1500, "fff1e0"), ((9, -5, 7), 5, 520, "b9d6ff"), ((2, 11, 9), 6, 1100, "dfeaff")):
        light = bpy.data.lights.new("key", "AREA")
        light.size, light.energy, light.color = size, power, srgb(color)
        o = bpy.data.objects.new("key", light)
        o.location = at
        o.rotation_euler = (Vector((0, 0, 1)) - Vector(at)).to_track_quat("-Z", "Y").to_euler()
        bpy.context.collection.objects.link(o)


def shoot(path, at, look, width, w, h):
    s = bpy.context.scene
    cam = bpy.data.cameras.new("cam")
    cam.type, cam.ortho_scale = "ORTHO", width
    o = bpy.data.objects.new("cam", cam)
    o.location = at
    o.rotation_euler = (Vector(look) - Vector(at)).to_track_quat("-Z", "Y").to_euler()
    bpy.context.collection.objects.link(o)
    s.camera = o
    s.render.resolution_x, s.render.resolution_y = w, h
    s.render.filepath = os.path.abspath(path)
    bpy.ops.render.render(write_still=True)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True)
    ap.add_argument("--back", action="store_true", help="one close picture from behind")
    ap.add_argument("--front", action="store_true", help="one close picture from the front")
    ap.add_argument("--samples", type=int, default=72)
    a = ap.parse_args(sys.argv[sys.argv.index("--") + 1:])
    os.makedirs(a.out, exist_ok=True)
    for name in (["back"] if a.back else ["front"] if a.front else ["robots-six", "robots-grey", "robots-tiny"]):
        clear()
        studio(a.samples)
        tiny = name == "robots-tiny"
        rows = [a.back] if a.back or a.front else [False, True]
        angle = math.radians(39 if tiny else 20)
        for j, rear in enumerate(rows):
            y = (j - (len(rows) - 1) / 2) * 3.18 / math.sin(angle)
            for i, variant in enumerate(VARIANTS):
                grey = name == "robots-grey" or tiny
                robot = build(variant, tint="c9ccc8" if grey else TINTS[i], suffix=f".{i}{j}",
                              where=((i - 2.5) * 2.0, y, 0), turn=math.radians(168 if rear else -12))
                if grey:
                    for mat in ("spark", "bolt", "glow"):
                        robot.m[mat].node_tree.nodes["Principled BSDF"].inputs["Emission Strength"].default_value = 0.1
                    for key, joint in robot.nodes.items():
                        if key.startswith("bolt_"):
                            joint.scale = (0, 0, 0)
        px = 24 if tiny else 180
        shoot(f"{a.out}/{name}.png", (0, -30, 1.28 + 30 * math.tan(angle)), (0, 0, 1.28),
              12, 12 * px, round(px * 3.5 * len(rows)))
