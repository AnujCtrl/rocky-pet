//! `Pet`: the facade the shell talks to. **Owned by W2** (composes `body::Body` from W1
//! with `mind::*` and maps everything onto [`Output`]s).
//!
//! PHASE 0 STUB: an inert but protocol-correct pet so W4 can build and exercise the shell
//! before W1/W2 land. Rocky stands still, facing the viewer, at the bottom-centre of the
//! primary monitor's work area; hide/show, mute, settings and quit work. W2 replaces the
//! body of this file; only the public signatures of `new` and `handle` are the contract.

use crate::anim::AnimKey;
use crate::geom::{IVec2, monitor_index_at};
use crate::io::{Input, MenuCmd, Output, PersistedState};
use crate::settings::Settings;

/// Rocky as the shell sees him.
#[derive(Clone, Debug)]
pub struct Pet {
    settings: Settings,
    state: PersistedState,
    foot: Option<IVec2>,
    visible: bool,
    started: bool,
}

impl Pet {
    /// `settings` / `state` as loaded from disk (defaults on first run); `seed` drives every
    /// random choice (the shell passes something time-based, tests a constant).
    pub fn new(settings: Settings, state: PersistedState, _seed: u64) -> Self {
        Self {
            settings: settings.clamped(),
            state,
            foot: None,
            visible: true,
            started: false,
        }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn persisted_state(&self) -> &PersistedState {
        &self.state
    }

    /// React to one input, appending the outputs to apply (in order) to `out`.
    pub fn handle(&mut self, input: Input, out: &mut Vec<Output>) {
        match input {
            Input::Tick { now_ms, .. } => {
                if !self.started {
                    self.started = true;
                    out.push(Output::SetMasterVolume(self.settings.effective_volume()));
                    out.push(Output::ApplyHotkey(self.settings.hotkey.clone()));
                    out.push(Output::ApplyAutostart(self.settings.launch_on_startup));
                    out.push(self.tray());
                    out.push(Output::SetTimerHz(30));
                }
                self.state.last_seen_epoch_s = now_ms / 1000;
                out.push(Output::MoveAndRender {
                    pos: self.foot.unwrap_or_default(),
                    anim: AnimKey::default(),
                    visible: self.visible && self.foot.is_some(),
                });
            }
            Input::MonitorsChanged(monitors) => {
                let primary = monitor_index_at(&monitors, IVec2::ZERO).unwrap_or(0);
                self.foot = monitors.get(primary).map(|m| m.work.bottom_center());
            }
            Input::HotkeyPressed | Input::MenuAction(MenuCmd::ToggleHide) => {
                self.visible = !self.visible;
                out.push(self.tray());
            }
            Input::ShowRequested => {
                self.visible = true;
                out.push(self.tray());
            }
            Input::MenuAction(MenuCmd::ToggleMute) => {
                self.settings.muted = !self.settings.muted;
                out.push(Output::SetMasterVolume(self.settings.effective_volume()));
                out.push(Output::SaveSettings(self.settings.clone()));
                out.push(self.tray());
            }
            Input::MenuAction(MenuCmd::OpenSettings) => out.push(Output::OpenSettingsDialog),
            Input::SettingsApplied(new) => {
                let new = new.clamped();
                let old = std::mem::replace(&mut self.settings, new.clone());
                out.push(Output::SaveSettings(new.clone()));
                out.push(Output::SetMasterVolume(new.effective_volume()));
                if new.hotkey != old.hotkey {
                    out.push(Output::ApplyHotkey(new.hotkey.clone()));
                }
                if new.launch_on_startup != old.launch_on_startup {
                    out.push(Output::ApplyAutostart(new.launch_on_startup));
                }
                out.push(self.tray());
            }
            Input::QuitRequested | Input::MenuAction(MenuCmd::Quit) => {
                out.push(Output::SaveState(self.state.clone()));
                out.push(Output::Exit);
            }
            _ => {}
        }
    }

    fn tray(&self) -> Output {
        Output::UpdateTray {
            visible: self.visible,
            muted: self.settings.muted,
            paused: false,
            focus_label: format!("Start focus ({} min)", self.settings.pomodoro_focus_min),
            bond_title: "New Friend".to_owned(),
            hotkey: self.settings.hotkey.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{IRect, Monitor};

    fn run(pet: &mut Pet, input: Input) -> Vec<Output> {
        let mut out = Vec::new();
        pet.handle(input, &mut out);
        out
    }

    #[test]
    fn stub_follows_the_protocol() {
        let mut pet = Pet::new(Settings::default(), PersistedState::default(), 7);
        let monitor = Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96);
        assert!(run(&mut pet, Input::MonitorsChanged(vec![monitor])).is_empty());

        let first = run(
            &mut pet,
            Input::Tick {
                dt_ms: 33,
                now_ms: 1_765_000_000_000,
            },
        );
        assert!(first.contains(&Output::ApplyHotkey("Ctrl+Shift+R".into())));
        assert!(first.contains(&Output::SetTimerHz(30)));
        let moves: Vec<_> = first
            .iter()
            .filter(|o| matches!(o, Output::MoveAndRender { .. }))
            .collect();
        assert_eq!(
            moves,
            [&Output::MoveAndRender {
                pos: IVec2::new(960, 1032),
                anim: AnimKey::default(),
                visible: true
            }]
        );
        let second = run(
            &mut pet,
            Input::Tick {
                dt_ms: 33,
                now_ms: 1_765_000_000_033,
            },
        );
        assert_eq!(second.len(), 1, "startup outputs are sent once");

        run(&mut pet, Input::HotkeyPressed);
        let hidden = run(
            &mut pet,
            Input::Tick {
                dt_ms: 33,
                now_ms: 1_765_000_000_066,
            },
        );
        assert!(matches!(
            hidden[0],
            Output::MoveAndRender { visible: false, .. }
        ));

        let quit = run(&mut pet, Input::QuitRequested);
        assert_eq!(quit.last(), Some(&Output::Exit));
        assert!(matches!(&quit[0], Output::SaveState(s) if s.last_seen_epoch_s == 1_765_000_000));
    }
}
