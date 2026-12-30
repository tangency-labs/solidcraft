//! What an Endplate Connector's plates have underneath: per end, the flat faces its outer plate
//! touches, of every body there ([`support`]); and for the type, the parts of its plate that
//! nothing touches ([`unsupported`]), which the editor hatches and `trim_unsupported` cuts off.
//! All in plate millimetres (`EndFrame::plane`'s x and y), so ends turned or handed differently
//! compare as the one plate they share. Nothing here is saved in the document.
use crate::end_cap::Direction;
use crate::end_plate::{EndFrame, HoleAt, PlateNums, along, back_depth, hole_loop, plate_region, slot_ends};
use crate::end_plate_mating::{area, candidates, face_regions, misses, tolerance_for};
use crate::{Document, Feature, ModelBody, ModelState, Result};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::{Loop2, Plane, Region2, Vec2, Vec3};
use solidcraft_kernel::{self as kernel, BoolOp};

/// An unsupported part no wider than this anywhere is neither shown nor cut, mm.
const SLIVER: f64 = 1.0;

/// How far a rounded edge's radius may stand off its face and still run into it, mm.
const TANGENT: f64 = 1e-3;

/// Unsupported parts, and the ends each is unsupported at.
pub type Partial = Vec<(Vec<Region2>, Vec<u32>)>;

/// The parts of a type's plates with nothing underneath, in plate mm.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Unsupported {
    /// Whether any end has something underneath. An end with nothing has no say in the rest.
    pub supported: bool,
    /// The end plate's parts unsupported at every end that has something underneath.
    pub removed: Vec<Region2>,
    /// The end plate's other unsupported parts, and the ends each is unsupported at: ends with
    /// the same parts together. Parts of different ends may overlap.
    pub partial: Partial,
    /// The face plate's, both the same way.
    pub face_removed: Vec<Region2>,
    pub face_partial: Partial,
    /// Why `removed` can't be cut off; none: it can (or is empty).
    pub why_not: Option<String>,
}

/// Regions `a` and `b` combined; a side with none is taken as it is, without asking the kernel.
fn combine(a: &[Region2], b: &[Region2], op: BoolOp, tol: f64) -> kernel::Result<Vec<Region2>> {
    match (a.is_empty(), b.is_empty(), op) {
        (true, _, BoolOp::Union) => Ok(b.to_vec()),
        (true, ..) => Ok(Vec::new()),
        (_, true, BoolOp::Intersect) => Ok(Vec::new()),
        (_, true, _) => Ok(a.to_vec()),
        _ => kernel::planar_regions_boolean(a, b, op, tol),
    }
}

/// Without the parts [`SLIVER`] wide or less.
fn without_slivers(parts: Vec<Region2>, tol: f64) -> Vec<Region2> {
    // A part the kernel won't measure is kept: shown rather than hidden.
    let wide = |r: &Region2| kernel::midsurface::eroded(std::slice::from_ref(r), SLIVER, tol).map_or(true, |left| left.iter().any(|l| area(l) > 0.0));
    parts.into_iter().filter(|r| area(r) > tol && wide(r)).collect()
}

/// A convex polygon as a region, whichever way round its corners are given.
fn polygon(corners: &[Vec2]) -> Region2 {
    let lp = Loop2::polygon(corners);
    Region2 { outer: if lp.signed_area() < 0.0 { lp.reversed() } else { lp }, holes: Vec::new() }
}

/// What lies against the plate of `fr` within `window` (`[x0, y0, x1, y1]`): every flat face
/// facing it in its outer face `outer_z` out along the end's outward normal, of every body of the
/// feature's component but the member itself, joined. A face's rounded edges count out to the full
/// width of the radius, so a plate flush with a rounded tube's side is supported all over.
fn support(doc: &Document, st: &ModelState, f: &Feature, fr: &EndFrame, outer_z: f64, window: [f64; 4], tol: f64) -> kernel::Result<Vec<Region2>> {
    let n = fr.plane.normal() * f64::from(fr.hand);
    let Some(outer) = Plane::new(fr.plane.origin + n * outer_z, fr.plane.x, fr.plane.y) else { return Ok(Vec::new()) };
    let [x0, y0, x1, y1] = window;
    let mut out: Vec<Region2> = Vec::new();
    for b in candidates(doc, st, f, fr).filter(|b| b.feature != f.id) {
        let bounds = b.body.exact_bounds().ok();
        let near = tolerance_for(bounds.as_ref());
        let prism = [(n, 0.0, 0.0), (outer.x, x0, x1), (outer.y, y0, y1)];
        if bounds.is_some_and(|bb| prism.iter().any(|&(d, from, to)| misses(&bb, outer.origin, d, from - near, to + near))) {
            continue;
        }
        let touching = (0..b.body.face_count()).filter(|&i| {
            b.body
                .planar_face(i)
                .is_some_and(|p| along(outer.origin, n, p.origin).abs() <= near && along(Vec3::ZERO, n, p.normal()).abs() > 1.0 - 1e-6)
        });
        for i in touching {
            let face = face_regions(b, &[i], &outer, n, 0.0, near)?;
            if face.is_empty() || member_end(doc, st, b, i) {
                continue;
            }
            for edge in rounded_edges(b, i, &face, &outer, n, tol)? {
                out = combine(&out, &[edge], BoolOp::Union, tol)?;
            }
            out = combine(&out, &face, BoolOp::Union, tol)?;
        }
    }
    // Closed in all round is no overhang: a bolt hole or an opening in what lies there is no reason
    // to cut the plate over it.
    let mut whole: Vec<Region2> = Vec::new();
    for r in out {
        whole = combine(&whole, &[Region2 { holes: Vec::new(), ..r }], BoolOp::Union, tol)?;
    }
    Ok(whole)
}

/// Whether face `i` of `b` is an end of a frame member: a bare end against the plate is the other
/// half of a splice whose plate isn't there yet (a later connector's), not what the plate bolts to.
fn member_end(doc: &Document, st: &ModelState, b: &ModelBody, i: usize) -> bool {
    let Some(source) = doc.feature(b.feature).filter(|s| matches!(s.kind, crate::FeatureKind::FrameMember { .. })) else { return false };
    let Ok(Some(line)) = crate::frame::member_of_body(doc, st, source, &b.name) else { return false };
    let axis = crate::end_cap::member_axis(doc, st, &crate::end_cap::Member { feature: source.id.into(), line });
    axis.is_ok_and(|axis| b.body.planar_face(i).is_some_and(|p| along(Vec3::ZERO, p.normal(), axis).abs() > 1e-3))
}

/// The outer plate `p` on the type's end `other`, in the plate coordinates of `fr`, when the two
/// lie back to back (a splice): the type's own plates are not in the model it is measured on.
fn facing_plate(fr: &EndFrame, other: &EndFrame, outer_z: f64, p: &PlateNums, tol: f64) -> Option<Region2> {
    let out = |e: &EndFrame| e.plane.normal() * f64::from(e.hand);
    let (n, m) = (out(fr), out(other));
    let (at, theirs) = (fr.plane.origin + n * outer_z, other.plane.origin + m * outer_z);
    if along(Vec3::ZERO, n, m) > 1e-6 - 1.0 || along(at, n, theirs).abs() > tol {
        return None;
    }
    let theirs = Plane { origin: theirs, ..other.plane };
    let corners = [Vec2::new(p.x0, p.y0), Vec2::new(p.x1, p.y0), Vec2::new(p.x1, p.y1), Vec2::new(p.x0, p.y1)];
    Some(polygon(&kernel::projection::project_points(&theirs, &fr.plane, &corners)))
}

/// The strips beside contact face `i` of `b` (`face`, in `outer`) that its rounded edges cover:
/// from each line where an outside radius runs into the face, out by the radius.
fn rounded_edges(b: &ModelBody, i: usize, face: &[Region2], outer: &Plane, n: Vec3, tol: f64) -> kernel::Result<Vec<Region2>> {
    let mut out = Vec::new();
    for c in kernel::face_neighbours(&b.body, i).into_iter().filter_map(|k| kernel::cylinder_face(&b.body, k)) {
        let axis: Vec3 = *c.axis;
        let runs_in = !c.internal && along(Vec3::ZERO, n, axis).abs() < 1e-6 && (along(outer.origin, n, c.axis_point) - c.radius).abs() <= TANGENT;
        if !runs_in {
            continue;
        }
        if !(c.end - c.start > tol && (c.end - c.start).is_finite()) {
            continue;
        }
        // Across the radius, in the plate's plane.
        let across = kernel::datum::plane_perpendicular_through_line(outer, (c.axis_point, axis))?.normal();
        let Some(strips_on) = Plane::new(c.axis_point, axis, across) else { continue };
        // The radius lies on the side the face isn't.
        let mut strips = Vec::new();
        for r in [c.radius, -c.radius] {
            let corners = [Vec2::new(c.start, 0.0), Vec2::new(c.end, 0.0), Vec2::new(c.end, r), Vec2::new(c.start, r)];
            let strip = polygon(&kernel::projection::project_points(&strips_on, outer, &corners));
            let shared: f64 = combine(std::slice::from_ref(&strip), face, BoolOp::Intersect, tol)?.iter().map(area).sum();
            strips.push((shared, strip));
        }
        out.extend(strips.into_iter().min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, s)| s));
    }
    Ok(out)
}

/// Whether two ends' parts are the same parts, but for rounding.
fn same_parts(a: &[Region2], b: &[Region2], tol: f64) -> bool {
    let total = |r: &[Region2]| r.iter().map(area).sum::<f64>();
    // Within a hundredth of a square millimetre.
    let none = |r: kernel::Result<Vec<Region2>>| r.is_ok_and(|r| total(&r) < 0.01);
    (total(a) - total(b)).abs() < 0.01 && none(combine(a, b, BoolOp::Cut, tol)) && none(combine(b, a, BoolOp::Cut, tol))
}

/// The parts of the plate `outline` that no end keeps (`all`: what any keeps), and what else each
/// of `keeps` leaves unsupported, ends with the same parts together.
fn parts_of(outline: &[Region2], keeps: &[(u32, Vec<Region2>)], all: &[Region2], tol: f64) -> kernel::Result<(Vec<Region2>, Partial)> {
    let nowhere = combine(outline, all, BoolOp::Cut, tol)?;
    let mut partial = Partial::new();
    for (number, keep) in keeps {
        let rest = combine(&combine(outline, keep, BoolOp::Cut, tol)?, &nowhere, BoolOp::Cut, tol)?;
        let rest = without_slivers(rest, tol);
        if rest.is_empty() {
            continue;
        }
        match partial.iter_mut().find(|(parts, _)| same_parts(parts, &rest, tol)) {
            Some((_, ends)) => ends.push(*number),
            None => partial.push((rest, vec![*number])),
        }
    }
    Ok((without_slivers(nowhere, tol), partial))
}

/// The parts of the plates of `f` with nothing underneath, on `ends` (the ends that take a plate, by
/// number) in `st`, the state before `f` made any: its end plate `ep`, its face plate `fp`, their
/// `holes`. What lies under the outer plate counts for both, a plate of the type back to back
/// with it included, and each keeps the box round the member's own outline (straight edges beside
/// a rounded or open section). An error when a plate's numbers make none or the kernel won't read
/// what lies there.
#[allow(clippy::too_many_arguments)]
pub fn unsupported(
    doc: &Document,
    st: &ModelState,
    f: &Feature,
    ends: &[(u32, EndFrame)],
    ep: &PlateNums,
    fp: Option<&PlateNums>,
    holes: &[HoleAt],
    direction: Direction,
) -> Result<Unsupported> {
    let outline = vec![plate_region(ep, &[])?];
    let face_outline = fp.map(|p| plate_region(p, &[])).transpose()?.into_iter().collect::<Vec<_>>();
    let window = fp.iter().fold([ep.x0, ep.y0, ep.x1, ep.y1], |w, p| [w[0].min(p.x0), w[1].min(p.y0), w[2].max(p.x1), w[3].max(p.y1)]);
    let [x0, y0, x1, y1] = window;
    let tol = kernel::affine::zone_tolerance_for_size(Vec2::new(x1 - x0, y1 - y0).len());
    let outer_z = if direction == Direction::Inward { 0.0 } else { ep.t + fp.map_or(0.0, |p| p.t) };
    let depth = back_depth(direction, ep.t, fp.map(|p| p.t));
    // What each end with something underneath keeps: that, and what covers its member.
    let (mut keeps, mut all): (Vec<(u32, Vec<Region2>)>, Vec<Region2>) = (Vec::new(), Vec::new());
    for (number, fr) in ends {
        let mut under = support(doc, st, f, fr, outer_z, window, tol)?;
        for plate in ends.iter().filter_map(|(_, other)| facing_plate(fr, other, outer_z, fp.unwrap_or(ep), tol)) {
            under = combine(&under, &[plate], BoolOp::Union, tol)?;
        }
        let mut on_plate = 0.0;
        for o in [&outline, &face_outline] {
            on_plate += combine(o, &under, BoolOp::Intersect, tol)?.iter().map(area).sum::<f64>();
        }
        // ponytail: the box along the plate's axes, wider than need be on a plate turned to an odd
        // angle; along the profile's own once `EndFrame` keeps its turn.
        let bb: solidcraft_geom::Aabb2 = fr.section_at(depth).first().into_iter().flatten().map(|q| Vec2::new(q[0], q[1])).collect();
        let member = [polygon(&[bb.min, Vec2::new(bb.max.x, bb.min.y), bb.max, Vec2::new(bb.min.x, bb.max.y)])];
        let member = if bb.is_empty() { &[][..] } else { &member[..] };
        // An end with nothing underneath has no say, but the plate still covers its member.
        if on_plate <= tol {
            all = combine(&all, member, BoolOp::Union, tol)?;
            continue;
        }
        let keep = combine(&under, member, BoolOp::Union, tol)?;
        all = combine(&all, &keep, BoolOp::Union, tol)?;
        keeps.push((*number, keep));
    }
    if keeps.is_empty() {
        return Ok(Unsupported { why_not: Some("nothing lies under the plate at any end".into()), ..Unsupported::default() });
    }
    let (removed, partial) = parts_of(&outline, &keeps, &all, tol)?;
    let (face_removed, face_partial) = parts_of(&face_outline, &keeps, &all, tol)?;
    let mut why_not = None;
    for (p, cut) in std::iter::once((ep, &removed)).chain(fp.map(|p| (p, &face_removed))) {
        // Holes that don't fit the plate are refused where it is built.
        let whole = plate_region(p, holes).or_else(|_| plate_region(p, &[]))?;
        if !cut.is_empty() && combine(&[whole], cut, BoolOp::Cut, tol)?.len() != 1 {
            why_not = Some("it would split the plate or leave none of it".into());
        }
    }
    Ok(Unsupported { supported: true, removed, partial, face_removed, face_partial, why_not })
}

/// The holes of end plate `p` that cutting `removed` off reaches, as lines naming them: those in or
/// across a removed part, and those nearer to one than the Hole Edge Limit. None is moved.
pub fn holes_reached(p: &PlateNums, holes: &[HoleAt], removed: &[Region2]) -> Vec<String> {
    let tol = kernel::affine::zone_tolerance_for_size(Vec2::new(p.x1 - p.x0, p.y1 - p.y0).len());
    let reaches = |h: &HoleAt, r: f64| {
        let (a, b) = slot_ends(h, p.slot.max(0.0));
        let round = Region2 { outer: hole_loop(a, b, r).reversed(), holes: Vec::new() };
        combine(&[round], removed, BoolOp::Intersect, tol).is_ok_and(|o| o.iter().map(area).sum::<f64>() > tol)
    };
    (1..)
        .zip(holes)
        .filter_map(|(i, h): (usize, _)| {
            let r = p.hole / 2.0;
            if reaches(h, r) {
                Some(format!("hole {i} is in an unsupported area that was removed"))
            } else if p.limit > 0.0 && reaches(h, r + p.limit - 1e-3) {
                Some(format!("hole {i} is nearer the removed area than the {} mm limit", crate::frame::short(p.limit)))
            } else {
                None
            }
        })
        .collect()
}

#[cfg(test)]
#[path = "end_plate_support_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
