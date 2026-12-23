//! Holes and bosses standing inside a round's band (SCX's `kept-hole-in-rim-band-loses-void`,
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
//! reaches, and by more of them round that face's own rim, since a round can cover the middle
//! of a short boss and not its far side (solidcraft#36825). The round is made as before; a probe
//! that changed side means the island, or a piece of it, was lost.
//!
//! A concave edge's chamfer that lost one is made once more with the kernel keeping what stands
//! in the fill ([`with_features_kept_in_fills`]): the boss stands out of it, the hole runs on up
//! through it. Refused only where that does not build either, or still loses one. A round that
//! lost one is refused. A tube lower than the fill, its bore closed at the bottom, is covered with
//! its bore, as before.
//!
//! Watched are rounds of one size along each edge (constant radius, chord length, and
//! curvature-continuous, solidcraft#36692) without setbacks or edge turns, rounds between two
//! setbacks, and chamfers, equal or by two sizes (solidcraft#36808), and only when an island
//! reaches into a band. Every blend that keeps its islands, and every refusal, is as before.

use solidcore::blend::band_islands::{
    chord_radius, holds_more, islands_in_band, BandIsland, BandSize,
};
use solidcore::blend::fillet_executive::session::with_features_kept_in_fills;
use solidcore::query::api_queries::face_get_boundary_loops;
use solidcore::topology::{edge, EdgeId};
use solidcore::{Brep, Kernel};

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

impl BandFeatureKind {
    /// Its name in a message.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Hole => "hole",
            Self::Boss => "boss",
        }
    }
}

thread_local! {
    /// [`with_losses_unread`] is running on this thread.
    static LOSSES_UNREAD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// `f`, with no blend it makes read for a hole or a boss lost from its bands. For a blend that is
/// a step of a construction ([`super::carry_on()`]) which puts back what the step loses: the
/// caller reads the finished body instead ([`lost_beside`]).
pub fn with_losses_unread<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            LOSSES_UNREAD.with(|c| c.set(before));
        }
    }
    let _restore = Restore(LOSSES_UNREAD.with(|c| c.replace(true)));
    f()
}

/// The hole or boss of `body` beside its edge `edge` (an index in `order.edges`) that `made`,
/// `body` with that edge blended, lost, or lost a piece of: its kind and the middle of its rim.
/// Watched are those within `reach` of the edge, read as [`round_over`] reads them. `None` where
/// none is lost, or none can be read.
///
/// # Errors
/// A cancellation, and running out of fuel.
pub fn lost_beside(
    body: &Body,
    order: &Order,
    edge: usize,
    reach: f64,
    made: &Body,
) -> Result<Option<(BandFeatureKind, [f64; 3])>> {
    let Ok((copy, input)) = body.copy_with_order(order) else {
        return Ok(None);
    };
    let Some(&e) = input.edges.get(edge) else {
        return Ok(None);
    };
    let islands = crate::session::with_body("blend_band_features", &copy, |k, b| {
        let mut picked = Vec::new();
        for kind in [super::Blend::Round, super::Blend::Chamfer] {
            let bands = round_bands(k, b, kind, &[e], &[reach])?;
            picked.extend(bands.into_iter().map(|band| (e, band)));
        }
        islands_in_band(k, b, &picked).map(Some)
    });
    let islands = match islands {
        Ok(Some(islands)) => islands,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    let watched = watch(&copy, islands)?;
    let covered = covered(made, &watched)?;
    Ok(first_lost(made, &watched, &covered)?.map(|w| (w.kind, [w.at.x, w.at.y, w.at.z])))
}

/// The sizes [`round_over`] reads the bands of a round of `kind` from: `sizes` one for every
/// edge or one each, a radius or a chord's width.
pub(super) fn round_bands(
    k: &Kernel,
    b: &mut Brep,
    kind: super::Blend,
    picks: &[EdgeId],
    sizes: &[f64],
) -> solidcore::Result<Vec<BandSize>> {
    let one = sizes.len() == 1;
    let mut bands = Vec::with_capacity(picks.len());
    for (i, &e) in picks.iter().enumerate() {
        let size = sizes.get(if one { 0 } else { i }).copied().unwrap_or(0.0);
        bands.push(match kind {
            // the band of a chord's round is its circle's; a curvature-continuous round's rails
            // are those of the ball of its radius
            super::Blend::Chord => BandSize::Radius(chord_radius(k, b, e, size)?),
            super::Blend::Round | super::Blend::Curvature => BandSize::Radius(size),
            // equal setbacks: either face is the first
            super::Blend::Chamfer => {
                let first = edge::faces(b, e, None)?.first().copied().ok_or_else(|| {
                    solidcore::SolidError::invalid_input(
                        "blend_band_features",
                        "the edge has no face",
                    )
                })?;
                BandSize::Setbacks(super::ChamferSize::Distances([size, size]), first)
            }
        });
    }
    Ok(bands)
}

/// A blend of `edges` (indices in `order.edges`, or in `body`'s own list with no order), its
/// bands as `bands` reads them for the picked edges on a copy of the body (given with its
/// order), refused where it would lose a hole or a boss inside them ([`self`]): `None`
/// when no island reaches into a band, for the caller to blend as before. `chamfer` says how a
/// refusal names the blend.
///
/// Where one does, each island's probes are classified against the body (a hole's in its void,
/// a boss's in its material; an island whose first probe reads otherwise is not watched, nor is
/// any other probe that reads otherwise than the first), the blend is made as before on a copy
/// (`normal`, given the copy and its order), and the probes are classified again. An island with
/// a probe read on the other side was lost, or a piece of it. In a fill a chamfer is then made
/// again keeping it; if that is refused, or loses one too, or the band is a convex edge's, the
/// blend is refused ([`Error::BandFeatureLost`]) and the body left as it was. A probe read On,
/// or one that cannot be read, keeps the blend as main makes it. Otherwise the blend stands, its
/// refusal included, and `body` holds it, installed only if nothing changed it meanwhile
/// ([`Error::ChangedMeanwhile`]).
///
/// # Errors
/// Those of `normal`; [`Error::BandFeatureLost`], [`Error::ChamferFeatureLost`]; the
/// classifications'.
pub(super) fn round_over<T>(
    body: &Body,
    order: Option<&Order>,
    edges: &[usize],
    chamfer: bool,
    bands: impl FnOnce(
        &Kernel,
        &mut Brep,
        &Order,
        &[EdgeId],
    ) -> solidcore::Result<Option<Vec<BandSize>>>,
    normal: impl Fn(&Body, &Order) -> Result<T>,
) -> Result<Option<T>> {
    if LOSSES_UNREAD.with(std::cell::Cell::get) {
        return Ok(None);
    }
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
        let Some(bands) = bands(k, b, &input, &picks)? else {
            return Ok(None);
        };
        let picked: Vec<(EdgeId, BandSize)> = picks.iter().copied().zip(bands).collect();
        let found = islands_in_band(k, b, &picked)?;
        Ok((!found.is_empty()).then_some(found))
    });
    let islands = match islands {
        Ok(Some(islands)) => islands,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    let watched = watch(&copy, islands)?;
    if watched.is_empty() {
        return Ok(None);
    }
    // the round as before, on a fresh copy (the search above may have built trims on its own),
    // and how often the body had been opened to change when it was taken
    let (plain, plain_order, seen) = body.copy_counted_with_order(&order)?;
    let made = normal(&plain, &plain_order)?;
    let covers = if chamfer {
        covered(&plain, &watched)?
    } else {
        Vec::new()
    };
    let Some(lost) = first_lost(&plain, &watched, &covers)? else {
        return install(body, &plain, seen, made);
    };
    // the chamfer once more with what stands in a fill kept: only what the blend above loses gets
    // here, so nothing it builds right is made another way
    if chamfer && watched.iter().any(|w| w.fills) {
        let (kept, kept_order, seen) = body.copy_counted_with_order(&order)?;
        match with_features_kept_in_fills(|| normal(&kept, &kept_order)) {
            Ok(made) => {
                // what the chamfer covers it covers still: the kernel leaves the space over a pin
                // or a tube that stands lower than the fill empty
                let still = covered(&kept, &watched)?;
                let opened = covers.iter().zip(&still).any(|(was, now)| *was && !now);
                if !opened && first_lost(&kept, &watched, &covers)?.is_none() {
                    return install(body, &kept, seen, made);
                }
            }
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                return Err(e);
            }
            // the loss is the refusal, not why it could not be kept
            Err(_) => {}
        }
    }
    let (kind, at) = (lost.kind, [lost.at.x, lost.at.y, lost.at.z]);
    Err(if chamfer {
        Error::ChamferFeatureLost { kind, at }
    } else {
        Error::BandFeatureLost { kind, at }
    })
}

/// A probe of an island in a band, the side it is on before the blend, and the middle of the
/// island's rim.
struct Watched {
    kind: BandFeatureKind,
    at: solidcore::math::Point3,
    probe: solidcore::math::Point3,
    fills: bool,
    /// A point a little over a pin's or a tube's top ([`BandIsland::over`]).
    over: Option<solidcore::math::Point3>,
}

/// The probes of `islands` in `body` as it comes in: a hole's in its void, a boss's in its
/// material.
///
/// # Errors
/// A classification's cancellation, and running out of fuel.
fn watch(body: &Body, islands: Vec<BandIsland>) -> Result<Vec<Watched>> {
    // all are read in one call: the body is prepared for classifying once, not once a probe
    let asked: Vec<[f64; 3]> = islands
        .iter()
        .flat_map(|i| std::iter::once(&i.probe).chain(&i.around))
        .map(|p| [p.x, p.y, p.z])
        .collect();
    let mut read = match body.classify_points(&asked) {
        Ok(read) => read.into_iter(),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => return Ok(Vec::new()),
    };
    let mut watched = Vec::new();
    for island in islands {
        let (at, fills, over) = (island.at, island.fills, island.over);
        let first = read.next();
        let around: Vec<_> = read.by_ref().take(island.around.len()).collect();
        let kind = match first {
            Some(Ok(PointClass::Outside)) => BandFeatureKind::Hole,
            Some(Ok(PointClass::Inside)) => BandFeatureKind::Boss,
            Some(Err(e @ (Error::Cancelled | Error::OutOfFuel { .. }))) => return Err(e),
            _ => continue,
        };
        watched.push(Watched {
            kind,
            at,
            probe: island.probe,
            fills,
            over,
        });
        for (probe, side) in island.around.into_iter().zip(around) {
            let same = match side {
                Ok(PointClass::Outside) => kind == BandFeatureKind::Hole,
                Ok(PointClass::Inside) => kind == BandFeatureKind::Boss,
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                Ok(_) | Err(_) => false,
            };
            if same {
                watched.push(Watched {
                    kind,
                    at,
                    probe,
                    fills,
                    over,
                });
            }
        }
    }
    Ok(watched)
}

/// Which of `watched` `made` has material over ([`Watched::over`]) in a fill: a pin or a tube that
/// stands lower than the blend beside it. One that cannot be read is taken as not covered.
///
/// # Errors
/// A classification's cancellation, and running out of fuel.
fn covered(made: &Body, watched: &[Watched]) -> Result<Vec<bool>> {
    let over: Vec<(usize, [f64; 3])> = watched
        .iter()
        .enumerate()
        .filter(|(_, w)| w.fills)
        .filter_map(|(i, w)| w.over.map(|p| (i, [p.x, p.y, p.z])))
        .collect();
    let mut covered = vec![false; watched.len()];
    if over.is_empty() {
        return Ok(covered);
    }
    let asked: Vec<[f64; 3]> = over.iter().map(|&(_, p)| p).collect();
    let read = match made.classify_points(&asked) {
        Ok(read) => read,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => return Ok(covered),
    };
    for ((i, _), now) in over.into_iter().zip(read) {
        match now {
            Ok(now) => {
                if let Some(c) = covered.get_mut(i) {
                    *c = now == PointClass::Inside;
                }
            }
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(_) => {}
        }
    }
    Ok(covered)
}

/// The first of `watched` whose probe `made` has on the other side. A tube's bore whose end is
/// `covered` ([`covered()`]) is closed with it, not lost.
///
/// # Errors
/// A classification's cancellation, and running out of fuel.
fn first_lost<'a>(
    made: &Body,
    watched: &'a [Watched],
    covered: &[bool],
) -> Result<Option<&'a Watched>> {
    let asked: Vec<[f64; 3]> = watched
        .iter()
        .map(|w| [w.probe.x, w.probe.y, w.probe.z])
        .collect();
    // only a probe read on the other side is a loss: one read On, or not read at all (a
    // classification that fails), keeps the round as main makes it
    let read = match made.classify_points(&asked) {
        Ok(read) => read,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => Vec::new(),
    };
    for (i, (w, now)) in watched.iter().zip(read).enumerate() {
        let now = match now {
            Ok(now) => now,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(_) => continue,
        };
        let lost = match w.kind {
            BandFeatureKind::Hole => {
                now == PointClass::Inside && !covered.get(i).copied().unwrap_or(false)
            }
            BandFeatureKind::Boss => now == PointClass::Outside,
        };
        if lost {
            return Ok(Some(w));
        }
    }
    Ok(None)
}

/// `body` given `made`'s result in one step, and only while it is as it was copied.
fn install<T>(body: &Body, made: &Body, seen: u64, result: T) -> Result<Option<T>> {
    if !body.take_from_unchanged(made, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(result))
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
