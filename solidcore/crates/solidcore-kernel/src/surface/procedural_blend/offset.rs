//! The offset of a blend by its definition (#2487): built from the definition S, never by
//! offsetting its net B.
//!
//! A rolling-ball round of radius r on supports F1 and F2 is the envelope of a ball whose
//! centre runs on the spine. Its offset by d along its normal is the envelope of the ball
//! of radius `r' = r + tau d` about the same centres (`tau` is +1 where the round's normal
//! points away from the ball's centre, -1 where it points at it), and that ball touches
//! each support offset by `sigma_i d` along the support's own normal, `sigma_i = -tau
//! side_i`: at the foot the round's normal is `-tau side_i` times the support's. So the
//! offset is the round of radius `r'` on the supports so offset, on the same spine:
//!
//! - a [`ProceduralBlend`] of the ball's circle (order 1, one radius) offsets to the
//!   procedural blend of radius `r'` on the offset supports, the same leader, seeds and
//!   map; its net is built on the definition's stations and certified
//!   ([`crate::blend::fillet_section::recertify::net_of_definition`]), its bound recorded,
//!   and the result re-certified against it;
//! - a round of an exact class ([`ExactRound`]) offsets to its kind's own exact offset (a
//!   cylinder of r to the cylinder of `r'`), which carries the definition of radius `r'`
//!   on the offset supports, re-certified (an identity: the supports classified again give
//!   the class, the offset on its surface). Where its kind is its B-spline net (a round
//!   on a conic spine), its kind's offset is an offset surface of the net with no NURBS
//!   form; the round of `r'` has one, the canal surface of radius `r'` about the same
//!   centre line ([`canal_of_radius`]: each point of the net moved along its radius, over
//!   the net's own spans), and that carries the definition. A net with no centre line
//!   kept, or one not paired with it span by span, stays the offset surface of the net,
//!   without a definition.
//!
//! Where `r'` is not positive (an inward offset at or past the radius) the round collapses
//! onto its spine: no surface, as a cylinder's offset collapses
//! ([`crate::surface::surface::Surface::offset_collapses`]). A section of order 2 and up,
//! or a radius law, has no such identity and is not built here; nor is a round on a
//! B-spline face, whose offset is an offset surface the round's certificate does not
//! enclose. Those offset as the offset surface of S itself (the blend, evaluated from its
//! definition).
//!
//! `tau` is read off the round's curvature: across the section the round is the ball's
//! circle, a principal curvature of `-tau / r` along the round's normal.
//!
//! Not upstream. Deviations: none (no upstream counterpart). No recursion: a support that
//! is itself a blend is offset by its own kind's offset, which comes back here once, at
//! most [`super::BLEND_MAX_DEPTH`] deep.

use super::exact::ExactRound;
use super::{BlendDefinitionInput, NetScope, ProceduralBlend};
use crate::blend::fillet_section::recertify::{net_of_definition, unproved_net_of_definition};
use crate::blend::fillet_section::section::GnSectionFsg;
use crate::blend::fillet_section::station::as_b_spline;
use crate::error::surface::SurfaceFailure;
use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Point2, Vec3};
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::surface::implicit::canal_of_radius;
use crate::surface::surface::{Surface, SurfaceKind};

const OP: &str = "surface::procedural_blend::offset";

/// The offset of a round by its definition.
#[derive(Debug)]
pub enum BlendOffset {
    /// The round of the moved radius on the offset supports.
    Round(Box<Surface>),
    /// The round collapses onto its spine (its radius moved to zero or past it).
    Collapsed,
}

/// The ball's side of the round `s` at `uv` along its normal `S_u x S_v`: +1 where the
/// normal points away from the ball's centre, -1 where it points at it. Across the
/// section the round is the ball's circle of radius `r`, a principal curvature of
/// `-tau / r`; the principal curvature nearest `+-1 / r` names `tau`.
///
/// # Errors
///
/// `InvalidInput` where no principal curvature is the ball's (the surface is not a round
/// of radius `r` there); those of the evaluation.
fn ball_side(k: &Kernel, s: &Surface, uv: Point2, r: f64) -> Result<f64> {
    let d = s.evaluate(k, uv, 2, 2, EvaluateFlags::default())?;
    let at = |i: usize, j: usize| -> Vec3 {
        d.get(i)
            .and_then(|row| row.get(j))
            .copied()
            .unwrap_or(Vec3::new(f64::NAN, f64::NAN, f64::NAN))
    };
    let (su, sv) = (at(1, 0), at(0, 1));
    let n = su.cross(sv);
    let len = n.length();
    let not_a_round = || SolidError::invalid_input(OP, "the surface is not its round's ball's");
    if !(len > 0.0 && len.is_finite()) {
        return Err(not_a_round());
    }
    let n = n * (1.0 / len);
    let (e, f, g) = (su.dot(su), su.dot(sv), sv.dot(sv));
    let (l, m, nn) = (at(2, 0).dot(n), at(1, 1).dot(n), at(0, 2).dot(n));
    let det = e * g - f * f;
    let mean = (e * nn - 2.0 * f * m + g * l) / (2.0 * det);
    let gauss = (l * nn - m * m) / det;
    let disc = (mean * mean - gauss).max(0.0).sqrt();
    let curvatures = [mean + disc, mean - disc];
    // tau = -sign of the ball's curvature: the one of +-1/r nearest a principal curvature
    let away = curvatures
        .iter()
        .fold(f64::INFINITY, |a, &c| a.min((c + 1.0 / r).abs()));
    let toward = curvatures
        .iter()
        .fold(f64::INFINITY, |a, &c| a.min((c - 1.0 / r).abs()));
    // (the ball's curvature is one of them to rounding; the other sign is 2 / r off)
    let near = 0.5 / r;
    if away < near && away < toward {
        Ok(1.0)
    } else if toward < near && toward < away {
        Ok(-1.0)
    } else {
        Err(not_a_round())
    }
}

/// The middle of a surface's natural domain.
fn middle(k: &Kernel, s: &Surface) -> Result<Point2> {
    Ok(s.natural_uv_domain_with_nurb(k)?.evaluate(0.5, 0.5))
}

/// The support offset by `distance` along its own normal.
///
/// # Errors
///
/// `InvalidInput` where the support collapses (a cylinder offset onto its axis); those of
/// its offset.
fn offset_support(k: &Kernel, s: &Surface, distance: f64, tol: f64) -> Result<Surface> {
    s.create_offset_surface(k, distance, tol)?.ok_or_else(|| {
        SolidError::invalid_input(OP, "a support of the round collapses at this offset")
    })
}

/// The new radius `r + tau d`, or `None` where the round collapses (at most `tol`).
fn moved_radius(r: f64, tau: f64, distance: f64, tol: f64) -> Option<f64> {
    let moved = r + tau * distance;
    (moved > tol).then_some(moved)
}

/// Whether the offset of a procedural round `p` (the definition of `surface`) by
/// `distance` collapses onto its spine ([`procedural_offset`]'s [`BlendOffset::Collapsed`]),
/// or `None` where its definition has no offset identity.
///
/// # Errors
///
/// `InvalidInput` for a surface that is not its round's ball's; those of the evaluation.
pub fn procedural_collapses(
    k: &Kernel,
    surface: &Surface,
    p: &ProceduralBlend,
    distance: f64,
    tol: f64,
) -> Result<Option<bool>> {
    if !(p.order() == 1 && p.law().is_none()) {
        return Ok(None);
    }
    let r = p.definition().offsets[0];
    let tau = ball_side(k, surface, middle(k, surface)?, r)?;
    Ok(Some(moved_radius(r, tau, distance, tol).is_none()))
}

/// Whether the offset of an exact round `round` (the definition of `surface`) by `distance`
/// collapses onto its spine: [`exact_offset`]'s [`BlendOffset::Collapsed`] for the moved
/// radius, whatever the round's kind (a round on a conic spine is its B-spline net, whose
/// kind alone never collapses).
///
/// # Errors
///
/// `InvalidInput` for a surface that is not its round's ball's; those of the evaluation.
pub fn exact_collapses(
    k: &Kernel,
    surface: &Surface,
    round: &ExactRound,
    distance: f64,
    tol: f64,
) -> Result<bool> {
    let r = round.radius();
    let tau = ball_side(k, surface, middle(k, surface)?, r)?;
    Ok(moved_radius(r, tau, distance, tol).is_none())
}

/// The offset of a procedural round's surface by `distance`, or `None` where its
/// definition has no offset identity (a section of order 2 and up, or a radius law).
///
/// # Errors
///
/// `InvalidInput` for a surface that is not its round's ball's, a support that collapses
/// and a net not certified; those of the supports' offsets, the net's construction and the
/// re-certification.
pub fn procedural_offset(
    k: &Kernel,
    surface: &Surface,
    p: &ProceduralBlend,
    distance: f64,
    tol: f64,
) -> Result<Option<BlendOffset>> {
    if !(p.order() == 1 && p.law().is_none()) {
        return Ok(None);
    }
    let def = p.definition();
    let r = def.offsets[0];
    let tau = ball_side(k, surface, middle(k, surface)?, r)?;
    let Some(moved) = moved_radius(r, tau, distance, tol) else {
        return Ok(Some(BlendOffset::Collapsed));
    };
    let [s0, s1] = p.supports();
    let supports = [
        offset_support(k, s0, -tau * def.sides[0] * distance, tol)?,
        offset_support(k, s1, -tau * def.sides[1] * distance, tol)?,
    ];
    // the certificate encloses NURBS supports only: a B-spline support's offset is an
    // offset surface, on which the round of r' is not certified (its offset is then the
    // offset surface of S itself, evaluated from the definition)
    for support in &supports {
        if as_b_spline(k, support)?.is_none() {
            return Ok(None);
        }
    }
    let [seed0, seed1] = &def.seeds;
    let input = BlendDefinitionInput {
        supports: [&supports[0], &supports[1]],
        sides: def.sides,
        offsets: [moved, moved],
        law: None,
        order: 1,
        thumbweight: 0.0,
        leader: &def.leader,
        seeds: [seed0, seed1],
        bound: def.bound,
        // an order-1 round: a chamfer's sizes belong to order 0 only (#2486)
        chamfer: None,
    };
    let valid = |n: u32, w: f64| GnSectionFsg::is_valid(n as usize, w);
    // the definition on the old net (its net is built from the definition alone), then on
    // its own net, over its own (s, t)
    let draft = ProceduralBlend::create(k, &p.net, &input, valid)?;
    let (net, bound) = net_of_definition(k, &draft, def.bound)?;
    let mut made = Surface::from(ProceduralBlend::create(
        k,
        &net,
        &BlendDefinitionInput { bound, ..input },
        valid,
    )?);
    into_parameters_of(k, &mut made, p)?;
    match made.procedural_blend() {
        Some(b) => {
            b.recertify(k)?;
        }
        None => {
            return Err(SolidError::surface(
                OP,
                SurfaceFailure::Defect {
                    why: "the offset round is not a procedural blend, though it was made as one with no kept definition and only put into the old blend's parameters",
                },
            ))
        }
    }
    Ok(Some(BlendOffset::Round(Box::new(made))))
}

/// How often [`net_measured_near`] halves a round's spans: a net's distance falls about sixteen
/// times with each.
const NET_HALVINGS: usize = 3;

/// The largest distance measured from a blend's net to its definition's surface, at the points that
/// part each of the net's spans in quarters, along the blend and across it. At the knots the net
/// runs through the definition's sections. A measurement, no bound.
///
/// # Errors
///
/// Those of the evaluations.
pub fn measured_net_distance(k: &Kernel, p: &ProceduralBlend) -> Result<f64> {
    let inside = |param: SurfParamType| -> Result<Vec<f64>> {
        let (knots, _) = p.net.knots(param, None)?;
        Ok(parted(&knots, &[0.25, 0.5, 0.75]))
    };
    let (us, vs) = (inside(SurfParamType::U)?, inside(SurfParamType::V)?);
    let _exact = NetScope::exact(k);
    let mut farthest = 0.0_f64;
    for &u in &us {
        k.check_cancelled(OP)?;
        for &v in &vs {
            let at = Point2::new(u, v);
            let apart = distance_to_definition(k, p, at)?;
            farthest = farthest.max(apart);
        }
    }
    Ok(farthest)
}

/// How often [`distance_to_definition`] steps along the definition.
const NEAREST_STEPS: usize = 3;

/// How far the net's point at `uv` lies from the definition's surface: the smallest distance to
/// the definition's point at `uv` and at those that Newton's steps reach from there. Each is a
/// point of that surface, so the net's point is no farther. The net's parameters can run off the
/// definition's along the blend (by 2.3e-3 on the round of a closed rim) where the two surfaces
/// are the same.
fn distance_to_definition(k: &Kernel, p: &ProceduralBlend, uv: Point2) -> Result<f64> {
    let on_net = p.net.evaluate_point(uv)?;
    let mut at = uv;
    let mut nearest = f64::INFINITY;
    for _ in 0..=NEAREST_STEPS {
        let d = p.evaluate(k, at, 1, 1, EvaluateFlags::default())?;
        let partial = |i: usize, j: usize| d.get(i).and_then(|row| row.get(j)).copied();
        let (Some(point), Some(su), Some(sv)) = (partial(0, 0), partial(1, 0), partial(0, 1))
        else {
            break;
        };
        let off = on_net - point;
        nearest = nearest.min(off.length());
        let (e, f, g) = (su.dot(su), su.dot(sv), sv.dot(sv));
        let (a, b) = (off.dot(su), off.dot(sv));
        let det = e * g - f * f;
        let (du, dv) = ((a * g - b * f) / det, (b * e - a * f) / det);
        if !(du.is_finite() && dv.is_finite()) {
            break;
        }
        // (the evaluation holds it to the domain)
        at = Point2::new(at.x + du, at.y + dv);
    }
    Ok(nearest)
}

/// The parameters at the shares `at` of each span between `knots`.
fn parted(knots: &[f64], at: &[f64]) -> Vec<f64> {
    let spans = knots.windows(2).filter_map(|w| match w {
        [a, b] if a < b => Some((*a, *b)),
        _ => None,
    });
    spans
        .flat_map(|(a, b)| at.iter().map(move |t| a + (b - a) * t))
        .collect()
}

/// A net of the round `p` that lies within `tol` of its definition as measured
/// ([`measured_net_distance`]), in `p`'s parameters: its own, or one through more of the
/// definition's sections. A round by a radius law may have a net proved to a coarse bound only
/// (tangency-labs/solidcraft#32976), and what is built on that net is off by as much as it is
/// (tangency-labs/solidcraft#40078). `None` for a section of order 2 and up, and where no net made
/// here comes as near.
///
/// # Errors
///
/// Those of the measurements, and a cancel.
pub fn net_measured_near(
    k: &Kernel,
    p: &ProceduralBlend,
    tol: f64,
) -> Result<Option<BSplineSurface>> {
    if measured_net_distance(k, p)? <= tol {
        return Ok(Some(p.net.copy()));
    }
    if p.order() != 1 {
        return Ok(None);
    }
    let def = p.definition();
    let [s0, s1] = p.supports();
    let mut seeds = def.seeds.clone();
    for _ in 0..NET_HALVINGS {
        for seed in &mut seeds {
            let (knots, _) = seed.knots(None)?;
            seed.insert_knots(&parted(&knots, &[0.5]))?;
        }
        let [seed0, seed1] = &seeds;
        let input = BlendDefinitionInput {
            supports: [s0, s1],
            sides: def.sides,
            offsets: def.offsets,
            law: def.law.as_ref(),
            order: 1,
            thumbweight: 0.0,
            leader: &def.leader,
            seeds: [seed0, seed1],
            bound: def.bound,
            chamfer: None,
        };
        let valid = |n: u32, w: f64| GnSectionFsg::is_valid(n as usize, w);
        let near = || -> Result<Option<BSplineSurface>> {
            let draft = ProceduralBlend::create(k, &p.net, &input, valid)?;
            let net = unproved_net_of_definition(k, &draft)?;
            let mut made = Surface::from(ProceduralBlend::create(k, &net, &input, valid)?);
            into_parameters_of(k, &mut made, p)?;
            Ok(match made.kind() {
                SurfaceKind::ProceduralBlend(b) if measured_net_distance(k, b)? <= tol => {
                    Some(b.net.copy())
                }
                _ => None,
            })
        };
        match near() {
            Ok(None) => {}
            Err(e) if !e.is_unported_or_cancelled() => return Ok(None),
            answer => return answer,
        }
    }
    Ok(None)
}

/// Puts `made`, a procedural blend over its definition's own (s, t), into the parameters
/// of `like`: `like`'s map from its (u, v) to (s, t), the net swapped, reversed and
/// reparametrized to match, so that the face's uv curves on `like` lie on `made` at the
/// same (u, v). The map is then `like`'s exactly (the net's knots are the reparametrized
/// ones, to rounding, which the re-certification takes in).
fn into_parameters_of(k: &Kernel, made: &mut Surface, like: &ProceduralBlend) -> Result<()> {
    let (a, b, swapped) = like.definition_map();
    if swapped {
        made.swap_uv(k)?;
    }
    let SurfaceKind::ProceduralBlend(pb) = made.kind_mut() else {
        return Err(SolidError::surface(
            OP,
            SurfaceFailure::Defect {
                why: "the surface made is not a procedural blend, though its caller made it as one and swapping its UV keeps its kind",
            },
        ));
    };
    // (p, q) drive (s, t): u and v, or v and u when swapped
    for (c, (&ac, &bc)) in a.iter().zip(&b).enumerate() {
        let drives_u = (c == 0) != swapped;
        let param = if drives_u {
            SurfParamType::U
        } else {
            SurfParamType::V
        };
        let (_, now_b, _) = pb.definition_map();
        let now_bc = now_b.get(c).copied().unwrap_or(f64::NAN);
        if (now_bc > 0.0) != (bc > 0.0) {
            pb.reverse(param)?;
        }
        let (now_a, now_b, _) = pb.definition_map();
        let (Some(&na), Some(&nb)) = (now_a.get(c), now_b.get(c)) else {
            return Err(SolidError::surface(
                OP,
                SurfaceFailure::Defect {
                    why: "the definition map has no entry for the parameter, though both its arrays hold one for each of the two parameters walked",
                },
            ));
        };
        // the net's range in this parameter, then the same s in like's parameter
        let dom = pb.net().natural_uv_domain();
        let (p0, p1) = if drives_u {
            (dom.min().x, dom.max().x)
        } else {
            (dom.min().y, dom.max().y)
        };
        let to_like = |p: f64| (na + nb * p - ac) / bc;
        let (l0, l1) = (to_like(p0), to_like(p1));
        let (lo, hi) = if l0 <= l1 { (l0, l1) } else { (l1, l0) };
        let new_domain = if drives_u {
            Extent2d::from_points(Point2::new(lo, dom.min().y), Point2::new(hi, dom.max().y))
        } else {
            Extent2d::from_points(Point2::new(dom.min().x, lo), Point2::new(dom.max().x, hi))
        };
        pb.reparameterize(&new_domain)?;
    }
    pb.def.map_a = a;
    pb.def.map_b = b;
    pb.def.swapped = swapped;
    Ok(())
}

/// The offset of an exact round's surface `surface` (`offset`, its kind's own exact
/// offset by `distance`, or `None` where that collapses) carrying the definition of the
/// moved radius on the offset supports, re-certified. An `offset` with no NURBS form (the
/// offset surface of a round stored as a B-spline net) is replaced by the canal surface of
/// the moved radius about the round's centre line ([`canal_of_radius`]); where the net has
/// no such canal it is returned as it is, keeping no definition: there is no form to
/// certify the moved one on.
///
/// # Errors
///
/// `InvalidInput` for a surface that is not its round's ball's, a support that collapses
/// and an offset not on the class's surface of the offset supports; those of the
/// supports' offsets and the re-certification.
pub fn exact_offset(
    k: &Kernel,
    surface: &Surface,
    round: &ExactRound,
    offset: Option<Surface>,
    distance: f64,
    tol: f64,
) -> Result<BlendOffset> {
    let r = round.radius();
    let tau = ball_side(k, surface, middle(k, surface)?, r)?;
    let (Some(moved), Some(mut offset)) = (moved_radius(r, tau, distance, tol), offset) else {
        return Ok(BlendOffset::Collapsed);
    };
    // A round whose kind is its B-spline net (a canal class: a plane and a cylinder at a
    // slant, an ellipse its spine) has an offset surface as its kind's offset: S + d n of the
    // net, evaluated on demand, with no NURBS form. Its definition's offset has one: the
    // canal surface of the moved radius about the same centre line, the net's points moved
    // along their radii ([`canal_of_radius`]), which carries the moved definition as an
    // analytic kind's offset does. A net not paired with a centre line span by span (none
    // kept, or a net cut across the line's joints) has no such canal to move, and a support
    // that shrinks onto its axis at this offset (a boss thinner than the offset, its root's
    // round growing past it) leaves no supports to define the moved round on: there the
    // offset stays the offset surface of the net, which is S (an exact round's bound is 0),
    // keeping no definition, as a round on a B-spline support does (#3424: a shell refused
    // every wall).
    // A support's collapse removes the rolling-ball description, not the offset of
    // the round itself. This applies to analytic kinds as well as rational nets.
    for (support, o) in round.supports.iter().zip(round.inputs().offsets) {
        let side = if o >= 0.0 { 1.0 } else { -1.0 };
        if support.offset_collapses(k, -tau * side * distance, tol)? {
            return Ok(BlendOffset::Round(Box::new(offset)));
        }
    }
    let mut canal = false;
    if as_b_spline(k, &offset)?.is_none() {
        let net = match (round.leader(), as_b_spline(k, surface)?) {
            (Some(leader), Some(form)) => {
                canal_of_radius(&form, leader, round.leader_map(), r, moved)?
            }
            _ => None,
        };
        let Some(net) = net else {
            return Ok(BlendOffset::Round(Box::new(offset)));
        };
        offset = Surface::from(BSplineSurface::from_nurb(net, false));
        canal = true;
    }
    let mut inputs = *round.inputs();
    // the centre's signed offset from support i is side_i r; the support moves by
    // -tau side_i d, so the centre's offset from it is side_i r' (support 0, then 1)
    let move_support = |support: &Surface, o: &mut f64| -> Result<Surface> {
        let side = if *o >= 0.0 { 1.0 } else { -1.0 };
        let moved_support = offset_support(k, support, -tau * side * distance, tol)?;
        *o = side * moved;
        Ok(moved_support)
    };
    let [r0, r1] = &round.supports;
    let [o0, o1] = &mut inputs.offsets;
    let s0 = move_support(r0.as_ref(), o0)?;
    let s1 = move_support(r1.as_ref(), o1)?;
    let (s0, s1) = (&s0, &s1);
    let mut moved_round =
        ExactRound::create(k, round.class(), [s0, s1], moved, round.leader(), inputs)?;
    if canal {
        // the canal keeps the net's parameters, so the centre line runs along it as before
        moved_round.map = *round.leader_map();
    }
    moved_round.recertify(k, &offset)?;
    offset.set_exact_round(Some(moved_round));
    Ok(BlendOffset::Round(Box::new(offset)))
}
