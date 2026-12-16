"""Rocky's sprite sheets.

Two kinds of sheet live under ``assets/``:

* 4-direction isometric sheets, ``idle.png`` and ``run.png``: one row per
  :class:`Direction` (NE, SE, SW, NW), one column per frame.  Tiles are
  square, so the layout is detected from the image size alone: the tile is
  ``height // 4`` pixels and there are ``width // tile`` frames.  That covers
  the original 48 px sheets (4 idle / 6 run frames) and the 96 px pixel-art
  sheets (8 idle / 10 run frames) alike.
* Optional front-facing sheets, ``emotions/<state>.png`` (``happy.png``,
  ``sleep.png``, ...), one per :data:`FRONT_FACING_STATES` member, in either
  layout:

  - an ``N x 1`` horizontal strip of square frames (``width >= 2 * height``),
    e.g. 1152x96 = 12 frames of 96x96;
  - a 3x3 grid of 9 frames in row-major order (square-ish sheets, as made by
    ``tools/process_sheets.py``).

  A missing or unreadable sheet is fine: that state falls back to the IDLE
  animation.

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
    SLEEP = auto()
    GREETING = auto()
    THINKING = auto()
    DRAGGED = auto()


# Reactions Rocky shows.
EMOTION_STATES = (AnimState.HAPPY, AnimState.EXCITED, AnimState.CURIOUS, AnimState.SAD)
# Things Rocky does: sleeping, waving hello, tinkering, being carried.
ACTION_STATES = (AnimState.SLEEP, AnimState.GREETING, AnimState.THINKING, AnimState.DRAGGED)
# Every state drawn from an optional emotions/<state>.png sheet, facing the viewer.
FRONT_FACING_STATES = EMOTION_STATES + ACTION_STATES


class Direction(Enum):
    NE = 0
    SE = 1
    SW = 2
    NW = 3


_ASSETS = Path(__file__).parent / "assets"
EMOTIONS_SUBDIR = "emotions"
EMOTION_GRID = 3  # square emotion sheets are EMOTION_GRID x EMOTION_GRID frames

# Directional sheets; the frames per row are detected from the image size.
_SHEETS = {
    AnimState.IDLE: "idle.png",
    AnimState.RUNNING: "run.png",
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


def directional_layout(sheet_width: int, sheet_height: int) -> tuple[int, int, int]:
    """``(frames, tile_w, tile_h)`` of a 4-row directional sheet of square tiles.

    Remainder pixels on the right are ignored.  A sheet narrower than one
    tile yields a single, narrower frame.
    """
    tile_h = sheet_height // len(Direction)
    if tile_h <= 0 or sheet_width <= 0:
        raise ValueError(f"{sheet_width}x{sheet_height} sheet is too small for {len(Direction)} rows")
    frames = max(1, sheet_width // tile_h)
    return frames, min(tile_h, sheet_width), tile_h


def emotion_layout(sheet_width: int, sheet_height: int) -> tuple[int, int, int, int]:
    """``(cols, rows, tile_w, tile_h)`` of a front-facing sheet.

    At least twice as wide as tall: an ``N x 1`` strip of square frames
    (remainder pixels ignored).  Otherwise: the 3x3 grid.
    """
    if sheet_height > 0 and sheet_width >= 2 * sheet_height:
        return sheet_width // sheet_height, 1, sheet_height, sheet_height
    tile_w, tile_h = tile_size(sheet_width, sheet_height, EMOTION_GRID, EMOTION_GRID)
    return EMOTION_GRID, EMOTION_GRID, tile_w, tile_h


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
        self._frame_counts: dict[AnimState, int] = {}
        self._loaded = False

    # -- loading ---------------------------------------------------------

    def load(self) -> None:
        if self._loaded:
            return
        for state, filename in _SHEETS.items():
            pix = QPixmap(str(self._assets / filename))
            if pix.isNull():
                raise RuntimeError(f"Failed to load sprite sheet: {filename}")
            try:
                frame_count, tile_w, tile_h = directional_layout(pix.width(), pix.height())
            except ValueError as exc:
                raise RuntimeError(f"Bad sprite sheet {filename}: {exc}") from exc
            self._tile_sizes[state] = (tile_w, tile_h)
            self._frame_counts[state] = frame_count
            crop_h = _SHADOW_TOP if has_legacy_shadow(tile_h) else tile_h
            for direction in Direction:
                self._frames[(state, direction)] = [
                    self._slice_and_scale(pix, col, direction.value, tile_w, tile_h, crop_h)
                    for col in range(frame_count)
                ]
        for state in FRONT_FACING_STATES:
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
            cols, rows, tile_w, tile_h = emotion_layout(pix.width(), pix.height())
        except ValueError:
            return []
        frames = [
            self._slice_and_scale(pix, col, row, tile_w, tile_h, tile_h)
            for row in range(rows)
            for col in range(cols)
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
        """Frames actually loaded for ``state`` (or for its IDLE fallback)."""
        self.load()
        state = self.resolve(state)
        if state in _SHEETS:
            return self._frame_counts[state]
        return len(self._emotion_frames[state])

    def get(self, state: AnimState, direction: Direction, frame_idx: int) -> QPixmap:
        """Frame ``frame_idx`` (wrapping) of ``state``.

        Front-facing frames ignore ``direction``; it only matters for the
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

    Upscaling (the 48 px and 96 px pixel-art tiles: an exact 4x / 2x) uses
    nearest-neighbour so pixels stay hard-edged; downscaling high-res art
    uses smooth filtering, which keeps detail instead of dropping whole rows
    and columns.  Non-square tiles are centred horizontally and stand on the
    bottom edge.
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
