//! T-spline surfaces: control points on a T-mesh, which allows T-junctions, so a surface can
//! be refined locally and patches with different knot vectors join without gaps.
//!
//! References: Sederberg, Zheng, Bakenov, Nasri 2003, "T-splines and T-NURCCs" (ACM ToG
//! 22(3)) — §3 the T-spline equation and the local knot vectors read off the T-mesh by rays;
//! Sederberg, Cardon, Finnigan, North, Zheng, Lyche 2004, "T-spline simplification and local
//! refinement" (ACM ToG 23(3)) — §3 local refinement by knot insertion into blending
//! functions; Scott, Li, Sederberg, Hughes 2012, "Local refinement of analysis-suitable
//! T-splines" (CMAME 213–216) — §2 index-space T-meshes and T-junction extensions; Piegl &
//! Tiller, *The NURBS Book* — the univariate basis.
//!
//! Scope: odd degree in each direction (control points at vertices, as in the 2003 paper;
//! even degrees put anchors on faces and are refused), rectangular index domains.
//!
//! The surface is `S(s, t) = Σ wₖ Pₖ Bₖ(s, t) / Σ wₖ Bₖ(s, t)` with `Bₖ(s, t) = N[sₖ](s) ·
//! N[tₖ](t)`, the univariate B-splines of the vertex's local knot vectors (2003, eq. 2–3).
//!
//! # Frames, side by side
//!
//! Each side of the index rectangle has its own count of frame lines ([`TSpline::frames`], in
//! the order S0, S1, T0, T1): the outermost lines beyond the domain, which must be complete
//! lines. A *sheet side* has `(p−1)/2` of them, `p` the degree across it, so its rays repeat the
//! outermost line and the blending functions there end clamped (2003 §3). A side with none is a
//! side the domain reaches: the side to be *joined* to another chart, whose lines the rays read
//! on into. On a T-spline of one chart made by
//! [`TSpline::with_frames`] such a side has no neighbour, so there its rays repeat that side's own
//! line: above degree 1 the functions at such a side then do not sum to one, and the surface's
//! denominator vanishes on the side itself. In an atlas the join gives the rays their knots (each
//! chart read on its extended chart, below). [`TSpline::new`] and the editor's cages have every
//! side a sheet side; [`TSpline::with_frames`] takes the counts. The domain is the rectangle inside
//! the frames: from line `f[S0]` to line `ns − 1 − f[S1]` along s, and the same along t. With
//! `(p−1)/2` on every side every function computes the same numbers in the same order as before
//! the counts were per side, so designs saved before keep their T-splines bit for
//! bit.
//!
//! # Atlases
//!
//! A cage of several charts glued side to side, or of one chart joined to itself, is an atlas
//! ([`TSpline::from_charts`]; the notes are in the `atlas` module): each chart is a T-mesh with its
//! frames, a joined side having none, and each chart's surface is read on its extended chart, where
//! the rays run on through the joins by knot intervals. A plain T-spline is the one-chart case and
//! keeps no atlas, so everything here computes what it did before atlases. An interior chart corner
//! where 3, or 5 or more, charts meet is a star point: its squares are Fan and Peters' faces (the
//! `star` module), fitted into the atlas by the `star_atlas` module (rule (Z), the faces, the rings
//! that edits keep whole, the n-gon start [`TSpline::polygon_cage`]).
//!
//! Moved from SolidCraft's `crates/geom` (#32743). The basis, the knot insertion into one
//! blending function and its Bernstein form were this crate's already ([`crate::basis`],
//! [`crate::parameter_line`]); the T-mesh, the surface, its refinement and its Bézier
//! extraction are unchanged.

mod atlas;
pub mod atlas_layout;
pub mod attach;
mod cage;
pub mod correspondence;
mod extract;
mod flat_sign;
mod mesh;
mod refine;
pub mod sheet;
pub mod star;
mod star_atlas;
pub mod start;
pub mod unfold;
mod weight;

pub use atlas::{AddedLine, ChartDef, Join, MAX_CHARTS, MAX_POINTS, MAX_VALENCE};
pub use cage::{CageSquare, RowCut};
pub use extract::{BezierPatch, Tensor};
pub use mesh::Extension;
pub use mesh::IndexRect;
pub use mesh::Segment;
pub use mesh::TMesh;
pub use mesh::MAX_GRID_POINTS;
pub use mesh::MAX_INDEX_LINES;
pub use refine::Cut;
pub use star_atlas::{SheetSide, SplitReport, StarPoint};
pub use weight::{Reweighted, WeightChange, WeightRange, MAX_WEIGHT, MIN_WEIGHT};

/// Why a T-spline could not be built or used: the categories of the parameter-line maths it
/// shares its knot insertion with.
pub use crate::parameter_line::Error as SplineError;

use crate::basis::{local_basis, Side as Limit};
use crate::MAX_SPLINE_DEGREE;
use cad_geom::bezier::HPoint;
use cad_geom::prelude::*;
use cad_values::Vec3;

/// A T-spline result.
pub type SplineResult<T> = Result<T, SplineError>;

fn invalid<T>(msg: impl Into<String>) -> SplineResult<T> {
    Err(SplineError::Invalid(msg.into()))
}

/// A parameter direction: along s (u, the first) or along t (v, the second).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dir {
    S,
    T,
}

impl Dir {
    /// `s` for [`Dir::S`], `t` for [`Dir::T`].
    pub fn pick<X>(self, s: X, t: X) -> X {
        match self {
            Dir::S => s,
            Dir::T => t,
        }
    }
}

/// A side of a T-spline's parameter rectangle `[s₀, s₁] × [t₀, t₁]`, and of its index rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Side {
    /// `s = s₀`.
    S0,
    /// `s = s₁`.
    S1,
    /// `t = t₀`.
    T0,
    /// `t = t₁`.
    T1,
}

impl Side {
    /// The four sides, in the order of [`TSpline::frames`].
    pub const ALL: [Side; 4] = [Side::S0, Side::S1, Side::T0, Side::T1];

    /// The side's place in [`Side::ALL`] and in a frame count list.
    pub fn index(self) -> usize {
        match self {
            Side::S0 => 0,
            Side::S1 => 1,
            Side::T0 => 2,
            Side::T1 => 3,
        }
    }

    /// The parameter that changes across the side: s for [`Side::S0`] and [`Side::S1`].
    pub fn across(self) -> Dir {
        match self {
            Side::S0 | Side::S1 => Dir::S,
            Side::T0 | Side::T1 => Dir::T,
        }
    }

    /// The parameter that runs along the side: t for [`Side::S0`] and [`Side::S1`].
    pub fn along(self) -> Dir {
        match self {
            Side::S0 | Side::S1 => Dir::T,
            Side::T0 | Side::T1 => Dir::S,
        }
    }

    /// At the high end of its parameter: `s₁` or `t₁`.
    pub fn is_high(self) -> bool {
        matches!(self, Side::S1 | Side::T1)
    }

    /// The side across the rectangle.
    pub fn opposite(self) -> Side {
        match self {
            Side::S0 => Side::S1,
            Side::S1 => Side::S0,
            Side::T0 => Side::T1,
            Side::T1 => Side::T0,
        }
    }
}

/// The frame lines of a sheet side, per side: `(p−1)/2` for the degree `p`
/// across it. A cage whose every side is a sheet side has these.
pub fn sheet_frames(degree: [usize; 2]) -> [usize; 4] {
    let [hs, ht] = degree.map(|p| p.saturating_sub(1) / 2);
    [hs, hs, ht, ht]
}

/// The frame count of `side` in `frames`.
fn frame_of(frames: [usize; 4], side: Side) -> usize {
    frames.get(side.index()).copied().unwrap_or(0)
}

/// Homogeneous control points from finite points and positive weights, one each.
pub fn weighted_points(points: &[Vec3], weights: &[f64]) -> SplineResult<Vec<HPoint>> {
    if points.len() != weights.len() {
        return invalid("one weight per control point");
    }
    if points.iter().any(|p| !p.is_finite()) {
        return invalid("a control point is not finite");
    }
    if weights.iter().any(|w| !(w.is_finite() && *w > 0.0)) {
        return invalid("weights must be positive numbers");
    }
    Ok(points
        .iter()
        .zip(weights)
        .map(|(p, w)| HPoint::weighted(*p, *w))
        .collect())
}

/// A blending function: its anchor's local knot vectors as line indices and as values, and
/// its support.
#[derive(Clone, Debug, PartialEq)]
struct Blend {
    s: Vec<usize>,
    t: Vec<usize>,
    sv: Vec<f64>,
    tv: Vec<f64>,
}

impl Blend {
    fn support(&self) -> [[f64; 2]; 2] {
        let ends = |v: &[f64]| {
            [
                v.first().copied().unwrap_or(0.0),
                v.last().copied().unwrap_or(0.0),
            ]
        };
        [ends(&self.sv), ends(&self.tv)]
    }
}

/// A T-spline surface of odd bi-degree.
#[derive(Clone, Debug, PartialEq)]
pub struct TSpline {
    /// Its T-mesh; an atlas's chart 0.
    mesh: TMesh,
    degree: [usize; 2],
    /// One control point per vertex; an atlas's sheet-wide points.
    ctrl: Vec<HPoint>,
    /// One blending function per control point; an atlas's as each point's first chart reads it.
    blends: Vec<Blend>,
    /// The charts and joins of an atlas with what is derived from them (the `atlas` module);
    /// `None` for a plain T-spline.
    atlas: Option<Box<atlas::Atlas>>,
}

/// The degree's own checks: odd, from 1 to [`MAX_SPLINE_DEGREE`].
fn check_degree(degree: [usize; 2]) -> SplineResult<()> {
    for p in degree {
        if p == 0 || p > MAX_SPLINE_DEGREE {
            return Err(SplineError::Unsupported(format!(
                "degree {p} (1 to {MAX_SPLINE_DEGREE})"
            )));
        }
        if p % 2 == 0 {
            return Err(SplineError::Unsupported(format!(
                "even degree {p} (T-splines here have odd degrees)"
            )));
        }
    }
    Ok(())
}

/// A chart's own checks, its frame counts then set on its grid (module notes): each count a sheet
/// side's or 0, the lines of each side's frame and the side's own line complete, and the domain
/// inside the frames not empty.
fn check_chart(mesh: &mut TMesh, degree: [usize; 2], frames: [usize; 4]) -> SplineResult<()> {
    let sheet = sheet_frames(degree);
    if let Some(side) = Side::ALL.into_iter().find(|&x| {
        let f = frame_of(frames, x);
        f != 0 && f != frame_of(sheet, x)
    }) {
        return invalid(format!(
            "side {side:?} has {} frame lines: a sheet side has (p−1)/2 and a joined side none",
            frame_of(frames, side)
        ));
    }
    mesh.grid.frames = frames;
    let g = &mesh.grid;
    let (ns, nt) = (g.ns(), g.nt());
    let [s0, s1, t0, t1] = frames;
    if ns < s0 + s1 + 2 || nt < t0 + t1 + 2 {
        return invalid("too few index lines for the degree");
    }
    let full_col = |i: usize| (0..nt - 1).all(|j| g.v(i, j));
    let full_row = |j: usize| (0..ns - 1).all(|i| g.h(i, j));
    if (0..=s0).any(|k| !full_col(k))
        || (0..=s1).any(|k| !full_col(ns - 1 - k))
        || (0..=t0).any(|k| !full_row(k))
        || (0..=t1).any(|k| !full_row(nt - 1 - k))
    {
        return invalid("the outermost (p−1)/2 index lines must be complete");
    }
    if !(g.s.get(s0) < g.s.get(ns - 1 - s1)) || !(g.t.get(t0) < g.t.get(nt - 1 - t1)) {
        return invalid("the T-spline's domain is empty");
    }
    Ok(())
}

/// The domain of a grid with its frames set: from line `f[S0]` to line `ns − 1 − f[S1]` along s and
/// likewise along t.
fn grid_domain(g: &mesh::Grid) -> [[f64; 2]; 2] {
    let [s0, s1, t0, t1] = g.frames;
    let at = |k: &[f64], i: usize| k.get(i).copied().unwrap_or(0.0);
    [
        [at(&g.s, s0), at(&g.s, g.ns() - 1 - s1)],
        [at(&g.t, t0), at(&g.t, g.nt() - 1 - t1)],
    ]
}

/// Which side of the knots to evaluate on, after checking `(s, t)` lies in `domain`.
fn sides_in(domain: [[f64; 2]; 2], s: f64, t: f64) -> SplineResult<[Limit; 2]> {
    let [ds, dt] = domain;
    if !(s >= ds[0] && s <= ds[1] && t >= dt[0] && t <= dt[1]) {
        return invalid(format!("({s}, {t}) is outside the T-spline's domain"));
    }
    let side = |x: f64, hi: f64| if x >= hi { Limit::Left } else { Limit::Right };
    Ok([side(s, ds[1]), side(t, dt[1])])
}

impl TSpline {
    /// A T-spline from a mesh, a bi-degree and one point and positive weight per vertex (in
    /// [`TMesh::vertices`] order), every side a sheet side ([`sheet_frames`]).
    pub fn new(
        mesh: TMesh,
        degree: [usize; 2],
        points: &[Vec3],
        weights: &[f64],
    ) -> SplineResult<TSpline> {
        TSpline::from_homogeneous(mesh, degree, weighted_points(points, weights)?)
    }

    /// A T-spline from homogeneous control points (`(x·w, y·w, z·w, w)`, `w > 0`), every side a
    /// sheet side ([`sheet_frames`]).
    pub fn from_homogeneous(
        mesh: TMesh,
        degree: [usize; 2],
        ctrl: Vec<HPoint>,
    ) -> SplineResult<TSpline> {
        TSpline::with_frames(mesh, degree, sheet_frames(degree), ctrl)
    }

    /// A T-spline from homogeneous control points with its own frame count on each side
    /// (S0, S1, T0, T1; see the module notes): `(p−1)/2` on a sheet side, `p` the degree across
    /// it, or 0 on a side the domain reaches. The lines of each side's frame and the side's own
    /// line must be complete, and the domain inside the frames must not be empty.
    pub fn with_frames(
        mut mesh: TMesh,
        degree: [usize; 2],
        frames: [usize; 4],
        ctrl: Vec<HPoint>,
    ) -> SplineResult<TSpline> {
        check_degree(degree)?;
        check_chart(&mut mesh, degree, frames)?;
        if ctrl.len() != mesh.vertices().len() {
            return invalid(format!(
                "{} control points for {} vertices",
                ctrl.len(),
                mesh.vertices().len()
            ));
        }
        if ctrl
            .iter()
            .any(|h| !h.is_finite() || !(h.w > 0.0) || h.project().is_none())
        {
            return invalid("control points must be finite with positive weights");
        }
        let g = &mesh.grid;
        let mut blends = Vec::with_capacity(ctrl.len());
        for &(i, j) in mesh.vertices() {
            let s = g.local_knots(i, j, Dir::S, degree[0]);
            let t = g.local_knots(i, j, Dir::T, degree[1]);
            let sv: Vec<f64> = s
                .iter()
                .map(|&x| g.s.get(x).copied().unwrap_or(0.0))
                .collect();
            let tv: Vec<f64> = t
                .iter()
                .map(|&y| g.t.get(y).copied().unwrap_or(0.0))
                .collect();
            let b = Blend { s, t, sv, tv };
            let [[s0, s1], [t0, t1]] = b.support();
            if !(s0 < s1 && t0 < t1) {
                return invalid(format!(
                    "repeated knots leave the blending function at ({i}, {j}) empty"
                ));
            }
            blends.push(b);
        }
        Ok(TSpline {
            mesh,
            degree,
            ctrl,
            blends,
            atlas: None,
        })
    }

    /// Its T-mesh: an atlas's chart 0 ([`TSpline::chart_mesh`]).
    pub fn mesh(&self) -> &TMesh {
        &self.mesh
    }
    pub fn degree(&self) -> [usize; 2] {
        self.degree
    }
    /// Homogeneous control points, one per vertex.
    pub fn homogeneous(&self) -> &[HPoint] {
        &self.ctrl
    }
    /// Cartesian control points, one per vertex.
    pub fn points(&self) -> Vec<Vec3> {
        self.ctrl
            .iter()
            .map(|h| h.project().unwrap_or(Vec3::ZERO))
            .collect()
    }
    /// Weights, one per vertex.
    pub fn weights(&self) -> Vec<f64> {
        self.ctrl.iter().map(|h| h.w).collect()
    }
    /// The local knot vectors (values) of vertex `k`'s blending function.
    pub fn local_knots(&self, k: usize) -> Option<(&[f64], &[f64])> {
        self.blends
            .get(k)
            .map(|b| (b.sv.as_slice(), b.tv.as_slice()))
    }

    /// The frame lines beyond the domain on each side, S0, S1, T0, T1 (module notes): `(p−1)/2`
    /// on a sheet side, 0 on a side the domain reaches. An atlas's chart 0's
    /// ([`TSpline::chart_frames`]).
    pub fn frames(&self) -> [usize; 4] {
        self.mesh.grid.frames
    }

    /// The parameter domain `[[s₀, s₁], [t₀, t₁]]`: the rectangle inside the frames, from line
    /// `f[S0]` to line `ns − 1 − f[S1]` along s and likewise along t. An atlas's chart 0's
    /// ([`TSpline::chart_domain`]).
    pub fn domain(&self) -> [[f64; 2]; 2] {
        grid_domain(&self.mesh.grid)
    }

    /// Analysis-suitable (no s-extension meets a t-extension; Scott et al. 2012, §2). An atlas is
    /// read on its charts' extended charts (the `atlas` module notes).
    pub fn is_analysis_suitable(&self) -> bool {
        match self.atlas.as_deref() {
            Some(a) => a.suitable(),
            None => self.mesh.is_analysis_suitable(self.degree),
        }
    }

    /// Which side of the knots to evaluate on, after checking `(s, t)` lies in the domain.
    fn sides(&self, s: f64, t: f64) -> SplineResult<[Limit; 2]> {
        sides_in(self.domain(), s, t)
    }

    /// Blending function `k` at `(s, t)`, with its first derivatives `[B, ∂B/∂s, ∂B/∂t]`.
    fn blend_at(b: &Blend, s: f64, t: f64, sides: [Limit; 2], n: usize) -> [f64; 3] {
        let [[s0, s1], [t0, t1]] = b.support();
        if s < s0 || s > s1 || t < t0 || t > t1 {
            return [0.0; 3];
        }
        let ns = local_basis(&b.sv, s, sides[0], n);
        let nt = local_basis(&b.tv, t, sides[1], n);
        let (n0, n1) = (
            ns.first().copied().unwrap_or(0.0),
            ns.get(1).copied().unwrap_or(0.0),
        );
        let (m0, m1) = (
            nt.first().copied().unwrap_or(0.0),
            nt.get(1).copied().unwrap_or(0.0),
        );
        [n0 * m0, n1 * m0, n0 * m1]
    }

    /// The value of vertex `k`'s blending function `Bₖ(s, t)` (no weight). An atlas's point `k`'s
    /// on chart 0.
    pub fn blending(&self, k: usize, s: f64, t: f64) -> SplineResult<f64> {
        if let Some(a) = self.atlas.as_deref() {
            return a.blending(0, k, self.ctrl.len(), s, t);
        }
        let sides = self.sides(s, t)?;
        let b = self
            .blends
            .get(k)
            .ok_or_else(|| SplineError::Invalid(format!("no vertex {k}")))?;
        Ok(Self::blend_at(b, s, t, sides, 0)[0])
    }

    /// Homogeneous sums `[A, ∂A/∂s, ∂A/∂t]` at `(s, t)`; an atlas's on chart 0.
    fn sums(&self, s: f64, t: f64, n: usize) -> SplineResult<[HPoint; 3]> {
        if self.atlas.is_some() {
            return self.sums_in(0, s, t, n);
        }
        let sides = self.sides(s, t)?;
        Ok(self.sums_with(s, t, sides, n))
    }

    /// The homogeneous sums at `(s, t)` read on the given sides of the knots.
    fn sums_with(&self, s: f64, t: f64, sides: [Limit; 2], n: usize) -> [HPoint; 3] {
        let mut acc = [HPoint::ZERO; 3];
        for (b, c) in self.blends.iter().zip(&self.ctrl) {
            let v = Self::blend_at(b, s, t, sides, n);
            for (a, x) in acc.iter_mut().zip(v) {
                if x != 0.0 {
                    *a += *c * x;
                }
            }
        }
        acc
    }

    /// The point at `(s, t)`; an atlas's on chart 0 ([`TSpline::eval_in`]).
    pub fn eval(&self, s: f64, t: f64) -> SplineResult<Vec3> {
        let [a, _, _] = self.sums(s, t, 0)?;
        a.project().ok_or_else(|| {
            SplineError::Invalid(format!("the blending functions vanish at ({s}, {t})"))
        })
    }

    /// The point and the first partial derivatives `[S, ∂S/∂s, ∂S/∂t]` at `(s, t)` (quotient
    /// rule on the homogeneous sums).
    pub fn derivs(&self, s: f64, t: f64) -> SplineResult<[Vec3; 3]> {
        let [a, a_s, a_t] = self.sums(s, t, 1)?;
        let p = a.project().ok_or_else(|| {
            SplineError::Invalid(format!("the blending functions vanish at ({s}, {t})"))
        })?;
        let d = |h: HPoint| (h.xyz() - p * h.w) / a.w;
        Ok([p, d(a_s), d(a_t)])
    }

    /// The unit normal `∂S/∂s × ∂S/∂t` at `(s, t)`, if the surface is regular there.
    pub fn normal(&self, s: f64, t: f64) -> SplineResult<Option<Vec3>> {
        let [_, ds, dt] = self.derivs(s, t)?;
        Ok(ds.cross(dt).normalized())
    }
}

#[cfg(test)]
mod tests;
