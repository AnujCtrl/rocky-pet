from PyQt6.QtCore import QMimeData, QRectF, Qt
from PyQt6.QtGui import (
    QColor,
    QDrag,
    QFont,
    QGuiApplication,
    QMouseEvent,
    QPainter,
    QPainterPath,
    QPixmap,
)
from PyQt6.QtWidgets import QGridLayout, QLabel, QSizePolicy, QVBoxLayout, QWidget


class DraggableItem(QLabel):
    """A choice or gift chip that the user drags onto Rocky.

    The chip always claims enough width to show its whole text. Text wider
    than ``max_width`` wraps onto extra lines instead of being clipped.
    """

    MIN_WIDTH = 70
    MIN_HEIGHT = 32
    # Bold glyphs can overhang their advance width by a pixel; this keeps
    # their ink inside the padding box regardless of font engine rounding.
    TEXT_SLACK = 2

    def __init__(self, name: str, parent=None, *, max_width: int | None = None):
        super().__init__(parent)
        self.item_name = name
        self.setText(name)
        self.setFont(QFont("Segoe UI", 9, QFont.Weight.Bold))
        self.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self.setStyleSheet(
            "QLabel {"
            "  background-color: rgba(255, 240, 200, 220);"
            "  border: 2px solid #B4A078;"
            "  border-radius: 6px;"
            "  padding: 4px 10px;"
            "  color: #3C321E;"
            "}"
            "QLabel:hover {"
            "  background-color: rgba(255, 220, 150, 240);"
            "  border-color: #8B7355;"
            "}"
        )
        self.setCursor(Qt.CursorShape.OpenHandCursor)
        self.setSizePolicy(QSizePolicy.Policy.Preferred, QSizePolicy.Policy.Fixed)
        self._fit_text(max_width)

    def _fit_text(self, max_width: int | None):
        # The stylesheet's padding and border become the label's contents
        # margins, so sizeHint() is the full size needed to show the text.
        natural = self.sizeHint()
        needed = natural.width() + self.TEXT_SLACK
        if max_width is not None and needed > max_width:
            self.setWordWrap(True)
            self.setFixedWidth(max_width)
            height = self.heightForWidth(max_width)
        else:
            self.setMinimumWidth(max(self.MIN_WIDTH, needed))
            height = natural.height()
        self.setFixedHeight(max(self.MIN_HEIGHT, height))

    def mousePressEvent(self, event: QMouseEvent):
        if event.button() == Qt.MouseButton.LeftButton:
            drag = QDrag(self)
            mime = QMimeData()
            mime.setText(self.item_name)
            drag.setMimeData(mime)
            pixmap = QPixmap(self.size())
            pixmap.fill(Qt.GlobalColor.transparent)
            self.render(pixmap)
            drag.setPixmap(pixmap)
            drag.setHotSpot(event.position().toPoint())
            self.setCursor(Qt.CursorShape.ClosedHandCursor)
            drag.exec(Qt.DropAction.CopyAction)
            self.setCursor(Qt.CursorShape.OpenHandCursor)


class PanelWidget(QWidget):
    PANEL_WIDTH = 300  # narrowest the panel gets
    MAX_PANEL_WIDTH = 420  # widest it grows before items stack or wrap
    MAX_COLUMNS = 2
    CONTENT_MARGIN = 16
    ITEM_SPACING = 8
    SCREEN_MARGIN = 10

    def __init__(self, parent=None):
        super().__init__(parent)
        self.setWindowFlags(
            Qt.WindowType.FramelessWindowHint
            | Qt.WindowType.WindowStaysOnTopHint
            | Qt.WindowType.Tool
        )
        self.setAttribute(Qt.WidgetAttribute.WA_TranslucentBackground)

        margin = self.CONTENT_MARGIN
        self._layout = QVBoxLayout(self)
        self._layout.setContentsMargins(margin, margin, margin, margin)
        self._layout.setSpacing(8)

        self._question_label = QLabel()
        self._question_label.setFont(QFont("Segoe UI", 11))
        self._question_label.setWordWrap(True)
        self._question_label.setStyleSheet("color: #3C321E;")
        self._layout.addWidget(self._question_label)

        # Items sit in a grid of equal-width cells, centred in the panel.
        self._items_layout = QGridLayout()
        self._items_layout.setHorizontalSpacing(self.ITEM_SPACING)
        self._items_layout.setVerticalSpacing(self.ITEM_SPACING)
        self._layout.addLayout(self._items_layout)
        self._layout.setAlignment(self._items_layout, Qt.AlignmentFlag.AlignHCenter)
        self._items: list[DraggableItem] = []

        self._hint_label = QLabel("Drag answer to Rocky!")
        self._hint_label.setFont(QFont("Segoe UI", 8))
        self._hint_label.setAlignment(Qt.AlignmentFlag.AlignCenter)
        self._hint_label.setStyleSheet("color: #8B7355;")
        self._layout.addWidget(self._hint_label)

        self.setMinimumWidth(self.PANEL_WIDTH)
        self.setMaximumWidth(self.MAX_PANEL_WIDTH)
        self.hide()

    def _max_item_width(self) -> int:
        margins = self._layout.contentsMargins()
        return self.MAX_PANEL_WIDTH - margins.left() - margins.right()

    def _column_count(self, count: int, cell_width: int) -> int:
        columns = max(1, min(count, self.MAX_COLUMNS))
        available = self._max_item_width()
        while columns > 1 and (
            columns * cell_width + (columns - 1) * self.ITEM_SPACING > available
        ):
            columns -= 1
        return columns

    def _clear_items(self):
        while self._items_layout.count():
            widget = self._items_layout.takeAt(0).widget()
            if widget is not None:
                # Unparenting hides the widget and hands it back to Python, which
                # frees it once nothing refers to it. Unlike deleteLater(), this
                # cannot destroy an item whose drag is still running.
                widget.setParent(None)
        self._items = []

    def _set_items(self, names: list[str]):
        self._clear_items()
        self._items = [
            DraggableItem(name, max_width=self._max_item_width()) for name in names
        ]
        if self._items:
            cell_width = max(item.minimumWidth() for item in self._items)
            columns = self._column_count(len(self._items), cell_width)
            last = len(self._items) - 1
            for index, item in enumerate(self._items):
                item.setMinimumWidth(cell_width)
                row, column = divmod(index, columns)
                if index == last and column == 0 and columns > 1:
                    # A lone last item sits centred under the full row above it.
                    self._items_layout.addWidget(
                        item, row, 0, 1, columns, Qt.AlignmentFlag.AlignHCenter
                    )
                else:
                    self._items_layout.addWidget(item, row, column)
                # A child added to an already visible parent stays hidden (and so
                # is left out of the layout's size) until it is shown explicitly.
                item.show()
        self._fit_to_contents()

    def _fit_to_contents(self):
        """Resize to exactly what the current contents need, larger or smaller."""
        layout = self._layout
        # Activating first refreshes the minimum height the layout enforces on
        # the window. While the panel is hidden (between questions) nothing else
        # does, and a stale, taller minimum would stop the panel shrinking.
        layout.activate()
        minimum = layout.totalMinimumSize()
        width = min(self.MAX_PANEL_WIDTH, max(self.PANEL_WIDTH, minimum.width()))
        if layout.hasHeightForWidth():
            height = max(minimum.height(), layout.totalHeightForWidth(width))
        else:
            height = layout.totalSizeHint().height()
        self.resize(width, height)

    def show_question(self, text: str, choices: list[str]):
        self._question_label.setText(text)
        self._hint_label.setText("Drag answer to Rocky!")
        self._set_items(choices)
        self.show()

    def show_gifts(self, gift_names: list[str]):
        self._question_label.setText("Give Rocky a gift!")
        self._hint_label.setText("Drag gift to Rocky!")
        self._set_items(gift_names)
        self.show()

    def show_near(self, x: int, y: int):
        """Place the panel centred below (x, y), kept fully on screen."""
        left = x - self.width() // 2
        top = y + 40
        margin = self.SCREEN_MARGIN
        screen = QGuiApplication.primaryScreen()
        if screen is None:
            self.move(max(margin, left), max(margin, top))
            return
        area = screen.availableGeometry()
        left = _clamp(left, area.x() + margin, area.x() + area.width() - margin - self.width())
        top = _clamp(top, area.y() + margin, area.y() + area.height() - margin - self.height())
        self.move(left, top)

    def paintEvent(self, event):
        p = QPainter(self)
        p.setRenderHint(QPainter.RenderHint.Antialiasing)
        path = QPainterPath()
        # Inset by half a pixel so the 1px border is drawn inside the widget.
        path.addRoundedRect(QRectF(self.rect()).adjusted(0.5, 0.5, -0.5, -0.5), 12, 12)
        p.fillPath(path, QColor(255, 250, 235, 220))
        p.setPen(QColor(180, 160, 120))
        p.drawPath(path)
        p.end()


def _clamp(value: int, low: int, high: int) -> int:
    """Clamp into [low, high]; if the range is empty, prefer ``low``."""
    return max(low, min(value, high))
