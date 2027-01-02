//! Pixel coverage of a triangle, for a picture painted on the CPU as a GPU paints it: which pixel
//! centres a triangle covers, and each corner's weight there. [`cover_triangle`] paints a whole
//! triangle at once in `f32`; [`TriangleSamples`] stops at every sample, in `f64`, with its depth.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom;

/// The pixels of a `width` × `height` grid whose centres lie in the triangle `corners`, as a GPU
/// covers them. Pixels are one unit square, the top-left one's centre at (0.5, 0.5), y pointing
/// down. A centre on an edge counts only for a top or left edge, so two triangles that share an
/// edge cover each pixel on it once.
///
/// Calls `cover(x, y, weights, area)` for each pixel covered. `weights` are the corners' weights in
/// `corners`' order: each is twice the area of the part of the triangle facing that corner from the
/// centre. They sum to `area`, twice the triangle's area, so `weights[i] / area` is corner `i`'s
/// share. Each row is walked between the edges, not across the whole box, so a long thin diagonal
/// costs about its length. Answers how many centres it tested. A triangle with no area, or a
/// corner that isn't finite, covers nothing.
pub fn cover_triangle(
    corners: [[f32; 2]; 3],
    width: usize,
    height: usize,
    mut cover: impl FnMut(usize, usize, [f32; 3], f32),
) -> usize {
    // Positive inside a triangle whose corners run so the area is positive.
    let edge = |p0: [f32; 2], p1: [f32; 2], p: [f32; 2]| {
        (p1[0] - p0[0]) * (p[1] - p0[1]) - (p1[1] - p0[1]) * (p[0] - p0[0])
    };
    // A centre on the edge from p0 to p1 counts when the triangle lies below it (a top edge) or to
    // its right (a left edge).
    let counts = |w: f32, p0: [f32; 2], p1: [f32; 2]| {
        w > 0.0 || (w == 0.0 && (p1[1] < p0[1] || (p1[1] == p0[1] && p1[0] > p0[0])))
    };
    let [a, mut b, mut c] = corners;
    let mut area = edge(a, b, c);
    if !area.is_finite() || area == 0.0 || width == 0 || height == 0 {
        return 0;
    }
    // Wound the other way: walk it with two corners swapped, and swap their weights back.
    let flipped = area < 0.0;
    if flipped {
        std::mem::swap(&mut b, &mut c);
        area = -area;
    }
    // The pixels whose centres lie in the triangle's box.
    let range = |lo: f32, hi: f32, n: usize| {
        (
            (lo - 0.5).ceil().max(0.0) as usize,
            ((hi - 0.5).floor() + 1.0).clamp(0.0, n as f32) as usize,
        )
    };
    let (x0, x1) = range(a[0].min(b[0]).min(c[0]), a[0].max(b[0]).max(c[0]), width);
    let (y0, y1) = range(a[1].min(b[1]).min(c[1]), a[1].max(b[1]).max(c[1]), height);
    let mut tested = 0usize;
    for y in y0..y1 {
        let cy = y as f32 + 0.5;
        // Where this row's centres can lie inside each edge: w(x) = k + d x, kept where it is not
        // negative, a pixel wider each way for rounding. The exact test below decides.
        let (mut lo, mut hi) = (f32::NEG_INFINITY, f32::INFINITY);
        for (p0, p1) in [(b, c), (c, a), (a, b)] {
            let d = -(p1[1] - p0[1]);
            let k = (p1[0] - p0[0]) * (cy - p0[1]) + (p1[1] - p0[1]) * p0[0];
            if d > 0.0 {
                lo = lo.max(-k / d);
            } else if d < 0.0 {
                hi = hi.min(-k / d);
            } else if k < 0.0 {
                hi = f32::NEG_INFINITY;
            }
        }
        if lo > hi {
            continue;
        }
        let first = ((lo - 0.5).floor() - 1.0).max(x0 as f32) as usize;
        let last = ((hi - 0.5).ceil() + 2.0).clamp(0.0, x1 as f32) as usize;
        for x in first..last {
            tested += 1;
            let p = [x as f32 + 0.5, cy];
            let (wa, wb, wc) = (edge(b, c, p), edge(c, a, p), edge(a, b, p));
            if counts(wa, b, c) && counts(wb, c, a) && counts(wc, a, b) {
                cover(
                    x,
                    y,
                    if flipped { [wa, wc, wb] } else { [wa, wb, wc] },
                    area,
                );
            }
        }
    }
    tested
}

/// The weights of sample `(x, y)` in a triangle, if the sample is the triangle's: `corners` are
/// `[x, y, depth]` in samples and `area` twice its signed area. The sample's position comes from its
/// index on the whole grid, so it is the same number in every tile of a picture and tiles side by
/// side give the whole picture exactly. Two triangles that share an edge never both have a sample on
/// it. The weights sum to 1, whichever way round the corners run.
#[inline]
#[must_use]
pub fn sample_weights(
    [a, b, c]: &[[f64; 3]; 3],
    area: f64,
    x: usize,
    y: usize,
) -> Option<[f64; 3]> {
    let (x, y) = (x as f64 + 0.5, y as f64 + 0.5);
    let w0 = ((b[0] - x) * (c[1] - y) - (b[1] - y) * (c[0] - x)) / area;
    let w1 = ((c[0] - x) * (a[1] - y) - (c[1] - y) * (a[0] - x)) / area;
    let w2 = 1.0 - w0 - w1;
    // A shared triangle edge belongs to exactly one triangle.
    for (w, mut p, mut q) in [(w0, b, c), (w1, c, a), (w2, a, b)] {
        if w < -1e-9 {
            return None;
        }
        if w.abs() <= 1e-9 {
            if area < 0.0 {
                std::mem::swap(&mut p, &mut q);
            }
            let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
            if !(dy < 0.0 || (dy == 0.0 && dx > 0.0)) {
                return None;
            }
        }
    }
    Some([w0, w1, w2])
}

/// The samples of row `y` within `[x0, x1]` that [`sample_weights`] can take, inclusive; `None` when
/// it can take none. Never short: along a row each edge's weight is `(constant + slope x) / area`, and
/// its bound on `x` allows for the test's tolerance and the rounding of that arithmetic. A sample it
/// lets through wrongly is refused by the test, so pixels don't depend on it.
#[inline]
#[must_use]
pub fn sample_row(
    [a, b, c]: &[[f64; 3]; 3],
    area: f64,
    [x0, x1]: [usize; 2],
    y: usize,
) -> Option<[usize; 2]> {
    let row = y as f64 + 0.5;
    let (mut from, mut to) = (x0 as f64, x1 as f64);
    for (p, q) in [(b, c), (c, a), (a, b)] {
        let slope = (p[1] - q[1]) * area.signum();
        let constant = (p[0] * (q[1] - row) - q[0] * (p[1] - row)) * area.signum();
        let size = (p[0].abs() + q[0].abs() + to.abs() + 1.0) * (p[1].abs() + q[1].abs() + row);
        let margin = 1e-9 * area.abs() + 64.0 * f64::EPSILON * size;
        if slope == 0.0 {
            if constant < -margin {
                return None;
            }
            continue;
        }
        // Where the weight reaches the margin, as a sample index (its centre is at index + 0.5).
        let at = (-margin - constant) / slope - 0.5;
        if slope > 0.0 {
            from = from.max(at.ceil());
        } else {
            to = to.min(at.floor());
        }
    }
    (from <= to).then_some([from as usize, to as usize])
}

/// What a triangle has at a sample.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TriangleSample {
    /// Its depth there, smaller is nearer.
    pub depth: f32,
    /// Its corners' weights there, which sum to 1.
    pub weights: [f64; 3],
}

/// A triangle on a grid of samples, one after the other, row by row between its edges: for a
/// painter that stops after any sample and goes on later.
#[derive(Clone, Debug)]
pub struct TriangleSamples {
    corners: [[f64; 3]; 3],
    inv_w: [f64; 3],
    area: f64,
    bounds: [usize; 4],
    x: usize,
    y: usize,
    /// The last sample of the row.
    end: usize,
}

impl TriangleSamples {
    /// The triangle with `corners` `[x, y, depth]` in samples, whose depth is linear across the
    /// grid, and `inv_w` the inverse of each corner's perspective divisor (1 without perspective).
    /// `area` is twice its signed area and `bounds` the samples looked at, `[x0, x1, y0, y1]`
    /// inclusive. Starts at the first row.
    #[must_use]
    pub fn new(corners: [[f64; 3]; 3], inv_w: [f64; 3], area: f64, bounds: [usize; 4]) -> Self {
        let mut samples = Self {
            corners,
            inv_w,
            area,
            bounds,
            x: 0,
            y: 0,
            end: 0,
        };
        samples.start_row(bounds[2]);
        samples
    }

    /// A row the triangle can't touch is one step without a sample.
    fn start_row(&mut self, y: usize) {
        let [x0, x1, ..] = self.bounds;
        [self.x, self.end] = sample_row(&self.corners, self.area, [x0, x1], y).unwrap_or([1, 0]);
        self.y = y;
    }

    /// Whether there is a sample to look at: not in a row the triangle can't touch.
    #[inline]
    #[must_use]
    pub fn on_row(&self) -> bool {
        self.x <= self.end
    }

    /// Goes on to the next sample or row; `false` after the last.
    #[inline]
    pub fn advance(&mut self) -> bool {
        self.x += 1;
        if self.x > self.end {
            if self.y >= self.bounds[3] {
                return false;
            }
            self.start_row(self.y + 1);
        }
        true
    }

    /// The place of the sample in a tile `width` samples wide that starts at sample `from`, counted
    /// row by row. `from` is at or before the bounds.
    #[inline]
    #[must_use]
    pub fn index(&self, [x0, y0]: [usize; 2], width: usize) -> usize {
        self.y.saturating_sub(y0) * width + self.x.saturating_sub(x0)
    }

    /// What the triangle has at the sample, `None` if the sample isn't its own.
    #[inline]
    #[must_use]
    pub fn sample(&self) -> Option<TriangleSample> {
        let [a, b, c] = self.corners;
        let weights = sample_weights(&self.corners, self.area, self.x, self.y)?;
        let [w0, w1, w2] = weights;
        let depth = (w0 * a[2] + w1 * b[2] + w2 * c[2]) as f32;
        Some(TriangleSample { depth, weights })
    }

    /// The corners' shares in space at a sample with `weights`, which perspective moves off the
    /// weights on the grid; `None` where they can't be told.
    #[inline]
    #[must_use]
    pub fn shares(&self, [w0, w1, w2]: [f64; 3]) -> Option<[f64; 3]> {
        let [a, b, c] = self.inv_w;
        let weights = [w0 * a, w1 * b, w2 * c];
        let sum: f64 = weights.iter().sum();
        (sum.is_finite() && sum > 1e-12).then(|| weights.map(|w| w / sum))
    }
}

/// The point with `shares` of three corners.
#[inline]
#[must_use]
pub fn blended_point(corners: [Vec3; 3], shares: [f64; 3]) -> Vec3 {
    corners
        .iter()
        .zip(shares)
        .fold(Vec3::ZERO, |p, (v, w)| p + *v * w)
}

/// The unit direction with `shares` of the directions at three corners; `None` where they cancel out.
#[inline]
#[must_use]
pub fn blended_direction(corners: [Vec3; 3], shares: [f64; 3]) -> Option<Vec3> {
    blended_point(corners, shares).normalized()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn covered(corners: [[f32; 2]; 3], size: usize) -> Vec<(usize, usize, [f32; 3], f32)> {
        let mut out = Vec::new();
        cover_triangle(corners, size, size, |x, y, w, area| {
            out.push((x, y, w, area));
        });
        out
    }

    #[test]
    fn two_triangles_sharing_an_edge_cover_each_pixel_on_it_once() {
        // A 4 × 4 square split along its diagonal, whose pixel centres (0.5, 0.5) ... lie on it.
        let mut hits = [0u8; 16];
        for half in [
            [[0.0, 0.0], [4.0, 0.0], [4.0, 4.0]],
            [[0.0, 0.0], [4.0, 4.0], [0.0, 4.0]],
        ] {
            for (x, y, _, _) in covered(half, 4) {
                hits[y * 4 + x] += 1;
            }
        }
        assert_eq!(
            hits, [1; 16],
            "every pixel once, those on the shared diagonal included"
        );
    }

    #[test]
    fn weights_follow_the_corners_whichever_way_round_they_run() {
        let one = [[0.0, 0.0], [8.0, 0.0], [0.0, 8.0]];
        let other = [one[0], one[2], one[1]];
        let (a, b) = (covered(one, 8), covered(other, 8));
        assert_eq!(a.len(), b.len());
        for ((xa, ya, wa, area_a), (xb, yb, wb, area_b)) in a.iter().zip(&b) {
            assert_eq!((xa, ya, area_a), (xb, yb, area_b));
            assert_eq!(
                *wa,
                [wb[0], wb[2], wb[1]],
                "each corner keeps its own weight"
            );
            assert!(
                (wa.iter().sum::<f32>() - area_a).abs() <= 1e-4,
                "the weights sum to twice the area"
            );
        }
        // At pixel (0, 0), centre (0.5, 0.5), the corner at the origin weighs most.
        let (_, _, w, _) = a
            .iter()
            .find(|(x, y, _, _)| (*x, *y) == (0, 0))
            .copied()
            .unwrap();
        assert!(w[0] > w[1] && w[0] > w[2], "{w:?}");
    }

    #[test]
    fn a_flat_or_unfinite_triangle_covers_nothing() {
        for corners in [
            [[0.0, 0.0], [2.0, 2.0], [4.0, 4.0]],
            [[0.0, 0.0], [f32::NAN, 0.0], [0.0, 4.0]],
            [[0.0, 0.0], [f32::INFINITY, 0.0], [0.0, 4.0]],
        ] {
            let mut n = 0;
            assert_eq!(cover_triangle(corners, 8, 8, |_, _, _, _| n += 1), 0);
            assert_eq!(n, 0, "{corners:?}");
        }
    }

    /// Never short: every sample [`sample_weights`] takes lies in its row's span, for random triangles
    /// and the shapes that strain the arithmetic: slivers, edges a hair off level or plumb, tiny areas,
    /// corners far off the canvas, both windings, and corners exactly on sample centres.
    #[test]
    fn a_row_span_holds_every_sample_the_test_takes() {
        const SIDE: usize = 48;
        let mut state = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 11) as f64 / (1u64 << 53) as f64
        };
        let (mut triangles, mut taken, mut asked) = (0u64, 0u64, 0u64);
        for shape in 0..12_000 {
            let mut point =
                |scale: f64| [(next() * 2.0 - 0.5) * scale, (next() * 2.0 - 0.5) * scale];
            let [mut a, mut b, mut c] =
                [point(SIDE as f64), point(SIDE as f64), point(SIDE as f64)];
            match shape % 8 {
                1 => [b, c] = [[a[0] + 40.0, a[1] + 1e-11], [a[0] + 20.0, a[1] + 30.0]],
                2 => [b, c] = [[a[0] + 1e-11, a[1] + 40.0], [a[0] + 30.0, a[1] + 20.0]],
                3 => c = [(a[0] + b[0]) / 2.0 + 1e-6, (a[1] + b[1]) / 2.0],
                4 => [a, b, c] = [[a[0] * 3e4, a[1] * 3e4], [b[0] * 3e4, b[1] * 3e4], c],
                5 => {
                    [a, b, c] = [
                        a.map(|v| v.round() + 0.5),
                        b.map(|v| v.round() + 0.5),
                        c.map(|v| v.round() + 0.5),
                    ];
                }
                6 => [b, c] = [[a[0] + 1e-5, a[1]], [a[0], a[1] + 1e-5]],
                7 => c = b,
                _ => {}
            }
            let points = [[a[0], a[1], 0.0], [b[0], b[1], 0.0], [c[0], c[1], 0.0]];
            let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
            if area.abs() < 1e-12 {
                continue;
            }
            triangles += 1;
            for y in 0..SIDE {
                let span = sample_row(&points, area, [0, SIDE - 1], y);
                asked += span.map_or(0, |[from, to]| (to - from + 1) as u64);
                for x in 0..SIDE {
                    if sample_weights(&points, area, x, y).is_some() {
                        taken += 1;
                        assert!(
                            span.is_some_and(|[from, to]| from <= x && x <= to),
                            "{points:?}: sample {x}, {y} outside {span:?}"
                        );
                    }
                }
            }
        }
        assert!(triangles > 10_000 && taken > 100_000, "{triangles} {taken}");
        assert!(
            asked < taken * 2,
            "the spans are tight enough to matter: {asked} asked, {taken} taken"
        );
    }

    /// The triangle (0, 0), (8, 0), (0, 8) with depth 10 + x + 2 y, which its corners have.
    fn sloped(inv_w: [f64; 3], bounds: [usize; 4]) -> TriangleSamples {
        TriangleSamples::new(
            [[0.0, 0.0, 10.0], [8.0, 0.0, 18.0], [0.0, 8.0, 26.0]],
            inv_w,
            64.0,
            bounds,
        )
    }

    #[test]
    fn each_sample_of_a_triangle_comes_once_with_its_own_depth() {
        let mut samples = sloped([1.0; 3], [0, 7, 0, 7]);
        let mut seen = Vec::new();
        loop {
            if samples.on_row()
                && let Some(s) = samples.sample()
            {
                let at = samples.index([0, 0], 8);
                let (x, y) = ((at % 8) as f64 + 0.5, (at / 8) as f64 + 0.5);
                assert!(
                    (f64::from(s.depth) - (10.0 + x + 2.0 * y)).abs() < 1e-5,
                    "({x}, {y}): {}",
                    s.depth
                );
                assert!((s.weights.iter().sum::<f64>() - 1.0).abs() < 1e-12);
                seen.push(at);
            }
            if !samples.advance() {
                break;
            }
        }
        // Centres (i + 0.5, j + 0.5) with i + j + 1 < 8 lie inside, 7 + 6 + ... + 1 of them. Those
        // with i + j + 1 = 8 lie on the long edge, the triangle's right one, and aren't its own.
        let inside: Vec<usize> = (0..8)
            .flat_map(|j| {
                (0..8)
                    .filter(move |i| i + j + 1 < 8)
                    .map(move |i| j * 8 + i)
            })
            .collect();
        assert_eq!(inside.len(), 28);
        assert_eq!(seen, inside);
    }

    #[test]
    fn samples_keep_to_their_bounds_and_count_from_the_tile() {
        // Rows 2 to 3 and columns 1 to 2, in a tile of 4 that starts at (1, 2).
        let mut samples = sloped([1.0; 3], [1, 2, 2, 3]);
        let mut seen = vec![samples.index([1, 2], 4)];
        while samples.advance() {
            seen.push(samples.index([1, 2], 4));
        }
        assert_eq!(seen, [0, 1, 4, 5]);
    }

    #[test]
    fn a_row_out_of_reach_is_one_step_without_a_sample() {
        // Row 9 lies below the triangle.
        let mut samples = sloped([1.0; 3], [0, 7, 9, 9]);
        assert!(!samples.on_row());
        assert!(!samples.advance());
    }

    #[test]
    fn perspective_shares_favour_the_nearer_corner() {
        // Halfway on the grid between a corner at distance 1 and one at distance 3, the point in
        // space is a quarter of the way: 1/1 against 1/3.
        let samples = sloped([1.0, 1.0 / 3.0, 1.0], [0, 7, 0, 7]);
        let shares = samples.shares([0.5, 0.5, 0.0]).unwrap();
        for (got, want) in shares.iter().zip([0.75, 0.25, 0.0]) {
            assert!((got - want).abs() < 1e-15, "{shares:?}");
        }
        let point = blended_point(
            [
                Vec3::ZERO,
                Vec3::new(4.0, 0.0, 0.0),
                Vec3::new(0.0, 9.0, 0.0),
            ],
            shares,
        );
        assert!(
            (point - Vec3::new(1.0, 0.0, 0.0)).len() < 1e-14,
            "{point:?}"
        );
        assert_eq!(
            sloped([f64::NAN, 1.0, 1.0], [0, 7, 0, 7]).shares([0.5, 0.5, 0.0]),
            None
        );
        assert_eq!(sloped([0.0; 3], [0, 7, 0, 7]).shares([0.5, 0.5, 0.0]), None);
    }

    #[test]
    fn blended_directions_are_unit_or_none() {
        let n = blended_direction([Vec3::X, Vec3::Y, Vec3::Z], [0.5, 0.5, 0.0]).unwrap();
        let half = 0.5_f64.sqrt();
        assert!((n - Vec3::new(half, half, 0.0)).len() < 1e-15, "{n:?}");
        assert_eq!(
            blended_direction([Vec3::X, Vec3::X * -1.0, Vec3::Z], [0.5, 0.5, 0.0]),
            None
        );
    }
}
