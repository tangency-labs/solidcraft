//! Where a helix wound on a cylinder or a cone lies: from the round surface, the face's extent
//! along its axis and what is asked of the helix (where it starts and ends, its turns or its
//! pitch, and which way it winds), the frame, height, radii and turns a kernel's helix
//! constructor takes ([`place_helix`]). Plain numbers on `[x, y, z]` points; the curve itself is
//! the kernel's.
//!
//! Angles are measured about the surface's axis from a reference direction square to it: the
//! world axis X, Y or Z least aligned with the surface's axis (the first of them on a tie), with
//! its part along the axis taken away ([`angle_reference`]).
//!
//! A helix ends where its end condition says: at an angle, or at a point (its angle and its
//! height along the axis). So the turns the helix makes can only be the whole turns plus the part
//! of a turn from the start angle to the end angle in the direction it winds; a number of turns
//! asked for (or the turns a pitch would give) is a target, and the helix takes the number of
//! turns nearest it that ends at the end angle. [`HelixPlacement`] gives the turns and pitch made.

use crate::det::DetMath;
use crate::vector::{add, cross, dot, length_and_unit, scaled, sub, unit};

/// The most turns asked for, before the kernel's own bound on the turns of one curve.
pub const MAX_HELIX_TURNS: f64 = 1.0e4;

/// A part of a turn closer than this to a whole turn is a whole turn.
const WHOLE_TURN: f64 = 1.0e-9;

/// A cylinder or a cone: the radius at a point `s` along `axis` from `origin` is
/// `radius_at_origin + slope * s`. A cylinder has slope 0; a cone with its apex at `origin`, its
/// `axis` pointing into it, has radius 0 there and slope `tan(half-angle)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundSurface {
    /// A point on the axis.
    pub origin: [f64; 3],
    /// The axis, a unit vector.
    pub axis: [f64; 3],
    /// The radius at `origin`.
    pub radius_at_origin: f64,
    /// How fast the radius grows along `axis`.
    pub slope: f64,
}

impl RoundSurface {
    /// The cylinder of `radius` about the unit `axis` through `origin`.
    #[must_use]
    pub fn cylinder(origin: [f64; 3], axis: [f64; 3], radius: f64) -> RoundSurface {
        RoundSurface {
            origin,
            axis,
            radius_at_origin: radius,
            slope: 0.0,
        }
    }

    /// The cone with its apex at `apex`, the unit `axis` pointing into it, of `half_angle`
    /// (radians).
    #[must_use]
    pub fn cone(apex: [f64; 3], axis: [f64; 3], half_angle: f64) -> RoundSurface {
        RoundSurface {
            origin: apex,
            axis,
            radius_at_origin: 0.0,
            slope: half_angle.det_tan(),
        }
    }

    /// The radius at `s` along the axis from the origin.
    #[must_use]
    pub fn radius_at(&self, s: f64) -> f64 {
        self.radius_at_origin + self.slope * s
    }
}

/// What a helix is given besides where it starts and ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HelixInput {
    /// The turns: the helix runs the face's height (or to the end point), the pitch follows.
    Turns,
    /// The pitch: the helix runs the face's height (or to the end point), the turns follow.
    Pitch,
    /// Both: the height is the turns times the pitch. The end is an angle.
    TurnsAndPitch,
}

/// Where a helix starts or ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HelixEnd {
    /// At an angle about the axis (degrees, from [`angle_reference`]): a start at the face's end
    /// along the axis, an end where the turns or the pitch put it.
    Angle(f64),
    /// At the point on the surface nearest this one along the axis and about it.
    Point([f64; 3]),
}

/// What is asked of a helix on a round face ([`place_helix`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HelixAsk {
    /// The face's surface.
    pub surface: RoundSurface,
    /// The face's extent along the axis, `[low, high]`, measured from the surface's origin
    /// ([`axial_extent`]).
    pub extent: [f64; 2],
    /// Which of `turns` and `pitch` are given.
    pub input: HelixInput,
    /// The turns asked for (with [`HelixInput::Turns`] and [`HelixInput::TurnsAndPitch`]).
    pub turns: f64,
    /// The pitch asked for, the rise per turn (with [`HelixInput::Pitch`] and
    /// [`HelixInput::TurnsAndPitch`]).
    pub pitch: f64,
    /// Where it starts.
    pub start: HelixEnd,
    /// Where it ends.
    pub end: HelixEnd,
    /// Clockwise as seen from the start looking along the axis toward the end (a right-hand
    /// helix); otherwise counter-clockwise (a left-hand helix).
    pub clockwise: bool,
}

/// A helix placed: in its own frame it starts at `(radius_start, 0, 0)`, winds about `+z`
/// (anticlockwise seen from `+z` when `right_handed`) and rises `height` over `turns` turns, its
/// radius going linearly to `radius_end`. `matrix` takes that frame to the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HelixPlacement {
    /// The row-vector map from the helix's frame to the world: rows the images of x, y and z, then
    /// the image of the origin (the point on the axis level with the start).
    pub matrix: [[f64; 4]; 4],
    /// The rise from start to end, along the axis, more than 0.
    pub height: f64,
    /// The radius at the start.
    pub radius_start: f64,
    /// The radius at the end.
    pub radius_end: f64,
    /// The turns made.
    pub turns: f64,
    /// The rise per turn made: `height / turns`.
    pub pitch: f64,
    /// Anticlockwise about the frame's `z` as it rises.
    pub right_handed: bool,
    /// The start point.
    pub start: [f64; 3],
    /// The end point.
    pub end: [f64; 3],
}

/// Why [`place_helix`] places no helix.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HelixRefusal {
    /// The surface's axis is not a unit vector, or a number is not finite.
    Surface,
    /// The turns are not more than 0 and at most [`MAX_HELIX_TURNS`].
    Turns,
    /// The pitch is not more than 0.
    Pitch,
    /// A start or end point lies on the axis, where it has no angle.
    PointOnAxis,
    /// An angle is not finite.
    Angle,
    /// Turns and pitch fix the height, so the end cannot be a point too.
    EndPointWithTurnsAndPitch,
    /// The start and end are level along the axis: no height.
    NoHeight,
    /// The helix would reach or pass a cone's apex.
    Apex,
    /// Given the pitch and ending at an angle, even the fewest turns that end there rise past
    /// the face's end.
    PitchPastFace,
}

impl std::fmt::Display for HelixRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            HelixRefusal::Surface => "the face is not a cylinder or a cone the helix can wind on",
            HelixRefusal::Turns => "the turns must be more than 0 and at most 10000",
            HelixRefusal::Pitch => "the pitch must be more than 0",
            HelixRefusal::PointOnAxis => "a start or end point lies on the face's axis, where it has no angle; pick a point on the face",
            HelixRefusal::Angle => "an angle must be a number of degrees",
            HelixRefusal::EndPointWithTurnsAndPitch => "turns and pitch fix where the helix ends: end it at an angle, or give only the turns or only the pitch",
            HelixRefusal::NoHeight => "the helix would have no height: its start and end are level along the face's axis",
            HelixRefusal::Apex => "the helix would reach the cone's apex: start or end it further from the apex",
            HelixRefusal::PitchPastFace => "at this pitch the helix would run past the face's end before it reaches the end angle: give a shorter pitch, or end it at a point",
        })
    }
}

impl std::error::Error for HelixRefusal {}

/// The chord tolerance a helix of `height` and radii `radius_start` and `radius_end` is made to:
/// a millionth of its largest size, at least 1e-6.
#[must_use]
pub fn helix_tolerance(height: f64, radius_start: f64, radius_end: f64) -> f64 {
    (height.max(radius_start).max(radius_end) * 1.0e-6).max(1.0e-6)
}

/// The direction angles about `axis` are measured from: the world axis X, Y or Z least aligned
/// with `axis` (the first of them on a tie), with its part along `axis` taken away, made unit.
/// `None` when `axis` has no length.
#[must_use]
pub fn angle_reference(axis: [f64; 3]) -> Option<[f64; 3]> {
    let k = unit(axis)?;
    let world = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let mut best = world[0];
    let mut best_dot = f64::INFINITY;
    for e in world {
        let d = dot(e, k).abs();
        if d < best_dot {
            best = e;
            best_dot = d;
        }
    }
    unit(sub(best, scaled(k, dot(best, k))))
}

/// The extent along the unit `axis` from `origin` of `points`: the least and the most distance
/// along it. `None` with no points, or a point that is not finite.
#[must_use]
pub fn axial_extent(origin: [f64; 3], axis: [f64; 3], points: &[[f64; 3]]) -> Option<[f64; 2]> {
    let mut out: Option<[f64; 2]> = None;
    for p in points {
        let s = dot(sub(*p, origin), axis);
        if !s.is_finite() {
            return None;
        }
        out = Some(match out {
            None => [s, s],
            Some([lo, hi]) => [lo.min(s), hi.max(s)],
        });
    }
    out
}

/// The turns nearest `target` (or, `at_most`, the most turns not past it) whose part of a turn is
/// `part` (in `[0, 1)`): a whole number of turns plus `part`. Never fewer than `part`, or one turn
/// when `part` is a whole turn.
fn turns_ending_at(target: f64, part: f64, at_most: bool) -> f64 {
    let part = if part < WHOLE_TURN || part > 1.0 - WHOLE_TURN {
        0.0
    } else {
        part
    };
    let fewest = if part == 0.0 { 1.0 } else { part };
    let whole = if at_most {
        (target - part + WHOLE_TURN).floor()
    } else {
        (target - part).round()
    };
    let turns = whole + part;
    if turns < fewest - WHOLE_TURN {
        fewest
    } else {
        turns
    }
}

/// Where the helix `ask` describes lies ([`HelixPlacement`]): see the module's notes for how the
/// end conditions, the turns and the pitch decide it.
///
/// - The start is at an angle on the face's end along the axis (the low end, or the end further
///   from an end point), or at a point.
/// - It runs along the axis toward the end point, or from a start point toward the face's end
///   further from it, or from the low end toward the high end.
/// - With [`HelixInput::Turns`] the turns are the nearest to those asked that end at the end
///   angle, over the face's height (or to the end point); with [`HelixInput::Pitch`] to the end
///   point, the turns nearest the height over the pitch, and to an angle, the most turns of that
///   pitch that stay on the face (refused when not even the part of a turn to the end angle,
///   or a whole turn back to it, does); with
///   [`HelixInput::TurnsAndPitch`] the turns nearest those asked, the height their product.
///
/// # Errors
/// [`HelixRefusal`] for a surface or number that is not finite or not in range, a point on the
/// axis, turns and pitch with an end point, a helix of no height, one that reaches a cone's
/// apex, or a pitch to an end angle that runs past the face.
pub fn place_helix(ask: &HelixAsk) -> Result<HelixPlacement, HelixRefusal> {
    let surface = &ask.surface;
    let finite = |v: [f64; 3]| v.iter().all(|x| x.is_finite());
    if !finite(surface.origin)
        || !finite(surface.axis)
        || !surface.radius_at_origin.is_finite()
        || !surface.slope.is_finite()
    {
        return Err(HelixRefusal::Surface);
    }
    let [lo, hi] = ask.extent;
    if !(lo.is_finite() && hi.is_finite() && lo <= hi) {
        return Err(HelixRefusal::Surface);
    }
    let k = unit(surface.axis).ok_or(HelixRefusal::Surface)?;
    let x_ref = angle_reference(k).ok_or(HelixRefusal::Surface)?;
    let y_ref = cross(k, x_ref);
    let wants_turns = matches!(ask.input, HelixInput::Turns | HelixInput::TurnsAndPitch);
    let wants_pitch = matches!(ask.input, HelixInput::Pitch | HelixInput::TurnsAndPitch);
    if wants_turns && !(ask.turns.is_finite() && ask.turns > 0.0 && ask.turns <= MAX_HELIX_TURNS) {
        return Err(HelixRefusal::Turns);
    }
    if wants_pitch && !(ask.pitch.is_finite() && ask.pitch > 0.0) {
        return Err(HelixRefusal::Pitch);
    }
    if ask.input == HelixInput::TurnsAndPitch && matches!(ask.end, HelixEnd::Point(_)) {
        return Err(HelixRefusal::EndPointWithTurnsAndPitch);
    }
    let size = (hi - lo)
        .abs()
        .max(surface.radius_at(lo).abs())
        .max(surface.radius_at(hi).abs())
        .max(1.0);
    // A condition as the direction square to the axis it starts or ends in, and how far along
    // the axis a point puts it.
    let condition = |c: HelixEnd| -> Result<([f64; 3], Option<f64>), HelixRefusal> {
        match c {
            HelixEnd::Angle(a) if a.is_finite() => {
                let (sin, cos) = (a % 360.0).to_radians().det_sin_cos();
                Ok((add(scaled(x_ref, cos), scaled(y_ref, sin)), None))
            }
            HelixEnd::Angle(_) => Err(HelixRefusal::Angle),
            HelixEnd::Point(p) => {
                if !finite(p) {
                    return Err(HelixRefusal::PointOnAxis);
                }
                let v = sub(p, surface.origin);
                let s = dot(v, k);
                let radial = sub(v, scaled(k, s));
                if dot(radial, radial).sqrt() <= size * 1e-9 {
                    return Err(HelixRefusal::PointOnAxis);
                }
                Ok((unit(radial).ok_or(HelixRefusal::PointOnAxis)?, Some(s)))
            }
        }
    };
    let (start_dir, start_s) = condition(ask.start)?;
    let (end_dir, end_s) = condition(ask.end)?;
    // Where it starts along the axis, and which way it goes.
    let s0 = match (start_s, end_s) {
        (Some(s), _) => s,
        (None, Some(e)) => {
            if (e - lo).abs() >= (e - hi).abs() {
                lo
            } else {
                hi
            }
        }
        (None, None) => lo,
    };
    let far = if (s0 - lo).abs() >= (s0 - hi).abs() {
        lo
    } else {
        hi
    };
    let face_height = (far - s0).abs();
    let up = match end_s {
        Some(e) => e >= s0,
        None => far >= s0,
    };
    let z = if up { k } else { scaled(k, -1.0) };
    let x = start_dir;
    let y = cross(z, x);
    // The part of a turn from the start angle to the end angle, the way it winds.
    let right_handed = ask.clockwise;
    let swept = dot(end_dir, y).det_atan2(dot(end_dir, x));
    let swept = if right_handed { swept } else { -swept };
    let part = (swept / std::f64::consts::TAU).rem_euclid(1.0);
    let (turns, height) = match (ask.input, end_s) {
        (HelixInput::Turns, Some(e)) => (turns_ending_at(ask.turns, part, false), (e - s0).abs()),
        (HelixInput::Turns, None) => (turns_ending_at(ask.turns, part, false), face_height),
        (HelixInput::Pitch, Some(e)) => {
            let h = (e - s0).abs();
            (turns_ending_at(h / ask.pitch, part, false), h)
        }
        (HelixInput::Pitch, None) => {
            let t = turns_ending_at(face_height / ask.pitch, part, true);
            let h = t * ask.pitch;
            // The fewest turns (the part of a turn to the end angle, or one turn) may still
            // rise past the face. What is let past is only what is not a real overrun: a
            // billionth of the height (turns that close to whole are whole), and the rounding of
            // the extent. Each end of it is a difference of coordinates dotted with the axis, off
            // by at most about 5 EPSILON of the coordinates' size, 10 for the two ends; 16 is
            // above that.
            let reach = dot(surface.origin, surface.origin).sqrt() + lo.abs().max(hi.abs()) + size;
            if h > face_height * (1.0 + WHOLE_TURN) + 16.0 * f64::EPSILON * reach {
                return Err(HelixRefusal::PitchPastFace);
            }
            (t, h)
        }
        (HelixInput::TurnsAndPitch, _) => {
            let t = turns_ending_at(ask.turns, part, false);
            (t, t * ask.pitch)
        }
    };
    if !(height.is_finite() && height > size * 1e-9) {
        return Err(HelixRefusal::NoHeight);
    }
    if !(turns.is_finite() && turns > 0.0 && turns <= MAX_HELIX_TURNS + 1.0) {
        return Err(HelixRefusal::Turns);
    }
    let s1 = if up { s0 + height } else { s0 - height };
    let (radius_start, radius_end) = (surface.radius_at(s0), surface.radius_at(s1));
    let tiny = size * 1e-9;
    if !(radius_start > tiny && radius_end > tiny) {
        return Err(HelixRefusal::Apex);
    }
    let centre = add(surface.origin, scaled(k, s0));
    let end_centre = add(surface.origin, scaled(k, s1));
    let row = |v: [f64; 3], w: f64| [v[0], v[1], v[2], w];
    Ok(HelixPlacement {
        matrix: [row(x, 0.0), row(y, 0.0), row(z, 0.0), row(centre, 1.0)],
        height,
        radius_start,
        radius_end,
        turns,
        pitch: height / turns,
        right_handed,
        start: add(centre, scaled(x, radius_start)),
        end: add(end_centre, scaled(end_dir, radius_end)),
    })
}

/// The fewest points [`helix_through`] reads: a helix about an axis of any direction has eight
/// freedoms (the axis's direction and place, the radius, the rise per turn, where it starts
/// round and along), and three points could lie on many.
pub const HELIX_FIT_MIN_POINTS: usize = 8;

/// The most points [`helix_through`] reads.
pub const HELIX_FIT_MAX_POINTS: usize = 100_000;

/// The round helix (one radius) that `points` follow in their order, as a [`HelixPlacement`]
/// from the first point's place on it to the last's, when every point lies within `tolerance`
/// of it: points worked out from a formula of a helix, or taken along a curve made to follow
/// one. `None` for fewer than [`HELIX_FIT_MIN_POINTS`] or more than [`HELIX_FIT_MAX_POINTS`]
/// points, a point that is not finite or past 1e9, a tolerance that is not positive, points
/// that do not turn one way about the axis less than half a turn from each to the next, and
/// points that are not a helix within `tolerance` (a circle, which does not rise, a line, a
/// conical helix, any other curve).
///
/// The axis is first taken square to the curvature of the points (a helix bends towards its
/// axis, square to it): the turns of the bend from each point to the next, as divided
/// differences by chord length. It is then refined by Gauss-Newton over its direction, each
/// step fitting a circle to the points seen along the axis (least squares on its algebraic
/// form) and the rise as a straight line over the angle turned. A point's distance from the
/// helix is at most the root of its squared distances from that circle and that line.
#[must_use]
pub fn helix_through(points: &[[f64; 3]], tolerance: f64) -> Option<HelixPlacement> {
    let n = points.len();
    if !(HELIX_FIT_MIN_POINTS..=HELIX_FIT_MAX_POINTS).contains(&n)
        || !tolerance.is_finite()
        || tolerance <= 0.0
    {
        return None;
    }
    if !points
        .iter()
        .all(|p| p.iter().all(|c| c.is_finite() && c.abs() < 1.0e9))
    {
        return None;
    }
    let mean = scaled(
        points.iter().fold([0.0; 3], |s, p| add(s, *p)),
        1.0 / n as f64,
    );
    let local: Vec<[f64; 3]> = points.iter().map(|p| sub(*p, mean)).collect();
    let size = local.iter().map(|q| dot(*q, *q).sqrt()).fold(0.0, f64::max);
    if !size.is_finite() || size <= 0.0 {
        return None;
    }
    let axis = refine_helix_axis(&local, bend_axis(&local)?, size)?;
    let fit = fit_about_axis(&local, axis, size)?;
    if fit.worst > tolerance {
        return None;
    }
    fit.placement(mean, size)
}

/// [`helix_through`] with the tolerance `relative` times the points' size (the diagonal of the
/// box they lie in), and at least `least`. `None` as there, and for a size that is not finite.
#[must_use]
pub fn helix_through_sized(
    points: &[[f64; 3]],
    relative: f64,
    least: f64,
) -> Option<HelixPlacement> {
    let (lo, hi) = points.iter().fold(
        ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]),
        |(lo, hi), p| {
            (
                [lo[0].min(p[0]), lo[1].min(p[1]), lo[2].min(p[2])],
                [hi[0].max(p[0]), hi[1].max(p[1]), hi[2].max(p[2])],
            )
        },
    );
    let diagonal = sub(hi, lo);
    let size = dot(diagonal, diagonal).sqrt();
    if !size.is_finite() {
        return None;
    }
    helix_through(points, (size * relative).max(least))
}

/// The screw motion that carries a point along the helix `h`: a point on its axis, the unit axis
/// it turns right-handed about, the rise along that axis per turn (negative where it falls as it
/// turns) and the turns.
#[must_use]
pub fn screw_motion(h: &HelixPlacement) -> ([f64; 3], [f64; 3], f64, f64) {
    let row = |r: [f64; 4]| [r[0], r[1], r[2]];
    let [_, _, rising, origin] = h.matrix;
    let (origin, rising) = (row(origin), row(rising));
    if h.right_handed {
        (origin, rising, h.pitch, h.turns)
    } else {
        (origin, scaled(rising, -1.0), -h.pitch, h.turns)
    }
}

/// The direction (of any length) in which the screw motion about the unit `axis` through `origin`,
/// turning right-handed and rising `pitch` along it per turn, carries the point `p`.
#[must_use]
pub fn screw_tangent(p: [f64; 3], origin: [f64; 3], axis: [f64; 3], pitch: f64) -> [f64; 3] {
    add(
        scaled(cross(axis, sub(p, origin)), std::f64::consts::TAU),
        scaled(axis, pitch),
    )
}

/// `turns`, or the whole number of turns nearest it (one at least) where the screw motion about
/// `axis` through `origin`, rising `pitch` per turn, ends every one of `points` within `within` of
/// where `turns` ends it. For turns read back from a helix's points: a whole turn comes back a
/// hair short or long, and only the whole number ends a profile in the plane it started in.
/// `turns` as given with no points, an axis of no length or a number that is not finite.
#[must_use]
pub fn whole_turns(
    turns: f64,
    points: &[[f64; 3]],
    origin: [f64; 3],
    axis: [f64; 3],
    pitch: f64,
    within: f64,
) -> f64 {
    let whole = turns.round();
    let Some(k) = unit(axis) else {
        return turns;
    };
    // The tangent is as long as the point's way along its helix in one turn.
    let near = |p: &[f64; 3]| {
        let along = screw_tangent(*p, origin, k, pitch);
        (turns - whole).abs() * dot(along, along).sqrt() <= within
    };
    if whole >= 1.0 && !points.is_empty() && points.iter().all(near) {
        whole
    } else {
        turns
    }
}

/// Whether `direction` runs along `axis`, either way, within an angle whose sine is `sine`.
/// `false` for a direction or an axis of no length.
#[must_use]
pub fn along_axis(direction: [f64; 3], axis: [f64; 3], sine: f64) -> bool {
    match (unit(direction), unit(axis)) {
        (Some(d), Some(k)) => {
            let c = cross(d, k);
            dot(c, c).sqrt() <= sine
        }
        _ => false,
    }
}

/// `direction` as the axis itself: its unit, turned the way `axis` runs, where it runs along `axis`
/// ([`along_axis`]). An axis read back from a curve's points is off the direction the curve was
/// drawn about by what reading it leaves; this is the direction it was drawn about. `None` where
/// `direction` does not run along `axis`.
#[must_use]
pub fn direction_as_axis(direction: [f64; 3], axis: [f64; 3], sine: f64) -> Option<[f64; 3]> {
    if !along_axis(direction, axis, sine) {
        return None;
    }
    let d = unit(direction)?;
    Some(if dot(d, axis) < 0.0 { d.map(|c| -c) } else { d })
}

/// A plane `[origin, x, y]` (its axes unit and square to each other) square to a curve's tangent
/// `drawn` at `at`, turned about `at` with the tangent to `tangent`: its axes keep their attitude
/// to the tangent and to `axis`, so a plane whose x axis is square to `axis` keeps it so. For a
/// plane made square to a curve drawn near a helix, carried to the helix itself. `None` for a
/// plane that is not square to `drawn` (within an angle whose sine is 1e-7), or a tangent along
/// the axis or of no length.
#[must_use]
pub fn turned_with_tangent(
    [origin, x, y]: [[f64; 3]; 3],
    at: [f64; 3],
    drawn: [f64; 3],
    tangent: [f64; 3],
    axis: [f64; 3],
) -> Option<[[f64; 3]; 3]> {
    if !along_axis(cross(x, y), drawn, 1e-7) {
        return None;
    }
    let frame = |t: [f64; 3]| {
        let t = unit(t)?;
        if along_axis(axis, t, 1e-7) {
            return None;
        }
        let side = unit(cross(axis, t))?;
        Some([t, side, cross(t, side)])
    };
    let (from, to) = (frame(drawn)?, frame(tangent)?);
    let turned = |v: [f64; 3]| {
        from.iter()
            .zip(&to)
            .fold([0.0; 3], |sum, (f, g)| add(sum, scaled(*g, dot(v, *f))))
    };
    let plane = [add(at, turned(sub(origin, at))), turned(x), turned(y)];
    plane
        .iter()
        .flatten()
        .all(|c| c.is_finite())
        .then_some(plane)
}

/// The axis a helix through `local` turns about, from the turn of its bend from each point to
/// the next: the sum of the cross products of successive curvature vectors.
fn bend_axis(local: &[[f64; 3]]) -> Option<[f64; 3]> {
    let mut bends: Vec<[f64; 3]> = Vec::with_capacity(local.len());
    for w in local.windows(3) {
        let [p0, p1, p2] = w else { return None };
        let (d1, d2) = (sub(*p1, *p0), sub(*p2, *p1));
        let (h1, h2) = (dot(d1, d1).sqrt(), dot(d2, d2).sqrt());
        if h1 <= 0.0 || h2 <= 0.0 {
            return None;
        }
        bends.push(scaled(
            sub(scaled(d2, 1.0 / h2), scaled(d1, 1.0 / h1)),
            2.0 / (h1 + h2),
        ));
    }
    let sum = bends.windows(2).fold([0.0; 3], |s, w| match w {
        [b0, b1] => add(s, cross(*b0, *b1)),
        _ => s,
    });
    // The sum goes with the inverse square of the points' size: no length is too small for it.
    length_and_unit(sum).map(|(_, axis)| axis)
}

/// A circle and a line of rise fitted to points seen along an axis ([`fit_about_axis`]).
struct AxisFit {
    /// The axis, and the unit directions square to it the angles are measured in.
    axis: [f64; 3],
    u: [f64; 3],
    v: [f64; 3],
    /// The circle's centre in `(u, v)` and its radius.
    centre: [f64; 2],
    radius: f64,
    /// The rise along the axis at angle `θ` is `rise_at_zero + rise_per_radian * θ`.
    rise_at_zero: f64,
    rise_per_radian: f64,
    /// Each point's angle about the centre, turned on from the one before.
    angles: Vec<f64>,
    /// Each point's distance from the circle and from the line of rise, in turn.
    residuals: Vec<f64>,
    /// The largest distance of a point from the helix they make.
    worst: f64,
}

impl AxisFit {
    fn squares(&self) -> f64 {
        self.residuals.iter().map(|r| r * r).sum()
    }

    /// The helix from the first point's angle to the last's, `mean` added back: `None` when
    /// the points do not all turn one way, less than half a turn from each to the next, or
    /// do not rise.
    fn placement(&self, mean: [f64; 3], size: f64) -> Option<HelixPlacement> {
        let (&first, &last) = (self.angles.first()?, self.angles.last()?);
        let total = last - first;
        let half = std::f64::consts::PI;
        let one_way = self.angles.windows(2).all(|w| match w {
            [a0, a1] => (a1 - a0) * total > 0.0 && (a1 - a0).abs() < half,
            _ => false,
        });
        let rise = self.rise_per_radian * total;
        if !one_way || rise.abs() <= size * 1.0e-9 || self.radius <= size * 1.0e-9 {
            return None;
        }
        let z = if rise > 0.0 {
            self.axis
        } else {
            scaled(self.axis, -1.0)
        };
        let [cu, cv] = self.centre;
        let at = |angle: f64| {
            let (s, c) = angle.det_sin_cos();
            let on_axis = add(
                add(mean, add(scaled(self.u, cu), scaled(self.v, cv))),
                scaled(self.axis, self.rise_at_zero + self.rise_per_radian * angle),
            );
            (on_axis, add(scaled(self.u, c), scaled(self.v, s)))
        };
        let (centre, x) = at(first);
        let (end_centre, end_dir) = at(last);
        let y = cross(z, x);
        let row = |v: [f64; 3], w: f64| [v[0], v[1], v[2], w];
        let turns = total.abs() / std::f64::consts::TAU;
        Some(HelixPlacement {
            matrix: [row(x, 0.0), row(y, 0.0), row(z, 0.0), row(centre, 1.0)],
            height: rise.abs(),
            radius_start: self.radius,
            radius_end: self.radius,
            turns,
            pitch: rise.abs() / turns,
            right_handed: total * rise > 0.0,
            start: add(centre, scaled(x, self.radius)),
            end: add(end_centre, scaled(end_dir, self.radius)),
        })
    }
}

/// The circle through `local` seen along `axis` (least squares on `x² + y² + D x + E y + F = 0`,
/// in coordinates scaled by `size`), and the rise along the axis as a straight line over the
/// angle about its centre (least squares). `None` for points on a line seen along the axis.
fn fit_about_axis(local: &[[f64; 3]], axis: [f64; 3], size: f64) -> Option<AxisFit> {
    let axis = unit(axis)?;
    let u = angle_reference(axis)?;
    let v = cross(axis, u);
    let seen: Vec<(f64, f64)> = local
        .iter()
        .map(|q| (dot(*q, u) / size, dot(*q, v) / size))
        .collect();
    // The normal equations' sums.
    let (mut xx, mut xy, mut yy, mut sx, mut sy) = (0.0, 0.0, 0.0, 0.0, 0.0);
    let (mut tx, mut ty, mut t1) = (0.0, 0.0, 0.0);
    for &(x, y) in &seen {
        let target = -(x * x + y * y);
        (xx, xy, yy, sx, sy) = (xx + x * x, xy + x * y, yy + y * y, sx + x, sy + y);
        (tx, ty, t1) = (tx + x * target, ty + y * target, t1 + target);
    }
    let count = seen.len() as f64;
    let [d, e, f] = solve3([[xx, xy, sx], [xy, yy, sy], [sx, sy, count]], [tx, ty, t1])?;
    let (cx, cy) = (-0.5 * d, -0.5 * e);
    let r2 = cx * cx + cy * cy - f;
    if !r2.is_finite() || r2 <= 0.0 {
        return None;
    }
    let radius = r2.sqrt() * size;
    let half = std::f64::consts::PI;
    let mut angles: Vec<f64> = Vec::with_capacity(local.len());
    for &(x, y) in &seen {
        let a = (y - cy).det_atan2(x - cx);
        angles.push(match angles.last() {
            None => a,
            Some(&before) => {
                let mut d = a - before.rem_euclid(std::f64::consts::TAU);
                if d > half {
                    d -= std::f64::consts::TAU;
                } else if d <= -half {
                    d += std::f64::consts::TAU;
                }
                before + d
            }
        });
    }
    let rises: Vec<f64> = local.iter().map(|q| dot(*q, axis)).collect();
    let (mean_angle, mean_rise) = (
        angles.iter().sum::<f64>() / count,
        rises.iter().sum::<f64>() / count,
    );
    let spread: f64 = angles
        .iter()
        .map(|a| (a - mean_angle) * (a - mean_angle))
        .sum();
    if !spread.is_finite() || spread <= 0.0 {
        return None;
    }
    let together: f64 = angles
        .iter()
        .zip(&rises)
        .map(|(a, h)| (a - mean_angle) * (h - mean_rise))
        .sum();
    let rise_per_radian = together / spread;
    let rise_at_zero = mean_rise - rise_per_radian * mean_angle;
    let mut residuals = Vec::with_capacity(2 * local.len());
    let mut worst: f64 = 0.0;
    for ((&(x, y), a), h) in seen.iter().zip(&angles).zip(&rises) {
        let off_circle = (x - cx).det_hypot(y - cy) * size - radius;
        let off_line = h - rise_at_zero - rise_per_radian * a;
        residuals.push(off_circle);
        residuals.push(off_line);
        worst = worst.max(off_circle.det_hypot(off_line));
    }
    if !worst.is_finite() {
        return None;
    }
    let centre = [cx * size, cy * size];
    Some(AxisFit {
        axis,
        u,
        v,
        centre,
        radius,
        rise_at_zero,
        rise_per_radian,
        angles,
        residuals,
        worst,
    })
}

/// `axis` turned to make the points' distances from the helix about it least (Gauss-Newton over
/// two angles square to it, differences for the derivatives, each step halved until it helps).
fn refine_helix_axis(local: &[[f64; 3]], axis: [f64; 3], size: f64) -> Option<[f64; 3]> {
    const STEP: f64 = 1.0e-7;
    let mut axis = unit(axis)?;
    let mut fit = fit_about_axis(local, axis, size)?;
    for _ in 0..60 {
        if fit.worst <= size * 1.0e-14 {
            break;
        }
        let p = angle_reference(axis)?;
        let q = cross(axis, p);
        let turned = |a: f64, b: f64| unit(add(axis, add(scaled(p, a), scaled(q, b))));
        let column = |a: f64, b: f64| -> Option<Vec<f64>> {
            let other = fit_about_axis(local, turned(a, b)?, size)?;
            (other.residuals.len() == fit.residuals.len()).then(|| {
                other
                    .residuals
                    .iter()
                    .zip(&fit.residuals)
                    .map(|(r, r0)| (r - r0) / STEP)
                    .collect()
            })
        };
        let (Some(ja), Some(jb)) = (column(STEP, 0.0), column(0.0, STEP)) else {
            break;
        };
        let dot_of = |x: &[f64], y: &[f64]| x.iter().zip(y).map(|(a, b)| a * b).sum::<f64>();
        let (aa, ab, bb) = (dot_of(&ja, &ja), dot_of(&ja, &jb), dot_of(&jb, &jb));
        let (ga, gb) = (dot_of(&ja, &fit.residuals), dot_of(&jb, &fit.residuals));
        let det = aa * bb - ab * ab;
        if !det.is_finite() || det.abs() <= f64::MIN_POSITIVE {
            break;
        }
        let (mut da, mut db) = (-(bb * ga - ab * gb) / det, -(aa * gb - ab * ga) / det);
        let before = fit.squares();
        let mut better = None;
        for _ in 0..30 {
            if let Some(next) =
                turned(da, db).and_then(|k| fit_about_axis(local, k, size).map(|f| (k, f)))
                && next.1.squares() < before
            {
                better = Some(next);
                break;
            }
            da *= 0.5;
            db *= 0.5;
        }
        let Some((next_axis, next_fit)) = better else {
            break;
        };
        let moved = da.det_hypot(db);
        axis = next_axis;
        fit = next_fit;
        if moved < 1.0e-15 {
            break;
        }
    }
    Some(axis)
}

/// The solution of the 3×3 system `a x = b` by Cramer's rule; `None` when `a` is singular to
/// working precision (its determinant within 1e-14 of the product of its rows' sizes).
fn solve3(a: [[f64; 3]; 3], b: [f64; 3]) -> Option<[f64; 3]> {
    let [r0, r1, r2] = a;
    let det3 = |c0: [f64; 3], c1: [f64; 3], c2: [f64; 3]| dot(c0, cross(c1, c2));
    let columns = |r: [[f64; 3]; 3]| {
        let [[a00, a01, a02], [a10, a11, a12], [a20, a21, a22]] = r;
        [[a00, a10, a20], [a01, a11, a21], [a02, a12, a22]]
    };
    let [c0, c1, c2] = columns([r0, r1, r2]);
    let det = det3(c0, c1, c2);
    let bound = dot(r0, r0).sqrt() * dot(r1, r1).sqrt() * dot(r2, r2).sqrt();
    if !det.is_finite() || !bound.is_finite() || det.abs() <= bound * 1.0e-14 {
        return None;
    }
    let x = [
        det3(b, c1, c2) / det,
        det3(c0, b, c2) / det,
        det3(c0, c1, b) / det,
    ];
    x.iter().all(|c| c.is_finite()).then_some(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_helix_is_made_to_a_millionth_of_its_largest_size_at_least_1e_6() {
        for ((h, r0, r1), want) in [
            ((40.0, 10.0, 10.0), 40.0e-6),
            ((5.0, 20.0, 30.0), 30.0e-6),
            ((0.5, 0.2, 0.2), 1.0e-6),
        ] {
            let got = helix_tolerance(h, r0, r1);
            assert!((got - want).abs() <= 1e-18, "{h} {r0} {r1}: {got}");
        }
    }

    /// A cylinder of radius 10 about Z through the origin, its face from z = 0 to z = 30.
    fn cylinder() -> HelixAsk {
        HelixAsk {
            surface: RoundSurface {
                origin: [0.0, 0.0, 0.0],
                axis: [0.0, 0.0, 1.0],
                radius_at_origin: 10.0,
                slope: 0.0,
            },
            extent: [0.0, 30.0],
            input: HelixInput::Turns,
            turns: 3.0,
            pitch: 5.0,
            start: HelixEnd::Angle(0.0),
            end: HelixEnd::Angle(0.0),
            clockwise: true,
        }
    }

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-9 * (1.0 + a.abs().max(b.abs()))
    }

    fn near3(a: [f64; 3], b: [f64; 3]) -> bool {
        (0..3).all(|i| near(a[i], b[i]))
    }

    #[test]
    fn the_reference_is_the_least_aligned_world_axis() {
        // Z: X and Y tie, X is first.
        assert_eq!(angle_reference([0.0, 0.0, 1.0]), Some([1.0, 0.0, 0.0]));
        // X: Y and Z tie, Y is first.
        assert_eq!(angle_reference([1.0, 0.0, 0.0]), Some([0.0, 1.0, 0.0]));
        assert_eq!(angle_reference([0.0, 0.0, 0.0]), None);
    }

    #[test]
    fn the_extent_is_the_least_and_most_along_the_axis() {
        let pts = [[10.0, 0.0, 4.0], [0.0, 10.0, -2.0], [-10.0, 0.0, 7.0]];
        assert_eq!(
            axial_extent([0.0, 0.0, 1.0], [0.0, 0.0, 1.0], &pts),
            Some([-3.0, 6.0])
        );
        assert_eq!(axial_extent([0.0; 3], [0.0, 0.0, 1.0], &[]), None);
    }

    #[test]
    fn turns_over_the_face_give_the_pitch() {
        // 3 whole turns from 0 deg back to 0 deg over the 30 mm face: pitch 10.
        let h = place_helix(&cylinder()).unwrap();
        assert!(near(h.turns, 3.0) && near(h.height, 30.0) && near(h.pitch, 10.0));
        assert!(near(h.radius_start, 10.0) && near(h.radius_end, 10.0));
        assert!(near3(h.start, [10.0, 0.0, 0.0]) && near3(h.end, [10.0, 0.0, 30.0]));
        assert!(h.right_handed);
    }

    #[test]
    fn the_end_angle_sets_the_part_of_a_turn() {
        // Clockwise seen from below looking up is anticlockwise about +Z seen from above: from
        // 0 deg to 90 deg is a quarter turn, so 3 turns asked become 3.25.
        let mut ask = cylinder();
        ask.end = HelixEnd::Angle(90.0);
        let h = place_helix(&ask).unwrap();
        assert!(near(h.turns, 3.25), "{}", h.turns);
        assert!(near3(h.end, [0.0, 10.0, 30.0]));
        // The other way round it is three quarters of a turn: 2.75 is nearest 3.
        ask.clockwise = false;
        let h = place_helix(&ask).unwrap();
        assert!(near(h.turns, 2.75), "{}", h.turns);
        assert!(!h.right_handed);
    }

    #[test]
    fn a_whole_turn_end_never_gives_no_turns() {
        let mut ask = cylinder();
        ask.turns = 0.2;
        assert!(near(place_helix(&ask).unwrap().turns, 1.0));
        ask.end = HelixEnd::Angle(180.0);
        assert!(near(place_helix(&ask).unwrap().turns, 0.5));
    }

    #[test]
    fn the_start_angle_turns_the_frame() {
        let mut ask = cylinder();
        ask.start = HelixEnd::Angle(90.0);
        ask.end = HelixEnd::Angle(90.0);
        let h = place_helix(&ask).unwrap();
        assert!(near3(h.start, [0.0, 10.0, 0.0]));
        assert!(near3(
            [h.matrix[0][0], h.matrix[0][1], h.matrix[0][2]],
            [0.0, 1.0, 0.0]
        ));
        assert!(near3(
            [h.matrix[3][0], h.matrix[3][1], h.matrix[3][2]],
            [0.0, 0.0, 0.0]
        ));
    }

    #[test]
    fn pitch_to_an_angle_stays_on_the_face() {
        // 30 mm at pitch 7 is 4.29 turns: 4 whole turns stay on the face, 28 mm high.
        let mut ask = cylinder();
        ask.input = HelixInput::Pitch;
        ask.pitch = 7.0;
        let h = place_helix(&ask).unwrap();
        assert!(near(h.turns, 4.0) && near(h.height, 28.0) && near(h.pitch, 7.0));
        // A pitch longer than the face: even one whole turn back to 0 deg rises past it.
        ask.pitch = 40.0;
        assert_eq!(place_helix(&ask), Err(HelixRefusal::PitchPastFace));
        // A half turn to 180 deg at pitch 40 rises 20 mm and still fits.
        ask.end = HelixEnd::Angle(180.0);
        let h = place_helix(&ask).unwrap();
        assert!(near(h.turns, 0.5) && near(h.height, 20.0));
    }

    #[test]
    fn a_wide_or_steep_helix_does_not_run_past_the_face_either() {
        // How far past the face a pitch may reach does not grow with the radius or the pitch:
        // 30.5 mm of rise on a 30 mm face is refused on a cylinder 1e9 mm wide, and for a
        // billionth of a turn at a pitch of 3.05e10 mm.
        let mut ask = cylinder();
        ask.input = HelixInput::Pitch;
        ask.surface.radius_at_origin = 1.0e9;
        ask.pitch = 30.5;
        assert_eq!(place_helix(&ask), Err(HelixRefusal::PitchPastFace));
        ask.surface.radius_at_origin = 10.0;
        ask.pitch = 3.05e10;
        ask.end = HelixEnd::Angle(360.0e-9 * 1.001);
        assert_eq!(place_helix(&ask), Err(HelixRefusal::PitchPastFace));
        // A pitch of the face's own height makes its one turn, wherever the face is and however
        // wide: the extent's rounding does not refuse it.
        for (radius, low) in [(10.0, 0.0), (1.0e6, 0.1), (10.0, 1.0e6 + 0.1)] {
            let mut ask = cylinder();
            ask.input = HelixInput::Pitch;
            ask.surface.radius_at_origin = radius;
            ask.extent = [low, low + 30.0];
            ask.pitch = 30.0;
            let h = place_helix(&ask).unwrap();
            assert!(near(h.turns, 1.0) && near(h.height, 30.0), "{radius} {low}");
        }
    }

    #[test]
    fn pitch_to_a_point_passes_through_it() {
        // From (10,0,0) to (0,10,20): a quarter turn and whole turns; 20 / 6 = 3.33 turns is
        // nearest 3.25, so the pitch becomes 20 / 3.25.
        let mut ask = cylinder();
        ask.input = HelixInput::Pitch;
        ask.pitch = 6.0;
        ask.end = HelixEnd::Point([0.0, 10.0, 20.0]);
        let h = place_helix(&ask).unwrap();
        assert!(near(h.turns, 3.25) && near(h.height, 20.0) && near(h.pitch, 20.0 / 3.25));
        assert!(near3(h.end, [0.0, 10.0, 20.0]));
    }

    #[test]
    fn turns_and_pitch_set_the_height() {
        let mut ask = cylinder();
        ask.input = HelixInput::TurnsAndPitch;
        ask.turns = 2.0;
        ask.pitch = 4.0;
        let h = place_helix(&ask).unwrap();
        assert!(near(h.height, 8.0) && near(h.turns, 2.0));
        ask.end = HelixEnd::Point([10.0, 0.0, 8.0]);
        assert_eq!(
            place_helix(&ask),
            Err(HelixRefusal::EndPointWithTurnsAndPitch)
        );
    }

    #[test]
    fn a_start_point_near_the_top_runs_down() {
        // Start at the top rim: the far end of the face is the bottom, so it runs down 30 mm.
        let mut ask = cylinder();
        ask.start = HelixEnd::Point([10.0, 0.0, 30.0]);
        let h = place_helix(&ask).unwrap();
        assert!(near(h.height, 30.0));
        assert!(near(h.matrix[2][2], -1.0));
        assert!(near3(h.end, [10.0, 0.0, 0.0]));
    }

    #[test]
    fn a_cone_grows_its_radius_with_height() {
        // Apex at the origin, half-angle 45 deg: the radius is the height. Face from 10 to 20.
        let mut ask = cylinder();
        ask.surface = RoundSurface::cone([0.0; 3], [0.0, 0.0, 1.0], 45.0_f64.to_radians());
        ask.extent = [10.0, 20.0];
        let h = place_helix(&ask).unwrap();
        assert!(near(h.radius_start, 10.0) && near(h.radius_end, 20.0) && near(h.height, 10.0));
        // A face down to the apex: the helix would reach it.
        ask.extent = [0.0, 20.0];
        assert_eq!(place_helix(&ask), Err(HelixRefusal::Apex));
    }

    #[test]
    fn hostile_numbers_are_refused() {
        let mut ask = cylinder();
        ask.turns = f64::NAN;
        assert_eq!(place_helix(&ask), Err(HelixRefusal::Turns));
        ask = cylinder();
        ask.turns = 1.0e9;
        assert_eq!(place_helix(&ask), Err(HelixRefusal::Turns));
        ask = cylinder();
        ask.input = HelixInput::Pitch;
        ask.pitch = -1.0;
        assert_eq!(place_helix(&ask), Err(HelixRefusal::Pitch));
        ask = cylinder();
        ask.start = HelixEnd::Point([0.0, 0.0, 5.0]);
        assert_eq!(place_helix(&ask), Err(HelixRefusal::PointOnAxis));
        ask = cylinder();
        ask.end = HelixEnd::Angle(f64::INFINITY);
        assert_eq!(place_helix(&ask), Err(HelixRefusal::Angle));
        ask = cylinder();
        ask.start = HelixEnd::Point([10.0, 0.0, 5.0]);
        ask.end = HelixEnd::Point([0.0, 10.0, 5.0]);
        assert_eq!(place_helix(&ask), Err(HelixRefusal::NoHeight));
        ask = cylinder();
        ask.surface.axis = [0.0, 0.0, 0.0];
        assert_eq!(place_helix(&ask), Err(HelixRefusal::Surface));
    }

    /// Points on the helix about the unit axis `k` through `c`, radius `r`, rising `rise` along
    /// `k` per radian turned anticlockwise about it, at `angles` (radians).
    fn helix_points(c: [f64; 3], k: [f64; 3], r: f64, rise: f64, angles: &[f64]) -> Vec<[f64; 3]> {
        let u = angle_reference(k).unwrap();
        let v = cross(k, u);
        angles
            .iter()
            .map(|&a| {
                let (s, co) = a.det_sin_cos();
                add(
                    add(c, scaled(k, rise * a)),
                    add(scaled(u, r * co), scaled(v, r * s)),
                )
            })
            .collect()
    }

    /// The point a fraction `f` of the way along the helix `h` places, from its own frame.
    fn placed_at(h: &HelixPlacement, f: f64) -> [f64; 3] {
        let row = |i: usize| [h.matrix[i][0], h.matrix[i][1], h.matrix[i][2]];
        let sense = if h.right_handed { 1.0 } else { -1.0 };
        let (s, c) = (sense * std::f64::consts::TAU * h.turns * f).det_sin_cos();
        let r = h.radius_start + (h.radius_end - h.radius_start) * f;
        add(
            row(3),
            add(
                add(scaled(row(0), r * c), scaled(row(1), r * s)),
                scaled(row(2), h.height * f),
            ),
        )
    }

    /// 1.37 turns at uneven steps, as an equation curve's points come.
    fn uneven_angles(from: f64, to: f64) -> Vec<f64> {
        (0..=60)
            .map(|i| from + (to - from) * (f64::from(i) / 60.0).det_powf(1.3))
            .collect()
    }

    #[test]
    fn points_on_a_helix_give_it_from_the_first_to_the_last() {
        let tau = std::f64::consts::TAU;
        let k = unit([0.3, -0.2, 1.0]).unwrap();
        let c = [5.0, -7.0, 2.0];
        // (rise per radian, angles): anticlockwise rising and clockwise falling are right-handed,
        // anticlockwise falling and clockwise rising left-handed.
        for (rise, from, to, right_handed) in [
            (4.0 / tau, 0.3, 0.3 + 1.37 * tau, true),
            (4.0 / tau, 0.3 + 1.37 * tau, 0.3, true),
            (-4.0 / tau, 0.3, 0.3 + 1.37 * tau, false),
            (-4.0 / tau, 0.3 + 1.37 * tau, 0.3, false),
        ] {
            let angles = uneven_angles(from, to);
            let points = helix_points(c, k, 30.0, rise, &angles);
            let h = helix_through(&points, 1e-9).unwrap();
            assert_eq!(h.right_handed, right_handed, "{rise} {from}");
            assert!(
                near(h.radius_start, 30.0) && near(h.radius_end, 30.0),
                "{h:?}"
            );
            assert!(
                near(h.turns, 1.37) && near(h.pitch, 4.0) && near(h.height, 1.37 * 4.0),
                "{h:?}"
            );
            assert!(
                near3(h.start, points[0]) && near3(h.end, points[60]),
                "{h:?}"
            );
            for (p, a) in points.iter().zip(&angles) {
                let along = placed_at(&h, (a - from) / (to - from));
                assert!(
                    dot(sub(along, *p), sub(along, *p)).sqrt() < 1e-9,
                    "{p:?} {along:?}"
                );
            }
        }
    }

    #[test]
    fn points_off_a_helix_give_none() {
        let tau = std::f64::consts::TAU;
        let (c, k) = ([0.0; 3], [0.0, 0.0, 1.0]);
        let angles = uneven_angles(0.0, 1.37 * tau);
        let helix = helix_points(c, k, 30.0, 4.0 / tau, &angles);
        assert!(helix_through(&helix, 1e-9).is_some());
        // One point 1e-3 off: not within 1e-6, within 1e-2.
        let mut moved = helix.clone();
        moved[20][0] += 1e-3;
        assert!(helix_through(&moved, 1e-6).is_none());
        assert!(helix_through(&moved, 1e-2).is_some());
        // A conical helix, a circle that does not rise, a straight line, a planar wave.
        let cone: Vec<[f64; 3]> = angles
            .iter()
            .zip(&helix)
            .map(|(a, p)| {
                let grow = 1.0 + 0.01 * a;
                [p[0] * grow, p[1] * grow, p[2]]
            })
            .collect();
        assert!(helix_through(&cone, 1e-6).is_none());
        let circle: Vec<[f64; 3]> = helix.iter().map(|p| [p[0], p[1], 0.0]).collect();
        assert!(helix_through(&circle, 1e-6).is_none());
        let line: Vec<[f64; 3]> = (0..20)
            .map(|i| [f64::from(i), 2.0 * f64::from(i), 0.5])
            .collect();
        assert!(helix_through(&line, 1e-6).is_none());
        let wave: Vec<[f64; 3]> = (0..40)
            .map(|i| [f64::from(i), (f64::from(i) * 0.3).det_sin(), 0.0])
            .collect();
        assert!(helix_through(&wave, 1e-6).is_none());
        // Going back over itself.
        let mut back = helix.clone();
        back.swap(10, 11);
        assert!(helix_through(&back, 1e-6).is_none());
    }

    #[test]
    fn a_helix_s_screw_motion_and_axis_and_its_sized_tolerance() {
        let tau = std::f64::consts::TAU;
        let k = [0.0, 0.0, 1.0];
        let angles = uneven_angles(0.0, 1.37 * tau);
        // Left-handed about +z rising: right-handed about -z, falling 4 along it per turn.
        let left = helix_points([0.0; 3], k, 30.0, -4.0 / tau, &angles);
        let h = helix_through_sized(&left, 1e-9, 1e-12).unwrap();
        let (origin, axis, pitch, turns) = screw_motion(&h);
        assert!(
            near3(axis, [0.0, 0.0, 1.0]) && near(pitch, -4.0) && near(turns, 1.37),
            "{axis:?} {pitch} {turns}"
        );
        assert!(near(origin[0], 0.0) && near(origin[1], 0.0));
        let right = helix_points([0.0; 3], k, 30.0, 4.0 / tau, &angles);
        let (_, axis, pitch, _) = screw_motion(&helix_through_sized(&right, 1e-9, 1e-12).unwrap());
        assert!(
            near3(axis, [0.0, 0.0, 1.0]) && near(pitch, 4.0),
            "{axis:?} {pitch}"
        );
        assert!(along_axis([0.0, 0.0, -3.0], axis, 1e-6));
        assert!(!along_axis([0.0, 1e-3, 1.0], axis, 1e-6));
        assert!(!along_axis([0.0; 3], axis, 1e-6));
        // Read back a hair off, the axis is the direction given, the way it was read.
        let read = [1e-9, 0.0, 2.0];
        for given in [[0.0, 0.0, 3.0], [0.0, 0.0, -3.0]] {
            assert_eq!(direction_as_axis(given, read, 1e-6), Some([0.0, 0.0, 1.0]));
        }
        assert_eq!(direction_as_axis([0.0, 1e-3, 1.0], read, 1e-6), None);
        // One point 1e-3 off, in points 60 across: within 1e-3 of their size, not 1e-6.
        let mut moved = right.clone();
        moved[20][0] += 1e-3;
        assert!(helix_through_sized(&moved, 1e-6, 1e-9).is_none());
        assert!(helix_through_sized(&moved, 1e-3, 1e-9).is_some());
        assert!(helix_through_sized(&[[f64::NAN; 3]; 10], 1e-6, 1e-9).is_none());
    }

    #[test]
    fn a_helix_is_found_at_any_size() {
        let tau = std::f64::consts::TAU;
        let k = unit([0.3, -0.2, 1.0]).unwrap();
        for scale in [1.0, 1e-3, 1e5, 1e7] {
            let (r, pitch) = (30.0 * scale, 4.0 * scale);
            let points = helix_points([0.0; 3], k, r, pitch / tau, &uneven_angles(0.0, 1.37 * tau));
            let h = helix_through_sized(&points, 1e-9, 1e-12).unwrap_or_else(|| panic!("{scale}"));
            assert!(
                (h.radius_start / r - 1.0).abs() < 1e-8 && (h.pitch / pitch - 1.0).abs() < 1e-8,
                "{scale} {h:?}"
            );
        }
    }

    #[test]
    fn a_screw_carries_a_point_along_its_helix() {
        let tau = std::f64::consts::TAU;
        for (rise, from, to) in [(0.7, 0.0, 9.0), (0.7, 9.0, 0.0), (-0.7, 0.0, 9.0)] {
            let angles = uneven_angles(from, to);
            let points = helix_points([5.0, -7.0, 2.0], [0.0, 0.0, 1.0], 30.0, rise, &angles);
            let (origin, axis, pitch, _) = screw_motion(&helix_through(&points, 1e-9).unwrap());
            assert!(near(pitch.abs(), 0.7 * tau), "{pitch}");
            // Along the helix from the first point, the way its points run.
            let (s, c) = from.det_sin_cos();
            let way = (to - from).signum();
            let k = [0.0, 0.0, 1.0];
            let (u, v) = (
                angle_reference(k).unwrap(),
                cross(k, angle_reference(k).unwrap()),
            );
            let want = add(
                add(scaled(u, -30.0 * s * way), scaled(v, 30.0 * c * way)),
                scaled(k, rise * way),
            );
            let got = screw_tangent(points[0], origin, axis, pitch);
            assert!(
                along_axis(got, want, 1e-9) && dot(got, want) > 0.0,
                "{got:?} {want:?}"
            );
        }
    }

    #[test]
    fn turns_a_hair_off_a_whole_number_are_that_number() {
        // The farther point goes 2π · 5 along and 4 up in a turn: 31.67 mm.
        let (origin, axis, pitch) = ([1.0, 2.0, 3.0], [0.0, 0.0, 2.0], 4.0);
        let points = [[4.0, 2.0, 3.0], [1.0, 7.0, 9.0]];
        let turn = (std::f64::consts::TAU * 5.0).det_hypot(4.0);
        let made = |t: f64| whole_turns(t, &points, origin, axis, pitch, 4e-5);
        for whole in [1.0, 2.0, 7.0] {
            for off in [0.0, 1e-12, -1e-12, 3.9e-5 / turn, -3.9e-5 / turn] {
                assert_eq!(made(whole + off), whole, "{whole} {off}");
            }
            for off in [4.1e-5 / turn, -4.1e-5 / turn, 0.25, -0.25] {
                assert_eq!(made(whole + off), whole + off, "{whole} {off}");
            }
        }
        // No whole turn to round to.
        for t in [1e-9, 1e-3, 0.4999, -1.0] {
            assert_eq!(made(t), t);
        }
        // A falling helix alike; nothing to judge by, or no motion, leaves the turns as given.
        let off = 1.0 - 1e-12;
        assert_eq!(whole_turns(off, &points, origin, axis, -pitch, 4e-5), 1.0);
        assert_eq!(whole_turns(off, &[], origin, axis, pitch, 4e-5), off);
        assert_eq!(
            whole_turns(off, &points, origin, [0.0; 3], pitch, 4e-5),
            off
        );
        assert_eq!(whole_turns(off, &points, origin, axis, f64::NAN, 4e-5), off);
        let lost = [[f64::NAN; 3], points[0]];
        assert_eq!(whole_turns(off, &lost, origin, axis, pitch, 4e-5), off);
        assert!(made(f64::NAN).is_nan());
        assert!(made(f64::INFINITY).is_infinite());
    }

    #[test]
    fn a_plane_square_to_a_tangent_turns_with_it() {
        let (rise, z) = (0.02_f64, [0.0, 0.0, 1.0]);
        let at = [30.0, 5.0, -2.0];
        // The plane whose point (3, -4) is `at`.
        let level = |t: [f64; 3]| {
            let x = unit(cross(z, t)).unwrap();
            let y = cross(unit(t).unwrap(), x);
            [add(at, add(scaled(x, -3.0), scaled(y, 4.0))), x, y]
        };
        let yaw = 0.03_f64;
        let drawn = [-yaw.det_sin(), yaw.det_cos(), rise];
        let tangent = [0.0, 1.0, rise];
        let got = turned_with_tangent(level(drawn), at, drawn, tangent, z).unwrap();
        for (g, want) in got.iter().zip(level(tangent)) {
            for (a, b) in g.iter().zip(want) {
                assert!((a - b).abs() < 1e-13, "{got:?}");
            }
        }
        // A plane that is not square to the drawn tangent is not one made from it.
        assert!(turned_with_tangent(level(tangent), at, drawn, tangent, z).is_none());
        assert!(turned_with_tangent(level(drawn), at, drawn, z, z).is_none());
        assert!(turned_with_tangent(level(drawn), at, drawn, [0.0; 3], z).is_none());
        assert!(turned_with_tangent(level(drawn), at, drawn, [f64::NAN; 3], z).is_none());
        assert!(turned_with_tangent([[0.0; 3]; 3], at, drawn, tangent, z).is_none());
    }

    #[test]
    fn hostile_points_give_none() {
        let tau = std::f64::consts::TAU;
        let helix = helix_points(
            [0.0; 3],
            [0.0, 0.0, 1.0],
            30.0,
            4.0 / tau,
            &uneven_angles(0.0, 1.37 * tau),
        );
        assert!(helix_through(&helix[..7], 1e-6).is_none());
        assert!(helix_through(&[], 1e-6).is_none());
        for tol in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(helix_through(&helix, tol).is_none(), "{tol}");
        }
        for bad in [f64::NAN, f64::INFINITY, 1e10] {
            let mut p = helix.clone();
            p[3][1] = bad;
            assert!(helix_through(&p, 1e-6).is_none(), "{bad}");
        }
        assert!(helix_through(&[[1.0, 2.0, 3.0]; 20], 1e-6).is_none());
        let mut twice = helix.clone();
        twice[5] = twice[4];
        assert!(helix_through(&twice, 1e-6).is_none());
    }
}
