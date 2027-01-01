//! The lap seam of a rolled sheet (#24180 W683): a duct or a tube of one part, its one end lapped over the
//! other. Each end stands on the round skin of the other layer across the gap between the two, as a hem's leg
//! does on its sheet ([`super::hem`]), but no joint is found on one part, and a plane through the middle of
//! the clicks cuts both layers. The part is cut along the gap instead, on a cylinder half-way across it, and
//! the end that is welded stands in as a short piece of its sheet that goes down to the skin: a flat end on a
//! round sheet, which the fillet's builder knows ([`super::lying_run`]). The part is only read. The bead lies
//! where the end's plane meets the skin, the root under it left open, and the gap is silent, told with both
//! legs grown by it, or refused, as between two parts ([`super::carried`]).
//! shortcut: an end with four edges (no notch in it) that runs along the axis, on a round skin; upgrade when a
//! notched lap or one with a flat on it is asked for.

use cad_geom::about_line::{lean, off_line, square_share};
use cad_geom::circle_points::end_on_circle;
use cad_geom::vec_geom::Vec2Geom as _;
use solidcraft_geom::PlaneGeom as _;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec3};
use solidcraft_kernel::profiles::zone_tolerance;
use solidcraft_kernel::{Body, BoolOp, FaceSurface, face_surface};

use super::{
    Asking, BuiltWeld, DEFAULT_REACH_MM, GAP_SLACK, NO_FAR_CORNER_PICK, Picked, Result, WeldBuildRefusal, WeldNotice, WeldTask, arr, build_parts,
    carried, dot, fillet_leg, half_name, on_face, other_side_added, picked_as_saved, run_length, to_segment, vadd, vscale, vsub, vunit,
};
use crate::weld::{WeldPick, WeldSettings};
use crate::weld_fillet_apart::FilletRefusal;
use crate::weld_joints::max_gap;

type P3 = [f64; 3];
type Edges = [(Vec<u32>, Vec<Vec3>)];

/// Two skins look at each other across a lap: their normals' product at most this, as a foot and its floor
/// ([`super::carried`]).
const FACING: f64 = -0.9;
/// How many of its thicknesses of the lapped sheet stand in for it behind its end.
const BEHIND: f64 = 5.0;

/// An end of a rolled sheet on the skin of its other layer.
struct Lap {
    /// The flat end and the way it looks, the skin it ends, and the skin across the gap.
    end: usize,
    front: P3,
    inside: usize,
    skin: usize,
    /// The end's edge at the gap, and its edge on the sheet's other side.
    near: [P3; 2],
    far: [P3; 2],
    /// The skin's cylinder, and whether the lap lies outside it.
    origin: Vec3,
    axis: Vec3,
    radius: f64,
    outside: bool,
    gap: f64,
    /// The click, and how far it is off the edge at the gap.
    click: P3,
    off: f64,
}

/// The lap whose flat end is face `end` of `body`, clicked at `q`. `None` for any other face.
fn at_end(body: &Body, edges: &Edges, end: usize, q: P3) -> Option<Lap> {
    let zone = zone_tolerance().ok()?;
    let front = body.face_plane_normal(end).ok().flatten()?.value;
    let around: Vec<usize> = edges.iter().enumerate().filter(|(_, (fs, _))| fs.contains(&(end as u32))).map(|(e, _)| e).collect();
    if around.len() != 4 {
        return None;
    }
    let area = |f: usize| body.face_area(f).ok().flatten().unwrap_or(0.0);
    let small = area(end);
    // (a straight edge's points are its two ends)
    let along = |e: usize, axis: Vec3| -> Option<[P3; 2]> {
        let [p, q] = edges.get(e)?.1[..] else { return None };
        let ends = [arr(p), arr(q)];
        (square_share(Vec3::from(vunit(vsub(ends[1], ends[0]))?), axis) < 1e-6).then_some(ends)
    };
    let mut best: Option<Lap> = None;
    for &e in &around {
        for inside in edges[e].0.iter().map(|&f| f as usize).filter(|&f| f != end) {
            let Some(FaceSurface::Cylinder { axis: own, .. }) = face_surface(body, inside) else { continue };
            let Some(near) = along(e, own.vec()) else { continue };
            let middle = vscale(vadd(near[0], near[1]), 0.5);
            let Some((_, looks)) = on_face(body, inside, middle, 1e-3) else { continue };
            for skin in (0..body.face_count()).filter(|&f| f != inside && f != end) {
                let Some(FaceSurface::Cylinder { origin, axis, radius }) = face_surface(body, skin) else { continue };
                let axis = axis.vec();
                if square_share(own.vec(), axis) >= 1e-6 {
                    continue;
                }
                let Some((at, out)) = on_face(body, skin, middle, DEFAULT_REACH_MM) else { continue };
                let gap = run_length([middle, at]);
                let [here, across] = [middle, at].map(|p| off_line(Vec3::from(p), origin, axis));
                // (a skin the end's own skin looks at, on the same side of the axis: no tube's far wall)
                if gap <= zone || dot(looks, out) > FACING || dot(vsub(at, middle), looks) <= 0.0 || lean(here, across) <= 0.0 {
                    continue;
                }
                // (both larger than the end: the two ends at a rolled tube's slit are no lap)
                if area(inside) <= small || area(skin) <= small {
                    continue;
                }
                let Some(far) = around.iter().filter(|&&o| o != e).find_map(|&o| along(o, axis)) else { continue };
                let off = to_segment(q, near);
                if best.as_ref().is_some_and(|b| (b.off, b.gap) <= (off, gap)) {
                    continue;
                }
                let outside = lean(Vec3::from(out), across) > 0.0;
                best = Some(Lap { end, front, inside, skin, near, far, origin, axis, radius, outside, gap, click: q, off });
            }
        }
    }
    best
}

/// The faces pick `p` names: its own, or both beside its edge.
fn faces(edges: &Edges, p: &Picked) -> Vec<usize> {
    if p.edge { edges.get(p.index).map(|(fs, _)| fs.iter().map(|&f| f as usize).collect()).unwrap_or_default() } else { vec![p.index] }
}

/// The sheet's other end, on the other layer of `lap`: the weld's other side.
fn other_end(body: &Body, edges: &Edges, lap: &Lap) -> Option<Lap> {
    let ends = (0..body.face_count()).filter(|&f| f != lap.end).filter_map(|f| at_end(body, edges, f, lap.click));
    ends.filter(|o| o.inside == lap.skin && o.skin == lap.inside).min_by(|a, b| a.off.total_cmp(&b.off))
}

/// Whether the fillet picks `line` lie on one rolled part and one of them names its lap, whose other side is
/// the sheet's other end.
pub(super) fn two_ends(line: &[Picked], parts: &[(&str, &Body)]) -> bool {
    let Some(part) = line.first().map(|p| p.part).filter(|&part| line.iter().all(|p| p.part == part)) else { return false };
    let body = parts[part].1;
    let edges = body.edge_faces_and_points();
    let named = |p: &Picked| p.at.and_then(|q| faces(&edges, p).into_iter().find_map(|f| at_end(body, &edges, f, q)));
    line.iter().filter_map(named).any(|lap| other_end(body, &edges, &lap).is_some())
}

/// Fillet `s` on the lap seam of a rolled part, picked by an end of the sheet or an edge of that end, with or
/// without the skin beside it, or by that skin alone near the end. The other side is the sheet's other end, on
/// the other layer. `None` where the picks name no such lap: the other builders' refusal stands.
pub(super) fn fillet(s: &WeldSettings, parts: &[(&str, &Body)], task: Option<&WeldTask>, curved: bool) -> Option<Result<BuiltWeld>> {
    if s.weld_type != "fillet" || s.stretch.is_some() {
        return None;
    }
    let line = picked_as_saved(s, "line", parts).ok()?;
    let part = line.first()?.part;
    if line.iter().any(|p| p.part != part) {
        return None;
    }
    let body = parts[part].1;
    // (most parts have no round face to lap)
    if !(0..body.face_count()).any(|f| matches!(face_surface(body, f), Some(FaceSurface::Cylinder { .. }))) {
        return None;
    }
    let _span = solidcraft_profile::span("weld", "round_lap");
    let edges = body.edge_faces_and_points();
    let nearest = |ends: Vec<usize>, q: P3| {
        ends.into_iter().filter_map(|f| at_end(body, &edges, f, q)).min_by(|a, b| a.off.total_cmp(&b.off).then(a.gap.total_cmp(&b.gap)))
    };
    let mut laps: Vec<Lap> = Vec::new();
    let mut others: Vec<&Picked> = Vec::new();
    for p in &line {
        match nearest(faces(&edges, p), p.at?) {
            Some(lap) if laps.iter().any(|l| l.end == lap.end) => {}
            Some(lap) => laps.push(lap),
            None => others.push(p),
        }
    }
    // the skin clicked alone, as near an end as joints are looked for
    if laps.is_empty()
        && let [p] = others[..]
    {
        let near = nearest((0..body.face_count()).collect(), p.at?).filter(|lap| !p.edge && lap.skin == p.index && lap.off <= DEFAULT_REACH_MM);
        laps.extend(near);
        others.clear();
    }
    if laps.is_empty() || others.iter().any(|p| !faces(&edges, p).iter().any(|&f| laps.iter().any(|lap| f == lap.skin || f == lap.inside))) {
        return None;
    }
    // (the sizes of the first half lie on the face picked first)
    let skin_first = line.first().is_some_and(|p| !p.edge && laps.iter().any(|lap| lap.skin == p.index));
    let one = WeldSettings { both_sides: false, side: "arrow".to_owned(), all_around: false, ..s.clone() };
    let lay = |lap: &Lap| laid(&one, parts, part, lap, skin_first, task, curved);
    let mut all = BuiltWeld { bodies: Vec::new(), notices: Vec::new() };
    for lap in &laps {
        let far = || other_end(body, &edges, lap).and_then(|far| lay(&far)).unwrap_or(Err(WeldBuildRefusal::WrongJoint(NO_FAR_CORNER_PICK)));
        let built = match (s.both_sides, s.side == "other") {
            (true, _) => lay(lap)?.map(|mut near| {
                other_side_added(&mut near, far(), false);
                near
            }),
            (false, true) => far(),
            (false, false) => lay(lap)?,
        };
        let built = match built {
            Ok(built) => built,
            Err(why) => return Some(Err(why)),
        };
        all.bodies.extend(built.bodies);
        for notice in built.notices {
            if !all.notices.contains(&notice) {
                all.notices.push(notice);
            }
        }
    }
    if s.all_around {
        all.notices.push(WeldNotice::AroundNotBuilt { why: "the end of a lapped sheet is one straight run".to_owned() });
    }
    Some(Ok(all))
}

/// The bead of fillet `s` (one side) on `lap` of part `part`, built on the part cut along the gap (the caller
/// keeps it out of the parts as they are). `None` where the part cannot be cut so.
fn laid(
    s: &WeldSettings,
    parts: &[(&str, &Body)],
    part: usize,
    lap: &Lap,
    skin_first: bool,
    task: Option<&WeldTask>,
    curved: bool,
) -> Option<Result<BuiltWeld>> {
    let (name, body) = parts[part];
    let middle = |[a, b]: [P3; 2]| vscale(vadd(a, b), 0.5);
    let thickness = run_length([middle(lap.near), middle(lap.far)]);
    let limit = max_gap(s, Some(thickness))?;
    if lap.gap > limit.mm + GAP_SLACK {
        return Some(Err(FilletRefusal::GapPastStandard { gap: lap.gap, limit: limit.mm, standard: limit.source }.into()));
    }
    let (halves, on) = closed(body, lap, thickness)?;
    let mut asked = s.clone();
    let told = fillet_leg(s).and_then(|leg| carried::grown(&mut asked, [lap.gap; 2], thickness, leg));
    let names = [1, 2].map(|k| half_name(name, k));
    let pick = |k: usize, at: P3| -> Option<WeldPick> {
        let index = Some(halves[k].nearest_face(at.into())?.1);
        Some(WeldPick { point: None, edge: None, face: Some(at), body: Some(names[k].clone()), index, name: None, from_edges: None, source: None })
    };
    // (a start saved on the part: on the half it lies on)
    for p in asked.picks.values_mut().flatten().filter(|p| p.point.is_none() && p.body.as_deref() == Some(name)) {
        let q = p.edge.or(p.face)?;
        let off = |k: usize| halves[k].nearest_face(q.into()).map_or(f64::INFINITY, |(d, _)| d);
        *p = pick(usize::from(off(1) < off(0)), q)?;
    }
    let mut picks = vec![pick(0, on[0])?, pick(1, on[1])?];
    if skin_first {
        picks.reverse();
    }
    asked.picks.insert("line".to_owned(), picks);
    let mut all: Vec<(&str, &Body)> = parts.iter().copied().filter(|(n, _)| *n != name).collect();
    all.extend(names.iter().zip(&halves).map(|(n, b)| (n.as_str(), b)));
    let _asking = Asking::start(&all);
    Some(build_parts(&asked, &all, task, curved).map(|(mut built, _)| {
        built.notices.extend(told);
        built
    }))
}

/// `body` cut along the gap of `lap`: the end of the lapped sheet (`thickness` thick) gone down to the skin,
/// and the layer it lies on. With a point on that end and one on the skin before it.
fn closed(body: &Body, lap: &Lap, thickness: f64) -> Option<([Body; 2], [P3; 2])> {
    let plane = Plane::from_normal(lap.origin, lap.axis)?;
    let level = |p: P3| plane.height(Vec3::from(p));
    let flat = |[p, _]: [P3; 2]| plane.to_local(Vec3::from(p));
    let ends = lap.near.map(level);
    let (from, to) = (ends[0].min(ends[1]), ends[0].max(ends[1]));
    let front = plane.to_local(Vec3::from(vadd(arr(lap.origin), lap.front)));
    let far = flat(lap.far);
    let made = end_on_circle([flat(lap.near), far], front, lap.radius, [(BEHIND * thickness).min(lap.radius), 0.5 * thickness])?;
    let region = Region2 { outer: Loop2 { segs: made.outline }, holes: Vec::new() };
    let end = solidcraft_kernel::extrude_planar_regions(&plane, &[region], from, to).ok()?;
    let b = body.exact_bounds().ok()?;
    let (mut low, mut high) = (f64::INFINITY, f64::NEG_INFINITY);
    for x in [b.min.x, b.max.x] {
        for y in [b.min.y, b.max.y] {
            for z in [b.min.z, b.max.z] {
                let t = level([x, y, z]);
                (low, high) = (low.min(t), high.max(t));
            }
        }
    }
    let base = vadd(arr(lap.origin), vscale(arr(plane.normal()), low - 1.0));
    let half_way = if lap.outside { lap.radius + 0.5 * lap.gap } else { lap.radius - 0.5 * lap.gap };
    let tool = solidcraft_kernel::cylinder(Vec3::from(base), plane.normal(), half_way, high - low + 2.0).ok()?;
    let floor = solidcraft_kernel::boolean(body, &tool, if lap.outside { BoolOp::Intersect } else { BoolOp::Cut }).ok().flatten()?;
    // (at the click, clear of the seam's two ends)
    let clear = 0.1 * (to - from);
    let up = vscale(arr(plane.normal()), level(lap.click).clamp(from + clear, to - clear));
    let on = [made.root.lerp(far, 0.5), made.ahead].map(|p| vadd(arr(plane.to_world(p)), up));
    Some(([end, floor], on))
}
