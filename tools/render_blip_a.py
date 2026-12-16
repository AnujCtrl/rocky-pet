#!/usr/bin/env python3
"""Model the 2026-movie *Blip-A* (Rocky's Eridian ship) and six trophies in Blender and render
them as "Style B: Unified Bold 2D Pixel Art" for the desktop pet.

Usage (either form works; the first re-launches itself inside Blender):

    python3 tools/render_blip_a.py [--only hull|trophies|all] [--out-dir DIR] [--preview PATH]
    python3 tools/render_blip_a.py --check          # only verify the files already on disk
    blender -b --factory-startup --python-exit-code 1 --python tools/render_blip_a.py -- ...

Outputs (default ``--out-dir`` = ``assets/ship``), all on the same 1x pixel grid as Rocky's
96x96 tiles; the app shows every one of them at 2x, nearest neighbour:

    blip_a_hull.png          410x260 hull (820x520 on screen), alpha 0 or 255 only
    blip_a_layout.json       exact 1x coordinates (``"pixel_scale_1x": true``): docking deck,
                             six hexagonal trophy pods, obsidian hub, window controls
    trophies/<id>.png        six 32x32 trophies (64x64 on screen), drawn to fit the pod alcoves
    /tmp/blip_a_assets_preview.png   everything in place over fake desktops, 2x

One look for everything
-----------------------
The hull and the trophies go through the very functions that draw Rocky, imported from
``render_rocky_sprites.py``: a geometry-pass Cycles render at 8x, ``pixelize()`` (the same key
light, light bands and palette) and ``outline()`` (1 px ``#201614`` silhouette, 1 px inner lines
where parts overlap or the depth jumps).  Only the surface colours differ: each part gets one flat
colour zone (``ZONES``).

Ship design (after the wide shot of the Blip-A in the film)
-----------------------------------------------------------
* No box anywhere: an "H" of open structure.  Six fluted bronze fin-towers at jagged staggered
  heights with see-through slits between them; golden filament wings sweep out to the left (bold
  tapering spars on a truss) and to the right (stepped lattice with amber shards).  Between the
  upper and the lower wing of each flank the desktop shows through a wide channel.
* At the waist a compact pointed-hexagon hub with a flat obsidian face: the UI field.  Near the top
  a thin docking deck crosses the fins: the roof Rocky walks on.
* Six flat-top hexagonal Xenonite pods, three above the hub and three below, each with a dark
  alcove for one trophy.
* Orthographic camera at Rocky's ``CAM_ELEV`` (6 degrees).  The hull is designed on an 820x520 grid
  (``GRID`` = 2 design pixels per 1x pixel).  Every front face is placed with :func:`P`, the inverse
  of the camera projection, so design pixels map 1:1 onto the screen; the layout JSON re-projects
  the 3D vertices with ``world_to_camera_view``, and the roof row is read off the finished pixels.
* Detail below two 1x pixels is left out on purpose: it would only turn into noise.
* Hard gates (non-zero exit when one fails), run on the files as written: see ``hull_checks``.

Needs Blender's Python with NumPy, SciPy and OpenImageIO, like ``render_rocky_sprites.py``.
"""
import argparse
import json
import math
import os
import random
import shutil
import subprocess
import sys
import tempfile
import warnings

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
DEFAULT_OUT_DIR = os.path.join(REPO, "assets", "ship")
DEFAULT_PREVIEW = "/tmp/blip_a_assets_preview.png"
ROCKY_SHEET = os.path.join(REPO, "assets", "sprites", "idle.png")   # preview prop only

GRID = 2                            # design pixels per 1x pixel = the app's display scale
HULL_W, HULL_H = 410, 260           # 1x hull
DESIGN_W, DESIGN_H = HULL_W * GRID, HULL_H * GRID
HULL_MAX_KB = 64.0
TROPHY_PX = 32                      # 1x trophy tile
# Same order as rocky_core::io::TrophyId::ALL.
TROPHIES = [
    "astrophage_vial",
    "xenonite_prism",
    "tape_measure",
    "hail_mary_model",
    "friendship_badge",
    "eridian_star_chart",
]


def parse_args(argv):
    p = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    p.add_argument("--out-dir", default=DEFAULT_OUT_DIR, help="asset directory (default assets/ship)")
    p.add_argument("--preview", default=DEFAULT_PREVIEW, help="contact sheet PNG ('' to skip)")
    p.add_argument("--only", choices=("all", "hull", "trophies"), default="all", help="what to render")
    p.add_argument("--check", action="store_true", help="render nothing, verify the files in --out-dir")
    p.add_argument("--supersample", type=int, default=8, help="render pixels per 1x pixel")
    p.add_argument("--samples", type=int, default=12, help="Cycles samples (only AO is noisy)")
    p.add_argument("--device", choices=("auto", "cpu"), default="auto", help="auto = OptiX/CUDA/HIP if present")
    p.add_argument("--no-gates", action="store_true", help="report the gate results but exit 0 anyway")
    p.add_argument("--blender", default="blender", help="blender executable when launched from plain python")
    return p.parse_args(argv)


def _relaunch_in_blender():
    args = parse_args(sys.argv[1:])
    cmd = [args.blender, "-b", "--factory-startup", "--python-exit-code", "1", "--python",
           os.path.abspath(__file__), "--"] + sys.argv[1:]
    print("launching:", " ".join(cmd))
    sys.exit(subprocess.call(cmd))


try:  # pragma: no cover - only importable inside Blender
    import bpy  # noqa: F401
    import bmesh
    import numpy as np
    from bpy_extras.object_utils import world_to_camera_view
    from mathutils import Euler, Matrix, Vector

    IN_BLENDER = True
except ImportError:  # plain python: relaunch below
    IN_BLENDER = False

if IN_BLENDER:
    sys.path.insert(0, HERE)
    _keep, sys.dont_write_bytecode = sys.dont_write_bytecode, True      # no __pycache__ in tools/
    import render_rocky_sprites as rocky
    sys.dont_write_bytecode = _keep
    PITCH = math.radians(rocky.CAM_ELEV)
    SIN_P, COS_P = math.sin(PITCH), math.cos(PITCH)


# =====================================================================================
# Hull design space: 820x520 design pixels -> world (orthographic camera pitched down by PITCH)
# =====================================================================================
PIX = 0.01                      # world units per design pixel
PLATE = 0.09                    # depth of every front plate.  At 6 degrees a deeper plate would show its
                                # top face, and outline() inks such grazing faces as a thick dark band


def X(u):
    return (u - DESIGN_W / 2.0) * PIX


def Z(v, y=0.0):
    """World z of the point at depth ``y`` that projects to design row ``v``."""
    return ((DESIGN_H / 2.0 - v) * PIX - y * SIN_P) / COS_P


def P(u, v, y):
    return Vector((X(u), y, Z(v, y)))


# --- central fluted fin-towers ---------------------------------------------------------
# name, u0, u1, v_top, v_bottom, front y, depth, crown, foot
# Narrow open slits between them; tops and feet deliberately staggered (jagged skyline).
FINS = [
    ("F1", 280, 312, 44, 452, 0.10, 0.34, "blade_l", "slant_r"),
    ("F2", 330, 368, 22, 498, 0.00, 0.40, "dome", "point"),
    ("F3", 384, 420, 36, 466, 0.06, 0.38, "notch", "step"),
    ("F4", 440, 478, 12, 512, -0.02, 0.42, "spire", "point"),
    ("F5", 494, 530, 28, 480, 0.04, 0.40, "step", "slant_l"),
    ("F6", 548, 580, 50, 444, 0.12, 0.34, "blade_r", "point"),
]
FIN_COLLARS = (40, 176, 326, 430, 470)      # collar bands where a fin spans them
# thin needle antennae carrying the skyline / keel further: fin, end v
FIN_NEEDLES = [("F3", 4), ("F5", 4), ("F1", 478), ("F6", 472), ("F3", 494), ("F2", 6)]

# --- docking deck (Rocky's roof) -----------------------------------------------------------
DECK_SLAB = [(258, 62), (602, 62), (612, 70), (248, 70)]       # lit walking slab
DECK_BODY = [(252, 69), (608, 69), (632, 73), (604, 84), (256, 84), (226, 73)]
DECK_INLAY = [(270, 75.5), (590, 75.5), (590, 79.5), (270, 79.5)]
DECK_Y = -0.42                  # slab front

# --- the central docking hub (UI field) ----------------------------------------------------
# A pointed-hexagon docking pod: bronze rim and Xenonite inlay around an obsidian lozenge of the
# same shape (no rectangular bezel).  The text field (hub_rect) is the rectangle inscribed in the
# visible obsidian, inset by HUB_RECT_INSET (horizontal, vertical) design pixels.
HUB_OUTER = [(272, 181), (588, 181), (626, 250.5), (588, 320), (272, 320), (234, 250.5)]
HUB_RIM = 9.0                   # bronze rim width
HUB_OPENING = 17.0              # the obsidian opening is the outline inset by this
HUB_RECT_INSET = (14, 3)
HUB_INLAY_Y = (-0.46, -0.425)   # outer, inner edge of the inlay
HUB_FACE_Y = -0.36

# --- hexagonal Xenonite trophy pods (flat-top hexagons) ------------------------------------
POD_R_IN = 34.0                 # dark alcove (circumradius)
POD_R_XENO = 43.0               # Xenonite rim
POD_R_OUT = 50.0                # bronze collar
POD_FRONT_Y = -0.30             # collar front face
POD_GLASS_Y = -0.245            # recessed alcove face
ALCOVE_AIR = 0.5                # 1x pixels of dark alcove left around a trophy
# TrophyId::ALL order: upper-left, upper-centre, upper-right, lower-left, lower-centre, lower-right
PODS = [(320, 132), (430, 124), (540, 138),
        (322, 370), (430, 382), (538, 364)]

# --- window controls on a strut under the deck's right tip ---------------------------------
CTRL_BRACKET = [(584, 78), (642, 78), (658, 90), (652, 112), (636, 120), (594, 120), (580, 106)]
CTRL = {"minimize": (602, 98), "close": (634, 98)}
CTRL_R = (10.0, 12.5, 15.5)     # alcove, Xenonite, collar circumradius
CTRL_Y = (-0.44, -0.36)         # collar front, alcove face

# --- filament wings ------------------------------------------------------------------------
# Left: t = 0 at the root (behind F1), 1 at the farthest tip.  Band edges (top, bottom) are given at
# t = 0 and t = 1; the truss reaches t = base; prongs are (relative height in the band, length in t).
LEFT_WINGS = [
    dict(name="LU", root=300, tip=6, top=(70, 90), bot=(196, 178), base=0.5, seed=11,
         prongs=[(0.10, 0.74), (0.36, 1.0), (0.62, 0.83), (0.86, 0.92)]),
    dict(name="LL", root=300, tip=12, top=(322, 340), bot=(452, 432), base=0.46, seed=12,
         prongs=[(0.16, 0.94), (0.50, 0.70), (0.82, 1.0)]),
]
# Right: jagged stepped struts.  The top and bottom edges step in at different places:
# (outer u of the step, edge v).  Needles run on past the last steps to ``tip``.
RIGHT_WINGS = [
    dict(name="RU", root=560, top=[(612, 72), (664, 86), (720, 100), (774, 114)],
         bot=[(640, 196), (696, 184), (748, 170), (794, 158)], tip=812),
    dict(name="RL", root=560, top=[(628, 322), (686, 334), (738, 348), (788, 360)],
         bot=[(610, 452), (662, 440), (720, 428), (770, 414)], tip=806),
]

# --- gate regions (1x pixels) --------------------------------------------------------------
CORNER = 60
CHANNELS = {"left_channel": (0, 113, 100, 159), "right_channel": (325, 410, 100, 159)}   # u0, u1, v0, v1


def inset_polygon(poly, d):
    """Convex polygon with every edge moved ``d`` pixels inwards."""
    n = len(poly)
    area = sum(poly[i][0] * poly[(i + 1) % n][1] - poly[(i + 1) % n][0] * poly[i][1] for i in range(n))
    sgn = 1.0 if area > 0 else -1.0
    lines = []
    for i in range(n):
        (x0, y0), (x1, y1) = poly[i], poly[(i + 1) % n]
        ex, ey = x1 - x0, y1 - y0
        ln = math.hypot(ex, ey)
        nx, ny = -ey / ln * sgn, ex / ln * sgn
        lines.append(((x0 + nx * d, y0 + ny * d), (ex, ey)))
    out = []
    for i in range(n):
        (p, r), (q, t) = lines[i - 1], lines[i]
        den = r[0] * t[1] - r[1] * t[0]
        k = ((q[0] - p[0]) * t[1] - (q[1] - p[1]) * t[0]) / den
        out.append((p[0] + k * r[0], p[1] + k * r[1]))
    return out


def polygon_span(poly, v):
    """(min u, max u) where the horizontal line at row ``v`` crosses the convex polygon."""
    us = []
    for (x0, y0), (x1, y1) in zip(poly, poly[1:] + poly[:1]):
        if (y0 - v) * (y1 - v) <= 0 and y0 != y1:
            us.append(x0 + (v - y0) * (x1 - x0) / (y1 - y0))
    return min(us), max(us)


def hexagon(cx, cy, r, rot=0.0):
    """Flat-top hexagon (vertices pointing left/right) in image space."""
    return [(cx + r * math.cos(math.radians(rot + 60.0 * k)), cy + r * math.sin(math.radians(rot + 60.0 * k)))
            for k in range(6)]


# =====================================================================================
# Mesh building
# =====================================================================================
class MB:
    """Accumulates polygons (with a per-face material index and smooth flag)."""

    def __init__(self):
        self.v, self.f, self.mat, self.smooth = [], [], [], []

    def add(self, verts, faces, mat=0, smooth=False, xform=None):
        base = len(self.v)
        for p in verts:
            p = Vector(p)
            self.v.append(tuple(xform @ p) if xform is not None else tuple(p))
        for i, f in enumerate(faces):
            self.f.append(tuple(base + k for k in f))
            self.mat.append(mat)
            self.smooth.append(smooth[i] if isinstance(smooth, (list, tuple)) else smooth)

    # --- hull primitives (image-space outlines) ---
    def prism_uv(self, poly, y0, y1, **kw):
        n = len(poly)
        front = [P(u, v, y0) for u, v in poly]
        back = [p + Vector((0, y1 - y0, 0)) for p in front]
        faces = [list(range(n)), list(range(2 * n - 1, n - 1, -1))]
        faces += [(i, (i + 1) % n, n + (i + 1) % n, n + i) for i in range(n)]
        self.add(front + back, faces, **kw)

    def gem_uv(self, poly, y0, y1, ridge, **kw):
        """Outline at depth y0 whose front rises to a ridge point ``ridge`` units nearer the camera."""
        n = len(poly)
        front = [P(u, v, y0) for u, v in poly]
        cu = sum(u for u, _ in poly) / n
        cv = sum(v for _, v in poly) / n
        apex = P(cu, cv, y0 - ridge)
        back = [p + Vector((0, y1 - y0, 0)) for p in front]
        verts = front + back + [apex]
        faces = [(i, (i + 1) % n, 2 * n) for i in range(n)]
        faces.append(list(range(2 * n - 1, n - 1, -1)))
        faces += [(i, n + i, n + (i + 1) % n, (i + 1) % n) for i in range(n)]
        self.add(verts, faces, **kw)

    def ring_uv(self, outer, inner, y0, y1, **kw):
        n = len(outer)
        dy = Vector((0, y1 - y0, 0))
        of = [P(u, v, y0) for u, v in outer]
        inf = [P(u, v, y0) for u, v in inner]
        verts = of + inf + [p + dy for p in of] + [p + dy for p in inf]
        faces = []
        for i in range(n):
            j = (i + 1) % n
            faces += [(i, j, n + j, n + i), (2 * n + i, 3 * n + i, 3 * n + j, 2 * n + j),
                      (i, 2 * n + i, 2 * n + j, j), (n + i, n + j, 3 * n + j, 3 * n + i)]
        self.add(verts, faces, **kw)

    def column(self, section, zb, zt, **kw):
        n = len(section)
        verts = [(x, y, zb) for x, y in section] + [(x, y, zt) for x, y in section]
        faces = [list(range(n - 1, -1, -1)), list(range(n, 2 * n))]
        faces += [(i, (i + 1) % n, n + (i + 1) % n, n + i) for i in range(n)]
        self.add(verts, faces, **kw)

    def beam(self, p0, p1, tw, td, **kw):
        p0, p1 = Vector(p0), Vector(p1)
        d = (p1 - p0).normalized()
        ref = Vector((0, 1, 0)) if abs(d.y) < 0.9 else Vector((1, 0, 0))
        e1 = d.cross(ref).normalized() * (tw / 2.0)
        e2 = e1.cross(d).normalized() * (td / 2.0)
        cs = [(-1, -1), (1, -1), (1, 1), (-1, 1)]
        verts = [p0 + e1 * a + e2 * b for a, b in cs] + [p1 + e1 * a + e2 * b for a, b in cs]
        faces = [(0, 1, 2, 3), (7, 6, 5, 4), (0, 4, 5, 1), (1, 5, 6, 2), (2, 6, 7, 3), (3, 7, 4, 0)]
        self.add(verts, faces, **kw)

    def taper(self, p0, p1, w0, w1, **kw):
        """A beam whose width (and depth) shrink from ``w0`` at p0 to ``w1`` at p1: a needle."""
        p0, p1 = Vector(p0), Vector(p1)
        d = (p1 - p0).normalized()
        ref = Vector((0, 1, 0)) if abs(d.y) < 0.9 else Vector((1, 0, 0))
        e1 = d.cross(ref).normalized()
        e2 = e1.cross(d).normalized()
        w1 = max(w1, 0.05 * PIX)
        cs = [(-1, -1), (1, -1), (1, 1), (-1, 1)]
        verts = [p0 + e1 * (a * w0 / 2) + e2 * (b * w0 * 0.65) for a, b in cs]
        verts += [p1 + e1 * (a * w1 / 2) + e2 * (b * w1 * 0.65) for a, b in cs]
        faces = [(0, 1, 2, 3), (7, 6, 5, 4), (0, 4, 5, 1), (1, 5, 6, 2), (2, 6, 7, 3), (3, 7, 4, 0)]
        self.add(verts, faces, **kw)

    def slope_ring_uv(self, outer, inner, y_out, y_in, y_back, **kw):
        """Ring whose front facets slope from ``outer`` (at depth y_out) back to ``inner`` (at
        y_in).  Both outlines keep their image position (P), so only the shading slopes."""
        n = len(outer)
        verts = ([P(u, v, y_out) for u, v in outer] + [P(u, v, y_in) for u, v in inner]
                 + [P(u, v, y_back) for u, v in outer] + [P(u, v, y_back) for u, v in inner])
        faces = []
        for i in range(n):
            j = (i + 1) % n
            faces += [(i, j, n + j, n + i), (2 * n + i, 3 * n + i, 3 * n + j, 2 * n + j),
                      (i, 2 * n + i, 2 * n + j, j), (n + i, n + j, 3 * n + j, 3 * n + i)]
        self.add(verts, faces, **kw)

    # --- generic primitives (local coordinates, optional transform) ---
    def cyl(self, r0, r1, z0, z1, seg=24, phase=0.0, smooth=True, cap0=True, cap1=True, **kw):
        verts, faces, sm = [], [], []
        for i in range(seg):
            a = phase + 2 * math.pi * i / seg
            verts.append((r0 * math.cos(a), r0 * math.sin(a), z0))
        point = r1 <= 1e-9
        if point:
            verts.append((0.0, 0.0, z1))
        else:
            for i in range(seg):
                a = phase + 2 * math.pi * i / seg
                verts.append((r1 * math.cos(a), r1 * math.sin(a), z1))
        for i in range(seg):
            j = (i + 1) % seg
            faces.append((i, j, seg) if point else (i, j, seg + j, seg + i))
            sm.append(smooth)
        if cap0:
            faces.append(tuple(range(seg - 1, -1, -1)))
            sm.append(False)
        if cap1 and not point:
            faces.append(tuple(range(seg, 2 * seg)))
            sm.append(False)
        self.add(verts, faces, smooth=sm, **kw)

    def sphere(self, r, center=(0, 0, 0), seg=16, rings=8, **kw):
        cx, cy, cz = center
        verts = [(cx, cy, cz + r)]
        for k in range(1, rings):
            ph = math.pi * k / rings
            for i in range(seg):
                th = 2 * math.pi * i / seg
                verts.append((cx + r * math.sin(ph) * math.cos(th), cy + r * math.sin(ph) * math.sin(th),
                              cz + r * math.cos(ph)))
        verts.append((cx, cy, cz - r))
        last = len(verts) - 1
        faces = [(0, 1 + i, 1 + (i + 1) % seg) for i in range(seg)]
        for k in range(rings - 2):
            a, b = 1 + k * seg, 1 + (k + 1) * seg
            faces += [(a + i, b + i, b + (i + 1) % seg, a + (i + 1) % seg) for i in range(seg)]
        a = 1 + (rings - 2) * seg
        faces += [(a + i, last, a + (i + 1) % seg) for i in range(seg)]
        kw.setdefault("smooth", True)
        self.add(verts, faces, **kw)

    def torus(self, big, small, seg=48, rseg=8, **kw):
        verts, faces = [], []
        for i in range(seg):
            a = 2 * math.pi * i / seg
            for j in range(rseg):
                b = 2 * math.pi * j / rseg
                rr = big + small * math.cos(b)
                verts.append((rr * math.cos(a), rr * math.sin(a), small * math.sin(b)))
        for i in range(seg):
            for j in range(rseg):
                i2, j2 = (i + 1) % seg, (j + 1) % rseg
                faces.append((i * rseg + j, i2 * rseg + j, i2 * rseg + j2, i * rseg + j2))
        kw.setdefault("smooth", True)
        self.add(verts, faces, **kw)

    def poly_plate(self, poly_xz, y0, y1, **kw):
        """Polygon in the local x/z plane extruded along +y from y0 to y1."""
        n = len(poly_xz)
        verts = [(x, y0, z) for x, z in poly_xz] + [(x, y1, z) for x, z in poly_xz]
        faces = [list(range(n)), list(range(2 * n - 1, n - 1, -1))]
        faces += [(i, (i + 1) % n, n + (i + 1) % n, n + i) for i in range(n)]
        self.add(verts, faces, **kw)

    def ring_xz(self, outer, inner, y0, y1, **kw):
        """Flat ring between two outlines in the local x/z plane, extruded from y0 to y1."""
        n = len(outer)
        verts = [(x, y, z) for y in (y0, y1) for ring in (outer, inner) for x, z in ring]
        faces = []
        for i in range(n):
            j = (i + 1) % n
            faces += [(i, j, n + j, n + i), (2 * n + i, 3 * n + i, 3 * n + j, 2 * n + j),
                      (i, 2 * n + i, 2 * n + j, j), (n + i, n + j, 3 * n + j, 3 * n + i)]
        self.add(verts, faces, **kw)

    def build(self, name, mats, bevel=None, bevel_seg=2, bevel_angle=40.0, parent=None):
        me = bpy.data.meshes.new(name)
        me.from_pydata(self.v, [], self.f)
        me.update(calc_edges=True)
        bm = bmesh.new()
        bm.from_mesh(me)
        bmesh.ops.recalc_face_normals(bm, faces=bm.faces[:])
        bm.to_mesh(me)
        bm.free()
        for m in mats:
            me.materials.append(m)
        me.polygons.foreach_set("material_index", self.mat)
        me.polygons.foreach_set("use_smooth", self.smooth)
        if any(self.smooth):
            me.set_sharp_from_angle(angle=math.radians(32.0))
        me.update()
        ob = bpy.data.objects.new(name, me)
        bpy.context.scene.collection.objects.link(ob)
        if parent is not None:
            ob.parent = parent
        if bevel:
            mod = ob.modifiers.new("Bevel", "BEVEL")
            mod.width = bevel
            mod.segments = bevel_seg
            mod.limit_method = "ANGLE"
            mod.angle_limit = math.radians(bevel_angle)
            mod.use_clamp_overlap = True
        return ob


def xf(loc=(0, 0, 0), rot=(0, 0, 0), scale=(1, 1, 1)):
    r = Euler(tuple(math.radians(a) for a in rot), "XYZ").to_matrix().to_4x4()
    return Matrix.Translation(Vector(loc)) @ r @ Matrix.Diagonal(Vector((*scale, 1.0)))


if IN_BLENDER:
    AXIS_X = xf(rot=(0, 90, 0))    # local +z -> world +x (ship modules lie along x)


def empty(name, loc=(0, 0, 0), rot=(0, 0, 0)):
    ob = bpy.data.objects.new(name, None)
    ob.location = loc
    ob.rotation_euler = tuple(math.radians(a) for a in rot)
    bpy.context.scene.collection.objects.link(ob)
    return ob


# =====================================================================================
# Colour zones
# =====================================================================================
# zone: (material index, flat colour, gain).  The gain lifts the lit face into the bright half of the
# palette, so flat metal reads as gold and glass as glowing; obsidian stays dark.
ZONES = {
    "stone": (1, "b96a45", 1.12),
    "rib": (2, "b57f35", 1.12),
    "frame": (3, "945527", 1.12),
    "trim": (4, "e9ad42", 1.12),
    "xeno": (5, "5cc0a0", 1.40),
    "obsidian": (6, "1b2329", 0.95),
    "gem": (7, "9ff5d8", 1.70),
    "amber": (8, "f0963a", 1.30),
    "filament": (9, "dda347", 1.12),
    "filament_dim": (10, "85562b", 1.12),
    "alcove": (11, "16302f", 0.95),
    "red": (12, "d2472c", 1.12),
    "black": (13, "1c1514", 1.12),
    "white": (14, "efe9da", 1.12),
    "orange": (15, "e07a34", 1.12),
    "steel": (16, "a7b0b4", 1.12),
    "ochre": (17, "e8a832", 1.12),
    "ribbon": (18, "3f9c84", 1.12),
}


def zone_gains():
    gain = np.ones(len(ZONES) + 1)
    for index, _, g in ZONES.values():
        gain[index] = g
    return gain


def zone_material(name):
    index, colour, _ = ZONES[name]
    m = bpy.data.materials.new(name)
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        m.use_nodes = True
    nt = m.node_tree
    nt.nodes.clear()
    out, bsdf = nt.nodes.new("ShaderNodeOutputMaterial"), nt.nodes.new("ShaderNodeBsdfDiffuse")
    bsdf.inputs["Color"].default_value = (*rocky.hex_lin(colour), 1.0)
    nt.links.new(bsdf.outputs[0], out.inputs["Surface"])
    m.pass_index = index
    return m


# =====================================================================================
# Scene / render plumbing
# =====================================================================================
def reset_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    return bpy.context.scene


def ortho_camera(sc, scale, distance):
    cd = bpy.data.cameras.new("Cam")
    cd.type = "ORTHO"
    cd.ortho_scale = scale
    cd.sensor_fit = "HORIZONTAL"
    cd.clip_start, cd.clip_end = 0.1, 200.0
    cam = bpy.data.objects.new("Cam", cd)
    cam.location = Vector((0.0, -COS_P, SIN_P)) * distance
    cam.rotation_euler = (math.pi / 2 - PITCH, 0.0, 0.0)
    sc.collection.objects.link(cam)
    sc.camera = cam
    return cam


def shoot(args, tmp, width, height, units_per_px, ao_distance, depth_gain=1.0):
    """Render the scene and draw it in Style B: float RGBA of ``width`` x ``height`` 1x pixels.

    ``units_per_px``: world units per 1x pixel.  Depth is rescaled to Rocky's millimetres, so the
    crease threshold of ``outline()`` means the same depth step relative to a pixel in all art.
    """
    for k, ob in enumerate([o for o in bpy.context.scene.objects if o.type == "MESH"], 1):
        ob.pass_index = k                       # outline() separates parts by object id
    ss = args.supersample
    rocky.setup_render(width * ss, height * ss, args.samples, ao_distance, args.device)
    passes = rocky.render_passes(os.path.join(tmp, "passes.exr"))
    passes["depth"] = passes["depth"] * (rocky.MM_PER_PX / units_per_px * depth_gain)
    return rocky.style_b(passes, ss, gain=zone_gains())[0]


# =====================================================================================
# Hull
# =====================================================================================
def fluted_section(xa, xb, yf, depth, flutes, seg=5):
    w = xb - xa
    c = min(w, depth) * 0.16
    land = w * 0.045
    yb = yf + depth
    pts = [(xa, yb), (xa, yf + c), (xa + c, yf)]
    xs, xe = xa + c + land * 0.5, xb - c - land * 0.5
    fw = (xe - xs - (flutes - 1) * land) / flutes
    fd = fw * 0.42
    x = xs
    for _ in range(flutes):
        for k in range(seg + 1):
            t = k / seg
            pts.append((x + fw * t, yf + fd * math.sin(math.pi * t)))
        x += fw + land
    pts += [(xb - c, yf), (xb, yf + c), (xb, yb)]
    return pts


# Crown heights are chosen so the column's top face (visible ~5px above its front edge under
# the pitched camera) always stays hidden behind the crown.
CROWN_H = {"spire": 34, "step": 18, "blade_l": 24, "blade_r": 24, "dome": 26, "notch": 20}


def crown_poly(kind, u0, u1, v):
    """Fin crowns: the jagged skyline.  ``v`` is the highest point of the front face."""
    o, w = 3, u1 - u0
    mid = (u0 + u1) / 2.0
    if kind == "spire":                         # needle spire on stepped shoulders
        return [(u0 - o, v + 34), (u0 - o, v + 26), (u0 + w * 0.18, v + 20), (mid - 2, v + 3), (mid, v),
                (mid + 2, v + 3), (u1 - w * 0.18, v + 20), (u1 + o, v + 26), (u1 + o, v + 34)]
    if kind == "dome":                          # rounded bullet top, as in the film
        r = w / 2.0 + o
        return ([(u0 - o, v + 26)] + [(mid - r * math.cos(math.pi * k / 10), v + r - r * math.sin(math.pi * k / 10))
                                      for k in range(11)] + [(u1 + o, v + 26)])
    if kind == "notch":                         # asymmetric V notch
        return [(u0 - o, v + 20), (u0 - o, v), (u0 + w * 0.2, v), (mid, v + 10), (u1 - w * 0.2, v + 4),
                (u1 + o, v + 4), (u1 + o, v + 20)]
    if kind == "step":
        return [(u0 - o, v + 18), (u0 - o, v + 8), (u0 + w * 0.3, v + 8), (u0 + w * 0.3, v),
                (u1 - w * 0.25, v), (u1 - w * 0.25, v + 5), (u1 + o, v + 5), (u1 + o, v + 18)]
    if kind == "blade_l":                       # sharp diagonal cut, high on the left
        return [(u0 - o, v + 24), (u0 - o, v), (u1 + o, v + 18), (u1 + o, v + 24)]
    return [(u0 - o, v + 24), (u0 - o, v + 18), (u1 + o, v), (u1 + o, v + 24)]


def foot_poly(kind, u0, u1, vb):
    o, w = 2, u1 - u0
    mid = (u0 + u1) / 2.0
    if kind == "point":
        return [(u0 - o, vb - 16), (u1 + o, vb - 16), (u1 + o, vb - 10), (mid, vb), (u0 - o, vb - 10)]
    if kind == "step":
        return [(u0 - o, vb - 14), (u1 + o, vb - 14), (u1 + o, vb - 6), (u1 - w * 0.3, vb - 6), (u1 - w * 0.3, vb),
                (u0 + w * 0.25, vb), (u0 + w * 0.25, vb - 4), (u0 - o, vb - 4)]
    if kind == "slant_r":                       # long on the right
        return [(u0 - o, vb - 16), (u1 + o, vb - 16), (u1 + o, vb), (u0 - o, vb - 9)]
    return [(u0 - o, vb - 16), (u1 + o, vb - 16), (u1 + o, vb - 9), (u0 - o, vb)]


def build_fins(M):
    for name, u0, u1, vt, vb, yf, depth, crown, foot in FINS:
        ch = CROWN_H[crown]
        rib = MB()
        rib.column(fluted_section(X(u0), X(u1), yf, depth, 2, seg=6), Z(vb - 12, yf), Z(vt + ch - 1, yf))
        rib.build(f"{name}_rib", [M["rib"]], bevel=0.012)
        cap = MB()
        cap.prism_uv(crown_poly(crown, u0 - 2, u1 + 2, vt), yf - 0.07, yf - 0.07 + PLATE)
        cap.prism_uv(foot_poly(foot, u0 - 2, u1 + 2, vb), yf - 0.07, yf - 0.07 + PLATE)
        cap.build(f"{name}_caps", [M["frame"]], bevel=0.022)
        col = MB()
        for vc in FIN_COLLARS:
            if vt + ch + 4 < vc < vb - 26:
                col.prism_uv([(u0 - 4, vc - 2), (u1 + 4, vc - 2), (u1 + 4, vc + 9), (u0 - 4, vc + 9)],
                             yf - 0.08, yf - 0.08 + PLATE)
        if col.v:
            col.build(f"{name}_collars", [M["trim"]], bevel=0.018)
    needles = MB()
    fins = {f[0]: f for f in FINS}
    for name, end in FIN_NEEDLES:
        _, u0, u1, vt, vb, yf, *_ = fins[name]
        mid = (u0 + u1) / 2.0
        needles.taper(P(mid, vt + 10 if end < vt else vb - 10, yf + 0.12), P(mid, end, yf + 0.12), 8 * PIX, 1.0 * PIX)
    needles.build("needles", [M["trim"]])


def build_deck(M):
    for name, poly, y0, y1, zone, bevel in (("deck_slab", DECK_SLAB, DECK_Y, DECK_Y + PLATE, "trim", 0.02),
                                            ("deck_body", DECK_BODY, -0.36, -0.36 + PLATE, "frame", 0.02),
                                            ("deck_inlay", DECK_INLAY, -0.385, -0.30, "gem", None)):
        mb = MB()
        mb.prism_uv(poly, y0, y1)
        mb.build(name, [M[zone]], bevel=bevel)
    corbels = MB()
    for _, u0, u1, *_ in FINS:
        corbels.prism_uv([(u0, 84), (u1, 84), (u1 - 9, 95), (u0 + 9, 95)], -0.18, -0.18 + PLATE)
    corbels.build("corbels", [M["frame"]], bevel=0.015)


def build_hub(M):
    glass = MB()
    glass.prism_uv(inset_polygon(HUB_OUTER, 7), HUB_FACE_Y, HUB_FACE_Y + 0.04)
    glass.build("hub_glass", [M["obsidian"]])
    rim = MB()
    rim.ring_uv(HUB_OUTER, inset_polygon(HUB_OUTER, HUB_RIM), -0.50, -0.50 + PLATE)
    rim.build("hub_rim", [M["trim"]], bevel=0.03)
    opening = inset_polygon(HUB_OUTER, HUB_OPENING)
    inlay = MB()
    inlay.slope_ring_uv(inset_polygon(HUB_OUTER, HUB_RIM - 0.5), opening, *HUB_INLAY_Y, HUB_FACE_Y)
    inlay.build("hub_inlay", [M["xeno"]])
    gems = MB()
    for u in (opening[5][0] + 15, opening[2][0] - 15):
        gems.gem_uv([(u - 8, 250.5), (u, 239.5), (u + 8, 250.5), (u, 261.5)], -0.40, -0.34, 0.07)
    gems.build("hub_gems", [M["xeno"]])
    return [P(u, v, HUB_INLAY_Y[1]) for u, v in opening], [P(u, v, HUB_FACE_Y) for u, v in opening]


def build_pod(M, name, cx, cy, radii, front_y, glass_y):
    """Bronze collar, sloping Xenonite rim, recessed dark alcove.  Returns the alcove hexagon."""
    r_in, r_xeno, r_out = radii
    collar, rim, glass = MB(), MB(), MB()
    collar.ring_uv(hexagon(cx, cy, r_out), hexagon(cx, cy, r_xeno), front_y, front_y + PLATE)
    collar.build(name + "_collar", [M["trim"]], bevel=0.025)
    rim.slope_ring_uv(hexagon(cx, cy, r_xeno + 0.6), hexagon(cx, cy, r_in), front_y + 0.02, glass_y, glass_y + 0.02)
    rim.build(name + "_rim", [M["xeno"]])
    glass.prism_uv(hexagon(cx, cy, r_in + 0.6), glass_y, glass_y + 0.03)
    glass.build(name + "_alcove", [M["alcove"]])
    return [P(u, v, glass_y) for u, v in hexagon(cx, cy, r_in)]


def build_left_wing(M, W):
    """The film's long filament brush as a handful of bold tapering spars on a truss."""
    rng = random.Random(W["seed"])
    root, span, base = W["root"], W["root"] - W["tip"], W["base"]
    (t0, t1), (b0, b1) = W["top"], W["bot"]

    def at(t, s, y, dv=0.0):
        """Point at wing length ``t`` and band height ``s`` (0 = top edge)."""
        top, bot = t0 + (t1 - t0) * t, b0 + (b1 - b0) * t
        return P(root - span * t, top + s * (bot - top) + dv, y)

    back, truss, spar = MB(), MB(), MB()
    for k in range(4):                                          # darker back layer of shorter blades
        s, ln = (k + 0.5) / 4, base * rng.uniform(1.0, 1.4)
        back.taper(at(-0.05, s, 0.95), at(ln, s, 0.95, rng.uniform(-4, 4)), 10 * PIX, 1.2 * PIX)
    ts = [0.05 + 0.155 * k for k in range(int(base / 0.155) + 1)]
    for k, t in enumerate(ts):
        truss.beam(at(t, 0.01, 0.72), at(t, 0.99, 0.72), 7 * PIX, 6 * PIX)
        if k + 1 < len(ts):
            a, b = ((0.02, 0.98), (0.98, 0.02))[k % 2]
            truss.beam(at(t, a, 0.80), at(ts[k + 1], b, 0.80), 5.5 * PIX, 5 * PIX)
    for k, (s, ln) in enumerate(W["prongs"]):                   # gold spars: needle-tipped prongs
        y, mid, bow = 0.50 + 0.03 * (k % 2), ln * 0.5, (-5, 5)[k % 2]
        spar.taper(at(-0.04, s, y), at(mid, s, y, bow), 13 * PIX, 9.5 * PIX)
        spar.taper(at(mid, s, y, bow), at(ln, s, y), 9.5 * PIX, 0.8 * PIX)
        for q, dv in ((0.42, -11), (0.60, 11)):                 # barbs
            spar.taper(at(ln * q, s, y + 0.02, bow * 0.6), at(min(ln, ln * q + 0.26), s, y + 0.02, dv),
                       7 * PIX, 0.8 * PIX)
    for s in (0.01, 0.99):
        spar.taper(at(-0.02, s, 0.58), at(base * 1.12, s, 0.58), 9 * PIX, 1.5 * PIX)
    back.build(W["name"] + "_back", [M["filament_dim"]])
    truss.build(W["name"] + "_truss", [M["frame"]])
    spar.build(W["name"] + "_spar", [M["filament"]])


def build_right_wing(M, W):
    """Jagged stair-stepped lattice with amber shards, as in the film, in bold struts."""
    root, tip, tops, bots = W["root"], W["tip"], W["top"], W["bot"]
    bounds = sorted({u for u, _ in tops} | {u for u, _ in bots})
    back, rails, spar, gems = MB(), MB(), MB(), MB()

    def edge(steps, u):
        return next((v for ue, v in steps if u <= ue), None)

    def reach(v):
        """Outer u of a horizontal rail at row ``v``: where the steps close in on it."""
        u = root
        for ub in bounds:
            a, b = edge(tops, (u + ub) / 2), edge(bots, (u + ub) / 2)
            if a is None or b is None or not a + 2 <= v <= b - 2:
                break
            u = ub
        return u

    v0, v1 = tops[0][1], bots[0][1]
    for k in range(5):
        v = v0 + (v1 - v0) * (k + 0.5) / 5
        end, mb, y = reach(v), (back, rails)[k % 2], (0.87, 0.78)[k % 2]
        if end > root + 10:
            mb.beam(P(root - 14, v, y), P(end + (6 if k % 3 == 0 else 0), v, y), 8 * PIX, 6 * PIX)
    for steps, sg in ((tops, -1), (bots, 1)):
        up, vp = root, steps[0][1]
        for k, (ue, v) in enumerate(steps):
            if k:
                spar.beam(P(up, vp + sg * 3, 0.58), P(up, v - sg * 3, 0.58), 7 * PIX, 6 * PIX)
                gems.gem_uv([(up - 6, vp + sg * 3), (up + 18, vp + sg * 15), (up + 29, vp + sg * 13),
                             (up + 7, vp - sg * 5)], -0.10, -0.02, 0.09)
            spar.beam(P(up - 3, v, 0.58), P(ue + 3, v, 0.58), (10 - 0.8 * k) * PIX, 7 * PIX)
            up, vp = ue, v
    posts = [root + 8] + bounds[:-1]
    for k, u in enumerate(posts):
        a, b = edge(tops, u + 0.5), edge(bots, u + 0.5)
        if a is None or b is None:
            continue
        rails.beam(P(u, a, 0.70), P(u, b, 0.70), 5.7 * PIX, 6 * PIX)
        if k + 1 < len(posts) and k % 2 == 0:
            un = posts[k + 1]
            rails.beam(P(u, a + 3, 0.74), P(un, edge(bots, un - 0.5) - 3, 0.74), 6 * PIX, 5 * PIX)
    a, b, last = tops[-1][1], bots[-1][1], min(tops[-1][0], bots[-1][0])
    for j, (short, dv) in enumerate(((0, -3), (14, 1), (4, -1), (20, 3))):
        v = a + (b - a) * (j + 0.5) / 4
        spar.taper(P(last - 34, v, 0.52), P(tip - short, v + dv, 0.52), 8 * PIX, 0.8 * PIX)
    for k in (0, 1):
        for steps, sg, run in ((tops, -1, 50 + 8 * k), (bots, 1, 46 + 12 * k)):
            u, v = steps[k]
            spar.taper(P(u - 10, v - sg * 2, 0.48), P(u + run, v + sg * 7, 0.48), 6.5 * PIX, 0.8 * PIX)
    back.build(W["name"] + "_back", [M["filament_dim"]])
    rails.build(W["name"] + "_rails", [M["frame"]])
    spar.build(W["name"] + "_spar", [M["filament"]])
    gems.build(W["name"] + "_shards", [M["amber"]])


def build_hull(M):
    """Build the ship; returns the 3D design geometry the layout is projected from."""
    build_fins(M)
    build_deck(M)
    info = {"deck_edge": [P(u, v, DECK_Y) for u, v in DECK_SLAB[:2]]}
    info["hub_front"], info["hub_glass"] = build_hub(M)
    info["pods"] = [build_pod(M, f"pod{k}", cx, cy, (POD_R_IN, POD_R_XENO, POD_R_OUT), POD_FRONT_Y, POD_GLASS_Y)
                    for k, (cx, cy) in enumerate(PODS)]
    strut = MB()
    strut.prism_uv(CTRL_BRACKET, -0.32, -0.32 + PLATE)
    strut.build("ctrl_strut", [M["frame"]], bevel=0.015)
    info["controls"] = {k: build_pod(M, "ctrl_" + k, cx, cy, CTRL_R, *CTRL_Y) for k, (cx, cy) in CTRL.items()}
    for W in LEFT_WINGS:
        build_left_wing(M, W)
    for W in RIGHT_WINGS:
        build_right_wing(M, W)
    return info


def project(sc, cam, co):
    """World point -> 1x pixel coordinates."""
    ndc = world_to_camera_view(sc, cam, Vector(co))
    return ndc.x * HULL_W, (1.0 - ndc.y) * HULL_H


def apothem(c, pts):
    """Smallest distance from point ``c`` to the edges of the convex polygon ``pts``."""
    best = float("inf")
    for (x0, y0), (x1, y1) in zip(pts, pts[1:] + pts[:1]):
        ex, ey = x1 - x0, y1 - y0
        best = min(best, abs(ex * (c[1] - y0) - ey * (c[0] - x0)) / math.hypot(ex, ey))
    return best


def roof_row(img, left, right, edge):
    """The deck's first lit pixel row, read off the finished 1x hull.

    Looks at the columns with open sky above the deck edge (expected near row ``edge``).  There the
    deck's dark outline sits on row r - 1 and the lit slab starts at r.  Rocky's floor line goes on
    r: the bottom outline of his feet then lands on the deck's own outline instead of doubling it.
    Returns (r, the number of columns that agree, the number of open columns).
    """
    solid = img[..., 3] > 0
    lit = solid & ~np.any([(img[..., :3] == c).all(-1) for c in (rocky.OUTLINE, rocky.INNER_LINE)], axis=0)
    rows = [edge - 3 + int(np.argmax(lit[edge - 3:edge + 4, x]))
            for x in range(left, right) if not solid[edge - 8:edge - 2, x].any() and lit[edge - 3:edge + 4, x].any()]
    best = max(set(rows), key=rows.count) if rows else edge
    return best, rows.count(best), len(rows)


def hull_layout(sc, cam, info, img):
    """Exact 1x pixel coordinates of everything the app puts on the hull."""
    sc.render.resolution_x, sc.render.resolution_y = HULL_W, HULL_H
    bpy.context.view_layer.update()
    # self-check: the design-space helper P() must agree with the real camera projection
    for u, v, y in ((0, 0, 0.0), (DESIGN_W, DESIGN_H, 0.7), (430, 61, -0.36), (123, 400, 1.3)):
        pu, pv = project(sc, cam, P(u, v, y))
        assert abs(pu * GRID - u) < 2e-3 and abs(pv * GRID - v) < 2e-3, (u, v, y, pu, pv)

    def proj(points):
        return [project(sc, cam, p) for p in points]

    def centre(points):
        return tuple(sum(p[k] for p in points) / len(points) for k in (0, 1))

    (left, edge_y), (right, _) = proj(info["deck_edge"])
    roof_left, roof_right = math.ceil(left) + 1, math.floor(right) - 1
    roof_y = roof_row(img, roof_left, roof_right, round(edge_y))[0]

    # visible obsidian = the opening at the inlay's inner edge AND at the glass plane
    of, og = proj(info["hub_front"]), proj(info["hub_glass"])
    ih, iv = (k / GRID for k in HUB_RECT_INSET)
    hy0 = math.ceil(max(min(p[1] for p in poly) for poly in (of, og)) + iv)
    hy1 = math.floor(min(max(p[1] for p in poly) for poly in (of, og)) - iv)
    spans = [polygon_span(poly, v) for poly in (of, og) for v in (hy0, hy1)]
    hx0, hx1 = math.ceil(max(s[0] for s in spans) + ih), math.floor(min(s[1] for s in spans) - ih)
    hub_w, hub_h = hx1 - hx0, hy1 - hy0

    pods = []
    for name, hexagon3 in zip(TROPHIES, info["pods"]):
        hexp = proj(hexagon3)
        c = centre(hexp)
        apo = apothem(c, hexp)
        pods.append({
            "id": name,
            "cx": round(c[0]),
            "cy": round(c[1]),
            "radius": math.floor(apo),                          # dark disk inside the alcove
            "label_y": round(c[1] + (apo + POD_R_OUT / GRID * math.sqrt(3) / 2) / 2),   # middle of the lower rim
            "hex": [[round(u, 2), round(v, 2)] for u, v in hexp],
        })
    buttons = {k: proj(v) for k, v in info["controls"].items()}
    (mcx, mcy), (ccx, ccy) = (centre(buttons[k]) for k in ("minimize", "close"))
    bar_h = 10
    return {
        "pixel_scale_1x": True,
        "display_scale": GRID,
        "width": HULL_W,
        "height": HULL_H,
        "roof_y": roof_y,
        "roof_left": roof_left,
        "roof_right": roof_right,
        "roof_front_y": round(edge_y, 2),
        "roof_back_y": round(edge_y, 2),                        # 2D deck: the ledge is one line
        "trophy_pods": pods,
        "hub_rect": [hx0, hy0, hub_w, hub_h],
        "hub_outline": [[round(u, 2), round(v, 2)] for u, v in of],
        "controls_anchor": {
            "minimize_cx": round(mcx), "minimize_cy": round(mcy),
            "close_cx": round(ccx), "close_cy": round(ccy),
            "button_radius": math.floor(apothem((mcx, mcy), buttons["minimize"])),
            "action_bar_y": hy0 + hub_h - 2 - bar_h // 2,
            "action_bar_cx": hx0 + hub_w // 2,
            "action_bar_w": (hub_w - 6) // 2 * 2,
            "action_bar_h": bar_h,
        },
        "png": "blip_a_hull.png",
        "alpha": "0 or 255 only; scale by display_scale with nearest neighbour",
        "camera": {"projection": "orthographic", "pitch_deg": rocky.CAM_ELEV, "px_per_unit": 1.0 / PIX / GRID},
        "pod_shape": {"hexagon": "flat-top", "alcove_circumradius": POD_R_IN / GRID,
                      "collar_circumradius": POD_R_OUT / GRID},
        "trophy_size": TROPHY_PX,
        "trophies": [f"trophies/{n}.png" for n in TROPHIES],
    }


def render_hull(args, tmp):
    sc = reset_scene()
    info = build_hull({zone: zone_material(zone) for zone in ZONES})
    cam = ortho_camera(sc, DESIGN_W * PIX, 40.0)
    img = to_uint8(shoot(args, tmp, HULL_W, HULL_H, PIX * GRID, 0.13))
    return img, hull_layout(sc, cam, info, img)


def to_uint8(img):
    return np.clip(np.round(img * 255.0), 0, 255).astype(np.uint8)


# =====================================================================================
# Trophies
# =====================================================================================
# Drawn for a 32 px tile: one 1x pixel is about 0.07 units, so nothing that matters is thinner.
# outline() puts a dark line between objects but not between the materials of one object: small
# markings (dots, ticks, glints) are extra materials on their carrier mesh.
def hex_crystal(mb, r, body, tip, base=0.06, xform=None, **kw):
    ring0 = [(r * math.cos(math.pi / 3 * k), r * math.sin(math.pi / 3 * k), 0.0) for k in range(6)]
    ring1 = [(x, y, body) for x, y, _ in ring0]
    verts = ring0 + ring1 + [(0, 0, body + tip), (0, 0, -base)]
    faces = [(k, (k + 1) % 6, 6 + (k + 1) % 6, 6 + k) for k in range(6)]
    faces += [(6 + k, 6 + (k + 1) % 6, 12) for k in range(6)]
    faces += [((k + 1) % 6, k, 13) for k in range(6)]
    mb.add(verts, faces, xform=xform, **kw)


def polygon_xz(r, n, phase):
    return [(r * math.cos(phase + 2 * math.pi * k / n), r * math.sin(phase + 2 * math.pi * k / n)) for k in range(n)]


def trophy_vial(M):
    """A sealed vial of red astrophage culture with black cells and a glint on the glass."""
    root = empty("vial")
    body = MB()
    body.cyl(0.36, 0.36, -0.60, 0.60, seg=48)
    for deg, z in ((-8, 0.36), (38, 0.16), (2, -0.02), (40, -0.28), (-4, -0.40)):
        a = math.radians(deg)
        body.sphere(0.085, (0.33 * math.sin(a), -0.33 * math.cos(a), z), seg=12, rings=6, mat=1)
    a = math.radians(-46)
    for z0, z1 in ((-0.06, 0.46), (-0.34, -0.20)):
        body.beam((0.35 * math.sin(a), -0.35 * math.cos(a), z0), (0.35 * math.sin(a), -0.35 * math.cos(a), z1),
                  0.11, 0.05, mat=2)
    body.build("vial_body", [M["red"], M["black"], M["white"]], parent=root)
    caps = MB()
    caps.cyl(0.46, 0.46, -0.84, -0.58, seg=12, smooth=False)
    caps.cyl(0.46, 0.46, 0.58, 0.80, seg=12, smooth=False)
    caps.cyl(0.25, 0.25, 0.80, 0.98, seg=6, smooth=False)
    caps.build("vial_caps", [M["trim"]], bevel=0.02, parent=root)


def trophy_prism(M):
    """A cluster of Xenonite crystals on a bronze foot."""
    root = empty("prism")
    mb = MB()
    hex_crystal(mb, 0.27, 1.02, 0.40, xform=xf(loc=(0.0, 0.0, -0.74), rot=(4, -9, 0)))
    for loc, rot, r, body in (((0.30, 0.04, -0.74), (0, 34, 0), 0.15, 0.42),
                              ((-0.30, 0.02, -0.74), (0, -38, 0), 0.13, 0.34)):
        hex_crystal(mb, r, body, r * 1.4, xform=xf(loc=loc, rot=rot))
    mb.build("prism_crystal", [M["xeno"]], parent=root)
    mb = MB()
    mb.cyl(0.62, 0.52, -0.94, -0.74, seg=6, phase=math.pi / 6, smooth=False)
    mb.build("prism_base", [M["frame"]], bevel=0.03, parent=root)


def trophy_tape(M):
    """A tape measure with its ruler pulled out to the left."""
    root = empty("tape", rot=(0, 0, -12))
    case = MB()
    case.cyl(1.0, 1.0, -0.56, 0.56, seg=4, phase=math.pi / 4, smooth=False,
             xform=xf(loc=(0.22, 0.0, 0.06), scale=(0.80, 0.34, 1.0)))
    case.build("tape_case", [M["ochre"]], bevel=0.15, bevel_seg=4, parent=root)
    reel = xf(loc=(0.22, -0.24, 0.08), rot=(90, 0, 0))          # local +z -> -y (faces the camera)
    cap = MB()
    cap.cyl(0.36, 0.36, 0.0, 0.05, seg=40, xform=reel)
    cap.cyl(0.13, 0.13, 0.05, 0.09, seg=6, smooth=False, mat=1, xform=reel)
    cap.build("tape_reel", [M["black"], M["steel"]], parent=root)
    blade = MB()
    x0, zt, zb = -1.02, -0.18, -0.50
    blade.poly_plate([(x0, zb), (-0.30, zb), (-0.30, zt), (x0, zt)], -0.06, 0.02)
    for x in (-0.86, -0.66, -0.46):
        blade.poly_plate([(x, zt - 0.16), (x + 0.075, zt - 0.16), (x + 0.075, zt), (x, zt)], -0.07, 0.0, mat=1)
    blade.poly_plate([(x0 - 0.09, zb - 0.12), (x0, zb - 0.12), (x0, zt + 0.02), (x0 - 0.09, zt + 0.02)], -0.08, 0.04, mat=2)
    blade.build("tape_blade", [M["white"], M["black"], M["steel"]], parent=root)


def trophy_hail_mary(M):
    """A chunky desk model of the Hail Mary, climbing to the upper right on a bronze stand."""
    ship = empty("hail_mary", loc=(0, 0, 0.16), rot=(62, -38, 10))
    hull, ring, bells = MB(), MB(), MB()
    for s in (-1, 1):
        tank = xf(loc=(0, s * 0.21, 0)) @ AXIS_X
        hull.cyl(0.19, 0.19, -0.70, 0.46, seg=24, xform=tank)
        hull.cyl(0.19, 0.10, 0.46, 0.60, seg=24, xform=tank)
        hull.cyl(0.197, 0.197, -0.28, -0.12, seg=24, mat=1, xform=tank)
    hull.cyl(0.25, 0.25, 0.44, 0.84, seg=24, xform=AXIS_X)
    hull.cyl(0.26, 0.26, 0.60, 0.78, seg=24, mat=2, xform=AXIS_X)
    hull.cyl(0.25, 0.05, 0.84, 1.24, seg=24, xform=AXIS_X)
    ring.cyl(0.44, 0.44, -0.92, -0.70, seg=6, phase=math.pi / 6, smooth=False, xform=AXIS_X)
    for a in (90, 210, 330):
        m = xf(loc=(0, 0.21 * math.cos(math.radians(a)), 0.21 * math.sin(math.radians(a)))) @ AXIS_X
        bells.cyl(0.17, 0.09, -1.14, -0.90, seg=16, xform=m)
    hull.build("hm_hull", [M["white"], M["orange"], M["obsidian"]], parent=ship)
    ring.build("hm_ring", [M["orange"]], bevel=0.01, parent=ship)
    bells.build("hm_engines", [M["amber"]], parent=ship)
    stand = MB()
    stand.cyl(0.075, 0.075, -0.80, 0.0, seg=12)
    stand.cyl(0.46, 0.40, -0.98, -0.78, seg=6, phase=math.pi / 6, smooth=False)
    stand.build("hm_stand", [M["frame"]], bevel=0.015)


def trophy_badge(M):
    """Fist my bump: a human and a three-clawed Eridian fist on a ribboned medal."""
    root = empty("badge")
    rim, field, human, eridian, spark, ribbon = (MB() for _ in range(6))
    rim.ring_xz(polygon_xz(0.94, 8, math.pi / 8), polygon_xz(0.78, 8, math.pi / 8), -0.10, 0.02)
    rim.build("badge_rim", [M["trim"]], bevel=0.016, parent=root)
    field.poly_plate(polygon_xz(0.80, 8, math.pi / 8), -0.02, 0.05)
    field.build("badge_field", [M["ribbon"]], parent=root)
    human.poly_plate([(-0.74, -0.14), (-0.42, -0.14), (-0.42, -0.26), (-0.10, -0.26), (-0.04, -0.18), (-0.04, 0.18),
                      (-0.10, 0.26), (-0.42, 0.26), (-0.42, 0.14), (-0.74, 0.14)], -0.26, -0.02)
    human.build("badge_human", [M["white"]], parent=root)
    eridian.poly_plate([(0.74, -0.14), (0.44, -0.14), (0.44, 0.14), (0.74, 0.14)], -0.24, -0.02)
    for z in (-0.25, 0.0, 0.25):
        eridian.poly_plate([(0.48, z - 0.085), (0.06, z - 0.085), (0.06, z + 0.085), (0.48, z + 0.085)], -0.26, -0.02)
    eridian.build("badge_eridian", [M["stone"]], parent=root)
    spark.poly_plate([(0.0, 0.36), (0.17, 0.53), (0.0, 0.70), (-0.17, 0.53)], -0.26, -0.02)
    spark.build("badge_spark", [M["amber"]], parent=root)
    ribbon.poly_plate([(-0.36, 0.74), (0.36, 0.74), (0.36, 1.26), (0.0, 1.14), (-0.36, 1.26)], 0.02, 0.06)
    ribbon.poly_plate([(-0.12, 0.74), (0.12, 0.74), (0.12, 1.18), (0.0, 1.14), (-0.12, 1.18)], 0.0, 0.05, mat=1)
    ribbon.build("badge_ribbon", [M["red"], M["white"]], parent=root)


def trophy_star_chart(M):
    """An Eridian star chart: a hexagonal slate with an orbit, three stars and the route home."""
    root = empty("star_chart")
    rim, chart = MB(), MB()
    rim.ring_xz(polygon_xz(0.98, 6, math.pi / 2), polygon_xz(0.80, 6, math.pi / 2), -0.12, 0.0)
    rim.build("chart_rim", [M["trim"]], bevel=0.02, parent=root)
    chart.poly_plate(polygon_xz(0.82, 6, math.pi / 2), -0.04, 0.05)
    chart.torus(0.46, 0.04, seg=64, rseg=6, mat=1, xform=xf(loc=(0, -0.05, 0), rot=(90, 0, 0)))
    chart.beam((-0.36, -0.07, -0.29), (0.0, -0.07, 0.0), 0.085, 0.04, mat=2)
    for x, z, r, mat in ((0.0, 0.0, 0.17, 2), (0.37, 0.28, 0.13, 3), (-0.36, -0.29, 0.13, 4),
                         (-0.30, 0.55, 0.05, 4), (0.24, -0.24, 0.05, 4), (-0.20, 0.22, 0.05, 3),
                         (0.28, -0.56, 0.05, 3), (0.60, -0.10, 0.05, 4)):
        chart.sphere(r, (x, -0.08, z), seg=16, rings=8, mat=mat)
    chart.build("chart_slate", [M["obsidian"], M["xeno"], M["amber"], M["gem"], M["white"]], parent=root)


TROPHY_BUILDERS = {
    "astrophage_vial": trophy_vial,
    "xenonite_prism": trophy_prism,
    "tape_measure": trophy_tape,
    "hail_mary_model": trophy_hail_mary,
    "friendship_badge": trophy_badge,
    "eridian_star_chart": trophy_star_chart,
}


def fit_alcove(sc, cam):
    """Frame the trophy as large as the pod alcove allows, outline included; returns units per pixel.

    Solves for the smallest scale (and the matching centre) at which every projected vertex stays
    inside the flat-top alcove hexagon, shrunk by the 1 px outline and a little air.
    """
    from scipy.optimize import linprog
    bpy.context.view_layer.update()
    deps = bpy.context.evaluated_depsgraph_get()
    inv = cam.matrix_world.inverted()
    pts = []
    for ob in sc.objects:
        if ob.type == "MESH":
            ev = ob.evaluated_get(deps)
            m = inv @ ev.matrix_world
            pts += [(m @ v.co)[:2] for v in ev.to_mesh().vertices]
            ev.to_mesh_clear()
    pts = np.array(pts)
    reach = POD_R_IN / GRID * math.sqrt(3) / 2 - 1.0 - ALCOVE_AIR
    rows, rhs = [], []
    for k in range(6):                                          # hexagon sides: n.(p - c) <= reach * s
        n = np.array([math.cos(math.radians(30 + 60 * k)), math.sin(math.radians(30 + 60 * k))])
        rows.append([-n[0], -n[1], -reach])
        rhs.append(-(pts @ n).max())
    for sg in (-1.0, 1.0):                                      # tile sides
        rows.append([-sg, 0.0, -(TROPHY_PX / 2 - 1.0)])
        rhs.append(-(pts[:, 0] * sg).max())
    cx, cy, scale = linprog([0, 0, 1], A_ub=rows, b_ub=rhs, bounds=[(None, None)] * 2 + [(0, None)]).x
    cam.data.ortho_scale = scale * TROPHY_PX
    cam.data.shift_x, cam.data.shift_y = cx / cam.data.ortho_scale, cy / cam.data.ortho_scale
    return scale


def render_trophies(args, tmp):
    out = {}
    for name in TROPHIES:
        sc = reset_scene()
        TROPHY_BUILDERS[name]({zone: zone_material(zone) for zone in ZONES})
        cam = ortho_camera(sc, 2.0, 12.0)
        out[name] = to_uint8(shoot(args, tmp, TROPHY_PX, TROPHY_PX, fit_alcove(sc, cam), 0.25, 0.42))
    return out


# =====================================================================================
# Checks
# =====================================================================================
LUMA = (0.2126, 0.7152, 0.0722)


def largest_opaque_rect(alpha):
    """Area and box of the largest axis-aligned all-opaque rectangle (histogram method)."""
    h, w = alpha.shape
    heights = np.zeros(w, np.int32)
    best = (0, None)
    for y in range(h):
        heights = np.where(alpha[y] == 255, heights + 1, 0)
        stack = []
        hs = heights.tolist() + [0]
        for x, hx in enumerate(hs):
            start = x
            while stack and stack[-1][1] >= hx:
                sx, sh = stack.pop()
                area = sh * (x - sx)
                if area > best[0]:
                    best = (area, [sx, y - sh + 1, x - sx, sh])
                start = sx
            stack.append((start, hx))
    return best


def inside_hex(poly, size):
    """Mask (h, w) of the pixels whose centre lies inside the convex polygon."""
    yy, xx = np.mgrid[0:size[0], 0:size[1]] + 0.5
    side = [(x1 - x0) * (yy - y0) - (y1 - y0) * (xx - x0) for (x0, y0), (x1, y1) in zip(poly, poly[1:] + poly[:1])]
    return np.all([s >= 0 for s in side], axis=0) | np.all([s <= 0 for s in side], axis=0)


def hull_checks(img, layout, png_bytes, trophies):
    """Measure the shipped pixels.  Returns (statistics, {gate name: passed})."""
    a = img[..., 3]
    rgb = img[..., :3].astype(np.float32)
    luma = rgb @ np.array(LUMA, np.float32)
    stats = {"size": [img.shape[1], img.shape[0]], "png_bytes": png_bytes,
             "colours": int(len(np.unique(img[a > 0], axis=0))),
             "transparent_ratio": round(float((a == 0).mean()), 4)}
    gates = {"transparent_ratio>=0.50": stats["transparent_ratio"] >= 0.50,
             f"png<={HULL_MAX_KB:.0f}KB": png_bytes <= HULL_MAX_KB * 1024}
    for name, (x, y) in {"top_left": (0, 0), "top_right": (HULL_W - CORNER, 0), "bottom_left": (0, HULL_H - CORNER),
                         "bottom_right": (HULL_W - CORNER, HULL_H - CORNER)}.items():
        r = float((a[y:y + CORNER, x:x + CORNER] == 0).mean())
        stats[f"corner_{name}_transparent"] = round(r, 4)
        gates[f"corner_{name}>=0.75"] = r >= 0.75
    for name, (u0, u1, v0, v1) in CHANNELS.items():
        r = float((a[v0:v1, u0:u1] == 0).mean())
        stats[f"{name}_transparent"] = round(r, 4)
        gates[f"{name}>=0.70"] = r >= 0.70
    yy, xx = np.mgrid[0:HULL_H, 0:HULL_W] + 0.5

    def dark_disk(cx, cy, r, limit=45.0):
        disk = np.hypot(xx - cx, yy - cy) <= r
        mean = round(float(luma[disk].mean()), 1)
        return bool((a[disk] == 255).all()) and mean < limit, mean

    stats["pod_mean_luma"], stats["button_mean_luma"] = {}, {}
    for pod in layout["trophy_pods"]:
        ok, stats["pod_mean_luma"][pod["id"]] = dark_disk(pod["cx"], pod["cy"], pod["radius"])
        gates[f"pod_{pod['id']}_opaque_dark"] = ok
    hx, hy, hw, hh = layout["hub_rect"]
    field = (slice(hy, hy + hh), slice(hx, hx + hw))
    stats["hub_mean_rgb"] = [round(float(c), 1) for c in rgb[field].reshape(-1, 3).mean(0)]
    stats["hub_mean_luma"] = round(float(luma[field].mean()), 2)
    stats["hub_luma_max"] = round(float(luma[field].max()), 1)
    gates["hub_opaque_dark"] = bool((a[field] == 255).all()) and stats["hub_mean_luma"] < 40.0
    ca = layout["controls_anchor"]
    for k in ("minimize", "close"):
        ok, stats["button_mean_luma"][k] = dark_disk(ca[k + "_cx"], ca[k + "_cy"], ca["button_radius"])
        gates[f"button_{k}_opaque_dark"] = ok
    bw, bh = ca["action_bar_w"], ca["action_bar_h"]
    bx, by = ca["action_bar_cx"] - bw // 2, ca["action_bar_y"] - bh // 2
    gates["action_bar_inside_hub"] = hx <= bx and bx + bw <= hx + hw and hy <= by and by + bh <= hy + hh
    rl, rr, ry = layout["roof_left"], layout["roof_right"], layout["roof_y"]
    gates["roof_solid"] = bool((a[ry, rl:rr] == 255).all())
    area, box = largest_opaque_rect(a)
    stats["largest_opaque_rect"] = box
    stats["largest_opaque_rect_ratio"] = round(area / a.size, 4)
    gates["no_big_box(<=12%)"] = area / a.size <= 0.12
    # --- Style B: one grid, hard alpha, one palette, flat UI field, level deck ---------------
    gates[f"hull_{HULL_W}x{HULL_H}"] = stats["size"] == [HULL_W, HULL_H]
    gates["hull_hard_alpha"] = bool(np.isin(a, (0, 255)).all())
    gates["hull_on_palette"] = rocky.off_palette(img) == 0
    gates["hub_flat"] = stats["hub_luma_max"] < 40.0
    row, agree, seen = roof_row(img, rl, rr, round(layout["roof_front_y"]))
    stats["roof_columns"] = [agree, seen]
    gates["roof_level"] = row == ry and agree == seen > 0
    if trophies:
        for pod in layout["trophy_pods"]:
            t = trophies[pod["id"]]
            ok = t.shape == (TROPHY_PX, TROPHY_PX, 4) and np.isin(t[..., 3], (0, 255)).all() and rocky.off_palette(t) == 0
            if ok:
                x0, y0 = pod["cx"] - TROPHY_PX // 2, pod["cy"] - TROPHY_PX // 2
                alcove = inside_hex([(u - x0, v - y0) for u, v in pod["hex"]], (TROPHY_PX, TROPHY_PX))
                ok = not (t[..., 3] > 0)[~alcove].any()
            gates[f"trophy_{pod['id']}_fits_alcove"] = bool(ok)
    return stats, gates


# =====================================================================================
# Preview
# =====================================================================================
def desktop_background(w, h, light):
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    top, bot = ((206, 220, 236), (150, 172, 200)) if light else ((30, 48, 86), (12, 20, 42))
    t = (yy / max(1, h - 1))[..., None]
    img = np.array(top) * (1 - t) + np.array(bot) * t
    img += (((xx + yy) // 9 % 2) == 0)[..., None] * 5.0       # stripes show every click-through gap
    return np.clip(img, 0, 255).astype(np.uint8)


def paste(dst, src, x0, y0):
    """Alpha-composite a uint8 RGBA tile onto an RGB image, clipped to it."""
    h, w = src.shape[:2]
    sx, sy = max(0, -x0), max(0, -y0)
    ex, ey = min(w, dst.shape[1] - x0), min(h, dst.shape[0] - y0)
    if ex > sx and ey > sy:
        s, d = src[sy:ey, sx:ex], dst[y0 + sy:y0 + ey, x0 + sx:x0 + ex]
        al = s[..., 3:].astype(np.float32) / 255.0
        d[:] = np.round(s[..., :3] * al + d * (1 - al)).astype(np.uint8)


def place_scene(dst, hull, layout, trophies, x0, y0):
    """Hull, trophies in their pods and Rocky standing on the docking deck."""
    paste(dst, hull, x0, y0)
    for pod in layout["trophy_pods"]:
        if pod["id"] in trophies:
            paste(dst, trophies[pod["id"]], x0 + pod["cx"] - TROPHY_PX // 2, y0 + pod["cy"] - TROPHY_PX // 2)
    if os.path.exists(ROCKY_SHEET):
        n = rocky.TILE
        paste(dst, rocky.read_png_rgba(ROCKY_SHEET)[n:2 * n, :n], x0 + (layout["roof_left"] + layout["roof_right"] - n) // 2,
              y0 + layout["roof_y"] - rocky.FLOOR_ROW)


def annotate(img, layout):
    def rect(x, y, w, h, color):
        img[y, x:x + w] = img[y + h - 1, x:x + w] = color
        img[y:y + h, x] = img[y:y + h, x + w - 1] = color

    ca = layout["controls_anchor"]
    rect(*layout["hub_rect"], (61, 220, 180))
    rect(ca["action_bar_cx"] - ca["action_bar_w"] // 2, ca["action_bar_y"] - ca["action_bar_h"] // 2,
         ca["action_bar_w"], ca["action_bar_h"], (90, 200, 255))
    for k in ("minimize", "close"):
        r = ca["button_radius"]
        rect(ca[k + "_cx"] - r, ca[k + "_cy"] - r, 2 * r, 2 * r, (90, 200, 255))
    for pod in layout["trophy_pods"]:
        img[pod["label_y"], pod["cx"] - 8:pod["cx"] + 8] = (255, 230, 120)
    img[layout["roof_y"], layout["roof_left"]:layout["roof_right"]] = (255, 60, 60)
    for u0, u1, v0, v1 in CHANNELS.values():
        rect(u0, v0, u1 - u0, v1 - v0, (230, 80, 230))
    for x in (0, HULL_W - CORNER):
        for y in (0, HULL_H - CORNER):
            rect(x, y, CORNER, CORNER, (240, 220, 60))


def build_preview(path, hull, layout, trophies):
    """The ship over two fake desktops and, underneath, its layout and trophies; everything at 2x."""
    pad, top = 10, 60           # headroom above the canvas: Rocky stands on the deck, above the hull
    pw, ph = HULL_W + 2 * pad, HULL_H + top + pad
    panels = []
    for light in (False, True):
        desk = desktop_background(pw, ph, light)
        place_scene(desk, hull, layout, trophies, pad, top)
        panels.append(desk)
    plan = np.full((ph, pw, 3), 56, np.uint8)
    paste(plan, hull, pad, top)
    annotate(plan[top:top + HULL_H, pad:pad + HULL_W], layout)
    shelf = np.full((ph, pw, 3), 30, np.uint8)
    for k, img in enumerate(trophies.values()):                 # trophies at 4x (8x on this sheet)
        big = img.repeat(4, 0).repeat(4, 1)
        paste(shelf, big, 10 + 138 * (k % 3), 30 + 150 * (k // 3))
    sheet = np.concatenate([np.concatenate(panels, 1), np.concatenate([plan, shelf], 1)], 0).repeat(2, 0).repeat(2, 1)
    rocky.write_png(path, np.concatenate([sheet, np.full(sheet.shape[:2] + (1,), 255, np.uint8)], -1))


# =====================================================================================
def main():
    args = parse_args(sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else [])
    out_dir = os.path.abspath(args.out_dir)
    hull_path, layout_path = (os.path.join(out_dir, n) for n in ("blip_a_hull.png", "blip_a_layout.json"))
    trophy_paths = {n: os.path.join(out_dir, "trophies", f"{n}.png") for n in TROPHIES}
    layout = None
    tmp = tempfile.mkdtemp(prefix="blip_a_")
    try:
        if not args.check and args.only != "hull":
            for name, img in render_trophies(args, tmp).items():
                rocky.write_png(trophy_paths[name], img)
        if not args.check and args.only != "trophies":
            hull, layout = render_hull(args, tmp)
            rocky.write_png(hull_path, hull)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
    if layout is None:
        with open(layout_path) as fh:
            layout = json.load(fh)
    # everything below runs on the files as shipped
    hull = rocky.read_png_rgba(hull_path)
    trophies = {n: rocky.read_png_rgba(p) for n, p in trophy_paths.items() if os.path.exists(p)}
    stats, gates = hull_checks(hull, layout, os.path.getsize(hull_path), trophies)
    if not args.check and args.only != "trophies":
        layout.update({
            "hub_mean_rgb": stats["hub_mean_rgb"],
            "transparent_ratio": stats["transparent_ratio"],
            "corner_transparency": {k[len("corner_"):-len("_transparent")]: v for k, v in stats.items()
                                    if k.startswith("corner_")},
            "channels": {k: {"box": [u0, v0, u1 - u0, v1 - v0], "transparent": stats[k + "_transparent"]}
                         for k, (u0, u1, v0, v1) in CHANNELS.items()},
        })
        with open(layout_path, "w") as fh:
            json.dump(layout, fh, indent=2)
            fh.write("\n")
    if args.preview:
        build_preview(args.preview, hull, layout, trophies)
        print("preview written:", args.preview)
    report = {"hull": stats, "trophy_bytes": {n: os.path.getsize(p) for n, p in trophy_paths.items() if os.path.exists(p)},
              "layout": {k: layout[k] for k in ("roof_y", "roof_left", "roof_right", "hub_rect", "controls_anchor")},
              "gates": gates}
    print("BLIP_A_REPORT " + json.dumps(report, indent=2))
    failed = [k for k, ok in gates.items() if not ok]
    if failed:
        print("BLIP_A_GATES FAILED: " + ", ".join(failed))
        if not args.no_gates:
            raise SystemExit(1)
    else:
        print(f"BLIP_A_GATES PASSED ({len(gates)})")


if __name__ == "__main__":
    if not IN_BLENDER:
        _relaunch_in_blender()
    main()
