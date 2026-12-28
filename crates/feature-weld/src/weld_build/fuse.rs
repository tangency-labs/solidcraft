//! Two welds that can be one (#24180 W125): they run on into each other.

use solidcraft_kernel::Body;

use super::{BuiltWeld, TOUCH, WeldNotice, build_weld, dot, fillet_joints, joints_between, lengths, picked, run_length, seam_runs, vsub};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_joints::JointKind;

/// Whether the welds `a` and `b` (each its settings, alike but for the picks, and its beads) run on
/// into each other among `parts`, so that one weld with the picks of both is the two of them: a box
/// of a bead of one meets one of the other's, a course of one ends where one of the other's does,
/// and their picks together name the joints of both and no other. Butt welds: where their beads touch and
/// one weld takes both grooves ([`one_butt_weld`]). Along their whole joints only: a From/To, a stretch or
/// an intermittent row is measured along its own (two From/Tos on one joint: [`one_from_to`]).
pub fn run_on(a: (&WeldSettings, &BuiltWeld), b: (&WeldSettings, &BuiltWeld), parts: &[(&str, &Body)]) -> bool {
    let whole = |s: &WeldSettings| {
        matches!(s.weld_type.as_str(), "fillet" | "edge" | "butt")
            && s.path.is_none()
            && s.extent.is_none()
            && s.spans.is_none()
            && !s.pieces_left_out()
            && s.stretch.is_none()
            && s.contact.is_none()
    };
    if a.0.weld_type != b.0.weld_type || !whole(a.0) || !whole(b.0) {
        return false;
    }
    if !near(a.1, b.1) {
        return false;
    }
    let mut both = a.0.clone();
    for (group, picks) in &b.0.picks {
        both.picks.entry(group.clone()).or_default().extend(picks.iter().cloned());
    }
    if a.0.weld_type == "butt" {
        return one_butt_weld(&both, [a.1, b.1], parts);
    }
    let ends = lengths::ends(b.0, parts, b.1);
    let meets = |p: &[f64; 3]| {
        ends.iter().any(|q| {
            let d = vsub(*p, *q);
            dot(d, d) <= TOUCH * TOUCH
        })
    };
    if !lengths::ends(a.0, parts, a.1).iter().any(meets) {
        return false;
    }
    // a face of one that meets a face of the other names a joint neither weld has
    let joints = |s: &WeldSettings| match s.weld_type.as_str() {
        "fillet" => picked(s, "line", parts).ok().map(|line| fillet_joints(&line, parts)).map(|(joints, dropped)| (joints.len(), dropped)),
        _ => joints_between(s, parts, Some(JointKind::Flush), "an edge weld joins two plates").ok().map(|(_, joints, _)| (joints.len(), 0)),
    };
    matches!((joints(a.0), joints(b.0), joints(&both)), (Some(a), Some(b), Some(both)) if both == (a.0 + b.0, a.1 + b.1))
}

/// The From/To, start and length, that makes the weld `a` run over its own and over that of `b` (each its
/// settings, alike but for the picks and the From/To, and its beads): both are laid on one straight joint and
/// touch or overlap there, and that weld builds as one with their beads in it. Measured from the end `a` starts
/// at, whichever end `b` does. `None` otherwise, and for a row of lengths, which would lie elsewhere.
pub fn one_from_to(a: (&WeldSettings, &BuiltWeld), b: (&WeldSettings, &BuiltWeld), parts: &[(&str, &Body)]) -> Option<[f64; 2]> {
    let one_length = |s: &WeldSettings| {
        matches!(s.weld_type.as_str(), "fillet" | "edge" | "butt") && s.path.is_none() && s.spans_of(false).is_none() && s.spans_of(true).is_none()
    };
    if a.0.weld_type != b.0.weld_type || !one_length(a.0) || !one_length(b.0) || !near(a.1, b.1) {
        return None;
    }
    let (own, other) = (a.0.extent?, b.0.extent?);
    let ([start, end], [first, last]) = (straight_joint(a.1)?, straight_joint(b.1)?);
    let at = |p: [f64; 3], q: [f64; 3]| run_length([p, q]) <= TOUCH;
    let (along, turned) = (at(start, first) && at(end, last), at(start, last) && at(end, first));
    // (the other way round, two different ends would change places)
    if !along && (!turned || a.0.last_end.is_some()) {
        return None;
    }
    let length = run_length([start, end]);
    // (one that is longer than the joint stops at its end)
    let laid = |[from, long]: [f64; 2]| [from, (from + long).min(length)];
    let ([from, to], [p, q]) = (laid(own), laid(other));
    let [p, q] = if turned { [length - q, length - p] } else { [p, q] };
    if from.max(p) > to.min(q) + TOUCH {
        return None;
    }
    let extent = [from.min(p), to.max(q) - from.min(p)];
    let mut both = WeldSettings { extent: Some(extent), ..a.0.clone() };
    let place = |pick: &WeldPick| (pick.body.clone(), pick.index, pick.edge.is_some());
    for (group, picks) in b.0.picks.iter().filter(|(group, _)| group.as_str() != "start") {
        let all = both.picks.entry(group.clone()).or_default();
        for pick in picks {
            if !all.iter().any(|one| place(one) == place(pick)) {
                all.push(pick.clone());
            }
        }
    }
    let one = one_bead(&both, [a.1, b.1], parts)?;
    straight_joint(&one).filter(|run| at(run[0], start)).map(|_| extent)
}

/// The straight joint the From/To of `built` is laid along, from the end it is measured from; `None` for several
/// joints, a path that turns, or a From/To that is not laid.
fn straight_joint(built: &BuiltWeld) -> Option<[[f64; 3]; 2]> {
    let not_one = |n: &WeldNotice| matches!(n, WeldNotice::JointPaths { .. } | WeldNotice::PathCourse { .. } | WeldNotice::ExtentNotShown);
    if built.notices.iter().any(not_one) {
        return None;
    }
    built.notices.iter().find_map(|n| if let WeldNotice::PathRun { ends } = n { Some(*ends) } else { None })
}

/// Whether the box of a bead of `a` meets that of one of `b`: nearly every pair of welds of a frame ends here.
fn near(a: &BuiltWeld, b: &BuiltWeld) -> bool {
    let meets = |p: &Body, q: &Body| matches!((p.exact_bounds(), q.exact_bounds()), (Ok(p), Ok(q)) if p.inflated(TOUCH).meets(&q));
    a.bodies.iter().any(|p| b.bodies.iter().any(|q| meets(p, q)))
}

/// Whether the butt weld `both`, with the picks of two, is the two of them (`apart`) in one: the Weld panel
/// makes one weld of those picks clicked together, and it builds as one (the walls of a box section's end that
/// meet).
fn one_butt_weld(both: &WeldSettings, apart: [&BuiltWeld; 2], parts: &[(&str, &Body)]) -> bool {
    picked(both, "groove", parts).is_ok_and(|picks| seam_runs::split(parts, &picks, true).len() == 1) && one_bead(both, apart, parts).is_some()
}

/// The weld `both` built, where it has fewer beads than the two welds `apart` and they reach as far as theirs.
fn one_bead(both: &WeldSettings, apart: [&BuiltWeld; 2], parts: &[(&str, &Body)]) -> Option<BuiltWeld> {
    let one = build_weld(both, parts).ok()?;
    let two: Vec<Body> = apart.iter().flat_map(|weld| weld.bodies.iter().cloned()).collect();
    let reach = |beads: &[Body]| beads.iter().filter_map(|b| b.exact_bounds().ok()).reduce(|p, q| p.union(&q));
    let (all, theirs) = (reach(&one.bodies)?.inflated(TOUCH), reach(&two)?);
    (one.bodies.len() < two.len() && all.contains(theirs.min) && all.contains(theirs.max)).then_some(one)
}
