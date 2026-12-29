//! A fusion seam between two places on sheets of any form (a dished head, a pressed panel, a free form; H111): the flat weld's
//! cross-section, square to the run and to the face at places along it, lofted through them, half of its spot at each end. The cap and the
//! root end on the faces themselves, by a layer over each, and the zone between those.
//! Through several clicks each run is one, straight as seen from the seam's start, and they are joined at the clicks (H120).

use std::f64::consts::{PI, TAU};

use cad_geom::over_face::{self, Place};
use cad_geom::round_dome::level_rim;
use cad_geom::slant::{dome_section, zone_section};
use solidcraft_kernel::api::{Plane as Frame, Region2, Vec3};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, affine, boolean, face_surface, loft_regions, profiles, thicken, transform_matrix};

use super::{Fusion, FusionRefusal, FusionWeld, Kind, Plane, Result, Sizes, TOUCH, bad, checked, run_on};
use crate::weld_repeat;
use crate::weld_seam::{SeamPiece, SeamSite, add, column, column_reach, face_sheet, lay, len, scale, sub};
use crate::weld_spot::{SpotPiece, SpotSheet, SpotSide, SpotSite, SpotZone, mark_slab};
use crate::weld_surfacing::whole_face;

/// How many steps a run is read in, for how much its face turns.
const READ: usize = 16;

/// How far a face turns between two sections of the loft (rad): 5 degrees.
const STEP: f64 = 0.0873;

/// Whether face `face` of `body` is none of the forms that the builders of single seams know: flat, or a tube's wall. (Lapped cones about
/// one axis have a builder of their own that is asked first: here are the ones it does not take, their wall cut by a hole or a slant.)
pub(crate) fn any_form(body: &Body, face: usize) -> bool {
    !matches!(face_surface(body, face), Some(FaceSurface::Plane { .. } | FaceSurface::Cylinder { .. }))
}

/// A run on an outer face of the sheets, by the places its sections stand at.
struct Run<'a> {
    body: &'a Body,
    face: usize,
    places: Vec<(Place, Vec3)>,
}

/// A cap on a [`Run`]: its half width and its height, how far under the face its sections go, and the radius of its round at each place.
struct Cap {
    h: f64,
    under: f64,
    balls: Vec<f64>,
}

impl Run<'_> {
    /// How far the face lies under its level `half` out to each side of each place, together halved, and along the run at its ends.
    fn drops(&self, half: f64) -> Result<(Vec<f64>, f64)> {
        let skin = whole_face(self.body, self.face);
        let off = |place: &Place, way: Vec3| -> Result<Option<f64>> {
            let from = add(place.at.into(), scale(way.into(), half));
            let (up, out): ([f64; 3], [f64; 3]) = (scale(place.out.into(), half), place.out.into());
            let hits = self.body.face_hits_by_ray(add(from, up), scale(out, -1.0))?;
            let own = hits.into_iter().filter(|hit| skin.contains(&hit.face)).map(|hit| hit.distance - half);
            Ok(own.min_by(|a, b| a.abs().total_cmp(&b.abs())))
        };
        let (mut across, mut most) = (Vec::with_capacity(self.places.len()), 0.0_f64);
        for (k, (place, along)) in self.places.iter().enumerate() {
            let left = place.section(*along, place.out).x;
            // (a side past the face's edge says nothing: the other one does)
            let both: Vec<f64> = [off(place, left)?, off(place, left * -1.0)?].into_iter().flatten().collect();
            if both.is_empty() {
                return bad("a fusion seam wider than the face it lies on");
            }
            across.push(both.iter().sum::<f64>() / both.len() as f64);
            most = both.iter().fold(most, |most, drop| most.max(drop.abs()));
            if k == 0 || k + 1 == self.places.len() {
                let way = if k == 0 { *along * -1.0 } else { *along };
                most = off(place, way)?.map_or(most, |drop| most.max(drop.abs()));
            }
        }
        Ok((across, most))
    }

    /// The cap `half` out to each side and `h` high on it.
    fn cap(&self, (half, h): (f64, f64)) -> Result<Cap> {
        let (across, most) = self.drops(half)?;
        let balls = across.into_iter().map(|drop| over_face::cap(half, h, drop)).collect::<Option<Vec<f64>>>();
        let balls = balls.ok_or(FusionRefusal::Invalid("a fusion seam too wide for the hollow it runs in: make it narrower"))?;
        let under = most + h;
        // (each round is still widening where its section ends)
        if balls.iter().any(|ball| h + under >= *ball) {
            return bad("a fusion seam too wide for how its sheet curves: make it narrower");
        }
        Ok(Cap { h, under, balls })
    }

    /// The layer `high` over the face, `half` to each side of the path `laid` seen along `u`.
    fn layer(&self, laid: &[crate::weld_seam::Laid], u: [f64; 3], [half, reach, high]: [f64; 3], tol: f64) -> Result<Body> {
        let quarter = affine::rotation([0.0; 3], u, PI / 2.0)?;
        let under = column(laid, u, &quarter, half, reach)?;
        let patch = boolean(&face_sheet(self.body, self.face, tol)?, &under, BoolOp::Intersect)?;
        Ok(thicken(&patch.ok_or(FusionRefusal::Invalid("a fusion seam's part of a face that came out empty"))?, high, false)?)
    }

    /// [`lofted`] through its places.
    fn solid(&self, section: impl Fn(usize) -> Region2, half: impl Fn(usize, Plane) -> Result<Vec<profiles::ProfileCurve>>) -> Result<Body> {
        lofted(&self.places, section, half, |_| 1.0)
    }

    /// The cap `cap`, run on down into the sheet.
    fn dome(&self, cap: &Cap, sizes: &Sizes, tol: f64) -> Result<Body> {
        let rim = |k: usize| level_rim(cap.balls[k], cap.h + cap.under);
        self.solid(
            |k| dome_section(rim(k), -cap.under, cap.h),
            |k, plane| sizes.dome(plane, (rim(k), cap.h + cap.under), -cap.under, 1.0, false, tol),
        )
    }
}

/// The points between two clicks `ends`, `steps` steps apart.
fn between([start, to]: [[f64; 3]; 2], steps: usize) -> Vec<[f64; 3]> {
    let way = sub(to, start);
    (0..=steps).map(|k| add(start, scale(way, k as f64 / steps as f64))).collect()
}

/// How many steps a run through `places` takes: as many sections as how far its face turns asks for, one more where it turns, for between
/// two a loft is straight.
fn steps_for(turn: f64) -> usize {
    if turn < 1e-6 { 1 } else { (turn / STEP).ceil() as usize + 1 }
}

fn turned(places: &[(Place, Vec3)]) -> f64 {
    over_face::turn(&places.iter().map(|place| place.0).collect::<Vec<_>>())
}

/// The places on face `face` of `body` that the points `seen` lie over along `u`, at most `reach` from it, each with the way the run that
/// is seen to go `way` goes on there.
fn read(body: &Body, face: usize, seen: &[[f64; 3]], way: [f64; 3], (u, reach): ([f64; 3], f64)) -> Result<Vec<(Place, Vec3)>> {
    let mut places = Vec::with_capacity(seen.len());
    let skin = whole_face(body, face);
    for &p in seen {
        let hits = body.face_hits_by_ray(add(p, scale(u, -reach)), u)?;
        let on = hits.into_iter().filter(|hit| skin.contains(&hit.face));
        let on = on.min_by(|x, y| (x.distance - reach).abs().total_cmp(&(y.distance - reach).abs()));
        let Some((face, at)) = on.map(|hit| (hit.face, hit.point)) else {
            return bad("a fusion seam that leaves the face it starts on: click both its ends on one face");
        };
        let Some(out) = body.face_normal_at(face, at.into())? else {
            return bad("a fusion seam over a sharp point of its face");
        };
        let place = Place { at: at.into(), out };
        let Some(along) = place.along(u.into(), way.into()) else {
            return bad("a fusion seam that runs straight up a wall: click its ends nearer together");
        };
        places.push((place, along));
    }
    Ok(places)
}

/// The points between `ends` that a roll seam's nugget has its sections over, on face `face` of `body` seen along `line` ([`read`]).
pub(crate) fn seen_between(body: &Body, face: usize, ends: [[f64; 3]; 2], line: ([f64; 3], f64)) -> Result<Vec<[f64; 3]>> {
    let way = sub(ends[1], ends[0]);
    Ok(between(ends, steps_for(turned(&read(body, face, &between(ends, READ), way, line)?))))
}

/// [`read`], each place with how far the face lies under its level `half` out to each side of the run.
pub(crate) fn faying_places(
    body: &Body,
    face: usize,
    seen: &[[f64; 3]],
    way: [f64; 3],
    line: ([f64; 3], f64),
    half: f64,
) -> Result<Vec<(Place, Vec3, f64)>> {
    let run = Run { body, face, places: read(body, face, seen, way, line)? };
    let (drops, _) = run.drops(half)?;
    Ok(run.places.into_iter().zip(drops).map(|((place, along), drop)| (place, along, drop)).collect())
}

/// The solid through `section`, the outline at each of `places` on a plane with y out of the face, and through half of `half`, the outline
/// from the middle out at the first place and the last, turned over each end and `drawn` out along the run there.
pub(super) fn lofted(
    places: &[(Place, Vec3)],
    section: impl Fn(usize) -> Region2,
    half: impl Fn(usize, Plane) -> Result<Vec<profiles::ProfileCurve>>,
    drawn: impl Fn(usize) -> f64,
) -> Result<Body> {
    let sections: Vec<(Frame, Region2)> =
        places.iter().enumerate().map(|(k, (place, along))| (place.section(*along, place.out), section(k))).collect();
    let run = loft_regions(&sections)?;
    let end = |k: usize, first: bool| -> Result<Body> {
        let (place, along) = &places[k];
        let (at, out): ([f64; 3], [f64; 3]) = (place.at.into(), place.out.into());
        // (a half turn about the way out from the run's left behind its start, from its right ahead of its end)
        let left: [f64; 3] = place.section(*along, place.out).x.into();
        let side = if first { left } else { scale(left, -1.0) };
        let half = profiles::revolve_curves(&half(k, Plane { origin: at, side, up: out })?, at, out, PI, true, None)?;
        let drawn = drawn(k);
        if (drawn - 1.0).abs() < 1e-9 {
            return Ok(half);
        }
        let along: [f64; 3] = (*along).into();
        let draw =
            affine::then(&affine::inverse(&weld_repeat::frame([along, left, out], at))?, &weld_repeat::frame([scale(along, drawn), left, out], at))?;
        Ok(transform_matrix(&half, draw)?)
    };
    Ok(solidcraft_kernel::union_all(&[&run, &end(0, true)?, &end(places.len() - 1, false)?])?)
}

/// The fusion seam `weld` on `site` of its `sheets`, of which the first or the last outer face is of any form, the other flat or a tube's as
/// it may be: a run between each two
/// clicks, joined to the one before it, a kind to a kind.
///
/// # Errors
/// A path that is not of straight runs; a weld too wide for how a face curves; a kernel call that failed.
pub(super) fn fusion_seam_on_faces(sheets: &[&Body], site: &SeamSite, weld: &FusionWeld) -> Result<Fusion> {
    let (mut start, mut pieces): (_, Vec<SpotPiece>) = (weld.start, Vec::new());
    for &piece in &weld.path {
        let made = one_run(sheets, site, &FusionWeld { start, path: vec![piece], ..weld.clone() })?.pieces;
        let ahead = [std::mem::replace(&mut start, piece.to()), piece.to()];
        if pieces.is_empty() {
            pieces = made;
            continue;
        }
        for (all, one) in pieces.iter_mut().zip(made) {
            let deep = 2.0 * (weld.thicknesses.iter().sum::<f64>() + weld.width);
            let whole = super::met(&all.body, &one.body, ahead, deep, weld.width);
            all.body =
                whole.ok_or(FusionRefusal::Invalid("a fusion seam whose two runs do not join at the corner between its clicks: make it narrower"))?;
        }
    }
    Ok(Fusion { pieces, notices: Vec::new() })
}

/// [`fusion_seam_on_faces`] of one straight run.
fn one_run(sheets: &[&Body], site: &SeamSite, weld: &FusionWeld) -> Result<Fusion> {
    const EMPTY: FusionRefusal = FusionRefusal::Invalid("a fusion seam's piece that came out empty");
    let (tol, u, start) = (profiles::zone_tolerance()?, weld.normal, weld.start);
    let [SeamPiece::Line { to }] = weld.path[..] else {
        return bad("on sheets curved more ways than one a fusion seam runs straight from click to click");
    };
    let flat = checked(weld, tol)?;
    let Sizes { t1, cap: (a, h), zone: (top, bottom, deep), .. } = flat;
    let laid = lay(start, &weld.path, u, tol)?;
    let reach = column_reach(sheets, &site.sheets, &laid, u, weld.width)?;
    let (Some(first), Some(last)) = (site.sheets.first(), site.sheets.last()) else { return bad("fewer than two sheets") };
    let (Some(&near), Some(&far)) = (sheets.get(first.sheet), sheets.get(last.sheet)) else {
        return bad("a sheet of the site not in the list");
    };
    // the places of the run on a face, `steps` steps apart, seen along `u` as the clicks are
    let read = |body: &Body, face: usize, steps: usize| read(body, face, &between([start, to], steps), sub(to, start), (u, reach));
    // (the face that turns most says how many)
    let steps = steps_for(turned(&read(near, first.near, READ)?).max(turned(&read(far, last.far, READ)?)));
    let over = Run { body: near, face: first.near, places: read(near, first.near, steps)? };
    let cap = over.cap((a, h))?;
    let below = match flat.root {
        None => None,
        Some(root) => {
            let run = Run { body: far, face: last.far, places: read(far, last.far, steps)? };
            let cap = run.cap(root)?;
            Some((run, cap, root.0))
        }
    };
    // how far the zone runs on past its depth: to below the last face everywhere
    let whole = t1 + deep;
    let past = below.as_ref().map_or(0.0, |(run, cap, _)| {
        let apart = over.places.iter().zip(&run.places).map(|(p, q)| len(sub(q.0.at.into(), p.0.at.into())));
        (apart.fold(0.0, f64::max) - whole).max(0.0) + cap.under
    });
    let slope = (top - bottom) / whole;
    let zone = (top + slope * cap.under, run_on(bottom, slope, past), whole + past);
    // (its walls at a tapered zone's depth, on a face that falls away along the run, are the section's own at each place)
    let layers = [2.0, 3.0].map(|k| k * cap.under);
    let skin = over.layer(&laid, u, [a + layers[0], reach, layers[1]], tol)?;
    let floor = match &below {
        Some((run, cap, half)) => Some(run.layer(&laid, u, [half + 2.0 * cap.under, reach, 3.0 * cap.under + past], tol)?),
        None => None,
    };
    let cut = |body: &Body, by: &Body, op: BoolOp| -> Result<Body> { boolean(body, by, op)?.ok_or(EMPTY) };

    let dome = cut(&over.dome(&cap, &flat, tol)?, &skin, BoolOp::Intersect)?;
    let mut pieces = vec![SpotPiece { body: dome, zone: SpotZone::Core, side: SpotSide::Lower }];
    let own = Sizes { top: -cap.under, zone, ..flat };
    let through = over.solid(
        |_| zone_section([zone.1, zone.0], [-zone.2, cap.under]),
        // (its profile is read into the sheets)
        |_, plane| own.profile(Kind::Zone, Plane { up: scale(plane.up, -1.0), ..plane }, false, tol),
    )?;
    let mut through = cut(&through, &skin, BoolOp::Cut)?;
    if let Some(floor) = &floor {
        through = cut(&through, floor, BoolOp::Cut)?;
    }
    pieces.push(SpotPiece { body: through, zone: SpotZone::Inside, side: SpotSide::Through });
    if let (Some((run, cap, _)), Some(floor)) = (&below, &floor) {
        let root = cut(&run.dome(cap, &flat, tol)?, floor, BoolOp::Intersect)?;
        pieces.push(SpotPiece { body: root, zone: SpotZone::Core, side: SpotSide::Upper });
    }
    Ok(Fusion { pieces, notices: Vec::new() })
}

/// The fusion spot `weld` on `site` of its `sheets`, of which the first outer face is of any form: the seam's sections at its one place,
/// turned once round the way out of the face there, and ended as a seam's are.
///
/// # Errors
/// A weld too wide for how a face curves; a kernel call that failed.
pub(super) fn fusion_spot_on_faces(sheets: &[&Body], site: &SpotSite, weld: &FusionWeld) -> Result<Fusion> {
    const EMPTY: FusionRefusal = FusionRefusal::Invalid("a fusion spot's piece that came out empty");
    let (tol, u) = (profiles::zone_tolerance()?, weld.normal);
    let flat = checked(weld, tol)?;
    let Sizes { t1, t2, cap: (a, h), zone: (top, bottom, deep), .. } = flat;
    let [_, way] = affine::orthonormal_axes(u, [1.0, 0.0, 0.0])?;
    // the spot's place on a face it crosses at `at`: twice, for a run's ends tell how the face falls away along it
    let run = |sheet: usize, face: usize, at: [f64; 3]| -> Result<Run<'_>> {
        let Some(&body) = sheets.get(sheet) else { return bad("a sheet of the site not in the list") };
        Ok(Run { body, face, places: read(body, face, &[at, at], way, (u, weld.width))? })
    };
    let on_spot = |refused| match refused {
        FusionRefusal::Invalid(_) => FusionRefusal::Invalid("a fusion spot too wide for how its sheet curves"),
        other => other,
    };
    let Some(first) = site.sheets.first() else { return bad("fewer than two sheets") };
    let over = run(first.sheet, first.near, add(weld.start, scale(u, -t1)))?;
    let cap = over.cap((a, h)).map_err(on_spot)?;
    let below = match flat.root {
        None => None,
        Some(root) => {
            let at = add(weld.start, scale(u, t2));
            // the last of the sheets it joins, not of all under it
            let ends = |s: &&SpotSheet| {
                let off = sheets.get(s.sheet).and_then(|b| b.closest_to_point(&[s.far], &[], at).ok().flatten());
                off.is_some_and(|c| c.distance <= TOUCH)
            };
            let Some(last) = site.sheets.iter().skip(1).find(ends) else {
                return bad("a fusion weld that melts through round sheets apart along it is not built yet");
            };
            let run = run(last.sheet, last.far, at)?;
            let cap = run.cap(root).map_err(on_spot)?;
            Some((run, cap, root.0))
        }
    };
    // the solid `profile` turns out round the way out of the face of `run`, and the layer over that face
    let spun = |run: &Run, profile: &dyn Fn(Plane) -> Result<Vec<profiles::ProfileCurve>>| -> Result<Body> {
        let (place, along) = &run.places[0];
        let (at, out): ([f64; 3], [f64; 3]) = (place.at.into(), place.out.into());
        let side: [f64; 3] = place.section(*along, place.out).x.into();
        Ok(profiles::revolve_curves(&profile(Plane { origin: at, side, up: out })?, at, out, TAU, true, None)?)
    };
    let dome = |run: &Run, cap: &Cap| {
        let high = cap.h + cap.under;
        spun(run, &|plane| flat.dome(plane, (level_rim(cap.balls[0], high), high), -cap.under, 1.0, false, tol))
    };
    let layer = |run: &Run, half: f64, high: f64| -> Result<Body> {
        let place = &run.places[0].0;
        let slab = mark_slab(&face_sheet(run.body, run.face, tol)?, place.at.into(), place.out.into(), half, high);
        Ok(slab.map_err(|_| FusionRefusal::Invalid("a fusion spot's part of a face that came out empty"))??)
    };
    let cut = |body: &Body, by: &Body, op: BoolOp| -> Result<Body> { boolean(body, by, op)?.ok_or(EMPTY) };

    let skin = layer(&over, a + 2.0 * cap.under, 3.0 * cap.under)?;
    let mut pieces = vec![SpotPiece { body: cut(&dome(&over, &cap)?, &skin, BoolOp::Intersect)?, zone: SpotZone::Core, side: SpotSide::Lower }];
    // how far the zone runs on past its depth: to below the last face everywhere
    let past = below.as_ref().map_or(0.0, |(_, cap, _)| cap.under);
    let slope = (top - bottom) / (t1 + deep);
    let zone = (top + slope * cap.under, run_on(bottom, slope, past), t1 + deep + past);
    let own = Sizes { top: -cap.under, zone, ..flat };
    let through = spun(&over, &|plane| own.profile(Kind::Zone, Plane { up: scale(plane.up, -1.0), ..plane }, false, tol))?;
    let mut through = cut(&through, &skin, BoolOp::Cut)?;
    let mut root = None;
    if let Some((run, cap, half)) = &below {
        let floor = layer(run, half + 2.0 * cap.under, 3.0 * cap.under + past)?;
        through = cut(&through, &floor, BoolOp::Cut)?;
        root = Some(SpotPiece { body: cut(&dome(run, cap)?, &floor, BoolOp::Intersect)?, zone: SpotZone::Core, side: SpotSide::Upper });
    }
    pieces.push(SpotPiece { body: through, zone: SpotZone::Inside, side: SpotSide::Through });
    pieces.extend(root);
    Ok(Fusion { pieces, notices: Vec::new() })
}
