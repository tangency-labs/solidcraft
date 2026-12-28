//! SolidCraft: the keys an input method has been given and not answered yet, and what the
//! application asked of it meanwhile.
//!
//! libX11 waits for the answer to most requests about an input context. An input method that itself
//! waits for our reply about a key (ibus and fcitx both can) holds that answer back, and the two
//! wait for each other for good. A context destroyed at that moment takes its keys with it. So a
//! request waits until the keys are back.

use std::collections::{HashMap, VecDeque};
use std::os::raw::c_int;
use std::time::{Duration, Instant};

use super::ffi;

/// How long a key can be out before it counts as kept by the input method, which answers nothing
/// for a key that it composes with.
const KEPT_AFTER: Duration = Duration::from_millis(300);

/// A key event: its keycode, and `KeyPress` or `KeyRelease`.
pub type Key = (u32, c_int);

/// The keys of one context that its input method has.
#[derive(Debug, Default)]
pub struct SentKeys {
    keys: VecDeque<Key>,
    last: Option<Instant>,
    kept: bool,
    /// A composition was ended then, and its text may still come.
    ended: Option<Instant>,
}

impl SentKeys {
    /// The input method took this key.
    pub fn sent(&mut self, key: Key, now: Instant) {
        self.keys.push_back(key);
        self.last = Some(now);
    }

    /// This key came by without being taken: the input method gave it back, and as it answers in
    /// order, it kept the ones before it.
    pub fn returned(&mut self, key: Key) {
        if let Some(before) = self.keys.iter().position(|sent| *sent == key) {
            self.kept |= self.keys.iter().take(before).any(|(_, kind)| *kind == ffi::KeyPress);
            self.keys.drain(..=before);
        }
    }

    /// Whether this key may be one that the input method gives back.
    pub fn is_out(&self, key: Key) -> bool {
        self.keys.contains(&key)
    }

    /// Whether no answer is on its way: every key is back, or the last one went long ago.
    pub fn all_answered(&self, now: Instant) -> bool {
        self.answered_by().is_none_or(|by| now >= by)
    }

    /// When the answers still out stop being waited for, `None` with none out.
    pub fn answered_by(&self) -> Option<Instant> {
        let last = self.last.filter(|_| !self.keys.is_empty());
        last.max(self.ended).map(|then| then + KEPT_AFTER)
    }

    /// Whether the input method kept a key since the last [`Self::end`], so may be composing.
    pub fn may_compose(&self) -> bool {
        self.kept || self.keys.iter().any(|(_, kind)| *kind == ffi::KeyPress)
    }

    /// The composition was ended. An input method can send its text after it has said so.
    pub fn end(&mut self, now: Instant) {
        *self = Self { ended: Some(now), ..Self::default() };
    }

    /// Text came from the input method.
    pub fn text_came(&mut self) {
        self.ended = None;
    }
}

/// What the application asked for one window since the input method was last free to answer.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Asked {
    /// The last word on whether input methods are allowed.
    pub allowed: Option<bool>,
    /// They were turned off at some point, which ends a composition even if they are on again.
    pub ends_composition: bool,
    pub spot: Option<(i16, i16)>,
}

impl Asked {
    pub fn allow(&mut self, allowed: bool) {
        self.allowed = Some(allowed);
        self.ends_composition |= !allowed;
    }
}

pub type AskedByWindow = HashMap<ffi::Window, Asked>;

#[cfg(test)]
mod tests {
    use super::*;

    const A: Key = (38, ffi::KeyPress);
    const A_UP: Key = (38, ffi::KeyRelease);
    const B: Key = (56, ffi::KeyPress);

    #[test]
    fn a_key_is_out_until_it_comes_back() {
        let now = Instant::now();
        let mut keys = SentKeys::default();
        assert!(keys.all_answered(now));
        keys.sent(A, now);
        assert!(keys.is_out(A) && !keys.is_out(A_UP) && !keys.all_answered(now));
        keys.returned(A_UP);
        assert!(!keys.all_answered(now), "another key says nothing about this one");
        keys.returned(A);
        assert!(keys.all_answered(now) && !keys.may_compose());
    }

    #[test]
    fn a_key_before_one_that_came_back_was_kept() {
        let now = Instant::now();
        let mut keys = SentKeys::default();
        keys.sent(A, now);
        keys.sent(A_UP, now);
        keys.returned(A_UP);
        assert!(keys.all_answered(now) && keys.may_compose());
        keys.sent(B, now);
        keys.returned(B);
        assert!(keys.may_compose(), "the first key is still in the composition");
        keys.end(now);
        assert!(!keys.may_compose() && !keys.all_answered(now), "its text may still come");
        keys.text_came();
        assert!(keys.all_answered(now));
    }

    #[test]
    fn a_key_that_never_comes_back_does_not_hold_requests_for_good() {
        let now = Instant::now();
        let mut keys = SentKeys::default();
        keys.sent(A, now);
        assert!(!keys.all_answered(now + KEPT_AFTER / 2));
        assert!(keys.all_answered(now + KEPT_AFTER) && keys.may_compose());
        keys.end(now);
        assert!(keys.all_answered(now + KEPT_AFTER));
    }

    #[test]
    fn the_wait_ends_a_while_after_the_last_key_or_the_end() {
        let (now, later) = (Instant::now(), Instant::now() + KEPT_AFTER / 3);
        let mut keys = SentKeys::default();
        assert_eq!(keys.answered_by(), None);
        keys.sent(A, now);
        keys.sent(B, later);
        assert_eq!(keys.answered_by(), Some(later + KEPT_AFTER));
        keys.returned(B);
        assert_eq!(keys.answered_by(), None, "with every key back nothing is waited for");
        keys.end(now);
        assert_eq!(keys.answered_by(), Some(now + KEPT_AFTER));
    }

    #[test]
    fn off_and_on_again_still_ends_the_composition() {
        let mut asked = Asked::default();
        asked.allow(true);
        assert!(!asked.ends_composition);
        asked.allow(false);
        asked.allow(true);
        assert_eq!(asked, Asked { allowed: Some(true), ends_composition: true, spot: None });
    }
}
