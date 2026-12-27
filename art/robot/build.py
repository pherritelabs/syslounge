"""Builds the SysLounge robot in Blender: one original character in six outlines.

flatpak run org.blender.Blender -b --factory-startup -P build.py -- --out web/assets [--blend art/robot]

Blender is Z-up and the robot faces -Y, which exports as Y-up facing +Z.
The outline (head, antenna, globe) says which agent it is. The session colour goes on `paint`, `spark` and `bolt`.
The page turns the joints and lights the bolts, so nothing here is animated.
Earlier concepts are in the git history of this file.
"""
import argparse
import math
import os
import random
import sys

import bmesh
import bpy
from mathutils import Matrix, Vector

VARIANTS = ("claude", "codex", "opencode", "hermes", "antigravity", "grok")
HEIGHT = 2.65


# ---------- materials ----------
def material(name, color, rough=0.5, metal=0.0, coat=0.0, glow=0.0):
    m = bpy.data.materials.get(name)
    if m:
        return m
    m = bpy.data.materials.new(name)
    m.use_nodes = True
    b = m.node_tree.nodes["Principled BSDF"]
    b.inputs["Base Color"].default_value = (*color, 1)
    b.inputs["Roughness"].default_value = rough
    b.inputs["Metallic"].default_value = metal
    b.inputs["Coat Weight"].default_value = coat
    b.inputs["Coat Roughness"].default_value = 0.15
    if glow:
        b.inputs["Emission Color"].default_value = (*color, 1)
        b.inputs["Emission Strength"].default_value = glow
    return m


def glass():
    m = bpy.data.materials.get("glass")
    if not m:
        m = material("glass", srgb("cfe6f2"), 0.05)
        m.node_tree.nodes["Principled BSDF"].inputs["Alpha"].default_value = 0.16
        m.surface_render_method = "BLENDED"
    return m


def srgb(h):
    c = [int(h[i:i + 2], 16) / 255 for i in (0, 2, 4)]
    return tuple(x / 12.92 if x <= 0.04045 else ((x + 0.055) / 1.055) ** 2.4 for x in c)


def materials(tint, suffix=""):
    """`paint` and `spark` take the session colour; the rest never change."""
    return {
        "paint": material("paint" + suffix, srgb(tint), 0.38, coat=0.35),
        "spark": material("spark" + suffix, srgb(tint), 0.4, glow=2.4),
        "shell": material("shell", srgb("d8d6cf"), 0.45, coat=0.15),
        "visor": material("visor", srgb("10161b"), 0.16, coat=0.5),
        "metal": material("metal", srgb("7f8b92"), 0.32, metal=0.85),
        "bolt": material("bolt" + suffix, tuple(0.1 + 0.9 * c for c in srgb(tint)), 0.4, glow=3.4),
        "glass": glass(),
        "glow": material("glow", srgb("ffdca8"), 0.4, glow=3.2),
    }


# ---------- shapes ----------
class Robot:
    def __init__(self, tint="f0763a", suffix="", where=(0, 0, 0), turn=0.0):
        self.m = materials(tint, suffix)
        self.nodes = {}
        self.pieces = {}
        self.root = self.node("robot" + suffix, None, (0, 0, 0))
        self.root.matrix_world = Matrix.Translation(where) @ Matrix.Rotation(turn, 4, "Z")

    def node(self, name, parent, at):
        """An empty whose origin is a joint. `at` is in robot space."""
        o = bpy.data.objects.new(name, None)
        bpy.context.collection.objects.link(o)
        o["at"] = at
        if parent:
            o.parent = parent
            o.location = Vector(at) - Vector(parent["at"])
        self.nodes[name] = o
        return o

    def add(self, node, bm, mat, at, turn=None, sharp=38):
        """Adds geometry to a joint. `at` is in robot space."""
        if turn:
            bmesh.ops.rotate(bm, verts=bm.verts, matrix=turn)
        bmesh.ops.translate(bm, verts=bm.verts, vec=Vector(at) - Vector(node["at"]))
        bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
        self.pieces.setdefault(node, []).append((bm, mat, math.radians(sharp)))

    def finish(self):
        """Joins each joint's pieces into one mesh."""
        for node, pieces in self.pieces.items():
            used = sorted({mat for _, mat, _ in pieces})
            whole = bmesh.new()
            for bm, mat, sharp in pieces:
                for f in bm.faces:
                    f.smooth, f.material_index = True, used.index(mat)
                for e in bm.edges:
                    e.smooth = len(e.link_faces) == 2 and e.calc_face_angle(0) < sharp
                me = bpy.data.meshes.new("piece")
                bm.to_mesh(me)
                bm.free()
                whole.from_mesh(me)
                bpy.data.meshes.remove(me)
            me = bpy.data.meshes.new(node.name)
            whole.to_mesh(me)
            whole.free()
            for mat in used:
                me.materials.append(self.m[mat])
            o = bpy.data.objects.new(node.name + "_mesh", me)
            bpy.context.collection.objects.link(o)
            o.parent = node
        self.pieces = {}


def rbox(w, d, h, r, seg=4, top=1.0, front=1.0):
    """Rounded box. `top` narrows the top, `front` narrows the face."""
    bm = bmesh.new()
    bmesh.ops.create_cube(bm, size=1)
    for v in bm.verts:
        v.co = Vector((v.co.x * w, v.co.y * d, v.co.z * h))
    bmesh.ops.bevel(bm, geom=bm.edges[:], offset=min(r, w / 2.01, d / 2.01, h / 2.01), segments=seg, profile=0.5, affect="EDGES")
    for v in bm.verts:
        k = 1 + (top - 1) * (v.co.z / h + 0.5)
        f = 1 + (front - 1) * (0.5 - v.co.y / d)
        v.co.x *= k * f
        v.co.y *= k
    return bm


def plate(w, d, h, r, seg=5, edge=0.012):
    """Flat plate with round corners, seen from above."""
    bm = bmesh.new()
    pts = []
    for cx, cy, a0 in ((1, 1, 0), (-1, 1, 90), (-1, -1, 180), (1, -1, 270)):
        for i in range(seg + 1):
            a = math.radians(a0 + 90 * i / seg)
            pts.append((cx * (w / 2 - r) + r * math.cos(a), cy * (d / 2 - r) + r * math.sin(a)))
    rows = []
    for z, inset in ((-h / 2, edge), (-h / 2 + edge, 0), (h / 2 - edge, 0), (h / 2, edge)):
        rows.append([bm.verts.new((x * (1 - 2 * inset / w), y * (1 - 2 * inset / d), z)) for x, y in pts])
    for a, b in zip(rows, rows[1:]):
        for i in range(len(pts)):
            j = (i + 1) % len(pts)
            bm.faces.new((a[i], a[j], b[j], b[i]))
    bm.faces.new(rows[0][::-1])
    bm.faces.new(rows[-1])
    return bm


def cyl(r1, h, r2=None, seg=28, bevel=0.0):
    bm = bmesh.new()
    bmesh.ops.create_cone(bm, cap_ends=True, segments=seg, radius1=r1, radius2=r1 if r2 is None else r2, depth=h)
    if bevel:
        rims = [e for e in bm.edges if abs(e.verts[0].co.z - e.verts[1].co.z) < 1e-6]
        bmesh.ops.bevel(bm, geom=rims, offset=bevel, segments=2, profile=0.5, affect="EDGES")
    return bm


def ball(x, y=None, z=None, seg=24):
    bm = bmesh.new()
    bmesh.ops.create_uvsphere(bm, u_segments=seg, v_segments=seg // 2, radius=1)
    bmesh.ops.scale(bm, verts=bm.verts, vec=(x, y or x, z or x))
    return bm


def pill(r, length, seg=20):
    """Capsule along Z, centred."""
    bm = bmesh.new()
    bmesh.ops.create_uvsphere(bm, u_segments=seg, v_segments=12, radius=r)
    for v in bm.verts:
        if abs(v.co.z) > 1e-5:
            v.co.z += math.copysign(length / 2 - r, v.co.z)
    return bm


def ring(r, t, seg=36, sides=10):
    bm = bmesh.new()
    rows = []
    for i in range(seg):
        a = i / seg * math.tau
        rows.append([bm.verts.new(((r + t * math.cos(b)) * math.cos(a), (r + t * math.cos(b)) * math.sin(a), t * math.sin(b))) for b in (j / sides * math.tau for j in range(sides))])
    for i in range(seg):
        for j in range(sides):
            bm.faces.new((rows[i][j], rows[(i + 1) % seg][j], rows[(i + 1) % seg][(j + 1) % sides], rows[i][(j + 1) % sides]))
    return bm


def wire(points, r, sides=10):
    bm = bmesh.new()
    pts = [Vector(p) for p in points]
    n = Vector((0.31, 0.77, 0.55))
    rows = []
    for i, p in enumerate(pts):
        t = (pts[min(i + 1, len(pts) - 1)] - pts[max(i - 1, 0)]).normalized()
        n = (n - t * n.dot(t)).normalized()
        b = t.cross(n)
        rows.append([bm.verts.new(p + (n * math.cos(a) + b * math.sin(a)) * r) for a in (j / sides * math.tau for j in range(sides))])
    for a, b in zip(rows, rows[1:]):
        for j in range(sides):
            bm.faces.new((a[j], a[(j + 1) % sides], b[(j + 1) % sides], b[j]))
    bm.faces.new(rows[0][::-1])
    bm.faces.new(rows[-1])
    return bm


RX = Matrix.Rotation(math.pi / 2, 3, "X")
RY = Matrix.Rotation(math.pi / 2, 3, "Y")


# ---------- the robot ----------
def curved(bm, bend):
    """Wraps a flat panel around a round head."""
    for v in bm.verts:
        v.co.y += bend * v.co.x ** 2
    return bm


def slab(w, d, h, r, cuts=8, seg=4):
    """Rounded box with enough columns to bend."""
    bm = rbox(w, d, h, r, seg)
    for i in range(1, cuts):
        x = -w / 2 + r + (w - 2 * r) * i / cuts
        bmesh.ops.bisect_plane(bm, geom=bm.verts[:] + bm.edges[:] + bm.faces[:], plane_co=(x, 0, 0), plane_no=(1, 0, 0))
    return bm


def skeleton(r):
    s = r.root.name[5:]
    joints = {"body": (None, (0, 0, 0.62)), "head": ("body", (0, 0, 1.68)), "backpack": ("body", (0, 0.38, 1.18)), "hand_anchor": ("body", (0, -0.66, 1.12))}
    for side, k in (("l", 1), ("r", -1)):
        joints["arm_" + side] = ("body", (k * 0.56, 0, 1.45))
        joints["leg_" + side] = ("body", (k * 0.22, 0, 0.62))
    p = {}
    for name, (above, at) in joints.items():
        p[name] = r.node(name + s, p[above] if above else r.root, at)
    return p


def torso(r, body):
    r.add(body, rbox(0.94, 0.66, 0.9, 0.22, 5, top=0.98), "paint", (0, 0, 1.17))
    r.add(body, plate(0.95, 0.67, 0.02, 0.225, edge=0.004), "visor", (0, 0, 0.96))  # seam
    r.add(body, rbox(0.74, 0.54, 0.16, 0.06, 2), "visor", (0, 0, 0.68))
    r.add(body, cyl(0.21, 0.05, bevel=0.015, seg=20), "shell", (0, 0, 1.625))  # collar
    for z in (1.665, 1.705):
        r.add(body, ring(0.135, 0.022, 20, 5), "metal", (0, 0, z))
    r.add(body, cyl(0.13, 0.12, seg=20), "visor", (0, 0, 1.69))
    # chest window: a particle comes in and splits in two
    r.add(body, rbox(0.58, 0.05, 0.48, 0.024, 2), "shell", (0, -0.312, 1.22))
    r.add(body, rbox(0.5, 0.05, 0.4, 0.02, 2), "visor", (0, -0.324, 1.22))
    for i in range(4):
        r.add(body, rbox(0.4, 0.012, 0.012, 0.003, 1), "metal", (0, -0.35, 1.085 + i * 0.09))
    for path in (((-0.17, 1.07), (-0.1, 1.13), (-0.03, 1.2)), ((-0.03, 1.2), (0.03, 1.29), (0.06, 1.38)), ((-0.03, 1.2), (0.08, 1.235), (0.19, 1.25))):
        r.add(body, wire([(x, -0.358, z) for x, z in path], 0.015, 6), "spark", (0, 0, 0))
    r.add(body, ball(0.027, seg=10), "spark", (-0.03, -0.358, 1.2))


def limbs(r, p):
    for side, s in (("l", 1), ("r", -1)):
        arm, leg = p["arm_" + side], p["leg_" + side]
        r.add(arm, cyl(0.15, 0.13, bevel=0.035, seg=24), "shell", (s * 0.55, 0, 1.45), RY)
        r.add(arm, cyl(0.08, 0.05, bevel=0.015, seg=18), "metal", (s * 0.63, 0, 1.45), RY)
        r.add(arm, rbox(0.17, 0.2, 0.3, 0.07, 3, top=0.88), "paint", (s * 0.6, 0, 1.26))
        r.add(arm, cyl(0.07, 0.1, seg=16), "metal", (s * 0.6, 0, 1.09))  # elbow
        r.add(arm, rbox(0.185, 0.21, 0.2, 0.07, 3), "paint", (s * 0.6, 0, 0.985))
        r.add(arm, cyl(0.095, 0.035, seg=18, bevel=0.01), "visor", (s * 0.6, 0, 0.885))
        r.add(arm, rbox(0.16, 0.2, 0.17, 0.065, 3), "shell", (s * 0.6, -0.015, 0.8))
        r.add(arm, rbox(0.07, 0.09, 0.13, 0.034, 2), "shell", (s * 0.515, -0.08, 0.815))  # thumb
        r.add(leg, cyl(0.085, 0.3, seg=18), "metal", (s * 0.22, 0, 0.48))
        for z in (0.4, 0.45):
            r.add(leg, ring(0.095, 0.02, 16, 5), "visor", (s * 0.22, 0, z))
        r.add(leg, rbox(0.3, 0.45, 0.27, 0.11, 4, top=0.78), "shell", (s * 0.22, -0.05, 0.175))
        r.add(leg, plate(0.31, 0.46, 0.07, 0.13, 5, 0.02), "visor", (s * 0.22, -0.05, 0.035))  # sole


def head_parts(r, head, variant):
    """Each agent's head, visor, trim and antenna. Trim in the session colour shows from behind too."""
    z, s = 2.05, r.root.name[5:]
    if variant == "claude":
        r.add(head, rbox(0.92, 0.76, 0.67, 0.2, 5), "shell", (0, 0, z))
        for k in (1, -1):
            r.add(head, cyl(0.125, 0.06, bevel=0.02, seg=24), "paint", (k * 0.47, 0, z), RY)
            r.add(head, cyl(0.06, 0.05, bevel=0.012, seg=16), "metal", (k * 0.5, 0, z), RY)
        r.add(head, rbox(0.44, 0.04, 0.24, 0.05, 3), "paint", (0, 0.372, z - 0.02))
        for i in range(3):
            r.add(head, rbox(0.3, 0.02, 0.026, 0.008, 1), "visor", (0, 0.392, z + 0.04 - i * 0.06))
        y, vz, w, h, bend, top = -0.36, z, 0.7, 0.34, 0.12, z + 0.335
    elif variant == "codex":
        r.add(head, ball(0.49, 0.43, 0.39, 24), "shell", (0, 0, z))
        # a coloured band over the crown, front to back
        r.add(head, wire([(0, -0.445 * math.cos(a), z + 0.405 * math.sin(a)) for a in (math.pi * (0.13 + 0.89 * i / 16) for i in range(17))], 0.045, 6), "paint", (0, 0, 0))
        for k in (1, -1):
            r.add(head, cyl(0.1, 0.05, bevel=0.018, seg=16), "metal", (k * 0.475, 0, z), RY)
        y, vz, w, h, bend, top = -0.405, z, 0.7, 0.34, 0.95, z + 0.36
    elif variant == "hermes":
        # A racing helmet with a peaked brow and two swept feather aerials.
        r.add(head, rbox(0.92, 0.76, 0.62, 0.23, 5, top=1.05), "shell", (0, 0, z))
        r.add(head, plate(0.99, 0.82, 0.065, 0.32), "paint", (0, -0.031, 2.242))
        for k in (-1, 1):
            r.add(head, cyl(0.153, 0.125, seg=16, bevel=0.025), "metal", (k * 0.46, 0, z), RY)
            r.add(head, cyl(0.112, 0.05, seg=16), "paint", (k * 0.53, 0, z), RY)
        y, vz, w, h, bend = -0.394, 2.045, 0.81, 0.29, 0.25
    elif variant == "antigravity":
        # A dark lenticular face cradled between two porcelain shells.
        r.add(head, ball(0.53, 0.425, 0.31, 24), "shell", (0, 0, 2.025))
        r.add(head, ball(0.565, 0.45, 0.21, 24), "visor", (0, 0, 2.035))
        r.add(head, cyl(0.21, 0.06, 0.165, seg=24), "paint", (0, 0, 2.33))
        y, vz, w, h, bend = -0.422, 2.035, 0.71, 0.28, 0.83
    elif variant == "grok":
        # A radio operator with a narrow chin, wide ear cups and twin lenses.
        r.add(head, rbox(0.72, 0.66, 0.62, 0.185, 4, top=1.16), "shell", (0, 0, 2.03))
        r.add(head, rbox(0.47, 0.14, 0.13, 0.06, 2), "metal", (0, -0.35, 2.04))
        for k in (-1, 1):
            r.add(head, cyl(0.264, 0.148, seg=20, bevel=0.03), "visor", (k * 0.44, 0, 2.04), RY)
            r.add(head, cyl(0.233, 0.166, seg=20, bevel=0.042), "paint", (k * 0.56, 0, 2.04), RY)
            r.add(head, cyl(0.136, 0.046, seg=16), "shell", (k * 0.65, 0, 2.04), RY)
            r.add(head, cyl(0.184, 0.13, seg=24, bevel=0.026), "visor", (k * 0.194, -0.365, 2.04), RX)
        ey, vz = -0.433, 2.04
    else:
        r.add(head, rbox(1.14, 0.74, 0.49, 0.16, 5, top=0.86), "shell", (0, 0, z - 0.04))
        r.add(head, plate(1.12, 0.72, 0.06, 0.19, 5, 0.018), "paint", (0, 0, z - 0.262))  # brim
        r.add(head, rbox(0.6, 0.04, 0.08, 0.03, 3), "paint", (0, 0.35, z - 0.03))
        y, vz, w, h, bend, top = -0.36, z - 0.04, 0.74, 0.28, 0.1, z + 0.2
    if variant != "grok":
        r.add(head, curved(slab(w, 0.1, h, 0.048), bend), "visor", (0, y, vz))
        ey = y + bend * 0.17 ** 2 - 0.046
    for name, k in (("eye_l", 1), ("eye_r", -1)):
        n = r.node(name + s, head, (k * 0.17, ey, vz))
        r.add(n, rbox(0.1, 0.035, 0.17, 0.017, 2), "glow", (k * 0.17, ey, vz))
    light = r.node("antenna_light" + s, head, (0, 0, HEIGHT - 0.085))
    if variant == "claude":
        r.add(head, cyl(0.085, 0.05, bevel=0.015, seg=20), "visor", (0, 0, top + 0.012))
        r.add(head, cyl(0.026, HEIGHT - 0.14 - top, seg=12), "metal", (0, 0, (top + HEIGHT - 0.14) / 2))
        r.add(light, ball(0.085, seg=16), "spark", (0, 0, HEIGHT - 0.085))
    elif variant == "codex":
        for k in (1, -1):
            a, b = Vector((k * 0.2, 0, top - 0.04)), Vector((k * 0.43, 0, HEIGHT - 0.075))
            r.add(head, cyl(0.06, 0.05, bevel=0.015, seg=16), "visor", (k * 0.215, 0, top - 0.01), Matrix.Rotation(k * 0.5, 3, "Y"))
            r.add(head, wire([a, a.lerp(b, 0.5), b], 0.024, 8), "metal", (0, 0, 0))
            r.add(light, ball(0.075, seg=14), "spark", b)
    elif variant == "hermes":
        for k in (-1, 1):
            for i in range(3):
                fin = rbox(0.12, 0.18, 0.59 - i * 0.117, 0.056, 3, top=0.73)
                for v in fin.verts:
                    u = v.co.z / (0.59 - i * 0.117) + 0.5
                    v.co.x += k * (0.48 + 0.132 * u)
                    v.co.y += -0.09 + i * 0.08 + u * (0.27 + i * 0.008)
                r.add(head, fin, "paint" if i == 0 else "shell", (0, 0, 2.355 - i * 0.075))
            r.add(light, cyl(0.065, 0.028, seg=14), "spark", (k * 0.558, 0, z), RY)
    elif variant == "antigravity":
        r.add(head, ring(0.52, 0.066, 32, 8), "paint", (0, 0, 2.581))
        r.add(light, ring(0.575, 0.021, 32, 5), "spark", (0, 0, 2.581))
        r.add(light, ball(0.083, seg=12), "spark", (0, 0, 2.567))
    elif variant == "grok":
        r.add(head, cyl(0.058, 0.2, seg=12), "metal", (0, 0, 2.42))
        r.add(head, rbox(0.68, 0.148, 0.148, 0.066, 3), "visor", (0, 0, 2.565))
        r.add(head, cyl(0.085, 0.49, seg=20, bevel=0.01), "paint", (0, 0, 2.565), RY)
        for k in (-1, 1):
            r.add(light, cyl(0.074, 0.082, seg=16, bevel=0.018), "spark", (k * 0.36, 0, 2.565), RY)
    else:
        big = (HEIGHT - top) / 2 - 0.02
        r.add(head, cyl(0.08, 0.06, bevel=0.015, seg=20), "visor", (0, 0, top + 0.01))
        r.add(light, ring(big - 0.034, 0.034, 28, 8), "spark", (0, 0, HEIGHT - big), RX)


def lightning(r, node, rng, a, b, radius, keep, jitter=0.1):
    """One jagged bolt with a fork, thinner towards its end. `keep` pulls points back inside the glass."""
    a, b = Vector(a), Vector(b)
    size, pts = (b - a).length, [a]
    for i in range(1, 7):
        u = i / 7
        pts.append(a.lerp(b, u) + Vector((rng.uniform(-1, 1), rng.uniform(-0.5, 0.5), rng.uniform(-1, 1))) * size * jitter * math.sin(math.pi * u) ** 0.5)
    pts = [keep(p) for p in pts] + [b]
    r.add(node, wire(pts, radius, 4), "bolt", (0, 0, 0))
    fork = pts[4]
    tip = fork + (b - a) * 0.3 + Vector((rng.uniform(-1, 1), 0, rng.uniform(-1, 1))) * size * jitter * 1.8
    r.add(node, wire([fork, keep(fork.lerp(tip, 0.5) + Vector((0, 0, size * 0.04))), keep(tip)], radius * 0.65, 3), "bolt", (0, 0, 0))


def inside(center, sizes):
    """Keeps a point within an ellipsoid; a size of 0 leaves that axis alone."""
    c = Vector(center)

    def keep(p):
        d = Vector([(p[i] - c[i]) / sizes[i] if sizes[i] else 0 for i in range(3)])
        k = min(1, 1 / d.length) if d.length else 1
        return Vector([c[i] + (p[i] - c[i]) * k if sizes[i] else p[i] for i in range(3)])
    return keep


def globe(r, body, pack, variant):
    """The plasma globe. The page shows more of the eight bolts the harder the session works the PC."""
    s, rng = r.root.name[5:], random.Random(variant + "2")
    if variant == "claude":  # one round globe on a stand
        c = (0, 0.66, 1.2)
        r.add(pack, rbox(0.54, 0.16, 0.66, 0.07, 3), "visor", (0, 0.38, 1.16))
        r.add(pack, ball(0.32, seg=24), "glass", (0, 0.66, 1.24))
        r.add(pack, cyl(0.22, 0.13, 0.17, bevel=0.03, seg=28), "visor", (0, 0.66, 0.89))
        r.add(pack, ring(0.185, 0.018, 24, 5), "spark", (0, 0.66, 0.96))
        r.add(pack, cyl(0.028, 0.24, seg=10), "metal", (0, 0.66, 1.05))
        cores = [c]
        ends = [(math.sin(a) * 0.285, 0.66 + 0.13 * math.cos(3 * a), 1.24 + math.cos(a) * 0.285) for a in (0.25, -1.3, 1.35, -0.55, 1.95, 0.8, -2.0, -0.1)]
        starts = [c] * 8
        keeps = [inside((0, 0.66, 1.24), (0.29, 0.29, 0.29))] * 8
    elif variant == "codex":  # twin tubes
        r.add(pack, rbox(0.56, 0.14, 0.6, 0.05, 2), "visor", (0, 0.37, 1.2))
        starts, ends, cores, keeps = [], [], [], []
        for k in (1, -1):
            r.add(pack, cyl(0.155, 0.66, seg=18), "glass", (k * 0.2, 0.58, 1.22))
            for z in (0.87, 1.57):
                r.add(pack, cyl(0.175, 0.12, bevel=0.03, seg=18), "visor", (k * 0.2, 0.58, z))
            for z in (0.935, 1.505):
                r.add(pack, ring(0.158, 0.014, 18, 4), "spark", (k * 0.2, 0.58, z))
                cores.append((k * 0.2, 0.58, z + (0.02 if z < 1.2 else -0.02)))
        for i in range(8):
            k, a = (1, -1)[i % 2], i * 2.4
            keeps.append(inside((k * 0.2, 0.58, 1.22), (0.125, 0.125, 0)))
            starts.append((k * 0.2 + 0.03 * math.cos(a), 0.58 + 0.03 * math.sin(a), 0.95))
            ends.append((k * 0.2 + 0.1 * math.cos(a), 0.58 + 0.08 * math.sin(a), 1.49))
    elif variant == "hermes":  # transverse glass cartridge, arcs between the end caps
        r.add(pack, rbox(0.69, 0.125, 0.52, 0.06, 3), "visor", (0, 0.366, 1.18))
        r.add(pack, cyl(0.166, 0.6, seg=20), "glass", (0, 0.51, 1.18), RY)
        cores, starts, ends = [], [], []
        for k in (-1, 1):
            r.add(pack, cyl(0.18, 0.082, seg=20, bevel=0.016), "metal", (k * 0.306, 0.467, 1.18), RY)
            r.add(pack, ring(0.157, 0.016, 20, 5), "spark", (k * 0.252, 0.51, 1.18), RY)
            cores.append((k * 0.25, 0.54, 1.18))
        for i in range(8):
            dz = (i * 5 % 8 - 3.5) * 0.033
            starts.append((-0.25, 0.55, 1.18 + dz))
            ends.append((0.25, 0.55, 1.18 + dz * 0.75))
        keeps = [inside((0, 0.51, 1.18), (0, 0.14, 0.14))] * 8
    elif variant == "antigravity":  # suspended orb between two latitude bands
        c = (0, 0.51, 1.18)
        r.add(pack, rbox(0.49, 0.1, 0.69, 0.05, 2), "visor", (0, 0.36, 1.18))
        r.add(pack, ball(0.32, 0.19, 0.32, 24), "glass", c)
        for k in (-1, 1):
            for radius, tube, mat in ((0.257, 0.035, "metal"), (0.29, 0.012, "spark")):
                band = ring(radius, tube, 24, 6)
                bmesh.ops.scale(band, verts=band.verts, vec=(1, 0.6, 1))
                r.add(pack, band, mat, (0, 0.51, 1.18 + k * 0.21))
        cores, starts = [c], [c] * 8
        ends = [(0.285 * math.cos(a), 0.56, 1.18 + 0.285 * math.sin(a))
                for a in (i * math.pi / 4 + 0.31 for i in (1, 5, 3, 7, 2, 6, 4, 0))]
        keeps = [inside(c, (0.29, 0.16, 0.29))] * 8
    elif variant == "grok":  # a single tall glass receiver with ribbed end caps
        r.add(pack, rbox(0.45, 0.12, 0.63, 0.055, 2), "visor", (0, 0.36, 1.18))
        r.add(pack, cyl(0.208, 0.55, seg=24), "glass", (0, 0.5, 1.18))
        cores, starts, ends = [], [], []
        for k in (-1, 1):
            z = 1.18 + k * 0.285
            r.add(pack, cyl(0.225, 0.115, seg=20, bevel=0.024), "visor", (0, 0.5, z))
            r.add(pack, cyl(0.23, 0.03, seg=20), "metal", (0, 0.5, z))
            r.add(pack, ring(0.202, 0.015, 20, 5), "spark", (0, 0.5, 1.18 + k * 0.225))
            cores.append((0, 0.57, 1.18 + k * 0.207))
        for i in range(8):
            x = (i * 3 % 8 - 3.5) * 0.044
            starts.append((x, 0.575, 0.963))
            ends.append((x, 0.575, 1.397))
        keeps = [inside((0, 0.5, 1.18), (0.185, 0.185, 0))] * 8
    else:  # a porthole
        c = (0, 0.53, 1.18)
        r.add(pack, cyl(0.42, 0.16, bevel=0.045, seg=36), "visor", (0, 0.4, 1.18), RX)
        dome = ball(0.36, 0.2, 0.36, 24)
        bmesh.ops.bisect_plane(dome, geom=dome.verts[:] + dome.edges[:] + dome.faces[:], plane_co=(0, 0, 0), plane_no=(0, 1, 0), clear_inner=True)
        r.add(pack, dome, "glass", (0, 0.48, 1.18))
        r.add(pack, ring(0.375, 0.038, 30, 7), "metal", (0, 0.485, 1.18), RX)
        r.add(pack, ring(0.325, 0.012, 28, 5), "spark", (0, 0.49, 1.18), RX)
        for i in range(6):
            a = i * math.tau / 6 + 0.26
            r.add(pack, cyl(0.022, 0.03, seg=8), "visor", (math.cos(a) * 0.375, 0.522, 1.18 + math.sin(a) * 0.375), RX)
        cores, starts, keeps = [c], [c] * 8, [inside((0, 0.5, 1.18), (0.315, 0.15, 0.315))] * 8
        ends = [(math.cos(a) * 0.3, 0.54, 1.18 + math.sin(a) * 0.3) for a in (1.5, 4.0, 5.6, 0.7, 2.9, 4.8, 2.2, 0.0)]
    core = r.node("core" + s, pack, cores[0] if len(cores) == 1 else (0, 0.58, 1.22))
    for c in cores:
        r.add(core, ball(0.06 if len(cores) == 1 else 0.035, seg=10), "bolt", c)
    for i, (a, b, keep) in enumerate(zip(starts, ends, keeps), 1):
        cartridge = variant in ("hermes", "grok")
        lightning(r, r.node(f"bolt_{i}{s}", pack, core["at"]), rng, a, b,
                  0.0065 if cartridge else 0.0095, keep, 0.048 if cartridge else 0.1)


def build(variant, **kw):
    r = Robot(**kw)
    p = skeleton(r)
    torso(r, p["body"])
    limbs(r, p)
    head_parts(r, p["head"], variant)
    globe(r, p["body"], p["backpack"], variant)
    r.finish()
    return r


def clear():
    bpy.ops.wm.read_factory_settings(use_empty=True)


if __name__ == "__main__":
    ap = argparse.ArgumentParser()
    ap.add_argument("--out", required=True, help="folder for the .glb files")
    ap.add_argument("--only", nargs="+", choices=VARIANTS, default=VARIANTS)
    ap.add_argument("--blend", help="also save one .blend per robot here, for editing by hand")
    a = ap.parse_args(sys.argv[sys.argv.index("--") + 1:])
    for folder in filter(None, (a.out, a.blend)):
        os.makedirs(folder, exist_ok=True)
    for variant in a.only:
        clear()
        build(variant)
        if a.blend:
            bpy.ops.wm.save_as_mainfile(filepath=os.path.abspath(f"{a.blend}/robot-{variant}.blend"))
        bpy.ops.export_scene.gltf(filepath=os.path.abspath(f"{a.out}/robot-{variant}.glb"), export_format="GLB", export_yup=True, export_animations=False, export_texcoords=False, export_extras=False)
