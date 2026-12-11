//! solidcore's runtime ([`Runtime`]): its cancel token, the one its work polls, and the failure
//! code solidcore-ops' session leaves for the last call that failed on a thread.

use solidcore_ops::cancel::CancelToken;
use solidcore_ops::{ErrorClass as OpsClass, FailureCode as OpsCode, session};
use solidcraft_kernel_api::runtime::{ErrorClass, FailureCode, Runtime};
use solidcraft_kernel_api::{ErrorCode, Rigor};

use super::Solidcore;

impl Runtime for Solidcore {
    type CancelToken = CancelToken;

    fn guarded<T>(&self, what: &'static str, f: impl FnOnce() -> T) -> crate::Result<T> {
        crate::guard(what, || Ok(f()))
    }

    /// solidcore-ops' session runs it as a call of its own (`session::run_declining`): a refusal
    /// is that call's failure, as the kernel's own are. A panic or another failure of the call
    /// keeps the session's words.
    fn guarded_refusable<T, R: std::fmt::Display>(
        &self,
        call: &'static str,
        kind: &'static str,
        f: impl FnOnce() -> Result<T, R>,
    ) -> crate::Result<Result<T, R>> {
        session::run_declining(call, kind, f).map_err(|e| match e {
            solidcore_ops::Error::Internal(m) => crate::KernelError::Internal(m),
            e => crate::KernelError::Failed(e.to_string()),
        })
    }

    fn new_token(&self) -> CancelToken {
        CancelToken::new()
    }

    fn token_after_polls(&self, n: u64) -> CancelToken {
        CancelToken::after_polls(n)
    }

    fn cancel(&self, token: &CancelToken) {
        token.cancel();
    }

    fn is_cancelled(&self, token: &CancelToken) -> bool {
        token.is_cancelled()
    }

    fn either(&self, token: &CancelToken, other: &CancelToken) -> CancelToken {
        token.either(other)
    }

    fn stop_token(&self) -> Option<CancelToken> {
        solidcraft_smlib::stop::token()
    }

    fn take_failure_code(&self) -> Option<FailureCode> {
        session::take_failure_code().map(failure_code)
    }

    fn clear_failures(&self) {
        crate::failure::clear();
    }

    fn last_failure(&self) -> Option<ErrorCode> {
        crate::failure::last()
    }

    fn failure_code_in(&self, error: &str) -> Option<ErrorCode> {
        crate::failure::code_in(error)
    }

    fn failure_code_for(&self, error: &crate::KernelError) -> Option<ErrorCode> {
        crate::failure::code_for(error)
    }

    fn corner_edges_not_computed(&self, code: &ErrorCode) -> bool {
        crate::failure::corner_edges_not_computed(code)
    }

    /// solidcore's "Certify geometry" for this thread's calls (`session::set_thread_certify`).
    fn set_thread_rigor(&self, rigor: Rigor) -> Rigor {
        if session::set_thread_certify(rigor == Rigor::Certified) { Rigor::Certified } else { Rigor::Fast }
    }
}

/// solidcore-ops' code, field for field.
pub(crate) fn failure_code(c: OpsCode) -> FailureCode {
    FailureCode { call: c.call, kind: c.kind, operation: c.operation, class: error_class(c.class) }
}

/// solidcore's class; a class solidcore adds later claims nothing here (`Unclassed`).
fn error_class(c: OpsClass) -> ErrorClass {
    match c {
        OpsClass::Refusal => ErrorClass::Refusal,
        OpsClass::Defect => ErrorClass::Defect,
        OpsClass::PortFailure => ErrorClass::PortFailure,
        _ => ErrorClass::Unclassed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every class solidcore has keeps its name across the interface.
    #[test]
    fn classes_keep_their_names() {
        for c in [OpsClass::Refusal, OpsClass::Defect, OpsClass::PortFailure, OpsClass::Unclassed] {
            assert_eq!(error_class(c).name(), c.name());
        }
    }

    /// Guarded work gives its value, and a panic in it comes back as the internal error naming it.
    #[test]
    #[allow(clippy::panic)]
    fn guarded_work_turns_a_panic_into_the_internal_error() {
        assert_eq!(Solidcore.guarded("sum", || 2 + 2), Ok(4));
        let e = Solidcore.guarded("probe", || -> u8 { panic!("boom") }).unwrap_err();
        assert_eq!(e, crate::KernelError::Internal("probe: boom".into()));
    }

    /// Refusable work gives its answer; a refusal is the call's failure code, named by its kind,
    /// and a success leaves none.
    #[test]
    fn refusable_work_records_its_refusal_as_the_calls_failure() {
        let k = Solidcore;
        let _ = k.take_failure_code();
        assert_eq!(k.guarded_refusable("sum", "Sum", || Ok::<_, String>(2 + 2)), Ok(Ok(4)));
        assert_eq!(k.take_failure_code(), None);
        let refused = k.guarded_refusable("sum", "Sum", || Err::<u8, _>("no sum".to_string()));
        assert_eq!(refused, Ok(Err("no sum".to_string())));
        let code = k.take_failure_code().unwrap();
        assert_eq!((code.call, code.kind, code.operation), ("sum", FailureCode::OPS, "Sum"));
    }
}
