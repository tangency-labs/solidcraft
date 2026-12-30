//! Cooperative cancellation of planning, as `solidcore-ops` has it for its calls: an application
//! plans [`within`] a [`CancelToken`] (the kernel's), and the planner asks the token in its long
//! loops: the rounds that untangle and snap a face's boundary and that plan its faces, and before
//! each search of a face's nodes for a touch. Once the token is cancelled ([`CancelToken::cancel`],
//! from any thread) or its fuel is spent, the plan stops at its next ask with
//! [`crate::TessError::Stopped`]. A plan during which the token was cancelled is always that
//! error, never a plan with faces left out. A plan made outside any token asks nothing and is the
//! same as before.
//!
//! A plan reads the token once, where it starts on the calling thread, and its loops ask it on
//! that thread only: a token that counts its asks ([`CancelToken::after_polls`]) counts the same
//! asks on every run.

use std::cell::RefCell;

pub use solidcore::kernel::CancelToken;

use crate::{Result, TessError};

thread_local! {
    static CURRENT: RefCell<Option<CancelToken>> = const { RefCell::new(None) };
}

/// Runs `f` with `token` over the plans it makes on this thread, and puts back the token before
/// after it, also on a panic. Within another token already, `f` runs under one that is cancelled
/// when either is.
pub fn within<R>(token: &CancelToken, f: impl FnOnce() -> R) -> R {
    /// The token before, put back on drop.
    struct Restore(Option<CancelToken>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            CURRENT.with(|c| *c.borrow_mut() = previous);
        }
    }
    let next = match current() {
        Some(over) => token.either(&over),
        None => token.clone(),
    };
    let _restore = Restore(CURRENT.with(|c| c.replace(Some(next))));
    f()
}

/// The token over this thread's plans.
fn current() -> Option<CancelToken> {
    CURRENT.with(|c| c.borrow().clone())
}

/// The token over one plan, read where the plan starts ([`Stop::current`]) and handed to its
/// loops. The default asks nothing.
#[derive(Clone, Debug, Default)]
pub(crate) struct Stop(Option<CancelToken>);

impl Stop {
    /// The token over this thread's plans ([`within`]).
    pub(crate) fn current() -> Self {
        Stop(current())
    }

    /// One ask of the token: [`TessError::Stopped`], naming `operation`, once the token is
    /// cancelled or its fuel is spent.
    pub(crate) fn check(&self, operation: &'static str) -> Result<()> {
        match &self.0 {
            Some(token) => token
                .check(operation)
                .map_err(|e| TessError::Stopped(e.to_string())),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_nest_and_end() {
        assert!(current().is_none());
        assert!(Stop::current().check("outside").is_ok());
        let (outer, inner) = (CancelToken::new(), CancelToken::new());
        within(&outer, || {
            assert!(Stop::current().check("outer").is_ok());
            within(&inner, || {
                outer.cancel();
                assert!(
                    matches!(Stop::current().check("inner"), Err(TessError::Stopped(_))),
                    "the inner scope stops with the outer token"
                );
                outer.reset();
                assert!(Stop::current().check("inner").is_ok());
                inner.cancel();
                assert!(matches!(
                    Stop::current().check("inner"),
                    Err(TessError::Stopped(_))
                ));
            });
            assert!(
                Stop::current().check("outer").is_ok(),
                "the inner token does not stop the outer scope"
            );
        });
        assert!(current().is_none());
    }

    #[test]
    fn a_panic_ends_the_scope() {
        let token = CancelToken::new();
        let r = std::panic::catch_unwind(|| within(&token, || panic!("inside")));
        assert!(r.is_err());
        assert!(current().is_none());
    }
}
