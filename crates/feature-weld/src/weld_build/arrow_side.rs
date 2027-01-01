//! The arrow side of a butt joint between two plates with one groove face each (a square gap, a plain V
//! or bevel), settled from both plates together. Read a plate at a time ([`super::plate`]), a face in
//! the gap of a plate longer or thicker than the other took its plate's end or underside for the arrow
//! side (B20-1), a narrow plate's top passed for its groove face (B20-5), a plate clicked from below
//! met the other one's top (B37-7), and a sheet's short end made its width the groove's depth (B37-14).

use solidcraft_kernel::{Body, edge_circle};

use super::{
    Picked, PlateRead, TOUCH, Up, WeldNotice, arr, arrow_up, dot, faces_beside, from_axis, on_face, opens_to_a_side, read_plate, vscale, vunit,
};
use crate::weld_groove::WeldNote;
use crate::weld_mitre::{flat_side_longer, square_beside};

/// Told of the other side alone where the two parts have none at one level ([`opposite`], [`round_opposite`]).
const NO_LEVEL_BACK: &str =
    "The two parts have no common other side at this joint, one is solid or much deeper there: the weld is laid on the arrow side.";

fn no_level_back() -> WeldNote {
    WeldNote { text: NO_LEVEL_BACK.to_owned(), warning: false }
}

/// Whether the notices `told` of a weld asked on the other side say that it is laid on the arrow side instead.
pub(super) fn laid_there(told: &[WeldNotice]) -> bool {
    told.iter().any(|n| matches!(n, WeldNotice::Groove(note) if note.text == NO_LEVEL_BACK))
}

/// One plate's arrow-side faces and its groove faces.
type PlateSide = (Vec<usize>, Vec<usize>);

/// Two faces look the same way where their normals lie within 45 degrees, as the groove's builder
/// tells a butt joint's two outer faces.
const ALIKE: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// The thickest square butt joint (mm) in AWS D1.1:2025 Figure 5.1 (B-L1a-S, SAW from both sides).
const SQUARE_DEEPEST: f64 = 16.0;

/// The `sides` of the plates `pair` as [`super::plate`] read them one at a time, set right where they do
/// not go together: both outer faces look the way of the plate's side clicked, else the way the groove
/// opens, else up; with `other_side` the opposite way. A square gap over [`SQUARE_DEEPEST`] deep from
/// there is told, unless only its upper part is filled (`partial`); from a plate's short end clicked
/// ([`short_end`]) it is welded along the plates instead, which is told too. A T joint, a corner joint
/// and a groove of several faces stay as read.
pub(super) fn settled(
    parts: &[(&str, &Body)],
    groove: &[Picked],
    pair: [usize; 2],
    sides: [PlateSide; 2],
    other_side: bool,
    partial: bool,
) -> ([PlateSide; 2], Option<WeldNote>) {
    // (a T joint's through part: its one face is both)
    if sides.iter().any(|(outer, gap)| outer == gap) {
        return (sides, None);
    }
    let bodies = pair.map(|p| parts[p].1);
    // (rolled plates end to end: read as flat ones, their other side was the end of their arc)
    if super::part_way_round(bodies, sides.each_ref().map(|(outer, gap)| (outer.as_slice(), gap.as_slice()))).is_some() {
        return touching(bodies, groove, pair, sides, other_side);
    }
    let reads = read_plate(bodies[0], bodies[1]).zip(read_plate(bodies[1], bodies[0])).map(|(a, b)| [a, b]);
    let Some((reads, gaps)) = reads.and_then(|reads| {
        let gaps = [one_gap_face(&reads[0])?, one_gap_face(&reads[1])?];
        Some((reads, gaps))
    }) else {
        return touching(bodies, groove, pair, sides, other_side);
    };
    if [0, 1].into_iter().any(|k| another_lip(bodies[k], &reads[k], gaps[k], &sides[k])) {
        return (sides, None);
    }
    let clicks = [0, 1].map(|k| clicked(bodies[k], &reads[k], gaps[k], groove.iter().filter(|p| p.part == pair[k])));
    let told = match [clicks[0].0, clicks[1].0] {
        // (sides clicked that look different ways are no one arrow side)
        [Some(n), Some(m)] if dot(n, m) < ALIKE => return (sides, None),
        [n, m] => n.or(m),
    };
    let opening = reads.iter().find_map(|read| match arrow_up(read, read, None)? {
        up @ Up::Along(way) if opens_to_a_side(read, up) => Some(way),
        _ => None,
    });
    let too_deep = |way: [f64; 3]| Some(reach(&reads, way)).filter(|&depth| opening.is_none() && !partial && depth > SQUARE_DEEPEST);
    let deep = |way: [f64; 3]| {
        too_deep(way).map(|depth| WeldNote {
            text: format!(
                "The gap is {depth:.2} mm deep from the side welded, past the {SQUARE_DEEPEST:.0} mm of the thickest square butt weld in AWS D1.1:2025 Figure 5.1 (B-L1a-S): cut a groove (V, U, X)."
            ),
            warning: false,
        })
    };
    // (a V is closed on its other side, which is refused as such)
    if other_side && opening.is_some() && told.is_some() && agree(bodies, &reads, gaps, &sides) {
        return (sides, None);
    }
    let above = upper(&reads[0]);
    // an end of the plates clicked, a square gap's (a V is welded from where it opens)
    let end = [0, 1].into_iter().find_map(|k| Some((k, clicks[k].1?))).filter(|_| told.is_none() && opening.is_none());
    let mut up = told.or(opening).unwrap_or(above);
    let mut note = None;
    if let Some((k, face)) = end
        && let Some(way) = normal(bodies[k], face)
    {
        match too_deep(way) {
            Some(depth) if too_deep(above).is_none() && short_end(bodies[k], face, way, &reads[k], depth) => {
                let thickness = reach(&reads, above);
                note = Some(WeldNote {
                    text: format!(
                        "The face or edge clicked is at the plates' end, where the gap is {depth:.2} mm deep: the weld runs along the gap instead, through the plates' {thickness:.2} mm."
                    ),
                    warning: false,
                });
            }
            _ => up = way,
        }
    }
    let note = note.or_else(|| deep(up));
    if other_side && opening.is_none() {
        let (sides, no_back) = across(bodies, gaps, up, sides);
        return (sides, no_back.or(note));
    }
    let up = if other_side { vscale(up, -1.0) } else { up };
    match [0, 1].map(|k| side_alike(bodies[k], gaps[k], up)) {
        [Some(a), Some(b)] => ([(vec![a], vec![gaps[0]]), (vec![b], vec![gaps[1]])], note),
        _ => (sides, None),
    }
}

/// The groove face of a flat plate that shows one, with the plate's two sides beside it; `None` for any
/// other.
fn one_gap_face(read: &PlateRead) -> Option<usize> {
    let ([(gap, _)], [(_, n, ..), (_, m, ..)]) = (&read.gap[..], &read.beside[..]) else { return None };
    (read.round.is_none() && read.flat.len() == 1 && dot(*n, *m) < -ALIKE).then_some(*gap)
}

/// Whether the groove face of `side` is another lip than the one read, `gap`, in its plane: a channel's two lips
/// look at the other channel alike, and the first of them was read, not the one clicked (B16 SM35). The pieces
/// a notch cuts one wall in share its plate's sides, and are none.
fn another_lip(body: &Body, read: &PlateRead, gap: usize, side: &PlateSide) -> bool {
    let ([face], Some((_, n, at))) = (&side.1[..], read.flat.first()) else { return false };
    *face != gap
        && body.face_square_level(*face, (*n).into(), (*at).into()).ok().flatten().is_some_and(|l| l.level.abs() <= TOUCH)
        && !faces_beside(body, &[*face]).iter().any(|g| read.beside.iter().any(|c| c.0 == *g))
}

/// What the `picks` on a plate say of the side it is welded from: the normal of its side clicked, else
/// its end clicked, both beside its groove face `gap`. A face in the gap says neither.
fn clicked<'a>(body: &Body, read: &PlateRead, gap: usize, picks: impl Iterator<Item = &'a Picked>) -> (Option<[f64; 3]>, Option<usize>) {
    let around = faces_beside(body, &[gap]);
    let mut end = None;
    for f in picks.flat_map(|p| faces_of(body, p)).filter(|f| around.contains(f)) {
        if let Some((_, n, ..)) = read.beside.iter().find(|c| c.0 == f) {
            return (Some(*n), None);
        }
        end = end.or(Some(f));
    }
    (None, end)
}

/// The faces the pick `p` on `body` names: the face, or the edge's two. None for a part found, not
/// picked.
pub(super) fn faces_of(body: &Body, p: &Picked) -> Vec<usize> {
    if p.at.is_none() {
        return Vec::new();
    }
    if !p.edge {
        return vec![p.index];
    }
    body.edge_faces_and_points().get(p.index).map(|(fs, _)| fs.iter().map(|&f| f as usize).collect()).unwrap_or_default()
}

fn normal(body: &Body, face: usize) -> Option<[f64; 3]> {
    body.face_plane_normal(face).ok().flatten().map(|n| n.value)
}

/// Whether the two plates' `sides` lie beside their groove faces `gaps` and look the same way.
fn agree(bodies: [&Body; 2], reads: &[PlateRead; 2], gaps: [usize; 2], sides: &[PlateSide; 2]) -> bool {
    let way = |k: usize| match (&sides[k].0[..], &sides[k].1[..]) {
        ([outer], [gap]) if *gap == gaps[k] && reads[k].beside.iter().any(|c| c.0 == *outer) => normal(bodies[k], *outer),
        _ => None,
    };
    way(0).zip(way(1)).is_some_and(|(n, m)| dot(n, m) > ALIKE)
}

/// Whether the end `face` of a plate, looking the way of `way`, is a short end: no longer than the gap
/// is deep from it, and not the top or the underside of a bar on edge, which is welded where it is
/// clicked.
fn short_end(body: &Body, face: usize, way: [f64; 3], read: &PlateRead, depth: f64) -> bool {
    let Some((_, off, _)) = read.flat.first() else { return false };
    let edges = body.edge_faces_and_points();
    let of_face = edges.iter().filter(|(fs, _)| fs.iter().any(|&f| f as usize == face));
    let long = span(of_face.flat_map(|(_, pts)| pts.iter().map(|p| dot([p.x, p.y, p.z], *off))));
    way[2].abs() < ALIKE && long <= depth
}

/// The normal of a plate's upper side; of a plate standing upright the one farther along X, else Y, as
/// [`super::plate`] takes a square gap's.
fn upper(read: &PlateRead) -> [f64; 3] {
    let [(_, n, _, p), (_, m, _, q), ..] = &read.beside[..] else { return [0.0, 0.0, 1.0] };
    match [2, 0, 1].into_iter().find(|&k| (p[k] - q[k]).abs() > 0.1) {
        Some(k) if q[k] > p[k] => *m,
        _ => *n,
    }
}

/// How far the deeper of the two plates' groove faces reaches along `way`.
fn reach(reads: &[PlateRead; 2], way: [f64; 3]) -> f64 {
    let deep = |read: &PlateRead| span(read.gap.iter().flat_map(|(_, pts)| pts.iter().map(|(p, _)| dot(*p, way))));
    deep(&reads[0]).max(deep(&reads[1]))
}

/// From the lowest of `levels` to the highest.
fn span(levels: impl Iterator<Item = f64>) -> f64 {
    let (lo, hi) = levels.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), l| (lo.min(l), hi.max(l)));
    hi - lo
}

/// The flat face of `body` beside its groove face `gap` that looks the way of `up`: not the floor of a notch in it.
fn side_alike(body: &Body, gap: usize, up: [f64; 3]) -> Option<usize> {
    let looks = faces_beside(body, &[gap]).into_iter().filter_map(|f| Some((f, dot(normal(body, f)?, up))));
    let notched = super::broken_seam::notch_faces(body, &body.edge_faces_and_points(), &[gap]);
    looks.filter(|(f, d)| *d > ALIKE && !notched.contains(f)).max_by(|x, y| x.1.total_cmp(&y.1)).map(|(f, _)| f)
}

/// The two plates' sides across from the ones that look the way of `up`, for a weld on the other side; where those
/// lie at two levels ([`opposite`]) the ones that look that way, told. `sides` where a plate has none that way.
fn across(bodies: [&Body; 2], gaps: [usize; 2], up: [f64; 3], sides: [PlateSide; 2]) -> ([PlateSide; 2], Option<WeldNote>) {
    let [Some(a), Some(b)] = [0, 1].map(|k| side_alike(bodies[k], gaps[k], up)) else { return (sides, None) };
    match opposite(bodies, gaps, [a, b], up) {
        Some(sides) => (sides, None),
        None => ([(vec![a], vec![gaps[0]]), (vec![b], vec![gaps[1]])], Some(no_level_back())),
    }
}

/// The two plates' sides across from their sides `near`, which look the way of `up`, beside their groove faces
/// `gaps`. `None` where those lie at two levels (a lid beside a wall; plates of two thicknesses with their tops
/// level, seen from the tops): farther apart than the thinner plate's half thickness, as [`super::groove_sides`]
/// has it for a groove's root.
fn opposite(bodies: [&Body; 2], gaps: [usize; 2], near: [usize; 2], up: [f64; 3]) -> Option<[PlateSide; 2]> {
    let side = |k: usize| {
        let far = side_alike(bodies[k], gaps[k], vscale(up, -1.0))?;
        let edges = bodies[k].edge_faces_and_points();
        // (where it meets the gap: a plate a little off flat lies at another level farther away)
        let level = |f: usize| {
            let at_gap = edges.iter().filter(|(fs, _)| [f, gaps[k]].iter().all(|&g| fs.contains(&(g as u32))));
            at_gap.flat_map(|(_, points)| points.iter().map(|p| dot(arr(*p), up))).reduce(f64::max)
        };
        let back = level(far)?;
        Some(((vec![far], vec![gaps[k]]), back, level(near[k])? - back))
    };
    let ((a, back_a, deep_a), (b, back_b, deep_b)) = (side(0)?, side(1)?);
    ((back_a - back_b).abs() <= 0.5 * deep_a.min(deep_b) + 0.1).then_some([a, b])
}

/// The skins of a round part beside its square end `gap`: each with whether it looks away from the part's axis
/// (a pipe's outside) or to it (its bore), and its radius there. None for an end that is no flat ring or disc.
fn skins(body: &Body, gap: usize) -> Vec<(usize, bool, f64)> {
    if body.planar_face(gap).is_none() {
        return Vec::new();
    }
    let edges = body.edge_faces_and_points();
    let rims = edges.iter().enumerate().filter(|(_, (fs, _))| fs.contains(&(gap as u32))).filter_map(|(e, (fs, points))| {
        let skin = fs.iter().map(|&f| f as usize).find(|&f| f != gap)?;
        Some((edge_circle(body, e)?, skin, arr(*points.first()?)))
    });
    let rims: Vec<_> = rims.collect();
    let Some((round, ..)) = rims.iter().max_by(|x, y| x.0.radius.total_cmp(&y.0.radius)) else { return Vec::new() };
    let (centre, axis) = (arr(round.center), arr(round.axis.vec()));
    let of_axis = rims.iter().filter(|(rim, ..)| {
        // (a bolt hole through a flange's face stands beside the axis)
        let off = from_axis(centre, axis, arr(rim.center));
        dot(off, off).sqrt() < TOUCH
    });
    of_axis
        .filter_map(|&(ref rim, skin, p)| {
            let (at, n) = on_face(body, skin, p, TOUCH)?;
            let away = dot(n, vunit(from_axis(centre, axis, at))?);
            (away.abs() > ALIKE).then_some((skin, away > 0.0, rim.radius))
        })
        .collect()
}

/// The sides of two round parts across from their `sides`, with groove faces `gaps`: the bores of two pipes for
/// their outsides, and the other way about. `clicked`: the skin clicked, if any, of each. `None` where one has no
/// bore, or its wall is much the thicker ([`opposite`]).
fn round_opposite(skins: &[Vec<(usize, bool, f64)>; 2], gaps: [usize; 2], clicked: [Option<usize>; 2]) -> Option<[PlateSide; 2]> {
    let looks = |k: usize| clicked[k].and_then(|c| skins[k].iter().find(|s| s.0 == c)).map(|s| s.1);
    // (no skin clicked: the outside is the arrow side)
    let out = looks(0).or_else(|| looks(1)).unwrap_or(true);
    let side = |k: usize| {
        let on = |out: bool| skins[k].iter().find(|s| s.1 == out);
        let (near, far) = (on(out)?, on(!out)?);
        Some(((vec![far.0], vec![gaps[k]]), (near.2 - far.2).abs()))
    };
    let ((a, da), (b, db)) = (side(0)?, side(1)?);
    (da.max(db) <= 1.5 * da.min(db) + 0.1).then_some([a, b])
}

/// The sides of two round parts read as the outside `outer` of one and the bore of the other, set to the skin `clicked`,
/// else to the outsides: the part found from one click showed either, by the order of its faces (W826). `None` where they
/// look one way, or a part has no skin that way.
fn round_alike(skins: &[Vec<(usize, bool, f64)>; 2], gaps: [usize; 2], outer: [usize; 2], clicked: [Option<usize>; 2]) -> Option<[PlateSide; 2]> {
    let away = |k: usize, face: Option<usize>| skins[k].iter().find(|s| Some(s.0) == face).map(|s| s.1);
    if away(0, Some(outer[0]))? == away(1, Some(outer[1]))? {
        return None;
    }
    let out = away(0, clicked[0]).or_else(|| away(1, clicked[1])).unwrap_or(true);
    let side = |k: usize| skins[k].iter().find(|s| s.1 == out).map(|s| (vec![s.0], vec![gaps[k]]));
    Some([side(0)?, side(1)?])
}

/// [`settled`] for round parts, and where the plates' ends touch, so that no gap is read between them: only outer
/// faces that look opposite ways, which no butt joint has, are set right, and the other side of the plates' sides
/// clicked is the one across from them.
fn touching(bodies: [&Body; 2], groove: &[Picked], pair: [usize; 2], sides: [PlateSide; 2], other_side: bool) -> ([PlateSide; 2], Option<WeldNote>) {
    let one = |(outer, gap): &PlateSide| match (&outer[..], &gap[..]) {
        ([outer], [gap]) => Some((*outer, *gap)),
        _ => None,
    };
    let Some(((oa, ga), (ob, gb))) = one(&sides[0]).zip(one(&sides[1])) else { return (sides, None) };
    let named = |k: usize, outer: usize| groove.iter().any(|p| p.part == pair[k] && faces_of(bodies[k], p).contains(&outer));
    let Some((n, m)) = normal(bodies[0], oa).zip(normal(bodies[1], ob)) else {
        let round = [skins(bodies[0], ga), skins(bodies[1], gb)];
        if round.iter().any(Vec::is_empty) {
            return (sides, None);
        }
        let clicked = [named(0, oa).then_some(oa), named(1, ob).then_some(ob)];
        if !other_side {
            return (round_alike(&round, [ga, gb], [oa, ob], clicked).unwrap_or(sides), None);
        }
        return match round_opposite(&round, [ga, gb], clicked) {
            Some(found) => (found, None),
            None => (sides, Some(no_level_back())),
        };
    };
    if other_side && dot(n, m) > ALIKE && (named(0, oa) || named(1, ob)) {
        return across(bodies, [ga, gb], n, sides);
    }
    // (a thick bar's mitre, longer across its top than up its corner: the bars' outer sides, larger than their tops, look round
    // that corner, which no butt joint's do; it is welded on the top and below, as a flat bar's is, FT11)
    let square = || {
        let beside = faces_beside(bodies[0], &[ga]).into_iter().filter(|&f| square_beside(bodies[0], ga, f));
        let upper = |n: &[f64; 3]| [2, 0, 1].into_iter().map(|k| n[k]).find(|v| v.abs() > 0.1).is_some_and(|v| v > 0.0);
        beside.filter_map(|f| normal(bodies[0], f)).find(upper)
    };
    let top = if dot(n, m).abs() <= ALIKE && flat_side_longer(bodies[0], ga) { square() } else { None };
    if dot(n, m) > -ALIKE && top.is_none() {
        return (sides, None);
    }
    let up = match (named(0, oa), named(1, ob)) {
        (true, true) => return (sides, None),
        (true, false) => n,
        (false, true) => m,
        (false, false) if top.is_some() => top.unwrap_or(n),
        // (neither clicked: the upper one)
        (false, false) => match [2, 0, 1].into_iter().find(|&k| n[k].abs() > 0.1) {
            Some(k) if n[k] < 0.0 => m,
            _ => n,
        },
    };
    if other_side {
        return across(bodies, [ga, gb], up, sides);
    }
    match (side_alike(bodies[0], ga, up), side_alike(bodies[1], gb, up)) {
        (Some(a), Some(b)) => ([(vec![a], vec![ga]), (vec![b], vec![gb])], None),
        _ => (sides, None),
    }
}
