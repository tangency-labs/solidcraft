//! The warning of a Pattern on Path whose cut copies overlap (#31019). Copies are spaced along the
//! path, so off it, on the inside of a bend, they come closer together than the spacing.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_geom::{Aabb3, prelude::*};
use solidcraft_kernel::api::Vec3;

use super::{
    Body, ModelBody, PatternKind, PatternPlacement, ReplayBuilt, SAMPLES_PER_LINE, classified_inside, line_in_box, more, moved_in, pattern_count,
    round_face_axes, val,
};
use crate::{
    Mat,
    expr::{Kind, Value},
};

/// The most pairs of instances the warning names; it counts the others.
const NAMED_PAIRS: usize = 6;
/// The most pairs of instances whose tools are compared, the nearest along the path first: a
/// pattern of very many copies must not take long over a warning.
const COMPARED_PAIRS: usize = 512;
/// The most faces of a tool whose round faces' axes are tried.
const PROBED_FACES: usize = 8;

/// One instance of a cut: its number (1 is the original), its tools with their exact boxes, and
/// the box round them all.
struct Instance<'a> {
    number: usize,
    tools: Vec<(&'a Body, Aabb3)>,
    bounds: Aabb3,
}

impl<'a> Instance<'a> {
    /// `None` without tools, or with one that has no exact box (a mesh).
    fn new(number: usize, bodies: impl Iterator<Item = &'a Body>) -> Option<Self> {
        let tools = bodies.map(|b| Some((b, more::exact_box(b)?))).collect::<Option<Vec<_>>>()?;
        let bounds = tools.iter().map(|(_, b)| *b).reduce(|a, b| a.union(&b))?;
        Some(Instance { number, tools, bounds })
    }

    /// Whether some tool of this instance and one of `other` hold a point of `material` in common.
    /// A `false` says nothing: only some points are tried.
    fn overlaps(&self, other: &Instance<'_>, material: &[&ModelBody]) -> bool {
        self.tools.iter().any(|a| other.tools.iter().any(|b| material.iter().any(|m| share_point_in(a, b, m))))
    }
}

/// Whether some point tried lies inside both tools and in the material of `target`. The points are
/// on lines through the middle of the box all three share, so two round holes are always found
/// when they overlap: that middle is halfway between their centres.
fn share_point_in(a: &(&Body, Aabb3), b: &(&Body, Aabb3), target: &ModelBody) -> bool {
    let both = a.1.intersection(&b.1);
    if both.is_empty() || target.body.is_mesh() {
        return false;
    }
    let Some(common) = target.exact_box().map(|t| t.intersection(&both)).filter(|c| !c.is_empty()) else { return false };
    let middle = common.center();
    let mut along: Vec<Vec3> = round_face_axes(a.0, PROBED_FACES).into_iter().map(|(_, d)| d).collect();
    along.extend([Vec3::X, Vec3::Y, Vec3::Z]);
    along.push(b.1.center() - a.1.center());
    along.into_iter().any(|d| {
        let Some((lo, hi)) = line_in_box(&common, middle, d) else { return false };
        let mut points: Vec<Vec3> =
            (0..SAMPLES_PER_LINE).map(|k| middle + d * (lo + (hi - lo) * (k as f64 + 0.5) / SAMPLES_PER_LINE as f64)).collect();
        for body in [a.0, b.0, &target.body] {
            let inside = classified_inside(body, &points);
            points = points.into_iter().zip(inside).filter(|(_, inside)| *inside).map(|(p, _)| p).collect();
            if points.is_empty() {
                return false;
            }
        }
        true
    })
}

/// The distance along the path from one instance to the next.
fn spacing_of(pattern: &PatternKind, vals: &BTreeMap<String, Value>) -> Option<f64> {
    let PatternKind::Path { count, spacing, extent, .. } = pattern else { return None };
    let length = val(vals, spacing, Kind::Length).ok()?.abs();
    if !*extent {
        return Some(length);
    }
    let gaps = pattern_count(vals, count).ok()?.checked_sub(1).filter(|n| *n > 0)?;
    Some(length / gaps as f64)
}

/// The pairs of instances of one cut in a Pattern on Path that overlap in material, by their
/// numbers. None when the spacing alone makes neighbours overlap, as on a straight path: such a
/// pattern is meant to (a groove made of round cuts). `before` is the material the original was
/// cut from, `now` what the copies are cut from. `frame` is the frame the tools are in.
pub(super) fn overlapping_instances(
    pattern: &PatternKind,
    vals: &BTreeMap<String, Value>,
    built: &ReplayBuilt,
    placements: &[PatternPlacement],
    frame: Option<&Mat>,
    before: &[&ModelBody],
    now: &[&ModelBody],
) -> BTreeSet<(usize, usize)> {
    let none = BTreeSet::new();
    let Some(spacing) = spacing_of(pattern, vals) else { return none };
    let copies: Vec<(&PatternPlacement, Vec<&Body>)> = placements
        .iter()
        .zip(&built.instances)
        .filter_map(|(p, range)| Some((p, built.copies.get(range.clone())?.iter().map(|t| &t.body).collect::<Vec<_>>())))
        .filter(|(_, bodies)| !bodies.is_empty())
        .collect();
    // The original's tools are the first copy's, moved back.
    let original: Option<Vec<Body>> = copies.first().and_then(|(p, bodies)| {
        let m = frame.map_or(Some(p.transform), |at| moved_in(&p.transform, at).ok())?;
        let back = crate::mat_inverse(&m)?;
        bodies.iter().map(|b| super::kernel::transform_matrix(b, back).ok()).collect()
    });
    let instances: Vec<Instance<'_>> = original
        .iter()
        .filter_map(|bodies| Instance::new(1, bodies.iter()))
        .chain(copies.iter().filter_map(|(p, bodies)| Instance::new(p.slot.number, bodies.iter().copied())))
        .collect();

    let mut order: Vec<&Instance<'_>> = instances.iter().collect();
    order.sort_by(|a, b| a.bounds.min.x.total_cmp(&b.bounds.min.x));
    let mut near: Vec<(&Instance<'_>, &Instance<'_>)> = Vec::new();
    for (k, a) in order.iter().enumerate() {
        for b in order.iter().skip(k + 1).take_while(|b| b.bounds.min.x <= a.bounds.max.x) {
            if a.bounds.meets(&b.bounds) {
                near.push(if a.number < b.number { (*a, *b) } else { (*b, *a) });
            }
        }
    }
    if near.is_empty() || neighbours_overlap_when_straight(&instances, spacing) {
        return none;
    }
    near.sort_by_key(|(a, b)| (b.number - a.number, a.number));
    near.into_iter()
        .take(COMPARED_PAIRS)
        .filter(|(a, b)| a.overlaps(b, if a.number == 1 { before } else { now }))
        .map(|(a, b)| (a.number, b.number))
        .collect()
}

/// Whether an instance's tools overlap themselves moved by the `spacing`, toward the next instance
/// of the neighbours whose distance is nearest to it: a pair on a straight stretch, if there is one.
fn neighbours_overlap_when_straight(instances: &[Instance<'_>], spacing: f64) -> bool {
    let gap = |a: &Instance<'_>, b: &Instance<'_>| b.bounds.center() - a.bounds.center();
    let straight = instances
        .windows(2)
        .filter_map(|pair| match pair {
            [a, b] if b.number == a.number + 1 => Some((a, gap(a, b))),
            _ => None,
        })
        .min_by(|(_, g), (_, h)| (g.len() - spacing).abs().total_cmp(&(h.len() - spacing).abs()));
    let Some((a, gap)) = straight.filter(|(_, g)| g.len() > 1e-9) else { return false };
    let next = gap * (spacing / gap.len());
    a.tools.iter().any(|(tool, _)| {
        let Ok(moved) = super::kernel::transform_matrix(tool, super::translation(next)) else { return false };
        let Some(moved_box) = more::exact_box(&moved) else { return false };
        a.tools.iter().any(|(other, other_box)| {
            let shared = moved_box.intersection(other_box);
            !shared.is_empty() && super::shares_material(other, Some(other_box), &moved, Some(&moved_box), &[])
        })
    })
}

/// The warning that names the overlapping instances `pairs`, or `None` when there are none.
pub(super) fn overlap_note(pairs: &BTreeSet<(usize, usize)>) -> Option<String> {
    let mut named: Vec<String> = pairs.iter().take(NAMED_PAIRS).map(|(a, b)| format!("{a} and {b}")).collect();
    match pairs.len().saturating_sub(named.len()) {
        0 => {}
        1 => named.push("1 more pair".into()),
        n => named.push(format!("{n} more pairs")),
    }
    (!named.is_empty()).then(|| {
        format!(
            "instances {} overlap (1 is the original): they are closer together than the spacing along the path. Skip one of each pair or space them wider",
            named.join(", ")
        )
    })
}
