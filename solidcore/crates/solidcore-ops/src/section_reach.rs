//! What a drawing's offset section measures and decides of plain numbers: how far a box
//! reaches along a direction, where the section's hatch lines are anchored, which faces lie on
//! its cutting planes, and how its jogs' edges are drawn. Solidcore measures and decides
//! ([`solidcore::geom::section_reach`]); ops converts records' numbers and forwards.

use solidcore::geom::section_reach::{self as kernel, CutPlane};
use solidcore::geom::vector3d::Vec3;
use solidcore_record::{Plane, Region2, Seg2};

pub use solidcore::geom::section_reach::JogEdge;

fn v3(p: solidcore_record::Vec3) -> Vec3 {
    Vec3::new(p.x, p.y, p.z)
}

fn plane(p: &Plane) -> CutPlane {
    CutPlane {
        origin: v3(p.origin),
        x: v3(p.x),
        y: v3(p.y),
    }
}

/// How far a box with half sizes `half`, its sides along the axes, reaches along the direction
/// `axis`.
#[must_use]
pub fn box_reach(half: [f64; 3], axis: [f64; 3]) -> f64 {
    kernel::box_reach(half, axis)
}

/// The anchor of a section's hatch lines: the middle of the widest gap between the heights of
/// the outline's vertices `starts` along `normal`, modulo `spacing`.
#[must_use]
pub fn hatch_origin(
    normal: [f64; 2],
    starts: impl IntoIterator<Item = [f64; 2]>,
    spacing: f64,
) -> [f64; 2] {
    kernel::hatch_origin(normal, starts, spacing)
}

/// Whether the planar face on `face` (its plane) lies in the cutting plane `cut` within `tol`
/// and faces out of the side the section keeps ([`kernel::faces_out_of`]).
#[must_use]
pub fn faces_out_of(cut: &Plane, face: &Plane, tol: f64) -> bool {
    kernel::faces_out_of(&plane(cut), &plane(face), tol)
}

/// The lowest height above the cutting plane `cut` of the box with centre `centre` and half
/// sizes `half` ([`CutPlane::box_lowest`]).
#[must_use]
pub fn box_lowest(cut: &Plane, centre: solidcore_record::Vec3, half: [f64; 3]) -> f64 {
    plane(cut).box_lowest(v3(centre), half)
}

/// The depths on the first cutting plane `first` that the box with centre `centre` and half
/// sizes `half` spans ([`CutPlane::box_depths`]).
#[must_use]
pub fn box_depths(first: &Plane, centre: solidcore_record::Vec3, half: [f64; 3]) -> [f64; 2] {
    plane(first).box_depths(v3(centre), half)
}

/// Whether `p` lies on the side of the jog `jog` that the leg starting at `next_leg` is on
/// ([`CutPlane::past_middle`]).
#[must_use]
pub fn on_next_leg_side(
    jog: &Plane,
    next_leg: solidcore_record::Vec3,
    p: solidcore_record::Vec3,
) -> bool {
    plane(jog).past_middle(v3(p), v3(next_leg))
}

/// The depths on `first` of an edge's ends `a` and `b`, in that order, or none for ends `tol`
/// apart at most ([`kernel::depth_span`]).
#[must_use]
pub fn depth_span(
    first: &Plane,
    a: solidcore_record::Vec3,
    b: solidcore_record::Vec3,
    tol: f64,
) -> Option<[f64; 2]> {
    kernel::depth_span(&plane(first), v3(a), v3(b), tol)
}

/// The depth spans on `first` of the material a cut face on `face` reaches a jog with at `at`:
/// the straight sides of `material` (in `face`'s coordinates) along the jog
/// ([`kernel::spans_at_jog`]).
#[must_use]
pub fn spans_at_jog(
    face: &Plane,
    material: &[Region2],
    at: solidcore_record::Vec3,
    first: &Plane,
    tol: f64,
) -> Vec<[f64; 2]> {
    let sides = material
        .iter()
        .flat_map(Region2::loops)
        .flat_map(|l| &l.segs)
        .filter_map(|seg| match *seg {
            Seg2::Line { a, b } => Some([[a.x, a.y], [b.x, b.y]]),
            _ => None,
        });
    kernel::spans_at_jog(&plane(face), sides, v3(at), &plane(first), tol)
}

/// The material a cut leg puts against a jog's edge between the depths `ends`
/// ([`kernel::edge_material`]).
#[must_use]
pub fn edge_material(ends: [f64; 2], face: Option<Vec<[f64; 2]>>, tol: f64) -> Vec<[f64; 2]> {
    kernel::edge_material(ends, face, tol)
}

/// The depths of a jog that cut material covers on both sides
/// ([`kernel::covered_on_both_sides`]).
#[must_use]
pub fn covered_on_both_sides(
    edges: impl IntoIterator<Item = (bool, [f64; 2])>,
    tol: f64,
) -> Vec<[f64; 2]> {
    kernel::covered_on_both_sides(edges, tol)
}

/// `spans` of depth on `first` as depths on `on` ([`kernel::depths_from`]).
#[must_use]
pub fn depths_from(first: &Plane, on: &Plane, spans: &[[f64; 2]]) -> Vec<[f64; 2]> {
    kernel::depths_from(&plane(first), &plane(on), spans)
}

/// How a jog's edge between the depths `ends` is drawn ([`kernel::jog_edge`]).
#[must_use]
pub fn jog_edge(ends: [f64; 2], covered: &[[f64; 2]], tol: f64) -> JogEdge {
    kernel::jog_edge(ends, covered, tol)
}

/// The points of a cutting line with every inner segment no longer than `tol` closed
/// ([`kernel::close_short_segments`]).
#[must_use]
pub fn close_short_segments(points: &[[f64; 2]], tol: f64) -> Vec<[f64; 2]> {
    kernel::close_short_segments(points, tol)
}

/// The length of the shortest inner segment of a cutting line no longer than `tol`, if one is
/// ([`kernel::inner_segment_within`]).
#[must_use]
pub fn inner_segment_within(points: &[[f64; 2]], tol: f64) -> Option<f64> {
    kernel::inner_segment_within(points, tol)
}

/// The step left where steps that were each no longer than `tol` add up to a longer one, if
/// there is one ([`kernel::accumulated_step`]).
#[must_use]
pub fn accumulated_step(points: &[[f64; 2]], tol: f64) -> Option<f64> {
    kernel::accumulated_step(points, tol)
}
