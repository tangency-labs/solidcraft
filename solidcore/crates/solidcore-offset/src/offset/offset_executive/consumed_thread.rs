//! Not upstream (solidcore#3361): the source of a sharp inward shell of a body with a modelled
//! internal thread whose teeth the wall consumes.
//!
//! A thread's groove is a screw sweep of a section with two straight flanks and a root on a
//! cylinder of radius R about the screw axis. Each flank comes as a face per piece of each turn,
//! each with its own copy of the flank's source line; copies that are one line a whole number of
//! turns apart, read in one half-plane about the axis, are one flank. Inset by a wall t, each
//! root offsets to the cylinder of radius R + t, and each flank's exact inset, the screw offset
//! of its line (which leaves the axial plane), meets that cylinder beyond the root's corner.
//! Where the upper flank's corner on it lies more than a pitch above the lower flank's, the
//! insets of neighbouring roots meet on that cylinder: every point within R + t of the axis
//! along the thread lies in some groove's inset, so no tooth holds cavity and the cavity there
//! is bounded by the one cylinder R + t. The corners are enclosed in intervals
//! (`section_order::Flank::inverse`), so this is proved, not estimated. Only the lowest turn's
//! lower flank, the one with no groove a pitch beyond it, and the thread's end cap keep an inset
//! of their own.
//!
//! The source of the inner offset is then the body with the teeth filled to the root cylinder
//! but for that lowest turn: the body less a hole of radius R from 1.2 pitches past the end
//! cap's groove to a tenth of a pitch past the thread's far end, and less a screw sweep, with
//! the thread's own motion, of a section from the groove's middle line 1.3 pitches on, over a
//! turn and a half from the cap, reaching in from the root to a little inside the bore's wall
//! (never on it). That sweep's first face lies inside the groove, its cap in the end cap's plane
//! and its outer wall on the root cylinder, so it meets no flank. A thread with no end cap is
//! filled by one hole of radius R from a tenth of a pitch before its lowest face to a tenth past
//! its highest. The hole stops there: past the thread, material within R of the axis is not a
//! tooth (a shoulder, or a narrower plain hole on from the thread). So each open end of the
//! thread must open into a space as wide as the root, with no material within R from a
//! hundredth to a tenth of a pitch past it (clear of the faces the teeth end on, which the
//! probe would only touch). This is done only there, and where no material lies inside the
//! flanks' inner end all along the filled length: there the bore's inset covers what the
//! grooves' insets leave inside, and the filling takes off teeth only, not a core the groove
//! winds round or a web across the bore. The shell's outer operand keeps the thread.
//!
//! Upstream: none (regularized inner offsets).
//! Deviations: a fixed number of topology walks, five booleans and the interval inverses'
//! budgets (48 contractions, 4096 cells). No recursion.

use std::f64::consts::{PI, TAU};

use crate::boolean::api_brep::{boolean_difference, boolean_intersection};
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::primitive::api_curves::create_line_segment;
use crate::primitive::api_primitives::create_cylinder_on;
use crate::query::api_queries::brep_is_manifold_solid;
use crate::surface::procedural_sweep::screw_offset::ScrewOffsetSection;
use crate::surface::procedural_sweep::section_order::{Affine, Flank};
use crate::surface::procedural_sweep::{ProceduralSweep, ScrewMotion};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p1 as bp1;
use crate::topology::brep::p5::remove_topological_edges_and_vertices;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, face::p2 as face, vertex, Brep, FaceId};
use solidcore_kernel::blend::fillet_section::interval::Ivl;

/// The turns the lowest turn's sweep runs over from the end cap.
const LOW_TURNS: f64 = 1.5;
/// Where the plain hole starts past the end cap's groove, in pitches.
const HOLE_FROM: f64 = 1.2;
/// How far the lowest turn's sweep reaches past the groove's middle line, in pitches.
const LOW_HEIGHT: f64 = 1.3;
/// How far the filling runs on past the thread's open ends, in pitches: clear of the faces the
/// teeth end on there.
const PAST: f64 = 0.1;
/// Where the look for material past an open end starts, in pitches: clear of the faces the
/// teeth end on, which the probe would only touch.
const GAP: f64 = 0.01;

/// A point in the screw's axial frame: its height along the axis and its radial vector.
fn axial(motion: &ScrewMotion, p: Point3) -> (f64, Vec3) {
    let k = motion.axis();
    let d = p - motion.origin();
    let z = k.dot(d);
    (z, d - k * z)
}

fn screw_of(b: &Brep, f: FaceId) -> Result<Option<&ProceduralSweep>> {
    Ok(b.face(f)?
        .surface
        .as_ref()
        .and_then(Surface::kept_sweep)
        .filter(|s| s.screw().is_some()))
}

/// A cylinder face coaxial with `motion`, as (radius, whether its material is outside it).
fn coaxial_cylinder(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    motion: &ScrewMotion,
    tol: f64,
) -> Result<Option<(f64, bool)>> {
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::Cone(c) = surface.kind() else {
        return Ok(None);
    };
    if !c.is_cylinder() {
        return Ok(None);
    }
    let pos = c.rev().position();
    let Ok(axis) = pos.z_axis().unitize() else {
        return Ok(None);
    };
    let (_, off) = axial(motion, pos.origin());
    if axis.cross(motion.axis()).length() > 1e-9 || off.length() > tol {
        return Ok(None);
    }
    let Some(fu) = face::outer_faceuse(b, f)? else {
        return Ok(None);
    };
    let uv = b.face(f)?.uv_domain.evaluate(0.5, 0.5);
    let at = surface.evaluate_point(k, uv)?;
    let normal = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
    let normal = if b.faceuse(fu)?.orientation == OrientType::Same {
        normal
    } else {
        normal * -1.0
    };
    let (_, radial) = axial(motion, at);
    Ok(Some((c.base_radius(), normal.dot(radial) < 0.0)))
}

fn neighbours(b: &Brep, f: FaceId) -> Result<Vec<FaceId>> {
    let mut out = Vec::new();
    for e in face_edges(b, f)? {
        for g in edge::faces(b, e, None)? {
            if g != f && !out.contains(&g) {
                out.push(g);
            }
        }
    }
    Ok(out)
}

fn line(a: Point3, b: Point3) -> Result<Curve> {
    Ok(Curve::from(create_line_segment(a, b)?))
}

/// One flank of the thread, read in the half-plane of the thread's `radial`.
#[derive(Clone, Copy, Debug)]
struct FlankLine {
    /// Its line in that half-plane as (radius, height), root corner first.
    line: [(f64, f64); 2],
    /// A copy of its source line in the body.
    source: [Point3; 2],
    /// The height `source` lies above `line` (whole turns).
    above: f64,
}

impl FlankLine {
    /// The height of its root corner.
    const fn corner(&self) -> f64 {
        let [(_, height), _] = self.line;
        height
    }
}

/// The thread's parts read from a body.
struct Thread {
    motion: ScrewMotion,
    /// The unit radial direction of the half-plane the flanks are read in.
    radial: Vec3,
    /// The root's radius.
    root: f64,
    /// The flanks' inner end, inside the bore.
    inner: f64,
    /// The two flanks that bound one groove's root.
    flanks: [FlankLine; 2],
}

impl Thread {
    /// Whether the line `s` is a copy of `flank`, the same line a whole number of turns on.
    fn is_copy(&self, flank: &FlankLine, s: &[Point3; 2], tol: f64) -> bool {
        meridian_line(&self.motion, self.radial, s, tol)
            .is_some_and(|m| turns_apart(&self.motion, &flank.line, &m, tol).is_some())
    }
}

/// The line `s`, which lies in one half-plane about the axis, carried by the motion into the
/// half-plane of `radial`, as (radius, height) root corner first; `None` for a line not in one
/// half-plane about the axis.
fn meridian_line(
    motion: &ScrewMotion,
    radial: Vec3,
    s: &[Point3; 2],
    tol: f64,
) -> Option<[(f64, f64); 2]> {
    let [(za, ra), (zb, rb)] = s.map(|p| axial(motion, p));
    let (outer, (zo, ro), (zi, ri)) = if ra.length() >= rb.length() {
        (ra, (za, ra), (zb, rb))
    } else {
        (rb, (zb, rb), (za, ra))
    };
    // the inner end lies in the outer end's half-plane (or on the axis)
    if outer.length() <= tol
        || ri.cross(outer).length() > tol * outer.length()
        || ri.dot(outer) < 0.0
    {
        return None;
    }
    let across = motion.axis().cross(radial);
    let angle = det::atan2(outer.dot(across), outer.dot(radial));
    let lift = motion.pitch() * angle / TAU;
    Some([(ro.length(), zo - lift), (ri.length(), zi - lift)])
}

/// The whole turns `b` lies on from `a`, two lines root corner first in one half-plane;
/// `None` where `b` is not `a` moved along by whole turns.
fn turns_apart(
    motion: &ScrewMotion,
    a: &[(f64, f64); 2],
    b: &[(f64, f64); 2],
    tol: f64,
) -> Option<f64> {
    let pitch = motion.pitch().abs();
    let [(_, a0), _] = *a;
    let [(_, b0), _] = *b;
    let n = ((b0 - a0) / pitch).round();
    let same = a
        .iter()
        .zip(b)
        .all(|(p, q)| (p.0 - q.0).abs() <= tol && (q.1 - p.1 - n * pitch).abs() <= tol);
    same.then_some(n)
}

/// The radial direction of the source line `s`'s outer end.
fn outer_radial(motion: &ScrewMotion, s: &[Point3; 2]) -> Option<Vec3> {
    let [(_, ra), (_, rb)] = s.map(|p| axial(motion, p));
    let outer = if ra.length() >= rb.length() { ra } else { rb };
    outer.unitize().ok()
}

fn read_thread(b: &Brep, tol: f64) -> Result<Option<(Thread, Vec<FaceId>)>> {
    let mut motion: Option<ScrewMotion> = None;
    let mut radial: Option<Vec3> = None;
    let mut families: Vec<FlankLine> = Vec::new();
    let mut screws = Vec::new();
    for f in bp1::faces(b, None)? {
        let Some(sweep) = screw_of(b, f)? else {
            continue;
        };
        let Some(m) = sweep.screw().and_then(ScrewMotion::invariant_motion) else {
            return Ok(None);
        };
        if motion.as_ref().is_some_and(|first| *first != m) {
            return Ok(None);
        }
        let Some(source) = sweep.affine_screw_source()? else {
            return Ok(None);
        };
        if source.distance != 0.0 {
            return Ok(None);
        }
        if radial.is_none() {
            radial = outer_radial(&m, &source.points);
        }
        let Some(r) = radial else {
            return Ok(None);
        };
        let Some(line) = meridian_line(&m, r, &source.points, tol) else {
            return Ok(None);
        };
        if !families
            .iter()
            .any(|fam| turns_apart(&m, &fam.line, &line, tol).is_some())
        {
            families.push(FlankLine {
                line,
                source: source.points,
                above: 0.0,
            });
        }
        motion = Some(m);
        screws.push(f);
    }
    let (Some(motion), Some(radial), [f0, f1]) = (motion, radial, families.as_slice()) else {
        return Ok(None);
    };
    let (f0, mut f1) = (*f0, *f1);
    let [(root0, corner0), (inner0, end0)] = f0.line;
    let [(root1, corner1), (inner1, end1)] = f1.line;
    // the two flanks lean apart: one runs down the axis from its root corner to the bore, the
    // other up
    let (d0, d1) = (end0 - corner0, end1 - corner1);
    let lean_apart = d0 * d1 < 0.0;
    if !lean_apart {
        return Ok(None);
    }
    // the second flank of the first's groove: its root corner within a pitch of the first's,
    // on the side away from where the first runs to the bore
    let pitch = motion.pitch().abs();
    let n = if d0 < 0.0 {
        ((corner1 - corner0) / pitch).floor()
    } else {
        ((corner1 - corner0) / pitch).ceil()
    };
    for e in &mut f1.line {
        e.1 -= n * pitch;
    }
    f1.above = n * pitch;
    let root = root0.max(root1);
    let inner = inner0.min(inner1);
    let width = (f1.corner() - corner0).abs();
    if (root0 - root1).abs() > tol
        || !(inner > tol && inner < root)
        || !(width > tol && width < pitch - tol)
    {
        return Ok(None);
    }
    let thread = Thread {
        motion,
        radial,
        root,
        inner,
        flanks: [f0, f1],
    };
    Ok(Some((thread, screws)))
}

/// The height at which `flank` inset by the wall `t` into its tooth meets the cylinder R + t,
/// enclosed, in the half-plane of the flanks: of the exact inset of the screw wall, not of its
/// line. `other` is the groove's other flank. `None` where the crossing is not isolated.
fn corner(th: &Thread, flank: &FlankLine, other: &FlankLine, t: f64) -> Result<Option<Ivl>> {
    let [a, b] = flank.source;
    let [ra, rb] = flank.source.map(|p| axial(&th.motion, p).1.length());
    let radius = Affine {
        origin: Ivl::from(ra),
        rate: Ivl::from(rb) - Ivl::from(ra),
    };
    let target = Affine {
        origin: Ivl::from(th.root) + Ivl::from(t),
        rate: Ivl::from(0.0),
    };
    let family = Ivl::from(0.0);
    // the groove's middle at the root: the tooth lies on the far side of the flank from it
    let own = flank.corner();
    let middle = 0.5 * (own + other.corner());
    let mut kept: Option<Ivl> = None;
    for d in [t, -t] {
        let inset = Flank {
            section: ScrewOffsetSection::new(a, b, &th.motion, d)?,
            radius,
            distance: Affine {
                origin: Ivl::from(d),
                rate: Ivl::from(0.0),
            },
            radial: th.radial,
            cancel: None,
        };
        // an inset that is not isolated on the cylinder is no corner proved; the groove's side
        // may be such, beyond a focal point, and is not wanted
        let Ok(x) = inset.domain([target, target], family, t) else {
            continue;
        };
        let Ok(at) = inset.inverse(x, target, family) else {
            continue;
        };
        let height = at.height - Ivl::from(flank.above);
        // the inset into the tooth moves the corner away from the groove's middle
        let beyond = if own < middle {
            height.hi < own
        } else {
            height.lo > own
        };
        if beyond {
            if kept.is_some() {
                return Ok(None);
            }
            kept = Some(height);
        }
    }
    Ok(kept)
}

/// Whether the insets of neighbouring roots meet on the cylinder R + t (module comment): the
/// upper flank's corner on it lies more than a pitch above the lower flank's, proved.
fn teeth_consumed(th: &Thread, t: f64) -> Result<bool> {
    let [f0, f1] = &th.flanks;
    let (Some(a), Some(b)) = (corner(th, f0, f1, t)?, corner(th, f1, f0, t)?) else {
        return Ok(false);
    };
    let (low, up) = if f0.corner() < f1.corner() {
        (a, b)
    } else {
        (b, a)
    };
    let pitch = Ivl::from(th.motion.pitch().abs());
    Ok((up - low - pitch).lo > 0.0)
}

/// Where the thread's groove starts in the body.
enum EndCap {
    /// No end cap: the thread runs out of the body at both ends.
    Open,
    /// A plane face beside a flank that holds the axis.
    At {
        /// The height of its root edge's middle.
        middle: f64,
        /// Its radial direction.
        radial: Vec3,
        /// The turn direction the groove runs from it, +1 or -1.
        sense: f64,
    },
}

/// The thread's end cap; `None` for more than one, or a cap not read.
fn end_cap(b: &Brep, th: &Thread, screws: &[FaceId], tol: f64) -> Result<Option<EndCap>> {
    let mut caps = Vec::new();
    for &f in screws {
        for g in neighbours(b, f)? {
            let Some(plane) = super::consumed::plane(b, g)? else {
                continue;
            };
            let (_, off) = axial(&th.motion, plane.origin);
            let holds_axis = plane.normal.dot(th.motion.axis()).abs() <= 1e-9
                && plane.normal.dot(off).abs() <= tol;
            if holds_axis && !caps.iter().any(|(c, _)| *c == g) {
                caps.push((g, plane));
            }
        }
    }
    match caps.as_slice() {
        [] => Ok(Some(EndCap::Open)),
        [(cap, plane)] => {
            let on_root =
                |p: &Point3| (axial(&th.motion, *p).1.length() - th.root).abs() <= 10.0 * tol;
            let mut at_root = Vec::new();
            for e in face_edges(b, *cap)? {
                let ps: Vec<Point3> = edge::vertices(b, e, None)?
                    .iter()
                    .flatten()
                    .map(|&v| vertex::point(b, v))
                    .collect::<Result<_>>()?;
                let ends = <[Point3; 2]>::try_from(ps)
                    .ok()
                    .filter(|ends| ends.iter().all(on_root));
                if let Some([p0, p1]) = ends {
                    at_root.push((p0, p1));
                }
            }
            let [(p0, p1)] = at_root.as_slice() else {
                return Ok(None);
            };
            let (z0, r0) = axial(&th.motion, *p0);
            let (z1, _) = axial(&th.motion, *p1);
            let Ok(radial) = r0.unitize() else {
                return Ok(None);
            };
            let turning = th.motion.axis().cross(radial);
            let sense = if plane.normal.dot(turning) > 0.0 {
                1.0
            } else {
                -1.0
            };
            Ok(Some(EndCap::At {
                middle: 0.5 * (z0 + z1),
                radial,
                sense,
            }))
        }
        _ => Ok(None),
    }
}

/// The lowest and highest heights along the axis of the faces' vertices: the thread's length.
fn span(b: &Brep, motion: &ScrewMotion, faces: &[FaceId]) -> Result<(f64, f64)> {
    let mut span = (f64::INFINITY, f64::NEG_INFINITY);
    for &f in faces {
        for v in crate::topology::face::p4::vertices(b, f, None, false, None)? {
            let (z, _) = axial(motion, vertex::point(b, v)?);
            span = (span.0.min(z), span.1.max(z));
        }
    }
    Ok(span)
}

/// Whether the thread's end at the height `end` opens, along the unit `out` (the axis or its
/// reverse), into a space at least as wide as the root: no material within the root's radius of
/// the axis from `GAP` to `PAST` pitches past it, so the filling's hole, run on to `PAST`, takes
/// off nothing beyond the thread. `false` where the probe is not made.
fn opens(k: &mut Kernel, b: &Brep, th: &Thread, end: f64, out: Vec3) -> Result<bool> {
    let rise = th.motion.pitch().abs();
    let from = th.motion.origin() + th.motion.axis() * end + out * (GAP * rise);
    let Some(beyond) = made(k, |k| {
        let probe = hole(k, from, out, th.root, (PAST - GAP) * rise)?;
        boolean_intersection(k, b.clone_standing_for_self_keeping_definitions()?, probe)
    }) else {
        return Ok(false);
    };
    Ok(bp1::faces(&beyond, None)?.is_empty())
}

/// A unit vector square to the unit `d`.
fn square_to(d: Vec3) -> Result<Vec3> {
    let x = if d.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
    (x - d * d.dot(x)).unitize()
}

/// The cylinder of `radius` from `from` along the unit `along` for `height`.
fn hole(k: &mut Kernel, from: Point3, along: Vec3, radius: f64, height: f64) -> Result<Brep> {
    let x = square_to(along)?;
    let frame = Axis2Placement::new(from, x, along.cross(x));
    create_cylinder_on(k, &frame, radius, height)
}

/// `f`'s body, made apart from the caller's notifications; `None` where it fails, which leaves
/// the body to the plain offset.
fn made(k: &mut Kernel, f: impl FnOnce(&mut Kernel) -> Result<Brep>) -> Option<Brep> {
    super::cancel::privately(k, f).ok()
}

/// `b` with each of its screw faces that runs more than half a turn round the axis (each a copy
/// of `flank`) cut along the flank's lines into pieces of half a turn at most; `None` where a cut
/// fails or leaves no manifold solid. A face that runs a whole turn round, as the lowest turn of
/// flanks made in one piece leaves it, has its offset lost from the cavity, where pieces of half
/// a turn are offset.
fn half_turns(
    k: &mut Kernel,
    b: &Brep,
    th: &Thread,
    flank: &FlankLine,
    tol: f64,
) -> Result<Option<Brep>> {
    let motion = &th.motion;
    let (axis, pitch) = (motion.axis(), motion.pitch());
    let across = axis.cross(th.radial);
    let [(r0, h0), (r1, h1)] = flank.line;
    let height = |r: f64| h0 + (r - r0) * (h1 - h0) / (r1 - r0);
    let point = |r: f64, a: f64| {
        motion.origin()
            + axis * (height(r) + pitch * a / TAU)
            + (th.radial * det::cos(a) + across * det::sin(a)) * r
    };
    let mut cuts: Vec<(FaceId, Vec<Curve>)> = Vec::new();
    for f in bp1::faces(b, None)? {
        if screw_of(b, f)?.is_none() {
            continue;
        }
        // the face's turn, unwound from its corners, and its radii
        let (mut turn, mut radius) = ((f64::INFINITY, f64::NEG_INFINITY), (f64::INFINITY, 0.0_f64));
        for v in crate::topology::face::p4::vertices(b, f, None, false, None)? {
            let (z, rad) = axial(motion, vertex::point(b, v)?);
            let r = rad.length();
            let phi = det::atan2(rad.dot(across), rad.dot(th.radial));
            let a = phi + TAU * ((z - height(r)) / pitch - phi / TAU).round();
            turn = (turn.0.min(a), turn.1.max(a));
            radius = (radius.0.min(r), radius.1.max(r));
        }
        let span = turn.1 - turn.0;
        let pieces = (span / PI - 1e-6).ceil();
        let curves = (1..8_u32)
            .map(f64::from)
            .take_while(|&j| j < pieces)
            .map(|j| {
                let a = turn.0 + span * j / pieces;
                line(point(radius.0, a), point(radius.1, a))
            })
            .collect::<Result<Vec<_>>>()?;
        if !curves.is_empty() {
            cuts.push((f, curves));
        }
    }
    if cuts.is_empty() {
        return Ok(Some(b.clone_standing_for_self_keeping_definitions()?));
    }
    let mut out = b.clone_standing_for_self_keeping_definitions()?;
    for (f, curves) in cuts {
        let (editing, doing) = (out.editing_enabled(), k.context.doing_boolean());
        out.set_editing_enabled(true);
        k.context.set_doing_boolean(true);
        let merged = crate::topology::brep::p3::with_kernel_callbacks(k, &mut out, |k, b, env| {
            solidcore_kernel::topology::brep::p10::merge_curves_on_surface(
                k,
                b,
                env,
                &|e, _| crate::topology::loopuse::notify_ref(crate::error::EntityRef::Edge(e)),
                f,
                tol,
                &curves,
                None,
                false,
            )
        });
        out.set_editing_enabled(editing);
        k.context.set_doing_boolean(doing);
        out.refresh_cached_topology();
        if merged?.0.len() != curves.len() {
            return Ok(None);
        }
    }
    // each piece's surface no longer than the piece: one that runs on round the whole thread has
    // its offset extended round turns the piece's offset meets its neighbour's on again
    let mut screws = Vec::new();
    for f in bp1::faces(&out, None)? {
        if screw_of(&out, f)?.is_some() {
            screws.push(f);
        }
    }
    for f in screws {
        crate::topology::face::p1::shrink_geometry_exactly(
            k,
            &mut out,
            f,
            &crate::topology::loopuse::notify_ref,
        )?;
    }
    out.refresh_cached_topology();
    Ok(brep_is_manifold_solid(&out)?.then_some(out))
}

/// The source of the inner offset of `b` by the wall `t` with a consumed internal thread's teeth
/// filled (module comment); `None` where `b` has no such thread, the wall leaves a tooth some
/// cavity, material lies inside the flanks, an open end of the thread does not open into a space
/// as wide as the root (a shoulder, or a narrower hole on past it), or the filled body is not
/// the one described (a second end cap).
pub(super) fn regularize(
    k: &mut Kernel,
    b: &Brep,
    open: &[FaceId],
    t: f64,
) -> Result<Option<Brep>> {
    let tol = b.tolerance();
    if !open.is_empty() {
        return Ok(None);
    }
    let Some((th, screws)) = read_thread(b, tol)? else {
        return Ok(None);
    };
    // the roots: coaxial cylinders at the root radius beside the flanks, the material outside;
    // and the innermost wall beside them, the flanks' inner end or a crest of the bore
    let mut roots = Vec::new();
    let mut innermost = th.inner;
    for &f in &screws {
        for g in neighbours(b, f)? {
            if let Some((r, outside)) = coaxial_cylinder(k, b, g, &th.motion, tol)? {
                if (r - th.root).abs() <= tol {
                    if !outside {
                        return Ok(None);
                    }
                    if !roots.contains(&g) {
                        roots.push(g);
                    }
                } else {
                    innermost = innermost.min(r);
                }
            }
        }
    }
    if roots.is_empty() || !teeth_consumed(&th, t)? {
        return Ok(None);
    }
    let Some(cap) = end_cap(b, &th, &screws, tol)? else {
        return Ok(None);
    };
    let axis = th.motion.axis();
    let pitch = th.motion.pitch();
    let rise = pitch.abs();
    let thread: Vec<FaceId> = screws.iter().chain(&roots).copied().collect();
    let (low, high) = span(b, &th.motion, &thread)?;
    // the filled length, along the thread only and a little on past each open end, which opens
    // into a space as wide as the root (else the hole would take off material beyond the thread,
    // which is not a tooth): from the lowest to the highest of the thread's faces with no end
    // cap, else from a pitch before the cap's groove on to the thread's far end
    let (start, along, length) = match cap {
        EndCap::Open => {
            if !opens(k, b, &th, low, axis * -1.0)? || !opens(k, b, &th, high, axis)? {
                return Ok(None);
            }
            let start = th.motion.origin() + axis * (low - PAST * rise);
            (start, axis, high - low + 2.0 * PAST * rise)
        }
        EndCap::At { middle, sense, .. } => {
            let along = if sense * pitch > 0.0 {
                axis
            } else {
                axis * -1.0
            };
            let end = if along.dot(axis) > 0.0 { high } else { low };
            if !opens(k, b, &th, end, along)? {
                return Ok(None);
            }
            // the far end's distance from the cap's groove, past the plain hole's start
            let ahead = (end - middle) * along.dot(axis);
            if ahead <= HOLE_FROM * rise {
                return Ok(None);
            }
            let o = th.motion.origin() + axis * middle;
            (o - along * rise, along, rise + ahead + PAST * rise)
        }
    };
    // the bore is open inside the flanks all along it, so the bore's inset covers what the
    // grooves' insets leave inside, and the filling takes off teeth only (not a core the groove
    // winds round, or a web across the bore). The lowest turn's sweep reaches in as far, clear
    // of the bore's wall: on it, the cut would leave slivers.
    let slim = innermost - (100.0 * tol).max(1e-3 * innermost);
    let room = slim > 0.0;
    if !room {
        return Ok(None);
    }
    let Some(inside) = made(k, |k| {
        let core = hole(k, start, along, slim, length)?;
        boolean_intersection(k, b.clone_standing_for_self_keeping_definitions()?, core)
    }) else {
        return Ok(None);
    };
    if !bp1::faces(&inside, None)?.is_empty() {
        return Ok(None);
    }
    let (filled, lower) = match cap {
        EndCap::Open => {
            let filled = made(k, |k| {
                let through = hole(k, start, axis, th.root, length)?;
                let mut source = boolean_difference(
                    k,
                    b.clone_standing_for_self_keeping_definitions()?,
                    through,
                )?;
                remove_topological_edges_and_vertices(k, &mut source, None, None)?;
                Ok(source)
            });
            (filled, None)
        }
        EndCap::At {
            middle,
            radial,
            sense,
        } => {
            let o = th.motion.origin() + axis * middle;
            let at = |r: f64, v: f64| o + radial * r + along * v;
            let top = LOW_HEIGHT * rise;
            let (c0, c1, c2, c3) = (
                at(slim, 0.0),
                at(th.root, 0.0),
                at(th.root, top),
                at(slim, top),
            );
            let sweep_axis = if sense > 0.0 { axis } else { axis * -1.0 };
            let filled = made(k, |k| {
                // on from the plain hole's start to where the filled length ends
                let plain_from = rise + HOLE_FROM * rise;
                let plain = hole(
                    k,
                    start + along * plain_from,
                    along,
                    th.root,
                    length - plain_from,
                )?;
                let source =
                    boolean_difference(k, b.clone_standing_for_self_keeping_definitions()?, plain)?;
                let profile = [(c0, c1), (c1, c2), (c2, c3), (c3, c0)]
                    .into_iter()
                    .map(|(p, q)| line(p, q))
                    .collect::<Result<Vec<_>>>()?;
                let low = crate::sweep::screw::screw_sweep(
                    k,
                    &profile,
                    th.motion.origin(),
                    sweep_axis,
                    pitch,
                    LOW_TURNS,
                    (tol * 10.0).max(1e-6),
                )?;
                let mut source = boolean_difference(k, source, low)?;
                remove_topological_edges_and_vertices(k, &mut source, None, None)?;
                Ok(source)
            });
            // the lower flank's root corner lies on the cap's side of the groove
            let [f0, f1] = th.flanks;
            let lower = if (f0.corner() - f1.corner()) * along.dot(axis) < 0.0 {
                f0
            } else {
                f1
            };
            (filled, Some(lower))
        }
    };
    let Some(mut source) = filled else {
        return Ok(None);
    };
    source.refresh_cached_topology();
    if !brep_is_manifold_solid(&source)? {
        return Ok(None);
    }
    // only the lowest turn's lower flank is left of the thread's screw walls
    for f in bp1::faces(&source, None)? {
        let Some(sweep) = screw_of(&source, f)? else {
            continue;
        };
        let kept = sweep.affine_screw_source()?;
        let is_lower = match (kept, &lower) {
            (Some(s), Some(flank)) => s.distance == 0.0 && th.is_copy(flank, &s.points, tol),
            _ => false,
        };
        if !is_lower {
            return Ok(None);
        }
    }
    // the lowest turn's flank in pieces of half a turn ([`half_turns`]), or as it is where they
    // cannot be cut
    if let Some(flank) = lower {
        if let Ok(Some(cut)) =
            super::cancel::privately(k, |k| half_turns(k, &source, &th, &flank, tol))
        {
            source = cut;
        }
    }
    // the copy's seams turned clear of features and its seam splits joined, as the shell's retry
    // for them does (`shell_seams`, `Clearance::Features`): a feature that needs them (a notch's
    // wall split at its seam) does not leave the copy to that retry, which turns the roots' seams
    // each its own way before the filling. The copy makes the cavity only: the turns stay.
    let mut cleared = source.clone_standing_for_self_keeping_definitions()?;
    let turned = super::cancel::privately(k, |k| {
        crate::offset::shell_seams::seams_clear_of_loops(
            k,
            &mut cleared,
            &[],
            crate::offset::shell_seams::Clearance::Features,
        )
    });
    if turned.is_ok() && brep_is_manifold_solid(&cleared)? {
        source = cleared;
    }
    Ok(Some(source))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::create_box;
    use crate::sweep::screw::screw_sweep;

    /// The groove of an internal M6 x 1 thread, wound `turns` up the z axis through `origin`
    /// from there: 60 degree flanks from the minor radius 2.4585, where the bore leaves them, out
    /// to a root P/8 wide at radius 3. (Further in, the turns would meet, and the sweep join
    /// them.)
    fn m6_groove(k: &mut Kernel, origin: Point3, pitch: f64, turns: f64) -> Brep {
        let inner = 4.917 / 2.0;
        let low = pitch.abs() / 16.0;
        let high = low + (3.0 - inner) / 3f64.sqrt();
        let at = |r: f64, z: f64| origin + Vec3::new(0.0, r, z);
        let c = [
            at(inner, -high),
            at(3.0, -low),
            at(3.0, low),
            at(inner, high),
        ];
        let profile: Vec<Curve> = (0..4)
            .map(|i| line(c[i], c[(i + 1) % 4]).unwrap())
            .collect();
        screw_sweep(k, &profile, origin, Vec3::Z, pitch, turns, 1e-4).unwrap()
    }

    /// A 20 x 20 x 20 block bored to radius 2.5 about x = y = 10 from z = `bore_from` up out of
    /// the top, and grooved M6 x 1 from z = 4 up out of the top.
    fn tapped(k: &mut Kernel, bore_from: f64) -> Brep {
        let block = create_box(k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 20.0).unwrap();
        let axis = Point3::new(10.0, 10.0, 0.0);
        let bore = hole(
            k,
            axis + Vec3::Z * bore_from,
            Vec3::Z,
            2.5,
            21.0 - bore_from,
        )
        .unwrap();
        let bored = boolean_difference(k, block, bore).unwrap();
        let groove = m6_groove(k, axis + Vec3::Z * 4.0, 1.0, 17.0);
        boolean_difference(k, bored, groove).unwrap()
    }

    /// solidcore#3361: with the bore open all along the thread, the source is filled: of the
    /// thread's screw walls only the lowest turn's lower flank is left (checked in
    /// `regularize`). With the bore from z = 10, the groove's turns below it wind round a solid
    /// core, which the bore's inset does not cover and a hole of the root's radius would take
    /// off: the body is left to the plain offset.
    #[test]
    fn a_thread_is_filled_only_where_the_bore_is_open_inside_it() {
        let mut k = Kernel::default();
        let open = tapped(&mut k, -1.0);
        let filled = regularize(&mut k, &open, &[], 1.2).unwrap();
        let filled = filled.expect("a thread round an open bore is filled");
        assert!(filled.face_list().len() < open.face_list().len() / 2);
        let cored = tapped(&mut k, 10.0);
        assert!(regularize(&mut k, &cored, &[], 1.2).unwrap().is_none());
    }

    /// A 20 x 20 x 12 block bored to radius 2.5 through and grooved M6 x 1 from z = `groove_from`
    /// up out of the top, with (`after`) a 20 x 20 x 8 block on top of it bored through to that
    /// radius: past the thread's top end, a shoulder or a counterbore.
    fn tapped_under(k: &mut Kernel, groove_from: f64, after: Option<f64>) -> Brep {
        let axis = Point3::new(10.0, 10.0, 0.0);
        let block = create_box(k, Point3::new(0.0, 0.0, 0.0), 20.0, 20.0, 12.0).unwrap();
        let bore = hole(k, axis - Vec3::Z, Vec3::Z, 2.5, 14.0).unwrap();
        let bored = boolean_difference(k, block, bore).unwrap();
        let turns = 13.0 - groove_from;
        let groove = m6_groove(k, axis + Vec3::Z * groove_from, 1.0, turns);
        let tapped = boolean_difference(k, bored, groove).unwrap();
        let Some(r) = after else {
            return tapped;
        };
        let top = create_box(k, Point3::new(0.0, 0.0, 12.0), 20.0, 20.0, 8.0).unwrap();
        let bore = hole(k, axis + Vec3::Z * 11.0, Vec3::Z, r, 10.0).unwrap();
        let top = boolean_difference(k, top, bore).unwrap();
        crate::boolean::api_brep::boolean_union(k, tapped, top).unwrap()
    }

    /// solidcore#3361 review: the filling's hole of the root's radius runs along the thread only.
    /// Past the thread's top end, a plain hole of radius 2.75 (between the bore's 2.5 and the
    /// root's 3) leaves material within the root's radius that is no tooth: the body is left to
    /// the plain offset, with no end cap (a thread through the lower block) and with one (a
    /// thread from z = 4). A counterbore of radius 3.5 there is as wide as the root: the body is
    /// filled, and the filling takes off nothing of the upper block.
    #[test]
    fn a_thread_is_filled_only_along_its_length_and_where_its_ends_open_out() {
        use crate::mass::integrator::properties::brep_volume_default;
        let mut k = Kernel::default();
        for groove_from in [-1.0, 4.0] {
            let shoulder = tapped_under(&mut k, groove_from, Some(2.75));
            assert!(
                regularize(&mut k, &shoulder, &[], 1.2).unwrap().is_none(),
                "groove from {groove_from}: a plain hole narrower than the root past the thread"
            );
            let alone = tapped_under(&mut k, groove_from, None);
            let mut alone = regularize(&mut k, &alone, &[], 1.2)
                .unwrap()
                .expect("a thread out of the top is filled");
            let counterbored = tapped_under(&mut k, groove_from, Some(3.5));
            let mut counterbored = regularize(&mut k, &counterbored, &[], 1.2)
                .unwrap()
                .expect("a thread into a counterbore is filled");
            let upper = 8.0 * (400.0 - PI * 3.5 * 3.5);
            let alone = brep_volume_default(&k, &mut alone, 1e-9).unwrap();
            let got = brep_volume_default(&k, &mut counterbored, 1e-9).unwrap() - alone;
            assert!(
                (got - upper).abs() < 1e-6 * upper,
                "groove from {groove_from}: the upper block {got}, want {upper}"
            );
            if groove_from < 0.0 {
                // the lower block filled to the root's radius all along
                let want = 20.0 * 20.0 * 12.0 - PI * 9.0 * 12.0;
                assert!((alone - want).abs() < 1e-6 * want, "{alone}, want {want}");
            }
        }
    }

    /// solidcore#3361: the groove's flank faces, one per piece of each turn, each with its own
    /// copy of its source line a turn on from the last, read as two flanks bounding a root P/8
    /// wide at radius 3, for either hand.
    #[test]
    fn a_grooves_flank_pieces_read_as_two_flanks_round_one_root() {
        for pitch in [1.0, -1.0] {
            let mut k = Kernel::default();
            let groove = m6_groove(&mut k, Point3::new(0.0, 0.0, 0.0), pitch, 4.0);
            let (th, screws) = read_thread(&groove, groove.tolerance())
                .unwrap()
                .expect("a thread");
            assert!(screws.len() > 2, "pitch {pitch}: the flanks come in pieces");
            assert!(
                (th.root - 3.0).abs() < 1e-9,
                "pitch {pitch}: root {}",
                th.root
            );
            assert!((th.inner - 4.917 / 2.0).abs() < 1e-9, "pitch {pitch}");
            let width = (th.flanks[1].corner() - th.flanks[0].corner()).abs();
            assert!((width - 0.125).abs() < 1e-9, "pitch {pitch}: width {width}");
        }
    }

    /// solidcore#3361: the M6 x 1 teeth are consumed from the wall where the root's width w plus
    /// the two mitres' carries t (1 - sin b) / cos b reach the pitch, b = 30 degrees:
    /// t = (P - w) cos b / (2 (1 - sin b)) = 0.875 cos 30 = 0.7578. The certificate encloses the
    /// exact insets of the screw walls, which differ from their lines' by less than the margins
    /// here.
    #[test]
    fn m6_teeth_are_consumed_from_a_wall_of_0_758() {
        let mut k = Kernel::default();
        let groove = m6_groove(&mut k, Point3::new(0.0, 0.0, 0.0), 1.0, 4.0);
        let (th, _) = read_thread(&groove, groove.tolerance())
            .unwrap()
            .expect("a thread");
        for (t, consumed) in [
            (0.5, false),
            (0.75, false),
            (0.77, true),
            (1.2, true),
            (2.0, true),
        ] {
            assert_eq!(teeth_consumed(&th, t).unwrap(), consumed, "wall {t}");
        }
    }
}
