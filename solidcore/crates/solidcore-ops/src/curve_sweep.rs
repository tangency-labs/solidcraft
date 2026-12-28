//! A curve in space swept along one direction, as the sheet a face is split along: the kernel's
//! [`solidcore::geom::curve_sweep`] on records' numbers. Ops converts; the kernel computes.

use solidcore::geom::curve_sweep as k;
use solidcore::geom::vector3d::Vec3;

pub use k::{span_on_faces, span_over_faces, Crossing, Lies, SweepRefusal, ALONG_FACE};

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

/// How the sample `s` lies to the nearest of its feet: how far, and whether over the face there
/// or only beside it ([`k::lies`]). `None` for a sample with no foot.
#[must_use]
pub fn lies(s: &Sample, on: f64) -> Option<Lies> {
    let samples = kernel_samples(std::slice::from_ref(s));
    samples.first().and_then(|s| k::lies(s, on))
}

/// Whether the faces turn back from the sweep along the unit direction `dir` somewhere on the
/// curve ([`k::turns_back`]).
#[must_use]
pub fn turns_back(samples: &[Sample], dir: [f64; 3]) -> bool {
    k::turns_back(&kernel_samples(samples), vec(dir))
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

/// The unit direction the run-on past a tangent `along` goes in across the sweep `dir`, and how
/// much it climbs along `dir` for each unit that way ([`k::way_across`]); `None` for a tangent
/// along `dir`.
#[must_use]
pub fn way_across(along: [f64; 3], dir: [f64; 3]) -> Option<([f64; 3], f64)> {
    k::way_across(vec(along), vec(dir)).map(|(way, climb)| (arr(way), climb))
}

/// How high along the sweep over a run-on that climbs `climb` for each unit on a place `far` on and
/// `up` from the curve's end lies ([`k::over_run_on`]).
#[must_use]
pub fn over_run_on(far_up: [f64; 2], climb: f64) -> f64 {
    k::over_run_on(far_up, climb)
}

/// How far on from `at` along `way`, and how high along the sweep `dir`, `p` lies
/// ([`k::on_and_up`]).
#[must_use]
pub fn on_and_up(at: [f64; 3], way: [f64; 3], dir: [f64; 3], p: [f64; 3]) -> [f64; 2] {
    k::on_and_up(vec(at), vec(way), vec(dir), vec(p))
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
