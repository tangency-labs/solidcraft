//! A proof that two surfaces meet in one curve only over a part of each (not upstream,
//! solidcraft#34749 review): what tells two traces of one branch of an intersection from two
//! branches that lie close together. How near the surfaces are to each other between the two says
//! nothing of it: `z = 0` and `z = (y^2 - a^2) / 100` stay within `a^2 / 100` of each other between
//! their two branches `y = ±a`.
//!
//! Take a direction `T`, along the traces, and the planes square to it. A common point of the
//! surfaces `S1` and `S2` in the plane `T . x = c` is a zero `(u1, v1, u2, v2)` of
//!
//! `G = (S1(u1, v1) - S2(u2, v2), T . S1(u1, v1) - c)`,
//!
//! four numbers of four. Its determinant is `T . (n1 x n2)`, with `n = S_u x S_v`: it is off zero
//! where the surfaces cross at an angle and their curve runs through the plane. Let `J` be the
//! enclosure of the derivative of `G` over a box, `Y` the inverse of a matrix in the middle of it,
//! `A = |1 - Y J|`, and `m > 0` one margin for each parameter. If `A m < m`, then `G` has at most
//! one zero in the box: for two of them `x - x' = (1 - Y J') (x - x')` with `J'` in `J`, as the box
//! is convex, so `|x - x'| <= A |x - x'|`, and `A`, whose norm weighted by `m` is under 1, leaves
//! nothing but zero. If moreover `|Y G(p)| + A m < m` for a point `p` that lies the margin inside
//! the box, the zero is there, no farther than the margin from `p` (the operator of Krawczyk, 1969:
//! `x - Y G(x)` maps the box of that margin about `p` into itself).
//!
//! `J` holds no `c`, so one box speaks for all the planes that cut the traces: in each plane that a
//! point of a trace lies in, the one common point of the box is within the margin of that point, on
//! the trace's whole stretch, its ends included. It moves along with the plane without a break, as
//! `G` has an inverse all over the box, so the planes a trace runs through give one piece of curve.
//! That it is the same piece for both traces takes one plane more: one that both run through. There
//! the box has one common point, and it is both traces'. Two traces of one box that share no plane
//! are not told: between the two the curve may leave the box.

use crate::blend::fillet_section::interval::{round_up, Ivl};
use crate::blend::fillet_section::series::V3;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point2, Vec3};
use crate::query::curve_surface_gap::{bisection_residual, NetSurface};
use crate::query::seam_bound::partials_over;
use crate::surface::surface::Surface;

/// The least margin of a parameter against its size: the box must have an inside where the traces
/// are exact.
const LEAST_MARGIN: f64 = 1e-12;

/// Two surfaces made ready for [`OneBranch::over`].
pub struct OneBranch<'d> {
    nets: [NetSurface<'d>; 2],
    /// How far the two together are from the nets they are enclosed by.
    residual: f64,
}

/// `[u0, u1], [v0, v1]` on a surface.
type Box2 = [[f64; 2]; 2];

impl OneBranch<'_> {
    /// The two surfaces made ready; `probes` hold parameters their nets are compared with them at.
    /// `None` where one is neither its exact net nor the exact offset of one.
    ///
    /// # Errors
    ///
    /// Those of reading the surfaces' nets, and a cancelled kernel.
    pub fn of(
        k: &Kernel,
        [s1, s2]: [&Surface; 2],
        [p1, p2]: [&[Point2]; 2],
    ) -> Result<Option<Self>> {
        let made = |s: &Surface, p: &[Point2]| -> Result<_> {
            let Some(net) = NetSurface::of_exact(k, s, p)? else {
                return Ok(None);
            };
            Ok(bisection_residual(k, s, &net, None)?.map(|off| (net, off)))
        };
        let (Some((n1, r1)), Some((n2, r2))) = (made(s1, p1)?, made(s2, p2)?) else {
            return Ok(None);
        };
        Ok(Some(Self {
            nets: [n1, n2],
            residual: round_up(r1 + r2),
        }))
    }

    /// Whether the traces whose parameters lie in `boxes`, one box on either surface, are proved to
    /// follow one curve common to the two surfaces (module docs). At a point of a trace the
    /// surfaces, each at its own parameters there, are no farther than `apart` from each other, nor
    /// is the point of the trace from either. `along` is a unit vector the traces run in, and `ends`
    /// how far along it the two ends of each trace lie.
    ///
    /// Past the end of its net a surface counts as carried on by its last pieces.
    ///
    /// # Errors
    ///
    /// A cancelled kernel.
    pub fn over(
        &self,
        boxes: [Box2; 2],
        (along, ends): (Vec3, [[f64; 2]; 2]),
        apart: f64,
    ) -> Result<bool> {
        if !share_a_plane(ends, round_up(apart + self.residual)) {
            return Ok(false);
        }
        let Some([a, b]) = self.tangents(boxes)? else {
            return Ok(false);
        };
        let Some(inverse) = Inverse::of([a, b].map(|t| t.map(middle)), along) else {
            return Ok(false);
        };
        // (the residual of the nets counts at each end)
        let apart = round_up(apart + self.residual);
        let miss = inverse.miss(apart);
        let sizes = boxes
            .as_flattened()
            .iter()
            .map(|[lo, hi]| lo.abs().max(hi.abs()));
        let mut margins = [0.0_f64; 4];
        for ((m, miss), size) in margins.iter_mut().zip(miss).zip(sizes) {
            *m = round_up(2.0 * miss + LEAST_MARGIN * (1.0 + size));
        }
        let [mu, mv, mu2, mv2] = margins;
        let [[u, v], [u2, v2]] = boxes;
        let grown = |[lo, hi]: [f64; 2], by: f64| {
            let by = Ivl { lo: -by, hi: by };
            let (from, to) = (Ivl::from(lo) + by, Ivl::from(hi) + by);
            [from.lo, to.hi]
        };
        let boxes = [
            [grown(u, mu), grown(v, mv)],
            [grown(u2, mu2), grown(v2, mv2)],
        ];
        let Some(tangents) = self.tangents(boxes)? else {
            return Ok(false);
        };
        let strays = inverse.strays(tangents, along, margins);
        let each = strays.into_iter().zip(miss).zip(margins);
        // (a NaN is no proof)
        Ok(each
            .into_iter()
            .all(|((strays, miss), m)| round_up(strays + miss) < m))
    }

    /// `[S_u, S_v]` of either surface over its box; `None` where they are not enclosed.
    fn tangents(&self, boxes: [Box2; 2]) -> Result<Option<[[V3<Ivl>; 2]; 2]>> {
        let over = |net: &NetSurface, [u, v]: Box2| -> Result<Option<[V3<Ivl>; 2]>> {
            let [u, v] = [u, v].map(|[lo, hi]| Ivl { lo, hi });
            let found = partials_over(net, u, v, 1)?;
            Ok(found.map(|(p, _)| [p.at(1, 0), p.at(0, 1)]))
        };
        let ([n1, n2], [b1, b2]) = (&self.nets, boxes);
        Ok(match (over(n1, b1)?, over(n2, b2)?) {
            (Some(a), Some(b)) => Some([a, b]),
            _ => None,
        })
    }
}

/// Whether one plane is run through by both traces, whose ends lie at `ends` along its normal, each
/// end known to `apart`: by continuity a trace runs through every plane between its two ends.
fn share_a_plane([a, b]: [[f64; 2]; 2], apart: f64) -> bool {
    let range = |[from, to]: [f64; 2]| [from.min(to), from.max(to)];
    let ([a0, a1], [b0, b1]) = (range(a), range(b));
    let (from, to) = (a0.max(b0), a1.min(b1));
    let size = [a0, a1, b0, b1]
        .into_iter()
        .fold(0.0_f64, |m, x| m.max(x.abs()));
    // (a coordinate along a unit vector is the sum of three products, each rounded)
    to - from > round_up(2.0 * apart + 16.0 * f64::EPSILON * size)
}

fn middle(v: V3<Ivl>) -> Vec3 {
    Vec3::new(v.x.mid(), v.y.mid(), v.z.mid())
}

/// The inverse of a derivative of `G`, as its four columns.
struct Inverse([[f64; 4]; 4]);

impl Inverse {
    /// That for the tangents `[S_u, S_v]` of either surface; `None` where `G` is singular.
    ///
    /// `S1_u a + S1_v b = X` and `S2_u c + S2_v d = X - r` for the right hand side `(r, q)`: so `X`
    /// lies on three planes, `n1 . X = 0`, `n2 . X = n2 . r` and `T . X = q`.
    fn of([[u1, v1], [u2, v2]]: [[Vec3; 2]; 2], along: Vec3) -> Option<Self> {
        let (n1, n2) = (u1.cross(v1), u2.cross(v2));
        let line = n1.cross(n2);
        let det = along.dot(line);
        let within = |x: Vec3, u: Vec3, v: Vec3, n: Vec3| {
            let long = n.dot(n);
            [x.cross(v).dot(n) / long, u.cross(x).dot(n) / long]
        };
        let column = |r: Vec3, q: f64| {
            let x = (line * q + along.cross(n1) * n2.dot(r)) * (1.0 / det);
            let ([a, b], [c, d]) = (within(x, u1, v1, n1), within(x - r, u2, v2, n2));
            [a, b, c, d]
        };
        let unit = |x, y, z| column(Vec3::new(x, y, z), 0.0);
        let each = [
            unit(1.0, 0.0, 0.0),
            unit(0.0, 1.0, 0.0),
            unit(0.0, 0.0, 1.0),
            column(Vec3::ZERO, 1.0),
        ];
        each.as_flattened()
            .iter()
            .all(|x| x.is_finite())
            .then_some(Self(each))
    }

    /// The most it makes of a gap of `apart` between the two surfaces in the trace's own plane.
    fn miss(&self, apart: f64) -> [f64; 4] {
        let Self([x, y, z, _]) = self;
        let mut out = [0.0_f64; 4];
        for (((out, x), y), z) in out.iter_mut().zip(x).zip(y).zip(z) {
            let [x, y, z] = [*x, *y, *z].map(Ivl::from);
            // (the length of a row times that of the gap)
            *out = ((x * x + y * y + z * z).sqrt() * Ivl::from(apart)).hi;
        }
        out
    }

    /// `|1 - Y J| m` for the tangents `[S_u, S_v]` of either surface over a box.
    fn strays(
        &self,
        [[u1, v1], [u2, v2]]: [[V3<Ivl>; 2]; 2],
        along: Vec3,
        m: [f64; 4],
    ) -> [f64; 4] {
        let zero = Ivl::from(0.0);
        let on = |s: V3<Ivl>| {
            let Vec3 { x, y, z } = along;
            s.x * Ivl::from(x) + s.y * Ivl::from(y) + s.z * Ivl::from(z)
        };
        let less = |s: V3<Ivl>| [zero - s.x, zero - s.y, zero - s.z, zero];
        let columns = [
            [u1.x, u1.y, u1.z, on(u1)],
            [v1.x, v1.y, v1.z, on(v1)],
            less(u2),
            less(v2),
        ];
        let mut out = [zero; 4];
        for (l, (column, m)) in columns.into_iter().zip(m).enumerate() {
            let mut product = [zero; 4];
            for (y, j) in self.0.iter().zip(column) {
                for (p, y) in product.iter_mut().zip(y) {
                    *p = *p + Ivl::from(*y) * j;
                }
            }
            for (i, (out, p)) in out.iter_mut().zip(product).enumerate() {
                let one = Ivl::from(if i == l { 1.0 } else { 0.0 });
                *out = *out + Ivl::from((one - p).mag()) * Ivl::from(m);
            }
        }
        out.map(|x| x.hi)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::surface::offset_surface::OffsetSurface;

    /// `z = a + b y + c y^2` over `(x, y)` in `[0, 1]^2`.
    fn sheet([a, b, c]: [f64; 3]) -> Surface {
        let height = [a, a + 0.5 * b, a + b + c];
        let net: Vec<Vec<CPoint>> = [0.0, 0.5, 1.0]
            .map(|x| {
                let row = height.iter().zip([0.0, 0.5, 1.0]);
                row.map(|(z, y)| CPoint::new(x, y, *z, NOW)).collect()
            })
            .to_vec();
        let knots = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        Surface::from(BSplineSurface::from_data(2, 2, 2, 2, 5, 5, &net, &knots, &knots).unwrap())
    }

    const ALONG_X: Vec3 = Vec3::new(1.0, 0.0, 0.0);

    fn one(k: &Kernel, a: &Surface, b: &Surface, y: [f64; 2], apart: f64) -> bool {
        let at = [Point2::new(0.5, 0.5)];
        let both = OneBranch::of(k, [a, b], [&at, &at]).unwrap().unwrap();
        both.over([[[0.4, 0.6], y]; 2], (ALONG_X, [[0.4, 0.6]; 2]), apart)
            .unwrap()
    }

    /// #34749 review: planes that cross at a slope of 0.1, or of 0.001, have one curve in common,
    /// whatever the two traces' box, while the gap at the traces lets them lie in it. A gap that
    /// puts the curve out of any box about them, or a slope of nothing, proves nothing.
    #[test]
    fn two_planes_that_cross_meet_in_one_curve() {
        let k = Kernel::default();
        let flat = sheet([0.0; 3]);
        for slope in [0.1, 0.001] {
            let tilted = sheet([-0.5 * slope, slope, 0.0]);
            assert!(
                one(&k, &flat, &tilted, [0.45, 0.55], 0.01 * slope),
                "{slope}"
            );
        }
        assert!(!one(&k, &flat, &flat, [0.45, 0.55], 0.0));
    }

    /// #34749 review: the surface `z = ((y - 1/2)^2 - a^2) / 100` lies within `a^2 / 100` of the
    /// plane between the two curves it meets it in, 1e-4 for `a = 0.1`. They stay two, however
    /// near; each alone, in a box that ends before the middle, is one. So do the offsets of the two
    /// surfaces by the same distance.
    #[test]
    fn two_curves_close_together_are_not_one() {
        let k = Kernel::default();
        for a in [0.1, 0.001] {
            let bowl = || sheet([0.01 * (0.25 - a * a), -0.01, 0.01]);
            let up = |s: Surface| Surface::from(OffsetSurface::new(&k, 0.25, s, true, 0).unwrap());
            for (flat, bowl) in [(sheet([0.0; 3]), bowl()), (up(sheet([0.0; 3])), up(bowl()))] {
                assert!(!one(&k, &flat, &bowl, [0.5 - a, 0.5 + a], 0.0), "{a}");
                assert!(!one(&k, &flat, &bowl, [0.5 - a, 0.5], 0.0), "{a}");
                let beside = [0.5 + 0.9 * a, 0.5 + 1.1 * a];
                assert!(one(&k, &flat, &bowl, beside, 1e-9 * a), "{a}");
            }
        }
    }

    /// #34749 review: at the ends of two stretches. In each plane the box holds one common point at
    /// most, but between two traces that no plane runs through both of, the curve may leave the box
    /// and come back: they are not told to be one, nor are two whose ends only touch, by no more than
    /// the ends are known to. With a plane in common they are, whichever way each runs.
    #[test]
    fn two_traces_without_a_section_in_common_are_not_one() {
        let k = Kernel::default();
        let (flat, tilted) = (sheet([0.0; 3]), sheet([-0.05, 0.1, 0.0]));
        let at = [Point2::new(0.5, 0.5)];
        let both = OneBranch::of(&k, [&flat, &tilted], [&at, &at])
            .unwrap()
            .unwrap();
        let told = |ends: [[f64; 2]; 2]| {
            let boxes = [[[0.2, 0.8], [0.45, 0.55]]; 2];
            both.over(boxes, (ALONG_X, ends), 1e-3).unwrap()
        };
        assert!(told([[0.2, 0.5], [0.49, 0.8]]));
        assert!(told([[0.5, 0.2], [0.49, 0.8]]));
        assert!(told([[0.2, 0.8], [0.2, 0.8]]));
        // (each end is known to 1e-3)
        assert!(!told([[0.2, 0.5], [0.499, 0.8]]));
        assert!(!told([[0.2, 0.5], [0.5, 0.8]]));
        assert!(!told([[0.2, 0.4], [0.6, 0.8]]));
    }
}
