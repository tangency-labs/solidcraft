//! Tacks and edge welds on rolled sheet (#24180 B6-1, B6-5, B6-6, B6-11). The seam of a rolled tube or of
//! two half shells lies between two flat ends whose sheet curves away beside them, and
//! [`find_joints`](crate::weld_joints::find_joints) knows flush joints between flat faces only: it is read
//! here on the ends themselves. And tacks round a circle a slit opens, the tube's foot on a plate or the
//! butt of two rolled tubes: beside the slit, not in it.

use std::collections::BTreeMap;

use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{Body, BoolOp, EdgeCurveKind, FaceSurface, extrude_planar_regions, face_surface};

use super::{
    BuiltWeld, Picked, Result, TOUCH, WeldNotice, arr, counter_clockwise, cross, distance_within, dot, edge, named, on_face, picked, to_segment,
    vadd, vscale, vsub, vunit,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_edge::EDGE_MELT;
use crate::weld_joints::DEFAULT_REACH_MM;
use crate::weld_tolerance::Level;

type P3 = [f64; 3];

/// Faces looking at each other within 20° are two ends of a seam (cos 20°), as a butt weld takes them.
const FACING: f64 = 0.939_692_620_785_908_4;
/// The least angle a sheet's end makes with its skin (cos 60°): a flat the skin runs on into (a box
/// section's wall between two bends) is no end.
const LEAN: f64 = 0.5;
/// How far into the sheet from its end its skin is asked for (mm).
const IN: f64 = 0.5;

fn length(v: P3) -> f64 {
    dot(v, v).sqrt()
}

/// How far `p` lies from the line through `on` along the unit `along`.
fn off_line(p: P3, on: P3, along: P3) -> f64 {
    length(cross(vsub(p, on), along))
}

/// One long edge of a sheet's end, and the curved skin beyond it.
#[derive(Clone, Copy)]
struct Toe {
    edge: usize,
    skin: usize,
    ends: [P3; 2],
    /// The skin's outward normal there.
    out: P3,
}

/// The flat end of a rolled sheet, between its two curved skins.
#[derive(Clone, Copy)]
struct End {
    part: usize,
    face: usize,
    n: P3,
    along: P3,
    toes: [Toe; 2],
}

/// The ends of rolled sheet on `body`: its flat faces with two parallel straight edges on curved faces.
fn ends_of(part: usize, body: &Body) -> Vec<End> {
    let normal = |f: usize| body.face_plane_normal(f).ok().flatten().map(|n| n.value);
    let mut found: BTreeMap<usize, Vec<Toe>> = BTreeMap::new();
    for (edge, (faces, points)) in body.edge_faces_and_points().iter().enumerate() {
        let ([f, g], Some(p), Some(q)) = (&faces[..], points.first(), points.last()) else { continue };
        if !matches!(body.edge_curve_kind(edge), EdgeCurveKind::Line) {
            continue;
        }
        let (f, g, ends) = (*f as usize, *g as usize, [arr(*p), arr(*q)]);
        let (end, skin) = match (normal(f), normal(g)) {
            (Some(_), None) => (f, g),
            (None, Some(_)) => (g, f),
            _ => continue,
        };
        let middle = vscale(vadd(ends[0], ends[1]), 0.5);
        if let Some((_, out)) = on_face(body, skin, middle, TOUCH) {
            found.entry(end).or_default().push(Toe { edge, skin, ends, out });
        }
    }
    found
        .into_iter()
        .filter_map(|(face, toes)| {
            let toes: [Toe; 2] = toes.try_into().ok()?;
            let n = normal(face)?;
            let [along, other] = [vunit(vsub(toes[0].ends[1], toes[0].ends[0]))?, vunit(vsub(toes[1].ends[1], toes[1].ends[0]))?];
            let square = toes.iter().all(|t| dot(t.out, n).abs() < LEAN);
            (square && dot(along, other).abs() > 1.0 - 1e-6).then_some(End { part, face, n, along, toes })
        })
        .collect()
}

/// A seam: two ends facing each other, the toes of the second in the first one's order.
struct Seam {
    ends: [End; 2],
}

/// One side of a seam, along the line midway between its two toes.
struct Line {
    /// A point of the line, none of it along the seam, and each toe's own.
    on: P3,
    toes: [P3; 2],
    /// The stretch along the seam both ends stand on.
    span: [f64; 2],
    /// Out of the sheet, midway between the two skins' normals.
    up: P3,
    gap: f64,
}

impl Seam {
    fn of(a: &End, b: &End) -> Option<Self> {
        if dot(a.n, b.n) > -FACING || dot(a.along, b.along).abs() < 1.0 - 1e-6 {
            return None;
        }
        let apart = |i: usize, j: usize| off_line(b.toes[j].ends[0], a.toes[i].ends[0], a.along);
        let mut b = *b;
        let (straight, crossed) = ([apart(0, 0), apart(1, 1)], [apart(0, 1), apart(1, 0)]);
        let gaps = if straight[0] + straight[1] <= crossed[0] + crossed[1] {
            straight
        } else {
            b.toes.swap(0, 1);
            crossed
        };
        let before = dot(vsub(b.toes[0].ends[0], a.toes[0].ends[0]), a.n) >= -TOUCH;
        let alike = (0..2).all(|i| dot(a.toes[i].out, b.toes[i].out) > 0.0);
        let seam = Self { ends: [*a, b] };
        (before && alike && gaps[0].max(gaps[1]) <= DEFAULT_REACH_MM && (0..2).all(|side| seam.line(side).is_some())).then_some(seam)
    }

    fn along(&self) -> P3 {
        self.ends[0].along
    }

    /// How far along the seam end `k` reaches on `side`.
    fn reach(&self, k: usize, side: usize) -> [f64; 2] {
        let [p, q] = self.ends[k].toes[side].ends.map(|p| dot(p, self.along()));
        [p.min(q), p.max(q)]
    }

    fn line(&self, side: usize) -> Option<Line> {
        let d = self.along();
        let [a, b] = [0, 1].map(|k| self.reach(k, side));
        let span = [a[0].max(b[0]), a[1].min(b[1])];
        let toes = self.ends.map(|end| {
            let p = end.toes[side].ends[0];
            vsub(p, vscale(d, dot(p, d)))
        });
        let up = vunit(vadd(self.ends[0].toes[side].out, self.ends[1].toes[side].out))?;
        let line = Line { on: vscale(vadd(toes[0], toes[1]), 0.5), toes, span, up, gap: length(vsub(toes[1], toes[0])) };
        (span[1] - span[0] > TOUCH).then_some(line)
    }

    /// How far `p` lies from the seam on `side`.
    fn off(&self, side: usize, p: P3) -> f64 {
        let at = |line: Line| line.span.map(|t| vadd(line.on, vscale(self.along(), t)));
        self.line(side).map_or(f64::INFINITY, |line| to_segment(p, at(line)))
    }

    /// The side the sheet is rolled away from: its outside, as an end clicked is read.
    fn outside(&self, parts: &[(&str, &Body)]) -> usize {
        let end = &self.ends[0];
        let bulges = |toe: &Toe| {
            let (on, axis) = match face_surface(parts[end.part].1, toe.skin) {
                Some(FaceSurface::Cylinder { origin, axis, .. }) => (arr(origin), arr(axis.vec())),
                Some(FaceSurface::Cone { apex, axis, .. }) => (arr(apex), arr(axis.vec())),
                _ => return false,
            };
            let v = vsub(toe.ends[0], on);
            dot(vsub(v, vscale(axis, dot(v, axis))), toe.out) > 0.0
        };
        end.toes.iter().position(bulges).unwrap_or(0)
    }

    /// How far the lower of the two skins of `side` lies under its toes (not over them) within `half` of the
    /// seam's middle, across it along `x`. `None` where a skin does not reach so far.
    fn sink(&self, parts: &[(&str, &Body)], side: usize, x: P3, half: f64) -> Option<f64> {
        let line = self.line(side)?;
        let mut least = 0.0_f64;
        for share in [0.02, 0.5, 0.98] {
            let at = vadd(line.on, vscale(self.along(), line.span[0] + share * (line.span[1] - line.span[0])));
            for (end, way) in self.ends.iter().zip([-half, half]) {
                let from = vadd(vadd(at, vscale(x, way)), vscale(line.up, half));
                let hits = parts[end.part].1.face_hits_by_ray(from, vscale(line.up, -1.0)).ok()?;
                let hit = hits.first().filter(|h| h.face == end.toes[side].skin)?;
                least = least.min(half - hit.distance);
            }
        }
        Some(-least)
    }

    /// The edge weld on the seam with its arrow on side `arrow`: laid on two flat plates standing where the
    /// sheet does, their faces as low as the skins under the cap, and cut where the sheet rises into it.
    /// Every setting is the flat plates'. `None` where the cap is wider than the sheet is round.
    fn capped(&self, s: &WeldSettings, parts: &[(&str, &Body)], arrow: usize, level: Level) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
        const NAMES: [&str; 2] = ["side 1", "side 2"];
        let d = self.along();
        let lines = [self.line(arrow)?, self.line(1 - arrow)?];
        let y = vunit(vsub(lines[0].up, vscale(d, dot(lines[0].up, d))))?;
        let x = vunit(cross(y, d)).map(|x| if dot(x, self.ends[0].n) < 0.0 { vscale(x, -1.0) } else { x })?;
        // (as wide as the cap of flat plates: typed, else the gap and what each plate melts)
        let typed = s.size.get("w").copied().filter(|w| *w > 0.0);
        let half = |line: &Line| typed.map_or(line.gap / 2.0 + EDGE_MELT, |w| w / 2.0).max(line.gap / 2.0 + TOUCH);
        let top = -self.sink(parts, arrow, x, half(&lines[0]))?;
        let bottom = dot(vsub(lines[1].on, lines[0].on), y) + self.sink(parts, 1 - arrow, x, half(&lines[1]))?;
        if top - bottom <= TOUCH {
            return None;
        }
        let origin = lines[0].on;
        let place = |across: f64, up: f64, t: f64| vadd(vadd(origin, vscale(d, t)), vadd(vscale(x, across), vscale(y, up)));
        let toes = lines[0].toes.map(|p| dot(vsub(p, origin), x));
        let frame = Plane { origin: Vec3::from(origin), x: Vec3::from(x), y: Vec3::from(y) };
        let ahead = dot(cross(x, y), d) > 0.0;
        // (as wide as a sheet of the part laid flat may be: how thick a plate is there sets the gap it bears)
        let plate = |k: usize| {
            let ([lo, hi], wide) = (self.reach(k, arrow), parts[self.ends[k].part].1.size().max(1.0));
            let far = if k == 0 { toes[k] - wide } else { toes[k] + wide };
            let corners = [(toes[k], bottom), (toes[k], top), (far, top), (far, bottom)].map(|(a, b)| Vec2::new(a, b));
            let section = Region2 { outer: Loop2::polygon(&counter_clockwise(corners.to_vec())), holes: Vec::new() };
            let (from, to) = if ahead { (lo, hi) } else { (-hi, -lo) };
            extrude_planar_regions(&frame, &[section], from, to).ok()
        };
        let plates = [plate(0)?, plate(1)?];
        let middle = 0.5 * (lines[0].span[0] + lines[0].span[1]);
        let pick = |k: usize| {
            let p = place(toes[k], top, middle);
            let (index, _) = plates[k].nearest_edge(p.into(), TOUCH).ok().flatten()?;
            Some(WeldPick { edge: Some(p), ..on_part(NAMES[k], index) })
        };
        let mut asked = s.clone();
        for group in ["area", "groove", "start"] {
            asked.picks.remove(group);
        }
        asked.picks.insert("line".to_owned(), vec![pick(0)?, pick(1)?]);
        // the end a From/To or a row is measured from: the first plate's there, and back on the sheet
        let run = self.reach(0, arrow);
        let nearer = |p: P3| if (dot(p, d) - run[0]).abs() <= (dot(p, d) - run[1]).abs() { run[0] } else { run[1] };
        if let Some(at) = picked(s, "start", parts).ok()?.first().and_then(|p| p.at) {
            let p = place(toes[0] - IN, 0.5 * (top + bottom), nearer(at));
            let (_, index) = plates[0].nearest_face(p.into())?;
            asked.picks.insert("start".to_owned(), vec![WeldPick { face: Some(p), ..on_part(NAMES[0], index) }]);
        }
        let (mut built, start) = match edge(&asked, &[(NAMES[0], &plates[0]), (NAMES[1], &plates[1])], level) {
            Ok(built) => built,
            Err(e) => return Some(Err(e)),
        };
        // (a depth `s` lies in the sheet, as in flat plates)
        if !s.size.contains_key("s") {
            let mut sheets = vec![self.ends[0].part, self.ends[1].part];
            sheets.dedup();
            for bead in &mut built.bodies {
                for &part in &sheets {
                    match solidcraft_kernel::boolean(bead, parts[part].1, BoolOp::Cut) {
                        Ok(Some(cut)) => *bead = cut,
                        Ok(None) => {}
                        Err(e) => return Some(Err(e.into())),
                    }
                }
            }
        }
        let own = |p: WeldPick| {
            let end = &self.ends[0];
            let t = nearer(p.face?);
            let q = vsub(place(toes[0], 0.5 * (top + bottom), t), vscale(end.n, IN));
            let (name, body) = parts[end.part];
            Some(WeldPick { face: Some(q), ..on_part(name, body.nearest_face(q.into())?.1) })
        };
        Some(Ok((built, start.and_then(own))))
    }
}

/// A pick of member `index` of part `name`, its point still to be set.
fn on_part(name: &str, index: usize) -> WeldPick {
    WeldPick { point: None, edge: None, face: None, body: Some(name.to_owned()), index: Some(index), name: None, from_edges: None, source: None }
}

/// The rolled seams the picks of `s` name, each with the side its arrow is on: an end's edge names its
/// side, an end its outside, the skins of both ends picked theirs. `None` where a pick names no such seam.
fn seams(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<(Seam, usize)>> {
    let mut picks = Vec::new();
    for group in ["line", "area", "groove"] {
        picks.extend(picked(s, group, parts).ok()?);
    }
    let own = named(&[&picks]);
    let round = |&i: &usize| (0..parts[i].1.face_count()).any(|f| parts[i].1.planar_face(f).is_none());
    if own.is_empty() || !own.iter().any(round) {
        return None;
    }
    let near = |i: &usize| {
        own.contains(i) || picks.iter().filter_map(|p| p.at).any(|q| distance_within(parts[*i].1, q, DEFAULT_REACH_MM) <= DEFAULT_REACH_MM)
    };
    let ends: Vec<End> = (0..parts.len()).filter(near).flat_map(|i| ends_of(i, parts[i].1)).collect();
    let mut all: Vec<Seam> = ends.iter().enumerate().flat_map(|(i, a)| ends[i + 1..].iter().filter_map(move |b| Seam::of(a, b))).collect();
    // the side of seam `i` pick `p` names; an end clicked, the outside
    let side = |p: &Picked, i: usize| {
        all[i].ends.iter().filter(|end| end.part == p.part).find_map(|end| match p.edge {
            true => end.toes.iter().position(|t| t.edge == p.index),
            false => (end.face == p.index).then(|| all[i].outside(parts)),
        })
    };
    let mut chosen: Vec<(usize, usize)> = Vec::new();
    let mut skins: Vec<(&Picked, P3)> = Vec::new();
    for p in &picks {
        let q = p.at?;
        let nearest = (0..all.len()).filter_map(|i| Some((i, side(p, i)?))).min_by(|x, y| all[x.0].off(x.1, q).total_cmp(&all[y.0].off(y.1, q)));
        match nearest {
            Some((i, _)) if chosen.iter().any(|c| c.0 == i) => {}
            Some(found) => chosen.push(found),
            None if !p.edge => skins.push((p, q)),
            None => return None,
        }
    }
    match (&chosen[..], &skins[..]) {
        (_, []) => {}
        ([], &[(p, at), (q, there)]) => {
            let between = |&(i, side): &(usize, usize)| {
                let [a, b] = all[i].ends.map(|end| (end.part, end.toes[side].skin));
                let (p, q) = ((p.part, p.index), (q.part, q.index));
                a != b && ((a, b) == (p, q) || (a, b) == (q, p))
            };
            let off = |&(i, side): &(usize, usize)| all[i].off(side, at) + all[i].off(side, there);
            let found = (0..all.len()).flat_map(|i| [(i, 0), (i, 1)]).filter(between).min_by(|x, y| off(x).total_cmp(&off(y)))?;
            chosen.push(found);
        }
        _ => return None,
    }
    // (taken out from the last on, so the places before stay)
    chosen.sort_unstable();
    let mut out: Vec<(Seam, usize)> = chosen.into_iter().rev().map(|(i, side)| (all.swap_remove(i), side)).collect();
    out.reverse();
    (!out.is_empty()).then_some(out)
}

/// The edge welds on the rolled seams the picks of `s` name, and the start its From/To chose afresh.
pub(super) fn caps(s: &WeldSettings, parts: &[(&str, &Body)], level: Level) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let (mut long, mut start) = (0.0, None);
    for (seam, arrow) in seams(s, parts)? {
        let (one, chosen) = match seam.capped(s, parts, arrow, level)? {
            Ok(one) => one,
            Err(e) => return Some(Err(e)),
        };
        built.bodies.extend(one.bodies);
        for notice in one.notices {
            match notice {
                WeldNotice::PathLength { length } => long += length,
                notice => built.notices.push(notice),
            }
        }
        start = start.or(chosen);
    }
    built.notices.insert(0, WeldNotice::PathLength { length: long });
    Some(Ok((built, start)))
}
