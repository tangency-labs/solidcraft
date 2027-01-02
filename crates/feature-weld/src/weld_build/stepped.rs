//! Butt seams whose groove steps along the joint (W25): a gap or a bevel that jumps from one stretch of the
//! plates straight to the next. Each stretch is built with its own section and the weld says where the steps
//! are (his answer on Q217: a jump builds, with a notice); it was refused, naming the first stretch only.
//! And bent sheets whose groove changes along a flange ([`by_faces`]).

use solidcraft_kernel::{Body, Contour, FillOptions, union_all};

use super::{
    BentPick, BentRefusal, BuiltWeld, DoubleGroove, GROOVE_REACH, GroovePick, GrooveRefusal, NO_BACK_RUN, NoGroove, Picked, Result, SQUARE_FACE,
    TOUCH, WeldBuildRefusal, WeldNote, WeldNotice, WeldSettings, butt_lengths, dot, extent_on, faces_beside, groove_run, lies_in_any, on_face,
    row_of, run_length, vadd, vscale, vsub, vunit,
};
use crate::weld_groove::{Step, rounds_outline, stepped};
use crate::weld_groove_bent::bent_groove_by_faces;

/// The butt weld `s` between plates `picks` whose groove steps along the joint, each stretch with its own
/// section, or its lengths on them, on the backing `strip` where it has one. `None` where the groove does not step, or
/// steps farther open than a groove weld bridges (the end of the seam, not a step in it).
#[allow(clippy::too_many_arguments)]
pub(super) fn laid(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    pair: [usize; 2],
    [left, right]: [&GroovePick<'_>; 2],
    options: &FillOptions,
    double: DoubleGroove,
    unmarked: &dyn Fn(Box<NoGroove>) -> Result<BuiltWeld>,
    strip: Option<&Picked>,
) -> Option<Result<BuiltWeld>> {
    let [a, b] = [left, right].map(|pick| past_steps(pick.part, pick.faces, &[pick.outer]));
    along(s, parts, pair, [&GroovePick { faces: &a, ..*left }, &GroovePick { faces: &b, ..*right }], 0, options, double, unmarked, strip)
}

/// [`laid`] where a step runs at a slant or is rounded (a laser cut sheet's corners): the weld runs on over it.
/// `None` where there is no such step, and where the weld over it does not build.
#[allow(clippy::too_many_arguments)]
pub(super) fn laid_over_slopes(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    pair: [usize; 2],
    [left, right]: [&GroovePick<'_>; 2],
    options: &FillOptions,
    double: DoubleGroove,
    unmarked: &dyn Fn(Box<NoGroove>) -> Result<BuiltWeld>,
    strip: Option<&Picked>,
) -> Option<BuiltWeld> {
    let [(a, some), (b, more)] = [left, right].map(|pick| past_slopes(pick.part, &past_steps(pick.part, pick.faces, &[pick.outer]), pick.outer));
    if some + more == 0 {
        return None;
    }
    let picks = [&GroovePick { faces: &a, ..*left }, &GroovePick { faces: &b, ..*right }];
    along(s, parts, pair, picks, some + more, options, double, unmarked, strip)?.ok()
}

/// [`laid`] with the groove faces of `picks` read past the steps, `slopes` of which run at a slant or are rounded.
#[allow(clippy::too_many_arguments)]
fn along(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    pair: [usize; 2],
    picks: [&GroovePick<'_>; 2],
    slopes: usize,
    options: &FillOptions,
    double: DoubleGroove,
    unmarked: &dyn Fn(Box<NoGroove>) -> Result<BuiltWeld>,
    strip: Option<&Picked>,
) -> Option<Result<BuiltWeld>> {
    let crate::weld_groove::Stepped { stretches, steps, ends } = stepped(picks, slopes).ok()??;
    let built = butt_lengths(s, parts, pair, picks, options, double, unmarked, Some(&stretches), strip).and_then(|mut built| {
        if !steps.is_empty() {
            built.notices.push(WeldNotice::Groove(told(s, parts, pair, picks, &steps)?));
        }
        // ([`crate::weld_groove::groove_weld_over_step`])
        if slopes > 0 && steps.iter().any(|step| step.to - step.at > TOUCH) {
            let text = "the weld is drawn in one piece over the step: no passes and no backing run there".to_owned();
            built.notices.push(WeldNotice::Groove(WeldNote { text, warning: false }));
        }
        if let Some(ends) = ends {
            // (no hole or notch takes the rest: a plate ends there)
            built.notices.retain(|n| !matches!(n, WeldNotice::Groove(n) if n.text.contains("interrupts the seam")));
            if row_of(s, 0.0, false).is_none() {
                built.notices.retain(|n| !matches!(n, WeldNotice::BeadsLaid { .. }));
                let length = stretches.iter().map(|stretch| stretch.to - stretch.from).sum::<f64>();
                built.notices.push(WeldNotice::BeadsLaid { beads: 1, length });
            }
            built.notices.push(WeldNotice::Groove(ends));
        }
        // one bead a stretch and no lengths: one weld. Not where each is laid in passes or has a back run
        if built.bodies.len() == stretches.len()
            && row_of(s, 0.0, false).is_none()
            && let Ok(whole) = union_all(&built.bodies.iter().collect::<Vec<_>>())
        {
            built.bodies = vec![whole];
        }
        Ok(built)
    });
    match built {
        Err(WeldBuildRefusal::Groove(GrooveRefusal::RootOpeningPastLimit { .. })) => None,
        built => Some(built),
    }
}

/// The butt weld `s` between bent sheets `picks`, `refused` as one section swept along the joint, where the
/// groove changes along a flange (it steps there, Q271; the flange is cut at a slant, Q270; its face is a J's or
/// a U's): each flange and each bend by itself, as one weld, or a bead on each side of a notch too wide to
/// bridge. `None` for another refusal, and where that does not build either. `beside`: the other parts, in which no backing
/// run may lie.
pub(super) fn by_faces(
    s: &WeldSettings,
    picks: [&BentPick<'_>; 2],
    beside: &[&Body],
    options: &FillOptions,
    groove_notes: &dyn Fn(Vec<WeldNote>) -> Vec<WeldNotice>,
    refused: &BentRefusal,
) -> Option<Result<BuiltWeld>> {
    let changes = matches!(
        refused,
        BentRefusal::NoSection { .. }
            | BentRefusal::SectionChanges { .. }
            | BentRefusal::ToeNotOneRun
            // (a notch in the second sheet between the cuts read)
            | BentRefusal::Groove(GrooveRefusal::PicksNotOneChain { .. })
    );
    if !changes {
        return None;
    }
    let built = match bent_groove_by_faces(picks, options, s.both_sides) {
        Ok(built) => built,
        // (a face too high for the gap: told so, that a lower one is tried)
        Err(fill @ BentRefusal::Groove(GrooveRefusal::Fill { .. })) => return Some(Err(fill.into())),
        Err(_) => return None,
    };
    let mut notices = groove_notes(built.notes);
    // (told once where the flanges and the bends are cut alike)
    notices.extend(built.prepared.iter().flat_map(|read| super::pulled::of_read(s, Some(read), false)));
    notices.extend(super::high_low::told(s, built.offset));
    let flat = matches!(options.face, Contour::Flat) && matches!(options.second_face, Some(Contour::Flat));
    let whole = |bodies: Vec<Body>| union_all(&bodies.iter().collect::<Vec<_>>()).and_then(|whole| whole.lumps()).unwrap_or(bodies);
    let mut bodies = whole(built.bodies);
    // both sides of a groove cut from one side only, with no face at its root that shows: the backing run there (W97)
    if s.both_sides && (flat || options.second_face.is_none() || !built.through) && (built.bare || !built.behind.is_empty()) {
        let covered = |run: &Body| lies_in_any(run, beside.iter().copied()).unwrap_or(true);
        if built.bare || built.behind.iter().any(covered) {
            notices.push(WeldNotice::OtherSideNotBuilt { why: NO_BACK_RUN.to_owned() });
        } else {
            bodies.extend(whole(built.behind));
        }
    }
    Some(Ok(BuiltWeld { bodies, notices }))
}

/// The groove faces `faces` of `body` with those the plate goes on with past a step in its edge: across a flat
/// face square to its side (the one of `outer` beside it) and to the wall, the faces that look the way the
/// wall does. The plate's end is such a face too, but its other neighbours look another way, or are the other
/// side's of a groove cut from both: those stay out of a weld on one side. A T's through part as it is.
pub(super) fn past_steps(body: &Body, faces: &[usize], outer: &[usize]) -> Vec<usize> {
    let mut kept = faces.to_vec();
    if outer.iter().any(|f| kept.contains(f)) {
        return kept;
    }
    let mut at = 0;
    while let Some(&wall) = kept.get(at) {
        at += 1;
        let Some(ahead) = way_of(body, wall) else { continue };
        for step in faces_beside(body, &[wall]) {
            let beside = faces_beside(body, &[step]);
            let up = outer.iter().find(|f| beside.contains(f)).and_then(|&f| way_of(body, f));
            let (Some(up), Some(across), Some(_)) = (up, way_of(body, step), body.planar_face(step)) else { continue };
            if dot(across, up).abs() >= SQUARE_FACE || dot(across, ahead).abs() >= SQUARE_FACE {
                continue;
            }
            let level = |n: [f64; 3]| vsub(n, vscale(up, dot(n, up)));
            let on = |f: usize| way_of(body, f).is_some_and(|n| dot(level(n), level(ahead)) > SQUARE_FACE);
            let mut more: Vec<usize> = beside.into_iter().filter(|f| !kept.contains(f) && on(*f)).collect();
            // one side of an X, a K, a double U or J: only faces that open to it, and the root face where it has that
            let looks = |f: usize| way_of(body, f).map_or(0.0, |n| dot(n, up));
            let away = |f: &usize| looks(*f) < -SQUARE_FACE;
            if more.iter().any(away) && !faces.iter().any(away) {
                let rooted = faces.iter().any(|f| looks(*f).abs() <= SQUARE_FACE);
                more.retain(|f| looks(*f) > SQUARE_FACE || (rooted && !away(f)));
            }
            kept.extend(more);
        }
    }
    kept
}

/// How many faces a step between two walls has at most: its two roundings and the flat face between them.
const STEP_FACES: usize = 3;

/// The groove faces `faces` of `body` with those the plate goes on with past a step that runs at a slant, or whose corners
/// are rounded, and how many such steps there are. The step's faces join `outer` one after another, and none of them goes
/// farther into the plate or out of it than the two walls do: a notch does, and stays the seam's interruption.
fn past_slopes(body: &Body, faces: &[usize], outer: usize) -> (Vec<usize>, usize) {
    let mut kept = faces.to_vec();
    let mut slopes = 0;
    let Some(up) = way_of(body, outer).filter(|_| !kept.contains(&outer)) else { return (kept, slopes) };
    let side = faces_beside(body, &[outer]);
    let level = |f: usize| way_of(body, f).and_then(|n| vunit(vsub(n, vscale(up, dot(n, up)))));
    let looks = |f: usize| way_of(body, f).map_or(0.0, |n| dot(n, up));
    let edges = body.edge_faces_and_points();
    // from where to where the faces `of` reach along `way`
    let reach = |of: &[usize], way: [f64; 3]| {
        let on = edges.iter().filter(|(fs, _)| fs.iter().any(|&f| of.contains(&(f as usize)))).flat_map(|(_, pts)| pts);
        on.map(|p| dot([p.x, p.y, p.z], way)).fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], t| [lo.min(t), hi.max(t)])
    };
    let mut at = 0;
    while let Some(&wall) = kept.get(at) {
        at += 1;
        let Some(ahead) = level(wall).filter(|_| side.contains(&wall) && body.planar_face(wall).is_some()) else { continue };
        let on = |f: usize| level(f).is_some_and(|n| dot(n, ahead) > 0.999);
        // a flat face as steep as the wall or square to the plate, or a rounding of its outline
        let stands = |f: usize| match body.planar_face(f) {
            Some(_) => looks(f).abs() < SQUARE_FACE || (looks(f) - looks(wall)).abs() < SQUARE_FACE,
            None => rounds_outline(body, f, up) || matches!(super::face_surface(body, f), Some(super::FaceSurface::Cone { .. })),
        };
        for first in faces_beside(body, &[wall]) {
            let mut step = vec![first];
            while let Some(&last) = step.last() {
                if step.len() > STEP_FACES || kept.contains(&last) || !side.contains(&last) || !stands(last) || on(last) {
                    break;
                }
                let next: Vec<usize> = faces_beside(body, &[last]).into_iter().filter(|f| *f != wall && !step.contains(f)).collect();
                if let Some(&far) = next.iter().find(|&&f| side.contains(&f) && on(f) && !kept.contains(&f)) {
                    let ([lo, hi], [deep, high]) = (reach(&[wall, far], ahead), reach(&step, ahead));
                    if deep >= lo - TOUCH && high <= hi + TOUCH {
                        // (with the root face under it, not the bevels of the other side: as [`past_steps`])
                        let away = |f: &usize| looks(*f) < -SQUARE_FACE;
                        let through = faces.iter().any(away) || !next.iter().any(|f| on(*f) && away(f));
                        let rooted = faces.iter().any(|f| looks(*f).abs() <= SQUARE_FACE);
                        let ours = |f: usize| through || looks(f) > SQUARE_FACE || (rooted && !away(&f));
                        kept.extend(next.into_iter().filter(|&f| on(f) && ours(f)));
                        slopes += 1;
                    }
                    break;
                }
                let beside: Vec<usize> = next.into_iter().filter(|f| side.contains(f)).collect();
                let [one] = beside[..] else { break };
                step.push(one);
            }
        }
    }
    (kept, slopes)
}

/// The way face `f` of `body` looks: a flat one's normal, a round one's near its middle.
fn way_of(body: &Body, f: usize) -> Option<[f64; 3]> {
    if let Some(n) = body.face_plane_normal(f).ok().flatten() {
        return Some(n.value);
    }
    let edges = body.edge_faces_and_points();
    let of_face = edges.iter().filter(|(fs, _)| fs.iter().any(|&g| g as usize == f)).flat_map(|(_, pts)| pts);
    let (sum, count) = of_face.fold(([0.0; 3], 0.0), |(sum, n), p| (vadd(sum, [p.x, p.y, p.z]), n + 1.0));
    on_face(body, f, vscale(sum, 1.0 / count), GROOVE_REACH).map(|(_, n)| n)
}

/// What the user is told of the `steps` of the groove between `picks`, counted from the end the weld's
/// lengths are.
fn told(s: &WeldSettings, parts: &[(&str, &Body)], pair: [usize; 2], picks: [&GroovePick<'_>; 2], steps: &[Step]) -> Result<WeldNote> {
    let (run, turned) = groove_run(picks)?;
    let from_last = extent_on(s, parts, &pair, run)?.is_some_and(|extent| extent.turned);
    let back = turned != from_last;
    let mut places: Vec<String> = steps
        .iter()
        .map(|step| {
            let [first, second] = step.gaps;
            let long = run_length(run);
            let ([at, to], before, after) =
                if back { ([long - step.to, long - step.at], second, first) } else { ([step.at, step.to], first, second) };
            let place = if to - at > TOUCH { format!("{at:.2} to {to:.2} mm") } else { format!("{at:.2} mm") };
            if (before - after).abs() > TOUCH { format!("{place} (root gap {before:.2} mm before it, {after:.2} mm after it)") } else { place }
        })
        .collect();
    if back {
        places.reverse();
    }
    Ok(WeldNote { text: format!("the groove steps along the joint, at {}: the weld follows it", places.join(" and at ")), warning: false })
}
