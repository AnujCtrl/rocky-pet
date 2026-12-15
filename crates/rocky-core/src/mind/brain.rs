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
//!
//! # Petting heat
//! Tactile petting builds `pet_heat` (0.0..=1.0) with a medium ramp: every counted stroke
//! across Rocky adds [`PET_STROKE_HEAT`] (strokes closer than [`PET_STROKE_THROTTLE_MS`]
//! are ignored), the menu's "Pet Rocky" adds [`PET_MENU_HEAT`], and it cools at
//! [`PET_HEAT_DECAY_PER_S`] when untouched. Rising heat crosses the warm steps
//! ([`PET_WARM_STEPS`], from [`PET_WARM_HEAT`]): each one is a [`PetPulse::Warm`], a clap
//! and a swelling chord ([`pet_chord_gain`]). Crossing [`PET_CLIMAX_HEAT`] is the
//! [`PetPulse::Climax`], after which the glow holds for [`PET_GLOW_HOLD_MS`] before it
//! cools. Each step and the climax fire once per petting episode (until the heat is back
//! at zero).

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
    /// Busy with one of his activities (`mind::activities`); its director says when it ends.
    Activity,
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
/// A climb onto the ship that has not arrived after this long is called off.
pub const SHIP_CLIMB_TIMEOUT_MS: u32 = 45_000;

/// Heat one counted stroke across Rocky adds.
pub const PET_STROKE_HEAT: f32 = 0.14;
/// Heat the menu's "Pet Rocky" adds.
pub const PET_MENU_HEAT: f32 = 0.30;
/// Strokes closer together than this count once.
pub const PET_STROKE_THROTTLE_MS: u32 = 120;
/// How fast the heat cools when nobody pets Rocky, per second.
pub const PET_HEAT_DECAY_PER_S: f32 = 0.18;
/// The first warm step: Rocky claps, the chord starts and the sparkles appear.
pub const PET_WARM_HEAT: f32 = 0.25;
/// Every warm step plays the chord a little louder (the swell).
pub const PET_WARM_STEPS: [f32; 3] = [PET_WARM_HEAT, 0.40, 0.55];
/// The climax: "AMAZE! Best human pets!", the excited chord and the bond credit.
pub const PET_CLIMAX_HEAT: f32 = 0.72;
/// The chord's gain at the first warm step...
pub const PET_CHORD_MIN_GAIN: f32 = 0.55;
/// ...rising smoothly to this just below the climax.
pub const PET_CHORD_MAX_GAIN: f32 = 0.85;
/// The climax chord's gain.
pub const PET_CLIMAX_GAIN: f32 = 0.95;
/// After the climax the heat (and the sparkle) holds this long before cooling.
pub const PET_GLOW_HOLD_MS: u32 = 1_500;

/// The warm chord's gain at `heat`: [`PET_CHORD_MIN_GAIN`] at [`PET_WARM_HEAT`] rising
/// linearly to [`PET_CHORD_MAX_GAIN`] at [`PET_CLIMAX_HEAT`] (clamped outside).
pub fn pet_chord_gain(heat: f32) -> f32 {
    let t = ((heat - PET_WARM_HEAT) / (PET_CLIMAX_HEAT - PET_WARM_HEAT)).clamp(0.0, 1.0);
    PET_CHORD_MIN_GAIN + (PET_CHORD_MAX_GAIN - PET_CHORD_MIN_GAIN) * t
}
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
    pub const GIFT_PANEL_HINT: &str = "Click a gift, or drag it onto Rocky";
    pub const QUESTION_HINT: &str = "Click an answer, or drag it onto Rocky";
    pub const TRIVIA_HINT: &str = "Quiz! Click an answer, or drag it onto Rocky";
    pub const FAVORITE_FOUND: &str = "SECRET FAVORITE! Rocky love love love!";
    /// The petting climax.
    pub const PET_CLIMAX: &str = "AMAZE! Best human pets! Good good good!";
    /// Rocky heads for his ship ("Call Rocky", or a visit of his own).
    pub const SHIP_COMING: &str = "Coming! Rocky build ladder to Blip-A!";
    pub const SHIP_VISIT: &str = "Rocky visit ship! Xenonite ladder, go!";
    /// On the hull roof after the climb.
    pub const SHIP_BOARDED: &str = "Blip-A! Rocky's ship! Best view on whole desktop!";
    /// "Call Rocky" while he is already aboard.
    pub const SHIP_ALREADY_ABOARD: &str = "Rocky is here! On ship! Hello hello!";
    /// "Call Rocky" while he is already climbing.
    pub const SHIP_ON_THE_WAY: &str = "On the way! Climb climb!";
    /// "Call Rocky" in Free Roam (no gravity, no ladders).
    pub const SHIP_FREE_ROAM: &str =
        "Rocky float free now! Switch to floor walk, then Rocky climb ship!";
    /// "Call Rocky" while the roof is out of reach (too high, or over the taskbar).
    pub const SHIP_OUT_OF_REACH: &str =
        "Rocky cannot reach ship from here! Move Blip-A a little, then Rocky climb!";
    /// The ship was minimized under him.
    pub const SHIP_DROP: &str = "Whoa! Ship go away! Zero-G landing! Is okay!";
    /// The prefix of the gift panel's title (see [`gift_panel_title`]).
    pub const GIFT_PANEL_TITLE: &str = "Give Rocky a gift!";

    pub fn wrong_answer(answer: &str) -> String {
        format!("Hmm, not quite! Answer is {answer}. But is okay! Now you know!")
    }

    pub fn focus_start(minutes: u32) -> String {
        format!("Focus time! {minutes} minutes. Rocky be quiet friend. Tinker tinker.")
    }

    /// The gift panel's title with the discovery counter, e.g.
    /// "Give Rocky a gift! (2/4 favorites found)".
    pub fn gift_panel_title(found: u32, total: u32) -> String {
        format!("{GIFT_PANEL_TITLE} ({found}/{total} favorites found)")
    }

    /// A trophy just unlocked.
    pub fn trophy_unlocked(name: &str) -> String {
        format!("NEW TROPHY! {name}! Rocky put it on Blip-A shelf. Amaze!")
    }

    /// A locked trophy was clicked.
    pub fn trophy_locked(hint: &str) -> String {
        format!("Hmm? Is secret! {hint}. Then Rocky show you!")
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

/// A petting threshold crossed by rising heat (see the module docs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PetPulse {
    /// Warm step `step` (1-based) of [`PET_WARM_STEPS`]: clap and play the chord at `gain`.
    Warm { step: u8, gain: f32 },
    /// The climax.
    Climax,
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
    /// Petting heat, 0.0..=1.0.
    pet_heat: f32,
    /// Time since the last counted stroke (for the throttle).
    since_stroke_ms: u32,
    /// Time left holding the heat after a climax.
    pet_hold_ms: u32,
    /// Warm steps already fired this petting episode.
    pet_steps: u8,
    /// The climax already fired this petting episode.
    pet_climaxed: bool,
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
            pet_heat: 0.0,
            since_stroke_ms: u32::MAX,
            pet_hold_ms: 0,
            pet_steps: 0,
            pet_climaxed: false,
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

    /// Petting heat, 0.0..=1.0.
    pub fn pet_heat(&self) -> f32 {
        self.pet_heat
    }

    /// How strongly the petting sparkles show: the heat once this episode got warm (so they
    /// fade out smoothly as it cools), else 0.0.
    pub fn pet_sparkle(&self) -> f32 {
        if self.pet_steps > 0 || self.pet_climaxed {
            self.pet_heat
        } else {
            0.0
        }
    }

    /// The stroke throttle has passed: the next [`Brain::pet_stroke`] will count.
    pub fn stroke_ready(&self) -> bool {
        self.since_stroke_ms >= PET_STROKE_THROTTLE_MS
    }

    /// A stroke across Rocky. `None` when it was throttled or crossed no threshold.
    pub fn pet_stroke(&mut self) -> Option<PetPulse> {
        if self.since_stroke_ms < PET_STROKE_THROTTLE_MS {
            return None;
        }
        self.since_stroke_ms = 0;
        self.add_pet_heat(PET_STROKE_HEAT)
    }

    /// The menu's "Pet Rocky" (never throttled).
    pub fn pet_menu(&mut self) -> Option<PetPulse> {
        self.since_stroke_ms = 0;
        self.add_pet_heat(PET_MENU_HEAT)
    }

    /// Add `amount` of heat; returns the threshold it crossed, if any.
    pub fn add_pet_heat(&mut self, amount: f32) -> Option<PetPulse> {
        if !amount.is_finite() || amount <= 0.0 {
            return None;
        }
        self.pet_heat = (self.pet_heat + amount).min(1.0);
        if !self.pet_climaxed && self.pet_heat >= PET_CLIMAX_HEAT {
            self.pet_climaxed = true;
            self.pet_steps = PET_WARM_STEPS.len() as u8;
            self.pet_hold_ms = PET_GLOW_HOLD_MS;
            return Some(PetPulse::Climax);
        }
        let reached = PET_WARM_STEPS
            .iter()
            .filter(|&&t| self.pet_heat >= t)
            .count() as u8;
        if reached > self.pet_steps {
            self.pet_steps = reached;
            return Some(PetPulse::Warm {
                step: reached,
                gain: pet_chord_gain(self.pet_heat),
            });
        }
        None
    }

    /// Cool the petting heat; the episode ends when it is back at zero.
    fn cool(&mut self, dt_ms: u32) {
        self.since_stroke_ms = self.since_stroke_ms.saturating_add(dt_ms);
        if self.pet_hold_ms > 0 {
            self.pet_hold_ms = self.pet_hold_ms.saturating_sub(dt_ms);
            return;
        }
        if self.pet_heat > 0.0 {
            self.pet_heat = (self.pet_heat - PET_HEAT_DECAY_PER_S * dt_ms as f32 / 1000.0).max(0.0);
        }
        if self.pet_heat <= 0.0 {
            self.pet_heat = 0.0;
            self.pet_steps = 0;
            self.pet_climaxed = false;
        }
    }

    pub fn tick(&mut self, dt_ms: u32, events: &mut Vec<BrainEvent>) {
        self.cool(dt_ms);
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
    fn chord_gain_swells_from_warm_to_climax() {
        assert_eq!(pet_chord_gain(PET_WARM_HEAT), PET_CHORD_MIN_GAIN);
        assert_eq!(pet_chord_gain(0.0), PET_CHORD_MIN_GAIN);
        assert!((pet_chord_gain(PET_CLIMAX_HEAT) - PET_CHORD_MAX_GAIN).abs() < 1e-6);
        assert!(pet_chord_gain(0.40) < pet_chord_gain(0.55));
    }

    /// Stroke once, then let `PET_STROKE_THROTTLE_MS` pass.
    fn stroke(b: &mut Brain) -> Option<PetPulse> {
        let pulse = b.pet_stroke();
        b.tick(PET_STROKE_THROTTLE_MS, &mut Vec::new());
        pulse
    }

    #[test]
    fn pet_strokes_are_throttled() {
        let mut b = Brain::new(false, 3);
        assert!(b.stroke_ready());
        assert_eq!(b.pet_stroke(), None, "0.14 is not warm yet");
        assert!((b.pet_heat() - PET_STROKE_HEAT).abs() < 1e-6);
        assert!(!b.stroke_ready());
        assert_eq!(b.pet_stroke(), None);
        assert!((b.pet_heat() - PET_STROKE_HEAT).abs() < 1e-6, "throttled");
        b.tick(PET_STROKE_THROTTLE_MS, &mut Vec::new());
        assert!(b.stroke_ready());
    }

    #[test]
    fn heat_warms_in_steps_then_peaks_once() {
        let mut b = Brain::new(false, 3);
        let mut pulses = Vec::new();
        for _ in 0..12 {
            if let Some(p) = stroke(&mut b) {
                pulses.push(p);
            }
        }
        let steps: Vec<u8> = pulses
            .iter()
            .filter_map(|p| match p {
                PetPulse::Warm { step, .. } => Some(*step),
                PetPulse::Climax => None,
            })
            .collect();
        assert_eq!(steps, [1, 2, 3]);
        assert_eq!(pulses.last(), Some(&PetPulse::Climax));
        assert_eq!(
            pulses.iter().filter(|p| **p == PetPulse::Climax).count(),
            1,
            "one climax per episode: {pulses:?}"
        );
        let gains: Vec<f32> = pulses
            .iter()
            .filter_map(|p| match p {
                PetPulse::Warm { gain, .. } => Some(*gain),
                PetPulse::Climax => None,
            })
            .collect();
        assert!(gains.windows(2).all(|w| w[0] < w[1]), "{gains:?}");
    }

    #[test]
    fn the_glow_holds_then_cools_and_the_episode_resets() {
        let mut b = Brain::new(false, 3);
        assert_eq!(b.pet_sparkle(), 0.0);
        stroke(&mut b);
        assert_eq!(b.pet_sparkle(), 0.0, "not warm yet: no sparkle");
        // 0.14, cooled a little, + 0.30: past the first two warm steps at once.
        assert!(matches!(b.pet_menu(), Some(PetPulse::Warm { step: 2, .. })));
        assert!(b.pet_sparkle() > 0.0);
        // + 0.30 again: just short of the climax (the stroke had cooled).
        assert!(matches!(b.pet_menu(), Some(PetPulse::Warm { step: 3, .. })));
        assert!(b.pet_heat() < PET_CLIMAX_HEAT);
        assert_eq!(b.pet_menu(), Some(PetPulse::Climax));
        let peak = b.pet_heat();
        b.tick(PET_GLOW_HOLD_MS, &mut Vec::new());
        assert_eq!(b.pet_heat(), peak, "held after the climax");
        b.tick(1_000, &mut Vec::new());
        assert!((b.pet_heat() - (peak - PET_HEAT_DECAY_PER_S)).abs() < 1e-4);
        b.tick(10_000, &mut Vec::new());
        assert_eq!(b.pet_heat(), 0.0);
        assert_eq!(b.pet_sparkle(), 0.0);
        // A fresh episode starts from step 1 and can climax again: three quick menu pets.
        assert!(matches!(b.pet_menu(), Some(PetPulse::Warm { step: 1, .. })));
        assert!(matches!(b.pet_menu(), Some(PetPulse::Warm { step: 3, .. })));
        assert_eq!(b.pet_menu(), Some(PetPulse::Climax));
        assert_eq!(b.add_pet_heat(f32::NAN), None);
        assert_eq!(b.add_pet_heat(-1.0), None);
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
