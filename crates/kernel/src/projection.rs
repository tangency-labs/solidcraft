//! The router's planar projection ([`solidcraft_kernel_api::Projections`]), as
//! `solidcraft_kernel::projection`: sketch curves carried between planes, body edges read in a
//! plane as sketch geometry, and projected outlines tidied.

use solidcraft_kernel_api::record::brep::{Brep, Curve};
use solidcraft_kernel_api::record::{Plane, Seg2, Vec2, Vec3};
use solidcraft_kernel_api::{OpKind, Projections};

pub use solidcraft_kernel_api::projection::ProjectionRefused;
pub use solidcraft_kernel_api::record::projection::{OutlinePiece, PlanarPiece, PlanarSpline, PlaneRelation, Projection};

use crate::{Which, which};
use solidcraft_kernel_solidcore::backend::Solidcore;

/// The budget of one body's big nets ([`is_big_net`]): a caller that reads many edges of one body
/// starts at this and passes it to each read ([`project_curve_within`]).
pub const NET_WORK: usize = <Solidcore as Projections>::NET_WORK;

/// Whether `curve` is a big net: a spline of more than 4096 controls, whose reads and the merges
/// of what is read from it are paid from the body's budget ([`NET_WORK`]).
#[must_use]
pub fn is_big_net(curve: &Curve) -> bool {
    match which(OpKind::Projection) {
        Which::Solidcore => Solidcore.is_big_net(curve),
    }
}

/// How `source` stands to `target`: parallel normals, seen edge on, an orientation reversed.
pub fn plane_relation(source: &Plane, target: &Plane) -> PlaneRelation {
    match which(OpKind::Projection) {
        Which::Solidcore => Solidcore.plane_relation(source, target),
    }
}

/// Points of `source` projected along `target`'s normal into `target`'s coordinates.
pub fn project_points(source: &Plane, target: &Plane, points: &[Vec2]) -> Vec<Vec2> {
    match which(OpKind::Projection) {
        Which::Solidcore => Solidcore.project_points(source, target, points),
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
        Which::Solidcore => Solidcore.project_control(source, target, points, degree, metadata, collapse, max_coord),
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
        Which::Solidcore => Solidcore.project_beziers(source, target, pieces, collapse, max_coord),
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
        Which::Solidcore => Solidcore.project_fit(source, target, points, periodic, limit, collapse, max_coord),
    }
}

/// Circles and arcs of `source` projected into `target` exactly; `None` where they don't
/// project to circles, arcs, ellipses or lines.
pub fn project_arcs(source: &Plane, target: &Plane, arcs: &[Seg2], max_coord: f64) -> Result<Option<Vec<Projection>>, ProjectionRefused> {
    match which(OpKind::Projection) {
        Which::Solidcore => Solidcore.project_arcs(source, target, arcs, max_coord),
    }
}

/// Pieces read in `target` classified into sketch geometry, splines past `limit` points split.
pub fn classify_pieces(target: &Plane, pieces: &[PlanarPiece], limit: usize, max_coord: f64) -> Result<Vec<Projection>, ProjectionRefused> {
    match which(OpKind::Projection) {
        Which::Solidcore => Solidcore.classify_pieces(target, pieces, limit, max_coord),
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
        Which::Solidcore => Solidcore.classify_pieces_within(target, pieces, limit, max_coord, nets),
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
        Which::Solidcore => Solidcore.project_curve(curve, interval, forward, ends, plane, tol, work),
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
        Which::Solidcore => Solidcore.project_curve_within(curve, interval, forward, ends, plane, tol, work, nets),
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
        Which::Solidcore => Solidcore.projected_part(curve, interval, ends, plane, tol, limit, max_coord),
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
        Which::Solidcore => Solidcore.projected_edge(body, plane, index, tol, limit, max_coord),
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
        Which::Solidcore => Solidcore.projected_edge_within(body, plane, index, tol, limit, max_coord, nets),
    }
}

/// The projected pieces of one stretch of an edge, tidied: a point (an edge seen end on)
/// dropped, a conic spline as its conic spans, a conic seen edge on as its line, circular
/// conics as arcs of their circle, joined.
pub fn tidy_stretch(geom: Vec<OutlinePiece>) -> Vec<OutlinePiece> {
    match which(OpKind::Projection) {
        Which::Solidcore => Solidcore.tidy_stretch(geom),
    }
}

/// One silhouette's pieces, tidied: a conic seen edge on as its line, circular conics as arcs
/// of their circle, joined.
pub fn tidy_silhouette(geom: Vec<OutlinePiece>) -> Vec<OutlinePiece> {
    match which(OpKind::Projection) {
        Which::Solidcore => Solidcore.tidy_silhouette(geom),
    }
}

/// Whether `p` lies within `tol` of the piece `g`.
pub fn near(g: &OutlinePiece, p: Vec2, tol: f64) -> bool {
    match which(OpKind::Projection) {
        Which::Solidcore => Solidcore.near(g, p, tol),
    }
}

/// The pieces, an end within `gap` of an end met before moved onto it.
pub fn meet_at_shared_ends(geom: Vec<OutlinePiece>, gap: f64) -> Vec<OutlinePiece> {
    match which(OpKind::Projection) {
        Which::Solidcore => Solidcore.meet_at_shared_ends(geom, gap),
    }
}

/// The pieces, those that coincide within `tol` drawn once.
pub fn drop_coincident(geom: Vec<OutlinePiece>, tol: f64) -> Vec<OutlinePiece> {
    match which(OpKind::Projection) {
        Which::Solidcore => Solidcore.drop_coincident(geom, tol),
    }
}

/// `spline` cut exactly, in order along it, at its interior knot nearest each of `at` within
/// `tol` times (1 + its size); `None` when none of them cuts it.
pub fn split_spline_at(spline: &PlanarSpline, at: &[Vec2], tol: f64) -> Result<Option<Vec<PlanarSpline>>, ProjectionRefused> {
    match which(OpKind::Projection) {
        Which::Solidcore => Solidcore.split_spline_at(spline, at, tol),
    }
}
