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
//! A surface may have a crease in the box, a line two of its pieces meet in at an angle. The mean value
//! holds across it with `J` the hull of what each piece has for a derivative in its own part of the
//! box. An offset whose base has a crease jumps there: both sides of the equation part by the jump
//! `e` then, so `|Y e|` is added beside `|Y G(p)|`, as for a gap between the surfaces, and all common
//! points of the box in one plane are within the margin of `p`. They can be two then, one on either
//! side of the jump and up to the order of `|Y e|` apart. So a jump proves nothing unless it is next to
//! nothing beside the gap that the margin is for.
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

const OP: &str = "one_branch";

/// The least margin of a parameter against its size: the box must have an inside where the traces
/// are exact.
const LEAST_MARGIN: f64 = 1e-12;

/// The most a surface may jump in the box, as a share of the gap at the traces: two common points on
/// the two sides of such a jump lie within some thousandths of the margin of each other, which is one
/// point to every tolerance the traces are held to. The rounding of a line that is no crease is far
/// less.
///
/// Pinned by `two_curves_on_the_two_sides_of_a_jump_are_not_one`.
const JUMP_SHARE: f64 = 1e-3;

/// Two surfaces made ready for [`OneBranch::over`].
pub struct OneBranch<'d> {
    nets: [NetSurface<'d>; 2],
    /// How far the two together are from the nets they are enclosed by.
    residual: f64,
}

/// `[u0, u1], [v0, v1]` on a surface.
type Box2 = [[f64; 2]; 2];

/// `[S_u, S_v]` of a surface, enclosed over a box.
type Tangents = [V3<Ivl>; 2];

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
    /// A cancelled kernel, asked before the tangents are read and at each part of a box (#39522
    /// review). Pinned by `a_stopped_proof_says_so`.
    pub fn over(
        &self,
        k: &Kernel,
        boxes: [Box2; 2],
        (along, ends): (Vec3, [[f64; 2]; 2]),
        apart: f64,
    ) -> Result<bool> {
        if !share_a_plane(ends, round_up(apart + self.residual)) {
            return Ok(false);
        }
        let Some(([a, b], _)) = self.tangents(k, boxes)? else {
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
        let Some((tangents, jump)) = self.tangents(k, boxes)? else {
            return Ok(false);
        };
        if jump > JUMP_SHARE * apart {
            return Ok(false);
        }
        let strays = inverse.strays(tangents, along, margins);
        // (a jump leaves of the margin what the gap itself does not take)
        let miss = inverse.miss(round_up(apart + jump));
        let each = strays.into_iter().zip(miss).zip(margins);
        // (a NaN is no proof)
        Ok(each
            .into_iter()
            .all(|((strays, miss), m)| round_up(strays + miss) < m))
    }

    /// The widest gap, of `least` and four times that again and again up to `most`, for which
    /// [`Self::over`] proves the one curve as its `apart`: so it is proved wherever the surfaces are
    /// shown to be no farther than that from each other at the traces. `None` where it is not
    /// proved for `least`, or `least` is not more than zero: four times nothing is nothing.
    ///
    /// # Errors
    ///
    /// Those of [`Self::over`].
    pub fn widest(
        &self,
        k: &Kernel,
        boxes: [Box2; 2],
        along: (Vec3, [[f64; 2]; 2]),
        [least, most]: [f64; 2],
    ) -> Result<Option<f64>> {
        if !self.over(k, boxes, along, least)? {
            return Ok(None);
        }
        let mut widest = least;
        // (four times nought is nought: there is no next gap to ask for)
        while widest > 0.0 && 4.0 * widest <= most && self.over(k, boxes, along, 4.0 * widest)? {
            widest *= 4.0;
        }
        Ok(Some(widest))
    }

    /// `[S_u, S_v]` of either surface over its box, and how far the two jump at most on the lines in
    /// it; `None` where they are not enclosed.
    fn tangents(&self, k: &Kernel, boxes: [Box2; 2]) -> Result<Option<([Tangents; 2], f64)>> {
        let ([n1, n2], [b1, b2]) = (&self.nets, boxes);
        Ok(
            match (first_partials(k, n1, b1)?, first_partials(k, n2, b2)?) {
                (Some((a, on_a)), Some((b, on_b))) => {
                    // (two that jump nowhere: nought is no rounded sum, and no gap at all is needed)
                    let jump = on_a + on_b;
                    Some(([a, b], if jump > 0.0 { round_up(jump) } else { 0.0 }))
                }
                _ => None,
            },
        )
    }
}

/// `[S_u, S_v]` of a surface over a box, and how far it jumps at most on the lines in the box.
///
/// [`partials_over`] encloses an offset a little past a crease of its base by the piece before the
/// crease carried on, and gives how far that lies from the offset. That is no bound of the offset's
/// own derivative there, and the carried piece alone can meet the other surface once where the offset
/// meets it twice. So the box is cut at such lines, and each part is enclosed by its own piece.
///
/// Pinned by `two_curves_on_the_two_sides_of_a_crease_are_not_one`.
fn first_partials(k: &Kernel, net: &NetSurface, [u, v]: Box2) -> Result<Option<(Tangents, f64)>> {
    let [u, v] = [u, v].map(|[lo, hi]| Ivl { lo, hi });
    let first = |u: Ivl, v: Ivl| -> Result<Option<(Tangents, f64)>> {
        k.check_cancelled(OP)?;
        let found = partials_over(net, u, v, 1)?;
        Ok(found.map(|(p, slack)| ([p.at(1, 0), p.at(0, 1)], slack)))
    };
    let Some((whole, slack)) = first(u, v)? else {
        return Ok(None);
    };
    // (before the knots are read: a box of many simple knots has no line to find)
    if slack <= 0.0 {
        return Ok(Some((whole, 0.0)));
    }
    // (a box that ends on a line reaches the piece beyond)
    let with_end = |d: Ivl| Ivl {
        lo: d.lo,
        hi: round_up(d.hi),
    };
    let (across_u, across_v) = net.low_lines(with_end(u), with_end(v));
    if across_u.is_empty() && across_v.is_empty() {
        return Ok(Some((whole, 0.0)));
    }
    let cut = |d: Ivl, lines: Vec<f64>| {
        let ends = lines.iter().copied().chain([d.hi]);
        let starts = [d.lo].into_iter().chain(lines.iter().copied());
        let each = starts.zip(ends).map(|(lo, hi)| Ivl { lo, hi });
        each.collect::<Vec<Ivl>>()
    };
    let within = |d: Ivl, net: Ivl| Ivl {
        lo: d.lo.max(net.lo),
        hi: d.hi.min(net.hi),
    };
    let (net_u, net_v) = net.domain();
    let (us, vs) = (cut(u, across_u), cut(v, across_v));
    let (mut all, mut jump) = (None::<Tangents>, 0.0_f64);
    for &u in &us {
        for &v in &vs {
            let Some((part, slack)) = first(u, v)? else {
                return Ok(None);
            };
            all = Some(match all {
                None => part,
                Some([a, b]) => {
                    let [c, d] = part;
                    [hull(a, c), hull(b, d)]
                }
            });
            // (past an end of its net a surface counts as carried on: what that adds is no jump)
            let (in_u, in_v) = (within(u, net_u), within(v, net_v));
            let slack = if slack <= 0.0 || in_u.lo > in_u.hi || in_v.lo > in_v.hi {
                0.0
            } else if in_u == u && in_v == v {
                slack
            } else {
                match first(in_u, in_v)? {
                    Some((_, slack)) => slack,
                    None => return Ok(None),
                }
            };
            if slack > 0.0 {
                jump = round_up(jump + slack);
            }
        }
    }
    Ok(all.map(|all| (all, jump)))
}

fn hull(a: V3<Ivl>, b: V3<Ivl>) -> V3<Ivl> {
    V3 {
        x: a.x.hull(b.x),
        y: a.y.hull(b.y),
        z: a.z.hull(b.z),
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
        both.over(k, [[[0.4, 0.6], y]; 2], (ALONG_X, [[0.4, 0.6]; 2]), apart)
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

    /// (#39522 review) A kernel cancelled after the surfaces were made ready stops the proof with that
    /// error, which used to go on to its answer.
    #[test]
    fn a_stopped_proof_says_so() {
        let (k, mut stopped) = (Kernel::default(), Kernel::default());
        let (flat, tilted) = (sheet([0.0; 3]), sheet([-0.05, 0.1, 0.0]));
        let at = [Point2::new(0.5, 0.5)];
        let both = OneBranch::of(&k, [&flat, &tilted], [&at, &at]);
        let both = both.unwrap().unwrap();
        stopped.set_cancel_token(crate::kernel::CancelToken::after_polls(1));
        let boxes = [[[0.4, 0.6], [0.45, 0.55]]; 2];
        let told = both.over(&stopped, boxes, (ALONG_X, [[0.4, 0.6]; 2]), 1e-6);
        assert!(told.is_err_and(|e| e.is_cancelled()));
    }

    /// (#40645 review) The widest gap from nought on is nought: four times it is no wider, and the
    /// search ends there. From a gap above nought it goes on.
    #[test]
    fn the_widest_gap_from_nought_ends() {
        let k = Kernel::default();
        let (flat, tilted) = (sheet([0.0; 3]), sheet([-0.05, 0.1, 0.0]));
        let at = [Point2::new(0.5, 0.5)];
        let both = OneBranch::of(&k, [&flat, &tilted], [&at, &at]);
        let both = both.unwrap().unwrap();
        let widest = |least: f64| {
            let boxes = [[[0.4, 0.6], [0.45, 0.55]]; 2];
            both.widest(&k, boxes, (ALONG_X, [[0.4, 0.6]; 2]), [least, 1.0])
                .unwrap()
        };
        assert_eq!(widest(0.0), Some(0.0));
        assert!(widest(1e-6).is_some_and(|w| w > 1e-6));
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

    /// `z = a + b y` below `y = 0` and `z = a + c y` above it over `(x, y)` in `[0, 1] x [-1, 1]`: one
    /// net, its middle line a double knot; offset by `d`.
    fn creased(k: &Kernel, [a, b, c]: [f64; 3], d: f64) -> Surface {
        let height = [a - b, a - 0.5 * b, a, a + 0.5 * c, a + c];
        let net = [0.0, 0.5, 1.0].map(|x| {
            let row = height.iter().zip([-1.0, -0.5, 0.0, 0.5, 1.0]);
            row.map(|(z, y)| CPoint::new(x, y, *z, NOW)).collect()
        });
        let u = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let v = vec![-1.0, -1.0, -1.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let net = crate::nurbs::srf_basic::Surface::new(net.to_vec(), 2, 2, u, v).unwrap();
        let base = Surface::from(BSplineSurface::from_nurb(net, false));
        Surface::from(OffsetSurface::new(k, d, base, true, 0).unwrap())
    }

    /// #34749 review: a surface with a crease meets a plane once on either side of it, 0.126 apart: an
    /// offset by nothing of `z = -y / 128 - 1/1024` below `y = 0` and of `z = y - 1/1024` above meets
    /// `z = 0` at `y = -1/8` and at `y = 1/1024`. The box of both ends just past the crease. There the
    /// lower piece carried on stood for the upper one, and it meets the plane once.
    #[test]
    fn two_curves_on_the_two_sides_of_a_crease_are_not_one() {
        let k = Kernel::default();
        let bent = creased(&k, [-1.0 / 1024.0, -1.0 / 128.0, 1.0], 0.0);
        let flat = creased(&k, [0.0; 3], 0.0);
        let traces = [-0.125, 1.0 / 1024.0];
        for traced in traces {
            let on = |s: &Surface| s.evaluate_point(&k, Point2::new(0.5, traced)).unwrap();
            assert!(on(&bent).distance(on(&flat)) < 1e-15, "{traced}");
        }
        assert!(!one(&k, &flat, &bent, traces, 1e-9));
        assert!(!one(&k, &bent, &flat, traces, 1e-9));
        // (the box of either one alone)
        assert!(one(&k, &flat, &bent, [-0.13, -0.12], 1e-9));
        assert!(one(&k, &flat, &bent, [0.0009, 0.001], 1e-9));
    }

    /// #34749 review: a line of a net that is no crease, as where a surface was run on past its end, is
    /// no reason to keep two traces; nor is a crease the curve runs through once, with slopes of 1/2
    /// and 1. An offset by 1/4 of that one jumps at the crease by some 0.08, more than the traces are
    /// known to: it proves nothing.
    #[test]
    fn a_curve_across_a_line_of_a_net_is_one_unless_the_surface_jumps() {
        let k = Kernel::default();
        let flat = creased(&k, [0.0; 3], 0.0);
        let across = [-0.05, 0.05];
        assert!(one(
            &k,
            &flat,
            &creased(&k, [0.0, 0.1, 0.1], 0.0),
            across,
            1e-9
        ));
        let raised = creased(&k, [0.0; 3], 0.25);
        let run_on = creased(&k, [0.0, 0.1, 0.1], 0.25);
        assert!(one(&k, &raised, &run_on, across, 1e-9));
        assert!(one(
            &k,
            &flat,
            &creased(&k, [0.0, 0.5, 1.0], 0.0),
            across,
            1e-9
        ));
        let jumps = creased(&k, [0.0, 0.5, 1.0], 0.25);
        assert!(!one(&k, &raised, &jumps, across, 1e-9));
    }

    /// #34749 review: an offset jumps at a crease of its base, and may meet the other surface once on
    /// either side of the jump. The one here, by 1/64 of slopes of 0.8 and 1, meets the plane at
    /// `y = -0.010481` and at `y = -0.010472`. With a gap of 0.02 at the traces, twice what bounds the
    /// jump, the two were taken for one.
    #[test]
    fn two_curves_on_the_two_sides_of_a_jump_are_not_one() {
        let k = Kernel::default();
        let (a, d) = (0.004, 1.0 / 64.0);
        let raised = creased(&k, [0.0; 3], d);
        let jumps = creased(&k, [a, 0.8, 1.0], d);
        // at the base's `y` the offset lies `d (1 - cos)` lower than over a flat one, and `d sin` back
        let traces = [0.8_f64, 1.0].map(|slope| {
            let long = (1.0 + slope * slope).sqrt();
            let y = (d * (1.0 - 1.0 / long) - a) / slope;
            (y, y - d * slope / long)
        });
        for (y, back) in traces {
            let p = jumps.evaluate_point(&k, Point2::new(0.5, y)).unwrap();
            let q = raised.evaluate_point(&k, Point2::new(0.5, back)).unwrap();
            assert!(p.distance(q) < 1e-15, "{y}");
        }
        let [(below, p), (above, q)] = traces;
        assert!(below < -5e-4 && above > 5e-4 && q - p > 8e-6, "{traces:?}");
        for apart in [1e-9, 0.01, 0.02] {
            assert!(!one(&k, &raised, &jumps, [p, above], apart), "{apart}");
            assert!(!one(&k, &jumps, &raised, [p, above], apart), "{apart}");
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
            both.over(&k, boxes, (ALONG_X, ends), 1e-3).unwrap()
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
