//! The friendship bond: points, levels, titles and streaks. **Owned by W2.**
//!
//! Zero guilt by design: points only ever go up. Nothing decays while the user is away
//! and nothing is taken for a wrong answer, a dismissed question or a missed reminder.
//! Five Eridian-flavoured tiers ([`TIERS`]) give the tray its title; crossing one makes
//! Rocky celebrate ([`FriendshipBond::level_up_message`]).
//!
//! # Trophies
//! The six collectibles on the shelf of Rocky's ship *Blip-A* ([`TrophyId`]) are earned
//! from these same counters by [`trophy_earned`], a pure function: `Pet` re-checks it after
//! every bond-changing moment and persists what unlocked, but the list can always be
//! rebuilt from [`BondData`] (so a lost or newer-version `unlocked_trophies` heals itself).
//! Like points, trophies never lock again.

use crate::io::{BondData, TrophyId, TrophyInfo};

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

    /// The point total at which the next tier starts, or `None` at the top.
    pub fn next_tier_points(&self) -> Option<u32> {
        TIERS.get(self.level() as usize).map(|&(min, _)| min)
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

    /// A Xenonite stunt was ridden to the end (the zipline, or the ladder onto the ship).
    /// It earns no points (watching is not work); it counts towards the Xenonite Prism.
    pub fn record_stunt(&mut self) -> BondOutcome {
        self.data.stunts_completed = self.data.stunts_completed.saturating_add(1);
        self.outcome(0)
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

/// The level of the "Question Friend" tier.
pub const QUESTION_FRIEND_LEVEL: u32 = 2;
/// The level of the "Lab Partner" tier.
pub const LAB_PARTNER_LEVEL: u32 = 3;
/// The level of the "Best Human" tier.
pub const BEST_HUMAN_LEVEL: u32 = 4;

/// Gift ids (content.json) that unlock trophies when first given as favourites.
pub const ASTROPHAGE_GIFT: &str = "astrophage";
pub const TAPE_MEASURE_GIFT: &str = "tape_measure";
pub const FRIENDSHIP_BADGE_GIFT: &str = "friendship_badge";

/// Has `data` earned trophy `id`? `favorites_total` is how many favourite gifts the
/// content has (all of them found unlocks the star chart; 0 never does).
pub fn trophy_earned(id: TrophyId, data: &BondData, favorites_total: u32) -> bool {
    let level = level_for(data.points);
    let found = |gift: &str| data.favorite_gifts_found.iter().any(|g| g == gift);
    let found_count = data.favorite_gifts_found.len() as u32;
    match id {
        TrophyId::AstrophageVial => found(ASTROPHAGE_GIFT) || found_count >= 1,
        TrophyId::XenonitePrism => level >= QUESTION_FRIEND_LEVEL || data.stunts_completed >= 1,
        TrophyId::TapeMeasure => found(TAPE_MEASURE_GIFT) || data.best_streak >= STREAK_LENGTH,
        TrophyId::HailMaryModel => level >= LAB_PARTNER_LEVEL || data.focus_sessions >= 1,
        TrophyId::FriendshipBadge => level >= BEST_HUMAN_LEVEL || found(FRIENDSHIP_BADGE_GIFT),
        TrophyId::EridianStarChart => {
            level >= MAX_LEVEL || (favorites_total > 0 && found_count >= favorites_total)
        }
    }
}

/// Every trophy `data` has earned, in shelf order.
pub fn earned_trophies(data: &BondData, favorites_total: u32) -> Vec<TrophyId> {
    TrophyId::ALL
        .into_iter()
        .filter(|&id| trophy_earned(id, data, favorites_total))
        .collect()
}

/// The trophy's name on the shelf.
pub const fn trophy_name(id: TrophyId) -> &'static str {
    match id {
        TrophyId::AstrophageVial => "Astrophage Vial",
        TrophyId::XenonitePrism => "Xenonite Prism",
        TrophyId::TapeMeasure => "Tape Measure",
        TrophyId::HailMaryModel => "Hail Mary Model",
        TrophyId::FriendshipBadge => "Friendship Badge",
        TrophyId::EridianStarChart => "Eridian Star Chart",
    }
}

/// How to earn the trophy (shown while it is locked).
pub const fn trophy_hint(id: TrophyId) -> &'static str {
    match id {
        TrophyId::AstrophageVial => "Find one of Rocky's favorite gifts",
        TrophyId::XenonitePrism => "Reach Question Friend, or watch a Xenonite stunt",
        TrophyId::TapeMeasure => "Gift a tape measure, or get 3 trivia right in a row",
        TrophyId::HailMaryModel => "Reach Lab Partner, or finish a focus sprint",
        TrophyId::FriendshipBadge => "Reach Best Human, or gift a friendship badge",
        TrophyId::EridianStarChart => "Reach Fist My Bump!, or find all 4 favorite gifts",
    }
}

/// Rocky's proud line about an unlocked trophy.
pub const fn trophy_quote(id: TrophyId) -> &'static str {
    match id {
        TrophyId::AstrophageVial => {
            "Astrophage! Tiny star-eater. Rocky keep it safe in jar. Very safe!"
        }
        TrophyId::XenonitePrism => "Xenonite! Strongest stuff. Rocky make anything from it. Amaze!",
        TrophyId::TapeMeasure => "Tape measure! Rocky measure everything twice. Good good good!",
        TrophyId::HailMaryModel => "Hail Mary! Your ship. Rocky make tiny copy. Is perfect!",
        TrophyId::FriendshipBadge => "Friendship badge! You and Rocky, team. Fist my bump!",
        TrophyId::EridianStarChart => "Star chart! Erid, Tau Ceti, Earth. All friends now. Amaze!",
    }
}

/// The shelf entry for `id`.
pub fn trophy_info(id: TrophyId, unlocked: bool) -> TrophyInfo {
    TrophyInfo {
        id,
        name: trophy_name(id).to_owned(),
        unlock_hint: trophy_hint(id).to_owned(),
        rocky_quote: trophy_quote(id).to_owned(),
        unlocked,
    }
}

/// The whole shelf, in [`TrophyId::ALL`] order, with `unlocked` marked.
pub fn trophy_shelf(unlocked: &[TrophyId]) -> Vec<TrophyInfo> {
    TrophyId::ALL
        .into_iter()
        .map(|id| trophy_info(id, unlocked.contains(&id)))
        .collect()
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
    fn tier_level_constants_match_the_titles() {
        assert_eq!(title_for_level(QUESTION_FRIEND_LEVEL), "Question Friend");
        assert_eq!(title_for_level(LAB_PARTNER_LEVEL), "Lab Partner");
        assert_eq!(title_for_level(BEST_HUMAN_LEVEL), "Best Human");
        assert_eq!(title_for_level(MAX_LEVEL), "Fist My Bump!");
    }

    #[test]
    fn a_fresh_bond_has_no_trophies_and_tiers_alone_earn_four() {
        assert!(earned_trophies(&BondData::default(), 4).is_empty());
        let top = BondData {
            points: TIERS[TIERS.len() - 1].0,
            ..Default::default()
        };
        // The vial and the tape measure have no tier route: gifts or a streak only.
        assert_eq!(
            earned_trophies(&top, 4),
            vec![
                TrophyId::XenonitePrism,
                TrophyId::HailMaryModel,
                TrophyId::FriendshipBadge,
                TrophyId::EridianStarChart,
            ]
        );
        let everything = BondData {
            best_streak: STREAK_LENGTH,
            favorite_gifts_found: vec![ASTROPHAGE_GIFT.to_owned()],
            ..top
        };
        assert_eq!(earned_trophies(&everything, 4), TrophyId::ALL.to_vec());
    }

    #[test]
    fn each_trophy_unlocks_by_either_route() {
        let earned = |data: &BondData, id| trophy_earned(id, data, 4);
        let at_level = |level: u32| BondData {
            points: TIERS[level as usize - 1].0,
            ..Default::default()
        };
        let gifts = |ids: &[&str]| BondData {
            favorite_gifts_found: ids.iter().map(|s| (*s).to_owned()).collect(),
            ..Default::default()
        };
        // Astrophage Vial: the astrophage gift, or any first favourite.
        assert!(earned(&gifts(&[ASTROPHAGE_GIFT]), TrophyId::AstrophageVial));
        assert!(earned(&gifts(&["xenonite"]), TrophyId::AstrophageVial));
        // Xenonite Prism: Question Friend, or one finished stunt.
        assert!(!earned(
            &at_level(QUESTION_FRIEND_LEVEL - 1),
            TrophyId::XenonitePrism
        ));
        assert!(earned(
            &at_level(QUESTION_FRIEND_LEVEL),
            TrophyId::XenonitePrism
        ));
        let stunt = BondData {
            stunts_completed: 1,
            ..Default::default()
        };
        assert!(earned(&stunt, TrophyId::XenonitePrism));
        // Tape Measure: the tape measure gift, or a 3x trivia streak (not 2x).
        assert!(earned(&gifts(&[TAPE_MEASURE_GIFT]), TrophyId::TapeMeasure));
        let streak = |n| BondData {
            best_streak: n,
            ..Default::default()
        };
        assert!(!earned(&streak(STREAK_LENGTH - 1), TrophyId::TapeMeasure));
        assert!(earned(&streak(STREAK_LENGTH), TrophyId::TapeMeasure));
        // Hail Mary Model: Lab Partner, or one focus sprint.
        assert!(!earned(
            &at_level(LAB_PARTNER_LEVEL - 1),
            TrophyId::HailMaryModel
        ));
        assert!(earned(
            &at_level(LAB_PARTNER_LEVEL),
            TrophyId::HailMaryModel
        ));
        let focus = BondData {
            focus_sessions: 1,
            ..Default::default()
        };
        assert!(earned(&focus, TrophyId::HailMaryModel));
        // Friendship Badge: Best Human, or the friendship badge gift.
        assert!(!earned(
            &at_level(BEST_HUMAN_LEVEL - 1),
            TrophyId::FriendshipBadge
        ));
        assert!(earned(
            &at_level(BEST_HUMAN_LEVEL),
            TrophyId::FriendshipBadge
        ));
        assert!(earned(
            &gifts(&[FRIENDSHIP_BADGE_GIFT]),
            TrophyId::FriendshipBadge
        ));
        // Eridian Star Chart: Fist My Bump!, or all four favourites (three is not enough).
        assert!(!earned(
            &at_level(MAX_LEVEL - 1),
            TrophyId::EridianStarChart
        ));
        assert!(earned(&at_level(MAX_LEVEL), TrophyId::EridianStarChart));
        let three = gifts(&[ASTROPHAGE_GIFT, TAPE_MEASURE_GIFT, FRIENDSHIP_BADGE_GIFT]);
        assert!(!earned(&three, TrophyId::EridianStarChart));
        let four = gifts(&[
            ASTROPHAGE_GIFT,
            TAPE_MEASURE_GIFT,
            FRIENDSHIP_BADGE_GIFT,
            "xenonite",
        ]);
        assert!(earned(&four, TrophyId::EridianStarChart));
        // With no favourites in the content, the gift route never unlocks it.
        assert!(!trophy_earned(
            TrophyId::EridianStarChart,
            &BondData::default(),
            0
        ));
    }

    #[test]
    fn the_shelf_lists_all_six_in_order_with_their_lock_state() {
        let shelf = trophy_shelf(&[TrophyId::TapeMeasure]);
        assert_eq!(shelf.len(), 6);
        for (info, id) in shelf.iter().zip(TrophyId::ALL) {
            assert_eq!(info.id, id);
            assert_eq!(info.unlocked, id == TrophyId::TapeMeasure);
            assert!(!info.name.is_empty() && !info.unlock_hint.is_empty());
            assert!(!info.rocky_quote.is_empty());
        }
    }

    #[test]
    fn next_tier_points_is_the_next_threshold() {
        assert_eq!(FriendshipBond::default().next_tier_points(), Some(15));
        let b = FriendshipBond::new(BondData {
            points: 52,
            ..Default::default()
        });
        assert_eq!(b.next_tier_points(), Some(80));
        assert_eq!(b.points_to_next_level(), Some(28));
        let top = FriendshipBond::new(BondData {
            points: 500,
            ..Default::default()
        });
        assert_eq!(top.next_tier_points(), None);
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
