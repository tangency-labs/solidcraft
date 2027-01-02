//! What a fillet's picks mean where the two of them make no inside corner together: two flat faces
//! that look the same way or away from each other, each at a corner of its own (B37-3, B5-11), and
//! two round bars side by side, whose weld is a flare-V (B19-10, AlexanderMech 22 Dec).

use solidcraft_kernel::{Body, Contour, FaceSurface, FillOptions};

use super::{
    FACE_HEIGHT, GAP_SLACK, Picked, TOUCH, comes_out, dot, face_as_faces, face_surface, groove_shape_for, on_face, over_corner, parts_beside, picked,
    vsub,
};
use crate::weld::{FLARE_GROOVES, WeldSettings};
use crate::weld_flare::{FlareBead, FlareV, OpenEnd, round_and_flat, rounds_side_by_side};

/// The corners two flat parallel faces of two parts make, each with the part beside it: a lap's two
/// toe faces both, a lap's two tops the one on the lower sheet. `None` where the faces are not
/// parallel, lie level with each other (a flush joint), or make no corner of their own.
pub(super) fn own_corners(picks: [(&Picked, [f64; 3]); 2], parts: &[(&str, &Body)]) -> Option<Vec<[[f64; 3]; 2]>> {
    let looks = |p: &Picked| parts.get(p.part)?.1.face_plane_normal(p.index).ok().flatten().map(|n| n.value);
    let [(a, at_a), (b, at_b)] = picks;
    let (n, m) = (looks(a)?, looks(b)?);
    let same = dot(n, m);
    if same.abs() <= 0.999 || (same > 0.0 && dot(vsub(at_b, at_a), n).abs() <= TOUCH) {
        return None;
    }
    let own: Vec<_> = picks.iter().filter_map(|&(p, at)| face_as_faces(p, at, parts)).collect();
    (!own.is_empty()).then_some(own)
}

/// Whether `picks` are the sides of two round bars lying side by side, touching or no further
/// apart than a flare-V bridges, both picked on the side of one channel between them. The rounded edges of two plates are, too.
pub(super) fn rods(picks: &[Picked], parts: &[(&str, &Body)]) -> bool {
    picks.iter().all(|p| matches!(face_surface(parts[p.part].1, p.index), Some(FaceSurface::Cylinder { .. }))) && between(picks, parts).is_some()
}

/// Whether two faces picked, on two parts, lie beside a flare-V: its rounds, or the flats that run on from
/// them (the flanges of two bent channels back to back, B8-6), touching or no further apart than it bridges.
pub(super) fn channel(picks: &[Picked], parts: &[(&str, &Body)]) -> bool {
    between(picks, parts) == Some("flare_v")
}

/// The groove between two faces picked as [`channel`] has them: the flare-V, or, where two plates with rounded edges stand there with a gap
/// between them, the one through that gap. `None` for any other picks.
fn between(picks: &[Picked], parts: &[(&str, &Body)]) -> Option<&'static str> {
    let [a, b] = picks else { return None };
    let flare = between_rounds([*a, *b], parts).filter(|_| !a.edge && !b.edge)?;
    let plates = flare.gap > TOUCH && solid([a, b], flare.radii, parts);
    Some(plates.then(|| through(picks, parts)).flatten().unwrap_or("flare_v"))
}

/// Whether the metal behind each of `picks` is at least as thick as the round beside it reaches, of the radius in `radii`: a bar, or a
/// plate with its edge rounded. A bend is not, whose sheet is thinner than its outer radius, nor a tube's wall.
fn solid(picks: [&Picked; 2], radii: [f64; 2], parts: &[(&str, &Body)]) -> bool {
    picks.into_iter().zip(radii).all(|(p, radius)| {
        let body = parts[p.part].1;
        let thick = p.at.and_then(|at| {
            let (_, out) = on_face(body, p.index, at, TOUCH)?;
            Some(comes_out(body, at, out.map(|c| -c))?.0)
        });
        thick.is_some_and(|thick| thick >= radius - TOUCH)
    })
}

/// The groove the plates' own reader makes of two plates with rounded edges at the faces picked, which it takes for the walls of a U or
/// a J: with a gap between them they are filled through it, not between their edges alone (W237). `None` where it reads another one.
fn through(picks: &[Picked], parts: &[(&str, &Body)]) -> Option<&'static str> {
    let named: Vec<_> = picks.iter().filter_map(|p| Some((parts.get(p.part)?.0, p.index, p.edge, p.at?))).collect();
    groove_shape_for(parts, &named).filter(|read| curved(Some(read)))
}

/// Whether the plates' own reader made a groove with a round wall of the picks.
fn curved(read: Option<&str>) -> bool {
    matches!(read, Some("u" | "uu" | "j" | "jj"))
}

/// A flare weld's plain fill, to read its joint with.
const PLAIN: FillOptions = FillOptions { run_out: None, face: Contour::Flat, second_face: None, depth: None };

/// Whether a flare weld of the shape `groove` is laid across `gap`.
fn bridged(groove: &str, gap: f64) -> bool {
    let flare = WeldSettings { weld_type: "butt".into(), groove: groove.into(), ..WeldSettings::default() };
    crate::weld_joints::max_gap(&flare, None).is_none_or(|limit| gap <= limit.mm + GAP_SLACK)
}

/// The flare-V between the rounds beside two picks on two parts, where it bridges the gap between them.
fn between_rounds([a, b]: [Picked; 2], parts: &[(&str, &Body)]) -> Option<FlareV> {
    if a.part == b.part {
        return None;
    }
    let v = rounds_side_by_side([parts[a.part].1, parts[b.part].1], [a.at?, b.at?], &PLAIN, false).ok()?;
    bridged("flare_v", v.gap).then_some(v)
}

/// The flare-bevel beside two picks on two parts, a round of one lying on a flat of the other.
fn on_flat([a, b]: [Picked; 2], parts: &[(&str, &Body)]) -> Option<FlareBead> {
    let bead = round_and_flat([parts[a.part].1, parts[b.part].1], [a.at?, b.at?], &PLAIN, false).ok()?;
    // (a bar or tube wider than its box is no plate or wall over a round: its foot is read by itself, W509)
    (bridged("flare_bevel", bead.gap) && !super::foot_flare::wide(parts, [&a, &b], false)).then_some(bead)
}

/// The two parts' picks a flare weld is read between: both, or the one and the parts beside it.
pub(super) fn pairs(picks: &[Picked], parts: &[(&str, &Body)]) -> Vec<[Picked; 2]> {
    match picks {
        [p, q] if p.part != q.part => vec![[*p, *q]],
        [p] => p.at.map_or_else(Vec::new, |from| parts_beside(p, from, parts).into_iter().map(|q| [*p, q]).collect()),
        _ => Vec::new(),
    }
}

/// Whether the picks name the wall `end`, not another side of its part: one on its outer face, or all of
/// them no further in than the round.
fn names_end(end: &OpenEnd, picks: &[Picked]) -> bool {
    let out: Vec<f64> = picks.iter().filter_map(|p| Some(dot(vsub(p.at?, end.at), end.out))).collect();
    out.iter().any(|d| d.abs() <= TOUCH) || (!out.is_empty() && out.iter().all(|d| (-end.deep..=TOUCH).contains(d)))
}

/// Whether the picks name a hollow part's wall ending over the round of a part as wide (B17-8): no inside
/// corner for a fillet, but a flare-bevel.
pub(super) fn wall_over_round(picks: &[Picked], parts: &[(&str, &Body)]) -> bool {
    pairs(picks, parts).into_iter().any(|pair| on_flat(pair, parts).and_then(|b| b.open_end).is_some_and(|end| names_end(&end, picks)))
}

/// The flare the picks of a butt weld name, where the plates' own reader made `read` of them: nothing, or a
/// curved groove (a round taken for a U's or a J's wall, B5-U3, B21-U8). A true U or J is hollow, and no
/// round of it lies on the other plate.
pub(super) fn flare_shape(read: Option<&str>, picks: &[Picked], parts: &[(&str, &Body)]) -> Option<&'static str> {
    let round = |p: &Picked| !p.edge && matches!(face_surface(parts[p.part].1, p.index), Some(FaceSurface::Cylinder { .. }));
    // (one click names the round itself: a flat one may mean any seam beside it)
    let named = picks.len() > 1 || picks.iter().any(round);
    let curved = curved(read);
    // (plates with rounded edges and a gap are filled through the gap, not between their edges alone)
    let fits = |gap: f64| named && (read.is_none() || (curved && gap <= TOUCH));
    pairs(picks, parts).into_iter().find_map(|pair| {
        if (read.is_none() || curved) && named && between_rounds(pair, parts).is_some_and(|flare| fits(flare.gap)) {
            return Some("flare_v");
        }
        let bead = on_flat(pair, parts)?;
        (bead.open_end.is_some_and(|end| names_end(&end, picks)) || fits(bead.gap)).then_some("flare_bevel")
    })
}

/// The flare-V weld a fillet picked on two round bars side by side, or a butt weld of another groove picked
/// beside such a channel ([`channel`]), is made as (AlexanderMech, 22 Dec: the type switches to it). `None` for any other weld. The bars
/// give its size, so a fillet's legs, throat, end shapes and blended toes stay behind; all around it
/// fills both channels. A fillet picked on the rounded edges of two plates with a gap between them is the butt weld through that gap (W237).
pub fn rods_as_flare(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    let group = match s.weld_type.as_str() {
        "fillet" => "line",
        "butt" if !FLARE_GROOVES.contains(&s.groove.as_str()) => "groove",
        _ => return None,
    };
    if s.path.is_some() {
        return None;
    }
    let picks = picked(s, group, parts).ok()?;
    let groove = between(&picks, parts)?;
    // (a fillet beside a rod on the flat next to a box section's corner lies on that flat, B19-20)
    let beside = if group == "line" { rods(&picks, parts) && over_corner::read(&picks, parts).is_none() } else { groove == "flare_v" };
    if !beside {
        return None;
    }
    let mut flare = WeldSettings { groove: groove.into(), ..s.clone() };
    if group == "line" {
        flare.weld_type = "butt".into();
        flare.penetration = "full".into();
        flare.picks = [("groove".to_owned(), s.picks.get("line")?.clone())].into_iter().collect();
        flare.size = [("h".to_owned(), s.size.get("h").copied().unwrap_or(FACE_HEIGHT))].into_iter().collect();
        (flare.face2, flare.different_halves, flare.size_by_leg) = (None, false, false);
        (flare.blend_toes, flare.overlap, flare.tangent_chain) = (false, None, false);
        (flare.ends, flare.last_end) = ("square".into(), None);
        (flare.corners, flare.corners_at) = (String::new(), Vec::new());
        flare.both_sides = s.both_sides || s.all_around;
        (flare.all_around, flare.other_side) = (false, None);
    }
    Some(flare)
}
