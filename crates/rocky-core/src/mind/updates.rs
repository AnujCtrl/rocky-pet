//! What Rocky says about his own updates: an answer when the human asked for a check, and
//! one happy line when he wakes up on a new version. Nothing else ever; background checks
//! are silent (see [`crate::update::UpdateNews`]).

use crate::anim::AnimState;
use crate::update::UpdateNews;

/// The acknowledgement of "Check for updates"; the answer follows when GitHub has spoken.
pub const CHECKING: &str = "Rocky ask GitHub: is there newer Rocky, question?";

/// Rocky's words for `news`, and how he feels about it. All of it is good or neutral news:
/// nothing here asks the human to do something.
pub fn line(news: &UpdateNews) -> (String, AnimState) {
    match news {
        UpdateNews::Updated { version } => (
            format!("Rocky upgrade Rocky! Version {version} now! Good good good!"),
            AnimState::Excited,
        ),
        UpdateNews::UpToDate { version } => (
            format!("Version {version} is newest Rocky! Nothing to fix. Amaze!"),
            AnimState::Happy,
        ),
        UpdateNews::Ready { version } => (
            format!("New Rocky is ready! Version {version}! He wake up at next start. No hurry!"),
            AnimState::Excited,
        ),
        UpdateNews::ByHand { version } => (
            format!(
                "There is new Rocky! Version {version}! But Rocky not allowed to change own \
                 folder. Menu know where to get him!"
            ),
            AnimState::Curious,
        ),
        UpdateNews::Unreachable => (
            "GitHub not answer. Is okay! Rocky ask again another day.".to_owned(),
            AnimState::Curious,
        ),
        UpdateNews::Rejected => (
            "Rocky find new version, but it not pass inspection. Throw away! This Rocky still \
             good!"
                .to_owned(),
            AnimState::Curious,
        ),
        UpdateNews::HomeBuilt => (
            "This Rocky is home-built! Human engineer make him, so human engineer upgrade him!"
                .to_owned(),
            AnimState::Happy,
        ),
    }
}
