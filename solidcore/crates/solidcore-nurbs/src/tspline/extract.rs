//! Conversions: a tensor NURBS surface as a T-spline and back (a T-mesh without T-junctions is
//! a tensor B-spline; 2003 §3 and §5), and Bézier extraction — the surface as rational Bézier
//! patches over the rectangles where every blending function is one polynomial, each with the
//! rounding bound of its coefficients. Both read the domain inside each side's own frame.

use super::mesh::{Grid, TMesh};
use super::{invalid, sheet_frames, Blend, SplineError, SplineResult, TSpline};
use crate::parameter_line::{basis_bezier, check_knots};
use cad_geom::bezier::{bezier_point, HPoint};
use cad_geom::interval::UNIT;
use cad_values::Vec3;

/// Most unit-edge marks and coefficient products in one Bézier extraction.
const MAX_EXTRACT_WORK: usize = 1 << 26;

/// A rational tensor-product B-spline surface on plain numbers, the form a T-spline without
/// T-junctions takes: control point `(i, j)` (i along s, j along t) at `ctrl[j·count_s + i]`,
/// where `count_s` is the number of s knots less `degree[0] + 1`.
#[derive(Clone, Debug, PartialEq)]
pub struct Tensor {
    pub degree: [usize; 2],
    pub knots: [Vec<f64>; 2],
    pub ctrl: Vec<HPoint>,
}

impl Tensor {
    /// The control-point counts along s and t, once the knots, the degrees and the controls are
    /// checked to agree, and every control is finite with a positive weight.
    pub fn count(&self) -> SplineResult<[usize; 2]> {
        for k in &self.knots {
            check_knots(k)?;
        }
        if self.ctrl.iter().any(|h| !h.is_finite() || !(h.w > 0.0)) {
            return invalid("a tensor surface's controls must be finite with positive weights");
        }
        crate::tensor::dimensions(self.degree, &self.knots, self.ctrl.len()).map_err(|_| {
            SplineError::Invalid(
                "the knots, degrees and control points of a tensor surface do not agree".into(),
            )
        })
    }

    /// The same surface on the same domain with clamped knot vectors: each row of control points
    /// cut to the domain by Boehm insertion ([`crate::knot_cut::segment_guide_data`], NURBS Book
    /// §5.3), each blend factor from its own knot difference so a large weight keeps its digits.
    pub fn clamped(&self) -> SplineResult<Tensor> {
        let mut out = self.clone();
        for d in 0..2 {
            let [nu, nv] = out.count()?;
            let p = out.degree.get(d).copied().unwrap_or(0);
            let (along, lines) = if d == 0 { (nu, nv) } else { (nv, nu) };
            let knots = out.knots.get(d).cloned().unwrap_or_default();
            let (Some(&lo), Some(&hi)) = (knots.get(p), knots.get(along)) else {
                return invalid("a tensor surface's knots do not cover its degree");
            };
            let at = |i: usize, j: usize| out.ctrl.get(j * nu + i).copied().unwrap_or(HPoint::ZERO);
            let mut cut_knots = Vec::new();
            let mut rows = Vec::with_capacity(lines);
            for line in 0..lines {
                let row: Vec<[f64; 4]> = (0..along)
                    .map(|k| if d == 0 { at(k, line) } else { at(line, k) })
                    .map(|h| [h.x, h.y, h.z, h.w])
                    .collect();
                let (k, r) = crate::knot_cut::segment_guide_data(p, &knots, &row, lo, hi)
                    .map_err(|e| SplineError::Invalid(e.to_string()))?;
                cut_knots = k;
                rows.push(r);
            }
            let point = |c: [f64; 4]| HPoint {
                x: c[0],
                y: c[1],
                z: c[2],
                w: c[3],
            };
            let len = rows.first().map_or(0, Vec::len);
            let mut ctrl = Vec::with_capacity(lines * len);
            if d == 0 {
                for r in &rows {
                    ctrl.extend(r.iter().copied().map(point));
                }
            } else {
                for j in 0..len {
                    ctrl.extend(
                        rows.iter()
                            .map(|r| r.get(j).copied().map_or(HPoint::ZERO, point)),
                    );
                }
            }
            if let Some(k) = out.knots.get_mut(d) {
                *k = cut_knots;
            }
            out.ctrl = ctrl;
        }
        out.count()?;
        Ok(out)
    }
}

/// A rational tensor Bézier patch over the parameter rectangle `s × t`: control point `(i, j)`
/// (i along s, j along t) at `ctrl[j·(degree[0]+1) + i]`.
#[derive(Clone, Debug, PartialEq)]
pub struct BezierPatch {
    pub s: [f64; 2],
    pub t: [f64; 2],
    pub degree: [usize; 2],
    pub ctrl: Vec<HPoint>,
    /// The most the homogeneous coordinates of `ctrl` can be off the exact Bernstein coefficients
    /// of the T-spline over the patch by the rounding of the extraction: `[x·w, y·w and z·w, w]`
    /// (derived where [`TSpline::bezier_elements`] computes it).
    pub rounding: [f64; 2],
}

impl BezierPatch {
    /// Control point `(i, j)`.
    pub fn point(&self, i: usize, j: usize) -> HPoint {
        self.ctrl
            .get(j * (self.degree[0] + 1) + i)
            .copied()
            .unwrap_or(HPoint::ZERO)
    }
    /// Homogeneous point at global parameters `(s, t)` (de Casteljau along s, then along t).
    pub fn eval_h(&self, s: f64, t: f64) -> HPoint {
        let x = (s - self.s[0]) / (self.s[1] - self.s[0]);
        let y = (t - self.t[0]) / (self.t[1] - self.t[0]);
        let [ps, pt] = self.degree;
        let column: Vec<HPoint> = (0..=pt)
            .map(|j| bezier_point(&(0..=ps).map(|i| self.point(i, j)).collect::<Vec<_>>(), x))
            .collect();
        bezier_point(&column, y)
    }
    /// Point at global parameters `(s, t)`.
    pub fn eval(&self, s: f64, t: f64) -> Option<Vec3> {
        self.eval_h(s, t).project()
    }
    /// The control points of one side as a Bézier curve: `0` t = t₀ (s rising), `1` s = s₁
    /// (t rising), `2` t = t₁ (s rising), `3` s = s₀ (t rising).
    pub fn side(&self, side: usize) -> Vec<HPoint> {
        let [ps, pt] = self.degree;
        match side {
            0 => (0..=ps).map(|i| self.point(i, 0)).collect(),
            1 => (0..=pt).map(|j| self.point(ps, j)).collect(),
            2 => (0..=ps).map(|i| self.point(i, pt)).collect(),
            _ => (0..=pt).map(|j| self.point(0, j)).collect(),
        }
    }
}

impl TSpline {
    /// A tensor NURBS surface of odd bi-degree as a T-spline on the full grid: column `i` of the
    /// mesh is knot `i + (p+1)/2` of the knot vector, so the blending function at a vertex is
    /// the B-spline basis function of that control point (rays that leave the mesh repeat the
    /// boundary line, 2003 §3). Knot vectors whose first and last `(p+1)/2 + 1` knots are not
    /// equal are clamped first (same surface on the same domain). Every side is a sheet side,
    /// with its `(p−1)/2` frame lines.
    pub fn from_tensor(n: &Tensor) -> SplineResult<TSpline> {
        n.count()?;
        let degree = n.degree;
        if degree.iter().any(|p| p % 2 == 0) {
            return Err(SplineError::Unsupported(
                "a NURBS surface of even degree as a T-spline".into(),
            ));
        }
        let ends_ok = |k: &[f64], p: usize| {
            let h = p.div_ceil(2);
            let same = |w: Option<&[f64]>| {
                w.is_some_and(|w| w.windows(2).all(|x| matches!(x, [a, b] if a == b)))
            };
            same(k.get(..=h)) && same(k.len().checked_sub(h + 1).and_then(|s| k.get(s..)))
        };
        let n = if n.knots.iter().zip(degree).all(|(k, p)| ends_ok(k, p)) {
            n.clone()
        } else {
            n.clamped()?
        };
        let lines = |k: &[f64], p: usize| -> Vec<f64> {
            let h = p.div_ceil(2);
            k.get(h..k.len().saturating_sub(h))
                .map(<[f64]>::to_vec)
                .unwrap_or_default()
        };
        let [ps, pt] = degree;
        let mesh = TMesh::tensor(lines(&n.knots[0], ps), lines(&n.knots[1], pt))?;
        TSpline::from_homogeneous(mesh, degree, n.ctrl)
    }

    /// The T-spline as a tensor NURBS surface, when its mesh has no T-junctions and every side
    /// is a sheet side. Each end of a knot vector repeats its outermost line `(p+1)/2` more
    /// times, as rays that leave the mesh do; that is the tensor's whole space only where the
    /// side has its frame. A side with no frame lines is one to be joined: the functions there
    /// read on into the neighbour, which is part of the tensor form (the extended chart), so such a
    /// T-spline has none of its own, and an atlas has none.
    pub fn to_tensor(&self) -> SplineResult<Tensor> {
        if self.atlas.is_some() {
            return Err(SplineError::Unsupported(
                "a cage of several charts as one tensor surface".into(),
            ));
        }
        if !self.mesh.is_regular() {
            return Err(SplineError::Unsupported(
                "a T-mesh with T-junctions as one tensor surface".into(),
            ));
        }
        if self.frames() != sheet_frames(self.degree) {
            return Err(SplineError::Unsupported(
                "a T-spline with a side to be joined as one tensor surface of its own".into(),
            ));
        }
        self.tensor_form()
    }

    /// The tensor whose knot vectors are the grid's lines with each end repeated `(p+1)/2` more
    /// times, as rays that leave the mesh repeat the end line, and whose controls are the
    /// T-spline's: the T-spline itself when its mesh has no T-junctions, whatever its frames (an
    /// extended chart's cut sides read the same repeated line; the `atlas` module notes).
    pub(super) fn tensor_form(&self) -> SplineResult<Tensor> {
        let pad = |k: &[f64], p: usize| -> Vec<f64> {
            let h = p.div_ceil(2);
            let (first, last) = (
                k.first().copied().unwrap_or(0.0),
                k.last().copied().unwrap_or(0.0),
            );
            std::iter::repeat_n(first, h)
                .chain(k.iter().copied())
                .chain(std::iter::repeat_n(last, h))
                .collect()
        };
        let g = &self.mesh.grid;
        let out = Tensor {
            degree: self.degree,
            knots: [pad(&g.s, self.degree[0]), pad(&g.t, self.degree[1])],
            ctrl: self.ctrl.clone(),
        };
        out.count()?;
        Ok(out)
    }

    /// The surface as rational Bézier patches over rectangles of the domain, inside each of
    /// which every blending function is one polynomial: the knot lines of all blending
    /// functions (each function's s-knots across its t-support and t-knots across its
    /// s-support) are marked on the index grid and the domain's cells are gathered into
    /// rectangles that no marked line crosses. Each function's Bernstein coefficients on a
    /// rectangle come from knot insertion ([`basis_bezier`]). Patches tile the domain (inside
    /// each side's own frame) and meet at T-points where their corners land on a neighbour's
    /// side. Each patch carries the rounding bound of its coefficients
    /// ([`BezierPatch::rounding`]).
    pub fn bezier_elements(&self) -> SplineResult<Vec<BezierPatch>> {
        if self.atlas.is_some() {
            return Err(SplineError::Unsupported(
                "the Bézier elements of a cage of several charts are not yet built".into(),
            ));
        }
        let g = &self.mesh.grid;
        let marks = knot_lines(g, &self.blends)?;
        let [s0f, s1f, t0f, t1f] = g.frames;
        let (ns, nt) = (g.ns(), g.nt());
        let (ci_end, cj_end) = (ns - 1 - s1f, nt - 1 - t1f);
        let mut taken = vec![false; ns * nt];
        let is_taken =
            |taken: &[bool], i: usize, j: usize| taken.get(j * ns + i).copied().unwrap_or(true);
        let mut rects = Vec::new();
        for cj in t0f..cj_end {
            for ci in s0f..ci_end {
                if is_taken(&taken, ci, cj) {
                    continue;
                }
                let mut i1 = ci + 1;
                while i1 < ci_end && !is_taken(&taken, i1, cj) && !marks.v(i1, cj) {
                    i1 += 1;
                }
                let mut j1 = cj + 1;
                while j1 < cj_end
                    && (ci..i1).all(|x| !is_taken(&taken, x, j1) && !marks.h(x, j1))
                    && (ci + 1..i1).all(|x| !marks.v(x, j1))
                {
                    j1 += 1;
                }
                for y in cj..j1 {
                    for x in ci..i1 {
                        if let Some(c) = taken.get_mut(y * ns + x) {
                            *c = true;
                        }
                    }
                }
                rects.push((ci, i1, cj, j1));
            }
        }
        let val = |k: &[f64], i: usize| k.get(i).copied().unwrap_or(0.0);
        let [ps, pt] = self.degree;
        let mut work = 0usize;
        let mut out = Vec::new();
        for (i0, i1, j0, j1) in rects {
            let (s0, s1, t0, t1) = (val(&g.s, i0), val(&g.s, i1), val(&g.t, j0), val(&g.t, j1));
            if !(s0 < s1 && t0 < t1) {
                continue;
            }
            let mut ctrl = vec![HPoint::ZERO; (ps + 1) * (pt + 1)];
            // The terms summed into each coefficient and the sums of their sizes (of x·w, y·w
            // and z·w, and of w), for the rounding bound; they do not enter the coefficients.
            let (mut terms, mut size, mut weight) = (0usize, 0.0f64, 0.0f64);
            for (b, c) in self.blends.iter().zip(&self.ctrl) {
                let [[bs0, bs1], [bt0, bt1]] = b.support();
                if !(s1.min(bs1) > s0.max(bs0) && t1.min(bt1) > t0.max(bt0)) {
                    continue;
                }
                work += ctrl.len();
                if work > MAX_EXTRACT_WORK {
                    return Err(SplineError::TooLarge(
                        "Bézier extraction needs too much work".into(),
                    ));
                }
                let cs = basis_bezier(&b.sv, s0, s1)?;
                let ct = basis_bezier(&b.tv, t0, t1)?;
                for (j, bj) in ct.iter().enumerate() {
                    for (i, bi) in cs.iter().enumerate() {
                        if let Some(slot) = ctrl.get_mut(j * (ps + 1) + i) {
                            *slot += *c * (bi * bj);
                        }
                    }
                }
                terms += 1;
                size += c.x.abs().max(c.y.abs()).max(c.z.abs());
                weight += c.w.abs();
            }
            if ctrl.iter().any(|h| !h.is_finite() || !(h.w > 0.0)) {
                return invalid("a Bézier patch has a non-positive weight");
            }
            out.push(BezierPatch {
                s: [s0, s1],
                t: [t0, t1],
                degree: self.degree,
                ctrl,
                rounding: [
                    extraction_rounding(self.degree, terms, size),
                    extraction_rounding(self.degree, terms, weight),
                ],
            });
        }
        Ok(out)
    }
}

/// The rounding bound of a Bézier patch's coefficients ([`TSpline::bezier_elements`]): how far a
/// homogeneous coordinate can be from the exact Bernstein coefficient, for `terms` blending
/// functions summed whose control points' sizes in that coordinate add up to `size` (computed;
/// the largest of `x·w`, `y·w` and `z·w`, or `w`).
///
/// Derivation (Higham, *Accuracy and Stability of Numerical Algorithms*, §3.1: `γ_n = n u /
/// (1 − n u)` bounds a chain of `n` rounded operations; definitions-and-certificates.md §4.4):
///
/// 1. One function's Bernstein coefficient on the patch ([`basis_bezier`]) is a sum of leaves,
///    each a product of split factors `(x − a)/(b − a)` in `[0, 1]` (three roundings each, or an
///    exact 1) taken one per knot insertion. Along any path of the insertion tree each insertion
///    of the patch's low end drops a knot below it or one above it, and each insertion of its
///    high end one above it or one below it, from `p + 2` knots: at most `m = 2p + 4` insertions,
///    so `4m` roundings a leaf, and at most `L = 2^m` leaves (two children an insertion), whose
///    non-negative sum adds `L` more. So the coefficient `β` is computed as `β (1 + θ)`, `|θ| ≤
///    γ_(4m + L)`, and `0 ≤ β ≤ 1` (convex knot insertion of a function at most 1).
/// 2. The patch's coefficient `Σ_b c_b (β_i β_j)` adds two products a term and `terms` sums, so a
///    coordinate is off by at most `γ_K Σ_b |c_b| β_i β_j ≤ γ_K Σ_b |c_b|` (`c_b` that coordinate
///    of the control point), with `K = 4m_s + L_s + 4m_t + L_t + 2 + terms`.
/// 3. `size`, the computed `Σ_b |c_b|`, is the exact sum times at most `1 + γ_terms`.
///
/// So the bound is `γ_K · size · (1 + γ_terms)`. It is infinite where `K u` reaches 1, which no
/// degree up to [`crate::MAX_SPLINE_DEGREE`] does.
fn extraction_rounding(degree: [usize; 2], terms: usize, size: f64) -> f64 {
    let gamma = |n: f64| {
        let nu = n * UNIT;
        if nu < 1.0 {
            nu / (1.0 - nu)
        } else {
            f64::INFINITY
        }
    };
    // `4m + L` for one direction of degree `p`, as a float (`2^m` outgrows `usize` on 32 bits; an
    // exact power of two below `2^64`, infinite past it).
    let one = |p: usize| {
        let m = 2 * p + 4;
        let leaves = u32::try_from(m)
            .ok()
            .and_then(|m| 1u64.checked_shl(m))
            .map_or(f64::INFINITY, |l| l as f64);
        4.0 * m as f64 + leaves
    };
    let [ps, pt] = degree;
    let k = one(ps) + one(pt) + 2.0 + terms as f64;
    gamma(k) * size * (1.0 + gamma(terms as f64))
}

/// The unit edges of the index grid that carry a knot line of some blending function: each
/// function's s-knots across its t-support and its t-knots across its s-support.
fn knot_lines(g: &Grid, blends: &[Blend]) -> SplineResult<Grid> {
    let mut m = Grid::empty(g.s.clone(), g.t.clone())?;
    let mut work = 0usize;
    for b in blends {
        let (Some(&s0), Some(&s1), Some(&t0), Some(&t1)) =
            (b.s.first(), b.s.last(), b.t.first(), b.t.last())
        else {
            continue;
        };
        work += (b.s.len() * (t1 - t0)) + (b.t.len() * (s1 - s0));
        if work > MAX_EXTRACT_WORK {
            return Err(SplineError::TooLarge(
                "Bézier extraction needs too much work".into(),
            ));
        }
        for &x in &b.s {
            (t0..t1).for_each(|y| m.set_v(x, y));
        }
        for &y in &b.t {
            (s0..s1).for_each(|x| m.set_h(x, y));
        }
    }
    Ok(m)
}
