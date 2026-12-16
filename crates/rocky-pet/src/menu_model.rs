//! The one menu shared by the tray icon and Rocky's right-click, plus the tray tooltip.
//! Platform-neutral data; `win::menu` turns it into an `HMENU`.

use rocky_core::{MenuCmd, Output};

use crate::release::VERSION;
use crate::update::agent::Offer;

/// The last `Output::UpdateTray` (plus the settings bits the menu shows as checks).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrayState {
    pub visible: bool,
    pub muted: bool,
    pub paused: bool,
    pub focus_label: String,
    pub bond_title: String,
    pub hotkey: String,
}

impl Default for TrayState {
    fn default() -> Self {
        Self {
            visible: true,
            muted: false,
            paused: false,
            focus_label: "Start focus".to_owned(),
            bond_title: String::new(),
            hotkey: rocky_core::Settings::DEFAULT_HOTKEY.to_owned(),
        }
    }
}

impl TrayState {
    /// The state carried by an `Output::UpdateTray`, if `out` is one.
    pub fn from_output(out: &Output) -> Option<Self> {
        match out {
            Output::UpdateTray {
                visible,
                muted,
                paused,
                focus_label,
                bond_title,
                hotkey,
            } => Some(Self {
                visible: *visible,
                muted: *muted,
                paused: *paused,
                focus_label: focus_label.clone(),
                bond_title: bond_title.clone(),
                hotkey: hotkey.clone(),
            }),
            _ => None,
        }
    }
}

/// One menu line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    /// A greyed-out caption (the bond title).
    Header(String),
    Item {
        cmd: MenuCmd,
        /// May contain `\t` followed by a right-aligned accelerator hint.
        label: String,
        checked: bool,
        /// Drawn bold (what a left click on the tray icon would do).
        default: bool,
    },
    Separator,
}

fn item(cmd: MenuCmd, label: impl Into<String>, checked: bool) -> Entry {
    Entry::Item {
        cmd,
        label: label.into(),
        checked,
        default: false,
    }
}

/// The menu for `state`; `free_roam` checks "Free roam", `update` is the update that waits.
/// That one is an entry like any other: no bold, no badge, nothing that nags.
pub fn entries(state: &TrayState, free_roam: bool, update: Option<&Offer>) -> Vec<Entry> {
    let hint = |label: &str| {
        if state.hotkey.is_empty() {
            label.to_owned()
        } else {
            format!("{label}\t{}", state.hotkey)
        }
    };
    let mut v = Vec::with_capacity(20);
    if !state.bond_title.is_empty() {
        v.push(Entry::Header(format!(
            "Rocky \u{2014} {}",
            state.bond_title
        )));
        v.push(Entry::Separator);
    }
    v.extend([
        item(MenuCmd::Pet, "Pet Rocky", false),
        item(MenuCmd::AskQuestion, "Ask me a question", false),
        item(MenuCmd::GiveGift, "Give a gift\u{2026}", false),
        item(MenuCmd::JazzHands, "Jazz hands!", false),
        item(MenuCmd::BuildStunt, "Build a Xenonite stunt", false),
        item(MenuCmd::TakeNap, "Take a nap", false),
        item(MenuCmd::RandomActivity, "Do Something Fun!", false),
        Entry::Separator,
        item(MenuCmd::ToggleFocus, state.focus_label.clone(), false),
        item(MenuCmd::ToggleRoamMode, "Free roam", free_roam),
        item(MenuCmd::TogglePause, "Pause", state.paused),
        item(MenuCmd::ToggleMute, "Mute", state.muted),
        Entry::Separator,
        Entry::Item {
            cmd: MenuCmd::ToggleHide,
            label: hint(if state.visible {
                "Hide Rocky"
            } else {
                "Show Rocky"
            }),
            checked: false,
            default: true,
        },
        item(MenuCmd::OpenShip, "Open Blip-A Ship", false),
        item(MenuCmd::OpenSettings, "Settings\u{2026}", false),
        item(MenuCmd::CheckForUpdates, "Check for updates", false),
    ]);
    v.extend(update.map(|offer| {
        let label = match offer {
            Offer::Restart(version) => format!("Update to {version} (restarts Rocky)"),
            Offer::Page(version) => format!("Get Rocky {version} from GitHub\u{2026}"),
        };
        item(MenuCmd::InstallUpdate, label, false)
    }));
    v.extend([Entry::Separator, item(MenuCmd::Quit, "Quit", false)]);
    v
}

/// Longest tooltip `NOTIFYICONDATAW::szTip` holds (128 UTF-16 units incl. the NUL).
pub const TIP_MAX: usize = 127;

/// The tray tooltip, e.g. "Rocky 0.1.0 — Best Friends (Lv 4) · muted".
pub fn tooltip(state: &TrayState) -> String {
    let mut s = format!("Rocky {VERSION}");
    if !state.bond_title.is_empty() {
        s.push_str(" \u{2014} ");
        s.push_str(&state.bond_title);
    }
    for (on, word) in [
        (!state.visible, "hidden"),
        (state.paused, "paused"),
        (state.muted, "muted"),
    ] {
        if on {
            s.push_str(" \u{b7} ");
            s.push_str(word);
        }
    }
    truncate_utf16(&s, TIP_MAX)
}

/// `s` cut to at most `max` UTF-16 code units, never splitting a surrogate pair.
pub fn truncate_utf16(s: &str, max: usize) -> String {
    let mut units = 0;
    let mut out = String::new();
    for c in s.chars() {
        units += c.len_utf16();
        if units > max {
            break;
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use rocky_core::update::Version;

    use super::*;

    fn cmds(entries: &[Entry]) -> Vec<MenuCmd> {
        entries
            .iter()
            .filter_map(|e| match e {
                Entry::Item { cmd, .. } => Some(*cmd),
                _ => None,
            })
            .collect()
    }

    fn find(entries: &[Entry], want: MenuCmd) -> (String, bool, bool) {
        entries
            .iter()
            .find_map(|e| match e {
                Entry::Item {
                    cmd,
                    label,
                    checked,
                    default,
                } if *cmd == want => Some((label.clone(), *checked, *default)),
                _ => None,
            })
            .unwrap()
    }

    fn offer() -> Offer {
        Offer::Restart(Version::parse("0.2.0").unwrap())
    }

    #[test]
    fn an_update_is_offered_once_and_quietly() {
        let state = TrayState::default();
        let e = entries(&state, false, Some(&offer()));
        assert_eq!(
            find(&e, MenuCmd::InstallUpdate),
            ("Update to 0.2.0 (restarts Rocky)".into(), false, false)
        );
        let page = Offer::Page(Version::parse("0.2.0").unwrap());
        let e = entries(&state, false, Some(&page));
        let label = find(&e, MenuCmd::InstallUpdate).0;
        assert_eq!(label, "Get Rocky 0.2.0 from GitHub\u{2026}");
        assert!(!tooltip(&state).contains("0.2.0"));
    }

    #[test]
    fn every_command_appears_exactly_once() {
        let e = entries(&TrayState::default(), false, Some(&offer()));
        let mut got = cmds(&e);
        got.sort();
        let mut all = MenuCmd::ALL.to_vec();
        all.sort();
        assert_eq!(got, all);
        let e = entries(&TrayState::default(), false, None);
        all.retain(|c| *c != MenuCmd::InstallUpdate);
        let mut got = cmds(&e);
        got.sort();
        assert_eq!(got, all, "no update, no entry for it");
        assert!(!matches!(e.first(), Some(Entry::Separator)));
        assert!(!matches!(e.last(), Some(Entry::Separator)));
        assert_eq!(cmds(&e).last(), Some(&MenuCmd::Quit));
    }

    #[test]
    fn labels_and_checks_follow_the_state() {
        let state = TrayState {
            visible: false,
            muted: true,
            paused: true,
            focus_label: "Stop focus (12:34 left)".into(),
            bond_title: "Best Friends (Lv 4)".into(),
            hotkey: "Ctrl+Alt+R".into(),
        };
        let e = entries(&state, true, None);
        assert_eq!(
            e[0],
            Entry::Header("Rocky \u{2014} Best Friends (Lv 4)".into())
        );
        assert_eq!(
            find(&e, MenuCmd::ToggleHide),
            ("Show Rocky\tCtrl+Alt+R".into(), false, true)
        );
        assert!(find(&e, MenuCmd::ToggleMute).1);
        assert!(find(&e, MenuCmd::TogglePause).1);
        assert!(find(&e, MenuCmd::ToggleRoamMode).1);
        assert_eq!(find(&e, MenuCmd::ToggleFocus).0, "Stop focus (12:34 left)");

        let visible = TrayState {
            hotkey: String::new(),
            ..TrayState::default()
        };
        let e = entries(&visible, false, None);
        assert_eq!(find(&e, MenuCmd::ToggleHide).0, "Hide Rocky");
        assert!(!find(&e, MenuCmd::ToggleRoamMode).1);
        assert!(
            !matches!(e[0], Entry::Header(_)),
            "no header without a bond title"
        );
    }

    #[test]
    fn from_output_reads_update_tray_only() {
        let out = Output::UpdateTray {
            visible: false,
            muted: true,
            paused: false,
            focus_label: "f".into(),
            bond_title: "b".into(),
            hotkey: "h".into(),
        };
        let s = TrayState::from_output(&out).unwrap();
        assert!(!s.visible && s.muted && !s.paused);
        assert_eq!((s.focus_label.as_str(), s.hotkey.as_str()), ("f", "h"));
        assert_eq!(TrayState::from_output(&Output::Exit), None);
    }

    #[test]
    fn tooltip_lists_flags_and_fits() {
        let mut s = TrayState::default();
        assert_eq!(tooltip(&s), format!("Rocky {VERSION}"));
        s.bond_title = "Pals".into();
        s.visible = false;
        s.muted = true;
        assert_eq!(
            tooltip(&s),
            format!("Rocky {VERSION} \u{2014} Pals \u{b7} hidden \u{b7} muted")
        );
        s.bond_title = "\u{1F980}".repeat(100); // astral chars: 2 UTF-16 units each
        let t = tooltip(&s);
        assert!(t.encode_utf16().count() <= TIP_MAX);
        assert!(t.ends_with('\u{1F980}'), "no split surrogate");
    }

    #[test]
    fn truncate_utf16_edges() {
        assert_eq!(truncate_utf16("abc", 2), "ab");
        assert_eq!(truncate_utf16("abc", 9), "abc");
        assert_eq!(truncate_utf16("a\u{1F980}", 2), "a");
        assert_eq!(truncate_utf16("", 0), "");
    }
}
