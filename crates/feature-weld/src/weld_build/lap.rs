//! Where a spot or a seam lies on the lap it is picked on: a point or a curve drawn between two
//! sheets taken through to the outer face, a run worked out from one click held to the lap, the rim
//! of a round lid as a run, and a seam that turns laid with its lengths.

use std::f64::consts::{PI, TAU};

use solidcraft_geom::Seg2Geom as _;
use solidcraft_kernel::api::{Plane, Vec2};
use solidcraft_kernel::{Body, EdgeCurveKind, PathSeg, plane_section_regions};

use super::{
    BuiltWeld, Picked, Result, STACK_REACH, SpotPlace, TOUCH, WeldBuildRefusal, WeldNote, WeldNotice, arr, distance_within, dot, entered_under,
    lengths, path_course, picked, rotate_about_m, run_length, seam_on, seam_openings, size, vadd, vscale, vsub, vunit,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_seam::{SeamPiece, Turn};

/// How far before a face a line into it starts (mm): the kernel leaves its closed form at a line's end.
const BEFORE: f64 = 0.01;

/// The place on part `part` at `at`, a point on it.
pub(super) fn touched(parts: &[(&str, &Body)], part: usize, at: [f64; 3]) -> Option<SpotPlace> {
    let body = parts.get(part)?.1;
    let face = body.face_within(at.into(), TOUCH).ok().flatten()?;
    Some((part, face, body.point_lies_on_face(face, at.into(), TOUCH).ok().flatten().map_or(at, arr)))
}

/// The place on the outside of the stack that the point `at` on part `part` stands for: the point
/// itself, or where sheets lie on the part's face there (a sketch drawn on the lower sheet before the
/// upper one was laid on it, B25-10), straight through them on the last one's outer face.
pub(super) fn outside(parts: &[(&str, &Body)], part: usize, at: [f64; 3]) -> Option<SpotPlace> {
    let mut place = touched(parts, part, at)?;
    // (no more sheets than parts)
    for _ in 0..parts.len() {
        let Some(next) = through_the_next(parts, place) else { break };
        place = next;
    }
    Some(place)
}

/// The far side of the sheet that lies on the face of `place` there, nearer it than it is thick.
fn through_the_next(parts: &[(&str, &Body)], (part, face, at): SpotPlace) -> Option<SpotPlace> {
    let out = arr(parts.get(part)?.1.face_normal_at(face, at.into()).ok().flatten()?);
    let from = vadd(at, vscale(out, -BEFORE));
    let one = |(i, (_, sheet)): (usize, &(&str, &Body))| {
        let mut hits = sheet.face_hits_by_ray(from, out).ok()?;
        hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
        // (an odd count: pressed into the part, the line starts inside it)
        let (near, far) = if hits.len() % 2 == 1 { (BEFORE, hits.first()?) } else { (hits.first()?.distance, hits.get(1)?) };
        (near - BEFORE < far.distance - near).then_some((near, (i, far.face, far.point)))
    };
    let met = parts.iter().enumerate().filter(|(i, _)| *i != part).filter_map(one);
    met.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, place)| place)
}

/// The parts the point `q` lies on.
fn touching<'a>(parts: &'a [(&str, &Body)], q: [f64; 3]) -> impl Iterator<Item = usize> + 'a {
    (0..parts.len()).filter(move |&i| distance_within(parts[i].1, q, TOUCH) <= TOUCH)
}

/// The top sheet of a spot at the point `q`, no sheet clicked: the outer one there ([`outside`]) that
/// is not among the sheets `below` named as lying under it, else the first part the point is on.
pub(super) fn top_sheet(parts: &[(&str, &Body)], q: [f64; 3], below: &[usize]) -> Option<usize> {
    let outer = touching(parts, q).filter_map(|i| outside(parts, i, q)).map(|place| place.0).find(|i| !below.contains(i));
    outer.or_else(|| touching(parts, q).next())
}

/// The place of the point `q` on the outside of sheet `top`; `None` where no line through the sheets
/// at `q` leaves them there.
pub(super) fn on_top(parts: &[(&str, &Body)], top: usize, q: [f64; 3]) -> Option<SpotPlace> {
    touching(parts, q).filter_map(|i| outside(parts, i, q)).find(|place| place.0 == top)
}

/// The sheets, each with its face, that lie under `at` on face `face` of `top`: the ones `below`
/// names with those between, else each found nearer the one before than that one is thick.
fn under(parts: &[(&str, &Body)], (top, face): (usize, usize), at: [f64; 3], below: &[usize]) -> Vec<(usize, usize)> {
    let Some(out) = parts[top].1.face_normal_at(face, at.into()).ok().flatten() else { return Vec::new() };
    let into = [-out.x, -out.y, -out.z];
    // how far down the line leaves `part`, entered at `from`
    let leaves = |part: usize, from: f64| {
        let hits = parts[part].1.face_hits_by_ray(at, into).ok()?;
        hits.iter().map(|h| h.distance).filter(|&d| d > from + TOUCH).min_by(f64::total_cmp)
    };
    let mut met = entered_under(top, face, at, parts);
    if !below.is_empty() {
        met.truncate(met.iter().rposition(|(_, i)| below.contains(i)).map_or(0, |k| k + 1));
    }
    let mut found = Vec::new();
    let mut above = [0.0, leaves(top, 0.0).unwrap_or(0.0)];
    for (hit, part) in met {
        let apart = hit.distance - above[1] >= above[1] - above[0] || (!found.is_empty() && hit.distance > STACK_REACH);
        if below.is_empty() && apart {
            break;
        }
        found.push((part, hit.face));
        let Some(end) = leaves(part, hit.distance) else { break };
        above = [hit.distance, end];
    }
    found
}

/// How far face `face` of `body` reaches along the line from `from` along `dir`, as the two ends of
/// the stretch that `t` along it lies in; `out` the way the face looks. A hole in the face is within
/// the stretch: the seam over it says so itself. Exact: read off the section of the body in the plane of
/// the line and `out`.
fn stretch(body: &Body, face: usize, from: [f64; 3], [dir, out]: [[f64; 3]; 2], t: f64) -> Option<[f64; 2]> {
    let plane = Plane { origin: from.into(), x: dir.into(), y: out.into() };
    let on = |p: Vec2| vadd(from, vadd(vscale(dir, p.x), vscale(out, p.y)));
    let regions = plane_section_regions(body, &plane, 1e-6).ok()?;
    let [lo, hi] = regions
        .iter()
        .flat_map(|region| std::iter::once(&region.outer).chain(&region.holes))
        .flat_map(|side| &side.segs)
        .filter(|seg| body.point_lies_on_face(face, on(seg.point_at(0.5)).into(), TOUCH).ok().flatten().is_some())
        .flat_map(|seg| [seg.point_at(0.0).x, seg.point_at(1.0).x])
        .fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], x| [lo.min(x), hi.max(x)]);
    (lo - TOUCH <= t && t <= hi + TOUCH).then_some([lo, hi])
}

/// How far along `dir` a run `w` wide through `from` stays on face `face` of `sheet`, `out` the way it
/// looks: the stretch the run's middle and both its sides share. `None` where `from` is not on the face.
pub(super) fn on_face_along(sheet: &Body, face: usize, from: [f64; 3], [dir, out]: [[f64; 3]; 2], w: f64) -> Option<[f64; 2]> {
    let out = vunit(vsub(out, vscale(dir, dot(out, dir))))?;
    let side = super::cross(out, dir);
    let line = |off: f64| stretch(sheet, face, vadd(from, vscale(side, off)), [dir, out], 0.0);
    let middle = line(0.0)?;
    Some([w / 2.0, -w / 2.0].into_iter().filter_map(line).fold(middle, |[lo, hi], [a, b]| [lo.max(a), hi.min(b)]))
}

/// The straight run `run` of a seam `w` wide, worked out on face `face` of `top` from one pick there
/// (`lead`), held to the lap (B25-5, B26-10): where a sheet under it ends sooner than the top one,
/// the run ends `w` before that, as it does before the top sheet's own end. The sheets are the ones
/// under the pick ([`under`]); under an edge picked beside the lap, the ones under the run nearest it.
/// Where none lies there across the seam's width (a web standing under a skin), the run as it is.
/// `None`: the lap is no longer than the two ends take.
/// shortcut: beside the lap it is looked for at 17 places along the run; a lap shorter than their step
/// is found when the edge is picked over it.
pub(super) fn held_to_lap(
    parts: &[(&str, &Body)],
    (top, face): (usize, usize),
    lead: &Picked,
    run: [[f64; 3]; 2],
    below: &[usize],
    w: f64,
) -> Option<[[f64; 3]; 2]> {
    let [from, to] = run;
    let length = run_length(run);
    let (Some(dir), Some(click)) = (vunit(vsub(to, from)), lead.at) else { return Some(run) };
    let Some(n) = parts[top].1.face_normal_at(face, from.into()).ok().flatten().map(arr) else { return Some(run) };
    let Some(out) = vunit(vsub(n, vscale(dir, dot(n, dir)))) else { return Some(run) };
    let on = |t: f64| vadd(from, vscale(dir, t));
    let foot = dot(vsub(click, from), dir).clamp(0.0, length);
    let below: Vec<usize> = below.iter().copied().filter(|&i| i != top).collect();
    let mut places = vec![foot];
    if lead.edge {
        let mut along: Vec<f64> = (0..=16).map(|k| length * f64::from(k) / 16.0).collect();
        along.sort_by(|a, b| (a - foot).abs().total_cmp(&(b - foot).abs()));
        places.extend(along);
    }
    let found = places.into_iter().map(|t| (t, under(parts, (top, face), on(t), &below))).find(|(_, sheets)| !sheets.is_empty());
    let Some((t, sheets)) = found else { return Some(run) };
    let side = super::cross(out, dir);
    let mut held = [0.0, length];
    for (part, face) in sheets {
        // the seam's middle and its two sides, so a sheet's slanting end counts where it is nearest
        let lines = [0.0, w / 2.0, -w / 2.0].map(|off| stretch(parts[part].1, face, vadd(from, vscale(side, off)), [dir, out], t));
        // (not across the seam's width: no sheet lapped here, nor any under it)
        let [Some(a), Some(b), Some(c)] = lines else { break };
        let (lo, hi) = (a[0].max(b[0]).max(c[0]) + w, a[1].min(b[1]).min(c[1]) - w);
        if lo > held[0] + TOUCH {
            held[0] = lo;
        }
        if hi < held[1] - TOUCH {
            held[1] = hi;
        }
    }
    (held[1] - held[0] > TOUCH).then(|| held.map(on))
}

/// The flat face a seam picked at edge `edge` of `sheet` lies on: the larger one beside it.
pub(super) fn flat_beside(sheet: &Body, edge: usize) -> Option<usize> {
    let adjacency = sheet.edge_faces_and_points();
    let area = |f: usize| sheet.face_area(f).ok().flatten().unwrap_or(0.0);
    let faces = adjacency.get(edge)?.0.iter().map(|&f| f as usize).filter(|&f| sheet.planar_face(f).is_some());
    faces.max_by(|&x, &y| area(x).total_cmp(&area(y)))
}

/// The run of a seam whose first pick is a round edge of a flat face (a round lid's rim, B25-9): the
/// edge's circle moved the seam's width onto the face, as a straight edge is, all the way round where
/// the face's edges on it close, else the edge's arc, held the seam's width from both its ends. With
/// the place it starts at on that face. `None` for any other pick, and an arc too short.
pub(super) fn rim(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(Picked, Vec<PathSeg>)> {
    let lead = picked(s, "line", parts).ok()?.into_iter().next().filter(|p| p.edge)?;
    let body = parts.get(lead.part)?.1;
    let circle = |e: usize| match body.edge_curve_kind(e) {
        EdgeCurveKind::Circle { center, axis, radius, span } => Some((arr(center), arr(axis.vec()), radius, span)),
        _ => None,
    };
    let (center, axis, radius, span) = circle(lead.index)?;
    let face = flat_beside(body, lead.index)?;
    let round: f64 = body
        .edge_faces_and_points()
        .iter()
        .enumerate()
        .filter(|(_, (faces, _))| faces.iter().any(|&f| f as usize == face))
        .filter_map(|(e, _)| circle(e))
        .filter(|&(c, _, r, _)| run_length([c, center]) <= 1e-6 && (r - radius).abs() <= 1e-6)
        .map(|c| c.3)
        .sum();
    let curve = body.edge_curve(lead.index)?;
    let arm = vunit(vsub(arr(curve.point(curve.interval()[0])?), center))?;
    let w = size(s, "w").ok()?;
    let at = |r: f64, turn: f64| vadd(center, vscale(rotate_about_m(arm, axis, turn), r));
    // inside the circle on a lid, outside it round a hole
    let on_face = |r: f64| body.point_lies_on_face(face, at(r, span / 2.0).into(), TOUCH).ok().flatten().is_some();
    let r = [radius - w, radius + w].into_iter().find(|&r| r > 0.0 && on_face(r))?;
    let (skip, angle) = if round >= TAU - 1e-6 { (0.0, TAU) } else { (w / r, span - 2.0 * w / r) };
    if angle * r <= TOUCH {
        return None;
    }
    let a = at(r, skip);
    let run = PathSeg::Arc { a: a.into(), center: center.into(), axis: axis.into(), angle };
    Some((Picked { part: lead.part, index: face, at: Some(a), edge: false }, vec![run]))
}

/// The lines and arcs `segs` as a seam's path, `into` the way into the stack.
fn seam_pieces(segs: &[PathSeg], into: [f64; 3]) -> Result<Vec<SeamPiece>> {
    let mut path = Vec::with_capacity(segs.len());
    for seg in segs {
        match *seg {
            PathSeg::Line { b, .. } => path.push(SeamPiece::Line { to: arr(b) }),
            PathSeg::Arc { a, center, axis, angle } => {
                let (center, axis) = (arr(center), arr(axis));
                let k = vunit(axis).ok_or(WeldBuildRefusal::Picks("the sketch curve's arc has no axis"))?;
                // round a tube, not on a flat sheet: to its end, as the seam's site sees it from its start
                if dot(k, into).abs() < 1e-6 {
                    path.push(SeamPiece::Line { to: vadd(center, rotate_about_m(vsub(arr(a), center), k, angle)) });
                    continue;
                }
                // a turn about the stack's normal; an arc of half a turn or more in two
                let turn = if angle * dot(axis, into) > 0.0 { Turn::Left } else { Turn::Right };
                let halves = if angle.abs() >= PI { 2 } else { 1 };
                for i in 1..=halves {
                    let to = vadd(center, rotate_about_m(vsub(arr(a), center), k, angle * f64::from(i) / f64::from(halves)));
                    path.push(SeamPiece::Arc { center, to, turn });
                }
            }
            _ => return Err(WeldBuildRefusal::Picks("a seam weld follows a sketch's lines and arcs only for now: this path has a spline")),
        }
    }
    Ok(path)
}

/// A seam along the lines and arcs `segs` on the sheet and face of `lead`, the other sheets named by
/// `area`: whole, or each of its From/To and intermittent lengths a seam of its own with both its ends
/// (B25-8), as on a straight path. One that lies all over a hole or a notch in the sheets is left out and
/// told. Where another does not build so, all are cut from the whole seam, a row of spots never
/// ([`lengths::along_curves`]).
/// `choose`: a start is chosen where none is saved, and told.
pub(super) fn turned(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    lead: Picked,
    area: &[Picked],
    segs: &[PathSeg],
    choose: bool,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    const NO_FACE: WeldBuildRefusal = WeldBuildRefusal::Picks("the seam's path starts on no flat face of a part");
    let out = lead.at.and_then(|at| parts.get(lead.part)?.1.face_normal_at(lead.index, at.into()).ok().flatten()).ok_or(NO_FACE)?;
    let into = [-out.x, -out.y, -out.z];
    let bare = lengths::whole_of(s);
    let run_of = |segs: &[PathSeg]| -> Result<seam_openings::Run> { Ok((arr(segs.first().ok_or(NO_FACE)?.start()), seam_pieces(segs, into)?)) };
    let lay_of = |segs: &[PathSeg], whole: Option<&seam_openings::Run>| -> Result<BuiltWeld> {
        let (start, path) = run_of(segs)?;
        seam_on(&bare, parts, &[lead], area, start, path, whole).map(|(built, _)| built)
    };
    let lay = |segs: &[PathSeg]| lay_of(segs, None);
    let found = lengths::stretches(s, parts, segs, choose).ok().flatten();
    // each length by itself, `None` for one with nothing to weld: all over a hole or a notch
    let by_itself = |found: &lengths::Stretches| -> Result<Vec<Option<BuiltWeld>>> {
        let whole = run_of(segs)?;
        let one = |run: &Vec<PathSeg>| match lay_of(run, Some(&whole)) {
            Err(WeldBuildRefusal::Picks(why)) if why == seam_openings::ALL_OPEN => Ok(None),
            laid => laid.map(Some),
        };
        found.runs.iter().map(one).collect()
    };
    if let Some(found) = found
        && let Ok(laid) = by_itself(&found)
    {
        let open = laid.iter().filter(|one| one.is_none()).count();
        if open > 0 && open == laid.len() {
            return Err(WeldBuildRefusal::Picks(seam_openings::ALL_OPEN));
        }
        // what lies there of all of them, where a hole or a notch takes some
        let stopped = |one: &BuiltWeld| {
            one.notices.iter().find_map(|n| if let WeldNotice::BeadsLaid { beads, length } = n { Some((*beads, *length)) } else { None })
        };
        let long = |run: &Vec<PathSeg>| path_course(run).ok().and_then(|course| course.last().map(|end| end.0)).unwrap_or(0.0);
        let there = found.runs.iter().zip(&laid).filter_map(|(run, one)| one.as_ref().map(|one| stopped(one).unwrap_or_else(|| (1, long(run)))));
        let (beads, length) = there.fold((0, 0.0), |(beads, length), one| (beads + one.0, length + one.1));
        let some_taken = open > 0 || laid.iter().flatten().any(|one| stopped(one).is_some());

        let mut all = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
        if open > 0 {
            let (lie, are) = if open == 1 { ("length lies", "it is") } else { ("lengths lie", "they are") };
            let text = format!("{open} of the seam's {lie} all over a hole or a notch in its sheets: {are} left out");
            all.notices.push(WeldNotice::Groove(WeldNote { text, warning: false }));
        }
        all.notices.extend(some_taken.then_some(WeldNotice::BeadsLaid { beads, length }));
        for one in laid.into_iter().flatten() {
            all.bodies.extend(one.bodies);
            // (told once for all; a straight length tells its own length as the path's)
            for notice in one.notices {
                if !matches!(notice, WeldNotice::PathLength { .. } | WeldNotice::BeadsLaid { .. }) && !all.notices.contains(&notice) {
                    all.notices.push(notice);
                }
            }
        }
        all.notices.extend(found.notices);
        return Ok((all, found.start));
    }
    let mut whole = lay(segs)?;
    // (one straight piece tells its own length: the path's is told of `segs`)
    whole.notices.retain(|n| !matches!(n, WeldNotice::PathLength { .. }));
    Ok((lengths::along_curves(s, parts, whole, segs), None))
}
