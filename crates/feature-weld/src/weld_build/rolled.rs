//! Tacks and edge welds on rolled sheet (#24180 B6-1, B6-5, B6-6, B6-11). The seam of a rolled tube or of
//! two half shells lies between two flat ends whose sheet curves away beside them, and
//! [`find_joints`](crate::weld_joints::find_joints) knows flush joints between flat faces only: it is read
//! here on the ends themselves. And tacks round a circle a slit opens, the tube's foot on a plate or the
//! butt of two rolled tubes: beside the slit, not in it.

use std::collections::BTreeMap;
use std::f64::consts::{PI, TAU};

use cad_geom::det::DetMath;
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::profiles::ProfileCurve;
use solidcraft_kernel::{Body, BoolOp, EdgeCurveKind, FaceSurface, extrude_planar_regions, face_surface};

use super::{
    BuiltWeld, Picked, Result, Ring, Row, TOUCH, WeldNotice, arr, counter_clockwise, cross, cut_in_halves, direct, distance_within, dot, edge,
    fillet_joints, joint_faces, named, on_face, one_face, picked, pipe_ends, ring_at, ring_foot, ring_joint, tack_rows, tacks_not_around, to_segment,
    vadd, vscale, vsub, vunit,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_edge::EDGE_MELT;
use crate::weld_joints::DEFAULT_REACH_MM;
use crate::weld_tack::{TackJoint, TackNotice, TackPlacement, TackRefusal, laid_along};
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

/// `angle` brought between half a turn back and half a turn on.
fn wrapped(angle: f64) -> f64 {
    (angle + PI).rem_euclid(TAU) - PI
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

    /// The part cut in two through the middle of the seam and across from it, a half for each end, where
    /// one skin runs round from the one end to the other: a tack's faces are two.
    fn halves(&self, parts: &[(&str, &Body)]) -> Option<[Body; 2]> {
        let [a, b] = &self.ends;
        let line = self.line(0)?;
        let middle = vscale(vadd(line.on, self.line(1)?.on), 0.5);
        let plane = Plane::from_normal(Vec3::from(middle), Vec3::from(vunit(vsub(a.n, b.n))?))?;
        let [ahead, behind] = cut_in_halves(parts[a.part].1, &plane)?;
        Some([behind, ahead])
    }

    /// Whether one skin runs round from the one end to the other.
    fn one_skin(&self) -> bool {
        let [a, b] = &self.ends;
        a.part == b.part && (0..2).any(|side| a.toes[side].skin == b.toes[side].skin)
    }

    /// The joint tacks on `side` lie in, on the part's `halves` where it was cut.
    fn tack_joint<'a>(&self, side: usize, parts: &[(&str, &'a Body)], halves: Option<&'a [Body; 2]>) -> Option<TackJoint<'a>> {
        let (d, line) = (self.along(), self.line(side)?);
        let on = |p: P3, t: f64| vadd(p, vscale(d, t));
        let middle = 0.5 * (line.span[0] + line.span[1]);
        let face = |k: usize| -> Option<(&'a Body, usize)> {
            let (end, toe) = (&self.ends[k], &self.ends[k].toes[side]);
            let whole: &'a Body = parts[end.part].1;
            let Some(halves) = halves else { return Some((whole, toe.skin)) };
            let inside = vsub(on(line.toes[k], middle), vscale(end.n, IN));
            let skin = whole.closest_to_point(&[toe.skin], &[], inside).ok().flatten()?.to;
            Some((&halves[k], halves[k].nearest_face(skin.into())?.1))
        };
        // midway between the toes of a round outside lies a hair inside its skins carried on: lifted out
        let rise = (0..2).map(|k| {
            let out = self.ends[k].toes[side].out;
            -dot(vsub(line.on, line.toes[k]), out) / dot(line.up, out).max(LEAN)
        });
        let path = vadd(line.on, vscale(line.up, rise.fold(0.0, f64::max)));
        let [start, end] = line.span.map(|t| on(path, t));
        Some(TackJoint { path: vec![ProfileCurve::Line { start, end }], faces: [face(0)?, face(1)?] })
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

/// The tacks of `s` where its picks name the seam of rolled sheet; the part cut in two there is lent to
/// them. `None` for any other tacks.
pub(super) fn tacks_on_seams(s: &WeldSettings, parts: &[(&str, &Body)], placement: &TackPlacement) -> Option<Result<BuiltWeld>> {
    let seams = seams(s, parts)?;
    let cut: Vec<Option<[Body; 2]>> = seams.iter().map(|(seam, _)| if seam.one_skin() { seam.halves(parts) } else { None }).collect();
    let mut rows = Vec::new();
    let mut whole = parts.to_vec();
    for ((seam, arrow), halves) in seams.iter().zip(&cut) {
        if seam.one_skin() {
            // (its halves stand for it among the parts)
            halves.as_ref()?;
            whole.retain(|(_, body)| !std::ptr::eq(*body, parts[seam.ends[0].part].1));
        }
        let sides = match s.side.as_str() {
            _ if s.both_sides => vec![*arrow, 1 - arrow],
            "other" => vec![1 - arrow],
            _ => vec![*arrow],
        };
        for side in sides {
            let far = s.both_sides && side != *arrow;
            rows.push(Row { far, ..Row::of(seam.tack_joint(side, parts, halves.as_ref())?) });
        }
    }
    Some(tack_rows::laid(s, &rows, placement, &whole).map(|mut built| {
        built.notices.extend(s.all_around.then(tacks_not_around));
        built
    }))
}

/// Whether tack weld `s` lies round a foot ([`foot`]) or the butt of two rolled tubes, whatever straight
/// joints there are: the ends at a slit stand on the other part too, and their short joints took the tacks
/// (B6-1, `case-7j`).
pub(super) fn on_curves(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let Some(line) = line(s, parts) else { return false };
    if pipe_ends(&line, parts).is_some_and(|joint| Butt::of(&joint).is_some()) {
        return true;
    }
    let round = |p: &Picked| {
        let body = parts[p.part].1;
        if p.edge { !matches!(body.edge_curve_kind(p.index), EdgeCurveKind::Line) } else { body.planar_face(p.index).is_none() }
    };
    if !line.iter().any(round) || s.picks.get("area").is_some_and(|area| !area.is_empty()) {
        return false;
    }
    let feet = fillet_joints(&line, parts).0;
    let on_foot = |pick| {
        let foot = joint_faces(pick, parts).and_then(|(pair, on)| foot(pair, on, parts));
        // (or in several arcs: its tacks go all round it)
        foot.is_some_and(|foot| !s.all_around || foot.full())
            || joint_faces(pick, parts).is_some_and(|(pair, on)| super::tack_paths::arcs(pair, on, parts, 0.0).is_some())
            // (or along a curved edge the clicked faces share: the tacks of half a cone clicked on its round side lay
            // along its flat one, W567)
            || (!s.all_around
                && joint_faces(pick, parts)
                    .and_then(|(pair, on)| super::tack_paths::shared_edge(pair, on, parts))
                    .is_some_and(|(part, edge)| !matches!(parts[part].1.edge_curve_kind(edge), EdgeCurveKind::Line)))
    };
    !feet.is_empty() && feet.iter().all(on_foot)
}

/// The picks tacks round a curve are read from: one round face clicked far up is read at its foot (B6-U1),
/// and a pipe's end clicked in the gap may come as a groove pick or, alone, as an area one (guide TA16).
pub(super) fn line(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<Picked>> {
    let groove = picked(s, "groove", parts).ok()?;
    let mut line = picked(s, "line", parts).ok()?;
    if line.is_empty() && groove.is_empty() {
        line = picked(s, "area", parts).ok()?;
    }
    if matches!(line[..], [p] if !p.edge && parts[p.part].1.planar_face(p.index).is_none()) {
        line = one_face::near_the_joint(line, parts);
    }
    line.extend(groove);
    Some(line)
}

/// The butt of two tubes on one axis ([`pipe_ends`]) where a slit opens one of them, or its skin is in pieces.
pub(super) struct Butt<'a> {
    round: Round,
    slits: Vec<[f64; 2]>,
    faces: [Vec<(&'a Body, usize)>; 2],
}

impl<'a> Butt<'a> {
    pub(super) fn of(joint: &TackJoint<'a>) -> Option<Self> {
        let &[ProfileCurve::Arc { center, axis, reference, radius, .. }] = &joint.path[..] else { return None };
        let round = Round { centre: center, n: axis, y: reference, radius, up: 0.0 };
        let faces = joint.faces.map(|(body, face)| skins(body, face).into_iter().map(|f| (body, f)).collect::<Vec<_>>());
        let mut slits = Vec::new();
        for (skins, (body, _)) in faces.iter().zip(joint.faces) {
            let ends = ends_of(0, body);
            for seam in ends.iter().enumerate().flat_map(|(i, a)| ends[i + 1..].iter().filter_map(move |b| Seam::of(a, b))) {
                let of_skin = |side: &usize| seam.ends.iter().all(|end| skins.iter().any(|(_, f)| *f == end.toes[*side].skin));
                let Some(side) = (0..2).find(of_skin) else { continue };
                let [a, b] = seam.ends.map(|end| round.turn(end.toes[side].ends[0]));
                let wide = wrapped(b - a);
                slits.push(if wide >= 0.0 { [a, a + wide] } else { [a + wide, a] });
            }
        }
        (!slits.is_empty() || faces.iter().any(|f| f.len() > 1)).then_some(Self { round, slits, faces })
    }

    pub(super) fn rows(&self, placement: &TackPlacement) -> std::result::Result<Laid<'a>, TackRefusal> {
        self.round.rows(&self.slits, &self.faces, placement)
    }
}

/// Rows of tacks, and what is told of them, counted over the rows.
type Laid<'a> = (Vec<Row<'a>>, Vec<TackNotice>);

/// The faces of `body` on the cylinder of its face `face`, itself among them.
fn skins(body: &Body, face: usize) -> Vec<usize> {
    let cylinder = |f: usize| match face_surface(body, f)? {
        FaceSurface::Cylinder { origin, axis, radius } => Some((arr(origin), arr(axis.vec()), radius)),
        _ => None,
    };
    let Some((on, axis, radius)) = cylinder(face) else { return vec![face] };
    let same = |f: &usize| {
        cylinder(*f).is_some_and(|(p, a, r)| (r - radius).abs() <= TOUCH && dot(a, axis).abs() > 1.0 - 1e-6 && off_line(p, on, axis) <= TOUCH)
    };
    (0..body.face_count()).filter(same).collect()
}

/// Where a round part stands on a flat face in one stretch: all round, over a rolled tube's slit too, or
/// the arc a half shell has.
pub(super) struct Foot {
    pub(super) ring: Ring,
    part: usize,
    run: [f64; 2],
    slits: Vec<[f64; 2]>,
}

/// The foot the joint named by `pair` on the faces `on` runs along. `None` for any other joint, and where
/// openings leave it in several stretches.
pub(super) fn foot(pair: [P3; 2], on: [(usize, usize, P3); 2], parts: &[(&str, &Body)]) -> Option<Foot> {
    let ring = ring_at(pair, on, parts)?;
    let part = on[1 - ring.flat].0;
    let bodies = [parts[on[ring.flat].0].1, parts[part].1];
    match direct::ring_runs(bodies, &ring) {
        Some((runs, slits)) => match runs[..] {
            [run] => Some(Foot { ring, part, run, slits }),
            _ => None,
        },
        None => ring_joint(pair, on, parts).map(|ring| Foot { ring, part, run: [0.0, TAU], slits: Vec::new() }),
    }
}

impl Foot {
    fn full(&self) -> bool {
        self.run[1] - self.run[0] >= TAU - 1e-9
    }

    /// Whether `other` is this foot, picked again by another piece of it.
    pub(super) fn same(&self, other: &Foot) -> bool {
        let near = length(vsub(self.ring.centre, other.ring.centre)) <= TOUCH && (self.ring.radius - other.ring.radius).abs() <= TOUCH;
        self.part == other.part && near && (self.run[0] - other.run[0]).abs() <= 1e-6
    }

    /// Its rows of tacks. `None` for a whole ring of one skin, which a plain circle does.
    pub(super) fn rows<'a>(
        &self,
        on: [(usize, usize, P3); 2],
        parts: &[(&str, &'a Body)],
        placement: &TackPlacement,
    ) -> Option<std::result::Result<Laid<'a>, TackRefusal>> {
        let (flat, wall) = (on[self.ring.flat], on[1 - self.ring.flat]);
        let (floor, body): (&'a Body, &'a Body) = (parts[flat.0].1, parts[wall.0].1);
        let skins = skins(body, wall.1);
        if self.full() && self.slits.is_empty() && skins.len() == 1 {
            return None;
        }
        let Ring { centre, n, y, radius, .. } = self.ring;
        // (the run and the slits are measured from the ring's own y)
        let y = if self.full() && self.slits.is_empty() { super::round_from(body, wall.1, n).unwrap_or(y) } else { y };
        let round = Round { centre, n, y, radius, up: 2.0 * TOUCH };
        let faces = [vec![(floor, flat.1)], skins.into_iter().map(|f| (body, f)).collect()];
        Some(if self.full() { round.rows(&self.slits, &faces, placement) } else { round.along(self.run, &faces, placement) })
    }
}

/// A circle tacks lie round, its angles from `y` about `n`; `up`: how far along `n` its skins are asked for.
struct Round {
    centre: P3,
    n: P3,
    y: P3,
    radius: f64,
    up: f64,
}

impl Round {
    fn turn(&self, p: P3) -> f64 {
        let v = vsub(p, self.centre);
        dot(v, cross(self.n, self.y)).det_atan2(dot(v, self.y))
    }

    /// The row along the arc `run`, between the faces of each part nearest its middle.
    /// shortcut: one face a part for all of the arc; upgrade when points are asked for on a tube whose skin
    /// is in pieces.
    fn row<'a>(&self, run: [f64; 2], faces: &[Vec<(&'a Body, usize)>; 2]) -> Row<'a> {
        self.row_at(run, 0.5 * (run[0] + run[1]), faces)
    }

    /// The tacks of `placement` along the open arc `run`: one row, but a row each where a skin is in pieces
    /// (a half shell cut over its cylinder's seam), so that each tack has the faces of its own place.
    fn along<'a>(&self, run: [f64; 2], faces: &[Vec<(&'a Body, usize)>; 2], placement: &TackPlacement) -> std::result::Result<Laid<'a>, TackRefusal> {
        let whole = self.row(run, faces);
        if matches!(placement, TackPlacement::Points { .. }) || faces.iter().all(|own| own.len() == 1) {
            return Ok((vec![whole], Vec::new()));
        }
        let (spans, told) = laid_along(&whole.joint.path, placement)?;
        let row = |span: [f64; 2]| {
            let turn = run[0] + 0.5 * (span[0] + span[1]) / self.radius;
            Row { laid: Some((vec![span], Vec::new())), ..self.row_at(run, turn, faces) }
        };
        Ok((spans.into_iter().map(row).collect(), told))
    }

    /// The row along the arc `run`, between the faces of each part nearest its place at `turn`.
    fn row_at<'a>(&self, run: [f64; 2], turn: f64, faces: &[Vec<(&'a Body, usize)>; 2]) -> Row<'a> {
        let [start, end] = run;
        let path = ProfileCurve::Arc { center: self.centre, axis: self.n, reference: self.y, radius: self.radius, start, end };
        let at = ring_foot(self.centre, self.radius, self.y, cross(self.n, self.y), turn).0;
        let at = vadd(at, vscale(self.n, self.up));
        let off = |(body, face): (&Body, usize)| body.closest_to_point(&[face], &[], at).ok().flatten().map_or(f64::INFINITY, |c| c.distance);
        let nearest = |faces: &[(&'a Body, usize)]| {
            // (none of `faces` is empty: each holds the face the joint was read from)
            let first = faces[0];
            faces[1..].iter().fold((off(first), first), |best, &f| if off(f) < best.0 { (off(f), f) } else { best }).1
        };
        Row::of(TackJoint { path: vec![path], faces: [nearest(&faces[0]), nearest(&faces[1])] })
    }

    /// The tacks of `placement` round the whole circle, a row each, whose path is the circle from across
    /// it: so each has the faces and the height of its own place. A count is spread with the widest of
    /// `slits` halfway between two tacks, a pitch starts beside it; a tack that would lie over a slit is
    /// moved beside it, and told. Points are one row, from the one side of the slit round to the other.
    fn rows<'a>(
        &self,
        slits: &[[f64; 2]],
        faces: &[Vec<(&'a Body, usize)>; 2],
        placement: &TackPlacement,
    ) -> std::result::Result<Laid<'a>, TackRefusal> {
        let r = self.radius;
        let widest = slits.iter().copied().max_by(|p, q| (p[1] - p[0]).total_cmp(&(q[1] - q[0])));
        let beside = widest.map_or([0.0, TAU], |[a, b]| [b, a + TAU]);
        let run = match placement {
            TackPlacement::Points { .. } => return Ok((vec![self.row(beside, faces)], Vec::new())),
            TackPlacement::Pitch { .. } => beside,
            TackPlacement::Count { count, length } => {
                let start = widest.map_or(0.0, |[a, b]| 0.5 * (a + b) + 0.5 * (TAU / (*count).max(1) as f64 - length / r));
                [start, start + TAU]
            }
        };
        let (spans, told) = laid_along(&self.row(run, faces).joint.path, placement)?;
        let row = |[from, to]: [f64; 2]| {
            let (asked, half) = (run[0] + 0.5 * (from + to) / r, 0.5 * (to - from) / r);
            let mut turn = asked;
            for &[a, b] in slits {
                let (off, clear) = (wrapped(turn - 0.5 * (a + b)), half + 0.5 * (b - a));
                if off.abs() < clear - 1e-9 {
                    turn += clear.copysign(off) - off;
                }
            }
            let own = [(PI - half) * r, (PI + half) * r];
            let by = (turn - asked).abs() * r;
            let told = (by > TOUCH).then_some(TackNotice::OffOpening { tack: 0, by });
            Row { laid: Some((vec![own], told.into_iter().collect())), ..self.row([turn - PI, turn + PI], faces) }
        };
        Ok((spans.into_iter().map(row).collect(), told))
    }
}
