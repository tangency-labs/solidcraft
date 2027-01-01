//! What the picks of a weld round a part let in another mean (W419): the lid between a folded box's walls,
//! and the wall of a slot clicked for a fillet round the tab standing in it.

use solidcraft_kernel::Body;

use super::{
    NEIGHBOUR_REACH, OFF_JOINT, PICK_SNAP, Picked, TOUCH, TabInSlot, boxes_beyond, distance_within, dot, holds, holes_over, lies_ahead, named,
    nearest_point, on_face, vadd, vscale, vsub,
};
use crate::weld::WeldSettings;
use crate::weld_joints::DEFAULT_REACH_MM;
use crate::weld_tab_slot::lid_let_in;

/// The lid let in flush between a folded box's walls that one of `picks` names, and which part is the box:
/// the lid's top or a wall's rim, an edge of either, or a face that looks across the gap.
pub(super) fn between_walls(parts: &[(&str, &Body)], picks: &[Picked]) -> Option<(TabInSlot, usize)> {
    let among = named(&[picks]);
    picks.iter().find_map(|p| {
        let body = parts[p.part].1;
        (0..parts.len())
            .filter(|&o| o != p.part && (among.len() < 2 || among.contains(&o)) && !boxes_beyond(body, parts[o].1, DEFAULT_REACH_MM))
            .find_map(|o| {
                let other = parts[o].1;
                let looks = || on_face(body, p.index, p.at?, PICK_SNAP).filter(|&(v, n)| lies_ahead(other, v, n));
                let mut faces = if p.edge { Vec::new() } else { vec![p.index] };
                let edges = body.edge_faces_and_points();
                if p.edge {
                    faces.extend(edges.get(p.index)?.0.iter().map(|&f| f as usize));
                } else if looks().is_some() {
                    let own = edges.iter().filter(|(of, _)| of.contains(&(p.index as u32)));
                    faces.extend(own.flat_map(|(of, _)| of.iter().map(|&f| f as usize)).filter(|&f| f != p.index));
                }
                let (slot, mine) = lid_let_in(body, &faces, other).ok()??;
                // (an edge past the rim means the gap across a wall, where walls stand all round the lid: metal deeper
                // under that edge than any of them is thick. A plate's outer edge is none of its tabs' gaps, however
                // near it a slot lies)
                let near = |q: [f64; 3]| {
                    slot.rim_distance(q).is_none_or(|off| {
                        let deep = |thick: f64| {
                            let foot = vsub(q, vscale(slot.normal(), thick));
                            distance_within(body, foot, TOUCH) <= TOUCH || holds(body, foot)
                        };
                        off <= TOUCH || slot.widest_wall(body).is_some_and(|thick| thick.is_finite() && deep(thick))
                    })
                };
                if mine && p.edge && !p.at.is_some_and(near) {
                    return None;
                }
                Some((slot, if mine { p.part } else { o }))
            })
    })
}

/// [`between_walls`] for an edge weld asked to go all round the lid: by All around, by the lid's top and a
/// rim, or by an edge on every side. One edge alone is that side's weld, as on any two plates.
pub(super) fn capped(s: &WeldSettings, parts: &[(&str, &Body)], picks: &[Picked]) -> Option<(TabInSlot, usize)> {
    if s.stretch.is_some() {
        return None;
    }
    let tops = matches!(picks, [a, b] if !a.edge && !b.edge && a.part != b.part);
    let most = (0..parts.len())
        .map(|part| {
            let mut edges: Vec<usize> = picks.iter().filter(|p| p.edge && p.part == part).map(|p| p.index).collect();
            edges.sort_unstable();
            edges.dedup();
            edges.len()
        })
        .max()
        .unwrap_or(0);
    if !(s.all_around || tops || most >= 3) {
        return None;
    }
    between_walls(parts, picks).filter(|(slot, _)| s.all_around || tops || most >= slot.rim().1.segs.len())
}

/// The faces `line` picked for a fillet, each a wall of a slot with a tab standing in it, as the slot's rims:
/// the corner there is the tab's side and the plate's face (B37-12). None where one of them is anything else.
pub(super) fn by_rims(line: &[Picked], parts: &[(&str, &Body)]) -> Option<Vec<Picked>> {
    line.iter().map(|p| rim_of(p, parts)).collect()
}

/// The rim of the slot wall `p` nearest the click that the tab across the gap stands out past, the slot's top
/// one where neither is nearer.
fn rim_of(p: &Picked, parts: &[(&str, &Body)]) -> Option<Picked> {
    let body = parts[p.part].1;
    body.planar_face(p.index)?;
    let (v, n) = on_face(body, p.index, p.at?, PICK_SNAP)?;
    let mut best: Option<(f64, Picked)> = None;
    for o in (0..parts.len()).filter(|&o| o != p.part && !boxes_beyond(body, parts[o].1, NEIGHBOUR_REACH) && lies_ahead(parts[o].1, v, n)) {
        let Some(holes) = holes_over(parts, p.part, o) else { continue };
        for hole in holes.iter().filter(|h| h.standing && h.faces.contains(&p.index)) {
            for (end, out) in hole.ends.into_iter().zip([hole.up, vscale(hole.up, -1.0)]) {
                for (index, (faces, _)) in body.edge_faces_and_points().iter().enumerate() {
                    if ![p.index, end].iter().all(|&f| faces.contains(&(f as u32))) {
                        continue;
                    }
                    let Some(rim) = body.closest_to_point(&[], &[index], v).ok().flatten() else { continue };
                    let past = vadd(rim.to, vscale(out, OFF_JOINT));
                    let stands = nearest_point(parts[o].1, past).is_some_and(|(_, w)| {
                        let d = vsub(w, past);
                        dot(d, out).abs() <= TOUCH && dot(d, d).sqrt() <= DEFAULT_REACH_MM
                    });
                    if stands && best.is_none_or(|(d, _)| rim.distance < d - TOUCH) {
                        best = Some((rim.distance, Picked { index, edge: true, at: Some(rim.to), ..*p }));
                    }
                }
            }
        }
    }
    best.map(|(_, rim)| rim)
}
