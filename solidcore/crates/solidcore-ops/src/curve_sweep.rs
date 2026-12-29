//! A curve in space swept along one direction, as the sheet a face is split along: the kernel's
//! [`solidcore::geom::curve_sweep`] on records' numbers. Ops converts; the kernel computes.

use solidcore::geom::curve_sweep as k;
use solidcore::geom::vector3d::Vec3;

use crate::{Body, Error, Order, Result};

pub use k::{span_on_faces, Crossing, SweepRefusal, ALONG_FACE};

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
) -> std::result::Result<[f64; 3], SweepRefusal> {
    let samples: Vec<k::Sample> = samples
        .iter()
        .map(|s| k::Sample {
            at: vec(s.at),
            feet: s.feet.iter().map(|(p, n)| (vec(*p), vec(*n))).collect(),
        })
        .collect();
    k::sweep_direction(&samples, given.map(vec)).map(arr)
}

/// A curve in space that split faces, as [`Body::stray_cuts`] looks at it.
#[derive(Clone, Debug, PartialEq)]
pub struct SplitCurve {
    /// Points along the curve, end to end.
    pub points: Vec<[f64; 3]>,
    /// The furthest a point of the curve is from the polyline through them.
    pub chord: f64,
    /// The unit direction it was swept along.
    pub along: [f64; 3],
}

/// An edge a split made, by its number in the result, and the faces of the body before it that
/// it runs across.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cut {
    /// The edge in the split body.
    pub edge: usize,
    /// The faces it was cut across, of the body that was split.
    pub faces: Vec<usize>,
}

/// A curve whose cut also runs where no curve is ([`k::Stray`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stray {
    /// Which curve.
    pub curve: usize,
    /// A point of the cut that is on no curve.
    pub at: [f64; 3],
    /// The curve is closed.
    pub closed: bool,
    /// One direction can't cut the face along the curve: the face turns away from it.
    pub turned: bool,
}

/// How many points inside each edge are looked at.
const EDGE_LOOKS: usize = 7;

impl Body {
    /// Which of `curves`, swept to split the faces `faces` of this body, also cut them where no
    /// curve is: `split` is the result and `cuts` the edges the split made. Each curve at most once,
    /// in their order, first where one direction can't cut the face along it ([`k::stray`]). It
    /// finds wrong cuts and does not prove the others right.
    ///
    /// # Errors
    /// [`Error::Argument`] for a curve with a number that is not finite, and stopped work. An edge the
    /// kernel can't read is passed over; where it can't say whether a curve's point is on a face,
    /// the point is taken not to be, and a face with no normal there not to turn away.
    pub fn stray_cuts(
        &self,
        order: &Order,
        faces: &[usize],
        curves: &[SplitCurve],
        split: (&Body, &Order),
        cuts: &[Cut],
    ) -> Result<Vec<Stray>> {
        let curves = curves
            .iter()
            .map(|c| self.laid(order, faces, c))
            .collect::<Result<Vec<_>>>()?;
        // The number each curve has among those that could be read.
        let (numbers, laid): (Vec<usize>, Vec<k::Laid>) = curves
            .into_iter()
            .enumerate()
            .filter_map(|(i, c)| Some((i, c?)))
            .unzip();
        let mut out: Vec<Stray> = Vec::new();
        for cut in cuts {
            let points = unless_stopped(split.0.edge_points(split.1, cut.edge, EDGE_LOOKS))?;
            let Some(points) = points else { continue };
            let points: Vec<Vec3> = points.into_iter().map(vec).collect();
            for s in k::stray(&points, &cut.faces, &laid) {
                let Some(curve) = numbers.get(s.curve).copied() else {
                    continue;
                };
                let found = Stray {
                    curve,
                    at: arr(s.at),
                    closed: s.closed,
                    turned: s.turned,
                };
                match out.iter_mut().find(|o| o.curve == curve) {
                    Some(o) if found.turned && !o.turned => *o = found,
                    Some(_) => {}
                    None => out.push(found),
                }
            }
        }
        // The last look runs outside the kernel, which polls the token.
        if crate::cancel::is_cancelled() {
            return Err(Error::Cancelled);
        }
        out.sort_by_key(|s| s.curve);
        Ok(out)
    }

    /// `curve` with the faces among `faces` each point along it is on.
    fn laid(&self, order: &Order, faces: &[usize], curve: &SplitCurve) -> Result<Option<k::Laid>> {
        let finite = |p: &[f64; 3]| p.iter().all(|x| x.is_finite());
        if !(curve.points.iter().all(finite) && finite(&curve.along) && curve.chord.is_finite()) {
            return Err(Error::Argument);
        }
        let points: Vec<Vec3> = curve.points.iter().copied().map(vec).collect();
        let (points, near) = k::laid(&points);
        // A curve with no extent lies nowhere.
        if near <= 0.0 {
            return Ok(None);
        }
        let at: Vec<[f64; 3]> = points.iter().copied().map(arr).collect();
        let feet = unless_stopped(self.points_on_faces(order, faces, &at, near))?;
        let feet: Vec<(usize, usize, [f64; 3])> = feet
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .flat_map(|(i, on)| on.into_iter().map(move |(f, at)| (i, f, at)))
            .collect();
        let asked: Vec<(usize, [f64; 3])> = feet.iter().map(|(_, f, at)| (*f, *at)).collect();
        let normals = unless_stopped(self.face_normals_at_points(order, &asked))?;
        let mut normals = normals.unwrap_or_default().into_iter();
        let mut on: Vec<(Vec3, Vec<k::Foot>)> = points.into_iter().map(|p| (p, vec![])).collect();
        for (i, face, at) in feet {
            let normal = normals.next().flatten().map(|n| vec(n.value));
            let at = vec(at);
            if let Some((_, feet)) = on.get_mut(i) {
                feet.push(k::Foot { face, at, normal });
            }
        }
        Ok(k::Laid::new(&on, vec(curve.along), curve.chord))
    }
}

/// What the kernel answered, `None` where it could not; stopped work is passed on.
fn unless_stopped<T>(answer: Result<T>) -> Result<Option<T>> {
    match answer {
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        other => Ok(other.ok()),
    }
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
