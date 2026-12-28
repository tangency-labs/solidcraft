//! Not upstream: whether a plane curve bends somewhere about a centre within a distance of it
//! ([`Curve::bends_within`]), decided on Bernstein coefficients, not at sample points.
//!
//! On one Bezier piece the curve is `X / W` in the plane's two axes, and its hodograph `V / W^2`
//! with `V = X' W - X W'` ([`bspline_pieces`]). The curvature to the left is then
//! `(V x V') W^2 / |V|^3`, so with `T = (V x V') W^2` (the other sign for the right) the piece
//! bends about a centre within `d` where `T > 0` and `G = |V|^6 - d^2 T^2 <= 0`. Both are
//! polynomials: a piece all of whose coefficients of `T` are at most 0, or of `G` more than 0, does
//! so nowhere; a piece's end coefficients are the values there, and tell where it does. A piece
//! that is told neither way is halved. The coefficients close on the polynomial as the square of
//! the piece's width, and are exact on a circle's arc, where `G` is a constant times `|V|^6`.
//!
//! Each coefficient carries the bound on its rounding ([`Bern`]). Not counted: the plane's axes,
//! square to one another and to its normal to a few roundings, which turn the curvature by as
//! small a part of itself.
//!
//! [`crate::nurbs::certificate::turns_within`] asks the same of a growth's distance, and takes
//! a curve it cannot tell for one that folds. Here the distance the fold starts at is named, to a
//! ten millionth part, so the bend is told that near it: `G` is one polynomial, not bounds on
//! the turn and the speed apart, which close on it only as the piece's width.

use super::{binom, bspline_pieces, projected, Bern, MAX_DEPTH, MAX_NODES};
use crate::curve::curve::p2::{Curve, CurveKind};
use crate::error::{Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::math::gamma;

const OP: &str = "curve::curve::turning::bends_within";

/// `n choose k` for the degrees of a product (past what [`binom`] holds exactly), within
/// `gamma(2 n)`.
fn choose(n: usize, k: usize) -> f64 {
    if n <= 64 {
        return binom(n, k);
    }
    #[allow(clippy::cast_precision_loss)] // a few hundred
    (0..k.min(n.saturating_sub(k))).fold(1.0, |c, i| c * (n - i) as f64 / (i as f64 + 1.0))
}

impl Bern {
    fn degree(&self) -> usize {
        self.v.len().saturating_sub(1)
    }

    /// 1, as a polynomial of `degree`: a product with it is the other one raised by it.
    fn one(degree: usize) -> Self {
        Self {
            v: vec![1.0; degree + 1],
            e: vec![0.0; degree + 1],
        }
    }

    /// The product: `c_m = sum C(p, i) C(q, m - i) / C(p + q, m) a_i b_(m - i)`, the weights
    /// adding up to 1. Each term has the two factors' errors, the three binomials' rounding and
    /// three operations, and the sum at most `p + q` more.
    fn times(&self, other: &Self) -> Self {
        let (p, q) = (self.degree(), other.degree());
        let g = gamma(8 * (p + q) + 8);
        let mut out = Self {
            v: Vec::new(),
            e: Vec::new(),
        };
        for m in 0..=p + q {
            let (mut sum, mut size, mut off) = (0.0_f64, 0.0_f64, 0.0_f64);
            let of = choose(p + q, m);
            for (i, (a, ea)) in self.v.iter().zip(&self.e).enumerate().take(m + 1) {
                let j = m - i;
                let (Some(b), Some(eb)) = (other.v.get(j), other.e.get(j)) else {
                    continue;
                };
                let f = choose(p, i) * choose(q, j) / of;
                sum += f * a * b;
                size += f * (a * b).abs();
                off += f * (a.abs() * eb + b.abs() * ea + ea * eb);
            }
            out.v.push(sum);
            out.e.push((g * size + off) * (1.0 + g));
        }
        out
    }

    /// `self + f * other`, of one degree.
    fn plus(&self, f: f64, other: &Self) -> Self {
        let mut out = Self {
            v: Vec::new(),
            e: Vec::new(),
        };
        for ((a, ea), (b, eb)) in self.v.iter().zip(&self.e).zip(other.v.iter().zip(&other.e)) {
            let b = f * b;
            out.v.push(a + b);
            out.e
                .push((ea + f.abs() * eb + gamma(2) * (a.abs() + b.abs())) * (1.0 + gamma(6)));
        }
        out
    }

    /// `f * self`.
    fn scaled(&self, f: f64) -> Self {
        Self {
            v: self.v.iter().map(|v| f * v).collect(),
            e: self
                .v
                .iter()
                .zip(&self.e)
                .map(|(v, e)| (f.abs() * e + gamma(1) * (f * v).abs()) * (1.0 + gamma(4)))
                .collect(),
        }
    }

    /// The derivative by `s`.
    fn slope(&self) -> Self {
        #[allow(clippy::cast_precision_loss)] // a few dozen
        let q = self.degree() as f64;
        let steps = self.v.iter().zip(self.v.iter().skip(1));
        let errors = self.e.iter().zip(self.e.iter().skip(1));
        Self {
            v: steps.clone().map(|(a, b)| q * (b - a)).collect(),
            e: steps
                .zip(errors)
                .map(|((a, b), (ea, eb))| {
                    (q * (ea + eb) + gamma(2) * (q * (b - a)).abs()) * (1.0 + gamma(4))
                })
                .collect(),
        }
    }

    /// The largest its values can be, whatever their sign.
    fn most(&self) -> f64 {
        self.v
            .iter()
            .zip(&self.e)
            .fold(0.0, |m, (v, e)| m.max(v.abs() + e))
    }

    /// Proved more than 0 all over.
    fn above_zero(&self) -> bool {
        self.v.iter().zip(&self.e).all(|(v, e)| v - e > 0.0)
    }

    /// Proved at most 0 all over.
    fn at_most_zero(&self) -> bool {
        self.v.iter().zip(&self.e).all(|(v, e)| v + e <= 0.0)
    }
}

/// What is asked of one Bezier piece (module docs), and its hodograph for its length.
struct Asked {
    toward: Bern,
    gap: Bern,
    hodograph: [Bern; 2],
    /// What the hodograph's largest value is at most multiplied by for the curve's speed.
    scale: f64,
    depth: usize,
}

impl Asked {
    /// Whether it bends about a centre within the distance at an end: `T` proved more than 0 and
    /// `G` not. (Within the rounding of the distance it is taken to.)
    fn at_an_end(&self) -> bool {
        let last = self.gap.degree();
        let turn = self.toward.degree();
        [(0, 0), (turn, last)].into_iter().any(|(t, g)| {
            let of = |b: &Bern, i: usize| b.v.get(i).copied().zip(b.e.get(i).copied());
            match (of(&self.toward, t), of(&self.gap, g)) {
                (Some((t, et)), Some((g, eg))) => t - et > 0.0 && g <= eg,
                _ => false,
            }
        })
    }

    fn halved(&self) -> [Self; 2] {
        let (t0, t1) = self.toward.halve();
        let (g0, g1) = self.gap.halve();
        let [x, y] = &self.hodograph;
        let ((x0, x1), (y0, y1)) = (x.halve(), y.halve());
        let (scale, depth) = (self.scale, self.depth + 1);
        [(t0, g0, x0, y0), (t1, g1, x1, y1)].map(|(toward, gap, x, y)| Self {
            toward,
            gap,
            hodograph: [x, y],
            scale,
            depth,
        })
    }
}

impl Curve {
    /// Whether this plane curve over `ivl` bends, somewhere, about a centre within `distance` of
    /// it on one side: its left as seen from `normal`, the plane's, or its right (module docs).
    /// There its offset by the distance to that side runs against it. A stretch no longer than
    /// `short` that is still told neither way (it stops there, as at two poles in one place) is
    /// passed over. A line bends nowhere.
    ///
    /// # Errors
    ///
    /// `Unsupported` for a kind of curve that is no B-spline; `InvalidInput` for a normal of no
    /// length and for data that is not finite; `NotConverged` where a piece is told neither way
    /// after [`MAX_DEPTH`] halvings or [`MAX_NODES`] pieces; a cancellation.
    pub(crate) fn bends_within(
        &self,
        k: &Kernel,
        ivl: &Extent1d,
        normal: Vec3,
        left: bool,
        distance: f64,
        short: f64,
    ) -> Result<bool> {
        if matches!(self.kind(), CurveKind::Line(_)) {
            return Ok(false);
        }
        let mut c = self.copy(k)?;
        let own = c.natural_interval();
        if ivl.min() > own.min() || ivl.max() < own.max() {
            let mut span = *ivl;
            c.trim(k, &mut span, TrimMode::Silent)?;
        }
        let spline = c.bspline_part(k)?.ok_or(SolidError::Unsupported {
            operation: OP,
            reason: "a curve with no B-spline form",
        })?;
        let nl = spline
            .nurb
            .as_ref()
            .ok_or_else(|| SolidError::invalid_input(OP, "the spline has no control points"))?;
        let n = normal
            .unitize()
            .map_err(|_| SolidError::invalid_input(OP, "a plane without a normal"))?;
        // the axis farthest from the normal, made square to it
        let aside = [
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ]
        .into_iter()
        .min_by(|a, b| a.dot(n).abs().total_cmp(&b.dot(n).abs()))
        .unwrap_or(n);
        let across = aside
            .cross(n)
            .unitize()
            .map_err(|_| SolidError::invalid_input(OP, "a plane without a normal"))?;
        let up = n.cross(across);
        let first = c.evaluate_point(k, c.natural_interval().min())?;
        let along = |axis: Vec3| bspline_pieces(nl, None, |p| Some(projected(p, first, axis)));
        // (none: the curve does not move that way at all, and runs straight or stays in a point)
        let (Some(xs), Some(ys)) = (along(across)?, along(up)?) else {
            return Ok(false);
        };
        let not_finite = || SolidError::invalid_input(OP, "a curve's data not finite");
        let mut stack: Vec<Asked> = Vec::new();
        for (x, y) in xs.iter().zip(&ys) {
            k.check_real_cancelled(OP)?;
            // of one size, so no power of it overflows: the hodograph by its largest value and
            // the weight by its own, and the distance to match
            let size = x.num.most().max(y.num.most());
            let heavy = x.w.most();
            if size == 0.0 {
                continue;
            }
            if !(size.is_finite() && heavy.is_finite() && x.w_min > 0.0) {
                return Err(not_finite());
            }
            let v = [x.num.scaled(1.0 / size), y.num.scaled(1.0 / size)];
            let w = x.w.scaled(1.0 / heavy);
            let reach = distance * heavy * heavy / size;
            let [vx, vy] = &v;
            if vx.degree() == 0 {
                continue; // straight
            }
            let turn = vx.times(&vy.slope()).plus(-1.0, &vy.times(&vx.slope()));
            let turn = if left { turn } else { turn.scaled(-1.0) };
            let toward = turn.times(&w).times(&w);
            let pace = vx.times(vx).plus(1.0, &vy.times(vy));
            let pace = pace.times(&pace).times(&pace);
            let bent = toward.times(&toward).scaled(reach).scaled(reach);
            let bent = match pace.degree().checked_sub(bent.degree()) {
                Some(0) => bent,
                Some(more) => bent.times(&Bern::one(more)),
                None => return Err(not_finite()),
            };
            stack.push(Asked {
                toward,
                gap: pace.plus(-1.0, &bent),
                hodograph: v,
                scale: size / (x.w_min * x.w_min),
                depth: 0,
            });
        }
        let mut nodes = 0_usize;
        while let Some(piece) = stack.pop() {
            if !(piece.gap.is_finite() && piece.toward.is_finite()) {
                return Err(not_finite());
            }
            if piece.toward.at_most_zero() || piece.gap.above_zero() {
                continue;
            }
            if piece.at_an_end() {
                return Ok(true);
            }
            let [x, y] = &piece.hodograph;
            let width = 0.5_f64.powi(i32::try_from(piece.depth).unwrap_or(i32::MAX));
            if (x.most() + y.most()) * piece.scale * width <= short {
                continue;
            }
            nodes += 1;
            if piece.depth >= MAX_DEPTH || nodes > MAX_NODES {
                return Err(SolidError::NotConverged {
                    operation: OP,
                    iterations: u32::try_from(nodes).unwrap_or(u32::MAX),
                });
            }
            if nodes & 255 == 0 {
                k.check_real_cancelled(OP)?;
            }
            stack.extend(piece.halved());
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::Point3;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::math::CPoint;
    use crate::primitive::api_curves::create_arc;

    const UP: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    /// The Bezier curve on z = 0 of these points.
    fn bezier(net: &[[f64; 2]]) -> Curve {
        let degree = net.len() - 1;
        let points: Vec<CPoint> = net
            .iter()
            .map(|&[x, y]| CPoint {
                x,
                y,
                z: 0.0,
                w: crate::nurbs::math::NOW,
            })
            .collect();
        let mut knots = vec![0.0; degree + 1];
        knots.extend(vec![1.0; degree + 1]);
        let last = knots.len() - 1;
        Curve::from(BSplineCurve::from_data(3, degree, last, degree, &points, &knots).unwrap())
    }

    fn within(c: &Curve, normal: Vec3, left: bool, d: f64) -> bool {
        let k = Kernel::default();
        c.bends_within(&k, &c.natural_interval(), normal, left, d, 1e-9)
            .unwrap()
    }

    /// `x = 10 t`, `y = 25000 t^4 - 7000 t^3 + 595 t^2 - 9.9 t` over [0, 1]. At t = 0.01 y' is 0.1 -
    /// 2.1 + 11.9 - 9.9 = 0 and y'' is 30 - 420 + 1190 = 800, so it bends to the left by 800 / 10^2 =
    /// 8 there: about a centre 0.125 off. It has a second, lower peak in the same quarter of its
    /// span, which a search for one peak closes on. And the curve of degree 5 with y at 7, 9, -4, 4, 7,
    /// -7 on x = t, whose curvature 23.846 at t = 0.53 has its centre 0.041936 off.
    #[test]
    fn a_peak_of_the_bend_beside_a_lower_one_is_told() {
        // its poles: b_k = the sum over i of C(k, i) / C(4, i) times the power coefficient i
        let c = bezier(&[
            [0.0, 0.0],
            [2.5, -2.475],
            [5.0, -4.95 + 595.0 / 6.0],
            [7.5, -7.425 + 297.5 - 1750.0],
            [10.0, -9.9 + 595.0 - 7000.0 + 25000.0],
        ]);
        assert!(within(&c, UP, true, 0.2) && within(&c, UP, true, 0.1251));
        let c = bezier(&[
            [0.0, 7.0],
            [0.2, 9.0],
            [0.4, -4.0],
            [0.6, 4.0],
            [0.8, 7.0],
            [1.0, -7.0],
        ]);
        assert!(within(&c, UP, true, 0.075) && within(&c, UP, true, 0.04194));
        assert!(!within(&c, UP, true, 0.0419));
    }

    /// The parabola `y = x^2 / 2` over [-4, 4] bends to its left, tightest at its vertex, about a
    /// centre 1 off; to its right nowhere. Seen from below its sides are the other way round.
    #[test]
    fn a_parabola_bends_about_one_off_its_vertex() {
        let c = bezier(&[[-4.0, 8.0], [0.0, -8.0], [4.0, 8.0]]);
        for (d, is) in [(1.0 - 1e-9, false), (1.0 + 1e-9, true), (50.0, true)] {
            assert_eq!(within(&c, UP, true, d), is, "{d}");
            assert_eq!(within(&c, -UP, false, d), is, "{d}, from below");
        }
        assert!(!within(&c, UP, false, 1e6));
    }

    /// An arc of radius 10 (its rational quarters) bends about its centre all along: 1e-9 short of
    /// it is told apart from it without halving to that width, and a straight spline, two of its
    /// poles in one place, bends nowhere.
    #[test]
    fn an_arc_bends_about_its_centre_and_a_straight_run_nowhere() {
        let c = Curve::from(create_arc(Point3::new(3.0, 4.0, 0.0), 10.0, 0.0, 270.0).unwrap());
        assert!(!within(&c, UP, true, 10.0 - 1e-8) && within(&c, UP, true, 10.0));
        assert!(!within(&c, UP, false, 1e6));
        let c = bezier(&[[0.0, 0.0], [0.0, 0.0], [3.0, 4.0], [6.0, 8.0]]);
        assert!(!within(&c, UP, true, 1e6) && !within(&c, UP, false, 1e6));
    }
}
