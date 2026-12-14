"""Rocky's sprite sheets.

Two kinds of sheet live under ``assets/``:

* 4-direction isometric sheets, ``idle.png`` (4 frames) and ``run.png``
  (6 frames): one row per :class:`Direction` (NE, SE, SW, NW), one column per
  frame.  The tile size is derived from the image size, so the original
  48x48 sheets and higher-resolution redraws both work.
* Optional emotion sheets, ``emotions/<state>.png`` (e.g. ``happy.png``):
  a 3x3 grid of 9 front-facing frames in row-major order, produced by
  ``tools/process_sheets.py``.  A missing sheet is fine: that emotion falls
  back to the IDLE animation.

Every frame is pre-scaled to ``SPRITE_SIZE`` x ``SPRITE_SIZE`` once at load
time, so painting never resamples.
"""

from enum import Enum, auto
from pathlib import Path

import numpy as np
from PyQt6.QtCore import Qt
from PyQt6.QtGui import QImage, QPainter, QPixmap


_LEGACY_TILE = 48
_SHADOW_TOP = 41  # legacy tiles: rows 0..40 = character, 42..44 = ground shadow bar, 45..47 = empty
SCALE = 4
SPRITE_SIZE = _LEGACY_TILE * SCALE  # 192


class AnimState(Enum):
    IDLE = auto()
    RUNNING = auto()
    HAPPY = auto()
    EXCITED = auto()
    CURIOUS = auto()
    SAD = auto()


EMOTION_STATES = (AnimState.HAPPY, AnimState.EXCITED, AnimState.CURIOUS, AnimState.SAD)


class Direction(Enum):
    NE = 0
    SE = 1
    SW = 2
    NW = 3


_ASSETS = Path(__file__).parent / "assets"
EMOTIONS_SUBDIR = "emotions"
EMOTION_GRID = 3  # emotion sheets are EMOTION_GRID x EMOTION_GRID frames

# state -> (file name, frames per direction row)
_SHEETS = {
    AnimState.IDLE: ("idle.png", 4),
    AnimState.RUNNING: ("run.png", 6),
}


def emotion_sheet_path(state: AnimState, assets_dir: Path = _ASSETS) -> Path:
    return Path(assets_dir) / EMOTIONS_SUBDIR / f"{state.name.lower()}.png"


def tile_size(sheet_width: int, sheet_height: int, cols: int, rows: int) -> tuple[int, int]:
    """Size of one tile in a ``cols`` x ``rows`` grid (remainder pixels ignored)."""
    tile_w, tile_h = sheet_width // cols, sheet_height // rows
    if tile_w <= 0 or tile_h <= 0:
        raise ValueError(
            f"{sheet_width}x{sheet_height} sheet is too small for a {cols}x{rows} grid"
        )
    return tile_w, tile_h


def has_legacy_shadow(tile_h: int) -> bool:
    """True for the original 48 px tiles, whose bottom rows hold a shadow bar.

    New transparent sheets use the full tile instead.
    """
    return tile_h == _LEGACY_TILE


class SpriteSheet:
    def __init__(self, assets_dir: Path | str | None = None):
        self._assets = Path(assets_dir) if assets_dir is not None else _ASSETS
        self._frames: dict[tuple[AnimState, Direction], list[QPixmap]] = {}
        self._emotion_frames: dict[AnimState, list[QPixmap]] = {}
        self._tile_sizes: dict[AnimState, tuple[int, int]] = {}
        self._loaded = False

    # -- loading ---------------------------------------------------------

    def load(self) -> None:
        if self._loaded:
            return
        for state, (filename, frame_count) in _SHEETS.items():
            pix = QPixmap(str(self._assets / filename))
            if pix.isNull():
                raise RuntimeError(f"Failed to load sprite sheet: {filename}")
            tile_w, tile_h = tile_size(pix.width(), pix.height(), frame_count, len(Direction))
            self._tile_sizes[state] = (tile_w, tile_h)
            crop_h = _SHADOW_TOP if has_legacy_shadow(tile_h) else tile_h
            for direction in Direction:
                self._frames[(state, direction)] = [
                    self._slice_and_scale(pix, col, direction.value, tile_w, tile_h, crop_h)
                    for col in range(frame_count)
                ]
        for state in EMOTION_STATES:
            frames = self._load_emotion(emotion_sheet_path(state, self._assets))
            if frames:
                self._emotion_frames[state] = frames
        self._loaded = True

    def _load_emotion(self, path: Path) -> list[QPixmap]:
        if not path.is_file():
            return []
        pix = QPixmap(str(path))
        if pix.isNull():
            return []
        try:
            tile_w, tile_h = tile_size(pix.width(), pix.height(), EMOTION_GRID, EMOTION_GRID)
        except ValueError:
            return []
        frames = [
            self._slice_and_scale(pix, col, row, tile_w, tile_h, tile_h)
            for row in range(EMOTION_GRID)
            for col in range(EMOTION_GRID)
        ]
        # AI-generated sheets sometimes leave a cell empty; never flash a blank frame.
        return [frame for frame in frames if not _is_blank(frame)]

    @staticmethod
    def _slice_and_scale(
        sheet: QPixmap, col: int, row: int, tile_w: int, tile_h: int, crop_h: int,
    ) -> QPixmap:
        tile = QPixmap(tile_w, tile_h)
        tile.fill(Qt.GlobalColor.transparent)
        p = QPainter(tile)
        p.drawPixmap(0, 0, sheet, col * tile_w, row * tile_h, tile_w, crop_h)
        p.end()
        return _fit_to_sprite(tile)

    # -- queries ---------------------------------------------------------

    def has_emotion(self, state: AnimState) -> bool:
        """True when ``state`` has its own emotion sheet loaded from disk."""
        self.load()
        return state in self._emotion_frames

    def resolve(self, state: AnimState) -> AnimState:
        """The state whose frames are actually shown: emotions without a sheet show IDLE."""
        if state in _SHEETS or self.has_emotion(state):
            return state
        return AnimState.IDLE

    def tile_size(self, state: AnimState) -> tuple[int, int]:
        """Source tile size detected for a directional sheet."""
        self.load()
        return self._tile_sizes[state]

    def frame_count(self, state: AnimState) -> int:
        state = self.resolve(state)
        if state in _SHEETS:
            return _SHEETS[state][1]
        return len(self._emotion_frames[state])

    def get(self, state: AnimState, direction: Direction, frame_idx: int) -> QPixmap:
        """Frame ``frame_idx`` (wrapping) of ``state``.

        Emotion frames face the viewer, so ``direction`` only matters for the
        directional IDLE / RUNNING sheets (including the IDLE fallback).
        """
        self.load()
        state = self.resolve(state)
        if state in self._emotion_frames:
            frames = self._emotion_frames[state]
        else:
            frames = self._frames[(state, direction)]
        return frames[frame_idx % len(frames)]


def _fit_to_sprite(tile: QPixmap) -> QPixmap:
    """Scale a tile into a SPRITE_SIZE square, keeping its aspect ratio.

    Upscaling (the 48 px pixel-art tiles) uses nearest-neighbour so pixels
    stay hard-edged; downscaling high-res art uses smooth filtering, which
    keeps detail instead of dropping whole rows and columns.  Non-square
    tiles are centred horizontally and stand on the bottom edge.
    """
    w, h = tile.width(), tile.height()
    if (w, h) == (SPRITE_SIZE, SPRITE_SIZE):
        return tile
    mode = (
        Qt.TransformationMode.SmoothTransformation
        if max(w, h) > SPRITE_SIZE
        else Qt.TransformationMode.FastTransformation
    )
    scaled = tile.scaled(SPRITE_SIZE, SPRITE_SIZE, Qt.AspectRatioMode.KeepAspectRatio, mode)
    if scaled.width() == SPRITE_SIZE and scaled.height() == SPRITE_SIZE:
        return scaled
    canvas = QPixmap(SPRITE_SIZE, SPRITE_SIZE)
    canvas.fill(Qt.GlobalColor.transparent)
    p = QPainter(canvas)
    p.drawPixmap((SPRITE_SIZE - scaled.width()) // 2, SPRITE_SIZE - scaled.height(), scaled)
    p.end()
    return canvas


def _is_blank(pixmap: QPixmap) -> bool:
    """True when every pixel is fully transparent."""
    img = pixmap.toImage().convertToFormat(QImage.Format.Format_Alpha8)
    ptr = img.constBits()
    ptr.setsize(img.sizeInBytes())
    alpha = np.frombuffer(ptr, dtype=np.uint8).reshape(img.height(), img.bytesPerLine())
    return not alpha[:, : img.width()].any()
