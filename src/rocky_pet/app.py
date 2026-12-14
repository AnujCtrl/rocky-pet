import random

from PyQt6.QtCore import QTimer, QUrl
from PyQt6.QtGui import QGuiApplication
from PyQt6.QtWidgets import QApplication

from rocky_pet.audio import AudioEngine
from rocky_pet.bubble_widget import BubbleWidget
from rocky_pet.content import ContentManager, Question
from rocky_pet.engine import PetEngine, State
from rocky_pet.hotkey import GlobalHotkeyManager
from rocky_pet.panel_widget import PanelWidget
from rocky_pet.rocky_widget import RockyWidget
from rocky_pet.settings import SettingsManager
from rocky_pet.sprites import AnimState, Direction
from rocky_pet.tray import SettingsDialog, TrayManager


RUN_FPS = 12
IDLE_FPS = 7

# Natural speeds for the 8-12 frame front-facing animations.
EMOTION_FPS = {
    "happy": 10,
    "excited": 12,
    "curious": 8,
    "sad": 6,
    "greeting": 10,
    "thinking": 8,
    "sleep": 4,
    "dragged": 12,
}

EMOTION_ANIM = {
    "happy": AnimState.HAPPY,
    "excited": AnimState.EXCITED,
    "curious": AnimState.CURIOUS,
    "sad": AnimState.SAD,
    "greeting": AnimState.GREETING,
    "thinking": AnimState.THINKING,
    "sleep": AnimState.SLEEP,
    "dragged": AnimState.DRAGGED,
}

# Engine states that own a front-facing animation for as long as they last.
_STATE_ANIM = {
    State.INTRO: "greeting",
    State.GREETING: "greeting",
    State.ASKING: "thinking",   # pondering while the user picks an answer or gift
    State.THINKING: "thinking",
    State.SLEEPING: "sleep",
    State.DRAGGED: "dragged",
}

# Short episodes that end by themselves, back to roaming.
_TIMED_STATES = (State.REACTING, State.QUOTING, State.GREETING, State.THINKING)

INTRO_TEXT = (
    "Jazz hands! Hello! I am Rocky!\n"
    "I am friend! You help me, I help you!\n"
    "Good good good!"
)
SLEEP_TEXT = "Zzz... Watch me sleep! Amaze!"
WAKE_TEXT = "I am awake! Good good good!"
DROP_TEXTS = ("Whoa! Zero-G! Amaze!", "Good placement, human!", "I am dizzy! Good good good!")
TINKER_TEXTS = (
    "Hmm... Rocky fix thing. Tinker tinker!",
    "I am engineer. I make better!",
    "Thinking... thinking... Ah! Good idea!",
)

INTRO_MS = 5500
QUESTION_TIMEOUT_MS = 30000
SLEEP_BUBBLE_MS = 4000
SLEEP_VOLUME = 0.5          # snoring is quieter than talking
GREETING_MS = 3000
TINKER_MS = 4500
DROP_REACT_MS = 2500


class RockyApp:
    def __init__(self):
        self.settings = SettingsManager()
        self.content = ContentManager()
        self.audio = AudioEngine()

        screen = QGuiApplication.primaryScreen()
        geom = screen.availableGeometry()
        self.engine = PetEngine(screen_width=geom.width(), screen_height=geom.height())

        self.rocky = RockyWidget()
        self.bubble = BubbleWidget()
        self.panel = PanelWidget()
        self.tray = TrayManager()
        self.hotkey = GlobalHotkeyManager()

        self._current_direction = Direction.SE
        self._current_question: Question | None = None
        self._sound_effect = None
        self._setup_timers()
        self._connect_signals()

    def _setup_timers(self):
        self._tick_timer = QTimer()
        self._tick_timer.setInterval(33)  # ~30fps
        self._tick_timer.timeout.connect(self._on_tick)

        self._interaction_timer = QTimer()
        self._interaction_timer.setInterval(self.settings.interaction_interval * 1000)
        self._interaction_timer.timeout.connect(self._on_interaction_timer)

        # One timer per pending transition, so starting a new episode (or
        # picking Rocky up) replaces a stale one instead of racing it.
        self._resume_timer = self._single_shot(self._resume_roaming)
        self._ask_timeout_timer = self._single_shot(self._dismiss_if_asking)
        self._intro_timer = self._single_shot(self._end_intro)

    @staticmethod
    def _single_shot(slot) -> QTimer:
        timer = QTimer()
        timer.setSingleShot(True)
        timer.timeout.connect(slot)
        return timer

    def _connect_signals(self):
        self.engine.state_changed.connect(self._on_state_changed)
        self.engine.position_changed.connect(self._on_position_changed)
        self.rocky.clicked.connect(self._on_rocky_clicked)
        self.rocky.item_dropped.connect(self._on_item_dropped)
        self.rocky.drag_started.connect(self._on_drag_started)
        self.rocky.drag_moved.connect(self._on_drag_moved)
        self.rocky.drag_ended.connect(self._on_drag_ended)
        self.tray.toggle_requested.connect(self._toggle_visibility)
        self.tray.quit_requested.connect(self._quit)
        self.tray.settings_requested.connect(self._show_settings)
        self.hotkey.triggered.connect(self._toggle_visibility)

    def start(self):
        self.tray.show()
        self._apply_hotkey(self.settings.hotkey, notify=self.hotkey.backend_name is not None)
        self.rocky.show()
        if self.settings.first_run:
            self._start_intro()
        else:
            self._current_direction = self._direction_from_velocity(
                self.engine.vx, self.engine.vy
            )
            self.rocky.set_anim(AnimState.RUNNING, self._current_direction, RUN_FPS)
            self.engine.set_state(State.ROAMING)
            self._tick_timer.start()
            self._interaction_timer.start()

    # -- intro -------------------------------------------------------------

    def _start_intro(self):
        self.engine.set_state(State.INTRO)  # waves: greeting animation
        self.rocky.move_to(self.engine.x, self.engine.y)
        # The engine stands still during INTRO; ticking just animates Rocky.
        self._tick_timer.start()
        self.bubble.show_near(
            self.engine.x, self.engine.y - 40, INTRO_TEXT, duration_ms=5000,
        )
        self._play_emotion_sound("greeting")
        self._intro_timer.start(INTRO_MS)

    def _end_intro(self):
        self.settings.mark_first_run_complete()
        if self.engine.state == State.INTRO:  # not if the user picked Rocky up meanwhile
            self.engine.set_state(State.ROAMING)
        self._tick_timer.start()
        self._interaction_timer.start()

    # -- ticking and state -------------------------------------------------

    def _on_tick(self):
        self.engine.tick()
        if self.engine.state == State.ROAMING:
            new_dir = self._direction_from_velocity(self.engine.vx, self.engine.vy)
            if new_dir != self._current_direction:
                self._current_direction = new_dir
                self.rocky.set_anim(AnimState.RUNNING, new_dir, RUN_FPS)
        self.rocky.advance_frame()
        self.rocky.move_to(self.engine.x, self.engine.y)

    def _direction_from_velocity(self, vx: int, vy: int) -> Direction:
        if vx >= 0 and vy < 0:
            return Direction.NE
        if vx >= 0 and vy > 0:
            return Direction.SE
        if vx < 0 and vy > 0:
            return Direction.SW
        return Direction.NW

    def _on_state_changed(self, state: State):
        if state == State.ROAMING:
            self._current_direction = self._direction_from_velocity(
                self.engine.vx, self.engine.vy
            )
            self.rocky.set_anim(AnimState.RUNNING, self._current_direction, RUN_FPS)
        elif state == State.IDLE:
            self.rocky.set_anim(AnimState.IDLE, self._current_direction, IDLE_FPS)
        elif state in _STATE_ANIM:
            self._play_emotion_anim(_STATE_ANIM[state])
        if state == State.SLEEPING:
            self._play_emotion_sound("sleep", volume_scale=SLEEP_VOLUME)
            self.bubble.show_near(
                self.engine.x, self.engine.y - 40, SLEEP_TEXT, duration_ms=SLEEP_BUBBLE_MS,
            )
        if state not in (State.ASKING, State.REACTING):
            self.panel.hide()

    def _resume_roaming(self):
        """End a timed episode (reaction, quote, greeting, tinkering)."""
        if self.engine.state in _TIMED_STATES:
            self.engine.set_state(State.ROAMING)

    def _on_position_changed(self, x: int, y: int):
        self.rocky.move_to(x, y)
        if self.panel.isVisible():
            self.panel.show_near(x, y)

    # -- what Rocky does on his own ------------------------------------------

    def _on_interaction_timer(self):
        if self.engine.state not in (State.ROAMING, State.IDLE):
            return  # busy, hidden, carried, or asleep
        roll = random.random()
        if roll < 0.5:
            # Not user activity: a Rocky whose questions go unanswered still gets sleepy.
            self._ask_question(user_initiated=False)
        elif roll < 0.8:
            self._show_quote()
        else:
            self._start_tinkering()

    def _start_tinkering(self):
        self.engine.set_state(State.THINKING)
        self._play_emotion_sound("thinking")
        self.bubble.show_near(
            self.engine.x, self.engine.y - 40, random.choice(TINKER_TEXTS),
            duration_ms=TINKER_MS - 500,
        )
        self._resume_timer.start(TINKER_MS)

    # -- user interaction --------------------------------------------------

    def _on_rocky_clicked(self):
        state = self.engine.state
        self.engine.reset_activity()
        if state == State.SLEEPING:
            self._wake_up()
        elif state in (State.ROAMING, State.IDLE):
            if random.random() < 0.5:
                self._ask_question()
            else:
                self._show_gift_panel()
        elif state == State.ASKING:
            self.panel.hide()
            self.bubble.hide()
            self.engine.set_state(State.ROAMING)

    def _wake_up(self):
        self.engine.wake(State.GREETING)  # waves hello
        self._play_emotion_sound("greeting")
        self.bubble.show_near(
            self.engine.x, self.engine.y - 40, WAKE_TEXT, duration_ms=GREETING_MS,
        )
        self._resume_timer.start(GREETING_MS)

    def _ask_question(self, user_initiated: bool = True):
        if user_initiated:
            self.engine.reset_activity()
        self._current_question = self.content.get_random_question()
        self.engine.set_state(State.ASKING)  # thinking animation while waiting
        self._play_emotion_sound("curious")
        self.bubble.show_near(
            self.engine.x, self.engine.y - 40,
            self._current_question.text, duration_ms=0,
        )
        self.panel.show_question(
            "Drag your answer to Rocky!",
            self._current_question.choices,
        )
        self.panel.show_near(self.engine.x, self.engine.y)
        self._ask_timeout_timer.start(QUESTION_TIMEOUT_MS)

    def _show_gift_panel(self):
        self.engine.reset_activity()
        self.engine.set_state(State.ASKING)  # thinking animation while waiting
        gift_names = [g.name for g in self.content.gift_items]
        random.shuffle(gift_names)
        self.panel.show_gifts(gift_names[:4])
        self.panel.show_near(self.engine.x, self.engine.y)
        self.bubble.show_near(
            self.engine.x, self.engine.y - 40,
            "You have gift for Rocky?!", duration_ms=0,
        )
        self._current_question = None
        self._play_emotion_sound("curious")
        self._ask_timeout_timer.start(QUESTION_TIMEOUT_MS)

    def _show_quote(self):
        quote = self.content.get_random_quote()
        self.engine.set_state(State.QUOTING)
        self._play_emotion_anim(quote.emotion)
        self._play_emotion_sound(quote.emotion)
        self.bubble.show_near(
            self.engine.x, self.engine.y - 40, quote.text, duration_ms=5000,
        )
        self._resume_timer.start(5500)

    def _on_item_dropped(self, item_name: str):
        self.engine.reset_activity()
        self.panel.hide()
        self.bubble.hide()

        gift = next((g for g in self.content.gift_items if g.name == item_name), None)
        if gift:
            self._react(gift.reaction_emotion, gift.reaction_text)
            return

        if self._current_question:
            q = self._current_question
            self._current_question = None
            if q.correct_index == -1:
                self._react("happy", random.choice([
                    "Good good good! Rocky like that answer!",
                    "Interesting! Rocky learn new thing!",
                    "Amaze! You are so interesting!",
                ]))
            elif item_name == q.choices[q.correct_index]:
                self._react("excited", random.choice([
                    "YES! Correct! You so smart!",
                    "Good good good! You know this!",
                    "AMAZE! Perfect answer!",
                ]))
            else:
                correct = q.choices[q.correct_index]
                self._react("sad",
                    f"Hmm, not quite! Answer is {correct}. But is okay! Now you know!")

    def _react(self, emotion: str, text: str, bubble_ms: int = 4000,
               resume_ms: int = 4500, sound: bool = True):
        self.engine.set_state(State.REACTING)
        self._play_emotion_anim(emotion)
        if sound:
            self._play_emotion_sound(emotion)
        self.bubble.show_near(
            self.engine.x, self.engine.y - 40, text, duration_ms=bubble_ms,
        )
        self._resume_timer.start(resume_ms)

    def _dismiss_if_asking(self):
        if self.engine.state == State.ASKING:
            self.panel.hide()
            self.bubble.hide()
            self.engine.set_state(State.ROAMING)

    # -- drag and carry ----------------------------------------------------

    def _on_drag_started(self):
        if self.engine.state == State.HIDDEN:
            return
        # Whatever Rocky was doing is over; its pending timers must not fire mid-air.
        self._resume_timer.stop()
        self._ask_timeout_timer.stop()
        self._current_question = None
        self.bubble.hide()
        self.panel.hide()
        self.engine.start_drag()  # from any state, sleep included: dragged animation
        self._play_emotion_sound("dragged")

    def _on_drag_moved(self, x: int, y: int):
        if self.engine.state == State.DRAGGED:
            self.engine.drag_to(x, y)

    def _on_drag_ended(self):
        if not self.engine.end_drag():  # e.g. hidden by the hotkey mid-drag
            return
        self._react("happy", random.choice(DROP_TEXTS),
                    bubble_ms=DROP_REACT_MS, resume_ms=DROP_REACT_MS, sound=False)

    # -- animation and sound -----------------------------------------------

    def _play_emotion_anim(self, emotion: str):
        """Loop the emotion's own sheet if loaded, else speed up IDLE to suit it."""
        fps = EMOTION_FPS.get(emotion, IDLE_FPS)
        state = EMOTION_ANIM.get(emotion)
        if state is None or not self.rocky.has_emotion(state):
            state = AnimState.IDLE
        self.rocky.set_anim(state, self._current_direction, fps)

    def _play_emotion_sound(self, emotion: str, volume_scale: float = 1.0):
        try:
            from PyQt6.QtMultimedia import QSoundEffect
            path = self.audio.get_emotion_wav_path(emotion)
            if self._sound_effect is None:
                self._sound_effect = QSoundEffect()
            self._sound_effect.setSource(QUrl.fromLocalFile(str(path)))
            self._sound_effect.setVolume(self.settings.volume * volume_scale)
            self._sound_effect.play()
        except ImportError:
            pass

    # -- tray, hotkey, settings --------------------------------------------

    def _toggle_visibility(self):
        if self.engine.state == State.HIDDEN:
            self.engine.reset_activity()
            self.engine.set_state(State.ROAMING)
            self.rocky.show()
        else:
            self.engine.set_state(State.HIDDEN)
            self.rocky.hide()
            self.bubble.hide()
            self.panel.hide()

    def _show_settings(self):
        dialog = SettingsDialog(
            current_hotkey=self.settings.hotkey,
            current_volume=self.settings.volume,
        )
        dialog.hotkey_changed.connect(self._update_hotkey)
        dialog.volume_changed.connect(self._update_volume)
        dialog.exec()

    def _update_hotkey(self, hotkey: str):
        self.settings.hotkey = hotkey
        self.settings.save()
        self._apply_hotkey(hotkey)

    def _apply_hotkey(self, hotkey: str, notify: bool = True):
        if not self.hotkey.register(hotkey) and notify:
            self.tray.showMessage("Rocky", f"Hotkey not active: {self.hotkey.last_error}")
        self.tray.set_hotkey_hint(self.hotkey.current_hotkey)

    def _update_volume(self, volume: float):
        self.settings.volume = volume
        self.settings.save()

    def _quit(self):
        self.hotkey.unregister()
        self.audio.cleanup()
        QApplication.quit()
