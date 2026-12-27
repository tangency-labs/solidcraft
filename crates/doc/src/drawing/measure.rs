//! Measurement on drawing views (W19a, #4896), drawing code only: what a dimension on a view reads, in model
//! millimetres or radians, from model points and edges and the view's basis. One rule for every
//! dimension: the dimension record (W19b) keeps what to measure, and W09 formats the number.
//!
//! A value is **projected** (as the view shows it) or **true** (as the model has it);
//! `foreshortened` says a measured line isn't parallel to the view's plane, so the two differ. The
//! view's scale and place on the sheet never change a measurement.

use cad_geom::det::DetMath;
use serde::Deserialize;

use super::dimension::SetKind;
use super::line_maths::LineCoords;
use solidcraft_geom::EPS;
use solidcraft_geom::drawing_view::{Invalid, PARALLEL};
use solidcraft_geom::prelude::*;
use solidcraft_geom::section::{MAX_NUMBER, validate_plane};
use solidcraft_kernel::api::record::{Plane, Vec2, Vec3};

type Result<T> = std::result::Result<T, Invalid>;

fn require(condition: bool, message: &'static str) -> Result<()> {
    if condition { Ok(()) } else { Err(Invalid(message)) }
}

/// Which way a linear dimension measures on its view.
#[derive(Clone, Copy, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum LinearDirection {
    /// Along the view's horizontal (paper x).
    Horizontal,
    /// Along the view's vertical (paper y).
    Vertical,
    /// Along the segment as the view shows it.
    Aligned,
    /// Along a direction on the view, in its plane's coordinates (any length but zero): a rotated
    /// dimension, or one along a picked edge.
    Along(Vec2),
}

/// What a dimension reads: the length or angle as the view shows it, or as the model has it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reading {
    Projected,
    True,
}

/// The line an angle is measured from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AngleFrom {
    /// The view's horizontal, pointing right (paper +x).
    Horizontal,
    /// The view's vertical, pointing up (paper +y).
    Vertical,
    /// A model direction, such as the part's axis, as the view shows it.
    ModelAxis(Vec3),
    /// Another edge, from its first point to its second.
    Edge(Vec3, Vec3),
}

/// What a dimension reads, and whether a measured line is out of the view's plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measured {
    /// Model millimetres, or radians for an angle.
    pub value: f64,
    /// A measured line isn't parallel to the view's plane, so its projected value differs from
    /// the model's.
    pub foreshortened: bool,
}

/// The distance from `a` to `b` (model points) that a linear dimension measuring `direction` on
/// the view through `basis` reads. A true reading is the segment's own length, so it goes with
/// [`LinearDirection::Aligned`] only: a true horizontal has no one meaning in a tilted view.
pub fn linear(basis: &Plane, a: Vec3, b: Vec3, direction: LinearDirection, reading: Reading) -> Result<Measured> {
    let d = segment(basis, a, b)?;
    let shown = Vec2::new(d.dot(basis.x), d.dot(basis.y));
    let value = match (direction, reading) {
        (LinearDirection::Aligned, Reading::True) => d.len(),
        (_, Reading::True) => return Err(Invalid("a true length is along the segment: measure it aligned")),
        (LinearDirection::Horizontal, Reading::Projected) => shown.x.abs(),
        (LinearDirection::Vertical, Reading::Projected) => shown.y.abs(),
        (LinearDirection::Aligned, Reading::Projected) => shown.len(),
        (LinearDirection::Along(along), Reading::Projected) => {
            let along = along.normalized().ok_or(Invalid("the direction to measure along is zero or not finite"))?;
            shown.dot(along).abs()
        }
    };
    require(value > EPS, reads_zero(direction, shown))?;
    Ok(Measured { value, foreshortened: out_of_plane(basis, d) })
}

/// Why a linear dimension measuring `direction` between points `shown` apart on the view reads 0
/// (#34609): the direction it measured along, and what to measure instead. The app shows these in
/// the interface language: each is the English text of a `diagnostic.drawing_dimension_reads_zero_*`
/// message, so a change here changes that message too.
pub fn reads_zero(direction: LinearDirection, shown: Vec2) -> &'static str {
    if shown.len() <= EPS {
        return READS_ZERO_END_ON;
    }
    match direction {
        LinearDirection::Horizontal => READS_ZERO_HORIZONTAL,
        LinearDirection::Vertical => READS_ZERO_VERTICAL,
        LinearDirection::Aligned => READS_ZERO_END_ON,
        LinearDirection::Along(_) => READS_ZERO_ALONG,
    }
}

/// A horizontal dimension between points one above the other on the view.
pub const READS_ZERO_HORIZONTAL: &str =
    "a horizontal dimension here would read 0: the points are one above the other in this view. Use a vertical or aligned dimension instead";
/// A vertical dimension between points side by side on the view.
pub const READS_ZERO_VERTICAL: &str =
    "a vertical dimension here would read 0: the points are side by side in this view. Use a horizontal or aligned dimension instead";
/// A dimension along a given direction between points in line square to it on the view.
pub const READS_ZERO_ALONG: &str =
    "a dimension along this direction would read 0: the points line up square to it in this view. Use an aligned dimension instead";
/// Any dimension between points the view shows as one point: one is behind the other.
pub const READS_ZERO_END_ON: &str =
    "the dimension would read 0: one point is behind the other in this view. Pick points that are apart in this view, or measure in another view";

/// What a chain of linear dimensions reads: one member from each point to the next, and the
/// overall from the first to the last, which the members add up to.
#[derive(Clone, Debug, PartialEq)]
pub struct Chain {
    pub members: Vec<Measured>,
    pub overall: Measured,
}

/// The chain of linear dimensions through `points` (model points, in order) on the view through
/// `basis`, every member measured along one line as the view shows it: `direction` as [`linear`]
/// takes it, aligned being the line from the first point to the last. (A chain reads projected:
/// the true lengths between points off one line don't add up.) The line runs the way the first
/// point to the last goes, and each member must be more than 0 along it, so a point out of order,
/// or lined up across the line with the one before, is refused, never moved.
pub fn chain(basis: &Plane, points: &[Vec3], direction: LinearDirection) -> Result<Chain> {
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return Err(Invalid("a chain has no points")) };
    require(points.len() >= 3, "a chain is at least 3 points: 2 make one linear dimension")?;
    let line = line_of(basis, *first, *last, direction)?;
    let shown = |d: Vec3| Vec2::new(d.dot(basis.x), d.dot(basis.y));
    let whole = segment(basis, *first, *last)?;
    let members = points
        .iter()
        .zip(points.iter().skip(1))
        .map(|(a, b)| {
            let d = segment(basis, *a, *b)?;
            let value = shown(d).dot(line);
            require(value > EPS, "a chain's points run one way along its line: each one past the one before")?;
            Ok(Measured { value, foreshortened: out_of_plane(basis, d) })
        })
        .collect::<Result<Vec<_>>>()?;
    let overall = Measured { value: shown(whole).dot(line), foreshortened: members.iter().any(|m| m.foreshortened) };
    Ok(Chain { members, overall })
}

/// What a set of dimensions from one origin reads: each target's distance from the origin along one
/// line, in the targets' order, and the farthest of them.
#[derive(Clone, Debug, PartialEq)]
pub struct FromOrigin {
    pub members: Vec<Measured>,
    pub farthest: Measured,
}

/// The distances from `origin` to each of `targets` (model points) on the view through `basis`,
/// along one line as the view shows it, as a `set` of that kind reads them. Projected, as a chain
/// reads. Targets come in any order and two may read the same; one in line with the origin reads 0,
/// and a set whose targets are all in line with its origin is refused. The line is `direction` as
/// [`linear`] takes it, aligned running from the origin to the last target:
/// - a baseline set's other lines run toward the target farthest from the origin along them, so the
///   targets' order doesn't change what it reads, and a target before the origin is refused: its
///   members are lengths;
/// - an ordinate set's horizontal line runs right and its vertical line up ([`LineCoords::turned`]);
///   an aligned line, or one along a direction, runs from the origin toward the last target (toward
///   the farthest when the last is in line with the origin), so a saved set of either reads what it
///   read. A target before the origin reads negative (#15539), one in line with it 0, never -0.
///
/// The farthest is the target farthest from the origin either way, its value that distance.
pub fn from_origin(basis: &Plane, origin: Vec3, targets: &[Vec3], direction: LinearDirection, set: SetKind) -> Result<FromOrigin> {
    let Some(last) = targets.last() else { return Err(Invalid("a set has no targets")) };
    validate_plane(basis).map_err(|_| Invalid("a view's basis is finite and orthonormal"))?;
    let points = std::iter::once(&origin).chain(targets);
    require(points.copied().all(model_point), "a model point is finite and within 1e12 mm of the origin")?;
    let shown = |target: Vec3| {
        let d = target - origin;
        Vec2::new(d.dot(basis.x), d.dot(basis.y))
    };
    let axis = axis(direction, shown(*last))?;
    let line = match (set, direction) {
        (SetKind::Ordinate, LinearDirection::Horizontal | LinearDirection::Vertical) => LineCoords::turned(axis).unit,
        (_, LinearDirection::Aligned) => axis,
        (set, _) => {
            let along: Vec<f64> = targets.iter().map(|t| shown(*t).dot(axis)).collect();
            let far = along.iter().copied().fold(0.0, |a: f64, b| if b.abs() > a.abs() { b } else { a });
            require(far.abs() > EPS, "a set's targets all lie in line with its origin along the line")?;
            // An ordinate set along a direction keeps its last target on the positive side.
            let toward = along.last().copied().filter(|to_last| set == SetKind::Ordinate && to_last.abs() > EPS).unwrap_or(far);
            if toward < 0.0 { -axis } else { axis }
        }
    };
    let members = targets
        .iter()
        .map(|target| {
            let d = *target - origin;
            let value = shown(*target).dot(line);
            let value = match set {
                SetKind::Baseline => {
                    require(value >= -EPS, "a target lies before its origin along the line")?;
                    value.max(0.0)
                }
                // In line within noise is the origin's own place: 0, and never -0.
                SetKind::Ordinate if value.abs() <= EPS => 0.0,
                SetKind::Ordinate => value,
            };
            Ok(Measured { value, foreshortened: out_of_plane(basis, d) })
        })
        .collect::<Result<Vec<_>>>()?;
    let farthest = members.iter().map(|m| Measured { value: m.value.abs(), ..*m }).reduce(|a, b| if b.value > a.value { b } else { a });
    let farthest = farthest.ok_or(Invalid("a set has no targets"))?;
    require(farthest.value > 0.0, "a set's targets all lie in line with its origin along the line")?;
    Ok(FromOrigin { members, farthest })
}

/// The unit direction, on the view through `basis`, of the line a set of dimensions from `first` to
/// `last` (model points) measures along: `direction` as [`linear`] takes it, aligned being from
/// `first` to `last`, and turned to run the way `first` to `last` goes. One rule for a chain and a
/// set measured from one origin.
pub fn line_of(basis: &Plane, first: Vec3, last: Vec3, direction: LinearDirection) -> Result<Vec2> {
    let whole = segment(basis, first, last)?;
    let shown = Vec2::new(whole.dot(basis.x), whole.dot(basis.y));
    let line = axis(direction, shown)?;
    Ok(if shown.dot(line) < 0.0 { -line } else { line })
}

/// The unit direction `direction` measures along on a view, either way round: aligned being along
/// `shown`, the line from first to last as the view shows it.
pub fn axis(direction: LinearDirection, shown: Vec2) -> Result<Vec2> {
    match direction {
        LinearDirection::Horizontal => Ok(Vec2::new(1.0, 0.0)),
        LinearDirection::Vertical => Ok(Vec2::new(0.0, 1.0)),
        LinearDirection::Aligned => shown.normalized().ok_or(Invalid("the line's first and last points are one point in this view")),
        LinearDirection::Along(along) => along.normalized().ok_or(Invalid("the direction to measure along is zero or not finite")),
    }
}

/// The way from a cylinder's axis to its silhouette on one side, on the view through `basis` (the
/// other side's is the opposite way): square to the axis and to the view's normal. Seen any way but
/// along its axis, a cylinder shows as a strip as wide as its diameter, so the diameter between
/// its silhouettes reads true.
pub fn silhouette_side(basis: &Plane, axis: Vec3) -> Result<Vec3> {
    validate_plane(basis).map_err(|_| Invalid("a view's basis is finite and orthonormal"))?;
    let axis = unit_axis(axis)?;
    // A view along the axis makes this zero, which `normalized` refuses.
    basis.normal().cross(axis).normalized().ok_or(Invalid("the cylinder is seen end-on in this view: its rim is a circle"))
}

/// A cylinder as a measurement takes it (model): a point on its axis, its axis, and its radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cylinder {
    pub origin: Vec3,
    pub axis: Vec3,
    pub radius: f64,
}

/// A sphere as a measurement takes it (model): its centre and its radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sphere {
    pub center: Vec3,
    pub radius: f64,
}

impl Sphere {
    /// The point `angle` round the sphere's contour on the view through `basis`, from the view's
    /// horizontal and counter-clockwise as the view shows it. Any view shows a sphere as a circle as
    /// wide as its diameter: its contour, the great circle square to the view's normal, so its size
    /// reads true.
    pub fn contour_point(&self, basis: &Plane, angle: f64) -> Vec3 {
        self.center + (basis.x * angle.det_cos() + basis.y * angle.det_sin()) * self.radius
    }
}

/// A torus as a measurement takes it (model): the centre of its ring, its axis, the ring's radius
/// (`major`) and the tube's (`minor`). The round of a round part's edge is a piece of one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Torus {
    pub center: Vec3,
    pub axis: Vec3,
    pub major: f64,
    pub minor: f64,
}

impl Torus {
    /// The centres of the two circles the tube shows on a view through `basis` that is square to
    /// the torus's axis: where the view's plane through the axis cuts the ring, the first on the
    /// side `normal × axis` points to. Each is a circle of the tube's radius lying flat on the view,
    /// so the radius reads true there. A view that leans to the axis shows the tube as no circle.
    pub fn tube_centres(&self, basis: &Plane) -> Result<[Vec3; 2]> {
        use cad_geom::torus_view::NoTubeCircle;
        validate_plane(basis).map_err(|_| Invalid("a view's basis is finite and orthonormal"))?;
        cad_geom::torus_view::tube_centres(self.center, self.axis, self.major, basis.normal(), 1e-6).map_err(|why| match why {
            NoTubeCircle::Leans => Invalid("the rounded edge shows its radius only on a view square to its axis (a side view of the round part)"),
            NoTubeCircle::NoDirection => Invalid("the rounded edge's axis has no direction"),
        })
    }

    /// The point `angle` round the tube's circle about `centre` ([`Torus::tube_centres`]) on the
    /// view through `basis`, from the view's horizontal and counter-clockwise as the view shows it.
    pub fn tube_point(&self, centre: Vec3, basis: &Plane, angle: f64) -> Vec3 {
        cad_geom::torus_view::circle_point(centre, basis.x, basis.y, self.minor, angle)
    }
}

/// A cone as a measurement takes it (model): its apex, its axis (from the apex into the cone) and
/// its half-angle, between the axis and its sides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cone {
    pub apex: Vec3,
    pub axis: Vec3,
    pub half_angle: f64,
}

impl Cone {
    /// The ways from the apex along the cone's two silhouettes on the view through `basis`: the
    /// sides whose tangent planes hold the view's direction, at twice the half-angle to each other.
    /// Foreshortened (the flag) when the view's plane doesn't hold the axis, so the angle between
    /// them on paper isn't the cone's. Refused when the view looks along the axis or within the
    /// half-angle of it, where the cone shows its rim as a circle and has no silhouettes.
    pub fn silhouettes(&self, basis: &Plane) -> Result<([Vec3; 2], bool)> {
        validate_plane(basis).map_err(|_| Invalid("a view's basis is finite and orthonormal"))?;
        let open = self.half_angle > EPS && self.half_angle < std::f64::consts::FRAC_PI_2 - EPS;
        require(model_point(self.apex) && open, "a cone has its apex within 1e12 mm of the origin and a half-angle between 0 and 90°")?;
        let axis = self.axis.normalized().ok_or(Invalid("the cone's axis is zero or not finite"))?;
        let end_on = Invalid("the cone is seen end-on in this view: its rim is a circle");
        // The side at φ round the axis from `u` has the normal (u cos φ + v sin φ) cos h - axis sin h,
        // which is square to the view's normal n where s cos φ cos h = (n·axis) sin h.
        let along = basis.normal().dot(axis);
        let across = basis.normal() - axis * along;
        let u = across.normalized().ok_or_else(|| end_on.clone())?;
        let (sin, cos) = self.half_angle.det_sin_cos();
        let at = along * sin / (across.len() * cos);
        if at.abs() >= 1.0 - EPS {
            return Err(end_on);
        }
        let (v, off) = (axis.cross(u), at.det_acos());
        let side = |phi: f64| axis * cos + (u * phi.det_cos() + v * phi.det_sin()) * sin;
        Ok(([side(off), side(-off)], out_of_plane(basis, axis)))
    }
}

/// Which of a cylinder's two silhouettes on a view, by where another cylinder is there: the one
/// nearer to the other's axis, or the one farther from it. Named so, a dimension between two
/// cylinders keeps to the silhouettes it was given whichever way round the view shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SilhouetteSide {
    Near,
    Far,
}

/// The way across the view that names near and far for a cylinder whose silhouettes run `across`
/// (its [`silhouette_side`]) from its axis through `from`, beside another whose axis passes through
/// `to`: toward the other's axis. When the axes are one line on the view, as a turned part's steps
/// are, there is no way toward the other, so `across` itself names them: a near and a far
/// silhouette then lie on one side of the axis, two near or two far on opposite sides.
pub fn toward_axis(across: Vec3, from: Vec3, to: Vec3) -> Vec3 {
    cad_geom::vec_geom::toward(across, from, to)
}

/// The distance between silhouette `a_side` of cylinder `a` and silhouette `b_side` of cylinder
/// `b` as the view through `basis` shows them, along `direction` as [`linear`] takes it (aligned:
/// square to the silhouettes). The silhouettes must be parallel on the view; near and far are named
/// by [`toward_axis`], so on one axis they read the step between the radii, or across it their sum.
/// Also the ways from each axis to its silhouette, for where the dimension is drawn. Foreshortened
/// when the axes aren't parallel in the model or the silhouettes lie at different depths.
pub fn between_silhouettes(
    basis: &Plane,
    a: &Cylinder,
    a_side: SilhouetteSide,
    b: &Cylinder,
    b_side: SilhouetteSide,
    direction: LinearDirection,
) -> Result<(Measured, [Vec3; 2])> {
    let round = |c: &Cylinder| model_point(c.origin) && c.radius > EPS && c.radius <= MAX_NUMBER;
    require(round(a) && round(b), "a cylinder has a point on its axis within 1e12 mm of the origin, and a radius over 0")?;
    let (wa, wb) = (silhouette_side(basis, a.axis)?, silhouette_side(basis, b.axis)?);
    require(wa.cross(wb).len() <= PARALLEL, "the cylinders' silhouettes aren't parallel in this view")?;
    let toward = toward_axis(wa, a.origin, b.origin);
    let way = |side, toward: Vec3| if side == SilhouetteSide::Near { toward } else { -toward };
    let (a_way, b_way) = (way(a_side, toward), way(b_side, -toward));
    let (pa, pb) = (a.origin + a_way * a.radius, b.origin + b_way * b.radius);
    let across = (pb - pa).dot(toward);
    let runs_along = "the silhouettes run along the direction to measure: it never crosses from one to the other";
    let value = crossing(basis, toward, across, direction, runs_along)?;
    require(value > EPS, "the dimension would read 0: the silhouettes are one line in this view")?;
    // Parallel in the model, the silhouettes are as far apart as the view shows when the line square
    // to both lies in the view's plane.
    let (ua, ub) = (unit_axis(a.axis)?, unit_axis(b.axis)?);
    let square = (pb - pa) - ua * (pb - pa).dot(ua);
    let foreshortened = ua.cross(ub).len() > PARALLEL || out_of_plane(basis, square);
    Ok((Measured { value, foreshortened }, [a_way, b_way]))
}

/// The distance between flat faces `a` and `b` (each a point on it and its normal), which the view
/// through `basis` sees edge-on, along `direction` as [`linear`] takes it (aligned: square to them).
/// The faces must be parallel. The line square to both lies in the view's plane, so it reads as the
/// model has it.
pub fn between_faces(basis: &Plane, a: (Vec3, Vec3), b: (Vec3, Vec3), direction: LinearDirection) -> Result<Measured> {
    validate_plane(basis).map_err(|_| Invalid("a view's basis is finite and orthonormal"))?;
    require(model_point(a.0) && model_point(b.0), "a face has a point within 1e12 mm of the origin")?;
    let unit = |n: Vec3| n.normalized().ok_or(Invalid("a face's normal is zero or not finite"));
    let (na, nb) = (unit(a.1)?, unit(b.1)?);
    let edge_on = |n: Vec3| n.dot(basis.normal()).abs() <= PARALLEL;
    require(edge_on(na) && edge_on(nb), "a face isn't edge-on in this view")?;
    require(na.cross(nb).len() <= PARALLEL, "the faces aren't parallel")?;
    let gap = (b.0 - a.0).dot(na);
    let runs_along = "the faces run along the direction to measure: it never crosses from one to the other";
    let value = crossing(basis, na * gap.signum(), gap.abs(), direction, runs_along)?;
    require(value > EPS, "the dimension would read 0: the faces are one plane")?;
    Ok(Measured { value, foreshortened: false })
}

/// How far a line along `direction` (aligned: `toward`) runs between two parallel lines on the view,
/// `across` apart along `toward`, a unit vector square to them in the view's plane.
fn crossing(basis: &Plane, toward: Vec3, across: f64, direction: LinearDirection, runs_along: &'static str) -> Result<f64> {
    let along = match direction {
        LinearDirection::Aligned => return Ok(across.abs()),
        LinearDirection::Horizontal => Vec2::X,
        LinearDirection::Vertical => Vec2::Y,
        LinearDirection::Along(v) => v.normalized().ok_or(Invalid("the direction to measure along is zero or not finite"))?,
    };
    let slant = Vec2::new(toward.dot(basis.x), toward.dot(basis.y)).dot(along);
    require(slant.abs() > PARALLEL, runs_along)?;
    Ok((across / slant).abs())
}

/// The angle from the line `from` to `edge` (model points, from its first to its second) on the
/// view through `basis`, from 0 to π: each line goes the way its caller gives it (from the vertex
/// outwards), so the other side of the angle reads π minus it. A true reading is the angle
/// between the model lines, so it isn't given from the view's horizontal or vertical.
pub fn angle(basis: &Plane, edge: (Vec3, Vec3), from: AngleFrom, reading: Reading) -> Result<Measured> {
    let d = segment(basis, edge.0, edge.1)?;
    let (reference, model_line) = match from {
        AngleFrom::Horizontal => (basis.x, false),
        AngleFrom::Vertical => (basis.y, false),
        AngleFrom::ModelAxis(axis) => (axis.normalized().ok_or(Invalid("the model axis is zero or not finite"))?, true),
        AngleFrom::Edge(a, b) => (segment(basis, a, b)?, true),
    };
    let value = match reading {
        Reading::True if model_line => between(d, reference)?,
        Reading::True => return Err(Invalid("a true angle is between two model lines, not from the view's horizontal or vertical")),
        Reading::Projected => between(on_view(basis, d)?, on_view(basis, reference)?)?,
    };
    Ok(Measured { value, foreshortened: out_of_plane(basis, d) || (model_line && out_of_plane(basis, reference)) })
}

/// `b - a`, both finite model points within 1e12 mm of the origin, the segment not of zero length,
/// on a valid basis.
fn segment(basis: &Plane, a: Vec3, b: Vec3) -> Result<Vec3> {
    validate_plane(basis).map_err(|_| Invalid("a view's basis is finite and orthonormal"))?;
    require(model_point(a) && model_point(b), "a model point is finite and within 1e12 mm of the origin")?;
    let d = b - a;
    require(d.len() > EPS, "a segment or edge has no length")?;
    Ok(d)
}

/// A cylinder's axis as a unit vector: refused when it is zero or not finite.
fn unit_axis(axis: Vec3) -> Result<Vec3> {
    axis.normalized().ok_or(Invalid("the cylinder's axis is zero or not finite"))
}

/// A model point a measurement takes: finite, and within 1e12 mm of the origin.
fn model_point(p: Vec3) -> bool {
    p.is_finite() && [p.x, p.y, p.z].iter().all(|v| v.abs() <= MAX_NUMBER)
}

/// `d` as the view shows it, in its plane's coordinates: refused when the view sees it end-on.
fn on_view(basis: &Plane, d: Vec3) -> Result<Vec3> {
    let shown = Vec3::new(d.dot(basis.x), d.dot(basis.y), 0.0);
    require(shown.len() > PARALLEL * d.len(), "a line is seen end-on in this view: it has no direction there")?;
    Ok(shown)
}

/// The angle between `u` and `v`, from 0 to π: refused when they are parallel either way.
fn between(u: Vec3, v: Vec3) -> Result<f64> {
    let sine = u.cross(v).len();
    require(sine > PARALLEL * u.len() * v.len(), "the lines are parallel: there is no angle between them")?;
    Ok(sine.det_atan2(u.dot(v)))
}

/// Whether `d` leaves the view's plane: the sine of its angle to the plane is over [`PARALLEL`].
fn out_of_plane(basis: &Plane, d: Vec3) -> bool {
    d.dot(basis.normal()).abs() > PARALLEL * d.len()
}

#[cfg(test)]
#[path = "measure_tests.rs"]
mod tests;
