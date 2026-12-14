from pathlib import Path
from types import SimpleNamespace

import pytest
from PyQt6.QtCore import QRect, Qt
from PyQt6.QtGui import QColor, QImage, QPainter

from rocky_pet.sprites import (
    EMOTION_STATES,
    SPRITE_SIZE,
    AnimState,
    Direction,
    SpriteSheet,
    emotion_sheet_path,
    has_legacy_shadow,
    tile_size,
)


REAL_ASSETS = Path(__file__).resolve().parents[1] / "src" / "rocky_pet" / "assets"


def cell_color(i: int) -> QColor:
    return QColor(20 + 25 * i, 220 - 20 * i, 60 + 10 * i, 255)


def write_grid(path: Path, cols: int, rows: int, tile_w: int, tile_h: int, paint) -> Path:
    """Write a transparent cols x rows sheet; paint(painter, col, row, tile_rect) fills cells."""
    img = QImage(cols * tile_w, rows * tile_h, QImage.Format.Format_ARGB32)
    img.fill(Qt.GlobalColor.transparent)
    p = QPainter(img)
    for r in range(rows):
        for c in range(cols):
            paint(p, c, r, QRect(c * tile_w, r * tile_h, tile_w, tile_h))
    p.end()
    path.parent.mkdir(parents=True, exist_ok=True)
    assert img.save(str(path))
    return path


def solid_block(p: QPainter, c: int, r: int, rect: QRect, color: QColor | None = None):
    """Fill the middle half of a tile."""
    w, h = rect.width(), rect.height()
    p.fillRect(rect.x() + w // 4, rect.y() + h // 4, w // 2, h // 2,
               color or cell_color(r * 10 + c))


def make_assets(tmp_path: Path, tile: int = 48, tile_h: int | None = None, paint=solid_block) -> Path:
    tile_h = tile_h or tile
    write_grid(tmp_path / "idle.png", 4, 4, tile, tile_h, paint)
    write_grid(tmp_path / "run.png", 6, 4, tile, tile_h, paint)
    return tmp_path


def write_emotion(assets: Path, state: AnimState, cell: int = 96, skip: set[int] = frozenset()):
    def paint(p, c, r, rect):
        i = r * 3 + c
        if i not in skip:
            p.fillRect(rect.adjusted(8, 8, -8, -8), cell_color(i))
    return write_grid(emotion_sheet_path(state, assets), 3, 3, cell, cell, paint)


def alpha_at(pixmap, x: int, y: int) -> int:
    return pixmap.toImage().pixelColor(x, y).alpha()


def rgb_at(pixmap, x: int, y: int) -> tuple[int, int, int]:
    c = pixmap.toImage().pixelColor(x, y)
    return c.red(), c.green(), c.blue()


# -- states and helpers ------------------------------------------------------

def test_anim_states_include_emotions():
    names = {s.name for s in AnimState}
    assert {"IDLE", "RUNNING", "HAPPY", "EXCITED", "CURIOUS", "SAD"} <= names
    assert set(EMOTION_STATES) == {AnimState.HAPPY, AnimState.EXCITED, AnimState.CURIOUS, AnimState.SAD}


def test_tile_size_from_sheet_dimensions():
    assert tile_size(192, 192, 4, 4) == (48, 48)
    assert tile_size(288, 192, 6, 4) == (48, 48)
    assert tile_size(1536, 1024, 6, 4) == (256, 256)
    with pytest.raises(ValueError):
        tile_size(3, 3, 4, 4)


def test_legacy_shadow_only_for_48px_tiles():
    assert has_legacy_shadow(48)
    assert not has_legacy_shadow(64)
    assert not has_legacy_shadow(256)


def test_emotion_sheet_path():
    assert emotion_sheet_path(AnimState.HAPPY, Path("/a")) == Path("/a/emotions/happy.png")


# -- directional sheets --------------------------------------------------------

def test_real_legacy_sheets_load(qapp):
    sheet = SpriteSheet(REAL_ASSETS)
    sheet.load()
    assert sheet.tile_size(AnimState.IDLE) == (48, 48)
    assert sheet.tile_size(AnimState.RUNNING) == (48, 48)
    assert sheet.frame_count(AnimState.IDLE) == 4
    assert sheet.frame_count(AnimState.RUNNING) == 6
    for direction in Direction:
        frame = sheet.get(AnimState.RUNNING, direction, 0)
        assert (frame.width(), frame.height()) == (SPRITE_SIZE, SPRITE_SIZE)


def test_legacy_shadow_bar_is_cropped(qapp, tmp_path):
    def paint(p, c, r, rect):
        p.fillRect(rect.x(), rect.y() + 10, rect.width(), 2, QColor("red"))     # body
        p.fillRect(rect.x(), rect.y() + 43, rect.width(), 2, QColor("black"))   # shadow bar
    sheet = SpriteSheet(make_assets(tmp_path, 48, paint=paint))
    frame = sheet.get(AnimState.IDLE, Direction.SE, 0)
    scale = SPRITE_SIZE // 48
    assert alpha_at(frame, 96, 10 * scale + 1) == 255
    assert alpha_at(frame, 96, 43 * scale + 1) == 0


def test_hires_tiles_use_full_tile(qapp, tmp_path):
    def paint(p, c, r, rect):
        p.fillRect(rect.x(), rect.y() + rect.height() - 4, rect.width(), 4, QColor("blue"))
    sheet = SpriteSheet(make_assets(tmp_path, 96, paint=paint))
    assert sheet.tile_size(AnimState.IDLE) == (96, 96)
    frame = sheet.get(AnimState.RUNNING, Direction.NW, 5)
    assert (frame.width(), frame.height()) == (SPRITE_SIZE, SPRITE_SIZE)
    assert alpha_at(frame, 96, SPRITE_SIZE - 2) == 255  # bottom rows survive (no shadow crop)


def test_large_tiles_downscale_to_sprite_size(qapp, tmp_path):
    sheet = SpriteSheet(make_assets(tmp_path, 384))
    assert sheet.tile_size(AnimState.IDLE) == (384, 384)
    frame = sheet.get(AnimState.IDLE, Direction.SW, 3)
    assert (frame.width(), frame.height()) == (SPRITE_SIZE, SPRITE_SIZE)
    expected = cell_color(Direction.SW.value * 10 + 3)
    assert rgb_at(frame, 96, 96) == (expected.red(), expected.green(), expected.blue())
    assert alpha_at(frame, 2, 2) == 0


def test_non_square_tiles_keep_aspect_ratio(qapp, tmp_path):
    def paint(p, c, r, rect):
        p.fillRect(rect, QColor("green"))
    sheet = SpriteSheet(make_assets(tmp_path, 128, tile_h=64, paint=paint))  # 2:1, not legacy
    frame = sheet.get(AnimState.IDLE, Direction.NE, 0)
    assert (frame.width(), frame.height()) == (SPRITE_SIZE, SPRITE_SIZE)
    assert alpha_at(frame, 96, 10) == 0                   # empty band above
    assert alpha_at(frame, 96, SPRITE_SIZE - 10) == 255   # tile stands on the bottom edge


def test_missing_directional_sheet_raises(qapp, tmp_path):
    write_grid(tmp_path / "idle.png", 4, 4, 48, 48, solid_block)
    with pytest.raises(RuntimeError, match="run.png"):
        SpriteSheet(tmp_path).load()


# -- emotion sheets --------------------------------------------------------------

def test_emotion_sheet_frames_are_row_major(qapp, tmp_path):
    assets = make_assets(tmp_path)
    write_emotion(assets, AnimState.HAPPY)
    sheet = SpriteSheet(assets)
    assert sheet.has_emotion(AnimState.HAPPY)
    assert sheet.frame_count(AnimState.HAPPY) == 9
    for i in range(9):
        frame = sheet.get(AnimState.HAPPY, Direction.SE, i)
        assert (frame.width(), frame.height()) == (SPRITE_SIZE, SPRITE_SIZE)
        c = cell_color(i)
        assert rgb_at(frame, 96, 96) == (c.red(), c.green(), c.blue())


def test_emotion_frames_ignore_direction(qapp, tmp_path):
    assets = make_assets(tmp_path)
    write_emotion(assets, AnimState.EXCITED)
    sheet = SpriteSheet(assets)
    assert sheet.get(AnimState.EXCITED, Direction.NE, 4) is sheet.get(AnimState.EXCITED, Direction.SW, 4)


def test_missing_emotion_falls_back_to_idle(qapp, tmp_path):
    assets = make_assets(tmp_path)
    write_emotion(assets, AnimState.HAPPY)
    sheet = SpriteSheet(assets)
    assert not sheet.has_emotion(AnimState.SAD)
    assert sheet.resolve(AnimState.SAD) == AnimState.IDLE
    assert sheet.frame_count(AnimState.SAD) == sheet.frame_count(AnimState.IDLE)
    for k in range(6):
        assert sheet.get(AnimState.SAD, Direction.NW, k) is sheet.get(AnimState.IDLE, Direction.NW, k)


def test_blank_emotion_cells_are_skipped(qapp, tmp_path):
    assets = make_assets(tmp_path)
    write_emotion(assets, AnimState.CURIOUS, skip={8})
    sheet = SpriteSheet(assets)
    assert sheet.frame_count(AnimState.CURIOUS) == 8


def test_unreadable_emotion_sheet_falls_back(qapp, tmp_path):
    assets = make_assets(tmp_path)
    bad = emotion_sheet_path(AnimState.SAD, assets)
    bad.parent.mkdir(parents=True)
    bad.write_bytes(b"not a png")
    sheet = SpriteSheet(assets)
    assert not sheet.has_emotion(AnimState.SAD)
    assert sheet.get(AnimState.SAD, Direction.SE, 0) is sheet.get(AnimState.IDLE, Direction.SE, 0)


def test_hires_emotion_sheet_scales_down(qapp, tmp_path):
    assets = make_assets(tmp_path)
    write_emotion(assets, AnimState.SAD, cell=288)
    frame = SpriteSheet(assets).get(AnimState.SAD, Direction.SE, 2)
    assert (frame.width(), frame.height()) == (SPRITE_SIZE, SPRITE_SIZE)
    c = cell_color(2)
    assert rgb_at(frame, 96, 96) == (c.red(), c.green(), c.blue())


# -- RockyWidget -------------------------------------------------------------------

@pytest.fixture
def widget(qapp, tmp_path):
    from rocky_pet.rocky_widget import RockyWidget

    assets = make_assets(tmp_path)
    write_emotion(assets, AnimState.HAPPY)
    w = RockyWidget(sheet=SpriteSheet(assets))
    yield w
    w.deleteLater()


def tick_frames(widget, n: int):
    for _ in range(n * widget._ticks_per_frame):
        widget.advance_frame()


def test_widget_loops_emotion(widget):
    widget.set_anim(AnimState.HAPPY, Direction.SE, 30)
    tick_frames(widget, 9)
    assert widget.frame == 0  # wrapped after 9 frames
    assert not widget.is_finished


def test_widget_one_shot_holds_last_frame(widget):
    finished = []
    widget.anim_finished.connect(finished.append)
    widget.set_anim(AnimState.HAPPY, Direction.SE, 30, loop=False)
    tick_frames(widget, 20)
    assert widget.frame == 8
    assert widget.is_finished
    assert finished == [AnimState.HAPPY]
    widget.set_anim(AnimState.HAPPY, Direction.SE, 30, loop=False)  # replay restarts
    assert widget.frame == 0 and not widget.is_finished


def test_widget_same_anim_only_changes_speed(widget):
    widget.set_anim(AnimState.HAPPY, Direction.SE, 30)
    tick_frames(widget, 3)
    widget.set_anim(AnimState.HAPPY, Direction.NW, 10)  # emotions face the viewer
    assert widget.frame == 3
    assert widget._ticks_per_frame == 3


def test_widget_missing_emotion_plays_idle(widget):
    assert not widget.has_emotion(AnimState.SAD)
    widget.set_anim(AnimState.SAD, Direction.SE, 30)
    tick_frames(widget, 4)
    assert widget.frame == 0  # wrapped with IDLE's 4 frames
    image = widget.grab().toImage()
    assert (image.width(), image.height()) == (SPRITE_SIZE, SPRITE_SIZE)


# -- app wiring --------------------------------------------------------------------

class _FakeRocky:
    def __init__(self, loaded):
        self.loaded = set(loaded)
        self.calls = []

    def has_emotion(self, state):
        return state in self.loaded

    def set_anim(self, state, direction, fps, loop=True):
        self.calls.append((state, direction, fps))


@pytest.mark.parametrize("emotion,state", [
    ("happy", AnimState.HAPPY),
    ("excited", AnimState.EXCITED),
    ("curious", AnimState.CURIOUS),
    ("sad", AnimState.SAD),
])
def test_app_plays_emotion_sheet_when_loaded(qapp, emotion, state):
    from rocky_pet.app import EMOTION_FPS, RockyApp

    fake = SimpleNamespace(rocky=_FakeRocky(EMOTION_STATES), _current_direction=Direction.SW)
    RockyApp._play_emotion_anim(fake, emotion)
    assert fake.rocky.calls == [(state, Direction.SW, EMOTION_FPS[emotion])]


def test_app_falls_back_to_idle_with_emotion_fps(qapp):
    from rocky_pet.app import EMOTION_FPS, IDLE_FPS, RockyApp

    fake = SimpleNamespace(rocky=_FakeRocky([]), _current_direction=Direction.NE)
    RockyApp._play_emotion_anim(fake, "sad")
    RockyApp._play_emotion_anim(fake, "unknown")
    assert fake.rocky.calls == [
        (AnimState.IDLE, Direction.NE, EMOTION_FPS["sad"]),
        (AnimState.IDLE, Direction.NE, IDLE_FPS),
    ]
