//! Beads along a body's edges, one weld's as one body of its own ([`weld`]), and the reads a
//! weld feature places and sizes them by: the edges at picked points ([`edges_at`]), the inside
//! corners at an edge ([`corners`]) and the angle of one ([`angle`]). One weld can also run among
//! separate parts, along their edges and between two parts' faces ([`weld_among`], the angle of a
//! joint between parts [`angle_between`]). The parts are only read.
//! Edges and faces are named by their indices in the body's record, as every other pick is.

pub use solidcore_ops::bead::{
    AngleRange, BeadFace, BeadStop, BeadStretch, Between, Chain, CornerRead, CutShort, End, HoleUnder, JointRead, Meet, MeetRead, OutsideCorner,
    OutsideCorners, Placed, PlacedStop, Run, Size, StopCause, ToeUnproved, chain, chain_place, chain_point, chain_stretches, legs_and_throat,
    stretches,
};
use solidcore_record::Vec3;

use crate::body::Body;
use crate::{KernelError, Result, guard};

const WHAT: &str = "a weld bead";

/// What [`weld_among`] gives: the weld's body, where its beads stop, its outside corners read back and
/// its toes not proved on their faces.
pub type BuiltAmong = (Body, Vec<PlacedStop>, Vec<CornerRead>, Vec<ToeUnproved>);

fn kernel_error(e: solidcore_ops::Error) -> KernelError {
    match e {
        e @ (solidcore_ops::Error::Refused { .. } | solidcore_ops::Error::Argument) => KernelError::Invalid(format!("{WHAT}: {e}")),
        e @ (solidcore_ops::Error::TooLarge { .. } | solidcore_ops::Error::NoRoom) => KernelError::TooLarge(format!("{WHAT}: {e}")),
        solidcore_ops::Error::Internal(m) => KernelError::Internal(format!("{WHAT}: {m}")),
        e => KernelError::Failed(format!("{WHAT}: {e}")),
    }
}

/// The kernel form of the part `b`. In work held to one kernel, a part of another kernel whose
/// record solidcore cannot read is that kernel's refusal, not a fault of the part.
fn ops_of(b: &Body) -> Result<crate::body::OpsForm> {
    b.ops_body_result(WHAT, || KernelError::Invalid(format!("{WHAT}: the part is a mesh body, not a solid or a sheet"))).map_err(|e| {
        match b.held_body() {
            Some(h) if b.own().is_none() && b.ops.refusal().is_some() && solidcraft_kernel_api::asked::held_to().is_some() => {
                KernelError::Refused { op: WHAT.into(), kernel: h.backend().0.into(), why: "does not take it".into() }
            }
            _ => e,
        }
    })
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

/// The edge of `body` at `point`, picked as [`edges_at`] picks it, or `None` where no edge is
/// near the point: for a caller looking a point up on several parts.
///
/// # Errors
/// A mesh body, the kernel's other failures (only a pick near no edge is `None`).
pub fn edge_near(body: &Body, point: [f64; 3]) -> Result<Option<usize>> {
    match edges_at(body, &[point]) {
        Ok(edges) => Ok(edges.first().copied()),
        Err(KernelError::Invalid(m)) if m.starts_with(crate::blend_smlib::NO_EDGE_NEAR) => Ok(None),
        Err(e) => Err(e),
    }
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
    guard(WHAT, || solidcore_ops::bead::inside_corners(ops, order, edge).map_err(kernel_error))
}

/// The angle (radians) between the two faces a bead on record edge `edge` of `body` lies
/// between (`faces` when given, else the edge's two), at the middle of the edge.
///
/// # Errors
/// Faces that bound no inside corner of the edge, an index past the record, a mesh body.
pub fn angle(body: &Body, edge: usize, faces: Option<[usize; 2]>) -> Result<f64> {
    let form = ops_of(body)?;
    let (ops, order) = &*form;
    guard(WHAT, || solidcore_ops::bead::pair_angle(ops, order, edge, faces).map_err(kernel_error))
}

/// The least and the greatest angle between the two faces a bead on record edge `edge` of
/// `body` lies between, along the whole edge, each with where it is read; faces as [`angle`]'s.
///
/// # Errors
/// As [`angle`]'s; faces that do not meet in an inside corner all along the edge.
pub fn angle_range(body: &Body, edge: usize, faces: Option<[usize; 2]>) -> Result<AngleRange> {
    let form = ops_of(body)?;
    let (ops, order) = &*form;
    guard(WHAT, || solidcore_ops::bead::pair_angle_range(ops, order, edge, faces).map_err(kernel_error))
}

/// The stretches of `run`'s edge of `body` a bead of the run's size and the face `face`
/// builds along when it stops where the angle between its faces passes `max_angle` (radians) or
/// a toe runs off its face, each with its ends as fractions of the edge's length as [`weld`]'s
/// spans, and how each end stops. A fillet weld round a tube on a tube stops there (#24180 W20).
///
/// # Errors
/// As [`angle`]'s; a limit or a size the bead cannot take.
pub fn run_stretches(body: &Body, run: &Run, face: BeadFace, max_angle: f64) -> Result<Vec<BeadStretch>> {
    let form = ops_of(body)?;
    let (ops, order) = &*form;
    guard(WHAT, || solidcore_ops::bead::run_stretches(ops, order, run, face, max_angle).map_err(kernel_error))
}

/// One weld's beads along `runs` of `body`, as one body: face `face` (one arc, its sagitta `> 0`
/// convex, `< 0` concave, `0` flat; or two halves meeting at the chord's middle, each its own
/// sagitta, the first at the first leg's toe), along `spans` of each edge (fractions of its
/// length; none: the whole edge) with `ends` at each span's ends, each run's bead only within its stretches in `within`
/// (one per run, or none; `None`: the whole edge; [`run_stretches`]), two beads round an outside
/// corner meeting as `corner` asks (wrapped round it or mitred, single corners as picked), with
/// the outside corners of two beads where `corner` asks to read them, and the runs with a toe built
/// but not proved to lie on its face ([`ToeUnproved`]). `body` is left as it was.
///
/// # Errors
/// [`KernelError::Invalid`] for runs, sizes, spans or stretches the bead cannot take;
/// [`KernelError::TooLarge`] for a size past its faces (naming the size that fits); the
/// kernel's other refusals.
pub fn weld(
    body: &Body,
    runs: &[Run],
    face: BeadFace,
    spans: &[[f64; 2]],
    within: &[Option<Vec<[f64; 2]>>],
    ends: [End; 2],
    corner: &OutsideCorners,
) -> Result<(Body, Vec<CornerRead>, Vec<ToeUnproved>)> {
    let form = ops_of(body)?;
    let (ops, order) = &*form;
    let (bead, reads, toes) =
        guard(WHAT, || solidcore_ops::bead::weld_body_within(ops, order, runs, face, spans, within, ends, corner.clone()).map_err(kernel_error))?;
    let (record, _) = bead.to_record().map_err(kernel_error)?;
    Ok((Body::from_record(record)?, reads, toes))
}

/// The kernel forms of `parts`, in their order.
fn forms_of(parts: &[&Body]) -> Result<Vec<crate::body::OpsForm>> {
    parts.iter().map(|p| ops_of(p)).collect()
}

/// One weld's beads among the separate `parts`, as one body: edges of one part
/// ([`Placed::Run`]) and joints between two parts' faces ([`Placed::Between`]), the parts named by
/// their places in `parts` and faces and edges by their record indices; `face`, `spans`, `ends`
/// and `corner` as [`weld`]'s. Each joint with a limit in `stops` (one per joint, or none) stops where
/// the angle between its faces passes it (radians) or a leg runs off its face, and where it
/// stops comes back with the body (#24180 W20). Each joint with stretches in `along` (one per
/// joint, or none) is built only within them ([`chain_stretches`], #24180 W10). The joints along a
/// part's own edge with a toe not proved to lie on its face come back too ([`ToeUnproved`]). Every
/// part is left as it was.
///
/// # Errors
/// As [`weld`]'s, for each joint; a mesh part; `stops` or `along` neither empty nor one per joint.
pub fn weld_among(
    parts: &[&Body],
    joints: &[Placed],
    face: BeadFace,
    spans: &[[f64; 2]],
    ends: [End; 2],
    stops: &[Option<f64>],
    along: &[Option<Vec<[f64; 2]>>],
    corner: &OutsideCorners,
) -> Result<BuiltAmong> {
    let forms = forms_of(parts)?;
    let pairs: Vec<(&solidcore_ops::Body, &solidcore_ops::Order)> = forms.iter().map(|f| (&f.0, &f.1)).collect();
    let (bead, stopped, reads, toes) =
        guard(WHAT, || solidcore_ops::bead::weld_among_along(&pairs, joints, face, spans, ends, stops, along, corner.clone()).map_err(kernel_error))?;
    let (record, _) = bead.to_record().map_err(kernel_error)?;
    Ok((Body::from_record(record)?, stopped, reads, toes))
}

/// The piece round an outside corner between two beads laid apart by [`weld_among`], each a joint
/// with its own size and face (each a joint that ends at the corner): its section grows round the
/// corner from the first bead's end to the second's, and its flat ends are the beads' own, so it
/// joins them. `round` is the face that rounds the corner off, a cylinder (its part's place in
/// `parts`, its record index); none for a sharp corner. The beads are not built or read, every part
/// is left as it was, and whether the piece's toe stays on its plate is not looked at.
///
/// # Errors
/// [`KernelError::Invalid`] for an index or a size the bead cannot take, beads with no one end each
/// at the corner and a `round` that is no cylinder; [`KernelError::Failed`] for a corner not built
/// (not an outside corner of two beads on one plane, a leaning wall at a rounded one, a face of
/// two halves beside an arc, a concave face too deep); a mesh part.
pub fn corner_between(parts: &[&Body], beads: [(Placed, BeadFace); 2], round: Option<[usize; 2]>) -> Result<Body> {
    let forms = forms_of(parts)?;
    let pairs: Vec<(&solidcore_ops::Body, &solidcore_ops::Order)> = forms.iter().map(|f| (&f.0, &f.1)).collect();
    let piece = guard(WHAT, || solidcore_ops::bead::corner_between(&pairs, beads, round).map_err(kernel_error))?;
    let (record, _) = piece.to_record().map_err(kernel_error)?;
    Body::from_record(record)
}

/// The angle (radians) between the two faces of the joint `between` among `parts`, at the middle
/// of its line.
///
/// # Errors
/// A line that does not lie on both faces, faces in no inside corner along it, an index past its
/// record, a mesh part.
pub fn angle_between(parts: &[&Body], between: &Between) -> Result<f64> {
    let forms = forms_of(parts)?;
    let pairs: Vec<(&solidcore_ops::Body, &solidcore_ops::Order)> = forms.iter().map(|f| (&f.0, &f.1)).collect();
    guard(WHAT, || solidcore_ops::bead::between_angle(&pairs, between).map_err(kernel_error))
}

/// The angle (radians) between the two faces of `meet` among `parts` at the middle of the first
/// joint found between them, or `None` where they meet along no edge of either.
///
/// # Errors
/// An index past its record, a mesh part, the kernel's errors.
pub fn meet_angle(parts: &[&Body], meet: &Meet) -> Result<Option<f64>> {
    let forms = forms_of(parts)?;
    let pairs: Vec<(&solidcore_ops::Body, &solidcore_ops::Order)> = forms.iter().map(|f| (&f.0, &f.1)).collect();
    guard(WHAT, || solidcore_ops::bead::meet_angle(&pairs, meet).map_err(kernel_error))
}

/// [`meet_angle`], with the first joint's ends and length, how many joints the faces meet along
/// and the joints cut short where a part ends ([`MeetRead`]), or `None` where they meet along no
/// edge of either.
///
/// # Errors
/// As [`meet_angle`]'s.
pub fn meet_read(parts: &[&Body], meet: &Meet) -> Result<Option<MeetRead>> {
    let forms = forms_of(parts)?;
    let pairs: Vec<(&solidcore_ops::Body, &solidcore_ops::Order)> = forms.iter().map(|f| (&f.0, &f.1)).collect();
    guard(WHAT, || solidcore_ops::bead::meet_read(&pairs, meet).map_err(kernel_error))
}

/// Which toes of the beads [`weld_among`] would build for `joints` among `parts` over `spans`
/// lie over a hole of their face (#24180 W19 item 2): one [`HoleUnder`] for each joint and part
/// ([`solidcore_ops::bead::holes_under`]). The weld is built over such a hole and says so.
/// Parts with no face of more than one loop answer none at once, their joints not placed.
///
/// # Errors
/// A span not usable (out of order or overlapping the next included), a mesh part; an index past
/// its record or a size not usable where a part has a face of more than one loop (with none,
/// joints are not placed, so neither is checked); the kernel's errors.
pub fn holes_under(parts: &[&Body], joints: &[Placed], face: impl Into<BeadFace>, spans: &[[f64; 2]]) -> Result<Vec<HoleUnder>> {
    let forms = forms_of(parts)?;
    let pairs: Vec<(&solidcore_ops::Body, &solidcore_ops::Order)> = forms.iter().map(|f| (&f.0, &f.1)).collect();
    guard(WHAT, || solidcore_ops::bead::holes_under(&pairs, joints, face, spans).map_err(kernel_error))
}

/// Whether face `faces[0]` of `parts[bodies[0]]` and face `faces[1]` of `parts[bodies[1]]` (record
/// indices; one part twice for a joint of one body) meet at `at`, a point of both within `reach`,
/// as a T joint: one part's foot ends inside the other's face, either way round, where a corner
/// joint's part ends at it ([`solidcore_ops::bead::is_tee`]). Read on the parts' exact faces and
/// material, no mesh.
///
/// # Errors
/// An index past its list, a mesh part, the kernel's errors.
pub fn is_tee(parts: &[&Body], bodies: [usize; 2], faces: [usize; 2], at: [f64; 3], reach: f64) -> Result<bool> {
    let forms = forms_of(parts)?;
    let pairs: Vec<(&solidcore_ops::Body, &solidcore_ops::Order)> = forms.iter().map(|f| (&f.0, &f.1)).collect();
    guard(WHAT, || solidcore_ops::bead::is_tee(&pairs, bodies, faces, at, reach).map_err(kernel_error))
}
