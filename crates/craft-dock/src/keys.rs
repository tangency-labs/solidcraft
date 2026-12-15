//! Feature `keys`: the host's keyboard shortcuts for the actions both apps have, which the app
//! follows while docked (docs/docking-protocol.md, Keys). The host's set reaches the app before a
//! pass ([`take`], through [`crate::handoff`]); the app binds its commands for the actions it has
//! and answers which it bound and which it has none for ([`answer`]).

use crate::envelope::Failure;
use crate::protocol::{Bindings, KeysTaken};

/// The actions, by their well-known ids. New ones are added, never renamed.
pub mod actions {
    pub const UNDO: &str = "edit.undo";
    pub const REDO: &str = "edit.redo";
    pub const DELETE: &str = "edit.delete";
    pub const SELECT_ALL: &str = "edit.select_all";
    pub const COPY: &str = "edit.copy";
    pub const CUT: &str = "edit.cut";
    pub const PASTE: &str = "edit.paste";
    pub const NEW: &str = "file.new";
    pub const OPEN: &str = "file.open";
    pub const SAVE: &str = "file.save";
    pub const SAVE_AS: &str = "file.save_as";
    pub const FIT: &str = "view.fit";
    pub const HOME: &str = "view.home";
    pub const FRONT: &str = "view.front";
    pub const BACK: &str = "view.back";
    pub const LEFT: &str = "view.left";
    pub const RIGHT: &str = "view.right";
    pub const TOP: &str = "view.top";
    pub const BOTTOM: &str = "view.bottom";
    pub const ISOMETRIC: &str = "view.isometric";
    pub const SEARCH: &str = "commands.search";

    /// Every action, in the protocol document's order.
    pub const ALL: &[&str] = &[
        UNDO, REDO, DELETE, SELECT_ALL, COPY, CUT, PASTE, NEW, OPEN, SAVE, SAVE_AS, FIT, HOME, FRONT, BACK, LEFT, RIGHT, TOP, BOTTOM, ISOMETRIC,
        SEARCH,
    ];
}

/// The host's newest set of keys and its request, when one came since the last call.
pub fn take(ctx: &egui::Context) -> Option<(u64, Bindings)> {
    crate::handoff::take(ctx, crate::protocol::KEYS.0)
}

/// The app bound the host's keys of request `req`: the actions it applied and those it refused.
pub fn answer(ctx: &egui::Context, req: u64, taken: KeysTaken) {
    let result = serde_json::to_value(taken).map_err(Failure::unwritable);
    crate::handoff::answer(ctx, req, result);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::handoff::{ToApp, answers, give};
    use crate::protocol::Chord;

    /// The newest set replaces one the app has not taken; the app's answer goes as `keys.set`'s
    /// result.
    #[test]
    fn the_newest_keys_are_taken_and_answered_once() {
        let ctx = egui::Context::default();
        let set =
            |key: &str| -> Bindings { [(actions::UNDO.to_owned(), vec![Chord { key: key.to_owned(), command: true, ..Chord::default() }])].into() };
        assert_eq!(give(&ctx, 1, ToApp::Keys(set("z"))), None);
        assert_eq!(give(&ctx, 2, ToApp::Keys(set("u"))).map(|(req, f)| (req, f.code)), Some((1, crate::protocol::codes::KEYS_REPLACED.to_owned())));
        assert_eq!(take(&ctx), Some((2, set("u"))));
        let taken = KeysTaken { applied: vec![actions::UNDO.to_owned()], refused: [(actions::COPY.to_owned(), "none".to_owned())].into() };
        answer(&ctx, 2, taken.clone());
        assert_eq!(answers(&ctx), vec![(2, Ok(serde_json::to_value(taken).expect("writes")))]);
    }

    /// Every action is unique and named as the document names it.
    #[test]
    fn every_action_is_in_the_document() {
        const DOCUMENT: &str = include_str!("../../../docs/docking-protocol.md");
        let section = DOCUMENT.split_once("### Keys").and_then(|(_, rest)| rest.split_once("\n### ")).expect("the Keys section").0;
        for action in actions::ALL {
            assert!(section.contains(&format!("`{action}`")), "{action} is in the document's Keys section");
        }
        let mut sorted = actions::ALL.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), actions::ALL.len());
    }
}
