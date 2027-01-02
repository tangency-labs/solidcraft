//! A box in the plane, the 2D [`crate::Aabb3`].

use serde::{Deserialize, Serialize};

use crate::prelude::*;
use cad_values::Vec2;

/// Axis-aligned box in the plane; [`Aabb2::EMPTY`] (low +∞, high −∞) holds nothing.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Aabb2 {
    /// The least corner.
    pub min: Vec2,
    /// The greatest corner.
    pub max: Vec2,
}

impl Default for Aabb2 {
    fn default() -> Self {
        Aabb2::EMPTY
    }
}

impl Aabb2 {
    /// The box that holds nothing.
    pub const EMPTY: Aabb2 = Aabb2 {
        min: Vec2::new(f64::INFINITY, f64::INFINITY),
        max: Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
    };
    /// Whether it holds nothing.
    pub fn is_empty(&self) -> bool {
        !(self.min.x <= self.max.x && self.min.y <= self.max.y)
    }
    /// Grow to hold `p`; a point that is not finite is skipped.
    pub fn add(&mut self, p: Vec2) {
        if p.is_finite() {
            self.min = Vec2::new(self.min.x.min(p.x), self.min.y.min(p.y));
            self.max = Vec2::new(self.max.x.max(p.x), self.max.y.max(p.y));
        }
    }
    /// The box that holds both.
    #[must_use]
    pub fn union(&self, o: &Aabb2) -> Aabb2 {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Aabb2 {
            min: Vec2::new(self.min.x.min(o.min.x), self.min.y.min(o.min.y)),
            max: Vec2::new(self.max.x.max(o.max.x), self.max.y.max(o.max.y)),
        }
    }
    /// Its middle; the origin for an empty box.
    pub fn center(&self) -> Vec2 {
        if self.is_empty() {
            Vec2::ZERO
        } else {
            (self.min + self.max) * 0.5
        }
    }
    /// Its sides, nothing for an empty box.
    pub fn size(&self) -> Vec2 {
        if self.is_empty() {
            Vec2::ZERO
        } else {
            self.max - self.min
        }
    }
    /// The length of its diagonal.
    pub fn diagonal(&self) -> f64 {
        self.size().len()
    }
    /// The box grown by `by` on every side; an empty box stays empty.
    #[must_use]
    pub fn inflated(&self, by: f64) -> Aabb2 {
        if self.is_empty() {
            return *self;
        }
        let d = Vec2::new(by, by);
        Aabb2 {
            min: self.min - d,
            max: self.max + d,
        }
    }
    /// The box with `low.x` taken off at its left, `low.y` at its bottom, `high.x` at its right and
    /// `high.y` at its top. A direction the two insets use up, if only by a rounding, has no length
    /// and lies midway between where they end, so the result is never inside out; an empty box
    /// stays empty.
    #[must_use]
    pub fn inset(&self, low: Vec2, high: Vec2) -> Aabb2 {
        if self.is_empty() {
            return *self;
        }
        let side = |from: f64, to: f64| {
            if from <= to {
                (from, to)
            } else {
                let middle = (from + to) * 0.5;
                (middle, middle)
            }
        };
        let (left, right) = side(self.min.x + low.x, self.max.x - high.x);
        let (bottom, top) = side(self.min.y + low.y, self.max.y - high.y);
        Aabb2 {
            min: Vec2::new(left, bottom),
            max: Vec2::new(right, top),
        }
    }
    /// The box reflected across the x-axis (`y -> -y`); an empty box stays empty.
    #[must_use]
    pub fn flip_y(&self) -> Aabb2 {
        if self.is_empty() {
            return *self;
        }
        Aabb2 {
            min: Vec2::new(self.min.x, -self.max.y),
            max: Vec2::new(self.max.x, -self.min.y),
        }
    }
    /// Whether two non-empty boxes (each end within `tol`) are strictly separated by at least
    /// `min_land + 3 * tol` along either axis, guaranteeing disjointness and Euclidean distance
    /// above `min_land`.
    #[must_use]
    pub fn separated_by(&self, o: &Aabb2, min_land: f64, tol: f64) -> bool {
        if self.is_empty() || o.is_empty() {
            return false;
        }
        let threshold = min_land + 3.0 * tol;
        let dx = (self.min.x - o.max.x).max(o.min.x - self.max.x);
        let dy = (self.min.y - o.max.y).max(o.min.y - self.max.y);
        dx >= threshold || dy >= threshold
    }
    /// Whether `p` lies in the box, its sides included (never in an empty box, never for NaN).
    pub fn contains(&self, p: Vec2) -> bool {
        p.x >= self.min.x && p.y >= self.min.y && p.x <= self.max.x && p.y <= self.max.y
    }
    /// The box both hold: empty when they do not meet.
    #[must_use]
    pub fn intersection(&self, o: &Aabb2) -> Aabb2 {
        Aabb2 {
            min: Vec2::new(self.min.x.max(o.min.x), self.min.y.max(o.min.y)),
            max: Vec2::new(self.max.x.min(o.max.x), self.max.y.min(o.max.y)),
        }
    }
    /// Whether the two boxes share a point (never when either is empty).
    pub fn meets(&self, o: &Aabb2) -> bool {
        self.min.x <= o.max.x
            && o.min.x <= self.max.x
            && self.min.y <= o.max.y
            && o.min.y <= self.max.y
    }
    /// Whether the two boxes share some area, not only an edge or a corner (never when either is
    /// empty).
    pub fn overlaps(&self, o: &Aabb2) -> bool {
        self.min.x < o.max.x && o.min.x < self.max.x && self.min.y < o.max.y && o.min.y < self.max.y
    }
    /// How far `p` is from the box: 0 on or in it; +∞ for an empty box or a point that is not
    /// finite.
    pub fn distance_to(&self, p: Vec2) -> f64 {
        if self.is_empty() || !p.is_finite() {
            return f64::INFINITY;
        }
        let dx = (self.min.x - p.x).max(p.x - self.max.x).max(0.0);
        let dy = (self.min.y - p.y).max(p.y - self.max.y).max(0.0);
        Vec2::new(dx, dy).len()
    }

    /// The square of [`Aabb2::distance_to`], without its root.
    pub fn distance2_to(&self, p: Vec2) -> f64 {
        if self.is_empty() || !p.is_finite() {
            return f64::INFINITY;
        }
        let dx = (self.min.x - p.x).max(p.x - self.max.x).max(0.0);
        let dy = (self.min.y - p.y).max(p.y - self.max.y).max(0.0);
        dx * dx + dy * dy
    }

    /// The box of `size` centred on `centre`, shrunk evenly (never grown) until it fits inside
    /// `limit`, as a picture is placed on a sheet. `None` unless `centre` is finite and `size`,
    /// `limit` and the box are finite and above zero on both axes.
    pub fn centred_within(centre: Vec2, size: Vec2, limit: Vec2) -> Option<Aabb2> {
        let positive = |v: Vec2| v.is_finite() && v.x > 0.0 && v.y > 0.0;
        if !centre.is_finite() || !positive(size) || !positive(limit) {
            return None;
        }
        let fit = (limit.x / size.x).min(limit.y / size.y).min(1.0);
        let half = size * (fit * 0.5);
        positive(half).then(|| Aabb2 {
            min: centre - half,
            max: centre + half,
        })
    }
    /// The box of `size` hung from `p` by its corner toward `inside`'s nearest corner, so it grows
    /// toward `inside`'s middle. With no `inside` it hangs by its top left.
    pub fn hung(p: Vec2, size: Vec2, inside: Option<Aabb2>) -> Aabb2 {
        let middle = inside.map(|b| (b.min + b.max) * 0.5);
        let left = match middle {
            Some(m) if p.x > m.x => p.x - size.x,
            _ => p.x,
        };
        let top = match middle {
            Some(m) if p.y < m.y => p.y + size.y,
            _ => p.y,
        };
        Aabb2 {
            min: Vec2::new(left, top - size.y),
            max: Vec2::new(left + size.x, top),
        }
    }
    /// The box reaching `half` each way from its middle, set past `tip` along the unit direction
    /// `way`: its middle is `gap` and then, on each axis, `half`'s share of `way` further on, so a
    /// way along an axis leaves exactly `gap` between `tip` and the box.
    pub fn past_tip(tip: Vec2, way: Vec2, gap: f64, half: Vec2) -> Aabb2 {
        let middle = crate::vec_geom::label_beyond(tip + way * gap, way, half);
        Aabb2 {
            min: middle - half,
            max: middle + half,
        }
    }
    /// Where `p` sits in the box: (0, 0) at `min`, (1, 1) at `max`, each side taken as at least
    /// 1e-9 long so a flat box still divides.
    pub fn relative(&self, p: Vec2) -> Vec2 {
        Vec2::new(
            (p.x - self.min.x) / (self.max.x - self.min.x).max(1e-9),
            (p.y - self.min.y) / (self.max.y - self.min.y).max(1e-9),
        )
    }
}

/// Where boxes stand when stacked along a slanted line through the origin: how far each is
/// shifted, so that the origin it is drawn about lies on the line, the first box where it is and
/// each next one `gap` clear of the one before it in y. The line leaves the origin the way `away`
/// points, upwards where that is level, and never flatter than 45 degrees, which would carry the
/// boxes far to the side. An empty box takes no room.
pub fn stacked(boxes: &[Aabb2], away: Vec2, gap: f64) -> Vec<Vec2> {
    let up = away.y >= 0.0;
    let lean = if away.x.abs() < away.y.abs() {
        away.x / away.y.abs()
    } else {
        1.0_f64.copysign(away.x)
    };
    let mut before: Option<(Aabb2, f64)> = None;
    let mut places = Vec::with_capacity(boxes.len());
    for b in boxes {
        let y = match before {
            None => 0.0,
            Some((_, y)) if b.is_empty() => y,
            Some((last, y)) if up => y + last.max.y - b.min.y + gap,
            Some((last, y)) => y + last.min.y - b.max.y - gap,
        };
        if !b.is_empty() {
            before = Some((*b, y));
        }
        places.push(Vec2::new(lean * y.abs(), y));
    }
    places
}

/// The box around the finite points (non-finite ones are skipped, as [`Aabb2::add`] does).
impl FromIterator<Vec2> for Aabb2 {
    fn from_iter<I: IntoIterator<Item = Vec2>>(points: I) -> Aabb2 {
        let mut b = Aabb2::EMPTY;
        b.extend(points);
        b
    }
}

impl Extend<Vec2> for Aabb2 {
    fn extend<I: IntoIterator<Item = Vec2>>(&mut self, points: I) {
        for p in points {
            self.add(p);
        }
    }
}

/// The lines a box's edges snap to: the x and y of every target box's sides (a drawing border's
/// inside, a title block, the other tables), gathered once, at a drag's start, so each step of the
/// drag is a few comparisons ([`EdgeSnap::snap`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EdgeSnap {
    xs: Vec<f64>,
    ys: Vec<f64>,
}

impl EdgeSnap {
    /// The sides of `targets`, each line once (a line two boxes share, such as a title block's in a
    /// border's corner, is measured once per step); an empty box, or one that isn't finite, gives none.
    #[must_use]
    pub fn new(targets: impl IntoIterator<Item = Aabb2>) -> EdgeSnap {
        let mut snap = EdgeSnap::default();
        for b in targets {
            if !b.is_empty() && b.min.is_finite() && b.max.is_finite() {
                snap.xs.extend([b.min.x, b.max.x]);
                snap.ys.extend([b.min.y, b.max.y]);
            }
        }
        for lines in [&mut snap.xs, &mut snap.ys] {
            lines.sort_by(f64::total_cmp);
            lines.dedup();
        }
        snap
    }

    /// The way to move `moving` when the pointer has gone `by`: on each axis, the side of the moved box
    /// nearest a target line goes onto that line, when it is within `reach`; an axis with none in
    /// reach keeps the pointer's way. Nothing snaps for an empty box, a box or way that isn't
    /// finite, or a `reach` that is negative or not a number.
    #[must_use]
    pub fn snap(&self, moving: Aabb2, by: Vec2, reach: f64) -> Snapped {
        let free = Snapped {
            by,
            lines: [None, None],
            compared: 0,
        };
        // Written so a NaN reach fails: only a sound reach snaps.
        if moving.is_empty()
            || !(moving.min.is_finite() && moving.max.is_finite() && by.is_finite() && reach >= 0.0)
        {
            return free;
        }
        // On one axis: the line nearest either moved side, within reach, and how far past the
        // pointer's way that side has to go to lie on it. Each distance measured is counted: the step's
        // work, two per distinct line (both moved sides), so at most eight per target box, whatever the drag.
        let mut compared = 0;
        let mut axis = |lines: &[f64], low: f64, high: f64| {
            lines
                .iter()
                .flat_map(|&line| [(line, line - low), (line, line - high)])
                .inspect(|_| compared += 1)
                .filter(|(_, d)| d.abs() <= reach)
                .min_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
        };
        let x = axis(&self.xs, moving.min.x + by.x, moving.max.x + by.x);
        let y = axis(&self.ys, moving.min.y + by.y, moving.max.y + by.y);
        Snapped {
            by: Vec2::new(by.x + x.map_or(0.0, |s| s.1), by.y + y.map_or(0.0, |s| s.1)),
            lines: [x.map(|s| s.0), y.map(|s| s.0)],
            compared,
        }
    }
}

/// A box's way after [`EdgeSnap::snap`]: `by`, and the target line each axis lies on (`[x, y]`),
/// `None` on an axis that stayed free. Both snapped: the box sits in a corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snapped {
    /// The way to move the box: the pointer's way, plus what puts its sides on the lines.
    pub by: Vec2,
    /// The target line its side lies on, across x then y.
    pub lines: [Option<f64>; 2],
    /// How many line distances the step measured: its work, two per target line (one per moved
    /// side), so at most eight per target box (0 when nothing could snap).
    pub compared: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(min: [f64; 2], max: [f64; 2]) -> Aabb2 {
        Aabb2 {
            min: Vec2::new(min[0], min[1]),
            max: Vec2::new(max[0], max[1]),
        }
    }

    /// A box hangs from the point by its corner toward the nearest corner of the space, and by its
    /// top left with no space or from the space's very middle.
    #[test]
    fn a_box_hangs_into_the_space_from_any_quarter_of_it() {
        let space = Some(boxed([10.0, 10.0], [410.0, 290.0]));
        let size = Vec2::new(60.0, 20.0);
        for (p, inside, min) in [
            ([20.0, 280.0], space, [20.0, 260.0]),
            ([400.0, 280.0], space, [340.0, 260.0]),
            ([20.0, 20.0], space, [20.0, 20.0]),
            ([400.0, 20.0], space, [340.0, 20.0]),
            ([210.0, 150.0], space, [210.0, 130.0]),
            ([400.0, 20.0], None, [400.0, 0.0]),
        ] {
            let got = Aabb2::hung(Vec2::new(p[0], p[1]), size, inside);
            let want = boxed(min, [min[0] + size.x, min[1] + size.y]);
            assert_eq!(got, want, "from {p:?}");
        }
    }

    /// Fuzz (#32741): a box past a tip keeps its size and, along an axis, exactly the gap from the
    /// tip; along a slanted way each axis has its own share of the half size.
    #[test]
    fn a_box_past_a_tip_keeps_the_gap() {
        let slanted = Aabb2::past_tip(
            Vec2::new(100.0, 50.0),
            Vec2::new(0.6, 0.8),
            1.0,
            Vec2::new(10.0, 5.0),
        );
        let want = boxed([96.6, 49.8], [116.6, 59.8]);
        assert!((slanted.min - want.min).len() <= 1e-9, "{slanted:?}");
        assert!((slanted.max - want.max).len() <= 1e-9, "{slanted:?}");
        let mut rng = crate::test_rng::Rng::new(0x3274_1004);
        for case in 0..4000 {
            let (tip, gap) = (rng.point(1e3), rng.range(0.0, 20.0));
            let half = Vec2::new(rng.range(0.1, 50.0), rng.range(0.1, 50.0));
            let ways = [
                Vec2::new(1.0, 0.0),
                Vec2::new(-1.0, 0.0),
                Vec2::new(0.0, 1.0),
                Vec2::new(0.0, -1.0),
            ];
            for way in ways {
                let got = Aabb2::past_tip(tip, way, gap, half);
                assert!(
                    (got.distance_to(tip) - gap).abs() <= 1e-9,
                    "case {case} {way:?}: {got:?}"
                );
                assert!((got.size() - half * 2.0).len() <= 1e-9, "case {case}: size");
            }
        }
    }

    /// A table near a border's inside corner moves into the corner: its left side onto the border's
    /// left, its top onto the border's top. Farther than the reach on an axis, that axis keeps the
    /// pointer's way.
    #[test]
    fn a_box_snaps_its_nearest_sides_onto_the_target_lines() {
        let border = boxed([10.0, 10.0], [400.0, 287.0]);
        let snap = EdgeSnap::new([border]);
        let table = boxed([12.0, 250.0], [100.0, 285.5]);
        let corner = snap.snap(table, Vec2::ZERO, 3.0);
        assert_eq!(corner.by, Vec2::new(-2.0, 1.5), "into the top-left corner");
        assert_eq!(
            corner.lines,
            [Some(10.0), Some(287.0)],
            "on the border's left and top"
        );
        assert_eq!(
            corner.compared, 8,
            "eight distances per target box, snapped or not"
        );
        assert_eq!(
            snap.snap(table, Vec2::new(90.0, -70.0), 3.0).compared,
            8,
            "the same work anywhere"
        );
        assert_eq!(
            EdgeSnap::new([border, border])
                .snap(table, Vec2::ZERO, 3.0)
                .compared,
            8,
            "a line two boxes share is measured once"
        );
        let free = snap.snap(table, Vec2::ZERO, 1.0);
        assert_eq!(
            (free.by, free.lines),
            (Vec2::ZERO, [None, None]),
            "both sides beyond the reach"
        );
        // A drag: the pointer's way first, then the snap from where that leaves the box.
        let dragged = snap.snap(table, Vec2::new(-40.0, 3.0), 3.0);
        assert_eq!(
            dragged.by,
            Vec2::new(-40.0, 1.5),
            "x free 30 mm off the left, y back onto the top"
        );
        assert_eq!(dragged.lines, [None, Some(287.0)]);
        let middle = boxed([150.0, 100.0], [250.0, 140.0]);
        assert_eq!(
            snap.snap(middle, Vec2::ZERO, 3.0).lines,
            [None, None],
            "nowhere near a line"
        );
        // Two lines in reach on one axis: the nearer wins.
        let two = EdgeSnap::new([border, boxed([103.0, 0.0], [200.0, 5.0])]);
        assert_eq!(
            two.snap(table, Vec2::ZERO, 3.0).lines[0],
            Some(10.0),
            "the border's left 2 mm off beats the other's left 3 mm off"
        );
        let near_other = boxed([12.0, 250.0], [102.0, 285.5]);
        let right = two.snap(near_other, Vec2::ZERO, 3.0);
        assert_eq!(
            (right.by.x, right.lines[0]),
            (1.0, Some(103.0)),
            "its right side 1 mm short of the other's left"
        );
    }

    /// Hostile and empty input snaps nothing, keeps the pointer's way and never panics.
    #[test]
    fn a_snap_with_no_sound_input_keeps_the_pointers_way() {
        let border = boxed([0.0, 0.0], [100.0, 100.0]);
        let table = boxed([1.0, 1.0], [20.0, 10.0]);
        let by = Vec2::new(0.5, -0.25);
        let free = Snapped {
            by,
            lines: [None, None],
            compared: 0,
        };
        assert_eq!(EdgeSnap::new([]).snap(table, by, 5.0), free, "no targets");
        assert_eq!(
            EdgeSnap::new([Aabb2::EMPTY]).snap(table, by, 5.0),
            free,
            "an empty target"
        );
        assert_eq!(
            EdgeSnap::new([boxed([f64::NAN, 0.0], [1.0, 1.0])]).snap(table, by, 5.0),
            free,
            "a target that isn't finite"
        );
        let snap = EdgeSnap::new([border]);
        assert_eq!(snap.snap(Aabb2::EMPTY, by, 5.0), free, "an empty box");
        assert_eq!(
            snap.snap(boxed([f64::INFINITY, 1.0], [2.0, 2.0]), by, 5.0),
            free,
            "a box that isn't finite"
        );
        let nan = snap.snap(table, Vec2::new(f64::NAN, 0.0), 5.0);
        assert_eq!(nan.lines, [None, None], "a way that isn't finite");
        for reach in [-1.0, f64::NAN] {
            assert_eq!(snap.snap(table, by, reach), free, "reach {reach}");
        }
        assert_eq!(
            snap.snap(table, Vec2::ZERO, 0.0).lines,
            [None, None],
            "a zero reach snaps only what already touches"
        );
        let touching = snap.snap(boxed([0.0, 0.0], [20.0, 10.0]), Vec2::ZERO, 0.0);
        assert_eq!(
            (touching.by, touching.lines),
            (Vec2::ZERO, [Some(0.0), Some(0.0)]),
            "already in the corner"
        );
    }
    /// A point's distance from a box: 0 inside and on the sides, straight across beside a side,
    /// to the corner off a corner; +∞ from an empty box or for a point that is not finite.
    #[test]
    fn a_points_distance_from_a_box_is_to_its_nearest_point() {
        let b = Aabb2 {
            min: Vec2::new(0.0, 0.0),
            max: Vec2::new(4.0, 2.0),
        };
        assert_eq!(b.distance_to(Vec2::new(1.0, 1.0)), 0.0, "inside");
        assert_eq!(b.distance_to(Vec2::new(4.0, 2.0)), 0.0, "on a corner");
        assert_eq!(b.distance_to(Vec2::new(6.0, 1.0)), 2.0, "beside a side");
        assert_eq!(
            b.distance_to(Vec2::new(-1.0, 1.0)),
            1.0,
            "beside the other side"
        );
        assert_eq!(b.distance_to(Vec2::new(7.0, 6.0)), 5.0, "off a corner");
        assert_eq!(Aabb2::EMPTY.distance_to(Vec2::ZERO), f64::INFINITY);
        let inverted = Aabb2 {
            min: Vec2::new(1.0, 0.0),
            max: Vec2::new(0.0, 1.0),
        };
        assert_eq!(
            inverted.distance_to(Vec2::new(0.5, 0.5)),
            f64::INFINITY,
            "a box with its corners crossed holds nothing"
        );
        assert_eq!(b.distance_to(Vec2::new(f64::NAN, 0.0)), f64::INFINITY);
        assert_eq!(b.distance_to(Vec2::new(f64::INFINITY, 0.0)), f64::INFINITY);
    }

    /// Boxes from 1 below their line to 2 above it, 0.5 apart: 2 + 1 + 0.5 = 3.5 from one to the
    /// next, up or down, on a line no flatter than 45 degrees.
    #[test]
    fn stacked_boxes_stand_clear_of_each_other_along_a_slanted_line() {
        let b = Aabb2 {
            min: Vec2::new(0.0, -1.0),
            max: Vec2::new(5.0, 2.0),
        };
        for (away, second, third) in [
            ([1.0, 2.0], [1.75, 3.5], [3.5, 7.0]),
            ([-9.0, 1.0], [-3.5, 3.5], [-7.0, 7.0]),
            ([0.0, -1.0], [0.0, -3.5], [0.0, -7.0]),
            ([0.0, 0.0], [3.5, 3.5], [7.0, 7.0]),
        ] {
            let got = stacked(&[b, b, b], away.into(), 0.5);
            assert_eq!(
                got,
                [Vec2::ZERO, second.into(), third.into()],
                "away {away:?}"
            );
        }
        let got = stacked(&[b, Aabb2::EMPTY, b], Vec2::new(0.0, 1.0), 0.5);
        assert_eq!(got, [Vec2::ZERO, Vec2::ZERO, Vec2::new(0.0, 3.5)]);
    }

    #[test]
    fn a_box_from_points_holds_them_and_grows() {
        let b: Aabb2 = [
            Vec2::new(1.0, 2.0),
            Vec2::new(-1.0, 0.0),
            Vec2::new(f64::INFINITY, 0.0),
        ]
        .into_iter()
        .collect();
        assert_eq!(
            (b.min, b.max),
            (Vec2::new(-1.0, 0.0), Vec2::new(1.0, 2.0)),
            "the infinite point is skipped"
        );
        assert!(
            b.contains(Vec2::new(0.0, 1.0))
                && !b.contains(Vec2::new(0.0, 3.0))
                && !b.contains(Vec2::new(f64::NAN, 1.0))
        );
        assert!(b.inflated(1.0).contains(Vec2::new(0.0, 3.0)));
        assert!(Aabb2::EMPTY.inflated(1e9).is_empty() && !Aabb2::EMPTY.contains(Vec2::ZERO));
        let far = Aabb2 {
            min: Vec2::new(2.0, 0.0),
            max: Vec2::new(3.0, 1.0),
        };
        assert!(!b.meets(&far) && b.inflated(1.0).meets(&far) && !b.meets(&Aabb2::EMPTY));
        let beside = Aabb2 {
            min: Vec2::new(1.0, 0.0),
            max: Vec2::new(2.0, 2.0),
        };
        assert!(
            b.meets(&beside) && !b.overlaps(&beside),
            "an edge shared is no overlap"
        );
        assert!(
            b.inflated(0.5).overlaps(&beside)
                && !b.overlaps(&Aabb2::EMPTY)
                && !Aabb2::EMPTY.overlaps(&b)
        );
        assert_eq!(b.union(&far).max, Vec2::new(3.0, 2.0));
        assert_eq!(b.relative(Vec2::new(0.0, 1.0)), Vec2::new(0.5, 0.5));
    }

    /// Each side has its own inset, and a direction they use up ends as a line midway between
    /// them, also when only a rounding would turn it inside out.
    #[test]
    fn an_inset_box_is_never_inside_out() {
        let b = Aabb2 {
            min: Vec2::new(0.0, 10.0),
            max: Vec2::new(8.0, 14.0),
        };
        let inset = b.inset(Vec2::new(3.0, 0.5), Vec2::new(1.0, 2.0));
        assert_eq!(
            (inset.min, inset.max),
            (Vec2::new(3.0, 10.5), Vec2::new(7.0, 12.0))
        );
        let one = Vec2::new(1.0, 1.0);
        assert_eq!(b.inset(one, one), b.inflated(-1.0));
        let used_up = b.inset(Vec2::new(7.0, 1.0), Vec2::new(5.0, 1.0));
        assert_eq!(
            (used_up.min, used_up.max),
            (Vec2::new(5.0, 11.0), Vec2::new(5.0, 13.0))
        );
        let tenth = Vec2::new(0.1, 0.1);
        for tenths in 0..1000 {
            let low = f64::from(tenths) * 0.1;
            let narrow = Aabb2 {
                min: Vec2::new(low, 0.0),
                max: Vec2::new(low + 0.2, 1.0),
            };
            let inset = narrow.inset(tenth, tenth);
            assert!(
                !inset.is_empty() && narrow.contains(inset.center()),
                "{low}"
            );
        }
        assert!(Aabb2::EMPTY.inset(one, one).is_empty());
    }

    #[test]
    fn a_centred_box_shrinks_evenly_to_fit_and_never_grows() {
        let at = Vec2::new(10.0, 20.0);
        let small = Aabb2::centred_within(at, Vec2::new(4.0, 2.0), Vec2::new(100.0, 100.0));
        assert_eq!(
            small.map(|b| (b.min, b.max)),
            Some((Vec2::new(8.0, 19.0), Vec2::new(12.0, 21.0))),
            "a box that fits keeps its size"
        );
        let wide = Aabb2::centred_within(at, Vec2::new(400.0, 100.0), Vec2::new(200.0, 200.0));
        assert_eq!(
            wide.map(|b| (b.min, b.max)),
            Some((Vec2::new(-90.0, -5.0), Vec2::new(110.0, 45.0))),
            "the tighter side sets one scale for both"
        );
        for (size, limit) in [
            (Vec2::ZERO, Vec2::new(1.0, 1.0)),
            (Vec2::new(-1.0, 1.0), Vec2::new(1.0, 1.0)),
            (Vec2::new(1.0, 1.0), Vec2::new(0.0, 1.0)),
            (Vec2::new(f64::NAN, 1.0), Vec2::new(1.0, 1.0)),
            (Vec2::new(1.0, 1.0), Vec2::new(f64::INFINITY, 1.0)),
            (Vec2::new(f64::MAX, 1.0), Vec2::new(f64::MIN_POSITIVE, 1.0)),
        ] {
            assert_eq!(
                Aabb2::centred_within(at, size, limit),
                None,
                "{size:?} in {limit:?}"
            );
        }
        assert_eq!(
            Aabb2::centred_within(
                Vec2::new(f64::NAN, 0.0),
                Vec2::new(1.0, 1.0),
                Vec2::new(1.0, 1.0)
            ),
            None
        );
    }

    /// Fuzz (#32741): a box dragged among target boxes from tiny to huge moves at most `reach` past
    /// the pointer's way on each axis, and an axis that snapped has one of the box's sides on that
    /// line; a reach that is negative or not a number, or a way that isn't, snaps nothing.
    #[test]
    fn a_dragged_box_snaps_within_reach_onto_a_line_or_not_at_all() {
        let mut rng = crate::test_rng::Rng::new(0x3274_1005);
        for case in 0..4000 {
            let spread = rng.wide();
            let corner = |rng: &mut crate::test_rng::Rng| {
                let (a, b) = (rng.point(spread), rng.point(spread));
                boxed([a.x.min(b.x), a.y.min(b.y)], [a.x.max(b.x), a.y.max(b.y)])
            };
            let targets: Vec<Aabb2> = (0..rng.pick(6)).map(|_| corner(&mut rng)).collect();
            let snap = EdgeSnap::new(targets.iter().copied());
            let moving = corner(&mut rng);
            let (by, reach) = (rng.point(spread), rng.range(0.0, spread));
            let got = snap.snap(moving, by, reach);
            let tol = 1e-9 * (1.0 + spread + by.len());
            assert!(
                (got.by.x - by.x).abs() <= reach + tol,
                "case {case}: x past reach"
            );
            assert!(
                (got.by.y - by.y).abs() <= reach + tol,
                "case {case}: y past reach"
            );
            if let Some(x) = got.lines[0] {
                let (low, high) = (moving.min.x + got.by.x, moving.max.x + got.by.x);
                assert!(
                    (low - x).abs().min((high - x).abs()) <= tol,
                    "case {case}: a side on x = {x}"
                );
                assert!(
                    targets.iter().any(|t| t.min.x == x || t.max.x == x),
                    "case {case}: x is a target's side"
                );
            } else {
                assert_eq!(got.by.x, by.x, "case {case}: x free");
            }
            if let Some(y) = got.lines[1] {
                let (low, high) = (moving.min.y + got.by.y, moving.max.y + got.by.y);
                assert!(
                    (low - y).abs().min((high - y).abs()) <= tol,
                    "case {case}: a side on y = {y}"
                );
                assert!(
                    targets.iter().any(|t| t.min.y == y || t.max.y == y),
                    "case {case}: y is a target's side"
                );
            } else {
                assert_eq!(got.by.y, by.y, "case {case}: y free");
            }
            for unsound in [-1.0, f64::NAN] {
                let free = snap.snap(moving, by, unsound);
                assert_eq!(
                    (free.by, free.lines),
                    (by, [None, None]),
                    "case {case}: reach {unsound}"
                );
            }
            let lost = snap.snap(moving, Vec2::new(f64::NAN, 0.0), reach);
            assert_eq!(
                lost.lines,
                [None, None],
                "case {case}: a way that isn't a number"
            );
        }
    }

    #[test]
    fn flip_y_and_separated_by() {
        let a = Aabb2 {
            min: Vec2::new(1.0, 2.0),
            max: Vec2::new(3.0, 5.0),
        };
        assert_eq!(
            a.flip_y(),
            Aabb2 {
                min: Vec2::new(1.0, -5.0),
                max: Vec2::new(3.0, -2.0),
            }
        );
        assert!(Aabb2::EMPTY.flip_y().is_empty());

        let far = Aabb2 {
            min: Vec2::new(6.0, 2.0),
            max: Vec2::new(8.0, 5.0),
        };
        assert!(a.separated_by(&far, 2.0, 0.1));
        assert!(!a.separated_by(&far, 3.0, 0.1));
        assert!(!a.separated_by(&Aabb2::EMPTY, 1.0, 0.1));
    }
}
