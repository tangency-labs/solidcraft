//! The stub build's checks of a feature's results, under the solidcore build's names. The stub
//! runs no check: work under any [`Validation`] mode leaves no step's check for later, so a
//! feature has nothing to check at its end. A body's own check is refused: the stub never
//! answers that a body is sound.
// The refused checks answer without reading their arguments.
#![allow(unused_variables)]

use solidcraft_kernel_api::Checked;
use solidcraft_kernel_api::validation::{Recorded, Validation};

use super::NO_KERNEL;
use crate::{Body, KernelError, Result};

/// The stub's refusal of a body's check.
fn unchecked<T>(what: &str) -> Result<T> {
    Err(KernelError::Failed(format!("{what}: {NO_KERNEL}")))
}

/// Run `f` under `mode`. No step of the stub's leaves its check for later, so the second answer
/// is always false.
pub fn validating<R>(mode: Validation, f: impl FnOnce() -> R) -> (R, bool) {
    (f(), false)
}

/// [`validating`], recording: nothing was left for later and nothing diverged.
pub fn validating_recorded<R>(mode: Validation, record: bool, f: impl FnOnce() -> R) -> (R, Recorded) {
    (f(), Recorded::default())
}

/// The validation scope over this thread's work: the stub keeps none.
#[must_use]
pub fn validating_now() -> Option<(Validation, bool)> {
    None
}

/// A step of another kernel left its check for later: the stub keeps no scope to mark.
pub fn left_for_later() {}

/// The caller's work is no longer what the default mode would do: the stub records nothing, so
/// there is nothing to mark.
pub fn not_recordable() {}

/// A body a feature keeps, checked: refused.
///
/// # Errors
/// Always: no kernel.
pub fn check_kept(body: &Body) -> Result<()> {
    unchecked("the check of a kept body")
}

/// Whether [`check_kept`] still judges `body` as the step that made it left it: no stub step
/// leaves a body unchecked, so always.
#[must_use]
pub fn kept_check_intact(body: &Body) -> bool {
    true
}

/// What a body's full check fails: refused.
///
/// # Errors
/// Always: no kernel.
pub fn failing_check(body: &Body) -> Result<Checked> {
    unchecked("a body's check")
}

/// [`check_kept`] of a body, ready to run on another thread: refused when it runs.
#[derive(Debug)]
pub struct KeptCheck;

/// [`check_kept`] of `body`, detached from it.
#[must_use]
pub fn detach_kept(body: &Body) -> KeptCheck {
    KeptCheck
}

impl KeptCheck {
    /// The check: refused.
    ///
    /// # Errors
    /// Always: no kernel.
    pub fn run(self) -> Result<()> {
        unchecked("the check of a kept body")
    }
}
