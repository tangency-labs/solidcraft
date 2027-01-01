//! The router's planar projection ([`solidcraft_kernel_api::Projections`]), as
//! `solidcraft_kernel::projection`: sketch curves carried between planes, body edges read in a
//! plane as sketch geometry, and projected outlines tidied.
// The stub build answers without reading the arguments.
#![cfg_attr(not(feature = "solidcore"), allow(unused_variables))]

use solidcraft_kernel_api::OpKind;
#[cfg(feature = "solidcore")]
use solidcraft_kernel_api::Projections;
use solidcraft_kernel_api::record::brep::{Brep, Curve};
use solidcraft_kernel_api::record::{Plane, Seg2, Vec2, Vec3};

pub use solidcraft_kernel_api::projection::ProjectionRefused;
pub use solidcraft_kernel_api::record::projection::{OutlinePiece, PlanarPiece, PlanarSpline, PlaneRelation, Projection};

#[cfg(not(feature = "solidcore"))]
use crate::stub::{NO_KERNEL, unanswered};
use crate::{Which, which};
#[cfg(feature = "solidcore")]
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The budget of one body's big nets ([`is_big_net`]): a caller that reads many edges of one body
/// starts at this and passes it to each read ([`project_curve_within`]).
#[cfg(feature = "solidcore")]
pub const NET_WORK: usize = <Solidcore as Projections>::NET_WORK;
/// The stub build reads no nets, so it has no budget to spend.
#[cfg(not(feature = "solidcore"))]
pub const NET_WORK: usize = 0;

/// Whether `curve` is a big net: a spline of more than 4096 controls, whose reads and the merges
/// of what is read from it are paid from the body's budget ([`NET_WORK`]).
#[must_use]
pub fn is_big_net(curve: &Curve) -> bool {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.is_big_net(curve),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("projection::is_big_net", false),
    }
}

/// How `source` stands to `target`: parallel normals, seen edge on, an orientation reversed.
pub fn plane_relation(source: &Plane, target: &Plane) -> PlaneRelation {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.plane_relation(source, target),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("projection::plane_relation", PlaneRelation { parallel: false, edge_on: false, flip: false }),
    }
}

/// Points of `source` projected along `target`'s normal into `target`'s coordinates.
pub fn project_points(source: &Plane, target: &Plane, points: &[Vec2]) -> Vec<Vec2> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.project_points(source, target, points),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("projection::project_points", Vec::new()),
    }
}

/// A control spline of `source` (its `degree`, and its knots and weights where `metadata`
/// has them) projected into `target`; `collapse` when the planes are seen edge on.
pub fn project_control(
    source: &Plane,
    target: &Plane,
    points: &[Vec2],
    degree: usize,
    metadata: Option<(&[f64], &[f64])>,
    collapse: bool,
    max_coord: f64,
) -> Result<Vec<Projection>, ProjectionRefused> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.project_control(source, target, points, degree, metadata, collapse, max_coord),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProjectionRefused(NO_KERNEL.into())),
    }
}

/// Cubic Bézier pieces of `source` projected into `target`.
pub fn project_beziers(
    source: &Plane,
    target: &Plane,
    pieces: &[[Vec2; 4]],
    collapse: bool,
    max_coord: f64,
) -> Result<Vec<Projection>, ProjectionRefused> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.project_beziers(source, target, pieces, collapse, max_coord),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProjectionRefused(NO_KERNEL.into())),
    }
}

/// A fit spline through `points` of `source` projected into `target`, at most `limit` points.
pub fn project_fit(
    source: &Plane,
    target: &Plane,
    points: &[Vec2],
    periodic: bool,
    limit: usize,
    collapse: bool,
    max_coord: f64,
) -> Result<Vec<Projection>, ProjectionRefused> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.project_fit(source, target, points, periodic, limit, collapse, max_coord),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProjectionRefused(NO_KERNEL.into())),
    }
}

/// Circles and arcs of `source` projected into `target` exactly; `None` where they don't
/// project to circles, arcs, ellipses or lines.
pub fn project_arcs(source: &Plane, target: &Plane, arcs: &[Seg2], max_coord: f64) -> Result<Option<Vec<Projection>>, ProjectionRefused> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.project_arcs(source, target, arcs, max_coord),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProjectionRefused(NO_KERNEL.into())),
    }
}

/// Pieces read in `target` classified into sketch geometry, splines past `limit` points split.
pub fn classify_pieces(target: &Plane, pieces: &[PlanarPiece], limit: usize, max_coord: f64) -> Result<Vec<Projection>, ProjectionRefused> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.classify_pieces(target, pieces, limit, max_coord),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProjectionRefused(NO_KERNEL.into())),
    }
}

/// [`classify_pieces`] where the merge of each spline piece draws on `nets`, the budget a caller
/// starts at [`NET_WORK`] and shares among every read of one body (the same one
/// [`project_curve_within`] spends); a spline it cannot pay is kept as it was read. For pieces
/// read from a big net ([`is_big_net`]); those of any other are best classified with
/// [`classify_pieces`], which charges nothing.
pub fn classify_pieces_within(
    target: &Plane,
    pieces: &[PlanarPiece],
    limit: usize,
    max_coord: f64,
    nets: &mut usize,
) -> Result<Vec<Projection>, ProjectionRefused> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.classify_pieces_within(target, pieces, limit, max_coord, nets),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProjectionRefused(NO_KERNEL.into())),
    }
}

/// The part `interval` of `curve` (ends `ends`, `forward` or reversed) read exactly in `plane`
/// to `tol`, spending at most `work` steps; `None` where it isn't read exactly.
pub fn project_curve(
    curve: &Curve,
    interval: [f64; 2],
    forward: bool,
    ends: [Vec3; 2],
    plane: &Plane,
    tol: f64,
    work: &mut usize,
) -> Option<Vec<PlanarPiece>> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.project_curve(curve, interval, forward, ends, plane, tol, work),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// [`project_curve`] where a big net (more than 4096 controls) draws on `nets`, a budget the
/// caller starts at [`NET_WORK`] and shares among every read of one body; the plain form reads no
/// big net.
#[allow(clippy::too_many_arguments)]
pub fn project_curve_within(
    curve: &Curve,
    interval: [f64; 2],
    forward: bool,
    ends: [Vec3; 2],
    plane: &Plane,
    tol: f64,
    work: &mut usize,
    nets: &mut usize,
) -> Option<Vec<PlanarPiece>> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.project_curve_within(curve, interval, forward, ends, plane, tol, work, nets),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => None,
    }
}

/// The part `interval` of `curve` lying in `plane` as sketch geometry; `None` where it isn't
/// read exactly.
pub fn projected_part(
    curve: &Curve,
    interval: [f64; 2],
    ends: [Vec3; 2],
    plane: &Plane,
    tol: f64,
    limit: usize,
    max_coord: f64,
) -> Result<Option<Vec<Projection>>, ProjectionRefused> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.projected_part(curve, interval, ends, plane, tol, limit, max_coord),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProjectionRefused(NO_KERNEL.into())),
    }
}

/// Edge `index` of `body` projected into `plane` as sketch geometry; `None` where it isn't
/// projected exactly.
pub fn projected_edge(
    body: &Brep,
    plane: &Plane,
    index: usize,
    tol: f64,
    limit: usize,
    max_coord: f64,
) -> Result<Option<Vec<Projection>>, ProjectionRefused> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.projected_edge(body, plane, index, tol, limit, max_coord),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProjectionRefused(NO_KERNEL.into())),
    }
}

/// [`projected_edge`] where the edge's big net (more than 4096 controls) draws on `nets` (see
/// [`project_curve_within`]).
pub fn projected_edge_within(
    body: &Brep,
    plane: &Plane,
    index: usize,
    tol: f64,
    limit: usize,
    max_coord: f64,
    nets: &mut usize,
) -> Result<Option<Vec<Projection>>, ProjectionRefused> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.projected_edge_within(body, plane, index, tol, limit, max_coord, nets),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProjectionRefused(NO_KERNEL.into())),
    }
}

/// The projected pieces of one stretch of an edge, tidied: a point (an edge seen end on)
/// dropped, a conic spline as its conic spans, a conic seen edge on as its line, circular
/// conics as arcs of their circle, joined.
pub fn tidy_stretch(geom: Vec<OutlinePiece>) -> Vec<OutlinePiece> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tidy_stretch(geom),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("projection::tidy_stretch", geom),
    }
}

/// One silhouette's pieces, tidied: a conic seen edge on as its line, circular conics as arcs
/// of their circle, joined.
pub fn tidy_silhouette(geom: Vec<OutlinePiece>) -> Vec<OutlinePiece> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.tidy_silhouette(geom),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("projection::tidy_silhouette", geom),
    }
}

/// Whether `p` lies within `tol` of the piece `g`.
pub fn near(g: &OutlinePiece, p: Vec2, tol: f64) -> bool {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.near(g, p, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("projection::near", false),
    }
}

/// The pieces, an end within `gap` of an end met before moved onto it.
pub fn meet_at_shared_ends(geom: Vec<OutlinePiece>, gap: f64) -> Vec<OutlinePiece> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.meet_at_shared_ends(geom, gap),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("projection::meet_at_shared_ends", geom),
    }
}

/// The pieces, each conic that is an arc of a circle as that arc, and arcs of one circle that
/// follow each other joined, a whole turn into the circle.
pub fn round_conics(geom: Vec<OutlinePiece>) -> Vec<OutlinePiece> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.round_conics(geom),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("projection::round_conics", geom),
    }
}

/// The pieces, those that coincide within `tol` drawn once.
pub fn drop_coincident(geom: Vec<OutlinePiece>, tol: f64) -> Vec<OutlinePiece> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.drop_coincident(geom, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("projection::drop_coincident", geom),
    }
}

/// Indexes of the straight pieces whose ends lie strictly inside two different other pieces,
/// in order. `None` when nothing is removed.
pub fn interior_line_indexes(geom: &[OutlinePiece], tol: f64) -> Option<Vec<usize>> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.interior_line_indexes(geom, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => unanswered("projection::interior_line_indexes", None),
    }
}

/// `spline` cut exactly, in order along it, at its interior knot nearest each of `at` within
/// `tol` times (1 + its size); `None` when none of them cuts it.
pub fn split_spline_at(spline: &PlanarSpline, at: &[Vec2], tol: f64) -> Result<Option<Vec<PlanarSpline>>, ProjectionRefused> {
    match which(OpKind::Projection) {
        #[cfg(feature = "solidcore")]
        Which::Solidcore => Solidcore.split_spline_at(spline, at, tol),
        #[cfg(not(feature = "solidcore"))]
        Which::Stub => Err(ProjectionRefused(NO_KERNEL.into())),
    }
}
