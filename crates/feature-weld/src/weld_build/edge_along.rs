//! An edge clicked where nothing stands beside it (W435): a long bar's edge past the end of the gusset it
//! lies on. The point is read as the nearest one along the same edge where its joint is, so everything asked
//! of the weld reads the edge as it reads one clicked there. The saved pick stays as it was clicked. The same
//! for an edge clicked over a slot in the part it lies on, however deep, whose floor, or the part under a slot right
//! through, is near enough to pass for a part a gap away (W556), and over a step too deep to weld (W569).

use solidcraft_kernel::Body;

use super::{
    EdgeCurveKind, GAP_SLACK, Picked, TOUCH, arr, box_beyond, boxes_beyond, corner_as_faces, distance_within, dot, find_joints, holds, kept, on_face,
    one_face, to_segment, told, vadd, vscale, vsub, vunit,
};
use crate::weld_joints::{DEFAULT_REACH_MM, FoundJoint, JointKind};

/// A click further off a part than this (mm) is not on it: in the middle of a slit 0.1 wide it is
/// [`TOUCH`] off either side (B33-8).
const ON_IT: f64 = 1e-3;

/// An edge's part and index, its point, which kinds of joint were looked for along it, and the widest gap.
pub(super) type Asked = (usize, usize, [u64; 3], [bool; 2], u64);

/// A click as [`super::weld_type_for`] has it.
type Click<'a> = (&'a str, usize, bool, [f64; 3]);

/// The pick `p`, an edge clicked beside no other part put where one of the joints `kinds` runs along it.
/// Any other pick, and an edge with no such joint, as it is. `bridged`: the widest gap the weld takes (mm).
pub(super) fn at_the_joint(p: Picked, kinds: &[JointKind], bridged: f64, parts: &[(&str, &Body)]) -> Picked {
    let Some(at) = p.at.filter(|_| p.edge) else { return p };
    let asked = [JointKind::InsideCorner, JointKind::Flush].map(|kind| kinds.contains(&kind));
    let key: Asked = (p.part, p.index, at.map(f64::to_bits), asked, bridged.to_bits());
    let at = kept(
        parts,
        |a| a.along.get(&key).copied(),
        |a, found| {
            a.along.insert(key, found);
        },
        || moved(&p, at, kinds, bridged, parts).unwrap_or(at),
    );
    Picked { at: Some(at), ..p }
}

/// [`at_the_joint`] for each edge of `picks`, the weld type not known yet.
pub(super) fn clicks<'a>(picks: &[Click<'a>], parts: &[(&str, &Body)]) -> Vec<Click<'a>> {
    let kinds = [JointKind::InsideCorner, JointKind::Flush];
    picks
        .iter()
        .map(|&(name, index, edge, at)| {
            let part = parts.iter().position(|(n, _)| *n == name);
            let read = part.map(|part| at_the_joint(Picked { part, index, at: Some(at), edge }, &kinds, DEFAULT_REACH_MM, parts));
            (name, index, edge, read.and_then(|p| p.at).unwrap_or(at))
        })
        .collect()
}

fn moved(p: &Picked, at: [f64; 3], kinds: &[JointKind], bridged: f64, parts: &[(&str, &Body)]) -> Option<[f64; 3]> {
    let body = parts[p.part].1;
    let others = parts.iter().enumerate().filter(|(o, (_, other))| *o != p.part && !boxes_beyond(body, other, DEFAULT_REACH_MM));
    let others: Vec<&Body> = others.map(|(_, (_, other))| *other).collect();
    if others.is_empty() {
        return None;
    }
    let edges = body.edge_faces_and_points();
    let (_, points) = edges.get(p.index)?;
    // (a corner or a seam of its own part is no joint with another)
    let own = || corner_as_faces(at, parts).is_some() || told::one_part_seam(parts, p).is_some();
    if !matches!(body.edge_curve_kind(p.index), EdgeCurveKind::Line) {
        let gap = |k: usize| distance_within(others[k], at, DEFAULT_REACH_MM);
        let under = (0..others.len()).min_by(|&x, &y| gap(x).total_cmp(&gap(y)))?;
        let off = gap(under);
        let held = || others.iter().any(|other| distance_within(other, at, DEFAULT_REACH_MM) <= DEFAULT_REACH_MM && holds(other, at));
        if off <= TOUCH || held() || own() {
            return None;
        }
        // (over a slot or a step: where the edge lies on the part clicked over, or on one lying on that. Another
        // part a step lower beside it keeps its own joint)
        let over = |q: [f64; 3]| off > DEFAULT_REACH_MM || distance_within(others[under], q, off + TOUCH) <= off + TOUCH;
        let inner = points.get(1..points.len().checked_sub(1)?)?.iter().map(|q| arr(*q));
        let far = |q: &[f64; 3]| to_segment(at, [*q; 2]);
        let lies = |q: [f64; 3]| others.iter().any(|other| distance_within(other, q, TOUCH) <= TOUCH);
        return inner.filter(|&q| lies(q) && over(q)).min_by(|x, y| far(x).total_cmp(&far(y)));
    }
    let ends = [arr(*points.first()?), arr(*points.last()?)];
    let run = vsub(ends[1], ends[0]);
    let way = vunit(run)?;
    // (a part ending right at the click, a mm to each side: its end is not where the edge lies on it)
    let round = [0.0, -1.0, 1.0].map(|k| vadd(at, vscale(way, k)));
    let beside = |other: &&Body| round.iter().filter(|&&q| to_segment(q, ends) <= TOUCH).all(|&q| stands_beside(other, q, way));
    let by: Vec<usize> = (0..others.len()).filter(|&k| beside(&others[k])).collect();
    // (off every one of them: across a gap from its joint, or over a slot or a step, told apart below)
    let on_one = |&k: &usize| distance_within(others[k], at, TOUCH) <= ON_IT || holds(others[k], at);
    if by.iter().any(on_one) || own() {
        return None;
    }
    let along = |j: &FoundJoint| {
        let off = j.gap.into_iter().map(f64::abs).fold(TOUCH, |far, gap| far.max(gap + TOUCH));
        kinds.contains(&j.kind) && j.arc.is_none() && j.path.iter().all(|&q| to_segment(q, ends) <= off)
    };
    let found = others.iter().enumerate().map(|(k, other)| (k, find_joints([body, *other], DEFAULT_REACH_MM).unwrap_or_default()));
    let joints: Vec<(usize, FoundJoint)> = found.flat_map(|(k, found)| found.into_iter().map(move |j| (k, j))).filter(|(_, j)| along(j)).collect();
    let place = |q: [f64; 3]| dot(vsub(q, ends[0]), way);
    let click = place(at);
    let span = |j: &FoundJoint| {
        let [s, e] = j.path.map(place);
        [s.min(e), s.max(e)]
    };
    let corner = |j: &FoundJoint| j.kind == JointKind::InsideCorner;
    // the corner at the click: its part, and how far the edge stands off it
    let off = |j: &FoundJoint| j.gap[0].abs().min(j.gap[1].abs());
    let at_click = |j: &FoundJoint| corner(j) && span(j)[0] - ON_IT <= click && click <= span(j)[1] + ON_IT;
    let here = joints.iter().filter(|(_, j)| at_click(j)).min_by(|x, y| off(&x.1).total_cmp(&off(&y.1)));
    // the corners beside it that the edge lies nearer in; with none at the click, those of the parts beside it
    let nearer =
        |(k, j): &(usize, FoundJoint)| corner(j) && here.map_or(by.contains(k), |(_, under)| j.gap[0].abs().max(j.gap[1].abs()) + TOUCH < off(under));
    let nearer: Vec<&(usize, FoundJoint)> = joints.iter().filter(|one| nearer(one)).collect();
    // over a slot: one part on both sides of the click, over the part at the click or that part itself (a part a
    // step lower between two others keeps its own joint, B14-5)
    let over = |k: usize, j: &FoundJoint| here.is_none_or(|(o, u)| *o == k || span(u)[0].max(span(j)[0]) + TOUCH < span(u)[1].min(span(j)[1]));
    let side = |k: usize, before: bool| nearer.iter().any(|(o, j)| *o == k && over(k, j) && (span(j)[0] < click) == before);
    let slot = (0..others.len()).any(|k| side(k, true) && side(k, false));
    // over a step too deep to weld. (One the weld bridges is welded itself, as clicked; and another part too low
    // beside the one the edge lies on is refused, not that one welded: W560)
    // (with no corner at the click, a floor that is not flat: with air between it and the edge. A sheet's top edge
    // over the plate it lies on names their lap. However shallow where the edge lies on that part further on: no
    // builder bridges such a floor then, whatever gap the weld's standard allows)
    let hollow = |k: usize| {
        let to = others[k].nearest_face(at.into()).and_then(|(d, face)| Some((d, on_face(others[k], face, at, d + TOUCH)?.0)));
        let nearest = nearer.iter().filter(|(o, _)| *o == k).map(|(_, j)| j.gap[0].abs().max(j.gap[1].abs())).fold(f64::INFINITY, f64::min);
        let past = |d: f64| nearest + TOUCH < d && (nearest <= GAP_SLACK || d > bridged + GAP_SLACK);
        to.is_some_and(|(d, foot)| past(d) && distance_within(body, vscale(vadd(at, foot), 0.5), TOUCH) > TOUCH)
    };
    let step = match here {
        Some((_, j)) => off(j) > bridged + GAP_SLACK,
        None => by.iter().any(|&k| hollow(k)),
    };
    let meant: Vec<&(usize, FoundJoint)> = if slot || step {
        nearer.into_iter().filter(|(k, j)| over(*k, j)).collect()
    } else if by.is_empty() || here.is_some_and(|(k, _)| !by.contains(k)) {
        // (nothing beside the click, or a stretch that ends just there)
        joints.iter().collect()
    } else {
        return None;
    };
    // the nearest of those the weld bridges, else the nearest; at a slot's very edge, where two are at the click,
    // the one the edge lies nearer in
    let rank = |j: &FoundJoint| (j.gap[0].min(j.gap[1]) > bridged + GAP_SLACK, (to_segment(at, j.path) - ON_IT).max(0.0), off(j));
    let before = |x: &FoundJoint, y: &FoundJoint| {
        let ((far_x, along_x, off_x), (far_y, along_y, off_y)) = (rank(x), rank(y));
        far_x.cmp(&far_y).then(along_x.total_cmp(&along_y)).then(off_x.total_cmp(&off_y))
    };
    let (_, nearest) = meant.into_iter().min_by(|(_, x), (_, y)| before(x, y))?;
    // (on the edge itself: across a gap the joint's line may be the other part's)
    let t = place(one_face::along(nearest.path, at));
    Some(vadd(ends[0], vscale(way, t.clamp(0.0, dot(run, way)))))
}

/// Whether `other` lies beside an edge at its point `q`, within the reach joints are looked for in, and not
/// ahead of it along the edge (`way`).
fn stands_beside(other: &Body, q: [f64; 3], way: [f64; 3]) -> bool {
    if box_beyond(other, q, DEFAULT_REACH_MM) {
        return false;
    }
    let Some((d, face)) = other.nearest_face(q.into()) else { return false };
    if d <= TOUCH || matches!(other.classify_point(q.into()), Ok(solidcraft_kernel::PointClass::Inside)) {
        return true;
    }
    // (more across the edge than along it)
    let across = |(v, _): ([f64; 3], [f64; 3])| dot(vsub(v, q), way).abs() <= d * std::f64::consts::FRAC_1_SQRT_2;
    // (one just as far off as joints are looked for may be found as none)
    d <= DEFAULT_REACH_MM - TOUCH && on_face(other, face, q, d + TOUCH).is_some_and(across)
}
