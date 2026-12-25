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
//! reaches. The round is made as before; a probe that changed side means the island was lost.
//!
//! An island on a face the round's faces run on into smoothly, as far as its band reaches, is
//! watched too: the round rolls on over that face ([`islands_rolled_onto`], solidcraft#38739).
//!
//! A round of concave edges watches a solid boss by more probes round its far face's own rim, on
//! it and a little inside, since it can cover the middle of a short boss and not its far side
//! (solidcraft#36825). Such a round only adds material, so where one of those reads outside
//! afterwards, the body as it was is joined to the rounded one, which gives the piece back
//! (solidcraft#38335). The joined body is held to the blend's own result contract.
//!
//! Only rounds of one size along each edge (constant radius, chord length, and
//! curvature-continuous, solidcraft#36692) without setbacks or edge turns are watched, and only
//! when an island reaches into a band. Every round that keeps its islands, and every refusal, is as before.

use solidcore::blend::band_islands::{
    chord_radius, holds_more, islands_in_band, islands_rolled_onto, may_roll_onto_islands,
};
use solidcore::blend::fillet_solver::p5::is_concave_edge;
use solidcore::geom::attribute::{Attribute, AttributeHandle, Behavior};
use solidcore::query::api_queries::face_get_boundary_loops;
use solidcore::topology::{edge, EdgeId};
use solidcore::{EntityRef, Point3};

use super::{BlendOptions, TurnMade, TURN_MADE_ID};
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

thread_local! {
    /// What [`band_features_lost`] gives.
    static LOST: std::cell::RefCell<Vec<[f64; 3]>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Where the holes and bosses stand (the middle of each one's rim) that the last round of this
/// thread refused with [`Error::BandFeatureLost`] would have removed: all of them, where the
/// error names one.
#[must_use]
pub fn band_features_lost() -> Vec<[f64; 3]> {
    LOST.with(|l| l.borrow().clone())
}

/// A round of `edges` (indices in `order.edges`, or in `body`'s own list with no order) at
/// `sizes` (as `kind` reads them: a radius, or a chord's width), refused where it would lose a hole or a boss inside its bands ([`self`]): `None`
/// when no island reaches into a band, for the caller to blend as before.
///
/// Where one does, each island's probe is classified against the body (a hole's in its void,
/// a boss's in its material; an island whose probe reads otherwise is not watched), the round
/// is made as before on a copy (`normal`, given the copy and its order), and the probes are
/// classified again. An island whose first probe is read on the other side was lost: the round is
/// refused ([`Error::BandFeatureLost`]) and the body left as it was. A boss that lost only a
/// piece, seen by its other probes, gets it back ([`self`]), and is refused the same way where
/// that join fails. A probe read On, or one that cannot be read, keeps the round as main makes
/// it. Otherwise the round stands, its refusal included, and `body` holds it, installed only if
/// nothing changed it since the search began ([`Error::ChangedMeanwhile`]).
///
/// # Errors
/// Those of `normal`; [`Error::BandFeatureLost`]; the classifications'.
pub(super) fn round_over(
    body: &Body,
    order: Option<&Order>,
    kind: super::Blend,
    edges: &[usize],
    sizes: &[f64],
    options: BlendOptions,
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
            }) || may_roll_onto_islands(b, e).unwrap_or(false)
        })
    });
    if !inner {
        return Ok(None);
    }
    // the search may fail where the blend would not: then the blend is made as before
    let Ok((copy, input, searched)) = body.copy_counted_with_order(&order) else {
        return Ok(None);
    };
    #[cfg(test)]
    if let Some(edit) = AFTER_SEARCH_COPY.with(std::cell::Cell::take) {
        edit(body);
    }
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
        // (an edge that cannot be read is taken as not concave: nothing is given back)
        let concave = picked
            .iter()
            .all(|&(e, _)| is_concave_edge(k, b, e).unwrap_or(false));
        let mut found = islands_in_band(k, b, &picked)?;
        found.extend(islands_rolled_onto(k, b, &picked, &found)?);
        Ok((!found.is_empty()).then_some((found, concave)))
    });
    let (islands, concave) = match islands {
        Ok(Some(found)) => found,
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
    // (kind, the island's rim's middle, whether this is its first probe)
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
        watched.push((kind, island.at, true));
        probes.push([island.probe.x, island.probe.y, island.probe.z]);
        if !concave || kind != BandFeatureKind::Boss {
            continue;
        }
        for (probe, side) in island.around.iter().zip(around) {
            match side {
                // (one on the rim reads On, and a round that only adds never leaves it outside)
                Ok(PointClass::Inside | PointClass::OnBoundary) => {
                    watched.push((kind, island.at, false));
                    probes.push([probe.x, probe.y, probe.z]);
                }
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                Ok(_) | Err(_) => {}
            }
        }
    }
    if watched.is_empty() {
        return Ok(None);
    }
    // the round as before, on a fresh copy (the search above may have built trims on its own),
    // and how often the body had been opened to change when it was taken
    let (plain, plain_order, seen) = body.copy_counted_with_order(&order)?;
    // the probes, and what is given back below, are the searched copy's: of the same body only
    if seen != searched {
        return Err(Error::ChangedMeanwhile);
    }
    let mut made = normal(&plain, &plain_order)?;
    // only a probe read on the other side is a loss: one read On, or not read at all (a
    // classification that fails), keeps the round as main makes it
    let lost = |of: &Body| -> Result<Vec<(BandFeatureKind, Point3, bool)>> {
        let read = match of.classify_points(&probes) {
            Ok(read) => read,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(_) => Vec::new(),
        };
        let mut lost = Vec::new();
        for (&(kind, at, first), now) in watched.iter().zip(read) {
            let other = match kind {
                BandFeatureKind::Hole => PointClass::Inside,
                BandFeatureKind::Boss => PointClass::Outside,
            };
            match now {
                Ok(now) if now == other => lost.push((kind, at, first)),
                Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
                Ok(_) | Err(_) => {}
            }
        }
        Ok(lost)
    };
    let gone = lost(&plain)?;
    let refused = |kind, at: Point3| {
        LOST.with(|l| {
            l.replace(
                gone.iter()
                    .map(|&(_, at, _)| [at.x, at.y, at.z])
                    .collect::<Vec<_>>(),
            )
        });
        Error::BandFeatureLost {
            kind,
            at: [at.x, at.y, at.z],
        }
    };
    if let Some(&(kind, at, _)) = gone.iter().find(|&&(_, _, first)| first) {
        return Err(refused(kind, at));
    }
    // a boss that lost only a piece gets it back, or the round is refused
    let plain = match gone.first() {
        None => plain,
        Some(&(kind, at, _)) => match give_back(&copy, &plain, &mut made.made, options)? {
            Some(joined) if lost(&joined)?.is_empty() => joined,
            _ => return Err(refused(kind, at)),
        },
    };
    // the result installed in one step, and only on the body as it was copied
    if !body.take_from_unchanged(&plain, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

/// Whether `joined`, the union of `parts`, has more volume than each of them, as it must where each
/// holds some material that the other lacks: the round its fill, the body before it the piece
/// given back: a join that came back without either is no union, though every probe of the pin
/// may still read inside. `false` too
/// where a volume cannot be measured. A loss smaller than the piece given back is not seen.
///
/// # Errors
/// Those of a cancelled measurement, or one out of fuel.
fn holds_more_than_each(joined: &Body, parts: [&Body; 2]) -> Result<bool> {
    let volume = |b: &Body| match b.volume(1e-9) {
        Ok(v) => Ok(Some(v)),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Err(_) => Ok(None),
    };
    let Some(whole) = volume(joined)? else {
        return Ok(false);
    };
    for part in parts {
        if volume(part)?.is_none_or(|v| v >= whole) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `rounded` with what it lost of `before`, a body a round of concave edges was made from,
/// joined back to it. `made`, the round's faces by index in `rounded`'s list, is rewritten for
/// the joined body. `None` where the join fails, gives another number of solids, gives a body no
/// larger than each of the two ([`holds_more_than_each`]), or gives one that is not what a blend of `before` under `options` must be ([`super::done`]): the round
/// passed that before the join, which changed it.
fn give_back(
    before: &Body,
    rounded: &Body,
    made: &mut Vec<usize>,
    options: BlendOptions,
) -> Result<Option<Body>> {
    // the round's faces marked, to find them again after the join
    crate::session::with_body("blend_band_features", rounded, |_, b| {
        let faces = b.face_list().to_vec();
        for &f in made.iter().filter_map(|&i| faces.get(i)) {
            b.add_attribute(
                EntityRef::Face(f),
                Attribute::application(TURN_MADE_ID, Behavior::Copy, TurnMade),
            )?;
        }
        Ok(())
    })?;
    let joined = match crate::boolean::union_copies(before, rounded) {
        Ok(Some(joined)) => joined,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    if joined.solid_count()? != rounded.solid_count()?
        || !holds_more_than_each(&joined, [rounded, before])?
    {
        return Ok(None);
    }
    let marked = crate::session::with_body("blend_band_features", &joined, |_, b| {
        let mut found = Vec::new();
        for (i, f) in b.face_list().to_vec().into_iter().enumerate() {
            let marks: Vec<AttributeHandle> = b
                .entity_attributes(EntityRef::Face(f))
                .iter()
                .filter(|(_, a)| a.attribute_id() == TURN_MADE_ID)
                .map(|&(h, _)| h)
                .collect();
            if !marks.is_empty() {
                found.push(i);
            }
            for h in marks {
                b.remove_attribute(EntityRef::Face(f), h)?;
            }
        }
        Ok(found)
    })?;
    // a face that lies on the body as it was is not the round's, whatever mark the join left on
    // it: a round that only adds material has its faces outside that body
    let order = joined.own_order();
    let mut own = Vec::new();
    for i in marked {
        if before.classify_point(joined.face_internal_point(&order, i)?)? == PointClass::Outside {
            own.push(i);
        }
    }
    *made = own;
    let expect = crate::session::with_body("blend_band_features", before, |k, b| {
        Ok(Ok::<_, Error>(
            super::blend_expect(k, b, options.contract)?.judged_by(options.judge),
        ))
    })??;
    let kept = crate::session::with_body("blend_band_features", &joined, |k, b| {
        super::done(k, b, expect, options.contract)
    })?;
    Ok(kept.is_ok().then_some(joined))
}

#[cfg(test)]
thread_local! {
    /// An edit of the body made once, right after [`round_over`] took the copy it searches, as
    /// another thread's could be (unit tests only).
    static AFTER_SEARCH_COPY: std::cell::Cell<Option<fn(&Body)>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
mod tests {
    use solidcore::blend::band_islands::islands_in_band;

    use super::{round_over, AFTER_SEARCH_COPY};
    use crate::blend::{Blend, BlendOptions, Blended};
    use crate::{Body, BooleanOp, Error, PointClass};

    /// An edit between the copy the bosses are searched on and the one the round is made on is
    /// not undone by what is given back from the first: the round is refused for it, before it
    /// is made. A step's foot with a boss 0.6 high beside it, inside the band of a round of 3.
    #[test]
    fn an_edit_after_the_search_copy_refuses_the_round() {
        let join = |a: Body, b: Body| {
            crate::boolean::boolean(a, b, BooleanOp::Union)
                .unwrap()
                .unwrap()
        };
        let step = join(
            crate::make_box([0.0; 3], [40.0, 30.0, 20.0]).unwrap(),
            crate::make_box([0.0, 0.0, 20.0], [40.0, 10.0, 10.0]).unwrap(),
        );
        let b = join(
            step,
            crate::make_cylinder([20.0, 11.0, 20.0], 0.5, 0.6).unwrap(),
        );
        let foot = crate::pick::edges(&b, &[[5.0, 10.0, 20.0]], 1e-6)
            .unwrap()
            .unwrap()[0];
        // (a round that changes nothing: what is tested comes before it)
        let round = |b: &Body| {
            round_over(
                b,
                None,
                Blend::Round,
                &[foot],
                &[3.0],
                BlendOptions::default(),
                |_, _| Ok(Blended::default()),
            )
        };
        assert_eq!(
            round(&b),
            Ok(Some(Blended::default())),
            "the boss is watched"
        );
        AFTER_SEARCH_COPY.with(|c| {
            c.set(Some(|b| {
                crate::session::with_body("the other edit", b, |_, _| Ok(())).unwrap();
            }));
        });
        let before = b.edits_now();
        assert_eq!(round(&b), Err(Error::ChangedMeanwhile));
        assert_eq!(b.edits_now(), before + 1, "only the other edit was kept");
    }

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
