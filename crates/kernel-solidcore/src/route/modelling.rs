//! The router's body-making operations ([`solidcraft_kernel_api::Modelling`]).

use solidcraft_kernel_api::OpKind;

use crate::Result;
use crate::body::Body;

/// `op` on a body the registered kernel holds ([`super::held_kernel`]), made by that kernel and
/// held by it, with its history renumbered and checked over `[body]`. `None` when no kernel is
/// registered, it does not hold the body, or it does not take the operation: solidcore runs it.
pub(crate) fn held_one(
    body: &Body,
    op: OpKind,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
        &dyn solidcraft_kernel_api::HeldBody,
    ) -> Option<std::result::Result<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, solidcraft_kernel_api::BackendError>>,
) -> Option<Result<Body>> {
    held_one_with(body, op, |k, h| ask(k, h).map(|r| r.map(|made| (made, ())))).map(|r| r.map(|(b, ())| b))
}

/// Whether the kernel the route asks for `op` holds every body of `bodies`, so [`held_one`] may
/// ask it for the operation on them (a caller checks its inputs first then, as solidcore's
/// would): `None` when no kernel is asked for `op`, or one is and an operand is not its body
/// (solidcore runs it then, counted as a fallback); `Some(Err(..))` in that case when the run
/// refuses solidcore's answer ([`crate::KernelError::Refused`]).
pub(crate) fn asked_holds(bodies: &[&Body], op: &str) -> Option<Result<()>> {
    super::held_kernel::holds_all(bodies, op).map(|held| held.map(|_| ()))
}

/// A body the registered kernel makes from profiles alone, `what` naming the operation (a
/// surface body), held by it with its history renumbered and checked over no operands. `None`
/// when no kernel is registered or it does not take the operation: solidcore runs it.
pub(crate) fn held_make_named(
    what: &str,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
    ) -> Option<std::result::Result<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, solidcraft_kernel_api::BackendError>>,
) -> Option<Result<Body>> {
    super::held_kernel::ask(what, ask).map(|made| made.and_then(crate::adopt::made_from_nothing))
}

/// [`held_one`] for an operation `what` names that has no [`OpKind`] of its own (a surface
/// operation).
pub(crate) fn held_one_named(
    body: &Body,
    what: &str,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
        &dyn solidcraft_kernel_api::HeldBody,
    ) -> Option<std::result::Result<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, solidcraft_kernel_api::BackendError>>,
) -> Option<Result<Body>> {
    let held = match super::held_kernel::holds(body, what)? {
        Ok(held) => held,
        Err(e) => return Some(Err(e)),
    };
    Some(super::held_kernel::ask(what, |k| ask(k, held))?.and_then(|made| crate::adopt::made_from(made, body)))
}

/// The pieces the registered kernel made of `body` (`what` naming the operation), each held by
/// it with its history renumbered and checked over `[body]`, and an optional last piece likewise.
#[allow(clippy::type_complexity)]
pub(crate) fn held_pieces_named(
    body: &Body,
    what: &str,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
        &dyn solidcraft_kernel_api::HeldBody,
    ) -> Option<
        std::result::Result<
            (Vec<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>>, Option<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>>),
            solidcraft_kernel_api::BackendError,
        >,
    >,
) -> Option<Result<(Vec<Body>, Option<Body>)>> {
    let held = match super::held_kernel::holds(body, what)? {
        Ok(held) => held,
        Err(e) => return Some(Err(e)),
    };
    let (pieces, rest) = match super::held_kernel::ask(what, |k| ask(k, held))? {
        Ok(made) => made,
        Err(e) => return Some(Err(e)),
    };
    let pieces = pieces.into_iter().map(|m| crate::adopt::made_from(m, body)).collect::<Result<Vec<_>>>();
    Some(pieces.and_then(|p| Ok((p, rest.map(|m| crate::adopt::made_from(m, body)).transpose()?))))
}

/// One body the registered kernel made of `bodies` (all held by it; `what` naming the
/// operation), held by it, with its history renumbered and checked over `bodies`. `None` when a
/// body is not the active kernel's: solidcore runs it.
pub(crate) fn held_of_many(
    bodies: &[&Body],
    what: &str,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
        &[&dyn solidcraft_kernel_api::HeldBody],
    ) -> Option<std::result::Result<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, solidcraft_kernel_api::BackendError>>,
) -> Option<Result<Body>> {
    held_of_many_with(bodies, what, |k, held| ask(k, held).map(|r| r.map(|made| (made, ())))).map(|r| r.map(|(b, ())| b))
}

/// [`held_of_many`] for an operation that also gives back a value of its own (`T`: the gap a
/// blend leaves at its boundaries, say).
pub(crate) fn held_of_many_with<T>(
    bodies: &[&Body],
    what: &str,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
        &[&dyn solidcraft_kernel_api::HeldBody],
    ) -> Option<std::result::Result<(std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, T), solidcraft_kernel_api::BackendError>>,
) -> Option<Result<(Body, T)>> {
    if bodies.is_empty() {
        return None;
    }
    if let Err(e) = super::held_kernel::holds_all(bodies, what)? {
        return Some(Err(e));
    }
    let held: Vec<&dyn solidcraft_kernel_api::HeldBody> = bodies.iter().map(|b| b.held_body()).collect::<Option<_>>()?;
    let (made, extra) = match super::held_kernel::ask(what, |k| ask(k, &held))? {
        Ok(made) => made,
        Err(e) => return Some(Err(e)),
    };
    let result = Body::held(made);
    let result = match result.kernel_history(Some(bodies)) {
        Some(Ok(history)) => result.with_history(history, bodies),
        Some(Err(e)) => Err(e),
        None => Ok(result),
    };
    Some(result.map(|b| (b, extra)))
}

/// [`held_one`] for an operation that also gives back what it says of its inputs (`T`: the
/// picks a fillet left out, say).
pub(crate) fn held_one_with<T>(
    body: &Body,
    op: OpKind,
    ask: impl FnOnce(
        &dyn solidcraft_kernel_api::HeldKernel,
        &dyn solidcraft_kernel_api::HeldBody,
    ) -> Option<std::result::Result<(std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, T), solidcraft_kernel_api::BackendError>>,
) -> Option<Result<(Body, T)>> {
    // Only the asked kernel's own bodies are its to operate on.
    let held = match super::held_kernel::holds(body, op.name())? {
        Ok(held) => held,
        Err(e) => return Some(Err(e)),
    };
    Some(super::held_kernel::ask(op.name(), |k| ask(k, held))?.and_then(|(made, extra)| crate::adopt::made_from(made, body).map(|b| (b, extra))))
}
