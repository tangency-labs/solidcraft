//! The stub kernel: what the router answers in a build without solidcore (`--no-default-features`,
//! `cargo xtask kernel-stub`, docs/design/kernel-layer.md §3 "The acceptance test"). It makes no
//! geometry: each family's call refuses in its own refusal type with [`NO_KERNEL`], a form only a
//! kernel makes (a spline) is [`Never`], and the runtime's cancel token works as a kernel's does,
//! since work outside the kernel (a sketch solve) stops with it.

/// The stub build's bodies built face by face: the assembly is kernel-api's, its body refused.
pub mod assemble;
/// The stub build's weld beads, under the solidcore build's names, each refused.
pub mod bead;
/// The stub build's bodies: one another kernel holds, each operation on its geometry refused.
pub mod body;
/// The stub build's DXF geometry: every path refused, no check passed.
pub(crate) mod dxf;
/// The stub build's direction and frame measures, unanswered.
pub mod edge_turn;
/// The stub build's exact face and edge reads, each refused.
pub mod eval_geometry;
/// The stub build's STEP and IGES export: kernel-api's values, every write refused.
pub mod export;
/// The stub build's Forms maths, each call refused or unanswered.
pub mod form_services;
/// The stub build's hidden lines: kernel-api's values, every drawing refused.
pub mod hlr;
/// The stub build's check of an import's parts (none runs) and its STEP reads (refused).
pub mod import;
/// The stub build's analytic surfaces of a record's faces, unanswered.
pub mod offset;
/// The stub build's modelling operations and reads not yet in kernel-api's families, each refused.
pub mod ops;
/// The stub build's sweep path searches, unanswered.
pub mod path;
/// The stub build's process-level kernel calls: guards, crash checks, pools, memory, profile, fuzz.
pub mod process;
/// The stub build's exact record queries, each refused or answered with nothing.
pub mod query;
/// The stub build's modelling operations sent to a registered kernel (a kernel library), the one
/// kernel a build without solidcore can model with.
pub(crate) mod route;
/// The stub build's checks of a feature's results: none left for later, a body's own refused.
pub mod validation;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// The words of every stub refusal.
pub const NO_KERNEL: &str = "this build has no geometry kernel";

/// The stub's answer to a call whose interface cannot refuse (a predicate, a measure, a list):
/// `answer`, a value no caller can take for a real one (false, NaN, nothing), counted through
/// [`solidcraft_kernel_api::asked::fell_back`] as `stub <call>` so the stub build reports how
/// often it answered without a kernel ([`crate::held_kernel::fallbacks`]). The first of each is
/// logged.
pub(crate) fn unanswered<T>(call: &str, answer: T) -> T {
    let what = format!("stub {call}");
    if solidcraft_kernel_api::asked::fell_back(&what) {
        log::warn!("{what}: {NO_KERNEL}, so it answers with a value no caller takes for an answer");
    }
    answer
}

/// A form only a kernel makes. The stub makes none, so a value of a type that holds one (a
/// spline) never exists in the stub build, and its readers need no answer.
#[derive(Clone, Copy, Debug, PartialEq)]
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

    /// Runs `f` with a panic in it caught, as the kernel guards its own calls: a refusal comes
    /// back as it is, and a panic as the kernel's internal error naming `call`. The stub keeps
    /// no failure codes, so `kind` names nothing.
    pub(crate) fn guarded_refusable<T, R>(
        self,
        call: &'static str,
        _kind: &'static str,
        f: impl FnOnce() -> Result<T, R>,
    ) -> crate::Result<Result<T, R>> {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|p| {
            let words = p.downcast_ref::<&str>().map(|s| (*s).to_owned()).or_else(|| p.downcast_ref::<String>().cloned()).unwrap_or_default();
            crate::KernelError::Internal(format!("{call}: {words}"))
        })
    }
}

#[cfg(test)]
mod guarded_tests {
    use super::*;

    /// A refusal comes back as it is; a panic as the kernel's internal error naming the call.
    #[test]
    #[allow(clippy::panic)]
    fn a_guarded_call_keeps_its_refusal_and_catches_its_panic() {
        assert_eq!(Stub.guarded_refusable("frame_member", "FrameMember", || Err::<(), _>("no path")), Ok(Err("no path")));
        assert_eq!(Stub.guarded_refusable("frame_member", "FrameMember", || Ok::<_, String>(3)), Ok(Ok(3)));
        let caught = Stub.guarded_refusable("frame_member", "FrameMember", || -> Result<(), String> { panic!("index out of bounds") });
        assert_eq!(caught, Err(crate::KernelError::Internal("frame_member: index out of bounds".into())));
    }
}

#[cfg(test)]
mod unanswered_tests {
    use super::*;

    /// Every answer the stub gives where it cannot refuse is counted under its call's name.
    #[test]
    fn an_unanswered_call_is_counted() {
        let count = || solidcraft_kernel_api::asked::fallbacks().into_iter().find(|(k, _)| k == "stub test::call").map_or(0, |(_, n)| n);
        let before = count();
        assert!(unanswered("test::call", f64::NAN).is_nan());
        assert!(!unanswered("test::call", false));
        assert_eq!(count(), before + 2);
    }
}
