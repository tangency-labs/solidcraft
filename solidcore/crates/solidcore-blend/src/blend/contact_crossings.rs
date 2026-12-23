//! (not upstream) A round's edge split where its ball's contact crosses a tangent seam of the
//! faces it rolls on, so that each piece rolls on one face on each side.
//!
//! Upstream: none. A round whose contact line runs from one face onto the next across a seam
//! where the two meet tangentially (a loft held as two pieces; a wall running on into a curved
//! face) needs a change of support partway along its edge. Rossignac and Requicha [37] (in
//! `docs/generic-blend.md`) define the rolling ball's centre as a point of the boundary of the
//! union of the supports' offsets: across a seam where the two faces are tangent, their offsets
//! are tangent too, and the ball touching the seam's line touches both faces there with one
//! normal. The section through that point is one ball on either support, so the edge split
//! there gives two rounds, each on one face of each side, that meet on that one section, the
//! Join of `docs/generic-blend.md` §3.2. Choi and Ju [6] march the same ball across patches by
//! switching the patch where the contact leaves it; here the switch is found before the session
//! (a vertex on the edge, no geometry changed), so each round rolls over its faces whole
//! (`session/tangent_rollover.rs`).
//!
//! The ball is solved at each station of the edge as Choi and Ju solve it, by Newton's method on
//! the faces' tangent planes: the centre in the plane through the edge's point square to it, its
//! distance from each side's contact the radius, each contact the foot of the centre on the
//! nearest face of that side that holds it. A side's faces are the face of the edge, the faces
//! across its edges that a round rolls over (tangent within the roll-over's angle,
//! [`ROLL_TANGENCY_DEG`]), and those across their seams that are tangent within the Join's budget
//! (`blend_corner::join_within_xsect_tolerance_deg`): only those last seams are split at, and
//! only where the two faces' normals at the contact where it crosses are within that budget
//! too (the seam's tangency is tested at one parameter of it; its turn may vary along it). A
//! contact that changes face across any other edge (a sliver turned a quarter of a degree off
//! the face beyond) is no seam the ball crosses exactly, and the edge is left whole.
//!
//! The pieces are built in a session of their own (`FilletSession::set_seam_split`, the ops
//! blend's pass again after a first pass that does not build): only that session's roll-over
//! and corners take a piece's end on the seam (`FilletSolver::seam_split`), so every other
//! round, and Move/Offset Faces' put-back, rolls over and builds its corners as before.
//!
//! | Rust                       | What                                                         |
//! |----------------------------|--------------------------------------------------------------|
//! | [`contact_crossings`]      | the edge parameters where a contact crosses such a seam      |
//! | [`split_at_contact_crossings`] | each edge split at its crossings, the pieces in order    |
//!
//! Deviations: none of upstream's; no recursion (the bisection and the Newton steps are
//! bounded loops, [`BISECTIONS`] and [`NEWTON_STEPS`]).

use crate::error::EntityRef;
use crate::error::Result;
use crate::geom::object::ObjectRef;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, EFF_ZERO};
use crate::query::api_queries::face_normal_at_uv;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::{edge, Brep, EdgeId, FaceId, FaceuseId};

/// The roll-over's angle (degrees): a face across an edge of the round's face tangent to it
/// within this is one the round may roll onto (the solvers' tangency tolerance,
/// `FilletSolver::tangency_tolerance`, 10 degrees by default).
pub const ROLL_TANGENCY_DEG: f64 = 10.0;

/// Stations along an edge at which the ball is solved before any crossing is bisected.
const STATIONS: u32 = 64;

/// Halvings of a station interval holding a crossing.
const BISECTIONS: u32 = 48;

/// Newton steps of one ball solve.
const NEWTON_STEPS: u32 = 40;

/// The faces a side's contact may lie on, and which of their edges are seams the ball crosses
/// exactly (tangent within the Join budget).
struct Side {
    faces: Vec<FaceId>,
    seams: Vec<(EdgeId, [FaceId; 2])>,
}

/// One contact of a solved ball: its face and point.
#[derive(Clone, Copy)]
struct Contact {
    face: FaceId,
    point: Point3,
}

/// The parameters along `e` (ascending, strictly inside its interval) where the contact of a
/// ball of radius `radius` rolling along `e` crosses, on either side, a seam between two of that
/// side's faces tangent within the Join budget, and only such seams: `None` where the ball is
/// not solved at some station, or a contact changes face across any other edge; empty where
/// no contact crosses a seam.
///
/// # Errors
/// Those of the topology queries, the tangency tests, the evaluations, drops and
/// classifications.
pub fn contact_crossings(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    radius: f64,
) -> Result<Option<Vec<f64>>> {
    if !(radius.is_finite() && radius > 0.0) {
        return Ok(None);
    }
    let faces = edge::faces(b, e, None)?;
    let [f0, f1] = faces.as_slice() else {
        return Ok(None);
    };
    let (f0, f1) = (*f0, *f1);
    let budget_deg = crate::blend::blend_corner::join_within_xsect_tolerance_deg(
        radius,
        crate::topology::vertex::corner::xsect_tol_3d_of_brep(k, b),
        ROLL_TANGENCY_DEG,
    );
    let sides = [
        side_of(k, b, e, f0, budget_deg)?,
        side_of(k, b, e, f1, budget_deg)?,
    ];
    if sides.iter().all(|s| s.seams.is_empty()) {
        return Ok(Some(Vec::new()));
    }
    let convex = !crate::blend::fillet_solver::p5::is_concave_edge(k, b, e)?;
    let Some(curve) = edge::evaluation_curve(b, e)? else {
        return Ok(None);
    };
    let ivl = edge::interval(b, e)?;
    let (t0, t1) = (ivl.min(), ivl.max());
    if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
        return Ok(None);
    }
    let ball = |b: &mut Brep, t: f64| -> Result<Option<[Contact; 2]>> {
        ball_at(k, b, &curve, t, radius, convex, &sides)
    };
    let mut out = Vec::new();
    let mut previous: Option<(f64, [Contact; 2])> = None;
    for i in 0..=STATIONS {
        let t = ivl.evaluate(f64::from(i) / f64::from(STATIONS));
        let Some(contacts) = ball(b, t)? else {
            return Ok(None);
        };
        if let Some((tp, before)) = previous {
            for (rail, (side, (was, now))) in sides
                .iter()
                .zip(before.iter().zip(contacts.iter()))
                .enumerate()
            {
                if was.face == now.face {
                    continue;
                }
                if !side
                    .seams
                    .iter()
                    .any(|(_, fs)| fs.contains(&was.face) && fs.contains(&now.face))
                {
                    return Ok(None);
                }
                // the crossing: the last parameter whose contact is still on the earlier face
                let (mut lo, mut hi) = (tp, t);
                for _ in 0..BISECTIONS {
                    let mid = 0.5 * (lo + hi);
                    let Some(at) = ball(b, mid)? else {
                        return Ok(None);
                    };
                    let on = at.get(rail).map(|c| c.face);
                    if on == Some(was.face) {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                // the seam's turn where the contact crosses it, not only where the tangency
                // test samples it: the two faces' normals at the last contact on the earlier
                // face, within the Join's budget
                if !seam_within_budget_at(k, b, &ball, lo, rail, was.face, now.face, budget_deg)? {
                    return Ok(None);
                }
                out.push(0.5 * (lo + hi));
            }
        }
        previous = Some((t, contacts));
    }
    // a crossing within the tolerance of an end is the end's own section
    let tol = b.tolerance().max(1e-7)
        / curve
            .evaluate(k, 0.5 * (t0 + t1), 1, true, false)?
            .get(1)
            .map_or(1.0, |d| d.length().max(EFF_ZERO));
    out.retain(|&t| t - t0 > tol && t1 - t > tol);
    out.sort_by(f64::total_cmp);
    out.dedup_by(|a, b| (*a - *b).abs() <= tol);
    Ok(Some(out))
}

/// Whether a side of some edge of `edges`, rounded at the matching radius of `radii`, has a seam
/// tangent within the Join budget among its faces ([`contact_crossings`]'s sides): where none
/// has, no contact crosses one, and [`contact_crossings`] answers empty without solving a ball.
///
/// # Errors
/// Those of the topology queries and the tangency tests.
pub fn may_cross_seams(k: &Kernel, b: &mut Brep, edges: &[EdgeId], radii: &[f64]) -> Result<bool> {
    if edges.len() != radii.len() {
        return Ok(false);
    }
    for (&e, &radius) in edges.iter().zip(radii) {
        if !(radius.is_finite() && radius > 0.0) {
            continue;
        }
        let budget_deg = crate::blend::blend_corner::join_within_xsect_tolerance_deg(
            radius,
            crate::topology::vertex::corner::xsect_tol_3d_of_brep(k, b),
            ROLL_TANGENCY_DEG,
        );
        for f in edge::faces(b, e, None)? {
            if !side_of(k, b, e, f, budget_deg)?.seams.is_empty() {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Each edge of `edges` split at its contact crossings for a round of the matching size of
/// `radii` ([`contact_crossings`]): for each, the pieces in the order of its parameter, or the
/// edge alone where it has none (or where they are not found). `None` where no edge is split,
/// a crossing the split takes as an end vertex's own included.
///
/// # Errors
/// Those of [`contact_crossings`] and of the split.
pub fn split_at_contact_crossings(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    radii: &[f64],
) -> Result<Option<Vec<Vec<EdgeId>>>> {
    if edges.len() != radii.len() {
        return Ok(None);
    }
    let mut found = Vec::new();
    for (&e, &r) in edges.iter().zip(radii) {
        let c = contact_crossings(k, b, e, r)?;
        found.push(c.unwrap_or_default());
    }
    if found.iter().all(Vec::is_empty) {
        return Ok(None);
    }
    let mut out = Vec::new();
    // whether the editor made any split: a crossing it took as the end vertex's own makes none
    let mut any_split = false;
    for (&e, ts) in edges.iter().zip(&found) {
        let mut pieces = vec![e];
        // split the last piece at each crossing in turn: it is the one holding the rest
        for &t in ts {
            let Some(&last) = pieces.last() else {
                break;
            };
            let ivl = edge::interval(b, last)?;
            if !(ivl.min() < t && t < ivl.max()) {
                continue;
            }
            // the split edits the body: its editing state on for it, put back after
            let editing = b.editing_enabled();
            b.set_editing_enabled(true);
            let split = crate::topology::brep::p3::with_kernel_callbacks(k, b, |k, b, env| {
                let key_of = env.key_of;
                let curve_ref = |e: EdgeId, kind: i64| ObjectRef {
                    key: key_of(EntityRef::Edge(e)).key,
                    type_code: kind,
                };
                crate::topology::brep::p9::make_vertex_split_edge(k, b, last, t, env, &curve_ref)
            });
            b.set_editing_enabled(editing);
            let split = split?;
            let (true, Some([a, c])) = (split.split, split.edges) else {
                continue;
            };
            // the piece holding the lower parameters first
            let (low, high) = if edge::interval(b, a)?.min() <= edge::interval(b, c)?.min() {
                (a, c)
            } else {
                (c, a)
            };
            pieces.pop();
            pieces.push(low);
            pieces.push(high);
            any_split = true;
        }
        out.push(pieces);
    }
    Ok(any_split.then_some(out))
}

/// The faces of `face`'s side of the round along `e`: `face`, the faces across its other edges
/// tangent to it within [`ROLL_TANGENCY_DEG`], and, from those, the faces across seams tangent
/// within `budget_deg`, recorded as seams.
fn side_of(k: &Kernel, b: &mut Brep, e: EdgeId, face: FaceId, budget_deg: f64) -> Result<Side> {
    let mut faces = vec![face];
    for g in crate::topology::face::p4::edges(b, face, None, false, None)? {
        if g == e {
            continue;
        }
        if let Some(beyond) = tangent_beyond(k, b, g, face, ROLL_TANGENCY_DEG)? {
            if !faces.contains(&beyond) {
                faces.push(beyond);
            }
        }
    }
    let mut seams = Vec::new();
    let mut at = 0;
    while let Some(&f) = faces.get(at) {
        at += 1;
        for g in crate::topology::face::p4::edges(b, f, None, false, None)? {
            if g == e || seams.iter().any(|&(s, _)| s == g) {
                continue;
            }
            let Some(beyond) = tangent_beyond(k, b, g, f, budget_deg)? else {
                continue;
            };
            seams.push((g, [f, beyond]));
            if !faces.contains(&beyond) && faces.len() < 16 {
                faces.push(beyond);
            }
        }
    }
    Ok(Side { faces, seams })
}

/// The face across `g` from `face` where the two are tangent along it within `deg` degrees
/// (`test_manifold_tangent_rollover`): `None` for a sharper edge or one with no other face.
fn tangent_beyond(
    k: &Kernel,
    b: &mut Brep,
    g: EdgeId,
    face: FaceId,
    deg: f64,
) -> Result<Option<FaceId>> {
    if !(deg.is_finite() && deg > 0.0) {
        return Ok(None);
    }
    let tangent = match crate::blend::fillet_solver::p1::test_manifold_tangent_rollover(
        k,
        b,
        g,
        deg.to_radians(),
    ) {
        Ok((t, _)) => t,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => false,
    };
    if !tangent {
        return Ok(None);
    }
    Ok(edge::faces(b, g, None)?.into_iter().find(|&f| f != face))
}

/// The ball of radius `radius` at `t` along `curve`, on `sides`, by Newton's method on the
/// contacts' tangent planes; `None` where it does not converge or a side has no face holding
/// its contact.
#[allow(clippy::too_many_arguments)]
fn ball_at(
    k: &Kernel,
    b: &mut Brep,
    curve: &crate::curve::curve::Curve,
    t: f64,
    radius: f64,
    convex: bool,
    sides: &[Side; 2],
) -> Result<Option<[Contact; 2]>> {
    let pv = curve.evaluate(k, t, 1, true, false)?;
    let (Some(&p), Some(&d)) = (pv.first(), pv.get(1)) else {
        return Ok(None);
    };
    let Ok(tangent) = d.unitize() else {
        return Ok(None);
    };
    let tol = b.tolerance().max(1e-9);
    // the ball's centre stands into the material from a convex edge, out of it from a concave
    let s = if convex { -1.0 } else { 1.0 };
    // start: each side's face normal at the edge's point
    let mut normals = [Vec3::default(); 2];
    let mut feet = [p; 2];
    for (rail, side) in sides.iter().enumerate() {
        let Some(&face) = side.faces.first() else {
            return Ok(None);
        };
        let Some((foot, n)) = foot_on(k, b, face, p)? else {
            return Ok(None);
        };
        if let (Some(fs), Some(ns)) = (feet.get_mut(rail), normals.get_mut(rail)) {
            *fs = foot.0;
            *ns = n;
        }
    }
    let mut centre = p;
    let mut contacts: Option<[Contact; 2]> = None;
    for _ in 0..NEWTON_STEPS {
        let [n0, n1] = normals;
        let [q0, q1] = feet;
        // n_i . c = n_i . q_i + s r, tangent . c = tangent . p
        let Some(next) = solve3(
            [n0, n1, tangent],
            [
                n0.dot(q0 - Point3::default()) + s * radius,
                n1.dot(q1 - Point3::default()) + s * radius,
                tangent.dot(p - Point3::default()),
            ],
        ) else {
            return Ok(None);
        };
        let moved = (next - centre).length();
        centre = next;
        let mut found = [None, None];
        for (rail, side) in sides.iter().enumerate() {
            let mut best: Option<(f64, Contact, Vec3)> = None;
            for &face in &side.faces {
                let Some((foot, n)) = foot_on(k, b, face, centre)? else {
                    continue;
                };
                if !holds(k, b, face, foot)? {
                    continue;
                }
                let miss = ((centre - foot.0).length() - radius).abs();
                if best.as_ref().is_none_or(|(m, _, _)| miss < *m) {
                    best = Some((
                        miss,
                        Contact {
                            face,
                            point: foot.0,
                        },
                        n,
                    ));
                }
            }
            let Some((_, contact, n)) = best else {
                return Ok(None);
            };
            if let (Some(slot), Some(fs), Some(ns)) = (
                found.get_mut(rail),
                feet.get_mut(rail),
                normals.get_mut(rail),
            ) {
                *slot = Some(contact);
                *fs = contact.point;
                *ns = n;
            }
        }
        let [Some(c0), Some(c1)] = found else {
            return Ok(None);
        };
        contacts = Some([c0, c1]);
        if moved <= 1e-3 * tol {
            break;
        }
    }
    let Some(cs) = contacts else {
        return Ok(None);
    };
    for c in &cs {
        if ((centre - c.point).length() - radius).abs() > tol {
            return Ok(None);
        }
    }
    Ok(Some(cs))
}

/// Whether the seam between `was` and `now` turns by at most `budget_deg` where rail `rail`'s
/// contact crosses it: the ball at `t` (`ball`, its contact still on `was`), and the two faces'
/// normals at the feet of that contact, the angle between them taken with `det::acos`. `false`
/// where the ball or a foot is not found.
///
/// # Errors
/// Those of the ball, the drops and the normals.
#[allow(clippy::too_many_arguments)]
fn seam_within_budget_at(
    k: &Kernel,
    b: &mut Brep,
    ball: &impl Fn(&mut Brep, f64) -> Result<Option<[Contact; 2]>>,
    t: f64,
    rail: usize,
    was: FaceId,
    now: FaceId,
    budget_deg: f64,
) -> Result<bool> {
    let Some(at) = ball(b, t)? else {
        return Ok(false);
    };
    let Some(contact) = at.get(rail) else {
        return Ok(false);
    };
    let (Some((_, n_was)), Some((_, n_now))) = (
        foot_on(k, b, was, contact.point)?,
        foot_on(k, b, now, contact.point)?,
    ) else {
        return Ok(false);
    };
    let (Ok(n_was), Ok(n_now)) = (n_was.unitize(), n_now.unitize()) else {
        return Ok(false);
    };
    let cos = n_was.dot(n_now).clamp(-1.0, 1.0);
    let turn_deg = crate::math::det::acos(cos).to_degrees();
    Ok(turn_deg.is_finite() && turn_deg <= budget_deg)
}

/// Whether the foot `foot` (its point and parameters) on `face`'s surface lies on the face
/// (inside it or on its boundary).
fn holds(k: &Kernel, b: &mut Brep, face: FaceId, foot: (Point3, Point2)) -> Result<bool> {
    let tolerance = b.tolerance();
    let mut class = PointClassification::<EntityRef>::new(tolerance);
    crate::query::face::p2::point_classify(
        k,
        b,
        face,
        foot.1,
        &mut class,
        crate::query::face::p2::PointClassifyOptions {
            src_zone_tol_3d: tolerance,
            do_boundary_intersections: true,
            use_uv_classification: true,
            ..crate::query::face::p2::PointClassifyOptions::default()
        },
    )?;
    Ok(matches!(
        class.point_class(),
        PointClassType::Face
            | PointClassType::Edge
            | PointClassType::Edgeuse
            | PointClassType::Vertex
    ))
}

/// The foot of `point` on `face`'s surface (its point and parameters) and the face's outward
/// normal there; `None` where the drop fails.
fn foot_on(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    point: Point3,
) -> Result<Option<((Point3, Point2), Vec3)>> {
    let Some(surface) = crate::topology::face::p2::surface(b, face)? else {
        return Ok(None);
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped =
        surface.drop_point::<NoObject>(k, point, &domain, &DropPointOptions::default())?;
    if !dropped.success {
        return Ok(None);
    }
    let uv = dropped.result_uv;
    let foot = surface.evaluate_point(k, uv)?;
    let Some(away) = void_faceuse(b, face)? else {
        return Ok(None);
    };
    let n = face_normal_at_uv(k, b, face, uv, away)?.value;
    Ok(Some(((foot, uv), n)))
}

/// The face use of `face` that faces the void: its normal points out of the material.
pub(crate) fn void_faceuse(b: &Brep, face: FaceId) -> Result<Option<FaceuseId>> {
    let (first, mate) = crate::topology::face::p2::faceuses(b, face)?;
    for faceuse in [first, mate].into_iter().flatten() {
        let Some(shell) = b.faceuse(faceuse)?.shell else {
            continue;
        };
        let Some(region) = crate::topology::shell::shell_region(b, shell)? else {
            continue;
        };
        if b.region(region)?.is_void() != 0 {
            return Ok(Some(faceuse));
        }
    }
    Ok(None)
}

/// The solution of the 3x3 system with rows `rows` and right side `rhs` (Cramer's rule), as a
/// point; `None` where it is singular.
pub(crate) fn solve3(rows: [Vec3; 3], rhs: [f64; 3]) -> Option<Point3> {
    let [a, b, c] = rows;
    let det = a.dot(b.cross(c));
    if !det.is_finite() || det.abs() <= EFF_ZERO {
        return None;
    }
    let [r0, r1, r2] = rhs;
    let x = (b.cross(c) * r0 + c.cross(a) * r1 + a.cross(b) * r2) * (1.0 / det);
    let p = Point3::default() + x;
    (p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).then_some(p)
}
