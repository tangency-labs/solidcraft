//! What a weld's joint is told before it is welded (#24180 W70, [`crate::weld_inspected`]): a groove's
//! preparation, and a part pulled on through its thickness where another one stands on its face.

use solidcraft_kernel::Body;

use super::{
    DoubleGroove, TOUCH, WeldNotice, arr, comes_out, cross, dot, fillet_joints, fillet_leg_at, joint_faces, on_face, picked, standing_first,
    two_largest, vadd, vscale, vsub, vunit,
};
use crate::weld::WeldSettings;
use crate::weld_groove::GroovePick;
use crate::weld_inspected::{Inspected, Looked, Prepared, heavy, notices as in_unit, pull};

/// What is told of a groove's preparation alone, `prepared` as read; `tube`: between the ends of tubes.
pub(super) fn of_read(s: &WeldSettings, prepared: Option<&Prepared>, tube: bool) -> Vec<WeldNotice> {
    prepared.map_or_else(Vec::new, |read| in_unit(|inches| read.told(s, tube, inches).into_iter().collect(), s.inches))
}

/// What is told of the square ends the butt weld `s` lies on where they touch: no groove and no gap, whatever its symbol
/// asks. `thickness`: the thinner one's; none for a mitre, which ISO 9692-1 has no row for.
pub(super) fn touching(s: &WeldSettings, thickness: Option<f64>, tube: bool) -> Vec<WeldNotice> {
    if s.weld_type == "butt" { of_read(s, Some(&Prepared::shut(thickness)), tube) } else { Vec::new() }
}

/// `notices` of a groove's other side without what is told of its joint: the arrow side's bead has told all of it.
pub(super) fn drop_told(notices: &mut Vec<WeldNotice>) {
    notices.retain(|n| !matches!(n, WeldNotice::Inspected(_) | WeldNotice::InspectedIn { .. }));
}

/// What is told of the groove between `picks` that the weld `s` fills, `prepared` as read; `tube`: between the ends of tubes.
pub(super) fn of_groove(
    s: &WeldSettings,
    picks: [&GroovePick<'_>; 2],
    prepared: Option<&Prepared>,
    double: DoubleGroove,
    tube: bool,
) -> Vec<WeldNotice> {
    let Some(read) = prepared else { return Vec::new() };
    // (one cut from both faces is read over both by [`super::butt_read`], where it is welded from both)
    let cut_once = double == DoubleGroove::No;
    // the part whose own side is a wall of the groove: a plate bevelled for it is cut across its layers
    let pulled = || {
        picks.iter().position(|pick| {
            let sides = two_largest(pick.part);
            pick.faces.iter().any(|face| sides.contains(face))
        })
    };
    let branch = if (read.through || !read.butt) && read.thickness.iter().flatten().any(|t| heavy(*t)) {
        pulled().and_then(|pulled| read.thickness[if read.through { 0 } else { 1 - pulled }])
    } else {
        None
    };
    let look = |inches: bool| -> Vec<Inspected> {
        let prepared = if cut_once { read.told(s, tube, inches) } else { None };
        prepared.into_iter().chain(branch.and_then(|t| pull(Looked::BranchThickness, t, inches))).collect()
    };
    in_unit(look, s.inches)
}

/// `notices` of the weld `s` with what is told of a fillet's joints, and each finding once: a weld built side by
/// side or length by length has it from each.
pub(super) fn told(s: &WeldSettings, parts: &[(&str, &Body)], notices: &mut Vec<WeldNotice>) {
    if s.weld_type == "fillet" {
        let smaller = notices.iter().any(|n| matches!(n, WeldNotice::SizeReduced { .. } | WeldNotice::LegCapped { .. }));
        notices.extend(of_fillet(s, parts, smaller));
    }
    notices.extend(super::tube_foot::told(s, parts));
    let mut seen: Vec<WeldNotice> = Vec::new();
    notices.retain(|n| {
        if !matches!(n, WeldNotice::Inspected(_) | WeldNotice::InspectedIn { .. }) {
            return true;
        }
        let new = !seen.contains(n);
        if new {
            seen.push(n.clone());
        }
        new
    });
}

/// The thickest part that the fillet `s` joins to another one's face, else its leg there; `smaller`: laid smaller
/// than asked, so its leg is not known. Not on a lap, whose plates pull along their layers.
fn of_fillet(s: &WeldSettings, parts: &[(&str, &Body)], smaller: bool) -> Vec<WeldNotice> {
    let Ok(line) = picked(s, "line", parts) else { return Vec::new() };
    let mut pairs: Vec<[usize; 2]> = Vec::new();
    let mut thickest: Option<f64> = None;
    for pick in fillet_joints(&line, parts).0 {
        let Some((pair, on)) = joint_faces(&pick, parts) else { continue };
        // shortcut: the first joint of each two parts; all of them if parts of uneven thickness come up. (Asked before
        // which of them stands, which walks all their edges: a chain has many picks on two parts)
        let two = [on[0].0.min(on[1].0), on[0].0.max(on[1].0)];
        if two[0] == two[1] || pairs.contains(&two) {
            continue;
        }
        pairs.push(two);
        let [stands, floor] = standing_first(pair, on, parts);
        let side = |i: usize| rolled_side(parts[on[i].0].1, on[i].1, pair[i], on[i].2, on[1 - i].2);
        if let (Some(t), Some(_)) = (side(stands), side(floor)) {
            // (read again only where it would be told)
            let (part, face, n) = on[stands];
            let t = if heavy(t) { along_the_joint(parts[part].1, (face, pair[stands], n), on[floor].2, t) } else { t };
            thickest = Some(thickest.map_or(t, |most| most.max(t)));
        }
    }
    let Some(thickest) = thickest else { return Vec::new() };
    let leg = if smaller { None } else { fillet_leg_at(s, parts) };
    let look = |inches: bool| -> Vec<Inspected> {
        let branch = pull(Looked::BranchThickness, thickest, inches);
        branch.or_else(|| pull(Looked::LegOnFace, leg?, inches)).into_iter().collect()
    };
    in_unit(look, s.inches)
}

/// How thick `body` is behind most of its flat face `face`, `t` behind the point `at`: the middle one of that and of
/// [`rolled_side`] a quarter in from each end of the face along the joint. Behind the middle of an I section's flange
/// stands its web, and the section read as deep as it is high (FJ29). A round face keeps `t`.
fn along_the_joint(body: &Body, (face, at, n): (usize, [f64; 3], [f64; 3]), other: [f64; 3], t: f64) -> f64 {
    let Some(along) = body.planar_face(face).and_then(|_| vunit(cross(n, other))) else { return t };
    let edges = body.edge_faces_and_points();
    let own = edges.iter().filter(|(faces, _)| faces.contains(&(face as u32))).flat_map(|(_, points)| points);
    let [from, to] = own.map(|p| dot(vsub(arr(*p), at), along)).fold([f64::INFINITY, f64::NEG_INFINITY], |[from, to], d| [from.min(d), to.max(d)]);
    let there = |share: f64| {
        let (p, n) = on_face(body, face, vadd(at, vscale(along, from + share * (to - from))), TOUCH)?;
        rolled_side(body, face, p, n, other)
    };
    let mut read: Vec<f64> = [0.25, 0.75].into_iter().filter_map(there).chain([t]).collect();
    read.sort_by(f64::total_cmp);
    read.get((read.len() - 1) / 2).copied().unwrap_or(t)
}

/// How thick `body` is behind the point `at` of its face `face` with the outward normal `n`, where that face is a side of
/// it: at least as wide there, along the other face's normal `other`, as the part is thick. `None` for an end.
fn rolled_side(body: &Body, face: usize, at: [f64; 3], n: [f64; 3], other: [f64; 3]) -> Option<f64> {
    const OFF: f64 = 0.05;
    let along = vunit(vsub(other, vscale(n, dot(other, n))))?;
    let (inside, back) = (vsub(at, vscale(n, OFF)), vscale(n, -1.0));
    // (read farther from the joint where the part is cut at a slant there, as [`super::thinner_sheet`] does)
    let thick = [0.0, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0].into_iter().find_map(|step| {
        let (far, _, out) = comes_out(body, vadd(inside, vscale(along, step)), back)?;
        (dot(out, back) > 0.99).then_some(far + OFF)
    })?;
    // (a round part is read half its wall in: across a tube just under its skin it is no wider than a few mm)
    let deep = if body.planar_face(face).is_some() { inside } else { vsub(at, vscale(n, thick / 2.0)) };
    let wide = comes_out(body, deep, along)?.0 + comes_out(body, deep, vscale(along, -1.0))?.0;
    // (a round bar is as wide as it is thick half way through)
    (thick <= wide + OFF).then_some(thick)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tubes of radius 30.15 with walls 3 and 4, a bar welded along their top: the wall is a side of them, whichever it
    /// is. (0.05 under the skin they are 2 root(0.1 x 30.15) = 3.5 wide; half a wall of 4 in, 2 root(30.15^2 - 28.15^2)
    /// = 21.6.) The end of a plate 10 thick and 100 long is none of its sides, its top is.
    #[test]
    fn a_tube_s_wall_is_a_side_of_it_w70() {
        let round = |r: f64| solidcraft_kernel::cylinder([0.0, -50.0, 0.0].into(), [0.0, 1.0, 0.0].into(), r, 100.0).unwrap();
        for wall in [3.0, 4.0] {
            let tube = solidcraft_kernel::boolean(&round(30.15), &round(30.15 - wall), solidcraft_kernel::BoolOp::Cut).unwrap().unwrap();
            let at = [0.0, 0.0, 30.15];
            let (_, face) = tube.nearest_face(at.into()).unwrap();
            let thick = rolled_side(&tube, face, at, [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]);
            assert!(thick.is_some_and(|t| (t - wall).abs() < 1e-3), "wall {wall}: {thick:?}");
        }
        let plate = crate::weld_motion_tests::block([0.0; 3], [100.0, 40.0, 10.0]);
        let side = |at: [f64; 3], n: [f64; 3], other: [f64; 3]| rolled_side(&plate, plate.nearest_face(at.into()).unwrap().1, at, n, other);
        assert_eq!(side([100.0, 20.0, 5.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]), None);
        assert!(side([50.0, 20.0, 10.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]).is_some_and(|t| (t - 10.0).abs() < 1e-3));
    }

    /// FJ29: an I section 80 x 80, flanges 8, web 6 (x 37 to 43), 80 long. Behind the middle of a flange's outer face the line in
    /// runs through the web to the far flange, 80; a quarter in from its ends, x 20 and 60, the flange is 8 thick: 8, 8, 80,
    /// the middle one 8. A bar 40 thick is 40 at all three.
    #[test]
    fn an_i_section_is_as_thick_as_its_flange_fj29() {
        use crate::weld_motion_tests::block;
        let join = |a: &Body, b: &Body| solidcraft_kernel::boolean(a, b, solidcraft_kernel::BoolOp::Union).unwrap().unwrap();
        let web = block([37.0, 8.0, 0.0], [43.0, 72.0, 80.0]);
        let flanges = [0.0, 72.0].map(|y| block([0.0, y, 0.0], [80.0, y + 8.0, 80.0]));
        let section = join(&join(&flanges[0], &web), &flanges[1]);
        let bar = block([0.0; 3], [80.0, 40.0, 80.0]);
        let (at, n, up) = ([40.0, 0.0, 5.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0]);
        for (body, straight_in, want) in [(&section, 80.0, 8.0), (&bar, 40.0, 40.0)] {
            let face = body.nearest_face(at.into()).unwrap().1;
            let t = rolled_side(body, face, at, n, up).unwrap();
            assert!((t - straight_in).abs() < 1e-3, "{t}");
            let t = along_the_joint(body, (face, at, n), up, t);
            assert!((t - want).abs() < 1e-3, "{t}, not {want}");
        }
    }
}
