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
//! An island on a face the round's faces run on into smoothly, as far as its band reaches, is
//! watched too: the round rolls on over that face ([`islands_rolled_onto`], solidcraft#38739).
//!
//! A hole that opens on two or more faces the rounds roll on (a bore right through a rib with both
//! sides rounded) is no island, and is watched the same way, by a probe beside its wall
//! ([`passages_in_band`]).
//!
//! A round of concave edges watches a solid boss by more probes round its far face's own rim, on
//! it and a little inside, since it can cover the middle of a short boss and not its far side
//! (solidcraft#36825). Such a round only adds material, so where one of those reads outside
//! afterwards, the body as it was is joined to the rounded one, which gives the piece back
//! (solidcraft#38335). The joined body is held to the blend's own result contract.
//!
//! Solid bosses in a concave round are kept by the kernel from the first construction: their
//! own sides and caps trim the round, rather than walls swept down from their footprints as
//! under a convex round. The cap matters when only the far side of a short pin stands out.
//! Watching for a loss afterwards cannot construct that boundary (solidcraft#38756).
//!
//! A boss with a hole in its top is watched under a round of a concave edge by the hole too, and by
//! the round over its top: a round that fills the hole, or stays open over the whole boss, is made
//! once more with every feature kept in the fill ([`with_features_kept_in_fills`]), and covers the
//! boss with the hole going on up through it (solidcraft#38840). The round of
//! [`super::carry_on()`] may fill such a hole first, and the finished body is read for it: that
//! step closes the bores through a tube, and they are opened again after it.
//!
//! Only rounds of one size along each edge (constant radius, chord length, and
//! curvature-continuous, solidcraft#36692) without setbacks or edge turns are watched, and only
//! when an island reaches into a band. A solid boss in a concave round takes the kept-feature
//! construction; other rounds are watched as before.
//!
//! A caller that keeps only a part of what the round adds ([`super::carry_on`]) may do without a
//! boss standing outside that part, or without a piece of one: it is told which were lost, and can
//! let them go ([`with_lost_bosses`], solidcraft#38036).

use std::cell::{Cell, RefCell};

use solidcore::blend::band_islands::{
    chamfer_band_width, chord_radius, holds_more, islands_in_band, islands_in_widths,
    islands_rolled_onto, islands_rolled_onto_widths, left_open, may_roll_onto_islands,
    passages_in_band, BandIsland,
};
use solidcore::blend::fillet_executive::session::with_features_kept_in_fills;
use solidcore::blend::fillet_solver::p5::is_concave_edge;
use solidcore::geom::attribute::{Attribute, AttributeHandle, Behavior};
use solidcore::query::api_queries::face_get_boundary_loops;
use solidcore::surface::procedural_blend::chamfer::ChamferSize;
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

/// What a round does with a boss it would lose, under [`with_lost_bosses`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LostBosses {
    /// It is refused ([`Error::BandFeatureLost`]), as without the scope.
    Refuse,
    /// The round stands without the boss.
    LetGo,
}

/// What a round does to a boss it tells of ([`LostBoss`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Loss {
    /// It is lost: the round has no material at its probe.
    Whole,
    /// A piece of it is, by its far face's rim. The round stands either way.
    Piece,
    /// None of it: the round covers a part or the whole of it. Told under [`LostBosses::LetGo`]
    /// alone.
    Covered,
}

/// A boss a round lost, or a piece of it, or covered ([`with_lost_bosses`]).
pub(super) struct LostBoss {
    /// Points along its rim.
    pub(super) rim: Vec<[f64; 3]>,
    pub(super) loss: Loss,
}

thread_local! {
    /// What [`with_lost_bosses`] running on this thread asks, and the bosses told so far.
    static LOST_BOSSES: RefCell<Option<(LostBosses, Vec<LostBoss>)>> = const { RefCell::new(None) };
}

/// `f`, with each boss a round it makes on this thread would lose told, and refused or let go as
/// `lost` says. A lost hole is refused either way. A boss that loses a piece alone is told and
/// never refused: the caller joins what the round adds to a body that has the boss whole. Under
/// [`LostBosses::LetGo`] a boss the round covers is told too, for a caller that keeps nothing over
/// a boss standing on its face, where the round would have a hollow.
pub(super) fn with_lost_bosses<T>(lost: LostBosses, f: impl FnOnce() -> T) -> (T, Vec<LostBoss>) {
    struct Restore(Option<(LostBosses, Vec<LostBoss>)>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0.take();
            LOST_BOSSES.with(|l| l.replace(before));
        }
    }
    let _restore = Restore(LOST_BOSSES.with(|l| l.replace(Some((lost, Vec::new())))));
    let made = f();
    let told = LOST_BOSSES.with(|l| l.replace(None));
    (made, told.map_or_else(Vec::new, |(_, bosses)| bosses))
}

/// Tells the [`with_lost_bosses`] running on this thread, if any, of the `loss` of the boss
/// `island`: whether the round stands.
fn let_go(island: &BandIsland, loss: Loss) -> bool {
    LOST_BOSSES.with(|l| {
        let Some((lost, mut bosses)) = l.take() else {
            return false;
        };
        bosses.push(LostBoss {
            rim: island.rim.iter().map(|p| [p.x, p.y, p.z]).collect(),
            loss,
        });
        l.replace(Some((lost, bosses)));
        lost == LostBosses::LetGo || loss == Loss::Piece
    })
}

/// Whether [`with_lost_bosses`] is running on this thread.
fn told() -> bool {
    LOST_BOSSES.with(|l| l.borrow().is_some())
}

/// Whether [`with_lost_bosses`] running on this thread lets bosses go.
fn letting_go() -> bool {
    LOST_BOSSES.with(|l| matches!(&*l.borrow(), Some((LostBosses::LetGo, _))))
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

thread_local! {
    /// [`with_bores_unread`] is running on this thread.
    static BORES_UNREAD: Cell<bool> = const { Cell::new(false) };
}

/// `f`, with a round it makes that fills a hole in a boss's top built all the same, and one that
/// loses a boss refused at once, not made again with the boss kept. A tube that the round can't keep
/// is left out of it (`FilletSession::set_tubes_left_to_caller`).
/// For the round of [`super::carry_on()`], which opens the bores through a tube again: the caller
/// reads the finished body for them ([`lost_beside`]).
pub fn with_bores_unread<T>(f: impl FnOnce() -> T) -> T {
    struct Restore(bool);
    impl Drop for Restore {
        fn drop(&mut self) {
            let before = self.0;
            BORES_UNREAD.with(|c| c.set(before));
        }
    }
    let _restore = Restore(BORES_UNREAD.with(|c| c.replace(true)));
    f()
}

/// Whether [`with_bores_unread`] is running on this thread.
pub(super) fn bores_unread() -> bool {
    BORES_UNREAD.with(Cell::get)
}

/// The hole or boss of `body` beside its edge `edge` (an index in `order.edges`) that `made`,
/// `body` with that edge rounded, lost: its kind and the middle of its rim. Watched are the bosses
/// with a hole in their top ([`with_bores_unread`]) within `reach` of the edge, a radius or a
/// chord's width. `None` where none is lost, or none can be read.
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
        let chord = chord_radius(k, b, e, reach)?;
        islands_in_band(k, b, &[(e, reach), (e, chord)]).map(Some)
    });
    let mut islands = match islands {
        Ok(Some(islands)) => islands,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    islands.retain(|i| i.fills && !i.bores.is_empty());
    let Some(watch) = watch(&copy, islands, false, false)? else {
        return Ok(None);
    };
    let lost = lost(made, &watch)?;
    Ok(lost.first().map(|w| (w.kind, [w.at.x, w.at.y, w.at.z])))
}

/// What a probe is of its island.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    /// Its first probe: the island is there.
    Whole,
    /// By its far face's rim: a piece of it is.
    Piece,
    /// In a hole in a boss's top, or over it ([`BandIsland::bores`]).
    Bore,
}

/// A probe of an island in a band, the side it is on before the round, and the middle of the
/// island's rim.
#[derive(Clone, Copy)]
struct Watched {
    /// The island in [`Watch::islands`].
    island: usize,
    kind: BandFeatureKind,
    at: Point3,
    part: Part,
    /// Its island is a boss with a hole in its top, in a round's fill.
    bored: bool,
}

/// The probes of the islands in the bands.
struct Watch {
    /// The islands, including their rims for the carried-face caller.
    islands: Vec<BandIsland>,
    probes: Vec<Watched>,
    /// Where each of them is.
    points: Vec<[f64; 3]>,
    /// By boss with a hole in its top, its first probe and the points beside it and over it
    /// ([`BandIsland::brim`]).
    brims: Vec<(Watched, Vec<[Point3; 2]>)>,
}

/// `p` as [`Body::classify_points`] takes it.
fn point(p: &Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

/// The side a probe was `read` on: `None` where it could not be read.
///
/// # Errors
/// A cancellation, and running out of fuel.
fn side(read: Option<Result<PointClass>>) -> Result<Option<PointClass>> {
    match read {
        Some(Ok(side)) => Ok(Some(side)),
        Some(Err(e @ (Error::Cancelled | Error::OutOfFuel { .. }))) => Err(e),
        Some(Err(_)) | None => Ok(None),
    }
}

/// Whether a point read by [`side`] lies in the material: `None` where it cannot be told.
fn in_material(read: Option<Result<PointClass>>) -> Result<Option<bool>> {
    Ok(match side(read)? {
        Some(PointClass::Inside) => Some(true),
        Some(PointClass::Outside) => Some(false),
        _ => None,
    })
}

/// The probes of `islands` on `body`, each on the side it must stay on: a hole's in its void, a
/// boss's in its material; `pieces`, whether the bosses' pieces are watched; `bosses_only`, when
/// only solid bosses are watched (concave chamfers, solidcraft#43467, leaving buried blind bores
/// and holes as before). `None` where there is none, or none can be read.
///
/// # Errors
/// A classification's cancellation, and running out of fuel.
fn watch(
    body: &Body,
    islands: Vec<BandIsland>,
    pieces: bool,
    bosses_only: bool,
) -> Result<Option<Watch>> {
    // all are read in one call: the body is prepared for classifying once, not once a probe
    let asked: Vec<[f64; 3]> = islands
        .iter()
        .flat_map(|i| {
            std::iter::once(&i.probe)
                .chain(&i.around)
                .chain(&i.bores)
                .chain(i.brim.iter().flatten())
        })
        .map(point)
        .collect();
    let mut read = match body.classify_points(&asked) {
        Ok(read) => read.into_iter(),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => return Ok(None),
    };
    let mut found = Watch {
        probes: Vec::new(),
        points: Vec::new(),
        brims: Vec::new(),
        islands,
    };
    for (index, island) in found.islands.iter().enumerate() {
        let first = side(read.next())?;
        let mut around = Vec::new();
        for probe in &island.around {
            // (one on the rim reads On, and a round that only adds never leaves it outside)
            if matches!(
                side(read.next())?,
                Some(PointClass::Inside | PointClass::OnBoundary)
            ) {
                around.push(point(probe));
            }
        }
        let mut bores = Vec::new();
        for probe in &island.bores {
            if side(read.next())? == Some(PointClass::Outside) && island.fills && !bosses_only {
                bores.push(point(probe));
            }
        }
        let mut brim = Vec::new();
        for &pair in &island.brim {
            if [side(read.next())?, side(read.next())?] == [Some(PointClass::Outside); 2]
                && !bosses_only
            {
                brim.push(pair);
            }
        }
        let kind = match first {
            Some(PointClass::Outside) if !bosses_only => BandFeatureKind::Hole,
            Some(PointClass::Inside) => BandFeatureKind::Boss,
            _ => continue,
        };
        let whole = Watched {
            island: index,
            kind,
            at: island.at,
            part: Part::Whole,
            bored: !bores.is_empty(),
        };
        found.probes.push(whole);
        found.points.push(point(&island.probe));
        if pieces && kind == BandFeatureKind::Boss {
            for probe in around {
                found.probes.push(Watched {
                    part: Part::Piece,
                    ..whole
                });
                found.points.push(probe);
            }
        }
        if whole.bored {
            found.brims.push((whole, brim));
        }
        for probe in bores {
            found.probes.push(Watched {
                kind: BandFeatureKind::Hole,
                part: Part::Bore,
                ..whole
            });
            found.points.push(probe);
        }
    }
    Ok((!found.probes.is_empty()).then_some(found))
}

/// The probes of `watch` that `made` has on the other side, and last a boss `made`'s round is left
/// open over ([`pitted`]), as a loss of its hole. Only a probe read on the other side is a loss: one
/// read On, or not read at all, keeps the round as main makes it.
///
/// # Errors
/// A classification's cancellation, and running out of fuel.
fn lost(made: &Body, watch: &Watch) -> Result<Vec<Watched>> {
    let read = match made.classify_points(&watch.points) {
        Ok(read) => read,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Err(_) => Vec::new(),
    };
    let mut lost = Vec::new();
    for (&w, now) in watch.probes.iter().zip(read) {
        let other = match w.kind {
            BandFeatureKind::Hole => PointClass::Inside,
            BandFeatureKind::Boss => PointClass::Outside,
        };
        if side(Some(now))? == Some(other) {
            lost.push(w);
        }
    }
    lost.extend(pitted(made, watch)?);
    Ok(lost)
}

/// The first of `watch`'s bosses with a hole in its top that `made`'s round has left open over
/// ([`left_open`]).
///
/// # Errors
/// A classification's cancellation, and running out of fuel.
fn pitted(made: &Body, watch: &Watch) -> Result<Option<Watched>> {
    for (boss, brim) in &watch.brims {
        let asked: Vec<[f64; 3]> = brim.iter().flatten().map(point).collect();
        let mut read = match made.classify_points(&asked) {
            Ok(read) => read.into_iter(),
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
            Err(_) => continue,
        };
        let mut sides = Vec::new();
        for _ in brim {
            sides.push([in_material(read.next())?, in_material(read.next())?]);
        }
        if left_open(&sides) {
            return Ok(Some(Watched {
                part: Part::Bore,
                ..*boss
            }));
        }
    }
    Ok(None)
}

/// Chamfers of `edges` with unequal or distance-angle `size` when at least one edge is concave:
/// keeps any solid boss that pokes out of an all-concave fill (solidcraft#43467), and refuses a
/// mixed concave/convex selection that would silently drop a boss inside a concave band. `None`
/// when no edge is concave or no island reaches into a concave band, for the caller to chamfer as
/// before.
///
/// # Errors
/// Those of `normal`; [`Error::BandFeatureLost`]; the classifications'.
pub(super) fn chamfer_sides_over(
    body: &Body,
    order: Option<&Order>,
    edges: &[usize],
    size: ChamferSize,
    options: BlendOptions,
    normal: impl Fn(&Body, &Order) -> Result<()>,
) -> Result<Option<()>> {
    let order = order.cloned().unwrap_or_else(|| body.own_order());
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
    let Ok((copy, input, searched)) = body.copy_counted_with_order(&order) else {
        return Ok(None);
    };
    let Ok(picks) = super::each_once(&input.edges, edges) else {
        return Ok(None);
    };
    let islands = crate::session::with_body("blend_band_features", &copy, |k, b| {
        let concave_picks: Vec<EdgeId> = picks
            .iter()
            .copied()
            .filter(|&e| is_concave_edge(k, b, e).unwrap_or(false))
            .collect();
        if concave_picks.is_empty() {
            return Ok(None);
        }
        let all_concave = concave_picks.len() == picks.len();
        let mut widths = Vec::new();
        for &e in &concave_picks {
            widths.push((e, chamfer_band_width(k, b, e, size)?));
        }
        let mut found = islands_in_widths(k, b, &widths)?;
        found.extend(islands_rolled_onto_widths(k, b, &widths, &found)?);
        Ok((!found.is_empty()).then_some((found, all_concave)))
    });
    let (islands, all_concave) = match islands {
        Ok(Some(found)) => found,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    let Some(watch) = watch(&copy, islands, true, true)? else {
        return Ok(None);
    };
    let (plain, plain_order, seen) = body.copy_counted_with_order(&order)?;
    if seen != searched {
        return Err(Error::ChangedMeanwhile);
    }
    normal(&plain, &plain_order)?;
    let mut made = super::Blended::default();
    let plain = resolve_lost(
        body,
        &order,
        &copy,
        searched,
        plain,
        &mut made,
        &watch,
        true,
        all_concave,
        options,
        |kept, kept_order| {
            normal(kept, kept_order)?;
            Ok(super::Blended::default())
        },
    )?;
    if !body.take_from_unchanged(&plain, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(()))
}

/// A round of `edges` (indices in `order.edges`, or in `body`'s own list with no order) at
/// `sizes` (as `kind` reads them: a radius, a chord's width, or an equal chamfer's distance),
/// refused where it would lose a hole or a boss inside its bands ([`self`]): `None`
/// when no island reaches into a band (or for a non-concave chamfer), for the caller to blend as before.
///
/// Where one does, each island's probe is classified against the body (a hole's in its void,
/// a boss's in its material; an island whose probe reads otherwise is not watched). A concave
/// round over a solid boss is constructed with its sides and cap kept. Otherwise the round
/// is made as before on a copy (`normal`, given the copy and its order). The probes are
/// classified again. An island whose first probe is read on the other side was lost: the round is
/// refused ([`Error::BandFeatureLost`]) and the body left as it was. A boss that lost only a
/// piece, seen by its other probes (or any unbored boss lost by a concave chamfer, solidcraft#43467),
/// gets it back ([`self`]), and is refused the same way where
/// that join fails. Where a hole in a boss's top is lost, or the boss, the round is made again
/// keeping what stands in its fill, and refused where that fails or loses one too. A carried-face
/// retry under [`with_lost_bosses`] reports bosses instead of repairing them: its caller joins only
/// the kept fill to the original body. Under
/// [`with_bores_unread`] a lost hole alone lets the round stand. A probe read On, or one that cannot be read, keeps the round as main makes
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
    normal: impl Fn(&Body, &Order) -> Result<super::Blended>,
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
    if let Some(edit) = AFTER_SEARCH_COPY.with(Cell::take) {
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
        // (an edge that cannot be read is taken as not concave: nothing is given back)
        let concave_picked: Vec<(EdgeId, f64)> = picked
            .iter()
            .copied()
            .filter(|&(e, _)| is_concave_edge(k, b, e).unwrap_or(false))
            .collect();
        let all_concave = concave_picked.len() == picked.len();
        // for chamfers, watch only concave bands (solidcraft#43467); mixed concave/convex
        // selections still watch their concave bands so a lost boss is refused instead of dropped
        if kind == super::Blend::Chamfer && concave_picked.is_empty() {
            return Ok(None);
        }
        let found = if kind == super::Blend::Chamfer {
            let mut found = islands_in_widths(k, b, &concave_picked)?;
            found.extend(islands_rolled_onto_widths(k, b, &concave_picked, &found)?);
            found
        } else {
            // the band of a chord's round is its circle's; a curvature-continuous round's rails are
            // those of the ball of its radius
            if kind == super::Blend::Chord {
                for (e, size) in &mut picked {
                    *size = chord_radius(k, b, *e, *size)?;
                }
            }
            let mut found = islands_in_band(k, b, &picked)?;
            found.extend(islands_rolled_onto(k, b, &picked, &found)?);
            match passages_in_band(k, b, &picked) {
                Ok(passages) => found.extend(passages),
                Err(e) if e.is_cancelled() => return Err(e),
                // the islands are watched all the same
                Err(_) => {}
            }
            found
        };
        Ok((!found.is_empty()).then_some((found, all_concave)))
    });
    let (islands, all_concave) = match islands {
        Ok(Some(found)) => found,
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => return Err(e),
        Ok(None) | Err(_) => return Ok(None),
    };
    // each island watched by its probes: a hole's in its void, a boss's in its material
    let chamfer_fill = kind == super::Blend::Chamfer;
    let Some(watch) = watch(
        &copy,
        islands,
        all_concave || chamfer_fill || told(),
        chamfer_fill,
    )?
    else {
        return Ok(None);
    };
    // the round as before, on a fresh copy (the search above may have built trims on its own),
    // and how often the body had been opened to change when it was taken
    let (plain, plain_order, seen) = body.copy_counted_with_order(&order)?;
    // the probes, and what is given back below, are the searched copy's: of the same body only
    if seen != searched {
        return Err(Error::ChangedMeanwhile);
    }
    // A concave round adds material over a boss. Intersect it with the boss's actual boundary,
    // including its cap, before merging: carrying the footprint down to the round is the
    // convex construction and leaves an opening where the pin should stand. Choose the
    // construction from the input, even when the old merge happened to keep a probe inside.
    let mut made = if all_concave
        && !chamfer_fill
        && watch
            .probes
            .iter()
            .any(|w| w.kind == BandFeatureKind::Boss && !w.bored)
    {
        with_features_kept_in_fills(|| normal(&plain, &plain_order))?
    } else {
        normal(&plain, &plain_order)?
    };
    let plain = resolve_lost(
        body,
        &order,
        &copy,
        searched,
        plain,
        &mut made,
        &watch,
        chamfer_fill,
        all_concave,
        options,
        normal,
    )?;
    // the result installed in one step, and only on the body as it was copied
    if !body.take_from_unchanged(&plain, seen) {
        return Err(Error::ChangedMeanwhile);
    }
    Ok(Some(made))
}

/// Resolves any watched probes lost by `plain`: refuses lost holes/whole bosses (unless an
/// all-concave chamfer lost only unbored solid bosses, which [`give_back`] restores by unioning
/// with `before`), retries with [`with_features_kept_in_fills`] for lost bores, and joins back
/// lost boss pieces when `can_give_back` is true (all edges concave, so unioning `before` cannot
/// undo a convex cut).
#[allow(clippy::too_many_arguments)]
fn resolve_lost(
    body: &Body,
    order: &Order,
    before: &Body,
    searched: u64,
    mut plain: Body,
    made: &mut super::Blended,
    watch: &Watch,
    chamfer_fill: bool,
    can_give_back: bool,
    options: BlendOptions,
    normal: impl Fn(&Body, &Order) -> Result<super::Blended>,
) -> Result<Body> {
    let refused = |w: &Watched| Error::BandFeatureLost {
        kind: w.kind,
        at: [w.at.x, w.at.y, w.at.z],
    };
    let mut gone = lost(&plain, watch)?;
    // The ordinary round, including main's repairs, was tried before this scope. The
    // carried-face caller keeps only the fill and joins it to the original body.
    if told() {
        let mut last = None;
        for w in &gone {
            if bores_unread() && w.part == Part::Bore {
                continue;
            }
            if w.kind == BandFeatureKind::Boss && w.part != Part::Bore {
                if last == Some(w.island) {
                    continue;
                }
                let loss = if w.part == Part::Whole {
                    Loss::Whole
                } else {
                    Loss::Piece
                };
                let island = watch.islands.get(w.island).ok_or(Error::Argument)?;
                if let_go(island, loss) {
                    last = Some(w.island);
                    continue;
                }
            }
            return Err(refused(w));
        }
        if letting_go() {
            for w in &watch.probes {
                if w.kind != BandFeatureKind::Boss || w.part != Part::Whole {
                    continue;
                }
                let island = watch.islands.get(w.island).ok_or(Error::Argument)?;
                let over: Vec<[f64; 3]> = island.over().iter().map(point).collect();
                if covered(before, &plain, &over)? {
                    let_go(island, Loss::Covered);
                }
            }
        }
        return Ok(plain);
    }
    let whole_boss_given_back =
        |w: &Watched| chamfer_fill && can_give_back && w.kind == BandFeatureKind::Boss && !w.bored;
    if let Some(w) = gone
        .iter()
        .find(|w| w.part == Part::Whole && !w.bored && !whole_boss_given_back(w))
    {
        return Err(refused(w));
    }
    let bores_unread = bores_unread();
    if bores_unread {
        gone.retain(|w| w.part != Part::Bore);
    }
    // a hole in a boss, or that boss: the round once more with what stands in its fill kept
    if let Some(w) = gone
        .iter()
        .find(|w| w.part != Part::Piece && !whole_boss_given_back(w))
        .copied()
    {
        if bores_unread {
            return Err(refused(&w));
        }
        let (kept, kept_order, kept_seen) = body.copy_counted_with_order(order)?;
        if kept_seen != searched {
            return Err(Error::ChangedMeanwhile);
        }
        *made = match with_features_kept_in_fills(|| normal(&kept, &kept_order)) {
            Ok(built) => built,
            Err(e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile)) => {
                return Err(e)
            }
            // the loss is the refusal, not why it could not be kept
            Err(_) => return Err(refused(&w)),
        };
        gone = lost(&kept, watch)?;
        if gone
            .iter()
            .any(|w| w.part != Part::Piece && !whole_boss_given_back(w))
        {
            return Err(refused(&w));
        }
        plain = kept;
    }
    // a boss that lost a piece (or a whole unbored boss under an all-concave chamfer) gets it
    // back when all edges are concave, or the blend is refused
    match gone.first() {
        None => Ok(plain),
        Some(w) if !can_give_back => Err(refused(w)),
        Some(w) => match give_back(before, &plain, &mut made.made, options)? {
            Some(joined)
                if lost(&joined, watch)?
                    .iter()
                    .all(|w| bores_unread && w.part == Part::Bore) =>
            {
                Ok(joined)
            }
            _ => Err(refused(w)),
        },
    }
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
    // the round's faces marked, to find them again after the join (when the caller tracks them)
    if !made.is_empty() {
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
    }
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
    if !made.is_empty() {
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
            if before.classify_point(joined.face_internal_point(&order, i)?)? == PointClass::Outside
            {
                own.push(i);
            }
        }
        *made = own;
    }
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
    static AFTER_SEARCH_COPY: Cell<Option<fn(&Body)>> = const { Cell::new(None) };
}

#[cfg(test)]
mod tests {
    use solidcore::blend::band_islands::{islands_in_band, passages_in_band};
    use solidcore::kernel::CancelToken;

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

    /// The search for holes through a rib, given ever more fuel: stopped, or the hole found, and
    /// never an answer without it.
    #[test]
    fn a_stopped_search_never_says_a_rib_has_no_hole_through_it() {
        let join = |a, b, op| crate::boolean::boolean(a, b, op).unwrap().unwrap();
        let block = |at, size| crate::make_box(at, size).unwrap();
        let rib = join(
            block([0.0, 0.0, -3.0], [20.0, 24.0, 3.0]),
            block([0.0, 10.0, 0.0], [20.0, 4.0, 9.0]),
            BooleanOp::Union,
        );
        let hole = block([9.5, 5.0, 1.0], [1.0, 14.0, 1.0]);
        let b = join(rib, hole, BooleanOp::Subtract);
        let feet = crate::pick::edges(&b, &[[3.0, 10.0, 0.0], [3.0, 14.0, 0.0]], 1e-6)
            .unwrap()
            .unwrap();
        let order = b.own_order();
        let picked = [(order.edges[feet[0]], 4.0), (order.edges[feet[1]], 4.0)];
        let (stopped, found) = crate::session::with_body("test", &b, |k, kb| {
            let mut stopped = 0;
            loop {
                k.set_cancel_token(CancelToken::with_fuel(stopped));
                let read = passages_in_band(k, kb, &picked);
                k.clear_cancel_token();
                match read {
                    Err(e) if e.is_cancelled() => stopped += 1,
                    read => return Ok(Some((stopped, read?.len()))),
                }
            }
        })
        .unwrap()
        .unwrap();
        assert!(stopped > 0, "the search polls");
        assert_eq!(found, 1, "after {stopped} stops");
    }
}
