//! Pomodoro focus/break cycles and hydration reminders. **Owned by W2.**
//!
//! Driven by `Tick::dt_ms` only; the brain turns its events into bubbles and `Notify`.
//!
//! * **Focus**: `toggle_focus` starts a `pomodoro_focus_min` session; when it runs out the
//!   companion emits [`CompanionEvent::FocusFinished`] and starts a `pomodoro_break_min`
//!   break, then [`CompanionEvent::BreakFinished`] and back to idle. Toggling again stops
//!   whichever is running.
//! * **Hydration / stretch check-ins** ([`CompanionEvent::DrinkWater`]) every
//!   `hydration_interval_min` when enabled. They never interrupt a focus session (the
//!   break celebration already says "drink water", so the countdown restarts then), and
//!   while the pet is quiet (asleep, hidden, paused or behind a fullscreen app, see
//!   [`CompanionManager::set_quiet`]) a due check-in waits until he is back.

use crate::settings::Settings;

/// Something the companion wants Rocky to say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CompanionEvent {
    FocusStarted { minutes: u32 },
    FocusFinished,
    BreakFinished,
    DrinkWater,
}

/// Where the Pomodoro cycle is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FocusPhase {
    #[default]
    Idle,
    Focus,
    Break,
}

const MS_PER_MIN: u32 = 60_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompanionManager {
    phase: FocusPhase,
    /// Time left in the current focus or break.
    remaining_ms: u32,
    focus_min: u32,
    break_min: u32,
    hydration_enabled: bool,
    hydration_interval_ms: u32,
    hydration_elapsed_ms: u32,
    /// A check-in came due while Rocky was quiet.
    hydration_pending: bool,
    quiet: bool,
}

impl CompanionManager {
    pub fn new(settings: &Settings) -> Self {
        let mut c = Self {
            phase: FocusPhase::Idle,
            remaining_ms: 0,
            focus_min: 0,
            break_min: 0,
            hydration_enabled: false,
            hydration_interval_ms: 0,
            hydration_elapsed_ms: 0,
            hydration_pending: false,
            quiet: false,
        };
        c.apply_settings(settings);
        c
    }

    /// New intervals / toggles from the settings window. A running focus or break keeps its
    /// length; the new ones apply from the next session.
    pub fn apply_settings(&mut self, settings: &Settings) {
        let s = settings.clone().clamped();
        self.focus_min = s.pomodoro_focus_min;
        self.break_min = s.pomodoro_break_min;
        self.hydration_enabled = s.hydration_enabled;
        self.hydration_interval_ms = s.hydration_interval_min.saturating_mul(MS_PER_MIN);
        if !self.hydration_enabled {
            self.hydration_elapsed_ms = 0;
            self.hydration_pending = false;
        }
    }

    /// Start a focus session, or stop the running focus / break cycle.
    pub fn toggle_focus(&mut self, events: &mut Vec<CompanionEvent>) {
        if self.phase == FocusPhase::Idle {
            self.phase = FocusPhase::Focus;
            self.remaining_ms = self.focus_min.saturating_mul(MS_PER_MIN);
            self.hydration_pending = false;
            events.push(CompanionEvent::FocusStarted {
                minutes: self.focus_min,
            });
        } else {
            self.phase = FocusPhase::Idle;
            self.remaining_ms = 0;
        }
    }

    /// Rocky is asleep, hidden, paused or behind a fullscreen app: hold check-ins.
    pub fn set_quiet(&mut self, quiet: bool) {
        self.quiet = quiet;
    }

    pub fn tick(&mut self, dt_ms: u32, events: &mut Vec<CompanionEvent>) {
        let mut dt = dt_ms;
        // Only time spent outside focus counts towards the next water check-in.
        let mut outside_focus_ms = if self.phase == FocusPhase::Focus {
            0
        } else {
            dt_ms
        };
        // A long tick can finish the focus and eat into the break; loop over phase ends.
        while dt > 0 && self.phase != FocusPhase::Idle {
            let step = dt.min(self.remaining_ms);
            self.remaining_ms -= step;
            dt -= step;
            if self.remaining_ms > 0 {
                break;
            }
            match self.phase {
                FocusPhase::Focus => {
                    events.push(CompanionEvent::FocusFinished);
                    self.phase = FocusPhase::Break;
                    self.remaining_ms = self.break_min.saturating_mul(MS_PER_MIN);
                    // The break celebration says "drink water": restart the countdown.
                    self.hydration_elapsed_ms = 0;
                    self.hydration_pending = false;
                    outside_focus_ms = dt;
                }
                FocusPhase::Break => {
                    events.push(CompanionEvent::BreakFinished);
                    self.phase = FocusPhase::Idle;
                }
                FocusPhase::Idle => {}
            }
        }

        if !self.hydration_enabled || self.phase == FocusPhase::Focus {
            return;
        }
        self.hydration_elapsed_ms = self.hydration_elapsed_ms.saturating_add(outside_focus_ms);
        if self.hydration_elapsed_ms >= self.hydration_interval_ms {
            self.hydration_elapsed_ms = 0;
            self.hydration_pending = true;
        }
        if self.hydration_pending && !self.quiet {
            self.hydration_pending = false;
            events.push(CompanionEvent::DrinkWater);
        }
    }

    /// The tray menu label for `MenuCmd::ToggleFocus`, e.g. "Stop focus (12:34 left)".
    pub fn focus_label(&self) -> String {
        match self.phase {
            FocusPhase::Idle => format!("Start focus ({} min)", self.focus_min),
            FocusPhase::Focus => format!("Stop focus ({} left)", self.clock()),
            FocusPhase::Break => format!("Skip break ({} left)", self.clock()),
        }
    }

    /// A compact countdown for tooltips: "Focus 18:42", "Break 04:15", or "" when idle.
    pub fn status_label(&self) -> String {
        match self.phase {
            FocusPhase::Idle => String::new(),
            FocusPhase::Focus => format!("Focus {}", self.clock()),
            FocusPhase::Break => format!("Break {}", self.clock()),
        }
    }

    pub fn phase(&self) -> FocusPhase {
        self.phase
    }

    /// True during a focus session (not during its break).
    pub fn is_focusing(&self) -> bool {
        self.phase == FocusPhase::Focus
    }

    /// Time left in the current focus or break (0 when idle).
    pub fn remaining_ms(&self) -> u32 {
        self.remaining_ms
    }

    /// Time since the last hydration check-in (or since they were last restarted).
    pub fn hydration_elapsed_ms(&self) -> u32 {
        self.hydration_elapsed_ms
    }

    /// "mm:ss" of the remaining time, rounded up so a running timer never shows 00:00.
    fn clock(&self) -> String {
        let secs = self.remaining_ms.div_ceil(1000);
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_rounds_up() {
        let mut c = CompanionManager::new(&Settings::default());
        c.phase = FocusPhase::Focus;
        c.remaining_ms = 1;
        assert_eq!(c.status_label(), "Focus 00:01");
        c.remaining_ms = 61_000;
        assert_eq!(c.status_label(), "Focus 01:01");
        c.remaining_ms = 180 * MS_PER_MIN;
        assert_eq!(c.status_label(), "Focus 180:00");
    }
}
