//! S1 of the one shell construction: each face's offset sheet, exact or certified.
//!
//! Upstream: none (not upstream; solidcore-native, tangency-labs/solidcore#2350 §1.1 and
//! §6 step 1; WR-718).
//!
//! | Rust                         | Upstream                                              |
//! |------------------------------|-------------------------------------------------------|
//! | [`SheetClass`], [`classify_radius`] | the three-way split of `OffsetCollapses` (§1.1) |
//! | [`certified_offset`]         | replaces `N_SrfOffset` in `ReplaceImplicitOffsets`    |
//! | [`certify_regular`]          | replaces `FaceuseOffset`'s self-intersection fold check |
//! | [`certify_regular_on`]       | the same over the face's own part of its box (#20961) |
//!
//! **The certified offset.** `O(u, v) = S(u, v) + d n(u, v)` of a (rational) B-spline
//! surface `S` is approximated by a bicubic B-spline `G` that interpolates exact points
//! of `O` at the Greville abscissae of its knots: `S`'s breakpoints (with the
//! multiplicity that keeps `G` as smooth as `n`), plus inserted knots. `G` is then
//! certified (Elber & Cohen 1991) on every Bezier patch of the common refinement, from
//! `S = P / w` and its homogeneous derivatives `A_u = P_u w - P w_u`, `A_v`, with
//! `D' = G w - P` (so `G - S = D' / w`), all exact Bernstein polynomials:
//!
//! * `e = |G - S|^2 - d^2`, bounded by the coefficients of `D'.D' - d^2 w^2` over `w^2`;
//! * the tangential part `tau` of `G - S`: `|tau|^2 = T / (|A_u x A_v|^2 w^2)` with
//!   `T = (A_v.A_v)(D'.A_u)^2 - 2 (A_u.A_v)(D'.A_u)(D'.A_v) + (A_u.A_u)(D'.A_v)^2`;
//! * `G - S` on the side `d` names: `sign(d) D'.(A_u x A_v) > 0`.
//!
//! Then `|G - O| <= |tau| + (|e| + |tau|^2) / |d|` at every parameter (with
//! `lambda = (G - S).n`: `lambda^2 = d^2 + e - |tau|^2` and `|lambda + d| >= |d|`). A patch
//! whose bound exceeds the tolerance is halved where that helps most, by a knot of `G`,
//! and `G` is interpolated again.
//!
//! **Regularity.** The offset is regular where `det(I - d W) > 0` (`W` the shape
//! operator; Patrikalakis & Maekawa Eq. 11.28, Farouki 1986). Multiplied out with the
//! homogeneous forms it is `Q = X^4 - d w^2 X H + d^2 w^4 K > 0`, where `X^2 =
//! |A_u x A_v|^2`, `H = E'n'' + G'l'' - 2F'm''`, `K = l''n'' - m''^2`, `E' = A_u.A_u`, ...
//! and `l'' = (P_uu w - w_uu P).(A_u x A_v)`, ...: polynomials and one square root,
//! bounded per patch and subdivided until certified, or until a point with `Q < 0` (a
//! fold) is found. Where the term under the root counts against `Q`, the root is bounded
//! by its tangent, `X <= (X^2 + c^2) / (2c)`, so one polynomial bounds `Q` and the bound
//! closes quadratically as a patch shrinks. The forms are built in the patch's own frame
//! and carry a running error bound (`bernstein::Bounded`) that both bounds count, so
//! their rounding follows the patch's size, not its distance from the origin. The
//! homogeneous normal carries a factor w, `A_u x A_v = w N'`, so `X = w X'`, `H = w H'`,
//! `K = w^2 K'` (`X'`, `H'`, `K'` the same forms on `N'`) and
//! `Q = w^4 (X'^4 - d X' H' + d^2 w^2 K')`: the bracket, of the same sign, is what is
//! bounded, of degree `4 deg w` less in each parameter (#2487: a G2 round's rational
//! bicubic-by-septic net reaches degree 112 in Q and 80 in the bracket; the tangent bound's
//! product reaches 100, within the Bernstein forms' cap of 128). A face not certified
//! regular is refused (D5), naming the largest wall that works: the smallest radius of
//! curvature on the displaced side.
//!
//! Deviations: not upstream. Bounds: at most [`MAX_ROUNDS`] refinement rounds and
//! [`MAX_SPANS`] spans added per direction by refinement to the offset's net (the base's own
//! spans are the input's size and not counted; a turned net's patches at most
//! [`MAX_REGULARITY_PATCHES`] in all as well); at most [`MAX_REGULARITY_PATCHES`]
//! subdivided patches for the regularity test (a loop over an explicit stack, no
//! recursion; the kernel's cancel token is polled per round, per row of patches and per
//! patch examined). A face is refused when a point with `Q < 0` is proved (it folds) or
//! when the budget runs out uncertified (D5: not certified regular, never a fold), which
//! includes cones, cusps and higher-order poles where the normal vanishes without a single
//! tangent plane; a smooth order-1 polar cap (a collapsed boundary whose leaving tangents
//! lie in one tangent plane) is certified by factoring its linear boundary parameter out of
//! the reduced normal. A patch's middle where `Q` evaluates below 0 is a fold only once proved: the
//! face's own point and partials there are enclosed in interval arithmetic from its net
//! (`nurbs_partials_over_box`), not from the Bernstein forms, whose coefficients carry
//! the rounding of their construction, and `det(I - d W) |N|^4 = |N|^4 - d |N| H + d^2 K`
//! (`N = S_u x S_v`, `H = E n + G l - 2 F m`, `K = l n - m^2`, `l = S_uu . N`, ...) must
//! be proved negative with `|N|^2` proved positive; otherwise the patch is subdivided as
//! any other (#13685: a cylinder inset by exactly its radius, `Q = 0` everywhere, has
//! middles where `Q` rounds to `-1e-13`).

use std::borrow::Cow;

use crate::blend::fillet_section::certificate::nurbs_partials_over_box;
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::series::V3;
use crate::blend::fillet_section::station::Nurbs;
use crate::error::{Result, SolidError};
use crate::geom::certified::{next_down, next_up};
use crate::geom::nurbs_enclosure::{knot_cuts, partials_over_piece, Shift};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Vec3, EFF_ZERO};
use crate::nurbs::knots::{KnotVector, Side};
use crate::nurbs::math::{gamma, CPoint, NOW, NOZ};
use crate::nurbs::nurbs_srf::{decompose_srf, srf_band_bezier};
use crate::nurbs::srf_basic::{Direction, Surface as Nurb};
use crate::nurbs::srf_tool::p1::insert_knots;

use super::bernstein::{
    add3_bounded, basis_table, cross, cross_bounded, deriv_u3, deriv_u3_bounded, deriv_v3,
    deriv_v3_bounded, div_v1_3, div_v1_3_bounded, dot, dot_bounded, eval3, flip_v3, mul3,
    mul3_bounded, restrict3, rounded_up, scale3, scale3_bounded, sub3, sub3_bounded, transpose_uv3,
    unbounded3, Bernstein2, Bernstein3, Binomials, Bounded, Bounded3, MAX_DEGREE,
};

const OP: &str = "offset::construction::sheets";

mod revolution;

/// The most rounds of knot insertion [`certified_offset`] makes.
pub const MAX_ROUNDS: usize = 14;
/// The most spans that refinement may add to either direction of a certified offset (`extra_u`,
/// `extra_v`; #28777 review). It does not limit the spans the base brings: those are the input's
/// size, and refusing on them would refuse bodies that build.
pub const MAX_SPANS: usize = 2048;
/// The most patches [`certify_regular`] examines past the surface's own Bezier patches: the
/// splits its search may make, whatever the size of the net (each of its patches is examined
/// once whole; an imported loft of 869 × 515 points has 446,152 of them). Also the most patches
/// a turned net's offset (#28775) may hold in all.
pub const MAX_REGULARITY_PATCHES: usize = 20_000;

/// The degree of a certified offset in both directions (a turned net's along its circles; along
/// its profile at least this).
pub const DEGREE: usize = 3;
/// (#28775) The highest degree of a net in either direction: a turned net's along its profile,
/// one more than the highest order of continuity it holds at a knot of it
/// ([`revolution::MAX_ORDER`]).
pub const MAX_NET_DEGREE: usize = revolution::MAX_ORDER + 1;

/// `x > 0` (false for NaN).
fn positive(x: f64) -> bool {
    x > 0.0
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation: OP,
        reason,
    }
}

/// How an analytic face's offset relates to it (§1.1, radius through zero).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetClass {
    /// The offset radius stays positive: the offset is the same kind of surface.
    Regular,
    /// The offset radius is negative: the same surface of radius `|r + d|`, its
    /// orientation reversed (the swallowtail; the cavity rule discards it).
    Inverted,
    /// The offset radius is zero to tolerance: the offset is the spine (an axis, a
    /// centre or a centre circle) and bounds nothing; the face gets no sheet.
    Spine,
}

/// The class of an analytic offset whose radius becomes `radius_after` (`r + d` along
/// the face's normal), to `tol`.
#[must_use]
pub fn classify_radius(radius_after: f64, tol: f64) -> SheetClass {
    if radius_after.abs() < tol {
        SheetClass::Spine
    } else if radius_after < 0.0 {
        SheetClass::Inverted
    } else {
        SheetClass::Regular
    }
}

/// One Bezier patch of a NURBS surface, in homogeneous form: `S = p / w`.
#[derive(Debug, Clone)]
struct Patch {
    /// Parameter range `[u0, u1] x [v0, v1]` of the patch in the surface's domain.
    range: [f64; 4],
    p: Bernstein3,
    /// `None` for a non-rational patch (`w = 1`).
    w: Option<Bernstein2>,
    /// The original net has an exact collapsed side, before decomposition or restriction.
    exact_bilinear_triangle: bool,
}

/// A net's parameter map in one direction: the base's parameter is `a + b t` for the net's `t`
/// (`b > 0`).
pub(crate) type AxisMap = (f64, f64);

/// The distinct breakpoints of the knots `k` of degree `deg` over the domain, with the
/// multiplicity of each interior one.
fn breakpoints(k: &[f64], deg: usize) -> Result<(Vec<f64>, Vec<usize>)> {
    let n = k
        .len()
        .checked_sub(deg + 2)
        .ok_or_else(|| invalid("too few knots"))?;
    let lo = *k.get(deg).ok_or_else(|| invalid("too few knots"))?;
    let hi = *k.get(n + 1).ok_or_else(|| invalid("too few knots"))?;
    let mut values: Vec<f64> = vec![lo];
    let mut mults: Vec<usize> = Vec::new();
    for &x in k.iter().take(n + 1).skip(deg + 1) {
        if x <= lo || x >= hi {
            continue;
        }
        match values.last() {
            Some(&last) if x == last => {
                if let Some(m) = mults.last_mut() {
                    *m += 1;
                }
            }
            _ => {
                values.push(x);
                mults.push(1);
            }
        }
    }
    values.push(hi);
    Ok((values, mults))
}

fn coordinates(c: CPoint, rational: bool) -> Result<(Vec3, f64)> {
    if c.z == NOZ {
        return Err(invalid("a planar (2D) control net"));
    }
    if !rational || c.w == NOW {
        return Ok((Vec3::new(c.x, c.y, c.z), 1.0));
    }
    Ok((Vec3::new(c.x, c.y, c.z), c.w))
}

/// A polynomial bilinear net with one repeated side has at most three distinct
/// control points and lies in their plane. This tests the original coefficients.
/// A net is polynomial where its points carry no weight ([`NOW`]) and where every
/// weight is 1, the form a body read from flat arrays has.
pub fn is_exact_bilinear_triangle(s: &Nurb) -> Result<bool> {
    if s.degrees() != (1, 1) || s.n() != 1 || s.m() != 1 {
        return Ok(false);
    }
    let net = [s.cpt(0, 0)?, s.cpt(0, 1)?, s.cpt(1, 0)?, s.cpt(1, 1)?];
    if s.is_rational() && net.iter().any(|p| p.w != 1.0) {
        return Ok(false);
    }
    let [a, b, c, d] = net;
    Ok(a == b || a == c || b == d || c == d)
}

/// `2^k` for `-2044 <= k <= 2046`, as the product of two powers of two in the normal range,
/// each exact.
fn power_of_two_factors(k: i32) -> [f64; 2] {
    let half = k / 2;
    let factor = |e: i32| f64::from_bits(u64::try_from(1023 + e).unwrap_or(1023) << 52);
    [factor(half), factor(k - half)]
}

/// (#28777 review) A weighted patch's homogeneous coordinates and weights scaled by the one
/// power of two that brings its largest weight into `[1, 2)`. The patch is the same surface
/// (homogeneous coordinates scale freely), and a power of two scales every number exactly
/// unless it leaves the normal range; the regularity and error forms are products of up to
/// four weights, so weights far from one (`2^-537`, `2^600`) would underflow or overflow in
/// them and lose their digits. Each scaled number is scaled back and compared: a power of two
/// that shrinks a number below the normal range drops its low bits, which the way back cannot
/// restore, and one that overflows it is infinite.
///
/// # Errors
///
/// `InvalidInput` for a largest weight below the normal range, and for weights whose
/// scaling would lose a digit of a coordinate or a weight.
fn normalise_weights([xs, ys, zs, ws]: Homogeneous) -> Result<Homogeneous> {
    let largest = ws.iter().copied().fold(0.0, f64::max);
    if !(largest >= f64::MIN_POSITIVE && largest.is_finite()) {
        return Err(invalid("a weight outside the normal range"));
    }
    // the biased exponent of a normal number: `largest` in `[2^e, 2^(e + 1))`
    let e = i32::try_from((largest.to_bits() >> 52) & 0x7ff).unwrap_or(0) - 1023;
    if e == 0 {
        return Ok([xs, ys, zs, ws]);
    }
    let [down0, down1] = power_of_two_factors(-e);
    let [up0, up1] = power_of_two_factors(e);
    let scale = |v: Vec<f64>| -> Result<Vec<f64>> {
        v.into_iter()
            .map(|x| {
                let scaled = x * down0 * down1;
                if scaled * up0 * up1 == x {
                    Ok(scaled)
                } else {
                    Err(invalid(
                        "weights whose scaling into the normal range loses digits",
                    ))
                }
            })
            .collect()
    };
    Ok([scale(xs)?, scale(ys)?, scale(zs)?, scale(ws)?])
}

/// A patch's homogeneous coordinates `x`, `y`, `z` and its weights.
type Homogeneous = [Vec<f64>; 4];

/// A patch's weights as they were read before #28777, for [`offset_net_bound_unrounded`]: one
/// weight on every point is divided out of the coordinates, as a product with its rounded
/// reciprocal, and weights that differ stay as they are. The rounding of that division is in
/// no bound, so nothing is certified on these numbers.
///
/// # Errors
///
/// None: it has the form of [`normalise_weights`], whose place it takes.
#[allow(clippy::unnecessary_wraps)]
fn divide_constant_weight(patch: Homogeneous) -> Result<Homogeneous> {
    let [.., ws] = &patch;
    let w0 = ws.first().copied().unwrap_or(1.0);
    if ws.iter().any(|&w| w != w0) {
        return Ok(patch);
    }
    let reciprocal = 1.0 / w0;
    let [xs, ys, zs, ws] = patch;
    let divided = |v: Vec<f64>| v.into_iter().map(|x| x * reciprocal).collect();
    Ok([divided(xs), divided(ys), divided(zs), vec![1.0; ws.len()]])
}

/// The Bezier patches of `s`, `[iu][iv]`, with the breakpoints they span; a weighted patch's
/// homogeneous coordinates scaled so that its largest weight lies in `[1, 2)`
/// ([`normalise_weights`]).
fn patches(s: &Nurb) -> Result<Patches> {
    patches_by(s, normalise_weights)
}

/// [`patches`] with the weights of a patch that has any but 1 read by `weigh`:
/// [`normalise_weights`] or [`divide_constant_weight`].
fn patches_by(s: &Nurb, weigh: fn(Homogeneous) -> Result<Homogeneous>) -> Result<Patches> {
    let (p, q) = s.degrees();
    let (ub, _) = breakpoints(s.u_knots(), p)?;
    let (vb, _) = breakpoints(s.v_knots(), q)?;
    let rational = s.is_rational();
    let exact_bilinear_triangle = is_exact_bilinear_triangle(s)?;
    if let Some(rows) = PatchRows::of(s, &ub, &vb)? {
        let out = (0..rows.strips.len()).map(|iu| rows.row(iu));
        let out = out.collect::<Result<Vec<_>>>()?;
        return Ok((ub, vb, out));
    }
    let bez = decompose_srf(s)?;
    if bez.len() + 1 != ub.len() {
        return Err(invalid("Bezier patches do not match the u breakpoints"));
    }
    let mut out = Vec::new();
    for (iu, row) in bez.iter().enumerate() {
        if row.len() + 1 != vb.len() {
            return Err(invalid("Bezier patches do not match the v breakpoints"));
        }
        let mut prow = Vec::new();
        for (iv, patch) in row.iter().enumerate() {
            let (pp, pq) = patch.degrees();
            let mut xs = Vec::new();
            let mut ys = Vec::new();
            let mut zs = Vec::new();
            let mut ws = Vec::new();
            for i in 0..=pp {
                for j in 0..=pq {
                    let (v, w) = coordinates(patch.cpt(i, j)?, rational)?;
                    xs.push(v.x);
                    ys.push(v.y);
                    zs.push(v.z);
                    ws.push(w);
                }
            }
            if ws.iter().any(|&w| !positive(w)) {
                return Err(invalid("a weight that is not positive"));
            }
            // (#28777 review) any weight but 1 is kept, scaled by an exact power of two
            // ([`normalise_weights`]): a constant one divided out would round every coordinate
            // outside the bound. Weights that scale to 1 exactly (a constant power of two) leave
            // the patch polynomial, its coordinates scaled exactly.
            let [xs, ys, zs, ws] = if ws.iter().any(|&w| w != 1.0) {
                weigh([xs, ys, zs, ws])?
            } else {
                [xs, ys, zs, ws]
            };
            let weighted = ws.iter().any(|&w| w != 1.0);
            let range = [
                *ub.get(iu).ok_or_else(|| invalid("u breakpoint"))?,
                *ub.get(iu + 1).ok_or_else(|| invalid("u breakpoint"))?,
                *vb.get(iv).ok_or_else(|| invalid("v breakpoint"))?,
                *vb.get(iv + 1).ok_or_else(|| invalid("v breakpoint"))?,
            ];
            prow.push(Patch {
                range,
                exact_bilinear_triangle,
                p: [
                    Bernstein2::new(pp, pq, xs)?,
                    Bernstein2::new(pp, pq, ys)?,
                    Bernstein2::new(pp, pq, zs)?,
                ],
                w: if weighted {
                    Some(Bernstein2::new(pp, pq, ws)?)
                } else {
                    None
                },
            });
        }
        out.push(prow);
    }
    Ok((ub, vb, out))
}

/// The Bezier pieces of the degree-`deg` B-spline on the knots `kn` with the `width` numbers wide
/// control points `net`: each piece's `deg + 1` points in a row. The steps of [`decompose_srf`] in one
/// direction, so the same numbers. `None` for a knot repeated more often than the degree inside, or
/// for points that are not as many as the knots ask.
fn bezier_pieces(net: &[Vec3], width: usize, kn: &[f64], deg: usize) -> Option<Vec<Vec<Vec3>>> {
    let last = kn.len().checked_sub(1)?;
    if deg == 0 || width == 0 || net.len() != kn.len().checked_sub(deg + 1)? * width {
        return None;
    }
    let size = (deg + 1) * width;
    let mut piece = net.get(..size)?.to_vec();
    let mut pieces = Vec::new();
    let (mut from, mut to) = (deg, deg + 1);
    let mut shares = vec![(0.0, 0.0); deg];
    while to < last {
        let first = to;
        while to < last && kn.get(to)? == kn.get(to + 1)? {
            to += 1;
        }
        let times = to - first + 1;
        if to < last && times > deg {
            return None;
        }
        let missing = deg.saturating_sub(times);
        let mut next = if to < last {
            let start = to.checked_sub(deg)? * width;
            net.get(start..start + size)?.to_vec()
        } else {
            Vec::new()
        };
        if times < deg {
            let (start, long) = (*kn.get(from)?, *kn.get(to)? - *kn.get(from)?);
            for i in times + 1..=deg {
                let share = long / (*kn.get(from + i)? - start);
                *shares.get_mut(i - times - 1)? = (share, 1.0 - share);
            }
            for i in 1..=missing {
                let least = times + i;
                for j in (least..=deg).rev() {
                    let &(share, rest) = shares.get(j - least)?;
                    let (before, here) = piece.split_at_mut_checked(j * width)?;
                    let before = before.get((j - 1) * width..)?;
                    for (a, &b) in here.iter_mut().take(width).zip(before) {
                        *a = *a * share + b * rest;
                    }
                }
                if to < last {
                    let at = (missing - i) * width;
                    let ends = piece.get(deg * width..)?;
                    for (a, &b) in next.get_mut(at..at + width)?.iter_mut().zip(ends) {
                        *a = b;
                    }
                }
            }
        }
        pieces.push(std::mem::replace(&mut piece, next));
        from = to;
        to += 1;
    }
    Some(pieces)
}

/// The patches of a polynomial net, which are its points' own: the numbers [`decompose_srf`] gives,
/// without a surface made for each patch (a fit asks for all the patches of every net it tries), a
/// row of them at a time, so that rows can be made beside each other and none kept.
struct PatchRows<'a> {
    s: &'a Nurb,
    ub: &'a [f64],
    vb: &'a [f64],
    exact_bilinear_triangle: bool,
    /// The net cut into Bezier pieces along u: each strip's `p + 1` rows of points.
    strips: Vec<Vec<Vec3>>,
}

impl<'a> PatchRows<'a> {
    /// The rows of `s`, whose breakpoints are `ub` and `vb`. `None` for a rational net, where
    /// [`bezier_pieces`] gives none in either direction, or not a patch for each pair of spans.
    fn of(s: &'a Nurb, ub: &'a [f64], vb: &'a [f64]) -> Result<Option<Self>> {
        if s.is_rational() {
            return Ok(None);
        }
        let mut net = Vec::new();
        for i in 0..=s.n() {
            for j in 0..=s.m() {
                net.push(coordinates(s.cpt(i, j)?, false)?.0);
            }
        }
        let Some(strips) = bezier_pieces(&net, s.m() + 1, s.u_knots(), s.degrees().0) else {
            return Ok(None);
        };
        let made = Self {
            s,
            ub,
            vb,
            exact_bilinear_triangle: is_exact_bilinear_triangle(s)?,
            strips,
        };
        // the knots along v are every strip's, so what the first one gives all do
        let whole = made.strips.len() + 1 == ub.len() && made.pieces(0).is_some();
        Ok(whole.then_some(made))
    }

    /// Strip `iu` cut along v, each piece's points by v first, then by u.
    fn pieces(&self, iu: usize) -> Option<Vec<Vec<Vec3>>> {
        let (strip, width) = (self.strips.get(iu)?, self.s.m() + 1);
        let (p, q) = self.s.degrees();
        let across: Vec<Vec3> = (0..width)
            .flat_map(|j| (0..=p).filter_map(move |i| strip.get(i * width + j).copied()))
            .collect();
        bezier_pieces(&across, p + 1, self.s.v_knots(), q)
            .filter(|pieces| pieces.len() + 1 == self.vb.len())
    }

    /// The patches of the u span `iu`.
    fn row(&self, iu: usize) -> Result<Vec<Patch>> {
        let (p, q) = self.s.degrees();
        let (Some(pieces), Some(&u0), Some(&u1)) =
            (self.pieces(iu), self.ub.get(iu), self.ub.get(iu + 1))
        else {
            return Err(invalid("Bezier patches do not match the breakpoints"));
        };
        let mut row = Vec::new();
        for (piece, vs) in pieces.iter().zip(self.vb.windows(2)) {
            let &[v0, v1] = vs else {
                return Err(invalid("v breakpoint"));
            };
            let form = |of: fn(&Vec3) -> f64| {
                let mut c = Vec::new();
                for i in 0..=p {
                    c.extend((0..=q).filter_map(|j| piece.get(j * (p + 1) + i)).map(of));
                }
                Bernstein2::new(p, q, c)
            };
            row.push(Patch {
                range: [u0, u1, v0, v1],
                exact_bilinear_triangle: self.exact_bilinear_triangle,
                p: [form(|c| c.x)?, form(|c| c.y)?, form(|c| c.z)?],
                w: None,
            });
        }
        Ok(row)
    }
}

/// A surface's u and v breakpoints and its Bezier patches `[iu][iv]`.
type Patches = (Vec<f64>, Vec<f64>, Vec<Vec<Patch>>);

/// The index of the span of `breaks` holding `x` (the last span at its end).
fn span_of(breaks: &[f64], x: f64) -> usize {
    let last = breaks.len().saturating_sub(2);
    // the first span whose end is past `x`, by bisection over the rising breakpoints (a big
    // net's offset looks one up for each of its million points): the breakpoints after the
    // first at or before `x` (all of them for a NaN), each of which starts a span before it
    breaks
        .get(1..)
        .map_or(0, |ends| ends.partition_point(|&b| b <= x || x.is_nan()))
        .min(last)
}

fn local(range: [f64; 4], u: f64, v: f64) -> (f64, f64) {
    let [u0, u1, v0, v1] = range;
    (
        ((u - u0) / (u1 - u0)).clamp(0.0, 1.0),
        ((v - v0) / (v1 - v0)).clamp(0.0, 1.0),
    )
}

/// The homogeneous first derivatives `A_u = P_u w - P w_u`, `A_v` of the net `p` with
/// weights `w` (`P_u`, `P_v` for a non-rational one), with error bounds.
fn homogeneous_tangents_bounded(
    p: &Bounded3,
    w: Option<&Bounded>,
    b: &Binomials,
) -> Result<(Bounded3, Bounded3)> {
    let pu = deriv_u3_bounded(p);
    let pv = deriv_v3_bounded(p);
    match w {
        None => Ok((pu, pv)),
        Some(w) => Ok((
            sub3_bounded(
                &mul3_bounded(&pu, w, b)?,
                &mul3_bounded(p, &w.deriv_u(), b)?,
                b,
            )?,
            sub3_bounded(
                &mul3_bounded(&pv, w, b)?,
                &mul3_bounded(p, &w.deriv_v(), b)?,
                b,
            )?,
        )),
    }
}

/// The patch's homogeneous normal with its factor `w` divided out: `A_u x A_v = w N'`,
/// `N' = w P_u x P_v - w_v P_u x P - w_u P x P_v` (the `w_u w_v P x P` term vanishes), so
/// `N'` is of degree `w`'s less than `A_u x A_v` in each parameter, and the regularity
/// forms built on it four times that less ([`RegularityForms`]); `P_u x P_v` for a
/// polynomial patch.
fn reduced_normal(patch: &Patch, b: &Binomials) -> Result<Bernstein3> {
    let (p, w) = bounded_patch(patch);
    Ok(unbounded3(reduced_normal_bounded(&p, w.as_ref(), b)?))
}

/// The patch's reduced normal `N'` ([`reduced_normal`]), with its vanishing linear boundary
/// factor divided out when `patch` has a single collapsed pole side ([`detect_pole`]). Away
/// from the pole the factored normal is a positive scalar multiple of `N'`, and at an
/// order-1 pole it equals the non-zero limit normal direction.
fn factored_reduced_normal(patch: &Patch, b: &Binomials) -> Result<Bernstein3> {
    if let Some((side, pole)) = detect_pole(patch) {
        let (p_shifted, _) = shift_and_zero_pole(patch, side, pole)?;
        let p_v1 = side.to_v1_vec(&p_shifted);
        if let Some(q) = div_v1_3(&p_v1) {
            let w_v1 = patch.w.as_ref().map(|w| side.to_v1_scalar(w));
            let l = Bernstein2::one_minus_v();
            let qu = deriv_u3(&q);
            let qv = deriv_v3(&q);
            let qu_x_qv = cross(&qu, &qv, b)?;
            let qu_x_q = cross(&qu, &q, b)?;
            let n_tilde_v1 = match &w_v1 {
                None => sub3(&mul3(&qu_x_qv, &l, b)?, &qu_x_q, b)?,
                Some(w) => {
                    let wu = w.deriv_u();
                    let wv = w.deriv_v();
                    let lw = mul3(&qu_x_qv, &w.mul(&l, b)?, b)?;
                    let lwv_plus_w = wv.mul(&l, b)?.add(w, b)?;
                    let term2 = mul3(&qu_x_q, &lwv_plus_w, b)?;
                    let q_x_qv = cross(&q, &qv, b)?;
                    let term3 = mul3(&q_x_qv, &wu.mul(&l, b)?, b)?;
                    sub3(&sub3(&lw, &term2, b)?, &term3, b)?
                }
            };
            let signed = scale3(&n_tilde_v1, side.normal_sign());
            return Ok(side.unmap_v1_vec(&signed));
        }
    }
    reduced_normal(patch, b)
}

/// [`reduced_normal`] of the net `p` with weights `w`, with error bounds.
fn reduced_normal_bounded(p: &Bounded3, w: Option<&Bounded>, b: &Binomials) -> Result<Bounded3> {
    let pu = deriv_u3_bounded(p);
    let pv = deriv_v3_bounded(p);
    let n = cross_bounded(&pu, &pv, b)?;
    match w {
        None => Ok(n),
        Some(w) => sub3_bounded(
            &sub3_bounded(
                &mul3_bounded(&n, w, b)?,
                &mul3_bounded(&cross_bounded(&pu, p, b)?, &w.deriv_v(), b)?,
                b,
            )?,
            &mul3_bounded(&cross_bounded(p, &pv, b)?, &w.deriv_u(), b)?,
            b,
        ),
    }
}

/// The patch's net and weights as they are, exact.
fn bounded_patch(patch: &Patch) -> (Bounded3, Option<Bounded>) {
    let [x, y, z] = &patch.p;
    (
        [
            Bounded::exact(x.clone()),
            Bounded::exact(y.clone()),
            Bounded::exact(z.clone()),
        ],
        patch.w.clone().map(Bounded::exact),
    )
}

/// The patch moved by minus `c`, the middle of its points' box: `P - c w` (`P - c` for a
/// polynomial patch). Any `c` moves the net exactly to the same surface moved, and the
/// regularity forms are the same polynomials in any frame (`A_u` and `A_v` do not change,
/// nor the second forms `P_uu w - P w_uu`, ...). Each coefficient is one fused
/// multiply-add, rounded once on its own value, so the move costs `gamma(1)` of the moved
/// net (and `f64::MIN_POSITIVE` for underflow), and the forms' rounding follows the
/// patch's size, not its distance from the origin (`docs/definitions-and-certificates.md`
/// §7, invariant 5). The net is taken as the Bezier decomposition and the restriction to
/// the face's box computed it: their own rounding, at the scale of the coordinates, is not
/// counted (`docs/offset-and-shell.md` §4.2). A coefficient that overflows leaves an
/// infinite bound, which certifies nothing.
///
/// # Errors
///
/// `InvalidInput` for a weight that is not positive or a point that is not finite.
fn own_frame(patch: &Patch) -> Result<(Bounded3, Option<Bounded>)> {
    moved_by(patch, box_middle(patch)?)
}

/// The middle of the box of the patch's points ([`own_frame`]).
///
/// # Errors
///
/// `InvalidInput` for a weight that is not positive or a point that is not finite.
fn box_middle(patch: &Patch) -> Result<Vec3> {
    let [px, py, pz] = &patch.p;
    let ws: Vec<f64> = match &patch.w {
        Some(w) => w.coefficients().to_vec(),
        None => vec![1.0; px.coefficients().len()],
    };
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for (i, &w) in ws.iter().enumerate() {
        if !positive(w) || !w.is_finite() {
            return Err(invalid("a weight that is not positive"));
        }
        for (k, c) in [px, py, pz].into_iter().enumerate() {
            let x = c.coefficients().get(i).copied().unwrap_or(f64::NAN) / w;
            if !x.is_finite() {
                return Err(invalid("a control point that is not finite"));
            }
            if let (Some(l), Some(h)) = (lo.get_mut(k), hi.get_mut(k)) {
                *l = l.min(x);
                *h = h.max(x);
            }
        }
    }
    let mid = |k: usize| match (lo.get(k), hi.get(k)) {
        (Some(&l), Some(&h)) => 0.5 * l + 0.5 * h,
        _ => 0.0,
    };
    Ok(Vec3::new(mid(0), mid(1), mid(2)))
}

/// The patch moved by minus `c`, `P - c w` (`P - c` for a polynomial patch), each coefficient
/// one fused multiply-add with its rounding ([`own_frame`], which takes `c` from the patch's
/// own box). Two patches moved by the same `c` keep their difference: `(G - c omega) w -
/// (P - c w) omega = G w - P omega`.
///
/// # Errors
///
/// Those of the Bernstein polynomials.
fn moved_by(patch: &Patch, c: Vec3) -> Result<(Bounded3, Option<Bounded>)> {
    let [px, py, pz] = &patch.p;
    let ws: Vec<f64> = match &patch.w {
        Some(w) => w.coefficients().to_vec(),
        None => vec![1.0; px.coefficients().len()],
    };
    let moved = |f: &Bernstein2, mid: f64| -> Result<Bounded> {
        let coefficients = f
            .coefficients()
            .iter()
            .zip(&ws)
            .map(|(&x, &w)| (-mid).mul_add(w, x))
            .collect();
        let (du, dv) = f.degrees();
        let f = Bernstein2::new(du, dv, coefficients)?;
        let size = f.max_abs_coefficient();
        let err = if size.is_finite() {
            gamma(1) * size + f64::MIN_POSITIVE
        } else {
            f64::INFINITY
        };
        Ok(Bounded { f, err })
    };
    Ok((
        [moved(px, c.x)?, moved(py, c.y)?, moved(pz, c.z)?],
        patch.w.clone().map(Bounded::exact),
    ))
}

/// A bounded patch net `(p, w)` in its own local frame, carried through subdivision so
/// [`RegularityForms`] can be rebuilt when a parent patch's rounding bound drowns out a
/// smaller sub-patch near a small-radius tip.
type LocalNet = (Bounded3, Option<Bounded>);

/// Re-centres a bounded net `p` (with optional bounded weights `w`) around the midpoint of
/// its control points' box via exact FMA `(-mid) * w + p`, carrying both `p`'s and `w`'s
/// error bounds and adding the single FMA rounding of each moved coefficient.
fn recenter_bounded(p: &Bounded3, w: Option<&Bounded>) -> Result<Bounded3> {
    let [px, py, pz] = p;
    let ws: Vec<f64> = match w {
        Some(w) => w.f.coefficients().to_vec(),
        None => vec![1.0; px.f.coefficients().len()],
    };
    let w_err = w.map_or(0.0, |w| w.err);
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 3];
    for (i, &wi) in ws.iter().enumerate() {
        if !positive(wi) || !wi.is_finite() {
            return Err(invalid("a weight that is not positive"));
        }
        for (k, c) in [px, py, pz].into_iter().enumerate() {
            let x = c.f.coefficients().get(i).copied().unwrap_or(f64::NAN) / wi;
            if !x.is_finite() {
                return Err(invalid("a control point that is not finite"));
            }
            if let (Some(l), Some(h)) = (lo.get_mut(k), hi.get_mut(k)) {
                *l = l.min(x);
                *h = h.max(x);
            }
        }
    }
    let moved = |c: &Bounded, k: usize| -> Result<Bounded> {
        let mid = match (lo.get(k), hi.get(k)) {
            (Some(&l), Some(&h)) => 0.5 * l + 0.5 * h,
            _ => 0.0,
        };
        let coefficients =
            c.f.coefficients()
                .iter()
                .zip(&ws)
                .map(|(&x, &wi)| (-mid).mul_add(wi, x))
                .collect();
        let (du, dv) = c.f.degrees();
        let f = Bernstein2::new(du, dv, coefficients)?;
        let size = f.max_abs_coefficient();
        let err = if size.is_finite() {
            rounded_up(c.err + mid.abs() * w_err + gamma(1) * size)
        } else {
            f64::INFINITY
        };
        Ok(Bounded { f, err })
    };
    Ok([moved(px, 0)?, moved(py, 1)?, moved(pz, 2)?])
}

fn split_local_net(net: &LocalNet, split_u: bool, split_v: bool) -> Result<Vec<LocalNet>> {
    let (p, w) = net;
    let make = |p_sub: Bounded3, w_sub: Option<Bounded>| -> Result<LocalNet> {
        let recentered = recenter_bounded(&p_sub, w_sub.as_ref())?;
        Ok((recentered, w_sub))
    };
    match (split_u, split_v) {
        (true, true) => {
            let mut out = Vec::with_capacity(4);
            for (uu, uv) in [(false, false), (true, false), (false, true), (true, true)] {
                let ps = p.each_ref().map(|c| c.quarter(uu, uv));
                let ws = w.as_ref().map(|w| w.quarter(uu, uv));
                out.push(make(ps, ws)?);
            }
            Ok(out)
        }
        (true, false) => {
            let mut out = Vec::with_capacity(2);
            for uu in [false, true] {
                let ps = p.each_ref().map(|c| c.half_u(uu));
                let ws = w.as_ref().map(|w| w.half_u(uu));
                out.push(make(ps, ws)?);
            }
            Ok(out)
        }
        (false, true) => {
            let mut out = Vec::with_capacity(2);
            for uv in [false, true] {
                let ps = p.each_ref().map(|c| c.half_v(uv));
                let ws = w.as_ref().map(|w| w.half_v(uv));
                out.push(make(ps, ws)?);
            }
            Ok(out)
        }
        (false, false) => Ok(Vec::new()),
    }
}

/// Which boundary side of a Bezier patch collapses to a single point (a pole).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PoleSide {
    /// `u = 0` (`S_v = 0`).
    U0,
    /// `u = 1` (`S_v = 0`).
    U1,
    /// `v = 0` (`S_u = 0`).
    V0,
    /// `v = 1` (`S_u = 0`).
    V1,
}

impl PoleSide {
    /// Whether canonicalising this side to `V1` swaps `(u, v)`.
    const fn transpose(self) -> bool {
        matches!(self, Self::U0 | Self::U1)
    }

    /// Whether canonicalising this side to `V1` reverses the second parameter after any swap.
    const fn flip_v(self) -> bool {
        matches!(self, Self::U0 | Self::V0)
    }

    /// Normal sign change (`+1.0` or `-1.0`) under the canonical transformation to `V1`.
    const fn normal_sign(self) -> f64 {
        match self {
            Self::V1 | Self::U0 => 1.0,
            Self::V0 | Self::U1 => -1.0,
        }
    }

    /// Whether a sub-box `[s0, s1, t0, t1]` in `[0, 1]^2` touches this boundary side.
    fn touched_by(self, s0: f64, s1: f64, t0: f64, t1: f64) -> bool {
        match self {
            Self::U0 => s0 == 0.0,
            Self::U1 => s1 == 1.0,
            Self::V0 => t0 == 0.0,
            Self::V1 => t1 == 1.0,
        }
    }

    fn to_v1_scalar(self, f: &Bernstein2) -> Bernstein2 {
        let g = if self.transpose() {
            f.transpose_uv()
        } else {
            f.clone()
        };
        if self.flip_v() {
            g.flip_v()
        } else {
            g
        }
    }

    fn to_v1_bounded(self, f: &Bounded) -> Bounded {
        let g = if self.transpose() {
            f.transpose_uv()
        } else {
            f.clone()
        };
        if self.flip_v() {
            g.flip_v()
        } else {
            g
        }
    }

    fn unmap_v1_bounded(self, f: &Bounded) -> Bounded {
        let g = if self.flip_v() { f.flip_v() } else { f.clone() };
        if self.transpose() {
            g.transpose_uv()
        } else {
            g
        }
    }

    fn to_v1_vec(self, p: &Bernstein3) -> Bernstein3 {
        let g = if self.transpose() {
            transpose_uv3(p)
        } else {
            p.clone()
        };
        if self.flip_v() {
            flip_v3(&g)
        } else {
            g
        }
    }

    fn unmap_v1_vec(self, p: &Bernstein3) -> Bernstein3 {
        let g = if self.flip_v() { flip_v3(p) } else { p.clone() };
        if self.transpose() {
            transpose_uv3(&g)
        } else {
            g
        }
    }

    fn to_v1_uv(self, s: f64, t: f64) -> (f64, f64) {
        let (sc, tc) = if self.transpose() { (t, s) } else { (s, t) };
        if self.flip_v() {
            (sc, 1.0 - tc)
        } else {
            (sc, tc)
        }
    }
}

/// Detects a single collapsed boundary side (pole) of `patch` whose boundary control points
/// `P_k / w_k` coincide at one point `pole` to floating-point rounding (`gamma(8)` of the
/// coordinate magnitude, matching `eval::collapse`). Returns `None` if no side collapses or
/// more than one side collapses, or where the side is only very short: its control points differ
/// by more than storing one point leaves ([`STORED`]) and its own normal is not negligible there
/// ([`negligible_on_side`], #28777 review).
fn detect_pole(patch: &Patch) -> Option<(PoleSide, Vec3)> {
    let [px, py, pz] = &patch.p;
    let (du, dv) = px.degrees();
    if du == 0 || dv == 0 {
        return None;
    }
    let (cx, cy, cz) = (px.coefficients(), py.coefficients(), pz.coefficients());
    let cw = patch.w.as_ref().map(Bernstein2::coefficients);
    let stride = dv + 1;
    let at = |i: usize, j: usize| -> Option<(Vec3, f64)> {
        let idx = i * stride + j;
        let x = *cx.get(idx)?;
        let y = *cy.get(idx)?;
        let z = *cz.get(idx)?;
        let w = match cw {
            Some(ws) => *ws.get(idx)?,
            None => 1.0,
        };
        if !(positive(w) && x.is_finite() && y.is_finite() && z.is_finite() && w.is_finite()) {
            return None;
        }
        Some((Vec3::new(x, y, z), w))
    };

    // the side's one point, and whether its control points are that point as stored
    let check_line = |coords: Vec<(Vec3, f64)>| -> Option<(Vec3, bool)> {
        // Prefer an unweighted (w == 1) control point as the reference apex to avoid division rounding.
        let (p_ref, w_ref) = coords
            .iter()
            .copied()
            .find(|&(_, w)| w == 1.0)
            .or_else(|| coords.first().copied())?;
        let pole = p_ref * (1.0 / w_ref);
        if !(pole.x.is_finite() && pole.y.is_finite() && pole.z.is_finite()) {
            return None;
        }
        let mut stored = true;
        for &(p, w) in &coords {
            for (pc, cc) in [(p.x, pole.x), (p.y, pole.y), (p.z, pole.z)] {
                let size = pc.abs() + cc.abs() * w;
                let off = (-cc).mul_add(w, pc).abs();
                if off > gamma(32) * size + f64::MIN_POSITIVE {
                    return None;
                }
                stored &= off <= gamma(STORED) * size + f64::MIN_POSITIVE;
            }
        }
        Some((pole, stored))
    };

    let mut found: Option<(PoleSide, Vec3, bool)> = None;
    let sides = [
        (
            PoleSide::V1,
            (0..=du).map(|i| at(i, dv)).collect::<Option<Vec<_>>>(),
        ),
        (
            PoleSide::V0,
            (0..=du).map(|i| at(i, 0)).collect::<Option<Vec<_>>>(),
        ),
        (
            PoleSide::U1,
            (0..=dv).map(|j| at(du, j)).collect::<Option<Vec<_>>>(),
        ),
        (
            PoleSide::U0,
            (0..=dv).map(|j| at(0, j)).collect::<Option<Vec<_>>>(),
        ),
    ];
    for (side, pts) in sides {
        if let Some((pole, stored)) = pts.and_then(check_line) {
            if found.is_some() {
                return None;
            }
            found = Some((side, pole, stored));
        }
    }
    let (side, pole, stored) = found?;
    (stored || negligible_on_side(patch, side, pole)).then_some((side, pole))
}

/// The roundings within which a side's control points are one point as it is stored: the point
/// times each weight, and the few knot insertions that cut the patch from its net, each of them
/// averaging equal points. [`detect_pole`] does not ask such a side for its normal
/// (#28777 review): what normal it has is that rounding's, and on a patch narrow along the side
/// the pole's own limit is as small (the sliver a shell extends a round's corner patch by, its
/// apex stored as 20 and 20 + 2^-48 and its normal's ratio 1.8e-10).
const STORED: usize = 8;

/// Whether the normal the patch has on its side `side`, whose control points coincide with
/// `pole` to rounding, is negligible beside the pole's limit: `|N0| <= 10 EFF_ZERO |N1|`, the
/// condition the evaluator takes the limit under (`OffsetSurface`, over the patch's own span
/// across the side here). `N0` is the reduced normal ([`reduced_normal`]) on the side and `N1`
/// its derivative across it, each by its largest coefficient, about the pole so that their
/// rounding follows the patch's size. A side that is merely very short keeps its own normal,
/// which may point the other way from `N1`, and is no pole to factor out (#28777 review). Asked
/// only of a side between the two roundings of [`detect_pole`], so the binomials are made here.
fn negligible_on_side(patch: &Patch, side: PoleSide, pole: Vec3) -> bool {
    let binomials = Binomials::new();
    let normal = || -> Result<Bernstein3> {
        let (p, _) = moved_by(patch, pole)?;
        let moved = Patch {
            p: unbounded3(p),
            ..patch.clone()
        };
        Ok(side.to_v1_vec(&reduced_normal(&moved, &binomials)?))
    };
    let Ok(n) = normal() else {
        return false;
    };
    let on_side = |f: &Bernstein3| {
        let edge = restrict3(f, 0.0, 1.0, 1.0, 1.0);
        edge.iter()
            .map(Bernstein2::max_abs_coefficient)
            .fold(0.0, f64::max)
    };
    on_side(&n) <= 10.0 * EFF_ZERO * on_side(&deriv_v3(&n))
}

/// Shifts `patch.p` by `-pole * w` (in the patch's own `(u, v)` coordinates) and zeroes the
/// collapsed boundary `side`, returning `(p_shifted, max_pole_residual)`.
fn shift_and_zero_pole(patch: &Patch, side: PoleSide, pole: Vec3) -> Result<(Bernstein3, f64)> {
    let [px, py, pz] = &patch.p;
    let (du, dv) = px.degrees();
    let stride = dv + 1;
    let cw = patch.w.as_ref().map(Bernstein2::coefficients);
    let mut residual = 0.0_f64;
    let mut shift_comp = |f: &Bernstein2, shift: f64| -> Result<Bernstein2> {
        let mut out = Vec::new();
        for i in 0..=du {
            for j in 0..=dv {
                let idx = i * stride + j;
                let x = f.coefficients().get(idx).copied().unwrap_or(0.0);
                let w = cw.and_then(|ws| ws.get(idx).copied()).unwrap_or(1.0);
                let val = (-shift).mul_add(w, x);
                let on_pole = match side {
                    PoleSide::U0 => i == 0,
                    PoleSide::U1 => i == du,
                    PoleSide::V0 => j == 0,
                    PoleSide::V1 => j == dv,
                };
                if on_pole {
                    residual = residual.max(val.abs());
                    out.push(0.0);
                } else {
                    out.push(val);
                }
            }
        }
        Bernstein2::new(du, dv, out)
    };
    let sx = shift_comp(px, pole.x)?;
    let sy = shift_comp(py, pole.y)?;
    let sz = shift_comp(pz, pole.z)?;
    Ok(([sx, sy, sz], residual))
}

/// The patches of the net `ps` (`[iu][iv]`) on its domain boundary `side`.
fn border_of(ps: &[Vec<Patch>], side: PoleSide) -> Vec<&Patch> {
    match side {
        PoleSide::U0 => ps.first().map(|r| r.iter().collect()).unwrap_or_default(),
        PoleSide::U1 => ps.last().map(|r| r.iter().collect()).unwrap_or_default(),
        PoleSide::V0 => ps.iter().filter_map(|r| r.first()).collect(),
        PoleSide::V1 => ps.iter().filter_map(|r| r.last()).collect(),
    }
}

/// The one point the domain boundary `side` of the net `ps` collapses to: every patch on it
/// collapses on that side alone ([`detect_pole`]), all at one point to rounding (`gamma(32)`
/// of the coordinates). `None` where any patch does not, or the boundary has none. Polls the
/// cancel token at each patch (#28777 review).
///
/// # Errors
///
/// A cancel.
fn collapsed_pole(k: &Kernel, ps: &[Vec<Patch>], side: PoleSide) -> Result<Option<Vec3>> {
    let mut pole_ref: Option<Vec3> = None;
    for patch in border_of(ps, side) {
        k.check_cancelled(OP)?;
        let Some((p_side, pole)) = detect_pole(patch) else {
            return Ok(None);
        };
        if p_side != side {
            return Ok(None);
        }
        match pole_ref {
            None => pole_ref = Some(pole),
            Some(pref) => {
                for (a, b) in [(pole.x, pref.x), (pole.y, pref.y), (pole.z, pref.z)] {
                    let tol = gamma(32) * (a.abs() + b.abs()) + f64::MIN_POSITIVE;
                    if (a - b).abs() > tol {
                        return Ok(None);
                    }
                }
            }
        }
    }
    Ok(pole_ref)
}

/// If every patch on the domain boundary `side` collapses to one smooth order-1 pole (all
/// boundary points coincide at `pole` and all leaving tangent vectors across the whole
/// boundary lie in one tangent plane), returns `Some((pole, unit_normal))` oriented with
/// the surface normal (`S_u x S_v`). The plane is asked of the normal itself, relative to its
/// size (#28777 review): the limit normal along the boundary is that of the leaving tangents'
/// `q_u x q`, which must stay within the angle `tol / |d|` of the common one
/// ([`normal_turn_within`]), so that the offset of the boundary by `d` is the one point
/// `pole + d n` to within `tol`. Tangents that deviate from a plane by no more than their
/// rounding can still turn the normal far where they are nearly parallel.
///
/// Its work is linear in the boundary's patches (each turn halved as far as `2^8` pieces), and
/// it polls the cancel token at each (#28777 review, docs/offset-and-shell.md §8.7).
///
/// # Errors
///
/// A cancel; those of the patches' arithmetic.
fn smooth_pole_boundary(
    k: &Kernel,
    ps: &[Vec<Patch>],
    side: PoleSide,
    d: f64,
    tol: f64,
) -> Result<Option<(Vec3, Vec3)>> {
    let binomials = Binomials::new();
    let Some(pole) = collapsed_pole(k, ps, side)? else {
        return Ok(None);
    };
    let mut tangents: Vec<Vec3> = Vec::new();
    let mut turns: Vec<([Bernstein2; 3], f64)> = Vec::new();
    let mut best_raw = Vec3::ZERO;
    let mut best_raw_len = 0.0_f64;
    for patch in border_of(ps, side) {
        k.check_cancelled(OP)?;
        // (each patch's own point, which `collapsed_pole` found within rounding of `pole`)
        let Some((_, own)) = detect_pole(patch) else {
            return Ok(None);
        };
        let (p_shifted, _) = shift_and_zero_pole(patch, side, own)?;
        let p_v1 = side.to_v1_vec(&p_shifted);
        let Some(q) = div_v1_3(&p_v1) else {
            return Ok(None);
        };
        let [qx, qy, qz] = &q;
        let (du, dv_q) = qx.degrees();
        let stride = dv_q + 1;
        for i in 0..=du {
            let idx = i * stride + dv_q;
            let (Some(&x), Some(&y), Some(&z)) = (
                qx.coefficients().get(idx),
                qy.coefficients().get(idx),
                qz.coefficients().get(idx),
            ) else {
                return Ok(None);
            };
            let v = Vec3::new(x, y, z);
            if !(v.x.is_finite() && v.y.is_finite() && v.z.is_finite()) {
                return Ok(None);
            }
            tangents.push(v);
        }
        // the limit normal's direction along the boundary: `q_u x q` on `v = 1` (a weighted
        // patch's `(q_u w - q w_u) x q = w q_u x q`, `w > 0`), with its rounding
        let qb: Bounded3 = q.clone().map(Bounded::exact);
        let turn = cross_bounded(&deriv_u3_bounded(&qb), &qb, &binomials)?;
        let mut rows: Vec<Bernstein2> = Vec::with_capacity(3);
        let mut err = 0.0_f64;
        for c in &turn {
            let (dn, dvn) = c.f.degrees();
            let row: Option<Vec<f64>> = (0..=dn)
                .map(|i| c.f.coefficients().get(i * (dvn + 1) + dvn).copied())
                .collect();
            let Some(row) = row else {
                return Ok(None);
            };
            rows.push(Bernstein2::new(dn, 0, row)?);
            err = err.max(c.err);
        }
        let Ok(rows) = <[Bernstein2; 3]>::try_from(rows) else {
            return Ok(None);
        };
        turns.push((rows, err));
        // Orient with the widest/strongest patch's pole-midpoint normal (avoiding any
        // narrow extension span whose tangential derivative across the span is tiny).
        let q_pt = eval3(&q, 0.5, 1.0);
        let qu = eval3(&deriv_u3(&q), 0.5, 1.0);
        let w_v1 = patch.w.as_ref().map(|w| side.to_v1_scalar(w));
        let raw = match &w_v1 {
            None => qu.cross(-q_pt) * side.normal_sign(),
            Some(w) => {
                let wv = w.eval(0.5, 1.0);
                let wu = w.deriv_u().eval(0.5, 1.0);
                (qu * wv - q_pt * wu).cross(-(q_pt * wv)) * side.normal_sign()
            }
        };
        let raw_len = raw.length();
        if raw_len > best_raw_len && raw_len.is_finite() {
            best_raw_len = raw_len;
            best_raw = raw;
        }
    }
    if !positive(best_raw_len) {
        return Ok(None);
    }
    // The plane's normal, in work linear in the tangents (#28777 review): the cross product of
    // the longest tangent `t` with the one leaving its line most. It is at least a third of
    // any pair's: with `a = α t̂ + a⊥`, `b = β t̂ + b⊥` (`|α|, |β|, |a⊥| <= |t|`), `|a x b| <=
    // |t| |b⊥| + |t| |a⊥| + |a⊥| |b⊥| <= 3 max_c |t x c|`. The plane it gives is then proved or
    // refused by the tests below, on every tangent and every turn, whichever pair gave it.
    let longest =
        tangents.iter().copied().fold(
            Vec3::ZERO,
            |m, v| if v.length() > m.length() { v } else { m },
        );
    let mut best_cross = Vec3::ZERO;
    let mut best_cross_len = 0.0_f64;
    for &v in &tangents {
        let c = longest.cross(v);
        let l = c.length();
        if l > best_cross_len {
            best_cross_len = l;
            best_cross = c;
        }
    }
    if !positive(best_cross_len) || !best_cross_len.is_finite() {
        return Ok(None);
    }
    let mut n_hat = best_cross * (1.0 / best_cross_len);
    let max_v = tangents.iter().map(|v| v.length()).fold(0.0_f64, f64::max);
    if !positive(max_v) || !max_v.is_finite() {
        return Ok(None);
    }
    let off_plane = tangents
        .iter()
        .map(|v| v.dot(n_hat).abs())
        .fold(0.0_f64, f64::max);
    if off_plane > gamma(64) * max_v + f64::MIN_POSITIVE {
        return Ok(None);
    }
    let align = n_hat.dot(best_raw);
    if align.abs() < 0.5 * best_raw_len {
        return Ok(None);
    }
    if align < 0.0 {
        n_hat = -n_hat;
    }
    if !normal_turn_within(k, &turns, n_hat, d, tol)? {
        return Ok(None);
    }
    Ok(Some((pole, n_hat)))
}

/// Whether the direction of every turn `N(u)` (a pole patch's `q_u x q` on its collapsed
/// boundary, the limit normal's direction there, as polynomials in `u` with a bound `err` of
/// their coefficients' rounding) stays within the angle `tol / |d|` of `n_hat`, all on one
/// side of it. With `c = N . n_hat` and `e = N - c n_hat`, the angle is at most `|e| / c`
/// where `c > 0`; on Bernstein coefficients, `c(u) >= min c_k` and `|e(u)| <= max |e_k|`, each
/// coefficient within `sqrt 3 err` of the exact one, so `|d| (max |e_k| + r) <= tol (min c_k -
/// r)` proves it (`r` that distance, each side widened for the comparison's rounding). A
/// polynomial that fails on its coefficients alone is halved, as far as `2^8` pieces each: the
/// coefficients of the pieces close in on the polynomial's values. The cancel token is polled
/// at each turn and each piece examined (#28777 review).
///
/// # Errors
///
/// A cancel, never reported as `false`.
fn normal_turn_within(
    k: &Kernel,
    turns: &[([Bernstein2; 3], f64)],
    n_hat: Vec3,
    d: f64,
    tol: f64,
) -> Result<bool> {
    const DEPTH: usize = 8;
    let slack = 1.0 + 8.0 * f64::EPSILON;
    let coefficient = |t: &[Bernstein2; 3], i: usize| -> Option<Vec3> {
        let [x, y, z] = t;
        Some(Vec3::new(
            *x.coefficients().get(i)?,
            *y.coefficients().get(i)?,
            *z.coefficients().get(i)?,
        ))
    };
    // the side of `n_hat` the turns lie on: that of their largest part along it
    let largest = turns
        .iter()
        .flat_map(|(t, _)| (0..t[0].coefficients().len()).filter_map(move |i| coefficient(t, i)))
        .map(|n| n.dot(n_hat))
        .fold(0.0_f64, |m, c| if c.abs() > m.abs() { c } else { m });
    if !(largest.is_finite() && largest != 0.0) {
        return Ok(false);
    }
    let sign = largest.signum();
    let mut stack: Vec<([Bernstein2; 3], f64, usize)> =
        turns.iter().map(|(t, err)| (t.clone(), *err, 0)).collect();
    while let Some((t, err, depth)) = stack.pop() {
        k.check_cancelled(OP)?;
        let r = 3.0_f64.sqrt() * err * slack;
        let mut c_min = f64::INFINITY;
        let mut e_max = 0.0_f64;
        for i in 0..t[0].coefficients().len() {
            let Some(n) = coefficient(&t, i) else {
                return Ok(false);
            };
            let c = n.dot(n_hat);
            c_min = c_min.min(sign * c);
            e_max = e_max.max((n - c * n_hat).length());
        }
        let (c_low, e_high) = ((c_min - r) / slack, (e_max + r) * slack);
        if !(c_low.is_finite() && e_high.is_finite()) {
            return Ok(false);
        }
        if c_low > 0.0 && d.abs() * e_high * slack <= tol * c_low {
            continue;
        }
        if depth >= DEPTH {
            return Ok(false);
        }
        // a split at 1/2: `deg` levels that halve exactly and add with one rounding each
        let deg = t[0].degrees().0;
        let size = t
            .iter()
            .map(Bernstein2::max_abs_coefficient)
            .fold(0.0_f64, f64::max);
        let err = (err + gamma(deg.max(1)) * size) * slack + f64::MIN_POSITIVE;
        let [(x0, x1), (y0, y1), (z0, z1)] = [&t[0], &t[1], &t[2]].map(|p| p.split_u(0.5));
        stack.push(([x0, y0, z0], err, depth + 1));
        stack.push(([x1, y1, z1], err, depth + 1));
    }
    Ok(true)
}

/// (#28776) The strip of `s` along the side `side` of the parameter box `uv_box` (`[u0, u1,
/// v0, v1]`), as deep as half the box's first span there, so that no patch of it has a second
/// collapsed side (a single span holding both poles of a closed profile), as the pole tests
/// read a net (`[iu][iv]`, one span deep). The strip lies inside one span across the side, so
/// it is made a Bezier across it from that span's control rows alone ([`srf_band_bezier`])
/// before it is decomposed along the side (#28777 review): the work is linear in the side's
/// spans, not in the net's, and the cancel token is polled between the two. `None` where the
/// box has no strip.
///
/// # Errors
///
/// A cancel; those of the Bezier decomposition.
fn strip_of(
    k: &Kernel,
    s: &Nurb,
    uv_box: [f64; 4],
    side: PoleSide,
) -> Result<Option<Vec<Vec<Patch>>>> {
    let [u0, u1, v0, v1] = uv_box;
    // half the way from a side of the box to the next knot inside it (or its other side)
    let from_lo = |knots: &[f64], lo: f64, hi: f64| {
        0.5 * (knots.iter().copied().filter(|&x| x > lo).fold(hi, f64::min) - lo)
    };
    let from_hi = |knots: &[f64], lo: f64, hi: f64| {
        0.5 * (hi - knots.iter().copied().filter(|&x| x < hi).fold(lo, f64::max))
    };
    let strip = match side {
        PoleSide::U0 => [u0, u0 + from_lo(s.u_knots(), u0, u1), v0, v1],
        PoleSide::U1 => [u1 - from_hi(s.u_knots(), u0, u1), u1, v0, v1],
        PoleSide::V0 => [u0, u1, v0, v0 + from_lo(s.v_knots(), v0, v1)],
        PoleSide::V1 => [u0, u1, v1 - from_hi(s.v_knots(), v0, v1), v1],
    };
    if !(positive(strip[1] - strip[0]) && positive(strip[3] - strip[2])) {
        return Ok(None);
    }
    let (lo, hi, dir) = match side {
        PoleSide::U0 | PoleSide::U1 => (strip[0], strip[1], Direction::U),
        PoleSide::V0 | PoleSide::V1 => (strip[2], strip[3], Direction::V),
    };
    let Some(band) = srf_band_bezier(s, lo, hi, dir) else {
        return Ok(None);
    };
    k.check_cancelled(OP)?;
    // the pole tests compare the strip's control points, so each span is restricted to the strip
    let flat: Vec<Patch> = patches_in(&band, Some(strip))?
        .iter()
        .map(Piece::restricted)
        .collect();
    // the strip as the pole tests read a net: `[iu][iv]`, one span deep
    let ps: Vec<Vec<Patch>> = match side {
        PoleSide::U0 | PoleSide::U1 => vec![flat],
        PoleSide::V0 | PoleSide::V1 => flat.into_iter().map(|p| vec![p]).collect(),
    };
    Ok(Some(ps))
}

/// (#28777 review) The point the side `side` of the parameter box `uv_box` of `s` collapses
/// to, where it does: the strip's boundary control points coincide to rounding
/// ([`collapsed_pole`] on [`strip_of`]), so the boundary is one point and every derivative
/// along it vanishes there. That is all the limits of the normal at a collapsed boundary need
/// (`N = S_u x S_v` vanishes there and its first-order part `N1` gives the normal, turning or
/// not); whether the offset collapses there too is [`smooth_pole_boundary`]'s question, the
/// construction's. Work linear in the side's spans ([`strip_of`]), the cancel token polled at
/// each of its patches. `None` where the side does not collapse, or the box has no strip.
///
/// # Errors
///
/// A cancel; those of the Bezier decomposition.
pub(crate) fn collapsed_on_side(
    k: &Kernel,
    s: &Nurb,
    uv_box: [f64; 4],
    side: PoleSide,
) -> Result<Option<Vec3>> {
    match strip_of(k, s, uv_box, side)? {
        Some(ps) => collapsed_pole(k, &ps, side),
        None => Ok(None),
    }
}

/// [`PatchEval::point_and_normal`] on the patch of `ps` holding `(u, v)`.
#[cfg(test)]
fn point_and_normal(
    ub: &[f64],
    vb: &[f64],
    ps: &[Vec<Patch>],
    u: f64,
    v: f64,
) -> Result<(Vec3, Vec3)> {
    let patch = ps
        .get(span_of(ub, u))
        .and_then(|r| r.get(span_of(vb, v)))
        .ok_or_else(|| invalid("no patch at the parameter"))?;
    PatchEval::of(patch).point_and_normal(u, v)
}

/// [`PatchEval::point_and_normal`] on the patch holding `(u, v)`, its [`PatchEval`] made once
/// for every point a net samples on it.
fn point_and_normal_in(
    ub: &[f64],
    vb: &[f64],
    evals: &[Vec<PatchEval>],
    u: f64,
    v: f64,
) -> Result<(Vec3, Vec3)> {
    evals
        .get(span_of(ub, u))
        .and_then(|r| r.get(span_of(vb, v)))
        .ok_or_else(|| invalid("no patch at the parameter"))?
        .point_and_normal(u, v)
}

/// `work(k, i)` for every `i` in `0..n`, in item order, or the first item's error: on threads
/// beside each other where the kernel shares items out ([`crate::beside::work_beside`]), each
/// item's counted work then added to `k`, else one after another on `k`, stopping at the first
/// error. The items are independent (a row of a net's points, a row of its patches'
/// certificates), so the answers are the same either way.
fn each_beside<T: Send>(
    k: &Kernel,
    n: usize,
    work: impl Fn(&Kernel, usize) -> Result<T> + Sync,
) -> Result<Vec<T>> {
    if n > 1 && !crate::beside::declines(k) {
        if let Some(made) = crate::beside::work_beside(k, n, &work) {
            return made
                .into_iter()
                .map(|(answer, counted)| {
                    k.work_counters.add_counted(&counted);
                    answer
                })
                .collect::<Vec<_>>()
                .into_iter()
                .collect();
        }
    }
    (0..n).map(|i| work(k, i)).collect()
}

/// A rational patch's weight and its two first derivatives.
/// A point and unit normal at each point of an `N` by `N` grid.
type PointsAndNormals<const N: usize> = [[(Vec3, Vec3); N]; N];

type WeightDerivs = (Bernstein2, Bernstein2, Bernstein2);

/// What [`PatchEval::point_and_normal`] evaluates on one patch, made once per patch: the
/// derivative patches, and on a patch with a pole the shifted patch divided by the vanishing
/// parameter.
struct PatchEval {
    range: [f64; 4],
    /// The patch's own form; the error a pole's shift gives, returned at every point of the
    /// patch as before.
    form: Result<PatchForm>,
}

enum PatchForm {
    /// A pole at `side`, in its `V1` coordinates: `q`, `q_u`, `q_v`, and the weight's.
    Pole {
        side: PoleSide,
        pole: Vec3,
        q: Bernstein3,
        qu: Bernstein3,
        qdv: Bernstein3,
        w: Option<WeightDerivs>,
    },
    /// `P`, `P_u`, `P_v`, and the weight's.
    Plain {
        p: Bernstein3,
        pu: Bernstein3,
        pv: Bernstein3,
        w: Option<WeightDerivs>,
    },
}

impl PatchEval {
    fn of(patch: &Patch) -> Self {
        let weight = |w: &Bernstein2| (w.clone(), w.deriv_u(), w.deriv_v());
        let pole_form = || -> Result<Option<PatchForm>> {
            let Some((side, pole)) = detect_pole(patch) else {
                return Ok(None);
            };
            let (p_shifted, _) = shift_and_zero_pole(patch, side, pole)?;
            let p_v1 = side.to_v1_vec(&p_shifted);
            let w_v1 = patch.w.as_ref().map(|w| side.to_v1_scalar(w));
            Ok(div_v1_3(&p_v1).map(|q| PatchForm::Pole {
                side,
                pole,
                qu: deriv_u3(&q),
                qdv: deriv_v3(&q),
                q,
                w: w_v1.as_ref().map(weight),
            }))
        };
        let form = pole_form().map(|f| {
            f.unwrap_or_else(|| PatchForm::Plain {
                pu: deriv_u3(&patch.p),
                pv: deriv_v3(&patch.p),
                p: patch.p.clone(),
                w: patch.w.as_ref().map(weight),
            })
        });
        Self {
            range: patch.range,
            form,
        }
    }

    /// [`Self::point_and_normal`] at every `(us[i], vs[j])` of this patch, as `out[i][j]`, each
    /// Bernstein form evaluated on the whole grid at once ([`Bernstein2::values_on`]) rather
    /// than by de Casteljau at each point: the same values to a few ULPs. `None` for a patch
    /// with a pole (its own limit form, point by point) or one whose form failed; the error
    /// of a point whose normal vanishes.
    fn points_and_normals_on<const N: usize>(
        &self,
        us: &[f64; N],
        vs: &[f64; N],
    ) -> Option<Result<PointsAndNormals<N>>> {
        let Ok(PatchForm::Plain { p, pu, pv, w }) = self.form.as_ref() else {
            return None;
        };
        let ss: [f64; N] =
            core::array::from_fn(|i| local(self.range, us.get(i).copied().unwrap_or(0.0), 0.0).0);
        let ts: [f64; N] =
            core::array::from_fn(|j| local(self.range, 0.0, vs.get(j).copied().unwrap_or(0.0)).1);
        let grid = |b: &Bernstein2| {
            let (du, dv) = b.degrees();
            b.values_on(&basis_table(du, &ss)?, &basis_table(dv, &ts)?)
        };
        // a vector's coordinates are of one degree: one pair of tables serves the three
        let grid3 = |b: &Bernstein3| {
            let [x, y, z] = b;
            let (du, dv) = x.degrees();
            let (bu, bv) = (basis_table(du, &ss)?, basis_table(dv, &ts)?);
            Some([
                x.values_on(&bu, &bv)?,
                y.values_on(&bu, &bv).or_else(|| grid(y))?,
                z.values_on(&bu, &bv).or_else(|| grid(z))?,
            ])
        };
        let (gp, gu, gv) = (grid3(p)?, grid3(pu)?, grid3(pv)?);
        let gw = match w {
            None => None,
            Some((w, wu, wdv)) => Some((grid(w)?, grid(wu)?, grid(wdv)?)),
        };
        let at3 = |g: &[[[f64; N]; N]; 3], i: usize, j: usize| {
            let [x, y, z] = g;
            let pick = |a: &[[f64; N]; N]| a.get(i).and_then(|r| r.get(j)).copied();
            Some(Vec3::new(pick(x)?, pick(y)?, pick(z)?))
        };
        let at1 = |a: &[[f64; N]; N], i: usize, j: usize| a.get(i).and_then(|r| r.get(j)).copied();
        let mut out = [[(Vec3::default(), Vec3::default()); N]; N];
        for (i, row) in out.iter_mut().enumerate() {
            for (j, slot) in row.iter_mut().enumerate() {
                let (p, pu, pv) = (at3(&gp, i, j)?, at3(&gu, i, j)?, at3(&gv, i, j)?);
                let (point, au, av) = match &gw {
                    None => (p, pu, pv),
                    Some((w, wu, wdv)) => {
                        let (wv, wu, wdv) = (at1(w, i, j)?, at1(wu, i, j)?, at1(wdv, i, j)?);
                        (p * (1.0 / wv), pu * wv - p * wu, pv * wv - p * wdv)
                    }
                };
                let n = au.cross(av);
                let len = n.length();
                if !positive(len) {
                    return Some(Err(SolidError::Degenerate {
                        operation: OP,
                        entity: None,
                    }));
                }
                *slot = (point, n * (1.0 / len));
            }
        }
        Some(Ok(out))
    }

    /// The point `S` and unit normal `n` (`S_u x S_v`, normalised) of the surface at `(u, v)`
    /// on this patch. On a patch with a collapsed boundary side (order-1 pole), factors out
    /// the vanishing boundary parameter so the exact limit normal is evaluated all the way to
    /// the pole.
    fn point_and_normal(&self, u: f64, v: f64) -> Result<(Vec3, Vec3)> {
        let (s, t) = local(self.range, u, v);
        let degenerate = || SolidError::Degenerate {
            operation: OP,
            entity: None,
        };
        match self.form.as_ref().map_err(Clone::clone)? {
            PatchForm::Pole {
                side,
                pole,
                q,
                qu,
                qdv,
                w,
            } => {
                let (sc, tc) = side.to_v1_uv(s, t);
                let l = 1.0 - tc;
                let qv_pt = eval3(q, sc, tc);
                let qu = eval3(qu, sc, tc);
                let qdv = eval3(qdv, sc, tc);
                let (point, au_tilde, av) = match w {
                    None => (*pole + qv_pt * l, qu, qdv * l - qv_pt),
                    Some((w, wu, wdv)) => {
                        let wv = w.eval(sc, tc);
                        let wu = wu.eval(sc, tc);
                        let wdv = wdv.eval(sc, tc);
                        (
                            *pole + qv_pt * (l / wv),
                            qu * wv - qv_pt * wu,
                            (qdv * wv - qv_pt * wdv) * l - qv_pt * wv,
                        )
                    }
                };
                let n = au_tilde.cross(av) * side.normal_sign();
                let len = n.length();
                if !positive(len) {
                    return Err(degenerate());
                }
                Ok((point, n * (1.0 / len)))
            }
            PatchForm::Plain { p, pu, pv, w } => {
                let p = eval3(p, s, t);
                let pu = eval3(pu, s, t);
                let pv = eval3(pv, s, t);
                let (point, au, av) = match w {
                    None => (p, pu, pv),
                    Some((w, wu, wdv)) => {
                        let wv = w.eval(s, t);
                        let wu = wu.eval(s, t);
                        let wdv = wdv.eval(s, t);
                        (p * (1.0 / wv), pu * wv - p * wu, pv * wv - p * wdv)
                    }
                };
                let n = au.cross(av);
                let len = n.length();
                if !positive(len) {
                    return Err(degenerate());
                }
                Ok((point, n * (1.0 / len)))
            }
        }
    }
}

/// Each patch's [`PatchEval`], as `ps` is laid out.
fn patch_evals(ps: &[Vec<Patch>]) -> Vec<Vec<PatchEval>> {
    ps.iter()
        .map(|row| row.iter().map(PatchEval::of).collect())
        .collect()
}

/// A certified offset: the B-spline and the bound on its distance from the exact
/// offset point at every parameter.
#[derive(Debug, Clone)]
pub struct CertifiedOffset {
    /// The B-spline `G`, over the base's parameter domain: bicubic, or (#28775) a turned net of
    /// degree up to [`MAX_NET_DEGREE`] along its profile.
    pub surface: Nurb,
    /// The certified bound of `|G(u, v) - (S + d n)(u, v)|` over the domain.
    pub bound: f64,
    /// The bound a record of the sheet states for `G` at the base's own parameters: the value
    /// [`offset_net_bound`] proves from the two nets under the identity map, bit for bit, taken
    /// from the construction's own last round ([`record_bound`]). `None` for a sampled net, or
    /// where that round could not give it (the record's writer then proves it).
    pub record_bound: Option<f64>,
    /// (#28775) Whether the net is the base's circles turned ([`revolution`]): across its every
    /// joint of full multiplicity its normal turns exactly as the base's does. Such a joint is
    /// one of the base's circles, or a knot of the profile where the net holds the offset's
    /// one-sided derivatives (tangent continuous where the profile is, a crease only where the
    /// base's is). A general net's normal can turn within its bound at such a joint.
    pub circle_joints: bool,
}

/// Why a face whose normal jumps inside it has no offset.
const CREASED: &str = "a crease inside the face: its offset is not one surface";

/// The knots of `G` in one direction: the base's breakpoints `breaks` (an interior one
/// of multiplicity `m` in the base's degree `deg` taken `3 - min(deg - m - 1, 2)` times,
/// so `G` keeps the normal's continuity) and the inserted `extra` knots (simple). An
/// interior breakpoint of multiplicity `deg` (the net only `C0` in its parameter) is a
/// crease unless `smooth` says its joint was proved tangent continuous ([`joint_meets`]), or its
/// two sides' offsets near enough to meet half way ([`joint_meeting`]): then the normal is `C0`
/// there, or as good as, and `G` takes it `3` times.
fn offset_knots(
    breaks: &[f64],
    mults: &[usize],
    smooth: &[bool],
    deg: usize,
    extra: &[f64],
) -> Result<Vec<f64>> {
    let (Some(&lo), Some(&hi)) = (breaks.first(), breaks.last()) else {
        return Err(invalid("no breakpoints"));
    };
    let mut interior: Vec<(f64, usize)> = Vec::new();
    for ((&x, &m), at) in breaks
        .iter()
        .skip(1)
        .take(breaks.len().saturating_sub(2))
        .zip(mults)
        .zip(0..)
    {
        // the normal is C^(deg - m - 1) there; at multiplicity deg C0 where the joint
        // was proved tangent continuous
        let cont = match deg.checked_sub(m + 1) {
            Some(c) => c,
            None if m == deg && smooth.get(at) == Some(&true) => 0,
            None => return Err(invalid(CREASED)),
        };
        interior.push((x, DEGREE - cont.min(DEGREE - 1)));
    }
    interior.extend(extra.iter().map(|&x| (x, 1)));
    interior.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut k = vec![lo; DEGREE + 1];
    for (x, m) in interior {
        k.extend(core::iter::repeat_n(x, m));
    }
    k.extend(core::iter::repeat_n(hi, DEGREE + 1));
    Ok(k)
}

/// How the offsets of the two sides of one of the base's interior breakpoints meet there, `tol`
/// being the offset's tolerance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Meeting {
    /// Within `tol / 2` as [`joint_meets`] proves it: the net takes the offset of the side its
    /// point falls on.
    Met,
    /// Not proved so, but within `tol`: the net takes the point half way between the two sides'
    /// offsets ([`middle`] of [`offsets_beside`]), at most `tol / 2` from each. Where such a joint
    /// crosses another, four offsets meet ([`crossings_meet`]).
    Halfway,
    /// Farther apart, not proved, or not asked (a knot of another multiplicity than the degree).
    Apart,
}

/// How the joint of `ps` at the interior breakpoint `at` meets, its arguments [`joint_meets`]'s.
///
/// The one net is certified against the offsets of both sides, so their gap at the joint is an
/// error it cannot fit away. Where the net takes one side's offset there, the other side has the
/// whole gap, and [`joint_meets`] holds that to `tol / 2` so that as much is left for the fit.
/// Where it takes the middle, each side has half the gap, so the gap may be `tol` with as much
/// left (solidcraft#41656: a fitted patch turns very slightly across one of its own knot lines).
///
/// The gap at the angle `theta` between the normals is `2 |d| sin(theta / 2)`: at most `tol`
/// exactly where `sin(theta / 2) <= h = tol / (2 |d|)`, which for `theta` below a right angle is
/// `sin theta <= 2 h sqrt(1 - h^2)`. [`joint_meets`] proves `sin theta <= t / (2 sqrt 2 |d|)` for
/// the tolerance `t` it is given (it bounds the gap for every angle below a right one, so at a
/// small one it asks `sqrt 2` more than its `t / 2` needs), so it is asked for
/// `t = 2 sqrt 2 tol sqrt(1 - h^2)`.
///
/// # Errors
///
/// Those of [`joint_meets`].
fn joint_meeting(
    ps: &[Vec<Patch>],
    along_u: bool,
    at: usize,
    d: f64,
    tol: f64,
    b: &Binomials,
) -> Result<Meeting> {
    if joint_meets(ps, along_u, at, d, tol, b)? {
        return Ok(Meeting::Met);
    }
    let h = 0.5 * tol / d.abs();
    // (past a right angle, a tolerance wider than the offset is far, the sine says nothing)
    if !(h.is_finite() && h * h < 0.5) {
        return Ok(Meeting::Apart);
    }
    let asked = 2.0 * core::f64::consts::SQRT_2 * tol * (1.0 - h * h).sqrt();
    Ok(if joint_meets(ps, along_u, at, d, asked, b)? {
        Meeting::Halfway
    } else {
        Meeting::Apart
    })
}

/// For each of the `n` Greville points of the net's knots `k`, where it lies on a joint of the base
/// that meets (its [`DEGREE`] knots are all that joint's): the index of the base's span that
/// starts there, and how the joint meets. `None` for every other point. `joints[i]` is the
/// meeting at `breaks[i + 1]`.
fn joint_points(
    k: &[f64],
    n: usize,
    breaks: &[f64],
    joints: &[Meeting],
) -> Vec<Option<(usize, Meeting)>> {
    let joint_at = |i: usize| -> Option<(usize, Meeting)> {
        let knots = k.get(i + 1..=i + DEGREE)?;
        let x = *knots.first()?;
        if knots.iter().any(|&y| y != x) {
            return None;
        }
        let at = breaks.iter().position(|&t| t == x)?;
        let joint = *joints.get(at.checked_sub(1)?)?;
        (joint != Meeting::Apart).then_some((at, joint))
    };
    (0..n).map(joint_at).collect()
}

/// The offsets by `d` of the base's patches that meet at `(u, v)`: those of the two spans either
/// side of the joint in each direction whose `after` names the span after one ([`joint_points`]),
/// of the span holding the parameter, twice, in a direction whose `after` names none.
///
/// # Errors
///
/// Those of [`PatchEval::point_and_normal`].
fn offsets_beside(
    [ub, vb]: [&[f64]; 2],
    evals: &[Vec<PatchEval>],
    [u, v]: [f64; 2],
    after: [Option<usize>; 2],
    d: f64,
) -> Result<[Vec3; 4]> {
    let spans = |breaks: &[f64], x: f64, after: Option<usize>| match after {
        Some(at) => [at.saturating_sub(1), at],
        None => [span_of(breaks, x); 2],
    };
    let offset = |iu: usize, iv: usize| -> Result<Vec3> {
        let (point, n) = evals
            .get(iu)
            .and_then(|r| r.get(iv))
            .ok_or_else(|| invalid("no patch beside a joint"))?
            .point_and_normal(u, v)?;
        Ok(point + n * d)
    };
    let ([u0, u1], [v0, v1]) = (spans(ub, u, after[0]), spans(vb, v, after[1]));
    Ok([
        offset(u0, v0)?,
        offset(u0, v1)?,
        offset(u1, v0)?,
        offset(u1, v1)?,
    ])
}

/// The mean of four points.
fn middle([a, b, c, e]: [Vec3; 4]) -> Vec3 {
    (a + b + c + e) * 0.25
}

/// Whether the net can pass every point where a joint met [`Meeting::Halfway`] crosses another
/// joint. Four offsets meet there, and the net takes their mean; two joints that each meet within
/// `tol` can leave one of the four up to `tol` from it, with nothing left for the fit. Asked of
/// each is `tol / sqrt 2`: as far as two joints met [`Meeting::Met`] can leave one, `tol / (2 sqrt
/// 2)` each ([`joint_meets`]). Joints that cross at a right angle turn the normal about two
/// perpendicular lines, and four offsets there are within that of their mean whenever the joints
/// meet. Past it the face is refused as creased, before any net is refined at a point it cannot
/// come nearer.
///
/// # Errors
///
/// Those of [`offsets_beside`].
fn crossings_meet(
    [ub, vb]: [&[f64]; 2],
    evals: &[Vec<PatchEval>],
    [joints_u, joints_v]: [&[Meeting]; 2],
    d: f64,
    tol: f64,
) -> Result<bool> {
    for (iu, &ju) in (1..).zip(joints_u) {
        for (iv, &jv) in (1..).zip(joints_v) {
            let joints = [ju, jv];
            if joints.contains(&Meeting::Apart) || !joints.contains(&Meeting::Halfway) {
                continue;
            }
            let (Some(&u), Some(&v)) = (ub.get(iu), vb.get(iv)) else {
                return Err(invalid("no breakpoint at a joint"));
            };
            let four = offsets_beside([ub, vb], evals, [u, v], [Some(iu), Some(iv)], d)?;
            let mean = middle(four);
            let near = tol * core::f64::consts::FRAC_1_SQRT_2;
            // (a distance that is no number is not near)
            if !four.iter().all(|&o| (o - mean).length() <= near) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The most pieces [`joint_meets`] splits one joint's edge into.
const MAX_JOINT_PIECES: usize = 256;

/// Whether the joint of `ps` at the interior breakpoint `at` of the u (`along_u`) or v
/// breakpoints, a knot of multiplicity the base's degree (where its net is only `C0` in the
/// parameter), is tangent continuous closely enough that the offsets of its two sides meet
/// there within half the offset's tolerance `tol` at the distance `d`: then its offset is
/// one surface, `C0` across the joint, and [`certified_offset`] certifies it as any other
/// breakpoint. A knot's multiplicity is not the joint's geometry: an exact extension's joint
/// (Natural, Tangent, Ruled) is of multiplicity `p` and tangent continuous.
///
/// The comparison is of the two one-sided normals along the joint's edge, `n_L` and `n_R`
/// (the patches' reduced normals [`reduced_normal`], of the one-sided derivatives across
/// the joint and the common one along it), as Bernstein polynomials of the edge's parameter:
/// `D = n_L . n_R`, `C = n_L x n_R` and `Y = |n_L|^2 |n_R|^2`. Where every coefficient of
/// `D` is positive the angle `theta` between the unit normals is below a right angle, and
/// where `|C| <= s sqrt(Y)` on the piece (the norm of `C`'s components' largest coefficients
/// against `Y`'s smallest, each with its rounding) `sin theta <= s`, so the offset points'
/// gap `|d| |n_L - n_R| = 2 |d| sin(theta / 2) <= sqrt 2 |d| sin theta`; `s = tol / (2 sqrt
/// 2 |d|)` holds the gap to `tol / 2`. An edge piece not proved so is halved (an explicit
/// stack, at most [`MAX_JOINT_PIECES`] pieces); a piece whose end shows the jump (`D` not
/// positive, or `|C| > s sqrt(Y)` there) ends the test: a crease.
fn joint_meets(
    ps: &[Vec<Patch>],
    along_u: bool,
    at: usize,
    d: f64,
    tol: f64,
    b: &Binomials,
) -> Result<bool> {
    let before = at
        .checked_sub(1)
        .ok_or_else(|| invalid("a joint at the domain's end"))?;
    patches_meet(joint_pairs(ps, along_u, before, at)?, along_u, d, tol, b)
}

/// The patches either side of the joint between patch row (`along_u`) or column `before` and
/// `after` of `ps`, left then right, along the joint.
fn joint_pairs(
    ps: &[Vec<Patch>],
    along_u: bool,
    before: usize,
    after: usize,
) -> Result<Vec<(&Patch, &Patch)>> {
    if along_u {
        let (Some(left), Some(right)) = (ps.get(before), ps.get(after)) else {
            return Err(invalid("no patch row at the joint"));
        };
        Ok(left.iter().zip(right.iter()).collect())
    } else {
        ps.iter()
            .map(|row| match (row.get(before), row.get(after)) {
                (Some(l), Some(r)) => Ok((l, r)),
                _ => Err(invalid("no patch column at the joint")),
            })
            .collect()
    }
}

/// Whether `s` closes on itself in u (`along_u`) or v: its last row (column) of control
/// points is its first, and the joint where they meet, its last patches' high end against
/// its first patches' low end, is proved tangent continuous as [`joint_meets`] proves an
/// interior one (to half `tol` at the distance `d`), with its two boundary curves within
/// half `tol` of each other (`BSplineSurface::boundary_gap_bound`). Its offset is then
/// closed and tangent continuous across that seam, as the offset of any other proved joint
/// is, and [`certified_offset`] builds it so ([`close_seam`]): the seam is the
/// parametrisation's, not the surface's (a closed outline's sweep or closed-form round,
/// even when its endpoints differ by floating-point rounding, #29345).
///
/// # Errors
///
/// Those of the closure bound and the joint's test.
fn seam_meets(s: &Nurb, along_u: bool, d: f64, tol: f64) -> Result<bool> {
    if !positive(tol) {
        return Ok(false);
    }
    let bs = crate::nurbs::b_spline_surface::p1::BSplineSurface::from_nurb(s.clone(), false);
    let param = if along_u {
        crate::nurbs::b_spline_surface::SurfParamType::U
    } else {
        crate::nurbs::b_spline_surface::SurfParamType::V
    };
    let Some(gap) = bs.boundary_gap_bound(param)? else {
        return Ok(false);
    };
    if !matches!(
        gap.partial_cmp(&(0.5 * tol)),
        Some(core::cmp::Ordering::Less | core::cmp::Ordering::Equal)
    ) {
        return Ok(false);
    }
    seam_normals_within(s, along_u, d, tol)
}

/// Whether the unit normals along the two boundary edges of `s` in `along_u`'s direction
/// stay close enough for an offset by `d` to leave their seam within `tol / 2` everywhere
/// along it (`|d| * |n_lo - n_hi| <= tol / 2`, proved on the first and last Bezier
/// patches by [`patches_meet`], without samples). `true` when `d == 0.0`.
///
/// # Errors
///
/// Those of the Bezier decomposition and of the normal-continuity check.
pub fn seam_normals_within(s: &Nurb, along_u: bool, d: f64, tol: f64) -> Result<bool> {
    if !d.is_finite() || !positive(tol) {
        return Ok(false);
    }
    if d == 0.0 {
        return Ok(true);
    }
    let b = Binomials::new();
    let (_, _, ps) = patches(s)?;
    let count = if along_u {
        ps.len()
    } else {
        ps.first().map_or(0, Vec::len)
    };
    let Some(last) = count.checked_sub(1) else {
        return Ok(false);
    };
    patches_meet(joint_pairs(&ps, along_u, last, 0)?, along_u, d, tol, &b)
}

/// Whether every interior joint of `s` at which its net is only `C0` in its parameter (a knot
/// of multiplicity its degree) is proved tangent continuous closely enough that the offsets of
/// its two sides by `d` meet within half of `tol` there ([`joint_meets`], the proof
/// [`certified_offset`] gives such a joint): then the offset of `s` is one tangent continuous
/// surface, and a net certified for it keeps that joint as its own `C0` knot, not a crease.
/// `true` for a net with no such joint.
///
/// # Errors
///
/// Those of the Bezier decomposition and of the proof.
pub fn c0_joints_meet(s: &Nurb, d: f64, tol: f64) -> Result<bool> {
    if !d.is_finite() || !positive(tol) {
        return Ok(false);
    }
    let b = Binomials::new();
    let (p, q) = s.degrees();
    let (_, u_mults) = breakpoints(s.u_knots(), p)?;
    let (_, v_mults) = breakpoints(s.v_knots(), q)?;
    let (_, _, ps) = patches(s)?;
    for (mults, deg, along_u) in [(&u_mults, p, true), (&v_mults, q, false)] {
        for (&m, at) in mults.iter().zip(1..) {
            if m >= deg && !joint_meets(&ps, along_u, at, d, tol, &b)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether the boundary edge `side` of `s` (and when `d != 0`, its offset `S + d N`
/// along that boundary edge) is proved to lie on `q` and on `q`'s nappe within `tol`
/// everywhere along the boundary edge, in exact 1D Bernstein arithmetic without samples.
///
/// For `d == 0`, checks `s`'s boundary curve against `q` (cone, cylinder or sphere) directly
/// to `tol`.
/// For `d != 0`, restricted to cylinders (`tan_angle == 0`) and spheres, where the outward
/// unit normal is purely radial so `N_Q(S) == N_Q(F)` identically for a point `S` off its
/// foot `F` on `q_base`. Shifts `q` along its outward normal by `-sign * d` (trying both
/// signs `±1`) to `q_base`, proves `s`'s boundary curve lies on `q_base` within `tol / 2` (on
/// both `q_base`'s and `q`'s nappes), and proves the surface normal along `side` aligns with
/// `sign * ∇q_base` so that `|d| * |N_S - sign * N_q| <= tol / 2` everywhere along the
/// boundary edge. By the triangle inequality, `dist(S + d N_S, Q) <= tol` everywhere along
/// the boundary edge.
///
/// # Errors
///
/// Those of the Bezier decomposition and of the Bernstein arithmetic.
pub fn boundary_lies_on_quadric(
    s: &Nurb,
    side: crate::surface::side::BoxSide,
    d: f64,
    q: &crate::surface::implicit::Implicit,
    tol: f64,
) -> Result<bool> {
    use crate::surface::implicit::Implicit;
    use crate::surface::side::BoxSide;

    if !(d.is_finite() && positive(tol)) {
        return Ok(false);
    }
    if d == 0.0 {
        if !matches!(q, Implicit::Cone { .. } | Implicit::Sphere { .. }) {
            return Ok(false);
        }
    } else if !matches!(
        q,
        Implicit::Sphere { .. } | Implicit::Cone { tan_angle: 0.0, .. }
    ) {
        return Ok(false);
    }
    let b = Binomials::new();
    let (_, _, ps) = patches(s)?;
    let boundary: Vec<&Patch> = match side {
        BoxSide::UMin => ps.first().map(|r| r.iter().collect()).unwrap_or_default(),
        BoxSide::UMax => ps.last().map(|r| r.iter().collect()).unwrap_or_default(),
        BoxSide::VMin => ps.iter().filter_map(|r| r.first()).collect(),
        BoxSide::VMax => ps.iter().filter_map(|r| r.last()).collect(),
    };
    if boundary.is_empty() {
        return Ok(false);
    }
    let restrict2 = |f: &Bernstein2| match side {
        BoxSide::UMin => f.restrict(0.0, 0.0, 0.0, 1.0),
        BoxSide::UMax => f.restrict(1.0, 1.0, 0.0, 1.0),
        BoxSide::VMin => f.restrict(0.0, 1.0, 0.0, 0.0),
        BoxSide::VMax => f.restrict(0.0, 1.0, 1.0, 1.0),
    };
    let restrict_vec = |f: &Bernstein3| match side {
        BoxSide::UMin => restrict3(f, 0.0, 0.0, 0.0, 1.0),
        BoxSide::UMax => restrict3(f, 1.0, 1.0, 0.0, 1.0),
        BoxSide::VMin => restrict3(f, 0.0, 1.0, 0.0, 0.0),
        BoxSide::VMax => restrict3(f, 0.0, 1.0, 1.0, 1.0),
    };
    let along_u = matches!(side, BoxSide::UMin | BoxSide::UMax);
    let edges: Vec<(Bernstein3, Bernstein2, &Patch)> = boundary
        .into_iter()
        .map(|patch| {
            let ep = restrict_vec(&patch.p);
            let ew = patch
                .w
                .as_ref()
                .map_or_else(|| Bernstein2::constant(1.0), restrict2);
            (ep, ew, patch)
        })
        .collect();
    if d == 0.0 {
        for (ep, ew, _) in &edges {
            if !curve_on_quadric(ep, ew, q, q, along_u, tol, &b)? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    let s_limit = tol / (2.0 * core::f64::consts::SQRT_2 * d.abs());
    if !(s_limit.is_finite() && positive(s_limit)) {
        return Ok(false);
    }
    for sign in [1.0_f64, -1.0_f64] {
        let Some(q_base) = shifted_quadric(q, -sign * d) else {
            continue;
        };
        let mut all_ok = true;
        for (ep, ew, patch) in &edges {
            if !curve_on_quadric(ep, ew, &q_base, q, along_u, 0.5 * tol, &b)? {
                all_ok = false;
                break;
            }
            let nl = restrict_vec(&factored_reduced_normal(patch, &b)?);
            let Some(nq) = quadric_boundary_normal(ep, ew, &q_base, &b)? else {
                all_ok = false;
                break;
            };
            let nr = scale3(&nq, sign);
            if !normals_align(nl, nr, along_u, s_limit, &b)? {
                all_ok = false;
                break;
            }
        }
        if all_ok {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `q` shifted along its outward normal by `shift` (`None` if a sphere or cylinder collapses,
/// or for a tilted cone / non-quadric implicit).
fn shifted_quadric(
    q: &crate::surface::implicit::Implicit,
    shift: f64,
) -> Option<crate::surface::implicit::Implicit> {
    use crate::surface::implicit::Implicit;
    match *q {
        Implicit::Sphere { centre, radius } => {
            let r = radius + shift;
            (r.is_finite() && positive(r)).then_some(Implicit::Sphere { centre, radius: r })
        }
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle: 0.0,
        } => {
            let r = radius + shift;
            (r.is_finite() && positive(r)).then_some(Implicit::Cone {
                origin,
                axis,
                radius: r,
                tan_angle: 0.0,
            })
        }
        Implicit::Cone { .. } | Implicit::Plane { .. } | Implicit::Torus { .. } => None,
    }
}

/// Whether the 1D homogeneous Bezier curve `p / w` lies within `budget` of `q_check` and on
/// both `q_check`'s and `q_target`'s positive nappes everywhere along its parameter
/// (`along_u` means the fixed direction is `u`, so the curve varies in `v`).
fn curve_on_quadric(
    p: &Bernstein3,
    w: &Bernstein2,
    q_check: &crate::surface::implicit::Implicit,
    q_target: &crate::surface::implicit::Implicit,
    along_u: bool,
    budget: f64,
    b: &Binomials,
) -> Result<bool> {
    use crate::surface::implicit::Implicit;
    let split2 = |g: &Bernstein2| {
        if along_u {
            g.split_v(0.5)
        } else {
            g.split_u(0.5)
        }
    };
    let split3 = |f: &Bernstein3| -> (Bernstein3, Bernstein3) {
        let [x, y, z] = f;
        let (x0, x1) = split2(x);
        let (y0, y1) = split2(y);
        let (z0, z1) = split2(z);
        ([x0, y0, z0], [x1, y1, z1])
    };
    let mut stack = vec![(p.clone(), w.clone())];
    let mut pieces = 1_usize;
    while let Some((cp, cw)) = stack.pop() {
        let w_min = cw.min_coefficient();
        let w_max = cw.max_abs_coefficient();
        if !(positive(w_min) && w_max.is_finite()) {
            return Ok(false);
        }
        let (passed, refuted) = match (*q_check, *q_target) {
            (
                Implicit::Sphere { centre, radius },
                Implicit::Sphere {
                    radius: target_r, ..
                },
            ) => {
                if !(positive(radius) && positive(target_r)) {
                    return Ok(false);
                }
                let oc = [cw.scale(centre.x), cw.scale(centre.y), cw.scale(centre.z)];
                let dx = sub3(&cp, &oc, b)?;
                let r_sq = dot(&dx, &dx, b)?;
                let target = cw.mul(&cw, b)?.scale(radius * radius);
                let diff = r_sq.sub(&target, b)?;
                let mp = dx
                    .iter()
                    .map(Bernstein2::max_abs_coefficient)
                    .fold(0.0_f64, f64::max);
                let err = gamma(64) * (9.0 * mp * mp + radius * radius * w_max * w_max);
                let lhs = diff.max_abs_coefficient() + err;
                let rhs = budget * radius * w_min * w_min;
                let end_far = |v: f64| {
                    // |r^2 - R^2| = |r - R| (r + R): at an end, if |diff| - err > budget * (mp + R * w_max) * w_max,
                    // then |r - R| > budget there
                    v.abs() - err > budget * (3.0 * mp + radius * w_max) * w_max
                };
                let first = diff.coefficients().first().copied().unwrap_or(0.0);
                let last = diff.coefficients().last().copied().unwrap_or(0.0);
                (
                    lhs.is_finite() && rhs.is_finite() && lhs <= rhs,
                    end_far(first) || end_far(last),
                )
            }
            (
                Implicit::Cone {
                    origin,
                    axis,
                    radius,
                    tan_angle,
                },
                Implicit::Cone {
                    radius: target_r, ..
                },
            ) => {
                let oc = [cw.scale(origin.x), cw.scale(origin.y), cw.scale(origin.z)];
                let dx = sub3(&cp, &oc, b)?;
                let a = [
                    Bernstein2::constant(axis.x),
                    Bernstein2::constant(axis.y),
                    Bernstein2::constant(axis.z),
                ];
                let z = dot(&dx, &a, b)?;
                let az = [z.scale(axis.x), z.scale(axis.y), z.scale(axis.z)];
                let r_vec = sub3(&dx, &az, b)?;
                let r_sq = dot(&r_vec, &r_vec, b)?;
                let r_at_z = if tan_angle == 0.0 {
                    cw.scale(radius)
                } else {
                    cw.scale(radius).add(&z.scale(tan_angle), b)?
                };
                let r_target_z = if tan_angle == 0.0 {
                    cw.scale(target_r)
                } else {
                    cw.scale(target_r).add(&z.scale(tan_angle), b)?
                };
                let mp = dx
                    .iter()
                    .map(Bernstein2::max_abs_coefficient)
                    .fold(0.0_f64, f64::max);
                let err_r = gamma(64) * (radius.abs() * w_max + tan_angle.abs() * 3.0 * mp);
                let err_rt = gamma(64) * (target_r.abs() * w_max + tan_angle.abs() * 3.0 * mp);
                let r_min = r_at_z.min_coefficient() - err_r;
                let rt_min = r_target_z.min_coefficient() - err_rt;
                let end_neg = |f: &Bernstein2, er: f64| {
                    let c0 = f.coefficients().first().copied().unwrap_or(0.0);
                    let c1 = f.coefficients().last().copied().unwrap_or(0.0);
                    c0 + er <= 0.0 || c1 + er <= 0.0
                };
                if end_neg(&r_at_z, err_r) || end_neg(&r_target_z, err_rt) {
                    (false, true)
                } else if !(positive(r_min) && positive(rt_min)) {
                    (false, false)
                } else {
                    let target = r_at_z.mul(&r_at_z, b)?;
                    let diff = r_sq.sub(&target, b)?;
                    let r_max = r_at_z.max_abs_coefficient();
                    let err = gamma(64) * (27.0 * mp * mp + r_max * r_max);
                    let sec = (1.0 + tan_angle * tan_angle).sqrt();
                    let lhs = diff.max_abs_coefficient() + err;
                    let rhs = budget * sec * w_min * r_min;
                    let end_far =
                        |v: f64| v.abs() - err > budget * sec * w_max * (3.0 * mp + r_max);
                    let first = diff.coefficients().first().copied().unwrap_or(0.0);
                    let last = diff.coefficients().last().copied().unwrap_or(0.0);
                    (
                        lhs.is_finite() && rhs.is_finite() && lhs <= rhs,
                        end_far(first) || end_far(last),
                    )
                }
            }
            _ => return Ok(false),
        };
        if passed {
            continue;
        }
        if refuted {
            return Ok(false);
        }
        pieces = pieces.saturating_add(1);
        if pieces > MAX_JOINT_PIECES {
            return Ok(false);
        }
        let (p0, p1) = split3(&cp);
        let (w0, w1) = split2(&cw);
        stack.push((p0, w0));
        stack.push((p1, w1));
    }
    Ok(true)
}

/// Exact 1D Bernstein polynomial in the direction of `q`'s outward normal along the
/// homogeneous curve `p / w` for a cylinder (`tan_angle == 0`) or sphere (`None` for a
/// tilted cone or non-quadric implicit). Because cylinders and spheres have purely radial
/// normals, this direction equals the normal at the foot on `q` even when `p / w` lies up
/// to `tol / 2` off `q`.
fn quadric_boundary_normal(
    p: &Bernstein3,
    w: &Bernstein2,
    q: &crate::surface::implicit::Implicit,
    b: &Binomials,
) -> Result<Option<Bernstein3>> {
    use crate::surface::implicit::Implicit;
    match *q {
        Implicit::Sphere { centre, .. } => {
            let oc = [w.scale(centre.x), w.scale(centre.y), w.scale(centre.z)];
            Ok(Some(sub3(p, &oc, b)?))
        }
        Implicit::Cone {
            origin,
            axis,
            tan_angle: 0.0,
            ..
        } => {
            let oc = [w.scale(origin.x), w.scale(origin.y), w.scale(origin.z)];
            let dx = sub3(p, &oc, b)?;
            let a = [
                Bernstein2::constant(axis.x),
                Bernstein2::constant(axis.y),
                Bernstein2::constant(axis.z),
            ];
            let z = dot(&dx, &a, b)?;
            let az = [z.scale(axis.x), z.scale(axis.y), z.scale(axis.z)];
            Ok(Some(sub3(&dx, &az, b)?))
        }
        Implicit::Cone { .. } | Implicit::Plane { .. } | Implicit::Torus { .. } => Ok(None),
    }
}

/// Whether two 1D non-vanishing normal polynomials `el` and `er` stay aligned everywhere
/// along their edge: `el · er > 0` and `|el × er| / (|el| |er|) <= s_limit`, proved by
/// exact Bernstein subdivision.
fn normals_align(
    el: Bernstein3,
    er: Bernstein3,
    along_u: bool,
    s_limit: f64,
    b: &Binomials,
) -> Result<bool> {
    let mut stack = vec![(el, er)];
    let mut pieces = 1_usize;
    while let Some((a, c)) = stack.pop() {
        let dd = dot(&a, &c, b)?;
        let x = cross(&a, &c, b)?;
        let y = dot(&a, &a, b)?.mul(&dot(&c, &c, b)?, b)?;
        // every coefficient of these forms is a weighted mean of products of the normals'
        // coefficients (the Bernstein product's weights sum to 1): at most 2 M for a
        // component of the cross product, 3 M for D and 9 M^2 for Y, with M the product of
        // the two normals' largest coefficients; each is formed in a few dozen operations
        // and the splits are convex combinations: gamma_64 of that bounds their rounding
        let m = a
            .iter()
            .map(Bernstein2::max_abs_coefficient)
            .fold(0.0_f64, f64::max)
            * c.iter()
                .map(Bernstein2::max_abs_coefficient)
                .fold(0.0_f64, f64::max);
        let (rc, rd, ry) = (
            gamma(64) * 2.0 * m,
            gamma(64) * 3.0 * m,
            gamma(64) * 9.0 * m * m,
        );
        // |n_L x n_R| over the piece: at most the norm of the components' largest
        // coefficients (each component within the hull of its coefficients)
        let cmax = x
            .iter()
            .map(|f| det::powi(f.max_abs_coefficient(), 2))
            .sum::<f64>()
            .sqrt();
        let floor = |v: f64| (v - ry).max(0.0).sqrt();
        if dd.min_coefficient() > rd && cmax + rc <= s_limit * floor(y.min_coefficient()) {
            continue;
        }
        // a jump at an end of the piece (its end values are coefficients): a crease, no
        // split proves it smooth
        let first = |f: &Bernstein2| f.coefficients().first().copied().unwrap_or(0.0);
        let last = |f: &Bernstein2| f.coefficients().last().copied().unwrap_or(0.0);
        let norm = |pick: &dyn Fn(&Bernstein2) -> f64| {
            x.iter().map(|f| det::powi(pick(f), 2)).sum::<f64>().sqrt()
        };
        let creased = |dv: f64, cv: f64, yv: f64| dv <= -rd || cv - rc > s_limit * (yv + ry).sqrt();
        if creased(first(&dd), norm(&first), first(&y)) || creased(last(&dd), norm(&last), last(&y))
        {
            return Ok(false);
        }
        pieces = pieces.saturating_add(1);
        if pieces > MAX_JOINT_PIECES {
            return Ok(false);
        }
        let halves = |f: &Bernstein3| -> (Bernstein3, Bernstein3) {
            let [x, yy, zz] = f;
            let sp = |g: &Bernstein2| {
                if along_u {
                    g.split_v(0.5)
                } else {
                    g.split_u(0.5)
                }
            };
            let (x0, x1) = sp(x);
            let (y0, y1) = sp(yy);
            let (z0, z1) = sp(zz);
            ([x0, y0, z0], [x1, y1, z1])
        };
        let (a0, a1) = halves(&a);
        let (c0, c1) = halves(&c);
        stack.push((a0, c0));
        stack.push((a1, c1));
    }
    Ok(true)
}

/// [`joint_meets`]'s test of the joint's `pairs` of patches, left then right.
fn patches_meet(
    pairs: Vec<(&Patch, &Patch)>,
    along_u: bool,
    d: f64,
    tol: f64,
    b: &Binomials,
) -> Result<bool> {
    let s = tol / (2.0 * core::f64::consts::SQRT_2 * d.abs());
    if !(s.is_finite() && positive(s)) {
        return Ok(false);
    }
    for (left, right) in pairs {
        let nl = factored_reduced_normal(left, b)?;
        let nr = factored_reduced_normal(right, b)?;
        // the edge: the left patch's high end, the right patch's low end, in the joint's
        // direction (a polynomial constant in it, of the edge's parameter in the other)
        let (el, er) = if along_u {
            (
                restrict3(&nl, 1.0, 1.0, 0.0, 1.0),
                restrict3(&nr, 0.0, 0.0, 0.0, 1.0),
            )
        } else {
            (
                restrict3(&nl, 0.0, 1.0, 1.0, 1.0),
                restrict3(&nr, 0.0, 1.0, 0.0, 0.0),
            )
        };
        if !normals_align(el, er, along_u, s, b)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The Greville abscissae of the knots `k` of degree [`DEGREE`].
fn greville(k: &[f64]) -> Vec<f64> {
    greville_of(k, DEGREE)
}

/// The Greville abscissae of the knots `k` of degree `deg`.
fn greville_of(k: &[f64], deg: usize) -> Vec<f64> {
    #[allow(clippy::cast_precision_loss)] // a degree
    let scale = 1.0 / deg as f64;
    k.windows(deg + 2)
        .map(|w| w.iter().skip(1).take(deg).sum::<f64>() * scale)
        .collect()
}

/// The control points of the degree-`deg` B-spline on the knots `k` taking the values `values[i]` at
/// `params[i]` (Greville abscissae: the collocation matrix is banded, `|j - i| <= deg`, and totally
/// positive, so elimination needs no pivoting; de Boor, A Practical Guide to Splines, XIII), with the
/// control points `held[i]` (where `Some`) given: their rows
/// are the unit rows, in place of their abscissae's collocation. The other rows are a
/// collocation matrix of the other control points at their own Greville abscissae, still
/// totally positive, and a unit row has its one entry on the diagonal, so elimination
/// still needs no pivoting.
fn interpolate_1d_held(
    deg: usize,
    k: &[f64],
    params: &[f64],
    values: &[Vec3],
    held: &[Option<Vec3>],
) -> Result<Vec<Vec3>> {
    Collocation::of(deg, k, params, held)?.solve(values)
}

/// The collocation matrix of [`interpolate_1d_held`] eliminated once, for every curve on the same
/// knots and abscissae: a net's columns all share one, and its rows another.
struct Collocation<'a> {
    deg: usize,
    n: usize,
    /// The upper triangle left by the elimination, row `i`'s columns `i - deg ..= i + deg` at
    /// offsets `0 ..= 2 deg`.
    band: Vec<f64>,
    /// What row `c + 1 + s` had of row `c` taken from it, at `c deg + s`.
    taken: Vec<f64>,
    held: &'a [Option<Vec3>],
}

impl<'a> Collocation<'a> {
    fn of(deg: usize, k: &[f64], params: &[f64], held: &'a [Option<Vec3>]) -> Result<Self> {
        let n = params.len();
        if k.len() != n + deg + 1 || held.len() > n {
            return Err(invalid("interpolation sizes"));
        }
        let knots = KnotVector::from_slice(k)?;
        let width = 2 * deg + 1;
        let mut made = Self {
            deg,
            n,
            band: vec![0.0; n * width],
            taken: vec![0.0; n * deg],
            held,
        };
        for (i, &t) in params.iter().enumerate() {
            if held.get(i).is_some_and(Option::is_some) {
                *made
                    .band
                    .get_mut(i * width + deg)
                    .ok_or_else(|| invalid("band"))? = 1.0;
                continue;
            }
            let basis = knots.basis_eval(deg, t, Side::Left)?;
            for (jj, &b) in basis.values.iter().take(deg + 1).enumerate() {
                let col = (basis.span + jj)
                    .checked_sub(deg)
                    .ok_or_else(|| invalid("basis span"))?;
                let slot = made
                    .slot(i, col)
                    .ok_or_else(|| invalid("collocation outside its band"))?;
                *made.band.get_mut(slot).ok_or_else(|| invalid("band"))? = b;
            }
        }
        for c in 0..n {
            let pivot = made.at(c, c);
            if !positive(pivot.abs()) {
                return Err(invalid("singular collocation"));
            }
            for r in c + 1..n.min(c + deg + 1) {
                let f = made.at(r, c) / pivot;
                if f == 0.0 {
                    continue;
                }
                if let Some(taken) = made.taken.get_mut(c * deg + r - c - 1) {
                    *taken = f;
                }
                for cc in c..n.min(c + deg + 1) {
                    let v = made.at(r, cc) - f * made.at(c, cc);
                    if let Some(slot) = made.slot(r, cc).and_then(|o| made.band.get_mut(o)) {
                        *slot = v;
                    }
                }
            }
        }
        Ok(made)
    }

    /// Where `band` has row `r`'s column `c`; `None` outside it.
    fn slot(&self, r: usize, c: usize) -> Option<usize> {
        let width = 2 * self.deg + 1;
        (c + self.deg)
            .checked_sub(r)
            .filter(|&o| o < width)
            .map(|o| r * width + o)
    }

    fn at(&self, r: usize, c: usize) -> f64 {
        let slot = self.slot(r, c);
        slot.and_then(|o| self.band.get(o)).copied().unwrap_or(0.0)
    }

    /// The control points of the curve taking `values` at the abscissae.
    fn solve(&self, values: &[Vec3]) -> Result<Vec<Vec3>> {
        let (deg, n) = (self.deg, self.n);
        if values.len() != n {
            return Err(invalid("interpolation sizes"));
        }
        let mut x: Vec<Vec3> = values
            .iter()
            .enumerate()
            .map(|(i, &v)| self.held.get(i).copied().flatten().unwrap_or(v))
            .collect();
        for c in 0..n {
            let pivot_row = x.get(c).copied().ok_or_else(|| invalid("rhs"))?;
            let taken = self.taken.iter().skip(c * deg).take(deg);
            for (slot, &f) in x.iter_mut().skip(c + 1).zip(taken) {
                if f != 0.0 {
                    *slot -= pivot_row * f;
                }
            }
        }
        for r in (0..n).rev() {
            let mut v = x.get(r).copied().ok_or_else(|| invalid("rhs"))?;
            for c in r + 1..n.min(r + deg + 1) {
                v -= x.get(c).copied().unwrap_or(Vec3::ZERO) * self.at(r, c);
            }
            if let Some(slot) = x.get_mut(r) {
                *slot = v * (1.0 / self.at(r, r));
            }
        }
        Ok(x)
    }
}

/// Closes the degree-[`DEGREE`] curve with control points `line` on the clamped knots `k`
/// across its two ends, where it interpolates the offset of a base closed tangent
/// continuously there ([`seam_meets`]): the two ends take one point, their mean, and the two
/// ends' derivatives one vector, their mean (a clamped cubic's end derivative is
/// `3 (P1 - P0) / (k[4] - k[1])` at its start, `3 (Pn - Pn-1) / (k[L-1] - k[L-4])` at its end,
/// `L` the last knot's index), by moving the end points and their neighbours. The exact offset
/// is closed and tangent continuous there, and the two ends' independent fits of it differ by
/// their interpolation's error; [`certified_offset`] certifies the closed net as any other (a
/// round that does not certify refines it).
///
/// # Errors
///
/// `InvalidInput` for a curve of fewer than [`DEGREE`] + 1 points or knots not of its length.
fn close_seam(line: &mut [Vec3], k: &[f64]) -> Result<()> {
    let n = line.len();
    let last_knot = k.len().checked_sub(1);
    let spans = |a: usize, b: usize| match (k.get(a), k.get(b)) {
        (Some(&x), Some(&y)) if y > x => Some((y - x) / DEGREE as f64),
        _ => None,
    };
    let (Some(c0), Some(c1)) = (
        spans(1, DEGREE + 1),
        last_knot.and_then(|l| spans(l.checked_sub(DEGREE + 1)?, l.checked_sub(1)?)),
    ) else {
        return Err(invalid("a seam's knots"));
    };
    if n < DEGREE + 1 || k.len() != n + DEGREE + 1 {
        return Err(invalid("a seam's curve"));
    }
    let (Some(&p0), Some(&p1), Some(&q1), Some(&q0)) =
        (line.first(), line.get(1), line.get(n - 2), line.last())
    else {
        return Err(invalid("a seam's curve"));
    };
    let mid = (p0 + q0) * 0.5;
    let tangent = ((p1 - p0) * (1.0 / c0) + (q0 - q1) * (1.0 / c1)) * 0.5;
    let ends = [
        (0, mid),
        (1, mid + tangent * c0),
        (n - 2, mid - tangent * c1),
        (n - 1, mid),
    ];
    for (i, p) in ends {
        if let Some(slot) = line.get_mut(i) {
            *slot = p;
        }
    }
    Ok(())
}

/// The bicubic B-spline on the knots `ku`, `kv` interpolating `grid[i][j]` at
/// `(gu[i], gv[j])`: columns in u, then rows in v. Any boundary in `pole_clamps` is clamped
/// bit-identically to its exact offset pole point so floating-point back-substitution noise
/// does not turn an exact pole boundary into an approximate one. A direction in `seams`
/// (u, then v) where the base closes on itself tangent continuously ([`seam_meets`]) is
/// closed across its seam ([`close_seam`]) before the clamps.
fn interpolate(
    grid: &[Vec<Vec3>],
    gu: &[f64],
    gv: &[f64],
    ku: &[f64],
    kv: &[f64],
    pole_clamps: &[(PoleSide, Vec3)],
    seams: [bool; 2],
) -> Result<Nurb> {
    let m = gv.len();
    let (along_u, along_v) = (
        Collocation::of(DEGREE, ku, gu, &[])?,
        Collocation::of(DEGREE, kv, gv, &[])?,
    );
    let mut cols: Vec<Vec<Vec3>> = Vec::new();
    for j in 0..m {
        let column: Vec<Vec3> = grid
            .iter()
            .map(|row| row.get(j).copied().ok_or_else(|| invalid("grid")))
            .collect::<Result<_>>()?;
        let mut column = along_u.solve(&column)?;
        if seams[0] {
            close_seam(&mut column, ku)?;
        }
        cols.push(column);
    }
    let mut net: Vec<Vec<CPoint>> = Vec::new();
    for i in 0..gu.len() {
        let row: Vec<Vec3> = cols
            .iter()
            .map(|c| c.get(i).copied().ok_or_else(|| invalid("grid")))
            .collect::<Result<_>>()?;
        let mut row = along_v.solve(&row)?;
        if seams[1] {
            close_seam(&mut row, kv)?;
        }
        net.push(
            row.into_iter()
                .map(|p| CPoint::new(p.x, p.y, p.z, NOW))
                .collect(),
        );
    }
    for &(side, q) in pole_clamps {
        let cp = CPoint::new(q.x, q.y, q.z, NOW);
        match side {
            PoleSide::U0 => {
                if let Some(row) = net.first_mut() {
                    row.fill(cp);
                }
            }
            PoleSide::U1 => {
                if let Some(row) = net.last_mut() {
                    row.fill(cp);
                }
            }
            PoleSide::V0 => {
                for row in &mut net {
                    if let Some(slot) = row.first_mut() {
                        *slot = cp;
                    }
                }
            }
            PoleSide::V1 => {
                for row in &mut net {
                    if let Some(slot) = row.last_mut() {
                        *slot = cp;
                    }
                }
            }
        }
    }
    Nurb::new(net, DEGREE, DEGREE, ku.to_vec(), kv.to_vec())
}

/// (#28775) `W (G - S)` for the net's patch `G = g / omega` and the base's `S = p / w`, with
/// `W = w omega`, as polynomials: `g w - p omega`, each weight one where it is `None`. With
/// both `None` it is `g - p`, and with `omega` `None` it is `g w - p`, the numbers the
/// polynomial net's forms were always built from. With error bounds (#28777 review).
fn homogeneous_gap(
    g: &Bounded3,
    omega: Option<&Bounded>,
    p: &Bounded3,
    w: Option<&Bounded>,
    b: &Binomials,
) -> Result<Bounded3> {
    let gw = match w {
        None => None,
        Some(w) => Some(mul3_bounded(g, w, b)?),
    };
    let po = match omega {
        None => None,
        Some(o) => Some(mul3_bounded(p, o, b)?),
    };
    sub3_bounded(gw.as_ref().unwrap_or(g), po.as_ref().unwrap_or(p), b)
}

/// (#28775) The weight `W = w omega` that [`homogeneous_gap`] scales the gap by: the base's
/// `w` alone for a polynomial net (as before), the net's `omega` alone for a polynomial base,
/// `None` where both are. With its error bound.
fn joint_weight(
    w: Option<&Bounded>,
    omega: Option<&Bounded>,
    b: &Binomials,
) -> Result<Option<Bounded>> {
    Ok(match (w, omega) {
        (None, None) => None,
        (Some(w), None) => Some(w.clone()),
        (None, Some(o)) => Some(o.clone()),
        (Some(w), Some(o)) => Some(w.mul(o, b)?),
    })
}

/// A point of the net's patch `g` at its local `(s, t)`.
fn net_point(g: &Patch, s: f64, t: f64) -> Vec3 {
    let p = eval3(&g.p, s, t);
    match &g.w {
        None => p,
        Some(w) => p / w.eval(s, t),
    }
}

/// The polynomials whose coefficients bound the error of `G` on one patch, each as floating
/// point computed it with a bound of its coefficients' rounding (#28777 review: every bound
/// includes its rounding, below the normal range too, where a product's digits are lost).
struct ErrorForms {
    /// `D'.D' - d^2 w^2`.
    e: Bounded,
    /// `T`.
    t: Bounded,
    /// `|A_u x A_v|^2`.
    x2: Bounded,
    /// `sign(d) D'.(A_u x A_v)`.
    side: Bounded,
    /// `w`, or `None` for a non-rational patch.
    w: Option<Bounded>,
}

impl ErrorForms {
    fn new(s: &Patch, g: &Patch, d: f64, b: &Binomials) -> Result<Self> {
        // both patches moved by the middle of the base's box, so the forms' rounding follows
        // the patches' size and the gap, not their distance from the origin
        let c = box_middle(s)?;
        let (sp, sw) = moved_by(s, c)?;
        let (gp, gw) = moved_by(g, c)?;
        let (au, av) = homogeneous_tangents_bounded(&sp, sw.as_ref(), b)?;
        let dn = homogeneous_gap(&gp, gw.as_ref(), &sp, sw.as_ref(), b)?;
        let ww = joint_weight(sw.as_ref(), gw.as_ref(), b)?;
        Self::of(&au, &av, &dn, ww, d.signum(), d, b)
    }

    /// [`Self::new`] on the patches where they are, not moved: the numbers the forms were built
    /// from before #28777, for [`Self::bound_unrounded`].
    fn new_unmoved(s: &Patch, g: &Patch, d: f64, b: &Binomials) -> Result<Self> {
        let (sp, sw) = bounded_patch(s);
        let (gp, gw) = bounded_patch(g);
        let (au, av) = homogeneous_tangents_bounded(&sp, sw.as_ref(), b)?;
        let dn = homogeneous_gap(&gp, gw.as_ref(), &sp, sw.as_ref(), b)?;
        let ww = joint_weight(sw.as_ref(), gw.as_ref(), b)?;
        Self::of(&au, &av, &dn, ww, d.signum(), d, b)
    }

    /// The forms from the homogeneous tangents `au`, `av`, the homogeneous gap `dn` and its
    /// weight `ww`, the side's sign `sign`.
    fn of(
        au: &Bounded3,
        av: &Bounded3,
        dn: &Bounded3,
        ww: Option<Bounded>,
        sign: f64,
        d: f64,
        b: &Binomials,
    ) -> Result<Self> {
        let ax = cross_bounded(au, av, b)?;
        let dd = dot_bounded(dn, dn, b)?;
        let e = match &ww {
            None => dd.add_scaled(&Bounded::exact(Bernstein2::constant(1.0)), -d * d, b)?,
            Some(w) => dd.add_scaled(&w.mul(w, b)?, -d * d, b)?,
        };
        let ru = dot_bounded(dn, au, b)?;
        let rv = dot_bounded(dn, av, b)?;
        let t = dot_bounded(av, av, b)?
            .mul(&ru.mul(&ru, b)?, b)?
            .add_scaled(&dot_bounded(au, av, b)?.mul(&ru.mul(&rv, b)?, b)?, -2.0, b)?
            .add(&dot_bounded(au, au, b)?.mul(&rv.mul(&rv, b)?, b)?, b)?;
        Ok(Self {
            e,
            t,
            x2: dot_bounded(&ax, &ax, b)?,
            side: dot_bounded(dn, &ax, b)?.scale(sign),
            w: ww,
        })
    }

    /// Pole-factored [`ErrorForms`] on a sub-patch touching collapsed side `side` at `pole`:
    /// `p_shifted` is `(P - pole * w)` already shifted and zeroed on `side` before restriction,
    /// so canonicalising to `V1` gives `p_shifted_v1 = (1 - v) Q` exactly and the vanishing
    /// factor `(1 - v)` cancels identically from `T / |A_u x A_v|^2` and `sign(d) D' . (A_u x A_v)`.
    fn new_pole(
        p_shifted: &Bernstein3,
        w_sub: Option<&Bernstein2>,
        g: &Patch,
        side: PoleSide,
        pole: Vec3,
        d: f64,
        b: &Binomials,
    ) -> Result<Option<Self>> {
        // the shift `P - pole w` is one fused multiply-add per coefficient, rounded once on its
        // own value ([`shift_and_zero_pole`]; the collapsed side zeroed, as the pole is taken);
        // canonicalising to `V1` only moves coefficients
        let p_v1: Bounded3 = side.to_v1_vec(p_shifted).map(|f| {
            let err = rounded_up(gamma(1) * f.max_abs_coefficient());
            Bounded { f, err }
        });
        let Some(q) = div_v1_3_bounded(&p_v1) else {
            return Ok(None);
        };
        let w_v1 = w_sub.map(|w| Bounded::exact(side.to_v1_scalar(w)));
        // `G - pole`, homogeneous with the net's weights where it has them, moved as the base
        let (g_shifted, gw) = moved_by(g, pole)?;
        let g_v1 = g_shifted.map(|f| side.to_v1_bounded(&f));
        let gw_v1 = gw.as_ref().map(|w| side.to_v1_bounded(w));
        let l = Bounded::exact(Bernstein2::one_minus_v());
        let qu = deriv_u3_bounded(&q);
        let qv = deriv_v3_bounded(&q);
        let (au_tilde, av) = match &w_v1 {
            None => (
                qu,
                add3_bounded(&scale3_bounded(&q, -1.0), &mul3_bounded(&qv, &l, b)?, b)?,
            ),
            Some(w) => {
                let wu = w.deriv_u();
                let wv = w.deriv_v();
                let au_t = sub3_bounded(&mul3_bounded(&qu, w, b)?, &mul3_bounded(&q, &wu, b)?, b)?;
                let av_tail =
                    sub3_bounded(&mul3_bounded(&qv, w, b)?, &mul3_bounded(&q, &wv, b)?, b)?;
                let av_f = add3_bounded(
                    &scale3_bounded(&mul3_bounded(&q, w, b)?, -1.0),
                    &mul3_bounded(&av_tail, &l, b)?,
                    b,
                )?;
                (au_t, av_f)
            }
        };
        let dn = homogeneous_gap(&g_v1, gw_v1.as_ref(), &p_v1, w_v1.as_ref(), b)?;
        let ww_v1 = joint_weight(w_v1.as_ref(), gw_v1.as_ref(), b)?;
        let sign = (d * side.normal_sign()).signum();
        let forms = Self::of(&au_tilde, &av, &dn, ww_v1, sign, d, b)?;
        let w_sub = w_sub.map(|w| Bounded::exact(w.clone()));
        Ok(Some(Self {
            e: side.unmap_v1_bounded(&forms.e),
            t: side.unmap_v1_bounded(&forms.t),
            x2: side.unmap_v1_bounded(&forms.x2),
            side: side.unmap_v1_bounded(&forms.side),
            w: joint_weight(w_sub.as_ref(), gw.as_ref(), b)?,
        }))
    }

    /// The certified bound on this patch (infinite where a denominator or the side is
    /// not certified, where a form is not finite, and where the bound is not a finite number).
    /// Each form's coefficients are widened by their rounding bound: the numerators' largest
    /// raised by it, the denominators' smallest lowered by it, and the bound's own few
    /// operations rounded up ([`rounded_up`], which covers underflow too), so a product whose
    /// digits were lost below the normal range bounds by its rounding, never by zero (#28777
    /// review). Weights whose products overflow leave `inf - inf` in a form, a NaN its
    /// coefficients' extremes pass over ([`Bounded::is_finite`]), or square past the range in
    /// the denominators, which would read any numerator as zero. None of them bounds anything.
    fn bound(&self, d: f64) -> f64 {
        let forms_finite = [&self.e, &self.t, &self.x2, &self.side]
            .into_iter()
            .chain(self.w.as_ref())
            .all(Bounded::is_finite);
        if !forms_finite {
            return f64::INFINITY;
        }
        // a positive `x` lowered past one rounding (absolute below the normal range)
        let low = |x: f64| x * (1.0 - gamma(1)) - f64::MIN_POSITIVE;
        let lowest = |f: &Bounded| low(f.f.min_coefficient() - f.err);
        let wmin = self.w.as_ref().map_or(1.0, lowest);
        let x2 = lowest(&self.x2);
        if !positive(wmin) || !positive(x2) || !positive(lowest(&self.side)) {
            return f64::INFINITY;
        }
        // the denominators, rounded down: finite forms whose weights square past the range
        // divide by infinity, which would read any numerator as zero, and products below the
        // normal range carry their absolute rounding
        let w2 = low(wmin * wmin);
        let x2w2 = low(x2 * w2);
        if !(positive(w2) && w2.is_finite() && positive(x2w2) && x2w2.is_finite()) {
            return f64::INFINITY;
        }
        let e = rounded_up(rounded_up(self.e.f.max_abs_coefficient() + self.e.err) / w2);
        let t = rounded_up(self.t.f.max_coefficient() + self.t.err).max(0.0);
        let tau2 = rounded_up(t / x2w2);
        let tau = rounded_up(tau2.sqrt());
        let bound = rounded_up(tau + rounded_up(rounded_up(e + tau2) / d.abs()));
        if bound.is_finite() {
            bound
        } else {
            f64::INFINITY
        }
    }

    /// The bound as records made before #28777 state it: [`Self::bound`]'s formula on the
    /// computed coefficients alone, their rounding and the formula's own left out. Only for
    /// reading such a record ([`offset_net_bound_unrounded`]): nothing is certified by it.
    fn bound_unrounded(&self, d: f64) -> f64 {
        let wmin = self.w.as_ref().map_or(1.0, |w| w.f.min_coefficient());
        let x2 = self.x2.f.min_coefficient();
        if !positive(wmin) || !positive(x2) || !positive(self.side.f.min_coefficient()) {
            return f64::INFINITY;
        }
        let e = self.e.f.max_abs_coefficient() / (wmin * wmin);
        let tau2 = self.t.f.max_coefficient().max(0.0) / (x2 * wmin * wmin);
        let tau = tau2.sqrt();
        tau + (e + tau2) / d.abs()
    }

    /// The forms on the halves `[0, 1/2]` and `[1/2, 1]` of the first parameter (`along_u`)
    /// or of the second, each reparametrised to the unit square. One de Casteljau split of
    /// each form gives both halves, the same numbers [`Bernstein2::restrict`] gives on each,
    /// with the split's rounding ([`Bounded::halves`]).
    fn halves(&self, along_u: bool) -> [Self; 2] {
        let (e0, e1) = self.e.halves(along_u);
        let (t0, t1) = self.t.halves(along_u);
        let (x0, x1) = self.x2.halves(along_u);
        let (s0, s1) = self.side.halves(along_u);
        let (w0, w1) = match self.w.as_ref().map(|w| w.halves(along_u)) {
            Some((w0, w1)) => (Some(w0), Some(w1)),
            None => (None, None),
        };
        [
            Self {
                e: e0,
                t: t0,
                x2: x0,
                side: s0,
                w: w0,
            },
            Self {
                e: e1,
                t: t1,
                x2: x1,
                side: s1,
                w: w1,
            },
        ]
    }

    /// The largest bound of the pieces `forms`.
    fn worst(forms: &[Self], d: f64) -> f64 {
        forms.iter().map(|f| f.bound(d)).fold(0.0, f64::max)
    }

    /// The bound after splitting into quarters, and the u halves the quarters come from (each
    /// u half split at 1/2 in v). Each piece holds the numbers that restricting the patch to
    /// it gives, and the quarters are taken in the order the restrictions took them, so the
    /// bound is theirs, bit for bit.
    fn quarter_bound(&self, d: f64) -> (f64, [Self; 2]) {
        let [low_u, high_u] = self.halves(true);
        let [q00, q01] = low_u.halves(false);
        let [q10, q11] = high_u.halves(false);
        let quarters = Self::worst(&[q00, q10, q01, q11], d);
        (quarters, [low_u, high_u])
    }

    /// The bounds after halving in u, on the u halves [`Self::quarter_bound`] gave, and after
    /// halving in v.
    fn half_bounds(&self, u_halves: &[Self; 2], d: f64) -> (f64, f64) {
        (
            Self::worst(u_halves, d),
            Self::worst(&self.halves(false), d),
        )
    }
}

/// The error forms of the patch `gpatch` of `G` over `range` against the base patch of
/// `S` (patches `ps` on the breakpoints `ub`, `vb`) under it, restricted to `range`. The
/// range lies in one patch of `S`: `G`'s breakpoints hold `S`'s.
fn error_forms(
    ub: &[f64],
    vb: &[f64],
    ps: &[Vec<Patch>],
    range: [f64; 4],
    gpatch: &Patch,
    d: f64,
    b: &Binomials,
) -> Result<ErrorForms> {
    let [a, bb, c, e] = range;
    let spatch = ps
        .get(span_of(ub, 0.5 * (a + bb)))
        .and_then(|r| r.get(span_of(vb, 0.5 * (c + e))))
        .ok_or_else(|| invalid("no base patch under an offset patch"))?;
    error_forms_for_patch(spatch, range, gpatch, d, b)
}

/// Not upstream (#22809): the certified bound of `|G(u, v) - (S + d n)(u, v)|` over `G`'s
/// domain for a given B-spline `G`, rational or not, in `S`'s parametrisation, by the forms
/// [`certified_offset`] certifies its own `G` with (Elber and Cohen's bound on every
/// Bezier patch of `G`); infinite where a patch is not certified (its side or a
/// denominator not proved). Every breakpoint of `S` inside `G`'s domain must be one of
/// `G`'s, and `G`'s domain inside `S`'s, so each patch of `G` lies on one patch of `S`.
///
/// # Errors
///
/// `InvalidInput` for a zero distance, a `G` whose breakpoints do not refine `S`'s or whose
/// domain leaves it; those of the decompositions.
pub fn offset_bound(k: &Kernel, s: &Nurb, g: &Nurb, d: f64) -> Result<f64> {
    if !positive(d.abs()) {
        return Err(invalid("a zero offset distance"));
    }
    let b = Binomials::new();
    let (ub, vb, ps) = patches(poles_apart(s)?.as_ref())?;
    let (gp_deg, gq_deg) = g.degrees();
    let (gub, _) = breakpoints(g.u_knots(), gp_deg)?;
    let (gvb, _) = breakpoints(g.v_knots(), gq_deg)?;
    // each of S's breakpoints inside G's domain is one of G's, and G's domain is inside S's
    let refines = |sb: &[f64], gb: &[f64]| match (sb.first(), sb.last(), gb.first(), gb.last()) {
        (Some(&s0), Some(&s1), Some(&g0), Some(&g1)) => {
            s0 <= g0
                && g1 <= s1
                && sb
                    .iter()
                    .filter(|&&x| x > g0 && x < g1)
                    .all(|x| gb.contains(x))
        }
        _ => false,
    };
    if !refines(&ub, &gub) || !refines(&vb, &gvb) {
        return Err(invalid(
            "an offset net whose patches do not refine its base's",
        ));
    }
    let gp = offset_patches(g)?;
    let mut worst: f64 = 0.0;
    for (iu, row) in gp.iter().enumerate() {
        let (Some(&a), Some(&bb)) = (gub.get(iu), gub.get(iu + 1)) else {
            return Err(invalid("offset u breakpoint"));
        };
        k.check_cancelled(OP)?;
        for (iv, gpatch) in row.iter().enumerate() {
            let (Some(&c), Some(&e)) = (gvb.get(iv), gvb.get(iv + 1)) else {
                return Err(invalid("offset v breakpoint"));
            };
            let forms = error_forms(&ub, &vb, &ps, [a, bb, c, e], gpatch, d, &b)?;
            let bound = forms.bound(d);
            // (a NaN bound stays NaN, which no acceptance passes)
            if bound
                .partial_cmp(&worst)
                .is_none_or(std::cmp::Ordering::is_gt)
            {
                worst = bound;
            }
        }
    }
    Ok(worst)
}

/// The Bezier patches of the net `g`, as [`patches`] gives a base's: a weighted patch's
/// coordinates homogeneous with its weights, an unweighted one's its points.
fn offset_patches(g: &Nurb) -> Result<Vec<Vec<Patch>>> {
    // (#28775) a net's patches as a base's: a polynomial net's are its points, as before (a
    // weight of one divides nothing), a rational net's are homogeneous with their weights
    patches(g).map(|(_, _, ps)| ps)
}

/// The base patch `spatch` restricted to the range `sub = [u0, u1, v0, v1]` of the
/// surface's domain, in its own local coordinates.
fn restrict_patch(spatch: &Patch, sub: [f64; 4]) -> Patch {
    let [a, bb, c, e] = sub;
    let (s0, t0) = local(spatch.range, a, c);
    let (s1, t1) = local(spatch.range, bb, e);
    Patch {
        range: sub,
        exact_bilinear_triangle: spatch.exact_bilinear_triangle,
        p: restrict3(&spatch.p, s0, s1, t0, t1),
        w: spatch.w.as_ref().map(|w| w.restrict(s0, s1, t0, t1)),
    }
}

/// The error forms of `gpatch` over `sub` against `spatch` restricted to `sub`, factoring a
/// smooth order-1 pole of `spatch` whenever `sub` touches that pole boundary.
fn error_forms_for_patch(
    spatch: &Patch,
    sub: [f64; 4],
    gpatch: &Patch,
    d: f64,
    b: &Binomials,
) -> Result<ErrorForms> {
    error_forms_by(ErrorForms::new, spatch, sub, gpatch, d, b)
}

/// How a patch away from a pole makes its forms: [`ErrorForms::new`] or
/// [`ErrorForms::new_unmoved`].
type MakeForms = fn(&Patch, &Patch, f64, &Binomials) -> Result<ErrorForms>;

/// [`error_forms_for_patch`] with the forms away from a pole made by `make`.
fn error_forms_by(
    make: MakeForms,
    spatch: &Patch,
    sub: [f64; 4],
    gpatch: &Patch,
    d: f64,
    b: &Binomials,
) -> Result<ErrorForms> {
    let [a, bb, c, e] = sub;
    let (s0, t0) = local(spatch.range, a, c);
    let (s1, t1) = local(spatch.range, bb, e);
    if let Some((side, pole)) = detect_pole(spatch) {
        if side.touched_by(s0, s1, t0, t1) {
            let (p_shifted, _) = shift_and_zero_pole(spatch, side, pole)?;
            let p_sub = restrict3(&p_shifted, s0, s1, t0, t1);
            let w_sub = spatch.w.as_ref().map(|w| w.restrict(s0, s1, t0, t1));
            if let Some(forms) =
                ErrorForms::new_pole(&p_sub, w_sub.as_ref(), gpatch, side, pole, d, b)?
            {
                return Ok(forms);
            }
        }
    }
    let restricted = restrict_patch(spatch, sub);
    make(&restricted, gpatch, d, b)
}

/// The certified bound of one offset patch `gpatch` (local coordinates over `sub`) against
/// the base patch `spatch` restricted to `sub`, and the splits a patch above `tol` asks for:
/// the u breakpoint at `mid.0` and/or the v breakpoint at `mid.1`, returned per direction.
/// The bound is the sheet's own certificate on the patch, or the smaller of it and the
/// quarter patches' when the patch is above `tol`.
#[cfg(test)]
fn patch_bound(
    spatch: &Patch,
    sub: [f64; 4],
    gpatch: &Patch,
    d: f64,
    tol: f64,
    b: &Binomials,
    mid: (f64, f64),
) -> Result<(f64, [Option<f64>; 2])> {
    patch_proof(spatch, sub, gpatch, d, tol, b, mid).map(|p| (p.bound, p.splits))
}

/// What [`patch_proof`] proves of one offset patch.
#[derive(Debug, Clone, Copy)]
struct PatchProof {
    /// The patch's bound: its own certificate, or the smaller of it and its quarters'.
    bound: f64,
    /// The splits a patch above the tolerance asks for.
    splits: [Option<f64>; 2],
    /// The patch's own certificate (`ErrorForms::bound`).
    whole: f64,
    /// Its quarter patches' certificate, where it was taken.
    quarters: Option<f64>,
}

/// [`patch_bound`] with the certificates it took on the way, which the sheet's record bound
/// ([`record_bound`]) reads again.
fn patch_proof(
    spatch: &Patch,
    sub: [f64; 4],
    gpatch: &Patch,
    d: f64,
    tol: f64,
    b: &Binomials,
    mid: (f64, f64),
) -> Result<PatchProof> {
    let forms = error_forms_for_patch(spatch, sub, gpatch, d, b)?;
    let whole = forms.bound(d);
    let mut bound = whole;
    let mut taken = None;
    let mut splits = [None, None];
    if bound > tol {
        let (quarters, u_halves) = forms.quarter_bound(d);
        taken = Some(quarters);
        bound = bound.min(quarters);
        if bound > tol {
            // (the halves only where the quarters leave the patch above `tol`: they choose the
            // split, and change no bound)
            let (by_u, by_v) = forms.half_bounds(&u_halves, d);
            if by_u <= by_v {
                splits[0] = Some(mid.0);
            } else {
                splits[1] = Some(mid.1);
            }
            if !by_u.is_finite() && !by_v.is_finite() {
                splits = [Some(mid.0), Some(mid.1)];
            }
        }
    }
    Ok(PatchProof {
        bound,
        splits,
        whole,
        quarters: taken,
    })
}

/// One offset patch [`prove_patches`] proves: the base patch under it, its sides in the base's
/// parameters, the net's patch, and the middle a split there takes.
#[derive(Debug, Clone, Copy)]
struct ProofJob<'a> {
    spatch: &'a Patch,
    sub: [f64; 4],
    gpatch: &'a Patch,
    mid: (f64, f64),
}

/// [`patch_proof`] of every job, in the jobs' order ([`judge_patches`]).
///
/// # Errors
///
/// Those of [`patch_proof`].
fn prove_patches(
    k: &Kernel,
    jobs: &[ProofJob<'_>],
    d: f64,
    tol: f64,
    b: &Binomials,
) -> Result<Vec<PatchProof>> {
    judge_patches(k, jobs, |j| {
        patch_proof(j.spatch, j.sub, j.gpatch, d, tol, b, j.mid)
    })
}

/// `judge` of every job, in the jobs' order, one after another: library code starts no threads
/// (`solidcore/AGENTS.md`). An error is the first in the jobs' order. The cancel token is
/// polled before each job (#28777 review, docs/offset-and-shell.md §8.7), so a cancel stops the
/// judging at the next patch, not after the last.
///
/// # Errors
///
/// A cancel; those of `judge`.
fn judge_patches<T>(
    k: &Kernel,
    jobs: &[ProofJob<'_>],
    judge: impl Fn(&ProofJob<'_>) -> Result<T>,
) -> Result<Vec<T>> {
    jobs.iter()
        .map(|j| {
            k.check_cancelled(OP)?;
            judge(j)
        })
        .collect()
}

/// The bound [`offset_net_bound`] proves for the net `g` (its patches `gp` over the breakpoints
/// `gub`, `gvb`) at the base's own parameters (the identity map), from the certificates the
/// construction's last round took on each patch (`proofs`, in `gp`'s order): bit for bit the
/// same value, since it folds the same certificates of the same patches in the same order. A
/// patch whose sides the identity map does not reproduce exactly (an enclosure's middle is not
/// the breakpoint), or whose base patch differs, is proved again on the sides that function
/// reads; a quarter certificate the round did not take is taken here. `None` where any of that
/// fails (the record's writer then proves the net itself, and meets the failure there).
///
/// # Errors
///
/// A cancel, polled once per row of patches and once after the last row or the one it gives up
/// at (the walk runs after the construction's last poll, and its callers return the net it ends
/// with; #28777 review): it is no `None`, which leaves the caller to compute the bound itself.
#[allow(clippy::too_many_arguments)]
fn record_bound(
    k: &Kernel,
    ub: &[f64],
    vb: &[f64],
    ps: &[Vec<Patch>],
    gub: &[f64],
    gvb: &[f64],
    gp: &[Vec<Patch>],
    proofs: &[PatchProof],
    d: f64,
    b: &Binomials,
) -> Result<Option<f64>> {
    let mut proofs = proofs.iter();
    let mut worst: f64 = 0.0;
    for (iu, row) in gp.iter().enumerate() {
        k.check_cancelled(OP)?;
        let Some(w) = record_row_bound([ub, vb, gub, gvb], ps, (iu, row), &mut proofs, worst, d, b)
        else {
            k.check_cancelled(OP)?;
            return Ok(None);
        };
        worst = w;
    }
    k.check_cancelled(OP)?;
    Ok(proofs.next().is_none().then_some(worst))
}

/// One row of patches of [`record_bound`]: `worst` with the row's bounds folded in, `None`
/// where [`record_bound`] gives up.
fn record_row_bound(
    [ub, vb, gub, gvb]: [&[f64]; 4],
    ps: &[Vec<Patch>],
    (iu, row): (usize, &[Patch]),
    proofs: &mut std::slice::Iter<'_, PatchProof>,
    mut worst: f64,
    d: f64,
    b: &Binomials,
) -> Option<f64> {
    const IDENTITY: AxisMap = (0.0, 1.0);
    let (&a0, &b0) = (gub.get(iu)?, gub.get(iu + 1)?);
    let (a, bb) = (
        breakpoint_on_base(IDENTITY, a0, ub),
        breakpoint_on_base(IDENTITY, b0, ub),
    );
    for (iv, gpatch) in row.iter().enumerate() {
        let proof = proofs.next()?;
        let (&c0, &e0) = (gvb.get(iv)?, gvb.get(iv + 1)?);
        let (c, e) = (
            breakpoint_on_base(IDENTITY, c0, vb),
            breakpoint_on_base(IDENTITY, e0, vb),
        );
        // the base patch the record's proof reads, and the one the round read (at the
        // patch's middle): the same where the patch lies in one base patch
        let (ui, vi) = (span_of(ub, a), span_of(vb, c));
        let fits = matches!(
            (ub.get(ui), ub.get(ui + 1), vb.get(vi), vb.get(vi + 1)),
            (Some(&u0), Some(&u1), Some(&v0), Some(&v1))
                if u0 <= a && bb <= u1 && v0 <= c && e <= v1
        );
        if !fits {
            return None;
        }
        let spatch = ps.get(ui)?.get(vi)?;
        let same_patch = span_of(ub, 0.5 * (a0 + b0)) == ui && span_of(vb, 0.5 * (c0 + e0)) == vi;
        let sub = [a, bb, c, e];
        // `include_patch_bound`, with a quarter certificate that may have to be taken here
        // (and may fail, where the record's own proof would fail too)
        let again = if same_patch && sub == [a0, b0, c0, e0] {
            None
        } else {
            Some(error_forms_for_patch(spatch, sub, gpatch, d, b).ok()?)
        };
        let (whole, quarters) = match &again {
            None => (proof.whole, proof.quarters),
            Some(forms) => (forms.bound(d), None),
        };
        // (quarters only where `include_patch_bound` reads them: NaN reads them too)
        if whole <= worst {
            continue;
        }
        let quarters = match (quarters, &again) {
            (Some(q), _) => q,
            (None, Some(forms)) => forms.quarter_bound(d).0,
            (None, None) => {
                error_forms_for_patch(spatch, sub, gpatch, d, b)
                    .ok()?
                    .quarter_bound(d)
                    .0
            }
        };
        worst = include_patch_bound(worst, whole, || quarters);
    }
    Some(worst)
}

/// The net `g` as a polynomial spline. A net stored with a weight on every point whose weights are
/// all exactly one is the polynomial net itself (the homogeneous coordinates `(x, y, z, 1)` are the
/// points): dropping the weights changes no number, so the certificate reads it as one, with no
/// tolerance on the weights. A net with a weight other than one is rational, and is itself (#28775:
/// the certificate covers it, its weights joined to the base's, [`joint_weight`]).
fn polynomial_form(g: &Nurb) -> Result<Cow<'_, Nurb>> {
    if !g.is_rational() || g.cpts().iter().flatten().any(|c| c.w != 1.0) {
        return Ok(Cow::Borrowed(g));
    }
    let rows = g
        .cpts()
        .iter()
        .map(|row| {
            row.iter()
                .map(|c| CPoint::new(c.x, c.y, c.z, NOW))
                .collect()
        })
        .collect();
    Ok(Cow::Owned(Nurb::new(
        rows,
        g.p(),
        g.q(),
        g.u_knots().to_vec(),
        g.v_knots().to_vec(),
    )?))
}

/// `offset_net_bound`: the distance of the net `g` from the offset `S + d n` of the base `s`,
/// proved from the two numbers alone: the sheet's certificate on each patch, the smaller of the
/// patch's bound and its quarter patches' (no tolerance, so a writer and a reader that hold the
/// same numbers prove the same value). `g`'s parameters reach `s`'s by `map` (the affine map of
/// each direction, `(a, b)` with `b > 0`, the orientation the offset definition gives the net).
/// Each patch of `g` must lie in one patch of `s` once mapped; a net whose patch crosses a base
/// breakpoint is refused, not certified.
///
/// # Errors
///
/// `InvalidInput` for a net with a weight that is not positive, a net not of degree 3 to [`MAX_NET_DEGREE`] in each direction, a non-finite or zero distance, or a
/// patch that crosses a breakpoint of the base; `Degenerate` where a normal vanishes; a
/// cancel.
pub(crate) fn offset_net_bound(
    k: &Kernel,
    s: &Nurb,
    g: &Nurb,
    map: [AxisMap; 2],
    d: f64,
) -> Result<f64> {
    use crate::geom::certificates::{proved_once, Rigor};
    // check-once: a pure function of these numbers (it reads no tolerance), proved once where the
    // sheet is built and read back by the record's writer and reader and by every later stage
    // that meets the same numbers, on any kernel sharing the certificates
    let key = offset_net_key(k, s, g, map, d);
    // (it proves whatever "Certify geometry" says: a fast run's proof serves the certified run)
    proved_once(k, key, Rigor::Proved, || {
        prove_offset_net_bound(k, s, g, map, d)
    })
}

/// The key [`offset_net_bound`] keeps its answer under in the kernel's certificates
/// ([`crate::geom::certificates::Proof::OffsetNet`]): the two nets' content, the map and the
/// distance. A builder that already holds the bound of a net it made (the bound its last round
/// took on every patch) keeps it under this key ([`keep_offset_net_bound`]), so the record's
/// writer and reader read it instead of proving it.
pub(crate) fn offset_net_key(
    k: &Kernel,
    s: &Nurb,
    g: &Nurb,
    map: [AxisMap; 2],
    d: f64,
) -> Option<crate::geom::content::ContentId> {
    use crate::geom::certificates::{key_of_content, Proof};
    let [(ua, us), (va, vs)] = map;
    // A net with a weight of exactly one on every point is keyed as the polynomial net the
    // proof reads it as (no number changes): a body read back from its record holds its sheets'
    // nets with unit weights where the builder held them without any (solidcore#3551). A net
    // with another weight is a rational net, proved and keyed as it is (#28775).
    let held = polynomial_form(g);
    let keyed = held.as_deref().unwrap_or(g);
    key_of_content(k, Proof::OffsetNet, &[s, keyed], &[ua, us, va, vs, d])
}

/// Keeps `bound`, the value [`offset_net_bound`] gives for these numbers bit for bit, as its
/// answer: for a builder that reached it while building the net.
pub(crate) fn keep_offset_net_bound(
    k: &Kernel,
    s: &Nurb,
    g: &Nurb,
    map: [AxisMap; 2],
    d: f64,
    bound: f64,
) {
    use crate::geom::certificates::{lock, Certificate, Rigor};
    if let Some(key) = offset_net_key(k, s, g, map, d) {
        lock(k).keep(
            key,
            Certificate {
                value: bound,
                rigor: Rigor::Proved,
            },
        );
    }
}

/// [`offset_net_bound`] proved now.
fn prove_offset_net_bound(
    k: &Kernel,
    s: &Nurb,
    g: &Nurb,
    map: [AxisMap; 2],
    d: f64,
) -> Result<f64> {
    let base = (s, patches);
    net_bound_by(k, base, g, map, d, |spatch, sub, gpatch, b, worst| {
        let forms = error_forms_for_patch(spatch, sub, gpatch, d, b)?;
        Ok(include_patch_bound(worst, forms.bound(d), || {
            forms.quarter_bound(d).0
        }))
    })
}

/// The bound a record made before #28777 states for these numbers, bit for bit: then
/// [`offset_net_bound`] left the rounding of its forms out ([`ErrorForms::bound_unrounded`])
/// and divided out a weight that is the same on a whole base patch
/// ([`divide_constant_weight`]), so what it stored can lie below what is proved now. A reader
/// compares a stored bound the proof passes with this, to tell such a record from a net its
/// definition does not describe. Never a certificate.
///
/// # Errors
///
/// Those of [`offset_net_bound`]; `InvalidInput` for a net with a weight other than one or not
/// bicubic, which no such record holds.
pub(crate) fn offset_net_bound_unrounded(
    k: &Kernel,
    s: &Nurb,
    g: &Nurb,
    map: [AxisMap; 2],
    d: f64,
) -> Result<f64> {
    let net = polynomial_form(g)?;
    if net.is_rational() || net.degrees() != (DEGREE, DEGREE) {
        return Err(invalid("a net is a polynomial bicubic spline"));
    }
    let base = (s, |s: &Nurb| patches_by(s, divide_constant_weight));
    net_bound_by(k, base, g, map, d, |spatch, sub, gpatch, b, worst| {
        let forms = error_forms_by(ErrorForms::new_unmoved, spatch, sub, gpatch, d, b)?;
        Ok(include_patch_bound(worst, forms.bound_unrounded(d), || {
            // the quarters in the order `quarter_bound` takes them
            let [low_u, high_u] = forms.halves(true);
            let [q00, q01] = low_u.halves(false);
            let [q10, q11] = high_u.halves(false);
            [q00, q10, q01, q11]
                .iter()
                .map(|q| q.bound_unrounded(d))
                .fold(0.0, f64::max)
        }))
    })
}

/// The fold of `include` over the net's patches, each with the base patch under it (of the base
/// `s`, read by `base_patches`) and its range there: `include(base patch, range, net patch,
/// binomials, worst so far)` is the row's new worst.
fn net_bound_by(
    k: &Kernel,
    (s, base_patches): (&Nurb, impl Fn(&Nurb) -> Result<Patches>),
    g: &Nurb,
    map: [AxisMap; 2],
    d: f64,
    include: impl Fn(&Patch, [f64; 4], &Patch, &Binomials, f64) -> Result<f64> + Sync,
) -> Result<f64> {
    if !(d.is_finite() && d != 0.0) {
        return Err(invalid("an offset distance is finite and not zero"));
    }
    let g = polynomial_form(g)?;
    let g = g.as_ref();
    // a net is bicubic, or (#28775) a turned net of degree up to `MAX_NET_DEGREE` along its
    // profile, the degree its profile's continuity asks for
    let (gp_deg, gq_deg) = g.degrees();
    if ![gp_deg, gq_deg]
        .iter()
        .all(|deg| (DEGREE..=MAX_NET_DEGREE).contains(deg))
    {
        return Err(invalid(
            "a net is a spline of degree 3 to 4 in each direction",
        ));
    }
    let b = Binomials::new();
    let (ub, vb, ps) = base_patches(poles_apart(s)?.as_ref())?;
    let gp = offset_patches(g)?;
    let (gub, _) = breakpoints(g.u_knots(), gp_deg)?;
    let (gvb, _) = breakpoints(g.v_knots(), gq_deg)?;
    // each row of the net's patches folded on its own, a row per item (on threads beside each
    // other: a big net has hundreds of thousands of patches), then the rows' folds: every
    // patch's bound is `min(whole, quarters)` wherever it can raise the fold, so the largest
    // is the same in any order of the patches
    let rows = each_beside(k, gp.len(), |wk, iu| -> Result<f64> {
        let (Some(row), Some(&a), Some(&bb)) = (gp.get(iu), gub.get(iu), gub.get(iu + 1)) else {
            return Err(invalid("net u breakpoint"));
        };
        let (a, bb) = (
            breakpoint_on_base(map[0], a, &ub),
            breakpoint_on_base(map[0], bb, &ub),
        );
        let mut worst: f64 = 0.0;
        for (iv, gpatch) in row.iter().enumerate() {
            wk.check_cancelled(OP)?;
            let (Some(&c), Some(&e)) = (gvb.get(iv), gvb.get(iv + 1)) else {
                return Err(invalid("net v breakpoint"));
            };
            let (c, e) = (
                breakpoint_on_base(map[1], c, &vb),
                breakpoint_on_base(map[1], e, &vb),
            );
            let (ui, vi) = (span_of(&ub, a), span_of(&vb, c));
            let piece_fits = matches!(
                (ub.get(ui), ub.get(ui + 1), vb.get(vi), vb.get(vi + 1)),
                (Some(&u0), Some(&u1), Some(&v0), Some(&v1))
                    if u0 <= a && bb <= u1 && v0 <= c && e <= v1
            );
            if !piece_fits {
                return Err(invalid("a net patch crosses a breakpoint of the base"));
            }
            let spatch = ps
                .get(ui)
                .and_then(|r| r.get(vi))
                .ok_or_else(|| invalid("no base patch under a net patch"))?;
            // Both are certified upper bounds of one quantity, the distance of this patch of the net
            // from the offset: the patch's own certificate, and the certificate over its four quarter
            // patches. The minimum of two upper bounds is an upper bound, so the smaller is taken
            // rigorously, not as a tuning. No tolerance enters, so a writer and a reader prove the
            // same value.
            worst = include(spatch, [a, bb, c, e], gpatch, &b, worst)?;
        }
        Ok(worst)
    })?;
    Ok(rows.into_iter().fold(0.0, f64::max))
}

/// A net breakpoint `x` at the base's parameter `a + scale x`, as [`offset_net_bound`] reads it:
/// the map is enclosed with the rounding of computing it, and a net breakpoint whose enclosure
/// holds a breakpoint of the base (`breaks`) is that breakpoint (the map sends a stored knot to
/// the joint it was made at, and the rounding must not read as a patch crossing it); any other
/// is the enclosure's middle.
fn breakpoint_on_base((a, scale): AxisMap, x: f64, breaks: &[f64]) -> f64 {
    let at = Ivl::from(a) + Ivl::from(scale) * Ivl::from(x);
    // the first breakpoint in the enclosure, by bisection over the rising breakpoints: the
    // first at or past its low end, if that is within its high end
    breaks
        .get(breaks.partition_point(|&t| t < at.lo))
        .copied()
        .filter(|&t| at.lo <= t && t <= at.hi)
        .unwrap_or(0.5 * (at.lo + at.hi))
}

/// Accumulate `min(whole, quarters)` into the sheet's maximum. If `whole` is already
/// below that maximum, quartering cannot change the answer: `min(whole, quarters) <=
/// whole <= worst`. Keep the comparison explicit so NaN takes the original min/max path.
/// This avoids subdividing the high-degree error forms of patches that cannot set the
/// sheet's certificate, without changing a bit of the bound a record stores.
fn include_patch_bound(worst: f64, whole: f64, quarters: impl FnOnce() -> f64) -> f64 {
    if whole <= worst {
        worst
    } else {
        worst.max(whole.min(quarters()))
    }
}

/// The certified offset of `s` by `d` along its normal (`S_u x S_v`, as the NURB's),
/// to within `tol` at every parameter, over `s`'s whole domain and in its
/// parametrisation (`O(u, v) = S(u, v) + d n(u, v)`).
///
/// # Errors
///
/// `InvalidInput` for a surface with a crease inside it (the normal jumps), a weight
/// that is not positive or a 2D net; [`SolidError::Degenerate`] where the normal
/// vanishes; [`SolidError::NotConverged`] when no certificate within `tol` is reached
/// in [`MAX_ROUNDS`] rounds or [`MAX_SPANS`] spans (a pole, or a fold the regularity
/// test let through).
pub fn certified_offset(k: &Kernel, s: &Nurb, d: f64, tol: f64) -> Result<CertifiedOffset> {
    // (#28775) a surface of revolution's offset turned as one, its profile's offset the only
    // thing approximated
    if let Some(made) = revolution::revolution_offset(k, s, d, tol)? {
        return Ok(made);
    }
    offset_net(k, s, d, tol, Judge::Proved, false)?.ok_or_else(|| invalid("an unbudgeted net"))
}

/// The most knots [`offset_net`] inserts in a direction of the base, at `tol`, before
/// [`certified_offset_within`] and [`sampled_offset_within`] fit the net to their coarsest
/// tolerance instead: eight for each of the base's spans there, and never fewer than
/// [`RELAX_AFTER_MIN`]. A fit that needs more is one a tolerance far finer than its surface
/// asks for drives (an imported degree-12 loft's 1.2 mm offset fitted to a file's 1e-7 mm took
/// 866 × 512 spans); every other fit is the one [`certified_offset`] makes.
const RELAX_AFTER_PER_SPAN: usize = 8;
/// The least [`RELAX_AFTER_PER_SPAN`] budget, in knots per direction.
const RELAX_AFTER_MIN: usize = 256;

/// [`certified_offset`] at `tol`, unless its net needs more knots than its budget
/// ([`RELAX_AFTER_PER_SPAN`]): then fitted again from the start at `coarsest` (where that
/// is coarser), whose bound the net states. `coarsest` no finer than `tol`.
///
/// # Errors
///
/// Those of [`certified_offset`].
pub fn certified_offset_within(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    tol: f64,
    coarsest: f64,
) -> Result<CertifiedOffset> {
    // (#28775) a surface of revolution's offset turned as one at `tol`: its net is its profile's
    // offset turned, never a runaway fit of the base
    if let Some(made) = revolution::revolution_offset(k, s, d, tol)? {
        return Ok(made);
    }
    general_offset_within(k, s, d, tol, coarsest)
}

/// [`certified_offset_within`]'s general net ([`offset_net`]), without the turned construction:
/// for a base [`revolution::revolution_offset`] has already declined.
fn general_offset_within(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    tol: f64,
    coarsest: f64,
) -> Result<CertifiedOffset> {
    let unbudgeted = |tol| {
        offset_net(k, s, d, tol, Judge::Proved, false)?.ok_or_else(|| invalid("an unbudgeted net"))
    };
    if coarsest > tol {
        if let Some(made) = offset_net(k, s, d, tol, Judge::Proved, true)? {
            return Ok(made);
        }
        return unbudgeted(coarsest);
    }
    unbudgeted(tol)
}

/// How [`offset_net`] judges each patch of a candidate net.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Judge {
    /// By the sheet's certificate ([`patch_bound`]).
    Proved,
    /// By sampling the exact offset ([`sampled_patch_bound`]).
    Sampled,
}

/// How many times the largest distance measured on a patch's samples the bound a sampled
/// sheet states: the factor a blend built with "Certify geometry" off states its sampled
/// error with.
pub const SAMPLED_BOUND_FACTOR: f64 = 2.0;

/// The samples per direction [`sampled_patch_bound`] measures on each patch: the middles of
/// this many equal parts, so no sample lies on the patch's sides (where a collapsed side's
/// normal is only a limit, and where the net interpolates the offset at its breakpoints).
const SAMPLES: usize = 7;

/// [`certified_offset`] for "Certify geometry" off: the same net, refined until the
/// distance from the exact offset sampled on every patch ([`SAMPLES`] by [`SAMPLES`]
/// middles), times [`SAMPLED_BOUND_FACTOR`], is within `tol`; that is the bound it states,
/// not proved. Where sampling does not reach `tol` in the budget, or a sample fails, the
/// net is [`certified_offset`]'s, proved, so nothing it builds is refused here that the
/// certified construction would build. The flag says which: `true` for a sampled net.
///
/// # Errors
///
/// A cancel or an empty fuel tank; those of [`certified_offset`].
pub fn sampled_offset(k: &Kernel, s: &Nurb, d: f64, tol: f64) -> Result<(CertifiedOffset, bool)> {
    sampled_offset_within(k, s, d, tol, tol)
}

/// Whether the offset of `s` by `d`, sampled to `tol` ([`sampled_offset`]'s net), needs more
/// knots than its budget ([`RELAX_AFTER_PER_SPAN`]): a runaway fit, which an offset gives a
/// coarser tolerance before it builds anything ([`certified_offset_within`]). `false` where the
/// net cannot be made (the offset's own construction then says why), and for a base with a joint
/// whose two sides' offsets only meet half way ([`Meeting::Halfway`], #41656): an offset that keeps
/// that face's exact surface keeps the body's tolerance, as it did while such a net was refused.
///
/// # Errors
///
/// A cancel or an empty fuel tank.
pub fn offset_fit_runs_away(k: &Kernel, s: &Nurb, d: f64, tol: f64) -> Result<bool> {
    match remembered_sampled_net(k, s, d, tol) {
        // (the net the fit itself read, a knot between two poles)
        Ok(None) => c0_joints_meet(poles_apart(s)?.as_ref(), d, tol),
        Err(e) if e.is_cancelled() || e.is_out_of_fuel() => Err(e),
        Ok(Some(_)) | Err(_) => Ok(false),
    }
}

/// The most sampled nets [`SampledNetMemo`] keeps; it is emptied when full, so memory stays
/// bounded (a net is a few hundred thousand numbers at most: the knot budget's).
const MOST_SAMPLED_NETS: usize = 64;

/// Not upstream (#33805): the budgeted sampled nets [`offset_fit_runs_away`] fitted, by the
/// content of the base, the distance and the tolerance ([`sampled_net_key`]), `None` for one
/// that ran past its budget. An offset detects a runaway fit on every spline face before it
/// builds anything, and its build then samples the same net again ([`sampled_offset_within`]);
/// this keeps the first. A hit is the net the fit computes, so clearing it changes no result,
/// only speed. Off when [`Kernel::memoize_curve_caches`] is false.
#[derive(Debug, Default)]
pub struct SampledNetMemo {
    entries: std::collections::HashMap<crate::geom::content::ContentId, Sampled>,
    hits: u64,
    misses: u64,
}

/// How many nets the kernel's [`SampledNetMemo`] holds, and its hits and misses so far.
#[must_use]
pub fn sampled_net_memo_stats(k: &Kernel) -> (usize, u64, u64) {
    with_sampled_nets(k, |memo| (memo.entries.len(), memo.hits, memo.misses))
}

/// What [`SampledNetMemo`] keeps of one budgeted sampled fit.
#[derive(Debug, Clone)]
enum Sampled {
    /// The net, within its budget.
    Net(CertifiedOffset),
    /// The fit ran past its budget.
    RanAway,
}

impl Sampled {
    fn of(made: Option<CertifiedOffset>) -> Self {
        made.map_or(Self::RanAway, Self::Net)
    }

    fn net(self) -> Option<CertifiedOffset> {
        match self {
            Self::Net(made) => Some(made),
            Self::RanAway => None,
        }
    }
}

/// The remembered fit for `key`, counted as a hit or a miss.
fn remembered(k: &Kernel, key: crate::geom::content::ContentId) -> Option<Sampled> {
    with_sampled_nets(k, |memo| {
        let found = memo.entries.get(&key).cloned();
        if found.is_some() {
            memo.hits += 1;
        } else {
            memo.misses += 1;
        }
        found
    })
}

/// `f` on the kernel's [`SampledNetMemo`], made empty where the kernel holds none yet (or a
/// memo of another kind, which it replaces: either is only speed).
fn with_sampled_nets<R>(k: &Kernel, f: impl FnOnce(&mut SampledNetMemo) -> R) -> R {
    let mut slot = k
        .caches
        .layer_memo
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if !slot.as_ref().is_some_and(|m| m.is::<SampledNetMemo>()) {
        *slot = Some(Box::new(SampledNetMemo::default()));
    }
    let mut fresh = SampledNetMemo::default();
    let memo = slot
        .as_mut()
        .and_then(|m| m.downcast_mut::<SampledNetMemo>())
        .unwrap_or(&mut fresh);
    f(memo)
}

/// The digest of everything a sampled offset net reads: the base's degrees, knots and control
/// points, the distance and the tolerance. The kernel's settings are not in it: the sampled fit
/// reads none of them (only its stop and its workers), so a shell's executive, whose kernel
/// context differs from the detection's, finds the net the detection fitted. `None` when the
/// kernel keeps no memos ([`Kernel::memoize_curve_caches`]).
fn sampled_net_key(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    tol: f64,
) -> Option<crate::geom::content::ContentId> {
    use crate::geom::content::{Content, Digest};
    if !k.memoize_curve_caches {
        return None;
    }
    let mut g = Digest::new();
    g.tag(0x5A4E_7E75);
    let (p, q) = s.degrees();
    g.usize(p);
    g.usize(q);
    g.f64s(s.u_knots());
    g.f64s(s.v_knots());
    let rows = s.cpts();
    g.usize(rows.len());
    for row in &rows {
        row.as_slice().content(&mut g)?;
    }
    g.f64(d);
    g.f64(tol);
    Some(g.finish())
}

/// [`offset_net`] sampled at `tol` with its knot budget, remembered ([`SampledNetMemo`]).
fn remembered_sampled_net(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    tol: f64,
) -> Result<Option<CertifiedOffset>> {
    let key = sampled_net_key(k, s, d, tol);
    if let Some(hit) = key.and_then(|key| remembered(k, key)) {
        return Ok(hit.net());
    }
    let made = offset_net(k, s, d, tol, Judge::Sampled, true)?;
    if let Some(key) = key {
        let kept = Sampled::of(made.clone());
        with_sampled_nets(k, |memo| {
            if memo.entries.len() >= MOST_SAMPLED_NETS {
                memo.entries.clear();
            }
            memo.entries.insert(key, kept);
        });
    }
    Ok(made)
}

/// [`sampled_offset`] at `tol`, fitted again at `coarsest` where its net needs more knots
/// than its budget, as [`certified_offset_within`].
///
/// # Errors
///
/// Those of [`sampled_offset`].
pub fn sampled_offset_within(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    tol: f64,
    coarsest: f64,
) -> Result<(CertifiedOffset, bool)> {
    // (#28775) a surface of revolution's net is proved as cheaply as sampled
    if let Some(made) = revolution::revolution_offset(k, s, d, tol)? {
        return Ok((made, false));
    }
    let budgeted = coarsest > tol;
    // the net the runaway detection sampled at `tol` before the operation built anything
    // ([`offset_fit_runs_away`]), taken again instead of fitted twice: a budgeted fit that
    // stays in its budget is the unbudgeted one, bit for bit
    let first = match sampled_net_key(k, s, d, tol).and_then(|key| remembered(k, key)) {
        Some(Sampled::Net(made)) => Ok(Some(made)),
        Some(Sampled::RanAway) if budgeted => Ok(None),
        _ => offset_net(k, s, d, tol, Judge::Sampled, budgeted),
    };
    let sampled = match first {
        Ok(Some(made)) => Ok(made),
        Ok(None) => offset_net(k, s, d, coarsest, Judge::Sampled, false)
            .and_then(|made| made.ok_or_else(|| invalid("an unbudgeted net"))),
        Err(e) => Err(e),
    };
    match sampled {
        Ok(made) => Ok((made, true)),
        Err(e) if e.is_cancelled() || e.is_out_of_fuel() => Err(e),
        Err(_) => Ok((general_offset_within(k, s, d, tol, coarsest)?, false)),
    }
}

/// The local parameter of sample `i` of [`SAMPLES`]: the middle of its part.
#[allow(clippy::cast_precision_loss)] // SAMPLES is small
fn sample_at(i: usize) -> f64 {
    (i as f64 + 0.5) / SAMPLES as f64
}

/// The Bernstein basis tables ([`basis_table`]) of every degree up to a surface's at one set of
/// local parameters, made once for all the patches sampled there.
struct GridTables<const N: usize> {
    /// The table of degree `n` at `n`.
    of_degree: Vec<Vec<[f64; N]>>,
}

impl<const N: usize> GridTables<N> {
    /// The tables at `ts` for the degrees up to `most`, and no higher than [`MAX_DEGREE`].
    fn up_to(most: usize, ts: &[f64; N]) -> Self {
        Self {
            of_degree: (0..=most).map_while(|n| basis_table(n, ts)).collect(),
        }
    }

    /// `b` at every pair of the parameters ([`Bernstein2::values_on`]); `None` for a degree that
    /// has no table.
    fn values(&self, b: &Bernstein2) -> Option<[[f64; N]; N]> {
        let (du, dv) = b.degrees();
        b.values_on(self.of_degree.get(du)?, self.of_degree.get(dv)?)
    }

    /// [`Self::values`] of each coordinate.
    fn values3(&self, b: &Bernstein3) -> Option<[[[f64; N]; N]; 3]> {
        let [x, y, z] = b;
        Some([self.values(x)?, self.values(y)?, self.values(z)?])
    }
}

/// The highest degree of `patches` in either direction (0 for none).
fn highest_degree<'a>(patches: impl Iterator<Item = &'a Patch>) -> usize {
    patches
        .map(|patch| {
            let [x, _, _] = &patch.p;
            let (du, dv) = x.degrees();
            du.max(dv)
        })
        .max()
        .unwrap_or(0)
}

/// The tables of [`sampled_patch_bound`]'s samples for the degrees of a candidate net's `patches`.
fn sample_tables<'a>(patches: impl Iterator<Item = &'a Patch>) -> GridTables<SAMPLES> {
    GridTables::up_to(highest_degree(patches), &core::array::from_fn(sample_at))
}

/// The largest distance, times [`SAMPLED_BOUND_FACTOR`], of the offset patch `gpatch` (local
/// coordinates over `sub`) from the exact offset `S + d n` of the base (patches `ps` over
/// the breakpoints `ub`, `vb`), at the [`SAMPLES`] by [`SAMPLES`] middles of the patch, and
/// the split a patch above `tol` asks for: across the direction in which the exact offset
/// bends more over the patch (the larger second difference of its sampled points), as
/// [`patch_bound`] gives it.
///
/// # Errors
///
/// `InvalidInput` for a distance that is not finite; those of [`PatchEval::point_and_normal`].
#[allow(clippy::too_many_arguments)]
fn sampled_patch_bound(
    ub: &[f64],
    vb: &[f64],
    evals: &[Vec<PatchEval>],
    sub: [f64; 4],
    gpatch: &Patch,
    d: f64,
    tol: f64,
    mid: (f64, f64),
    tables: &GridTables<SAMPLES>,
) -> Result<(f64, [Option<f64>; 2])> {
    let [a, bb, c, e] = sub;
    let at = sample_at;
    // the candidate patch at every sample at once (a tensor product of basis tables), where
    // each of its coordinates is not of a degree the tables serve, at each sample alone (and a
    // rational patch, #28775's turned nets, at each sample alone: [`net_point`])
    let candidate = if gpatch.w.is_none() {
        tables.values3(&gpatch.p)
    } else {
        None
    };
    // the base at every sample at once where they all lie on one plain patch of it (the net's
    // breakpoints hold the base's, so its patches lie within the base's); else point by point
    let us: [f64; SAMPLES] = core::array::from_fn(|i| a + (bb - a) * at(i));
    let vs: [f64; SAMPLES] = core::array::from_fn(|j| c + (e - c) * at(j));
    let one_span = |knots: &[f64], xs: &[f64; SAMPLES]| {
        let first = span_of(knots, xs.first().copied().unwrap_or(0.0));
        xs.iter()
            .all(|&x| span_of(knots, x) == first)
            .then_some(first)
    };
    let base = one_span(ub, &us)
        .zip(one_span(vb, &vs))
        .and_then(|(iu, iv)| evals.get(iu)?.get(iv))
        .and_then(|pe| pe.points_and_normals_on(&us, &vs))
        .transpose()?;
    let mut exact = [[Vec3::default(); SAMPLES]; SAMPLES];
    let mut worst: f64 = 0.0;
    for (i, row) in exact.iter_mut().enumerate() {
        let s = at(i);
        let u = us.get(i).copied().unwrap_or(a);
        for (j, o) in row.iter_mut().enumerate() {
            let t = at(j);
            let v = vs.get(j).copied().unwrap_or(c);
            let (point, n) = match base.as_ref().and_then(|g| g.get(i)?.get(j).copied()) {
                Some(pn) => pn,
                None => point_and_normal_in(ub, vb, evals, u, v)?,
            };
            *o = point + n * d;
            let on = candidate
                .as_ref()
                .and_then(|[x, y, z]| {
                    let at =
                        |g: &[[f64; SAMPLES]; SAMPLES]| g.get(i).and_then(|r| r.get(j)).copied();
                    Some(Vec3::new(at(x)?, at(y)?, at(z)?))
                })
                .unwrap_or_else(|| net_point(gpatch, s, t));
            let gap = (on - *o).length();
            if !gap.is_finite() {
                return Err(invalid("a sampled distance is finite"));
            }
            worst = worst.max(gap);
        }
    }
    let bound = SAMPLED_BOUND_FACTOR * worst;
    let mut splits = [None, None];
    if bound > tol {
        // the second difference across each row (along u) and down each column (along v)
        let middle = SAMPLES / 2;
        let sag = |a: Option<&Vec3>, m: Option<&Vec3>, b: Option<&Vec3>| match (a, m, b) {
            (Some(&a), Some(&m), Some(&b)) => (a + b - m * 2.0).length(),
            _ => 0.0,
        };
        let (first_row, middle_row, last_row) = (exact.first(), exact.get(middle), exact.last());
        let mut bend: [f64; 2] = [0.0, 0.0];
        for k in 0..SAMPLES {
            let along_u = sag(
                first_row.and_then(|r| r.get(k)),
                middle_row.and_then(|r| r.get(k)),
                last_row.and_then(|r| r.get(k)),
            );
            bend[0] = bend[0].max(along_u);
        }
        for row in &exact {
            bend[1] = bend[1].max(sag(row.first(), row.get(middle), row.last()));
        }
        if bend[0] >= bend[1] {
            splits[0] = Some(mid.0);
        } else {
            splits[1] = Some(mid.1);
        }
    }
    Ok((bound, splits))
}

/// One patch of a candidate net as [`offset_net`] judges it: its bound, the splits it asks
/// for, and (proved) its certificates.
type Judged = (f64, [Option<f64>; 2], Option<PatchProof>);

/// [`certified_offset`] and [`sampled_offset`]: the net refined until every patch is within
/// `tol`, judged as `judge` says.
fn offset_net(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    tol: f64,
    judge: Judge,
    budgeted: bool,
) -> Result<Option<CertifiedOffset>> {
    if !positive(d.abs()) || !positive(tol) {
        return Err(invalid("a zero offset distance or tolerance"));
    }
    let apart = poles_apart(s)?;
    let s = apart.as_ref();
    let b = Binomials::new();
    let (p, q) = s.degrees();
    let (sub, sub_mults) = breakpoints(s.u_knots(), p)?;
    let (svb, svb_mults) = breakpoints(s.v_knots(), q)?;
    let (ub, vb, ps) = patches(s)?;
    let evals = patch_evals(&ps);
    // how the joints at multiplicity p (q) meet: proved tangent continuous (an exact
    // extension's), or their offsets near enough for the net to pass between
    let meetings = |mults: &[usize], deg: usize, along_u: bool| -> Result<Vec<Meeting>> {
        mults
            .iter()
            .zip(1..)
            .map(|(&m, at)| {
                if m == deg {
                    joint_meeting(&ps, along_u, at, d, tol, &b)
                } else {
                    Ok(Meeting::Apart)
                }
            })
            .collect()
    };
    let joints_u = meetings(&sub_mults, p, true)?;
    let joints_v = meetings(&svb_mults, q, false)?;
    if !crossings_meet([&ub, &vb], &evals, [&joints_u, &joints_v], d, tol)? {
        return Err(invalid(CREASED));
    }
    let smooth_u: Vec<bool> = joints_u.iter().map(|&j| j != Meeting::Apart).collect();
    let smooth_v: Vec<bool> = joints_v.iter().map(|&j| j != Meeting::Apart).collect();
    // a base closed on itself tangent continuously: its offset is closed so too
    let seams = [seam_meets(s, true, d, tol)?, seam_meets(s, false, d, tol)?];
    // On a smooth order-1 polar cap boundary, the exact offset is one constant point
    // `pole + n_apex * d` across all patches touching that boundary; evaluating it once from
    // the common tangent plane avoids narrow-span derivative noise and spline ringing.
    let mut pole_clamps: Vec<(PoleSide, Vec3)> = Vec::new();
    for side in [PoleSide::U0, PoleSide::U1, PoleSide::V0, PoleSide::V1] {
        if let Some((pole, n_apex)) = smooth_pole_boundary(k, &ps, side, d, tol)? {
            pole_clamps.push((side, pole + n_apex * d));
        }
    }
    let mut extra_u: Vec<f64> = Vec::new();
    let mut extra_v: Vec<f64> = Vec::new();
    // the knots each direction may take before a budgeted fit gives up at `tol`
    let allowed = |breaks: &[f64]| {
        breaks
            .len()
            .saturating_sub(1)
            .saturating_mul(RELAX_AFTER_PER_SPAN)
            .max(RELAX_AFTER_MIN)
    };
    let (allowed_u, allowed_v) = (allowed(&sub), allowed(&svb));
    for _round in 0..MAX_ROUNDS {
        k.check_cancelled(OP)?;
        if budgeted && (extra_u.len() > allowed_u || extra_v.len() > allowed_v) {
            return Ok(None);
        }
        let ku = offset_knots(&sub, &sub_mults, &smooth_u, p, &extra_u)?;
        let kv = offset_knots(&svb, &svb_mults, &smooth_v, q, &extra_v)?;
        let gu = greville(&ku);
        let gv = greville(&kv);
        let (nu_g, nv_g) = (gu.len(), gv.len());
        let on_joint_u = joint_points(&ku, nu_g, &ub, &joints_u);
        let on_joint_v = joint_points(&kv, nv_g, &vb, &joints_v);
        // the exact offset at the net's Greville points, a row of them per item
        let grid_row = |wk: &Kernel, i: usize| -> Result<Vec<Vec3>> {
            wk.check_cancelled(OP)?;
            let &u = gu
                .get(i)
                .ok_or_else(|| invalid("offset u Greville point"))?;
            let mut row = Vec::new();
            for (j, &v) in gv.iter().enumerate() {
                let clamped = pole_clamps.iter().find_map(|&(side, q)| {
                    let on = match side {
                        PoleSide::U0 => i == 0,
                        PoleSide::U1 => i + 1 == nu_g,
                        PoleSide::V0 => j == 0,
                        PoleSide::V1 => j + 1 == nv_g,
                    };
                    on.then_some(q)
                });
                let on = [
                    on_joint_u.get(i).copied().flatten(),
                    on_joint_v.get(j).copied().flatten(),
                ];
                let halfway = on
                    .iter()
                    .flatten()
                    .any(|&(_, joint)| joint == Meeting::Halfway);
                let pt = if let Some(q) = clamped {
                    q
                } else if halfway {
                    let after = on.map(|joint| joint.map(|(at, _)| at));
                    middle(offsets_beside([&ub, &vb], &evals, [u, v], after, d)?)
                } else {
                    let (point, n) = point_and_normal_in(&ub, &vb, &evals, u, v)?;
                    point + n * d
                };
                row.push(pt);
            }
            Ok(row)
        };
        // A small interpolation grid needs less work than dispatching rows
        // to worker kernels. Keep the same row and error order on both paths.
        let grid: Vec<Vec<Vec3>> = if nu_g.saturating_mul(nv_g) <= 256 {
            (0..nu_g).map(|i| grid_row(k, i)).collect::<Result<_>>()?
        } else {
            each_beside(k, nu_g, grid_row)?
        };
        let g = interpolate(&grid, &gu, &gv, &ku, &kv, &pole_clamps, seams)?;
        let (gub, _) = breakpoints(&ku, DEGREE)?;
        let (gvb, _) = breakpoints(&kv, DEGREE)?;
        // a sampled fit needs each patch only while it judges it (the records of a proved one are
        // made from them all), so its patches are made a row at a time, by the row's own item
        let rows = match judge {
            Judge::Sampled => PatchRows::of(&g, &gub, &gvb)?,
            Judge::Proved => None,
        };
        let gp = match rows {
            Some(_) => Vec::new(),
            None => offset_patches(&g)?,
        };
        let tables = GridTables::up_to(DEGREE, &core::array::from_fn(sample_at));
        // each patch judged, a row of them per item: its bound, the splits it asks for and
        // (proved) its certificates. The cancel token is polled before each patch (#28777
        // review, docs/offset-and-shell.md §8.7), so a cancel stops the judging at the next
        // patch, not after the row.
        let spans = gub.len().saturating_sub(1);
        let judged = each_beside(k, spans, |wk, iu| -> Result<Vec<Judged>> {
            let made = rows.as_ref().map(|rows| rows.row(iu)).transpose()?;
            let (Some(row), Some(&a), Some(&bb)) = (
                made.as_ref().or_else(|| gp.get(iu)),
                gub.get(iu),
                gub.get(iu + 1),
            ) else {
                return Err(invalid("offset u breakpoint"));
            };
            let mut out = Vec::new();
            for (iv, gpatch) in row.iter().enumerate() {
                wk.check_cancelled(OP)?;
                let (Some(&c), Some(&e)) = (gvb.get(iv), gvb.get(iv + 1)) else {
                    return Err(invalid("offset v breakpoint"));
                };
                let um = 0.5 * (a + bb);
                let vm = 0.5 * (c + e);
                let spatch = ps
                    .get(span_of(&ub, um))
                    .and_then(|r| r.get(span_of(&vb, vm)))
                    .ok_or_else(|| invalid("no base patch under an offset patch"))?;
                out.push(match judge {
                    Judge::Proved => {
                        let proof =
                            patch_proof(spatch, [a, bb, c, e], gpatch, d, tol, &b, (um, vm))?;
                        (proof.bound, proof.splits, Some(proof))
                    }
                    Judge::Sampled => {
                        let (bound, splits) = sampled_patch_bound(
                            &ub,
                            &vb,
                            &evals,
                            [a, bb, c, e],
                            gpatch,
                            d,
                            tol,
                            (um, vm),
                            &tables,
                        )?;
                        (bound, splits, None)
                    }
                });
            }
            Ok(out)
        })?;
        // a cancel that came while the last patches were judged is met here, before their net
        // is accepted
        k.check_cancelled(OP)?;
        let mut worst: f64 = 0.0;
        let mut split_u: Vec<f64> = Vec::new();
        let mut split_v: Vec<f64> = Vec::new();
        let mut proofs: Vec<PatchProof> = Vec::new();
        for row in judged {
            for (bound, splits, proof) in row {
                proofs.extend(proof);
                split_u.extend(splits[0]);
                split_v.extend(splits[1]);
                worst = worst.max(bound);
            }
        }
        if worst <= tol {
            // the bound the sheet's record states, from this round's certificates (a sampled
            // net has none: its record states the sampled bound)
            let record_bound = match judge {
                Judge::Proved => record_bound(k, &ub, &vb, &ps, &gub, &gvb, &gp, &proofs, d, &b)?,
                Judge::Sampled => None,
            };
            return Ok(Some(CertifiedOffset {
                surface: g,
                bound: worst,
                record_bound,
                circle_joints: false,
            }));
        }
        for (extra, mut add) in [(&mut extra_u, split_u), (&mut extra_v, split_v)] {
            add.sort_by(f64::total_cmp);
            add.dedup();
            extra.extend(add);
            if extra.len() > MAX_SPANS {
                break;
            }
        }
        if extra_u.len() > MAX_SPANS || extra_v.len() > MAX_SPANS {
            break;
        }
    }
    Err(SolidError::NotConverged {
        operation: OP,
        iterations: u32::try_from(MAX_ROUNDS).unwrap_or(u32::MAX),
    })
}

/// The regularity forms of one patch: `Q = q0 - X q1` with `X = sqrt(x2)`, built in the
/// patch's own frame ([`own_frame`]), each with a bound of its coefficients' rounding
/// ([`Bounded`]).
#[derive(Debug, Clone)]
struct RegularityForms {
    /// `X'^4 + d^2 w^2 K'` (with the order-1 pole factor `L^4` divided out when `pole_factored`
    /// at a smooth pole, `L^3` at a sharp one, [`Self::new_cone`]).
    q0: Bounded,
    /// `d H'` (with `L^3` divided out when `pole_factored`, `L^2` at a sharp pole).
    q1: Bounded,
    /// `X'^2` (with `L^2` divided out when `pole_factored`).
    x2: Bounded,
    /// Whether an order-1 pole factor `L` was factored out of `N' = L N_tilde`.
    pole_factored: bool,
    /// The pole factor `L` left in the trace at a sharp pole ([`Self::new_cone`]), `None`
    /// elsewhere: with `X' = L X` and `d H' = L^2 q1` there,
    /// `2 X'^3 - d H' = L^2 (2 L X^3 - q1)`, where a smooth pole's `L^3` divides out whole.
    trace: Option<Bounded>,
}

/// A patch's net and the form that bounds its tangents ([`Geometry::reach`]), for a region
/// that places patches by them ([`FaceRegion::needs_reach`]).
#[derive(Debug, Clone)]
struct Geometry {
    /// `P` in the surface's own coordinates, and `w` (`None`: polynomial), with their
    /// rounding bounds.
    p: Bounded3,
    w: Option<Bounded>,
    /// `A_u . A_u + A_v . A_v`.
    frob: Bounded,
}

/// What a region learns of a parameter box from the surface over it ([`FaceRegion::place`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reach {
    /// A lower bound on the surface's least stretch over the box, `|S_u a + S_v b| / |(a, b)|`
    /// in the surface's parameters (0 where none is proved).
    pub stretch: f64,
    /// A box in space `[x0, x1, y0, y1, z0, z1]` holding the surface over the box (`None`
    /// where it is not bounded).
    pub hull: Option<[f64; 6]>,
}

impl Reach {
    /// Nothing known.
    pub const NONE: Reach = Reach {
        stretch: 0.0,
        hull: None,
    };
}

impl Geometry {
    /// Patch `s`'s net and `A_u . A_u + A_v . A_v` (in its own frame, as
    /// [`RegularityForms::new`] builds its tangents).
    fn of(s: &Patch, b: &Binomials) -> Result<Self> {
        let (p, w) = own_frame(s)?;
        let (au, av) = homogeneous_tangents_bounded(&p, w.as_ref(), b)?;
        let frob = dot_bounded(&au, &au, b)?.add(&dot_bounded(&av, &av, b)?, b)?;
        Ok(Self {
            p: s.p.clone().map(Bounded::exact),
            w: s.w.clone().map(Bounded::exact),
            frob,
        })
    }

    /// The geometry on `within` of its square, as [`RegularityForms::restricted`].
    fn restricted(&self, within: [f64; 4]) -> Self {
        Self {
            p: self.p.each_ref().map(|c| restricted(c, within)),
            w: self.w.as_ref().map(|w| restricted(w, within)),
            frob: restricted(&self.frob, within),
        }
    }

    /// The four quarters, in [`RegularityForms::quarters`]' order.
    fn quarters(&self) -> [Self; 4] {
        let r = |upper_u: bool, upper_v: bool| Self {
            p: self.p.each_ref().map(|c| c.quarter(upper_u, upper_v)),
            w: self.w.as_ref().map(|w| w.quarter(upper_u, upper_v)),
            frob: self.frob.quarter(upper_u, upper_v),
        };
        [
            r(false, false),
            r(true, false),
            r(false, true),
            r(true, true),
        ]
    }

    fn halves_u(&self) -> [Self; 2] {
        let r = |upper: bool| Self {
            p: self.p.each_ref().map(|c| c.half_u(upper)),
            w: self.w.as_ref().map(|w| w.half_u(upper)),
            frob: self.frob.half_u(upper),
        };
        [r(false), r(true)]
    }

    fn halves_v(&self) -> [Self; 2] {
        let r = |upper: bool| Self {
            p: self.p.each_ref().map(|c| c.half_v(upper)),
            w: self.w.as_ref().map(|w| w.half_v(upper)),
            frob: self.frob.half_v(upper),
        };
        [r(false), r(true)]
    }

    /// Recomputes `frob` (`A_u . A_u + A_v . A_v`) from a rebuilt local net `(p, w)`, keeping
    /// the world-frame control points `self.p` and `self.w` for the convex hull.
    fn with_rebuilt_frob(&self, p: &Bounded3, w: Option<&Bounded>, b: &Binomials) -> Result<Self> {
        let (au, av) = homogeneous_tangents_bounded(p, w, b)?;
        let frob = dot_bounded(&au, &au, b)?.add(&dot_bounded(&av, &av, b)?, b)?;
        Ok(Self {
            p: self.p.clone(),
            w: self.w.clone(),
            frob,
        })
    }

    /// The patch's [`Reach`], `x2` its [`RegularityForms`]' `X'^2`, `scale` the larger side of the parameter box its forms were
    /// first built on (they are restricted since, so their derivatives are in that box's
    /// parameters). With `A = [A_u, A_v]` the homogeneous tangents, `S_u = A_u / w^2`, ...,
    /// and `A_u x A_v = w N'` (`|N'| = X'`): the least singular value of `A` is at least its
    /// area `|A_u x A_v|` over its Frobenius norm, so the stretch is at least
    /// `X' / (w sqrt(E' + G'))`, bounded below by the forms' least and largest coefficients
    /// less and plus their rounding bounds (the convex hull property; `w > 0` proved
    /// likewise), then divided by `scale` for the surface's own parameters, and by `1 + 1e-9`
    /// for the rounding of these few operations. The hull is the box of the net's points
    /// `P_i / w_i`, widened by their rounding bounds and the same share.
    fn reach(&self, x2: &Bounded, scale: f64) -> Reach {
        let g = self;
        let (w_lo, w_hi, w_err) = g.w.as_ref().map_or((1.0, 1.0, 0.0), |w| {
            (w.f.min_coefficient(), w.f.max_coefficient(), w.err)
        });
        let (w_lo, w_hi) = (w_lo - w_err, w_hi + w_err);
        if !(positive(w_lo) && w_hi.is_finite()) {
            return Reach::NONE;
        }
        let x_lo = (x2.f.min_coefficient() - x2.err).max(0.0).sqrt();
        let f_hi = (g.frob.f.max_coefficient() + g.frob.err).max(0.0).sqrt();
        let stretch = if positive(f_hi) && positive(scale) {
            x_lo / (w_hi * f_hi) / scale / (1.0 + 1e-9)
        } else {
            0.0
        };
        let stretch = if stretch.is_finite() { stretch } else { 0.0 };
        let mut hull = [
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
        ];
        let [px, py, pz] = &g.p;
        let p_err = px.err.max(py.err).max(pz.err);
        let (cx, cy, cz) = (
            px.f.coefficients(),
            py.f.coefficients(),
            pz.f.coefficients(),
        );
        for i in 0..cx.len() {
            let w =
                g.w.as_ref()
                    .map_or(Some(1.0), |w| w.f.coefficients().get(i).copied());
            let (Some(x), Some(y), Some(z), Some(w)) = (cx.get(i), cy.get(i), cz.get(i), w) else {
                return Reach {
                    stretch,
                    hull: None,
                };
            };
            if !positive(w - w_err) {
                return Reach {
                    stretch,
                    hull: None,
                };
            }
            let (x, y, z) = (x / w, y / w, z / w);
            // |P / w - P' / w'| for P, w within their errors of P', w'
            let pad = (p_err + x.abs().max(y.abs()).max(z.abs()) * w_err) / (w - w_err);
            let pad = pad + 1e-9 * (pad + x.abs().max(y.abs()).max(z.abs()));
            let [x0, x1, y0, y1, z0, z1] = hull;
            hull = [
                x0.min(x - pad),
                x1.max(x + pad),
                y0.min(y - pad),
                y1.max(y + pad),
                z0.min(z - pad),
                z1.max(z + pad),
            ];
        }
        Reach {
            stretch,
            hull: hull.iter().all(|x| x.is_finite()).then_some(hull),
        }
    }
}

impl RegularityForms {
    fn new(s: &Patch, d: f64, b: &Binomials) -> Result<Self> {
        if let Some((side, pole)) = detect_pole(s) {
            if let Some(forms) = Self::new_pole(s, side, pole, d, b)? {
                return Ok(forms);
            }
        }
        let (p, w) = own_frame(s)?;
        Self::from_bounded(&p, w.as_ref(), d, b)
    }

    fn from_bounded(p: &Bounded3, w: Option<&Bounded>, d: f64, b: &Binomials) -> Result<Self> {
        let (au, av) = homogeneous_tangents_bounded(p, w, b)?;
        let ax = reduced_normal_bounded(p, w, b)?;
        let x2 = dot_bounded(&ax, &ax, b)?;
        let second = |pdd: Bounded3, wdd: Option<Bounded>| -> Result<Bounded> {
            let v = match (w, wdd) {
                (Some(w), Some(wdd)) => {
                    sub3_bounded(&mul3_bounded(&pdd, w, b)?, &mul3_bounded(p, &wdd, b)?, b)?
                }
                _ => pdd,
            };
            dot_bounded(&v, &ax, b)
        };
        let puu = deriv_u3_bounded(&deriv_u3_bounded(p));
        let puv = deriv_v3_bounded(&deriv_u3_bounded(p));
        let pvv = deriv_v3_bounded(&deriv_v3_bounded(p));
        let l = second(puu, w.map(|w| w.deriv_u().deriv_u()))?;
        let m = second(puv, w.map(|w| w.deriv_u().deriv_v()))?;
        let n = second(pvv, w.map(|w| w.deriv_v().deriv_v()))?;
        let e1 = dot_bounded(&au, &au, b)?;
        let f1 = dot_bounded(&au, &av, b)?;
        let g1 = dot_bounded(&av, &av, b)?;
        let h = e1
            .mul(&n, b)?
            .add(&g1.mul(&l, b)?, b)?
            .add_scaled(&f1.mul(&m, b)?, -2.0, b)?;
        let k = l.mul(&n, b)?.sub(&m.mul(&m, b)?, b)?;
        let w2 = match w {
            Some(w) => w.mul(w, b)?,
            None => Bounded::exact(Bernstein2::constant(1.0)),
        };
        // `d^2 w^2 K'` as `d (d w^2 K')`, each product with `d` counted
        let q0 = x2.mul(&x2, b)?.add_scaled(&w2.mul(&k, b)?.scale(d), d, b)?;
        let q1 = h.scale(d);
        Ok(Self {
            q0,
            q1,
            x2,
            pole_factored: false,
            trace: None,
        })
    }

    /// Pole-factored [`RegularityForms`] for a smooth order-1 polar cap (e.g. a spherical cap or
    /// rational biquadratic polar corner patch whose tangent vectors leaving `pole` lie in one
    /// tangent plane):
    /// canonicalises `side` to `v = 1`, divides `P - pole * w = (1 - v) Q`, verifies that all
    /// pole-edge tangent vectors `Q(u, 1)` are coplanar (refusing cones and cusps by returning
    /// `Ok(None)`), rotates into that tangent plane's orthonormal frame so `Q_uu . (Q x Q_u)`
    /// vanishes identically on `v = 1`, and factors out `(1 - v)^4` from `Q = X'^4 - d X' H' + d^2 w^2 K'`.
    fn new_pole(
        s: &Patch,
        side: PoleSide,
        pole: Vec3,
        d: f64,
        b: &Binomials,
    ) -> Result<Option<Self>> {
        let (p_shifted_orig, pole_residual) = shift_and_zero_pole(s, side, pole)?;
        let p_v1 = side.to_v1_vec(&p_shifted_orig);
        let w_v1 = s.w.as_ref().map(|w| Bounded::exact(side.to_v1_scalar(w)));
        let make_bounded = |f: Bernstein2| -> Bounded {
            let size = f.max_abs_coefficient();
            let err = if size.is_finite() {
                gamma(1) * size + pole_residual + f64::MIN_POSITIVE
            } else {
                f64::INFINITY
            };
            Bounded { f, err }
        };
        let [px, py, pz] = p_v1;
        let p_bounded: Bounded3 = [make_bounded(px), make_bounded(py), make_bounded(pz)];
        let Some(q_raw) = div_v1_3_bounded(&p_bounded) else {
            return Ok(None);
        };
        let [qx, qy, qz] = &q_raw;
        let (du, dv_q) = qx.f.degrees();
        let stride = dv_q + 1;
        // Extract the v = 1 tangent vectors leaving the apex pole.
        let mut tangents: Vec<Vec3> = Vec::new();
        for i in 0..=du {
            let idx = i * stride + dv_q;
            let (Some(&x), Some(&y), Some(&z)) = (
                qx.f.coefficients().get(idx),
                qy.f.coefficients().get(idx),
                qz.f.coefficients().get(idx),
            ) else {
                return Ok(None);
            };
            let v = Vec3::new(x, y, z);
            if !(v.x.is_finite() && v.y.is_finite() && v.z.is_finite()) {
                return Ok(None);
            }
            tangents.push(v);
        }
        let mut best_cross = Vec3::ZERO;
        let mut best_cross_len = 0.0_f64;
        for (a, &va) in tangents.iter().enumerate() {
            for &vb in tangents.iter().skip(a + 1) {
                let c = va.cross(vb);
                let l = c.length();
                if l > best_cross_len {
                    best_cross_len = l;
                    best_cross = c;
                }
            }
        }
        if !positive(best_cross_len) || !best_cross_len.is_finite() {
            return Ok(None);
        }
        let n_hat = best_cross * (1.0 / best_cross_len);
        let max_v = tangents.iter().map(|v| v.length()).fold(0.0_f64, f64::max);
        if !positive(max_v) || !max_v.is_finite() {
            return Ok(None);
        }
        // Smooth cap test: every tangent vector leaving the apex must lie in the tangent plane
        // perpendicular to `n_hat` to floating-point rounding (cones and cusps fail here).
        let off_plane = tangents
            .iter()
            .map(|v| v.dot(n_hat).abs())
            .fold(0.0_f64, f64::max);
        if off_plane > gamma(64) * max_v + f64::MIN_POSITIVE {
            // the tangents leave the apex on a cone: a sharp pole
            return Self::new_cone(&q_raw, w_v1.as_ref(), side, d, b);
        }
        let best_v = tangents
            .iter()
            .copied()
            .max_by(|a, b_v| a.length().total_cmp(&b_v.length()))
            .unwrap_or(Vec3::ZERO);
        let t1 = best_v - n_hat * best_v.dot(n_hat);
        let t1_len = t1.length();
        if !positive(t1_len) || !t1_len.is_finite() {
            return Ok(None);
        }
        let e1 = t1 * (1.0 / t1_len);
        let e2 = n_hat.cross(e1);
        let e2_len = e2.length();
        if !positive(e2_len) || !e2_len.is_finite() {
            return Ok(None);
        }
        let e2 = e2 * (1.0 / e2_len);

        // Rotate `q_raw` into the right-handed orthonormal tangent frame `(e1, e2, n_hat)`,
        // zeroing the tiny rounding residual on `v = 1` of the normal (`z`) component and
        // accounting for it in `err`.
        let rotate_axis = |axis: Vec3, zero_v1: bool| -> Result<Bounded> {
            let cx = qx.f.coefficients();
            let cy = qy.f.coefficients();
            let cz = qz.f.coefficients();
            let mut out = Vec::new();
            let mut z_res = 0.0_f64;
            for i in 0..=du {
                for j in 0..=dv_q {
                    let idx = i * stride + j;
                    let x = cx.get(idx).copied().unwrap_or(0.0);
                    let y = cy.get(idx).copied().unwrap_or(0.0);
                    let z = cz.get(idx).copied().unwrap_or(0.0);
                    let val = axis.x * x + axis.y * y + axis.z * z;
                    if zero_v1 && j == dv_q {
                        z_res = z_res.max(val.abs());
                        out.push(0.0);
                    } else {
                        out.push(val);
                    }
                }
            }
            let f = Bernstein2::new(du, dv_q, out)?;
            let carried = axis.x.abs() * qx.err + axis.y.abs() * qy.err + axis.z.abs() * qz.err;
            let size =
                qx.f.max_abs_coefficient()
                    .max(qy.f.max_abs_coefficient())
                    .max(qz.f.max_abs_coefficient());
            let err = (carried + z_res + gamma(16) * size) * (1.0 + gamma(16)) + f64::MIN_POSITIVE;
            Ok(Bounded { f, err })
        };
        let q: Bounded3 = [
            rotate_axis(e1, false)?,
            rotate_axis(e2, false)?,
            rotate_axis(n_hat, true)?,
        ];

        let l_fac = Bounded::exact(Bernstein2::one_minus_v());
        let qu = deriv_u3_bounded(&q);
        let qv = deriv_v3_bounded(&q);
        let quu = deriv_u3_bounded(&qu);
        let quv = deriv_v3_bounded(&qu);
        let qvv = deriv_v3_bounded(&qv);

        let q_x_qu = cross_bounded(&q, &qu, b)?;
        let qu_x_qv = cross_bounded(&qu, &qv, b)?;
        let q_x_qv = cross_bounded(&q, &qv, b)?;

        // Since q[2] == 0 on v = 1, g = Q_uu . (Q x Q_u) vanishes there.
        let g_tilde = if dv_q == 0 {
            // An exact polynomial bilinear triangle is planar and Q is linear in u.
            // A side collapsed only within rounding can instead have high curvature.
            if !s.exact_bilinear_triangle || pole_residual != 0.0 {
                return Ok(None);
            }
            Bounded::exact(Bernstein2::constant(0.0))
        } else {
            let g = dot_bounded(&quu, &q_x_qu, b)?;
            let Some(quotient) = g.div_v1() else {
                return Ok(None);
            };
            quotient
        };

        let (au_tilde, av, n_tilde, r_vec, w2, l_form, m_form, n_form) = if let Some(w) =
            w_v1.as_ref()
        {
            let wu = w.deriv_u();
            let wv = w.deriv_v();
            let wuu = wu.deriv_u();
            let wuv = wu.deriv_v();
            let wvv = wv.deriv_v();
            let w2 = w.mul(w, b)?;

            let au_t = sub3_bounded(&mul3_bounded(&qu, w, b)?, &mul3_bounded(&q, &wu, b)?, b)?;
            let av_tail = sub3_bounded(&mul3_bounded(&qv, w, b)?, &mul3_bounded(&q, &wv, b)?, b)?;
            let av_f = add3_bounded(
                &scale3_bounded(&mul3_bounded(&q, w, b)?, -1.0),
                &mul3_bounded(&av_tail, &l_fac, b)?,
                b,
            )?;
            let r_v = sub3_bounded(
                &add3_bounded(
                    &mul3_bounded(&qu_x_qv, w, b)?,
                    &mul3_bounded(&q_x_qu, &wv, b)?,
                    b,
                )?,
                &mul3_bounded(&q_x_qv, &wu, b)?,
                b,
            )?;
            let n_t = add3_bounded(
                &mul3_bounded(&q_x_qu, w, b)?,
                &mul3_bounded(&r_v, &l_fac, b)?,
                b,
            )?;

            let buu = sub3_bounded(&mul3_bounded(&quu, w, b)?, &mul3_bounded(&q, &wuu, b)?, b)?;
            let l_f = w2.mul(&g_tilde, b)?.add(&dot_bounded(&buu, &r_v, b)?, b)?;
            let buv = sub3_bounded(&mul3_bounded(&quv, w, b)?, &mul3_bounded(&q, &wuv, b)?, b)?;
            let m_f =
                dot_bounded(&buv, &n_t, b)?.sub(&w.mul(&dot_bounded(&qu, &r_v, b)?, b)?, b)?;
            let pvv_b = add3_bounded(
                &scale3_bounded(&qv, -2.0),
                &mul3_bounded(&qvv, &l_fac, b)?,
                b,
            )?;
            let bvv = sub3_bounded(
                &mul3_bounded(&pvv_b, w, b)?,
                &mul3_bounded(&mul3_bounded(&q, &l_fac, b)?, &wvv, b)?,
                b,
            )?;
            let n_f = dot_bounded(&bvv, &n_t, b)?;
            (au_t, av_f, n_t, r_v, w2, l_f, m_f, n_f)
        } else {
            let w2 = Bounded::exact(Bernstein2::constant(1.0));
            let au_t = qu.clone();
            let av_f = add3_bounded(&scale3_bounded(&q, -1.0), &mul3_bounded(&qv, &l_fac, b)?, b)?;
            let r_v = qu_x_qv;
            let n_t = add3_bounded(&q_x_qu, &mul3_bounded(&r_v, &l_fac, b)?, b)?;
            let l_f = g_tilde.add(&dot_bounded(&quu, &r_v, b)?, b)?;
            let m_f = dot_bounded(&quv, &n_t, b)?.sub(&dot_bounded(&qu, &r_v, b)?, b)?;
            let pvv_b = add3_bounded(
                &scale3_bounded(&qv, -2.0),
                &mul3_bounded(&qvv, &l_fac, b)?,
                b,
            )?;
            let n_f = dot_bounded(&pvv_b, &n_t, b)?;
            (au_t, av_f, n_t, r_v, w2, l_f, m_f, n_f)
        };
        let _ = r_vec;

        let d_canon = d * side.normal_sign();
        let x2 = dot_bounded(&n_tilde, &n_tilde, b)?;
        let e1 = dot_bounded(&au_tilde, &au_tilde, b)?;
        let f1 = dot_bounded(&au_tilde, &av, b)?;
        let g1 = dot_bounded(&av, &av, b)?;
        let h = e1
            .mul(&n_form, b)?
            .add(&g1.mul(&l_form, b)?, b)?
            .add_scaled(&f1.mul(&m_form, b)?, -2.0, b)?;
        let k = l_form.mul(&n_form, b)?.sub(&m_form.mul(&m_form, b)?, b)?;
        let q0 = x2
            .mul(&x2, b)?
            .add_scaled(&w2.mul(&k, b)?.scale(d_canon), d_canon, b)?;
        let q1 = h.scale(d_canon);
        Ok(Some(Self {
            q0: side.unmap_v1_bounded(&q0),
            q1: side.unmap_v1_bounded(&q1),
            x2: side.unmap_v1_bounded(&x2),
            pole_factored: true,
            trace: None,
        }))
    }

    /// Pole-factored [`RegularityForms`] for a sharp order-1 pole, where the tangents `Q(u, 1)`
    /// leaving the apex do not lie in one plane (a cone; #28775): `q` is `P - pole w`
    /// divided by `L = 1 - v` on the patch canonicalised to `v = 1`, `w` its weights there.
    ///
    /// With the homogeneous tangents `A_u = L B_u` (`B_u = Q_u w - Q w_u`) and
    /// `A_v = -Q w + L B_v`, the normal is `N' = L N~` with `N~ = w Q x Q_u + L R` (`R` as in
    /// [`Self::new_pole`]), and `N~ != 0` at the apex: `X' = L X~`. The second forms are
    /// `L' = A_uu . N' = L^2 l` with `l = w^2 Q_uu . (Q x Q_u) + L B_uu . R` (on a smooth cap the
    /// first term vanishes at `v = 1` too, and `L^3` divides `L'`; on a cone it does not),
    /// `M' = L^2 m` and `N'' = L n` as on a smooth cap, `E = L^2 e`, `F = L f`, `G = g`. So
    /// `H' = L^2 (L e n + g l - 2 L f m)` and `K' = L^3 (l n - L m^2)`, and
    /// `Q = X'^4 - d X' H' + d^2 w^2 K'` is `L^3` times
    ///
    /// `L X~^4 - d X~ (L e n + g l - 2 L f m) + d^2 w^2 (l n - L m^2)`,
    ///
    /// whose sign is `Q`'s inside the patch. At the apex it is `d l (d w^2 n - X~ g)`: the
    /// circles' curvature `l` against the side `d` is offset to, so an offset away from the
    /// axis is certified to the apex and one towards it folds there (its sheet runs past the
    /// axis).
    fn new_cone(
        q: &Bounded3,
        w: Option<&Bounded>,
        side: PoleSide,
        d: f64,
        b: &Binomials,
    ) -> Result<Option<Self>> {
        let l_fac = Bounded::exact(Bernstein2::one_minus_v());
        let qu = deriv_u3_bounded(q);
        let qv = deriv_v3_bounded(q);
        let quu = deriv_u3_bounded(&qu);
        let quv = deriv_v3_bounded(&qu);
        let qvv = deriv_v3_bounded(&qv);
        let q_x_qu = cross_bounded(q, &qu, b)?;
        let qu_x_qv = cross_bounded(&qu, &qv, b)?;
        // `Q_uu . (Q x Q_u)`, not zero at the apex of a cone
        let g = dot_bounded(&quu, &q_x_qu, b)?;
        let pvv_b = add3_bounded(
            &scale3_bounded(&qv, -2.0),
            &mul3_bounded(&qvv, &l_fac, b)?,
            b,
        )?;
        let (bu, av, n_tilde, w2, l_form, m_form, n_form) = if let Some(w) = w {
            let wu = w.deriv_u();
            let wv = w.deriv_v();
            let wuu = wu.deriv_u();
            let wuv = wu.deriv_v();
            let wvv = wv.deriv_v();
            let w2 = w.mul(w, b)?;
            let q_x_qv = cross_bounded(q, &qv, b)?;
            let bu = sub3_bounded(&mul3_bounded(&qu, w, b)?, &mul3_bounded(q, &wu, b)?, b)?;
            let bv = sub3_bounded(&mul3_bounded(&qv, w, b)?, &mul3_bounded(q, &wv, b)?, b)?;
            let av = add3_bounded(
                &scale3_bounded(&mul3_bounded(q, w, b)?, -1.0),
                &mul3_bounded(&bv, &l_fac, b)?,
                b,
            )?;
            let r = sub3_bounded(
                &add3_bounded(
                    &mul3_bounded(&qu_x_qv, w, b)?,
                    &mul3_bounded(&q_x_qu, &wv, b)?,
                    b,
                )?,
                &mul3_bounded(&q_x_qv, &wu, b)?,
                b,
            )?;
            let n_t = add3_bounded(
                &mul3_bounded(&q_x_qu, w, b)?,
                &mul3_bounded(&r, &l_fac, b)?,
                b,
            )?;
            let buu = sub3_bounded(&mul3_bounded(&quu, w, b)?, &mul3_bounded(q, &wuu, b)?, b)?;
            let l_f = w2
                .mul(&g, b)?
                .add(&l_fac.mul(&dot_bounded(&buu, &r, b)?, b)?, b)?;
            let buv = sub3_bounded(&mul3_bounded(&quv, w, b)?, &mul3_bounded(q, &wuv, b)?, b)?;
            let m_f = dot_bounded(&buv, &n_t, b)?.sub(&w.mul(&dot_bounded(&qu, &r, b)?, b)?, b)?;
            let bvv = sub3_bounded(
                &mul3_bounded(&pvv_b, w, b)?,
                &mul3_bounded(&mul3_bounded(q, &l_fac, b)?, &wvv, b)?,
                b,
            )?;
            let n_f = dot_bounded(&bvv, &n_t, b)?;
            (bu, av, n_t, w2, l_f, m_f, n_f)
        } else {
            let w2 = Bounded::exact(Bernstein2::constant(1.0));
            let av = add3_bounded(&scale3_bounded(q, -1.0), &mul3_bounded(&qv, &l_fac, b)?, b)?;
            let r = qu_x_qv;
            let n_t = add3_bounded(&q_x_qu, &mul3_bounded(&r, &l_fac, b)?, b)?;
            let l_f = g.add(&l_fac.mul(&dot_bounded(&quu, &r, b)?, b)?, b)?;
            let m_f = dot_bounded(&quv, &n_t, b)?.sub(&dot_bounded(&qu, &r, b)?, b)?;
            let n_f = dot_bounded(&pvv_b, &n_t, b)?;
            (qu.clone(), av, n_t, w2, l_f, m_f, n_f)
        };
        let d_canon = d * side.normal_sign();
        let x2 = dot_bounded(&n_tilde, &n_tilde, b)?;
        let e1 = dot_bounded(&bu, &bu, b)?;
        let f1 = dot_bounded(&bu, &av, b)?;
        let g1 = dot_bounded(&av, &av, b)?;
        let h = l_fac
            .mul(
                &e1.mul(&n_form, b)?
                    .add_scaled(&f1.mul(&m_form, b)?, -2.0, b)?,
                b,
            )?
            .add(&g1.mul(&l_form, b)?, b)?;
        let k = l_form
            .mul(&n_form, b)?
            .sub(&l_fac.mul(&m_form.mul(&m_form, b)?, b)?, b)?;
        let q0 = l_fac.mul(&x2.mul(&x2, b)?, b)?.add_scaled(
            &w2.mul(&k, b)?.scale(d_canon),
            d_canon,
            b,
        )?;
        let q1 = h.scale(d_canon);
        Ok(Some(Self {
            q0: side.unmap_v1_bounded(&q0),
            q1: side.unmap_v1_bounded(&q1),
            x2: side.unmap_v1_bounded(&x2),
            pole_factored: true,
            trace: Some(side.unmap_v1_bounded(&l_fac)),
        }))
    }

    /// Whether both principal factors `1 - d k1 > 0` and `1 - d k2 > 0` are certified on
    /// the whole patch: `Q = q0 - X q1 > 0` (by the coefficients' ranges or by the tangent
    /// bound, [`Self::tangent_certified`]) and `2 X^3 - q1 > 0` (`2 L X^3 - q1` at a sharp
    /// pole, [`Self::trace`]; ruling out the doubly
    /// inverted branch where both factors are negative and their product `Q` is positive
    /// again, [`Self::not_inverted`]). Each form's coefficients are widened by their
    /// rounding bound, and the comparisons by `gamma(8)` of the magnitudes compared. A form
    /// that is not finite certifies nothing.
    ///
    /// # Errors
    ///
    /// Those of the Bernstein products.
    fn certified(&self, b: &Binomials) -> Result<bool> {
        if !(self.q0.is_finite() && self.q1.is_finite() && self.x2.is_finite()) {
            return Ok(false);
        }
        let x2_min = self.x2.f.min_coefficient() - self.x2.err;
        if !positive(x2_min) {
            return Ok(false);
        }
        let x_max = (self.x2.f.max_coefficient() + self.x2.err).sqrt();
        let x_min = x2_min.sqrt();
        let q1_max = self.q1.f.max_coefficient() + self.q1.err;
        if !self.not_inverted(x2_min, x_min, q1_max) {
            return Ok(false);
        }
        // - X q1 >= - X_max q1_max where q1 may be positive, >= - X_min q1_max where not
        let worst = if q1_max > 0.0 {
            x_max * q1_max
        } else {
            x_min * q1_max
        };
        let q0_min = self.q0.f.min_coefficient() - self.q0.err;
        if q0_min - worst > gamma(8) * (q0_min.abs() + worst.abs()) + f64::MIN_POSITIVE {
            return Ok(true);
        }
        self.tangent_certified(b)
    }

    /// Whether `2 X^3 - q1 > 0` (equivalently `(1 - d k1) + (1 - d k2) > 0`) is certified
    /// over the patch or at its interior midpoint `(0.5, 0.5)`. Together with `Q > 0` and
    /// `X > 0` on the connected patch (so neither `1 - d k1` nor `1 - d k2` can cross
    /// zero), proving their sum positive at one interior point rules out the doubly
    /// inverted branch where both factors are negative. At a sharp pole the sum is
    /// `2 L X^3 - q1` ([`Self::trace`]).
    fn not_inverted(&self, x2_min: f64, x_min: f64, q1_max: f64) -> bool {
        if q1_max <= 0.0 {
            return true;
        }
        let l_min = self
            .trace
            .as_ref()
            .map_or(1.0, |l| (l.f.min_coefficient() - l.err).max(0.0));
        let range_lhs = 2.0 * x_min * x2_min * l_min;
        if range_lhs - q1_max > gamma(8) * (range_lhs + q1_max) + f64::MIN_POSITIVE {
            return true;
        }
        // `eval(0.5, 0.5)` runs `du + dv` de Casteljau halvings (the same rounding bound as
        // `Bounded::quarter`), plus the form's carried `err` and subnormal halving slack.
        let (x2_du, x2_dv) = self.x2.f.degrees();
        let (q1_du, q1_dv) = self.q1.f.degrees();
        let gx = gamma(x2_du + x2_dv + 4);
        let gq = gamma(q1_du + q1_dv + 4);
        if !(gx >= 0.0 && gx.is_finite() && gq >= 0.0 && gq.is_finite()) {
            return false;
        }
        #[allow(clippy::cast_precision_loss)]
        let x2_sub = (x2_du + x2_dv) as f64 * f64::MIN_POSITIVE;
        #[allow(clippy::cast_precision_loss)]
        let q1_sub = (q1_du + q1_dv) as f64 * f64::MIN_POSITIVE;
        let x2_err =
            (self.x2.err + gx * self.x2.f.max_abs_coefficient() + x2_sub) * (1.0 + gamma(4));
        let q1_err =
            (self.q1.err + gq * self.q1.f.max_abs_coefficient() + q1_sub) * (1.0 + gamma(4));
        if !(x2_err.is_finite() && q1_err.is_finite()) {
            return false;
        }
        let x2_mid = self.x2.f.eval(0.5, 0.5) - x2_err;
        if !positive(x2_mid) {
            return false;
        }
        let q1_mid = self.q1.f.eval(0.5, 0.5) + q1_err;
        if q1_mid <= 0.0 {
            return true;
        }
        let l_mid = match &self.trace {
            None => 1.0,
            Some(l) => {
                let (du, dv) = l.f.degrees();
                let gl = gamma(du + dv + 4);
                if !(gl >= 0.0 && gl.is_finite()) {
                    return false;
                }
                let err = (l.err + gl * l.f.max_abs_coefficient()) * (1.0 + gamma(4));
                let l_mid = l.f.eval(0.5, 0.5) - err;
                if !positive(l_mid) {
                    return false;
                }
                l_mid
            }
        };
        let lhs = 2.0 * x2_mid * x2_mid.sqrt() * l_mid;
        lhs - q1_mid > gamma(8) * (lhs + q1_mid) + f64::MIN_POSITIVE
    }

    /// `Q > 0` on the whole patch from one polynomial, where `q1 >= 0`. The square root is
    /// concave, so for any `c > 0` it lies under its tangent at `c^2`:
    /// `X <= (x2 + c^2) / (2c)`, and with `q1 >= 0`
    /// `Q = q0 - X q1 >= R = q0 - q1 (x2 + c^2) / (2c)`, a Bernstein polynomial whose
    /// least coefficient bounds it. The ranges above bound `q0` and `X q1` apart, at
    /// different points of the patch, so their gap closes only linearly as the patch
    /// shrinks; `R` is off `Q` by `q1 (X - c)^2 / (2c)`, which closes quadratically, and
    /// its coefficients approach its values quadratically too (Farouki & Rajan 1987). On a
    /// round inset to 86 % of its radius, `Q` is 0.14 of `q0`: the ranges needed about 790
    /// quarters per patch, `R` certifies the patch whole (#18557).
    ///
    /// Every `c > 0` makes `R` a lower bound; `c` only chooses where it is tight, at the
    /// value of `X` at the patch's middle. With `c^2` and `1 / (2c)` rounded, the tangent
    /// is above `X` within `gamma(2)` of itself, a slack of `gamma(2)` of
    /// `max|q1 (x2 + c^2)| / (2c)`. `R`'s least coefficient, less its rounding bound
    /// ([`Bounded`]: the forms', the products' and the sums') and that slack, must stay
    /// above 0 by `gamma(4)` of the magnitudes compared. `q1 >= 0` is proved the same way,
    /// its least coefficient above its rounding bound. A product past [`MAX_DEGREE`] is not
    /// formed, and a coefficient that is not finite certifies nothing: the patch is left to
    /// the ranges and to subdivision.
    ///
    /// `R` touches `Q` at the middle, where `c` is taken, so its least coefficient is at
    /// most `Q` there, up to rounding, and must clear at least `q0`'s rounding bound. A
    /// patch whose middle is not above that bound is left to the ranges without forming the
    /// products: on a face that collapses (`Q = 0`) or folds, every patch of the budget
    /// would otherwise form them.
    ///
    /// # Errors
    ///
    /// Those of the Bernstein products.
    fn tangent_certified(&self, b: &Binomials) -> Result<bool> {
        if self.q1.f.min_coefficient() - self.q1.err < 0.0 {
            return Ok(false);
        }
        if self.middle() <= self.q0.err {
            return Ok(false);
        }
        let ((pu, pv), (xu, xv)) = (self.q1.f.degrees(), self.x2.f.degrees());
        if pu + xu > MAX_DEGREE || pv + xv > MAX_DEGREE {
            return Ok(false);
        }
        let c = self.x2.f.eval(0.5, 0.5).sqrt();
        if !positive(c) || !c.is_finite() {
            return Ok(false);
        }
        let c2 = c * c;
        let scale = 0.5 / c;
        let up = self
            .x2
            .add_scaled(&Bounded::exact(Bernstein2::constant(1.0)), c2, b)?;
        let t = self.q1.mul(&up, b)?;
        let r = self.q0.add_scaled(&t, -scale, b)?;
        let finite = r.f.coefficients().iter().all(|x| x.is_finite()) && r.err.is_finite();
        if !finite {
            return Ok(false);
        }
        let slack = gamma(2) * scale * (t.f.max_abs_coefficient() + t.err);
        let least = r.f.min_coefficient();
        Ok(least - r.err - slack > gamma(4) * (least.abs() + r.err + slack) + f64::MIN_POSITIVE)
    }

    /// `min(Q, X (2 X^3 - q1))` at the middle of the patch: positive when both
    /// `1 - d k1 > 0` and `1 - d k2 > 0`, negative when either principal factor is negative
    /// (both singly and doubly inverted folds). At a sharp pole the sum is `2 L X^3 - q1`.
    fn middle(&self) -> f64 {
        let x2 = self.x2.f.eval(0.5, 0.5).max(0.0);
        let x = x2.sqrt();
        let q1 = self.q1.f.eval(0.5, 0.5);
        let q = self.q0.f.eval(0.5, 0.5) - x * q1;
        let l = self.trace.as_ref().map_or(1.0, |l| l.f.eval(0.5, 0.5));
        let sum = 2.0 * l * x2 * x2 - x * q1;
        q.min(sum)
    }

    fn quarters(&self) -> [Self; 4] {
        let r = |upper_u: bool, upper_v: bool| Self {
            q0: self.q0.quarter(upper_u, upper_v),
            q1: self.q1.quarter(upper_u, upper_v),
            x2: self.x2.quarter(upper_u, upper_v),
            pole_factored: self.pole_factored,
            trace: self.trace.as_ref().map(|l| l.quarter(upper_u, upper_v)),
        };
        [
            r(false, false),
            r(true, false),
            r(false, true),
            r(true, true),
        ]
    }

    fn halves_u(&self) -> [Self; 2] {
        let r = |upper: bool| Self {
            q0: self.q0.half_u(upper),
            q1: self.q1.half_u(upper),
            x2: self.x2.half_u(upper),
            pole_factored: self.pole_factored,
            trace: self.trace.as_ref().map(|l| l.half_u(upper)),
        };
        [r(false), r(true)]
    }

    fn halves_v(&self) -> [Self; 2] {
        let r = |upper: bool| Self {
            q0: self.q0.half_v(upper),
            q1: self.q1.half_v(upper),
            x2: self.x2.half_v(upper),
            pole_factored: self.pole_factored,
            trace: self.trace.as_ref().map(|l| l.half_v(upper)),
        };
        [r(false), r(true)]
    }

    /// The forms on `[s0, s1] x [t0, t1]` of their square ([`Bounded::restrict`]).
    fn restricted(&self, [s0, s1, t0, t1]: [f64; 4]) -> Self {
        Self {
            q0: self.q0.restrict(s0, s1, t0, t1),
            q1: self.q1.restrict(s0, s1, t0, t1),
            x2: self.x2.restrict(s0, s1, t0, t1),
            pole_factored: self.pole_factored,
            trace: self.trace.as_ref().map(|l| l.restrict(s0, s1, t0, t1)),
        }
    }

    /// Whether the carried rounding bounds of `x2`, `q0` or `q1` are large compared to this
    /// sub-patch's own coefficients (as happens near a small-radius tip when forms were built
    /// on a much wider parent patch).
    fn rounding_drowns_patch(&self) -> bool {
        let drowned = |b: &Bounded| {
            let hi = b.f.max_abs_coefficient();
            !(hi.is_finite() && b.err <= 0.0625 * hi)
        };
        drowned(&self.x2) || drowned(&self.q0) || drowned(&self.q1)
    }

    /// Largest relative rounding ratio `err / max_abs` across `x2`, `q0` and `q1` (ignoring
    /// identically-zero forms whose bound is also tiny).
    fn max_error_ratio(&self) -> f64 {
        let ratio = |b: &Bounded| {
            let hi = b.f.max_abs_coefficient();
            if positive(hi) && b.err.is_finite() {
                b.err / hi
            } else if b.err == 0.0 {
                0.0
            } else {
                f64::INFINITY
            }
        };
        ratio(&self.x2).max(ratio(&self.q0)).max(ratio(&self.q1))
    }

    /// Chooses whether to bisect along one axis instead of quartering when `x2` varies strongly
    /// along one parameter and barely along the other (such as a cone tapering along `v`), so
    /// subdivision narrows the steep direction without shrinking the tangent along the uniform
    /// direction into the net's rounding floor.
    fn preferred_split_axes(&self, can_u: bool, can_v: bool) -> (bool, bool) {
        if !(can_u && can_v) {
            return (true, true);
        }
        let x2_hi = self.x2.f.max_abs_coefficient();
        let x2_lo = self.x2.f.min_coefficient().max(0.0);
        if !(self.rounding_drowns_patch() || x2_hi > 16.0 * x2_lo) {
            return (true, true);
        }
        let (du, dv) = self.x2.f.degrees();
        let stride = dv + 1;
        let c = self.x2.f.coefficients();
        let mut var_u = 0.0_f64;
        let mut var_v = 0.0_f64;
        for i in 0..=du {
            for j in 0..=dv {
                let Some(&cur) = c.get(i * stride + j) else {
                    continue;
                };
                if i < du {
                    if let Some(&next) = c.get((i + 1) * stride + j) {
                        var_u = var_u.max((next - cur).abs());
                    }
                }
                if j < dv {
                    if let Some(&next) = c.get(i * stride + j + 1) {
                        var_v = var_v.max((next - cur).abs());
                    }
                }
            }
        }
        if var_v > 4.0 * var_u {
            (false, true)
        } else if var_u > 4.0 * var_v {
            (true, false)
        } else {
            (true, true)
        }
    }
}

/// The outcome of [`certify_regular`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Regularity {
    /// The offset is regular on the whole region (`1 - k1 d > 0` and `1 - k2 d > 0`).
    Regular,
    /// The offset folds: a point with `1 - k1 d < 0` or `1 - k2 d < 0` was proved; `largest` is
    /// the largest distance on that side that works (the smallest radius of curvature on
    /// the displaced side), finite, and less than `|d|`: the search for it also starts from
    /// the point where the fold is proved, whose radius on that side is less than `|d|`.
    Folds {
        /// The largest offset distance (magnitude) whose offset does not fold.
        largest: f64,
        /// The point of the surface where the radius `largest` was found (the offset folds
        /// there too, the radius being under the distance), `None` where its enclosure fails.
        at: Option<[f64; 3]>,
    },
    /// Not certified regular and no fold proved: the budget ran out (`Q` will not separate
    /// from zero, where the reduced normal vanishes or the offset collapses, or a fold
    /// point is not proved), or a fold was proved but the sizing found no curvature
    /// towards that side, so no distance is named.
    NotCertified,
}

/// One Bezier span of a surface over the part of a parameter box it holds: the span whole,
/// and where the box cuts it.
///
/// The span is kept whole, not restricted to the box: a box that reaches a hair past a
/// knot (a face's box padded by the reader) holds a sliver of the next span, and a net
/// restricted to it is as wide as a few ulps of its coordinates allow, so its second
/// derivatives are rounding, and the radius and the regularity read from them are noise.
/// The wall search samples the span on the box's part of it exactly (`sampled`), and the proof
/// restricts the span's forms to that part widened by a few ulps (`within`), with the
/// restriction's rounding counted ([`Bounded::restrict`]).
#[derive(Debug, Clone)]
struct Piece {
    /// The Bezier span whole.
    span: Patch,
    /// The part of the box in the span, `[u0, u1, v0, v1]` in the surface's domain.
    range: [f64; 4],
    /// `range` in the span's own parameters `[s0, s1, t0, t1]`, widened by a few ulps so
    /// that the rounding of the map and of the restriction's split points stays inside it:
    /// the proof's forms are restricted to it. `None` where the box holds the span whole.
    within: Option<[f64; 4]>,
    /// `range` in the span's own parameters as [`local`] maps it, not widened: where the wall
    /// search samples, which proves nothing and must not read a radius off the box. `None`
    /// where the box holds the span whole.
    sampled: Option<[f64; 4]>,
}

impl Piece {
    /// The span restricted to the box's part of it, as a net of its own ([`restrict3`]): for a
    /// reader of the control points over the box itself, the pole tests' strip ([`strip_of`]),
    /// which is half a span deep across its side. Not for a radius or a proof of regularity,
    /// which read the span whole (see [`Piece`]).
    fn restricted(&self) -> Patch {
        let [s0, s1, t0, t1] = self.sampled.unwrap_or([0.0, 1.0, 0.0, 1.0]);
        Patch {
            range: self.range,
            exact_bilinear_triangle: self.span.exact_bilinear_triangle,
            p: restrict3(&self.span.p, s0, s1, t0, t1),
            w: self.span.w.as_ref().map(|w| w.restrict(s0, s1, t0, t1)),
        }
    }

    /// How far past `range` (in the surface's parameters, u then v) the proof's forms may
    /// reach: their domain, `within`, and every part split off it end within `WITHIN_SLACK`
    /// plus the map's few ulps of the box's, in the span's parameters, so twice
    /// `WITHIN_SLACK` of the span's sides. Nothing where the forms are the span's own.
    fn slack(&self) -> [f64; 2] {
        let [a, b, c, e] = self.span.range;
        match self.within {
            Some(_) => [2.0 * WITHIN_SLACK * (b - a), 2.0 * WITHIN_SLACK * (e - c)],
            None => [0.0, 0.0],
        }
    }
}

/// `range` widened by `slack` (u then v), rounded outwards: the parameter box an entry of
/// [`certify_regular_counted`] is placed against the face with, so that it holds its forms'
/// domain ([`Piece::slack`]).
fn placed(range: [f64; 4], [su, sv]: [f64; 2]) -> [f64; 4] {
    if su == 0.0 && sv == 0.0 {
        return range;
    }
    let [u0, u1, v0, v1] = range;
    [
        next_down(u0 - su),
        next_up(u1 + su),
        next_down(v0 - sv),
        next_up(v1 + sv),
    ]
}

/// `c` on `[s0, s1] x [t0, t1]` of its square ([`Bounded::restrict`]).
fn restricted(c: &Bounded, [s0, s1, t0, t1]: [f64; 4]) -> Bounded {
    c.restrict(s0, s1, t0, t1)
}

/// How far [`Piece::within`] reaches past the box, in the span's parameters (`[0, 1]`): the
/// map's two roundings and the split points' of [`Bernstein2::restrict`] are each a few ulps
/// of one.
const WITHIN_SLACK: f64 = 16.0 * f64::EPSILON;

/// Whether the control points `points` are one point to rounding (`gamma(32)` of their size,
/// as [`detect_pole`] asks of a patch's side).
fn one_point(points: impl Iterator<Item = Result<CPoint>>, rational: bool) -> Result<bool> {
    let mut first: Option<Vec3> = None;
    for point in points {
        let (p, w) = coordinates(point?, rational)?;
        if !positive(w) {
            return Ok(false);
        }
        let pole = *first.get_or_insert(p * (1.0 / w));
        let near = [(p.x, pole.x), (p.y, pole.y), (p.z, pole.z)]
            .into_iter()
            .all(|(pc, cc)| {
                (-cc).mul_add(w, pc).abs()
                    <= gamma(32) * (pc.abs() + cc.abs() * w) + f64::MIN_POSITIVE
            });
        if !near {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `s` with a knot at the middle of each direction that is one span between two sides that each
/// collapse to a point (solidcraft#37281: an arc turned about its chord). A pole's forms divide
/// one collapsed side out of a patch ([`detect_pole`]), so a patch holding two was certified by
/// neither: its normal vanishes on both. The surface and its parametrisation are unchanged, and
/// each half holds one pole.
fn poles_apart(s: &Nurb) -> Result<Cow<'_, Nurb>> {
    let mut out = Cow::Borrowed(s);
    for dir in [Direction::U, Direction::V] {
        let along_u = dir == Direction::U;
        let (p, q) = out.degrees();
        let (degree, knots) = if along_u {
            (p, out.u_knots())
        } else {
            (q, out.v_knots())
        };
        if degree < 2 {
            continue;
        }
        let (breaks, _) = breakpoints(knots, degree)?;
        let [lo, hi] = *breaks.as_slice() else {
            continue;
        };
        let (last, across) = if along_u {
            (out.n(), out.m())
        } else {
            (out.m(), out.n())
        };
        let collapsed = |end: usize| {
            let side = (0..=across).map(|i| {
                if along_u {
                    out.cpt(end, i)
                } else {
                    out.cpt(i, end)
                }
            });
            one_point(side, out.is_rational())
        };
        if collapsed(0)? && collapsed(last)? {
            out = Cow::Owned(insert_knots(&out, &[0.5 * (lo + hi)], dir)?);
        }
    }
    Ok(out)
}

/// The spans of `s` over the parameter box `[u0, u1] x [v0, v1]` (clipped to the domain),
/// each with where the box cuts it ([`Piece`]).
fn patches_in(s: &Nurb, uv_box: Option<[f64; 4]>) -> Result<Vec<Piece>> {
    let (_, _, ps) = patches(s)?;
    let mut out = Vec::new();
    for patch in ps.into_iter().flatten() {
        let [a, b, c, e] = patch.range;
        let [u0, u1, v0, v1] = uv_box.unwrap_or(patch.range);
        let (lo_u, hi_u, lo_v, hi_v) = (a.max(u0), b.min(u1), c.max(v0), e.min(v1));
        if !positive(hi_u - lo_u) || !positive(hi_v - lo_v) {
            continue;
        }
        let whole = lo_u <= a && hi_u >= b && lo_v <= c && hi_v >= e;
        let sampled = (!whole).then(|| {
            let (s0, t0) = local(patch.range, lo_u, lo_v);
            let (s1, t1) = local(patch.range, hi_u, hi_v);
            [s0, s1, t0, t1]
        });
        let within = sampled.map(|[s0, s1, t0, t1]| {
            [
                (s0 - WITHIN_SLACK).max(0.0),
                (s1 + WITHIN_SLACK).min(1.0),
                (t0 - WITHIN_SLACK).max(0.0),
                (t1 + WITHIN_SLACK).min(1.0),
            ]
        });
        out.push(Piece {
            span: patch,
            range: [lo_u, hi_u, lo_v, hi_v],
            within,
            sampled,
        });
    }
    Ok(out)
}

/// Whether the offset of `s` by `d` (along its NURB normal) is regular over the
/// parameter box `uv_box` (`[u0, u1, v0, v1]`; `None`: the whole domain).
///
/// # Errors
///
/// Those of the Bezier decomposition; `InvalidInput` for a weight that is not
/// positive or a 2D net.
pub fn certify_regular(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    uv_box: Option<[f64; 4]>,
) -> Result<Regularity> {
    certify_regular_knowing(k, s, d, uv_box, None)
}

/// [`certify_regular`], given what [`least_wall`] found for the same `s`, `d` and
/// `uv_box` (`None`: not looked for). A fold names that radius instead of searching for it
/// again, so a caller that has run [`proved_singular`] on the face does not pay for the
/// search twice.
///
/// # Errors
///
/// Those of [`certify_regular`].
pub fn certify_regular_knowing(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    uv_box: Option<[f64; 4]>,
    least: Option<LeastWall>,
) -> Result<Regularity> {
    certify_regular_on(k, s, d, uv_box, &WholeBox, least)
}

/// Where a face lies in its surface's parameters, for [`certify_regular_on`]: a trimmed face
/// is only part of its parameter box, and its offset is only that part's.
pub trait FaceRegion {
    /// Where the parameter box `[u0, u1, v0, v1]` lies against the face: [`Place::Outside`]
    /// and [`Place::Inside`] only where proved, [`Place::Unknown`] otherwise. `reach` bounds
    /// the surface over the box ([`Reach::NONE`] unless [`FaceRegion::needs_reach`]).
    fn place(&self, range: [f64; 4], reach: &Reach) -> Place;
    /// Whether [`FaceRegion::place`] reads its `reach`.
    fn needs_reach(&self) -> bool {
        true
    }
    /// Whether the parameter point `(u, v)` is proved on the face (inside it or on its
    /// boundary); `false` where that is not proved.
    fn contains(&self, u: f64, v: f64) -> bool;
}

/// Where a parameter box lies against a face ([`FaceRegion::place`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// No point of the box is on the face.
    Outside,
    /// Every point of the box is on the face.
    Inside,
    /// Neither is proved: the box may cross the face's boundary.
    Unknown,
}

/// The whole parameter box is the face ([`certify_regular`]).
struct WholeBox;

impl FaceRegion for WholeBox {
    fn place(&self, _: [f64; 4], _: &Reach) -> Place {
        Place::Inside
    }
    fn needs_reach(&self) -> bool {
        false
    }
    fn contains(&self, _: f64, _: f64) -> bool {
        true
    }
}

/// A patch waiting in [`certify_regular_on`]: `Q` at its middle, its forms, local net (for
/// rebuilding forms when carried rounding drowns a sub-patch), geometry, parameter box,
/// whether it lies on the face whole, its forms' larger parameter side, the narrow patch it is
/// a half of (its count of splits in [`certify_regular_counted`]), if any, and how far its
/// forms may reach past its box ([`Piece::slack`]).
type RegularityEntry = (
    f64,
    RegularityForms,
    Option<LocalNet>,
    Option<Geometry>,
    [f64; 4],
    bool,
    f64,
    Option<usize>,
    [f64; 2],
);

/// `patches` in runs of [`REGULARITY_RUN`], in order (the last one shorter), each an item of
/// [`each_beside`].
///
/// # Errors
///
/// `InvalidInput` where a run is not a part of `patches` (never).
fn runs_of<T>(patches: &[T]) -> Result<Vec<&[T]>> {
    let mut runs = Vec::new();
    let mut first = 0;
    while first < patches.len() {
        let last = first.saturating_add(REGULARITY_RUN).min(patches.len());
        runs.push(
            patches
                .get(first..last)
                .ok_or_else(|| invalid("a run of patches"))?,
        );
        first = last;
    }
    Ok(runs)
}

/// A patch of the surface's own as [`certify_regular_counted`] first takes it: its forms, its
/// local net, its geometry, and whether its forms certify it.
type PreparedPatch = (
    RegularityForms,
    Option<LocalNet>,
    Option<Geometry>,
    Result<bool>,
);

/// How many of the surface's own patches [`certify_regular_counted`] prepares as one item.
const REGULARITY_RUN: usize = 64;

/// How many splits one narrow patch of [`certify_regular_on`] is given: a box as narrow as the
/// parameters go in one direction (#3447), and all the quarters split from it. Such a box's
/// middle rounds to an end there, so its range is kept whole in that direction, while its forms
/// are still quartered in their own parameters: they are true quarters of the patch in both
/// directions, so a narrow patch that is regular still proves regular, whichever direction its
/// forms vary along. Next to a point where the normal vanishes none of them certifies, and the
/// splits would go on until the budget is spent; past this many, a quarter of that patch is left
/// uncertified. The count is kept per narrow patch, shared by all its quarters (each split makes
/// four, so a count per chain of splits would let the work grow as four to the power of the
/// cap): each patch searches at most four times this many quarters, and a face with many narrow
/// patches gives each the same room, the proof's patch budget capping the whole.
const MAX_COLLAPSED_SPLITS: usize = 32;

/// How many steps of the parameters across, in each direction, a box of [`certify_regular_on`]
/// is at most to count as a few ([`within_few_steps`]).
const FEW_STEPS: f64 = 16.0;

/// How many boxes a few steps of the parameters across ([`within_few_steps`])
/// [`certify_regular_on`] searches, once a box has been left uncertified, before it gives up as
/// on a spent budget: the room [`MAX_COLLAPSED_SPLITS`] gives one narrow patch.
const MAX_FEW_STEP_BOXES: usize = 4 * MAX_COLLAPSED_SPLITS;

/// Whether the parameter box `[u0, u1, v0, v1]` is at most [`FEW_STEPS`] steps of the
/// parameters (units in the last place at its larger end) across in both directions.
fn within_few_steps([u0, u1, v0, v1]: [f64; 4]) -> bool {
    let few = |a: f64, b: f64| {
        let step = f64::EPSILON * a.abs().max(b.abs()).max(f64::MIN_POSITIVE);
        b - a <= FEW_STEPS * step
    };
    few(u0, u1) && few(v0, v1)
}

/// [`certify_regular_knowing`] over the part of the parameter box `uv_box` that `face`
/// covers: the patches proved off the face are left out, a fold counts only at a point
/// proved on the face, and the largest wall is the smallest radius of curvature on the face
/// (#20961: a fill's height field runs past its trimmed loop, where nothing holds its
/// curvature, so a fold there says nothing of the face's offset). `least`, when given, is
/// that radius over the face, found before. A patch the region cannot place is kept, so an
/// unknown region only makes the test as strict as over the whole box.
///
/// # Errors
///
/// Those of [`certify_regular`].
pub fn certify_regular_on(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    uv_box: Option<[f64; 4]>,
    face: &dyn FaceRegion,
    least: Option<LeastWall>,
) -> Result<Regularity> {
    certify_regular_counted(k, s, d, uv_box, face, least, &mut 0)
}

/// [`certify_regular_on`] (over the whole box where `face` is `None`) with its whole budget
/// spent before it gives up: it goes on past a point where the normal vanishes (#3767), so it
/// names a fold elsewhere on the face that [`certify_regular_on`] leaves unnamed there. Seconds,
/// not milliseconds, on such a face: for a caller whose answer turns on whether the face folds
/// (solidcraft#36479).
///
/// # Errors
///
/// Those of [`certify_regular`].
pub fn certify_regular_in_full(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    uv_box: Option<[f64; 4]>,
    face: Option<&dyn FaceRegion>,
) -> Result<Regularity> {
    let face = face.unwrap_or(&WholeBox);
    certify_regular_giving_up(k, s, d, uv_box, face, None, &mut 0, usize::MAX)
}

/// [`certify_regular_on`], adding to `examined` each box it searches: the tests bound with it
/// the work spent next to a point the parameters cannot split.
fn certify_regular_counted(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    uv_box: Option<[f64; 4]>,
    face: &dyn FaceRegion,
    least: Option<LeastWall>,
    examined: &mut usize,
) -> Result<Regularity> {
    certify_regular_giving_up(k, s, d, uv_box, face, least, examined, MAX_FEW_STEP_BOXES)
}

/// [`certify_regular_counted`], giving up after `few_step_boxes` boxes a few steps of the
/// parameters across once a box is left uncertified.
#[allow(
    clippy::too_many_arguments,
    reason = "certify_regular_on's six, the count and the cap"
)]
fn certify_regular_giving_up(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    uv_box: Option<[f64; 4]>,
    face: &dyn FaceRegion,
    least: Option<LeastWall>,
    examined: &mut usize,
    few_step_boxes: usize,
) -> Result<Regularity> {
    let apart = poles_apart(s)?;
    let s = apart.as_ref();
    let b = Binomials::new();
    let keep = face.needs_reach();
    let mut region = Vec::new();
    // each patch with whether it lies on the face whole, and its first box's larger side
    let reach = |forms: &RegularityForms, g: &Option<Geometry>, scale: f64| {
        g.as_ref().map_or(Reach::NONE, |g| {
            let mut r = g.reach(&forms.x2, scale);
            if forms.pole_factored {
                r.stretch = 0.0;
            }
            r
        })
    };
    // each entry with, for a patch of the surface's own, whether its forms certify it, worked
    // out with the forms (`None` for a part split off one, judged when it is taken)
    let mut stack: Vec<(RegularityEntry, Option<Result<bool>>)> = Vec::new();
    let pieces = patches_in(s, uv_box)?;
    // each piece's forms, its local net, its geometry and whether its forms certify it, a run
    // of pieces per item (on threads beside each other: a big net has hundreds of thousands)
    let runs = runs_of(&pieces)?;
    let prepared = each_beside(k, runs.len(), |wk, run| -> Result<Vec<PreparedPatch>> {
        let mine = runs.get(run).ok_or_else(|| invalid("a run of patches"))?;
        mine.iter()
            .map(|piece| {
                wk.check_cancelled(OP)?;
                let span = &piece.span;
                let mut forms = RegularityForms::new(span, d, &b)?;
                let mut local_net = if forms.pole_factored {
                    None
                } else {
                    Some(own_frame(span)?)
                };
                let mut geometry = if keep {
                    Some(Geometry::of(span, &b)?)
                } else {
                    None
                };
                // the span's forms restricted to the box: their derivatives stay in the span's
                // parameters, so the reach is scaled by the span's side
                if let Some(within) = piece.within {
                    forms = forms.restricted(within);
                    local_net = local_net.map(|(p, w)| {
                        (
                            p.each_ref().map(|c| restricted(c, within)),
                            w.map(|w| restricted(&w, within)),
                        )
                    });
                    geometry = geometry.map(|g| g.restricted(within));
                }
                let certified = forms.certified(&b);
                Ok((forms, local_net, geometry, certified))
            })
            .collect()
    })?;
    for (piece, (forms, local_net, geometry, certified)) in
        pieces.into_iter().zip(prepared.into_iter().flatten())
    {
        let [u0, u1, v0, v1] = piece.span.range;
        let scale = (u1 - u0).max(v1 - v0);
        // Placed with the box widened to hold the forms' domain: the forms are restricted to
        // `within`, a few ulps wider than the box, and each split halves the forms' domain and
        // the box apart, so a part's box and its forms' domain differ at an end by up to that
        // margin ([`Piece::slack`]). A part is dropped only where its widened box, and so its
        // forms' domain, holds no point of the face; the forms' domains tile `within`, so every
        // point of the face in the box lies in the domain of forms that are kept and proved.
        let slack = piece.slack();
        let inside = match face.place(placed(piece.range, slack), &reach(&forms, &geometry, scale))
        {
            Place::Outside => continue,
            Place::Inside => true,
            Place::Unknown => false,
        };
        stack.push((
            (
                forms.middle(),
                forms,
                local_net,
                geometry,
                piece.range,
                inside,
                scale,
                None,
                slack,
            ),
            Some(certified),
        ));
        region.push((piece, inside));
    }
    // the search's budget: each of the surface's patches whole, and the splits past them
    let budget = (*examined)
        .saturating_add(stack.len())
        .saturating_add(MAX_REGULARITY_PATCHES);
    // the face's net, for the fold witness (none: no fold is proved)
    let net = witness_net(s).ok();
    // the point of the face where a fold is proved
    let mut fold: Option<[f64; 2]> = None;
    // a patch left uncertified: its box is as small as the parameters go in both directions, or
    // in one once its narrow patch has made MAX_COLLAPSED_SPLITS splits
    let mut unsplittable = false;
    // each narrow patch's count of splits, its halves naming it by index
    let mut narrow_splits: Vec<usize> = Vec::new();
    // the boxes a few steps of the parameters across searched since a box was left uncertified
    let mut few_steps_searched = 0usize;
    while let Some((
        (middle, forms, local_net, geometry, range, inside, scale, patch, slack),
        certified,
    )) = stack.pop()
    {
        k.check_cancelled(OP)?;
        *examined += 1;
        let certified = match certified {
            Some(certified) => certified?,
            None => forms.certified(&b)?,
        };
        if certified {
            continue;
        }
        let [u0, u1, v0, v1] = range;
        let (um, vm) = (0.5 * (u0 + u1), 0.5 * (v0 + v1));
        if middle < 0.0
            && net.as_ref().is_some_and(|n| proved_fold(n, d, um, vm))
            && (inside || face.contains(um, vm))
        {
            // a point of the face where the offset folds, proved
            fold = Some([um, vm]);
            break;
        }
        if *examined > budget {
            // the budget spent: not certified, and no fold proved
            return Ok(Regularity::NotCertified);
        }
        // #3767: once a box has been left uncertified the face is not proved regular, whatever the
        // rest of the search finds, and only a fold could still be named. Next to a point where
        // the normal vanishes, every box for thousands of steps of the parameters about it is too
        // small for its forms to part the normal's length from zero, and none proves a fold: split
        // down to single steps they spent the whole budget, 2-7 s a proof. Once a narrow patch's
        // worth of boxes a few steps across (`few_step_boxes`) has been searched with
        // nothing found, the search is making no progress, and its answer is the one a spent
        // budget gives.
        if unsplittable && within_few_steps(range) {
            few_steps_searched += 1;
            if few_steps_searched > few_step_boxes {
                return Ok(Regularity::NotCertified);
            }
        }
        let (split_u, split_v) = (u0 < um && um < u1, v0 < vm && vm < v1);
        // A box the parameters cannot split in one direction or in both is narrow: its forms
        // are still quartered, under its narrow patch's cap (#3447: where a round runs out its
        // net has no normal, and 59,868 copies of that one patch spent the budget, 12 s a proof).
        let narrow = !(split_u && split_v);
        // the narrow patch this box is a half of, or a new one where it first became narrow
        let patch = if narrow {
            let at = patch.unwrap_or_else(|| {
                narrow_splits.push(0);
                narrow_splits.len() - 1
            });
            match narrow_splits.get_mut(at) {
                Some(n) if *n < MAX_COLLAPSED_SPLITS => *n += 1,
                _ => {
                    unsplittable = true;
                    continue;
                }
            }
            Some(at)
        } else {
            None
        };
        let (do_u, do_v) = forms.preferred_split_axes(split_u, split_v);
        // Quartered (or bisected along the steeper axis when `x2` varies strongly one way) in
        // the forms' own parameters, also where the box is narrow: its forms halve there as
        // anywhere, so a patch whose forms vary along its narrow direction is still refined
        // (#3447 review). The range is halved only where the parameters split it, and kept
        // whole in the narrow direction, so the trim checks stay conservative.
        let (u_low, u_high) = if split_u {
            ((u0, um), (um, u1))
        } else {
            ((u0, u1), (u0, u1))
        };
        let (v_low, v_high) = if split_v {
            ((v0, vm), (vm, v1))
        } else {
            ((v0, v1), (v0, v1))
        };
        let ranges: Vec<[f64; 4]> = match (do_u, do_v) {
            (true, true) => vec![
                [u_low.0, u_low.1, v_low.0, v_low.1],
                [u_high.0, u_high.1, v_low.0, v_low.1],
                [u_low.0, u_low.1, v_high.0, v_high.1],
                [u_high.0, u_high.1, v_high.0, v_high.1],
            ],
            (true, false) => vec![[u_low.0, u_low.1, v0, v1], [u_high.0, u_high.1, v0, v1]],
            (false, true) => vec![[u0, u1, v_low.0, v_low.1], [u0, u1, v_high.0, v_high.1]],
            (false, false) => Vec::new(),
        };
        let child_forms: Vec<RegularityForms> = match (do_u, do_v) {
            (true, true) => forms.quarters().into_iter().collect(),
            (true, false) => forms.halves_u().into_iter().collect(),
            (false, true) => forms.halves_v().into_iter().collect(),
            (false, false) => Vec::new(),
        };
        let child_geoms: Vec<Option<Geometry>> = match (&geometry, do_u, do_v) {
            (Some(g), true, true) => g.quarters().into_iter().map(Some).collect(),
            (Some(g), true, false) => g.halves_u().into_iter().map(Some).collect(),
            (Some(g), false, true) => g.halves_v().into_iter().map(Some).collect(),
            (None, _, _) => vec![None; ranges.len()],
            (_, false, false) => Vec::new(),
        };
        let child_nets: Vec<Option<LocalNet>> = match &local_net {
            Some(ln) => match split_local_net(ln, do_u, do_v) {
                Ok(nets) => nets.into_iter().map(Some).collect(),
                Err(_) => vec![None; ranges.len()],
            },
            None => vec![None; ranges.len()],
        };
        let mut quarters: Vec<RegularityEntry> = Vec::new();
        for (((mut q, ln), mut g), r) in child_forms
            .into_iter()
            .zip(child_nets)
            .zip(child_geoms)
            .zip(ranges)
        {
            let mut child_scale = scale;
            if !q.pole_factored && q.rounding_drowns_patch() {
                if let Some((ref p_loc, ref w_loc)) = ln {
                    if let Ok(rebuilt) = RegularityForms::from_bounded(p_loc, w_loc.as_ref(), d, &b)
                    {
                        if rebuilt.q0.is_finite()
                            && rebuilt.q1.is_finite()
                            && rebuilt.x2.is_finite()
                            && rebuilt.max_error_ratio() < q.max_error_ratio()
                        {
                            let rebuilt_geom = match &g {
                                Some(geom) => geom
                                    .with_rebuilt_frob(p_loc, w_loc.as_ref(), &b)
                                    .ok()
                                    .map(Some),
                                None => Some(None),
                            };
                            if let Some(new_g) = rebuilt_geom {
                                q = rebuilt;
                                g = new_g;
                                child_scale = (r[1] - r[0]).max(r[3] - r[2]);
                            }
                        }
                    }
                }
            }
            let place = if inside {
                Place::Inside
            } else {
                face.place(placed(r, slack), &reach(&q, &g, child_scale))
            };
            if place != Place::Outside {
                quarters.push((
                    q.middle(),
                    q,
                    ln,
                    g,
                    r,
                    place == Place::Inside,
                    child_scale,
                    patch,
                    slack,
                ));
            }
        }
        // the least middle first: a fold is found before the budget runs out along Q = 0
        quarters.sort_by(|a, b| b.0.total_cmp(&a.0));
        stack.extend(quarters.into_iter().map(|q| (q, None)));
    }
    let Some(fold) = fold else {
        return Ok(if unsplittable {
            Regularity::NotCertified
        } else {
            Regularity::Regular
        });
    };
    let found = match least {
        Some(least) => least,
        None => largest_wall_on(&region, d.signum(), face, fold)?,
    };
    // The least radius found by sampling may lie far from the fold and be no less than the
    // distance, which cannot be the largest wall: a radius that drops to nothing between
    // the samples (where two control points meet the surface comes to a crease, and the
    // sample on it has no normal) is not seen. The fold's own point has a radius below the
    // distance on that side, so the search from there names one that is.
    // The point named is the one whose radius is named (#33871): the fold's own point can curve
    // far less tightly than the wall it names, and a user looking there cannot find the bend.
    let named = if found.radius < d.abs() {
        found
    } else {
        let from_fold = wall_from(&region, d.signum(), face, fold);
        if from_fold.radius < found.radius {
            from_fold
        } else {
            found
        }
    };
    let largest = named.radius;
    let [u, v] = named.at;
    let at = net.as_ref().and_then(|n| surface_point(n, u, v));
    Ok(if largest.is_finite() {
        Regularity::Folds { largest, at }
    } else {
        Regularity::NotCertified
    })
}

/// The fold of the offset of `s` by `d` that `least`, what a search for the least radius found
/// ([`least_wall_at`] for the same `d`), already shows: the radius is under the distance at a point
/// of `face` (`None`: the box searched is the face), and the offset is proved to fold
/// ([`proved_fold`]) there, past one of its two radii or both.
/// It names the radius and point [`certify_regular_on`] looks for once its own search has proved a
/// fold, without that search. `None` says nothing: the face may still fold.
#[must_use]
pub fn fold_at_least_wall(
    s: &Nurb,
    d: f64,
    face: Option<&dyn FaceRegion>,
    least: LeastWall,
) -> Option<Regularity> {
    let [u, v] = least.at;
    if !(least.radius < d.abs() && face.is_none_or(|face| face.contains(u, v))) {
        return None;
    }
    let net = witness_net(s).ok()?;
    if !proved_fold(&net, d, u, v) {
        return None;
    }
    Some(Regularity::Folds {
        largest: least.radius,
        at: surface_point(&net, u, v),
    })
}

/// The point of the face `net` at `(u, v)`: the middle of its enclosure, `None` where that
/// fails or is not finite.
fn surface_point(net: &Nurbs, u: f64, v: f64) -> Option<[f64; 3]> {
    let p = nurbs_partials_over_box(net, u, u, v, v, 0, 0)
        .ok()?
        .at(0, 0);
    let at = [p.x.mid(), p.y.mid(), p.z.mid()];
    at.iter().all(|c| c.is_finite()).then_some(at)
}

/// What [`proved_singular`] found: a point of the region where the offset is no regular
/// surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Singular {
    /// The radius of curvature on the displaced side there, a radius the surface attains.
    pub radius: f64,
    /// Whether the offset collapses there (the radius is the distance, within the
    /// resolution) rather than folds (the distance is the larger by more).
    pub collapses: bool,
}

/// The face's net in the form its interval partials take ([`nurbs_partials_over_box`]):
/// degrees, full knot vectors and homogeneous control points `(x w, y w, z w, w)`, u-major.
pub fn witness_net(s: &Nurb) -> Result<Nurbs> {
    let (p, q) = s.degrees();
    let (n, m) = (s.n(), s.m());
    let u = s.u_knots().to_vec();
    let v = s.v_knots().to_vec();
    let (nu, nv) = (n + 1, m + 1);
    if u.len() != nu + p + 1 || v.len() != nv + q + 1 {
        return Err(invalid("a net whose knots do not match it"));
    }
    let rational = s.is_rational();
    let mut pw = Vec::new();
    for i in 0..=n {
        for j in 0..=m {
            let (h, w) = coordinates(s.cpt(i, j)?, rational)?;
            if !positive(w) {
                return Err(invalid("a weight that is not positive"));
            }
            pw.extend_from_slice(&[h.x, h.y, h.z, w]);
        }
    }
    Ok(Nurbs {
        p,
        q,
        nu,
        nv,
        u,
        v,
        pw,
    })
}

fn ivl_dot(a: V3<Ivl>, b: V3<Ivl>) -> Ivl {
    a.x * b.x + a.y * b.y + a.z * b.z
}

fn ivl_cross(a: V3<Ivl>, b: V3<Ivl>) -> V3<Ivl> {
    V3 {
        x: a.y * b.z - a.z * b.y,
        y: a.z * b.x - a.x * b.z,
        z: a.x * b.y - a.y * b.x,
    }
}

/// Whether the offset of the face `net` by `d` is proved to fold at `(u, v)`: its point and
/// partials there enclosed from the net, `|N|^2` proved positive, and either
/// `det(I - d W) |N|^4 = |N|^4 - d |N| H + d^2 K` or
/// `tr(I - d W) |N|^3 = 2 |N|^3 - d H` proved negative (the second catches the doubly
/// inverted case where both `1 - d k1 < 0` and `1 - d k2 < 0` make `det(I - d W) > 0`).
/// An enclosure that fails proves nothing.
fn proved_fold(net: &Nurbs, d: f64, u: f64, v: f64) -> bool {
    let Ok(p) = nurbs_partials_over_box(net, u, u, v, v, 2, 0) else {
        return false;
    };
    let (su, sv) = (p.at(1, 0), p.at(0, 1));
    let n = ivl_cross(su, sv);
    let x2 = ivl_dot(n, n);
    if !x2.is_positive() {
        return false;
    }
    let (e, f, g) = (ivl_dot(su, su), ivl_dot(su, sv), ivl_dot(sv, sv));
    let l = ivl_dot(p.at(2, 0), n);
    let m = ivl_dot(p.at(1, 1), n);
    let nn = ivl_dot(p.at(0, 2), n);
    let h = e * nn + g * l - Ivl::from(2.0) * f * m;
    let k = l * nn - m * m;
    let di = Ivl::from(d);
    let x = x2.sqrt();
    let q = x2 * x2 - di * x * h + di * di * k;
    let sum = Ivl::from(2.0) * x2 * x - di * h;
    q.hi < 0.0 || sum.hi < 0.0
}

/// The normal numerator `S_u x S_v` of `s` at `(u, v)` on the spans `sides` picks, where it is
/// proved not to vanish, or `None` where that fails (#28776): the partials enclosed from the
/// net about `about` (a point near the surface there, so the rounding follows the net's size
/// about it, not its distance from the origin), their cross product enclosed, and zero outside
/// that box. The surface is then regular there, its normal `S_u x S_v / |S_u x S_v|` however
/// short the numerator, and the box's middle is returned. A numerator whose box holds zero (a
/// pole, or one below the rounding) proves nothing.
///
/// At an interior knot the partials are the side's alone ([`Side::Left`] the span starting
/// there, [`Side::Right`] the one ending there), as the evaluation that asks for this normal
/// reads them: a hull over both spans would be no side's normal where the two differ.
///
/// The middle is returned only where its direction is proved good enough for the offset by `d`
/// (the caller displaces its point by `d` along the unit vector, to within `tol`): the true
/// numerator lies within `rho` (the box's half-diagonal, the rounding of its middle included)
/// of the middle, of length `m`, so the two unit vectors differ by at most `2 rho / m` and the
/// displaced point by at most `2 |d| rho / m`. That is tested as `2 |d| rho <= tol m` (and
/// `rho < m`), each side widened by `8 eps` so that the rounding of `rho`, `m` and the
/// products cannot let a failing bound pass. Nearly parallel tangents, whose cross product's
/// enclosure is as wide as the product itself, fail it: `None`, as for a numerator that may
/// vanish. A box wider than its middle is long (`rho >= m`) proves nothing either, `d` or not.
///
/// With the normal, the partials of `s` there to the total order `order`, read from the same
/// enclosures (their middles: `m[i][j]` the derivative `i` times in u and `j` times in v,
/// `i + j <= order`; `m[0][0]` is the point less `about`). Where the numerator is short beside
/// the coordinates, the partials an evaluation sums from the net about the origin carry the
/// coordinates' rounding, as large as the numerator's derivatives beside a steep pole; these
/// carry the net's size about the point. `None` also where the enclosure does not hold `order`
/// (past the highest order a partials table holds).
#[allow(clippy::too_many_arguments)]
pub(crate) fn proved_normal(
    s: &Nurb,
    u: f64,
    v: f64,
    [u_side, v_side]: [Side; 2],
    about: Vec3,
    d: f64,
    tol: f64,
    order: usize,
) -> Option<(Vec3, Vec<Vec<Vec3>>)> {
    let net = witness_net(s).ok()?;
    // the span on `side` of `x`: `knot_cuts` gives a point on an inner knot twice, the span
    // ending there first
    let span = |knots: &[f64], deg: usize, n: usize, x: f64, side: Side| {
        let cuts = knot_cuts(knots, deg, n, x, x, 0).ok()?;
        let picked = match side {
            Side::Right => cuts.first(),
            Side::Left => cuts.last(),
        };
        picked.map(|&(_, _, k)| k)
    };
    let ku = span(&net.u, net.p, net.nu, u, u_side)?;
    let kv = span(&net.v, net.q, net.nv, v, v_side)?;
    // (#28777 review) each control point moved by `about` before the basis products are summed:
    // moved after, the sums' rounding is the coordinates', and a boundary of `2^-48` beside
    // coordinates of 1 proves nothing
    let about = Shift::ControlAbout([about.x, about.y, about.z]);
    let p = partials_over_piece(&net, ku, kv, u, u, v, v, order.max(1), None, about).ok()?;
    let n = ivl_cross(p.at(1, 0), p.at(0, 1));
    if !(n.x.mig() > 0.0 || n.y.mig() > 0.0 || n.z.mig() > 0.0) {
        return None;
    }
    let mid = Vec3::new(n.x.mid(), n.y.mid(), n.z.mid());
    let len = mid.length();
    if !(len > 0.0 && len.is_finite()) {
        return None;
    }
    // each component's half-width, and the rounding of its middle `0.5 (lo + hi)`
    let half = |i: Ivl, m: f64| 0.5 * (i.hi - i.lo) + f64::EPSILON * m.abs();
    let r = Vec3::new(half(n.x, mid.x), half(n.y, mid.y), half(n.z, mid.z));
    let rho = r.length();
    let slack = 8.0 * f64::EPSILON;
    let bounded = 2.0 * d.abs() * rho * (1.0 + slack) <= tol * len * (1.0 - slack) && rho < len;
    if !(bounded && rho.is_finite()) {
        return None;
    }
    let partials = (0..=order)
        .map(|i| {
            (0..=order - i)
                .map(|j| {
                    let e = p.at(i, j);
                    Vec3::new(e.x.mid(), e.y.mid(), e.z.mid())
                })
                .collect()
        })
        .collect();
    Some((mid, partials))
}

/// A proof that the offset of `s` by `d` (along its NURB normal) over the parameter box
/// `uv_box` is no regular surface, or `None` where none was found. Where the surface attains
/// a radius of curvature `r` on the displaced side, the offset's radius there is `r - |d|`:
/// at most `resolution` (the smallest length the model tells apart), the offset collapses
/// there onto a line or point (a round inset by its radius); below `-resolution`, it folds
/// over itself. The radius is the least found by sampling each patch on a 9 x 9 grid and a
/// pattern search about the least sample, at a point of the surface (one where the normal
/// vanishes is passed over), so it is attained; its rounding, a few ulps of `r`, is far
/// below any resolution. Unlike [`certify_regular`], it refuses nothing it has not seen.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a distance or resolution that is not finite or a
/// negative resolution; those of the Bezier decomposition.
pub fn proved_singular(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    uv_box: Option<[f64; 4]>,
    resolution: f64,
) -> Result<Option<Singular>> {
    check_reach(d, resolution)?;
    let Some(radius) = least_wall(k, s, d, uv_box)? else {
        return Ok(None);
    };
    Ok(singular_at(radius, d, resolution))
}

/// [`proved_singular`]'s refusal of its inputs: a distance or resolution that is not
/// finite, or a negative resolution.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for those.
pub fn check_reach(d: f64, resolution: f64) -> Result<()> {
    if !d.is_finite() || !resolution.is_finite() || resolution < 0.0 {
        return Err(invalid("a distance or resolution that is not finite"));
    }
    Ok(())
}

/// The least radius of curvature [`proved_singular`] samples on the side of `s` that `d`
/// displaces it to, over `uv_box`: the radius it and [`certify_regular_knowing`] name.
/// `None` for an empty region or a distance of zero, where neither looks for one.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a distance that is not finite; those of the Bezier
/// decomposition.
pub fn least_wall(k: &Kernel, s: &Nurb, d: f64, uv_box: Option<[f64; 4]>) -> Result<Option<f64>> {
    Ok(least_wall_at(k, s, d, uv_box)?.map(|least| least.radius))
}

/// A least radius of curvature on one side of a surface and the parameter point where the
/// search found it ([`least_wall_at`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LeastWall {
    /// The radius on that side; infinite where no point bends that way.
    pub radius: f64,
    /// The surface's parameters `[u, v]` where it was found.
    pub at: [f64; 2],
}

/// [`least_wall`] with the parameter point where the radius was found, the point a fold
/// refusal naming that radius names ([`certify_regular_knowing`]).
///
/// # Errors
///
/// Those of [`least_wall`].
pub fn least_wall_at(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    uv_box: Option<[f64; 4]>,
) -> Result<Option<LeastWall>> {
    if !d.is_finite() {
        return Err(invalid("a distance or resolution that is not finite"));
    }
    let region = patches_in(s, uv_box)?;
    if region.is_empty() || !positive(d.abs()) {
        return Ok(None);
    }
    largest_wall(k, &region, d.signum()).map(Some)
}

/// [`least_wall`] restricted to the part of `uv_box` that `face` covers: patches
/// [`FaceRegion::place`] proves outside are skipped and only points inside `face`
/// ([`FaceRegion::contains`]) are sampled. `None` when `uv_box` is empty, `d` is zero, no
/// patch overlaps `face`, or no point on `face` bends toward `d`.
///
/// # Errors
///
/// Those of [`least_wall`].
pub fn least_wall_on(
    k: &Kernel,
    s: &Nurb,
    d: f64,
    uv_box: Option<[f64; 4]>,
    face: &dyn FaceRegion,
) -> Result<Option<f64>> {
    if !d.is_finite() {
        return Err(invalid("a distance or resolution that is not finite"));
    }
    let pieces = patches_in(s, uv_box)?;
    if pieces.is_empty() || !positive(d.abs()) {
        return Ok(None);
    }
    let mut kept: Vec<(&Piece, bool)> = Vec::new();
    for piece in &pieces {
        k.check_cancelled(OP)?;
        let place = if face.needs_reach() {
            Place::Unknown
        } else {
            face.place(placed(piece.range, piece.slack()), &Reach::NONE)
        };
        match place {
            Place::Outside => {}
            Place::Inside => kept.push((piece, true)),
            Place::Unknown => kept.push((piece, false)),
        }
    }
    if kept.is_empty() {
        return Ok(None);
    }
    let wall = largest_wall_among(&kept, d.signum(), face, None)?;
    Ok(wall.radius.is_finite().then_some(wall.radius))
}

/// [`proved_singular`]'s verdict for the least radius `radius` on the displaced side:
/// `None` when the offset by `d` keeps more than `resolution` of it.
#[must_use]
pub fn singular_at(radius: f64, d: f64, resolution: f64) -> Option<Singular> {
    let reach = d.abs();
    if radius - reach > resolution {
        return None;
    }
    Some(Singular {
        radius,
        collapses: radius - reach >= -resolution,
    })
}

/// A patch's derivative nets up to second order, built once and evaluated at many
/// `(s, t)`: the wall search samples each patch at 81 points, and one at up to 240 more.
struct Derivatives {
    /// Where the piece lies in the span, not widened ([`Piece::sampled`]).
    sampled: Option<[f64; 4]>,
    p: Bernstein3,
    pu: Bernstein3,
    pv: Bernstein3,
    puu: Bernstein3,
    puv: Bernstein3,
    pvv: Bernstein3,
    /// `w` and its partials `wu, wv, wuu, wuv, wvv`; `None` for a non-rational patch.
    w: Option<[Bernstein2; 6]>,
}

impl Derivatives {
    fn of(piece: &Piece) -> Self {
        let patch = &piece.span;
        let p = match detect_pole(patch)
            .and_then(|(side, pole)| shift_and_zero_pole(patch, side, pole).ok())
        {
            Some((shifted, _)) => shifted,
            None => patch.p.clone(),
        };
        let pu = deriv_u3(&p);
        let pv = deriv_v3(&p);
        Self {
            sampled: piece.sampled,
            p,
            puu: deriv_u3(&pu),
            puv: deriv_v3(&pu),
            pvv: deriv_v3(&pv),
            pu,
            pv,
            w: patch.w.as_ref().map(|w| {
                let wu = w.deriv_u();
                let wv = w.deriv_v();
                let (wuu, wuv, wvv) = (wu.deriv_u(), wu.deriv_v(), wv.deriv_v());
                [w.clone(), wu, wv, wuu, wuv, wvv]
            }),
        }
    }

    /// The patch's partials at `(s, t)`.
    fn at(&self, s: f64, t: f64) -> Partials {
        Partials {
            p: [&self.p, &self.pu, &self.pv, &self.puu, &self.puv, &self.pvv]
                .map(|b| eval3(b, s, t)),
            w: self.w.as_ref().map(|w| w.each_ref().map(|b| b.eval(s, t))),
        }
    }

    /// The principal curvatures ([`Partials::principal_curvatures`]) at every pair of `tables`'
    /// parameters, each net evaluated on the whole grid at once; `None` where a net's degree has
    /// no table, or the box cuts the span (its samples lie elsewhere, [`Self::wall`]).
    fn bends_on<const N: usize>(&self, tables: &GridTables<N>) -> Option<Bends<N>> {
        if self.sampled.is_some() {
            return None;
        }
        let [p, pu, pv, puu, puv, pvv] =
            [&self.p, &self.pu, &self.pv, &self.puu, &self.puv, &self.pvv]
                .map(|b| tables.values3(b));
        let nets = [p?, pu?, pv?, puu?, puv?, pvv?];
        let weights = match &self.w {
            None => None,
            Some(w) => {
                let [w, wu, wv, wuu, wuv, wvv] = w.each_ref().map(|b| tables.values(b));
                Some([w?, wu?, wv?, wuu?, wuv?, wvv?])
            }
        };
        let mut out = [[None; N]; N];
        for (i, row) in out.iter_mut().enumerate() {
            for (j, slot) in row.iter_mut().enumerate() {
                let pick = |g: &[[f64; N]; N]| {
                    g.get(i).and_then(|r| r.get(j)).copied().unwrap_or(f64::NAN)
                };
                *slot = Partials {
                    p: nets
                        .each_ref()
                        .map(|[x, y, z]| Vec3::new(pick(x), pick(y), pick(z))),
                    w: weights.as_ref().map(|w| w.each_ref().map(pick)),
                }
                .principal_curvatures();
            }
        }
        Some(out)
    }

    /// The radius `1 / k` of the largest curvature `k` on the side `side` (the sign of the
    /// distance) at the piece's point `(a, b)` of its unit square; infinite where it bends
    /// away or the normal vanishes.
    fn wall(&self, side: f64, a: f64, b: f64) -> f64 {
        let (s, t) = match self.sampled {
            Some([s0, s1, t0, t1]) => (s0 + a * (s1 - s0), t0 + b * (t1 - t0)),
            None => (a, b),
        };
        wall_of(self.at(s, t).principal_curvatures(), side)
    }
}

/// The principal curvatures at each point of an `N` by `N` grid, `None` where the normal vanishes.
type Bends<const N: usize> = [[Option<(f64, f64)>; N]; N];

/// A patch's point and partials at one parameter point ([`Derivatives`]).
struct Partials {
    /// `P, P_u, P_v, P_uu, P_uv, P_vv`.
    p: [Vec3; 6],
    /// `w` and the same partials of it; `None` for a non-rational patch.
    w: Option<[f64; 6]>,
}

impl Partials {
    /// The principal curvatures (signed along the NURB normal).
    fn principal_curvatures(&self) -> Option<(f64, f64)> {
        let [p, pu, pv, puu, puv, pvv] = self.p;
        let (w, au, av, l2, m2, n2) = match self.w {
            None => (1.0, pu, pv, puu, puv, pvv),
            Some([wv, wu, wvd, wuu, wuv, wvv]) => (
                wv,
                pu * wv - p * wu,
                pv * wv - p * wvd,
                puu * wv - p * wuu,
                puv * wv - p * wuv,
                pvv * wv - p * wvv,
            ),
        };
        let ax = au.cross(av);
        let x = ax.length();
        if !positive(x) {
            return None;
        }
        let (e, f, g) = (au.dot(au), au.dot(av), av.dot(av));
        let (l, m, n) = (l2.dot(ax), m2.dot(ax), n2.dot(ax));
        // lambda^2 X^2 - lambda H + K = 0, kappa = w^2 lambda / X
        let h = e * n + g * l - 2.0 * f * m;
        let k = l * n - m * m;
        let a = x * x;
        let disc = (h * h - 4.0 * a * k).max(0.0).sqrt();
        let scale = w * w / x;
        Some((
            scale * (h - disc) / (2.0 * a),
            scale * (h + disc) / (2.0 * a),
        ))
    }
}

/// The radius `1 / k` of the larger of two principal curvatures `k` on the side `side`; infinite
/// where both bend away, or there are none (the normal vanishes).
fn wall_of(bend: Option<(f64, f64)>, side: f64) -> f64 {
    match bend {
        Some((k1, k2)) => {
            let k = (k1 * side).max(k2 * side);
            if k > 0.0 {
                1.0 / k
            } else {
                f64::INFINITY
            }
        }
        None => f64::INFINITY,
    }
}

/// The smallest radius of curvature on the side `side` over `region`: a 9 x 9 sample
/// grid per patch, then a pattern search about the smallest sample. A point where the
/// normal vanishes says nothing of the curvature; infinite where no sample bends that way.
fn largest_wall(k: &Kernel, region: &[Piece], side: f64) -> Result<LeastWall> {
    // each patch's least sampled radius and where, a run of patches per item (on threads
    // beside each other: a big net has hundreds of thousands of patches, 81 samples each)
    let runs = runs_of(region)?;
    let tables = wall_tables(region.iter());
    let sampled = each_beside(k, runs.len(), |_, run| -> Result<Vec<(f64, f64, f64)>> {
        let mine = runs.get(run).ok_or_else(|| invalid("a run of patches"))?;
        Ok(mine
            .iter()
            .map(|patch| sampled_least(&Derivatives::of(patch), &tables, side, |_, _| true))
            .collect())
    })?;
    // the first patch with the least radius, as one pass over them in order takes it
    let mut best: Option<(f64, usize, f64, f64)> = None;
    for (i, (r, s, t)) in sampled.into_iter().flatten().enumerate() {
        if best.is_none_or(|b| r < b.0) {
            best = Some((r, i, s, t));
        }
    }
    let (r, i, s, t) = best.ok_or_else(|| invalid("no patch"))?;
    let patch = region.get(i).ok_or_else(|| invalid("no patch"))?;
    Ok(descend(
        &Derivatives::of(patch),
        patch,
        true,
        &WholeBox,
        side,
        (r, s, t),
    ))
}

/// The samples per direction of the wall search on a patch, its sides included.
const WALL_SAMPLES: usize = 9;

/// The local parameters of the wall search's samples.
#[allow(clippy::cast_precision_loss)] // WALL_SAMPLES is small
fn wall_samples() -> [f64; WALL_SAMPLES] {
    core::array::from_fn(|i| i as f64 / (WALL_SAMPLES - 1) as f64)
}

/// The tables of the wall search's samples for the degrees of `pieces`.
fn wall_tables<'a>(pieces: impl Iterator<Item = &'a Piece>) -> GridTables<WALL_SAMPLES> {
    let spans = pieces.map(|piece| &piece.span);
    GridTables::up_to(highest_degree(spans), &wall_samples())
}

/// The least radius on the side `side` of a patch (its derivative nets `nets`) at its 9 by 9
/// samples (`tables`' parameters, [`wall_tables`]) where `on` holds, and where: `(r, s, t)`, `r`
/// infinite at `(0.5, 0.5)` where none.
fn sampled_least(
    nets: &Derivatives,
    tables: &GridTables<WALL_SAMPLES>,
    side: f64,
    on: impl Fn(f64, f64) -> bool,
) -> (f64, f64, f64) {
    let mut here = (f64::INFINITY, 0.5, 0.5);
    let bends = nets.bends_on(tables);
    let at = wall_samples();
    for (a, &s) in at.iter().enumerate() {
        for (c, &t) in at.iter().enumerate() {
            let r = match &bends {
                Some(grid) => wall_of(
                    grid.get(a).and_then(|row| row.get(c)).copied().flatten(),
                    side,
                ),
                None => nets.wall(side, s, t),
            };
            if r < here.0 && on(s, t) {
                here = (r, s, t);
            }
        }
    }
    here
}

/// [`largest_wall`] over the points of `region` on `face`: each patch with whether it lies
/// on the face whole; the samples of the others are taken where `face` contains them. Where
/// none of them is on the face (a sliver between the samples), the search starts from
/// `fold`, the point of the face where a fold was proved.
fn largest_wall_on(
    region: &[(Piece, bool)],
    side: f64,
    face: &dyn FaceRegion,
    fold: [f64; 2],
) -> Result<LeastWall> {
    let patches: Vec<(&Piece, bool)> = region.iter().map(|(p, inside)| (p, *inside)).collect();
    largest_wall_among(&patches, side, face, Some(fold))
}

fn largest_wall_among(
    region: &[(&Piece, bool)],
    side: f64,
    face: &dyn FaceRegion,
    seed: Option<[f64; 2]>,
) -> Result<LeastWall> {
    // whether the point (s, t) of a patch is on the face
    let on = |patch: &Piece, inside: bool, s: f64, t: f64| {
        let [u0, u1, v0, v1] = patch.range;
        inside || face.contains(u0 + s * (u1 - u0), v0 + t * (v1 - v0))
    };
    let tables = wall_tables(region.iter().map(|(patch, _)| *patch));
    let mut best: Option<(f64, Derivatives, &Piece, bool, f64, f64)> = None;
    for &(patch, inside) in region {
        let nets = Derivatives::of(patch);
        let here = sampled_least(&nets, &tables, side, |s, t| on(patch, inside, s, t));
        let smallest = best.as_ref().map_or(f64::INFINITY, |b| b.0);
        if best.is_none() || here.0 < smallest {
            best = Some((here.0, nets, patch, inside, here.1, here.2));
        }
    }
    // no sample on the face bends that way: the search starts from the seed, a point of
    // the face
    if best.as_ref().is_none_or(|b| !b.0.is_finite()) {
        if let Some([u, v]) = seed {
            let holder = region.iter().find(|(p, _)| {
                let [u0, u1, v0, v1] = p.range;
                u0 < u1 && v0 < v1 && (u0..=u1).contains(&u) && (v0..=v1).contains(&v)
            });
            if let Some(&(patch, inside)) = holder {
                let [u0, u1, v0, v1] = patch.range;
                let (s, t) = ((u - u0) / (u1 - u0), (v - v0) / (v1 - v0));
                let nets = Derivatives::of(patch);
                best = Some((nets.wall(side, s, t), nets, patch, inside, s, t));
            }
        }
    }
    let (r, nets, patch, inside, s, t) = best.ok_or_else(|| invalid("no patch"))?;
    Ok(descend(&nets, patch, inside, face, side, (r, s, t)))
}

/// The pattern search of [`largest_wall_among`] in `patch` (whose derivative nets are
/// `nets`, `inside` whether it lies on the face whole) from `(r, s, t)`, the radius `r` on
/// the side `side` at the patch's local point `(s, t)`, over the points on `face`: the least
/// radius it reaches, and the parameter point where it reaches it.
fn descend(
    nets: &Derivatives,
    patch: &Piece,
    inside: bool,
    face: &dyn FaceRegion,
    side: f64,
    (mut r, mut s, mut t): (f64, f64, f64),
) -> LeastWall {
    let on = |s: f64, t: f64| {
        let [u0, u1, v0, v1] = patch.range;
        inside || face.contains(u0 + s * (u1 - u0), v0 + t * (v1 - v0))
    };
    let mut step = 1.0 / 16.0;
    for _ in 0..60 {
        let mut moved = false;
        for (ds, dt) in [(step, 0.0), (-step, 0.0), (0.0, step), (0.0, -step)] {
            let (s2, t2) = ((s + ds).clamp(0.0, 1.0), (t + dt).clamp(0.0, 1.0));
            let r2 = nets.wall(side, s2, t2);
            if r2 < r && on(s2, t2) {
                (r, s, t, moved) = (r2, s2, t2, true);
            }
        }
        if !moved {
            step *= 0.5;
        }
    }
    let [u0, u1, v0, v1] = patch.range;
    LeastWall {
        radius: r,
        at: [u0 + s * (u1 - u0), v0 + t * (v1 - v0)],
    }
}

/// The least radius on the side `side` that the pattern search of [`largest_wall_among`]
/// reaches from the parameter point `fold` of `region` (a point of the face where the
/// offset is proved to fold), over the points on `face`, and where it reaches it; infinite at
/// `fold` where no patch holds it.
fn wall_from(
    region: &[(Piece, bool)],
    side: f64,
    face: &dyn FaceRegion,
    fold: [f64; 2],
) -> LeastWall {
    let [u, v] = fold;
    let holder = region.iter().find(|(p, _)| {
        let [u0, u1, v0, v1] = p.range;
        u0 < u1 && v0 < v1 && (u0..=u1).contains(&u) && (v0..=v1).contains(&v)
    });
    let Some((patch, inside)) = holder else {
        return LeastWall {
            radius: f64::INFINITY,
            at: fold,
        };
    };
    let [u0, u1, v0, v1] = patch.range;
    let (s, t) = ((u - u0) / (u1 - u0), (v - v0) / (v1 - v0));
    let nets = Derivatives::of(patch);
    let r = nets.wall(side, s, t);
    descend(&nets, patch, *inside, face, side, (r, s, t))
}

/// Maximum number of subdivided patches or spans explored per face by [`surface_folds`].
const MAX_FOLD_SUBDIVISIONS: usize = 256;

/// Angular sine tolerance (radians) within which two opposite ruling normals count as
/// antiparallel (half a turn), matching `loft_sections::folds::HALF_TURN_TOL`.
const ANTIPARALLEL_SIN_TOL: f64 = 1e-9;

/// Extracts row `row_u` (`0` for `u = 0`, `du` for `u = 1`) of a bounded 2D Bernstein
/// polynomial as a `deg_u = 0` bounded polynomial in `v`.
fn slice_u_bounded(b: &Bounded, row_u: usize) -> Result<Bounded> {
    let (du, dv) = b.f.degrees();
    if row_u > du {
        return Err(invalid("Bernstein u-row out of range"));
    }
    let stride = dv.saturating_add(1);
    let start = row_u.saturating_mul(stride);
    let end = start.saturating_add(stride);
    let slice =
        b.f.coefficients()
            .get(start..end)
            .ok_or_else(|| invalid("Bernstein coefficient slice out of range"))?;
    let f = Bernstein2::new(0, dv, slice.to_vec())?;
    Ok(Bounded { f, err: b.err })
}

/// Extracts row `row_u` of each component of a bounded 3-vector Bernstein polynomial.
fn slice_u_bounded3(v: &Bounded3, row_u: usize) -> Result<Bounded3> {
    let [x, y, z] = v;
    Ok([
        slice_u_bounded(x, row_u)?,
        slice_u_bounded(y, row_u)?,
        slice_u_bounded(z, row_u)?,
    ])
}

/// The four corner coefficients of a 2D Bernstein polynomial (exact boundary evaluations).
fn corners_of(f: &Bernstein2) -> Option<[f64; 4]> {
    let (du, dv) = f.degrees();
    let c = f.coefficients();
    let stride = dv.saturating_add(1);
    let c00 = *c.first()?;
    let c01 = *c.get(dv)?;
    let c10 = *c.get(du.saturating_mul(stride))?;
    let c11 = *c.last()?;
    Some([c00, c01, c10, c11])
}

/// Endpoint vector (`at_end == false` for `v = 0`, `true` for `v = 1`) of a `deg_u = 0`
/// bounded 3-vector polynomial, together with the maximum component error bound.
fn end_vec3(v: &Bounded3, at_end: bool) -> Option<(Vec3, f64)> {
    let pick = |b: &Bounded| {
        if at_end {
            b.f.coefficients().last().copied()
        } else {
            b.f.coefficients().first().copied()
        }
    };
    let [bx, by, bz] = v;
    let x = pick(bx)?;
    let y = pick(by)?;
    let z = pick(bz)?;
    let err = bx.err.max(by.err).max(bz.err);
    Some((Vec3::new(x, y, z), err))
}

/// Checks whether a planar patch's signed normal projection `f = e . (A_u x A_v)` proves
/// positive and/or negative values across `[0, 1]^2`, updating `saw_pos` and `saw_neg`.
/// Returns `Ok(true)` as soon as both strictly positive and strictly negative values are proved.
fn planar_patch_folds(
    k: &Kernel,
    f: Bounded,
    saw_pos: &mut bool,
    saw_neg: &mut bool,
) -> Result<bool> {
    let mut stack = vec![f];
    let mut examined = 0usize;
    while let Some(g) = stack.pop() {
        k.check_cancelled(OP)?;
        if !g.is_finite() {
            continue;
        }
        if let Some(corners) = corners_of(&g.f) {
            for c in corners {
                if c > g.err {
                    *saw_pos = true;
                } else if c < -g.err {
                    *saw_neg = true;
                }
            }
        }
        if *saw_pos && *saw_neg {
            return Ok(true);
        }
        let min_c = g.f.min_coefficient();
        let max_c = g.f.max_coefficient();
        if min_c > g.err {
            *saw_pos = true;
            if *saw_neg {
                return Ok(true);
            }
            continue;
        }
        if max_c < -g.err {
            *saw_neg = true;
            if *saw_pos {
                return Ok(true);
            }
            continue;
        }
        // Convex hull of Bernstein coefficients: a descendant can only prove a sign if
        // at least one coefficient exceeds the parent's rounding bound in that sign.
        let need_pos = !*saw_pos && max_c > g.err;
        let need_neg = !*saw_neg && min_c < -g.err;
        if !(need_pos || need_neg) || examined >= MAX_FOLD_SUBDIVISIONS {
            continue;
        }
        examined = examined.saturating_add(1);
        for (upper_u, upper_v) in [(false, false), (false, true), (true, false), (true, true)] {
            stack.push(g.quarter(upper_u, upper_v));
        }
    }
    Ok(*saw_pos && *saw_neg)
}

/// Checks whether a degree-1-in-`u` ruled Bezier patch folds along any ruling `v in [0, 1]`.
///
/// For a ruled rational or polynomial patch `S(u, v)` between `u = 0` and `u = 1`, the
/// homogeneous normal `N(u, v) = A_u(v) x A_v(u, v)` is a strictly positive linear
/// combination of `N_0(v) = N(0, v)` and `N_1(v) = N(1, v)`, both orthogonal to `A_u(v)`.
/// Thus `N(u, v)` vanishes at an interior `u in (0, 1)` if and only if `N_0(v)` and `N_1(v)`
/// are both nonzero and antiparallel: `p(v) = N_0 . N_1 < 0` and `q(v) = A_u . (N_0 x N_1) = 0`.
fn ruled_patch_folds(k: &Kernel, au: &Bounded3, n: &Bounded3, b: &Binomials) -> Result<bool> {
    let [nx, _, _] = n;
    let n_du = nx.f.degrees().0;
    let n0 = slice_u_bounded3(n, 0)?;
    let n1 = slice_u_bounded3(n, n_du)?;
    let d = slice_u_bounded3(au, 0)?;
    let Ok(p_dot) = dot_bounded(&n0, &n1, b) else {
        return Ok(false);
    };
    let Ok(cross01) = cross_bounded(&n0, &n1, b) else {
        return Ok(false);
    };
    let Ok(q_det) = dot_bounded(&d, &cross01, b) else {
        return Ok(false);
    };

    let mut stack = vec![(p_dot, q_det, n0, n1)];
    let mut examined = 0usize;
    while let Some((p, q, v0, v1)) = stack.pop() {
        k.check_cancelled(OP)?;
        if !p.is_finite() || !q.is_finite() {
            continue;
        }
        // `n0 . n1 >= 0` everywhere on this span: angle stays within 90 degrees, no fold.
        if p.f.min_coefficient() >= -p.err {
            continue;
        }
        // `A_u . (n0 x n1)` never vanishes on this span: ruling normals never turn antiparallel.
        if q.f.min_coefficient() > q.err || q.f.max_coefficient() < -q.err {
            continue;
        }
        // Check exact endpoints for antiparallel ruling normals (`p < 0` and `|n0 x n1| <= tol |n0| |n1|`).
        for at_end in [false, true] {
            let p_end = if at_end {
                p.f.coefficients().last().copied()
            } else {
                p.f.coefficients().first().copied()
            };
            if let (Some(pe), Some((a_vec, a_err)), Some((b_vec, b_err))) =
                (p_end, end_vec3(&v0, at_end), end_vec3(&v1, at_end))
            {
                let la = a_vec.length();
                let lb = b_vec.length();
                if pe < -p.err
                    && la > 2.0 * a_err
                    && lb > 2.0 * b_err
                    && a_vec.dot(b_vec) < 0.0
                    && a_vec.cross(b_vec).length() <= ANTIPARALLEL_SIN_TOL * la * lb
                {
                    return Ok(true);
                }
            }
        }
        // Strictly `p < 0` on the entire span and `q` strictly changes sign across endpoints:
        // by IVT there is an exact `v*` with `p(v*) < 0` and `q(v*) = 0`.
        if p.f.max_coefficient() < -p.err {
            if let (Some(&q0), Some(&q1)) = (q.f.coefficients().first(), q.f.coefficients().last())
            {
                if (q0 < -q.err && q1 > q.err) || (q0 > q.err && q1 < -q.err) {
                    return Ok(true);
                }
            }
        }
        if examined >= MAX_FOLD_SUBDIVISIONS {
            continue;
        }
        examined = examined.saturating_add(1);
        let [v0x, v0y, v0z] = v0;
        let [v1x, v1y, v1z] = v1;
        for upper in [false, true] {
            stack.push((
                p.half_v(upper),
                q.half_v(upper),
                [v0x.half_v(upper), v0y.half_v(upper), v0z.half_v(upper)],
                [v1x.half_v(upper), v1y.half_v(upper), v1z.half_v(upper)],
            ));
        }
    }
    Ok(false)
}

/// Proves whether a B-spline surface `s` folds or reverses its normal orientation over
/// `uv_box` (`None`: the whole domain).
///
/// Unlike [`certify_regular`] (which requires a strict positive lower bound on `|N|^2` over
/// the closed box and therefore rejects valid surfaces with tangent boundary corners or tiny
/// tips), this function returns `Ok(true)` **only** when a genuine fold is proved:
/// - For a planar surface (`plane_normal = Some(e)`), the exact signed normal projection
///   `e . (A_u x A_v)` takes both strictly positive and strictly negative values (e.g. a
///   planar bowtie or multi-section fold-back).
/// - For a non-planar ruled surface (`u_order == 2`), the ruling end normals `N(0, v)` and
///   `N(1, v)` are proved antiparallel at some `v` (`N_0 . N_1 < 0` and `A_u . (N_0 x N_1) = 0`).
///
/// # Errors
///
/// Cancellation or Bezier decomposition errors.
pub fn surface_folds(
    k: &Kernel,
    s: &Nurb,
    uv_box: Option<[f64; 4]>,
    plane_normal: Option<Vec3>,
) -> Result<bool> {
    let is_ruled_u = s.p() == 1;
    let plane_normal = plane_normal.and_then(|n| n.unitize().ok());
    if plane_normal.is_none() && !is_ruled_u {
        return Ok(false);
    }
    let ps = patches_in(s, uv_box)?;
    if ps.is_empty() {
        return Ok(false);
    }
    let b = Binomials::new();
    let e_const = plane_normal.map(|e| {
        [
            Bounded::exact(Bernstein2::constant(e.x)),
            Bounded::exact(Bernstein2::constant(e.y)),
            Bounded::exact(Bernstein2::constant(e.z)),
        ]
    });
    let mut saw_pos = false;
    let mut saw_neg = false;
    for piece in &ps {
        k.check_cancelled(OP)?;
        let (p, w) = own_frame(&piece.span)?;
        let (mut au, av) = homogeneous_tangents_bounded(&p, w.as_ref(), &b)?;
        let mut n = cross_bounded(&au, &av, &b)?;
        // the span's forms on the box's own part, their rounding counted ([`Piece`]): not the
        // widened part, whose rim is off the box
        if let Some(part) = piece.sampled {
            au = au.each_ref().map(|c| restricted(c, part));
            n = n.each_ref().map(|c| restricted(c, part));
        }
        if let Some(ref e) = e_const {
            let f = dot_bounded(&n, e, &b)?;
            if planar_patch_folds(k, f, &mut saw_pos, &mut saw_neg)? {
                return Ok(true);
            }
        } else {
            let [px, _, _] = &piece.span.p;
            if px.degrees().0 == 1 && ruled_patch_folds(k, &au, &n, &b)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The arc of the circle of radius 10 above a chord of 10, turned about the chord
    /// (solidcraft#37281): one rational quadratic span, a sharp pole at each end. Its tangents
    /// at the ends make 30 degrees with the chord, so they meet at (0, 5 tan 30) under the
    /// weight cos 30. The offset grown outward is regular: the profile's offset is the arc of
    /// radius 10 + d and the circles about the axis only widen.
    #[test]
    fn a_surface_with_a_sharp_pole_at_each_end_of_one_span_is_certified() {
        use core::f64::consts::PI;
        let k = Kernel::default();
        let c = det::cos(PI / 6.0);
        let mid = 5.0 / 3.0_f64.sqrt();
        let profile = [(-5.0, 0.0, 1.0), (0.0, mid, c), (5.0, 0.0, 1.0)];
        let quarter = core::f64::consts::FRAC_1_SQRT_2;
        let circle = [
            (1.0, 0.0, 1.0),
            (1.0, 1.0, quarter),
            (0.0, 1.0, 1.0),
            (-1.0, 1.0, quarter),
            (-1.0, 0.0, 1.0),
            (-1.0, -1.0, quarter),
            (0.0, -1.0, 1.0),
            (1.0, -1.0, quarter),
            (1.0, 0.0, 1.0),
        ];
        let net = circle
            .iter()
            .map(|&(a, b, wc)| {
                profile
                    .iter()
                    .map(|&(x, r, wp)| {
                        let w = wc * wp;
                        CPoint::new(x * w, r * a * w, r * b * w, w)
                    })
                    .collect()
            })
            .collect();
        let uk = vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ];
        let vk = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let s = Nurb::new(net, 2, 2, uk, vk).unwrap();
        assert_eq!(poles_apart(&s).unwrap().v_knots().len(), 7);
        for d in [0.1, 1.0, 3.0] {
            assert_eq!(
                certify_regular(&k, &s, d, None).unwrap(),
                Regularity::Regular,
                "d {d}"
            );
            let made = certified_offset(&k, &s, d, 1e-6).unwrap();
            assert!(made.bound <= 1e-6, "d {d}: {}", made.bound);
        }
    }

    /// The patches made straight from a polynomial net's points are [`decompose_srf`]'s bit for bit,
    /// with the knots inside repeated up to the degree in either direction.
    #[test]
    fn a_polynomial_nets_patches_are_its_decompositions() {
        let mut seed = 7_u64;
        let mut next = || {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            f64::from(u32::try_from(seed >> 40).unwrap()) / 1.7e7
        };
        // the knots' multiplicities inside, in each direction
        for (p, q, us, vs) in [
            (3, 3, vec![1, 1, 1, 1], vec![1, 2, 1]),
            (3, 3, vec![3, 1, 2], vec![2, 2, 3, 1]),
            (1, 2, vec![1, 1], vec![2, 1, 1]),
            (5, 4, vec![1, 4, 2], vec![3, 1]),
            (2, 3, vec![], vec![1]),
        ] {
            let mut knots = |deg: usize, times: &[usize]| {
                let (mut at, mut k) = (0.3, vec![0.3; deg + 1]);
                for &m in times {
                    at += 0.1 + next();
                    k.extend(core::iter::repeat_n(at, m));
                }
                k.extend(core::iter::repeat_n(at + 0.4, deg + 1));
                k
            };
            let (ku, kv) = (knots(p, &us), knots(q, &vs));
            let net = (0..ku.len() - p - 1)
                .map(|_| {
                    (0..kv.len() - q - 1)
                        .map(|_| CPoint::new(next() * 90.0, next() - 0.5, next() * 1e-3, NOW))
                        .collect()
                })
                .collect();
            let s = Nurb::new(net, p, q, ku, kv).unwrap();
            let (ub, vb, got) = patches(&s).unwrap();
            let want = decompose_srf(&s).unwrap();
            assert!(PatchRows::of(&s, &ub, &vb).unwrap().is_some());
            assert_eq!((got.len(), want.len()), (us.len() + 1, us.len() + 1));
            for (row, wrow) in got.iter().zip(&want) {
                assert_eq!((row.len(), wrow.len()), (vs.len() + 1, vs.len() + 1));
                for (patch, bez) in row.iter().zip(wrow) {
                    let [x, y, z] = &patch.p;
                    let mut at = 0;
                    for i in 0..=p {
                        for j in 0..=q {
                            let c = bez.cpt(i, j).unwrap();
                            let g = [x, y, z].map(|b| b.coefficients()[at]);
                            assert_eq!(g, [c.x, c.y, c.z], "{p} {q}: {i} {j}");
                            at += 1;
                        }
                    }
                }
            }
        }
    }

    /// The grid evaluation of a base patch is the point-by-point one to a stated rounding
    /// bound: on the rational quarter cylinder (r 10, 20 high) and the parabola, every point
    /// of a 7 x 7 grid on every patch is within 1e-12 of `point_and_normal`'s (about 50 ULPs of
    /// the coordinates) and every unit normal within 1e-12.
    #[test]
    fn a_base_patch_on_its_sample_grid_is_its_points_one_by_one() {
        for s in [quarter_cylinder(), parabola(true)] {
            let (_, _, ps) = patches(&s).unwrap();
            for patch in ps.iter().flatten() {
                let pe = PatchEval::of(patch);
                let [u0, u1, v0, v1] = pe.range;
                let us: [f64; 7] =
                    core::array::from_fn(|i| u0 + (u1 - u0) * (i as f64 + 0.5) / 7.0);
                let vs: [f64; 7] =
                    core::array::from_fn(|j| v0 + (v1 - v0) * (j as f64 + 0.5) / 7.0);
                let grid = pe.points_and_normals_on(&us, &vs).unwrap().unwrap();
                for (i, row) in grid.iter().enumerate() {
                    for (j, &(p, n)) in row.iter().enumerate() {
                        let (q, m) = pe.point_and_normal(us[i], vs[j]).unwrap();
                        assert!((p - q).length() <= 1e-12, "{p:?} {q:?}");
                        assert!((n - m).length() <= 1e-12, "{n:?} {m:?}");
                    }
                }
            }
        }
    }

    /// The quadratic Bezier `(-10, 0), (0, 10), (10, 0)` in xy extruded 20 along z
    /// (`two_spans`: a knot inserted at 1/2), u along the curve, v along z.
    pub(crate) fn parabola(two_spans: bool) -> Nurb {
        let (pts, uk): (Vec<(f64, f64)>, Vec<f64>) = if two_spans {
            (
                vec![(-10.0, 0.0), (-5.0, 5.0), (5.0, 5.0), (10.0, 0.0)],
                vec![0., 0., 0., 0.5, 1., 1., 1.],
            )
        } else {
            (
                vec![(-10.0, 0.0), (0.0, 10.0), (10.0, 0.0)],
                vec![0., 0., 0., 1., 1., 1.],
            )
        };
        let net = pts
            .iter()
            .map(|&(x, y)| vec![CPoint::new(x, y, 0.0, NOW), CPoint::new(x, y, 20.0, NOW)])
            .collect();
        Nurb::new(net, 2, 1, uk, vec![0., 0., 1., 1.]).unwrap()
    }

    /// The rational quarter cylinder r10 about z, 20 high, normal outward (u around,
    /// v up: `S_u x S_v` points away from the axis).
    fn quarter_cylinder() -> Nurb {
        quarter_cylinder_at(0.0, 0.0)
    }

    /// [`quarter_cylinder`] about the vertical line through `(ox, oy)`.
    fn quarter_cylinder_at(ox: f64, oy: f64) -> Nurb {
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let net = [(10.0, 0.0, 1.0), (10.0, 10.0, c), (0.0, 10.0, 1.0)]
            .iter()
            .map(|&(x, y, w)| {
                let (x, y) = (x + ox, y + oy);
                vec![
                    CPoint::new(x * w, y * w, 0.0, w),
                    CPoint::new(x * w, y * w, 20.0 * w, w),
                ]
            })
            .collect();
        Nurb::new(
            net,
            2,
            1,
            vec![0., 0., 0., 1., 1., 1.],
            vec![0., 0., 1., 1.],
        )
        .unwrap()
    }

    /// `|G - (S + d n)|` at a fresh grid of parameters, its largest value.
    fn sampled_error(s: &Nurb, g: &Nurb, d: f64) -> f64 {
        let (ub, vb, ps) = patches(s).unwrap();
        let (gub, gvb, gp) = patches(g).unwrap();
        let mut worst: f64 = 0.0;
        for i in 0..=100 {
            for j in 0..=100 {
                // irrational-ish steps, away from the interpolation nodes
                let u = (f64::from(i) * 0.618_034 / 100.0 + 0.001).fract();
                let v = (f64::from(j) * 0.414_214 / 100.0 + 0.002).fract();
                let (p, n) = point_and_normal(&ub, &vb, &ps, u, v).unwrap();
                let patch = &gp[span_of(&gub, u)][span_of(&gvb, v)];
                let (a, b) = local(patch.range, u, v);
                let gpt = net_point(patch, a, b);
                worst = worst.max((gpt - (p + n * d)).length());
            }
        }
        worst
    }

    /// `s` (a B-spline net) extended `how` past its u max by `e`: its net, the old end now an
    /// interior knot of multiplicity `p` (the joint).
    fn extended_net(s: &Nurb, how: crate::surface::extend::Continuity, e: f64) -> Nurb {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::surface::side::BoxSide;
        use crate::surface::surface::{Surface, SurfaceKind};
        let k = Kernel::default();
        let src = Surface::from(BSplineSurface::from_gw_nurb(s));
        let dom = src.natural_uv_domain_with_nurb(&k).unwrap();
        let out = src
            .extended_by_distance(&k, &dom, BoxSide::UMax, how, e)
            .unwrap()
            .expect("extended")
            .surface;
        let SurfaceKind::BSpline(net) = out.kind() else {
            panic!("not a B-spline: {out:?}");
        };
        net.gw_nurb().unwrap().clone()
    }

    #[test]
    fn a_tangent_continuous_extension_joint_at_multiplicity_p_is_no_crease() {
        use crate::surface::extend::Continuity;
        let s = parabola(false);
        for how in [Continuity::Natural, Continuity::Tangent, Continuity::Ruled] {
            let g = extended_net(&s, how, 6.0);
            let (p, _) = g.degrees();
            // the joint: the old end, u = 1, now inside at multiplicity p
            let at = g.u_knots().iter().filter(|&&x| x == 1.0).count();
            assert_eq!(at, p, "{how:?}: {:?}", g.u_knots());
            for d in [2.0, -2.0] {
                let tol = 1e-7;
                let made = certified_offset(&Kernel::default(), &g, d, tol).unwrap();
                assert!(made.bound <= tol, "{how:?} d {d}: bound {}", made.bound);
                let err = sampled_error(&g, &made.surface, d);
                assert!(
                    err <= made.bound * 1.000_001 + 1e-12,
                    "{how:?} d {d}: {err}"
                );
            }
        }
    }

    #[test]
    fn a_kink_at_multiplicity_p_is_a_crease() {
        // two quadratic spans meeting at (0, 10) at multiplicity 2, their tangents there
        // (10, 5) and (10, -5): a real crease
        let pts = [
            (-10.0, 0.0),
            (-5.0, 7.5),
            (0.0, 10.0),
            (5.0, 7.5),
            (10.0, 0.0),
        ];
        let net = pts
            .iter()
            .map(|&(x, y)| vec![CPoint::new(x, y, 0.0, NOW), CPoint::new(x, y, 20.0, NOW)])
            .collect();
        let s = Nurb::new(
            net,
            2,
            1,
            vec![0., 0., 0., 0.5, 0.5, 1., 1., 1.],
            vec![0., 0., 1., 1.],
        )
        .unwrap();
        let err = certified_offset(&Kernel::default(), &s, 2.0, 1e-7).unwrap_err();
        assert!(
            matches!(err, SolidError::InvalidInput { reason, .. } if reason.starts_with("a crease")),
            "{err:?}"
        );
        // the same joint made smooth (its neighbours on the tangent through it) is none
        let pts = [
            (-10.0, 0.0),
            (-5.0, 10.0),
            (0.0, 10.0),
            (5.0, 10.0),
            (10.0, 0.0),
        ];
        let net = pts
            .iter()
            .map(|&(x, y)| vec![CPoint::new(x, y, 0.0, NOW), CPoint::new(x, y, 20.0, NOW)])
            .collect();
        let s = Nurb::new(
            net,
            2,
            1,
            vec![0., 0., 0., 0.5, 0.5, 1., 1., 1.],
            vec![0., 0., 1., 1.],
        )
        .unwrap();
        let made = certified_offset(&Kernel::default(), &s, 2.0, 1e-7).unwrap();
        assert!(made.bound <= 1e-7);
    }

    /// solidcraft#41656: two quadratic spans meeting at `(0, 10)` at multiplicity 2, the second
    /// turned by the small angle `e` there, so that the offsets of the two sides by `d` end
    /// `2 |d| sin(e / 2)` apart (`|d| e` to 1e-11 here). Up to `1 / (2 sqrt 2) = 0.354` of the
    /// tolerance [`joint_meets`] proves the joint and the net takes one side's end. From there to
    /// the whole tolerance the net passes half way between the two ends, half the gap from each,
    /// and is certified against both sides. Past the tolerance the joint is a crease.
    #[test]
    fn a_joint_whose_offsets_meet_within_the_tolerance_is_no_crease() {
        let (d, tol) = (10.0, 1e-3);
        // the leg after the joint, 5 long, turned down by the angle whose gap is `gap`
        let turned = |gap: f64, across: bool| {
            let e = gap / d;
            let pts = [
                (-10.0, 0.0),
                (-5.0, 10.0),
                (0.0, 10.0),
                (5.0 * det::cos(e), 10.0 - 5.0 * det::sin(e)),
                (10.0, 0.0),
            ];
            let bent = vec![0., 0., 0., 0.5, 0.5, 1., 1., 1.];
            let straight = vec![0., 0., 1., 1.];
            let at = |(x, y): (f64, f64), z: f64| CPoint::new(x, y, z, NOW);
            if across {
                let net = [20.0, 0.0]
                    .iter()
                    .map(|&z| pts.iter().map(|&p| at(p, z)).collect())
                    .collect();
                Nurb::new(net, 1, 2, straight, bent).unwrap()
            } else {
                let net = pts.iter().map(|&p| vec![at(p, 0.0), at(p, 20.0)]).collect();
                Nurb::new(net, 2, 1, bent, straight).unwrap()
            }
        };
        let k = Kernel::default();
        for across in [false, true] {
            for side in [d, -d] {
                for share in [0.3, 0.5, 0.95] {
                    let what = format!("across {across}, side {side}, {share} of the tolerance");
                    let s = turned(share * tol, across);
                    let met = share < 0.35;
                    assert_eq!(c0_joints_meet(&s, side, tol).unwrap(), met, "{what}");
                    let made = certified_offset(&k, &s, side, tol).unwrap();
                    assert!(made.bound <= tol, "{what}: bound {}", made.bound);
                    let err = sampled_error(&s, &made.surface, side);
                    assert!(err <= made.bound * 1.000_001 + 1e-12, "{what}: {err}");
                    // with "Certify geometry" off the same joint is no crease either
                    let (sampled, _) = sampled_offset(&k, &s, side, tol).unwrap();
                    assert!(sampled.bound <= tol, "{what}: sampled {}", sampled.bound);
                    if met {
                        continue;
                    }
                    // at the joint the net is half the gap from each side's own end
                    let (_, _, ps) = patches(&s).unwrap();
                    let (gub, gvb, gp) = patches(&made.surface).unwrap();
                    let (at, ends) = if across {
                        ([0.3, 0.5], [(0, 0), (0, 1)])
                    } else {
                        ([0.5, 0.3], [(0, 0), (1, 0)])
                    };
                    let patch = &gp[span_of(&gub, at[0])][span_of(&gvb, at[1])];
                    let (a, b) = local(patch.range, at[0], at[1]);
                    let on_net = net_point(patch, a, b);
                    for (iu, iv) in ends {
                        let (p, n) = PatchEval::of(&ps[iu][iv])
                            .point_and_normal(at[0], at[1])
                            .unwrap();
                        let off = (on_net - (p + n * side)).length();
                        assert!(
                            (off - 0.5 * share * tol).abs() <= 1e-9,
                            "{what}: {off} from a side"
                        );
                    }
                }
                let s = turned(1.05 * tol, across);
                let err = certified_offset(&k, &s, side, tol).unwrap_err();
                assert!(
                    matches!(err, SolidError::InvalidInput { reason, .. } if reason.starts_with("a crease")),
                    "across {across}, side {side}: {err:?}"
                );
            }
        }
    }

    /// solidcraft#41656: two joints that cross, on four flat pieces hinged on two lines `phi`
    /// apart. Across each line the plane turns by `e`, so its offsets by `d` are `d e = share *
    /// tol` apart there. The normal's turn is square to its line, so where the lines cross the
    /// four offsets are the corners of a rhombus of side `share * tol` with the angle `phi`, and
    /// the farthest from its middle is `share * tol * cos(phi / 2)` away (the turns' squares left
    /// out: under 1e-7 of that). The net passes the middle where that is at most `tol / sqrt 2`:
    /// at a right angle at any share up to 1 (0.95 * 0.7071 = 0.672), at 30 degrees at half the
    /// tolerance (0.5 * 0.9659 = 0.483) and not at 0.95 of it (0.918).
    #[test]
    fn two_joints_that_cross_are_no_crease_where_the_net_can_pass_between_all_four_offsets() {
        use core::f64::consts::PI;
        let (d, tol) = (10.0, 1e-3);
        let k = Kernel::default();
        for (phi, share, meets) in [
            (PI / 2.0, 0.95, true),
            (PI / 6.0, 0.5, true),
            (PI / 6.0, 0.95, false),
        ] {
            let what = format!("lines {phi} apart, {share} of the tolerance");
            // the height falls past each line, by the turn times the distance from the line
            let fall = share * tol / d * det::sin(phi);
            let past = |t: f64| t.max(0.0);
            let net = [-10.0, 0.0, 10.0]
                .iter()
                .map(|&a: &f64| {
                    [-10.0, 0.0, 10.0]
                        .iter()
                        .map(|&b: &f64| {
                            let z = -fall * (past(a) + past(b));
                            CPoint::new(a + b * det::cos(phi), b * det::sin(phi), z, NOW)
                        })
                        .collect()
                })
                .collect();
            let knots = vec![0., 0., 0.5, 1., 1.];
            let s = Nurb::new(net, 1, 1, knots.clone(), knots).unwrap();
            assert!(!c0_joints_meet(&s, d, tol).unwrap(), "{what}");
            for side in [d, -d] {
                if !meets {
                    let err = certified_offset(&k, &s, side, tol).unwrap_err();
                    assert!(
                        matches!(err, SolidError::InvalidInput { reason, .. } if reason.starts_with("a crease")),
                        "{what}, side {side}: {err:?}"
                    );
                    continue;
                }
                let made = certified_offset(&k, &s, side, tol).unwrap();
                assert!(made.bound <= tol, "{what}: bound {}", made.bound);
                let err = sampled_error(&s, &made.surface, side);
                assert!(err <= made.bound * 1.000_001 + 1e-12, "{what}: {err}");
                // where the lines cross, the farthest of the four offsets
                let (_, _, ps) = patches(&s).unwrap();
                let (gub, gvb, gp) = patches(&made.surface).unwrap();
                let patch = &gp[span_of(&gub, 0.5)][span_of(&gvb, 0.5)];
                let (a, b) = local(patch.range, 0.5, 0.5);
                let on_net = net_point(patch, a, b);
                let farthest = ps
                    .iter()
                    .flatten()
                    .map(|base| {
                        let (p, n) = PatchEval::of(base).point_and_normal(0.5, 0.5).unwrap();
                        (on_net - (p + n * side)).length()
                    })
                    .fold(0.0, f64::max);
                let want = share * tol * det::cos(phi / 2.0);
                assert!(
                    (farthest - want).abs() <= 1e-9,
                    "{what}: {farthest}, not {want}"
                );
            }
        }
    }

    #[test]
    fn radius_classes() {
        assert_eq!(classify_radius(1.0, 1e-6), SheetClass::Regular);
        assert_eq!(classify_radius(-1.0, 1e-6), SheetClass::Inverted);
        assert_eq!(classify_radius(1e-9, 1e-6), SheetClass::Spine);
        assert_eq!(classify_radius(-1e-9, 1e-6), SheetClass::Spine);
    }

    #[test]
    fn parabola_offsets_are_certified_and_agree_at_fresh_points() {
        for two in [false, true] {
            let s = parabola(two);
            for d in [2.0, -2.0, 5.0, -11.0] {
                let tol = 1e-7;
                let made = certified_offset(&Kernel::default(), &s, d, tol).unwrap();
                assert!(made.bound <= tol, "bound {}", made.bound);
                let err = sampled_error(&s, &made.surface, d);
                assert!(
                    err <= made.bound * 1.000_001 + 1e-12,
                    "d {d}: {err} > {}",
                    made.bound
                );
            }
        }
    }

    /// "Certify geometry" off: the sampled net states twice the distance its samples measure,
    /// within the tolerance, and the sheet's certificate proves it within the ceiling a blend
    /// built off is proved within; a net sampling cannot settle is the certified one.
    #[test]
    fn sampled_offsets_state_twice_what_they_measure_and_prove_close_to_it() {
        let k = Kernel::default();
        let cases: Vec<(Nurb, f64)> = [false, true]
            .into_iter()
            .flat_map(|two| [2.0, -2.0, 5.0, -11.0].map(|d| (parabola(two), d)))
            .chain([1.0, -3.0].map(|d| (quarter_cylinder(), d)))
            .collect();
        for (s, d) in cases {
            for tol in [1e-7, 1e-5, 1e-3] {
                let (made, sampled) = sampled_offset(&k, &s, d, tol).unwrap();
                assert!(made.bound <= tol, "d {d} tol {tol}: stated {}", made.bound);
                if !sampled {
                    assert_eq!(made.bound, certified_offset(&k, &s, d, tol).unwrap().bound);
                    continue;
                }
                let measured = sampled_error(&s, &made.surface, d);
                let proved = offset_bound(&k, &s, &made.surface, d).unwrap();
                assert!(
                    measured <= proved * 1.000_001 + 1e-12,
                    "{measured} > {proved}"
                );
                assert!(
                    proved
                        <= crate::surface::procedural_blend::UNCERTIFIED_CEILING * made.bound
                            + 1e-12,
                    "d {d} tol {tol}: proved {proved} past the ceiling of {}",
                    made.bound
                );
            }
        }
    }

    #[test]
    fn rational_cylinder_offset_is_certified() {
        let s = quarter_cylinder();
        for d in [1.0, -3.0] {
            let made = certified_offset(&Kernel::default(), &s, d, 1e-7).unwrap();
            assert!(made.bound <= 1e-7);
            let err = sampled_error(&s, &made.surface, d);
            assert!(err <= made.bound * 1.000_001 + 1e-12);
            // the exact offset is the cylinder of radius 10 + d
            let (ub, vb, gp) = patches(&made.surface).unwrap();
            for &(u, v) in &[(0.1, 0.3), (0.77, 0.5), (0.5, 0.9)] {
                let patch = &gp[span_of(&ub, u)][span_of(&vb, v)];
                let (a, b) = local(patch.range, u, v);
                let p = net_point(patch, a, b);
                let r = (p.x * p.x + p.y * p.y).sqrt();
                assert!((r - (10.0 + d)).abs() <= 1e-7, "{r}");
            }
        }
    }

    #[test]
    fn parabola_folds_past_its_apex_radius() {
        // 1 / k at the apex (x = 0) is 10: the normal S_u x S_v points to -y, at the
        // centre of curvature (0, -5), so a positive distance moves towards it
        for two in [false, true] {
            let s = parabola(two);
            assert_eq!(
                certify_regular(&Kernel::default(), &s, 2.0, None).unwrap(),
                Regularity::Regular
            );
            assert_eq!(
                certify_regular(&Kernel::default(), &s, 5.0, None).unwrap(),
                Regularity::Regular
            );
            assert_eq!(
                certify_regular(&Kernel::default(), &s, 9.5, None).unwrap(),
                Regularity::Regular
            );
            assert_eq!(
                certify_regular(&Kernel::default(), &s, -11.0, None).unwrap(),
                Regularity::Regular
            );
            let Regularity::Folds { largest, .. } =
                certify_regular(&Kernel::default(), &s, 11.0, None).unwrap()
            else {
                panic!("t11 towards the centre folds");
            };
            assert!((largest - 10.0).abs() < 1e-9, "{largest}");
        }
    }

    /// The wall search's radii taken on a patch's whole grid at once are those taken point by
    /// point, on a plain and on a rational patch: 10 on the cylinder's inner side, and
    /// `10 (1 + x^2 / 100)^(3/2)` on the parabola's.
    #[test]
    fn walls_on_a_grid_are_the_walls_point_by_point() {
        for (s, side) in [
            (parabola(false), 1.0),
            (parabola(true), 1.0),
            (quarter_cylinder(), -1.0),
        ] {
            let ps = patches_in(&s, None).unwrap();
            let tables = wall_tables(ps.iter());
            for patch in &ps {
                let nets = Derivatives::of(patch);
                let grid = nets.bends_on(&tables).unwrap();
                for (row, &u) in grid.iter().zip(&wall_samples()) {
                    for (&got, &v) in row.iter().zip(&wall_samples()) {
                        let got = wall_of(got, side);
                        let x = patch.range[0] + u * (patch.range[1] - patch.range[0]);
                        let x = 20.0 * x - 10.0;
                        let want = if side < 0.0 {
                            10.0
                        } else {
                            10.0 * det::powf(1.0 + x * x / 100.0, 1.5)
                        };
                        assert!((got - want).abs() < 1e-9 * want, "{got} {want}");
                        assert!((got - nets.wall(side, u, v)).abs() < 1e-11 * want);
                    }
                }
                // the other side bends away
                assert!(wall_of(grid[4][4], -side).is_infinite());
            }
        }
    }

    /// The least radius' own point answers a fold only on the face, only where the distance passes
    /// the radius, and names what the whole search names.
    #[test]
    fn a_fold_at_the_least_radius_is_the_searchs() {
        let k = Kernel::default();
        for two in [false, true] {
            let s = parabola(two);
            let at = |d: f64| least_wall_at(&k, &s, d, None).unwrap().unwrap();
            let Some(Regularity::Folds { largest, at: named }) =
                fold_at_least_wall(&s, 11.0, None, at(11.0))
            else {
                panic!("an 11 offset folds at the apex, of radius 10");
            };
            assert!((largest - 10.0).abs() < 1e-9, "{largest}");
            let [x, y, _] = named.unwrap();
            assert!(x.abs() < 1e-3 && (y - 5.0).abs() < 1e-3, "{x} {y}");
            assert_eq!(
                Some(certify_regular(&k, &s, 11.0, None).unwrap()),
                fold_at_least_wall(&s, 11.0, None, at(11.0))
            );
            // the apex is off this part of the surface: nothing is said of it
            assert_eq!(
                fold_at_least_wall(&s, 11.0, Some(&FirstQuarter), at(11.0)),
                None
            );
            // under the radius, and away from the centre
            assert_eq!(fold_at_least_wall(&s, 9.5, None, at(9.5)), None);
            assert_eq!(fold_at_least_wall(&s, -11.0, None, at(-11.0)), None);
        }
    }

    /// A distance past both radii at the least radius' point turns the offset about there, which
    /// folds it as one past the lesser radius alone does. The bowl
    /// `z = x^2 / 4 + y^2 / 6` over `|x|, |y| <= 5` has the radii 2 and 3 at its middle, and offset
    /// by 4 towards their centres it is past both there.
    #[test]
    fn a_tip_past_both_radii_folds() {
        let k = Kernel::default();
        // (t - 1/2) 10 squared, by its Bernstein coefficients: 25, -25, 25
        let line = [(-5.0, 25.0), (0.0, -25.0), (5.0, 25.0)];
        let net = line
            .map(|(x, xx)| {
                line.map(|(y, yy)| CPoint::new(x, y, xx / 4.0 + yy / 6.0, NOW))
                    .to_vec()
            })
            .to_vec();
        let ends = || vec![0., 0., 0., 1., 1., 1.];
        let s = Nurb::new(net, 2, 2, ends(), ends()).unwrap();
        // S_u x S_v points up, to the centres
        let least = least_wall_at(&k, &s, 4.0, None).unwrap().unwrap();
        assert!((least.radius - 2.0).abs() < 1e-9, "{least:?}");
        let folds = fold_at_least_wall(&s, 4.0, None, least);
        assert_eq!(folds, Some(certify_regular(&k, &s, 4.0, None).unwrap()));
        assert!(matches!(folds, Some(Regularity::Folds { largest, .. }) if largest < 2.0 + 1e-9));
        // under both radii nothing folds, and between them the middle does
        let at = |d: f64| least_wall_at(&k, &s, d, None).unwrap().unwrap();
        assert_eq!(fold_at_least_wall(&s, 1.9, None, at(1.9)), None);
        assert!(fold_at_least_wall(&s, 2.5, None, at(2.5)).is_some());
    }

    /// The part `u <= 1/4` of a parameter box (x <= -5 on the parabola).
    struct FirstQuarter;

    impl FaceRegion for FirstQuarter {
        fn place(&self, range: [f64; 4], _: &Reach) -> Place {
            if range[1] <= 0.25 {
                Place::Inside
            } else if range[0] > 0.25 {
                Place::Outside
            } else {
                Place::Unknown
            }
        }
        fn contains(&self, u: f64, _: f64) -> bool {
            u <= 0.25
        }
    }

    /// #20961: a fold off the face says nothing of the face's offset. On the parabola
    /// `y = (100 - x^2) / 20` (x = 20u - 10) the radius of curvature is
    /// `10 (1 + x^2 / 100)^(3/2)`, 10 at the apex and `10 * 1.25^(3/2) = 13.975...` at
    /// x = -5, the least over `u <= 1/4`: there an 11 offset, which folds at the apex, is
    /// regular, and a 15 one folds, naming that radius.
    #[test]
    fn a_fold_off_the_face_is_not_the_faces() {
        let at_quarter = 10.0 * det::powf(1.25f64, 1.5);
        for two in [false, true] {
            let s = parabola(two);
            let k = Kernel::default();
            assert!(matches!(
                certify_regular(&k, &s, 11.0, None).unwrap(),
                Regularity::Folds { .. }
            ));
            assert_eq!(
                certify_regular_on(&k, &s, 11.0, None, &FirstQuarter, None).unwrap(),
                Regularity::Regular
            );
            let Regularity::Folds { largest, .. } =
                certify_regular_on(&k, &s, 15.0, None, &FirstQuarter, None).unwrap()
            else {
                panic!("a 15 offset folds on u <= 1/4");
            };
            assert!(
                (largest - at_quarter).abs() < 1e-9,
                "{largest} vs {at_quarter}"
            );
        }
    }

    /// The part `0.30 <= u <= 0.31` of a parameter box: no sample of the 9 x 9 grid of a
    /// patch over `[0, 1]` or `[0, 1/2]` falls on it.
    struct Sliver;

    impl FaceRegion for Sliver {
        fn place(&self, range: [f64; 4], _: &Reach) -> Place {
            if range[0] >= 0.30 && range[1] <= 0.31 {
                Place::Inside
            } else if range[1] < 0.30 || range[0] > 0.31 {
                Place::Outside
            } else {
                Place::Unknown
            }
        }
        fn contains(&self, u: f64, _: f64) -> bool {
            (0.30..=0.31).contains(&u)
        }
    }

    /// A face between the sizing's samples is still sized from the point where its fold was
    /// proved: on the parabola over `0.30 <= u <= 0.31` (x from -4 to -3.8) the radius of
    /// curvature `10 (1 + x^2 / 100)^(3/2)` is least at x = -3.8, `10 * 1.1444^(3/2)`, and a
    /// 15 offset folds there.
    #[test]
    fn a_sliver_between_the_samples_is_sized() {
        let least = 10.0 * det::powf(1.1444f64, 1.5);
        for two in [false, true] {
            let s = parabola(two);
            let Regularity::Folds { largest, .. } =
                certify_regular_on(&Kernel::default(), &s, 15.0, None, &Sliver, None).unwrap()
            else {
                panic!("a 15 offset folds on the sliver");
            };
            assert!((largest - least).abs() < 1e-9, "{largest} vs {least}");
        }
    }

    /// The quadratic profile `(0, 0), (400, 0), (800 - c, 0), (800, c), (800, 400), (800, 800),
    /// (760, 840), (700, 840)` in xy (uniform knots, six spans), ruled from `c = 300` at z = 0 to
    /// `c = 0` at z = 100: at z = 100 two control points coincide and the profile comes to a
    /// corner, so the bend at `u = 1/3` tightens to no radius at all towards that end (a hull's
    /// chine whose rows of control points meet at its end). Its NURB normal points out of the
    /// bend, so an offset by -5 folds near the corner. Sampled 9 x 9 per patch, no sample sees
    /// the bend tighter than 10 (the one at the corner has no normal), and the radius named was
    /// once the least sample, 10.26 at `u = 1/6`, more than the 5 asked: a size that cannot be
    /// the largest wall. The size named is now less than 5, found from the fold, and the fold's
    /// point lies on the bend, near (800 - c / 2, c / 2) for some `c` between 0 and 300.
    #[test]
    fn a_bend_that_tightens_between_the_samples_names_a_wall_less_than_the_distance() {
        let profile = |c: f64| {
            [
                (0.0, 0.0),
                (400.0, 0.0),
                (800.0 - c, 0.0),
                (800.0, c),
                (800.0, 400.0),
                (800.0, 800.0),
                (760.0, 840.0),
                (700.0, 840.0),
            ]
        };
        let net = profile(300.0)
            .iter()
            .zip(profile(0.0).iter())
            .map(|(&(x0, y0), &(x1, y1))| {
                vec![
                    CPoint::new(x0, y0, 0.0, NOW),
                    CPoint::new(x1, y1, 100.0, NOW),
                ]
            })
            .collect();
        let u = vec![
            0.,
            0.,
            0.,
            1. / 6.,
            2. / 6.,
            3. / 6.,
            4. / 6.,
            5. / 6.,
            1.,
            1.,
            1.,
        ];
        let s = Nurb::new(net, 2, 1, u, vec![0., 0., 1., 1.]).unwrap();
        let k = Kernel::default();
        let Regularity::Folds { largest, at } = certify_regular(&k, &s, -5.0, None).unwrap() else {
            panic!("a -5 offset folds where the bend tightens");
        };
        assert!(largest < 5.0, "{largest}");
        let Some([x, y, z]) = at else {
            panic!("the fold's point is named");
        };
        // near the bend, far from (450, 0, 0), where the least sample was
        assert!(
            x > 600.0 && x <= 800.0 + 1e-6 && y > -1e-6 && y < 200.0 && (0.0..=100.0).contains(&z),
            "{x} {y} {z}"
        );
        // on whichever side, a fold never names a wall as thick as the distance
        for d in [-5.0, 5.0, -0.5, 0.5] {
            if let Regularity::Folds { largest, .. } = certify_regular(&k, &s, d, None).unwrap() {
                assert!(largest < d.abs(), "{d}: {largest}");
            }
        }
    }

    /// A flat patch (z = 0) whose top row leaves its corner along its side, so the normal
    /// vanishes there: no curvature to size a wall by, whichever side, and no proof.
    #[test]
    fn a_flat_patch_tangent_at_a_corner_names_no_wall() {
        let pts = [
            [(0.0, 0.0), (0.0, 10.0)],
            [(5.0, 0.0), (0.0, 15.0)],
            [(10.0, 0.0), (5.0, 15.0)],
        ];
        let net = pts
            .iter()
            .map(|row| {
                row.iter()
                    .map(|&(x, y)| CPoint::new(x, y, 0.0, NOW))
                    .collect()
            })
            .collect();
        let s = Nurb::new(
            net,
            2,
            1,
            vec![0., 0., 0., 1., 1., 1.],
            vec![0., 0., 1., 1.],
        )
        .unwrap();
        for d in [1.0, -1.0] {
            assert_eq!(
                certify_regular(&Kernel::default(), &s, d, None).unwrap(),
                Regularity::NotCertified
            );
        }
    }

    #[test]
    fn rational_cylinder_folds_inside_its_radius() {
        let s = quarter_cylinder();
        assert_eq!(
            certify_regular(&Kernel::default(), &s, -9.0, None).unwrap(),
            Regularity::Regular
        );
        let Regularity::Folds { largest, .. } =
            certify_regular(&Kernel::default(), &s, -10.5, None).unwrap()
        else {
            panic!("an inset past the radius folds");
        };
        assert!((largest - 10.0).abs() < 1e-9, "{largest}");
    }

    /// #13685: inset by exactly its radius the cylinder's offset collapses onto its axis,
    /// `Q = 0` everywhere, and its patches' middles evaluate `Q` a few ulps either side of 0.
    /// A middle below 0 by rounding is no fold: no fold is proved, the budget runs out, and
    /// the answer is not certified, never a fold naming a size (goldens
    /// `member_cylinder_extend_inset_at_radius` measured `Q = -1.1e-13` there).
    #[test]
    fn a_cylinder_inset_by_its_radius_is_not_certified_never_a_fold() {
        let s = quarter_cylinder();
        assert_eq!(
            certify_regular(&Kernel::default(), &s, -10.0, None).unwrap(),
            Regularity::NotCertified
        );
    }

    /// The fold witness: on the quarter cylinder (radius 10, its NURB normal outward), an
    /// inset past the radius is proved to fold at any point, one by exactly the radius
    /// (`det(I - d W) = 0`) is not, nor is one short of it.
    #[test]
    fn a_fold_is_proved_only_past_the_radius() {
        let net = witness_net(&quarter_cylinder()).unwrap();
        for (u, v) in [(0.5, 0.5), (0.1, 0.9), (0.9, 0.2)] {
            assert!(proved_fold(&net, -10.5, u, v), "{u} {v}");
            assert!(!proved_fold(&net, -10.0, u, v), "{u} {v}");
            assert!(!proved_fold(&net, -9.5, u, v), "{u} {v}");
            assert!(!proved_fold(&net, 10.5, u, v), "{u} {v}");
        }
    }

    /// The quarter cylinder's homogeneous net degree-elevated to (`p`, `q`) (each step
    /// `Q_i = i/(n+1) P_(i-1) + (1 - i/(n+1)) P_i` on the weighted points): the same
    /// surface, of a G2 round's degrees.
    fn elevated_quarter_cylinder(p: usize, q: usize) -> Nurb {
        let lerp = |a: CPoint, b: CPoint, t: f64| {
            CPoint::new(
                a.x * t + b.x * (1.0 - t),
                a.y * t + b.y * (1.0 - t),
                a.z * t + b.z * (1.0 - t),
                a.w * t + b.w * (1.0 - t),
            )
        };
        let elevate = |row: &[CPoint]| -> Vec<CPoint> {
            let n = row.len() - 1;
            let mut out = vec![row[0]];
            for i in 1..=n {
                let t = i as f64 / (n + 1) as f64;
                out.push(lerp(row[i - 1], row[i], t));
            }
            out.push(row[n]);
            out
        };
        let base = quarter_cylinder();
        let mut net: Vec<Vec<CPoint>> = base.cpts();
        while net.len() < p + 1 {
            let columns: Vec<Vec<CPoint>> = (0..net[0].len())
                .map(|j| elevate(&net.iter().map(|r| r[j]).collect::<Vec<_>>()))
                .collect();
            net = (0..columns[0].len())
                .map(|i| columns.iter().map(|c| c[i]).collect())
                .collect();
        }
        while net[0].len() < q + 1 {
            net = net.iter().map(|r| elevate(r)).collect();
        }
        let knots = |d: usize| {
            let mut k = vec![0.0; d + 1];
            k.extend(vec![1.0; d + 1]);
            k
        };
        Nurb::new(net, p, q, knots(p), knots(q)).unwrap()
    }

    /// #2487: a rational patch of a G2 round's degrees (septic across, cubic along: the
    /// quarter cylinder elevated) is certified regular outside its radius and folds inside
    /// it at that radius. Its regularity form `Q` is of degree 112 across, past the
    /// Bernstein forms' cap, which refused it (and with it the offset of every body with a
    /// G2 round, status 1001); with `w` divided out it is of degree 80.
    #[test]
    fn a_septic_rational_patch_is_certified_as_its_cylinder() {
        let s = elevated_quarter_cylinder(7, 3);
        let k = Kernel::default();
        assert_eq!(
            certify_regular(&k, &s, 2.0, None).unwrap(),
            Regularity::Regular
        );
        assert_eq!(
            certify_regular(&k, &s, -9.0, None).unwrap(),
            Regularity::Regular
        );
        let Regularity::Folds { largest, .. } = certify_regular(&k, &s, -10.5, None).unwrap()
        else {
            panic!("an inset past the radius folds");
        };
        assert!((largest - 10.0).abs() < 1e-9, "{largest}");
    }

    /// A patch whose margin lies inside its forms' counted rounding is not certified, and
    /// one whose margin is past it is: `q0` and `q1` constant 1 and `X` just below 1, so
    /// `Q = 1 - X` is positive as computed in both. A form with a NaN coefficient (an
    /// overflow, which the coefficients' extremes pass over) or an infinite bound
    /// certifies nothing.
    #[test]
    fn a_margin_inside_the_counted_rounding_is_not_certified() {
        let b = Binomials::new();
        let form = |x: f64, err: f64| Bounded {
            f: Bernstein2::constant(x),
            err,
        };
        let forms = |margin: f64, err: f64| RegularityForms {
            q0: form(1.0, err),
            q1: form(1.0, 0.0),
            x2: form((1.0 - margin) * (1.0 - margin), 0.0),
            pole_factored: false,
            trace: None,
        };
        assert!(!forms(1e-12, 1e-10).certified(&b).unwrap());
        assert!(forms(1e-8, 1e-10).certified(&b).unwrap());
        assert!(!forms(1e-8, f64::INFINITY).certified(&b).unwrap());
        let mut overflowed = forms(1e-8, 0.0);
        overflowed.q0 = Bounded {
            f: Bernstein2::new(1, 0, vec![1.0, f64::NAN]).unwrap(),
            err: 0.0,
        };
        assert!(!overflowed.certified(&b).unwrap());
    }

    /// The regularity forms are built in the patch's own frame, so their counted rounding
    /// follows the patch's size, not its distance from the origin: the quarter cylinder
    /// (radius 10) moved 10^12 from the origin certifies as it does at the origin, regular
    /// inset to 9.5 and outset, not certified inset by its radius (`Q = 0` everywhere), a
    /// fold past it.
    #[test]
    fn a_cylinder_far_from_the_origin_is_certified_as_at_the_origin() {
        let k = Kernel::default();
        for (s, far) in [
            (quarter_cylinder(), false),
            (quarter_cylinder_at(1e12, -1e12), true),
        ] {
            for d in [-5.0, -9.0, -9.5, 5.0] {
                assert_eq!(
                    certify_regular(&k, &s, d, None).unwrap(),
                    Regularity::Regular,
                    "{d} {far}"
                );
            }
            assert_eq!(
                certify_regular(&k, &s, -10.0, None).unwrap(),
                Regularity::NotCertified,
                "{far}"
            );
            let Regularity::Folds { largest, .. } = certify_regular(&k, &s, -10.5, None).unwrap()
            else {
                panic!("an inset past the radius folds ({far})");
            };
            assert!((largest - 10.0).abs() < 1e-3, "{largest} {far}");
        }
    }

    /// The ellipse with semi-axes 0.2 and 0.12 about `(ox, oy)`, rational quadratic in four
    /// quarter spans (`u` in `[0, 4]`, knots at 1, 2, 3, counter-clockwise from `(0.2, 0)`),
    /// extruded 20 along z (`v` in `[0, 1]`); normal outward. Its least radius of curvature is
    /// `0.12^2 / 0.2 = 0.072`, at the ends of the long axis (`u` = 0, 2, 4).
    fn extruded_ellipse_at(ox: f64, oy: f64) -> Nurb {
        extruded_halves_at(ox, oy, 0.2)
    }

    /// [`extruded_ellipse_at`] with the half on the positive x side (the first and last
    /// quarters) a quarter ellipse of semi-axes `right` and 0.12: its radius at `u` = 0 and 4
    /// is `0.12^2 / right`, and the left half's quarters keep theirs.
    fn extruded_halves_at(ox: f64, oy: f64, right: f64) -> Nurb {
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let (a, b) = (0.2, 0.12);
        let net = [
            (right, 0.0, 1.0),
            (right, b, c),
            (0.0, b, 1.0),
            (-a, b, c),
            (-a, 0.0, 1.0),
            (-a, -b, c),
            (0.0, -b, 1.0),
            (right, -b, c),
            (right, 0.0, 1.0),
        ]
        .iter()
        .map(|&(x, y, w)| {
            let (x, y) = (x + ox, y + oy);
            vec![
                CPoint::new(x * w, y * w, 0.0, w),
                CPoint::new(x * w, y * w, 20.0 * w, w),
            ]
        })
        .collect();
        let u = vec![0., 0., 0., 1., 1., 2., 2., 3., 3., 4., 4., 4.];
        Nurb::new(net, 2, 1, u, vec![0., 0., 1., 1.]).unwrap()
    }

    /// #34654: a face on the second quarter of [`extruded_ellipse_at`] has its parameter box
    /// padded past both knots, as the STEP reader pads a face's box (`1e-6 (1 + width)`), so
    /// the box holds a sliver 2e-6 wide of each neighbouring span. The wall search and the
    /// regularity proof read the slivers from their whole spans, so the face's least radius
    /// is the ellipse's 0.072 and an inset short of it is proved regular, far from the origin
    /// as at it; past it, the inset folds and names that radius. A neighbouring span's part
    /// outside the box does not count: with the first quarter's radius down to 0.048, the
    /// box's least stays 0.072. (A sliver's net restricted to it is as wide as the rounding
    /// of its coordinates: it read 0.0719983 at the origin and 0.0584 at 10,000 from it, where
    /// the insets by 0.06 and 0.0719 were not proved.)
    #[test]
    fn an_ellipse_boxed_past_its_knots_keeps_its_least_radius_far_from_the_origin() {
        let k = Kernel::default();
        let pad = 1e-6 * (1.0 + 1.0) + 1e-9 * 2.0;
        let uv_box = Some([1.0 - pad, 2.0 + pad, 0.0, 1.0]);
        let small_box = Some([1.9 - 0.5e-5, 1.9 + 0.5e-5, 0.25, 0.75]);
        let origin_small_least = least_wall(&k, &extruded_ellipse_at(0.0, 0.0), -0.04, small_box)
            .unwrap()
            .unwrap();
        for (ox, oy) in [(0.0, 0.0), (3000.0, -3000.0), (1e4, -1e4)] {
            let s = extruded_ellipse_at(ox, oy);
            for d in [-0.02, -0.04, -0.06, -0.0719] {
                let least = least_wall(&k, &s, d, uv_box).unwrap().unwrap();
                assert!((least - 0.072).abs() < 1e-9, "{least} {d} at {ox}");
                assert_eq!(
                    certify_regular(&k, &s, d, uv_box).unwrap(),
                    Regularity::Regular,
                    "{d} at {ox}"
                );
            }
            for d in [-0.0721, -0.0725] {
                let Regularity::Folds { largest, .. } = certify_regular(&k, &s, d, uv_box).unwrap()
                else {
                    panic!("an inset past the least radius folds ({d} at {ox})");
                };
                assert!((largest - 0.072).abs() < 1e-9, "{largest} {d} at {ox}");
            }
            // a box 1e-5 of the span wide, well inside it, reads the same least radius here as
            // at the origin, and the same verdicts; built from a net restricted to the box first
            // it read 0.0776 here for 0.0761
            let small_least = least_wall(&k, &s, -0.04, small_box).unwrap().unwrap();
            assert!(
                (small_least - origin_small_least).abs() < 1e-9,
                "{small_least} at {ox}"
            );
            for d in [-0.02, -0.04, -0.06, -0.0719] {
                assert_eq!(
                    certify_regular(&k, &s, d, small_box).unwrap(),
                    Regularity::Regular,
                    "{d} in the small box at {ox}"
                );
            }
            // the box's own part of a neighbouring span counts, not the whole span: with the
            // first quarter's radius at u = 0 down to 0.048, the box still holds 0.072 at its
            // least, and an inset of 0.06 is proved regular
            let s = extruded_halves_at(ox, oy, 0.3);
            assert!((least_wall(&k, &s, -0.06, None).unwrap().unwrap() - 0.048).abs() < 1e-9);
            let least = least_wall_at(&k, &s, -0.06, uv_box).unwrap().unwrap();
            assert!((least.radius - 0.072).abs() < 1e-9, "{least:?} at {ox}");
            assert!((least.at[0] - 2.0).abs() <= pad, "{least:?} at {ox}");
            assert_eq!(
                certify_regular(&k, &s, -0.06, uv_box).unwrap(),
                Regularity::Regular,
                "at {ox}"
            );
        }
    }

    /// The wall search reads the box, not the few ulps past it that the proof's forms reach. On
    /// `S(u, v) = (u / h, u^2 / (2 h^2), v)` with `h = 2^-52` the radius of curvature is
    /// `(1 + (u / h)^2)^(3/2)`: 1 at u = 0 and `2^(3/2)` at u = h, the least over the box
    /// `[h, 2h]`. The proof's forms reach 16 ulps of the span past the box, down to u = 0,
    /// where a search over them read the radius 1 and named it at u = h.
    #[test]
    fn a_narrow_box_reads_its_least_radius_on_itself_not_past_it() {
        let h = f64::EPSILON;
        let net = [(0.0, 0.0), (0.5 / h, 0.0), (1.0 / h, 0.5 / (h * h))]
            .iter()
            .map(|&(x, y)| vec![CPoint::new(x, y, 0.0, NOW), CPoint::new(x, y, 1.0, NOW)])
            .collect();
        let s = Nurb::new(
            net,
            2,
            1,
            vec![0., 0., 0., 1., 1., 1.],
            vec![0., 0., 1., 1.],
        )
        .unwrap();
        let k = Kernel::default();
        let want = det::powf(2.0f64, 1.5);
        let least = least_wall_at(&k, &s, -0.5, Some([h, 2.0 * h, 0.0, 1.0]))
            .unwrap()
            .unwrap();
        assert!((least.radius - want).abs() < 1e-9, "{least:?}");
        assert!(least.at[0] >= h && least.at[0] <= 2.0 * h, "{least:?}");
    }

    /// The proof's forms are restricted a few ulps past the box, and each split halves the
    /// forms' domain and the box apart: every part's box, placed with [`Piece::slack`], holds
    /// its forms' whole domain, so a part dropped off the face drops no forms that hold a point
    /// of it. Boxes inside the span and at its end (where `within` is clipped to it), every
    /// part down to eight splits.
    #[test]
    fn every_part_of_a_boxed_span_is_placed_with_its_forms_domain() {
        let s = parabola(false);
        for uv_box in [
            [0.25, 0.75, 0.0, 1.0],
            [0.0, 0.3, 0.0, 1.0],
            [0.1, 0.1 + 1e-6, 0.0, 1.0],
        ] {
            let pieces = patches_in(&s, Some(uv_box)).unwrap();
            let [piece] = pieces.as_slice() else {
                panic!("one span");
            };
            let within = piece.within.unwrap();
            let slack = piece.slack();
            // (the part's box, its forms' domain), the span being [0, 1] in both
            let mut parts = vec![([piece.range[0], piece.range[1]], [within[0], within[1]])];
            for _ in 0..8 {
                let mut next = Vec::new();
                for ([u0, u1], [s0, s1]) in parts {
                    let p = placed([u0, u1, 0.0, 1.0], slack);
                    assert!(p[0] <= s0 && s1 <= p[1], "{u0} {u1} {s0} {s1} {p:?}");
                    let (um, sm) = (0.5 * (u0 + u1), 0.5 * (s0 + s1));
                    next.push(([u0, um], [s0, sm]));
                    next.push(([um, u1], [sm, s1]));
                }
                parts = next;
            }
        }
    }

    /// 32 of the 472 spans of the round from #18557: a 0.28 round along the top edge of an
    /// extruded spline outline, rational of degree 3 along the edge and 2 across, written
    /// out as its Bezier patches (`tests/data/issue_18557_spline_round_spans.json`).
    fn spline_round_spans() -> Nurb {
        let data: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/data/issue_18557_spline_round_spans.json"
        )))
        .unwrap();
        let floats = |v: &serde_json::Value| -> Vec<f64> {
            v.as_array()
                .unwrap()
                .iter()
                .map(|x| x.as_f64().unwrap())
                .collect()
        };
        let net = data["net"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                row.as_array()
                    .unwrap()
                    .iter()
                    .map(|c| match floats(c)[..] {
                        [x, y, z, w] => CPoint::new(x, y, z, w),
                        _ => panic!("a control point is x, y, z, w"),
                    })
                    .collect()
            })
            .collect();
        let degree = |key: &str| usize::try_from(data[key].as_u64().unwrap()).unwrap();
        Nurb::new(
            net,
            degree("p"),
            degree("q"),
            floats(&data["u"]),
            floats(&data["v"]),
        )
        .unwrap()
    }

    /// #18557: a shell 0.24 thick insets the 0.28 round by 86 % of its radius. The offset
    /// is regular, `det(I - d W)` about 1 - 0.24 / 0.28 = 0.14 across the round, and is
    /// certified within the patch budget; bounding `q0` and `X q1` apart took about 790
    /// patches for each of these 32 and ran out of it. Inset by its radius it is not
    /// certified (the offset collapses onto the round's spine), and past it the offset
    /// folds, naming the round's radius 0.28, to the net's approximation of the round.
    #[test]
    fn a_round_inset_close_to_its_radius_is_certified_within_the_budget() {
        let s = spline_round_spans();
        let k = Kernel::default();
        for d in [-0.24, -0.2, -0.1] {
            assert_eq!(
                certify_regular(&k, &s, d, None).unwrap(),
                Regularity::Regular,
                "{d}"
            );
        }
        assert_ne!(
            certify_regular(&k, &s, -0.28, None).unwrap(),
            Regularity::Regular
        );
        let Regularity::Folds { largest, .. } = certify_regular(&k, &s, -0.3, None).unwrap() else {
            panic!("an inset past the round's radius folds");
        };
        assert!((largest - 0.28).abs() < 1e-5, "{largest}");
    }

    /// The form restricted to `[u0, u1] x [v0, v1]` (a half or a quarter of the square) by
    /// [`Bernstein2::restrict`], its error bound raised by the rounding of one de Casteljau
    /// split per halved parameter, u first, each on the coefficients it splits.
    fn restricted_form(f: &Bounded, [u0, u1, v0, v1]: [f64; 4]) -> Bounded {
        let (du, dv) = f.f.degrees();
        let mut err = f.err;
        let mut parent = f.f.clone();
        if u1 - u0 < 1.0 {
            err = rounded_up(err + gamma(du) * parent.max_abs_coefficient());
            parent = f.f.restrict(u0, u1, 0.0, 1.0);
        }
        if v1 - v0 < 1.0 {
            err = rounded_up(err + gamma(dv) * parent.max_abs_coefficient());
        }
        Bounded {
            f: f.f.restrict(u0, u1, v0, v1),
            err,
        }
    }

    /// The forms restricted to `[u0, u1] x [v0, v1]`, each form by [`restricted_form`] on its
    /// own: the reference the split pieces are compared with.
    fn restricted(f: &ErrorForms, piece: [f64; 4]) -> ErrorForms {
        ErrorForms {
            e: restricted_form(&f.e, piece),
            t: restricted_form(&f.t, piece),
            x2: restricted_form(&f.x2, piece),
            side: restricted_form(&f.side, piece),
            w: f.w.as_ref().map(|w| restricted_form(w, piece)),
        }
    }

    /// The bounds after splitting into quarters, after halving in u and after halving in v,
    /// as the certificate first took them: each piece restricted from the whole patch.
    fn split_bounds_by_restriction(f: &ErrorForms, d: f64) -> [f64; 3] {
        let worst = |pieces: &[[f64; 4]]| {
            pieces
                .iter()
                .map(|&piece| restricted(f, piece).bound(d))
                .fold(0.0, f64::max)
        };
        [
            worst(&[
                [0.0, 0.5, 0.0, 0.5],
                [0.5, 1.0, 0.0, 0.5],
                [0.0, 0.5, 0.5, 1.0],
                [0.5, 1.0, 0.5, 1.0],
            ]),
            worst(&[[0.0, 0.5, 0.0, 1.0], [0.5, 1.0, 0.0, 1.0]]),
            worst(&[[0.0, 1.0, 0.0, 0.5], [0.0, 1.0, 0.5, 1.0]]),
        ]
    }

    /// [`patch_bound`] as first written, on the bounds by restriction.
    fn patch_bound_by_restriction(
        f: &ErrorForms,
        d: f64,
        tol: f64,
        mid: (f64, f64),
    ) -> (f64, [Option<f64>; 2]) {
        let mut bound = f.bound(d);
        let mut splits = [None, None];
        if bound > tol {
            let [quarters, by_u, by_v] = split_bounds_by_restriction(f, d);
            bound = bound.min(quarters);
            if bound > tol {
                if by_u <= by_v {
                    splits[0] = Some(mid.0);
                } else {
                    splits[1] = Some(mid.1);
                }
                if !by_u.is_finite() && !by_v.is_finite() {
                    splits = [Some(mid.0), Some(mid.1)];
                }
            }
        }
        (bound, splits)
    }

    /// The bits of a patch's bound and splits, so NaN and the sign of zero compare too.
    fn bits((bound, splits): (f64, [Option<f64>; 2])) -> (u64, [Option<u64>; 2]) {
        (bound.to_bits(), splits.map(|s| s.map(f64::to_bits)))
    }

    /// The distance of the net `g` from the offset of `s` by `d`, at the base's own
    /// parameters, as [`offset_net_bound`] first proved it: on each patch the smaller of the
    /// patch's bound and its quarters' by restriction. On every patch on the way, the patch's
    /// [`patch_bound`] at `tol` (and at 0, so every patch splits) is checked against the one
    /// by restriction, bit for bit.
    fn net_bound_by_restriction(s: &Nurb, g: &Nurb, d: f64, tol: f64) -> f64 {
        let b = Binomials::new();
        let (ub, vb, ps) = patches(s).unwrap();
        let (gub, _) = breakpoints(g.u_knots(), DEGREE).unwrap();
        let (gvb, _) = breakpoints(g.v_knots(), DEGREE).unwrap();
        let mut worst: f64 = 0.0;
        for (iu, row) in offset_patches(g).unwrap().iter().enumerate() {
            for (iv, gpatch) in row.iter().enumerate() {
                let range = [gub[iu], gub[iu + 1], gvb[iv], gvb[iv + 1]];
                let mid = (0.5 * (range[0] + range[1]), 0.5 * (range[2] + range[3]));
                let spatch = &ps[span_of(&ub, mid.0)][span_of(&vb, mid.1)];
                let forms = error_forms_for_patch(spatch, range, gpatch, d, &b).unwrap();
                for at in [tol, 0.0] {
                    assert_eq!(
                        bits(patch_bound(spatch, range, gpatch, d, at, &b, mid).unwrap()),
                        bits(patch_bound_by_restriction(&forms, d, at, mid)),
                        "patch ({iu}, {iv}) at {at}"
                    );
                }
                let [quarters, _, _] = split_bounds_by_restriction(&forms, d);
                worst = worst.max(forms.bound(d).min(quarters));
            }
        }
        worst
    }

    /// #24991: a patch's quarters and halves are split from the patch once (at 1/2 in u, each
    /// half then at 1/2 in v), not restricted from it one by one, and bound bit for bit as the
    /// restricted ones did: the proved distance of a net from its offset (`offset_net_bound`,
    /// which a moved body's record proves again for each offset face) and each patch's bound
    /// and splits while the offset is built. Checked on the offsets of the parabola (one span
    /// and two), the rational quarter cylinder inset and outset, and 32 spans of the 0.28 round
    /// on a spline outline that the issue's 0.24 shell insets.
    #[test]
    fn split_quarters_and_halves_bound_as_the_restricted_pieces() {
        let k = Kernel::default();
        let identity = [(0.0, 1.0), (0.0, 1.0)];
        for (name, s, d, tol) in [
            ("parabola", parabola(false), 2.0, 1e-7),
            ("parabola, two spans", parabola(true), -3.0, 1e-7),
            ("quarter cylinder, inset", quarter_cylinder(), -5.0, 1e-7),
            ("quarter cylinder, outset", quarter_cylinder(), 5.0, 1e-7),
            (
                "#18557 round, inset 0.24",
                spline_round_spans(),
                -0.24,
                1e-6,
            ),
        ] {
            let g = certified_offset(&k, &s, d, tol).unwrap().surface;
            let reference = net_bound_by_restriction(&s, &g, d, tol);
            let proved = offset_net_bound(&k, &s, &g, identity, d).unwrap();
            assert!(
                reference.is_finite() && reference > 0.0,
                "{name}: {reference}"
            );
            assert_eq!(
                proved.to_bits(),
                reference.to_bits(),
                "{name}: {proved} vs {reference}"
            );
        }
    }

    /// The bound a certified sheet's record states is taken from the construction's last round
    /// (`record_bound`), not proved again on the sheet: it is the value the record's writer and
    /// reader prove (`sheet_bound`, `offset_net_bound` at the identity map), bit for bit, on the
    /// parabola (one span and two), the rational quarter cylinder inset and outset, the #18557
    /// round's 32 spans inset 0.24, and the parabola extended past its end (a joint at
    /// multiplicity p).
    #[test]
    fn a_certified_sheets_record_bound_is_the_one_its_record_proves() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::surface::offset_definition::sheet_bound;
        use crate::surface::surface::Surface;
        let k = Kernel::default();
        let extended = extended_net(
            &parabola(false),
            crate::surface::extend::Continuity::Natural,
            6.0,
        );
        for (name, s, d, tol) in [
            ("parabola", parabola(false), 2.0, 1e-7),
            ("parabola, two spans", parabola(true), -3.0, 1e-7),
            ("quarter cylinder, inset", quarter_cylinder(), -5.0, 1e-7),
            ("quarter cylinder, outset", quarter_cylinder(), 5.0, 1e-7),
            (
                "#18557 round, inset 0.24",
                spline_round_spans(),
                -0.24,
                1e-6,
            ),
            ("parabola extended", extended, 2.0, 1e-7),
        ] {
            let made = certified_offset(&k, &s, d, tol).unwrap();
            let base = Surface::from(BSplineSurface::from_nurb(s, false));
            let net = BSplineSurface::from_nurb(made.surface.clone(), false);
            let proved = sheet_bound(&k, &base, &net, d).unwrap();
            let taken = made
                .record_bound
                .unwrap_or_else(|| panic!("{name}: no record bound"));
            assert_eq!(
                taken.to_bits(),
                proved.to_bits(),
                "{name}: {taken} vs {proved}"
            );
        }
        // a sampled net states its sampled bound: no record bound is taken from it
        let (sampled, was) = sampled_offset(&k, &parabola(false), 2.0, 1e-7).unwrap();
        assert!(!was || sampled.record_bound.is_none());
    }

    /// solidcore#3551: a sheet's net read back with a weight of exactly one on every point is
    /// the polynomial net it was built as, so its proof is found, not run again; a net with
    /// another weight is not that net: a rational net (#28775), proved as itself and kept under
    /// its own key.
    #[test]
    fn a_net_read_back_with_unit_weights_finds_its_proof() {
        use crate::geom::certificates::lock;
        let k = Kernel::default();
        let identity = [(0.0, 1.0), (0.0, 1.0)];
        let s = parabola(false);
        let d = 2.0;
        let g = certified_offset(&k, &s, d, 1e-7).unwrap().surface;
        let weighted = |w: &dyn Fn(usize) -> f64| {
            let rows = g
                .cpts()
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    row.iter()
                        .map(|c| CPoint::new(c.x, c.y, c.z, w(i)))
                        .collect()
                })
                .collect();
            Nurb::new(
                rows,
                g.p(),
                g.q(),
                g.u_knots().to_vec(),
                g.v_knots().to_vec(),
            )
            .unwrap()
        };
        let built = offset_net_bound(&k, &s, &g, identity, d).unwrap();
        let (hits, proofs) = lock(&k).counts();
        let read_back = offset_net_bound(&k, &s, &weighted(&|_| 1.0), identity, d).unwrap();
        assert_eq!(read_back.to_bits(), built.to_bits());
        assert_eq!(lock(&k).counts(), (hits + 1, proofs));
        let other = weighted(&|i| if i == 0 { 0.5 } else { 1.0 });
        let other_bound = offset_net_bound(&k, &s, &other, identity, d).unwrap();
        assert_ne!(other_bound.to_bits(), built.to_bits());
        assert_eq!(lock(&k).counts(), (hits + 1, proofs + 1));
    }

    /// #28775 (review): a rational net whose weights are so small that their squares underflow
    /// (`2^-600`, `2^-599`) or so large that they overflow (`2^512`, `2^513`) is never read as
    /// a zero bound. Underflow left its error forms dividing `0 / 0`; overflow left `inf - inf`,
    /// a NaN coefficient that the coefficients' extremes pass over. Either read as a zero bound
    /// accepted a net a whole unit off the offset. (#28777 review) The patches' weights are
    /// scaled by a power of two into `[1, 2)`, exactly, so these nets are measured bit for bit
    /// as the same nets with weights `1/2` and `1` are (weights that move the plane's points
    /// along it, a shift the bound holds; a unit at least for the net a unit off). A net `0.001` below the
    /// offset with weights `2^-537 (1 + 2^-50 i / 3)`, whose gap's square underflowed to zero
    /// and read as a zero bound before (the weights were not one, so they were not divided
    /// out), is measured at its gap's `2 * 0.001 - 0.001^2`.
    #[test]
    fn a_net_whose_weights_underflow_or_overflow_is_measured_at_its_gap() {
        let k = Kernel::default();
        let identity = [(0.0, 1.0), (0.0, 1.0)];
        // the unit square as a bicubic net, its points a third apart, at height `z`
        let square = |z: f64, w: &dyn Fn(usize) -> f64| {
            let rows = (0..4)
                .map(|i| {
                    (0..4)
                        .map(|j| {
                            let (x, y, wi) = (i as f64 / 3.0, f64::from(j) / 3.0, w(i));
                            if wi == NOW {
                                CPoint::new(x, y, z, NOW)
                            } else {
                                CPoint::new(x * wi, y * wi, z * wi, wi)
                            }
                        })
                        .collect()
                })
                .collect();
            let knots = vec![0., 0., 0., 0., 1., 1., 1., 1.];
            Nurb::new(rows, 3, 3, knots.clone(), knots).unwrap()
        };
        let s = square(0.0, &|_| NOW);
        let halves = |i: usize| if i % 2 == 1 { 1.0 } else { 0.5 };
        for z in [1.0, 2.0] {
            let reference = offset_net_bound(&k, &s, &square(z, &halves), identity, 1.0).unwrap();
            assert!(reference.is_finite(), "z = {z}: bound {reference}");
            if z == 2.0 {
                assert!(reference >= 1.0, "z = 2: bound {reference}");
            }
            for e in [-600, 512] {
                let weight = |i: usize| det::powi(2f64, e + i32::from(i % 2 == 1));
                let bound = offset_net_bound(&k, &s, &square(z, &weight), identity, 1.0).unwrap();
                assert_eq!(
                    bound.to_bits(),
                    reference.to_bits(),
                    "2^{e}, z = {z}: {bound}"
                );
            }
        }
        let tiny = |i: usize| det::powi(2f64, -537) * (1.0 + det::powi(2f64, -50) * i as f64 / 3.0);
        let below = offset_net_bound(&k, &s, &square(0.999, &tiny), identity, 1.0).unwrap();
        let gap = 2.0 * 0.001 - 0.001 * 0.001;
        assert!((below - gap).abs() < 1e-9, "bound {below}, gap {gap}");
    }

    /// #28775 (review): a form with a NaN coefficient bounds nothing. `f64::max` drops the NaN,
    /// so `e = (NaN, 0, 0, 0)` read as zero left the bound to `T` alone: `0.25 + 0.0625 / 1`
    /// with these forms. An infinite coefficient is refused the same way.
    #[test]
    fn error_forms_with_a_coefficient_not_finite_bound_nothing() {
        let bilinear = |c: [f64; 4]| Bounded::exact(Bernstein2::new(1, 1, c.to_vec()).unwrap());
        let forms = |e: f64, w: f64| ErrorForms {
            e: bilinear([e, 0.0, 0.0, 0.0]),
            t: bilinear([0.0625; 4]),
            x2: bilinear([1.0; 4]),
            side: bilinear([1.0; 4]),
            w: Some(bilinear([1.0, 1.0, 1.0, w])),
        };
        // `0.3125`, raised by the bound's own rounding (#28777 review)
        let exact = forms(0.0, 1.0).bound(1.0);
        assert!(
            (0.3125..=0.3125 * (1.0 + 1e-14)).contains(&exact),
            "{exact}"
        );
        for (e, w) in [
            (f64::NAN, 1.0),
            (f64::INFINITY, 1.0),
            (0.0, f64::NAN),
            (0.0, f64::INFINITY),
        ] {
            assert_eq!(forms(e, w).bound(1.0), f64::INFINITY, "e = {e}, w = {w}");
        }
        // finite forms whose weights square past the range: `w² = inf` would read e and T as 0
        for w in [det::powi(2.0, 600), det::powi(2.0, -600)] {
            let wide = ErrorForms {
                w: Some(bilinear([w; 4])),
                ..forms(0.25, 1.0)
            };
            assert_eq!(wide.bound(1.0), f64::INFINITY, "w = {w}");
        }
    }

    /// A certificate is a maximum of per-patch minima. Once a patch establishes
    /// 4, the following whole-patch bounds of 3 cannot affect it, whatever their
    /// quarter bounds. Count subdivisions rather than measuring wall-clock time.
    #[test]
    fn offset_certificate_skips_quarters_below_the_running_maximum() {
        let mut worst = 0.0;
        let mut reference: f64 = 0.0;
        let mut subdivisions = 0;
        for (whole, quarter) in [(8.0_f64, 4.0), (3.0, 2.0), (3.0, 1.0), (9.0, 5.0)] {
            reference = reference.max(whole.min(quarter));
            worst = include_patch_bound(worst, whole, || {
                subdivisions += 1;
                quarter
            });
            assert_eq!(worst.to_bits(), reference.to_bits());
        }
        assert_eq!(subdivisions, 2); // Four before pruning.
                                     // Non-finite bounds must retain f64::min/max's original behaviour.
        for whole in [f64::NAN, f64::INFINITY, 0.0] {
            for quarter in [f64::NAN, f64::INFINITY, 0.0, 2.0] {
                let reference = 1.0_f64.max(whole.min(quarter));
                assert_eq!(
                    include_patch_bound(1.0, whole, || quarter).to_bits(),
                    reference.to_bits()
                );
            }
        }
    }

    /// The quarter cylinder (radius 10) inset close to its radius, `det(I - d W) =
    /// 1 - |d| / 10`, is certified regular: the tangent bound closes on the thin margin where
    /// the coefficients' ranges ran out of the budget. Moved 10^4 from the origin the forms
    /// are built in the patch's own frame, so the same insets certify and the inset by the
    /// radius (`Q = 0` everywhere) still does not; past the radius it folds.
    #[test]
    fn a_cylinder_inset_close_to_its_radius_is_certified() {
        let k = Kernel::default();
        for (s, far) in [
            (quarter_cylinder(), false),
            (quarter_cylinder_at(1e4, -1e4), true),
        ] {
            for d in [-9.9, -9.99] {
                assert_eq!(
                    certify_regular(&k, &s, d, None).unwrap(),
                    Regularity::Regular,
                    "{d} {far}"
                );
            }
            assert_eq!(
                certify_regular(&k, &s, -10.0, None).unwrap(),
                Regularity::NotCertified,
                "{far}"
            );
            let Regularity::Folds { largest, .. } = certify_regular(&k, &s, -10.5, None).unwrap()
            else {
                panic!("an inset past the radius folds ({far})");
            };
            assert!((largest - 10.0).abs() < 1e-9, "{largest} {far}");
        }
    }

    /// #2487's G2 round patch (the quarter cylinder raised to septic across, cubic along)
    /// inset close to its radius: the tangent bound's product `q1 (x2 + c^2)` is of degree
    /// 100 across, within the Bernstein forms' cap, and certifies it.
    #[test]
    fn a_septic_rational_patch_inset_close_to_its_radius_is_certified() {
        let s = elevated_quarter_cylinder(7, 3);
        let k = Kernel::default();
        assert_eq!(
            certify_regular(&k, &s, -9.9, None).unwrap(),
            Regularity::Regular
        );
    }

    /// The tangent bound on patches written out as forms. Figure 2's patch (`q0` from 1 to
    /// 1.3, `X q1` from 0.86 to 1.12, `q1 = 1`): the ranges overlap, the tangent certifies
    /// it; with `q1` written at the forms' cap the product would pass [`MAX_DEGREE`], so it
    /// is not formed and the patch is left to subdivision, not an error. Where `q1 < 0` the
    /// tangent is an upper bound of `Q` and is not used: here `Q = -0.5 + X` is -0.4 at
    /// `u = 0`, where the tangent line would give `R > 0` on the whole patch.
    #[test]
    fn the_tangent_bound_certifies_only_where_it_bounds_from_below() {
        let b = Binomials::new();
        let along_u =
            |c0: f64, c1: f64| Bounded::exact(Bernstein2::new(1, 0, vec![c0, c1]).unwrap());
        let one = |du: usize| Bounded::exact(Bernstein2::new(du, 0, vec![1.0; du + 1]).unwrap());
        let figure = |q1: Bounded| RegularityForms {
            q0: along_u(1.0, 1.3),
            q1,
            x2: along_u(0.86 * 0.86, 1.12 * 1.12),
            pole_factored: false,
            trace: None,
        };
        assert!(figure(one(0)).tangent_certified(&b).unwrap());
        assert!(figure(one(0)).certified(&b).unwrap());
        assert!(!figure(one(MAX_DEGREE)).certified(&b).unwrap());
        let saddle = RegularityForms {
            q0: along_u(-0.5, -0.5),
            q1: along_u(-1.0, -1.0),
            x2: along_u(0.01, 4.0),
            pole_factored: false,
            trace: None,
        };
        assert!(!saddle.certified(&b).unwrap());
    }

    /// The shell searches a face's least radius on the displaced side once
    /// ([`least_wall`]) and both of its checks use it: given that radius,
    /// [`certify_regular_knowing`] answers what [`certify_regular`] answers by searching, and
    /// [`singular_at`] what [`proved_singular`] does, bit for bit.
    #[test]
    fn the_least_radius_found_once_serves_both_checks() {
        let s = elevated_quarter_cylinder(7, 3);
        let k = Kernel::default();
        let res = 1e-6;
        // the distances `a_septic_rational_patch_is_certified_as_its_cylinder` certifies
        for d in [-10.5, -9.0, 2.0] {
            let least = least_wall_at(&Kernel::default(), &s, d, None).unwrap();
            assert_eq!(
                least.map(|w| w.radius),
                least_wall(&Kernel::default(), &s, d, None).unwrap()
            );
            let searched = certify_regular(&k, &s, d, None).unwrap();
            assert_eq!(
                certify_regular_knowing(&k, &s, d, None, least).unwrap(),
                searched,
                "{d}"
            );
            if let Regularity::Folds { largest, .. } = searched {
                assert_eq!(
                    least.map(|w| w.radius.to_bits()),
                    Some(largest.to_bits()),
                    "{d}"
                );
            }
        }
        // the collapse test at, short of and past the radius, and outwards
        for d in [-10.5, -10.0, -9.0, 2.0] {
            let least = least_wall(&Kernel::default(), &s, d, None).unwrap();
            assert_eq!(
                least.and_then(|r| singular_at(r, d, res)),
                proved_singular(&Kernel::default(), &s, d, None, res).unwrap(),
                "{d}"
            );
        }
        assert_eq!(least_wall(&Kernel::default(), &s, 0.0, None).unwrap(), None);
        assert!(least_wall(&Kernel::default(), &s, f64::NAN, None).is_err());
    }

    /// A cylinder of radius 10 offset towards its axis: by 10 the offset collapses onto
    /// the axis (refused, the radius named), short of 10 by more than the resolution it
    /// does not, past 10 by more it folds; offset away from the axis, never. A distance
    /// that is not finite is refused as input.
    #[test]
    fn a_round_offset_by_its_radius_is_proved_to_collapse() {
        let s = quarter_cylinder();
        let res = 1e-6;
        let at = proved_singular(&Kernel::default(), &s, -10.0, None, res)
            .unwrap()
            .unwrap();
        assert!(at.collapses, "{at:?}");
        assert!((at.radius - 10.0).abs() < 1e-12, "{at:?}");
        // within the resolution either side of the radius: still a collapse
        for d in [-10.0 + 0.5e-6, -10.0 - 0.5e-6] {
            assert!(
                proved_singular(&Kernel::default(), &s, d, None, res)
                    .unwrap()
                    .unwrap()
                    .collapses
            );
        }
        assert_eq!(
            proved_singular(&Kernel::default(), &s, -9.99, None, res).unwrap(),
            None
        );
        let folds = proved_singular(&Kernel::default(), &s, -10.5, None, res)
            .unwrap()
            .unwrap();
        assert!(
            !folds.collapses && (folds.radius - 10.0).abs() < 1e-12,
            "{folds:?}"
        );
        for d in [10.0, 25.0, 0.0] {
            assert_eq!(
                proved_singular(&Kernel::default(), &s, d, None, res).unwrap(),
                None,
                "{d}"
            );
        }
        assert!(proved_singular(&Kernel::default(), &s, f64::NAN, None, res).is_err());
        assert!(proved_singular(&Kernel::default(), &s, -10.0, None, -1.0).is_err());
    }

    /// A smooth order-1 polar cap (rational biquadratic with `v = 0` collapsed to an apex `P`
    /// whose leaving tangents lie in one base plane) is certified regular for offsets within the
    /// corner radius (`|d| < r`), folds past `-r`, and yields
    /// a certified bicubic offset both on its own and after a `Ruled` extension across the
    /// pole side (which creates a multiplicity-2 C1 joint touching the pole).
    #[test]
    fn smooth_order1_pole_patch_is_certified_and_offset() {
        use crate::surface::extend::Continuity;

        let c = core::f64::consts::FRAC_1_SQRT_2;
        let pt = |x: f64, y: f64, z: f64, w: f64| CPoint::new(x * w, y * w, z * w, w);
        let net = vec![
            vec![
                pt(5.0, 5.0, 0.0, 1.0),
                pt(0.0, 2.0, 0.0, c),
                pt(0.0, 2.0, 5.0, 1.0),
            ],
            vec![
                pt(5.0, 5.0, 0.0, c),
                pt(0.0, 0.0, 0.0, c * c),
                pt(0.0, 0.0, 5.0, c),
            ],
            vec![
                pt(5.0, 5.0, 0.0, 1.0),
                pt(2.0, 0.0, 0.0, c),
                pt(2.0, 0.0, 5.0, 1.0),
            ],
        ];
        let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let s = Nurb::new(net.clone(), 2, 2, knots.clone(), knots.clone()).unwrap();
        let k = Kernel::default();

        // Certified regular on both sides within the patch's minimum curvature radius
        // (~1.3406 on the r = 2, R = 5 corner), and folds past it.
        for d in [-1.3, -1.0, -0.5, 0.5, 1.0, 5.0] {
            assert_eq!(
                certify_regular(&k, &s, d, None).unwrap(),
                Regularity::Regular,
                "d={d}"
            );
        }
        let Regularity::Folds { largest, .. } = certify_regular(&k, &s, -1.5, None).unwrap() else {
            panic!("offset past minimum curvature radius must fold");
        };
        assert!(largest > 1.3 && largest < 1.4, "largest={largest}");

        // Certified offset converges to tight tolerance on both sides and keeps the pole
        // boundary collapsed bit-identically to `P + d * n_apex`.
        for d in [-0.5, 0.5] {
            let off = certified_offset(&k, &s, d, 1e-4).unwrap();
            assert!(off.bound <= 1e-4, "d={d} bound={}", off.bound);
            // `offset_bound` checks the un-quartered patch hulls, which are slightly looser
            // than the quartered bound `certified_offset` certifies.
            let check = offset_bound(&k, &s, &off.surface, d).unwrap();
            assert!(check.is_finite() && check < 1e-3, "d={d} check={check}");
            let p0 = off.surface.cpt(0, 0).unwrap();
            for i in 1..=off.surface.n() {
                let pi = off.surface.cpt(i, 0).unwrap();
                assert_eq!((pi.x, pi.y, pi.z), (p0.x, p0.y, p0.z), "d={d} i={i}");
            }
        }

        // Rigid 3D rotation + translation far from the origin keeps certification intact.
        let a = Vec3::new(1.0, 2.0, 3.0);
        let a_len = a.length();
        let ax = a * (1.0 / a_len);
        let (ct, st) = (det::cos(0.9), det::sin(0.9));
        let shift = Vec3::new(120.0, -85.0, 40.0);
        let rot_pt = |p: CPoint| {
            let v = Vec3::new(p.x / p.w, p.y / p.w, p.z / p.w);
            let r = v * ct + ax.cross(v) * st + ax * (ax.dot(v) * (1.0 - ct)) + shift;
            CPoint::new(r.x * p.w, r.y * p.w, r.z * p.w, p.w)
        };
        let rot_net: Vec<Vec<CPoint>> = net
            .iter()
            .map(|row| row.iter().map(|&p| rot_pt(p)).collect())
            .collect();
        let s_rot = Nurb::new(rot_net, 2, 2, knots.clone(), knots.clone()).unwrap();
        assert_eq!(
            certify_regular(&k, &s_rot, -1.0, None).unwrap(),
            Regularity::Regular
        );
        assert_eq!(
            certify_regular(&k, &s_rot, 1.0, None).unwrap(),
            Regularity::Regular
        );

        // Ruled extensions across u = 1 (including a very narrow 1e-4 span, like a shell
        // trim-overshoot extension) create a multiplicity-2 C1 joint touching the pole:
        // `joint_meets` certifies tangent continuity and the offset keeps a bit-exact pole.
        for ext_len in [1.0, 1e-4] {
            let ext_nurb = extended_net(&s, Continuity::Ruled, ext_len);
            let off_ext = certified_offset(&k, &ext_nurb, -0.5, 1e-3).unwrap();
            assert!(
                off_ext.bound <= 1e-3,
                "ext={ext_len} bound={}",
                off_ext.bound
            );
            let p0 = off_ext.surface.cpt(0, 0).unwrap();
            for i in 1..=off_ext.surface.n() {
                let pi = off_ext.surface.cpt(i, 0).unwrap();
                assert_eq!(
                    (pi.x, pi.y, pi.z),
                    (p0.x, p0.y, p0.z),
                    "ext={ext_len} i={i}"
                );
            }
        }
    }

    /// The bilinear net with rows `[a, p]` and `[b, q]` (u from the first row to the second,
    /// v from `a` to `p` and from `b` to `q`): its side `v = 1` runs from `p` to `q`.
    fn bilinear(a: [f64; 3], p: [f64; 3], b: [f64; 3], q: [f64; 3]) -> Nurb {
        let c = |x: [f64; 3]| CPoint::new(x[0], x[1], x[2], NOW);
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        Nurb::new(
            vec![vec![c(a), c(p)], vec![c(b), c(q)]],
            1,
            1,
            knots.clone(),
            knots,
        )
        .unwrap()
    }

    /// A side that is short is still a side: the stored surface turns through a right angle
    /// over it, and its offset is not the offset of the net with the side made one point.
    ///
    /// Two nets, each a triangle in the plane `z = 0` but for one corner stored twice, `h`
    /// apart in `z`, where `z` is 0: at `x = 2^40` with `h = 2^-10` (four units in the last
    /// place of `x`), and at the origin with a side of 100 and `h = 2^-45`. On the stored net,
    /// at the first row's end of the side, `S_u = (0, 0, h)` and `S_v` runs along `-y`, so the
    /// normal `S_u x S_v` is exactly `+x`, square to the plane's `z`: the offset by `d` there
    /// is `d` along `x`, where the plane's is `d` along `z`, `sqrt(2) d` away. The stored
    /// surface also folds there at `d = 1` (below). So the side is no pole and the offset is
    /// not certified regular, however far inside the rounding of the net's largest coordinate
    /// `h` is (`gamma(32)` of twice it is 7.8e-3 for the first net and 7.1e-13 for the
    /// second): read as a pole (solidcraft#24714, a wider allowance tried and withdrawn), the
    /// certified offset of both came out at `(.., .., -1)` there with bounds of 6.1e-4 and
    /// 3.9e-14.
    #[test]
    fn a_side_inside_the_rounding_of_the_nets_size_is_still_a_side() {
        let x = 1_099_511_627_776.0_f64; // 2^40
        let far = (
            bilinear(
                [x, 1.0, 0.0],
                [x, 0.0, 0.0],
                [x + 1.0, 1.0, 0.0],
                [x, 0.0, 1.0 / 1024.0],
            ),
            1.0 / 1024.0,
            1.0,
        );
        let h = 1.0 / 35_184_372_088_832.0_f64; // 2^-45
        let near = (
            bilinear(
                [0.0, 100.0, 0.0],
                [0.0; 3],
                [100.0, 100.0, 0.0],
                [0.0, 0.0, h],
            ),
            h,
            100.0,
        );
        let k = Kernel::default();
        for (s, h, side) in [far, near] {
            // the stored net at (u, v) = (0, 1): S_u = q - p, S_v = p - a
            let at = |i: usize, j: usize| {
                let c = s.cpt(i, j).unwrap();
                Vec3::new(c.x, c.y, c.z)
            };
            let (su, sv) = (at(1, 1) - at(0, 1), at(0, 1) - at(0, 0));
            assert_eq!((su.x, su.y, su.z), (0.0, 0.0, h));
            assert_eq!((sv.x, sv.y, sv.z), (0.0, -side, 0.0));
            let n = su.cross(sv);
            assert_eq!((n.x, n.y, n.z), (h * side, 0.0, 0.0));
            // a bilinear net has `S_uu = S_vv = 0`, so there `K = -(S_uv . n)^2 / |S_u x S_v|^2`
            // with `n` the unit normal, and `H = 0` as `S_u . S_v = 0`: the principal
            // curvatures are `+-sqrt(-K)`, and `det(I - d W) = 1 + d^2 K` is negative for
            // `d = 1`: the stored surface's offset by 1 folds at the side
            let suv = at(0, 0) - at(0, 1) - at(1, 0) + at(1, 1);
            assert_eq!(su.dot(sv), 0.0);
            let gauss = -(suv.x * suv.x) / (n.x * n.x);
            assert!(1.0 + gauss < -1.0e6, "h={h}: 1 + K = {}", 1.0 + gauss);

            let (_, _, ps) = patches(&s).unwrap();
            for patch in ps.iter().flatten() {
                assert_eq!(detect_pole(patch), None, "h={h}");
            }
            for d in [-1.0, 1.0] {
                assert_ne!(
                    certify_regular(&k, &s, d, None).unwrap(),
                    Regularity::Regular,
                    "h={h} d={d}"
                );
            }
        }
    }

    /// The same for a net the pole proof applies to (quadratic towards the collapsed side): a
    /// flat triangle with corners `(-90, -80, 140)`, `(90, -80, 140)` and `(0, -30, 0)`, the
    /// last stored twice, `e = 2.8e-14` (one unit in the last place of 140) apart in each
    /// coordinate, as two rows computed apart leave it. The stored side runs along
    /// `(1, -1, 1)`, which has a part along the triangle's normal `(0, 25200, 9000)`
    /// (`cos = (-25200 + 9000) / (sqrt(3) * 26758.9..) = -0.3495`), and the stored normal is
    /// square to the side, so it is at least `asin 0.3495 = 20.4` degrees from the triangle's:
    /// the stored surface's `S + d n` is at least `2 d sin 10.2 deg = 0.35 d` from the
    /// plane's offset there. The side is no pole, and the offset is not certified regular
    /// (it was `Regular` with the wider allowance, at d = -12, 12, -1, 1).
    #[test]
    fn a_flat_triangle_whose_corner_is_stored_twice_is_not_certified_as_its_plane() {
        let big = 140.0_f64;
        let e = big.next_up() - big;
        assert!(e > 2.8e-14 && e < 2.9e-14, "{e}");
        let net = vec![
            vec![
                CPoint::new(-90.0, -80.0, 140.0, NOW),
                CPoint::new(90.0, -80.0, 140.0, NOW),
            ],
            vec![
                CPoint::new(-45.0, -55.0, 70.0, NOW),
                CPoint::new(45.0, -55.0, 70.0, NOW),
            ],
            vec![
                CPoint::new(0.0, -30.0, 0.0, NOW),
                CPoint::new(e, -30.0 - e, e, NOW),
            ],
        ];
        let s = Nurb::new(
            net,
            2,
            1,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let at = |i: usize, j: usize| {
            let c = s.cpt(i, j).unwrap();
            Vec3::new(c.x, c.y, c.z)
        };
        // the stored net at (u, v) = (1, 0): S_u = 2 (P20 - P10), S_v = P21 - P20
        let (su, sv) = ((at(2, 0) - at(1, 0)) * 2.0, at(2, 1) - at(2, 0));
        let stored = su.cross(sv);
        let plane = (at(0, 1) - at(0, 0)).cross(at(2, 0) - at(0, 0));
        let cos = stored.dot(plane).abs() / (stored.length() * plane.length());
        assert!(
            cos < 0.94,
            "the stored normal is {cos} (cosine) from the plane's"
        );
        let (_, _, ps) = patches(&s).unwrap();
        for patch in ps.iter().flatten() {
            assert_eq!(detect_pole(patch), None);
        }
        let k = Kernel::default();
        for d in [-12.0, 12.0, -1.0, 1.0] {
            assert_ne!(
                certify_regular(&k, &s, d, None).unwrap(),
                Regularity::Regular,
                "d={d}"
            );
        }
    }

    /// A line ruled to a point has a bilinear net with a collapsed side. The face is a
    /// triangle, so its principal curvatures are both zero and either offset is regular.
    #[test]
    fn a_bilinear_triangle_has_a_regular_offset_at_its_apex() {
        let net = vec![
            vec![
                CPoint::new(-1.0, 0.0, 2.0, NOW),
                CPoint::new(1.0, 0.0, 2.0, NOW),
            ],
            vec![CPoint::new(0.0, 1.0, 0.0, NOW); 2],
        ];
        let s = Nurb::new(
            net,
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let k = Kernel::default();
        for d in [-2.0, 0.0, 2.0] {
            assert_eq!(
                certify_regular(&k, &s, d, None).unwrap(),
                Regularity::Regular
            );
        }
    }

    /// The triangle `(0, 0, 0)`, `(10, 15, 0)`, `(20, 0, 1)` drawn to a point on each side of its
    /// net in turn, its weights all 1: the same polynomial net as with none, so either offset is
    /// regular. Weights that differ are no polynomial net.
    #[test]
    fn a_bilinear_triangle_whose_weights_are_all_one_is_polynomial() {
        let (p, q, r) = ([0.0, 0.0, 0.0], [10.0, 15.0, 0.0], [20.0, 0.0, 1.0]);
        let net = |rows: [[[f64; 3]; 2]; 2], w: [f64; 2]| {
            let row =
                |i: usize| rows[i].map(|[x, y, z]| CPoint::new(w[i] * x, w[i] * y, w[i] * z, w[i]));
            let knots = vec![0.0, 0.0, 1.0, 1.0];
            Nurb::new(
                vec![row(0).to_vec(), row(1).to_vec()],
                1,
                1,
                knots.clone(),
                knots,
            )
            .unwrap()
        };
        for rows in [
            [[p, p], [q, r]],
            [[q, r], [p, p]],
            [[p, q], [p, r]],
            [[q, p], [r, p]],
        ] {
            let s = net(rows, [1.0, 1.0]);
            assert!(s.is_rational());
            assert!(is_exact_bilinear_triangle(&s).unwrap());
            for d in [-2.0, 2.0] {
                assert_eq!(
                    certify_regular(&Kernel::default(), &s, d, None).unwrap(),
                    Regularity::Regular
                );
            }
            assert!(!is_exact_bilinear_triangle(&net(rows, [1.0, 2.0])).unwrap());
        }
    }

    #[test]
    fn a_bilinear_side_one_ulp_wide_is_not_an_exact_apex() {
        let l: f64 = 1024.0;
        let next = l.next_up();
        let s = Nurb::new(
            vec![
                vec![CPoint::new(l, l, l, NOW), CPoint::new(l + 1.0, l, l, NOW)],
                vec![
                    CPoint::new(l, l + 1.0, l, NOW),
                    CPoint::new(l, l + 1.0, next, NOW),
                ],
            ],
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let (_, _, patches) = patches(&s).unwrap();
        assert!(detect_pole(&patches[0][0]).is_some());
        for d in [-2.0, 2.0] {
            assert_ne!(
                certify_regular(&Kernel::default(), &s, d, None).unwrap(),
                Regularity::Regular
            );
        }
    }

    /// #28777 (review): a pole stored a unit in the last place apart is one on a patch however
    /// narrow along it. A quarter turn of the meridian `(0, 0), (2, 4), (3, 9)` about the axis
    /// through `(35, 15, 20)`, its pole row as 20 and `20 + 2^-48` in z, restricted to a `2^-17`
    /// of the turn: the pole's limit normal shrinks with the turn and the stored row's does not.
    #[test]
    fn a_pole_stored_to_rounding_is_one_on_a_patch_narrow_along_it() {
        let up = 20.0_f64.next_up();
        assert_eq!(up - 20.0, det::powi(2.0, -48));
        for width in [1.0, det::powi(2.0, -10), det::powi(2.0, -17)] {
            // a parabola's arc from angle 0 over `width`, polynomial: (1, width t)
            let row = |r: f64, z: f64| {
                [0.0, 0.5, 1.0].map(|t| CPoint::new(35.0 - r, 15.0 - r * width * t, z, NOW))
            };
            let mut pole = row(0.0, 20.0);
            pole[1].z = up;
            pole[2].z = up;
            let s = Nurb::new(
                vec![
                    pole.to_vec(),
                    row(4.0, 18.0).to_vec(),
                    row(9.0, 17.0).to_vec(),
                ],
                2,
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap();
            let (_, _, ps) = patches(&s).unwrap();
            let found = detect_pole(&ps[0][0]);
            assert!(
                matches!(found, Some((PoleSide::U0, _))),
                "width {width}: {found:?}"
            );
        }
    }

    /// #28777 (review): a side that is merely very short is not factored out as a pole, though its
    /// control points coincide to rounding. On `S(u, v) = (1 + u f(v), v, 0)`, `f(v) = 2^-48 -
    /// 2^-23 v + 4 v^2 > 0`, the normal is `+Z` everywhere and the side `v = 0` is `2^-48` long,
    /// its pole's limit `-Z`: the offset by `+1` is the plane `z = 1`, and a net for it that is
    /// made at all lies there, at the side too.
    #[test]
    fn a_very_short_side_is_not_factored_out_as_a_pole() {
        let (a, b, c) = (det::powi(2.0, -48), -det::powi(2.0, -23), 4.0);
        let f = [a, a + 0.5 * b, a + b + c];
        let row = |u: f64| {
            (0..3)
                .map(|j| CPoint::new(1.0 + u * f[j], [0.0, 0.5, 1.0][j], 0.0, NOW))
                .collect::<Vec<_>>()
        };
        let s = Nurb::new(
            vec![row(0.0), row(1.0)],
            1,
            2,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
        )
        .unwrap();
        let k = Kernel::default();
        let (_, _, ps) = patches(&s).unwrap();
        assert_eq!(detect_pole(&ps[0][0]), None);
        let uv_box = [0.0, 1.0, 0.0, 1.0];
        assert_eq!(
            collapsed_on_side(&k, &s, uv_box, PoleSide::V0).unwrap(),
            None
        );
        match certified_offset(&k, &s, 1.0, 1e-6) {
            Ok(made) => {
                for i in 0..=made.surface.n() {
                    let at = made.surface.cpt(i, 0).unwrap();
                    assert!((at.z - 1.0).abs() <= 1e-6, "{i}: {at:?}");
                }
            }
            Err(e) => assert!(!e.is_cancelled(), "{e:?}"),
        }
    }

    /// A sharp conical apex (whose leaving tangents span a 45-degree cone rather than a single
    /// tangent plane) is factored as a cone (`RegularityForms::new_cone`): outward, away from
    /// the axis, its offset is regular to the apex at any distance (a straight cone's offset is
    /// a cone again), and inward it folds (unbounded curvature at the apex), never certified.
    #[test]
    fn sharp_cone_pole_is_certified_outward_and_folds_inward() {
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let pt = |x: f64, y: f64, z: f64, w: f64| CPoint::new(x * w, y * w, z * w, w);
        let net = vec![
            vec![pt(0.0, 0.0, 0.0, 1.0), pt(2.0, 0.0, 2.0, 1.0)],
            vec![pt(0.0, 0.0, 0.0, c), pt(2.0, 2.0, 2.0, c)],
            vec![pt(0.0, 0.0, 0.0, 1.0), pt(0.0, 2.0, 2.0, 1.0)],
        ];
        let ku = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let kv = vec![0.0, 0.0, 1.0, 1.0];
        let cone = Nurb::new(net, 2, 1, ku, kv).unwrap();
        let k = Kernel::default();
        for d in [0.5, 5.0, 50.0] {
            assert_eq!(
                certify_regular(&k, &cone, d, None).unwrap(),
                Regularity::Regular,
                "d={d}"
            );
        }
        for d in [-0.5, -5.0] {
            assert!(
                matches!(
                    certify_regular(&k, &cone, d, None).unwrap(),
                    Regularity::Folds { largest, .. } if largest < 1e-6
                ),
                "d={d}"
            );
        }
    }

    /// #3447: where a net's normal vanishes at one point (here the corner of the plane patch
    /// x = u² - v², y = 2uv in its local parameters, whose normal is 4(u² + v²) long; a round's
    /// run-out in the issue), the boxes about it shrink until the parameters cannot split them,
    /// and such a box was put back to search as a copy of itself, again and again (on the
    /// issue's round, 59,868 copies of one patch, 12 s a proof). Here the patch is one step of
    /// the parameters wide in both directions, so its first box is already one the parameters
    /// cannot split: its forms are quartered under the narrow patch's cap, the quarter holding
    /// the corner never certifies, and the face is not proved regular after at most the root and
    /// four quarters a split. The old search, which quartered every box with no cap, put back
    /// copies of it until its 20,000-patch budget was spent, so the bound fails there.
    #[test]
    fn a_box_the_parameters_cannot_split_is_not_searched_again() {
        // u² and v² in the quadratic Bernstein basis are [0, 0, 1]; u and v are [0, 1/2, 1]
        let square = [0.0, 0.0, 1.0];
        let linear = [0.0, 0.5, 1.0];
        let net = (0..3)
            .map(|i| {
                (0..3)
                    .map(|j| {
                        CPoint::new(square[i] - square[j], 2.0 * linear[i] * linear[j], 0.0, 1.0)
                    })
                    .collect()
            })
            .collect();
        let h = 1.0_f64.next_up();
        let knots = vec![1.0, 1.0, 1.0, h, h, h];
        let patch = Nurb::new(net, 2, 2, knots.clone(), knots).unwrap();
        let k = Kernel::default();
        let mut examined = 0;
        assert_eq!(
            certify_regular_counted(&k, &patch, 0.5, None, &WholeBox, None, &mut examined).unwrap(),
            Regularity::NotCertified
        );
        assert!(
            examined <= 1 + 4 * MAX_COLLAPSED_SPLITS,
            "{examined} boxes examined"
        );
    }

    /// #3447 review: a patch one parameter step wide in u, with the vanishing normal of the plane
    /// patch above at its corner. Its middle in u rounds to an end, so its range stays whole in u,
    /// and the quarter holding the corner never certifies: after [`MAX_COLLAPSED_SPLITS`] splits of
    /// that one patch it is left, and the face is not proved regular, after at most the root and
    /// four quarters a split. `main` gives the same answer (`NotCertified`) only once its
    /// 20,000-patch budget is spent, in about 8.6 s in a debug test build.
    #[test]
    fn a_patch_with_a_vanishing_normal_corner_stays_not_certified_after_a_bounded_search() {
        let square = [0.0, 0.0, 1.0];
        let linear = [0.0, 0.5, 1.0];
        let net = (0..3)
            .map(|i| {
                (0..3)
                    .map(|j| {
                        CPoint::new(square[i] - square[j], 2.0 * linear[i] * linear[j], 0.0, 1.0)
                    })
                    .collect()
            })
            .collect();
        let h = 1.0_f64.next_up();
        let u = vec![1.0, 1.0, 1.0, h, h, h];
        let v = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let patch = Nurb::new(net, 2, 2, u, v).unwrap();
        let k = Kernel::default();
        let mut examined = 0;
        assert_eq!(
            certify_regular_counted(&k, &patch, 0.5, None, &WholeBox, None, &mut examined).unwrap(),
            Regularity::NotCertified
        );
        assert!(
            examined <= 1 + 4 * MAX_COLLAPSED_SPLITS,
            "{examined} boxes examined"
        );
    }

    /// #3767: the plane patch above whose normal vanishes at its corner, over the whole unit
    /// square of parameters from 1 (a round's corner blend in the issue: the normal vanishes
    /// where the net repeats its end tangents). Every box within some steps of the parameters of
    /// the corner is too small for its forms to part the normal's length from zero, so the
    /// search split them all down to single steps and spent its 20,000-box budget before giving
    /// the answer, `NotCertified`. It now gives that answer once a narrow patch's worth of boxes
    /// a few steps across has been searched with nothing found.
    #[test]
    fn a_vanishing_normal_inside_the_domain_is_not_searched_down_to_single_steps() {
        let square = [0.0, 0.0, 1.0];
        let linear = [0.0, 0.5, 1.0];
        let net = (0..3)
            .map(|i| {
                (0..3)
                    .map(|j| {
                        CPoint::new(square[i] - square[j], 2.0 * linear[i] * linear[j], 0.0, 1.0)
                    })
                    .collect()
            })
            .collect();
        let knots = vec![1.0, 1.0, 1.0, 2.0, 2.0, 2.0];
        let patch = Nurb::new(net, 2, 2, knots.clone(), knots).unwrap();
        let k = Kernel::default();
        for d in [0.5, -0.5] {
            let mut examined = 0;
            let started = std::time::Instant::now();
            let got = certify_regular_counted(&k, &patch, d, None, &WholeBox, None, &mut examined)
                .unwrap();
            println!("d {d}: {got:?}, {examined} boxes, {:?}", started.elapsed());
            assert_eq!(got, Regularity::NotCertified, "d {d}");
            assert!(
                examined < MAX_REGULARITY_PATCHES / 4,
                "d {d}: {examined} boxes examined"
            );
        }
    }

    /// solidcraft#36479: the plane patch above with a strip bent up along its far side, whose
    /// offset past its bend folds. The patch is searched first, and the short search gives up at
    /// its corner, where the normal vanishes; the search in full goes on and names the strip's
    /// fold, where the parameters are coarse enough beside the corner for its budget. It never
    /// answers less than the short one.
    #[test]
    fn a_fold_past_a_vanishing_normal_is_named_by_the_search_in_full() {
        let square = [0.0, 0.0, 1.0];
        let linear = [0.0, 0.5, 1.0];
        let at = |i: usize, j: usize| [square[i] - square[j], 2.0 * linear[i] * linear[j]];
        let k = Kernel::default();
        let folds = |r: &Regularity| matches!(r, Regularity::Folds { .. });
        let mut only_in_full = Vec::new();
        // of 0 to 44 halvings the two differ at the last only, towards the bend
        for halvings in [0, 44] {
            let w = det::powi(0.5, halvings);
            // the strip's two rows, then the patch's from its far side to the corner's
            let net: Vec<Vec<CPoint>> = (0..5)
                .map(|row| {
                    (0..3)
                        .map(|j| {
                            let [x, y] = at(4_usize.saturating_sub(row).min(2), j);
                            let (out, up) = match row {
                                0 => (0.3, 0.5),
                                1 => (0.3, 0.0),
                                _ => (0.0, 0.0),
                            };
                            CPoint::new(x + out, y + 0.5 * out, up, 1.0)
                        })
                        .collect()
                })
                .collect();
            let (m, e) = (1.0 + w, 1.0 + 2.0 * w);
            let us = vec![1.0, 1.0, 1.0, m, m, e, e, e];
            let vs = vec![1.0, 1.0, 1.0, m, m, m];
            let surface = Nurb::new(net, 2, 2, us, vs).unwrap();
            for d in [3.0, -3.0] {
                let started = std::time::Instant::now();
                let short = certify_regular(&k, &surface, d, None).unwrap();
                let full = certify_regular_in_full(&k, &surface, d, None, None).unwrap();
                println!(
                    "2^-{halvings} d {d}: {short:?}, in full {full:?}, {:?}",
                    started.elapsed()
                );
                match short {
                    Regularity::NotCertified if folds(&full) => only_in_full.push((halvings, d)),
                    Regularity::NotCertified => {}
                    Regularity::Folds { .. } => {
                        assert!(folds(&full), "2^-{halvings} d {d}: {full:?}");
                    }
                    Regularity::Regular => assert_eq!(full, Regularity::Regular),
                }
            }
        }
        assert_eq!(only_in_full, [(44, -3.0)]);
    }

    /// #3447 review (bherbruck): a patch one parameter step wide in v whose offset is regular
    /// still proves `Regular`, as on `main`. Its forms prove positive only once split in u,
    /// while its middle in v rounds to an end; its quarters keep its range in v, and their
    /// forms are true quarters of the patch. The parabola's apex radius is 10, so the offsets
    /// at 5 and 9.5 towards the centre are regular. A version that left out a collapsed
    /// quarter and gave up on the box answers `NotCertified` here.
    #[test]
    fn a_patch_narrow_in_one_direction_still_proves_regular() {
        let h = 1.0_f64.next_up();
        let pts = [(-10.0, 0.0), (0.0, 10.0), (10.0, 0.0)];
        let net = pts
            .iter()
            .map(|&(x, y)| vec![CPoint::new(x, y, 0.0, NOW), CPoint::new(x, y, 20.0, NOW)])
            .collect();
        let narrow =
            Nurb::new(net, 2, 1, vec![0., 0., 0., 1., 1., 1.], vec![1., 1., h, h]).unwrap();
        let k = Kernel::default();
        for d in [5.0, 9.5] {
            assert_eq!(
                certify_regular(&k, &narrow, d, None).unwrap(),
                Regularity::Regular,
                "d {d}"
            );
        }
        assert!(matches!(
            certify_regular(&k, &narrow, 11.0, None).unwrap(),
            Regularity::Folds { .. }
        ));
    }

    /// #3447 review (bherbruck): a face of many narrow patches whose offset is regular proves
    /// `Regular`, each patch given its own [`MAX_COLLAPSED_SPLITS`] splits. The parabola strip of
    /// the test above, made of 40 spans one parameter step wide in v: each span is a narrow patch
    /// whose forms prove positive only once split in u. A cap shared by the whole proof runs out
    /// over the 40 patches and answers `NotCertified`.
    #[test]
    fn a_face_of_many_narrow_patches_still_proves_regular() {
        let spans = 40;
        let mut v = vec![1.0];
        let mut at = 1.0_f64;
        for _ in 0..=spans {
            v.push(at);
            at = at.next_up();
        }
        v.push(v.last().copied().unwrap_or(1.0));
        let pts = [(-10.0, 0.0), (0.0, 10.0), (10.0, 0.0)];
        let net = pts
            .iter()
            .map(|&(x, y)| {
                (0..=spans)
                    .map(|j| CPoint::new(x, y, 20.0 * f64::from(j), NOW))
                    .collect()
            })
            .collect();
        let strip = Nurb::new(net, 2, 1, vec![0., 0., 0., 1., 1., 1.], v).unwrap();
        let k = Kernel::default();
        assert_eq!(
            certify_regular(&k, &strip, 9.5, None).unwrap(),
            Regularity::Regular
        );
    }

    /// #3447 review (CodeRabbit): the patch of `a_patch_narrow_in_one_direction_still_proves_regular`
    /// turned over, one parameter step wide in u with its parabola along u. Its forms vary only
    /// along the narrow direction, so splits in v alone never certify them; quartered in their
    /// own parameters they prove positive, and the offset at 9.5 (inside the apex radius 10)
    /// proves `Regular`. A search that split such a box in its wide direction only answers
    /// `NotCertified` here, once the patch's splits run out.
    #[test]
    fn a_patch_narrow_along_its_curved_direction_still_proves_regular() {
        let h = 1.0_f64.next_up();
        let pts = [(-10.0, 0.0), (0.0, 10.0), (10.0, 0.0)];
        let net = pts
            .iter()
            .map(|&(x, y)| vec![CPoint::new(x, y, 0.0, NOW), CPoint::new(x, y, 20.0, NOW)])
            .collect();
        let narrow = Nurb::new(net, 2, 1, vec![1., 1., 1., h, h, h], vec![0., 0., 1., 1.]).unwrap();
        let k = Kernel::default();
        assert_eq!(
            certify_regular(&k, &narrow, 9.5, None).unwrap(),
            Regularity::Regular
        );
    }

    /// #3447 review (bherbruck): the patch above made one parameter step wide in v as well. Its
    /// root box cannot be split by the parameters in either direction, yet its forms vary along u
    /// and prove positive once quartered in their own parameters, as on `main`: the offset at 9.5
    /// proves `Regular`. A search that left such a box at once answers `NotCertified` here.
    #[test]
    fn a_patch_narrow_in_both_directions_still_proves_regular() {
        let h = 1.0_f64.next_up();
        let pts = [(-10.0, 0.0), (0.0, 10.0), (10.0, 0.0)];
        let net = pts
            .iter()
            .map(|&(x, y)| vec![CPoint::new(x, y, 0.0, NOW), CPoint::new(x, y, 20.0, NOW)])
            .collect();
        let narrow = Nurb::new(net, 2, 1, vec![1., 1., 1., h, h, h], vec![1., 1., h, h]).unwrap();
        let k = Kernel::default();
        assert_eq!(
            certify_regular(&k, &narrow, 9.5, None).unwrap(),
            Regularity::Regular
        );
    }

    /// A closed full-turn cylinder net (`u` periodic, degree 2 rational) has continuous
    /// normals across its seam, while a square tube has a 90° crease at its seam:
    /// `seam_normals_within` certifies the cylinder and refuses the creased tube.
    #[test]
    fn seam_normals_within_accepts_smooth_cylinder_and_refuses_creased_tube() {
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let circle = [
            (1.0, 0.0, 1.0),
            (1.0, 1.0, c),
            (0.0, 1.0, 1.0),
            (-1.0, 1.0, c),
            (-1.0, 0.0, 1.0),
            (-1.0, -1.0, c),
            (0.0, -1.0, 1.0),
            (1.0, -1.0, c),
            (1.0, 0.0, 1.0),
        ];
        let pt = |x: f64, y: f64, z: f64, w: f64| CPoint::new(x * w, y * w, z * w, w);
        let cyl_net: Vec<Vec<CPoint>> = circle
            .iter()
            .map(|&(x, y, w)| vec![pt(x, y, 0.0, w), pt(x, y, 2.0, w)])
            .collect();
        let ku = vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ];
        let kv = vec![0.0, 0.0, 1.0, 1.0];
        let cyl = Nurb::new(cyl_net, 2, 1, ku, kv).unwrap();
        assert!(seam_normals_within(&cyl, true, 3.0, 1e-5).unwrap());
        assert!(seam_normals_within(&cyl, true, -0.5, 1e-5).unwrap());

        let sq = [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0), (1.0, 0.0)];
        let sq_net: Vec<Vec<CPoint>> = sq
            .iter()
            .map(|&(x, y)| vec![CPoint::new(x, y, 0.0, NOW), CPoint::new(x, y, 2.0, NOW)])
            .collect();
        let sq_nurb = Nurb::new(
            sq_net,
            1,
            1,
            vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        assert!(!seam_normals_within(&sq_nurb, true, 0.25, 1e-4).unwrap());
        assert!(seam_normals_within(&sq_nurb, true, 0.0, 1e-4).unwrap());
    }

    /// Regression for solidcraft#29345: a smooth closed surface whose seam endpoints differ by
    /// floating-point rounding (within `tol / 2`) still triggers `close_seam` during
    /// `certified_offset`, closing the offset seam bit-for-bit so `AssertValid` Test #5 does not
    /// read a tiny overshoot across the seam as a 180-degree reversal. A genuinely open seam
    /// (gap > `tol / 2`) is not closed.
    #[test]
    fn seam_meets_closes_offset_when_base_seam_differs_by_rounding() {
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let circle = [
            (1.0, 0.0, 1.0),
            (1.0, 1.0, c),
            (0.0, 1.0, 1.0),
            (-1.0, 1.0, c),
            (-1.0, 0.0, 1.0),
            (-1.0, -1.0, c),
            (0.0, -1.0, 1.0),
            (1.0, -1.0, c),
            (1.0, 0.0, 1.0),
        ];
        let pt = |x: f64, y: f64, z: f64, w: f64| CPoint::new(x * w, y * w, z * w, w);
        let mut net: Vec<Vec<CPoint>> = circle
            .iter()
            .map(|&(x, y, w)| vec![pt(x, y, 0.0, w), pt(x, y, 2.0, w)])
            .collect();
        // Perturb the last seam row by 1e-11 (well within tol / 2 = 5e-5, past bit equality).
        net[8][1] = pt(1.0, 1.0e-11, 2.0, 1.0);
        let ku = vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ];
        let kv = vec![0.0, 0.0, 1.0, 1.0];
        let cyl = Nurb::new(net.clone(), 2, 1, ku.clone(), kv.clone()).unwrap();
        assert!(seam_meets(&cyl, true, -0.5, 1e-4).unwrap());

        let k = Kernel::default();
        let co = certified_offset(&k, &cyl, -0.5, 1e-4).unwrap();
        assert_eq!(
            co.surface.rows().next(),
            co.surface.rows().last(),
            "offset seam should be closed bit-for-bit"
        );
        let bs = crate::nurbs::b_spline_surface::p1::BSplineSurface::from_nurb(co.surface, false);
        let cnet = bs.control_point_net().unwrap();
        assert!(
            !crate::surface::surface::assert_valid::grid_has_non_monotonic_points_to_rounding(
                &cnet.points,
                cnet.v_count,
                true,
                false,
            )
            .unwrap()
        );

        // A genuinely open gap past tol / 2 must not be treated as closed.
        net[8][1] = pt(1.0, 1.0e-3, 2.0, 1.0);
        let open = Nurb::new(net, 2, 1, ku, kv).unwrap();
        assert!(!seam_meets(&open, true, -0.5, 1e-4).unwrap());
    }

    /// `boundary_lies_on_quadric` certifies a revolved boundary curve on its coaxial cylinder
    /// both bare (`d = 0`) and offset along its tangent normal (`d = +3`), and refuses a
    /// cylinder of another radius or a tilted cone whose normal does not match the offset.
    #[test]
    fn boundary_lies_on_quadric_certifies_tangent_offset_and_refuses_mismatched() {
        use crate::surface::implicit::Implicit;
        use crate::surface::side::BoxSide;
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let circle = [
            (1.0, 0.0, 1.0),
            (1.0, 1.0, c),
            (0.0, 1.0, 1.0),
            (-1.0, 1.0, c),
            (-1.0, 0.0, 1.0),
            (-1.0, -1.0, c),
            (0.0, -1.0, 1.0),
            (1.0, -1.0, c),
            (1.0, 0.0, 1.0),
        ];
        // Cubic Bezier profile tangent to r = 25 at z = 20 and r = 15 at z = 60.
        let gen = [(25.0, 20.0), (25.0, 31.0), (15.0, 45.0), (15.0, 60.0)];
        let net: Vec<Vec<CPoint>> = circle
            .iter()
            .map(|&(cx, cy, w)| {
                gen.iter()
                    .map(|&(r, z)| CPoint::new(cx * r * w, cy * r * w, z * w, w))
                    .collect()
            })
            .collect();
        let ku = vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ];
        let kv = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let s = Nurb::new(net, 2, 3, ku.clone(), kv).unwrap();
        let cyl = |radius: f64| Implicit::Cone {
            origin: Vec3::ZERO,
            axis: Vec3::Z,
            radius,
            tan_angle: 0.0,
        };
        assert!(boundary_lies_on_quadric(&s, BoxSide::VMin, 0.0, &cyl(25.0), 1e-5).unwrap());
        assert!(boundary_lies_on_quadric(&s, BoxSide::VMax, 0.0, &cyl(15.0), 1e-5).unwrap());
        assert!(!boundary_lies_on_quadric(&s, BoxSide::VMin, 0.0, &cyl(28.0), 1e-5).unwrap());

        assert!(boundary_lies_on_quadric(&s, BoxSide::VMin, 3.0, &cyl(28.0), 1e-5).unwrap());
        assert!(boundary_lies_on_quadric(&s, BoxSide::VMax, 3.0, &cyl(18.0), 1e-5).unwrap());
        assert!(boundary_lies_on_quadric(&s, BoxSide::VMin, -3.0, &cyl(22.0), 1e-5).unwrap());
        assert!(!boundary_lies_on_quadric(&s, BoxSide::VMin, 3.0, &cyl(25.0), 1e-5).unwrap());

        // A tilted cone (tan_angle != 0) is refused for nonzero offset because its normal
        // varies with distance off the base cone.
        let tilted_cone = Implicit::Cone {
            origin: Vec3::new(0.0, 0.0, 20.0),
            axis: Vec3::Z,
            radius: 25.0 + 3.0 * core::f64::consts::SQRT_2,
            tan_angle: 1.0,
        };
        assert!(!boundary_lies_on_quadric(&s, BoxSide::VMin, 3.0, &tilted_cone, 1e-5).unwrap());

        // A straight frustum meeting cyl(25) non-tangently at z = 20: bare curve lies on
        // cyl(25), but d = +3 against cyl(28) is refused because the normals do not align.
        let frustum_gen = [(25.0, 20.0), (15.0, 60.0)];
        let frustum_net: Vec<Vec<CPoint>> = circle
            .iter()
            .map(|&(cx, cy, w)| {
                frustum_gen
                    .iter()
                    .map(|&(r, z)| CPoint::new(cx * r * w, cy * r * w, z * w, w))
                    .collect()
            })
            .collect();
        let frustum = Nurb::new(frustum_net, 2, 1, ku, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        assert!(boundary_lies_on_quadric(&frustum, BoxSide::VMin, 0.0, &cyl(25.0), 1e-5).unwrap());
        assert!(!boundary_lies_on_quadric(&frustum, BoxSide::VMin, 3.0, &cyl(28.0), 1e-5).unwrap());
    }

    /// #33140: an offset inset past both principal radii has `(1 - d k1) < 0` and
    /// `(1 - d k2) < 0`, so their product `Q = (1 - d k1)(1 - d k2)` turns positive again
    /// while the offset sheet is inverted inside out. Both general and pole-factored
    /// regularity proofs must refuse it as folding (naming the smallest principal radius)
    /// rather than certifying it regular, while outward and sub-radius offsets stay regular.
    #[test]
    fn issue_33140_inset_past_both_principal_radii_is_not_certified_regular() {
        let k = Kernel::default();
        let b = Binomials::new();
        let pt = |x: f64, y: f64, z: f64, w: f64| CPoint::new(x * w, y * w, z * w, w);
        let c = core::f64::consts::FRAC_1_SQRT_2;

        // Synthetic doubly-inverted form: d k1 = d k2 = 2, X = 1 ->
        // q0 = 1 + 4 = 5, q1 = 4, Q = 5 - 4 = +1 > 0, but 2 X^3 - q1 = -2 < 0.
        let inverted = RegularityForms {
            q0: Bounded::exact(Bernstein2::constant(5.0)),
            q1: Bounded::exact(Bernstein2::constant(4.0)),
            x2: Bounded::exact(Bernstein2::constant(1.0)),
            pole_factored: false,
            trace: None,
        };
        assert!(
            !inverted.certified(&b).unwrap(),
            "doubly-inverted regularity form must not certify as regular"
        );
        // At a sharp pole the trace keeps a factor `L = 1 - v`: with X = 1, q1 = 1.5 and
        // q0 = 2, Q = +0.5 everywhere, but 2 L X^3 - q1 = -0.5 at the middle (2 X^3 - q1 would
        // be +0.5). With q1 = 0.5 the trace is +0.5 there and the patch is regular.
        let sharp = |q1: f64| RegularityForms {
            q0: Bounded::exact(Bernstein2::constant(2.0)),
            q1: Bounded::exact(Bernstein2::constant(q1)),
            x2: Bounded::exact(Bernstein2::constant(1.0)),
            pole_factored: true,
            trace: Some(Bounded::exact(Bernstein2::one_minus_v())),
        };
        assert!(
            !sharp(1.5).certified(&b).unwrap() && sharp(1.5).middle() < 0.0,
            "a doubly-inverted form at a sharp pole must not certify as regular"
        );
        assert!(sharp(0.5).certified(&b).unwrap() && sharp(0.5).middle() > 0.0);
        // Its quarters away from the pole and at it carry the factor with them.
        assert!(sharp(1.5)
            .quarters()
            .iter()
            .filter(|q| q.trace.as_ref().unwrap().f.eval(0.5, 0.5) < 0.5)
            .all(|q| !q.certified(&b).unwrap()));

        // Regular form with varying X where coarse range `2 x_min^3 - q1_max` is negative
        // (0.25 - 0.5 = -0.25) while Q > 0 everywhere and `2 X^3 - q1 > 0` at the midpoint:
        // must still certify regular on the connected patch without subdividing.
        let varying_regular = RegularityForms {
            q0: Bounded::exact(Bernstein2::constant(1.0)),
            q1: Bounded::exact(Bernstein2::constant(0.5)),
            x2: Bounded::exact(Bernstein2::new(1, 0, vec![0.25, 2.25]).unwrap()),
            pole_factored: false,
            trace: None,
        };
        assert!(
            varying_regular.certified(&b).unwrap(),
            "regular form with positive Q and positive midpoint trace must certify"
        );

        // 1. Exact rational biquadratic octant of a sphere of radius R = 5 (outward normal
        //    S_u x S_v points away from origin, so inset is d < 0, outward is d > 0).
        //    Pole at v = 1 exercises RegularityForms::new_pole.
        let r = 5.0_f64;
        let horiz = [(1.0, 0.0, 1.0), (1.0, 1.0, c), (0.0, 1.0, 1.0)];
        let merid = [(1.0, 0.0, 1.0), (1.0, 1.0, c), (0.0, 1.0, 1.0)];
        let sphere_net: Vec<Vec<CPoint>> = horiz
            .iter()
            .map(|&(hx, hy, hw)| {
                merid
                    .iter()
                    .map(|&(mr, mz, mw)| pt(r * hx * mr, r * hy * mr, r * mz, hw * mw))
                    .collect()
            })
            .collect();
        let quad_knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let polar_octant =
            Nurb::new(sphere_net, 2, 2, quad_knots.clone(), quad_knots.clone()).unwrap();

        // Check orientation: outward offset (+10) and sub-radius inset (-2) are regular;
        // inset past both principal radii (-10 = -2R) must fold with largest ~ R = 5.
        assert_eq!(
            certify_regular(&k, &polar_octant, 10.0, None).unwrap(),
            Regularity::Regular
        );
        assert_eq!(
            certify_regular(&k, &polar_octant, -2.0, None).unwrap(),
            Regularity::Regular
        );
        match certify_regular(&k, &polar_octant, -10.0, None).unwrap() {
            Regularity::Folds { largest, .. } => {
                assert!((largest - r).abs() < 1e-6, "polar octant largest={largest}");
            }
            other => panic!("polar octant inset -10 (2R) expected Folds, got {other:?}"),
        }
        // Exact collapse at d = -R (1 - d k1 = 1 - d k2 = 0) must not certify regular or fold.
        assert_eq!(
            certify_regular(&k, &polar_octant, -5.0, None).unwrap(),
            Regularity::NotCertified
        );
        // Direct fold witness on the sphere: doubly inverted (-10) folds; collapse (-5),
        // valid inset (-2), and outward (+10) do not.
        let sphere_witness = witness_net(&polar_octant).unwrap();
        assert!(proved_fold(&sphere_witness, -10.0, 0.5, 0.25));
        assert!(!proved_fold(&sphere_witness, -5.0, 0.5, 0.25));
        assert!(!proved_fold(&sphere_witness, -2.0, 0.5, 0.25));
        assert!(!proved_fold(&sphere_witness, 10.0, 0.5, 0.25));

        // 2. Non-polar sub-patch of the same sphere (v in [0, 0.5], no pole): exercises the
        //    general RegularityForms::new path.
        let sub_box = Some([0.0, 1.0, 0.0, 0.5]);
        assert_eq!(
            certify_regular(&k, &polar_octant, 10.0, sub_box).unwrap(),
            Regularity::Regular
        );
        assert_eq!(
            certify_regular(&k, &polar_octant, -2.0, sub_box).unwrap(),
            Regularity::Regular
        );
        match certify_regular(&k, &polar_octant, -10.0, sub_box).unwrap() {
            Regularity::Folds { largest, .. } => {
                assert!(
                    (largest - r).abs() < 1e-6,
                    "non-polar sphere largest={largest}"
                );
            }
            other => panic!("non-polar sphere inset -10 (2R) expected Folds, got {other:?}"),
        }

        // 3. Polynomial dome z = -(x^2 / 4 + y^2 / 10) over [-0.5, 0.5]^2: principal radii
        //    at the apex are R1 = 2 and R2 = 5 (outward normal +Z, so inset is d < 0).
        //    Singly inverted (-3: R1 < |d| < R2) and doubly inverted (-10: |d| > R2) must
        //    both report Folds with largest ~ R1 = 2; outward (+10) and inset (-1) stay Regular.
        let xs = [-0.5_f64, 0.0, 0.5];
        let ys = [-0.5_f64, 0.0, 0.5];
        // For quadratic f(x) = -a x^2 on [-h, h], Bezier control values are [-a h^2, +a h^2, -a h^2].
        let bz = |h: f64, a: f64| [-a * h * h, a * h * h, -a * h * h];
        let zx = bz(0.5, 0.25);
        let zy = bz(0.5, 0.10);
        let dome_net: Vec<Vec<CPoint>> = xs
            .iter()
            .zip(zx.iter())
            .map(|(&x, &zxi)| {
                ys.iter()
                    .zip(zy.iter())
                    .map(|(&y, &zyj)| pt(x, y, zxi + zyj, 1.0))
                    .collect()
            })
            .collect();
        let dome = Nurb::new(dome_net, 2, 2, quad_knots.clone(), quad_knots).unwrap();
        assert_eq!(
            certify_regular(&k, &dome, 10.0, None).unwrap(),
            Regularity::Regular
        );
        assert_eq!(
            certify_regular(&k, &dome, -1.0, None).unwrap(),
            Regularity::Regular
        );
        // Singly inverted (-3: R1 < |d| < R2), mixed fold/collapse (-5: |d| = R2 > R1),
        // and doubly inverted (-10: |d| > R2) must all report Folds with largest ~ R1 = 2.
        for d in [-3.0, -5.0, -10.0] {
            match certify_regular(&k, &dome, d, None).unwrap() {
                Regularity::Folds { largest, .. } => {
                    assert!(
                        (largest - 2.0).abs() < 1e-4,
                        "dome d={d} expected largest ~ 2.0, got {largest}"
                    );
                }
                other => panic!("dome d={d} expected Folds, got {other:?}"),
            }
        }
    }

    /// The Bezier profile `(x, r)` turned by `angle` about the x axis in `arcs` equal rational
    /// quadratic arcs, from the xy plane towards +z: the circles along u, the profile along v
    /// (`S_u x S_v` points away from the axis where the profile runs towards +x).
    fn turned(profile: &[(f64, f64)], angle: f64, arcs: usize) -> Nurb {
        let q = profile.len() - 1;
        let mut vk = vec![0.0; q + 1];
        vk.extend(vec![1.0; q + 1]);
        turned_on(profile, &vk, angle, arcs)
    }

    /// [`turned`] with the profile a B-spline of degree `vk.len() - profile.len() - 1` on the
    /// knots `vk`.
    fn turned_on(profile: &[(f64, f64)], vk: &[f64], angle: f64, arcs: usize) -> Nurb {
        #[allow(clippy::cast_precision_loss)] // a handful of arcs
        let half = angle / (2.0 * arcs as f64);
        let c = det::cos(half);
        let net = (0..=2 * arcs)
            .map(|i| {
                #[allow(clippy::cast_precision_loss)]
                let a = half * i as f64;
                let (scale, w) = if i % 2 == 0 { (1.0, 1.0) } else { (1.0 / c, c) };
                profile
                    .iter()
                    .map(|&(x, r)| {
                        let (y, z) = (r * det::cos(a) * scale, r * det::sin(a) * scale);
                        CPoint::new(x * w, y * w, z * w, w)
                    })
                    .collect()
            })
            .collect();
        let mut uk = vec![0.0; 3];
        for i in 1..arcs {
            #[allow(clippy::cast_precision_loss)]
            let t = i as f64 / arcs as f64;
            uk.extend([t, t]);
        }
        uk.extend([1.0; 3]);
        let q = vk.len() - profile.len() - 1;
        Nurb::new(net, 2, q, uk, vk.to_vec()).unwrap()
    }

    /// #28775: the offset of a Bezier turned about an axis it does not reach is built as the
    /// turn of its profile's offset on the base's own circles: a rational net, certified within
    /// the tolerance, its record's bound the one its reader proves bit for bit. Along every
    /// circle it is the offset exactly (each control circle a circle about the axis), and at
    /// the circles' joints (knots of full multiplicity) its normal does not turn: the joint
    /// test holds it to a twelfth-order gap where a general net's normal could turn within the
    /// bound (#22180).
    #[test]
    fn an_offset_of_a_surface_of_revolution_turns_its_profiles_offset() {
        use core::f64::consts::PI;
        let k = Kernel::default();
        let b = Binomials::new();
        let identity = [(0.0, 1.0), (0.0, 1.0)];
        let profile = [
            (-10.0, 2.0),
            (-10.0, 4.0),
            (-5.0, 6.0),
            (5.0, 6.0),
            (10.0, 4.0),
            (10.0, 2.0),
        ];
        let tol = 1e-6;
        for (angle, arcs) in [(2.0 * PI / 3.0, 2), (PI, 2), (2.0 * PI, 4)] {
            let s = turned(&profile, angle, arcs);
            for d in [0.5, -0.5] {
                let name = format!("turned {angle}, offset {d}");
                let made = certified_offset(&k, &s, d, tol).unwrap();
                let g = &made.surface;
                assert!(made.circle_joints && g.is_rational(), "{name}");
                assert!(made.bound <= tol, "{name}: {}", made.bound);
                let proved = offset_net_bound(&k, &s, g, identity, d).unwrap();
                let taken = made
                    .record_bound
                    .unwrap_or_else(|| panic!("{name}: no record bound"));
                assert_eq!(
                    taken.to_bits(),
                    proved.to_bits(),
                    "{name}: {taken} vs {proved}"
                );
                // every control circle a circle about the x axis: one x and one radius over
                // its homogeneous points (the weights the circle's)
                for j in 0..g.cpts()[0].len() {
                    let col: Vec<(f64, f64)> = g
                        .cpts()
                        .iter()
                        .map(|row| {
                            let c = row[j];
                            (c.x / c.w, (c.y * c.y + c.z * c.z).sqrt() / c.w)
                        })
                        .collect();
                    let (x0, _) = col[0];
                    assert!(
                        col.iter().all(|(x, _)| (x - x0).abs() <= 1e-12),
                        "{name}: column {j} x"
                    );
                }
                // no turn of the normal at the circles' joints
                let (_, mults) = breakpoints(g.u_knots(), DEGREE).unwrap();
                let (_, _, ps) = patches(g).unwrap();
                for (at, &m) in (1..).zip(&mults) {
                    if m == DEGREE {
                        assert!(
                            joint_meets(&ps, true, at, 1.0, 1e-12, &b).unwrap(),
                            "{name}: joint {at}"
                        );
                    }
                }
            }
        }
    }

    /// #28776: the offset of a Bezier turned from a smooth pole on the axis (its first leg
    /// square to it) has its pole row on the axis: every control point of the net's pole row is
    /// the one point `(-10 - d, 0, 0)` on the axis (to rounding), for every turn.
    #[test]
    fn an_offset_of_a_turned_smooth_pole_keeps_its_pole_on_the_axis() {
        use core::f64::consts::PI;
        let k = Kernel::default();
        let profile = [
            (-10.0, 0.0),
            (-10.0, 4.0),
            (-5.0, 6.0),
            (5.0, 6.0),
            (10.0, 4.0),
            (10.0, 2.0),
        ];
        for (angle, arcs) in [(PI / 2.0, 1), (PI, 2), (2.0 * PI, 4)] {
            let s = turned(&profile, angle, arcs);
            for d in [0.5, -0.5] {
                let name = format!("turned {angle}, offset {d}");
                let made = certified_offset(&k, &s, d, 1e-6).unwrap();
                assert!(
                    made.circle_joints && made.bound <= 1e-6,
                    "{name}: {}",
                    made.bound
                );
                let on_axis = Vec3::new(-10.0 - d, 0.0, 0.0);
                for row in made.surface.cpts() {
                    let c = row[0];
                    let p = Vec3::new(c.x / c.w, c.y / c.w, c.z / c.w);
                    assert!(
                        (p - on_axis).length() <= 1e-12,
                        "{name}: {c:?} off the pole"
                    );
                }
            }
        }
    }

    /// A profile meeting the axis at an angle, turned (#28775): its offset away from the axis
    /// is certified regular to the apex (`RegularityForms::new_cone`), the one towards it folds
    /// there, where the profile's offset runs past the axis.
    #[test]
    fn a_turned_sharp_pole_is_regular_outward_and_folds_inward() {
        use core::f64::consts::PI;
        let k = Kernel::default();
        let profile = [
            (-10.0, 0.0),
            (-8.0, 4.0),
            (-5.0, 6.0),
            (5.0, 6.0),
            (10.0, 4.0),
            (10.0, 2.0),
        ];
        for (angle, arcs) in [(PI / 2.0, 1), (PI, 2), (2.0 * PI, 4)] {
            let s = turned(&profile, angle, arcs);
            assert_eq!(
                certify_regular(&k, &s, 0.5, None).unwrap(),
                Regularity::Regular,
                "turned {angle}"
            );
            let folds = certify_regular(&k, &s, -0.5, None).unwrap();
            let Regularity::Folds { at: Some(at), .. } = folds else {
                panic!("turned {angle}: {folds:?}");
            };
            // at the apex, where the inward offset crosses the axis: within d / sin a of it
            let apex = Vec3::new(-10.0, 0.0, 0.0);
            assert!(
                (Vec3::new(at[0], at[1], at[2]) - apex).length()
                    < 0.5 * 5.0_f64.sqrt() / 2.0 + 1e-9,
                "turned {angle}: {at:?}"
            );
        }
    }

    /// #28775 (review): at a joint of the profile where it is tangent continuous but no more (a
    /// cubic's knot three times, its control points beside it on one line at unequal spans), the
    /// exact offset is tangent continuous too. The turned net holds its three control points
    /// there from the exact offset's one-sided derivatives along one tangent, so its two
    /// one-sided derivatives are the exact offset's and parallel to the rounding, at the
    /// generator and on every turn of it; interpolated at its Greville abscissae alone, the
    /// net turned there within its bound.
    #[test]
    fn a_turned_net_is_tangent_continuous_where_its_profile_is() {
        use crate::nurbs::knots::Side;
        use crate::nurbs::srf_adv::p2::eval_pt_normal_deriv;
        use core::f64::consts::PI;
        let k = Kernel::default();
        let profile = [
            (-10.0, 2.0),
            (-8.0, 3.0),
            (-2.0, 5.0),
            (0.0, 6.0),
            (4.0, 8.0),
            (8.0, 6.0),
            (10.0, 2.0),
        ];
        let vk = [0.0, 0.0, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0, 1.0];
        for (angle, arcs) in [(PI / 2.0, 1), (PI, 2)] {
            let s = turned_on(&profile, &vk, angle, arcs);
            for d in [0.5, -0.5] {
                let name = format!("turned {angle}, offset {d}");
                let made = revolution::revolution_offset(&k, &s, d, 1e-6)
                    .unwrap()
                    .unwrap_or_else(|| panic!("{name}: not built as a turn"));
                assert!(made.bound <= 1e-6, "{name}: {}", made.bound);
                for u in [0.0, 0.3, 1.0] {
                    // (the circles' side: the span starting at u, their last one at their end;
                    // `Side::Left` reads a knot in the span starting at it, `Side::Right` in the
                    // one ending at it)
                    let ufl = if u < 1.0 { Side::Left } else { Side::Right };
                    let side = |vfl: Side| {
                        let g = made.surface.derivs(u, 0.5, ufl, vfl, false, 1, 1).unwrap()[0][1];
                        let sv = s.derivs(u, 0.5, ufl, vfl, false, 1, 1).unwrap()[0][1];
                        let nd = eval_pt_normal_deriv(&s, u, 0.5, ufl, vfl).unwrap();
                        (g, sv + nd.nv * d)
                    };
                    let (before, exact_before) = side(Side::Right);
                    let (after, exact_after) = side(Side::Left);
                    let turn = before.cross(after).length() / (before.length() * after.length());
                    assert!(
                        turn <= 1e-12 && before.dot(after) > 0.0,
                        "{name}, u {u}: the net turns by {turn}"
                    );
                    for (g, exact) in [(before, exact_before), (after, exact_after)] {
                        assert!(
                            (g - exact).length() <= 1e-9 * exact.length(),
                            "{name}, u {u}: {g:?} against {exact:?}"
                        );
                    }
                }
            }
        }
    }

    /// The one-sided jet of the net `g` along its v at `(u, v)` in the meridian plane through its
    /// point (the x axis and the point's direction from it): its unit tangent, its curvature and
    /// the curvature's derivative in arc length, on the span ending at `v` (`Side::Right`) or
    /// starting there (`Side::Left`).
    fn meridian_jet(g: &Nurb, u: f64, v: f64, side: Side) -> (Vec3, f64, f64) {
        use crate::nurbs::knots::Side;
        let ufl = if u < 1.0 { Side::Left } else { Side::Right };
        let sd = g.derivs(u, v, ufl, side, false, 0, 3).unwrap();
        let p = sd[0][0];
        let er = Vec3::new(0.0, p.y, p.z) * (1.0 / det::hypot(p.y, p.z));
        let plane = |x: Vec3| (x.x, x.dot(er));
        let [(a1, b1), (a2, b2), (a3, b3)] = [plane(sd[0][1]), plane(sd[0][2]), plane(sd[0][3])];
        let v2 = a1 * a1 + b1 * b1;
        let speed = v2.sqrt();
        let kappa = (a1 * b2 - b1 * a2) / (v2 * speed);
        let dkappa = (a1 * b3 - b1 * a3) / (v2 * speed) - 3.0 * kappa * (a1 * a2 + b1 * b2) / v2;
        (
            Vec3::new(a1, b1, 0.0) * (1.0 / speed),
            kappa,
            dkappa / speed,
        )
    }

    /// #28777: at a simple knot of a cubic profile the profile is `C2`, so `G2`, and its offset
    /// is `G2` too (the offset's curvature `k / (1 - d k)` is continuous where `k` is), though
    /// only `C1` in the parameter. The turned net holds the offset's derivatives there up to the
    /// second on each side, rebuilt on one jet: tangent and curvature agree across the knot, at
    /// the generator and on a turn of it, and the net stays cubic along the profile.
    #[test]
    fn a_turned_net_is_curvature_continuous_where_its_cubic_profile_is() {
        use crate::nurbs::knots::Side;
        use core::f64::consts::PI;
        let k = Kernel::default();
        let profile = [
            (-10.0, 2.0),
            (-7.0, 4.0),
            (-3.0, 6.0),
            (2.0, 6.5),
            (6.0, 5.0),
            (10.0, 2.0),
        ];
        let vk = [0.0, 0.0, 0.0, 0.0, 0.35, 0.6, 1.0, 1.0, 1.0, 1.0];
        for (angle, arcs) in [(PI / 2.0, 1), (PI, 2)] {
            let s = turned_on(&profile, &vk, angle, arcs);
            for d in [0.5, -0.5] {
                let name = format!("turned {angle}, offset {d}");
                let made = revolution::revolution_offset(&k, &s, d, 1e-6)
                    .unwrap()
                    .unwrap_or_else(|| panic!("{name}: not built as a turn"));
                assert!(made.bound <= 1e-6, "{name}: {}", made.bound);
                assert_eq!(made.surface.degrees(), (3, 3), "{name}");
                assert!(
                    sampled_error(&s, &made.surface, d) <= made.bound * 1.000_001 + 1e-12,
                    "{name}"
                );
                for knot in [0.35, 0.6] {
                    for u in [0.0, 0.3] {
                        let (tb, kb, _) = meridian_jet(&made.surface, u, knot, Side::Right);
                        let (ta, ka, _) = meridian_jet(&made.surface, u, knot, Side::Left);
                        assert!(
                            (tb - ta).length() <= 1e-12,
                            "{name}, knot {knot}, u {u}: {tb:?} against {ta:?}"
                        );
                        assert!(
                            (kb - ka).abs() <= 1e-9 * kb.abs().max(1e-3),
                            "{name}, knot {knot}, u {u}: {kb} against {ka}"
                        );
                    }
                }
            }
        }
    }

    /// #28777: a quartic profile is `C3` at a simple knot, so `G3`, and so is its offset. The
    /// net is quartic along the profile (cubic would carry only `C2` at its own knots) and holds
    /// the offset's derivatives there up to the third, on one jet: tangent, curvature and its
    /// derivative in arc length agree across the knot. A quintic profile, `G4` at a simple knot,
    /// gets the same quartic net: `G4` is not built (its hold would take the base's fifth
    /// derivatives, past the evaluation's), and the net is `G3` there.
    #[test]
    fn a_turned_net_keeps_third_order_continuity_where_its_profile_has_it() {
        use crate::nurbs::knots::Side;
        use core::f64::consts::PI;
        let k = Kernel::default();
        let quartic = [
            (-10.0, 2.0),
            (-7.0, 4.0),
            (-3.0, 6.0),
            (2.0, 6.5),
            (6.0, 5.0),
            (10.0, 2.0),
        ];
        let quartic_knots = [0.0, 0.0, 0.0, 0.0, 0.0, 0.45, 1.0, 1.0, 1.0, 1.0, 1.0];
        let quintic = [
            (-10.0, 2.0),
            (-8.0, 3.5),
            (-4.0, 5.5),
            (0.0, 6.5),
            (4.0, 6.0),
            (7.0, 4.5),
            (10.0, 2.0),
        ];
        let quintic_knots = [
            0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.45, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0,
        ];
        for (profile, vk) in [
            (&quartic[..], &quartic_knots[..]),
            (&quintic[..], &quintic_knots[..]),
        ] {
            let s = turned_on(profile, vk, PI, 2);
            for d in [0.5, -0.5] {
                let name = format!("degree {}, offset {d}", vk.len() - profile.len() - 1);
                let made = revolution::revolution_offset(&k, &s, d, 1e-6)
                    .unwrap()
                    .unwrap_or_else(|| panic!("{name}: not built as a turn"));
                assert!(made.bound <= 1e-6, "{name}: {}", made.bound);
                assert_eq!(made.surface.degrees(), (3, 4), "{name}");
                assert!(
                    sampled_error(&s, &made.surface, d) <= made.bound * 1.000_001 + 1e-12,
                    "{name}"
                );
                for u in [0.0, 0.3] {
                    let (tb, kb, sb) = meridian_jet(&made.surface, u, 0.45, Side::Right);
                    let (ta, ka, sa) = meridian_jet(&made.surface, u, 0.45, Side::Left);
                    assert!(
                        (tb - ta).length() <= 1e-12,
                        "{name}, u {u}: {tb:?} against {ta:?}"
                    );
                    assert!(
                        (kb - ka).abs() <= 1e-9 * kb.abs().max(1e-3),
                        "{name}, u {u}: {kb} against {ka}"
                    );
                    assert!(
                        (sb - sa).abs() <= 1e-8 * sb.abs().max(1e-3),
                        "{name}, u {u}: {sb} against {sa}"
                    );
                }
            }
        }
    }

    /// #28777 (review): a surface of revolution whose turned net cannot be certified within the
    /// tolerance in the budget is refused by the turned construction with that reason, and the
    /// general net is built in its place ([`certified_offset`] gets `None`), as main built it for
    /// every surface: a tolerance of 1e-30 mm is below what any net of these numbers can be proved
    /// within, and one round of sampling and one of proofs spend the budget on the path the full
    /// one takes (the full budget, 14 rounds of each, takes half an hour in a debug build). A base
    /// over the budget is left to the general net too
    /// (`a_base_past_the_budget_is_refused_before_its_patches_are_decomposed`).
    #[test]
    fn a_turn_not_certified_in_the_budget_leaves_the_base_to_the_general_net() {
        use core::f64::consts::PI;
        let k = Kernel::default();
        let profile = [
            (-10.0, 2.0),
            (-10.0, 4.0),
            (-5.0, 6.0),
            (5.0, 6.0),
            (10.0, 4.0),
            (10.0, 2.0),
        ];
        let s = turned(&profile, PI, 2);
        let budget = revolution::Budget {
            rounds: 1,
            spans: MAX_SPANS,
        };
        let refused = revolution::revolution_offset_within(&k, &s, 0.5, 1e-30, budget);
        assert!(
            matches!(refused, Err(SolidError::NotConverged { iterations: 1, .. })),
            "{:?}",
            refused.map(|m| m.map(|m| m.bound))
        );
        let general = revolution::revolution_offset_or_general(&k, &s, 0.5, 1e-30, budget);
        assert!(
            matches!(general, Ok(None)),
            "{:?}",
            general.map(|m| m.map(|m| m.bound))
        );
        // a cancel is no failure of the construction: it is returned, not handed on
        let mut k = Kernel::default();
        k.set_cancel_token(crate::kernel::CancelToken::after_polls(1));
        let cancelled = revolution::revolution_offset_or_general(&k, &s, 0.5, 1e-30, budget);
        assert!(
            cancelled.as_ref().is_err_and(SolidError::is_cancelled),
            "{:?}",
            cancelled.map(|m| m.map(|m| m.bound))
        );
    }

    /// #28776 (review): at an interior knot the proved normal is the requested side's. The two
    /// bilinear spans `S = (u - 1 + v, a v, 2 a max(u - 1, 0))`, `a = 2^-40`, meet at `u = 1`
    /// with both numerators short: `(0, 0, a)` on the span ending there, `(-2a^2, 2a, a)` on the
    /// one starting there. A hull over both spans proved the numerator nonzero by its `z` and
    /// gave the middle `(-a^2, a, a)`, neither side's normal.
    #[test]
    fn a_proved_normal_at_a_knot_is_the_requested_sides() {
        let a = det::powi(2.0, -40);
        let point =
            |u: f64, v: f64| CPoint::new(u - 1.0 + v, a * v, 2.0 * a * (u - 1.0).max(0.0), 1.0);
        let net = [0.0, 1.0, 2.0]
            .iter()
            .map(|&u| [0.0, 1.0].iter().map(|&v| point(u, v)).collect())
            .collect();
        let s = Nurb::new(
            net,
            1,
            1,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let about = Vec3::new(0.5, 0.5 * a, 0.0);
        let unit = |side| {
            // the numerator is about `2^-40` long, below `unitize`'s threshold
            proved_normal(&s, 1.0, 0.5, [side, Side::Left], about, 1.0, 1e-9, 1).map_or_else(
                || panic!("{side:?}: not proved"),
                |(n, _)| n * (1.0 / n.length()),
            )
        };
        let ending = unit(Side::Right);
        assert!(
            (ending - Vec3::new(0.0, 0.0, 1.0)).length() <= 1e-9,
            "{ending:?}"
        );
        let starting = unit(Side::Left);
        let expected = Vec3::new(0.0, 2.0, 1.0) * (1.0 / 5.0_f64.sqrt());
        assert!((starting - expected).length() <= 1e-9, "{starting:?}");
    }

    /// #28776 (review): the proved normal's direction is bounded, not just its middle's sign. A
    /// bilinear patch `S = u A + v B` with `A = (1, 1, 1)` and `B = A + a (0, 1, -1)`, `a = 2^-52`,
    /// has the exact numerator `a (2, -1, -1)`: no component of its enclosure holds zero, but the
    /// enclosure is as wide as the numerator, so its middle's direction is unproved and the
    /// offset point displaced along it by a long `d` would be off by far more than `tol`. A
    /// patch with well-separated tangents is proved at the same `d`.
    #[test]
    fn a_proved_normal_bounds_its_direction() {
        let a = det::powi(2.0, -52);
        let patch = |a: f64| {
            let bilinear = |bx: f64, by: f64, bz: f64| {
                let corner = |x: f64, y: f64, z: f64| CPoint::new(x, y, z, 1.0);
                let (ax, ay, az) = (1.0, 1.0, 1.0);
                Nurb::new(
                    vec![
                        vec![corner(0.0, 0.0, 0.0), corner(bx, by, bz)],
                        vec![corner(ax, ay, az), corner(ax + bx, ay + by, az + bz)],
                    ],
                    1,
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                    vec![0.0, 0.0, 1.0, 1.0],
                )
                .unwrap()
            };
            bilinear(1.0, 1.0 + a, 1.0 - a)
        };
        let about = Vec3::new(0.0, 0.0, 0.0);
        let sides = [Side::Left, Side::Left];
        let s = patch(a);
        assert!(proved_normal(&s, 0.0, 0.0, sides, about, 1e3, 1e-9, 1).is_none());
        let straight = patch(1.0);
        assert!(proved_normal(&straight, 0.0, 0.0, sides, about, 1e3, 1e-9, 1).is_some());
    }

    /// #28775 (review): a turn is taken for a surface of revolution only where its circles are
    /// circles. A rational quarter ellipse `(2, 0), (2, 1), (0, 1)`, weights `1, sqrt 1/2, 1`,
    /// extruded along its axis, has every column the shape of the widest turned: its offset's
    /// radii at the ends, `2.1` and `1.1`, are not in the ratio `2 : 1` a turned net keeps, so
    /// a turned net could never be certified, and its refusal would stop the general net. It is
    /// not recognised, and the general net certifies it; the circle's quarter, the same net with
    /// `(1, 0), (1, 1), (0, 1)`, is recognised and certified as a turn.
    #[test]
    fn an_extruded_ellipse_is_left_to_the_general_net() {
        let k = Kernel::default();
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let extruded = |ends: [(f64, f64); 3]| {
            let net = ends
                .iter()
                .zip([1.0, c, 1.0])
                .map(|(&(x, y), w)| {
                    [0.0, 1.0]
                        .iter()
                        .map(|&z| CPoint::new(x * w, y * w, z * w, w))
                        .collect()
                })
                .collect();
            Nurb::new(
                net,
                2,
                1,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap()
        };
        let budget = revolution::Budget {
            rounds: MAX_ROUNDS,
            spans: MAX_SPANS,
        };
        let ellipse = extruded([(2.0, 0.0), (2.0, 1.0), (0.0, 1.0)]);
        let taken = revolution::revolution_offset_within(&k, &ellipse, 0.1, 1e-6, budget);
        assert!(
            matches!(taken, Ok(None)),
            "{:?}",
            taken.map(|m| m.map(|m| m.bound))
        );
        let made = certified_offset(&k, &ellipse, 0.1, 1e-6).unwrap();
        assert!(!made.circle_joints && made.bound <= 1e-6, "{}", made.bound);
        let circle = extruded([(1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]);
        let turned = revolution::revolution_offset_within(&k, &circle, 0.1, 1e-6, budget)
            .unwrap()
            .expect("the circle's quarter is a turn");
        assert!(
            turned.circle_joints && turned.bound <= 1e-6,
            "{}",
            turned.bound
        );
    }

    /// #28777 (review): a pole is smooth only where its limit normal is one direction to within
    /// `tol / |d|`, asked of the normal itself. `S(u, v) = v C(u)`, `C = (1, a u, a u^2)` with
    /// `a = 2^-50`, collapses at `v = 0`; its leaving tangents `C(u)` lie within `a` of a plane,
    /// far inside their rounding, yet its limit normal `C' x C / |..| = (-a u^2, 2 u, -1) / |..|`
    /// turns by `atan 2` along the boundary: no smooth pole for an offset by 1. The fan `C = (1,
    /// u, 0)`, whose normal is `-Z` all along, is one. Both collapse to one point
    /// ([`collapsed_on_side`]), where the evaluator takes the normal's limits.
    #[test]
    fn a_pole_whose_normal_turns_is_not_smooth() {
        let fan = |c: [(f64, f64, f64); 3]| {
            let net = c
                .iter()
                .map(|&(x, y, z)| vec![CPoint::new(0.0, 0.0, 0.0, 1.0), CPoint::new(x, y, z, 1.0)])
                .collect();
            Nurb::new(
                net,
                2,
                1,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap()
        };
        let a = det::powi(2.0, -50);
        let turning = fan([(1.0, 0.0, 0.0), (1.0, 0.5 * a, 0.0), (1.0, a, a)]);
        let flat = fan([(1.0, 0.0, 0.0), (1.0, 0.5, 0.0), (1.0, 1.0, 0.0)]);
        let side = |s: &Nurb| {
            let strip = strip_of(&Kernel::default(), s, [0.0, 1.0, 0.0, 1.0], PoleSide::V0)
                .unwrap()
                .expect("a strip");
            smooth_pole_boundary(&Kernel::default(), &strip, PoleSide::V0, 1.0, 1e-9)
        };
        assert!(side(&turning).unwrap().is_none());
        // both collapse to one point: the turning one is a pole of the base, not of the offset
        for s in [&turning, &flat] {
            let collapsed =
                collapsed_on_side(&Kernel::default(), s, [0.0, 1.0, 0.0, 1.0], PoleSide::V0)
                    .unwrap();
            assert_eq!(collapsed, Some(Vec3::new(0.0, 0.0, 0.0)));
        }
        let (pole, n) = side(&flat).unwrap().expect("a flat fan's pole is smooth");
        assert_eq!(pole, Vec3::new(0.0, 0.0, 0.0));
        assert!((n.z.abs() - 1.0).abs() < 1e-15, "{n:?}");
    }

    /// #28777 (review): the evaluator's collapse test reads the strip along the side from the
    /// span's own control rows ([`srf_band_bezier`]), not from the whole net's decomposition: a
    /// fan of 200 spans along `u` and three across collapses at `v = 0` to its pole, and does not
    /// at `v = 1`; a cancelled kernel stops the test.
    #[test]
    fn a_side_collapses_from_its_strip_alone_and_stops_on_a_cancel() {
        use crate::kernel::CancelToken;
        let spans = 200;
        let pole = Vec3::new(1.0, 2.0, 3.0);
        let rows = spans + 2;
        let net: Vec<Vec<CPoint>> = (0..rows)
            .map(|i| {
                let t = f64::from(u32::try_from(i).unwrap()) / 7.0;
                (0..5)
                    .map(|j| {
                        if j == 0 {
                            CPoint::new(pole.x, pole.y, pole.z, NOW)
                        } else {
                            let r = f64::from(j);
                            CPoint::new(
                                pole.x + r * det::cos(t),
                                pole.y + r * det::sin(t),
                                pole.z + r,
                                NOW,
                            )
                        }
                    })
                    .collect()
            })
            .collect();
        let mut u = vec![0.0; 3];
        u.extend((1..spans).map(|i| f64::from(u32::try_from(i).unwrap())));
        u.extend([f64::from(u32::try_from(spans).unwrap()); 3]);
        let v = vec![0.0, 0.0, 0.0, 0.25, 0.5, 1.0, 1.0, 1.0];
        let s = Nurb::new(net, 2, 2, u, v).unwrap();
        let k = Kernel::default();
        let uv_box = [0.0, f64::from(u32::try_from(spans).unwrap()), 0.0, 1.0];
        let strip = strip_of(&k, &s, uv_box, PoleSide::V0)
            .unwrap()
            .expect("a strip");
        assert_eq!(strip.len(), spans);
        assert!(strip.iter().all(|r| r.len() == 1));
        let found = collapsed_on_side(&k, &s, uv_box, PoleSide::V0)
            .unwrap()
            .expect("a pole");
        assert!(
            (found - pole).length() <= 1e-15 * pole.length(),
            "{found:?}"
        );
        assert_eq!(
            collapsed_on_side(&k, &s, uv_box, PoleSide::V1).unwrap(),
            None
        );
        // a box inside the domain, its side at no knot: the strip of its own span, no pole there
        let inner = [10.5, 20.25, 0.1, 0.9];
        assert_eq!(
            collapsed_on_side(&k, &s, inner, PoleSide::V0).unwrap(),
            None
        );
        let mut cancelled = Kernel::default();
        let token = CancelToken::new();
        token.cancel();
        cancelled.set_cancel_token(token);
        assert!(collapsed_on_side(&cancelled, &s, uv_box, PoleSide::V0).is_err());
    }

    /// #28777 (review): the normal-turn test polls the cancel token, and reports a cancel as an
    /// error, never as a turn that is not within the angle. A turn that stays on `n_hat` is within
    /// it on a live kernel; on a cancelled one the same call fails.
    #[test]
    fn the_normal_turn_test_stops_on_a_cancel_and_does_not_answer_false() {
        use crate::kernel::CancelToken;
        let turn =
            |x: f64, y: f64, z: f64| [x, y, z].map(|c| Bernstein2::new(1, 0, vec![c, c]).unwrap());
        let turns = vec![(turn(0.0, 0.0, 1.0), 0.0)];
        let n_hat = Vec3::new(0.0, 0.0, 1.0);
        assert!(normal_turn_within(&Kernel::default(), &turns, n_hat, 1.0, 1e-9).unwrap());
        let mut cancelled = Kernel::default();
        let token = CancelToken::new();
        token.cancel();
        cancelled.set_cancel_token(token);
        let err = normal_turn_within(&cancelled, &turns, n_hat, 1.0, 1e-9).unwrap_err();
        assert!(err.is_cancelled(), "{err:?}");
    }

    /// #28777 (review): a cancel that comes while [`record_bound`] walks the row it gives up at is
    /// met as a cancel, not answered `None`: without "Certify geometry" the caller reads no record
    /// bound, and would keep the net. The row has no breakpoints, so the walk gives up there; the
    /// token turns cancelled at the second poll, the first after the row's own.
    #[test]
    fn a_record_bound_given_up_meets_a_cancel_that_came_in_its_row() {
        use crate::kernel::CancelToken;
        let b = Binomials::new();
        let bound = |polls: u64| {
            let mut k = Kernel::default();
            k.set_cancel_token(CancelToken::after_polls(polls));
            record_bound(&k, &[], &[], &[], &[], &[], &[Vec::new()], &[], 1.0, &b)
        };
        assert_eq!(bound(u64::MAX).unwrap(), None);
        let err = bound(2).unwrap_err();
        assert!(err.is_cancelled(), "{err:?}");
    }

    /// #28775 (review): the recognition's tolerance is the shape's own, not its distance from
    /// the world origin's. A quarter ellipse with the axes `10` and `10.01`, extruded along its
    /// axis at `z = 1e8`, was within `1e-9 (1 + 1e8)` of a circle, and its turned net could not
    /// converge (the offset refused, the general net never tried). It is left to the general net;
    /// the circle's quarter, the axes `10` and `10`, is still recognised there and turned.
    /// #28777 (review): nor is its length along the axis part of its shape: the same ellipse
    /// extruded from `z = 0` to `1e8` is left to the general net too, the circle still turned.
    #[test]
    fn a_far_ellipse_is_not_taken_for_a_circle() {
        let k = Kernel::default();
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let far = 1e8;
        let extruded = |[a, b]: [f64; 2], [z0, z1]: [f64; 2]| {
            let net = [(a, 0.0), (a, b), (0.0, b)]
                .iter()
                .zip([1.0, c, 1.0])
                .map(|(&(x, y), w)| {
                    [z0, z1]
                        .iter()
                        .map(|&z| CPoint::new(x * w, y * w, z * w, w))
                        .collect()
                })
                .collect();
            Nurb::new(
                net,
                2,
                1,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap()
        };
        let budget = revolution::Budget {
            rounds: MAX_ROUNDS,
            spans: MAX_SPANS,
        };
        for zs in [[far, far + 1.0], [0.0, far]] {
            let ellipse = extruded([10.0, 10.01], zs);
            let taken = revolution::revolution_offset_within(&k, &ellipse, 0.1, 1e-6, budget);
            assert!(
                matches!(taken, Ok(None)),
                "{zs:?}: {:?}",
                taken.map(|m| m.map(|m| m.bound))
            );
            let made = certified_offset(&k, &ellipse, 0.1, 1e-6).unwrap();
            assert!(
                !made.circle_joints && made.bound <= 1e-6,
                "{zs:?}: {}",
                made.bound
            );
            let circle = extruded([10.0, 10.0], zs);
            let turned = revolution::revolution_offset_within(&k, &circle, 0.1, 1e-6, budget)
                .unwrap()
                .expect("the circle's quarter is a turn");
            assert!(
                turned.circle_joints && turned.bound <= 1e-6,
                "{zs:?}: {}",
                turned.bound
            );
        }
    }

    /// #28775 (review): the span budget counts every span of the turned net, the base's own and
    /// the ones its joints hold, before a patch of it is built. A half turn in two arcs that the
    /// first proof certifies has two spans along its circles: a budget of one refuses it before
    /// any proof (`iterations: 0`), where counting only the knots refinement adds let it pass.
    #[test]
    fn a_turned_net_past_the_span_budget_is_refused_before_it_is_proved() {
        use core::f64::consts::PI;
        let k = Kernel::default();
        let profile = [
            (-10.0, 2.0),
            (-10.0, 4.0),
            (-5.0, 6.0),
            (5.0, 6.0),
            (10.0, 4.0),
            (10.0, 2.0),
        ];
        let s = turned(&profile, PI, 2);
        let within = |spans| revolution::Budget {
            rounds: MAX_ROUNDS,
            spans,
        };
        let made = revolution::revolution_offset_within(&k, &s, 0.5, 1e-6, within(MAX_SPANS));
        assert!(
            matches!(made, Ok(Some(_))),
            "{:?}",
            made.map(|m| m.map(|m| m.bound))
        );
        let refused = revolution::revolution_offset_within(&k, &s, 0.5, 1e-6, within(1));
        assert!(
            matches!(refused, Err(SolidError::NotConverged { iterations: 0, .. })),
            "{:?}",
            refused.map(|m| m.map(|m| m.bound))
        );
    }

    /// #28777 (review): the base's own spans and patches are counted from its knots before any
    /// patch is decomposed. A four-arc cylinder whose straight meridian is split into 6,000
    /// degree-one spans has 24,000 patches, past [`MAX_SPANS`] spans along the meridian and past
    /// [`MAX_REGULARITY_PATCHES`] in all: the turned construction refuses it with `iterations: 0`,
    /// as the check on the net refuses it, and the offset is left to the general net; the same
    /// cylinder in 4 spans is certified.
    #[test]
    fn a_base_past_the_budget_is_refused_before_its_patches_are_decomposed() {
        use core::f64::consts::PI;
        let k = Kernel::default();
        let cylinder = |spans: usize| {
            #[allow(clippy::cast_precision_loss)]
            let at = |i: usize| i as f64 / spans as f64;
            let profile: Vec<(f64, f64)> = (0..=spans).map(|i| (20.0 * at(i), 10.0)).collect();
            let mut vk = vec![0.0; 2];
            vk.extend((1..spans).map(at));
            vk.extend([1.0; 2]);
            turned_on(&profile, &vk, 2.0 * PI, 4)
        };
        let refused = revolution::revolution_offset_within(
            &k,
            &cylinder(6000),
            0.5,
            1e-6,
            revolution::Budget::FULL,
        );
        assert!(
            matches!(refused, Err(SolidError::NotConverged { iterations: 0, .. })),
            "{:?}",
            refused.map(|m| m.map(|m| m.bound))
        );
        // (#28777 review) the turned construction's refusal is no refusal of the offset: the
        // general net, main's path, is built in its place ([`MAX_SPANS`] does not count the
        // spans the base brings there)
        let general = revolution::revolution_offset(&k, &cylinder(6000), 0.5, 1e-6);
        assert!(
            matches!(general, Ok(None)),
            "{:?}",
            general.map(|m| m.map(|m| m.bound))
        );
        // the same cylinder in 4 spans is far under every count: certified
        let made = revolution::revolution_offset(&k, &cylinder(4), 0.5, 1e-6);
        assert!(
            matches!(made, Ok(Some(_))),
            "{:?}",
            made.map(|m| m.map(|m| m.bound))
        );
    }

    /// #28777 (review): a base with a pole is counted as early. The cone `r = x / 2` over a
    /// meridian of 6,000 spans is offset here (its meridian is regular at the apex), which the
    /// strip beside the apex shows, so the turned construction refuses it as the cylinder above,
    /// and it is left to the general net; a cancel stops it there.
    #[test]
    fn a_base_past_the_budget_with_a_pole_is_refused_from_the_strip_beside_it() {
        use core::f64::consts::PI;
        let k = Kernel::default();
        let cone = |spans: usize| {
            #[allow(clippy::cast_precision_loss)]
            let at = |i: usize| i as f64 / spans as f64;
            let profile: Vec<(f64, f64)> =
                (0..=spans).map(|i| (20.0 * at(i), 10.0 * at(i))).collect();
            let mut vk = vec![0.0; 2];
            vk.extend((1..spans).map(at));
            vk.extend([1.0; 2]);
            turned_on(&profile, &vk, 2.0 * PI, 4)
        };
        let refused = revolution::revolution_offset_within(
            &k,
            &cone(6000),
            0.5,
            1e-6,
            revolution::Budget::FULL,
        );
        assert!(
            matches!(refused, Err(SolidError::NotConverged { iterations: 0, .. })),
            "{:?}",
            refused.map(|m| m.map(|m| m.bound))
        );
        // (#28777 review) the turned construction's refusal is no refusal of the offset: the
        // general net, main's path, is built in its place ([`MAX_SPANS`] does not count the
        // spans the base brings there)
        let general = revolution::revolution_offset(&k, &cone(6000), 0.5, 1e-6);
        assert!(
            matches!(general, Ok(None)),
            "{:?}",
            general.map(|m| m.map(|m| m.bound))
        );
        let made = revolution::revolution_offset(&k, &cone(4), 0.5, 1e-6);
        assert!(
            matches!(made, Ok(Some(_))),
            "{:?}",
            made.map(|m| m.map(|m| m.bound))
        );
    }

    /// #28777 (review): a base over the budget that has a pole this construction cannot offset (a
    /// cone whose meridian stands still at its apex: no common tangent plane, no regular meridian)
    /// is still left to the general net, not refused by the count of its own spans.
    #[test]
    fn a_base_past_the_budget_with_a_pole_for_the_general_net_is_left_to_it() {
        use core::f64::consts::PI;
        let k = Kernel::default();
        let cone = turned(&[(0.0, 0.0), (0.0, 0.0), (5.0, 10.0)], 2.0 * PI, 4);
        for spans in [1, MAX_SPANS] {
            let budget = revolution::Budget {
                rounds: MAX_ROUNDS,
                spans,
            };
            let taken = revolution::revolution_offset_within(&k, &cone, 0.5, 1e-6, budget);
            assert!(
                matches!(taken, Ok(None)),
                "{spans}: {:?}",
                taken.map(|m| m.map(|m| m.bound))
            );
        }
    }

    /// The offset of a Bezier turned from a sharp pole (its first leg `(2, 4)` meets the axis at
    /// an angle) is built as the turn of its profile's offset too: the profile is regular at the
    /// pole, only its turn degenerates, so the offset's pole row is the circle the profile's
    /// offset turns on there, `d / sqrt 5` from the axis and `2 d / sqrt 5` behind the pole
    /// (`S_u x S_v` leaves the axis: outward a hole's rim, inward a circle past the axis). The
    /// net is certified at the pole patch by its once-divided form, and its error, measured
    /// against `S + d N` off the pole, is the profile's: the same at every turn of a profile
    /// point, the circles exact.
    #[test]
    fn an_offset_of_a_turned_sharp_pole_turns_the_profiles_offset_off_the_axis() {
        use core::f64::consts::PI;
        let k = Kernel::default();
        let profile = [
            (-10.0, 0.0),
            (-8.0, 4.0),
            (-5.0, 6.0),
            (5.0, 6.0),
            (10.0, 4.0),
            (10.0, 2.0),
        ];
        let root5 = 5.0_f64.sqrt();
        for (angle, arcs) in [(PI / 2.0, 1), (PI, 2), (2.0 * PI, 4)] {
            let s = turned(&profile, angle, arcs);
            let (ub, vb, ps) = patches(&s).unwrap();
            for d in [0.5, -0.5] {
                let name = format!("turned {angle}, offset {d}");
                let made = revolution::revolution_offset(&k, &s, d, 1e-6)
                    .unwrap()
                    .unwrap_or_else(|| panic!("{name}: not built as a turn"));
                assert!(
                    made.circle_joints && made.bound <= 1e-6,
                    "{name}: {}",
                    made.bound
                );
                assert!(
                    sampled_error(&s, &made.surface, d) <= made.bound * 1.000_001 + 1e-12,
                    "{name}"
                );
                let (gub, gvb, gp) = patches(&made.surface).unwrap();
                // the pole row: the circle of the profile's offset at the pole
                for i in 0..=16 {
                    let u = f64::from(i) / 16.0;
                    let patch = &gp[span_of(&gub, u)][span_of(&gvb, 0.0)];
                    let (a, bb) = local(patch.range, u, 0.0);
                    let p = net_point(patch, a, bb);
                    let r = det::hypot(p.y, p.z);
                    assert!(
                        (p.x - (-10.0 - 2.0 * d / root5)).abs() <= 1e-12,
                        "{name}: {p:?}"
                    );
                    assert!((r - d.abs() / root5).abs() <= 1e-12, "{name}: {p:?}");
                }
                // off the pole, the error the profile's: one value round every circle
                for j in 1..=9 {
                    let v = f64::from(j) * 0.0997;
                    let gap = |u: f64| {
                        let (p, n) = point_and_normal(&ub, &vb, &ps, u, v).unwrap();
                        let patch = &gp[span_of(&gub, u)][span_of(&gvb, v)];
                        let (a, bb) = local(patch.range, u, v);
                        (net_point(patch, a, bb) - (p + n * d)).length()
                    };
                    let first = gap(0.0);
                    for i in 1..=12 {
                        let at = gap(f64::from(i) * 0.0831);
                        assert!(
                            (at - first).abs() <= 1e-12,
                            "{name}: v {v}: {at} vs {first}"
                        );
                    }
                }
            }
        }
    }

    /// #33140 at a sharp pole: an ogive, the profile `(2t, 1 - t^2)` turned a quarter about x,
    /// pointed at `t = 1`. The profile's radius of curvature is `2 (1 + t^2)^1.5`, 2 to
    /// 5.66, and the circles' is less, so inset by 10 both principal factors are negative all
    /// over and their product positive. Outward it stays regular.
    #[test]
    fn issue_33140_a_pointed_net_inset_past_both_radii_is_not_certified_regular() {
        let k = Kernel::default();
        let ogive = turned(
            &[(0.0, 1.0), (1.0, 1.0), (2.0, 0.0)],
            core::f64::consts::FRAC_PI_2,
            1,
        );
        assert_eq!(
            certify_regular(&k, &ogive, 1.0, None).unwrap(),
            Regularity::Regular
        );
        for uv_box in [None, Some([0.0, 1.0, 0.0, 0.5]), Some([0.0, 1.0, 0.5, 1.0])] {
            assert_ne!(
                certify_regular(&k, &ogive, -10.0, uv_box).unwrap(),
                Regularity::Regular,
                "{uv_box:?}"
            );
        }
    }

    /// #32854: a rational cone frustum tapering to a tiny tip circle (radius 2e-5) far from
    /// the origin has `x2` spanning ~11 orders of magnitude across `v`; rebuilding
    /// [`RegularityForms`] on the recentered sub-patch net while bisecting along `v` certifies
    /// outward offsets rapidly at both scale 1 and scale 1000, while still proving inward
    /// folds and refusing a true singular apex (`r1 = 0`, where `detect_pole` is bypassed by
    /// shifting a non-exact pole or keeping `r1 = 0`).
    #[test]
    fn certify_regular_rebuilds_forms_near_tiny_tip_far_from_origin() {
        let k = Kernel::default();
        let c = core::f64::consts::FRAC_1_SQRT_2;
        let circle = [
            (1.0, 0.0, 1.0),
            (1.0, 1.0, c),
            (0.0, 1.0, 1.0),
            (-1.0, 1.0, c),
            (-1.0, 0.0, 1.0),
            (-1.0, -1.0, c),
            (0.0, -1.0, 1.0),
            (1.0, -1.0, c),
            (1.0, 0.0, 1.0),
        ];
        let ku = vec![
            0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0,
        ];
        let kv = vec![0.0, 0.0, 1.0, 1.0];
        let cone_at = |o: [f64; 3], r0: f64, r1: f64, h: f64| -> Nurb {
            let net: Vec<Vec<CPoint>> = circle
                .iter()
                .map(|&(cx, cy, w)| {
                    vec![
                        CPoint::new((o[0] + cx * r0) * w, (o[1] + cy * r0) * w, o[2] * w, w),
                        CPoint::new(
                            (o[0] + cx * r1) * w,
                            (o[1] + cy * r1) * w,
                            (o[2] + h) * w,
                            w,
                        ),
                    ]
                })
                .collect();
            Nurb::new(net, 2, 1, ku.clone(), kv.clone()).unwrap()
        };

        // `S_u` runs CCW and `S_v` runs up-and-inward, so `S_u x S_v` points outward:
        // `d > 0` offsets outward (never folds), `d < 0` offsets inward (folds at the tip).
        for (label, o, r0, r1, h, d) in [
            (
                "s1 far",
                [100_000.0, -200_000.0, 50_000.0],
                15.00002,
                2e-5,
                20.0,
                2.0,
            ),
            (
                "s1000 far",
                [100_000.0, -200_000.0, 50_000.0],
                15_000.000_02,
                2e-5,
                20_000.0,
                2000.0,
            ),
        ] {
            let s = cone_at(o, r0, r1, h);
            let mut examined = 0usize;
            let got =
                certify_regular_counted(&k, &s, d, None, &WholeBox, None, &mut examined).unwrap();
            assert_eq!(
                got,
                Regularity::Regular,
                "{label}: expected Regular, got {got:?}"
            );
            assert!(
                examined < 500,
                "{label}: expected fast certification, examined {examined} patches"
            );

            // Inward offset must still be proved to fold near the tiny tip.
            let inward = certify_regular(&k, &s, -d, None).unwrap();
            assert!(
                matches!(inward, Regularity::Folds { .. }),
                "{label}: expected inward Folds, got {inward:?}"
            );
        }
    }

    #[test]
    fn surface_folds_distinguishes_bowties_from_valid_skins() {
        let k = Kernel::default();
        let pt = |x: f64, y: f64, z: f64| CPoint::new(x, y, z, NOW);
        let k1 = vec![0.0, 0.0, 1.0, 1.0];

        // Planar bowtie: (0,0,0)-(10,0,0) lofted to (10,0,5)-(0,0,5).
        let bowtie = Nurb::new(
            vec![
                vec![pt(0.0, 0.0, 0.0), pt(10.0, 0.0, 0.0)],
                vec![pt(10.0, 0.0, 5.0), pt(0.0, 0.0, 5.0)],
            ],
            1,
            1,
            k1.clone(),
            k1.clone(),
        )
        .unwrap();
        assert!(surface_folds(&k, &bowtie, None, Some(Vec3::new(0.0, 1.0, 0.0))).unwrap());

        // Planar triangle (collapsed corner, never reverses sign): must not fold.
        let tri = Nurb::new(
            vec![
                vec![pt(0.0, 0.0, 0.0), pt(10.0, 0.0, 0.0)],
                vec![pt(0.0, 0.0, 0.0), pt(0.0, 10.0, 0.0)],
            ],
            1,
            1,
            k1.clone(),
            k1.clone(),
        )
        .unwrap();
        assert!(!surface_folds(&k, &tri, None, Some(Vec3::new(0.0, 0.0, 1.0))).unwrap());

        // Non-planar 90-degree skew saddle: must not fold.
        let saddle = Nurb::new(
            vec![
                vec![pt(0.0, 0.0, 0.0), pt(10.0, 0.0, 0.0)],
                vec![pt(0.0, 0.0, 5.0), pt(0.0, 10.0, 5.0)],
            ],
            1,
            1,
            k1.clone(),
            k1.clone(),
        )
        .unwrap();
        assert!(!surface_folds(&k, &saddle, None, None).unwrap());

        // Non-planar ruled surface between two opposite-running parabolas (curves in z = 0
        // and z = 5 with out-of-plane bow): antiparallel ruling at midpoint v = 0.5 folds.
        let k2 = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let twisted_bowtie = Nurb::new(
            vec![
                vec![pt(0.0, 0.0, 0.0), pt(5.0, 2.0, 0.0), pt(10.0, 0.0, 0.0)],
                vec![pt(10.0, 0.0, 5.0), pt(5.0, 2.0, 5.0), pt(0.0, 0.0, 5.0)],
            ],
            1,
            2,
            k1,
            k2,
        )
        .unwrap();
        assert!(surface_folds(&k, &twisted_bowtie, None, None).unwrap());
    }

    #[test]
    fn offset_net_polls_cancel_per_v_patch_and_grid_row() {
        use crate::kernel::CancelToken;
        // 1 u-span x 6 v-spans cubic-linear curved surface: only 1 outer u row (`gp.len() == 1`),
        // so polling only once per u row would miss all 6 inner v patches and the Greville grid.
        let ku = vec![0.0, 0.0, 1.0, 1.0];
        let kv = vec![
            0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 6.0, 6.0, 6.0,
        ];
        let v_pts: [(f64, f64); 9] = [
            (0.0, 0.0),
            (1.0, 0.6),
            (2.0, 1.4),
            (3.0, 1.8),
            (4.0, 1.5),
            (5.0, 0.9),
            (6.0, 0.3),
            (7.0, 0.1),
            (8.0, 0.0),
        ];
        let row = |x: f64| -> Vec<CPoint> {
            v_pts
                .iter()
                .map(|&(y, z)| CPoint::new(x, y, z, 1.0))
                .collect()
        };
        let s = Nurb::new(vec![row(0.0), row(10.0)], 1, 3, ku, kv).unwrap();

        let probe = CancelToken::after_polls(u64::MAX);
        let mut k = Kernel::default();
        k.set_cancel_token(probe.clone());
        let built = certified_offset(&k, &s, 0.25, 1e-3).unwrap();
        assert!(built.bound <= 1e-3);
        let total_polls = probe.polls().unwrap();
        // Round 0 alone has 1 round poll + >=4 Greville u-rows + >=6 v-patches = >=11 polls.
        assert!(
            total_polls >= 11,
            "expected per-row and per-v-patch cancel polling, saw only {total_polls} polls"
        );

        let cut = CancelToken::after_polls(4);
        k.set_cancel_token(cut);
        let err = certified_offset(&k, &s, 0.25, 1e-3).unwrap_err();
        assert!(err.is_cancelled(), "expected Cancelled, got {err:?}");
    }
}
