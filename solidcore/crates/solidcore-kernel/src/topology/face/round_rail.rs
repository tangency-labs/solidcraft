//! Not upstream: the tangent contact of a round with a face lying on one of the round's own
//! supports, where that contact is a copy of the round's rail
//! ([`is_copy_of_coincident_rail`]).
//!
//! A rolling-ball round touches a support along its rail and nowhere else: each ball of it
//! touches the support in one point. Take two bodies, the first with the round and, across the
//! rail, a face lying on the support; the second with a face on that support too (the sliver a
//! round takes off a body, cut from it: the sliver's walls lie on the body's walls). The
//! coincident pair of the two walls copies the rail onto the second body's face. The pair of
//! the round and that face has the same rail as its whole contact, a tangent curve, which no
//! intersector finds as one curve: it gives touching points, short tangent runs and, where
//! the round's fitted net dips under the support by less than the tolerance, short crossings,
//! all a little off it. Each is a second copy of (a piece of) the rail beside the exact one, and
//! cut thin slivers off the faces, or the imprint failed.
//!
//! So a piece of a pair's contact is dropped where, on one of the two faces, all of these hold:
//! - the face's surface is a round by its definition, with its two supports;
//! - one of its edges leads onto a face that coincides both with one of these supports and
//!   with the pair's other face: a rail, which the coincident pair copies;
//! - no other edge of the round is nearer to the piece than such a rail;
//! - the piece and the rail are one contact: halfway between them the round and the other face
//!   are within the intersection's tolerance of each other. Away from the rail the round leaves
//!   its support, so a crossing of its own further off stays.
//!
//! The last two are read at the piece's ends and [`SAMPLES`] points between them, not proved
//! over the whole piece. The only tolerance is the intersection's own, at which the boolean
//! already takes two faces as coincident.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`is_copy_of_coincident_rail`] (super) | none (own design) |

use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent2d::Extent2d;
use crate::geom::vector3d::Point3;
use crate::kernel::Kernel;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep_cache::CacheObject;
use crate::topology::face::p2 as face2;
use crate::topology::{edge, Brep, EdgeId, FaceId};

/// The points read between a piece's ends.
const SAMPLES: u32 = 7;

/// The edges of a round on a pair's other face.
#[derive(Debug, Default)]
pub(super) struct CoincidentRails {
    /// The rails onto a face that coincides with the pair's other face.
    rails: Vec<EdgeId>,
    /// The round's other edges.
    others: Vec<EdgeId>,
}

fn coincide(k: &Kernel, a: &Surface, b: &Surface, tol: f64) -> Result<bool> {
    Ok(a.coincidence_check(k, b, tol, false)?.are_coincident)
}

/// The rails of face `f` of `b` that a coincident pair copies onto a face with the surface
/// `other`. `None` where `f` is no round by its definition, or has no such rail.
///
/// # Errors
/// Those of the topology's reads and of the coincidence checks.
pub(super) fn coincident_rails(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    other: &Surface,
    tol: f64,
) -> Result<Option<CoincidentRails>> {
    let Some(SurfaceKind::ProceduralBlend(round)) = face2::surface(b, f)?.map(Surface::kind) else {
        return Ok(None);
    };
    let mut on_support = false;
    for support in round.supports() {
        on_support = on_support || coincide(k, support, other, tol)?;
    }
    if !on_support {
        return Ok(None);
    }
    let mut found = CoincidentRails::default();
    for e in crate::topology::face::p4::edges(b, f, None, true, None)? {
        let mut rail = false;
        for g in edge::faces(b, e, None)? {
            if g == f || rail {
                continue;
            }
            if let Some(wall) = face2::surface(b, g)? {
                rail = coincide(k, wall, other, tol)?;
            }
        }
        if rail {
            found.rails.push(e);
        } else {
            found.others.push(e);
        }
    }
    Ok((!found.rails.is_empty()).then_some(found))
}

/// Whether `curve`, a piece of the contact of `rails`' round (the face `f` of `b`) with a face
/// on the surface and with the domain `other`, is a copy of one of `rails` (module docs).
///
/// # Errors
/// Those of the evaluations and of the points' drops; a piece whose nearest edge, or whose
/// distance from a surface, is not found is kept.
pub(super) fn is_copy_of_coincident_rail(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    rails: &CoincidentRails,
    other: (&Surface, &Extent2d),
    curve: &Curve,
    tol: f64,
) -> Result<bool> {
    let Some(round) = face2::surface(b, f)? else {
        return Ok(false);
    };
    let nearest = |edges: &[EdgeId], point: Point3| -> Result<Option<(f64, Point3)>> {
        let mut best: Option<(f64, Point3)> = None;
        for &e in edges {
            let foot = crate::query::edge::closest_point(k, b, e, point)?;
            let (Some(foot), Some(on)) = (foot, b.edge(e)?.curve.as_ref()) else {
                continue;
            };
            if best.is_none_or(|(least, _)| foot.distance < least) {
                best = Some((foot.distance, on.evaluate_point(k, foot.parameter)?));
            }
        }
        Ok(best)
    };
    let domain = face2::uv_domain(b, f)?;
    let gap = |surface: &Surface, domain: &Extent2d, point: Point3| -> Result<Option<f64>> {
        let drop =
            surface.drop_point::<CacheObject>(k, point, domain, &DropPointOptions::default())?;
        Ok(drop.success.then_some(drop.gap))
    };
    let ivl = curve.natural_interval();
    for i in 0..=SAMPLES + 1 {
        let s = f64::from(i) / f64::from(SAMPLES + 1);
        let point = curve.evaluate_point(k, ivl.min() + (ivl.max() - ivl.min()) * s)?;
        let Some((off, foot)) = nearest(&rails.rails, point)? else {
            return Ok(false);
        };
        if nearest(&rails.others, point)?.is_some_and(|(other, _)| off > other + tol) {
            return Ok(false);
        }
        let mid = (point + foot) * 0.5;
        let (Some(a), Some(z)) = (gap(round, &domain, mid)?, gap(other.0, other.1, mid)?) else {
            return Ok(false);
        };
        // (a NaN gap keeps the piece)
        let one_contact = a + z <= tol;
        if !one_contact {
            return Ok(false);
        }
    }
    Ok(true)
}
