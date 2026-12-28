//! A joint of lines and arcs whose groove changes on a flange (W25): a sheet whose end steps along the flange
//! (Q271) or is cut there at a slant (Q270), and a groove face the cuts across a bent joint do not read on a
//! flange (a J or a U). Each flange is a straight joint of its own, built as one ([`groove_weld_over`]), and
//! each bend keeps one section, swept round it.

use solidcraft_kernel::{Body, FillOptions};

use super::{
    BentPick, BentRefusal, GrooveRefusal, JointPart, Result, Toe, WeldNote, back_run_of, filled_over, line_or_arc, middle, swept_along, through,
    toe_edges, toe_section_on, weld_note,
};
use crate::weld_groove::{GroovePick, HighLow, Stretch, groove_weld_over, joint_length, stepped};
use crate::weld_inspected::Prepared;

/// A groove weld built flange by flange and bend by bend.
pub(crate) struct ByFaces {
    /// A flange's or a bend's bead each, one for each stretch of a flange whose groove steps.
    pub(crate) bodies: Vec<Body>,
    pub(crate) notes: Vec<WeldNote>,
    /// The sheets standing off each other, where they do so most.
    pub(crate) offset: Option<HighLow>,
    /// Whether every one is filled through to the far side of the sheets.
    pub(crate) through: bool,
    /// The groove as it is cut on each of them (W70).
    pub(crate) prepared: Vec<Prepared>,
    /// The backing run on the back of each, where asked for and the groove is cut from the weld's side only (W97).
    pub(crate) behind: Vec<Body>,
    /// Whether one of them has no flat, free place there.
    pub(crate) bare: bool,
}

/// One of a part's outer faces and the groove faces on its stretch of the joint.
type Side = (usize, Vec<usize>);

/// The weld between `picks` (as [`super::bent_groove_weld`] takes them), each flange and each bend of the first
/// one's outer faces built by itself; `behind`: with their backing runs.
///
/// # Errors
/// [`BentRefusal::NoSection`] where a stretch of the joint shows no groove faces on both parts; as [`sides`]'s;
/// [`GrooveRefusal::RootOpeningPastLimit`] where a whole flange stands too far off; as
/// [`super::bent_groove_weld`]'s for a bend and [`groove_weld_over`]'s for a flange.
pub(crate) fn bent_groove_by_faces(picks: [&BentPick<'_>; 2], options: &FillOptions, behind: bool) -> Result<ByFaces> {
    let [left, right] = picks;
    if through(left) || left.outer.is_empty() || right.outer.is_empty() {
        return Err(GrooveRefusal::Invalid("a curved T joint takes the stem first and the through part second").into());
    }
    let on_plate = through(right);
    let others = if on_plate { vec![(right.outer[0], right.faces.to_vec())] } else { sides(right, JointPart::Right)? };
    let (bodies, notes, prepared, runs) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut built = ByFaces { bodies, notes, offset: None, through: true, prepared, behind: runs, bare: false };
    // (each bend tells whether the groove is cut from one side only)
    let mut behind = behind && !on_plate;
    let toe = toe_edges(left, JointPart::Left)?;
    for (outer, faces) in sides(left, JointPart::Left)? {
        let Some(&(edge, _)) = toe.iter().find(|(_, o)| *o == outer) else { continue };
        let Some(up) = left.part.face_plane_normal(outer)? else {
            // a bend: its one arc
            let toe = Toe { edge, seg: line_or_arc(left.part, edge)?, outer };
            let read = toe_section_on(picks, false, Some(vec![toe]))?;
            let (fill, told) = filled_over(picks, &read, options)?;
            built.notes.extend(told);
            if behind {
                match back_run_of(picks, &read)? {
                    Some(Some(run)) => built.behind.push(run),
                    Some(None) => built.bare = true,
                    None => behind = false,
                }
            }
            built.through &= fill.through;
            built.prepared.extend(read.prepared(on_plate));
            built.notes.extend(fill.notes.iter().map(|note| weld_note(note, read.zone)));
            built.bodies.push(swept_along(left, &read, &fill.region)?.0);
            continue;
        };
        let beside = if on_plate { others.first() } else { facing_alike(right, &others, up.value, middle(left.part, edge)?)? };
        let Some((other, across)) = beside.filter(|(_, faces)| !faces.is_empty()) else {
            return Err(BentRefusal::NoSection { part: JointPart::Right, edge });
        };
        let flange = [GroovePick { part: left.part, faces: &faces, outer }, GroovePick { part: right.part, faces: across, outer: *other }];
        let flange = [&flange[0], &flange[1]];
        let (stretches, steps) = match stepped(flange, 0)? {
            Some(found) => {
                built.notes.extend(found.ends);
                (found.stretches, found.steps)
            }
            None => (vec![Stretch { from: 0.0, to: joint_length(flange)? }], Vec::new()),
        };
        // the stretches where the sheets stand too far apart, a notch in a flange's end: no weld there
        let mut open: Vec<(Stretch, f64, f64)> = Vec::new();
        for &over in &stretches {
            match groove_weld_over(flange, options, over, None, false) {
                Err(GrooveRefusal::RootOpeningPastLimit { opening, limit }) => open.push((over, opening, limit)),
                weld => {
                    let weld = weld?;
                    built.through &= weld.fill.through;
                    if behind {
                        match weld.back_run(flange, options.second_face.is_none() || !weld.fill.through, None)? {
                            Some(run) => built.behind.push(run),
                            None => built.bare = true,
                        }
                    }
                    built.prepared.extend(weld.prepared);
                    built.notes.extend(weld.notes());
                    let by = |off: Option<HighLow>| off.map_or(0.0, |off| off.by);
                    if by(weld.offset) > by(built.offset) {
                        built.offset = weld.offset;
                    }
                    built.bodies.push(weld.body);
                }
            }
        }
        if let (true, Some(&(_, opening, limit))) = (open.len() == stretches.len(), open.first()) {
            return Err(GrooveRefusal::RootOpeningPastLimit { opening, limit }.into());
        }
        let beside_open = |at: f64| open.iter().any(|(s, ..)| (s.from..=s.to).contains(&at));
        let mut told: Vec<String> = Vec::new();
        for step in steps.iter().filter(|step| !beside_open(step.at)) {
            let [from, to] = step.gaps;
            told.push(format!("the groove steps along a flange (root gap {from:.2} mm, then {to:.2} mm): the weld follows it"));
        }
        for (s, opening, limit) in &open {
            told.push(format!(
                "the sheets stand {opening:.2} mm apart over {:.2} mm of a flange, past the {limit:.2} mm a groove weld can \
                 bridge (AWS D1.1:2025 7.21.4.2): no weld there",
                s.to - s.from
            ));
        }
        built.notes.extend(told.into_iter().map(|text| WeldNote { text, warning: false }));
    }
    let mut told: Vec<WeldNote> = Vec::new();
    for note in built.notes.drain(..) {
        if !told.contains(&note) {
            told.push(note);
        }
    }
    built.notes = told;
    if !behind {
        (built.behind, built.bare) = (Vec::new(), false);
    }
    Ok(built)
}

/// The side of the part `pick` that goes on from the first part's outer face looking `up` at `at`: of the flat
/// ones looking the same way (within 45 degrees, as the plates of a straight butt do) the nearest.
fn facing_alike<'s>(pick: &BentPick<'_>, sides: &'s [Side], up: [f64; 3], at: [f64; 3]) -> Result<Option<&'s Side>> {
    let mut nearest: Option<(f64, &Side)> = None;
    for side in sides {
        let Some(n) = pick.part.face_plane_normal(side.0)? else { continue };
        if solidcraft_kernel::affine::distance_along([0.0; 3], up, n.value) < std::f64::consts::FRAC_1_SQRT_2 {
            continue;
        }
        let Some(to) = pick.part.closest_to_point(&[side.0], &[], at)? else { continue };
        if nearest.is_none_or(|(d, _)| to.distance < d) {
            nearest = Some((to.distance, side));
        }
    }
    Ok(nearest.map(|(_, side)| side))
}

/// The groove faces of `pick` by the outer face they lie on: those that share an edge with it, then those
/// that share one with these, each with the outer face it is fewest edges from. A face as near to several (the
/// one end face of a sheet cut off round its bend) lies on each of them.
///
/// # Errors
/// [`GrooveRefusal::PicksNotOneChain`] for a groove face joined to none.
fn sides(pick: &BentPick<'_>, part: JointPart) -> Result<Vec<Side>> {
    let mut rims = Vec::new();
    for &f in pick.faces.iter().chain(pick.outer) {
        rims.push((f, pick.part.rim_edges(&[f])?));
    }
    let rim = |f: usize| rims.iter().find(|(g, _)| *g == f).map_or(&[][..], |(_, edges)| edges.as_slice());
    let touch = |f: usize, g: usize| rim(f).iter().any(|e| rim(g).contains(e));
    let mut left: Vec<usize> = pick.faces.to_vec();
    let mut sides: Vec<Side> = pick.outer.iter().map(|&outer| (outer, Vec::new())).collect();
    // the faces each side took last
    let mut last: Vec<Vec<usize>> = pick.outer.iter().map(|&outer| vec![outer]).collect();
    while last.iter().any(|faces| !faces.is_empty()) {
        for ((_, taken), last) in sides.iter_mut().zip(&mut last) {
            *last = left.iter().copied().filter(|&f| last.iter().any(|&g| touch(f, g))).collect();
            taken.extend(last.iter());
        }
        left.retain(|f| !last.iter().any(|faces| faces.contains(f)));
    }
    match left.first() {
        Some(&face) => Err(GrooveRefusal::PicksNotOneChain { part, face }.into()),
        None => Ok(sides),
    }
}
