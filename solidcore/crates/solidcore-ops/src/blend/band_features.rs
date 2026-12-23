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
//! Only rounds of one size along each edge (constant radius, chord length, and
//! curvature-continuous, solidcraft#36692) without setbacks or edge turns are watched, and only
//! when an island reaches into a band. Every round that keeps its islands, and every refusal, is as before.

use solidcore::blend::band_islands::{chord_radius, holds_more, islands_in_band};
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

/// Points of a boss.
type Points = Vec<[f64; 3]>;

/// The pieces of bosses the rounds of [`noting_pieces`] would remove.
#[derive(Default)]
struct Pieces {
    /// Whether such a round is made all the same.
    let_go: bool,
    /// Points along the rim of each boss that would lose a piece.
    rims: Vec<Points>,
}

thread_local! {
    static PIECES: std::cell::Cell<Option<Pieces>> = const { std::cell::Cell::new(None) };
}

/// Whether [`noting_pieces`] makes rounds that remove a piece of a boss.
fn letting_go() -> bool {
    PIECES.with(|p| {
        let noting = p.take();
        let letting_go = noting.as_ref().is_some_and(|n| n.let_go);
        p.set(noting);
        letting_go
    })
}

/// `blend`, whose rounds are made on a body with a face carried on as a slab ([`super::carry_on`]),
/// and points along the rim of each boss a round of it would remove a piece of, whose probe by
/// the middle of its top stays in material. Such a round is refused as ever; with `let_go` it is
/// made, for the caller to judge, and the rims of the bosses it covers a part of are noted too: what it
/// adds over a boss that stands on the face is not kept either.
pub(super) fn noting_pieces<R>(let_go: bool, blend: impl FnOnce() -> R) -> (R, Vec<Points>) {
    /// What was noted before, put back on drop.
    struct Restore(Option<Pieces>);
    impl Drop for Restore {
        fn drop(&mut self) {
            PIECES.with(|p| p.set(self.0.take()));
        }
    }
    let noting = Pieces {
        let_go,
        rims: Vec::new(),
    };
    let _restore = Restore(PIECES.with(|p| p.replace(Some(noting))));
    let made = blend();
    let noted = PIECES.with(std::cell::Cell::take).unwrap_or_default();
    (made, noted.rims)
}

/// Notes a boss that would lose a piece, by the points `rim` along its rim, where
/// [`noting_pieces`] asks: whether the round is made all the same.
fn let_go(rim: &[[f64; 3]]) -> bool {
    PIECES.with(|p| {
        let Some(mut noting) = p.take() else {
            return false;
        };
        noting.rims.push(rim.to_vec());
        let let_go = noting.let_go;
        p.set(Some(noting));
        let_go
    })
}

/// A round of `edges` (indices in `order.edges`, or in `body`'s own list with no order) at
/// `sizes` (as `kind` reads them: a radius, or a chord's width), refused where it would lose a hole or a boss inside its bands ([`self`]): `None`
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
pub(super) fn round_over(
    body: &Body,
    order: Option<&Order>,
    kind: super::Blend,
    edges: &[usize],
    sizes: &[f64],
    normal: impl FnOnce(&Body, &Order) -> Result<super::Blended>,
) -> Result<Option<super::Blended>> {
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
        // those of the ball of its radius
        if kind == super::Blend::Chord {
            for (e, size) in &mut picked {
                *size = chord_radius(k, b, *e, *size)?;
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
    let letting_go = letting_go();
    let mut bosses: Vec<(Points, Points)> = Vec::new();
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
        watched.push((kind, island.at, None));
        probes.push([island.probe.x, island.probe.y, island.probe.z]);
        let rim = (kind == BandFeatureKind::Boss).then(|| {
            let rim: Points = island.rim.iter().map(|p| [p.x, p.y, p.z]).collect();
            std::rc::Rc::new(rim)
        });
        if let Some(rim) = rim.as_ref().filter(|_| letting_go) {
            let over = island.over().iter().map(|p| [p.x, p.y, p.z]).collect();
            bosses.push((rim.to_vec(), over));
        }
        for (probe, side) in island.around.iter().zip(around) {
            let same = match side {
                Ok(PointClass::Outside) => kind == BandFeatureKind::Hole,
                Ok(PointClass::Inside) => kind == BandFeatureKind::Boss,
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                Ok(_) | Err(_) => false,
            };
            if same {
                watched.push((kind, island.at, rim.clone()));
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
    for ((kind, at, rim), now) in watched.iter().zip(read) {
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
            if rim.as_ref().is_some_and(|rim| let_go(rim)) {
                continue;
            }
            return Err(Error::BandFeatureLost {
                kind: *kind,
                at: [at.x, at.y, at.z],
            });
        }
    }
    for (rim, over) in &bosses {
        if covered(&copy, &plain, over)? {
            let_go(rim);
        }
    }
    // the result installed in one step, and only on the body as it was copied
    if !body.take_from_unchanged(&plain, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

/// Whether one of `points` outside `before` is in the material of `after`, or that cannot be read.
fn covered(before: &Body, after: &Body, points: &[[f64; 3]]) -> Result<bool> {
    let read = |body: &Body| match body.classify_points(points) {
        Ok(read) => Ok(read),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Err(_) => Ok(Vec::new()),
    };
    let (was, now) = (read(before)?, read(after)?);
    if was.len() != points.len() || now.len() != points.len() {
        return Ok(true);
    }
    for (was, now) in was.into_iter().zip(now) {
        match (was, now) {
            (Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })), _)
            | (_, Err(e @ (Error::Cancelled | Error::OutOfFuel { .. }))) => return Err(e),
            (Ok(PointClass::Outside), Ok(PointClass::Inside)) | (Err(_), _) | (_, Err(_)) => {
                return Ok(true);
            }
            _ => {}
        }
    }
    Ok(false)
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
