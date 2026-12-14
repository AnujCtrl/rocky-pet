#!/usr/bin/env python3
"""Assemble + rig the official articulated Rocky figure STLs in Blender and render
96x96 pixel-art sprite sheets for the desktop pet.

Usage (either form works; the first re-launches itself inside Blender):

    python3 tools/render_rocky_sprites.py [--stl-dir DIR] [--out-dir DIR]
    blender -b --factory-startup --python tools/render_rocky_sprites.py -- [--stl-dir DIR] [--out-dir DIR]

Pipeline
--------
1. Import the 12-piece "Action_figure_Unsupported_STLS" print parts.  All joint
   features below were measured on the meshes themselves (sphere / cylinder fits
   on the CAD joint geometry) and are re-validated at start-up against the loaded
   vertices, so a wrong STL directory fails loudly instead of rendering garbage.
2. Build a real hierarchical rig of empties:
       root -> torso_ctrl -> torso mesh
                          -> hip_<n> (at ball-joint centre n) -> <n>-A mesh
                                -> knee_<n> (on the elbow hinge axis) -> <n>-B mesh
   Ball joints are 3-DOF, elbows are 1-DOF hinges about the measured pin axis.
   Grounded feet are placed with a 2-link IK + exact ground-contact solve.
3. Render each frame with Cycles at a supersampled resolution, writing albedo,
   normal, AO, object-index and depth passes (multilayer EXR).
4. Python post-process into crisp 96x96 pixel art: cel-banded lighting, nearest
   colour in a ~24-tone mineral palette, 1px outer silhouette, 1px internal
   object-ID / depth-crease lines and a pixel ground-contact shadow.

Notes on the parts (verified against the official assembly diagram): 1-B (fist)
and 1-C (open three-fingered hand) are *alternative* forearms for limb 1, both
with the same peg, so limb 1 is 1-A + 1-C by default (``--limb1-hand fist`` swaps
in 1-B).  Every other limb is <n>-A (upper, ball socket) + <n>-B (lower).
"""
import argparse
import math
import os
import subprocess
import sys
import time
import zlib
import struct

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
DEFAULT_STL_DIR = (
    "/home/anujp/.config/orca/agy-sessions/479678c1faa1b8156b90601419141a5f/brain/"
    "8237bdc4-999a-47fa-84ef-00ce99d6294c/scratch/rocky_3d/rocky-statue-figure-files/"
    "Action_figure_Unsupported_STLS"
)
DEFAULT_OUT_DIR = os.path.join(REPO, "src", "rocky_pet", "assets")
DEFAULT_PREVIEW = os.path.join(REPO, "assets_raw", "rocky_3d_sheets_preview.png")

TILE = 96


def parse_args(argv):
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    p.add_argument("--stl-dir", default=DEFAULT_STL_DIR, help="directory with torso.stl, 1-A.stl .. 5-B.stl")
    p.add_argument("--out-dir", default=DEFAULT_OUT_DIR, help="asset directory (idle.png, run.png, emotions/*.png)")
    p.add_argument("--preview", default=DEFAULT_PREVIEW, help="contact sheet PNG path ('' to skip)")
    p.add_argument("--rig-check", default="", help="write a 4-angle neutral-rig verification PNG here")
    p.add_argument("--statue", default="", help="optional statue STL rendered next to the rig check")
    p.add_argument("--only", default="", help="comma list of states to render (default: all)")
    p.add_argument("--rig-only", action="store_true", help="build rig (+rig check) and exit")
    p.add_argument("--plan-only", action="store_true", help="print per-state framing extents and exit")
    p.add_argument("--supersample", type=int, default=4, help="render scale factor before pixel reduction")
    p.add_argument("--samples", type=int, default=16, help="Cycles samples per (supersampled) pixel")
    p.add_argument("--decimate", type=float, default=0.22, help="mesh decimation ratio for rendering")
    p.add_argument("--limb1-hand", choices=("open", "fist"), default="open")
    p.add_argument("--tmp-dir", default="", help="scratch directory for EXR passes")
    p.add_argument("--blender", default="blender", help="blender executable when launched from plain python")
    return p.parse_args(argv)


def _relaunch_in_blender():
    args = parse_args(sys.argv[1:])
    cmd = [args.blender, "-b", "--factory-startup", "--python", os.path.abspath(__file__), "--"] + sys.argv[1:]
    print("launching:", " ".join(cmd))
    sys.exit(subprocess.call(cmd))


try:
    import bpy  # noqa: F401
    from mathutils import Matrix, Vector
except ImportError:  # plain python -> run ourselves inside Blender
    if __name__ == "__main__":
        _relaunch_in_blender()
    raise

import numpy as np

# ---------------------------------------------------------------------------
# Measured joint data, in the STL files' own print-bed millimetre space.
# ---------------------------------------------------------------------------
# Ball-joint centres on torso.stl (sphere fits, r=2.311 mm, mean residual 0.0025 mm).
# Numbers were read off the digits embossed on each ball's neck.
BALL = {
    1: (48.275, 13.375, 27.449),
    2: (51.276, 36.169, 21.176),
    3: (23.409, 46.101, 30.550),
    4: (14.699, 24.401, 25.006),
    5: (20.574, 12.554, 26.196),
}
BALL_R = 2.311
# Spherical socket centres in each upper limb (r=2.307 mm, residual <= 0.004 mm).
SOCKET = {
    1: (96.114, -20.883, 3.683),
    2: (-17.604, -14.373, 33.665),
    3: (-33.269, -19.004, 4.532),
    4: (40.941, -16.876, 4.314),
    5: (49.090, -15.300, 26.141),
}
SOCKET_R = 2.307


def _unit(v):
    v = np.asarray(v, float)
    return v / np.linalg.norm(v)


def _hinges():
    """Elbow hinge per limb: (point on axis in A, axis in A, point in B, axis in B).

    The B point/axis map onto the A point/axis when assembled; the elbow then only
    rotates about that common axis.
    """
    H = {}
    # Limb 1: 4.0 mm blind hole (r=1.652) in 1-A; matching 4.03 mm peg (r=1.652) on
    # the L-shaped root of 1-C / 1-B.  Hole opening face == peg shoulder, so the
    # cylinder mid-points coincide and the peg (base->tip) points into the hole.
    a1 = (99.257, -15.486, 27.851), _unit((-0.5570, 0.8048, -0.2053))
    H["1-C"] = (a1, ((78.924, -14.293, 3.072), _unit((-0.0269, 0.9936, 0.1101))))
    H["1-B"] = (a1, ((10.792, -10.269, -0.821), _unit((0.0381, 0.9662, 0.2549))))
    # Limb 2: 2-A ends in a 4.06 mm thick eye plate with a through-hole (r=1.546);
    # 2-B has a 4.09 mm slot with a domed snap boss on each wall.  Mid-planes and
    # axes coincide.
    hole_c, hole_a = np.array((-14.390, -20.327, 4.904)), _unit((0.9829, 0.1839, -0.0003))
    n2a = _unit((0.9818, 0.1900, 0.0060)); t_mid = (-19.990 + -15.932) / 2
    pa = hole_c + hole_a * ((t_mid - hole_c @ n2a) / (hole_a @ n2a))
    b1, b2 = np.array((67.011, -14.936, 5.425)), np.array((65.775, -14.512, 4.851))
    n2b = _unit((-0.8851, 0.2492, -0.3930)); tb_mid = (-66.500 + -62.410) / 2
    m = (b1 + b2) / 2; pb = m + n2b * (tb_mid - m @ n2b)
    H["2-B"] = ((pa, hole_a), (pb, -n2b))
    # Limb 3: blind hole (r=1.416, opening->bottom 2.75 mm) in 3-A; peg (r=1.414) on 3-B.
    H["3-B"] = (((-31.313, -13.091, 30.740), _unit((0.4227, 0.8733, -0.2423))),
                ((71.057, -18.003, 4.436), _unit((0.8986, 0.4383, 0.0215))))
    # Limb 4: 4-A is a twin-plate clevis with a spherical snap boss (r=1.619) on each
    # outer face; 4-B's slot has matching spherical dimples (r=1.766), 4.25 mm apart.
    s1, s2 = np.array((38.333, -14.594, 35.207)), np.array((42.544, -14.433, 34.622))
    d1, d2 = np.array((0.076, -17.543, 27.841)), np.array((-4.162, -17.252, 28.168))
    H["4-B"] = (((s1 + s2) / 2, _unit(s2 - s1)), ((d1 + d2) / 2, _unit(d1 - d2)))
    # Limb 5: 5-A has a 5.1 mm deep hole (r=2.059) opening on a flat face; 5-B a split
    # peg (r=2.025, 5.0 mm).  Peg shoulder sits on the hole face, i.e. B's peg centre
    # maps to A's hole centre + 1.35 mm toward the opening, axis reversed.
    c5, a5 = np.array((52.454, -16.424, 7.175)), _unit((0.988, -0.0138, -0.154))
    H["5-B"] = ((c5 + 1.35 * a5, -a5), ((28.270, -8.205, 5.895), _unit((-0.0946, 0.9955, 0.0100))))
    return H


HINGE = _hinges()

# Per-limb assembly choices.  ROLL: which of the two hinge-horizontal rolls of the
# upper limb is used (0 or 180 deg) -- picked so the sculpted outer faces point out
# and the elbow folds without the parts intersecting.
ROLL = {1: 0, 2: 0, 3: 0, 4: 0, 5: 0}

PART_INDEX = {"torso": 1}
for _i in range(1, 6):
    PART_INDEX[f"A{_i}"] = 10 + _i
    PART_INDEX[f"B{_i}"] = 20 + _i

# ---------------------------------------------------------------------------
# Small linear-algebra helpers (numpy 4x4)
# ---------------------------------------------------------------------------


def T(v):
    M = np.eye(4); M[:3, 3] = v; return M


def R4(R3):
    M = np.eye(4); M[:3, :3] = R3; return M


def rot(axis, deg):
    a = _unit(axis); t = math.radians(deg); c, s = math.cos(t), math.sin(t)
    x, y, z = a
    return np.array([[c + x * x * (1 - c), x * y * (1 - c) - z * s, x * z * (1 - c) + y * s],
                     [y * x * (1 - c) + z * s, c + y * y * (1 - c), y * z * (1 - c) - x * s],
                     [z * x * (1 - c) - y * s, z * y * (1 - c) + x * s, c + z * z * (1 - c)]])


def rx(deg): return rot((1, 0, 0), deg)
def ry(deg): return rot((0, 1, 0), deg)
def rz(deg): return rot((0, 0, 1), deg)


def frame(origin, x_axis, z_hint):
    """Orthonormal frame with exact x axis; z is the hint made perpendicular to x."""
    x = _unit(x_axis)
    z = np.asarray(z_hint, float); z = _unit(z - (z @ x) * x)
    y = np.cross(z, x)
    return np.asarray(origin, float), np.column_stack([x, y, z])


def smoothstep(e0, e1, x):
    t = np.clip((x - e0) / (e1 - e0), 0.0, 1.0)
    return t * t * (3 - 2 * t)


# ---------------------------------------------------------------------------
# Procedural 3D value noise (for mineral colouring baked into vertex colours)
# ---------------------------------------------------------------------------


def _hash3(ix, iy, iz, seed):
    h = (ix * 73856093) ^ (iy * 19349663) ^ (iz * 83492791) ^ (seed * 2654435761)
    h = (h ^ (h >> 13)) * 1274126177
    h = h ^ (h >> 16)
    return (h & 0xFFFF).astype(np.float64) / 65535.0


def value_noise(p, freq, seed=0):
    q = p * freq
    i = np.floor(q).astype(np.int64); f = q - i
    u = f * f * (3 - 2 * f)
    out = 0.0
    for dx in (0, 1):
        for dy in (0, 1):
            for dz in (0, 1):
                w = (u[:, 0] if dx else 1 - u[:, 0]) * (u[:, 1] if dy else 1 - u[:, 1]) * (u[:, 2] if dz else 1 - u[:, 2])
                out = out + w * _hash3(i[:, 0] + dx, i[:, 1] + dy, i[:, 2] + dz, seed)
    return out


def fbm(p, freq, seed, octaves=3):
    tot, amp, norm = 0.0, 1.0, 0.0
    for o in range(octaves):
        tot = tot + amp * value_noise(p, freq * (2 ** o), seed + 17 * o)
        norm += amp; amp *= 0.5
    return tot / norm


# ---------------------------------------------------------------------------
# Palette (sRGB).  Warm terracotta / ochre sandstone, verdigris copper-green
# mineral patches, dark granite crevices.  No orange cuff anywhere.
# ---------------------------------------------------------------------------
OUTLINE = (0x20, 0x16, 0x14)
INNER_LINE = (0x2E, 0x1F, 0x1B)
PALETTE_HEX = [
    "201614",                                          # outline / deepest crevice
    "2c201d", "3e2d28", "574039", "6e564c",            # weathered granite / charcoal-brown
    "5e3425", "7d4530", "9c5a3b", "b8714a", "d08d62", "e6ad84",   # terracotta sandstone
    "6f4f2e", "8e683b", "ae864d", "c9a466", "e0c286", "f0dcae",   # ochre / quarried sand
    "1e3d3a", "2b5a52", "3b7b6d", "519e88", "74c0a4", "a2dfc4",   # verdigris mint-teal
]
PALETTE = np.array([[int(h[i:i + 2], 16) for i in (0, 2, 4)] for h in PALETTE_HEX], np.float64) / 255.0


def srgb_to_lin(c):
    c = np.asarray(c, float)
    return np.where(c <= 0.04045, c / 12.92, ((c + 0.055) / 1.055) ** 2.4)


def lin_to_srgb(c):
    c = np.clip(np.asarray(c, float), 0, 1)
    return np.where(c <= 0.0031308, c * 12.92, 1.055 * c ** (1 / 2.4) - 0.055)


def to_oklab(srgb):
    l = srgb_to_lin(srgb)
    M1 = np.array([[0.4122214708, 0.5363325363, 0.0514459929],
                   [0.2119034982, 0.6806995451, 0.1073969566],
                   [0.0883024619, 0.2817188376, 0.6299787005]])
    M2 = np.array([[0.2104542553, 0.7936177850, -0.0040720468],
                   [1.9779984951, -2.4285922050, 0.4505937099],
                   [0.0259040371, 0.7827717662, -0.8086757660]])
    lms = np.cbrt(l @ M1.T)
    return lms @ M2.T


PALETTE_LAB = to_oklab(PALETTE)


def quantize(srgb):
    """Nearest palette colour in OKLab (lightness weighted a bit less)."""
    lab = to_oklab(srgb.reshape(-1, 3))
    w = np.array([0.85, 1.25, 1.25])
    d = (((lab[:, None, :] - PALETTE_LAB[None, :, :]) * w) ** 2).sum(-1)
    return PALETTE[np.argmin(d, 1)].reshape(srgb.shape)


# ---------------------------------------------------------------------------
# Scene / rig construction
# ---------------------------------------------------------------------------


class Part:
    def __init__(self, name, obj, verts_local):
        self.name = name
        self.obj = obj
        self.v = verts_local  # (n,3) numpy, local frame (for bounds / contact solves)


def import_stl(path):
    bpy.ops.object.select_all(action="DESELECT")
    bpy.ops.wm.stl_import(filepath=path)
    return bpy.context.active_object


def mesh_np(me):
    n = len(me.vertices)
    co = np.empty(n * 3); me.vertices.foreach_get("co", co)
    return co.reshape(-1, 3)


def verify_sphere(co, c, r, label, tol=0.02, need=120):
    d = np.abs(np.linalg.norm(co - np.asarray(c), axis=1) - r)
    n = int((d < tol).sum())
    status = "ok" if n >= need else "FAILED"
    print(f"  joint check {label:10s} centre={tuple(np.round(c, 2))} r={r}: {n} surface verts within {tol} mm -> {status}")
    if n < need:
        raise SystemExit(f"Joint geometry mismatch for {label}: is --stl-dir the articulated Rocky figure?")


def decimate(obj, ratio):
    if ratio >= 0.999:
        return
    bpy.context.view_layer.objects.active = obj
    obj.select_set(True)
    mod = obj.modifiers.new("dec", "DECIMATE")
    mod.ratio = ratio
    bpy.ops.object.modifier_apply(modifier=mod.name)
    obj.select_set(False)


def mesh_adjacency_concavity(me, co, nrm):
    """Signed concavity per vertex: >0 in crevices, <0 on ridges (in mm)."""
    ne = len(me.edges)
    ev = np.empty(ne * 2, np.int64); me.edges.foreach_get("vertices", ev); ev = ev.reshape(-1, 2)
    n = len(co)
    acc = np.zeros((n, 3)); cnt = np.zeros(n)
    np.add.at(acc, ev[:, 0], co[ev[:, 1]]); np.add.at(acc, ev[:, 1], co[ev[:, 0]])
    np.add.at(cnt, ev[:, 0], 1); np.add.at(cnt, ev[:, 1], 1)
    lap = acc / np.maximum(cnt, 1)[:, None] - co
    elen = np.linalg.norm(co[ev[:, 0]] - co[ev[:, 1]], axis=1).mean()
    conc = (lap * nrm).sum(1) / elen          # dimensionless: >0 crevice, <0 ridge
    # two smoothing passes over the edge graph
    for _ in range(2):
        s = np.zeros(n); np.add.at(s, ev[:, 0], conc[ev[:, 1]]); np.add.at(s, ev[:, 1], conc[ev[:, 0]])
        conc = 0.5 * conc + 0.5 * s / np.maximum(cnt, 1)
    return conc


def make_material():
    mat = bpy.data.materials.new("RockyMineral")
    mat.use_nodes = True
    nt = mat.node_tree
    for n in list(nt.nodes):
        nt.nodes.remove(n)
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    bsdf = nt.nodes.new("ShaderNodeBsdfDiffuse")
    col = nt.nodes.new("ShaderNodeVertexColor")
    col.layer_name = "mineral"
    nt.links.new(col.outputs["Color"], bsdf.inputs["Color"])
    nt.links.new(bsdf.outputs["BSDF"], out.inputs["Surface"])
    return mat


def paint_minerals(obj, kind, up_world_R, seed):
    """Bake terracotta/ochre/verdigris/granite albedo into a vertex colour layer.

    kind: 'torso' | 'A' | 'B'.  up_world_R maps local normals to the neutral-pose
    world orientation so verdigris settles on upward-facing ridges.
    """
    me = obj.data
    co = mesh_np(me)
    nrm = np.empty(len(co) * 3); me.vertices.foreach_get("normal", nrm); nrm = nrm.reshape(-1, 3)
    conc = mesh_adjacency_concavity(me, co, nrm)
    print(f"    paint {obj.name:6s}: {len(co)} verts, concavity p5/p50/p95 = "
          f"{np.percentile(conc, 5):+.3f}/{np.percentile(conc, 50):+.3f}/{np.percentile(conc, 95):+.3f}")
    nw = nrm @ up_world_R.T
    up = nw[:, 2]
    p = co + seed * 37.0
    n_hue = fbm(p, 0.09, seed + 1)
    n_val = fbm(p, 0.30, seed + 2)
    n_patch = fbm(p, 0.085, seed + 3, octaves=3)
    terracotta = srgb_to_lin(np.array([0.74, 0.41, 0.26]))
    ochre = srgb_to_lin(np.array([0.71, 0.53, 0.32]))
    sand = srgb_to_lin(np.array([0.80, 0.65, 0.44]))
    granite = srgb_to_lin(np.array([0.25, 0.18, 0.16]))
    verdi = srgb_to_lin(np.array([0.36, 0.68, 0.57]))
    verdi_dk = srgb_to_lin(np.array([0.19, 0.42, 0.37]))
    h = smoothstep(0.42, 0.70, n_hue)[:, None]
    base = terracotta * (1 - h) + ochre * h
    hi = 0.30 * smoothstep(0.66, 0.9, n_val)[:, None]
    base = base * (1 - hi) + sand * hi
    base = base * (0.90 + 0.20 * n_val[:, None])
    ridge = smoothstep(0.02, -0.12, conc)         # convex edges
    crev = smoothstep(0.03, 0.15, conc)           # concave crevices
    if kind == "torso":
        zrel = smoothstep(0.0, 12.0, co[:, 2])    # upper carapace (local z, pivot at the joint belt)
        pmask = smoothstep(0.54, 0.60, n_patch + 0.12 * ridge) * smoothstep(0.15, 0.65, up) * zrel
        under = smoothstep(-4.0, -18.0, co[:, 2])
        base = base * (1 - 0.45 * under[:, None]) + granite * 0.45 * under[:, None]
    elif kind == "A":
        pmask = smoothstep(0.56, 0.62, n_patch + 0.12 * ridge) * smoothstep(0.30, 0.75, up)
    else:
        knee = smoothstep(14.0, 4.0, co[:, 2])    # a little verdigris near the elbow only
        pmask = smoothstep(0.58, 0.64, n_patch + 0.08 * ridge) * smoothstep(0.2, 0.7, up) * knee
    vcol = verdi * (1 - 0.45 * crev[:, None]) + verdi_dk * 0.45 * crev[:, None]
    col = base * (1 - pmask[:, None]) + vcol * pmask[:, None]
    col = col * (1 - 0.82 * crev[:, None]) + granite * 0.82 * crev[:, None]
    col = col * (1 + 0.10 * ridge[:, None])
    attr = me.color_attributes.new("mineral", "FLOAT_COLOR", "POINT")
    rgba = np.concatenate([np.clip(col, 0, 1), np.ones((len(col), 1))], 1)
    attr.data.foreach_set("color", rgba.ravel().astype(np.float32))
    return conc


class Rig:
    """Builds the Blender hierarchy and evaluates poses with matching numpy FK."""

    def __init__(self, stl_dir, decimate_ratio, limb1_hand="open"):
        self.stl_dir = stl_dir
        self.parts = {}
        self.nodes = {}
        self.limb = {}
        self.b_name = {1: "1-C" if limb1_hand == "open" else "1-B", 2: "2-B", 3: "3-B", 4: "4-B", 5: "5-B"}
        self._build(decimate_ratio)

    # -- construction ------------------------------------------------------
    def _new_empty(self, name, parent=None, size=3.0):
        ob = bpy.data.objects.new(name, None)
        ob.empty_display_type = "PLAIN_AXES"
        ob.empty_display_size = size
        bpy.context.scene.collection.objects.link(ob)
        if parent is not None:
            ob.parent = parent
            ob.matrix_parent_inverse = Matrix.Identity(4)
        self.nodes[name] = ob
        return ob

    def _load(self, fname, origin, R, ratio, sphere_checks=()):
        ob = import_stl(os.path.join(self.stl_dir, fname))
        co = mesh_np(ob.data)
        for (c, r, label) in sphere_checks:
            verify_sphere(co, c, r, label)
        decimate(ob, ratio)
        M = np.eye(4); M[:3, :3] = R.T; M[:3, 3] = -R.T @ origin
        ob.data.transform(Matrix(M.tolist()))
        ob.matrix_world = Matrix.Identity(4)
        return ob

    def _build(self, ratio):
        print("Loading + validating STL joint geometry ...")
        mat = make_material()
        self.pivot = np.mean([BALL[i] for i in range(1, 6)], axis=0)
        root = self._new_empty("rocky_root", size=8)
        torso_ctrl = self._new_empty("torso_ctrl", root, size=6)
        torso = self._load("torso.stl", self.pivot, np.eye(3), ratio,
                           [(BALL[i], BALL_R, f"ball {i}") for i in range(1, 6)])
        torso.name = "torso"
        torso.parent = torso_ctrl; torso.matrix_parent_inverse = Matrix.Identity(4)
        self.parts["torso"] = torso
        self.torso_v = mesh_np(torso.data)
        # neutral facing reference: bisector of the two front limbs (5 and 1)
        az = {i: math.degrees(math.atan2(BALL[i][1] - self.pivot[1], BALL[i][0] - self.pivot[0])) for i in range(1, 6)}
        self.hip_az = az
        d1, d5 = _unit([math.cos(math.radians(az[1])), math.sin(math.radians(az[1]))]), _unit([math.cos(math.radians(az[5])), math.sin(math.radians(az[5]))])
        f = _unit(d1 + d5)
        self.front_az = math.degrees(math.atan2(f[1], f[0]))
        for i in range(1, 6):
            hip = self._new_empty(f"hip_{i}", torso_ctrl, size=4)
            bname = self.b_name[i]
            (ha_p, ha_a), (hb_p, hb_a) = HINGE[bname]
            ha_p, hb_p = np.asarray(ha_p, float), np.asarray(hb_p, float)
            S = np.asarray(SOCKET[i], float)
            oA, RA = frame(S, ha_a, ha_p - S)
            A = self._load(f"{i}-A.stl", oA, RA, ratio, [(S, SOCKET_R, f"socket {i}-A")])
            A.name = f"A{i}"; A.parent = hip; A.matrix_parent_inverse = Matrix.Identity(4)
            knee_local = RA.T @ (ha_p - S)               # (delta, ~0, L_A)
            knee = self._new_empty(f"knee_{i}", A, size=3)
            Braw = import_stl(os.path.join(self.stl_dir, f"{bname}.stl"))
            bco = mesh_np(Braw.data)
            dist = np.linalg.norm(bco - hb_p, axis=1)
            tip = bco[dist >= np.quantile(dist, 0.99)].mean(0)
            bpy.data.objects.remove(Braw)
            oB, RB = frame(hb_p, hb_a, tip - hb_p)
            B = self._load(f"{bname}.stl", oB, RB, ratio)
            B.name = f"B{i}"; B.parent = knee; B.matrix_parent_inverse = Matrix.Identity(4)
            bv = mesh_np(B.data)
            tip_local = RB.T @ (tip - hb_p)
            self.parts[f"A{i}"] = A; self.parts[f"B{i}"] = B
            self.limb[i] = dict(knee_local=knee_local, L_A=float(np.linalg.norm(knee_local[1:])),
                                tip_local=tip_local, av=mesh_np(A.data), bv=bv, bname=bname)
            print(f"  limb {i}: {i}-A + {bname}  hip az {az[i]:7.1f} deg  L_A={self.limb[i]['L_A']:.2f}mm  "
                  f"knee offset={np.round(knee_local, 2)}  B tip={np.round(tip_local, 2)}")
        for name, ob in self.parts.items():
            ob.pass_index = PART_INDEX[name]
            ob.data.materials.clear(); ob.data.materials.append(mat)
        # subsampled vertex sets for fast bounds / contact evaluation
        rng = np.random.default_rng(7)
        self.sub = {}
        for name, ob in self.parts.items():
            v = mesh_np(ob.data)
            k = min(len(v), 1800)
            idx = rng.choice(len(v), k, replace=False)
            if name.startswith("B"):
                # always include the lowest-reaching tip region for contact solves
                far = np.argsort(-v[:, 2])[:150]
                idx = np.unique(np.concatenate([idx, far]))
            self.sub[name] = v[idx]
        self.root = root
        self.torso_ctrl = torso_ctrl
        self.torso = torso
        # torso geometric extent below the pivot (cone tip)
        self.torso_bottom = float(self.torso_v[:, 2].min())
        print(f"  torso pivot (ball centroid) = {np.round(self.pivot, 3)}; cone tip {self.torso_bottom:.1f} mm below pivot;"
              f" front azimuth {self.front_az:.1f} deg")

    def paint(self, neutral_world):
        for name, ob in self.parts.items():
            kind = "torso" if name == "torso" else name[0]
            paint_minerals(ob, kind, neutral_world[name][:3, :3], seed=PART_INDEX[name])

    # -- pose evaluation ---------------------------------------------------
    def _hip_R(self, rho_hat, Zw, e, roll, twist):
        d = math.cos(math.radians(e)) * rho_hat + math.sin(math.radians(e)) * Zw
        t = _unit(np.cross(Zw, rho_hat))
        x = t if roll == 0 else -t
        if twist:
            x = rot(d, twist) @ x
        y = np.cross(d, x)
        return np.column_stack([x, y, d])

    def evaluate(self, pose):
        """pose -> (local, world) dicts of 4x4 matrices for every node/part."""
        local, world = {}, {}
        rp = pose.get("root", {})
        local["rocky_root"] = T((rp.get("x", 0.0), rp.get("y", 0.0), rp.get("lift", 0.0))) @ R4(rz(rp.get("yaw", 0.0)))
        world["rocky_root"] = local["rocky_root"]
        tp = pose.get("torso", {})
        Rt = rz(tp.get("yaw", 0.0)) @ rot((1, 0, 0), tp.get("pitch", 0.0)) @ rot((0, 1, 0), tp.get("roll", 0.0))
        # pitch/roll are expressed relative to the facing direction (front = -Y after facing yaw)
        fa = self.front_az
        Rface = rz(fa + 90.0)
        Rt = Rface @ Rt @ Rface.T if (tp.get("pitch") or tp.get("roll")) else Rt
        local["torso_ctrl"] = T((tp.get("x", 0.0), tp.get("y", 0.0), pose["height"] + tp.get("dz", 0.0))) @ R4(Rt)
        world["torso_ctrl"] = world["rocky_root"] @ local["torso_ctrl"]
        br = tp.get("breath", 1.0)
        local["torso"] = np.diag([1 + (br - 1) * 0.6, 1 + (br - 1) * 0.6, br, 1.0])
        world["torso"] = world["torso_ctrl"] @ local["torso"]
        Wt = world["torso_ctrl"]
        for i in range(1, 6):
            L = self.limb[i]
            lp = pose["limbs"][i]
            ball_local = np.asarray(BALL[i]) - self.pivot
            roll = ROLL[i]
            s = 1.0 if roll == 0 else -1.0
            if "ik" in lp:
                hip_w = (Wt @ np.r_[ball_local, 1.0])[:3]
                tgt = (world["rocky_root"] @ np.r_[lp["ik"], 1.0])[:3]
                dv = tgt - hip_w
                rho = math.hypot(dv[0], dv[1])
                rho_hat = np.array([dv[0], dv[1], 0.0]) / max(rho, 1e-6)
                h = dv[2]
                LA = L["L_A"]
                tip = L["tip_local"]
                L2 = math.hypot(tip[1], tip[2]); gam = math.degrees(math.atan2(tip[1], tip[2]))
                D = min(max(math.hypot(rho, h), abs(LA - L2) + 1e-3), LA + L2 - 1e-3)
                beta = math.degrees(math.acos(np.clip((LA * LA + L2 * L2 - D * D) / (2 * LA * L2), -1, 1)))
                psi = math.degrees(math.acos(np.clip((LA * LA + D * D - L2 * L2) / (2 * LA * D), -1, 1)))
                e = math.degrees(math.atan2(h, rho)) + psi * lp.get("knee_up", 1.0)
                theta_down = (180.0 - beta) + s * gam
                Rw = self._hip_R(rho_hat, np.array([0.0, 0, 1]), e, roll, lp.get("twist", 0.0))
                Rl = Wt[:3, :3].T @ Rw
            else:
                yaw, e, theta_down, twist = lp["fk"]
                a = math.radians(self.hip_az[i] + yaw)
                rho_hat = np.array([math.cos(a), math.sin(a), 0.0])
                Rl = self._hip_R(rho_hat, np.array([0.0, 0, 1]), e, roll, twist)
            local[f"hip_{i}"] = T(ball_local) @ R4(Rl)
            world[f"hip_{i}"] = Wt @ local[f"hip_{i}"]
            local[f"A{i}"] = np.eye(4)
            world[f"A{i}"] = world[f"hip_{i}"]

            def knee_world(td):
                lk = T(L["knee_local"]) @ R4(rx(s * td))
                return lk, world[f"A{i}"] @ lk

            if "ik" in lp:
                # exact ground/target contact: solve elbow so the lowest B point hits h
                target_z = tgt[2]
                bv = self.sub[f"B{i}"]

                def low(td):
                    _, kw = knee_world(td)
                    return (bv @ kw[:3, :3].T + kw[:3, 3])[:, 2].min()

                # scan from a straighter elbow toward more bend; first crossing wins
                grid = np.arange(theta_down - 60.0, theta_down + 45.0, 3.0)
                f = [low(g) - target_z for g in grid]
                for k in range(1, len(grid)):
                    if f[k - 1] > 0 >= f[k]:
                        lo, hi = grid[k - 1], grid[k]
                        for _ in range(22):
                            mid = 0.5 * (lo + hi)
                            if low(mid) - target_z > 0:
                                lo = mid
                            else:
                                hi = mid
                        theta_down = 0.5 * (lo + hi)
                        break
                else:
                    theta_down = float(grid[int(np.argmin(np.abs(f)))])
            lk, kw = knee_world(theta_down)
            local[f"knee_{i}"] = lk; world[f"knee_{i}"] = kw
            local[f"B{i}"] = np.eye(4); world[f"B{i}"] = kw
        return local, world

    def apply(self, local):
        for name, M in local.items():
            ob = self.nodes.get(name) or self.parts.get(name)
            ob.matrix_basis = Matrix(M.tolist())

    def world_points(self, world, names=None):
        pts = []
        for name, v in self.sub.items():
            if names and name not in names:
                continue
            W = world[name]
            pts.append(v @ W[:3, :3].T + W[:3, 3])
        return np.concatenate(pts)


# ---------------------------------------------------------------------------
# Camera
# ---------------------------------------------------------------------------
CAM_ELEV = 30.0


class Camera:
    def __init__(self):
        e = math.radians(CAM_ELEV)
        self.f = np.array([0.0, math.cos(e), -math.sin(e)])   # looking north, down 30 deg
        self.r = np.array([1.0, 0.0, 0.0])
        self.u = np.cross(-self.f, self.r)
        self.ortho = 150.0
        self.focus = np.zeros(3)
        cd = bpy.data.cameras.new("SpriteCam"); cd.type = "ORTHO"; cd.clip_start = 1.0; cd.clip_end = 3000.0
        self.ob = bpy.data.objects.new("SpriteCam", cd)
        bpy.context.scene.collection.objects.link(self.ob)
        bpy.context.scene.camera = self.ob

    def ab(self, pts):
        return pts @ self.r, pts @ self.u

    def fit(self, a_min, a_max, b_min, b_max, margin_px, size=TILE):
        half_w = max(abs(a_min), abs(a_max))            # keep ground origin on the centre column
        span = max(2 * half_w, b_max - b_min)
        self.ortho = span / (1.0 - 2.0 * margin_px / size)
        self.focus = self.u * (0.5 * (b_min + b_max))
        self.update()

    def update(self):
        self.ob.data.ortho_scale = self.ortho
        loc = self.focus - self.f * 1200.0
        Rm = np.column_stack([self.r, self.u, -self.f])
        M = np.eye(4); M[:3, :3] = Rm; M[:3, 3] = loc
        self.ob.matrix_world = Matrix(M.tolist())

    def to_px(self, pts, size=TILE):
        a = (pts - self.focus) @ self.r; b = (pts - self.focus) @ self.u
        return (a / self.ortho + 0.5) * size, (0.5 - b / self.ortho) * size


# ---------------------------------------------------------------------------
# Animation library
# ---------------------------------------------------------------------------
DIRECTIONS = {"NE": 45.0, "SE": -45.0, "SW": -135.0, "NW": 135.0}
FRONT = -90.0  # emotions face the viewer

STANCE_R = 50.0
HEIGHT = 39.0


def tau(t): return 2 * math.pi * t


class Anim:
    def __init__(self, rig):
        self.rig = rig
        az = rig.hip_az
        # foot azimuths: radial from each hip, eased 40% toward an even 72-deg spread
        even = {}
        order = [1, 2, 3, 4, 5]
        base = rig.front_az + 36.0
        for k, i in enumerate(order):
            even[i] = base + 72.0 * k
        self.foot_az = {}
        for i in order:
            d = ((even[i] - az[i] + 180) % 360) - 180
            self.foot_az[i] = az[i] + 0.4 * d

    def facing_yaw(self, world_dir_deg):
        return world_dir_deg - self.rig.front_az

    def foot(self, i, r=STANCE_R, daz=0.0, h=0.0, fwd=0.0, side=0.0):
        a = math.radians(self.foot_az[i] + daz)
        p = np.array([r * math.cos(a), r * math.sin(a), h])
        if fwd or side:
            f = math.radians(self.rig.front_az)
            p += fwd * np.array([math.cos(f), math.sin(f), 0]) + side * np.array([math.sin(f), -math.cos(f), 0])
        return p

    def base(self, yaw, height=HEIGHT):
        return {"root": {"yaw": yaw}, "height": height, "torso": {}, "limbs": {}}

    # -- grounded states (4 directions) -------------------------------------
    def idle(self, t, dirdeg):
        p = self.base(self.facing_yaw(dirdeg))
        w = tau(t)
        p["torso"] = {"dz": 0.9 * math.sin(w), "breath": 1.0 + 0.018 * math.sin(w),
                      "pitch": 1.6 * math.sin(w + 0.6), "roll": 1.2 * math.sin(2 * w + 1.0)}
        for i in range(1, 6):
            settle = 1.2 * math.sin(w + i * 1.3)
            p["limbs"][i] = {"ik": self.foot(i, STANCE_R + 0.6 * math.sin(w + i), daz=settle)}
        return p

    def run(self, t, dirdeg):
        p = self.base(self.facing_yaw(dirdeg), HEIGHT + 1.0)
        w = tau(t)
        p["torso"] = {"dz": 1.4 * math.cos(2 * w), "pitch": 4.0 + 1.5 * math.sin(2 * w),
                      "roll": 3.0 * math.sin(w)}
        stride = 12.0
        phase = {1: 0.0, 3: 0.0, 2: 0.5, 4: 0.5, 5: 0.5}   # alternating 2 + 3 leg "pentapod" groups
        jitter = {1: 0.0, 2: 0.06, 3: 0.08, 4: 0.0, 5: -0.06}
        for i in range(1, 6):
            ph = (t + phase[i] + jitter[i]) % 1.0
            duty = 0.55
            if ph < duty:                      # stance: foot sweeps backward
                u = ph / duty
                fwd = stride * (0.5 - u); h = 0.0
            else:                              # swing: lift and reach forward
                u = (ph - duty) / (1 - duty)
                fwd = stride * (-0.5 + u); h = 11.0 * math.sin(math.pi * u)
            p["limbs"][i] = {"ik": self.foot(i, STANCE_R, fwd=fwd, h=h)}
        return p

    # -- emotions (face the viewer) -----------------------------------------
    def front_pose(self, height=HEIGHT):
        return self.base(self.facing_yaw(FRONT), height)

    def yf(self, i):
        """Hip yaw (deg) that swings limb i to point straight at Rocky's front."""
        return ((self.rig.front_az - self.rig.hip_az[i] + 180.0) % 360.0) - 180.0

    def plant_rear(self, p, r=STANCE_R):
        for i in (2, 3, 4):
            p["limbs"][i] = {"ik": self.foot(i, r)}

    def arm(self, i, k_front, elev, inward, twist_extra=0.0):
        """FK for a gesturing front limb.  The upper limb is rolled 90 deg about its own
        axis so the elbow hinge folds sideways toward Rocky's midline (positive `inward`
        = hand toward the centre).  The roll direction is chosen so the hinge's lateral
        offset (the side-mounted elbows, esp. limb 5) lifts the forearm instead of
        dropping it."""
        L = self.rig.limb[i]
        off = L["knee_local"][0] + L["tip_local"][0]
        tw = -90.0 if off < 0 else 90.0
        bend_t = -1.0 if tw < 0 else 1.0          # tangent side a positive elbow angle moves toward
        in_t = 1.0 if self.yf(i) > 0 else -1.0    # tangent side of the midline for this limb
        return {"fk": (self.yf(i) * k_front, elev, inward * bend_t * in_t, tw + twist_extra)}

    def happy(self, t):
        """Joyful bounce; the two front limbs rise and clap their hands together 4x per loop."""
        w = tau(t)
        bounce = abs(math.sin(2 * w))
        p = self.front_pose(HEIGHT + 0.5)
        # once-per-loop wiggle, phase-shifted off the bounce/clap mirror axes so no frame repeats
        p["torso"] = {"dz": 3.0 * bounce, "roll": 4.0 * math.sin(w + 0.7), "yaw": 7.0 * math.sin(w + 0.7),
                      "breath": 1.0 + 0.02 * bounce}
        self.plant_rear(p)
        clap = 0.5 + 0.5 * math.cos(4 * w)
        for i in (1, 5):
            p["limbs"][i] = self.arm(i, 0.30, 42.0 + 6.0 * bounce, 40.0 + 45.0 * clap)
        return p

    def excited(self, t):
        """'AMAZE!': balance on the 3 rear legs, front limbs sweep high and flutter."""
        w = tau(t)
        bounce = abs(math.sin(2 * w))
        p = self.front_pose(HEIGHT + 1.5)
        p["torso"] = {"dz": 4.0 * bounce, "pitch": -6.0, "roll": 4.0 * math.sin(w), "yaw": 6.0 * math.sin(w),
                      "breath": 1.0 + 0.03 * bounce}
        self.plant_rear(p, STANCE_R - 3)
        for i, ph in ((1, 0.0), (5, math.pi / 2)):
            flutter = math.sin(6 * w + ph)
            p["limbs"][i] = {"fk": (self.yf(i) * (0.30 + 0.12 * math.sin(2 * w)), 58.0 + 8.0 * math.sin(2 * w + ph),
                                    -18.0 + 20.0 * flutter, 14.0 * math.sin(6 * w + ph))}
        return p

    def curious(self, t):
        """Echolocating side-to-side carapace tilt; limb 1 reaches its hand at the viewer."""
        w = tau(t)
        p = self.front_pose(HEIGHT + 1.0)
        p["torso"] = {"roll": 9.0 * math.sin(w), "pitch": 7.0 + 2.0 * math.sin(2 * w), "dz": 0.8 * math.sin(2 * w)}
        self.plant_rear(p)
        p["limbs"][5] = {"ik": self.foot(5, STANCE_R - 3, daz=-6.0)}
        reach = 0.5 - 0.5 * math.cos(w)
        p["limbs"][1] = {"fk": (self.yf(1) * (0.50 + 0.10 * math.sin(w)), 30.0 + 10.0 * reach,
                                40.0 - 28.0 * reach, 16.0 * math.sin(3 * w))}
        return p

    def sad(self, t):
        """Low weary slump, limbs drawn in under the body, slow heavy sigh."""
        w = tau(t)
        sigh = 0.5 - 0.5 * math.cos(w)
        p = self.front_pose(HEIGHT - 9.0)        # cone tip hovers ~2 mm above the floor at full sigh
        p["torso"] = {"dz": -2.2 * sigh, "pitch": 14.0 + 3.5 * sigh, "roll": 2.5 * math.sin(w),
                      "breath": 1.0 + 0.03 * math.sin(w)}
        for i in range(1, 6):
            front = i in (1, 5)
            # deflated sprawl: limbs splay wide and flat so the knees stay low
            p["limbs"][i] = {"ik": self.foot(i, STANCE_R + (2.0 if front else 1.0),
                                             daz=(-8.0 if i == 1 else 8.0 if i == 5 else 0.0) * (1.0 - 0.3 * sigh))}
        return p

    def sleep(self, t):
        """Carapace resting low, all five limbs folded tight underneath/around it, slow breathing."""
        w = tau(t)
        p = self.front_pose(-self.rig.torso_bottom + 0.6 + self._sleep_lift())
        p["torso"] = {"dz": 0.7 * math.sin(w), "breath": 1.0 + 0.024 * math.sin(w), "pitch": 2.0}
        for i in range(1, 6):
            p["limbs"][i] = {"fk": (0.0, -44.0 + 1.5 * math.sin(w + i), 138.0, 0.0)}
        return p

    def _sleep_lift(self):
        """Constant lift so the folded forearms rest on (not in) the floor through the breath cycle."""
        if not hasattr(self, "_sleep_lift_mm"):
            self._sleep_lift_mm = 0.0
            lo = np.inf
            for k in range(24):
                _, wd = self.rig.evaluate(self.sleep(k / 24.0))
                lo = min(lo, float(self.rig.world_points(wd)[:, 2].min()))
            self._sleep_lift_mm = max(0.0, -lo + 0.2)
        return self._sleep_lift_mm

    def greeting(self, t):
        """'Jazz hands': both front limbs up, rapid side-to-side waving + wrist wiggle."""
        w = tau(t)
        p = self.front_pose(HEIGHT + 0.5)
        p["torso"] = {"roll": 5.0 * math.sin(w), "dz": 1.0 * abs(math.sin(2 * w)), "yaw": 4.0 * math.sin(w)}
        self.plant_rear(p)
        for i, ph in ((1, 0.0), (5, math.pi)):
            wave = math.sin(4 * w + ph)
            p["limbs"][i] = {"fk": (self.yf(i) * 0.35 + 18.0 * wave, 46.0 + 5.0 * math.sin(8 * w + ph),
                                    -6.0 + 16.0 * math.sin(8 * w + ph + 0.8), 25.0 * wave)}
        return p

    def thinking(self, t):
        """Carapace cocked; the two front limbs tinker/tap their tips together in front."""
        w = tau(t)
        p = self.front_pose(HEIGHT)
        p["torso"] = {"roll": 9.0, "pitch": 6.0 + 1.0 * math.sin(w), "yaw": -6.0, "dz": 0.5 * math.sin(w)}
        self.plant_rear(p)
        tap1 = max(0.0, math.sin(2 * w)); tap5 = max(0.0, math.sin(2 * w + math.pi))
        p["limbs"][1] = self.arm(1, 0.55, 16.0 + 6.0 * tap1, 70.0 + 18.0 * tap1)
        p["limbs"][5] = self.arm(5, 0.55, 16.0 + 6.0 * tap5, 70.0 + 18.0 * tap5)
        return p

    def dragged(self, t):
        """Lifted off the ground: torso sways, all five limbs dangle and kick out of sync."""
        w = tau(t)
        p = self.front_pose(HEIGHT)
        p["root"]["lift"] = 14.0
        p["torso"] = {"roll": 7.0 * math.sin(w), "pitch": 4.0 * math.sin(w + 1.2), "dz": 1.0 * math.sin(2 * w)}
        ph = {1: 0.0, 2: 1.7, 3: 3.3, 4: 4.6, 5: 2.4}
        for i in range(1, 6):
            k = ph[i]
            p["limbs"][i] = {"fk": (8.0 * math.sin(w + k), -60.0 + 9.0 * math.sin(w + k),
                                    14.0 + 18.0 * math.sin(2 * w + k), 10.0 * math.sin(w + 2 * k))}
        return p


STATES = [
    # name, path (relative to out dir), frames, directional, shadow
    ("idle", "idle.png", 8, True, True),
    ("run", "run.png", 10, True, True),
    ("happy", "emotions/happy.png", 12, False, True),
    ("excited", "emotions/excited.png", 12, False, True),
    ("curious", "emotions/curious.png", 12, False, True),
    ("sad", "emotions/sad.png", 12, False, True),
    ("sleep", "emotions/sleep.png", 12, False, True),
    ("greeting", "emotions/greeting.png", 12, False, True),
    ("thinking", "emotions/thinking.png", 10, False, True),
    ("dragged", "emotions/dragged.png", 8, False, False),
]


def state_poses(anim, name, frames, directional):
    rows = []
    if directional:
        for dname in ("NE", "SE", "SW", "NW"):
            fn = getattr(anim, name)
            rows.append([fn(k / frames, DIRECTIONS[dname]) for k in range(frames)])
    else:
        fn = getattr(anim, name)
        rows.append([fn(k / frames) for k in range(frames)])
    return rows


# ---------------------------------------------------------------------------
# Rendering + pixel-art post-process
# ---------------------------------------------------------------------------


def setup_render(ss, samples):
    sc = bpy.context.scene
    sc.render.engine = "CYCLES"
    sc.cycles.device = "CPU"
    sc.cycles.samples = samples
    sc.cycles.use_adaptive_sampling = False
    sc.cycles.use_denoising = False
    sc.cycles.pixel_filter_type = "BOX"
    sc.cycles.filter_width = 0.5
    sc.cycles.max_bounces = 0
    sc.cycles.diffuse_bounces = 0
    sc.cycles.glossy_bounces = 0
    sc.cycles.transmission_bounces = 0
    sc.cycles.volume_bounces = 0
    sc.cycles.transparent_max_bounces = 0
    sc.render.film_transparent = True
    sc.render.resolution_x = TILE * ss
    sc.render.resolution_y = TILE * ss
    sc.render.resolution_percentage = 100
    sc.render.threads_mode = "AUTO"
    world = bpy.data.worlds.new("RockyWorld")
    sc.world = world
    world.light_settings.distance = 7.0      # AO reach in mm (scene units are mm)
    vl = sc.view_layers[0]
    vl.use_pass_z = True
    vl.use_pass_normal = True
    vl.use_pass_diffuse_color = True
    vl.use_pass_ambient_occlusion = True
    vl.use_pass_object_index = True
    ims = sc.render.image_settings
    try:
        ims.media_type = "MULTI_LAYER_IMAGE"
    except Exception:
        pass
    ims.file_format = "OPEN_EXR_MULTILAYER"
    ims.color_depth = "32"
    ims.exr_codec = "ZIP"


def read_exr(path):
    import OpenImageIO as oiio
    inp = oiio.ImageInput.open(path)
    if inp is None:
        raise RuntimeError(f"cannot open {path}: {oiio.geterror()}")
    chans = {}
    sub = 0
    while True:
        spec = inp.spec()
        data = inp.read_image(sub, 0, 0, spec.nchannels, "float")
        data = np.asarray(data).reshape(spec.height, spec.width, spec.nchannels)
        for k, nm in enumerate(spec.channelnames):
            chans[nm] = data[:, :, k]
        sub += 1
        if not inp.seek_subimage(sub, 0):
            break
    inp.close()

    def get(aliases, comps):
        out = []
        for c in comps:
            key = [k for k in chans for a in aliases if k.endswith(f".{a}.{c}")]
            if not key:
                raise KeyError(f"pass {aliases}.{c} missing; have {sorted(chans)}")
            out.append(chans[key[0]])
        return np.stack(out, -1)

    # Blender 5.x writes long pass names ("Diffuse Color"), 4.x short ones ("DiffCol")
    return {
        "alpha": get(("Combined",), "A")[..., 0],
        "albedo": get(("Diffuse Color", "DiffCol"), "RGB"),
        "normal": get(("Normal",), "XYZ"),
        "ao": get(("Ambient Occlusion", "AO"), "RGB")[..., 0],
        "index": get(("Object Index", "IndexOB"), "X")[..., 0],
        "depth": get(("Depth", "Z"), "Z")[..., 0],
    }


LIGHT = _unit((-0.60, -0.25, 0.75))     # key light: upper-left (screen), slightly toward the viewer
BANDS = np.array([0.40, 0.60, 0.82, 1.00, 1.18])
BAND_EDGES = np.array([0.40, 0.64, 0.90, 1.10])


def reduce_block(arr, ss, op):
    h, w = arr.shape[:2]
    a = arr.reshape(h // ss, ss, w // ss, ss, *arr.shape[2:])
    return op(a)


def pixelize(passes, ss):
    """Supersampled passes -> (rgba uint8 96x96, id map, depth map, opaque mask)."""
    A = passes["alpha"]
    cov = reduce_block(A, ss, lambda a: a.mean(axis=(1, 3)))
    opaque = cov >= 0.5
    w = (A > 0.5).astype(np.float64)
    wsum = reduce_block(w, ss, lambda a: a.sum(axis=(1, 3)))
    N = passes["normal"]
    nl = np.clip((N * LIGHT).sum(-1), 0, 1)
    sky = np.clip(N[..., 2], 0, 1)
    I = 0.26 + 0.92 * nl + 0.14 * sky
    I = I * (0.42 + 0.58 * np.clip(passes["ao"], 0, 1))
    alb = passes["albedo"]

    def wmean(x):
        if x.ndim == 2:
            return reduce_block(x * w, ss, lambda a: a.sum(axis=(1, 3))) / np.maximum(wsum, 1e-6)
        return reduce_block(x * w[..., None], ss, lambda a: a.sum(axis=(1, 3))) / np.maximum(wsum, 1e-6)[..., None]

    I_px = wmean(I)
    alb_px = wmean(alb)
    band = BANDS[np.digitize(I_px, BAND_EDGES)]
    col_lin = alb_px * band[..., None]
    col = quantize(lin_to_srgb(col_lin))
    # majority object id + nearest depth per pixel
    ids = np.round(passes["index"]).astype(np.int64)
    ids[A <= 0.5] = 0
    hb, wb = opaque.shape
    blk = ids.reshape(hb, ss, wb, ss).transpose(0, 2, 1, 3).reshape(hb, wb, ss * ss)
    idmap = np.zeros((hb, wb), np.int64)
    best = np.zeros((hb, wb))
    for v in np.unique(blk):
        if v == 0:
            continue
        c = (blk == v).sum(-1)
        upd = c > best
        idmap[upd] = v; best[upd] = c[upd]
    dep = passes["depth"].copy(); dep[A <= 0.5] = np.inf
    depmap = reduce_block(dep, ss, lambda a: a.min(axis=(1, 3)))
    return col, idmap, depmap, opaque


def outline(col, idmap, depmap, opaque, crease_mm=2.5):
    h, w = opaque.shape
    rgba = np.zeros((h, w, 4))
    rgba[..., :3] = col; rgba[..., 3] = opaque
    line = np.zeros((h, w), bool)
    rank = np.where(idmap >= 20, 3, np.where(idmap >= 10, 2, 1))
    for dy, dx in ((0, 1), (1, 0), (0, -1), (-1, 0)):
        q_op = np.zeros_like(opaque); q_id = np.zeros_like(idmap); q_d = np.full_like(depmap, np.inf); q_rank = np.zeros_like(rank)
        ys = slice(max(dy, 0), h + min(dy, 0)); yd = slice(max(-dy, 0), h + min(-dy, 0))
        xs = slice(max(dx, 0), w + min(dx, 0)); xd = slice(max(-dx, 0), w + min(-dx, 0))
        q_op[yd, xd] = opaque[ys, xs]; q_id[yd, xd] = idmap[ys, xs]; q_d[yd, xd] = depmap[ys, xs]; q_rank[yd, xd] = rank[ys, xs]
        both = opaque & q_op
        diff_id = both & (idmap != q_id)
        behind = depmap > q_d + 0.8
        near_tie = np.abs(depmap - q_d) <= 0.8
        # object-id edge: the farther pixel carries the line; touching joints -> distal part
        line |= diff_id & (behind | (near_tie & (rank > q_rank)) | (near_tie & (rank == q_rank) & (idmap > q_id)))
        # same-part depth crease (self occlusion)
        line |= both & (idmap == q_id) & (depmap > q_d + crease_mm)
    rgba[line, :3] = np.array(INNER_LINE) / 255.0
    # outer silhouette: transparent pixels touching the shape (4-neighbourhood)
    grow = np.zeros_like(opaque)
    grow[1:, :] |= opaque[:-1, :]; grow[:-1, :] |= opaque[1:, :]
    grow[:, 1:] |= opaque[:, :-1]; grow[:, :-1] |= opaque[:, 1:]
    ring = grow & ~opaque
    rgba[ring, :3] = np.array(OUTLINE) / 255.0
    rgba[ring, 3] = 1.0
    return rgba


def draw_shadow(rgba, cam, ellipses):
    """ellipses: list of (world_centre, world_radius, alpha). Drawn under the sprite."""
    h, w = rgba.shape[:2]
    yy, xx = np.mgrid[0:h, 0:w]
    sh = np.zeros((h, w))
    px_mm = cam.ortho / TILE
    for c, r, a in ellipses:
        cx, cy = cam.to_px(np.asarray(c)[None, :])
        rx_ = r / px_mm
        ry_ = r * math.sin(math.radians(CAM_ELEV)) / px_mm
        inside = ((xx + 0.5 - cx[0]) / rx_) ** 2 + ((yy + 0.5 - cy[0]) / max(ry_, 0.75)) ** 2 <= 1.0
        sh = np.maximum(sh, inside * a)
    free = rgba[..., 3] < 0.5
    m = free & (sh > 0)
    rgba[m, :3] = np.array(OUTLINE) / 255.0
    rgba[m, 3] = sh[m]
    return rgba


def write_png(path, rgba_f):
    arr = np.clip(np.round(rgba_f * 255.0), 0, 255).astype(np.uint8)
    h, w = arr.shape[:2]
    raw = b"".join(b"\x00" + arr[y].tobytes() for y in range(h))

    def chunk(tag, data):
        c = struct.pack(">I", len(data)) + tag + data
        return c + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)

    png = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 6, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")
    os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
    with open(path, "wb") as fh:
        fh.write(png)


def read_png_rgba(path):
    import OpenImageIO as oiio
    inp = oiio.ImageInput.open(path)
    spec = inp.spec()
    data = np.asarray(inp.read_image(0, 0, 0, spec.nchannels, "uint8")).reshape(spec.height, spec.width, spec.nchannels)
    inp.close()
    return data


# ---------------------------------------------------------------------------
# Verification renders
# ---------------------------------------------------------------------------


def rig_check_render(rig, world_neutral, path, statue_path=""):
    """4-angle Workbench render of the neutral rig (+ optional statue row)."""
    sc = bpy.context.scene
    prev_engine = sc.render.engine
    sc.render.engine = "BLENDER_WORKBENCH"
    sc.display.shading.light = "STUDIO"
    sc.display.shading.color_type = "OBJECT"
    sc.display.shading.show_cavity = True
    sc.display.shading.cavity_type = "BOTH"
    sc.display.shading.show_object_outline = True
    sc.render.film_transparent = False
    res = 520
    sc.render.resolution_x = res; sc.render.resolution_y = res
    ims = sc.render.image_settings
    try:
        ims.media_type = "IMAGE"
    except Exception:
        pass
    ims.file_format = "PNG"; ims.color_mode = "RGBA"; ims.color_depth = "8"
    cols = {"torso": (0.72, 0.52, 0.40, 1)}
    hues = {1: (0.85, 0.35, 0.30), 2: (0.35, 0.70, 0.35), 3: (0.30, 0.45, 0.85), 4: (0.85, 0.75, 0.30), 5: (0.70, 0.35, 0.80)}
    for i in range(1, 6):
        cols[f"A{i}"] = (*hues[i], 1)
        cols[f"B{i}"] = (*[0.55 + 0.45 * c for c in hues[i]], 1)
    for n, ob in rig.parts.items():
        ob.color = cols[n]
    cd = bpy.data.cameras.new("CheckCam"); cd.type = "ORTHO"; cd.clip_start = 1; cd.clip_end = 5000
    cam = bpy.data.objects.new("CheckCam", cd); sc.collection.objects.link(cam)
    old_cam = sc.camera; sc.camera = cam
    pts = rig.world_points(world_neutral)
    ctr = (pts.min(0) + pts.max(0)) / 2
    span = float((pts.max(0) - pts.min(0)).max()) * 1.18
    cd.ortho_scale = span
    views = [("front", (0, -1, 0.0)), ("side", (1, 0, 0.0)), ("top", (0, -0.001, 1)), ("3/4 iso", (1, -1, 0.9))]
    statue_ob = None
    rows = []
    groups = [list(rig.parts.values())]
    if statue_path and os.path.exists(statue_path):
        statue_ob = import_stl(statue_path)
        sv = mesh_np(statue_ob.data)
        # put statue at the same footprint centre / scale for side-by-side sanity check
        off = np.array([ctr[0], ctr[1], 0.0]) - np.array([(sv[:, 0].min() + sv[:, 0].max()) / 2,
                                                         (sv[:, 1].min() + sv[:, 1].max()) / 2, sv[:, 2].min()])
        statue_ob.location = Vector(off.tolist())
        statue_ob.color = (0.75, 0.62, 0.52, 1)
        groups.append([statue_ob])
    tmp = path + ".tmp.png"
    for gi, group in enumerate(groups):
        for ob in list(rig.parts.values()) + ([statue_ob] if statue_ob else []):
            ob.hide_render = ob not in group
        row = []
        for vname, d in views:
            d = _unit(d)
            cam.location = Vector((ctr + d * 1500).tolist())
            up = (0, 1, 0) if abs(d[2]) > 0.99 else (0, 0, 1)
            cam.rotation_euler = Vector((-d).tolist()).to_track_quat("-Z", "Y" if abs(d[2]) > 0.99 else "Y").to_euler()
            sc.render.filepath = tmp
            bpy.ops.render.render(write_still=True)
            row.append(read_png_rgba(tmp)[..., :3])
        rows.append(np.concatenate(row, 1))
    os.remove(tmp)
    img = np.concatenate(rows, 0).astype(np.float64) / 255.0
    write_png(path, np.concatenate([img, np.ones(img.shape[:2] + (1,))], -1))
    for ob in rig.parts.values():
        ob.hide_render = False
    if statue_ob:
        bpy.data.objects.remove(statue_ob)
    sc.camera = old_cam
    bpy.data.objects.remove(cam)
    sc.render.engine = prev_engine
    print(f"rig check written: {path}")


def contact_sheet(sheets, path):
    """Sample frames from every state, 2x nearest-neighbour, on a light backdrop."""
    scale = 2
    cols = 8
    rows_imgs = []
    bg = np.array([0.90, 0.89, 0.86])
    for name, sheet, frames, directional in sheets:
        n_rows = 4 if directional else 1
        picks = []
        for r in range(n_rows):
            k_list = range(frames) if not directional else [0, frames // 2]
            for k in k_list:
                picks.append(sheet[r * TILE:(r + 1) * TILE, k * TILE:(k + 1) * TILE])
        picks = picks[:cols]
        while len(picks) < cols:
            picks.append(np.zeros((TILE, TILE, 4)))
        row = np.concatenate(picks, 1)
        rows_imgs.append(row)
    img = np.concatenate(rows_imgs, 0)
    img = img.repeat(scale, 0).repeat(scale, 1)
    a = img[..., 3:4]
    # checker-ish light backdrop so semi-transparent shadows are visible
    h, w = img.shape[:2]
    yy, xx = np.mgrid[0:h, 0:w]
    checker = (((yy // (TILE * scale)) + (xx // (TILE * scale))) % 2)[..., None]
    back = bg * (1 - 0.04 * checker)
    out = img[..., :3] * a + back * (1 - a)
    write_png(path, np.concatenate([out, np.ones((h, w, 1))], -1))
    print(f"contact sheet written: {path} ({w}x{h})")


# ---------------------------------------------------------------------------
# main
# ---------------------------------------------------------------------------


def main():
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    args = parse_args(argv)
    t0 = time.time()
    bpy.ops.wm.read_factory_settings(use_empty=True)
    rig = Rig(args.stl_dir, args.decimate, args.limb1_hand)
    anim = Anim(rig)
    neutral = anim.idle(0.0, FRONT)
    neutral["torso"] = {}
    for i in range(1, 6):
        neutral["limbs"][i] = {"ik": anim.foot(i)}
    loc_n, world_n = rig.evaluate(neutral)
    rig.apply(loc_n)
    rig.paint(world_n)
    # contact report for the neutral stance
    for i in range(1, 6):
        W = world_n[f"B{i}"]; v = rig.sub[f"B{i}"] @ W[:3, :3].T + W[:3, 3]
        hipw = world_n[f"hip_{i}"][:3, 3]
        print(f"  neutral limb {i}: hip at {np.round(hipw, 1)}  foot low z={v[:, 2].min():+.2f} mm")
    if args.rig_check:
        rig_check_render(rig, world_n, args.rig_check, args.statue)
    if args.rig_only:
        print(f"done (rig only) in {time.time() - t0:.1f}s")
        return

    cam = Camera()
    only = [s for s in args.only.split(",") if s]
    states = [s for s in STATES if not only or s[0] in only]
    # -- pass 1: poses for every frame + global framing --------------------
    all_rows = {}
    a_min = b_min = np.inf; a_max = b_max = -np.inf
    for name, rel, frames, directional, shadow in STATES:     # framing always uses ALL states
        rows = state_poses(anim, name, frames, directional)
        all_rows[name] = rows
        sa = [np.inf, -np.inf, np.inf, -np.inf]
        zlo = np.inf
        for row in rows:
            for pose in row:
                _, wd = rig.evaluate(pose)
                pts = rig.world_points(wd)
                a, b = cam.ab(pts)
                sa = [min(sa[0], a.min()), max(sa[1], a.max()), min(sa[2], b.min()), max(sa[3], b.max())]
                zlo = min(zlo, float(pts[:, 2].min()))
        print(f"  extent {name:9s}: a=[{sa[0]:6.1f},{sa[1]:6.1f}]  b=[{sa[2]:6.1f},{sa[3]:6.1f}]  lowest z={zlo:+.2f} mm")
        if shadow and zlo < -1.0:                              # grounded states only
            print(f"  WARNING: {name} sinks {-zlo:.1f} mm below the floor")
        a_min, a_max = min(a_min, sa[0]), max(a_max, sa[1])
        b_min, b_max = min(b_min, sa[2]), max(b_max, sa[3])
    cam.fit(a_min, a_max, b_min, b_max, margin_px=7.5)
    print(f"camera: ortho_scale={cam.ortho:.2f} mm over {TILE}px ({cam.ortho / TILE:.3f} mm/px), "
          f"extent a=[{a_min:.1f},{a_max:.1f}] b=[{b_min:.1f},{b_max:.1f}]")
    gx, gy = cam.to_px(np.zeros((1, 3)))
    print(f"floor anchor (ground origin) at pixel ({gx[0]:.2f}, {gy[0]:.2f}) in every frame")
    if args.plan_only:
        return

    setup_render(args.supersample, args.samples)
    tmp_dir = args.tmp_dir or os.path.join(bpy.app.tempdir or "/tmp", "rocky_passes")
    os.makedirs(tmp_dir, exist_ok=True)
    sheets = []
    for name, rel, frames, directional, shadow in states:
        rows = all_rows[name]
        sheet = np.zeros((TILE * len(rows), TILE * frames, 4))
        ts = time.time()
        for r, row in enumerate(rows):
            for k, pose in enumerate(row):
                local, wd = rig.evaluate(pose)
                rig.apply(local)
                exr = os.path.join(tmp_dir, f"{name}_{r}_{k}.exr")
                bpy.context.scene.render.filepath = exr
                bpy.ops.render.render(write_still=True)
                passes = read_exr(exr)
                os.remove(exr)
                col, idm, dep, op = pixelize(passes, args.supersample)
                tile = outline(col, idm, dep, op)
                if shadow:
                    ell = []
                    tc = wd["torso_ctrl"][:3, 3]
                    ell.append(((tc[0], tc[1], 0.0), 26.0 - 0.25 * max(0.0, tc[2] - HEIGHT - 4), 0.30))
                    for i in range(1, 6):
                        lp = pose["limbs"][i]
                        if "ik" in lp and lp["ik"][2] < 0.5:
                            W = wd[f"B{i}"]; v = rig.sub[f"B{i}"] @ W[:3, :3].T + W[:3, 3]
                            lo = v[np.argsort(v[:, 2])[:12]].mean(0)
                            ell.append(((lo[0], lo[1], 0.0), 4.2, 0.48))
                    tile = draw_shadow(tile, cam, ell)
                if tile[0, :, 3].any() or tile[-1, :, 3].any() or tile[:, 0, 3].any() or tile[:, -1, 3].any():
                    print(f"  WARNING: {name} row {r} frame {k} touches the tile border")
                sheet[r * TILE:(r + 1) * TILE, k * TILE:(k + 1) * TILE] = tile
        out = os.path.join(args.out_dir, rel)
        write_png(out, sheet)
        sheets.append((name, sheet, frames, directional))
        print(f"wrote {out}  {sheet.shape[1]}x{sheet.shape[0]}  ({len(rows)} row(s) x {frames} frames, {time.time() - ts:.1f}s)")
    if args.preview and not only:
        contact_sheet(sheets, args.preview)
    print(f"all done in {time.time() - t0:.1f}s")


if __name__ == "__main__":
    main()
