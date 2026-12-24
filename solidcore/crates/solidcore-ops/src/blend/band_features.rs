//! Holes and bosses standing inside a round's or a chamfer's band (SCX's
//! `kept-hole-in-rim-band-loses-void`, `concave-band-boss-lost`, `concave-fill-hole-filled`;
//! solidcraft#33635, #33636, #33637): a safety net until the kernel keeps them.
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
//! reaches, and by more of them round that face's own rim, since a round can cover the middle
//! of a short boss and not its far side (solidcraft#36825). The round is made as before; a probe
//! that changed side means the island, or a piece of it, was lost.
//!
//! Only blends of one size along each edge without setbacks or edge turns are watched (rounds of
//! constant radius, of a chord length, and curvature-continuous ones, solidcraft#36692; chamfers
//! by one distance, by two, and by a distance and an angle), and only when an island reaches into
//! a band. Every blend that keeps its islands, and every refusal, is as before.
//!
//! A chamfer made on a body that only stands in for the asked one, of which a part is kept, may
//! fill a hole there that the finished part keeps open. Its caller reads the finished part
//! instead ([`holes_read_when_finished`]).

use solidcore::blend::band_islands::{
    chamfer_radius, chamfer_second, chord_radius, holds_more, islands_in_band,
};
use solidcore::query::api_queries::face_get_boundary_loops;
use solidcore::topology::{edge, EdgeId};
use solidcore::{Brep, Kernel};

use crate::body::Body;
use crate::{Error, Order, PointClass, Result};

thread_local! {
    /// How many chamfers this thread has refused for a hole ([`holes_refused`]).
    static HOLES_REFUSED: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// [`holes_read_when_finished`] is running on this thread.
    static HOLES_READ_LATER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// How many chamfers this thread has refused because they would fill a hole inside their band (a
/// count that only grows): a caller that sees it unchanged across a refused chamfer knows that
/// no hole was the reason.
pub(super) fn holes_refused() -> u64 {
    HOLES_REFUSED.with(std::cell::Cell::get)
}

/// `f`, with the chamfers it makes on this thread not refused for a hole they fill, for a caller
/// that keeps only a part of what they add and reads there whether a hole is filled. A boss is
/// watched as ever, and so is all a round would lose.
pub(super) fn holes_read_when_finished<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            HOLES_READ_LATER.with(|c| c.set(before));
        }
    }
    let _restore = Restore(HOLES_READ_LATER.with(|c| c.replace(true)));
    f()
}

/// What a feature inside a round's band is ([`Error::BandFeatureLost`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BandFeatureKind {
    /// A hole or pocket: the void it makes in the part.
    Hole,
    /// A boss or rib: material standing on the face.
    Boss,
}

/// The sizes of a watched blend, which its bands are read from.
#[derive(Clone, Copy)]
pub(super) enum Sizes<'a> {
    /// [`super::blend`]'s: a radius, a chord's width or a chamfer's distance as the kind reads
    /// it, one for every edge or one an edge.
    Blend(super::Blend, &'a [f64]),
    /// [`super::chamfer_sides`]' distance along one face, and its second size.
    Sides(f64, super::ChamferSecond),
}

impl Sizes<'_> {
    /// Whether they are a chamfer's.
    fn of_chamfer(self) -> bool {
        matches!(
            self,
            Sizes::Blend(super::Blend::Chamfer, _) | Sizes::Sides(..)
        )
    }

    /// The radius of the round whose band on edge `e` of `b`, the `i`th picked, is as wide as
    /// this blend's: of a chamfer's two sides, the wider one's.
    fn radius(self, k: &Kernel, b: &mut Brep, i: usize, e: EdgeId) -> solidcore::Result<f64> {
        match self {
            Sizes::Blend(kind, sizes) => {
                let i = if sizes.len() == 1 { 0 } else { i };
                let size = sizes.get(i).copied().unwrap_or(0.0);
                match kind {
                    super::Blend::Chord => chord_radius(k, b, e, size),
                    super::Blend::Chamfer => chamfer_radius(k, b, e, size),
                    // a curvature-continuous round's rails are those of the ball of its radius
                    super::Blend::Round | super::Blend::Curvature => Ok(size),
                }
            }
            Sizes::Sides(first, second) => {
                let second = match second {
                    super::ChamferSecond::Distance(d) => d,
                    super::ChamferSecond::Angle(a) => chamfer_second(k, b, e, first, a)?,
                };
                chamfer_radius(k, b, e, first.max(second))
            }
        }
    }
}

/// A blend of `edges` (indices in `order.edges`, or in `body`'s own list with no order) at
/// `sizes`, refused where it would lose a hole or a boss inside its bands ([`self`]): `None`
/// when no island reaches into a band, for the caller to blend as before.
///
/// Where one does, each island's probes are classified against the body (a hole's in its void,
/// a boss's in its material; an island whose first probe reads otherwise is not watched, nor is
/// any other probe that reads otherwise than the first), the round is made as before on a copy
/// (`normal`, given the copy and its order), and the probes are classified again. An island with
/// a probe read on the other side was lost, or a piece of it: the round is refused
/// ([`Error::BandFeatureLost`]) and the body left as it was. A probe read On, or one that cannot
/// be read, keeps the round as main makes it. Otherwise the round stands, its refusal included,
/// and `body` holds it, installed only if nothing changed it meanwhile
/// ([`Error::ChangedMeanwhile`]).
///
/// # Errors
/// Those of `normal`; [`Error::BandFeatureLost`]; the classifications'.
pub(super) fn blend_over<T>(
    body: &Body,
    order: Option<&Order>,
    edges: &[usize],
    sizes: Sizes<'_>,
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
    let islands = crate::session::with_body("blend_band_features", &copy, |k, b| {
        let mut picked: Vec<(EdgeId, f64)> = Vec::new();
        for (i, &e) in picks.iter().enumerate() {
            picked.push((e, sizes.radius(k, b, i, e)?));
        }
        let found = islands_in_band(k, b, &picked)?;
        Ok((!found.is_empty()).then_some(found))
    });
    let islands = match islands {
        Ok(Some(islands)) => islands,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    // each island watched by its probes: a hole's in its void, a boss's in its material. All are
    // read in one call: the body is prepared for classifying once, not once a probe
    let asked: Vec<[f64; 3]> = islands
        .iter()
        .flat_map(|i| std::iter::once(&i.probe).chain(&i.around))
        .map(|p| [p.x, p.y, p.z])
        .collect();
    let mut read = match copy.classify_points(&asked) {
        Ok(read) => read.into_iter(),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => return Ok(None),
    };
    let holes_later = sizes.of_chamfer() && HOLES_READ_LATER.with(std::cell::Cell::get);
    let mut watched = Vec::new();
    let mut probes: Vec<[f64; 3]> = Vec::new();
    for island in islands {
        let first = read.next();
        let around: Vec<_> = read.by_ref().take(island.around.len()).collect();
        let kind = match first {
            Some(Ok(PointClass::Outside)) => BandFeatureKind::Hole,
            Some(Ok(PointClass::Inside)) => BandFeatureKind::Boss,
            Some(Err(e @ (Error::Cancelled | Error::OutOfFuel { .. }))) => return Err(e),
            _ => continue,
        };
        if holes_later && kind == BandFeatureKind::Hole {
            continue;
        }
        watched.push((kind, island.at));
        probes.push([island.probe.x, island.probe.y, island.probe.z]);
        for (probe, side) in island.around.iter().zip(around) {
            let same = match side {
                Ok(PointClass::Outside) => kind == BandFeatureKind::Hole,
                Ok(PointClass::Inside) => kind == BandFeatureKind::Boss,
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                Ok(_) | Err(_) => false,
            };
            if same {
                watched.push((kind, island.at));
                probes.push([probe.x, probe.y, probe.z]);
            }
        }
    }
    if watched.is_empty() {
        return Ok(None);
    }
    // the round as before, on a fresh copy (the search above may have built trims on its own),
    // and how often the body had been opened to change when it was taken
    let (plain, plain_order, seen) = body.copy_counted_with_order(&order)?;
    let made = normal(&plain, &plain_order)?;
    // only a probe read on the other side is a loss: one read On, or not read at all (a
    // classification that fails), keeps the round as main makes it
    let read = match plain.classify_points(&probes) {
        Ok(read) => read,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => Vec::new(),
    };
    for ((kind, at), now) in watched.iter().zip(read) {
        let now = match now {
            Ok(now) => now,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(_) => continue,
        };
        let lost = match kind {
            BandFeatureKind::Hole => now == PointClass::Inside,
            BandFeatureKind::Boss => now == PointClass::Outside,
        };
        if lost {
            if sizes.of_chamfer() && *kind == BandFeatureKind::Hole {
                HOLES_REFUSED.with(|c| c.set(c.get().wrapping_add(1)));
            }
            return Err(Error::BandFeatureLost {
                kind: *kind,
                at: [at.x, at.y, at.z],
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
