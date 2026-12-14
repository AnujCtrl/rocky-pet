//! Questions, quotes and gifts from `assets/content.json`. **Owned by W2.**
//!
//! The schema is documented in `tools/export_content.py`. The optional fields
//! (`choice_reactions`, `is_favorite`) are for W2 to fill in.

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
    pub fn pick_question(&self, _rng: &mut fastrand::Rng, _recent: &[usize]) -> usize {
        todo!("W2: ContentDb::pick_question")
    }

    /// Index of the next quote, avoiding recent repeats.
    pub fn pick_quote(&self, _rng: &mut fastrand::Rng, _recent: &[usize]) -> usize {
        todo!("W2: ContentDb::pick_quote")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_content_parses() {
        let db = ContentDb::load();
        assert_eq!(db.schema_version, 1);
        assert_eq!(db.questions.len(), 27);
        assert_eq!(db.quotes.len(), 22);
        assert_eq!(db.gifts.len(), 10);
        let trivia = db
            .questions
            .iter()
            .filter(|q| q.category == QuestionCategory::Trivia);
        assert!(trivia.clone().count() == 10 && trivia.clone().all(|q| q.correct_index.is_some()));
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
}
