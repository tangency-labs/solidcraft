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

use cad_values::Vec3;

use crate::axis_geom::Orbit;
use crate::det::DetMath;
use crate::vec_geom::Vec3Geom;
use crate::vector::{add, cross, dot, scaled, sub, unit};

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

/// The directions at zero and a quarter turn about the helix surface's unit axis.
#[must_use]
pub fn angle_axes(axis: [f64; 3]) -> Option<[[f64; 3]; 2]> {
    let x = angle_reference(axis)?;
    Some([x, cross(axis, x)])
}

/// A coil's start angle is measured from the projection of its local X, even when
/// another component supplies the axis. Within a microradian of X or −X the coil
/// uses the axis's own perpendicular instead.
#[must_use]
pub fn coil_angle_axes(axis: Vec3) -> Option<[Vec3; 2]> {
    let k = axis.normalized()?;
    if k.cross(Vec3::X).len() > 1e-6 {
        let orbit = Orbit::of(Vec3::X, Vec3::ZERO, k)?;
        Some([orbit.x, orbit.y])
    } else {
        let x = k.any_perp();
        Some([x, k.cross(x)])
    }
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
    let [x_ref, y_ref] = angle_axes(k).ok_or(HelixRefusal::Surface)?;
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
    fn a_coil_projects_local_x_while_a_helix_uses_the_least_aligned_axis() {
        let axis = Vec3::new(3.0, 0.0, 4.0);
        let [x, y] = coil_angle_axes(axis).unwrap();
        assert!(near3(x.into(), [0.8, 0.0, -0.6]));
        assert!(near3(y.into(), [0.0, 1.0, 0.0]));
        let [x, y] = angle_axes([0.6, 0.0, 0.8]).unwrap();
        assert!(near3(x, [0.0, 1.0, 0.0]));
        assert!(near3(y, [-0.8, 0.0, 0.6]));
        assert_eq!(coil_angle_axes(Vec3::X), Some([Vec3::Z, -Vec3::Y]));
        assert_eq!(coil_angle_axes(-Vec3::X), Some([-Vec3::Z, -Vec3::Y]));
        assert_eq!(coil_angle_axes(Vec3::ZERO), None);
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
}
