"""Rocky's behaviour state machine: where he is and what he is doing.

The engine is pure logic driven by :meth:`PetEngine.tick` (~30 Hz).  Only
``ROAMING`` moves Rocky on its own; every other state holds him still while
the app plays an animation for it.  ``DRAGGED`` moves him only through
:meth:`PetEngine.drag_to`.

Rocky dozes off (``SLEEPING``) after ``sleep_after_ticks`` roaming/idle ticks
without user activity.  The app calls :meth:`PetEngine.reset_activity` when
the user interacts and :meth:`PetEngine.wake` to wake him up.
"""

import random
from enum import Enum, auto

from PyQt6.QtCore import QObject, pyqtSignal


MARGIN = 64                   # Rocky's centre stays this far inside the screen edges
SLEEP_AFTER_TICKS = 3600      # ~2 minutes at 30 Hz
_SPEEDS = (-2, -1, 1, 2)      # per-axis speeds: never 0, so movement is always diagonal


class State(Enum):
    INTRO = auto()
    ROAMING = auto()
    IDLE = auto()
    ASKING = auto()
    REACTING = auto()
    QUOTING = auto()
    HIDDEN = auto()
    SLEEPING = auto()
    DRAGGED = auto()
    GREETING = auto()
    THINKING = auto()


# States in which Rocky is left to himself, so they count towards falling asleep.
_UNATTENDED_STATES = (State.ROAMING, State.IDLE)


class PetEngine(QObject):
    state_changed = pyqtSignal(object)
    position_changed = pyqtSignal(int, int)

    def __init__(
        self,
        screen_width=1920,
        screen_height=1080,
        parent=None,
        *,
        sleep_after_ticks: int | None = SLEEP_AFTER_TICKS,
    ):
        super().__init__(parent)
        self._state = State.ROAMING
        self.screen_width = screen_width
        self.screen_height = screen_height
        self.x = screen_width // 2
        self.y = screen_height // 2
        self.vx = random.choice(_SPEEDS)
        self.vy = random.choice(_SPEEDS)
        self._idle_counter = 0
        self._idle_threshold = random.randint(100, 300)
        self._idle_duration = 0
        self._idle_max = 60
        self.anim_frame = 0
        self._anim_tick = 0
        # Roaming/idle ticks since the user last interacted; 0 or None disables sleep.
        self.sleep_after_ticks = sleep_after_ticks
        self._inactive_ticks = 0

    @property
    def state(self) -> State:
        return self._state

    @property
    def inactive_ticks(self) -> int:
        """Roaming/idle ticks counted towards falling asleep."""
        return self._inactive_ticks

    def set_state(self, new_state: State):
        if new_state != self._state:
            self._state = new_state
            if new_state == State.ROAMING:
                self._idle_counter = 0
                self._idle_threshold = random.randint(100, 300)
            elif new_state == State.IDLE:
                self._idle_duration = 0
                self._idle_max = random.randint(40, 80)
            elif new_state == State.SLEEPING:
                # However Rocky leaves sleep (wake, drag, hide/show), he gets a
                # full timeout before dozing off again.
                self._inactive_ticks = 0
            self.state_changed.emit(new_state)

    def tick(self):
        self._anim_tick += 1
        if self._anim_tick % 8 == 0:
            self.anim_frame += 1

        if self._state in _UNATTENDED_STATES and self.sleep_after_ticks:
            self._inactive_ticks += 1
            if self._inactive_ticks >= self.sleep_after_ticks:
                self.set_state(State.SLEEPING)
                return

        if self._state == State.ROAMING:
            self._move()
            self._idle_counter += 1
            if self._idle_counter >= self._idle_threshold:
                self.set_state(State.IDLE)
        elif self._state == State.IDLE:
            self._idle_duration += 1
            if self._idle_duration >= self._idle_max:
                self.set_state(State.ROAMING)

    # -- activity and sleep ----------------------------------------------

    def reset_activity(self):
        """The user just interacted: restart the countdown to sleep."""
        self._inactive_ticks = 0

    def wake(self, next_state: State = State.ROAMING) -> bool:
        """Reset activity and, if Rocky is asleep, switch him to ``next_state``.

        Returns True when Rocky was asleep.
        """
        self.reset_activity()
        if self._state != State.SLEEPING:
            return False
        self.set_state(next_state)
        return True

    # -- drag and carry --------------------------------------------------

    def start_drag(self):
        """The user picked Rocky up (from any state, including sleep)."""
        self.reset_activity()
        self.set_state(State.DRAGGED)

    def drag_to(self, x: int, y: int):
        """Put Rocky's centre at ``(x, y)``, kept ``MARGIN`` inside the screen."""
        self.x = _clamp(int(x), MARGIN, self.screen_width - MARGIN)
        self.y = _clamp(int(y), MARGIN, self.screen_height - MARGIN)
        self.position_changed.emit(self.x, self.y)

    def end_drag(self) -> bool:
        """The user let go: resume roaming.  Ignored (False) unless DRAGGED."""
        if self._state != State.DRAGGED:
            return False
        self.reset_activity()
        if self.vx == 0 or self.vy == 0:
            self.vx = random.choice(_SPEEDS)
            self.vy = random.choice(_SPEEDS)
        self.set_state(State.ROAMING)
        return True

    # -- roaming ---------------------------------------------------------

    def _move(self):
        self.x += self.vx
        self.y += self.vy
        bounced = False

        if self.x <= MARGIN:
            self.x = MARGIN
            self.vx = abs(self.vx)
            bounced = True
        elif self.x >= self.screen_width - MARGIN:
            self.x = self.screen_width - MARGIN
            self.vx = -abs(self.vx)
            bounced = True

        if self.y <= MARGIN:
            self.y = MARGIN
            self.vy = abs(self.vy)
            bounced = True
        elif self.y >= self.screen_height - MARGIN:
            self.y = self.screen_height - MARGIN
            self.vy = -abs(self.vy)
            bounced = True

        # Occasionally wander off in a new direction, but never on a bounce
        # tick: that could point Rocky straight back into the wall.
        if not bounced and random.random() < 0.01:
            self.vx = random.choice(_SPEEDS)
            self.vy = random.choice(_SPEEDS)

        self.position_changed.emit(self.x, self.y)


def _clamp(value: int, low: int, high: int) -> int:
    if high < low:  # screen narrower than two margins: centre it
        return (low + high) // 2
    return max(low, min(high, value))
