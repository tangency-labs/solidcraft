//! A failed kernel call's stable code, kept with the error it became: a feature's result, a
//! command's error, a report. The code ([`ErrorCode`]) names the call, the kernel's numbered kind
//! of failure and the kernel routine, nothing from the model, so two reports of one failure
//! carry equal codes whatever the design, its numbers or its names (RFC 0016).
//!
//! The kernel leaves the code of the last call that failed on each thread
//! ([`solidcraft_smlib::failure`]). The application takes it for work that failed in the kernel
//! ([`clear`] before the work, [`last`] after it failed); [`code_in`] gives it only for an error
//! whose text carries that call's error word for word. A failure on another thread (a pool thread
//! of a feature that works on its bodies side by side) leaves its code there: the work's failure
//! then has none. At the blend and offset adapters, translated errors retain their association
//! with the original failure even when their user-facing wording changes.

use std::cell::RefCell;

thread_local! {
    static TRANSLATED: RefCell<Option<(crate::KernelError, ErrorCode)>> = const { RefCell::new(None) };
}

pub use solidcraft_kernel_api::ErrorCode;

/// The code of a failed call of the solidcore wrapper, as data to keep and send: its call, kind,
/// routine and class copied over.
#[must_use]
pub fn error_code(c: solidcraft_smlib::failure::FailureCode) -> ErrorCode {
    ErrorCode { call: c.call.to_owned(), kind: c.kind, operation: c.operation.to_owned(), class: c.class.name().to_owned() }
}

/// A fillet or chamfer whose corner's edges the kernel could not compute: a step of the kernel's
/// blend that failed at a corner, told by its kind, never its words.
#[must_use]
pub fn corner_edges_not_computed(code: &ErrorCode) -> bool {
    code.kind == solidcore_ops::FailureCode::CORNER_EDGES_NOT_COMPUTED
}

/// A round refused because it would remove a pin or fill a hole beside its edge
/// ([`solidcore_ops::Error::BandFeatureLost`]), told by the refusal's name, never its words.
#[must_use]
pub fn round_loses_a_feature(code: &ErrorCode) -> bool {
    code.kind == solidcore_ops::FailureCode::OPS && code.operation == "BandFeatureLost"
}

/// A result refused because it is not a closed solid ([`solidcore_ops::Error::NotSolid`]), told by
/// the refusal's name, never its words.
#[must_use]
pub fn not_a_closed_solid(code: &ErrorCode) -> bool {
    code.kind == solidcore_ops::FailureCode::OPS && matches!(code.operation.as_str(), "NotSolid" | "NotSolidBecause")
}

/// Forgets the last failed call on this thread: before the work whose failure [`code_in`] is
/// asked about.
pub fn clear() {
    solidcraft_smlib::failure::clear();
    let _ = TRANSLATED.try_with(|entry| entry.replace(None));
}

/// The code of the last kernel call that failed on this thread since [`clear`]: for work that
/// failed in the kernel, the call it failed with.
#[must_use]
pub fn last() -> Option<ErrorCode> {
    solidcraft_smlib::failure::last().map(|(code, _)| error_code(code))
}

/// The code of the last kernel call that failed on this thread, when `error` (an error's text,
/// as the application words it) carries that call's error: the failure `error` was made from.
#[must_use]
pub fn code_in(error: &str) -> Option<ErrorCode> {
    solidcraft_smlib::failure::code_in(error).map(error_code)
}

/// The code associated with this error, including an adapter's translated refusal.
#[must_use]
pub fn code_for(error: &crate::KernelError) -> Option<ErrorCode> {
    TRANSLATED
        .try_with(|entry| entry.borrow().as_ref().filter(|(mapped, _)| mapped == error).map(|(_, code)| code.clone()))
        .ok()
        .flatten()
        .or_else(|| code_in(&error.to_string()))
}

/// Associate a translated error with a code captured before changing its wording.
pub(crate) fn remember(error: crate::KernelError, code: Option<ErrorCode>) -> crate::KernelError {
    let _ = TRANSLATED.try_with(|entry| entry.replace(code.map(|code| (error.clone(), code))));
    error
}

/// The refusal of operation `op` in work held to the kernel `kernel`, which doesn't take it, with
/// the code of the class `unsupported` ([`ErrorCode::unsupported`]).
pub(crate) fn not_taken(op: &str, kernel: &str) -> crate::KernelError {
    let refused = crate::KernelError::Refused { op: op.to_owned(), kernel: kernel.to_owned(), why: "does not take it".into() };
    remember(refused, Some(ErrorCode::unsupported(op, op)))
}

/// The failure `e` of a call into the kernel that holds a body, made for operation `op`: what that
/// kernel says it doesn't support keeps the code of the class `unsupported`, as an operation it
/// doesn't take does ([`not_taken`]). Every such failure that is given on, not answered from the
/// body's record instead, comes through here.
pub(crate) fn of_held(op: &str, e: solidcraft_kernel_api::BackendError) -> crate::KernelError {
    let unsupported = match e.kind() {
        solidcraft_kernel_api::BackendError::Unsupported(what) => Some(ErrorCode::unsupported(op, what)),
        _ => None,
    };
    let error = crate::KernelError::from(e);
    if unsupported.is_some() { remember(error, unsupported) } else { error }
}

/// `error` kept with `code` ([`code_for`] then gives `code` for `error`): a code read before the
/// application reworded the error and before more kernel calls failed after it, so the reworded
/// error keeps the code of the failure it tells of. With no code, no error keeps one by
/// association (one error per thread keeps a code this way: the last one given).
#[must_use]
pub fn with_code(error: crate::KernelError, code: Option<ErrorCode>) -> crate::KernelError {
    remember(error, code)
}

/// `error` with `words` said after its own: [`KernelError::failed_and`] for a refusal of the input or
/// the size as well, and for a fold, which says them after its operation. It keeps its kind and its
/// code ([`code_for`]).
///
/// [`KernelError::failed_and`]: crate::KernelError::failed_and
pub fn and_said(error: crate::KernelError, words: &str) -> crate::KernelError {
    use crate::KernelError as E;
    let code = code_for(&error);
    let error = match error {
        E::Invalid(m) => E::Invalid(m + words),
        E::TooLarge(m) => E::TooLarge(m + words),
        E::WallFolds { op, largest, at } => E::WallFolds { op: op + words, largest, at },
        e => e.failed_and(words),
    };
    remember(error, code)
}

/// Preserve the code when an adapter replaces the original kernel message.
pub(crate) fn translated(source: solidcraft_smlib::Error, map: impl FnOnce(solidcraft_smlib::Error) -> crate::KernelError) -> crate::KernelError {
    let code = code_in(&source.to_string());
    remember(map(source), code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_ops::{ErrorClass, FailureCode};

    /// #22148: the code keeps the kernel's class by its name, for every class, without deriving
    /// it from the kind (a refusal of kind 6 stays a refusal).
    #[test]
    fn the_code_keeps_the_kernels_class_by_name() {
        for (class, name) in [
            (ErrorClass::Refusal, "refusal"),
            (ErrorClass::Defect, "defect"),
            (ErrorClass::PortFailure, "port_failure"),
            (ErrorClass::Unclassed, "unclassed"),
        ] {
            let code = error_code(FailureCode { call: "blend", kind: 6, operation: "blend::op", class });
            assert_eq!(code, ErrorCode { call: "blend".into(), kind: 6, operation: "blend::op".into(), class: name.into() });
            assert_eq!(serde_json::to_value(&code).unwrap()["class"], name);
        }
    }

    #[test]
    fn translated_blend_code_survives_continuation_and_restored_error() {
        use crate::KernelError;
        use solidcore_record::Vec3;

        clear();
        let code = error_code(FailureCode { call: "blend", kind: 6, operation: "blend::original", class: ErrorClass::Refusal });
        let original = remember(KernelError::Failed("original refusal".into()), Some(code.clone()));
        let saved = code_for(&original);
        let fallback_code = error_code(FailureCode { call: "blend", kind: 7, operation: "blend::fallback", class: ErrorClass::Refusal });
        let fallback = remember(KernelError::Failed("fallback refusal".into()), Some(fallback_code.clone()));
        assert_eq!(code_for(&fallback), Some(fallback_code));
        let restored = remember(original, saved);
        assert_eq!(code_for(&restored), Some(code.clone()));
        assert!(code_for(&fallback).is_none());
        let continued = crate::blend::with_continuation(restored, Some(Vec3::new(1.0, 2.0, 3.0)));
        assert_eq!(code_for(&continued), Some(code));
        assert!(continued.to_string().contains("continues tangentially"));
        clear();
        assert!(code_for(&continued).is_none());
    }

    /// #24961: words said after an error leave its kind and its code.
    #[test]
    fn an_error_with_more_said_keeps_its_kind_and_code() {
        use crate::KernelError as E;
        let code = error_code(FailureCode { call: "shell", kind: 5, operation: "offset::face", class: ErrorClass::Refusal });
        let folds = |op: &str| E::WallFolds { op: op.into(), largest: Some(1.6), at: None };
        for (error, said) in [
            (E::Invalid("no".into()), E::Invalid("no (as it is)".into())),
            (E::TooLarge("no".into()), E::TooLarge("no (as it is)".into())),
            (E::Failed("no".into()), E::Failed("no (as it is)".into())),
            (folds("shell"), folds("shell (as it is)")),
        ] {
            let error = and_said(remember(error, Some(code.clone())), " (as it is)");
            assert_eq!((code_for(&error), error), (Some(code.clone()), said));
        }
        clear();
    }

    /// A code saved before #22148 has no `class`: it still reads, as `unclassed`.
    #[test]
    fn a_code_saved_before_the_class_still_reads_as_unclassed() {
        let saved = r#"{"call":"blend","kind":7,"operation":"smlib::blend::rolling"}"#;
        let code: ErrorCode = serde_json::from_str(saved).expect("an old code reads");
        assert_eq!(code, ErrorCode { call: "blend".into(), kind: 7, operation: "smlib::blend::rolling".into(), class: "unclassed".into() });
    }
}
