//! The adapter's side of a kernel the composition root registers (`crates/kernel`'s
//! `held_kernel`): its bodies are held in its own form ([`solidcraft_kernel_api::HeldBody`]) and
//! read through the kernel interface alone, so a kernel built outside this tree makes bodies with
//! no type the router names (`docs/design/kernel-layer.md` §12, "Decoupling stages").
//!
//! The router chooses and registers the kernel; the choice and the fallback counts live in the
//! kernel interface ([`solidcraft_kernel_api::asked`]), because solidcore's operations ask the
//! kernel from inside (a body another kernel holds, met mid-operation) and this crate cannot depend
//! on the router. Each operation routed this way asks the kernel first; one the kernel does not
//! take (`None`), or answers with an error or a panic (logged), runs on solidcore as it would with
//! no kernel registered. Builds we ship register none.

#[cfg(feature = "backend-loopback")]
pub(crate) use solidcraft_kernel_api::asked::bypassed;
#[cfg(test)]
pub(crate) use solidcraft_kernel_api::asked::{fallbacks, with};
use solidcraft_kernel_api::{BackendError, HeldKernel};

/// The kernel registered for the whole program, whatever a thread set with `with`: its name and
/// version, for what a report records ([`solidcraft_kernel_api::asked::registered`]).
pub(crate) fn registered() -> Option<(solidcraft_kernel_api::BackendId, Option<String>)> {
    solidcraft_kernel_api::asked::registered().map(|k| (k.backend(), k.version()))
}

/// The name of the kernel asked first for operation `op` ([`solidcraft_kernel_api::asked::active_for`]).
pub(crate) fn active_backend_for(op: &str) -> Option<solidcraft_kernel_api::BackendId> {
    solidcraft_kernel_api::asked::active_for(op).map(|k| k.backend())
}

/// The continuity orders the active kernel builds for `by`; `None` when solidcore is the kernel.
pub(crate) fn active_continuity_levels(by: solidcraft_kernel_api::Construction) -> Option<solidcraft_kernel_api::ContinuityLevels> {
    solidcraft_kernel_api::asked::active().map(|k| k.continuity_levels(by))
}

/// The answer to `ask` of the kernel the route asks first for `what` (the operation's name), asked only where the
/// operation is the kernel's to make (its own bodies, or none). `None` when no kernel is active;
/// when it does not take the operation, or fails or panics (logged), solidcore runs it and the
/// fallback is counted ([`fell_back`]), whatever the run's fallback policy: for what is no
/// modelling operation (a stored body read back).
pub(crate) fn run<T>(what: &str, ask: impl FnOnce(&dyn HeldKernel) -> Option<Result<T, BackendError>>) -> Option<T> {
    asked(what, ask, false).and_then(crate::Result::ok)
}

/// [`run`] for a modelling operation: `Some(Err(..))` when the kernel did not make it and the
/// run refuses solidcore's answer instead ([`solidcraft_kernel_api::asked::Fallback::Refuse`],
/// [`crate::KernelError::Refused`]); `None` when no kernel is asked or solidcore runs it,
/// counted.
pub(crate) fn ask<T>(what: &str, ask: impl FnOnce(&dyn HeldKernel) -> Option<Result<T, BackendError>>) -> Option<crate::Result<T>> {
    asked(what, ask, true)
}

fn asked<T>(what: &str, ask: impl FnOnce(&dyn HeldKernel) -> Option<Result<T, BackendError>>, may_refuse: bool) -> Option<crate::Result<T>> {
    let kernel = solidcraft_kernel_api::asked::active_for(what)?;
    use solidcraft_kernel_api::asked::{Outcome, counted};
    let name = kernel.backend().0;
    // The kernel's own work is not routed again: a kernel built on solidcore's operations (the
    // loopback) runs them on its own forms of the bodies, which it does not hold as bodies, and
    // asking it for those would count fallbacks that are its own answer.
    let answer = || solidcraft_kernel_api::asked::bypassed(|| ask(&*kernel)).transpose().map_err(crate::KernelError::from);
    let why = match crate::guard(what, answer) {
        Ok(Some(made)) => {
            counted(what, name, Outcome::Made);
            return Some(Ok(made));
        }
        Ok(None) => {
            counted(what, name, Outcome::Declined);
            fell_back(&format!("{what}: {name} does not take it"));
            "does not take it".to_owned()
        }
        Err(e) => {
            log::warn!("{what}: the kernel {name} failed ({e}); solidcore runs it");
            counted(what, name, Outcome::Failed);
            fell_back(&format!("{what}: {name} failed"));
            format!("failed ({e})")
        }
    };
    refused(may_refuse, what, name, why).map(Err)
}

/// The refusal of operation `what` the kernel `kernel` did not make (`why`), when the run takes
/// no fallback to solidcore ([`solidcraft_kernel_api::asked::Fallback::Refuse`]).
fn refused(may_refuse: bool, what: &str, kernel: &str, why: String) -> Option<crate::KernelError> {
    use solidcraft_kernel_api::asked::{Fallback, fallback};
    (may_refuse && fallback() == Fallback::Refuse).then(|| crate::KernelError::Refused { op: what.to_owned(), kernel: kernel.to_owned(), why })
}

/// Whether the kernel the route asks for operation `what` holds every body of `bodies`, so it
/// is asked for the operation on them: `None` when no kernel is asked for it (solidcore runs it,
/// nothing to count); `Some(Ok(kernel))` when it holds them all; and when one is not its body
/// (solidcore made it, or another kernel), solidcore runs the operation counted as a fallback
/// ([`fell_back`], [`solidcraft_kernel_api::asked::Outcome::NotHeld`]): `Some(Err(..))` if the
/// run refuses solidcore's answer, else `None`.
pub(crate) fn holds_all(bodies: &[&crate::body::Body], what: &str) -> Option<crate::Result<solidcraft_kernel_api::BackendId>> {
    let kernel = active_backend_for(what)?;
    let other = bodies.iter().map(|b| b.held_body().map(|h| h.backend())).find(|held| *held != Some(kernel));
    let Some(other) = other else { return Some(Ok(kernel)) };
    let of = match other {
        Some(j) => format!("{j}'s"),
        None => "solidcore's".to_owned(),
    };
    solidcraft_kernel_api::asked::counted(what, kernel.0, solidcraft_kernel_api::asked::Outcome::NotHeld);
    fell_back(&format!("{what}: {kernel} does not hold its operand ({of})"));
    refused(true, what, kernel.0, format!("does not hold its operand (it is {of})")).map(Err)
}

/// [`holds_all`] of one body, giving the body as the asked kernel holds it.
pub(crate) fn holds<'a>(body: &'a crate::body::Body, what: &str) -> Option<crate::Result<&'a dyn solidcraft_kernel_api::HeldBody>> {
    match holds_all(&[body], what)? {
        Ok(_) => body.held_body().map(Ok),
        Err(e) => Some(Err(e)),
    }
}

/// Counts one fallback to solidcore, by what it was: an operation the active kernel did not
/// take, or solidcore's own operation reading the record of a body another kernel holds
/// ([`crate::Body`]'s op internals). The first of each kind is logged; the router's
/// `held_kernel::fallbacks` reports all.
pub(crate) fn fell_back(what: &str) {
    if solidcraft_kernel_api::asked::fell_back(what) {
        log::info!("fell back to solidcore: {what}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_kernel_api::BackendId;
    use std::sync::Arc;

    #[derive(Debug)]
    struct Named(&'static str);

    impl HeldKernel for Named {
        fn backend(&self) -> BackendId {
            BackendId(self.0)
        }
    }

    /// The orders a construction offers come from the active kernel. A kernel that says nothing
    /// builds up to tangent (G1), so a dialog offers G0 and G1. A saved order it does not build
    /// goes to solidcore, counted as a fallback; one solidcore does not build either is refused,
    /// naming the kernel and the order. With no kernel active it is solidcore's table.
    #[test]
    fn continuity_levels_come_from_the_active_kernel() {
        use crate::{Builds, Construction, Continuity};
        assert_eq!(Construction::Bridge.offered().last(), Some(&Continuity::G3), "solidcore's table");
        with(Arc::new(Named("probe")), || {
            assert_eq!(Construction::Bridge.offered(), [Continuity::G0, Continuity::G1]);
            assert_eq!(Construction::Match.offered(), [Continuity::G1]);
            assert_eq!(Construction::Fillet.offered(), [Continuity::G1], "a fillet's G2 round is solidcore's");
            assert_eq!(Construction::Extend.offered(), [Continuity::G1]);
            assert_eq!(Construction::LoftEnds.offered(), [Continuity::G0, Continuity::G1], "a loft's G2/G3 ends are solidcore's");
            assert!(Continuity::G3.built_by(Construction::LoftEnds).is_ok(), "solidcore builds it");
            assert!(Continuity::G1.built_by(Construction::Bridge).is_ok());
            assert!(Continuity::G3.built_by(Construction::Bridge).is_ok(), "solidcore builds it");
            assert!(fallbacks().iter().any(|(what, _)| what.contains("at g3: probe does not build it")), "{:?}", fallbacks());
            let refused = Continuity::G4.built_by(Construction::Bridge).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(refused.contains("probe") && refused.contains("g4") && refused.contains("not supported yet"), "{refused}");
        });
    }

    /// A report names the route: "all solidcore" when nothing else makes bodies, with
    /// solidcore's version, and a registered kernel by name and version (or "unknown").
    #[test]
    fn a_report_names_the_kernels_route() {
        let route = crate::kernel_route();
        assert_eq!(route.versions.get("solidcore").map(String::as_str), Some(env!("CARGO_PKG_VERSION")));
        if crate::active_backend() == "solidcore" && registered().is_none() {
            assert_eq!(route.route, "all solidcore");
            assert_eq!(route.line(), format!("Kernel: all solidcore (solidcore {})", env!("CARGO_PKG_VERSION")));
        }
        assert_eq!(
            serde_json::to_value(&route).unwrap(),
            serde_json::json!({"route": route.route, "versions": route.versions}),
            "a report's JSON names the route and the versions"
        );
    }
}
