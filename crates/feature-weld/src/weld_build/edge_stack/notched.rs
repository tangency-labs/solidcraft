//! Lengths on an edge weld, or on a weld along a mitre's seam, whose joint a notch cuts in pieces with ends of their own:
//! one row along the whole joint, evenly spaced, and what lies over the notch left out ("Runs on", AlexanderMech, 24 Dec
//! 2026). A fillet has the same ([`crate::weld_build::meant::row_past_notch`]), and a groove, a seam and tacks lay theirs
//! so themselves ([`crate::weld_build::broken_seam`], [`crate::weld_build::seam_openings`],
//! [`crate::weld_build::tack_paths`]). A weld without lengths stays on the piece clicked, the others told.
//!
//! shortcut: straight pieces in one line; upgrade when a notch in a round end, in a mitre's seam round a bend or in the edge
//! of a step is welded in lengths.

use solidcraft_kernel::{Body, EdgeCurveKind, affine};

use super::{BuiltWeld, FoundJoint, JointKind, Picked, Result, TOUCH, WeldNotice, caps, edge_not_picked, faces_of, in_line, not_picked};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_build::{
    arr, find_joints, joints_between, lengths, let_in, mitre, mitre_picked, openings, picked, run_length, slot_of, slots, to_segment, touching_mitre,
};
use crate::weld_joints::{DEFAULT_REACH_MM, PartFace};
use crate::weld_mitre::{seam_beside, seam_is_ring};

/// The joints an edge weld, or a weld on a mitre's seam, is laid on, and their pieces past a notch.
pub(crate) struct Row {
    /// The joints picked.
    pub(crate) own: Vec<FoundJoint>,
    /// The pieces in line with one of them past a notch that nobody picked.
    pub(crate) past: Vec<Past>,
    /// Where the piece picked is clicked past its end (a face that runs on beside the notch): that click on the piece.
    strays: Vec<(&'static str, WeldPick)>,
    /// On a mitre: the cut faces (part, face) of the joints of `own` after the first, and whether on its inside seam.
    also: Vec<(Cuts, bool)>,
    mitre: bool,
}

type Cuts = [(usize, usize); 2];

/// A piece of a joint past a notch that nobody picked.
pub(crate) struct Past {
    /// The picks that name it, each with its group.
    picks: Vec<(&'static str, WeldPick)>,
    pub(crate) run: [[f64; 3]; 2],
}

impl Past {
    /// `s` with this piece picked instead of its own.
    pub(crate) fn alone(&self, s: &WeldSettings) -> WeldSettings {
        let mut one = s.clone();
        one.picks.retain(|group, _| group == "start");
        self.added(&mut one);
        one
    }

    fn added(&self, s: &mut WeldSettings) {
        add(s, &self.picks);
    }
}

fn add(s: &mut WeldSettings, picks: &[(&'static str, WeldPick)]) {
    for (group, pick) in picks {
        s.picks.entry((*group).to_owned()).or_default().push(pick.clone());
    }
}

impl Row {
    /// Whether it lies on a mitre's seam that a notch cuts: its builder lays one piece at a time.
    pub(crate) fn on_mitre(&self) -> bool {
        self.mitre && self.own.len() + self.past.len() > 1
    }

    /// What the user is told of the pieces nobody picked.
    pub(crate) fn told(&self) -> Option<WeldNotice> {
        let bare: Vec<[[f64; 3]; 2]> = self.past.iter().map(|past| past.run).collect();
        if self.mitre { edge_not_picked(&bare) } else { not_picked(&bare) }
    }
}

/// The edge weld `s`, laid in lengths, with the pieces of its joints past a notch picked too, for the build alone; `None`
/// where there are none, and on a mitre's seam ([`Row::on_mitre`]). `None` too where the picks added do not name them all:
/// the weld it gives never has a piece left to pick, or this would be asked for ever.
pub(crate) fn all_picked(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<WeldSettings> {
    let on = row(s, parts).filter(|on| !on.mitre && !on.past.is_empty())?;
    let mut all = s.clone();
    on.past.iter().for_each(|past| past.added(&mut all));
    add(&mut all, &on.strays);
    row(&all, parts).is_some_and(|on| on.past.is_empty()).then_some(all)
}

/// The joints of the weld `s` with their pieces past a notch. `None` for a weld read by itself on each side, all around or
/// on a stretch of its joint, and for any but an edge weld and one on a mitre's seam.
pub(crate) fn row(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Row> {
    let one = s.path.is_none() && s.sides_apart().is_none() && !s.all_around && s.stretch.is_none() && s.contact.is_none();
    if !one || !matches!(s.weld_type.as_str(), "butt" | "edge") {
        return None;
    }
    let far = s.side == "other" && !s.both_sides;
    if s.weld_type == "butt" {
        let groove = picked(s, "groove", parts).ok()?;
        return on_seam(parts, mitre::butt_seam(&groove, parts)?, far, "groove", &groove);
    }
    match mitre_picked(s, parts) {
        Some((cuts, inside)) => on_seam(parts, (cuts, inside.unwrap_or(false)), far, "line", &picked(s, "line", parts).ok()?),
        None => on_ends(s, parts),
    }
}

/// `built`, the weld `s` on the first piece of a mitre's seam picked, with its beads on the pieces past a notch whose edges
/// are picked too.
pub(crate) fn pieces_too(s: &WeldSettings, parts: &[(&str, &Body)], mut built: BuiltWeld) -> Result<BuiltWeld> {
    for (cuts, inside) in row(s, parts).map_or(Vec::new(), |row| row.also) {
        let more = mitre::with_root(s, parts, cuts, inside != (s.side == "other"), mitre::sides(s, parts, cuts, inside, &[])?);
        built.bodies.extend(more.bodies);
        for notice in more.notices {
            // (the run of the first is the weld's, as with that one picked alone)
            if !matches!(notice, WeldNotice::PathRun { .. }) && !built.notices.contains(&notice) {
                built.notices.push(notice);
            }
        }
    }
    Ok(built)
}

/// A joint an edge weld is laid on: its two parts, its run, and the sheets' ends (part, face) it lies over.
struct Laid {
    parts: [usize; 2],
    joint: FoundJoint,
    ends: Vec<(usize, usize)>,
}

/// The joints of the edge weld `s`, picked at `tops`, in the order its builder reads them.
fn laid(s: &WeldSettings, parts: &[(&str, &Body)], tops: &[Picked]) -> Option<Vec<Laid>> {
    // (round a slot, or a lid let in, it is one closed cap)
    if !slots::slots_of(parts, tops, slot_of).0.is_empty() || let_in::capped(s, parts, tops).is_some() {
        return None;
    }
    if let Some(caps) = caps(s, parts, tops) {
        return Some(caps.iter().map(|cap| Laid { parts: cap.pair(), joint: cap.seam().clone(), ends: cap.sheets.clone() }).collect());
    }
    let (_, joints, order) = joints_between(s, parts, Some(JointKind::Flush), "an edge weld joins two plates").ok()?;
    let ends = |joint: &FoundJoint| joint.faces.map(|f| (order[usize::from(f.part != 0)], f.face)).to_vec();
    Some(joints.into_iter().map(|joint| Laid { parts: order, ends: ends(&joint), joint }).collect())
}

/// [`row`] of an edge weld along sheets' flush ends.
fn on_ends(s: &WeldSettings, parts: &[(&str, &Body)]) -> Option<Row> {
    let mut tops: Vec<(&'static str, Picked)> = Vec::new();
    for group in ["line", "area"] {
        tops.extend(picked(s, group, parts).ok()?.into_iter().map(|p| (group, p)));
    }
    let laid = laid(s, parts, &tops.iter().map(|top| top.1).collect::<Vec<Picked>>())?;
    let straight = |j: &FoundJoint| j.kind == JointKind::Flush && j.arc.is_none();
    // which of the joints the pick `p` names: the nearest along one of its faces
    let named = |p: &Picked| -> Option<usize> {
        let (q, faces) = (p.at?, faces_of(parts[p.part].1, p));
        let on = |one: &Laid| one.ends.iter().any(|&(part, face)| part == p.part && faces.contains(&face));
        let near = laid.iter().enumerate().filter(|(_, one)| on(one));
        near.min_by(|a, b| to_segment(q, a.1.joint.path).total_cmp(&to_segment(q, b.1.joint.path))).map(|(i, _)| i)
    };
    let mut past: Vec<Past> = Vec::new();
    for (i, own) in laid.iter().enumerate().filter(|(_, one)| straight(&one.joint)) {
        let Ok(joints) = find_joints(own.parts.map(|part| parts[part].1), DEFAULT_REACH_MM) else { continue };
        for piece in joints.iter().filter(|j| straight(j) && in_line(&own.joint, j)) {
            let middle = openings::between(piece.path, 0.5);
            let known = laid.iter().map(|one| one.joint.path).chain(past.iter().map(|one| one.run)).any(|run| to_segment(middle, run) <= TOUCH);
            if known || goes_off(&own.joint, piece, &laid) {
                continue;
            }
            let of_own = tops.iter().filter(|(_, p)| named(p) == Some(i));
            let picks: Vec<(&'static str, WeldPick)> =
                of_own.filter_map(|(group, p)| Some((*group, moved(p, own.joint.path, middle, parts)?))).collect();
            if !picks.is_empty() {
                past.push(Past { picks, run: piece.path });
            }
        }
    }
    let stray = |(group, p): &(&'static str, Picked)| {
        let on = laid[named(p).filter(|_| !p.edge)?].joint.path;
        let off = !(0.0..=1.0).contains(&place(on, p.at?));
        if off { Some((*group, moved(p, on, openings::between(on, 0.5), parts)?)) } else { None }
    };
    let strays = if past.is_empty() { Vec::new() } else { tops.iter().filter_map(stray).collect() };
    Some(Row { own: laid.into_iter().map(|one| one.joint).collect(), past, strays, also: Vec::new(), mitre: false })
}

/// Whether another of the joints `laid` ends at the notch between `own` and `piece`: the weld runs on inside it, and the
/// piece beyond was left out on purpose.
fn goes_off(own: &FoundJoint, piece: &FoundJoint, laid: &[Laid]) -> bool {
    let lines = openings::lines(&openings::runs(&[own.clone(), piece.clone()]));
    let Some([a, b]) = lines.first().map(Vec::as_slice) else { return false };
    let ends = laid.iter().filter(|one| !in_line(own, &one.joint)).flat_map(|one| one.joint.path);
    let at: Vec<[f64; 3]> = ends.collect();
    [a[1], b[0]].into_iter().any(|end| at.iter().any(|&p| to_segment(p, [end; 2]) <= TOUCH))
}

/// The pick `p` of the joint along `own`, moved along it to `to`: as far beside the joint, on what lies there of its part.
fn moved(p: &Picked, own: [[f64; 3]; 2], to: [f64; 3], parts: &[(&str, &Body)]) -> Option<WeldPick> {
    let &(name, body) = parts.get(p.part)?;
    let q = p.at?;
    let at = affine::parallelogram_point(q, to, openings::between(own, place(own, q)), 1.0, -1.0);
    let index = if p.edge { body.nearest_edge(at.into(), TOUCH).ok()??.0 } else { body.face_within(at.into(), TOUCH).ok()?? };
    Some(pick(name, index, at, p.edge))
}

/// How far along `run` the point `p` lies, as a fraction of it.
fn place(run: [[f64; 3]; 2], p: [f64; 3]) -> f64 {
    let [a, b] = run;
    let way = affine::translated_point(b, a.map(|v| -v));
    affine::distance_along(a, way, p) / affine::distance_along(a, way, b)
}

fn pick(name: &str, index: usize, at: [f64; 3], edge: bool) -> WeldPick {
    let (edge, face) = if edge { (Some(at), None) } else { (None, Some(at)) };
    WeldPick { point: None, edge, face, body: Some(name.to_owned()), index: Some(index), name: None, from_edges: None, source: None }
}

/// [`row`] on the seam of the mitre between `cuts`, the inside one or not: a notch through it leaves each part's cut face in
/// pieces of one plane. Its edge among `picks` names a piece too, a face does not: the parts' sides may run on beside the
/// notch. The joints lie where the beads do, with `far` on the seam behind. `None` for a seam that is no one straight edge.
fn on_seam(parts: &[(&str, &Body)], (cuts, inside): (Cuts, bool), far: bool, group: &'static str, picks: &[Picked]) -> Option<Row> {
    let [(a, f), (b, g)] = cuts;
    let (one, two) = (parts[a].1, parts[b].1);
    let level = |body: &Body, face: usize| -> Vec<usize> {
        let others: Vec<usize> = (0..body.face_count()).filter(|&other| other != face).collect();
        std::iter::once(face).chain(body.faces_flush_with(face, &others).unwrap_or_default()).collect()
    };
    let (ones, twos) = (level(one, f), level(two, g));
    // (most mitres end here)
    if (ones.len() < 2 && twos.len() < 2) || seam_is_ring(one, f) {
        return None;
    }
    // the edge of a cut face along the inside seam, or the outside one
    let edge = |body: &Body, face: usize, inside: bool| -> Option<(usize, [[f64; 3]; 2])> {
        let edges = body.edge_faces_and_points();
        let along = |faces: &[u32]| {
            let skin = faces.iter().map(|&other| other as usize).find(|&other| other != face);
            faces.contains(&(face as u32)) && skin.is_some_and(|skin| seam_beside(body, face, skin) == Some(inside))
        };
        let found: Vec<usize> = (0..edges.len()).filter(|&e| along(&edges[e].0)).collect();
        let &[e] = &found[..] else { return None };
        let points = &edges[e].1;
        matches!(body.edge_curve_kind(e), EdgeCurveKind::Line).then_some((e, [arr(*points.first()?), arr(*points.last()?)]))
    };
    // where two cut faces meet along the seam: the first one's run, no farther than the other's
    let meet = |on: [[f64; 3]; 2], by: [[f64; 3]; 2]| {
        let [s, e] = by.map(|p| place(on, p));
        let (from, to) = (s.min(e).max(0.0), s.max(e).min(1.0));
        ((to - from) * run_length(on) > TOUCH).then(|| [from, to].map(|t| openings::between(on, t)))
    };
    // each one's edge there, and its run on it
    let meeting = |face: usize, mate: usize, inside: bool| {
        let ((e, on), (other, by)) = (edge(one, face, inside)?, edge(two, mate, inside)?);
        Some([(e, meet(on, by)?), (other, meet(by, on)?)])
    };
    let seam = |run: [[f64; 3]; 2], e: usize| FoundJoint {
        kind: JointKind::Flush,
        faces: [PartFace { part: 0, face: f }, PartFace { part: 1, face: g }],
        edge: (0, e),
        path: run,
        arc: None,
        gap: [0.0; 2],
        air: [0.0; 3],
    };
    let laid = |face: usize, mate: usize| meeting(face, mate, inside != far).map(|[(e, run), _]| seam(run, e));
    let [(e, run), _] = meeting(f, g, inside)?;
    let clicked = seam(run, e);
    let (mut own, mut also) = (vec![laid(f, g)?], Vec::new());
    let mut past: Vec<Past> = Vec::new();
    for &face in &ones {
        for &mate in twos.iter().filter(|&&mate| (face, mate) != (f, g) && touching_mitre(one, face, two, mate)) {
            let (Some([(e, run), (other, by)]), Some(lies)) = (meeting(face, mate, inside), laid(face, mate)) else { continue };
            // (in one line with the seam picked: two flanges side by side are two seams)
            if openings::lines(&openings::runs(&[clicked.clone(), seam(run, e)])).len() != 1 {
                continue;
            }
            // (as near as the edge weld on a mitre reads which of its edges the first bead lies on)
            if picks.iter().any(|p| p.edge && p.at.is_some_and(|q| to_segment(q, run) <= lengths::ALONG)) {
                own.push(lies);
                also.push(([(a, face), (b, mate)], inside));
                continue;
            }
            // named by the cut face that is in pieces: the other one may be whole, and names the piece nearest its corners
            let name = if ones.len() > 1 {
                pick(parts[a].0, e, openings::between(run, 0.5), true)
            } else {
                pick(parts[b].0, other, openings::between(by, 0.5), true)
            };
            past.push(Past { picks: vec![(group, name)], run: lies.path });
        }
    }
    // (cut faces in pieces that are not the same on both parts: which two a pick names is not known)
    let found = also.len() + past.len();
    (found < ones.len().max(twos.len())).then_some(Row { own, past, strays: Vec::new(), also, mitre: true })
}
