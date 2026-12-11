//! The sweep of a profile along a path of lines and arcs, turning with it, built exactly
//! piece by piece: each segment swept on its own (a line by the linear sweep, an arc by
//! the rotational sweep, so every wall keeps the analytic kind those sweeps give it),
//! the profile carried by the rigid motion from each segment to the next, the walls
//! sewn along the sections they share, and the ends capped on request. The segments
//! are checked to make one path ([`segments_join`]) whoever builds them.
//! TODO(d0b44726f): an arc profile's walls keep the circle class of
//! [`crate::curve::ellipse::Ellipse::arc`], at bound 0 by its label until the rebase
//! onto d0b44726f proves it (`implicit::curve_on_quadrics`).
//!
//! Not upstream: SolidCraft's `piecewise` sweep (with `turned`, `Rigid`, `Segment` and
//! `carried`). The path's segments come from [`crate::curve::path::path_as_segments`].
//! Deviations: none (no upstream counterpart). No recursion.

use std::f64::consts::{PI, TAU};

use crate::curve::arc::frame_error;
use crate::curve::curve::{Curve, CurveKind};
use crate::curve::path::{
    profile_square_to, rotation, rotation_error, segments_close, segments_join, PathPiece,
    PathShape, PathTolerances, Segment,
};
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::certified::{gamma, unit, unit_error, unit_error_of, Bounded, Verdict};
use crate::geom::tol::USE_DEFAULT;
use crate::geom::vector3d::{Point3, Vec3};
use crate::kernel::Kernel;
use crate::math::{det, Transform};
use crate::sweep::api_brep::{
    create_linear_sweep, create_rotational_sweep, create_rotational_sweep_at_scale,
};
use crate::sweep::rotational_sweep_geometry::{cover_axis_chords, omitted_corner_band};
use crate::topology::brep::p1 as brep_p1;
use crate::topology::brep::p2::ArenaNotifyState;
use crate::topology::brep::p3::new_brep;
use crate::topology::brep::p5::{
    stitch_and_orient, stitch_and_orient_open, StitchAndOrientOptions,
};
use crate::topology::brep::p7::copy_faces;
use crate::topology::brep::p8::{create_planar_faces_with_3d_curves, FaceBuildEnv};
use crate::topology::topology_traverser::Marks;
use crate::topology::{Brep, FaceId};

const OP: &str = "sweep::segments::sweep_along_segments";

/// The motion `m` carried the fraction `f` (`0` to `1`) along segment `g`: moved by
/// that fraction of a line, turned by that fraction of an arc's turn.
fn carry(g: &Segment, m: &Axis2Placement, f: f64) -> Axis2Placement {
    let mut out = *m;
    match *g {
        Segment::Arc {
            centre,
            axis,
            angle,
            ..
        } => out.rotate_about_axis_at_point(angle * f, centre, axis),
        Segment::Line { start, end } => out.translate((end - start) * f),
    }
    out
}

/// Copies of the profile's curves carried by `m`.
fn carried(k: &Kernel, profile: &[Curve], m: &Axis2Placement) -> Result<Vec<Curve>> {
    let mut out = Vec::new();
    for c in profile {
        let mut copy = c.clone();
        copy.transform(k, m, None)?;
        out.push(copy);
    }
    Ok(out)
}

/// Runs `f` with a face-construction environment whose faces are known by their arena
/// identity (as the sweeps' caps and loft faces are built).
pub fn build_faces<T>(
    b: &mut Brep,
    f: impl FnOnce(&mut Brep, &mut FaceBuildEnv<'_, '_>) -> T,
) -> T {
    let mut state = ArenaNotifyState::new(b);
    let mut env = state.env(None);
    let key_of = env.key_of;
    let this_face = |f: FaceId| key_of(EntityRef::Face(f));
    let mut marks = Marks::default();
    let mut fenv = FaceBuildEnv {
        env: &mut env,
        marks: &mut marks,
        this_face: &this_face,
    };
    f(b, &mut fenv)
}

/// The motions that place a profile at the start, half way along and at the end of a
/// straight sweep along the unit `direction` for `distance`: moves by
/// `direction * (distance * j / 2)`.
#[must_use]
pub fn line_placements(direction: Vec3, distance: f64) -> [Transform; 3] {
    let at = |j: u32| Transform::translation(direction * (distance * 0.5 * f64::from(j)));
    [at(0), at(1), at(2)]
}

/// The motions that place a profile at the start, half way and at the end of a turn of
/// `angle_deg` degrees right-handed about `axis` (any length) through `centre`
/// ([`rotation`]).
///
/// # Errors
///
/// `InvalidInput` for an axis not finite or without a length.
pub fn turn_placements(centre: Point3, axis: Vec3, angle_deg: f64) -> Result<[Transform; 3]> {
    if unit(axis).is_none() {
        return Err(SolidError::invalid_input(
            "sweep::segments::turn_placements",
            "an axis without a length",
        ));
    }
    let turn = angle_deg * PI / 180.0;
    let at = |j: u32| Transform::of_placement(&rotation(centre, axis, turn * 0.5 * f64::from(j)));
    Ok([at(0), at(1), at(2)])
}

/// A section reaching past the axis of an arc of its path ([`section_past_corner`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PastCorner {
    /// The arc's index in the path.
    pub segment: usize,
    /// How far in from the path the section reaches where the arc starts, toward the arc's
    /// axis: the arc's radius and as far again as the section passes the axis.
    pub reach: f64,
    /// The arc's radius.
    pub radius: f64,
}

const OP_PAST: &str = "sweep::segments::section_past_corner";

/// A point of a section on its way along the path, with the bound on its distance from where
/// the exact motion puts it.
#[derive(Clone, Copy)]
struct Carried {
    at: Point3,
    bound: f64,
}

impl Carried {
    /// Carried along segment `g` as [`carry`] moves the profile: an arc turns it about its
    /// axis, adding [`rotation_error`] (the motion is rigid, so the error carried in keeps its
    /// size); a line moves it by `end - start`, the difference and the sum rounding once per
    /// component each, `gamma_1` of the difference's and the sum's size (`sqrt 3 < 2` to the
    /// vector).
    fn along(self, g: &Segment) -> Self {
        match *g {
            Segment::Arc {
                centre,
                axis,
                angle,
                ..
            } => {
                let w = (self.at - centre).length() * (1.0 + gamma(5));
                Self {
                    at: rotation(centre, axis, angle).transform_point(self.at),
                    bound: self.bound + rotation_error(centre, w),
                }
            }
            Segment::Line { start, end } => {
                let d = end - start;
                let at = self.at + d;
                Self {
                    at,
                    bound: self.bound + 2.0 * gamma(1) * (at.length() + 2.0 * d.length()),
                }
            }
        }
    }

    /// A direction (a point about the origin) carried by the turns of `g` only, as
    /// [`Self::along`] carries a point.
    fn turned(self, g: &Segment) -> Self {
        match *g {
            Segment::Arc { axis, angle, .. } => Self {
                at: rotation(Point3::ZERO, axis, angle).transform_point(self.at),
                bound: self.bound
                    + rotation_error(Point3::ZERO, self.at.length() * (1.0 + gamma(5))),
            },
            Segment::Line { .. } => self,
        }
    }
}

/// A piece of the section as [`section_past_corner`] tests it: a line by its two ends, an
/// arc by its circle's centre and axes (any point of the arc then from those).
enum Witness {
    /// A line's two ends.
    Ends([Carried; 2]),
    /// An arc: its centre, the x and y axes of its circle's placement, its radius and its
    /// angles.
    Arc {
        centre: Carried,
        x: Carried,
        y: Carried,
        radius: f64,
        angles: [f64; 2],
    },
}

impl Witness {
    /// Carried along segment `g`.
    fn along(&self, g: &Segment) -> Self {
        match self {
            Self::Ends(e) => Self::Ends(e.map(|c| c.along(g))),
            Self::Arc {
                centre,
                x,
                y,
                radius,
                angles,
            } => Self::Arc {
                centre: centre.along(g),
                x: x.turned(g),
                y: y.turned(g),
                radius: *radius,
                angles: *angles,
            },
        }
    }

    /// Its points to test against the unit `outward` radial of an arc of the path: a line's
    /// ends (its extremes along any direction); an arc's ends and, where it lies inside the
    /// arc, its point furthest in, at `t = atan2(-y . o, -x . o)` (any `t` gives a point of the
    /// arc, so `t` needs no bound). Each with its bound: the centre's, the axes' times the
    /// radius, and the point's own products and sums as
    /// [`crate::curve::arc::ArcDefinition::point_at_bounded`] counts them.
    fn points(&self, outward: Vec3) -> Vec<Carried> {
        match self {
            Self::Ends(e) => e.to_vec(),
            Self::Arc {
                centre,
                x,
                y,
                radius,
                angles: [start, end],
            } => {
                let r = radius.abs();
                let t = det::atan2(-y.at.dot(outward), -x.at.dot(outward));
                let t = start + (t - start).rem_euclid(TAU);
                let at = |t: f64| {
                    let c = centre.at;
                    let size = c.x.abs().max(c.y.abs()).max(c.z.abs()) + 2.0 * r;
                    Carried {
                        at: c + x.at * (radius * det::cos(t)) + y.at * (radius * det::sin(t)),
                        bound: centre.bound
                            + r * (x.bound + y.bound)
                            + (2.0 * gamma(4) * size + 2.0 * gamma(3) * r) * (1.0 + gamma(2)),
                    }
                };
                let mut out = vec![at(*start), at(*end)];
                if t < *end {
                    out.push(at(t));
                }
                out
            }
        }
    }
}

/// The unit direction the path of `segments` leaves its start in, for the section's square
/// test; `None` for none or one without a length.
fn leaving(segments: &[Segment]) -> Option<Vec3> {
    match *segments.first()? {
        Segment::Line { start, end } => unit(end - start),
        Segment::Arc {
            start,
            centre,
            axis,
            ..
        } => unit(unit(axis)?.cross(start - centre)),
    }
}

/// The first arc of the path of `segments` whose axis `section`, carried along the path as
/// [`sweep_along_segments`] carries the profile (from where it lies, each line moving it and
/// each arc turning it about its axis), is proved to pass by more than the arc's omitted
/// corner band ([`omitted_corner_band`] of its radius, as the sweep takes it: how near the
/// axis a closed path's sweep still takes a point as on it, and the least a point past the
/// axis must be for this to say so on any path), with how far in the section reaches there
/// and the arc's radius; `None` when none is (a section reaching the axis, or within its band
/// and the rounding bound of it, is not past). Only for a section lying square to the path
/// where it starts, to `square` ([`profile_square_to`]); `None` for any other.
///
/// Round such an arc the part of the square section past the axis turns backwards along the
/// path while the arc turns forwards: a point `d` in from a path of curvature `kappa` moves
/// along it at `1 - kappa d` times the path's speed (the tube's Jacobian), negative past the
/// centre. So it sweeps back through the walls either side, and the sweep bounds no solid.
/// That is the regularity of a pipe surface, `r kappa < 1` (Maekawa, Patrikalakis, Sakkalis
/// and Yu, *Analysis and applications of pipe surfaces*, CAGD 15, 1998), for each point of
/// the section.
///
/// The test is on points of the section ([`Witness::points`]: a line's ends, an arc's ends
/// and its point furthest in), carried along the path one segment at a time with their
/// rounding bounds ([`Carried::along`]). How far one passes the axis is its offset along the
/// arc's unit radial at the arc's start, negated, within the bound of that difference and dot
/// product (`gamma_1` per component of each difference, the unit radial within
/// [`unit_error_of`] of exact, `gamma_3` of the dot, `sqrt 3 < 2` from a component to a
/// vector). A section piece of another kind gives no point.
///
/// # Errors
///
/// Those of [`profile_square_to`] and [`crate::curve::arc::ArcDefinition::placement`];
/// [`SolidError::Cancelled`] when the kernel's job is cancelled (polled once a segment).
pub fn section_past_corner(
    k: &Kernel,
    section: &[PathPiece],
    segments: &[Segment],
    square: f64,
) -> Result<Option<PastCorner>> {
    let curves: Vec<Curve> = section.iter().map(|p| p.curve().clone()).collect();
    let Some(direction) = leaving(segments) else {
        return Ok(None);
    };
    if !profile_square_to(&curves, direction, square)?.is_yes() {
        return Ok(None);
    }
    let exact = |at: Point3| Carried { at, bound: 0.0 };
    let mut witnesses = Vec::new();
    for piece in section {
        if let Some(a) = piece.arc() {
            let frame = a.placement()?;
            let axis = |v: Vec3| Carried {
                at: v,
                bound: frame_error(),
            };
            witnesses.push(Witness::Arc {
                centre: exact(a.centre),
                x: axis(frame.x_axis()),
                y: axis(frame.y_axis()),
                radius: a.radius,
                angles: [a.start, a.end],
            });
        } else if let CurveKind::Line(l) = piece.curve().kind() {
            let e = l.ends_copy()?;
            witnesses.push(Witness::Ends([exact(e.start), exact(e.end)]));
        }
    }
    for (i, g) in segments.iter().enumerate() {
        k.check_cancelled(OP_PAST)?;
        if let Segment::Arc {
            start,
            centre,
            axis,
            ..
        } = *g
        {
            if let Some(past) = furthest_past(&witnesses, start, centre, axis) {
                return Ok(Some(PastCorner {
                    segment: i,
                    reach: past.radius + past.by,
                    radius: past.radius,
                }));
            }
        }
        witnesses = witnesses.iter().map(|w| w.along(g)).collect();
    }
    Ok(None)
}

/// Whether the path of `segments` lies square to `up`, each to within `tol` (the sine of the
/// angle): every line's direction across `up` (its cosine with `up` at most `tol`), every arc's
/// axis along it, either way (the sine between them at most `tol`). Along such a path a section
/// kept upright about `up` turns with the path about each arc's axis, as
/// [`sweep_along_segments`] turns it, so [`section_past_corner`] applies to it as it is. False
/// for an `up`, a line or an axis without a length, and for no segments.
#[must_use]
pub fn segments_square_to(segments: &[Segment], up: Vec3, tol: f64) -> bool {
    let Some(up) = unit(up) else {
        return false;
    };
    !segments.is_empty()
        && segments.iter().all(|g| match *g {
            Segment::Line { start, end } => {
                unit(end - start).is_some_and(|d| d.dot(up).abs() <= tol)
            }
            Segment::Arc { axis, .. } => unit(axis).is_some_and(|a| a.cross(up).length() <= tol),
        })
}

/// How far past the axis of an arc the section's furthest point is ([`furthest_past`]), with
/// the arc's radius.
struct Past {
    by: f64,
    radius: f64,
}

/// The point of `witnesses` (carried to the arc's start) furthest past the axis of the arc
/// from `start` about `axis` through `centre`, among those proved past it by more than the
/// arc's band; `None` when none is (or the arc has no axis or radius).
fn furthest_past(witnesses: &[Witness], start: Point3, centre: Point3, axis: Vec3) -> Option<Past> {
    let a = unit(axis)?;
    // the radial at the arc's start: start - centre less its part along the axis; its
    // components within gamma_1 of the difference, the axis's error and the dot's gamma_3
    // (twice, for the product and the subtraction)
    let w = start - centre;
    let along = w - a * w.dot(a);
    let radius = along.length();
    let outward = unit(along)?;
    let ew = 2.0 * w.length() * (gamma(1) + 2.0 * unit_error() + gamma(3));
    let eo = unit_error_of(ew, radius);
    let band = omitted_corner_band(w.length());
    let mut furthest: Option<f64> = None;
    for q in witnesses.iter().flat_map(|wi| wi.points(outward)) {
        let v = q.at - centre;
        let ev = q.bound + gamma(1) * v.length();
        let vl = v.length() + 2.0 * ev;
        let past = Bounded {
            value: -v.dot(outward),
            bound: 2.0 * ev + 2.0 * eo * vl + gamma(3) * vl * (1.0 + 2.0 * eo),
        };
        if past.above(band) == Verdict::Yes && furthest.is_none_or(|f| past.value > f) {
            furthest = Some(past.value);
        }
    }
    furthest.map(|by| Past { by, radius })
}

/// The profile swept along the path of `segments`, turning with it, exactly piece by
/// piece; capped at both ends with `cap`. With the motions that place the profile at
/// the path's start, half way along it and at its end. The segments must be proved to
/// make one path to `tol` ([`segments_join`]: each starting where the one before ends,
/// leaving in the direction it arrives in, every turn positive and at most a whole
/// one), whatever built them.
///
/// # Errors
///
/// `InvalidInput` for segments not proved to make one path; those of the sweeps, the
/// face copies, the caps and the stitch.
pub fn sweep_along_segments(
    k: &mut Kernel,
    profile: &[Curve],
    segments: &[Segment],
    cap: bool,
    tol: &PathTolerances,
) -> Result<(Brep, [Transform; 3])> {
    if segments_join(segments, tol) != PathShape::Is(()) {
        return Err(SolidError::invalid_input(
            OP,
            "segments not proved to make one path",
        ));
    }
    walls_along(
        k,
        profile,
        segments,
        if cap { Ends::Capped } else { Ends::Open },
    )
}

/// The profile swept round the closed path of `segments`, turning with it, exactly piece
/// by piece ([`sweep_along_segments`]): the walls close on each other where the path
/// closes, where the profile comes back onto itself, so there are no caps. With `solid`
/// the walls must close into a solid (a closed profile); without it they are sewn as a
/// sheet whose open profile's ends stay free. The segments must be proved to make one
/// closed path to `tol` ([`segments_close`]). A profile reaching an arc's axis turns
/// about it there: the walls of its edges on the axis close to that edge, and the wall
/// of an edge ending on it closes to a point, as in a rotational sweep. With the motions
/// that place the profile at the path's start, half way round and at its end (round the
/// whole loop, back at the start).
///
/// # Errors
///
/// `InvalidInput` for segments not proved to make one closed path, or round which the
/// carried frame does not come back to its start ([`frame_comes_back`]); those of the
/// sweeps, the face copies and the stitch.
pub fn sweep_round_closed_segments(
    k: &mut Kernel,
    profile: &[Curve],
    segments: &[Segment],
    solid: bool,
    tol: &PathTolerances,
) -> Result<(Brep, [Transform; 3])> {
    if segments_close(segments, tol) != PathShape::Is(()) {
        return Err(SolidError::invalid_input(
            OP,
            "segments not proved to make one closed path",
        ));
    }
    if !frame_comes_back(segments, tol) {
        return Err(SolidError::invalid_input(
            OP,
            "the frame carried round the closed path does not come back to its start",
        ));
    }
    walls_along(
        k,
        profile,
        segments,
        if solid {
            Ends::Closed
        } else {
            Ends::ClosedSheet
        },
    )
}

/// How far each axis of the frame carried round a closed path may end from where it
/// started: the closure the procedural sweep asks of a closed path's transported tangent
/// and normal (`docs/procedural-sweep.md` §3.1).
const FRAME_BACK: f64 = 1e-8;

/// Whether the frame carried round the closed `segments` (moved along each line, turned
/// about each arc's axis) comes back to where it starts: its origin within `tol.gap` and
/// each axis within [`FRAME_BACK`]. Round a flat loop it does, its turns adding up to a
/// whole turn about one axis; round a loop that is not flat it can come back turned about
/// the path, and then the last walls would end on a section turned from the one the first
/// start from, which no stitch closes (an open profile's sheet would keep the slit).
fn frame_comes_back(segments: &[Segment], tol: &PathTolerances) -> bool {
    let start = Axis2Placement::IDENTITY;
    let end = segments.iter().fold(start, |m, g| carry(g, &m, 1.0));
    end.origin().distance(start.origin()) <= tol.gap
        && (end.x_axis() - start.x_axis()).length() <= FRAME_BACK
        && (end.y_axis() - start.y_axis()).length() <= FRAME_BACK
        && (end.z_axis() - start.z_axis()).length() <= FRAME_BACK
}

/// What the walls' ends are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ends {
    /// Capped at the path's two ends.
    Capped,
    /// Left open at the path's two ends: a sheet.
    Open,
    /// Round a closed path, closing on each other: a solid.
    Closed,
    /// Round a closed path, closing on each other, sewn as a sheet.
    ClosedSheet,
}

/// The stitch leaves the tolerance of an omitted corner about a zone short of the
/// quarter-chord. Grow vertices inside the arc's own band ([`omitted_corner_band`]
/// of `(start - centre).length()`) to twice the chord, times the gap gain
/// ([`cover_axis_chords`]). Straight walls are not moved. A plain revolve does not.
fn cover_omitted_corner_chords(k: &Kernel, b: &mut Brep, segments: &[Segment]) -> Result<()> {
    for g in segments {
        let Segment::Arc {
            start,
            centre,
            axis,
            angle,
            ..
        } = *g
        else {
            continue;
        };
        let band = omitted_corner_band((start - centre).length());
        cover_axis_chords(k, b, centre, axis, angle, band)?;
    }
    Ok(())
}

/// The walls of `profile` along `segments`, already proved to make one path (closed for
/// the closed ends), with `ends`.
fn walls_along(
    k: &mut Kernel,
    profile: &[Curve],
    segments: &[Segment],
    ends: Ends,
) -> Result<(Brep, [Transform; 3])> {
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    // The path starts where the profile lies: the identity.
    let start = Axis2Placement::IDENTITY;
    let mut m = start;
    let mut starts = Vec::new();
    let mut lengths = Vec::new();
    let mut total = 0.0;
    for g in segments {
        starts.push(m);
        let l = g.length()?;
        lengths.push(l);
        total += l;
        let section = carried(k, profile, &m)?;
        let refs: Vec<Option<&Curve>> = section.iter().map(Some).collect();
        let mut piece = match *g {
            Segment::Arc {
                start,
                centre,
                axis,
                angle,
            } => {
                let degrees = angle * 180.0 / PI;
                // Only a closed path omits a corner within the arc's own band.
                if matches!(ends, Ends::Closed | Ends::ClosedSheet) {
                    let scale = (start - centre).length();
                    create_rotational_sweep_at_scale(k, &refs, centre, axis, degrees, false, scale)?
                } else {
                    create_rotational_sweep(k, &refs, centre, axis, degrees, false)?
                }
            }
            Segment::Line { start, end } => {
                let Some(direction) = unit(end - start) else {
                    return Err(SolidError::invalid_input(OP, "a line without a length"));
                };
                create_linear_sweep(k, &refs, direction, l, false)?
            }
        };
        let faces = brep_p1::faces(&piece, None)?;
        let mut state = ArenaNotifyState::new(&piece);
        state.seed(&b);
        let mut env = state.env(None);
        let key_of = env.key_of;
        let this_face = |f: FaceId| key_of(EntityRef::Face(f));
        let (_, copied) = copy_faces(k, &mut piece, &faces, &mut b, false, &this_face, &mut env)?;
        if !copied {
            return Err(SolidError::sweep_defect(
                "CopyFaces",
                "copy_faces copies the segment pieces' faces the kernel just built, each a face of one closed piece with its surface and loops",
            ));
        }
        m = carry(g, &m, 1.0);
    }
    if ends == Ends::Capped {
        // The caps: the profile where the path starts and where it ends.
        for at in [start, m] {
            let section = carried(k, profile, &at)?;
            let (region, tol) = (b.infinite_region(), b.tolerance());
            build_faces(&mut b, |b, fenv| {
                create_planar_faces_with_3d_curves(k, b, region, &section, tol, fenv)
            })?;
        }
    }
    match ends {
        // round a closed path the last segment's walls end on the section the first's
        // start from: the stitch sews them there
        Ends::Capped | Ends::Closed => {
            stitch_and_orient(k, &mut b, &StitchAndOrientOptions::default())?;
        }
        // the profile at both ends stays open: the walls are a sheet (WR-18515)
        Ends::Open | Ends::ClosedSheet => {
            stitch_and_orient_open(k, &mut b, &StitchAndOrientOptions::default(), None)?;
        }
    }
    if matches!(ends, Ends::Closed | Ends::ClosedSheet) {
        cover_omitted_corner_chords(k, &mut b, segments)?;
    }
    b.refresh_cached_topology();
    let mut half = 0.5 * total;
    let mut middle = m;
    for (i, ((g, from), &l)) in segments.iter().zip(&starts).zip(&lengths).enumerate() {
        if half <= l || i + 1 == segments.len() {
            middle = carry(g, from, half.min(l) / l);
            break;
        }
        half -= l;
    }
    let placed = [start, middle, m].map(|p| Transform::of_placement(&p));
    Ok((b, placed))
}

#[cfg(test)]
mod tests {
    use std::f64::consts::FRAC_PI_2;

    use super::*;
    use crate::curve::arc::ArcDefinition;
    use crate::curve::ellipse::Ellipse;
    use crate::topology::brep::p2::is_manifold_solid;

    const TOL: PathTolerances = PathTolerances {
        gap: 1e-9,
        turn: 1e-12,
        length: 1e-12,
        closed: 1e-6,
    };

    /// A circle of radius `r` about the origin in the plane x = 0.
    fn disc(k: &Kernel, r: f64) -> Vec<Curve> {
        let d = ArcDefinition {
            centre: Point3::ZERO,
            axis: Vec3::X,
            reference: Vec3::Y,
            radius: r,
            start: 0.0,
            end: TAU,
        };
        vec![Curve::from(Ellipse::arc(k, &d).unwrap())]
    }

    /// Along x for 4, then a turn of `angle` about z through (4, 2, 0), radius 2.
    fn bent(angle: f64) -> [Segment; 2] {
        [
            Segment::Line {
                start: Point3::ZERO,
                end: Point3::new(4.0, 0.0, 0.0),
            },
            Segment::Arc {
                start: Point3::new(4.0, 0.0, 0.0),
                centre: Point3::new(4.0, 2.0, 0.0),
                axis: Vec3::Z,
                angle,
            },
        ]
    }

    #[test]
    fn a_bent_rod_is_a_cylinder_into_a_quarter_torus() {
        let mut k = Kernel::default();
        let profile = disc(&k, 0.5);
        let segments = bent(FRAC_PI_2);
        let (b, placed) = sweep_along_segments(&mut k, &profile, &segments, true, &TOL).unwrap();
        assert!(is_manifold_solid(&b).unwrap());
        // The end: turned a quarter about z, at (6, 2, 0).
        let end = placed[2];
        assert!((end.transform_point(Point3::ZERO) - Point3::new(6.0, 2.0, 0.0)).length() < 1e-12);
        assert!((end.transform_vector(Vec3::X) - Vec3::Y).length() < 1e-15);
        // Half way along (2 + pi / 2 of 4 + pi): still on the line, not turned.
        let half = 0.5 * (4.0 + 2.0 * FRAC_PI_2);
        let mid = placed[1].transform_point(Point3::ZERO);
        assert!((mid - Point3::new(half, 0.0, 0.0)).length() < 1e-12);
        assert!((placed[1].transform_vector(Vec3::X) - Vec3::X).length() < 1e-15);
        assert_eq!(placed[0], Transform::IDENTITY);
        // Walls and caps: the cylinder, the torus piece, two discs.
        assert_eq!(brep_p1::faces(&b, None).unwrap().len(), 4);
    }

    #[test]
    fn placements_of_a_straight_sweep_and_a_turn() {
        let l = line_placements(Vec3::new(0.0, 0.6, 0.8), 10.0);
        assert_eq!(
            l[1].transform_point(Point3::ZERO),
            Point3::new(0.0, 3.0, 4.0)
        );
        assert_eq!(
            l[2].transform_point(Point3::ZERO),
            Point3::new(0.0, 6.0, 8.0)
        );
        // A half turn about z through (1, 0, 0): the origin goes to (2, 0, 0), a quarter
        // turn half way to (1, -1, 0).
        let t =
            turn_placements(Point3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 3.0), 180.0).unwrap();
        assert!(
            (t[1].transform_point(Point3::ZERO) - Point3::new(1.0, -1.0, 0.0)).length() < 1e-15
        );
        assert!((t[2].transform_point(Point3::ZERO) - Point3::new(2.0, 0.0, 0.0)).length() < 1e-15);
        assert!((t[2].transform_vector(Vec3::X) + Vec3::X).length() < 1e-15);
        assert!(turn_placements(Point3::ZERO, Vec3::ZERO, 90.0).is_err());
    }

    #[test]
    fn segments_that_do_not_make_one_path_are_refused() {
        let mut k = Kernel::default();
        let profile = disc(&k, 0.5);
        let refused = |k: &mut Kernel, segments: &[Segment]| {
            matches!(
                sweep_along_segments(k, &profile, segments, true, &TOL),
                Err(SolidError::InvalidInput { .. })
            )
        };
        assert!(refused(&mut k, &[]));
        // A kink: along x, then along y (the second leg would sweep the disc in its own
        // plane).
        let kink = [
            Segment::Line {
                start: Point3::ZERO,
                end: Point3::new(4.0, 0.0, 0.0),
            },
            Segment::Line {
                start: Point3::new(4.0, 0.0, 0.0),
                end: Point3::new(4.0, 4.0, 0.0),
            },
        ];
        assert!(refused(&mut k, &kink));
        // An arc turning backwards into the line's wall.
        assert!(refused(&mut k, &bent(-FRAC_PI_2)));
        // A line of no length.
        let zero = [Segment::Line {
            start: Point3::ZERO,
            end: Point3::ZERO,
        }];
        assert!(refused(&mut k, &zero));
        // The arc starting off the line's end.
        let [l, a] = bent(FRAC_PI_2);
        let Segment::Arc {
            centre,
            axis,
            angle,
            ..
        } = a
        else {
            panic!()
        };
        let apart = [
            l,
            Segment::Arc {
                start: Point3::new(4.0, 1e-6, 0.0),
                centre,
                axis,
                angle,
            },
        ];
        assert!(refused(&mut k, &apart));
    }

    /// Legs along their directions in turn, each of its own length and joined to the next by
    /// a quarter turn of radius `r` about their cross product (the last turning back into the
    /// first), from the origin. Each step moves its length plus `r` along its leg and `r`
    /// along the next, so the loop closes where it started when each axis's legs, each plus
    /// `2 r`, add up to as much one way along it as the other.
    fn rounded_loop(legs: &[(Vec3, f64)], r: f64) -> Vec<Segment> {
        let mut at = Point3::ZERO;
        let mut out = Vec::new();
        for (i, &(d, leg)) in legs.iter().enumerate() {
            let (next, _) = legs[(i + 1) % legs.len()];
            let end = at + d * leg;
            out.push(Segment::Line { start: at, end });
            let centre = end + next * r;
            out.push(Segment::Arc {
                start: end,
                centre,
                axis: d.cross(next),
                angle: FRAC_PI_2,
            });
            at = centre + d * r;
        }
        out
    }

    /// The rectangle `0 <= y <= w`, `-h / 2 <= z <= h / 2` in the plane x = 0: off the origin
    /// in y, so no turn about x but a whole one takes it onto itself.
    fn rectangle(w: f64, h: f64) -> Vec<Curve> {
        use crate::curve::line::Line;
        let p = [
            Point3::new(0.0, 0.0, -0.5 * h),
            Point3::new(0.0, w, -0.5 * h),
            Point3::new(0.0, w, 0.5 * h),
            Point3::new(0.0, 0.0, 0.5 * h),
        ];
        (0..4)
            .map(|i| Curve::from(Line::create_line_segment(3, p[i], p[(i + 1) % 4], None).unwrap()))
            .collect()
    }

    /// Round a loop that is not flat the frame carried along it can come back turned about
    /// the path, though the loop closes and turns smoothly everywhere. Legs along +x 6, +y 4,
    /// +z 4, +y 4, -z 4, -y 2, -x 6 and -y 6, rounded with radius 1, close the loop (8 each
    /// way along x, 12 along y, 6 along z) without crossing it, and bring the frame back
    /// with its x axis on x but its y and z axes turned half a turn. A rectangle off the
    /// path swept round it would end on a rectangle turned from the one it starts from, so
    /// the sweep is refused before any wall is built, as a solid and as a sheet (without
    /// the check the stitch failed on it, status 1005: the tangency-labs/solidcraft#30761
    /// review). A rounded square in the plane z = 0, whose turns add up to one whole turn
    /// about z, brings the frame back and sweeps a solid.
    #[test]
    fn a_closed_path_whose_frame_comes_back_turned_is_refused() {
        let mut k = Kernel::default();
        let profile = rectangle(0.5, 0.3);
        let twisted = rounded_loop(
            &[
                (Vec3::X, 6.0),
                (Vec3::Y, 4.0),
                (Vec3::Z, 4.0),
                (Vec3::Y, 4.0),
                (-Vec3::Z, 4.0),
                (-Vec3::Y, 2.0),
                (-Vec3::X, 6.0),
                (-Vec3::Y, 6.0),
            ],
            1.0,
        );
        assert_eq!(segments_close(&twisted, &TOL), PathShape::Is(()));
        let end = twisted
            .iter()
            .fold(Axis2Placement::IDENTITY, |m, g| carry(g, &m, 1.0));
        assert!(end.origin().distance(Point3::ZERO) < 1e-12);
        assert!((end.x_axis() - Vec3::X).length() < 1e-12);
        assert!(
            (end.y_axis() + Vec3::Y).length() < 1e-12,
            "{:?}",
            end.y_axis()
        );
        assert!(!frame_comes_back(&twisted, &TOL));
        for solid in [true, false] {
            assert!(
                matches!(
                    sweep_round_closed_segments(&mut k, &profile, &twisted, solid, &TOL),
                    Err(SolidError::InvalidInput { .. })
                ),
                "solid {solid}"
            );
        }
        let flat = rounded_loop(
            &[
                (Vec3::X, 4.0),
                (Vec3::Y, 4.0),
                (-Vec3::X, 4.0),
                (-Vec3::Y, 4.0),
            ],
            1.0,
        );
        assert!(frame_comes_back(&flat, &TOL));
        let (b, _) = sweep_round_closed_segments(&mut k, &profile, &flat, true, &TOL).unwrap();
        assert!(is_manifold_solid(&b).unwrap());
    }

    #[test]
    fn an_uncapped_profile_with_a_short_segment_keeps_every_wall() {
        // #18515: a 1 x 1 loop in the plane x = 0 whose top side ends in a segment 1.7e-4
        // long, swept with no caps along x for 4 and a quarter turn of radius 2. Each
        // profile curve sweeps one wall per segment, so the sheet has 10 walls, the
        // profile's 5 edges at each of the 3 sections, 5 side edges per segment, and a
        // vertex per profile vertex at each section. The short curve's edge at every
        // section is 1.7e-4 long: shorter than the stitch's second tolerance (4e-4).
        use crate::curve::line::Line;
        use crate::topology::brep::validation::{check_brep, CheckLevel};
        use crate::topology::{edge, vertex};
        let len = 1.7e-4;
        let p = [
            Point3::ZERO,
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(0.0, 1.0, 1.0),
            Point3::new(0.0, len, 1.0),
            Point3::new(0.0, 0.0, 1.0),
        ];
        let profile: Vec<Curve> = (0..5)
            .map(|i| Curve::from(Line::create_line_segment(3, p[i], p[(i + 1) % 5], None).unwrap()))
            .collect();
        let mut k = Kernel::default();
        let (mut b, _) =
            sweep_along_segments(&mut k, &profile, &bent(FRAC_PI_2), false, &TOL).unwrap();
        assert_eq!(
            (
                b.face_list().len(),
                b.edge_list().len(),
                b.vertex_list().len()
            ),
            (10, 25, 15),
            "faces, edges, vertices"
        );
        let short = b
            .edge_list()
            .iter()
            .filter(|&&e| {
                let s = edge::start_vertex(&b, e).unwrap().unwrap();
                let o = edge::other_vertex(&b, e, Some(s)).unwrap().unwrap();
                let d = vertex::point(&b, s)
                    .unwrap()
                    .distance(vertex::point(&b, o).unwrap());
                (d - len).abs() <= 1e-12
            })
            .count();
        assert_eq!(short, 3, "the short curve's edge at each section");
        let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(check.is_valid(), "{:?}", check.lines());
    }

    /// A disc of radius 2.5 at the start of the bent path (its turn of radius 2 about (4, 2,
    /// 0)) reaches 0.5 past the turn's axis: the arc (segment 1), reach 2.5, radius 2. One of
    /// radius 1.9 stays short of it, and one tilted out of square to the path is not tested.
    /// A cancelled job stops.
    #[test]
    fn a_disc_wider_than_the_bend_reaches_past_its_corner() {
        let k = Kernel::default();
        let disc = |r: f64, axis: Vec3| {
            let d = ArcDefinition {
                centre: Point3::ZERO,
                axis,
                reference: Vec3::Y,
                radius: r,
                start: 0.0,
                end: TAU,
            };
            vec![PathPiece::of_arc(&k, &d).unwrap()]
        };
        let segments = bent(FRAC_PI_2);
        let past = section_past_corner(&k, &disc(2.5, Vec3::X), &segments, 1e-9)
            .unwrap()
            .unwrap();
        assert_eq!(past.segment, 1);
        assert!((past.reach - 2.5).abs() < 1e-12, "{}", past.reach);
        assert!((past.radius - 2.0).abs() < 1e-12, "{}", past.radius);
        let short = section_past_corner(&k, &disc(1.9, Vec3::X), &segments, 1e-9).unwrap();
        assert_eq!(short, None);
        let tilted = Vec3::new(1.0, 0.0, 0.1);
        let off = section_past_corner(&k, &disc(2.5, tilted), &segments, 1e-9).unwrap();
        assert_eq!(off, None);

        let mut k = Kernel::default();
        let token = crate::CancelToken::new();
        token.cancel();
        k.set_cancel_token(token);
        let got = section_past_corner(&k, &disc(2.5, Vec3::X), &segments, 1e-9);
        assert!(matches!(got, Err(SolidError::Cancelled { .. })), "{got:?}");
    }

    /// The bent path (in z = 0, its turn about +z) lies square to +z and to -z, not to +x or
    /// to an up tilted 1e-6 off z (its sine 1e-6 > 1e-9); a line climbing out of z = 0 is not
    /// square to +z; an up of no length and no segments are square to nothing.
    #[test]
    fn a_flat_path_is_square_to_its_normal() {
        let segments = bent(FRAC_PI_2);
        assert!(segments_square_to(&segments, Vec3::Z, 1e-9));
        assert!(segments_square_to(&segments, -Vec3::Z, 1e-9));
        assert!(!segments_square_to(&segments, Vec3::X, 1e-9));
        assert!(!segments_square_to(
            &segments,
            Vec3::new(1e-6, 0.0, 1.0),
            1e-9
        ));
        let climbing = [Segment::Line {
            start: Point3::ZERO,
            end: Point3::new(1.0, 0.0, 1.0),
        }];
        assert!(!segments_square_to(&climbing, Vec3::Z, 1e-9));
        assert!(!segments_square_to(&segments, Vec3::ZERO, 1e-9));
        assert!(!segments_square_to(&[], Vec3::Z, 1e-9));
    }
}
