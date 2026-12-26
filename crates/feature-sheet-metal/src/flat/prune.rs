//! A bounding-box sweep that keeps only the pairs of segments that can meet, for
//! [`super::layout::crossings`] and [`super::meet::shared_edge_ways`].
//!
//! The sweep only pre-filters: a caller still asks its own predicate about every pair kept, in
//! the order of the full double loop (`ia` then `ib`), so its result is the full loop's to the
//! bit. A pair is dropped only when the segments' boxes, grown by more than the distance the
//! predicate accepts, do not touch. Segments the box cannot bound safely (a coordinate that is
//! not a number, or past [`HUGE`]) make the sweep give up: the caller runs the full loop.
//!
//! Not upstream (no counterpart). No recursion.

use cad_values::{Seg2, Vec2};

/// Coordinates (mm) whose size the sweep does not trust: past it, rounding of the predicate's
/// own arithmetic may exceed the margin the boxes are grown by, and the full loop runs.
const HUGE: f64 = 1e8;

/// How much of a coordinate's size (relative) the boxes are grown by on top of a caller's
/// distance, for the rounding of the predicate's arithmetic.
const ROUNDING: f64 = 1e-9;

/// An axis-aligned box.
#[derive(Clone, Copy, Debug)]
pub(super) struct Bx {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

impl Bx {
    fn of(points: impl IntoIterator<Item = Vec2>) -> Option<Bx> {
        let mut b = Bx { x0: f64::INFINITY, y0: f64::INFINITY, x1: f64::NEG_INFINITY, y1: f64::NEG_INFINITY };
        for p in points {
            if !(p.x.abs() <= HUGE && p.y.abs() <= HUGE) {
                return None;
            }
            (b.x0, b.y0, b.x1, b.y1) = (b.x0.min(p.x), b.y0.min(p.y), b.x1.max(p.x), b.y1.max(p.y));
        }
        (b.x0 <= b.x1 && b.y0 <= b.y1).then_some(b)
    }

    fn grown(self, by: f64) -> Bx {
        Bx { x0: self.x0 - by, y0: self.y0 - by, x1: self.x1 + by, y1: self.y1 + by }
    }
}

/// A box that holds the whole of segment `s`, or `None` where none is known safe: a line's ends;
/// an arc's circle; a polynomial Bézier's control points; a conic's control points where its
/// weight is above 0 (its curve lies in their hull).
pub(super) fn seg_box(s: &Seg2) -> Option<Bx> {
    match *s {
        Seg2::Line { a, b } => Bx::of([a, b]),
        Seg2::Arc { center, radius, start, sweep } => {
            if !(radius.is_finite() && start.is_finite() && sweep.is_finite()) {
                return None;
            }
            let r = radius.abs();
            Bx::of([center + Vec2::new(r, r), center - Vec2::new(r, r)])
        }
        Seg2::Cubic { p0, p1, p2, p3 } => Bx::of([p0, p1, p2, p3]),
        Seg2::Conic { a, apex, b, w } => {
            if w.is_finite() && w > 0.0 {
                Bx::of([a, apex, b])
            } else {
                None
            }
        }
        Seg2::Bezier { n, p } => Bx::of(p.iter().take(usize::from(n) + 1).copied()),
        Seg2::Rational { n, p, w } => {
            if w.iter().take(usize::from(n) + 1).all(|k| k.is_finite() && *k > 0.0) {
                Bx::of(p.iter().take(usize::from(n) + 1).copied())
            } else {
                None
            }
        }
    }
}

/// Every pair of indices `(ia, ib)`, in the order of the full double loop.
pub(super) fn all_pairs(na: usize, nb: usize) -> Vec<(usize, usize)> {
    (0..na).flat_map(|ia| (0..nb).map(move |ib| (ia, ib))).collect()
}

/// The pairs `(ia, ib)`, in the order of the full double loop, whose boxes, those of `a` grown by
/// `reach` (and by [`ROUNDING`] of the largest coordinate), touch those of `b`: every pair the
/// predicate can accept when it accepts only segments whose boxes lie within `reach` of each
/// other along each axis. `None` where a box is unknown, for the full loop.
pub(super) fn candidates(a: &[Option<Bx>], b: &[Option<Bx>], reach: f64) -> Option<Vec<(usize, usize)>> {
    let mut scale = 1.0_f64;
    let mut side = |boxes: &[Option<Bx>]| -> Option<Vec<(usize, Bx)>> {
        let mut v = Vec::new();
        for (i, x) in boxes.iter().enumerate() {
            let x = (*x)?;
            scale = scale.max(x.x0.abs()).max(x.x1.abs()).max(x.y0.abs()).max(x.y1.abs());
            v.push((i, x));
        }
        Some(v)
    };
    let (sa, sb) = (side(a)?, side(b)?);
    let pad = reach + ROUNDING * scale;
    let mut sa: Vec<(usize, Bx)> = sa.into_iter().map(|(i, x)| (i, x.grown(pad))).collect();
    let mut sb = sb;
    sa.sort_by(|p, q| p.1.x0.total_cmp(&q.1.x0));
    sb.sort_by(|p, q| p.1.x0.total_cmp(&q.1.x0));
    let touch_y = |p: &Bx, q: &Bx| q.y0 <= p.y1 && p.y0 <= q.y1;
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    // Whichever box starts first (an `a` box where they start together) meets the boxes of the
    // other side that start before it ends: each pair once, by the one that starts first.
    while i < sa.len() && j < sb.len() {
        if sa[i].1.x0 <= sb[j].1.x0 {
            let (ia, x) = sa[i];
            for &(ib, y) in &sb[j..] {
                if y.x0 > x.x1 {
                    break;
                }
                if touch_y(&x, &y) {
                    out.push((ia, ib));
                }
            }
            i += 1;
        } else {
            let (ib, y) = sb[j];
            for &(ia, x) in &sa[i..] {
                if x.x0 > y.x1 {
                    break;
                }
                if touch_y(&x, &y) {
                    out.push((ia, ib));
                }
            }
            j += 1;
        }
    }
    out.sort_unstable();
    Some(out)
}

/// Counts of the work the callers do, for tests: the pairs the predicate was asked about, and the
/// calls to `meetings`.
#[cfg(test)]
pub(super) mod count {
    use std::cell::Cell;

    thread_local! {
        static PAIRS: Cell<u64> = const { Cell::new(0) };
        static MEETINGS: Cell<u64> = const { Cell::new(0) };
    }

    pub(crate) fn pair() {
        PAIRS.with(|c| c.set(c.get() + 1));
    }

    pub(crate) fn meeting() {
        MEETINGS.with(|c| c.set(c.get() + 1));
    }

    pub(crate) fn reset() {
        PAIRS.with(|c| c.set(0));
        MEETINGS.with(|c| c.set(0));
    }

    /// `(pairs, meetings)` since the last [`reset`].
    pub(crate) fn get() -> (u64, u64) {
        (PAIRS.with(Cell::get), MEETINGS.with(Cell::get))
    }
}

/// Random segments for the parity tests of the callers: a small grid of coordinates, so that
/// segments overlap, touch and run along one another, with offsets round the tolerances.
#[cfg(test)]
pub(super) mod sample {
    use super::{Seg2, Vec2};
    use cad_values::MAX_BEZIER_CTRL;

    /// A xorshift generator: the same numbers on every run.
    pub(crate) struct Rng(pub u64);

    impl Rng {
        pub(crate) fn step(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        pub(crate) fn below(&mut self, n: usize) -> usize {
            usize::try_from(self.step() % u64::try_from(n.max(1)).unwrap_or(1)).unwrap_or(0)
        }
    }

    /// A coordinate on the half-millimetre grid, one time in two off it by a hair round `1e-7`
    /// and `1e-6` (the tolerances of the callers), under and over.
    pub(crate) fn coord(r: &mut Rng) -> f64 {
        let base = r.below(9) as f64 * 0.5;
        let off = [0.0, 0.0, 0.0, 1e-7, -1e-7, 0.999e-7, 1.001e-7, 1e-6, -1e-6, 0.999e-6, 1.001e-6, 2e-6, 1e-9];
        base + off[r.below(off.len())]
    }

    pub(crate) fn point(r: &mut Rng) -> Vec2 {
        Vec2::new(coord(r), coord(r))
    }

    /// One segment: mostly lines, many along an axis, some of no length, some curves.
    pub(crate) fn seg(r: &mut Rng, curves: bool) -> Seg2 {
        let (a, mut b) = (point(r), point(r));
        match r.below(12) {
            0 => Seg2::Line { a, b: a },
            1 | 2 => {
                b.y = a.y;
                Seg2::Line { a, b }
            }
            3 | 4 => {
                b.x = a.x;
                Seg2::Line { a, b }
            }
            5 if curves => {
                Seg2::Arc { center: a, radius: 0.5 + r.below(3) as f64 * 0.5, start: r.below(8) as f64 * 0.7, sweep: 0.3 + r.below(10) as f64 * 0.6 }
            }
            6 if curves => Seg2::Cubic { p0: a, p1: point(r), p2: point(r), p3: b },
            7 if curves => Seg2::Conic { a, apex: point(r), b, w: 0.5 + r.below(4) as f64 * 0.5 },
            8 if curves => {
                let mut p = [Vec2::ZERO; MAX_BEZIER_CTRL];
                for q in &mut p {
                    *q = point(r);
                }
                Seg2::Bezier { n: 4, p }
            }
            _ => Seg2::Line { a, b },
        }
    }

    /// `n` segments, now and then one a duplicate (or the reverse) of an earlier.
    pub(crate) fn segs(r: &mut Rng, n: usize, curves: bool) -> Vec<Seg2> {
        let mut out: Vec<Seg2> = Vec::new();
        for _ in 0..n {
            let s = match out.get(r.below(out.len().max(1))) {
                Some(&Seg2::Line { a, b }) if r.below(8) == 0 => Seg2::Line { a: b, b: a },
                Some(&s) if r.below(8) == 0 => s,
                _ => seg(r, curves),
            };
            out.push(s);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::sample::{Rng, segs};
    use super::*;

    fn boxes(s: &[Seg2]) -> Vec<Option<Bx>> {
        s.iter().map(seg_box).collect()
    }

    /// The sweep keeps exactly the pairs of the full double loop whose grown boxes touch, in its
    /// order.
    #[test]
    fn the_sweep_keeps_the_pairs_whose_boxes_touch_in_loop_order() {
        let mut r = Rng(0x9E37_79B9_7F4A_7C15);
        for round in 0..400 {
            let (na, nb) = (r.below(25), r.below(25));
            let (a, b) = (segs(&mut r, na, round % 2 == 0), segs(&mut r, nb, round % 3 == 0));
            let (ba, bb) = (boxes(&a), boxes(&b));
            let reach = [2e-6, 2e-7, 0.0][round % 3];
            let got = candidates(&ba, &bb, reach).expect("every box is known");
            let mut want = Vec::new();
            for (ia, x) in ba.iter().enumerate() {
                for (ib, y) in bb.iter().enumerate() {
                    let (x, y) = (x.expect("known").grown(reach), y.expect("known"));
                    if x.x0 <= y.x1 && y.x0 <= x.x1 && x.y0 <= y.y1 && y.y0 <= x.y1 {
                        want.push((ia, ib));
                    }
                }
            }
            // The sweep also grows the boxes by the rounding of the largest coordinate: it keeps at
            // least these.
            for w in &want {
                assert!(got.contains(w), "round {round}: pair {w:?} dropped");
            }
            assert!(got.windows(2).all(|w| w[0] < w[1]), "round {round}: out of order or repeated");
        }
    }

    /// A segment whose box is not known, or a coordinate that is not a number or is huge, makes the
    /// sweep give up.
    #[test]
    fn what_cannot_be_bounded_gives_the_sweep_up() {
        let line = |x: f64, y: f64| Seg2::Line { a: Vec2::ZERO, b: Vec2::new(x, y) };
        for bad in [line(f64::NAN, 1.0), line(f64::INFINITY, 1.0), line(1.0, f64::NEG_INFINITY), line(1e9, 0.0), line(-1e300, 0.0)] {
            assert!(seg_box(&bad).is_none(), "{bad:?}");
            let ok = boxes(&[line(1.0, 1.0)]);
            assert!(candidates(&ok, &boxes(&[bad]), 1e-6).is_none());
            assert!(candidates(&boxes(&[bad]), &ok, 1e-6).is_none());
        }
        let conic = |w: f64| Seg2::Conic { a: Vec2::ZERO, apex: Vec2::new(1.0, 1.0), b: Vec2::new(2.0, 0.0), w };
        assert!(seg_box(&conic(1.0)).is_some());
        for w in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(seg_box(&conic(w)).is_none(), "{w}");
        }
        let arc = |radius: f64| Seg2::Arc { center: Vec2::ZERO, radius, start: 0.0, sweep: 1.0 };
        assert!(seg_box(&arc(1.0)).is_some() && seg_box(&arc(-1.0)).is_some() && seg_box(&arc(f64::NAN)).is_none());
    }

    /// Two segments exactly the reach apart are kept, and two a little more apart are not.
    #[test]
    fn a_pair_exactly_at_the_reach_is_kept() {
        let a = Seg2::Line { a: Vec2::new(0.0, 0.0), b: Vec2::new(1.0, 0.0) };
        let near = Seg2::Line { a: Vec2::new(0.5, 2e-6), b: Vec2::new(0.5, 1.0) };
        let far = Seg2::Line { a: Vec2::new(0.5, 1e-3), b: Vec2::new(0.5, 1.0) };
        assert_eq!(candidates(&boxes(&[a]), &boxes(&[near]), 2e-6), Some(vec![(0, 0)]));
        assert_eq!(candidates(&boxes(&[a]), &boxes(&[far]), 2e-6), Some(Vec::new()));
    }
}
