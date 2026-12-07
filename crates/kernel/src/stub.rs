//! The stub kernel: what the router answers in a build without solidcore (`--no-default-features`,
//! `cargo xtask kernel-stub`, docs/design/kernel-layer.md §3 "The acceptance test"). It makes no
//! geometry: each family's call refuses in its own refusal type with [`NO_KERNEL`], a form only a
//! kernel makes (a spline) is [`Never`], and the runtime's cancel token works as a kernel's does,
//! since work outside the kernel (a sketch solve) stops with it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// The words of every stub refusal.
pub const NO_KERNEL: &str = "this build has no geometry kernel";

/// A form only a kernel makes. The stub makes none, so a value of a type that holds one (a
/// spline) never exists in the stub build, and its readers need no answer.
#[derive(Clone, Copy, Debug)]
pub enum Never {}

/// The stub build's cancel token: shared, cooperative, and with the kernel token's rules. Clones
/// share it; cancelling any clone stops every one; a token made by [`Token::either`] is cancelled
/// when either of the two is, and cancelling it cancels only the first; a counting token is
/// cancelled from its `n`-th poll on.
#[derive(Clone, Debug, Default)]
pub struct Token {
    own: Arc<AtomicBool>,
    also: Vec<Arc<AtomicBool>>,
    /// The polls counted so far, shared by clones, and the poll the token is cancelled from.
    polls: Option<(Arc<AtomicU64>, u64)>,
}

impl Token {
    /// A token that counts its polls and is cancelled from its `n`-th on (0 or 1: from the first).
    pub(crate) fn after_polls(n: u64) -> Token {
        Token { polls: Some((Arc::new(AtomicU64::new(0)), n.max(1))), ..Token::default() }
    }

    /// Cancels this token and every clone of it.
    pub(crate) fn cancel(&self) {
        self.own.store(true, Ordering::SeqCst);
    }

    /// Whether the token is cancelled; a counting token counts this poll.
    pub(crate) fn is_cancelled(&self) -> bool {
        if let Some((count, from)) = &self.polls
            && count.fetch_add(1, Ordering::SeqCst).saturating_add(1) >= *from
        {
            self.cancel();
        }
        self.own.load(Ordering::SeqCst) || self.also.iter().any(|t| t.load(Ordering::SeqCst))
    }

    /// A token cancelled when this one or `other` is; cancelling it cancels this one only.
    pub(crate) fn either(&self, other: &Token) -> Token {
        let mut also = self.also.clone();
        also.push(Arc::clone(&other.own));
        also.extend(other.also.iter().cloned());
        Token { own: Arc::clone(&self.own), also, polls: self.polls.clone() }
    }
}

/// The stub kernel's runtime, called as the router calls a kernel's
/// ([`solidcraft_kernel_api::runtime::Runtime`]): its tokens are [`Token`], no work of a kernel
/// runs on any thread to stop with, and no call of it fails.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stub;

impl Stub {
    pub(crate) fn new_token(self) -> Token {
        Token::default()
    }

    pub(crate) fn token_after_polls(self, n: u64) -> Token {
        Token::after_polls(n)
    }

    pub(crate) fn cancel(self, token: &Token) {
        token.cancel();
    }

    pub(crate) fn is_cancelled(self, token: &Token) -> bool {
        token.is_cancelled()
    }

    pub(crate) fn either(self, token: &Token, other: &Token) -> Token {
        token.either(other)
    }

    pub(crate) fn stop_token(self) -> Option<Token> {
        None
    }

    pub(crate) fn take_failure_code(self) -> Option<solidcraft_kernel_api::runtime::FailureCode> {
        None
    }
}
