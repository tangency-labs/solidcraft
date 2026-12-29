//! Which ends of a round are cut square to their edge because the wall they would end on, carried
//! on, leaves the round none of its edge.
//!
//! Not upstream (tangency-labs/solidcraft#40916). A concave edge that runs on past a vertex at an
//! angle, still concave (the side of a spoke against a rim whose wall is straight and then leans
//! away), ends its round on the face that leans away, carried on past the vertex into the round
//! ([`BlendEnd::OnEndFace`]). The more nearly that face runs on in line with the edge, the farther
//! along the round it reaches before it has crossed it: past the edge's other end, no contact line
//! is left between the round's two ends, whatever room its faces have. There the round ends as it
//! does at a vertex its edge runs on from tangentially: on the plane through the vertex square to
//! the edge ([`BlendEnd::Capped`]). [`ends_past_edge`] tells those ends from the round's contact
//! lines and the two faces it ends on, before anything is built.
//!
//! Convex edges are left out: there the square end is a ledge cut into the part.

use crate::blend::blend_corner::end::leaving_vertex;
use crate::blend::blend_corner::BlendEnd;
use crate::blend::fillet_cliff_overflow::{continued_surface, plane_of};
use crate::blend::fillet_corner::p3::{FilletCorner, FilletCornerKind};
use crate::blend::fillet_corner::topology::{
    check_tangential_edgeuse_at_vertex, same_convexity_edges_round_vertex,
};
use crate::blend::fillet_exact::EDGE_STATIONS;
use crate::blend::fillet_executive::session::ball_regular::{ball_section_at, rolls_a_ball};
use crate::blend::fillet_executive::session::SolverObject;
use crate::blend::fillet_solver::p1::{FilletSurfaceGeneratorType, SeamDomain};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::tol::ZONE_TOL_3D;
use crate::intersect::surface_intersector::p1::SrfIndex;
use crate::kernel::Kernel;
use crate::math::{det, rad_to_deg, Point3, Vec3, EFF_ZERO};
use crate::nurbs::knots::Side;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, face, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

/// The most halvings a crossing along the edge is placed by.
const HALVINGS: u32 = 60;

/// The most steps towards the crossing past the edge's end ([`Along::heads_for`]).
const STEPS: u32 = 60;

/// `answer`, an error that only leaves the question open as `false`.
fn told(answer: Result<bool>) -> Result<bool> {
    match answer {
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(false),
        answer => answer,
    }
}

/// Whether the round of `corner`, whose solver is `solver`, ends at the corner's vertex on a face
/// that leans away from its concave edge, the edge running on along it, and that carried on past
/// the vertex takes, with the face the round ends on at the edge's other end, the whole of one of
/// the round's contact lines (but for the edge's tolerance). `false` for any other corner, for a
/// round that goes on past the edge's other end into the next edge of its chain or comes back to
/// the leaning face there, for a blend that rolls no ball of one radius, and where a contact or a
/// carried-on face cannot be told. `blended` tells the edge uses blended with it.
///
/// # Errors
/// A cancellation.
pub(super) fn ends_past_edge(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
    solver: &mut SolverObject,
    blended: &dyn Fn(EdgeuseId) -> bool,
) -> Result<bool> {
    told(past_edge(k, target, corner, solver, blended))
}

fn past_edge(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
    solver: &mut SolverObject,
    blended: &dyn Fn(EdgeuseId) -> bool,
) -> Result<bool> {
    let round = rolls_a_ball(solver) == (true, false)
        && solver.base().fsg.as_ref().is_some_and(|g| {
            g.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Circular
        });
    let (true, Some(v)) = (round, corner.vertex) else {
        return Ok(false);
    };
    let Some(leaning) = leaning_end_face(k, target, corner)? else {
        return Ok(false);
    };
    let (Some(eu0), Some(eu_across)) = (solver.base().edgeuse(0)?, solver.base().edgeuse(1)?)
    else {
        return Ok(false);
    };
    let Some(e) = eu1::edge(target, eu0)? else {
        return Ok(false);
    };
    let sides = [eu1::face(target, eu0)?, eu1::face(target, eu_across)?];
    let Some(curve) = edge::evaluation_curve(target, e)? else {
        return Ok(false);
    };
    let ivl = edge::interval(target, e)?;
    let (near, far) = if edge::start_vertex(target, e)? == Some(v) {
        (ivl.min(), ivl.max())
    } else {
        (ivl.max(), ivl.min())
    };
    let Some(w) = edge::other_vertex(target, e, Some(v))? else {
        return Ok(false);
    };
    // an edge from a face round to that face again (a boss's foot beside a smaller boss, the root of
    // a tilted boss whose cap rises out of the plate) has it on neither side: its contact lines
    // leave the face and come back to it, whatever else meets the edge there
    if vertex::faces(target, w)?.contains(&leaning) {
        return Ok(false);
    }
    let tol = corner.tangency_tol_radians;
    let across = match far_end(k, target, (e, w), sides, tol, blended)? {
        FarEnd::GoesOn => return Ok(false), // this edge is not the whole of it
        FarEnd::OnFace(f) => Some(f),
        FarEnd::Else => None,
    };
    // the edge's tolerance, as a part of its length: less than that is no edge
    let length = curve.length(k, &ivl, EFF_ZERO)?;
    if length.is_nan() || length <= 0.0 {
        return Ok(false);
    }
    let margin = edge::tolerance(target, e)? / length;
    for rail in 0..2 {
        let mut along = Along {
            k,
            target,
            solver,
            curve: &curve,
            rail,
        };
        let Some(here) = along.taken_by(leaning, near, far)? else {
            continue;
        };
        if here <= 0.0 {
            continue;
        }
        let there = match across {
            Some(f) => along.taken_by(f, far, near)?.unwrap_or(0.0),
            None => 0.0,
        };
        if here + there >= 1.0 - margin {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The face the blend of `corner`'s concave edge ends on at the corner's vertex, where the edge
/// runs on along it: the face across an edge that leaves the vertex past the plane square to the
/// blended edge (by more than the corner's tangency tolerance), is sharp and concave, and bounds
/// one of the blended edge's faces. `None` where there is no such edge.
fn leaning_end_face(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
) -> Result<Option<FaceId>> {
    let on_end_face = corner.kind == FilletCornerKind::NByOne
        && corner.blend.is_some_and(|b| b.end == BlendEnd::OnEndFace);
    let (true, Some(v), Some(&fil_eu), Some(all)) = (
        on_end_face,
        corner.vertex,
        corner.solver_eus.as_deref().and_then(<[_]>::first),
        corner.all_eus.as_deref(),
    ) else {
        return Ok(None);
    };
    let Some(blended) = eu1::edge(target, fil_eu)? else {
        return Ok(None);
    };
    if edge::is_closed(target, blended)? || !is_concave_edge(k, target, blended)? {
        return Ok(None);
    }
    let Some(onto) = leaving_vertex(k, target, blended, v)? else {
        return Ok(None);
    };
    let sides = edge::faces(target, blended, None)?;
    let tol = corner.tangency_tol_radians;
    for &eu in all {
        let Some(e) = eu1::edge(target, eu)? else {
            continue;
        };
        if e == blended || edge::is_closed(target, e)? {
            continue;
        }
        let faces = edge::faces(target, e, None)?;
        let end = match *faces.as_slice() {
            [f, g] if sides.contains(&f) && !sides.contains(&g) => g,
            [f, g] if sides.contains(&g) && !sides.contains(&f) => f,
            _ => continue,
        };
        let Some(leaves) = leaving_vertex(k, target, e, v)? else {
            continue;
        };
        if leaves.dot(onto) < -det::sin(tol)
            && !check_tangential_edgeuse_at_vertex(k, target, eu, v, rad_to_deg(tol))?
            && same_convexity_edges_round_vertex(k, target, fil_eu, e)?
        {
            return Ok(Some(end));
        }
    }
    Ok(None)
}

/// How the round of an edge ends at the vertex away from the corner asked about.
enum FarEnd {
    /// It goes on: the edge runs on there, within the tangency tolerance, into one blended with
    /// it.
    GoesOn,
    /// On this face.
    OnFace(FaceId),
    /// On no one face: square (the edge runs on into one not blended), in a corner with another
    /// blend, or among several faces.
    Else,
}

/// How the round of `e`, between the faces `sides`, ends at its vertex `w`; `tol` is the corner's
/// tangency tolerance and `blended` tells the edge uses blended with it.
fn far_end(
    k: &Kernel,
    target: &Brep,
    (e, w): (EdgeId, VertexId),
    sides: [Option<FaceId>; 2],
    tol: f64,
    blended: &dyn Fn(EdgeuseId) -> bool,
) -> Result<FarEnd> {
    let Some(onto) = leaving_vertex(k, target, e, w)? else {
        return Ok(FarEnd::Else);
    };
    let mut on_face = true;
    for other in vertex::edges(target, w, None)? {
        if other == e {
            continue;
        }
        let runs_on = leaving_vertex(k, target, other, w)?
            .is_none_or(|leaves| leaves.dot(onto) <= -det::cos(tol));
        let with_it = edge::edgeuses(target, other, None, None)?
            .into_iter()
            .any(blended);
        if runs_on && with_it {
            return Ok(FarEnd::GoesOn);
        }
        on_face &= !runs_on && !with_it;
    }
    let mut others = vertex::faces(target, w)?
        .into_iter()
        .filter(|f| !sides.contains(&Some(*f)));
    Ok(match (others.next(), others.next()) {
        (Some(f), None) if on_face => FarEnd::OnFace(f),
        _ => FarEnd::Else,
    })
}

/// One contact line of a round, read along its edge.
struct Along<'a> {
    k: &'a Kernel,
    target: &'a mut Brep,
    solver: &'a mut SolverObject,
    /// The edge's curve.
    curve: &'a Curve,
    /// The solver's side the contact line is on.
    rail: usize,
}

impl Along<'_> {
    /// How much of the edge from its end at `near` towards `far`, as a part of the whole, `end`
    /// carried on takes of the contact line: up to where the contact comes over to the side of
    /// `end` the edge is on. 1 where it does not before `far` but heads for `end` there; `None`
    /// where it never comes to it (the round passes over `end`, whose refusal names the ball that
    /// reaches it) or where it cannot be told.
    fn taken_by(&mut self, end: FaceId, near: f64, far: f64) -> Result<Option<f64>> {
        let at = |s: f64| near + s * (far - near);
        let edge_side = {
            let p = self.curve.evaluate_point(self.k, far)?;
            match self.beside(end, p)? {
                Some((d, _)) if d != 0.0 => d,
                _ => return Ok(None),
            }
        };
        let mut left = |s: f64| -> Result<Option<bool>> {
            let Some(p) = self.contact(at(s))? else {
                return Ok(None);
            };
            Ok(self.beside(end, p)?.map(|(d, _)| d * edge_side > 0.0))
        };
        // the first of the stations past the crossing, a curved edge may come back over `end`
        let (mut lo, mut hi) = (0.0, None);
        for i in 0..=EDGE_STATIONS {
            let s = f64::from(i) / f64::from(EDGE_STATIONS);
            match left(s)? {
                Some(true) if i == 0 => return Ok(Some(0.0)),
                Some(true) => {
                    hi = Some(s);
                    break;
                }
                Some(false) => lo = s,
                None => return Ok(None),
            }
        }
        let Some(mut hi) = hi else {
            return Ok(self.heads_for(end, near, far)?.then_some(1.0));
        };
        for _ in 0..HALVINGS {
            let mid = 0.5 * (lo + hi);
            match left(mid)? {
                Some(true) => hi = mid,
                Some(false) => lo = mid,
                None => return Ok(None),
            }
        }
        Ok(Some(hi))
    }

    /// Whether the contact line, carried on straight past `far`, comes to `end` carried on: each
    /// step goes to the plane touching `end` at the foot of the point it has reached. A flat
    /// `end` is met in one, a curved one is come up to or crossed; `false` once the line runs
    /// away from it.
    fn heads_for(&mut self, end: FaceId, near: f64, far: f64) -> Result<bool> {
        let tangents = self.curve.evaluate(self.k, far, 1, true, false)?;
        let (Some(mut p), Some(&along)) = (self.contact(far)?, tangents.get(1)) else {
            return Ok(false);
        };
        let onward = if far > near { along } else { -along }.unitize()?;
        let Some((start, _)) = self.beside(end, p)? else {
            return Ok(false);
        };
        for _ in 0..STEPS {
            let Some((d, normal)) = self.beside(end, p)? else {
                return Ok(false);
            };
            if d * start <= 0.0 || d.abs() <= ZONE_TOL_3D {
                return Ok(true);
            }
            let closing = -onward.dot(normal) * d.signum();
            if closing <= EFF_ZERO {
                return Ok(false);
            }
            p += onward * (d.abs() / closing);
        }
        Ok(false)
    }

    /// Where the round's ball at `t` along the edge touches this side.
    fn contact(&mut self, t: f64) -> Result<Option<Point3>> {
        let Some(section) = ball_section_at(
            self.k,
            self.target,
            self.solver,
            self.curve,
            t,
            None,
            SeamDomain::Wrapped,
        )?
        else {
            return Ok(None);
        };
        let side = if self.rail == 0 {
            SrfIndex::First
        } else {
            SrfIndex::Second
        };
        let Some(slot) = self.solver.base().surface(self.rail)? else {
            return Ok(None);
        };
        let on = slot
            .surface
            .base_surface()
            .evaluate_point(self.k, section.uv_pos(side))?;
        Ok(Some(on))
    }

    /// How far `p` is from the surface of `f` carried on, signed by its normal there, and that
    /// normal; `None` where that surface does not carry on exactly as far as `p`.
    fn beside(&self, f: FaceId, p: Point3) -> Result<Option<(f64, Vec3)>> {
        let Some(own) = face::p2::surface(self.target, f)? else {
            return Ok(None);
        };
        if let Some(plane) = plane_of(self.k, own)? {
            return Ok(Some(((p - plane.origin).dot(plane.z), plane.z)));
        }
        let on = continued_surface(self.k, self.target, f, &[p], 0.0)?;
        if !on.exact {
            return Ok(None);
        }
        let domain = on.surface.natural_uv_domain_with_nurb(self.k)?;
        let foot =
            on.surface
                .drop_point::<NoObject>(self.k, p, &domain, &DropPointOptions::default())?;
        if !foot.success {
            return Ok(None);
        }
        let q = on.surface.evaluate_point(self.k, foot.result_uv)?;
        let n = on
            .surface
            .evaluate_normal(self.k, foot.result_uv, Side::Left, Side::Left)?;
        Ok(Some(((p - q).dot(n), n)))
    }
}
