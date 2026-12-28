//! A curve in space swept along one direction, as the sheet a face is split along: the kernel's
//! [`solidcore::geom::curve_sweep`] on records' numbers. Ops converts; the kernel computes.

use solidcore::geom::curve_sweep as k;
use solidcore::geom::vector3d::Vec3;

pub use k::{inside, span_on_faces, Crossing, Lie, SweepRefusal, ALONG_FACE};

fn vec([x, y, z]: [f64; 3]) -> Vec3 {
    Vec3::new(x, y, z)
}

fn arr(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

/// A sample of a curve and the points of the faces nearest it, each with the face's normal there
/// ([`k::Sample`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sample {
    /// The point of the curve.
    pub at: [f64; 3],
    /// Each face's nearest point and its normal there.
    pub feet: Vec<([f64; 3], [f64; 3])>,
}

/// The unit direction to sweep a curve along: `given`, or the mean face normal at its samples
/// ([`k::sweep_direction`]).
///
/// # Errors
///
/// [`SweepRefusal`]: no foot on a face, no direction, or a direction along the face everywhere.
pub fn sweep_direction(
    samples: &[Sample],
    given: Option<[f64; 3]>,
) -> Result<[f64; 3], SweepRefusal> {
    k::sweep_direction(&kernel_samples(samples), given.map(vec)).map(arr)
}

fn kernel_samples(samples: &[Sample]) -> Vec<k::Sample> {
    samples
        .iter()
        .map(|s| k::Sample {
            at: vec(s.at),
            feet: s.feet.iter().map(|(p, n)| (vec(*p), vec(*n))).collect(),
        })
        .collect()
}

/// How a curve lies to the faces it splits under the unit sweep `dir` ([`k::lie`]); `None` where a
/// sample has no foot on them.
#[must_use]
pub fn lie(samples: &[Sample], dir: [f64; 3]) -> Option<Lie> {
    k::lie(&kernel_samples(samples), vec(dir))
}

/// The first of `points`, points of an edge a split made, that is off all of `curves`, polylines
/// within `chord` of curves that lie within `off` of the faces of a body of size `size`
/// ([`k::off_curves`]).
#[must_use]
pub fn off_curves(
    points: &[[f64; 3]],
    curves: &[Vec<[f64; 3]>],
    chord: f64,
    off: f64,
    size: f64,
) -> Option<[f64; 3]> {
    let points: Vec<Vec3> = points.iter().copied().map(vec).collect();
    let curves: Vec<Vec<Vec3>> = curves
        .iter()
        .map(|c| c.iter().copied().map(vec).collect())
        .collect();
    k::off_curves(&points, &curves, chord, off, size).map(arr)
}

/// A line swept along a direction: the plane strip through `origin` spanned by the unit `u`
/// (the sweep) and `v` (the line), `length` along `v` ([`k::Strip`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    /// The line's start.
    pub origin: [f64; 3],
    /// The unit sweep direction.
    pub u: [f64; 3],
    /// The line's unit direction.
    pub v: [f64; 3],
    /// The line's length.
    pub length: f64,
}

/// The line from `a` to `b` swept along the unit `dir` ([`k::line_strip`]); `None` for no length
/// or a line along `dir`.
#[must_use]
pub fn line_strip(a: [f64; 3], b: [f64; 3], dir: [f64; 3]) -> Option<Strip> {
    k::line_strip(vec(a), vec(b), vec(dir)).map(|s| Strip {
        origin: arr(s.origin),
        u: arr(s.u),
        v: arr(s.v),
        length: s.length,
    })
}

/// An arc about an axis along the sweep, swept: a cylinder strip ([`k::ArcStrip`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArcStrip {
    /// The arc's centre.
    pub origin: [f64; 3],
    /// Unit, from the centre to the arc's start.
    pub x: [f64; 3],
    /// Unit, the axis crossed with `x`.
    pub y: [f64; 3],
    /// The arc's radius.
    pub radius: f64,
    /// The arc's angles from `x` toward `y`, low then high.
    pub angles: [f64; 2],
    /// The curve's left, as the sweep sees it, is inside the cylinder.
    pub left_inside: bool,
}

/// The arc from `start` about `center` turning `angle` about `axis`, swept along the unit `dir`,
/// when its axis runs exactly along `dir` ([`k::arc_strip`]); any other axis is `None`.
#[must_use]
pub fn arc_strip(
    start: [f64; 3],
    center: [f64; 3],
    axis: [f64; 3],
    angle: f64,
    dir: [f64; 3],
) -> Option<ArcStrip> {
    k::arc_strip(vec(start), vec(center), vec(axis), angle, vec(dir)).map(|a| ArcStrip {
        origin: arr(a.origin),
        x: arr(a.x),
        y: arr(a.y),
        radius: a.radius,
        angles: a.angles,
        left_inside: a.left_inside,
    })
}

/// The arc from `start` about `center` turning `angle` about `axis` as homogeneous rational
/// quadratic pieces ([`k::arc_beziers`]).
#[must_use]
pub fn arc_beziers(
    start: [f64; 3],
    center: [f64; 3],
    axis: [f64; 3],
    angle: f64,
) -> Option<Vec<[[f64; 4]; 3]>> {
    k::arc_beziers(vec(start), vec(center), vec(axis), angle)
}

/// A homogeneous rational Bézier translated along the unit `dir` across a box: its two control
/// rows ([`k::extruded_rows`]).
#[must_use]
pub fn extruded_rows(
    ctrl: &[[f64; 4]],
    dir: [f64; 3],
    box_min: [f64; 3],
    box_max: [f64; 3],
) -> Option<[Vec<[f64; 4]>; 2]> {
    k::extruded_rows(ctrl, vec(dir), vec(box_min), vec(box_max))
}

/// [`extruded_rows`] no lower and no higher than the heights `span` from the curve
/// ([`k::extruded_rows_within`]).
#[must_use]
pub fn extruded_rows_within(
    ctrl: &[[f64; 4]],
    dir: [f64; 3],
    box_min: [f64; 3],
    box_max: [f64; 3],
    span: [f64; 2],
) -> Option<[Vec<[f64; 4]>; 2]> {
    k::extruded_rows_within(ctrl, vec(dir), vec(box_min), vec(box_max), span)
}

/// How a sweep leans to a face ([`k::slant`]).
#[must_use]
pub fn slant(normal: [f64; 3], dir: [f64; 3]) -> f64 {
    k::slant(vec(normal), vec(dir))
}

/// The heights of a sheet along its cylinder's own axis ([`k::span_on_axis`]).
#[must_use]
pub fn span_on_axis(x: [f64; 3], y: [f64; 3], dir: [f64; 3], span: [f64; 2]) -> [f64; 2] {
    k::span_on_axis(vec(x), vec(y), vec(dir), span)
}

/// Whether a point is past the ends of a curve's sheet ([`k::past_span`]).
#[must_use]
pub fn past_span(points: &[[f64; 3]], dir: [f64; 3], span: [f64; 2], p: [f64; 3]) -> bool {
    let points: Vec<Vec3> = points.iter().copied().map(vec).collect();
    k::past_span(&points, vec(dir), span, vec(p))
}

/// How far an open curve's end at `from` must run on to pass the box ([`k::reach_past`]).
#[must_use]
pub fn reach_past(box_min: [f64; 3], box_max: [f64; 3], from: [f64; 3]) -> f64 {
    k::reach_past(vec(box_min), vec(box_max), vec(from))
}

/// The point `far` on from `at` along `along` ([`k::run_on`]).
#[must_use]
pub fn run_on(at: [f64; 3], along: [f64; 3], far: f64) -> Option<[f64; 3]> {
    k::run_on(vec(at), vec(along), far).map(arr)
}

/// The point on from `at` along `along` that has run `far` square to the sweep `dir`
/// ([`k::run_on_across`]); `None` for a tangent along `dir`.
#[must_use]
pub fn run_on_across(at: [f64; 3], along: [f64; 3], dir: [f64; 3], far: f64) -> Option<[f64; 3]> {
    k::run_on_across(vec(at), vec(along), vec(dir), far).map(arr)
}

/// Whether a curve from `start` to `end` closes on itself ([`k::closes`]).
#[must_use]
pub fn closes(start: [f64; 3], end: [f64; 3]) -> bool {
    k::closes(vec(start), vec(end))
}

/// How a closed polyline turns about `dir`: positive counter-clockwise ([`k::turn_about`]).
#[must_use]
pub fn turn_about(points: &[[f64; 3]], dir: [f64; 3]) -> f64 {
    let points: Vec<Vec3> = points.iter().map(|p| vec(*p)).collect();
    k::turn_about(&points, vec(dir))
}

/// Which way a closed polyline turns about `dir`: `Some(true)` counter-clockwise, `None` where
/// that cannot be told, as where its view crosses itself or encloses nothing ([`k::loop_turn`]).
#[must_use]
pub fn loop_turn(points: &[[f64; 3]], dir: [f64; 3]) -> Option<bool> {
    let points: Vec<Vec3> = points.iter().map(|p| vec(*p)).collect();
    k::loop_turn(&points, vec(dir))
}
