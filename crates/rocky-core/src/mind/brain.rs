//! The behaviour state machine. **Owned by W2.**
//!
//! Ports `engine.py` `State` + `app.py` timings and texts: intro, roaming / idle, sleeping
//! after `Settings::sleep_timeout_s` of no attention, waking, asking / reacting / quoting /
//! tinkering, the timeouts that end them, and pausing for fullscreen apps.

/// What Rocky is up to (engine.py `State`, plus the new stunt).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BrainState {
    #[default]
    Intro,
    Roaming,
    Idle,
    Asking,
    Reacting,
    Quoting,
    Hidden,
    Sleeping,
    Dragged,
    Greeting,
    Thinking,
    Stunt,
}

#[derive(Clone, Debug)]
pub struct Brain {
    // W2: replace with the real state.
    _todo: (),
}

impl Brain {
    /// `first_run` plays the intro; `seed` drives every random choice.
    pub fn new(_first_run: bool, _seed: u64) -> Self {
        todo!("W2: Brain::new")
    }

    pub fn state(&self) -> BrainState {
        todo!("W2: Brain::state")
    }
}
