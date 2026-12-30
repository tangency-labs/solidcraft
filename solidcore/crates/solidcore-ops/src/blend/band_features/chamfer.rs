//! Holes and bosses standing inside a chamfer's band (solidcraft#36808): what [`super`] does for a
//! round.
//!
//! A concave edge's chamfer that lost one is made once more with the kernel keeping what stands
//! in the fill ([`with_features_kept_in_fills`]): the boss stands out of it, the hole runs on up
//! through it. Refused only where that does not build either, or still loses one. A chamfer higher than a tube with a blind bore covers the nick the bore's cut
//! left in the face above, and the bore with it: a known fault, the bore should run on up through
//! the chamfer (solidcraft#38840). A pocket in the top of a
//! boss that stands out of a chamfer is kept.

use std::collections::BTreeSet;

use solidcore::blend::band_islands::{islands_in_band, BandIsland, BandSize};
use solidcore::blend::fillet_executive::session::{
    noting_narrow_rims, with_features_kept_in_fills,
};
use solidcore::math::{Point3, Vec3};
use solidcore::query::brep::{face_hits, Ray};
use solidcore::topology::{edge, FaceId};

use super::{point, round_bands, BandFeatureKind};
use crate::blend::{side_size, Blend, ChamferSecond};
use crate::body::Body;
use crate::session::with_body;
use crate::{Error, Order, PointClass, Result};

/// The hole or boss of `body` beside its edge `edge` (an index in `order.edges`) that `made`,
/// `body` with that edge chamfered, lost, or lost a piece of: its kind and the middle of its rim.
/// Watched are those within `reach` of the edge, as [`over`] watches them. A chamfer by another size
/// on its second face has that as `second`, and `reach` as its first distance: which face is the
/// first is not told, so each is read as wide as either.
/// `None` where none is lost, or none can be read.
///
/// # Errors
/// A cancellation, and running out of fuel.
pub fn lost_beside(
    body: &Body,
    order: &Order,
    edge: usize,
    reach: f64,
    second: Option<ChamferSecond>,
    made: &Body,
) -> Result<Option<(BandFeatureKind, [f64; 3])>> {
    let Ok((copy, input)) = body.copy_with_order(order) else {
        return Ok(None);
    };
    let Some(&e) = input.edges.get(edge) else {
        return Ok(None);
    };
    let islands = with_body("blend_band_features", &copy, |k, b| {
        let mut picked = Vec::new();
        for kind in [Blend::Round, Blend::Chamfer] {
            let bands = round_bands(k, b, kind, &[e], &[reach])?;
            picked.extend(bands.into_iter().map(|band| (e, band)));
        }
        if let Some(second) = second {
            let size = side_size(reach, second);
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
    let watched = watch(&copy, islands)?;
    let closed = closed(made, &watched, &tops(made, &watched)?)?;
    Ok(first_lost(made, &watched, &closed)?.map(|w| (w.kind, [w.at.x, w.at.y, w.at.z])))
}

/// The chamfer `normal` makes of `body`, with the bosses and holes in its bands, `islands` of
/// `searched` (a copy of `body`, with how often `body` had been opened to change when it was taken),
/// kept, or refused: `None` where none is watched, for the caller to chamfer as before.
///
/// Each island's probes are read on `searched` (one whose first probe is neither in material nor in
/// void is not watched, nor is any other probe that reads otherwise than the first), and again on the
/// chamfered body. An island with a probe on the other side was lost, or a piece of it. In a fill
/// the chamfer is then made again keeping it; if that is refused, or loses one too, or the band is
/// a convex edge's, the chamfer is refused and the body left as it was. A probe read On, or one that
/// cannot be read, keeps the chamfer as it is. Otherwise `body` holds it, installed only if nothing
/// changed it meanwhile.
///
/// # Errors
/// Those of `normal`; [`Error::ChamferFeatureLost`], [`Error::ChangedMeanwhile`]; the
/// classifications'.
pub(super) fn over<T>(
    body: &Body,
    order: &Order,
    (copy, searched): (&Body, u64),
    islands: Vec<BandIsland>,
    normal: impl Fn(&Body, &Order) -> Result<T>,
) -> Result<Option<T>> {
    let watched = watch(copy, islands)?;
    if watched.probes.is_empty() {
        return Ok(None);
    }
    // on a fresh copy: the search may have built trims on its own
    let fresh = || {
        let (fresh, order, seen) = body.copy_counted_with_order(order)?;
        // the probes are the searched copy's: of the same body only
        if seen != searched {
            return Err(Error::ChangedMeanwhile);
        }
        Ok((fresh, order))
    };
    let (plain, plain_order) = fresh()?;
    // (what a chamfer thrown away again noted of its own is forgotten with it)
    let mut covers = Vec::new();
    let mut shut = Vec::new();
    let mut lost = None;
    let made = noting_narrow_rims(|| {
        let made = normal(&plain, &plain_order).map_err(Some)?;
        // a chamfer that covers a tube whole closes a blind bore in it too: a known fault, the
        // bore should run on up through it, as it does through a round (solidcraft#38840)
        covers = tops(&plain, &watched).map_err(Some)?;
        shut = closed(&plain, &watched, &covers).map_err(Some)?;
        lost = first_lost(&plain, &watched, &shut).map_err(Some)?;
        if lost.is_some() {
            return Err(None);
        }
        Ok(made)
    });
    let lost = match (made, lost) {
        (Ok(made), _) => return install(body, &plain, searched, made),
        (Err(Some(e)), _) => return Err(e),
        (Err(None), Some(lost)) => lost,
        (Err(None), None) => return Ok(None),
    };
    // the chamfer once more with what stands in a fill kept: only what the chamfer above loses gets
    // here, so nothing it builds right is made another way
    if watched.probes.iter().any(|w| w.fills) {
        let (kept, kept_order) = fresh()?;
        let made = noting_narrow_rims(|| {
            let made = with_features_kept_in_fills(|| normal(&kept, &kept_order)).map_err(Some)?;
            // what the chamfer covers it covers still: the kernel leaves the space over a pin
            // or a tube that stands lower than the fill empty
            let still = tops(&kept, &watched).map_err(Some)?;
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
            Ok(made) => return install(body, &kept, searched, made),
            Err(Some(
                e @ (Error::Cancelled | Error::OutOfFuel { .. } | Error::ChangedMeanwhile),
            )) => return Err(e),
            // the loss is the refusal, not why it could not be kept
            Err(_) => {}
        }
    }
    // (nor is its code that of a call the attempts above failed in)
    crate::session::failure_back((None, None));
    Err(Error::ChamferFeatureLost {
        kind: lost.kind,
        at: [lost.at.x, lost.at.y, lost.at.z],
    })
}

/// A probe of an island in a band, the side it is on before the blend, and the middle of the
/// island's rim.
struct Watched {
    kind: BandFeatureKind,
    at: Point3,
    probe: Point3,
    fills: bool,
    /// Its island, an index in [`Watch::tops`].
    island: usize,
    /// For a pocket in a boss's top, the point over its mouth: the pocket is lost only where it is
    /// filled with the mouth clear of the blend.
    mouth: Option<Point3>,
    /// On a hole's run out along its own axis ([`BandIsland::below`]): the hole is lost too where it
    /// stays empty with material at more than one in [`RUN_SHARE`] of them, shut in or let out at
    /// another angle.
    run: bool,
}

/// One in how many of the probes on a hole's run may meet material: a sliver along its wall, beside a
/// boss that stands partly under it, is no other way out.
const RUN_SHARE: usize = 6;

/// The probes of the islands in the bands, and what stands out of each in a fill.
struct Watch {
    probes: Vec<Watched>,
    /// By island, the points clear of the body over its top ([`BandIsland::over`]) or, for a nick a
    /// tube stands under, over that tube ([`BandIsland::below`]), or on the run of a hole that ends on
    /// a bare face: none for any other plain hole, and none outside a fill.
    tops: Vec<Vec<Point3>>,
    /// By island, the points clear of the body before a hole's mouth ([`BandIsland::mouth`]).
    rims: Vec<Vec<Point3>>,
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
        let run: BTreeSet<usize> = self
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

/// Whether the line on from `past`, in void, along `out` first meets a face of one of `islands` on
/// `body`: the hole it comes into there has no way out but the one it comes in by.
/// `false` where that cannot be read.
///
/// # Errors
/// A cancellation, and running out of fuel.
fn ends_in(body: &Body, islands: &[BTreeSet<FaceId>], (past, out): (Point3, Vec3)) -> Result<bool> {
    let Ok(ray) = Ray::new(past, out) else {
        return Ok(false);
    };
    match with_body("blend_band_features", body, |k, b| face_hits(k, b, ray)) {
        Ok(hits) => Ok(hits
            .first()
            .is_some_and(|hit| islands.iter().any(|faces| faces.contains(&hit.face)))),
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Err(_) => Ok(false),
    }
}

/// The probes of `islands` in `body` as it comes in: a hole's in its void, a boss's in its
/// material, and a pocket's in its void with its mouth clear.
///
/// # Errors
/// A classification's cancellation, and running out of fuel.
fn watch(body: &Body, islands: Vec<BandIsland>) -> Result<Watch> {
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
                    .chain(run.rim.iter().flatten())
                    .chain(&run.past)
            });
            std::iter::once(&i.probe)
                .chain(&i.within)
                .chain(pockets)
                .chain(&i.over)
                .chain(below)
                .chain(&i.mouth)
        })
        .map(point)
        .collect();
    let mut read = sides(body, &asked)?.into_iter();
    let faces: Vec<_> = islands.iter().map(|i| i.faces.clone()).collect();
    let mut probes = Vec::new();
    let mut tops = Vec::new();
    let mut rims = Vec::new();
    for (index, island) in islands.into_iter().enumerate() {
        let (at, fills) = (island.at, island.fills);
        let first = read.next().flatten();
        let within: Vec<_> = read.by_ref().take(island.within.len()).collect();
        let mut pockets = Vec::new();
        for (inner, mouth) in island.pockets {
            let clear = [read.next().flatten(), read.next().flatten()];
            if fills && clear == [Some(PointClass::Outside); 2] {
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
        // whether the hole can come out of the blend beside the place where its run ends
        let mut slips = island.below.iter().any(|run| run.leans);
        let mut standing = !island.below.is_empty();
        let (mut ends, mut told) = (true, false);
        let (mut feet, mut above, mut runs, mut rim) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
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
            let along = run.rim.as_ref().map_or(&[][..], |points| &points[..]);
            for (points, clear) in [
                (&run.up[..], &mut above),
                (inside, &mut runs),
                (along, &mut rim),
            ] {
                for &p in points {
                    if read.next().flatten() == Some(PointClass::Outside) {
                        clear.push(p);
                    }
                }
            }
            if let Some(past) = run.past {
                match read.next().flatten() {
                    Some(PointClass::Inside) => told = true,
                    // (along a wall of the cut behind that face, from a corner of the hole: the runs
                    // beside this one tell)
                    Some(PointClass::OnBoundary) => slips = true,
                    // (the cut goes on behind that face, and ends there: one hole met by another)
                    Some(PointClass::Outside) if ends => {
                        ends = ends_in(body, &faces, (past, run.out))?;
                        (slips, told) = (true, true);
                    }
                    _ => ends = false,
                }
            }
        }
        ends &= told;
        rims.push(
            island
                .mouth
                .into_iter()
                .filter(|_| read.next().flatten() == Some(PointClass::Outside))
                .collect(),
        );
        if first == Some(PointClass::Outside) && (standing || (bare && ends)) {
            if standing || !slips {
                top.extend(above);
            }
            // (no tube there: the hole ends on the bare face)
            if !standing {
                // such a hole is closed where the blend holds all of its run, and comes out through the
                // blend where it does not
                top.extend(if slips { &rim } else { &feet });
            }
        }
        tops.push(if fills { top } else { Vec::new() });
        let kind = match first {
            Some(PointClass::Outside) => BandFeatureKind::Hole,
            Some(PointClass::Inside) => BandFeatureKind::Boss,
            _ => continue,
        };
        let same = within
            .iter()
            .zip(&island.within)
            .filter(|&(side, _)| *side == first)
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
            });
        }
        for probe in runs {
            if fills && bare && ends && !slips && matches!(kind, BandFeatureKind::Hole) {
                probes.push(Watched {
                    kind,
                    at,
                    probe,
                    fills,
                    island: index,
                    mouth: None,
                    run: true,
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
            });
        }
    }
    Ok(Watch { probes, tops, rims })
}

/// The sides on `made` of the points over each island's top ([`Watch::tops`]).
///
/// # Errors
/// A classification's cancellation, and running out of fuel.
fn tops(made: &Body, watch: &Watch) -> Result<Vec<Vec<Option<PointClass>>>> {
    let asked: Vec<[f64; 3]> = watch.tops.iter().flatten().map(point).collect();
    let mut read = sides(made, &asked)?.into_iter();
    Ok(watch
        .tops
        .iter()
        .map(|top| read.by_ref().take(top.len()).collect())
        .collect())
}

/// Which islands stand lower than the fill beside them, by [`tops`]' sides: a pin or a tube with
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
