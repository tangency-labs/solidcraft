//! Pixel coverage of a triangle, for a picture painted on the CPU as a GPU paints it: which pixel
//! centres a triangle covers, and each corner's weight there.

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

#[cfg(test)]
mod tests {
    use super::cover_triangle;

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
}
