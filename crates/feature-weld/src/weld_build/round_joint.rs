//! What the curved bead builder does not lay by itself on a joint that is its: the weld on both
//! sides, the other side alone, and passes. Each side is the bead it is alone, and a throat keeps its
//! right-angle legs whichever builder lays it (Q5, AlexanderMech, 9 Dec): the builders before it turn a
//! throat into legs by the joint's angle, which gave 4.70 for 4.24 round a tube on a tube (B16-2).

use cad_geom::about_line::lean;
use solidcraft_kernel::{Body, EdgeCurveKind, FaceSurface, face_surface};

use super::contact::contact_edges;
use super::curved::{self, JointRead};
use super::{
    BuiltWeld, FAR_SIDE_IS_ARROW_SIDE, Result, WeldBuildRefusal, WeldEdit, WeldNotice, WeldTask, build_current, build_parts, fillet_in_passes,
    fillet_passes, fillet_size, lengths, other_side_added,
};
use super::{arr, far_pick, fillet_joints, joint_faces, joint_picks, picked};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet::FilletSize;

/// `s` on the arrow side alone.
fn arrow_side(s: &WeldSettings) -> WeldSettings {
    WeldSettings { both_sides: false, side: "arrow".to_owned(), ..s.clone() }
}

/// A fillet on both sides of a joint the curved builder takes: the arrow side as it is alone (B16-4:
/// it had gaps the same bead alone has not), then the other side. `None` for every other weld.
pub(super) fn both(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    task: Option<&WeldTask>,
    curved: bool,
) -> Option<Result<(BuiltWeld, Option<WeldPick>)>> {
    if !s.both_sides {
        return None;
    }
    let near = arrow_side(s);
    if !(curved || curved::chosen(&near, parts)) {
        return None;
    }
    // (no editor open: the joint read is kept for this build's two sides)
    let own = WeldEdit::with_curved(curved).next_task();
    let task = task.unwrap_or(&own);
    curved::joint(&near, parts, Some(task))?;
    Some(two_sides(&near, parts, task, curved))
}

fn two_sides(near: &WeldSettings, parts: &[(&str, &Body)], task: &WeldTask, curved: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let (mut built, start) = build_parts(near, parts, Some(task), curved)?;
    let other = WeldSettings { side: "other".to_owned(), ..near.clone() };
    let far = build_parts(&other, parts, Some(task), curved).and_then(|(mut far, _)| {
        // (all around a bar or a web the arrow side's ring runs along its other side already)
        far.bodies.retain(|bead| !lies_along(&built.bodies, bead));
        // (a branch pushed right through: how deep it reaches in is told once)
        let deep = |n: &WeldNotice| matches!(n, WeldNotice::FilletApart(crate::weld_fillet_apart::FilletNotice::Overlap { .. }));
        far.notices.retain(|n| !(deep(n) && built.notices.iter().any(deep)));
        if far.bodies.is_empty() { Err(WeldBuildRefusal::Picks(FAR_SIDE_IS_ARROW_SIDE)) } else { Ok(far) }
    });
    other_side_added(&mut built, far, false);
    Ok((built, start))
}

/// The other side of a joint on a ball, a cone or a ring (a nozzle on a head, a lug on an elbow), or of a tube that leans on a
/// flat face, as the arrow side of the edges behind its standing part, as if those had been clicked: the curved builder
/// then lays it as it lays this side. The builders before it take only a ring square on such a part.
/// `None` for every other weld, and where a joint picked has no corner behind it.
pub(super) fn from_behind(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    if s.both_sides || s.side != "other" {
        return None;
    }
    let mut near = arrow_side(s);
    if !curved::chosen(&near, parts) {
        return None;
    }
    let round = |(part, face, _): &(usize, usize, [f64; 3])| {
        matches!(face_surface(parts[*part].1, *face), Some(FaceSurface::Sphere { .. } | FaceSurface::Cone { .. } | FaceSurface::Torus { .. }))
    };
    let leans = |on: &[(usize, usize, [f64; 3]); 2]| {
        let [a, b] = [0, 1].map(|i| face_surface(parts[on[i].0].1, on[i].1));
        let ((Some(FaceSurface::Plane { normal, .. }), Some(FaceSurface::Cylinder { axis, .. }))
        | (Some(FaceSurface::Cylinder { axis, .. }), Some(FaceSurface::Plane { normal, .. }))) = (a, b)
        else {
            return false;
        };
        (1e-6..1.0 - 1e-6).contains(&lean(axis.vec(), normal.vec()).abs())
    };
    let mut edges: Vec<(usize, usize)> = Vec::new();
    for pick in fillet_joints(&picked(s, "line", parts).ok()?, parts).0 {
        let far = far_pick(&pick, parts)?;
        let (_, on) = joint_faces(&far, parts)?;
        if !on.iter().any(round) && !leans(&on) {
            return None;
        }
        for e in contact_edges(&joint_picks(&far, parts)?, parts, false, true)? {
            if !edges.contains(&(e.part, e.edge)) {
                edges.push((e.part, e.edge));
            }
        }
    }
    let as_pick = |&(part, edge): &(usize, usize)| {
        let (name, body) = parts.get(part)?;
        let curve = body.edge_curve(edge)?;
        let [a, b] = curve.interval();
        Some(WeldPick {
            point: None,
            edge: Some(arr(curve.point(0.5 * (a + b))?)),
            face: None,
            body: Some((*name).to_owned()),
            index: Some(edge),
            name: None,
            from_edges: None,
            source: None,
        })
    };
    let picks: Vec<WeldPick> = edges.iter().map(as_pick).collect::<Option<_>>()?;
    if picks.is_empty() {
        return None;
    }
    near.picks.insert("line".to_owned(), picks);
    Some(near)
}

/// Whether `bead` lies where `beads` do: the middle of every edge of it on or in one of them.
fn lies_along(beads: &[Body], bead: &Body) -> bool {
    let edges = bead.edge_faces_and_points();
    let mut middles = edges.iter().filter_map(|(_, points)| points.get(points.len() / 2)).peekable();
    middles.peek().is_some() && middles.all(|p| lengths::off_bead(beads, [p.x, p.y, p.z]) <= lengths::ALONG)
}

/// [`build_current`], a throat laid with its right-angle legs where the joint is the curved
/// builder's: one it refused (`refused`), or the other side of one.
pub(super) fn current(s: &WeldSettings, parts: &[(&str, &Body)], task: Option<&WeldTask>, refused: bool) -> Result<(BuiltWeld, Option<WeldPick>)> {
    let Some((throat, legs)) = throat_kept(s, parts, task, refused) else { return build_current(s, parts) };
    build_current(&legs, parts).map_err(|why| match why {
        // (told by the throat, which is what the user set)
        WeldBuildRefusal::TooLarge { key: "z", asked, fits } if asked > 0.0 => {
            WeldBuildRefusal::TooLarge { key: "a", asked: throat, fits: (100.0 * throat * fits / asked).floor() / 100.0 }
        }
        why => why,
    })
}

/// The throat of `s`, and `s` with the legs the curved builder gives it.
fn throat_kept(s: &WeldSettings, parts: &[(&str, &Body)], task: Option<&WeldTask>, refused: bool) -> Option<(f64, WeldSettings)> {
    if s.weld_type != "fillet" {
        return None;
    }
    let Ok(FilletSize::Throat(throat)) = fillet_size(s) else { return None };
    if !refused {
        let near = arrow_side(&lengths::whole_of(s));
        // (a weld that is its own arrow side was asked about already: not the curved builder's)
        if near == *s || !curved::chosen(&near, parts) {
            return None;
        }
        // (along a round, at one angle, both builders take the legs from that angle: B19-2)
        if curved::joint(&near, parts, task).is_none_or(|joint| curved::by_angle(&near, parts, &joint)) {
            return None;
        }
    }
    let [z1, z2] = curved::size_of(s).ok()?.legs;
    let mut legs = s.clone();
    legs.size.insert("z1".to_owned(), z1);
    legs.size.insert("z2".to_owned(), z2);
    Some((throat, legs))
}

/// Whether every root of `joint` is straight.
fn along_straight(parts: &[(&str, &Body)], joint: &JointRead) -> bool {
    joint.roots.iter().all(|root| parts.get(root.rest).is_some_and(|(_, body)| matches!(body.edge_curve_kind(root.edge), EdgeCurveKind::Line)))
}

/// Whether the bead along `joint` is laid in the passes of `s` ([`in_passes`]), and not drawn whole.
pub(super) fn laid_in_passes(s: &WeldSettings, parts: &[(&str, &Body)], joint: &JointRead) -> bool {
    fillet_in_passes(s) && along_straight(parts, joint)
}

/// The curved builder's bead `built` along `joint` in the passes of `s`, where it is laid in passes.
// shortcut: along straight roots only, else the bead whole and the user told; upgrade with sections
// swept along a curved root
pub(super) fn in_passes(s: &WeldSettings, parts: &[(&str, &Body)], joint: &JointRead, mut built: BuiltWeld) -> Result<BuiltWeld> {
    if !fillet_in_passes(s) {
        return Ok(built);
    }
    let laid = along_straight(parts, joint) && fillet_passes(s, parts, &mut built, Vec::new())?;
    if !laid && !built.notices.contains(&WeldNotice::PassesNotShown) {
        built.notices.push(WeldNotice::PassesNotShown);
    }
    Ok(built)
}
