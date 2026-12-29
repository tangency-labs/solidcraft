//! An operation done once more where the way its intersections were traced may be why it was refused.

use crate::KernelError;

/// `attempt`, and where it is refused after an intersection was moved on past a surface's side or on
/// to a crease, once more without that ([`solidcore_ops::session::settling_moved_curves`],
/// #38881, #39512). The second answer is taken only where it is not refused: what builds the first
/// time keeps its body, and a refusal its words. `refusal` gives the error of a refused answer.
///
/// Where a certified run follows this one, the second try is left to that run: with the steps it
/// may build what this one did not, and then keeps that body.
pub(crate) fn settled<T>(attempt: impl FnMut() -> T, refusal: impl Fn(&T) -> Option<&KernelError>) -> T {
    settled_where(attempt, refusal, |_| true)
}

/// [`settled`] of an operation whose [`KernelError::Invalid`] ends the feature: no certified run
/// follows such a refusal, so the second try is made at once. To ask for that run only for the
/// second try would do the whole first try again too, certified, which takes the longest.
pub(crate) fn settled_at_once<T>(attempt: impl FnMut() -> T, refusal: impl Fn(&T) -> Option<&KernelError>) -> T {
    settled_where(attempt, refusal, |e| !matches!(e, KernelError::Invalid(_)))
}

/// [`settled`], the second try left to a certified run only for a refusal `left` says it of.
fn settled_where<T>(attempt: impl FnMut() -> T, refusal: impl Fn(&T) -> Option<&KernelError>, left: impl Fn(&KernelError) -> bool) -> T {
    let stands = |answer: &T| {
        let Some(error) = refusal(answer).filter(|e| !crate::smlib_boolean::stopped(e)) else {
            return true;
        };
        let left_to_certified = left(error) && crate::rigor::certified_retry_follows();
        if left_to_certified {
            crate::rigor::worded_by_rigor();
        }
        left_to_certified
    };
    solidcore_ops::session::settling_moved_curves(attempt, stands)
}
