//! W2 integration tests: hotkeys (port of `tests/test_hotkey.py`), content (port of
//! `tests/test_content.py` plus the trivia-shuffle fix and empathetic check-ins), settings
//! (port of `tests/test_settings.py`), the friendship bond, the Pomodoro companion, the
//! brain, and end-to-end `Pet` event flows driven through `ScriptedBody`.

use std::collections::{HashMap, HashSet};

use rocky_core::anim::{AnimKey, AnimState, Sound};
use rocky_core::body::{BodyCommand, BodyEvent};
use rocky_core::geom::{IRect, IVec2, Monitor, Vec2};
use rocky_core::io::{
    BondData, Input, MenuCmd, Output, PanelModel, PersistedState, Prop, TrophyId,
};
use rocky_core::mind::bond::{self, FriendshipBond};
use rocky_core::mind::brain::{self, Brain, BrainEvent, BrainState, lines};
use rocky_core::mind::companion::{CompanionEvent, CompanionManager, FocusPhase};
use rocky_core::mind::content::{ContentDb, QuestionCategory, Verdict};
use rocky_core::mind::hotkey::{
    self, HOTKEYF_ALT, HOTKEYF_CONTROL, HOTKEYF_EXT, HOTKEYF_SHIFT, MOD_ALT, MOD_CONTROL,
    MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, Modifiers, from_hotkey_control, normalize_hotkey,
    parse_hotkey, to_hotkey_control, to_win32_hotkey, validate_hotkey,
};
use rocky_core::pet::{AWAKE_HZ, LOW_POWER_HZ, Pet, ScriptedBody, WELCOME_BACK_AFTER_S};
use rocky_core::settings::Settings;

// =====================================================================================
// Hotkeys: port of tests/test_hotkey.py (parse / normalize / win32 + typing hijack)
// =====================================================================================

fn mods(names: &[&str]) -> Modifiers {
    let mut m = Modifiers::default();
    for n in names {
        match *n {
            "ctrl" => m.ctrl = true,
            "alt" => m.alt = true,
            "shift" => m.shift = true,
            "meta" => m.meta = true,
            other => panic!("bad modifier {other}"),
        }
    }
    m
}

#[test]
fn parse_hotkey_valid() {
    let cases: &[(&str, &[&str], &str)] = &[
        ("Ctrl+Shift+R", &["ctrl", "shift"], "r"),
        ("Alt+F1", &["alt"], "f1"),
        ("Alt+F12", &["alt"], "f12"),
        ("Meta+Space", &["meta"], "space"),
        ("Meta+Shift+Space", &["meta", "shift"], "space"),
        ("Ctrl+1", &["ctrl"], "1"),
        ("  ctrl + SHIFT + r ", &["ctrl", "shift"], "r"),
        ("ctrl+shift+R", &["ctrl", "shift"], "r"),
        (
            "Meta+Ctrl+Alt+Shift+Z",
            &["meta", "ctrl", "alt", "shift"],
            "z",
        ),
        ("Control+Win+A", &["ctrl", "meta"], "a"),
        ("Super+Tab", &["meta"], "tab"),
        ("F5", &[], "f5"),
        // Qt's own spellings (QKeySequence.toString) and their long forms
        ("Ctrl+Esc", &["ctrl"], "escape"),
        ("Ctrl+Escape", &["ctrl"], "escape"),
        ("Ctrl+Del", &["ctrl"], "delete"),
        ("Ctrl+PgUp", &["ctrl"], "pageup"),
        ("Ctrl+PgDown", &["ctrl"], "pagedown"),
        ("Ctrl+Return", &["ctrl"], "return"),
        ("Ctrl+Enter", &["ctrl"], "enter"),
        ("Alt+Left", &["alt"], "left"),
    ];
    for &(sequence, m, key) in cases {
        let parsed = parse_hotkey(sequence).unwrap_or_else(|e| panic!("{sequence}: {e}"));
        assert_eq!(parsed.modifiers, mods(m), "{sequence}");
        assert_eq!(parsed.key, key, "{sequence}");
    }
}

#[test]
fn parse_hotkey_returns_independent_modifier_flags() {
    // Python returned a set; Rust returns flags that ignore order and duplicates.
    let a = parse_hotkey("Ctrl+Shift+R").unwrap();
    let b = parse_hotkey("Shift+Ctrl+Ctrl+R").unwrap();
    assert_eq!(a, b);
    assert!(a.modifiers.ctrl && a.modifiers.shift && !a.modifiers.alt && !a.modifiers.meta);
}

#[test]
fn parse_hotkey_invalid_is_an_error() {
    for sequence in [
        "",
        "   ",
        "Ctrl+",
        "+R",
        "Ctrl+InvalidKeyName",
        "Ctrl+Shift",     // modifiers only, no key
        "Ctrl+A+B",       // two keys
        "R+Ctrl",         // key before modifier
        "Ctrl+K, Ctrl+C", // multi-chord sequence from a key-sequence editor
        "Ctrl++",         // punctuation keys are not supported
        "Ctrl+,",
        "Ctrl+Shift+!",
        "Hyper+R", // unknown modifier
        "Ctrl+F0",
        "Ctrl+F25",
    ] {
        let err = parse_hotkey(sequence).expect_err(sequence);
        assert!(!err.to_string().is_empty(), "{sequence}");
    }
}

#[test]
fn parse_hotkey_errors_explain_the_problem() {
    let msg = |s: &str| parse_hotkey(s).unwrap_err().0;
    assert!(msg("").contains("empty"));
    assert!(msg("Ctrl+K, Ctrl+C").contains("multi-key"));
    assert!(msg("Ctrl+Shift").contains("no key"));
    assert!(msg("Ctrl+").contains("missing a key"));
    assert!(msg("Ctrl+A+B").contains("exactly one key"));
    assert!(msg("Hyper+R").contains("unknown modifier"));
    assert!(msg("Ctrl+Nope").contains("unsupported key"));
}

#[test]
fn normalize_hotkey_produces_qt_canonical_text() {
    for (sequence, expected) in [
        ("shift+ctrl+r", "Ctrl+Shift+R"),
        ("  ctrl + alt + escape ", "Ctrl+Alt+Esc"),
        ("alt+pageup", "Alt+PgUp"),
        ("win+space", "Meta+Space"),
        ("shift+alt+ctrl+meta+f1", "Meta+Ctrl+Alt+Shift+F1"),
    ] {
        assert_eq!(normalize_hotkey(sequence).unwrap(), expected, "{sequence}");
    }
}

#[test]
fn normalize_round_trips_qkeysequence_text() {
    // What QKeySequence(Ctrl|Shift|key).toString() writes for R, 5, F12, Space, Escape,
    // Delete, PageDown, Return and Left.
    for text in [
        "Ctrl+Shift+R",
        "Ctrl+Shift+5",
        "Ctrl+Shift+F12",
        "Ctrl+Shift+Space",
        "Ctrl+Shift+Esc",
        "Ctrl+Shift+Del",
        "Ctrl+Shift+PgDown",
        "Ctrl+Shift+Return",
        "Ctrl+Shift+Left",
    ] {
        assert_eq!(normalize_hotkey(text).unwrap(), text);
        assert_eq!(normalize_hotkey(&text.to_lowercase()).unwrap(), text);
    }
}

#[test]
fn to_win32_hotkey_modifiers_and_vk() {
    for (sequence, expected) in [
        ("Ctrl+Shift+R", (0x0006, 0x52)),
        ("Alt+F1", (0x0001, 0x70)),
        ("Alt+F12", (0x0001, 0x7B)),
        ("Meta+Space", (0x0008, 0x20)),
        ("Meta+Shift+Space", (0x000C, 0x20)),
        ("Ctrl+1", (0x0002, 0x31)),
        ("Ctrl+Alt+Shift+Meta+A", (0x000F, 0x41)),
        ("F9", (0x0000, 0x78)),
    ] {
        assert_eq!(
            to_win32_hotkey(sequence, false).unwrap(),
            expected,
            "{sequence}"
        );
    }
}

#[test]
fn to_win32_hotkey_norepeat_adds_flag() {
    assert_eq!(
        to_win32_hotkey("Ctrl+Shift+R", true).unwrap(),
        (0x4006, 0x52)
    );
    assert_eq!(MOD_NOREPEAT, 0x4000);
}

#[test]
fn to_win32_hotkey_letters() {
    for i in 0..26u8 {
        let letter = (b'A' + i) as char;
        let vk = 0x41 + u32::from(i);
        assert_eq!(
            to_win32_hotkey(&format!("Ctrl+{letter}"), false).unwrap(),
            (0x0002, vk)
        );
        assert_eq!(
            to_win32_hotkey(&format!("Ctrl+{}", letter.to_ascii_lowercase()), false).unwrap(),
            (0x0002, vk)
        );
    }
}

#[test]
fn to_win32_hotkey_digits() {
    for i in 0..10u32 {
        assert_eq!(
            to_win32_hotkey(&format!("Alt+{i}"), false).unwrap(),
            (0x0001, 0x30 + i)
        );
    }
}

#[test]
fn to_win32_hotkey_function_keys() {
    for n in 1..=24u32 {
        assert_eq!(
            to_win32_hotkey(&format!("Ctrl+F{n}"), false).unwrap(),
            (0x0002, 0x70 + n - 1)
        );
    }
}

#[test]
fn to_win32_hotkey_named_keys() {
    for (key, vk) in [
        ("Space", 0x20),
        ("Tab", 0x09),
        ("Return", 0x0D),
        ("Enter", 0x0D),
        ("Esc", 0x1B),
        ("Escape", 0x1B),
        ("Backspace", 0x08),
        ("Left", 0x25),
        ("Up", 0x26),
        ("Right", 0x27),
        ("Down", 0x28),
        ("Ins", 0x2D),
        ("Del", 0x2E),
        ("Home", 0x24),
        ("End", 0x23),
        ("PgUp", 0x21),
        ("PgDown", 0x22),
        ("Print", 0x2C),
        ("Pause", 0x13),
    ] {
        assert_eq!(
            to_win32_hotkey(&format!("Ctrl+{key}"), false).unwrap(),
            (0x0002, vk),
            "{key}"
        );
    }
}

#[test]
fn to_win32_hotkey_invalid_is_an_error() {
    assert!(to_win32_hotkey("Ctrl+Nope", false).is_err());
}

#[test]
fn invalid_hotkeys_never_reach_the_os() {
    for bad in ["", "Ctrl+", "Ctrl+Nope", "Ctrl+K, Ctrl+C"] {
        assert!(to_win32_hotkey(bad, true).is_err(), "{bad}");
        assert!(validate_hotkey(bad).is_err(), "{bad}");
    }
}

#[test]
fn hotkeys_that_would_hijack_typing_are_refused() {
    for unsafe_key in ["R", "Shift+R", "Space", "Shift+Left", "Esc"] {
        let err = to_win32_hotkey(unsafe_key, true).expect_err(unsafe_key);
        assert!(err.0.contains("Ctrl"), "{unsafe_key}: {err}");
        assert!(validate_hotkey(unsafe_key).is_err(), "{unsafe_key}");
        // Still a well-formed key combination: only registering it is refused.
        assert!(normalize_hotkey(unsafe_key).is_ok(), "{unsafe_key}");
    }
}

#[test]
fn function_keys_and_real_modifiers_are_allowed() {
    for ok in ["F9", "Shift+F5", "Alt+R", "Meta+1", "F24"] {
        assert!(to_win32_hotkey(ok, true).is_ok(), "{ok}");
        assert_eq!(validate_hotkey(ok).unwrap(), normalize_hotkey(ok).unwrap());
    }
}

#[test]
fn win32_modifier_constants_match_register_hotkey() {
    assert_eq!((MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN), (1, 2, 4, 8));
    assert_eq!(
        (HOTKEYF_SHIFT, HOTKEYF_CONTROL, HOTKEYF_ALT, HOTKEYF_EXT),
        (1, 2, 4, 8)
    );
}

#[test]
fn hotkey_control_swaps_shift_and_alt_bits() {
    // HKM_GETHOTKEY: high byte HOTKEYF_*, low byte vk.
    let packed = u16::from_le_bytes([0x70, HOTKEYF_ALT]);
    assert_eq!(from_hotkey_control(packed).unwrap(), "Alt+F1");
    assert_eq!(to_win32_hotkey("Alt+F1", false).unwrap().0, MOD_ALT);
    assert_eq!(to_hotkey_control("Alt+F1").unwrap(), packed);
    let shift = u16::from_le_bytes([0x52, HOTKEYF_SHIFT | HOTKEYF_CONTROL]);
    assert_eq!(from_hotkey_control(shift).unwrap(), "Ctrl+Shift+R");
    assert_eq!(to_hotkey_control("ctrl+shift+r").unwrap(), shift);
}

#[test]
fn hotkey_control_round_trips_every_non_meta_hotkey() {
    let mut keys: Vec<String> = ('A'..='Z').chain('0'..='9').map(String::from).collect();
    keys.extend((1..=24).map(|n| format!("F{n}")));
    keys.extend(
        [
            "Space",
            "Tab",
            "Return",
            "Enter",
            "Esc",
            "Backspace",
            "Ins",
            "Del",
            "Home",
            "End",
            "PgUp",
            "PgDown",
            "Left",
            "Up",
            "Right",
            "Down",
            "Print",
            "Pause",
        ]
        .map(String::from),
    );
    for key in keys {
        for prefix in ["", "Ctrl+", "Alt+", "Ctrl+Alt+Shift+"] {
            let text = format!("{prefix}{key}");
            let packed = to_hotkey_control(&text).unwrap();
            assert_eq!(from_hotkey_control(packed).unwrap(), text, "{packed:#06x}");
        }
    }
}

#[test]
fn hotkey_control_marks_extended_keys() {
    let ext = |s: &str| to_hotkey_control(s).unwrap().to_le_bytes()[1] & HOTKEYF_EXT != 0;
    assert!(ext("Ctrl+Del") && ext("Ctrl+Left") && ext("Ctrl+PgUp") && ext("Ctrl+Enter"));
    assert!(!ext("Ctrl+Return") && !ext("Ctrl+R") && !ext("Ctrl+F1"));
}

#[test]
fn hotkey_control_errors() {
    assert!(
        to_hotkey_control("Meta+R")
            .unwrap_err()
            .0
            .contains("Windows key")
    );
    assert!(to_hotkey_control("Ctrl+Nope").is_err());
    assert!(from_hotkey_control(0).is_err(), "no key");
    let ctrl_only = u16::from_le_bytes([0x11, HOTKEYF_CONTROL]);
    assert!(
        from_hotkey_control(ctrl_only)
            .unwrap_err()
            .0
            .contains("no key")
    );
    let oem = u16::from_le_bytes([0xBA, HOTKEYF_CONTROL]); // VK_OEM_1 (;)
    assert!(from_hotkey_control(oem).is_err());
}

#[test]
fn parsed_hotkey_helpers() {
    let p = parse_hotkey("shift+alt+delete").unwrap();
    assert_eq!(p.canonical(), "Alt+Shift+Del");
    assert_eq!(p.to_string(), "Alt+Shift+Del");
    assert_eq!(p.vk(), 0x2E);
    assert!(!p.is_function_key());
    assert!(parse_hotkey("F12").unwrap().is_function_key());
    assert!(
        hotkey::parse_hotkey("R")
            .unwrap()
            .check_not_typing_key()
            .is_err()
    );
}

// =====================================================================================
// Content: port of tests/test_content.py + the new rules
// =====================================================================================

fn db() -> ContentDb {
    ContentDb::load()
}

#[test]
fn content_manager_has_enough_of_everything() {
    let db = db();
    assert!(db.questions.len() >= 36, "{} questions", db.questions.len());
    assert!(db.quotes.len() >= 36, "{} quotes", db.quotes.len());
    assert!(db.gifts.len() >= 10, "{} gifts", db.gifts.len());
    assert!(db.questions.iter().all(|q| q.choices.len() >= 2));
    assert_eq!(db.problems(), Vec::<String>::new());
}

#[test]
fn questions_have_all_categories() {
    let cats: HashSet<_> = db().questions.iter().map(|q| q.category).collect();
    for c in [
        QuestionCategory::Trivia,
        QuestionCategory::Personal,
        QuestionCategory::Fun,
    ] {
        assert!(cats.contains(&c), "{c:?}");
    }
}

#[test]
fn every_personal_check_in_has_one_reaction_per_choice() {
    for q in db()
        .questions
        .iter()
        .filter(|q| q.category == QuestionCategory::Personal)
    {
        assert_eq!(q.choice_reactions.len(), q.choices.len(), "{}", q.text);
        assert!(q.correct_index.is_none(), "{}", q.text);
    }
}

#[test]
fn hard_answers_get_comfort_not_cheering() {
    let db = db();
    let hard = [
        ("How you feel today, friend?", "Tired"),
        ("How you feel today, friend?", "Stressed"),
        ("You sleep good last night?", "Bad sleep"),
        ("You drink water? Water important!", "Not enough"),
        ("You take break today? Rest important!", "Too busy"),
        ("You eat good food today?", "No appetite"),
        ("Anything bother you today, friend?", "Big thing"),
    ];
    for (question, answer) in hard {
        let q = db.questions.iter().find(|q| q.text == question).unwrap();
        let r = q.reaction_for(answer).unwrap();
        assert_ne!(r.emotion, AnimState::Excited, "{answer}");
        assert!(
            !r.text.starts_with("Good good good") && !r.text.contains("Amaze"),
            "{answer}: {}",
            r.text
        );
    }
    let tired = db
        .questions
        .iter()
        .find(|q| q.text == "How you feel today, friend?")
        .unwrap()
        .reaction_for("Tired")
        .unwrap();
    assert!(tired.text.contains("rest") && tired.text.contains("break"));
}

#[test]
fn texts_choices_and_ids_are_unique() {
    let db = db();
    let texts: HashSet<_> = db.questions.iter().map(|q| &q.text).collect();
    assert_eq!(texts.len(), db.questions.len());
    let quotes: HashSet<_> = db.quotes.iter().map(|q| &q.text).collect();
    assert_eq!(quotes.len(), db.quotes.len());
    let ids: HashSet<_> = db.gifts.iter().map(|g| &g.id).collect();
    assert_eq!(ids.len(), db.gifts.len());
    for q in &db.questions {
        let c: HashSet<_> = q.choices.iter().collect();
        assert_eq!(c.len(), q.choices.len(), "{}", q.text);
    }
}

#[test]
fn gifts_have_tooltips_and_four_secret_favourites() {
    let db = db();
    assert!(db.gifts.iter().all(|g| !g.description.is_empty()));
    let favs: HashSet<_> = db
        .gifts
        .iter()
        .filter(|g| g.is_favorite)
        .map(|g| g.id.as_str())
        .collect();
    assert_eq!(
        favs,
        HashSet::from(["astrophage", "xenonite", "tape_measure", "friendship_badge"])
    );
    for confused in ["coffee_mug", "rubber_duck"] {
        let g = db.gift_by_id(confused).unwrap();
        assert!(!g.is_favorite && g.reaction_emotion == AnimState::Curious);
    }
}

#[test]
fn random_question_avoids_repeats() {
    let db = db();
    let mut rng = fastrand::Rng::with_seed(5);
    let mut recent = Vec::new();
    let mut seen = HashSet::new();
    for _ in 0..10 {
        let i = db.pick_question(&mut rng, &recent);
        db.remember_question(&mut recent, i);
        seen.insert(i);
    }
    assert!(seen.len() >= 8, "content.py's test: {}", seen.len());
    assert_eq!(seen.len(), 10, "in fact never within the last 10");
}

#[test]
fn pick_question_never_returns_one_of_the_last_ten() {
    let db = db();
    for seed in 0..50 {
        let mut rng = fastrand::Rng::with_seed(seed);
        let mut recent: Vec<usize> = Vec::new();
        for _ in 0..200 {
            let i = db.pick_question(&mut rng, &recent);
            assert!(i < db.questions.len());
            assert!(
                !recent.iter().rev().take(10).any(|&r| r == i),
                "seed {seed}"
            );
            db.remember_question(&mut recent, i);
            assert!(recent.len() <= 10);
        }
    }
}

#[test]
fn pick_question_ignores_stale_history_and_tiny_pools() {
    let db = db();
    let mut rng = fastrand::Rng::with_seed(1);
    let stale = [999, 1000, 12_345];
    let i = db.pick_question(&mut rng, &stale);
    assert!(i < db.questions.len());

    let mut tiny = db.clone();
    tiny.questions.truncate(2);
    let mut recent = Vec::new();
    let mut last = None;
    for _ in 0..50 {
        let i = tiny.pick_question(&mut rng, &recent);
        assert_ne!(
            Some(i),
            last,
            "no back-to-back repeat even with two questions"
        );
        tiny.remember_question(&mut recent, i);
        last = Some(i);
    }
}

#[test]
fn quotes_come_from_a_shuffle_bag() {
    let db = db();
    let n = db.quotes.len();
    let mut rng = fastrand::Rng::with_seed(9);
    let mut recent = Vec::new();
    let mut first_bag = HashSet::new();
    for _ in 0..n {
        let i = db.pick_quote(&mut rng, &recent);
        assert!(first_bag.insert(i), "a quote repeated inside the first bag");
        db.remember_quote(&mut recent, i);
    }
    assert_eq!(first_bag.len(), n, "every quote said once per bag");
    assert!(recent.len() <= db.quote_memory());
}

#[test]
fn quotes_never_repeat_within_ten_or_back_to_back() {
    let db = db();
    for seed in 0..20 {
        let mut rng = fastrand::Rng::with_seed(seed);
        let mut recent = Vec::new();
        let mut history = Vec::new();
        for _ in 0..500 {
            let i = db.pick_quote(&mut rng, &recent);
            assert!(
                !history.iter().rev().take(10).any(|&h| h == i),
                "seed {seed}: quote {i} repeated within 10"
            );
            history.push(i);
            db.remember_quote(&mut recent, i);
        }
        // Over 500 picks every quote gets plenty of turns (no starvation).
        let counts = history.iter().fold(HashMap::new(), |mut m, &i| {
            *m.entry(i).or_insert(0) += 1;
            m
        });
        assert_eq!(counts.len(), db.quotes.len());
        assert!(counts.values().all(|&c| c >= 5), "{counts:?}");
    }
}

#[test]
fn trivia_choices_are_shuffled_on_every_presentation() {
    let db = db();
    let (index, q) = db
        .questions
        .iter()
        .enumerate()
        .find(|(_, q)| q.category == QuestionCategory::Trivia)
        .unwrap();
    let answer = q.correct_answer().unwrap();
    let mut rng = fastrand::Rng::with_seed(42);
    let mut positions = HashSet::new();
    for _ in 0..200 {
        let shown = db.present_question(index, &mut rng);
        let mut sorted = shown.choices.clone();
        sorted.sort();
        let mut original = q.choices.clone();
        original.sort();
        assert_eq!(sorted, original, "same choices, new order");
        positions.insert(shown.choices.iter().position(|c| c == answer).unwrap());
    }
    assert_eq!(positions.len(), 4, "the right answer lands in every slot");
}

#[test]
fn trivia_presentation_is_deterministic_per_seed() {
    let db = db();
    let present = |seed| {
        let mut rng = fastrand::Rng::with_seed(seed);
        (0..db.questions.len())
            .map(|i| db.present_question(i, &mut rng).choices)
            .collect::<Vec<_>>()
    };
    assert_eq!(present(3), present(3));
    assert_ne!(present(3), present(4));
}

#[test]
fn trivia_is_graded_by_answer_text_not_position() {
    let db = db();
    let mut rng = fastrand::Rng::with_seed(8);
    for (index, q) in db.questions.iter().enumerate() {
        if q.category != QuestionCategory::Trivia {
            continue;
        }
        let answer = q.correct_answer().unwrap();
        for _ in 0..5 {
            let shown = db.present_question(index, &mut rng);
            for (chip, label) in shown.choices.iter().enumerate() {
                let graded = db.grade(&shown, chip).unwrap();
                assert_eq!(&graded.choice, label);
                if label == answer {
                    assert_eq!(graded.verdict, Verdict::Correct);
                } else {
                    assert_eq!(
                        graded.verdict,
                        Verdict::Wrong {
                            answer: answer.to_owned()
                        }
                    );
                }
            }
            assert!(db.grade(&shown, shown.choices.len()).is_none());
        }
    }
}

#[test]
fn check_ins_keep_their_order_and_share_their_reaction() {
    let db = db();
    let mut rng = fastrand::Rng::with_seed(2);
    let (index, q) = db
        .questions
        .iter()
        .enumerate()
        .find(|(_, q)| q.text == "How you feel today, friend?")
        .unwrap();
    for _ in 0..10 {
        let shown = db.present_question(index, &mut rng);
        assert_eq!(shown.choices, q.choices, "a feelings scale is not shuffled");
    }
    let shown = db.present_question(index, &mut rng);
    let graded = db.grade(&shown, 2).unwrap();
    assert_eq!(graded.verdict, Verdict::Shared);
    assert_eq!(graded.choice, "Tired");
    assert_eq!(graded.reaction.unwrap().emotion, AnimState::Sad);
}

#[test]
fn gift_panel_offers_four_distinct_gifts() {
    let db = db();
    let mut rng = fastrand::Rng::with_seed(4);
    let mut all = HashSet::new();
    for _ in 0..100 {
        let picks = db.pick_gifts(&mut rng);
        assert_eq!(picks.len(), 4);
        assert_eq!(picks.iter().collect::<HashSet<_>>().len(), 4);
        all.extend(picks);
    }
    assert_eq!(all.len(), db.gifts.len(), "every gift shows up eventually");
}

#[test]
fn malformed_content_is_an_error() {
    assert!(ContentDb::from_json("{").is_err());
    assert!(ContentDb::from_json(r#"{"schema_version": 1}"#).is_err());
}

// =====================================================================================
// Settings: port of tests/test_settings.py + validation
// =====================================================================================

#[test]
fn default_settings() {
    let s = Settings::default();
    assert_eq!(s.hotkey, "Ctrl+Shift+R");
    assert_eq!(s.volume, 0.7);
    assert_eq!(s.interaction_interval_s, 120);
    assert!(PersistedState::default().first_run);
}

#[test]
fn settings_save_and_load() {
    let s = Settings {
        hotkey: "Ctrl+Alt+R".into(),
        volume: 0.5,
        ..Default::default()
    };
    let loaded = Settings::from_json_lossy(&s.to_json_pretty());
    assert_eq!(loaded.hotkey, "Ctrl+Alt+R");
    assert_eq!(loaded.volume, 0.5);
    let state = PersistedState {
        first_run: false,
        ..Default::default()
    };
    assert!(!PersistedState::from_json_lossy(&state.to_json_pretty()).first_run);
}

#[test]
fn corrupt_settings_use_defaults() {
    assert_eq!(
        Settings::from_json_lossy("not json{{{"),
        Settings::default()
    );
    assert_eq!(Settings::from_json_lossy("[]"), Settings::default());
    assert_eq!(Settings::from_json_lossy("42"), Settings::default());
}

#[test]
fn missing_settings_keys_use_defaults() {
    let s = Settings::from_json_lossy(r#"{"hotkey": "Ctrl+F12"}"#);
    assert_eq!(s.hotkey, "Ctrl+F12");
    assert_eq!(s.volume, 0.7);
}

#[test]
fn settings_hotkey_is_canonicalized() {
    let s = Settings::from_json_lossy(r#"{"hotkey": "shift+ctrl+r"}"#);
    assert_eq!(s.hotkey, "Ctrl+Shift+R");
    let s = Settings::from_json_lossy(r#"{"hotkey": "  alt + pgup "}"#);
    assert_eq!(s.hotkey, "Alt+PgUp");
}

#[test]
fn settings_hotkey_that_cannot_register_falls_back() {
    for bad in ["R", "Shift+Space", "Ctrl+", "Ctrl+K, Ctrl+C", "Hyper+X", ""] {
        let json = format!(r#"{{"hotkey": {bad:?}}}"#);
        assert_eq!(
            Settings::from_json_lossy(&json).hotkey,
            "Ctrl+Shift+R",
            "{bad}"
        );
    }
    let s = Settings {
        hotkey: 42.to_string(),
        ..Default::default()
    };
    assert_eq!(s.clamped().hotkey, Settings::DEFAULT_HOTKEY);
}

#[test]
fn settings_numbers_are_clamped_from_json() {
    let s = Settings::from_json_lossy(
        r#"{"volume": 3, "sleep_timeout_s": 1, "pomodoro_focus_min": 9999,
            "hydration_interval_min": 0, "scale_override": 99, "interaction_interval_s": -5}"#,
    );
    assert_eq!(s.volume, 1.0);
    assert_eq!(s.sleep_timeout_s, 30);
    assert_eq!(s.pomodoro_focus_min, 180);
    assert_eq!(s.hydration_interval_min, 10);
    assert_eq!(s.scale_override, Some(8));
    assert_eq!(
        s.interaction_interval_s, 120,
        "negative is invalid: default"
    );
    let inf = Settings {
        volume: f32::INFINITY,
        ..Default::default()
    };
    assert_eq!(inf.clamped().volume, 1.0);
}

#[test]
fn settings_clamp_is_idempotent() {
    let s = Settings::from_json_lossy(r#"{"hotkey": "win+space", "volume": 0.25}"#);
    assert_eq!(s.clone().clamped(), s);
    assert_eq!(Settings::from_json_lossy(&s.to_json_pretty()), s);
}

// =====================================================================================
// Friendship bond
// =====================================================================================

fn bond_at(points: u32) -> FriendshipBond {
    FriendshipBond::new(BondData {
        points,
        ..Default::default()
    })
}

#[test]
fn bond_tiers_and_titles() {
    for (points, level, title) in [
        (0, 1, "Strange Alien"),
        (14, 1, "Strange Alien"),
        (15, 2, "Question Friend"),
        (39, 2, "Question Friend"),
        (40, 3, "Lab Partner"),
        (79, 3, "Lab Partner"),
        (80, 4, "Best Human"),
        (139, 4, "Best Human"),
        (140, 5, "Fist My Bump!"),
        (10_000, 5, "Fist My Bump!"),
    ] {
        let b = bond_at(points);
        assert_eq!((b.level(), b.title()), (level, title), "{points}");
    }
    assert_eq!(bond_at(41).tray_title(), "Lab Partner (Lv 3)");
    assert_eq!(bond_at(41).points_to_next_level(), Some(39));
    assert_eq!(bond_at(140).points_to_next_level(), None);
}

#[test]
fn award_reports_only_tier_crossings() {
    let mut b = FriendshipBond::default();
    assert_eq!(b.level(), 1);
    assert_eq!(b.award(14), None);
    assert_eq!(b.award(1), Some(2));
    assert_eq!(b.award(0), None);
    assert_eq!(
        b.award(200),
        Some(5),
        "several tiers at once: the final level"
    );
    assert_eq!(b.award(5), None);
}

#[test]
fn trivia_streak_of_three_is_a_fist_bump() {
    let mut b = FriendshipBond::default();
    let o1 = b.record_trivia(true);
    let o2 = b.record_trivia(true);
    let o3 = b.record_trivia(true);
    assert_eq!((o1.streak, o2.streak, o3.streak), (None, None, Some(3)));
    assert_eq!(o3.points, 3 + bond::STREAK_BONUS_POINTS);
    assert_eq!(b.data().trivia_correct, 3);
    for _ in 0..2 {
        assert_eq!(b.record_trivia(true).streak, None);
    }
    assert_eq!(b.record_trivia(true).streak, Some(6));
    assert_eq!(b.data().best_streak, 6);
}

#[test]
fn wrong_answers_never_cost_points() {
    let mut b = FriendshipBond::default();
    b.record_trivia(true);
    b.record_trivia(true);
    let before = b.points();
    let o = b.record_trivia(false);
    assert_eq!(o.points, bond::ANSWER_POINTS, "trying still counts");
    assert!(b.points() > before);
    assert_eq!(b.data().trivia_streak, 0);
    assert_eq!(b.data().best_streak, 2, "the best streak is kept");
}

#[test]
fn favourite_gifts_give_a_discovery_bonus_once() {
    let mut b = FriendshipBond::default();
    let first = b.record_gift("astrophage", true);
    assert!(first.favorite_discovered);
    assert_eq!(
        first.points,
        bond::GIFT_POINTS + bond::FAVORITE_DISCOVERY_BONUS
    );
    let again = b.record_gift("astrophage", true);
    assert!(!again.favorite_discovered);
    assert_eq!(again.points, bond::GIFT_POINTS);
    let plain = b.record_gift("coffee_mug", false);
    assert!(!plain.favorite_discovered);
    assert_eq!(b.data().gifts_given, 3);
    assert_eq!(b.data().favorite_gifts_found, ["astrophage"]);
    assert!(b.has_found_favorite("astrophage") && !b.has_found_favorite("coffee_mug"));
}

#[test]
fn pets_have_a_cooldown_but_always_count() {
    let mut b = FriendshipBond::default();
    assert_eq!(b.record_pet().points, bond::PET_POINTS);
    assert_eq!(b.record_pet().points, 0, "spam-petting earns nothing");
    b.tick(bond::PET_COOLDOWN_MS - 1);
    assert_eq!(b.record_pet().points, 0);
    b.tick(1);
    assert_eq!(b.record_pet().points, bond::PET_POINTS);
    assert_eq!(b.data().pets_count, 4);
}

#[test]
fn focus_sessions_and_answers_earn_points() {
    let mut b = FriendshipBond::default();
    assert_eq!(b.record_focus_session().points, bond::FOCUS_SESSION_POINTS);
    assert_eq!(b.data().focus_sessions, 1);
    assert_eq!(b.record_answer().points, bond::ANSWER_POINTS);
}

#[test]
fn level_up_messages_celebrate() {
    for level in 2..=4 {
        let m = FriendshipBond::level_up_message(level);
        assert!(m.contains(bond::TIERS[level as usize - 1].1), "{m}");
    }
    assert!(FriendshipBond::level_up_message(5).contains("FIST MY BUMP"));
    assert!(FriendshipBond::level_up_message(99).contains("FIST MY BUMP"));
}

#[test]
fn the_bond_never_goes_down() {
    let mut b = FriendshipBond::default();
    let mut rng = fastrand::Rng::with_seed(77);
    let mut last = 0;
    for _ in 0..2000 {
        match rng.u8(..6) {
            0 => drop(b.record_trivia(rng.bool())),
            1 => drop(b.record_gift("xenonite", true)),
            2 => drop(b.record_pet()),
            3 => drop(b.record_answer()),
            4 => drop(b.record_focus_session()),
            _ => b.tick(rng.u32(..100_000)),
        }
        assert!(b.points() >= last);
        last = b.points();
    }
}

// =====================================================================================
// Companion: Pomodoro + hydration
// =====================================================================================

fn companion(focus_min: u32, break_min: u32, hydration_min: u32) -> CompanionManager {
    CompanionManager::new(&Settings {
        pomodoro_focus_min: focus_min,
        pomodoro_break_min: break_min,
        hydration_interval_min: hydration_min,
        ..Default::default()
    })
}

fn run_companion(c: &mut CompanionManager, ms: u32, dt: u32) -> Vec<CompanionEvent> {
    let mut events = Vec::new();
    let mut t = 0;
    while t < ms {
        c.tick(dt, &mut events);
        t += dt;
    }
    events
}

#[test]
fn focus_labels_when_idle() {
    let c = companion(25, 5, 60);
    assert_eq!(c.phase(), FocusPhase::Idle);
    assert_eq!(c.focus_label(), "Start focus (25 min)");
    assert_eq!(c.status_label(), "");
}

#[test]
fn focus_counts_down_and_labels() {
    let mut c = companion(25, 5, 60);
    let mut ev = Vec::new();
    c.toggle_focus(&mut ev);
    assert_eq!(ev, [CompanionEvent::FocusStarted { minutes: 25 }]);
    assert_eq!(c.focus_label(), "Stop focus (25:00 left)");
    run_companion(&mut c, 78_000, 33 * 10); // 78.1 s
    assert_eq!(c.status_label(), "Focus 23:42");
    assert!(c.is_focusing());
}

#[test]
fn focus_then_break_then_idle() {
    let mut c = companion(1, 1, 60);
    c.toggle_focus(&mut Vec::new());
    let ev = run_companion(&mut c, 59_000, 1000);
    assert!(ev.is_empty());
    let ev = run_companion(&mut c, 1_000, 1000);
    assert_eq!(ev, [CompanionEvent::FocusFinished]);
    assert_eq!(c.phase(), FocusPhase::Break);
    assert_eq!(c.focus_label(), "Skip break (01:00 left)");
    run_companion(&mut c, 15_000, 1000);
    assert_eq!(c.status_label(), "Break 00:45");
    let ev = run_companion(&mut c, 45_000, 1000);
    assert_eq!(ev, [CompanionEvent::BreakFinished]);
    assert_eq!(c.phase(), FocusPhase::Idle);
}

#[test]
fn a_long_tick_carries_over_into_the_break() {
    let mut c = companion(1, 1, 60);
    c.toggle_focus(&mut Vec::new());
    let mut ev = Vec::new();
    c.tick(59_900, &mut ev);
    c.tick(250, &mut ev);
    assert_eq!(ev, [CompanionEvent::FocusFinished]);
    assert_eq!(c.remaining_ms(), 60_000 - 150);
    assert_eq!(
        c.hydration_elapsed_ms(),
        150,
        "only the break part counts for water"
    );
}

#[test]
fn toggling_stops_focus_or_break_without_events() {
    let mut c = companion(1, 1, 60);
    c.toggle_focus(&mut Vec::new());
    let mut ev = Vec::new();
    c.toggle_focus(&mut ev);
    assert!(ev.is_empty());
    assert_eq!(c.phase(), FocusPhase::Idle);
    c.toggle_focus(&mut Vec::new());
    run_companion(&mut c, 60_000, 1000);
    assert_eq!(c.phase(), FocusPhase::Break);
    c.toggle_focus(&mut ev);
    assert_eq!(c.phase(), FocusPhase::Idle);
    assert!(ev.is_empty());
}

#[test]
fn hydration_check_ins_arrive_on_schedule() {
    let mut c = companion(25, 5, 10);
    let ev = run_companion(&mut c, 30 * 60_000, 200);
    assert_eq!(ev, vec![CompanionEvent::DrinkWater; 3]);
}

#[test]
fn hydration_never_interrupts_focus() {
    let mut c = companion(25, 5, 10);
    c.toggle_focus(&mut Vec::new());
    let ev = run_companion(&mut c, 25 * 60_000, 200);
    assert_eq!(ev, [CompanionEvent::FocusFinished]);
    assert_eq!(c.hydration_elapsed_ms(), 0, "the break covers water");
}

#[test]
fn hydration_waits_while_quiet() {
    let mut c = companion(25, 5, 10);
    c.set_quiet(true);
    assert!(run_companion(&mut c, 25 * 60_000, 200).is_empty());
    c.set_quiet(false);
    let ev = run_companion(&mut c, 200, 200);
    assert_eq!(
        ev,
        [CompanionEvent::DrinkWater],
        "delivered once Rocky is back"
    );
}

#[test]
fn hydration_can_be_disabled() {
    let mut c = CompanionManager::new(&Settings {
        hydration_enabled: false,
        hydration_interval_min: 10,
        ..Default::default()
    });
    assert!(run_companion(&mut c, 120 * 60_000, 1000).is_empty());
    c.apply_settings(&Settings {
        hydration_interval_min: 10,
        ..Default::default()
    });
    assert_eq!(
        run_companion(&mut c, 10 * 60_000, 1000),
        [CompanionEvent::DrinkWater]
    );
}

#[test]
fn new_focus_length_applies_from_the_next_session() {
    let mut c = companion(25, 5, 60);
    c.toggle_focus(&mut Vec::new());
    c.apply_settings(&Settings {
        pomodoro_focus_min: 50,
        ..Default::default()
    });
    assert_eq!(c.remaining_ms(), 25 * 60_000);
    c.toggle_focus(&mut Vec::new());
    let mut ev = Vec::new();
    c.toggle_focus(&mut ev);
    assert_eq!(ev, [CompanionEvent::FocusStarted { minutes: 50 }]);
}

// =====================================================================================
// Brain
// =====================================================================================

fn run_brain(b: &mut Brain, ms: u32, dt: u32) -> Vec<BrainEvent> {
    let mut events = Vec::new();
    let mut t = 0;
    while t < ms {
        b.tick(dt, &mut events);
        t += dt;
    }
    events
}

fn quiet_brain(sleep_s: u32) -> Brain {
    let mut b = Brain::new(false, 1);
    b.apply_settings(&Settings {
        sleep_timeout_s: sleep_s,
        interaction_interval_s: 3600,
        ..Default::default()
    });
    b
}

#[test]
fn first_run_plays_the_intro_then_roams() {
    let mut b = Brain::new(true, 1);
    assert_eq!(b.state(), BrainState::Intro);
    assert!(run_brain(&mut b, brain::INTRO_MS - 100, 100).is_empty());
    assert_eq!(
        run_brain(&mut b, 100, 100),
        [BrainEvent::Finished(BrainState::Intro)]
    );
    assert_eq!(b.state(), BrainState::Roaming);
    assert_eq!(Brain::new(false, 1).state(), BrainState::Roaming);
}

#[test]
fn falls_asleep_after_the_timeout_without_attention() {
    let mut b = quiet_brain(30);
    assert!(run_brain(&mut b, 29_900, 100).is_empty());
    assert_eq!(run_brain(&mut b, 100, 100), [BrainEvent::FellAsleep]);
    assert_eq!(b.state(), BrainState::Sleeping);
    assert!(
        run_brain(&mut b, 600_000, 1000).is_empty(),
        "sleeps until woken"
    );
}

#[test]
fn attention_restarts_the_sleep_countdown() {
    let mut b = quiet_brain(30);
    run_brain(&mut b, 20_000, 100);
    b.note_activity();
    assert!(run_brain(&mut b, 29_000, 100).is_empty());
    assert_eq!(b.unattended_ms(), 29_000);
}

#[test]
fn episodes_and_pauses_do_not_count_towards_sleep() {
    let mut b = quiet_brain(30);
    run_brain(&mut b, 20_000, 100);
    b.enter(BrainState::Asking, Some(brain::QUESTION_TIMEOUT_MS));
    assert_eq!(
        run_brain(&mut b, 30_000, 100),
        [BrainEvent::Finished(BrainState::Asking)]
    );
    assert_eq!(b.unattended_ms(), 20_000, "paused, not reset (app.py)");
    b.set_paused(true);
    assert_eq!(b.state(), BrainState::Idle);
    assert!(run_brain(&mut b, 600_000, 1000).is_empty());
    b.set_paused(false);
    assert_eq!(b.state(), BrainState::Roaming);
}

#[test]
fn impulses_come_every_interval_with_jitter() {
    let mut b = Brain::new(false, 21);
    b.apply_settings(&Settings {
        interaction_interval_s: 60,
        sleep_timeout_s: 3600,
        ..Default::default()
    });
    let mut times = Vec::new();
    let mut t = 0u32;
    while times.len() < 20 {
        let mut ev = Vec::new();
        b.tick(100, &mut ev);
        t += 100;
        for e in ev {
            assert!(matches!(e, BrainEvent::Impulse(_)), "{e:?}");
            times.push(t);
            b.note_activity(); // keep him awake for the test
        }
    }
    for gap in times.windows(2).map(|w| w[1] - w[0]) {
        assert!((45_000..=75_100).contains(&gap), "{gap}");
    }
}

#[test]
fn impulses_are_deterministic_per_seed() {
    let collect = |seed| {
        let mut b = Brain::new(false, seed);
        b.apply_settings(&Settings {
            interaction_interval_s: 30,
            sleep_timeout_s: 3600,
            ..Default::default()
        });
        let mut all = Vec::new();
        for _ in 0..30_000 {
            let mut ev = Vec::new();
            b.tick(100, &mut ev);
            b.note_activity();
            all.extend(ev);
        }
        all
    };
    assert_eq!(collect(5), collect(5));
    assert_ne!(collect(5), collect(6));
    let kinds: HashSet<_> = collect(5)
        .into_iter()
        .filter_map(|e| match e {
            BrainEvent::Impulse(i) => Some(i),
            _ => None,
        })
        .collect();
    assert_eq!(kinds.len(), 3, "{kinds:?}");
}

#[test]
fn reactions_carry_an_emotion_and_end_by_themselves() {
    let mut b = Brain::new(false, 1);
    b.react(AnimState::Excited, 1_000);
    assert_eq!(
        (b.state(), b.emotion()),
        (BrainState::Reacting, Some(AnimState::Excited))
    );
    b.extend(5_000);
    assert_eq!(b.time_left_ms(), Some(5_000));
    assert_eq!(
        run_brain(&mut b, 5_000, 500),
        [BrainEvent::Finished(BrainState::Reacting)]
    );
    assert_eq!((b.state(), b.emotion()), (BrainState::Roaming, None));
    b.quote(AnimState::Sad);
    assert_eq!(b.state(), BrainState::Quoting);
    b.enter(BrainState::Thinking, Some(brain::TINKER_MS));
    assert_eq!(b.emotion(), None);
}

#[test]
fn paused_brain_returns_to_idle_after_episodes() {
    let mut b = Brain::new(false, 1);
    b.set_paused(true);
    b.react(AnimState::Happy, 1_000);
    run_brain(&mut b, 1_000, 100);
    assert_eq!(b.state(), BrainState::Idle);
}

#[test]
fn welcome_back_text_counts_the_days() {
    assert!(lines::welcome_back(7 * 3600, "Lab Partner").starts_with("Welcome back, Lab Partner!"));
    assert!(lines::welcome_back(86_400 + 5, "x").contains("One whole day"));
    assert!(lines::welcome_back(3 * 86_400, "x").contains("3 days"));
}

// =====================================================================================
// Pet: end-to-end event flows (ScriptedBody stands in for W1's Body)
// =====================================================================================

const T0: u64 = 1_765_000_000_000;

fn monitor() -> Monitor {
    Monitor::with_bottom_taskbar(IRect::from_xywh(0, 0, 1920, 1080), 48, 96)
}

struct Harness {
    pet: Pet<ScriptedBody>,
    now_ms: u64,
    dt_ms: u32,
}

impl Harness {
    fn with(settings: Settings, state: PersistedState) -> Self {
        let mut h = Self {
            pet: Pet::with_body(settings, state, 1234, ScriptedBody::default()),
            now_ms: T0,
            dt_ms: 33,
        };
        h.send(Input::MonitorsChanged(vec![monitor()]));
        h
    }

    /// A returning user (no intro) with quiet defaults: no impulses, no sleep, no
    /// hydration unless a test turns them on.
    fn new() -> Self {
        Self::with(calm_settings(), returning())
    }

    fn send(&mut self, input: Input) -> Vec<Output> {
        let mut out = Vec::new();
        self.pet.handle(input, &mut out);
        out
    }

    fn tick(&mut self) -> Vec<Output> {
        self.now_ms += u64::from(self.dt_ms);
        let out = self.send(Input::Tick {
            dt_ms: self.dt_ms,
            now_ms: self.now_ms,
        });
        assert_eq!(
            out.iter()
                .filter(|o| matches!(o, Output::MoveAndRender { .. }))
                .count(),
            1,
            "exactly one MoveAndRender per Tick"
        );
        out
    }

    fn run_for(&mut self, ms: u64) -> Vec<Output> {
        let mut all = Vec::new();
        let end = self.now_ms + ms;
        while self.now_ms < end {
            all.extend(self.tick());
        }
        all
    }

    fn menu(&mut self, cmd: MenuCmd) -> Vec<Output> {
        self.send(Input::MenuAction(cmd))
    }

    fn state(&self) -> BrainState {
        self.pet.brain_state()
    }

    fn last_render(&mut self) -> (IVec2, AnimKey, bool) {
        let out = self.tick();
        out.into_iter()
            .find_map(|o| match o {
                Output::MoveAndRender { pos, anim, visible } => Some((pos, anim, visible)),
                _ => None,
            })
            .unwrap()
    }

    /// Ask until a question of `category` is shown; returns its panel.
    fn ask(&mut self, category: QuestionCategory) -> PanelModel {
        for _ in 0..200 {
            let out = self.menu(MenuCmd::AskQuestion);
            let panel = panels(&out).pop().expect("a panel");
            let q = self
                .pet
                .content()
                .questions
                .iter()
                .find(|q| q.text == panel.title)
                .unwrap();
            if q.category == category {
                return panel;
            }
            self.send(Input::PanelDismiss);
        }
        panic!("no {category:?} question in 200 tries");
    }

    fn correct_chip(&self, panel: &PanelModel) -> usize {
        let q = self
            .pet
            .content()
            .questions
            .iter()
            .find(|q| q.text == panel.title)
            .unwrap();
        let answer = q.correct_answer().unwrap();
        panel.chips.iter().position(|c| c.label == answer).unwrap()
    }
}

fn calm_settings() -> Settings {
    Settings {
        interaction_interval_s: 3600,
        sleep_timeout_s: 3600,
        hydration_enabled: false,
        ..Default::default()
    }
}

fn returning() -> PersistedState {
    PersistedState {
        first_run: false,
        last_seen_epoch_s: T0 / 1000 - 60,
        ..Default::default()
    }
}

fn bubbles(out: &[Output]) -> Vec<&str> {
    out.iter()
        .filter_map(|o| match o {
            Output::ShowBubble { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect()
}

fn panels(out: &[Output]) -> Vec<PanelModel> {
    out.iter()
        .filter_map(|o| match o {
            Output::ShowPanel(p) => Some(p.clone()),
            _ => None,
        })
        .collect()
}

fn sounds(out: &[Output]) -> Vec<(Sound, f32)> {
    out.iter()
        .filter_map(|o| match o {
            Output::PlaySound { sound, gain } => Some((*sound, *gain)),
            _ => None,
        })
        .collect()
}

fn notifies(out: &[Output]) -> Vec<&str> {
    out.iter()
        .filter_map(|o| match o {
            Output::Notify { title, .. } => Some(title.as_str()),
            _ => None,
        })
        .collect()
}

fn timer_hz(out: &[Output]) -> Vec<u32> {
    out.iter()
        .filter_map(|o| match o {
            Output::SetTimerHz(hz) => Some(*hz),
            _ => None,
        })
        .collect()
}

fn tray(out: &[Output]) -> Option<&Output> {
    out.iter()
        .rev()
        .find(|o| matches!(o, Output::UpdateTray { .. }))
}

fn saved_states(out: &[Output]) -> Vec<&PersistedState> {
    out.iter()
        .filter_map(|o| match o {
            Output::SaveState(s) => Some(s),
            _ => None,
        })
        .collect()
}

#[test]
fn startup_sends_state_once_and_places_rocky_on_the_taskbar() {
    let mut h = Harness::new();
    let first = h.tick();
    assert_eq!(first[0], Output::SetMasterVolume(0.7));
    assert_eq!(first[1], Output::ApplyHotkey("Ctrl+Shift+R".into()));
    assert_eq!(first[2], Output::ApplyAutostart(false));
    assert!(
        matches!(&first[3], Output::UpdateTray { bond_title, focus_label, .. }
        if bond_title == "Strange Alien (Lv 1)" && focus_label == "Start focus (25 min)")
    );
    assert_eq!(first[4], Output::SetTimerHz(AWAKE_HZ));
    assert!(matches!(
        h.pet.body().commands.first(),
        Some(BodyCommand::Teleport { foot }) if *foot == Vec2::new(960.0, 1032.0)
    ));
    assert_eq!(h.pet.body().commands.get(1), Some(&BodyCommand::Roam));
    let (pos, _, visible) = h.last_render();
    assert_eq!(pos, IVec2::new(960, 1032));
    assert!(visible);
    let later = h.run_for(10_000);
    assert!(!later.iter().any(|o| matches!(
        o,
        Output::ApplyHotkey(_) | Output::ApplyAutostart(_) | Output::SetTimerHz(_)
    )));
}

#[test]
fn the_primary_monitor_is_the_one_at_the_origin() {
    let left = Monitor::with_bottom_taskbar(IRect::from_xywh(-1920, 0, 1920, 1080), 40, 96);
    let mut pet = Pet::with_body(calm_settings(), returning(), 1, ScriptedBody::default());
    pet.handle(
        Input::MonitorsChanged(vec![left, monitor()]),
        &mut Vec::new(),
    );
    assert_eq!(
        pet.body().commands[0],
        BodyCommand::Teleport {
            foot: Vec2::new(960.0, 1032.0)
        }
    );
}

#[test]
fn first_run_intro_then_saved() {
    let mut h = Harness::with(calm_settings(), PersistedState::default());
    let out = h.tick();
    assert_eq!(bubbles(&out), [lines::INTRO]);
    assert!(lines::INTRO.starts_with("Jazz hands! Hello! I am Rocky!"));
    assert_eq!(sounds(&out), [(Sound::Greeting, 1.0)]);
    assert_eq!(h.state(), BrainState::Intro);
    let (_, anim, _) = h.last_render();
    assert_eq!(anim.state, AnimState::Greeting);
    let out = h.run_for(u64::from(brain::INTRO_MS));
    assert_eq!(h.state(), BrainState::Roaming);
    assert!(saved_states(&out).iter().any(|s| !s.first_run));
    assert!(!h.pet.persisted_state().first_run);
}

#[test]
fn intro_waits_for_monitors() {
    let mut pet = Pet::with_body(
        calm_settings(),
        PersistedState::default(),
        1,
        ScriptedBody::default(),
    );
    let mut out = Vec::new();
    pet.handle(
        Input::Tick {
            dt_ms: 33,
            now_ms: T0,
        },
        &mut out,
    );
    assert!(bubbles(&out).is_empty());
    out.clear();
    pet.handle(Input::MonitorsChanged(vec![monitor()]), &mut out);
    pet.handle(
        Input::Tick {
            dt_ms: 33,
            now_ms: T0 + 33,
        },
        &mut out,
    );
    assert_eq!(bubbles(&out), [lines::INTRO]);
}

#[test]
fn intro_hidden_by_a_fullscreen_app_plays_later() {
    let mut h = Harness::with(calm_settings(), PersistedState::default());
    h.send(Input::FullscreenChanged(true));
    let out = h.run_for(10_000);
    assert!(bubbles(&out).is_empty());
    assert!(h.pet.persisted_state().first_run);
    let out = h.send(Input::FullscreenChanged(false));
    assert_eq!(bubbles(&out), [lines::INTRO]);
    assert_eq!(h.state(), BrainState::Intro);
}

#[test]
fn welcome_back_after_six_hours() {
    let mut state = returning();
    state.last_seen_epoch_s = T0 / 1000 - 7 * 3600;
    state.bond.points = 45;
    let mut h = Harness::with(calm_settings(), state);
    let out = h.tick();
    let b = bubbles(&out);
    assert_eq!(b.len(), 1);
    assert!(b[0].starts_with("Welcome back, Lab Partner!"), "{}", b[0]);
    assert!(sounds(&out).contains(&(Sound::Greeting, 1.0)));
    assert_eq!(h.state(), BrainState::Greeting);
    assert_eq!(h.pet.persisted_state().last_seen_epoch_s, h.now_ms / 1000);
}

#[test]
fn no_welcome_back_after_a_short_break() {
    let mut state = returning();
    state.last_seen_epoch_s = T0 / 1000 - (WELCOME_BACK_AFTER_S - 60);
    let mut h = Harness::with(calm_settings(), state);
    assert!(bubbles(&h.run_for(1_000)).is_empty());
}

#[test]
fn welcome_back_after_the_pc_slept() {
    let mut h = Harness::new();
    h.run_for(1_000);
    h.now_ms += 9 * 3600 * 1000; // suspended overnight: dt is clamped, now_ms jumps
    let out = h.tick();
    assert!(bubbles(&out).iter().any(|b| b.starts_with("Welcome back")));
}

#[test]
fn welcome_back_wakes_a_sleeping_rocky_and_waits_for_a_question() {
    let mut h = Harness::new();
    h.menu(MenuCmd::TakeNap);
    h.now_ms += 8 * 3600 * 1000;
    let out = h.tick();
    assert!(bubbles(&out)[0].starts_with("Welcome back"));
    assert_eq!(h.state(), BrainState::Greeting);

    let mut h = Harness::new();
    h.menu(MenuCmd::AskQuestion);
    h.now_ms += 8 * 3600 * 1000;
    assert!(bubbles(&h.tick()).is_empty(), "never interrupts a question");
    h.send(Input::PanelDismiss);
    assert!(bubbles(&h.tick())[0].starts_with("Welcome back"));
}

#[test]
fn click_opens_a_question_or_gift_panel_above_rockys_head() {
    let mut kinds = HashSet::new();
    for seed in 0..20 {
        let mut pet = Pet::with_body(calm_settings(), returning(), seed, ScriptedBody::default());
        let mut out = Vec::new();
        pet.handle(Input::MonitorsChanged(vec![monitor()]), &mut out);
        pet.handle(
            Input::Tick {
                dt_ms: 33,
                now_ms: T0,
            },
            &mut out,
        );
        out.clear();
        pet.handle(Input::RockyClick, &mut out);
        let panel = panels(&out).pop().expect("click opens a panel");
        assert_eq!(pet.brain_state(), BrainState::Asking);
        assert!(
            panel.anchor.y < 1032 - 100,
            "above the head: {:?}",
            panel.anchor
        );
        kinds.insert(panel.title.starts_with(lines::GIFT_PANEL_TITLE));
        assert_eq!(pet.body().commands.last(), Some(&BodyCommand::Stop));
    }
    assert_eq!(kinds.len(), 2, "both questions and gifts");
}

#[test]
fn clicking_while_asking_closes_the_panel() {
    let mut h = Harness::new();
    h.tick();
    h.menu(MenuCmd::AskQuestion);
    let out = h.send(Input::RockyClick);
    assert!(out.contains(&Output::HidePanel));
    assert_eq!(h.state(), BrainState::Roaming);
    assert_eq!(h.pet.body().commands.last(), Some(&BodyCommand::Roam));
}

#[test]
fn a_right_trivia_answer_is_celebrated_wherever_its_chip_is() {
    let mut h = Harness::new();
    h.tick();
    let mut positions = HashSet::new();
    for _ in 0..12 {
        let panel = h.ask(QuestionCategory::Trivia);
        assert!(panel.hint.contains("Quiz"));
        let chip = h.correct_chip(&panel);
        positions.insert(chip);
        let out = h.send(Input::PanelPick(chip));
        assert!(out.contains(&Output::HidePanel));
        assert_eq!(h.state(), BrainState::Reacting);
        let said = bubbles(&out);
        assert!(lines::CORRECT.contains(&said[0]), "{said:?}");
        assert!(sounds(&out).contains(&(Sound::Excited, 1.0)));
        h.run_for(20_000);
    }
    assert!(
        positions.len() > 1,
        "the right answer moves around: {positions:?}"
    );
    assert_eq!(h.pet.bond().data().trivia_correct, 12);
}

#[test]
fn a_wrong_trivia_answer_is_kind() {
    let mut h = Harness::new();
    h.tick();
    let panel = h.ask(QuestionCategory::Trivia);
    let right = h.correct_chip(&panel);
    let wrong = (right + 1) % panel.chips.len();
    let out = h.send(Input::PanelDropOnRocky(wrong));
    let said = bubbles(&out)[0].to_owned();
    assert!(
        said.contains(&format!("Answer is {}", panel.chips[right].label)),
        "{said}"
    );
    let (_, anim, _) = h.last_render();
    assert_eq!(anim.state, AnimState::Curious, "kind, not sad");
    assert_eq!(h.pet.bond().points(), bond::ANSWER_POINTS);
}

#[test]
fn three_right_in_a_row_is_a_fist_my_bump_fanfare() {
    let mut h = Harness::new();
    h.tick();
    let mut all = Vec::new();
    for _ in 0..3 {
        let panel = h.ask(QuestionCategory::Trivia);
        let chip = h.correct_chip(&panel);
        all.extend(h.send(Input::PanelPick(chip)));
        all.extend(h.run_for(12_000));
    }
    let said = bubbles(&all);
    assert!(said.contains(&lines::streak(3).as_str()), "{said:?}");
    assert!(lines::streak(3).contains("Fist my bump!"));
}

#[test]
fn hard_check_in_answers_get_comfort() {
    let mut h = Harness::new();
    h.tick();
    let panel = loop {
        let p = h.ask(QuestionCategory::Personal);
        if p.title == "How you feel today, friend?" {
            break p;
        }
        h.send(Input::PanelDismiss);
    };
    assert_eq!(panel.chips[2].label, "Tired");
    let out = h.send(Input::PanelPick(2));
    let said = bubbles(&out);
    assert!(
        said[0].starts_with("Oh no! Tired human need rest!"),
        "{said:?}"
    );
    assert!(sounds(&out).contains(&(Sound::Sad, 1.0)));
    assert_eq!(h.pet.bond().points(), bond::ANSWER_POINTS);
}

#[test]
fn gift_chips_show_descriptions_as_tooltips() {
    let mut h = Harness::new();
    h.tick();
    let out = h.menu(MenuCmd::GiveGift);
    let panel = panels(&out).pop().unwrap();
    assert_eq!(panel.title, "Give Rocky a gift! (0/4 favorites found)");
    assert_eq!(panel.chips.len(), 4);
    for chip in &panel.chips {
        let gift = h
            .pet
            .content()
            .gifts
            .iter()
            .find(|g| g.name == chip.label)
            .unwrap();
        assert_eq!(chip.tooltip, gift.description);
    }
}

#[test]
fn a_secret_favourite_gift_gets_a_big_reaction_once() {
    let mut h = Harness::new();
    h.tick();
    let mut found = 0;
    let mut repeat_seen = false;
    for _ in 0..80 {
        let panel = panels(&h.menu(MenuCmd::GiveGift)).pop().unwrap();
        let chip = panel
            .chips
            .iter()
            .position(|c| c.label == "Astrophage")
            .unwrap_or(0);
        let label = panel.chips[chip].label.clone();
        let out = h.send(Input::PanelDropOnRocky(chip));
        let said = bubbles(&out)[0].to_owned();
        if label == "Astrophage" {
            if found == 0 {
                assert!(said.contains(lines::FAVORITE_FOUND), "{said}");
                assert!(sounds(&out).contains(&(Sound::Excited, 1.0)));
            } else {
                assert!(!said.contains(lines::FAVORITE_FOUND));
                repeat_seen = true;
            }
            found += 1;
        }
        h.run_for(10_000);
        if repeat_seen {
            break;
        }
    }
    assert!(repeat_seen, "Astrophage offered at least twice");
    assert!(h.pet.bond().has_found_favorite("astrophage"));
    assert!(
        h.pet
            .persisted_state()
            .bond
            .favorite_gifts_found
            .contains(&"astrophage".to_owned())
    );
}

#[test]
fn unanswered_questions_close_after_thirty_seconds() {
    let mut h = Harness::new();
    h.tick();
    h.menu(MenuCmd::AskQuestion);
    let out = h.run_for(u64::from(brain::QUESTION_TIMEOUT_MS) - 100);
    assert!(!out.contains(&Output::HidePanel));
    h.send(Input::PanelHover(Some(1)));
    assert!(
        !h.run_for(20_000).contains(&Output::HidePanel),
        "hover extends it"
    );
    let out = h.run_for(15_000);
    assert!(out.contains(&Output::HidePanel));
    assert_eq!(h.state(), BrainState::Roaming);
}

#[test]
fn dismissing_and_bad_chips() {
    let mut h = Harness::new();
    h.tick();
    h.menu(MenuCmd::GiveGift);
    assert!(h.send(Input::PanelPick(99)).is_empty(), "no such chip");
    let out = h.send(Input::PanelDismiss);
    assert!(out.contains(&Output::HidePanel));
    assert_eq!(h.state(), BrainState::Roaming);
    assert!(h.send(Input::PanelPick(0)).is_empty(), "no panel");
}

#[test]
fn drag_carry_and_land() {
    let mut h = Harness::new();
    h.tick();
    h.menu(MenuCmd::AskQuestion);
    let out = h.send(Input::RockyDragStart {
        cursor: Vec2::new(500.0, 900.0),
    });
    assert!(out.contains(&Output::HidePanel));
    assert_eq!(sounds(&out), [(Sound::Dragged, 1.0)], "startled");
    assert_eq!(h.state(), BrainState::Dragged);
    h.send(Input::RockyDragMove {
        cursor: Vec2::new(600.0, 500.0),
    });
    let (pos, anim, _) = h.last_render();
    assert_eq!(pos, IVec2::new(600, 500));
    assert_eq!(anim.state, AnimState::Dragged);
    h.send(Input::RockyDragEnd {
        cursor: Vec2::new(620.0, 480.0),
    });
    let out = h.tick();
    let said = bubbles(&out);
    assert!(said[0].starts_with("Whoa! Zero-G!"), "{said:?}");
    assert_eq!(h.state(), BrainState::Reacting);
    assert!(matches!(
        h.pet.body().commands[h.pet.body().commands.len() - 2],
        BodyCommand::DragEnd { .. }
    ));
    h.run_for(u64::from(brain::DROP_REACT_MS) + 100);
    assert_eq!(h.state(), BrainState::Roaming);
}

#[test]
fn a_hard_landing_is_always_zero_g() {
    let mut h = Harness::new();
    h.tick();
    h.send(Input::RockyDragStart {
        cursor: Vec2::new(500.0, 100.0),
    });
    h.send(Input::RockyDragEnd {
        cursor: Vec2::new(500.0, 100.0),
    });
    assert_eq!(bubbles(&h.tick()), [lines::DROP[0]]);
}

#[test]
fn landing_without_a_landed_event_still_reacts() {
    let mut h = Harness::new();
    h.tick();
    h.send(Input::RockyDragStart {
        cursor: Vec2::new(500.0, 1032.0),
    });
    h.send(Input::RockyDragEnd {
        cursor: Vec2::new(500.0, 1032.0),
    });
    h.pet.body_mut().mode = AnimState::Idle; // a body that lands silently
    let out = h.tick();
    assert!(bubbles(&out)[0].starts_with("Whoa! Zero-G!"));
}

#[test]
fn drags_are_ignored_while_hidden() {
    let mut h = Harness::new();
    h.tick();
    h.send(Input::HotkeyPressed);
    let out = h.send(Input::RockyDragStart {
        cursor: Vec2::new(1.0, 1.0),
    });
    assert!(sounds(&out).is_empty());
    assert_eq!(h.state(), BrainState::Hidden);
}

#[test]
fn fullscreen_apps_hide_and_slow_rocky_then_restore_him() {
    let mut h = Harness::new();
    h.tick();
    h.menu(MenuCmd::JazzHands);
    let out = h.send(Input::FullscreenChanged(true));
    assert!(out.contains(&Output::HideBubble));
    assert_eq!(timer_hz(&out), [LOW_POWER_HZ]);
    assert_eq!(h.state(), BrainState::Hidden);
    let (_, _, visible) = h.last_render();
    assert!(!visible);
    assert!(
        matches!(
            tray(&out),
            None | Some(Output::UpdateTray { visible: true, .. })
        ),
        "the user did not hide him"
    );
    let out = h.send(Input::FullscreenChanged(false));
    assert_eq!(timer_hz(&out), [AWAKE_HZ]);
    assert_eq!(h.state(), BrainState::Roaming);
    let (_, _, visible) = h.last_render();
    assert!(visible);
}

#[test]
fn fullscreen_is_ignored_when_auto_hide_is_off() {
    let mut h = Harness::with(
        Settings {
            fullscreen_auto_hide: false,
            ..calm_settings()
        },
        returning(),
    );
    h.tick();
    let out = h.send(Input::FullscreenChanged(true));
    assert!(timer_hz(&out).is_empty());
    assert!(h.last_render().2);
    // Turning auto-hide on while the fullscreen app is still up hides him.
    let out = h.send(Input::SettingsApplied(calm_settings()));
    assert_eq!(timer_hz(&out), [LOW_POWER_HZ]);
    assert!(!h.last_render().2);
}

#[test]
fn hotkey_toggles_visibility_and_tray() {
    let mut h = Harness::new();
    h.tick();
    let out = h.send(Input::HotkeyPressed);
    assert!(matches!(
        tray(&out),
        Some(Output::UpdateTray { visible: false, .. })
    ));
    assert_eq!(timer_hz(&out), [LOW_POWER_HZ]);
    assert_eq!(h.pet.body().commands.last(), Some(&BodyCommand::Stop));
    let out = h.menu(MenuCmd::ToggleHide);
    assert!(matches!(
        tray(&out),
        Some(Output::UpdateTray { visible: true, .. })
    ));
    assert_eq!(h.state(), BrainState::Roaming);
}

#[test]
fn show_requested_brings_rocky_back_or_wakes_him() {
    let mut h = Harness::new();
    h.tick();
    h.send(Input::HotkeyPressed);
    h.send(Input::ShowRequested);
    assert!(h.pet.is_visible());
    h.menu(MenuCmd::TakeNap);
    let out = h.send(Input::ShowRequested);
    assert_eq!(bubbles(&out), [lines::WAKE]);
    assert_eq!(h.state(), BrainState::Greeting);
}

#[test]
fn mute_silences_sounds_and_sets_volume() {
    let mut h = Harness::new();
    h.tick();
    let out = h.menu(MenuCmd::ToggleMute);
    assert!(out.contains(&Output::SetMasterVolume(0.0)));
    assert!(
        out.iter()
            .any(|o| matches!(o, Output::SaveSettings(s) if s.muted))
    );
    assert!(matches!(
        tray(&out),
        Some(Output::UpdateTray { muted: true, .. })
    ));
    let out = h.menu(MenuCmd::JazzHands);
    assert!(sounds(&out).is_empty());
    let out = h.menu(MenuCmd::ToggleMute);
    assert!(out.contains(&Output::SetMasterVolume(0.7)));
}

#[test]
fn settings_applied_sends_only_what_changed() {
    let mut h = Harness::new();
    h.tick();
    let out = h.send(Input::SettingsApplied(calm_settings()));
    assert!(matches!(&out[0], Output::SaveSettings(_)));
    assert!(!out.iter().any(|o| matches!(
        o,
        Output::ApplyHotkey(_) | Output::ApplyAutostart(_) | Output::SetMasterVolume(_)
    )));
    let new = Settings {
        hotkey: "alt+f9".into(),
        launch_on_startup: true,
        free_roam: true,
        volume: 0.2,
        scale_override: Some(3),
        ..calm_settings()
    };
    let out = h.send(Input::SettingsApplied(new));
    assert!(out.contains(&Output::ApplyHotkey("Alt+F9".into())));
    assert!(out.contains(&Output::ApplyAutostart(true)));
    assert!(out.contains(&Output::SetMasterVolume(0.2)));
    assert!(h.pet.body().free_roam);
    assert_eq!(h.pet.body().scale_override, Some(3));
    assert_eq!(h.pet.settings().hotkey, "Alt+F9");
    let out = h.send(Input::SettingsApplied(Settings {
        hotkey: "R".into(),
        ..h.pet.settings().clone()
    }));
    assert!(
        out.contains(&Output::ApplyHotkey("Ctrl+Shift+R".into())),
        "a typing key falls back to the default"
    );
}

#[test]
fn roam_mode_toggle_updates_body_and_settings() {
    let mut h = Harness::new();
    h.tick();
    let out = h.menu(MenuCmd::ToggleRoamMode);
    assert!(h.pet.body().free_roam);
    assert!(
        out.iter()
            .any(|o| matches!(o, Output::SaveSettings(s) if s.free_roam))
    );
    assert_eq!(bubbles(&out), [lines::FREE_ROAM_ON]);
    let out = h.menu(MenuCmd::ToggleRoamMode);
    assert!(!h.pet.body().free_roam);
    assert_eq!(bubbles(&out), [lines::FREE_ROAM_OFF]);
}

#[test]
fn pause_stands_still_quietly_until_unpaused() {
    let mut h = Harness::with(
        Settings {
            interaction_interval_s: 30,
            sleep_timeout_s: 30,
            ..calm_settings()
        },
        returning(),
    );
    h.tick();
    let out = h.menu(MenuCmd::TogglePause);
    assert_eq!(h.state(), BrainState::Idle);
    assert!(h.pet.is_paused());
    assert_eq!(timer_hz(&out), [LOW_POWER_HZ]);
    assert!(matches!(
        tray(&out),
        Some(Output::UpdateTray { paused: true, .. })
    ));
    assert_eq!(h.pet.body().commands.last(), Some(&BodyCommand::Stop));
    h.dt_ms = 200;
    let out = h.run_for(300_000);
    assert!(panels(&out).is_empty() && bubbles(&out).is_empty());
    assert_eq!(h.state(), BrainState::Idle, "no sleep while paused");
    // The user can still play with a paused Rocky; he goes back to idle afterwards.
    let out = h.menu(MenuCmd::JazzHands);
    assert_eq!(timer_hz(&out), [AWAKE_HZ]);
    h.run_for(5_000);
    assert_eq!(h.state(), BrainState::Idle);
    let out = h.menu(MenuCmd::TogglePause);
    assert_eq!(h.state(), BrainState::Roaming);
    assert_eq!(timer_hz(&out), [AWAKE_HZ]);
}

#[test]
fn cozy_auto_sleep_after_the_timeout() {
    let mut h = Harness::with(
        Settings {
            sleep_timeout_s: 30,
            ..calm_settings()
        },
        returning(),
    );
    h.tick(); // startup outputs (SetTimerHz(AWAKE_HZ) among them)
    let out = h.run_for(31_000);
    assert_eq!(bubbles(&out), [lines::SLEEP]);
    assert!(lines::SLEEP.contains("Watch me sleep!"));
    assert_eq!(sounds(&out), [(Sound::Sleep, brain::SLEEP_GAIN)]);
    assert_eq!(timer_hz(&out), [LOW_POWER_HZ]);
    let (_, anim, _) = h.last_render();
    assert_eq!(anim.state, AnimState::Sleep);
    let out = h.send(Input::RockyClick);
    assert_eq!(bubbles(&out), [lines::WAKE]);
    assert_eq!(timer_hz(&out), [AWAKE_HZ]);
}

#[test]
fn spontaneous_interactions_follow_the_cadence() {
    let mut h = Harness::with(
        Settings {
            interaction_interval_s: 30,
            ..calm_settings()
        },
        returning(),
    );
    let out = h.run_for(20 * 60_000);
    let episodes = panels(&out).len() + bubbles(&out).len();
    assert!((20..=60).contains(&episodes), "{episodes} in 20 min");
    // Spontaneous sounds are soft.
    assert!(
        sounds(&out)
            .iter()
            .all(|&(_, g)| g <= brain::SPONTANEOUS_GAIN)
    );
    assert!(!h.pet.persisted_state().recent_quotes.is_empty());
}

#[test]
fn focus_session_end_to_end() {
    let mut h = Harness::with(
        Settings {
            pomodoro_focus_min: 1,
            pomodoro_break_min: 1,
            ..calm_settings()
        },
        returning(),
    );
    h.tick();
    let out = h.menu(MenuCmd::ToggleFocus);
    assert_eq!(bubbles(&out), [lines::focus_start(1).as_str()]);
    assert!(
        matches!(tray(&out), Some(Output::UpdateTray { focus_label, .. })
        if focus_label == "Stop focus (01:00 left)")
    );
    let out = h.run_for(30_000);
    assert!(
        matches!(tray(&out), Some(Output::UpdateTray { focus_label, .. })
        if focus_label.starts_with("Stop focus (00:"))
    );
    let out = h.run_for(31_000);
    assert!(notifies(&out).contains(&"Focus complete!"));
    assert!(bubbles(&out).contains(&lines::FOCUS_DONE));
    assert!(lines::FOCUS_DONE.starts_with("AMAZE! Focus complete!"));
    assert!(sounds(&out).contains(&(Sound::Excited, 1.0)));
    assert_eq!(h.pet.bond().data().focus_sessions, 1);
    assert_eq!(h.pet.bond().points(), bond::FOCUS_SESSION_POINTS);
    let out = h.run_for(60_000);
    assert!(notifies(&out).contains(&"Break over"));
    assert!(bubbles(&out).contains(&lines::BREAK_DONE));
    assert!(
        matches!(tray(&out), Some(Output::UpdateTray { focus_label, .. })
        if focus_label == "Start focus (1 min)")
    );
}

#[test]
fn stopping_focus_is_gentle() {
    let mut h = Harness::new();
    h.tick();
    h.menu(MenuCmd::ToggleFocus);
    h.run_for(5_000);
    let out = h.menu(MenuCmd::ToggleFocus);
    assert_eq!(bubbles(&out), [lines::FOCUS_STOP]);
    assert_eq!(h.pet.companion().phase(), FocusPhase::Idle);
}

#[test]
fn focus_mode_never_asks_spontaneous_questions() {
    let mut h = Harness::with(
        Settings {
            interaction_interval_s: 30,
            pomodoro_focus_min: 25,
            ..calm_settings()
        },
        returning(),
    );
    h.tick();
    h.menu(MenuCmd::ToggleFocus);
    h.run_for(5_000);
    let out = h.run_for(24 * 60_000);
    assert!(panels(&out).is_empty(), "no questions during focus");
    assert!(bubbles(&out).is_empty(), "quiet tinkering only");
    assert!(sounds(&out).is_empty());
}

#[test]
fn focus_keeps_exact_time_while_hidden_at_low_power() {
    let mut h = Harness::with(
        Settings {
            pomodoro_focus_min: 2,
            ..calm_settings()
        },
        returning(),
    );
    h.tick();
    h.menu(MenuCmd::ToggleFocus);
    let out = h.send(Input::HotkeyPressed);
    assert_eq!(timer_hz(&out), [LOW_POWER_HZ]);
    h.dt_ms = 1000 / LOW_POWER_HZ; // 200 ms: under the shell's 250 ms dt clamp
    let out = h.run_for(119_000);
    assert!(notifies(&out).is_empty());
    let out = h.run_for(1_400);
    assert_eq!(notifies(&out), ["Focus complete!"]);
    assert!(
        bubbles(&out).is_empty(),
        "hidden: the toast carries the news"
    );
}

#[test]
fn hydration_check_ins_notify_and_wait_for_a_sleeping_rocky() {
    let mut h = Harness::with(
        Settings {
            hydration_enabled: true,
            hydration_interval_min: 10,
            ..calm_settings()
        },
        returning(),
    );
    h.dt_ms = 200;
    let out = h.run_for(10 * 60_000 + 400);
    assert_eq!(notifies(&out), ["Rocky check-in"]);
    assert!(bubbles(&out).contains(&lines::WELLNESS[0]));
    h.menu(MenuCmd::TakeNap);
    let out = h.run_for(15 * 60_000);
    assert!(notifies(&out).is_empty(), "held while asleep");
    let mut out = h.send(Input::RockyClick);
    out.extend(h.run_for(4_000));
    assert_eq!(notifies(&out), ["Rocky check-in"]);
    assert!(
        bubbles(&out).contains(&lines::WELLNESS[1]),
        "after the wake greeting"
    );
}

#[test]
fn petting_rocky_is_happy_and_has_a_cooldown() {
    let mut h = Harness::new();
    h.tick();
    let out = h.menu(MenuCmd::Pet);
    assert!(lines::PET.contains(&bubbles(&out)[0]));
    // The first pet is warm but not yet the climax: a soft chord.
    let gain = sounds(&out)
        .iter()
        .find(|(s, _)| *s == Sound::Happy)
        .map(|&(_, g)| g)
        .expect("a happy chord");
    assert!((0.55..=0.85).contains(&gain), "{gain}");
    h.menu(MenuCmd::Pet);
    assert_eq!(h.pet.bond().data().pets_count, 2);
    assert_eq!(h.pet.bond().points(), bond::PET_POINTS);
    assert!(saved_states(&out).iter().any(|s| s.bond.pets_count == 1));
}

#[test]
fn level_ups_notify_and_update_the_tray() {
    let mut state = returning();
    state.bond.points = 14;
    let mut h = Harness::with(calm_settings(), state);
    h.tick();
    let mut out = h.menu(MenuCmd::Pet);
    assert_eq!(notifies(&out), ["Friendship level up!"]);
    assert!(
        matches!(tray(&out), Some(Output::UpdateTray { bond_title, .. })
        if bond_title == "Question Friend (Lv 2)")
    );
    out.extend(h.run_for(6_000));
    assert!(
        bubbles(&out).contains(&FriendshipBond::level_up_message(2).as_str()),
        "celebrated after the pet reaction"
    );
}

#[test]
fn stunt_builds_props_and_finishes_with_ta_da() {
    let mut h = Harness::new();
    h.tick();
    let out = h.menu(MenuCmd::BuildStunt);
    assert_eq!(bubbles(&out), [lines::STUNT_START]);
    assert_eq!(h.pet.body().commands.last(), Some(&BodyCommand::BuildStunt));
    assert_eq!(h.state(), BrainState::Stunt);
    let ladder = Prop::Ladder {
        x: 960,
        bottom_y: 1032,
        top_y: 600,
        progress: 0.5,
    };
    h.pet.body_mut().prop = Some(ladder);
    assert!(h.tick().contains(&Output::ShowProp(ladder)));
    assert!(
        !h.tick().contains(&Output::ShowProp(ladder)),
        "only on change"
    );
    h.pet.body_mut().script.push(BodyEvent::ClimbStarted);
    assert_eq!(bubbles(&h.tick()), [lines::STUNT_CLIMB]);
    h.pet.body_mut().script.push(BodyEvent::ZipStarted);
    assert_eq!(bubbles(&h.tick()), [lines::STUNT_ZIP]);
    h.pet.body_mut().prop = None;
    h.pet.body_mut().script.push(BodyEvent::StuntFinished);
    let out = h.tick();
    assert!(out.contains(&Output::HideProp));
    assert_eq!(bubbles(&out), [lines::STUNT_DONE]);
    assert_eq!(h.state(), BrainState::Reacting);
}

#[test]
fn a_stuck_stunt_is_called_off() {
    let mut h = Harness::new();
    h.tick();
    h.menu(MenuCmd::BuildStunt);
    h.dt_ms = 200;
    h.run_for(u64::from(brain::STUNT_TIMEOUT_MS) + 400);
    assert!(h.pet.body().commands.contains(&BodyCommand::CancelStunt));
    assert_eq!(h.state(), BrainState::Roaming);
}

#[test]
fn naps_jazz_hands_and_footsteps() {
    let mut h = Harness::with(
        Settings {
            footstep_sounds: true,
            ..calm_settings()
        },
        returning(),
    );
    h.tick();
    let out = h.menu(MenuCmd::JazzHands);
    assert!(lines::JAZZ_HANDS.contains(&bubbles(&out)[0]));
    assert_eq!(h.state(), BrainState::Greeting);
    let out = h.menu(MenuCmd::TakeNap);
    assert_eq!(bubbles(&out), [lines::SLEEP]);
    assert_eq!(h.state(), BrainState::Sleeping);
    h.send(Input::RockyClick);
    h.pet.body_mut().script.push(BodyEvent::Footstep);
    assert_eq!(sounds(&h.tick()), [(Sound::Step, brain::FOOTSTEP_GAIN)]);
}

#[test]
fn menu_interactions_bring_a_hidden_rocky_back() {
    let mut h = Harness::new();
    h.tick();
    h.send(Input::HotkeyPressed);
    let out = h.menu(MenuCmd::AskQuestion);
    assert_eq!(panels(&out).len(), 1);
    assert!(h.pet.is_visible());
}

#[test]
fn bubbles_time_out_or_can_be_dismissed() {
    let mut h = Harness::new();
    h.tick();
    h.menu(MenuCmd::JazzHands);
    let out = h.run_for(u64::from(brain::GREETING_MS) + 100);
    assert!(out.contains(&Output::HideBubble));
    h.menu(MenuCmd::Pet);
    let out = h.send(Input::BubbleDismiss);
    assert!(out.contains(&Output::HideBubble));
    assert_eq!(h.state(), BrainState::Roaming, "stops talking");
}

#[test]
fn the_bubble_follows_rocky() {
    let mut h = Harness::new();
    h.tick();
    h.menu(MenuCmd::JazzHands);
    h.pet.body_mut().foot = Vec2::new(1200.0, 1032.0);
    let out = h.tick();
    assert!(
        out.iter()
            .any(|o| matches!(o, Output::ShowBubble { anchor, .. } if anchor.x == 1200))
    );
}

#[test]
fn quitting_saves_everything_then_exits() {
    let mut h = Harness::new();
    h.tick();
    h.menu(MenuCmd::Pet);
    let out = h.menu(MenuCmd::Quit);
    assert_eq!(out.len(), 3);
    assert!(matches!(&out[0], Output::SaveState(s) if s.bond.pets_count == 1 && !s.first_run));
    assert!(matches!(&out[1], Output::SaveSettings(_)));
    assert_eq!(out[2], Output::Exit);
    assert!(
        h.send(Input::Tick {
            dt_ms: 33,
            now_ms: T0
        })
        .is_empty()
    );
}

#[test]
fn state_is_autosaved_while_running() {
    let mut h = Harness::new();
    h.dt_ms = 200;
    let out = h.run_for(u64::from(rocky_core::pet::AUTOSAVE_MS) + 1_000);
    let saved = saved_states(&out);
    assert_eq!(saved.len(), 1);
    assert!(saved[0].last_seen_epoch_s > T0 / 1000);
}

#[test]
fn same_seed_and_inputs_give_the_same_outputs() {
    let script = |seed: u64| {
        let mut pet = Pet::with_body(
            Settings {
                interaction_interval_s: 30,
                sleep_timeout_s: 60,
                ..Default::default()
            },
            PersistedState::default(),
            seed,
            ScriptedBody::default(),
        );
        let mut out = Vec::new();
        pet.handle(Input::MonitorsChanged(vec![monitor()]), &mut out);
        for i in 0..20_000u64 {
            pet.handle(
                Input::Tick {
                    dt_ms: 33,
                    now_ms: T0 + i * 33,
                },
                &mut out,
            );
            if i % 1500 == 700 {
                pet.handle(Input::RockyClick, &mut out);
            }
            if i % 1500 == 760 {
                pet.handle(Input::PanelPick(1), &mut out);
            }
        }
        out
    };
    assert_eq!(script(99), script(99));
    assert_ne!(script(99), script(100));
}

#[test]
fn random_input_storm_keeps_the_protocol() {
    let mut rng = fastrand::Rng::with_seed(2026);
    let mut h = Harness::with(
        Settings {
            interaction_interval_s: 30,
            sleep_timeout_s: 30,
            pomodoro_focus_min: 1,
            pomodoro_break_min: 1,
            hydration_interval_min: 10,
            ..Default::default()
        },
        PersistedState::default(),
    );
    let menu: Vec<MenuCmd> = MenuCmd::ALL
        .into_iter()
        .filter(|&c| c != MenuCmd::Quit)
        .collect();
    for _ in 0..20_000 {
        let cursor = Vec2::new(rng.f32() * 1920.0, rng.f32() * 1080.0);
        let ship = IRect::from_xywh(
            rng.i32(-200..1800),
            rng.i32(-100..1000),
            rng.i32(0..400),
            rng.i32(0..300),
        );
        let input = match rng.u32(..48) {
            0 => Input::RockyClick,
            1 => Input::RockyDragStart { cursor },
            2 => Input::RockyDragMove { cursor },
            3 => Input::RockyDragEnd { cursor },
            4 => Input::PanelPick(rng.usize(..5)),
            5 => Input::PanelDropOnRocky(rng.usize(..5)),
            6 => Input::PanelDismiss,
            7 => Input::BubbleDismiss,
            8 => Input::MenuAction(menu[rng.usize(..menu.len())]),
            9 => Input::HotkeyPressed,
            10 => Input::FullscreenChanged(rng.bool()),
            11 => Input::ShowRequested,
            12 => Input::PanelHover(Some(rng.usize(..4))),
            13 => Input::ShipOpened { rect: ship },
            14 => Input::ShipMoved { rect: ship },
            15 => Input::ShipMinimized,
            16 => Input::ShipTrophyClicked(TrophyId::ALL[rng.usize(..6)]),
            17 => Input::ShipCallRocky,
            18 | 19 => Input::RockyPetStroke { cursor },
            _ => {
                h.dt_ms = rng.u32(1..=250);
                h.tick();
                continue;
            }
        };
        let out = h.send(input);
        assert!(
            !out.iter()
                .any(|o| matches!(o, Output::MoveAndRender { .. } | Output::Exit)),
            "{out:?}"
        );
    }
    let quit = h.send(Input::QuitRequested);
    assert_eq!(quit.last(), Some(&Output::Exit));
}
