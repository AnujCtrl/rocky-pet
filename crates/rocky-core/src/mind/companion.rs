//! Pomodoro focus/break cycles and hydration reminders. **Owned by W2.**
//!
//! Driven by `Tick::dt_ms` only; the brain turns its events into bubbles and `Notify`.

use crate::settings::Settings;

/// Something the companion wants Rocky to say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompanionEvent {
    FocusStarted { minutes: u32 },
    FocusFinished,
    BreakFinished,
    DrinkWater,
}

#[derive(Clone, Debug)]
pub struct CompanionManager {
    // W2: replace with the real timers.
    _todo: (),
}

impl CompanionManager {
    pub fn new(_settings: &Settings) -> Self {
        todo!("W2: CompanionManager::new")
    }

    /// New intervals / toggles from the settings window.
    pub fn apply_settings(&mut self, _settings: &Settings) {
        todo!("W2: CompanionManager::apply_settings")
    }

    /// Start a focus session, or stop the running focus / break cycle.
    pub fn toggle_focus(&mut self, _events: &mut Vec<CompanionEvent>) {
        todo!("W2: CompanionManager::toggle_focus")
    }

    pub fn tick(&mut self, _dt_ms: u32, _events: &mut Vec<CompanionEvent>) {
        todo!("W2: CompanionManager::tick")
    }

    /// The tray menu label for `MenuCmd::ToggleFocus`, e.g. "Stop focus (12:34 left)".
    pub fn focus_label(&self) -> String {
        todo!("W2: CompanionManager::focus_label")
    }
}
