#!/usr/bin/env python3
"""Turn 3:4 Nano Banana composite sheets into Rocky sprite sheets + decoded audio.

A composite sheet (W x H with H = 4/3 * W) holds two things stacked vertically:

* top 75%    -- a 3x3 transparent sprite sheet (9 frames, row-major)
* bottom 25% -- an Inferno (or Magma) colormapped STFT magnitude spectrogram:
                time on X, *logarithmic* frequency on Y (fmax at the top edge,
                fmin at the bottom edge), intensity linear in dB.

For ``rocky_<emotion>.png`` this tool writes

* ``<assets>/emotions/<emotion>.png`` -- the clean 3x3 sprite sheet
* ``<assets>/sounds/<emotion>.wav``   -- audio rebuilt from the spectrogram
  (inverse colormap -> dB -> linear magnitude -> log-to-linear frequency
  resampling -> Griffin-Lim phase reconstruction -> 16-bit mono PCM).

Everything runs on NumPy plus an image reader: Pillow when installed,
otherwise PyQt6's ``QImage`` (already a dependency of the app), so it works in
the project's existing virtualenv with no extra packages.

Examples::

    python tools/process_sheets.py assets_raw/rocky_excited.png
    python tools/process_sheets.py --batch assets_raw/
    python tools/process_sheets.py assets_raw/rocky_sad.png --assets-dir /tmp/out \\
        --duration 2.5 --cell-size 192 --trim-cells

The module is importable too (tests do ``import process_sheets``).
"""

from __future__ import annotations

import argparse
import sys
import wave
from dataclasses import dataclass
from pathlib import Path

import numpy as np


REPO_ROOT = Path(__file__).resolve().parents[1]
DEFAULT_ASSETS_DIR = REPO_ROOT / "src" / "rocky_pet" / "assets"

SPRITE_FRACTION = 0.75  # top 75% of the composite is the sprite sheet
EMOTION_PREFIX = "rocky_"

# 4-way isometric sheets copied as-is (after normalization) in --batch mode:
# raw file name -> (asset file name, columns, rows)
ISO_SHEETS = {
    "idle_iso.png": ("idle.png", 4, 4),
    "run_iso.png": ("run.png", 6, 4),
}


# ---------------------------------------------------------------------------
# Colormaps: matplotlib's 256-entry Inferno and Magma, as 8-bit RGB.
# (Values are round(255 * c) of matplotlib/_cm_listed.py.)
# ---------------------------------------------------------------------------

_INFERNO_RGB = np.array([
    (0, 0, 4), (1, 0, 5), (1, 1, 6), (1, 1, 8), (2, 1, 10), (2, 2, 12), (2, 2, 14), (3, 2, 16),
    (4, 3, 18), (4, 3, 20), (5, 4, 23), (6, 4, 25), (7, 5, 27), (8, 5, 29), (9, 6, 31), (10, 7, 34),
    (11, 7, 36), (12, 8, 38), (13, 8, 41), (14, 9, 43), (16, 9, 45), (17, 10, 48), (18, 10, 50), (20, 11, 52),
    (21, 11, 55), (22, 11, 57), (24, 12, 60), (25, 12, 62), (27, 12, 65), (28, 12, 67), (30, 12, 69), (31, 12, 72),
    (33, 12, 74), (35, 12, 76), (36, 12, 79), (38, 12, 81), (40, 11, 83), (41, 11, 85), (43, 11, 87), (45, 11, 89),
    (47, 10, 91), (49, 10, 92), (50, 10, 94), (52, 10, 95), (54, 9, 97), (56, 9, 98), (57, 9, 99), (59, 9, 100),
    (61, 9, 101), (62, 9, 102), (64, 10, 103), (66, 10, 104), (68, 10, 104), (69, 10, 105), (71, 11, 106), (73, 11, 106),
    (74, 12, 107), (76, 12, 107), (77, 13, 108), (79, 13, 108), (81, 14, 108), (82, 14, 109), (84, 15, 109), (85, 15, 109),
    (87, 16, 110), (89, 16, 110), (90, 17, 110), (92, 18, 110), (93, 18, 110), (95, 19, 110), (97, 19, 110), (98, 20, 110),
    (100, 21, 110), (101, 21, 110), (103, 22, 110), (105, 22, 110), (106, 23, 110), (108, 24, 110), (109, 24, 110), (111, 25, 110),
    (113, 25, 110), (114, 26, 110), (116, 26, 110), (117, 27, 110), (119, 28, 109), (120, 28, 109), (122, 29, 109), (124, 29, 109),
    (125, 30, 109), (127, 30, 108), (128, 31, 108), (130, 32, 108), (132, 32, 107), (133, 33, 107), (135, 33, 107), (136, 34, 106),
    (138, 34, 106), (140, 35, 105), (141, 35, 105), (143, 36, 105), (144, 37, 104), (146, 37, 104), (147, 38, 103), (149, 38, 103),
    (151, 39, 102), (152, 39, 102), (154, 40, 101), (155, 41, 100), (157, 41, 100), (159, 42, 99), (160, 42, 99), (162, 43, 98),
    (163, 44, 97), (165, 44, 96), (166, 45, 96), (168, 46, 95), (169, 46, 94), (171, 47, 94), (173, 48, 93), (174, 48, 92),
    (176, 49, 91), (177, 50, 90), (179, 50, 90), (180, 51, 89), (182, 52, 88), (183, 53, 87), (185, 53, 86), (186, 54, 85),
    (188, 55, 84), (189, 56, 83), (191, 57, 82), (192, 58, 81), (193, 58, 80), (195, 59, 79), (196, 60, 78), (198, 61, 77),
    (199, 62, 76), (200, 63, 75), (202, 64, 74), (203, 65, 73), (204, 66, 72), (206, 67, 71), (207, 68, 70), (208, 69, 69),
    (210, 70, 68), (211, 71, 67), (212, 72, 66), (213, 74, 65), (215, 75, 63), (216, 76, 62), (217, 77, 61), (218, 78, 60),
    (219, 80, 59), (221, 81, 58), (222, 82, 56), (223, 83, 55), (224, 85, 54), (225, 86, 53), (226, 87, 52), (227, 89, 51),
    (228, 90, 49), (229, 92, 48), (230, 93, 47), (231, 94, 46), (232, 96, 45), (233, 97, 43), (234, 99, 42), (235, 100, 41),
    (235, 102, 40), (236, 103, 38), (237, 105, 37), (238, 106, 36), (239, 108, 35), (239, 110, 33), (240, 111, 32), (241, 113, 31),
    (241, 115, 29), (242, 116, 28), (243, 118, 27), (243, 120, 25), (244, 121, 24), (245, 123, 23), (245, 125, 21), (246, 126, 20),
    (246, 128, 19), (247, 130, 18), (247, 132, 16), (248, 133, 15), (248, 135, 14), (248, 137, 12), (249, 139, 11), (249, 140, 10),
    (249, 142, 9), (250, 144, 8), (250, 146, 7), (250, 148, 7), (251, 150, 6), (251, 151, 6), (251, 153, 6), (251, 155, 6),
    (251, 157, 7), (252, 159, 7), (252, 161, 8), (252, 163, 9), (252, 165, 10), (252, 166, 12), (252, 168, 13), (252, 170, 15),
    (252, 172, 17), (252, 174, 18), (252, 176, 20), (252, 178, 22), (252, 180, 24), (251, 182, 26), (251, 184, 29), (251, 186, 31),
    (251, 188, 33), (251, 190, 35), (250, 192, 38), (250, 194, 40), (250, 196, 42), (250, 198, 45), (249, 199, 47), (249, 201, 50),
    (249, 203, 53), (248, 205, 55), (248, 207, 58), (247, 209, 61), (247, 211, 64), (246, 213, 67), (246, 215, 70), (245, 217, 73),
    (245, 219, 76), (244, 221, 79), (244, 223, 83), (244, 225, 86), (243, 227, 90), (243, 229, 93), (242, 230, 97), (242, 232, 101),
    (242, 234, 105), (241, 236, 109), (241, 237, 113), (241, 239, 117), (241, 241, 121), (242, 242, 125), (242, 244, 130), (243, 245, 134),
    (243, 246, 138), (244, 248, 142), (245, 249, 146), (246, 250, 150), (248, 251, 154), (249, 252, 157), (250, 253, 161), (252, 255, 164),
], dtype=np.uint8)

_MAGMA_RGB = np.array([
    (0, 0, 4), (1, 0, 5), (1, 1, 6), (1, 1, 8), (2, 1, 9), (2, 2, 11), (2, 2, 13), (3, 3, 15),
    (3, 3, 18), (4, 4, 20), (5, 4, 22), (6, 5, 24), (6, 5, 26), (7, 6, 28), (8, 7, 30), (9, 7, 32),
    (10, 8, 34), (11, 9, 36), (12, 9, 38), (13, 10, 41), (14, 11, 43), (16, 11, 45), (17, 12, 47), (18, 13, 49),
    (19, 13, 52), (20, 14, 54), (21, 14, 56), (22, 15, 59), (24, 15, 61), (25, 16, 63), (26, 16, 66), (28, 16, 68),
    (29, 17, 71), (30, 17, 73), (32, 17, 75), (33, 17, 78), (34, 17, 80), (36, 18, 83), (37, 18, 85), (39, 18, 88),
    (41, 17, 90), (42, 17, 92), (44, 17, 95), (45, 17, 97), (47, 17, 99), (49, 17, 101), (51, 16, 103), (52, 16, 105),
    (54, 16, 107), (56, 16, 108), (57, 15, 110), (59, 15, 112), (61, 15, 113), (63, 15, 114), (64, 15, 116), (66, 15, 117),
    (68, 15, 118), (69, 16, 119), (71, 16, 120), (73, 16, 120), (74, 16, 121), (76, 17, 122), (78, 17, 123), (79, 18, 123),
    (81, 18, 124), (82, 19, 124), (84, 19, 125), (86, 20, 125), (87, 21, 126), (89, 21, 126), (90, 22, 126), (92, 22, 127),
    (93, 23, 127), (95, 24, 127), (96, 24, 128), (98, 25, 128), (100, 26, 128), (101, 26, 128), (103, 27, 128), (104, 28, 129),
    (106, 28, 129), (107, 29, 129), (109, 29, 129), (110, 30, 129), (112, 31, 129), (114, 31, 129), (115, 32, 129), (117, 33, 129),
    (118, 33, 129), (120, 34, 129), (121, 34, 130), (123, 35, 130), (124, 35, 130), (126, 36, 130), (128, 37, 130), (129, 37, 129),
    (131, 38, 129), (132, 38, 129), (134, 39, 129), (136, 39, 129), (137, 40, 129), (139, 41, 129), (140, 41, 129), (142, 42, 129),
    (144, 42, 129), (145, 43, 129), (147, 43, 128), (148, 44, 128), (150, 44, 128), (152, 45, 128), (153, 45, 128), (155, 46, 127),
    (156, 46, 127), (158, 47, 127), (160, 47, 127), (161, 48, 126), (163, 48, 126), (165, 49, 126), (166, 49, 125), (168, 50, 125),
    (170, 51, 125), (171, 51, 124), (173, 52, 124), (174, 52, 123), (176, 53, 123), (178, 53, 123), (179, 54, 122), (181, 54, 122),
    (183, 55, 121), (184, 55, 121), (186, 56, 120), (188, 57, 120), (189, 57, 119), (191, 58, 119), (192, 58, 118), (194, 59, 117),
    (196, 60, 117), (197, 60, 116), (199, 61, 115), (200, 62, 115), (202, 62, 114), (204, 63, 113), (205, 64, 113), (207, 64, 112),
    (208, 65, 111), (210, 66, 111), (211, 67, 110), (213, 68, 109), (214, 69, 108), (216, 69, 108), (217, 70, 107), (219, 71, 106),
    (220, 72, 105), (222, 73, 104), (223, 74, 104), (224, 76, 103), (226, 77, 102), (227, 78, 101), (228, 79, 100), (229, 80, 100),
    (231, 82, 99), (232, 83, 98), (233, 84, 98), (234, 86, 97), (235, 87, 96), (236, 88, 96), (237, 90, 95), (238, 91, 94),
    (239, 93, 94), (240, 95, 94), (241, 96, 93), (242, 98, 93), (242, 100, 92), (243, 101, 92), (244, 103, 92), (244, 105, 92),
    (245, 107, 92), (246, 108, 92), (246, 110, 92), (247, 112, 92), (247, 114, 92), (248, 116, 92), (248, 118, 92), (249, 120, 93),
    (249, 121, 93), (249, 123, 93), (250, 125, 94), (250, 127, 94), (250, 129, 95), (251, 131, 95), (251, 133, 96), (251, 135, 97),
    (252, 137, 97), (252, 138, 98), (252, 140, 99), (252, 142, 100), (252, 144, 101), (253, 146, 102), (253, 148, 103), (253, 150, 104),
    (253, 152, 105), (253, 154, 106), (253, 155, 107), (254, 157, 108), (254, 159, 109), (254, 161, 110), (254, 163, 111), (254, 165, 113),
    (254, 167, 114), (254, 169, 115), (254, 170, 116), (254, 172, 118), (254, 174, 119), (254, 176, 120), (254, 178, 122), (254, 180, 123),
    (254, 182, 124), (254, 183, 126), (254, 185, 127), (254, 187, 129), (254, 189, 130), (254, 191, 132), (254, 193, 133), (254, 194, 135),
    (254, 196, 136), (254, 198, 138), (254, 200, 140), (254, 202, 141), (254, 204, 143), (254, 205, 144), (254, 207, 146), (254, 209, 148),
    (254, 211, 149), (254, 213, 151), (254, 215, 153), (254, 216, 154), (253, 218, 156), (253, 220, 158), (253, 222, 160), (253, 224, 161),
    (253, 226, 163), (253, 227, 165), (253, 229, 167), (253, 231, 169), (253, 233, 170), (253, 235, 172), (252, 236, 174), (252, 238, 176),
    (252, 240, 178), (252, 242, 180), (252, 244, 182), (252, 246, 184), (252, 247, 185), (252, 249, 187), (252, 251, 189), (252, 253, 191),
], dtype=np.uint8)

COLORMAPS = {"inferno": _INFERNO_RGB, "magma": _MAGMA_RGB}


# ---------------------------------------------------------------------------
# Options
# ---------------------------------------------------------------------------

@dataclass(frozen=True)
class SheetOptions:
    """How the top 75% sprite region becomes a sprite sheet."""

    grid: int = 3                 # cells per side (3x3 = 9 frames)
    trim: bool = False            # crop every cell to one shared, square bounding box
    pad: int = 4                  # transparent margin kept around the trimmed box
    cell_size: int | None = None  # resize each cell to cell_size x cell_size
    alpha_threshold: int = 16     # alpha above this counts as sprite content


@dataclass(frozen=True)
class AudioOptions:
    """How the bottom 25% spectrogram strip becomes a WAV file."""

    fmin: float = 150.0        # frequency at the strip's bottom edge (Hz)
    fmax: float = 8000.0       # frequency at the strip's top edge (Hz)
    duration: float = 2.0      # seconds spanned by the full strip width
    sr: int = 22050            # Griffin-Lim analysis sample rate
    out_sr: int = 44100        # sample rate of the written WAV (matches the app)
    n_fft: int = 2048
    hop_length: int = 256
    n_iter: int = 64           # Griffin-Lim iterations
    momentum: float = 0.99     # "fast Griffin-Lim" momentum (0 = classic)
    top_db: float = 80.0       # intensity 0..1 maps to -top_db..0 dB
    gate: float = 0.08         # intensities at or below this are silence (magnitude 0)
    black_level: int = 12      # pixels whose max(R, G, B) <= this are pure silence
    seam_crop: int = 3         # rows dropped under the sprite/spectrogram seam
    cmap: str = "inferno"
    fade_ms: float = 15.0
    peak: float = 0.85         # peak-normalization target (full scale = 1.0)
    trim: str = "lead"         # trim silence: "none", "lead" or "both" ends
    trim_db: float = 60.0      # silence = more than this many dB below the peak
    trim_pad_ms: float = 20.0  # silence kept before the onset / after the tail
    seed: int = 0              # random initial phase -> deterministic output


@dataclass(frozen=True)
class SheetResult:
    path: Path
    width: int
    height: int


@dataclass(frozen=True)
class AudioResult:
    path: Path
    sample_rate: int
    n_samples: int
    peak: float
    rms: float

    @property
    def duration(self) -> float:
        return self.n_samples / self.sample_rate


@dataclass(frozen=True)
class CompositeResult:
    emotion: str
    sheet: SheetResult | None
    audio: AudioResult | None


# ---------------------------------------------------------------------------
# Image I/O (Pillow if available, QImage otherwise)
# ---------------------------------------------------------------------------

def load_rgba(path: str | Path) -> np.ndarray:
    """Read an image as an (H, W, 4) uint8 RGBA array (straight alpha)."""
    path = Path(path)
    if not path.is_file():
        raise FileNotFoundError(path)
    try:
        from PIL import Image
    except ImportError:
        return _load_rgba_qt(path)
    with Image.open(path) as im:
        return np.array(im.convert("RGBA"), dtype=np.uint8)


def _load_rgba_qt(path: Path) -> np.ndarray:
    from PyQt6.QtGui import QImage

    img = QImage(str(path))
    if img.isNull():
        raise ValueError(f"cannot decode image: {path}")
    img = img.convertToFormat(QImage.Format.Format_RGBA8888)
    w, h, bpl = img.width(), img.height(), img.bytesPerLine()
    ptr = img.constBits()
    ptr.setsize(img.sizeInBytes())
    rows = np.frombuffer(ptr, dtype=np.uint8).reshape(h, bpl)
    return rows[:, : w * 4].reshape(h, w, 4).copy()


def save_rgba(path: str | Path, rgba: np.ndarray) -> None:
    """Write an (H, W, 4) uint8 RGBA array as PNG, creating parent dirs."""
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    rgba = np.ascontiguousarray(rgba, dtype=np.uint8)
    try:
        from PIL import Image
    except ImportError:
        _save_rgba_qt(path, rgba)
        return
    Image.fromarray(rgba).save(path, format="PNG")


def _save_rgba_qt(path: Path, rgba: np.ndarray) -> None:
    from PyQt6.QtGui import QImage

    h, w = rgba.shape[:2]
    data = rgba.tobytes()  # QImage borrows this buffer: keep it alive until saved
    img = QImage(data, w, h, w * 4, QImage.Format.Format_RGBA8888)
    if not img.save(str(path), "PNG"):
        raise OSError(f"cannot write PNG: {path}")


# ---------------------------------------------------------------------------
# Small array helpers
# ---------------------------------------------------------------------------

def _area_matrix(n_in: int, n_out: int) -> np.ndarray:
    """(n_out, n_in) box-filter resampling weights; rows sum to 1.

    Destination sample j covers source interval [j*s, (j+1)*s) with
    s = n_in / n_out, and averages the source samples it overlaps,
    weighted by overlap length.  Exact area averaging when shrinking.
    """
    s = n_in / n_out
    edges = np.arange(n_out + 1, dtype=np.float64) * s
    lo, hi = edges[:-1, None], edges[1:, None]
    src = np.arange(n_in, dtype=np.float64)[None, :]
    overlap = np.clip(np.minimum(hi, src + 1.0) - np.maximum(lo, src), 0.0, None)
    return overlap / overlap.sum(axis=1, keepdims=True)


def _nearest_index(n_in: int, n_out: int) -> np.ndarray:
    idx = ((np.arange(n_out) + 0.5) * (n_in / n_out)).astype(np.int64)
    return np.minimum(idx, n_in - 1)


def clean_transparent(rgba: np.ndarray) -> np.ndarray:
    """Zero the RGB of fully transparent pixels (no gray halos when scaled)."""
    out = rgba.copy()
    out[out[..., 3] == 0, :3] = 0
    return out


def resize_rgba(rgba: np.ndarray, out_h: int, out_w: int) -> np.ndarray:
    """Resize keeping pixel art crisp and alpha edges clean.

    Axes that grow use nearest-neighbour (hard pixel edges); axes that shrink
    use exact area averaging in premultiplied-alpha space, so transparent
    pixels never bleed their (meaningless) RGB into the sprite outline.
    """
    h, w = rgba.shape[:2]
    if (h, w) == (out_h, out_w):
        return rgba.copy()
    px = rgba.astype(np.float64)
    alpha = px[..., 3:4] / 255.0
    px[..., :3] *= alpha  # premultiply

    if out_h > h:
        px = px[_nearest_index(h, out_h)]
    elif out_h < h:
        px = np.einsum("ji,iwc->jwc", _area_matrix(h, out_h), px)
    if out_w > w:
        px = px[:, _nearest_index(w, out_w)]
    elif out_w < w:
        px = np.einsum("ji,hic->hjc", _area_matrix(w, out_w), px)

    a = px[..., 3:4] / 255.0
    px[..., :3] = np.where(a > 0, px[..., :3] / np.maximum(a, 1e-12), 0.0)
    return clean_transparent(np.clip(np.rint(px), 0, 255).astype(np.uint8))


def _crop_padded(img: np.ndarray, top: int, left: int, height: int, width: int) -> np.ndarray:
    """Crop a box that may extend past the image; outside pixels are transparent."""
    out = np.zeros((height, width) + img.shape[2:], dtype=img.dtype)
    h, w = img.shape[:2]
    y0, x0 = max(top, 0), max(left, 0)
    y1, x1 = min(top + height, h), min(left + width, w)
    if y1 > y0 and x1 > x0:
        out[y0 - top:y1 - top, x0 - left:x1 - left] = img[y0:y1, x0:x1]
    return out


# ---------------------------------------------------------------------------
# Sprite sheet
# ---------------------------------------------------------------------------

def split_composite(rgba: np.ndarray, sprite_fraction: float = SPRITE_FRACTION):
    """Split a composite into (sprite region, spectrogram strip)."""
    split = int(round(rgba.shape[0] * sprite_fraction))
    return rgba[:split], rgba[split:]


def slice_cells(sheet: np.ndarray, grid: int) -> list[np.ndarray]:
    """Cut a grid x grid sheet into row-major cells (remainder pixels dropped)."""
    ch, cw = sheet.shape[0] // grid, sheet.shape[1] // grid
    if ch == 0 or cw == 0:
        raise ValueError(f"sheet {sheet.shape[1]}x{sheet.shape[0]} too small for a {grid}x{grid} grid")
    return [
        sheet[r * ch:(r + 1) * ch, c * cw:(c + 1) * cw]
        for r in range(grid)
        for c in range(grid)
    ]


def assemble_cells(cells: list[np.ndarray], grid: int) -> np.ndarray:
    rows = [np.concatenate(cells[r * grid:(r + 1) * grid], axis=1) for r in range(grid)]
    return np.concatenate(rows, axis=0)


def _shared_square_box(cells: list[np.ndarray], threshold: int, pad: int):
    """One square box (top, left, side) holding the content of *every* cell.

    Using the union of all cells keeps the animation registered: Rocky does
    not jitter between frames the way per-cell trimming would make him.
    """
    mask = np.zeros(cells[0].shape[:2], dtype=bool)
    for cell in cells:
        mask |= cell[..., 3] > threshold
    if not mask.any():
        return None
    ys, xs = np.nonzero(mask)
    y0, y1 = ys.min() - pad, ys.max() + 1 + pad
    x0, x1 = xs.min() - pad, xs.max() + 1 + pad
    side = int(max(y1 - y0, x1 - x0))
    top = int(round((y0 + y1 - side) / 2))
    left = int(round((x0 + x1 - side) / 2))
    return top, left, side


def process_sprite_sheet(sprite: np.ndarray, opts: SheetOptions = SheetOptions()) -> np.ndarray:
    """Clean the 3x3 sprite region: optional shared trim, optional resize."""
    cells = slice_cells(sprite, opts.grid)
    if opts.trim:
        box = _shared_square_box(cells, opts.alpha_threshold, opts.pad)
        if box is not None:
            top, left, side = box
            cells = [_crop_padded(c, top, left, side, side) for c in cells]
    if opts.cell_size:
        cells = [resize_rgba(c, opts.cell_size, opts.cell_size) for c in cells]
    return clean_transparent(assemble_cells(cells, opts.grid))


# ---------------------------------------------------------------------------
# Inverse colormap
# ---------------------------------------------------------------------------

def colormap_to_intensity(
    rgb: np.ndarray,
    cmap: str = "inferno",
    black_level: int = 12,
    oversample: int = 4,
) -> np.ndarray:
    """Map colormapped RGB pixels back to normalized intensity in [0, 1].

    Each pixel is projected onto the colormap curve: the 256 LUT entries are
    linearly interpolated ``oversample`` times (so off-palette, anti-aliased
    colors land *between* entries) and the nearest point in RGB wins.
    Pixels whose brightest channel is at most ``black_level`` are exactly 0.
    """
    if cmap not in COLORMAPS:
        raise ValueError(f"unknown colormap {cmap!r}; choose from {sorted(COLORMAPS)}")
    lut = COLORMAPS[cmap].astype(np.float64)
    pos = np.linspace(0.0, 255.0, 255 * oversample + 1)
    curve = np.stack([np.interp(pos, np.arange(256), lut[:, c]) for c in range(3)], axis=1)
    curve32 = curve.astype(np.float32)
    curve_sq = (curve32 ** 2).sum(axis=1)

    rgb = np.asarray(rgb)[..., :3].astype(np.uint8)
    shape = rgb.shape[:-1]
    flat = rgb.reshape(-1, 3).astype(np.int64)
    packed = (flat[:, 0] << 16) | (flat[:, 1] << 8) | flat[:, 2]
    colors, inverse = np.unique(packed, return_inverse=True)
    uniq = np.stack([(colors >> 16) & 255, (colors >> 8) & 255, colors & 255], axis=1).astype(np.float32)

    nearest = np.empty(len(uniq), dtype=np.int64)
    chunk = 8192
    for i in range(0, len(uniq), chunk):
        block = uniq[i:i + chunk]
        # |p - q|^2 = |p|^2 - 2 p.q + |q|^2; |p|^2 is constant per row
        d = curve_sq[None, :] - 2.0 * (block @ curve32.T)
        nearest[i:i + chunk] = d.argmin(axis=1)

    intensity = (pos[nearest] / 255.0)[inverse.ravel()]
    intensity[flat.max(axis=1) <= black_level] = 0.0
    return intensity.reshape(shape)


# ---------------------------------------------------------------------------
# Spectrogram -> linear STFT magnitudes
# ---------------------------------------------------------------------------

def intensity_to_magnitude(intensity: np.ndarray, top_db: float = 80.0, gate: float = 0.08) -> np.ndarray:
    """[0, 1] intensity -> linear magnitude; 1 is 0 dB, 0 is -top_db dB.

    Everything at or below the gate is set to exactly 0 so black areas of the
    image reconstruct as true digital silence rather than a -80 dB hiss.
    """
    db = (np.asarray(intensity, dtype=np.float64) - 1.0) * top_db
    mag = 10.0 ** (db / 20.0)
    mag[intensity <= gate] = 0.0
    return mag


def log_rows_to_linear_bins(
    n_rows: int,
    fmin: float,
    fmax: float,
    sr: int,
    n_fft: int,
    first_row: int = 0,
    subsamples: int = 8,
) -> np.ndarray:
    """(n_fft // 2 + 1, n_rows - first_row) matrix mapping image rows to STFT bins.

    Image row r (0 = top) of an ``n_rows`` tall strip is centred on
    ``fmax * (fmin / fmax) ** ((r + 0.5) / n_rows)``.  Rows above ``first_row``
    were cropped away; frequencies that fall there or outside [fmin, fmax]
    get no energy.  Each bin averages ``subsamples`` points across its width,
    interpolated linearly between rows, so dense low rows are averaged
    (no aliasing) and sparse high rows are interpolated (no stair-steps).
    """
    n_bins = n_fft // 2 + 1
    kept = n_rows - first_row
    df = sr / n_fft
    offsets = (np.arange(subsamples) + 0.5) / subsamples - 0.5
    freqs = np.arange(n_bins)[:, None] * df + offsets[None, :] * df  # (bins, S)

    safe = np.clip(freqs, 1e-6, None)
    u = np.log(safe / fmax) / np.log(fmin / fmax) * n_rows - 0.5 - first_row
    valid = (freqs >= fmin) & (freqs <= fmax) & (u >= -0.5) & (u <= kept - 0.5)
    u = np.clip(u, 0.0, kept - 1.0)
    lo = np.floor(u).astype(np.int64)
    hi = np.minimum(lo + 1, kept - 1)
    frac = u - lo

    weights = np.zeros((n_bins, kept), dtype=np.float64)
    bins = np.broadcast_to(np.arange(n_bins)[:, None], freqs.shape)
    w = valid / subsamples
    np.add.at(weights, (bins, lo), w * (1.0 - frac))
    np.add.at(weights, (bins, hi), w * frac)
    return weights


def spectrogram_strip_to_magnitude(strip_rgba: np.ndarray, opts: AudioOptions = AudioOptions()) -> np.ndarray:
    """Spectrogram strip image -> (n_fft // 2 + 1, n_frames) linear magnitudes."""
    n_rows, n_cols = strip_rgba.shape[:2]
    if n_rows <= opts.seam_crop or n_cols == 0:
        raise ValueError(f"spectrogram strip {n_cols}x{n_rows} is too small")
    body = strip_rgba[opts.seam_crop:]
    intensity = colormap_to_intensity(body, opts.cmap, opts.black_level)
    mag = intensity_to_magnitude(intensity, opts.top_db, opts.gate)  # (rows, cols)

    n_frames = max(2, int(round(opts.duration * opts.sr / opts.hop_length)) + 1)
    mag = mag @ _area_matrix(n_cols, n_frames).T                      # (rows, frames)
    to_bins = log_rows_to_linear_bins(
        n_rows, opts.fmin, opts.fmax, opts.sr, opts.n_fft, first_row=opts.seam_crop,
    )
    return to_bins @ mag                                               # (bins, frames)


# ---------------------------------------------------------------------------
# STFT / iSTFT / Griffin-Lim (pure NumPy)
# ---------------------------------------------------------------------------

def _hann(n: int) -> np.ndarray:
    # periodic Hann: overlap-adds to a constant at hop = n / 4
    return 0.5 - 0.5 * np.cos(2.0 * np.pi * np.arange(n) / n)


def stft(y: np.ndarray, n_fft: int, hop: int, window: np.ndarray) -> np.ndarray:
    """Centered STFT -> (n_fft // 2 + 1, n_frames); frame m is centred on m * hop."""
    pad = n_fft // 2
    y = np.pad(y, (pad, pad))
    n_frames = 1 + (len(y) - n_fft) // hop
    idx = np.arange(n_fft)[None, :] + hop * np.arange(n_frames)[:, None]
    return np.fft.rfft(y[idx] * window, axis=1).T


def istft(spec: np.ndarray, n_fft: int, hop: int, window: np.ndarray, length: int) -> np.ndarray:
    """Weighted overlap-add inverse of :func:`stft`."""
    frames = np.fft.irfft(spec.T, n=n_fft, axis=1) * window
    n_frames = frames.shape[0]
    total = n_fft + hop * (n_frames - 1)
    y = np.zeros(total)
    norm = np.zeros(total)
    win_sq = window ** 2
    for m in range(n_frames):
        start = m * hop
        y[start:start + n_fft] += frames[m]
        norm[start:start + n_fft] += win_sq
    y /= np.where(norm > 1e-10, norm, 1.0)
    pad = n_fft // 2
    return y[pad:pad + length]


def griffin_lim(
    magnitude: np.ndarray,
    n_fft: int = 2048,
    hop: int = 256,
    n_iter: int = 64,
    momentum: float = 0.99,
    seed: int = 0,
) -> np.ndarray:
    """Estimate a signal whose STFT magnitude matches ``magnitude``.

    Fast Griffin-Lim (Perraudin, Balazs & Sondergaard, 2013): alternate
    between imposing the target magnitude and projecting onto consistent
    STFTs, with a momentum term that speeds up convergence.
    """
    n_bins, n_frames = magnitude.shape
    if n_bins != n_fft // 2 + 1:
        raise ValueError(f"magnitude has {n_bins} bins, expected {n_fft // 2 + 1}")
    window = _hann(n_fft)
    length = hop * (n_frames - 1)
    rng = np.random.default_rng(seed)
    angles = np.exp(2j * np.pi * rng.random(magnitude.shape))
    rebuilt = np.zeros_like(angles)
    for _ in range(n_iter):
        y = istft(magnitude * angles, n_fft, hop, window, length)
        previous = rebuilt
        rebuilt = stft(y, n_fft, hop, window)
        angles = rebuilt - (momentum / (1.0 + momentum)) * previous
        angles /= np.abs(angles) + 1e-16
    return istft(magnitude * angles, n_fft, hop, window, length)


# ---------------------------------------------------------------------------
# Post-processing + WAV
# ---------------------------------------------------------------------------

def resample_fft(y: np.ndarray, sr_in: int, sr_out: int) -> np.ndarray:
    """Band-limited resampling by zero-padding / truncating the spectrum."""
    if sr_in == sr_out or len(y) == 0:
        return y.copy()
    n_out = int(round(len(y) * sr_out / sr_in))
    spec = np.fft.rfft(y)
    out = np.zeros(n_out // 2 + 1, dtype=complex)
    k = min(len(spec), len(out))
    out[:k] = spec[:k]
    return np.fft.irfft(out, n=n_out) * (n_out / len(y))


def trim_silence(y: np.ndarray, sr: int, mode: str = "lead", threshold_db: float = 60.0,
                 pad_ms: float = 20.0) -> np.ndarray:
    """Drop leading (and optionally trailing) silence, keeping a short pad.

    Leading silence is latency between Rocky's reaction and the sound, so
    "lead" is the default; trailing silence is harmless.
    """
    if mode == "none" or len(y) == 0:
        return y
    if mode not in ("lead", "both"):
        raise ValueError(f"trim mode must be none, lead or both, not {mode!r}")
    peak = np.max(np.abs(y))
    if peak == 0.0:
        return y
    loud = np.nonzero(np.abs(y) >= peak * 10.0 ** (-threshold_db / 20.0))[0]
    pad = int(sr * pad_ms / 1000.0)
    start = max(0, loud[0] - pad)
    end = len(y) if mode == "lead" else min(len(y), loud[-1] + 1 + pad)
    return y[start:end]


def apply_fades(y: np.ndarray, sr: int, fade_ms: float = 15.0) -> np.ndarray:
    """Raised-cosine fade in/out so playback starts and stops without clicks."""
    y = y.copy()
    n = min(int(sr * fade_ms / 1000.0), len(y) // 2)
    if n > 0:
        ramp = 0.5 - 0.5 * np.cos(np.pi * np.arange(n) / n)
        y[:n] *= ramp
        y[-n:] *= ramp[::-1]
    return y


def normalize_peak(y: np.ndarray, peak: float = 0.85) -> np.ndarray:
    """Scale so max |y| == peak; all-zero input stays all-zero."""
    current = np.max(np.abs(y)) if len(y) else 0.0
    return y * (peak / current) if current > 0 else y.copy()


def write_wav(path: str | Path, y: np.ndarray, sr: int) -> None:
    """Write mono float audio in [-1, 1] as 16-bit PCM."""
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    pcm = np.clip(np.rint(np.asarray(y) * 32767.0), -32768, 32767).astype("<i2")
    with wave.open(str(path), "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(sr)
        wf.writeframes(pcm.tobytes())


def decode_spectrogram(strip_rgba: np.ndarray, opts: AudioOptions = AudioOptions()) -> np.ndarray:
    """Spectrogram strip -> mono float audio at ``opts.out_sr``, ready to write."""
    if opts.fmin <= 0 or opts.fmax <= opts.fmin:
        raise ValueError(f"need 0 < fmin < fmax, got {opts.fmin}, {opts.fmax}")
    if opts.fmax > opts.sr / 2:
        raise ValueError(f"fmax {opts.fmax} Hz is above Nyquist for sr={opts.sr}")
    magnitude = spectrogram_strip_to_magnitude(strip_rgba, opts)
    y = griffin_lim(magnitude, opts.n_fft, opts.hop_length, opts.n_iter, opts.momentum, opts.seed)
    y = resample_fft(y, opts.sr, opts.out_sr)
    y = trim_silence(y, opts.out_sr, opts.trim, opts.trim_db, opts.trim_pad_ms)
    y = apply_fades(y, opts.out_sr, opts.fade_ms)
    return normalize_peak(y, opts.peak)


# ---------------------------------------------------------------------------
# Whole-file processing
# ---------------------------------------------------------------------------

def _warn(msg: str) -> None:
    print(f"warning: {msg}", file=sys.stderr)


def emotion_from_path(path: Path) -> str:
    stem = path.stem
    return stem[len(EMOTION_PREFIX):] if stem.startswith(EMOTION_PREFIX) else stem


def process_composite(
    path: str | Path,
    assets_dir: str | Path = DEFAULT_ASSETS_DIR,
    emotion: str | None = None,
    sheet_opts: SheetOptions = SheetOptions(),
    audio_opts: AudioOptions = AudioOptions(),
    sprites: bool = True,
    audio: bool = True,
) -> CompositeResult:
    """Process one ``rocky_<emotion>.png`` composite into sheet + WAV."""
    path = Path(path)
    assets_dir = Path(assets_dir)
    emotion = emotion or emotion_from_path(path)
    rgba = load_rgba(path)
    h, w = rgba.shape[:2]
    if abs(h / w - 4 / 3) > 0.02:
        _warn(f"{path.name} is {w}x{h}, not 3:4; splitting at {SPRITE_FRACTION:.0%} anyway")
    sprite, strip = split_composite(rgba)

    sheet_result = None
    if sprites:
        if not (sprite[..., 3] < 255).any():
            _warn(f"{path.name}: sprite region has no transparent pixels")
        sheet = process_sprite_sheet(sprite, sheet_opts)
        sheet_path = assets_dir / "emotions" / f"{emotion}.png"
        save_rgba(sheet_path, sheet)
        sheet_result = SheetResult(sheet_path, sheet.shape[1], sheet.shape[0])

    audio_result = None
    if audio:
        y = decode_spectrogram(strip, audio_opts)
        wav_path = assets_dir / "sounds" / f"{emotion}.wav"
        write_wav(wav_path, y, audio_opts.out_sr)
        audio_result = AudioResult(
            wav_path, audio_opts.out_sr, len(y),
            float(np.max(np.abs(y))) if len(y) else 0.0,
            float(np.sqrt(np.mean(y ** 2))) if len(y) else 0.0,
        )
    return CompositeResult(emotion, sheet_result, audio_result)


def normalize_iso_sheet(src: str | Path, dst: str | Path, cols: int, rows: int = 4) -> SheetResult:
    """Copy a 4-direction isometric sheet into place as a clean RGBA PNG.

    Rows are the directions (NE, SE, SW, NW), columns the frames.  A sheet
    whose size is not an exact multiple of the grid is resized so every tile
    has the same integer size (``sprites.py`` derives tiles from the size).
    """
    rgba = load_rgba(src)
    h, w = rgba.shape[:2]
    tile_w, tile_h = max(1, round(w / cols)), max(1, round(h / rows))
    if (w, h) != (tile_w * cols, tile_h * rows):
        _warn(f"{Path(src).name} is {w}x{h}, not a {cols}x{rows} grid; "
              f"resizing to {tile_w * cols}x{tile_h * rows}")
        rgba = resize_rgba(rgba, tile_h * rows, tile_w * cols)
    if not (rgba[..., 3] < 255).any():
        _warn(f"{Path(src).name} has no transparent pixels")
    rgba = clean_transparent(rgba)
    save_rgba(dst, rgba)
    return SheetResult(Path(dst), rgba.shape[1], rgba.shape[0])


def process_batch(
    raw_dir: str | Path,
    assets_dir: str | Path = DEFAULT_ASSETS_DIR,
    sheet_opts: SheetOptions = SheetOptions(),
    audio_opts: AudioOptions = AudioOptions(),
    sprites: bool = True,
    audio: bool = True,
) -> tuple[list[CompositeResult], list[SheetResult]]:
    """Process every ``rocky_*.png`` in ``raw_dir`` plus any iso sheets."""
    raw_dir, assets_dir = Path(raw_dir), Path(assets_dir)
    if not raw_dir.is_dir():
        raise NotADirectoryError(raw_dir)
    composites = [
        process_composite(p, assets_dir, None, sheet_opts, audio_opts, sprites, audio)
        for p in sorted(raw_dir.glob(f"{EMOTION_PREFIX}*.png"))
    ]
    iso = []
    if sprites:
        for raw_name, (asset_name, cols, rows) in ISO_SHEETS.items():
            src = raw_dir / raw_name
            if src.is_file():
                iso.append(normalize_iso_sheet(src, assets_dir / asset_name, cols, rows))
    return composites, iso


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------

def build_parser() -> argparse.ArgumentParser:
    d = AudioOptions()
    p = argparse.ArgumentParser(
        description="Split 3:4 Rocky composite sheets into sprite sheets and decoded WAV audio.",
    )
    p.add_argument("inputs", nargs="*", type=Path, help="composite PNGs (rocky_<emotion>.png)")
    p.add_argument("--batch", type=Path, metavar="DIR",
                   help="process every rocky_*.png in DIR, plus idle_iso.png / run_iso.png")
    p.add_argument("--assets-dir", type=Path, default=DEFAULT_ASSETS_DIR,
                   help="output root; writes emotions/<e>.png and sounds/<e>.wav (default: %(default)s)")
    p.add_argument("--emotion", help="override the emotion name (single input only)")
    p.add_argument("--no-sprites", action="store_true", help="skip sprite sheet output")
    p.add_argument("--no-audio", action="store_true", help="skip audio output")

    s = p.add_argument_group("sprite sheet")
    s.add_argument("--trim-cells", action="store_true",
                   help="crop all cells to one shared square bounding box")
    s.add_argument("--pad", type=int, default=SheetOptions.pad, help="margin around trimmed box (px)")
    s.add_argument("--cell-size", type=int, help="resize each cell to N x N pixels")

    a = p.add_argument_group("audio")
    a.add_argument("--fmin", type=float, default=d.fmin, help="Hz at strip bottom (default %(default)s)")
    a.add_argument("--fmax", type=float, default=d.fmax, help="Hz at strip top (default %(default)s)")
    a.add_argument("--duration", type=float, default=d.duration,
                   help="seconds spanned by the strip width (default %(default)s)")
    a.add_argument("--sr", type=int, default=d.sr, help="Griffin-Lim sample rate (default %(default)s)")
    a.add_argument("--out-sr", type=int, default=d.out_sr, help="WAV sample rate (default %(default)s)")
    a.add_argument("--n-fft", type=int, default=d.n_fft)
    a.add_argument("--hop", type=int, default=d.hop_length)
    a.add_argument("--iters", type=int, default=d.n_iter, help="Griffin-Lim iterations")
    a.add_argument("--top-db", type=float, default=d.top_db, help="dB range of the colormap")
    a.add_argument("--gate", type=float, default=d.gate, help="intensity noise gate in [0, 1]")
    a.add_argument("--cmap", choices=sorted(COLORMAPS), default=d.cmap)
    a.add_argument("--trim", choices=("none", "lead", "both"), default=d.trim,
                   help="trim silence at the start (lead) or both ends (default %(default)s)")
    a.add_argument("--peak", type=float, default=d.peak, help="peak-normalization target")
    a.add_argument("--seed", type=int, default=d.seed, help="initial phase seed")
    return p


def _describe(result: CompositeResult) -> str:
    parts = [f"{result.emotion}:"]
    if result.sheet:
        parts.append(f"sheet {result.sheet.width}x{result.sheet.height} -> {result.sheet.path}")
    if result.audio:
        a = result.audio
        parts.append(f"audio {a.duration:.2f}s @ {a.sample_rate} Hz "
                     f"(peak {a.peak:.2f}, rms {a.rms:.3f}) -> {a.path}")
    return "  ".join(parts)


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    if not args.inputs and not args.batch:
        parser.error("give composite PNGs or --batch DIR")
    if args.emotion and (args.batch or len(args.inputs) != 1):
        parser.error("--emotion needs exactly one input and no --batch")

    sheet_opts = SheetOptions(trim=args.trim_cells, pad=args.pad, cell_size=args.cell_size)
    audio_opts = AudioOptions(
        fmin=args.fmin, fmax=args.fmax, duration=args.duration, sr=args.sr,
        out_sr=args.out_sr, n_fft=args.n_fft, hop_length=args.hop, n_iter=args.iters,
        top_db=args.top_db, gate=args.gate, cmap=args.cmap, trim=args.trim,
        peak=args.peak, seed=args.seed,
    )
    want_sprites, want_audio = not args.no_sprites, not args.no_audio

    try:
        results: list[CompositeResult] = []
        for path in args.inputs:
            results.append(process_composite(
                path, args.assets_dir, args.emotion, sheet_opts, audio_opts,
                want_sprites, want_audio,
            ))
        iso: list[SheetResult] = []
        if args.batch:
            batch_results, iso = process_batch(
                args.batch, args.assets_dir, sheet_opts, audio_opts, want_sprites, want_audio,
            )
            if not batch_results and not iso:
                _warn(f"nothing to process in {args.batch}")
            results.extend(batch_results)
    except (OSError, ValueError) as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1

    for result in results:
        print(_describe(result))
    for sheet in iso:
        print(f"iso sheet {sheet.width}x{sheet.height} -> {sheet.path}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
