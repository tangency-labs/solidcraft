//! Holes and bosses standing inside the band of a round or a chamfer (SCX's `kept-hole-in-rim-band-loses-void`,
//! `concave-band-boss-lost`, `concave-fill-hole-filled`; solidcraft#33635, #33636, #33637):
//! a safety net until the kernel keeps them.
//!
//! The kernel keeps a feature whose footprint is an inner loop of a face a round rolls on
//! (`FilletSession::keep_features_in_bands`), but not every one: a hole's void lost under a
//! convex round, a boss dropped or a hole filled by a concave one, and no error. Here such
//! losses are caught and refused, naming the hole or boss, so a round never drops one
//! silently.
//!
//! An island is a connected set of faces whose whole boundary lies on a face the round rolls
//! on (a hole's or pocket's walls and floor, a boss's sides and top), its rim reaching into
//! the round's band. Each is watched by a probe a little inside it by its far
//! face: in a hole's void, in a boss's material, where no round on the face its rim is on
//! reaches. The round is made as before; a probe that changed side means the island was lost.
//!
//! Only rounds of one size along each edge (constant radius, chord length, and
//! curvature-continuous, solidcraft#36692) and chamfers (of one distance or two, solidcraft#36808)
//! without setbacks or edge turns are watched, and only when an island reaches into a band. Every
//! blend that keeps its islands, and every refusal, is as before.

use solidcore::blend::band_islands::{
    chord_radius, holds_more, islands_in_band, radius_of_width, second_distance,
};
use solidcore::query::api_queries::face_get_boundary_loops;
use solidcore::topology::{edge, EdgeId};

use crate::body::Body;
use crate::{Error, Order, PointClass, Result};

/// What a feature inside a round's band is ([`Error::BandFeatureLost`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandFeatureKind {
    /// A hole or pocket: the void it makes in the part.
    Hole,
    /// A boss or rib: material standing on the face.
    Boss,
}

/// How wide the bands of a blend are, for [`round_over`].
#[derive(Clone, Copy)]
pub(super) enum Bands<'a> {
    /// A blend of one size on both faces: `sizes` one for all edges or one each, as the kind
    /// reads them (a radius, a chord's width, a chamfer's distance).
    Even(super::Blend, &'a [f64]),
    /// A chamfer `distance` back along one face of every edge and by the second size on the
    /// other. Both faces are searched as wide as the larger of the two: a feature the blend
    /// misses is only watched.
    Sides(f64, super::ChamferSecond),
}

/// A blend of `edges` (indices in `order.edges`, or in `body`'s own list with no order) with the
/// bands `bands`, refused where it would lose a hole or a boss inside its bands ([`self`]): `None`
/// when no island reaches into a band, for the caller to blend as before.
///
/// Where one does, each island's probe is classified against the body (a hole's in its void,
/// a boss's in its material; an island whose probe reads otherwise is not watched), the round
/// is made as before on a copy (`normal`, given the copy and its order), and the probes are
/// classified again. An island whose probe is read on the other side was lost: the round is
/// refused ([`Error::BandFeatureLost`]) and the body left as it was. A probe read On, or one
/// that cannot be read, keeps the round as main makes it. Otherwise the round stands, its
/// refusal included, and `body` holds it, installed only if nothing changed it meanwhile
/// ([`Error::ChangedMeanwhile`]).
///
/// # Errors
/// Those of `normal`; [`Error::BandFeatureLost`]; the classifications'.
pub(super) fn round_over<T>(
    body: &Body,
    order: Option<&Order>,
    bands: Bands<'_>,
    edges: &[usize],
    normal: impl FnOnce(&Body, &Order) -> Result<T>,
) -> Result<Option<T>> {
    let order = order.cloned().unwrap_or_else(|| body.own_order());
    // first, without a copy: a face the round rolls on that holds more than a plain face's
    // boundary ([`holds_more`]); none, and the blend is made as before
    let Ok(own) = super::each_once(&order.edges, edges) else {
        return Ok(None);
    };
    let inner = crate::session::read_locked(body, |b| {
        own.iter().any(|&e| {
            edge::faces(b, e, None).is_ok_and(|faces| {
                faces
                    .iter()
                    .any(|&f| face_get_boundary_loops(b, f).is_ok_and(|l| holds_more(&l)))
            })
        })
    });
    if !inner {
        return Ok(None);
    }
    // the search may fail where the blend would not: then the blend is made as before
    let Ok((copy, input)) = body.copy_with_order(&order) else {
        return Ok(None);
    };
    let Ok(picks) = super::each_once(&input.edges, edges) else {
        return Ok(None);
    };
    let sizes = match bands {
        Bands::Even(_, sizes) => sizes,
        Bands::Sides(ref distance, _) => std::slice::from_ref(distance),
    };
    let one = sizes.len() == 1;
    let mut picked: Vec<(EdgeId, f64)> = picks
        .iter()
        .enumerate()
        .map(|(i, &e)| {
            (
                e,
                sizes.get(if one { 0 } else { i }).copied().unwrap_or(0.0),
            )
        })
        .collect();
    let islands = crate::session::with_body("blend_band_features", &copy, |k, b| {
        // the band of a chord's round is its circle's; a curvature-continuous round's rails are
        // those of the ball of its radius; a chamfer's lie its distance from the edge
        for (e, size) in &mut picked {
            match bands {
                Bands::Even(super::Blend::Chord, _) => *size = chord_radius(k, b, *e, *size)?,
                Bands::Even(super::Blend::Chamfer, _) => *size = radius_of_width(k, b, *e, *size)?,
                Bands::Even(super::Blend::Round | super::Blend::Curvature, _) => {}
                Bands::Sides(distance, second) => {
                    let other = match second {
                        super::ChamferSecond::Distance(d) => d,
                        super::ChamferSecond::Angle(a) => second_distance(k, b, *e, distance, a)?,
                    };
                    *size = radius_of_width(k, b, *e, distance.max(other))?;
                }
            }
        }
        let found = islands_in_band(k, b, &picked)?;
        Ok((!found.is_empty()).then_some(found))
    });
    let islands = match islands {
        Ok(Some(islands)) => islands,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    // each island watched by its probe: a hole's in its void, a boss's in its material
    let mut watched = Vec::new();
    for island in islands {
        let kind = match copy.classify_point([island.probe.x, island.probe.y, island.probe.z]) {
            Ok(PointClass::Outside) => BandFeatureKind::Hole,
            Ok(PointClass::Inside) => BandFeatureKind::Boss,
            _ => continue,
        };
        watched.push((kind, island));
    }
    if watched.is_empty() {
        return Ok(None);
    }
    // the round as before, on a fresh copy (the search above may have built trims on its own),
    // and how often the body had been opened to change when it was taken
    let (plain, plain_order, seen) = body.copy_counted_with_order(&order)?;
    let made = normal(&plain, &plain_order)?;
    for (kind, island) in &watched {
        // only a probe read on the other side is a loss: one read On, or not read at all
        // (a classification that fails), keeps the round as main makes it
        let now = match plain.classify_point([island.probe.x, island.probe.y, island.probe.z]) {
            Ok(now) => now,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(_) => continue,
        };
        let lost = match kind {
            BandFeatureKind::Hole => now == PointClass::Inside,
            BandFeatureKind::Boss => now == PointClass::Outside,
        };
        if lost {
            return Err(Error::BandFeatureLost {
                kind: *kind,
                at: [island.at.x, island.at.y, island.at.z],
            });
        }
    }
    // the result installed in one step, and only on the body as it was copied
    if !body.take_from_unchanged(&plain, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

#[cfg(test)]
mod tests {
    use solidcore::blend::band_islands::islands_in_band;

    use crate::{Body, BooleanOp, PointClass};

    /// A cylinder of radius 20 and height 10 with a ring groove round its axis, between radii
    /// `inner` and `outer`, 2 deep: the groove's rim reaches into the band of a round of 3 on
    /// the top rim (in to radius 17), and its middle is on the axis, inside the pillar the
    /// groove rings.
    fn grooved(inner: f64, outer: f64) -> Body {
        let cut = |a: Body, b: Body| {
            crate::boolean::boolean(a, b, BooleanOp::Subtract)
                .unwrap()
                .unwrap()
        };
        let ring = cut(
            crate::make_cylinder([0.0, 0.0, 8.0], outer, 5.0).unwrap(),
            crate::make_cylinder([0.0, 0.0, 7.0], inner, 7.0).unwrap(),
        );
        cut(crate::make_cylinder([0.0; 3], 20.0, 10.0).unwrap(), ring)
    }

    /// A ring groove's probe is in the groove, read as a hole: from the groove's floor (the
    /// island's face deepest below the top, not its outer wall, which lies farther from the
    /// rim's middle on the axis), along the floor's normal toward the rim. Neither a step
    /// toward the rim's middle nor one in from the outer wall stays in the groove: both land in
    /// the pillar and read the groove as a boss. A groove 1 wide straddling the band's edge
    /// (16.5 to 17.5), and ones wholly inside the band, 0.5 and 0.3 wide (17.0 to 17.5, 17.2
    /// to 17.5).
    #[test]
    fn a_ring_groove_round_a_pillar_is_watched_in_its_void() {
        for (inner, outer) in [(16.5, 17.5), (17.0, 17.5), (17.2, 17.5)] {
            let b = grooved(inner, outer);
            let rim = crate::pick::edges(&b, &[[-20.0, 0.0, 10.0]], 1e-6)
                .unwrap()
                .unwrap()[0];
            let order = b.own_order();
            let e = order.edges[rim];
            let islands = crate::session::with_body("test", &b, |k, kb| {
                Ok(Some(islands_in_band(k, kb, &[(e, 3.0)])?))
            })
            .unwrap()
            .unwrap();
            assert_eq!(islands.len(), 1, "{inner} to {outer}");
            let p = islands[0].probe;
            // within the groove's radii, squared (ops computes no geometry, even in a test)
            let r2 = p.x * p.x + p.y * p.y;
            assert!(
                r2 > inner * inner && r2 < outer * outer && p.z > 8.0 && p.z < 10.0,
                "{inner} to {outer}: {p:?}"
            );
            assert_eq!(
                b.classify_point([p.x, p.y, p.z]).unwrap(),
                PointClass::Outside,
                "{inner} to {outer}"
            );
        }
    }
}
