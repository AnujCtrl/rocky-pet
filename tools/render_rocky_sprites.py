#!/usr/bin/env python3
"""Assemble + rig the official articulated Rocky figure STLs in Blender and render the
"Style B" unified 2D pixel-art sprite sheets (96x96 tiles) for the desktop pet.

Usage (either form works; the first re-launches itself inside Blender):

    python3 tools/render_rocky_sprites.py [--only idle,run] [--out-dir DIR] [--mirror-dir DIR]
    blender -b --factory-startup --python tools/render_rocky_sprites.py -- [...]
    python3 tools/render_rocky_sprites.py --check        # only verify the sheets on disk

Outputs: 12 sheets in ``assets/sprites`` (embedded by the Rust app).  The 10 sheets the Python
app and the HTML POC boards use are mirrored byte-for-byte into ``src/rocky_pet/assets``.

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
   Grounded feet use a 2-link IK + exact ground-contact solve; hands that grip something
   (ladder rails, the zipline, each other) use a least-squares FK solve (``solve_limb``).
3. Render each frame with Cycles at a supersampled resolution, writing albedo,
   normal, AO, object-index and depth passes (multilayer EXR).  No light is rendered:
   shading happens in post, which is what lets the left-facing rows be mirrored
   *before* lighting (exact mirrored silhouette, key light still from the upper left).
4. ``style_b``: clean mineral paint zones -> ``pixelize`` (cel bands, one shared palette)
   -> ``outline`` (1px ``OUTLINE`` silhouette + 1px internal part / depth-crease lines).
   ``tools/render_blip_a.py`` imports this very function for the ship and the trophies.

The 2D camera
-------------
Orthographic at 6 degrees of elevation: eye level, with just enough tilt to see the top of the
carapace.  Scale (``MM_PER_PX``) and floor line (``FLOOR_ROW``) are constants, not fitted, so
every state shares them and Rocky never hops when he changes state.  Feet are fanned in screen x,
and each planted foot's height follows its depth (``floor_z``), which puts the contact points of
all five feet on one horizontal pixel row.

Contracts with ``crates/rocky-core`` (change them together):
    FLOOR_ROW     tile row of the floor line: 96 - ``anim::FOOT_BOTTOM_PAD_1X``
    ZIP_GRIP_ROW  row where the cable crosses x = 48 in zip.png: FLOOR_ROW - ``HEAD_ROOM_1X``
    RAIL_PX       ladder rail centre, px either side of x = 48 in climb.png
    WALK_PX       distance walked per run loop (``WALK_SPEED_1X`` * 10 frames / ``RUN_FPS``)

Needs Blender 4.2+/5.x whose Python has NumPy, SciPy and OpenImageIO.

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
DEFAULT_STL_DIR = os.environ.get(
    "ROCKY_STL_DIR",
    os.path.expanduser(
        "~/.cache/rocky-pet/rocky-statue-figure-files/Action_figure_Unsupported_STLS"
    ),
)
DEFAULT_OUT_DIR = os.path.join(REPO, "assets", "sprites")
DEFAULT_MIRROR_DIR = os.path.join(REPO, "src", "rocky_pet", "assets")
DEFAULT_PREVIEW = os.path.join(REPO, "assets_raw", "rocky_3d_sheets_preview.png")

TILE = 96                       # 1x sprite tile; the app scales by a whole number
CAM_ELEV = 6.0                  # degrees above eye level
MM_PER_PX = 1.417               # rig millimetres per 1x pixel, in every sheet
FLOOR_ROW = TILE - 13           # feet end on row 82; row 83 is the taskbar's first row
ZIP_GRIP_ROW = FLOOR_ROW - 64   # the zipline crosses the tile's centre column here
RAIL_PX = 9.0                   # ladder rail centres sit this far either side of x = 48
WALK_PX = 20.0                  # ground covered per run loop: 24 px/s * 10 frames / 12 fps
CLIMB_PX = 40.0                 # height climbed per climb loop without the grips slipping


def parse_args(argv):
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    p.add_argument("--stl-dir", default=DEFAULT_STL_DIR, help="directory with torso.stl, 1-A.stl .. 5-B.stl")
    p.add_argument("--out-dir", default=DEFAULT_OUT_DIR, help="flat sheet directory (idle.png, run.png, climb.png ...)")
    p.add_argument("--mirror-dir", default=DEFAULT_MIRROR_DIR,
                   help="Python asset directory that gets copies (idle.png, run.png, emotions/*.png; '' to skip)")
    p.add_argument("--preview", default=DEFAULT_PREVIEW, help="contact sheet PNG path ('' to skip)")
    p.add_argument("--rig-check", default="", help="write a 4-angle neutral-rig verification PNG here")
    p.add_argument("--statue", default="", help="optional statue STL rendered next to the rig check")
    p.add_argument("--only", default="", help="comma list of states to render (default: all)")
    p.add_argument("--rig-only", action="store_true", help="build rig (+rig check) and exit")
    p.add_argument("--plan-only", action="store_true", help="print per-state framing and floor contact, then exit")
    p.add_argument("--check", action="store_true", help="verify the sheets on disk and exit (no rendering)")
    p.add_argument("--supersample", type=int, default=8, help="render scale factor before pixel reduction")
    p.add_argument("--samples", type=int, default=12, help="Cycles samples per (supersampled) pixel")
    p.add_argument("--device", choices=("auto", "cpu"), default="auto", help="auto = OptiX/CUDA/HIP if present")
    p.add_argument("--decimate", type=float, default=0.30, help="mesh decimation ratio for rendering")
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


def floor_z(y):
    """Height (mm) at which a point ``y`` mm behind the body still projects onto the floor row."""
    return -y * math.tan(math.radians(CAM_ELEV))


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
# Shared Style B accents: gold / amber / obsidian / Xenonite teal / signal red.  Rocky, the Blip-A
# hull and the trophies are all quantised to this one palette, so nothing on screen is off-family.
ACCENT_HEX = [
    "8a5420", "b87a2c", "dc9a38", "f2b84a", "ffdc8c",   # bronze -> gold trim
    "0f161c", "1b2a33", "16302f", "2d4a4c",             # obsidian glass, alcove teal-black
    "5df0cf", "d8fff2",                                  # lit Xenonite
    "7c1c22", "d2402c", "f58a34", "ffc24a",             # Astrophage red, engine amber
    "f4ecd8", "a7b4ba", "66747c",                       # ceramic white, steel
]
PALETTE = np.array([[int(h[i:i + 2], 16) for i in (0, 2, 4)] for h in PALETTE_HEX + ACCENT_HEX], np.float64) / 255.0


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


FIELD_SCALE = 0.5                # the paint fields reach ~2; vertex colours hold 0..1


def soften(co, x, sigma, k=96):
    """Gaussian average (``sigma`` mm) of vertex values over the surface points around each vertex."""
    from scipy.spatial import cKDTree
    reach = 2.5 * sigma
    tree = cKDTree(co)
    crowd = np.mean([len(c) for c in tree.query_ball_point(co[::max(1, len(co) // 200)], reach)])
    if crowd > k:                                  # dense mesh: an even subsample is enough
        src = np.random.default_rng(3).permutation(len(co))[:max(k, int(len(co) * k / crowd))]
        tree, x = cKDTree(co[src]), x[src]
    d, j = tree.query(co, k=min(k, len(x)), distance_upper_bound=reach)
    w = np.where(np.isfinite(d), np.exp(-0.5 * (np.where(np.isfinite(d), d, 0.0) / sigma) ** 2), 0.0)
    near = x[np.minimum(j, len(x) - 1)]
    total = np.maximum(w.sum(1), 1e-9)
    return (near * (w[..., None] if x.ndim == 2 else w)).sum(1) / (total[:, None] if x.ndim == 2 else total)


def paint_minerals(obj, kind, up_world_R, seed):
    """Bake terracotta/ochre/verdigris/granite zone fields into a vertex colour layer.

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
    # Style B paints flat zones.  Smooth the colour on the mesh, not on screen, and store what the
    # zones are thresholded from (see mineral_albedo): the paint then sticks to the moving rock.
    fine = soften(co, col, 0.64)
    ratio = fine[:, 1] / np.maximum(fine[:, 0], 1e-4)
    luma = col @ np.array([0.2126, 0.7152, 0.0722])
    crack = soften(co, luma, 0.32) / np.maximum(soften(co, luma, 4.25), 1e-4)
    fields = np.stack([ratio, soften(co, ratio, 1.56), crack], 1) * FIELD_SCALE
    attr = me.color_attributes.new("mineral", "FLOAT_COLOR", "POINT")
    rgba = np.concatenate([np.clip(fields, 0, 1), np.ones((len(fields), 1))], 1)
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

    def torso_frames(self, pose):
        """(local, world) matrices of the root and torso: everything the limbs hang from."""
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
        return local, world

    def _solve_foot(self, i, lp, root, Wt):
        """2-link IK for a foot target, then bend the elbow until the lowest *visible* point of the
        claw sits exactly on the target's screen row.  Returns (hip rotation in torso space, elbow)."""
        L = self.limb[i]
        s = 1.0 if ROLL[i] == 0 else -1.0
        ball = np.asarray(BALL[i]) - self.pivot
        hip_w = (Wt @ np.r_[ball, 1.0])[:3]
        tgt = (root @ np.r_[lp["ik"], 1.0])[:3]
        LA, tip, bv = L["L_A"], L["tip_local"], self.sub[f"B{i}"]
        L2 = math.hypot(tip[1], tip[2]); gam = math.degrees(math.atan2(tip[1], tip[2]))
        dv = tgt - hip_w
        rho = math.hypot(dv[0], dv[1])
        rho_hat = np.array([dv[0], dv[1], 0.0]) / max(rho, 1e-6)
        row = tgt[2] - floor_z(tgt[1])            # screen height: z + y * tan(camera elevation)
        raise_tip, best = 0.0, None
        for _ in range(8):
            h = dv[2] + raise_tip
            D = min(max(math.hypot(rho, h), abs(LA - L2) + 1e-3), LA + L2 - 1e-3)
            beta = math.degrees(math.acos(np.clip((LA * LA + L2 * L2 - D * D) / (2 * LA * L2), -1, 1)))
            psi = math.degrees(math.acos(np.clip((LA * LA + D * D - L2 * L2) / (2 * LA * D), -1, 1)))
            Rw = self._hip_R(rho_hat, np.array([0.0, 0, 1]), math.degrees(math.atan2(h, rho)) + psi, ROLL[i],
                             lp.get("twist", 0.0))
            Rl = Wt[:3, :3].T @ Rw
            A = Wt @ T(ball) @ R4(Rl) @ T(L["knee_local"])

            def low(td):
                kw = A @ R4(rx(s * td))
                v = bv @ kw[:3, :3].T + kw[:3, 3]
                return (v[:, 2] - floor_z(v[:, 1])).min() - row

            # scan from a straighter elbow toward more bend; first crossing wins
            theta = (180.0 - beta) + s * gam
            grid = np.arange(theta - 60.0, theta + 45.0, 3.0)
            f = [low(g) for g in grid]
            for k in range(1, len(grid)):
                if f[k - 1] > 0 >= f[k]:
                    lo, hi = grid[k - 1], grid[k]
                    for _ in range(22):
                        mid = 0.5 * (lo + hi)
                        lo, hi = (mid, hi) if low(mid) > 0 else (lo, mid)
                    return Rl, 0.5 * (lo + hi)
            k = int(np.argmin(np.abs(f)))
            if best is None or abs(f[k]) < best[0]:
                best = (abs(f[k]), Rl, float(grid[k]))
            if best[0] < 0.05:
                break
            raise_tip -= f[k]                      # out of the elbow's range: aim the hip higher / lower
        return best[1], best[2]

    def evaluate(self, pose):
        """pose -> (local, world) dicts of 4x4 matrices for every node/part."""
        local, world = self.torso_frames(pose)
        Wt = world["torso_ctrl"]
        for i in range(1, 6):
            L = self.limb[i]
            lp = pose["limbs"][i]
            ball_local = np.asarray(BALL[i]) - self.pivot
            roll = ROLL[i]
            s = 1.0 if roll == 0 else -1.0
            if "ik" in lp:
                Rl, theta_down = self._solve_foot(i, lp, world["rocky_root"], Wt)
            else:
                yaw, e, theta_down, twist = lp["fk"]
                a = math.radians(self.hip_az[i] + yaw)
                rho_hat = np.array([math.cos(a), math.sin(a), 0.0])
                Rl = self._hip_R(rho_hat, np.array([0.0, 0, 1]), e, roll, twist)
            local[f"hip_{i}"] = T(ball_local) @ R4(Rl)
            world[f"hip_{i}"] = Wt @ local[f"hip_{i}"]
            local[f"A{i}"] = np.eye(4)
            world[f"A{i}"] = world[f"hip_{i}"]
            lk = T(L["knee_local"]) @ R4(rx(s * theta_down))
            kw = world[f"A{i}"] @ lk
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
# The outline adds one pixel below the lowest filled pixel, and rounded claw tips need a little
# extra reach to cover half of their last pixel: together this puts the outline on FLOOR_ROW - 1.
CONTACT_PX = 0.55


class Camera:
    """Fixed orthographic sprite camera: same scale and same floor row in every frame."""

    def __init__(self):
        e = math.radians(CAM_ELEV)
        self.f = np.array([0.0, math.cos(e), -math.sin(e)])   # looking "north", barely down
        self.r = np.array([1.0, 0.0, 0.0])
        self.u = np.cross(-self.f, self.r)
        self.ortho = MM_PER_PX * TILE
        self.focus = self.u * (self.ortho * ((FLOOR_ROW - CONTACT_PX) / TILE - 0.5))
        cd = bpy.data.cameras.new("SpriteCam"); cd.type = "ORTHO"; cd.clip_start = 1.0; cd.clip_end = 3000.0
        self.ob = bpy.data.objects.new("SpriteCam", cd)
        bpy.context.scene.collection.objects.link(self.ob)
        bpy.context.scene.camera = self.ob
        cd.ortho_scale = self.ortho
        M = np.eye(4); M[:3, :3] = np.column_stack([self.r, self.u, -self.f]); M[:3, 3] = self.focus - self.f * 1200.0
        self.ob.matrix_world = Matrix(M.tolist())

    def to_px(self, pts, size=TILE):
        a = (pts - self.focus) @ self.r; b = (pts - self.focus) @ self.u
        return (a / self.ortho + 0.5) * size, (0.5 - b / self.ortho) * size


# ---------------------------------------------------------------------------
# Animation library: every pose is composed for the 2D screen
# ---------------------------------------------------------------------------
# World axes after the facing yaw: +x = screen right, +y = away from the viewer, +z = up.
FRONT = -90.0                   # facing the viewer
AWAY = 90.0                     # facing into the screen (climbing)

STANCE_R = 50.0
HEIGHT = 41.0                   # carapace pivot above the floor when standing
DEPTH = 0.30                    # planted feet keep this share of their natural depth


def tau(t): return 2 * math.pi * t


class Anim:
    def __init__(self, rig):
        self.rig = rig
        az = rig.hip_az
        # foot azimuths: radial from each hip, eased 40% toward an even 72-deg spread
        base = rig.front_az + 36.0
        self.foot_az = {}
        for k, i in enumerate((1, 2, 3, 4, 5)):
            d = ((base + 72.0 * k - az[i] + 180) % 360) - 180
            self.foot_az[i] = az[i] + 0.4 * d

    # -- helpers --------------------------------------------------------------
    def facing_yaw(self, world_dir_deg):
        return world_dir_deg - self.rig.front_az

    def base(self, yaw, height=HEIGHT):
        return {"root": {"yaw": yaw}, "height": height, "torso": {}, "limbs": {}}

    def front_pose(self, height=HEIGHT):
        return self.base(self.facing_yaw(FRONT), height)

    def order(self, yaw, limbs=(1, 2, 3, 4, 5)):
        """``limbs`` sorted left to right on screen, by where their natural feet fall."""
        return sorted(limbs, key=lambda i: math.cos(math.radians(self.foot_az[i] + yaw)))

    def plant(self, yaw, i, x, h=0.0):
        """IK target for a foot at screen x (mm), ``h`` mm above the floor row."""
        y = STANCE_R * DEPTH * math.sin(math.radians(self.foot_az[i] + yaw))
        return {"ik": rz(-yaw) @ np.array([x, y, h + floor_z(y)]), "h": h}

    def stand(self, p, spread, limbs=(1, 2, 3, 4, 5)):
        """Plant ``limbs`` at the screen positions in ``spread`` (left to right)."""
        yaw = p["root"]["yaw"]
        for i, x in zip(self.order(yaw, limbs), spread):
            p["limbs"][i] = self.plant(yaw, i, x)
        return p

    def tripod(self, p, spread=(-49.0, -9.0, 49.0)):
        """Stand on the three rear limbs; the two front ones are free to gesture."""
        return self.stand(p, spread, (2, 3, 4))

    def fronts(self, yaw):
        """The two front limbs as (screen left, screen right)."""
        return self.order(yaw, (1, 5))

    def reach(self, p, i, tip, knee, knee_w=0.12):
        """FK limb entry whose claw tip lands on world point ``tip`` with the elbow near ``knee``."""
        from scipy.optimize import least_squares
        rig, L = self.rig, self.rig.limb[i]
        W = rig.torso_frames(p)[1]["torso_ctrl"]
        ball, up = np.asarray(BALL[i]) - rig.pivot, np.array([0.0, 0.0, 1.0])
        tl = np.r_[L["tip_local"], 1.0]
        tip, knee = np.asarray(tip, float), np.asarray(knee, float)
        s = 1.0 if ROLL[i] == 0 else -1.0

        def fk(q):
            a = math.radians(rig.hip_az[i] + q[0])
            A = W @ T(ball) @ R4(rig._hip_R(np.array([math.cos(a), math.sin(a), 0.0]), up, q[1], ROLL[i], q[3]))
            K = A @ T(L["knee_local"])
            return (K @ R4(rx(s * q[2])) @ tl)[:3], K[:3, 3]

        def residual(q):
            at, kn = fk(q)
            return np.r_[at - tip, knee_w * (kn - knee), 0.01 * q[3], 0.004 * q[0],
                         0.5 * min(0.0, q[2] - 5.0), 0.5 * max(0.0, q[2] - 150.0)]   # elbow limits

        best = min((least_squares(residual, (y0, e0, 60.0, 0.0), max_nfev=120)
                    for y0 in (-40, 0, 40) for e0 in (-40, 10, 55)), key=lambda r: r.cost)
        miss = float(np.linalg.norm(fk(best.x)[0] - tip))
        return {"fk": tuple(best.x), "miss": miss}

    def yf(self, i):
        """Hip yaw (deg) that swings limb i to point straight at Rocky's front."""
        return ((self.rig.front_az - self.rig.hip_az[i] + 180.0) % 360.0) - 180.0

    def settle(self, p):
        """Lift that rests a folded (FK) pose on the floor row: its lowest point touches down."""
        e = math.radians(CAM_ELEV); u = np.array([0.0, math.sin(e), math.cos(e)])
        return -float((self.rig.world_points(self.rig.evaluate(p)[1]) @ u).min()) / math.cos(e)

    # -- locomotion -------------------------------------------------------------
    def idle(self, t, facing=FRONT):
        """Planted on all five feet, breathing.  The carapace bobs by whole pixels and does not
        turn: its rock texture is redrawn identically, so the calmest state never shimmers."""
        p = self.base(self.facing_yaw(facing))
        p["torso"] = {"dz": round(1.3 * math.sin(tau(t))) * MM_PER_PX}
        return self.stand(p, (-56.0, -31.0, 5.0, 33.0, 56.0))

    def run(self, t, facing=0.0):
        """Side-on walk to the right.  Alternating 3 + 2 feet; stance feet stay put on the ground."""
        yaw = self.facing_yaw(facing); p = self.base(yaw); w = tau(t)
        p["torso"] = {"dz": 1.8 * math.cos(2 * w), "pitch": 5.0 + 1.5 * math.sin(2 * w), "roll": 2.0 * math.sin(w)}
        duty, lift = 0.56, 13.0
        stride = duty * WALK_PX * MM_PER_PX      # the stance sweep equals the ground covered: no skating
        for i, x, ph in zip(self.order(yaw), (-50.0, -27.0, 2.0, 28.0, 52.0), (0.0, 0.50, 0.05, 0.55, 0.08)):
            f = (t + ph) % 1.0
            if f < duty:                         # stance: sweeps backward with the ground
                dx, h = stride * (0.5 - f / duty), 0.0
            else:                                # swing: lift and reach forward
                u = (f - duty) / (1 - duty)
                dx, h = stride * (u - 0.5), lift * math.sin(math.pi * u)
            p["limbs"][i] = self.plant(yaw, i, x + dx, h)
        return p

    def climb(self, t):
        """Front elevation of a ladder climb, back to the viewer: hands and feet walk up the two
        rails in diagonal pairs.  A gripping claw moves down at exactly the climbing speed."""
        yaw = self.facing_yaw(AWAY); H = 51.0
        p = self.base(yaw, H); w = tau(t)
        rail, sweep = RAIL_PX * MM_PER_PX, 0.5 * CLIMB_PX * MM_PER_PX
        p["torso"] = {"dz": 1.2 * math.sin(2 * w), "pitch": -14.0, "roll": 4.0 * math.cos(w), "yaw": 4.0 * math.cos(w)}

        def grip(ph):
            """(height in the sweep, how far the claw is off the rail 0..1)"""
            f = (t + ph) % 1.0
            if f < 0.5:
                return sweep * (0.5 - 2 * f), 0.0
            u = 2 * f - 1.0
            return sweep * (float(smoothstep(0, 1, u)) - 0.5), math.sin(math.pi * u)

        (hl, hr), (fl, fr) = self.fronts(yaw), self.order(yaw, (2, 4))
        for i, side, ph, z, depth, knee in ((hl, -1, 0.0, 42.5, 26.0, (36.0, 8.0, 17.0)), (hr, 1, 0.5, 42.5, 26.0, (36.0, 8.0, 17.0)),
                                            (fl, -1, 0.5, -33.0, 18.0, (41.0, 0.0, -3.0)), (fr, 1, 0.0, -33.0, 18.0, (41.0, 0.0, -3.0))):
            dz, off = grip(ph)
            p["limbs"][i] = self.reach(p, i, (side * (rail + 4.0 * off), depth - 8.0 * off, H + z + dz),
                                       (side * knee[0], knee[1], H + knee[2] + 0.5 * dz))
        p["limbs"][3] = self.reach(p, 3, (3.0 * math.sin(w), 4.0, H - 45.0 + 3.0 * math.sin(2 * w)), (8.0, -26.0, H - 8.0))
        return p

    def zip(self, t):
        """Hanging under a cable that falls to the right: both front claws stay hooked on it while
        the body swings and the three rear limbs dangle."""
        yaw = self.facing_yaw(-62.0); w = tau(t)
        e = math.radians(CAM_ELEV)
        cable = (FLOOR_ROW - ZIP_GRIP_ROW) * MM_PER_PX / math.cos(e)     # cable height over the floor at x = 0
        H = cable - 44.0
        p = self.base(yaw, H)
        p["torso"] = {"x": 3.0 * math.sin(w), "roll": 5.0 + 5.0 * math.sin(w), "pitch": 4.0 * math.sin(w + 1.2),
                      "dz": 0.8 * math.sin(2 * w)}
        for i, side in zip(self.fronts(yaw), (-1, 1)):
            x = side * 10.0
            p["limbs"][i] = self.reach(p, i, (x, 0.0, cable - 0.35 * x + 2.5), (side * 34.0, -4.0, H + 18.0))
        for i, k in ((2, 1.7), (3, 3.3), (4, 4.6)):
            p["limbs"][i] = {"fk": (8.0 * math.sin(w + k), -40.0 + 10.0 * math.sin(w + k),
                                    46.0 + 18.0 * math.sin(w + k + 0.8), 10.0 * math.sin(w + 2 * k))}
        return p

    def dragged(self, t):
        """Lifted off the ground: torso sways, all five limbs dangle and kick out of sync."""
        w = tau(t)
        p = self.front_pose(HEIGHT)
        p["root"]["lift"] = 22.0
        p["torso"] = {"roll": 7.0 * math.sin(w), "pitch": 4.0 * math.sin(w + 1.2), "dz": 1.0 * math.sin(2 * w)}
        for i, k in ((1, 0.0), (2, 1.7), (3, 3.3), (4, 4.6), (5, 2.4)):
            p["limbs"][i] = {"fk": (8.0 * math.sin(w + k), -52.0 + 9.0 * math.sin(w + k),
                                    20.0 + 18.0 * math.sin(2 * w + k), 10.0 * math.sin(w + 2 * k))}
        return p

    # -- emotions (face the viewer) ----------------------------------------------
    def happy(self, t):
        """Joyful bounce; the two front limbs rise and clap their hands together 4x per loop."""
        w = tau(t)
        bounce = abs(math.sin(2 * w))
        p = self.front_pose(HEIGHT + 0.5)
        # once-per-loop wiggle, phase-shifted off the bounce/clap mirror axes so no frame repeats
        p["torso"] = {"dz": 3.0 * bounce, "roll": 4.0 * math.sin(w + 0.7), "yaw": 7.0 * math.sin(w + 0.7),
                      "breath": 1.0 + 0.02 * bounce}
        self.tripod(p)
        apart = 2.5 + 17.0 * (0.5 - 0.5 * math.cos(4 * w)); z = p["height"] + 3.0 * bounce
        for i, side in zip(self.fronts(p["root"]["yaw"]), (-1, 1)):
            p["limbs"][i] = self.reach(p, i, (side * apart, -16.0, z + 44.0), (side * 33.0, -12.0, z + 20.0))
        return p

    def excited(self, t):
        """'AMAZE!': balance on the 3 rear legs, front limbs sweep high and flutter."""
        w = tau(t)
        bounce = abs(math.sin(2 * w))
        p = self.front_pose(HEIGHT + 1.5)
        p["torso"] = {"dz": 4.0 * bounce, "pitch": -6.0, "roll": 4.0 * math.sin(w), "yaw": 6.0 * math.sin(w),
                      "breath": 1.0 + 0.03 * bounce}
        self.tripod(p, (-46.0, -9.0, 46.0))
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
        self.stand(p, (-52.0, -30.0, 0.0, 50.0), (2, 3, 4, 5))
        reach = 0.5 - 0.5 * math.cos(w)
        p["limbs"][1] = {"fk": (self.yf(1) * (0.50 + 0.10 * math.sin(w)), 30.0 + 10.0 * reach,
                                40.0 - 28.0 * reach, 16.0 * math.sin(3 * w))}
        return p

    def sad(self, t):
        """Low weary slump, knees barely above the floor, slow heavy sigh."""
        w = tau(t)
        sigh = 0.5 - 0.5 * math.cos(w)
        p = self.front_pose(HEIGHT - 11.0)       # cone tip hovers ~2 mm above the floor at full sigh
        p["torso"] = {"dz": -2.2 * sigh, "pitch": 14.0 + 3.5 * sigh, "roll": 2.5 * math.sin(w),
                      "breath": 1.0 + 0.03 * math.sin(w)}
        s = 1.0 - 0.02 * sigh
        return self.stand(p, (-57.0 * s, -33.0 * s, 4.0, 35.0 * s, 57.0 * s))

    def sleep(self, t):
        """Carapace resting low, all five limbs folded tight underneath/around it.  Slow breaths in
        four held steps that push the carapace up on its folded limbs; the limbs stay on the floor."""
        step = round(1.5 - 1.5 * math.cos(tau(t)))           # 0 = breathed out .. 3 = breathed in
        p = self.front_pose(-self.rig.torso_bottom + 0.6)
        p["torso"] = {"breath": 1.0 + 0.012 * step, "pitch": 2.0}
        for i in range(1, 6):
            p["limbs"][i] = {"fk": (0.0, -44.0 - 1.3 * step, 138.0 - 0.6 * step, 0.0)}
        p["root"]["lift"] = self.settle(p)
        return p

    def greeting(self, t):
        """'Jazz hands': both front limbs up, rapid side-to-side waving + wrist wiggle."""
        w = tau(t)
        p = self.front_pose(HEIGHT + 0.5)
        p["torso"] = {"roll": 5.0 * math.sin(w), "dz": 1.0 * abs(math.sin(2 * w)), "yaw": 4.0 * math.sin(w)}
        self.tripod(p)
        for i, ph in ((1, 0.0), (5, math.pi)):
            wave = math.sin(4 * w + ph)
            p["limbs"][i] = {"fk": (self.yf(i) * 0.35 + 18.0 * wave, 46.0 + 5.0 * math.sin(8 * w + ph),
                                    -6.0 + 16.0 * math.sin(8 * w + ph + 0.8), 25.0 * wave)}
        return p

    def thinking(self, t):
        """Carapace cocked; the two front limbs tinker, tapping their claws together at chest height."""
        w = tau(t)
        p = self.front_pose(HEIGHT)
        p["torso"] = {"roll": 8.0, "pitch": -2.0 + 1.0 * math.sin(w), "yaw": -5.0, "dz": 0.6 * math.sin(w)}
        self.tripod(p)
        for i, side, ph in zip(self.fronts(p["root"]["yaw"]), (-1, 1), (0.0, math.pi)):
            tap = max(0.0, math.sin(2 * w + ph))
            p["limbs"][i] = self.reach(p, i, (side * (2.5 + 6.0 * tap), -44.0, HEIGHT - 4.0 + 7.0 * tap),
                                       (side * 34.0, -22.0, HEIGHT + 8.0))
        return p


# state, frames, ground shadow, copy under the Python asset directory (None = Rust app only)
STATES = [
    ("idle", 8, True, "idle.png"),
    ("run", 10, True, "run.png"),
    ("happy", 12, True, "emotions/happy.png"),
    ("excited", 12, True, "emotions/excited.png"),
    ("curious", 12, True, "emotions/curious.png"),
    ("sad", 12, True, "emotions/sad.png"),
    ("sleep", 12, True, "emotions/sleep.png"),
    ("greeting", 12, True, "emotions/greeting.png"),
    ("thinking", 10, True, "emotions/thinking.png"),
    ("dragged", 8, False, "emotions/dragged.png"),
    ("climb", 8, False, None),
    ("zip", 8, False, None),
]
# Facing (degrees; 0 = screen right, -90 = at the viewer) of the two right-hand rows of the 4-row
# sheets.  The left-hand rows are their mirrors: SW = SE, NW = NE.
ROWS = {"idle": {"NE": -45.0, "SE": -76.0}, "run": {"NE": -8.0, "SE": -30.0}}
ROW_ORDER = (("NE", False), ("SE", False), ("SE", True), ("NE", True))


def state_poses(anim, name, frames):
    """{row key: [pose per frame]} -- one unnamed row for the front-facing strips."""
    fn = getattr(anim, name)
    if name in ROWS:
        return {key: [fn(k / frames, facing) for k in range(frames)] for key, facing in ROWS[name].items()}
    return {"": [fn(k / frames) for k in range(frames)]}


def planted(pose):
    """Limbs standing on the floor in this pose."""
    return [i for i, lp in pose["limbs"].items() if lp.get("h", 1.0) < 0.5]


# ---------------------------------------------------------------------------
# Rendering
# ---------------------------------------------------------------------------


def setup_device(sc, want="auto"):
    """Pick a GPU backend for Cycles when there is one; returns its name (or "CPU")."""
    sc.cycles.device = "CPU"
    addon = bpy.context.preferences.addons.get("cycles")
    if want == "cpu" or addon is None:
        return "CPU"
    prefs = addon.preferences
    for backend in ("OPTIX", "CUDA", "HIP", "METAL", "ONEAPI"):
        try:
            prefs.compute_device_type = backend
        except TypeError:
            continue
        prefs.get_devices()
        if any(d.type == backend for d in prefs.devices):
            for d in prefs.devices:
                d.use = d.type == backend
            sc.cycles.device = "GPU"
            return backend
    return "CPU"


def setup_render(width, height, samples, ao_distance, device="auto"):
    """Geometry-pass render (no bounces, no lights): albedo, normal, AO, ids and depth."""
    sc = bpy.context.scene
    sc.render.engine = "CYCLES"
    sc.cycles.samples = samples
    sc.cycles.seed = 0
    sc.cycles.use_adaptive_sampling = False
    sc.cycles.use_denoising = False
    sc.cycles.pixel_filter_type = "BOX"
    sc.cycles.filter_width = 0.5
    for kind in ("max", "diffuse", "glossy", "transmission", "volume", "transparent_max"):
        setattr(sc.cycles, f"{kind}_bounces", 0)
    sc.render.film_transparent = True
    sc.render.resolution_x, sc.render.resolution_y = width, height
    sc.render.resolution_percentage = 100
    sc.render.threads_mode = "AUTO"
    sc.world = bpy.data.worlds.new("StyleB")
    sc.world.light_settings.distance = ao_distance      # AO reach in scene units
    vl = sc.view_layers[0]
    vl.use_pass_z = True
    vl.use_pass_normal = True
    vl.use_pass_diffuse_color = True
    vl.use_pass_ambient_occlusion = True
    vl.use_pass_object_index = True
    vl.use_pass_material_index = True
    ims = sc.render.image_settings
    try:
        ims.media_type = "MULTI_LAYER_IMAGE"
    except Exception:
        pass
    ims.file_format = "OPEN_EXR_MULTILAYER"
    ims.color_depth = "32"
    ims.exr_codec = "ZIP"
    return setup_device(sc, device)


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
        "matid": get(("Material Index", "IndexMA"), "X")[..., 0],
        "depth": get(("Depth", "Z"), "Z")[..., 0],
    }


def render_passes(path):
    """Render the current scene to ``path`` and return its passes."""
    bpy.context.scene.render.filepath = path
    bpy.ops.render.render(write_still=True)
    passes = read_exr(path)
    os.remove(path)
    return passes


def mirrored(passes):
    """The same scene seen in a mirror, *before* shading: the light does not flip with it."""
    out = {k: v[:, ::-1].copy() for k, v in passes.items()}
    out["normal"][..., 0] *= -1.0
    return out


# ---------------------------------------------------------------------------
# Style B: geometry passes -> crisp 1x pixel art.  Shared by Rocky, the ship and the trophies.
# ---------------------------------------------------------------------------
LIGHT = _unit((-0.60, -0.43, 0.68))     # key light: upper left, swung toward the viewer
BANDS = np.array([0.40, 0.60, 0.82, 1.00, 1.18])
BAND_EDGES = np.array([0.40, 0.64, 0.90, 1.10])
CREASE_MM = 5.5                         # depth step (rig mm) that draws an inner line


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


def _blur(x, weight, sigma):
    """Gaussian blur that ignores everything outside ``weight``."""
    from scipy.ndimage import gaussian_filter
    def g(a): return gaussian_filter(a, sigma, mode="constant")
    d = np.maximum(g(weight), 1e-5)
    if x.ndim == 2:
        return g(x * weight) / d
    return np.stack([g(x[..., k] * weight) / d for k in range(x.shape[-1])], -1)


def part_blur(x, ids, sigma):
    """Blur each part on its own, so nothing bleeds across a part boundary (an ink line)."""
    from scipy.ndimage import find_objects
    pad = int(math.ceil(3.4 * sigma))
    out = np.array(x, np.float64)
    for i, sl in enumerate(find_objects(ids), 1):
        if sl is None:
            continue
        sl = tuple(slice(max(0, a.start - pad), a.stop + pad) for a in sl)
        m = ids[sl] == i
        out[sl][m] = _blur(np.asarray(x[sl], np.float64), m.astype(np.float64), sigma)[m]
    return out


def despeckle(labels, min_area, inside):
    """Melt label islands smaller than ``min_area`` into their surroundings."""
    from scipy.ndimage import distance_transform_edt, label
    bad = np.zeros_like(inside)
    for v in np.unique(labels[inside]):
        lab, _ = label((labels == v) & inside)
        small = np.bincount(lab.ravel()) < min_area
        small[0] = False
        bad |= small[lab]
    if not bad.any():
        return labels
    near = distance_transform_edt(~(inside & ~bad), return_distances=False, return_indices=True)
    out = labels.copy()
    out[bad] = labels[tuple(near)][bad]
    return out


# Flat paint for Rocky's three mineral zones and his hairline cracks (sRGB, albedo gain)
TERRACOTTA, OCHRE, VERDIGRIS, CRACK = "c4744f", "cda059", "5cc0a2", "4a2c24"


def hex_lin(h):
    return srgb_to_lin(np.array([int(h[i:i + 2], 16) for i in (0, 2, 4)]) / 255.0)


def mineral_albedo(fields, inside, ss):
    """Rocky's baked paint fields (see paint_minerals) -> flat albedo: three clean zones + cracks."""
    from scipy.ndimage import label
    ratio, broad, crack = np.moveaxis(fields / FIELD_SCALE, -1, 0)
    zone = np.where(inside, np.where(broad > 0.55, 2, 1), 0)
    zone = despeckle(np.where(inside & (ratio > 0.98), 3, zone), 2.5 * ss * ss, inside)
    lab, _ = label(inside & (crack < 0.50))
    big = np.bincount(lab.ravel()) > 1.4 * ss * ss
    big[0] = False
    out = np.zeros_like(fields)
    for z, colour in ((1, TERRACOTTA), (2, OCHRE), (3, VERDIGRIS)):
        out[zone == z] = hex_lin(colour) * 1.10
    out[big[lab]] = hex_lin(CRACK)
    return out


def style_b(passes, ss, minerals=False, gain=None):
    """Supersampled geometry passes -> (float RGBA at 1x, part id map).

    ``minerals``: the albedo pass holds Rocky's paint fields, not colours.  ``gain``: albedo gain per
    material index (ship and trophies).  Everything else is one code path for all art.
    """
    inside = passes["alpha"] > 0.5
    q = dict(passes)
    if minerals:
        ids = np.where(inside, np.round(passes["index"]), 0).astype(int)
        q["normal"] = part_blur(passes["normal"], ids, 0.6 * ss)
        q["albedo"] = mineral_albedo(passes["albedo"], inside, ss)
    if gain is not None:
        z = np.round(passes["matid"]).astype(int)
        q["albedo"] = passes["albedo"] * np.asarray(gain)[np.clip(z, 0, len(gain) - 1)][..., None]
    with np.errstate(invalid="ignore"):
        col, idmap, depmap, opaque = pixelize(q, ss)
        return outline(col, idmap, depmap, opaque, crease_mm=CREASE_MM), idmap


def contact_shadow(rgba, spans):
    """Eye-level ground shadow: a soft dark line hugging the floor, only on the last row above it.
    ``spans``: (centre x px, half width px, alpha)."""
    row = rgba[FLOOR_ROW - 1]
    x = np.arange(TILE) + 0.5
    a = np.zeros(TILE)
    for cx, half, alpha in spans:
        a = np.maximum(a, (np.abs(x - cx) <= half) * alpha)
    free = (row[:, 3] < 0.5) & (a > 0)
    row[free, :3] = np.array(OUTLINE) / 255.0
    row[free, 3] = a[free]
    return rgba


# ---------------------------------------------------------------------------
# PNG I/O
# ---------------------------------------------------------------------------


def png_bytes(img):
    """Lossless PNG of an (h, w, 4) uint8 image: indexed + tRNS when 256 colours are enough."""
    h, w = img.shape[:2]
    cols, inv = np.unique(img.reshape(-1, 4), axis=0, return_inverse=True)
    if len(cols) <= 256:
        order = np.argsort(cols[:, 3], kind="stable")           # translucent entries first: short tRNS
        rank = np.empty(len(cols), np.int64); rank[order] = np.arange(len(cols))
        pal = cols[order]; n = int((pal[:, 3] < 255).sum())
        lines, ctype = rank[inv.ravel()].astype(np.uint8).reshape(h, w), 3
        extra = [(b"PLTE", pal[:, :3].tobytes())] + ([(b"tRNS", pal[:n, 3].tobytes())] if n else [])
    else:
        lines, ctype, extra = img.reshape(h, w * 4), 6, []
    raw = np.concatenate([np.zeros((h, 1), np.uint8), lines], 1).tobytes()      # filter 0 suits flat art
    data = min((c.compress(raw) + c.flush() for c in (zlib.compressobj(9, zlib.DEFLATED, 15, 9, s)
                for s in (zlib.Z_DEFAULT_STRATEGY, zlib.Z_FILTERED))), key=len)

    def chunk(tag, body):
        return struct.pack(">I", len(body)) + tag + body + struct.pack(">I", zlib.crc32(tag + body) & 0xFFFFFFFF)

    out = b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, ctype, 0, 0, 0))
    return out + b"".join(chunk(*e) for e in extra) + chunk(b"IDAT", data) + chunk(b"IEND", b"")


def write_png(path, rgba):
    """Write float (0..1) or uint8 RGBA; returns the file size."""
    if rgba.dtype != np.uint8:
        rgba = np.clip(np.round(rgba * 255.0), 0, 255).astype(np.uint8)
    rgba = np.where(rgba[..., 3:] == 0, np.uint8(0), rgba)
    data = png_bytes(rgba)
    os.makedirs(os.path.dirname(os.path.abspath(path)), exist_ok=True)
    with open(path, "wb") as fh:
        fh.write(data)
    return len(data)


def read_png_rgba(path):
    """Any PNG (indexed ones are expanded) as (h, w, 4) uint8."""
    import OpenImageIO as oiio
    want = oiio.ImageSpec()
    want.attribute("oiio:UnassociatedAlpha", 1)      # straight alpha, exactly as stored
    inp = oiio.ImageInput.open(path, want)
    if inp is None:
        raise RuntimeError(f"cannot open {path}: {oiio.geterror()}")
    spec = inp.spec()
    data = np.asarray(inp.read_image(0, 0, 0, spec.nchannels, "uint8")).reshape(spec.height, spec.width, spec.nchannels)
    inp.close()
    if data.shape[2] == 3:
        data = np.concatenate([data, np.full(data.shape[:2] + (1,), 255, np.uint8)], -1)
    return data


# ---------------------------------------------------------------------------
# Verification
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


def palette_set():
    """Every colour Style B art may contain, as 0xRRGGBB integers."""
    cols = np.round(PALETTE * 255).astype(int).tolist() + [list(OUTLINE), list(INNER_LINE)]
    return {(r << 16) | (g << 8) | b for r, g, b in cols}


def off_palette(img):
    """Number of visible pixels of a uint8 RGBA image whose colour is not in the shared palette."""
    c = img[img[..., 3] > 0][:, :3].astype(int)
    return int((~np.isin((c[:, 0] << 16) | (c[:, 1] << 8) | c[:, 2], list(palette_set()))).sum())


def verify_sheet(name, img):
    """Problems (strings) with one decoded sheet; empty when it meets the asset contract."""
    frames, shadow = next((f, s) for n, f, s, _ in STATES if n == name)
    rows = len(ROW_ORDER) if name in ROWS else 1
    if img.shape != (rows * TILE, frames * TILE, 4):
        return [f"size {img.shape[1]}x{img.shape[0]}, expected {frames * TILE}x{rows * TILE}"]
    bad = []
    if off_palette(img):
        bad.append(f"{off_palette(img)} px outside the shared palette")
    for r in range(rows):
        for k in range(frames):
            a = img[r * TILE:(r + 1) * TILE, k * TILE:(k + 1) * TILE, 3]
            where = f"row {r} frame {k}"
            ys = np.nonzero(a.any(axis=1))[0]
            if not len(ys):
                bad.append(f"{where} is blank"); continue
            if a[0].any() or a[-1].any() or a[:, 0].any() or a[:, -1].any():
                bad.append(f"{where} touches the tile border")
            solid = np.nonzero((a == 255).any(axis=1))[0].max()
            if shadow and (solid != FLOOR_ROW - 1 or ys.max() != FLOOR_ROW - 1):
                bad.append(f"{where} ends on row {solid} (any alpha: {ys.max()}), expected {FLOOR_ROW - 1}")
            if not shadow and ((a > 0) & (a < 255)).any():
                bad.append(f"{where} has translucent pixels but the state casts no shadow")
    if rows == 4:
        for l, r in ((2, 1), (3, 0)):
            for k in range(frames):
                lt = img[l * TILE:(l + 1) * TILE, k * TILE:(k + 1) * TILE, 3]
                rt = img[r * TILE:(r + 1) * TILE, k * TILE:(k + 1) * TILE, 3]
                if not np.array_equal(lt[:, ::-1], rt):
                    bad.append(f"frame {k}: row {l} is not the mirror of row {r}")
    return bad


def verify_all(out_dir, mirror_dir, names=None):
    failed = 0
    for name, _, _, rel in STATES:
        if names and name not in names:
            continue
        path = os.path.join(out_dir, f"{name}.png")
        bad = verify_sheet(name, read_png_rgba(path)) if os.path.exists(path) else ["missing"]
        if not bad and mirror_dir and rel:
            copy = os.path.join(mirror_dir, rel)
            if not os.path.exists(copy) or open(copy, "rb").read() != open(path, "rb").read():
                bad.append(f"{copy} is not a copy of it")
        failed += bool(bad)
        size = os.path.getsize(path) if os.path.exists(path) else 0
        print(f"  check {name:9s} {size:6d} B  " + ("ok" if not bad else "FAILED: " + "; ".join(bad[:6])))
    return failed


def contact_sheet(sheets, path):
    """Every frame of every state, 2x nearest-neighbour, standing on drawn floor lines."""
    cols = max(sheet.shape[1] for _, sheet in sheets) // TILE
    rows = []
    for name, sheet in sheets:
        for r in range(sheet.shape[0] // TILE):
            row = np.zeros((TILE, cols * TILE, 4))
            row[:, :sheet.shape[1]] = sheet[r * TILE:(r + 1) * TILE]
            back = np.zeros((TILE, cols * TILE, 3)) + np.array([0.80, 0.82, 0.82])
            back[:, (np.arange(cols * TILE) // TILE) % 2 == 1] *= 0.965
            back[FLOOR_ROW:] = np.array([0.16, 0.17, 0.21])           # the taskbar Rocky stands on
            if name in ("climb", "zip", "dragged"):
                back[FLOOR_ROW:] = back[0]
            rows.append(row[..., :3] * row[..., 3:] + back * (1 - row[..., 3:]))
    img = np.concatenate(rows, 0).repeat(2, 0).repeat(2, 1)
    write_png(path, np.concatenate([img, np.ones(img.shape[:2] + (1,))], -1))
    print(f"contact sheet written: {path} ({img.shape[1]}x{img.shape[0]})")


# ---------------------------------------------------------------------------
# main
# ---------------------------------------------------------------------------


def build_rig(stl_dir, ratio, limb1_hand="open"):
    """Assembled, painted rig + its animation library, posed neutrally."""
    rig = Rig(stl_dir, ratio, limb1_hand)
    anim = Anim(rig)
    neutral = anim.idle(0.0); neutral["torso"] = {}
    local, world = rig.evaluate(neutral)
    rig.apply(local)
    rig.paint(world)
    return rig, anim, world


def floor_contacts(rig, cam, pose, world):
    """Lowest screen row (px, fractional) of every planted foot."""
    rows = []
    for i in planted(pose):
        W = world[f"B{i}"]
        rows.append(float(cam.to_px(rig.sub[f"B{i}"] @ W[:3, :3].T + W[:3, 3])[1].max()))
    return rows


def render_tile(rig, cam, pose, shadow, ss, exr, also_mirrored=False):
    """One pose -> [tile] or [tile, mirrored tile]."""
    local, world = rig.evaluate(pose)
    rig.apply(local)
    passes = render_passes(exr)
    spans = []
    if shadow:
        body = float(cam.to_px(world["torso_ctrl"][:3, 3][None])[0][0])
        spans.append((body, 22.0, 0.30))
        for i in planted(pose):
            W = world[f"B{i}"]; v = rig.sub[f"B{i}"] @ W[:3, :3].T + W[:3, 3]
            x, y = cam.to_px(v)
            spans.append((float(x[np.argsort(-y)[:12]].mean()), 4.5, 0.48))
    out = []
    for flip in ((False, True) if also_mirrored else (False,)):
        tile, _ = style_b(mirrored(passes) if flip else passes, ss, minerals=True)
        out.append(contact_shadow(tile, [(TILE - x if flip else x, w, a) for x, w, a in spans]))
    return out


def main():
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    args = parse_args(argv)
    only = [s for s in args.only.split(",") if s]
    unknown = set(only) - {s[0] for s in STATES}
    if unknown:
        raise SystemExit(f"unknown state(s): {', '.join(sorted(unknown))}")
    if args.check:
        raise SystemExit(1 if verify_all(args.out_dir, args.mirror_dir, only) else 0)
    t0 = time.time()
    bpy.ops.wm.read_factory_settings(use_empty=True)
    rig, anim, world_n = build_rig(args.stl_dir, args.decimate, args.limb1_hand)
    if args.rig_check:
        rig_check_render(rig, world_n, args.rig_check, args.statue)
    if args.rig_only:
        print(f"done (rig only) in {time.time() - t0:.1f}s")
        return

    cam = Camera()
    ss, res = args.supersample, TILE * args.supersample
    print(f"camera: {CAM_ELEV:g} deg elevation, {MM_PER_PX} mm/px, floor row {FLOOR_ROW}; "
          f"cycles on {setup_render(res, res, args.samples, 7.0, args.device)}")
    for ob in rig.parts.values():
        ob.data.materials[0].pass_index = 1
    tmp_dir = args.tmp_dir or os.path.join(bpy.app.tempdir or "/tmp", "rocky_passes")
    os.makedirs(tmp_dir, exist_ok=True)
    for name, frames, shadow, rel in STATES:
        if only and name not in only:
            continue
        ts = time.time()
        poses = state_poses(anim, name, frames)
        # -- plan: framing, floor contact and grip accuracy ----------------------------------
        x, y, spread, miss = [], [], [], (0.0, 0)
        for pose in (p for row in poses.values() for p in row):
            _, wd = rig.evaluate(pose)
            px, py = cam.to_px(rig.world_points(wd))
            x += [px.min(), px.max()]; y += [py.min(), py.max()]
            feet = floor_contacts(rig, cam, pose, wd)
            if len(feet) > 1:
                spread.append(max(feet) - min(feet))
            miss = max([miss] + [(lp.get("miss", 0.0), i) for i, lp in pose["limbs"].items()])
        print(f"  {name:9s} x {min(x):5.1f}..{max(x):5.1f}  y {min(y):5.1f}..{max(y):5.1f}"
              + (f"  planted feet spread {np.mean(spread):.2f} px mean, {max(spread):.2f} max" if spread else "")
              + (f"  grip miss {miss[0]:.1f} mm (limb {miss[1]})" if miss[1] and miss[0] > 0.05 else ""))
        if args.plan_only:
            continue
        # -- render ------------------------------------------------------------------------------
        exr = os.path.join(tmp_dir, f"{name}.exr")
        tiles = {}
        for key, row in poses.items():
            for k, pose in enumerate(row):
                done = render_tile(rig, cam, pose, shadow, ss, exr, also_mirrored=bool(key))
                for flip, tile in zip((False, True), done):
                    tiles[key, flip, k] = tile
        order = ROW_ORDER if name in ROWS else (("", False),)
        sheet = np.concatenate([np.concatenate([tiles[key, flip, k] for k in range(frames)], 1) for key, flip in order], 0)
        out = os.path.join(args.out_dir, f"{name}.png")
        size = write_png(out, sheet)
        if args.mirror_dir and rel:
            copy = os.path.join(args.mirror_dir, rel)
            os.makedirs(os.path.dirname(copy), exist_ok=True)
            with open(out, "rb") as src, open(copy, "wb") as dst:
                dst.write(src.read())
        print(f"  wrote {out}  {sheet.shape[1]}x{sheet.shape[0]}  {size} B  ({time.time() - ts:.1f}s)")
    if args.plan_only:
        return
    if args.preview and not only:
        contact_sheet([(n, read_png_rgba(os.path.join(args.out_dir, f"{n}.png")) / 255.0) for n, *_ in STATES], args.preview)
    failed = verify_all(args.out_dir, args.mirror_dir, only)
    print(f"all done in {time.time() - t0:.1f}s")
    if failed:
        raise SystemExit(1)


if __name__ == "__main__":
    main()
