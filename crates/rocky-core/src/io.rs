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
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::anim::{AnimKey, Sound};
use crate::geom::{IRect, IVec2, Monitor, Vec2};
use crate::mind::activities::ActivityScene;
use crate::settings::Settings;
use crate::update::UpdateNews;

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
    /// Rocky's ship *Blip-A* (the app window) is on screen: sent after the shell showed it
    /// for [`Output::ShowShip`], or when the user restored it from the tray. `rect` (screen
    /// px) is not the whole window but the hull under the bronze deck, the window's origin
    /// plus `gfx::ShipView::roof_rect_local`: its top edge is the deck's surface, which
    /// Rocky can stand and walk on.
    ShipOpened { rect: IRect },
    /// The ship moved or was resized (the same `rect` as in [`Input::ShipOpened`]); a Rocky
    /// perched on the hull rides along.
    ShipMoved { rect: IRect },
    /// The ship was minimized or closed to the tray (its `[–]` / `[×]` buttons): the hull
    /// roof is gone, so a perched Rocky falls back to the taskbar.
    ShipMinimized,
    /// A trophy pod of the ship was clicked (locked or not).
    ShipTrophyClicked(TrophyId),
    /// The ship's `[Call]` button: Rocky climbs a Xenonite ladder onto the hull (or
    /// waves if he is already aboard).
    ShipCallRocky,
    /// The cursor rubbed across Rocky (hover-petting) at `cursor`. Send it on every mouse
    /// move over his opaque pixels; the core throttles it.
    RockyPetStroke { cursor: Vec2 },
    /// The cursor is at `pos`, wherever it is on the desktop. Send it on change only and
    /// throttled (10 to 20 times a second is plenty); the core counts how long it rests.
    /// Rocky uses it to say hello, to notice a peek behind his lunch screen, to hook it
    /// while fishing and to end his night watch.
    CursorMoved { pos: Vec2 },
    /// A left click at `pos` on or just above the taskbar (or on something from the current
    /// [`ActivityScene`]), outside Rocky's own pixels. The activity window is click-through,
    /// so the shell only observes these clicks and never swallows them.
    TaskbarKnock { pos: Vec2 },
    /// The answer to [`Output::CheckForUpdates`], or the first wake-up on a new version.
    /// Never sent for a background check, however it ended.
    UpdateNews(UpdateNews),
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
    /// "Open Blip-A Ship": show (or focus) Rocky's ship window. Appended last so every older
    /// menu id stays the same.
    OpenShip,
    /// "Do Something Fun!": start a random activity (`mind::activities`) right away.
    /// Appended last, like `OpenShip`.
    RandomActivity,
    /// "Check for updates": ask GitHub now; Rocky answers in his bubble. Appended last.
    CheckForUpdates,
    /// Install the update that is waiting (Rocky restarts), or open its download page when
    /// he may not write to his own folder. Appended last; in the menu only when there is one.
    InstallUpdate,
}

impl MenuCmd {
    pub const ALL: [MenuCmd; 17] = [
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
        Self::OpenShip,
        Self::RandomActivity,
        Self::CheckForUpdates,
        Self::InstallUpdate,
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
    /// Show (restore from the tray, or focus) Rocky's ship window with this content; the
    /// shell answers with [`Input::ShipOpened`] once it is on screen.
    ShowShip(ShipViewModel),
    /// New content for the open ship window (sent only while it is open, on change).
    UpdateShip(ShipViewModel),
    /// Minimize the ship window to the tray. Sent whenever the core considers the ship
    /// closed, including right after [`Input::ShipMinimized`]: handle it idempotently and do
    /// not answer it with another `ShipMinimized`.
    HideShip,
    /// Warm-petting sparkles around Rocky: 0.0 = off, up to 1.0 = most. Pass it to
    /// `gfx::sprites::render_rocky_fx`; sent on change only.
    SetPetSparkle(f32),
    /// Show the activity scene, or update it (re-sent on every change, up to once a tick
    /// while something moves). Draw it with `gfx::activity_view::render_activity` at Rocky's
    /// scale into one click-through window directly **above** Rocky's window and below the
    /// bubble. While `rocky_clip_y` is set, cut Rocky's sprite off below that row with
    /// `gfx::activity_view::clip_below`.
    ShowActivity(ActivityScene),
    /// The stage is empty: hide the activity window.
    HideActivity,
    /// The human wants to know: look for a new release now, in the background, and answer
    /// with [`Input::UpdateNews`] however it ends.
    CheckForUpdates,
    /// Install the waiting update and restart, or open its download page.
    InstallUpdate,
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

/// The collectible trophies on the shelf of Rocky's ship *Blip-A*. They unlock once, never
/// lock again, and are persisted in [`PersistedState::unlocked_trophies`] by their
/// snake_case name (`"astrophage_vial"`, ...). The rules and texts live in `mind::bond`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrophyId {
    /// A glowing red-amber vial of Astrophage: the first favourite gift.
    AstrophageVial,
    /// A faceted Xenonite crystal: "Question Friend", or the first Xenonite stunt.
    XenonitePrism,
    /// Rocky's tape measure: the tape-measure gift, or three trivia answers in a row.
    TapeMeasure,
    /// A tiny model of the *Hail Mary*: "Lab Partner", or the first focus sprint.
    HailMaryModel,
    /// "Best Human", or the friendship-badge gift.
    FriendshipBadge,
    /// "Fist My Bump!", or all favourite gifts found.
    EridianStarChart,
}

impl TrophyId {
    /// Shelf order: left to right, top row first.
    pub const ALL: [TrophyId; 6] = [
        Self::AstrophageVial,
        Self::XenonitePrism,
        Self::TapeMeasure,
        Self::HailMaryModel,
        Self::FriendshipBadge,
        Self::EridianStarChart,
    ];

    /// Position in [`TrophyId::ALL`].
    pub const fn index(self) -> usize {
        self as usize
    }
}

/// One shelf alcove of the ship window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrophyInfo {
    pub id: TrophyId,
    /// e.g. "Xenonite Prism".
    pub name: String,
    /// How to earn it, shown while it is locked.
    pub unlock_hint: String,
    /// What Rocky proudly says about it once it is unlocked.
    pub rocky_quote: String,
    pub unlocked: bool,
}

/// Everything the ship window (`gfx::ship::ShipView`) shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShipViewModel {
    /// The bond tier title, e.g. "Lab Partner".
    pub bond_title: String,
    pub bond_points: u32,
    /// The point total at which the next tier starts (`None` at the top tier). The bar
    /// shows progress from the current tier's start (`mind::bond::TIERS`) to this.
    pub next_tier_points: Option<u32>,
    pub favorites_found: u32,
    pub favorites_total: u32,
    pub best_streak: u32,
    pub focus_sessions: u32,
    /// The running session's countdown, e.g. "Focus 18:42" / "Break 04:15"; empty when
    /// no session runs (the ship then shows `focus_sessions`).
    pub focus_label: String,
    /// Every trophy, in [`TrophyId::ALL`] order.
    pub trophies: Vec<TrophyInfo>,
    /// Rocky is standing on the ship's hull roof.
    pub rocky_on_ship: bool,
}

impl ShipViewModel {
    /// How many trophies are unlocked.
    pub fn unlocked_count(&self) -> usize {
        self.trophies.iter().filter(|t| t.unlocked).count()
    }

    /// The shelf entry for `id`, if the model has it.
    pub fn trophy(&self, id: TrophyId) -> Option<&TrophyInfo> {
        self.trophies.iter().find(|t| t.id == id)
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
    /// Trophies on Blip-A's shelf, in unlock order. Missing in older files (empty), and
    /// names this version does not know are skipped instead of failing the whole list.
    #[serde(default, deserialize_with = "lenient_trophies")]
    pub unlocked_trophies: Vec<TrophyId>,
}

impl Default for PersistedState {
    fn default() -> Self {
        Self {
            first_run: true,
            bond: BondData::default(),
            recent_questions: Vec::new(),
            recent_quotes: Vec::new(),
            last_seen_epoch_s: 0,
            unlocked_trophies: Vec::new(),
        }
    }
}

/// `unlocked_trophies`: keep every known trophy name once, in order; skip unknown names
/// (a newer version's trophies) rather than rejecting the list.
fn lenient_trophies<'de, D: Deserializer<'de>>(de: D) -> Result<Vec<TrophyId>, D::Error> {
    let raw = Vec::<Value>::deserialize(de)?;
    let mut out = Vec::with_capacity(raw.len());
    for v in raw {
        if let Ok(id) = serde_json::from_value::<TrophyId>(v)
            && !out.contains(&id)
        {
            out.push(id);
        }
    }
    Ok(out)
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
    /// Xenonite stunts ridden to the end (zipline or ladder onto the ship); missing in
    /// older files.
    pub stunts_completed: u32,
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
    fn open_ship_is_menu_command_fourteen() {
        assert_eq!(MenuCmd::ALL.len(), 17);
        assert_eq!(MenuCmd::OpenShip.id(), 14);
        assert_eq!(MenuCmd::from_id(14), Some(MenuCmd::OpenShip));
        // Appending kept every older id where it was.
        assert_eq!(MenuCmd::Quit.id(), 13);
        assert_eq!(MenuCmd::RandomActivity.id(), 15);
        assert_eq!(MenuCmd::CheckForUpdates.id(), 16);
        assert_eq!(MenuCmd::InstallUpdate.id(), 17);
    }

    #[test]
    fn trophies_have_stable_snake_case_names() {
        let names: Vec<String> = TrophyId::ALL
            .iter()
            .map(|t| serde_json::to_string(t).unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "\"astrophage_vial\"",
                "\"xenonite_prism\"",
                "\"tape_measure\"",
                "\"hail_mary_model\"",
                "\"friendship_badge\"",
                "\"eridian_star_chart\"",
            ]
        );
        for (i, t) in TrophyId::ALL.into_iter().enumerate() {
            assert_eq!(t.index(), i);
        }
    }

    #[test]
    fn unlocked_trophies_round_trip() {
        let s = PersistedState {
            first_run: false,
            unlocked_trophies: vec![TrophyId::TapeMeasure, TrophyId::AstrophageVial],
            bond: BondData {
                stunts_completed: 2,
                ..Default::default()
            },
            ..Default::default()
        };
        let json = s.to_json_pretty();
        assert!(json.contains("\"unlocked_trophies\""), "{json}");
        assert_eq!(PersistedState::from_json_lossy(&json), s);
    }

    #[test]
    fn older_state_files_load_without_trophies_or_stunts() {
        let json = r#"{"first_run": false, "bond": {"points": 42, "pets_count": 3}}"#;
        let s = PersistedState::from_json_lossy(json);
        assert!(!s.first_run);
        assert_eq!(s.bond.points, 42);
        assert_eq!(s.bond.stunts_completed, 0);
        assert!(s.unlocked_trophies.is_empty());
    }

    #[test]
    fn unknown_or_repeated_trophy_names_are_skipped_not_fatal() {
        let json = r#"{
            "first_run": false,
            "bond": {"points": 7},
            "unlocked_trophies": ["xenonite_prism", "golden_wrench", 3, "xenonite_prism",
                                  "eridian_star_chart"]
        }"#;
        let s = PersistedState::from_json_lossy(json);
        assert_eq!(
            s.unlocked_trophies,
            [TrophyId::XenonitePrism, TrophyId::EridianStarChart]
        );
        assert_eq!(s.bond.points, 7, "the rest of the file survives");
        // Not a list at all: only that field falls back.
        let s =
            PersistedState::from_json_lossy(r#"{"first_run": false, "unlocked_trophies": "all"}"#);
        assert!(s.unlocked_trophies.is_empty());
        assert!(!s.first_run);
    }

    #[test]
    fn ship_model_helpers() {
        let m = ShipViewModel {
            trophies: vec![
                TrophyInfo {
                    id: TrophyId::TapeMeasure,
                    name: "Tape Measure".to_owned(),
                    unlock_hint: String::new(),
                    rocky_quote: String::new(),
                    unlocked: true,
                },
                TrophyInfo {
                    id: TrophyId::XenonitePrism,
                    name: "Xenonite Prism".to_owned(),
                    unlock_hint: String::new(),
                    rocky_quote: String::new(),
                    unlocked: false,
                },
            ],
            ..Default::default()
        };
        assert_eq!(m.unlocked_count(), 1);
        assert_eq!(
            m.trophy(TrophyId::XenonitePrism).unwrap().name,
            "Xenonite Prism"
        );
        assert!(m.trophy(TrophyId::HailMaryModel).is_none());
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
