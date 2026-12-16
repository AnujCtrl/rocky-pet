from unittest.mock import MagicMock
from rocky_pet.engine import PetEngine, State


def test_initial_state_is_roaming():
    engine = PetEngine(screen_width=1920, screen_height=1080)
    assert engine.state == State.ROAMING


def test_set_state_emits_signal(qapp):
    engine = PetEngine(screen_width=1920, screen_height=1080)
    callback = MagicMock()
    engine.state_changed.connect(callback)
    engine.set_state(State.IDLE)
    assert engine.state == State.IDLE
    callback.assert_called_once_with(State.IDLE)


def test_movement_updates_position():
    engine = PetEngine(screen_width=1920, screen_height=1080)
    old_x, old_y = engine.x, engine.y
    engine.tick()
    assert (engine.x, engine.y) != (old_x, old_y)


def test_bounce_off_right_edge():
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.x = 1919
    engine.vx = 5
    engine.tick()
    assert engine.vx < 0


def test_bounce_off_left_edge():
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.x = 1
    engine.vx = -5
    engine.tick()
    assert engine.vx > 0


def test_bounce_off_bottom_edge():
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.y = 1079
    engine.vy = 5
    engine.tick()
    assert engine.vy < 0


def test_bounce_off_top_edge():
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.y = 1
    engine.vy = -5
    engine.tick()
    assert engine.vy > 0


def test_no_movement_when_asking():
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.set_state(State.ASKING)
    old_x, old_y = engine.x, engine.y
    engine.tick()
    assert engine.x == old_x and engine.y == old_y


def test_hidden_state():
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.set_state(State.HIDDEN)
    assert engine.state == State.HIDDEN


def test_idle_transition():
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.set_state(State.ROAMING)
    engine._idle_counter = engine._idle_threshold
    engine.tick()
    assert engine.state == State.IDLE


# -- expanded states ---------------------------------------------------------

import pytest

from rocky_pet.engine import MARGIN


def test_expanded_states_exist():
    names = {s.name for s in State}
    assert {"ROAMING", "IDLE", "ASKING", "REACTING", "QUOTING", "INTRO", "HIDDEN"} <= names
    assert {"SLEEPING", "DRAGGED", "GREETING", "THINKING"} <= names


@pytest.mark.parametrize("state", [
    State.SLEEPING, State.DRAGGED, State.GREETING, State.THINKING,
    State.ASKING, State.REACTING, State.QUOTING, State.INTRO, State.HIDDEN,
])
def test_no_movement_in_non_roaming_states(state):
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.set_state(state)
    old = (engine.x, engine.y)
    for _ in range(50):
        engine.tick()
    assert (engine.x, engine.y) == old
    assert engine.state == state


def test_bounce_is_never_undone_by_random_turn(monkeypatch):
    monkeypatch.setattr("rocky_pet.engine.random.random", lambda: 0.0)  # always "turn"
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.x, engine.vx = 1919, 5
    engine.tick()
    assert engine.vx < 0


# -- sleep timeout -----------------------------------------------------------

def test_default_sleep_timeout_is_about_two_minutes():
    engine = PetEngine(screen_width=1920, screen_height=1080)
    assert engine.sleep_after_ticks == 3600


def test_falls_asleep_after_inactivity_while_roaming(qapp):
    engine = PetEngine(screen_width=1920, screen_height=1080, sleep_after_ticks=10)
    states = []
    engine.state_changed.connect(states.append)
    for _ in range(9):
        engine.tick()
    assert engine.state in (State.ROAMING, State.IDLE)
    engine.tick()
    assert engine.state == State.SLEEPING
    assert states[-1] == State.SLEEPING


def test_falls_asleep_while_idle():
    engine = PetEngine(screen_width=1920, screen_height=1080, sleep_after_ticks=5)
    engine.set_state(State.IDLE)
    engine._idle_max = 1000  # stay idle
    for _ in range(5):
        engine.tick()
    assert engine.state == State.SLEEPING


def test_sleeping_rocky_stops_moving():
    engine = PetEngine(screen_width=1920, screen_height=1080, sleep_after_ticks=3)
    for _ in range(3):
        engine.tick()
    assert engine.state == State.SLEEPING
    pos = (engine.x, engine.y)
    for _ in range(100):
        engine.tick()
    assert (engine.x, engine.y) == pos
    assert engine.state == State.SLEEPING  # no automatic wake-up


def test_non_roaming_states_do_not_count_towards_sleep():
    engine = PetEngine(screen_width=1920, screen_height=1080, sleep_after_ticks=5)
    engine.set_state(State.ASKING)
    for _ in range(50):
        engine.tick()
    assert engine.state == State.ASKING
    assert engine.inactive_ticks == 0


def test_reset_activity_postpones_sleep():
    engine = PetEngine(screen_width=1920, screen_height=1080, sleep_after_ticks=10)
    for _ in range(8):
        engine.tick()
    engine.reset_activity()
    assert engine.inactive_ticks == 0
    for _ in range(9):
        engine.tick()
    assert engine.state != State.SLEEPING
    engine.tick()
    assert engine.state == State.SLEEPING


def test_sleep_can_be_disabled():
    engine = PetEngine(screen_width=1920, screen_height=1080, sleep_after_ticks=0)
    for _ in range(500):
        engine.tick()
    assert engine.state != State.SLEEPING


def test_wake_returns_to_roaming_and_resets_timer():
    engine = PetEngine(screen_width=1920, screen_height=1080, sleep_after_ticks=4)
    for _ in range(4):
        engine.tick()
    assert engine.state == State.SLEEPING
    assert engine.wake() is True
    assert engine.state == State.ROAMING
    assert engine.inactive_ticks == 0
    engine.tick()
    assert engine.state == State.ROAMING  # not straight back to sleep


def test_wake_into_custom_state():
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.set_state(State.SLEEPING)
    assert engine.wake(State.GREETING) is True
    assert engine.state == State.GREETING


def test_wake_when_awake_only_resets_activity():
    engine = PetEngine(screen_width=1920, screen_height=1080, sleep_after_ticks=100)
    engine.set_state(State.ASKING)
    engine._inactive_ticks = 42
    assert engine.wake() is False
    assert engine.state == State.ASKING
    assert engine.inactive_ticks == 0


def test_sleep_timer_restarts_after_any_exit_from_sleep():
    engine = PetEngine(screen_width=1920, screen_height=1080, sleep_after_ticks=3)
    for _ in range(3):
        engine.tick()
    assert engine.state == State.SLEEPING
    engine.set_state(State.HIDDEN)   # e.g. hotkey hide while asleep
    engine.set_state(State.ROAMING)  # ...and show again
    engine.tick()
    assert engine.state == State.ROAMING


# -- drag and carry ----------------------------------------------------------

def test_start_drag_enters_dragged_and_resets_activity(qapp):
    engine = PetEngine(screen_width=1920, screen_height=1080, sleep_after_ticks=100)
    engine._inactive_ticks = 50
    states = []
    engine.state_changed.connect(states.append)
    engine.start_drag()
    assert engine.state == State.DRAGGED
    assert states == [State.DRAGGED]
    assert engine.inactive_ticks == 0


def test_start_drag_wakes_sleeping_rocky():
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.set_state(State.SLEEPING)
    engine.start_drag()
    assert engine.state == State.DRAGGED


def test_drag_to_moves_and_emits(qapp):
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.start_drag()
    moves = []
    engine.position_changed.connect(lambda x, y: moves.append((x, y)))
    engine.drag_to(500, 300)
    assert (engine.x, engine.y) == (500, 300)
    assert moves == [(500, 300)]


@pytest.mark.parametrize("target,expected", [
    ((-500, -500), (MARGIN, MARGIN)),
    ((99999, 99999), (1920 - MARGIN, 1080 - MARGIN)),
    ((0, 600), (MARGIN, 600)),
    ((1000, 1080), (1000, 1080 - MARGIN)),
])
def test_drag_to_clamps_inside_screen(target, expected):
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.start_drag()
    engine.drag_to(*target)
    assert (engine.x, engine.y) == expected


def test_no_tick_movement_while_dragged():
    engine = PetEngine(screen_width=1920, screen_height=1080, sleep_after_ticks=5)
    engine.start_drag()
    engine.drag_to(400, 400)
    for _ in range(50):
        engine.tick()
    assert (engine.x, engine.y) == (400, 400)
    assert engine.state == State.DRAGGED  # never falls asleep in your hand


def test_end_drag_resumes_roaming_with_diagonal_velocity():
    engine = PetEngine(screen_width=1920, screen_height=1080, sleep_after_ticks=100)
    engine.start_drag()
    engine.vx, engine.vy = 0, 0
    engine._inactive_ticks = 99
    assert engine.end_drag() is True
    assert engine.state == State.ROAMING
    assert engine.vx in (-2, -1, 1, 2) and engine.vy in (-2, -1, 1, 2)
    assert engine.inactive_ticks == 0
    old = (engine.x, engine.y)
    engine.tick()
    assert (engine.x, engine.y) != old


def test_end_drag_keeps_valid_velocity():
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.start_drag()
    engine.vx, engine.vy = -1, 2
    engine.end_drag()
    assert (engine.vx, engine.vy) == (-1, 2)


def test_end_drag_without_drag_is_ignored():
    engine = PetEngine(screen_width=1920, screen_height=1080)
    engine.set_state(State.HIDDEN)
    assert engine.end_drag() is False
    assert engine.state == State.HIDDEN
