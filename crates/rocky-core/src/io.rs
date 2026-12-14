//! The only protocol between the Win32 shell (W4) and the core (`Pet`, W2).
//!
//! FROZEN in Phase 0.
//!
//! # Loop
//! 1. The shell loads `settings.json` / `state.json` with [`Settings::from_json_lossy`] and
//!    [`PersistedState::from_json_lossy`] (defaults when missing or corrupt) and creates
//!    `Pet::new(settings, state, seed)`.
//! 2. It sends [`Input::MonitorsChanged`] with every monitor, then an [`Input::Tick`] at the
//!    rate of the last [`Output::SetTimerHz`] (30 Hz until told otherwise), plus one input per
//!    user or OS event as it happens.
//! 3. After each input it applies the produced [`Output`]s **in order**.
//!
//! # Rules
//! * Coordinates are virtual-desktop physical pixels (see [`crate::geom`]).
//! * The core never reads a clock or a global RNG: time arrives in `Tick`, randomness comes
//!   from the seed.
//! * `Pet` answers every `Tick` with exactly one [`Output::MoveAndRender`].
//! * On its first `Tick`, `Pet` emits the startup state: `SetMasterVolume`, `ApplyHotkey`,
//!   `ApplyAutostart`, `UpdateTray` and `SetTimerHz`. Later ones are sent only on change.
//! * The core never touches the disk: it asks for writes with `SaveSettings` / `SaveState`.
//!   The shell writes them atomically under `%APPDATA%\RockyPet\` and may debounce them.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::anim::{AnimKey, Sound};
use crate::geom::{IVec2, Monitor, Vec2};
use crate::settings::Settings;

/// Everything the shell tells the core.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    /// Advance time.
    ///
    /// * `dt_ms`: monotonic ms since the previous `Tick` (from `Instant`), clamped by the shell
    ///   to at most 250 ms so a suspended PC does not teleport Rocky. Drive all physics and
    ///   timers from this.
    /// * `now_ms`: wall-clock Unix time in ms (`SystemTime`). Use it only for calendar logic
    ///   such as `PersistedState::last_seen_epoch_s` ("welcome back"), never for timers.
    Tick { dt_ms: u32, now_ms: u64 },
    /// The full monitor list, sent at start and on `WM_DISPLAYCHANGE`,
    /// `WM_SETTINGCHANGE(SPI_SETWORKAREA)` and `WM_DPICHANGED`.
    MonitorsChanged(Vec<Monitor>),
    /// A fullscreen app (game, video, presentation) took over or went away.
    FullscreenChanged(bool),
    /// Left click on Rocky that stayed under the drag threshold (`SM_CXDRAG`).
    RockyClick,
    /// The left button moved past the drag threshold while pressed on Rocky.
    RockyDragStart { cursor: Vec2 },
    /// The cursor moved during a drag.
    RockyDragMove { cursor: Vec2 },
    /// The button was released; the core may throw Rocky with the recent cursor velocity.
    RockyDragEnd { cursor: Vec2 },
    /// The cursor is over panel chip `Some(i)` or over no chip.
    PanelHover(Option<usize>),
    /// Chip `i` of the open panel was clicked.
    PanelPick(usize),
    /// Chip `i` was dragged out of the panel and dropped on Rocky.
    PanelDropOnRocky(usize),
    /// The panel was closed without a choice (Esc, click elsewhere, close button).
    PanelDismiss,
    /// The user clicked the speech bubble (or it was otherwise dismissed early).
    BubbleDismiss,
    /// A tray or right-click menu item.
    MenuAction(MenuCmd),
    /// The global show/hide hotkey fired.
    HotkeyPressed,
    /// The settings window's OK/Apply produced these settings.
    SettingsApplied(Settings),
    /// A second instance was launched, or the tray icon was clicked: bring Rocky back.
    ShowRequested,
    /// Windows is shutting down or the shell wants to exit; the core answers with its final
    /// `SaveState`/`SaveSettings` and `Exit`.
    QuitRequested,
}

/// Menu items shared by the tray menu and Rocky's right-click menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum MenuCmd {
    Pet,
    AskQuestion,
    GiveGift,
    JazzHands,
    BuildStunt,
    TakeNap,
    /// Start or stop a Pomodoro focus session.
    ToggleFocus,
    /// Floor walker <-> free roam.
    ToggleRoamMode,
    TogglePause,
    ToggleMute,
    OpenSettings,
    ToggleHide,
    Quit,
}

impl MenuCmd {
    pub const ALL: [MenuCmd; 13] = [
        Self::Pet,
        Self::AskQuestion,
        Self::GiveGift,
        Self::JazzHands,
        Self::BuildStunt,
        Self::TakeNap,
        Self::ToggleFocus,
        Self::ToggleRoamMode,
        Self::TogglePause,
        Self::ToggleMute,
        Self::OpenSettings,
        Self::ToggleHide,
        Self::Quit,
    ];

    /// A stable, non-zero Win32 menu item id (`1 + position in ALL`).
    pub const fn id(self) -> u16 {
        self as u16 + 1
    }

    /// Inverse of [`MenuCmd::id`].
    pub fn from_id(id: u16) -> Option<Self> {
        Self::ALL.get(usize::from(id).checked_sub(1)?).copied()
    }
}

/// Everything the core asks the shell to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    /// Put Rocky's window where his foot anchor is `pos` (see `anim::sprite_rect`; the scale
    /// is `geom::sprite_scale` of the monitor under `pos` and `Settings::scale_override`) and
    /// draw `anim` (frame chosen by the shell's `anim::AnimClock`). `visible = false` hides
    /// the window (Rocky is hidden, asleep off-screen, or a fullscreen app is running).
    MoveAndRender {
        pos: IVec2,
        anim: AnimKey,
        visible: bool,
    },
    /// Show (or replace) the speech bubble; its tail tip points at `anchor`. It stays until
    /// `HideBubble`; the core owns the timeout.
    ShowBubble {
        text: String,
        anchor: IVec2,
    },
    HideBubble,
    /// Show (or replace) the question / gift panel.
    ShowPanel(PanelModel),
    HidePanel,
    /// Show the Xenonite prop, or update it (it is re-sent whenever `progress` changes).
    ShowProp(Prop),
    HideProp,
    /// Play a clip at `gain` (0.0..=1.0, before master volume). Clips overlap.
    PlaySound {
        sound: Sound,
        gain: f32,
    },
    /// Master volume 0.0..=1.0 (0.0 when muted), applied as software gain in the mixer.
    SetMasterVolume(f32),
    /// Refresh the tray tooltip and menu state.
    UpdateTray {
        visible: bool,
        muted: bool,
        paused: bool,
        /// e.g. "Start focus (25 min)" / "Stop focus (12:34 left)".
        focus_label: String,
        /// e.g. "Best Friends (Lv 4)".
        bond_title: String,
        /// The canonical hotkey, e.g. "Ctrl+Shift+R", for menu hints.
        hotkey: String,
    },
    /// A tray balloon / toast (`NIF_INFO`), e.g. a Pomodoro or hydration reminder.
    Notify {
        title: String,
        body: String,
    },
    /// (Re-)register the global hotkey (canonical spelling); the shell reports failure by
    /// showing a notification itself.
    ApplyHotkey(String),
    /// Add or remove the `HKCU\...\Run` entry.
    ApplyAutostart(bool),
    /// Persist `settings.json`.
    SaveSettings(Settings),
    /// Persist `state.json`.
    SaveState(PersistedState),
    /// Open (or focus) the native settings window, pre-filled from the last `SaveSettings`
    /// or the startup settings.
    OpenSettingsDialog,
    /// Change the `Tick` rate: 30 while awake, about 1 while paused, hidden or fullscreen.
    SetTimerHz(u32),
    /// Destroy every window and leave the message loop.
    Exit,
}

/// The question / gift panel (rendered by `gfx::PanelView`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PanelModel {
    /// e.g. the question text, or "Give Rocky a gift!".
    pub title: String,
    /// A small line under the title, e.g. "Click an answer" / "Drag a gift onto Rocky".
    pub hint: String,
    pub chips: Vec<ChipItem>,
    /// The screen point the panel is placed against (above Rocky's head); the shell keeps
    /// the panel inside the work area.
    pub anchor: IVec2,
}

/// One clickable / draggable choice in the panel.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChipItem {
    pub label: String,
    /// Hover text; empty for none.
    pub tooltip: String,
}

impl ChipItem {
    pub fn new(label: impl Into<String>, tooltip: impl Into<String>) -> Self {
        Self {
            label: label.into(),
            tooltip: tooltip.into(),
        }
    }
}

/// A Xenonite construction Rocky builds and uses, in screen coordinates.
/// `progress` is the built fraction, 0.0 (nothing) ..= 1.0 (complete).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Prop {
    /// A vertical ladder at column `x` from the floor `bottom_y` up to `top_y` (`top_y < bottom_y`).
    Ladder {
        x: i32,
        bottom_y: i32,
        top_y: i32,
        progress: f32,
    },
    /// A cable from `from` to `to`, sagging `sag` px below the straight line at mid-span.
    Zipline {
        from: IVec2,
        to: IVec2,
        sag: f32,
        progress: f32,
    },
}

impl Prop {
    pub fn progress(&self) -> f32 {
        match *self {
            Prop::Ladder { progress, .. } | Prop::Zipline { progress, .. } => progress,
        }
    }
}

/// Everything the core remembers between runs (`state.json`).
/// Missing or invalid fields fall back to their defaults.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PersistedState {
    /// True until the intro ("Jazz hands! Hello! I am Rocky!") has played once.
    pub first_run: bool,
    pub bond: BondData,
    /// Indices into `content.json` questions, most recent last (no-repeat window).
    pub recent_questions: Vec<usize>,
    /// Indices into `content.json` quotes, most recent last.
    pub recent_quotes: Vec<usize>,
    /// Unix seconds of the last tick before the previous exit (0 = never).
    pub last_seen_epoch_s: u64,
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            first_run: true,
            bond: BondData::default(),
            recent_questions: Vec::new(),
            recent_quotes: Vec::new(),
            last_seen_epoch_s: 0,
        }
    }
}

impl PersistedState {
    /// Parse `state.json`, keeping every valid field and defaulting the rest.
    /// Never fails: garbage gives `PersistedState::default()`.
    pub fn from_json_lossy(json: &str) -> Self {
        from_json_lossy(json)
    }

    pub fn to_json_pretty(&self) -> String {
        to_json_pretty(self)
    }
}

/// The friendship bond's counters (logic lives in `mind::bond`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BondData {
    pub points: u32,
    pub gifts_given: u32,
    /// `id`s of gifts from content.json whose favourite reaction was already unlocked.
    pub favorite_gifts_found: Vec<String>,
    pub trivia_correct: u32,
    pub trivia_streak: u32,
    pub best_streak: u32,
    pub pets_count: u32,
    pub focus_sessions: u32,
}

/// Pretty JSON (2-space indent, trailing newline) for `settings.json` / `state.json`.
pub fn to_json_pretty<T: Serialize>(value: &T) -> String {
    let mut s = serde_json::to_string_pretty(value).expect("plain data always serializes");
    s.push('\n');
    s
}

/// Parse `json` into `T` field by field: every field (recursively, inside nested objects)
/// that is present and valid is kept, everything else keeps `T::default()`'s value, and
/// unknown fields are ignored. Garbage or non-object JSON gives `T::default()`.
pub fn from_json_lossy<T: Serialize + DeserializeOwned + Default>(json: &str) -> T {
    let Ok(Value::Object(input)) = serde_json::from_str::<Value>(json) else {
        return T::default();
    };
    let Ok(mut merged) = serde_json::to_value(T::default()) else {
        return T::default();
    };
    let accepts = |v: &Value| serde_json::from_value::<T>(v.clone()).is_ok();
    merge_fields(&mut merged, &mut String::new(), &input, &accepts);
    serde_json::from_value(merged).unwrap_or_default()
}

/// Overlay `input` onto the object at JSON pointer `path` inside `root`, one field at a
/// time, keeping a field only if the whole document still deserializes.
fn merge_fields(
    root: &mut Value,
    path: &mut String,
    input: &serde_json::Map<String, Value>,
    accepts: &dyn Fn(&Value) -> bool,
) {
    for (key, new) in input {
        let len = path.len();
        path.push('/');
        path.push_str(&key.replace('~', "~0").replace('/', "~1"));
        let nested = match root.pointer(path) {
            None => None, // unknown field
            Some(Value::Object(_)) => new.as_object(),
            Some(_) => {
                let old = root
                    .pointer_mut(path)
                    .map(|slot| std::mem::replace(slot, new.clone()));
                if !accepts(root)
                    && let (Some(slot), Some(old)) = (root.pointer_mut(path), old)
                {
                    *slot = old;
                }
                None
            }
        };
        if let Some(obj) = nested {
            merge_fields(root, path, obj, accepts);
        }
        path.truncate(len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anim::{AnimState, Direction};

    #[test]
    fn menu_ids_round_trip() {
        for (i, cmd) in MenuCmd::ALL.into_iter().enumerate() {
            assert_eq!(cmd.id() as usize, i + 1);
            assert_eq!(MenuCmd::from_id(cmd.id()), Some(cmd));
        }
        assert_eq!(MenuCmd::from_id(0), None);
        assert_eq!(MenuCmd::from_id(MenuCmd::ALL.len() as u16 + 1), None);
    }

    #[test]
    fn persisted_state_defaults_to_first_run() {
        let s = PersistedState::default();
        assert!(s.first_run);
        assert_eq!(s.bond, BondData::default());
        assert_eq!(PersistedState::from_json_lossy(""), s);
        assert_eq!(PersistedState::from_json_lossy("not json"), s);
        assert_eq!(PersistedState::from_json_lossy("[1, 2]"), s);
        assert_eq!(PersistedState::from_json_lossy("{}"), s);
    }

    #[test]
    fn persisted_state_round_trips() {
        let mut s = PersistedState {
            first_run: false,
            last_seen_epoch_s: 1_765_000_000,
            ..Default::default()
        };
        s.bond.points = 42;
        s.bond.favorite_gifts_found = vec!["astrophage".into()];
        s.recent_questions = vec![3, 1, 4];
        let json = s.to_json_pretty();
        assert!(json.ends_with("}\n"));
        assert_eq!(PersistedState::from_json_lossy(&json), s);
    }

    #[test]
    fn lossy_keeps_valid_fields_including_nested_ones() {
        let json = r#"{
            "first_run": "yes please",
            "recent_quotes": [2, 7],
            "recent_questions": [1, -5],
            "bond": {"points": 12, "pets_count": "lots", "trivia_streak": 3, "extra": 1},
            "some_future_field": {"x": 1}
        }"#;
        let s = PersistedState::from_json_lossy(json);
        assert!(s.first_run, "invalid bool falls back to the default");
        assert_eq!(s.recent_quotes, vec![2, 7]);
        assert!(
            s.recent_questions.is_empty(),
            "a negative index rejects the whole array"
        );
        assert_eq!(s.bond.points, 12);
        assert_eq!(s.bond.pets_count, 0);
        assert_eq!(s.bond.trivia_streak, 3);
    }

    #[test]
    fn lossy_handles_a_non_object_where_an_object_belongs() {
        let s = PersistedState::from_json_lossy(r#"{"bond": 5, "last_seen_epoch_s": 9}"#);
        assert_eq!(s.bond, BondData::default());
        assert_eq!(s.last_seen_epoch_s, 9);
    }

    #[test]
    fn lossy_escapes_odd_keys() {
        // Keys with JSON-pointer metacharacters are just unknown fields, not a panic.
        let s = PersistedState::from_json_lossy(r#"{"a/b": 1, "~0": 2, "first_run": false}"#);
        assert!(!s.first_run);
    }

    #[test]
    fn prop_progress() {
        let ladder = Prop::Ladder {
            x: 10,
            bottom_y: 1000,
            top_y: 400,
            progress: 0.5,
        };
        let zip = Prop::Zipline {
            from: IVec2::new(0, 0),
            to: IVec2::new(9, 9),
            sag: 12.0,
            progress: 1.0,
        };
        assert_eq!(ladder.progress(), 0.5);
        assert_eq!(zip.progress(), 1.0);
    }

    #[test]
    fn outputs_compare_for_tests() {
        let a = Output::MoveAndRender {
            pos: IVec2::new(1, 2),
            anim: AnimKey::looping(AnimState::Run, Direction::NE),
            visible: true,
        };
        assert_eq!(a.clone(), a);
        assert_ne!(a, Output::Exit);
        let p = PanelModel {
            title: "Q?".into(),
            chips: vec![ChipItem::new("A", "")],
            ..Default::default()
        };
        assert_eq!(p.chips[0].label, "A");
    }
}
