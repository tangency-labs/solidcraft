//! A design link that ends the page is not opened again by itself (#45882): the decision, in plain
//! Rust (tested natively).
//!
//! A phone's browser ends a page that needs more memory than it allows and loads it again. A page
//! that opens a large design from its link then opened it again, and ended again, without end. So
//! the page notes each link before it opens it, in storage that outlives a reload of the tab, and
//! takes the note back once the whole design has stayed on screen a while, or could not be opened. A page
//! that starts and finds the note for its own link asks first (`linked::Download::start`).

use std::collections::BTreeMap;

/// How long a design must stay shown, once all its parts are meshed, before its note goes
/// (seconds): the frames that put the last of them on the graphics card need the most memory.
pub const STAYS: f64 = 5.0;

/// The links being opened in this tab, each with how often it was tried. More than one: frames of
/// one page share the tab's storage.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Notes(BTreeMap<String, u32>);

impl Notes {
    /// The notes as stored; none when there are none or they can't be read.
    pub fn parse(stored: Option<&str>) -> Self {
        stored.and_then(|text| serde_json::from_str(text).ok()).map(Self).unwrap_or_default()
    }

    /// What to store; `None` when nothing is noted.
    pub fn text(&self) -> Option<String> {
        if self.0.is_empty() { None } else { serde_json::to_string(&self.0).ok() }
    }

    /// An earlier page of this tab began to open this very link and never got to show it.
    pub fn unfinished(&self, link: &str) -> bool {
        self.0.contains_key(link)
    }

    /// The link is about to be opened. Returns which attempt this is, from 1.
    pub fn begin(&mut self, link: &str) -> u32 {
        let attempt = self.0.entry(link.to_owned()).or_insert(0);
        *attempt = attempt.saturating_add(1);
        *attempt
    }

    /// The link's design is shown, or could not be opened: the page lived through it.
    pub fn end(&mut self, link: &str) {
        self.0.remove(link);
    }
}

/// A design on screen since `since` has stayed long enough at `now` (seconds).
pub fn stayed(since: f64, now: f64) -> bool {
    now - since >= STAYS
}
