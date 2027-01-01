//! Several flush tabs in slots in one weld (B7-4, B7-6), and a tab named by its top alone (B37-11).

use solidcraft_geom::Seg2Geom as _;
use solidcraft_kernel::{Body, BoolOp, boolean};

use super::{
    BELOW_REACH, NEIGHBOUR_REACH, Picked, SQUARE_FACE, TOUCH, TabInSlot, arr, box_beyond, boxes_beyond, cross, dot, named, vadd, vscale, vsub,
};
use crate::weld_tab_slot::tab_in_slot_by_edge;

/// A flush tab in a slot, and which part its plate is.
type OnPlate = (TabInSlot, usize);

/// The tabs in slots `picks` name, each once and in their order, and how many picked edges name none. `read`
/// tells the slot one pick, or a tab's top with the plate's, names ([`super::slot_of`]). A picked face
/// that names none is the plate's or a tab's of one named; any other makes it another joint's weld: none.
pub(super) fn slots_of(
    parts: &[(&str, &Body)],
    picks: &[Picked],
    read: impl Fn(&[(&str, &Body)], &[Picked]) -> Option<OnPlate>,
) -> (Vec<OnPlate>, usize) {
    let mut found: Vec<OnPlate> = read(parts, picks).into_iter().collect();
    let together = !found.is_empty();
    let faces: Vec<Picked> = picks.iter().filter(|p| !p.edge).copied().collect();
    if picks.len() < 2 || (together && picks.len() == 2 && faces.len() == 2) {
        return (found, 0);
    }
    let one_part = named(&[&faces]).len() == 1;
    let (mut naming, mut loose, mut skipped) = (Vec::new(), Vec::new(), 0);
    for p in picks {
        let own = read(parts, std::slice::from_ref(p)).filter(|(slot, _)| p.edge || is_of(parts, p, slot, one_part));
        match own {
            Some((slot, plate)) => {
                naming.push(p.part);
                if !found.iter().any(|(s, of)| *of == plate && same_rim(s, &slot) && s.same_tab(&slot, TOUCH)) {
                    found.push((slot, plate));
                }
            }
            None if p.edge => skipped += 1,
            None => loose.push(p.part),
        }
    }
    let beside = |part: &usize| naming.contains(part) || found.iter().any(|(_, plate)| plate == part);
    if found.is_empty() || (!together && !loose.iter().all(beside)) {
        return (Vec::new(), 0);
    }
    (found, skipped)
}

/// The slots of `tabs`, each once, however many of the tabs stand in it.
pub(super) fn once(tabs: &[OnPlate]) -> impl Iterator<Item = &OnPlate> {
    let first = move |k: usize, (slot, plate): &OnPlate| !tabs[..k].iter().any(|(s, of)| of == plate && same_rim(s, slot));
    tabs.iter().enumerate().filter(move |&(k, tab)| first(k, tab)).map(|(_, tab)| tab)
}

/// The tabs that stand flush in the slot of `slot`, a slot of part `plate`: its own first ([`TabInSlot::tabs`]).
pub(super) fn tabs_in(parts: &[(&str, &Body)], (slot, plate): &OnPlate) -> Vec<TabInSlot> {
    let beside = |i: &usize| i != plate && !boxes_beyond(parts[*plate].1, parts[*i].1, 0.0);
    let others: Vec<&Body> = (0..parts.len()).filter(beside).map(|i| parts[i].1).collect();
    slot.tabs(&others)
}

/// Whether the face `p`, one of several picked, is the top of the tab in `slot` or, with every face
/// picked on one part, a wall square to it: walls picked on two parts, or a bevel, are a groove's.
fn is_of(parts: &[(&str, &Body)], p: &Picked, slot: &TabInSlot, one_part: bool) -> bool {
    let Some(normal) = parts[p.part].1.face_plane_normal(p.index).ok().flatten() else { return false };
    let (plane, _) = slot.rim();
    let level = dot(normal.value, cross(arr(plane.x), arr(plane.y))).abs();
    level > 1.0 - SQUARE_FACE || (one_part && level < SQUARE_FACE)
}

/// Whether two slots of one plate are the same: the rim of one starts on the other's, in one plane. The two
/// may start at different corners (one read from the plate, one from a lid's own sides).
fn same_rim(a: &TabInSlot, b: &TabInSlot) -> bool {
    let start = |slot: &TabInSlot| {
        let (plane, rim) = slot.rim();
        let v = rim.segs.first()?.point_at(0.0);
        Some(vadd(arr(plane.origin), vadd(vscale(arr(plane.x), v.x), vscale(arr(plane.y), v.y))))
    };
    let other = b;
    let (Some(a), Some(b)) = (start(a), start(b)) else { return false };
    let off = vsub(a, b);
    dot(off, off) <= TOUCH * TOUCH || (dot(off, other.normal()).abs() <= TOUCH && other.rim_distance(a).is_some_and(|d| d <= TOUCH))
}

/// The slot the tab whose top is the face `p` stands in, flush.
pub(super) fn slot_at_top(parts: &[(&str, &Body)], p: &Picked) -> Option<OnPlate> {
    let q = p.at?;
    let body = parts[p.part].1;
    body.planar_face(p.index)?;
    // (by the parts' boxes: the middle of a lid's top lies far from the rim it is let in)
    (0..parts.len()).filter(|&o| o != p.part && !boxes_beyond(body, parts[o].1, NEIGHBOUR_REACH)).find_map(|o| {
        match tab_in_slot_by_edge(body, &[p.index], &[], q, parts[o].1) {
            Ok(Some((slot, false))) if !covered_over(parts, &slot, [p.part, o]) => Some((slot, o)),
            _ => None,
        }
    })
}

/// Whether other parts than the `two` of `slot` lie over its rim all round: a cap plate on a tube with a seat flush in
/// its end, the seat seen through the cap's vent. No weld is laid there.
fn covered_over(parts: &[(&str, &Body)], slot: &TabInSlot, two: [usize; 2]) -> bool {
    let ((plane, rim), out) = (slot.rim(), slot.normal());
    rim.segs.iter().flat_map(|seg| [0.0, 0.5].map(|t| seg.point_at(t))).all(|v| {
        let on = vadd(arr(plane.origin), vadd(vscale(arr(plane.x), v.x), vscale(arr(plane.y), v.y)));
        let from = vadd(on, vscale(out, -TOUCH));
        (0..parts.len()).filter(|i| !two.contains(i) && !box_beyond(parts[*i].1, from, NEIGHBOUR_REACH)).any(|i| {
            let hits = parts[i].1.face_hits_by_ray(from, out);
            hits.is_ok_and(|hits| hits.first().is_some_and(|hit| hit.distance <= BELOW_REACH + TOUCH))
        })
    })
}

/// The slot of the plate whose top is the face `p` that the part `tab` stands in, flush.
pub(super) fn slot_in_top(parts: &[(&str, &Body)], p: &Picked, tab: usize) -> Option<OnPlate> {
    if p.edge {
        return None;
    }
    match tab_in_slot_by_edge(parts[p.part].1, &[p.index], &[], p.at?, parts[tab].1) {
        Ok(Some((slot, true))) => Some((slot, p.part)),
        _ => None,
    }
}

/// `bead` laid beside `bodies`; joined to one it runs into (two slots close together, or a tab welded
/// from both its faces), so that no bead lies in another.
pub(super) fn lay(bodies: &mut Vec<Body>, bead: Body) {
    for laid in bodies.iter_mut() {
        if !boxes_beyond(laid, &bead, 0.0)
            && let Ok(Some(one)) = boolean(laid, &bead, BoolOp::Union)
            && one.lumps().is_ok_and(|lumps| lumps.len() == 1)
        {
            *laid = one;
            return;
        }
    }
    bodies.push(bead);
}
