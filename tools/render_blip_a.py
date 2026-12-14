#!/usr/bin/env python3
"""Model the 2026-movie *Blip-A* (Rocky's Eridian ship) in Blender and render the
non-rectangular twin-fin megastructure hull (plus, on request, six trophy icons) for the
desktop pet.

Usage (either form works; the first re-launches itself inside Blender):

    python3 tools/render_blip_a.py [--out-dir DIR] [--preview PATH] [--only hull|trophies|all]
    blender -b --factory-startup --python-exit-code 1 --python tools/render_blip_a.py -- ...

Outputs (default ``--out-dir`` = ``assets/ship``):

    blip_a_hull.png          820x520 film-transparent Cycles render, straight alpha,
                             palette-quantised to indexed PNG + tRNS (< 180 KB)
    blip_a_layout.json       pixel layout projected from the 3D geometry: roof (docking
                             deck), six hexagonal trophy pods, the obsidian hub, controls
    trophies/<id>.png        six 64x64 RGBA trophy icons (only with --only trophies|all;
                             the default --only hull keeps the committed icons untouched)
    /tmp/blip_a_assets_preview.png   hull + trophies in their pods + a mock Rocky on the
                                     deck over fake desktops, next to an annotated alpha view

Design (after the wide shot of the Blip-A in the film)
-----------------------------------------------------
* No box anywhere: the ship is an "H" of open structure.  Six fluted, tarnished bronze
  fin-towers stand in the middle at jagged staggered heights, rising high above the waist
  and plunging asymmetrically below it, with open see-through slits between them.  Two
  bands of golden filament wings (upper and lower) sweep out to the left (a long tapered
  brush with Warren-truss scaffolding) and to the right (jagged stepped struts, grid
  lattice and amber crystal shards), both tapering to fine needle points.  Between the
  upper and lower wing on each flank is a wide open channel where the desktop shows.
* At the waist sits a compact pointed-hexagon docking hub with a dark, self-lit obsidian
  face (the Bond title / progress / caption / pill-button field).  A thin sculpted docking
  deck crosses the fins near the top: that is the roof Rocky walks on.
* Six flat-top hexagonal Xenonite pods are bolted onto the fins, three staggered above the
  hub and three below: bronze collar, faceted teal crystal rim, dark recessed obsidian
  alcove for the trophy icons.
* Orthographic camera pitched down ``PITCH`` degrees.  Every front face is placed with
  :func:`P` (the inverse of the camera projection), so design pixels map 1:1 onto image
  pixels; the layout JSON re-projects the actual 3D vertices with ``world_to_camera_view``.
* Hard gates (non-zero exit when one fails): >= 50% of the canvas alpha == 0, every
  120x120 corner >= 75% clear, both side channels >= 70% clear, every pod centre opaque
  with mean luma < 45, the hub rect opaque with mean luma < 40, buttons opaque and dark,
  solid deck under the roof line, PNG < 180 KB.
* PNGs are written by a small numpy/zlib encoder (adaptive per-row filters).  The hull is
  palette-quantised (k-means in premultiplied RGBA, opaque and edge pixels quantised
  separately so interiors stay exactly opaque) and written as indexed PNG + tRNS, which
  ``png::Transformations::normalize_to_color8()`` expands back to RGBA8.

Only Blender + the Python standard library + NumPy are used.
"""
import argparse
import json
import math
import os
import random
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import warnings
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
REPO = os.path.dirname(HERE)
DEFAULT_OUT_DIR = os.path.join(REPO, "assets", "ship")
DEFAULT_PREVIEW = "/tmp/blip_a_assets_preview.png"
ROCKY_SHEET = os.path.join(REPO, "src", "rocky_pet", "assets", "idle.png")   # preview prop only

HULL_W, HULL_H = 820, 520
HULL_MAX_KB = 180.0
TROPHY_PX = 64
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
    p.add_argument("--only", choices=("all", "hull", "trophies"), default="hull",
                   help="what to render (default: hull; the committed trophy icons are kept)")
    p.add_argument("--samples", type=int, default=1024, help="Cycles samples for the hull")
    p.add_argument("--trophy-samples", type=int, default=1024, help="Cycles samples per trophy")
    p.add_argument("--device", choices=("auto", "cpu"), default="auto", help="auto = OptiX/CUDA/HIP if present")
    p.add_argument("--hull-budget-kb", type=float, default=0.0,
                   help="palette-quantise the hull when the RGBA8 PNG is above this size (0 = always)")
    p.add_argument("--truecolor", action="store_true", help="never palette-quantise the hull")
    p.add_argument("--keep-raw", default="", help="also copy the raw Blender renders into this directory")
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


# =====================================================================================
# PNG I/O (numpy + zlib)
# =====================================================================================
def _chunk(tag, data):
    return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", zlib.crc32(tag + data) & 0xFFFFFFFF)


def _filtered(raw, bpp, adaptive):
    """PNG scanlines (filter byte + filtered row) for an (h, w*bpp) uint8 array.

    All five filters are computed from the *unfiltered* neighbours, so the whole image is
    vectorised; each row keeps the filter with the smallest sum of |signed residual|.
    """
    h, n = raw.shape
    out = np.empty((h, n + 1), np.uint8)
    if not adaptive:
        out[:, 0] = 0
        out[:, 1:] = raw
        return out
    a = raw.astype(np.int16)
    left = np.zeros_like(a)
    left[:, bpp:] = a[:, :-bpp]
    up = np.zeros_like(a)
    up[1:] = a[:-1]
    ul = np.zeros_like(a)
    ul[1:, bpp:] = a[:-1, :-bpp]
    p = left + up - ul
    pa, pb, pc = np.abs(p - left), np.abs(p - up), np.abs(p - ul)
    paeth = np.where((pa <= pb) & (pa <= pc), left, np.where(pb <= pc, up, ul))
    cands = np.stack([a, a - left, a - up, a - ((left + up) >> 1), a - paeth]) & 0xFF
    cost = np.where(cands > 127, 256 - cands, cands).sum(axis=2)
    best = cost.argmin(axis=0)
    out[:, 0] = best
    out[:, 1:] = cands[best, np.arange(h)]
    return out


def encode_png(raw, width, height, color_type, bpp, plte=None, trns=None):
    best = None
    for adaptive in (True, False):
        lines = _filtered(raw, bpp, adaptive).tobytes()
        for strategy in (zlib.Z_DEFAULT_STRATEGY, zlib.Z_FILTERED):
            co = zlib.compressobj(9, zlib.DEFLATED, 15, 9, strategy)
            data = co.compress(lines) + co.flush()
            if best is None or len(data) < len(best):
                best = data
    ihdr = struct.pack(">IIBBBBB", width, height, 8, color_type, 0, 0, 0)
    out = b"\x89PNG\r\n\x1a\n" + _chunk(b"IHDR", ihdr)
    if plte is not None:
        out += _chunk(b"PLTE", plte)
    if trns is not None:
        out += _chunk(b"tRNS", trns)
    return out + _chunk(b"IDAT", best) + _chunk(b"IEND", b"")


def png_bytes_rgba(img):
    h, w, c = img.shape
    if c == 3:
        return encode_png(img.reshape(h, w * 3), w, h, 2, 3)
    return encode_png(img.reshape(h, w * 4), w, h, 6, 4)


def png_bytes_indexed(idx, pal):
    h, w = idx.shape
    alphas = pal[:, 3]
    last_partial = int(np.nonzero(alphas < 255)[0].max()) + 1 if (alphas < 255).any() else 0
    plte = pal[:, :3].astype(np.uint8).tobytes()
    trns = alphas[:last_partial].astype(np.uint8).tobytes() if last_partial else None
    return encode_png(idx.astype(np.uint8), w, h, 3, 1, plte=plte, trns=trns)


def clean_alpha(img, floor=3):
    """Snap near-zero coverage to exactly 0 and zero the colour of transparent pixels."""
    img = img.copy()
    a = img[..., 3]
    a[a < floor] = 0
    img[a == 0, :3] = 0
    return img


def _nearest(x, c, chunk=16384):
    out = np.empty(len(x), np.int32)
    cc = (c * c).sum(1)
    for s in range(0, len(x), chunk):
        blk = x[s:s + chunk]
        out[s:s + chunk] = (cc[None, :] - 2.0 * blk @ c.T).argmin(1)
    return out


def _median_cut(x, wts, k):
    boxes = [np.arange(len(x))]

    def sse(b):
        if len(b) < 2:
            return -1.0
        ww = wts[b][:, None]
        mu = (x[b] * ww).sum(0) / ww.sum()
        return float(((x[b] - mu) ** 2 * ww).sum())

    scores = [sse(boxes[0])]
    while len(boxes) < k:
        i = int(np.argmax(scores))
        if scores[i] <= 0:
            break
        b = boxes.pop(i)
        scores.pop(i)
        ww = wts[b]
        mu = (x[b] * ww[:, None]).sum(0) / ww.sum()
        axis = int((((x[b] - mu) ** 2) * ww[:, None]).sum(0).argmax())
        order = np.argsort(x[b, axis], kind="stable")
        cum = np.cumsum(ww[order])
        cut = int(np.clip(np.searchsorted(cum, cum[-1] / 2.0), 1, len(b) - 1))
        for part in (b[order[:cut]], b[order[cut:]]):
            boxes.append(part)
            scores.append(sse(part))
    return np.array([(x[b] * wts[b][:, None]).sum(0) / wts[b].sum() for b in boxes], np.float64)


def _kmeans_palette(feat, counts, k, iters=10):
    """Weighted k-means over unique colours; returns (centres, assignment)."""
    if len(feat) <= k:
        return feat.astype(np.float64), np.arange(len(feat), dtype=np.int32)
    cen = _median_cut(feat, counts, k)
    for _ in range(iters):
        asg = _nearest(feat, cen)
        w = np.bincount(asg, weights=counts, minlength=len(cen))
        sums = np.zeros_like(cen)
        np.add.at(sums, asg, feat * counts[:, None])
        live = w > 0
        cen[live] = sums[live] / w[live, None]
    return cen, _nearest(feat, cen)


def quantize_rgba(img, colors=256, iters=10):
    """Palette-quantise straight-alpha RGBA.  Index 0 = fully transparent.

    Opaque (a == 255) and edge (0 < a < 255) pixels get separate palettes so opaque
    interiors can never pick up a fractional alpha.  Edge pixels are clustered in
    premultiplied RGBA (their visible error against any background).
    """
    h, w, _ = img.shape
    flat = img.reshape(-1, 4)
    a = flat[:, 3]
    idx = np.zeros(h * w, np.uint8)
    groups = {"edge": (a > 0) & (a < 255), "opaque": a == 255}
    n_edge, n_opq = int(groups["edge"].sum()), int(groups["opaque"].sum())
    budget = colors - 1
    k_edge = 0
    if n_edge:
        k_edge = int(round(budget * math.sqrt(n_edge) / (math.sqrt(n_edge) + math.sqrt(max(n_opq, 1)))))
        k_edge = max(16, min(96, k_edge))
    k_opq = budget - k_edge
    weights = np.array([0.95, 1.15, 0.75, 1.6])
    palette = [np.array([0, 0, 0, 0], np.float64)]
    for name, k in (("edge", k_edge), ("opaque", k_opq)):
        mask = groups[name]
        if not mask.any() or k <= 0:
            continue
        px = np.ascontiguousarray(flat[mask])
        keys = px.view(np.uint32).ravel()
        uniq, inv, counts = np.unique(keys, return_inverse=True, return_counts=True)
        ucol = uniq.view(np.uint8).reshape(-1, 4).astype(np.float64)
        al = ucol[:, 3:4] / 255.0
        feat = np.concatenate([ucol[:, :3] * al, ucol[:, 3:4]], axis=1) * weights
        if name == "opaque":
            feat = feat[:, :3]
        cen, asg = _kmeans_palette(feat, counts.astype(np.float64), k, iters)
        if name == "opaque":
            cen = np.concatenate([cen / weights[:3], np.full((len(cen), 1), 255.0)], axis=1)
        else:
            cen = cen / weights
            alp = np.clip(cen[:, 3], 1, 254)
            cen = np.concatenate([np.clip(cen[:, :3] * 255.0 / alp[:, None], 0, 255), alp[:, None]], axis=1)
        base = len(palette)
        palette.extend(list(cen))
        idx[mask] = (asg[inv.ravel()] + base).astype(np.uint8)
    pal = np.clip(np.round(np.array(palette)), 0, 255).astype(np.uint8)
    return idx.reshape(h, w), pal


def save_png_rgba(path, img):
    data = png_bytes_rgba(img)
    with open(path, "wb") as fh:
        fh.write(data)
    return len(data)


def load_png_rgba(path):
    """Read any PNG Blender can open as straight-alpha uint8 RGBA, top row first."""
    img = bpy.data.images.load(path, check_existing=False)
    try:
        w, h = img.size
        buf = np.empty(w * h * 4, np.float32)
        img.pixels.foreach_get(buf)
    finally:
        bpy.data.images.remove(img)
    return np.round(buf.reshape(h, w, 4)[::-1] * 255.0).astype(np.uint8)


def composite_over(bg, fg, x0, y0):
    """Alpha-blend straight-alpha RGBA ``fg`` onto RGB ``bg`` (in place) at (x0, y0)."""
    h, w = fg.shape[:2]
    a = fg[..., 3:4].astype(np.float32) / 255.0
    region = bg[y0:y0 + h, x0:x0 + w].astype(np.float32)
    bg[y0:y0 + h, x0:x0 + w] = np.round(region * (1 - a) + fg[..., :3].astype(np.float32) * a).astype(np.uint8)



# =====================================================================================
# Hull design space: image pixels -> world (orthographic camera pitched down by PITCH)
# =====================================================================================
PIX = 0.01                      # world units per image pixel
PITCH = math.radians(8.0)       # camera looks down this much: tops of ledges read as floors
SIN_P, COS_P = math.sin(PITCH), math.cos(PITCH)


def X(u):
    return (u - HULL_W / 2.0) * PIX


def Z(v, y=0.0):
    """World z of the point at depth ``y`` that projects to image row ``v``."""
    return ((HULL_H / 2.0 - v) * PIX - y * SIN_P) / COS_P


def P(u, v, y):
    return Vector((X(u), y, Z(v, y)))


CX = 430                        # fin-cluster centre (u); the left wing sweeps further out

# --- central fluted fin-towers ---------------------------------------------------------
# name, u0, u1, v_top, v_bottom, front y, depth, flutes, crown, foot
# Narrow open slits between them; tops and feet deliberately staggered (jagged skyline).
FINS = [
    ("F1", 283, 309, 44, 452, 0.10, 0.34, 2, "blade_l", "slant_r"),
    ("F2", 333, 365, 22, 498, 0.00, 0.40, 2, "dome", "point"),
    ("F3", 387, 417, 36, 466, 0.06, 0.38, 2, "notch", "step"),
    ("F4", 443, 475, 12, 512, -0.02, 0.42, 3, "spire", "point"),
    ("F5", 497, 527, 28, 480, 0.04, 0.40, 2, "step", "slant_l"),
    ("F6", 551, 577, 50, 444, 0.12, 0.34, 2, "blade_r", "point"),
]
FIN_COLLARS = (40, 176, 326, 430, 470)      # collar bands where a fin spans them
# thin needle antennae carrying the skyline / keel further: fin, end v
FIN_NEEDLES = [("F3", 10), ("F5", 4), ("F1", 478), ("F6", 472), ("F3", 494), ("F2", 6)]

# --- docking deck (Rocky's roof) -----------------------------------------------------------
DECK_TOP = 64                   # front top edge of the deck
DECK = [(264, 64), (596, 64), (622, 70), (600, 76), (260, 76), (236, 70)]
DECK_SLAB = [(264, 64), (596, 64), (604, 67), (256, 67)]       # dark stone walking surface
DECK_Y = (-0.36, 0.30)
DECK_WALK_BACK_Y = 0.0          # the fins' front plane: Rocky's feet stay in front of it

# --- the central docking hub (UI field) ----------------------------------------------------
# A pointed-hexagon docking pod: thin bronze rim around an obsidian lozenge of the same shape
# (no rectangular bezel).  The text field (hub_rect) is the rectangle inscribed in the visible
# obsidian, inset by HUB_RECT_INSET (horizontal, vertical) pixels.
HUB_OUTER = [(272, 181), (588, 181), (626, 250.5), (588, 320), (272, 320), (234, 250.5)]
HUB_RIM = 8.0                   # bronze rim width (the obsidian opening is the outline inset by this)
HUB_RECT_INSET = (12, 8)
HUB_FRAME_Y = (-0.46, 0.22)
HUB_FACE_Y = -0.36

# --- hexagonal Xenonite trophy pods (flat-top hexagons) ------------------------------------
POD_R_IN = 36.0                 # dark obsidian alcove (circumradius)
POD_R_XENO = 40.0               # faceted teal crystal rim
POD_R_OUT = 44.0                # bronze collar
POD_FRONT_Y = -0.30             # collar front face
POD_GLASS_Y = -0.12             # recessed alcove face
# TrophyId::ALL order: upper-left, upper-centre, upper-right, lower-left, lower-centre, lower-right
PODS = [(320, 132), (430, 124), (540, 138),
        (322, 370), (430, 382), (538, 364)]

# --- window controls on a strut under the deck's right tip ---------------------------------
CTRL_BRACKET = [(590, 76), (632, 76), (648, 88), (644, 106), (632, 114), (598, 114), (588, 102)]
CTRL_R = 10.0
CTRL_MIN = (604, 95)
CTRL_CLOSE = (630, 95)
CTRL_Y = -0.42

# --- filament wings ------------------------------------------------------------------------
# Left: a long brush of filaments that splits into ragged prongs, each tapering to a needle
# point.  t = 0 at the root (behind F1), 1 at the farthest tip.  Band edges (top, bottom)
# are given at t = 0 and t = 1; prongs are (s centre, s half-width, length in t) with s the
# relative height inside the band (0 = top edge).  Strands outside every prong stop near
# ``base``.
LEFT_WINGS = [
    dict(name="LU", root=300, tip=6, top=(70, 90), bot=(196, 178), base=0.5, n=150, seed=11, converge=0.55,
         prongs=[(0.10, 0.16, 0.74), (0.36, 0.18, 1.0), (0.62, 0.14, 0.83), (0.86, 0.16, 0.92)]),
    dict(name="LL", root=300, tip=12, top=(322, 340), bot=(452, 432), base=0.46, n=148, seed=12, converge=0.6,
         prongs=[(0.16, 0.22, 0.94), (0.50, 0.16, 0.70), (0.82, 0.20, 1.0)]),
]
# Right: jagged stepped struts.  The top and bottom edges step in at different places:
# (outer u of the step, edge v).  Needles run on past the last steps to ``tip``.
RIGHT_WINGS = [
    dict(name="RU", root=560, top=[(612, 72), (664, 86), (720, 100), (774, 114)],
         bot=[(640, 196), (696, 184), (748, 170), (794, 158)], tip=812, n=130, seed=21, ladder=(592, 600, 118, 196)),
    dict(name="RL", root=560, top=[(628, 322), (686, 334), (738, 348), (788, 360)],
         bot=[(610, 452), (662, 440), (720, 428), (770, 414)], tip=806, n=125, seed=22),
]
STRAND_THROUGH = 0.16           # share of strands that start deep inside the core (cross the slits)

# --- gate regions --------------------------------------------------------------------------
CORNER = 120
CHANNELS = {"left_channel": (0, 226, 200, 318), "right_channel": (650, 820, 200, 318)}   # u0, u1, v0, v1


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
    """Accumulates polygons (with per-face material index, smooth flag and a 'var' value)."""

    def __init__(self):
        self.v, self.f, self.mat, self.var, self.smooth = [], [], [], [], []

    def add(self, verts, faces, mat=0, var=0.0, smooth=False, xform=None):
        base = len(self.v)
        for p in verts:
            p = Vector(p)
            self.v.append(tuple(xform @ p) if xform is not None else tuple(p))
        for i, f in enumerate(faces):
            self.f.append(tuple(base + k for k in f))
            self.mat.append(mat)
            self.var.append(var)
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

    def build(self, name, mats, bevel=None, bevel_seg=2, bevel_angle=40.0, parent=None, origin=None):
        """``origin``: put the object's origin there (vertices stay where they are in the world),
        so Object texture coordinates are centred on it (radial pod glass)."""
        me = bpy.data.meshes.new(name)
        verts = self.v if origin is None else [tuple(Vector(p) - Vector(origin)) for p in self.v]
        me.from_pydata(verts, [], self.f)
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
        att = me.attributes.new("var", "FLOAT", "FACE")
        att.data.foreach_set("value", self.var)
        if any(self.smooth):
            me.set_sharp_from_angle(angle=math.radians(32.0))
        me.update()
        ob = bpy.data.objects.new(name, me)
        if origin is not None:
            ob.location = Vector(origin)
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
# Materials
# =====================================================================================
def new_mat(name):
    m = bpy.data.materials.new(name)
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        if hasattr(m, "use_nodes"):
            m.use_nodes = True
    nt = m.node_tree
    for n in list(nt.nodes):
        nt.nodes.remove(n)
    out = nt.nodes.new("ShaderNodeOutputMaterial")
    return m, nt, out


def _set(nt, sock, val):
    if val is None:
        return
    if isinstance(val, bpy.types.NodeSocket):
        nt.links.new(val, sock)
        return
    if sock.type == "RGBA" and len(val) == 3:
        val = (*val, 1.0)
    sock.default_value = val


def node(nt, kind, inputs=None, **props):
    n = nt.nodes.new(kind)
    for k, v in props.items():
        setattr(n, k, v)
    for k, v in (inputs or {}).items():
        _set(nt, n.inputs[k], v)
    return n


def mix_col(nt, fac, a, b):
    n = nt.nodes.new("ShaderNodeMix")
    n.data_type = "RGBA"
    n.clamp_factor = True
    _set(nt, n.inputs[0], fac)
    _set(nt, n.inputs[6], a)
    _set(nt, n.inputs[7], b)
    return n.outputs[2]


def math_op(nt, op, a, b=None, clamp=False):
    n = nt.nodes.new("ShaderNodeMath")
    n.operation = op
    n.use_clamp = clamp
    _set(nt, n.inputs[0], a)
    if b is not None:
        _set(nt, n.inputs[1], b)
    return n.outputs[0]


def maprange(nt, val, fmin, fmax, tmin, tmax):
    n = nt.nodes.new("ShaderNodeMapRange")
    _set(nt, n.inputs[0], val)
    for i, v in zip((1, 2, 3, 4), (fmin, fmax, tmin, tmax)):
        _set(nt, n.inputs[i], v)
    return n.outputs[0]


def obj_coord(nt):
    return node(nt, "ShaderNodeTexCoord").outputs["Object"]


def vscale(nt, vec, s):
    return node(nt, "ShaderNodeVectorMath", {0: vec, 1: s}, operation="MULTIPLY").outputs[0]


def principled(nt, **kw):
    names = {"base": "Base Color", "metal": "Metallic", "rough": "Roughness", "ior": "IOR",
             "normal": "Normal", "spec": "Specular IOR Level", "trans": "Transmission Weight",
             "coat": "Coat Weight", "coat_rough": "Coat Roughness", "emit": "Emission Color",
             "emit_str": "Emission Strength", "aniso": "Anisotropic", "alpha": "Alpha"}
    return node(nt, "ShaderNodeBsdfPrincipled", {names[k]: v for k, v in kw.items()})


def finish(nt, out, shader_socket):
    nt.links.new(shader_socket, out.inputs["Surface"])


def mat_bronze(name, bright, dark, gold, verd, rough_lo=0.24, rough_hi=0.5, streak=0.55, verd_amt=0.6,
               hammer=0.35, tex_scale=1.0, bump=0.35):
    """Hammered, streaked, tarnished bronze with verdigris pooling in occluded crevices."""
    m, nt, out = new_mat(name)
    tc = vscale(nt, obj_coord(nt), (tex_scale,) * 3)
    big = node(nt, "ShaderNodeTexNoise", {"Vector": tc, "Scale": 3.0, "Detail": 4.0, "Roughness": 0.55})
    stc = vscale(nt, tc, (2.5, 2.5, 0.12))
    stk = node(nt, "ShaderNodeTexNoise", {"Vector": stc, "Scale": 22.0, "Detail": 8.0, "Roughness": 0.62})
    vor = node(nt, "ShaderNodeTexVoronoi", {"Vector": tc, "Scale": 16.0})
    col = mix_col(nt, maprange(nt, big.outputs["Factor"], 0.3, 0.7, 0.0, 0.85), bright, dark)
    col = mix_col(nt, maprange(nt, stk.outputs["Factor"], 0.55, 0.75, 0.0, streak * 0.35), col, gold)
    rough = maprange(nt, stk.outputs["Factor"], 0.3, 0.72, rough_hi, rough_lo)
    h = math_op(nt, "ADD", math_op(nt, "MULTIPLY", vor.outputs["Distance"], hammer),
                math_op(nt, "MULTIPLY", stk.outputs["Factor"], 0.6))
    bmp = node(nt, "ShaderNodeBump", {"Strength": bump, "Distance": 0.01, "Height": h})
    metal = principled(nt, base=col, metal=1.0, rough=rough, normal=bmp.outputs["Normal"])
    ao = node(nt, "ShaderNodeAmbientOcclusion", {"Distance": 0.07}, samples=8)
    crev = math_op(nt, "SUBTRACT", 1.0, ao.outputs["AO"])
    vn = node(nt, "ShaderNodeTexNoise", {"Vector": tc, "Scale": 11.0, "Detail": 3.0})
    mask = math_op(nt, "MULTIPLY", crev, maprange(nt, vn.outputs["Factor"], 0.38, 0.62, 0.0, verd_amt * 3.0),
                   clamp=True)
    vbsdf = principled(nt, base=verd, metal=0.0, rough=0.85, normal=bmp.outputs["Normal"])
    mix = node(nt, "ShaderNodeMixShader", {0: mask, 1: metal.outputs[0], 2: vbsdf.outputs[0]})
    finish(nt, out, mix.outputs[0])
    return m


def mat_stone(name, c0, c1, rough=0.78, bump=0.3, scale=5.0, fine=70.0, spec=0.35, streak=0.0, gold=None):
    """Weathered dark carved stone (optionally with faint golden vertical striations)."""
    m, nt, out = new_mat(name)
    tc = obj_coord(nt)
    n1 = node(nt, "ShaderNodeTexNoise", {"Vector": tc, "Scale": scale, "Detail": 5.0, "Roughness": 0.6})
    n2 = node(nt, "ShaderNodeTexNoise", {"Vector": tc, "Scale": fine, "Detail": 6.0, "Roughness": 0.7})
    col = mix_col(nt, maprange(nt, n1.outputs["Factor"], 0.3, 0.7, 0.0, 1.0), c0, c1)
    h = n2.outputs["Factor"]
    if streak > 0 and gold is not None:
        stc = vscale(nt, tc, (3.0, 3.0, 0.1))
        stk = node(nt, "ShaderNodeTexNoise", {"Vector": stc, "Scale": 26.0, "Detail": 6.0, "Roughness": 0.6})
        col = mix_col(nt, maprange(nt, stk.outputs["Factor"], 0.55, 0.72, 0.0, streak), col, gold)
        h = math_op(nt, "ADD", h, stk.outputs["Factor"])
    bmp = node(nt, "ShaderNodeBump", {"Strength": bump, "Distance": 0.01, "Height": h})
    bsdf = principled(nt, base=col, metal=0.0, rough=rough, spec=spec, normal=bmp.outputs["Normal"])
    finish(nt, out, bsdf.outputs[0])
    return m


def mat_obsidian(name, top, bottom, ztop, zbot, xleft, xright, sheen=0.22):
    """Dark Xenonite glass for the UI bay: purely self-lit so no light or shadow can mottle it.

    A faint vertical gradient plus a soft diagonal sheen (a fixed band, not a reflection)
    give it a glassy read while staying smooth, noise-free and uniform enough for text.
    """
    m, nt, out = new_mat(name)
    tc = obj_coord(nt)
    sep = node(nt, "ShaderNodeSeparateXYZ", {0: tc})
    t = maprange(nt, sep.outputs["Z"], zbot, ztop, 0.0, 1.0)
    emit = mix_col(nt, t, bottom, top)
    xs = maprange(nt, sep.outputs["X"], xleft, xright, 0.0, 1.0)
    diag = math_op(nt, "SUBTRACT", math_op(nt, "MULTIPLY", xs, 0.8), math_op(nt, "MULTIPLY", t, 0.55))
    band = math_op(nt, "EXPONENT", math_op(nt, "MULTIPLY", math_op(nt, "POWER", math_op(
        nt, "SUBTRACT", diag, -0.12), 2.0), -14.0))
    gain = math_op(nt, "ADD", 1.0, math_op(nt, "MULTIPLY", band, sheen))
    scaled = node(nt, "ShaderNodeMix")
    scaled.data_type = "RGBA"
    scaled.blend_type = "MULTIPLY"
    _set(nt, scaled.inputs[0], 1.0)
    _set(nt, scaled.inputs[6], emit)
    comb = node(nt, "ShaderNodeCombineXYZ", {0: gain, 1: gain, 2: gain})
    _set(nt, scaled.inputs[7], comb.outputs[0])
    em = node(nt, "ShaderNodeEmission", {"Color": scaled.outputs[2], "Strength": 1.0})
    finish(nt, out, em.outputs[0])
    return m


def mat_emit(name, base, emit, strength, rough=0.3, metal=0.0):
    m, nt, out = new_mat(name)
    bsdf = principled(nt, base=base, metal=metal, rough=rough, emit=emit, emit_str=strength)
    finish(nt, out, bsdf.outputs[0])
    return m


def mat_filament(name, base, emit, lo, hi, rough=0.3):
    """Golden filament whose glow varies per strand via the 'var' face attribute."""
    m, nt, out = new_mat(name)
    attr = node(nt, "ShaderNodeAttribute", attribute_name="var")
    strength = maprange(nt, attr.outputs["Fac"], 0.0, 1.0, lo, hi)
    col = mix_col(nt, attr.outputs["Fac"], base, (min(1, base[0] * 1.25), min(1, base[1] * 1.2), base[2]))
    bsdf = principled(nt, base=col, metal=1.0, rough=rough, emit=emit, emit_str=strength)
    finish(nt, out, bsdf.outputs[0])
    return m


def mat_crystal(name, base, emit, emit_str, trans=0.7, rough=0.08, ior=1.55):
    m, nt, out = new_mat(name)
    bsdf = principled(nt, base=base, metal=0.0, rough=rough, ior=ior, trans=trans, emit=emit, emit_str=emit_str)
    finish(nt, out, bsdf.outputs[0])
    return m


def mat_glass(name, tint, rough=0.03, ior=1.47, glow=None, glow_mix=0.0):
    m, nt, out = new_mat(name)
    bsdf = principled(nt, base=tint, metal=0.0, rough=rough, ior=ior, trans=1.0)
    if glow is not None and glow_mix > 0:
        em = node(nt, "ShaderNodeEmission", {"Color": glow, "Strength": 1.0})
        mix = node(nt, "ShaderNodeMixShader", {0: glow_mix, 1: bsdf.outputs[0], 2: em.outputs[0]})
        finish(nt, out, mix.outputs[0])
    else:
        finish(nt, out, bsdf.outputs[0])
    return m


def mat_plain(name, base, rough=0.4, metal=0.0, coat=0.0, spec=0.5, emit=None, emit_str=0.0, brushed=0.0):
    m, nt, out = new_mat(name)
    kw = dict(base=base, rough=rough, metal=metal, coat=coat, spec=spec)
    if emit is not None:
        kw.update(emit=emit, emit_str=emit_str)
    if brushed > 0:
        stc = vscale(nt, obj_coord(nt), (40.0, 1.0, 1.0))
        n = node(nt, "ShaderNodeTexNoise", {"Vector": stc, "Scale": 6.0, "Detail": 6.0})
        bmp = node(nt, "ShaderNodeBump", {"Strength": brushed, "Distance": 0.01, "Height": n.outputs["Factor"]})
        kw["normal"] = bmp.outputs["Normal"]
    bsdf = principled(nt, **kw)
    finish(nt, out, bsdf.outputs[0])
    return m


# =====================================================================================
# Scene / render plumbing
# =====================================================================================
def reset_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)
    return bpy.context.scene


def clear_objects():
    for ob in list(bpy.data.objects):
        bpy.data.objects.remove(ob, do_unlink=True)
    for coll in (bpy.data.meshes, bpy.data.lights, bpy.data.cameras):
        for blk in list(coll):
            if blk.users == 0:
                coll.remove(blk)


def setup_device(sc, want):
    if want != "cpu":
        try:
            prefs = bpy.context.preferences.addons["cycles"].preferences
        except KeyError:
            prefs = None
        for dt in ("OPTIX", "CUDA", "HIP", "METAL", "ONEAPI"):
            if prefs is None:
                break
            try:
                prefs.compute_device_type = dt
            except TypeError:
                continue
            prefs.get_devices()
            if any(d.type == dt for d in prefs.devices):
                for d in prefs.devices:
                    d.use = d.type == dt
                sc.cycles.device = "GPU"
                return dt
    sc.cycles.device = "CPU"
    return "CPU"


def setup_render(sc, samples, filter_width=1.2, denoise=True, exposure=0.0,
                 look=("AgX - Punchy", "Punchy", "AgX - Medium High Contrast", "Medium High Contrast")):
    sc.render.engine = "CYCLES"
    c = sc.cycles
    c.samples = samples
    c.use_adaptive_sampling = False     # fixed sample count: repeatable renders on the GPU too
    c.seed = 0
    c.max_bounces = 12
    c.diffuse_bounces = 3
    c.glossy_bounces = 4
    c.transmission_bounces = 12
    c.transparent_max_bounces = 8
    c.volume_bounces = 0
    c.sample_clamp_indirect = 6.0
    c.blur_glossy = 0.6
    c.pixel_filter_type = "BLACKMAN_HARRIS"
    c.filter_width = filter_width
    c.use_denoising = denoise
    if denoise:
        for attr, val in (("denoiser", "OPENIMAGEDENOISE"), ("denoising_input_passes", "RGB_ALBEDO_NORMAL"),
                          ("denoising_prefilter", "ACCURATE"), ("denoising_use_gpu", True)):
            try:
                setattr(c, attr, val)
            except (TypeError, AttributeError):
                pass
    c.film_transparent_glass = False
    sc.render.film_transparent = True
    sc.render.resolution_percentage = 100
    sc.render.pixel_aspect_x = sc.render.pixel_aspect_y = 1.0
    st = sc.render.image_settings
    st.file_format = "PNG"
    st.color_mode = "RGBA"
    st.color_depth = "8"
    st.compression = 0
    sc.render.use_file_extension = False
    vs = sc.view_settings
    for vt in ("AgX", "Filmic", "Standard"):
        try:
            vs.view_transform = vt
            break
        except TypeError:
            continue
    for lk in look:
        try:
            vs.look = lk
            break
        except TypeError:
            continue
    vs.exposure = exposure
    vs.gamma = 1.0
    print(f"  colour: view={vs.view_transform} look={vs.look} exposure={exposure}")


def calibrate_emission(sc, tmp, targets):
    """Emission strengths that land on the given 8-bit display greys after the view transform.

    Renders a tiny self-lit plane at a ladder of strengths (no lights, so the result is
    exactly the colour pipeline) and interpolates in log space.
    """
    clear_objects()
    sc.world = None
    m, nt, out = new_mat("calib")
    em = node(nt, "ShaderNodeEmission", {"Color": (1, 1, 1), "Strength": 1.0})
    finish(nt, out, em.outputs[0])
    mb = MB()
    mb.add([(-1, 0, -1), (1, 0, -1), (1, 0, 1), (-1, 0, 1)], [(0, 1, 2, 3)])
    mb.build("calib_plane", [m])
    cd = bpy.data.cameras.new("CalibCam")
    cd.type = "ORTHO"
    cd.ortho_scale = 1.0
    cam = bpy.data.objects.new("CalibCam", cd)
    cam.location = (0, -5, 0)
    cam.rotation_euler = (math.pi / 2, 0, 0)
    sc.collection.objects.link(cam)
    sc.camera = cam
    keep = (sc.cycles.samples, sc.cycles.use_denoising)
    sc.cycles.samples, sc.cycles.use_denoising = 1, False
    levels = [0.0015 * 1.6 ** k for k in range(12)]
    disp = []
    for lv in levels:
        em.inputs["Strength"].default_value = lv
        img = render_to_array(sc, 8, 8, os.path.join(tmp, "calib.png"), quiet=True)
        disp.append(float(img[..., :3].mean()))
    sc.cycles.samples, sc.cycles.use_denoising = keep
    clear_objects()
    out = []
    for t in targets:
        k = next((i for i in range(1, len(disp)) if disp[i] >= t), len(disp) - 1)
        d0, d1 = disp[k - 1], disp[k]
        f = 0.0 if d1 == d0 else (t - d0) / (d1 - d0)
        out.append(math.exp(math.log(levels[k - 1]) + f * (math.log(levels[k]) - math.log(levels[k - 1]))))
    print("  emission calibration:", ", ".join(f"{t}->{v:.5f}" for t, v in zip(targets, out)))
    return out


def render_to_array(sc, w, h, path, quiet=False):
    sc.render.resolution_x = w
    sc.render.resolution_y = h
    sc.render.filepath = path
    t0 = time.time()
    bpy.ops.render.render(write_still=True)
    if not quiet:
        print(f"  rendered {w}x{h} in {time.time() - t0:.1f}s -> {path}")
    return load_png_rgba(path)


def area_light(name, loc, target, energy, size, color, size_y=None):
    ld = bpy.data.lights.new(name, "AREA")
    ld.energy = energy
    ld.color = color
    if size_y is None:
        ld.shape = "DISK"
        ld.size = size
    else:
        ld.shape = "RECTANGLE"
        ld.size = size
        ld.size_y = size_y
    ob = bpy.data.objects.new(name, ld)
    ob.location = loc
    ob.rotation_euler = (Vector(target) - Vector(loc)).to_track_quat("-Z", "Y").to_euler()
    bpy.context.scene.collection.objects.link(ob)
    return ob


def gradient_world(sc, name, below, above, strength=1.0, band=None, boxes=()):
    """World lit by a direction gradient plus rectangular 'softboxes' (direction ranges).

    The world is invisible (film is transparent) but metals mirror it, so the softboxes
    are what draw the bright/dark stripes down fluted bronze.  ``boxes`` entries are
    ``(rgb, (xmin, xmax), (ymin, ymax), (zmin, zmax))`` over the unit view direction.
    """
    w = bpy.data.worlds.new(name)
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        if hasattr(w, "use_nodes"):
            w.use_nodes = True
    nt = w.node_tree
    for n in list(nt.nodes):
        nt.nodes.remove(n)
    out = nt.nodes.new("ShaderNodeOutputWorld")
    tc = node(nt, "ShaderNodeTexCoord").outputs["Generated"]
    sep = node(nt, "ShaderNodeSeparateXYZ", {0: tc})
    col = mix_col(nt, maprange(nt, sep.outputs["Z"], -0.6, 0.8, 0.0, 1.0), below, above)
    if band is not None:
        bcol, zlo, zhi, ymax = band
        inz = math_op(nt, "MULTIPLY", math_op(nt, "GREATER_THAN", sep.outputs["Z"], zlo),
                      math_op(nt, "LESS_THAN", sep.outputs["Z"], zhi))
        front = math_op(nt, "LESS_THAN", sep.outputs["Y"], ymax)
        col = mix_col(nt, math_op(nt, "MULTIPLY", inz, front), col, bcol)
    for rgb, *ranges in boxes:
        inside = None
        for axis, (lo, hi) in zip("XYZ", ranges):
            term = math_op(nt, "MULTIPLY", math_op(nt, "GREATER_THAN", sep.outputs[axis], lo),
                           math_op(nt, "LESS_THAN", sep.outputs[axis], hi))
            inside = term if inside is None else math_op(nt, "MULTIPLY", inside, term)
        add = node(nt, "ShaderNodeMix")
        add.data_type = "RGBA"
        add.blend_type = "ADD"
        _set(nt, add.inputs[0], inside)
        _set(nt, add.inputs[6], col)
        _set(nt, add.inputs[7], rgb)
        col = add.outputs[2]
    bg = node(nt, "ShaderNodeBackground", {"Color": col, "Strength": strength})
    nt.links.new(bg.outputs[0], out.inputs["Surface"])
    sc.world = w




# =====================================================================================
# The Blip-A hull
# =====================================================================================
HUB_TOP_GREY, HUB_BOTTOM_GREY = 17.0, 11.0          # display values of the hub glass
POD_CORE_GREY, POD_EDGE_GREY = 9.0, 46.0            # pod alcove: dark centre, teal glow at the rim
HUB_TINT = (0.96, 0.95, 1.10)                       # cool obsidian
POD_CORE_TINT = (0.85, 1.00, 1.02)                  # teal-black
POD_EDGE_TINT = (0.30, 1.30, 1.00)                  # verdigris-teal glow pooling at the crystal rim


def mat_pod_glass(name, core, edge, r_in):
    """Self-lit dark alcove (purely emissive, so no light can mottle it) whose colour ramps from
    a near-black core to a soft teal glow at the crystal rim.  Radial in object space: build
    the mesh with its origin at the alcove centre."""
    m, nt, out = new_mat(name)
    sep = node(nt, "ShaderNodeSeparateXYZ", {0: obj_coord(nt)})
    r2 = math_op(nt, "ADD", math_op(nt, "MULTIPLY", sep.outputs["X"], sep.outputs["X"]),
                 math_op(nt, "MULTIPLY", sep.outputs["Z"], sep.outputs["Z"]))
    t = maprange(nt, math_op(nt, "SQRT", r2), r_in * 0.66, r_in * 1.0, 0.0, 1.0)
    col = mix_col(nt, math_op(nt, "POWER", t, 2.2), core, edge)
    em = node(nt, "ShaderNodeEmission", {"Color": col, "Strength": 1.0})
    finish(nt, out, em.outputs[0])
    return m


def hull_materials(emit):
    hub_top, hub_bot, pod_core, pod_edge = emit
    gold = (0.80, 0.55, 0.20)
    verd = (0.05, 0.25, 0.18)
    hub_u = [u for u, _ in HUB_OUTER]
    hub_v = [v for _, v in HUB_OUTER]
    core = tuple(pod_core * t for t in POD_CORE_TINT)
    edge = tuple(pod_edge * t for t in POD_EDGE_TINT)
    return {
        "rib": mat_bronze("rib_bronze", (0.60, 0.42, 0.19), (0.22, 0.14, 0.055), gold, verd,
                          rough_lo=0.17, rough_hi=0.3, streak=0.08, verd_amt=0.22, hammer=0.45, bump=0.1),
        "frame": mat_bronze("frame_bronze", (0.48, 0.32, 0.13), (0.19, 0.115, 0.045), gold, verd,
                            rough_lo=0.16, rough_hi=0.32, streak=0.15, verd_amt=0.12, bump=0.12),
        "trim": mat_bronze("trim_bronze", (0.70, 0.47, 0.18), (0.32, 0.19, 0.07), (0.95, 0.70, 0.30), verd,
                           rough_lo=0.16, rough_hi=0.32, streak=0.5, verd_amt=0.05, bump=0.2),
        "strand": mat_bronze("strand_bronze", (0.34, 0.21, 0.08), (0.10, 0.06, 0.025), (0.80, 0.55, 0.20),
                             verd, rough_lo=0.26, rough_hi=0.5, streak=1.0, verd_amt=0.10, hammer=0.1, bump=0.8),
        "stone": mat_stone("deck_stone", (0.030, 0.026, 0.022), (0.080, 0.060, 0.042), rough=0.7,
                           streak=0.35, gold=(0.45, 0.30, 0.12)),
        "dark": mat_stone("latch_stone", (0.016, 0.015, 0.014), (0.03, 0.026, 0.022), rough=0.55,
                          bump=0.08, scale=3.0, spec=0.3),
        "hub_glass": mat_obsidian("hub_obsidian", tuple(hub_top * t for t in HUB_TINT),
                                  tuple(hub_bot * t for t in HUB_TINT),
                                  Z(min(hub_v) + HUB_RIM, HUB_FACE_Y), Z(max(hub_v) - HUB_RIM, HUB_FACE_Y),
                                  X(min(hub_u)), X(max(hub_u))),
        "pod_glass": mat_pod_glass("pod_obsidian", core, edge, (POD_R_IN + 0.5) * PIX),
        "btn_glass": mat_pod_glass("button_obsidian", core, edge, (CTRL_R + 0.5) * PIX),
        "xeno": mat_crystal("xenonite_rim", (0.08, 0.36, 0.29), (0.10, 0.62, 0.46), 0.45, trans=0.45, rough=0.1),
        "inlay": mat_emit("xenonite_inlay", (0.03, 0.16, 0.13), (0.10, 0.55, 0.42), 0.7),
        "gem": mat_emit("xenonite_gem", (0.04, 0.22, 0.18), (0.12, 0.70, 0.52), 1.4, rough=0.12),
        "fil": mat_filament("filament_gold", (0.78, 0.60, 0.28), (1.0, 0.62, 0.22), 0.03, 0.40, rough=0.3),
        "fil_dim": mat_filament("filament_bronze", (0.36, 0.24, 0.09), (0.9, 0.45, 0.12), 0.0, 0.10, rough=0.4),
        "amber": mat_crystal("amber_shard", (0.85, 0.42, 0.08), (1.0, 0.42, 0.08), 0.35, trans=0.2, rough=0.12),
    }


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


def hex_rivets(mb, pts, r, y0, y1, **kw):
    for u, v in pts:
        mb.prism_uv(hexagon(u, v, r, 30.0), y0, y1, **kw)


def build_fins(M):
    mb = MB()
    fins = {f[0]: f for f in FINS}
    for name, u0, u1, vt, vb, yf, depth, flutes, crown, foot in FINS:
        ch = CROWN_H[crown]
        sect = fluted_section(X(u0), X(u1), yf, depth, flutes)
        mb.column(sect, Z(vb - 12, yf), Z(vt + ch - 1, yf))
        mb.prism_uv(crown_poly(crown, u0, u1, vt), yf - 0.03, yf + depth + 0.03)
        mb.prism_uv(foot_poly(foot, u0, u1, vb), yf - 0.03, yf + depth + 0.03)
        for vc in FIN_COLLARS:
            if vt + ch + 4 < vc < vb - 22:
                mb.prism_uv([(u0 - 2, vc), (u1 + 2, vc), (u1 + 2, vc + 6), (u0 - 2, vc + 6)], yf - 0.02, yf + depth)
    for name, v_end in FIN_NEEDLES:
        _, u0, u1, vt, vb, yf, depth, *_ = fins[name]
        mid = (u0 + u1) / 2.0
        v_start = vt + 8 if v_end < vt else vb - 8
        mb.taper(P(mid, v_start, yf + 0.12), P(mid, v_end, yf + 0.12), 3.2 * PIX, 0.25 * PIX)
    return mb.build("fin_towers", [M["rib"]], bevel=0.012)


def build_deck(M):
    mb = MB()
    body = [(256, 67), (604, 67), (622, 70), (600, 76), (260, 76), (236, 70)]
    mb.prism_uv(body, DECK_Y[0] + 0.01, DECK_Y[1])
    # corbels: the deck rests on the fin-towers
    for _, u0, u1, *_ in FINS:
        mb.prism_uv([(u0 + 3, 76), (u1 - 3, 76), (u1 - 8, 84), (u0 + 8, 84)], -0.30, 0.1)
    deck = mb.build("deck_body", [M["frame"]], bevel=0.01)
    mb = MB()
    mb.prism_uv(DECK_SLAB, DECK_Y[0], DECK_Y[1] - 0.02)
    mb.build("deck_slab", [M["stone"]], bevel=0.006)
    mb = MB()
    mb.prism_uv([(262, 64), (598, 64), (598, 65.2), (262, 65.2)], DECK_Y[0] - 0.006, DECK_Y[0] + 0.05)
    mb.build("deck_trim", [M["trim"]])
    mb = MB()
    mb.prism_uv([(268, 71.2), (592, 71.2), (592, 72.4), (268, 72.4)], DECK_Y[0] + 0.004, DECK_Y[0] + 0.05)
    mb.build("deck_inlay", [M["inlay"]])
    mb = MB()
    hex_rivets(mb, [(u, 73.8) for u in range(282, 590, 34)], 1.6, DECK_Y[0] - 0.015, DECK_Y[0] + 0.03)
    mb.build("deck_rivets", [M["trim"]])
    return deck


def build_hub(M):
    opening = inset_polygon(HUB_OUTER, HUB_RIM)
    mb = MB()
    mb.prism_uv(inset_polygon(HUB_OUTER, HUB_RIM * 0.5), HUB_FACE_Y, HUB_FACE_Y + 0.04)
    mb.build("hub_glass", [M["hub_glass"]])
    mb = MB()
    mb.ring_uv(HUB_OUTER, opening, *HUB_FRAME_Y)
    mb.build("hub_frame", [M["frame"]], bevel=0.014)
    # a hair-thin Xenonite line just inside the rim, as on the pods
    mb = MB()
    mb.ring_uv(inset_polygon(HUB_OUTER, HUB_RIM - 3.0), inset_polygon(HUB_OUTER, HUB_RIM - 1.9),
               HUB_FRAME_Y[0] - 0.006, HUB_FRAME_Y[0] + 0.03)
    mb.build("hub_inlay", [M["inlay"]])
    # docking beacons in the obsidian's pointed ends
    cy = HUB_OUTER[2][1]
    tip_l, tip_r = opening[5][0], opening[2][0]
    mb = MB()
    for u in (tip_l + 13, tip_r - 13):
        mb.gem_uv([(u - 5, cy), (u, cy - 6), (u + 5, cy), (u, cy + 6)], HUB_FACE_Y - 0.03, HUB_FACE_Y + 0.02, 0.04)
    mb.build("hub_gems", [M["gem"]])
    mb = MB()
    top, bot = HUB_OUTER[0][1] + HUB_RIM / 2.0, HUB_OUTER[3][1] - HUB_RIM / 2.0
    pts = [(u, top) for u in range(292, 572, 40)] + [(u, bot) for u in range(292, 572, 40)]
    hex_rivets(mb, pts, 2.0, HUB_FRAME_Y[0] - 0.03, HUB_FRAME_Y[0] + 0.02)
    mb.build("hub_rivets", [M["trim"]])
    return {"open_front": [P(u, v, HUB_FRAME_Y[0]) for u, v in opening],
            "open_glass": [P(u, v, HUB_FRAME_Y[0]) + Vector((0, HUB_FACE_Y - HUB_FRAME_Y[0], 0)) for u, v in opening]}


def build_pod(M, idx, cx, cy, r_in, r_xeno, r_out, y_front, y_glass, mats, rivets=True, back_plate=True):
    """One hexagonal Xenonite containment pod: bronze collar, faceted teal crystal rim and a
    recessed self-lit obsidian alcove.  Returns the alcove hexagon in 3D for the layout."""
    tag = f"pod{idx}"
    if back_plate:      # rotated hexagon behind the collar: a 12-point crystalline outline
        mb = MB()
        mb.prism_uv(hexagon(cx, cy, r_out - 2.0, 30.0), y_glass + 0.07, y_glass + 0.36)
        mb.build(tag + "_back", [M["strand"]], bevel=0.01)
    mb = MB()
    mb.ring_uv(hexagon(cx, cy, r_out), hexagon(cx, cy, r_xeno), y_front, y_front + 0.42)
    mb.build(tag + "_collar", [mats["collar"]], bevel=0.012)
    mb = MB()
    mb.slope_ring_uv(hexagon(cx, cy, r_xeno + 0.6), hexagon(cx, cy, r_in), y_front + 0.02, y_glass, y_front + 0.4)
    mb.build(tag + "_crystal", [M["xeno"]])
    centre = P(cx, cy, y_glass)
    mb = MB()
    mb.prism_uv(hexagon(cx, cy, r_in + 0.6), y_glass, y_glass + 0.03)
    mb.build(tag + "_glass", [mats["glass"]], origin=centre)
    if rivets:
        mb = MB()
        hex_rivets(mb, hexagon(cx, cy, (r_out + r_xeno) / 2.0), 1.7, y_front - 0.025, y_front + 0.02)
        mb.build(tag + "_rivets", [M["trim"]])
    return {"centre": centre, "hex": [P(u, v, y_glass) for u, v in hexagon(cx, cy, r_in)]}


def build_controls(M):
    mb = MB()
    mb.prism_uv(CTRL_BRACKET, CTRL_Y + 0.06, CTRL_Y + 0.5)
    mb.build("ctrl_bracket", [M["frame"]], bevel=0.01)
    mb = MB()
    mb.prism_uv([(596, 77), (612, 77), (606, 84), (600, 84)], CTRL_Y + 0.05, CTRL_Y + 0.3)
    mb.build("ctrl_hanger", [M["trim"]], bevel=0.006)
    out = {}
    for name, (u, v) in (("minimize", CTRL_MIN), ("close", CTRL_CLOSE)):
        out[name] = build_pod(M, name, u, v, CTRL_R, CTRL_R + 1.6, CTRL_R + 3.6, CTRL_Y, CTRL_Y + 0.07,
                              {"collar": M["trim"], "glass": M["btn_glass"]}, rivets=False, back_plate=False)
    return out


def _strand_width(rng):
    return rng.choice((0.45, 0.55, 0.65, 0.75, 0.9, 1.05, 1.3)) * PIX


def build_left_wing(mb, W):
    """Long brush of golden filaments with Warren-truss scaffolding that splits into ragged
    prongs, each tapering to a needle point (left flank)."""
    rng = random.Random(W["seed"])
    root, tip, base = W["root"], W["tip"], W["base"]
    span = root - tip
    (t0, t1), (b0, b1) = W["top"], W["bot"]

    def U(t):
        return root - span * t

    def V(s, t):
        t = max(0.0, t)
        top, bot = t0 + (t1 - t0) * t, b0 + (b1 - b0) * t
        return top + s * (bot - top)

    def prong_of(s):
        best = None
        for sc, hw, ln in W["prongs"]:
            d = abs(s - sc) / hw
            if d < 1.0:
                reach = base + (ln - base) * (1.0 - d ** 1.3)
                if best is None or reach > best[1]:
                    best = (sc, reach, ln)
        return best

    def path_v(s, t, pr):
        """Strand height: runs with the band, then converges onto its prong's centre line."""
        v = V(s, t)
        t_c = base * 0.8
        if pr is None or t <= t_c:
            return v
        sc, _, ln = pr
        f = min(1.0, (t - t_c) / max(1e-3, ln - t_c))
        f = f * f * (3.0 - 2.0 * f)
        return v + (V(sc, t) - v) * f * W.get("converge", 0.6)

    for _ in range(W["n"]):
        s = rng.random()
        pr = prong_of(s)
        reach = pr[1] if pr else base * rng.uniform(0.7, 1.05)
        t_end = reach * (rng.uniform(0.86, 1.0) if rng.random() < 0.55 else rng.uniform(0.25, 0.86))
        q = rng.random()
        if q < STRAND_THROUGH:          # starts deep in the core: crosses a slit or two
            t_start = -(rng.uniform(root + 10, CX - 24) - root) / span
        elif q < 0.86:
            t_start = -rng.uniform(-3, 6) / span
        else:
            t_start = rng.uniform(0.05, 0.5) * t_end
        knots = [t_start + (t_end - t_start) * k / 4.0 for k in range(5)]
        y = rng.uniform(0.25, 1.3)
        w = _strand_width(rng)
        mat, var = (0 if rng.random() < 0.55 else 1), rng.random()
        jit = rng.uniform(-1.0, 1.0)
        for ta, tb in zip(knots, knots[1:]):
            mb.beam(P(U(ta), path_v(s, ta, pr) + jit, y), P(U(tb), path_v(s, tb, pr) + jit, y), w, w * 1.4,
                    mat=mat, var=var)
    # prong spars: tapered blades down each prong's centre line, ending in needle points
    for sc, _, ln in W["prongs"]:
        pr = (sc, ln, ln)
        y = 0.6 + rng.uniform(-0.05, 0.05)
        knots = [ln * k / 8.0 for k in range(9)]
        for k, (ta, tb) in enumerate(zip(knots, knots[1:])):
            wa = (3.4 - 2.6 * ta / ln) * PIX
            wb = (3.4 - 2.6 * tb / ln) * PIX if k < 7 else 0.2 * PIX
            mb.taper(P(U(ta), path_v(sc, ta, pr), y), P(U(tb), path_v(sc, tb, pr), y), wa, wb, mat=2, var=0.7)
        for _ in range(3):           # extra hair-thin needles running on past the spar tip
            ta = ln * rng.uniform(0.55, 0.85)
            ue = max(2.0, U(ln) - rng.uniform(-4, 10))
            mb.taper(P(U(ta), path_v(sc, ta, pr) + rng.uniform(-3, 3), 0.5), P(ue, V(sc, ln) + rng.uniform(-4, 4), 0.5),
                     rng.uniform(1.0, 1.7) * PIX, 0.15 * PIX, mat=0, var=0.95)
    # edge spars along the top and bottom of the solid part of the band
    for s in (0.015, 0.985):
        te = base * rng.uniform(0.95, 1.1)
        mb.taper(P(U(0.0), V(s, 0.0), 0.62), P(U(te), V(s, te), 0.62), 3.6 * PIX, 1.0 * PIX, mat=2, var=0.6)
    # Warren-truss scaffolding inside the solid part of the band
    t, stations = 0.02, []
    while t < base * 0.95:
        stations.append(t)
        t += 0.072 + rng.uniform(-0.012, 0.012)
    for i, ts in enumerate(stations):
        w = (1.5 - 0.6 * ts) * PIX
        mb.beam(P(U(ts), V(0.015, ts), 0.66), P(U(ts), V(0.985, ts), 0.66), w, w, mat=2, var=0.5)
        if i + 1 < len(stations):
            tn = stations[i + 1]
            sa, sb = (0.015, 0.985) if i % 2 == 0 else (0.985, 0.015)
            mb.beam(P(U(ts), V(sa, ts), 0.7), P(U(tn), V(sb, tn), 0.7), w * 0.8, w * 0.8, mat=1, var=0.6)
            if i % 3 == 1:            # an extra half-brace: angular, asymmetric scaffolding
                mb.beam(P(U(ts), V(0.5, ts), 0.74), P(U(tn), V(0.015, tn), 0.74), w * 0.6, w * 0.6, mat=1, var=0.4)
    # short vertical scratches and long diagonal needles across the field
    for _ in range(12):
        ts = rng.uniform(0.05, base)
        s0 = rng.uniform(0.0, 0.7)
        mb.beam(P(U(ts), V(s0, ts), 0.9), P(U(ts) + rng.uniform(-3, 3), V(s0 + rng.uniform(0.15, 0.4), ts), 0.9),
                0.7 * PIX, 0.9 * PIX, mat=1, var=rng.random())
    for _ in range(max(4, W["n"] // 22)):
        ang = math.radians(rng.choice((-1, 1)) * rng.uniform(3, 10))
        length = rng.uniform(40, 100)
        ta, s = rng.uniform(0.08, base), rng.uniform(0.15, 0.85)
        ua = U(ta)
        mb.beam(P(ua, V(s, ta), rng.uniform(0.3, 1.2)), P(ua - length, V(s, ta) + math.tan(ang) * length, 0.8),
                0.8 * PIX, 1.1 * PIX, mat=0, var=rng.uniform(0.3, 1.0))


def build_right_wing(mb, gems, W):
    """Jagged stepped struts (top and bottom edges step in at different places), grid lattice,
    angular X-bracing and amber crystal shards, needles out to fine points (right flank)."""
    rng = random.Random(W["seed"])
    root, tip, tops, bots = W["root"], W["tip"], W["top"], W["bot"]

    def edge_at(steps, u):
        for ue, v in steps:
            if u <= ue:
                return v
        return None

    bounds = sorted({ue for ue, _ in tops} | {ue for ue, _ in bots})

    def reach_of(v):
        u = root
        for ub in bounds:
            m = (u + ub) / 2.0
            tp, bt = edge_at(tops, m), edge_at(bots, m)
            if tp is None or bt is None or not (tp + 0.8 <= v <= bt - 0.8):
                return u
            u = ub
        return u

    v_lo, v_hi = tops[0][1], bots[0][1]
    for _ in range(W["n"]):
        v = rng.uniform(v_lo, v_hi)
        reach = reach_of(v)
        if reach <= root + 8:
            continue
        ub = reach + rng.uniform(-3, 2) if rng.random() < 0.45 else root + (reach - root) * rng.uniform(0.3, 1.0)
        q = rng.random()
        if q < STRAND_THROUGH:
            ua = rng.uniform(CX + 24, root - 10)
        elif q < 0.86:
            ua = root + rng.uniform(-6, 3)
        else:
            ua = root + (ub - root) * rng.uniform(0.1, 0.6)
        if ub - ua < 6:
            continue
        w = _strand_width(rng)
        tilt = rng.uniform(-0.8, 0.8)
        mb.beam(P(ua, v + tilt, rng.uniform(0.25, 1.3)), P(ub, v - tilt, rng.uniform(0.25, 1.3)), w, w * 1.4,
                mat=0 if rng.random() < 0.55 else 1, var=rng.random())
    # stair-stepped edge spars: treads + risers along the top and the bottom edge
    for steps, sign in ((tops, -1), (bots, 1)):
        u_prev, v_prev = root, steps[0][1]
        for k, (ue, v) in enumerate(steps):
            if k:
                mb.beam(P(u_prev, v_prev - sign * 1.0, 0.6), P(u_prev, v + sign * 1.0, 0.6), 2.0 * PIX, 2.0 * PIX,
                        mat=2, var=0.7)
                # amber shard jutting out of the stair corner
                if k < len(steps):
                    if sign < 0:
                        gems.gem_uv([(u_prev - 3, v_prev + 2), (u_prev + 14, v_prev - 9), (u_prev + 20, v_prev - 6),
                                     (u_prev + 2, v_prev + 4)], -0.12, -0.08, 0.05)
                    else:
                        gems.gem_uv([(u_prev - 3, v_prev - 2), (u_prev + 12, v_prev + 8), (u_prev + 18, v_prev + 5),
                                     (u_prev + 2, v_prev - 4)], -0.12, -0.08, 0.05)
            mb.beam(P(u_prev - (1.0 if k else 0), v, 0.6), P(ue, v, 0.6), (2.4 - 0.3 * k) * PIX, 2.2 * PIX, mat=2,
                    var=0.7)
            u_prev, v_prev = ue, v
    # full-height struts at the step boundaries, with angular X-bracing between them
    posts = [root + 6] + [b for b in bounds[:-1]]
    for k, u in enumerate(posts):
        tp, bt = edge_at(tops, u + 0.5), edge_at(bots, u + 0.5)
        if tp is None or bt is None:
            continue
        mb.beam(P(u, tp, 0.64), P(u, bt, 0.64), 1.7 * PIX, 1.7 * PIX, mat=2, var=0.6)
        if k + 1 < len(posts):
            un = posts[k + 1]
            tn, bn = edge_at(tops, un - 0.5), edge_at(bots, un - 0.5)
            mb.beam(P(u, tp + 2, 0.7), P(un, bn - 2, 0.7), 1.0 * PIX, 1.0 * PIX, mat=1, var=0.5)
            if k % 2 == 0:
                mb.beam(P(u, bt - 2, 0.72), P(un, tn + 2, 0.72), 0.9 * PIX, 0.9 * PIX, mat=1, var=0.5)
    # the film's ladder truss, standing just outside the core
    if W.get("ladder"):
        lu0, lu1, lv0, lv1 = W["ladder"]
        for u in (lu0, lu1):
            mb.beam(P(u, lv0, 0.16), P(u, lv1, 0.16), 1.5 * PIX, 1.5 * PIX, mat=2, var=0.8)
        v = lv0 + 3
        while v < lv1 - 1:
            mb.beam(P(lu0, v, 0.17), P(lu1, v, 0.17), 1.0 * PIX, 1.0 * PIX, mat=1, var=0.7)
            v += 5.5
    # needles from the outermost steps on to fine points
    tp, bt = tops[-1][1], bots[-1][1]
    u_last = min(tops[-1][0], bots[-1][0])
    for j in range(7):
        v = tp + (bt - tp) * (j + 0.5) / 7.0 + rng.uniform(-2, 2)
        end = tip - rng.uniform(0, 14) - abs(j - 3) * 3
        mb.taper(P(u_last - rng.uniform(10, 40), v, 0.55), P(end, v + rng.uniform(-3, 3), 0.55),
                 rng.uniform(1.2, 2.0) * PIX, 0.2 * PIX, mat=0, var=0.9)
    # long jagged needles poking out of the first stair corners
    for k in (0, 1):
        u, v = tops[k]
        mb.taper(P(u - 10, v + 3, 0.4), P(u + 44 + 10 * k, v - 7 - 3 * k, 0.4), 1.4 * PIX, 0.2 * PIX, mat=0, var=1.0)
        u, v = bots[k]
        mb.taper(P(u - 10, v - 3, 0.4), P(u + 40 + 14 * k, v + 6 + 2 * k, 0.4), 1.4 * PIX, 0.2 * PIX, mat=0, var=1.0)


def build_hull(M):
    info = {}
    build_fins(M)
    build_deck(M)
    info["hub"] = build_hub(M)
    info["pods"] = [build_pod(M, i, cx, cy, POD_R_IN, POD_R_XENO, POD_R_OUT, POD_FRONT_Y, POD_GLASS_Y,
                              {"collar": M["frame"], "glass": M["pod_glass"]})
                    for i, (cx, cy) in enumerate(PODS)]
    info["controls"] = build_controls(M)
    mb, gems = MB(), MB()
    for W in LEFT_WINGS:
        build_left_wing(mb, W)
    for W in RIGHT_WINGS:
        build_right_wing(mb, gems, W)
    mb.build("filament_wings", [M["fil"], M["fil_dim"], M["trim"]])
    gems.build("amber_shards", [M["amber"]])
    # --- the design geometry the layout is projected from -----------------------------
    z_top = Z(DECK_TOP, DECK_Y[0])
    xs = (X(DECK_SLAB[0][0]), X(DECK_SLAB[1][0]))
    info["deck_front"] = [Vector((x, DECK_Y[0], z_top)) for x in xs]
    info["deck_back"] = [Vector((x, DECK_WALK_BACK_Y, z_top)) for x in xs]
    return info


def hull_camera(sc):
    cd = bpy.data.cameras.new("HullCam")
    cd.type = "ORTHO"
    cd.ortho_scale = HULL_W * PIX
    cd.sensor_fit = "HORIZONTAL"
    cd.clip_start = 0.1
    cd.clip_end = 200.0
    cam = bpy.data.objects.new("HullCam", cd)
    fwd = Vector((0.0, COS_P, -SIN_P))
    cam.location = -fwd * 40.0
    cam.rotation_euler = (math.pi / 2 - PITCH, 0.0, 0.0)
    sc.collection.objects.link(cam)
    sc.camera = cam
    return cam


def hull_lights(sc):
    gradient_world(sc, "HullWorld", below=(0.006, 0.0045, 0.003), above=(0.002, 0.003, 0.007), strength=1.0,
                   boxes=[((1.60, 1.02, 0.48), (-1.01, -0.42), (-1.01, 0.35), (-0.35, 0.85)),   # warm, front-left
                          ((0.26, 0.17, 0.08), (-0.42, 0.10), (-1.01, -0.55), (0.10, 0.75)),    # warm spill, front
                          ((0.34, 0.55, 1.00), (0.45, 1.01), (-0.30, 1.01), (-0.20, 0.90))])    # cool rim, right
    area_light("Key", (-9.5, -5.5, 6.0), (0.0, 0.0, 0.4), 2800.0, 4.0, (1.0, 0.74, 0.46))
    area_light("Rim", (8.0, 7.0, 6.0), (0.0, 0.0, 0.0), 2600.0, 4.0, (0.50, 0.68, 1.0))
    area_light("Rim2", (-8.0, 6.0, -4.0), (0.0, 0.0, 0.0), 1100.0, 4.0, (0.45, 0.60, 1.0))
    area_light("Fill", (3.0, -10.0, -5.0), (0.0, 0.0, 0.0), 300.0, 6.0, (1.0, 0.85, 0.70))
    area_light("Top", (0.0, -3.0, 9.0), (0.0, 0.0, 1.5), 650.0, 6.0, (1.0, 0.80, 0.60))


def project(sc, cam, co):
    ndc = world_to_camera_view(sc, cam, Vector(co))
    return (ndc.x * sc.render.resolution_x, (1.0 - ndc.y) * sc.render.resolution_y)


def _hex_apothem(c, pts):
    """Smallest distance from point ``c`` to the edges of the convex polygon ``pts`` (image space)."""
    best = float("inf")
    for (x0, y0), (x1, y1) in zip(pts, pts[1:] + pts[:1]):
        ex, ey = x1 - x0, y1 - y0
        best = min(best, abs(ex * (c[1] - y0) - ey * (c[0] - x0)) / math.hypot(ex, ey))
    return best


def hull_layout(sc, cam, info):
    sc.render.resolution_x, sc.render.resolution_y = HULL_W, HULL_H
    bpy.context.view_layer.update()
    # self-check: the design-space helper P() must agree with the real camera projection
    for u, v, y in ((0, 0, 0.0), (HULL_W, HULL_H, 0.7), (CX, 61, -0.36), (123, 400, 1.3)):
        pu, pv = project(sc, cam, P(u, v, y))
        assert abs(pu - u) < 1e-3 and abs(pv - v) < 1e-3, (u, v, y, pu, pv)

    def proj(points):
        return [project(sc, cam, p) for p in points]

    # --- roof: the deck's walking strip, from its front edge back to the fins' front plane
    front, back = proj(info["deck_front"]), proj(info["deck_back"])
    roof_front, roof_back = front[0][1], back[0][1]
    roof_left = math.ceil(max(front[0][0], back[0][0])) + 2
    roof_right = math.floor(min(front[1][0], back[1][0])) - 2

    # --- hub: visible obsidian = rim opening at the rim face AND at the glass plane (the sill
    # shows below); hub_rect = the rectangle inscribed in both, inset by HUB_RECT_INSET
    of, og = proj(info["hub"]["open_front"]), proj(info["hub"]["open_glass"])
    ih, iv = HUB_RECT_INSET
    hy0 = math.ceil(max(min(p[1] for p in of), min(p[1] for p in og)) + iv)
    hy1 = math.floor(min(max(p[1] for p in of), max(p[1] for p in og)) - iv)
    spans = [polygon_span(poly, v) for poly in (of, og) for v in (hy0, hy1)]
    hx0 = math.ceil(max(sp[0] for sp in spans) + ih)
    hx1 = math.floor(min(sp[1] for sp in spans) - ih)
    hub_outline = [[round(u, 1), round(v, 1)] for u, v in of]

    # --- trophy pods (TrophyId::ALL order)
    pods = []
    for name, pod in zip(TROPHIES, info["pods"]):
        c = project(sc, cam, pod["centre"])
        hexp = proj(pod["hex"])
        apo = _hex_apothem(c, hexp)
        cx, cy = int(round(c[0])), int(round(c[1]))
        outer_apo = POD_R_OUT * math.sqrt(3) / 2.0
        pods.append({
            "id": name,
            "cx": cx,
            "cy": cy,
            "radius": int(math.floor(apo)) - 1,                 # dark disk guaranteed inside the alcove
            "label_y": int(round(c[1] + (apo + outer_apo) / 2.0)),   # mid-line of the lower bronze rim
            "hex": [[round(u, 1), round(v, 1)] for u, v in hexp],
        })

    # --- controls
    def button(key):
        b = info["controls"][key]
        c = project(sc, cam, b["centre"])
        return int(round(c[0])), int(round(c[1])), int(math.floor(_hex_apothem(c, proj(b["hex"])))) - 1

    mcx, mcy, br = button("minimize")
    ccx, ccy, _ = button("close")
    bar_h = 18
    hub_w, hub_h = hx1 - hx0, hy1 - hy0
    return {
        "width": HULL_W,
        "height": HULL_H,
        "roof_y": int(round((roof_front + roof_back) / 2.0)),
        "roof_left": roof_left,
        "roof_right": roof_right,
        "roof_front_y": round(roof_front, 2),
        "roof_back_y": round(roof_back, 2),
        "trophy_pods": pods,
        "hub_rect": [hx0, hy0, hub_w, hub_h],
        "hub_outline": hub_outline,
        "controls_anchor": {
            "minimize_cx": mcx, "minimize_cy": mcy,
            "close_cx": ccx, "close_cy": ccy,
            "button_radius": br,
            "action_bar_y": hy0 + hub_h - 4 - bar_h // 2,
            "action_bar_cx": hx0 + hub_w // 2,
            "action_bar_w": hub_w - 12,
            "action_bar_h": bar_h,
        },
    }


def render_hull(args, sc, tmp):
    clear_objects()
    setup_render(sc, args.samples, filter_width=1.2, denoise=True)
    emit = calibrate_emission(sc, tmp, [HUB_TOP_GREY, HUB_BOTTOM_GREY, POD_CORE_GREY, POD_EDGE_GREY])
    M = hull_materials(emit)
    info = build_hull(M)
    cam = hull_camera(sc)
    hull_lights(sc)
    layout = hull_layout(sc, cam, info)
    raw = render_to_array(sc, HULL_W, HULL_H, os.path.join(tmp, "hull_raw.png"))
    if args.keep_raw:
        shutil.copy(os.path.join(tmp, "hull_raw.png"), os.path.join(args.keep_raw, "hull_raw.png"))
    return clean_alpha(raw), layout


# =====================================================================================
# Trophies
# =====================================================================================
def trophy_materials():
    return {
        "glass": mat_glass("vial_glass", (0.82, 1.0, 0.95), rough=0.03, ior=1.45),
        "bronze": mat_bronze("t_bronze", (0.62, 0.40, 0.17), (0.30, 0.18, 0.07), (0.95, 0.70, 0.32),
                             (0.06, 0.30, 0.22), rough_lo=0.2, rough_hi=0.38, verd_amt=0.35, tex_scale=0.25,
                             bump=0.15),
        "bronze_dark": mat_bronze("t_bronze_dark", (0.26, 0.15, 0.065), (0.10, 0.06, 0.03), (0.70, 0.48, 0.20),
                                  (0.05, 0.26, 0.19), rough_lo=0.28, rough_hi=0.45, verd_amt=0.3, tex_scale=0.25,
                                  bump=0.15),
        "dot": mat_plain("astrophage_dot", (0.008, 0.007, 0.007), rough=0.35, spec=0.6),
        "crystal": mat_glass("xenonite_crystal", (0.12, 0.85, 0.85), rough=0.02, ior=1.42, glow=(0.03, 0.40, 0.40),
                             glow_mix=0.16),
        "core": mat_emit("crystal_core", (1.0, 0.42, 0.06), (1.0, 0.40, 0.05), 4.0),
        "ochre": mat_plain("tape_ochre", (0.92, 0.52, 0.03), rough=0.36, coat=0.5),
        "slate": mat_plain("tape_slate", (0.040, 0.046, 0.054), rough=0.42, coat=0.3),
        "steel": mat_plain("steel", (0.78, 0.78, 0.80), rough=0.22, metal=1.0, brushed=0.2),
        "white": mat_plain("hm_white", (0.86, 0.87, 0.90), rough=0.3, metal=0.15, coat=0.4),
        "orange": mat_plain("hm_orange", (0.66, 0.22, 0.035), rough=0.38, coat=0.3),
        "grey": mat_plain("hm_grey", (0.10, 0.10, 0.11), rough=0.4, metal=0.6),
        "window": mat_plain("hm_window", (0.01, 0.015, 0.025), rough=0.08, coat=1.0),
        "engine_glow": mat_emit("hm_engine", (0.3, 0.1, 0.02), (1.0, 0.42, 0.10), 4.0),
        "gold": mat_plain("brushed_gold", (1.0, 0.74, 0.32), rough=0.26, metal=1.0, brushed=0.25),
        "verdigris": mat_stone("verdigris", (0.06, 0.30, 0.22), (0.14, 0.46, 0.34), rough=0.62, bump=0.25,
                               scale=8.0, fine=40.0, streak=0.0),
        "eridian": mat_plain("eridian_hand", (0.36, 0.22, 0.11), rough=0.42, metal=0.7),
        "ribbon_teal": mat_plain("ribbon_teal", (0.04, 0.38, 0.30), rough=0.55, spec=0.4),
        "ribbon_amber": mat_plain("ribbon_amber", (0.85, 0.45, 0.10), rough=0.5, spec=0.4),
        "plate": mat_plain("chart_plate", (0.13, 0.08, 0.04), rough=0.36, metal=1.0, brushed=0.15),
        "gold_line": mat_emit("chart_gold", (1.0, 0.72, 0.30), (1.0, 0.62, 0.22), 0.6, rough=0.2, metal=1.0),
        "star_amber": mat_emit("star_amber", (1.0, 0.6, 0.2), (1.0, 0.58, 0.18), 12.0),
        "star_teal": mat_emit("star_teal", (0.3, 1.0, 0.8), (0.30, 1.0, 0.78), 10.0),
        "star_white": mat_emit("star_white", (0.9, 0.95, 1.0), (0.85, 0.92, 1.0), 9.0),
        "route_amber": mat_emit("route_amber", (1.0, 0.5, 0.15), (1.0, 0.50, 0.14), 3.5),
        "route_teal": mat_emit("route_teal", (0.2, 0.9, 0.7), (0.20, 0.90, 0.70), 3.0),
    }


def mat_liquid():
    m, nt, out = new_mat("astrophage_liquid")
    lw = node(nt, "ShaderNodeLayerWeight", {"Blend": 0.62})
    tc = obj_coord(nt)
    nz = node(nt, "ShaderNodeTexNoise", {"Vector": tc, "Scale": 5.0, "Detail": 4.0})
    t = math_op(nt, "ADD", lw.outputs["Facing"], math_op(nt, "MULTIPLY", nz.outputs["Factor"], 0.35))
    col = mix_col(nt, maprange(nt, t, 0.2, 0.95, 0.0, 1.0), (1.0, 0.30, 0.03), (0.42, 0.015, 0.008))
    em = node(nt, "ShaderNodeEmission", {"Color": col, "Strength": 2.0})
    finish(nt, out, em.outputs[0])
    return m


def mat_tape_blade():
    m, nt, out = new_mat("tape_blade")
    tc = obj_coord(nt)
    sep = node(nt, "ShaderNodeSeparateXYZ", {0: tc})
    fx = math_op(nt, "FRACT", math_op(nt, "MULTIPLY", sep.outputs["X"], 9.0))
    tick = math_op(nt, "LESS_THAN", fx, 0.22)
    upper = math_op(nt, "GREATER_THAN", sep.outputs["Z"], -0.405)
    big = math_op(nt, "LESS_THAN", math_op(nt, "FRACT", math_op(nt, "MULTIPLY", sep.outputs["X"], 2.25)), 0.06)
    mask = math_op(nt, "MAXIMUM", math_op(nt, "MULTIPLY", tick, upper), big)
    col = mix_col(nt, mask, (0.95, 0.78, 0.22), (0.02, 0.02, 0.02))
    bsdf = principled(nt, base=col, metal=0.55, rough=0.3, coat=0.3)
    finish(nt, out, bsdf.outputs[0])
    return m


def mat_ribbon():
    m, nt, out = new_mat("ribbon")
    tc = obj_coord(nt)
    sep = node(nt, "ShaderNodeSeparateXYZ", {0: tc})
    ax = math_op(nt, "ABSOLUTE", sep.outputs["X"])
    stripe = math_op(nt, "LESS_THAN", ax, 0.075)
    col = mix_col(nt, stripe, (0.04, 0.36, 0.28), (0.90, 0.48, 0.10))
    bsdf = principled(nt, base=col, rough=0.55, spec=0.4)
    finish(nt, out, bsdf.outputs[0])
    return m


def hex_crystal(mb, r, body, tip, base=0.06, xform=None, **kw):
    ring0 = [(r * math.cos(math.pi / 3 * k), r * math.sin(math.pi / 3 * k), 0.0) for k in range(6)]
    ring1 = [(x, y, body) for x, y, _ in ring0]
    verts = ring0 + ring1 + [(0, 0, body + tip), (0, 0, -base)]
    faces = [(k, (k + 1) % 6, 6 + (k + 1) % 6, 6 + k) for k in range(6)]
    faces += [(6 + k, 6 + (k + 1) % 6, 12) for k in range(6)]
    faces += [((k + 1) % 6, k, 13) for k in range(6)]
    mb.add(verts, faces, xform=xform, **kw)


def trophy_vial(M, rng):
    root = empty("vial", rot=(0, -17, 0))
    mb = MB()
    mb.cyl(0.30, 0.30, -0.62, 0.62, seg=48)
    mb.build("vial_glass", [M["glass"]], parent=root)
    mb = MB()
    mb.cyl(0.232, 0.232, -0.56, 0.56, seg=48)
    mb.build("vial_liquid", [M["liquid"]], parent=root)
    mb = MB()
    for _ in range(17):
        a = rng.uniform(-1.25, 1.25)
        z = rng.uniform(-0.5, 0.5)
        r = rng.uniform(0.036, 0.05)
        rad = 0.25
        mb.sphere(r, (rad * math.sin(a), -rad * math.cos(a), z), seg=10, rings=6)
    mb.build("vial_astrophage", [M["dot"]], parent=root)
    mb = MB()
    mb.cyl(0.35, 0.35, -0.80, -0.60, seg=12, smooth=False)
    mb.cyl(0.31, 0.31, -0.62, -0.56, seg=24)
    mb.cyl(0.31, 0.31, 0.56, 0.62, seg=24)
    mb.cyl(0.35, 0.35, 0.60, 0.78, seg=12, smooth=False)
    mb.cyl(0.19, 0.19, 0.78, 0.90, seg=6, smooth=False)
    mb.cyl(0.10, 0.10, 0.90, 0.95, seg=6, smooth=False)
    mb.build("vial_caps", [M["bronze"]], bevel=0.018, parent=root)
    return root


def trophy_prism(M, rng):
    root = empty("prism", rot=(0, 0, 0))
    mb, core = MB(), MB()
    main = xf(loc=(0.0, 0.0, -0.74), rot=(4, -9, 0))
    hex_crystal(mb, 0.27, 1.02, 0.40, xform=main)
    hex_crystal(core, 0.11, 0.86, 0.16, base=0.0, xform=main @ xf(loc=(0, 0, 0.12)))
    for loc, rot, r, body in (((0.30, 0.04, -0.74), (0, 34, 0), 0.15, 0.42),
                              ((-0.30, 0.02, -0.74), (0, -38, 0), 0.13, 0.34),
                              ((0.08, 0.26, -0.74), (-28, 8, 0), 0.12, 0.38)):
        m = xf(loc=loc, rot=rot)
        hex_crystal(mb, r, body, r * 1.4, xform=m)
        hex_crystal(core, r * 0.4, body * 0.8, r * 0.5, base=0.0, xform=m @ xf(loc=(0, 0, 0.05)))
    mb.build("prism_crystal", [M["crystal"]], parent=root)
    core.build("prism_core", [M["core"]], parent=root)
    mb = MB()
    mb.cyl(0.62, 0.52, -0.92, -0.74, seg=6, phase=math.pi / 6, smooth=False)
    mb.build("prism_base", [M["bronze_dark"]], bevel=0.03, parent=root)
    return root


def trophy_tape(M, rng):
    root = empty("tape", rot=(0, 0, -24))
    case = MB()
    case.cyl(1.0, 1.0, -0.5, 0.5, seg=4, phase=math.pi / 4, smooth=False,
             xform=xf(loc=(0.12, 0.0, 0.0), scale=(0.68, 0.30, 1.0)))
    case.build("tape_case", [M["ochre"]], bevel=0.15, bevel_seg=4, parent=root)
    cap_x = xf(loc=(0.12, -0.212, 0.0), rot=(90, 0, 0))   # local +z -> -y (faces the camera)
    cap = MB()
    cap.cyl(0.37, 0.37, 0.0, 0.05, seg=40, xform=cap_x)
    cap.cyl(0.07, 0.07, 0.0, 0.1, seg=4, phase=math.pi / 4, smooth=False,
            xform=xf(loc=(-0.10, 0.0, 0.50), scale=(1.8, 1.0, 1.0)))   # lock button on top
    cap.build("tape_cap", [M["slate"]], bevel=0.015, parent=root)
    hub = MB()
    hub.cyl(0.11, 0.11, 0.05, 0.085, seg=6, smooth=False, xform=cap_x)
    hub.build("tape_hub", [M["steel"]], bevel=0.01, parent=root)
    # extended ruler tongue: faces the camera, slightly cupped, runs back into the case
    x0, x1, zt, zb = -1.40, -0.30, -0.30, -0.50
    n = 6
    front = []
    for i in range(n + 1):
        z = zt + (zb - zt) * i / n
        cup = 0.035 * (1 - ((2 * i / n) - 1) ** 2)
        front += [(x0, -0.02 + cup, z), (x1, -0.02 + cup, z)]
    back = [(x, y + 0.012, z) for x, y, z in front]
    m = len(front)
    faces = []
    for i in range(n):
        a = 2 * i
        faces.append((a, a + 1, a + 3, a + 2))
        faces.append((m + a + 2, m + a + 3, m + a + 1, m + a))
        faces.append((a, a + 2, m + a + 2, m + a))
        faces.append((a + 1, m + a + 1, m + a + 3, a + 3))
    faces.append((0, m, m + 1, 1))
    faces.append((2 * n, 2 * n + 1, m + 2 * n + 1, m + 2 * n))
    blade = MB()
    blade.add(front + back, faces)
    blade.build("tape_blade", [M["blade"]], parent=root)
    hook = MB()
    hook.cyl(1.0, 1.0, -0.5, 0.5, seg=4, phase=math.pi / 4, smooth=False,
             xform=xf(loc=(x0 - 0.01, -0.06, -0.40), scale=(0.028, 0.10, 0.34)))
    hook.build("tape_hook", [M["steel"]], bevel=0.006, parent=root)
    return root


def trophy_hail_mary(M, rng):
    ship = empty("hail_mary", loc=(0, 0, 0.12), rot=(62, -28, 24))
    white, orange, grey = MB(), MB(), MB()
    for s in (-1, 1):
        base = xf(loc=(0, s * 0.165, 0)) @ AXIS_X
        white.cyl(0.15, 0.15, -0.80, 0.78, seg=24, xform=base)
        white.cyl(0.15, 0.09, 0.78, 0.90, seg=24, xform=base)
        for x in (-0.48, -0.12, 0.24, 0.56):
            grey.cyl(0.158, 0.158, x, x + 0.045, seg=24, xform=base)
        orange.cyl(0.157, 0.157, -0.72, -0.60, seg=24, xform=base)
    nose = AXIS_X
    white.cyl(0.20, 0.20, 0.86, 1.08, seg=24, xform=nose)
    white.cyl(0.20, 0.06, 1.08, 1.36, seg=24, xform=nose)
    window = MB()
    window.cyl(0.204, 0.204, 0.96, 1.01, seg=24, xform=nose)
    window.build("hm_window_band", [M["window"]], parent=ship)
    orange.cyl(0.30, 0.30, -1.00, -0.84, seg=6, phase=math.pi / 6, smooth=False, xform=nose)
    grey.cyl(0.05, 0.05, -0.84, 0.86, seg=8, xform=nose)
    bells, glow = MB(), MB()
    for a in (90, 210, 330):
        off = (0, 0.14 * math.cos(math.radians(a)), 0.14 * math.sin(math.radians(a)))
        m = xf(loc=off) @ AXIS_X
        bells.cyl(0.11, 0.05, -1.24, -1.00, seg=16, cap0=False, xform=m)
        glow.cyl(0.095, 0.095, -1.235, -1.225, seg=16, xform=m)
    white.build("hm_white", [M["white"]], bevel=0.01, parent=ship)
    orange.build("hm_orange", [M["orange"]], bevel=0.01, parent=ship)
    grey.build("hm_grey", [M["grey"]], parent=ship)
    bells.build("hm_bells", [M["steel"]], parent=ship)
    glow.build("hm_glow", [M["engine_glow"]], parent=ship)
    stand = MB()
    stand.cyl(0.024, 0.024, -0.82, -0.02, seg=12)
    stand.cyl(0.36, 0.33, -0.92, -0.82, seg=6, phase=math.pi / 6, smooth=False)
    stand.build("hm_stand", [M["bronze_dark"]], bevel=0.015)
    return ship


def trophy_badge(M, rng):
    root = empty("badge", rot=(10, 0, 16))
    ph = math.pi / 8
    gold, verd, eri, rib = MB(), MB(), MB(), MB()
    outer = [(0.86 * math.cos(ph + k * math.pi / 4), 0.86 * math.sin(ph + k * math.pi / 4)) for k in range(8)]
    inner = [(0.70 * math.cos(ph + k * math.pi / 4), 0.70 * math.sin(ph + k * math.pi / 4)) for k in range(8)]
    n = 8
    verts, faces = [], []
    y0, y1 = -0.10, 0.06
    for (ox, oz), (ix, iz) in zip(outer, inner):
        verts += [(ox, y0, oz), (ix, y0, iz)]
    for (ox, oz), (ix, iz) in zip(outer, inner):
        verts += [(ox, y1, oz), (ix, y1, iz)]
    for i in range(n):
        j = (i + 1) % n
        o_i, i_i, o_j, i_j = 2 * i, 2 * i + 1, 2 * j, 2 * j + 1
        faces += [(o_i, o_j, i_j, i_i), (2 * n + o_i, 2 * n + i_i, 2 * n + i_j, 2 * n + o_j),
                  (o_i, 2 * n + o_i, 2 * n + o_j, o_j), (i_i, i_j, 2 * n + i_j, 2 * n + i_i)]
    gold.add(verts, faces)
    verd.poly_plate([(0.71 * math.cos(ph + k * math.pi / 4), 0.71 * math.sin(ph + k * math.pi / 4))
                     for k in range(8)], -0.04, 0.05)
    # human fist (gold relief) meeting an Eridian three-fingered fist (dark bronze relief)
    gold.poly_plate([(-0.64, -0.10), (-0.32, -0.12), (-0.32, 0.12), (-0.64, 0.10)], -0.09, -0.03)
    gold.poly_plate([(-0.34, -0.20), (-0.10, -0.21), (-0.06, -0.16), (-0.06, 0.16), (-0.10, 0.21),
                     (-0.34, 0.20)], -0.12, -0.03)
    gold.poly_plate([(-0.32, 0.16), (-0.16, 0.18), (-0.12, 0.25), (-0.30, 0.25)], -0.13, -0.05)
    for k in range(4):
        gold.sphere(0.058, (-0.07, -0.09, -0.155 + 0.103 * k), seg=12, rings=6)
    eri.poly_plate([(0.64, -0.13), (0.36, -0.17), (0.30, 0.0), (0.36, 0.17), (0.64, 0.13), (0.68, 0.0)],
                   -0.10, -0.03)
    for zc in (-0.13, 0.0, 0.13):
        eri.poly_plate([(0.34, zc - 0.058), (0.10, zc - 0.03), (0.05, zc), (0.10, zc + 0.03), (0.34, zc + 0.058)],
                       -0.12, -0.03)
    star = []
    for k in range(8):
        r = 0.13 if k % 2 == 0 else 0.04
        a = math.pi / 2 + k * math.pi / 4
        star.append((r * math.cos(a), 0.40 + r * math.sin(a)))
    gold.poly_plate(star, -0.10, -0.03)
    gold.poly_plate([(-0.08, -0.36), (0.08, -0.36), (0.05, -0.30), (-0.05, -0.30)], -0.08, -0.03)
    rib.poly_plate([(-0.26, 0.70), (0.26, 0.70), (0.34, 1.24), (0.0, 1.13), (-0.34, 1.24)], 0.02, 0.05)
    gold.build("badge_gold", [M["gold"]], bevel=0.016, parent=root)
    verd.build("badge_field", [M["verdigris"]], parent=root)
    eri.build("badge_eridian", [M["eridian"]], bevel=0.012, parent=root)
    rib.build("badge_ribbon", [M["ribbon"]], bevel=0.01, parent=root)
    return root


def trophy_star_chart(M, rng):
    root = empty("star_chart", rot=(-58, 0, 14))
    face = xf(rot=(90, 0, 0))   # cylinders along -y: their caps face the camera
    plate, gold = MB(), MB()
    plate.cyl(0.96, 0.96, -0.06, 0.05, seg=6, phase=math.pi / 2, smooth=False, xform=face)
    gold_ring_outer = [(0.96 * math.cos(math.pi / 2 + k * math.pi / 3), 0.96 * math.sin(math.pi / 2 + k * math.pi / 3))
                       for k in range(6)]
    gold_ring_inner = [(0.86 * math.cos(math.pi / 2 + k * math.pi / 3), 0.86 * math.sin(math.pi / 2 + k * math.pi / 3))
                       for k in range(6)]
    verts, faces = [], []
    y0, y1 = -0.10, -0.05
    for (ox, oz), (ix, iz) in zip(gold_ring_outer, gold_ring_inner):
        verts += [(ox, y0, oz), (ix, y0, iz)]
    for (ox, oz), (ix, iz) in zip(gold_ring_outer, gold_ring_inner):
        verts += [(ox, y1, oz), (ix, y1, iz)]
    n = 6
    for i in range(n):
        j = (i + 1) % n
        o_i, i_i, o_j, i_j = 2 * i, 2 * i + 1, 2 * j, 2 * j + 1
        faces += [(o_i, o_j, i_j, i_i), (2 * n + o_i, 2 * n + i_i, 2 * n + i_j, 2 * n + o_j),
                  (o_i, 2 * n + o_i, 2 * n + o_j, o_j), (i_i, i_j, 2 * n + i_j, 2 * n + i_i)]
    gold.add(verts, faces)
    for R in (0.34, 0.62):
        gold.torus(R, 0.016, seg=64, rseg=6, xform=xf(loc=(0, -0.06, 0)) @ face)
    for k in range(6):
        a = math.radians(30 + 60 * k)
        p0 = (0.10 * math.cos(a), -0.065, 0.10 * math.sin(a))
        p1 = (0.84 * math.cos(a), -0.065, 0.84 * math.sin(a))
        gold.beam(p0, p1, 0.022, 0.02)
    arch = MB()
    arch.torus(0.80, 0.024, seg=72, rseg=8)   # axis +z: stands perpendicular to the plate
    stars = {"star_amber": MB(), "star_teal": MB(), "star_white": MB()}
    stars["star_amber"].sphere(0.085, (0.0, -0.07, 0.0), seg=16, rings=8)
    stars["star_teal"].sphere(0.07, (0.46, -0.07, 0.30), seg=16, rings=8)
    stars["star_white"].sphere(0.055, (-0.52, -0.07, -0.30), seg=12, rings=6)
    for _ in range(11):
        a = rng.uniform(0, 2 * math.pi)
        r = rng.uniform(0.2, 0.78)
        stars["star_white" if rng.random() < 0.6 else "star_amber"].sphere(
            rng.uniform(0.018, 0.03), (r * math.cos(a), -0.066, r * math.sin(a)), seg=8, rings=4)
    routes = {"route_amber": ((-0.52, -0.30), (-0.42, 0.20), (0.0, 0.0)),
              "route_teal": ((0.46, 0.30), (0.30, -0.18), (0.0, 0.0))}
    rmb = {}
    for key, (a, b, c) in routes.items():
        rmb[key] = MB()
        pts = []
        for i in range(13):
            t = i / 12
            x = (1 - t) ** 2 * a[0] + 2 * (1 - t) * t * b[0] + t * t * c[0]
            z = (1 - t) ** 2 * a[1] + 2 * (1 - t) * t * b[1] + t * t * c[1]
            pts.append((x, -0.075, z))
        for p0, p1 in zip(pts, pts[1:]):
            rmb[key].beam(p0, p1, 0.026, 0.02)
    plate.build("chart_plate", [M["plate"]], bevel=0.02, parent=root)
    gold.build("chart_gold", [M["gold_line"]], bevel=0.005, parent=root)
    arch_ob = arch.build("chart_arch", [M["gold"]], parent=root)
    arch_ob.rotation_euler = (math.radians(0), math.radians(-24), 0)
    for key, b in stars.items():
        b.build("chart_" + key, [M[key]], parent=root)
    for key, b in rmb.items():
        b.build("chart_" + key, [M[key]], parent=root)
    return root


TROPHY_BUILDERS = {
    "astrophage_vial": trophy_vial,
    "xenonite_prism": trophy_prism,
    "tape_measure": trophy_tape,
    "hail_mary_model": trophy_hail_mary,
    "friendship_badge": trophy_badge,
    "eridian_star_chart": trophy_star_chart,
}


def trophy_rig(sc):
    gradient_world(sc, "StudioWorld", below=(0.008, 0.007, 0.006), above=(0.07, 0.07, 0.08), strength=1.0,
                   band=((0.6, 0.56, 0.5), 0.25, 0.75, 0.2))
    area_light("Key", (-3.2, -4.2, 4.0), (0, 0, 0), 420.0, 2.2, (1.0, 0.90, 0.80))
    area_light("RimCool", (3.4, 3.0, 2.6), (0, 0, 0), 560.0, 1.6, (0.55, 0.75, 1.0))
    area_light("RimWarm", (-3.4, 3.0, 1.2), (0, 0, 0), 360.0, 1.6, (1.0, 0.62, 0.30))
    area_light("Fill", (1.5, -4.5, -1.5), (0, 0, 0), 70.0, 3.0, (0.9, 0.92, 1.0))
    cd = bpy.data.cameras.new("TrophyCam")
    cd.type = "ORTHO"
    cd.clip_start = 0.1
    cd.clip_end = 100.0
    cam = bpy.data.objects.new("TrophyCam", cd)
    pitch = math.radians(20.0)
    cam.location = Vector((0.0, -math.cos(pitch), math.sin(pitch))) * 12.0
    cam.rotation_euler = (math.pi / 2 - pitch, 0.0, 0.0)
    sc.collection.objects.link(cam)
    sc.camera = cam
    return cam


def fit_ortho(sc, cam, res, margin_px):
    bpy.context.view_layer.update()
    deps = bpy.context.evaluated_depsgraph_get()
    inv = cam.matrix_world.inverted()
    xs, ys = [], []
    for ob in sc.objects:
        if ob.type != "MESH":
            continue
        ev = ob.evaluated_get(deps)
        me = ev.to_mesh()
        mw = ev.matrix_world
        for v in me.vertices:
            p = inv @ (mw @ v.co)
            xs.append(p.x)
            ys.append(p.y)
        ev.to_mesh_clear()
    w, h = max(xs) - min(xs), max(ys) - min(ys)
    scale = max(w, h) * res / (res - 2.0 * margin_px)
    cam.data.ortho_scale = scale
    cam.data.shift_x = (max(xs) + min(xs)) / 2.0 / scale
    cam.data.shift_y = (max(ys) + min(ys)) / 2.0 / scale


def render_trophies(args, sc, tmp, rng):
    out = {}
    for name in TROPHIES:
        clear_objects()
        setup_render(sc, args.trophy_samples, filter_width=1.1, denoise=True)
        M = trophy_materials()
        M["liquid"] = mat_liquid()
        M["blade"] = mat_tape_blade()
        M["ribbon"] = mat_ribbon()
        cam = trophy_rig(sc)
        TROPHY_BUILDERS[name](M, random.Random(zlib.crc32(name.encode())))   # stable across runs
        fit_ortho(sc, cam, TROPHY_PX, 2.0)
        img = render_to_array(sc, TROPHY_PX, TROPHY_PX, os.path.join(tmp, f"{name}_raw.png"))
        if args.keep_raw:
            shutil.copy(os.path.join(tmp, f"{name}_raw.png"), os.path.join(args.keep_raw, f"{name}_raw.png"))
        out[name] = clean_alpha(img)
    return out



# =====================================================================================
# Preview + checks
# =====================================================================================
LUMA = (0.2126, 0.7152, 0.0722)


def desktop_background(w, h, light=False):
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    t = yy / max(1, h - 1)
    if light:
        top, bot = np.array([206, 220, 236], np.float32), np.array([150, 172, 200], np.float32)
        blob_col, icon = np.array([30, 24, 10], np.float32), np.array([60, 70, 90])
    else:
        top, bot = np.array([22, 40, 78], np.float32), np.array([7, 13, 30], np.float32)
        blob_col, icon = np.array([30, 46, 80], np.float32), np.array([180, 190, 210])
    img = top * (1 - t[..., None]) + bot * t[..., None]
    blob = np.exp(-(((xx - w * 0.72) / (w * 0.35)) ** 2 + ((yy - h * 0.25) / (h * 0.4)) ** 2))
    img += blob[..., None] * blob_col
    stripes = ((xx + yy) // 18 % 2 == 0).astype(np.float32)
    img += stripes[..., None] * 6.0
    for i in range(7):    # fake desktop icons so the click-through gaps are obvious
        for x0 in (14, w - 54):
            y0 = 30 + i * 74
            if y0 + 40 < h - 30:
                img[y0:y0 + 40, x0:x0 + 40] = img[y0:y0 + 40, x0:x0 + 40] * 0.3 + icon * 0.7
    img[h - 30:h] = np.array([16, 18, 24], np.float32)   # taskbar
    return np.clip(img, 0, 255).astype(np.uint8)


def checker(w, h, s=8):
    yy, xx = np.mgrid[0:h, 0:w]
    c = ((xx // s + yy // s) % 2).astype(np.uint8)
    img = np.where(c[..., None] == 1, np.uint8(70), np.uint8(48))
    return np.repeat(img, 3, axis=2)


def draw_rect(img, x, y, w, h, color):
    H, W = img.shape[:2]
    x0, y0, x1, y1 = max(0, x), max(0, y), min(W, x + w), min(H, y + h)
    if x1 <= x0 or y1 <= y0:
        return
    img[y0, x0:x1] = color
    img[y1 - 1, x0:x1] = color
    img[y0:y1, x0] = color
    img[y0:y1, x1 - 1] = color


def draw_circle(img, cx, cy, r, color, width=1.0):
    H, W = img.shape[:2]
    yy, xx = np.mgrid[0:H, 0:W]
    d = np.hypot(xx - cx, yy - cy)
    img[np.abs(d - r) < width * 0.6] = color


def paste(dst, src, x0, y0):
    """composite_over that clips ``src`` to ``dst``."""
    h, w = src.shape[:2]
    H, W = dst.shape[:2]
    sx0, sy0 = max(0, -x0), max(0, -y0)
    sx1, sy1 = min(w, W - x0), min(h, H - y0)
    if sx1 > sx0 and sy1 > sy0:
        composite_over(dst, src[sy0:sy1, sx0:sx1], x0 + sx0, y0 + sy0)


def rocky_prop():
    """First idle frame of the 96px Rocky sheet (preview only) and the row his feet are on."""
    if not os.path.exists(ROCKY_SHEET):
        return None, 0
    frame = load_png_rgba(ROCKY_SHEET)[0:96, 0:96]
    rows = np.nonzero(frame[..., 3].max(axis=1) > 0)[0]
    return frame, (int(rows.max()) - 5 if len(rows) else 90)      # shadow ellipse sits ~5px below his feet


def place_scene(dst, hull, layout, trophies, rocky, x0, y0):
    paste(dst, hull, x0, y0)
    if layout:
        for name, pod in zip(TROPHIES, layout.get("trophy_pods", [])):
            img = trophies.get(name)
            if img is not None:
                paste(dst, img, x0 + pod["cx"] - TROPHY_PX // 2, y0 + pod["cy"] - TROPHY_PX // 2)
        frame, feet = rocky
        if frame is not None:
            rx = layout["roof_left"] + int((layout["roof_right"] - layout["roof_left"]) * 0.38)
            paste(dst, frame, x0 + rx - 48, y0 + layout["roof_y"] - feet)


def annotate(ann, layout):
    hx, hy, hw, hh = layout["hub_rect"]
    draw_rect(ann, hx, hy, hw, hh, (61, 220, 180))
    ca = layout["controls_anchor"]
    bw, bh = ca["action_bar_w"], ca["action_bar_h"]
    draw_rect(ann, ca["action_bar_cx"] - bw // 2, ca["action_bar_y"] - bh // 2, bw, bh, (90, 200, 255))
    for k in ("minimize", "close"):
        draw_circle(ann, ca[k + "_cx"], ca[k + "_cy"], ca["button_radius"], (90, 200, 255))
    for pod in layout["trophy_pods"]:
        draw_circle(ann, pod["cx"], pod["cy"], pod["radius"], (255, 170, 60))
        ann[pod["cy"], pod["cx"] - 3:pod["cx"] + 4] = (255, 170, 60)
        ann[pod["cy"] - 3:pod["cy"] + 4, pod["cx"]] = (255, 170, 60)
        ann[pod["label_y"], pod["cx"] - 14:pod["cx"] + 15] = (255, 230, 120)
    ry = layout["roof_y"]
    ann[ry, layout["roof_left"]:layout["roof_right"]] = (255, 60, 60)
    ann[ry - 5:ry + 6, layout["roof_left"]] = (255, 60, 60)
    ann[ry - 5:ry + 6, layout["roof_right"] - 1] = (255, 60, 60)
    for u0, u1, v0, v1 in CHANNELS.values():
        draw_rect(ann, u0, v0, u1 - u0, v1 - v0, (230, 80, 230))
    for x, y in ((0, 0), (HULL_W - CORNER, 0), (0, HULL_H - CORNER), (HULL_W - CORNER, HULL_H - CORNER)):
        draw_rect(ann, x, y, CORNER, CORNER, (240, 220, 60))


def build_preview(path, hull, layout, trophies):
    pad, top = 24, 64          # headroom above the canvas: Rocky stands on the roof, above the hull
    pw, ph = HULL_W + 2 * pad, HULL_H + top + pad
    W, H = pw * 2 + pad, ph * 2 + pad
    canvas = np.zeros((H, W, 3), np.uint8)
    canvas[:] = (12, 14, 20)
    rocky = rocky_prop()
    for row, light in ((0, False), (1, True)):
        desk = desktop_background(pw, ph, light=light)
        if hull is not None:
            place_scene(desk, hull, layout, trophies, rocky, pad, top)
        canvas[row * (ph + pad):row * (ph + pad) + ph, 0:pw] = desk
    if hull is not None:
        ann = checker(HULL_W, HULL_H)
        composite_over(ann, hull, 0, 0)
        if layout and "trophy_pods" in layout:
            for name, pod in zip(TROPHIES, layout["trophy_pods"]):
                if trophies.get(name) is not None:
                    paste(ann, trophies[name], pod["cx"] - TROPHY_PX // 2, pod["cy"] - TROPHY_PX // 2)
            annotate(ann, layout)
        canvas[top:top + HULL_H, pw + pad:pw + pad + HULL_W] = ann
        # alpha view: black = alpha 0 (click-through desktop), white = opaque, orange = AA edge
        a = hull[..., 3]
        av = np.zeros((HULL_H, HULL_W, 3), np.uint8)
        av[a == 255] = (235, 235, 235)
        av[(a > 0) & (a < 255)] = (230, 140, 40)
        y1 = ph + pad + top
        canvas[y1:y1 + HULL_H, pw + pad:pw + pad + HULL_W] = av
    with open(path, "wb") as fh:
        fh.write(png_bytes_rgba(canvas))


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


def hull_checks(img, layout, png_bytes):
    a = img[..., 3]
    rgb = img[..., :3].astype(np.float32)
    luma = rgb @ np.array(LUMA, np.float32)
    total = a.size
    stats = {
        "transparent_ratio": round(float((a == 0).sum()) / total, 4),
        "opaque_ratio": round(float((a == 255).sum()) / total, 4),
        "edge_ratio": round(float(((a > 0) & (a < 255)).sum()) / total, 4),
        "png_kb": round(png_bytes / 1024.0, 1),
    }
    ys, xs = np.nonzero(a)
    stats["alpha_bbox"] = [int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1]
    gates = {"transparent_ratio>=0.50": stats["transparent_ratio"] >= 0.50,
             "png<180KB": png_bytes < HULL_MAX_KB * 1024}
    for name, (x, y) in {"top_left": (0, 0), "top_right": (HULL_W - CORNER, 0), "bottom_left": (0, HULL_H - CORNER),
                         "bottom_right": (HULL_W - CORNER, HULL_H - CORNER)}.items():
        r = float((a[y:y + CORNER, x:x + CORNER] == 0).mean())
        stats[f"corner_{name}_transparent"] = round(r, 4)
        gates[f"corner_{name}>=0.75"] = r >= 0.75
    for name, (u0, u1, v0, v1) in CHANNELS.items():
        r = float((a[v0:v1, u0:u1] == 0).mean())
        stats[f"{name}_transparent"] = round(r, 4)
        stats[f"{name}_box"] = [u0, v0, u1 - u0, v1 - v0]
        gates[f"{name}>=0.70"] = r >= 0.70
    yy, xx = np.mgrid[0:HULL_H, 0:HULL_W]
    stats["pods"] = []
    for pod in layout["trophy_pods"]:
        disk = np.hypot(xx - pod["cx"], yy - pod["cy"]) <= pod["radius"]
        opaque = bool((a[disk] == 255).all())
        mean = float(luma[disk].mean())
        stats["pods"].append({"id": pod["id"], "opaque": opaque, "mean_luma": round(mean, 1),
                              "max_luma": round(float(luma[disk].max()), 1)})
        gates[f"pod_{pod['id']}_opaque_dark"] = opaque and mean < 45.0
    hx, hy, hw, hh = layout["hub_rect"]
    hub_a, hub_l = a[hy:hy + hh, hx:hx + hw], luma[hy:hy + hh, hx:hx + hw]
    stats["hub_all_opaque"] = bool((hub_a == 255).all())
    stats["hub_mean_rgb"] = [round(float(c), 1) for c in rgb[hy:hy + hh, hx:hx + hw].reshape(-1, 3).mean(0)]
    stats["hub_mean_luma"] = round(float(hub_l.mean()), 2)
    stats["hub_luma_std"] = round(float(hub_l.std()), 2)
    stats["hub_luma_max"] = round(float(hub_l.max()), 1)
    gates["hub_opaque_dark"] = stats["hub_all_opaque"] and stats["hub_mean_luma"] < 40.0
    ca = layout["controls_anchor"]
    for k in ("minimize", "close"):
        disk = np.hypot(xx - ca[k + "_cx"], yy - ca[k + "_cy"]) <= ca["button_radius"]
        ok = bool((a[disk] == 255).all()) and float(luma[disk].mean()) < 45.0
        stats[f"button_{k}_mean_luma"] = round(float(luma[disk].mean()), 1)
        gates[f"button_{k}_opaque_dark"] = ok
    bw, bh = ca["action_bar_w"], ca["action_bar_h"]
    bx, by = ca["action_bar_cx"] - bw // 2, ca["action_bar_y"] - bh // 2
    gates["action_bar_inside_hub"] = hx <= bx and bx + bw <= hx + hw and hy <= by and by + bh <= hy + hh
    rl, rr, ry = layout["roof_left"], layout["roof_right"], layout["roof_y"]
    stats["roof_row_opaque"] = round(float((a[ry, rl:rr] == 255).mean()), 4)
    gates["roof_solid"] = stats["roof_row_opaque"] == 1.0
    area, box = largest_opaque_rect(a)
    stats["largest_opaque_rect"] = box
    stats["largest_opaque_rect_ratio"] = round(area / total, 4)
    gates["no_big_box(<=12%)"] = area / total <= 0.12
    return stats, gates


def write_hull_png(path, img, budget_kb, truecolor):
    true_bytes = png_bytes_rgba(img)
    chosen, mode, psnr = true_bytes, "rgba8", None
    if not truecolor and len(true_bytes) > budget_kb * 1024:
        t0 = time.time()
        idx, pal = quantize_rgba(img)
        q_bytes = png_bytes_indexed(idx, pal)
        recon = pal[idx]

        def comp(x):     # error of the composite over mid grey (what a viewer would see)
            al = x[..., 3:4].astype(np.float32) / 255.0
            return x[..., :3].astype(np.float32) * al + 96.0 * (1 - al)

        mse = float(((comp(recon) - comp(img)) ** 2).mean())
        psnr = 99.0 if mse == 0 else 10 * math.log10(255.0 ** 2 / mse)
        same_alpha0 = bool(((recon[..., 3] == 0) == (img[..., 3] == 0)).all())
        same_opaque = bool(((recon[..., 3] == 255) == (img[..., 3] == 255)).all())
        print(f"  quantised hull: {len(true_bytes) / 1024:.1f} KB -> {len(q_bytes) / 1024:.1f} KB "
              f"(PSNR {psnr:.2f} dB, alpha0 preserved={same_alpha0}, opaque preserved={same_opaque}, "
              f"{time.time() - t0:.1f}s)")
        if same_alpha0 and same_opaque:
            chosen, mode = q_bytes, "indexed8+tRNS"
    with open(path, "wb") as fh:
        fh.write(chosen)
    return {"bytes": len(chosen), "mode": mode, "rgba8_bytes": len(true_bytes),
            "psnr_db": None if psnr is None else round(psnr, 2)}


# =====================================================================================
def main():
    argv = sys.argv[sys.argv.index("--") + 1:] if "--" in sys.argv else []
    args = parse_args(argv)
    out_dir = os.path.abspath(args.out_dir)
    tro_dir = os.path.join(out_dir, "trophies")
    os.makedirs(tro_dir, exist_ok=True)
    if args.keep_raw:
        os.makedirs(args.keep_raw, exist_ok=True)
    tmp = tempfile.mkdtemp(prefix="blip_a_")
    sc = reset_scene()
    sc.render.engine = "CYCLES"
    dev = setup_device(sc, args.device)
    print(f"Cycles device: {dev}")
    report, gates = {}, {}
    hull = layout = None
    trophies = {}
    layout_path = os.path.join(out_dir, "blip_a_layout.json")
    hull_path = os.path.join(out_dir, "blip_a_hull.png")
    if args.only in ("all", "hull"):
        hull, layout = render_hull(args, sc, tmp)
        report["hull_png"] = write_hull_png(hull_path, hull, args.hull_budget_kb, args.truecolor)
        report["hull_png"]["path"] = os.path.relpath(hull_path, REPO)
        # re-read what was written so every check runs on the shipped bytes
        hull = load_png_rgba(hull_path)
        stats, gates = hull_checks(hull, layout, report["hull_png"]["bytes"])
        layout.update({
            "png": "blip_a_hull.png",
            "alpha": "straight (un-premultiplied); premultiply before UpdateLayeredWindow",
            "camera": {"projection": "orthographic", "pitch_deg": math.degrees(PITCH), "px_per_unit": 1.0 / PIX},
            "pod_shape": {"hexagon": "flat-top", "alcove_circumradius": POD_R_IN, "collar_circumradius": POD_R_OUT},
            "trophy_size": TROPHY_PX,
            "trophies": [f"trophies/{n}.png" for n in TROPHIES],
            "hub_mean_rgb": stats["hub_mean_rgb"],
            "transparent_ratio": stats["transparent_ratio"],
            "corner_transparency": {k[len("corner_"):-len("_transparent")]: v for k, v in stats.items()
                                    if k.startswith("corner_")},
            "channels": {k: {"box": stats[k + "_box"], "transparent": stats[k + "_transparent"]} for k in CHANNELS},
        })
        with open(layout_path, "w") as fh:
            json.dump(layout, fh, indent=2)
            fh.write("\n")
        report["layout"] = {k: layout[k] for k in ("width", "height", "roof_y", "roof_left", "roof_right",
                                                   "hub_rect", "controls_anchor")}
        report["layout"]["trophy_pods"] = [{k: p[k] for k in ("id", "cx", "cy", "radius", "label_y")}
                                           for p in layout["trophy_pods"]]
        report["hull_checks"] = stats
    elif os.path.exists(layout_path):
        with open(layout_path) as fh:
            layout = json.load(fh)
        hull = load_png_rgba(hull_path) if os.path.exists(hull_path) else None
    if args.only in ("all", "trophies"):
        trophies = render_trophies(args, sc, tmp, random.Random(4207))
        report["trophies"] = {}
        for name, img in trophies.items():
            p = os.path.join(tro_dir, f"{name}.png")
            n = save_png_rgba(p, img)
            a = img[..., 3]
            report["trophies"][name] = {"bytes": n, "opaque_ratio": round(float((a == 255).sum()) / a.size, 3),
                                        "transparent_ratio": round(float((a == 0).sum()) / a.size, 3)}
    else:
        for name in TROPHIES:
            p = os.path.join(tro_dir, f"{name}.png")
            if os.path.exists(p):
                trophies[name] = load_png_rgba(p)
    if args.preview:
        build_preview(args.preview, hull, layout, trophies)
        report["preview"] = args.preview
    shutil.rmtree(tmp, ignore_errors=True)
    report["gates"] = gates
    print("BLIP_A_REPORT " + json.dumps(report, indent=2))
    failed = [k for k, ok in gates.items() if not ok]
    if failed:
        print("BLIP_A_GATES FAILED: " + ", ".join(failed))
        if not args.no_gates:
            raise SystemExit(1)
    elif gates:
        print(f"BLIP_A_GATES PASSED ({len(gates)})")


if __name__ == "__main__":
    if not IN_BLENDER:
        _relaunch_in_blender()
    main()
