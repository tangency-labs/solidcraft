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
//! A round of concave edges reads those of a solid boss alone, on its far face's rim and a little
//! inside. Such a round only adds material, so where one of them reads outside afterwards, the body
//! as it was is joined to the rounded one, which gives the piece back (solidcraft#38335). The joined
//! body is held to the blend's own result contract.
//!
//! A concave edge's chamfer that lost one is made once more with the kernel keeping what stands
//! in the fill ([`with_features_kept_in_fills`]): the boss stands out of it, the hole runs on up
//! through it. Refused only where that does not build either, or still loses one. A round that
//! lost one is refused. A chamfer higher than a tube with a blind bore covers the nick the bore's cut
//! left in the face above, and the bore with it: a known fault, the bore should run on up through
//! the chamfer (solidcraft#38840). A pocket in the top of a
//! boss that stands out of a chamfer is kept.
//!
//! Watched are rounds of one size along each edge (constant radius, chord length, and
//! curvature-continuous, solidcraft#36692) without setbacks or edge turns, rounds between two
//! setbacks, and chamfers, equal or by two sizes (solidcraft#36808), and only when an island
//! reaches into a band. Every blend that keeps its islands, and every refusal, is as before.

use solidcore::blend::band_islands::{
    chord_radius, holds_more, islands_in_band, BandIsland, BandSize,
};
use solidcore::blend::fillet_executive::session::{
    noting_narrow_rims, with_features_kept_in_fills,
};
use solidcore::blend::fillet_solver::p5::is_concave_edge;
use solidcore::geom::attribute::{Attribute, AttributeHandle, Behavior};
use solidcore::query::api_queries::face_get_boundary_loops;
use solidcore::topology::{edge, EdgeId};
use solidcore::{Brep, EntityRef, Kernel};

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
/// Watched are those within `reach` of the edge, read as [`round_over`] reads them for a chamfer
/// or a round. A chamfer by another size on its second face has that as `second`, and `reach` as its
/// first distance: which face is the first is not told, so each is read as wide as either.
/// `None` where none is lost, or none can be read.
///
/// # Errors
/// A cancellation, and running out of fuel.
pub fn lost_beside(
    body: &Body,
    order: &Order,
    edge: usize,
    reach: f64,
    second: Option<super::ChamferSecond>,
    chamfer: bool,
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
        if let Some(second) = second {
            let size = super::side_sizes(reach, second);
            for first in edge::faces(b, e, None)? {
                picked.push((e, BandSize::Setbacks(size, first)));
            }
        }
        islands_in_band(k, b, &picked).map(Some)
    });
    let islands = match islands {
        Ok(Some(islands)) => islands,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    let watched = watch(&copy, islands, chamfer, false)?;
    let closed = if chamfer {
        closed(made, &watched, &over(made, &watched)?)?
    } else {
        Vec::new()
    };
    Ok(first_lost(made, &watched, &closed)?.map(|w| (w.kind, [w.at.x, w.at.y, w.at.z])))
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

/// What gives the body a round was made from back what the round lost of it: given that body, the
/// rounded one and the round's result, which it rewrites for the body it returns.
pub(super) type GiveBack<'a, T> = dyn Fn(&Body, &Body, &mut T) -> Result<Option<Body>> + 'a;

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
/// a probe read on the other side was lost, or a piece of it. In a fill the blend is then made
/// again keeping it; if that is refused, or loses one too, or the band is a convex edge's, the
/// blend is refused ([`Error::BandFeatureLost`]) and the body left as it was. A probe read On,
/// or one that cannot be read, keeps the blend as main makes it. With `give_back`, for a round
/// ([`give_back()`]), a boss beside concave edges that lost only a piece gets it back, and is refused
/// the same way where that fails. Otherwise the blend stands, its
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
    give_back: Option<&GiveBack<'_, T>>,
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
    let islands = crate::session::with_body("blend_band_features", &copy, |k, b| {
        let Some(bands) = bands(k, b, &input, &picks)? else {
            return Ok(None);
        };
        let picked: Vec<(EdgeId, BandSize)> = picks.iter().copied().zip(bands).collect();
        // (an edge that cannot be read is taken as not concave: nothing is given back)
        let pieces = give_back.is_some()
            && picked
                .iter()
                .all(|&(e, _)| is_concave_edge(k, b, e).unwrap_or(false));
        let found = islands_in_band(k, b, &picked)?;
        Ok((!found.is_empty()).then_some((found, pieces)))
    });
    let (islands, pieces) = match islands {
        Ok(Some(found)) => found,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    let watched = watch(&copy, islands, chamfer, pieces)?;
    if watched.probes.is_empty() {
        return Ok(None);
    }
    // the round as before, on a fresh copy (the search above may have built trims on its own),
    // and how often the body had been opened to change when it was taken
    let (plain, plain_order, seen) = body.copy_counted_with_order(&order)?;
    // the probes, and what is given back below, are the searched copy's: of the same body only
    if seen != searched {
        return Err(Error::ChangedMeanwhile);
    }
    // (what a blend thrown away again noted of its own is forgotten with it)
    let mut covers = Vec::new();
    let mut shut = Vec::new();
    let mut lost = None;
    let mut whole = None;
    let made = noting_narrow_rims(|| {
        let mut made = normal(&plain, &plain_order).map_err(Some)?;
        // a chamfer that covers a tube whole closes a blind bore in it too: a known fault, the
        // bore should run on up through it (solidcraft#38840)
        if chamfer {
            covers = over(&plain, &watched).map_err(Some)?;
            shut = closed(&plain, &watched, &covers).map_err(Some)?;
        }
        lost = first_lost(&plain, &watched, &shut).map_err(Some)?;
        let Some(gone) = lost else {
            return Ok(made);
        };
        // a boss that lost only a piece gets it back, or the round is refused
        let Some(give_back) = give_back.filter(|_| gone.piece) else {
            return Err(None);
        };
        let Some(joined) = give_back(&copy, &plain, &mut made).map_err(Some)? else {
            return Err(None);
        };
        if first_lost(&joined, &watched, &shut)
            .map_err(Some)?
            .is_some()
        {
            return Err(None);
        }
        whole = Some(joined);
        Ok(made)
    });
    let lost = match (made, lost) {
        (Ok(made), _) => return install(body, whole.as_ref().unwrap_or(&plain), seen, made),
        (Err(Some(e)), _) => return Err(e),
        (Err(None), Some(lost)) => lost,
        (Err(None), None) => return Ok(None),
    };
    // the blend once more with what stands in a fill kept: only what the blend above loses gets
    // here, so nothing it builds right is made another way
    if chamfer && watched.probes.iter().any(|w| w.fills) {
        let (kept, kept_order, seen) = body.copy_counted_with_order(&order)?;
        let made = noting_narrow_rims(|| {
            let made = with_features_kept_in_fills(|| normal(&kept, &kept_order)).map_err(Some)?;
            // what the blend covers it covers still: the kernel leaves the space over a pin
            // or a tube that stands lower than the fill empty
            let still = over(&kept, &watched).map_err(Some)?;
            let opened = covers
                .iter()
                .flatten()
                .zip(still.iter().flatten())
                .any(|(was, now)| {
                    *was == Some(PointClass::Inside) && *now == Some(PointClass::Outside)
                });
            if opened || first_lost(&kept, &watched, &shut).map_err(Some)?.is_some() {
                return Err(None);
            }
            Ok(made)
        });
        match made {
            Ok(made) => return install(body, &kept, seen, made),
            Err(Some(
                e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
            )) => return Err(e),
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
pub(super) fn give_back(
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

/// A probe of an island in a band, the side it is on before the blend, and the middle of the
/// island's rim.
struct Watched {
    kind: BandFeatureKind,
    at: solidcore::math::Point3,
    probe: solidcore::math::Point3,
    fills: bool,
    /// Its island, an index in [`Watch::tops`].
    island: usize,
    /// For a pocket in a boss's top, the point over its mouth: the pocket is lost only where it is
    /// filled with the mouth clear of the blend.
    mouth: Option<solidcore::math::Point3>,
    /// On a hole's run out along its own axis ([`BandIsland::below`]): the hole is lost too where it
    /// stays empty with material at more than one in [`RUN_SHARE`] of them, shut in or let out at
    /// another angle.
    run: bool,
    /// One of [`BandIsland::around`]: a boss with only such probes on the other side lost a piece.
    piece: bool,
}

/// One in how many of the probes on a hole's run may meet material: a sliver along its wall, beside a
/// boss that stands partly under it, is no other way out.
const RUN_SHARE: usize = 6;

/// The probes of the islands in the bands, and what stands out of each in a fill.
struct Watch {
    probes: Vec<Watched>,
    /// By island, the points clear of the body over its top ([`BandIsland::over`]) or, for a nick a
    /// tube stands under, over that tube ([`BandIsland::below`]): none for a plain hole, and none
    /// outside a fill.
    tops: Vec<Vec<solidcore::math::Point3>>,
    /// By island, the points clear of the body before a hole's mouth ([`BandIsland::mouth`]).
    rims: Vec<Vec<solidcore::math::Point3>>,
}

impl Watch {
    /// By island, whether `made` covers some of the mouth of a hole whose run is watched.
    ///
    /// # Errors
    /// A classification's cancellation, and running out of fuel.
    fn mouths_met(&self, made: &Body) -> Result<Vec<bool>> {
        self.mouths(made, |sides| sides.contains(&Some(PointClass::Inside)))
    }

    /// By island with a run ([`Watched::run`]), whether `of` holds for the sides on `made` of the
    /// points before its mouth: not for the others.
    ///
    /// # Errors
    /// A classification's cancellation, and running out of fuel.
    fn mouths(&self, made: &Body, of: impl Fn(&[Option<PointClass>]) -> bool) -> Result<Vec<bool>> {
        let run: std::collections::BTreeSet<usize> = self
            .probes
            .iter()
            .filter(|w| w.run)
            .map(|w| w.island)
            .collect();
        self.rims
            .iter()
            .enumerate()
            .map(|(i, rim)| {
                if !run.contains(&i) {
                    return Ok(false);
                }
                let rim: Vec<[f64; 3]> = rim.iter().map(point).collect();
                Ok(of(&sides(made, &rim)?))
            })
            .collect()
    }
}

/// `p` as [`Body::classify_points`] takes it.
fn point(p: &solidcore::math::Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// The sides of `points` on `body`: `None` for one that cannot be read, or where none can.
///
/// # Errors
/// A classification's cancellation, and running out of fuel.
fn sides(body: &Body, points: &[[f64; 3]]) -> Result<Vec<Option<PointClass>>> {
    if points.is_empty() {
        return Ok(Vec::new());
    }
    let read = match body.classify_points(points) {
        Ok(read) => read,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => return Ok(vec![None; points.len()]),
    };
    read.into_iter()
        .map(|side| match side {
            Ok(side) => Ok(Some(side)),
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
            Err(_) => Ok(None),
        })
        .collect()
}

/// The probes of `islands` in `body` as it comes in: a hole's in its void, a boss's in its
/// material, and for a `chamfer` a pocket's in its void with its mouth clear.
///
/// # Errors
/// A classification's cancellation, and running out of fuel.
fn watch(body: &Body, islands: Vec<BandIsland>, chamfer: bool, pieces: bool) -> Result<Watch> {
    // all are read in one call: the body is prepared for classifying once, not once a probe
    let asked: Vec<[f64; 3]> = islands
        .iter()
        .flat_map(|i| {
            let pockets = i.pockets.iter().flat_map(|(inner, mouth)| [inner, mouth]);
            let below = i.below.iter().flat_map(|run| {
                [&run.foot]
                    .into_iter()
                    .chain(&run.up)
                    .chain(run.inside.iter().flatten())
                    .chain(&run.past)
            });
            std::iter::once(&i.probe)
                .chain(&i.within)
                .chain(i.around.iter().filter(|_| pieces))
                .chain(pockets)
                .chain(&i.over)
                .chain(below)
                .chain(&i.mouth)
        })
        .map(point)
        .collect();
    let mut read = sides(body, &asked)?.into_iter();
    let mut probes = Vec::new();
    let mut tops = Vec::new();
    let mut rims = Vec::new();
    for (index, island) in islands.into_iter().enumerate() {
        let (at, fills) = (island.at, island.fills);
        let first = read.next().flatten();
        let within: Vec<_> = read.by_ref().take(island.within.len()).collect();
        let around: Vec<_> = if pieces {
            read.by_ref().take(island.around.len()).collect()
        } else {
            Vec::new()
        };
        let mut pockets = Vec::new();
        for (inner, mouth) in island.pockets {
            let clear = [read.next().flatten(), read.next().flatten()];
            if chamfer && fills && clear == [Some(PointClass::Outside); 2] {
                pockets.push((inner, mouth));
            }
        }
        // (the walls of what stands out are a boss's, with the fill beside them)
        let bare = island.over.is_empty() && island.below.iter().any(|run| run.inside.is_some());
        let mut top: Vec<_> = island
            .over
            .into_iter()
            .filter(|_| read.next().flatten() == Some(PointClass::Outside))
            .collect();
        let mut standing = !island.below.is_empty();
        let mut ends = true;
        let (mut feet, mut above, mut runs) = (Vec::new(), Vec::new(), Vec::new());
        for run in island.below {
            match read.next().flatten() {
                Some(PointClass::Inside) => {}
                Some(PointClass::Outside) => {
                    standing = false;
                    feet.push(run.foot);
                }
                _ => standing = false,
            }
            let inside = run.inside.as_ref().map_or(&[][..], |points| &points[..]);
            for (points, clear) in [(&run.up[..], &mut above), (inside, &mut runs)] {
                for &p in points {
                    if read.next().flatten() == Some(PointClass::Outside) {
                        clear.push(p);
                    }
                }
            }
            if run.past.is_some() {
                ends &= read.next().flatten() == Some(PointClass::Inside);
            }
        }
        rims.push(
            island
                .mouth
                .into_iter()
                .filter(|_| read.next().flatten() == Some(PointClass::Outside))
                .collect(),
        );
        if first == Some(PointClass::Outside) && (standing || (bare && ends)) {
            top.extend(above);
            // (no tube there: the hole ends on the bare face)
            if !standing {
                top.extend(feet);
            }
        }
        tops.push(if fills { top } else { Vec::new() });
        let kind = match first {
            Some(PointClass::Outside) => BandFeatureKind::Hole,
            Some(PointClass::Inside) => BandFeatureKind::Boss,
            _ => continue,
        };
        // (a round's are read as pieces, below)
        let same = within
            .iter()
            .zip(&island.within)
            .filter(|&(side, _)| chamfer && *side == first)
            .map(|(_, &probe)| probe);
        for probe in std::iter::once(island.probe).chain(same) {
            probes.push(Watched {
                kind,
                at,
                probe,
                fills,
                island: index,
                mouth: None,
                run: false,
                piece: false,
            });
        }
        for (side, &probe) in around.iter().zip(&island.around) {
            // (one on the rim reads On, and a round that only adds never leaves it outside)
            let holds = matches!(side, Some(PointClass::Inside | PointClass::OnBoundary));
            if holds && matches!(kind, BandFeatureKind::Boss) {
                probes.push(Watched {
                    kind,
                    at,
                    probe,
                    fills,
                    island: index,
                    mouth: None,
                    run: false,
                    piece: true,
                });
            }
        }
        for probe in runs {
            if chamfer && fills && bare && ends && matches!(kind, BandFeatureKind::Hole) {
                probes.push(Watched {
                    kind,
                    at,
                    probe,
                    fills,
                    island: index,
                    mouth: None,
                    run: true,
                    piece: false,
                });
            }
        }
        for (inner, mouth) in pockets {
            probes.push(Watched {
                kind: BandFeatureKind::Hole,
                at,
                probe: inner,
                fills,
                island: index,
                mouth: Some(mouth),
                run: false,
                piece: false,
            });
        }
    }
    Ok(Watch { probes, tops, rims })
}

/// The sides on `made` of the points over each island's top ([`Watch::tops`]).
///
/// # Errors
/// A classification's cancellation, and running out of fuel.
fn over(made: &Body, watch: &Watch) -> Result<Vec<Vec<Option<PointClass>>>> {
    let asked: Vec<[f64; 3]> = watch.tops.iter().flatten().map(point).collect();
    let mut read = sides(made, &asked)?.into_iter();
    Ok(watch
        .tops
        .iter()
        .map(|top| read.by_ref().take(top.len()).collect())
        .collect())
}

/// Which islands stand lower than the fill beside them, by [`over`]'s sides: a pin or a tube with
/// material over its whole top. One that cannot be read is taken as not covered.
fn covered(over: &[Vec<Option<PointClass>>]) -> Vec<bool> {
    over.iter()
        .map(|top| !top.is_empty() && top.iter().all(|o| *o == Some(PointClass::Inside)))
        .collect()
}

/// Which islands the blend closes: those [`covered`], and the holes with a run ([`Watched::run`])
/// that are filled with their whole mouth. The points over such a hole lie a little outside its
/// walls, so a blend that ends just past its mouth leaves some of them clear and covers it still.
/// So does one narrower on the other face than the hole is far from its foot: the run comes out
/// through its slope there. One point before the mouth may be clear: a blend that ends at the
/// mouth's edge to within tolerance leaves the one there clear, and one that ends further inside
/// builds the hole open.
///
/// # Errors
/// A classification's cancellation, and running out of fuel.
fn closed(made: &Body, watch: &Watch, over: &[Vec<Option<PointClass>>]) -> Result<Vec<bool>> {
    let mut closed = covered(over);
    let clear = |sides: &[Option<PointClass>]| {
        let out = |s: &&Option<PointClass>| **s != Some(PointClass::Inside);
        sides.iter().filter(out).count()
    };
    let met = watch.mouths(made, |mouth| mouth.len() > 1 && clear(mouth) <= 1)?;
    for (island, closed) in closed.iter_mut().enumerate() {
        if *closed || !met.get(island).copied().unwrap_or(false) {
            continue;
        }
        // (the hole itself: its run may come out through the blend)
        let hole: Vec<[f64; 3]> = watch
            .probes
            .iter()
            .filter(|w| w.island == island && w.mouth.is_none() && !w.run)
            .map(|w| point(&w.probe))
            .collect();
        *closed = clear(&sides(made, &hole)?) == 0;
    }
    Ok(closed)
}

/// The first of `watch`'s probes that `made` has on the other side: a pocket's
/// ([`Watched::mouth`]) only with its mouth clear, and no hole's in an island `closed` says may be
/// closed (none, where it is empty). A probe read On, or not read at all, is no loss: it keeps the
/// round as main makes it.
///
/// # Errors
/// A classification's cancellation, and running out of fuel.
fn first_lost<'a>(made: &Body, watch: &'a Watch, closed: &[bool]) -> Result<Option<&'a Watched>> {
    let probes: Vec<[f64; 3]> = watch.probes.iter().map(|w| point(&w.probe)).collect();
    let mouths: Vec<[f64; 3]> = watch
        .probes
        .iter()
        .filter_map(|w| w.mouth.as_ref().map(point))
        .collect();
    let mut over = sides(made, &mouths)?.into_iter();
    let met_mouths = watch.mouths_met(made)?;
    // the first that lost a piece only, told where no island lost more
    let mut piece = None;
    // whether the island's own first probe, which comes before its others, is still in void
    let mut empty = (usize::MAX, false);
    // how many of the probes on that island's run are in material
    let mut met = 0_usize;
    for (w, now) in watch.probes.iter().zip(sides(made, &probes)?) {
        if empty.0 != w.island {
            empty = (w.island, now == Some(PointClass::Outside));
            met = 0;
        }
        let shut = closed.get(w.island).copied().unwrap_or(false);
        if w.run {
            // (a hole whose mouth stays clear needs no way out through the blend)
            if !met_mouths.get(w.island).copied().unwrap_or(false) {
                continue;
            }
            met += usize::from(now == Some(PointClass::Inside));
            let all = watch
                .probes
                .iter()
                .filter(|o| o.run && o.island == w.island);
            if met * RUN_SHARE > all.count() && (empty.1 || !shut) {
                return Ok(Some(w));
            }
            continue;
        }
        let clear = match w.mouth {
            Some(_) => over.next().flatten() == Some(PointClass::Outside),
            None => !shut,
        };
        let lost = match w.kind {
            BandFeatureKind::Hole => now == Some(PointClass::Inside) && clear,
            BandFeatureKind::Boss => now == Some(PointClass::Outside),
        };
        if lost && !w.piece {
            return Ok(Some(w));
        }
        if lost {
            piece.get_or_insert(w);
        }
    }
    Ok(piece)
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

    use super::{give_back, round_bands, round_over, AFTER_SEARCH_COPY};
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
                &[foot],
                false,
                |k, b, _, picks| round_bands(k, b, Blend::Round, picks, &[3.0]).map(Some),
                |_, _| Ok(Blended::default()),
                Some(&|before: &Body, rounded: &Body, made: &mut Blended| {
                    give_back(before, rounded, &mut made.made, BlendOptions::default())
                }),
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
