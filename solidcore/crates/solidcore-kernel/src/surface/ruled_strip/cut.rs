//! The Bézier pieces of a spline and what they may be off by. A ruled strip's proofs on control
//! points ([`super::turns_past`], [`super::ruling_copies_face`]) bound a curve or a surface by
//! them, and such a bound holds only with the pieces' own rounding in it.
//!
//! A piece is cut from the control points its span depends on, no others, so what it may be off
//! by is of their size, not of the whole spline's. The spline's knots may be clamped or not.
//!
//! Not upstream: no counterpart in SMLib. Deviations: none. No recursion.

use super::sum;
use crate::curve::spline_projection::segment;
use crate::geom::vector3d::Vec3;
use crate::nurbs::math::gamma;

/// One span of a spline: the control points it depends on, one more than the degree, and their
/// knots, a spline of its own.
pub(super) struct Span<'a> {
    pub(super) knots: &'a [f64],
    pub(super) points: &'a [[f64; 4]],
    /// The part of the span asked for.
    pub(super) range: [f64; 2],
}

/// The spans of the spline on `knots` with the homogeneous control points `ctrl` over the part of
/// `range` within its domain, in order. `None` where there is none, or `knots` are too few or
/// decrease.
pub(super) fn spans<'a>(
    knots: &'a [f64],
    ctrl: &'a [[f64; 4]],
    range: [f64; 2],
) -> Option<Vec<Span<'a>>> {
    let degree = knots.len().checked_sub(ctrl.len() + 1)?;
    if !knots.is_sorted() {
        return None;
    }
    let mut out = Vec::new();
    for i in degree..ctrl.len() {
        let (from, to) = (knots.get(i)?.max(range[0]), knots.get(i + 1)?.min(range[1]));
        if from < to {
            out.push(Span {
                knots: knots.get(i - degree..=i + degree + 1)?,
                points: ctrl.get(i - degree..=i)?,
                range: [from, to],
            });
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Homogeneous control points `(w x, w y, w z, w)` with what they may be off by.
pub(super) struct Cut {
    pub(super) points: Vec<[f64; 4]>,
    /// The error of each of their first three coordinates, at most.
    pub(super) off: f64,
    /// The error of each weight, at most.
    pub(super) weight_off: f64,
}

impl Cut {
    /// The control points `ctrl` seen from `q`: `w x − w q`, a product and a difference.
    pub(super) fn moved(ctrl: &[[f64; 4]], q: Vec3) -> Cut {
        let points = ctrl
            .iter()
            .map(|[x, y, z, w]| [x - w * q.x, y - w * q.y, z - w * q.z, *w]);
        let stored = |[x, y, z, w]: &[f64; 4]| {
            let place = x.abs().max(y.abs()).max(z.abs());
            place + w.abs() * sum(q)
        };
        Cut {
            points: points.collect(),
            off: gamma(4) * ctrl.iter().map(stored).fold(0.0, f64::max),
            weight_off: 0.0,
        }
    }

    /// The Bézier control points over `range` of the spline on `knots` with these control points,
    /// span after span. `None` where it is no such spline, a weight is not positive, or `range`
    /// misses it.
    ///
    /// A span is cut by inserting the two ends of its part as knots, each no more often than the
    /// degree. An insertion replaces a point by a mean of two, at most 14 roundings of the larger
    /// one and 5 more on the error they carry.
    pub(super) fn over(&self, knots: &[f64], range: [f64; 2]) -> Option<Cut> {
        let degree = knots.len().checked_sub(self.points.len() + 1)?;
        let rounding = gamma(40 * degree);
        let grown = 1.0 + rounding;
        let mut out = Cut {
            points: Vec::new(),
            off: 0.0,
            weight_off: 0.0,
        };
        for span in spans(knots, &self.points, range)? {
            let largest = |of: fn(&[f64; 4]) -> f64| span.points.iter().map(of).fold(0.0, f64::max);
            let place = largest(|[x, y, z, _]| x.abs().max(y.abs()).max(z.abs()));
            let weight = largest(|[_, _, _, w]| w.abs());
            let [from, to] = span.range;
            let (_, points) = segment(degree, span.knots, span.points, from, to).ok()?;
            out.points.extend(points);
            out.off = out.off.max(grown * self.off + rounding * place);
            out.weight_off = out
                .weight_off
                .max(grown * self.weight_off + rounding * weight);
        }
        Some(out)
    }

    /// The point of `c`, one of these, and how far each of its coordinates may be off. `None`
    /// where its weight may be 0.
    pub(super) fn point(&self, c: &[f64; 4]) -> Option<(Vec3, f64)> {
        let [x, y, z, w] = *c;
        let least = w - self.weight_off;
        let at = Vec3::new(x / w, y / w, z / w);
        // Each coordinate, `(x + a) / (w + b) − x / w`; the division rounds once.
        let off = (2.0 * self.off + sum(at) * self.weight_off) / least + gamma(4) * sum(at);
        (least > 0.0).then_some((at, off))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The parabola (t, t²), a quadratic on the unclamped knots 0 to 5 with a domain from 2 to 3
    /// (its control points are its blossom at two knots in a row, (a, b) → ((a + b) / 2, ab): at
    /// (1, 2), (2, 3) and (3, 4)). Over all of its domain its Bézier control points are the
    /// blossom at (2, 2), (2, 3) and (3, 3), and over the first half of it at (2, 2), (2, 2.5) and
    /// (2.5, 2.5): the curve's own ends, not the spline's last control point. All exact in binary
    /// but for the insertions' quotients.
    #[test]
    fn an_unclamped_spline_is_cut_to_its_own_ends() {
        let knots = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
        let blossom = |a: f64, b: f64| [0.5 * (a + b), a * b, 0.0, 1.0];
        let net = [blossom(1.0, 2.0), blossom(2.0, 3.0), blossom(3.0, 4.0)];
        let whole = Cut::moved(&net, Vec3::ZERO);
        for to in [3.0, 2.5] {
            let cut = whole.over(&knots, [2.0, to]).unwrap();
            let want = [blossom(2.0, 2.0), blossom(2.0, to), blossom(to, to)];
            assert_eq!(cut.points.len(), 3);
            for (p, q) in cut.points.iter().zip(&want) {
                for (a, b) in p.iter().zip(q) {
                    assert!((a - b).abs() <= cut.off, "{p:?}, not {q:?}");
                }
            }
            assert!(cut.off < 1e-12, "{}", cut.off);
        }
        assert!(whole.over(&knots, [3.0, 4.0]).is_none(), "past its domain");
        assert!(whole
            .over(&[0.0, 1.0, 2.0, 1.0, 4.0, 5.0], [2.0, 3.0])
            .is_none());
    }
}
