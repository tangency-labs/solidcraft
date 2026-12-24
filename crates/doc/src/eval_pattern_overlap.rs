//! The warning of a Pattern on Path whose cut copies overlap (#31019). Copies are spaced along the
//! path, so off it, on the inside of a bend, they come closer together than the spacing.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_geom::{Aabb3, prelude::*};
use solidcraft_kernel::api::Vec3;

use super::{
    Body, ModelBody, PatternKind, PatternPlacement, ReplayBuilt, SAMPLES_PER_LINE, classified_inside, line_in_box, more, moved_in, pattern_count,
    round_face_axes, val,
};
use crate::expr::{Kind, Value};

/// The most pairs of instances the warning names; it counts the others.
const NAMED_PAIRS: usize = 6;
/// The most pairs of instances whose tools are compared, those with the nearest middles first: a
/// pattern of very many copies must not take long over a warning, and the pairs crowded at a bend
/// are nearer than those the spacing apart.
const COMPARED_PAIRS: usize = 32;
/// The most pairs of instances whose boxes meet that are looked for.
const NEAR_PAIRS: usize = 4096;
/// The most points two tools share that are tried in a body's material.
const POINTS_PER_PAIR: usize = 8;
/// The most faces of a tool whose round faces' axes are tried.
const PROBED_FACES: usize = 8;

/// One instance of a cut: its number (1 is the original), its tools with their exact boxes, and
/// the box round them all.
struct Instance {
    number: usize,
    tools: Vec<(Body, Aabb3)>,
    bounds: Aabb3,
}

impl Instance {
    /// `None` without tools, or with one that has no exact box (a mesh).
    fn new(number: usize, bodies: impl Iterator<Item = Body>) -> Option<Self> {
        let tools = bodies.map(|b| more::exact_box(&b).map(|bounds| (b, bounds))).collect::<Option<Vec<_>>>()?;
        let bounds = tools.iter().map(|(_, b)| *b).reduce(|a, b| a.union(&b))?;
        Some(Instance { number, tools, bounds })
    }
}

/// Points inside both tools and the box `target` of a body, a few of those tried. They are on lines
/// through the middle of the box all three share: for two round holes side by side that middle is
/// halfway between their centres, so it is in both wherever they overlap.
fn shared_points(a: &(Body, Aabb3), b: &(Body, Aabb3), target: &Aabb3) -> Vec<Vec3> {
    let common = a.1.intersection(&b.1).intersection(target);
    if common.is_empty() {
        return Vec::new();
    }
    let middle = common.center();
    let mut along: Vec<Vec3> = round_face_axes(&a.0, PROBED_FACES).into_iter().map(|(_, d)| d).collect();
    along.extend([Vec3::X, Vec3::Y, Vec3::Z]);
    along.push(b.1.center() - a.1.center());
    let mut points: Vec<Vec3> = along
        .into_iter()
        .filter_map(|d| Some((d, line_in_box(&common, middle, d)?)))
        .flat_map(|(d, (lo, hi))| (0..SAMPLES_PER_LINE).map(move |k| middle + d * (lo + (hi - lo) * (k as f64 + 0.5) / SAMPLES_PER_LINE as f64)))
        .collect();
    for tool in [&a.0, &b.0] {
        if points.is_empty() {
            return points;
        }
        let inside = classified_inside(tool, &points);
        points = points.into_iter().zip(inside).filter(|(_, inside)| *inside).map(|(p, _)| p).collect();
    }
    let every = points.len().div_ceil(POINTS_PER_PAIR).max(1);
    points.into_iter().step_by(every).collect()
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

/// The instances of one cut in a Pattern on Path that may overlap: pairs of them whose boxes meet.
pub(super) struct Crowd {
    instances: Vec<Instance>,
    /// Indices into `instances`, the lower number first and the nearest middles first.
    near: Vec<(usize, usize)>,
    /// More pairs' boxes meet than are compared.
    cut_short: bool,
}

impl Crowd {
    /// `None` when no two instances are near, or when the spacing alone makes neighbours overlap, as
    /// on a straight path: such a pattern is meant to (a groove made of round cuts).
    pub(super) fn find(pattern: &PatternKind, vals: &BTreeMap<String, Value>, built: &ReplayBuilt, placements: &[PatternPlacement]) -> Option<Self> {
        let spacing = spacing_of(pattern, vals)?;
        let copies: Vec<(&PatternPlacement, Vec<Body>)> = placements
            .iter()
            .zip(&built.instances)
            .filter_map(|(p, range)| Some((p, built.copies.get(range.clone())?.iter().map(|t| t.body.clone()).collect::<Vec<_>>())))
            .filter(|(_, bodies)| !bodies.is_empty())
            .collect();
        // The original's tools are the first copy's, moved back.
        let original: Option<Vec<Body>> = copies.first().and_then(|(p, bodies)| {
            let m = built.frame.as_ref().map_or(Some(p.transform), |at| moved_in(&p.transform, at).ok())?;
            let back = crate::mat_inverse(&m)?;
            bodies.iter().map(|b| super::kernel::transform_matrix(b, back).ok()).collect()
        });
        let instances: Vec<Instance> = original
            .and_then(|bodies| Instance::new(1, bodies.into_iter()))
            .into_iter()
            .chain(copies.into_iter().filter_map(|(p, bodies)| Instance::new(p.slot.number, bodies.into_iter())))
            .collect();
        let (mut near, mut cut_short) = near_pairs(&instances);
        if near.is_empty() || neighbours_overlap_when_straight(&instances, spacing) {
            return None;
        }
        let apart = |&(a, b): &(usize, usize)| match (instances.get(a), instances.get(b)) {
            (Some(a), Some(b)) => (b.bounds.center() - a.bounds.center()).len(),
            _ => f64::INFINITY,
        };
        near.sort_by(|one, other| apart(one).total_cmp(&apart(other)).then(one.cmp(other)));
        cut_short |= near.len() > COMPARED_PAIRS;
        near.truncate(COMPARED_PAIRS);
        Some(Crowd { instances, near, cut_short })
    }

    /// Adds to `found` the pairs that overlap in material, by their numbers. `before` is the
    /// material the original was cut from, `now` what the copies are cut from. Each body is asked
    /// about the points of all the pairs at once: asking sets its search up anew every time.
    pub(super) fn overlapping(&self, before: &[&ModelBody], now: &[&ModelBody], found: &mut Overlaps) {
        let count = found.pairs.len();
        for (material, original) in [(before, true), (now, false)] {
            for target in material.iter().filter(|t| !t.body.is_mesh()) {
                let Some(target_box) = target.exact_box() else { continue };
                let (mut points, mut of) = (Vec::new(), Vec::new());
                for &(i, j) in &self.near {
                    let (Some(a), Some(b)) = (self.instances.get(i), self.instances.get(j)) else { continue };
                    if (a.number == 1) != original || found.pairs.contains(&(a.number, b.number)) {
                        continue;
                    }
                    for shared in a.tools.iter().flat_map(|x| b.tools.iter().map(move |y| shared_points(x, y, &target_box))) {
                        of.extend(std::iter::repeat_n((a.number, b.number), shared.len()));
                        points.extend(shared);
                    }
                }
                if !points.is_empty() {
                    found
                        .pairs
                        .extend(of.into_iter().zip(classified_inside(&target.body, &points)).filter(|(_, inside)| *inside).map(|(pair, _)| pair));
                }
            }
        }
        found.cut_short |= self.cut_short && found.pairs.len() > count;
    }
}

/// The pairs of `instances` whose boxes meet, swept along x, the lower number first, and whether
/// there are more than [`NEAR_PAIRS`].
fn near_pairs(instances: &[Instance]) -> (Vec<(usize, usize)>, bool) {
    let mut order: Vec<(usize, &Instance)> = instances.iter().enumerate().collect();
    order.sort_by(|(_, a), (_, b)| a.bounds.min.x.total_cmp(&b.bounds.min.x));
    let mut near = Vec::new();
    for (k, (i, a)) in order.iter().enumerate() {
        for (j, b) in order.iter().skip(k + 1).take_while(|(_, b)| b.bounds.min.x <= a.bounds.max.x) {
            if a.bounds.meets(&b.bounds) {
                if near.len() == NEAR_PAIRS {
                    return (near, true);
                }
                near.push(if a.number < b.number { (*i, *j) } else { (*j, *i) });
            }
        }
    }
    (near, false)
}

/// Whether an instance's tools overlap themselves moved by the `spacing`, toward the next instance
/// of the neighbours whose distance is nearest to it: a pair on a straight stretch, if there is one.
fn neighbours_overlap_when_straight(instances: &[Instance], spacing: f64) -> bool {
    let straight = instances
        .windows(2)
        .filter_map(|pair| match pair {
            [a, b] if b.number == a.number + 1 => Some((a, b.bounds.center() - a.bounds.center())),
            _ => None,
        })
        .min_by(|(_, g), (_, h)| (g.len() - spacing).abs().total_cmp(&(h.len() - spacing).abs()));
    let Some((a, gap)) = straight.filter(|(_, g)| g.len() > 1e-9) else { return false };
    let next = gap * (spacing / gap.len());
    a.tools.iter().any(|(tool, _)| {
        let Ok(moved) = super::kernel::transform_matrix(tool, super::translation(next)) else { return false };
        let Some(moved_box) = more::exact_box(&moved) else { return false };
        a.tools.iter().any(|(other, other_box)| super::shares_material(other, Some(other_box), &moved, Some(&moved_box), &[]))
    })
}

/// The pairs of instances of a pattern found to overlap, by their numbers.
#[derive(Default)]
pub(super) struct Overlaps {
    pairs: BTreeSet<(usize, usize)>,
    /// Not every pair was compared, so there may be more.
    cut_short: bool,
}

impl Overlaps {
    /// The warning that names the overlapping instances, or `None` when there are none.
    pub(super) fn note(&self) -> Option<String> {
        let mut named: Vec<String> = self.pairs.iter().take(NAMED_PAIRS).map(|(a, b)| format!("{a} and {b}")).collect();
        if named.is_empty() {
            return None;
        }
        match self.pairs.len().saturating_sub(named.len()) {
            _ if self.cut_short => named.push("and others".into()),
            0 => {}
            1 => named.push("1 more pair".into()),
            n => named.push(format!("{n} more pairs")),
        }
        Some(format!(
            "instances {} overlap (1 is the original): they are closer together than the spacing along the path. Skip one of each pair or space them wider",
            named.join(", ")
        ))
    }
}
