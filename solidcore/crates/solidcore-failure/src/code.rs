//! What failed, as stable data: a failure's code ([`FailureCode`]: the call, the kind, the
//! routine) and its class ([`ErrorClass`]: a refusal, a defect or a port failure).
//!
//! Upstream: none (solidcore's own; SMLib's statuses carry no class and no call).

use crate::ErrorKind;

/// What an error says about its way out, from the kernel's `SolidError::class`: a refusal
/// (change the input), a defect (the kernel's fault: report it), a port failure (a
/// solidcore-side failure: a part not ported, a preparation the caller skipped), or none of
/// them. A caller that acts on the class reads this instead of keeping its own table of the
/// kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum ErrorClass {
    /// The kernel's `SolidError::is_refusal`: a fact of the geometry, so the way out is a
    /// different input.
    Refusal,
    /// The kernel's `SolidError::is_defect`: the kernel's fault.
    Defect,
    /// The kernel's `SolidError::is_port_failure`: a solidcore-side failure, not a failure of
    /// the operation on its input.
    PortFailure,
    /// None of the classes: a kind solidcore has not classed (a bare status, a generic failure,
    /// an invalid argument, a cancellation, a spent work budget).
    Unclassed,
}

impl ErrorClass {
    /// The class's stable name (`snake_case`): `refusal`, `defect`, `port_failure` or
    /// `unclassed`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Refusal => "refusal",
            Self::Defect => "defect",
            Self::PortFailure => "port_failure",
            Self::Unclassed => "unclassed",
        }
    }
}

impl core::fmt::Display for ErrorClass {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(self.name())
    }
}

/// What failed, as stable data: the same failure always gives the same code, compared as plain
/// values, so failures can be grouped and matched without reading their messages.
///
/// Every part is a static string or an integer: nothing from the model (no geometry, names or
/// numbers). [`FailureCode::kind`] is the stable part and the bucket; [`FailureCode::operation`]
/// splits a coarse kind and follows the kernel's module paths, so a refactor can move it: it is
/// the second level of a grouping, never its key.
///
/// The operations' session gives it for every failed call it runs but a cancelled one
/// (`solidcore_ops::session::take_failure_code`); the kernel's `SolidError::failure_code` and
/// the operations' `Error::failure_code` make it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FailureCode {
    /// The ops call that failed: the session's call name (`"fillet"`, `"boolean"`, ...), as
    /// `solidcore_ops::session::current_call` gives it while it runs.
    pub call: &'static str,
    /// The kernel's [`ErrorKind::code`] of the error the call failed with, never changing
    /// meaning once released; [`FailureCode::OPS`] (0) for a failure ops itself decided, with
    /// no kernel error behind it (an argument refused before the kernel saw it, a result the
    /// call's own checks refuse, a caught panic).
    pub kind: u16,
    /// The kernel routine that failed (`SolidError::operation`, a module path such as
    /// `"blend::fillet_executive::…"`); for a failure ops decided ([`FailureCode::OPS`]), the
    /// name of its error's variant (`solidcore_ops::Error::name`).
    pub operation: &'static str,
    /// The kernel's class of the error the call failed with (`SolidError::class`: a refusal, a
    /// defect or a port failure), as solidcore gives it, so a caller never keeps its own table
    /// of the kinds. [`ErrorClass::Unclassed`] for a kind solidcore does not class and for a
    /// failure ops decided itself ([`FailureCode::OPS`]).
    pub class: ErrorClass,
}

impl FailureCode {
    /// The kind of a failure ops itself decided, with no kernel error behind it.
    pub const OPS: u16 = 0;

    /// The kind of a fillet or chamfer whose corner's edges the kernel's executive could not
    /// compute ([`ErrorKind::CornerEdgesNotComputed`]), for a caller that tells that failure by
    /// its kind.
    pub const CORNER_EDGES_NOT_COMPUTED: u16 = ErrorKind::CornerEdgesNotComputed.code();

    /// The kind of a call the kernel does not support, whatever its sizes
    /// ([`ErrorKind::Unsupported`]), for a caller that has another way to build it.
    pub const UNSUPPORTED: u16 = ErrorKind::Unsupported.code();
}

/// `call · kind · operation`, as a failure signature writes it (`fillet · 108 · blend::…`).
impl core::fmt::Display for FailureCode {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{} · {} · {}", self.call, self.kind, self.operation)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A code writes itself as `call · kind · operation`, with neither its class nor anything
    /// else; the class's name is its stable `snake_case` one.
    #[test]
    fn a_code_writes_call_kind_and_operation() {
        let code = FailureCode {
            call: "fillet",
            kind: ErrorKind::BreaksThrough.code(),
            operation: "blend::fillet_executive::run",
            class: ErrorClass::Refusal,
        };
        assert_eq!(
            code.to_string(),
            "fillet · 108 · blend::fillet_executive::run"
        );
        for (class, name) in [
            (ErrorClass::Refusal, "refusal"),
            (ErrorClass::Defect, "defect"),
            (ErrorClass::PortFailure, "port_failure"),
            (ErrorClass::Unclassed, "unclassed"),
        ] {
            assert_eq!(class.name(), name);
            assert_eq!(class.to_string(), name);
        }
        assert_eq!(FailureCode::OPS, 0);
        assert_eq!(
            FailureCode::CORNER_EDGES_NOT_COMPUTED,
            ErrorKind::CornerEdgesNotComputed.code()
        );
    }
}
