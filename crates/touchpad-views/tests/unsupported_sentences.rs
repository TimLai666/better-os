//! Ticket 131: every reason an adapter can give for an action it cannot
//! perform reads as its own sentence in both languages on the Touchpad page
//! (Better Manager's and the standalone window's), never as the adapter's
//! English detail. The owner's page showed "the active adapter did not
//! declare this action at all" and "GNOME 46's window picker is the overview
//! itself …" as they were.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use better_actions::{ActionSupport, DesktopAction};
use touchpad_session::SessionAdapter;
use touchpad_views::i18n::{Locale, unsupported_sentence};

/// The source with its comment lines and its `#[cfg(test)]` module removed:
/// what ships.
fn production(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = String::new();
    for (index, line) in lines.iter().enumerate() {
        if line.trim() == "#[cfg(test)]"
            && lines
                .get(index + 1)
                .is_some_and(|next| next.trim_start().starts_with("mod "))
        {
            break;
        }
        if line.trim_start().starts_with("//") {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// The first argument of every `ActionSupport::unsupported(` and
/// `InvocationOutcome::unsupported(` written as a literal.
fn reasons_in(directory: &Path, into: &mut BTreeSet<String>) {
    for entry in std::fs::read_dir(directory).unwrap().flatten() {
        let path = entry.path();
        if path.is_dir() {
            reasons_in(&path, into);
            continue;
        }
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let text = production(&std::fs::read_to_string(&path).unwrap());
        for call in [
            "ActionSupport::unsupported(",
            "InvocationOutcome::unsupported(",
        ] {
            for (at, _) in text.match_indices(call) {
                let rest = text[at + call.len()..].trim_start();
                if let Some(literal) = rest.strip_prefix('"') {
                    let end = literal.find('"').unwrap();
                    into.insert(literal[..end].to_string());
                }
            }
        }
    }
}

fn assert_has_sentences(reason: &str) {
    let en = unsupported_sentence(reason, Locale::EnUs)
        .unwrap_or_else(|| panic!("{reason} has no English sentence"));
    let zh = unsupported_sentence(reason, Locale::ZhTw)
        .unwrap_or_else(|| panic!("{reason} has no zh-TW sentence"));
    assert_ne!(en, zh, "{reason}");
    assert!(!en.contains(reason) && !zh.contains(reason), "{reason}");
}

#[test]
fn every_reason_an_adapter_writes_has_a_sentence_in_both_languages() {
    let crates = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("..");
    let mut reasons = BTreeSet::new();
    for member in ["touchpad-session", "better-actions", "touchpad-gestures"] {
        reasons_in(&crates.join(member).join("src"), &mut reasons);
    }
    // The scan must find the two the owner's page showed raw.
    for required in [
        "actions.adapter_declares_no_support",
        "gnome.no_per_application_window_picker",
    ] {
        assert!(reasons.contains(required), "the scan missed {required}");
    }
    for reason in &reasons {
        assert_has_sentences(reason);
    }
}

#[test]
fn every_action_the_gnome_adapter_cannot_perform_has_a_sentence() {
    let bridge = std::sync::Arc::new(touchpad_session::FakeShellBridge::new());
    let adapter = touchpad_session::GnomeShellAdapter::connect(Box::new(
        touchpad_session::gnome::SharedShellBridge(bridge),
    ))
    .expect("a shell adapter");
    let mut seen = 0;
    for action in DesktopAction::catalog() {
        if let ActionSupport::Unsupported { reason, .. } = adapter.support(&action) {
            assert_has_sentences(&reason);
            seen += 1;
        }
    }
    assert!(seen > 0, "the GNOME adapter declared every action");
}
