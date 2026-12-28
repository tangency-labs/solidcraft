//! A bead over a slit beside its joint (B7-2, B7-3): the clearance of a slot round a tab, open along the
//! foot of the sheet that stands over it. Within the root gap the weld's standard takes without a word
//! the bead runs on with its face over the slit's mouth, as it does over parts that far apart; a wider
//! opening stops it.

use solidcraft_kernel::api::Vec3;
use solidcraft_kernel::{Body, extrude_planar_regions, union_all};

use super::{BuiltWeld, WeldNotice};
use super::{GAP_SLACK, StraightCorner, corner_with_openings, direct, joint_faces, level, thinner_sheet, vadd, vscale};
use crate::weld::WeldSettings;
use crate::weld_fillet::{FilletFace, FilletNotice, FilletPick, FilletSize};
use crate::weld_tolerance::{Deviation, Joint, Sizes};

/// The widest slit the bead of corner `c` runs over: the silent band of a fillet's root gap.
fn widest(s: &WeldSettings, parts: &[(&str, &Body)], pick: &FilletPick, c: &StraightCorner) -> Option<f64> {
    let [z1, z2] = c.toes.map(|toe| super::dot(toe, toe).sqrt());
    // (the throat as at a square corner, as the gap builder reads it)
    let throat = z1 * z2 / (z1 * z1 + z2 * z2).sqrt();
    let sizes = Sizes { t: thinner_sheet(std::slice::from_ref(pick), parts, false)?, a: Some(throat), ..Sizes::default() };
    let band = s.tolerance(Joint::Fillet, Deviation::Gap, sizes, level(s))?;
    // (a slit as wide as a leg leaves the bead nothing to stand on)
    Some(band.silent + GAP_SLACK).filter(|slit| *slit < z1.min(z2))
}

/// `built`, a bead of `size` and `face` along each of `picks`, carried on over the slits that stop it,
/// and its notices put right. A slit at the joint's end is left where the bead goes round the corner.
/// shortcut: straight joints of two flat faces, laid whole; upgrade for lengths and shaped ends over one.
pub(super) fn filled(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    picks: &[FilletPick],
    (size, face, run_out): (FilletSize, FilletFace, Option<f64>),
    mut built: BuiltWeld,
) -> BuiltWeld {
    // (the root of a deep weld is not drawn over a slit)
    if s.size.contains_key("s") {
        return built;
    }
    for (i, pick) in picks.iter().enumerate() {
        let stopped = |n: &WeldNotice| matches!(n, WeldNotice::Fillet(FilletNotice::StopsAtGap { joint, .. }) if *joint == i + 1);
        let Some(at) = built.notices.iter().position(stopped) else { continue };
        let Some((over, inner, left)) = over_slits(s, parts, pick, (size, face, run_out), &mut built.bodies) else { continue };
        if !left {
            built.notices.remove(at);
        } else if let Some(WeldNotice::Fillet(FilletNotice::StopsAtGap { stretches, length, .. })) = built.notices.get_mut(at) {
            *stretches = stretches.saturating_sub(inner);
            *length += over;
        }
    }
    built
}

/// The bead of joint `pick` among `bodies` carried on over its slits: how much longer it is, how many
/// slits with bead on both sides it now covers, and whether another opening still stops it. `None` where
/// nothing is changed.
fn over_slits(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    pick: &FilletPick,
    (size, face, run_out): (FilletSize, FilletFace, Option<f64>),
    bodies: &mut [Body],
) -> Option<(f64, usize, bool)> {
    let (pair, on) = joint_faces(pick, parts)?;
    if on.iter().any(|&(part, f, _)| parts[part].1.planar_face(f).is_none()) {
        return None;
    }
    let c = corner_with_openings(pair, on, parts, size, face, run_out, false)?;
    let slit = widest(s, parts, pick, &c)?;
    let sides = on.map(|(part, ..)| parts[part].1);
    let bridged = |open: [f64; 2]| {
        let toes = c.toes.map(|toe| 0.98 * super::dot(toe, toe).sqrt());
        direct::held_along(sides, &c, [slit; 2], open) && direct::held_along(sides, &c, toes, open)
    };
    // each opening with the stretches beside it: the bead over it reaches to their middles
    let middle = |[a, b]: [f64; 2]| 0.5 * (a + b);
    let (first, last) = (*c.runs.first()?, *c.runs.last()?);
    let mut openings: Vec<([f64; 2], [f64; 2])> =
        c.runs.windows(2).filter_map(|w| if let [p, q] = *w { Some(([p[1], q[0]], [middle(p), middle(q)])) } else { None }).collect();
    let inside = openings.len();
    if first[0] > c.ends[0] {
        openings.push(([c.ends[0], first[0]], [c.ends[0], middle(first)]));
    }
    if last[1] < c.ends[1] {
        openings.push(([last[1], c.ends[1]], [middle(last), c.ends[1]]));
    }
    let (mut over, mut inner, mut left) = (0.0, 0, false);
    for (k, (open, reach)) in openings.into_iter().enumerate() {
        // (well inside the section, in the stretch the strip lies on beside the opening)
        let beside = if open[0] > reach[0] { middle([reach[0], open[0]]) } else { middle([open[1], reach[1]]) };
        let within = vadd(vadd(c.root, vscale(c.along, beside)), vscale(vadd(c.toes[0], c.toes[1]), 0.1));
        let bead = bodies.iter().position(|b| b.contains(Vec3::from(within)));
        let laid = bead.filter(|_| (k < inside || !s.all_around) && bridged(open)).and_then(|bead| {
            let strip = extrude_planar_regions(&c.frame, std::slice::from_ref(&c.region), reach[0], reach[1]).ok()?;
            Some((bead, union_all(&[bodies.get(bead)?, &strip]).ok()?))
        });
        match laid {
            Some((bead, body)) => {
                bodies[bead] = body;
                over += open[1] - open[0];
                inner += usize::from(k < inside);
            }
            None => left = true,
        }
    }
    (over > 0.0).then_some((over, inner, left))
}
