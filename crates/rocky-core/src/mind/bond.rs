//! The friendship bond: points, levels, titles and streaks. **Owned by W2.**

use crate::io::BondData;

/// Wraps the persisted [`BondData`] with the rules that change it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FriendshipBond {
    data: BondData,
}

impl FriendshipBond {
    pub fn new(data: BondData) -> Self {
        Self { data }
    }

    /// The counters to persist in `PersistedState::bond`.
    pub fn data(&self) -> &BondData {
        &self.data
    }

    /// Current level, starting at 1.
    pub fn level(&self) -> u32 {
        todo!("W2: FriendshipBond::level")
    }

    /// The tray / bubble title for the current level, e.g. "Best Friends".
    pub fn title(&self) -> &'static str {
        todo!("W2: FriendshipBond::title")
    }

    /// Add `points`; returns the new level if this crossed a level boundary.
    pub fn award(&mut self, _points: u32) -> Option<u32> {
        todo!("W2: FriendshipBond::award")
    }
}
