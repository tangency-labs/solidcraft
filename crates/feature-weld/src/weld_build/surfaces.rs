//! A fillet, or tacks, on surface bodies (guide FO55, Q21): a surface has no thickness, and every builder reads the parts as
//! solids. So each surface of the joint is read as a thin solid that lies wholly behind it, seen from the bead: the
//! bead then lies on the surface itself, and the parts stay as they are.
//!
//! On a surface that stands on another part the bead lies inside the angle, the narrower side where it leans; on one
//! that stands square, the side of the part under it that was clicked. The other side is its flip.
//!
//! In a bend of one surface body the bead lies in its inside corner, and there is no other side. Where a surface passes
//! through another part the two faces clicked say in which of the corners it lies (w916). Two faces of one surface body that
//! have no bend of their own, one of three on an edge or one standing on the other, are read as two surfaces ([`Apart`]).

use std::cell::RefCell;

use cad_geom::sheet_side;
use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, BoolOp};

use super::{
    BuiltWeld, OFF_JOINT, PICK_SNAP, Picked, Result, TOUCH, WeldBuildRefusal, WeldNotice, WeldTask, arr, beside, build_with, on_face,
    other_side_added, picked_as_saved, tacks_not_around, to_segment,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::FilletNotice;

/// How thick (mm) the solid read for a surface is. No bead shows it, and what the builders tell of it is left out
/// ([`of_thickness`]): it only keeps clear of what else stands behind the surface.
const BEHIND_MM: f64 = 1.0;
/// The same under tacks: thicker than a tack is high ([`RADIUS`](crate::weld_tack::RADIUS)), so that the solid's back is
/// clear of the tack.
const BEHIND_TACK_MM: f64 = crate::weld_tack::RADIUS + BEHIND_MM;
/// From how much lean (the sine of the angle) a surface leans over one side of the part it stands on.
const LEANS: f64 = 1e-6;
/// From how steep on (the sine of the angle; 30 degrees, more than the steps a curved edge is read in turn) an edge runs through a face,
/// not along it.
const CROSSES: f64 = 0.5;
/// How far (mm) from a bend it is looked at which way its faces go: clear of [`TOUCH`], and little beside any face.
const BESIDE_BEND_MM: f64 = 2.0 * TOUCH;
/// How many solids read for surfaces are kept: a preview builds its weld again at every change.
const KEPT: usize = 16;

pub(super) const ONE_CORNER: &str =
    "the two surfaces meet at their edges here, with one corner between them: there is no other side to weld. Choose Arrow side";
const NO_AROUND: WeldBuildRefusal =
    WeldBuildRefusal::Picks("a surface has no thickness, so there are no ends to weld round: choose Both sides instead of All around");
const TWO_WAYS: WeldBuildRefusal = WeldBuildRefusal::Picks("the joints picked lie on both sides of one surface: weld each of them on its own");

/// Where an edge of one part runs along a face of another, one of the two a surface body.
struct Joint {
    /// The part whose edge it is, that edge, a point on it, and the way its face looks there.
    stand: usize,
    edge: usize,
    foot: [f64; 3],
    across: [f64; 3],
    /// The part under it, its face there, and the way that looks, to the standing part.
    base: usize,
    base_face: usize,
    up: [f64; 3],
    /// Whether that way is the face's own (a surface may look the other way).
    base_front: bool,
    /// Whether the part under it runs on before the standing face, and behind it.
    runs: [bool; 2],
    /// Whether the arrow side is before the standing face.
    front: bool,
    /// Whether the edge closes on itself (a tube's foot): it has no ends.
    closed: bool,
}

/// The parts of a fillet with its surfaces read as solids behind the bead of one side.
struct Solids {
    asked: WeldSettings,
    made: Vec<(usize, Body)>,
}

impl Solids {
    fn parts<'a>(&'a self, parts: &[(&'a str, &'a Body)]) -> Vec<(&'a str, &'a Body)> {
        let made = |i: usize| self.made.iter().find(|(k, _)| *k == i).map(|(_, one)| one);
        parts.iter().enumerate().map(|(i, &(name, body))| (name, made(i).unwrap_or(body))).collect()
    }
}

/// The fillet or tacks `s` where one of its parts is a surface body; `None` where none is, or its picks name no joint of one:
/// it is built, or refused, as before.
pub(super) fn fillet(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    task: Option<&WeldTask>,
    curved: bool,
) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    // (tacks asked for all around where there is nothing to go round lie along the joint, and that is told, as on solids)
    if s.weld_type == "tack" && s.all_around && no_ends(s, parts) {
        let (mut built, start) = match fillet(&WeldSettings { all_around: false, ..s.clone() }, parts, task, curved)? {
            Ok(built) => built,
            Err(why) => return Some(Err(why)),
        };
        built.notices.push(tacks_not_around());
        return Some(Ok((built, start)));
    }
    if let Some(joints) = joints(s, parts) {
        return Some(laid(s, parts, &joints, task, curved));
    }
    if let Some(bend) = bend(s, parts) {
        if s.side == "other" || s.both_sides || (s.all_around && !bend.closed) {
            return Some(Err(WeldBuildRefusal::Picks(ONE_CORNER)));
        }
        if apart(s, parts).is_none() {
            return Some(bend.solids(s, parts).and_then(|solids| on_solids(solids, parts, task, curved)));
        }
    }
    if let Some(two) = apart(s, parts) {
        let laid = two.with(parts, |s, parts| fillet(s, parts, task, curved))?;
        return Some(laid.map(|(built, start)| (built, start.map(|pick| two.back(pick, parts)))));
    }
    let corners = corners(s, parts)?;
    if s.all_around {
        return Some(Err(NO_AROUND));
    }
    let mut all: Option<(BuiltWeld, Option<WeldPick>)> = None;
    for Corner { asked, parts, crossing } in &corners {
        let (more, start) = match on_sides(asked, |s, far| on_solids(crossing.solids(s, parts, far)?, parts, task, curved)) {
            Ok(laid) => laid,
            Err(why) => return Some(Err(why)),
        };
        match &mut all {
            Some((built, _)) => add(built, more),
            None => all = Some((more, start)),
        }
    }
    all.map(Ok)
}

/// `more` beside `built`: each thing told once, and the weld as long as both.
pub(super) fn add(built: &mut BuiltWeld, more: BuiltWeld) {
    built.bodies.extend(more.bodies);
    for notice in more.notices {
        let had = built.notices.iter().position(|own| matches!((own, &notice), (WeldNotice::PathLength { .. }, WeldNotice::PathLength { .. })));
        if let (WeldNotice::PathLength { length }, Some(WeldNotice::PathLength { length: all })) =
            (&notice, had.and_then(|at| built.notices.get_mut(at)))
        {
            *all += *length;
        } else if !built.notices.contains(&notice) {
            built.notices.push(notice);
        }
    }
}

/// Why a butt or edge weld picked on a surface body is refused: it is as deep as the parts are thick.
pub(super) fn no_thickness(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldBuildRefusal> {
    let surface = |p: &WeldPick| parts.iter().any(|(name, body)| p.body.as_deref() == Some(*name) && body.is_surface());
    (matches!(s.weld_type.as_str(), "butt" | "edge") && s.path.is_none() && s.picks.values().flatten().any(surface)).then_some(
        WeldBuildRefusal::Picks(
            "a surface has no thickness, and this weld is as deep as the parts are thick: thicken the surface into a solid, or weld a fillet",
        ),
    )
}

/// `ask` about the fillet `s` with its surfaces read as solids, the bead on the arrow side; `None` where it has none.
pub(super) fn asked<R>(s: &WeldSettings, parts: &[(&str, &Body)], ask: impl FnOnce(&WeldSettings, &[(&str, &Body)]) -> R) -> Option<R> {
    let (parts, solids) = match (joints(s, parts), bend(s, parts)) {
        (Some(joints), _) => (parts.to_vec(), solids(s, parts, &joints, false)),
        (None, Some(bend)) if apart(s, parts).is_none() => (parts.to_vec(), bend.solids(s, parts)),
        (None, _) => {
            if let Some(two) = apart(s, parts) {
                return two.with(parts, |s, parts| asked(s, parts, ask));
            }
            // (of several corners the first answers for all)
            let first = corners(s, parts)?.into_iter().next()?;
            let solids = first.crossing.solids(&first.asked, &first.parts, false);
            (first.parts, solids)
        }
    };
    let solids = solids.ok()?;
    Some(ask(&solids.asked, &solids.parts(&parts)))
}

/// For a fillet `s` along a surface that stands on another part: why it has no other side, `None` within where it has.
pub(super) fn stands(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Option<&'static str>> {
    let Some(joints) = joints(s, parts) else {
        if bend(s, parts).is_some() {
            return Some(Some(ONE_CORNER));
        }
        return match apart(s, parts) {
            Some(two) => two.with(parts, stands),
            None => corners(s, parts).map(|_| None),
        };
    };
    let mut own = joints.iter().filter(|j| parts[j.stand].1.is_surface()).peekable();
    own.peek()?;
    Some(own.any(|j| j.runs != [true; 2]).then_some(ONE_CORNER))
}

/// Whether the fillet `s` runs along the open edge of a surface: all around it there are no ends to weld.
pub(super) fn no_ends(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    match joints(s, parts) {
        Some(all) => all.iter().any(|j| parts[j.stand].1.is_surface() && !j.closed),
        None => match (bend(s, parts), apart(s, parts)) {
            (Some(bend), _) => !bend.closed,
            (None, Some(two)) => two.with(parts, no_ends),
            (None, None) => corners(s, parts).is_some(),
        },
    }
}

fn laid(s: &WeldSettings, parts: &[(&str, &Body)], joints: &[Joint], task: Option<&WeldTask>, curved: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let standing = joints.iter().any(|j| parts[j.stand].1.is_surface());
    let one = |s: &WeldSettings, far: bool| on_solids(solids(s, parts, joints, far)?, parts, task, curved);
    // (a solid standing on a surface has its own sides, ends and foot)
    if !standing {
        return one(s, false);
    }
    if s.all_around && joints.iter().any(|j| !j.closed) {
        return Err(NO_AROUND);
    }
    on_sides(s, one)
}

/// The fillet asked of `solids`, told of the surfaces themselves.
fn on_solids(mut solids: Solids, parts: &[(&str, &Body)], task: Option<&WeldTask>, curved: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    // (a surface has no inside to fuse into)
    let deep = solids.asked.size.remove("s").is_some();
    let (mut built, start) = build_with(&solids.asked, &solids.parts(parts), task, curved)?;
    built.notices.retain(|n| !of_thickness(n));
    if deep {
        built.notices.push(WeldNotice::PenetrationNotDrawn);
    }
    let back = |pick: WeldPick| {
        let on = solids.made.iter().map(|(i, _)| *i).find(|&i| pick.body.as_deref() == Some(parts[i].0));
        on.map_or(pick.clone(), |i| beside::back(pick, parts, &[i]))
    };
    Ok((built, start.map(back)))
}

/// The side or sides `s` asks for, each laid by `one`: on the arrow side of the surfaces read for it, or on the far one.
fn on_sides(s: &WeldSettings, one: impl Fn(&WeldSettings, bool) -> Result<(BuiltWeld, Option<WeldPick>)>) -> Result<(BuiltWeld, Option<WeldPick>)> {
    if !s.both_sides {
        let far = s.side == "other";
        return one(&WeldSettings { side: "arrow".to_owned(), ..s.clone() }, far);
    }
    let (near, far) = sides(s);
    let (mut built, start) = one(&near, false)?;
    let behind = if matches!(far.weld_type.as_str(), "fillet" | "tack") {
        one(&far, true).map(|(far, _)| far)
    } else {
        Err(WeldBuildRefusal::NotBuiltYet("another type of weld on the other side of a surface: only a fillet or tacks lie on it"))
    };
    other_side_added(&mut built, behind, false);
    Ok((built, start))
}

/// A fillet on both sides as two of one side, each on the arrow side of the surface read for it.
fn sides(s: &WeldSettings) -> (WeldSettings, WeldSettings) {
    if let Some((near, far)) = s.sides_apart() {
        return (near, WeldSettings { side: "arrow".to_owned(), ..far });
    }
    let one = |other: bool| {
        let mut one = WeldSettings { both_sides: false, side: "arrow".to_owned(), staggered: other && s.staggered, ..s.clone() };
        one.sections.retain(|e| e.other_side == other);
        for section in &mut one.sections {
            section.other_side = false;
        }
        // (its lengths half a pitch on where staggered: `row_of`)
        one.far_welded |= other;
        one
    };
    (one(false), one(true))
}

/// Whether `n` measures how thick a part is: that of a solid read for a surface says nothing.
fn of_thickness(n: &WeldNotice) -> bool {
    matches!(n, WeldNotice::LargerThanParts { .. } | WeldNotice::Fillet(FilletNotice::LegUnderMinimum { .. } | FilletNotice::LegPastEdge { .. }))
}

/// The parts with each surface of `joints` a solid behind the bead, on the `far` side of the standing ones or the
/// arrow side.
fn solids(s: &WeldSettings, parts: &[(&str, &Body)], joints: &[Joint], far: bool) -> Result<Solids> {
    // (a surface, and whether its solid lies behind its face)
    let mut ways: Vec<(usize, bool)> = Vec::new();
    let mut way = |part: usize, behind: bool| -> Result<()> {
        if !parts[part].1.is_surface() {
            return Ok(());
        }
        match ways.iter().find(|(i, _)| *i == part) {
            Some((_, same)) if *same != behind => Err(TWO_WAYS),
            Some(_) => Ok(()),
            None => {
                ways.push((part, behind));
                Ok(())
            }
        }
    };
    for j in joints {
        if parts[j.stand].1.is_surface() && !j.runs[usize::from(j.front == far)] {
            return Err(WeldBuildRefusal::Picks(ONE_CORNER));
        }
        way(j.base, j.base_front)?;
        way(j.stand, j.front != far)?;
    }
    let mut made: Vec<(usize, Body)> = Vec::new();
    for (i, behind) in &ways {
        made.push((*i, thickened(parts[*i].1, *behind, thickness(s))?));
    }
    // a surface leaning away from the bead: its solid would stand in the part under it
    for j in joints.iter().filter(|j| parts[j.stand].1.is_surface()) {
        let bead_way = if j.front == far { j.across.map(|v| -v) } else { j.across };
        if sheet_side::lean(bead_way.into(), j.up.into()) <= LEANS {
            continue;
        }
        let under = made.iter().find(|(i, _)| *i == j.base).map_or(parts[j.base].1, |(_, one)| one).clone();
        if let Some((_, one)) = made.iter_mut().find(|(i, _)| *i == j.stand)
            && let Ok(Some(clear)) = cut_by(one, &under)
        {
            *one = clear;
        }
    }
    let mut asked = s.clone();
    if joints.iter().all(|j| parts[j.stand].1.is_surface()) {
        // (the edges themselves: a face clicked beyond the surface names the corner behind it)
        let edge = |j: &Joint| edge_pick(parts[j.stand].0, j.foot, j.edge);
        let corner = if let [one] = joints { corner_picks(one, s, parts, far) } else { None };
        asked.picks.insert("line".to_owned(), corner.unwrap_or_else(|| joints.iter().map(edge).collect()));
    }
    Ok(placed(asked, made, &ways, parts))
}

/// The two faces of joint `j`'s corner on the `far` side or the arrow side, each picked beside its foot, in the order `s` names the
/// parts. Only where the part under it ends at that foot: the solids touch along a line there, with a corner on either side of it.
fn corner_picks(j: &Joint, s: &WeldSettings, parts: &[(&str, &Body)], far: bool) -> Option<Vec<WeldPick>> {
    let [stand, base] = [j.stand, j.base].map(|i| parts[i].1);
    let [up, across] = [Vec3::from(j.up), Vec3::from(j.across)];
    let sides = sheet_side::beside_fold(j.foot.into(), across, up, OFF_JOINT)?.map(|q| on_face(base, j.base_face, arr(q), TOUCH));
    let [Some((out, _)), None] = (if j.front == far {
        let [a, b] = sides;
        [b, a]
    } else {
        sides
    }) else {
        return None;
    };
    let [on, _] = sheet_side::beside_fold(j.foot.into(), up, across, OFF_JOINT)?;
    let own = stand.edge_faces_and_points();
    let (face, on) = own.get(j.edge)?.0.iter().find_map(|&f| Some((f as usize, on_face(stand, f as usize, arr(on), TOUCH)?.0)))?;
    let pick = |part: usize, index: usize, at: [f64; 3]| WeldPick { edge: None, face: Some(at), ..edge_pick(parts[part].0, at, index) };
    let mut picks = vec![pick(j.stand, face, on), pick(j.base, j.base_face, out)];
    if s.picks.get("line").and_then(|line| line.first()).is_some_and(|first| first.body.as_deref() == Some(parts[j.base].0)) {
        picks.reverse();
    }
    Some(picks)
}

/// The edge `index` of the part `name`, picked at `foot`.
fn edge_pick(name: &str, foot: [f64; 3], index: usize) -> WeldPick {
    WeldPick {
        point: None,
        edge: Some(foot),
        face: None,
        body: Some(name.to_owned()),
        index: Some(index),
        name: None,
        from_edges: None,
        source: None,
    }
}

/// `asked` with its picks on the surfaces moved to `made`, the solids read for them; `ways`: whether each lies behind
/// its surface.
fn placed(mut asked: WeldSettings, made: Vec<(usize, Body)>, ways: &[(usize, bool)], parts: &[(&str, &Body)]) -> Solids {
    for pick in asked.picks.values_mut().flatten() {
        let Some((i, one)) = made.iter().find(|(i, _)| pick.point.is_none() && pick.body.as_deref() == Some(parts[*i].0)) else { continue };
        let behind = ways.iter().any(|(k, behind)| k == i && *behind);
        if let Some(index) = place_on(pick, parts[*i].1, one, behind) {
            (pick.index, pick.name) = (Some(index), None);
        }
    }
    Solids { asked, made }
}

/// The picks of the fillet or the tacks `s` where one of its parts is a surface body.
fn picks_on(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<Picked>> {
    if !matches!(s.weld_type.as_str(), "fillet" | "tack") || s.path.is_some() || !parts.iter().any(|(_, body)| body.is_surface()) {
        return None;
    }
    picked_as_saved(s, "line", parts).ok()
}

/// The inside corner between faces of one surface body.
struct Bend {
    part: usize,
    /// Whether the solid read for it lies behind its faces: the bead lies before them.
    behind: bool,
    /// Whether the corner closes on itself.
    closed: bool,
    /// A place on each of its two faces, beside the first edge of it.
    beside: Option<[[f64; 3]; 2]>,
}

impl Bend {
    fn solids(&self, s: &WeldSettings, parts: &[(&str, &Body)]) -> Result<Solids> {
        let made = vec![(self.part, thickened(parts[self.part].1, self.behind, thickness(s))?)];
        Ok(placed(s.clone(), made, &[(self.part, self.behind)], parts))
    }
}

/// Two faces of one surface body as surface bodies of their own, the second under a name of its own.
struct Apart {
    part: usize,
    asked: WeldSettings,
    name: String,
    faces: [Body; 2],
}

impl Apart {
    /// `ask` about the weld on the two: its other parts stay as they are.
    fn with<R>(&self, parts: &[(&str, &Body)], ask: impl FnOnce(&WeldSettings, &[(&str, &Body)]) -> R) -> R {
        let [one, two] = &self.faces;
        let mut parts = parts.to_vec();
        parts[self.part].1 = one;
        parts.push((self.name.as_str(), two));
        ask(&self.asked, &parts)
    }

    /// A pick on one of the two, back on the body they are faces of.
    fn back(&self, mut pick: WeldPick, parts: &[(&str, &Body)]) -> WeldPick {
        if pick.body.as_deref() == Some(self.name.as_str()) {
            pick.body = Some(parts[self.part].0.to_owned());
        }
        beside::back(pick, parts, &[self.part])
    }
}

/// The two faces of one surface body that the fillet or the tacks `s` are picked by, or the two beside the one edge picked, apart;
/// `None` for every other pick, and where [`bend`] has them and the whole body can be read as a solid.
fn apart(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Apart> {
    let line = picks_on(s, parts)?;
    let part = line.first()?.part;
    let (name, body) = parts[part];
    let by_edge = matches!(&line[..], [one] if one.edge);
    let by_faces = matches!(&line[..], [one, two] if !one.edge && !two.edge && two.part == part && one.index != two.index);
    if !body.is_surface() || !(by_edge || by_faces) {
        return None;
    }
    let bend = bend(s, parts);
    if bend.as_ref().is_some_and(|bend| bend.solids(s, parts).is_ok()) {
        return None;
    }
    let places = if let [one, two] = &line[..] { [one.at?, two.at?] } else { bend?.beside? };
    let alone = |at: [f64; 3]| solidcraft_kernel::copy_faces(body, &[at.into()]).ok();
    let faces = [alone(places[0])?, alone(places[1])?];
    let mut asked = s.clone();
    let clicked = asked.picks.get_mut("line")?;
    if by_edge {
        let edge = clicked.iter().find(|p| p.point.is_none())?.clone();
        clicked.push(edge);
    }
    let names = [name.to_owned(), format!("{name} (2)")];
    for ((pick, own), at) in clicked.iter_mut().filter(|p| p.point.is_none()).zip(&names).zip(places) {
        (pick.body, pick.index, pick.name) = (Some(own.clone()), Some(0), None);
        (pick.edge, pick.face) = (None, Some(at));
    }
    let [_, name] = names;
    Some(Apart { part, asked, name, faces })
}

/// The bend of one surface body that the picks of the fillet or the tacks `s` name, by its edge or by the faces beside it.
/// `None` for every other pick, and where the bends picked open to both sides of the surface.
fn bend(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Bend> {
    let line = picks_on(s, parts)?;
    let part = line.first()?.part;
    let body = parts[part].1;
    if !body.is_surface() || line.iter().any(|p| p.part != part) {
        return None;
    }
    let own = body.edge_faces_and_points();
    let clicked = |f: u32| line.iter().any(|p| !p.edge && p.index == f as usize);
    let mut found: Option<Bend> = None;
    for (e, (faces, points)) in own.iter().enumerate() {
        let by_edge = line.iter().any(|p| p.edge && p.index == e);
        let &[f, g] = &faces[..] else {
            if by_edge {
                return None;
            }
            continue;
        };
        if f == g || !(by_edge || (clicked(f) && clicked(g))) {
            continue;
        }
        let middle = arr(solidcraft_kernel::edge_middle(body, e).ok().flatten()?);
        let looks = |face: u32| on_face(body, face as usize, middle, PICK_SNAP).map(|(_, n)| n);
        if sheet_side::lean(looks(f)?.into(), looks(g)?.into()).abs() > beside::SAME_WAY {
            continue;
        }
        // the bead is on the side of one face the other one rises to from the bend itself: farther off it may run past
        // the first one's end and to its other side
        let behind = [(f, g), (g, f)].into_iter().find_map(|(on, up)| {
            let beside = sheet_side::beside_fold(middle.into(), looks(on)?.into(), looks(up)?.into(), BESIDE_BEND_MM)?;
            match beside.map(|q| on_face(body, up as usize, arr(q), TOUCH).is_some()) {
                [true, false] => Some(true),
                [false, true] => Some(false),
                _ => None,
            }
        })?;
        let place = |on: u32, up: u32| {
            let beside = sheet_side::beside_fold(middle.into(), looks(on)?.into(), looks(up)?.into(), BESIDE_BEND_MM)?;
            beside.map(arr).into_iter().find(|&q| on_face(body, up as usize, q, TOUCH).is_some())
        };
        let beside = place(g, f).zip(place(f, g)).map(|(one, two)| [one, two]);
        let ends = [arr(*points.first()?), arr(*points.last()?)];
        let closed = to_segment(ends[0], [ends[1]; 2]) <= TOUCH;
        match &mut found {
            Some(bend) if bend.behind != behind => return None,
            Some(bend) => bend.closed &= closed,
            None => found = Some(Bend { part, behind, closed, beside }),
        }
    }
    found
}

/// A surface that passes through another part, as the two faces clicked say: the bead lies on the side of each that
/// the other one was clicked on.
struct Crossing {
    /// The surface that is read as standing, and whether its solid lies behind it for the arrow side.
    stand: usize,
    stand_behind: bool,
    /// The part it passes through, the face clicked on it, and whether a surface's solid lies behind it.
    base: usize,
    face: usize,
    base_behind: bool,
}

fn crossing(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Crossing> {
    let line = picks_on(s, parts)?;
    let [one, two] = &line[..] else { return None };
    if one.edge || two.edge || one.part == two.part {
        return None;
    }
    let (stand, base) = if parts[one.part].1.is_surface() { (one, two) } else { (two, one) };
    // (the surface is another part of the weld's)
    if !parts[stand.part].1.is_surface() {
        return None;
    }
    let on = |p: &Picked| on_face(parts[p.part].1, p.index, p.at?, PICK_SNAP);
    let ((q, n), (r, m)) = (on(stand)?, on(base)?);
    if sheet_side::lean(n.into(), m.into()).abs() > beside::SAME_WAY {
        return None;
    }
    let [across, _] = sheet_side::reach(&[r.into()], q.into(), n.into())?;
    let [up, _] = sheet_side::reach(&[q.into()], r.into(), m.into())?;
    // (behind a solid's own face there is no corner)
    if across.abs() <= TOUCH || up.abs() <= TOUCH || (up < 0.0 && !parts[base.part].1.is_surface()) {
        return None;
    }
    Some(Crossing { stand: stand.part, stand_behind: across > 0.0, base: base.part, face: base.index, base_behind: up > 0.0 })
}

/// One corner where a surface passes through another part, with the weld of the two clicks that name it and those two parts.
struct Corner<'a> {
    asked: WeldSettings,
    parts: Vec<(&'a str, &'a Body)>,
    crossing: Crossing,
}

/// The corners the faces clicked name: the one of two clicks, or of more each that one of them has with every other: a fin
/// through two floors, a floor clicked on both sides of it. `None` where some of them have no corner with it.
fn corners<'a>(s: &WeldSettings, parts: &[(&'a str, &'a Body)]) -> Option<Vec<Corner<'a>>> {
    if let Some(crossing) = crossing(s, parts) {
        return Some(vec![Corner { asked: s.clone(), parts: parts.to_vec(), crossing }]);
    }
    // (asked of every fillet: nothing to look for without a surface among its parts, or with an edge clicked)
    if picks_on(s, parts)?.iter().any(|p| p.edge) {
        return None;
    }
    let line = s.picks.get("line").filter(|line| line.len() > 2)?;
    line.iter().enumerate().find_map(|(at, shared)| {
        let mut found: Vec<Corner<'a>> = Vec::new();
        let mut named = Vec::new();
        for (_, other) in line.iter().enumerate().filter(|(k, _)| *k != at) {
            // (the one clicked first is the standing one, in every corner alike)
            let two = if at == 0 { [shared, other] } else { [other, shared] };
            let mut asked = s.clone();
            asked.picks.insert("line".to_owned(), two.map(WeldPick::clone).to_vec());
            if !found.is_empty() {
                // (where lengths start is a place on the first one)
                asked.picks.remove("start");
            }
            let own: Vec<_> = parts.iter().filter(|(name, _)| two.iter().any(|p| p.body.as_deref() == Some(*name))).copied().collect();
            let crossing = crossing(&asked, &own)?;
            // (the same corner clicked twice, or with Both sides from its two sides, is one)
            let name = (two.map(|p| (p.body.clone(), p.index)), crossing.base_behind, s.both_sides || crossing.stand_behind);
            if !named.contains(&name) {
                named.push(name);
                found.push(Corner { asked, parts: own, crossing });
            }
        }
        Some(found)
    })
}

impl Crossing {
    /// The part passed through as a solid, and the standing surface as one cut by it: a wall on either side of it.
    fn solids(&self, s: &WeldSettings, parts: &[(&str, &Body)], far: bool) -> Result<Solids> {
        let stand_behind = self.stand_behind != far;
        let under = parts[self.base].1;
        let floor = if under.is_surface() { thickened(under, self.base_behind, thickness(s))? } else { under.clone() };
        let whole = thickened(parts[self.stand].1, stand_behind, thickness(s))?;
        let Some(wall) = cut_by(&whole, &floor)? else {
            return Err(WeldBuildRefusal::Picks("the surface lies wholly inside the other part, with no corner in the open for a bead"));
        };
        let mut ways = vec![(self.stand, stand_behind)];
        let mut made = vec![(self.stand, wall.clone())];
        if under.is_surface() {
            ways.push((self.base, self.base_behind));
            made.push((self.base, floor.clone()));
        }
        let mut solids = placed(s.clone(), made, &ways, parts);
        // the wall's foot itself: a face clicked beyond it names the corner behind it
        let line = solids.asked.picks.get("line").cloned().unwrap_or_default();
        let skin = |part: usize| line.iter().find(|p| p.body.as_deref() == Some(parts[part].0)).and_then(|p| p.index);
        let level = if under.is_surface() { skin(self.base) } else { Some(self.face) };
        if let (Some(side), Some(level)) = (skin(self.stand), level) {
            let own = wall.edge_faces_and_points();
            let of_side = own.iter().enumerate().filter(|(_, (faces, _))| faces.contains(&(side as u32)));
            let feet: Vec<WeldPick> = of_side
                .filter_map(|(e, _)| {
                    let middle = arr(solidcraft_kernel::edge_middle(&wall, e).ok().flatten()?);
                    on_face(&floor, level, middle, TOUCH)?;
                    Some(edge_pick(parts[self.stand].0, middle, e))
                })
                .collect();
            if !feet.is_empty() {
                solids.asked.picks.insert("line".to_owned(), feet);
            }
        }
        Ok(solids)
    }
}

/// The edge or face of `one`, the solid read for the surface `from`, that `pick` on that surface lies on: of its two
/// skins the one on the surface, which looks as the surface does where the solid lies `behind` it.
fn place_on(pick: &WeldPick, from: &Body, one: &Body, behind: bool) -> Option<usize> {
    if pick.edge.is_some() {
        return beside::place_on(pick, from, one);
    }
    let (q, n) = on_face(from, pick.index?, pick.face?, PICK_SNAP)?;
    let looks = if behind { n } else { n.map(|v| -v) };
    let near = one.faces_within(Vec3::from(q), TOUCH).ok()?;
    near.into_iter()
        .map(|(f, _)| f)
        .find(|&f| on_face(one, f, q, TOUCH).is_some_and(|(_, m)| sheet_side::lean(looks.into(), m.into()) > beside::SAME_WAY))
}

/// How thick (mm) the solids read for the surfaces under the weld `s` are.
fn thickness(s: &WeldSettings) -> f64 {
    if s.weld_type == "tack" { BEHIND_TACK_MM } else { BEHIND_MM }
}

/// The solid read for the surface `sheet`, `thick` on one side of it.
fn thickened(sheet: &Body, behind: bool, thick: f64) -> Result<Body> {
    type Made = (Body, f64, Body);
    thread_local!(static MADE: RefCell<Vec<Made>> = const { RefCell::new(Vec::new()) });
    let by = if behind { -thick } else { thick };
    if let Some(one) = MADE.with_borrow(|made| made.iter().find(|(from, was, _)| *was == by && from.same(sheet)).map(|(_, _, one)| one.clone())) {
        return Ok(one);
    }
    let one = solidcraft_kernel::thicken(sheet, by, false)?;
    MADE.with_borrow_mut(|made| {
        made.truncate(KEPT - 1);
        made.insert(0, (sheet.clone(), by, one.clone()));
    });
    Ok(one)
}

/// `one` less `under`, `None` where nothing is left of it. Kept, as [`thickened`]'s are: each question of the Weld panel
/// asks for the same cut again.
pub(super) fn cut_by(one: &Body, under: &Body) -> Result<Option<Body>> {
    type Cut = (Body, Body, Option<Body>);
    thread_local!(static CUT: RefCell<Vec<Cut>> = const { RefCell::new(Vec::new()) });
    let kept = |cuts: &Vec<Cut>| cuts.iter().find(|(from, by, _)| from.same(one) && by.same(under)).map(|(_, _, left)| left.clone());
    if let Some(left) = CUT.with_borrow(kept) {
        return Ok(left);
    }
    let left = solidcraft_kernel::boolean(one, under, BoolOp::Cut)?;
    CUT.with_borrow_mut(|cuts| {
        cuts.truncate(KEPT - 1);
        cuts.insert(0, (one.clone(), under.clone(), left.clone()));
    });
    Ok(left)
}

/// The joints that the picks of the fillet or the tacks `s` name, where one of them has a surface body: an edge picked, or an
/// edge of a face picked, with a face of another part under it. `None` for every other weld.
fn joints(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Vec<Joint>> {
    if !parts.iter().any(|(_, body)| body.is_surface()) {
        return None;
    }
    let line = picks_on(s, parts)?;
    let edges: Vec<(usize, usize, [f64; 3])> = line.iter().filter(|p| p.edge).filter_map(|p| Some((p.part, p.index, p.at?))).collect();
    let mut found: Vec<Joint> = edges.iter().filter_map(|&edge| joint(edge, &line, parts)).collect();
    // (of two faces picked the one with an edge on the other)
    for face in line.iter().filter(|p| !p.edge) {
        if !found.is_empty() {
            break;
        }
        let body = parts[face.part].1;
        let own = body.edge_faces_and_points();
        for e in own.iter().enumerate().filter(|(_, (faces, _))| faces.contains(&(face.index as u32))).map(|(e, _)| e) {
            if let Some(middle) = solidcraft_kernel::edge_middle(body, e).ok().flatten() {
                found.extend(joint((face.part, e, arr(middle)), &line, parts));
            }
        }
    }
    (found.iter().any(|j| parts[j.stand].1.is_surface() || parts[j.base].1.is_surface())).then_some(found)
}

/// The joint along `edge`, a part, its edge and a point on it, with the part whose face lies under that point: one of
/// the picked faces' where there are any on another part.
fn joint((stand, edge, foot): (usize, usize, [f64; 3]), line: &[Picked], parts: &[(&str, &Body)]) -> Option<Joint> {
    let own = parts[stand].1.edge_faces_and_points();
    let faces = &own.get(edge)?.0;
    let looks: Vec<[f64; 3]> = faces.iter().filter_map(|&f| on_face(parts[stand].1, f as usize, foot, PICK_SNAP)).map(|(_, n)| n).collect();
    let step = own.get(edge)?.1.windows(2).map(|w| [arr(w[0]), arr(w[1])]).min_by(|a, b| to_segment(foot, *a).total_cmp(&to_segment(foot, *b)))?;
    let along = super::vunit(super::vsub(step[1], step[0]))?;
    let named = |i: usize| line.iter().any(|p| !p.edge && p.part == i);
    let any = (0..parts.len()).any(|i| i != stand && named(i));
    // (a part whose box is not there is not asked: 0.7 s in a design of a thousand)
    let there = |i: usize| i != stand && (!any || named(i)) && beside::is_near(parts[i].1, &[foot]);
    let under = (0..parts.len()).filter(|&i| there(i)).find_map(|i| {
        let near = parts[i].1.faces_within(Vec3::from(foot), TOUCH).ok()?;
        let (face, _) = near.into_iter().min_by(|a, b| a.1.total_cmp(&b.1))?;
        let (_, n) = on_face(parts[i].1, face, foot, TOUCH)?;
        if sheet_side::lean(n.into(), along.into()).abs() > CROSSES {
            return None;
        }
        // (a face that lies flat on it is a lap, not a corner)
        let across = looks.iter().copied().find(|m| sheet_side::lean(n.into(), (*m).into()).abs() < beside::SAME_WAY)?;
        Some((i, face, n, across))
    });
    let (base, face, n, across) = under?;
    let points = |own: &[(Vec<u32>, Vec<Vec3>)], on: &dyn Fn(u32) -> bool| -> Vec<Vec3> {
        own.iter().filter(|(faces, _)| faces.iter().any(|&f| on(f))).flat_map(|(_, points)| points.iter().copied()).collect()
    };
    let [low, high] = sheet_side::reach(&points(&own, &|f| faces.contains(&f)), foot.into(), n.into())?;
    // (at the foot itself: farther off the standing face may run past the one under it, and to its other side)
    let rises = |q: Vec3| faces.iter().any(|&f| on_face(parts[stand].1, f as usize, arr(q), TOUCH).is_some());
    let base_front = match sheet_side::beside_fold(foot.into(), n.into(), across.into(), BESIDE_BEND_MM).map(|beside| beside.map(rises)) {
        Some([before, behind]) if before != behind => before,
        _ => high >= -low,
    };
    let up = if base_front { n } else { n.map(|v| -v) };
    let ends = own.get(edge).and_then(|(_, points)| Some([arr(*points.first()?), arr(*points.last()?)]))?;
    let closed = to_segment(ends[0], [ends[1]; 2]) <= TOUCH;
    let floor = parts[base].1.edge_faces_and_points();
    let [behind, before] = sheet_side::reach(&points(&floor, &|f| f as usize == face), foot.into(), across.into())?;
    let runs = [before > TOUCH, -behind > TOUCH];
    let lean = sheet_side::lean(across.into(), up.into());
    let clicked = line.iter().filter(|p| !p.edge && p.part == base).filter_map(|p| p.at).find_map(|q| {
        let [off, _] = sheet_side::reach(&[q.into()], foot.into(), across.into())?;
        (off.abs() > TOUCH).then_some(off > 0.0)
    });
    let front = match runs {
        [true, false] => true,
        [false, true] => false,
        _ if lean.abs() > LEANS => lean < 0.0,
        _ => clicked.unwrap_or(true),
    };
    Some(Joint { stand, edge, foot, across, base, base_face: face, up, base_front, runs, front, closed })
}
