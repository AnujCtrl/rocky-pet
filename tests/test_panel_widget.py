"""Offscreen widget tests for the question/gift panel (GitHub issue #2).

Every choice and gift label must be fully visible inside the rounded panel box,
the panel must resize cleanly when its contents change, and ``show_near`` must
keep the whole panel on screen. Run with ``QT_QPA_PLATFORM=offscreen``.
"""
import gc
import itertools

import pytest
from PyQt6.QtCore import QEvent, QPoint, QPointF, QRect, Qt
from PyQt6.QtGui import QFontMetrics, QGuiApplication, QMouseEvent
from PyQt6.QtTest import QTest
from PyQt6.QtWidgets import QApplication, QLabel

from rocky_pet import panel_widget
from rocky_pet.content import ContentManager
from rocky_pet.panel_widget import DraggableItem, PanelWidget

CONTENT = ContentManager()
QUESTIONS = CONTENT.questions
GIFT_NAMES = [g.name for g in CONTENT.gift_items]
APP_PROMPT = "Drag your answer to Rocky!"  # what app.py actually puts on the panel
SCREEN_MARGIN = 10
OVERLONG_CHOICE = (
    "Ask Rocky about the xenonite tunnel he built to rescue Grace "
    "from the thick Adrian atmosphere"
)


# ---------------------------------------------------------------- helpers ---

@pytest.fixture
def panel(qapp):
    p = PanelWidget()
    yield p
    p.hide()


def panel_items(panel):
    return panel.findChildren(
        DraggableItem, options=Qt.FindChildOption.FindDirectChildrenOnly
    )


def items_by_name(panel):
    return {item.item_name: item for item in panel_items(panel)}


def plain_labels(panel):
    """The panel's own text labels (question + hint), not the draggable items."""
    return [
        w for w in panel.findChildren(
            QLabel, options=Qt.FindChildOption.FindDirectChildrenOnly
        )
        if not isinstance(w, DraggableItem)
    ]


def natural_width(names):
    """Widest width any of ``names`` needs to show its whole text."""
    return max(DraggableItem(name).sizeHint().width() for name in names)


def text_fits(label):
    """True when the label's whole text fits inside its padded content box."""
    fm = QFontMetrics(label.font())
    box = label.contentsRect()
    text = label.text()
    if label.wordWrap():
        needed = fm.boundingRect(
            QRect(0, 0, box.width(), 100_000),
            Qt.TextFlag.TextWordWrap.value,
            text,
        )
        return needed.width() <= box.width() and needed.height() <= box.height()
    width = max(fm.horizontalAdvance(text), fm.boundingRect(text).width())
    return width <= box.width() and fm.height() <= box.height()


def assert_panel_fits(panel, names):
    """Every item is present, unclipped, non-overlapping and inside the box.

    Deliberately runs without processing events: app.py positions the panel
    straight after show_question()/show_gifts(), so all of this must already
    hold when those calls return.
    """
    items = panel_items(panel)
    assert sorted(i.item_name for i in items) == sorted(names), "stale or missing items"

    inner = panel.rect().marginsRemoved(panel.layout().contentsMargins())
    for item in items:
        name = repr(item.item_name)
        assert item.isVisible(), f"{name} is not shown"
        assert inner.contains(item.geometry()), (
            f"{name} at {item.geometry()} spills outside the panel box {inner}"
        )
        if not item.wordWrap():
            assert item.width() >= item.sizeHint().width(), (
                f"{name} squeezed to {item.width()}px, needs {item.sizeHint().width()}px"
            )
            assert item.height() >= item.sizeHint().height(), f"{name} clipped vertically"
        assert text_fits(item), f"{name} text does not fit its label"

    for a, b in itertools.combinations(items, 2):
        assert not a.geometry().intersects(b.geometry()), (
            f"{a.item_name!r} overlaps {b.item_name!r}"
        )

    for label in plain_labels(panel):
        assert inner.contains(label.geometry()), f"{label.text()!r} spills outside"
        if label.wordWrap():
            assert label.height() >= label.heightForWidth(label.width()), (
                f"{label.text()!r} wrapped text is cut off"
            )
        else:
            assert label.width() >= label.sizeHint().width(), f"{label.text()!r} clipped"

    assert PanelWidget.PANEL_WIDTH <= panel.width() <= PanelWidget.MAX_PANEL_WIDTH


def fresh_size(choices):
    """Size a brand-new panel picks for ``choices`` (no layout history)."""
    p = PanelWidget()
    p.show_question(APP_PROMPT, choices)
    size = p.size()
    p.hide()
    return size


def available_geometry():
    return QGuiApplication.primaryScreen().availableGeometry()


def assert_on_screen(panel, geo):
    assert panel.x() >= geo.x() + SCREEN_MARGIN, "past the left edge"
    assert panel.y() >= geo.y() + SCREEN_MARGIN, "past the top edge"
    assert panel.x() + panel.width() <= geo.x() + geo.width() - SCREEN_MARGIN, (
        "past the right edge"
    )
    assert panel.y() + panel.height() <= geo.y() + geo.height() - SCREEN_MARGIN, (
        "past the bottom edge"
    )


class _FakeScreen:
    def __init__(self, rect):
        self._rect = rect

    def availableGeometry(self):
        return QRect(self._rect)


def _use_screen(monkeypatch, screen):
    """Make ``panel_widget`` see ``screen`` (or None) as the primary screen."""

    class _FakeGuiApplication:
        @staticmethod
        def primaryScreen():
            return screen

    monkeypatch.setattr(panel_widget, "QGuiApplication", _FakeGuiApplication)


# ------------------------------------------------------- no clipping: data ---

@pytest.mark.parametrize("question", QUESTIONS, ids=[q.text for q in QUESTIONS])
def test_every_question_fits_without_clipping(panel, question):
    panel.show_question(question.text, question.choices)
    assert_panel_fits(panel, question.choices)


def test_real_choices_never_need_wrapping(panel):
    for q in QUESTIONS:
        panel.show_question(APP_PROMPT, q.choices)
        assert not any(i.wordWrap() for i in panel_items(panel)), q.choices


def test_all_questions_fit_when_one_panel_is_reused(panel):
    for q in QUESTIONS:
        panel.show_question(APP_PROMPT, q.choices)
        assert_panel_fits(panel, q.choices)


def test_four_longest_gift_names_fit(panel):
    longest = sorted(GIFT_NAMES, key=len, reverse=True)[:4]
    panel.show_gifts(longest)
    assert_panel_fits(panel, longest)


def test_every_four_gift_combination_fits(panel):
    # app.py shows a random 4 of the 10 gifts; check all 210 combinations.
    for combo in itertools.combinations(GIFT_NAMES, 4):
        panel.show_gifts(list(combo))
        assert_panel_fits(panel, combo)


def test_gift_panel_uses_gift_wording(panel):
    panel.show_question(APP_PROMPT, QUESTIONS[0].choices)
    panel.show_gifts(GIFT_NAMES[:4])
    texts = {label.text() for label in plain_labels(panel)}
    assert texts == {"Give Rocky a gift!", "Drag gift to Rocky!"}


# ------------------------------------------------------------ grid layout ---

def test_four_choices_form_a_balanced_two_by_two_grid(panel):
    choices = ["Astrophage", "I talk to you, Rocky!", "Xenon", "Plutonium"]
    panel.show_question(APP_PROMPT, choices)
    assert_panel_fits(panel, choices)
    items = panel_items(panel)
    assert len({i.y() for i in items}) == 2, "expected two rows"
    assert len({i.x() for i in items}) == 2, "expected two columns"
    assert len({i.width() for i in items}) == 1, "grid cells should share one width"
    left_gap = min(i.x() for i in items)
    right_gap = panel.width() - max(i.x() + i.width() for i in items)
    assert abs(left_gap - right_gap) <= 1, "grid should be centred in the box"


def test_two_short_choices_share_one_row(panel):
    panel.show_question(APP_PROMPT, ["Yes!", "Later"])
    assert_panel_fits(panel, ["Yes!", "Later"])
    assert len({i.y() for i in panel_items(panel)}) == 1


def test_odd_last_choice_is_centred_on_its_own_row(panel):
    choices = ["Moon", "Mars", "Everywhere!"]
    panel.show_question(APP_PROMPT, choices)
    assert_panel_fits(panel, choices)
    by_name = items_by_name(panel)
    last = by_name["Everywhere!"]
    assert last.y() > by_name["Moon"].y()
    assert last.width() == by_name["Moon"].width()
    assert abs(last.geometry().center().x() - panel.rect().center().x()) <= 1


def test_overlong_choice_wraps_instead_of_stretching_the_panel(panel):
    choices = [OVERLONG_CHOICE, "Okay"]
    panel.show_question(APP_PROMPT, choices)
    assert_panel_fits(panel, choices)
    assert panel.width() <= PanelWidget.MAX_PANEL_WIDTH
    assert items_by_name(panel)[OVERLONG_CHOICE].wordWrap()


# --------------------------------------------------------------- resizing ---

def test_size_is_final_as_soon_as_show_question_returns(panel):
    # app.py calls show_near() straight after show_question(), before the
    # event loop runs, so width()/height() must already be correct.
    widest = max(QUESTIONS, key=lambda q: natural_width(q.choices))
    panel.show_question(APP_PROMPT, widest.choices)
    expected = panel.size()
    QApplication.processEvents()
    assert panel.size() == expected


def test_panel_grows_and_shrinks_back_when_switching(panel):
    short = ["Yes!", "Later"]
    long = [OVERLONG_CHOICE, "Room temperature", "Alpha Centauri", "Okay"]

    panel.show_question(APP_PROMPT, short)
    short_size = panel.size()
    assert short_size.width() == PanelWidget.PANEL_WIDTH

    panel.show_question(APP_PROMPT, long)
    assert_panel_fits(panel, long)
    long_size = panel.size()
    assert long_size.width() > short_size.width()
    assert long_size.height() > short_size.height()
    # The app's event loop runs while the tall panel is up; that is when Qt
    # raises the window's layout-enforced minimum height to the tall size.
    QApplication.processEvents()

    panel.show_question(APP_PROMPT, short)
    assert_panel_fits(panel, short)
    assert panel.size() == short_size
    QApplication.processEvents()

    panel.show_question(APP_PROMPT, long)
    assert panel.size() == long_size


def test_panel_shrinks_when_reshown_after_being_hidden(panel):
    # The real flow in app.py: a tall panel is answered (panel.hide()), and
    # the next, shorter question is populated while the panel is hidden.
    short = ["Yes!", "Later"]
    long = [OVERLONG_CHOICE, "Room temperature", "Alpha Centauri", "Okay"]
    panel.show_question(APP_PROMPT, long)
    QApplication.processEvents()
    tall = panel.size()
    panel.hide()

    panel.show_question(APP_PROMPT, short)
    assert_panel_fits(panel, short)
    assert panel.size() == fresh_size(short)
    assert panel.height() < tall.height()


def test_switching_layouts_matches_a_fresh_panel(panel):
    widest = max(QUESTIONS, key=lambda q: natural_width(q.choices)).choices
    narrowest = min(QUESTIONS, key=lambda q: natural_width(q.choices)).choices
    gifts = sorted(GIFT_NAMES, key=len, reverse=True)[:4]
    one_column = [OVERLONG_CHOICE, "Okay", "Later"]  # QGridLayout keeps old rows/cols
    sequence = (
        widest, narrowest, ["Yes!", "Later"], one_column, widest,
        gifts, one_column, ["Yes!", "Later"], narrowest,
    )
    for choices in sequence:
        panel.show_question(APP_PROMPT, choices)
        assert_panel_fits(panel, choices)
        assert panel.size() == fresh_size(choices), choices
        QApplication.processEvents()  # as the app's event loop would between panels


def test_replaced_items_are_removed_and_freed(panel):
    for q in QUESTIONS:
        panel.show_question(APP_PROMPT, q.choices)
        panel.show_gifts(GIFT_NAMES[:4])
    final = QUESTIONS[0].choices
    panel.show_question(APP_PROMPT, final)

    # Removed synchronously: nothing stale left on the panel, even before
    # the event loop gets a chance to run deferred deletes.
    assert sorted(i.item_name for i in panel_items(panel)) == sorted(final)

    gc.collect()
    leftovers = [
        w for w in QApplication.allWidgets()
        if isinstance(w, DraggableItem) and (w.parent() is None or w.window() is panel)
    ]
    assert sorted(w.item_name for w in leftovers) == sorted(final)


# --------------------------------------------------------------- show_near ---

def test_show_near_uses_requested_spot_when_there_is_room(panel):
    panel.show_gifts(GIFT_NAMES[:4])
    geo = available_geometry()
    x, y = geo.center().x(), geo.y() + 100
    panel.show_near(x, y)
    assert panel.pos() == QPoint(x - panel.width() // 2, y + 40)


def test_show_near_clamps_at_top_left_corner(panel):
    panel.show_gifts(GIFT_NAMES[:4])
    geo = available_geometry()
    panel.show_near(geo.x(), geo.y())
    assert panel.x() == geo.x() + SCREEN_MARGIN
    assert_on_screen(panel, geo)


def test_show_near_clamps_at_bottom_right_corner(panel):
    panel.show_question(APP_PROMPT, QUESTIONS[0].choices)
    geo = available_geometry()
    panel.show_near(geo.x() + geo.width() - 1, geo.y() + geo.height() - 1)
    assert panel.pos() == QPoint(
        geo.x() + geo.width() - SCREEN_MARGIN - panel.width(),
        geo.y() + geo.height() - SCREEN_MARGIN - panel.height(),
    )
    assert_on_screen(panel, geo)


@pytest.mark.parametrize(
    "x, y",
    [(-5000, -5000), (5000, 5000), (-5000, 5000), (5000, -5000), (400, 99_999)],
)
def test_show_near_keeps_panel_on_screen_for_off_screen_points(panel, x, y):
    panel.show_gifts(sorted(GIFT_NAMES, key=len, reverse=True)[:4])
    panel.show_near(x, y)
    assert_on_screen(panel, available_geometry())


def test_show_near_respects_a_screen_not_at_the_origin(panel, monkeypatch):
    geo = QRect(1920, 200, 1280, 800)  # e.g. a second monitor, below a top bar
    _use_screen(monkeypatch, _FakeScreen(geo))
    panel.show_gifts(GIFT_NAMES[:4])

    panel.show_near(0, 0)
    assert panel.pos() == QPoint(geo.x() + SCREEN_MARGIN, geo.y() + SCREEN_MARGIN)

    panel.show_near(99_999, 99_999)
    assert_on_screen(panel, geo)


def test_show_near_pins_to_top_left_when_panel_is_bigger_than_screen(panel, monkeypatch):
    _use_screen(monkeypatch, _FakeScreen(QRect(0, 0, 200, 100)))
    panel.show_gifts(GIFT_NAMES[:4])
    panel.show_near(150, 80)
    assert panel.pos() == QPoint(SCREEN_MARGIN, SCREEN_MARGIN)


def test_show_near_without_a_screen_falls_back_to_margin(panel, monkeypatch):
    _use_screen(monkeypatch, None)
    panel.show_gifts(GIFT_NAMES[:4])
    panel.show_near(-50, -500)
    assert panel.pos() == QPoint(SCREEN_MARGIN, SCREEN_MARGIN)
    panel.show_near(500, 300)
    assert panel.pos() == QPoint(500 - panel.width() // 2, 340)


# ------------------------------------------------------------ drag & drop ---

class _FakeDrag:
    """Stands in for QDrag so tests can inspect a drag without a nested loop."""

    instances = []
    on_exec = None

    def __init__(self, source):
        self.source = source
        _FakeDrag.instances.append(self)

    def setMimeData(self, mime):
        self.mime_text = mime.text()

    def setPixmap(self, pixmap):
        self.pixmap_size = pixmap.size()

    def setHotSpot(self, point):
        self.hot_spot = point

    def exec(self, action):
        self.action = action
        self.cursor_during = self.source.cursor().shape()
        if _FakeDrag.on_exec is not None:
            _FakeDrag.on_exec()
        return action


@pytest.fixture
def fake_drag(monkeypatch):
    _FakeDrag.instances = []
    _FakeDrag.on_exec = None
    monkeypatch.setattr(panel_widget, "QDrag", _FakeDrag)
    return _FakeDrag


def test_dragging_an_item_carries_its_name(panel, fake_drag):
    panel.show_gifts(["Friendship Badge", "Astrophage", "Eridian Symbol", "Earth Food"])
    item = items_by_name(panel)["Friendship Badge"]
    assert item.cursor().shape() == Qt.CursorShape.OpenHandCursor

    QTest.mousePress(
        item, Qt.MouseButton.LeftButton, Qt.KeyboardModifier.NoModifier, QPoint(5, 5)
    )

    [drag] = fake_drag.instances
    assert drag.source is item
    assert drag.mime_text == "Friendship Badge"
    assert drag.action == Qt.DropAction.CopyAction
    assert drag.cursor_during == Qt.CursorShape.ClosedHandCursor
    assert drag.pixmap_size == item.size()  # the drag preview is the whole item
    assert drag.hot_spot == QPoint(5, 5)
    assert item.cursor().shape() == Qt.CursorShape.OpenHandCursor


def test_right_click_does_not_start_a_drag(panel, fake_drag):
    panel.show_gifts(GIFT_NAMES[:2])
    item = panel_items(panel)[0]
    QTest.mousePress(item, Qt.MouseButton.RightButton)
    assert fake_drag.instances == []


def test_repopulating_during_a_drag_does_not_delete_the_dragged_item(panel, fake_drag):
    panel.show_gifts(GIFT_NAMES[:4])
    item = panel_items(panel)[0]

    def repopulate_inside_drag_loop():
        # A real QDrag.exec() runs a nested event loop, which would also run
        # any deferred deletes posted from inside it.
        panel.show_question(APP_PROMPT, QUESTIONS[0].choices)
        QApplication.sendPostedEvents(None, QEvent.Type.DeferredDelete.value)

    fake_drag.on_exec = repopulate_inside_drag_loop
    press = QMouseEvent(
        QEvent.Type.MouseButtonPress, QPointF(5, 5), QPointF(5, 5),
        Qt.MouseButton.LeftButton, Qt.MouseButton.LeftButton,
        Qt.KeyboardModifier.NoModifier,
    )
    item.mousePressEvent(press)  # must not touch a deleted C++ object

    assert item.cursor().shape() == Qt.CursorShape.OpenHandCursor
    assert_panel_fits(panel, QUESTIONS[0].choices)
