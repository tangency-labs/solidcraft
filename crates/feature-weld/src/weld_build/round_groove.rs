//! Grooves that run round an axis, told from what they were taken for: a disc or a pipe flush in a
//! bevelled hole read as a tab in a slot and filled as a plain ring through both parts (B22-1), a
//! pipe's end read as the groove's wall (B22-2), and a bevel larger than its part's end read as one of
//! the part's two sides (B22-3, B22-7).

use solidcraft_kernel::{Body, FaceSurface, face_surface};

use super::{
    GrooveSide, PICK_SNAP, Picked, TOUCH, TabInSlot, Up, dot, faces_beside, from_axis, groove_sides, on_face, plate_across, plate_levels,
    plate_sides, read_plate, slot_of, slots, vsub,
};

/// The flush tab in a slot a butt weld's picks name ([`slot_of`]): none where the gap is a groove cut
/// round an axis, whose walls are not square to the plate.
pub(super) fn butt_slot(parts: &[(&str, &Body)], picks: &[Picked]) -> Option<(TabInSlot, usize)> {
    let (slot, plate) = slot_of(parts, picks).or_else(|| super::let_in::between_walls(parts, picks))?;
    let tab = picks.iter().map(|p| p.part).find(|&p| p != plate).or_else(|| plate_across(picks, parts).map(|(part, _)| part));
    let cut = tab.is_some_and(|tab| cut_round(parts[plate].1, parts[tab].1) || cut_round(parts[tab].1, parts[plate].1));
    (!cut).then_some((slot, plate))
}

/// The flush tabs in slots a butt weld's picks name ([`slots::slots_of`]), and how many picked edges name
/// none. The plate's top clicked alone names the tab nearest the click, where that is the part nearest
/// it (B37-13).
pub(super) fn butt_slots(parts: &[(&str, &Body)], picks: &[Picked]) -> (Vec<(TabInSlot, usize)>, usize) {
    let named = slots::slots_of(parts, picks, butt_slot);
    let ([top], true) = (picks, named.0.is_empty()) else { return named };
    let slot = plate_across(picks, parts).and_then(|(tab, _)| {
        let slot = slots::slot_in_top(parts, top, tab)?;
        let cut = cut_round(parts[top.part].1, parts[tab].1) || cut_round(parts[tab].1, parts[top.part].1);
        (!cut).then_some(slot)
    });
    (slot.into_iter().collect(), 0)
}

/// Whether `body` shows `other` a bevel, a J's or a U's wall that runs round an axis.
fn cut_round(body: &Body, other: &Body) -> bool {
    read_plate(body, other).is_some_and(|read| {
        let slant = |f: usize| matches!(face_surface(body, f), Some(FaceSurface::Cone { .. } | FaceSurface::Torus { .. }));
        read.round.is_some() && read.gap.iter().any(|(f, _)| slant(*f))
    })
}

/// The sides of the groove between `a` and `b` where one is a pipe or a bar standing in a hole of the
/// other, its end flush with the face the hole is bevelled from: the plate's as read, and of the pipe
/// its end as the outer face and its round side, one of its own two large sides, as the groove's wall.
/// `None` for any other pair (a pipe proud of the plate is a T joint).
pub(super) fn flush_in_hole(a: &Body, b: &Body) -> Option<[[Option<GrooveSide>; 2]; 2]> {
    let in_hole = |plate: &Body, pipe: &Body| -> Option<[[Option<GrooveSide>; 2]; 2]> {
        let read = read_plate(plate, pipe)?;
        let (origin, axis) = read.round?;
        if read_plate(pipe, plate).is_some() {
            return None;
        }
        // the pipe's face level with the plate's face `n`, `m` a point of it, and the side round it
        let end_at = |n: [f64; 3], m: [f64; 3]| {
            (0..pipe.face_count()).find_map(|end| {
                let looks = pipe.face_plane_normal(end).ok().flatten()?.value;
                let o = pipe.planar_face(end)?.origin;
                if dot(looks, n) < 0.999 || dot(vsub([o.x, o.y, o.z], m), n).abs() > TOUCH {
                    return None;
                }
                let round = |side: usize| {
                    let p = pipe.edge_faces_and_points().into_iter().find(|(fs, _)| fs.contains(&(side as u32)) && fs.contains(&(end as u32)));
                    let at = p.and_then(|(_, pts)| pts.first().copied()).and_then(|p| on_face(pipe, side, [p.x, p.y, p.z], PICK_SNAP));
                    // (its outside, not the bore)
                    matches!(face_surface(pipe, side), Some(FaceSurface::Cylinder { .. }))
                        && at.is_some_and(|(v, looks)| dot(looks, from_axis(origin, axis, v)) > 0.0)
                };
                faces_beside(pipe, &[end]).into_iter().find(|&side| round(side)).map(|side| (end, side))
            })
        };
        read.beside.iter().find_map(|&(_, n, _, m)| {
            let up = Up::Along(n);
            if dot(n, axis).abs() < 0.999 || plate_levels(&read, up)[0].is_empty() {
                return None;
            }
            let (end, side) = end_at(n, m)?;
            let [arrow, _] = plate_sides(&read, up);
            Some([[Some(arrow?), None], [Some((end, vec![side])), None]])
        })
    };
    in_hole(a, b).or_else(|| in_hole(b, a).map(|[plate, pipe]| [pipe, plate]))
}

/// Each part's arrow-side face and groove faces of a groove that runs round an axis, read as the build
/// reads them whichever of its faces is clicked, so that its length is one and the same (B22-8). A T cut
/// from one face has the side of its cut only. `None` for any other joint, or one groove face a part,
/// which the picks say on their own.
pub(super) fn sides_round([a, b]: [&Body; 2], near: Option<[f64; 3]>, other_side: bool) -> Option<[GrooveSide; 2]> {
    read_plate(a, b).or_else(|| read_plate(b, a))?.round?;
    let [of_a, of_b] = flush_in_hole(a, b).or_else(|| groove_sides(a, b, near, false))?;
    let pick = |[arrow, other]: [Option<GrooveSide>; 2]| if other_side { other.or(arrow) } else { arrow };
    Some([pick(of_a)?, pick(of_b)?])
}

/// The two sides of a round part one of whose two largest faces is a cone cut as a bevel, from its
/// `faces` by area, largest first: a disc's two flat faces, however small the bevel leaves one, and
/// of a bar its round side alone, with a pipe's bore. `None` for any other part: a cone's two walls
/// are its sides, and a post wider at its top than at its foot is no disc.
pub(super) fn sides_past_a_bevel(body: &Body, faces: &[(f64, usize)]) -> Option<Vec<usize>> {
    let &[(first_area, first), (second_area, second), ..] = faces else { return None };
    let cone = |f: usize| matches!(face_surface(body, f), Some(FaceSurface::Cone { .. }));
    let (side, area, bevel) = match (cone(first), cone(second)) {
        (false, true) => (first, first_area, second),
        (true, false) => (second, second_area, first),
        _ => return None,
    };
    let beside_bevel = faces_beside(body, &[bevel]);
    let flat = |f: usize| Some((body.face_plane_normal(f).ok().flatten()?.value, body.planar_face(f)?.origin));
    if let Some((n, o)) = flat(side) {
        let (back, at) = faces.iter().find_map(|&(_, f)| flat(f).filter(|(m, _)| dot(n, *m) < -0.999).map(|(_, at)| (f, at)))?;
        // a disc: thinner than the round of its larger face is wide
        let thick = dot(vsub([at.x, at.y, at.z], [o.x, o.y, o.z]), n).abs();
        let wide = 2.0 * (area / std::f64::consts::PI).sqrt();
        return (thick < wide && (beside_bevel.contains(&side) || beside_bevel.contains(&back))).then(|| vec![side, back]);
    }
    let round = |f: usize| matches!(face_surface(body, f), Some(FaceSurface::Cylinder { .. }));
    if side != first || !round(side) || !beside_bevel.contains(&side) {
        return None;
    }
    let bore = faces.iter().map(|&(_, f)| f).find(|&f| f != side && round(f) && !beside_bevel.contains(&f));
    Some(std::iter::once(side).chain(bore).collect())
}
