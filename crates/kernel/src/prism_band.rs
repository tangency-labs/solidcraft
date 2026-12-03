//! Whether a body keeps one section along a direction (solidcore's `prism::band`): the slab
//! between two levels checked face by face, and the middle of the longest run where it does.
//! For features that cut a body across and lengthen it, as Stretch does (#20512).

/// What crosses a slab and keeps it from being a prism along the direction.
pub use solidcore_ops::prism::Crossing as PrismCrossing;
use solidcore_record::Vec3;

use crate::{Body, KernelError, Result};

fn ops_failed(what: &'static str) -> impl Fn(solidcore_ops::Error) -> KernelError {
    move |e| KernelError::Failed(format!("{what}: {e}"))
}

/// Whether the slab of `body` from level `lo` to `hi` along `normal` (mm, levels measured from
/// the origin) is a prism along it, its caps read within `eps`: `None` when it is, else what
/// crosses and a point on that face.
pub fn prism_band(body: &Body, normal: Vec3, lo: f64, hi: f64, eps: f64) -> Result<Option<(PrismCrossing, Vec3)>> {
    body.require_brep("prism band")?;
    let form = body.ops_body().ok_or_else(|| KernelError::Failed("prism band: the body could not be read".into()))?;
    let (ops, _) = &*form;
    let crossed = solidcore_ops::prism::band(ops, normal.into(), lo, hi, eps).map_err(ops_failed("prism band"))?;
    Ok(crossed.map(|(crossing, at)| (crossing, at.into())))
}

/// The middle of the longest run of `body` along `normal` where it keeps one section, as the
/// distance along `normal` from `from`, or from the body's least level along it; the middle of
/// the body when no run is left. `None` for a body with no length along `normal`.
pub fn longest_run_middle(body: &Body, normal: Vec3, from: Option<Vec3>) -> Result<Option<f64>> {
    body.require_brep("longest run")?;
    let form = body.ops_body().ok_or_else(|| KernelError::Failed("longest run: the body could not be read".into()))?;
    let (ops, _) = &*form;
    solidcore_ops::prism::longest_run_middle(ops, normal.into(), from.map(Into::into)).map_err(ops_failed("longest run"))
}
