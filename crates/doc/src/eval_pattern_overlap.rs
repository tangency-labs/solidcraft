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
use crate::lineage::Traced;

/// The most pairs of instances the warning names; it counts the others.
const NAMED_PAIRS: usize = 6;
/// The most pairs of instances whose tools are compared, those with the nearest middles first: a
/// pattern of very many copies must not take long over a warning, and the pairs crowded at a bend
/// are nearer than those the spacing apart.
const COMPARED_PAIRS: usize = 32;
/// The most pairs of instances whose boxes meet that are looked for.
const NEAR_PAIRS: usize = 4096;
/// The most pairs of instances whose boxes are looked at for that.
const VISITED_PAIRS: usize = 1_000_000;
/// The most straight stretches a cut is tried on for a groove.
const TRIED_STRETCHES: usize = 16;
/// The most points two tools share that are tried in a body's material.
const POINTS_PER_PAIR: usize = 8;
/// The most faces of a tool whose round faces' axes are tried.
const PROBED_FACES: usize = 8;

/// One instance of a cut: its number (1 is the original), how it is placed from the original, its
/// tools with their exact boxes, and the box round them all.
struct Instance {
    number: usize,
    transform: crate::Mat,
    tools: Vec<(Body, Aabb3)>,
    bounds: Aabb3,
}

impl Instance {
    /// `None` without tools, or with one that has no exact box (a mesh).
    fn new(number: usize, transform: crate::Mat, bodies: impl Iterator<Item = Body>) -> Option<Self> {
        let tools = bodies.map(|b| more::exact_box(&b).map(|bounds| (b, bounds))).collect::<Option<Vec<_>>>()?;
        let bounds = tools.iter().map(|(_, b)| *b).reduce(|a, b| a.union(&b))?;
        Some(Instance { number, transform, tools, bounds })
    }

    /// Whether `other` lies on one straight stretch of the path with this one: it is this one moved
    /// without turning, by as many times the `spacing` as their numbers differ. Such a pair is not
    /// closer together than the spacing.
    fn in_line_with(&self, other: &Instance, spacing: f64) -> bool {
        let ([ax, ay, az, a], [bx, by, bz, b]) = (&self.transform, &other.transform);
        let same = |u: &[f64; 4], v: &[f64; 4]| u.iter().zip(v).all(|(u, v)| (u - v).abs() <= 1e-9);
        let at = |t: &[f64; 4]| Vec3::new(t[0], t[1], t[2]);
        let along = self.number.abs_diff(other.number) as f64 * spacing;
        same(ax, bx) && same(ay, by) && same(az, bz) && (at(a).dist(at(b)) - along).abs() <= 1e-6 * along.max(1.0)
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

/// The distance along the path from one instance to the next; `None` where it differs from copy to
/// copy (a distance formula), which this warning does not cover.
fn spacing_of(pattern: &PatternKind, vals: &BTreeMap<String, Value>) -> Option<f64> {
    let PatternKind::Path { count, spacing, extent, distance_formula: None, .. } = pattern else { return None };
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
    /// `None` when no two instances are near but those on one straight stretch, or when the spacing
    /// alone makes neighbours overlap: such a pattern is meant to (a groove made of round cuts).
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
            .and_then(|bodies| Instance::new(1, crate::IDENTITY, bodies.into_iter()))
            .into_iter()
            .chain(copies.into_iter().filter_map(|(p, bodies)| Instance::new(p.slot.number, p.transform, bodies.into_iter())))
            .collect();
        let (mut near, mut cut_short) = near_pairs(&instances, spacing);
        if near.is_empty() || is_groove(&instances, spacing) {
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

/// The pairs of `instances` whose boxes meet, the lower number first, without those on one straight
/// stretch, and whether there may be more ([`NEAR_PAIRS`], [`VISITED_PAIRS`]). They are swept along
/// the axis the instances spread most along, so a row along any axis is passed quickly.
fn near_pairs(instances: &[Instance], spacing: f64) -> (Vec<(usize, usize)>, bool) {
    let Some(all) = instances.iter().map(|i| i.bounds).reduce(|a, b| a.union(&b)) else { return (Vec::new(), false) };
    let spread = all.max - all.min;
    let on: fn(Vec3) -> f64 = if spread.x >= spread.y && spread.x >= spread.z {
        |p| p.x
    } else if spread.y >= spread.z {
        |p| p.y
    } else {
        |p| p.z
    };
    let mut order: Vec<(usize, &Instance)> = instances.iter().enumerate().collect();
    order.sort_by(|(_, a), (_, b)| on(a.bounds.min).total_cmp(&on(b.bounds.min)));
    let (mut near, mut visited) = (Vec::new(), 0usize);
    for (k, (i, a)) in order.iter().enumerate() {
        for (j, b) in order.iter().skip(k + 1).take_while(|(_, b)| on(b.bounds.min) <= on(a.bounds.max)) {
            visited += 1;
            if visited > VISITED_PAIRS {
                return (near, true);
            }
            if a.bounds.meets(&b.bounds) && !a.in_line_with(b, spacing) {
                if near.len() == NEAR_PAIRS {
                    return (near, true);
                }
                near.push(if a.number < b.number { (*i, *j) } else { (*j, *i) });
            }
        }
    }
    (near, false)
}

/// Whether the spacing alone makes neighbours overlap, on every straight stretch that two instances
/// next to each other lie on. A cut that isn't round can overlap itself along one stretch and not
/// along another. Where no two lie on one, as round a circle, the two whose distance is nearest to
/// what their numbers give stand for a stretch.
fn is_groove(instances: &[Instance], spacing: f64) -> bool {
    let pairs = || {
        instances.windows(2).filter_map(|pair| match pair {
            [a, b] => {
                let gap = b.bounds.center() - a.bounds.center();
                (gap.len() > 1e-9 && b.number > a.number).then_some((a, b, gap))
            }
            _ => None,
        })
    };
    // Each stretch once: the instances on it are turned and set apart the same way.
    let mut stretches: Vec<(&Instance, Vec3)> = Vec::new();
    for (a, _, gap) in pairs().filter(|(a, b, _)| a.in_line_with(b, spacing)) {
        let step = gap * (spacing / gap.len());
        let known = |(c, other): &(&Instance, Vec3)| {
            step.dist(*other) <= 1e-6 * spacing
                && a.transform.iter().take(3).flatten().zip(c.transform.iter().take(3).flatten()).all(|(u, v)| (u - v).abs() <= 1e-9)
        };
        if !stretches.iter().any(known) {
            if stretches.len() == TRIED_STRETCHES {
                break;
            }
            stretches.push((a, step));
        }
    }
    if stretches.is_empty() {
        let off = |(a, b, gap): &(&Instance, &Instance, Vec3)| (gap.len() / b.number.abs_diff(a.number) as f64 - spacing).abs();
        stretches.extend(pairs().min_by(|one, other| off(one).total_cmp(&off(other))).map(|(a, _, gap)| (a, gap * (spacing / gap.len()))));
    }
    !stretches.is_empty() && stretches.iter().all(|(a, step)| overlaps_itself(a, *step))
}

/// Whether an instance's tools share material with themselves moved by `step`.
fn overlaps_itself(a: &Instance, step: Vec3) -> bool {
    let tools: Vec<_> = a.tools.iter().map(|(tool, bounds)| (tool, Some(bounds))).collect();
    let moved: Vec<Traced> = a
        .tools
        .iter()
        .filter_map(|(tool, _)| super::kernel::transform_matrix(tool, super::translation(step)).ok())
        .map(|body| Traced { body, lineage: None, recipe: None })
        .collect();
    super::share_material(&tools, &[(&moved, &[])]).contains(&true)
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
        Some(format!("instances {} overlap (1 is the original) where the path bends. Skip one of each pair or space them wider", named.join(", ")))
    }
}
