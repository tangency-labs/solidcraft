//! Where the runs of one fillet, each a bead of its own with square ends, meet: round an outside corner,
//! which only one bead over both runs closes, or in an inside one, where the two cross and are joined
//! afterwards ([`super::crossings_joined`]). One weld has both (#24180 B12-1: an angle's foot; B18-5: a
//! rib's end and its upright).

use super::{MOST_JOINTS_ALONE, TOUCH, distance_within, dot, joint_faces, vadd, vscale, vsub, vunit};
use crate::weld_fillet::{Fillet, FilletNotice, FilletPick};
use solidcraft_kernel::Body;

/// How beads built apart meet ([`meeting`]).
pub(super) struct Meeting {
    /// The pairs that meet at an outside corner.
    pub corners: Vec<[usize; 2]>,
    /// Whether any two cross in an inside corner.
    pub crosses: bool,
}

/// How `beads` meet. At an outside corner an end of an edge of one lies on the other, and neither runs
/// into the other there; in an inside corner they overlap (a gusset's foot and its edge on a post,
/// crossing webs' feet).
pub(super) fn meeting(beads: &[&Body]) -> Meeting {
    let corners: Vec<Vec<[f64; 3]>> = beads
        .iter()
        .map(|a| {
            a.edge_faces_and_points()
                .iter()
                .flat_map(|(_, points)| points.first().into_iter().chain(points.last()))
                .map(|v| [v.x, v.y, v.z])
                .collect()
        })
        .collect();
    let middle = |i: usize| {
        let k = corners[i].len().max(1) as f64;
        corners[i].iter().fold([0.0; 3], |s, p| vadd(s, vscale(*p, 1.0 / k)))
    };
    // a corner of `i` lying on `j`, a step from it into `i`: inside `j` where they overlap
    let overlap = |i: usize, j: usize, v: [f64; 3]| {
        let to = vsub(middle(i), v);
        let step = (0.05 * dot(to, to).sqrt()).min(0.5);
        vunit(to).is_some_and(|d| beads[j].contains(vadd(v, vscale(d, step)).into()))
    };
    let (mut touching, mut crossing): (Vec<[usize; 2]>, Vec<[usize; 2]>) = (Vec::new(), Vec::new());
    for (i, ends) in corners.iter().enumerate() {
        for (k, &v) in ends.iter().enumerate() {
            // (a corner is the end of each edge there: asked once)
            if ends[..k].contains(&v) {
                continue;
            }
            for (j, b) in beads.iter().enumerate() {
                let pair = [i.min(j), i.max(j)];
                if j == i || crossing.contains(&pair) || distance_within(b, v, TOUCH) > TOUCH {
                    continue;
                }
                let pairs = if overlap(i, j, v) { &mut crossing } else { &mut touching };
                if !pairs.contains(&pair) {
                    pairs.push(pair);
                }
            }
        }
    }
    touching.retain(|pair| !crossing.contains(pair));
    Meeting { corners: touching, crosses: !crossing.is_empty() }
}

/// The fillet on `joints` as one bead for each row of them that meets round outside corners, all in one
/// [`Fillet`]. A joint alone in its row keeps its prism (`prisms`, in the joints' order, of all but the
/// `undone`), any other bead is `build`'s. `None` where one does not build, where all the joints are one
/// row (`build` had them already), and for more than [`MOST_JOINTS_ALONE`].
pub(super) fn rows(joints: &[FilletPick], undone: &[FilletPick], prisms: &[Body], build: impl Fn(&[FilletPick]) -> Option<Fillet>) -> Option<Fillet> {
    if joints.len() < 2 || joints.len() > MOST_JOINTS_ALONE {
        return None;
    }
    let mut prisms = prisms.iter();
    let (mut beads, mut fillets) = (Vec::new(), Vec::new());
    for joint in joints {
        let fillet = if undone.contains(joint) { Some(build(std::slice::from_ref(joint))?) } else { None };
        beads.push(match &fillet {
            Some(fillet) => fillet.body.clone(),
            None => prisms.next()?.clone(),
        });
        fillets.push(fillet);
    }
    // each joint's row, by its first joint
    let mut row: Vec<usize> = (0..joints.len()).collect();
    for [a, b] in meeting(&beads.iter().collect::<Vec<_>>()).corners {
        let (keep, gone) = (row[a].min(row[b]), row[a].max(row[b]));
        row.iter_mut().filter(|r| **r == gone).for_each(|r| *r = keep);
    }
    if row.iter().all(|&r| r == 0) {
        return None;
    }
    let mut built: Vec<Fillet> = Vec::new();
    let mut alone: Vec<Body> = Vec::new();
    for (k, (bead, fillet)) in beads.into_iter().zip(fillets).enumerate() {
        let own: Vec<usize> = (0..joints.len()).filter(|&i| row[i] == k).collect();
        let fillet = match own.len() {
            // (in the row of a joint before it)
            0 => continue,
            1 => fillet,
            _ => Some(build(&own.iter().map(|&i| joints[i]).collect::<Vec<_>>())?),
        };
        match fillet {
            Some(mut fillet) => {
                fillet.notices.iter_mut().for_each(|n| number(n, &own));
                built.push(fillet);
            }
            None => alone.push(bead),
        }
    }
    let mut built = built.into_iter();
    let mut all = built.next()?;
    for more in built {
        all.more.push(more.body);
        all.more.extend(more.more);
        all.notices.extend(more.notices);
        all.corners.extend(more.corners);
    }
    all.more.extend(alone);
    // (the prisms' paths are not measured here)
    all.length = None;
    Some(all)
}

/// Names in `notice` of a row's bead the joint as the whole weld counts it: `own`, the row's joints.
pub(super) fn number(notice: &mut FilletNotice, own: &[usize]) {
    use FilletNotice as N;
    if let N::OtherSideIsAnotherEdge { joint }
    | N::ConvexityPastStandard { joint, .. }
    | N::ToeAngleUnderStandard { joint, .. }
    | N::AngleOutsideStandard { joint, .. }
    | N::AngleOutsidePreparation { joint, .. }
    | N::BranchPastPrequalified { joint, .. }
    | N::StopsPastFilletAngle { joint, .. }
    | N::StopsWhereLegLeavesFace { joint, .. }
    | N::StopsAtPartEnd { joint, .. }
    | N::StopsAtGap { joint, .. }
    | N::HoleUnderToe { joint, .. }
    | N::ToeNotProved { joint, .. }
    | N::RunsIntoPart { joint, .. }
    | N::RowPastJoint { joint, .. }
    | N::ThroatUnderMinimum { joint, .. }
    | N::ThroatThinner { joint, .. }
    | N::ThroatAcrossGap { joint, .. }
    | N::LegUnderMinimum { joint, .. }
    | N::LegPastEdge { joint, .. }
    | N::ConcavityPastStandard { joint, .. } = notice
        && let Some(&k) = own.get(joint.saturating_sub(1))
    {
        *joint = k + 1;
    }
}

/// A joint's two points and what each lies on ([`joint_faces`]).
type Joint = ([[f64; 3]; 2], [(usize, usize, [f64; 3]); 2]);

/// Whether `picks` name two joints or more and a wall among them leans, for [`super::foot::along`]. It
/// takes them as they are: their order says which part z1 lies on.
pub(super) fn under_leaning_walls(picks: &[FilletPick], parts: &[(&str, &Body)]) -> bool {
    let on: Option<Vec<Joint>> = picks.iter().map(|pick| joint_faces(pick, parts)).collect();
    picks.len() > 1 && on.is_some_and(|on| on.iter().any(|(_, [a, b])| dot(a.2, b.2).abs() > 1e-6))
}
