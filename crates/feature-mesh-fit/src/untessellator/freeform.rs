//! Freeform groups as B-spline surfaces (not in the studio).
//!
//! A group no analytic surface fits is described by the simplest of the forms STEP writes a freeform face as:
//!
//! - Extrusion (SURFACE_OF_LINEAR_EXTRUSION): a B-spline profile curve swept along a direction. A spur gear's
//!   tooth flank, an involute tessellated as flat strips along the axis, is one. Fitted here.
//! - Revolution (SURFACE_OF_REVOLUTION): a B-spline profile spun round an axis. A stub: never matched yet.
//! - Ruled: straight lines between two B-spline curves, as STEP writes it: a B_SPLINE_SURFACE_WITH_KNOTS of degree
//!   1 across (form RULED_SURF). A strip of facets between two rows of vertices (a bevel gear's tooth flank between
//!   its inner and outer ends) is one, when a B-spline curve on shared knots holds each row.
//! - Patch (B_SPLINE_SURFACE_WITH_KNOTS): a general grid of control points. Fitted as a height field: a bicubic
//!   B-spline of the height over the group's own plane, which is exactly a B-spline surface whose control points
//!   stand over the knot averages (Greville points) of that plane.
//!
//! An extrusion is found when every facet's normal is square to one direction (the smallest eigenvector of the
//! normals' spread), the vertices projected across it fall on one open profile (their projections coincide in
//! profile points, joined by the mesh's edges into a chain), and a clamped cubic B-spline through that profile, with
//! as few control points as will do, holds every vertex within the tolerance (Mesh::exact).

use super::geom::*;
use super::mesh::Mesh;
use super::paint::Group;
use super::par::par_map;
use cad_geom::det::DetMath;
use solidcraft_math::sort::SliceSort as _;
use std::collections::HashMap;

/// A facet belongs to an extrusion along d only when its normal is this square to d (|n . d|, about 1 degree).
const SQUARE: f64 = 0.0175;
/// An edge runs along an extrusion's direction within about 1, then 0.1 degree (|cos|), refining it.
const EDGE_ALONG: [f64; 2] = [0.99985, 0.9999985];
/// The most control points a profile ordered along its main direction (not one chain of edges) may take.
const MAIN_ORDER_CONTROL: usize = 64;
/// Projected vertices this close (x the diagonal) are one profile point.
const SAME_POINT: f64 = 1e-7;
/// The profile's degree (fewer points than this + 1: one less).
const DEGREE: usize = 3;
/// Rounds of parameter correction (each point's parameter moved to its nearest point on the curve, then refitted).
const CORRECTIONS: usize = 3;

/// A facet of a ruled strip has an edge on a row: its shortest, at most this share of its next shortest.
const STRIP_EDGE: f64 = 0.25;
/// A ruled surface's rows of vertices end at a turn sharper than this (degrees): past it a row runs along a side.
const ROW_CORNER: f64 = 20.0;
/// A patch's facets all face its plane's normal side at least this much (cos, about 75 degrees): one height a point.
const HEIGHT_FIELD: f64 = 0.26;
/// A patch's control grid: from 4 x 4 up to this many control points along its longer side.
const PATCH_SIDE: usize = 12;
/// A patch has at most this share of its distinct vertices as control points: fewer than that and any points fit.
const PATCH_FILL: f64 = 0.5;
/// The weight of a patch's smoothness (second differences of its heights) against its data, x the data's mean.
const PATCH_SMOOTH: f64 = 1e-6;

/// The forms a freeform group can take, simplest first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FreeformKind {
    Extrusion,
    Revolution,
    Ruled,
    Patch,
}

impl FreeformKind {
    pub const ALL: [FreeformKind; 4] = [FreeformKind::Extrusion, FreeformKind::Revolution, FreeformKind::Ruled, FreeformKind::Patch];

    pub fn name(self) -> &'static str {
        match self {
            FreeformKind::Extrusion => "extrusion",
            FreeformKind::Revolution => "revolution",
            FreeformKind::Ruled => "ruled",
            FreeformKind::Patch => "patch",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            FreeformKind::Extrusion => "Extrusion",
            FreeformKind::Revolution => "Revolution",
            FreeformKind::Ruled => "Ruled",
            FreeformKind::Patch => "Patch",
        }
    }

    pub fn rank(self) -> usize {
        self as usize
    }
}

/// The freeform forms a run may fit (Mesh::freeform): none by default, so every face is an analytic primitive or
/// has no surface; `untessellator --freeform <kinds>` (a hint in ci/hints.tsv) allows some for a part that has
/// them. A form not allowed is not tried: a group it would have held stays a patch with no surface.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FreeformKinds(u8);

impl FreeformKinds {
    pub const NONE: FreeformKinds = FreeformKinds(0);
    pub const ALL: FreeformKinds = FreeformKinds(0b1111);

    pub fn allows(self, k: FreeformKind) -> bool {
        self.0 & (1 << k.rank()) != 0
    }

    pub fn with(self, k: FreeformKind) -> FreeformKinds {
        FreeformKinds(self.0 | (1 << k.rank()))
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// From a comma-separated list of kinds (extrusion, revolution, ruled, patch), `all` or `none`.
    pub fn parse(text: &str) -> Result<FreeformKinds, String> {
        let mut out = FreeformKinds::NONE;
        for w in text.split(',').map(str::trim) {
            out = match w {
                "all" => FreeformKinds::ALL,
                "none" => out,
                w => match FreeformKind::ALL.iter().find(|k| k.name() == w) {
                    Some(&k) => out.with(k),
                    None => return Err(format!("unknown freeform kind {w:?} (extrusion, revolution, ruled, patch, all, none)")),
                },
            };
        }
        Ok(out)
    }
}

impl std::fmt::Display for FreeformKinds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let names: Vec<&str> = FreeformKind::ALL.iter().filter(|&&k| self.allows(k)).map(|k| k.name()).collect();
        if names.is_empty() { write!(f, "none") } else { write!(f, "{}", names.join(",")) }
    }
}

/// A clamped B-spline curve in a plane.
#[derive(Clone, Debug)]
pub struct BSpline2 {
    pub degree: usize,
    pub knots: Vec<f64>,
    pub points: Vec<[f64; 2]>,
}

impl BSpline2 {
    pub fn eval(&self, t: f64) -> [f64; 2] {
        let s = knot_span(&self.knots, self.points.len(), self.degree, t);
        let b = basis_at(&self.knots, self.degree, s, t);
        let mut out = [0.0; 2];
        for (j, w) in b.iter().enumerate() {
            let q = self.points[s - self.degree + j];
            out[0] += w * q[0];
            out[1] += w * q[1];
        }
        out
    }

    /// The parameter of the curve's nearest point to q, and its distance: the best of a dense sampling, refined by
    /// Newton steps on the squared distance.
    pub fn nearest(&self, q: [f64; 2]) -> (f64, f64) {
        self.nearest_among(q, &self.samples())
    }

    /// The curve at nearest's sampling parameters, i / (16 x its control points) for i = 0 ..= that: the same for
    /// every point, so made once for many.
    fn samples(&self) -> Vec<[f64; 2]> {
        let n = 16 * self.points.len();
        (0..=n).map(|i| self.eval(i as f64 / n as f64)).collect()
    }

    /// nearest, with the curve's samples made beforehand.
    fn nearest_among(&self, q: [f64; 2], samples: &[[f64; 2]]) -> (f64, f64) {
        let at = |c: [f64; 2]| (c[0] - q[0]).det_powi(2) + (c[1] - q[1]).det_powi(2);
        let sampled = |i: usize| samples.get(i).map_or(f64::INFINITY, |&c| at(c));
        let (t, d) = minimise_sampled(|t: f64| at(self.eval(t)), sampled, 16 * self.points.len());
        (t, d.sqrt())
    }
}

/// A profile swept along a direction: points p = profile(s) in the (u, v) plane, plus h along `direction`, for h in
/// from ..= to.
#[derive(Clone, Debug)]
pub struct Extrusion {
    pub direction: V3,
    pub u: V3,
    pub v: V3,
    pub from: f64,
    pub to: f64,
    pub profile: BSpline2,
}

impl Extrusion {
    fn project(&self, q: V3) -> [f64; 2] {
        [dot(q, self.u), dot(q, self.v)]
    }

    pub fn distance(&self, q: V3) -> f64 {
        self.profile.nearest(self.project(q)).1
    }

    /// A profile control point in space, on the extrusion's start plane.
    pub fn control_point(&self, i: usize) -> V3 {
        let p = self.profile.points[i];
        add(add(scale(self.u, p[0]), scale(self.v, p[1])), scale(self.direction, self.from))
    }
}

/// The clamped uniform knots of `n` control points of degree `p`, on 0 ..= 1.
fn uniform_knots(n: usize, p: usize) -> Vec<f64> {
    let mut k = vec![0.0; p + 1];
    for j in 1..n - p {
        k.push(j as f64 / (n - p) as f64);
    }
    k.extend(std::iter::repeat_n(1.0, p + 1));
    k
}

/// The knot span of `knots` (n control points, degree p) holding t, clamped to the ends.
fn knot_span(knots: &[f64], n: usize, p: usize, t: f64) -> usize {
    if t >= knots[n] {
        return n - 1;
    }
    if t <= knots[p] {
        return p;
    }
    knots[..n].partition_point(|&k| k <= t) - 1
}

/// The nonzero basis functions at t for control points span - p ..= span (The NURBS Book, A2.2).
fn basis_at(knots: &[f64], p: usize, span: usize, t: f64) -> Basis {
    let mut n = [0.0; DEGREE + 1];
    let (mut left, mut right) = ([0.0; DEGREE + 1], [0.0; DEGREE + 1]);
    n[0] = 1.0;
    for j in 1..=p {
        left[j] = t - knots[span + 1 - j];
        right[j] = knots[span + j] - t;
        let mut saved = 0.0;
        for r in 0..j {
            let den = right[r + 1] + left[j - r];
            let tmp = if den != 0.0 { n[r] / den } else { 0.0 };
            n[r] = saved + right[r + 1] * tmp;
            saved = left[j - r] * tmp;
        }
        n[j] = saved;
    }
    Basis { w: n, len: p + 1 }
}

/// The p + 1 weights basis_at gives, on the stack (degree DEGREE at most).
struct Basis {
    w: [f64; DEGREE + 1],
    len: usize,
}

impl std::ops::Deref for Basis {
    type Target = [f64];
    fn deref(&self) -> &[f64] {
        &self.w[..self.len]
    }
}

/// A B-spline surface as a height field: the point at plane coordinates (a, b) is origin + a u + b v + f(a, b) w,
/// f a bicubic B-spline over a in `a` and b in `b` (its knots on 0 ..= 1 across them). That is a B-spline surface
/// (STEP's B_SPLINE_SURFACE_WITH_KNOTS) with the same knots, its control points over the knots' Greville points.
#[derive(Clone, Debug)]
pub struct Patch {
    pub origin: V3,
    pub u: V3,
    pub v: V3,
    pub w: V3,
    pub a: [f64; 2],
    pub b: [f64; 2],
    pub degree: usize,
    pub knots_u: Vec<f64>,
    pub knots_v: Vec<f64>,
    /// nu x nv heights, row i (along u) after row.
    pub heights: Vec<f64>,
    pub nu: usize,
    pub nv: usize,
}

impl Patch {
    /// The basis weights at (s, t) on 0 ..= 1: (first u index, u weights, first v index, v weights).
    fn weights(&self, s: f64, t: f64) -> (usize, Basis, usize, Basis) {
        let p = self.degree;
        let su = knot_span(&self.knots_u, self.nu, p, s);
        let sv = knot_span(&self.knots_v, self.nv, p, t);
        (su - p, basis_at(&self.knots_u, p, su, s), sv - p, basis_at(&self.knots_v, p, sv, t))
    }

    fn height(&self, s: f64, t: f64) -> f64 {
        let (i0, wu, j0, wv) = self.weights(s, t);
        let mut h = 0.0;
        for (i, x) in wu.iter().enumerate() {
            for (j, y) in wv.iter().enumerate() {
                h += x * y * self.heights[(i0 + i) * self.nv + j0 + j];
            }
        }
        h
    }

    /// (s, t) on 0 ..= 1 across the patch, and the height, of a point.
    fn local(&self, q: V3) -> (f64, f64, f64) {
        let d = sub(q, self.origin);
        ((dot(d, self.u) - self.a[0]) / (self.a[1] - self.a[0]), (dot(d, self.v) - self.b[0]) / (self.b[1] - self.b[0]), dot(d, self.w))
    }

    /// A point's distance from the surface: its height off it, over the slope there (exact to first order).
    pub fn distance(&self, q: V3) -> f64 {
        let (s, t, h) = self.local(q);
        let (s, t) = (s.clamp(0.0, 1.0), t.clamp(0.0, 1.0));
        let e = 1e-6;
        let f = self.height(s, t);
        let fa =
            (self.height((s + e).min(1.0), t) - self.height((s - e).max(0.0), t)) / ((s + e).min(1.0) - (s - e).max(0.0)) / (self.a[1] - self.a[0]);
        let fb =
            (self.height(s, (t + e).min(1.0)) - self.height(s, (t - e).max(0.0))) / ((t + e).min(1.0) - (t - e).max(0.0)) / (self.b[1] - self.b[0]);
        (h - f).abs() / (1.0 + fa * fa + fb * fb).sqrt()
    }

    /// Control point (i, j) in space: over the Greville point of its knots, at its height.
    pub fn control_point(&self, i: usize, j: usize) -> V3 {
        let p = self.degree;
        let greville = |k: &[f64], i: usize| k[i + 1..=i + p].iter().sum::<f64>() / p as f64;
        let a = self.a[0] + greville(&self.knots_u, i) * (self.a[1] - self.a[0]);
        let b = self.b[0] + greville(&self.knots_v, j) * (self.b[1] - self.b[0]);
        add(add(self.origin, add(scale(self.u, a), scale(self.v, b))), scale(self.w, self.heights[i * self.nv + j]))
    }
}

/// A clamped B-spline curve in space.
#[derive(Clone, Debug)]
pub struct BSpline3 {
    pub degree: usize,
    pub knots: Vec<f64>,
    pub points: Vec<V3>,
}

impl BSpline3 {
    pub fn eval(&self, t: f64) -> V3 {
        let n = self.points.len();
        let s = knot_span(&self.knots, n, self.degree, t);
        let b = basis_at(&self.knots, self.degree, s, t);
        let mut out = [0.0; 3];
        for (j, w) in b.iter().enumerate() {
            out = add(out, scale(self.points[s - self.degree + j], *w));
        }
        out
    }
}

/// The parameter in 0 ..= 1 minimising `d2` (a squared distance along a curve): the best of `samples` + 1, refined
/// by Newton steps.
fn minimise(d2: impl Fn(f64) -> f64, samples: usize) -> (f64, f64) {
    minimise_sampled(&d2, |i| d2(if i == 0 { 0.0 } else { i as f64 / samples as f64 }), samples)
}

/// minimise, with `sampled(i)` d2 at the i-th sample (i / samples; 0 at 0), as when it is known beforehand.
fn minimise_sampled(d2: impl Fn(f64) -> f64, sampled: impl Fn(usize) -> f64, samples: usize) -> (f64, f64) {
    let mut best = (0.0, sampled(0));
    for i in 1..=samples {
        let t = i as f64 / samples as f64;
        let d = sampled(i);
        if d < best.1 {
            best = (t, d);
        }
    }
    let h = 1e-6;
    let mut t = best.0;
    for _ in 0..12 {
        let (a, b, c) = (d2((t - h).max(0.0)), d2(t), d2((t + h).min(1.0)));
        let (g, k) = ((c - a) / (2.0 * h), (c - 2.0 * b + a) / (h * h));
        if !(k > 0.0) {
            break;
        }
        let next = (t - g / k).clamp(0.0, 1.0);
        let done = (next - t).abs() < 1e-14;
        t = next;
        if done {
            break;
        }
    }
    if d2(t) > best.1 {
        t = best.0;
    }
    (t, d2(t))
}

/// Straight lines between two B-spline curves on the same knots: the point at (s, t) is (1 - t) first(s) + t
/// second(s). As a B-spline surface: degree (p, 1), the two curves' control points its two rows.
#[derive(Clone, Debug)]
pub struct Ruled {
    pub first: BSpline3,
    pub second: BSpline3,
}

impl Ruled {
    /// The nearest point's squared distance on the line at s.
    fn d2_at(&self, s: f64, q: V3) -> f64 {
        let (a, b) = (self.first.eval(s), self.second.eval(s));
        let ab = sub(b, a);
        let l2 = dot(ab, ab);
        let t = if l2 > 0.0 { (dot(sub(q, a), ab) / l2).clamp(0.0, 1.0) } else { 0.0 };
        let c = add(a, scale(ab, t));
        dot(sub(q, c), sub(q, c))
    }

    pub fn distance(&self, q: V3) -> f64 {
        minimise(|s| self.d2_at(s, q), 16 * self.first.points.len()).1.sqrt()
    }
}

/// A fitted freeform surface.
#[derive(Clone, Debug)]
pub enum FreeformSurface {
    Extrusion(Extrusion),
    Ruled(Ruled),
    Patch(Patch),
}

impl FreeformSurface {
    pub fn distance(&self, q: V3) -> f64 {
        match self {
            FreeformSurface::Extrusion(e) => e.distance(q),
            FreeformSurface::Ruled(r) => r.distance(q),
            FreeformSurface::Patch(p) => p.distance(q),
        }
    }

    /// A facet with normal n faces along the surface (within the angle whose sine is `sin_tol`): square to an
    /// extrusion's direction.
    pub fn faces_along(&self, n: V3, sin_tol: f64) -> bool {
        match self {
            FreeformSurface::Extrusion(e) => dot(n, e.direction).abs() <= sin_tol,
            // a ruled surface or a patch takes no facets from its neighbours (refine.rs): its own fit is all it holds
            FreeformSurface::Ruled(_) | FreeformSurface::Patch(_) => false,
        }
    }
}

/// A freeform group's form, and its surface once fitted (None: a stub).
#[derive(Clone, Debug)]
pub struct Freeform {
    pub kind: FreeformKind,
    pub surface: Option<FreeformSurface>,
}

/// Clamped cubic (or lower) B-spline with `n` control points approximating `pts` at parameters `t` (both ends
/// interpolated, the rest least squares; knots by averaging, The NURBS Book 9.69).
fn least_squares(pts: &[[f64; 2]], t: &[f64], n: usize) -> Option<BSpline2> {
    let m = pts.len() - 1;
    let p = DEGREE.min(n - 1);
    let knots = averaged_knots(t, n, p);
    let mut curve = BSpline2 { degree: p, knots, points: vec![[0.0; 2]; n] };
    curve.points[0] = pts[0];
    curve.points[n - 1] = pts[m];
    if n <= 2 {
        return Some(curve);
    }
    // rows: the interior points; columns: the interior control points
    let k = n - 2;
    let mut a = vec![vec![0.0; k]; k];
    let mut b = [vec![0.0; k], vec![0.0; k]];
    for r in 1..m {
        let s = knot_span(&curve.knots, n, p, t[r]);
        let w = basis_at(&curve.knots, p, s, t[r]);
        let mut row = vec![0.0; n];
        for (j, x) in w.iter().enumerate() {
            row[s - p + j] = *x;
        }
        let rhs = [pts[r][0] - row[0] * pts[0][0] - row[n - 1] * pts[m][0], pts[r][1] - row[0] * pts[0][1] - row[n - 1] * pts[m][1]];
        for i in 0..k {
            if row[i + 1] == 0.0 {
                continue;
            }
            for j in 0..k {
                a[i][j] += row[i + 1] * row[j + 1];
            }
            b[0][i] += row[i + 1] * rhs[0];
            b[1][i] += row[i + 1] * rhs[1];
        }
    }
    let x = solve_n(&a, &b[0])?;
    let y = solve_n(&a, &b[1])?;
    for i in 0..k {
        curve.points[i + 1] = [x[i], y[i]];
    }
    Some(curve)
}

/// The fewest-control-point B-spline holding every one of `pts` within `tol` (None: not even through every point),
/// trying every count of control points in turn; with `search` (points ordered along their main direction), at most
/// MAIN_ORDER_CONTROL of them.
fn fit_profile(pts: &[[f64; 2]], tol: f64, search: bool) -> Option<BSpline2> {
    let m = pts.len() - 1;
    // chord-length parameters
    let mut t = vec![0.0; m + 1];
    for i in 1..=m {
        t[i] = t[i - 1] + ((pts[i][0] - pts[i - 1][0]).det_hypot(pts[i][1] - pts[i - 1][1]));
    }
    let len = t[m];
    if !(len > 0.0) {
        return None;
    }
    for x in t.iter_mut() {
        *x /= len;
    }
    // every point within tol (stops at the first that is not)
    let held = |c: &BSpline2| {
        let samples = c.samples();
        pts.iter().all(|&q| !(c.nearest_among(q, &samples).1 > tol))
    };
    let fit = |n: usize| -> Option<BSpline2> {
        let mut tt = t.clone();
        let mut c = least_squares(pts, &tt, n)?;
        for _ in 0..CORRECTIONS {
            if held(&c) {
                return Some(c);
            }
            let samples = c.samples();
            for (i, q) in pts.iter().enumerate().take(m).skip(1) {
                tt[i] = c.nearest_among(*q, &samples).0;
            }
            // parameters must stay in order for the knots
            if tt.windows(2).any(|w| w[1] <= w[0]) {
                break;
            }
            match least_squares(pts, &tt, n) {
                Some(next) => c = next,
                None => break,
            }
        }
        held(&c).then_some(c)
    };
    let most = if search { MAIN_ORDER_CONTROL.min(m + 1) } else { m + 1 };
    (2..=most).find_map(fit)
}

/// The points of an open chain in order: two ends, every other point between two neighbours (None: not one chain).
fn chain(links: &[Vec<usize>], n: usize) -> Option<Vec<usize>> {
    if links.iter().any(|l| l.len() > 2) {
        return None;
    }
    let start = links.iter().position(|l| l.len() == 1)?;
    let mut order = vec![start];
    let mut prev = usize::MAX;
    let mut at = start;
    while let Some(&next) = links[at].iter().find(|&&n| n != prev) {
        if order.len() > n {
            return None;
        }
        order.push(next);
        prev = at;
        at = next;
    }
    (order.len() == n).then_some(order)
}

/// The points in order along their main direction (their spread's principal axis).
fn along_main(points: &[[f64; 2]]) -> Vec<usize> {
    let n = points.len() as f64;
    let c = points.iter().fold([0.0, 0.0], |a, p| [a[0] + p[0] / n, a[1] + p[1] / n]);
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    for p in points {
        let (x, y) = (p[0] - c[0], p[1] - c[1]);
        xx += x * x;
        xy += x * y;
        yy += y * y;
    }
    let angle = 0.5 * (2.0 * xy).det_atan2(xx - yy);
    let axis = [angle.det_cos(), angle.det_sin()];
    let mut order: Vec<usize> = (0..points.len()).collect();
    order.sort_by_erased(|&a, &b| {
        let pa = (points[a][0] - c[0]) * axis[0] + (points[a][1] - c[1]) * axis[1];
        let pb = (points[b][0] - c[0]) * axis[0] + (points[b][1] - c[1]) * axis[1];
        pa.total_cmp(&pb)
    });
    order
}

/// The group as an extrusion, with its largest vertex distance, or None.
fn fit_extrusion(tris: &[usize], mesh: &Mesh) -> Option<(Extrusion, f64)> {
    // the direction the normals are square to
    let mut m = [0.0; 6];
    for &t in tris {
        let (n, a) = (mesh.normals[t], mesh.areas[t]);
        m[0] += a * n[0] * n[0];
        m[1] += a * n[0] * n[1];
        m[2] += a * n[0] * n[2];
        m[3] += a * n[1] * n[1];
        m[4] += a * n[1] * n[2];
        m[5] += a * n[2] * n[2];
    }
    let d = normalize(eigen3(m).1[0]);
    if tris.iter().any(|&t| !mesh.degenerate[t] && dot(mesh.normals[t], d).abs() > SQUARE) {
        return None;
    }
    // the normals' direction first, as it is; then, when that gives no extrusion, refined by the edges along it
    extrusion_along(tris, mesh, d, false).or_else(|| extrusion_along(tris, mesh, along_edges(tris, mesh, d), true))
}

/// The direction again from the group's edges that run nearly along `d`: skinny facets (a fan to a seam of many close
/// vertices) have imprecise normals, and a direction a fraction of a degree off parts a profile point's top and
/// bottom copies (stlhardwareparts_internal: 0.26 degrees, 13 um over a 3 mm tooth). Twice, the second time closer:
/// a quad strip's diagonals lean all one way, a little further off.
fn along_edges(tris: &[usize], mesh: &Mesh, d: V3) -> V3 {
    let mut d = d;
    for cos in EDGE_ALONG {
        let mut along = [0.0; 3];
        for &t in tris {
            for k in 0..3 {
                let e = sub(mesh.corner(t, (k + 1) % 3), mesh.corner(t, k));
                let l = norm(e);
                if l > 0.0 && (dot(e, d) / l).abs() >= cos {
                    along = add(along, scale(e, dot(e, d).signum()));
                }
            }
        }
        if norm(along) > 0.0 {
            d = normalize(along);
        }
    }
    d
}

/// The group as an extrusion along `d`, with its largest vertex distance, or None. Its profile's points are ordered as
/// one open chain of facet edges; with `fallback`, when they are not one (a group's boundary putting points between
/// the chain's: a seam's vertices on the profile), along their main direction, the final check holding every vertex
/// to the surface either way.
fn extrusion_along(tris: &[usize], mesh: &Mesh, d: V3, fallback: bool) -> Option<(Extrusion, f64)> {
    let tol = mesh.exact();
    let u = perp(d);
    let v = normalize(cross(d, u));
    // profile points: the vertices' projections, those within SAME_POINT one
    let cell = SAME_POINT * mesh.diagonal;
    let mut points: Vec<[f64; 2]> = Vec::new();
    let mut grid: HashMap<(i64, i64), usize> = HashMap::new();
    let mut point_of = |q: V3| -> usize {
        let p = [dot(q, u), dot(q, v)];
        let key = ((p[0] / cell).floor() as i64, (p[1] / cell).floor() as i64);
        for dx in -1..=1 {
            for dy in -1..=1 {
                if let Some(&i) = grid.get(&(key.0 + dx, key.1 + dy)) {
                    let o = points[i];
                    if (o[0] - p[0]).det_hypot(o[1] - p[1]) <= cell {
                        return i;
                    }
                }
            }
        }
        points.push(p);
        grid.insert(key, points.len() - 1);
        points.len() - 1
    };
    let (mut from, mut to) = (f64::INFINITY, f64::NEG_INFINITY);
    let mut links: Vec<Vec<usize>> = Vec::new();
    for &t in tris {
        let ids: Vec<usize> = (0..3)
            .map(|k| {
                let q = mesh.corner(t, k);
                let h = dot(q, d);
                from = from.min(h);
                to = to.max(h);
                point_of(q)
            })
            .collect();
        let need = ids.iter().max().map_or(0, |m| m + 1);
        if links.len() < need {
            links.resize(need, Vec::new());
        }
        for (a, b) in [(0, 1), (1, 2), (2, 0)] {
            let (a, b) = (ids[a], ids[b]);
            if a != b && !links[a].contains(&b) {
                links[a].push(b);
                links[b].push(a);
            }
        }
    }
    if points.len() < 2 {
        return None;
    }
    let (order, search) = match chain(&links, points.len()) {
        Some(o) => (o, false),
        None if fallback => (along_main(&points), true),
        None => return None,
    };
    let pts: Vec<[f64; 2]> = order.iter().map(|&i| points[i]).collect();
    let profile = fit_profile(&pts, tol, search)?;
    let e = Extrusion { direction: d, u, v, from, to, profile };
    let worst = mesh.vertex_values(tris, |q| e.distance(q)).into_iter().fold(0.0, f64::max);
    (worst <= tol).then_some((e, worst))
}

/// The group as a surface of revolution. A stub: never matched yet.
fn fit_revolution(_tris: &[usize], _mesh: &Mesh) -> Option<(FreeformSurface, f64)> {
    None
}

/// Clamped knots for `n` control points of degree `p` by averaging sorted parameters `t` (The NURBS Book 9.69), so
/// every span holds some.
fn averaged_knots(t: &[f64], n: usize, p: usize) -> Vec<f64> {
    let m = t.len() - 1;
    let mut knots = vec![0.0; p + 1];
    if n > p + 1 {
        let d = (m + 1) as f64 / (n - p) as f64;
        for j in 1..(n - p) {
            let i = ((j as f64 * d).floor() as usize).clamp(1, m);
            let a = j as f64 * d - i as f64;
            knots.push((1.0 - a) * t[i - 1] + a * t[i.min(m)]);
        }
    }
    knots.extend(std::iter::repeat_n(1.0, p + 1));
    knots
}

/// A curve of degree DEGREE (or less) and `n` control points on `knots` through `pts` at parameters `t`, both ends
/// interpolated, the rest least squares with a touch of smoothness (no span left without data makes it singular),
/// its parameters corrected to the nearest points CORRECTIONS times; with the largest distance of a point from it.
#[allow(clippy::needless_range_loop)] // rows and columns of one matrix, indexed together
fn fit_curve3(pts: &[V3], t: &[f64], n: usize, knots: &[f64]) -> Option<(BSpline3, f64)> {
    let m = pts.len() - 1;
    let p = DEGREE.min(n - 1);
    let mut c = BSpline3 { degree: p, knots: knots.to_vec(), points: vec![[0.0; 3]; n] };
    c.points[0] = pts[0];
    c.points[n - 1] = pts[m];
    // the parameter of the curve's nearest point to q, and its squared distance
    let nearest = |c: &BSpline3, q: V3| {
        minimise(
            |s| {
                let e = sub(c.eval(s), q);
                dot(e, e)
            },
            16 * n,
        )
    };
    let worst = |c: &BSpline3| pts.iter().map(|&q| nearest(c, q).1.sqrt()).fold(0.0, f64::max);
    let mut tt = t.to_vec();
    for round in 0..=CORRECTIONS {
        if n > 2 {
            let k = n - 2;
            let mut a = vec![vec![0.0; k]; k];
            let mut b = [vec![0.0; k], vec![0.0; k], vec![0.0; k]];
            for r in 1..m {
                let s = knot_span(&c.knots, n, p, tt[r]);
                let w = basis_at(&c.knots, p, s, tt[r]);
                let mut row = vec![0.0; n];
                for (j, x) in w.iter().enumerate() {
                    row[s - p + j] = *x;
                }
                for i in 0..k {
                    if row[i + 1] == 0.0 {
                        continue;
                    }
                    for j in 0..k {
                        a[i][j] += row[i + 1] * row[j + 1];
                    }
                    for (d, bd) in b.iter_mut().enumerate() {
                        bd[i] += row[i + 1] * (pts[r][d] - row[0] * pts[0][d] - row[n - 1] * pts[m][d]);
                    }
                }
            }
            // smoothness: second differences of the interior control points, weighted against the data's mean
            let mean = (0..k).map(|i| a[i][i]).sum::<f64>() / k as f64;
            let lambda = PATCH_SMOOTH * mean.max(f64::MIN_POSITIVE);
            for i in 0..k.saturating_sub(2) {
                let c = [1.0, -2.0, 1.0];
                for x in 0..3 {
                    for y in 0..3 {
                        a[i + x][i + y] += lambda * c[x] * c[y];
                    }
                }
            }
            let xs: Vec<Vec<f64>> = b.iter().map(|bd| solve_n(&a, bd)).collect::<Option<_>>()?;
            for i in 0..k {
                c.points[i + 1] = [xs[0][i], xs[1][i], xs[2][i]];
            }
        }
        if round == CORRECTIONS {
            break;
        }
        for (i, q) in pts.iter().enumerate().take(m).skip(1) {
            tt[i] = nearest(&c, *q).0;
        }
        if tt.windows(2).any(|w| w[1] <= w[0]) {
            break;
        }
    }
    let w = worst(&c);
    Some((c, w))
}

/// A point's parameters on a ruled surface's extension: s along its rails within lo ..= hi (past their ends the
/// curves' end polynomials), t across them unbounded; with the distance.
fn extended_st(r: &Ruled, q: V3, lo: f64, hi: f64) -> (f64, f64) {
    let st = |s: f64| {
        let (a, b) = (r.first.eval(s), r.second.eval(s));
        let ab = sub(b, a);
        let l2 = dot(ab, ab);
        let t = if l2 > 0.0 { dot(sub(q, a), ab) / l2 } else { 0.0 };
        let e = sub(q, add(a, scale(ab, t)));
        (t, dot(e, e))
    };
    let (u, _) = minimise(|u| st(lo + u * (hi - lo)).1, 16 * r.first.points.len());
    let s = lo + u * (hi - lo);
    (s, st(s).0)
}

/// A ruled surface through every vertex: both rails' `n` control points at once by least squares (a point at (s, t)
/// is the sum of N_i(s) ((1 - t) P_i + t Q_i)), from `r`'s parameters for the vertices on its extension, its rails
/// stretched over all of them, the parameters then corrected to the nearest points CORRECTIONS times. A bevel flank
/// trimmed by the cones at its end has vertices on its trim edge past its rows' ends: the rows alone miss them.
/// With the largest vertex distance; None when the equations are singular.
fn fit_ruled_to(r: &Ruled, verts: &[V3], n: usize) -> Option<(Ruled, f64)> {
    let p = r.first.degree;
    let mut st: Vec<(f64, f64)> = verts.iter().map(|&q| extended_st(r, q, -0.5, 1.5)).collect();
    let lo = st.iter().map(|x| x.0).fold(f64::INFINITY, f64::min);
    let hi = st.iter().map(|x| x.0).fold(f64::NEG_INFINITY, f64::max);
    if !(hi > lo) {
        return None;
    }
    for x in st.iter_mut() {
        x.0 = (x.0 - lo) / (hi - lo);
    }
    let knots = uniform_knots(n, p);
    let mut out = r.clone();
    for round in 0..=CORRECTIONS {
        let k = 2 * n;
        let mut a = vec![vec![0.0; k]; k];
        let mut b = [vec![0.0; k], vec![0.0; k], vec![0.0; k]];
        for (q, &(s, t)) in verts.iter().zip(&st) {
            let span = knot_span(&knots, n, p, s);
            let w = basis_at(&knots, p, span, s);
            let mut row: Vec<(usize, f64)> = Vec::with_capacity(2 * (p + 1));
            for (j, x) in w.iter().enumerate() {
                row.push((span - p + j, x * (1.0 - t)));
                row.push((n + span - p + j, x * t));
            }
            for &(i, x) in &row {
                for &(j, y) in &row {
                    a[i][j] += x * y;
                }
                for (d, bd) in b.iter_mut().enumerate() {
                    bd[i] += x * q[d];
                }
            }
        }
        // smoothness: second differences along each rail, weighted against the data's mean
        let mean = (0..k).map(|i| a[i][i]).sum::<f64>() / k as f64;
        let lambda = PATCH_SMOOTH * mean.max(f64::MIN_POSITIVE);
        for rail in 0..2 {
            for i in 0..n.saturating_sub(2) {
                let c = [1.0, -2.0, 1.0];
                for x in 0..3 {
                    for y in 0..3 {
                        a[rail * n + i + x][rail * n + i + y] += lambda * c[x] * c[y];
                    }
                }
            }
        }
        let xs: Vec<Vec<f64>> = b.iter().map(|bd| solve_n(&a, bd)).collect::<Option<_>>()?;
        out = Ruled {
            first: BSpline3 { degree: p, knots: knots.clone(), points: (0..n).map(|i| [xs[0][i], xs[1][i], xs[2][i]]).collect() },
            second: BSpline3 { degree: p, knots: knots.clone(), points: (n..k).map(|i| [xs[0][i], xs[1][i], xs[2][i]]).collect() },
        };
        if round < CORRECTIONS {
            st = verts.iter().map(|&q| extended_st(&out, q, 0.0, 1.0)).collect();
        }
    }
    let worst = verts.iter().map(|&q| out.distance(q)).fold(0.0, f64::max);
    Some((out, worst))
}

/// The longest run of a row of vertices (by length) with no turn sharper than ROW_CORNER between its segments.
fn smooth_run(row: &[usize], verts: &[V3]) -> Vec<usize> {
    let cos = ROW_CORNER.to_radians().det_cos();
    let mut best = (0.0, 0, row.len() - 1);
    let (mut start, mut len) = (0, 0.0);
    for i in 1..row.len() {
        len += norm(sub(verts[row[i]], verts[row[i - 1]]));
        let corner = i + 1 < row.len() && {
            let a = normalize(sub(verts[row[i]], verts[row[i - 1]]));
            let b = normalize(sub(verts[row[i + 1]], verts[row[i]]));
            dot(a, b) < cos
        };
        if corner || i + 1 == row.len() {
            if len > best.0 {
                best = (len, start, i);
            }
            start = i;
            len = 0.0;
        }
    }
    row[best.1..=best.2].to_vec()
}

/// The group as a ruled surface: its facets a strip between two rows of vertices (each facet's shortest edge on a
/// row, the rows two chains of those edges; failing that, as ruled_rows trims them), each row held within the
/// tolerance by a B-spline curve, both on the same knots with as few control points as will do; when vertices off
/// the rows (a trim edge's) miss the surface, both rails fitted again to every vertex (fit_ruled_to). Every vertex
/// within the tolerance.
fn fit_ruled(tris: &[usize], mesh: &Mesh) -> Option<(FreeformSurface, f64)> {
    ruled_rows(tris, mesh, false).or_else(|| ruled_rows(tris, mesh, true))
}

/// fit_ruled with every facet's shortest edge on a row and the rows whole, or `trimmed`: only clearly short edges,
/// vertices on no row allowed, the rows cut to their longest smooth runs (a trimmed strip's; a coarse strip's fat
/// facets and sharply turning rows need the first).
fn ruled_rows(tris: &[usize], mesh: &Mesh, trimmed: bool) -> Option<(FreeformSurface, f64)> {
    let tol = mesh.exact();
    // the vertices, by exact position
    let mut id: HashMap<[u64; 3], usize> = HashMap::new();
    let mut verts: Vec<V3> = Vec::new();
    let mut vid = |q: V3| -> usize {
        *id.entry(super::mesh::exact_key(q)).or_insert_with(|| {
            verts.push(q);
            verts.len() - 1
        })
    };
    let mut row_edges: Vec<(usize, usize)> = Vec::new();
    for &t in tris {
        let c: Vec<usize> = (0..3).map(|k| vid(mesh.corner(t, k))).collect();
        let len = |k: usize| norm(sub(mesh.corner(t, k), mesh.corner(t, (k + 1) % 3)));
        let mut by: Vec<usize> = (0..3).collect();
        by.sort_by_erased(|&a, &b| len(a).total_cmp(&len(b)));
        let k = by[0];
        // a facet with no clearly short edge (a trimmed corner's) gives no row edge
        if trimmed && len(k) > STRIP_EDGE * len(by[1]) {
            continue;
        }
        let (a, b) = (c[k], c[(k + 1) % 3]);
        if a != b {
            row_edges.push((a.min(b), a.max(b)));
        }
    }
    row_edges.sort_unstable();
    row_edges.dedup();
    let mut links = vec![Vec::new(); verts.len()];
    for &(a, b) in &row_edges {
        links[a].push(b);
        links[b].push(a);
    }
    if links.iter().any(|l| l.len() > 2 || (!trimmed && l.is_empty())) {
        return None;
    }
    // two open chains
    let mut seen: Vec<bool> = links.iter().map(|l| l.is_empty()).collect();
    let mut rows: Vec<Vec<usize>> = Vec::new();
    for s in 0..verts.len() {
        if seen[s] || links[s].len() != 1 {
            continue;
        }
        let mut row = vec![s];
        seen[s] = true;
        let (mut prev, mut at) = (usize::MAX, s);
        while let Some(&next) = links[at].iter().find(|&&n| n != prev) {
            if seen[next] {
                return None;
            }
            seen[next] = true;
            row.push(next);
            prev = at;
            at = next;
        }
        rows.push(row);
    }
    if rows.len() != 2 || seen.iter().any(|s| !s) || rows.iter().any(|r| r.len() < 2) {
        return None;
    }
    // each row its longest smooth run: past a sharp turn it runs along a side of the strip (pinion: the seam with a
    // cone, split by the cone's own vertices), a ruling, which the check of every vertex below still covers
    let rows: Vec<Vec<usize>> = if trimmed { rows.iter().map(|r| smooth_run(r, &verts)).collect() } else { rows };
    // the second row running the same way as the first
    let mut rows = rows;
    let (a, b) = (&rows[0], &rows[1]);
    let d = |i: usize, j: usize| norm(sub(verts[i], verts[j]));
    if d(a[0], b[0]) + d(a[a.len() - 1], b[b.len() - 1]) > d(a[0], b[b.len() - 1]) + d(a[a.len() - 1], b[0]) {
        rows[1].reverse();
    }
    let chord = |row: &[usize]| -> Option<Vec<f64>> {
        let mut t = vec![0.0; row.len()];
        for i in 1..row.len() {
            t[i] = t[i - 1] + d(row[i - 1], row[i]);
        }
        let len = t[row.len() - 1];
        (len > 0.0).then(|| t.iter().map(|x| x / len).collect())
    };
    let (p0, p1): (Vec<V3>, Vec<V3>) = (rows[0].iter().map(|&i| verts[i]).collect(), rows[1].iter().map(|&i| verts[i]).collect());
    let (t0, t1) = (chord(&rows[0])?, chord(&rows[1])?);
    let most = p0.len().min(p1.len()).min(MAIN_ORDER_CONTROL);
    // the knots from both rows' parameters together
    let mut both: Vec<f64> = t0.iter().chain(&t1).copied().collect();
    both.sort_by_erased(|a, b| a.total_cmp(b));
    for n in 2..=most {
        let knots = averaged_knots(&both, n, DEGREE.min(n - 1));
        let Some((c0, w0)) = fit_curve3(&p0, &t0, n, &knots) else {
            continue;
        };
        if w0 > tol {
            continue;
        }
        let Some((c1, w1)) = fit_curve3(&p1, &t1, n, &knots) else {
            continue;
        };
        if w1 > tol || c0.degree != c1.degree {
            continue;
        }
        let r = Ruled { first: c0, second: c1 };
        let worst = verts.iter().map(|&q| r.distance(q)).fold(0.0, f64::max);
        if worst <= tol {
            return Some((FreeformSurface::Ruled(r), worst));
        }
        // a trimmed strip: vertices past its rows' ends; both rails fitted to every vertex, over all of them
        if let Some((r, worst)) = fit_ruled_to(&r, &verts, n)
            && worst <= tol
        {
            return Some((FreeformSurface::Ruled(r), worst));
        }
    }
    None
}

/// The group as a B-spline patch over its own plane (the facets' mean normal its height; its longer extent along u),
/// with its largest vertex distance: the smallest control grid, 4 x 4 up to PATCH_SIDE along u and in proportion
/// along v, at most PATCH_FILL of the distinct vertices, least squares with a touch of smoothness, holding every
/// vertex within the tolerance. None when the facets do not all face one side of the plane, or nothing holds.
fn fit_patch(tris: &[usize], mesh: &Mesh) -> Option<(Patch, f64)> {
    let tol = mesh.exact();
    let p = DEGREE;
    let mut w = [0.0; 3];
    for &t in tris {
        if !mesh.degenerate[t] {
            w = add(w, scale(mesh.normals[t], mesh.areas[t]));
        }
    }
    if !(norm(w) > 0.0) {
        return None;
    }
    let w = normalize(w);
    if tris.iter().any(|&t| !mesh.degenerate[t] && dot(mesh.normals[t], w) < HEIGHT_FIELD) {
        return None;
    }
    let xs = mesh.vertex_values(tris, |q| q[0]);
    let ys = mesh.vertex_values(tris, |q| q[1]);
    let zs = mesh.vertex_values(tris, |q| q[2]);
    let n = xs.len();
    let origin = scale([xs.iter().sum(), ys.iter().sum(), zs.iter().sum()], 1.0 / n as f64);
    let rel: Vec<V3> = (0..n).map(|k| sub([xs[k], ys[k], zs[k]], origin)).collect();
    // u along the vertices' longer spread in the plane
    let (e1, e2) = (perp(w), normalize(cross(w, perp(w))));
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    for q in &rel {
        let (x, y) = (dot(*q, e1), dot(*q, e2));
        xx += x * x;
        xy += x * y;
        yy += y * y;
    }
    let ang = 0.5 * (2.0 * xy).det_atan2(xx - yy);
    let u = add(scale(e1, ang.det_cos()), scale(e2, ang.det_sin()));
    let v = normalize(cross(w, u));
    let pts: Vec<[f64; 3]> = rel.iter().map(|q| [dot(*q, u), dot(*q, v), dot(*q, w)]).collect();
    let range = |k: usize| {
        let lo = pts.iter().map(|q| q[k]).fold(f64::INFINITY, f64::min);
        let hi = pts.iter().map(|q| q[k]).fold(f64::NEG_INFINITY, f64::max);
        let pad = 1e-9 * mesh.diagonal;
        [lo - pad, hi + pad]
    };
    let (a, b) = (range(0), range(1));
    let ratio = (b[1] - b[0]) / (a[1] - a[0]);
    for side in (p + 1)..=PATCH_SIDE {
        let nu = side;
        let nv = ((side as f64 * ratio).round() as usize).clamp(p + 1, side);
        let unknowns = nu * nv;
        if unknowns as f64 > PATCH_FILL * n as f64 {
            break;
        }
        let mut patch = Patch {
            origin,
            u,
            v,
            w,
            a,
            b,
            degree: p,
            knots_u: uniform_knots(nu, p),
            knots_v: uniform_knots(nv, p),
            heights: vec![0.0; unknowns],
            nu,
            nv,
        };
        let mut ata = vec![vec![0.0; unknowns]; unknowns];
        let mut atb = vec![0.0; unknowns];
        for q in &pts {
            let s = (q[0] - a[0]) / (a[1] - a[0]);
            let t = (q[1] - b[0]) / (b[1] - b[0]);
            let (i0, wu, j0, wv) = patch.weights(s, t);
            let mut idx = Vec::with_capacity(16);
            for (i, x) in wu.iter().enumerate() {
                for (j, y) in wv.iter().enumerate() {
                    idx.push(((i0 + i) * nv + j0 + j, x * y));
                }
            }
            for &(r, x) in &idx {
                atb[r] += x * q[2];
                for &(c, y) in &idx {
                    ata[r][c] += x * y;
                }
            }
        }
        // smoothness: second differences along u and v, weighted against the data's mean
        let mean = (0..unknowns).map(|i| ata[i][i]).sum::<f64>() / unknowns as f64;
        let lambda = PATCH_SMOOTH * mean;
        let mut second = |cells: [usize; 3]| {
            let c = [1.0, -2.0, 1.0];
            for x in 0..3 {
                for y in 0..3 {
                    ata[cells[x]][cells[y]] += lambda * c[x] * c[y];
                }
            }
        };
        for i in 0..nu {
            for j in 0..nv {
                if i + 2 < nu {
                    second([i * nv + j, (i + 1) * nv + j, (i + 2) * nv + j]);
                }
                if j + 2 < nv {
                    second([i * nv + j, i * nv + j + 1, i * nv + j + 2]);
                }
            }
        }
        let Some(h) = solve_n(&ata, &atb) else {
            continue;
        };
        patch.heights = h;
        let worst = rel.iter().map(|q| patch.distance(add(*q, origin))).fold(0.0, f64::max);
        if worst <= tol {
            return Some((patch, worst));
        }
    }
    None
}

/// The group as an extrusion only, with its largest vertex distance (refine.rs: does a neighbour take facets and
/// stay one).
pub fn extrusion(tris: &[usize], mesh: &Mesh) -> Option<(Freeform, f64)> {
    if !mesh.freeform.allows(FreeformKind::Extrusion) {
        return None;
    }
    fit_extrusion(tris, mesh).map(|(e, worst)| {
        let f = Freeform { kind: FreeformKind::Extrusion, surface: Some(FreeformSurface::Extrusion(e)) };
        (f, worst)
    })
}

/// A freeform group's form and surface, with its largest vertex distance (NaN: no surface). Only the forms the
/// mesh allows (Mesh::freeform) are tried.
pub fn describe(tris: &[usize], mesh: &Mesh) -> (Freeform, f64) {
    let allowed = mesh.freeform;
    if let Some((f, worst)) = extrusion(tris, mesh) {
        return (f, worst);
    }
    for (kind, fit) in [(FreeformKind::Revolution, fit_revolution as fn(&[usize], &Mesh) -> _), (FreeformKind::Ruled, fit_ruled)] {
        if !allowed.allows(kind) {
            continue;
        }
        if let Some((s, worst)) = fit(tris, mesh) {
            let f = Freeform { kind, surface: Some(s) };
            return (f, worst);
        }
    }
    // a general patch: a B-spline surface over the group's plane when one holds it, else no surface yet
    if let Some((p, worst)) = allowed.allows(FreeformKind::Patch).then(|| fit_patch(tris, mesh)).flatten() {
        let f = Freeform { kind: FreeformKind::Patch, surface: Some(FreeformSurface::Patch(p)) };
        return (f, worst);
    }
    let f = Freeform { kind: FreeformKind::Patch, surface: None };
    (f, f64::NAN)
}

/// How many groups take each freeform form, in FreeformKind::ALL order.
pub fn kind_counts(groups: &[Group]) -> [usize; 4] {
    let mut out = [0; 4];
    for g in groups {
        if let Some(f) = &g.freeform {
            out[f.kind.rank()] += 1;
        }
    }
    out
}

/// How a group with a fitted freeform surface of this kind was typed.
pub fn typed_by(kind: FreeformKind) -> &'static str {
    match kind {
        FreeformKind::Extrusion => "freeform: a B-spline profile swept along a direction",
        FreeformKind::Revolution => "freeform: a B-spline profile spun round an axis",
        FreeformKind::Ruled => "freeform: lines between two B-spline curves",
        FreeformKind::Patch => "freeform: a B-spline patch",
    }
}

/// Describes every group without an analytic surface; returns how many were given a freeform surface. A group
/// whose analytic surface is only doubtful (past the on bar, PREFLIGHT_DEV) and is on no supergroup takes a fitted
/// freeform surface instead, when one holds it: identical faces then get one form, however each was painted.
pub fn describe_freeform(mesh: &Mesh, groups: &mut [Group]) -> usize {
    let bar = mesh.exact();
    let doubtful = |g: &Group| g.fit.is_some() && g.supergroup.is_none() && !(g.max_deviation <= bar);
    let free: Vec<usize> = (0..groups.len()).filter(|&g| (groups[g].fit.is_none() || doubtful(&groups[g])) && !groups[g].tris.is_empty()).collect();
    let found = par_map(free.len(), |i| describe(&groups[free[i]].tris, mesh));
    let mut fitted = 0;
    for (i, (f, worst)) in found.into_iter().enumerate() {
        let g = &mut groups[free[i]];
        if g.fit.is_some() {
            if f.surface.is_none() {
                continue;
            }
            g.fit = None;
            g.kind = None;
        }
        if f.surface.is_some() {
            g.max_deviation = worst;
            g.typed_by = typed_by(f.kind);
            fitted += 1;
        }
        g.freeform = Some(f);
    }
    fitted
}
