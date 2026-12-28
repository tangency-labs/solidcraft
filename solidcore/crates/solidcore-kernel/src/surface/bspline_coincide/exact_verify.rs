//! Exact rational certification for Tier 1 B-spline/B-spline algebraic identity, exact `C^k`
//! peel lines, and exact collinearity (`D x dir == 0`).
//!
//! Floating-point arithmetic may ONLY propose candidate maps or disprove zero; every
//! `CellVerdict::Identical`, every `CellVerdict::GraphPeelApart` peel strip, and every
//! `pi_d(A) == pi_d(B o phi)` collinearity check is proved over exact `ExactRat` arithmetic on
//! the exact IEEE-754 dyadic rational inputs (zero knot merging, zero endpoint snapping, zero
//! overflow/underflow on extreme weight gauges such as `2^+-600`).

use core::cmp::Ordering;

use cad_geom::interval::{next_down, next_up, norm3_upper, Ivl};

use super::exact_rat::ExactRat;
use super::{
    cross3, eval_bez_cell, fp_cell_clearly_apart, norm3, scale3, try_vec, AffineMap, BezCell,
    CellVerdict, CertifiedCoincidence, ExactBoundarySegment, ExactSpanCurve, ExactWork, SurfaceNet,
    MAX_GRID_CELLS, MAX_PATCH_DEGREE,
};

/// Exact control-pole input representation prior to exact `ExactRat` Boehm decomposition.
#[derive(Clone, Debug)]
pub(super) enum RawPoles {
    /// Original untouched homogeneous poles `[wx, wy, wz, w]`, `w > 0`.
    Homogeneous(Vec<[f64; 4]>),
    /// Exact Cartesian poles `[x, y, z]` and optional weights `w > 0`, converted to homogeneous
    /// `[x*w, y*w, z*w, w]` inside `ExactRat` with zero floating-point rounding.
    Cartesian {
        poles: Vec<[f64; 3]>,
        weights: Option<Vec<f64>>,
    },
}

impl RawPoles {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Homogeneous(v) => v.len(),
            Self::Cartesian { poles, .. } => poles.len(),
        }
    }

    fn exact_at(&self, idx: usize) -> Option<[ExactRat; 4]> {
        match self {
            Self::Homogeneous(v) => pole_to_exact(v.get(idx)?),
            Self::Cartesian { poles, weights } => {
                let pt = poles.get(idx)?;
                let w = match weights {
                    Some(ws) => *ws.get(idx)?,
                    None => 1.0,
                };
                let wr = ExactRat::from_f64(w)?;
                if wr.signum() <= 0 {
                    return None;
                }
                let x = ExactRat::from_f64(pt[0])?.mul(&wr)?;
                let y = ExactRat::from_f64(pt[1])?.mul(&wr)?;
                let z = ExactRat::from_f64(pt[2])?.mul(&wr)?;
                Some([x, y, z, wr])
            }
        }
    }

    fn bit_eq_at(&self, i: usize, other: &Self, j: usize) -> bool {
        match (self, other) {
            (Self::Homogeneous(a), Self::Homogeneous(b)) => a.get(i) == b.get(j),
            (
                Self::Cartesian {
                    poles: pa,
                    weights: wa,
                },
                Self::Cartesian {
                    poles: pb,
                    weights: wb,
                },
            ) => {
                pa.get(i) == pb.get(j)
                    && wa.as_ref().and_then(|v| v.get(i)).copied().unwrap_or(1.0)
                        == wb.as_ref().and_then(|v| v.get(j)).copied().unwrap_or(1.0)
            }
            _ => false,
        }
    }
}

/// Raw exact `f64` control-net definition of a rational B-spline surface prior to exact `ExactRat`
/// Boehm decomposition and optional exact `ExactRat` domain restriction.
#[derive(Clone, Debug)]
pub(super) struct RawBSplineNet {
    pub u_degree: usize,
    pub v_degree: usize,
    pub u_count: usize,
    pub v_count: usize,
    pub u_knots: Vec<f64>,
    pub v_knots: Vec<f64>,
    /// Row-major `i * v_count + j` poles (homogeneous or exact Cartesian+weights).
    pub poles: RawPoles,
    /// Optional exact domain `[u0, u1, v0, v1]` restricted inside `ExactRat` (zero float `split_srf`).
    pub clip_domain: Option<[f64; 4]>,
}

/// Exact `ExactRat` boundary and cell payload stored on `CertifiedCoincidence` so `solidcore-ssi`
/// carries exact mapped `B` breaks, exact edge-collapse proofs, pre-normalized span curves,
/// and independent exact surface evaluation on untouched `A` and `B` control nets.
#[derive(Clone, Debug)]
pub(super) struct ExactCertData {
    map: ExactAffineMap,
    u_grid_a: Vec<ExactRat>,
    v_grid_a: Vec<ExactRat>,
    cells_a: Vec<ExactBezCell>,
    pieces_a: Vec<ExactBezCell>,
    pieces_b: Vec<ExactBezCell>,
    dom_a: [ExactRat; 4],
    dom_b: [ExactRat; 4],
}

/// Exact axis-aligned affine parameter map `phi: A -> B` over `ExactRat`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ExactAffineMap {
    pub swap_uv: bool,
    pub au: ExactRat,
    pub bu: ExactRat,
    pub av: ExactRat,
    pub bv: ExactRat,
}

impl ExactAffineMap {
    pub(super) fn identity(swap_uv: bool) -> Self {
        Self {
            swap_uv,
            au: ExactRat::one(),
            bu: ExactRat::zero(),
            av: ExactRat::one(),
            bv: ExactRat::zero(),
        }
    }

    pub(super) fn from_f64_map(map: &AffineMap) -> Option<Self> {
        let au = ExactRat::from_f64(map.au)?;
        let bu = ExactRat::from_f64(map.bu)?;
        let av = ExactRat::from_f64(map.av)?;
        let bv = ExactRat::from_f64(map.bv)?;
        if au.is_zero() || av.is_zero() {
            return None;
        }
        Some(Self {
            swap_uv: map.swap_uv,
            au,
            bu,
            av,
            bv,
        })
    }

    /// Untrusted continued-fraction rationalization of a Gauss-Newton proposed `AffineMap`
    /// (recovers exact small-denominator slopes/offsets like `-1`, `2`, `1/3` from `1e-15`-noisy
    /// numerical proposals). The returned candidate MUST still pass exact `ExactRat` certification.
    pub(super) fn rationalize_f64_map(map: &AffineMap) -> Option<Self> {
        let au = rationalize_f64(map.au, 10_000, 1e-11).or_else(|| ExactRat::from_f64(map.au))?;
        let bu = rationalize_f64(map.bu, 10_000, 1e-11).or_else(|| ExactRat::from_f64(map.bu))?;
        let av = rationalize_f64(map.av, 10_000, 1e-11).or_else(|| ExactRat::from_f64(map.av))?;
        let bv = rationalize_f64(map.bv, 10_000, 1e-11).or_else(|| ExactRat::from_f64(map.bv))?;
        if au.is_zero() || av.is_zero() {
            return None;
        }
        Some(Self {
            swap_uv: map.swap_uv,
            au,
            bu,
            av,
            bv,
        })
    }

    pub(super) fn dihedral_domain(
        dom_a: &[ExactRat; 4],
        dom_b: &[ExactRat; 4],
        swap_uv: bool,
        flip_u: bool,
        flip_v: bool,
    ) -> Option<Self> {
        let du_a = dom_a[1].sub(&dom_a[0])?;
        let dv_a = dom_a[3].sub(&dom_a[2])?;
        if du_a.signum() <= 0 || dv_a.signum() <= 0 {
            return None;
        }
        let (target_u, target_v) = if swap_uv {
            ((&dom_b[2], &dom_b[3]), (&dom_b[0], &dom_b[1]))
        } else {
            ((&dom_b[0], &dom_b[1]), (&dom_b[2], &dom_b[3]))
        };
        let (tu0, tu1) = if flip_u {
            (target_u.1, target_u.0)
        } else {
            (target_u.0, target_u.1)
        };
        let (tv0, tv1) = if flip_v {
            (target_v.1, target_v.0)
        } else {
            (target_v.0, target_v.1)
        };
        let au = tu1.sub(tu0)?.div(&du_a)?;
        let bu = tu0.sub(&au.mul(&dom_a[0])?)?;
        let av = tv1.sub(tv0)?.div(&dv_a)?;
        let bv = tv0.sub(&av.mul(&dom_a[2])?)?;
        if au.is_zero() || av.is_zero() {
            return None;
        }
        Some(Self {
            swap_uv,
            au,
            bu,
            av,
            bv,
        })
    }

    pub(super) fn to_f64_map(&self) -> Option<AffineMap> {
        let au = self.au.to_f64_approx();
        let bu = self.bu.to_f64_approx();
        let av = self.av.to_f64_approx();
        let bv = self.bv.to_f64_approx();
        if !(au.is_finite()
            && bu.is_finite()
            && av.is_finite()
            && bv.is_finite()
            && au != 0.0
            && av != 0.0)
        {
            return None;
        }
        Some(AffineMap {
            swap_uv: self.swap_uv,
            au,
            bu,
            av,
            bv,
        })
    }

    fn apply_u(&self, u: &ExactRat) -> Option<ExactRat> {
        self.au.mul(u)?.add(&self.bu)
    }

    fn apply_v(&self, v: &ExactRat) -> Option<ExactRat> {
        self.av.mul(v)?.add(&self.bv)
    }

    fn inv_u(&self, x: &ExactRat) -> Option<ExactRat> {
        x.sub(&self.bu)?.div(&self.au)
    }

    fn inv_v(&self, y: &ExactRat) -> Option<ExactRat> {
        y.sub(&self.bv)?.div(&self.av)
    }

    fn pullback_rect(&self, dom_b: &[ExactRat; 4]) -> Option<[ExactRat; 4]> {
        let (bu_range, bv_range) = if self.swap_uv {
            ((&dom_b[2], &dom_b[3]), (&dom_b[0], &dom_b[1]))
        } else {
            ((&dom_b[0], &dom_b[1]), (&dom_b[2], &dom_b[3]))
        };
        let ua = self.inv_u(bu_range.0)?;
        let ub = self.inv_u(bu_range.1)?;
        let va = self.inv_v(bv_range.0)?;
        let vb = self.inv_v(bv_range.1)?;
        let (u0, u1) = if ua.cmp_val(&ub)? == Ordering::Greater {
            (ub, ua)
        } else {
            (ua, ub)
        };
        let (v0, v1) = if va.cmp_val(&vb)? == Ordering::Greater {
            (vb, va)
        } else {
            (va, vb)
        };
        if u0.cmp_val(&u1)? != Ordering::Less || v0.cmp_val(&v1)? != Ordering::Less {
            return None;
        }
        Some([u0, u1, v0, v1])
    }

    fn apply_pair(&self, u: &ExactRat, v: &ExactRat) -> Option<(ExactRat, ExactRat)> {
        let su = self.apply_u(u)?;
        let sv = self.apply_v(v)?;
        Some(if self.swap_uv { (sv, su) } else { (su, sv) })
    }

    fn remap_piece_b(&self, b: &ExactBezCell) -> Option<ExactBezCell> {
        let rect = self.pullback_rect(&[b.u0.clone(), b.u1.clone(), b.v0.clone(), b.v1.clone()])?;
        let (du, dv) = if self.swap_uv {
            (b.dv, b.du)
        } else {
            (b.du, b.dv)
        };
        let flip_u = self.au.signum() < 0;
        let flip_v = self.av.signum() < 0;
        let mut c = try_vec(b.c.len())?;
        for i in 0..=du {
            let si = if flip_u { du - i } else { i };
            for j in 0..=dv {
                let sj = if flip_v { dv - j } else { j };
                let src = if self.swap_uv {
                    sj * (b.dv + 1) + si
                } else {
                    si * (b.dv + 1) + sj
                };
                c.push(b.c.get(src)?.clone());
            }
        }
        Some(ExactBezCell {
            u0: rect[0].clone(),
            u1: rect[1].clone(),
            v0: rect[2].clone(),
            v1: rect[3].clone(),
            du,
            dv,
            c,
        })
    }
}

/// Exact rational Bézier cell over `[u0, u1] x [v0, v1]` with homogeneous `ExactRat` poles.
#[derive(Clone, Debug)]
pub(super) struct ExactBezCell {
    pub u0: ExactRat,
    pub u1: ExactRat,
    pub v0: ExactRat,
    pub v1: ExactRat,
    pub du: usize,
    pub dv: usize,
    pub c: Vec<[ExactRat; 4]>,
}

/// Exact rational B-spline surface decomposed into exact `ExactBezCell`s.
#[derive(Clone, Debug)]
pub(super) struct ExactNet {
    pub u_degree: usize,
    pub v_degree: usize,
    pub u_knots: Vec<ExactRat>,
    pub v_knots: Vec<ExactRat>,
    pub domain: [ExactRat; 4],
    pub pieces: Vec<ExactBezCell>,
}

fn f64_slice_to_exact(vals: &[f64]) -> Option<Vec<ExactRat>> {
    let mut out = try_vec(vals.len())?;
    for &x in vals {
        out.push(ExactRat::from_f64(x)?);
    }
    Some(out)
}

fn pole_to_exact(h: &[f64; 4]) -> Option<[ExactRat; 4]> {
    let w = ExactRat::from_f64(h[3])?;
    if w.signum() <= 0 {
        return None;
    }
    Some([
        ExactRat::from_f64(h[0])?,
        ExactRat::from_f64(h[1])?,
        ExactRat::from_f64(h[2])?,
        w,
    ])
}

/// Stage 0 fast exact structural check directly on raw B-spline control nets (zero Boehm
/// decomposition): checks all 8 dihedral orientations for exact knot affine equivalence and exact
/// projective control-pole equality `X_A * w_B == X_B * w_A` (handling arbitrary positive weight
/// gauges including `2^+-600`).
pub(super) fn exact_structural_full_coincidence(
    a: &RawBSplineNet,
    b: &RawBSplineNet,
) -> Option<CertifiedCoincidence> {
    if a.clip_domain.is_some() || b.clip_domain.is_some() {
        return None;
    }
    let ua_k = f64_slice_to_exact(&a.u_knots)?;
    let va_k = f64_slice_to_exact(&a.v_knots)?;
    let ub_k = f64_slice_to_exact(&b.u_knots)?;
    let vb_k = f64_slice_to_exact(&b.v_knots)?;
    let dom_a = [
        ua_k.get(a.u_degree)?.clone(),
        ua_k.get(a.u_count)?.clone(),
        va_k.get(a.v_degree)?.clone(),
        va_k.get(a.v_count)?.clone(),
    ];
    let dom_b = [
        ub_k.get(b.u_degree)?.clone(),
        ub_k.get(b.u_count)?.clone(),
        vb_k.get(b.v_degree)?.clone(),
        vb_k.get(b.v_count)?.clone(),
    ];
    for swap_uv in [false, true] {
        let (b_du, b_dv, b_nu, b_nv, b_uk, b_vk) = if swap_uv {
            (b.v_degree, b.u_degree, b.v_count, b.u_count, &vb_k, &ub_k)
        } else {
            (b.u_degree, b.v_degree, b.u_count, b.v_count, &ub_k, &vb_k)
        };
        if a.u_degree != b_du
            || a.v_degree != b_dv
            || a.u_count != b_nu
            || a.v_count != b_nv
            || ua_k.len() != b_uk.len()
            || va_k.len() != b_vk.len()
        {
            continue;
        }
        for flip_u in [false, true] {
            for flip_v in [false, true] {
                let Some(map) =
                    ExactAffineMap::dihedral_domain(&dom_a, &dom_b, swap_uv, flip_u, flip_v)
                else {
                    continue;
                };
                // Verify every knot of A maps EXACTLY to the corresponding knot of B.
                let mut knots_match = true;
                for (i, ka) in ua_k.iter().enumerate() {
                    let bi = if flip_u { b_uk.len() - 1 - i } else { i };
                    let Some(kb) = b_uk.get(bi) else {
                        knots_match = false;
                        break;
                    };
                    if map.apply_u(ka).as_ref() != Some(kb) {
                        knots_match = false;
                        break;
                    }
                }
                if !knots_match {
                    continue;
                }
                for (j, ka) in va_k.iter().enumerate() {
                    let bj = if flip_v { b_vk.len() - 1 - j } else { j };
                    let Some(kb) = b_vk.get(bj) else {
                        knots_match = false;
                        break;
                    };
                    if map.apply_v(ka).as_ref() != Some(kb) {
                        knots_match = false;
                        break;
                    }
                }
                if !knots_match {
                    continue;
                }
                // Verify exact projective pole equality `X_A * w_B == X_B * w_A` (constant gauge
                // scaling `w_B / w_A = const` across the net is required for rational B-splines so
                // the rational basis weights stay projectively equivalent!).
                let mut gauge: Option<ExactRat> = None;
                let mut poles_match = true;
                'poles: for i in 0..a.u_count {
                    let si = if flip_u { a.u_count - 1 - i } else { i };
                    for j in 0..a.v_count {
                        let sj = if flip_v { a.v_count - 1 - j } else { j };
                        let idx_a = i * a.v_count + j;
                        let idx_b = if swap_uv {
                            sj * b.v_count + si
                        } else {
                            si * b.v_count + sj
                        };
                        // Bit-identical shortcut when poles and weights are identical.
                        if a.poles.bit_eq_at(idx_a, &b.poles, idx_b)
                            && gauge.as_ref().is_none_or(|g| *g == ExactRat::one())
                        {
                            if gauge.is_none() {
                                gauge = Some(ExactRat::one());
                            }
                            continue;
                        }
                        let (Some(pa), Some(pb)) =
                            (a.poles.exact_at(idx_a), b.poles.exact_at(idx_b))
                        else {
                            poles_match = false;
                            break 'poles;
                        };
                        let Some(ratio) = pb[3].div(&pa[3]) else {
                            poles_match = false;
                            break 'poles;
                        };
                        match &gauge {
                            None => gauge = Some(ratio),
                            Some(g) if *g == ratio => {}
                            Some(_) => {
                                poles_match = false;
                                break 'poles;
                            }
                        }
                        for (a_coord, b_coord) in pa.iter().take(3).zip(pb.iter().take(3)) {
                            let (Some(lhs), Some(rhs)) = (a_coord.mul(&pb[3]), b_coord.mul(&pa[3]))
                            else {
                                poles_match = false;
                                break 'poles;
                            };
                            if lhs != rhs {
                                poles_match = false;
                                break 'poles;
                            }
                        }
                    }
                }
                if !poles_match {
                    continue;
                }
                let f64_map = map.to_f64_map()?;
                let u_grid = exact_distinct_breaks(&ua_k, &dom_a[0], &dom_a[1])?;
                let v_grid = exact_distinct_breaks(&va_k, &dom_a[2], &dom_a[3])?;
                let mu = u_grid.len().checked_sub(1)?;
                let nv = v_grid.len().checked_sub(1)?;
                if mu == 0 || nv == 0 || mu.checked_mul(nv)? > MAX_GRID_CELLS {
                    return None;
                }
                return Some(CertifiedCoincidence {
                    map: f64_map,
                    u_grid: u_grid.iter().map(ExactRat::to_f64_approx).collect(),
                    v_grid: v_grid.iter().map(ExactRat::to_f64_approx).collect(),
                    cells: vec![vec![CellVerdict::Identical; nv]; mu],
                    covers_all_a: true,
                    covers_all_b: true,
                    all_overlap_identical: true,
                    all_overlap_resolved: true,
                    has_global_projection: false,
                    overhangs_disjoint: true,
                    exact_data: None,
                });
            }
        }
    }
    None
}

fn exact_distinct_breaks(
    knots: &[ExactRat],
    lo: &ExactRat,
    hi: &ExactRat,
) -> Option<Vec<ExactRat>> {
    let mut out = vec![lo.clone(), hi.clone()];
    for k in knots {
        if k.cmp_val(lo)? == Ordering::Greater && k.cmp_val(hi)? == Ordering::Less {
            out.push(k.clone());
        }
    }
    sort_and_dedup_exact(&mut out)?;
    Some(out)
}

impl ExactNet {
    /// Builds an exact rational Bézier decomposition via exact `ExactRat` Boehm knot insertion
    /// from raw input `f64` knots and homogeneous poles.
    pub(super) fn from_raw(raw: &RawBSplineNet, work: &ExactWork<'_>) -> Option<Self> {
        let (p, q) = (raw.u_degree, raw.v_degree);
        if p == 0 || q == 0 || p > MAX_PATCH_DEGREE || q > MAX_PATCH_DEGREE {
            return None;
        }
        let u_knots = f64_slice_to_exact(&raw.u_knots)?;
        let v_knots = f64_slice_to_exact(&raw.v_knots)?;
        if raw.u_count <= p
            || raw.v_count <= q
            || u_knots.len() != raw.u_count.checked_add(p + 1)?
            || v_knots.len() != raw.v_count.checked_add(q + 1)?
            || raw.poles.len() != raw.u_count.checked_mul(raw.v_count)?
        {
            return None;
        }
        let domain = [
            u_knots.get(p)?.clone(),
            u_knots.get(raw.u_count)?.clone(),
            v_knots.get(q)?.clone(),
            v_knots.get(raw.v_count)?.clone(),
        ];
        if domain[0].cmp_val(&domain[1])? != Ordering::Less
            || domain[2].cmp_val(&domain[3])? != Ordering::Less
        {
            return None;
        }
        let mut rows_h: Vec<Vec<[ExactRat; 4]>> = try_vec(raw.u_count)?;
        for i in 0..raw.u_count {
            let mut row = try_vec(raw.v_count)?;
            for j in 0..raw.v_count {
                row.push(raw.poles.exact_at(i * raw.v_count + j)?);
            }
            rows_h.push(row);
        }
        let mut v_decomposed = try_vec(rows_h.len())?;
        for row in rows_h {
            v_decomposed.push(decompose_curve_exact(&v_knots, q, row, work)?);
        }
        let v_spans = v_decomposed.first().map_or(0, Vec::len);
        if v_spans == 0 {
            return None;
        }
        let mut pieces = Vec::new();
        for s in 0..v_spans {
            let v_span = v_decomposed.first()?.get(s)?;
            let mut columns = try_vec(q.checked_add(1)?)?;
            for j in 0..=q {
                let mut col = try_vec(v_decomposed.len())?;
                for row in &v_decomposed {
                    col.push(row.get(s)?.points.get(j)?.clone());
                }
                columns.push(decompose_curve_exact(&u_knots, p, col, work)?);
            }
            let u_spans = columns.first().map_or(0, Vec::len);
            for r in 0..u_spans {
                let u_span = columns.first()?.get(r)?;
                let mut c = try_vec(p.checked_add(1)?.checked_mul(q.checked_add(1)?)?)?;
                for i in 0..=p {
                    for col in &columns {
                        c.push(col.get(r)?.points.get(i)?.clone());
                    }
                }
                pieces.push(ExactBezCell {
                    u0: u_span.t0.clone(),
                    u1: u_span.t1.clone(),
                    v0: v_span.t0.clone(),
                    v1: v_span.t1.clone(),
                    du: p,
                    dv: q,
                    c,
                });
            }
        }
        let (domain, pieces) = if let Some(clip) = raw.clip_domain {
            let cu0 = ExactRat::from_f64(clip[0])?;
            let cu1 = ExactRat::from_f64(clip[1])?;
            let cv0 = ExactRat::from_f64(clip[2])?;
            let cv1 = ExactRat::from_f64(clip[3])?;
            if cu0.cmp_val(&domain[0])? == Ordering::Less
                || cu1.cmp_val(&domain[1])? == Ordering::Greater
                || cu0.cmp_val(&cu1)? != Ordering::Less
                || cv0.cmp_val(&domain[2])? == Ordering::Less
                || cv1.cmp_val(&domain[3])? == Ordering::Greater
                || cv0.cmp_val(&cv1)? != Ordering::Less
            {
                return None;
            }
            let mut clipped = Vec::new();
            for pc in &pieces {
                let ou0 = if pc.u0.cmp_val(&cu0)? == Ordering::Less {
                    &cu0
                } else {
                    &pc.u0
                };
                let ou1 = if pc.u1.cmp_val(&cu1)? == Ordering::Greater {
                    &cu1
                } else {
                    &pc.u1
                };
                let ov0 = if pc.v0.cmp_val(&cv0)? == Ordering::Less {
                    &cv0
                } else {
                    &pc.v0
                };
                let ov1 = if pc.v1.cmp_val(&cv1)? == Ordering::Greater {
                    &cv1
                } else {
                    &pc.v1
                };
                if ou0.cmp_val(ou1)? == Ordering::Less && ov0.cmp_val(ov1)? == Ordering::Less {
                    clipped.push(exact_restrict_cell(pc, ou0, ou1, ov0, ov1, work)?);
                }
            }
            if clipped.is_empty() {
                return None;
            }
            ([cu0, cu1, cv0, cv1], clipped)
        } else {
            (domain, pieces)
        };
        Some(Self {
            u_degree: p,
            v_degree: q,
            u_knots,
            v_knots,
            domain,
            pieces,
        })
    }

    /// Fallback exact construction from already-decomposed Bézier pieces when raw net is absent.
    pub(super) fn from_surface_net(net: &SurfaceNet, work: &ExactWork<'_>) -> Option<Self> {
        if let Some(raw) = &net.raw_net {
            return Self::from_raw(raw, work);
        }
        let u_knots = f64_slice_to_exact(&net.u_knots)?;
        let v_knots = f64_slice_to_exact(&net.v_knots)?;
        let domain = [
            ExactRat::from_f64(net.domain[0])?,
            ExactRat::from_f64(net.domain[1])?,
            ExactRat::from_f64(net.domain[2])?,
            ExactRat::from_f64(net.domain[3])?,
        ];
        let mut pieces = try_vec(net.pieces.len())?;
        for p in &net.pieces {
            work.go_on()?;
            let c = exact_cell_poles(p)?;
            pieces.push(ExactBezCell {
                u0: ExactRat::from_f64(p.u0)?,
                u1: ExactRat::from_f64(p.u1)?,
                v0: ExactRat::from_f64(p.v0)?,
                v1: ExactRat::from_f64(p.v1)?,
                du: p.du,
                dv: p.dv,
                c,
            });
        }
        Some(Self {
            u_degree: net.u_degree,
            v_degree: net.v_degree,
            u_knots,
            v_knots,
            domain,
            pieces,
        })
    }
}

struct ExactCurveSpan {
    t0: ExactRat,
    t1: ExactRat,
    points: Vec<[ExactRat; 4]>,
}

fn span_of_exact(knots: &[ExactRat], p: usize, n: usize, t: &ExactRat) -> Option<usize> {
    if t.cmp_val(knots.get(n + 1)?)? != Ordering::Less {
        let mut k = n;
        while k > p && knots.get(k)?.cmp_val(knots.get(k + 1)?)? != Ordering::Less {
            k -= 1;
        }
        return Some(k);
    }
    let mut k = p;
    while k < n && knots.get(k + 1)?.cmp_val(t)? != Ordering::Greater {
        k += 1;
    }
    Some(k)
}

fn insert_knot_exact(
    knots: &[ExactRat],
    p: usize,
    points: &[[ExactRat; 4]],
    t: &ExactRat,
) -> Option<(Vec<ExactRat>, Vec<[ExactRat; 4]>)> {
    let n = points.len().checked_sub(1)?;
    let k = span_of_exact(knots, p, n, t)?;
    let mut out = try_vec(points.len().checked_add(1)?)?;
    let head_end = k.checked_sub(p)?;
    for pt in points.get(..=head_end)? {
        out.push(pt.clone());
    }
    let one = ExactRat::one();
    for i in (head_end + 1)..=k {
        let ki = knots.get(i)?;
        let kip = knots.get(i + p)?;
        let denom = kip.sub(ki)?;
        if denom.signum() <= 0 {
            return None;
        }
        let alpha = t.sub(ki)?.div(&denom)?;
        let one_minus = one.sub(&alpha)?;
        let a = points.get(i - 1)?;
        let b = points.get(i)?;
        let h = [
            one_minus.mul(&a[0])?.add(&alpha.mul(&b[0])?)?,
            one_minus.mul(&a[1])?.add(&alpha.mul(&b[1])?)?,
            one_minus.mul(&a[2])?.add(&alpha.mul(&b[2])?)?,
            one_minus.mul(&a[3])?.add(&alpha.mul(&b[3])?)?,
        ];
        out.push(h);
    }
    for pt in points.get(k..)? {
        out.push(pt.clone());
    }
    let mut grown = try_vec(knots.len().checked_add(1)?)?;
    for kv in knots.get(..=k)? {
        grown.push(kv.clone());
    }
    grown.push(t.clone());
    for kv in knots.get((k + 1)..)? {
        grown.push(kv.clone());
    }
    Some((grown, out))
}

fn decompose_curve_exact(
    knots_in: &[ExactRat],
    p: usize,
    points_in: Vec<[ExactRat; 4]>,
    work: &ExactWork<'_>,
) -> Option<Vec<ExactCurveSpan>> {
    let mut knots = knots_in.to_vec();
    let mut points = points_in;
    let n0 = points.len().checked_sub(1)?;
    let start = knots.get(p)?.clone();
    let end = knots.get(n0 + 1)?.clone();
    if start.cmp_val(&end)? != Ordering::Less {
        return None;
    }
    let mut values = Vec::new();
    for k in &knots {
        if k.cmp_val(&start)? != Ordering::Less && k.cmp_val(&end)? != Ordering::Greater {
            values.push(k.clone());
        }
    }
    sort_and_dedup_exact(&mut values)?;
    for t in values {
        let mut mult = knots.iter().filter(|&k| k == &t).count();
        while mult < p {
            work.go_on()?;
            (knots, points) = insert_knot_exact(&knots, p, &points, &t)?;
            mult += 1;
        }
    }
    let mut spans = Vec::new();
    for (k, pair) in knots.windows(2).enumerate().take(points.len()).skip(p) {
        if let [t0, t1] = pair {
            if t0.cmp_val(t1)? == Ordering::Less
                && t0.cmp_val(&start)? != Ordering::Less
                && t1.cmp_val(&end)? != Ordering::Greater
            {
                let seg = points.get((k - p)..=k)?.to_vec();
                spans.push(ExactCurveSpan {
                    t0: t0.clone(),
                    t1: t1.clone(),
                    points: seg,
                });
            }
        }
    }
    Some(spans)
}

/// Exact de Casteljau restriction of `cell` to `[cu0, cu1] x [cv0, cv1]` with ZERO snapping.
fn exact_restrict_cell(
    cell: &ExactBezCell,
    cu0: &ExactRat,
    cu1: &ExactRat,
    cv0: &ExactRat,
    cv1: &ExactRat,
    work: &ExactWork<'_>,
) -> Option<ExactBezCell> {
    let du_span = cell.u1.sub(&cell.u0)?;
    let dv_span = cell.v1.sub(&cell.v0)?;
    if du_span.signum() <= 0 || dv_span.signum() <= 0 {
        return None;
    }
    let s0 = cu0.sub(&cell.u0)?.div(&du_span)?;
    let s1 = cu1.sub(&cell.u0)?.div(&du_span)?;
    let t0 = cv0.sub(&cell.v0)?.div(&dv_span)?;
    let t1 = cv1.sub(&cell.v0)?.div(&dv_span)?;
    let zero = ExactRat::zero();
    let one = ExactRat::one();
    if s0.cmp_val(&zero)? == Ordering::Less
        || s1.cmp_val(&one)? == Ordering::Greater
        || s0.cmp_val(&s1)? != Ordering::Less
        || t0.cmp_val(&zero)? == Ordering::Less
        || t1.cmp_val(&one)? == Ordering::Greater
        || t0.cmp_val(&t1)? != Ordering::Less
    {
        return None;
    }
    let mut out = cell.clone();
    if s0 != zero || s1 != one {
        out = exact_restrict_dir(&out, 0, &s0, &s1, work)?;
    }
    if t0 != zero || t1 != one {
        out = exact_restrict_dir(&out, 1, &t0, &t1, work)?;
    }
    out.u0 = cu0.clone();
    out.u1 = cu1.clone();
    out.v0 = cv0.clone();
    out.v1 = cv1.clone();
    Some(out)
}

fn exact_restrict_dir(
    cell: &ExactBezCell,
    dir: usize,
    lo: &ExactRat,
    hi: &ExactRat,
    work: &ExactWork<'_>,
) -> Option<ExactBezCell> {
    let zero = ExactRat::zero();
    let one = ExactRat::one();
    if *lo == zero && *hi == one {
        return Some(cell.clone());
    }
    let left = if *hi == one {
        cell.clone()
    } else {
        exact_split_dir(cell, dir, hi, work)?.0
    };
    if *lo == zero {
        return Some(left);
    }
    let x = lo.div(hi)?;
    Some(exact_split_dir(&left, dir, &x, work)?.1)
}

fn exact_split_dir(
    cell: &ExactBezCell,
    dir: usize,
    x: &ExactRat,
    work: &ExactWork<'_>,
) -> Option<(ExactBezCell, ExactBezCell)> {
    let (du, dv) = (cell.du, cell.dv);
    let (n, m) = if dir == 0 { (du, dv) } else { (dv, du) };
    let idx = |i: usize, j: usize| {
        if dir == 0 {
            i * (dv + 1) + j
        } else {
            j * (dv + 1) + i
        }
    };
    let z4 = [
        ExactRat::zero(),
        ExactRat::zero(),
        ExactRat::zero(),
        ExactRat::zero(),
    ];
    let mut left = vec![z4.clone(); cell.c.len()];
    let mut right = vec![z4.clone(); cell.c.len()];
    let mut row = vec![z4; n + 1];
    let ox = ExactRat::one().sub(x)?;
    for j in 0..=m {
        for i in 0..=n {
            row.get_mut(i)?.clone_from(cell.c.get(idx(i, j))?);
        }
        for r in 0..=n {
            work.go_on()?;
            left.get_mut(idx(r, j))?.clone_from(row.first()?);
            right.get_mut(idx(n - r, j))?.clone_from(row.get(n - r)?);
            for i in 0..(n - r) {
                let a = row.get(i)?.clone();
                let b = row.get(i + 1)?.clone();
                let slot = row.get_mut(i)?;
                for ((s, av), bv) in slot.iter_mut().zip(&a).zip(&b) {
                    *s = ox.mul(av)?.add(&x.mul(bv)?)?;
                }
            }
        }
    }
    Some((
        ExactBezCell {
            u0: cell.u0.clone(),
            u1: cell.u1.clone(),
            v0: cell.v0.clone(),
            v1: cell.v1.clone(),
            du,
            dv,
            c: left,
        },
        ExactBezCell {
            u0: cell.u0.clone(),
            u1: cell.u1.clone(),
            v0: cell.v0.clone(),
            v1: cell.v1.clone(),
            du,
            dv,
            c: right,
        },
    ))
}

/// Exact projective cross-product `D_k = X_{A,k} W_B - X_{B,k} W_A` in tensor Bernstein form.
struct ExactCrossDiff {
    du: usize,
    dv: usize,
    comp: [Vec<ExactRat>; 3],
}

impl ExactCrossDiff {
    fn all_zero(&self) -> bool {
        self.comp
            .iter()
            .all(|vec| vec.iter().all(ExactRat::is_zero))
    }
}

fn exact_pascal_ratios(p1: usize, p2: usize) -> Option<Vec<ExactRat>> {
    let total = p1.checked_add(p2)?;
    if total > 2 * MAX_PATCH_DEGREE {
        return None;
    }
    let rows = super::pascal_u128(total)?;
    let r1 = rows.get(p1)?;
    let r2 = rows.get(p2)?;
    let rt = rows.get(total)?;
    let mut out = try_vec(p1.checked_add(1)?.checked_mul(p2.checked_add(1)?)?)?;
    for i in 0..=p1 {
        let c1 = *r1.get(i)?;
        for m in 0..=p2 {
            let c2 = *r2.get(m)?;
            let ct = *rt.get(i + m)?;
            let num = ExactRat::from_u128(c1.checked_mul(c2)?);
            let den = ExactRat::from_u128(ct);
            out.push(num.div(&den)?);
        }
    }
    Some(out)
}

fn exact_cross_product_diff(
    a: &ExactBezCell,
    b: &ExactBezCell,
    work: &ExactWork<'_>,
) -> Option<ExactCrossDiff> {
    if a.du > MAX_PATCH_DEGREE
        || a.dv > MAX_PATCH_DEGREE
        || b.du > MAX_PATCH_DEGREE
        || b.dv > MAX_PATCH_DEGREE
    {
        return None;
    }
    let wa0 = &a.c.first()?[3];
    let wb0 = &b.c.first()?[3];
    let const_w_a = a.c.iter().all(|h| h[3] == *wa0);
    let const_w_b = b.c.iter().all(|h| h[3] == *wb0);

    // Exact constant-weight equal-degree shortcut: mathematically identical to the full tensor
    // product divided by the constant basis sum `1`, with degree `(a.du, a.dv)`.
    if const_w_a && const_w_b && a.du == b.du && a.dv == b.dv {
        let len = a.c.len();
        let mut comp = [try_vec(len)?, try_vec(len)?, try_vec(len)?];
        for (ha, hb) in a.c.iter().zip(&b.c) {
            work.go_on()?;
            for ((slot, av), bv) in comp
                .iter_mut()
                .zip(ha.iter().take(3))
                .zip(hb.iter().take(3))
            {
                let d = av.mul(wb0)?.sub(&bv.mul(wa0)?)?;
                slot.push(d);
            }
        }
        return Some(ExactCrossDiff {
            du: a.du,
            dv: a.dv,
            comp,
        });
    }

    let du = a.du + b.du;
    let dv = a.dv + b.dv;
    let out_len = (du + 1).checked_mul(dv + 1)?;
    if same_poles_up_to_scale(a, b, work)? {
        let zero = || vec![ExactRat::zero(); out_len];
        return Some(ExactCrossDiff {
            du,
            dv,
            comp: [zero(), zero(), zero()],
        });
    }
    let ru = exact_pascal_ratios(a.du, b.du)?;
    let rv = exact_pascal_ratios(a.dv, b.dv)?;
    let mut comp = [
        vec![ExactRat::zero(); out_len],
        vec![ExactRat::zero(); out_len],
        vec![ExactRat::zero(); out_len],
    ];
    for i in 0..=a.du {
        for m in 0..=b.du {
            let fac_u = ru.get(i * (b.du + 1) + m)?;
            let out_i = i + m;
            for j in 0..=a.dv {
                work.go_on()?;
                let ha = a.c.get(i * (a.dv + 1) + j)?;
                for n in 0..=b.dv {
                    let hb = b.c.get(m * (b.dv + 1) + n)?;
                    let fac = fac_u.mul(rv.get(j * (b.dv + 1) + n)?)?;
                    let out_idx = out_i * (dv + 1) + (j + n);
                    for ((c_vec, av), bv) in comp
                        .iter_mut()
                        .zip(ha.iter().take(3))
                        .zip(hb.iter().take(3))
                    {
                        let term = av.mul(&hb[3])?.sub(&bv.mul(&ha[3])?)?;
                        if !term.is_zero() {
                            let prod = fac.mul(&term)?;
                            let slot = c_vec.get_mut(out_idx)?;
                            *slot = slot.add(&prod)?;
                        }
                    }
                }
            }
        }
    }
    Some(ExactCrossDiff { du, dv, comp })
}

/// Whether `b`'s homogeneous poles are `a`'s times one factor. Then every coefficient of
/// `X_A W_B - X_B W_A` is 0, which a product over every pair of poles need not work out.
fn same_poles_up_to_scale(
    a: &ExactBezCell,
    b: &ExactBezCell,
    work: &ExactWork<'_>,
) -> Option<bool> {
    if a.du != b.du || a.dv != b.dv || a.c.len() != b.c.len() {
        return Some(false);
    }
    let (wa, wb) = (&a.c.first()?[3], &b.c.first()?[3]);
    if wa.is_zero() || wb.is_zero() {
        return Some(false);
    }
    let same_scale = wa == wb;
    for (ha, hb) in a.c.iter().zip(&b.c) {
        work.go_on()?;
        for (x, y) in ha.iter().zip(hb) {
            let same = if same_scale {
                x == y
            } else {
                matches!((x.mul(wb), y.mul(wa)), (Some(p), Some(q)) if p == q)
            };
            if !same {
                return Some(false);
            }
        }
    }
    Some(true)
}

/// Without the original definition, only lossless coefficients are valid
/// inputs to the exact verifier. Error-bounded poles cannot prove identity.
fn exact_cell_poles(cell: &BezCell) -> Option<Vec<[ExactRat; 4]>> {
    if cell.err_xyz != 0.0 || cell.err_w != 0.0 {
        return None;
    }
    cell.c.iter().map(pole_to_exact).collect()
}

/// Exact rational check of `X_A W_B - X_B W_A == 0` for two `BezCell`s over the same `[0, 1]^2`.
pub(super) fn exact_bezier_identical_exact(a: &BezCell, b: &BezCell) -> bool {
    let to_exact = |cell: &BezCell| -> Option<ExactBezCell> {
        let c = exact_cell_poles(cell)?;
        Some(ExactBezCell {
            u0: ExactRat::zero(),
            u1: ExactRat::one(),
            v0: ExactRat::zero(),
            v1: ExactRat::one(),
            du: cell.du,
            dv: cell.dv,
            c,
        })
    };
    let (Some(ea), Some(eb)) = (to_exact(a), to_exact(b)) else {
        return false;
    };
    exact_cross_product_diff(&ea, &eb, &ExactWork::unlimited()).is_some_and(|d| d.all_zero())
}

fn sort_and_dedup_exact(vals: &mut Vec<ExactRat>) -> Option<()> {
    // Binary insertion into a sorted, distinct list (no `sort_by`, which could not stop if
    // `cmp_val` hits the limb cap). The grids hold few distinct breakpoints, but the input repeats
    // each one for every piece that shares it (tens of thousands for a many-span loft), so a plain
    // insertion sort before the dedup was quadratic in that input. Values are canonical, so
    // `Ordering::Equal` is the `==` the old dedup used.
    let mut out: Vec<ExactRat> = Vec::new();
    for v in core::mem::take(vals) {
        let (mut lo, mut hi) = (0, out.len());
        let mut found = false;
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            match out.get(mid)?.cmp_val(&v)? {
                Ordering::Less => lo = mid + 1,
                Ordering::Greater => hi = mid,
                Ordering::Equal => {
                    found = true;
                    break;
                }
            }
        }
        if !found {
            out.insert(lo, v);
        }
    }
    *vals = out;
    Some(())
}

fn build_exact_common_grid(
    lo: &ExactRat,
    hi: &ExactRat,
    pieces_a: &[ExactBezCell],
    pieces_b: &[ExactBezCell],
    is_u: bool,
) -> Option<Vec<ExactRat>> {
    let mut out = vec![lo.clone(), hi.clone()];
    for p in pieces_a.iter().chain(pieces_b.iter()) {
        let (p0, p1) = if is_u { (&p.u0, &p.u1) } else { (&p.v0, &p.v1) };
        if p0.cmp_val(lo)? == Ordering::Greater && p0.cmp_val(hi)? == Ordering::Less {
            out.push(p0.clone());
        }
        if p1.cmp_val(lo)? == Ordering::Greater && p1.cmp_val(hi)? == Ordering::Less {
            out.push(p1.clone());
        }
    }
    sort_and_dedup_exact(&mut out)?;
    Some(out)
}

// Bounded P8 negative witness; unsupported conditions defer to the original map proof.
pub(super) const MAX_RAW_WITNESS_KNOTS: usize = 256;
// The bound when the boolean asks its yes/no question (`BooleanQuestion`). The witness costs a
// scan of the knots per probe, so the bound is generous: a loft through many sections has over a
// thousand knots, and without the witness its exact decomposition costs minutes.
pub(super) const MAX_RAW_WITNESS_KNOTS_BOOLEAN: usize = 16_384;
const MAX_RAW_WITNESS_DEGREE: usize = 8;

/// Positive-weight raw tensor de Boor evaluation using one-ULP outward IEEE
/// operations. Not finding a single strict span (including at a knot or near
/// overflow) means the probe is unavailable, not equal.
fn raw_interval_curve(
    knots: &[f64],
    degree: usize,
    count: usize,
    t: Ivl,
    mut pole: impl FnMut(usize) -> Option<[Ivl; 4]>,
) -> Option<[Ivl; 4]> {
    if !t.is_finite() || degree > MAX_RAW_WITNESS_DEGREE {
        return None;
    }
    let span = (degree..count).find(|&i| {
        knots.get(i).is_some_and(|&k| k < t.lo) && knots.get(i + 1).is_some_and(|&k| t.hi < k)
    })?;
    let first = span.checked_sub(degree)?;
    let mut d = [[Ivl::from(0.0); 4]; MAX_RAW_WITNESS_DEGREE + 1];
    for (j, slot) in d.iter_mut().take(degree + 1).enumerate() {
        *slot = pole(first + j)?;
    }
    for r in 1..=degree {
        for j in (r..=degree).rev() {
            let i = first + j;
            let left = Ivl::from(*knots.get(i)?);
            let right = Ivl::from(*knots.get(i + degree + 1 - r)?);
            let den = right.sub_ulp(left);
            if !den.is_positive() {
                return None;
            }
            let alpha = t.sub_ulp(left).div_ulp(den);
            if !alpha.is_finite() {
                return None;
            }
            // On this strict span and a nondecreasing knot vector the exact
            // de Boor fraction lies in [0,1], independently of rounding.
            let alpha = Ivl::new(alpha.lo.max(0.0), alpha.hi.min(1.0));
            let beta = Ivl::from(1.0).sub_ulp(alpha);
            let before = *d.get(j - 1)?;
            let slot = d.get_mut(j)?;
            for (value, prev) in slot.iter_mut().zip(before) {
                *value = value.mul_ulp(alpha).add_ulp(prev.mul_ulp(beta));
            }
        }
    }
    let result = *d.get(degree)?;
    result.iter().all(|x| x.is_finite()).then_some(result)
}

fn eval_raw_interval_point(net: &RawBSplineNet, u: Ivl, v: Ivl) -> Option<[Ivl; 3]> {
    let h = raw_interval_curve(&net.u_knots, net.u_degree, net.u_count, u, |i| {
        let row = i.checked_mul(net.v_count)?;
        raw_interval_curve(&net.v_knots, net.v_degree, net.v_count, v, |j| {
            let idx = row.checked_add(j)?;
            match &net.poles {
                RawPoles::Homogeneous(h) => {
                    let h = *h.get(idx)?;
                    (h.iter().all(|x| x.is_finite()) && h[3] > 0.0).then_some(h.map(Ivl::from))
                }
                RawPoles::Cartesian { .. } => None, // P8 has untouched homogeneous nets.
            }
        })
    })?;
    if !h[3].is_positive() {
        return None;
    }
    let xyz = [h[0], h[1], h[2]].map(|x| x.div_ulp(h[3]));
    xyz.iter().all(|x| x.is_finite()).then_some(xyz)
}

/// At an exactly clamped natural corner the one-sided tensor basis tends to the
/// corresponding corner control point. Enclose those four limits once for all eight
/// full-domain dihedral maps. The span immediately inside each end must be nonempty.
pub(super) fn clamped_corner_intervals(
    net: &RawBSplineNet,
    domain: [f64; 4],
) -> Option<[[Ivl; 3]; 4]> {
    if net.clip_domain.is_some() {
        return None;
    }
    let clamped = |k: &[f64], degree: usize, count: usize| -> Option<(f64, f64)> {
        let (&lo, &hi) = k.get(degree).zip(k.get(count))?;
        (lo.is_finite()
            && hi.is_finite()
            && lo < hi
            && k.get(..=degree)?.iter().all(|&value| value == lo)
            && k.get(count..)?.iter().all(|&value| value == hi)
            && lo < *k.get(degree.checked_add(1)?)?
            && *k.get(count.checked_sub(1)?)? < hi)
            .then_some((lo, hi))
    };
    let (u0, u1) = clamped(&net.u_knots, net.u_degree, net.u_count)?;
    let (v0, v1) = clamped(&net.v_knots, net.v_degree, net.v_count)?;
    if [u0, u1, v0, v1] != domain {
        return None;
    }
    let RawPoles::Homogeneous(poles) = &net.poles else {
        return None;
    };
    let last_u = net.u_count.checked_sub(1)?.checked_mul(net.v_count)?;
    let last_v = net.v_count.checked_sub(1)?;
    let mut corners = [[Ivl::from(0.0); 3]; 4];
    for (slot, i) in corners
        .iter_mut()
        .zip([0, last_v, last_u, last_u.checked_add(last_v)?])
    {
        let [x, y, z, w] = *poles.get(i)?;
        if !w.is_finite() || w <= 0.0 || ![x, y, z].iter().all(|v| v.is_finite()) {
            return None;
        }
        *slot = [x, y, z].map(|v| {
            let v = Ivl::from(v);
            if w == 1.0 {
                v
            } else {
                v.div_ulp(Ivl::from(w))
            }
        });
        if !slot.iter().all(|value| value.is_finite()) {
            return None;
        }
    }
    Some(corners)
}

/// If two one-sided corner limits differ under the map, the surfaces cannot
/// agree on the adjacent open cells. Agreement or overlapping enclosures
/// proves nothing; a mismatch also does not rule out partial coincidence.
pub(super) fn dihedral_corner_mismatch(
    a: &[[Ivl; 3]; 4],
    b: &[[Ivl; 3]; 4],
    swap: bool,
    flip_u: bool,
    flip_v: bool,
) -> bool {
    a.iter().enumerate().any(|(i, source)| {
        let u = (i >= 2) ^ flip_u;
        let v = (i & 1 != 0) ^ flip_v;
        let (u, v) = if swap { (v, u) } else { (u, v) };
        b.get(2 * usize::from(u) + usize::from(v))
            .is_some_and(|target| {
                source
                    .iter()
                    .zip(target)
                    .any(|(x, y)| x.hi < y.lo || y.hi < x.lo)
            })
    })
}

/// A few exact dyadic fractions specify corresponding arguments on both ends
/// of a direct whole-domain dihedral map, without evaluating a rounded affine
/// inverse. Every elementary operation encloses its real result by one ULP;
/// we reject only if one Cartesian coordinate interval is strictly disjoint.
/// Unknowns, agreement, and non-dihedral maps keep the existing verifier.
pub(super) fn raw_dihedral_fp_mismatch(
    a: &RawBSplineNet,
    b: &RawBSplineNet,
    swap: bool,
    flip_u: bool,
    flip_v: bool,
    max_knots: usize,
) -> bool {
    if [a, b].into_iter().any(|r| {
        r.clip_domain.is_some()
            || r.u_degree.max(r.v_degree) > MAX_RAW_WITNESS_DEGREE
            || r.u_knots.len().saturating_add(r.v_knots.len()) > max_knots
    }) {
        return false;
    }
    let lerp = |k: &[f64], degree: usize, count: usize, f| {
        let Some((&lo, &hi)) = k.get(degree).zip(k.get(count)) else {
            return Ivl::whole();
        };
        Ivl::from(lo).add_ulp(Ivl::from(hi).sub_ulp(Ivl::from(lo)).mul_ulp(Ivl::from(f)))
    };
    let at = |r: &RawBSplineNet, u, v| {
        eval_raw_interval_point(
            r,
            lerp(&r.u_knots, r.u_degree, r.u_count, u),
            lerp(&r.v_knots, r.v_degree, r.v_count, v),
        )
    };
    for (u, v) in [(0.5, 0.5), (0.25, 0.75), (0.75, 0.25), (0.125, 0.375)] {
        let ub = if flip_u { 1.0 - u } else { u };
        let vb = if flip_v { 1.0 - v } else { v };
        let target = if swap { at(b, vb, ub) } else { at(b, ub, vb) };
        if let (Some(x), Some(y)) = (at(a, u, v), target) {
            if x.iter().zip(y).any(|(x, y)| x.hi < y.lo || y.hi < x.lo) {
                return true;
            }
        }
    }
    false
}

/// Exact nonvanishing Cox basis values at a point strictly within its knot span.
/// The first value is for control index `span - degree`. All divided knot
/// differences include the strict positive containing span.
fn raw_basis_at(
    knots: &[ExactRat],
    degree: usize,
    count: usize,
    t: &ExactRat,
) -> Option<(usize, Vec<ExactRat>)> {
    let mut span = None;
    for k in degree..count {
        if t.cmp_val(knots.get(k)?)? == Ordering::Greater
            && t.cmp_val(knots.get(k + 1)?)? == Ordering::Less
        {
            span = Some(k);
            break;
        }
    }
    let span = span?;
    let mut basis = vec![ExactRat::zero(); degree.checked_add(1)?];
    *basis.first_mut()? = ExactRat::one();
    for d in 1..=degree {
        let mut saved = ExactRat::zero();
        for r in 0..d {
            let left = t.sub(knots.get((span + r + 1).checked_sub(d)?)?)?;
            let right = knots.get(span + r + 1)?.sub(t)?;
            let slot = basis.get_mut(r)?;
            let share = slot.div(&left.add(&right)?)?;
            *slot = saved.add(&right.mul(&share)?)?;
            saved = left.mul(&share)?;
        }
        *basis.get_mut(d)? = saved;
    }
    Some((span.checked_sub(degree)?, basis))
}

fn eval_raw_homogeneous(
    net: &RawBSplineNet,
    ku: &[ExactRat],
    kv: &[ExactRat],
    u: &ExactRat,
    v: &ExactRat,
) -> Option<[ExactRat; 4]> {
    let (iu, nu) = raw_basis_at(ku, net.u_degree, net.u_count, u)?;
    let (iv, nv) = raw_basis_at(kv, net.v_degree, net.v_count, v)?;
    let mut out = core::array::from_fn(|_| ExactRat::zero());
    for (i, bu) in nu.iter().enumerate() {
        let row = iu.checked_add(i)?.checked_mul(net.v_count)?;
        for (j, bv) in nv.iter().enumerate() {
            let h = net.poles.exact_at(row.checked_add(iv)?.checked_add(j)?)?;
            let weight = bu.mul(bv)?;
            for (sum, coord) in out.iter_mut().zip(&h) {
                *sum = sum.add(&coord.mul(&weight)?)?;
            }
        }
    }
    Some(out)
}

/// A constructive disagreement at one point inside this candidate's exact
/// overlap disproves *full* identity for this map. Never use it to discard a
/// partial SSI certificate, or to establish coincidence on equality.
pub(super) fn raw_map_has_point_mismatch(
    a: &RawBSplineNet,
    b: &RawBSplineNet,
    map: &ExactAffineMap,
    da: &[ExactRat; 4],
    db: &[ExactRat; 4],
    max_knots: usize,
) -> Option<bool> {
    if a.clip_domain.is_some()
        || b.clip_domain.is_some()
        || [a, b].into_iter().any(|r| {
            r.u_degree.max(r.v_degree) > MAX_RAW_WITNESS_DEGREE
                || r.u_knots.len().saturating_add(r.v_knots.len()) > max_knots
        })
    {
        return None;
    }
    let pa = map.pullback_rect(db)?;
    let overlap_axis = |a0: usize, a1: usize| -> Option<(&ExactRat, &ExactRat)> {
        let (da0, da1, pa0, pa1) = (da.get(a0)?, da.get(a1)?, pa.get(a0)?, pa.get(a1)?);
        let lo = if da0.cmp_val(pa0)? == Ordering::Less {
            pa0
        } else {
            da0
        };
        let hi = if da1.cmp_val(pa1)? == Ordering::Greater {
            pa1
        } else {
            da1
        };
        (lo.cmp_val(hi)? == Ordering::Less).then_some((lo, hi))
    };
    let (u0, u1) = overlap_axis(0, 1)?;
    let (v0, v1) = overlap_axis(2, 3)?;
    let du = u1.sub(u0)?;
    let dv = v1.sub(v0)?;
    let (au, av) = (
        f64_slice_to_exact(&a.u_knots)?,
        f64_slice_to_exact(&a.v_knots)?,
    );
    let (bu, bv) = (
        f64_slice_to_exact(&b.u_knots)?,
        f64_slice_to_exact(&b.v_knots)?,
    );
    let mut compared = false;
    // The last probe, used only past the original knot bound (the boolean's question), is off
    // every dyadic fraction: evenly spaced knots (a loft through many sections) can put each of
    // the others on a knot, where the witness is unavailable.
    let probe_count = if max_knots > MAX_RAW_WITNESS_KNOTS {
        5
    } else {
        4
    };
    let probes = [
        (0.5, 0.5),
        (0.25, 0.75),
        (0.75, 0.25),
        (0.125, 0.375),
        (0.381_966_011_250_105_1, 0.618_033_988_749_894_9),
    ];
    for (i, (fu, fv)) in probes.into_iter().take(probe_count).enumerate() {
        // Keep the existing work limit unless all three regular probes were
        // unavailable (for example, every u landed on an interior knot).
        if i >= 3 && compared {
            break;
        }
        let u = u0.add(&du.mul(&ExactRat::from_f64(fu)?)?)?;
        let v = v0.add(&dv.mul(&ExactRat::from_f64(fv)?)?)?;
        let (s, t) = map.apply_pair(&u, &v)?;
        let (Some(pa), Some(pb)) = (
            eval_raw_homogeneous(a, &au, &av, &u, &v),
            eval_raw_homogeneous(b, &bu, &bv, &s, &t),
        ) else {
            continue;
        };
        if !exact_rat_hom_eq(&pa, &pb)? {
            return Some(true);
        }
        compared = true;
    }
    compared.then_some(false)
}

fn find_exact_piece_covering<'a>(
    pieces: &'a [ExactBezCell],
    u0: &ExactRat,
    u1: &ExactRat,
    v0: &ExactRat,
    v1: &ExactRat,
) -> Option<&'a ExactBezCell> {
    for p in pieces {
        if p.u0.cmp_val(u0)? != Ordering::Greater
            && p.u1.cmp_val(u1)? != Ordering::Less
            && p.v0.cmp_val(v0)? != Ordering::Greater
            && p.v1.cmp_val(v1)? != Ordering::Less
        {
            return Some(p);
        }
    }
    None
}

fn is_c0_continuous_exact(
    knots: &[ExactRat],
    deg: usize,
    lo: &ExactRat,
    hi: &ExactRat,
) -> Option<bool> {
    let mut i = 0;
    while i < knots.len() {
        let k = knots.get(i)?;
        let mut j = i + 1;
        while j < knots.len() && knots.get(j) == Some(k) {
            j += 1;
        }
        let mult = j - i;
        if k.cmp_val(lo)? == Ordering::Greater && k.cmp_val(hi)? == Ordering::Less && mult > deg {
            return Some(false);
        }
        i = j;
    }
    Some(true)
}

fn knot_multiplicity_exact(knots: &[ExactRat], val: &ExactRat) -> usize {
    knots.iter().filter(|&k| k == val).count()
}

#[allow(clippy::too_many_arguments)]
fn cell_peel_orders_exact(
    a: &ExactNet,
    b: &ExactNet,
    map: &ExactAffineMap,
    u_grid: &[ExactRat],
    v_grid: &[ExactRat],
    verdicts: &[Vec<CellVerdict>],
    i: usize,
    j: usize,
) -> Option<[usize; 4]> {
    let is_id = |ii: usize, jj: usize| {
        verdicts
            .get(ii)
            .and_then(|r| r.get(jj))
            .is_some_and(|&v| v == CellVerdict::Identical)
    };
    let cont_u = |u_val: &ExactRat| -> Option<usize> {
        let ma = knot_multiplicity_exact(&a.u_knots, u_val);
        let b_val = map.apply_u(u_val)?;
        let (b_deg, b_knots) = if map.swap_uv {
            (b.v_degree, &b.v_knots)
        } else {
            (b.u_degree, &b.u_knots)
        };
        let mb = knot_multiplicity_exact(b_knots, &b_val);
        if ma > a.u_degree || mb > b_deg {
            return Some(0);
        }
        Some((a.u_degree - ma).min(b_deg - mb) + 1)
    };
    let cont_v = |v_val: &ExactRat| -> Option<usize> {
        let ma = knot_multiplicity_exact(&a.v_knots, v_val);
        let b_val = map.apply_v(v_val)?;
        let (b_deg, b_knots) = if map.swap_uv {
            (b.u_degree, &b.u_knots)
        } else {
            (b.v_degree, &b.v_knots)
        };
        let mb = knot_multiplicity_exact(b_knots, &b_val);
        if ma > a.v_degree || mb > b_deg {
            return Some(0);
        }
        Some((a.v_degree - ma).min(b_deg - mb) + 1)
    };
    let m_left = if i > 0 && is_id(i - 1, j) {
        cont_u(u_grid.get(i)?)?
    } else {
        0
    };
    let m_right = if i + 1 < verdicts.len() && is_id(i + 1, j) {
        cont_u(u_grid.get(i + 1)?)?
    } else {
        0
    };
    let nv = verdicts.first().map_or(0, Vec::len);
    let m_bot = if j > 0 && is_id(i, j - 1) {
        cont_v(v_grid.get(j)?)?
    } else {
        0
    };
    let m_top = if j + 1 < nv && is_id(i, j + 1) {
        cont_v(v_grid.get(j + 1)?)?
    } else {
        0
    };
    Some([m_left, m_right, m_bot, m_top])
}

/// Checks exact collinearity `D(s, t) x dir == 0` over every Bernstein coefficient in `ExactRat`.
fn diff_collinear_exact(diff: &ExactCrossDiff, dir: &[ExactRat; 3]) -> Option<bool> {
    let len = diff.comp[0].len();
    for idx in 0..len {
        let dx = diff.comp[0].get(idx)?;
        let dy = diff.comp[1].get(idx)?;
        let dz = diff.comp[2].get(idx)?;
        if dx.mul(&dir[1])? != dy.mul(&dir[0])?
            || dx.mul(&dir[2])? != dz.mul(&dir[0])?
            || dy.mul(&dir[2])? != dz.mul(&dir[1])?
        {
            return Some(false);
        }
    }
    Some(true)
}

/// Exact peel separation on a cell whose `D` is ALREADY proved collinear with `dir` (`dir[dom_k] != 0`):
/// every coefficient in the exact continuity peel strip MUST be literally `0`, and every remaining
/// coefficient MUST share the exact same strict nonzero sign.
fn cell_peel_apart_exact(diff: &ExactCrossDiff, dom_k: usize, peel_orders: [usize; 4]) -> bool {
    let [m_left, m_right, m_bot, m_top] = peel_orders;
    let Some(g) = diff.comp.get(dom_k) else {
        return false;
    };
    let mut sign: i8 = 0;
    let mut saw_strict = false;
    for i in 0..=diff.du {
        for j in 0..=diff.dv {
            let Some(val) = g.get(i * (diff.dv + 1) + j) else {
                return false;
            };
            let on_peel_strip = (i < m_left)
                || (diff.du.saturating_sub(i) < m_right)
                || (j < m_bot)
                || (diff.dv.saturating_sub(j) < m_top);
            if on_peel_strip {
                if !val.is_zero() {
                    return false;
                }
            } else {
                let s = val.signum();
                if s == 0 || (sign != 0 && s != sign) {
                    return false;
                }
                sign = s;
                saw_strict = true;
            }
        }
    }
    saw_strict
}

/// Tuple adapters for the derivative hull's shared outward arithmetic.
fn ivl_add((a0, a1): (f64, f64), (b0, b1): (f64, f64)) -> (f64, f64) {
    let sum = Ivl::new(a0, a1).add_ulp(Ivl::new(b0, b1));
    (sum.lo, sum.hi)
}

fn ivl_sub((a0, a1): (f64, f64), (b0, b1): (f64, f64)) -> (f64, f64) {
    let diff = Ivl::new(a0, a1).sub_ulp(Ivl::new(b0, b1));
    (diff.lo, diff.hi)
}

fn ivl_mul((a0, a1): (f64, f64), (b0, b1): (f64, f64)) -> (f64, f64) {
    let prod = Ivl::new(a0, a1).mul_ulp(Ivl::new(b0, b1));
    (prod.lo, prod.hi)
}

/// Outward `f64` interval enclosing an `ExactRat` (guaranteed `lo <= exact <= hi`).
fn exact_to_ivl(r: &ExactRat) -> Option<(f64, f64)> {
    if r.is_zero() {
        return Some((0.0, 0.0));
    }
    let f = r.to_f64_approx();
    if !f.is_finite() {
        return None;
    }
    let pad = 8.0 * f64::EPSILON * f.abs() + f64::MIN_POSITIVE;
    Some((next_down(f - pad), next_up(f + pad)))
}

/// Outward 3D interval vectors enclosing every positive conical-hull generator of `dS/ds`
/// (`dir == 0`) or `dS/dt` (`dir == 1`) directly from an exact `ExactBezCell` (zero
/// floating-point Boehm decomposition error, invariant under arbitrary positive weight gauges
/// such as `2^+-600`).
fn outward_derivative_hull_exact(
    cell: &ExactBezCell,
    dir: usize,
    work: &ExactWork<'_>,
) -> Option<Vec<[(f64, f64); 3]>> {
    let first = cell.c.first()?;
    let w0 = &first[3];
    if w0.signum() <= 0 {
        return None;
    }
    let exact_const_w = cell.c.iter().all(|h| &h[3] == w0);
    let mut out = Vec::new();
    if exact_const_w {
        if dir == 0 {
            for i in 0..cell.du {
                for j in 0..=cell.dv {
                    work.go_on()?;
                    let a = cell.c.get(i * (cell.dv + 1) + j)?;
                    let b = cell.c.get((i + 1) * (cell.dv + 1) + j)?;
                    out.push([
                        exact_to_ivl(&b[0].sub(&a[0])?.div(w0)?)?,
                        exact_to_ivl(&b[1].sub(&a[1])?.div(w0)?)?,
                        exact_to_ivl(&b[2].sub(&a[2])?.div(w0)?)?,
                    ]);
                }
            }
        } else {
            for i in 0..=cell.du {
                for j in 0..cell.dv {
                    work.go_on()?;
                    let a = cell.c.get(i * (cell.dv + 1) + j)?;
                    let b = cell.c.get(i * (cell.dv + 1) + j + 1)?;
                    out.push([
                        exact_to_ivl(&b[0].sub(&a[0])?.div(w0)?)?,
                        exact_to_ivl(&b[1].sub(&a[1])?.div(w0)?)?,
                        exact_to_ivl(&b[2].sub(&a[2])?.div(w0)?)?,
                    ]);
                }
            }
        }
        return Some(out);
    }

    // Rational numerator `W * dH' - dW * H'` with exact weight normalization by `w0` and exact
    // origin shift `H' = H_norm - O * W_norm`, converted to outward intervals.
    let origin = [first[0].div(w0)?, first[1].div(w0)?, first[2].div(w0)?];
    let mut shifted: Vec<[(f64, f64); 4]> = try_vec(cell.c.len())?;
    for h in &cell.c {
        work.go_on()?;
        if h[3].signum() <= 0 {
            return None;
        }
        let wn = h[3].div(w0)?;
        let sx = h[0].div(w0)?.sub(&origin[0].mul(&wn)?)?;
        let sy = h[1].div(w0)?.sub(&origin[1].mul(&wn)?)?;
        let sz = h[2].div(w0)?.sub(&origin[2].mul(&wn)?)?;
        shifted.push([
            exact_to_ivl(&sx)?,
            exact_to_ivl(&sy)?,
            exact_to_ivl(&sz)?,
            exact_to_ivl(&wn)?,
        ]);
    }
    rational_derivative_hull(cell, dir, &shifted)
}

/// The numerator `W dH' - dW H'` of a rational cell's derivative from its shifted poles.
fn rational_derivative_hull(
    cell: &ExactBezCell,
    dir: usize,
    shifted: &[[(f64, f64); 4]],
) -> Option<Vec<[(f64, f64); 3]>> {
    let (n_du, n_dv) = if dir == 0 {
        (cell.du.checked_sub(1)?, cell.dv)
    } else {
        (cell.du, cell.dv.checked_sub(1)?)
    };
    let mut dh: Vec<[(f64, f64); 4]> =
        try_vec(n_du.checked_add(1)?.checked_mul(n_dv.checked_add(1)?)?)?;
    for i in 0..=n_du {
        for j in 0..=n_dv {
            let a = shifted.get(i * (cell.dv + 1) + j)?;
            let b = if dir == 0 {
                shifted.get((i + 1) * (cell.dv + 1) + j)?
            } else {
                shifted.get(i * (cell.dv + 1) + j + 1)?
            };
            dh.push([
                ivl_sub(b[0], a[0]),
                ivl_sub(b[1], a[1]),
                ivl_sub(b[2], a[2]),
                ivl_sub(b[3], a[3]),
            ]);
        }
    }
    let ru = super::bern_product_ratios(cell.du, n_du)?;
    let rv = super::bern_product_ratios(cell.dv, n_dv)?;
    let out_du = cell.du + n_du;
    let out_dv = cell.dv + n_dv;
    let mut acc = vec![[(0.0_f64, 0.0_f64); 3]; (out_du + 1).checked_mul(out_dv + 1)?];
    for i in 0..=cell.du {
        for m in 0..=n_du {
            let fu = ru.get(i * (n_du + 1) + m)?.bound;
            for j in 0..=cell.dv {
                let h = shifted.get(i * (cell.dv + 1) + j)?;
                for n in 0..=n_dv {
                    let d = dh.get(m * (n_dv + 1) + n)?;
                    let fv = rv.get(j * (n_dv + 1) + n)?.bound;
                    let fac = fu.mul_ulp(fv);
                    let fac = (fac.lo, fac.hi);
                    let idx = (i + m) * (out_dv + 1) + (j + n);
                    let slot = acc.get_mut(idx)?;
                    for ((s, &dv), &hv) in
                        slot.iter_mut().zip(d.iter().take(3)).zip(h.iter().take(3))
                    {
                        let term = ivl_sub(ivl_mul(h[3], dv), ivl_mul(d[3], hv));
                        *s = ivl_add(*s, ivl_mul(fac, term));
                    }
                }
            }
        }
    }
    Some(acc)
}

/// [`outward_derivative_hull_exact`] from each pole rounded outward first, so without its exact
/// differences: wider intervals, of the same directions times a positive factor.
fn outward_derivative_hull_rounded(
    cell: &ExactBezCell,
    dir: usize,
    work: &ExactWork<'_>,
) -> Option<Vec<[(f64, f64); 3]>> {
    let w0 = &cell.c.first()?[3];
    let const_w = cell.c.iter().all(|h| &h[3] == w0);
    let mut poles: Vec<[(f64, f64); 4]> = try_vec(cell.c.len())?;
    for [x, y, z, w] in &cell.c {
        work.go_on()?;
        if w.signum() <= 0 {
            return None;
        }
        poles.push([
            exact_to_ivl(x)?,
            exact_to_ivl(y)?,
            exact_to_ivl(z)?,
            exact_to_ivl(w)?,
        ]);
    }
    if !const_w {
        // Any one point does as the origin: the first pole, rounded.
        let [x0, y0, z0, w0] = *poles.first()?;
        let origin = [x0, y0, z0].map(|c| c.0 / w0.0);
        if !origin.iter().all(|o| o.is_finite()) {
            return None;
        }
        for h in &mut poles {
            let w = h[3];
            for (c, o) in h.iter_mut().zip(origin) {
                *c = ivl_sub(*c, ivl_mul((o, o), w));
            }
        }
        return rational_derivative_hull(cell, dir, &poles);
    }
    let (step, rows, columns) = if dir == 0 {
        (cell.dv + 1, cell.du, cell.dv + 1)
    } else {
        (1, cell.du + 1, cell.dv)
    };
    let mut out = try_vec(cell.c.len())?;
    for i in 0..rows {
        for j in 0..columns {
            let k = i * (cell.dv + 1) + j;
            let (a, b) = (poles.get(k)?, poles.get(k + step)?);
            out.push([
                ivl_sub(b[0], a[0]),
                ivl_sub(b[1], a[1]),
                ivl_sub(b[2], a[2]),
            ]);
        }
    }
    Some(out)
}

/// The derivative directions of every piece of two nets, along u and along v.
type DirectionHulls = [Vec<[(f64, f64); 3]>; 2];

/// [`DirectionHulls`] of `pieces`, kept for each direction they are projected along.
struct PieceDirections<'a> {
    pieces: [&'a [ExactBezCell]; 2],
    /// From rounded poles ([`outward_derivative_hull_rounded`]).
    rounded: Option<DirectionHulls>,
    /// From exact differences, made when the rounded ones leave a projection open.
    exact: core::cell::OnceCell<Option<DirectionHulls>>,
}

impl<'a> PieceDirections<'a> {
    fn new(a: &'a [ExactBezCell], b: &'a [ExactBezCell], work: &ExactWork<'_>) -> Self {
        let pieces = [a, b];
        Self {
            pieces,
            rounded: Self::hulls(pieces, |c, dir| {
                outward_derivative_hull_rounded(c, dir, work)
            }),
            exact: core::cell::OnceCell::new(),
        }
    }

    fn hulls(
        pieces: [&[ExactBezCell]; 2],
        hull: impl Fn(&ExactBezCell, usize) -> Option<Vec<[(f64, f64); 3]>>,
    ) -> Option<DirectionHulls> {
        let (mut along_u, mut along_v) = (Vec::new(), Vec::new());
        for piece in pieces.into_iter().flatten() {
            along_u.append(&mut hull(piece, 0)?);
            along_v.append(&mut hull(piece, 1)?);
        }
        Some([along_u, along_v])
    }

    fn exact(&self, work: &ExactWork<'_>) -> Option<&DirectionHulls> {
        self.exact
            .get_or_init(|| {
                Self::hulls(self.pieces, |c, dir| {
                    outward_derivative_hull_exact(c, dir, work)
                })
            })
            .as_ref()
    }
}

/// Whether one `u` of `u_vecs` turns to one `v` of `v_vecs` strictly one way and another pair
/// strictly the other, so no proof that all turn one way can exist. One pass; it may miss it.
fn turns_both_ways(u_vecs: &[DirectionBox], v_vecs: &[DirectionBox], work: &ExactWork<'_>) -> bool {
    let (mut left, mut right) = (false, false);
    for (u, v) in u_vecs.iter().zip(v_vecs) {
        work.count_direction_tests(1);
        let (lo, hi) = direction_cross(u, v);
        left |= lo > 0.0;
        right |= hi < 0.0;
        if left && right {
            return true;
        }
    }
    false
}

/// Checks rigorous outward global univalence of exact projection
/// `pi(v) = (dir[k] * v[a] - dir[a] * v[k], dir[k] * v[b] - dir[b] * v[k])`
/// across all exact pieces of `A` and remapped `B`: from their poles rounded outward where that
/// settles it, else from exact differences.
fn pieces_univalent_exact_proj(
    directions: &PieceDirections<'_>,
    dir: &[ExactRat; 3],
    dom_k: usize,
    work: &ExactWork<'_>,
) -> bool {
    let (dir_k, dir_a, dir_b) = match dom_k {
        0 => (&dir[0], &dir[1], &dir[2]),
        1 => (&dir[1], &dir[0], &dir[2]),
        _ => (&dir[2], &dir[0], &dir[1]),
    };
    let (Some(dk), Some(da), Some(db)) = (
        exact_to_ivl(dir_k),
        exact_to_ivl(dir_a),
        exact_to_ivl(dir_b),
    ) else {
        return false;
    };
    let proj = |v: [(f64, f64); 3]| -> DirectionBox {
        let (vk, va, vb) = match dom_k {
            0 => (v[0], v[1], v[2]),
            1 => (v[1], v[0], v[2]),
            _ => (v[2], v[0], v[1]),
        };
        [
            ivl_sub(ivl_mul(dk, va), ivl_mul(da, vk)),
            ivl_sub(ivl_mul(dk, vb), ivl_mul(db, vk)),
        ]
    };
    let project = |[along_u, along_v]: &DirectionHulls| -> [Vec<DirectionBox>; 2] {
        [along_u, along_v].map(|hull| hull.iter().map(|v| proj(*v)).collect())
    };
    if let Some(rounded) = &directions.rounded {
        let [u_vecs, v_vecs] = project(rounded);
        if turns_both_ways(&u_vecs, &v_vecs, work) {
            return false;
        }
        if all_pairs_turn_one_way(&u_vecs, &v_vecs, work) {
            return true;
        }
    }
    let Some(exact) = directions.exact(work) else {
        return false;
    };
    let [u_vecs, v_vecs] = project(exact);
    all_pairs_turn_one_way(&u_vecs, &v_vecs, work)
}

/// A direction of the plane, each coordinate an outward interval.
type DirectionBox = [(f64, f64); 2];

/// The interval enclosing `a x b`.
fn direction_cross(a: &DirectionBox, b: &DirectionBox) -> (f64, f64) {
    ivl_sub(ivl_mul(a[0], b[1]), ivl_mul(a[1], b[0]))
}

/// Whether `u x v` has one strict sign over every `u` of `u_vecs` and every `v` of `v_vecs`,
/// proved without testing every pair (#38058: two nets of 5,254 bicubic pieces together have
/// 63,048 directions either way, 4.0e9 pairs).
///
/// `u x v` is linear in each argument, so where it is positive for the two extreme rays of a
/// cone narrower than a half turn it is positive for every direction in the cone, a sum of
/// them with coefficients not negative and not all 0. So the four pairs of the two cones'
/// extreme rays ([`extreme_boxes`]) decide every pair. Each is tested as the box it is a corner
/// of, so a set all of whose pairs pass that interval test passes here: directions that do not
/// lie in such a cone have, for every `v`, a pair that is not of the one sign.
fn all_pairs_turn_one_way(
    u_vecs: &[DirectionBox],
    v_vecs: &[DirectionBox],
    work: &ExactWork<'_>,
) -> bool {
    let (Some(u_ends), Some(v_ends)) = (extreme_boxes(u_vecs, work), extreme_boxes(v_vecs, work))
    else {
        return false;
    };
    let mut sign: i8 = 0;
    for u in &u_ends {
        for v in &v_ends {
            work.count_direction_tests(1);
            let det = direction_cross(u, v);
            if !(det.0.is_finite() && det.1.is_finite()) {
                return false;
            }
            let turn = if det.0 > 0.0 {
                1
            } else if det.1 < 0.0 {
                -1
            } else {
                return false;
            };
            if sign != 0 && sign != turn {
                return false;
            }
            sign = turn;
        }
    }
    sign != 0
}

/// An extreme ray of a cone of directions, and the box it is a corner of.
#[derive(Clone, Copy)]
struct ExtremeRay {
    ray: [f64; 2],
    of: DirectionBox,
}

/// The boxes that hold the two extreme rays (clockwise, counterclockwise) of the cone spanned by
/// every corner of `boxes`, so by every direction in them. `None` where that cone is not
/// narrower than a half turn (a box about 0 included), a coordinate is not finite, or there are
/// no boxes. One pass; a corner is placed by the exact sign of its cross products
/// ([`exact_turn`]), so no rounding leaves a direction outside the cone.
fn extreme_boxes(boxes: &[DirectionBox], work: &ExactWork<'_>) -> Option<[DirectionBox; 2]> {
    let point = |r: [f64; 2]| [(r[0], r[0]), (r[1], r[1])];
    let mut ends: Option<[ExtremeRay; 2]> = None;
    for b in boxes {
        let [(x0, x1), (y0, y1)] = *b;
        if ![x0, x1, y0, y1].iter().all(|c| c.is_finite()) {
            return None;
        }
        if let Some([cw, ccw]) = &ends {
            // strictly between the rays, the whole box: nothing to widen
            work.count_direction_tests(1);
            if direction_cross(&point(cw.ray), b).0 > 0.0 {
                work.count_direction_tests(1);
                if direction_cross(b, &point(ccw.ray)).0 > 0.0 {
                    continue;
                }
            }
        }
        for ray in [[x0, y0], [x1, y0], [x0, y1], [x1, y1]] {
            ends = Some(widened_cone(ends, ExtremeRay { ray, of: *b }, work)?);
        }
    }
    ends.map(|[cw, ccw]| [cw.of, ccw.of])
}

/// The cone between the rays `ends` (clockwise, counterclockwise; less than a half turn apart)
/// widened to hold `w`: `None` where it would reach a half turn, or `w` is 0.
fn widened_cone(
    ends: Option<[ExtremeRay; 2]>,
    w: ExtremeRay,
    work: &ExactWork<'_>,
) -> Option<[ExtremeRay; 2]> {
    if w.ray == [0.0, 0.0] {
        return None;
    }
    let Some([cw, ccw]) = ends else {
        return Some([w, w]);
    };
    if w.ray == cw.ray || w.ray == ccw.ray {
        return Some([cw, ccw]);
    }
    work.count_direction_tests(2);
    match (exact_turn(cw.ray, w.ray)?, exact_turn(w.ray, ccw.ray)?) {
        // along both rays, which are then one: the same way, not the opposite
        (Ordering::Equal, Ordering::Equal) => {
            let same = |i: usize| -> Option<bool> {
                let (a, b) = (*cw.ray.get(i)?, *w.ray.get(i)?);
                Some((a > 0.0 && b > 0.0) || (a < 0.0 && b < 0.0))
            };
            (same(0)? || same(1)?).then_some([cw, ccw])
        }
        // past the counterclockwise ray, less than a half turn from the clockwise one
        (Ordering::Greater, Ordering::Less) => Some([cw, w]),
        // past the clockwise ray, less than a half turn from the counterclockwise one
        (Ordering::Less, Ordering::Greater) => Some([w, ccw]),
        // opposite a ray or the cone: a half turn or more
        (Ordering::Less, _) | (_, Ordering::Less) => None,
        // between them, or on one
        _ => Some([cw, ccw]),
    }
}

/// The exact sign of `a x b`: `Greater` where `b` lies counterclockwise of `a`. Exact
/// products only where the rounded interval holds 0; `None` for a coordinate not finite.
fn exact_turn(a: [f64; 2], b: [f64; 2]) -> Option<Ordering> {
    let point = |r: [f64; 2]| [(r[0], r[0]), (r[1], r[1])];
    let (lo, hi) = direction_cross(&point(a), &point(b));
    if lo > 0.0 {
        return Some(Ordering::Greater);
    }
    if hi < 0.0 {
        return Some(Ordering::Less);
    }
    cad_geom::exact::diff_products_sign(a[0], b[1], a[1], b[0]).map(|sign| sign.cmp(&0))
}

fn union_univalent_default_normal(
    a_ex: &ExactNet,
    b_ex: &ExactNet,
    pieces_a_fp: &[BezCell],
    pieces_b_ex: &[ExactBezCell],
    work: &ExactWork<'_>,
) -> bool {
    if is_c0_continuous_exact(
        &a_ex.u_knots,
        a_ex.u_degree,
        &a_ex.domain[0],
        &a_ex.domain[1],
    ) != Some(true)
        || is_c0_continuous_exact(
            &a_ex.v_knots,
            a_ex.v_degree,
            &a_ex.domain[2],
            &a_ex.domain[3],
        ) != Some(true)
        || is_c0_continuous_exact(
            &b_ex.u_knots,
            b_ex.u_degree,
            &b_ex.domain[0],
            &b_ex.domain[1],
        ) != Some(true)
        || is_c0_continuous_exact(
            &b_ex.v_knots,
            b_ex.v_degree,
            &b_ex.domain[2],
            &b_ex.domain[3],
        ) != Some(true)
    {
        return false;
    }

    let directions = PieceDirections::new(&a_ex.pieces, pieces_b_ex, work);
    let try_f64_dir = |raw: [f64; 3]| -> bool {
        let len = norm3(raw);
        if !(len > 0.0 && len.is_finite()) {
            return false;
        }
        let d = scale3(raw, 1.0 / len);
        let (Some(dx), Some(dy), Some(dz)) = (
            ExactRat::from_f64(d[0]),
            ExactRat::from_f64(d[1]),
            ExactRat::from_f64(d[2]),
        ) else {
            return false;
        };
        let dom_k = if d[0].abs() >= d[1].abs() && d[0].abs() >= d[2].abs() {
            0
        } else if d[1].abs() >= d[2].abs() {
            1
        } else {
            2
        };
        pieces_univalent_exact_proj(&directions, &[dx, dy, dz], dom_k, work)
    };

    // 1. Average aligned unit normal across all cells of `A` (optimal for curved heightfields
    //    and wavy lofts whose corner normal tilts steeply relative to the sheet average).
    let mut avg = [0.0_f64; 3];
    let mut first_n: Option<[f64; 3]> = None;
    for cell in pieces_a_fp {
        if let Some((_, ds, dt)) = eval_bez_cell(cell, 0.5, 0.5) {
            let n = cross3(ds, dt);
            let len = norm3(n);
            if len > 0.0 && len.is_finite() {
                let mut u = scale3(n, 1.0 / len);
                if let Some(f0) = first_n {
                    if u[0] * f0[0] + u[1] * f0[1] + u[2] * f0[2] < 0.0 {
                        u = [-u[0], -u[1], -u[2]];
                    }
                } else {
                    first_n = Some(u);
                }
                avg[0] += u[0];
                avg[1] += u[1];
                avg[2] += u[2];
            }
        }
    }
    if try_f64_dir(avg) {
        return true;
    }

    // 2. Exact coordinate axes `(0, 0, 1)`, `(0, 1, 0)`, `(1, 0, 0)` (exact heightfield graphs).
    let axes = [
        ([ExactRat::zero(), ExactRat::zero(), ExactRat::one()], 2),
        ([ExactRat::zero(), ExactRat::one(), ExactRat::zero()], 1),
        ([ExactRat::one(), ExactRat::zero(), ExactRat::zero()], 0),
    ];
    for (dir_ex, dom_k) in axes {
        if pieces_univalent_exact_proj(&directions, &dir_ex, dom_k, work) {
            return true;
        }
    }

    // 3. First cell center normal as fallback.
    first_n.is_some_and(try_f64_dir)
}

/// Continued-fraction approximation of a finite `f64` by a small-denominator `ExactRat`
/// (`q <= max_den`, within `rel_tol * |x|.max(1)`). Used ONLY to generate untrusted candidates
/// for exact `ExactRat` verification.
fn rationalize_f64(x: f64, max_den: u64, rel_tol: f64) -> Option<ExactRat> {
    if !x.is_finite() {
        return None;
    }
    if x == 0.0 {
        return Some(ExactRat::zero());
    }
    let neg = x < 0.0;
    let ax = x.abs();
    if !(1e-9..=1e9).contains(&ax) {
        return None;
    }
    let mut r = ax;
    let (mut p0, mut q0) = (0_u128, 1_u128);
    let (mut p1, mut q1) = (1_u128, 0_u128);
    let max_d = u128::from(max_den);
    for _ in 0..20 {
        let a = r.floor();
        if !a.is_finite() || a < 0.0 || a > 1e12 {
            break;
        }
        let ai = a as u128;
        let p2 = ai.checked_mul(p1)?.checked_add(p0)?;
        let q2 = ai.checked_mul(q1)?.checked_add(q0)?;
        if q2 > max_d {
            break;
        }
        (p0, q0) = (p1, q1);
        (p1, q1) = (p2, q2);
        let approx = (p1 as f64) / (q1 as f64);
        if (approx - ax).abs() <= rel_tol * ax.max(1.0) {
            let val = ExactRat::from_u128(p1).div(&ExactRat::from_u128(q1))?;
            return Some(if neg { val.neg() } else { val });
        }
        let rem = r - a;
        if rem <= 1e-14 {
            break;
        }
        r = 1.0 / rem;
    }
    None
}

/// Exact outward 3D bounding box of an `ExactBezCell` (zero floating-point Boehm error,
/// immune to extreme positive weight gauges such as `2^+-600`).
fn exact_cell_bounds_ivl(cell: &ExactBezCell) -> Option<[(f64, f64); 3]> {
    let mut bnd = [(f64::INFINITY, f64::NEG_INFINITY); 3];
    for h in &cell.c {
        if h[3].signum() <= 0 {
            return None;
        }
        for (slot, hk) in bnd.iter_mut().zip(h.iter().take(3)) {
            let (lo, hi) = exact_to_ivl(&hk.div(&h[3])?)?;
            slot.0 = slot.0.min(lo);
            slot.1 = slot.1.max(hi);
        }
    }
    bnd.iter()
        .all(|&(lo, hi)| lo.is_finite() && hi.is_finite() && lo <= hi)
        .then_some(bnd)
}

fn ivl_boxes_strictly_disjoint(a: &[(f64, f64); 3], b: &[(f64, f64); 3]) -> bool {
    a.iter().zip(b).any(|(ai, bi)| ai.1 < bi.0 || bi.1 < ai.0)
}

/// Checks whether every overhanging exact piece of `A` (outside exact `overlap`) has a strictly
/// disjoint outward 3D bounding box from EVERY exact piece of `B` (including `Identical` cells!),
/// and symmetrically every overhanging exact piece of `B` is strictly disjoint from EVERY exact
/// piece of `A`.
fn overhangs_disjoint_from_all_exact(
    pieces_a: &[ExactBezCell],
    pieces_b: &[ExactBezCell],
    overlap: &[ExactRat; 4],
    work: &ExactWork<'_>,
) -> bool {
    let strictly_inside = |p: &ExactBezCell| -> Option<bool> {
        Some(
            p.u0.cmp_val(&overlap[0])? != Ordering::Less
                && p.u1.cmp_val(&overlap[1])? != Ordering::Greater
                && p.v0.cmp_val(&overlap[2])? != Ordering::Less
                && p.v1.cmp_val(&overlap[3])? != Ordering::Greater,
        )
    };
    let Some(mut boxes_a) = try_vec(pieces_a.len()) else {
        return false;
    };
    for pa in pieces_a {
        let Some(ba) = work.go_on().and_then(|()| exact_cell_bounds_ivl(pa)) else {
            return false;
        };
        boxes_a.push(ba);
    }
    let Some(mut boxes_b) = try_vec(pieces_b.len()) else {
        return false;
    };
    for pb in pieces_b {
        let Some(bb) = work.go_on().and_then(|()| exact_cell_bounds_ivl(pb)) else {
            return false;
        };
        boxes_b.push(bb);
    }
    for (pa, ba) in pieces_a.iter().zip(&boxes_a) {
        if strictly_inside(pa) == Some(true) {
            continue;
        }
        for bb in &boxes_b {
            if !ivl_boxes_strictly_disjoint(ba, bb) {
                return false;
            }
        }
    }
    for (pb, bb) in pieces_b.iter().zip(&boxes_b) {
        if strictly_inside(pb) == Some(true) {
            continue;
        }
        for ba in &boxes_a {
            if !ivl_boxes_strictly_disjoint(ba, bb) {
                return false;
            }
        }
    }
    true
}

/// Exact certification of one candidate `ExactAffineMap` over `ExactNet`s.
/// A different corresponding corner rules out identity on the entire span.
fn exact_corners_agree(a: &ExactBezCell, b: &ExactBezCell) -> Option<bool> {
    let edge_corners = |cell: &ExactBezCell| {
        let u_last = cell.du * (cell.dv + 1);
        [0, cell.dv, u_last, u_last + cell.dv]
    };
    for (i, j) in edge_corners(a).into_iter().zip(edge_corners(b)) {
        if !exact_rat_hom_eq(a.c.get(i)?, b.c.get(j)?)? {
            return Some(false);
        }
    }
    Some(true)
}

/// `fp` is `B`'s floating net and the floating pad when its bounds were finite: then a cell whose
/// floating probe shows it clearly apart skips its exact restriction, which a span that cannot be
/// identical never needs unless another span is. `work` is the whole check's exact work left:
/// each exact restriction takes one unit, and none left (or a cancelled caller) answers `None`.
/// With `stop_at_mismatch` the first cell that is not identical answers `None` too: the caller
/// asks only whether every cell is.
pub(super) fn exact_certify_with_map(
    a_fp: &SurfaceNet,
    a_ex: &ExactNet,
    b_ex: &ExactNet,
    map: &ExactAffineMap,
    fp: Option<(&SurfaceNet, f64)>,
    work: &ExactWork<'_>,
    stop_at_mismatch: bool,
) -> Option<CertifiedCoincidence> {
    let charge = || work.charge(1);
    let rect_b_in_a = map.pullback_rect(&b_ex.domain)?;
    let u0 = if a_ex.domain[0].cmp_val(&rect_b_in_a[0])? == Ordering::Less {
        rect_b_in_a[0].clone()
    } else {
        a_ex.domain[0].clone()
    };
    let u1 = if a_ex.domain[1].cmp_val(&rect_b_in_a[1])? == Ordering::Greater {
        rect_b_in_a[1].clone()
    } else {
        a_ex.domain[1].clone()
    };
    let v0 = if a_ex.domain[2].cmp_val(&rect_b_in_a[2])? == Ordering::Less {
        rect_b_in_a[2].clone()
    } else {
        a_ex.domain[2].clone()
    };
    let v1 = if a_ex.domain[3].cmp_val(&rect_b_in_a[3])? == Ordering::Greater {
        rect_b_in_a[3].clone()
    } else {
        a_ex.domain[3].clone()
    };
    if u0.cmp_val(&u1)? != Ordering::Less || v0.cmp_val(&v1)? != Ordering::Less {
        return None;
    }

    let mut b_remapped_ex = try_vec(b_ex.pieces.len())?;
    for pb in &b_ex.pieces {
        work.go_on()?;
        b_remapped_ex.push(map.remap_piece_b(pb)?);
    }

    let u_grid_ex = build_exact_common_grid(&u0, &u1, &a_ex.pieces, &b_remapped_ex, true)?;
    let v_grid_ex = build_exact_common_grid(&v0, &v1, &a_ex.pieces, &b_remapped_ex, false)?;
    let mu = u_grid_ex.len().checked_sub(1)?;
    let nv = v_grid_ex.len().checked_sub(1)?;
    if mu == 0 || nv == 0 || mu.checked_mul(nv)? > MAX_GRID_CELLS {
        return None;
    }

    // Refuse C^{-1} discontinuous inputs (interior knot multiplicity > degree, e.g. a
    // full-multiplicity jump knot `[0, 0, 1/2, 1/2, 1, 1]` on degree 1) unconditionally,
    // including on the all-identical path so interior grid boundaries never cancel across
    // a 3D jump discontinuity.
    let c0_all = is_c0_continuous_exact(
        &a_ex.u_knots,
        a_ex.u_degree,
        &a_ex.domain[0],
        &a_ex.domain[1],
    ) == Some(true)
        && is_c0_continuous_exact(
            &a_ex.v_knots,
            a_ex.v_degree,
            &a_ex.domain[2],
            &a_ex.domain[3],
        ) == Some(true)
        && is_c0_continuous_exact(
            &b_ex.u_knots,
            b_ex.u_degree,
            &b_ex.domain[0],
            &b_ex.domain[1],
        ) == Some(true)
        && is_c0_continuous_exact(
            &b_ex.v_knots,
            b_ex.v_degree,
            &b_ex.domain[2],
            &b_ex.domain[3],
        ) == Some(true);
    if !c0_all {
        return None;
    }

    // `B`'s floating pieces in `A`'s chart, for the per-cell floating disprove. Without them
    // (an unmappable piece or unbounded floats) every cell takes the exact path, as before.
    let fp_probe = fp.and_then(|(b_fp, pad)| {
        let f64_map = map.to_f64_map()?;
        let b_remapped: Option<Vec<BezCell>> = b_fp
            .pieces
            .iter()
            .map(|p| f64_map.remap_piece_b(p))
            .collect();
        Some((b_remapped?, pad))
    });
    let cell_clearly_apart = |cu0: &ExactRat, cu1: &ExactRat, cv0: &ExactRat, cv1: &ExactRat| {
        fp_probe.as_ref().is_some_and(|(b_remapped, pad)| {
            let um = 0.5 * (cu0.to_f64_approx() + cu1.to_f64_approx());
            let vm = 0.5 * (cv0.to_f64_approx() + cv1.to_f64_approx());
            um.is_finite()
                && vm.is_finite()
                && fp_cell_clearly_apart(&a_fp.pieces, b_remapped, um, vm, *pad)
        })
    };

    let mut verdicts: Vec<Vec<CellVerdict>> = try_vec(mu)?;
    let mut diffs: Vec<Vec<Option<ExactCrossDiff>>> = try_vec(mu)?;
    // A cell the floating probe ruled out stays `None` until the peel step needs it.
    let mut cells_a: Vec<Option<ExactBezCell>> = try_vec(mu.checked_mul(nv)?)?;
    let mut any_identical = false;
    let mut all_identical = true;

    for i in 0..mu {
        let cu0 = u_grid_ex.get(i)?;
        let cu1 = u_grid_ex.get(i + 1)?;
        let mut row_v = try_vec(nv)?;
        let mut row_d = try_vec(nv)?;
        for j in 0..nv {
            let cv0 = v_grid_ex.get(j)?;
            let cv1 = v_grid_ex.get(j + 1)?;
            if cell_clearly_apart(cu0, cu1, cv0, cv1) {
                // Not identical, so its exact product is not needed yet (as for a corner
                // mismatch below), and neither is its exact restriction.
                if stop_at_mismatch {
                    return None;
                }
                cells_a.push(None);
                all_identical = false;
                row_v.push(CellVerdict::Unresolved);
                row_d.push(None);
                continue;
            }
            charge()?;
            let pa = find_exact_piece_covering(&a_ex.pieces, cu0, cu1, cv0, cv1)?;
            let pb = find_exact_piece_covering(&b_remapped_ex, cu0, cu1, cv0, cv1)?;
            let ra = exact_restrict_cell(pa, cu0, cu1, cv0, cv1, work)?;
            let rb = exact_restrict_cell(pb, cu0, cu1, cv0, cv1, work)?;
            // Do not build a full rational cross-product just to reject a span
            // whose exact corresponding corner already disagrees. The product
            // is needed later only if another span gives a coincidence to peel.
            let diff = if exact_corners_agree(&ra, &rb) == Some(false) {
                None
            } else {
                Some(exact_cross_product_diff(&ra, &rb, work)?)
            };
            cells_a.push(Some(ra));
            if diff.as_ref().is_some_and(ExactCrossDiff::all_zero) {
                any_identical = true;
                row_v.push(CellVerdict::Identical);
                row_d.push(None);
            } else {
                if stop_at_mismatch {
                    return None;
                }
                all_identical = false;
                row_v.push(CellVerdict::Unresolved);
                row_d.push(diff);
            }
        }
        verdicts.push(row_v);
        diffs.push(row_d);
    }

    if !any_identical {
        return None;
    }

    let covers_all_a = u0 == a_ex.domain[0]
        && u1 == a_ex.domain[1]
        && v0 == a_ex.domain[2]
        && v1 == a_ex.domain[3];
    let covers_all_b = u0 == rect_b_in_a[0]
        && u1 == rect_b_in_a[1]
        && v0 == rect_b_in_a[2]
        && v1 == rect_b_in_a[3];

    let f64_map = map.to_f64_map()?;

    // Step 2: Exact graph-peel certification on partial coincidence.
    let mut has_global_projection = false;
    if !all_identical {
        // An exact matching span was found. Now fill in the products that the
        // corner rejection skipped: peel/transverse certification uses precisely
        // the same complete set of exact coefficients as before.
        for (i, (row_v, row_d)) in verdicts.iter().zip(&mut diffs).enumerate() {
            let cu0 = u_grid_ex.get(i)?;
            let cu1 = u_grid_ex.get(i + 1)?;
            for (j, (&verdict, diff)) in row_v.iter().zip(row_d).enumerate() {
                if verdict == CellVerdict::Identical || diff.is_some() {
                    continue;
                }
                let cv0 = v_grid_ex.get(j)?;
                let cv1 = v_grid_ex.get(j + 1)?;
                charge()?;
                let pb = find_exact_piece_covering(&b_remapped_ex, cu0, cu1, cv0, cv1)?;
                let rb = exact_restrict_cell(pb, cu0, cu1, cv0, cv1, work)?;
                let slot = cells_a.get_mut(i * nv + j)?;
                if slot.is_none() {
                    let pa = find_exact_piece_covering(&a_ex.pieces, cu0, cu1, cv0, cv1)?;
                    *slot = Some(exact_restrict_cell(pa, cu0, cu1, cv0, cv1, work)?);
                }
                let ra = slot.as_ref()?;
                *diff = Some(exact_cross_product_diff(ra, &rb, work)?);
            }
        }
        // Pick exact direction `dir_exact` from first nonzero coefficient of `D`.
        let mut dir_opt: Option<[ExactRat; 3]> = None;
        'find_dir: for row in &diffs {
            for cell_diff in row.iter().flatten() {
                for idx in 0..cell_diff.comp[0].len() {
                    let (Some(dx), Some(dy), Some(dz)) = (
                        cell_diff.comp[0].get(idx),
                        cell_diff.comp[1].get(idx),
                        cell_diff.comp[2].get(idx),
                    ) else {
                        break 'find_dir;
                    };
                    if !dx.is_zero() || !dy.is_zero() || !dz.is_zero() {
                        dir_opt = Some([dx.clone(), dy.clone(), dz.clone()]);
                        break 'find_dir;
                    }
                }
            }
        }
        if let Some(dir_ex) = dir_opt {
            let dom_k = if dir_ex[2].is_zero() {
                usize::from(!dir_ex[1].is_zero())
            } else {
                2
            };
            // Verify EXACT collinearity `D x dir_ex == 0` across ALL non-identical overlap cells,
            // plus rigorous outward global univalence of `pi_{dir_ex}` on exact `A U B_remapped`.
            let mut all_collinear = true;
            'col: for row in &diffs {
                for cell_diff in row.iter().flatten() {
                    if diff_collinear_exact(cell_diff, &dir_ex) != Some(true) {
                        all_collinear = false;
                        break 'col;
                    }
                }
            }
            if all_collinear
                && pieces_univalent_exact_proj(
                    &PieceDirections::new(&a_ex.pieces, &b_remapped_ex, work),
                    &dir_ex,
                    dom_k,
                    work,
                )
            {
                has_global_projection = true;
                for i in 0..mu {
                    for j in 0..nv {
                        let v_cur = verdicts.get(i).and_then(|r| r.get(j)).copied()?;
                        if v_cur == CellVerdict::Identical {
                            continue;
                        }
                        let Some(Some(cell_diff)) = diffs.get(i).and_then(|r| r.get(j)) else {
                            continue;
                        };
                        let Some(peel_orders) = cell_peel_orders_exact(
                            a_ex, b_ex, map, &u_grid_ex, &v_grid_ex, &verdicts, i, j,
                        ) else {
                            continue;
                        };
                        if cell_peel_apart_exact(cell_diff, dom_k, peel_orders) {
                            if let Some(slot) = verdicts.get_mut(i).and_then(|r| r.get_mut(j)) {
                                *slot = CellVerdict::GraphPeelApart;
                            }
                        }
                    }
                }
            }
        }
    }

    let all_overlap_resolved = verdicts
        .iter()
        .all(|row| row.iter().all(|&v| v != CellVerdict::Unresolved));

    // Step 3: Rigorous overhang disjointness directly on exact `ExactBezCell`s (NEVER assuming
    // non-self-intersection without proof, zero floating-point Boehm error).
    let u_grid_f64: Vec<f64> = u_grid_ex.iter().map(ExactRat::to_f64_approx).collect();
    let v_grid_f64: Vec<f64> = v_grid_ex.iter().map(ExactRat::to_f64_approx).collect();
    if !u_grid_f64.windows(2).all(|w| matches!(w, [a, b] if a < b))
        || !v_grid_f64.windows(2).all(|w| matches!(w, [a, b] if a < b))
    {
        return None;
    }
    let overlap_ex = [u0, u1, v0, v1];
    let overhangs_disjoint = if (covers_all_a && covers_all_b) || has_global_projection {
        true
    } else if all_identical {
        union_univalent_default_normal(a_ex, b_ex, &a_fp.pieces, &b_remapped_ex, work)
            || overhangs_disjoint_from_all_exact(&a_ex.pieces, &b_remapped_ex, &overlap_ex, work)
    } else {
        false
    };

    let exact_data = ExactCertData {
        map: map.clone(),
        u_grid_a: u_grid_ex,
        v_grid_a: v_grid_ex,
        // Every skipped cell was restricted in the peel step above (a skipped cell is never
        // identical, so `all_identical` never skips that step while one is missing).
        cells_a: cells_a.into_iter().collect::<Option<Vec<_>>>()?,
        pieces_a: a_ex.pieces.clone(),
        pieces_b: b_ex.pieces.clone(),
        dom_a: a_ex.domain.clone(),
        dom_b: b_ex.domain.clone(),
    };
    if !exact_data.b_grid_f64_strictly_ordered() {
        return None;
    }

    Some(CertifiedCoincidence {
        map: f64_map,
        u_grid: u_grid_f64,
        v_grid: v_grid_f64,
        cells: verdicts,
        covers_all_a,
        covers_all_b,
        all_overlap_identical: all_identical,
        all_overlap_resolved,
        has_global_projection,
        overhangs_disjoint,
        exact_data: Some(Box::new(exact_data)),
    })
}

fn exact_rat_hom_eq(a: &[ExactRat; 4], b: &[ExactRat; 4]) -> Option<bool> {
    if a[3].signum() <= 0 || b[3].signum() <= 0 {
        return None;
    }
    for (ak, bk) in a.iter().take(3).zip(b.iter().take(3)) {
        if ak.mul(&b[3])? != bk.mul(&a[3])? {
            return Some(false);
        }
    }
    Some(true)
}

/// Exact projective edge-collapse proof on `ExactBezCell`:
/// - `side == 0`: bottom `v = v0` (`j = 0`, `i = 0..=du`)
/// - `side == 1`: right `u = u1` (`i = du`, `j = 0..=dv`)
/// - `side == 2`: top `v = v1` (`j = dv`, `i = 0..=du`)
/// - `side == 3`: left `u = u0` (`i = 0`, `j = 0..=dv`)
///
/// Returns `Some(true)` ONLY when EVERY homogeneous control point on the edge represents
/// the exact same point in `ℝ³` over `ExactRat` (zero tolerance, zero probes).
fn exact_cell_edge_collapsed(cell: &ExactBezCell, side: usize) -> Option<(bool, &[ExactRat; 4])> {
    let idx = |i: usize, j: usize| i * (cell.dv + 1) + j;
    let first = match side {
        1 => cell.c.get(idx(cell.du, 0))?,
        2 => cell.c.get(idx(0, cell.dv))?,
        _ => cell.c.get(idx(0, 0))?,
    };
    let mut collapsed = true;
    match side {
        0 => {
            for i in 1..=cell.du {
                if !exact_rat_hom_eq(cell.c.get(idx(i, 0))?, first)? {
                    collapsed = false;
                    break;
                }
            }
        }
        1 => {
            for j in 1..=cell.dv {
                if !exact_rat_hom_eq(cell.c.get(idx(cell.du, j))?, first)? {
                    collapsed = false;
                    break;
                }
            }
        }
        2 => {
            for i in 1..=cell.du {
                if !exact_rat_hom_eq(cell.c.get(idx(i, cell.dv))?, first)? {
                    collapsed = false;
                    break;
                }
            }
        }
        _ => {
            for j in 1..=cell.dv {
                if !exact_rat_hom_eq(cell.c.get(idx(0, j))?, first)? {
                    collapsed = false;
                    break;
                }
            }
        }
    }
    Some((collapsed, first))
}

/// Extracts the exact homogeneous rational Bézier boundary curve of `cell` along `side`,
/// ordered in the increasing coordinate direction (`u0 -> u1` for sides 0/2, `v0 -> v1` for
/// sides 1/3) when `forward == true`, or reversed when `forward == false`.
fn exact_cell_edge_hom(
    cell: &ExactBezCell,
    side: usize,
    forward: bool,
) -> Option<Vec<[ExactRat; 4]>> {
    let idx = |i: usize, j: usize| i * (cell.dv + 1) + j;
    let mut pts = match side {
        0 => {
            let mut v = try_vec(cell.du.checked_add(1)?)?;
            for i in 0..=cell.du {
                v.push(cell.c.get(idx(i, 0))?.clone());
            }
            v
        }
        1 => {
            let mut v = try_vec(cell.dv.checked_add(1)?)?;
            for j in 0..=cell.dv {
                v.push(cell.c.get(idx(cell.du, j))?.clone());
            }
            v
        }
        2 => {
            let mut v = try_vec(cell.du.checked_add(1)?)?;
            for i in 0..=cell.du {
                v.push(cell.c.get(idx(i, cell.dv))?.clone());
            }
            v
        }
        _ => {
            let mut v = try_vec(cell.dv.checked_add(1)?)?;
            for j in 0..=cell.dv {
                v.push(cell.c.get(idx(0, j))?.clone());
            }
            v
        }
    };
    if !forward {
        pts.reverse();
    }
    Some(pts)
}

/// Outward upper bound on a non-negative `f64` value (safe down to subnormals).
fn bump_up_f64(x: f64) -> f64 {
    if !x.is_finite() {
        f64::INFINITY
    } else if x == 0.0 {
        0.0
    } else {
        let up = x * (1.0 + 8.0 * f64::EPSILON);
        if up > x {
            up
        } else {
            x + f64::MIN_POSITIVE
        }
    }
}

/// Normalizes homogeneous weights by `w_max` and recenters about exact `origin = P_exact(0)`
/// INSIDE `ExactRat` before converting to `f64`, then proves an exact `ExactRat` upper bound
/// `conv_err` on `||P_f64(s) - P_exact(s)||_2` over all `s ∈ [0, 1]`.
///
/// Prevents subnormal homogeneous underflow (e.g. `w = 2^-1070`, `X = 2^-1076 -> 0`) and
/// extreme-gauge overflow (`w = 2^600`) from corrupting the boundary curve before sampling.
fn exact_edge_to_span_curve(edge: &[[ExactRat; 4]]) -> Option<ExactSpanCurve> {
    let h0 = edge.first()?;
    if h0[3].signum() <= 0 {
        return None;
    }
    let mut w_max = h0[3].clone();
    for h in edge.iter().skip(1) {
        if h[3].signum() <= 0 {
            return None;
        }
        if h[3].cmp_val(&w_max)? == Ordering::Greater {
            w_max = h[3].clone();
        }
    }
    let p0_ex = [h0[0].div(&h0[3])?, h0[1].div(&h0[3])?, h0[2].div(&h0[3])?];
    let origin = [
        p0_ex[0].to_f64_approx(),
        p0_ex[1].to_f64_approx(),
        p0_ex[2].to_f64_approx(),
    ];
    if !origin.iter().all(|x| x.is_finite()) {
        return None;
    }
    let origin_r = [
        ExactRat::from_f64(origin[0])?,
        ExactRat::from_f64(origin[1])?,
        ExactRat::from_f64(origin[2])?,
    ];

    let mut rel_curve = try_vec(edge.len())?;
    let mut max_pole_err = 0.0_f64;
    let mut max_rel_rad_l1_ex = ExactRat::zero();
    let mut max_rel_w_err = ExactRat::zero();

    for h in edge {
        let w_norm_ex = h[3].div(&w_max)?;
        let w_f = w_norm_ex.to_f64_approx();
        if !(w_f.is_finite() && w_f > 0.0) {
            return None;
        }
        let w_f_r = ExactRat::from_f64(w_f)?;
        let rel_w_err = w_f_r.sub(&w_norm_ex)?.abs().div(&w_norm_ex)?;
        if rel_w_err.cmp_val(&max_rel_w_err)? == Ordering::Greater {
            max_rel_w_err = rel_w_err;
        }

        let mut rel_f = [0.0_f64; 3];
        let mut pole_err_comp = [0.0_f64; 3];
        let mut pole_rad_l1 = ExactRat::zero();
        for (k, (rf_slot, pe_slot)) in rel_f.iter_mut().zip(&mut pole_err_comp).enumerate() {
            let hk = h.get(k)?;
            let ok = origin_r.get(k)?;
            let rel_cart_ex = hk.div(&h[3])?.sub(ok)?;
            pole_rad_l1 = pole_rad_l1.add(&rel_cart_ex.abs())?;
            let rel_hom_ex = rel_cart_ex.mul(&w_norm_ex)?;
            let rf = rel_hom_ex.to_f64_approx();
            if !rf.is_finite() {
                return None;
            }
            *rf_slot = rf;
            let rf_r = ExactRat::from_f64(rf)?;
            let err_ex = rf_r.div(&w_f_r)?.sub(&rel_cart_ex)?;
            *pe_slot = err_ex.to_f64_upper_mag()?;
        }
        max_pole_err = max_pole_err.max(norm3_upper(pole_err_comp));
        if pole_rad_l1.cmp_val(&max_rel_rad_l1_ex)? == Ordering::Greater {
            max_rel_rad_l1_ex = pole_rad_l1;
        }
        rel_curve.push([rel_f[0], rel_f[1], rel_f[2], w_f]);
    }

    // Weight perturbation bound: if `|w'_i - w_i| / w_i <= delta_w < 1/2` for every pole `i`,
    // then the L1 shift in rational barycentric weights `sum_i |lambda'_i(s) - lambda_i(s)|`
    // is bounded by `2 * delta_w / (1 - delta_w)`, shifting `P(s)` by at most
    // `(2 * delta_w / (1 - delta_w)) * max_i ||P_i - origin||_2 <= w_fac_ex * max_rel_rad_l1_ex`.
    // Multiply strictly inside `ExactRat` BEFORE upward conversion so tiny positive products
    // (e.g. `2^-100 * 2^-1040 = 2^-1140`) NEVER underflow to `0.0`.
    let two = ExactRat::from_u128(2);
    if two.mul(&max_rel_w_err)?.cmp_val(&ExactRat::one())? != Ordering::Less {
        return None;
    }
    let w_shift = if max_rel_w_err.is_zero() || max_rel_rad_l1_ex.is_zero() {
        0.0
    } else {
        let w_fac_ex = two
            .mul(&max_rel_w_err)?
            .div(&ExactRat::one().sub(&max_rel_w_err)?)?;
        let w_shift_ex = w_fac_ex.mul(&max_rel_rad_l1_ex)?;
        w_shift_ex.to_f64_upper_mag()?
    };
    let conv_err = bump_up_f64(max_pole_err + w_shift);
    if !conv_err.is_finite() {
        return None;
    }
    Some(ExactSpanCurve {
        origin,
        rel_curve,
        conv_err,
    })
}

/// Evaluates the degree-`deg` Bernstein basis `B_i^deg(t) = C(deg, i) * t^i * (1 - t)^(deg - i)`
/// exactly in `ExactRat`.
fn bernstein_basis_exact(deg: usize, t: &ExactRat) -> Option<Vec<ExactRat>> {
    let one_m_t = ExactRat::one().sub(t)?;
    let mut t_pow = try_vec(deg.checked_add(1)?)?;
    let mut omt_pow = try_vec(deg.checked_add(1)?)?;
    t_pow.push(ExactRat::one());
    omt_pow.push(ExactRat::one());
    for _ in 0..deg {
        t_pow.push(t_pow.last()?.mul(t)?);
        omt_pow.push(omt_pow.last()?.mul(&one_m_t)?);
    }
    let mut basis = try_vec(deg.checked_add(1)?)?;
    let mut binom: u128 = 1;
    for i in 0..=deg {
        if i > 0 {
            binom = binom
                .checked_mul((deg - i + 1) as u128)?
                .checked_div(i as u128)?;
        }
        let c = ExactRat::from_u128(binom);
        let term = c.mul(t_pow.get(i)?)?.mul(omt_pow.get(deg - i)?)?;
        basis.push(term);
    }
    Some(basis)
}

/// Evaluates untouched exact `ExactBezCell` pieces at `(u, v)` ONLY when a piece strictly
/// contains `(u, v)` inside `[u0, u1] × [v0, v1]` in `ExactRat`. Never clamps.
fn eval_exact_pieces_strict(
    pieces: &[ExactBezCell],
    u: &ExactRat,
    v: &ExactRat,
) -> Option<[ExactRat; 3]> {
    let mut owning: Option<&ExactBezCell> = None;
    for pc in pieces {
        if u.cmp_val(&pc.u0)? != Ordering::Less
            && u.cmp_val(&pc.u1)? != Ordering::Greater
            && v.cmp_val(&pc.v0)? != Ordering::Less
            && v.cmp_val(&pc.v1)? != Ordering::Greater
        {
            owning = Some(pc);
            break;
        }
    }
    let pc = owning?;
    let du = pc.u1.sub(&pc.u0)?;
    let dv = pc.v1.sub(&pc.v0)?;
    if du.signum() <= 0 || dv.signum() <= 0 {
        return None;
    }
    let s = u.sub(&pc.u0)?.div(&du)?;
    let t = v.sub(&pc.v0)?.div(&dv)?;
    let bu = bernstein_basis_exact(pc.du, &s)?;
    let bv = bernstein_basis_exact(pc.dv, &t)?;
    let mut acc = [
        ExactRat::zero(),
        ExactRat::zero(),
        ExactRat::zero(),
        ExactRat::zero(),
    ];
    for (i, bi) in bu.iter().enumerate() {
        for (j, bj) in bv.iter().enumerate() {
            let w_ij = bi.mul(bj)?;
            let pole = pc.c.get(i * (pc.dv + 1) + j)?;
            for (slot, coord) in acc.iter_mut().zip(pole) {
                let prod = w_ij.mul(coord)?;
                *slot = slot.add(&prod)?;
            }
        }
    }
    if acc[3].signum() <= 0 {
        return None;
    }
    Some([
        acc[0].div(&acc[3])?,
        acc[1].div(&acc[3])?,
        acc[2].div(&acc[3])?,
    ])
}

/// Proves exact one-sided rational Bézier edge agreement `X_1(t) W_2(t) - X_2(t) W_1(t) == 0`
/// identically over `ℚ` between `c1`'s `side1` and `c2`'s `side2` (both parameterized in
/// the increasing coordinate direction). Used before canceling ANY interior grid edge or
/// identified periodic seam so discontinuous jumps can never be canceled.
fn exact_cell_edges_agree(
    c1: &ExactBezCell,
    side1: usize,
    c2: &ExactBezCell,
    side2: usize,
) -> Option<bool> {
    let e1 = exact_cell_edge_hom(c1, side1, true)?;
    let e2 = exact_cell_edge_hom(c2, side2, true)?;
    let d1 = e1.len().checked_sub(1)?;
    let d2 = e2.len().checked_sub(1)?;
    let out_len = d1 + d2 + 1;
    let ratios = exact_pascal_ratios(d1, d2)?;
    let mut diff = [
        vec![ExactRat::zero(); out_len],
        vec![ExactRat::zero(); out_len],
        vec![ExactRat::zero(); out_len],
    ];
    for (i, h1) in e1.iter().enumerate() {
        for (m, h2) in e2.iter().enumerate() {
            let fac = ratios.get(i * (d2 + 1) + m)?;
            let out_idx = i + m;
            for ((comp_diff, a_k), b_k) in diff
                .iter_mut()
                .zip(h1.iter().take(3))
                .zip(h2.iter().take(3))
            {
                let term = a_k.mul(&h2[3])?.sub(&b_k.mul(&h1[3])?)?.mul(fac)?;
                let slot = comp_diff.get_mut(out_idx)?;
                *slot = slot.add(&term)?;
            }
        }
    }
    Some(diff.iter().all(|c| c.iter().all(ExactRat::is_zero)))
}

impl ExactCertData {
    /// Checks that EVERY exact `ExactRat` break of `A`'s grid maps via exact `ExactAffineMap`
    /// to strictly monotone, finite `f64` breaks inside `B`'s exact domain (no collapsed `B` spans).
    pub(super) fn b_grid_f64_strictly_ordered(&self) -> bool {
        let check_axis = |vals: &[ExactRat],
                          apply: &dyn Fn(&ExactRat) -> Option<ExactRat>,
                          slope_pos: bool,
                          lo_b: &ExactRat,
                          hi_b: &ExactRat|
         -> bool {
            let mut mapped_f64 = Vec::new();
            for v in vals {
                let Some(mv) = apply(v) else {
                    return false;
                };
                if mv.cmp_val(lo_b) == Some(Ordering::Less)
                    || mv.cmp_val(hi_b) == Some(Ordering::Greater)
                {
                    return false;
                }
                let f = mv.to_f64_approx();
                if !f.is_finite() {
                    return false;
                }
                mapped_f64.push(f);
            }
            if slope_pos {
                mapped_f64.windows(2).all(|w| matches!(w, [a, b] if a < b))
            } else {
                mapped_f64.windows(2).all(|w| matches!(w, [a, b] if a > b))
            }
        };
        let (b_u_lo, b_u_hi, b_v_lo, b_v_hi) = if self.map.swap_uv {
            (
                &self.dom_b[2],
                &self.dom_b[3],
                &self.dom_b[0],
                &self.dom_b[1],
            )
        } else {
            (
                &self.dom_b[0],
                &self.dom_b[1],
                &self.dom_b[2],
                &self.dom_b[3],
            )
        };
        check_axis(
            &self.u_grid_a,
            &|u| self.map.apply_u(u),
            self.map.au.signum() > 0,
            b_u_lo,
            b_u_hi,
        ) && check_axis(
            &self.v_grid_a,
            &|v| self.map.apply_v(v),
            self.map.av.signum() > 0,
            b_v_lo,
            b_v_hi,
        )
    }

    /// Emits counterclockwise boundary segments of the `Identical` region with exact `ExactRat`-computed
    /// `A` and `B` endpoints, exact local rational Bézier span curves, exact topological grid vertex IDs,
    /// and exact `ExactRat` edge-collapse proofs.
    ///
    /// Proves exact one-sided rational edge agreement (`exact_cell_edges_agree`) before canceling any
    /// interior grid interface or identified periodic seam (`closed_a`).
    pub(super) fn exact_boundary_segments(
        &self,
        verdicts: &[Vec<CellVerdict>],
        closed_a: [bool; 2],
    ) -> Option<Vec<ExactBoundarySegment>> {
        let mu = self.u_grid_a.len().checked_sub(1)?;
        let nv = self.v_grid_a.len().checked_sub(1)?;
        if verdicts.len() != mu || self.cells_a.len() != mu.checked_mul(nv)? {
            return None;
        }
        let is_id = |i: usize, j: usize| {
            verdicts
                .get(i)
                .and_then(|r| r.get(j))
                .is_some_and(|&v| v == CellVerdict::Identical)
        };
        let to_f64_pair = |ua: &ExactRat, va: &ExactRat| -> Option<((f64, f64), (f64, f64))> {
            let (ub, vb) = self.map.apply_pair(ua, va)?;
            let pa = (ua.to_f64_approx(), va.to_f64_approx());
            let pb = (ub.to_f64_approx(), vb.to_f64_approx());
            if !(pa.0.is_finite() && pa.1.is_finite() && pb.0.is_finite() && pb.1.is_finite()) {
                return None;
            }
            Some((pa, pb))
        };

        // Explicit periodic seam identification: when `A` closes periodically along u (or v)
        // (either by `closed_a` or by exact projective `ExactRat` equality across ALL boundary
        // spans — including 1-span grids `mu == 1` / `nv == 1` and non-proportional positive
        // rational weight factors such as `W = 1` vs `W = 1 + 2v`!) AND the overlap spans the
        // full periodic axis, verify exact one-sided edge agreement across each seam span
        // before canceling opposite seam edges.
        let full_u_span = self.u_grid_a.first() == Some(&self.dom_a[0])
            && self.u_grid_a.last() == Some(&self.dom_a[1]);
        let full_v_span = self.v_grid_a.first() == Some(&self.dom_a[2])
            && self.v_grid_a.last() == Some(&self.dom_a[3]);
        let all_u_seam_exact = full_u_span && mu >= 1 && {
            let mut ok = true;
            for j in 0..nv {
                let c_lo = self.cells_a.get(j)?;
                let c_hi = self.cells_a.get((mu - 1) * nv + j)?;
                if !exact_cell_edges_agree(c_lo, 3, c_hi, 1)? {
                    ok = false;
                    break;
                }
            }
            ok
        };
        let all_v_seam_exact = full_v_span && nv >= 1 && {
            let mut ok = true;
            for i in 0..mu {
                let c_lo = self.cells_a.get(i * nv)?;
                let c_hi = self.cells_a.get(i * nv + (nv - 1))?;
                if !exact_cell_edges_agree(c_lo, 0, c_hi, 2)? {
                    ok = false;
                    break;
                }
            }
            ok
        };
        let periodic_u = (closed_a[0] || all_u_seam_exact) && full_u_span;
        let periodic_v = (closed_a[1] || all_v_seam_exact) && full_v_span;

        let mut seam_u_cancel = vec![false; nv];
        if periodic_u {
            for (j, slot) in seam_u_cancel.iter_mut().enumerate() {
                if is_id(0, j) && is_id(mu - 1, j) {
                    let c_lo = self.cells_a.get(j)?;
                    let c_hi = self.cells_a.get((mu - 1) * nv + j)?;
                    if exact_cell_edges_agree(c_lo, 3, c_hi, 1)? {
                        *slot = true;
                    }
                }
            }
        }
        let mut seam_v_cancel = vec![false; mu];
        if periodic_v {
            for (i, slot) in seam_v_cancel.iter_mut().enumerate() {
                if is_id(i, 0) && is_id(i, nv - 1) {
                    let c_lo = self.cells_a.get(i * nv)?;
                    let c_hi = self.cells_a.get(i * nv + (nv - 1))?;
                    if exact_cell_edges_agree(c_lo, 0, c_hi, 2)? {
                        *slot = true;
                    }
                }
            }
        }

        // Verify exact one-sided edge agreement on EVERY canceled interior grid interface.
        for j in 1..nv {
            for i in 0..mu {
                if is_id(i, j) && is_id(i, j - 1) {
                    let c_above = self.cells_a.get(i * nv + j)?;
                    let c_below = self.cells_a.get(i * nv + (j - 1))?;
                    if !exact_cell_edges_agree(c_above, 0, c_below, 2)? {
                        return None;
                    }
                }
            }
        }
        for i in 1..mu {
            for j in 0..nv {
                if is_id(i, j) && is_id(i - 1, j) {
                    let c_right = self.cells_a.get(i * nv + j)?;
                    let c_left = self.cells_a.get((i - 1) * nv + j)?;
                    if !exact_cell_edges_agree(c_right, 3, c_left, 1)? {
                        return None;
                    }
                }
            }
        }

        let norm_vtx = |iu: usize, iv: usize| -> (usize, usize) {
            let u_merged = periodic_u
                && iu == mu
                && ((iv < nv && seam_u_cancel.get(iv).copied().unwrap_or(false))
                    || (iv > 0 && seam_u_cancel.get(iv - 1).copied().unwrap_or(false)));
            let v_merged = periodic_v
                && iv == nv
                && ((iu < mu && seam_v_cancel.get(iu).copied().unwrap_or(false))
                    || (iu > 0 && seam_v_cancel.get(iu - 1).copied().unwrap_or(false)));
            (if u_merged { 0 } else { iu }, if v_merged { 0 } else { iv })
        };

        let mut out = Vec::new();
        // Horizontal boundary edges along v = v_grid_a[j]:
        //   bottom edge (side 0): cell (i, j) Identical, (i, j-1) not -> left-to-right (u[i] -> u[i+1])
        //   top edge (side 2): cell (i, j-1) Identical, (i, j) not -> right-to-left (u[i+1] -> u[i])
        for j in 0..=nv {
            let vj = self.v_grid_a.get(j)?;
            let mut i = 0;
            while i < mu {
                let above = if j < nv {
                    is_id(i, j)
                } else {
                    seam_v_cancel.get(i).copied().unwrap_or(false)
                };
                let below = if j > 0 {
                    is_id(i, j - 1)
                } else {
                    seam_v_cancel.get(i).copied().unwrap_or(false)
                };
                if above == below {
                    i += 1;
                    continue;
                }
                let (cell_j, side, forward) = if above {
                    (j, 0usize, true)
                } else {
                    (j - 1, 2usize, false)
                };
                let first_cell = self.cells_a.get(i * nv + cell_j)?;
                let (collapsed0, ref_pt) = exact_cell_edge_collapsed(first_cell, side)?;
                let mut i_end = i + 1;
                while i_end < mu {
                    let a_next = if j < nv {
                        is_id(i_end, j)
                    } else {
                        seam_v_cancel.get(i_end).copied().unwrap_or(false)
                    };
                    let b_next = if j > 0 {
                        is_id(i_end, j - 1)
                    } else {
                        seam_v_cancel.get(i_end).copied().unwrap_or(false)
                    };
                    if a_next != above || b_next != below {
                        break;
                    }
                    let next_cell = self.cells_a.get(i_end * nv + cell_j)?;
                    let (col_n, pt_n) = exact_cell_edge_collapsed(next_cell, side)?;
                    if col_n != collapsed0 {
                        break;
                    }
                    if collapsed0 && !exact_rat_hom_eq(pt_n, ref_pt)? {
                        break;
                    }
                    i_end += 1;
                }
                let span_count = i_end - i;
                let mut knots_a = try_vec(span_count.checked_add(1)?)?;
                let mut knots_b = try_vec(span_count.checked_add(1)?)?;
                let mut span_degrees = try_vec(span_count)?;
                let mut span_curves = try_vec(span_count)?;
                let (start_vertex, end_vertex) = if forward {
                    for k in i..=i_end {
                        let (pa, pb) = to_f64_pair(self.u_grid_a.get(k)?, vj)?;
                        knots_a.push(pa);
                        knots_b.push(pb);
                    }
                    for k in i..i_end {
                        let cell = self.cells_a.get(k * nv + cell_j)?;
                        span_degrees.push(cell.du);
                        let edge_hom = exact_cell_edge_hom(cell, side, true)?;
                        span_curves.push(exact_edge_to_span_curve(&edge_hom)?);
                    }
                    (norm_vtx(i, j), norm_vtx(i_end, j))
                } else {
                    for k in (i..=i_end).rev() {
                        let (pa, pb) = to_f64_pair(self.u_grid_a.get(k)?, vj)?;
                        knots_a.push(pa);
                        knots_b.push(pb);
                    }
                    for k in (i..i_end).rev() {
                        let cell = self.cells_a.get(k * nv + cell_j)?;
                        span_degrees.push(cell.du);
                        let edge_hom = exact_cell_edge_hom(cell, side, false)?;
                        span_curves.push(exact_edge_to_span_curve(&edge_hom)?);
                    }
                    (norm_vtx(i_end, j), norm_vtx(i, j))
                };
                out.push(ExactBoundarySegment {
                    knots_a,
                    knots_b,
                    span_degrees,
                    span_curves,
                    start_vertex,
                    end_vertex,
                    grid_dir: if forward { 0 } else { 2 },
                    exact_collapsed: collapsed0,
                });
                i = i_end;
            }
        }
        // Vertical boundary edges along u = u_grid_a[i]:
        //   right edge (side 1): cell (i-1, j) Identical, (i, j) not -> bottom-to-top (v[j] -> v[j+1])
        //   left edge (side 3): cell (i, j) Identical, (i-1, j) not -> top-to-bottom (v[j+1] -> v[j])
        for i in 0..=mu {
            let ui = self.u_grid_a.get(i)?;
            let mut j = 0;
            while j < nv {
                let right = if i < mu {
                    is_id(i, j)
                } else {
                    seam_u_cancel.get(j).copied().unwrap_or(false)
                };
                let left = if i > 0 {
                    is_id(i - 1, j)
                } else {
                    seam_u_cancel.get(j).copied().unwrap_or(false)
                };
                if right == left {
                    j += 1;
                    continue;
                }
                let (cell_i, side, upward) = if left {
                    (i - 1, 1usize, true)
                } else {
                    (i, 3usize, false)
                };
                let first_cell = self.cells_a.get(cell_i * nv + j)?;
                let (collapsed0, ref_pt) = exact_cell_edge_collapsed(first_cell, side)?;
                let mut j_end = j + 1;
                while j_end < nv {
                    let r_next = if i < mu {
                        is_id(i, j_end)
                    } else {
                        seam_u_cancel.get(j_end).copied().unwrap_or(false)
                    };
                    let l_next = if i > 0 {
                        is_id(i - 1, j_end)
                    } else {
                        seam_u_cancel.get(j_end).copied().unwrap_or(false)
                    };
                    if r_next != right || l_next != left {
                        break;
                    }
                    let next_cell = self.cells_a.get(cell_i * nv + j_end)?;
                    let (col_n, pt_n) = exact_cell_edge_collapsed(next_cell, side)?;
                    if col_n != collapsed0 {
                        break;
                    }
                    if collapsed0 && !exact_rat_hom_eq(pt_n, ref_pt)? {
                        break;
                    }
                    j_end += 1;
                }
                let span_count = j_end - j;
                let mut knots_a = try_vec(span_count.checked_add(1)?)?;
                let mut knots_b = try_vec(span_count.checked_add(1)?)?;
                let mut span_degrees = try_vec(span_count)?;
                let mut span_curves = try_vec(span_count)?;
                let (start_vertex, end_vertex) = if upward {
                    for k in j..=j_end {
                        let (pa, pb) = to_f64_pair(ui, self.v_grid_a.get(k)?)?;
                        knots_a.push(pa);
                        knots_b.push(pb);
                    }
                    for k in j..j_end {
                        let cell = self.cells_a.get(cell_i * nv + k)?;
                        span_degrees.push(cell.dv);
                        let edge_hom = exact_cell_edge_hom(cell, side, true)?;
                        span_curves.push(exact_edge_to_span_curve(&edge_hom)?);
                    }
                    (norm_vtx(i, j), norm_vtx(i, j_end))
                } else {
                    for k in (j..=j_end).rev() {
                        let (pa, pb) = to_f64_pair(ui, self.v_grid_a.get(k)?)?;
                        knots_a.push(pa);
                        knots_b.push(pb);
                    }
                    for k in (j..j_end).rev() {
                        let cell = self.cells_a.get(cell_i * nv + k)?;
                        span_degrees.push(cell.dv);
                        let edge_hom = exact_cell_edge_hom(cell, side, false)?;
                        span_curves.push(exact_edge_to_span_curve(&edge_hom)?);
                    }
                    (norm_vtx(i, j_end), norm_vtx(i, j))
                };
                out.push(ExactBoundarySegment {
                    knots_a,
                    knots_b,
                    span_degrees,
                    span_curves,
                    start_vertex,
                    end_vertex,
                    grid_dir: if upward { 1 } else { 3 },
                    exact_collapsed: collapsed0,
                });
                j = j_end;
            }
        }
        Some(out)
    }

    /// Independently verifies inside `ExactRat` on the untouched original control nets of BOTH
    /// `A` (`self.pieces_a`) and `B` (`self.pieces_b`) that `(ua, va)` and `(ub, vb)` lie
    /// strictly inside exact pieces and BOTH evaluate within `axis_tol[k]` per axis and
    /// `max_l2_err` in L2 norm of `p_out`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn verify_exact_uv_point(
        &self,
        p_out: [f64; 3],
        ua: f64,
        va: f64,
        ub: f64,
        vb: f64,
        axis_tol: [f64; 3],
        max_l2_err: f64,
    ) -> bool {
        let check = || -> Option<bool> {
            if !(p_out.iter().all(|x| x.is_finite())
                && axis_tol.iter().all(|&x| x.is_finite() && x >= 0.0)
                && max_l2_err.is_finite()
                && max_l2_err >= 0.0)
            {
                return Some(false);
            }
            let p_r = [
                ExactRat::from_f64(p_out[0])?,
                ExactRat::from_f64(p_out[1])?,
                ExactRat::from_f64(p_out[2])?,
            ];
            let tol_r = [
                ExactRat::from_f64(axis_tol[0])?,
                ExactRat::from_f64(axis_tol[1])?,
                ExactRat::from_f64(axis_tol[2])?,
            ];
            let l2_r = ExactRat::from_f64(max_l2_err)?;
            let l2_sq_r = l2_r.mul(&l2_r)?;
            let ua_r = ExactRat::from_f64(ua)?;
            let va_r = ExactRat::from_f64(va)?;
            let ub_r = ExactRat::from_f64(ub)?;
            let vb_r = ExactRat::from_f64(vb)?;
            let qa = eval_exact_pieces_strict(&self.pieces_a, &ua_r, &va_r)?;
            let qb = eval_exact_pieces_strict(&self.pieces_b, &ub_r, &vb_r)?;
            let close_ok = |q: &[ExactRat; 3]| -> Option<bool> {
                let mut sum_sq = ExactRat::zero();
                for ((qk, pk), tk) in q.iter().zip(&p_r).zip(&tol_r) {
                    let dk = qk.sub(pk)?.abs();
                    if dk.cmp_val(tk)? == Ordering::Greater {
                        return Some(false);
                    }
                    let sq = dk.mul(&dk)?;
                    sum_sq = sum_sq.add(&sq)?;
                }
                Some(sum_sq.cmp_val(&l2_sq_r)? != Ordering::Greater)
            };
            Some(close_ok(&qa)? && close_ok(&qb)?)
        };
        check().unwrap_or(false)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The extreme rays decide what testing every pair decides (#38058). Directions with
    /// coordinates in -1, 0, 1, so every cross product is an integer the intervals tell from 0
    /// exactly: over every set of a box and a direction against every two directions, in every
    /// order, the answer is that of the test of every pair written out here. The sets that span
    /// a half turn or more, hold 0 or an opposite direction are among them, and are refused.
    #[test]
    fn the_extreme_rays_decide_every_pair_of_directions() {
        let every_pair = |us: &[DirectionBox], vs: &[DirectionBox]| {
            let turns = |one: bool| {
                us.iter().all(|u| {
                    vs.iter().all(|v| {
                        let (lo, hi) = direction_cross(u, v);
                        if one {
                            lo > 0.0
                        } else {
                            hi < 0.0
                        }
                    })
                })
            };
            turns(true) || turns(false)
        };
        let work = ExactWork {
            left: core::cell::Cell::new(0),
            cancelled: &|| false,
            stopped: &|| false,
            direction_tests: &|_| {},
        };
        let units = [-1.0_f64, 0.0, 1.0];
        let rays: Vec<[f64; 2]> = units
            .iter()
            .flat_map(|&x| units.iter().map(move |&y| [x, y]))
            .collect();
        let spanned = |a: [f64; 2], b: [f64; 2]| -> DirectionBox {
            [
                (a[0].min(b[0]), a[0].max(b[0])),
                (a[1].min(b[1]), a[1].max(b[1])),
            ]
        };
        let (mut proved, mut refused) = (0, 0);
        for &a in &rays {
            for &b in &rays {
                for &c in &rays {
                    let us = [spanned(a, b), spanned(c, c)];
                    for &d in &rays {
                        for &e in &rays {
                            let vs = [spanned(d, d), spanned(e, e)];
                            let want = every_pair(&us, &vs);
                            assert_eq!(
                                all_pairs_turn_one_way(&us, &vs, &work),
                                want,
                                "{us:?} against {vs:?}"
                            );
                            assert_eq!(
                                all_pairs_turn_one_way(&vs, &us, &work),
                                want,
                                "{vs:?} against {us:?}"
                            );
                            if want {
                                proved += 1;
                            } else {
                                refused += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(proved > 0 && refused > 0);
    }

    /// A rational biquadratic piece with the poles `at(i, j)` and the weights `1 + i j / 8`.
    fn piece(at: impl Fn(u8, u8) -> [f64; 3]) -> ExactBezCell {
        let q = |x: f64| ExactRat::from_f64(x).unwrap();
        let pole = |i: u8, j: u8| {
            let ([x, y, z], w) = (at(i, j), 1.0 + f64::from(i * j) / 8.0);
            [q(x * w), q(y * w), q(z * w), q(w)]
        };
        ExactBezCell {
            u0: q(0.0),
            u1: q(1.0),
            v0: q(0.0),
            v1: q(1.0),
            du: 2,
            dv: 2,
            c: (0..3)
                .flat_map(|i| (0..3).map(move |j| (i, j)))
                .map(|(i, j)| pole(i, j))
                .collect(),
        }
    }

    /// Poles that are the other's times one factor make every coefficient of the product 0, and
    /// the product isn't worked out for them (#42833). With one pole moved it is, and isn't 0.
    #[test]
    fn a_product_of_the_same_poles_is_zero_without_working_it_out() {
        let bowl = |i: u8, j: u8| [f64::from(i), f64::from(j), f64::from(i * i + j) / 4.0];
        let looks = core::cell::Cell::new(0_u32);
        let count = || {
            looks.set(looks.get() + 1);
            false
        };
        let work = ExactWork {
            left: core::cell::Cell::new(0),
            cancelled: &|| false,
            stopped: &count,
            direction_tests: &|_| {},
        };
        let a = piece(bowl);
        for factor in [1.0, 3.0] {
            let factor = ExactRat::from_f64(factor).unwrap();
            let mut b = a.clone();
            for x in b.c.iter_mut().flatten() {
                *x = x.mul(&factor).unwrap();
            }
            looks.set(0);
            let diff = exact_cross_product_diff(&a, &b, &work).unwrap();
            assert!(diff.all_zero());
            assert_eq!((diff.du, diff.dv, diff.comp[2].len()), (4, 4, 25));
            assert_eq!(looks.get(), 9, "one look for each pole");
            b.c[4][2] = ExactRat::zero();
            looks.set(0);
            let diff = exact_cross_product_diff(&a, &b, &work).unwrap();
            assert!(!diff.all_zero());
            assert!(looks.get() > 27, "{} looks", looks.get());
        }
    }

    /// Whether two nets lie one to one over a plane comes out the same from rounded poles as from
    /// exact differences (#42833), for sheets that do, an arch and a sheet folded back over
    /// itself.
    #[test]
    fn rounded_directions_decide_a_projection_as_the_exact_ones_do() {
        let near = |i: u8, j: u8| [f64::from(i), f64::from(j), 0.1 * f64::from(i * j)];
        let next = |i: u8, j: u8| [f64::from(i) + 2.0, f64::from(j), 0.1 * f64::from(i + j)];
        let arch = |i: u8, j: u8| {
            let (x, z) = [(-1.0, 0.0), (0.0, 3.0), (1.0, 0.0)][usize::from(i)];
            [x, f64::from(j), z]
        };
        let folded = |i: u8, j: u8| [f64::from(2 * i - i * i), f64::from(j), f64::from(i)];
        let work = ExactWork::unlimited();
        let axis = |k: usize| {
            core::array::from_fn(|i| ExactRat::from_f64(if i == k { 1.0 } else { 0.0 }).unwrap())
        };
        let mut seen = [0; 2];
        for (a, b) in [
            (piece(near), piece(next)),
            (piece(arch), piece(arch)),
            (piece(folded), piece(near)),
        ] {
            let (a, b) = ([a], [b]);
            let rounded = PieceDirections::new(&a, &b, &work);
            let exact = PieceDirections {
                rounded: None,
                ..PieceDirections::new(&a, &b, &work)
            };
            for k in 0..3 {
                let one_to_one = pieces_univalent_exact_proj(&exact, &axis(k), k, &work);
                assert_eq!(
                    pieces_univalent_exact_proj(&rounded, &axis(k), k, &work),
                    one_to_one
                );
                seen[usize::from(one_to_one)] += 1;
            }
        }
        assert!(seen[0] > 0 && seen[1] > 0, "{seen:?}");
    }

    fn raw_probe_graph(du: usize, knots: &[f64], rows: &[(f64, f64)], w: f64) -> RawBSplineNet {
        RawBSplineNet {
            u_degree: du,
            v_degree: 1,
            u_count: rows.len(),
            v_count: 2,
            u_knots: knots.to_vec(),
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            poles: RawPoles::Homogeneous(
                rows.iter()
                    .flat_map(|&(x, z)| {
                        [0.0, 1.0]
                            .into_iter()
                            .map(move |y| [x * w, y * w, z * w, w])
                    })
                    .collect(),
            ),
            clip_domain: None,
        }
    }

    fn raw_probe_domain(r: &RawBSplineNet) -> [ExactRat; 4] {
        [
            r.u_knots[r.u_degree],
            r.u_knots[r.u_count],
            r.v_knots[r.v_degree],
            r.v_knots[r.v_count],
        ]
        .map(|x| ExactRat::from_f64(x).unwrap())
    }

    fn raw_probe(a: &RawBSplineNet, b: &RawBSplineNet, map: &ExactAffineMap) -> Option<bool> {
        raw_map_has_point_mismatch(
            a,
            b,
            map,
            &raw_probe_domain(a),
            &raw_probe_domain(b),
            MAX_RAW_WITNESS_KNOTS,
        )
    }

    #[test]
    fn raw_p8_point_disagrees_at_one_ulp_and_can_mark_a_partial_map() {
        let k = [0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0];
        let xs = [0.0, 0.25, 0.5, 0.75, 1.0];
        let a = raw_probe_graph(2, &k, &xs.map(|x| (x, 1.0)), 1.0);
        let b = raw_probe_graph(2, &k, &xs.map(|x| (x, 1.0 + f64::EPSILON)), 2.0);
        let id = ExactAffineMap::identity(false);
        assert_eq!(raw_probe(&a, &b, &id), Some(true));
        assert_eq!(raw_probe(&a, &a, &id), Some(false));
        let a = raw_probe_graph(1, &[0.0, 0.0, 1.0, 1.0], &[(0.0, 1.0), (1.0, 1.0)], 1.0);
        let b = raw_probe_graph(
            1,
            &[0.0, 0.0, 0.5, 1.0, 1.0],
            &[(0.0, 1.0), (0.5, 1.0), (1.0, 2.0)],
            1.0,
        );
        // This says the map cannot qualify as full. It does not deny the
        // genuine identical left half, which a deferred exact replay keeps.
        assert_eq!(raw_probe(&a, &b, &id), Some(true));
    }

    #[test]
    fn raw_p8_witness_uses_one_off_knot_probe_when_regular_probes_are_unavailable() {
        let k = [0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0];
        let xs = [0.0, 0.25, 0.5, 0.75, 1.0];
        let a = raw_probe_graph(1, &k, &xs.map(|x| (x, 1.0)), 1.0);
        let b = raw_probe_graph(
            1,
            &k,
            &xs.map(|x| (x, if x == 0.0 { 2.0 } else { 1.0 })),
            2.0,
        );
        let map = ExactAffineMap::identity(false);
        let knots = f64_slice_to_exact(&k).unwrap();
        for u in [0.25, 0.5, 0.75] {
            assert!(raw_basis_at(&knots, 1, xs.len(), &ExactRat::from_f64(u).unwrap()).is_none());
        }
        // Only the first span differs: at u=1/8 the heights are 1 and 3/2.
        // Equality at the fallback is still not a positive identity proof.
        assert_eq!(raw_probe(&a, &b, &map), Some(true));
        assert_eq!(raw_probe(&a, &a, &map), Some(false));
    }

    #[test]
    fn exact_clamped_corner_limits_only_disprove_corresponding_maps() {
        let k = [0.0, 0.0, 1.0, 1.0];
        let domain = [0.0, 1.0, 0.0, 1.0];
        let a = raw_probe_graph(1, &k, &[(0.0, 1.0), (1.0, 2.0)], 1.0);
        let ac = clamped_corner_intervals(&a, domain).unwrap();
        for swap in [false, true] {
            for flip_u in [false, true] {
                for flip_v in [false, true] {
                    let mut b = a.clone();
                    let RawPoles::Homogeneous(source) = &a.poles else {
                        unreachable!();
                    };
                    let RawPoles::Homogeneous(target) = &mut b.poles else {
                        unreachable!();
                    };
                    // Move the input corners to their independently computed target
                    // locations, with an extreme but exactly proportional weight gauge.
                    let gauge = crate::math::det::powi(2.0, -600);
                    for u in 0..2 {
                        for v in 0..2 {
                            let x = if flip_u { 1 - u } else { u };
                            let y = if flip_v { 1 - v } else { v };
                            let row = if swap { y } else { x };
                            let col = if swap { x } else { y };
                            target[row * 2 + col] = source[u * 2 + v].map(|p| p * gauge);
                        }
                    }
                    let shifted = [2.0, 5.0, -3.0, 0.0];
                    b.u_knots = k.map(|x| 2.0 + 3.0 * x).to_vec();
                    b.v_knots = k.map(|x| -3.0 + 3.0 * x).to_vec();
                    let bc = clamped_corner_intervals(&b, shifted).unwrap();
                    assert!(!dihedral_corner_mismatch(&ac, &bc, swap, flip_u, flip_v));
                    assert!(dihedral_corner_mismatch(&ac, &bc, swap, !flip_u, flip_v));
                    b.clip_domain = Some([2.5, 5.0, -3.0, 0.0]);
                    assert!(clamped_corner_intervals(&b, shifted).is_none());
                }
            }
        }
        assert!(clamped_corner_intervals(&a, [0.125, 1.0, 0.0, 1.0]).is_none());
        let zero_end_span = raw_probe_graph(
            1,
            &[0.0, 0.0, 0.0, 1.0, 1.0],
            &[(0.0, 0.0), (0.0, 1.0), (1.0, 2.0)],
            1.0,
        );
        assert!(clamped_corner_intervals(&zero_end_span, domain).is_none());
    }

    #[test]
    fn raw_p8_dihedral_interval_refuses_a_gap_without_changing_exact_matches() {
        let k = [0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0];
        let xs = [0.0, 0.25, 0.5, 0.75, 1.0];
        let a = raw_probe_graph(1, &k, &xs.map(|x| (x, 1.0)), 1.0);
        let b = raw_probe_graph(
            1,
            &k,
            &xs.map(|x| (x, if x == 0.0 { 2.0 } else { 1.0 })),
            2.0,
        );
        assert!(raw_dihedral_fp_mismatch(
            &a,
            &b,
            false,
            false,
            false,
            MAX_RAW_WITNESS_KNOTS
        ));
        let same = raw_probe_graph(1, &k, &xs.map(|x| (x, 1.0)), 1.0e-200);
        assert!(!raw_dihedral_fp_mismatch(
            &a,
            &same,
            false,
            false,
            false,
            MAX_RAW_WITNESS_KNOTS
        ));
        let mut reverse = raw_probe_graph(1, &k, &xs.map(|x| (1.0 - x, 1.0)), 4.0);
        reverse.u_knots = k.map(|u| u * 3.0 + 2.0).to_vec();
        assert!(!raw_dihedral_fp_mismatch(
            &a,
            &reverse,
            false,
            true,
            false,
            MAX_RAW_WITNESS_KNOTS
        ));
        assert!(raw_dihedral_fp_mismatch(
            &a,
            &reverse,
            false,
            false,
            false,
            MAX_RAW_WITNESS_KNOTS
        ));
    }

    #[test]
    fn raw_p8_witness_nonuniform_rational_point_has_independent_exact_value() {
        let mut a = raw_probe_graph(1, &[0.0, 0.0, 1.0, 1.0], &[(0.0, 1.0), (1.0, 2.0)], 1.0);
        // Euclidean u=0 row has w=1; u=1 row has w=2.
        a.poles = RawPoles::Homogeneous(vec![
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 1.0, 1.0, 1.0],
            [2.0, 0.0, 4.0, 2.0],
            [2.0, 2.0, 4.0, 2.0],
        ]);
        let mut b = a.clone();
        b.u_knots = vec![2.0, 2.0, 5.0, 5.0];
        b.v_knots = vec![3.0, 3.0, 7.0, 7.0];
        let map = ExactAffineMap::dihedral_domain(
            &raw_probe_domain(&a),
            &raw_probe_domain(&b),
            false,
            false,
            false,
        )
        .unwrap();
        assert_eq!(raw_probe(&a, &b, &map), Some(false));
        let half = ExactRat::from_f64(0.5).unwrap();
        let (s, t) = map.apply_pair(&half, &half).unwrap();
        assert_eq!(
            (s.clone(), t.clone()),
            (
                ExactRat::from_f64(3.5).unwrap(),
                ExactRat::from_f64(5.0).unwrap()
            )
        );
        // At the tensor midpoint H is simply the average of the four listed
        // homogeneous poles: Cartesian x=2/3, y=1/2, z=5/3.
        let expected = [1.0, 0.75, 2.5, 1.5].map(|x| ExactRat::from_f64(x).unwrap());
        for (net, u, v) in [(&a, &half, &half), (&b, &s, &t)] {
            let ku = f64_slice_to_exact(&net.u_knots).unwrap();
            let kv = f64_slice_to_exact(&net.v_knots).unwrap();
            assert_eq!(
                eval_raw_homogeneous(net, &ku, &kv, u, v),
                Some(expected.clone())
            );
        }
    }

    /// Doot Round 7h #2: degree-1 exact homogeneous edge `[(0, 0, 0, 1), (w * R, 0, 0, w)]`
    /// with `w = 1/2 + 2^-100` and `R = 2^-1040`. In `f64`, `w` rounds to `1/2` and `w * R`
    /// rounds to `R / 2` so projected control-point errors are zero, yet the exact and rounded
    /// rational curves differ at `s = 1/2`. Multiplying the exact weight-error factor by the
    /// exact L1 radius INSIDE `ExactRat` before upward conversion guarantees `conv_err > 0.0`
    /// (never underflowing `(2^-100) * (2^-1040)` to `0.0`).
    #[test]
    fn weight_error_product_underflow_never_reports_zero_conv_err() {
        let half = ExactRat::from_f64(0.5).unwrap();
        let eps_w = ExactRat::from_f64(crate::math::det::powi(2.0, -100)).unwrap();
        let w = half.add(&eps_w).unwrap();
        let r = ExactRat::from_f64(f64::from_bits(1u64 << 34)).unwrap(); // 2^-1040 (subnormal)
        let wr = w.mul(&r).unwrap();
        let edge = [
            [
                ExactRat::zero(),
                ExactRat::zero(),
                ExactRat::zero(),
                ExactRat::one(),
            ],
            [wr, ExactRat::zero(), ExactRat::zero(), w],
        ];
        let span = exact_edge_to_span_curve(&edge).expect("span curve conversion must succeed");
        assert!(
            span.conv_err > 0.0 && span.conv_err.is_finite(),
            "positive weight-error product 2^-100 * 2^-1040 must NOT underflow conv_err to 0.0 (got {})",
            span.conv_err
        );
    }
}
