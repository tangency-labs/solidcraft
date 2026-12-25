//! The certificate of [`super::walls_as_cylinders`] and [`super::ruled`]: closed-form enclosures
//! of how far a rational B-spline wall and its edges stray from a cylinder or a cone, of their
//! height along its axis, and of their side of the half-plane its seam lies in. Nothing is
//! sampled.
//!
//! - **Pieces.** The wall's net (its homogeneous control points `(X, W)` as the kernel keeps
//!   them) is cut into its Bézier patches by knot insertion [1, A5.6], and each edge's curve
//!   into its Bézier pieces, in rounded interval arithmetic ([`Ivl`]): every coefficient holds
//!   the exact one.
//! - **Stray.** With `L = X - W o` (`o` a point on the axis, `a` its direction), the radius at
//!   a point's height is `R + s (a . L) / W` (`s` the cone's slope, 0 on a cylinder), so
//!   `P = R W + s (a . L)` is `W` times it, and the polynomial
//!   `d = |a|^2 |L|^2 - (a . L)^2 - |a|^2 P^2` is `W^2 |a|^2 (r^2 - (P / W)^2)`, `r` the point's
//!   distance from the axis. Its Bernstein coefficients on a patch are sums of products of
//!   the net's, in closed form [2], and enclose it there (the convex hull property [3, §5]),
//!   so `|r - P / W| = |d| / (W^2 |a|^2 (r + P / W)) <= max |d| / (min W |a|^2 min P)`, `min W`
//!   and `min P` the least coefficients of `W` and `P` (both above 0, or nothing is proved:
//!   a piece that reaches a cone's apex never is). The point's distance from the cone is no
//!   more than that radial one. A polynomial small on a patch
//!   has coefficients small to within a factor of its degree's, so a wall that lies within
//!   the bound is proved on few patches; a patch whose coefficients do not prove it is halved
//!   (de Casteljau), and its coefficients close on its values.
//! - **Height and side.** Every point of a patch is a combination with non-negative weights
//!   of its Euclidean control points `X / W` (the weights are positive), so it lies in their
//!   convex hull: its height along the axis is within theirs, and a patch whose control points
//!   all lie on one side of a plane lies there. A patch that straddles the seam's half-plane
//!   is halved until each part is clear of it.
//!
//! References: [1] L. Piegl, W. Tiller, *The NURBS Book*, 2nd ed., Springer (1997), A5.6;
//! [2] R. T. Farouki, V. T. Rajan, Algorithms for polynomials in Bernstein form, *Computer
//! Aided Geometric Design* 5(1) (1988); [3] G. Farin, *Curves and Surfaces for CAGD*, 5th ed.,
//! Morgan Kaufmann (2002).
//!
//! Bounded work: at most [`PIECE_BUDGET`] halvings over one wall and its edges, each piece
//! halved at most [`MAX_DEPTH`] times, no recursion (a work list).

use crate::blend::fillet_section::certificate::NurbsCurve;
use crate::blend::fillet_section::interval::Ivl;
use crate::blend::fillet_section::station::Nurbs;
use crate::math::{Point3, Vec3};

/// The halvings one wall and its edges may take, over all their checks.
pub const PIECE_BUDGET: usize = 1 << 12;

/// The most halvings of one piece.
pub const MAX_DEPTH: u32 = 24;

/// The Bernstein coefficients of a polynomial of degree `du` in u and `dv` in v (0 for a
/// curve), `c[i (dv + 1) + j]`.
#[derive(Clone, Debug)]
pub struct Grid {
    du: usize,
    dv: usize,
    c: Vec<Ivl>,
}

impl Grid {
    fn at(&self, i: usize, j: usize) -> Ivl {
        self.c
            .get(i * (self.dv + 1) + j)
            .copied()
            .unwrap_or(Ivl::whole())
    }

    fn zip(&self, other: &Self, f: impl Fn(Ivl, Ivl) -> Ivl) -> Self {
        Self {
            du: self.du,
            dv: self.dv,
            c: self
                .c
                .iter()
                .zip(&other.c)
                .map(|(&a, &b)| f(a, b))
                .collect(),
        }
    }

    fn map(&self, f: impl Fn(Ivl) -> Ivl) -> Self {
        Self {
            du: self.du,
            dv: self.dv,
            c: self.c.iter().map(|&a| f(a)).collect(),
        }
    }

    /// The two halves, at 1/2 in u (`along_u`) or in v, by de Casteljau's algorithm.
    fn halves(&self, along_u: bool) -> (Self, Self) {
        let (n, rows) = if along_u {
            (self.du, self.dv + 1)
        } else {
            (self.dv, self.du + 1)
        };
        let half = Ivl::from(0.5);
        let mut lo = self.clone();
        let mut hi = self.clone();
        for r in 0..rows {
            let index = |s: usize| {
                if along_u {
                    s * (self.dv + 1) + r
                } else {
                    r * (self.dv + 1) + s
                }
            };
            let mut row: Vec<Ivl> = (0..=n)
                .map(|s| self.c.get(index(s)).copied().unwrap_or(Ivl::whole()))
                .collect();
            for level in 0..=n {
                if let (Some(first), Some(v)) = (lo.c.get_mut(index(level)), row.first()) {
                    *first = *v;
                }
                if let (Some(last), Some(v)) = (hi.c.get_mut(index(n - level)), row.last()) {
                    *last = *v;
                }
                row = row
                    .windows(2)
                    .map(|w| match w {
                        [a, b] => (*a + *b) * half,
                        _ => Ivl::whole(),
                    })
                    .collect();
            }
        }
        (lo, hi)
    }
}

/// `C(n, i)`, exact for the degrees here.
fn binomial(n: usize, i: usize) -> f64 {
    let mut c = 1.0_f64;
    for j in 1..=i {
        c = c * (n + 1 - j) as f64 / j as f64;
    }
    c
}

/// The Bernstein coefficients of the product of two polynomials in Bernstein form [2].
fn product(a: &Grid, b: &Grid) -> Grid {
    let (du, dv) = (a.du + b.du, a.dv + b.dv);
    let mut c = vec![Ivl::from(0.0); (du + 1) * (dv + 1)];
    for i in 0..=a.du {
        for k in 0..=b.du {
            let wu = binomial(a.du, i) * binomial(b.du, k);
            for j in 0..=a.dv {
                for l in 0..=b.dv {
                    let w = Ivl::from(wu * binomial(a.dv, j) * binomial(b.dv, l))
                        / Ivl::from(binomial(du, i + k) * binomial(dv, j + l));
                    if let Some(s) = c.get_mut((i + k) * (dv + 1) + j + l) {
                        *s = *s + w * a.at(i, j) * b.at(k, l);
                    }
                }
            }
        }
    }
    Grid { du, dv, c }
}

/// A homogeneous control point.
type H = [Ivl; 4];

/// The Bézier pieces of the B-spline of degree `p` on `knots` with the control points `pts`
/// [1, A5.6], in intervals. `None` unless its knots number its points plus its order and
/// both its ends are clamped.
fn bezier_pieces(p: usize, knots: &[f64], pts: &[H]) -> Option<Vec<Vec<H>>> {
    let kn = |i: usize| knots.get(i).copied();
    let m = knots.len().checked_sub(1)?;
    if p == 0 || knots.len() != pts.len() + p + 1 || pts.len() <= p {
        return None;
    }
    let (first, last) = (kn(0)?, kn(m)?);
    if (0..=p).any(|i| kn(i) != Some(first) || kn(m - i) != Some(last))
        || first.partial_cmp(&last) != Some(std::cmp::Ordering::Less)
    {
        return None;
    }
    let zero = [Ivl::from(0.0); 4];
    let mix = |alpha: Ivl, x: H, y: H| -> H {
        let beta = Ivl::from(1.0) - alpha;
        [0, 1, 2, 3].map(|c| {
            alpha * x.get(c).copied().unwrap_or(Ivl::whole())
                + beta * y.get(c).copied().unwrap_or(Ivl::whole())
        })
    };
    let mut pieces = Vec::new();
    let mut q: Vec<H> = pts.get(..=p)?.to_vec();
    let (mut a, mut b) = (p, p + 1);
    while b < m {
        let i = b;
        while b < m && kn(b + 1) == kn(b) {
            b += 1;
        }
        let mult = b - i + 1;
        let mut next = vec![zero; p + 1];
        if mult < p {
            let numer = Ivl::from(kn(b)?) - Ivl::from(kn(a)?);
            let mut alphas = vec![Ivl::from(0.0); p + 1];
            for j in (mult + 1..=p).rev() {
                *alphas.get_mut(j - mult - 1)? =
                    numer / (Ivl::from(kn(a + j)?) - Ivl::from(kn(a)?));
            }
            let r = p - mult;
            for j in 1..=r {
                let (save, s) = (r - j, mult + j);
                for k in (s..=p).rev() {
                    let alpha = *alphas.get(k - s)?;
                    *q.get_mut(k)? = mix(alpha, *q.get(k)?, *q.get(k - 1)?);
                }
                *next.get_mut(save)? = *q.get(p)?;
            }
        }
        pieces.push(std::mem::take(&mut q));
        if b < m {
            for k in p - mult.min(p)..=p {
                *next.get_mut(k)? = *pts.get(b - p + k)?;
            }
            q = next;
            a = b;
            b += 1;
        }
    }
    Some(pieces)
}

/// The homogeneous Bernstein grids `(X, Y, Z, W)` of each Bézier patch of a surface's net
/// (its points `u`-major, as [`Nurbs`] keeps them).
pub fn surface_patches(n: &Nurbs) -> Option<Vec<[Grid; 4]>> {
    let point = |i: usize, j: usize| -> Option<H> {
        let at = 4 * (i * n.nv + j);
        let c = |o: usize| n.pw.get(at + o).copied().map(Ivl::from);
        Some([c(0)?, c(1)?, c(2)?, c(3)?])
    };
    // each row of fixed v index cut along u: rows[j][su][iu]
    let mut rows = Vec::new();
    for j in 0..n.nv {
        let row: Option<Vec<H>> = (0..n.nu).map(|i| point(i, j)).collect();
        rows.push(bezier_pieces(n.p, &n.u, &row?)?);
    }
    let spans_u = rows.first()?.len();
    let mut out = Vec::new();
    for su in 0..spans_u {
        // each column of the u piece cut along v: columns[iu][sv][jv]
        let mut columns = Vec::new();
        for iu in 0..=n.p {
            let column: Option<Vec<H>> = rows
                .iter()
                .map(|r| r.get(su).and_then(|piece| piece.get(iu)).copied())
                .collect();
            columns.push(bezier_pieces(n.q, &n.v, &column?)?);
        }
        let spans_v = columns.first()?.len();
        for sv in 0..spans_v {
            let grid = |c: usize| -> Option<Grid> {
                let mut g = Vec::new();
                for col in &columns {
                    for jv in 0..=n.q {
                        g.push(*col.get(sv)?.get(jv)?.get(c)?);
                    }
                }
                Some(Grid {
                    du: n.p,
                    dv: n.q,
                    c: g,
                })
            };
            out.push([grid(0)?, grid(1)?, grid(2)?, grid(3)?]);
        }
    }
    Some(out)
}

/// The homogeneous Bernstein grids of each Bézier piece of a curve (degree 0 in v). Its
/// homogeneous points are rebuilt from its Euclidean points and weights and so widened by
/// their rounding.
pub fn curve_pieces(cn: &NurbsCurve) -> Option<Vec<[Grid; 4]>> {
    let pts: Option<Vec<H>> = (0..cn.n)
        .map(|i| {
            let c = |o: usize| cn.pw.get(4 * i + o).copied().map(|v| Ivl::checked(v, v));
            Some([c(0)?, c(1)?, c(2)?, c(3)?])
        })
        .collect();
    let pieces = bezier_pieces(cn.p, &cn.u, &pts?)?;
    Some(
        pieces
            .into_iter()
            .map(|piece| {
                [0, 1, 2, 3].map(|c| Grid {
                    du: cn.p,
                    dv: 0,
                    c: piece
                        .iter()
                        .map(|h| h.get(c).copied().unwrap_or(Ivl::whole()))
                        .collect(),
                })
            })
            .collect(),
    )
}

/// A cylinder or a cone: a point on its axis, the axis' direction, the radius at that point and
/// how much the radius grows per unit of height along the axis (0: a cylinder).
#[derive(Clone, Copy, Debug)]
pub struct Cylinder {
    pub origin: Point3,
    pub axis: Vec3,
    pub radius: f64,
    pub slope: f64,
}

fn iv(v: Vec3) -> [Ivl; 3] {
    [Ivl::from(v.x), Ivl::from(v.y), Ivl::from(v.z)]
}

fn dot(a: [Ivl; 3], b: [Ivl; 3]) -> Ivl {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// The halving direction for a piece at `depth`: u and v in turn on a patch, u on a curve.
fn along_u(g: &Grid, depth: u32) -> bool {
    g.dv == 0 || (g.du > 0 && depth % 2 == 0)
}

/// Whether every point of the piece `h` lies within `most` of the cylinder or cone (see the
/// module), halving it within `budget`.
pub fn within(h: &[Grid; 4], c: &Cylinder, most: f64, budget: &mut usize) -> bool {
    let [x, y, z, w] = h;
    let o = iv(c.origin);
    let a = iv(c.axis);
    let a2 = dot(a, a);
    let l = [
        x.zip(w, |x, w| x - w * o[0]),
        y.zip(w, |y, w| y - w * o[1]),
        z.zip(w, |z, w| z - w * o[2]),
    ];
    let along = l[0]
        .map(|v| v * a[0])
        .zip(&l[1].map(|v| v * a[1]), |p, q| p + q)
        .zip(&l[2].map(|v| v * a[2]), |p, q| p + q);
    // the radius at each point's height, times its weight
    let radius = w
        .map(|w| w * Ivl::from(c.radius))
        .zip(&along.map(|h| h * Ivl::from(c.slope)), |p, q| p + q);
    let squares = product(&l[0], &l[0])
        .zip(&product(&l[1], &l[1]), |p, q| p + q)
        .zip(&product(&l[2], &l[2]), |p, q| p + q);
    let d = squares
        .map(|v| v * a2)
        .zip(&product(&along, &along), |p, q| p - q)
        .zip(&product(&radius, &radius).map(|v| v * a2), |p, q| p - q);
    let least = |g: &Grid| g.c.iter().map(|v| v.lo).fold(f64::INFINITY, f64::min);
    let above_zero = |v: f64| v.partial_cmp(&0.0) == Some(std::cmp::Ordering::Greater);
    let mut work = vec![(d, w.clone(), radius, 0_u32)];
    while let Some((d, w, radius, depth)) = work.pop() {
        let (wmin, rmin) = (least(&w), least(&radius));
        let dmax = d.c.iter().map(|v| v.mag()).fold(0.0_f64, f64::max);
        let room = Ivl::from(most) * Ivl::from(wmin) * a2 * Ivl::from(rmin);
        if wmin > 0.0 && rmin > 0.0 && dmax.is_finite() && dmax <= room.lo {
            continue;
        }
        if depth >= MAX_DEPTH || *budget == 0 || !above_zero(wmin) || !above_zero(rmin) {
            return false;
        }
        *budget -= 1;
        let u = along_u(&d, depth);
        let (d0, d1) = d.halves(u);
        let (w0, w1) = w.halves(u);
        let (r0, r1) = radius.halves(u);
        work.push((d0, w0, r0, depth + 1));
        work.push((d1, w1, r1, depth + 1));
    }
    true
}

/// The Euclidean control points of a piece, less `o`.
fn points(h: &[Grid; 4], o: [Ivl; 3]) -> Vec<[Ivl; 3]> {
    let [x, y, z, w] = h;
    x.c.iter()
        .zip(&y.c)
        .zip(&z.c)
        .zip(&w.c)
        .map(|(((&x, &y), &z), &w)| [x / w - o[0], y / w - o[1], z / w - o[2]])
        .collect()
}

/// The piece's heights along `c`'s axis (`(p - o) . axis`), enclosed by its control points'.
pub fn heights(h: &[Grid; 4], c: &Cylinder) -> Ivl {
    let a = iv(c.axis);
    points(h, iv(c.origin))
        .into_iter()
        .map(|p| dot(p, a))
        .reduce(Ivl::hull)
        .unwrap_or(Ivl::whole())
}

/// Whether the piece keeps clear of the half-plane from the axis through `o` towards `x`
/// (`y` the axis across it), halving it within `budget`: each part's control points all on
/// one side of the plane across `y`, or all behind the axis along `x`.
pub fn clear_of(h: &[Grid; 4], o: Point3, x: Vec3, y: Vec3, budget: &mut usize) -> bool {
    let (o, x, y) = (iv(o), iv(x), iv(y));
    let mut work = vec![(h.clone(), 0_u32)];
    while let Some((h, depth)) = work.pop() {
        let pts = points(&h, o);
        let across: Vec<Ivl> = pts.iter().map(|&p| dot(p, y)).collect();
        let ahead: Vec<Ivl> = pts.iter().map(|&p| dot(p, x)).collect();
        if across.iter().all(|v| v.lo > 0.0)
            || across.iter().all(|v| v.hi < 0.0)
            || ahead.iter().all(|v| v.hi < 0.0)
        {
            continue;
        }
        if depth >= MAX_DEPTH || *budget == 0 {
            return false;
        }
        *budget -= 1;
        let u = along_u(&h[0], depth);
        let halves = [0, 1, 2, 3].map(|c| h.get(c).map(|g| g.halves(u)));
        let mut lo = Vec::new();
        let mut hi = Vec::new();
        for half in halves {
            let Some((a, b)) = half else { return false };
            lo.push(a);
            hi.push(b);
        }
        for part in [lo, hi] {
            let Ok(part) = <[Grid; 4]>::try_from(part) else {
                return false;
            };
            work.push((part, depth + 1));
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The patch of a cylinder of radius `r` about Z: a rational quadratic quarter arc in u
    /// from angle 0 to 90 degrees, raised linearly in v from 0 to `height`, its v knots
    /// `v_knots` (degree 1, clamped) and its rows (one per v control point) pushed `push[j]`
    /// out from the axis.
    fn quarter_wall(r: f64, height: f64, v_knots: &[f64], push: &[f64]) -> Nurbs {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let nv = push.len();
        let mut pw = Vec::new();
        for (i, (px, py, wi)) in [(1.0, 0.0, 1.0), (1.0, 1.0, w), (0.0, 1.0, 1.0)]
            .into_iter()
            .enumerate()
        {
            let _ = i;
            for (j, &out) in push.iter().enumerate() {
                let t = (j as f64) / ((nv - 1) as f64);
                let rr = r + out;
                pw.extend_from_slice(&[px * rr * wi, py * rr * wi, t * height * wi, wi]);
            }
        }
        Nurbs {
            p: 2,
            q: 1,
            nu: 3,
            nv,
            u: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v: v_knots.to_vec(),
            pw,
        }
    }

    fn about_z(r: f64) -> Cylinder {
        Cylinder {
            origin: Point3::new(0.0, 0.0, 0.0),
            axis: Vec3::new(0.0, 0.0, 1.0),
            radius: r,
            slope: 0.0,
        }
    }

    /// A quarter of the cone of radius 10 at z = 0 and 5 at z = 10 lies on it, and not on the
    /// cone 0.001 wider at the top (its radius there 5.001); a cone whose apex the piece
    /// reaches proves nothing.
    #[test]
    fn a_cone_wall_is_proved_on_its_cone_only() {
        let n = quarter_wall(10.0, 10.0, &[0.0, 0.0, 1.0, 1.0], &[0.0, -5.0]);
        let on = |slope: f64| {
            let cone = Cylinder {
                slope,
                ..about_z(10.0)
            };
            let mut budget = PIECE_BUDGET;
            surface_patches(&n)
                .expect("patches")
                .iter()
                .all(|p| within(p, &cone, 1e-7, &mut budget))
        };
        assert!(on(-0.5));
        assert!(!on(-0.499_9));
        assert!(!on(-1.0));
    }

    /// Bézier extraction keeps the surface: a B-spline of two v spans gives two patches
    /// whose corner points are the net's.
    #[test]
    fn a_net_is_cut_into_its_patches() {
        let n = quarter_wall(8.0, 10.0, &[0.0, 0.0, 0.5, 1.0, 1.0], &[0.0, 0.0, 0.0]);
        let patches = surface_patches(&n).expect("patches");
        assert_eq!(patches.len(), 2);
        let [x, _, z, w] = &patches[1];
        // the second patch starts at the middle row: (8, 0, 5), weight 1
        assert!((x.at(0, 0).mid() - 8.0).abs() < 1e-12 && (w.at(0, 0).mid() - 1.0).abs() < 1e-12);
        assert!((z.at(0, 0).mid() - 5.0).abs() < 1e-12);
    }

    /// An exact cylinder wall is within any positive bound; a wall half a unit out is not
    /// within a tenth.
    #[test]
    fn an_exact_wall_is_within_and_an_offset_one_is_not() {
        let n = quarter_wall(8.0, 10.0, &[0.0, 0.0, 0.5, 1.0, 1.0], &[0.0, 0.0, 0.0]);
        let mut budget = PIECE_BUDGET;
        for p in surface_patches(&n).expect("patches") {
            assert!(within(&p, &about_z(8.0), 1e-9, &mut budget));
            assert!(!within(&p, &about_z(8.5), 0.1, &mut budget));
            let h = heights(&p, &about_z(8.0));
            assert!(h.lo >= -1e-12 && h.hi <= 10.0 + 1e-12, "{h:?}");
        }
    }

    /// A bump of 0.01 on a knot span of width 1e-4 in the middle of the wall's height: every
    /// point of a sampling grid of any modest size misses it, the enclosure does not.
    #[test]
    fn a_narrow_bump_between_samples_is_not_within() {
        let v = [0.0, 0.0, 0.5, 0.50005, 0.5001, 1.0, 1.0];
        let n = quarter_wall(8.0, 10.0, &v, &[0.0, 0.0, 0.01, 0.0, 0.0]);
        let mut budget = PIECE_BUDGET;
        let proved = surface_patches(&n)
            .expect("patches")
            .iter()
            .all(|p| within(p, &about_z(8.0), 1e-3, &mut budget));
        assert!(!proved, "the bump strays 0.01 from the cylinder");
    }

    /// The quarter wall from 0 to 90 degrees is clear of the half-plane at 180 and at 225
    /// degrees, not of the one at 45.
    #[test]
    fn a_wall_is_clear_of_a_seam_outside_it() {
        let n = quarter_wall(8.0, 10.0, &[0.0, 0.0, 1.0, 1.0], &[0.0, 0.0]);
        let o = Point3::new(0.0, 0.0, 0.0);
        let z = Vec3::new(0.0, 0.0, 1.0);
        let seam = |deg: f64| {
            let (s, c) = crate::math::det::sin_cos(deg.to_radians());
            let x = Vec3::new(c, s, 0.0);
            (x, z.cross(x))
        };
        let patches = surface_patches(&n).expect("patches");
        for (deg, clear) in [(180.0, true), (225.0, true), (45.0, false)] {
            let (x, y) = seam(deg);
            let mut budget = PIECE_BUDGET;
            assert_eq!(
                patches.iter().all(|p| clear_of(p, o, x, y, &mut budget)),
                clear,
                "{deg}"
            );
        }
    }
}
