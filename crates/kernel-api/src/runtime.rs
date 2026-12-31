//! The kernel's runtime ([`Runtime`]): stopping the work it runs, and the stable code of the last
//! call it failed. Neither makes or reads a body; both are what the application's own work (a
//! sketch solve, a report of a failure) needs of the kernel it runs on.

use crate::Backend;

/// A kernel's runtime ([`crate::OpKind::Runtime`]).
pub trait Runtime: Backend {
    /// A shared, cooperative stop: clones share it, cancelling any clone stops every one, and
    /// work polls it at points fixed by the work itself, never by a clock.
    type CancelToken: Clone + std::fmt::Debug + Default + Send + Sync;

    /// Runs `f`, work that calls this kernel, guarded as the kernel guards its own calls: a
    /// panic inside it comes back as the kernel's internal error naming `what`, and the
    /// application's crash reports count it recovered.
    fn guarded<T>(&self, what: &'static str, f: impl FnOnce() -> T) -> Result<T, Self::Error>;

    /// Runs `f`, work that calls this kernel and may refuse its input, guarded as the kernel
    /// guards its own calls. A refusal comes back as it is (the inner `Err`), and the kernel
    /// records it as this call's failure as it records its own refusals: the failure code
    /// ([`Runtime::take_failure_code`]) names `call`, with `kind` naming the refusal, and a
    /// failure report gets its words. A panic inside `f` comes back as the kernel's error.
    fn guarded_refusable<T, R: std::fmt::Display>(
        &self,
        call: &'static str,
        kind: &'static str,
        f: impl FnOnce() -> Result<T, R>,
    ) -> Result<Result<T, R>, Self::Error>;

    /// A token that is not cancelled.
    fn new_token(&self) -> Self::CancelToken;
    /// A token that counts its polls and is cancelled from its `n`-th on (0 or 1: from the
    /// first), for work stopped at a point fixed by its own work. Clones share the count.
    fn token_after_polls(&self, n: u64) -> Self::CancelToken;
    /// Cancels `token` and every clone of it.
    fn cancel(&self, token: &Self::CancelToken);
    /// Whether `token` is cancelled. A token that counts its polls counts this one.
    fn is_cancelled(&self, token: &Self::CancelToken) -> bool;
    /// A token cancelled when `token` or `other` is. Cancelling it cancels `token`, not `other`.
    fn either(&self, token: &Self::CancelToken, other: &Self::CancelToken) -> Self::CancelToken;
    /// The token over the kernel's work on this thread, for work outside the kernel that stops
    /// with it. None when no work on this thread can be stopped.
    fn stop_token(&self) -> Option<Self::CancelToken>;
    /// The code of the last call of this kernel that failed on this thread, taken: the next ask
    /// gives None until another call fails, and a call that succeeds clears it.
    fn take_failure_code(&self) -> Option<FailureCode>;
    /// Runs this thread's calls of the kernel with `rigor` from now on ([`crate::Rigor`]),
    /// giving the rigor they ran with before, for the caller to put back. A kernel with nothing
    /// to prove ignores it and always gives [`crate::Rigor::Certified`].
    fn set_thread_rigor(&self, _rigor: crate::Rigor) -> crate::Rigor {
        crate::Rigor::Certified
    }
    /// Whether this thread's calls of the kernel from now on try work again whose result the body
    /// check refused, giving what it was before, for the caller to put back: the kernel then
    /// answers with no result it knows to be less exact than the refused one. A kernel with no
    /// such results ignores it and always gives `false`.
    fn set_thread_second_try(&self, _on: bool) -> bool {
        false
    }
    /// Forgets the last failed call on this thread, before the work whose failure is asked about.
    /// A kernel that keeps no failure codes has nothing to forget.
    fn clear_failures(&self) {}
    /// The code of the last call of this kernel that failed on this thread since
    /// [`Runtime::clear_failures`], kept (unlike [`Runtime::take_failure_code`]).
    fn last_failure(&self) -> Option<crate::ErrorCode> {
        None
    }
    /// The code of the last failed call on this thread, when `error` (an error's text as the
    /// application words it) carries that call's error.
    fn failure_code_in(&self, _error: &str) -> Option<crate::ErrorCode> {
        None
    }
    /// The code of the call `error` was made from, an adapter's reworded refusal included.
    fn failure_code_for(&self, _error: &crate::KernelError) -> Option<crate::ErrorCode> {
        None
    }
    /// Whether `code` is a fillet's or chamfer's corner whose edges the kernel could not compute.
    fn corner_edges_not_computed(&self, _code: &crate::ErrorCode) -> bool {
        false
    }
    /// Whether `code` is a result refused because it is not a closed solid.
    fn not_a_closed_solid(&self, _code: &crate::ErrorCode) -> bool {
        false
    }
}

/// A failed kernel call's stable code (the call, the kernel's number for the kind of failure, the
/// kernel routine) and the class of its error: solidcore-failure's, the one definition every
/// kernel and solidcore-ops give (RFC 0024 §14.2). Every part is a static string or a number,
/// nothing from the model, so two failures of one kind carry equal codes.
pub use solidcore_failure::{ErrorClass, FailureCode};

/// A failed kernel call's code as data to keep and send, with any kernel's code: the call
/// (`"blend"`), the kernel's stable number for the kind of failure (`kind`), the kernel routine
/// that failed (`operation`, a module path) and the kernel's class of the error (`class`:
/// `refusal`, `defect`, `port_failure` or `unclassed`), copied from the kernel's code, never
/// derived here. What a kernel doesn't support has the class [`UNSUPPORTED`] instead
/// ([`ErrorCode::unsupported`]). A failing feature's saved outcome keeps it (`crates/doc/src/model_cache.rs`), so
/// its serde shape is a file format.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct ErrorCode {
    /// The call that failed.
    pub call: String,
    /// The kernel's number for the kind of failure.
    pub kind: u16,
    /// The kernel routine that failed.
    pub operation: String,
    /// A code saved before the class was kept (#22148) has none: it reads as `unclassed`, the
    /// class that claims nothing, so a report or result saved then still opens.
    #[serde(default = "unclassed")]
    pub class: String,
}

/// The class of what a kernel says it doesn't build: no defect, and no fault of the input.
pub const UNSUPPORTED: &str = "unsupported";

impl ErrorCode {
    /// The code of `call`, which a kernel other than solidcore doesn't support: `what` of it, in the
    /// kernel's words for the kind of thing ("a round over a smooth joint"), or the operation where
    /// it takes none of them. Like every code it names nothing of the model. It has no number.
    #[must_use]
    pub fn unsupported(call: &str, what: &str) -> Self {
        ErrorCode { call: call.to_owned(), kind: 0, operation: what.to_owned(), class: UNSUPPORTED.to_owned() }
    }
}

/// The class of a code saved without one: `unclassed`.
fn unclassed() -> String {
    ErrorClass::Unclassed.name().to_owned()
}

impl From<FailureCode> for ErrorCode {
    fn from(c: FailureCode) -> Self {
        ErrorCode { call: c.call.to_owned(), kind: c.kind, operation: c.operation.to_owned(), class: c.class.name().to_owned() }
    }
}

/// `call · kind · operation`, as a failure signature writes it.
impl std::fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} · {} · {}", self.call, self.kind, self.operation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #22148: the code keeps the kernel's class by its name, for every class.
    #[test]
    fn the_code_keeps_the_kernels_class_by_name() {
        for class in [ErrorClass::Refusal, ErrorClass::Defect, ErrorClass::PortFailure, ErrorClass::Unclassed] {
            let code = ErrorCode::from(FailureCode { call: "blend", kind: 6, operation: "blend::op", class });
            assert_eq!(code, ErrorCode { call: "blend".into(), kind: 6, operation: "blend::op".into(), class: class.name().into() });
            assert_eq!(serde_json::to_value(&code).unwrap()["class"], class.name());
        }
    }

    /// The saved shape: a code reads back field for field, and one saved before #22148 has no
    /// `class` and still reads, as `unclassed`.
    #[test]
    fn a_saved_code_reads_back_unchanged() {
        let code = ErrorCode { call: "blend".into(), kind: 7, operation: "smlib::blend::rolling".into(), class: "refusal".into() };
        let text = serde_json::to_string(&code).unwrap();
        assert_eq!(text, r#"{"call":"blend","kind":7,"operation":"smlib::blend::rolling","class":"refusal"}"#);
        assert_eq!(serde_json::from_str::<ErrorCode>(&text).unwrap(), code);
        let saved = r#"{"call":"blend","kind":7,"operation":"smlib::blend::rolling"}"#;
        let old: ErrorCode = serde_json::from_str(saved).expect("an old code reads");
        assert_eq!(old, ErrorCode { call: "blend".into(), kind: 7, operation: "smlib::blend::rolling".into(), class: "unclassed".into() });
        assert_eq!(old.to_string(), "blend · 7 · smlib::blend::rolling");
    }
}
