//! Fillets round a part that goes into an opening of the other one, or right through it (#24180, B17-3,
//! B33-1, B7-8, B37-10): a duct in a flange, a box section through a plate, a tab standing proud of its
//! slot. The builders of a bead that wraps its corners know a foot that stands on a face, and here the
//! foot lies deeper. For them alone the opening is filled and the part cut off level with the face, which
//! is the same joint. The parts are only read and nothing moves.
//!
//! And all around a plate inside a duct (a baffle): the bead runs along every wall round the face clicked.

use solidcraft_kernel::api::{Plane, Vec3};
use solidcraft_kernel::{Body, BoolOp, boolean, half_space};

use super::{
    Asking, BuiltWeld, FilletPick, GAP_SLACK, NO_FAR_CORNER, OFF_JOINT, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, WeldTask, arr,
    build_touching, carried, cross, distance, distance_within, distances, dot, face_at, fillet_joints, fillet_leg, fillet_throat, joint_faces,
    nearest_face_of, on_face, open_foot, other_side_added, picked, plate_thickness, rings, row_of, to_segment, vadd, vscale, vsub, vunit, walls,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_joints::{DEFAULT_REACH_MM, max_gap};
use crate::weld_plug::open_room;
use crate::weld_tolerance::{Deviation, Joint, Sizes};

type P3 = [f64; 3];

/// How far up and down a side from the face it goes through it is looked for (mm).
const PAST: f64 = 2.0 * TOUCH;
/// Two ends of a rim's edges this near are one (mm).
const SAME: f64 = 1e-3;
/// How the notice of a bead along every wall that is no closed ring starts: lengths laid on such beads are
/// laid all the way ([`super::lengths`]).
pub(super) const EACH_WALL: &str = "a bead along each wall";

/// The corner between a side of the part that goes in and the face it comes out of.
#[derive(Clone, Copy)]
struct Corner {
    /// The part that goes in and its side; the part with the opening and its face. In the parts given.
    side: (usize, usize),
    face: (usize, usize),
    /// Where the side goes through the face; a point of the side above it.
    root: P3,
    above: P3,
    /// Up off the face; up along the side; out from the side along the face.
    m: P3,
    up: P3,
    out: P3,
    /// Whether the side was picked before the face.
    first: bool,
    /// Picked where the side stands on the face beside what goes through it (a sheet with a tab): `root` is at
    /// the tab.
    stands: bool,
}

/// What such a fillet is built on.
enum Through {
    /// Every corner picked, all round one part in one opening.
    Opening(Vec<Corner>),
    /// A plate between walls, at the wall picked.
    Baffle(Corner),
    /// A lid slid over the part, the end of each of its walls picked, and how many of them stand too far off.
    Skirts(Box<WeldSettings>, usize),
}

/// The parts as the builder takes them.
struct Level {
    asked: WeldSettings,
    bodies: Vec<Body>,
    told: Option<WeldNotice>,
    /// The part with the opening and the one in it.
    pair: [usize; 2],
    /// Whether the part cut off is hollow there.
    hollow: bool,
}

/// The fillet `s` round a part in an opening. `None` for any other weld, and where a bead of it does not
/// build so: the other builders take the parts as they are.
pub(super) fn fillet(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    task: Option<&WeldTask>,
    curved: bool,
) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    // (a plate between walls picked one by one: over its rounded corners)
    if !s.all_around
        && let Some((built, _)) = over_rounds(s, parts, curved)
    {
        return Some(Ok((built, None)));
    }
    let corners = match read(s, parts)? {
        Through::Baffle(at) => {
            let round = |at: &Corner| -> Option<Result<BuiltWeld>> {
                let (asked, bare) = walls_round(s, parts, at)?;
                let (built, bare) = match over_rounds(&asked, parts, curved) {
                    Some((built, rounds)) => (Ok((built, None)), bare.saturating_sub(rounds)),
                    None => (build_touching(&asked, parts, task, curved), bare),
                };
                Some(built.map(|(mut built, _)| {
                    if bare > 0 {
                        let why = format!("{EACH_WALL}; {bare} side(s) of the plate have no wall beside them, a corner cut off");
                        built.notices.push(WeldNotice::AroundNotBuilt { why });
                    }
                    built
                }))
            };
            return sides(s, || round(&at), || behind(&at, parts).and_then(|at| round(&at)));
        }
        Through::Skirts(asked, apart) => {
            let round = || {
                Some(build_touching(&asked, parts, task, curved).map(|(mut built, _)| {
                    if apart > 0 || !rings(&built.bodies) {
                        let mut why = format!("{EACH_WALL}, the corners between them open");
                        if apart > 0 {
                            why += &format!("; {apart} wall(s) left out, further off than a fillet bridges");
                        }
                        built.notices.push(WeldNotice::AroundNotBuilt { why });
                    }
                    built
                }))
            };
            return sides(s, round, || None);
        }
        Through::Opening(corners) => corners,
    };
    let _span = solidcraft_profile::span("weld", "fillet_through");
    let own = s;
    let lay = |s: &WeldSettings, level: &Level| {
        let now: Vec<(&str, &Body)> = parts.iter().zip(&level.bodies).map(|(&(name, _), body)| (name, body)).collect();
        let _asking = Asking::start(&now);
        build_touching(s, &now, None, curved).map(|(mut built, _)| {
            let across = carried::throat_told(own, s, parts, level.pair, &built);
            built.notices.extend(level.told.clone().into_iter().chain(across));
            built
        })
    };
    // one side of the part: its other side is the side behind it, on the same face
    if !(s.all_around || corners.len() > 1) {
        let level = level(s, parts, &corners).filter(|level| !level.hollow)?;
        return lay(&level.asked, &level).ok().map(|built| Ok((built, None)));
    }
    // round it: its other side is the opening's far face
    let one = WeldSettings { both_sides: false, side: "arrow".to_owned(), ..s.clone() };
    let round = |corners: &[Corner]| level(&one, parts, corners).map(|level| lay(&level.asked, &level));
    let far = || corners.iter().map(|corner| behind(corner, parts)).collect::<Option<Vec<Corner>>>().and_then(|far| round(&far));
    sides(s, || round(&corners), far)
}

/// A corner of a plate in a duct (a baffle) between two walls picked, where the plate has an edge of its own.
struct OpenCorner {
    /// Where the bead would turn: the walls' own corner at the plate's face, else the middle of the plate's edge.
    spot: P3,
    /// The plate's round there and the part whose two walls meet at `spot`, where it is that and nothing else.
    round: Option<(Vec<P3>, usize)>,
}

/// The corners of the plate the fillet `s` names by the walls round it, one by one, that lie open between two of them;
/// and its corner at the first wall. `None` for any other weld, and for one laid in lengths.
fn open_corners(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<(Corner, Vec<OpenCorner>)> {
    if s.weld_type != "fillet" || s.all_around || s.stretch.is_some() || row_of(s, 0.0, false).is_some() {
        return None;
    }
    let joints = fillet_joints(&picked(s, "line", parts).ok()?, parts).0;
    if joints.len() < 2 {
        return None;
    }
    let corners: Vec<Corner> = joints.iter().map(|joint| corner(joint, parts)).collect::<Option<_>>()?;
    let at = *corners.first()?;
    let (plate, face) = at.face;
    if corners.iter().any(|c| c.stands || c.face != at.face) {
        return None;
    }
    let rim = rim(parts[plate].1, face, at.root)?;
    // (the plate's outline, not an opening's)
    if within(&rim, &at) {
        return None;
    }
    let middle = |pts: &[P3]| match *pts {
        [a, b] => vscale(vadd(a, b), 0.5),
        _ => pts[pts.len() / 2],
    };
    let beside = |pts: &[P3]| face_at(parts, vadd(middle(pts), vscale(at.m, PAST))).filter(|on| on.0 != plate);
    let around: Vec<Option<&Corner>> =
        rim.iter().map(|(_, pts)| beside(pts).and_then(|(part, wall, _)| corners.iter().find(|c| c.side == (part, wall)))).collect();
    let count = around.len();
    let open = |k: usize| -> Option<OpenCorner> {
        let one = around[k]?;
        let step = (1..count).find(|i| around[(k + i) % count].is_some())?;
        let two = around[(k + step) % count]?;
        // (a flat side with a wall beside it that was not picked is no corner)
        let mut between = (1..step).map(|i| &rim[(k + i) % count].1);
        if step < 2 || one.side == two.side || dot(one.out, two.out).abs() > 0.9 || between.any(|pts| pts.len() == 2 && beside(pts).is_some()) {
            return None;
        }
        let pts = &rim[(k + step / 2) % count].1;
        let q = middle(pts);
        // (where the plate goes on from there towards both walls it is the free corner of a gusset between them, W740)
        let towards = vunit(vadd(one.out, two.out))?;
        if on_face(parts[plate].1, face, vsub(q, vscale(towards, PAST)), GAP_SLACK).is_some() {
            return None;
        }
        let walls = parts[one.side.0].1;
        let both = |fs: &[u32]| [one.side.1, two.side.1].iter().all(|&f| fs.contains(&(f as u32)));
        let edge = if one.side.0 == two.side.0 { walls.edge_faces_and_points().iter().position(|(fs, _)| both(fs)) } else { None };
        let met = edge.and_then(|edge| walls.closest_to_point(&[], &[edge], q).ok().flatten()).map(|on| on.to);
        let round = (met.is_some() && step == 2 && pts.len() > 2).then(|| (pts.clone(), one.side.0));
        Some(OpenCorner { spot: met.unwrap_or(q), round })
    };
    Some((at, (0..count).filter_map(open).collect()))
}

/// The fillet `s` on the walls round a plate in a duct, picked one by one, carried over the plate's rounded corners to
/// the walls' own and mitred there, and how many (B33-7). The gap between the plate and the walls, square to
/// the plate, is widest in the middle of the round; it may be as wide as any fillet's ([`max_gap`]), and past the weld's
/// own quality level it is told. For the builder alone those corners are filled out sharp. `None` for any
/// other weld, and where no round is as narrow or the bead does not build so.
fn over_rounds(s: &WeldSettings, parts: &[(&str, &Body)], curved: bool) -> Option<(BuiltWeld, usize)> {
    let (at, corners) = open_corners(s, parts)?;
    let plate = at.face.0;
    if corners.iter().all(|corner| corner.round.is_none()) {
        return None;
    }
    let deep = depth(parts[plate].1, &at)?;
    let thickness = [at.side.0, plate].into_iter().filter_map(|i| plate_thickness(parts[i].1)).reduce(f64::min);
    let limit = max_gap(s, thickness)?.mm + GAP_SLACK;
    let (mut sharp, mut count, mut widest) = (parts[plate].1.clone(), 0, 0.0_f64);
    for (corner, (pts, duct)) in corners.iter().filter_map(|corner| Some((corner, corner.round.as_ref()?))) {
        let samples: Vec<Vec3> = pts.iter().map(|&p| p.into()).collect();
        let gap = distances(parts[*duct].1, &samples).into_iter().fold(0.0, f64::max);
        let (&first, &last) = (pts.first()?, pts.last()?);
        if gap > limit || dot(vsub(corner.spot, first), at.m).abs() > SAME {
            continue;
        }
        let outline = [first, corner.spot, last].map(|p| vsub(p, vscale(at.m, deep)));
        sharp = boolean(&sharp, &walls::prism(&outline, at.m, deep)?, BoolOp::Union).ok()??;
        (count, widest) = (count + 1, widest.max(gap));
    }
    if count == 0 {
        return None;
    }
    let _span = solidcraft_profile::span("weld", "fillet_over_rounds");
    let mut bodies: Vec<Body> = parts.iter().map(|&(_, body)| body.clone()).collect();
    bodies[plate] = sharp;
    let mut asked = s.clone();
    if !asked.picks.get_mut("line")?.iter_mut().all(|pick| found_again(pick, parts, [plate; 2], &bodies)) {
        return None;
    }
    let now: Vec<(&str, &Body)> = parts.iter().zip(&bodies).map(|(&(name, _), body)| (name, body)).collect();
    let _asking = Asking::start(&now);
    let (mut built, _) = build_touching(&asked, &now, None, curved).ok()?;
    let sizes = Sizes { t: thickness.unwrap_or(f64::INFINITY), a: fillet_throat(s), ..Sizes::default() };
    if let Some(band) = s.tolerance(Joint::Fillet, Deviation::Gap, sizes, super::level(s))
        && widest > band.silent + GAP_SLACK
    {
        built.notices.push(WeldNotice::Curved(format!(
            "At {count} rounded corner(s) the plate stands up to {widest:.2} mm off the walls, past the {:.2} mm of {}: the weld runs on over the gap at the size asked.",
            band.silent, band.source
        )));
    }
    Some((built, count))
}

/// Tells how many corners of a plate in a duct the beads `built` of the fillet `s`, its walls picked one by one, leave
/// bare between two of them: rounded too wide or cut off, the plate lets the weld stop there and start again on the
/// next wall (B33-7). All around has its own words for it ([`EACH_WALL`]).
pub(super) fn corners_told(s: &WeldSettings, parts: &[(&str, &Body)], built: &mut BuiltWeld) {
    let Some((_, corners)) = open_corners(s, parts) else { return };
    let bare = corners.iter().filter(|corner| built.bodies.iter().all(|bead| distance_within(bead, corner.spot, TOUCH) > TOUCH)).count();
    if bare == 0 {
        return;
    }
    let told = WeldNotice::Curved(format!(
        "{bare} rounded or cut-off corner(s) of the plate between the walls picked stay bare: the weld stops there and starts again on the next wall."
    ));
    if !built.notices.contains(&told) {
        built.notices.push(told);
    }
}

/// The beads on the sides `s` asks for, each round the joint: `arrow` on the face picked, `other` on the
/// far one. `None` where the one picked does not build.
fn sides(
    s: &WeldSettings,
    arrow: impl FnOnce() -> Option<Result<BuiltWeld>>,
    other: impl FnOnce() -> Option<Result<BuiltWeld>>,
) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    let other = || other().unwrap_or(Err(WeldBuildRefusal::Picks(NO_FAR_CORNER)));
    if s.side == "other" && !s.both_sides {
        return Some(other().map(|built| (built, None)));
    }
    let mut built = arrow()?.ok()?;
    if s.both_sides {
        other_side_added(&mut built, other(), false);
    }
    Some(Ok((built, None)))
}

/// Whether all around goes round such a part, for the Weld panel: `s` with All around on.
pub(super) fn goes_round(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    match read(s, parts) {
        Some(Through::Opening(corners)) => level(s, parts, &corners).is_some(),
        Some(Through::Baffle(..) | Through::Skirts(..)) => true,
        None => false,
    }
}

/// Why such a fillet has no other side, as [`super::no_other_side`] tells it: `Some(None)` where it has
/// one, `None` for any other weld.
pub(super) fn no_other_side(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Option<&'static str>> {
    match read(&WeldSettings { both_sides: true, ..s.clone() }, parts)? {
        Through::Baffle(at) => Some(behind(&at, parts).is_none().then_some(NO_FAR_CORNER)),
        Through::Skirts(..) => Some(Some(NO_FAR_CORNER)),
        Through::Opening(corners) => {
            let level = level(s, parts, &corners)?;
            if s.all_around || corners.len() > 1 {
                return Some(corners.iter().any(|corner| behind(corner, parts).is_none()).then_some(NO_FAR_CORNER));
            }
            (!level.hollow).then_some(None)
        }
    }
}

/// The part and the opening the picks of `s` name. `None` for one side alone laid on the side picked:
/// that bead has no corners to wrap.
fn read(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Through> {
    if s.weld_type != "fillet" || s.stretch.is_some() {
        return None;
    }
    let line = picked(s, "line", parts).ok()?;
    let joints = fillet_joints(&line, parts).0;
    if !(s.all_around || s.both_sides || s.side == "other" || joints.len() > 1) {
        return None;
    }
    let corners: Vec<Corner> = joints.iter().map(|joint| corner(joint, parts)).collect::<Option<_>>()?;
    let first = corners.first()?;
    if corners.iter().any(|c| c.side.0 != first.side.0 || c.face != first.face) {
        return None;
    }
    // (a sheet standing on the face beside its tab has this face only: round it)
    let stands = corners.iter().any(|c| c.stands);
    if stands && (!s.all_around || s.both_sides || s.side == "other") {
        return None;
    }
    let around = parts[first.face.0].1;
    if room(first, around).is_some() {
        return Some(Through::Opening(corners));
    }
    if !s.all_around || stands || within(&rim(around, first.face.1, first.root)?, first) {
        return None;
    }
    if walls_round(s, parts, first).is_some() {
        return Some(Through::Baffle(*first));
    }
    skirts(s, parts, first, &line).map(|(asked, apart)| Through::Skirts(Box::new(asked), apart))
}

/// The corner at `joint`, where the flat side of one part goes on through the flat face of the other.
fn corner(joint: &FilletPick, parts: &[(&str, &Body)]) -> Option<Corner> {
    let (pair, on) = joint_faces(joint, parts)?;
    [0, 1].into_iter().find_map(|i| {
        let ((part, side, _), (under, face, m)) = (on[i], on[1 - i]);
        let body = parts[part].1;
        if part == under || body.planar_face(side).is_none() || parts[under].1.planar_face(face).is_none() {
            return None;
        }
        let (_, n) = on_face(body, side, pair[i], TOUCH)?;
        let up = vunit(vsub(m, vscale(n, dot(m, n))))?;
        let out = vunit(vsub(n, vscale(m, dot(m, n))))?;
        let high = dot(vsub(pair[i], pair[1 - i]), m);
        let root = vsub(pair[i], vscale(up, high / dot(up, m)));
        let on_side = |root: P3, by: f64| on_face(body, side, vadd(root, vscale(up, by)), GAP_SLACK).map(|(p, _)| p);
        let stands = on_side(root, -PAST).is_none();
        let root = if stands { at_the_tab(body, side, root, m, out)? } else { root };
        on_side(root, -PAST)?;
        let above = on_side(root, PAST)?;
        let above = if high > TOUCH && !stands { pair[i] } else { above };
        Some(Corner { side: (part, side), face: (under, face), root, above, m, up, out, first: i == 0, stands })
    })
}

/// The middle of the stretch in which flat side `side` of `body` goes through the face it stands on at `root`,
/// whose normal is `m`; `out` from the side along that face. `None` where it goes through nowhere.
/// shortcut: one tab; upgrade when a sheet with several tabs is to be welded all around.
fn at_the_tab(body: &Body, side: usize, root: P3, m: P3, out: P3) -> Option<P3> {
    let along = cross(m, out);
    let edges = body.edge_faces_and_points();
    let own = edges.iter().filter(|(fs, _)| fs.contains(&(side as u32))).flat_map(|(_, pts)| pts);
    let past = own.map(|&p| vsub(arr(p), root)).filter(|off| dot(*off, m) < -PAST).map(|off| dot(off, along));
    let (lo, hi) = past.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| (lo.min(t), hi.max(t)));
    (lo < hi).then(|| vadd(root, vscale(along, 0.5 * (lo + hi))))
}

/// The edges of the loop of face `face` of `body` nearest `root`, end to end: the other face each lies on
/// and its points. `None` where none is within reach, or they do not close.
fn rim(body: &Body, face: usize, root: P3) -> Option<Vec<(usize, Vec<P3>)>> {
    let mut left: Vec<(usize, Vec<P3>)> = body
        .edge_faces_and_points()
        .iter()
        .filter(|(fs, pts)| fs.len() == 2 && pts.len() >= 2 && fs.contains(&(face as u32)))
        .filter_map(|(fs, pts)| Some((fs.iter().map(|&f| f as usize).find(|&f| f != face)?, pts.iter().map(|&p| arr(p)).collect())))
        .collect();
    let off = |pts: &[P3]| pts.windows(2).map(|w| to_segment(root, [w[0], w[1]])).fold(f64::INFINITY, f64::min);
    let (start, near) = left.iter().map(|(_, pts)| off(pts)).enumerate().min_by(|a, b| a.1.total_cmp(&b.1))?;
    if near > DEFAULT_REACH_MM {
        return None;
    }
    let meet = |p: P3, q: P3| to_segment(p, [q; 2]) < SAME;
    let mut walk = vec![left.swap_remove(start)];
    loop {
        let (from, end) = (*walk.first()?.1.first()?, *walk.last()?.1.last()?);
        if meet(from, end) {
            return Some(walk);
        }
        let next = left.iter().position(|(_, pts)| [pts.first(), pts.last()].into_iter().flatten().any(|&p| meet(p, end)))?;
        let (wall, mut pts) = left.swap_remove(next);
        if !pts.first().is_some_and(|&p| meet(p, end)) {
            pts.reverse();
        }
        walk.push((wall, pts));
    }
}

/// The points of `rim`, each once, in the plane of the face: out from the side of `at` and along it.
fn outline(rim: &[(usize, Vec<P3>)], at: &Corner) -> Vec<[f64; 2]> {
    let along = cross(at.m, at.out);
    rim.iter().flat_map(|(_, pts)| &pts[..pts.len() - 1]).map(|&p| vsub(p, at.root)).map(|off| [dot(off, at.out), dot(off, along)]).collect()
}

/// Whether the part with the side of `at` lies within `rim`, however open that is at a side. Else the rim is the
/// outline of a plate between the part's walls.
fn within(rim: &[(usize, Vec<P3>)], at: &Corner) -> bool {
    let points = outline(rim, at);
    let ahead = points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .filter(|(p, q)| (p[1] > 0.0) != (q[1] > 0.0) && p[0] + (q[0] - p[0]) * p[1] / (p[1] - q[1]) > -PAST);
    ahead.count() % 2 == 1
}

/// How thick the part `around` that of `at`, with the opening or a baffle, is under its face beside the side of `at`.
/// `None` where the face does not go on there.
fn depth(around: &Body, at: &Corner) -> Option<f64> {
    let beside = vadd(at.root, vscale(at.out, rim_off(around, at)? + OFF_JOINT));
    let hits = around.face_hits_by_ray(vadd(beside, vscale(at.m, OFF_JOINT)), vscale(at.m, -1.0)).ok()?;
    let [top, under, ..] = &hits[..] else { return None };
    ((top.distance - OFF_JOINT).abs() <= GAP_SLACK).then_some(under.distance - top.distance)
}

/// How far from the side of `at` the face of the part `around` it begins: past a chamfer at the opening's edge, which
/// is nearer.
fn rim_off(around: &Body, at: &Corner) -> Option<f64> {
    around.closest_to_point(&[at.face.1], &[], at.root).ok().flatten().map(|on| on.distance)
}

/// The opening the part with the side of `at` goes into: the room the part `around` it leaves round it, from its face
/// down ([`open_room`]). `None` where its metal does not close it all round.
fn room(at: &Corner, around: &Body) -> Option<Body> {
    let deep = depth(around, at)?;
    let under = |by: f64| vsub(at.root, vscale(at.m, by));
    // (a point of the part that goes in, a little in from its side and down from the face)
    let inside = vsub(under(PAST.min(0.5 * deep)), vscale(at.out, PAST));
    // (looked for as far as the part around reaches)
    open_room(around, at.m, under(deep), deep, inside, f64::INFINITY).ok().flatten()
}

/// The corner of the same side at the far face of the part with the opening, or of a baffle. `None` where
/// the side ends before that.
fn behind(at: &Corner, parts: &[(&str, &Body)]) -> Option<Corner> {
    let (body, holed) = (parts[at.side.0].1, parts[at.face.0].1);
    let deep = depth(holed, at)?;
    let root = vsub(at.root, vscale(at.up, deep / dot(at.up, at.m)));
    let on_side = |by: f64| on_face(body, at.side.1, vadd(root, vscale(at.up, by)), GAP_SLACK).map(|(p, _)| p);
    on_side(PAST)?;
    let above = on_side(-PAST)?;
    let beside = vadd(root, vscale(at.out, distance(holed, root) + OFF_JOINT));
    let face = holed.face_within(beside.into(), GAP_SLACK).ok().flatten()?;
    let (_, m) = on_face(holed, face, beside, GAP_SLACK)?;
    let turned = Corner { face: (at.face.0, face), root, above, m: vscale(at.m, -1.0), up: vscale(at.up, -1.0), ..*at };
    (holed.planar_face(face).is_some() && dot(m, at.m) < -1.0 + 1e-9).then_some(turned)
}

/// The parts with the opening filled and the part in it cut off level with its face, the fillet `s`
/// picked on them at `corners`. `None` where a side of the part stands further off the opening's edge than
/// a fillet may bridge.
fn level(s: &WeldSettings, parts: &[(&str, &Body)], corners: &[Corner]) -> Option<Level> {
    let at = corners.first()?;
    let ((part, _), (under, _)) = (at.side, at.face);
    let holed = parts[under].1;
    let plane = Plane { origin: at.root.into(), x: at.out.into(), y: cross(at.m, at.out).into() };
    let above = half_space(parts[part].1, &plane, true).ok()?.0?;
    let edges = open_foot::level_edges(&above, at.m, at.root);
    let off = |pts: &[P3]| pts.windows(2).map(|w| to_segment(at.root, [w[0], w[1]])).fold(f64::INFINITY, f64::min);
    let start = (0..edges.len()).find(|&k| off(&edges[k].4) <= GAP_SLACK)?;
    let round = walls::ring(&edges, start);
    let hollow = edges.iter().filter(|e| e.0 == edges[start].0).count() > round.len();

    // the gap at every side of the part, not at its corners
    let samples: Vec<Vec3> = round
        .iter()
        .flat_map(|&k| {
            let pts = &edges[k].4;
            [0.25, 0.5, 0.75].map(|t| match pts[..] {
                [a, b] => Vec3::from(vadd(a, vscale(vsub(b, a), t))),
                _ => Vec3::from(pts[(t * (pts.len() - 1) as f64) as usize]),
            })
        })
        .collect();
    let gaps = distances(holed, &samples);
    let (least, most) = gaps.iter().fold((f64::INFINITY, 0.0_f64), |(least, most), &gap| (least.min(gap), most.max(gap)));
    let mut asked = s.clone();
    let mut told = None;
    if most > TOUCH {
        let thickness = [part, under].into_iter().filter_map(|i| plate_thickness(parts[i].1)).reduce(f64::min);
        if at.stands {
            // (over the play beside a tab the bead runs on as over any slit beside its joint, [`super::slits`])
            let sizes = Sizes { t: thickness?, a: fillet_throat(s), ..Sizes::default() };
            if most > s.tolerance(Joint::Fillet, Deviation::Gap, sizes, super::level(s))?.silent + GAP_SLACK {
                return None;
            }
        } else {
            if most > max_gap(s, thickness)?.mm + GAP_SLACK {
                return None;
            }
            told = carried::grown(&mut asked, [least, most], thickness.unwrap_or(f64::INFINITY), fillet_leg(s)?);
        }
    }

    let filled = boolean(holed, &room(at, holed)?, BoolOp::Union).ok()??;

    let mut sides: Vec<WeldPick> = Vec::new();
    for corner in corners {
        let index = above.face_within(corner.above.into(), TOUCH).ok().flatten()?;
        if !sides.iter().any(|pick| pick.index == Some(index)) {
            sides.push(face_pick(parts[part].0, index, corner.above));
        }
    }
    let on = vadd(at.root, vscale(at.out, most.max(rim_off(holed, at)?) + OFF_JOINT));
    let floor = face_pick(parts[under].0, filled.face_within(on.into(), GAP_SLACK).ok().flatten()?, on);
    // (z1 stays on the part picked first)
    sides.insert(usize::from(at.first), floor);
    asked.picks.insert("line".to_owned(), sides);
    let mut bodies: Vec<Body> = parts.iter().map(|&(_, body)| body.clone()).collect();
    (bodies[part], bodies[under]) = (above, filled);
    started(&mut asked, parts, [part, under], &bodies);
    Some(Level { asked, bodies, told, pair: [under, part], hollow })
}

/// The start of the weld's lengths found again on the parts changed; one on an edge that is gone is left
/// to be chosen afresh.
fn started(asked: &mut WeldSettings, parts: &[(&str, &Body)], changed: [usize; 2], bodies: &[Body]) {
    let Some(start) = asked.picks.get_mut("start") else { return };
    start.retain_mut(|pick| found_again(pick, parts, changed, bodies));
    if start.is_empty() {
        asked.picks.remove("start");
    }
}

/// Finds `pick` again on the parts changed; whether it is still there.
fn found_again(pick: &mut WeldPick, parts: &[(&str, &Body)], changed: [usize; 2], bodies: &[Body]) -> bool {
    let Some(part) = changed.into_iter().find(|&i| pick.point.is_none() && pick.body.as_deref() == Some(parts[i].0)) else { return true };
    let index = match (pick.edge, pick.face) {
        (Some(q), _) => bodies[part].nearest_edge(q.into(), GAP_SLACK).ok().flatten().map(|(edge, _)| edge),
        (None, Some(q)) => bodies[part].face_within(q.into(), GAP_SLACK).ok().flatten(),
        (None, None) => None,
    };
    (pick.index, pick.name, pick.from_edges) = (index, None, None);
    index.is_some()
}

pub(super) fn face_pick(body: &str, index: usize, at: P3) -> WeldPick {
    WeldPick { point: None, edge: None, face: Some(at), body: Some(body.to_owned()), index: Some(index), name: None, from_edges: None, source: None }
}

/// The fillet `s` on the arrow side picked on every wall round the face of the plate at `at`, and how many
/// sides of that plate have none. Such a side is taken only as a corner cut off between two walls that turn
/// (a drain hole); a shelf, or a web between two flanges, is no baffle: `None`.
fn walls_round(s: &WeldSettings, parts: &[(&str, &Body)], at: &Corner) -> Option<(WeldSettings, usize)> {
    let (plate, face) = at.face;
    let rim = rim(parts[plate].1, face, at.root)?;
    // the wall beside an edge: its part and face, a point of it, the way out from it over the plate
    let wall = |pts: &[P3]| -> Option<((usize, usize), P3, P3)> {
        let mid = match *pts {
            [a, b] => vscale(vadd(a, b), 0.5),
            _ => pts[pts.len() / 2],
        };
        let up = vadd(mid, vscale(at.m, PAST));
        let (part, wall, n) = face_at(parts, up).filter(|on| on.0 != plate)?;
        let out = vunit(vsub(n, vscale(at.m, dot(n, at.m))))?;
        on_face(parts[plate].1, face, vadd(mid, vscale(out, OFF_JOINT)), GAP_SLACK)?;
        Some(((part, wall), up, out))
    };
    let around: Vec<_> = rim.iter().map(|(_, pts)| wall(pts)).collect();
    let count = around.len();
    // (the way out from the next wall on from side `k`, `step` sides at a time)
    let next = |k: usize, step: usize| (1..count).find_map(|i| around[(k + i * step) % count]).map(|(_, _, out)| out);
    let cut = |k: usize| next(k, 1).zip(next(k, count - 1)).is_some_and(|(a, b)| dot(a, b).abs() < 0.9);
    let bare = around.iter().filter(|wall| wall.is_none()).count();
    if count - bare < 3 || (0..count).any(|k| around[k].is_none() && !cut(k)) {
        return None;
    }
    let mut sides = vec![face_pick(parts[at.side.0].0, at.side.1, at.above)];
    let mut seen = vec![at.side];
    for &(of, q, _) in around.iter().flatten() {
        if !seen.contains(&of) {
            seen.push(of);
            sides.push(face_pick(parts[of.0].0, of.1, q));
        }
    }
    let floor = face_pick(parts[plate].0, face, vadd(at.root, vscale(at.out, OFF_JOINT)));
    sides.insert(usize::from(at.first), floor);
    Some((along(s, sides), bare))
}

/// The fillet `s` along the joints `line` names, all of them picked, on the arrow side.
fn along(s: &WeldSettings, line: Vec<WeldPick>) -> WeldSettings {
    let mut asked = WeldSettings { all_around: false, both_sides: false, side: "arrow".to_owned(), ..s.clone() };
    if row_of(s, 0.0, false).is_none() {
        (asked.ends, asked.last_end) = ("square".into(), None);
    }
    asked.picks.insert("line".to_owned(), line);
    asked
}

/// The fillet `s` at `at`, `line` its picks, along the ends of all walls of the part with the face of `at` that
/// stand round the other part: a folded lid slid over a box ends in a face for each skirt, all in one plane
/// (B1-18). Also how many of them are left out, further off than a fillet bridges. `None` where they do not
/// stand on three sides of it.
fn skirts(s: &WeldSettings, parts: &[(&str, &Body)], at: &Corner, line: &[Picked]) -> Option<(WeldSettings, usize)> {
    let (inner, (lid, end)) = (parts[at.side.0].1, at.face);
    let body = parts[lid].1;
    let flat = |face: usize| body.face_plane_normal(face).ok().flatten().map(|n| n.value);
    let edges = body.edge_faces_and_points();
    let mut found: Vec<(usize, usize, P3, usize, P3)> = Vec::new();
    for (e, (fs, pts)) in edges.iter().enumerate() {
        let (&[f, g], &[a, b]) = (&fs[..], &pts[..]) else { continue };
        let mid = vscale(vadd(arr(a), arr(b)), 0.5);
        if dot(vsub(mid, at.root), at.m).abs() > TOUCH || distance_within(inner, mid, DEFAULT_REACH_MM) > DEFAULT_REACH_MM {
            continue;
        }
        let ends = |f: u32| f as usize != end && flat(f as usize).is_some_and(|n| dot(n, at.m) > 1.0 - 1e-9);
        let (face, side) = match (ends(f), ends(g)) {
            (true, false) => (f as usize, g as usize),
            (false, true) => (g as usize, f as usize),
            _ => continue,
        };
        // (the wall's side that looks at the part, not its outside nor its own ends)
        let Some((_, wall)) = nearest_face_of(inner, mid) else { continue };
        let out = on_face(inner, wall, mid, DEFAULT_REACH_MM).and_then(|(_, n)| vunit(vsub(n, vscale(at.m, dot(n, at.m)))));
        if let Some(out) = out
            && flat(side).is_some_and(|n| dot(n, out) < -0.9)
            && !found.iter().any(|other| other.0 == face)
        {
            found.push((face, e, mid, wall, out));
        }
    }
    let mut ways = vec![at.out];
    for (.., out) in &found {
        if !ways.iter().any(|way| dot(*way, *out) > 0.9) {
            ways.push(*out);
        }
    }
    if ways.len() < 3 {
        return None;
    }
    // (one wall too far off would have the builder refuse them all)
    let thickness = [at.side.0, lid].into_iter().filter_map(|i| plate_thickness(parts[i].1)).reduce(f64::min);
    let widest = max_gap(s, thickness)?.mm + GAP_SLACK;
    let stood = found.len();
    found.retain(|&(_, _, mid, ..)| distance(inner, mid) <= widest);
    let apart = stood - found.len();
    let picked_edges = line.iter().all(|p| p.edge);
    let mut picks = s.picks.get("line").cloned().unwrap_or_default();
    for (face, e, mid, wall, out) in found {
        if picked_edges {
            picks.push(WeldPick { edge: Some(mid), face: None, ..face_pick(parts[lid].0, e, mid) });
            continue;
        }
        let on_wall = vadd(mid, vscale(at.m, OFF_JOINT));
        let (_, side) = nearest_face_of(inner, on_wall).filter(|(_, side)| *side == wall)?;
        let pair = [face_pick(parts[at.side.0].0, side, on_wall), face_pick(parts[lid].0, face, vadd(mid, vscale(out, TOUCH)))];
        let [first, second] = pair;
        picks.extend(if at.first { [first, second] } else { [second, first] });
    }
    Some((along(s, picks), apart))
}
