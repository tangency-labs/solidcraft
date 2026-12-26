//! The edges a copied blend takes ([`blend_edges_along`]): beside each point sought, the edge that
//! runs as the copied one does, told by how an edge runs beside a point ([`edge_beside`]).

use scx_algo::geom::datum;
use scx_num::tol::MODEL_SIZE_ESTIMATE;
use scx_num::units::Length;
use solidcraft_geom::measure::distance_to_line;
use solidcraft_geom::prelude::*;
use solidcraft_math::vector::{directions_aligned, distance_along};
use solidcraft_values::Vec3;

use super::{Faces, blend_edges, chain_of, of_point, of_scx, smooth_join, to_point, to_scx};
use crate::body::Body;
use crate::{KernelError, Result};

/// How an edge runs beside a point ([`edge_beside`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeBeside {
    /// The unit direction the edge runs in where it is nearest the point, either way along it.
    pub direction: Vec3,
    /// How far the point is from the edge's line or circle, continued past the edge's ends; from
    /// the edge itself for any other curve.
    pub across: f64,
    /// How far past the edge's end the point lies along that line or circle: 0 beside the edge,
    /// and for any other curve.
    pub past: f64,
    /// How far the point is from the farther end of the edge; `None` for a closed edge.
    pub to_end: Option<f64>,
    /// The outward normals of the edge's two faces where it is nearest the point. `None` for an edge
    /// of one face, or where a face has no normal.
    pub normals: Option<[Vec3; 2]>,
}

/// An edge to blend, by the edge it is a copy of ([`blend_edges_along`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EdgeSought {
    /// Where the middle of the copied edge is.
    pub at: Vec3,
    /// How the copied edge runs there, moved with it; `None` where that is not known.
    pub along: Option<EdgeBeside>,
}

fn xyz(p: Vec3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// How edge `edge` of `body` (its index in the body's edge order) runs beside `at`
/// (`scx_bodyq::edge_beside`). `None` for an edge that is not there, one with no direction there, and
/// on a circle's axis.
///
/// # Errors
///
/// Where `at` is not finite, or the edge cannot be measured.
pub fn edge_beside(body: &Body, edge: usize, at: Vec3) -> Result<Option<EdgeBeside>> {
    if !at.is_finite() {
        return Err(KernelError::Invalid("the point must be finite".into()));
    }
    if body.is_mesh() {
        return Ok(None);
    }
    let Ok(id) = body.edge_id(edge) else { return Ok(None) };
    let brep = body.scx()?;
    if !brep.edge(id).is_some_and(|e| matches!(e.shape(), scx_brep::EdgeShape::Curve { .. })) {
        return Ok(None);
    }
    let found = crate::scx::with_cx(|cx| {
        let mut budget = cx.budget();
        scx_bodyq::edge_beside(brep, id, to_point(at), &mut budget, cx.stop)
    })
    .map_err(|e| match e {
        scx_bodyq::BodyqError::Cancelled => crate::watch::cancelled_error("blend"),
        e => KernelError::Failed(format!("edge beside a point: {e}")),
    })?;
    found
        .map(|b| {
            let normals = edge_normals(body, edge, at)?.map(|n| n.map(|(_, normal)| normal));
            Ok(EdgeBeside { direction: of_scx(*b.direction), across: b.across.mm(), past: b.past.mm(), to_end: b.to_end.map(Length::mm), normals })
        })
        .transpose()
}

/// The two faces of edge `edge`, each with its outward normal where the edge is nearest `at`; `None`
/// for an edge of one face, and where a face has no normal.
fn edge_normals(body: &Body, edge: usize, at: Vec3) -> Result<Option<[(usize, Vec3); 2]>> {
    let Some(on) = crate::curvature_comb::edge_closest_point(body, edge, at)? else { return Ok(None) };
    let faces = body.topology().edge_faces(edge);
    let &[f, g] = faces.as_slice() else { return Ok(None) };
    let normal = |face: usize| body.face_normal_at(face, on).ok().flatten();
    Ok(normal(f).zip(normal(g)).filter(|_| f != g).map(|(a, b)| [(f, a), (g, b)]))
}

/// The points of edge `edge` a quarter, half and three quarters of the way through its parameter
/// interval, on its curve; `None` for an edge with no curve.
fn edge_quarters(rec: &Faces, edge: usize) -> Option<[Vec3; 3]> {
    let (curve, [lo, hi]) = rec.curve(edge)?;
    let points = [0.25, 0.5, 0.75].map(|part| of_point(curve.point(lo + part * (hi - lo))));
    points.iter().all(|p| p.is_finite()).then_some(points)
}

/// The edges within a blend's pick reach of a point: the ones a blend takes, and the ones it passes
/// over.
#[derive(Clone, Debug, Default)]
struct EdgesNear {
    /// The edges with a corner to blend.
    sharp: Vec<usize>,
    /// The seams and smooth joins.
    hidden: Vec<usize>,
}

/// The edges that lie within a pick's reach of each of `points`, measured on their curves. A line
/// Split Face made is sharp, as a pick takes it.
fn edges_near(body: &Body, rec: &Faces, points: &[Vec3]) -> Result<Vec<EdgesNear>> {
    let reach = crate::scx::ops::blend::pick_reach(body);
    let keep = body.split_keep();
    let mut hidden: Vec<Option<bool>> = vec![None; rec.edge_count()];
    let mut out = Vec::with_capacity(points.len());
    for p in points {
        let mut found = EdgesNear::default();
        for (e, known) in hidden.iter_mut().enumerate() {
            let Some(id) = rec.edge_id(e).filter(|_| rec.curve(e).is_some()) else { continue };
            let off = crate::scx::with_cx(|cx| {
                let mut budget = cx.budget();
                scx_bodyq::edge_distance(rec.brep(), id, to_point(*p), &mut budget, cx.stop)
            });
            match off {
                Ok(d) if d.mm() <= reach => {}
                Ok(_) => continue,
                Err(scx_bodyq::BodyqError::Cancelled) => return Err(crate::watch::cancelled_error("blend")),
                // An edge that cannot be measured is not known to be near.
                Err(_) => continue,
            }
            let passed_over = match *known {
                Some(h) => h,
                None => {
                    let authored = !keep.is_empty() && crate::heal::on_split_line(&crate::heal::edge_points(rec.brep(), id), keep);
                    let h = !authored && (rec.faces_of(e).len() < 2 || smooth_join(rec, e)?);
                    *known = Some(h);
                    h
                }
            };
            if passed_over { found.hidden.push(e) } else { found.sharp.push(e) }
        }
        out.push(found);
    }
    Ok(out)
}

/// How far `p` lies from the line where two planes meet, each given by a point and a unit normal
/// (`scx_algo::geom::datum::planes_meet`); `None` for parallel planes.
fn distance_to_meeting_line(body: &Body, p: Vec3, one: (Vec3, Vec3), two: (Vec3, Vec3)) -> Option<f64> {
    let tol = datum::Tolerances::of_model(body.scx().ok()?.resolution(), Length::from_mm(MODEL_SIZE_ESTIMATE));
    let plane = |(at, normal): (Vec3, Vec3)| datum::plane_from_normal(to_point(at), to_scx(normal)).ok();
    let line = datum::planes_meet(&plane(one)?, &plane(two)?, &tol).ok()?;
    Some(distance_to_line(xyz(of_point(line.origin)), xyz(of_scx(*line.direction)), xyz(p)))
}

/// The least cosine between the direction an edge runs in and the one sought for the two to run
/// the same way ([`blend_edges_along`]): 30 degrees. An edge that crosses the one sought, as the
/// arc at the end of a round crosses the corner it rounded, is far past it. A rim moved off its
/// own hole's axis turns by less while it is moved by no more than half its radius.
const SAME_WAY: f64 = 0.866_025_403_784_438_6;

/// The same for an edge that lies beside the point sought and is the nearest one there: 60 degrees.
/// A boss that stands turned has its edge there; the edges that end at the copied one's corner
/// cross it at a right angle.
const TURNED: f64 = 0.5;

/// How far along the copied edge, as a part of the way to its farther end, an edge turned further may
/// lie. One that ends at the copied one's corner lies about the whole way off.
const BEFORE_ITS_END: f64 = 0.75;

/// How wide a chamfer may be beside the narrower of the two faces it joins ([`left_by_a_chamfer`]).
/// The sides of an octagon are as wide as each other, and none of them is a chamfer.
const NARROWER: f64 = 0.9;

/// The least cosine for the two sides of a chamfer to run alike ([`left_by_a_chamfer`]): 10 degrees,
/// as one that widens has them.
const ALONG: f64 = 0.984_807_753_012_208;

/// The edge a copied blend takes for each edge of `sought`, and the point to blend it at. That is
/// the edge [`blend_edges`] takes at the point sought, blended there, where it runs through that
/// point and the same way. Otherwise it is the edge nearest across it, its line or circle
/// continued past its ends, of the edges that are no seam and no smooth join, are within a blend's
/// reach of a pick, and either:
/// - lie beside the point and are turned from the copied edge by no more than [`TURNED`];
/// - are nearer than any of those and turned further, about the normal of a face of theirs, as on a
///   boss that stands turned, or a whole rim. Out at the copied edge's end ([`BEFORE_ITS_END`]), or
///   beside a blend that is there already ([`blended_beside`]), such an edge is not taken, and
///   neither is the next one: `None`;
/// - run the same way ([`SAME_WAY`]) and lie beside some of the copied edge, not wholly past its
///   end, where the next edge along one line begins.
///
/// An edge that lies past its end from the point and runs on smoothly into one that lies beside it is
/// left out: the round end of a short slot, near its straight side, is not another edge to choose.
///
/// Of edges along one line it is the nearer, and it is blended at its middle. `None` where there is
/// no such edge, where two are equally near (unless one runs on smoothly into the other), and where
/// the nearest one is what a chamfer left of the edge sought ([`left_by_a_chamfer`]). Picks near no
/// edge at all are refused, as [`blend_edges`] refuses them.
pub fn blend_edges_along(body: &Body, sought: &[EdgeSought]) -> Result<Vec<Option<(usize, Vec3)>>> {
    let at: Vec<Vec3> = sought.iter().map(|s| s.at).collect();
    let mut found = Vec::with_capacity(sought.len());
    for (s, e) in sought.iter().zip(blend_edges(body, &at)?) {
        found.push(if edge_runs_through(body, e, s)? { Some((e, s.at)) } else { None });
    }
    let missing: Vec<Vec3> = sought.iter().zip(&found).filter(|(_, f)| f.is_none()).map(|(s, _)| s.at).collect();
    if missing.is_empty() {
        return Ok(found);
    }
    let rec = Faces::of(body)?;
    let mut near = edges_near(body, &rec, &missing)?.into_iter();
    for (s, slot) in sought.iter().zip(&mut found) {
        if slot.is_none() {
            *slot = nearest_across(body, &rec, &near.next().unwrap_or_default(), s)?;
        }
    }
    Ok(found)
}

/// Whether edge `e` runs through the point sought, within the body's and that edge's tolerance and
/// the rounding of moving it there, and the way sought.
fn edge_runs_through(body: &Body, e: usize, s: &EdgeSought) -> Result<bool> {
    let allowed = body.tolerance() + body.edge_tolerance(e).unwrap_or(0.0) + 1e-12 * (1.0 + s.at.len());
    if crate::curvature_comb::edge_distance(body, e, s.at)?.is_none_or(|d| d > allowed) {
        return Ok(false);
    }
    Ok(edge_beside(body, e, s.at)?.is_none_or(|b| same_way(&b, s)))
}

fn same_way(b: &EdgeBeside, s: &EdgeSought) -> bool {
    within(b, s, SAME_WAY)
}

/// Whether the edge runs within the angle of cosine `least` of the way sought.
fn within(b: &EdgeBeside, s: &EdgeSought, least: f64) -> bool {
    s.along.is_none_or(|a| directions_aligned(xyz(a.direction), xyz(b.direction), least, true))
}

/// Whether the edge has a face that looks the same way as one of the copied edge's faces: the two
/// are turned from each other about that face's normal.
fn turned_about_a_face(b: &EdgeBeside, s: &EdgeSought) -> bool {
    let (Some(own), Some(sought)) = (b.normals, s.along.and_then(|a| a.normals)) else { return false };
    own.iter().any(|n| sought.iter().any(|m| directions_aligned(xyz(*n), xyz(*m), ALONG, true)))
}

/// Whether edge `e` is a side of a chamfer that took the edge sought away: another edge runs along the
/// far side of one of its faces, and the faces beyond the two meet at an angle nearer the copied
/// edge's own than the faces of `e` do. Where `e` runs the way sought, the line where those two would
/// meet is also nearer to the point than `e`: over the narrow top of a ridge it is far off. Where `e`
/// is turned, the point may lie well beside the old edge, and that face is narrower than both instead.
/// A face that looks the way of one of the copied edge's own faces is no chamfer, however narrow: the
/// top of a ridge.
fn left_by_a_chamfer(body: &Body, rec: &Faces, e: usize, s: &EdgeSought) -> Result<bool> {
    // the cosine between two unit directions
    let turn = |[a, b]: [Vec3; 2]| a.dot(b);
    let Some(sought) = s.along.and_then(|a| a.normals) else { return Ok(false) };
    let want = turn(sought);
    let Some([one, two]) = edge_normals(body, e, s.at)? else { return Ok(false) };
    let Some(own) = edge_beside(body, e, s.at)? else { return Ok(false) };
    let Some(on) = crate::curvature_comb::edge_closest_point(body, e, s.at)? else { return Ok(false) };
    let off = (turn([one.1, two.1]) - want).abs();
    for ((chamfer, looks), (beside, normal)) in [(one, two), (two, one)] {
        if sought.iter().any(|n| turn([looks, *n]) >= ALONG) {
            continue;
        }
        for other in edges_of_face(body, chamfer) {
            if other == e {
                continue;
            }
            let Some(far) = edge_beside(body, other, s.at)? else { continue };
            if !directions_aligned(xyz(own.direction), xyz(far.direction), ALONG, true) {
                continue;
            }
            let Some([a, b]) = edge_normals(body, other, s.at)? else { continue };
            let (beyond, far_normal) = if a.0 == chamfer { b } else { a };
            // equally near is no sign: a side of a hexagon between two others
            if (turn([normal, far_normal]) - want).abs() + 1e-6 >= off {
                continue;
            }
            let Some(foot) = crate::curvature_comb::edge_closest_point(body, other, s.at)? else { continue };
            if within(&own, s, ALONG) {
                let meeting = distance_to_meeting_line(body, s.at, (on, normal), (foot, far_normal));
                if meeting.is_some_and(|d| d < own.across) {
                    return Ok(true);
                }
                continue;
            }
            let width = distance_to_line(xyz(on), xyz(own.direction), xyz(foot));
            let narrower = width_from(body, rec, beside, on, own.direction).min(width_from(body, rec, beyond, foot, far.direction));
            if width < NARROWER * narrower {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn edges_of_face(body: &Body, face: usize) -> Vec<usize> {
    let loops = body.topology().face_edge_loops(face).unwrap_or_default();
    loops.into_iter().flatten().filter_map(|(e, _)| usize::try_from(e).ok()).collect()
}

/// How far face `face` reaches from the line through `on` along `direction`, by points of its edges.
fn width_from(body: &Body, rec: &Faces, face: usize, on: Vec3, direction: Vec3) -> f64 {
    let mut most = 0.0_f64;
    for e in edges_of_face(body, face) {
        for p in edge_quarters(rec, e).into_iter().flatten() {
            most = most.max(distance_to_line(xyz(on), xyz(direction), xyz(p)));
        }
    }
    most
}

/// Whether edge `e` lies out at the end of the copied edge, seen from the point sought. A closed edge
/// ends nowhere.
fn at_the_end(body: &Body, e: usize, b: &EdgeBeside, s: &EdgeSought) -> Result<bool> {
    let Some((along, end)) = s.along.and_then(|a| Some((a.direction, a.to_end?))) else { return Ok(false) };
    if b.to_end.is_none() {
        return Ok(false);
    }
    let Some(foot) = crate::curvature_comb::edge_closest_point(body, e, s.at)? else { return Ok(true) };
    Ok(distance_along(xyz(foot), xyz(s.at), xyz(along)).abs() >= BEFORE_ITS_END * end)
}

/// Whether something beside the point sought tells that the edge there is blended already, for an
/// edge `across` from it that is turned past [`TURNED`]: a smooth join nearer than that edge or
/// running the way sought, or a side of a chamfer among `fit`.
fn blended_beside(body: &Body, rec: &Faces, hidden: &[usize], fit: &[(usize, EdgeBeside)], across: f64, s: &EdgeSought) -> Result<bool> {
    let tie = (body.size() * 1e-6).max(1e-6);
    for &e in hidden {
        // (a seam has one face)
        if edge_normals(body, e, s.at)?.is_none() {
            continue;
        }
        let Some(b) = edge_beside(body, e, s.at)? else { continue };
        if b.past <= tie && (b.across <= across || same_way(&b, s)) {
            return Ok(true);
        }
    }
    for (e, _) in fit {
        if left_by_a_chamfer(body, rec, *e, s)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether edge `e` lies on the line or circle of edge `of`, continued past its ends: three points
/// of `e` do, within `tie`. One could be where the two cross.
fn on_the_curve_of(body: &Body, rec: &Faces, of: usize, e: usize, tie: f64) -> Result<bool> {
    let Some(points) = edge_quarters(rec, e) else { return Ok(false) };
    for p in points {
        if edge_beside(body, of, p)?.is_none_or(|b| b.across > tie) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Of the edges `near`, the one [`blend_edges_along`] takes for `s`, with its middle.
fn nearest_across(body: &Body, rec: &Faces, near: &EdgesNear, s: &EdgeSought) -> Result<Option<(usize, Vec3)>> {
    let tie = (body.size() * 1e-6).max(1e-6);
    let mut fit: Vec<(usize, EdgeBeside)> = Vec::new();
    let mut turned: Option<(usize, EdgeBeside)> = None;
    for &e in &near.sharp {
        let Some(b) = edge_beside(body, e, s.at)? else { continue };
        let takes = if b.past <= tie {
            within(&b, s, TURNED)
        } else {
            same_way(&b, s) && s.along.and_then(|a| a.to_end).is_none_or(|end| b.past + tie < end)
        };
        if takes {
            fit.push((e, b));
        } else if b.past <= tie && turned_about_a_face(&b, s) && turned.is_none_or(|(_, t)| b.across < t.across) {
            turned = Some((e, b));
        }
    }
    // An edge past its end that runs on smoothly from one beside the point is that one's next piece.
    if fit.len() > 1 {
        let mut next: Vec<usize> = Vec::new();
        for &(e, _) in fit.iter().filter(|(_, b)| b.past <= tie) {
            next.extend(chain_of(rec, &[e], &[])?.0);
        }
        fit.retain(|(e, b)| b.past <= tie || !next.contains(e));
    }
    let nearest = fit.iter().min_by(|a, b| a.1.across.total_cmp(&b.1.across)).copied();
    if let Some((e, b)) = turned.filter(|(_, t)| nearest.is_none_or(|(_, n)| t.across + tie < n.across)) {
        if at_the_end(body, e, &b, s)? || left_by_a_chamfer(body, rec, e, s)? || blended_beside(body, rec, &near.hidden, &fit, b.across, s)? {
            return Ok(None);
        }
        return Ok(crate::curvature_comb::edge_middle(body, e)?.map(|middle| (e, middle)));
    }
    let Some((nearest, near)) = nearest else { return Ok(None) };
    // the pieces of the nearest edge's own line or circle, and how far past each the point lies
    let mut pieces = vec![(nearest, near.past)];
    for &(e, b) in fit.iter().filter(|(e, _)| *e != nearest) {
        if on_the_curve_of(body, rec, nearest, e, tie)? {
            pieces.push((e, b.past));
        } else if b.across <= near.across + tie {
            return Ok(None);
        }
    }
    let Some(&(taken, past)) = pieces.iter().min_by(|a, b| a.1.total_cmp(&b.1)) else { return Ok(None) };
    if pieces.iter().any(|(e, p)| *e != taken && *p <= past + tie) {
        // as near to two pieces: one blend takes both where they join smoothly, else it is a guess
        let (chain, _) = chain_of(rec, &[taken], &[])?;
        if pieces.iter().any(|(e, p)| *p <= past + tie && !chain.contains(e)) {
            return Ok(None);
        }
    }
    if left_by_a_chamfer(body, rec, taken, s)? {
        return Ok(None);
    }
    Ok(crate::curvature_comb::edge_middle(body, taken)?.map(|middle| (taken, middle)))
}
