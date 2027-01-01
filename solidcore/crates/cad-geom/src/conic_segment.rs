//! The area moments of a conic segment: the region between a conic arc (a rational quadratic
//! Bézier with end weights 1) and its chord, exact to rounding, whatever the weight.
//!
//! A section's area moments are boundary integrals (Green's theorem), and a quadrature rule
//! with even steps of the parameter does not converge on a conic of large weight: the arc
//! leaves its ends in a stretch of the parameter about `1 / w` long and spends the rest at its
//! middle control point. Nothing here samples the arc. Three facts of the geometry give the
//! moments instead.
//!
//! - **Halving.** Split at its parameter's middle, a conic of weight `w` gives two conics of
//!   weight `sqrt((1 + w) / 2)`, and the triangle between their chords and the whole chord
//!   (G. Farin, *Curves and Surfaces for CAGD*, 5th ed., ch. 12; E. T. Y. Lee, "The rational
//!   Bézier representation for conics", 1987). The weight comes down fast from either side of 1. The
//!   conic is halved until each piece's `q = (w - 1) / (w + 1)` is at most [`Q_MAX`] in size:
//!   at most [`MAX_LEVELS`] times for any finite weight above -1.
//! - **One shape.** A rational Bézier is affinely invariant, so every piece is the image of one
//!   canonical segment of its weight: the arc from `(-1, 0)` to `(1, 0)` with control `(0, 1)`
//!   and the chord between them. The map from it to a piece is `(u, v) -> m + u e + v g`, with
//!   `m` the middle of the chord, `e` half the chord and `g` from `m` to the control point. A
//!   moment of the piece is a polynomial in the canonical segment's moments `A0`, `Y1 = ∫v`,
//!   `X2 = ∫u²` and `Y2 = ∫v²` (it is symmetric about `u = 0`, so `∫u = ∫uv = 0`), times the
//!   map's determinant.
//! - **Series.** The canonical arc is the conic `u² + (1/w² - 1) v² + 2v = 1`, so the segment
//!   is `|u| <= X(v)` for `0 <= v <= h = w / (1 + w)`, with `X(hs)² = (1 - s)(1 - qs)`. Its
//!   moments are Euler integrals `I(j, a) = ∫₀¹ s^j (1 - s)^a (1 - qs)^a ds`, hypergeometric
//!   series in `q` (M. Abramowitz, I. A. Stegun, *Handbook of Mathematical Functions*, 15.3.1),
//!   summed to [`TERMS`] terms: `A0 = 2h I(0, 1/2)`, `Y1 = 2h² I(1, 1/2)`,
//!   `X2 = (2/3) h I(0, 3/2)`, `Y2 = 2h³ I(2, 1/2)`.
//!
//! A span of a rational spline of degree 2 is such an arc too, once the weights of its ends are
//! scaled to one ([`arc`]).
//!
//! Not upstream. Deviations: none. No recursion: at most [`MAX_LEVELS`] halvings, so at most
//! `2^MAX_LEVELS` pieces.

use cad_values::{Vec2, Vec3};

use crate::bezier::HPoint;
use crate::vec_geom::Vec2Geom as _;

/// The largest `|q| = |w - 1| / (w + 1)` a piece is summed at, without halving it again. Each
/// term of the series is at most `|q|` times the one before (see [`euler_integral`]), so the
/// sum is at least `(1 - 2|q|) / (1 - |q|)` of its first term, and what [`TERMS`] terms leave
/// out is at most `|q|^TERMS / (1 - 2|q|)` of the sum.
pub const Q_MAX: f64 = 0.125;

/// The terms of each series: `8^-18 / (1 - 2/8)` is below `2^-53`, the unit of rounding, so the
/// series is exact to rounding at [`Q_MAX`].
pub const TERMS: u32 = 18;

/// The most halvings: [`Q_MAX`] is reached after 10 from the largest finite weight
/// (`f64::MAX` gives 1.2505 after them) and after at most 3 from any weight in `(-1, 1)`.
pub const MAX_LEVELS: usize = 10;

/// The signed area moments of the region between the conic arc from `a` to `b` (control point
/// `apex`, weight `w`, end weights 1) and its chord: the integrals over the loop that runs along
/// the arc from `a` to `b` and back along the chord, `[area, ∫x dA, ∫y dA, ∫x² dA, ∫y² dA,
/// ∫xy dA]`, each positive when that loop runs counter-clockwise (by Green's theorem, what the
/// loop's boundary integrals give). Added to the chord's own boundary integrals from `a` to `b`,
/// they are the arc's. Exact to rounding for any weight above -1 (a weight in `(-1, 0)` is the
/// rest of the conic, beyond the chord); not finite for a weight that is not finite or not above
/// -1, where the arc runs through infinity.
#[must_use]
pub fn moments(a: Vec2, apex: Vec2, b: Vec2, w: f64) -> [f64; 6] {
    let not_finite = [f64::NAN; 6];
    if !(w.is_finite() && w > -1.0) {
        return not_finite;
    }
    let mut out = [0.0; 6];
    let mut pieces = vec![[a, apex, b]];
    let mut weight = w;
    for _ in 0..MAX_LEVELS {
        if q_of(weight).abs() <= Q_MAX {
            break;
        }
        // De Casteljau at one half on the homogeneous points (a, 1), (w apex, w), (b, 1), each
        // point divided by its weight; `w / s` first, so that the largest weight can't overflow.
        let s = 1.0 + weight;
        let pull = weight / s;
        let mut halves = Vec::new();
        for [a, apex, b] in pieces {
            let mid = (a + b) / (2.0 * s) + apex * pull;
            add(&mut out, triangle(a, mid, b));
            halves.push([a, a / s + apex * pull, mid]);
            halves.push([mid, apex * pull + b / s, b]);
        }
        pieces = halves;
        weight = (0.5 * s).sqrt();
    }
    if q_of(weight).abs() > Q_MAX {
        return not_finite;
    }
    let canonical = canonical(weight);
    for [a, apex, b] in pieces {
        add(&mut out, mapped(canonical, a, apex, b));
    }
    out
}

/// The conic arc that a rational Bézier piece of degree 2 is (a span of a rational spline, from
/// its homogeneous controls `[x w, y w, z w, w]`): its start, its middle control point and its
/// end, and its weight with the weights of its ends scaled to one, `w1 / sqrt(w0 w2)`. Scaling
/// them moves only the parameter along the arc (Farin, ch. 12), so this is the arc [`moments`]
/// takes. `None` for a piece of another degree, or one whose weights are not all positive and
/// finite.
#[must_use]
pub fn arc(piece: &[[f64; 4]]) -> Option<([Vec3; 3], f64)> {
    let &[h0, h1, h2] = piece else {
        return None;
    };
    let [w0, w1, w2] = [h0, h1, h2].map(|[.., w]| w);
    if ![w0, w1, w2].iter().all(|w| w.is_finite() && *w > 0.0) {
        return None;
    }
    let point = |[x, y, z, w]: [f64; 4]| HPoint { x, y, z, w }.project();
    let points = [point(h0)?, point(h1)?, point(h2)?];
    // Each end's root apart, so that large weights can't overflow.
    let w = w1 / (w0.sqrt() * w2.sqrt());
    w.is_finite().then_some((points, w))
}

/// The signed area between a chain of conic arcs and the chord from the chain's start to its end:
/// each arc `[a, apex, b]` with its weight starts where the one before it ends. It is the arcs'
/// segments ([`moments`]) and the polygon of their chords, closed by that chord, positive where the
/// arcs run counter-clockwise round it. All of it is taken from the chain's start, so far from the
/// origin the figure loses no more digits than the arcs' own coordinates hold. 0 for no arc.
#[must_use]
pub fn chain_area(arcs: &[([Vec2; 3], f64)]) -> f64 {
    let Some(&([start, ..], _)) = arcs.first() else {
        return 0.0;
    };
    arcs.iter()
        .map(|&([a, apex, b], w)| {
            let [a, apex, b] = [a, apex, b].map(|p| p - start);
            let [segment, ..] = moments(a, apex, b, w);
            segment + 0.5 * a.cross(b)
        })
        .sum()
}

/// Whether the conic arc `next` (`[a, apex, b]` with its weight, end weights 1) is a further
/// piece of the ellipse that `piece` is on, starting where that ends and over an equal step of its
/// angle, as an ellipse cut into equal steps is. The two meet with one direction and one
/// curvature there, and have one centre: a point, a tangent, a curvature and the centre leave one
/// ellipse. Compared to 1e-9 of the pieces' size. `false` for a weight outside `(0, 1)`: those
/// pieces are no ellipse's, or half of one and more.
#[must_use]
pub fn same_ellipse_runs_on(piece: ([Vec2; 3], f64), next: ([Vec2; 3], f64)) -> bool {
    const SAME: f64 = 1e-9;
    let ((first, w), (second, v)) = (piece, next);
    // From the point where they meet, so a small ellipse far from the origin loses no digits.
    let [_, _, at] = first;
    let ([a, p, b], [c, q, d]) = (first.map(|x| x - at), second.map(|x| x - at));
    if !(w > 0.0 && w < 1.0 && (w - v).abs() <= SAME) {
        return false;
    }
    let (into, out) = (b - p, q - c);
    let (l, m) = (into.len(), out.len());
    let size = l.max(m).max(a.dist(b));
    // At an end, a conic's curvature is `cross(leg, other leg) / (2 w² |leg|³)`.
    let bend = |leg: f64, twice: f64| twice / (2.0 * w * w * leg * leg * leg);
    let (before, after) = (bend(l, (p - a).cross(into)), bend(m, out.cross(d - q)));
    // The centre is on the line from the middle of the chord away from the control point.
    let centre =
        |from: Vec2, apex: Vec2, to: Vec2| ((from + to) * 0.5 - apex * (w * w)) / (1.0 - w * w);
    b.dist(c) <= SAME * size
        && into.cross(out).abs() <= SAME * l * m
        && into.dot(out) > 0.0
        && (before - after).abs() <= SAME * before.abs().max(after.abs())
        && centre(a, p, b).dist(centre(c, q, d)) <= SAME * size / (1.0 - w * w)
}

/// `q = (w - 1) / (w + 1)`: 0 for a parabola, below 0 for an ellipse, above 0 for a hyperbola.
fn q_of(w: f64) -> f64 {
    (w - 1.0) / (w + 1.0)
}

fn add(out: &mut [f64; 6], m: [f64; 6]) {
    for (acc, v) in out.iter_mut().zip(m) {
        *acc += v;
    }
}

/// The signed moments of the triangle `p0, p1, p2` (positive counter-clockwise), in closed form.
fn triangle(p0: Vec2, p1: Vec2, p2: Vec2) -> [f64; 6] {
    let area = 0.5 * (p1 - p0).cross(p2 - p0);
    let ([x0, x1, x2], [y0, y1, y2]) = ([p0.x, p1.x, p2.x], [p0.y, p1.y, p2.y]);
    let (sx, sy) = (x0 + x1 + x2, y0 + y1 + y2);
    [
        area,
        area * sx / 3.0,
        area * sy / 3.0,
        area * (x0 * x0 + x1 * x1 + x2 * x2 + x0 * x1 + x1 * x2 + x2 * x0) / 6.0,
        area * (y0 * y0 + y1 * y1 + y2 * y2 + y0 * y1 + y1 * y2 + y2 * y0) / 6.0,
        area * (x0 * y0 + x1 * y1 + x2 * y2 + sx * sy) / 12.0,
    ]
}

/// The canonical segment's `[A0, Y1, X2, Y2]` for weight `w` (with `|q| <=` [`Q_MAX`]).
/// With `r = 1 + q = 2h`: `A0 = r I(0, 1/2)`, `Y1 = r²/2 I(1, 1/2)`, `X2 = r/3 I(0, 3/2)`,
/// `Y2 = r³/4 I(2, 1/2)`. Each series starts at its value for the parabola, a Beta function:
/// `B(1, 3/2) = 2/3`, `B(2, 3/2) = 4/15`, `B(3, 3/2) = 16/105`, `B(1, 5/2) = 2/5`.
fn canonical(w: f64) -> [f64; 4] {
    let q = q_of(w);
    let r = 2.0 * w / (1.0 + w);
    [
        r * euler_integral(0.0, 0.5, 2.0 / 3.0, q),
        0.5 * r * r * euler_integral(1.0, 0.5, 4.0 / 15.0, q),
        r / 3.0 * euler_integral(0.0, 1.5, 0.4, q),
        0.25 * r * r * r * euler_integral(2.0, 0.5, 16.0 / 105.0, q),
    ]
}

/// `I(j, a) = ∫₀¹ s^j (1 - s)^a (1 - qs)^a ds` for `a` of 1/2 or 3/2, from its first term
/// `first = B(j + 1, a + 1)`: the binomial series of `(1 - qs)^a` integrated term by term. Term
/// `n + 1` is term `n` times `-q (a - n) / (n + 1) · (j + n + 1) / (j + n + a + 2)`, at most `|q|`
/// in size (`|a - n| <= n + 1` but for `a = 3/2, n = 0`, where the second factor is at most
/// `1/3.5` with `j = 0`).
fn euler_integral(j: f64, a: f64, first: f64, q: f64) -> f64 {
    let (mut term, mut sum) = (first, 0.0);
    for n in 0..TERMS {
        sum += term;
        let n = f64::from(n);
        term *= -q * (a - n) / (n + 1.0) * (j + n + 1.0) / (j + n + a + 2.0);
    }
    sum
}

/// The signed moments of the segment of the conic piece `a, apex, b` whose canonical moments
/// are `[A0, Y1, X2, Y2]`. The map `(u, v) -> m + u e + v g` takes the canonical segment to it;
/// its loop (along the arc, back along the chord) runs clockwise in the canonical plane, so
/// each moment is `-det(e, g)` times the canonical segment's integral of the moment's
/// polynomial through the map.
fn mapped([a0, y1, x2, y2]: [f64; 4], a: Vec2, apex: Vec2, b: Vec2) -> [f64; 6] {
    let m = (a + b) * 0.5;
    let e = (b - a) * 0.5;
    let g = apex - m;
    let d = -e.cross(g);
    [
        d * a0,
        d * (m.x * a0 + g.x * y1),
        d * (m.y * a0 + g.y * y1),
        d * (m.x * m.x * a0 + 2.0 * m.x * g.x * y1 + e.x * e.x * x2 + g.x * g.x * y2),
        d * (m.y * m.y * a0 + 2.0 * m.y * g.y * y1 + e.y * e.y * x2 + g.y * g.y * y2),
        d * (m.x * m.y * a0 + (m.x * g.y + m.y * g.x) * y1 + e.x * e.y * x2 + g.x * g.y * y2),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::det;
    use std::f64::consts::{FRAC_1_SQRT_2, PI};

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// Each moment that isn't 0 within `tol` of itself; one that is 0 within `tol` of the size a
    /// moment of its kind has here: the area times `size` (the figure's extent) for a first moment,
    /// times `size²` for a second.
    fn near(got: [f64; 6], expected: [f64; 6], tol: f64, size: f64) {
        let area = expected[0].abs();
        let (first, second) = (area * size, area * size * size);
        let kind = [area, first, first, second, second, second];
        for ((g, e), k) in got.iter().zip(expected).zip(kind) {
            let bound = if e == 0.0 { k } else { e.abs() };
            assert!((g - e).abs() <= tol * bound, "{got:?} against {expected:?}");
        }
    }

    /// Quarters of the ellipse with half axes 5 and 3 run on in each other; the quarter of a
    /// circle of radius 3, or of the ellipse 4 by 3, that starts at the same point in the same
    /// direction doesn't, nor does a quarter after one that ends elsewhere, nor an eighth.
    #[test]
    fn quarters_of_one_ellipse_run_on() {
        let quarter = |x: f64, y: f64| ([v(x, 0.0), v(x, y), v(0.0, y)], FRAC_1_SQRT_2);
        let next = |x: f64, y: f64| ([v(0.0, y), v(-x, y), v(-x, 0.0)], FRAC_1_SQRT_2);
        assert!(same_ellipse_runs_on(quarter(5.0, 3.0), next(5.0, 3.0)));
        assert!(!same_ellipse_runs_on(quarter(5.0, 3.0), next(3.0, 3.0)));
        assert!(!same_ellipse_runs_on(quarter(5.0, 3.0), next(4.0, 3.0)));
        assert!(!same_ellipse_runs_on(quarter(5.0, 3.0), quarter(5.0, 3.0)));
        let (points, _) = next(5.0, 3.0);
        let eighth = det::cos(PI / 8.0);
        assert!(!same_ellipse_runs_on(quarter(5.0, 3.0), (points, eighth)));
        // Seen from the other side of the bend: the same start, direction and size of curvature.
        let turned = ([v(0.0, 3.0), v(-5.0, 3.0), v(-5.0, 6.0)], FRAC_1_SQRT_2);
        assert!(!same_ellipse_runs_on(quarter(5.0, 3.0), turned));
        // A thousandth of the size, and a kilometre away.
        let far =
            |(points, w): ([Vec2; 3], f64)| (points.map(|p| p * 0.001 + Vec2::new(1e6, 1e6)), w);
        assert!(same_ellipse_runs_on(
            far(quarter(5.0, 3.0)),
            far(next(5.0, 3.0))
        ));
        assert!(!same_ellipse_runs_on(
            far(quarter(5.0, 3.0)),
            far(next(4.0, 3.0))
        ));
    }

    /// The parabola `v = (1 - u²) / 2` (weight 1) over its chord from `(-1, 0)` to `(1, 0)`:
    /// area `∫(1 - u²)/2 du = 2/3`; `∫v = ∫(1 - u²)²/8 du = 2/15`; `∫u² = ∫u²(1 - u²)/2 du = 2/15`;
    /// `∫v² = ∫(1 - u²)³/24 du = 4/105`. The loop runs over the top and back: clockwise.
    #[test]
    fn a_parabola_segment_has_its_rational_moments() {
        let m = moments(v(-1.0, 0.0), v(0.0, 1.0), v(1.0, 0.0), 1.0);
        near(
            m,
            [-2.0 / 3.0, 0.0, -2.0 / 15.0, -2.0 / 15.0, -4.0 / 105.0, 0.0],
            1e-15,
            1.0,
        );
    }

    /// A quarter circle of radius `r` from `(r, 0)` to `(0, r)` is the conic of weight `1/√2` with
    /// control `(r, r)`. Its segment is the quarter disc less the triangle `(0, 0), (r, 0), (0, r)`:
    /// area `r²(π/4 - 1/2)`; `∫x = ∫y = r³/3 - r³/6`; `∫x² = ∫y² = πr⁴/16 - r⁴/12`;
    /// `∫xy = r⁴/8 - r⁴/24`. The loop runs counter-clockwise. Weight `-1/√2` is the rest of the
    /// circle beyond the chord, run clockwise: the disc (area `πr²`, `∫x² = πr⁴/4`, the others 0)
    /// less the quarter circle's segment, negated.
    #[test]
    fn a_quarter_circle_segment_and_the_rest_of_its_circle_have_their_closed_forms() {
        let r = 3.0_f64;
        let (r2, r3, r4) = (r * r, r * r * r, r * r * r * r);
        let quarter = [
            r2 * (PI / 4.0 - 0.5),
            r3 / 6.0,
            r3 / 6.0,
            PI * r4 / 16.0 - r4 / 12.0,
            PI * r4 / 16.0 - r4 / 12.0,
            r4 / 12.0,
        ];
        near(
            moments(v(r, 0.0), v(r, r), v(0.0, r), FRAC_1_SQRT_2),
            quarter,
            1e-14,
            r,
        );
        let disc = [PI * r2, 0.0, 0.0, PI * r4 / 4.0, PI * r4 / 4.0, 0.0];
        let rest = std::array::from_fn(|i| quarter[i] - disc[i]);
        near(
            moments(v(r, 0.0), v(r, r), v(0.0, r), -FRAC_1_SQRT_2),
            rest,
            1e-14,
            r,
        );
    }

    /// The hyperbola `u² - v² = 1` from `(c, -s)` to `(c, s)` (`c = cosh φ`, `s = sinh φ`) is the conic
    /// of weight `c` with control `(1/c, 0)`, where the tangents at its ends meet. Its segment is
    /// `sqrt(1 + v²) <= u <= c`, `|v| <= s`, with `∫sqrt(1 + v²) dv = (v sqrt(1 + v²) + asinh v) / 2`
    /// and its like for `v² sqrt(1 + v²)` and `(1 + v²)^(3/2)`:
    /// area `sc - φ`; `∫u = ∫(s² - v²)/2 dv = 2s³/3`; `∫u² = (2sc³ - (sc(2s² + 5) + 3φ)/4) / 3`;
    /// `∫v² = 2cs³/3 - (sc(2s² + 1) - φ)/4`; `∫v = ∫uv = 0`. The loop runs clockwise. At weight
    /// 10⁶ even steps of the parameter miss nearly all of the arc.
    #[test]
    fn a_heavy_hyperbola_segment_has_its_closed_form_moments() {
        for c in [2.0_f64, 100.0, 1e6] {
            let s = det::sqrt(c * c - 1.0);
            let phi = det::acosh(c);
            let expected = [
                -(s * c - phi),
                -(2.0 * s * s * s / 3.0),
                0.0,
                -(2.0 * s * c * c * c - (s * c * (2.0 * s * s + 5.0) + 3.0 * phi) / 4.0) / 3.0,
                -(2.0 * c * s * s * s / 3.0 - (s * c * (2.0 * s * s + 1.0) - phi) / 4.0),
                0.0,
            ];
            near(
                moments(v(c, -s), v(1.0 / c, 0.0), v(c, s), c),
                expected,
                1e-12,
                c,
            );
        }
    }

    /// A span with weights 2, 1, 1 at its start, control point and end is the conic of weight
    /// `1 / sqrt(2 · 1)`: with the controls `(r, 0)`, `(r, r)` and `(0, r)` that is the quarter
    /// circle of the test above, whose segment is `r²(π/4 - 1/2)` (counter-clockwise). A piece of
    /// degree 1 or 3, or with a weight that is not positive, is no conic arc.
    #[test]
    fn a_rational_span_of_degree_two_is_the_conic_arc_of_its_ends_scaled_to_one() {
        let r = 3.0_f64;
        let piece = [
            [2.0 * r, 0.0, 0.0, 2.0],
            [r, r, 0.0, 1.0],
            [0.0, r, 0.0, 1.0],
        ];
        let ([a, apex, b], w) = arc(&piece).unwrap();
        assert_eq!(
            [a, apex, b],
            [
                Vec3::new(r, 0.0, 0.0),
                Vec3::new(r, r, 0.0),
                Vec3::new(0.0, r, 0.0)
            ]
        );
        // (a root, a product and a division round)
        assert!((w - FRAC_1_SQRT_2).abs() <= 2.0 * f64::EPSILON, "{w}");
        let flat = |p: Vec3| v(p.x, p.y);
        let area = moments(flat(a), flat(apex), flat(b), w)[0];
        let expected = r * r * (PI / 4.0 - 0.5);
        assert!((area - expected).abs() <= 1e-14 * expected, "{area}");
        let line = [[0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 1.0]];
        let cubic = [[0.0, 0.0, 0.0, 1.0]; 4];
        let unweighted = [
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0, 1.0],
        ];
        for other in [&line[..], &cubic[..], &unweighted[..]] {
            assert_eq!(arc(other), None, "{other:?}");
        }
    }

    /// Two quarter circles of radius `r` from `(r, 0)` through `(0, r)` to `(-r, 0)` and their chord
    /// make the half disc, `πr²/2`: the two quarters' segments, `r²(π/4 - 1/2)` each, and the
    /// triangle of their chords, `r²`. Moved a million millimetres away (its coordinates still whole
    /// numbers, so held exactly), the chain gives the same figure: it is taken from the chain's
    /// start. Taken about the origin, products of a million squared would lose about 1e-5 of it. No
    /// arc, no area.
    #[test]
    fn a_chain_of_arcs_is_its_segments_and_the_polygon_of_its_chords() {
        let r = 3.0_f64;
        let chain = |o: f64| {
            [
                ([v(o + r, o), v(o + r, o + r), v(o, o + r)], FRAC_1_SQRT_2),
                ([v(o, o + r), v(o - r, o + r), v(o - r, o)], FRAC_1_SQRT_2),
            ]
        };
        let half = PI * r * r / 2.0;
        for o in [0.0, 1e6] {
            let area = chain_area(&chain(o));
            assert!((area - half).abs() <= 1e-14 * half, "{o}: {area}");
        }
        assert_eq!(chain_area(&[]), 0.0);
    }

    /// Halving never meets a weight it can't bring to [`Q_MAX`]: the largest and the smallest
    /// give finite moments; a weight of -1 or below, or one that is not finite, gives none.
    #[test]
    fn extreme_weights_give_finite_moments_and_weights_through_infinity_none() {
        let (a, apex, b) = (v(0.0, 0.0), v(20.0, 18.0), v(40.0, 0.0));
        for w in [f64::MAX, 1e12, f64::MIN_POSITIVE, 0.0, -0.999_999] {
            assert!(moments(a, apex, b, w).iter().all(|m| m.is_finite()), "{w}");
        }
        // The weight's limits: the triangle over the controls (area 360) and the chord (none).
        assert!((moments(a, apex, b, 1e12)[0] + 360.0).abs() < 1e-6);
        assert!(moments(a, apex, b, 0.0)[0].abs() < 1e-12);
        for w in [-1.0, -2.0, f64::INFINITY, f64::NAN] {
            assert!(moments(a, apex, b, w).iter().all(|m| m.is_nan()), "{w}");
        }
    }
}
