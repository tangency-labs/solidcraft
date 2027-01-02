//! Filling a closed loop of a body's edges with one face, bounded by the body's own edges,
//! whole: the loop's plane when its edges certainly lie in one, otherwise a B-spline height field
//! over the loop's best-fit plane (`solidcraft_geom::fill::fill_loop`). The face is assembled on
//! the body's own edge records (`sew::assemble`) and built by SMLib. The height field's
//! parameters are plane coordinates, so each edge's pcurve is its exact projection onto the
//! plane.
//!
//! The general fill, which also meets the faces beside the loop with G1 … G4, passes through
//! given points, and fills loops that bound no height field, is a patch whose boundary rows are
//! the loop's own edges (`solidcraft_geom::fill_iso`): each edge's pcurve is a straight line in
//! (u, v), affine in the edge's own parameter. It takes loops of one to sixteen line, spline or
//! rational edges (a circle's arc on the NURBS form SMLib holds it as); the frames across each
//! edge are read off the neighbouring face's record surface, with its exact derivatives to the
//! order asked: the neighbour as a height over its tangent plane to that order
//! (`solidcraft_geom::linkage`).

use cad_geom::det::DetMath;
use cad_geom::flat_loop::{FlatLoop, LoopOutline, draw, holed_outlines};
use solidcore_ops::eval_curve::ExactCurve;
use solidcore_ops::eval_surface::{ExactSurface, Starts};
use solidcore_record::brep::{self as b, Curve2};
use solidcore_record::{Plane, Vec3};
use solidcraft_geom::bspline::{HPoint, SplineError};
use solidcraft_geom::fill_general::{Across, Station};
use solidcraft_geom::fill_iso::{IsoEdge, IsoFill, IsoSpec};
use solidcraft_geom::fill_matched::{MatchedFill, MatchedSpec};
use solidcraft_geom::prelude::*;

use crate::body::Body;

use crate::bridge::Continuity;
use crate::history::{Change, EdgeOrigin, EdgeProv, FaceProv, History};
use crate::sew::{PartEdge, PartFace, PartUse, Parts, assemble};
use crate::surfaces::nearest_rim_edge;
use crate::{KernelError, Result};
use solidcore_nurbs::fill_mirror::{corner_clash, square_to};
use solidcore_nurbs::loop_bulge::{past_patches, past_sheet, turning_joints};
use solidcore_nurbs::loop_dome::{dome_loop, opens_inward};
pub use solidcraft_kernel_api::op_values::{PastHeights, PatchReport, PatchSpec};

mod path;
mod rechart;

pub use path::patch_path;

/// Rebuild one singular subdivision chart on its original exact rim. This is
/// deliberately separate from exact generic NURBS sheet construction.
pub(crate) fn rechart_tensor(
    body: &Body,
    source: &solidcraft_geom::bspline::NurbsSurface,
    wires: &[Vec<[f64; 2]>],
    tolerance: f64,
) -> Result<(Body, f64)> {
    rechart_tensor_at_depth(body, source, wires, tolerance, 0)
}

fn rechart_tensor_at_depth(
    body: &Body,
    source: &solidcraft_geom::bspline::NurbsSurface,
    wires: &[Vec<[f64; 2]>],
    tolerance: f64,
    depth: usize,
) -> Result<(Body, f64)> {
    let [wire] = wires else {
        return Err(KernelError::Invalid("recharting a singular subdivision patch requires one simple exterior trim".into()));
    };
    let trim = solidcore_ops::form_fill::rechart::trim(wire).map_err(|error| KernelError::Invalid(error.to_string()))?;
    let (domain, rectangular) = (trim.domain, trim.rectangular);
    if rectangular && let Some(sheet) = rechart::pole_atlas(source, domain)? {
        return Ok((sheet, 0.0));
    }
    if depth == 0 && rectangular {
        // Small exact restrictions make the new corner chart both more accurate
        // and cheaper than exhausting a large, potentially folded single fit.
        return partition_tensor(source, tolerance, depth, domain);
    }
    let record = body.record();
    let [face] = record.faces.as_slice() else { return Err(KernelError::Invalid("recharting requires one source face".into())) };
    let [b::Loop::Edges { edges: rim }] = face.loops.as_slice() else { return Err(KernelError::Invalid("recharting requires one edge loop".into())) };
    let chain = rim.iter().map(|edge_use| (edge_use.edge as usize, edge_use.forward)).collect::<Vec<_>>();
    let pieces = loop_pieces(record, &chain)?;
    let edges = pieces.iter().map(|piece| iso_edge(record, piece)).collect::<Result<Vec<_>>>()?;
    let boundary_uv = |k: usize, t: f64| {
        let piece = pieces.get(k)?;
        let edge = record.edges.get(piece.edge)?;
        let edge_use = rim.iter().find(|edge_use| edge_use.edge as usize == piece.edge)?;
        let t = on_record(edge, piece.interval, piece.forward, t);
        solidcore_ops::pcurve::eval(&edge_use.pcurve, t)
    };
    let attempted = rechart::fit(source, &edges, wire, &boundary_uv, tolerance).and_then(|(fill, deviation)| {
        let sheet = quilt_body(body, record, &pieces, &fill, face_tolerance(body))?;
        checked_rechart(&sheet)?;
        Ok((sheet, deviation))
    });
    let error = match attempted {
        Ok(result) => return Ok(result),
        Err(error) => error,
    };
    // A triangle/pole chart may fold on a twisted rectangular region. Partition
    // that region along exact source isocurves; regular restricted children stay
    // exact, and only a child still containing a singular corner is refitted.
    // This changes the atlas rather than moving a check to hide a singularity.
    if depth >= 3 || !rectangular {
        return Err(error);
    }
    partition_tensor(source, tolerance, depth, domain)
}

fn partition_tensor(source: &solidcraft_geom::bspline::NurbsSurface, tolerance: f64, depth: usize, domain: [[f64; 2]; 2]) -> Result<(Body, f64)> {
    let domains = solidcore_ops::form_fill::rechart::quarters(domain).map_err(|error| KernelError::Invalid(error.to_string()))?;
    let mut sheets = Vec::with_capacity(4);
    let mut deviation = 0.0_f64;
    for domain in domains {
        let cropped = rechart::restricted(source, domain)?;
        let boundaries = [solidcore_ops::form_fill::rechart::rectangle(domain).to_vec()];
        let exact = crate::nurbs_region_sheet(&cropped, &boundaries)?;
        let (sheet, distance) = if checked_rechart(&exact).is_ok() {
            (exact, 0.0)
        } else {
            rechart_tensor_at_depth(&exact, &cropped, &boundaries, tolerance, depth + 1)?
        };
        sheets.push(sheet);
        deviation = deviation.max(distance);
    }
    let sheet = crate::stitch(&sheets.iter().collect::<Vec<_>>(), 1e-7)?;
    checked_rechart(&sheet)?;
    Ok((sheet, deviation))
}

fn checked_rechart(sheet: &Body) -> Result<()> {
    let native = solidcraft_smlib::Brep::from_record(sheet.record(), true).map_err(|e| crate::smlib_error("recharted subdivision sheet", e))?;
    let checked = native.check(solidcraft_smlib::CheckLevel::All).map_err(|e| crate::smlib_error("recharted subdivision sheet", e))?;
    if !checked.is_valid() {
        return Err(KernelError::Invalid(format!("recharted subdivision sheet failed native validation: {checked}")));
    }
    Ok(())
}

/// How far (degrees) a G1 … G4 patch's normal may turn from its neighbour's along the loop.
pub const PATCH_ANGLE_TOL_DEG: f64 = 0.05;

/// A spline error as the patch reports it.
fn spline_error(e: SplineError) -> KernelError {
    match e {
        SplineError::Unsupported(m) => KernelError::Invalid(format!("not supported yet: {m}")),
        other => KernelError::Invalid(format!("cannot fill the loop: {other}")),
    }
}

/// [`crate::patch_edges`] meeting the faces beside the loop with the continuity `spec` asks for
/// and passing through its points; a plain spec is exactly [`patch_edges_crowned`]. Its history
/// is over `[body]`: the face is new, its edges the body's own.
pub fn patch_edges_with(body: &Body, at: &[Vec3], spec: &PatchSpec) -> Result<Body> {
    patch_edges_report(body, at, spec).map(|(b, _)| b)
}

/// [`patch_edges_report`] on a loop whose picks may lie on several surfaces (each surface of a ring
/// made by separate blends, #23659). `bodies[0]` is the body the patch names; the others are the
/// surfaces a pick may also lie on. When some pick lies on an edge of another surface and not of
/// the first, those surfaces and the first are sewn together (tolerance 0) and the loop is filled
/// on that, each edge with a continuity of its own found on the sewn surfaces (#36444); otherwise
/// on the first. With it, what the fill achieved.
pub fn patch_edges_across(bodies: &[&Body], at: &[Vec3], spec: &PatchSpec) -> Result<(Body, PatchReport)> {
    match patch_parts(bodies, at)?[..] {
        [one] => patch_edges_report(one, at, spec),
        ref parts => patch_edges_report(&crate::surfaces::stitch(parts, 0.0)?, at, spec),
    }
}

/// The surfaces of `bodies` the loop picked at `at` runs over, as [`patch_edges_across`] takes them:
/// the first alone, or the first and the others that hold a pick, to be sewn together.
///
/// # Errors
/// [`KernelError::Invalid`] for no body.
pub fn patch_parts<'a>(bodies: &[&'a Body], at: &[Vec3]) -> Result<Vec<&'a Body>> {
    let first = *bodies.first().ok_or_else(|| KernelError::Invalid("a patch needs a body".into()))?;
    Ok(match loop_owners(bodies, at) {
        Some(owners) => owners.iter().filter_map(|k| bodies.get(*k).copied()).collect(),
        None => vec![first],
    })
}

/// [`patch_edges_across`] on picks that may lie on several closed loops apart from each other: one
/// patch for each loop, in the order of the loops' first picks (#15922). `spec`'s edges with a
/// continuity of their own or in a mirror plane go to the loop they are on, and its crown is each
/// loop's own; points to pass through name no loop, so with several loops they are refused.
/// `patch` fills one loop as [`patch_edges_across`] does and `sew` sews surfaces together: the
/// caller's own, so that the kernel that holds the bodies makes each step.
///
/// # Errors
/// Those of `patch` and `sew`, and points to pass through with several loops.
pub fn patch_loops_across_with(
    bodies: &[&Body],
    at: &[Vec3],
    spec: &PatchSpec,
    patch: impl Fn(&[&Body], &[Vec3], &PatchSpec) -> Result<(Body, PatchReport)>,
    sew: impl Fn(&[&Body]) -> Result<Body>,
) -> Result<Vec<(Body, PatchReport)>> {
    // One loop first, so what is one loop to the fill stays one.
    let refused = match patch(bodies, at, spec) {
        Ok(made) => return Ok(vec![made]),
        Err(refused) => refused,
    };
    let Some(groups) = separate_loops(bodies, at, spec, sew)? else { return Err(refused) };
    if !spec.points.is_empty() {
        return Err(KernelError::Invalid("points to pass through need a patch on one loop of edges: patch the other loops on their own".into()));
    }
    groups.into_iter().map(|(at, edges, mirrors)| patch(bodies, &at, &PatchSpec { edges, mirrors, ..spec.clone() })).collect()
}

/// The picks of one loop, its edges with a continuity of their own and those in a mirror plane.
type LoopPicks = (Vec<Vec3>, Vec<(Vec3, Continuity)>, Vec<(Vec3, Option<Plane>)>);

/// The picks `at` and the edges `spec` names, parted where their edges have no vertex in common, in
/// the order of `at`; `None` where they are all of one piece, or a pick is on no edge (the fill
/// then says so). An edge of `spec` that no part holds goes to the first, where the fill refuses it.
fn separate_loops(bodies: &[&Body], at: &[Vec3], spec: &PatchSpec, sew: impl Fn(&[&Body]) -> Result<Body>) -> Result<Option<Vec<LoopPicks>>> {
    let Some(&first) = bodies.first().filter(|_| (2..=10_000).contains(&at.len()) && spec.edges.len().max(spec.mirrors.len()) <= 10_000) else {
        return Ok(None);
    };
    let sewn = match loop_owners(bodies, at) {
        Some(owners) => {
            let parts: Vec<&Body> = owners.iter().filter_map(|k| bodies.get(*k).copied()).collect();
            Some(sew(&parts)?)
        }
        None => None,
    };
    let body = sewn.as_ref().unwrap_or(first);
    body.require_brep("patch")?;
    let record = crate::native::shared_brep_record(body)?;
    let reach = pick_reach(body);
    let ends = |p: Vec3| nearest_rim_edge(&record, p, reach).and_then(|(_, e)| record.edges.get(e)).map(|e| e.vertices);
    // Each part's vertices beside its picks; a pick that touches several parts makes them one.
    let mut parts: Vec<(Vec<u32>, LoopPicks)> = Vec::new();
    for p in at {
        let Some(vertices) = ends(*p) else { return Ok(None) };
        let mut joined: Option<usize> = None;
        let mut k = 0;
        while k < parts.len() {
            if !parts.get(k).is_some_and(|(v, _)| vertices.iter().any(|x| v.contains(x))) {
                k += 1;
                continue;
            }
            match joined {
                None => {
                    joined = Some(k);
                    k += 1;
                }
                Some(to) => {
                    let (v, (picks, ..)) = parts.remove(k);
                    if let Some((kept, (at, ..))) = parts.get_mut(to) {
                        kept.extend(v);
                        at.extend(picks);
                    }
                }
            }
        }
        match joined.and_then(|k| parts.get_mut(k)) {
            Some((v, (picks, ..))) => {
                v.extend(vertices);
                picks.push(*p);
            }
            None => parts.push((vertices.to_vec(), (vec![*p], Vec::new(), Vec::new()))),
        }
    }
    if parts.len() < 2 {
        return Ok(None);
    }
    let part_of = |parts: &[(Vec<u32>, LoopPicks)], p: Vec3| {
        ends(p).and_then(|ends| parts.iter().position(|(v, _)| ends.iter().any(|x| v.contains(x)))).unwrap_or(0)
    };
    for (p, g) in &spec.edges {
        let k = part_of(&parts, *p);
        if let Some((_, (_, edges, _))) = parts.get_mut(k) {
            edges.push((*p, *g));
        }
    }
    for (p, plane) in &spec.mirrors {
        let k = part_of(&parts, *p);
        if let Some((_, (.., mirrors))) = parts.get_mut(k) {
            mirrors.push((*p, *plane));
        }
    }
    Ok(Some(parts.into_iter().map(|(_, picks)| picks).collect()))
}

/// How far from an edge of `body` a pick may lie and still be that edge's: the features before
/// the patch may build the edge a little away from where it was when the design was saved.
fn pick_reach(body: &Body) -> f64 {
    body.size() * 0.05 + 1e-6
}

/// The bodies (indices into `bodies`, the first among them) holding the edges picked at `at`,
/// when some pick is on another body than the first; `None` when every pick is on the first, or
/// one is on none (the fill then reports it).
///
/// A pick on an edge of the first body is the first body's. Any other pick is the body's whose
/// edge comes nearest it, within the reach the fill itself finds a pick's edge in on that body
/// ([`pick_reach`]), the first body among them: a loop across several surfaces follows its edges
/// as far as a loop on one surface does when an earlier feature builds them a little elsewhere.
fn loop_owners(bodies: &[&Body], at: &[Vec3]) -> Option<Vec<usize>> {
    // The distance from `p` to the nearest edge's polyline, drawn within `tol`.
    let nearest = |b: &Body, p: Vec3, tol: f64| b.nearest_edge(p, tol).ok().flatten().map(|(_, d)| d);
    let drawn = |b: &Body| (b.size() * 1e-4).max(1e-6);
    let first = bodies.first()?;
    let mut owners = vec![0];
    for p in at {
        // A pick within ten times the drawing tolerance of an edge's polyline lies on that edge.
        let tol = drawn(first);
        if nearest(first, *p, tol).is_some_and(|d| d <= tol * 10.0) {
            continue;
        }
        // The first of the nearest wins a tie, so the first body before any other.
        let within = |(k, b): (usize, &&Body)| nearest(b, *p, drawn(b)).filter(|d| *d <= pick_reach(b)).map(|d| (k, d));
        let (k, _) = bodies.iter().enumerate().filter_map(within).min_by(|a, b| a.1.total_cmp(&b.1))?;
        if !owners.contains(&k) {
            owners.push(k);
        }
    }
    (owners.len() > 1).then_some(owners)
}

/// [`patch_edges_with`] and what the fill achieved.
pub fn patch_edges_report(body: &Body, at: &[Vec3], spec: &PatchSpec) -> Result<(Body, PatchReport)> {
    crate::checks::patch_edges_with(at, spec)?;
    if spec.is_plain() {
        body.require_brep("patch")?;
        let record = crate::native::shared_brep_record(body)?;
        let chain = picked_loop(&record, at, pick_reach(body))?;
        return fill_chain_report(body, &record, &chain, spec.crown, None);
    }
    body.require_brep("patch")?;
    let record = crate::native::shared_brep_record(body)?;
    let chain = picked_loop(&record, at, pick_reach(body))?;
    let mut orders = vec![spec.continuity; chain.len()];
    let place = |p: &Vec3| -> Result<usize> {
        let (_, e) = nearest_rim_edge(&record, *p, pick_reach(body)).ok_or_else(|| KernelError::Invalid(format!("no edge at {p}")))?;
        chain.iter().position(|c| c.0 == e).ok_or_else(|| KernelError::Invalid("a continuity pick is not on an edge of the loop".into()))
    };
    for (p, g) in &spec.edges {
        if let Some(slot) = orders.get_mut(place(p)?) {
            *slot = *g;
        }
    }
    let mut mirrors = vec![None; chain.len()];
    for (p, plane) in &spec.mirrors {
        let k = place(p)?;
        if let (Some(slot), Some(order)) = (mirrors.get_mut(k), orders.get_mut(k)) {
            *slot = Some(leaves_mirror(&record, &chain, k, *plane)?);
            *order = Continuity::G1;
        }
    }
    if spec.crown != 0.0 && orders.iter().all(|g| *g == Continuity::G0) {
        return Err(KernelError::Invalid("not supported yet: a crown on a patch through points with no g1 or higher edge".into()));
    }
    general_fill(body, &record, &chain, (&orders, &mirrors), &spec.points, spec.crown, 1)
}

/// The unit direction the patch leaves the mirror plane of the loop's edge `k` in: square to
/// `plane`, or with none to the plane the edge lies in, to the side of it the loop's other edges
/// are on.
fn leaves_mirror(record: &b::Brep, chain: &[(usize, bool)], k: usize, plane: Option<Plane>) -> Result<Vec3> {
    /// Points of an edge its plane is found from.
    const SPANS: u32 = 256;
    let mut own = None;
    let mut others = Vec::new();
    for (i, (side, edge)) in loop_sides(record, chain)?.iter_mut().zip(chain).enumerate() {
        let points = (0..=SPANS).map(|j| side.point(f64::from(j) / f64::from(SPANS))).collect::<Option<Vec<_>>>();
        let points = points.ok_or_else(|| KernelError::Invalid("an edge of the loop has no point there".into()))?;
        let edge = crate::boundary_network::mirror_edge(record, std::slice::from_ref(edge), points)?;
        if i == k { own = Some(edge) } else { others.push(edge) }
    }
    let own = own.ok_or_else(|| KernelError::Failed("patch: the mirrored edge".into()))?;
    crate::boundary_network::mirror_direction("the patch's mirrored edge", &own, &others, plane)
}

/// Refuses a loop whose edges at a corner of a mirrored edge can't have what they ask both: the
/// patch leaves the mirror plane square, so the edge that meets the mirrored one must reach the
/// plane in the patch's tangent plane there, and a face beside that edge must share that plane.
fn refuse_mirror_corners(record: &b::Brep, chain: &[(usize, bool)], beside: &[Option<Neighbour>]) -> Result<()> {
    let sides = loop_sides(record, chain)?;
    let n = chain.len();
    let mirrored = |k: usize| matches!(beside.get(k), Some(Some(Neighbour::Mirror(_))));
    // What the edge `k` asks at an end of its interval, `last` its end in the loop's direction.
    let asks = |k: usize, last: bool| -> Result<Option<Across>> {
        let (Some(&(e, _)), Some(Some(side))) = (chain.get(k), beside.get(k)) else { return Ok(None) };
        let [a, z] = record.edges.get(e).ok_or_else(|| KernelError::Failed("patch: edge reference".into()))?.interval;
        side.across(record, if last { z } else { a })
    };
    for k in 0..n {
        let before = (k + n - 1) % n;
        if !(mirrored(k) || mirrored(before)) {
            continue;
        }
        let (Some(one), Some(two)) = (sides.get(before), sides.get(k)) else { continue };
        let (Some(arrive), Some(leave)) = (one.direction(1.0), two.direction(0.0)) else { continue };
        let clash = corner_clash([(arrive, asks(before, true)?), (leave, asks(k, false)?)]);
        // The edge that meets a mirrored one, and all else that keeps the corner from both.
        let [first, second] = clash.leans;
        let edge = if mirrored(k) { first } else { 0.0 }.max(if mirrored(before) { second } else { 0.0 }).to_degrees();
        let all = first.max(second).max(clash.apart).to_degrees();
        if all <= MIRROR_CORNER_TOL_DEG {
            continue;
        }
        let mm = |v: f64| (v * 1000.0).round() / 1000.0 + 0.0;
        let at = format!("({:.3}, {:.3}, {:.3})", mm(two.start.x), mm(two.start.y), mm(two.start.z));
        return Err(KernelError::Invalid(if edge > MIRROR_CORNER_TOL_DEG {
            format!(
                "patch: at the corner {at} an edge of the loop reaches the mirror plane {edge:.3}° off a right angle, so the patch can't both follow that edge and leave the plane square: change the edge there"
            )
        } else {
            format!(
                "patch: at the corner {at} the face beside an edge of the loop reaches the mirror plane {all:.3}° off a right angle, so the patch can't both be tangent to that face and leave the plane square: change the face there, or give that edge g0"
            )
        }));
    }
    Ok(())
}

/// How far (degrees) the edges at a corner of a mirrored edge may be from what they ask there: half
/// the 0.01° that the patch and its mirror image may meet at.
const MIRROR_CORNER_TOL_DEG: f64 = 0.005;

/// How far (degrees) the normal of a patch with a mirrored edge may be from what its loop asks. The
/// patch and its mirror image meet at twice this.
const MIRROR_ANGLE_TOL_DEG: f64 = 0.0025;

/// The general fill of the loop `chain` of the record's edges, edge `k` meeting the face beside it
/// with `orders[k]` (module docs), or leaving its mirror plane in the direction `mirrors[k]`, its
/// patches of degree `least_degree` or more.
fn general_fill(
    body: &Body,
    record: &b::Brep,
    chain: &[(usize, bool)],
    (orders, mirrors): (&[Continuity], &[Option<Vec3>]),
    points: &[Vec3],
    crown: f64,
    least_degree: usize,
) -> Result<(Body, PatchReport)> {
    if !(1..=solidcraft_geom::fill_iso::MAX_ISO_EDGES).contains(&chain.len()) {
        return Err(KernelError::Invalid(format!(
            "not supported yet: a general patch on a loop of {} edges (one to {})",
            chain.len(),
            solidcraft_geom::fill_iso::MAX_ISO_EDGES
        )));
    }
    // Whole edges: a loop of one or two is cut in four by the fill itself, at quarters of its
    // length on the edges' own knots, where cuts at quarters of the parameter left slivers of a
    // span beside a knot, and equations too ill-conditioned to solve (#27981).
    let pieces: Vec<Piece> = chain
        .iter()
        .map(|&(e, forward)| {
            let edge = record.edges.get(e).ok_or_else(|| KernelError::Failed("patch: edge reference".into()))?;
            Ok(Piece { edge: e, forward, interval: edge.interval })
        })
        .collect::<Result<_>>()?;
    let edges: Vec<IsoEdge> = pieces.iter().map(|p| iso_edge(record, p)).collect::<Result<_>>()?;
    let size = body.size().max(solidcraft_geom::LINEAR_TOL);
    let mut beside: Vec<Option<Neighbour>> = Vec::with_capacity(pieces.len());
    for (k, p) in pieces.iter().enumerate() {
        let order = orders.get(k).copied().unwrap_or(Continuity::G0);
        beside.push(match mirrors.get(k).copied().flatten() {
            Some(toward) => Some(Neighbour::Mirror(MirrorEdge { edge: p.edge, forward: p.forward, toward })),
            None if order == Continuity::G0 => None,
            None => Some(Neighbour::Face(Box::new(Beside::new(record, p.edge, p.forward, order, size)?))),
        });
    }
    let mirrored = mirrors.iter().any(Option::is_some);
    if mirrored {
        refuse_mirror_corners(record, chain, &beside)?;
    }
    let mut across = |k: usize, ts: &[f64]| -> std::result::Result<Vec<Option<Across>>, String> {
        match beside.get(k) {
            None => Err("no such edge".into()),
            Some(None) => Ok(vec![None; ts.len()]),
            Some(Some(side)) => ts.iter().map(|t| side.across(record, *t).map_err(|e| e.to_string())).collect(),
        }
    };
    let spec = IsoSpec {
        tol: face_tolerance(body),
        angle_tol: if mirrored { MIRROR_ANGLE_TOL_DEG } else { PATCH_ANGLE_TOL_DEG }.to_radians(),
        crown,
        crease_free: false,
        corner_turn: CORNER_TURN_DEG.to_radians(),
        points,
        least_degree,
    };
    let mut fill = solidcraft_geom::fill_iso::iso_fill_until(&edges, &mut across, &spec, &crate::watch::stopped)
        .map_err(spline_error)?
        .ok_or_else(|| KernelError::Stopped("patch cancelled".into()))?;
    let mut made = quilt_body(body, record, &pieces, &fill, face_tolerance(body))?;
    refuse_flat_corners(&made)?;
    let mut at_edges = false;
    if net_folds(&made)? {
        // A G0 edge that curves otherwise than the face beside its neighbour in the loop leaves
        // no G2 surface at their corner: ask G1 near such a corner only, and G2 elsewhere.
        let highest = orders.iter().copied().map(continuity_order).max().unwrap_or(0);
        if highest < 2 {
            return Err(folded(highest));
        }
        fill = solidcraft_geom::fill_iso::iso_fill_at_edges(&edges, &mut across, &spec, &crate::watch::stopped)
            .map_err(|_| folded(highest))?
            .ok_or_else(|| KernelError::Stopped("patch cancelled".into()))?;
        made = quilt_body(body, record, &pieces, &fill, face_tolerance(body))?;
        refuse_flat_corners(&made)?;
        if net_folds(&made)? {
            return Err(folded(highest));
        }
        at_edges = true;
    }
    // A crown creases the fill a little where its edges break. Only a crease Stitch would refuse is
    // taken out, so every patch that stitches stays as it was made before.
    // Where that can't be done, the creased patch is what there is, as before.
    if crown != 0.0 && creased(&made)? {
        let smooth = IsoSpec { crease_free: true, ..spec };
        let again = if at_edges {
            solidcraft_geom::fill_iso::iso_fill_at_edges(&edges, &mut across, &smooth, &crate::watch::stopped)
        } else {
            solidcraft_geom::fill_iso::iso_fill_until(&edges, &mut across, &smooth, &crate::watch::stopped)
        };
        if let Ok(again) = again {
            let again = again.ok_or_else(|| KernelError::Stopped("patch cancelled".into()))?;
            match quilt_body(body, record, &pieces, &again, face_tolerance(body)) {
                Ok(sheet) if !creased(&sheet)? && !net_folds(&sheet)? && refuse_flat_corners(&sheet).is_ok() => (fill, made) = (again, sheet),
                Err(stopped @ KernelError::Stopped(_)) => return Err(stopped),
                _ => {}
            }
        }
    }
    let a = fill.achieved;
    // A neighbour's tangent plane or a point may ask the fill to leave the loop's heights: not measured.
    let plain = points.is_empty() && orders.iter().all(|g| *g == Continuity::G0);
    let patches: Vec<_> = fill.patches.iter().map(|p| &p.surface).collect();
    let past = if plain {
        loop_points(&mut loop_sides(record, chain)?, HEIGHT_POINTS)
            .and_then(|p| past_patches(&p, &patches, PATCH_ANGLE_TOL_DEG.to_radians()))
            .map_or(PastHeights::Within, PastHeights::Past)
    } else {
        PastHeights::NotMeasured
    };
    let report = PatchReport {
        general: true,
        gap: Some(0.0),
        normal_deviation_deg: a.normal_deviation.to_degrees(),
        normal_deviation_all_deg: a.normal_deviation_all.to_degrees(),
        normal_excess_deg: a.normal_excess.to_degrees(),
        jumps: a.jumps,
        point_gap: Some(a.point_deviation),
        tangent_corners: a.edge_corners,
        past,
    };
    Ok((made, report))
}

/// Whether a face of a general fill fails the kernel's test of a crease across a knot line
/// (`SmSurface Test #4`), which Stitch refuses the sheet for (#37173).
fn creased(made: &Body) -> Result<bool> {
    let faces: Vec<usize> = (0..made.face_count()).collect();
    let report =
        made.smlib()?.check_local(&faces, &[], solidcraft_smlib::CheckLevel::All).map_err(|e| crate::smlib_error("patch: SMLib's check", e))?;
    Ok(report.text.lines().any(|line| line.contains("SmSurface::Test #4 ")))
}

/// Whether a face of a general fill fails the kernel's test of a control net that doubles back on
/// itself (`SmBSplineSurface Test #5`), which Stitch refuses the sheet for (#38006).
fn net_folds(made: &Body) -> Result<bool> {
    let faces: Vec<usize> = (0..made.face_count()).collect();
    let report =
        made.smlib()?.check_local(&faces, &[], solidcraft_smlib::CheckLevel::All).map_err(|e| crate::smlib_error("patch: SMLib's check", e))?;
    Ok(report.text.lines().any(|line| line.contains("SmBSplineSurface::Test #5 ")))
}

/// The refusal of a general fill whose control net folds, the highest continuity asked of an edge
/// `highest` (0 for G0).
fn folded(highest: usize) -> KernelError {
    let remedy = match highest {
        0 => "fill the loop as two or more patches",
        1 => "use position (G0) on the edges asked for tangency (G1)",
        _ => "use tangency (G1) on the edges asked for curvature (G2) or higher",
    };
    KernelError::Invalid(format!(
        "patch: with G{highest} continuity on these edges the surface folds back on itself (its control net doubles back), which the kernel's check (and so Stitch) refuses: {remedy}"
    ))
}

/// Refuses a general fill with a flat corner: a corner of one of its patches where the surface's
/// u and v directions are parallel, which the kernel's check refuses (`SmSurface::Test #1 Bad
/// Surf FlatCorner`) and Stitch runs that check (#27709). Each corner of the loop is a corner of
/// a patch, and where two edges meet tangent to each other there and the loop turns back (a
/// cusp), the patch's two sides leave that corner along one line: no four-sided patch on them
/// has a corner the check accepts. The fill's other corners (the middles of a side and the
/// centre of a loop of five or more, the ring of a loop with fewer than three corners) are asked
/// too, so the message gives the cusp as the usual cause, not the only one. Whether a corner is
/// flat is the kernel's own test of the built faces
/// ([`solidcraft_smlib::Brep::face_flat_corners`], as Surface Boundary asks it); the refusal names
/// the first such corner. (A planar loop is its plane, and a height field's u and v directions
/// project onto its plane's two axes, so neither path has a flat corner and neither is asked.)
fn refuse_flat_corners(made: &Body) -> Result<()> {
    let smlib = made.smlib()?;
    for face in 0..made.face_count() {
        let flat = smlib.face_flat_corners(face).map_err(|e| crate::smlib_error("patch: SMLib flat corners", e))?;
        if let Some(&[x, y, z]) = flat.first() {
            // to the thousandth, with no "-0.000"
            let mm = |v: f64| (v * 1000.0).round() / 1000.0 + 0.0;
            return Err(KernelError::Invalid(format!(
                "patch: the patch's two directions run parallel at its corner at ({:.3}, {:.3}, {:.3}), which the kernel's check (and so Stitch) refuses. A patch gets such a corner where two edges of the loop meet tangent to each other and the loop turns back there: fill a loop whose edges meet at an angle at every corner",
                mm(x),
                mm(y),
                mm(z)
            )));
        }
    }
    Ok(())
}

/// How far (degrees) the loop may turn at a vertex for it not to be a corner of the loop.
const CORNER_TURN_DEG: f64 = 1.0;

/// The one-face sheet on the loop `chain` of `body`'s own edges (each a free edge of the face
/// beside it), a height field over the loop's plane that meets every face beside the loop with
/// G2 (`solidcraft_geom::fill_matched`), within [`face_tolerance`] of the loop, its normal within
/// [`PATCH_ANGLE_TOL_DEG`] and its normal curvature across the loop within `curvature_tol` of
/// each face's, clear of the loop's corners (a vertex where the loop turns, where two faces
/// meet). Each edge's pcurve is its exact projection onto the plane. Its history is over
/// `[body]`: the face is new, each edge the body's own.
pub(crate) fn matched_patch(body: &Body, chain: &[(usize, bool)], curvature_tol: f64) -> Result<(Body, MatchedFill)> {
    body.require_brep("patch")?;
    if chain.len() < 2 {
        return Err(KernelError::Invalid("a patch needs a loop of two or more edges".into()));
    }
    let record = crate::native::shared_brep_record(body)?;
    let size = body.size().max(solidcraft_geom::LINEAR_TOL);
    let mut sides = Vec::with_capacity(chain.len());
    let mut beside = Vec::with_capacity(chain.len());
    for &(e, forward) in chain {
        sides.push(Side::new(&record, e, forward)?);
        beside.push(Beside::new(&record, e, forward, Continuity::G2, size)?);
    }
    // A vertex of the loop is a corner where the loop turns there: the edge arriving and the one
    // leaving go different ways.
    let n = chain.len();
    let mut corner = vec![false; n];
    for (k, slot) in corner.iter_mut().enumerate() {
        let prev = (k + n - 1) % n;
        let (Some(a), Some(b)) = (sides.get(prev), sides.get(k)) else { continue };
        let (Some(arrive), Some(leave)) = (a.direction(1.0), b.direction(0.0)) else { continue };
        *slot = arrive.dot(leave) < CORNER_TURN_DEG.to_radians().det_cos();
    }
    let mut stations = |k: usize, ts: &[f64]| -> std::result::Result<Vec<Station>, String> {
        let (Some(side), Some(face)) = (sides.get_mut(k), beside.get(k)) else { return Err("no such edge".into()) };
        let edge = record.edges.get(face.edge).ok_or("edge reference")?;
        let [a, z] = edge.interval;
        ts.iter()
            .map(|&t| {
                let p = side.point(t).ok_or("an edge has no point there")?;
                let across = face.across(&record, a + (z - a) * t).map_err(|e| e.to_string())?.ok_or("an edge has no tangent there")?;
                let at_corner = t == 0.0 && corner.get(k).copied().unwrap_or(false);
                Ok(Station { p, up: across.normal, across: Some(across), corner: at_corner, clash: false })
            })
            .collect()
    };
    let spec = MatchedSpec { tol: face_tolerance(body), angle_tol: PATCH_ANGLE_TOL_DEG.to_radians(), curvature_tol };
    let fill = solidcraft_geom::fill_matched::fill_matched(n, &mut stations, &spec).map_err(spline_error)?;
    let projection = Projection { origin: fill.fill.origin, axes: fill.fill.axes };
    let surface = crate::surfaces::spline_surface(&fill.fill.surface);
    let facing = Facing { ccw: fill.fill.counter_clockwise, sheet: None };
    let made = patch_body(body, &record, chain, &[chain.len()], surface, facing, &Pcurves::Projected(&projection), face_tolerance(body))?;
    Ok((made, fill))
}

/// A piece of a loop edge as the general fill takes it: record edge `edge` over `interval` (in
/// its own parameter, min < max), run the loop's way along it (`forward`) or back.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Piece {
    edge: usize,
    forward: bool,
    interval: [f64; 2],
}

/// The loop `chain` as the general fill's sides: each edge whole, but for a loop of one or two
/// edges (a tube's end: one closed circle) each edge in equal pieces of its parameter, four sides
/// in all, so the fill is one four-sided patch on pieces of the edges' own curves.
fn loop_pieces(record: &b::Brep, chain: &[(usize, bool)]) -> Result<Vec<Piece>> {
    let split = match chain.len() {
        1 => 4,
        2 => 2,
        _ => 1,
    };
    let mut out = Vec::with_capacity(chain.len() * split);
    for &(e, forward) in chain {
        let edge = record.edges.get(e).ok_or_else(|| KernelError::Failed("patch: edge reference".into()))?;
        let [a, z] = edge.interval;
        // A break that falls on one of the curve's own knots (a conic's quarter points) is that
        // knot exactly: a piece must not start a rounding error off one.
        let own = own_knots(edge);
        let at = |i: usize| {
            if i == 0 {
                a
            } else if i == split {
                z
            } else {
                let t = a + (z - a) * i as f64 / split as f64;
                own.iter().copied().find(|k| (k - t).abs() <= 1e-9 * (z - a).abs()).unwrap_or(t)
            }
        };
        let mut pieces: Vec<Piece> = (0..split).map(|i| Piece { edge: e, forward, interval: [at(i), at(i + 1)] }).collect();
        if !forward {
            pieces.reverse();
        }
        out.extend(pieces);
    }
    Ok(out)
}

/// The general fill's parameter `t` along a piece `[plo, phi]` of a record edge, run the loop's way
/// (`forward`) or back, in the record edge's own parameter: the edge's, reflected where the loop
/// runs against it, a piece's end, one of the curve's own knots, or the piece's middle exactly. The
/// fill cuts an edge on its own knot where one is at the cut, and the reflection rounds: an edge
/// that ended a rounding error off its curve's knot is one SMLib refuses (a curve of unclamped
/// ends), so the knot goes before the middle.
fn on_record(edge: &b::Edge, [plo, phi]: [f64; 2], forward: bool, t: f64) -> f64 {
    let [a, z] = edge.interval;
    let near = 1e-9 * (1.0 + (z - a).abs() + a.abs().max(z.abs()));
    let t = if forward { t } else { reflected(a, z, t) };
    if let Some(end) = [plo, phi].into_iter().find(|s| (s - t).abs() <= near) {
        return end;
    }
    // The rounding of the edge's reflection and of the fill's reflection back.
    let rounding = 8.0 * f64::EPSILON * (a.abs() + z.abs());
    let own = own_knots(edge).iter().copied().find(|k| (k - t).abs() <= rounding);
    own.unwrap_or_else(|| {
        let middle = 0.5 * (plo + phi);
        if (middle - t).abs() <= near { middle } else { t }
    })
}

/// The knots of an edge's curve in its own parameter (none for a curve that has no such list).
fn own_knots(edge: &b::Edge) -> &[f64] {
    match edge.parameters() {
        b::Curve::Spline { knots, .. } | b::Curve::RationalSpline { knots, .. } => knots,
        _ => &[],
    }
}

/// `t` on an edge's interval `[a, z]` reflected about its middle: the loop's parameter along an
/// edge it runs against.
fn reflected(a: f64, z: f64, t: f64) -> f64 {
    if t == a {
        z
    } else if t == z {
        a
    } else {
        a + z - t
    }
}

/// A loop edge as the patch takes it: a B-spline on the edge's interval, rational when the edge
/// is (a circle or ellipse on the NURBS form SMLib holds it as, whose parameter the edge's interval
/// and pcurves are in), running the loop's way, its ends on the edge's vertices. A traced curve
/// has no such form in its own parameter and is refused by name.
fn iso_edge(record: &b::Brep, piece: &Piece) -> Result<IsoEdge> {
    let Piece { edge: e, forward, interval: [lo, hi] } = *piece;
    let edge = record.edges.get(e).ok_or_else(|| KernelError::Failed("patch: edge reference".into()))?;
    let v3 = |p: &[f64; 3]| Vec3::new(p[0], p[1], p[2]);
    let [a, z] = edge.interval;
    let (degree, knots, h): (usize, Vec<f64>, Vec<HPoint>) = match edge.parameters() {
        b::Curve::Line { start, end } => {
            let (s, t) = (v3(start), v3(end));
            (1, vec![a, a, z, z], vec![HPoint::weighted(s + (t - s) * a, 1.0), HPoint::weighted(s + (t - s) * z, 1.0)])
        }
        b::Curve::Polyline { points } => {
            let mut knots = vec![0.0];
            knots.extend((0..points.len()).map(|i| i as f64));
            knots.push(points.len().saturating_sub(1) as f64);
            (1, knots, points.iter().map(|p| HPoint::weighted(v3(p), 1.0)).collect())
        }
        b::Curve::Spline { knots, points } => {
            (knots.len().saturating_sub(points.len() + 1), knots.clone(), points.iter().map(|p| HPoint::weighted(v3(p), 1.0)).collect())
        }
        b::Curve::RationalSpline { knots, homogeneous } => (
            knots.len().saturating_sub(homogeneous.len() + 1),
            knots.clone(),
            homogeneous.iter().map(|h| HPoint { x: h[0], y: h[1], z: h[2], w: h[3] }).collect(),
        ),
        _ => {
            return Err(KernelError::Invalid(format!(
                "not supported yet: a general patch on edge {e}, a circle or ellipse with no NURBS form, or a traced curve (its pcurve on the patch has no exact form in its own parameter)"
            )));
        }
    };
    // The piece of the edge, then run the loop's way (the edge's parameter reflected about its
    // interval's middle).
    let (mut knots, mut h) = solidcraft_geom::bspline::segment(degree, &knots, &h, lo, hi).map_err(spline_error)?;
    if !forward {
        knots = knots.iter().rev().map(|k| a + z - k).collect();
        h.reverse();
        // The ends exactly (the reflection's rounding), so a piece's ends name them.
        let (rlo, rhi) = (reflected(a, z, hi), reflected(a, z, lo));
        let n = knots.len();
        for (i, k) in knots.iter_mut().enumerate() {
            if i <= degree {
                *k = rlo;
            } else if i + degree + 1 >= n {
                *k = rhi;
            }
        }
    }
    let rational = h.iter().any(|q| q.w != 1.0);
    let mut points = h
        .iter()
        .map(|q| q.project().filter(|_| q.w > 0.0))
        .collect::<Option<Vec<Vec3>>>()
        .ok_or_else(|| KernelError::Invalid(format!("not supported yet: a general patch on edge {e}, whose weights are not all positive")))?;
    // Its ends exactly on the loop's vertices, where they are the edge's ends.
    let vertex = |at: f64| match (at == a, at == z) {
        (true, _) => record.vertices.get(edge.vertices[0] as usize).map(|v| v3(&v.point)),
        (_, true) => record.vertices.get(edge.vertices[1] as usize).map(|v| v3(&v.point)),
        _ => None,
    };
    let (first, last) = if forward { (vertex(lo), vertex(hi)) } else { (vertex(hi), vertex(lo)) };
    if let (Some(p), Some(f)) = (first, points.first_mut()) {
        *f = p;
    }
    if let (Some(q), Some(l)) = (last, points.last_mut()) {
        *l = q;
    }
    let weights = rational.then(|| h.iter().map(|q| q.w).collect());
    Ok(IsoEdge { degree, knots, points, weights })
}

/// What the patch meets across an edge of its loop with G1 or more.
enum Neighbour {
    Face(Box<Beside>),
    Mirror(MirrorEdge),
}

impl Neighbour {
    /// The neighbour's conditions at parameter `t` of the loop's edge ([`Beside::across`]).
    fn across(&self, record: &b::Brep, t: f64) -> Result<Option<Across>> {
        match self {
            Neighbour::Face(face) => face.across(record, t),
            Neighbour::Mirror(edge) => Ok(edge_run(record, edge.edge, edge.forward, t)?.and_then(|(_, along)| square_to(edge.toward, along))),
        }
    }
}

/// An edge of the loop in a mirror plane, which the patch leaves in the unit direction `toward`.
struct MirrorEdge {
    edge: usize,
    forward: bool,
    toward: Vec3,
}

/// The point of edge `e` at parameter `t` of the loop's edge (its `IsoEdge`, whose parameter is the
/// edge's reversed where the loop runs against it), and the edge's derivative there, run the loop's
/// way. `None` where the edge has none there.
fn edge_run(record: &b::Brep, e: usize, forward: bool, t: f64) -> Result<Option<(Vec3, Vec3)>> {
    let edge = record.edges.get(e).ok_or_else(|| KernelError::Failed("patch: edge reference".into()))?;
    let [a, z] = edge.interval;
    let curve = ExactCurve::read(edge.parameters()).map_err(|e| KernelError::Invalid(e.to_string()))?;
    Ok(curve.derivs(if forward { t } else { a + z - t }).map(|(p, d)| (p, d * if forward { 1.0 } else { -1.0 })))
}

/// The face beside a G1 … G4 edge, read at points of the edge: its record surface, which side of
/// it is outward, whether its boundary runs the edge the loop's way, and how much of it is read
/// (`order`: its tangent plane for G1, and its jet to that order above). `starts` keeps the
/// surface's projection search grid, a function of the surface alone, so the stations read along
/// the edge project from one grid instead of building it at each.
struct Beside {
    surface: ExactSurface,
    starts: Starts,
    side: f64,
    along: bool,
    edge: usize,
    forward: bool,
    order: Continuity,
    reach: f64,
}

impl Beside {
    fn new(record: &b::Brep, e: usize, forward: bool, order: Continuity, size: f64) -> Result<Beside> {
        let edge = record.edges.get(e).ok_or_else(|| KernelError::Failed("patch: edge reference".into()))?;
        let [u] = edge.uses.as_slice() else {
            return Err(KernelError::Invalid("an edge of the loop lies between two faces: g1 and up need the one face beside it".into()));
        };
        let face = record.faces.get(u.face as usize).ok_or_else(|| KernelError::Failed("patch: face reference".into()))?;
        let surface = ExactSurface::new(face.parameters())
            .map_err(|err| KernelError::Invalid(format!("the face beside edge {e} cannot be evaluated: {err}")))?;
        let outward = record
            .shells
            .iter()
            .find_map(|s| match s {
                b::Shell::Faces { faces, .. } => faces.iter().find(|f| f.face == u.face).map(|f| f.forward),
                _ => None,
            })
            .unwrap_or(true);
        let used_forward = match face.loops.get(u.r#loop as usize) {
            Some(b::Loop::Edges { edges }) => edges.get(u.position as usize).map(|x| x.forward),
            _ => None,
        }
        .ok_or_else(|| KernelError::Failed("patch: edge use".into()))?;
        // A face's boundary runs counter-clockwise about its outward normal: the record's loops
        // run so about the natural normal, reversed where the outward side is the other.
        let runs_forward = used_forward == outward;
        Ok(Beside {
            surface,
            starts: Starts::default(),
            side: if outward { 1.0 } else { -1.0 },
            along: runs_forward == forward,
            edge: e,
            forward,
            order,
            reach: (size * 1e-4).max(1e-6),
        })
    }

    /// The neighbour's conditions at parameter `t` of the loop's edge (its `IsoEdge`, run the
    /// loop's way, whose parameter is the edge's reversed where the loop runs against it):
    /// its normal, the direction it leaves the edge in, away from it, and for G2 and up its
    /// curvature vector along that direction and its jet to the order asked
    /// (`solidcraft_geom::linkage::surface_jet`, on the frame of the boundary and the leave
    /// direction). `None` where the edge has no tangent there.
    fn across(&self, record: &b::Brep, t: f64) -> Result<Option<Across>> {
        let Some((p, run)) = edge_run(record, self.edge, self.forward, t)? else { return Ok(None) };
        let Some(tangent) = run.normalized() else { return Ok(None) };
        let uv = self
            .surface
            .project_with(&self.starts, p, None, self.reach)
            .ok_or_else(|| KernelError::Invalid("a picked edge is not on the face beside it".into()))?;
        let (_, su, sv) =
            self.surface.derivs(uv[0], uv[1]).ok_or_else(|| KernelError::Failed("patch: the face beside an edge has no derivatives".into()))?;
        let normal =
            (su.cross(sv) * self.side).normalized().ok_or_else(|| KernelError::Failed("patch: the face beside an edge has no normal".into()))?;
        // Away from the face: its boundary's direction × its outward normal.
        let boundary = if self.along { tangent } else { tangent * -1.0 };
        let leave = boundary.cross(normal).normalized().ok_or_else(|| KernelError::Invalid("the boundary runs along the face's normal".into()))?;
        let order = continuity_order(self.order);
        if order < 2 {
            return Ok(Some(Across { leave, normal, bend: None, jet: None }));
        }
        let bend = Some(normal * normal_curvature(&self.surface, uv, normal, leave)?);
        let jet =
            solidcraft_geom::linkage::surface_jet(&crate::record_geometry::SurfaceRef(&self.surface), uv, normal, leave, order).ok_or_else(|| {
                KernelError::Invalid(format!("not supported yet: g{order} to a face whose surface has no derivatives of order {order} there"))
            })?;
        Ok(Some(Across { leave, normal, bend, jet: Some(jet) }))
    }
}

/// The continuity order a [`Continuity`] asks: 0 (G0) … n, the one place it is read as a number.
fn continuity_order(g: Continuity) -> usize {
    g.conditions().saturating_sub(1)
}

/// The normal curvature of a surface at `uv` along the unit tangent `w`: `n·r''` of the unit-speed
/// curve on it leaving that way (the second fundamental form, exact second derivatives).
pub(crate) fn normal_curvature(s: &ExactSurface, uv: [f64; 2], n: Vec3, w: Vec3) -> Result<f64> {
    let fail = || KernelError::Failed("patch: the face beside an edge has no curvature there".into());
    let (_, ru, rv) = s.derivs(uv[0], uv[1]).ok_or_else(fail)?;
    let (ruu, ruv, rvv) = s.second(uv[0], uv[1]).ok_or_else(fail)?;
    // w = ru·α + rv·β, solved in the tangent plane.
    let (e, f, g) = (ru.dot(ru), ru.dot(rv), rv.dot(rv));
    let det = e * g - f * f;
    if !(det > 0.0) {
        return Err(fail());
    }
    let (wu, wv) = (w.dot(ru), w.dot(rv));
    let (alpha, beta) = ((g * wu - f * wv) / det, (e * wv - f * wu) / det);
    let k = n.dot(ruu * (alpha * alpha) + ruv * (2.0 * alpha * beta) + rvv * (beta * beta));
    k.is_finite().then_some(k).ok_or_else(fail)
}

/// [`crate::patch_edges`] with a crown on the fitted face: positive makes the patch's middle
/// fuller, negative flatter, by `crown` times the loop's size (its projected box's diagonal), the
/// bump vanishing along the loop, so the face still meets the body's own edges. `crown` 0 is
/// exactly [`crate::patch_edges`], and a loop that is certainly planar makes the same exact planar
/// face whatever the crown. Its history is over `[body]`: the face is new, its edges the body's
/// own.
pub fn patch_edges_crowned(body: &Body, at: &[Vec3], crown: f64) -> Result<Body> {
    body.require_brep("patch")?;
    if at.is_empty() || at.len() > 10_000 {
        return Err(KernelError::Invalid("pick the edges of a closed loop".into()));
    }
    // A range test also throws out NaN.
    if !(solidcraft_geom::fill::MIN_CROWN..=solidcraft_geom::fill::MAX_CROWN).contains(&crown) {
        return Err(KernelError::Invalid("a patch's crown must be between -0.9 and 3".into()));
    }
    patch_loop(body, at, crown)
}

/// The patch on the closed loop of `body`'s edges picked by `at`: the loop's plane when it is
/// certainly planar (within [`planarity_tolerance`]), else the height field crowned by `crown`.
/// What `crate::patch_edges` makes with `crown` 0.
pub(crate) fn patch_loop(body: &Body, at: &[Vec3], crown: f64) -> Result<Body> {
    let record = crate::native::shared_brep_record(body)?;
    let chain = picked_loop(&record, at, pick_reach(body))?;
    fill_chain(body, &record, &chain, crown, None)
}

/// A one-face sheet — the flat patch of a loop of three or four sketch curves (Surface › Boundary,
/// #34060) — raised to a dome over its loop ([`dome_loop`]): its highest point is `crown` times
/// the loop's size (the diagonal [`patch_edges_crowned`]'s crown is measured by) from the loop's
/// plane, along the plane's normal (its largest component positive), and the dome has the loop's
/// own shape, so it follows round and slanted sides as smoothly as straight ones (#37200). Along
/// the loop it keeps the plane to the highest of `orders`, at least the tangent plane. The face
/// is bounded by the sheet's own edges, so they stay exactly where they were. The face keeps the
/// sheet's side (its normal points the way the flat face's did, whichever way the loop runs), and
/// each edge and its ends keep at least the sheet's tolerance there (a side fitted to an arc
/// carries the proved distance to it). `crown` 0 gives the sheet back as it is. Refused: a crown
/// out of -0.9…3, a sheet of more than one face or with a hole. Its history is over `[sheet]`:
/// the face is new, its edges the sheet's own.
///
/// A loop no dome is found for takes the bump Patch's crown gives it, unless it has a corner that
/// points inward ([`opens_inward`]): then it is refused. The bump moves only control points whose
/// cells keep clear of the loop, so its rise starts at a staircase of cells, which cuts the middle
/// of such a loop up (#38384).
pub fn crown_loop_sheet(sheet: &Body, crown: f64, orders: &[Continuity]) -> Result<Body> {
    sheet.require_brep("crown")?;
    // A range test also throws out NaN.
    if !(solidcraft_geom::fill::MIN_CROWN..=solidcraft_geom::fill::MAX_CROWN).contains(&crown) {
        return Err(KernelError::Invalid("a patch's crown must be between -0.9 and 3".into()));
    }
    if crown == 0.0 {
        return Ok(sheet.clone());
    }
    let record = crate::native::brep_record(sheet)?;
    let not_a_loop = || KernelError::Invalid("not supported yet: a crown on a sheet that is not one face inside one loop".into());
    let [face] = record.faces.as_slice() else { return Err(not_a_loop()) };
    let [b::Loop::Edges { edges }] = face.loops.as_slice() else { return Err(not_a_loop()) };
    // The outer loop runs counter-clockwise about the surface's natural normal; the shell says
    // whether the face's normal is that one.
    let forward = record
        .shells
        .iter()
        .find_map(|s| match s {
            b::Shell::Faces { faces, .. } => faces.iter().find(|o| o.face == 0).map(|o| o.forward),
            _ => None,
        })
        .ok_or_else(not_a_loop)?;
    let chain: Vec<(usize, bool)> = edges.iter().map(|e| (e.edge as usize, e.forward)).collect();
    let contact = orders.iter().map(|g| g.order()).max().unwrap_or(1).max(1);
    fill_chain(sheet, &record, &chain, crown, Some(SheetLoop { forward, contact }))
}

/// The loop of a sheet's one face, as [`crown_loop_sheet`] refills it.
#[derive(Clone, Copy)]
struct SheetLoop {
    /// Whether the face's normal is its surface's natural one, about which the loop runs
    /// counter-clockwise.
    forward: bool,
    /// The order the dome keeps the loop's plane to along the loop.
    contact: usize,
}

/// The patch on the closed loop `chain` of `record`'s edges (of `body`). A patch's own loop
/// (`sheet` none) is the loop's plane when it is certainly planar (within
/// [`planarity_tolerance`]), otherwise the height field over the loop's plane crowned by `crown`
/// ([`patch_loop`]). The outer loop of a sheet's one face (`sheet`) is always a height
/// field, the dome over the loop ([`dome_loop`]), facing the way the sheet's face did and keeping
/// its edges' tolerances ([`crown_loop_sheet`]).
fn fill_chain(body: &Body, record: &b::Brep, chain: &[(usize, bool)], crown: f64, sheet: Option<SheetLoop>) -> Result<Body> {
    fill_chain_report(body, record, chain, crown, sheet).map(|(b, _)| b)
}

/// The sides of the loop `chain` of `record`'s edges.
fn loop_sides(record: &b::Brep, chain: &[(usize, bool)]) -> Result<Vec<Side>> {
    chain.iter().map(|&(e, forward)| Side::new(record, e, forward)).collect()
}

/// The loop's points at `each` even parameters of every side, in order.
fn loop_points(sides: &mut [Side], each: u32) -> Option<Vec<Vec3>> {
    sides.iter_mut().flat_map(|s| (0..each).map(move |i| s.point(f64::from(i) / f64::from(each)))).collect()
}

/// At how many parameters of each side a loop's heights are read, for how far a patch leaves them.
const HEIGHT_POINTS: u32 = 64;

/// Whether the loop `sides` turns at three joints or more, as the general fill counts its corners: it
/// then has patches about a centre (or one, on three or four sides) with the loop's corners as their
/// own. With fewer they lie in a ring, two of them join smoothly at every corner of the loop, and so
/// keep the slope it forces on one sheet.
fn has_corners(sides: &[Side]) -> bool {
    let ends: Vec<_> = sides.iter().map(|s| [s.direction(0.0), s.direction(1.0)]).collect();
    turning_joints(&ends, CORNER_TURN_DEG.to_radians()) >= 3
}

/// [`fill_chain`], and how far the patch leaves the loop's heights ([`PatchReport::past`]).
///
/// The height field is made and measured. Where it leaves its loop's heights by more than is worth
/// telling (`solidcore_nurbs::loop_bulge`), it is the slopes the loop's corners force on one smooth
/// sheet that carry it out, so on a loop with corners the general fill's patches take its place.
/// Whether they can fill the loop without folding only their fit tells: the loop alone doesn't
/// (their bilinear start folds on half the loops they do fill). On a loop the general fill refuses,
/// the height field stays, as with a crown, which only it takes, and the report tells how far it
/// runs out. Only a refusal of the loop does that ([`KernelError::Invalid`]): a stop or a failure is
/// passed on.
fn fill_chain_report(body: &Body, record: &b::Brep, chain: &[(usize, bool)], crown: f64, sheet: Option<SheetLoop>) -> Result<(Body, PatchReport)> {
    let mut sides = loop_sides(record, chain)?;
    let mut report = PatchReport { gap: Some(0.0), point_gap: Some(0.0), ..PatchReport::default() };
    let plane = if sheet.is_none() { planar(record, chain, &mut sides, planarity_tolerance(body))? } else { None };
    let (surface, ccw, pcurve): (b::Surface, bool, Option<Projection>) = match plane {
        Some(plane) => {
            report.past = PastHeights::Within;
            (plane, true, None)
        }
        None => {
            let tol = face_tolerance(body);
            let general = |least_degree| general_fill(body, record, chain, (&vec![Continuity::G0; chain.len()], &[]), &[], 0.0, least_degree);
            let mut point = |k: usize, t: f64| sides.get_mut(k).and_then(|s| s.point(t));
            let dome = sheet.map(|s| dome_loop(chain.len(), &mut point, tol, crown, s.contact));
            if let Some(Ok(dome)) = &dome {
                let projection = Projection { origin: dome.origin, axes: dome.axes };
                let facing = Facing { ccw: dome.counter_clockwise, sheet: sheet.map(|s| s.forward) };
                let surface = crate::surfaces::spline_surface(&dome.surface);
                let made = patch_body(body, record, chain, &[chain.len()], surface, facing, &Pcurves::Projected(&projection), tol)?;
                return Ok((made, report));
            }
            let fill = match dome {
                // The bump cuts the middle of a loop with an inward corner up (#38384).
                Some(Err(e)) if opens_inward(chain.len(), &mut point) => Err(e),
                _ => solidcraft_geom::fill::fill_loop(chain.len(), &mut point, tol, crown),
            };
            let fill = match fill {
                Ok(fill) => fill,
                // Not a height field over its plane: the general fill, when no crown asks for the
                // height field's bump.
                Err(SplineError::Unsupported(_)) if crown == 0.0 => return general(1),
                Err(e) => return Err(spline_error(e)),
            };
            if sheet.is_none() {
                report.past = loop_points(&mut sides, HEIGHT_POINTS)
                    .and_then(|p| past_sheet(&p, &fill, PATCH_ANGLE_TOL_DEG.to_radians()))
                    .map_or(PastHeights::Within, PastHeights::Past);
                if matches!(report.past, PastHeights::Past(_)) && crown == 0.0 && has_corners(&sides) {
                    // At degree two at once: lines fill at degree one only after many halvings, if at all.
                    match general(2) {
                        Err(KernelError::Invalid(_)) => {}
                        made => return made,
                    }
                }
            }
            let projection = Projection { origin: fill.origin, axes: fill.axes };
            (crate::surfaces::spline_surface(&fill.surface), fill.counter_clockwise, Some(projection))
        }
    };
    let pcurves = match &pcurve {
        Some(p) => Pcurves::Projected(p),
        None => Pcurves::Computed,
    };
    let facing = Facing { ccw, sheet: sheet.map(|s| s.forward) };
    patch_body(body, record, chain, &[chain.len()], surface, facing, &pcurves, face_tolerance(body)).map(|made| (made, report))
}

/// The closed loop of `record`'s edges picked by points on them (the edge nearest each, within
/// `reach`), each with whether the loop runs along it: it starts with the last edge picked, run
/// its own way. Edges that branch, or do not close one loop, are refused.
fn picked_loop(record: &b::Brep, at: &[Vec3], reach: f64) -> Result<Vec<(usize, bool)>> {
    let mut picked: Vec<usize> = Vec::new();
    for p in at {
        if !p.is_finite() {
            return Err(KernelError::Invalid(format!("no edge at {p}")));
        }
        let (_, e) = nearest_rim_edge(record, *p, reach).ok_or_else(|| KernelError::Invalid(format!("no edge at {p}")))?;
        if !picked.contains(&e) {
            picked.push(e);
        }
    }
    closed_chain(record, picked)
}

/// The closed loop the edges `picked` of `record` form ([`picked_loop`]).
fn closed_chain(record: &b::Brep, mut picked: Vec<usize>) -> Result<Vec<(usize, bool)>> {
    let ends = |e: usize| record.edges.get(e).map(|x| x.vertices);
    let mut uses: std::collections::HashMap<u32, usize> = std::collections::HashMap::new();
    for &e in &picked {
        for v in ends(e).into_iter().flatten() {
            *uses.entry(v).or_default() += 1;
        }
    }
    if uses.values().any(|n| *n > 2) {
        return Err(KernelError::Invalid("the edges branch: pick one chain".into()));
    }
    let open = || KernelError::Invalid("the edges do not form a closed loop".into());
    if uses.values().any(|n| *n != 2) {
        return Err(open());
    }
    let first = picked.pop().ok_or_else(open)?;
    let [start, mut at_v] = ends(first).ok_or_else(open)?;
    let mut chain = vec![(first, true)];
    while at_v != start {
        let k = picked.iter().position(|e| ends(*e).is_some_and(|[a, z]| a == at_v || z == at_v)).ok_or_else(open)?;
        let e = picked.remove(k);
        let [a, z] = ends(e).ok_or_else(open)?;
        let forward = a == at_v;
        at_v = if forward { z } else { a };
        chain.push((e, forward));
    }
    if !picked.is_empty() {
        return Err(open());
    }
    Ok(chain)
}

/// One edge of the loop as the fill samples it: `t` from 0 at the loop's start of the edge to 1 at
/// its end, the start being the edge's own vertex (an imported edge's curve may end a little off
/// it).
struct Side {
    curve: ExactCurve,
    interval: [f64; 2],
    forward: bool,
    start: Vec3,
}

impl Side {
    fn new(record: &b::Brep, e: usize, forward: bool) -> Result<Side> {
        let edge = record.edges.get(e).ok_or_else(|| KernelError::Failed("patch: edge reference".into()))?;
        let curve = ExactCurve::read(edge.parameters()).map_err(|err| KernelError::Invalid(format!("edge {e} cannot be sampled: {err}")))?;
        let v = edge.vertices[if forward { 0 } else { 1 }];
        let start = record.vertices.get(v as usize).map(|v| Vec3::new(v.point[0], v.point[1], v.point[2]));
        let start = start.ok_or_else(|| KernelError::Failed("patch: vertex reference".into()))?;
        Ok(Side { curve, interval: edge.interval, forward, start })
    }

    fn point(&mut self, t: f64) -> Option<Vec3> {
        if t <= 0.0 {
            return Some(self.start);
        }
        let [a, z] = self.interval;
        let s = t.min(1.0);
        self.curve.point(if self.forward { a + (z - a) * s } else { z - (z - a) * s })
    }

    /// The unit direction the loop runs the edge in at `t`.
    fn direction(&self, t: f64) -> Option<Vec3> {
        let [a, z] = self.interval;
        let s = t.clamp(0.0, 1.0);
        let (_, d) = self.curve.derivs(if self.forward { a + (z - a) * s } else { z - (z - a) * s })?;
        (if self.forward { d } else { d * -1.0 }).normalized()
    }
}

/// The plane of the loop when its edges certainly lie in one within `tol`, `None` otherwise
/// ([`FlatLoop::through`]). A flat loop that crosses itself bounds no one face: refused, with the
/// place (a face on it counts the part behind the crossing as negative, #46510).
fn planar(record: &b::Brep, chain: &[(usize, bool)], sides: &mut [Side], tol: f64) -> Result<Option<b::Surface>> {
    let Some((flat, _)) = flat_loop(record, chain, sides, tol) else { return Ok(None) };
    // Each side is drawn at uneven parameters: two alike would else both have a corner where they
    // cross at their middles.
    let uneven = |t: f64| t * (1.0 + 0.07 * (1.0 - t));
    let drawn = sides.iter_mut().map(|side| draw(&mut |t| side.point(uneven(t)))).collect::<Option<Vec<_>>>();
    if let Some(at) = drawn.and_then(|drawn| flat.crossing(&drawn.concat())) {
        return Err(KernelError::Invalid(format!("the loop crosses itself at {at}: a patch needs a loop that does not")));
    }
    Ok(flat.surface())
}

/// The loop `chain` as a flat one, with its edges' curves, when it certainly is within `tol`.
fn flat_loop<'a>(record: &'a b::Brep, chain: &[(usize, bool)], sides: &mut [Side], tol: f64) -> Option<(FlatLoop, Vec<&'a b::Curve>)> {
    const SAMPLES: usize = 16;
    let mut points = Vec::with_capacity(sides.len() * SAMPLES);
    for side in sides.iter_mut() {
        for k in 0..SAMPLES {
            points.push(side.point(k as f64 / SAMPLES as f64)?);
        }
    }
    let curves = chain.iter().map(|&(e, _)| Some(&record.edges.get(e)?.curve)).collect::<Option<Vec<_>>>()?;
    Some((FlatLoop::through(points, &curves, tol)?, curves))
}

/// Loops of free edges in one plane, one around the others: the edges of one missing flat face.
pub(crate) struct HoledLoop {
    /// The loops, by their place in the list given: the outline first, then its holes.
    pub(crate) loops: Vec<usize>,
    /// The outline's edges run counter-clockwise about the plane's normal, then each hole's
    /// clockwise.
    chain: Vec<(usize, bool)>,
    /// How many edges of `chain` each loop has.
    lengths: Vec<usize>,
    surface: b::Surface,
    /// How far the edges may lie from the plane.
    tolerance: f64,
}

/// The loops of `loops` (each its edges in `body`'s record, in any order) that bound one flat
/// face together ([`cad_geom::flat_loop::holed_outlines`]). One that does not close or is not
/// flat is in no group: it is patched by itself.
pub(crate) fn holed_loops(body: &Body, loops: &[Vec<usize>]) -> Result<Vec<HoledLoop>> {
    if loops.len() < 2 {
        return Ok(Vec::new());
    }
    let record = crate::native::brep_record(body)?;
    let mut chains = Vec::new();
    let mut flats = Vec::new();
    for (index, edges) in loops.iter().enumerate() {
        // An imported edge may lie off its plane by the tolerance it states.
        let tolerance = edges.iter().filter_map(|&e| record.edges.get(e)).map(|e| e.tolerance).fold(planarity_tolerance(body), f64::max);
        let Ok(chain) = closed_chain(&record, edges.clone()) else { continue };
        let Ok(mut sides) = chain.iter().map(|&(e, forward)| Side::new(&record, e, forward)).collect::<Result<Vec<_>>>() else { continue };
        let Some((flat, curves)) = flat_loop(&record, &chain, &mut sides, tolerance) else { continue };
        let Some(drawn) = sides.iter_mut().map(|side| draw(&mut |t| side.point(t))).collect::<Option<Vec<_>>>() else { continue };
        chains.push((index, chain));
        flats.push(LoopOutline { flat, curves, drawn: drawn.concat() });
    }
    let mut out = Vec::new();
    for group in holed_outlines(&flats) {
        let (Some((index, chain)), Some(outline)) = (chains.get(group.outline), flats.get(group.outline)) else { continue };
        let Some(surface) = outline.flat.surface() else { continue };
        let holes = group.holes.iter().filter_map(|&(hole, _)| flats.get(hole));
        let tolerance = holes.map(|h| h.flat.tolerance()).fold(outline.flat.tolerance(), f64::max);
        let mut made = HoledLoop { loops: vec![*index], chain: chain.clone(), lengths: vec![chain.len()], surface, tolerance };
        for (hole, turn) in group.holes {
            let Some((index, chain)) = chains.get(hole) else { continue };
            made.loops.push(*index);
            made.lengths.push(chain.len());
            if turn {
                made.chain.extend(chain.iter().rev().map(|&(e, forward)| (e, !forward)));
            } else {
                made.chain.extend_from_slice(chain);
            }
        }
        out.push(made);
    }
    Ok(out)
}

/// The flat face with holes the loops of `group` bound, on `body`'s own edges ([`holed_loops`]).
pub(crate) fn patch_holed_loop(body: &Body, group: &HoledLoop) -> Result<Body> {
    let record = crate::native::brep_record(body)?;
    let facing = Facing { ccw: true, sheet: None };
    let tol = face_tolerance(body).max(group.tolerance);
    patch_body(body, &record, &group.chain, &group.lengths, group.surface.clone(), facing, &Pcurves::Computed, tol)
}

/// Where a patch's pcurves come from: the record's routine (a plane), or the exact projection
/// onto a height field's plane.
enum Pcurves<'a> {
    Computed,
    Projected(&'a Projection),
}

/// The plane a height field stands on: its parameters are coordinates along `axes` from `origin`.
struct Projection {
    origin: Vec3,
    axes: [Vec3; 2],
}

impl Projection {
    /// The edge's exact pcurve on the height field: its curve projected onto the plane, which is
    /// affine, so a line or spline stays one with its knots and weights. `None` for a conic or a
    /// traced intersection, whose angle or trace parameter no B-spline in (u, v) reproduces.
    fn pcurve(&self, curve: &b::Curve, [a, z]: [f64; 2]) -> Option<Curve2> {
        let uv = |p: Vec3| [(p - self.origin).dot(self.axes[0]), (p - self.origin).dot(self.axes[1])];
        let v = |p: &[f64; 3]| Vec3::new(p[0], p[1], p[2]);
        let (degree, knots, ctrl): (usize, Vec<f64>, Vec<HPoint>) = match curve {
            b::Curve::Line { start, end } => {
                let (s, e) = (v(start), v(end));
                let (p, q) = (s + (e - s) * a, s + (e - s) * z);
                return Some(Curve2::Spline { knots: vec![a, a, z, z], points: vec![uv(p), uv(q)] });
            }
            b::Curve::Polyline { points } => {
                let mut knots = vec![0.0];
                knots.extend((0..points.len()).map(|i| i as f64));
                knots.push(points.len().saturating_sub(1) as f64);
                (1, knots, points.iter().map(|p| HPoint::weighted(v(p), 1.0)).collect())
            }
            b::Curve::Spline { knots, points } => {
                (knots.len().checked_sub(points.len() + 1)?, knots.clone(), points.iter().map(|p| HPoint::weighted(v(p), 1.0)).collect())
            }
            b::Curve::RationalSpline { knots, homogeneous } => (
                knots.len().checked_sub(homogeneous.len() + 1)?,
                knots.clone(),
                homogeneous.iter().map(|h| HPoint { x: h[0], y: h[1], z: h[2], w: h[3] }).collect(),
            ),
            b::Curve::Circle { .. } | b::Curve::Ellipse { .. } | b::Curve::SurfaceIntersection { .. } => return None,
        };
        // The piece on the edge's own interval (the same points at the same parameters).
        let domain = [*knots.get(degree)?, *knots.get(knots.len() - degree - 1)?];
        let (knots, ctrl) = if domain == [a, z] { (knots, ctrl) } else { solidcraft_geom::bspline::segment(degree, &knots, &ctrl, a, z).ok()? };
        let homogeneous = ctrl
            .iter()
            .map(|h| {
                let p = uv(Vec3::new(h.x / h.w, h.y / h.w, h.z / h.w));
                [p[0] * h.w, p[1] * h.w, h.w]
            })
            .collect();
        Some(Curve2::RationalSpline { knots, homogeneous })
    }
}

/// How a patch's face faces ([`patch_body`]): whether its loop runs counter-clockwise about the
/// surface's natural normal (`ccw`), and for a sheet refilled on its own loop whether that sheet's
/// face pointed along its own natural normal (`sheet`; none for a patch on a body's edges).
#[derive(Clone, Copy)]
struct Facing {
    ccw: bool,
    sheet: Option<bool>,
}

/// Each edge of `made` (made from `chain`'s edges of `record`, one for one) and its ends at least
/// as loose as the source edge and its ends: a sheet's side fitted to an arc carries its proved
/// distance from the arc, and a body built on that arc is still sewn to it.
fn keep_tolerances(made: &mut crate::sew::Assembled, record: &b::Brep, chain: &[(usize, bool)]) {
    for (k, c) in made.edges.iter().enumerate() {
        let (Some(j), Some(src)) = (c, chain.get(k).and_then(|&(e, _)| record.edges.get(e))) else { continue };
        let ends = src.vertices.iter().filter_map(|v| record.vertices.get(*v as usize)).fold(src.tolerance, |t, v| t.max(v.tolerance));
        let Some(edge) = made.brep.edges.get_mut(*j) else { continue };
        edge.tolerance = edge.tolerance.max(src.tolerance);
        for v in edge.vertices {
            if let Some(vertex) = made.brep.vertices.get_mut(v as usize) {
                vertex.tolerance = vertex.tolerance.max(ends);
            }
        }
    }
}

/// The one-face sheet on `surface` bounded by the loops `chain` of `record`'s own edges (one after
/// another, `lengths` edges each: the outer one, then any holes, clockwise), facing
/// as `facing` says (a patch's face along the surface's natural normal), each edge's pcurve the
/// exact projection where the surface is a height field. Its history is over
/// `[body]`: the face is new, each edge the body's own.
#[allow(clippy::too_many_arguments)]
fn patch_body(
    body: &Body,
    record: &b::Brep,
    chain: &[(usize, bool)],
    lengths: &[usize],
    surface: b::Surface,
    facing: Facing,
    pcurves: &Pcurves,
    tol: f64,
) -> Result<Body> {
    let fail = |m: &str| KernelError::Failed(format!("patch: {m}"));
    let mut vertices: Vec<[f64; 3]> = Vec::new();
    let mut vertex_of: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    let mut edges = Vec::with_capacity(chain.len());
    let mut uses = Vec::with_capacity(chain.len());
    for (k, &(e, forward)) in chain.iter().enumerate() {
        let edge = record.edges.get(e).ok_or_else(|| fail("edge reference"))?;
        let mut ends = [0u32; 2];
        for (end, v) in ends.iter_mut().zip(edge.vertices) {
            let next = u32::try_from(vertices.len()).map_err(|_| fail("vertex budget"))?;
            *end = *vertex_of.entry(v).or_insert(next);
            if *end == next {
                vertices.push(record.vertices.get(v as usize).ok_or_else(|| fail("vertex reference"))?.point);
            }
        }
        let given = match pcurves {
            Pcurves::Projected(p) => Some(p.pcurve(edge.parameters(), edge.interval).ok_or_else(|| {
                KernelError::Invalid(
                    "not supported yet: a fitted patch on a circular, elliptic or traced edge (it has no exact pcurve on the fit)".into(),
                )
            })?),
            Pcurves::Computed => None,
        };
        edges.push(PartEdge { curve: edge.curve.clone(), nurbs: edge.nurbs.as_deref().cloned(), interval: edge.interval, vertices: ends });
        uses.push(PartUse { edge: k as u32, forward, given });
    }
    // The face's normal: the surface's natural one, or for a sheet the way its face pointed (the
    // chain runs counter-clockwise about the sheet's natural normal, so the two agree when it
    // also does about the fill's). Its loop runs counter-clockwise about that normal.
    let forward = facing.sheet.is_none_or(|sheet| sheet == facing.ccw);
    let mut uses = uses.into_iter();
    let mut loops: Vec<Vec<PartUse>> = lengths.iter().map(|n| uses.by_ref().take(*n).collect()).collect();
    if facing.ccw != forward {
        for uses in &mut loops {
            uses.reverse();
            for u in uses {
                u.forward = !u.forward;
            }
        }
    }
    let mut made = assemble(Parts { vertices, edges, faces: vec![PartFace { surface, forward, loops }], tolerance: tol }, false)?;
    hold_gap(&mut made.brep, tol);
    if facing.sheet.is_some() {
        keep_tolerances(&mut made, record, chain);
    }
    let smlib = solidcraft_smlib::Brep::from_record(&made.brep, true).map_err(|e| crate::smlib_error("patch: SMLib", e))?;
    let (patch, order) = crate::native::body_from_smlib_ordered(&smlib)?;
    // The patch's edges in its own order, each from the loop edge it is.
    let Some(order) = order else { return Ok(patch) };
    let mut origins: Vec<Option<usize>> = vec![None; patch.edge_count()];
    for (k, c) in made.edges.iter().enumerate() {
        let (Some(c), Some(&(e, _))) = (c, chain.get(k)) else { continue };
        let j = if order.edges.is_empty() { *c } else { *order.edges.get(*c).ok_or_else(|| fail("edge order"))? };
        *origins.get_mut(j).ok_or_else(|| fail("edge order"))? = Some(e);
    }
    let Some(origins) = origins.into_iter().collect::<Option<Vec<usize>>>() else { return Ok(patch) };
    let history = History {
        operands: 1,
        faces: vec![FaceProv { origins: Vec::new(), change: Change::Generated }],
        edges: origins.into_iter().map(|edge| EdgeProv { faces: vec![0], origins: vec![EdgeOrigin::Edge { operand: 0, edge }] }).collect(),
    };
    patch.with_history(history, &[body])
}

/// The sheet of the general fill's patches on the loop `chain` of the record's edges: each edge
/// whole, or (a loop of five or more) its two halves at the middle of its interval, both on its
/// exact curve record; the spokes from the halves' common vertex to the centre; every pcurve the
/// straight line in (u, v) the patch gives its side. Its history is over `[body]`: every face is
/// new, each loop edge (or half) a piece of the body's own, each spoke new.
fn quilt_body(body: &Body, record: &b::Brep, chain: &[Piece], fill: &IsoFill, tol: f64) -> Result<Body> {
    use solidcraft_geom::fill_iso::{IsoSide, SpokeEnd};
    let fail = |m: &str| KernelError::Failed(format!("patch: {m}"));
    let index = |n: usize| u32::try_from(n).map_err(|_| fail("budget"));
    let mut vertices: Vec<[f64; 3]> = Vec::new();
    let mut vertex_of: std::collections::HashMap<u32, u32> = std::collections::HashMap::new();
    let mut middle_of: std::collections::HashMap<(usize, u64), u32> = std::collections::HashMap::new();
    let mut edges: Vec<PartEdge> = Vec::new();
    // Each part edge's origin: the record edge it is a piece of (`None` for a spoke).
    let mut origin: Vec<Option<usize>> = Vec::new();
    let mut piece_of: std::collections::HashMap<(usize, u64, u64), u32> = std::collections::HashMap::new();
    let mut spoke_of: std::collections::HashMap<usize, u32> = std::collections::HashMap::new();
    // The fill's vertices inside the loop first.
    for c in &fill.inner {
        vertices.push([c.x, c.y, c.z]);
    }
    let mut faces = Vec::with_capacity(fill.patches.len());
    for patch in &fill.patches {
        let mut uses = Vec::with_capacity(patch.sides.len());
        for side in &patch.sides {
            // A polyline in (u, v), its points at their curve parameters, in order.
            let line = |at: &[(f64, [f64; 2])]| {
                let mut knots: Vec<f64> = at.iter().take(1).chain(at).map(|(t, _)| *t).collect();
                knots.extend(at.last().map(|(t, _)| *t));
                Curve2::Spline { knots, points: at.iter().map(|(_, p)| *p).collect() }
            };
            match *side {
                IsoSide::Edge { edge: k, from, to, uv, ref via } => {
                    let &Piece { edge: e, forward, interval: [plo, phi] } = chain.get(k).ok_or_else(|| fail("side"))?;
                    let edge = record.edges.get(e).ok_or_else(|| fail("edge reference"))?;
                    // The patch's parameter runs the loop's way: the edge's own, reflected where the
                    // loop runs against it; a side's ends are its piece's ends or middle, exactly.
                    let tau = |t: f64| on_record(edge, [plo, phi], forward, t);
                    let (tf, tt) = (tau(from), tau(to));
                    let (lo, hi, along) = if tf < tt { (tf, tt, true) } else { (tt, tf, false) };
                    let key = (e, lo.to_bits(), hi.to_bits());
                    let id = match piece_of.get(&key) {
                        Some(id) => *id,
                        None => {
                            let ends = [
                                vertex_on(record, &mut vertices, &mut vertex_of, &mut middle_of, e, lo)?,
                                vertex_on(record, &mut vertices, &mut vertex_of, &mut middle_of, e, hi)?,
                            ];
                            let id = index(edges.len())?;
                            // The edge itself: the interval and the pcurve's parameter are on its
                            // NURBS form (a conic's), which it keeps.
                            edges.push(PartEdge {
                                curve: edge.curve.clone(),
                                nurbs: edge.nurbs.as_deref().cloned(),
                                interval: [lo, hi],
                                vertices: ends,
                            });
                            origin.push(Some(e));
                            piece_of.insert(key, id);
                            id
                        }
                    };
                    let [start, end] = uv;
                    let mut at = vec![(tf, start)];
                    at.extend(via.iter().map(|&(t, p)| (tau(t), p)));
                    at.push((tt, end));
                    if !along {
                        at.reverse();
                    }
                    uses.push(PartUse { edge: id, forward: along, given: Some(line(&at)) });
                }
                IsoSide::Spoke { spoke, forward, uv } => {
                    let id = match spoke_of.get(&spoke) {
                        Some(id) => *id,
                        None => {
                            let curve = fill.spokes.get(spoke).ok_or_else(|| fail("spoke"))?;
                            // Its ends: on the loop, in the record edge's parameter as the sides'
                            // pieces are (the same bits where a side's piece ends there), or inside.
                            let ends = fill.ends.get(spoke).ok_or_else(|| fail("spoke"))?;
                            let mut at = [0u32; 2];
                            for (slot, end) in at.iter_mut().zip(ends) {
                                *slot = match *end {
                                    SpokeEnd::Inner(i) if i < fill.inner.len() => index(i)?,
                                    SpokeEnd::Inner(_) => return Err(fail("spoke end")),
                                    SpokeEnd::Loop { edge: k, t } => {
                                        let &Piece { edge: e, forward, interval: [plo, phi] } = chain.get(k).ok_or_else(|| fail("spoke"))?;
                                        let edge = record.edges.get(e).ok_or_else(|| fail("edge reference"))?;
                                        vertex_on(record, &mut vertices, &mut vertex_of, &mut middle_of, e, on_record(edge, [plo, phi], forward, t))?
                                    }
                                };
                            }
                            let [start, end] = at;
                            let id = index(edges.len())?;
                            let spline = match &curve.weights {
                                Some(w) => b::Curve::RationalSpline {
                                    knots: curve.knots.clone(),
                                    homogeneous: curve.points.iter().zip(w).map(|(p, w)| [p.x * w, p.y * w, p.z * w, *w]).collect(),
                                },
                                None => {
                                    b::Curve::Spline { knots: curve.knots.clone(), points: curve.points.iter().map(|p| [p.x, p.y, p.z]).collect() }
                                }
                            };
                            edges.push(PartEdge { curve: spline, nurbs: None, interval: [0.0, 1.0], vertices: [start, end] });
                            origin.push(None);
                            spoke_of.insert(spoke, id);
                            id
                        }
                    };
                    let at = if forward { uv } else { [uv[1], uv[0]] };
                    let [start, end] = at;
                    uses.push(PartUse { edge: id, forward, given: Some(line(&[(0.0, start), (1.0, end)])) });
                }
            }
        }
        faces.push(PartFace { surface: crate::surfaces::spline_surface(&patch.surface), forward: true, loops: vec![uses] });
    }
    let mut made = assemble(Parts { vertices, edges, faces, tolerance: tol }, false)?;
    hold_gap(&mut made.brep, tol);
    let smlib = solidcraft_smlib::Brep::from_record(&made.brep, true).map_err(|e| crate::smlib_error("patch: SMLib", e))?;
    let (sheet, order) = crate::native::body_from_smlib_ordered(&smlib)?;
    let Some(order) = order else { return Ok(sheet) };
    let place = |list: &[usize], c: usize| if list.is_empty() { Some(c) } else { list.get(c).copied() };
    // Each body edge's origin and the body faces beside it.
    let mut prov: Vec<Option<EdgeProv>> = vec![None; sheet.edge_count()];
    let record_out = &made.brep;
    for (pe, c) in made.edges.iter().enumerate() {
        let Some(c) = *c else { continue };
        let j = place(&order.edges, c).ok_or_else(|| fail("edge order"))?;
        let mut beside: Vec<usize> =
            record_out.edges.get(c).map(|x| x.uses.iter().filter_map(|u| place(&order.faces, u.face as usize)).collect()).unwrap_or_default();
        beside.sort_unstable();
        beside.dedup();
        let origins = origin.get(pe).copied().flatten().map(|edge| vec![EdgeOrigin::Edge { operand: 0, edge }]).unwrap_or_default();
        *prov.get_mut(j).ok_or_else(|| fail("edge order"))? = Some(EdgeProv { faces: beside, origins });
    }
    let Some(edges) = prov.into_iter().collect::<Option<Vec<EdgeProv>>>() else { return Ok(sheet) };
    let history = History { operands: 1, faces: vec![FaceProv { origins: Vec::new(), change: Change::Generated }; sheet.face_count()], edges };
    sheet.with_history(history, &[body])
}

/// A patch record's edges and vertices given the tolerances that hold a surface `gap` from them.
/// A record's tolerance is SMLib's intersection tolerance, twice the zone tolerance SMLib holds an
/// edge's gap to its faces to, and a vertex holds gaps up to half its zone tolerance (SMLib's
/// `SM_XSECT_TO_ZONETOL3D`, `SmBrep::ValidateAndUpdateTolerances`): an edge takes `2·gap`, a
/// vertex `4·gap`.
fn hold_gap(brep: &mut b::Brep, gap: f64) {
    for e in &mut brep.edges {
        e.tolerance = e.tolerance.max(2.0 * gap);
    }
    for v in &mut brep.vertices {
        v.tolerance = v.tolerance.max(4.0 * gap);
    }
}

/// The part vertex at parameter `t` of record edge `e`: the record's own vertex at an end of the
/// edge's interval (made once), else [`middle`].
fn vertex_on(
    record: &b::Brep,
    vertices: &mut Vec<[f64; 3]>,
    vertex_of: &mut std::collections::HashMap<u32, u32>,
    middle_of: &mut std::collections::HashMap<(usize, u64), u32>,
    e: usize,
    t: f64,
) -> Result<u32> {
    let fail = |m: &str| KernelError::Failed(format!("patch: {m}"));
    let edge = record.edges.get(e).ok_or_else(|| fail("edge reference"))?;
    let [a, z] = edge.interval;
    if t != a && t != z {
        return middle(vertices, middle_of, e, edge, t);
    }
    let [start, finish] = edge.vertices;
    let v = if t == a { start } else { finish };
    let next = u32::try_from(vertices.len()).map_err(|_| fail("vertex budget"))?;
    let id = *vertex_of.entry(v).or_insert(next);
    if id == next {
        vertices.push(record.vertices.get(v as usize).ok_or_else(|| fail("vertex reference"))?.point);
    }
    Ok(id)
}

/// The vertex at parameter `t` inside record edge `e` (`edge`), made once.
fn middle(vertices: &mut Vec<[f64; 3]>, made: &mut std::collections::HashMap<(usize, u64), u32>, e: usize, edge: &b::Edge, t: f64) -> Result<u32> {
    let k = (e, t.to_bits());
    if let Some(v) = made.get(&k) {
        return Ok(*v);
    }
    let p = ExactCurve::read(edge.parameters())
        .ok()
        .and_then(|c| c.point(t))
        .ok_or_else(|| KernelError::Failed("patch: an edge has no middle".into()))?;
    let v = u32::try_from(vertices.len()).map_err(|_| KernelError::Failed("patch: vertex budget".into()))?;
    vertices.push([p.x, p.y, p.z]);
    made.insert(k, v);
    Ok(v)
}

/// How far a loop's edges may be from a plane for its patch to be that plane: `10⁻⁷` of the
/// body's size, at least the linear tolerance (`10⁻⁶` mm) — the body's own "same point"
/// tolerance, since a planar face is exact and other operations treat it as containing its
/// edges to that tolerance. A fitted face gets [`face_tolerance`], ten times looser.
pub(crate) fn planarity_tolerance(body: &Body) -> f64 {
    (placed_size(body) * 1e-7).max(solidcraft_geom::LINEAR_TOL)
}

/// The body's size as the fill tolerances take it, the same wherever the body is and however it
/// is turned (the bounding box's diagonal is not: a cup turned 0.7 rad about (1, 2, 3) grows from
/// 54.7 to 61.6, and its fill was sampled to another tolerance): the diameter of the smallest ball
/// holding its vertices. (Twice the farthest vertex's distance from their centroid is not the
/// body's size where the vertices crowd one end: up to twice its diameter, and a rounded box's G2
/// corner patch, its vertices crowding that corner, then fitted past the box.) A body with no
/// vertices takes its box's diagonal.
fn placed_size(body: &Body) -> f64 {
    let vertices: Vec<Vec3> = body.record().vertices.iter().map(|v| Vec3::new(v.point[0], v.point[1], v.point[2])).collect();
    solidcraft_geom::Ball::enclosing(&vertices).map_or_else(|| body.size(), |ball| ball.diameter())
}

/// How far the fill's surface may be from the loop's edges: `10⁻⁶` of the body's size
/// ([`placed_size`]), at least
/// `10⁻⁵` mm — ten times [`planarity_tolerance`]. Ten times the linear tolerance because a
/// fitted surface approaches curved edges like a cubic spline, so each further factor of ten
/// costs about twice the spans each way, and imported edges may already lie `10⁻⁵` mm or more off
/// their vertices. Later operations must take the face to contain its edges within this
/// tolerance, not the linear one: the face's edges are the body's exact edges, the surface
/// between them is the fit (the patch record's edges and vertices hold this gap: [`hold_gap`]).
pub(crate) fn face_tolerance(body: &Body) -> f64 {
    (placed_size(body) * 1e-6).max(1e-5)
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use solidcore_ops::eval_curve::ExactCurve;
    use solidcore_ops::eval_surface::ExactSurface;
    use solidcore_record::brep::{self as b};
    use solidcore_record::{Loop2, Plane, Region2, Vec2, Vec3};
    use solidcraft_geom::prelude::*;

    use crate::body::Body;
    use crate::boolean_record::tests::{Reach, checked};
    use crate::history::{Change, EdgeOrigin};
    use crate::sew::{PartEdge, PartFace, PartUse, Parts, assemble};
    use crate::{BoolOp, boolean, copy_faces, cylinder, extrude, measure, patch_edges, patch_edges_crowned, stitch};

    fn v3(p: [f64; 3]) -> Vec3 {
        Vec3::new(p[0], p[1], p[2])
    }

    /// The cutting cylinder: axis along y at x = 0, z = 50, radius 40, so the top of a prism
    /// within 20 of the axis and 20 high is cut away everywhere (to between 10 and 15.4 mm).
    fn cut_height(x: f64) -> f64 {
        50.0 - (1600.0 - x * x).sqrt()
    }

    /// A prism on the polygon `corners`, 20 high, its top cut by the cylinder; the cut solid, the
    /// open cup without its top, and a point on each rim edge (the edges' midpoints in plan).
    /// `inside` is a point inside the polygon.
    fn cup(corners: &[Vec2], inside: Vec2) -> (Body, Body, Vec<Vec3>) {
        let prism = extrude(&Plane::XY, &[Region2 { outer: Loop2::polygon(corners), holes: vec![] }], 0.0, 20.0).unwrap().pop().unwrap();
        let tool = cylinder(Vec3::new(0.0, -60.0, 50.0), Vec3::Y, 40.0, 120.0).unwrap();
        let solid = boolean(&prism, &tool, BoolOp::Cut).unwrap().unwrap();
        let n = corners.len();
        let mut keep = vec![inside.extend(0.0)];
        let mut rim = Vec::new();
        for k in 0..n {
            let m = corners[k].lerp(corners[(k + 1) % n], 0.5);
            keep.push(m.extend(5.0));
            rim.push(m.extend(cut_height(m.x)));
        }
        let open = copy_faces(&solid, &keep).unwrap();
        assert!(open.is_surface());
        (solid, open, rim)
    }

    fn regular(n: usize, phase: f64) -> Vec<Vec2> {
        (0..n).map(|k| Vec2::from_angle(phase + k as f64 * std::f64::consts::TAU / n as f64) * 20.0).collect()
    }

    /// The body's record.
    fn record(body: &Body) -> b::Brep {
        crate::native::brep_record(body).unwrap()
    }

    /// The surface of the body's first face.
    fn first_surface(body: &Body) -> b::Surface {
        record(body).faces[0].surface.clone()
    }

    /// The distance from `p` to the surface (its nearest point).
    fn to_surface(s: &b::Surface, p: Vec3) -> f64 {
        let e = ExactSurface::new(s).unwrap();
        let uv = e.project(p, None, f64::INFINITY).expect("a nearest point");
        e.point(uv).unwrap().dist(p)
    }

    /// The farthest point along the first face's edges from its surface.
    fn edges_off_surface(body: &Body) -> f64 {
        let r = record(body);
        let face = &r.faces[0];
        let mut worst = 0.0f64;
        for l in &face.loops {
            let b::Loop::Edges { edges } = l else { continue };
            for u in edges {
                let e = &r.edges[u.edge as usize];
                let c = ExactCurve::read(e.parameters()).unwrap();
                let [t0, t1] = e.interval;
                for k in 0..=24 {
                    worst = worst.max(to_surface(&face.surface, c.point(t0 + (t1 - t0) * k as f64 / 24.0).unwrap()));
                }
            }
        }
        worst
    }

    /// Whether every edge of `made` is one of `of`'s own: the same kind of curve, on the same
    /// interval, on the curve it is parameterised on (its NURBS form where it has one) to
    /// rounding: the same knots and control points within 10⁻¹² of their size. (SMLib makes a
    /// conic's frame and NURBS form again on a round trip, the last bit of a coordinate apart.)
    fn own_edges(made: &Body, of: &Body) -> bool {
        let own = record(of).edges;
        let kind = |e: &b::Edge| std::mem::discriminant(&e.curve);
        let close = |p: &[f64], q: &[f64]| p.len() == q.len() && p.iter().zip(q).all(|(x, y)| (x - y).abs() <= 1e-12 * (1.0 + x.abs().max(y.abs())));
        let same = |c: &b::Curve, d: &b::Curve| match (c, d) {
            (b::Curve::Spline { knots: k, points: p }, b::Curve::Spline { knots: l, points: q }) => {
                k == l && p.len() == q.len() && p.iter().zip(q).all(|(x, y)| close(x, y))
            }
            (b::Curve::RationalSpline { knots: k, homogeneous: p }, b::Curve::RationalSpline { knots: l, homogeneous: q }) => {
                k == l && p.len() == q.len() && p.iter().zip(q).all(|(x, y)| close(x, y))
            }
            _ => c == d,
        };
        record(made).edges.iter().all(|e| own.iter().any(|o| kind(o) == kind(e) && same(o.parameters(), e.parameters()) && o.interval == e.interval))
    }

    /// The fill's mesh: every normal finite, and no triangle folded over (all face the same way
    /// as the mesh's total area vector, by a clear margin).
    fn mesh_is_clean(fill: &Body) -> f64 {
        let m = fill.mesh(&crate::MeshTolerance::chord(0.01)).unwrap();
        assert!(!m.triangles.is_empty());
        assert!(m.normals.iter().all(|n| n.is_finite() && n.len() > 0.5), "a mesh normal is not finite");
        let tri = |t: &[u32; 3]| m.tri(t).unwrap();
        let total = m.triangles.iter().map(|t| {
            let [a, b, c] = tri(t);
            (b - a).cross(c - a)
        });
        let total = total.fold(Vec3::ZERO, |s, v| s + v);
        let n = total.normalized().unwrap();
        for t in &m.triangles {
            let [a, b, c] = tri(t);
            let v = (b - a).cross(c - a);
            if v.len() > 1e-12 {
                assert!(v.dot(n) > 0.0, "a folded triangle");
            }
        }
        measure(fill).unwrap().area
    }

    /// Fill the rim, check the face, stitch it back: (the fill, the closed solid's volume).
    fn fill_rim(open: &Body, rim: &[Vec3]) -> (Body, f64) {
        let fill = patch_edges(open, rim).unwrap();
        assert!(fill.is_surface());
        assert_eq!(fill.face_count(), 1, "one face");
        assert!(!matches!(first_surface(&fill), b::Surface::Plane { .. }));
        // Its edges are the open body's own, and nothing else.
        assert!(own_edges(&fill, open), "an edge that is not the body's");
        let h = checked(&fill, &[open], 0.05, Reach { made: 0.0, moved: 0.0 }, &|_| true);
        assert!(h.faces.iter().all(|f| f.change == Change::Generated && f.origins.is_empty()));
        assert!(h.edges.iter().all(|e| matches!(e.origins.as_slice(), [EdgeOrigin::Edge { operand: 0, .. }])));
        let off = edges_off_surface(&fill);
        let tol = super::face_tolerance(open);
        assert!(off <= tol, "an edge is {off} off the face (tolerance {tol})");
        mesh_is_clean(&fill);
        let closed = stitch(&[open, &fill], 0.0).unwrap();
        assert!(!closed.is_surface(), "the fill closes the cup");
        (fill, measure(&closed).unwrap().volume)
    }

    /// The fill's height over the point `(x, y)`: Newton's method on the surface's `x`, `y` from
    /// the middle of its face's domain (or the last answer).
    fn height_over(body: &Body, x: f64, y: f64, start: &mut Option<(f64, f64)>) -> Option<f64> {
        let r = record(body);
        let face = &r.faces[0];
        let s = ExactSurface::new(face.parameters()).ok()?;
        let [[u0, u1], [v0, v1]] = face.domain;
        let (mut u, mut v) = start.unwrap_or(((u0 + u1) / 2.0, (v0 + v1) / 2.0));
        for _ in 0..30 {
            let (q, a, b) = s.derivs(u, v)?;
            let (rx, ry) = (q.x - x, q.y - y);
            let det = a.x * b.y - a.y * b.x;
            if det.abs() < 1e-300 {
                return None;
            }
            u = (u - (b.y * rx - b.x * ry) / det).clamp(u0, u1);
            v = (v - (a.x * ry - a.y * rx) / det).clamp(v0, v1);
        }
        let q = s.point([u, v])?;
        *start = Some((u, v));
        ((q.x - x).det_hypot(q.y - y) < 1e-9).then_some(q.z)
    }

    /// The volume the cut prism gains with the fill for its top: the fill's height above the
    /// cylinder integrated over the polygon (midpoint rule on a 300 × 300 grid; the integrand
    /// vanishes on the rim, so cells across it add little error).
    fn gained(fill: &Body, corners: &[Vec2]) -> f64 {
        let polygon = solidcraft_geom::Ring::from(corners.to_vec());
        let solidcraft_geom::Aabb2 { min: lo, max: hi } = polygon.bounds();
        let n = 300;
        let (dx, dy) = ((hi.x - lo.x) / n as f64, (hi.y - lo.y) / n as f64);
        let inside = |x: f64, y: f64| polygon.contains(Vec2::new(x, y));
        let mut sum = 0.0;
        let mut start = None;
        for i in 0..n {
            let x = lo.x + (i as f64 + 0.5) * dx;
            for j in 0..n {
                let y = lo.y + (j as f64 + 0.5) * dy;
                if inside(x, y) {
                    let h = height_over(fill, x, y, &mut start).expect("the fill covers the polygon");
                    sum += (h - cut_height(x)) * dx * dy;
                }
            }
        }
        sum
    }

    /// The closed solid's volume against the cut prism's plus what the fill adds over the
    /// cylinder (integrated independently, [`gained`]); they agree to the integration's error
    /// (0.1% of what the fill adds) plus the error of measuring both solids on meshes
    /// (`5·10⁻⁵` of the volume).
    fn check_volume(name: &str, solid: &Body, fill: &Body, corners: &[Vec2], got: f64) {
        let prism = measure(solid).unwrap().volume;
        let extra = gained(fill, corners);
        let want = prism + extra;
        let bound = 1e-3 * extra.abs() + 5e-5 * want;
        eprintln!("{name}: closed volume {got:.4}, cut prism {prism:.4} + fill above the cylinder {extra:.4} = {want:.4} (bound ±{bound:.4})");
        assert!((got - want).abs() <= bound, "{name}: {got} vs {want}");
    }

    /// An open sheet of walls hanging from the closed loop `top` (each a curve record from one
    /// corner to the next, `corners[k]` to `corners[k + 1]`), each wall swept straight along
    /// `drop`: a plane under a line, a ruled B-spline under a spline (its pcurves its exact iso
    /// lines and rulings).
    fn walls(corners: &[Vec3], top: &[b::Curve], drop: Vec3) -> Body {
        let n = corners.len();
        let arr = |p: Vec3| [p.x, p.y, p.z];
        // Vertices: the top corners, then the bottom ones.
        let vertices: Vec<[f64; 3]> = corners.iter().map(|p| arr(*p)).chain(corners.iter().map(|p| arr(*p + drop))).collect();
        let moved = |c: &b::Curve| match c {
            b::Curve::Line { start, end } => b::Curve::Line { start: arr(v3(*start) + drop), end: arr(v3(*end) + drop) },
            b::Curve::Spline { knots, points } => {
                b::Curve::Spline { knots: knots.clone(), points: points.iter().map(|p| arr(v3(*p) + drop)).collect() }
            }
            _ => panic!("lines and splines"),
        };
        let interval = |c: &b::Curve| match c {
            b::Curve::Spline { knots, points } => [knots[knots.len() - points.len() - 1], knots[points.len()]],
            _ => [0.0, 1.0],
        };
        let mut edges = Vec::new();
        for k in 0..n {
            let c = &top[k];
            edges.push(PartEdge { nurbs: None, curve: c.clone(), interval: interval(c), vertices: [k as u32, ((k + 1) % n) as u32] });
            edges.push(PartEdge { nurbs: None, curve: moved(c), interval: interval(c), vertices: [(n + k) as u32, (n + (k + 1) % n) as u32] });
            edges.push(PartEdge {
                nurbs: None,
                curve: b::Curve::Line { start: arr(corners[k]), end: arr(corners[k] + drop) },
                interval: [0.0, 1.0],
                vertices: [k as u32, (n + k) as u32],
            });
        }
        let (top_edge, bottom_edge, down) = (|k: usize| 3 * k as u32, |k: usize| 3 * k as u32 + 1, |k: usize| 3 * (k % n) as u32 + 2);
        let mut faces = Vec::new();
        for k in 0..n {
            let (surface, given) = match &top[k] {
                b::Curve::Spline { knots, points } => {
                    let rows: Vec<Vec<[f64; 3]>> = points.iter().map(|p| vec![*p, arr(v3(*p) + drop)]).collect();
                    let [a, z] = interval(&top[k]);
                    let degree = knots.len() - points.len() - 1;
                    let greville = |v: f64| -> b::Curve2 {
                        let pts = (0..points.len()).map(|i| [(1..=degree).map(|r| knots[i + r]).sum::<f64>() / degree as f64, v]).collect();
                        b::Curve2::Spline { knots: knots.clone(), points: pts }
                    };
                    let ruling = |u: f64| b::Curve2::Spline { knots: vec![0.0, 0.0, 1.0, 1.0], points: vec![[u, 0.0], [u, 1.0]] };
                    let surface = b::Surface::Spline { u_knots: knots.clone(), v_knots: vec![0.0, 0.0, 1.0, 1.0], points: rows };
                    (surface, Some([greville(0.0), ruling(z), greville(1.0), ruling(a)]))
                }
                _ => {
                    let (p, q) = (corners[k], corners[(k + 1) % n]);
                    let u = (q - p).normalized().unwrap();
                    let w = (drop - u * drop.dot(u)).normalized().unwrap();
                    (b::Surface::Plane { origin: arr(p), u_axis: arr(u), v_axis: arr(w) }, None)
                }
            };
            // Round the wall: along the top, down its far side, back along the bottom, up.
            let mut uses = vec![
                PartUse { edge: top_edge(k), forward: true, given: None },
                PartUse { edge: down(k + 1), forward: true, given: None },
                PartUse { edge: bottom_edge(k), forward: false, given: None },
                PartUse { edge: down(k), forward: false, given: None },
            ];
            if let Some(given) = given {
                for (u, g) in uses.iter_mut().zip(given) {
                    u.given = Some(g);
                }
            }
            faces.push(PartFace { surface, forward: true, loops: vec![uses] });
        }
        let made = assemble(Parts { vertices, edges, faces, tolerance: 1e-6 }, false).unwrap();
        crate::native::body_from_smlib(&solidcraft_smlib::Brep::from_record(&made.brep, true).unwrap()).unwrap()
    }

    /// The paraboloid z = (x² + y²)/40 over a square 48 wide, one biquadratic face, with a hole whose
    /// six sides stand over a regular hexagon 10 from the axis to its corners: each side a
    /// quadratic B-spline on the interval `intervals` gives (in turn), with a knot at the
    /// middle of it. Every curve is on the face exactly, and the loop's corners are met by one tangent
    /// plane. With it, a point on each of the hole's sides.
    fn bowl_with_a_hole(intervals: [[f64; 3]; 2]) -> (Body, Vec<Vec3>) {
        const HALF: f64 = 24.0;
        let height = |p: Vec2, q: Vec2| (p.x * q.x + p.y * q.y) / 40.0;
        // Over a straight line in plan the height is quadratic: the control points are its polar
        // form's values, L(s)·L(t)/40, over the points L((s + t)/2) of the line.
        let ends = [(0.0, 0.0), (0.0, 0.5), (0.5, 1.0), (1.0, 1.0)];
        let on = |a: Vec2, b: Vec2| {
            ends.map(|(s, t)| {
                let p = a.lerp(b, 0.5 * (s + t));
                [p.x, p.y, height(a.lerp(b, s), a.lerp(b, t))]
            })
        };
        let square: Vec<Vec2> = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].iter().map(|&(x, y)| Vec2::new(x * HALF, y * HALF)).collect();
        let hexagon: Vec<Vec2> = regular(6, 0.3).iter().map(|p| *p * 0.5).collect();
        let (mut vertices, mut edges, mut given) = (Vec::new(), Vec::new(), Vec::new());
        for ring in [&square, &hexagon] {
            let (n, base) = (ring.len(), vertices.len());
            for k in 0..n {
                let (a, b) = (ring[k], ring[(k + 1) % n]);
                let [from, middle, to] = if n == 6 { intervals[k % 2] } else { [0.0, 0.5, 1.0] };
                let knots = vec![from, from, from, middle, to, to, to];
                let points = on(a, b).to_vec();
                let flat = points.iter().map(|p| [(p[0] + HALF) / (2.0 * HALF), (p[1] + HALF) / (2.0 * HALF)]).collect();
                vertices.push([a.x, a.y, height(a, a)]);
                given.push(b::Curve2::Spline { knots: knots.clone(), points: flat });
                edges.push(PartEdge {
                    nurbs: None,
                    curve: b::Curve::Spline { knots, points },
                    interval: [from, to],
                    vertices: [(base + k) as u32, (base + (k + 1) % n) as u32],
                });
            }
        }
        // x² on [−24, 24] has the control values 24², −24², 24² (its polar form x·y at the ends).
        let (at, square_of) = ([-HALF, 0.0, HALF], [HALF * HALF, -HALF * HALF, HALF * HALF]);
        let net = (0..3).map(|i| (0..3).map(|j| [at[i], at[j], (square_of[i] + square_of[j]) / 40.0]).collect()).collect();
        let unit = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let side = |k: usize, forward: bool| PartUse { edge: k as u32, forward, given: Some(given[k].clone()) };
        // The normal is up: round the outside counter-clockwise, round the hole clockwise.
        let loops = vec![(0..4).map(|k| side(k, true)).collect(), (4..10).rev().map(|k| side(k, false)).collect()];
        let face = PartFace { surface: b::Surface::Spline { u_knots: unit.clone(), v_knots: unit, points: net }, forward: true, loops };
        let made = assemble(Parts { vertices, edges, faces: vec![face], tolerance: 1e-6 }, false).unwrap();
        let body = crate::native::body_from_smlib(&solidcraft_smlib::Brep::from_record(&made.brep, true).unwrap()).unwrap();
        let rim = (0..6)
            .map(|k| {
                let p = hexagon[k].lerp(hexagon[(k + 1) % 6], 0.5);
                p.extend(height(p, p))
            })
            .collect();
        (body, rim)
    }

    /// A six-sided hole whose edges are splines with a knot at their middle, on intervals whose
    /// middle, taken by halving, is a rounding error off that knot: patched G1, each edge is cut
    /// exactly at its own knot (SMLib refuses an edge that ends a rounding error off one), and
    /// the patch sews onto the face, leaving only that face's four outer edges free.
    #[test]
    fn a_rim_of_edges_with_a_knot_beside_their_middle_is_patched_and_sewn() {
        let intervals = [[0.1, 0.4, 0.7], [1.1, 2.4, 3.7]];
        assert!(intervals.iter().all(|[a, m, z]| 0.5 * (a + z) != *m), "the knot is off the halved interval");
        let (open, rim) = bowl_with_a_hole(intervals);
        let spec = super::PatchSpec { continuity: super::Continuity::G1, ..super::PatchSpec::default() };
        let (fill, report) = super::patch_edges_report(&open, &rim, &spec).unwrap();
        assert_eq!(fill.face_count(), 6, "a patch to a corner");
        assert!(report.normal_excess_deg <= super::PATCH_ANGLE_TOL_DEG, "{report:?}");
        let halves: Vec<[f64; 2]> = record(&fill).edges.iter().filter(|e| e.uses.len() == 1).map(|e| e.interval).collect();
        assert_eq!(halves.len(), 12);
        for [a, m, z] in intervals {
            assert_eq!(halves.iter().filter(|h| **h == [a, m]).count(), 3, "{halves:?}");
            assert_eq!(halves.iter().filter(|h| **h == [m, z]).count(), 3, "{halves:?}");
        }
        let sewn = stitch(&[&open, &fill], 0.0).unwrap();
        assert_eq!(record(&sewn).edges.iter().filter(|e| e.uses.len() == 1).count(), 4, "only the outer rim is free");
    }

    #[test]
    fn regular_rims_of_three_to_eight_sides_fill_with_one_face_and_close_the_cup() {
        for n in 3..=8 {
            let corners = regular(n, 0.3);
            let (solid, open, rim) = cup(&corners, Vec2::ZERO);
            let (fill, got) = fill_rim(&open, &rim);
            assert_eq!(fill.edge_count(), n, "the rim's own edges");
            check_volume(&format!("{n} sides"), &solid, &fill, &corners, got);
        }
    }

    #[test]
    fn concave_rims_fill_with_one_face() {
        let v = |x: f64, y: f64| Vec2::new(x, y);
        let shapes = [
            ("dart", vec![v(-10.0, 0.0), v(15.0, -12.0), v(3.0, 0.0), v(15.0, 12.0)], v(0.0, 0.0)),
            ("arrow", vec![v(-12.0, 0.0), v(0.0, -10.0), v(0.0, -4.0), v(14.0, 0.0), v(0.0, 4.0)], v(0.0, 0.0)),
            (
                "plus",
                vec![
                    v(-4.0, -14.0),
                    v(4.0, -14.0),
                    v(4.0, -4.0),
                    v(14.0, -4.0),
                    v(14.0, 4.0),
                    v(4.0, 4.0),
                    v(4.0, 14.0),
                    v(-4.0, 14.0),
                    v(-4.0, 4.0),
                    v(-14.0, 4.0),
                    v(-14.0, -4.0),
                    v(-4.0, -4.0),
                ],
                v(0.0, 0.0),
            ),
        ];
        for (name, corners, inside) in shapes {
            let (solid, open, rim) = cup(&corners, inside);
            let (fill, got) = fill_rim(&open, &rim);
            assert_eq!(fill.edge_count(), corners.len(), "{name}: the rim's own edges");
            check_volume(name, &solid, &fill, &corners, got);
        }
    }

    #[test]
    fn a_flat_corner_between_two_edges_is_kept() {
        // A rim of five straight edges, two of them in line (a 180° corner between them), the
        // four true corners at different heights; walls hang below it.
        let p = |x: f64, y: f64, z: f64| Vec3::new(x, y, z);
        let v = [p(-14.0, -14.0, 12.0), p(0.0, -14.0, 12.0), p(14.0, -14.0, 12.0), p(14.0, 14.0, 15.0), p(-14.0, 14.0, 10.0)];
        let arr = |q: Vec3| [q.x, q.y, q.z];
        let top: Vec<b::Curve> = (0..5).map(|k| b::Curve::Line { start: arr(v[k]), end: arr(v[(k + 1) % 5]) }).collect();
        let body = walls(&v, &top, Vec3::new(0.0, 0.0, -10.0));
        let rim: Vec<Vec3> = (0..5).map(|k| v[k].lerp(v[(k + 1) % 5], 0.5)).collect();
        let fill = patch_edges(&body, &rim).unwrap();
        assert_eq!((fill.face_count(), fill.edge_count()), (1, 5), "one face on all five edges");
        assert!(edges_off_surface(&fill) <= super::face_tolerance(&body));
        let area = mesh_is_clean(&fill);
        eprintln!("flat corner: one face of area {area}");
        assert!(area > 28.0 * 28.0 * 0.99 && area < 28.0 * 28.0 * 1.05, "{area}");
    }

    #[test]
    fn the_fill_does_not_depend_on_pick_order_or_where_the_body_is() {
        let (_, open, rim) = cup(&regular(5, 0.3), Vec2::ZERO);
        let (a, _) = fill_rim(&open, &rim);
        let mut shuffled = rim.clone();
        shuffled.rotate_left(3);
        shuffled.swap(0, 1);
        let (b, _) = fill_rim(&open, &shuffled);
        let (ra, rb) = (record(&a), record(&b));
        let (sa, sb) = (ExactSurface::new(ra.faces[0].parameters()).unwrap(), ExactSurface::new(rb.faces[0].parameters()).unwrap());
        let [[u0, u1], [v0, v1]] = ra.faces[0].domain;
        let mut gap = 0.0f64;
        for (x, y) in [(0.2, 0.3), (0.5, 0.5), (0.7, 0.9)] {
            let uv = [u0 + (u1 - u0) * x, v0 + (v1 - v0) * y];
            gap = gap.max(sa.point(uv).unwrap().dist(sb.point(uv).unwrap()));
        }
        assert!(gap < 1e-7, "pick order moved the surface by {gap}");
        let (area_a, area_b) = (mesh_is_clean(&a), mesh_is_clean(&b));
        assert!((area_a - area_b).abs() < area_a * 1e-9);
        // Moved and turned: the same area.
        let moved = crate::transform(&open, Vec3::new(130.0, -70.0, 40.0), Vec3::ZERO, Vec3::new(1.0, 2.0, 3.0), 0.7).unwrap();
        let ax = Vec3::new(1.0, 2.0, 3.0).normalized().unwrap();
        let turn = |p: Vec3| {
            // Rodrigues' rotation by 0.7 about `ax`, then the shift.
            let (c, s) = (0.7f64.det_cos(), 0.7f64.det_sin());
            p * c + ax.cross(p) * s + ax * (ax.dot(p) * (1.0 - c)) + Vec3::new(130.0, -70.0, 40.0)
        };
        let moved_rim: Vec<Vec3> = rim.iter().map(|p| turn(*p)).collect();
        let (c, _) = fill_rim(&moved, &moved_rim);
        let area_c = mesh_is_clean(&c);
        eprintln!("pick order: surfaces within {gap:e}; areas {area_a} / {area_b} / moved {area_c}");
        assert!((area_a - area_c).abs() < area_a * 1e-6, "{area_a} vs moved {area_c}");
    }

    #[test]
    fn a_saddle_rim_of_two_intersection_curves_fills() {
        // A round post with its top cut by the sideways cylinder: the rim is two intersection
        // curves; the fill is one face on them.
        let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let tool = cylinder(Vec3::new(0.0, -60.0, 50.0), Vec3::Y, 40.0, 120.0).unwrap();
        let solid = boolean(&post, &tool, BoolOp::Cut).unwrap().unwrap();
        let sides: Vec<Vec3> = (0..8).map(|k| Vec2::from_angle(k as f64 * 0.8).extend(0.0) * 10.0 + Vec3::new(0.0, 0.0, 5.0)).collect();
        let open = copy_faces(&solid, &[&[Vec3::ZERO][..], &sides].concat()).unwrap();
        let rim: Vec<Vec3> = [-0.98, 2.18]
            .map(|a: f64| {
                let (x, y) = (10.0 * a.det_cos(), 10.0 * a.det_sin());
                Vec3::new(x, y, cut_height(x))
            })
            .to_vec();
        let (fill, got) = fill_rim(&open, &rim);
        let circle: Vec<Vec2> = (0..720).map(|k| Vec2::from_angle(k as f64 * std::f64::consts::TAU / 720.0) * 10.0).collect();
        check_volume("saddle rim", &solid, &fill, &circle, got);
    }

    #[test]
    fn imported_edges_whose_vertices_are_off_their_curves_fill() {
        // The cup's vertices moved 2·10⁻⁵ mm off their curves, as a file might give them.
        let corners = regular(5, 0.3);
        let (solid, open, rim) = cup(&corners, Vec2::ZERO);
        let mut moved = record(&open);
        for v in &mut moved.vertices {
            v.point[0] += 2e-5;
            v.tolerance = v.tolerance.max(1e-4);
        }
        let imported = crate::native::body_from_smlib(&solidcraft_smlib::Brep::from_record(&moved, true).unwrap()).unwrap();
        let (fill, got) = fill_rim(&imported, &rim);
        check_volume("imported", &solid, &fill, &corners, got);
    }

    #[test]
    fn a_spline_edge_bulging_out_of_plane_is_never_given_a_flat_face() {
        // A flat rectangle of edges but for one cubic edge with a control point raised 1.5 mm: no
        // plane can be certified. A one-span bump is followed by the fitted face; a narrow one
        // (64 spans, about 1 mm wide, its third derivative jumping at every knot) may be beyond
        // a 32 × 32 grid, and then it is refused.
        for (spans, raised, must_fill) in [(1, 1, true), (64, 30, false)] {
            let count = spans + 3;
            let points: Vec<[f64; 3]> =
                (0..count).map(|i| [20.0 * i as f64 / (count - 1) as f64, 0.0, if i == raised { 1.5 } else { 0.0 }]).collect();
            // Uniform knots over [0, 1], clamped.
            let mut knots = vec![0.0; 4];
            knots.extend((1..spans).map(|i| i as f64 / spans as f64));
            knots.extend([1.0; 4]);
            let spline = b::Curve::Spline { knots, points };
            let c = ExactCurve::read(&spline).unwrap();
            let corners: Vec<Vec3> = [(0.0, 0.0), (20.0, 0.0), (20.0, 10.0), (0.0, 10.0)].iter().map(|&(x, y)| Vec3::new(x, y, 0.0)).collect();
            let line = |a: Vec3, z: Vec3| b::Curve::Line { start: [a.x, a.y, a.z], end: [z.x, z.y, z.z] };
            let top = vec![spline.clone(), line(corners[1], corners[2]), line(corners[2], corners[3]), line(corners[3], corners[0])];
            let body = walls(&corners, &top, Vec3::new(0.0, 0.0, -5.0));
            let peak = c.point((raised as f64 + 1.0) / (count + 1) as f64).unwrap();
            let rim = [c.point(0.5).unwrap(), Vec3::new(20.0, 5.0, 0.0), Vec3::new(10.0, 10.0, 0.0), Vec3::new(0.0, 5.0, 0.0)];
            match patch_edges(&body, &rim) {
                Ok(fill) => {
                    let surface = first_surface(&fill);
                    assert!(!matches!(surface, b::Surface::Plane { .. }), "a plane would miss the bulge");
                    let (off, tol) = (edges_off_surface(&fill), super::face_tolerance(&body));
                    eprintln!("{spans}-span bump: filled, edges within {off:e} of the face");
                    assert!(off <= tol && to_surface(&surface, peak) <= tol);
                    mesh_is_clean(&fill);
                }
                Err(e) => {
                    eprintln!("{spans}-span bump: {e}");
                    assert!(!must_fill && e.to_string().contains("not supported yet"), "{e}");
                }
            }
        }
    }

    /// A point on each edge that bounds one face of `body` (its free edges).
    fn free_edge_points(body: &Body) -> Vec<Vec3> {
        let r = record(body);
        r.edges
            .iter()
            .filter(|e| e.uses.len() == 1)
            .map(|e| {
                let [t0, t1] = e.interval;
                ExactCurve::read(e.parameters()).unwrap().point(0.5 * (t0 + t1)).unwrap()
            })
            .collect()
    }

    #[test]
    fn a_loop_that_does_not_bound_a_height_field_fills_with_one_face() {
        // Half a round post's side: two straight edges up and two half circles, whose plane
        // stands on the post's axis; the half circles run along its normal at their ends, so no
        // height field over it bounds them (the height-field fill refuses it). The general fill
        // (#759) fills it with one face on its four edges.
        let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let halves = crate::split_by_plane(&post, &Plane::from_normal(Vec3::ZERO, Vec3::X).unwrap()).unwrap();
        let half = halves.into_iter().find(|b| measure(b).unwrap().bbox.min.x > -1e-6).unwrap();
        let at: Vec<Vec3> =
            (-4..=4).map(|k| Vec2::from_angle(k as f64 * 0.35).extend(10.0) * 1.0).map(|p| Vec3::new(p.x * 10.0, p.y * 10.0, 10.0)).collect();
        let side = copy_faces(&half, &at).unwrap();
        let rim = free_edge_points(&side);
        let fill = patch_edges(&side, &rim).unwrap();
        assert_eq!(fill.face_count(), 1, "one face");
        let (off, tol) = (edges_off_surface(&fill), super::face_tolerance(&side));
        assert!(off <= tol, "an edge is {off} off the face (tolerance {tol})");
        // Its area is at least its shadow on the plane x = 0 (the 20 × 20 square the loop bounds
        // there) and, a least-bending fill, no more than the half side it spans. That half side
        // is a half turn of radius 10 and height 20, area π r h = 200π exactly (the test below
        // shows the fill is that half side), so the upper bound is 200π widened by the
        // integrator's relative accuracy, 1e-12; a strict `< 200π` held only on quadrature error.
        let area = measure(&fill).unwrap().area;
        eprintln!("half a post's side: one face of area {area}, its edges within {off:e}");
        assert!(area > 400.0 && area <= std::f64::consts::PI * 10.0 * 20.0 * (1.0 + 1e-12), "{area}");
    }

    /// The fill of the loop above is that half side itself (#15021): its one face lies on the
    /// post's cylinder (axis z through the origin, radius 10), and every edge runs on the plane
    /// x = 0 or on the post's rim circles, on the side x >= 0. A half turn of radius r and
    /// height h has area π r h, so the fill's area is 200π to rounding: the strict `<` above
    /// held only by the Runge-Kutta integrator's quadrature error (1.1e-10 short of 200π).
    #[test]
    fn the_general_fill_of_half_a_post_side_is_that_half_side() {
        let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 20.0).unwrap();
        let halves = crate::split_by_plane(&post, &Plane::from_normal(Vec3::ZERO, Vec3::X).unwrap()).unwrap();
        let half = halves.into_iter().find(|b| measure(b).unwrap().bbox.min.x > -1e-6).unwrap();
        let at: Vec<Vec3> =
            (-4..=4).map(|k| Vec2::from_angle(k as f64 * 0.35).extend(10.0) * 1.0).map(|p| Vec3::new(p.x * 10.0, p.y * 10.0, 10.0)).collect();
        let side = copy_faces(&half, &at).unwrap();
        let fill = patch_edges(&side, &free_edge_points(&side)).unwrap();
        let r = record(&fill);
        assert_eq!(r.faces.len(), 1, "one face");
        let b::Surface::Cylinder { frame, radius } = &r.faces[0].surface else { panic!("not a cylinder: {:?}", r.faces[0].surface) };
        let (x, y, o) = (frame.x_axis, frame.y_axis, frame.origin);
        let axis = [x[1] * y[2] - x[2] * y[1], x[2] * y[0] - x[0] * y[2], x[0] * y[1] - x[1] * y[0]];
        assert!((radius - 10.0).abs() <= 1e-12 * 10.0, "radius {radius}");
        assert!(axis[0].abs() <= 1e-12 && axis[1].abs() <= 1e-12 && (axis[2].abs() - 1.0).abs() <= 1e-12, "axis {axis:?}");
        assert!(o[0].abs() <= 1e-12 && o[1].abs() <= 1e-12, "origin {o:?}");
        for e in &r.edges {
            let c = ExactCurve::read(e.parameters()).unwrap();
            let [t0, t1] = e.interval;
            for k in 0..=24 {
                let p = c.point(t0 + (t1 - t0) * k as f64 / 24.0).unwrap();
                let on_cut = p.x.abs() <= 1e-12;
                let on_rim = (p.z.abs() <= 1e-12 || (p.z - 20.0).abs() <= 1e-12) && ((p.x * p.x + p.y * p.y).sqrt() - 10.0).abs() <= 1e-12;
                assert!(p.x >= -1e-12 && (on_cut || on_rim), "an edge point {p:?} off the half side's rim");
            }
        }
        let area = measure(&fill).unwrap().area;
        let half_side = std::f64::consts::PI * 10.0 * 20.0;
        assert!((area - half_side).abs() <= 1e-12 * half_side, "{area}");
    }

    #[test]
    fn planar_loops_of_intersection_curves_are_one_planar_face() {
        // A round post cut by planes tilted every way, gently to steeply: each rim is an ellipse
        // of intersection curves (split where the post's side has seams) lying on the cutting
        // plane, so the patch is one planar face, and the post closes again.
        for tilt in [Vec3::new(0.0, -0.4, 1.0), Vec3::new(0.7, -0.9, 1.0), Vec3::new(1.3, 0.2, 1.0)] {
            let post = cylinder(Vec3::ZERO, Vec3::Z, 10.0, 30.0).unwrap();
            let n = tilt.normalized().unwrap();
            let plane = Plane::from_normal(Vec3::new(0.0, 0.0, 15.0), n).unwrap();
            let pieces = crate::split_by_plane(&post, &plane).unwrap();
            let solid = pieces.into_iter().find(|b| measure(b).unwrap().bbox.min.z < 0.5).unwrap();
            let height = |x: f64, y: f64| 15.0 - (tilt.x * x + tilt.y * y) / tilt.z;
            let sides: Vec<Vec3> = (0..8).map(|k| Vec2::from_angle(k as f64 * 0.8).extend(0.0) * 10.0 + Vec3::new(0.0, 0.0, 1.0)).collect();
            let open = copy_faces(&solid, &[&[Vec3::ZERO][..], &sides].concat()).unwrap();
            let rim: Vec<Vec3> = (0..12)
                .map(|k| {
                    let a = k as f64 * std::f64::consts::TAU / 12.0 + 0.2;
                    let (x, y) = (10.0 * a.det_cos(), 10.0 * a.det_sin());
                    Vec3::new(x, y, height(x, y))
                })
                .collect();
            let lid = patch_edges(&open, &rim).unwrap();
            assert_eq!(lid.face_count(), 1);
            let edges = lid.edge_count();
            assert!(matches!(first_surface(&lid), b::Surface::Plane { .. }), "tilt {tilt:?}");
            let closed = stitch(&[&open, &lid], 0.0).unwrap();
            assert!(!closed.is_surface());
            let (want, got) = (measure(&solid).unwrap().volume, measure(&closed).unwrap().volume);
            eprintln!("rim cut at {tilt:?}: {edges} intersection curves, planar face, volume {got} against {want}");
            assert!((got - want).abs() < want * 1e-6, "{got} vs {want}");
        }
    }

    /// The face beside an edge projects every station from one kept search grid: the conditions
    /// it reads are those of a grid built afresh for each station, bit for bit (the grid is the
    /// surface's alone). The faces are splines (two cups' rims patched, each lid kept as a sheet
    /// on its own), so their projections do search the grid; the two lids are read in turn, so a
    /// grid shared between faces would project one lid's stations from the other's.
    #[test]
    fn stations_read_from_a_kept_grid_are_those_of_a_fresh_one() {
        let size_of = |b: &Body| b.size().max(solidcraft_geom::LINEAR_TOL);
        let mut lids = Vec::new();
        for (corners, inside) in [(regular(5, 0.3), Vec2::ZERO), (regular(7, 1.1), Vec2::new(1.0, -2.0))] {
            let (_, open, rim) = cup(&corners, inside);
            let lid = patch_edges(&open, &rim).unwrap();
            assert!(matches!(first_surface(&lid), b::Surface::Spline { .. } | b::Surface::RationalSpline { .. }), "{:?}", first_surface(&lid));
            let r = record(&lid);
            let mut kept = Vec::new();
            for e in 0..r.edges.len() {
                assert_eq!(r.edges[e].uses.len(), 1, "the lid on its own: one face beside each edge");
                for forward in [true, false] {
                    kept.push((e, forward, super::Beside::new(&r, e, forward, super::Continuity::G2, size_of(&lid)).unwrap()));
                }
            }
            lids.push((r, size_of(&lid), kept));
        }
        let mut read = 0;
        for k in 0..=16 {
            for (r, size, kept) in &lids {
                for (e, forward, beside) in kept {
                    let [a, z] = r.edges[*e].interval;
                    let t = a + (z - a) * k as f64 / 16.0;
                    let fresh = super::Beside::new(r, *e, *forward, super::Continuity::G2, *size).unwrap();
                    let (got, want) = (beside.across(r, t).unwrap(), fresh.across(r, t).unwrap());
                    assert_eq!(format!("{got:?}"), format!("{want:?}"), "edge {e} forward {forward} at {t}");
                    read += usize::from(got.is_some_and(|x| x.jet.is_some()));
                }
            }
        }
        assert!(read >= (5 + 7) * 2 * 15, "only {read} stations read a jet");
    }

    #[test]
    fn planar_loops_are_still_one_planar_face() {
        let b = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let open = copy_faces(
            &b,
            &[Vec3::new(5.0, 5.0, 0.0), Vec3::new(5.0, 0.0, 5.0), Vec3::new(10.0, 5.0, 5.0), Vec3::new(5.0, 10.0, 5.0), Vec3::new(0.0, 5.0, 5.0)],
        )
        .unwrap();
        let rim = [Vec3::new(5.0, 0.0, 10.0), Vec3::new(10.0, 5.0, 10.0), Vec3::new(5.0, 10.0, 10.0), Vec3::new(0.0, 5.0, 10.0)];
        let lid = patch_edges(&open, &rim).unwrap();
        assert_eq!(lid.face_count(), 1);
        assert!(matches!(first_surface(&lid), b::Surface::Plane { .. }));
        let closed = stitch(&[&open, &lid], 0.0).unwrap();
        assert!((measure(&closed).unwrap().volume - 1000.0).abs() < 1e-9);
    }

    /// Walls that stand on a closed outline of lines through `corners`, `height` tall, and a point on
    /// each of their top edges.
    fn walls_on(corners: &[[f64; 2]], height: f64) -> (Body, Vec<Vec3>) {
        let n = corners.len();
        let at = |k: usize| Vec2::new(corners[k % n][0], corners[k % n][1]);
        let segs: Vec<_> = (0..n).map(|k| solidcore_record::Seg2::Line { a: at(k), b: at(k + 1) }).collect();
        let top = (0..n).map(|k| at(k).lerp(at(k + 1), 0.4).extend(height)).collect();
        (crate::extrude_sheet(&Plane::XY, &[segs], 0.0, height).unwrap(), top)
    }

    /// A flat loop that crosses itself is refused with the place (#46510): a notch deeper than its
    /// plate, whose patch measured 400 mm² of 500, and a bow tie, 300 of 500. The same notch short of
    /// the far side is patched.
    #[test]
    fn a_flat_loop_that_crosses_itself_is_refused_with_the_place() {
        let notched = |tip: f64| walls_on(&[[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [20.0, tip], [0.0, 30.0]], 17.0);
        let refusal = |(sheet, top): (Body, Vec<Vec3>)| match patch_edges(&sheet, &top) {
            Err(crate::KernelError::Invalid(said)) => said,
            other => panic!("not refused: {other:?}"),
        };
        let said = refusal(notched(-10.0));
        assert!(said.contains("crosses itself at [15, 0, 17]") || said.contains("crosses itself at [25, 0, 17]"), "{said}");
        let said = refusal(walls_on(&[[0.0, 0.0], [40.0, 0.0], [10.0, 30.0], [30.0, 30.0]], 17.0));
        assert!(said.contains("crosses itself at [20, 20, 17]"), "{said}");
        let (sheet, top) = notched(5.0);
        let lid = patch_edges(&sheet, &top).unwrap();
        // The rectangle less the notch: 40 x 30 - 40 x 25 / 2.
        assert!((measure(&lid).unwrap().area - 700.0).abs() < 1e-9);
    }

    #[test]
    fn open_partial_or_hostile_picks_are_refused() {
        let (_, open, rim) = cup(&regular(5, 0.3), Vec2::ZERO);
        assert!(patch_edges(&open, &rim[..4]).is_err(), "a loop with a missing edge");
        assert!(patch_edges(&open, &[]).is_err());
        assert!(patch_edges(&open, &[Vec3::new(f64::NAN, 0.0, 0.0)]).is_err());
        assert!(patch_edges(&open, &[Vec3::new(1e300, 0.0, 0.0)]).is_err());
        assert!(patch_edges(&open, &vec![rim[0]; 20_000]).is_err());
    }

    /// A crowned patch: the middle is fuller by `crown` times the loop's size, the loop's own
    /// edges stay exactly where they were (the face still meets them within [`face_tolerance`]),
    /// and a planar loop is the same exact plane whatever the crown.
    #[test]
    fn a_crowned_patch_fills_its_middle_and_keeps_its_edges() {
        let (_, open, rim) = cup(&regular(5, 0.3), Vec2::ZERO);
        let plain = patch_edges(&open, &rim).unwrap();
        let same = patch_edges_crowned(&open, &rim, 0.0).unwrap();
        // Crown 0 is the plain patch: the same surface, to the last bit.
        assert_eq!(measure(&plain).unwrap().area, measure(&same).unwrap().area, "crown 0 is patch_edges");
        for crown in [0.25, -0.25] {
            let full = patch_edges_crowned(&open, &rim, crown).unwrap();
            assert_eq!(full.face_count(), 1, "one face");
            assert!(!matches!(first_surface(&full), b::Surface::Plane { .. }));
            assert!(own_edges(&full, &open), "an edge that is not the body's");
            // The loop's edges are within the fill's tolerance of the face, as for the plain fill.
            let off = edges_off_surface(&full);
            assert!(off <= super::face_tolerance(&open), "an edge is {off} off the crowned face");
            mesh_is_clean(&full);
            // The middle of the fill's box moved by crown × its diagonal (the bump is 1 there).
            let (ra, rb) = (record(&plain), record(&full));
            let (a, b) = (ExactSurface::new(ra.faces[0].parameters()).unwrap(), ExactSurface::new(rb.faces[0].parameters()).unwrap());
            // The height field's box is its surface's whole domain (the loop's box and 1% more
            // each way, where the bubble is nought), not the face's: SMLib holds a face's domain
            // as its loop's extent, 2% less across.
            let (b::Surface::Spline { u_knots, v_knots, .. } | b::Surface::RationalSpline { u_knots, v_knots, .. }) = ra.faces[0].parameters() else {
                panic!("a height field is a spline")
            };
            let ends = |k: &[f64]| [k[0], k[k.len() - 1]];
            let ([bu0, bu1], [bv0, bv1]) = (ends(u_knots), ends(v_knots));
            let (uc, vc) = ((bu0 + bu1) / 2.0, (bv0 + bv1) / 2.0);
            let size = (bu1 - bu0).det_hypot(bv1 - bv0);
            let bump = a.point([uc, vc]).unwrap().dist(b.point([uc, vc]).unwrap());
            let want = (crown * size).abs();
            eprintln!("crown {crown}: the middle moved {bump:.6}, wanted {want:.6}");
            assert!((bump - want).abs() < 1e-6 * size, "middle {bump} against {want}");
        }
        // A planar loop: the exact plane, crowned or not (the crown has no middle to fill).
        let boxed = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let open = copy_faces(
            &boxed,
            &[Vec3::new(5.0, 5.0, 0.0), Vec3::new(5.0, 0.0, 5.0), Vec3::new(10.0, 5.0, 5.0), Vec3::new(5.0, 10.0, 5.0), Vec3::new(0.0, 5.0, 5.0)],
        )
        .unwrap();
        let rim = [Vec3::new(5.0, 0.0, 10.0), Vec3::new(10.0, 5.0, 10.0), Vec3::new(5.0, 10.0, 10.0), Vec3::new(0.0, 5.0, 10.0)];
        let lid = patch_edges_crowned(&open, &rim, 1.0).unwrap();
        assert!(matches!(first_surface(&lid), b::Surface::Plane { .. }), "a planar loop is a plane");
        // Hostile crowns are refused before anything is built.
        for crown in [f64::NAN, f64::INFINITY, 3.01, -0.91, 1e300] {
            let e = patch_edges_crowned(&open, &rim, crown).unwrap_err();
            assert!(e.to_string().contains("crown must be between -0.9 and 3"), "crown {crown}: {e}");
        }
    }

    /// The flat patch of the loop of sketch lines through `corners` on the XY plane, as a
    /// Boundary Surface through three or four sketch curves makes it: four sides the Coons patch
    /// of opposite pairs, three with the side opposite the first collapsed to the last corner.
    fn flat_loop(corners: &[[f64; 2]]) -> Body {
        let n = corners.len();
        let at = |k: usize| Vec2::new(corners[k % n][0], corners[k % n][1]);
        flat_sheet(&(0..n).map(|k| solidcore_record::Seg2::Line { a: at(k), b: at(k + 1) }).collect::<Vec<_>>())
    }

    /// [`flat_loop`] of the sketch segments `sides` in loop order (three or four).
    fn flat_sheet(sides: &[solidcore_record::Seg2]) -> Body {
        let side = |k: usize| crate::BoundaryCurve {
            label: format!("side {k}"),
            source: crate::CurveSource::Sketch { plane: Plane::XY, segs: vec![sides[k]] },
            continuity: super::Continuity::G0,
            strength: 1.0,
        };
        let made = if sides.len() == 4 {
            crate::boundary_surface(&[side(0), side(2)], &[side(1), side(3)])
        } else {
            let apex = crate::BoundaryCurve {
                label: "apex".into(),
                source: crate::CurveSource::Point(sides[2].start().extend(0.0)),
                continuity: super::Continuity::G0,
                strength: 1.0,
            };
            crate::boundary_surface(&[side(0), apex], &[side(1), side(2)])
        };
        let flat = made.unwrap();
        assert_eq!(flat.face_count(), 1);
        flat
    }

    /// The z part of the sheet's one face's normal (its shell's side of it) at the middle of the
    /// face's domain: a flat or height-field face's normal is ±z everywhere.
    fn facing_z(sheet: &Body) -> f64 {
        let r = record(sheet);
        let face = &r.faces[0];
        let [[u0, u1], [v0, v1]] = face.domain;
        let (_, su, sv) = ExactSurface::new(face.parameters()).unwrap().derivs((u0 + u1) / 2.0, (v0 + v1) / 2.0).unwrap();
        let forward = r
            .shells
            .iter()
            .find_map(|s| match s {
                b::Shell::Faces { faces, .. } => faces.iter().find(|o| o.face == 0).map(|o| o.forward),
                _ => None,
            })
            .unwrap();
        su.cross(sv).z * if forward { 1.0 } else { -1.0 }
    }

    /// The crowned sheet's point farthest from z = 0, looked for over the middle two fifths of its
    /// surface's box each way (where the crest of every loop here is; past the loop the surface
    /// goes on as it likes): a 21 × 21 lattice, narrowed about its best point.
    fn crest(sheet: &Body) -> Vec3 {
        let r = record(sheet);
        let (b::Surface::Spline { u_knots, v_knots, .. } | b::Surface::RationalSpline { u_knots, v_knots, .. }) = r.faces[0].parameters() else {
            panic!("a height field is a spline")
        };
        let surface = ExactSurface::new(r.faces[0].parameters()).unwrap();
        let middle = |k: &[f64]| (0.5 * (k[0] + k[k.len() - 1]), 0.2 * (k[k.len() - 1] - k[0]));
        let ((mut u, mut du), (mut v, mut dv)) = (middle(u_knots), middle(v_knots));
        let mut best = surface.point([u, v]).unwrap();
        for _ in 0..14 {
            let (u0, v0) = (u, v);
            for i in -10..=10 {
                for j in -10..=10 {
                    let at = [u0 + du * f64::from(i) / 10.0, v0 + dv * f64::from(j) / 10.0];
                    let p = surface.point(at).unwrap();
                    if p.z.abs() > best.z.abs() {
                        (best, u, v) = (p, at[0], at[1]);
                    }
                }
            }
            (du, dv) = (0.2 * du, 0.2 * dv);
        }
        best
    }

    /// A crowned loop sheet (Boundary Surface through three or four curves, #34060) is a
    /// dome on the flat patch's own edges. The 20 × 20 square's stands on z = 0 (the loop's
    /// plane, normal +z: its largest component positive), its centre the mean of its samples,
    /// (10, 10) by the square's symmetry, and its first axis towards the corner (20, 20) (the four
    /// corners are the farthest fitted points; they tie and the largest coordinates win). Its box
    /// is the square seen along its diagonals, 20√2 each way, and 1% more on each side: 20√2 ·
    /// 1.02. The loop's size is that box's diagonal, 20√2 · 1.02 · √2 = 40.8. The dome's highest
    /// point is over the square's centre (10, 10), by symmetry, at z = crown × 40.8: 20.4 for crown
    /// 0.5 and -20.4 for -0.5. The edges are the flat patch's own and lie on the face; crown 0 is
    /// the flat patch itself.
    ///
    /// The equilateral triangle of side 20 (three curves): its centre is its centroid (its
    /// samples have its threefold symmetry), its first axis towards the corner (20, 0) (the corners
    /// tie; the largest x wins). Seen that way it spans R/2 behind the centre to R ahead, R = 20/√3
    /// its corners' distance, so 1.5 R = 10√3 along and 20 across; with 1% on each side its size is
    /// 1.02 · √(300 + 400) = 10.2 √7. The dome's highest point is over the centroid (10, 10/√3),
    /// again by symmetry, crown × that high.
    #[test]
    fn a_crowned_loop_sheet_raises_its_middle_and_keeps_its_edges() {
        let square = flat_loop(&[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]);
        let same = super::crown_loop_sheet(&square, 0.0, &[]).unwrap();
        assert_eq!(measure(&same).unwrap().area, measure(&square).unwrap().area, "crown 0 is the flat patch");
        assert!((measure(&square).unwrap().area - 400.0).abs() < 1e-9);
        for crown in [0.5, -0.5] {
            let full = super::crown_loop_sheet(&square, crown, &[]).unwrap();
            assert_eq!(full.face_count(), 1, "one face");
            assert_eq!(full.edge_count(), square.edge_count(), "the flat patch's edges, no more");
            assert!(own_edges(&full, &square), "an edge that is not the flat patch's");
            let off = edges_off_surface(&full);
            assert!(off <= super::face_tolerance(&square), "an edge is {off} off the crowned face");
            mesh_is_clean(&full);
            let top = crest(&full);
            assert!((top.z - crown * 40.8).abs() < 1e-9 * 40.8, "crown {crown}: the crest is at {top}");
            assert!(top.dist(Vec3::new(10.0, 10.0, top.z)) < 1e-2, "crown {crown}: the crest is at {top}");
            assert!(measure(&full).unwrap().area > 400.0, "crown {crown}: a raised patch is larger than its plan");
        }
        let side = 20.0f64;
        let triangle = flat_loop(&[[0.0, 0.0], [side, 0.0], [side / 2.0, side / 2.0 * 3.0f64.sqrt()]]);
        let crown = 0.5;
        let full = super::crown_loop_sheet(&triangle, crown, &[]).unwrap();
        assert!(own_edges(&full, &triangle), "an edge that is not the flat patch's");
        assert!(edges_off_surface(&full) <= super::face_tolerance(&triangle));
        let top = crest(&full);
        let want = crown * 10.2 * 7.0f64.sqrt();
        assert!((top.z - want).abs() < 1e-9 * want, "the crest is at {top}, wanted {want} high");
        assert!(top.dist(Vec3::new(10.0, 10.0 / 3.0f64.sqrt(), top.z)) < 1e-2, "the crest is at {top}");
        // The corner (2, 2) points inward between arms 2 wide and 40 long, too narrow for any dome's
        // grid: the crown says so, where a loop with no such corner takes the bump.
        let slit = flat_loop(&[[0.0, 0.0], [40.0, 0.0], [2.0, 2.0], [0.0, 40.0]]);
        let e = super::crown_loop_sheet(&slit, 0.25, &[]).unwrap_err();
        assert!(e.to_string().contains("a smooth crown on this loop"), "{e}");
        // Hostile crowns are refused before anything is built.
        for crown in [f64::NAN, f64::INFINITY, 3.01, -0.91, 1e300] {
            let e = super::crown_loop_sheet(&square, crown, &[]).unwrap_err();
            assert!(e.to_string().contains("crown must be between -0.9 and 3"), "crown {crown}: {e}");
        }
    }

    /// A crowned loop sheet faces the way its flat sheet did, whichever way the loop runs: the
    /// square listed counter-clockwise and clockwise seen from +z gives flat faces facing
    /// opposite ways, and each crowned face faces as its flat one, while the bump goes up the
    /// loop's normal (+z, its largest component positive) either way: the crest to
    /// z = 0.5 × 40.8 = 20.4, as in `a_crowned_loop_sheet_raises_its_middle_and_keeps_its_edges`.
    #[test]
    fn a_crowned_loop_sheet_faces_as_its_flat_sheet() {
        let ccw = flat_loop(&[[0.0, 0.0], [20.0, 0.0], [20.0, 20.0], [0.0, 20.0]]);
        let cw = flat_loop(&[[0.0, 0.0], [0.0, 20.0], [20.0, 20.0], [20.0, 0.0]]);
        let mut seen = Vec::new();
        for flat in [&ccw, &cw] {
            let full = super::crown_loop_sheet(flat, 0.5, &[]).unwrap();
            let (was, is) = (facing_z(flat), facing_z(&full));
            assert!(was.abs() > 1e-9 && is.abs() > 1e-9 && was.signum() == is.signum(), "the flat face faced {was}, the crowned {is}");
            assert!(own_edges(&full, flat));
            let top = crest(&full);
            assert!((top.z - 20.4).abs() < 1e-9 * 40.8, "the crest is at {top}");
            seen.push(was.signum());
        }
        assert_ne!(seen[0], seen[1], "the two loops make flat faces facing opposite ways");
    }

    /// A narrow loop with an inward corner that the dome just missed from some of the sides it can be
    /// drawn from (#38273): the crown is made whichever side is drawn first and whichever way the
    /// loop runs, and is the same (#44258; it was up to 1% apart). The crowned face is larger than the
    /// loop's plan (the shoelace formula), bounded by the flat face's own edges, and faces as the
    /// flat one.
    #[test]
    fn a_crowned_loop_with_an_inward_corner_is_made_from_any_start() {
        let corners = [[-39.2359, 10.1738], [-25.7733, -18.5895], [-30.8206, -20.0581], [-5.7546, -48.1091]];
        let next = corners.iter().cycle().skip(1);
        let plan = corners.iter().zip(next).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum::<f64>().abs() / 2.0;
        // The straight edges by their ends: these corners are not round numbers, so a line's own
        // numbers differ in their last bits.
        let ends = |body: &Body| {
            let edge = |e: &b::Edge| e.interval.map(|t| ExactCurve::read(e.parameters()).unwrap().point(t).unwrap());
            record(body).edges.iter().map(edge).collect::<Vec<[Vec3; 2]>>()
        };
        let mut areas = Vec::new();
        for start in 0..4 {
            for back in [false, true] {
                let mut p = corners;
                p.rotate_left(start);
                if back {
                    p.reverse();
                }
                let flat = flat_loop(&p);
                assert!((measure(&flat).unwrap().area - plan).abs() < 1e-6 * plan, "start {start}, back {back}: the flat face");
                let full = super::crown_loop_sheet(&flat, -0.1, &[]).unwrap_or_else(|e| panic!("start {start}, back {back}: {e}"));
                let (was, is) = (ends(&flat), ends(&full));
                let kept = is.iter().all(|e| was.iter().any(|w| w[0].dist(e[0]) < 1e-9 && w[1].dist(e[1]) < 1e-9));
                assert!(is.len() == 4 && was.len() == 4 && kept, "start {start}, back {back}: {is:?} on {was:?}");
                assert!(edges_off_surface(&full) <= super::face_tolerance(&flat), "start {start}, back {back}");
                assert_eq!(facing_z(&flat).signum(), facing_z(&full).signum(), "start {start}, back {back}: the side it faces");
                areas.push(measure(&full).unwrap().area);
            }
        }
        let (least, most) = areas.iter().fold((f64::INFINITY, 0.0f64), |(l, m), a| (l.min(*a), m.max(*a)));
        assert!(least > plan && most < (1.0 + 1e-6) * least, "over a plan of {plan}: {areas:?}");
    }

    /// Four quarter arcs of radius 50 meeting tangent (#37200): the crowned sheet is the surface of
    /// revolution H·(1 − r²/50²)², H = 0.12 · 1.02 · 100√2 (the circle's box is 100 each way), and
    /// H·(1 − r²/50²)³ where a side asks for its curvature too; it had ripples of a fifth of H
    /// round it.
    #[test]
    fn a_crowned_circle_of_arcs_is_a_surface_of_revolution() {
        use super::Continuity;
        use std::f64::consts::FRAC_PI_2;
        let arc =
            |k: u32| solidcore_record::Seg2::Arc { center: Vec2::new(0.0, 0.0), radius: 50.0, start: f64::from(k) * FRAC_PI_2, sweep: FRAC_PI_2 };
        let flat = flat_sheet(&[arc(0), arc(1), arc(2), arc(3)]);
        let h = 0.12 * 1.02 * 100.0 * 2.0f64.sqrt();
        for (orders, power, close) in
            [(vec![Continuity::G1; 4], 2, 1e-4), (vec![Continuity::G1, Continuity::G2, Continuity::G0, Continuity::G1], 3, 1e-3)]
        {
            let full = super::crown_loop_sheet(&flat, 0.12, &orders).unwrap();
            assert!(own_edges(&full, &flat) && edges_off_surface(&full) <= super::face_tolerance(&flat));
            mesh_is_clean(&full);
            let r = record(&full);
            let surface = ExactSurface::new(r.faces[0].parameters()).unwrap();
            let [[u0, u1], [v0, v1]] = r.faces[0].domain;
            let mut seen = 0;
            for i in 0..=40 {
                for j in 0..=40 {
                    let p = surface.point([u0 + (u1 - u0) * f64::from(i) / 40.0, v0 + (v1 - v0) * f64::from(j) / 40.0]).unwrap();
                    let inside = 1.0 - (p.x * p.x + p.y * p.y) / 2500.0;
                    if inside > 0.0 {
                        let want = h * (0..power).map(|_| inside).product::<f64>();
                        assert!((p.z - want).abs() < close * h, "{p} should be {want} high");
                        seen += 1;
                    }
                }
            }
            assert!(seen > 1000, "{seen} points inside the circle");
        }
    }

    /// A loop with an arc side: the 20 × 20 square's top side bowed out to the arc about (10, 10)
    /// through its top corners (radius 10√2, from 45° to 135°, meeting the sides at 45°: no
    /// tangent corner, so the flat sheet is the Coons patch, its top edge a B-spline fitted to the
    /// arc and carrying its proved distance as tolerance). Crowned, the face keeps that edge and
    /// every edge is at least as loose as the flat sheet's: a body built on the arc is still sewn
    /// to it. The D of a 20 × 10 rectangle capped by a half circle about (10, 10) meets its sides
    /// tangent there, so its flat sheet is the exact plane on the circle's own edge; the crown
    /// takes the circle's NURBS form for its pcurve and keeps that edge too. Both loops are
    /// symmetric about x = 10, so their crests are over it, and their boxes, seen from any side,
    /// have a diagonal between the loop's diameter d and √2 d: with the box's 2%, the crest is
    /// between 0.25 · 1.02 d and √2 times that. The bowed square's d is from a lower corner to the
    /// arc along its radius: √200 + √200 = 20√2; the D's is from a lower corner to the arc through
    /// its centre: √(10² + 10²) + 10.
    #[test]
    fn a_crowned_loop_sheet_with_an_arc_side_keeps_its_edge_and_tolerance() {
        use solidcore_record::Seg2;
        let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
        let quarter = std::f64::consts::FRAC_PI_4;
        let bowed = flat_sheet(&[
            line([0.0, 0.0], [20.0, 0.0]),
            line([20.0, 0.0], [20.0, 20.0]),
            Seg2::Arc { center: Vec2::new(10.0, 10.0), radius: 200.0f64.sqrt(), start: quarter, sweep: 2.0 * quarter },
            line([0.0, 20.0], [0.0, 0.0]),
        ]);
        let d = flat_sheet(&[
            line([0.0, 0.0], [20.0, 0.0]),
            line([20.0, 0.0], [20.0, 10.0]),
            Seg2::Arc { center: Vec2::new(10.0, 10.0), radius: 10.0, start: 0.0, sweep: std::f64::consts::PI },
            line([0.0, 10.0], [0.0, 0.0]),
        ]);
        for (flat, across) in [(&bowed, 800.0f64.sqrt()), (&d, 200.0f64.sqrt() + 10.0)] {
            let full = super::crown_loop_sheet(flat, 0.25, &[]).unwrap();
            assert!(own_edges(&full, flat), "an edge that is not the flat sheet's");
            // Each edge as loose as the flat sheet's edge it is (its history's origin), and each
            // of its ends as loose as that edge and its ends.
            let (made, source) = (record(&full), record(flat));
            let history = full.history().expect("the crowned sheet's history");
            assert_eq!(history.edges.len(), made.edges.len());
            for (e, prov) in made.edges.iter().zip(&history.edges) {
                let [EdgeOrigin::Edge { operand: 0, edge }] = prov.origins.as_slice() else { panic!("an edge that is not one of the flat sheet's") };
                let src = &source.edges[*edge];
                assert!(e.tolerance >= src.tolerance, "edge {edge} holds {} where the flat one held {}", e.tolerance, src.tolerance);
                let ends = src.vertices.iter().map(|v| source.vertices[*v as usize].tolerance).fold(src.tolerance, f64::max);
                for v in e.vertices {
                    let t = made.vertices[v as usize].tolerance;
                    assert!(t >= ends, "an end of edge {edge} holds {t} where the flat edge and its ends held {ends}");
                }
            }
            let (top, least) = (crest(&full), 0.25 * 1.02 * across);
            assert!((top.x - 10.0).abs() < 1e-2, "the crest is at {top}");
            assert!(
                top.z > 0.999 * least && top.z < 1.001 * 2.0f64.sqrt() * least,
                "the crest is {} high, wanted {least} or up to √2 times it",
                top.z
            );
        }
    }

    /// A loop across two surfaces follows its edges as far as a loop on one surface does. Two
    /// L-shaped walls 5 high whose top edges close the square 0..10 × 0..10 at z = 5; each wall's
    /// corners span 10 × 10 × 5, so its size is 15 and a pick finds an edge within 0.05 × 15 =
    /// 0.75 of it. The picks are the middles of the top edges moved 0.3 into the square, as they
    /// would be had a feature before the patch built the walls 0.3 further out since the design
    /// was saved: the walls are sewn for the fill and the patch is the square's plane, of area
    /// 10 × 10 = 100, on the four top edges. A pick 1 from the nearest edge is past the reach of
    /// every wall and is refused by name, as on one surface.
    #[test]
    fn a_loop_across_two_surfaces_follows_edges_that_moved_within_the_picks_reach() {
        let line = |a: [f64; 2], b: [f64; 2]| solidcore_record::Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
        let wall = |corners: [[f64; 2]; 3]| {
            let chain = vec![line(corners[0], corners[1]), line(corners[1], corners[2])];
            crate::extrude_sheet(&Plane::XY, &[chain], 0.0, 5.0).unwrap()
        };
        let (first, second) = (wall([[0.0, 0.0], [10.0, 0.0], [10.0, 10.0]]), wall([[10.0, 10.0], [0.0, 10.0], [0.0, 0.0]]));
        assert!((first.size() - 15.0).abs() < 1e-12 && (second.size() - 15.0).abs() < 1e-12, "{} {}", first.size(), second.size());
        let spec = super::PatchSpec::default();
        let square = |lid: &Body| {
            assert!(lid.is_surface());
            assert_eq!(lid.face_count(), 1, "one face");
            assert!(matches!(first_surface(lid), b::Surface::Plane { .. }), "the square's plane");
            assert_eq!(record(lid).edges.len(), 4, "the four top edges");
            let area = measure(lid).unwrap().area;
            assert!((area - 100.0).abs() < 1e-9, "the square's area: {area}");
        };
        let moved = [Vec3::new(5.0, 0.3, 5.0), Vec3::new(9.7, 5.0, 5.0), Vec3::new(5.0, 9.7, 5.0), Vec3::new(0.3, 5.0, 5.0)];
        square(&super::patch_edges_across(&[&first, &second], &moved, &spec).unwrap().0);
        // The same loop asked of the other wall first, and picked on the edges themselves.
        square(&super::patch_edges_across(&[&second, &first], &moved, &spec).unwrap().0);
        let on = [Vec3::new(5.0, 0.0, 5.0), Vec3::new(10.0, 5.0, 5.0), Vec3::new(5.0, 10.0, 5.0), Vec3::new(0.0, 5.0, 5.0)];
        square(&super::patch_edges_across(&[&first, &second], &on, &spec).unwrap().0);
        // Past the reach of both walls: no edge there.
        let far = [Vec3::new(5.0, 1.0, 5.0), moved[1], moved[2], moved[3]];
        let e = super::patch_edges_across(&[&first, &second], &far, &spec).unwrap_err();
        assert!(e.to_string().contains("no edge at [5, 1, 5]"), "{e}");
    }

    /// Walls hanging 10 below a closed loop of `n` cubic arcs: the region between `n` circles of
    /// radius 10 whose centres are a regular `n`-gon and which each touch the next, bounded by the
    /// arc of each circle that faces the middle. The loop's corners are the cusps where two
    /// circles touch, at 10·cot(π/n) from the middle on the angles 2πk/n ((±10, 0) and (0, ±10) for
    /// four): there two arcs meet tangent to each other and the loop turns back. Each arc is the
    /// cubic Bézier of its circular arc (sweep φ = π − 2π/n, handles 4/3·tan(φ/4)·10 long along its
    /// end tangents), so the two handles at a cusp are one point. Every control point is lifted to
    /// the saddle `z = lift·(x² − y²)`, so two arcs meeting at a cusp still share their tangent
    /// there. Returns the walls, a point on each arc and the cusps.
    fn cusp_loop(n: usize, lift: f64) -> (Body, Vec<Vec3>, Vec<Vec3>) {
        use std::f64::consts::PI;
        let r = 10.0;
        let step = 2.0 * PI / n as f64;
        let sweep = PI - step;
        let handle = 4.0 / 3.0 * (sweep / 4.0).det_tan() * r;
        let lifted = |p: Vec2| [p.x, p.y, lift * (p.x * p.x - p.y * p.y)];
        let tangent = |a: f64| Vec2::new(-a.det_sin(), a.det_cos());
        // Circle j touches the next at the cusps on the angles j·step and (j + 1)·step; its arc
        // runs from the second to the first, so the loop takes the circles from the last down.
        let arcs: Vec<(Vec3, b::Curve)> = (0..n)
            .rev()
            .map(|j| {
                let middle = (j as f64 + 0.5) * step;
                let centre = Vec2::from_angle(middle) * (r / (PI / n as f64).det_sin());
                let (from, to) = (middle + PI - sweep / 2.0, middle + PI + sweep / 2.0);
                let (p0, p3) = (centre + Vec2::from_angle(from) * r, centre + Vec2::from_angle(to) * r);
                let points = [p0, p0 + tangent(from) * handle, p3 - tangent(to) * handle, p3].map(lifted).to_vec();
                (v3(lifted(p0)), b::Curve::Spline { knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0], points })
            })
            .collect();
        let corners: Vec<Vec3> = arcs.iter().map(|a| a.0).collect();
        let top: Vec<b::Curve> = arcs.into_iter().map(|a| a.1).collect();
        let rim = top.iter().map(|c| ExactCurve::read(c).unwrap().point(0.5).unwrap()).collect();
        (walls(&corners, &top, Vec3::new(0.0, 0.0, -10.0)), rim, corners)
    }

    /// A square loop with a bump 10 wide in one side, 0.5 up and 0.1 out, and a far corner 40 up: the
    /// patches about a centre fold on every space, so the patch is one face and says how far it runs
    /// out. Cancelled while the patches are tried, by the watch or by the stop token, it is a
    /// cancel: not the one face, and not the patches' refusal.
    #[test]
    fn a_patch_cancelled_while_its_patches_are_tried_is_a_cancel() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        struct CancelAt(AtomicUsize, usize);
        impl crate::watch::Watch for CancelAt {
            fn cancelled(&self) -> bool {
                self.0.fetch_add(1, Ordering::Relaxed) >= self.1
            }
            fn progress(&self, _: &'static str, _: usize, _: usize) {}
        }

        let corners = [
            [-100.0, -100.0, 0.0],
            [-5.0, -100.0, 0.0],
            [0.0, -100.1, 0.5],
            [5.0, -100.0, 0.0],
            [100.0, -100.0, 0.0],
            [100.0, 100.0, 40.0],
            [-100.0, 100.0, 0.0],
        ];
        let next = |k: usize| corners[(k + 1) % corners.len()];
        let top: Vec<b::Curve> = corners.iter().enumerate().map(|(k, p)| b::Curve::Line { start: *p, end: next(k) }).collect();
        let body = walls(&corners.map(v3), &top, Vec3::new(0.0, 0.0, -2000.0));
        let rim: Vec<Vec3> = corners.iter().enumerate().map(|(k, p)| (v3(*p) + v3(next(k))) * 0.5).collect();
        let patch = || super::patch_edges_report(&body, &rim, &super::PatchSpec::default());

        let (whole, report) = patch().unwrap();
        assert!(whole.face_count() == 1 && matches!(report.past, super::PastHeights::Past(_)), "{} faces, {report:?}", whole.face_count());
        for limit in [0, 1, 4] {
            let made = crate::watch::watching(Arc::new(CancelAt(AtomicUsize::new(0), limit)), patch);
            assert!(matches!(made, Err(crate::KernelError::Stopped(_))), "at check {limit}: {:?}", made.map(|(b, _)| b.face_count()));
        }
        let stop = solidcraft_smlib::stop::Stop::new();
        stop.stop();
        let made = stop.within(patch);
        assert!(matches!(made, Err(crate::KernelError::Stopped(_))), "{:?}", made.map(|(b, _)| b.face_count()));
    }

    /// The point a patch refusal names: the three numbers in the brackets after "corner at".
    fn corner_named(m: &str) -> Vec3 {
        let at = m.split("corner at (").nth(1).and_then(|rest| rest.split(')').next()).expect("a corner named");
        let xyz: Vec<f64> = at.split(", ").map(|x| x.parse().unwrap()).collect();
        Vec3::new(xyz[0], xyz[1], xyz[2])
    }

    /// A loop whose edges meet tangent to each other and turn back (cusps) and that lies in no
    /// plane (#27709): every four-sided patch on it has its u and v directions parallel at those
    /// corners, which the kernel's check refuses (`SmSurface::Test #1 Bad Surf FlatCorner`), so
    /// the patch failed only at the next Stitch. It is refused when it is built, naming a cusp (to
    /// the thousandth in each coordinate), both as a plain patch and through a point, for four
    /// cusps (one patch) and five (five patches about a centre). The same loops in the plane
    /// z = 0 are still that plane, one face on the loop's own edges, which stitches to the walls.
    #[test]
    fn a_loop_out_of_plane_whose_edges_meet_tangent_is_refused_at_a_corner() {
        let through_middle = super::PatchSpec { points: vec![Vec3::ZERO], ..super::PatchSpec::default() };
        for n in [4, 5] {
            let (walls, rim, cusps) = cusp_loop(n, 0.02);
            for (name, made) in [("plain", patch_edges(&walls, &rim)), ("through a point", super::patch_edges_with(&walls, &rim, &through_middle))] {
                let e = made.unwrap_err();
                let m = e.to_string();
                assert!(matches!(e, crate::KernelError::Invalid(_)), "{n} cusps, {name}: {e:?}");
                assert!(m.contains("run parallel at its corner at") && m.contains("meet tangent to each other"), "{n} cusps, {name}: {m}");
                let named = corner_named(&m);
                assert!(cusps.iter().any(|c| c.dist(named) <= 1e-3), "{n} cusps, {name}: the corner named is a cusp: {m}");
            }
            let (walls, rim, _) = cusp_loop(n, 0.0);
            let lid = patch_edges(&walls, &rim).unwrap();
            assert!(matches!(first_surface(&lid), b::Surface::Plane { .. }), "{n} cusps: the loop's plane");
            assert_eq!((lid.face_count(), lid.edge_count()), (1, n), "{n} cusps: one face on the loop's edges");
            assert!(own_edges(&lid, &walls), "{n} cusps: the walls' own edges");
            assert!(stitch(&[&walls, &lid], 0.0).is_ok(), "{n} cusps: the plane stitches to the walls");
        }
    }
}

#[cfg(test)]
#[path = "fill_general_tests.rs"]
mod general_tests;
