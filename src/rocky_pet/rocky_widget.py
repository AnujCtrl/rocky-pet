from PyQt6.QtCore import QPoint, Qt, pyqtSignal
from PyQt6.QtGui import QMouseEvent, QPainter, QDragEnterEvent, QDropEvent
from PyQt6.QtWidgets import QWidget

from rocky_pet.sprites import AnimState, Direction, SpriteSheet, SPRITE_SIZE


TICK_HZ = 30
DRAG_THRESHOLD = 6  # px (Manhattan) the cursor must travel before a press becomes a drag


class RockyWidget(QWidget):
    """Rocky's transparent sprite window.

    A left press that is released within ``DRAG_THRESHOLD`` px is a click
    (:attr:`clicked`, emitted on release).  Moving further picks Rocky up:
    :attr:`drag_started`, then :attr:`drag_moved` with the screen position
    for Rocky's centre on every move (keeping the spot where he was grabbed
    under the cursor), then :attr:`drag_ended` on release.  The widget never
    moves itself; whoever handles ``drag_moved`` places it.
    """

    clicked = pyqtSignal()
    item_dropped = pyqtSignal(str)
    anim_finished = pyqtSignal(object)  # AnimState of a one-shot that reached its last frame
    drag_started = pyqtSignal()
    drag_moved = pyqtSignal(int, int)   # where Rocky's centre should go, in screen coordinates
    drag_ended = pyqtSignal()

    def __init__(self, parent=None, sheet: SpriteSheet | None = None):
        super().__init__(parent)
        self._sheet = sheet if sheet is not None else SpriteSheet()
        self._sheet.load()
        self._state = AnimState.IDLE
        self._direction = Direction.SE
        self._frame = 0
        self._ticks_per_frame = max(1, round(TICK_HZ / 6))
        self._tick_accum = 0
        self._loop = True
        self._finished = False
        self._press_global: QPoint | None = None  # set while the left button is held
        self._grab_offset = QPoint()              # cursor minus Rocky's centre at press time
        self._dragging = False

        self.setFixedSize(SPRITE_SIZE, SPRITE_SIZE)
        self.setWindowFlags(
            Qt.WindowType.FramelessWindowHint
            | Qt.WindowType.WindowStaysOnTopHint
            | Qt.WindowType.Tool
            | Qt.WindowType.NoDropShadowWindowHint
        )
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)
        self.setAcceptDrops(True)

    # -- animation -------------------------------------------------------

    @property
    def state(self) -> AnimState:
        return self._state

    @property
    def frame(self) -> int:
        return self._frame

    @property
    def is_finished(self) -> bool:
        """True once a one-shot animation is holding its last frame."""
        return self._finished

    def has_emotion(self, state: AnimState) -> bool:
        return self._sheet.has_emotion(state)

    def set_anim(self, state: AnimState, direction: Direction, fps: int, loop: bool = True):
        """Play ``state`` facing ``direction`` at ``fps``.

        Looping animations wrap forever.  With ``loop=False`` the animation
        plays once, holds its last frame and emits :attr:`anim_finished`.
        Re-requesting the animation already playing only changes its speed,
        so callers can set it every tick; a finished one-shot restarts.
        """
        ticks_per_frame = max(1, round(TICK_HZ / max(fps, 1)))
        directional = self._sheet.resolve(state) in (AnimState.IDLE, AnimState.RUNNING)
        same = (
            state == self._state
            and (direction == self._direction or not directional)
            and loop == self._loop
            and not self._finished
        )
        self._direction = direction
        self._ticks_per_frame = ticks_per_frame
        if same:
            return
        self._state = state
        self._loop = loop
        self._finished = False
        self._frame = 0
        self._tick_accum = 0
        self.update()

    def advance_frame(self):
        if self._finished:
            return
        self._tick_accum += 1
        if self._tick_accum < self._ticks_per_frame:
            return
        self._tick_accum = 0
        count = self._sheet.frame_count(self._state)
        if not self._loop and self._frame >= count - 1:
            self._finished = True
            self.anim_finished.emit(self._state)
            return
        self._frame = (self._frame + 1) % count
        self.update()

    # -- window ----------------------------------------------------------

    def move_to(self, x: int, y: int):
        self.move(x - SPRITE_SIZE // 2, y - SPRITE_SIZE // 2)

    def paintEvent(self, event):
        pixmap = self._sheet.get(self._state, self._direction, self._frame)
        painter = QPainter(self)
        # Frames are pre-scaled to the widget size; if Qt still has to scale
        # (HiDPI), nearest-neighbour keeps the pixel art crisp.
        painter.setRenderHint(QPainter.RenderHint.SmoothPixmapTransform, False)
        painter.drawPixmap(0, 0, pixmap)
        painter.end()

    # -- mouse: click vs drag-and-carry ------------------------------------

    @property
    def is_dragging(self) -> bool:
        return self._dragging

    def mousePressEvent(self, event: QMouseEvent):
        if event.button() != Qt.MouseButton.LeftButton:
            super().mousePressEvent(event)
            return
        # Global coordinates: the window moves under the cursor while dragging.
        pos = event.globalPosition().toPoint()
        centre = QPoint(self.x() + SPRITE_SIZE // 2, self.y() + SPRITE_SIZE // 2)
        self._press_global = pos
        self._grab_offset = pos - centre
        self._dragging = False
        event.accept()

    def mouseMoveEvent(self, event: QMouseEvent):
        if self._press_global is None or not (event.buttons() & Qt.MouseButton.LeftButton):
            super().mouseMoveEvent(event)
            return
        pos = event.globalPosition().toPoint()
        if not self._dragging:
            if (pos - self._press_global).manhattanLength() < DRAG_THRESHOLD:
                return
            self._dragging = True
            self.setCursor(Qt.CursorShape.ClosedHandCursor)
            self.drag_started.emit()
        centre = pos - self._grab_offset
        self.drag_moved.emit(centre.x(), centre.y())
        event.accept()

    def mouseReleaseEvent(self, event: QMouseEvent):
        if event.button() != Qt.MouseButton.LeftButton or self._press_global is None:
            super().mouseReleaseEvent(event)
            return
        was_dragging = self._dragging
        self._end_press()
        event.accept()
        if not was_dragging:
            self.clicked.emit()

    def hideEvent(self, event):
        # Hidden mid-gesture (e.g. the show/hide hotkey): the release will never
        # reach us, so finish the drag now and swallow the would-be click.
        self._end_press()
        super().hideEvent(event)

    def _end_press(self):
        """Forget the current press; if it had become a drag, end it."""
        was_dragging = self._dragging
        self._press_global = None
        self._dragging = False
        if was_dragging:
            self.unsetCursor()
            self.drag_ended.emit()

    def dragEnterEvent(self, event: QDragEnterEvent):
        if event.mimeData().hasText():
            event.acceptProposedAction()

    def dropEvent(self, event: QDropEvent):
        self.item_dropped.emit(event.mimeData().text())
        event.acceptProposedAction()
