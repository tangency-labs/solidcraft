//! The inputs of sweeps and lofts ([`crate::Modelling::sweep`], [`crate::Modelling::loft`]):
//! paths as plain data, how the profile turns along them, how guide rails reshape it.

use cad_values::Vec3;

use crate::KernelError;

/// How the profile turns as it follows a sweep path.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum SweepOrientation {
    /// Square to the path, turned along it by a rotation-minimising frame.
    #[default]
    Perpendicular,
    /// As drawn: the profile only moves along the path, never turning.
    Parallel,
    /// Square to the path, its turn about the path fixed by a direction: the direction's
    /// projection onto the profile's plane stays where it was at the start.
    Direction(Vec3),
    /// Square to the path and at a fixed angle to the faces it lies on: the profile is placed at
    /// these stations, one list for each stretch of the path between its corners, and keeps its
    /// place in their frames. Made for one path by the kernel (`sweep_over_faces`).
    Stations(Vec<Vec<SweepStation>>),
}

/// A station of a sweep over the faces its path lies on, with its maths (`cad_geom`'s). One type
/// for every kernel and application.
pub use cad_geom::normal_frames::SweepStation;

/// How guide rails reshape the profile at each station.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum RailFit {
    /// The profile grows or shrinks evenly with its distance across to the rail (between the
    /// two rails).
    #[default]
    Scale,
    /// The profile stretches only across to the rail (between the rails), keeping its size the
    /// other way.
    Stretch,
    /// A loft along three or more rails as it was made before its stations were kept on the rails
    /// beside a section that is not square to the loft: they lean there, and the walls tilt off
    /// the section. Only for lofts in designs saved then, to keep their shape. Three or more rails
    /// fix the size both ways; with fewer this is [`RailFit::Scale`].
    LeaningWarp,
}

/// A rational Bézier span in space: 2 to 10 homogeneous control points `[x·w, y·w, z·w, w]`
/// with positive weights, on 0…1, with its maths (point, derivative, length, polyline). One type
/// for every kernel and application.
pub use cad_geom::bezier::SpaceBezier;

/// A 3D path segment of a sweep: a line, an arc, a sketch curve on its plane, or a rational
/// Bézier span, with its maths (ends, directions, length, points along it). One type for every
/// kernel and application.
pub use cad_geom::path::PathSpan;

/// One curve of a [`PointPath`], in the path's direction of travel.
#[derive(Clone, Debug, PartialEq)]
pub enum PointPiece {
    /// Points joined by straight lines.
    Polyline(Vec<Vec3>),
    /// A drawn 3D spline: the centripetal Catmull–Rom spline through `fit`, from its last fit
    /// point back to its first when `reversed`.
    Spline {
        /// The points it passes through.
        fit: Vec<Vec3>,
        /// Whether it runs from the last point to the first.
        reversed: bool,
    },
    /// A curve held exactly as path segments end to end.
    Spans(Vec<PathSpan>),
}

impl PointPiece {
    /// The piece the other way round.
    #[must_use]
    pub fn reversed(self) -> PointPiece {
        match self {
            PointPiece::Polyline(mut pts) => {
                pts.reverse();
                PointPiece::Polyline(pts)
            }
            PointPiece::Spline { fit, reversed } => PointPiece::Spline { fit, reversed: !reversed },
            PointPiece::Spans(spans) => PointPiece::Spans(spans.iter().rev().map(PathSpan::reversed).collect()),
        }
    }
}

/// How far apart (mm) the ends of two sketch curves of a path may be and still meet: a projected
/// or linked curve is only that close to the one it meets.
pub const PATH_JOIN: f64 = 1e-3;

/// A sweep path through 3D sketch curves: its pieces end to end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PointPath {
    /// The pieces, each starting where the one before ends.
    pub pieces: Vec<PointPiece>,
}

impl PointPath {
    /// A path of one polyline.
    #[must_use]
    pub fn polyline(pts: Vec<Vec3>) -> PointPath {
        PointPath { pieces: vec![PointPiece::Polyline(pts)] }
    }
}

/// Sweep options beyond following the path: the profile's turn, a lean at the start, a twist about the path over its
/// length (radians, right hand about the direction of travel), its size at the end (about the
/// path's start), and one or two guide rails (polylines from the end nearest the profile) with
/// how they reshape it. The default is a plain sweep.
#[derive(Clone, Debug, PartialEq)]
pub struct SweepOptions {
    /// How the profile turns along the path.
    pub orientation: SweepOrientation,
    /// How far the profile is turned about the path where it starts, before anything else
    /// (radians, right hand about the direction of travel).
    pub lean: f64,
    /// The twist over the path's length, radians.
    pub twist: f64,
    /// The profile's size at the end.
    pub scale: f64,
    /// Guide rails.
    pub rails: Vec<Vec<Vec3>>,
    /// How the rails reshape the profile.
    pub rail_fit: RailFit,
}

impl Default for SweepOptions {
    fn default() -> Self {
        SweepOptions { orientation: SweepOrientation::Perpendicular, lean: 0.0, twist: 0.0, scale: 1.0, rails: Vec::new(), rail_fit: RailFit::Scale }
    }
}

/// The length of `v` (`cad_geom`'s).
fn length(v: Vec3) -> f64 {
    cad_geom::vector::length(v.into())
}

/// Whether a guide rail is 2 to [`SweepOptions::MAX_RAIL_POINTS`] finite points (each within 1e9
/// of the origin) with at least two of them apart: a rail a sweep can follow.
fn rail_ok(rail: &[Vec3]) -> bool {
    if rail.len() < 2 || rail.len() > SweepOptions::MAX_RAIL_POINTS {
        return false;
    }
    if !rail.iter().all(|p| p.is_finite() && p.x.abs() < 1e9 && p.y.abs() < 1e9 && p.z.abs() < 1e9) {
        return false;
    }
    let first = rail[0];
    rail.iter().any(|p| length(*p - first) > 1e-9)
}

impl SweepOptions {
    /// The most twist accepted: 50 turns (radians). A twisted sweep is skinned through one section
    /// per degree it turns, and at most 2048 of them, so past 5.7 turns the sections stand farther
    /// apart, `h` radians. An estimate, not a proved bound, of how far the walls stray from the true
    /// twist at `r` from the path is `5/192 r h^4`: 2e-5 of `r` at 50 turns, 1 um on a profile
    /// reaching 50 mm. The volume is then about 2e-6 of itself off. Along curved faces the stations
    /// stand up to twice as far apart, and the walls are then up to 16 times as far off.
    pub const MAX_TWIST: f64 = 50.0 * std::f64::consts::TAU;
    /// The most the profile may be turned at the path's start: a whole turn (radians).
    pub const MAX_LEAN: f64 = std::f64::consts::TAU;
    /// The smallest end scale accepted.
    pub const MIN_SCALE: f64 = 0.01;
    /// The largest end scale accepted.
    pub const MAX_SCALE: f64 = 100.0;
    /// Most points of one guide rail.
    pub const MAX_RAIL_POINTS: usize = 100_000;
    /// Most stations of one stretch of a path that lies on faces.
    pub const MAX_STATIONS: usize = 4096;

    /// A plain sweep: the options change nothing.
    pub fn is_default(&self) -> bool {
        *self == SweepOptions::default()
    }

    /// Whether the profile changes along the path (it twists, scales or follows rails).
    pub fn varies(&self) -> bool {
        self.twist != 0.0 || self.scale != 1.0 || !self.rails.is_empty()
    }

    /// Whether the profile's turn about the path is set from outside it, by a direction or the
    /// faces the path lies on.
    pub fn is_placed(&self) -> bool {
        matches!(self.orientation, SweepOrientation::Direction(_) | SweepOrientation::Stations(_))
    }

    /// Refuses options out of range: a twist beyond [`Self::MAX_TWIST`], a scale outside
    /// [`Self::MIN_SCALE`]…[`Self::MAX_SCALE`], a direction that is not finite or has no length,
    /// a lean of more than a turn or without a direction or faces, stations that are not places
    /// along a path, more than two rails, a rail that is not 2…100000 finite points along its length, and rails
    /// with any other orientation, a twist or an end scale.
    ///
    /// # Errors
    /// [`KernelError::Invalid`] naming the option out of range.
    pub fn check(&self) -> Result<(), KernelError> {
        if !(self.twist.is_finite() && self.twist.abs() <= Self::MAX_TWIST) {
            return Err(KernelError::Invalid("the sweep twist must be within 50 turns (18000 deg)".into()));
        }
        if !(self.scale.is_finite() && (Self::MIN_SCALE..=Self::MAX_SCALE).contains(&self.scale)) {
            return Err(KernelError::Invalid("the sweep end scale must be between 0.01 and 100".into()));
        }
        if !(self.lean.is_finite() && self.lean.abs() <= Self::MAX_LEAN) {
            return Err(KernelError::Invalid("the sweep's angle to the faces must be within a whole turn (360 deg)".into()));
        }
        if self.lean != 0.0 && !self.is_placed() {
            return Err(KernelError::Invalid("the sweep's angle at the start needs an orientation by a direction or by faces".into()));
        }
        if let SweepOrientation::Stations(runs) = &self.orientation
            && !(runs.iter().all(|r| (2..=Self::MAX_STATIONS).contains(&r.len()) && r.iter().all(|s| s.frame().is_some() && s.at.is_finite())))
        {
            return Err(KernelError::Invalid("the sweep's stations on the faces are out of range".into()));
        }
        if let SweepOrientation::Direction(d) = self.orientation
            && !(d.is_finite() && length(d) > 1e-9 && length(d) < 1e9)
        {
            return Err(KernelError::Invalid("the sweep orientation direction must be a finite, non-zero vector".into()));
        }
        if self.rails.len() > 2 {
            return Err(KernelError::Invalid("a sweep takes one or two guide rails".into()));
        }
        if !self.rails.iter().all(|r| rail_ok(r)) {
            return Err(KernelError::Invalid("a guide rail needs 2…100000 finite points along its length".into()));
        }
        if !self.rails.is_empty()
            && (self.orientation != SweepOrientation::Perpendicular || self.lean != 0.0 || self.twist != 0.0 || self.scale != 1.0)
        {
            return Err(KernelError::Invalid(
                "guide rails set the profile's turn and size along the path: leave the orientation, twist and end scale at their defaults".into(),
            ));
        }
        Ok(())
    }
}

/// A helical sweep: `turns` revolutions about `axis` through `origin` (right-handed), rising
/// `pitch` per turn, the profile keeping its attitude to the axis as a screw motion does. With a
/// `law`, the profile moves off the axis as it turns (piecewise linear through its (turn,
/// offset) pairs), and `continuous_flanks` joins the spline walls across cylinder seams. With
/// `pitches`, the pitch changes along the turns instead, and the turns must stay clear of each
/// other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Helix<'a> {
    /// A point on the axis.
    pub origin: Vec3,
    /// The axis.
    pub axis: Vec3,
    /// The rise per turn (with `pitches`, the first of them).
    pub pitch: f64,
    /// A pitch that changes along the turns, in place of `pitch`: linear between these (turn,
    /// pitch) pairs, held before the first and after the last. Not together with `law`.
    pub pitches: Option<&'a [(f64, f64)]>,
    /// How many turns.
    pub turns: f64,
    /// The radial law, if the profile moves off the axis.
    pub law: Option<&'a [(f64, f64)]>,
    /// With a law: spline walls joined across cylinder seams.
    pub continuous_flanks: bool,
}

/// A rigid motion a solid is carried along for its swept volume ([`crate::Modelling::swept_volume`]):
/// a slide, a turn, or a screw, each at a steady rate from where the body is to where the motion
/// ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SolidMotion {
    /// A slide along a straight line by `by`, without turning.
    Slide {
        /// The move from start to end.
        by: Vec3,
    },
    /// A turn by `angle` radians, right-handed about the line through `point` along `axis`,
    /// up to a whole turn.
    Turn {
        /// A point on the axis.
        point: Vec3,
        /// The axis (any length but none).
        axis: Vec3,
        /// The turn, radians.
        angle: f64,
    },
    /// A screw: a turn by `angle` radians (any number of turns) about the line through `point`
    /// along `axis`, rising `rise` along it over the whole motion.
    Screw {
        /// A point on the axis.
        point: Vec3,
        /// The axis (any length but none).
        axis: Vec3,
        /// The turn, radians.
        angle: f64,
        /// The rise along the axis.
        rise: f64,
    },
}
