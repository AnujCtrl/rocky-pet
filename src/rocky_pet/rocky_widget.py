from PyQt6.QtCore import Qt, pyqtSignal
from PyQt6.QtGui import QMouseEvent, QPainter, QDragEnterEvent, QDropEvent
from PyQt6.QtWidgets import QWidget

from rocky_pet.sprites import AnimState, Direction, SpriteSheet, SPRITE_SIZE


TICK_HZ = 30


class RockyWidget(QWidget):
    clicked = pyqtSignal()
    item_dropped = pyqtSignal(str)
    anim_finished = pyqtSignal(object)  # AnimState of a one-shot that reached its last frame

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

    def mousePressEvent(self, event: QMouseEvent):
        if event.button() == Qt.MouseButton.LeftButton:
            self.clicked.emit()

    def dragEnterEvent(self, event: QDragEnterEvent):
        if event.mimeData().hasText():
            event.acceptProposedAction()

    def dropEvent(self, event: QDropEvent):
        self.item_dropped.emit(event.mimeData().text())
        event.acceptProposedAction()
