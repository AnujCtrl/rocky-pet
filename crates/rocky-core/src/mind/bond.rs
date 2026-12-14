//! The friendship bond: points, levels, titles and streaks. **Owned by W2.**
//!
//! Zero guilt by design: points only ever go up. Nothing decays while the user is away
//! and nothing is taken for a wrong answer, a dismissed question or a missed reminder.
//! Five Eridian-flavoured tiers ([`TIERS`]) give the tray its title; crossing one makes
//! Rocky celebrate ([`FriendshipBond::level_up_message`]).

use crate::io::BondData;

/// `(minimum points, title)` per level; level 1 is the first entry.
pub const TIERS: [(u32, &str); 5] = [
    (0, "Strange Alien"),
    (15, "Question Friend"),
    (40, "Lab Partner"),
    (80, "Best Human"),
    (140, "Fist My Bump!"),
];

/// The highest level.
pub const MAX_LEVEL: u32 = TIERS.len() as u32;

/// Points for answering any question (sharing how you feel counts as much as knowing).
pub const ANSWER_POINTS: u32 = 1;
/// Extra points for a right trivia answer.
pub const TRIVIA_CORRECT_POINTS: u32 = 2;
/// Every this many right trivia answers in a row, Rocky does the "Fist my bump!" fanfare.
pub const STREAK_LENGTH: u32 = 3;
/// Extra points for each completed streak.
pub const STREAK_BONUS_POINTS: u32 = 5;
pub const GIFT_POINTS: u32 = 2;
/// Extra points the first time each favourite gift is discovered.
pub const FAVORITE_DISCOVERY_BONUS: u32 = 10;
pub const PET_POINTS: u32 = 1;
/// Pets inside this window after a rewarded pet are counted but earn no points, so
/// clicking "Pet" in a loop is not a points farm.
pub const PET_COOLDOWN_MS: u32 = 60_000;
pub const FOCUS_SESSION_POINTS: u32 = 8;

/// What one bond-changing moment produced, for the brain to celebrate.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BondOutcome {
    /// Points gained (0 when, e.g., a pet was still on cooldown).
    pub points: u32,
    /// The new level when this crossed a tier boundary.
    pub level_up: Option<u32>,
    /// `Some(n)` when a trivia streak reached a multiple of [`STREAK_LENGTH`] (`n` in a row).
    pub streak: Option<u32>,
    /// True the first time a favourite gift was given.
    pub favorite_discovered: bool,
}

/// Wraps the persisted [`BondData`] with the rules that change it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FriendshipBond {
    data: BondData,
    /// Time left before a pet earns points again (not persisted).
    pet_cooldown_ms: u32,
}

impl FriendshipBond {
    pub fn new(data: BondData) -> Self {
        Self {
            data,
            pet_cooldown_ms: 0,
        }
    }

    /// The counters to persist in `PersistedState::bond`.
    pub fn data(&self) -> &BondData {
        &self.data
    }

    pub fn points(&self) -> u32 {
        self.data.points
    }

    /// Current level, starting at 1.
    pub fn level(&self) -> u32 {
        level_for(self.data.points)
    }

    /// The tray / bubble title for the current level, e.g. "Best Human".
    pub fn title(&self) -> &'static str {
        title_for_level(self.level())
    }

    /// The tray line, e.g. "Lab Partner (Lv 3)".
    pub fn tray_title(&self) -> String {
        format!("{} (Lv {})", self.title(), self.level())
    }

    /// Points needed for the next tier, or `None` at the top.
    pub fn points_to_next_level(&self) -> Option<u32> {
        TIERS
            .get(self.level() as usize)
            .map(|&(min, _)| min - self.data.points)
    }

    /// Add `points`; returns the new level if this crossed a level boundary.
    pub fn award(&mut self, points: u32) -> Option<u32> {
        let before = self.level();
        self.data.points = self.data.points.saturating_add(points);
        let after = self.level();
        (after > before).then_some(after)
    }

    /// Advance the pet cooldown.
    pub fn tick(&mut self, dt_ms: u32) {
        self.pet_cooldown_ms = self.pet_cooldown_ms.saturating_sub(dt_ms);
    }

    /// A personal or fun question was answered.
    pub fn record_answer(&mut self) -> BondOutcome {
        self.outcome(ANSWER_POINTS)
    }

    /// A trivia question was answered. A wrong answer still earns the answer point; it only
    /// restarts the streak.
    pub fn record_trivia(&mut self, correct: bool) -> BondOutcome {
        if !correct {
            self.data.trivia_streak = 0;
            return self.outcome(ANSWER_POINTS);
        }
        let d = &mut self.data;
        d.trivia_correct = d.trivia_correct.saturating_add(1);
        d.trivia_streak = d.trivia_streak.saturating_add(1);
        d.best_streak = d.best_streak.max(d.trivia_streak);
        let streak = d.trivia_streak;
        let milestone = streak.is_multiple_of(STREAK_LENGTH);
        let bonus = if milestone { STREAK_BONUS_POINTS } else { 0 };
        let mut outcome = self.outcome(ANSWER_POINTS + TRIVIA_CORRECT_POINTS + bonus);
        outcome.streak = milestone.then_some(streak);
        outcome
    }

    /// Gift `gift_id` was given. The first delivery of a favourite unlocks it (stored in
    /// `favorite_gifts_found`) and earns the discovery bonus.
    pub fn record_gift(&mut self, gift_id: &str, is_favorite: bool) -> BondOutcome {
        self.data.gifts_given = self.data.gifts_given.saturating_add(1);
        let discovered = is_favorite && !self.has_found_favorite(gift_id);
        if discovered {
            self.data.favorite_gifts_found.push(gift_id.to_owned());
        }
        let bonus = if discovered {
            FAVORITE_DISCOVERY_BONUS
        } else {
            0
        };
        let mut outcome = self.outcome(GIFT_POINTS + bonus);
        outcome.favorite_discovered = discovered;
        outcome
    }

    /// True once favourite `gift_id` has been discovered.
    pub fn has_found_favorite(&self, gift_id: &str) -> bool {
        self.data.favorite_gifts_found.iter().any(|g| g == gift_id)
    }

    /// Rocky was petted. Every pet is counted; points come at most once per
    /// [`PET_COOLDOWN_MS`].
    pub fn record_pet(&mut self) -> BondOutcome {
        self.data.pets_count = self.data.pets_count.saturating_add(1);
        if self.pet_cooldown_ms > 0 {
            return BondOutcome::default();
        }
        self.pet_cooldown_ms = PET_COOLDOWN_MS;
        self.outcome(PET_POINTS)
    }

    /// A Pomodoro focus session ran to the end.
    pub fn record_focus_session(&mut self) -> BondOutcome {
        self.data.focus_sessions = self.data.focus_sessions.saturating_add(1);
        self.outcome(FOCUS_SESSION_POINTS)
    }

    fn outcome(&mut self, points: u32) -> BondOutcome {
        BondOutcome {
            points,
            level_up: self.award(points),
            ..BondOutcome::default()
        }
    }

    /// What Rocky says on reaching `level`.
    pub fn level_up_message(level: u32) -> String {
        let title = title_for_level(level);
        match level {
            0 | 1 => format!("We are {title}s! Good good good!"),
            MAX_LEVEL.. => "FIST MY BUMP! Top bond level! You and Rocky, friends forever! \
                 Amaze amaze amaze!"
                .to_owned(),
            _ => format!("Bond up! You are now Rocky's {title}! Good good good!"),
        }
    }
}

/// The level for a point total (1-based).
pub fn level_for(points: u32) -> u32 {
    TIERS.iter().filter(|&&(min, _)| points >= min).count() as u32
}

/// The title of `level` (clamped into 1..=[`MAX_LEVEL`]).
pub fn title_for_level(level: u32) -> &'static str {
    let i = level.clamp(1, MAX_LEVEL) as usize - 1;
    TIERS[i].1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiers_are_sorted_and_start_at_zero() {
        assert_eq!(TIERS[0].0, 0);
        assert!(TIERS.windows(2).all(|w| w[0].0 < w[1].0));
        assert_eq!(level_for(0), 1);
        assert_eq!(level_for(u32::MAX), MAX_LEVEL);
    }

    #[test]
    fn award_saturates() {
        let mut b = FriendshipBond::new(BondData {
            points: u32::MAX - 1,
            ..Default::default()
        });
        assert_eq!(b.award(10), None);
        assert_eq!(b.points(), u32::MAX);
        assert_eq!(b.points_to_next_level(), None);
    }
}
