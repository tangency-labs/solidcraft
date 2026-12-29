//! A butt weld on a seam with no groove: plates, bent sheets or pipes whose square ends touch. By
//! default the seam's flat mark (Q98); a Convex or Blended face, a root bead or a depth asked is built
//! too (B20-4, B7-U4), with a touching mitre's sizes, as on a flush corner ([`super::flush_corner`]).

use cad_geom::det::DetMath;
use cad_geom::fold::Fold;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Seg2, Vec2};
use solidcraft_kernel::{Body, extrude_planar_regions};

use super::{
    BLEND_OVERLAP, BuiltWeld, FACE_HEIGHT, GAP_SLACK, JointKind, MARK_HEIGHT, MITRE_TOES, NoGroove, ROOT_BEAD, Result, TOUCH, WeldBuildRefusal,
    WeldNotice, distance, dot, joints_between, lies_in_any, size, vadd, vscale, vsub,
};
use crate::weld::WeldSettings;
use crate::weld_groove::{GroovePick, Seam};
use crate::weld_groove_bent::{BentPick, BentSeam};
use crate::weld_groove_revolved::RevolvedFill;
use crate::weld_mitre::{BACK_SHARE, RUN_OUT_LIFT, arc3};

pub(super) const NO_HOLLOW: &str =
    "a concave face is not built on a flush seam with no groove, there is nothing to hollow out: choose Standard, Flat, Convex or Blended toes";
pub(super) const NO_HOLLOW_ROUND_A_TAB: &str =
    "a concave face is not built round a flush tab, the gap beside it is too narrow to hollow out: choose Standard, Flat, Convex or Blended toes";

/// A raised face asked of one weld through both sides: [`super::butt`] then lays each side by itself.
const LAID_FROM_EACH_SIDE: WeldBuildRefusal = WeldBuildRefusal::Picks("a raised face on a seam with no groove is laid from each side");

/// Parts of its full height a root bead too high for its width is lowered to, as in a groove.
pub(super) const LOWER: [f64; 4] = [1.0, 0.6, 0.35, 0.2];

/// Whether `s` asks for a face that stands up off the seam; refused where it is a hollow one.
fn raised(s: &WeldSettings) -> Result<bool> {
    if s.face == "concave" && !s.blend_toes {
        return Err(WeldBuildRefusal::WrongJoint(NO_HOLLOW));
    }
    Ok(s.blend_toes || s.face == "convex")
}

/// The full height of the root bead `s` asks for from the arrow side, in a gap; where the parts touch: [`full_root`].
pub(super) fn root_height(s: &WeldSettings) -> Option<f64> {
    match s.root.as_str() {
        _ if s.both_sides => None,
        "melt_through" => Some(s.root_height.unwrap_or(ROOT_BEAD)),
        "backing_run" => Some(2.0 * ROOT_BEAD),
        _ => None,
    }
}

/// Whether the butt weld `s` is picked where the parts' flush faces touch along the seam: a square groove.
/// Asked where neither part shows a groove face, for the panel opened such a seam as a V.
pub(super) fn square(s: &WeldSettings, parts: &[(&str, &Body)]) -> bool {
    joints_between(s, parts, Some(JointKind::Flush), "a butt weld needs two plates")
        .is_ok_and(|(_, joints, _)| !joints.is_empty() && joints.iter().all(|j| j.gap.iter().all(|g| g.abs() <= GAP_SLACK)))
}

/// How far `faces` of `body` reach from `from` along unit `way`; no limit where that is not read.
fn room(body: &Body, faces: &[usize], from: [f64; 3], way: [f64; 3]) -> f64 {
    let ends = body.face_boundary_ends(faces, way.into()).ok().flatten();
    ends.map_or(f64::INFINITY, |ends| ends.map(|v| dot(vsub(v.into(), from), way)).into_iter().fold(0.0, f64::max))
}

/// How far under the seam a side of radius `round` ([`NoGroove::round`]) lies, `half` beside it; negative over it, in a
/// bore. 0 for flat sides.
fn fall(round: Option<f64>, half: f64) -> f64 {
    round.map_or(0.0, |r| r - r.signum() * (r * r - half * half).max(0.0).sqrt())
}

/// Half the width between its outer toes and the height `s` asks for a raised face.
fn asked_face(s: &WeldSettings) -> [f64; 2] {
    let half = s.size.get("w").copied().unwrap_or(MITRE_TOES) / 2.0 + if s.blend_toes { s.overlap.unwrap_or(BLEND_OVERLAP) } else { 0.0 };
    [half, s.size.get("h").copied().unwrap_or(FACE_HEIGHT)]
}

/// [`asked_face`] as [`face`] lays it.
fn face_laid(s: &WeldSettings, room: [f64; 2], round: Option<f64>) -> [f64; 2] {
    let [asked, h] = asked_face(s);
    let half = asked.min(room[0].min(room[1]));
    // (higher than half a circle over its toes it would bulge out past them)
    [half, h.min(half - fall(round, half).max(0.0))]
}

/// [`cap`] with the sizes `s` gives (a mitre's where it gives none) on `seam`, between surfaces that
/// reach `room` to its left and right, `round` as [`NoGroove::round`] gives it; `None`, told, where a step or an edge leaves no room for one.
pub(super) fn face(s: &WeldSettings, seam: &Seam, room: [f64; 2], round: Option<f64>, told: &mut Vec<WeldNotice>) -> Option<Region2> {
    let [half, height] = face_laid(s, room, round);
    face_told(s, room, [half, height], cap(seam, half, height, room, round, s.blend_toes), told)
}

/// The section `region` of a face laid `half` wide to each side and `height` high, what differs from the sizes `s` asks
/// for told; `None`, told, where there is none.
fn face_told(s: &WeldSettings, room: [f64; 2], [half, height]: [f64; 2], region: Option<Region2>, told: &mut Vec<WeldNotice>) -> Option<Region2> {
    let (near, [asked, h]) = (room[0].min(room[1]), asked_face(s));
    if region.is_none() {
        told.push(WeldNotice::Curved("There is no room beside the seam for the face asked: its flat mark is drawn.".to_owned()));
        return None;
    }
    if half < asked - GAP_SLACK && (s.size.contains_key("w") || s.overlap.is_some()) {
        told.push(WeldNotice::Curved(format!(
            "The seam lies {near:.2} mm from an edge: the bead is drawn {:.2} mm wide there, not {:.2} mm.",
            2.0 * half,
            2.0 * asked
        )));
    }
    if height < h {
        told.push(WeldNotice::FaceHeightReduced { asked: h, height });
    }
    region
}

/// A bead's section on `seam`, its toes `half` to each side and its crest `height` over the higher
/// surface: one arc, or with `blended` toes that run out at a mitre's lift. Over a step each side rises
/// to the crest by itself, the lower one as wide as it is high at least. `None` for no size, or where
/// a side is higher than the `room` there is wide. On sides of radius `round` its toes and its base lie
/// on them, the height still measured at the seam.
fn cap(seam: &Seam, half: f64, height: f64, room: [f64; 2], round: Option<f64>, blended: bool) -> Option<Region2> {
    if !(half.is_finite() && half > GAP_SLACK && height.is_finite() && height > 0.0) {
        return None;
    }
    // worked out with the seam's normal up, `up` turning it over for an underside
    let up = if seam.normal.y > 0.0 { 1.0 } else { -1.0 };
    let at = |x: f64, z: f64| [seam.at.x + x, seam.at.y + up * z];
    let line = |a: [f64; 2], b: [f64; 2]| Seg2::Line { a: Vec2::new(a[0], a[1]), b: Vec2::new(b[0], b[1]) };
    let crest = height + seam.step.max(0.0);
    let round = round.filter(|_| seam.step.abs() <= 0.0);
    if round.is_some_and(|r| r.abs() < half) {
        return None;
    }
    let fall = fall(round, half);
    // each side: which way it lies, its surface's level, how far out its toe
    let side = |way: f64, level: f64, room: f64| {
        let run = half.max(crest - level).min(room);
        (crest - level <= run + GAP_SLACK).then_some((way, level, run))
    };
    let (left, right) = (side(-1.0, -fall, room[0])?, side(1.0, seam.step - fall, room[1])?);
    // anticlockwise: along the surfaces from `a` to `b`, back over the crest
    let (a, b) = if up > 0.0 { (left, right) } else { (right, left) };
    let toe = |(way, level, run): (f64, f64, f64)| at(way * run, level);
    let stepped = seam.step.abs() > 0.0;
    let mut base = vec![toe(a)];
    if stepped {
        base.extend([at(0.0, a.1), at(0.0, b.1)]);
    }
    base.push(toe(b));
    let mut segs: Vec<Seg2> = match round {
        Some(_) => vec![arc3(toe(a), at(0.0, 0.0), toe(b))],
        None => base.windows(2).map(|p| line(p[0], p[1])).collect(),
    };
    if !blended && !stepped {
        segs.push(arc3(toe(b), at(0.0, crest), toe(a)));
        return Some(Region2 { outer: Loop2 { segs }, holes: Vec::new() });
    }
    // from a toe up to the crest, level there; `back` the other way
    let rise = |(way, level, run): (f64, f64, f64), back: bool| {
        let p = if blended {
            let k = run / 2.5;
            // (the lift is from the side itself, which leans at a toe on a round one)
            let lift = RUN_OUT_LIFT + round.map_or(0.0, |r| (run / r).clamp(-1.0, 1.0).det_asin());
            let (dx, dy) = (k * lift.det_cos(), k * lift.det_sin());
            [at(way * run, level), at(way * (run - dx), level + dy), at(way * k, crest), at(0.0, crest)]
        } else {
            let rise = crest - level;
            let r = (run * run + rise * rise) / (2.0 * rise);
            let turn = run.det_atan2(r - rise) / 2.0;
            let middle = at(way * r * turn.det_sin(), crest - r + r * turn.det_cos());
            let (from, to) = (at(way * run, level), at(0.0, crest));
            return if back { arc3(to, middle, from) } else { arc3(from, middle, to) };
        };
        let [p0, p1, p2, p3] = p.map(|p| Vec2::new(p[0], p[1]));
        if back { Seg2::Cubic { p0: p3, p1: p2, p2: p1, p3: p0 } } else { Seg2::Cubic { p0, p1, p2, p3 } }
    };
    segs.extend([rise(b, false), rise(a, true)]);
    Some(Region2 { outer: Loop2 { segs }, holes: Vec::new() })
}

/// [`cap`] over a seam whose two sides lean off it as `fold` gives them, a pipe's and a cone's: from toe to toe along both,
/// back over the crest, which stands `height` out at the seam, or in a hollow off the line between the toes, as on a mitre.
fn cap_on_fold(fold: &Fold, half: f64, height: f64, blended: bool) -> Option<Region2> {
    if !(half.is_finite() && half > GAP_SLACK && height.is_finite() && height > 0.0) {
        return None;
    }
    let base = fold.base(half);
    let (a, b) = (*base.first()?, *base.last()?);
    let mut segs: Vec<Seg2> = base.windows(2).map(|p| Seg2::Line { a: p[0], b: p[1] }).collect();
    if blended {
        segs.extend(fold.run_outs(half, height, RUN_OUT_LIFT).map(|[p0, p1, p2, p3]| Seg2::Cubic { p0, p1, p2, p3 }));
    } else {
        segs.push(arc3([b.x, b.y], fold.crest(half, height).into(), [a.x, a.y]));
    }
    Some(Region2 { outer: Loop2 { segs }, holes: Vec::new() })
}

/// The root bead asked on `seam`, as wide as its flat mark: as high as asked, then the lower ones, each
/// with its height, that are no higher than half a circle.
fn root_beads(seam: &Seam, height: f64) -> Vec<(f64, Region2)> {
    let half = seam.mark_width() / 2.0;
    let fitting = LOWER.into_iter().map(|k| k * height).filter(|h| *h <= half);
    fitting.filter_map(|h| Some((h, cap(seam, half, h, [f64::INFINITY; 2], None, false)?))).collect()
}

/// The full height of the root bead `s` asks for behind parts that touch, whose `front` is raised so far to each side and so
/// high ([`face_laid`]), or `None` for the flat mark.
fn full_root(s: &WeldSettings, front: Option<[f64; 2]>) -> Option<f64> {
    let height = root_height(s)?;
    Some(if s.root == "backing_run" { front.map_or(MARK_HEIGHT, |[_, high]| BACK_SHARE * high) } else { height })
}

/// The root beads to try on `seam`, behind such a `front`, the one asked first, each with its height. A backing run is the
/// front at [`BACK_SHARE`] of its size, else the flat mark (`None`) at that share of its width; melt-through as [`root_beads`].
fn roots(s: &WeldSettings, seam: &Seam, front: Option<[f64; 2]>) -> Vec<(f64, Option<Region2>)> {
    let Some(height) = full_root(s, front) else { return Vec::new() };
    if s.root != "backing_run" {
        return root_beads(seam, height).into_iter().map(|(h, region)| (h, Some(region))).collect();
    }
    let raised = front.and_then(|[half, _]| cap(seam, BACK_SHARE * half, height, [f64::INFINITY; 2], None, s.blend_toes));
    raised.map(|region| (height, Some(region))).into_iter().chain([(MARK_HEIGHT, None)]).collect()
}

/// [`roots`], the flat mark as a section too: on a level seam.
fn root_sections(s: &WeldSettings, seam: &Seam, front: Option<[f64; 2]>) -> Vec<(f64, Region2)> {
    roots(s, seam, front).into_iter().map(|(h, region)| (h, region.unwrap_or_else(|| mark(seam, BACK_SHARE)))).collect()
}

/// What the user is told of a depth asked on plates `thickness` thick, and whether the weld stops short
/// of their back.
fn depth_told(s: &WeldSettings, thickness: f64, told: &mut Vec<WeldNotice>) -> Result<bool> {
    if s.penetration != "partial" {
        return Ok(false);
    }
    let depth = size(s, "s")?;
    let short = depth < thickness;
    told.push(WeldNotice::Curved(if short {
        format!("The parts touch, so the {depth:.2} mm the weld goes into them is not drawn: its bead lies on the welded side.")
    } else {
        format!("The depth asked, {depth:.2} mm, is all of the {thickness:.2} mm thickness: the weld goes right through.")
    }));
    Ok(short)
}

/// The weld on the seam `ng` between plates `pair` of `parts`, `outer` their faces on the side welded.
/// `through`: one weld for both sides, which a raised face is not, each side having a room of its own.
pub(super) fn laid(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    pair: [usize; 2],
    outer: [&[usize]; 2],
    through: bool,
    ng: &NoGroove,
) -> Result<BuiltWeld> {
    let raised = raised(s)?;
    // (no flat mark is read under round sides, a shell's bore: it is laid from there, W672)
    let round = || pair.iter().zip(outer).any(|(&part, faces)| faces.iter().any(|&f| parts[part].1.planar_face(f).is_none()));
    if through && (raised || (ng.other.is_none() && round())) {
        return Err(LAID_FROM_EACH_SIDE);
    }
    let mut notices = vec![WeldNotice::NoHollow { why: NO_HOLLOW }];
    notices.extend(super::pulled::touching(s, Some(ng.arrow.thickness), false));
    let bead = |region: &Region2| extrude_planar_regions(&ng.frame, std::slice::from_ref(region), ng.along[0], ng.along[1]);
    let x: [f64; 3] = ng.frame.x.into();
    let from = in_space(&ng.frame, ng.arrow.at);
    let beside = [room(parts[pair[0]].1, outer[0], from, vscale(x, -1.0)), room(parts[pair[1]].1, outer[1], from, x)];
    let top = if raised { face(s, &ng.arrow, beside, ng.round, &mut notices) } else { None };
    let front = top.as_ref().map(|_| face_laid(s, beside, ng.round));
    let mut bodies = vec![match top {
        Some(region) => bead(&region)?,
        None => ng.mark(&ng.arrow, ng.arrow.mark_width(), MARK_HEIGHT)?,
    }];
    // (a partial penetration weld does not come through to the back, B8-7)
    let short = depth_told(s, ng.arrow.thickness, &mut notices)?;
    if let Some(height) = full_root(s, front) {
        // (a raised run's toes on the parts' backs, which are read as far out as the flat mark reaches)
        let on_backs = |under: &Seam| {
            let half = front.map_or(0.0, |[half, _]| BACK_SHARE * half);
            let toe = |way: f64| vadd(in_space(&ng.frame, under.at), vscale(x, way * half));
            pair.iter().zip([-1.0, 1.0]).all(|(&part, way)| distance(parts[part].1, toe(way)) <= under.step.abs() + TOUCH)
        };
        let mut root = None;
        for (under, (h, region)) in ng.other.iter().flat_map(|under| roots(s, under, front).into_iter().map(move |run| (under, run))) {
            let run = match region {
                Some(_) if s.root == "backing_run" && !on_backs(under) => continue,
                Some(region) => bead(&region)?,
                None => ng.mark(under, BACK_SHARE * under.mark_width(), MARK_HEIGHT)?,
            };
            if !lies_in_any(&run, parts.iter().map(|(_, part)| *part))? {
                root = Some((h, run));
                break;
            }
        }
        if let Some((h, run)) = root {
            bodies.push(run);
            if h < height {
                notices.push(WeldNotice::RootBead { height: Some(h) });
            }
            return Ok(BuiltWeld { bodies, notices });
        }
        notices.push(WeldNotice::RootBead { height: None });
    }
    // (the other side's raised face is laid from there)
    if let Some(other) = ng.other.as_ref().filter(|_| !short && !(raised && s.both_sides)) {
        let mark = ng.mark(other, other.mark_width(), MARK_HEIGHT)?;
        // none where a third part covers the root (a rib under it, pg-guide-s2 BF12): the
        // groove reads only the two plates' undersides
        let others = parts.iter().enumerate().filter(|(i, _)| !pair.contains(i)).map(|(_, (_, part))| *part);
        if !lies_in_any(&mark, others)? {
            bodies.push(mark);
        }
    }
    Ok(BuiltWeld { bodies, notices })
}

fn in_space(frame: &Plane, p: Vec2) -> [f64; 3] {
    vadd(frame.origin.into(), vadd(vscale(frame.x.into(), p.x), vscale(frame.y.into(), p.y)))
}

/// [`laid`] along the touching ends of bent sheets `pair` of `parts`, round their bends; a face or a root
/// bead a bend is too tight for becomes the flat mark, told. `None` for ends with a groove between them.
pub(super) fn round_bends(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    pair: [usize; 2],
    picks: [&BentPick<'_>; 2],
    through: bool,
) -> Result<Option<BuiltWeld>> {
    let Some(seam) = BentSeam::read(picks)? else { return Ok(None) };
    let raised = raised(s)?;
    if through && raised {
        return Err(LAID_FROM_EACH_SIDE);
    }
    // (how large a raised face is laid)
    let mut front = None;
    let mut built = BuiltWeld { bodies: Vec::new(), notices: vec![WeldNotice::NoHollow { why: NO_HOLLOW }] };
    built.notices.extend(seam.told().cloned().map(WeldNotice::Groove));
    let [arrow, under] = seam.seams;
    built.notices.extend(super::pulled::touching(s, Some(arrow.thickness), false));
    let mut face_asked = None;
    if raised {
        let beside = [(picks[0], -1.0), (picks[1], 1.0)].map(|(pick, way)| room(pick.part, pick.outer, seam.from, vscale(seam.across, way)));
        face_asked = face(s, &arrow, beside, None, &mut built.notices);
        front = face_asked.as_ref().map(|_| face_laid(s, beside, None));
    }
    let bend = |what: &str| WeldNotice::Curved(format!("The bend is too tight for {what} there."));
    let mut refused = None;
    let mut lay = |region: &Region2| seam.swept(region).map_err(|e| refused = Some(e)).ok();
    if let Some(region) = &face_asked {
        built.bodies.extend(lay(region));
        if built.bodies.is_empty() {
            front = None;
            built.notices.push(bend("the face asked: the seam's flat mark is drawn"));
        }
    }
    if built.bodies.is_empty() {
        built.bodies.extend(lay(&mark(&arrow, 1.0)));
        if built.bodies.is_empty() {
            built.notices.push(bend("the seam's mark on this side: none is drawn"));
        }
    }
    let short = depth_told(s, arrow.thickness, &mut built.notices)?;
    // (a raised face on both sides: the other one is laid from there)
    if !(raised && s.both_sides) {
        // shortcut: the backs of bent sheets are taken to run on beside the seam as far as the run is wide; read them where
        // one is narrower
        let mut runs = root_sections(s, &under, front);
        if !short {
            runs.push((0.0, mark(&under, 1.0)));
        }
        let covering = || parts.iter().enumerate().filter(|(i, _)| !pair.contains(i)).map(|(_, (_, part))| *part);
        let mut laid = None;
        for (h, region) in &runs {
            let Some(run) = lay(region) else { continue };
            // (none under the root where a third part covers it)
            if !lies_in_any(&run, covering())? {
                laid = Some((*h, run));
                break;
            }
        }
        let high = laid.as_ref().map_or(0.0, |(h, _)| *h);
        match full_root(s, front) {
            Some(height) if high < height => built.notices.push(WeldNotice::RootBead { height: (high > 0.0).then_some(high) }),
            _ => {}
        }
        built.bodies.extend(laid.map(|(_, run)| run));
    }
    match refused {
        Some(e) if built.bodies.is_empty() => Err(e.into()),
        _ => Ok(Some(built)),
    }
}

/// The seam's flat mark as a section (Q98), at `share` of its width.
fn mark(seam: &Seam, share: f64) -> Region2 {
    let up = if seam.normal.y > 0.0 { MARK_HEIGHT } else { -MARK_HEIGHT };
    let (half, other) = (share * seam.mark_width() / 2.0, seam.at.y + up);
    let (lo, hi) = (seam.at.y.min(other), seam.at.y.max(other));
    let corners = [(-half, lo), (half, lo), (half, hi), (-half, hi)].map(|(x, y)| Vec2::new(seam.at.x + x, y));
    Region2 { outer: Loop2::polygon(&corners), holes: Vec::new() }
}

/// Whether `r` is the mark of round parts whose ends touch, with no groove filled.
pub(super) fn is_mark(r: &RevolvedFill) -> bool {
    r.fill.channel_depth <= 0.0 && r.fill.filled_depth <= 0.0
}

/// The mark `r` round touching pipes between `parts` with the face `s` asks for on it, `outer` their
/// faces on the side welded, what the user is told, and how large a raised face is laid ([`face_laid`]). `through`: as
/// [`laid`]'s, the mark in the bore too.
pub(super) fn round(
    s: &WeldSettings,
    parts: [&Body; 2],
    outer: [&[usize]; 2],
    through: bool,
    mut r: RevolvedFill,
) -> Result<(RevolvedFill, Vec<WeldNotice>, Option<[f64; 2]>)> {
    if through {
        return Err(LAID_FROM_EACH_SIDE);
    }
    let mut told = vec![WeldNotice::NoHollow { why: NO_HOLLOW }];
    let raised = raised(s)?;
    let seam = r.seam();
    let toe = seam.at;
    depth_told(s, seam.thickness, &mut told)?;
    told.extend(super::pulled::touching(s, Some(seam.thickness), r.between_tubes()));
    let mut front = None;
    if raised {
        let (from, x) = (in_space(&r.section, toe), <[f64; 3]>::from(r.section.x));
        // (of a disc in a ring the axis lies along y: no farther in than its middle)
        let axis = if r.turn.x == 0.0 { toe.x.abs() } else { f64::INFINITY };
        let beside = [room(parts[0], outer[0], from, vscale(x, -1.0)).min(axis), room(parts[1], outer[1], from, x).min(axis)];
        // (from the bore the crest stays short of the axis)
        let clear = r.turn.x == 0.0 || toe.y > 0.0 || toe.y + s.size.get("h").copied().unwrap_or(FACE_HEIGHT) < 0.0;
        if clear {
            let region = if r.fold.is_level() {
                face(s, &seam, beside, None, &mut told)
            } else {
                let [half, h] = face_laid(s, beside, None);
                let height = h.min(half - r.fold.past(half).max(0.0));
                face_told(s, beside, [half, height], cap_on_fold(&r.fold, half, height, s.blend_toes), &mut told)
            };
            if let Some(region) = region {
                r.fill.region = region;
                front = Some(face_laid(s, beside, None));
            }
        } else {
            told.push(WeldNotice::Curved("The bore is too narrow for the face asked: the seam's flat mark is drawn.".to_owned()));
        }
    }
    Ok((r, told, front))
}

/// The root bead asked behind the touching pipes of `r`, whose face is raised as `front` ([`round`]), all the way round,
/// lowered to what fits.
pub(super) fn round_root(s: &WeldSettings, r: &RevolvedFill, picks: [&GroovePick<'_>; 2], front: Option<[f64; 2]>) -> Result<BuiltWeld> {
    let mut built = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    let Some(height) = full_root(s, front) else { return Ok(built) };
    for (h, section) in r.behind(picks)?.map_or_else(Vec::new, |under| root_sections(s, &under, front)) {
        if let Some(run) = r.turned_behind(picks, &section)? {
            built.bodies.push(run);
            if h < height {
                built.notices.push(WeldNotice::RootBead { height: Some(h) });
            }
            return Ok(built);
        }
    }
    built.notices.push(WeldNotice::RootBead { height: None });
    Ok(built)
}
