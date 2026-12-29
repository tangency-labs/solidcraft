//! A curve in space swept along one direction, as the sheet a face is split along (not
//! upstream): the direction to sweep it along (by default the mean normal of the faces at the
//! curve), and each piece of the curve as the exact surface its sweep is: a line a plane strip,
//! an arc about an axis along the sweep a cylinder strip, any other piece (an arc about another
//! axis in rational quadratic pieces of a quarter turn at most) its rational Bézier translated
//! along the sweep, a spline of degree one across it.
//!
//! Every surface here has its normal on the curve's left as the sweep sees it: the sweep
//! direction crossed with the curve's direction of travel. The caller turns them into record
//! surfaces and splits the faces with them.

use crate::geom::geom_utility::p1::segment_point_distance;
use crate::geom::vector3d::{Point3, Vec3};
use crate::math::det;
use crate::math::HALF_PI;

/// The sine of the smallest angle the sweep direction may make with a face's tangent plane at
/// the curve for the sweep to cut the face across (1°). At any angle above zero the swept sheet
/// does cross the face, but where the crossing lies is ill-conditioned: an error `e` in the
/// curve or the face, square to the face, moves the crossing by `e / sin(angle)` along the face.
/// The cutoff bounds that growth at `1 / sin 1° ≈ 57`; a shallower sweep at every sample of the
/// curve, down to exactly along the face where the sheet only touches it, is treated as running
/// along the face.
pub const ALONG_FACE: f64 = 0.017_452_406_437_283_512;

/// Why no sweep direction is found for a curve.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SweepRefusal {
    /// No sample of the curve has a foot on any face, and no direction is given.
    NoFace,
    /// The given direction is zero or not finite, or the face normals at the curve cancel out.
    NoDirection,
    /// The direction lies in the face's tangent plane, or within [`ALONG_FACE`] of it, at every
    /// sample of the curve: the sheet would touch the face, or cross it where the crossing moves
    /// more than 57 times any error, for the curve's whole length.
    AlongFace,
}

/// A sample of a curve and the points of the faces nearest it, each with the face's unit normal
/// there (any length is unitized).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sample {
    /// The point of the curve.
    pub at: Point3,
    /// Each face's nearest point and its normal there.
    pub feet: Vec<(Point3, Vec3)>,
}

/// The unit direction to sweep a curve along: `given` (unitized) or, with none, the mean of the
/// face normals at the curve's samples, each at the foot on the face nearest the sample. Refused
/// when no sample has a foot and no direction is given, when there is no direction (`given` zero or not finite, the normals
/// cancel out), or when the direction lies in the face's tangent plane, within [`ALONG_FACE`], at
/// every sample: the swept sheet would touch the face, or cross it so shallowly that where it
/// crosses is not reliable (see [`ALONG_FACE`]).
pub fn sweep_direction(samples: &[Sample], given: Option<Vec3>) -> Result<Vec3, SweepRefusal> {
    let normals: Vec<Vec3> = samples
        .iter()
        .filter_map(|s| {
            s.feet
                .iter()
                .filter(|(p, n)| {
                    p.x.is_finite() && p.y.is_finite() && p.z.is_finite() && n.length().is_finite()
                })
                .min_by(|a, b| s.at.distance(a.0).total_cmp(&s.at.distance(b.0)))
                .and_then(|(_, n)| n.unitize().ok())
        })
        .collect();
    if normals.is_empty() {
        // No face under the curve to measure against: a given direction stands as it is.
        return match given {
            Some(d) if finite(d) => d.unitize().map_err(|_| SweepRefusal::NoDirection),
            Some(_) => Err(SweepRefusal::NoDirection),
            None => Err(SweepRefusal::NoFace),
        };
    }
    let dir = match given {
        Some(d) if finite(d) => d.unitize().map_err(|_| SweepRefusal::NoDirection)?,
        Some(_) => return Err(SweepRefusal::NoDirection),
        None => normals
            .iter()
            .fold(Vec3::ZERO, |sum, n| sum + *n)
            .unitize()
            .map_err(|_| SweepRefusal::NoDirection)?,
    };
    if normals.iter().all(|n| dir.dot(*n).abs() < ALONG_FACE) {
        return Err(SweepRefusal::AlongFace);
    }
    Ok(dir)
}

/// How a curve lies to the faces it splits at one of its points: how far it is from them there,
/// and how far the line through it along the sweep runs to each place it meets them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Crossing {
    /// The distance from the point to the nearest point of the faces.
    pub off: f64,
    /// The cosine of the angle between the sweep and the face's normal there, whatever its sign.
    pub slant: f64,
    /// The distances to the faces ahead, along the sweep.
    pub ahead: Vec<f64>,
    /// The distances to the faces behind, against the sweep.
    pub behind: Vec<f64>,
}

/// The heights along the sweep, below and above the curve, that a sheet swept from a curve lying
/// on the faces may span to meet them along the curve alone: half way to the next place the sweep
/// meets them at any of `samples`, infinite on a side where it meets them nowhere else. `lies` is
/// how far from the faces a curve on them may be. `None` where the whole sweep is to be taken:
/// it meets the faces nowhere else, the curve is off them, the sweep runs along them within
/// [`ALONG_FACE`] at some sample, or the next place is too near the curve to be told from it.
#[must_use]
pub fn span_on_faces(samples: &[Crossing], lies: f64) -> Option<[f64; 2]> {
    let (mut behind, mut ahead, mut own) = (f64::INFINITY, f64::INFINITY, 0.0_f64);
    for s in samples {
        let on = s.off <= lies && s.slant >= ALONG_FACE;
        if !on {
            return None;
        }
        // The sweep's meeting with the face the curve is on: `off` away square to the face, so
        // `off / slant` along the sweep, twice that for the face's bend in between.
        let here = 2.0 * (s.off + 1e-3 * lies) / s.slant;
        own = own.max(here);
        let next = |hits: &[f64]| {
            hits.iter()
                .copied()
                .filter(|d| *d > here)
                .fold(f64::INFINITY, f64::min)
        };
        behind = behind.min(next(&s.behind));
        ahead = ahead.min(next(&s.ahead));
    }
    let nearest = 0.5 * behind.min(ahead);
    (nearest.is_finite() && nearest > 2.0 * own).then_some([-0.5 * behind, 0.5 * ahead])
}

/// The cosine of the angle between the sweep along `dir` and a face with the unit normal
/// `normal`, whatever its sign ([`Crossing::slant`]).
#[must_use]
pub fn slant(normal: Vec3, dir: Vec3) -> f64 {
    normal.dot(dir).abs()
}

fn finite(v: Vec3) -> bool {
    v.x.is_finite() && v.y.is_finite() && v.z.is_finite()
}

/// The share of a curve's extent it may lie off a face and still be taken as drawn on it.
const ON_FACE: f64 = 1e-3;

/// The share of a curve's extent within which a point is on its swept sheet.
const ON_SHEET: f64 = 1e-4;

/// The pieces [`laid`] has a curve's points in, at most this share of its extent long.
const PIECE: f64 = 1.0 / 64.0;

/// The largest distance of `points` from the first of them: at least half their extent, at most
/// all of it. 0 for none.
fn extent<'a>(points: impl IntoIterator<Item = &'a Point3>) -> f64 {
    let mut points = points.into_iter();
    let Some(first) = points.next() else {
        return 0.0;
    };
    points.map(|p| p.distance(*first)).fold(0.0, f64::max)
}

/// The polyline `points` with every segment cut into pieces short beside its extent, so that what
/// a long segment lies on is seen along it, and how far from a face a point of it may be to count
/// as on the face.
#[must_use]
pub fn laid(points: &[Point3]) -> (Vec<Point3>, f64) {
    let size = extent(points);
    let mut out: Vec<Point3> = points.first().copied().into_iter().collect();
    for w in points.windows(2) {
        let [a, b] = w else { continue };
        let pieces = (a.distance(*b) / (PIECE * size)).ceil().clamp(1.0, 128.0) as u32;
        out.extend((1..pieces).map(|i| *a + (*b - *a) * (f64::from(i) / f64::from(pieces))));
        out.push(*b);
    }
    (out, ON_FACE * size)
}

/// A face a curve's point lies on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Foot {
    /// Which face.
    pub face: usize,
    /// The face's point nearest the curve's.
    pub at: Point3,
    /// The face's normal there, where it has one.
    pub normal: Option<Vec3>,
}

/// A stretch of a curve between two points of its polyline.
#[derive(Clone, Copy, Debug)]
struct Piece {
    ends: [Point3; 2],
    /// Where the stretch is on the faces.
    on: Option<On>,
}

/// How a stretch of a curve lies on the faces.
#[derive(Clone, Copy, Debug)]
struct On {
    /// The furthest an end is from them.
    off: f64,
    /// The faces turn away from the sweep there: at an end the normal of every face it is on is
    /// within [`ALONG_FACE`] of square to the direction, or points against it.
    turned: bool,
}

/// A swept curve and how it lies on the faces it splits, to look over the cut it made
/// ([`stray`]).
#[derive(Clone, Debug)]
pub struct Laid {
    pieces: Vec<Piece>,
    along: Vec3,
    closed: bool,
    /// The faces some stretch of it is on.
    faces: Vec<usize>,
    /// The first point and the furthest another is from it.
    ball: (Point3, f64),
    /// The radius a face may have where it turns past the sweep.
    radius: f64,
    /// How far a point may be from the sheet and still be on it.
    slack: f64,
}

impl Laid {
    /// The curve through `points`, each with the faces it is on (none where it is off them), no
    /// point of the curve further than `chord` from its polyline, swept along the unit `along`.
    #[must_use]
    pub fn new(points: &[(Point3, Vec<Foot>)], along: Vec3, chord: f64) -> Option<Self> {
        let ((first, _), (last, _)) = (points.first()?, points.last()?);
        let on = |(p, feet): &(Point3, Vec<Foot>)| {
            let off = feet.iter().map(|f| f.at.distance(*p)).reduce(f64::min)?;
            let away = |n: Vec3| n.unitize().is_ok_and(|n| n.dot(along) < ALONG_FACE);
            Some(On {
                off,
                turned: feet.iter().all(|f| f.normal.is_some_and(away)),
            })
        };
        let mut faces = Vec::new();
        let mut pieces = Vec::with_capacity(points.len());
        for w in points.windows(2) {
            let [a, b] = w else { continue };
            let both = on(a).zip(on(b)).map(|(a, b)| On {
                off: a.off.max(b.off),
                turned: a.turned || b.turned,
            });
            if both.is_some() {
                let shared = |f: &&Foot| b.1.iter().any(|g| g.face == f.face);
                faces.extend(a.1.iter().filter(shared).map(|f| f.face));
            }
            pieces.push(Piece {
                ends: [a.0, b.0],
                on: both,
            });
        }
        faces.sort_unstable();
        faces.dedup();
        let size = extent(points.iter().map(|p| &p.0));
        let lying = points.iter().filter(|p| !p.1.is_empty()).map(|p| &p.0);
        Some(Self {
            pieces,
            along,
            closed: closes(*first, *last),
            faces,
            ball: (*first, size),
            radius: extent(lying),
            slack: chord + ON_SHEET * size,
        })
    }

    /// How far errors can move the cut along a stretch `off` from the faces. With the error
    /// `e = off + slack` it is up to `e / ALONG_FACE` where the sweep crosses a face at 1° or more
    /// (see [`ALONG_FACE`]). Where a face of radius `r` turns past the sweep, it falls away from
    /// it by `s² / 2r` over a distance `s`, so there the cut moves by up to `sqrt(2re)`; a face
    /// that turns that far along the curve has a radius of about the curve's extent on the faces
    /// at most, which is taken for `r`.
    fn reach(&self, off: f64) -> f64 {
        let e = off + self.slack;
        e / ALONG_FACE + (2.0 * self.radius * e).sqrt() + self.slack
    }

    /// Whether errors alone can put the cut along the curve at `p`.
    fn by(&self, p: Point3) -> bool {
        let off = self.pieces.iter().filter_map(|s| s.on);
        let most = self.reach(off.map(|on| on.off).fold(0.0, f64::max));
        p.distance(self.ball.0) <= self.ball.1 + most
            && self.pieces.iter().any(|s| {
                let [a, b] = s.ends;
                let reach = self.reach(s.on.map_or(0.0, |on| on.off));
                segment_point_distance(a, b, p).0 <= reach
            })
    }

    /// The stretches of the curve whose sweep passes `p`.
    fn sweeping(&self, p: Point3) -> impl Iterator<Item = &Piece> + '_ {
        let seen = move |q: Point3| q - self.along * q.dot(self.along);
        let p = seen(p);
        self.pieces.iter().filter(move |s| {
            let [a, b] = s.ends;
            segment_point_distance(seen(a), seen(b), p).0 <= self.slack
        })
    }
}

/// A cut that runs where its curve is not ([`stray`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stray {
    /// Which curve's sweep made it.
    pub curve: usize,
    /// A point of the cut that is on no curve.
    pub at: Point3,
    /// The curve is closed.
    pub closed: bool,
    /// The faces turn away from the sweep along the curve, and the cut is across one the curve is
    /// on: one direction can't cut that face along the curve.
    pub turned: bool,
}

/// Which of `curves` made a cut where no curve is. `cut` are points of an edge the split made
/// across `faces`.
///
/// A point counts where it is further from every curve than errors can move the cut along it
/// ([`Laid`]), and was swept there from a stretch of a curve that is on the faces. A stretch off the
/// faces is meant to be swept onto them, and an open curve is run on past its ends and through to
/// the far side, so for an open one a point counts only where the stretch it was swept from is
/// one where the face has turned away.
///
/// This finds a wrong cut by a point of it. That it finds none does not say the cut is right.
#[must_use]
pub fn stray(cut: &[Point3], faces: &[usize], curves: &[Laid]) -> Vec<Stray> {
    let far: Vec<Point3> = cut
        .iter()
        .copied()
        .filter(|p| finite(*p) && !curves.iter().any(|c| c.by(*p)))
        .collect();
    if far.is_empty() {
        return Vec::new();
    }
    let made = |c: &Laid| cut.iter().all(|p| c.sweeping(*p).next().is_some());
    let made: Vec<(usize, &Laid)> = curves
        .iter()
        .enumerate()
        .filter(|&(_, c)| made(c))
        .collect();
    let meant = |p: Point3| {
        let mut pieces = made.iter().flat_map(|(_, c)| c.sweeping(p));
        pieces.any(|s| s.on.is_none())
    };
    let far: Vec<Point3> = far.into_iter().filter(|p| !meant(*p)).collect();
    made.iter()
        .filter_map(|(curve, c)| {
            let from_turned =
                |p: &&Point3| c.sweeping(**p).any(|s| s.on.is_some_and(|on| on.turned));
            let across = faces.iter().any(|f| c.faces.contains(f));
            let at = if c.closed {
                far.first()
            } else {
                far.iter().filter(|_| across).find(from_turned)
            };
            Some(Stray {
                curve: *curve,
                at: *at?,
                closed: c.closed,
                turned: across && c.pieces.iter().any(|s| s.on.is_some_and(|on| on.turned)),
            })
        })
        .collect()
}

/// The heights `span` along the sweep `dir`, told along the axis of a cylinder whose reference
/// directions are `x` and `y`: the axis runs with the sweep or against it.
#[must_use]
pub fn span_on_axis(x: Vec3, y: Vec3, dir: Vec3, span: [f64; 2]) -> [f64; 2] {
    let [low, high] = span;
    if x.cross(y).dot(dir) >= 0.0 {
        [low, high]
    } else {
        [-high, -low]
    }
}

/// Whether `p` is below or above the sheet of the curve through `points` that spans the heights
/// `span` along the unit sweep direction `dir`: its height over the point of the curve nearest it
/// as seen along the sweep. `false` for a curve with no points.
#[must_use]
pub fn past_span(points: &[Vec3], dir: Vec3, span: [f64; 2], p: Vec3) -> bool {
    let [low, high] = span;
    let seen = |q: &Vec3| {
        let d = p - *q;
        let h = d.dot(dir);
        ((d - dir * h).length(), h)
    };
    points
        .iter()
        .map(seen)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .is_some_and(|(_, h)| h < low || h > high)
}

/// A line swept along a direction: the plane through `origin` (the line's start) spanned by `u`,
/// the unit sweep direction, and `v`, square to it, the line's direction with its part along `u`
/// taken out: the line runs `length` along `v` (and on along `u`, which the strip, unbounded
/// along `u`, holds). Its normal `u × v` is the line's left.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Strip {
    /// The line's start.
    pub origin: Point3,
    /// The unit sweep direction.
    pub u: Vec3,
    /// The line's unit direction.
    pub v: Vec3,
    /// The line's length.
    pub length: f64,
}

/// The line from `a` to `b` swept along the unit `dir`. `None` for a line of no length, one that
/// runs along `dir` (its sweep has no area), or numbers that are not finite.
#[must_use]
pub fn line_strip(a: Point3, b: Point3, dir: Vec3) -> Option<Strip> {
    let (whole, t) = (b - a).length_and_unit()?;
    if !(whole.is_finite() && a.x.is_finite() && a.y.is_finite() && a.z.is_finite())
        || t.cross(dir).length() <= 1e-9
    {
        return None;
    }
    // Square to the sweep: SMLib's plane holds square axes only.
    let (_, v) = (t - dir * t.dot(dir)).length_and_unit()?;
    let length = (b - a).dot(v);
    (length > 0.0 && length.is_finite()).then_some(Strip {
        origin: a,
        u: dir,
        v,
        length,
    })
}

/// An arc about an axis along the sweep, swept: the cylinder about the frame's origin (the arc's
/// centre), its axis `x × y`, of `radius`, over the angles `angles` from `x` toward `y` (the arc
/// from its start at angle 0). `left_inside` when the curve's left, as the sweep sees it, is
/// inside the cylinder (against its outward normal).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ArcStrip {
    /// The arc's centre.
    pub origin: Point3,
    /// Unit, from the centre to the arc's start.
    pub x: Vec3,
    /// Unit, the axis crossed with `x`.
    pub y: Vec3,
    /// The arc's radius.
    pub radius: f64,
    /// The arc's angles, low then high.
    pub angles: [f64; 2],
    /// The curve's left is inside the cylinder.
    pub left_inside: bool,
}

/// The arc from `start` about `center`, turning `angle` (right hand) about `axis`, swept along
/// the unit `dir`, when its axis runs exactly along `dir` (their cross product is zero): a
/// cylinder strip. `None` for an axis at any angle to `dir`, however small, an arc of no radius,
/// no turn or more than a turn; the caller then sweeps the arc's rational pieces along `dir`
/// ([`arc_beziers`], [`extruded_rows`]), which is exact at any angle. A cylinder about an axis
/// off `dir` by an angle `a` would drift `t · sin a` from the sheet at sweep distance `t`, so only
/// the exactly parallel axis gets one.
#[must_use]
pub fn arc_strip(
    start: Point3,
    center: Point3,
    axis: Vec3,
    angle: f64,
    dir: Vec3,
) -> Option<ArcStrip> {
    let k = axis.unitize().ok()?;
    let (radius, x) = (start - center).length_and_unit()?;
    if !(radius.is_finite()
        && angle.is_finite()
        && angle != 0.0
        && angle.abs() <= crate::math::TWO_PI + 1e-12)
    {
        return None;
    }
    // Exactly parallel only: a cylinder about a near-parallel axis is not the swept sheet.
    if k.cross(dir) != Vec3::ZERO {
        return None;
    }
    let y = k.cross(x);
    // The direction of travel is (k × x) turned on by the angle's sign; the left, `dir × travel`,
    // is `-x · (dir · k) · sign(angle)`: inside where that is positive.
    let left_inside = dir.dot(k) * angle.signum() > 0.0;
    let angles = if angle > 0.0 {
        [0.0, angle]
    } else {
        [angle, 0.0]
    };
    Some(ArcStrip {
        origin: center,
        x,
        y,
        radius,
        angles,
        left_inside,
    })
}

/// The arc from `start` about `center`, turning `angle` (right hand) about `axis`, as rational
/// quadratic Bézier pieces of a quarter turn at most, each its homogeneous control points
/// `[x·w, y·w, z·w, w]`: the ends on the arc with weight one, the middle point where the end
/// tangents meet with weight `cos(half the piece's turn)`. `None` for no radius, no turn, more
/// than a turn, an axis of no length or numbers that are not finite.
#[must_use]
pub fn arc_beziers(
    start: Point3,
    center: Point3,
    axis: Vec3,
    angle: f64,
) -> Option<Vec<[[f64; 4]; 3]>> {
    let k = axis.unitize().ok()?;
    let (radius, x) = (start - center).length_and_unit()?;
    if !(radius.is_finite()
        && angle.is_finite()
        && angle != 0.0
        && angle.abs() <= crate::math::TWO_PI + 1e-12)
    {
        return None;
    }
    // The arc's own frame: x to the start, y a quarter turn on about k.
    let y = k.cross(x);
    let at = |t: f64, r: f64| center + (x * det::cos(t) + y * det::sin(t)) * r;
    let pieces = (angle.abs() / HALF_PI - 1e-9).ceil().max(1.0);
    let h = angle / (2.0 * pieces);
    let w = det::cos(h);
    let weighted = |p: Point3, w: f64| [p.x * w, p.y * w, p.z * w, w];
    let mut out = Vec::new();
    let mut t0 = 0.0;
    while out.len() < pieces as usize {
        out.push([
            weighted(at(t0, radius), 1.0),
            weighted(at(t0 + h, radius / w), w),
            weighted(at(t0 + 2.0 * h, radius), 1.0),
        ]);
        t0 += 2.0 * h;
    }
    Some(out)
}

/// The rational Bézier over the homogeneous control points `ctrl` (`[x·w, y·w, z·w, w]`, weights
/// positive) translated along the unit `dir` across the box `box_min`..`box_max`: the control
/// rows of the surface of degree one across the sweep, the curve moved to the lowest and to the
/// highest height along `dir` at which some control point passes a corner of the box, so the
/// sheet passes the box every way. `None` for fewer than two control points, a weight that is
/// not positive, numbers that are not finite, or a curve that is a straight line along `dir`
/// (its sweep has no area).
#[must_use]
pub fn extruded_rows(
    ctrl: &[[f64; 4]],
    dir: Vec3,
    box_min: Point3,
    box_max: Point3,
) -> Option<[Vec<[f64; 4]>; 2]> {
    let all = [f64::NEG_INFINITY, f64::INFINITY];
    extruded_rows_within(ctrl, dir, box_min, box_max, all)
}

/// [`extruded_rows`] no lower and no higher than the two heights `span` from the curve along the
/// sweep, where the box reaches further. `None` too for a span that leaves no height.
#[must_use]
pub fn extruded_rows_within(
    ctrl: &[[f64; 4]],
    dir: Vec3,
    box_min: Point3,
    box_max: Point3,
    span: [f64; 2],
) -> Option<[Vec<[f64; 4]>; 2]> {
    if ctrl.len() < 2
        || ctrl
            .iter()
            .any(|q| q.iter().any(|x| !x.is_finite()) || q[3] <= 0.0)
    {
        return None;
    }
    let points: Vec<Point3> = ctrl
        .iter()
        .map(|q| Vec3::new(q[0] / q[3], q[1] / q[3], q[2] / q[3]))
        .collect();
    let first = *points.first()?;
    let size = points.iter().fold(0.0_f64, |m, p| m.max(p.distance(first)));
    if points
        .iter()
        .all(|p| (*p - first).cross(dir).length() <= 1e-9 * (1.0 + size))
    {
        return None;
    }
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for k in 0..8_u8 {
        let pick = |bit: u8, a: f64, b: f64| if k & bit == 0 { a } else { b };
        let corner = Vec3::new(
            pick(1, box_min.x, box_max.x),
            pick(2, box_min.y, box_max.y),
            pick(4, box_min.z, box_max.z),
        );
        for p in &points {
            let h = (corner - *p).dot(dir);
            (lo, hi) = (lo.min(h), hi.max(h));
        }
    }
    let [low, high] = span;
    (lo, hi) = (lo.max(low), hi.min(high));
    if !(lo.is_finite() && hi.is_finite() && lo < hi) {
        return None;
    }
    let row = |h: f64| -> Vec<[f64; 4]> {
        ctrl.iter()
            .zip(&points)
            .map(|(q, p)| {
                let m = *p + dir * h;
                [m.x * q[3], m.y * q[3], m.z * q[3], q[3]]
            })
            .collect()
    };
    Some([row(lo), row(hi)])
}

/// How far an open curve's end at `from` must run on in a straight line to pass the box
/// `box_min`..`box_max` from wherever it starts: the box's diagonal and the distance from `from`
/// to its centre.
#[must_use]
pub fn reach_past(box_min: Point3, box_max: Point3, from: Point3) -> f64 {
    (box_max - box_min).length() + from.distance((box_min + box_max) * 0.5)
}

/// The point `far` on from `at` along the unit direction `along` (backward for a negative
/// `far`): where an open curve's end, continued along its tangent, has passed the box.
#[must_use]
pub fn run_on(at: Point3, along: Vec3, far: f64) -> Option<Point3> {
    let t = along.unitize().ok()?;
    let p = at + t * far;
    (p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).then_some(p)
}

/// The point on from `at` along the direction `along` (backward for a negative `far`) that has
/// run `far` square to the sweep `dir`: where an open curve's end, continued along its tangent,
/// has passed the box in the swept sheet (which holds only the run across the sweep). A tangent
/// square to the sweep runs on `far` itself; a steeper one runs on `far / sin(angle to dir)`.
/// `None` for a tangent along `dir` (the sine within 1e-9), a zero vector or numbers that are not
/// finite.
#[must_use]
pub fn run_on_across(at: Point3, along: Vec3, dir: Vec3, far: f64) -> Option<Point3> {
    let t = along.unitize().ok()?;
    let across = t.cross(dir.unitize().ok()?).length();
    if across.is_nan() || across <= 1e-9 {
        return None;
    }
    run_on(at, t, far / across)
}

/// Whether a curve from `start` to `end` closes on itself: its ends within a billionth of its
/// size from the origin, as a sketch chain's.
#[must_use]
pub fn closes(start: Point3, end: Point3) -> bool {
    start.distance(end) <= 1e-9 * (1.0 + start.length())
}

/// How a closed polyline `points` turns about the unit `dir`: its area as seen along `dir`,
/// positive counter-clockwise (right hand about `dir`), where the left of the curve as the sweep
/// sees it is inside.
#[must_use]
pub fn turn_about(points: &[Point3], dir: Vec3) -> f64 {
    let Some(first) = points.first() else {
        return 0.0;
    };
    points
        .windows(2)
        .map(|w| match w {
            [a, b] => (*a - *first).cross(*b - *first).dot(dir),
            _ => 0.0,
        })
        .sum::<f64>()
        * 0.5
}

/// Most points of a closed polyline [`loop_turn`] checks for crossings (pairs of its edges).
const MAX_LOOP_POINTS: usize = 8192;

/// An edge of [`loop_turn`]'s view along the sweep: its two ends and its length.
type Edge = ([f64; 2], [f64; 2], f64);

/// Which way a closed polyline `points` (its last point on its first) turns about the unit `dir`,
/// as seen along `dir`: `Some(true)` counter-clockwise (the left of the curve as the sweep sees
/// it is inside), `Some(false)` clockwise. `None` where that cannot be told: the view crosses
/// itself (its lobes turn opposite ways, so no one side is inside for all of them), it encloses
/// no area (within a billionth of its size squared), it has more than [`MAX_LOOP_POINTS`]
/// points, or its numbers are not finite.
#[must_use]
pub fn loop_turn(points: &[Point3], dir: Vec3) -> Option<bool> {
    let k = dir.unitize().ok()?;
    if points.len() < 4 || points.len() > MAX_LOOP_POINTS {
        return None;
    }
    // Two axes square to the sweep: the view along it.
    let pick = if k.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    let (_, u) = (pick - k * pick.dot(k)).length_and_unit()?;
    let v = k.cross(u);
    let first = *points.first()?;
    let flat: Vec<[f64; 2]> = points
        .iter()
        .map(|p| [(*p - first).dot(u), (*p - first).dot(v)])
        .collect();
    if flat.iter().flatten().any(|x| !x.is_finite()) {
        return None;
    }
    let size = flat
        .iter()
        .fold(0.0_f64, |m, [x, y]| m.max(x.abs()).max(y.abs()));
    let area = turn_about(points, k);
    if !(area.is_finite() && area.abs() > 1e-9 * size * size) {
        return None;
    }
    // A crossing: two edges that are not neighbours, each with the other's ends strictly on its
    // two sides, or one with an end on the other (within a billionth of the size): where the
    // view passes through a vertex of itself. Neighbours share an end and the first edge meets
    // the last, so those pairs are skipped; a point repeated within a billionth of the size is
    // taken once, so the edge of no length it would make does not make its neighbours' shared
    // end a touch.
    let eps = 1e-9 * size * size;
    let tol = 1e-9 * size;
    let side = |a: [f64; 2], b: [f64; 2], p: [f64; 2]| {
        (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
    };
    let apart = |s: f64, t: f64| (s > eps && t < -eps) || (s < -eps && t > eps);
    // `p` within `tol` of the edge from `a` to `b` of length `l`: of its line, and between its
    // ends.
    let on = |(a, b, l): Edge, p: [f64; 2]| {
        let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
        let t = (p[0] - a[0]) * ex + (p[1] - a[1]) * ey;
        side(a, b, p).abs() <= tol * l && t >= -tol * l && t <= l * l + tol * l
    };
    let mut kept: Vec<[f64; 2]> = Vec::new();
    let near = |p: [f64; 2], q: [f64; 2]| {
        let (dx, dy) = (p[0] - q[0], p[1] - q[1]);
        dx * dx + dy * dy <= tol * tol
    };
    for p in &flat {
        match kept.last() {
            Some(q) if near(*p, *q) => {}
            _ => kept.push(*p),
        }
    }
    // Each edge with its length, found once rather than for every pair.
    let edges: Vec<Edge> = kept
        .windows(2)
        .filter_map(|w| match w {
            [a, b] => {
                let (ex, ey) = (b[0] - a[0], b[1] - a[1]);
                Some((*a, *b, (ex * ex + ey * ey).sqrt()))
            }
            _ => None,
        })
        .collect();
    let last = edges.len().saturating_sub(1);
    for (i, &e @ (a, b, _)) in edges.iter().enumerate() {
        for (j, &f @ (c, d, _)) in edges.iter().enumerate().skip(i + 2) {
            if i == 0 && j == last {
                continue;
            }
            let through =
                apart(side(a, b, c), side(a, b, d)) && apart(side(c, d, a), side(c, d, b));
            let touch = on(e, c) || on(e, d) || on(f, a) || on(f, b);
            if through || touch {
                return None;
            }
        }
    }
    Some(area > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::math::{PI, TWO_PI};

    fn sample(at: Point3, feet: &[(Point3, Vec3)]) -> Sample {
        Sample {
            at,
            feet: feet.to_vec(),
        }
    }

    #[test]
    fn the_direction_is_the_mean_normal_at_the_nearest_feet() {
        // On a cylinder of radius 29 about y at z = -21: normals tilt ±θ about y either side.
        let n = |x: f64| Vec3::new(x / 29.0, 0.0, (29.0_f64 * 29.0 - x * x).sqrt() / 29.0);
        let s: Vec<Sample> = [-20.0, 0.0, 20.0]
            .iter()
            .map(|x| sample(Vec3::new(*x, 0.0, 0.0), &[(Vec3::new(*x, 0.0, 0.0), n(*x))]))
            .collect();
        let d = sweep_direction(&s, None).unwrap();
        assert!((d - Vec3::Z).length() < 1e-15, "{d:?}");
        // Of two faces, the nearer foot decides.
        let two = [sample(
            Vec3::ZERO,
            &[
                (Vec3::new(0.0, 0.0, 5.0), Vec3::X),
                (Vec3::new(0.0, 0.0, 1.0), Vec3::Y * 3.0),
            ],
        )];
        assert_eq!(sweep_direction(&two, None).unwrap(), Vec3::Y);
        // A given direction is unitized.
        assert_eq!(
            sweep_direction(&s, Some(Vec3::new(0.0, 0.0, -4.0))).unwrap(),
            -Vec3::Z
        );
    }

    #[test]
    fn a_sweep_along_the_face_everywhere_is_refused() {
        let flat: Vec<Sample> = (0..5)
            .map(|i| {
                sample(
                    Vec3::new(f64::from(i), 0.0, 0.0),
                    &[(Vec3::new(f64::from(i), 0.0, 0.0), Vec3::Z)],
                )
            })
            .collect();
        assert_eq!(
            sweep_direction(&flat, Some(Vec3::Y)),
            Err(SweepRefusal::AlongFace)
        );
        // Tilted half a degree off the face still runs along it; two degrees cuts across.
        let tilt =
            |deg: f64| Vec3::new(0.0, det::cos(deg.to_radians()), det::sin(deg.to_radians()));
        assert_eq!(
            sweep_direction(&flat, Some(tilt(0.5))),
            Err(SweepRefusal::AlongFace)
        );
        assert!(sweep_direction(&flat, Some(tilt(2.0))).is_ok());
        assert_eq!(
            sweep_direction(&flat, Some(Vec3::ZERO)),
            Err(SweepRefusal::NoDirection)
        );
        assert_eq!(
            sweep_direction(&flat, Some(Vec3::new(f64::NAN, 0.0, 1.0))),
            Err(SweepRefusal::NoDirection)
        );
        assert_eq!(
            sweep_direction(&[sample(Vec3::ZERO, &[])], None),
            Err(SweepRefusal::NoFace)
        );
        // With no face under the curve a given direction stands.
        assert_eq!(
            sweep_direction(&[sample(Vec3::ZERO, &[])], Some(Vec3::Y * 2.0)),
            Ok(Vec3::Y)
        );
        // Normals that cancel out give no direction.
        let both = [
            sample(Vec3::ZERO, &[(Vec3::ZERO, Vec3::Z)]),
            sample(Vec3::X, &[(Vec3::X, -Vec3::Z)]),
        ];
        assert_eq!(sweep_direction(&both, None), Err(SweepRefusal::NoDirection));
    }

    #[test]
    fn the_cutoff_is_where_a_crossing_moves_57_times_an_error() {
        // 1 / sin 1° = 57.30: an error e square to the face moves the crossing by e / sin(angle).
        assert!((1.0 / ALONG_FACE - 57.298_688_498_550_18).abs() < 1e-9);
        assert!((ALONG_FACE - det::sin(1.0_f64.to_radians())).abs() < 1e-17);
        let flat = [sample(Vec3::ZERO, &[(Vec3::ZERO, Vec3::Z)])];
        let tilt =
            |deg: f64| Vec3::new(0.0, det::cos(deg.to_radians()), det::sin(deg.to_radians()));
        assert_eq!(
            sweep_direction(&flat, Some(tilt(0.99))),
            Err(SweepRefusal::AlongFace)
        );
        assert!(sweep_direction(&flat, Some(tilt(1.01))).is_ok());
    }

    #[test]
    fn a_line_sweeps_to_a_plane_strip_on_its_left() {
        let s = line_strip(Vec3::new(1.0, 2.0, 0.0), Vec3::new(1.0, 12.0, 0.0), Vec3::Z).unwrap();
        assert_eq!(
            (s.origin, s.u, s.v, s.length),
            (Vec3::new(1.0, 2.0, 0.0), Vec3::Z, Vec3::Y, 10.0)
        );
        // u × v = z × y = -x: the left of a line running +y, seen from +z.
        assert_eq!(s.u.cross(s.v), -Vec3::X);
        // A line slanting along the sweep: v square to it, the line's run across the sweep.
        let slant = line_strip(Vec3::ZERO, Vec3::new(10.0, 0.0, 10.0), Vec3::Z).unwrap();
        assert_eq!((slant.v, slant.length), (Vec3::X, 10.0));
        assert!(line_strip(Vec3::ZERO, Vec3::Z * 3.0, Vec3::Z).is_none());
        assert!(line_strip(Vec3::ZERO, Vec3::ZERO, Vec3::Z).is_none());
    }

    #[test]
    fn an_arc_about_the_sweep_is_a_cylinder_strip() {
        // A quarter turn of radius 5 about +z from (5, 0, 0).
        let a = arc_strip(
            Vec3::new(5.0, 0.0, 2.0),
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::Z,
            HALF_PI,
            Vec3::Z,
        )
        .unwrap();
        assert_eq!(
            (a.x, a.y, a.radius, a.angles),
            (Vec3::X, Vec3::Y, 5.0, [0.0, HALF_PI])
        );
        assert!(
            a.left_inside,
            "counter-clockwise seen from the sweep: the left is inside"
        );
        assert!(
            !arc_strip(
                Vec3::new(5.0, 0.0, 2.0),
                Vec3::new(0.0, 0.0, 2.0),
                Vec3::Z,
                HALF_PI,
                -Vec3::Z
            )
            .unwrap()
            .left_inside
        );
        assert!(
            !arc_strip(
                Vec3::new(5.0, 0.0, 2.0),
                Vec3::new(0.0, 0.0, 2.0),
                Vec3::Z,
                -HALF_PI,
                Vec3::Z
            )
            .unwrap()
            .left_inside
        );
        assert!(arc_strip(
            Vec3::new(5.0, 0.0, 2.0),
            Vec3::new(0.0, 0.0, 2.0),
            Vec3::Z,
            HALF_PI,
            Vec3::X
        )
        .is_none());
        assert!(arc_strip(Vec3::ZERO, Vec3::ZERO, Vec3::Z, HALF_PI, Vec3::Z).is_none());
    }

    #[test]
    fn only_an_exactly_parallel_axis_gets_a_cylinder() {
        let (start, center) = (Vec3::new(5.0, 0.0, 2.0), Vec3::new(0.0, 0.0, 2.0));
        // Exactly along the sweep, at any length or either way: the exact cylinder.
        for axis in [Vec3::Z * 3.0, -Vec3::Z] {
            let a = arc_strip(start, center, axis, HALF_PI, Vec3::Z).unwrap();
            assert_eq!((a.origin, a.radius), (center, 5.0));
        }
        // An axis 1e-12 off the sweep: a cylinder about it would drift 1e-12 · t from the sheet at
        // sweep distance t, so none is given and the arc's rational pieces are translated along
        // the sweep itself, every control point moving exactly along z.
        let tilted = Vec3::new(1e-12, 0.0, 1.0);
        assert!(arc_strip(start, center, tilted, HALF_PI, Vec3::Z).is_none());
        let pieces = arc_beziers(start, center, tilted, HALF_PI).unwrap();
        assert_eq!(pieces.len(), 1);
        // The piece is the parallel case's quarter circle (radius 5 about (0, 0, 2), from
        // (5, 0, 2) to (0, 5, 2)) to within the tilt times the radius.
        let point = |q: [f64; 4]| Vec3::new(q[0] / q[3], q[1] / q[3], q[2] / q[3]);
        assert!(point(pieces[0][0]).distance(start) < 1e-12);
        assert!(point(pieces[0][2]).distance(Vec3::new(0.0, 5.0, 2.0)) < 1e-10);
        let [lo, hi] = extruded_rows(
            &pieces[0],
            Vec3::Z,
            Vec3::new(-1.0, -1.0, -100.0),
            Vec3::new(6.0, 6.0, 100.0),
        )
        .unwrap();
        for ((l, h), q) in lo.iter().zip(&hi).zip(&pieces[0]) {
            // The sheet's section is the arc itself: x, y and the weight of each control point
            // are the piece's (to rounding of the divide and multiply by the weight).
            let (pl, pq) = (point(*l), point(*q));
            assert!((pl.x - pq.x).abs() < 1e-12 && (pl.y - pq.y).abs() < 1e-12);
            assert_eq!(l[3], q[3]);
            assert_eq!(
                (l[0], l[1], l[3]),
                (h[0], h[1], h[3]),
                "moved off the sweep"
            );
            assert!(h[2] / h[3] - l[2] / l[3] >= 200.0, "spans the box along z");
        }
    }

    #[test]
    fn an_arc_is_quarter_turn_rational_quadratics_on_its_circle() {
        let (c, r) = (Vec3::new(1.0, 2.0, 3.0), 4.0);
        let k = Vec3::new(0.0, 1.0, 1.0);
        let start = c + Vec3::X * r;
        let pieces = arc_beziers(start, c, k, 1.5 * PI).unwrap();
        assert_eq!(pieces.len(), 3);
        let point = |p: &[[f64; 4]; 3], t: f64| {
            let b = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t), t * t];
            let h = (0..4)
                .map(|i| p.iter().zip(&b).map(|(q, b)| q[i] * b).sum::<f64>())
                .collect::<Vec<_>>();
            Vec3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3])
        };
        let ku = k.unitize().unwrap();
        for p in &pieces {
            for t in [0.0, 0.3, 0.5, 0.9, 1.0] {
                let q = point(p, t);
                assert!((q.distance(c) - r).abs() < 1e-12, "off the circle at {t}");
                assert!((q - c).dot(ku).abs() < 1e-12, "off the arc's plane");
            }
        }
        // Ends: the start, then three quarter turns on about k (right hand).
        let end = point(pieces.last().unwrap(), 1.0);
        let want = c + (Vec3::X * det::cos(1.5 * PI) + ku.cross(Vec3::X) * det::sin(1.5 * PI)) * r;
        assert!(end.distance(want) < 1e-12);
        assert!(point(&pieces[0], 0.0).distance(start) < 1e-12);
        assert!(arc_beziers(start, c, k, TWO_PI + 0.1).is_none());
        assert!(arc_beziers(start, c, k, 0.0).is_none());
    }

    #[test]
    fn a_span_bounds_the_extruded_rows_where_the_box_reaches_further() {
        let ctrl = [[0.0, 0.0, 1.0, 1.0], [10.0, 0.0, 2.0, 1.0]];
        let (min, max) = (Vec3::new(-1.0, -1.0, -50.0), Vec3::new(11.0, 1.0, 50.0));
        let within = |span| extruded_rows_within(&ctrl, Vec3::Z, min, max, span);
        // Each control point 3 below and 4 above itself, the slant of the line kept.
        let [lo, hi] = within([-3.0, 4.0]).unwrap();
        assert_eq!(lo, vec![[0.0, 0.0, -2.0, 1.0], [10.0, 0.0, -1.0, 1.0]]);
        assert_eq!(hi, vec![[0.0, 0.0, 5.0, 1.0], [10.0, 0.0, 6.0, 1.0]]);
        // Open above: the box's top, 50 - 1 over the lowest point.
        let [lo, hi] = within([-3.0, f64::INFINITY]).unwrap();
        assert_eq!((lo[0][2], hi[0][2]), (-2.0, 50.0));
        assert!(within([4.0, 4.0]).is_none());
    }

    #[test]
    fn a_curve_on_the_faces_spans_half_way_to_where_its_sweep_meets_them_again() {
        // On the front of a cylinder of radius 40, swept square to its axis: at 0 and 15 across,
        // the far side is 2 sqrt(40² - x²) behind and nothing is ahead.
        let at = |x: f64| Crossing {
            off: 0.0,
            slant: (1600.0 - x * x).sqrt() / 40.0,
            ahead: vec![],
            behind: vec![0.0, 2.0 * (1600.0 - x * x).sqrt()],
        };
        let far = (1600.0_f64 - 225.0).sqrt();
        let span = span_on_faces(&[at(0.0), at(15.0)], 0.01).unwrap();
        assert_eq!(span, [-far, f64::INFINITY]);
        // Nothing else met, off the faces, along them, or the next place too near: no span.
        let only = |c: Crossing| span_on_faces(&[c], 0.01);
        assert_eq!(
            only(Crossing {
                behind: vec![0.0],
                ..at(0.0)
            }),
            None
        );
        assert_eq!(
            only(Crossing {
                off: 0.02,
                ..at(0.0)
            }),
            None
        );
        assert_eq!(
            only(Crossing {
                slant: 0.01,
                ..at(0.0)
            }),
            None
        );
        assert_eq!(
            only(Crossing {
                off: 0.01,
                behind: vec![0.05],
                ..at(0.0)
            }),
            None
        );
        assert_eq!(span_on_faces(&[], 0.01), None);
    }

    #[test]
    fn a_span_runs_along_the_cylinders_axis_and_ends_the_sheet() {
        let span = [-3.0, 4.0];
        assert_eq!(span_on_axis(Vec3::X, Vec3::Y, Vec3::Z, span), span);
        // The axis against the sweep: the same heights told from the other end.
        assert_eq!(span_on_axis(Vec3::Y, Vec3::X, Vec3::Z, span), [-4.0, 3.0]);
        assert_eq!(slant(Vec3::Z, Vec3::new(0.0, 0.6, -0.8)), 0.8);
        // Heights are over the curve's nearest point: 10 up at x = 0, 20 up at x = 5.
        let curve = [Vec3::new(0.0, 0.0, 10.0), Vec3::new(5.0, 0.0, 20.0)];
        let past = |x: f64, z: f64| past_span(&curve, Vec3::Z, span, Vec3::new(x, 0.0, z));
        assert!(!past(1.0, 13.0) && past(1.0, 15.0) && past(1.0, 6.0));
        assert!(!past(4.0, 23.0) && past(4.0, 13.0));
        assert!(!past_span(&[], Vec3::Z, span, Vec3::X));
    }

    #[test]
    fn a_bezier_extrudes_past_the_box() {
        let ctrl = [
            [0.0, 0.0, 0.0, 1.0],
            [5.0, 10.0, 0.0, 1.0],
            [10.0, 0.0, 0.0, 1.0],
        ];
        let [lo, hi] = extruded_rows(
            &ctrl,
            Vec3::Z,
            Vec3::new(-1.0, -1.0, -3.0),
            Vec3::new(11.0, 11.0, 7.0),
        )
        .unwrap();
        assert_eq!(
            lo,
            vec![
                [0.0, 0.0, -3.0, 1.0],
                [5.0, 10.0, -3.0, 1.0],
                [10.0, 0.0, -3.0, 1.0]
            ]
        );
        assert_eq!(
            hi,
            vec![
                [0.0, 0.0, 7.0, 1.0],
                [5.0, 10.0, 7.0, 1.0],
                [10.0, 0.0, 7.0, 1.0]
            ]
        );
        // Weights stay with their points.
        let rational = [
            [0.0, 0.0, 0.0, 1.0],
            [2.5, 0.0, 0.0, 0.5],
            [10.0, 0.0, 0.0, 1.0],
        ];
        let [lo, _] = extruded_rows(
            &rational,
            Vec3::Y,
            Vec3::new(0.0, -2.0, 0.0),
            Vec3::new(10.0, 2.0, 0.0),
        )
        .unwrap();
        assert_eq!(lo[1], [2.5, -1.0, 0.0, 0.5]);
        // A straight curve along the sweep has no sheet.
        assert!(extruded_rows(
            &[[0.0, 0.0, 0.0, 1.0], [0.0, 0.0, 4.0, 1.0]],
            Vec3::Z,
            Vec3::ZERO,
            Vec3::Z
        )
        .is_none());
        assert!(extruded_rows(
            &[[0.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 1.0]],
            Vec3::Z,
            Vec3::ZERO,
            Vec3::Z
        )
        .is_none());
    }

    #[test]
    fn ends_closes_and_turns() {
        assert_eq!(
            reach_past(
                Vec3::ZERO,
                Vec3::new(3.0, 4.0, 0.0),
                Vec3::new(1.5, 2.0, 0.0)
            ),
            5.0
        );
        assert_eq!(
            run_on(Vec3::X, Vec3::Y * 2.0, -3.0),
            Some(Vec3::new(1.0, -3.0, 0.0))
        );
        // Square to the sweep: `far` itself. At 45° to it: far / sin 45° = 2√2 along (1, 0, 1)/√2,
        // which is 2 across. Along the sweep: none.
        assert_eq!(
            run_on_across(Vec3::X, Vec3::Y * 2.0, Vec3::Z, -3.0),
            Some(Vec3::new(1.0, -3.0, 0.0))
        );
        let slant = run_on_across(Vec3::ZERO, Vec3::new(1.0, 0.0, 1.0), Vec3::Z, 2.0).unwrap();
        assert!(
            slant.distance(Vec3::new(2.0, 0.0, 2.0)) < 1e-12,
            "{slant:?}"
        );
        assert_eq!(
            run_on_across(Vec3::ZERO, Vec3::Z, -Vec3::Z * 3.0, 2.0),
            None
        );
        assert!(closes(Vec3::X, Vec3::X) && !closes(Vec3::X, Vec3::Y));
        let square = [
            Vec3::ZERO,
            Vec3::X,
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::Y,
            Vec3::ZERO,
        ];
        assert_eq!(turn_about(&square, Vec3::Z), 1.0);
        assert_eq!(turn_about(&square, -Vec3::Z), -1.0);
    }

    #[test]
    fn a_loop_turns_one_way_unless_it_crosses_itself_or_has_no_area() {
        let square = [
            Vec3::ZERO,
            Vec3::X,
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::Y,
            Vec3::ZERO,
        ];
        assert_eq!(loop_turn(&square, Vec3::Z), Some(true));
        assert_eq!(loop_turn(&square, -Vec3::Z), Some(false));
        let reversed: Vec<Vec3> = square.iter().rev().copied().collect();
        assert_eq!(loop_turn(&reversed, Vec3::Z), Some(false));
        // A circle of radius 0.005 in 8 points either way round.
        let circle = |sign: f64| -> Vec<Vec3> {
            (0..=8)
                .map(|i| {
                    let t = sign * TWO_PI * f64::from(i) / 8.0;
                    Vec3::new(0.005 * det::cos(t), 0.005 * det::sin(t), 0.0)
                })
                .collect()
        };
        assert_eq!(loop_turn(&circle(1.0), Vec3::Z), Some(true));
        assert_eq!(loop_turn(&circle(-1.0), Vec3::Z), Some(false));
        // A chord there and back encloses nothing: not told, not clockwise.
        let chord = [Vec3::ZERO, Vec3::X * 0.01, Vec3::ZERO];
        assert_eq!(loop_turn(&chord, Vec3::Z), None);
        // (0,0,0), (4,4,0), (0,4,2), (4,0,2) seen along +z: a bow tie whose lobes enclose +8 and
        // -8 (the total turn is 0); either way, its lobes turn opposite ways.
        let bow = [
            Vec3::ZERO,
            Vec3::new(4.0, 4.0, 0.0),
            Vec3::new(0.0, 4.0, 2.0),
            Vec3::new(4.0, 0.0, 2.0),
            Vec3::ZERO,
        ];
        assert_eq!(turn_about(&bow, Vec3::Z), 0.0);
        assert_eq!(loop_turn(&bow, Vec3::Z), None);
        // Lobes of unequal size, (0,0), (4,4), (0,4), (6,0): the total turn (16 − 24) / 2 = -4
        // favours one lobe, and the view still crosses itself.
        let uneven = [
            Vec3::ZERO,
            Vec3::new(4.0, 4.0, 0.0),
            Vec3::new(0.0, 4.0, 0.0),
            Vec3::new(6.0, 0.0, 0.0),
            Vec3::ZERO,
        ];
        assert_eq!(turn_about(&uneven, Vec3::Z), -4.0);
        assert_eq!(loop_turn(&uneven, Vec3::Z), None);
        // The same lobes with the crossing at a vertex, (2.4, 2.4) on the diagonal, which the
        // edge from (0, 4) to (6, 0) passes through: still a crossing.
        let through_vertex = [
            Vec3::ZERO,
            Vec3::new(2.4, 2.4, 0.0),
            Vec3::new(4.0, 4.0, 0.0),
            Vec3::new(0.0, 4.0, 0.0),
            Vec3::new(6.0, 0.0, 0.0),
            Vec3::ZERO,
        ];
        assert_eq!(loop_turn(&through_vertex, Vec3::Z), None);
        // A repeated point is no touch: the square with a corner sampled twice still turns.
        let doubled = [
            Vec3::ZERO,
            Vec3::X,
            Vec3::X,
            Vec3::new(1.0, 1.0, 0.0),
            Vec3::Y,
            Vec3::ZERO,
        ];
        assert_eq!(loop_turn(&doubled, Vec3::Z), Some(true));
        assert_eq!(loop_turn(&square, Vec3::ZERO), None);
    }

    /// Points on a wall of radius 20 about z, `degrees` round it at height `z`, on face 0.
    fn on_wall(points: &[(f64, f64)]) -> Vec<(Point3, Vec<Foot>)> {
        points
            .iter()
            .map(|(degrees, z)| {
                let (s, c) = det::sin_cos(degrees.to_radians());
                let at = Vec3::new(20.0 * c, 20.0 * s, *z);
                let normal = Some(Vec3::new(c, s, 0.0));
                (
                    at,
                    vec![Foot {
                        face: 0,
                        at,
                        normal,
                    }],
                )
            })
            .collect()
    }

    /// The ellipse `half` degrees round to each side of +x and 12 up and down, in 1° steps or less.
    fn wall_loop(half: f64) -> Vec<(Point3, Vec<Foot>)> {
        let points: Vec<(f64, f64)> = (0..=720)
            .map(|i| {
                let (s, c) = det::sin_cos(f64::from(i % 720) * PI / 360.0);
                (half * c, 12.0 * s)
            })
            .collect();
        on_wall(&points)
    }

    fn wall_point(degrees: f64, z: f64) -> Point3 {
        on_wall(&[(degrees, z)])[0].0
    }

    /// A loop 100° to each side of the sweep: its end at z = 0 is also swept onto the wall at 80°,
    /// inside the loop, whose edge is at z = 12 sqrt(1 - 0.64) = 7.2 there. That cut is the
    /// loop's and is on no curve. One on the loop is not named, nor is one the sheet can't have made.
    #[test]
    fn a_loop_past_a_quarter_turn_strays() {
        let wide = Laid::new(&wall_loop(100.0), Vec3::X, 1e-3).unwrap();
        let curves = [wide];
        let strayed = stray(&[wall_point(80.0, 0.0)], &[0], &curves);
        let want = Stray {
            curve: 0,
            at: wall_point(80.0, 0.0),
            closed: true,
            turned: true,
        };
        assert_eq!(strayed, [want]);
        assert_eq!(stray(&[wall_point(80.0, 7.2)], &[0], &curves), []);
        assert_eq!(stray(&[wall_point(0.0, 30.0)], &[0], &curves), []);
        // Swept through to the far side it is a stray too: that is the same wall.
        assert!(stray(&[wall_point(180.0, 12.0)], &[0], &curves)[0].turned);
        // Across a face the curve is not on, one direction may be all that was asked for.
        assert!(!stray(&[wall_point(180.0, 12.0)], &[1], &curves)[0].turned);
        // 80° to each side the wall faces the sweep all along the loop.
        let curves = [Laid::new(&wall_loop(80.0), Vec3::X, 1e-3).unwrap()];
        assert!(!stray(&[wall_point(180.0, 12.0)], &[0], &curves)[0].turned);
    }

    /// Where a point of the curve is on two faces, one that faces the sweep is enough: a rim is cut
    /// along a flat face, whatever the wall beside it does.
    #[test]
    fn a_rim_does_not_turn_away() {
        let mut rim = wall_loop(100.0);
        for (p, feet) in &mut rim {
            feet.push(Foot {
                face: 1,
                at: *p,
                normal: Some(Vec3::X),
            });
        }
        let curves = [Laid::new(&rim, Vec3::X, 1e-3).unwrap()];
        assert!(!stray(&[wall_point(180.0, 12.0)], &[0], &curves)[0].turned);
    }

    /// The part of a loop above the wall's end is swept onto it on purpose; the part on the wall is
    /// looked at as before.
    #[test]
    fn a_loop_partly_off_the_faces_is_looked_at_where_it_is_on_them() {
        let mut wide = wall_loop(100.0);
        for (p, feet) in &mut wide {
            if p.z > 5.0 {
                feet.clear();
            }
        }
        let curves = [Laid::new(&wide, Vec3::X, 1e-3).unwrap()];
        assert!(stray(&[wall_point(80.0, 0.0)], &[0], &curves)[0].turned);
        assert_eq!(stray(&[wall_point(180.0, 12.0)], &[0], &curves), []);
    }

    /// An open arc is run on right round the wall: 92° to each side it still cuts along itself and
    /// its continuation. One that rises as it goes round is swept from past the turn onto the wall
    /// at another height: 100° round at z = 10 falls on 80°, where the curve is at z = 8.
    #[test]
    fn an_open_curve_strays_only_from_where_the_wall_has_turned() {
        let arc = |half: f64, rise: f64| {
            let points: Vec<(f64, f64)> = (-200..=200)
                .map(|i| (half * f64::from(i) / 200.0, rise * f64::from(i) / 200.0))
                .collect();
            [Laid::new(&on_wall(&points), Vec3::X, 1e-3).unwrap()]
        };
        for degrees in [100.0, 135.0, 180.0] {
            assert_eq!(
                stray(&[wall_point(degrees, 0.0)], &[0], &arc(92.0, 0.0)),
                []
            );
        }
        let found = stray(&[wall_point(80.0, 10.0)], &[0], &arc(100.0, 10.0));
        assert!(
            matches!(
                found[..],
                [Stray {
                    closed: false,
                    turned: true,
                    ..
                }]
            ),
            "{found:?}"
        );
        assert_eq!(stray(&[wall_point(80.0, 8.0)], &[0], &arc(100.0, 10.0)), []);
    }

    /// The error that can move a cut is each curve's own, and the size is the curve's: 0.02 off the
    /// wall one loop's cut may be some 2 mm away, and a second loop on the wall keeps its 1 mm.
    #[test]
    fn a_curve_off_the_faces_does_not_hide_another() {
        let mut rough = wall_loop(20.0);
        for (p, feet) in &mut rough {
            *p = Vec3::new(p.x + 0.02, p.y, p.z + 40.0);
            for foot in feet {
                foot.at.z += 40.0;
            }
        }
        let of = |p: &[(Point3, Vec<Foot>)]| Laid::new(p, Vec3::X, 1e-3).unwrap();
        let curves = [of(&wall_loop(100.0)), of(&rough)];
        let (wide, off) = (curves[0].reach(0.0), curves[1].reach(0.0));
        assert!(wide > 0.5 && wide < 1.5 && off < wide, "{wide} {off}");
        assert!(stray(&[wall_point(80.0, 0.0)], &[0], &curves)[0].turned);
        // A tenth the size, a tenth the limit but for the chord.
        let small: Vec<_> = wall_loop(100.0)
            .into_iter()
            .map(|(p, feet)| {
                (
                    p * 0.1,
                    feet.into_iter()
                        .map(|f| Foot {
                            at: f.at * 0.1,
                            ..f
                        })
                        .collect(),
                )
            })
            .collect();
        let small = Laid::new(&small, Vec3::X, 1e-4).unwrap();
        assert!((small.reach(0.0) * 10.0 - wide).abs() < 1e-9 * wide);
    }

    #[test]
    fn a_long_line_is_looked_at_along_it() {
        let (points, near) = laid(&[Vec3::ZERO, Vec3::X * 64.0, Vec3::X * 64.0]);
        assert_eq!((points.len(), near), (66, 0.064));
        assert_eq!(points[1], Vec3::X);
        assert_eq!(laid(&[]).0, []);
        assert_eq!(laid(&[Vec3::X, Vec3::X]).0.len(), 2);
    }
}
