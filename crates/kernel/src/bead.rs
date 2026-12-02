//! Beads along a body's edges, one weld's as one body of its own ([`weld`]), and the reads a
//! weld feature places and sizes them by: the edges at picked points ([`edges_at`]), the inside
//! corners at an edge ([`corners`]) and the angle of one ([`angle`]). The part is only read.
//! Edges and faces are named by their indices in the body's record, as every other pick is.

use solidcore_record::Vec3;
pub use solidcraft_features_weld::ops::bead::{End, Run, Size};

use crate::body::Body;
use crate::{KernelError, Result, guard};

const WHAT: &str = "a weld bead";

fn kernel_error(e: solidcore_ops::Error) -> KernelError {
    match e {
        e @ (solidcore_ops::Error::Refused { .. } | solidcore_ops::Error::Argument) => KernelError::Invalid(format!("{WHAT}: {e}")),
        e @ (solidcore_ops::Error::TooLarge { .. } | solidcore_ops::Error::NoRoom) => KernelError::TooLarge(format!("{WHAT}: {e}")),
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("{WHAT}: {m}")),
        e => KernelError::Failed(format!("{WHAT}: {e}")),
    }
}

fn ops_of(b: &Body) -> Result<crate::body::OpsForm> {
    b.ops_body_result(WHAT, || KernelError::Invalid(format!("{WHAT}: the part is a mesh body, not a solid or a sheet")))
}

/// The edges of `body` through `points` (record indices, one per point), picked as blends pick
/// them.
///
/// # Errors
/// A point on no edge, or a mesh body.
pub fn edges_at(body: &Body, points: &[[f64; 3]]) -> Result<Vec<usize>> {
    let picks: Vec<Vec3> = points.iter().map(|&p| Vec3::from(p)).collect();
    guard(WHAT, || crate::blend_smlib::picked_edges(body, &picks).map(|(edges, _)| edges))
}

/// The inside corners a bead can lie in at record edge `edge` of `body`, as pairs of record
/// face indices in the record's face order, the corners in the order of their first face: one
/// on an edge between two faces in an inside corner, none on an outside or tangent edge, one each
/// side of the stem on a T of sheets.
///
/// # Errors
/// An edge past the record, a mesh body, the kernel's errors.
pub fn corners(body: &Body, edge: usize) -> Result<Vec<[usize; 2]>> {
    let form = ops_of(body)?;
    let (ops, order) = &*form;
    guard(WHAT, || solidcraft_features_weld::ops::bead::inside_corners(ops, order, edge).map_err(kernel_error))
}

/// The angle (radians) between the two faces a bead on record edge `edge` of `body` lies
/// between (`faces` when given, else the edge's two), at the middle of the edge.
///
/// # Errors
/// Faces that bound no inside corner of the edge, an index past the record, a mesh body.
pub fn angle(body: &Body, edge: usize, faces: Option<[usize; 2]>) -> Result<f64> {
    let form = ops_of(body)?;
    let (ops, order) = &*form;
    guard(WHAT, || solidcraft_features_weld::ops::bead::pair_angle(ops, order, edge, faces).map_err(kernel_error))
}

/// One weld's beads along `runs` of `body`, as one body: profile `sagitta` (`> 0` convex, `< 0`
/// concave, `0` flat), along `spans` of each edge (fractions of its length; none: the whole
/// edge) with `ends` at each span's ends. `body` is left as it was.
///
/// # Errors
/// [`KernelError::Invalid`] for runs, sizes or spans the bead cannot take;
/// [`KernelError::TooLarge`] for a size past its faces (naming the size that fits); the
/// kernel's other refusals.
pub fn weld(body: &Body, runs: &[Run], sagitta: f64, spans: &[[f64; 2]], ends: [End; 2]) -> Result<Body> {
    let form = ops_of(body)?;
    let (ops, order) = &*form;
    let bead = guard(WHAT, || solidcraft_features_weld::ops::bead::weld_body(ops, order, runs, sagitta, spans, ends).map_err(kernel_error))?;
    let (record, _) = bead.to_record().map_err(kernel_error)?;
    Body::from_record(record)
}
