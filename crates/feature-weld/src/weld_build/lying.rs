//! Fillets along a cylinder that touches a flat face (a rod lying on a plate, a sheet's bend, the
//! bends round a tray's foot) with more than their plain square-ended prism ([`super::LyingRun`]):
//! tapered or rounded ends, a face on each half, and From/To or intermittent lengths with shaped
//! ends (W378). The parts share no edge there, so the general builder takes none of it, and refused
//! it as parts that stand apart.
//!
//! The ends are those of a floating weld ([`crate::weld_float`]), and so of a fillet on parts that
//! meet in a corner: tapered, a 45 degree ramp down to the joint's line as long as the bead is high;
//! rounded, down to it within half an ellipsoid as large as the bead reaches from it. On a length too
//! short for them they are shorter and meet at the bead's full height, told (W439).

use cad_geom::rounded_line::RoundSide;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::bead::{self, BeadFace, End, Size};
use solidcraft_kernel::{Body, BoolOp, FaceSurface, affine, boolean, face_surface, half_space, profiles, union_all};

use super::{
    Asking, BuiltWeld, LyingRun, MARK_HEIGHT, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, arr, cross, distance_within, dot, end_shapes,
    far_pick, fillet_faces, fillet_joints, fillet_leg, fillet_size, fitted, float_fill, heels, joint_faces, lying_of, other_kinds, over_round,
    picked, quick_fillet, round_corners, runs_meeting, sections_told, sized, start_pick, vadd, vscale, vsub,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::{ENDS_SHORTENED, FilletFace, FilletPick, FilletSize, Row, from_start, placed_sections, row_spans};

const HALF_RUNS_IN: WeldBuildRefusal = WeldBuildRefusal::Picks(
    "a half of this face would run into a part, or bulge past half a circle: give it less height or depth, or the weld longer legs",
);

/// Told where a bead is laid with square ends in place of shaped ones.
pub(super) const ENDS_SQUARE: &str = "The ends of this bead are square: tapered or rounded ends do not build at its size here.";

/// Whether `pick` names a joint of a flat face and the outside of a cylinder that lies along it and
/// touches it: read as [`super::lying_run`] reads one with no corner at its root.
pub(super) fn lies(pick: &FilletPick, parts: &[(&str, &Body)]) -> bool {
    let Some((pair, on)) = joint_faces(pick, parts) else { return false };
    let surface = |i: usize| face_surface(parts[on[i].0].1, on[i].1);
    let (flat, origin, axis, radius) = match (surface(0), surface(1)) {
        (Some(FaceSurface::Plane { .. }), Some(FaceSurface::Cylinder { origin, axis, radius })) => (0, origin, axis, radius),
        (Some(FaceSurface::Cylinder { origin, axis, radius }), Some(FaceSurface::Plane { .. })) => (1, origin, axis, radius),
        _ => return false,
    };
    let n = on[flat].2;
    dot(arr(axis.vec()), n).abs() < 1e-6 && dot(vsub(arr(origin), pair[flat]), n) > 0.95 * radius
}

/// The parts of such a joint ([`lies`]), its flat face's first; and beside each of the two places clicked the place where the
/// two touch, and the one just past the round part's side on the flat face's plane, on the side picked.
type Beside = ([usize; 2], Vec<[Vec3; 2]>);

/// [`Beside`] of `pick`; `None` for any other joint.
fn beside(pick: &FilletPick, parts: &[(&str, &Body)]) -> Option<Beside> {
    if !lies(pick, parts) {
        return None;
    }
    let (pair, on) = joint_faces(pick, parts)?;
    let surface = |i: usize| face_surface(parts[on[i].0].1, on[i].1);
    let (flat, bar) = match (surface(0), surface(1)) {
        (_, Some(FaceSurface::Cylinder { origin, axis, radius })) => (0, (origin, axis, radius)),
        (Some(FaceSurface::Cylinder { origin, axis, radius }), _) => (1, (origin, axis, radius)),
        _ => return None,
    };
    let bar = (Vec3::from(arr(bar.0)), Vec3::from(arr(bar.1.vec())), bar.2);
    let plane = (Vec3::from(pair[flat]), Vec3::from(on[flat].2));
    let at = |p: [f64; 3]| cad_geom::about_line::beside_bar(Vec3::from(p), bar, plane, 2.0 * MARK_HEIGHT);
    Some(([on[flat].0, on[1 - flat].0], pair.into_iter().filter_map(at).collect()))
}

/// Whether the flat face of such a joint ([`lies`]) ends right beside the round one, on the side picked: nearer than the
/// least size looked for ([`fitted::largest`]).
fn ends_beside(pick: &FilletPick, parts: &[(&str, &Body)]) -> bool {
    let Some(([flat, round], places)) = beside(pick, parts) else { return false };
    let holds = |part: usize, p: Vec3| parts[part].1.face_within(p, TOUCH).ok().flatten().is_some();
    // (at either place clicked; the two touch there)
    places.into_iter().any(|[under, past]| holds(flat, under) && holds(round, under) && !holds(flat, past))
}

/// Whether no fillet of `s`, at any size, has room at the joint `pick` for that reason ([`ends_beside`]).
fn no_room(pick: &FilletPick, parts: &[(&str, &Body)], size: FilletSize) -> bool {
    ends_beside(pick, parts)
        && lying_of(pick, parts, size, (FilletFace::Flat, None)).is_none()
        && fitted::largest(pick, parts, size, FilletFace::Flat, None).is_none()
}

/// `picks` without the joints that have no room for a bead of any size ([`no_room`]), on the other side with `far`, those counted in
/// `left`: the others are built without them (W893). All of them where none has room.
pub(super) fn with_room(s: &WeldSettings, parts: &[(&str, &Body)], picks: Vec<FilletPick>, far: bool, left: &mut usize) -> Result<Vec<FilletPick>> {
    if picks.len() < 2 {
        return Ok(picks);
    }
    let size = fillet_size(s)?;
    let bare = |pick: &FilletPick| {
        let side = if far { far_pick(pick, parts) } else { Some(*pick) };
        side.is_some_and(|side| no_room(&side, parts, size))
    };
    let room: Vec<FilletPick> = picks.iter().copied().filter(|pick| !bare(pick)).collect();
    if room.is_empty() {
        return Ok(picks);
    }
    *left = picks.len() - room.len();
    Ok(room)
}

/// The joint `pick` on each of its sides the fillet `s` welds: none for the other side of one that has none.
fn sides(s: &WeldSettings, pick: &FilletPick, parts: &[(&str, &Body)]) -> Vec<FilletPick> {
    let both = s.both_sides || s.all_around;
    let near = (both || s.side != "other").then_some(*pick);
    let far = if both || s.side == "other" { far_pick(pick, parts) } else { None };
    near.into_iter().chain(far).collect()
}

/// Whether the fillet `s` is along one joint, with no room for a bead of any size ([`no_room`]) on any side it welds.
pub(super) fn bare(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let (Ok(line), Ok(size)) = (picked(s, "line", parts), fillet_size(s)) else { return false };
    let [one] = fillet_joints(&line, parts).0[..] else { return false };
    let sides = sides(s, &one, parts);
    !sides.is_empty() && sides.iter().all(|side| no_room(side, parts, size))
}

/// Whether the picks `line` may name such a joint ([`lies`]), from their faces alone: a round one picked along a flat one, or
/// with none picked.
fn may_lie(line: &[Picked], parts: &[(&str, &Body)]) -> bool {
    let faces = || line.iter().filter(|p| !p.edge);
    let flats: Vec<Vec3> = faces().filter_map(|p| parts[p.part].1.face_plane_normal(p.index).ok().flatten()).map(|n| Vec3::from(n.value)).collect();
    faces().any(|p| {
        let Some(FaceSurface::Cylinder { axis, .. }) = face_surface(parts[p.part].1, p.index) else { return false };
        let way = Vec3::from(arr(axis.vec()));
        flats.is_empty() || flats.iter().any(|&n| cad_geom::about_line::lean(way, n).abs() < 1e-6)
    })
}

/// The fillet `s` on joints along round parts ([`lies`]) picked with others, as the weld of the others and one of each round part's
/// joints, where one build of them all drops the ones along round parts: all around, which looks for a foot to go round, and
/// beside a curved joint, whose builder reads joints off the parts' edges (W919). `None` for every other weld, and all around where a
/// round part has another joint too (a sheet's bend beside its flat foot: one bead goes round both, [`heels`]).
pub(super) fn split(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(WeldSettings, Vec<WeldSettings>)> {
    if s.weld_type != "fillet" || s.path.is_some() || s.stretch.is_some() || s.sides_apart().is_some() {
        return None;
    }
    let _asking = Asking::start(parts);
    let line = picked(s, "line", parts).ok()?;
    let group = s.picks.get("line").filter(|group| group.len() == line.len())?;
    if !may_lie(&line, parts) {
        return None;
    }
    // each joint, the faces it is on and the round part it lies along
    let mut joints: Vec<(FilletPick, [(usize, usize); 2], Option<usize>)> = Vec::new();
    for pick in fillet_joints(&line, parts).0 {
        let (_, on) = joint_faces(&pick, parts)?;
        joints.push((pick, on.map(|(part, face, _)| (part, face)), beside(&pick, parts).map(|([_, round], _)| round)));
    }
    let mut rounds: Vec<usize> = joints.iter().filter_map(|(.., round)| *round).collect();
    rounds.sort_unstable();
    rounds.dedup();
    let others = || joints.iter().filter(|(.., round)| round.is_none());
    let on_the_same = || others().any(|(_, on, _)| on.iter().any(|(part, _)| rounds.contains(part)));
    if rounds.is_empty() || others().next().is_none() || (s.all_around && on_the_same()) {
        return None;
    }
    // whether `p` names one of the joints along `of`; the picks that name none stay with the others, which tell of them
    let names = |p: &Picked, of: Option<usize>| {
        let own = if p.edge { fillet_joints(std::slice::from_ref(p), parts).0 } else { Vec::new() };
        joints.iter().any(|(pick, on, round)| *round == of && if p.edge { own.contains(pick) } else { on.contains(&(p.part, p.index)) })
    };
    let with = |take: &dyn Fn(&Picked) -> bool| {
        let mut one = s.clone();
        one.picks.insert("line".to_owned(), group.iter().zip(&line).filter(|(_, p)| take(p)).map(|(pick, _)| pick.clone()).collect());
        one
    };
    let rest = with(&|p| names(p, None) || !rounds.iter().any(|&round| names(p, Some(round))));
    let one_side = WeldSettings { both_sides: false, side: "arrow".into(), ..rest.clone() };
    if !s.all_around && !super::curved::by_picks(&super::lengths::whole_of(&one_side), parts) {
        return None;
    }
    let along = |&round: &usize| {
        let mut one = with(&|p| names(p, Some(round)));
        one.picks.remove("start");
        one
    };
    let along: Vec<WeldSettings> = rounds.iter().map(along).collect();
    // (each has fewer picks than `s`: one with all of them would be split the same way again, without end)
    let fewer = |one: &WeldSettings| one.picks.get("line").is_some_and(|picks| picks.len() < group.len());
    (fewer(&rest) && along.iter().all(fewer)).then_some((rest, along))
}

/// Tells in `built`, the fillet `s`, of the joints along round parts ([`lies`]) that were picked with others and have no bead, with
/// why: they were told as picks that name no joint, or not at all (W919). A bead that comes within half its leg of the line the two
/// parts touch along is taken for the joint's own.
pub(super) fn left_told(s: &WeldSettings, parts: &[(&str, &Body)], built: &mut BuiltWeld) {
    if s.weld_type != "fillet" || s.path.is_some() || s.stretch.is_some() || s.sides_apart().is_some() {
        return;
    }
    let _asking = Asking::start(parts);
    let (Ok(line), Ok(size)) = (picked(s, "line", parts), fillet_size(s)) else { return };
    if line.len() < 2 || !may_lie(&line, parts) {
        return;
    }
    let (joints, unread) = fillet_joints(&line, parts);
    if joints.len() < 2 {
        return;
    }
    let near = (0.5 * fillet_leg(s).unwrap_or(0.0)).max(TOUCH);
    let beaded = |side: &FilletPick| {
        let mut places: Vec<[f64; 3]> = beside(side, parts).into_iter().flat_map(|(_, places)| places).map(|[under, _]| arr(under)).collect();
        if let Some((root, _)) = root_of(s, parts, side, size) {
            places.extend((0..=32_u32).map(|k| crate::weld_fillet::openings::between(root, f64::from(k) / 32.0)));
        }
        // (an end of the line may lie past the joint: no place at all is no proof that a bead is missing)
        places.is_empty() || places.iter().any(|&p| built.bodies.iter().any(|bead| distance_within(bead, p, near) <= near))
    };
    let mut bare: Vec<Vec<FilletPick>> = joints.iter().filter(|pick| lies(pick, parts)).map(|pick| sides(s, pick, parts)).collect();
    bare.retain(|sides| !sides.is_empty() && !sides.iter().any(beaded));
    if bare.is_empty() {
        return;
    }
    let told = built.notices.iter().filter_map(|n| match n {
        WeldNotice::JointsTooNarrow { count, fits: Some(fits) } if *fits <= 0.0 => Some(*count),
        _ => None,
    });
    let told = told.max().unwrap_or(0);
    let tight = bare.iter().filter(|sides| sides.iter().any(|side| ends_beside(side, parts))).count();
    // (those were left out before the picks that name no joint were counted)
    let counted = bare.len().saturating_sub(told);
    let least = unread + other_kinds(s);
    for notice in &mut built.notices {
        if let WeldNotice::PicksSkipped { count } = notice {
            *count = count.saturating_sub(counted).max(least.min(*count));
        }
    }
    built.notices.retain(|n| !matches!(n, WeldNotice::PicksSkipped { count: 0 }));
    if tight > 0 && told == 0 {
        built.notices.push(WeldNotice::JointsTooNarrow { count: tight, fits: Some(0.0) });
    }
    // (one that was tried alone has told why)
    let other = bare.len() - tight;
    if other > 0 && !built.notices.iter().any(|n| matches!(n, WeldNotice::Curved(why) if why.contains("is not welded:"))) {
        let left = if other == 1 { "1 joint along a round part was".to_owned() } else { format!("{other} joints along round parts were") };
        let why = "left out: no bead could be laid there together with the other joints. Weld it on its own.";
        built.notices.push(WeldNotice::Curved(format!("{left} {why}")));
    }
}

/// Tells in `built`, the fillet `s` on both sides of several joints, of those left out on one side only for want of room there
/// ([`no_room`]), with that side: "1 joint was left out" was said though its other side is welded.
pub(super) fn side_left_told(s: &WeldSettings, parts: &[(&str, &Body)], built: &mut BuiltWeld) {
    let none_fits = |n: &WeldNotice| matches!(n, WeldNotice::JointsTooNarrow { fits: Some(fits), .. } if *fits <= 0.0);
    if s.weld_type != "fillet" || !(s.both_sides || s.all_around) || s.sides_apart().is_some() || !built.notices.iter().any(none_fits) {
        return;
    }
    let _asking = Asking::start(parts);
    let (Ok(line), Ok(size)) = (picked(s, "line", parts), fillet_size(s)) else { return };
    let joints = fillet_joints(&line, parts).0;
    let (mut arrow, mut other, mut whole) = (0, 0, 0);
    for pick in &joints {
        match (no_room(pick, parts, size), far_pick(pick, parts).map(|far| no_room(&far, parts, size))) {
            (true, Some(false)) => arrow += 1,
            (false, Some(true)) => other += 1,
            (true, _) => whole += 1,
            _ => {}
        }
    }
    if arrow + other == 0 {
        return;
    }
    built.notices.retain(|n| !none_fits(n));
    if whole > 0 {
        built.notices.push(WeldNotice::JointsTooNarrow { count: whole, fits: Some(0.0) });
    }
    // (a side with no room at any joint is not built at all, and told so)
    for (side, count) in [("arrow", arrow), ("other", other)] {
        if count > 0 && count < joints.len() {
            let (left, beside) = if count == 1 { ("1 joint was".to_owned(), "it") } else { (format!("{count} joints were"), "them") };
            built.notices.push(WeldNotice::Curved(format!(
                "On the {side} side {left} left out: a face ends right beside {beside}, with no room for a fillet's leg of any size."
            )));
        }
    }
}

/// Whether every one of `picks` is such a joint ([`lies`]), on the other side with `far`.
pub(super) fn all(picks: &[FilletPick], parts: &[(&str, &Body)], far: bool) -> bool {
    picks.iter().all(|pick| if far { far_pick(pick, parts).is_some_and(|pick| lies(&pick, parts)) } else { lies(pick, parts) })
}

/// Whether the lengths of `s` (From/To, intermittent) are laid here, with their shaped ends: along
/// one such joint. Any other's are cut from the whole bead ([`super::lengths`]).
pub(super) fn lays_lengths(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    if s.all_around || s.blend_toes || end_shapes(s) == [End::Square; 2] {
        return false;
    }
    let Ok(line) = picked(s, "line", parts) else { return false };
    matches!(fillet_joints(&line, parts).0[..], [one] if lies(&one, parts))
}

/// The lines the fillet `s` runs along where it goes on round the corners between such joints (a
/// tray's bends, their reliefs between them), each carried on to the corner points: one course
/// round them all. `None` where no two of them meet. `notices`: what is told of the weld built, whose
/// size may be smaller than asked.
pub(super) fn course(s: &WeldSettings, parts: &[(&str, &Body)], notices: &[WeldNotice]) -> Option<Vec<[[f64; 3]; 2]>> {
    if s.all_around || s.blend_toes {
        return None;
    }
    let found = fillet_joints(&picked(s, "line", parts).ok()?, parts).0;
    let far = s.side == "other";
    if found.len() < 2 || !all(&found, parts, far) {
        return None;
    }
    let (size, faces) = (fillet_size(s).ok()?, fillet_faces(s));
    // (a run that does not take the size or the halves asked: at the size told, flat, on the same line)
    let laid = over_round::scaled(size, sized::share_told(notices));
    let of = |pick: &FilletPick| {
        let pick = if far { far_pick(pick, parts)? } else { *pick };
        lying_of(&pick, parts, size, faces).or_else(|| lying_of(&pick, parts, laid, (FilletFace::Flat, None)))
    };
    let mut runs: Vec<Option<LyingRun>> = found.iter().map(|pick| of(pick).map(Some)).collect::<Option<_>>()?;
    let corners = runs_meeting(&mut runs);
    if corners.is_empty() {
        return None;
    }
    let mut lines: Vec<[[f64; 3]; 2]> = runs.iter().flatten().map(|run| run.line()).collect();
    for (i, e, j, f, p) in corners {
        lines[i][e] = p;
        lines[j][f] = p;
    }
    Some(lines)
}

/// The root of the bead of a fillet along one such joint, end to end. Read off the bead, a run no longer
/// than about twice the bead's width gives no line, or one across it.
pub(super) fn root(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<[[f64; 3]; 2]> {
    if s.weld_type != "fillet" {
        return None;
    }
    let found = fillet_joints(&picked(s, "line", parts).ok()?, parts).0;
    let [pick] = found[..] else { return None };
    root_at(s, parts, &pick).map(|(line, _)| line)
}

/// The root of a fillet's bead along such a joint, end to end, and the round face: its part and its place there.
type Rooted = ([[f64; 3]; 2], (usize, usize));

/// The roots of the beads of the fillet `s`: one for each joint picked, `None` for a joint of another kind (W852). None at
/// all for another weld, or all around, which runs on past the joints picked.
pub(super) fn roots(s: &WeldSettings, parts: &[(&str, &Body)]) -> Vec<Option<Rooted>> {
    if s.weld_type != "fillet" || s.all_around {
        return Vec::new();
    }
    let Ok(line) = picked(s, "line", parts) else { return Vec::new() };
    fillet_joints(&line, parts).0.iter().map(|pick| root_at(s, parts, pick)).collect()
}

/// The root of the bead of `s` along the joint `pick`. `None` where that is no such joint ([`lies`]).
fn root_at(s: &WeldSettings, parts: &[(&str, &Body)], pick: &FilletPick) -> Option<Rooted> {
    let pick = if s.side == "other" { far_pick(pick, parts)? } else { *pick };
    root_of(s, parts, &pick, fillet_size(s).ok()?)
}

/// [`root_at`] of the joint as it is given, on whichever side that is.
fn root_of(s: &WeldSettings, parts: &[(&str, &Body)], pick: &FilletPick, size: FilletSize) -> Option<Rooted> {
    if !lies(pick, parts) {
        return None;
    }
    let (_, on) = joint_faces(pick, parts)?;
    let round = on.iter().find(|(part, face, _)| matches!(face_surface(parts[*part].1, *face), Some(FaceSurface::Cylinder { .. })))?;
    // (where the size asked does not fit, the bead is laid smaller, its root on the same line)
    let smaller = || [1.0, 0.5, 0.25, 0.125].into_iter().find_map(|k| lying_of(pick, parts, over_round::scaled(size, k), (FilletFace::Flat, None)));
    let run = lying_of(pick, parts, size, fillet_faces(s)).or_else(smaller)?;
    let off = vadd(vscale(arr(run.frame.x), run.root.x), vscale(arr(run.frame.y), run.root.y));
    Some((run.line().map(|p| vadd(p, off)), (round.0, round.1)))
}

/// The fillets along `picks`, each of `sizes`, its face's one arc or two halves of `faces`, their free
/// ends shaped as `ends`: joined round the corners they meet at. With `row` (one joint
/// only) its lengths, each with the shaped ends. `start`, `order`, `second` as in
/// [`super::fillet_side`]; the start chosen afresh comes back for the weld to save.
#[allow(clippy::too_many_arguments)]
pub(super) fn laid(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    order: &[usize],
    picks: &[FilletPick],
    sizes: &[FilletSize],
    faces: &[(FilletFace, Option<FilletFace>)],
    ends: [End; 2],
    row: Option<&Row>,
    start: Option<(&Body, usize)>,
    second: bool,
) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let _span = solidcraft_profile::span("weld", "lying_shaped");
    let among: Vec<&Body> = order.iter().map(|&i| parts[i].1).collect();
    let run = |((pick, &size), &face)| lying_of(pick, parts, size, face).map(Some);
    let mut runs: Vec<Option<LyingRun>> = picks.iter().zip(sizes).zip(faces).map(run).collect::<Option<_>>().ok_or(HALF_RUNS_IN)?;
    // (these beads have no root past the joint)
    let mut notices = if s.size.contains_key("s") { vec![WeldNotice::PenetrationNotDrawn] } else { Vec::new() };
    let mut words = Vec::new();
    if let (Some(row), [Some(run)]) = (row, &runs[..]) {
        let length = run.to - run.from;
        let mut told = Vec::new();
        let laid = row_spans(row, length, 1, &mut told)?;
        let line = run.line().map(Vec3::from);
        let (laid, chosen, path, turned) = from_start(start, &among, laid, line)?;
        notices.extend(told.into_iter().map(WeldNotice::Fillet));
        notices.push(WeldNotice::PathLength { length });
        let path = path.map(arr);
        if s.extent.is_some() {
            notices.push(WeldNotice::PathRun { ends: path });
        }
        if s.spans.is_some() {
            notices.push(sections_told(path, placed_sections(&laid, line, length, turned), second));
        }
        let shapes = if turned { [ends[1], ends[0]] } else { ends };
        let mut bodies = Vec::new();
        for l in laid.iter().filter(|l| !l.skip) {
            let [from, to] = l.span.map(|t| run.from + t * length);
            let own = [l.ends[0].unwrap_or(shapes[0]), l.ends[1].unwrap_or(shapes[1])];
            bodies.push(LyingRun { from, to, ends: own, ..run.clone() }.built(&mut words).ok_or(HALF_RUNS_IN)?);
        }
        notices.extend(words.into_iter().map(in_words));
        return Ok((BuiltWeld { bodies, notices }, chosen.and_then(|st| start_pick(parts, order, st))));
    }

    let corners = runs_meeting(&mut runs);
    // the runs that meet, by the first of them, and the ends each group has left
    let mut group: Vec<usize> = (0..runs.len()).collect();
    let mut free = vec![[true; 2]; runs.len()];
    for &(i, e, j, f, _) in &corners {
        free[i][e] = false;
        free[j][f] = false;
        let (one, other) = (group[i].min(group[j]), group[i].max(group[j]));
        group.iter_mut().filter(|g| **g == other).for_each(|g| *g = one);
    }
    let mut chosen = None;
    let mut closed = false;
    let firsts: Vec<usize> = (0..runs.len()).filter(|&i| group[i] == i).collect();
    for first in firsts {
        let tips: Vec<(usize, usize, [f64; 3])> = (0..runs.len())
            .filter(|&i| group[i] == first)
            .flat_map(|i| [0, 1].map(|e| (i, e)))
            .filter(|&(i, e)| free[i][e])
            .filter_map(|(i, e)| Some((i, e, runs[i].as_ref()?.end(e).0)))
            .collect();
        let [(a, at_a, p), (b, at_b, q)] = tips[..] else {
            closed = true;
            continue;
        };
        // which end is the start's matters where the two differ only (W123)
        let mut turned = false;
        if ends[0] != ends[1] {
            let (_, st, _, other) = from_start(start, &among, Vec::new(), [Vec3::from(p), Vec3::from(q)])?;
            turned = other;
            chosen = chosen.or(st);
        }
        for (i, e, last) in [(a, at_a, turned), (b, at_b, !turned)] {
            if let Some(run) = runs[i].as_mut() {
                run.ends[e] = ends[usize::from(last)];
            }
        }
    }
    let mut made = Vec::with_capacity(runs.len());
    for run in runs.iter().flatten() {
        made.push(Some(run.built(&mut words).ok_or(HALF_RUNS_IN)?));
    }
    if closed && ends != [End::Square; 2] {
        notices.push(WeldNotice::Curved("This weld runs all the way round: it has no ends to taper or round.".to_owned()));
    }
    notices.extend(words.into_iter().map(in_words));
    let (bodies, turned) = round_corners(&runs, made, corners);
    notices.extend(turned.told(false));
    Ok((BuiltWeld { bodies, notices }, chosen.and_then(|st| start_pick(parts, order, st))))
}

/// [`laid`], whole, for `picks` that are picked beside joints of another kind: each at the size that fits it (W855). With the
/// share of `size` each has, for [`sizes_told`], and the picks that have no size that fits, not laid. `None` where none has one.
#[allow(clippy::too_many_arguments)]
pub(super) fn laid_beside(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    order: &[usize],
    picks: &[FilletPick],
    size: FilletSize,
    faces: (FilletFace, Option<FilletFace>),
    ends: [End; 2],
    start: Option<(&Body, usize)>,
    second: bool,
) -> Option<(BuiltWeld, Vec<(FilletPick, f64)>, Vec<FilletPick>)> {
    let mut told: Vec<WeldNotice> = Vec::new();
    let mut fits: Vec<(f64, (FilletFace, Option<FilletFace>))> = Vec::new();
    let (mut own, mut rest): (Vec<FilletPick>, Vec<FilletPick>) = (Vec::new(), Vec::new());
    for pick in picks {
        let fit = if let Some(other) = faces.1 {
            halves_fit(pick, parts, size, [faces.0, other]).map(|(_, share, [a, b], said)| (share, (a, Some(b)), said))
        } else if lying_of(pick, parts, size, faces).is_some() {
            Some((1.0, faces, Vec::new()))
        } else {
            fitted::largest(pick, parts, size, faces.0, None).map(|(_, share)| (share, faces, Vec::new()))
        };
        let Some((share, halves, said)) = fit else {
            rest.push(*pick);
            continue;
        };
        own.push(*pick);
        fits.push((share, halves));
        for notice in said {
            if !told.contains(&notice) {
                told.push(notice);
            }
        }
    }
    if own.is_empty() {
        return None;
    }
    // (sizes a hair apart are one)
    if sized::on_some(fits.iter().map(|fit| fit.0), fillet_leg(s).unwrap_or(0.0)).is_none()
        && let Some(&least) = fits.iter().min_by(|a, b| a.0.total_cmp(&b.0))
    {
        fits.fill(least);
    }
    let sizes: Vec<FilletSize> = fits.iter().map(|fit| over_round::scaled(size, fit.0)).collect();
    let halves: Vec<(FilletFace, Option<FilletFace>)> = fits.iter().map(|fit| fit.1).collect();
    let (mut built, _) = laid(s, parts, order, &own, &sizes, &halves, ends, None, start, second).ok()?;
    built.notices.extend(told);
    Some((built, own.into_iter().zip(fits.iter().map(|fit| fit.0)).collect(), rest))
}

/// Tells in `notices` the smallest size of the joints `laid`, each with its share of the size asked, and which have more.
pub(super) fn sizes_told(notices: &mut Vec<WeldNotice>, laid: &[(FilletPick, f64)], parts: &[(&str, &Body)], leg: f64) {
    let share = laid.iter().map(|one| one.1).fold(1.0, f64::min);
    if share >= 1.0 {
        return;
    }
    notices.retain(|n| !matches!(n, WeldNotice::SizeReduced { .. }));
    notices.push(WeldNotice::SizeReduced { share });
    if let Some(on_some) = sized::on_some(laid.iter().map(|one| one.1), leg) {
        notices.push(on_some);
        notices.push(WeldNotice::RunSizes { runs: laid.iter().filter_map(|(pick, share)| heels::run_of(pick, *share, parts)).collect() });
    }
}

fn in_words(words: &str) -> WeldNotice {
    WeldNotice::Curved(words.to_owned())
}

/// The fillet of `size` with the two halves `faces` on the joint `pick` ([`lies`]) as far as it fits (W841): its bead with a
/// flat face, the share of `size` and the halves it is laid with, and what the user is told of these. Its legs are the
/// longest that stay on both parts: a throat's grow by a concave half's dip, so of a narrow plate they run off at a throat that a
/// flat face still has there. A half too high or deep for the legs is lowered, as on parts that meet in a corner. `None` where no flat
/// one fits; halves that do not build come back as they are, for [`laid`] to refuse.
pub(super) fn halves_fit(
    pick: &FilletPick,
    parts: &[(&str, &Body)],
    size: FilletSize,
    faces: [FilletFace; 2],
) -> Option<(Body, f64, [FilletFace; 2], Vec<WeldNotice>)> {
    // the bead with a flat face at the size `of`, else at the largest that fits, that size and its share
    let flat = |of: FilletSize| {
        let bead = |of: FilletSize| quick_fillet(pick, parts, of, FilletFace::Flat, None);
        if let Some(bead) = bead(of) {
            return Some((bead, of, 1.0));
        }
        let (fits, share) = fitted::largest(pick, parts, of, FilletFace::Flat, None)?;
        Some((bead(fits)?, fits, share))
    };
    let first = flat(size)?;
    if first.2 >= 1.0 && lying_of(pick, parts, size, (faces[0], Some(faces[1]))).is_some() {
        return Some((first.0, 1.0, faces, Vec::new()));
    }
    let wedge = lying_of(pick, parts, first.1, (FilletFace::Flat, None))?.wedge;
    let mut told = Vec::new();
    let mut halves = float_fill::halves_that_fit(size, wedge, faces, &mut told);
    let (bead, fits, mut share) = match size {
        FilletSize::Legs(_) => first,
        // (where no longer legs are found, the ones the flat face has)
        FilletSize::Throat(_) => match legs_of_halves(size, wedge, halves).and_then(|legs| flat(FilletSize::Legs(legs))) {
            Some(longer) => longer,
            None => (first.0, FilletSize::Legs(legs_of_halves(first.1, wedge, [FilletFace::Flat; 2])?), 0.0),
        },
    };
    if share < 1.0 {
        told.clear();
        halves = float_fill::halves_that_fit(fits, wedge, faces, &mut told);
        if let FilletSize::Throat(a) = size {
            share = (halves_sized(fits, wedge, halves)?.1 / a).min(1.0);
        }
    }
    Some((bead, share, halves, told))
}

/// The equal or own legs of a face of two halves `faces` for `size`, between legs at the angle
/// `wedge`, as the kernel's bead has them on parts that meet in a corner: a throat's legs grow by a
/// concave half's dip. `None` for a half past the kernel's bound.
pub(super) fn legs_of_halves(size: FilletSize, wedge: f64, faces: [FilletFace; 2]) -> Option<[f64; 2]> {
    halves_sized(size, wedge, faces).map(|(legs, _)| legs)
}

/// [`legs_of_halves`], and the throat.
fn halves_sized(size: FilletSize, wedge: f64, faces: [FilletFace; 2]) -> Option<([f64; 2], f64)> {
    let halves = faces.map(|face| match face {
        FilletFace::Flat => 0.0,
        FilletFace::Convex { height } => height,
        FilletFace::Concave { depth } => -depth,
    });
    let face = if halves == [0.0; 2] { BeadFace::Arc(0.0) } else { BeadFace::Halves(halves) };
    let size = match size {
        FilletSize::Throat(a) => Size::Throat(a),
        FilletSize::Legs(legs) => Size::Legs(legs),
    };
    bead::legs_and_throat(size, wedge, face)
}

/// The flat wall that `round`, a sheet's bend, of `body` runs on into, tangent, the way `way` round its
/// axis (1 or -1) from the angle `start`: the wall's face and the two as they stand in the section of `frame`
/// (its origin, x and y), where the bend is a circle of `radius` round `centre`. `None` for a bar with none.
pub(super) fn wall_over(
    body: &Body,
    round: usize,
    [origin, x, y]: [[f64; 3]; 3],
    (centre, radius): (Vec2, f64),
    [start, way]: [f64; 2],
) -> Option<(usize, RoundSide)> {
    let flat = |v: [f64; 3]| Vec2::new(dot(v, x), dot(v, y));
    let own = round as u32;
    let edges = body.edge_faces_and_points();
    let found = edges.iter().filter(|(faces, _)| faces.len() == 2 && faces.contains(&own)).filter_map(|(faces, points)| {
        let wall = *faces.iter().find(|f| **f != own)? as usize;
        let normal = body.face_plane_normal(wall).ok().flatten()?.value;
        let mut places = points.iter().map(|&p| flat(vsub(arr(p), origin)));
        let at = places.next()?;
        // (an edge along the bend is one point of the section)
        if places.any(|p| p.dist(at) > TOUCH) {
            return None;
        }
        Some((wall, RoundSide::new((centre, radius), (at, flat(normal)), [start, way], TOUCH)?))
    });
    found.max_by(|a, b| a.1.turned(start).total_cmp(&b.1.turned(start)))
}

/// Whether nothing of the section `region` lies in the sheet behind the flat `wall` over its bend.
pub(super) fn off_wall(region: &Region2, wall: &RoundSide) -> bool {
    !region.outer.segs.iter().flat_map(|seg| seg.polyline(1e-3)).any(|p| wall.behind(p, 1e-6))
}

/// `region`, a section with a flat face from toe to toe (`toes`, the first leg's first), with that
/// face in two halves, each its own of `faces` over its half of the line. `None` where a half
/// runs into the flat part (y under 0) or the cylinder of `radius` round `centre`.
pub(super) fn halved(region: &Region2, toes: [Vec2; 2], faces: [FilletFace; 2], centre: Vec2, radius: f64) -> Option<Region2> {
    const SAME: f64 = 1e-6;
    let outer = region.outer.ccw();
    let near = |p: Vec2, q: Vec2| p.dist(q) <= SAME;
    let (at, turned) = outer.segs.iter().enumerate().find_map(|(k, seg)| match *seg {
        Seg2::Line { a, b } if near(a, toes[0]) && near(b, toes[1]) => Some((k, false)),
        Seg2::Line { a, b } if near(a, toes[1]) && near(b, toes[0]) => Some((k, true)),
        _ => None,
    })?;
    let middle = toes[0].lerp(toes[1], 0.5);
    let ([p, q], faces) = if turned { ([toes[1], toes[0]], [faces[1], faces[0]]) } else { (toes, faces) };
    // (the loop runs counter-clockwise: out of the section is on the right)
    let half = |a: Vec2, b: Vec2, face: FilletFace| match face {
        FilletFace::Flat => Some(Seg2::Line { a, b }),
        FilletFace::Convex { height } => cad_geom::circle_points::arc_round(a, b, a.lerp(b, 0.5), height),
        FilletFace::Concave { depth } => cad_geom::circle_points::arc_round(b, a, a.lerp(b, 0.5), depth).map(|arc| arc.reversed()),
    };
    let halves = [half(p, middle, faces[0])?, half(middle, q, faces[1])?];
    // (a toe round the flat face's rounded edge lies under that face, B19-20)
    let low = toes[0].y.min(toes[1].y).min(0.0);
    let clear = |v: Vec2| v.y >= low - SAME && v.dist(centre) >= radius - SAME;
    if !halves.iter().flat_map(|seg| seg.polyline(1e-3)).all(clear) {
        return None;
    }
    let mut segs = outer.segs;
    drop(segs.splice(at..=at, halves));
    Some(Region2 { outer: Loop2 { segs }, holes: region.holes.clone() })
}

impl LyingRun {
    /// The line it lies along, on the flat face, its start first.
    fn line(&self) -> [[f64; 3]; 2] {
        [self.end(0).0, self.end(1).0]
    }

    /// Its bead with its shaped ends; with square ones where the kernel builds none. `words`: what the
    /// user is told of the ends, each once.
    fn built(&self, words: &mut Vec<&'static str>) -> Option<Body> {
        if self.ends == [End::Square; 2] {
            return self.prism();
        }
        let (bead, told) = match self.shaped() {
            Some((bead, shortened)) => (bead, shortened.then_some(ENDS_SHORTENED)),
            None => (self.prism()?, Some(ENDS_SQUARE)),
        };
        words.extend(told.filter(|told| !words.contains(told)));
        Some(bead)
    }

    /// Its bead with its shaped ends, and whether they are shorter than they would be with room.
    fn shaped(&self) -> Option<(Body, bool)> {
        // the arcs of a face read to a hundredth, added so none of it is missed (as `weld_float`)
        const SAGITTA: f64 = 0.01;
        let (x, y) = (arr(self.frame.x), arr(self.frame.y));
        let along = cross(x, y);
        let place = |v: Vec2, t: f64| vadd(vadd(arr(self.frame.origin), vscale(along, t)), vadd(vscale(x, v.x), vscale(y, v.y)));
        let far = self.region.outer.segs.iter().flat_map(|seg| seg.polyline(SAGITTA)).map(|p| p.dist(self.root)).fold(0.0, f64::max);
        let reach = far + SAGITTA;
        // (an end longer than there is room for beside the other one is shaped within that room, as
        // `weld_float::prism_ended` has it)
        let room = (self.to - self.from) / self.ends.iter().filter(|end| **end != End::Square).count().max(1) as f64;
        let round = |end: End| if end == End::Round { reach.min(room) } else { 0.0 };
        let (from, to) = (self.from + round(self.ends[0]), self.to - round(self.ends[1]));
        let part = |from: f64, to: f64| LyingRun { from, to, ..self.clone() }.prism();
        let mut pieces = Vec::new();
        if to - from > TOUCH {
            pieces.push(part(from, to)?);
        }
        for (end, tip, way) in [(self.ends[0], self.from, 1.0), (self.ends[1], self.to, -1.0)] {
            let l = round(end);
            if l <= 0.0 {
                continue;
            }
            // within half an ellipsoid round the joint's line that ends at the tip; the bead runs on
            // a little past the tip, so the ellipsoid alone ends it
            let (inner, past) = (tip + way * l, tip - way * 0.1 * l);
            let bead = part(inner.min(past), inner.max(past))?;
            let axis = |v: [f64; 3], k: f64| [v[0] * k, v[1] * k, v[2] * k, 0.0];
            let [px, py, pz] = place(self.root, inner);
            let ball = profiles::ball([0.0; 3], 1.0, Some(&[axis(along, l), axis(x, reach), axis(y, reach), [px, py, pz, 1.0]])).ok()?;
            pieces.push(boolean(&bead, &ball, BoolOp::Intersect).ok()??);
        }
        let mut whole = match &pieces[..] {
            [one] => one.clone(),
            several => union_all(&several.iter().collect::<Vec<_>>()).ok()?,
        };
        // out of the joint, square to the line from toe to toe: how high the bead stands
        let [p, q] = self.toes;
        let out = cad_geom::section_points::off_root(p, q, self.root)?;
        let (low, high) = affine::region_extent_along(&self.region, out, 1e-6)?;
        let (high, ramp) = (high - low, (high - low).min(room));
        let raised = vadd(vscale(x, out.x), vscale(y, out.y));
        for (end, tip, way) in [(self.ends[0], self.from, -1.0), (self.ends[1], self.to, 1.0)] {
            if end == End::Taper {
                let steep = vscale(vadd(vscale(along, way * high), vscale(raised, ramp)), -1.0);
                let plane = Plane::from_normal(place(out * low, tip).into(), steep)?;
                whole = half_space(&whole, &plane, true).ok()?.0?;
            }
        }
        let wanted = |end: &End| match end {
            End::Square => 0.0,
            End::Taper => high,
            _ => reach,
        };
        Some((whole, self.ends.iter().any(|end| wanted(end) > room)))
    }
}
