//! SolidCraft fabrication: tab and slot, finger joints, plate contact, dogbones, machinability, groove inserts and undercuts.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]
#![forbid(unsafe_code)]

pub mod dogbone;
pub mod dogbone_body;
pub mod finger_joint;
pub mod finger_joint_body;
pub mod groove_insert;
pub mod machinability;
pub mod machinability_body;
pub mod ops;
pub mod overhang;
pub mod plate_contact;
pub mod tab_slot;
pub mod tab_slot_body;
pub mod undercut;

use solidcraft_kernel::KernelError;

/// What kind of refusal a [`Refused`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusedKind {
    /// A number out of range, malformed or inconsistent, or input the kernel refuses.
    InvalidInput,
    /// A geometry the routine does not decide or support.
    Unsupported,
    /// An index past its list or a count past its limit, refused before any geometry is read.
    Argument,
    /// A boolean or a modelling step left nothing.
    Empty,
    /// The kernel failed on a body it was given.
    Failed,
    /// The kernel panicked.
    Internal,
}

/// Why a fabrication routine refuses: the routine and the reason, with the kind of refusal.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{operation}: {reason}")]
pub struct Refused {
    /// What kind of refusal.
    pub kind: RefusedKind,
    /// The routine that refuses.
    pub operation: &'static str,
    /// Why.
    pub reason: String,
}

/// A fabrication routine's answer.
pub type Result<T> = std::result::Result<T, Refused>;

impl Refused {
    /// Input the routine refuses.
    pub(crate) fn invalid(operation: &'static str, reason: &'static str) -> Self {
        Self { kind: RefusedKind::InvalidInput, operation, reason: reason.to_owned() }
    }

    /// A geometry the routine does not decide.
    pub(crate) fn unsupported(operation: &'static str, reason: &'static str) -> Self {
        Self { kind: RefusedKind::Unsupported, operation, reason: reason.to_owned() }
    }

    /// An index or a count out of range.
    pub(crate) fn argument(operation: &'static str) -> Self {
        Self { kind: RefusedKind::Argument, operation, reason: "an argument out of range".to_owned() }
    }

    /// A step that left nothing.
    pub(crate) fn empty(operation: &'static str) -> Self {
        Self { kind: RefusedKind::Empty, operation, reason: "a plate has no size".to_owned() }
    }

    /// The router's error `e` from `operation`, kept in kind and words.
    pub(crate) fn from_kernel(operation: &'static str, e: KernelError) -> Self {
        let (kind, reason) = match e {
            KernelError::Invalid(m) => (RefusedKind::InvalidInput, m),
            KernelError::Failed(m) => (RefusedKind::Failed, m),
            KernelError::Internal(m) => (RefusedKind::Internal, m),
            e => (RefusedKind::Failed, e.to_string()),
        };
        Self { kind, operation, reason }
    }

    /// This refusal as the router's error, its words after `what`.
    #[must_use]
    pub fn into_kernel(self, what: &str) -> KernelError {
        let words = match self.kind {
            RefusedKind::InvalidInput => format!("{what}: {}: {}", self.operation, self.reason),
            RefusedKind::Unsupported | RefusedKind::Empty | RefusedKind::Failed | RefusedKind::Internal => format!("{what}: {}", self.reason),
            RefusedKind::Argument => format!("{what}: {}", self.reason),
        };
        match self.kind {
            RefusedKind::Failed => KernelError::Failed(words),
            RefusedKind::Internal => KernelError::Internal(words),
            _ => KernelError::Invalid(words),
        }
    }
}
