//! User settings (`%APPDATA%\RockyPet\settings.json`).
//!
//! Phase 0 froze the field list (the shell's settings window reads and writes every
//! field). W2 owns the defaults, the clamping rules and any validation added here.

use serde::{Deserialize, Serialize};

use crate::geom::MAX_SPRITE_SCALE;
use crate::mind::hotkey::validate_hotkey;

/// Every user-tunable knob. Missing or invalid fields fall back to [`Settings::default`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Global show/hide hotkey in canonical form, e.g. "Ctrl+Shift+R".
    pub hotkey: String,
    /// Master volume 0.0..=1.0.
    pub volume: f32,
    pub muted: bool,
    /// `false`: walk along the taskbar floor with gravity. `true`: the original diagonal
    /// bounce across the whole work area.
    pub free_roam: bool,
    /// Hide Rocky while a fullscreen app (game, video, presentation) is in front.
    pub fullscreen_auto_hide: bool,
    /// Mirrors the `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` entry.
    pub launch_on_startup: bool,
    /// Seconds between Rocky's own interactions (question, quote, tinkering).
    pub interaction_interval_s: u32,
    /// Seconds without attention before Rocky falls asleep.
    pub sleep_timeout_s: u32,
    pub pomodoro_focus_min: u32,
    pub pomodoro_break_min: u32,
    pub hydration_enabled: bool,
    pub hydration_interval_min: u32,
    /// Play the soft claw-tap `Sound::Step` while walking.
    pub footstep_sounds: bool,
    /// Force Rocky's integer pixel scale instead of deriving it from the monitor DPI.
    pub scale_override: Option<u32>,
    /// Look for a new release about once a day, download it, and install it at the next
    /// start. Off: only "Check for updates" in the menu talks to GitHub.
    pub auto_update: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            hotkey: Self::DEFAULT_HOTKEY.to_owned(),
            volume: 0.7,
            muted: false,
            free_roam: false,
            fullscreen_auto_hide: true,
            launch_on_startup: false,
            interaction_interval_s: 120,
            sleep_timeout_s: 120,
            pomodoro_focus_min: 25,
            pomodoro_break_min: 5,
            hydration_enabled: true,
            hydration_interval_min: 60,
            footstep_sounds: false,
            scale_override: None,
            auto_update: true,
        }
    }
}

impl Settings {
    pub const DEFAULT_HOTKEY: &'static str = "Ctrl+Shift+R";

    pub const INTERACTION_INTERVAL_S: (u32, u32) = (30, 3600);
    pub const SLEEP_TIMEOUT_S: (u32, u32) = (30, 3600);
    pub const POMODORO_FOCUS_MIN: (u32, u32) = (1, 180);
    pub const POMODORO_BREAK_MIN: (u32, u32) = (1, 60);
    pub const HYDRATION_INTERVAL_MIN: (u32, u32) = (10, 240);

    /// Bring every field into its valid range (NaN volume becomes the default).
    ///
    /// The hotkey is rewritten in its canonical spelling ("shift+ctrl+r" ->
    /// "Ctrl+Shift+R"); one that cannot be a global hotkey (empty, malformed, or a bare
    /// typing key such as "R" or "Shift+Space", see `mind::hotkey::validate_hotkey`)
    /// falls back to [`Settings::DEFAULT_HOTKEY`].
    pub fn clamp(&mut self) {
        let d = Self::default();
        self.hotkey = validate_hotkey(&self.hotkey).unwrap_or(d.hotkey);
        self.volume = if self.volume.is_nan() {
            d.volume
        } else {
            self.volume.clamp(0.0, 1.0)
        };
        let (lo, hi) = Self::INTERACTION_INTERVAL_S;
        self.interaction_interval_s = self.interaction_interval_s.clamp(lo, hi);
        let (lo, hi) = Self::SLEEP_TIMEOUT_S;
        self.sleep_timeout_s = self.sleep_timeout_s.clamp(lo, hi);
        let (lo, hi) = Self::POMODORO_FOCUS_MIN;
        self.pomodoro_focus_min = self.pomodoro_focus_min.clamp(lo, hi);
        let (lo, hi) = Self::POMODORO_BREAK_MIN;
        self.pomodoro_break_min = self.pomodoro_break_min.clamp(lo, hi);
        let (lo, hi) = Self::HYDRATION_INTERVAL_MIN;
        self.hydration_interval_min = self.hydration_interval_min.clamp(lo, hi);
        self.scale_override = self.scale_override.map(|s| s.clamp(1, MAX_SPRITE_SCALE));
    }

    /// [`Settings::clamp`] by value.
    pub fn clamped(mut self) -> Self {
        self.clamp();
        self
    }

    /// Parse `settings.json`, keeping every valid field, defaulting the rest, then clamping.
    /// Never fails: garbage gives `Settings::default()`.
    pub fn from_json_lossy(json: &str) -> Self {
        crate::io::from_json_lossy::<Self>(json).clamped()
    }

    pub fn to_json_pretty(&self) -> String {
        crate::io::to_json_pretty(self)
    }

    /// The master gain the mixer should use (0.0 when muted).
    pub fn effective_volume(&self) -> f32 {
        if self.muted {
            0.0
        } else {
            self.volume.clamp(0.0, 1.0)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_already_clamped() {
        assert_eq!(Settings::default().clamped(), Settings::default());
        assert_eq!(Settings::default().hotkey, "Ctrl+Shift+R");
    }

    #[test]
    fn json_round_trip() {
        let s = Settings {
            volume: 0.3,
            muted: true,
            scale_override: Some(3),
            ..Default::default()
        };
        assert_eq!(Settings::from_json_lossy(&s.to_json_pretty()), s);
    }

    #[test]
    fn missing_and_invalid_fields_fall_back() {
        let s = Settings::from_json_lossy(r#"{"volume": 0.3, "free_roam": "maybe", "unknown": 1}"#);
        assert_eq!(
            s,
            Settings {
                volume: 0.3,
                ..Default::default()
            }
        );
        assert_eq!(Settings::from_json_lossy("{oops"), Settings::default());
        assert_eq!(Settings::from_json_lossy("null"), Settings::default());
        // Files from before there were updates.
        assert!(Settings::from_json_lossy(r#"{"volume": 0.3}"#).auto_update);
        assert!(!Settings::from_json_lossy(r#"{"auto_update": false}"#).auto_update);
    }

    #[test]
    fn clamping() {
        let s = Settings {
            hotkey: "   ".into(),
            volume: 7.0,
            interaction_interval_s: 1,
            sleep_timeout_s: 1_000_000,
            pomodoro_focus_min: 0,
            pomodoro_break_min: 999,
            hydration_interval_min: 1,
            scale_override: Some(0),
            ..Default::default()
        }
        .clamped();
        assert_eq!(s.hotkey, "Ctrl+Shift+R");
        assert_eq!(s.volume, 1.0);
        assert_eq!(s.interaction_interval_s, 30);
        assert_eq!(s.sleep_timeout_s, 3600);
        assert_eq!(s.pomodoro_focus_min, 1);
        assert_eq!(s.pomodoro_break_min, 60);
        assert_eq!(s.hydration_interval_min, 10);
        assert_eq!(s.scale_override, Some(1));
        let nan = Settings {
            volume: f32::NAN,
            ..Default::default()
        }
        .clamped();
        assert_eq!(nan.volume, 0.7);
        let s = Settings::from_json_lossy(r#"{"volume": -2, "hotkey": " Alt+F9 "}"#);
        assert_eq!((s.volume, s.hotkey.as_str()), (0.0, "Alt+F9"));
    }

    #[test]
    fn effective_volume_respects_mute() {
        let s = Settings {
            volume: 0.4,
            ..Default::default()
        };
        assert_eq!(s.effective_volume(), 0.4);
        assert_eq!(Settings { muted: true, ..s }.effective_volume(), 0.0);
    }
}
