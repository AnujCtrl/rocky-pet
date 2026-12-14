#!/usr/bin/env python3
"""Model the 2026-movie *Blip-A* (Rocky's Eridian ship) in Blender and render the
non-rectangular ship-window hull plus six trophy icons for the desktop pet.

Usage (either form works; the first re-launches itself inside Blender):

    python3 tools/render_blip_a.py [--out-dir DIR] [--preview PATH] [--only hull|trophies]
    blender -b --factory-startup --python tools/render_blip_a.py -- [--out-dir DIR] ...

Outputs (default ``--out-dir`` = ``assets/ship``):

    blip_a_hull.png          760x480 RGBA, film-transparent Cycles render (straight alpha)
    blip_a_layout.json       pixel layout projected from the 3D geometry (bay, roof, title bar)
    trophies/<id>.png        six 64x64 RGBA trophy icons
    /tmp/blip_a_assets_preview.png   contact sheet: hull over a fake desktop + annotated layout
                                     + the trophies at 1x / 2x

Design
------
* The Win32 shell blits the hull with ``UpdateLayeredWindow(ULW_ALPHA)``, so everything
  outside the ship is ``alpha == 0`` and click-through.  The silhouette is built to be
  anything but a rectangle: six fluted bronze baffle-ribs towering above and below the
  core, sweeping golden filament fields to the left (long, tapered brush) and right
  (open grid lattice, ladder truss, stepped amber crystal shards), stepped strand-bronze
  bulkheads, and a row of central rib-slats running behind the chamber: an open
  colonnade (see-through holes) under the flat crown ledge Rocky walks on, and fluted
  rib ends hanging under the keel.
* Orthographic camera pitched down ``PITCH`` degrees.  Every front face is placed with
  :func:`P` (the inverse of the camera projection), so design pixels map 1:1 onto image
  pixels; the layout JSON re-projects the actual vertices with ``world_to_camera_view``.
* The dark obsidian bay is self-lit with a faint vertical gradient so it renders as a
  near-uniform, low-noise surface the Rust UI can set text on.
* PNGs are written by a small numpy/zlib encoder (adaptive per-row filters).  If the hull
  exceeds ``--hull-budget-kb`` it is palette-quantised (k-means in premultiplied RGBA,
  opaque and edge pixels quantised separately so interiors stay exactly opaque) and
  written as indexed PNG + tRNS, which ``png::Transformations::normalize_to_color8()``
  expands back to RGBA8.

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

HULL_W, HULL_H = 760, 480
TROPHY_PX = 64
# Same order as rocky_core::io::TrophyId.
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
    p.add_argument("--only", choices=("all", "hull", "trophies"), default="all")
    p.add_argument("--samples", type=int, default=1024, help="Cycles samples for the hull")
    p.add_argument("--trophy-samples", type=int, default=1024, help="Cycles samples per trophy")
    p.add_argument("--device", choices=("auto", "cpu"), default="auto", help="auto = OptiX/CUDA/HIP if present")
    p.add_argument("--hull-budget-kb", type=float, default=240.0, help="quantise the hull PNG above this size")
    p.add_argument("--truecolor", action="store_true", help="never palette-quantise the hull")
    p.add_argument("--keep-raw", default="", help="also copy the raw Blender renders into this directory")
    p.add_argument("--blender", default="blender", help="blender executable when launched from plain python")
    return p.parse_args(argv)


def _relaunch_in_blender():
    args = parse_args(sys.argv[1:])
    cmd = [args.blender, "-b", "--factory-startup", "--python", os.path.abspath(__file__), "--"] + sys.argv[1:]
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


CX = 388                                        # core centre (u); left wing a bit longer
OPEN = (CX - 231, 106, CX + 231, 440)           # bay opening in the frame (front face, y=0)
OPEN_CH = 16
GLASS_Y = 0.10                                  # glass sits recessed behind the frame face
FRAME = (CX - 243, 98, CX + 243, 454)
FRAME_CH = 26
FRAME_Y = (0.0, 0.55)
FLANGE = [(CX - 212, 64), (CX + 212, 64), (CX + 232, 100), (CX - 232, 100)]
FLANGE_Y = (-0.05, 0.45)
LEDGE = [(CX - 246, 30), (CX + 246, 30), (CX + 252, 36), (CX + 246, 42), (CX - 246, 42), (CX - 252, 36)]
LEDGE_Y = (-0.16, 0.34)
KEEL = [(CX - 150, 454), (CX + 150, 454), (CX + 132, 464), (CX - 132, 464)]
# central rib-slats running behind the chamber: an open colonnade between the title flange
# and the crown ledge, and fluted rib ends hanging under the keel (same x positions)
SLAT_U = [CX - 220 + 55 * k for k in range(9)]
SLAT_W = 13
SLAT_BOTTOMS = [470, 477, 471, 475, None, 476, 472, 477, 468]

# name, u0, u1, v_top, v_bottom, front y, depth, flutes, capital style
# Slab-ribs with see-through gaps between them, as in the film's rib stack.
RIBS = [
    ("L1", 121, 145, 14, 474, -0.30, 0.42, 3, "step"),
    ("L2", 97, 113, 34, 460, -0.12, 0.40, 2, "slant_l"),
    ("L3", 77, 89, 70, 446, 0.06, 0.36, 1, "point"),
    ("R1", 631, 655, 22, 470, -0.30, 0.42, 3, "step"),
    ("R2", 663, 679, 46, 452, -0.12, 0.40, 2, "slant_r"),
    ("R3", 687, 699, 88, 436, 0.06, 0.36, 1, "point"),
]
# stepped strand-bronze bulkheads behind the rib stacks: u0, v0, u1, v1, y0, y1, steps, outer side
BULKHEADS = [
    (62, 150, 150, 330, 0.50, 0.90, 3, "left"),
    (626, 150, 714, 330, 0.50, 0.90, 3, "right"),
]
# filament fields: side, v centre, half height, outer tip u, inner (hidden) u, count
BANDS = [
    ("L", 108, 70, 2, 150, 220),
    ("L", 368, 66, 6, 150, 200),
    ("R", 110, 60, 757, 626, 120),
    ("R", 362, 56, 753, 626, 108),
]
# right wing: open grid lattice (vertical posts x horizontal chords) per band
LATTICE_POSTS = (713, 724, 735, 746)
# slanted, stepped amber crystal shards on the right
FINS = [
    [(708, 74), (742, 74), (757, 84), (723, 84)],
    [(708, 92), (734, 92), (748, 101), (722, 101)],
    [(708, 109), (727, 109), (739, 117), (720, 117)],
    [(708, 345), (727, 345), (739, 353), (720, 353)],
    [(708, 361), (734, 361), (748, 370), (722, 370)],
    [(708, 378), (742, 378), (757, 388), (723, 388)],
]
LADDER = (702, 708, 58, 418)   # rail u0, rail u1, v top, v bottom


def octagon(rect, ch):
    u0, v0, u1, v1 = rect
    return [(u0 + ch, v0), (u1 - ch, v0), (u1, v0 + ch), (u1, v1 - ch),
            (u1 - ch, v1), (u0 + ch, v1), (u0, v1 - ch), (u0, v0 + ch)]


def expand(rect, d):
    return (rect[0] - d, rect[1] - d, rect[2] + d, rect[3] + d)


def stair_poly(u0, v0, u1, v1, steps, side, sw=7, sh=9):
    """Rectangle whose outer (left/right) corners are cut into a staircase."""
    pts = [(u1, v0)]
    for i in range(steps):
        x = u0 + (steps - i) * sw
        pts += [(x, v0 + i * sh), (x - sw, v0 + i * sh)]
    pts.append((u0, v0 + steps * sh))
    pts.append((u0, v1 - steps * sh))
    for i in range(steps):
        x = u0 + i * sw
        pts += [(x, v1 - (steps - i) * sh), (x + sw, v1 - (steps - i) * sh)]
    pts += [(u0 + steps * sw, v1), (u1, v1)]
    clean = []
    for p in pts:
        if not clean or (abs(p[0] - clean[-1][0]) > 1e-6 or abs(p[1] - clean[-1][1]) > 1e-6):
            clean.append(p)
    if side == "right":
        clean = [(u0 + u1 - u, v) for u, v in clean]
    return clean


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
        att = me.attributes.new("var", "FLOAT", "FACE")
        att.data.foreach_set("value", self.var)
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
BAY_TOP_GREY, BAY_BOTTOM_GREY = 17.0, 11.0        # target display values of the bay glass
BAY_TINT = (0.96, 0.95, 1.10)                       # cool obsidian


def hull_materials(bay_emit):
    gold = (0.80, 0.55, 0.20)
    top = tuple(bay_emit[0] * t for t in BAY_TINT)
    bottom = tuple(bay_emit[1] * t for t in BAY_TINT)
    verd = (0.05, 0.25, 0.18)
    return {
        "rib": mat_bronze("rib_bronze", (0.66, 0.45, 0.19), (0.30, 0.18, 0.07), gold, verd,
                          rough_lo=0.15, rough_hi=0.3, streak=0.6, verd_amt=0.1),
        "frame": mat_bronze("frame_bronze", (0.46, 0.30, 0.12), (0.20, 0.12, 0.05), gold, verd,
                            rough_lo=0.24, rough_hi=0.42, streak=0.35, verd_amt=0.12),
        "trim": mat_bronze("trim_bronze", (0.62, 0.40, 0.16), (0.30, 0.18, 0.07), (0.95, 0.70, 0.30), verd,
                           rough_lo=0.18, rough_hi=0.36, streak=0.5, verd_amt=0.06, bump=0.2),
        "strand": mat_bronze("strand_bronze", (0.34, 0.21, 0.08), (0.10, 0.06, 0.025), (0.80, 0.55, 0.20),
                             verd, rough_lo=0.26, rough_hi=0.5, streak=1.0, verd_amt=0.08, hammer=0.1, bump=0.8),
        "stone": mat_stone("crown_stone", (0.030, 0.026, 0.022), (0.075, 0.058, 0.042), rough=0.72,
                           streak=0.35, gold=(0.45, 0.30, 0.12)),
        "flange": mat_stone("flange_stone", (0.020, 0.018, 0.016), (0.034, 0.029, 0.025), rough=0.6,
                            bump=0.08, scale=3.0, spec=0.25),
        "glass": mat_obsidian("bay_obsidian", top, bottom, Z(OPEN[1], GLASS_Y), Z(OPEN[3], GLASS_Y),
                              X(OPEN[0]), X(OPEN[2])),
        "inlay": mat_emit("xenonite_inlay", (0.03, 0.16, 0.13), (0.10, 0.50, 0.38), 0.55),
        "gem": mat_emit("xenonite_gem", (0.04, 0.22, 0.18), (0.12, 0.70, 0.52), 1.3, rough=0.12),
        "fil": mat_filament("filament_gold", (0.78, 0.56, 0.22), (1.0, 0.56, 0.16), 0.03, 0.42, rough=0.32),
        "fil_dim": mat_filament("filament_bronze", (0.40, 0.26, 0.09), (0.9, 0.45, 0.12), 0.0, 0.12, rough=0.4),
        "fin": mat_crystal("amber_fin", (0.88, 0.50, 0.13), (1.0, 0.45, 0.10), 0.14, trans=0.5, rough=0.06),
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


def capital_poly(kind, u0, u1, v):
    o = 3
    if kind == "step":
        return [(u0 - o, v + 12), (u0 - o, v + 4), (u0 + 4, v + 4), (u0 + 4, v), (u1 - 4, v), (u1 - 4, v + 4),
                (u1 + o, v + 4), (u1 + o, v + 12)]
    if kind == "slant_l":
        return [(u0 - o, v + 12), (u0 - o, v), (u1 + o, v + 8), (u1 + o, v + 12)]
    if kind == "slant_r":
        return [(u0 - o, v + 12), (u0 - o, v + 8), (u1 + o, v), (u1 + o, v + 12)]
    mid = (u0 + u1) / 2.0
    return [(u0 - o, v + 12), (u0 - o, v + 7), (mid, v), (u1 + o, v + 7), (u1 + o, v + 12)]


def foot_poly(u0, u1, v_bot, pointed=False):
    if pointed:
        mid = (u0 + u1) / 2.0
        return [(u0 - 2, v_bot - 12), (u1 + 2, v_bot - 12), (u1 + 2, v_bot - 6), (mid, v_bot), (u0 - 2, v_bot - 6)]
    return [(u0 - 2, v_bot - 9), (u1 + 2, v_bot - 9), (u1 + 2, v_bot - 3), (u1 - 3, v_bot), (u0 + 3, v_bot),
            (u0 - 2, v_bot - 3)]


def build_hull(M, rng):
    info = {}
    # --- obsidian bay glass, frame, inlay, flange, ledge, keel -----------------------
    mb = MB()
    mb.prism_uv(octagon(expand(OPEN, 8), OPEN_CH + 6), GLASS_Y, GLASS_Y + 0.04)
    mb.build("bay_glass", [M["glass"]])

    mb = MB()
    mb.ring_uv(octagon(FRAME, FRAME_CH), octagon(OPEN, OPEN_CH), *FRAME_Y)
    mb.build("bay_frame", [M["frame"]], bevel=0.014)

    mb = MB()
    mb.ring_uv(octagon(expand(OPEN, 4.5), OPEN_CH + 2), octagon(expand(OPEN, 2.5), OPEN_CH + 1), -0.006, 0.02)
    mb.build("bay_inlay", [M["inlay"]])

    mb = MB()
    mb.prism_uv(FLANGE, *FLANGE_Y)
    mb.build("title_flange", [M["flange"]], bevel=0.012)

    mb = MB()
    mb.prism_uv(LEDGE, *LEDGE_Y)
    mb.build("crown_ledge", [M["stone"]], bevel=0.012)

    mb = MB()
    mb.prism_uv(KEEL, -0.02, 0.42)
    mb.prism_uv([(CX - 70, 464), (CX + 70, 464), (CX + 60, 470), (CX - 60, 470)], 0.05, 0.4)
    mb.build("keel", [M["stone"]], bevel=0.012)

    mb = MB()
    mb.gem_uv([(CX, 454), (CX + 7, 460), (CX, 467), (CX - 7, 460)], -0.04, 0.1, 0.05)
    mb.build("keel_gem", [M["gem"]])

    # --- trims and hex rivets ---------------------------------------------------------
    mb = MB()
    mb.prism_uv([(CX - 236, 99), (CX + 236, 99), (CX + 236, 102), (CX - 236, 102)], -0.08, 0.3)
    mb.prism_uv([(CX - 244, 40), (CX + 244, 40), (CX + 244, 44), (CX - 244, 44)], LEDGE_Y[0] - 0.02, LEDGE_Y[0] + 0.2)
    for i in range(9):
        u = CX - 200 + 50 * i
        hexpts = [(u + 2.8 * math.cos(a), 447 + 2.8 * math.sin(a)) for a in
                  (math.pi / 3 * k + math.pi / 6 for k in range(6))]
        mb.prism_uv(hexpts, -0.035, 0.01)
    for u in (CX - 222, CX + 222):
        hexpts = [(u + 3.2 * math.cos(a), 84 + 3.2 * math.sin(a)) for a in
                  (math.pi / 3 * k + math.pi / 6 for k in range(6))]
        mb.prism_uv(hexpts, FLANGE_Y[0] - 0.035, FLANGE_Y[0] + 0.01)
    mb.build("trims", [M["trim"]], bevel=0.008)

    # --- fluted bronze baffle-ribs ----------------------------------------------------
    mb = MB()
    for name, u0, u1, vt, vb, yf, depth, flutes, cap in RIBS:
        sect = fluted_section(X(u0), X(u1), yf, depth, flutes)
        mb.column(sect, Z(vb - 8, yf), Z(vt + 11, yf))
        mb.prism_uv(capital_poly(cap, u0, u1, vt), yf - 0.03, yf + depth + 0.03)
        mb.prism_uv(foot_poly(u0, u1, vb), yf - 0.03, yf + depth + 0.03)
        # mid-height collar bands (stepped bulkhead rings)
        for vc in (vt + (vb - vt) * 0.33, vt + (vb - vt) * 0.71):
            mb.prism_uv([(u0 - 2, vc), (u1 + 2, vc), (u1 + 2, vc + 6), (u0 - 2, vc + 6)], yf - 0.02, yf + depth)
    for uc, vb in zip(SLAT_U, SLAT_BOTTOMS):
        u0, u1 = uc - SLAT_W / 2.0, uc + SLAT_W / 2.0
        # upper slat: from behind the flange up under the crown ledge (open gaps between)
        yf, depth = -0.02, 0.30
        sect = fluted_section(X(u0), X(u1), yf, depth, 1)
        mb.column(sect, Z(FLANGE[0][1] + 6, yf), Z(LEDGE[3][1] - 2, yf))
        mb.prism_uv([(u0 - 2, LEDGE[3][1]), (u1 + 2, LEDGE[3][1]), (u1 + 2, LEDGE[3][1] + 4),
                     (u0 - 2, LEDGE[3][1] + 4)], yf - 0.02, yf + depth + 0.02)
        if vb is None:
            continue
        # lower rib end hanging under the frame / keel
        yf, depth = 0.6, 0.25
        sect = fluted_section(X(u0), X(u1), yf, depth, 1)
        mb.column(sect, Z(vb - 10, yf), Z(380, yf))
        mb.prism_uv(foot_poly(u0, u1, vb, pointed=True), yf - 0.02, yf + depth + 0.02)
    mb.build("baffle_ribs", [M["rib"]], bevel=0.012)

    # --- stepped strand-bronze bulkheads ---------------------------------------------
    mb = MB()
    for u0, v0, u1, v1, y0, y1, steps, side in BULKHEADS:
        mb.prism_uv(stair_poly(u0, v0, u1, v1, steps, side), y0, y1)
    mb.build("bulkheads", [M["strand"]], bevel=0.01)

    # --- golden filament fields, needles, trusses, ladder, crystal fins ----------------
    mb = MB()
    for side, vc, half, tip, inner, count in BANDS:
        for i in range(count):
            d = min(1.0, abs(rng.gauss(0.0, 0.5)))
            v = vc + (1 if rng.random() < 0.5 else -1) * d * half
            reach = (70 if side == "L" else 40) * d ** 1.5 + rng.uniform(0, 14)
            if rng.random() < 0.25:
                reach += rng.uniform(0, 40 if side == "L" else 20)     # ragged, brushy tips
            front = rng.random() < 0.16      # weave in front of the outer ribs (never in front of L1/R1)
            y = rng.uniform(-0.26, -0.12) if front else rng.uniform(0.25, 1.35)
            hide = front or v < 62      # end behind L1/R1 so nothing pokes into the roof air
            if side == "L":
                ua = tip + reach
                ub = rng.uniform(124, 141) if hide else inner + rng.uniform(0, 18)
            else:
                ua = rng.uniform(635, 652) if hide else inner - rng.uniform(0, 18)
                ub = tip - reach
            if ub - ua < 6:
                continue
            t = rng.choice((0.55, 0.65, 0.75, 0.85, 0.95, 1.1, 1.3, 1.7)) * PIX
            tilt = rng.uniform(-2.0, 2.0)
            bright = rng.random() < 0.7
            mb.beam(P(ua, v + tilt, y), P(ub, v - tilt, y), t, t * 1.4, mat=0 if bright else 1, var=rng.random())
        # diagonal needles scratching across the field
        for i in range(max(3, count // 14)):
            ang = math.radians(rng.choice((-1, 1)) * rng.uniform(4, 14))
            length = rng.uniform(40, 100) if side == "L" else rng.uniform(30, 60)
            v = vc + rng.uniform(-0.7, 0.7) * half
            if side == "L":
                ua = tip + rng.uniform(8, 40)
                ub = ua + length
            else:
                ub = tip - rng.uniform(4, 22)
                ua = ub - length
            dv = math.tan(ang) * length / 2
            y = rng.uniform(0.3, 1.2)
            mb.beam(P(ua, v - dv, y), P(ub, v + dv, y), 0.9 * PIX, 1.2 * PIX, mat=0, var=rng.uniform(0.3, 1.0))
    # open Warren trusses in the left fields
    for vc, half, posts in ((112, 54, (20, 42)), (364, 48, (28, 48))):
        top, bot = vc - half * 0.78, vc + half * 0.78
        for u in posts:
            mb.beam(P(u, top, 0.7), P(u, bot, 0.7), 1.4 * PIX, 1.4 * PIX, mat=0, var=0.6)
        mb.beam(P(posts[0], top, 0.72), P(posts[1], bot, 0.72), 1.0 * PIX, 1.0 * PIX, mat=1, var=0.5)
        mb.beam(P(posts[0], bot, 0.74), P(posts[1], top, 0.74), 1.0 * PIX, 1.0 * PIX, mat=1, var=0.5)
        mb.beam(P(posts[1], top, 0.72), P(posts[1] + 22, bot, 0.72), 1.0 * PIX, 1.0 * PIX, mat=1, var=0.4)
    # open grid lattice on the right wing
    for side, vc, half, tip, inner, count in BANDS:
        if side != "R":
            continue
        top, bot = vc - half * 0.82, vc + half * 0.82
        for k, u in enumerate(LATTICE_POSTS):
            shrink = half * 0.12 * k
            mb.beam(P(u, top + shrink, 0.45), P(u, bot - shrink, 0.45), 1.1 * PIX, 1.1 * PIX, mat=0, var=0.35)
        for f in (0.0, 0.5, 1.0):
            vv = top + (bot - top) * f
            mb.beam(P(LADDER[1], vv, 0.47), P(LATTICE_POSTS[-1] + 4, vv, 0.47), 0.9 * PIX, 0.9 * PIX, mat=1, var=0.6)
        mb.beam(P(LATTICE_POSTS[0], top, 0.5), P(LATTICE_POSTS[2], bot, 0.5), 0.8 * PIX, 0.8 * PIX, mat=1, var=0.5)
    # the ladder truss on the right (a nod to the movie's lattice ladder)
    lu0, lu1, lvt, lvb = LADDER
    for u in (lu0, lu1):
        mb.beam(P(u, lvt, 0.3), P(u, lvb, 0.3), 1.3 * PIX, 1.3 * PIX, mat=1, var=0.9)
    v = lvt + 4
    while v < lvb - 2:
        mb.beam(P(lu0, v, 0.31), P(lu1, v, 0.31), 1.1 * PIX, 1.1 * PIX, mat=1, var=0.7)
        v += 7
    mb.build("filaments", [M["fil"], M["fil_dim"]])

    mb = MB()
    for poly in FINS:
        mb.gem_uv(poly, -0.20, -0.16, 0.06)
    mb.build("crystal_fins", [M["fin"]])

    # --- record the design geometry the layout is projected from --------------------
    info["opening_front"] = [P(u, v, FRAME_Y[0]) for u, v in octagon(OPEN, OPEN_CH)]
    # where the opening's inner walls meet the recessed glass: same x/z, pushed back in depth
    info["opening_glass"] = [P(u, v, FRAME_Y[0]) + Vector((0, GLASS_Y - FRAME_Y[0], 0))
                             for u, v in octagon(OPEN, OPEN_CH)]
    info["flange_front"] = [P(u, v, FLANGE_Y[0]) for u, v in FLANGE]
    zl = Z(LEDGE[0][1], LEDGE_Y[0])
    info["ledge_top_front"] = [Vector((X(u), LEDGE_Y[0], zl)) for u in (LEDGE[0][0], LEDGE[1][0])]
    info["ledge_top_back"] = [Vector((X(u), LEDGE_Y[1], zl)) for u in (LEDGE[0][0], LEDGE[1][0])]
    l1 = next(r for r in RIBS if r[0] == "L1")
    r1 = next(r for r in RIBS if r[0] == "R1")
    info["rib_l1_inner"] = P(l1[2] + 3, LEDGE[0][1], l1[5])   # capital/collar overhang = 3px
    info["rib_r1_inner"] = P(r1[1] - 3, LEDGE[0][1], r1[5])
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


def hull_layout(sc, cam, info):
    sc.render.resolution_x, sc.render.resolution_y = HULL_W, HULL_H
    bpy.context.view_layer.update()
    # self-check: the design-space helper P() must agree with the real camera projection
    for u, v, y in ((0, 0, 0.0), (760, 480, 0.7), (CX, 51, -0.16), (123, 400, 1.3)):
        pu, pv = project(sc, cam, P(u, v, y))
        assert abs(pu - u) < 1e-3 and abs(pv - v) < 1e-3, (u, v, y, pu, pv)

    def bbox(points):
        pts = [project(sc, cam, p) for p in points]
        us, vs = [p[0] for p in pts], [p[1] for p in pts]
        return min(us), min(vs), max(us), max(vs), pts

    f0, f1 = bbox(info["opening_front"]), bbox(info["opening_glass"])
    # visible glass = opening at the frame face AND at the glass plane (the sill shows below)
    vu0, vv0 = max(f0[0], f1[0]), max(f0[1], f1[1])
    vu1, vv1 = min(f0[2], f1[2]), min(f0[3], f1[3])
    inset = math.ceil(OPEN_CH / 2.0) + 2          # chamfered corners + frame bevel
    bx0, by0 = math.ceil(vu0 + inset), math.ceil(vv0 + inset)
    bx1, by1 = math.floor(vu1 - inset), math.floor(vv1 - inset)
    outline = [[round(u, 1), round(min(max(v, vv0), vv1), 1)] for u, v in f0[4]]

    fl = bbox(info["flange_front"])
    top_u0, top_u1 = fl[4][0][0], fl[4][1][0]
    tins = 6
    tx0, ty0 = math.ceil(max(top_u0, fl[0]) + tins), math.ceil(fl[1] + 5)
    tx1, ty1 = math.floor(min(top_u1, fl[2]) - tins), math.floor(fl[3] - 5)

    front = [project(sc, cam, p) for p in info["ledge_top_front"]]
    back = [project(sc, cam, p) for p in info["ledge_top_back"]]
    roof_front, roof_back = front[0][1], back[0][1]
    l_in = project(sc, cam, info["rib_l1_inner"])[0]
    r_in = project(sc, cam, info["rib_r1_inner"])[0]
    # walkable span (pixel-edge coordinates) with 1px clearance from the rib capitals
    roof_left = math.ceil(max(front[0][0], back[0][0], l_in)) + 1
    roof_right = math.floor(min(front[1][0], back[1][0], r_in)) - 1
    return {
        "width": HULL_W,
        "height": HULL_H,
        "roof_y": int(round((roof_front + roof_back) / 2.0)),
        "roof_left": roof_left,
        "roof_right": roof_right,
        "roof_front_y": round(roof_front, 2),
        "roof_back_y": round(roof_back, 2),
        "bay_rect": [bx0, by0, bx1 - bx0, by1 - by0],
        "bay_outline": outline,
        "bay_chamfer_px": OPEN_CH,
        "title_bar_rect": [tx0, ty0, tx1 - tx0, ty1 - ty0],
    }


def render_hull(args, sc, tmp, rng):
    clear_objects()
    setup_render(sc, args.samples, filter_width=1.2, denoise=True)
    bay_emit = calibrate_emission(sc, tmp, [BAY_TOP_GREY, BAY_BOTTOM_GREY])
    M = hull_materials(bay_emit)
    info = build_hull(M, rng)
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
def desktop_background(w, h):
    yy, xx = np.mgrid[0:h, 0:w].astype(np.float32)
    t = yy / max(1, h - 1)
    top, bot = np.array([22, 40, 78], np.float32), np.array([7, 13, 30], np.float32)
    img = top * (1 - t[..., None]) + bot * t[..., None]
    blob = np.exp(-(((xx - w * 0.72) / (w * 0.35)) ** 2 + ((yy - h * 0.25) / (h * 0.4)) ** 2))
    img += blob[..., None] * np.array([30, 46, 80], np.float32)
    stripes = ((xx + yy) // 18 % 2 == 0).astype(np.float32)
    img += stripes[..., None] * 6.0
    for i in range(5):    # fake desktop icons so the click-through gaps are obvious
        y0 = 30 + i * 70
        img[y0:y0 + 40, 14:54] = (img[y0:y0 + 40, 14:54] * 0.3 + np.array([180, 190, 210]) * 0.7)
    img[h - 30:h] = np.array([16, 18, 24], np.float32)   # taskbar
    return np.clip(img, 0, 255).astype(np.uint8)


def checker(w, h, s=8):
    yy, xx = np.mgrid[0:h, 0:w]
    c = ((xx // s + yy // s) % 2).astype(np.uint8)
    img = np.where(c[..., None] == 1, np.uint8(70), np.uint8(48))
    return np.repeat(img, 3, axis=2)


def draw_rect(img, x, y, w, h, color):
    img[y, x:x + w] = color
    img[y + h - 1, x:x + w] = color
    img[y:y + h, x] = color
    img[y:y + h, x + w - 1] = color


def build_preview(path, hull, layout, trophies):
    pad = 24
    W = pad * 3 + HULL_W * 2
    tro_h = TROPHY_PX * 2 + pad * 3 + TROPHY_PX
    H = pad * 2 + HULL_H + tro_h
    canvas = np.zeros((H, W, 3), np.uint8)
    canvas[:] = (12, 14, 20)
    if hull is not None:
        desk = desktop_background(HULL_W + 2 * pad, HULL_H + 2 * pad)
        composite_over(desk, hull, pad, pad)
        canvas[0:HULL_H + 2 * pad, 0:HULL_W + 2 * pad] = desk
        ann = checker(HULL_W, HULL_H)
        composite_over(ann, hull, 0, 0)
        if layout:
            bx, by, bw, bh = layout["bay_rect"]
            draw_rect(ann, bx, by, bw, bh, (61, 220, 180))
            tx, ty, tw, th = layout["title_bar_rect"]
            draw_rect(ann, tx, ty, tw, th, (240, 170, 70))
            ry = layout["roof_y"]
            ann[ry, layout["roof_left"]:layout["roof_right"]] = (255, 60, 60)
            ann[ry - 4:ry + 5, layout["roof_left"]] = (255, 60, 60)
            ann[ry - 4:ry + 5, layout["roof_right"] - 1] = (255, 60, 60)
        x0 = pad * 2 + HULL_W
        canvas[pad:pad + HULL_H, x0:x0 + HULL_W] = ann
    y0 = HULL_H + pad * 2 + 8
    if trophies:
        bay = np.array([18, 16, 17], np.uint8)
        strip_w = len(TROPHIES) * (TROPHY_PX * 2 + pad) + pad
        canvas[y0:y0 + tro_h - 8, pad:pad + strip_w] = bay
        for i, name in enumerate(TROPHIES):
            img = trophies.get(name)
            if img is None:
                continue
            big = img.repeat(2, axis=0).repeat(2, axis=1)
            xx = pad * 2 + i * (TROPHY_PX * 2 + pad)
            composite_over(canvas, big, xx, y0 + pad // 2)
            composite_over(canvas, img, xx + TROPHY_PX // 2, y0 + pad + TROPHY_PX * 2)
        # same row again over the fake desktop
        dx = pad * 2 + strip_w
        desk = desktop_background(W - dx - pad, tro_h - 8)
        for i, name in enumerate(TROPHIES):
            img = trophies.get(name)
            if img is None:
                continue
            col, row = i % 3, i // 3
            xx, yy = 12 + col * (TROPHY_PX + 16), 12 + row * (TROPHY_PX + 16)
            if xx + TROPHY_PX <= desk.shape[1] and yy + TROPHY_PX <= desk.shape[0]:
                composite_over(desk, img, xx, yy)
        canvas[y0:y0 + tro_h - 8, dx:dx + desk.shape[1]] = desk
    with open(path, "wb") as fh:
        fh.write(png_bytes_rgba(canvas))


def enclosed_transparency(alpha):
    """Fully transparent pixels NOT reachable from the image border: true see-through holes."""
    clear = alpha == 0
    reach = np.zeros_like(clear)
    reach[0], reach[-1], reach[:, 0], reach[:, -1] = clear[0], clear[-1], clear[:, 0], clear[:, -1]
    while True:
        grow = reach.copy()
        grow[1:] |= reach[:-1]
        grow[:-1] |= reach[1:]
        grow[:, 1:] |= reach[:, :-1]
        grow[:, :-1] |= reach[:, 1:]
        grow &= clear
        if (grow == reach).all():
            return clear & ~reach
        reach = grow


def hull_checks(img, layout):
    a = img[..., 3]
    total = a.size
    stats = {
        "transparent_ratio": round(float((a == 0).sum()) / total, 4),
        "opaque_ratio": round(float((a == 255).sum()) / total, 4),
        "edge_ratio": round(float(((a > 0) & (a < 255)).sum()) / total, 4),
    }
    ys, xs = np.nonzero(a)
    stats["alpha_bbox"] = [int(xs.min()), int(ys.min()), int(xs.max()) + 1, int(ys.max()) + 1]
    # click-through gaps inside the filament wings
    for name, (x0, x1, y0, y1) in {"left_wing": (0, 58, 50, 420), "right_wing": (716, 760, 60, 410)}.items():
        sub = a[y0:y1, x0:x1]
        stats[name + "_transparent_ratio"] = round(float((sub == 0).sum()) / sub.size, 4)
    holes = enclosed_transparency(a)
    stats["enclosed_hole_px"] = int(holes.sum())
    colon = holes[int(LEDGE[3][1]):int(FLANGE[0][1]), SLAT_U[0]:SLAT_U[-1]]
    stats["colonnade_hole_px"] = int(colon.sum())
    bx, by, bw, bh = layout["bay_rect"]
    bay = img[by:by + bh, bx:bx + bw].astype(np.float32)
    lum = bay[..., :3] @ np.array([0.2126, 0.7152, 0.0722], np.float32)
    stats["bay_all_opaque"] = bool((bay[..., 3] == 255).all())
    stats["bay_mean_rgb"] = [round(float(c), 1) for c in bay[..., :3].reshape(-1, 3).mean(0)]
    stats["bay_luma_std"] = round(float(lum.std()), 2)
    stats["bay_luma_max"] = round(float(lum.max()), 1)
    stats["bay_luma_min"] = round(float(lum.min()), 1)
    rl, rr, rb = layout["roof_left"], layout["roof_right"], int(math.floor(layout["roof_back_y"]))
    above = a[: max(0, rb - 1), rl:rr]
    stats["air_above_roof_clear"] = bool((above == 0).all())
    stats["air_above_roof_opaque_px"] = int((above > 0).sum())
    return stats


def write_hull_png(path, img, budget_kb, truecolor):
    true_bytes = png_bytes_rgba(img)
    chosen, mode, psnr = true_bytes, "rgba8", None
    if not truecolor and len(true_bytes) > budget_kb * 1024:
        t0 = time.time()
        idx, pal = quantize_rgba(img)
        q_bytes = png_bytes_indexed(idx, pal)
        recon = pal[idx]
        # error of the composite over mid grey (what a viewer would see)
        def comp(x):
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
    rng = random.Random(4207)
    report = {}
    hull = layout = None
    trophies = {}
    layout_path = os.path.join(out_dir, "blip_a_layout.json")
    if args.only in ("all", "hull"):
        hull, layout = render_hull(args, sc, tmp, rng)
        hull_path = os.path.join(out_dir, "blip_a_hull.png")
        report["hull_png"] = write_hull_png(hull_path, hull, args.hull_budget_kb, args.truecolor)
        report["hull_png"]["path"] = os.path.relpath(hull_path, REPO)
        # re-read what was written so every check runs on the shipped bytes
        hull = load_png_rgba(hull_path)
        stats = hull_checks(hull, layout)
        layout.update({
            "png": "blip_a_hull.png",
            "alpha": "straight (un-premultiplied); premultiply before UpdateLayeredWindow",
            "camera": {"projection": "orthographic", "pitch_deg": math.degrees(PITCH), "px_per_unit": 1.0 / PIX},
            "trophy_size": TROPHY_PX,
            "trophies": [f"trophies/{n}.png" for n in TROPHIES],
            "bay_mean_rgb": stats["bay_mean_rgb"],
            "transparent_ratio": stats["transparent_ratio"],
        })
        with open(layout_path, "w") as fh:
            json.dump(layout, fh, indent=2)
            fh.write("\n")
        report["layout"] = {k: layout[k] for k in ("width", "height", "roof_y", "roof_left", "roof_right",
                                                   "bay_rect", "title_bar_rect")}
        report["hull_checks"] = stats
    elif os.path.exists(layout_path):
        with open(layout_path) as fh:
            layout = json.load(fh)
        hp = os.path.join(out_dir, "blip_a_hull.png")
        hull = load_png_rgba(hp) if os.path.exists(hp) else None
    if args.only in ("all", "trophies"):
        trophies = render_trophies(args, sc, tmp, rng)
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
    print("BLIP_A_REPORT " + json.dumps(report, indent=2))


if __name__ == "__main__":
    if not IN_BLENDER:
        _relaunch_in_blender()
    main()
