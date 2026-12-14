//! The behaviour state machine. **Owned by W2.**
//!
//! Ports `engine.py` `State` + `app.py` timings and texts: intro, roaming / idle, sleeping
//! after `Settings::sleep_timeout_s` of no attention, waking, asking / reacting / quoting /
//! tinkering, the timeouts that end them, and pausing for fullscreen apps.
//!
//! The brain owns *when* things happen; `Pet` decides *what* is said and shown. Every
//! timer runs on `Tick::dt_ms` and every random choice on the seeded RNG:
//!
//! * timed states (intro, greeting, reacting, quoting, tinkering, asking, stunt) end by
//!   themselves with [`BrainEvent::Finished`] and fall back to roaming;
//! * while Rocky roams unattended, the sleep countdown runs ([`BrainEvent::FellAsleep`]
//!   after the timeout) and so does the co-working cadence: every
//!   `interaction_interval_s` (with +/-25 % jitter) he gets an [`Impulse`] to ask, quote
//!   or tinker. Spontaneous impulses never count as attention, so an ignored Rocky still
//!   gets sleepy (app.py's rule);
//! * paused, he stands in [`BrainState::Idle`]: no roaming, impulses or sleep.

use crate::anim::AnimState;
use crate::settings::Settings;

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

impl BrainState {
    /// States that end by themselves after a while.
    pub const fn is_timed(self) -> bool {
        matches!(
            self,
            Self::Intro
                | Self::Asking
                | Self::Reacting
                | Self::Quoting
                | Self::Greeting
                | Self::Thinking
                | Self::Stunt
        )
    }

    /// Rocky is free for a new episode (roaming, or standing still while paused).
    pub const fn is_free(self) -> bool {
        matches!(self, Self::Roaming | Self::Idle)
    }
}

/// The intro bubble's lifetime is 5 s; the intro state lasts a little longer (app.py).
pub const INTRO_MS: u32 = 5_500;
/// An unanswered question or gift panel closes after this long.
pub const QUESTION_TIMEOUT_MS: u32 = 30_000;
/// Waking up / jazz hands / welcome back.
pub const GREETING_MS: u32 = 3_000;
/// A welcome-back greeting has more to say.
pub const WELCOME_BACK_MS: u32 = 5_500;
pub const TINKER_MS: u32 = 4_500;
pub const QUOTE_MS: u32 = 5_500;
/// A reaction (answer, gift, pet) holds the emotion this long.
pub const REACT_MS: u32 = 4_500;
/// The "Whoa! Zero-G!" landing reaction.
pub const DROP_REACT_MS: u32 = 2_500;
/// A stunt that has not finished after this long is called off.
pub const STUNT_TIMEOUT_MS: u32 = 120_000;
/// Before `apply_settings`: `Settings::default()`'s timings.
const DEFAULT_SLEEP_MS: u32 = 120_000;
const DEFAULT_INTERVAL_MS: u32 = 120_000;

/// Rocky's lines (app.py's texts plus the new co-working ones).
pub mod lines {
    pub const INTRO: &str = "Jazz hands! Hello! I am Rocky!\n\
                             I am friend! You help me, I help you!\n\
                             Good good good!";
    pub const SLEEP: &str = "Zzz... Watch me sleep! Amaze!";
    pub const WAKE: &str = "I am awake! Good good good!";
    /// Said on landing after a drag or throw.
    pub const DROP: [&str; 3] = [
        "Whoa! Zero-G! Amaze!",
        "Whoa! Zero-G! Good placement, human!",
        "Whoa! Zero-G! I am dizzy! Good good good!",
    ];
    pub const TINKER: [&str; 3] = [
        "Hmm... Rocky fix thing. Tinker tinker!",
        "I am engineer. I make better!",
        "Thinking... thinking... Ah! Good idea!",
    ];
    pub const CORRECT: [&str; 3] = [
        "YES! Correct! You so smart!",
        "Good good good! You know this!",
        "AMAZE! Perfect answer!",
    ];
    /// For an answer without an authored `choice_reactions` entry.
    pub const SHARED: [&str; 3] = [
        "Good good good! Rocky like that answer!",
        "Interesting! Rocky learn new thing!",
        "Amaze! You are so interesting!",
    ];
    pub const PET: [&str; 4] = [
        "Hehe! Tickle tickle! Good good good!",
        "Rocky like pat! Carapace very happy!",
        "Gentle human! Rocky feel loved! Amaze!",
        "Purr? Eridians not purr. But Rocky try! Brrrrr!",
    ];
    pub const JAZZ_HANDS: [&str; 2] = [
        "Jazz hands! Jazz hands! All five jazz hands!",
        "Jazz hands! Amaze! Rocky is star of show!",
    ];
    pub const STUNT_START: &str = "Rocky build ladder! Xenonite engineering! Watch!";
    pub const STUNT_CLIMB: &str = "Climb climb climb!";
    pub const STUNT_ZIP: &str = "Zipline! Wheee! Amaze!";
    pub const STUNT_DONE: &str = "Ta-da! Engineering is amaze!";
    pub const FOCUS_STOP: &str = "Focus stop. Is okay! Rocky proud anyway!";
    pub const FOCUS_DONE: &str = "AMAZE! Focus complete! Stretch human legs and drink water!";
    pub const BREAK_DONE: &str = "Break over! Human recharged! Ready for more amaze work?";
    /// Hydration / stretch check-ins, said in turn.
    pub const WELLNESS: [&str; 6] = [
        "Water time! Human is mostly water. Refill, please!",
        "Stretch human legs! Rocky stretch all five!",
        "Sip sip! Rocky watch you drink. Good good good!",
        "Blink blink! Look far away for little bit. Eyes need rest too!",
        "Stand up, wiggle, sit down. Human spine say thank!",
        "Drink water and roll shoulders! Rocky do it too. Sort of.",
    ];
    pub const FREE_ROAM_ON: &str = "Free roam! Rocky go everywhere!";
    pub const FREE_ROAM_OFF: &str = "Floor walk! Rocky stay on taskbar. Cozy!";
    pub const GIFT_PANEL_TITLE: &str = "You have gift for Rocky?!";
    pub const GIFT_PANEL_HINT: &str = "Click a gift, or drag it onto Rocky";
    pub const QUESTION_HINT: &str = "Click an answer, or drag it onto Rocky";
    pub const TRIVIA_HINT: &str = "Quiz! Click an answer, or drag it onto Rocky";
    pub const FAVORITE_FOUND: &str = "SECRET FAVORITE! Rocky love love love!";

    pub fn wrong_answer(answer: &str) -> String {
        format!("Hmm, not quite! Answer is {answer}. But is okay! Now you know!")
    }

    pub fn focus_start(minutes: u32) -> String {
        format!("Focus time! {minutes} minutes. Rocky be quiet friend. Tinker tinker.")
    }

    pub fn streak(in_a_row: u32) -> String {
        format!("{in_a_row} right in a row! Fist my bump! Fist my bump!")
    }

    /// The welcome-back greeting after `away_s` seconds, addressed by bond `title`.
    pub fn welcome_back(away_s: u64, title: &str) -> String {
        let days = away_s / 86_400;
        let away = match days {
            0 => "Long time! Rocky count every second!".to_owned(),
            1 => "One whole day! Rocky build many things while you gone!".to_owned(),
            n => format!("{n} days! Rocky miss you very much!"),
        };
        format!("Welcome back, {title}! {away}\nGood good good!")
    }
}

/// Spontaneous sounds are softer than answers to the user (quiet while you work).
pub const SPONTANEOUS_GAIN: f32 = 0.6;
/// Snoring is quieter than talking (app.py `SLEEP_VOLUME`).
pub const SLEEP_GAIN: f32 = 0.5;
pub const FOOTSTEP_GAIN: f32 = 0.35;

/// Rocky's own idea of what to do next (app.py `_on_interaction_timer`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Impulse {
    AskQuestion,
    SayQuote,
    Tinker,
}

/// Something the brain decided on its own during [`Brain::tick`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BrainEvent {
    /// A timed state ran out; the brain is back to roaming (or idle when paused).
    Finished(BrainState),
    /// The sleep countdown ran out; the brain is now [`BrainState::Sleeping`].
    FellAsleep,
    /// Time for Rocky's own interaction; the state is unchanged (the pet starts it).
    Impulse(Impulse),
}

#[derive(Clone, Debug)]
pub struct Brain {
    state: BrainState,
    rng: fastrand::Rng,
    /// Time left in a timed state.
    timer_ms: Option<u32>,
    /// The emotion shown while reacting or quoting.
    emotion: Option<AnimState>,
    paused: bool,
    unattended_ms: u32,
    sleep_after_ms: u32,
    interval_ms: u32,
    next_impulse_ms: u32,
}

impl Brain {
    /// `first_run` plays the intro; `seed` drives every random choice.
    pub fn new(first_run: bool, seed: u64) -> Self {
        let mut brain = Self {
            state: BrainState::Roaming,
            rng: fastrand::Rng::with_seed(seed),
            timer_ms: None,
            emotion: None,
            paused: false,
            unattended_ms: 0,
            sleep_after_ms: DEFAULT_SLEEP_MS,
            interval_ms: DEFAULT_INTERVAL_MS,
            next_impulse_ms: 0,
        };
        brain.next_impulse_ms = brain.jittered_interval();
        if first_run {
            brain.enter(BrainState::Intro, Some(INTRO_MS));
        }
        brain
    }

    pub fn state(&self) -> BrainState {
        self.state
    }

    /// Take the sleep timeout and interaction interval from `settings`.
    pub fn apply_settings(&mut self, settings: &Settings) {
        let s = settings.clone().clamped();
        self.sleep_after_ms = s.sleep_timeout_s.saturating_mul(1000);
        let interval = s.interaction_interval_s.saturating_mul(1000);
        if interval != self.interval_ms {
            self.interval_ms = interval;
            self.next_impulse_ms = self.jittered_interval();
        }
    }

    /// The emotion to show while [`BrainState::Reacting`] or [`BrainState::Quoting`].
    pub fn emotion(&self) -> Option<AnimState> {
        self.emotion
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Time left in the current timed state.
    pub fn time_left_ms(&self) -> Option<u32> {
        self.timer_ms
    }

    /// Attention-free roaming time counted towards sleep.
    pub fn unattended_ms(&self) -> u32 {
        self.unattended_ms
    }

    /// Time until the next [`Impulse`] (counts only while roaming).
    pub fn next_impulse_ms(&self) -> u32 {
        self.next_impulse_ms
    }

    /// Switch to `state`, ending by itself after `duration_ms` (`None`: until told).
    /// Clears the emotion; use [`Brain::react`] / [`Brain::quote`] to show one.
    pub fn enter(&mut self, state: BrainState, duration_ms: Option<u32>) {
        let state = if state == BrainState::Roaming && self.paused {
            BrainState::Idle
        } else {
            state
        };
        if state == BrainState::Sleeping {
            // However Rocky leaves sleep, he gets a full timeout before dozing off again.
            self.unattended_ms = 0;
        }
        self.state = state;
        self.timer_ms = duration_ms;
        self.emotion = None;
    }

    /// Show `emotion` for `duration_ms` ([`BrainState::Reacting`]).
    pub fn react(&mut self, emotion: AnimState, duration_ms: u32) {
        self.enter(BrainState::Reacting, Some(duration_ms));
        self.emotion = Some(emotion);
    }

    /// Say a quote with `emotion` ([`BrainState::Quoting`], [`QUOTE_MS`]).
    pub fn quote(&mut self, emotion: AnimState) {
        self.enter(BrainState::Quoting, Some(QUOTE_MS));
        self.emotion = Some(emotion);
    }

    /// Give a timed state a fresh `duration_ms` (e.g. the user is hovering the panel).
    pub fn extend(&mut self, duration_ms: u32) {
        if self.timer_ms.is_some() {
            self.timer_ms = Some(duration_ms);
        }
    }

    /// Back to roaming (idle when paused).
    pub fn roam(&mut self) {
        self.enter(BrainState::Roaming, None);
    }

    /// The user paid attention: restart the countdown to sleep.
    pub fn note_activity(&mut self) {
        self.unattended_ms = 0;
    }

    /// Pause: stand still in [`BrainState::Idle`], no impulses, no sleep. Unpausing an idle
    /// brain resumes roaming; other states carry on and end in the right one.
    pub fn set_paused(&mut self, paused: bool) {
        self.paused = paused;
        match (paused, self.state) {
            (true, BrainState::Roaming) => self.state = BrainState::Idle,
            (false, BrainState::Idle) => self.state = BrainState::Roaming,
            _ => {}
        }
    }

    pub fn tick(&mut self, dt_ms: u32, events: &mut Vec<BrainEvent>) {
        if let Some(left) = self.timer_ms {
            let left = left.saturating_sub(dt_ms);
            if left > 0 {
                self.timer_ms = Some(left);
            } else {
                let finished = self.state;
                self.roam();
                events.push(BrainEvent::Finished(finished));
            }
            return;
        }
        if self.state != BrainState::Roaming {
            return;
        }
        self.unattended_ms = self.unattended_ms.saturating_add(dt_ms);
        if self.unattended_ms >= self.sleep_after_ms {
            self.enter(BrainState::Sleeping, None);
            events.push(BrainEvent::FellAsleep);
            return;
        }
        self.next_impulse_ms = self.next_impulse_ms.saturating_sub(dt_ms);
        if self.next_impulse_ms == 0 {
            self.next_impulse_ms = self.jittered_interval();
            events.push(BrainEvent::Impulse(self.roll_impulse()));
        }
    }

    /// A co-working buddy asks less than app.py did (50 / 30 / 20): 40 % question,
    /// 35 % quote, 25 % tinkering.
    fn roll_impulse(&mut self) -> Impulse {
        match self.rng.u32(..100) {
            0..40 => Impulse::AskQuestion,
            40..75 => Impulse::SayQuote,
            _ => Impulse::Tinker,
        }
    }

    /// `interval_ms` +/- 25 %, at least 1 ms.
    fn jittered_interval(&mut self) -> u32 {
        let quarter = self.interval_ms / 4;
        let low = self.interval_ms - quarter;
        let span = quarter.saturating_mul(2).max(1);
        (low + self.rng.u32(..span)).max(1)
    }

    /// A random index below `n` from the brain's own RNG stream (`n > 0`).
    pub fn choose(&mut self, n: usize) -> usize {
        self.rng.usize(..n.max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jitter_stays_within_a_quarter() {
        let mut b = Brain::new(false, 3);
        for _ in 0..1000 {
            let j = b.jittered_interval();
            assert!((90_000..150_000).contains(&j), "{j}");
        }
    }

    #[test]
    fn impulse_mix_covers_every_kind() {
        let mut b = Brain::new(false, 11);
        let mut counts = [0u32; 3];
        for _ in 0..3000 {
            counts[match b.roll_impulse() {
                Impulse::AskQuestion => 0,
                Impulse::SayQuote => 1,
                Impulse::Tinker => 2,
            }] += 1;
        }
        assert!(
            counts[0] > counts[2] && counts.iter().all(|&c| c > 500),
            "{counts:?}"
        );
    }
}
