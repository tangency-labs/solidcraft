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

use crate::curve::curve::{Curve, CurveKind};
use crate::curve::path::{
    rotation, rotation_error, segments_close, segments_join, PathPiece, PathShape, PathTolerances,
    Segment,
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

/// Where a point carried from the path's start along `segments` (each line moving it, each
/// arc turning it about its axis, as [`carry`] moves the profile) lands, from `p` given
/// within `bound` of exact: with the bound on its distance from the exact motion's point.
/// A turn adds [`rotation_error`] (the motion is rigid, so the error carried in stays its
/// size); a move adds its difference's and its sum's roundings, `gamma_1` each per
/// component (`sqrt 3 < 2` to the vector).
fn carry_point(segments: &[Segment], p: Point3, bound: f64) -> (Point3, f64) {
    let (mut p, mut bound) = (p, bound);
    for g in segments {
        match *g {
            Segment::Arc {
                centre,
                axis,
                angle,
                ..
            } => {
                let w = (p - centre).length() * (1.0 + gamma(5));
                p = rotation(centre, axis, angle).transform_point(p);
                bound += rotation_error(centre, w);
            }
            Segment::Line { start, end } => {
                let d = end - start;
                p += d;
                bound += 2.0 * gamma(2) * (p.length() + 2.0 * d.length());
            }
        }
    }
    (p, bound)
}

/// A direction carried as [`carry_point`] carries a point, unbounded: it only picks which
/// point of an arc of the section to test, and any point of the arc is one of the section.
fn carry_direction(segments: &[Segment], v: Vec3) -> Vec3 {
    segments.iter().fold(v, |v, g| match *g {
        Segment::Arc { axis, angle, .. } => rotation(Point3::ZERO, axis, angle).transform_point(v),
        Segment::Line { .. } => v,
    })
}

/// The points of `section` [`section_past_corner`] tests against the arc `arc` of the path
/// (its index in `segments`), in the section's place at the path's start, each with its
/// bound: each piece's ends, and on an arc piece also its point furthest in toward the arc's
/// axis, where that lies inside the piece (the ends cover it otherwise). Lines' ends are
/// exact; an arc's points are bounded by
/// [`crate::curve::arc::ArcDefinition::point_at_bounded`]. Other pieces
/// give no point.
fn witnesses(
    k: &Kernel,
    section: &[PathPiece],
    segments: &[Segment],
    arc: usize,
    outward: Vec3,
) -> Result<Vec<(Point3, f64)>> {
    let before = segments.get(..arc).unwrap_or_default();
    let mut out = Vec::new();
    for piece in section {
        if let Some(a) = piece.arc() {
            out.push(a.point_at_bounded(a.start, 0.0)?);
            out.push(a.point_at_bounded(a.end, 0.0)?);
            // the circle's x and y axes carried to the arc: its point at angle t lies
            // `r (cos t x + sin t y) . outward` out, least at t = atan2(-y . o, -x . o)
            let frame = a.placement()?;
            let (x, y) = (
                carry_direction(before, frame.x_axis()),
                carry_direction(before, frame.y_axis()),
            );
            let t = det::atan2(-y.dot(outward), -x.dot(outward));
            let t = a.start + (t - a.start).rem_euclid(TAU);
            if t < a.end {
                out.push(a.point_at_bounded(t, 0.0)?);
            }
        } else if matches!(piece.curve().kind(), CurveKind::Line(_)) {
            let e = piece.curve().ends(k)?;
            out.push((e.start, 0.0));
            out.push((e.end, 0.0));
        }
    }
    Ok(out)
}

/// The first arc of the path of `segments` whose axis `section`, carried along the path as
/// [`sweep_along_segments`] carries the profile (from where it lies, each line moving it and
/// each arc turning it about its axis), is proved to pass by more than the arc's omitted
/// corner band ([`omitted_corner_band`] of its radius: how near the axis the closed path's
/// sweep still takes a point as on it), with how far in the section reaches there and the
/// arc's radius; `None` when none is (a section reaching the axis, or within its band and the
/// rounding bound of it, is not past).
///
/// Round such an arc the part of the section past the axis turns backwards along the path
/// while the arc turns forwards: a point `d` in from a path of curvature `kappa` moves along
/// it at `1 - kappa d` times the path's speed (the tube's Jacobian), negative past the
/// centre. So it sweeps back through the walls either side, and no sweep of the section
/// along the path bounds a solid.
///
/// The test is on points of the section ([`witnesses`]), each carried with its rounding bound
/// ([`carry_point`]); how far one passes the axis is its offset along the arc's unit radial
/// at the arc's start, negated, within the bound of that difference and dot product
/// (`gamma_1` per component of the difference, the unit radial within [`unit_error_of`] of
/// exact, `gamma_3` of the dot, `sqrt 3 < 2` from a component to a vector).
///
/// # Errors
///
/// Those of [`Curve::ends`] and [`crate::curve::arc::ArcDefinition::placement`].
pub fn section_past_corner(
    k: &Kernel,
    section: &[PathPiece],
    segments: &[Segment],
) -> Result<Option<PastCorner>> {
    for (i, g) in segments.iter().enumerate() {
        let Segment::Arc {
            start,
            centre,
            axis,
            ..
        } = *g
        else {
            continue;
        };
        let Some(a) = unit(axis) else {
            continue;
        };
        // the radial at the arc's start: start - centre less its part along the axis, its
        // components within gamma_1 of the difference and the axis's error and the dot's
        // gamma_3 (times 2 for the product and the subtraction)
        let w = start - centre;
        let along = w - a * w.dot(a);
        let radius = along.length();
        let Some(outward) = unit(along) else {
            continue;
        };
        let ew = 2.0 * gamma(1) * (start.length() + centre.length())
            + 2.0 * w.length() * (2.0 * unit_error() + gamma(3));
        let eo = unit_error_of(ew, radius);
        let band = omitted_corner_band(radius);
        let before = segments.get(..i).unwrap_or_default();
        let mut furthest: Option<f64> = None;
        for (p, b) in witnesses(k, section, segments, i, outward)? {
            let (q, b) = carry_point(before, p, b);
            let v = q - centre;
            let ev = b + gamma(1) * (q.length() + centre.length());
            let vl = v.length() + 2.0 * ev;
            let past = Bounded {
                value: -v.dot(outward),
                bound: 2.0 * ev + 2.0 * eo * vl + gamma(3) * vl * (1.0 + 2.0 * eo),
            };
            if past.above(band) == Verdict::Yes && furthest.is_none_or(|f| past.value > f) {
                furthest = Some(past.value);
            }
        }
        if let Some(past) = furthest {
            return Ok(Some(PastCorner {
                segment: i,
                reach: radius + past,
                radius,
            }));
        }
    }
    Ok(None)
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
/// `InvalidInput` for segments not proved to make one closed path; those of the sweeps,
/// the face copies and the stitch.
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
            end: std::f64::consts::TAU,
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
}
