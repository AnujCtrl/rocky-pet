//! Questions, quotes and gifts from `assets/content.json`. **Owned by W2.**
//!
//! The schema is documented in `tools/export_content.py`, which also generates the file.
//!
//! * **Trivia** lists its right answer anywhere in `choices` (the Python app always put it
//!   first, so "click the first chip" always won). [`ContentDb::present_question`] shuffles
//!   trivia choices with the seeded RNG on every presentation and
//!   [`ContentDb::grade`] judges the answer by its *text*, never by its position.
//! * **Personal check-ins** carry `choice_reactions`, so "Tired" or "Not enough" water gets
//!   comfort instead of a cheerful "Good good good!".
//! * **Anti-repeat**: questions never repeat within the last 10 asked; quotes come from a
//!   rolling shuffle bag that also honours the last-10 rule (see [`ContentDb::pick_quote`]).

use serde::{Deserialize, Serialize};

use crate::anim::AnimState;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QuestionCategory {
    Trivia,
    Personal,
    Fun,
}

/// Something Rocky says and the emotion he shows while saying it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reaction {
    pub text: String,
    pub emotion: AnimState,
}

impl Reaction {
    pub fn new(text: impl Into<String>, emotion: AnimState) -> Self {
        Self {
            text: text.into(),
            emotion,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Question {
    pub text: String,
    pub category: QuestionCategory,
    pub choices: Vec<String>,
    /// The right answer for trivia; `None` when every answer is fine.
    #[serde(default)]
    pub correct_index: Option<usize>,
    /// Optional per-choice reaction (same length as `choices` when present).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choice_reactions: Vec<Reaction>,
}

impl Question {
    /// The text of the right answer, for trivia.
    pub fn correct_answer(&self) -> Option<&str> {
        self.correct_index
            .and_then(|i| self.choices.get(i))
            .map(String::as_str)
    }

    /// The authored reaction to the choice spelled `choice`, if any.
    pub fn reaction_for(&self, choice: &str) -> Option<&Reaction> {
        let i = self.choices.iter().position(|c| c == choice)?;
        self.choice_reactions.get(i)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Quote {
    pub text: String,
    pub emotion: AnimState,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gift {
    /// Stable slug stored in `BondData::favorite_gifts_found`.
    pub id: String,
    pub name: String,
    pub description: String,
    pub reaction_text: String,
    pub reaction_emotion: AnimState,
    /// One of Rocky's favourites (an extra-big reaction the first time).
    #[serde(default)]
    pub is_favorite: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentDb {
    pub schema_version: u32,
    pub questions: Vec<Question>,
    pub quotes: Vec<Quote>,
    pub gifts: Vec<Gift>,
}

/// A question as shown in the panel: its choices in display order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentedQuestion {
    /// Index into [`ContentDb::questions`].
    pub index: usize,
    pub text: String,
    pub category: QuestionCategory,
    /// The chip labels, in the order they are shown (shuffled for trivia).
    pub choices: Vec<String>,
}

/// How an answer went.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Trivia, right answer.
    Correct,
    /// Trivia, wrong answer; `answer` is the right one.
    Wrong { answer: String },
    /// A personal or fun question: every answer is a good answer.
    Shared,
}

/// The graded answer and what Rocky says about it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Graded {
    pub verdict: Verdict,
    /// The chosen choice's text.
    pub choice: String,
    /// The authored `choice_reactions` entry for this choice, if the question has one.
    pub reaction: Option<Reaction>,
}

/// How many of the most recent questions are never asked again (content.py's rule).
pub const QUESTION_NO_REPEAT: usize = 10;
/// The same last-N rule for quotes, on top of their shuffle bag.
pub const QUOTE_NO_REPEAT: usize = 10;
/// Gifts offered per gift panel (app.py showed four).
pub const GIFT_CHOICES: usize = 4;

impl ContentDb {
    /// The content embedded in the binary (`assets::CONTENT_JSON`).
    pub fn load() -> Self {
        Self::from_json(crate::assets::CONTENT_JSON).expect("embedded content.json is valid")
    }

    pub fn from_json(json: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(json)
    }

    pub fn gift_by_id(&self, id: &str) -> Option<&Gift> {
        self.gifts.iter().find(|g| g.id == id)
    }

    /// Index of the next question, never one of the last 10 asked (`recent`, most recent
    /// last); ports `ContentManager.get_random_question`.
    ///
    /// Stale indices (from an older content.json) are ignored. With 10 or fewer questions
    /// the window shrinks so there is always a choice, and the last one is never repeated
    /// back to back while there are two or more. Returns 0 when there are no questions.
    pub fn pick_question(&self, rng: &mut fastrand::Rng, recent: &[usize]) -> usize {
        let n = self.questions.len();
        let blocked = last_n_valid(recent, n, QUESTION_NO_REPEAT.min(n.saturating_sub(1)));
        pick_from(rng, (0..n).filter(|i| !blocked.contains(i)))
    }

    /// Index of the next quote, avoiding recent repeats.
    ///
    /// A rolling shuffle bag: the quotes said since the last repeat in `recent` (its
    /// longest run of distinct indices, read backwards) are out of the bag, so every quote
    /// gets its turn before any comes back. On top of that the last 10 quotes are never
    /// picked (the questions' rule), so there are no back-to-back repeats even across bag
    /// refills. Keep at least [`ContentDb::quote_memory`] entries of history, e.g. with
    /// [`ContentDb::remember_quote`]. Returns 0 when there are no quotes.
    pub fn pick_quote(&self, rng: &mut fastrand::Rng, recent: &[usize]) -> usize {
        let n = self.quotes.len();
        let last = last_n_valid(recent, n, QUOTE_NO_REPEAT.min(n.saturating_sub(1)));
        let mut said = vec![false; n];
        for &i in recent.iter().rev().filter(|&&i| i < n) {
            if std::mem::replace(&mut said[i], true) {
                break;
            }
        }
        let in_bag = |i: &usize| !said[*i] && !last.contains(i);
        if (0..n).any(|i| in_bag(&i)) {
            pick_from(rng, (0..n).filter(in_bag))
        } else {
            // The bag is empty: refill it with everything not said lately.
            pick_from(rng, (0..n).filter(|i| !last.contains(i)))
        }
    }

    /// History entries to keep for [`ContentDb::pick_quote`]: one full bag.
    pub fn quote_memory(&self) -> usize {
        self.quotes.len().max(QUOTE_NO_REPEAT)
    }

    /// Append `index` to the question history (most recent last), keeping the last 10.
    pub fn remember_question(&self, recent: &mut Vec<usize>, index: usize) {
        push_bounded(recent, index, QUESTION_NO_REPEAT);
    }

    /// Append `index` to the quote history, keeping [`ContentDb::quote_memory`] entries.
    pub fn remember_quote(&self, recent: &mut Vec<usize>, index: usize) {
        push_bounded(recent, index, self.quote_memory());
    }

    /// Show question `index`: trivia choices are shuffled by `rng` (a fresh order on every
    /// presentation); personal and fun choices keep their authored order, which often
    /// reads as a scale ("Happy!", "Okay", "Tired", "Stressed").
    ///
    /// Panics if `index` is out of range.
    pub fn present_question(&self, index: usize, rng: &mut fastrand::Rng) -> PresentedQuestion {
        let q = &self.questions[index];
        let mut choices = q.choices.clone();
        if q.category == QuestionCategory::Trivia {
            rng.shuffle(&mut choices);
        }
        PresentedQuestion {
            index,
            text: q.text.clone(),
            category: q.category,
            choices,
        }
    }

    /// Grade chip `shown` of a presented question against the right answer's text.
    /// `None` when `shown` is not a chip (or the question no longer exists).
    pub fn grade(&self, presented: &PresentedQuestion, shown: usize) -> Option<Graded> {
        let q = self.questions.get(presented.index)?;
        let choice = presented.choices.get(shown)?.clone();
        let verdict = match q.correct_answer() {
            None => Verdict::Shared,
            Some(answer) if answer == choice => Verdict::Correct,
            Some(answer) => Verdict::Wrong {
                answer: answer.to_owned(),
            },
        };
        Some(Graded {
            verdict,
            reaction: q.reaction_for(&choice).cloned(),
            choice,
        })
    }

    /// Up to [`GIFT_CHOICES`] distinct gift indices in a random order (app.py shuffled the
    /// gift list and showed the first four).
    pub fn pick_gifts(&self, rng: &mut fastrand::Rng) -> Vec<usize> {
        let mut all: Vec<usize> = (0..self.gifts.len()).collect();
        rng.shuffle(&mut all);
        all.truncate(GIFT_CHOICES);
        all
    }

    /// Problems that would make the content misbehave (empty pools, bad indices, missing
    /// or mismatched reactions, duplicates). Empty for a healthy file.
    pub fn problems(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.questions.is_empty() || self.quotes.is_empty() || self.gifts.is_empty() {
            problems.push("questions, quotes and gifts must all be non-empty".to_owned());
        }
        for q in &self.questions {
            if q.choices.len() < 2 {
                problems.push(format!("{:?} needs at least two choices", q.text));
            }
            if has_duplicates(q.choices.iter()) {
                problems.push(format!("{:?} repeats a choice", q.text));
            }
            match (q.category, q.correct_index) {
                (QuestionCategory::Trivia, None) => {
                    problems.push(format!("trivia {:?} has no right answer", q.text));
                }
                (_, Some(i)) if i >= q.choices.len() => {
                    problems.push(format!("{:?} has correct_index {i} out of range", q.text));
                }
                _ => {}
            }
            if !q.choice_reactions.is_empty() && q.choice_reactions.len() != q.choices.len() {
                problems.push(format!("{:?} has one reaction per choice missing", q.text));
            }
            if q.category == QuestionCategory::Personal && q.choice_reactions.is_empty() {
                problems.push(format!("check-in {:?} has no choice_reactions", q.text));
            }
        }
        let emotions = self
            .quotes
            .iter()
            .map(|q| q.emotion)
            .chain(self.gifts.iter().map(|g| g.reaction_emotion))
            .chain(
                self.questions
                    .iter()
                    .flat_map(|q| q.choice_reactions.iter().map(|r| r.emotion)),
            );
        for emotion in emotions {
            if !AnimState::EMOTIONS.contains(&emotion) {
                problems.push(format!("{emotion:?} is not an emotion"));
            }
        }
        if has_duplicates(self.questions.iter().map(|q| &q.text)) {
            problems.push("two questions share a text".to_owned());
        }
        if has_duplicates(self.quotes.iter().map(|q| &q.text)) {
            problems.push("two quotes share a text".to_owned());
        }
        if has_duplicates(self.gifts.iter().map(|g| &g.id)) {
            problems.push("two gifts share an id".to_owned());
        }
        problems
    }
}

/// The last `count` entries of `recent` that index into a pool of `n`.
fn last_n_valid(recent: &[usize], n: usize, count: usize) -> Vec<usize> {
    recent
        .iter()
        .rev()
        .filter(|&&i| i < n)
        .take(count)
        .copied()
        .collect()
}

/// A uniformly random element of `candidates` (0 when there are none).
fn pick_from(rng: &mut fastrand::Rng, candidates: impl Iterator<Item = usize>) -> usize {
    let candidates: Vec<usize> = candidates.collect();
    if candidates.is_empty() {
        0
    } else {
        candidates[rng.usize(..candidates.len())]
    }
}

fn push_bounded(recent: &mut Vec<usize>, index: usize, keep: usize) {
    recent.push(index);
    if recent.len() > keep {
        let extra = recent.len() - keep;
        recent.drain(..extra);
    }
}

fn has_duplicates<'a>(items: impl Iterator<Item = &'a String>) -> bool {
    let mut seen = std::collections::HashSet::new();
    items.into_iter().any(|s| !seen.insert(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_content_parses() {
        let db = ContentDb::load();
        assert_eq!(db.schema_version, 1);
        assert!(db.questions.len() >= 36, "{}", db.questions.len());
        assert!(db.quotes.len() >= 36, "{}", db.quotes.len());
        assert!(db.gifts.len() >= 10, "{}", db.gifts.len());
        let trivia = db
            .questions
            .iter()
            .filter(|q| q.category == QuestionCategory::Trivia);
        assert!(trivia.clone().count() >= 10 && trivia.clone().all(|q| q.correct_index.is_some()));
        for q in &db.questions {
            assert!(
                q.correct_index.is_none_or(|i| i < q.choices.len()),
                "{}",
                q.text
            );
        }
        assert!(
            db.quotes
                .iter()
                .all(|q| AnimState::EMOTIONS.contains(&q.emotion))
        );
        assert_eq!(
            db.gift_by_id("astrophage").map(|g| g.name.as_str()),
            Some("Astrophage")
        );
        assert_eq!(db.problems(), Vec::<String>::new());
    }

    #[test]
    fn optional_fields_parse() {
        let json = r#"{"schema_version": 1, "quotes": [], "questions": [{
            "text": "Q", "category": "fun", "choices": ["a", "b"],
            "choice_reactions": [{"text": "A!", "emotion": "happy"}, {"text": "B?", "emotion": "curious"}]
        }], "gifts": [{"id": "x", "name": "X", "description": "", "reaction_text": "",
            "reaction_emotion": "sad", "is_favorite": true}]}"#;
        let db = ContentDb::from_json(json).unwrap();
        assert_eq!(db.questions[0].correct_index, None);
        assert_eq!(
            db.questions[0].choice_reactions[1].emotion,
            AnimState::Curious
        );
        assert!(db.gifts[0].is_favorite);
    }

    #[test]
    fn helpers_never_panic_on_empty_pools() {
        let db = ContentDb {
            schema_version: 1,
            questions: vec![],
            quotes: vec![],
            gifts: vec![],
        };
        let mut rng = fastrand::Rng::with_seed(1);
        assert_eq!(db.pick_question(&mut rng, &[3, 4]), 0);
        assert_eq!(db.pick_quote(&mut rng, &[3, 4]), 0);
        assert!(db.pick_gifts(&mut rng).is_empty());
        assert!(!db.problems().is_empty());
    }

    #[test]
    fn push_bounded_keeps_the_newest() {
        let mut v = vec![1, 2, 3];
        push_bounded(&mut v, 4, 3);
        assert_eq!(v, [2, 3, 4]);
        let mut long: Vec<usize> = (0..20).collect();
        push_bounded(&mut long, 99, 5);
        assert_eq!(long, [16, 17, 18, 19, 99]);
    }
}
