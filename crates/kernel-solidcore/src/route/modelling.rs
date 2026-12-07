//! The router's body-making operations ([`solidcraft_kernel_api::Modelling`]).

use crate::Result;
use crate::body::Body;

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
