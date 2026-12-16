from pathlib import Path
from types import SimpleNamespace

import pytest
from PyQt6.QtCore import QPoint, QPointF, QRect, Qt
from PyQt6.QtGui import QColor, QImage, QMouseEvent, QPainter, QPixmap

from rocky_pet.sprites import (
    ACTION_STATES,
    EMOTION_STATES,
    FRONT_FACING_STATES,
    SPRITE_SIZE,
    AnimState,
    Direction,
    SpriteSheet,
    _fit_to_sprite,
    emotion_sheet_path,
    has_legacy_shadow,
    tile_size,
)


REAL_ASSETS = Path(__file__).resolve().parents[1] / "src" / "rocky_pet" / "assets"


def cell_color(i: int) -> QColor:
    """A distinct, valid colour for each cell index 0..39 (row * 10 + col or frame index)."""
    return QColor(20 + 25 * (i % 10), 220 - 20 * (i % 10), 40 + 50 * (i // 10 % 4), 255)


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


def test_anim_states_include_actions():
    names = {s.name for s in AnimState}
    assert {"SLEEP", "GREETING", "THINKING", "DRAGGED"} <= names
    assert set(ACTION_STATES) == {AnimState.SLEEP, AnimState.GREETING, AnimState.THINKING, AnimState.DRAGGED}
    assert FRONT_FACING_STATES == EMOTION_STATES + ACTION_STATES
    assert AnimState.IDLE not in FRONT_FACING_STATES and AnimState.RUNNING not in FRONT_FACING_STATES


def test_action_sheet_paths_match_asset_contract():
    assert [emotion_sheet_path(s, Path("/a")).name for s in ACTION_STATES] == [
        "sleep.png", "greeting.png", "thinking.png", "dragged.png",
    ]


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

def test_real_sheets_load(qapp):
    """The shipped sheets load whichever layout they use (legacy 48 px or new 96 px)."""
    sheet = SpriteSheet(REAL_ASSETS)
    sheet.load()
    for state, filename in ((AnimState.IDLE, "idle.png"), (AnimState.RUNNING, "run.png")):
        image = QImage(str(REAL_ASSETS / filename))
        tile_w, tile_h = sheet.tile_size(state)
        assert tile_w == tile_h == image.height() // 4
        assert sheet.frame_count(state) == image.width() // tile_h
    assert (sheet.frame_count(AnimState.IDLE), sheet.frame_count(AnimState.RUNNING)) in {(4, 6), (8, 10)}
    for direction in Direction:
        frame = sheet.get(AnimState.RUNNING, direction, 0)
        assert (frame.width(), frame.height()) == (SPRITE_SIZE, SPRITE_SIZE)
    for state in FRONT_FACING_STATES:  # every optional sheet on disk loads (or falls back)
        assert sheet.frame_count(state) >= 1


def test_legacy_48px_sheets_autodetect_frame_counts(qapp, tmp_path):
    sheet = SpriteSheet(make_assets(tmp_path, 48))  # 192x192 idle, 288x192 run
    assert sheet.tile_size(AnimState.IDLE) == (48, 48)
    assert sheet.tile_size(AnimState.RUNNING) == (48, 48)
    assert sheet.frame_count(AnimState.IDLE) == 4
    assert sheet.frame_count(AnimState.RUNNING) == 6


def test_new_96px_sheets_autodetect_frame_counts(qapp, tmp_path):
    write_grid(tmp_path / "idle.png", 8, 4, 96, 96, solid_block)    # 768x384
    write_grid(tmp_path / "run.png", 10, 4, 96, 96, solid_block)    # 960x384
    sheet = SpriteSheet(tmp_path)
    assert sheet.tile_size(AnimState.IDLE) == (96, 96)
    assert sheet.tile_size(AnimState.RUNNING) == (96, 96)
    assert sheet.frame_count(AnimState.IDLE) == 8
    assert sheet.frame_count(AnimState.RUNNING) == 10
    for direction in Direction:
        for col in range(10):
            frame = sheet.get(AnimState.RUNNING, direction, col)
            assert (frame.width(), frame.height()) == (SPRITE_SIZE, SPRITE_SIZE)
            expected = cell_color(direction.value * 10 + col)
            assert rgb_at(frame, 96, 96) == (expected.red(), expected.green(), expected.blue())
    # frame indices wrap at the detected count
    assert sheet.get(AnimState.IDLE, Direction.NE, 8) is sheet.get(AnimState.IDLE, Direction.NE, 0)


def test_96px_tiles_upscale_exactly_2x_with_hard_pixels(qapp, tmp_path):
    def paint(p, c, r, rect):
        p.fillRect(rect.x() + 50, rect.y() + 20, 1, 40, QColor("red"))  # 1 px wide line
    write_grid(tmp_path / "idle.png", 8, 4, 96, 96, paint)
    write_grid(tmp_path / "run.png", 10, 4, 96, 96, paint)
    frame = SpriteSheet(tmp_path).get(AnimState.IDLE, Direction.SE, 3)
    assert (frame.width(), frame.height()) == (SPRITE_SIZE, SPRITE_SIZE)
    # nearest-neighbour: the line becomes exactly 2 px wide, no blurred fringe
    assert alpha_at(frame, 100, 60) == 255 and alpha_at(frame, 101, 60) == 255
    assert alpha_at(frame, 99, 60) == 0 and alpha_at(frame, 102, 60) == 0
    assert rgb_at(frame, 100, 60) == (255, 0, 0)


def test_directional_remainder_pixels_are_ignored(qapp, tmp_path):
    write_grid(tmp_path / "idle.png", 8, 4, 96, 96, solid_block)
    write_grid(tmp_path / "run.png", 10, 4, 96, 96, solid_block)
    padded = QImage(str(tmp_path / "idle.png")).copy(0, 0, 768 + 5, 384)  # sloppy export
    assert padded.save(str(tmp_path / "idle.png"))
    assert SpriteSheet(tmp_path).frame_count(AnimState.IDLE) == 8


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


def test_non_square_tiles_keep_aspect_ratio(qapp):
    # Directional sheets are now sliced into square tiles (frame count = width //
    # tile height), so the non-square path is exercised on the scaler directly.
    tile = QPixmap(128, 64)  # 2:1
    tile.fill(QColor("green"))
    frame = _fit_to_sprite(tile)
    assert (frame.width(), frame.height()) == (SPRITE_SIZE, SPRITE_SIZE)
    assert alpha_at(frame, 96, 10) == 0                   # empty band above
    assert alpha_at(frame, 96, SPRITE_SIZE - 10) == 255   # tile stands on the bottom edge


def test_wide_sheet_is_read_as_square_tiles(qapp, tmp_path):
    sheet = SpriteSheet(make_assets(tmp_path, 128, tile_h=64))  # 512x256 idle
    assert sheet.tile_size(AnimState.IDLE) == (64, 64)
    assert sheet.frame_count(AnimState.IDLE) == 8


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


# -- N x 1 strip sheets (96 px pixel art) ----------------------------------------

# Asset contract: emotions/<name>.png strips of 96x96 frames.
STRIP_FRAMES = {
    AnimState.HAPPY: 12,
    AnimState.EXCITED: 12,
    AnimState.CURIOUS: 12,
    AnimState.SAD: 12,
    AnimState.SLEEP: 12,
    AnimState.GREETING: 12,
    AnimState.THINKING: 10,
    AnimState.DRAGGED: 8,
}


def write_strip(assets: Path, state: AnimState, frames: int, cell: int = 96,
                skip: set[int] = frozenset()) -> Path:
    def paint(p, c, r, rect):
        if c not in skip:
            p.fillRect(rect.adjusted(8, 8, -8, -8), cell_color(c))
    return write_grid(emotion_sheet_path(state, assets), frames, 1, cell, cell, paint)


def test_strip_contract_covers_every_front_facing_state():
    assert set(STRIP_FRAMES) == set(FRONT_FACING_STATES)


@pytest.mark.parametrize("state,frames", list(STRIP_FRAMES.items()), ids=lambda v: getattr(v, "name", v))
def test_strip_sheet_frames_in_order(qapp, tmp_path, state, frames):
    assets = make_assets(tmp_path)
    path = write_strip(assets, state, frames)
    assert QImage(str(path)).size().width() == frames * 96
    sheet = SpriteSheet(assets)
    assert sheet.has_emotion(state)
    assert sheet.resolve(state) == state
    assert sheet.frame_count(state) == frames
    for i in range(frames):
        frame = sheet.get(state, Direction.NW, i)
        assert (frame.width(), frame.height()) == (SPRITE_SIZE, SPRITE_SIZE)
        c = cell_color(i)
        assert rgb_at(frame, 96, 96) == (c.red(), c.green(), c.blue())
    assert sheet.get(state, Direction.SE, frames) is sheet.get(state, Direction.NE, 0)  # wraps


def test_strip_frames_upscale_exactly_2x_with_hard_pixels(qapp, tmp_path):
    assets = make_assets(tmp_path)

    def paint(p, c, r, rect):
        p.fillRect(rect.x() + 30, rect.y() + 10, 1, 70, QColor("blue"))
    write_grid(emotion_sheet_path(AnimState.SLEEP, assets), 12, 1, 96, 96, paint)
    frame = SpriteSheet(assets).get(AnimState.SLEEP, Direction.SE, 5)
    assert alpha_at(frame, 60, 100) == 255 and alpha_at(frame, 61, 100) == 255
    assert alpha_at(frame, 59, 100) == 0 and alpha_at(frame, 62, 100) == 0


def test_square_sheets_still_load_for_action_states(qapp, tmp_path):
    assets = make_assets(tmp_path)
    for state in ACTION_STATES:
        write_emotion(assets, state)  # legacy 3x3 square
    sheet = SpriteSheet(assets)
    for state in ACTION_STATES:
        assert sheet.has_emotion(state)
        assert sheet.frame_count(state) == 9
        c = cell_color(4)
        assert rgb_at(sheet.get(state, Direction.SE, 4), 96, 96) == (c.red(), c.green(), c.blue())


def test_blank_strip_frames_are_skipped(qapp, tmp_path):
    assets = make_assets(tmp_path)
    write_strip(assets, AnimState.DRAGGED, 8, skip={7})
    assert SpriteSheet(assets).frame_count(AnimState.DRAGGED) == 7


def test_hires_strip_scales_down_smoothly(qapp, tmp_path):
    assets = make_assets(tmp_path)
    write_strip(assets, AnimState.GREETING, 4, cell=384)
    sheet = SpriteSheet(assets)
    assert sheet.frame_count(AnimState.GREETING) == 4
    frame = sheet.get(AnimState.GREETING, Direction.SE, 3)
    assert (frame.width(), frame.height()) == (SPRITE_SIZE, SPRITE_SIZE)
    c = cell_color(3)
    assert rgb_at(frame, 96, 96) == (c.red(), c.green(), c.blue())


def test_strip_remainder_pixels_are_ignored(qapp, tmp_path):
    assets = make_assets(tmp_path)
    path = write_strip(assets, AnimState.THINKING, 10)
    padded = QImage(str(path)).copy(0, 0, 960 + 7, 96)
    assert padded.save(str(path))
    assert SpriteSheet(assets).frame_count(AnimState.THINKING) == 10


@pytest.mark.parametrize("state", ACTION_STATES, ids=lambda s: s.name)
def test_missing_action_sheet_falls_back_to_idle(qapp, tmp_path, state):
    assets = make_assets(tmp_path)
    write_strip(assets, AnimState.HAPPY, 12)
    sheet = SpriteSheet(assets)
    assert not sheet.has_emotion(state)
    assert sheet.resolve(state) == AnimState.IDLE
    assert sheet.frame_count(state) == sheet.frame_count(AnimState.IDLE)
    assert sheet.get(state, Direction.SW, 1) is sheet.get(AnimState.IDLE, Direction.SW, 1)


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


def test_widget_loops_detected_96px_frame_counts(qapp, tmp_path):
    from rocky_pet.rocky_widget import RockyWidget

    write_grid(tmp_path / "idle.png", 8, 4, 96, 96, solid_block)
    write_grid(tmp_path / "run.png", 10, 4, 96, 96, solid_block)
    write_strip(tmp_path, AnimState.THINKING, 10)
    w = RockyWidget(sheet=SpriteSheet(tmp_path))
    try:
        w.set_anim(AnimState.IDLE, Direction.SE, 30)
        tick_frames(w, 7)
        assert w.frame == 7
        tick_frames(w, 1)
        assert w.frame == 0
        w.set_anim(AnimState.THINKING, Direction.SE, 30, loop=False)
        tick_frames(w, 20)
        assert w.frame == 9 and w.is_finished
    finally:
        w.deleteLater()


# -- RockyWidget click vs drag-and-carry ----------------------------------------

WIDGET_POS = QPoint(1000, 500)  # top-left corner; Rocky's centre is +96, +96


def _mouse(widget, kind, global_pt: QPoint, button, buttons):
    local = QPointF(global_pt - widget.pos())
    return QMouseEvent(kind, local, QPointF(global_pt), button, buttons,
                       Qt.KeyboardModifier.NoModifier)


def press(widget, pt: QPoint, button=Qt.MouseButton.LeftButton):
    widget.mousePressEvent(_mouse(widget, QMouseEvent.Type.MouseButtonPress, pt, button, button))


def move(widget, pt: QPoint, buttons=Qt.MouseButton.LeftButton):
    widget.mouseMoveEvent(_mouse(widget, QMouseEvent.Type.MouseMove, pt, Qt.MouseButton.NoButton, buttons))


def release(widget, pt: QPoint, button=Qt.MouseButton.LeftButton):
    widget.mouseReleaseEvent(_mouse(widget, QMouseEvent.Type.MouseButtonRelease, pt, button,
                                    Qt.MouseButton.NoButton))


@pytest.fixture
def recorder(widget):
    events = []
    widget.clicked.connect(lambda: events.append("clicked"))
    widget.drag_started.connect(lambda: events.append("drag_started"))
    widget.drag_moved.connect(lambda x, y: events.append(("drag_moved", x, y)))
    widget.drag_ended.connect(lambda: events.append("drag_ended"))
    widget.move(WIDGET_POS)
    return events


def test_drag_threshold_is_6px():
    from rocky_pet.rocky_widget import DRAG_THRESHOLD

    assert DRAG_THRESHOLD == 6


def test_press_does_not_click_until_release(widget, recorder):
    start = WIDGET_POS + QPoint(96, 96)
    press(widget, start)
    assert recorder == []
    release(widget, start)
    assert recorder == ["clicked"]


@pytest.mark.parametrize("delta", [QPoint(5, 0), QPoint(0, -5), QPoint(3, 2), QPoint(-2, -3)])
def test_small_jitter_is_still_a_click(widget, recorder, delta):
    start = WIDGET_POS + QPoint(80, 120)
    press(widget, start)
    move(widget, start + delta)
    release(widget, start + delta)
    assert recorder == ["clicked"]
    assert not widget.is_dragging


def test_drag_past_threshold_carries_rocky(widget, recorder):
    start = WIDGET_POS + QPoint(50, 130)          # grabbed off-centre: offset (-46, +34)
    offset = QPoint(50 - 96, 130 - 96)
    press(widget, start)
    move(widget, start + QPoint(6, 0))             # exactly the threshold
    assert widget.is_dragging
    assert widget.cursor().shape() == Qt.CursorShape.ClosedHandCursor
    move(widget, start + QPoint(40, -25))
    widget.move(widget.pos() + QPoint(40, -25))    # the app moves the window under the cursor
    move(widget, start + QPoint(90, 10))
    release(widget, start + QPoint(90, 10))

    centres = [(e[1], e[2]) for e in recorder if isinstance(e, tuple)]
    expected = [start + d - offset for d in (QPoint(6, 0), QPoint(40, -25), QPoint(90, 10))]
    assert centres == [(p.x(), p.y()) for p in expected]
    assert recorder[0] == "drag_started"
    assert recorder[-1] == "drag_ended"
    assert recorder.count("drag_started") == 1 and recorder.count("drag_ended") == 1
    assert "clicked" not in recorder
    assert not widget.is_dragging
    assert widget.cursor().shape() == Qt.CursorShape.ArrowCursor  # cursor restored


def test_click_after_drag_is_a_fresh_gesture(widget, recorder):
    start = WIDGET_POS + QPoint(96, 96)
    press(widget, start)
    move(widget, start + QPoint(30, 30))
    release(widget, start + QPoint(30, 30))
    recorder.clear()
    press(widget, start)
    release(widget, start)
    assert recorder == ["clicked"]


def test_right_button_neither_clicks_nor_drags(widget, recorder):
    start = WIDGET_POS + QPoint(96, 96)
    press(widget, start, Qt.MouseButton.RightButton)
    move(widget, start + QPoint(50, 0), Qt.MouseButton.RightButton)
    release(widget, start + QPoint(50, 0), Qt.MouseButton.RightButton)
    assert recorder == []


def test_hover_without_press_does_nothing(widget, recorder):
    move(widget, WIDGET_POS + QPoint(96, 96), Qt.MouseButton.NoButton)
    move(widget, WIDGET_POS + QPoint(150, 96), Qt.MouseButton.NoButton)
    assert recorder == []


def test_hiding_mid_drag_ends_the_drag(widget, recorder):
    start = WIDGET_POS + QPoint(96, 96)
    widget.show()
    press(widget, start)
    move(widget, start + QPoint(20, 0))
    widget.hide()
    assert recorder[-1] == "drag_ended"
    assert not widget.is_dragging
    release(widget, start + QPoint(20, 0))  # late release: no stray click
    assert "clicked" not in recorder


def test_widget_still_accepts_dropped_items(widget):
    from PyQt6.QtCore import QMimeData
    from PyQt6.QtGui import QDropEvent

    got = []
    widget.item_dropped.connect(got.append)
    mime = QMimeData()
    mime.setText("Astrophage")
    event = QDropEvent(QPointF(10, 10), Qt.DropAction.CopyAction, mime,
                       Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier)
    widget.dropEvent(event)
    assert got == ["Astrophage"]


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


@pytest.mark.parametrize("emotion,state", [
    ("happy", AnimState.HAPPY),
    ("excited", AnimState.EXCITED),
    ("curious", AnimState.CURIOUS),
    ("sad", AnimState.SAD),
    ("greeting", AnimState.GREETING),
    ("thinking", AnimState.THINKING),
    ("sleep", AnimState.SLEEP),
    ("dragged", AnimState.DRAGGED),
])
def test_app_plays_every_front_facing_sheet(qapp, emotion, state):
    from rocky_pet.app import EMOTION_FPS, RockyApp

    fake = SimpleNamespace(rocky=_FakeRocky(FRONT_FACING_STATES), _current_direction=Direction.SE)
    RockyApp._play_emotion_anim(fake, emotion)
    assert fake.rocky.calls == [(state, Direction.SE, EMOTION_FPS[emotion])]


def test_app_animation_tables():
    from rocky_pet.app import EMOTION_ANIM, EMOTION_FPS, IDLE_FPS, RUN_FPS

    assert EMOTION_FPS == {
        "happy": 10, "excited": 12, "curious": 8, "sad": 6,
        "greeting": 10, "thinking": 8, "sleep": 4, "dragged": 12,
    }
    assert set(EMOTION_ANIM) == set(EMOTION_FPS)
    assert set(EMOTION_ANIM.values()) == set(FRONT_FACING_STATES)
    assert all(state.name.lower() == name for name, state in EMOTION_ANIM.items())
    assert (IDLE_FPS, RUN_FPS) == (7, 12)


# -- RockyApp integration: sleep, wake, thinking, greeting, drag-and-carry ------

@pytest.fixture
def rocky_app(qapp, tmp_path, monkeypatch):
    import rocky_pet.app as app_mod
    from rocky_pet.hotkey import GlobalHotkeyManager
    from rocky_pet.rocky_widget import RockyWidget
    from rocky_pet.settings import SettingsManager

    assets = make_assets(tmp_path / "assets")
    for state, frames in STRIP_FRAMES.items():
        write_strip(assets, state, frames)
    monkeypatch.setattr(app_mod, "SettingsManager", lambda: SettingsManager(tmp_path / "settings.json"))
    monkeypatch.setattr(app_mod, "RockyWidget", lambda: RockyWidget(sheet=SpriteSheet(assets)))
    monkeypatch.setattr(app_mod, "GlobalHotkeyManager",
                        lambda: GlobalHotkeyManager(platform="linux", environ={}))
    app = app_mod.RockyApp()
    app.sounds = []
    app._play_emotion_sound = lambda emotion, **kw: app.sounds.append(emotion)
    yield app
    for timer in (app._tick_timer, app._interaction_timer, app._resume_timer,
                  app._ask_timeout_timer, app._intro_timer):
        timer.stop()
    for w in (app.rocky, app.bubble, app.panel):
        w.hide()
        w.deleteLater()
    app.tray.hide()
    app.audio.cleanup()


def test_app_falls_asleep_after_inactivity(rocky_app):
    from rocky_pet.app import SLEEP_TEXT
    from rocky_pet.engine import State

    app = rocky_app
    app.engine.sleep_after_ticks = 3
    for _ in range(3):
        app._on_tick()
    assert app.engine.state == State.SLEEPING
    assert app.rocky.state == AnimState.SLEEP
    assert app.sounds == ["sleep"]
    assert app.bubble.isVisible() and app.bubble._text == SLEEP_TEXT
    assert SLEEP_TEXT == "Zzz... Watch me sleep! Amaze!"
    pos = (app.engine.x, app.engine.y)
    for _ in range(30):
        app._on_tick()
    assert (app.engine.x, app.engine.y) == pos
    assert app.engine.state == State.SLEEPING


def test_app_interaction_timer_lets_rocky_sleep(rocky_app):
    from rocky_pet.engine import State

    rocky_app.engine.set_state(State.SLEEPING)
    rocky_app.sounds.clear()
    rocky_app._on_interaction_timer()
    assert rocky_app.engine.state == State.SLEEPING
    assert rocky_app.sounds == []


def test_app_click_wakes_rocky_with_a_greeting(rocky_app):
    from rocky_pet.app import WAKE_TEXT
    from rocky_pet.engine import State

    app = rocky_app
    app.engine.set_state(State.SLEEPING)
    app.sounds.clear()
    app.rocky.clicked.emit()
    assert app.engine.state == State.GREETING
    assert app.rocky.state == AnimState.GREETING
    assert app.sounds == ["greeting"]
    assert app.bubble._text == WAKE_TEXT == "I am awake! Good good good!"
    assert app._resume_timer.isActive()
    app._resume_roaming()
    assert app.engine.state == State.ROAMING
    assert app.rocky.state == AnimState.RUNNING
    assert app.engine.inactive_ticks == 0


def test_app_click_while_roaming_resets_activity(rocky_app, monkeypatch):
    import rocky_pet.app as app_mod
    from rocky_pet.engine import State

    monkeypatch.setattr(app_mod.random, "random", lambda: 0.1)  # question, not gifts
    rocky_app.engine._inactive_ticks = 500
    rocky_app.rocky.clicked.emit()
    assert rocky_app.engine.state == State.ASKING
    assert rocky_app.engine.inactive_ticks == 0


def test_app_question_plays_thinking_animation(rocky_app):
    from rocky_pet.engine import State

    app = rocky_app
    app.engine._inactive_ticks = 500
    app._ask_question()
    assert app.engine.state == State.ASKING
    assert app.rocky.state == AnimState.THINKING
    assert app.sounds == ["curious"]
    assert app.engine.inactive_ticks == 0
    assert app.panel.isVisible()
    assert app._ask_timeout_timer.isActive()
    app._dismiss_if_asking()
    assert app.engine.state == State.ROAMING and not app.panel.isVisible()


def test_app_spontaneous_question_is_not_user_activity(rocky_app, monkeypatch):
    import rocky_pet.app as app_mod
    from rocky_pet.engine import State

    monkeypatch.setattr(app_mod.random, "random", lambda: 0.1)
    rocky_app.engine._inactive_ticks = 500
    rocky_app._on_interaction_timer()
    assert rocky_app.engine.state == State.ASKING
    assert rocky_app.rocky.state == AnimState.THINKING
    assert rocky_app.engine.inactive_ticks == 500  # an ignored Rocky still gets sleepy


def test_app_gift_panel_plays_thinking_animation(rocky_app):
    from rocky_pet.engine import State

    app = rocky_app
    app.engine._inactive_ticks = 500
    app._show_gift_panel()
    assert app.engine.state == State.ASKING
    assert app.rocky.state == AnimState.THINKING
    assert app.engine.inactive_ticks == 0
    assert app.panel.isVisible()


def test_app_tinkering(rocky_app, monkeypatch):
    import rocky_pet.app as app_mod
    from rocky_pet.engine import State

    monkeypatch.setattr(app_mod.random, "random", lambda: 0.95)
    app = rocky_app
    app._on_interaction_timer()
    assert app.engine.state == State.THINKING
    assert app.rocky.state == AnimState.THINKING
    assert app.sounds == ["thinking"]
    assert app.bubble.isVisible() and app.bubble._text in app_mod.TINKER_TEXTS
    pos = (app.engine.x, app.engine.y)
    app._on_tick()
    assert (app.engine.x, app.engine.y) == pos
    assert app._resume_timer.isActive()
    app._resume_roaming()
    assert app.engine.state == State.ROAMING


def test_app_intro_waves_jazz_hands(rocky_app):
    from rocky_pet.engine import State

    app = rocky_app
    app._start_intro()
    assert app.engine.state == State.INTRO
    assert app.rocky.state == AnimState.GREETING
    assert app.sounds == ["greeting"]
    assert app.bubble._text.startswith("Jazz hands! Hello! I am Rocky!")
    assert app._intro_timer.isActive()
    app._end_intro()
    assert app.engine.state == State.ROAMING
    assert app.rocky.state == AnimState.RUNNING
    assert not app.settings.first_run


def test_app_intro_end_does_not_drop_a_carried_rocky(rocky_app):
    from rocky_pet.engine import State

    rocky_app._start_intro()
    rocky_app._on_drag_started()
    rocky_app._end_intro()
    assert rocky_app.engine.state == State.DRAGGED
    assert rocky_app._interaction_timer.isActive()


def test_app_drag_and_carry(rocky_app):
    from rocky_pet.app import DROP_REACT_MS, DROP_TEXTS
    from rocky_pet.engine import MARGIN, State

    app = rocky_app
    app._show_quote()
    assert app._resume_timer.isActive()
    app.sounds.clear()

    app.rocky.drag_started.emit()
    assert app.engine.state == State.DRAGGED
    assert app.rocky.state == AnimState.DRAGGED
    assert app.sounds == ["dragged"]
    assert not app.bubble.isVisible() and not app.panel.isVisible()
    assert not app._resume_timer.isActive()  # a stale quote timer can't drop him mid-air

    app.rocky.drag_moved.emit(300, 200)
    assert (app.engine.x, app.engine.y) == (300, 200)
    assert app.rocky.pos() == QPoint(300 - SPRITE_SIZE // 2, 200 - SPRITE_SIZE // 2)
    app.rocky.drag_moved.emit(-50, 99999)
    assert (app.engine.x, app.engine.y) == (MARGIN, app.engine.screen_height - MARGIN)
    pos = (app.engine.x, app.engine.y)
    for _ in range(10):
        app._on_tick()
    assert (app.engine.x, app.engine.y) == pos

    app.rocky.drag_ended.emit()
    assert app.engine.state == State.REACTING
    assert app.rocky.state == AnimState.HAPPY
    assert app.bubble.isVisible() and app.bubble._text in DROP_TEXTS
    assert DROP_TEXTS == ("Whoa! Zero-G! Amaze!", "Good placement, human!", "I am dizzy! Good good good!")
    assert app._resume_timer.isActive() and app._resume_timer.interval() == DROP_REACT_MS == 2500
    app._resume_roaming()
    assert app.engine.state == State.ROAMING
    assert app.rocky.state == AnimState.RUNNING


def test_app_drag_wakes_sleeping_rocky_straight_into_dragged(rocky_app):
    from rocky_pet.engine import State

    app = rocky_app
    app.engine.set_state(State.SLEEPING)
    app.sounds.clear()
    app.rocky.drag_started.emit()
    assert app.engine.state == State.DRAGGED
    assert app.rocky.state == AnimState.DRAGGED
    assert app.sounds == ["dragged"]


def test_app_drag_during_question_drops_the_question(rocky_app):
    from rocky_pet.engine import State

    app = rocky_app
    app._ask_question()
    app.rocky.drag_started.emit()
    assert app.engine.state == State.DRAGGED
    assert not app.panel.isVisible()
    assert app._current_question is None
    assert not app._ask_timeout_timer.isActive()
    app.rocky.drag_ended.emit()
    assert app.engine.state == State.REACTING


def test_app_real_mouse_drag_moves_rocky(rocky_app):
    from rocky_pet.engine import State

    app = rocky_app
    app.rocky.move_to(app.engine.x, app.engine.y)
    start_engine = (app.engine.x, app.engine.y)
    centre = app.rocky.pos() + QPoint(SPRITE_SIZE // 2, SPRITE_SIZE // 2)
    clicks = []
    app.rocky.clicked.connect(lambda: clicks.append(1))
    press(app.rocky, centre)
    move(app.rocky, centre + QPoint(30, 20))
    assert app.engine.state == State.DRAGGED
    assert (app.engine.x, app.engine.y) == (start_engine[0] + 30, start_engine[1] + 20)
    release(app.rocky, centre + QPoint(30, 20))
    assert app.engine.state == State.REACTING
    assert clicks == []


def test_app_hotkey_hide_mid_drag_stays_hidden(rocky_app):
    from rocky_pet.engine import State

    app = rocky_app
    app.rocky.show()
    app.rocky.move_to(app.engine.x, app.engine.y)
    centre = app.rocky.pos() + QPoint(SPRITE_SIZE // 2, SPRITE_SIZE // 2)
    press(app.rocky, centre)
    move(app.rocky, centre + QPoint(25, 0))
    assert app.engine.state == State.DRAGGED
    app._toggle_visibility()
    assert app.engine.state == State.HIDDEN
    assert not app.rocky.is_dragging
    app.engine._inactive_ticks = 500
    app._toggle_visibility()
    assert app.engine.state == State.ROAMING
    assert app.engine.inactive_ticks == 0
