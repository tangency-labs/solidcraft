//! Extrusions, revolutions, sweeps, lofts and planar faces on solidcore: the C API's logic round
//! SM_API's sweeps, ported from the fork's `capi/src/smlib_sweeps.cpp` (`coord_ok`, `unit`,
//! `line`, `arc`, `nurbs`, `parse`, `finish`, `straight`, `circular`, `joined`,
//! `put_motion`, `turned`, `Rigid`, `Segment`, `segmented`, `carried`, `piecewise`, `maps_ok`, `placed`, `put_curve`, and the entry points
//! `smlib_planar_faces`, `smlib_extrude`, `smlib_revolve`, `smlib_sweep_placed`, `smlib_loft`,
//! `smlib_loft_to_point`, `smlib_sweep_stations`, `smlib_project_curves`, `smlib_face_section`,
//! and `smlib_screw_sweep` and `smlib_screw_sweep_radial`).
//!
//! Planar faces, extrusions, revolutions, lofts, lofts to a point, station sweeps, screw sweeps,
//! projected curves and face sections are solidcore-ops' ([`solidcore_ops::sweep`]), the faces picked by point
//! through [`solidcore_ops::pick::faces`]; a
//! straight extrusion's runs of arcs on one circle (`one_wall_per_circle` there) are joined by
//! [`solidcore_ops::sweep::join_circle_runs`] first.
//!
//! As there, each call builds its own curves from the curve list, checks its numbers before the
//! kernel sees them, runs SM_API's sweep and hands the result over only when it is what was asked
//! for: a closed manifold solid when the ends are capped ([`Error::NotSolid`] otherwise), never a
//! body without faces ([`Error::Empty`]).
//!
//! The screw sweeps are the kernel's (`sweep::screw`, through
//! [`solidcore_ops::sweep::screw_sweep_with`]): its walls built from the screw motion itself,
//! span by span, lines parallel to the axis as exact cylinder pieces, the B-spline walls joined
//! across the cylinders' half turns when asked (a thread's continuous flanks).

use cad_geom::det::DetMath;
use std::f64::consts::{PI, TAU};

use solidcore::curve::arc::ArcDefinition;
use solidcore::curve::curve::p3::compute_crvs_normal;
use solidcore::curve::curve::{Curve, CurveKind};
use solidcore::curve::ellipse::Ellipse;
use solidcore::curve::line::Line;
use solidcore::geom::axis2_placement::Axis2Placement;
use solidcore::geom::tol::USE_DEFAULT;
use solidcore::geom::vector3d::{Point3, Vec3};
use solidcore::heal::stitch::p1::api_stitch_into_solid;
use solidcore::kernel::Kernel;
use solidcore::nurbs::b_spline_curve::{BSplineCurve, BSplineCurveForm, CanonicalData, KnotType};
use solidcore::sweep::api_brep::{
    CheckedLinearSweepProfile, CornerRefusal, OffsetCornerType, TaperExtrude, create_rotational_sweep, create_taper_extrude_matching,
};
use solidcore::topology::brep::p1 as brep_p1;
use solidcore::topology::brep::p2::{ArenaNotifyState, is_manifold_solid};
use solidcore::topology::brep::p3::new_brep;
use solidcore::topology::brep::p5::{StitchAndOrientOptions, stitch_and_orient};
use solidcore::topology::brep::p7::copy_faces;
use solidcore::topology::brep::p8::{FaceBuildEnv, create_planar_faces_with_3d_curves};
use solidcore::topology::topology_traverser::Marks;
use solidcore::topology::{Brep, FaceId};
use solidcore::{EntityRef, SolidError};
use solidcore_ops::sweep::{ClosingPart as KPart, EdgeMatching, skin_with_round_walls};

use super::blend::status;
use super::{Body, run};
use crate::sweeps::{Affine, ClosingPart, Curve as Profile, DraftCorner, Ends, MAX_CURVES, MAX_STATION_CURVES, MAX_STATIONS, SweepFrame};
use crate::sweeps::{CURVE_MAX_DEGREE, CURVE_MAX_POINTS, WallClosing, closing_size};
use crate::{Error, Result};

/// The capi's statuses as SolidCraft errors: an operation's own result.
type Out<T> = std::result::Result<T, Error>;

/// A coordinate no larger than this (mm, 1000 km), so that SMLib's tolerances stay meaningful.
const MAX_COORD: f64 = 1e9;

/// `SMLIB_FLAT_MAX_LEN`: most reals a curve list may hold.
const FLAT_MAX_LEN: usize = 1 << 27;

/// `SMLIB_SCREW_MAX_TURNS`: solidcore-ops' bound, as many turns as the kernel's spans hold.
const SCREW_MAX_TURNS: f64 = solidcore_ops::sweep::SCREW_MAX_TURNS;

/// `SMLIB_SCREW_MAX_LAW`.
const SCREW_MAX_LAW: usize = 1024;

/// `coord_ok`.
fn coord_ok(p: &[f64]) -> bool {
    p.iter().all(|x| x.is_finite() && x.abs() <= MAX_COORD)
}

fn v3(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

/// `unit`: a unit vector from `v`, or `None` when it has no usable length.
fn unit(v: [f64; 3]) -> Option<Vec3> {
    if !v.iter().all(|x| x.is_finite()) {
        return None;
    }
    let u = v3(v);
    let n = u.length();
    (n > 1e-12 && n.is_finite()).then(|| u * (1.0 / n))
}

/// An SMLib call's own status passed on (`status(...)` in the capi), else the value.
fn called<T>(r: solidcore::Result<T>) -> Out<T> {
    r.map_err(status)
}

/// `line`.
fn line(start: [f64; 3], end: [f64; 3]) -> Out<Curve> {
    if !coord_ok(&start) || !coord_ok(&end) {
        return Err(Error::Argument);
    }
    let (a, b) = (v3(start), v3(end));
    if !((b - a).length() > 1e-9) {
        return Err(Error::Argument);
    }
    called(Line::create_line_segment(3, a, b, None)).map(Curve::from)
}

/// `arc`: centre, unit axis, unit reference direction (square to the axis), radius, start and
/// end angles (radians, counter-clockwise about the axis from the reference). The capi's
/// argument checks, then the kernel's one arc of a definition ([`Ellipse::arc`], as
/// solidcore-ops makes its arcs), so a curve list here makes the curves ops' own would.
fn arc(k: &Kernel, center: [f64; 3], axis: [f64; 3], reference: [f64; 3], radius: f64, start: f64, end: f64) -> Out<Curve> {
    if !coord_ok(&center) || ![radius, start, end].iter().all(|x| x.is_finite()) {
        return Err(Error::Argument);
    }
    let (Some(a), Some(r)) = (unit(axis), unit(reference)) else { return Err(Error::Argument) };
    if a.dot(r).abs() > 1e-9 {
        return Err(Error::Argument);
    }
    let sweep = end - start;
    if !(radius > 1e-9 && radius < MAX_COORD) || start.abs() > 1e6 || !(sweep > 1e-9 && sweep <= TAU * (1.0 + 1e-12)) {
        return Err(Error::Argument);
    }
    let definition = ArcDefinition { centre: v3(center), axis: v3(axis), reference: v3(reference), radius, start, end };
    match Ellipse::arc(k, &definition) {
        Ok(c) => Ok(Curve::from(c)),
        // the kernel's own checks of the definition: an argument refused, as the capi words it
        Err(SolidError::InvalidInput { .. }) => Err(Error::Argument),
        Err(e) => Err(status(e)),
    }
}

/// `nurbs`: control points (x, y, z, weight), then points + degree + 1 knots, clamped (end
/// multiplicity degree + 1, inner ones at most degree), non-decreasing.
fn nurbs(degree: usize, points: &[[f64; 4]], knots: &[f64]) -> Out<Curve> {
    let count = points.len();
    if !(1..=CURVE_MAX_DEGREE).contains(&degree) || count < degree + 1 || count > CURVE_MAX_POINTS {
        return Err(Error::Argument);
    }
    let mut ps = Vec::with_capacity(count);
    let mut weights = Vec::with_capacity(count);
    let mut rational = false;
    for p in points {
        if !coord_ok(&p[..3]) || !p[3].is_finite() || !(p[3] > 1e-12 && p[3] < 1e12) {
            return Err(Error::Argument);
        }
        ps.push(Vec3::new(p[0], p[1], p[2]));
        weights.push(p[3]);
        rational = rational || p[3] != 1.0;
    }
    if knots.len() != count + degree + 1 || !knots.iter().all(|x| x.is_finite()) {
        return Err(Error::Argument);
    }
    let (mut unique, mut mult): (Vec<f64>, Vec<usize>) = (Vec::new(), Vec::new());
    for (i, &u) in knots.iter().enumerate() {
        match (i.checked_sub(1).and_then(|j| knots.get(j)), mult.last_mut()) {
            (Some(&prev), _) if u < prev => return Err(Error::Argument),
            (Some(&prev), Some(m)) if u == prev => *m += 1,
            _ => {
                unique.push(u);
                mult.push(1);
            }
        }
    }
    let (Some(&first), Some(&last), Some(&m0), Some(&m1)) = (unique.first(), unique.last(), mult.first(), mult.last()) else {
        return Err(Error::Argument);
    };
    if unique.len() < 2 || m0 != degree + 1 || m1 != degree + 1 || !(last - first > 1e-12) {
        return Err(Error::Argument);
    }
    if mult.iter().skip(1).take(mult.len() - 2).any(|&m| m > degree) {
        return Err(Error::Argument);
    }
    let data = CanonicalData {
        dim: 3,
        degree,
        control_points: &ps,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &mult,
        knots: &unique,
        knot_type: KnotType::Unspecified,
        weights: rational.then_some(weights.as_slice()),
        trim: None,
    };
    called(BSplineCurve::create_canonical(&data)).map(Curve::from)
}

/// `parse`: the curves of a curve list. A list of none, more than [`MAX_CURVES`] or more reals
/// than `SMLIB_FLAT_MAX_LEN` is [`Error::Argument`].
fn parse(k: &Kernel, curves: &[Profile]) -> Out<Vec<Curve>> {
    if curves.is_empty() || curves.len() > MAX_CURVES {
        return Err(Error::Argument);
    }
    let mut reals = 0usize;
    let mut out = Vec::with_capacity(curves.len());
    for c in curves {
        let made = match c {
            Profile::Line { start, end } => {
                reals += 6;
                line(*start, *end)?
            }
            Profile::Arc { center, axis, reference, radius, start, end } => {
                reals += 12;
                arc(k, *center, *axis, *reference, *radius, *start, *end)?
            }
            Profile::Nurbs { degree, points, knots } => {
                // `parse` reads the kinds first: at least two points.
                if *degree < 1 || *degree > CURVE_MAX_DEGREE || points.len() < 2 || points.len() > CURVE_MAX_POINTS {
                    return Err(Error::Argument);
                }
                reals = reals.saturating_add(4 * points.len() + points.len() + degree + 1);
                if reals > FLAT_MAX_LEN || knots.len() != points.len() + degree + 1 {
                    return Err(Error::Argument);
                }
                nurbs(*degree, points, knots)?
            }
        };
        if reals > FLAT_MAX_LEN {
            return Err(Error::Argument);
        }
        out.push(made);
    }
    Ok(out)
}

/// A capped sweep `b` of `profile` along `path`, placed at its start and end by `placed`'s first
/// and last, as it is; refused where an end section's edge passes through a face of the sweep
/// (solidcore-ops' [`solidcore_ops::sweep::an_end_pierces_its_sweep`]): its walls cross where the path comes back past
/// an end, as solidcore-ops' sweep refuses it (a disc swept leaning along a path that comes back
/// behind its start, found by SCX's truth catalogue, tangency-labs/solidcraft#33632). Open walls
/// (`cap` false) are not tested.
fn ends_clear(
    k: &mut Kernel,
    b: Brep,
    profile: &[Curve],
    path: &[Curve],
    placed: &[Affine; 3],
    cap: bool,
) -> std::result::Result<Out<Brep>, SolidError> {
    let at = |a: &Affine| solidcore_ops::sweep::Affine { m: a.m, t: a.t };
    let [start, _, end] = placed;
    if cap && solidcore_ops::sweep::an_end_pierces_its_sweep(k, &b, profile, path, &at(start), &at(end))? {
        return Ok(Err(Error::Refused(solidcore_ops::Error::Refused { operation: "sweep", reason: solidcore_ops::sweep::RUNS_INTO_ITSELF })));
    }
    Ok(Ok(b))
}

/// `finish`: the result must have faces, and be a closed manifold solid when `solid`.
fn finish(b: Brep, solid: bool) -> solidcore::Result<Out<Brep>> {
    if b.face_list().is_empty() {
        return Ok(Err(Error::Empty));
    }
    if solid && !is_manifold_solid(&b)? {
        return Ok(Err(Error::NotSolid));
    }
    Ok(Ok(b))
}

/// Both ends of `c` (`GetEnds`).
fn ends(k: &Kernel, c: &Curve) -> solidcore::Result<(Point3, Point3)> {
    let e = c.ends(k)?;
    Ok((e.start, e.end))
}

/// Runs a call that makes a new body: the kernel locked, its own status as the capi passes it.
fn making(call: &'static str, f: impl FnOnce(&mut Kernel) -> solidcore::Result<Out<Brep>>) -> Result<Body> {
    run(call, f)?.map(Body::from_kernel)
}

/// `smlib_planar_faces`: a sheet of planar faces bounded by the closed `loops`
/// (`SmApiCreatePlanarFaces`, [`solidcore_ops::sweep::planar_faces`]).
pub(crate) fn planar_faces(loops: &[Profile]) -> Result<Body> {
    let loops = ops_curves(loops);
    super::call::ops_as("smlib_planar_faces", &[], sweep_error, || solidcore_ops::sweep::planar_faces(&loops))
}

/// `smlib_extrude`: the planar `profile` extruded `distance` along `direction`, straight or
/// drafted ([`solidcore_ops::sweep::extrude`]). A straight extrusion's runs of arcs on one
/// circle are one arc first, as the fork's capi joins them (7dee48f), so that a circle drawn in
/// pieces sweeps one wall ([`solidcore_ops::sweep::join_circle_runs`], at the model's zone
/// tolerance). A capped one's arcs stay apart where its loops touch
/// ([`solidcore_ops::sweep::join_circle_runs_of_region`]).
pub(crate) fn extrude(profile: &[Profile], direction: [f64; 3], distance: f64, draft: f64, corner: DraftCorner, cap: bool) -> Result<Body> {
    if !distance.is_finite() || !(distance > 1e-9 && distance < MAX_COORD) || !draft.is_finite() || draft.abs() >= PI / 2.0 - 1e-6 {
        return Err(Error::Argument);
    }
    if !direction.iter().all(|x| x.is_finite()) {
        return Err(Error::Argument);
    }
    if draft != 0.0 {
        return drafted_keeping_cap(profile, direction, distance, draft, corner, cap);
    }
    const CALL: &str = "smlib_extrude";
    let curves = ops_curves(profile);
    let tol = super::call::ops_as(CALL, &[], sweep_error, solidcore_ops::sweep::zone_tolerance)?;
    let curves = super::call::ops_as(CALL, &[], sweep_error, || {
        if cap { solidcore_ops::sweep::join_circle_runs_of_region(&curves, tol) } else { solidcore_ops::sweep::join_circle_runs(&curves, tol) }
    })?;
    super::call::ops_as(CALL, &[], sweep_error, || {
        solidcore_ops::sweep::extrude(&curves, direction, distance, 0.0, solidcore_ops::sweep::DraftCorner::default(), cap)
    })
}

/// A drafted `smlib_extrude` (`SmApiCreateTaperExtrude`): the profile's one loop of curves, the
/// direction used only for the side the taper goes (the sign of its dot with the profile's
/// normal), as the capi takes it; still smlib's own, since solidcore-ops' drafted extrusion
/// asks the profile to be square to the direction.
fn drafted_keeping_cap(profile: &[Profile], direction: [f64; 3], distance: f64, draft: f64, corner: DraftCorner, cap: bool) -> Result<Body> {
    let build = |matching| drafted(profile, direction, distance, draft, corner, cap, matching);
    if !cap || corner == DraftCorner::Round {
        return build(EdgeMatching::Wide);
    }
    // Judged as the application keeps the solid, whose record's tolerances take up gaps the solid
    // as made still shows: only one its own check refuses is built the other way.
    solidcore_ops::sweep::narrowest_cap_kept(build, |made| match made {
        Ok(body) => body.copy().ok().and_then(super::blend::judged_as_kept) == Some(true),
        Err(e) => matches!(e, Error::Argument | Error::Corner { .. } | Error::NotExact | Error::Cancelled(_) | Error::Unported(_)),
    })
}

/// [`drafted_keeping_cap`] with its walls' edges matched one way ([`EdgeMatching`]).
fn drafted(
    profile: &[Profile],
    direction: [f64; 3],
    distance: f64,
    draft: f64,
    corner: DraftCorner,
    cap: bool,
    matching: EdgeMatching,
) -> Result<Body> {
    making("smlib_extrude", |k| {
        let Some(dir) = unit(direction) else { return Ok(Err(Error::Argument)) };
        let curves = match parse(k, profile) {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        };
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        // SMLib's draft extrusion takes a single chain of curves, square to the extrusion: the
        // height's sign picks the side, matched to `direction` here.
        if !one_loop(k, &curves, 1e-6)? {
            return Ok(Err(Error::Argument));
        }
        let Ok(normal) = compute_crvs_normal(k, &curves) else { return Ok(Err(Error::Argument)) };
        let along = normal.dot(dir);
        if along.abs() < 1.0 - 1e-9 {
            return Ok(Err(Error::Argument));
        }
        // The extrusion's normal is the direction, given (#29562): left to work it out from the
        // curves, the taper extrusion snaps one within about 11.5° of ±Z to ±Z, and a profile
        // on a plane tilted less than that rose straight up.
        let (height, side) = if along > 0.0 { (distance, dir) } else { (-distance, -dir) };
        let angle = draft * 180.0 / PI;
        // The fork's corner rules (54148db, e8f23e0): the curvature rule continues each wall as
        // itself, the tangent rule a profile of lines and arcs as their tangent planes
        // (WR-521), and a corner either cannot close is refused,
        // with why and where (`SmTaperCornerRefusal`, `pOptRefusedCorner`), as the capi passes it on.
        let rule = match corner {
            DraftCorner::Curvature => OffsetCornerType::CurveExtension,
            DraftCorner::Tangent => OffsetCornerType::LinearExtension,
            DraftCorner::Round => OffsetCornerType::FilletCorner,
        };
        match create_taper_extrude_matching(k, &refs, side, height, angle, if cap { 3 } else { 0 }, rule, matching) {
            Ok(TaperExtrude::Solid(r)) => finish(r, cap),
            Ok(TaperExtrude::Refused(r)) => {
                let build = |height: f64, angle: f64| {
                    create_taper_extrude_matching(k, &refs, side, height, angle, if cap { 3 } else { 0 }, rule, matching).ok()
                };
                let (r, closing) = first_closing(r, height, angle, build);
                Ok(Err(corner_refused(r.reason, Some([r.corner.x, r.corner.y, r.corner.z]), closing)))
            }
            Err(e) => Ok(Err(status(e))),
        }
    })
}

/// Tries of [`first_closing`]: each finds a wall that closes lower than the last.
const CLOSING_TRIES: usize = 6;

/// How far short of a closing [`first_closing`] tries a build, as a share of the way to it: past
/// the kernel's tolerance for any part of a profile it can draw, and past what a caller's tool
/// runs beyond the distance asked for.
const SHORT_OF_CLOSING: f64 = 0.002;

/// The wall of a refused draft of `height` (signed) and `angle` (degrees) that closes lowest, and
/// where: `refusal`, or the one a shorter draft is refused for. `build` drafts the same profile
/// over a height at an angle; a distance or an angle is named only when that built.
fn first_closing(
    mut refusal: CornerRefusal,
    height: f64,
    angle: f64,
    mut build: impl FnMut(f64, f64) -> Option<TaperExtrude>,
) -> (CornerRefusal, Option<WallClosing>) {
    let Some(mut at) = refusal.closes else { return (refusal, None) };
    let mut depth = at.share * height.abs();
    // rounded down to what the words say, so that what is named is what was built
    let under = |x: f64| (x * (1.0 - SHORT_OF_CLOSING) * 1e4).floor() / 1e4;
    let mut distance = None;
    for _ in 0..CLOSING_TRIES {
        let tried = under(depth);
        if !(tried > 0.0) {
            break;
        }
        match build(tried.copysign(height), angle) {
            Some(TaperExtrude::Solid(_)) => {
                distance = Some(tried);
                break;
            }
            Some(TaperExtrude::Refused(lower)) => {
                let Some(closes) = lower.closes else { break };
                (refusal, at, depth) = (lower, closes, closes.share * tried);
            }
            None => break,
        }
    }
    let slope = (angle / 180.0 * PI).abs();
    let gentler = under(cad_geom::extrude::draft_over(cad_geom::extrude::draft_offset(depth, slope), height) * 180.0 / PI);
    let draft = (gentler > 0.0 && matches!(build(height, gentler.copysign(angle)), Some(TaperExtrude::Solid(_)))).then_some(gentler);
    let part = match at.part {
        KPart::Strip => ClosingPart::Strip,
        KPart::Arc => ClosingPart::Arc,
        KPart::Other => ClosingPart::Other,
    };
    let size = (part != ClosingPart::Other).then(|| closing_size(part, depth, slope));
    (refusal, Some(WallClosing { depth, part, size, distance, draft }))
}

/// A refused draft corner, `why` at `at` (`closing` there), as the capi reports it:
/// [`Error::Corner`] where the point is finite, else the
/// reason without the place.
fn corner_refused(why: solidcore_ops::sweep::CornerRefusal, at: Option<[f64; 3]>, closing: Option<WallClosing>) -> Error {
    use solidcore_ops::sweep::CornerRefusal as TaperCornerRefusal;
    let rejected = |reason| Error::Rejected { operation: "smlib_extrude", reason };
    let (why, otherwise) = match why {
        TaperCornerRefusal::Apart => (crate::sweeps::CornerRefusal::Apart, rejected("the draft's continued curves do not meet at a corner")),
        TaperCornerRefusal::WallCloses => (crate::sweeps::CornerRefusal::WallCloses, rejected("the draft closes a wall before the far end")),
        TaperCornerRefusal::NotExact => (crate::sweeps::CornerRefusal::NotExact, Error::NotExact),
    };
    match at {
        Some(at) if at.iter().all(|x| x.is_finite()) => Error::Corner { why, at, closing },
        _ => otherwise,
    }
}

/// solidcore-ops' refusal of a sweep as the capi's: a draft corner as [`corner_refused`] words
/// it, a result that is not a solid as [`Error::no_solid`] does, the rest as solidcore-ops' blends
/// and stitches are worded ([`super::blend::refused`]).
fn sweep_error(call: &'static str, e: solidcore_ops::Error, detail: Option<String>) -> Error {
    if let Some(no_solid) = Error::no_solid(&e) {
        return no_solid;
    }
    match e {
        solidcore_ops::Error::DraftCornerRefused { why, at } => corner_refused(why, at, None),
        solidcore_ops::Error::Empty => Error::Empty,
        solidcore_ops::Error::NotSolid => Error::NotSolid,
        e => super::blend::refused(call, e, detail),
    }
}

/// A curve list as solidcore-ops takes it: the same curves.
pub(super) fn ops_curves(curves: &[Profile]) -> Vec<solidcore_ops::sweep::Curve> {
    use solidcore_ops::sweep::Curve as Ops;
    curves
        .iter()
        .map(|c| match c {
            Profile::Line { start, end } => Ops::Line { start: *start, end: *end },
            Profile::Arc { center, axis, reference, radius, start, end } => {
                Ops::Arc { center: *center, axis: *axis, reference: *reference, radius: *radius, start: *start, end: *end }
            }
            Profile::Nurbs { degree, points, knots } => Ops::Nurbs { degree: *degree, points: points.clone(), knots: knots.clone() },
        })
        .collect()
}

/// `smlib_revolve`: the planar `profile` turned `angle` radians about the axis through `origin`
/// along `axis` (`SmApiCreateRotationalSweep`, [`solidcore_ops::sweep::revolve`]).
pub(crate) fn revolve(profile: &[Profile], origin: [f64; 3], axis: [f64; 3], angle: f64, cap: bool) -> Result<Body> {
    if !coord_ok(&origin) || !angle.is_finite() || !(angle > 1e-9 && angle <= TAU * (1.0 + 1e-12)) || !axis.iter().all(|x| x.is_finite()) {
        return Err(Error::Argument);
    }
    let curves = ops_curves(profile);
    super::call::ops_as("smlib_revolve", &[], sweep_error, || solidcore_ops::sweep::revolve(&curves, origin, axis, angle, cap))
}

/// `straight`: whether the path is lines end to end along one direction; then that unit
/// direction and the path's length.
fn straight(k: &Kernel, path: &[Curve]) -> solidcore::Result<Option<(Vec3, f64)>> {
    let (mut dir, mut distance, mut prev) = (None::<Vec3>, 0.0, None::<Point3>);
    for c in path {
        if !matches!(c.kind(), CurveKind::Line(_)) {
            return Ok(None);
        }
        let (a, b) = ends(k, c)?;
        if prev.is_some_and(|p| (a - p).length() > 1e-9) {
            return Ok(None);
        }
        prev = Some(b);
        let d = b - a;
        let l = d.length();
        if !(l > 1e-12) {
            return Ok(None);
        }
        let d = d * (1.0 / l);
        match dir {
            None => dir = Some(d),
            Some(u) if d.dot(u) < 1.0 - 1e-12 => return Ok(None),
            Some(_) => {}
        }
        distance += l;
    }
    Ok(dir.map(|d| (d, distance)))
}

/// `circular`: whether the path is arcs end to end about one axis; then the centre, the unit axis
/// they turn about counter-clockwise and the total angle (radians).
fn circular(k: &Kernel, given: &[Profile], path: &[Curve]) -> solidcore::Result<Option<(Point3, Vec3, f64)>> {
    if given.len() != path.len() || path.is_empty() {
        return Ok(None);
    }
    let (mut first, mut prev, mut angle) = (None::<(Point3, Vec3, f64)>, None::<Point3>, 0.0);
    for (g, c) in given.iter().zip(path) {
        let Profile::Arc { center, axis, radius, start, end, .. } = g else { return Ok(None) };
        let (ctr, kv) = (v3(*center), v3(*axis));
        let kv = kv * (1.0 / kv.length());
        let (a, b) = ends(k, c)?;
        match first {
            None => first = Some((ctr, kv, *radius)),
            Some((c0, k0, r0)) => {
                if (ctr - c0).length() > 1e-9
                    || kv.dot(k0) < 1.0 - 1e-12
                    || (radius - r0).abs() > 1e-9
                    || prev.is_none_or(|p| (a - p).length() > 1e-9)
                {
                    return Ok(None);
                }
            }
        }
        prev = Some(b);
        angle += end - start;
    }
    Ok(first.filter(|_| angle <= TAU * (1.0 + 1e-12)).map(|(c, kv, _)| (c, kv, angle)))
}

/// A curve's B-spline (`SM_CAST_PTR(SmBSplineCurve, c)`: SMLib's lines and circles are
/// B-splines too); `None` for another kind.
fn bspline(c: &Curve) -> solidcore::Result<Option<BSplineCurve>> {
    Ok(match c.kind() {
        CurveKind::BSpline(b) => Some(b.clone()),
        CurveKind::Line(l) => Some(l.base_with_nurb()?.into_owned()),
        CurveKind::Ellipse(e) => Some(e.base().clone()),
        _ => None,
    })
}

/// `turned`: `v` turned `angle` right-handed about the unit `k` (Rodrigues).
fn turned(v: Vec3, k: Vec3, angle: f64) -> Vec3 {
    v * angle.det_cos() + k.cross(v) * angle.det_sin() + k * (k.dot(v) * (1.0 - angle.det_cos()))
}

/// `put_motion`: a placement as its columns and translation.
fn motion(x: Vec3, y: Vec3, z: Vec3, t: Vec3) -> Affine {
    Affine { m: [[x.x, x.y, x.z], [y.x, y.y, y.z], [z.x, z.y, z.z]], t: [t.x, t.y, t.z] }
}

/// A rigid motion p -> R p + t, R by its columns (`Rigid`).
#[derive(Clone, Copy)]
struct Rigid {
    x: Vec3,
    y: Vec3,
    z: Vec3,
    t: Vec3,
}

impl Rigid {
    const IDENTITY: Rigid =
        Rigid { x: Vec3::new(1.0, 0.0, 0.0), y: Vec3::new(0.0, 1.0, 0.0), z: Vec3::new(0.0, 0.0, 1.0), t: Vec3::new(0.0, 0.0, 0.0) };

    /// This motion, then a turn of `angle` right-handed about the unit `k` through `c`.
    fn turned_by(&self, c: Vec3, k: Vec3, angle: f64) -> Rigid {
        Rigid { x: turned(self.x, k, angle), y: turned(self.y, k, angle), z: turned(self.z, k, angle), t: c + turned(self.t - c, k, angle) }
    }

    /// This motion, then a move by `d`.
    fn moved_by(&self, d: Vec3) -> Rigid {
        Rigid { t: self.t + d, ..*self }
    }

    /// As the placement `SmCurve::Transform` takes: the world frame's image.
    fn placement(&self) -> Axis2Placement {
        Axis2Placement::new(self.t, self.x, self.y)
    }

    fn motion(&self) -> Affine {
        motion(self.x, self.y, self.z, self.t)
    }
}

/// One segment of a path of lines and arcs (`Segment`): a line from `a` along the unit `dir` for
/// `length`, or an arc turning `angle` (radians) right-handed about the unit `k` through `c`,
/// `length` along.
#[derive(Clone, Copy)]
struct Segment {
    arc: bool,
    dir: Vec3,
    c: Vec3,
    k: Vec3,
    angle: f64,
    length: f64,
}

impl Segment {
    /// The motion `m` carried `s` of the way along (0 <= s <= length).
    fn carry(&self, m: &Rigid, s: f64) -> Rigid {
        if self.arc { m.turned_by(self.c, self.k, self.angle * s / self.length) } else { m.moved_by(self.dir * s) }
    }
}

/// `segmented`: whether `path` (parsed from `given`) is two or more lines and arcs end to end,
/// each leaving in the direction the one before arrives in, and not closed: then its segments.
fn segmented(k: &Kernel, given: &[Profile], path: &[Curve]) -> solidcore::Result<Option<Vec<Segment>>> {
    if given.len() != path.len() || path.len() < 2 {
        return Ok(None);
    }
    let unit = |v: Vec3| v * (1.0 / v.length());
    let mut out = Vec::with_capacity(path.len());
    // The direction the path arrives in at the end of the segment before, and where it ends.
    let (mut before, mut first, mut prev) = (None::<Vec3>, None::<Point3>, None::<Point3>);
    for (g, c) in given.iter().zip(path) {
        let (a, b) = ends(k, c)?;
        let (seg, leaving, arriving) = match g {
            Profile::Line { .. } => {
                let length = (b - a).length();
                if !(length > 1e-12) {
                    return Ok(None);
                }
                let dir = (b - a) * (1.0 / length);
                (Segment { arc: false, dir, c: Vec3::new(0.0, 0.0, 0.0), k: Vec3::new(0.0, 0.0, 0.0), angle: 0.0, length }, dir, dir)
            }
            Profile::Arc { center, axis, radius, start, end, .. } => {
                let (ctr, kv) = (v3(*center), unit(v3(*axis)));
                let angle = end - start;
                let seg = Segment { arc: true, dir: Vec3::new(0.0, 0.0, 0.0), c: ctr, k: kv, angle, length: radius * angle };
                (seg, unit(kv.cross(a - ctr)), unit(kv.cross(b - ctr)))
            }
            _ => return Ok(None),
        };
        match (first, prev, before) {
            (None, ..) => first = Some(a),
            (Some(_), Some(p), Some(d)) => {
                if (a - p).length() > 1e-9 || leaving.dot(d) < 1.0 - 1e-12 {
                    return Ok(None);
                }
            }
            _ => return Ok(None),
        }
        prev = Some(b);
        before = Some(arriving);
        out.push(seg);
    }
    match (first, prev) {
        (Some(f), Some(p)) if (f - p).length() > 1e-6 => Ok(Some(out)),
        _ => Ok(None),
    }
}

/// `carried`: copies of the profile's curves carried by `m`.
fn carried(k: &Kernel, profile: &[Curve], m: &Rigid) -> solidcore::Result<Vec<Curve>> {
    let at = m.placement();
    let mut out = Vec::with_capacity(profile.len());
    for c in profile {
        let mut copy = c.clone();
        copy.transform(k, &at, None).map_err(|_| SolidError::sm_err("SmCurve::Transform"))?;
        out.push(copy);
    }
    Ok(out)
}

/// `piecewise`: the profile swept along a path of lines and arcs, turning with it: each segment
/// swept on its own, exactly (a line by SM_API's linear sweep, an arc by its rotational sweep), the
/// profile carried from each to the next, and the walls sewn along the sections they share; with
/// the motions to the first section, the one half-way along and the last.
fn piecewise(k: &mut Kernel, profile: &[Curve], segs: &[Segment], cap: bool) -> solidcore::Result<Out<(Brep, [Affine; 3])>> {
    // Every section is a rigid copy of this profile; crossing is invariant under
    // those motions. Check once, before any segment construction.
    let refs: Vec<Option<&Curve>> = profile.iter().map(Some).collect();
    let checked = match CheckedLinearSweepProfile::check(k, &refs) {
        Ok(checked) => checked,
        Err(e) => return Ok(Err(status(e))),
    };
    let mut b = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    let mut m = Rigid::IDENTITY;
    let mut starts = Vec::with_capacity(segs.len());
    let mut total = 0.0;
    for g in segs {
        starts.push(m);
        total += g.length;
        let section = carried(k, profile, &m)?;
        let refs: Vec<Option<&Curve>> = section.iter().map(Some).collect();
        let piece = if g.arc {
            create_rotational_sweep(k, &refs, g.c, g.k, g.angle * 180.0 / PI, false)
        } else {
            checked.sweep(k, &refs, g.dir, g.length, false)
        };
        let mut piece = match piece {
            Ok(p) => p,
            Err(e) => return Ok(Err(status(e))),
        };
        let faces = brep_p1::faces(&piece, None)?;
        let mut state = ArenaNotifyState::new(&piece);
        state.seed(&b);
        let mut env = state.env(None);
        let key_of = env.key_of;
        let this_face = |f: FaceId| key_of(EntityRef::Face(f));
        match copy_faces(k, &mut piece, &faces, &mut b, false, &this_face, &mut env) {
            Ok((_, true)) => {}
            Ok((_, false)) => return Ok(Err(status(SolidError::sm_err("CopyFaces")))),
            Err(e) => return Ok(Err(status(e))),
        }
        m = g.carry(&m, g.length);
    }
    let Some(&start) = starts.first() else { return Ok(Err(Error::Argument)) };
    if cap {
        // The caps: the profile where the path starts and where it ends.
        for at in [start, m] {
            let section = carried(k, profile, &at)?;
            let (region, tol) = (b.infinite_region(), b.tolerance());
            if let Err(e) = build_faces(&mut b, |b, fenv| create_planar_faces_with_3d_curves(k, b, region, &section, tol, fenv)) {
                return Ok(Err(status(e)));
            }
        }
    }
    if let Err(e) = stitch_and_orient(k, &mut b, &StitchAndOrientOptions::default()) {
        return Ok(Err(status(e)));
    }
    b.refresh_cached_topology();
    let mut half = 0.5 * total;
    let mut middle = m;
    for (i, (g, from)) in segs.iter().zip(&starts).enumerate() {
        if half <= g.length || i + 1 == segs.len() {
            middle = g.carry(from, half.min(g.length));
            break;
        }
        half -= g.length;
    }
    Ok(Ok((b, [start.motion(), middle.motion(), m.motion()])))
}

/// `smlib_sweep_placed`: `profile` swept along `path`, with the rigid motions that placed it at
/// the start, half way and the end. Along a straight path the sweep is SM_API's linear sweep, and
/// turning with arcs about one axis its rotational sweep: both build the walls exactly, as the
/// sweep piece by piece does along lines and arcs that turn with the path ([`piecewise`]), and
/// solidcore-ops' round one closed loop of them
/// ([`solidcore_ops::sweep::sweep_round_closed_path`]). Any other path, or a closed loop that
/// sweep refuses, is solidcore-ops' curve sweep ([`solidcore_ops::sweep::curve_sweep`]). Both
/// sweep each loop of a capped profile on its own round a closed path and take the holes' tubes
/// from the first loop's.
pub(crate) fn sweep_placed(profile: &[Profile], path: &[Profile], frame: SweepFrame, cap: bool) -> Result<(Body, [Affine; 3])> {
    let mut placed = [motion(Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.0, 0.0, 0.0)); 3];
    // `None`: the path is none of those, so the curve sweep takes it
    let made = run("smlib_sweep", |k| {
        let (curves, along) = match (parse(k, profile), parse(k, path)) {
            (Ok(c), Ok(p)) => (c, p),
            (Err(e), _) | (_, Err(e)) => return Ok(Err(e)),
        };
        let refs: Vec<Option<&Curve>> = curves.iter().map(Some).collect();
        if let Some((dir, distance)) = straight(k, &along)? {
            let r = match CheckedLinearSweepProfile::check(k, &refs).and_then(|checked| checked.sweep(k, &refs, dir, distance, cap)) {
                Ok(r) => r,
                Err(e) => return Ok(Err(status(e))),
            };
            for (j, m) in placed.iter_mut().enumerate() {
                let t = dir * (distance * 0.5 * j as f64);
                m.t = [t.x, t.y, t.z];
            }
            return Ok(match finish(r, cap)? {
                Ok(b) => ends_clear(k, b, &curves, &along, &placed, cap)?.map(Some),
                Err(e) => Err(e),
            });
        }
        if frame == SweepFrame::Follow
            && let Some((centre, axis, angle)) = circular(k, path, &along)?
        {
            let degrees = (angle * 180.0 / PI).min(360.0);
            let r = match create_rotational_sweep(k, &refs, centre, axis, degrees, cap) {
                Ok(r) => r,
                Err(e) => return Ok(Err(status(e))),
            };
            let len = axis.length();
            if !(len > 0.0) {
                return Ok(Err(Error::Argument));
            }
            let kv = axis * (1.0 / len);
            let turn = degrees * PI / 180.0;
            for (j, m) in placed.iter_mut().enumerate() {
                let a = turn * 0.5 * j as f64;
                let t = centre - turned(centre, kv, a);
                let [x, y, z] = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)].map(|e| turned(e, kv, a));
                *m = motion(x, y, z, t);
            }
            return Ok(match finish(r, cap)? {
                Ok(b) => ends_clear(k, b, &curves, &along, &placed, cap)?.map(Some),
                Err(e) => Err(e),
            });
        }
        // Along lines and arcs, turning with the path, the sweep is exact piece by piece.
        if frame == SweepFrame::Follow
            && let Some(segs) = segmented(k, path, &along)?
        {
            return Ok(match piecewise(k, &curves, &segs, cap)? {
                Ok((b, motions)) => {
                    placed = motions;
                    match finish(b, cap)? {
                        Ok(b) => ends_clear(k, b, &curves, &along, &placed, cap)?.map(Some),
                        Err(e) => Err(e),
                    }
                }
                Err(e) => Err(e),
            });
        }
        Ok(Ok(None))
    })??;
    if let Some(b) = made {
        return Ok((Body::from_kernel(b), placed));
    }
    let follows = frame == SweepFrame::Follow;
    let frame = match frame {
        SweepFrame::Follow => solidcore_ops::sweep::SweepFrame::Follow,
        SweepFrame::Translate => solidcore_ops::sweep::SweepFrame::Translate,
    };
    let (curves, along) = (ops_curves(profile), ops_curves(path));
    // Round a closed loop of lines and arcs that turns with the path, solidcore-ops' sweep piece
    // by piece builds each wall exactly, a plane along a line and a cylinder, cone or torus round
    // an arc, where the curve sweep fits B-spline walls (tangency-labs/solidcraft#11224); it also
    // closes a wall that shrinks to an edge, a profile reaching a corner arc's centre, which the
    // curve sweep cannot. `None` for any other path. Where it refuses, the curve sweep is tried,
    // and the exact sweep's refusal stands only where that refuses too.
    let lines_and_arcs = follows && path.iter().all(|c| matches!(c, Profile::Line { .. } | Profile::Arc { .. }));
    let exact = if lines_and_arcs {
        super::call::ops_as("smlib_sweep", &[], sweep_error, || solidcore_ops::sweep::sweep_round_closed_path(&curves, &along, cap))
    } else {
        Ok(None)
    };
    let (body, motions) = match exact {
        Ok(Some(built)) => built,
        exact => {
            // the capi's contract: a closed manifold solid when capped, faces otherwise
            let swept = super::call::ops_as("smlib_sweep", &[], sweep_error, || {
                solidcore_ops::sweep::curve_sweep(&curves, &along, frame, cap, solidcore_ops::Contract::Closed)
            });
            match (swept, exact) {
                (Ok(built), _) => built,
                (Err(_), Err(refused)) => return Err(refused),
                (Err(e), Ok(_)) => return Err(e),
            }
        }
    };
    Ok((body, motions.map(|a| Affine { m: a.m, t: a.t })))
}

/// `smlib_loft`: a skin through `sections` (`SmApiCreateSkinPrimitive`), `degree` across them:
/// solidcore's loft ([`solidcore_ops::sweep::loft_with`]), which builds two sections of lines whose
/// sides are all flat as planar faces (the skin would make each side a B-spline surface, which
/// nothing downstream takes for the plane it is, solidcraft#13331), and a side whose two lines
/// are one (sections sharing an edge on their planes' common line, T-156) as no side.
pub(crate) fn loft(sections: &[Vec<Profile>], degree: u32, cap: bool, options: solidcore_ops::sweep::LoftOptions) -> Result<Body> {
    if sections.len() < 2 || sections.len() > MAX_CURVES || !(1..=3).contains(&degree) {
        return Err(Error::Argument);
    }
    let curves: Vec<Vec<solidcore_ops::sweep::Curve>> = sections.iter().map(|s| ops_curves(s)).collect();
    super::call::ops_as("smlib_loft", &[], sweep_error, || solidcore_ops::sweep::loft_with(&curves, degree, cap, options))
}

/// `one_loop`: whether the curves, in order, run end to end round one closed loop (within `tol`).
fn one_loop(k: &Kernel, curves: &[Curve], tol: f64) -> solidcore::Result<bool> {
    let (mut first, mut prev) = (None, None);
    for c in curves {
        let (a, b) = ends(k, c)?;
        match prev {
            None => first = Some(a),
            Some(p) if (a - p).length() > tol => return Ok(false),
            Some(_) => {}
        }
        prev = Some(b);
    }
    Ok(matches!((first, prev), (Some(f), Some(p)) if (p - f).length() <= tol))
}

/// Each face's identity, for the face builders: their arena identity.
pub(super) fn build_faces<T>(b: &mut Brep, f: impl FnOnce(&mut Brep, &mut FaceBuildEnv<'_, '_>) -> T) -> T {
    let mut state = ArenaNotifyState::new(b);
    let mut env = state.env(None);
    let key_of = env.key_of;
    let this_face = |f: FaceId| key_of(EntityRef::Face(f));
    let mut marks = Marks::default();
    let mut fenv = FaceBuildEnv { env: &mut env, marks: &mut marks, this_face: &this_face };
    f(b, &mut fenv)
}

/// `smlib_loft_to_point`: the planar closed `section` lofted to `apex` (off its plane): the base,
/// a triangle on each line and a ruled wall on each arc or spline
/// ([`solidcore_ops::sweep::loft_to_point`]).
pub(crate) fn loft_to_point(section: &[Profile], apex: [f64; 3]) -> Result<Body> {
    let curves = ops_curves(section);
    super::call::ops_as("smlib_loft_to_point", &[], sweep_error, || solidcore_ops::sweep::loft_to_point(&curves, apex))
}

/// The planar closed `section` lofted to `apex` (off its plane) with a tangent tip, a dome: the
/// base and one curved wall on each curve ([`solidcore_ops::sweep::loft_to_point_tangent`]).
pub(crate) fn loft_to_point_tangent(section: &[Profile], apex: [f64; 3]) -> Result<Body> {
    let curves = ops_curves(section);
    super::call::ops_as("smlib_loft_to_point_tangent", &[], sweep_error, || solidcore_ops::sweep::loft_to_point_tangent(&curves, apex))
}

/// The planar first section of `sections` lofted through the rest (stations) to `apex`: a loft
/// to a point that follows guide rails (#20985). solidcore-ops builds it
/// ([`solidcore_ops::sweep::loft_to_point_through`]).
pub(crate) fn loft_to_point_through(sections: &[Vec<Profile>], apex: [f64; 3], params: &[f64]) -> Result<Body> {
    let ops: Vec<Vec<solidcore_ops::sweep::Curve>> = sections.iter().map(|s| ops_curves(s)).collect();
    super::call::ops("smlib_loft_to_point_through", || solidcore_ops::sweep::loft_to_point_through(&ops, apex, params))
}

/// `maps_ok`: each station map finite, of bounded size and far from singular, its translation
/// within `MAX_COORD`.
fn maps_ok(stations: &[Affine]) -> bool {
    stations.iter().all(|s| {
        let m = &s.m;
        if !m.iter().flatten().chain(&s.t).all(|x| x.is_finite()) || !coord_ok(&s.t) {
            return false;
        }
        let len = |c: &[f64; 3]| (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
        let (c0, c1, c2) = (len(&m[0]), len(&m[1]), len(&m[2]));
        if !(c0 < 1e6 && c1 < 1e6 && c2 < 1e6) {
            return false;
        }
        let det = m[0][0] * (m[1][1] * m[2][2] - m[2][1] * m[1][2]) - m[1][0] * (m[0][1] * m[2][2] - m[2][1] * m[0][2])
            + m[2][0] * (m[0][1] * m[1][2] - m[1][1] * m[0][2]);
        det.abs() > 1e-9 * c0 * c1 * c2
    })
}

/// `placed`: a copy of `c` as a plain B-spline with every control point carried by `s`, the
/// weights unchanged (an affine map moves a NURBS curve exactly by its control points).
fn placed(c: &BSplineCurve, s: &Affine) -> Out<Curve> {
    let can = called(c.canonical())?;
    if can.dim != 3 {
        return Err(Error::Rejected { operation: "smlib_sweep_stations", reason: "the profile's curve is not three-dimensional" });
    }
    let m = &s.m;
    let points: Vec<Point3> = can
        .control_points
        .iter()
        .map(|p| {
            Vec3::new(
                m[0][0] * p.x + m[1][0] * p.y + m[2][0] * p.z + s.t[0],
                m[0][1] * p.x + m[1][1] * p.y + m[2][1] * p.z + s.t[1],
                m[0][2] * p.x + m[1][2] * p.y + m[2][2] * p.z + s.t[2],
            )
        })
        .collect();
    let data = CanonicalData {
        dim: 3,
        degree: can.degree,
        control_points: &points,
        form: BSplineCurveForm::Unspecified,
        knot_multiplicities: &can.knot_multiplicities,
        knots: &can.knots,
        knot_type: KnotType::Unspecified,
        weights: (!can.weights.is_empty()).then_some(can.weights.as_slice()),
        trim: None,
    };
    called(BSplineCurve::create_canonical(&data)).map(Curve::from)
}

/// `smlib_sweep_stations`: the profile placed by each station, its sections skinned through
/// (`SmApiCreateSkinPrimitive`, cubic across them or as high as their number allows), the ends
/// capped, or joined by `SmApiStitchIntoSolid`.
pub(crate) fn sweep_stations(profile: &[Profile], stations: &[Affine], end: Ends) -> Result<Body> {
    if !(2..=MAX_STATIONS).contains(&stations.len()) {
        return Err(Error::Argument);
    }
    making("smlib_sweep_stations", |k| {
        if !maps_ok(stations) {
            return Ok(Err(Error::Argument));
        }
        let curves = match parse(k, profile) {
            Ok(c) => c,
            Err(e) => return Ok(Err(e)),
        };
        if curves.len() as f64 * stations.len() as f64 > MAX_STATION_CURVES as f64 {
            return Ok(Err(Error::Argument));
        }
        // Every section is the profile carried by its station's map: the sections share the
        // profile's degrees and knots, which the skin interpolates control point by control point.
        let mut sections = Vec::with_capacity(curves.len() * stations.len());
        let mut counts = Vec::with_capacity(stations.len());
        for s in stations {
            for c in &curves {
                let Some(b) = bspline(c)? else { return Ok(Err(Error::Argument)) };
                match placed(&b, s) {
                    Ok(p) => sections.push(p),
                    Err(e) => return Ok(Err(e)),
                }
            }
            counts.push(curves.len());
        }
        let degree = (stations.len() - 1).min(3);
        let refs: Vec<Option<&Curve>> = sections.iter().map(Some).collect();
        // A profile arc every station carries onto one cylinder (a twisted straight sweep's rim):
        // its wall is made that exact cylinder once the skin is built and the wall proved on it
        // ([`solidcore_ops::sweep::skin_with_round_walls`]).
        let arcs: Vec<_> = profile
            .iter()
            .map(|c| match c {
                Profile::Arc { center, axis, radius, .. } => Some((*center, *axis, *radius)),
                _ => None,
            })
            .collect();
        let maps: Vec<_> = stations.iter().map(|s| (s.m, s.t)).collect();
        let mut r = match skin_with_round_walls(k, &counts, &refs, degree, end == Ends::Capped, &arcs, &maps) {
            Ok(r) => r,
            Err(e) => return Ok(Err(status(e))),
        };
        if end == Ends::Joined {
            // The last section lies on the first: the walls' ends are glued to their starts.
            match api_stitch_into_solid(k, Some(&mut r)) {
                Ok(s) if s.produces_a_solid => {}
                Ok(_) => return Ok(Err(Error::NotSolid)),
                Err(e) => return Ok(Err(status(e))),
            }
        }
        finish(r, end != Ends::Open)
    })
}

/// The entry checks of `smlib_screw_sweep` and `smlib_screw_sweep_radial`.
fn screw_ok(origin: [f64; 3], pitch: f64, turns: f64, tolerance: f64) -> bool {
    coord_ok(&origin)
        && pitch.is_finite()
        && pitch.abs() > 1e-6
        && pitch.abs() < MAX_COORD
        && turns.is_finite()
        && (1e-3..=SCREW_MAX_TURNS).contains(&turns)
        && tolerance.is_finite()
        && (1e-6..1e3).contains(&tolerance)
}

/// `smlib_screw_sweep` and `smlib_screw_sweep_radial` (`law`: the radial offset law, as
/// (turn, offset) pairs): solidcore-ops' screw sweep ([`solidcore_ops::sweep::screw_sweep_with`]),
/// its B-spline walls one face across the half turns with `join_spline_walls`
/// ([`solidcore_ops::sweep::ScrewWalls::Joined`]), else a face per piece. The capi's checks run
/// first, as before.
pub(crate) fn screw_sweep(
    profile: &[Profile],
    origin: [f64; 3],
    axis: [f64; 3],
    pitch: f64,
    turns: f64,
    law: Option<&[(f64, f64)]>,
    tolerance: f64,
    join_spline_walls: bool,
) -> Result<Body> {
    screw_sweep_faces(profile, origin, axis, pitch, turns, law, tolerance, join_spline_walls).map(|(body, _)| body)
}

/// [`screw_sweep`] with the profile curve each face of the body comes from (see
/// [`solidcore_ops::sweep::screw_sweep_faces_with`]).
pub(crate) fn screw_sweep_faces(
    profile: &[Profile],
    origin: [f64; 3],
    axis: [f64; 3],
    pitch: f64,
    turns: f64,
    law: Option<&[(f64, f64)]>,
    tolerance: f64,
    join_spline_walls: bool,
) -> Result<(Body, Vec<Option<usize>>)> {
    if !screw_ok(origin, pitch, turns, tolerance) {
        return Err(Error::Argument);
    }
    if let Some(law) = law {
        if law.is_empty() || law.len() > SCREW_MAX_LAW || !law.iter().all(|(t, o)| t.is_finite() && o.is_finite()) {
            return Err(Error::Argument);
        }
        for (i, (t, o)) in law.iter().enumerate() {
            let ascending = i == 0 || law.get(i - 1).is_some_and(|(p, _)| t > p);
            if !(*t >= 0.0 && *t <= turns) || !ascending || !(o.abs() < MAX_COORD) {
                return Err(Error::Argument);
            }
        }
    }
    if unit(axis).is_none() {
        return Err(Error::Argument);
    }
    let call = if law.is_some() { "smlib_screw_sweep_radial" } else { "smlib_screw_sweep" };
    let curves = ops_curves(profile);
    let walls = if join_spline_walls { solidcore_ops::sweep::ScrewWalls::Joined } else { solidcore_ops::sweep::ScrewWalls::Pieces };
    let options = solidcore_ops::sweep::ScrewSweepOptions { law, tolerance, walls };
    super::call::ops_as(call, &[], sweep_error, || solidcore_ops::sweep::screw_sweep_faces_with(&curves, origin, axis, pitch, turns, &options))
}

/// Whether `profile` lies in one half-plane through the axis: the screw sweep's own section test
/// ([`solidcore_ops::sweep::screw_section_holds_axis`]).
pub(crate) fn screw_section_holds_axis(profile: &[Profile], origin: [f64; 3], axis: [f64; 3]) -> Result<bool> {
    let curves = ops_curves(profile);
    super::call::ops_as("screw_section_holds_axis", &[], sweep_error, || solidcore_ops::sweep::screw_section_holds_axis(&curves, origin, axis))
}

/// The pick tolerance and the curve tolerance of `smlib_project_curves` and `smlib_face_section`.
fn tolerances_ok(pick: f64, tolerance: f64) -> bool {
    pick.is_finite() && pick > 0.0 && pick < 1e6 && tolerance.is_finite() && (1e-9..1e3).contains(&tolerance)
}

/// Whether `v` is longer than 1e-12, as the capi's `unit` takes a direction (the kernel's
/// distance from the origin, [`solidcore_ops::point_distance`]).
fn longer_than_1e_12(v: [f64; 3]) -> bool {
    solidcore_ops::point_distance([0.0; 3], v).is_ok_and(|d| d.value > 1e-12)
}

/// The face of `body` nearest `point` within `tolerance` (`smlib_pick::pick_faces` of one
/// point, [`solidcore_ops::pick::faces`]), as an index of its own order, with that order.
fn picked_face(call: &'static str, body: &Body, point: [f64; 3], tolerance: f64) -> Result<(solidcore_ops::Order, usize)> {
    let order = body.own_order();
    let picked = super::call::ops_as(call, &[("brep", body)], sweep_error, || solidcore_ops::pick::faces(body, &[point], tolerance))?;
    match picked {
        Ok(f) => f.first().copied().map(|f| (order, f)).ok_or(Error::NoMatch { point: 0 }),
        Err(solidcore_ops::pick::Miss::None(point)) => Err(Error::NoMatch { point }),
        Err(solidcore_ops::pick::Miss::Ambiguous(point)) => Err(Error::Ambiguous { point }),
    }
}

/// Curves solidcore-ops gave back, with their intervals, as this crate's.
fn from_ops(curves: Vec<(solidcore_ops::sweep::Curve, [f64; 2])>) -> Vec<(Profile, [f64; 2])> {
    use solidcore_ops::sweep::Curve as Ops;
    curves
        .into_iter()
        .map(|(c, interval)| {
            let c = match c {
                Ops::Line { start, end } => Profile::Line { start, end },
                Ops::Arc { center, axis, reference, radius, start, end } => Profile::Arc { center, axis, reference, radius, start, end },
                Ops::Nurbs { degree, points, knots } => Profile::Nurbs { degree, points, knots },
            };
            (c, interval)
        })
        .collect()
}

/// `smlib_project_curves`: `curves` projected along `direction` onto the face nearest
/// `face_point` (`SmBrep::CreateParallelProjectionCurves` on that face,
/// [`solidcore_ops::sweep::project_curves`]), as NURBS with their intervals; none is
/// [`Error::Empty`].
pub(crate) fn project_curves(
    body: &Body,
    face_point: [f64; 3],
    pick_tolerance: f64,
    curves: &[Profile],
    direction: [f64; 3],
    tolerance: f64,
) -> Result<Vec<(Profile, [f64; 2])>> {
    if !face_point.iter().chain(&direction).all(|x| x.is_finite()) || !tolerances_ok(pick_tolerance, tolerance) {
        return Err(Error::Argument);
    }
    // a direction of no length (not longer than 1e-12) or no curves is the capi's argument
    // refusal, before any face is picked
    if !longer_than_1e_12(direction) || curves.is_empty() || curves.len() > MAX_CURVES {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_project_curves";
    let given = ops_curves(curves);
    let (order, face) = picked_face(CALL, body, face_point, pick_tolerance)?;
    let made = super::call::ops_as(CALL, &[("brep", body)], sweep_error, || {
        solidcore_ops::sweep::project_curves(body, &order, face, &given, direction, tolerance)
    })?;
    Ok(from_ops(made))
}

/// `smlib_project_curves_with_turns`: [`project_curves`], each curve with the parameters where it
/// turns back at the outline of the face's surface seen along `direction`
/// ([`solidcore_ops::sweep::project_curves_with_turns`]).
pub(crate) fn project_curves_with_turns(
    body: &Body,
    face_point: [f64; 3],
    pick_tolerance: f64,
    curves: &[Profile],
    direction: [f64; 3],
    tolerance: f64,
) -> Result<Vec<(Profile, [f64; 2], Vec<f64>)>> {
    if !face_point.iter().chain(&direction).all(|x| x.is_finite()) || !tolerances_ok(pick_tolerance, tolerance) {
        return Err(Error::Argument);
    }
    if !longer_than_1e_12(direction) || curves.is_empty() || curves.len() > MAX_CURVES {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_project_curves_with_turns";
    let given = ops_curves(curves);
    let (order, face) = picked_face(CALL, body, face_point, pick_tolerance)?;
    let made = super::call::ops_as(CALL, &[("brep", body)], sweep_error, || {
        solidcore_ops::sweep::project_curves_with_turns(body, &order, face, &given, direction, tolerance)
    })?;
    let (curves, turns): (Vec<_>, Vec<_>) = made.into_iter().map(|(c, interval, turns)| ((c, interval), turns)).unzip();
    Ok(from_ops(curves).into_iter().zip(turns).map(|((c, interval), turns)| (c, interval, turns)).collect())
}

/// `smlib_project_curves_past_face`: [`project_curves`] with each piece on the face continued
/// past the face's edges on its surface extended ([`solidcore_ops::sweep::project_curves_past_face`]):
/// per piece, the face's curves, the continuation (`None` where there is none) and whether it was
/// cut short of the source's end. None on the face is [`Error::Empty`].
pub(crate) fn project_curves_past_face(
    body: &Body,
    face_point: [f64; 3],
    pick_tolerance: f64,
    curves: &[Profile],
    direction: [f64; 3],
    tolerance: f64,
) -> Result<Vec<(Vec<(Profile, [f64; 2])>, Option<(Profile, [f64; 2])>, bool)>> {
    if !face_point.iter().chain(&direction).all(|x| x.is_finite()) || !tolerances_ok(pick_tolerance, tolerance) {
        return Err(Error::Argument);
    }
    if !longer_than_1e_12(direction) || curves.is_empty() || curves.len() > MAX_CURVES {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_project_curves_past_face";
    let given = ops_curves(curves);
    let (order, face) = picked_face(CALL, body, face_point, pick_tolerance)?;
    let made = super::call::ops_as(CALL, &[("brep", body)], sweep_error, || {
        solidcore_ops::sweep::project_curves_past_face(body, &order, face, &given, direction, tolerance)
    })?;
    Ok(made
        .into_iter()
        .map(|p| {
            let whole = p.whole.map(|w| from_ops(vec![w])).and_then(|mut w| w.pop());
            (from_ops(p.on_face), whole, p.cut)
        })
        .collect())
}

/// `smlib_face_section`: the section of the face nearest `face_point` by the plane through
/// `plane_point` square to `plane_normal` ([`solidcore_ops::sweep::face_section`]), as NURBS
/// with their intervals; none is [`Error::Empty`].
pub(crate) fn face_section(
    body: &Body,
    face_point: [f64; 3],
    pick_tolerance: f64,
    plane_point: [f64; 3],
    plane_normal: [f64; 3],
    tolerance: f64,
) -> Result<Vec<(Profile, [f64; 2])>> {
    if !face_point.iter().chain(&plane_point).chain(&plane_normal).all(|x| x.is_finite()) || !tolerances_ok(pick_tolerance, tolerance) {
        return Err(Error::Argument);
    }
    // a plane normal of no length (not longer than 1e-12) is the capi's argument refusal,
    // before any face is picked
    if !longer_than_1e_12(plane_normal) {
        return Err(Error::Argument);
    }
    const CALL: &str = "smlib_face_section";
    let (order, face) = picked_face(CALL, body, face_point, pick_tolerance)?;
    let made = super::call::ops_as(CALL, &[("brep", body)], sweep_error, || {
        solidcore_ops::sweep::face_section(body, &order, face, plane_point, plane_normal, tolerance)
    })?;
    Ok(from_ops(made))
}
