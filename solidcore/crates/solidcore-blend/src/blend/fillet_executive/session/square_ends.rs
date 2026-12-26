//! Which ends of a round are cut square to their edge because the wall they would end on, carried
//! on, leaves the round none of its edge.
//!
//! Not upstream (tangency-labs/solidcraft#40916). A concave edge that runs on past a vertex at an
//! angle, still concave (the side of a spoke against a rim whose wall is straight and then leans
//! away), ends its round on the face that leans away, carried on past the vertex into the round
//! ([`BlendEnd::OnEndFace`]). The more nearly that face runs on in line with the edge, the farther
//! along the round it reaches before it has crossed it: past the edge's other end, no contact line
//! is left between the round's two ends, and the round is refused whatever room its faces have.
//! There the round can end as it does at a vertex its edge runs on from tangentially: on the plane
//! through the vertex square to the edge ([`BlendEnd::Capped`]). [`ends_on_leaning_face`] tells the
//! ends it can happen at and [`ends_past_edge`] those it does at. The second measures the round, so
//! it is asked only once the blend was refused ([`super::FilletSession::set_square_ends`]): a round
//! that builds keeps its end, and is built just as it was.
//!
//! Convex edges are left out: there the square end is a ledge cut into the part.

use crate::blend::blend_corner::end::leaving_vertex;
use crate::blend::blend_corner::BlendEnd;
use crate::blend::fillet_cliff_overflow::{continued_surface, plane_of};
use crate::blend::fillet_corner::p3::{FilletCorner, FilletCornerKind};
use crate::blend::fillet_corner::topology::{
    check_tangential_edgeuse_at_vertex, same_convexity_edges_round_vertex,
};
use crate::blend::fillet_executive::session::ball_regular::{ball_section_at, rolls_a_ball};
use crate::blend::fillet_executive::session::SolverObject;
use crate::blend::fillet_solver::p1::{FilletSurfaceGeneratorType, SeamDomain};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::intersect::surface_intersector::p1::SrfIndex;
use crate::kernel::Kernel;
use crate::math::{det, rad_to_deg, Point3, EFF_ZERO};
use crate::nurbs::knots::Side;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, face, vertex, Brep, FaceId, VertexId};

/// The most halvings a crossing along the edge is placed by.
const HALVINGS: u32 = 60;

/// How a session's rounds end on a face that, carried on, takes their whole edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SquareEnds {
    /// On that face, as every end; no end on a face that leans away was met.
    OnFace,
    /// On that face; at least one end on a face that leans away was met.
    Met,
    /// Square to their edge, where that face takes the whole of it.
    Square,
}

/// Whether `corner` ends one blend on a face that leans away from its concave edge, the edge
/// running on along it: `false` where that cannot be told.
///
/// # Errors
/// A cancellation.
pub(super) fn ends_on_leaning_face(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
) -> Result<bool> {
    told(leaning_end_face(k, target, corner).map(|f| f.is_some()))
}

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
/// the round's contact lines (within the fit margin, 1000 times the edge's tolerance). `false` for
/// any other corner, for a blend that rolls no ball of one radius, and where a contact or a
/// carried-on face cannot be told.
///
/// # Errors
/// A cancellation.
pub(super) fn ends_past_edge(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
    solver: &mut SolverObject,
) -> Result<bool> {
    told(past_edge(k, target, corner, solver))
}

fn past_edge(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
    solver: &mut SolverObject,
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
    let across = the_face_across(target, w, sides)?;
    // the fit margin, as a part of the edge's length
    let length = curve.length(k, &ivl, EFF_ZERO)?;
    if length.is_nan() || length <= 0.0 {
        return Ok(false);
    }
    let margin = 1000.0 * edge::tolerance(target, e)? / length;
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

/// The face the blend of `corner`'s concave edge ends on at the corner's vertex, where the edge runs on along it:
/// the face across an edge that leaves the vertex past the plane square to the blended edge (by
/// more than the corner's tangency tolerance), is sharp and concave, and bounds one of the blended
/// edge's faces.
/// `None` where there is no such edge.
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

/// The one face at `w` that is none of `sides`; `None` where there are several, or none.
fn the_face_across(
    target: &Brep,
    w: VertexId,
    sides: [Option<FaceId>; 2],
) -> Result<Option<FaceId>> {
    let mut others = vertex::faces(target, w)?
        .into_iter()
        .filter(|f| !sides.contains(&Some(*f)));
    Ok(match (others.next(), others.next()) {
        (Some(f), None) => Some(f),
        _ => None,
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
    /// `end` the edge is on. 1 where it does not before `far`; `None` where it cannot be told.
    fn taken_by(&mut self, end: FaceId, near: f64, far: f64) -> Result<Option<f64>> {
        let at = |s: f64| near + s * (far - near);
        let edge_side = {
            let p = self.curve.evaluate_point(self.k, far)?;
            match self.beside(end, p)? {
                Some(d) if d != 0.0 => d,
                _ => return Ok(None),
            }
        };
        let mut left = |s: f64| -> Result<Option<bool>> {
            let Some(p) = self.contact(at(s))? else {
                return Ok(None);
            };
            Ok(self.beside(end, p)?.map(|d| d * edge_side > 0.0))
        };
        match (left(0.0)?, left(1.0)?) {
            (Some(true), _) => return Ok(Some(0.0)),
            (Some(false), Some(false)) => return Ok(Some(1.0)),
            (Some(false), Some(true)) => {}
            _ => return Ok(None),
        }
        let (mut lo, mut hi) = (0.0, 1.0);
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

    /// How far `p` is from the surface of `f` carried on, signed by its normal; `None` where that
    /// surface does not carry on exactly as far as `p`.
    fn beside(&self, f: FaceId, p: Point3) -> Result<Option<f64>> {
        let Some(own) = face::p2::surface(self.target, f)? else {
            return Ok(None);
        };
        if let Some(plane) = plane_of(self.k, own)? {
            return Ok(Some((p - plane.origin).dot(plane.z)));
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
        Ok(Some((p - q).dot(n)))
    }
}
