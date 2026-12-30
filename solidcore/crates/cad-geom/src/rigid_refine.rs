//! Bringing a part that already lies near its place closer to it, by the nearest points of a
//! fixed reference: iterated closest points (P. J. Besl and N. D. `McKay`, "A Method for
//! Registration of 3-D Shapes", IEEE Trans. PAMI 14(2), 1992) with the farthest pairs left out
//! (D. Chetverikov et al., "The Trimmed Iterative Closest Point Algorithm", ICPR 2002).
//!
//! Each step pairs every sample with the nearest point of the reference and takes the rigid
//! motion that brings the pairs closest ([`crate::pair_fit`]). What it makes less is always taken
//! over the same number of samples: one with nothing within reach counts as far off as the reach.
//! So losing pairs can never look like a better fit, and no step makes the measure larger.
//!
//! The answer is the best place near the start, not the best of all. Whether the shapes fix a
//! place at all is asked at the end: a flat face on a flat face can slide.

use cad_values::Vec3;

use crate::affine::{self, Matrix};
use crate::eigen;
use crate::pair_fit::{self, Pair};
use crate::simplify::nearest::{Aabb3, Bvh, closest_on_triangle};
use crate::vec_geom::Vec3Geom as _;
use crate::vector;

type V = [f64; 3];

/// Fewer matched samples than this share of them all say too little to go by.
pub const LEAST_OVERLAP: f64 = 0.1;

/// The place is fixed when the pairs resist every small motion: for each, the mean square of how
/// far the surfaces would part is at least this share of the motion's own. Below, the motion
/// slides the part along the reference.
const HOLD: f64 = 5.0e-3;

/// Settled when what is left to go is below this share of the samples' reach from their middle.
const SETTLED: f64 = 2.0e-6;

/// The most a step is stretched when the steps before it went the same way.
const STRETCH: f64 = 50.0;

/// The points round a point of a cloud that its surface's direction is taken from.
const AROUND: usize = 16;

/// The fixed part: the triangles of a mesh, or the points of a cloud.
#[derive(Clone, Debug)]
pub struct Reference {
    points: Vec<Vec3>,
    /// Empty for a cloud.
    triangles: Vec<[u32; 3]>,
    bvh: Bvh,
}

/// The nearest point of a reference, and which of its points or triangles it is on.
#[derive(Clone, Copy, Debug)]
struct Near {
    at: Vec3,
    item: u32,
    distance: f64,
}

impl Reference {
    /// The points of a cloud. One that is not finite is never the nearest.
    #[must_use]
    pub fn cloud(points: Vec<Vec3>) -> Reference {
        let boxes: Vec<Aabb3> = points.iter().map(|&p| box_of([p])).collect();
        Reference {
            bvh: Bvh::new(&boxes),
            points,
            triangles: Vec::new(),
        }
    }

    /// The triangles of a mesh, also between their corners.
    #[must_use]
    pub fn mesh(points: Vec<Vec3>, triangles: Vec<[u32; 3]>) -> Reference {
        let boxes: Vec<Aabb3> = triangles
            .iter()
            .map(|t| corners(&points, t).map_or(Aabb3::EMPTY, box_of))
            .collect();
        Reference {
            bvh: Bvh::new(&boxes),
            points,
            triangles,
        }
    }

    /// The point of item `item` nearest `p`.
    fn on(&self, item: u32, p: Vec3) -> Option<Near> {
        let at = if self.triangles.is_empty() {
            self.points
                .get(item as usize)
                .copied()
                .filter(|q| q.is_finite())?
        } else {
            let [a, b, c] = corners(&self.points, self.triangles.get(item as usize)?)?;
            closest_on_triangle(p, a, b, c)
        };
        Some(Near {
            at,
            item,
            distance: at.dist(p),
        })
    }

    /// The nearest point within `reach` of `p`. `guess` is an item likely to be near.
    fn nearest(&self, p: Vec3, reach: f64, guess: Option<u32>) -> Option<Near> {
        let first = guess
            .and_then(|item| self.on(item, p))
            .filter(|n| n.distance <= reach);
        let best = std::cell::Cell::new(first);
        let within = || best.get().map_or(reach, |n| n.distance);
        self.bvh.visit(
            |b| b.gap(p) <= within(),
            |item| {
                if let Some(n) = self.on(item, p)
                    && n.distance <= reach
                    // Of several as near, the first: the answer hangs on no order of search.
                    && best.get().is_none_or(|b| (n.distance, n.item) < (b.distance, b.item))
                {
                    best.set(Some(n));
                }
            },
        );
        best.get()
    }

    /// The direction the surface faces at item `item`, to either side.
    fn facing(&self, item: u32) -> Option<Vec3> {
        if let Some(t) = self.triangles.get(item as usize) {
            let [a, b, c] = corners(&self.points, t)?;
            return (b - a).cross(c - a).normalized();
        }
        let p = self.points.get(item as usize).copied()?;
        let around = self.around(p)?;
        let share = 1.0 / around.len() as f64;
        let middle = around.iter().fold(Vec3::ZERO, |s, q| s + (*q - p) * share);
        let size = around.iter().map(|q| q.dist(p)).fold(0.0, f64::max);
        let mut spread = [[0.0; 3]; 3];
        for q in &around {
            let d = (*q - p - middle) * (1.0 / size);
            add_square(&mut spread, [d.x, d.y, d.z], share);
        }
        let e = eigen::symmetric(spread).ok()?;
        let [x, y, z] = e.vectors.map(|[least, _, _]| least);
        Vec3::new(x, y, z).normalized()
    }

    /// The [`AROUND`] points nearest `p` that don't all lie on it.
    fn around(&self, p: Vec3) -> Option<Vec<Vec3>> {
        // The box over everything halves until few points are left within reach.
        let mut far = 0.0_f64;
        let mut whole = true;
        self.bvh.visit(
            |b| {
                if std::mem::take(&mut whole) {
                    far = b.farthest(p);
                }
                false
            },
            |_| {},
        );
        let within = |reach: f64, most: usize| {
            let found = std::cell::RefCell::new(Vec::new());
            self.bvh.visit(
                |b| found.borrow().len() < most && b.gap(p) <= reach,
                |item| {
                    if let Some(n) = self.on(item, p).filter(|n| n.distance <= reach) {
                        found.borrow_mut().push((n.distance, n.item));
                    }
                },
            );
            found.into_inner()
        };
        // From small to large: a search within a small reach looks at little.
        let mut reach = far / 16_777_216.0;
        while within(reach, AROUND + 1).len() <= AROUND && reach < far {
            reach *= 2.0;
        }
        let mut found = within(reach, usize::MAX);
        found.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        found.truncate(AROUND + 1);
        let reaches = found.last().is_some_and(|(d, _)| *d > 0.0);
        (found.len() > 3 && reaches).then(|| {
            found
                .iter()
                .filter_map(|(_, i)| self.points.get(*i as usize).copied())
                .collect()
        })
    }
}

fn corners(points: &[Vec3], [a, b, c]: &[u32; 3]) -> Option<[Vec3; 3]> {
    let at = |i: &u32| points.get(*i as usize).copied().filter(|p| p.is_finite());
    Some([at(a)?, at(b)?, at(c)?])
}

fn box_of<const N: usize>(points: [Vec3; N]) -> Aabb3 {
    let mut b = Aabb3::EMPTY;
    for p in points {
        b.add(p);
    }
    b
}

/// Adds `share · c cᵀ`.
fn add_square<const N: usize>(m: &mut [[f64; N]; N], c: [f64; N], share: f64) {
    for (row, x) in m.iter_mut().zip(c) {
        for (entry, y) in row.iter_mut().zip(c) {
            *entry += share * x * y;
        }
    }
}

/// `count` points spread evenly over the triangles of a mesh, the same ones every time: a large
/// triangle gets more of them than a small one, whatever its corners.
#[must_use]
pub fn spread_over(points: &[Vec3], triangles: &[[u32; 3]], count: usize) -> Vec<Vec3> {
    let areas: Vec<f64> = triangles
        .iter()
        .map(|t| corners(points, t).map_or(0.0, |[a, b, c]| 0.5 * (b - a).cross(c - a).len()))
        .collect();
    let whole: f64 = areas.iter().sum();
    if !(whole > 0.0 && whole.is_finite()) {
        return Vec::new();
    }
    let step = whole / count as f64;
    let mut out = Vec::with_capacity(count);
    let mut passed = 0.0;
    for (t, area) in triangles.iter().zip(areas) {
        passed += area;
        let Some([a, b, c]) = corners(points, t) else {
            continue;
        };
        while out.len() < count && (out.len() as f64 + 0.5) * step <= passed {
            // Even weights without a pattern: M. Roberts' R2 sequence, folded into the triangle.
            let k = out.len() as f64;
            let (u, v) = (
                (0.5 + k * 0.754_877_666_246_692_7).fract(),
                (0.5 + k * 0.569_840_290_998_053_3).fract(),
            );
            let (u, v) = if u + v > 1.0 {
                (1.0 - u, 1.0 - v)
            } else {
                (u, v)
            };
            out.push(a + (b - a) * u + (c - a) * v);
        }
    }
    out
}

/// Which points of the part to go by: balls round chosen places, to keep to or to leave out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Region {
    /// Only points within the radius of one of these count. Empty: all.
    pub near: Vec<Vec3>,
    /// Points within the radius of one of these never count, whatever `near` says.
    pub not_near: Vec<Vec3>,
    /// The balls' radius.
    pub radius: f64,
}

impl Region {
    /// Whether every point counts.
    #[must_use]
    pub fn is_everything(&self) -> bool {
        self.near.is_empty() && self.not_near.is_empty()
    }

    /// Whether `p` counts.
    #[must_use]
    pub fn holds(&self, p: Vec3) -> bool {
        let by = |places: &[Vec3]| places.iter().any(|q| q.dist(p) <= self.radius);
        (self.near.is_empty() || by(&self.near)) && !by(&self.not_near)
    }
}

/// How to look for a better place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RefineOptions {
    /// A sample is paired only with a reference point at most this far from it.
    pub max_distance: f64,
    /// The share of the samples, from 0 to below 1, that each step leaves out: those farthest
    /// from the reference.
    pub leave_out: f64,
    /// The most steps.
    pub max_steps: usize,
}

/// Why the search ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// Another step would move it by next to nothing.
    Settled,
    /// It was still moving after the last step allowed.
    StepLimit,
    /// Too few samples have the reference within reach ([`LEAST_OVERLAP`]).
    LittleOverlap,
    /// The part can slide or turn along the reference without parting from it.
    Undetermined,
    /// The caller called it off.
    Cancelled,
}

impl Stopped {
    /// Whether the place found is worth taking.
    #[must_use]
    pub fn has_place(self) -> bool {
        matches!(self, Self::Settled | Self::StepLimit)
    }
}

/// How far all the samples lie from the reference, at one place.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Apart {
    /// The samples with the reference within reach.
    pub matched: usize,
    /// The root mean square over all the samples, one without a match counted as the reach.
    pub rms: f64,
    /// The distance half of all the samples are within; the reach when fewer have a match.
    pub median: f64,
}

/// What [`refine`] found.
#[derive(Clone, Debug, PartialEq)]
pub struct Refined {
    /// The motion from the start to the place found. It never resizes or mirrors.
    pub matrix: Matrix,
    /// Why the search ended.
    pub stopped: Stopped,
    /// The steps made.
    pub steps: usize,
    /// All the samples: what `matched` and `used` are out of.
    pub samples: usize,
    /// The samples the last step went by.
    pub used: usize,
    /// At the start.
    pub before: Apart,
    /// At the place found, over the same samples.
    pub after: Apart,
}

/// One place of the part, with the nearest point of every sample.
struct Place {
    matrix: Matrix,
    near: Vec<Option<Near>>,
    /// The samples to go by, nearest first.
    used: Vec<usize>,
    /// What the steps make less: the squared distances of the nearest samples, the rest left out.
    cost: f64,
}

struct Search<'a> {
    samples: &'a [V],
    reference: &'a Reference,
    options: RefineOptions,
    /// How many samples count.
    keep: usize,
}

fn vec([x, y, z]: V) -> Vec3 {
    Vec3::new(x, y, z)
}

impl Search<'_> {
    /// The part at `matrix`; `None` once called off.
    fn place(
        &self,
        matrix: Matrix,
        last: Option<&Place>,
        cancelled: &dyn Fn() -> bool,
    ) -> Option<Place> {
        let reach = self.options.max_distance;
        let mut near = Vec::with_capacity(self.samples.len());
        for (k, &p) in self.samples.iter().enumerate() {
            if k % 1024 == 0 && cancelled() {
                return None;
            }
            let guess = last
                .and_then(|l| l.near.get(k).copied().flatten())
                .map(|n| n.item);
            let at = vec(affine::apply_point(&matrix, p));
            near.push(self.reference.nearest(at, reach, guess));
        }
        let mut found: Vec<(f64, usize)> = near
            .iter()
            .enumerate()
            .filter_map(|(k, n)| n.map(|n| (n.distance, k)))
            .collect();
        found.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        found.truncate(self.keep);
        let missing = (self.keep - found.len()) as f64;
        let cost = found.iter().map(|(d, _)| d * d).sum::<f64>() + missing * reach * reach;
        Some(Place {
            matrix,
            near,
            used: found.into_iter().map(|(_, k)| k).collect(),
            cost,
        })
    }

    fn little_overlap(&self, place: &Place) -> bool {
        let matched = place.near.iter().flatten().count();
        matched < 3 || (matched as f64) < LEAST_OVERLAP * self.samples.len() as f64
    }

    /// The motion from the start that brings the pairs of `place` closest.
    fn best(&self, place: &Place) -> Option<Matrix> {
        let pairs: Vec<Pair> = place
            .used
            .iter()
            .filter_map(|&k| {
                let n = place.near.get(k).copied().flatten()?;
                Some(Pair {
                    moving: *self.samples.get(k)?,
                    fixed: [n.at.x, n.at.y, n.at.z],
                })
            })
            .collect();
        pair_fit::fit_pairs(&pairs).ok().map(|f| f.matrix)
    }

    /// The longest way a sample goes from one motion to the other.
    fn way(&self, from: &Matrix, to: &Matrix) -> f64 {
        self.samples
            .iter()
            .map(|&p| {
                let (a, b) = (affine::apply_point(from, p), affine::apply_point(to, p));
                vec(a).dist(vec(b))
            })
            .fold(0.0, f64::max)
    }

    /// The motion from `from` to `to`, gone on with by `more` times as much.
    fn beyond(&self, from: &Matrix, to: &Matrix, more: f64) -> Option<Matrix> {
        let pairs: Vec<Pair> = self
            .samples
            .iter()
            .map(|&p| {
                let (a, b) = (affine::apply_point(from, p), affine::apply_point(to, p));
                Pair {
                    moving: p,
                    fixed: vector::add(b, vector::scaled(vector::sub(b, a), more)),
                }
            })
            .collect();
        pair_fit::fit_pairs(&pairs).ok().map(|f| f.matrix)
    }

    /// Whether the pairs of `place` resist every small motion (N. Gelfand et al., "Geometrically
    /// Stable Sampling for the ICP Algorithm", 3DIM 2003).
    fn held(&self, place: &Place) -> bool {
        let pairs: Vec<(Vec3, Vec3)> = place
            .used
            .iter()
            .filter_map(|&k| {
                let n = place.near.get(k).copied().flatten()?;
                Some((n.at, self.reference.facing(n.item)?))
            })
            .collect();
        let share = 1.0 / pairs.len().max(1) as f64;
        let middle = pairs.iter().fold(Vec3::ZERO, |s, (p, _)| s + *p * share);
        let arm = vector::non_negative_sqrt(
            pairs
                .iter()
                .map(|(p, _)| (*p - middle).len2() * share)
                .sum(),
        );
        if !(arm > 0.0 && arm.is_finite()) {
            return false;
        }
        let mut resists = [[0.0; 6]; 6];
        for (p, n) in &pairs {
            let turn = ((*p - middle) * (1.0 / arm)).cross(*n);
            add_square(&mut resists, [turn.x, turn.y, turn.z, n.x, n.y, n.z], share);
        }
        eigen::symmetric(resists).is_ok_and(|e| e.values.first().is_some_and(|least| *least > HOLD))
    }

    fn apart(&self, place: &Place) -> Apart {
        let reach = self.options.max_distance;
        let mut d: Vec<f64> = place
            .near
            .iter()
            .map(|n| n.map_or(reach, |n| n.distance))
            .collect();
        d.sort_unstable_by(f64::total_cmp);
        let square: f64 = d.iter().map(|d| (d / reach) * (d / reach)).sum();
        Apart {
            matched: place.near.iter().flatten().count(),
            rms: reach * vector::non_negative_sqrt(square / d.len().max(1) as f64),
            median: d.get(d.len() / 2).copied().unwrap_or(reach),
        }
    }
}

/// Moves `samples`, points of a part that already lies near its place, closer to `reference`.
/// `cancelled` is asked often.
///
/// The same input gives the same answer. Samples must be finite; the options in range.
#[must_use]
pub fn refine(
    samples: &[V],
    reference: &Reference,
    options: RefineOptions,
    cancelled: &dyn Fn() -> bool,
) -> Refined {
    let left_out = (samples.len() as f64 * options.leave_out.clamp(0.0, 1.0)).floor() as usize;
    let search = Search {
        samples,
        reference,
        options,
        keep: samples.len().saturating_sub(left_out),
    };
    let mut result = Refined {
        matrix: affine::IDENTITY,
        stopped: Stopped::Cancelled,
        steps: 0,
        samples: samples.len(),
        used: 0,
        before: Apart::default(),
        after: Apart::default(),
    };
    let Some(mut place) = search.place(affine::IDENTITY, None, cancelled) else {
        return result;
    };
    result.before = search.apart(&place);
    let middle = vector::mean_point(samples.iter().copied());
    let reach = samples
        .iter()
        .map(|&p| vector::length(vector::sub(p, middle)))
        .fold(0.0, f64::max);
    // Far from the origin the coordinates themselves round.
    let settled = SETTLED * reach + 8.0 * f64::EPSILON * vector::length(middle);
    let mut last_way: Option<f64> = None;
    result.stopped = loop {
        if search.little_overlap(&place) {
            break Stopped::LittleOverlap;
        }
        if result.steps >= options.max_steps {
            break Stopped::StepLimit;
        }
        let Some(matrix) = search.best(&place) else {
            break Stopped::Undetermined;
        };
        let way = search.way(&place.matrix, &matrix);
        let Some(mut next) = search.place(matrix, Some(&place), cancelled) else {
            return result;
        };
        result.steps += 1;
        // Steps shrink by about the same share each time, so what is left to go is the rest of
        // that series.
        let left = last_way.filter(|last| way < *last).map(|last| {
            let share = way / last;
            share / (1.0 - share)
        });
        let ends = way <= 0.1 * settled || left.is_some_and(|more| way * (1.0 + more) <= settled);
        last_way = Some(way);
        if !ends
            && let Some(more) = left.map(|m| m.min(STRETCH)).filter(|m| *m > 0.5)
            && let Some(far) = search.beyond(&place.matrix, &next.matrix, more)
        {
            let Some(far) = search.place(far, Some(&next), cancelled) else {
                return result;
            };
            if far.cost < next.cost {
                next = far;
                last_way = None;
            }
        }
        place = next;
        if ends {
            break Stopped::Settled;
        }
    };
    if result.stopped.has_place() && !search.held(&place) {
        result.stopped = Stopped::Undetermined;
    }
    result.used = place.used.len();
    result.after = search.apart(&place);
    result.matrix = place.matrix;
    result
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;

    const OPTIONS: RefineOptions = RefineOptions {
        max_distance: 4.0,
        leave_out: 0.1,
        max_steps: 100,
    };

    /// A stepped block without a symmetry: 60 × 40 × 12, with an end 20 mm wide that is 20 high
    /// and stands 30 deep.
    fn block() -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let (mut points, mut triangles) = (Vec::new(), Vec::new());
        for (lo, hi) in [
            ([0.0, 0.0, 0.0], [60.0, 40.0, 12.0]),
            ([0.0, 0.0, 12.0], [20.0, 30.0, 20.0]),
        ] {
            let first = points.len() as u32;
            for k in 0..8 {
                let at = |axis: usize| {
                    if k >> axis & 1 == 1 {
                        hi[axis]
                    } else {
                        lo[axis]
                    }
                };
                points.push(Vec3::new(at(0), at(1), at(2)));
            }
            for [a, b, c, d] in [
                [0, 1, 3, 2],
                [4, 5, 7, 6],
                [0, 1, 5, 4],
                [2, 3, 7, 6],
                [0, 2, 6, 4],
                [1, 3, 7, 5],
            ] {
                triangles.push([first + a, first + b, first + c]);
                triangles.push([first + a, first + c, first + d]);
            }
        }
        (points, triangles)
    }

    /// Turned by `deg` about a slanted axis through the block, then shifted.
    fn off(deg: f64, by: V) -> Matrix {
        let axis = vector::unit([1.0, -2.0, 3.0]).unwrap();
        let turn = affine::rotation([30.0, 20.0, 8.0], axis, deg.to_radians()).unwrap();
        let mut m = turn;
        for k in 0..3 {
            m[3][k] += by[k];
        }
        m
    }

    fn moved(points: &[Vec3], m: &Matrix) -> Vec<V> {
        points
            .iter()
            .map(|p| affine::apply_point(m, [p.x, p.y, p.z]))
            .collect()
    }

    /// The farthest a corner of the block ends from where it belongs.
    fn miss(found: &Refined, start: &Matrix) -> f64 {
        block()
            .0
            .iter()
            .map(|p| {
                let q = affine::apply_point(start, [p.x, p.y, p.z]);
                vec(affine::apply_point(&found.matrix, q)).dist(*p)
            })
            .fold(0.0, f64::max)
    }

    fn block_reference() -> Reference {
        let (p, t) = block();
        Reference::mesh(p, t)
    }

    #[test]
    fn a_part_near_its_place_comes_home() {
        let (p, t) = block();
        let samples = spread_over(&p, &t, 3000);
        let start = off(2.0, [1.2, -0.8, 0.6]);
        let from = moved(&samples, &start);
        let found = refine(&from, &block_reference(), OPTIONS, &|| false);
        assert_eq!(found.stopped, Stopped::Settled, "{found:?}");
        assert!(
            miss(&found, &start) < 1e-3,
            "{} {found:?}",
            miss(&found, &start)
        );
        assert!(found.steps < 60, "{found:?}");
        assert!((affine::linear_determinant(&found.matrix) - 1.0).abs() < 1e-12);
        assert!(pair_fit::turn_error(&found.matrix) < 1e-12);
        assert!(
            found.before.rms > 0.5 && found.after.rms < 1e-3,
            "{found:?}"
        );
        // The same again, to the bit.
        assert_eq!(found, refine(&from, &block_reference(), OPTIONS, &|| false));
    }

    #[test]
    fn a_cloud_on_other_samples_of_the_same_part_comes_within_its_spacing() {
        let (p, t) = block();
        let start = off(1.5, [0.9, 0.7, -0.8]);
        let from = moved(&spread_over(&p, &t, 2999), &start);
        for count in [10_000, 40_000, 160_000] {
            let reference = Reference::cloud(spread_over(&p, &t, count));
            let found = refine(&from, &reference, OPTIONS, &|| false);
            assert_eq!(found.stopped, Stopped::Settled, "{found:?}");
            let spacing = (9200.0 / count as f64).sqrt();
            let miss = miss(&found, &start);
            assert!(miss < 0.5 * spacing, "{miss} {spacing} {found:?}");
        }
    }

    #[test]
    fn far_off_points_and_a_missing_half_do_not_pull() {
        let (p, t) = block();
        let mut samples = spread_over(&p, &t, 4000);
        // The scan misses everything past x = 45, and 8% of it is a table 3 mm under the part.
        samples.retain(|p| p.x < 45.0);
        for k in 0..samples.len() / 12 {
            let (x, y) = ((k % 23) as f64 * 1.9, (k / 23) as f64 * 3.0);
            samples.push(Vec3::new(x, y, -3.0));
        }
        let start = off(1.0, [0.5, -0.4, 0.3]);
        let from = moved(&samples, &start);
        let found = refine(&from, &block_reference(), OPTIONS, &|| false);
        assert_eq!(found.stopped, Stopped::Settled, "{found:?}");
        assert!(
            miss(&found, &start) < 2e-3,
            "{} {found:?}",
            miss(&found, &start)
        );
        // Without leaving the table out, it pulls.
        let all = RefineOptions {
            leave_out: 0.0,
            ..OPTIONS
        };
        let pulled = refine(&from, &block_reference(), all, &|| false);
        assert!(miss(&pulled, &start) > 0.02, "{pulled:?}");
        // Out of reach it can't, also when nothing is left out.
        let near = RefineOptions {
            max_distance: 2.0,
            ..all
        };
        let kept = refine(&from, &block_reference(), near, &|| false);
        assert!(
            miss(&kept, &start) < 2e-3,
            "{} {kept:?}",
            miss(&kept, &start)
        );
    }

    #[test]
    fn what_fixes_no_place_says_so() {
        // A flat face on a flat face slides, as triangles and as points.
        let plate = |z: f64, size: f64| {
            let c = |x: f64, y: f64| Vec3::new(x * size, y * size, z);
            (
                vec![c(-1.0, -1.0), c(1.0, -1.0), c(1.0, 1.0), c(-1.0, 1.0)],
                vec![[0, 1, 2], [0, 2, 3]],
            )
        };
        let (p, t) = plate(0.5, 20.0);
        let from = moved(&spread_over(&p, &t, 1500), &affine::IDENTITY);
        let (q, u) = plate(0.0, 50.0);
        for reference in [
            Reference::cloud(spread_over(&q, &u, 20_000)),
            Reference::mesh(q, u),
        ] {
            let found = refine(&from, &reference, OPTIONS, &|| false);
            assert_eq!(found.stopped, Stopped::Undetermined, "{found:?}");
        }
        // Out of reach, or nearly.
        let (p, t) = block();
        let samples = spread_over(&p, &t, 1000);
        for by in [[500.0, 0.0, 0.0], [62.0, 0.0, 0.0]] {
            let found = refine(
                &moved(&samples, &off(0.0, by)),
                &block_reference(),
                OPTIONS,
                &|| false,
            );
            assert_eq!(found.stopped, Stopped::LittleOverlap, "{found:?}");
        }
        // Nothing to go by at all.
        for none in [Reference::cloud(Vec::new()), block_reference()] {
            let found = refine(&[], &none, OPTIONS, &|| false);
            assert_eq!(found.stopped, Stopped::LittleOverlap, "{found:?}");
        }
    }

    #[test]
    fn a_search_cut_short_is_not_called_settled() {
        let (p, t) = block();
        let from = moved(&spread_over(&p, &t, 2000), &off(2.0, [1.0, 1.0, 1.0]));
        let few = RefineOptions {
            max_steps: 2,
            ..OPTIONS
        };
        let found = refine(&from, &block_reference(), few, &|| false);
        assert_eq!((found.stopped, found.steps), (Stopped::StepLimit, 2));
        assert!(found.after.rms < found.before.rms);
        // Each further step is at least as good.
        let mut last = found.after.rms;
        for max_steps in 3..12 {
            let more = refine(
                &from,
                &block_reference(),
                RefineOptions {
                    max_steps,
                    leave_out: 0.0,
                    ..OPTIONS
                },
                &|| false,
            );
            assert!(
                max_steps == 3 || more.after.rms <= last * (1.0 + 1e-9),
                "{more:?}"
            );
            last = more.after.rms;
        }
        let asked = std::cell::Cell::new(0);
        let off = refine(&from, &block_reference(), OPTIONS, &|| {
            asked.set(asked.get() + 1);
            asked.get() > 5
        });
        assert_eq!(off.stopped, Stopped::Cancelled);
    }

    #[test]
    fn a_region_keeps_to_places_and_leaves_places_out() {
        let at = |x: f64| Vec3::new(x, 0.0, 0.0);
        let mut region = Region {
            radius: 2.0,
            ..Region::default()
        };
        assert!(region.is_everything() && region.holds(at(100.0)));
        region.not_near = vec![at(5.0)];
        assert!(region.holds(at(2.9)) && !region.holds(at(3.1)));
        region.near = vec![at(0.0), at(4.0)];
        assert_eq!(
            [1.9, 2.5, 4.0, 9.0].map(|x| region.holds(at(x))),
            [true, true, false, false]
        );
    }

    #[test]
    fn samples_lie_evenly_over_a_mesh() {
        let (p, t) = block();
        let samples = spread_over(&p, &t, 5000);
        assert_eq!(samples.len(), 5000);
        let whole = Reference::mesh(p, t);
        assert!(
            samples
                .iter()
                .all(|&p| whole.nearest(p, 1.0, None).unwrap().distance < 1e-9)
        );
        // The bottom is 2,400 of the 2 × (2,400 + 720 + 480) + 2 × 600 + 2 × 8 × 50 mm².
        let bottom = samples.iter().filter(|p| p.z.abs() < 1e-9).count() as f64;
        assert!((bottom / 5000.0 - 2400.0 / 9200.0).abs() < 1e-3, "{bottom}");
        assert!(spread_over(&[], &[], 10).is_empty());
    }
}
