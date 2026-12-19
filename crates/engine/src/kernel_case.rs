//! A failed operation's kernel case: the failing command run again on a scratch copy of the
//! session, traced by the kernel that runs it ([`solidcraft_kernel::kernel_case`]), as one entry
//! of the kernel's rig with its operand records beside it. It replays on the kernel alone and is
//! checked against the failing call's stable code.
//!
//! It holds only what the failing operation took, not the design. Nothing here leaves the
//! computer: a report attaches it only when its box is ticked.

use serde_json::Value;

/// A kernel case: its name, entry and operand records, and the failing call's code (the kernel
/// interface's).
pub use solidcraft_kernel::api::KernelCase;

use crate::Session;

/// The kernel case of the failure the command `command` with `params` gives on a scratch copy of
/// `session`, rebuilt with the kernel's operations traced, its result not taken from the
/// evaluation cache. `commit` names the build (SolidCraft's commit, whose `solidcore/` is the kernel).
///
/// # Errors
/// Why there is no case: the command builds now, or its failure is no kernel call's.
pub fn rebuild(session: &Session, command: &str, params: &Value, commit: &str) -> Result<KernelCase, String> {
    // The features before it are taken as they are (the operation's operands come in as their
    // records); only the operation is built again, with a cache of its own, so the failure the
    // session's cache keeps is computed anew.
    let mut scratch = session.scratch();
    scratch.model.cache = std::sync::Arc::new(std::sync::Mutex::new(solidcraft_doc::EvalCache::default()));
    solidcraft_kernel::kernel_case(command, commit, || scratch.execute(command, params))
}

#[cfg(test)]
#[path = "kernel_case_tests.rs"]
mod tests;
