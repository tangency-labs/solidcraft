//! A lapped seam on cones about one axis, one lapped in the other (a hopper, a reducer, a funnel's sleeve; H102): from one
//! click level all the way round, on half a cone from side to side; or through two clicks and more (H111), each run level round them,
//! straight along their wall, or climbing it askew, as evenly as it turns (H120). An arc or laser weld by
//! [`crate::weld_fusion::fusion_seam_on_cone`], a roll seam by its marks and its nugget. [`super::round_seam`] does the same on tubes. Walls
//! of unequal slope take a level seam, as far apart as its two rims see them.

use std::f64::consts::TAU;

use cad_geom::about_line::reach_round;
use cad_geom::taper::{Course, Taper};
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::profiles::zone_tolerance;
use solidcraft_kernel::{Body, BoolOp, EdgeCurveKind, FaceSurface, PathSeg, affine, face_surface};

use super::round_seam::HAND;
use super::{
    BuiltWeld, Heat, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, arr, fit_up, fusion_depth, heat, lengths, named, picked, run_length,
    seam_shows, sheets_fit, size, spot_stack, vadd, vscale,
};
use crate::weld::WeldSettings;
use crate::weld_fusion::{FusionShape, FusionWeld, fusion_seam_on_cone};
use crate::weld_rolled::{band_on_cone, corner_on_cone};
use crate::weld_seam::{SeamRefusal, SeamShows, nugget_on_cone};
use crate::weld_spot::{MARKS, MarkTop, SpotNotice, SpotSheet};

type P3 = [f64; 3];

/// How far before the face clicked the line into the sheets starts (mm).
const BEFORE: f64 = 0.01;

/// How near two directions or slopes are the same (rad).
const SAME: f64 = 1e-6;

/// Why a seam on a cone is refused, in the user's words.
const NOT_THESE: WeldBuildRefusal = WeldBuildRefusal::Picks(
    "a seam on a cone needs a second cone lapped against it under the click, about the same axis: click where the two lie on each other",
);
const CUT: WeldBuildRefusal = WeldBuildRefusal::Picks(
    "a hole, a notch or a slanted end cuts this cone's wall: click the seam's start and its end on one stretch of it, clear of the cut",
);
const ONE_FACE: WeldBuildRefusal = WeldBuildRefusal::Picks("a seam through several clicks on a cone needs them all on the same cone face");
const ONE_PLACE: WeldBuildRefusal = WeldBuildRefusal::Picks("the seam's clicks lie at one place on the cone: click its end further on");
const PAST_ROUND: WeldBuildRefusal = WeldBuildRefusal::Picks("the clicks go round the cone more than once: one click runs the seam all the way round");
const NARROW: WeldBuildRefusal =
    WeldBuildRefusal::Picks("this piece of a cone is too narrow there for the seam: make the seam narrower, or click where the cone is wider");
const UNEQUAL: WeldBuildRefusal = WeldBuildRefusal::Picks(
    "these cones are not equally steep, so they part along their wall: the seam runs level round them only, where they lie on each other",
);
const TURNS: WeldBuildRefusal =
    WeldBuildRefusal::Picks("the seam's two runs do not join at the corner between its clicks: make the seam narrower, or lay two seams");

/// A cone's wall between two level rims, or its apex and one: how far from the apex along it they are, and, of a piece of a cone, the ways
/// from the axis to its straight sides and how far round it goes between them.
struct Wall {
    taper: Taper,
    reach: [f64; 2],
    piece: Option<(Vec<Vec3>, f64)>,
}

/// One cone of the lap: its two walls where the line in from the click meets them.
struct Sheet {
    part: usize,
    faces: [usize; 2],
    walls: [Taper; 2],
    /// How far along that line each wall is, and how far each goes on from there along itself, towards the apex and away from it.
    at: [f64; 2],
    reach: [[f64; 2]; 2],
    /// How far each reaches round the axis behind the seam's start and ahead of it (rad); `None`: all the way.
    round: [Option<[f64; 2]>; 2],
}

/// A seam on lapped cones.
struct ConeSeam {
    /// The face clicked, and where the seam starts on it.
    lead: Picked,
    start: P3,
    /// The unit direction out of that face.
    out: P3,
    /// Its runs, each from where the one before it ends.
    runs: Vec<(Vec3, Course)>,
    /// How far the clicks lie off that, at most: of the level runs, and of those along the wall.
    off: [f64; 2],
    /// Whether the other cones are found under the click, not picked.
    found: bool,
    /// The cones, the one clicked first.
    sheets: Vec<Sheet>,
}

/// Face `face` of `body` where it is a cone's [`Wall`].
fn wall(body: &Body, face: usize, zone: f64) -> Option<Wall> {
    let Some(FaceSurface::Cone { apex, axis, half_angle }) = face_surface(body, face) else { return None };
    let taper = Taper { apex, axis: axis.vec(), half: half_angle };
    // (each level with the turn its arcs make)
    let (mut rims, mut sides): (Vec<(f64, f64)>, Vec<Vec3>) = (Vec::new(), Vec::new());
    for e in body.rim_edges(&[face]).ok()? {
        let (center, axis, span) = match body.edge_curve_kind(e) {
            EdgeCurveKind::Circle { center, axis, span, .. } => (center, axis, span),
            EdgeCurveKind::Line => {
                let edges = body.edge_faces_and_points();
                let points = &edges.get(e)?.1;
                sides.push(taper.straight([*points.first()?, *points.last()?], zone)?);
                continue;
            }
            _ => return None,
        };
        if !cad_geom::about_line::same_line((center, axis.vec()), (taper.apex, taper.axis), SAME, zone) {
            return None;
        }
        let level = taper.along_at_level(center);
        match rims.iter_mut().find(|(l, _)| (*l - level).abs() <= zone) {
            Some((_, turn)) => *turn += span.abs(),
            None => rims.push((level, span.abs())),
        }
    }
    let (reach, [one, other]) = match rims[..] {
        [(a, one), (b, other)] => ([a.min(b), a.max(b)], [one, other]),
        [(a, one)] => ([0.0, a], [one; 2]),
        _ => return None,
    };
    let whole = one >= TAU - SAME && other >= TAU - SAME;
    // (a piece's two rims go as far round as each other)
    if whole != sides.is_empty() || (one - other).abs() > SAME {
        return None;
    }
    Some(Wall { taper, reach, piece: (!whole).then_some((sides, one)) })
}

/// The faces of `lead` that are cones: its own, or of an edge the ones beside it.
fn cone_faces(lead: &Picked, parts: &[(&str, &Body)]) -> Vec<usize> {
    let Some((_, body)) = parts.get(lead.part) else { return Vec::new() };
    let mut faces: Vec<usize> = if lead.edge {
        body.edge_faces_and_points().get(lead.index).map_or_else(Vec::new, |(faces, _)| faces.iter().map(|&f| f as usize).collect())
    } else {
        vec![lead.index]
    };
    faces.retain(|&f| matches!(face_surface(body, f), Some(FaceSurface::Cone { .. })));
    faces
}

/// The runs through `clicks` on the wall `on`, each level round it or straight along it, where it is as near to that as a hand clicks
/// ([`HAND`]), else askew; and how far the clicks are off that at most. Runs on the same way are one.
fn runs(on: &Taper, clicks: &[Vec3]) -> Result<(Vec<(Vec3, Course)>, [f64; 2])> {
    let (mut runs, mut most): (Vec<(Vec3, Course)>, [f64; 2]) = (Vec::new(), [0.0; 2]);
    let Some(&(mut a)) = clicks.first() else { return Err(ONE_PLACE) };
    for &b in &clicks[1..] {
        if run_length([arr(a), arr(b)]) <= TOUCH {
            continue;
        }
        let (course, off) = on.between(a, b, HAND, TOUCH).ok_or(ONE_PLACE)?;
        let kind = usize::from(matches!(course, Course::Along(_)));
        most[kind] = most[kind].max(off);
        let longer = match (runs.last(), course) {
            (Some(&(from, Course::Round(so_far))), Course::Round(more)) if so_far * more > 0.0 => Some((from, Course::Round(so_far + more))),
            (Some(&(from, Course::Along(so_far))), Course::Along(more)) if so_far * more > 0.0 => Some((from, Course::Along(so_far + more))),
            _ => None,
        };
        if matches!(longer, Some((_, Course::Round(angle))) if angle.abs() > TAU + SAME) {
            return Err(PAST_ROUND);
        }
        if longer.is_some() {
            runs.pop();
        }
        runs.push(longer.unwrap_or((a, course)));
        a = on.ends(a, course).ok_or(ONE_PLACE)?;
    }
    if runs.is_empty() { Err(ONE_PLACE) } else { Ok((runs, most)) }
}

/// The seam `s` names on lapped cones; the error why not, `None` for a seam on no cone.
fn read(s: &WeldSettings, parts: &[(&str, &Body)]) -> std::result::Result<ConeSeam, Option<WeldBuildRefusal>> {
    if !matches!(heat(s), Ok(Heat::Resistance | Heat::Fusion(_))) {
        return Err(None);
    }
    let line = picked(s, "line", parts).map_err(|_| None)?;
    let lead = *line.first().ok_or(None)?;
    let cones = cone_faces(&lead, parts);
    if cones.is_empty() {
        return Err(None);
    }
    let own: Vec<Picked> = line.iter().filter(|p| p.part == lead.part).copied().collect();
    let (click, w, zone) = (Vec3::from(lead.at.ok_or(None)?), size(s, "w").map_err(Some)?, zone_tolerance().map_err(|_| None)?);
    let body = parts.get(lead.part).ok_or(None)?.1;
    let (face, Wall { taper: on, reach: [low, high], .. }) =
        cones.into_iter().find_map(|f| Some((f, wall(body, f, zone)?))).ok_or(Some(CUT))?;
    if own.len() > 1 && own.iter().any(|p| p.edge || p.index != lead.index) {
        return Err(Some(ONE_FACE));
    }
    // through the click, or the seam's width in from the edge clicked, as from a straight one
    let clicked = on.along(click);
    let along = match lead.edge {
        true if clicked - low < high - clicked => low + w,
        true => high - w,
        false => clicked,
    };
    if !(low..=high).contains(&along) {
        return Err(Some(NARROW));
    }
    let mut start = on.at(on.way(click).ok_or(None)?, along);
    let clicks: Vec<Vec3> = std::iter::once(start).chain(own.iter().skip(1).filter_map(|p| p.at).map(Vec3::from)).collect();
    let whole = || (vec![(start, Course::Round(TAU))], [0.0; 2]);
    let (mut runs, off) = if own.len() == 1 { whole() } else { runs(&on, &clicks).map_err(Some)? };
    let out_at = |start: Vec3| -> Option<P3> { Some(arr(body.face_normal_at(face, start).ok().flatten()?)) };
    let mut out = out_at(start).ok_or(None)?;
    let area = picked(s, "area", parts).map_err(|_| None)?;
    let below: Vec<usize> = named(&[&line, &area]).into_iter().filter(|&i| i != lead.part).collect();
    let order = spot_stack(lead.part, face, &below, arr(start), parts).map_err(|_| Some(NOT_THESE))?;
    let from = vadd(arr(start), vscale(out, BEFORE));
    let cone = |&part: &usize| {
        let sheet = parts.get(part)?.1;
        let mut hits = sheet.face_hits_by_ray(from, vscale(out, -1.0)).ok()?;
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        let [near, far, ..] = &hits[..] else { return None };
        let read = |face: usize, distance: f64| {
            let Wall { taper, reach: [low, high], piece } = wall(sheet, face, zone).filter(|wall| on.about_same(&wall.taper, SAME, zone))?;
            let at = taper.along(vadd(from, vscale(out, -distance)).into());
            let round = match piece {
                Some((sides, span)) => Some(reach_round(on.axis, on.way(start)?, &sides, span)?),
                None => None,
            };
            Some((taper, [at - low, high - at], round))
        };
        let (a, b) = (read(near.face, near.distance)?, read(far.face, far.distance)?);
        Some(Sheet {
            part,
            faces: [near.face, far.face],
            walls: [a.0, b.0],
            at: [near.distance, far.distance],
            reach: [a.1, b.1],
            round: [a.2, b.2],
        })
    };
    let mut sheets: Vec<Sheet> = order.iter().filter_map(cone).collect();
    sheets.sort_by(|a, b| a.at[0].total_cmp(&b.at[0]));
    if below.is_empty() {
        // (found, not picked: one apart past the second is another part, as under a spot)
        let apart = (2..sheets.len()).find(|&k| sheets[k].at[0] - sheets[k - 1].at[1] > zone);
        sheets.truncate(apart.unwrap_or(sheets.len()));
        if sheets.get(1).map(|sheet| &sheet.part) != order.get(1) {
            return Err(Some(NOT_THESE));
        }
    } else if sheets.len() < order.len() {
        return Err(Some(NOT_THESE));
    }
    if sheets.len() < 2 || sheets[0].part != lead.part {
        return Err(Some(NOT_THESE));
    }
    let unequal = sheets.iter().flat_map(|sheet| &sheet.walls).any(|wall| on.opens(wall) > SAME);
    if unequal && runs.iter().any(|(_, course)| !matches!(course, Course::Round(_))) {
        return Err(Some(UNEQUAL));
    }
    // from one click on pieces of cones from side to side, its ends as far in from those as its rims from an edge clicked
    let sides = sheets.iter().flat_map(|sheet| sheet.walls.iter().zip(&sheet.round)).filter_map(|(wall, round)| Some((wall, (*round)?)));
    let mut room: Option<[f64; 2]> = None;
    for (wall, [behind, ahead]) in sides {
        let end = w / wall.radius(along.min(wall.along(start)));
        let [a, b] = room.unwrap_or([f64::INFINITY; 2]);
        room = Some([a.min(behind - end), b.min(ahead - end)]);
    }
    if let Some([behind, ahead]) = room.filter(|_| own.len() == 1) {
        if behind + ahead <= SAME {
            return Err(Some(NARROW));
        }
        start = on.ends(start, Course::Round(-behind)).ok_or(None)?;
        out = out_at(start).ok_or(None)?;
        runs = vec![(start, Course::Round(behind + ahead))];
        for [from, to] in sheets.iter_mut().flat_map(|sheet| sheet.round.iter_mut()).flatten() {
            (*from, *to) = (*from - behind, *to + behind);
        }
    }
    let lead = Picked { index: face, at: Some(arr(start)), edge: false, ..lead };
    Ok(ConeSeam { lead, start: arr(start), out, runs, off, found: below.is_empty(), sheets })
}

impl ConeSeam {
    /// The wall clicked.
    fn on(&self) -> &Taper {
        &self.sheets[0].walls[0]
    }

    /// The circle, the arcs and the lines it runs along on the face clicked; a run askew in short lines on it.
    fn path(&self) -> Vec<PathSeg> {
        let segs = |&(a, course): &(Vec3, Course)| match course {
            Course::Round(angle) => vec![PathSeg::Arc { a, center: self.on().foot(a), axis: self.on().axis * angle.signum(), angle: angle.abs() }],
            Course::Along(_) => vec![PathSeg::Line { a, b: self.on().ends(a, course).unwrap_or(a) }],
            Course::Askew { .. } => self.on().points(a, course).windows(2).map(|p| PathSeg::Line { a: p[0], b: p[1] }).collect(),
        };
        self.runs.iter().flat_map(segs).collect()
    }

    /// The courses of `run`, a stretch of [`ConeSeam::path`], each with where it starts on the face, the short lines of a run askew as one
    /// again; none of no length.
    fn stretches(&self, run: &[PathSeg]) -> Vec<(P3, Course)> {
        // (a course of its own, or which of the seam's runs it is of; the shares of that it goes from and to)
        let mut out: Vec<(Option<usize>, Vec3, Course, [f64; 2])> = Vec::new();
        for seg in run {
            let (from, to) = (seg.start(), seg.end());
            let of = self.runs.iter().enumerate().find_map(|(k, &(a, course))| Some((k, a, course, self.on().shares(a, course, [from, to], TOUCH)?)));
            if let Some((k, a, course, shares)) = of {
                match out.last_mut() {
                    Some((Some(last), _, _, so_far)) if *last == k => so_far[1] = shares[1],
                    _ => out.push((Some(k), a, course, shares)),
                }
                continue;
            }
            let course = match seg {
                PathSeg::Arc { axis, angle, .. } => Course::Round(angle * affine::distance_along([0.0; 3], arr(self.on().axis), arr(*axis)).signum()),
                _ => Course::Along(self.on().along(to) - self.on().along(from)),
            };
            out.push((None, from, course, [0.0, 1.0]));
        }
        let placed = |(_, a, course, [from, to]): (Option<usize>, Vec3, Course, [f64; 2])| {
            let (start, course) = (self.on().ends(a, course.part(from))?, course.part(to - from));
            (self.on().length(start, course) > TOUCH).then(|| (arr(start), course))
        };
        out.into_iter().filter_map(placed).collect()
    }

    /// How far its runs go from its start, the least and the most: along the wall (positive away from the apex), and round the axis (rad).
    fn goes(&self) -> [[f64; 2]; 2] {
        let (mut at, mut goes) = ([0.0_f64; 2], [[0.0_f64; 2]; 2]);
        for (_, course) in &self.runs {
            let (angle, along) = course.goes();
            at[0] += along;
            at[1] += angle;
            for (at, [low, high]) in at.iter().zip(&mut goes) {
                (*low, *high) = (low.min(*at), high.max(*at));
            }
        }
        goes
    }

    /// The least room beside the seam on the wall `side` of `sheet`, and past its ends: to its rims, and to the straight sides of a piece
    /// of a cone where it is narrowest.
    fn room(&self, sheet: &Sheet, side: usize) -> f64 {
        let [[down, up], [back, on]] = self.goes();
        let [low, high] = sheet.reach[side];
        let rims = (low + down).min(high - up);
        let Some([behind, ahead]) = sheet.round[side] else { return rims };
        let taper = &sheet.walls[side];
        let narrowest = taper.radius(taper.along(vadd(self.start, vscale(self.out, BEFORE - sheet.at[side])).into()) + down);
        rims.min((behind + back).min(ahead - on) * narrowest)
    }

    /// Refuses a seam nearer to a cone's rim than `half` its width.
    fn clear_of_rims(&self, half: f64, order: &[usize], parts: &[(&str, &Body)]) -> Result<()> {
        for (k, sheet) in self.sheets.iter().enumerate() {
            for (side, face) in sheet.faces.into_iter().enumerate() {
                if self.room(sheet, side) < half - SAME {
                    return Err(WeldBuildRefusal::from(SeamRefusal::EdgeInsideSeam { sheet: k, face }).on_sheets(order, parts));
                }
            }
        }
        Ok(())
    }

    /// How far each cone starts past the end of the one before it, and what is told of it: under the rim of a seam `w` wide where they are
    /// furthest apart, of two not equally steep.
    fn fits(&self, w: f64, zone: f64) -> (Vec<f64>, Vec<SpotNotice>) {
        let gaps: Vec<f64> = self.sheets.windows(2).map(|pair| pair[1].at[0] - pair[0].at[1]).collect();
        let opens = |pair: &[Sheet]| pair[1].walls[0].opens(&pair[0].walls[1]) * w / 2.0;
        let widest = gaps.iter().zip(self.sheets.windows(2)).map(|(gap, pair)| if *gap < -zone { *gap } else { gap + opens(pair) });
        let widest: Vec<f64> = widest.collect();
        let told = widest.iter().enumerate().filter_map(|(k, &gap)| match gap {
            g if g > zone => Some(SpotNotice::Gap { sheet: k + 1, gap }),
            g if g < -zone => Some(SpotNotice::Overlap { sheet: k + 1, overlap: -gap }),
            _ => None,
        });
        let told = told.collect();
        (gaps, told)
    }


    /// The seam welded by a fusion process, each of its From/To and lengths a seam with both its ends.
    fn melted(&self, s: &WeldSettings, parts: &[(&str, &Body)], shape: FusionShape) -> Result<BuiltWeld> {
        let path = self.path();
        let laid = lengths::stretches(s, parts, &path, false)?;
        let order: Vec<usize> = self.sheets.iter().map(|sheet| sheet.part).collect();
        let zone = zone_tolerance().map_err(|e| super::KernelError::Failed(format!("zone tolerance: {e}")))?;
        let width = size(s, "w")?;
        self.clear_of_rims(width / 2.0, &order, parts)?;
        let stack: Vec<SpotSheet> = self
            .sheets
            .iter()
            .enumerate()
            .map(|(sheet, cone)| SpotSheet { sheet, near: cone.faces[0], far: cone.faces[1], thickness: cone.at[1] - cone.at[0] })
            .collect();
        let (gaps, off) = self.fits(width, zone);
        let (thicknesses, left) = sheets_fit::fused(s, &stack, (&gaps[..], &off[..]), !self.found, &order, parts)?;
        // (of a stack found the first two are joined, as `fused` reads it)
        let last = if self.found { &self.sheets[1] } else { &self.sheets[self.sheets.len() - 1] };
        let outside = self.on().out(self.start.into()).is_some_and(|out| super::dot(arr(out), self.out) > 0.0);
        let mut built = BuiltWeld { bodies: Vec::new(), notices: left };
        let whole = [path.clone()];
        for run in laid.as_ref().map_or(&whole[..], |laid| laid.runs.as_slice()) {
            let mut bodies: Vec<Body> = Vec::new();
            for (from, course) in self.stretches(run) {
                let Some(out) = self.on().out(from.into()) else { continue };
                // (into the sheets there, round the axis from the start)
                let normal = vscale(arr(out), if outside { -1.0 } else { 1.0 });
                let start = vadd(from, vscale(normal, thicknesses.first().copied().unwrap_or(0.0)));
                let weld = FusionWeld { start, path: Vec::new(), normal, thicknesses: thicknesses.clone(), width, shape, depth: fusion_depth(s) };
                let made = fusion_seam_on_cone(&weld, [self.on(), &last.walls[1]], course)?;
                let own: Vec<Body> = made.pieces.into_iter().map(|piece| piece.body).collect();
                if bodies.is_empty() { bodies = own } else { self.joined(&mut bodies, &own, (from.into(), course), width)? }
            }
            built.bodies.extend(bodies);
        }
        let Some(laid) = laid else { return Ok(lengths::along_curves(s, parts, built, &path)) };
        built.notices.extend(laid.notices);
        Ok(built)
    }

    /// Its marks, a band a zone on the outermost and on the innermost face, its nugget, as asked, and how the sheets fit.
    fn marks(&self, s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<BuiltWeld> {
        let (marked, nugget) = match seam_shows(s) {
            SeamShows::Marks => (true, None),
            SeamShows::MarksAndNugget { depth } => (true, Some(depth)),
            SeamShows::Nugget { depth } => (false, Some(depth)),
        };
        if s.seam_pitch.is_some() {
            return Err(SeamRefusal::Invalid("a seam on cones is laid as one band, not as spots at a pitch: leave the spot pitch out").into());
        }
        let MarkTop::Flat { thickness } = MARKS.top else {
            return Err(SeamRefusal::Invalid("seam marks that are not flat").into());
        };
        let (w, zone) = (size(s, "w")?, zone_tolerance().map_err(|e| super::KernelError::Failed(format!("zone tolerance: {e}")))?);
        if !(w.is_finite() && thickness * w >= zone) {
            return Err(SeamRefusal::Invalid("a seam so narrow that its marks are thinner than the zone tolerance").into());
        }
        let h = thickness * w;
        let order: Vec<usize> = self.sheets.iter().map(|sheet| sheet.part).collect();
        let [core, band, edge] = [MARKS.core, MARKS.band, MARKS.edge].map(|f| f * w / 2.0);
        self.clear_of_rims(band - zone, &order, parts)?;
        let room = self.sheets.iter().flat_map(|sheet| [0, 1].map(|side| self.room(sheet, side))).fold(edge, f64::min);
        // (beside a run along the wall the rims are at its ends)
        let edge = if self.runs.iter().any(|(_, course)| matches!(course, Course::Along(_))) { edge } else { room.max(band) };
        let mut spans = vec![[-core, core], [-band, -core], [core, band]];
        let mut halves = vec![core, band];
        // (an edge zone held to the band's width is not drawn)
        if edge - band >= zone {
            spans.extend([[-edge, -band], [band, edge]]);
            halves.push(edge);
        }
        let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
        let (first, last) = (&self.sheets[0], &self.sheets[self.sheets.len() - 1]);
        let at = |distance: f64| vadd(self.start, vscale(self.out, BEFORE - distance));
        if marked && self.runs.len() > 1 {
            for (wall, deep, away) in [(&first.walls[0], 0.0, -1.0), (&last.walls[1], last.at[1] - BEFORE, 1.0)] {
                built.bodies.extend(self.turning_marks(wall, (deep, away), h, &halves)?);
            }
        } else if marked {
            for (wall, p, away) in [(&first.walls[0], self.start, 1.0), (&last.walls[1], at(last.at[1]), -1.0)] {
                for (span, (_, course)) in spans.iter().flat_map(|span| self.runs.iter().map(move |run| (span, run))) {
                    built.bodies.push(band_on_cone(wall, p, vscale(self.out, away), h, *span, *course).map_err(SeamRefusal::from)?);
                }
            }
        }
        if let Some(depth) = nugget {
            let [first, second] = &self.sheets[..] else {
                let why = "a seam's nugget is drawn between two sheets only: choose the marks alone for more sheets";
                return Err(SeamRefusal::Invalid(why).into());
            };
            let thick = [first, second].map(|sheet| sheet.at[1] - sheet.at[0]);
            let deep = (first.at[1] + second.at[0]) / 2.0 - BEFORE;
            let outside = self.on().out(self.start.into()).is_some_and(|out| super::dot(arr(out), self.out) > 0.0);
            let mut bodies: Vec<Body> = Vec::new();
            for &(from, course) in &self.runs {
                let Some(out) = self.on().out(from) else { continue };
                // (its lower side in the sheet clicked)
                let into = vscale(arr(out), if outside { -1.0 } else { 1.0 });
                let own = nugget_on_cone(thick, depth, w, (vadd(arr(from), vscale(into, deep)), into), &second.walls[0], course)?;
                if bodies.is_empty() { bodies.push(own) } else { self.joined(&mut bodies, &[own], (from, course), w)? }
            }
            built.bodies.extend(bodies);
        }
        built.notices.extend(self.fits(w, zone).1.into_iter().map(|notice| fit_up(notice, None, &order, parts)));
        Ok(built)
    }

    /// The marks, `h` high, of a seam that turns, on the wall `wall`, `deep` under the face clicked, on its side `away` (1: on into the
    /// sheets), a body a zone: all its runs and the outer sides of its corners, out to each of `halves` on both sides, less the zone within.
    fn turning_marks(&self, wall: &Taper, (deep, away): (f64, f64), h: f64, halves: &[f64]) -> Result<Vec<Body>> {
        let outside = self.on().out(self.start.into()).is_some_and(|out| super::dot(arr(out), self.out) > 0.0);
        let (mut zones, mut within): (Vec<Body>, Option<Body>) = (Vec::new(), None);
        for &half in halves {
            let mut all: Vec<Body> = Vec::new();
            for (k, &(from, course)) in self.runs.iter().enumerate() {
                let Some(out) = self.on().out(from) else { continue };
                let into = vscale(arr(out), if outside { -1.0 } else { 1.0 });
                let (p, away) = (vadd(arr(from), vscale(into, deep)), vscale(into, away));
                all.push(band_on_cone(wall, p, away, h, [-half, half], course).map_err(SeamRefusal::from)?);
                if let Some(&(_, before)) = k.checked_sub(1).and_then(|k| self.runs.get(k)) {
                    all.extend(corner_on_cone(wall, p, away, [h, half], [before, course]).map_err(SeamRefusal::from)?);
                }
            }
            let all = solidcraft_kernel::union_all(&all.iter().collect::<Vec<_>>()).map_err(|_| TURNS)?;
            zones.push(match &within {
                Some(within) => solidcraft_kernel::boolean(&all, within, BoolOp::Cut).ok().flatten().ok_or(TURNS)?,
                None => all.clone(),
            });
            within = Some(all);
        }
        Ok(zones)
    }

    /// What the user is told of clicks that a hand put off the runs they were taken for.
    fn straightened(&self) -> Vec<WeldNotice> {
        let [level, along] = self.off;
        let mut told = Vec::new();
        if level > TOUCH {
            told.push(format!("The clicks lie up to {level:.2} mm off level: the seam runs level round the cone from its first click."));
        }
        if along > TOUCH {
            told.push(format!(
                "The clicks lie up to {along:.2} mm beside the line along the cone: the seam runs straight along it from its first click."
            ));
        }
        told.into_iter().map(WeldNotice::Curved).collect()
    }

    /// The bodies `own` of the run `course` from `from`, `w` wide, joined to those of `all`, whose run ends there, a kind to a kind.
    fn joined(&self, all: &mut [Body], own: &[Body], (from, course): (Vec3, Course), w: f64) -> Result<()> {
        let on = self.on().sets_off(from, course).filter(|_| own.len() == all.len()).ok_or(TURNS)?;
        let radius = self.on().radius(self.on().along(from));
        for (all, one) in all.iter_mut().zip(own) {
            let both = crate::weld_fusion::met(all, one, [arr(from), arr(from + on)], radius, w).ok_or(TURNS)?;
            *all = both;
        }
        Ok(())
    }
}

/// The place a seam on lapped cones starts at, and its path. `None` for any other seam.
pub(super) fn ring(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(Picked, Vec<PathSeg>)> {
    read(s, parts).ok().map(|seam| (seam.lead, seam.path()))
}

/// Why the seam `s`, clicked on a cone, is none that is built on cones, in plain words: told in place of what the builders of flat sheets
/// and tubes say of it. `None` for any other seam.
pub(super) fn why_not(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldBuildRefusal> {
    read(s, parts).err().flatten()
}

/// The seam `s` on lapped cones, cut to its lengths. `None` for any other seam, and for one that another builder may take ([`why_not`]).
pub(super) fn laid(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Result<BuiltWeld>> {
    let seam = match read(s, parts) {
        Ok(seam) => seam,
        Err(why) => {
            let line = picked(s, "line", parts).ok()?;
            let lead = line.first()?;
            let (alone, zone) = (line.iter().filter(|p| p.part == lead.part).count() == 1, zone_tolerance().ok()?);
            let body = parts.get(lead.part)?.1;
            let readable = || cone_faces(lead, parts).into_iter().any(|f| wall(body, f, zone).is_some());
            return why.filter(|_| alone && readable()).map(Err);
        }
    };
    let built = match heat(s) {
        Ok(Heat::Fusion(shape)) => seam.melted(s, parts, shape),
        _ => seam.marks(s, parts).map(|built| lengths::along_curves(s, parts, built, &seam.path())),
    };
    Some(built.map(|mut built| {
        built.notices.extend(seam.straightened());
        built
    }))
}
