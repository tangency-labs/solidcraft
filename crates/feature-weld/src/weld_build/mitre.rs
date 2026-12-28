//! Edge and butt welds on a touching mitre: which of its seams the picks lie on, both sides, and an
//! edge weld's shaped ends.

use super::{
    BuiltWeld, Picked, Result, WeldNotice, edge_end_of, edge_seam, end_shapes, groove_name, half_name, mitre_bead, mitre_face, mitre_of,
    mitre_picked, named, picked, touching_mitre, within_gap,
};
use crate::weld::WeldSettings;
use crate::weld_edge::EdgeEnd;
use crate::weld_mitre::{flat_side_longer, knee, mitre_gap, seam_beside, seam_is_ring, shaped_ends, side_across, square_beside};
use solidcraft_kernel::Body;

/// The cut faces of a mitre's two parts, each (part, face).
type Cuts = [(usize, usize); 2];

/// Whether picks (part, record index, whether an edge, the point) lie on a touching mitre's seam: for
/// the Weld panel, which offers no concave face there. Between the two walls of one part too (W618b).
pub fn on_mitre(parts: &[(&str, &Body)], picks: &[(&str, usize, bool, [f64; 3])], butt: bool) -> bool {
    let read: Vec<Picked> = picks
        .iter()
        .filter_map(|&(name, index, edge, at)| Some(Picked { part: parts.iter().position(|(n, _)| *n == name)?, index, at: Some(at), edge }))
        .collect();
    let two = if butt {
        butt_seam(&read, parts).is_some() || super::leaning::Joint::of(&read, parts).is_some()
    } else {
        edge_picked(&read, parts).is_some()
    };
    two || super::folded::on_mitre(&read, parts)
}

/// The mitre an edge weld's picks lie on, and the seam they mean: a flange's edge along the cut, which
/// meets it square, belongs to the seam its face runs on into round the bend, as the face itself does
/// (B4-6, B4-7: the edge builder read the flange's stack up through the upright). Between the halves
/// of one part as [`edge_seam`] tells it (SM13). `None` on a flat frame's cut faces alone: the edge builder's,
/// which lays its top, as a butt weld does ([`butt_seam`]).
pub(super) fn edge_picked(picks: &[Picked], parts: &[(&str, &Body)]) -> Option<(Cuts, Option<bool>)> {
    let on = |a: &Body, f: usize, g: usize, edge: bool| seam_beside(a, f, g).or_else(|| edge_seam(a, f, g, edge));
    let found = mitre_of(picks, parts, &[], &on)?;
    if one_part(parts, found.0) {
        return mitre_of(picks, parts, &[], &edge_seam);
    }
    let (cuts, seam) = found;
    let [(a, f), _] = cuts;
    if seam.is_none() && flat_side_longer(parts[a].1, f) {
        // (another pick may still name a seam)
        let others: Vec<Picked> = picks.iter().filter(|p| p.edge || !cuts.contains(&(p.part, p.index))).copied().collect();
        return mitre_of(&others, parts, &[], &on);
    }
    Some(found)
}

/// The mitre whose seam a butt weld's picks lie on, and whether that is its inside one: the seam
/// clicked, or that its face or edge runs on into round a bend (SM45), as an edge weld's; the outside
/// one for a cut face itself. `None` on a flat frame's top, square to the cut (B23-5): a groove weld's.
/// (Between the halves of one part too, but for a slit longer across its top, a folded box's return flanges, SM13.)
pub(super) fn butt_seam(groove: &[Picked], parts: &[(&str, &Body)]) -> Option<(Cuts, bool)> {
    let clicked: Vec<Picked> = groove.iter().filter(|p| p.at.is_some()).copied().collect();
    let pair = named(&[&clicked]);
    let among: &[usize] = if pair.len() > 1 { &pair } else { &[] };
    let (cuts, seam) =
        mitre_of(&clicked, parts, among, &|a: &Body, f, g, _| seam_beside(a, f, g)).or_else(|| knee_from_end(&clicked, parts, among))?;
    let [(a, f), (b, g)] = cuts;
    // (a leaning plate's end on another's face is cut at a slant on its own side only: no mitre, but on
    // another's end it is a knee, whose seams take the same bead)
    // (faces that touch between two halves are where the part was cut in two, no ends of its walls)
    let no_corner = || flat_side_longer(parts[a].1, f) || mitre_gap(parts[a].1, f, parts[b].1, g).is_none_or(|gap| gap < 1e-3);
    if (one_part(parts, cuts) && no_corner()) || !(touching_mitre(parts[b].1, g, parts[a].1, f) || knee(parts[a].1, f, parts[b].1, g).is_some()) {
        return None;
    }
    // (a hopper's walls all lean the same way, and are read one by one: [`super::leaning`], W590)
    if crate::weld_mitre::hopper_end(parts[a].1, f) {
        return None;
    }
    // (a cut face clicked first says nothing of the seam: another pick may)
    let named = |p: &Picked| mitre_of(std::slice::from_ref(p), parts, among, &|a: &Body, f, g, _| seam_beside(a, f, g))?.1;
    match seam.or_else(|| clicked.iter().find_map(named)) {
        Some(inside) => Some((cuts, inside)),
        None => (!flat_side_longer(parts[a].1, f)).then_some((cuts, false)),
    }
}

/// [`mitre_of`] for picks on the square end of a [`knee`], or on a skin beside it.
fn knee_from_end(picks: &[Picked], parts: &[(&str, &Body)], among: &[usize]) -> Option<(Cuts, Option<bool>)> {
    picks.iter().find_map(|p| {
        let b = parts[p.part].1;
        let edges = b.edge_faces_and_points();
        let named: Vec<usize> =
            if p.edge { edges.get(p.index).map_or(Vec::new(), |(fs, _)| fs.iter().map(|&f| f as usize).collect()) } else { vec![p.index] };
        let mut ends = named.clone();
        if !p.edge {
            ends.extend(super::faces_beside(b, &named));
        }
        let near = |i: usize, a: &Body| i != p.part && (among.is_empty() || among.contains(&i)) && !crate::weld_mitre::too_far(a, b);
        let others = parts.iter().enumerate().filter(|&(i, &(_, a))| near(i, a));
        others.flat_map(|(i, (_, a))| (0..a.face_count()).map(move |f| (i, *a, f))).find_map(|(i, a, f)| {
            ends.iter().find_map(|&g| {
                let skins = knee(a, f, b, g)?;
                // the end itself clicked names no seam; a face beside it on neither skin is no pick of the knee
                let seam = if !p.edge && p.index == g { None } else { Some(skins.iter().position(|s| named.contains(s))? == 1) };
                Some(([(i, f), (p.part, g)], seam))
            })
        })
    })
}

/// Whether the butt weld `s` is laid on a mitre's seam ([`butt_seam`]): in a square groove, its cut
/// faces are the plates' whole ends there (B4-U8).
pub(super) fn square_on_seam(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    picked(s, "groove", parts).is_ok_and(|groove| butt_seam(&groove, parts).is_some())
}

/// Whether the butt weld `s` is picked on a flat frame's top or underside, along a mitre. Asked where
/// the plates show no groove: their cut faces touch, so neither stands open to the other (B4-U8).
pub(super) fn square_on_top(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let Ok(groove) = picked(s, "groove", parts) else { return false };
    let clicked: Vec<Picked> = groove.into_iter().filter(|p| p.at.is_some()).collect();
    mitre_of(&clicked, parts, &[], &|a: &Body, f, g, _| square_beside(a, f, g).then_some(false))
        .is_some_and(|([(a, f), (b, g)], _)| touching_mitre(parts[b].1, g, parts[a].1, f))
}

/// Whether a butt weld's picks lie beside the mitre's cut faces `cuts` on a side square to them, a
/// flat frame's top: its bead lies there, not on the outside seam. So does the fill of the slit between one
/// part's two return flanges (SM13), whose outside seam is only their thickness long.
pub(super) fn beside_seam(groove: &[Picked], parts: &[(&str, &Body)], cuts: Cuts) -> bool {
    let [(a, f), _] = cuts;
    (!one_part(parts, cuts) || flat_side_longer(parts[a].1, f))
        && groove.iter().filter(|p| p.at.is_some()).any(|p| {
            let Some(&(part, cut)) = cuts.iter().find(|c| c.0 == p.part) else { return false };
            let body = parts[part].1;
            if !p.edge {
                return if p.index == cut { flat_side_longer(body, cut) } else { square_beside(body, cut, p.index) };
            }
            let edges = body.edge_faces_and_points();
            edges.get(p.index).is_some_and(|(faces, _)| {
                faces.iter().any(|&f| f as usize == cut) && faces.iter().any(|&f| f as usize != cut && square_beside(body, cut, f as usize))
            })
        })
}

/// Whether the parts of `cuts` are the two halves of one part.
fn one_part(parts: &[(&str, &Body)], cuts: Cuts) -> bool {
    let whole = |i: usize| (1..=2).find_map(|k| parts[i].0.strip_suffix(half_name("", k).as_str()));
    whole(cuts[0].0).is_some_and(|name| whole(cuts[1].0) == Some(name))
}

/// The butt weld `s` where its picks lie on a mitre's seam ([`butt_seam`]); `None` for any other.
pub(super) fn butt_on_seam(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Result<BuiltWeld>> {
    let groove = picked(s, "groove", parts).ok()?;
    let (cuts, inside) = butt_seam(&groove, parts)?;
    // (which side of a box section a stretch of the weld lies on)
    let on: Vec<[f64; 3]> = groove.iter().filter(|_| s.stretch.is_some()).filter_map(|p| p.at).collect();
    Some(
        within_gap(s, cuts.map(|(part, _)| parts[part].1), groove_name(s))
            .and_then(|()| sides(s, parts, cuts, inside, &on))
            .map(|built| with_root(s, parts, cuts, inside != (s.side == "other"), built)),
    )
}

/// The beads of `s` on the mitre between `cuts`: the arrow side's on the seam picked (`inside` or
/// not), the other side's on the opposite one, or both. `on` as [`mitre_bead`] takes it.
pub(super) fn sides(s: &WeldSettings, parts: &[(&str, &Body)], cuts: Cuts, inside: bool, on: &[[f64; 3]]) -> Result<BuiltWeld> {
    if !s.both_sides {
        return ended(s, parts, cuts, inside != (s.side == "other"), on);
    }
    let mut outside = ended(s, parts, cuts, false, on)?;
    // (a ring is both seams: laid once, no side left to tell of)
    let [(a, f), (b, g)] = cuts;
    if !seam_is_ring(parts[a].1, f) {
        let mut inside = ended(s, parts, cuts, true, on)?;
        inside.notices.retain(|n| !outside.notices.contains(n));
        // (each bead fills the gap between the cut faces: its metal counts once)
        let apart = mitre_gap(parts[a].1, f, parts[b].1, g).is_some_and(|gap| gap > 1e-3);
        super::beads_added(&mut outside, Ok(inside), apart);
    } else if s.stretch.is_some() {
        // (but on a stretch of a sharp box section's, beside a part standing on it, the side across has a bead of its own)
        let (body, picked) = (parts[a].1, on.first().copied());
        let middle = |body: &Body| body.exact_bounds().ok().map(|b| [b.min, b.max].map(|p| [p.x, p.y, p.z]));
        let near = picked.or_else(|| outside.bodies.first().and_then(middle).map(|[p, q]| std::array::from_fn(|i| p[i].midpoint(q[i]))));
        if let Some(across) = near.and_then(|q| side_across(body, f, q)) {
            let mut far = ended(s, parts, cuts, true, &[across])?;
            far.notices.retain(|n| !outside.notices.contains(n));
            let apart = mitre_gap(body, f, parts[b].1, g).is_some_and(|gap| gap > 1e-3);
            super::beads_added(&mut outside, Ok(far), apart);
        }
    }
    Ok(outside)
}

/// [`mitre_bead`] with an edge weld's ends as asked; square, and said so, where they are not cut. (A
/// butt weld has no end shapes.)
fn ended(s: &WeldSettings, parts: &[(&str, &Body)], cuts: Cuts, inside: bool, on: &[[f64; 3]]) -> Result<BuiltWeld> {
    let picks = cuts.map(|(part, face)| (parts[part].1, face));
    let mut built = mitre_bead(s, picks, inside, on)?;
    let ends = end_shapes(s).map(edge_end_of);
    if s.weld_type != "edge" || ends == [EdgeEnd::Square; 2] {
        return Ok(built);
    }
    let start = picked(s, "start", parts)?.first().and_then(|p| p.at);
    match shaped_ends(&built.bodies, picks, mitre_face(s)?, inside, on, ends, start) {
        Ok(bodies) => built.bodies = bodies,
        Err(why) => built.notices.push(WeldNotice::Curved(format!("the bead's ends are left square: {why}"))),
    }
    Ok(built)
}

/// `built`, the butt weld `s` on the seam `inside` of the mitre between `cuts`, with the backing run asked for on the
/// back of it, the other seam (W613); or what becomes of the root there, never laid elsewhere (W117).
pub(super) fn with_root(s: &WeldSettings, parts: &[(&str, &Body)], cuts: Cuts, inside: bool, mut built: BuiltWeld) -> BuiltWeld {
    let why = match s.root.as_str() {
        "melt_through" | "backing_run" if cuts.iter().any(|&(part, face)| crate::weld_mitre::back_inside(parts[part].1, face)) => {
            super::NO_MITRE_BACK
        }
        // (as between plates, the other side's weld takes the place of a root)
        "melt_through" | "backing_run" if s.both_sides => super::BOTH_WELDS_THE_BACK,
        "melt_through" => super::MITRE_ROOT_NOT_DRAWN,
        "backing_run" => {
            let picks = cuts.map(|(part, face)| (parts[part].1, face));
            let face = mitre_face(s).and_then(|front| Ok(crate::weld_mitre::back_face(front, picks, !inside)?));
            match face.and_then(|face| Ok(super::mitre_told(s, crate::weld_mitre::mitre_weld(picks, face, !inside, &[])?))) {
                Ok(mut run) => {
                    // (the weld's path is the one of its first bead)
                    run.notices.retain(|n| !matches!(n, WeldNotice::PathRun { .. }) && !built.notices.contains(n));
                    // (across a gap each bead fills it: its metal counts once)
                    let [(a, f), (b, g)] = picks;
                    super::beads_added(&mut built, Ok(run), mitre_gap(a, f, b, g).is_some_and(|gap| gap > 1e-3));
                }
                Err(why) => built.notices.push(WeldNotice::Curved(format!("The backing run is not drawn: {}", super::in_plain_words(&why)))),
            }
            return built;
        }
        _ => return built,
    };
    built.notices.push(WeldNotice::Curved(why.to_owned()));
    built
}

/// Of the whole beads `bodies` of the butt weld `s` on the mitre between `cuts` those its path is read along: not the
/// backing run, whose own seam round a bend is shorter or longer.
pub(super) fn first_beads<'a>(s: &WeldSettings, parts: &[(&str, &Body)], cuts: Cuts, bodies: &'a [Body]) -> &'a [Body] {
    let backed = !s.both_sides && s.root == "backing_run" && !cuts.iter().any(|&(part, face)| crate::weld_mitre::back_inside(parts[part].1, face));
    bodies.get(..1).filter(|_| backed).unwrap_or(bodies)
}

/// Whether the weld `s` lies on a mitre whose seam closes on itself: both its sides are that seam.
pub(super) fn one_ring(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    let cuts = match s.weld_type.as_str() {
        "edge" => mitre_picked(s, parts).map(|(cuts, _)| cuts),
        "butt" => picked(s, "groove", parts).ok().and_then(|groove| butt_seam(&groove, parts)).map(|(cuts, _)| cuts),
        _ => None,
    };
    cuts.is_some_and(|[(part, face), _]| seam_is_ring(parts[part].1, face))
}
