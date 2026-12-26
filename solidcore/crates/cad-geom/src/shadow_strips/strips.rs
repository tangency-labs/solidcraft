//! The area of a region that faces up or down which lies under its blockers, by strips.

use std::collections::BTreeSet;

use cad_values::Vec3;

use super::seen::{Edge, Seen};
use super::{Halt, Poll, Shape, Tolerances, View};
use crate::det;
use crate::vec_geom::Vec3Geom as _;

/// Two strip limits closer than this are one.
const SAME_LIMIT: f64 = 1e-9;

/// What covers a region. Areas are on the region's own surface, not as seen.
#[derive(Default)]
pub(super) struct Covered {
    /// The region's area.
    pub(super) total: f64,
    /// The area under a blocker.
    pub(super) blocked: f64,
    /// The area under the box of a face that could not be read, and under nothing else.
    pub(super) unsure: f64,
    /// The largest single blocked piece: its area and its middle, on the region's surface.
    pub(super) widest: Option<(f64, Vec3)>,
    /// The faces that block some of it.
    pub(super) by: BTreeSet<usize>,
}

/// The area of `region` under `blockers`: regions of the same solid that face the other way,
/// and all regions of other solids. "Under" is further along `region`'s own side. A
/// cylindrical region needs the view [`View::across`] its axis.
///
/// # Errors
///
/// [`Halt`] when the poll says so.
pub(super) fn covered(
    region: &Seen,
    blockers: &[&Seen],
    view: &View,
    tol: &Tolerances,
    poll: &mut Poll<'_>,
) -> Result<Covered, Halt> {
    let mut out = Covered::default();
    let Some(measure) = Measure::of(region, view) else {
        return Ok(out);
    };
    let mut near: Vec<&Seen> = blockers
        .iter()
        .copied()
        .filter(|b| may_cover(b, region, tol.height))
        .collect();
    near.sort_by(|a, b| a.min[0].total_cmp(&b.min[0]));
    let limits = limits(region, &near, poll)?;

    let mut own = Sweep::new(&region.edges);
    let mut waiting = near
        .into_iter()
        .map(|b| (b, Sweep::new(&b.edges)))
        .peekable();
    let mut live: Vec<(&Seen, Sweep)> = Vec::new();
    for pair in limits.windows(2) {
        let &[left, right] = pair else { continue };
        let strip = Strip {
            left,
            middle: 0.5 * (left + right),
            right,
        };
        let pieces = own.pieces(strip);
        while let Some(next) = waiting.next_if(|(b, _)| b.min[0] <= strip.middle) {
            live.push(next);
        }
        live.retain(|(b, _)| b.max[0] > strip.middle);
        let mut over = Vec::with_capacity(live.len());
        for (blocker, sweep) in &mut live {
            poll.tick(1)?;
            over.push((*blocker, sweep.pieces(strip)));
        }

        for piece in pieces {
            out.total += measure.area(piece, strip);
            // What any blocker covers, and what a face that was read covers.
            let mut any = Vec::new();
            let mut known = Vec::new();
            for (blocker, theirs) in &over {
                for shared in theirs.iter().filter_map(|t| piece.overlap(*t)) {
                    if shared.high.middle - shared.low.middle <= tol.overlap {
                        continue;
                    }
                    let at = [strip.middle, shared.middle()];
                    // A box counts with the end that faces the region.
                    let height = if matches!(blocker.shape, Shape::Box) {
                        if region.side > 0.0 {
                            blocker.high
                        } else {
                            blocker.low
                        }
                    } else {
                        blocker.height(view, at)
                    };
                    if region.side * (height - region.height(view, at)) <= tol.height {
                        continue;
                    }
                    any.push(shared);
                    if !matches!(blocker.shape, Shape::Box) {
                        known.push(shared);
                        out.by.insert(blocker.face);
                    }
                }
            }
            let mut under_known = 0.0;
            for joined in union(known) {
                let area = measure.area(joined, strip);
                under_known += area;
                if out.widest.is_none_or(|(widest, _)| area > widest) {
                    let at = [strip.middle, joined.middle()];
                    let lifted =
                        view.x * at[0] + view.y * at[1] + view.up * region.height(view, at);
                    out.widest = Some((area, lifted));
                }
            }
            let under_any: f64 = union(any).iter().map(|j| measure.area(*j, strip)).sum();
            out.blocked += under_known;
            out.unsure += (under_any - under_known).max(0.0);
        }
    }
    Ok(out)
}

/// Whether `blocker` overlaps the region in the picture and reaches further than it.
fn may_cover(blocker: &Seen, region: &Seen, height: f64) -> bool {
    let further = if region.side > 0.0 {
        blocker.high > region.low + height
    } else {
        blocker.low < region.high - height
    };
    further
        && blocker.min[0] < region.max[0]
        && region.min[0] < blocker.max[0]
        && blocker.min[1] < region.max[1]
        && region.min[1] < blocker.max[1]
}

/// The values of x that bound the strips: every corner, and every crossing of two outlines,
/// within the region's reach.
fn limits(region: &Seen, near: &[&Seen], poll: &mut Poll<'_>) -> Result<Vec<f64>, Halt> {
    let (from, to) = (region.min[0], region.max[0]);
    let inside = |x: &f64| *x > from && *x < to;
    let mut limits: Vec<f64> = region.edges.iter().flatten().map(|p| p[0]).collect();
    if !near.is_empty() {
        // Every edge with the outline it belongs to, its lower end first.
        let mut all: Vec<(Edge, usize)> = Vec::new();
        for (owner, seen) in std::iter::once(&region).chain(near).enumerate() {
            all.extend(
                seen.edges
                    .iter()
                    .map(|e| (rightwards(*e), owner))
                    .filter(|(e, _)| e[1][0] >= from && e[0][0] <= to),
            );
            if owner > 0 {
                limits.extend(seen.edges.iter().flatten().map(|p| p[0]).filter(inside));
            }
        }
        all.sort_by(|a, b| a.0[0][0].total_cmp(&b.0[0][0]));
        for (i, &(first, owner)) in all.iter().enumerate() {
            for &(second, other) in all.iter().skip(i + 1) {
                if second[0][0] > first[1][0] {
                    break;
                }
                poll.tick(1)?;
                // An outline does not cross itself.
                if owner != other {
                    limits.extend(crossing(first, second).filter(inside));
                }
            }
        }
    }
    limits.sort_by(f64::total_cmp);
    limits.dedup_by(|a, b| (*a - *b).abs() < SAME_LIMIT);
    Ok(limits)
}

fn rightwards([a, b]: Edge) -> Edge {
    if a[0] <= b[0] { [a, b] } else { [b, a] }
}

/// The x at which two edges cross; `None` if they don't, or run parallel.
fn crossing([a, b]: Edge, [c, d]: Edge) -> Option<f64> {
    let cross = |u: [f64; 2], v: [f64; 2]| u[0] * v[1] - u[1] * v[0];
    let first = [b[0] - a[0], b[1] - a[1]];
    let second = [d[0] - c[0], d[1] - c[1]];
    let between = [c[0] - a[0], c[1] - a[1]];
    let span = cross(first, second);
    if span == 0.0 {
        return None;
    }
    let on_first = cross(between, second) / span;
    let on_second = cross(between, first) / span;
    ((0.0..=1.0).contains(&on_first) && (0.0..=1.0).contains(&on_second))
        .then(|| a[0] + on_first * first[0])
}

/// The part of the picture between two limits.
#[derive(Clone, Copy)]
struct Strip {
    left: f64,
    middle: f64,
    right: f64,
}

/// An edge where it runs across a strip: its y at the strip's sides and middle.
#[derive(Clone, Copy)]
struct Line {
    left: f64,
    middle: f64,
    right: f64,
}

/// A four-sided piece of a strip: what an outline holds between two of its edges.
#[derive(Clone, Copy)]
struct Piece {
    low: Line,
    high: Line,
}

impl Piece {
    /// The y half way up, in the middle of the strip.
    fn middle(self) -> f64 {
        0.5 * (self.low.middle + self.high.middle)
    }

    /// What two pieces of one strip share. No edges cross within it, so their order in the
    /// middle is their order all the way.
    fn overlap(self, other: Piece) -> Option<Piece> {
        let low = if other.low.middle > self.low.middle {
            other.low
        } else {
            self.low
        };
        let high = if other.high.middle < self.high.middle {
            other.high
        } else {
            self.high
        };
        (high.middle > low.middle).then_some(Piece { low, high })
    }
}

/// The pieces of one strip joined where they overlap or touch, so that nothing counts twice.
fn union(mut pieces: Vec<Piece>) -> Vec<Piece> {
    pieces.sort_by(|a, b| a.low.middle.total_cmp(&b.low.middle));
    let mut joined: Vec<Piece> = Vec::new();
    for piece in pieces {
        match joined.last_mut() {
            Some(last) if piece.low.middle <= last.high.middle => {
                if piece.high.middle > last.high.middle {
                    last.high = piece.high;
                }
            }
            _ => joined.push(piece),
        }
    }
    joined
}

/// Walks an outline's edges from left to right: an edge joins once its left end is passed and
/// leaves after its right end, so that each strip looks only at the edges across it.
struct Sweep {
    waiting: std::iter::Peekable<std::vec::IntoIter<Edge>>,
    across: Vec<Edge>,
}

impl Sweep {
    fn new(edges: &[Edge]) -> Sweep {
        let mut edges: Vec<Edge> = edges.iter().map(|e| rightwards(*e)).collect();
        edges.sort_by(|a, b| a[0][0].total_cmp(&b[0][0]));
        Sweep {
            waiting: edges.into_iter().peekable(),
            across: Vec::new(),
        }
    }

    /// What the outline holds of a strip, by the even-odd count. The strips must be asked for
    /// from left to right.
    fn pieces(&mut self, strip: Strip) -> Vec<Piece> {
        while let Some(edge) = self.waiting.next_if(|e| e[0][0] <= strip.middle) {
            self.across.push(edge);
        }
        self.across.retain(|e| e[1][0] > strip.middle);
        let mut lines: Vec<Line> = self
            .across
            .iter()
            .map(|&[a, b]| {
                let slope = (b[1] - a[1]) / (b[0] - a[0]);
                let y = |x: f64| a[1] + slope * (x - a[0]);
                Line {
                    left: y(strip.left),
                    middle: y(strip.middle),
                    right: y(strip.right),
                }
            })
            .collect();
        lines.sort_by(|a, b| a.middle.total_cmp(&b.middle));
        let (pairs, _) = lines.as_chunks::<2>();
        pairs
            .iter()
            .map(|&[low, high]| Piece { low, high })
            .collect()
    }
}

/// How an area of the picture measures on the region's surface.
enum Measure {
    /// A plane: the seen area times `stretch`.
    Flat { stretch: f64 },
    /// A cylinder whose axis runs along the strips, at `axis_x` in the picture.
    Round {
        axis_x: f64,
        radius: f64,
        stretch: f64,
    },
}

impl Measure {
    /// `None` for a box, which has no surface to measure.
    fn of(region: &Seen, view: &View) -> Option<Measure> {
        match region.shape {
            Shape::Plane { normal } => Some(Measure::Flat {
                stretch: 1.0 / normal.dot(view.up).abs(),
            }),
            // The axis looks shorter than it is by the sine of its angle to the view.
            Shape::Cylinder {
                origin,
                axis,
                radius,
                ..
            } => Some(Measure::Round {
                axis_x: origin.dot(view.x),
                radius,
                stretch: radius / axis.dot(view.y).abs(),
            }),
            Shape::Box => None,
        }
    }

    fn area(&self, piece: Piece, strip: Strip) -> f64 {
        let width = strip.right - strip.left;
        let at_left = piece.high.left - piece.low.left;
        let at_right = piece.high.right - piece.low.right;
        match *self {
            Measure::Flat { stretch } => 0.5 * (at_left + at_right) * width * stretch,
            // With s the distance in x from the axis, the integral of
            // (k0 + k1 s) radius / sqrt(radius² - s²), over the sine.
            Measure::Round {
                axis_x,
                radius,
                stretch,
            } => {
                let from = ((strip.left - axis_x) / radius).clamp(-1.0, 1.0);
                let to = ((strip.right - axis_x) / radius).clamp(-1.0, 1.0);
                let k1 = (at_right - at_left) / width;
                let k0 = at_left - k1 * (strip.left - axis_x);
                let turn = det::asin(to) - det::asin(from);
                let rise = det::sqrt(1.0 - to * to) - det::sqrt(1.0 - from * from);
                stretch * (k0 * turn - k1 * radius * rise)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI, TAU};

    use cad_values::Vec3;

    use super::super::seen::Seen;
    use super::super::{Halt, Patch, Poll, Shape, Tolerances, View};
    use super::{Covered, covered};
    use crate::det;
    use crate::vec_geom::Vec3Geom as _;

    /// How far the outlines of the curved tests lie from the true circles.
    const SAG: f64 = 1e-3;

    fn tolerances() -> Tolerances {
        Tolerances {
            angle: 1e-6,
            height: 1e-6,
            overlap: 2e-3,
            steps: 16,
        }
    }

    fn v(x: f64, y: f64, z: f64) -> Vec3 {
        Vec3::new(x, y, z)
    }

    fn ring(corners: &[Vec3]) -> Vec<[Vec3; 2]> {
        corners
            .iter()
            .zip(corners.iter().cycle().skip(1))
            .map(|(a, b)| [*a, *b])
            .collect()
    }

    /// A flat face of solid 0 with these corners, its normal out of the material.
    fn flat(normal: Vec3, corners: &[Vec3]) -> Patch {
        Patch {
            face: 0,
            solid: 0,
            shape: Shape::Plane { normal },
            outline: ring(corners),
            error: 0.0,
        }
    }

    /// A level rectangle at height `z`, facing up or down.
    fn rect(z: f64, x0: f64, x1: f64, y0: f64, y1: f64, up: bool) -> Patch {
        flat(
            v(0.0, 0.0, if up { 1.0 } else { -1.0 }),
            &[v(x0, y0, z), v(x1, y0, z), v(x1, y1, z), v(x0, y1, z)],
        )
    }

    /// The points of an arc within [`SAG`] of it: `centre + radius (cos t e1 + sin t e2)`.
    fn arc(centre: Vec3, radius: f64, e1: Vec3, e2: Vec3, from: f64, to: f64) -> Vec<Vec3> {
        let most = 2.0 * det::acos(1.0 - SAG / radius);
        let count = ((to - from).abs() / most).ceil() as u32;
        (0..=count)
            .map(|i| {
                let t = from + (to - from) * f64::from(i) / f64::from(count);
                centre + (e1 * det::cos(t) + e2 * det::sin(t)) * radius
            })
            .collect()
    }

    fn lines(points: &[Vec3]) -> impl Iterator<Item = [Vec3; 2]> + '_ {
        points.windows(2).map(|w| [w[0], w[1]])
    }

    fn cylinder(
        origin: Vec3,
        axis: Vec3,
        radius: f64,
        outward: f64,
        outline: Vec<[Vec3; 2]>,
    ) -> Patch {
        Patch {
            face: 0,
            solid: 0,
            shape: Shape::Cylinder {
                origin,
                axis,
                radius,
                outward,
            },
            outline,
            error: SAG,
        }
    }

    /// A whole cylinder with square ends, its seam drawn twice at the angle `seam`.
    fn whole_cylinder(axis: Vec3, radius: f64, length: f64, seam: f64) -> Patch {
        let e1 = v(1.0, 0.0, 0.0);
        let e2 = axis.cross(e1);
        let far = axis * length;
        let mut outline = Vec::new();
        for centre in [v(0.0, 0.0, 0.0), far] {
            outline.extend(lines(&arc(centre, radius, e1, e2, seam, seam + TAU)));
        }
        let start = (e1 * det::cos(seam) + e2 * det::sin(seam)) * radius;
        outline.push([start, start + far]);
        outline.push([start + far, start]);
        cylinder(v(0.0, 0.0, 0.0), axis, radius, 1.0, outline)
    }

    /// Measures the side `side` of `region` under `patches`, choosing the blockers as a caller
    /// does: of its own solid what faces the other way, of other solids everything.
    fn under(region: &Patch, patches: &[Patch], view: &View, side: f64) -> Covered {
        let region = Seen::new(region, view, side).unwrap();
        let seen: Vec<(f64, Seen)> = patches
            .iter()
            .flat_map(|p| [1.0, -1.0].map(|s| Seen::new(p, view, s).map(|seen| (s, seen))))
            .flatten()
            .collect();
        let blockers: Vec<&Seen> = seen
            .iter()
            .filter(|(s, seen)| seen.solid != region.solid || *s != side)
            .map(|(_, seen)| seen)
            .collect();
        let stopped = || false;
        let mut poll = Poll::new(&stopped, None);
        covered(&region, &blockers, view, &tolerances(), &mut poll).unwrap()
    }

    fn upright() -> View {
        View::along(v(0.0, 0.0, 1.0)).unwrap()
    }

    fn near(got: f64, want: f64, within: f64) {
        assert!((got - want).abs() <= within, "{got}, not {want}");
    }

    #[test]
    fn a_lug_narrower_than_any_grid_is_measured() {
        let plate = rect(0.0, 0.0, 100.0, 0.0, 100.0, true);
        let lug = Patch {
            face: 7,
            ..rect(15.0, 10.0, 28.0, 50.0, 50.02, false)
        };
        let got = under(&plate, &[lug], &upright(), 1.0);
        // 100 × 100, of which 18 × 0.02.
        near(got.total, 10_000.0, 1e-6);
        near(got.blocked, 0.36, 1e-6);
        assert_eq!(got.by, BTreeSet::from([7]));
        // The one piece is the lug's shadow: its middle is on the plate, under the lug's middle.
        let (area, at) = got.widest.unwrap();
        near(area, 0.36, 1e-6);
        assert!(at.dist(v(19.0, 50.01, 0.0)) < 1e-9, "{at:?}");
    }

    #[test]
    fn overlapping_blockers_count_once() {
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let blockers = [
            rect(5.0, 0.0, 6.0, 0.0, 10.0, false),
            rect(6.0, 4.0, 10.0, 0.0, 10.0, false),
        ];
        // Together the two cover all 10 × 10.
        near(
            under(&region, &blockers, &upright(), 1.0).blocked,
            100.0,
            1e-9,
        );
    }

    #[test]
    fn a_blocker_below_does_not_count() {
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let below = [
            rect(-1.0, 0.0, 6.0, 0.0, 10.0, false),
            rect(-1.0, 4.0, 10.0, 0.0, 10.0, false),
        ];
        let got = under(&region, &below, &upright(), 1.0);
        near(got.blocked, 0.0, 0.0);
        assert!(got.by.is_empty());

        // A region that faces down is covered from below.
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, false);
        let below = [
            rect(-1.0, 0.0, 6.0, 0.0, 10.0, true),
            rect(-1.0, 4.0, 10.0, 0.0, 10.0, true),
        ];
        near(
            under(&region, &below, &upright(), -1.0).blocked,
            100.0,
            1e-9,
        );
    }

    #[test]
    fn a_slanted_plane_reports_its_own_area() {
        // 10 × 10 on a plane 60° from level: seen from above it is 10 × 5.
        let (cos, sin) = (0.5, 3f64.sqrt() / 2.0);
        let slope = flat(
            v(0.0, -sin, cos),
            &[
                v(0.0, 0.0, 0.0),
                v(10.0, 0.0, 0.0),
                v(10.0, 10.0 * cos, 10.0 * sin),
                v(0.0, 10.0 * cos, 10.0 * sin),
            ],
        );
        let lid = rect(20.0, -1.0, 11.0, -1.0, 11.0, false);
        let got = under(&slope, &[lid], &upright(), 1.0);
        near(got.total, 100.0, 1e-6);
        near(got.blocked, 100.0, 1e-6);
    }

    #[test]
    fn half_a_cylinder_seen_from_above_keeps_its_full_area() {
        let (x, z) = (v(1.0, 0.0, 0.0), v(0.0, 0.0, 1.0));
        let along = v(0.0, 30.0, 0.0);
        let first = arc(v(0.0, 0.0, 0.0), 10.0, x, z, 0.0, PI);
        let second = arc(along, 10.0, x, z, PI, 0.0);
        let mut outline: Vec<[Vec3; 2]> = lines(&first).chain(lines(&second)).collect();
        outline.push([*first.last().unwrap(), second[0]]);
        outline.push([*second.last().unwrap(), first[0]]);
        let view = View::across(z, v(0.0, 1.0, 0.0)).unwrap();
        let boss = cylinder(v(0.0, 0.0, 0.0), v(0.0, 1.0, 0.0), 10.0, 1.0, outline);
        // Half of 2π × 10 × 30.
        near(under(&boss, &[], &view, 1.0).total, 942.478, 0.01);

        // At x = 6 the circle of radius 10 is 8 above and below its axis. A boss has its side
        // that faces up above; a hole has it below, as the floor of the hole.
        let hole = Patch {
            shape: Shape::Cylinder {
                origin: v(0.0, 0.0, 0.0),
                axis: v(0.0, 1.0, 0.0),
                radius: 10.0,
                outward: -1.0,
            },
            outline: boss.outline.clone(),
            ..boss
        };
        let top = Seen::new(&boss, &view, 1.0).unwrap();
        near(top.height(&view, [6.0, 15.0]), 8.0, 1e-9);
        let ceiling = Seen::new(&hole, &view, -1.0).unwrap();
        near(ceiling.height(&view, [6.0, 15.0]), 8.0, 1e-9);
    }

    #[test]
    fn a_tilted_cylinder_keeps_its_full_area() {
        let (s, c) = det::sin_cos(FRAC_PI_4);
        let axis = v(0.0, s, c);
        let patch = whole_cylinder(axis, 4.0, 30.0, 0.0);
        let view = View::across(v(0.0, 0.0, 1.0), axis).unwrap();
        // The half that faces up: π × 4 × 30.
        near(under(&patch, &[], &view, 1.0).total, 376.991, 0.01);
    }

    #[test]
    fn a_seam_facing_the_viewer_changes_nothing() {
        let axis = v(0.0, 1.0, 0.0);
        let view = View::across(v(0.0, 0.0, 1.0), axis).unwrap();
        // With the axis along Y, the angle -π/2 from X is the top.
        for seam in [-FRAC_PI_2, -FRAC_PI_2 + 40f64.to_radians()] {
            let patch = whole_cylinder(axis, 10.0, 30.0, seam);
            // The half that faces up: π × 10 × 30.
            near(under(&patch, &[], &view, 1.0).total, 942.478, 0.01);
            let up = Seen::new(&patch, &view, 1.0).unwrap();
            assert!(up.holds([0.01, 15.0]) && up.holds([9.0, 1.0]));
            assert!(!up.holds([10.5, 15.0]) && !up.holds([0.0, 31.0]));
        }
    }

    #[test]
    fn a_blocker_crossing_the_edge_counts_only_inside() {
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let blocker = rect(5.0, 5.0, 15.0, 5.0, 15.0, false);
        // The corner they share: 5 × 5.
        near(
            under(&region, &[blocker], &upright(), 1.0).blocked,
            25.0,
            1e-9,
        );
    }

    #[test]
    fn a_box_blocker_is_unsure_not_blocked() {
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let quarter = Patch {
            shape: Shape::Box,
            ..rect(5.0, 0.0, 5.0, 0.0, 5.0, false)
        };
        let got = under(&region, &[quarter], &upright(), 1.0);
        near(got.blocked, 0.0, 0.0);
        near(got.unsure, 25.0, 1e-9);
        assert!(got.by.is_empty());

        // The same box given by all twelve of its edges. A region that faces down meets it
        // only from above it, at its bottom.
        let at = |z: f64| {
            [
                v(0.0, 0.0, z),
                v(5.0, 0.0, z),
                v(5.0, 5.0, z),
                v(0.0, 5.0, z),
            ]
        };
        let (low, high) = (at(-7.0), at(-5.0));
        let mut outline = ring(&low);
        outline.extend(ring(&high));
        outline.extend(low.iter().zip(high).map(|(a, b)| [*a, b]));
        let below = Patch {
            shape: Shape::Box,
            outline,
            ..rect(0.0, 0.0, 1.0, 0.0, 1.0, false)
        };
        let down = rect(0.0, 0.0, 10.0, 0.0, 10.0, false);
        let patches = [below];
        near(under(&down, &patches, &upright(), -1.0).unsure, 25.0, 1e-9);
        near(under(&region, &patches, &upright(), 1.0).unsure, 0.0, 0.0);
    }

    #[test]
    fn a_stop_request_stops_the_sum() {
        let view = upright();
        let plate = rect(0.0, 0.0, 100.0, 0.0, 100.0, true);
        let lug = rect(15.0, 10.0, 28.0, 50.0, 50.02, false);
        let plate = Seen::new(&plate, &view, 1.0).unwrap();
        let lug = Seen::new(&lug, &view, -1.0).unwrap();
        let stopped = || true;
        let mut poll = Poll::new(&stopped, None);
        let got = covered(&plate, &[&lug], &view, &tolerances(), &mut poll);
        assert!(matches!(got, Err(Halt::Stopped)));
    }

    #[test]
    fn a_spent_limit_ends_the_sum() {
        let view = upright();
        let plate = rect(0.0, 0.0, 100.0, 0.0, 100.0, true);
        let lug = rect(15.0, 10.0, 28.0, 50.0, 50.02, false);
        let plate = Seen::new(&plate, &view, 1.0).unwrap();
        let lug = Seen::new(&lug, &view, -1.0).unwrap();
        let stopped = || false;
        let mut poll = Poll::new(&stopped, Some(1));
        let got = covered(&plate, &[&lug], &view, &tolerances(), &mut poll);
        assert!(matches!(got, Err(Halt::Spent)));
    }

    #[test]
    fn another_solid_pressed_on_top_blocks() {
        let region = rect(0.0, 0.0, 10.0, 0.0, 10.0, true);
        let other = |patch: Patch| Patch { solid: 1, ..patch };
        let bottom = other(rect(0.0, 0.0, 5.0, 0.0, 5.0, false));
        let top = other(rect(5.0, 0.0, 5.0, 0.0, 5.0, true));
        // The bottom is no higher than the region; the top covers a quarter, 5 × 5.
        near(
            under(&region, &[bottom, top], &upright(), 1.0).blocked,
            25.0,
            1e-9,
        );
        let bottom = other(rect(0.0, 0.0, 5.0, 0.0, 5.0, false));
        near(under(&region, &[bottom], &upright(), 1.0).blocked, 0.0, 0.0);
    }
}
