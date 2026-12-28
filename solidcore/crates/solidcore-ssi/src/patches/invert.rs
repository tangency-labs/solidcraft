//! A patch ready to have points of its surface inverted onto it: the
//! parameters of a point, found by Newton on the right Bézier piece, free to
//! run past the patch's boundary where the exact surface goes on. The piece
//! comes from a hint (the previous point along a curve) or, failing that, from
//! `ImplicitCAM`'s certified closest point.

pub(crate) use solidcore::geom::expansion::two_product as two_prod_exact;
use solidcore::geom::expansion::two_sum as two_sum_inv;
use solidcore::geom::krawczyk::contraction_matrix;
#[cfg(test)]
use solidcore::math::det;

use crate::patches::geom3::V3 as Exact3;
use crate::patches::surface3::{NurbsSurf, Surf};

use crate::patches::patch::Patch;
use crate::patches::piece::{
    add_dn, add_up, box_of, boxes_apart, cross, div_dn, div_up, dot, mul_dn, mul_up, next_up_1ulp,
    norm, scale, sub, sub_dn, sub_up, Bounds3, HIvl, Piece, H, V3,
};
use crate::patches::small::{solve_regularized, System};
use crate::patches::Error;

mod carriers;
mod slice4d;
pub use carriers::{BoundaryCarriers, EdgeCarrier, PlaneCarrier};
pub use slice4d::certify_surface_pair_slice_4d;

/// A knot rectangle: [u0, u1] x [v0, v1].
type Rect = (f64, f64, f64, f64);

/// A rational Bézier patch cover with exact-domain inverse checks.
pub struct Side {
    /// Identity of the source patch.
    pub(crate) index: usize,
    pieces: Vec<Piece>,
    nurbs: NurbsSurf,
    /// Optional analytic description.
    pub(crate) analytic: Option<Surf>,
    /// `[u_min, u_max, v_min, v_max]`.
    pub(crate) domain: [f64; 4],
    /// Whether the patch closes on itself in u and in v (a seam).
    pub(crate) closed: [bool; 2],
    /// Which of the four domain edges (u=u0, u=u1, v=v0, v=v1) are collapsed to a single point.
    collapsed: [bool; 4],
    /// Whether all adjacent pieces across interior knots meet with exact projective
    /// equality (`edges_exact_equal`), and the maximum 3D seam jump across closed
    /// periodic `u` and `v` seams (`0.0` when exact, `f64::INFINITY` if discontinuous).
    interior_exact: bool,
    u_seam_jump: f64,
    v_seam_jump: f64,
    /// The patch's size, for the inversion's own check.
    pub(crate) size: f64,
}

impl Side {
    /// Construct an inversion certificate context from the authoritative
    /// Cartesian patch and its own homogeneous extraction enclosures.
    pub fn from_patch(patch: &Patch, index: usize) -> Result<Self, Error> {
        Self::with_hom_pieces(patch, index, patch.bezier_pieces(index)?, None)
    }

    pub(crate) fn with_pieces(
        patch: &Patch,
        index: usize,
        pieces: Vec<Piece>,
    ) -> Result<Self, Error> {
        Self::make_with_pieces(patch, index, pieces, None, false)
    }

    /// The patch, with its Bézier pieces and optional authoritative homogeneous
    /// control net + interval enclosures (used by `global_surface_intersect` to
    /// avoid `c / w` rounding when certifying collapsed edges and periodic seams).
    pub(crate) fn with_hom_pieces(
        patch: &Patch,
        index: usize,
        pieces: Vec<Piece>,
        hom_net: Option<(&[H], &[HIvl])>,
    ) -> Result<Self, Error> {
        Self::make_with_pieces(patch, index, pieces, hom_net, true)
    }

    fn make_with_pieces(
        patch: &Patch,
        index: usize,
        pieces: Vec<Piece>,
        hom_net: Option<(&[H], &[HIvl])>,
        certify: bool,
    ) -> Result<Self, Error> {
        if pieces.is_empty() {
            return Err(Error::BadPatch(format!("patch {index} has no pieces")));
        }
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for piece in &pieces {
            let (b_lo, b_hi) = piece.bounds().split_at(3);
            for ((l, h), (&bl, &bh)) in lo.iter_mut().zip(&mut hi).zip(b_lo.iter().zip(b_hi)) {
                *l = l.min(bl);
                *h = h.max(bh);
            }
        }
        let size = norm(sub(hi, lo)).max(f64::MIN_POSITIVE);
        let domain = patch.domain().ok_or_else(|| {
            Error::BadPatch(format!(
                "patch {index}: its knots are too few for its poles"
            ))
        })?;
        let closed = patch.closed();
        let (collapsed, interior_exact, u_seam_jump, v_seam_jump) = if certify {
            let collapsed = detect_collapsed_edges(patch, &pieces, domain, hom_net);
            let (cont, uj, vj) =
                check_pieces_continuity(patch, &pieces, domain, closed, size, hom_net);
            (collapsed, cont, uj, vj)
        } else {
            ([false; 4], false, f64::INFINITY, f64::INFINITY)
        };
        Ok(Side {
            index,
            pieces,
            nurbs: patch.nurbs()?,
            analytic: patch.analytic.clone(),
            domain,
            closed,
            collapsed,
            interior_exact,
            u_seam_jump,
            v_seam_jump,
            size,
        })
    }

    /// The point at patch parameters (u, v), and the normal Su × Sv there.
    pub fn at(&self, u: f64, v: f64) -> (V3, V3) {
        let Some(piece) = self.piece_at(u, v) else {
            return ([f64::NAN; 3], [f64::NAN; 3]);
        };
        let e = piece.evaluate(
            (u - piece.u0) / (piece.u1 - piece.u0),
            (v - piece.v0) / (piece.v1 - piece.v0),
        );
        (e.point, cross(e.ds, e.dt))
    }

    /// The index of the piece holding `(u, v)` clamped to the domain, else 0.
    fn piece_idx_at(&self, u: f64, v: f64) -> Option<usize> {
        let d = self.domain;
        let (u, v) = (u.clamp(d[0], d[1]), v.clamp(d[2], d[3]));
        self.pieces
            .iter()
            .position(|p| p.u0 <= u && u <= p.u1 && p.v0 <= v && v <= p.v1)
            .or_else(|| (!self.pieces.is_empty()).then_some(0))
    }

    /// The piece holding (u, v) clamped to the domain, else the first piece
    /// (there is always one).
    fn piece_at(&self, u: f64, v: f64) -> Option<&Piece> {
        let idx = self.piece_idx_at(u, v)?;
        self.pieces.get(idx)
    }

    /// Gauss-Newton for p from (u, v): the parameters it converges to, and
    /// whether they reproduce p (to 1e-9 of the patch). Newton runs on one
    /// piece and may leave it; inside the domain that is the piece's extension,
    /// not its neighbour, and a rational arc's extension parameterizes its
    /// circle differently, so (u, v) would name another point of the patch
    /// (4.5e-4 off near a sphere's pole, ssi-corpus `c1_sphere_cyl_two_loops`).
    /// It is run again on the piece holding where it landed until the two
    /// agree; only past the domain does it run on the last piece's extension.
    fn newton_from(&self, p: V3, u: f64, v: f64) -> Option<((f64, f64), bool)> {
        let (mut u, mut v) = (u, v);
        let mut result = None;
        for _ in 0..4 {
            let (uv, reproduces, piece) = self.newton_on(p, u, v)?;
            result = Some((uv, reproduces));
            let d = self.domain;
            let in_domain = (d[0]..=d[1]).contains(&uv.0) && (d[2]..=d[3]).contains(&uv.1);
            let slack = 1e-12;
            let in_piece = uv.0 >= piece.0 - slack
                && uv.0 <= piece.1 + slack
                && uv.1 >= piece.2 - slack
                && uv.1 <= piece.3 + slack;
            if !in_domain || in_piece {
                break;
            }
            (u, v) = uv;
        }
        result
    }

    /// Gauss-Newton for p on the piece holding (u, v), with that piece's knot rectangle.
    fn newton_on(&self, p: V3, u: f64, v: f64) -> Option<((f64, f64), bool, Rect)> {
        let piece = self.piece_at(u, v)?;
        let (du, dv) = (piece.u1 - piece.u0, piece.v1 - piece.v0);
        let (mut s, mut t) = ((u - piece.u0) / du, (v - piece.v0) / dv);
        for _ in 0..40 {
            let e = piece.evaluate(s, t);
            let damping = 1e-24 * (dot(e.ds, e.ds) + dot(e.dt, e.dt));
            let step = solve_regularized(&System::columns2(e.ds, e.dt, sub(p, e.point)), damping)?;
            (s, t) = (s + step[0], t + step[1]);
            if !(s.is_finite() && t.is_finite()) || s.abs() > 3.0 || t.abs() > 3.0 {
                return None;
            }
            if step[0].abs().max(step[1].abs()) < 1e-15 {
                break;
            }
        }
        let reproduces = norm(sub(piece.evaluate(s, t).point, p)) <= 1e-9 * self.size;
        Some((
            (piece.u0 + s * du, piece.v0 + t * dv),
            reproduces,
            (piece.u0, piece.u1, piece.v0, piece.v1),
        ))
    }

    /// The parameters of a point of the patch's surface: Newton from `hint` when
    /// that reproduces the point, else from the certified closest point.
    pub fn invert(&self, p: V3, hint: Option<(f64, f64)>) -> Option<(f64, f64)> {
        if let Some((u, v)) = hint {
            if let Some((uv, true)) = self.newton_from(p, u, v) {
                return Some(uv);
            }
        }
        let hit = self
            .nurbs
            .closest(Exact3::new(p[0], p[1], p[2]), f64::INFINITY)?;
        // Newton from the certified hit runs on past the boundary where it must.
        // Where it does not reproduce the point the parameters are unknown: not
        // the hit's, which a point outside the patch has clamped to its boundary,
        // and which would read as inside it (spurious curves on two overlapping
        // sphere patches, ssi-corpus c6_spheres_overlap).
        match self.newton_from(p, hit.u, hit.v) {
            Some((uv, true)) => Some(uv),
            _ => None,
        }
    }

    /// `invert` along a curve, warm-started from the previous point's
    /// parameters. A warm start runs on past a closed patch's seam (longitude
    /// 360.1 on a sphere whose seam the curve crosses, ssi-corpus
    /// `c9n_many_spans_plane_sphere`), where the point is outside by its
    /// parameters and inside the patch: the certified search finds the chart
    /// on the seam's other side. Only a closed patch has such a seam.
    pub fn place(&self, p: V3, hint: Option<(f64, f64)>) -> Option<(f64, f64)> {
        let uv = self.invert(p, hint)?;
        if hint.is_some() && self.closed.iter().any(|&c| c) && self.margin(uv, 0.0) < 0.0 {
            if let Some(fresh) = self.invert(p, None) {
                if self.margin(fresh, 0.0) > self.margin(uv, 0.0) {
                    return Some(fresh);
                }
            }
        }
        Some(uv)
    }

    /// Parameters a little outside the domain clamped into it, when the
    /// clamped ones name the same point p (to the inversion's own 1e-9 of the
    /// patch): on a collapsed edge any u names the pole.
    pub fn clamped(&self, p: V3, (u, v): (f64, f64)) -> Option<(f64, f64)> {
        let d = self.domain;
        let uv = (u.clamp(d[0], d[1]), v.clamp(d[2], d[3]));
        (norm(sub(self.at(uv.0, uv.1).0, p)) <= 1e-9 * self.size).then_some(uv)
    }

    /// Conditional outward upper bound on the normalized domain-margin error of an
    /// inverted `(u, v)` for exact 3D surface point `p` (`p_err = 0.0`).
    ///
    /// **Conditional semantics:** proves only that *if* a point `q_true = P_B(u_true, v_true)`
    /// in `self.domain` lies within `B_∞(p, 0.0)`, then `|m(u_true, v_true) - m(u, v)| <= err`.
    /// Callers MUST NOT certify `Inside` without a separate constructive incidence witness
    /// (here, the four-parameter surface-incidence slice).
    #[cfg(test)]
    pub fn conditional_margin_err(&self, p: V3, uv: (f64, f64)) -> Option<f64> {
        self.conditional_margin_err_with_tol(p, uv, 0.0)
    }

    /// Conditional outward upper bound on the normalized domain-margin error of an
    /// inverted `(u, v)` under an independently certified 3D point-position error
    /// bound `p_err >= 0` (`||p_true - p||_∞ <= p_err`, NEVER computed from `||P(u, v) - p||`):
    /// 1. anisotropic 2D projected Krawczyk contraction over `[s ± rad_s] × [t ± rad_t]`
    ///    using genuine bit-exact directed interval arithmetic,
    /// 2. necessary 3D/normal rejection filter (MVT + subdivided Bernstein box/normal
    ///    separation over `P(B)` vs `B_∞(p, p_err)` — may reject off-surface queries,
    ///    NEVER establishes 3D hit existence), and
    /// 3. global same-branch uniqueness across all pieces of `self`, proving that *if*
    ///    any `q_true ∈ P_B(self.domain) ∩ B_∞(p, p_err)` exists, its open margin satisfies
    ///    `|m(q_true) - m(u, v)| <= err`.
    ///
    /// Callers may infer `Outside` directly when `m < -err` (contradicting `m(q_true) >= 0`),
    /// but MUST supply a separate true-incidence / branch existence witness before certifying
    /// `Inside` when `m > err`.
    pub fn conditional_margin_err_with_tol(
        &self,
        p: V3,
        (u, v): (f64, f64),
        p_err: f64,
    ) -> Option<f64> {
        let (err_u, err_v) =
            self.conditional_axis_margin_err_on_hull(&[p], (u, v), p_err, false)?;
        let eu = if self.closed[0] { 0.0 } else { err_u };
        let ev = if self.closed[1] { 0.0 } else { err_v };
        Some(eu.max(ev))
    }

    /// Conditional per-axis outward upper bounds `(err_u, err_v)` on the normalized
    /// domain-parameter error `|u_true - u| / su <= err_u` and `|v_true - v| / sv <= err_v`
    /// for ANY true point `p_true ∈ conv(pts) ⊕ B_∞(0, pad)` (`pad >= 0`):
    /// 1. Projects every hull vertex `pt ∈ pts` directly through `c_inv * Q^T` (preserving
    ///    exact anisotropy so tangential uncertainty along one axis never inflates the
    ///    transverse axis's margin error — essential along cubic tangencies like
    ///    `y23_t2_ex1_tangent_line`),
    /// 2. Contracts an anisotropic 2D projected Krawczyk box `B = [s ± rad_s] × [t ± rad_t]`
    ///    using genuine bit-exact directed interval arithmetic,
    /// 3. Applies the necessary normal + subdivided Bernstein box/slab rejection filter
    ///    (may reject off-surface queries; NEVER establishes 3D hit existence), and
    /// 4. Proves global same-branch uniqueness across all pieces of `self` against
    ///    `conv(pts) ⊕ B_∞(0, pad)`.
    ///
    /// When `clip_active` is `true`, BOTH `u` and `v` are treated as active margin axes
    /// even if `self.closed[axis]` is `true` (because `trace_local` clips closed axes to
    /// sub-piece intervals). Callers MUST still supply a separate constructive existence
    /// witness before certifying `Inside`.
    pub(crate) fn conditional_axis_margin_err_on_hull(
        &self,
        pts: &[V3],
        (u, v): (f64, f64),
        pad: f64,
        clip_active: bool,
    ) -> Option<(f64, f64)> {
        if pts.is_empty()
            || !(pad.is_finite() && pad >= 0.0)
            || !pts.iter().all(|pt| pt.iter().all(|x| x.is_finite()))
        {
            return None;
        }
        let piece_idx = self.piece_idx_at(u, v)?;
        let piece = self.pieces.get(piece_idx)?;
        let (du, dv) = (piece.u1 - piece.u0, piece.v1 - piece.v0);
        let d = self.domain;
        let (su, sv) = (d[1] - d[0], d[3] - d[2]);
        if !(du > 0.0
            && dv > 0.0
            && su > 0.0
            && sv > 0.0
            && du.is_finite()
            && dv.is_finite()
            && su.is_finite()
            && sv.is_finite())
        {
            return None;
        }
        let s = (u - piece.u0) / du;
        let t = (v - piece.v0) / dv;
        if !(s.is_finite() && t.is_finite()) {
            return None;
        }
        let e = piece.evaluate(s, t);
        if !(e.point.iter().all(|x| x.is_finite())
            && e.ds.iter().all(|x| x.is_finite())
            && e.dt.iter().all(|x| x.is_finite()))
        {
            return None;
        }
        let p_ivl = piece.eval_ivl(s, t)?;
        let (q1, q2, c_inv) = proj_chart_inverse(e.ds, e.dt)?;
        let n_raw = cross(q1, q2);
        let n_len = norm(n_raw);
        if !(n_len > 0.5 && n_len.is_finite()) {
            return None;
        }
        let n = scale(n_raw, 1.0 / n_len);

        // Affine hull evaluation over every vertex `pt ∈ pts` padded by `± pad`:
        // preserves exact correlation between `q1` and `q2` projections of `sub_p`.
        let mut r0_s = 0.0_f64;
        let mut r0_t = 0.0_f64;
        let mut n_f0 = (f64::INFINITY, f64::NEG_INFINITY);
        let mut pos_scale = self.size;
        for &pt in pts {
            for &x in &pt {
                pos_scale = pos_scale.max(x.abs());
            }
            let mut diff_k = [(0.0, 0.0); 3];
            for (slot, (&(lo, hi), &pk)) in diff_k.iter_mut().zip(p_ivl.iter().zip(&pt)) {
                let (dl, el) = two_sum_inv(lo, -pk);
                let (dh, eh) = two_sum_inv(hi, -pk);
                *slot = (
                    sub_dn(sub_dn(dl, el.abs()), pad),
                    add_up(add_up(dh, eh.abs()), pad),
                );
            }
            let f0_k = dot_ivl_inv(q1, diff_k);
            let f1_k = dot_ivl_inv(q2, diff_k);
            let cf0_k = add_ivl_inv(
                scale_ivl_inv(c_inv[0][0], f0_k),
                scale_ivl_inv(c_inv[0][1], f1_k),
            );
            let cf1_k = add_ivl_inv(
                scale_ivl_inv(c_inv[1][0], f0_k),
                scale_ivl_inv(c_inv[1][1], f1_k),
            );
            r0_s = r0_s.max(max_abs_ivl_inv(cf0_k));
            r0_t = r0_t.max(max_abs_ivl_inv(cf1_k));
            let nf_k = dot_ivl_inv(n, diff_k);
            n_f0 = (n_f0.0.min(nf_k.0), n_f0.1.max(nf_k.1));
        }
        pos_scale = pos_scale.max(f64::MIN_POSITIVE);
        if !(r0_s.is_finite() && r0_t.is_finite() && n_f0.0.is_finite() && n_f0.1.is_finite()) {
            return None;
        }

        // Weighted anisotropic Krawczyk contraction on `B = [s ± rad_s] × [t ± rad_t]`
        // (with one adaptive cross-coupling refinement step before falling back to
        // isotropic radii, keeping a tangential `rad_s` from inflating transverse `rad_t`).
        let mut certified: Option<(f64, f64, Bounds3, Bounds3)> = None;
        let try_box = |rad_s: f64, rad_t: f64| -> Option<(bool, f64, f64, Bounds3, Bounds3)> {
            if !(rad_s.is_finite() && rad_t.is_finite() && rad_s <= 0.05 && rad_t <= 0.05) {
                return None;
            }
            let (ds_bnd, dt_bnd) = piece.deriv_bounds_on(
                sub_dn(s, rad_s),
                add_up(s, rad_s),
                sub_dn(t, rad_t),
                add_up(t, rad_t),
            )?;
            let m_mat = proj_krawczyk_matrix(q1, q2, c_inv, ds_bnd, dt_bnd)?;
            let step_s = add_up(mul_up(m_mat[0][0], rad_s), mul_up(m_mat[0][1], rad_t));
            let step_t = add_up(mul_up(m_mat[1][0], rad_s), mul_up(m_mat[1][1], rad_t));
            let ok = step_s < mul_dn(0.5, rad_s)
                && step_t < mul_dn(0.5, rad_t)
                && add_up(r0_s, step_s) < rad_s
                && add_up(r0_t, step_t) < rad_t;
            Some((ok, step_s, step_t, ds_bnd, dt_bnd))
        };
        let r0_iso = r0_s.max(r0_t);
        let candidates: [(f64, f64); 4] = [
            (
                mul_up(1.5, r0_s).max(f64::EPSILON),
                mul_up(1.5, r0_t).max(f64::EPSILON),
            ),
            (
                mul_up(4.0, r0_s).max(f64::EPSILON),
                mul_up(4.0, r0_t).max(f64::EPSILON),
            ),
            (
                mul_up(1.5, r0_iso).max(f64::EPSILON),
                mul_up(1.5, r0_iso).max(f64::EPSILON),
            ),
            (
                mul_up(4.0, r0_iso).max(f64::EPSILON),
                mul_up(4.0, r0_iso).max(f64::EPSILON),
            ),
        ];
        for (rad_s, rad_t) in candidates {
            if let Some((ok, step_s, step_t, ds_bnd, dt_bnd)) = try_box(rad_s, rad_t) {
                if ok {
                    certified = Some((rad_s, rad_t, ds_bnd, dt_bnd));
                    break;
                }
                // Adaptive anisotropic cross-coupling step (e.g. `rad_s ~ 1e-5` coupling
                // quadratically into `step_t ~ 1e-10` when `r0_t ~ 1e-11`).
                let adj_s = rad_s.max(mul_up(4.0, add_up(r0_s, step_s)));
                let adj_t = rad_t.max(mul_up(4.0, add_up(r0_t, step_t)));
                if (adj_s != rad_s || adj_t != rad_t) && (adj_s < r0_iso || adj_t < r0_iso) {
                    if let Some((ok2, _, _, ds2, dt2)) = try_box(adj_s, adj_t) {
                        if ok2 {
                            certified = Some((adj_s, adj_t, ds2, dt2));
                            break;
                        }
                    }
                }
            }
        }
        let (rad_s, rad_t, ds_bnd, dt_bnd) = certified?;

        // Necessary 3D/normal rejection filter along `n = q1 × q2` (may reject
        // off-surface queries; NEVER establishes existence of a 3D hit).
        let n_ds = dot_ivl_inv(n, ds_bnd);
        let n_dt = dot_ivl_inv(n, dt_bnd);
        let normal_res_ivl = add_ivl_inv(
            n_f0,
            add_ivl_inv(
                mul_ivl_inv(n_ds, (-rad_s, rad_s)),
                mul_ivl_inv(n_dt, (-rad_t, rad_t)),
            ),
        );
        if !(normal_res_ivl.0 <= 0.0 && normal_res_ivl.1 >= 0.0) {
            return None;
        }
        // Tightened necessary Bernstein box/normal separation check over `B = [s ± rad_s] × [t ± rad_t]`:
        // rejects curved off-surface queries whose MVT normal interval falsely spans zero
        // (e.g. `P(s,t) = (s, t, 8192(s-1/2)^2)` at `p = (1/2, 1/2, -2e)`, `p_err = e`).
        if local_box_strictly_apart(
            piece,
            (
                sub_dn(s, rad_s),
                add_up(s, rad_s),
                sub_dn(t, rad_t),
                add_up(t, rad_t),
            ),
            pts,
            pad,
            n,
            pos_scale,
        ) {
            return None;
        }

        let active_u = !self.closed[0] || clip_active;
        let active_v = !self.closed[1] || clip_active;
        let err_u = if active_u {
            mul_up(rad_s, div_up(du, su))
        } else {
            0.0
        };
        let err_v = if active_v {
            mul_up(rad_t, div_up(dv, sv))
        } else {
            0.0
        };
        let sub_err_u = if active_u {
            div_up(
                two_sum_inv(u, -d[0])
                    .1
                    .abs()
                    .max(two_sum_inv(d[1], -u).1.abs()),
                su,
            )
        } else {
            0.0
        };
        let sub_err_v = if active_v {
            div_up(
                two_sum_inv(v, -d[2])
                    .1
                    .abs()
                    .max(two_sum_inv(d[3], -v).1.abs()),
                sv,
            )
        } else {
            0.0
        };
        let m_u = ((u - d[0]) / su).abs().min(((d[1] - u) / su).abs());
        let m_v = ((v - d[2]) / sv).abs().min(((d[3] - v) / sv).abs());
        let base_err_u = if active_u {
            add_up(err_u, add_up(sub_err_u, mul_up(4.0 * f64::EPSILON, m_u)))
        } else {
            0.0
        };
        let base_err_v = if active_v {
            add_up(err_v, add_up(sub_err_v, mul_up(4.0 * f64::EPSILON, m_v)))
        } else {
            0.0
        };
        if !(base_err_u.is_finite() && base_err_v.is_finite()) {
            return None;
        }

        // Global same-branch exclusion across all pieces of `self`: prove that no other
        // point `(u', v') ∈ self.domain` whose active axis coordinates differ from `(u, v)`
        // by more than `(err_u_tot, err_v_tot)` can lie in `conv(pts) ⊕ B_∞(0, pad)`.
        self.certify_same_branch_for_hull(
            piece_idx,
            (s, t),
            (u, v),
            (rad_s, rad_t),
            (base_err_u, base_err_v),
            (active_u, active_v),
            pts,
            pad,
            pos_scale,
            (q1, q2, n, c_inv),
        )
    }

    /// Returns the exact domain period along `axis` (`0` = `u`, `1` = `v`) ONLY when
    /// the surface is proved exact `C^0` continuous across every interior knot AND across
    /// the closed periodic seam (`seam_jump == 0.0`) with a bit-exact period span.
    fn can_wrap_axis(&self, axis: usize) -> Option<f64> {
        if !self.interior_exact {
            return None;
        }
        let (closed, jump, lo, hi) = if axis == 0 {
            (
                self.closed[0],
                self.u_seam_jump,
                self.domain[0],
                self.domain[1],
            )
        } else {
            (
                self.closed[1],
                self.v_seam_jump,
                self.domain[2],
                self.domain[3],
            )
        };
        if !closed || jump != 0.0 {
            return None;
        }
        let (span, err) = two_sum_inv(hi, -lo);
        (span > 0.0 && span.is_finite() && err == 0.0).then_some(span)
    }

    /// Whether exact ellipse clipping may use this patch's seam topology.
    ///
    /// Legacy inversion can treat sufficiently close edges as closed. That
    /// tolerance does not establish continuity or permit omitting an exit
    /// carrier in event-first clipping.
    pub fn eligible_for_certified_ellipse_clip(&self) -> bool {
        self.closed
            .iter()
            .enumerate()
            .all(|(axis, &closed)| !closed || self.can_wrap_axis(axis).is_some())
    }

    /// Normalizes a closed-axis domain seed `(u, v)` into `self.domain` (bounded loop).
    fn wrap_domain_uv(&self, mut u: f64, mut v: f64) -> (f64, f64) {
        let d = self.domain;
        if self.closed[0] {
            let su = d[1] - d[0];
            if su > 0.0 && su.is_finite() {
                for _ in 0..8 {
                    if u < d[0] {
                        u += su;
                    } else if u > d[1] {
                        u -= su;
                    } else {
                        break;
                    }
                }
            }
        }
        if self.closed[1] {
            let sv = d[3] - d[2];
            if sv > 0.0 && sv.is_finite() {
                for _ in 0..8 {
                    if v < d[2] {
                        v += sv;
                    } else if v > d[3] {
                        v -= sv;
                    } else {
                        break;
                    }
                }
            }
        }
        (u, v)
    }

    /// Helper: checks that a domain-coordinate box `[u_lo, u_hi] × [v_lo, v_hi]` stays
    /// strictly inside every non-coincident active open/clip boundary axis (and inside
    /// closed bounds on proved coincident boundary edges).
    fn domain_box_in_bounds(
        &self,
        (u_lo, u_hi): (f64, f64),
        (v_lo, v_hi): (f64, f64),
        clip: Option<[f64; 4]>,
        coincident_edges: [bool; 4],
    ) -> bool {
        if !(u_lo.is_finite()
            && u_hi.is_finite()
            && v_lo.is_finite()
            && v_hi.is_finite()
            && u_lo <= u_hi
            && v_lo <= v_hi)
        {
            return false;
        }
        let d = self.domain;
        let mut lims = [
            (!self.closed[0]).then_some(d[0]),
            (!self.closed[0]).then_some(d[1]),
            (!self.closed[1]).then_some(d[2]),
            (!self.closed[1]).then_some(d[3]),
        ];
        if let Some([cu0, cu1, cv0, cv1]) = clip {
            lims[0] = Some(lims[0].map_or(cu0, |v| v.max(cu0)));
            lims[1] = Some(lims[1].map_or(cu1, |v| v.min(cu1)));
            lims[2] = Some(lims[2].map_or(cv0, |v| v.max(cv0)));
            lims[3] = Some(lims[3].map_or(cv1, |v| v.min(cv1)));
        }
        let ok_edge = |e: usize, bound: Option<f64>| -> bool {
            let Some(lim) = bound else {
                return true;
            };
            let coinc = coincident_edges.get(e).copied().unwrap_or(false);
            match e {
                0 => {
                    if coinc {
                        u_lo >= lim
                    } else {
                        u_lo > lim
                    }
                }
                1 => {
                    if coinc {
                        u_hi <= lim
                    } else {
                        u_hi < lim
                    }
                }
                2 => {
                    if coinc {
                        v_lo >= lim
                    } else {
                        v_lo > lim
                    }
                }
                _ => {
                    if coinc {
                        v_hi <= lim
                    } else {
                        v_hi < lim
                    }
                }
            }
        };
        ok_edge(0, lims[0]) && ok_edge(1, lims[1]) && ok_edge(2, lims[2]) && ok_edge(3, lims[3])
    }

    /// Approximate `(P(u, v), ∂P/∂u, ∂P/∂v)` in domain coordinates `(u, v)` for Newton
    /// polishing and Krawczyk preconditioners (never trusted for certification bounds).
    fn eval_domain(&self, u: f64, v: f64) -> Option<(V3, V3, V3)> {
        let (uw, vw) = self.wrap_domain_uv(u, v);
        for pb in &self.pieces {
            let (du, dv) = (pb.u1 - pb.u0, pb.v1 - pb.v0);
            if !(du > 0.0 && dv > 0.0 && du.is_finite() && dv.is_finite()) {
                continue;
            }
            if uw >= pb.u0 && uw <= pb.u1 && vw >= pb.v0 && vw <= pb.v1 {
                let bu = ((uw - pb.u0) / du).clamp(0.0, 1.0);
                let bv = ((vw - pb.v0) / dv).clamp(0.0, 1.0);
                let e = pb.evaluate(bu, bv);
                let ju = scale(e.ds, 1.0 / du);
                let jv = scale(e.dt, 1.0 / dv);
                if e.point.iter().all(|x| x.is_finite())
                    && ju.iter().all(|x| x.is_finite())
                    && jv.iter().all(|x| x.is_finite())
                {
                    return Some((e.point, ju, jv));
                }
            }
        }
        None
    }

    /// Bit-exact outward-enclosed interval evaluation of `P(u, v)` at the exact real
    /// domain point `(u, v)` (including exact directed rounding of `(u - u0) / (u1 - u0)`
    /// via MVT on the owning piece, and exact zero-jump periodic shift when `can_wrap_axis`
    /// holds).
    fn eval_ivl_domain(&self, u: f64, v: f64) -> Option<Bounds3> {
        if !(u.is_finite() && v.is_finite()) {
            return None;
        }
        let d = self.domain;
        let uw = if u >= d[0] && u <= d[1] {
            (u, u)
        } else {
            let su = self.can_wrap_axis(0)?;
            if u < d[0] {
                let (lo, hi) = (add_dn(u, su), add_up(u, su));
                if !(lo >= d[0] && hi <= d[1]) {
                    return None;
                }
                (lo, hi)
            } else {
                let (lo, hi) = (sub_dn(u, su), sub_up(u, su));
                if !(lo >= d[0] && hi <= d[1]) {
                    return None;
                }
                (lo, hi)
            }
        };
        let vw = if v >= d[2] && v <= d[3] {
            (v, v)
        } else {
            let sv = self.can_wrap_axis(1)?;
            if v < d[2] {
                let (lo, hi) = (add_dn(v, sv), add_up(v, sv));
                if !(lo >= d[2] && hi <= d[3]) {
                    return None;
                }
                (lo, hi)
            } else {
                let (lo, hi) = (sub_dn(v, sv), sub_up(v, sv));
                if !(lo >= d[2] && hi <= d[3]) {
                    return None;
                }
                (lo, hi)
            }
        };
        for pb in &self.pieces {
            if !(uw.0 >= pb.u0 && uw.1 <= pb.u1 && vw.0 >= pb.v0 && vw.1 <= pb.v1) {
                continue;
            }
            let (bu_lo, _) = exact_local_param_ivl(uw.0, pb.u0, pb.u1)?;
            let (_, bu_hi) = exact_local_param_ivl(uw.1, pb.u0, pb.u1)?;
            let (bv_lo, _) = exact_local_param_ivl(vw.0, pb.v0, pb.v1)?;
            let (_, bv_hi) = exact_local_param_ivl(vw.1, pb.v0, pb.v1)?;
            let bu_mid = (0.5 * (bu_lo + bu_hi)).clamp(bu_lo, bu_hi);
            let bv_mid = (0.5 * (bv_lo + bv_hi)).clamp(bv_lo, bv_hi);
            let mut ivl = pb.eval_ivl(bu_mid, bv_mid)?;
            if bu_lo < bu_hi || bv_lo < bv_hi {
                let du_loc = sub_up(bu_mid, bu_lo).max(sub_up(bu_hi, bu_mid));
                let dv_loc = sub_up(bv_mid, bv_lo).max(sub_up(bv_hi, bv_mid));
                let (s0, s1) = if bu_lo < bu_hi {
                    (bu_lo, bu_hi)
                } else {
                    ((bu_mid - 1e-12).max(0.0), (bu_mid + 1e-12).min(1.0))
                };
                let (t0, t1) = if bv_lo < bv_hi {
                    (bv_lo, bv_hi)
                } else {
                    ((bv_mid - 1e-12).max(0.0), (bv_mid + 1e-12).min(1.0))
                };
                let (ds_b, dt_b) = pb.deriv_bounds_on(s0, s1, t0, t1)?;
                for ((slot, &ds_k), &dt_k) in ivl.iter_mut().zip(&ds_b).zip(&dt_b) {
                    let delta = add_ivl_inv(
                        mul_ivl_inv(ds_k, (-du_loc, du_loc)),
                        mul_ivl_inv(dt_k, (-dv_loc, dv_loc)),
                    );
                    *slot = add_ivl_inv(*slot, delta);
                }
            }
            if ivl
                .iter()
                .all(|&(lo, hi)| lo.is_finite() && hi.is_finite() && lo <= hi)
            {
                return Some(ivl);
            }
        }
        None
    }

    /// Outward Clarke generalized Jacobian enclosure `(∂P/∂u, ∂P/∂v)` over the entire
    /// domain box `[u_lo, u_hi] × [v_lo, v_hi]` (crossing interior knots ONLY when
    /// `self.interior_exact == true`, crossing periodic seams ONLY when `can_wrap_axis`
    /// proves zero seam jump and exact period, and certifying gap-free tiling via
    /// `subtract_rect` so piecewise-smooth FTC / Clarke Brouwer holds with zero jumps).
    fn deriv_bounds_domain(
        &self,
        u_lo: f64,
        u_hi: f64,
        v_lo: f64,
        v_hi: f64,
    ) -> Option<(Bounds3, Bounds3)> {
        if !(u_lo.is_finite()
            && u_hi.is_finite()
            && v_lo.is_finite()
            && v_hi.is_finite()
            && u_hi > u_lo
            && v_hi > v_lo)
        {
            return None;
        }
        let u_shifts_buf: [f64; 3];
        let u_shifts: &[f64] = if let Some(su) = self.can_wrap_axis(0) {
            u_shifts_buf = [0.0, -su, su];
            &u_shifts_buf
        } else {
            &[0.0]
        };
        let v_shifts_buf: [f64; 3];
        let v_shifts: &[f64] = if let Some(sv) = self.can_wrap_axis(1) {
            v_shifts_buf = [0.0, -sv, sv];
            &v_shifts_buf
        } else {
            &[0.0]
        };
        let mut uncovered: Vec<Rect> = vec![(u_lo, u_hi, v_lo, v_hi)];
        let mut overlap_count = 0usize;
        let mut ju_hull: Bounds3 = [(f64::INFINITY, f64::NEG_INFINITY); 3];
        let mut jv_hull: Bounds3 = [(f64::INFINITY, f64::NEG_INFINITY); 3];
        for pb in &self.pieces {
            let du_dn = sub_dn(pb.u1, pb.u0);
            let du_up = sub_up(pb.u1, pb.u0);
            let dv_dn = sub_dn(pb.v1, pb.v0);
            let dv_up = sub_up(pb.v1, pb.v0);
            if !(du_dn > 0.0 && du_up.is_finite() && dv_dn > 0.0 && dv_up.is_finite()) {
                return None;
            }
            let inv_du = (div_dn(1.0, du_up), div_up(1.0, du_dn));
            let inv_dv = (div_dn(1.0, dv_up), div_up(1.0, dv_dn));
            if !(inv_du.0 > 0.0 && inv_du.1.is_finite() && inv_dv.0 > 0.0 && inv_dv.1.is_finite()) {
                return None;
            }
            for &du_s in u_shifts {
                if du_s != 0.0
                    && (two_sum_inv(pb.u0, du_s).1 != 0.0 || two_sum_inv(pb.u1, du_s).1 != 0.0)
                {
                    continue;
                }
                let (pu0, pu1) = (pb.u0 + du_s, pb.u1 + du_s);
                for &dv_s in v_shifts {
                    if dv_s != 0.0
                        && (two_sum_inv(pb.v0, dv_s).1 != 0.0 || two_sum_inv(pb.v1, dv_s).1 != 0.0)
                    {
                        continue;
                    }
                    let (pv0, pv1) = (pb.v0 + dv_s, pb.v1 + dv_s);
                    let ou0 = u_lo.max(pu0);
                    let ou1 = u_hi.min(pu1);
                    let ov0 = v_lo.max(pv0);
                    let ov1 = v_hi.min(pv1);
                    if !(ou1 > ou0 && ov1 > ov0) {
                        continue;
                    }
                    overlap_count += 1;
                    if overlap_count > 1 && !self.interior_exact {
                        return None;
                    }
                    let (s0_raw, _) = exact_local_param_ivl(ou0, pu0, pu1)?;
                    let (_, s1_raw) = exact_local_param_ivl(ou1, pu0, pu1)?;
                    let (t0_raw, _) = exact_local_param_ivl(ov0, pv0, pv1)?;
                    let (_, t1_raw) = exact_local_param_ivl(ov1, pv0, pv1)?;
                    let (s0, s1) = if s1_raw > s0_raw {
                        (s0_raw, s1_raw)
                    } else {
                        ((s0_raw - 1e-12).max(0.0), (s1_raw + 1e-12).min(1.0))
                    };
                    let (t0, t1) = if t1_raw > t0_raw {
                        (t0_raw, t1_raw)
                    } else {
                        ((t0_raw - 1e-12).max(0.0), (t1_raw + 1e-12).min(1.0))
                    };
                    let (ds_b, dt_b) = pb.deriv_bounds_on(s0, s1, t0, t1)?;
                    for ((ju_slot, jv_slot), (&ds_k, &dt_k)) in ju_hull
                        .iter_mut()
                        .zip(&mut jv_hull)
                        .zip(ds_b.iter().zip(&dt_b))
                    {
                        let ju_k = mul_ivl_inv(inv_du, ds_k);
                        let jv_k = mul_ivl_inv(inv_dv, dt_k);
                        ju_slot.0 = ju_slot.0.min(ju_k.0);
                        ju_slot.1 = ju_slot.1.max(ju_k.1);
                        jv_slot.0 = jv_slot.0.min(jv_k.0);
                        jv_slot.1 = jv_slot.1.max(jv_k.1);
                    }
                    uncovered = subtract_rect(&uncovered, (ou0, ou1, ov0, ov1));
                }
            }
        }
        if overlap_count == 0 || !uncovered.is_empty() {
            return None;
        }
        let ok = ju_hull
            .iter()
            .chain(&jv_hull)
            .all(|&(lo, hi)| lo.is_finite() && hi.is_finite() && lo <= hi);
        ok.then_some((ju_hull, jv_hull))
    }

    /// Whether every parameter `(u', v')` in `[u0, u1] × [v0, v1]` is proved to
    /// satisfy `|u' - u| / su <= err_u` (when `active_u`) and `|v' - v| / sv <= err_v`
    /// (when `active_v`).
    #[allow(clippy::too_many_arguments)]
    fn box_axis_margins_within(
        &self,
        u0: f64,
        u1: f64,
        v0: f64,
        v1: f64,
        (u, v): (f64, f64),
        (err_u, err_v): (f64, f64),
        (active_u, active_v): (bool, bool),
    ) -> bool {
        let d = self.domain;
        let (su, sv) = (d[1] - d[0], d[3] - d[2]);
        if active_u {
            let du_max = sub_up(u, u0).max(sub_up(u1, u));
            if !(du_max.is_finite() && div_up(du_max, su) <= err_u) {
                return false;
            }
        }
        if active_v {
            let dv_max = sub_up(v, v0).max(sub_up(v1, v));
            if !(dv_max.is_finite() && div_up(dv_max, sv) <= err_v) {
                return false;
            }
        }
        true
    }

    /// Certifies global same-branch uniqueness for `conditional_axis_margin_err_on_hull`:
    /// 1. Constructs a convex unwrapped domain neighborhood `U_dom = [u ± h_u] × [v ± h_v]`
    ///    containing `[s ± rad_s] × [t ± rad_t]` on which `Q^T P` contracts with `ρ(M) < 0.95`
    ///    (across exact interior knots when `self.interior_exact`, and across closed periodic
    ///    seams only on inactive axes when `seam_jump <= 1e-12 * self.size`.
    ///    When a non-zero periodic seam jump is
    ///    crossed, propagates its exact 2×2 M-matrix FTC displacement bound per axis.
    /// 2. Proves every sub-box of every piece in `self.pieces` outside `U_dom` is either
    ///    strictly disjoint from `conv(pts) ⊕ B_∞(0, pad)` (via AABB + orthonormal frame
    ///    slabs `(q1, q2, n)` including sub-piece restriction roundoff) or satisfies
    ///    `box_axis_margins_within` within `(err_u_tot, err_v_tot)`.
    #[allow(clippy::too_many_arguments)]
    fn certify_same_branch_for_hull(
        &self,
        piece_idx: usize,

        (s, t): (f64, f64),
        (u, v): (f64, f64),
        (rad_s, rad_t): (f64, f64),
        (base_err_u, base_err_v): (f64, f64),
        (active_u, active_v): (bool, bool),
        pts: &[V3],
        pad: f64,
        pos_scale: f64,
        (q1, q2, n, c_inv_local): (V3, V3, V3, [[f64; 2]; 2]),
    ) -> Option<(f64, f64)> {
        type UniqDom = ([f64; 4], [[f64; 2]; 2], bool, bool);
        let piece = self.pieces.get(piece_idx)?;
        let (du, dv) = (piece.u1 - piece.u0, piece.v1 - piece.v0);
        let d = self.domain;
        let (su, sv) = (d[1] - d[0], d[3] - d[2]);
        let c_inv_norm = [
            [c_inv_local[0][0] * (du / su), c_inv_local[0][1] * (du / su)],
            [c_inv_local[1][0] * (dv / sv), c_inv_local[1][1] * (dv / sv)],
        ];
        if !c_inv_norm.iter().flatten().all(|x| x.is_finite()) {
            return None;
        }
        let rad_u_dom = mul_up(rad_s, du);
        let rad_v_dom = mul_up(rad_t, dv);
        let can_cross_interior = self.interior_exact;
        // An active trim measures literal parameters across its interval;
        // do not cover the opposite principal-domain endpoint by a wrapped image.
        let can_cross_u_seam = !active_u
            && self.interior_exact
            && self.closed[0]
            && self.u_seam_jump <= 1e-12 * self.size;
        // An active trim measures literal parameters across its interval;
        // do not cover the opposite principal-domain endpoint by a wrapped image.
        let can_cross_v_seam = !active_v
            && self.interior_exact
            && self.closed[1]
            && self.v_seam_jump <= 1e-12 * self.size;
        let u_shifts: &[f64] = if can_cross_u_seam {
            &[0.0, -su, su]
        } else {
            &[0.0]
        };
        let v_shifts: &[f64] = if can_cross_v_seam {
            &[0.0, -sv, sv]
        } else {
            &[0.0]
        };

        // Checks the exact 2×2 Perron-Frobenius / M-matrix spectral-radius condition
        // `ρ(M) < 0.95` (`m00 < 0.95`, `m11 < 0.95`, `(0.95 - m00)(0.95 - m11) > m01 * m10`)
        // across all overlapping pieces/periodic images, proving `(I - M)` is an M-matrix
        // with `(I - M)^{-1} >= 0` entrywise — hence `Q^T P` is globally injective on convex
        // `U_dom` (and `det(I - M) > 0` for the Cramer seam-jump bound), completely invariant
        // to pole anisotropy (`m01 ~ Δu/r`, `m10 ~ r·Δu`, `m01 * m10 ~ Δu^2`).
        let spectral_ok = |m_mat: [[f64; 2]; 2]| -> bool {
            let a00 = sub_dn(0.95, m_mat[0][0]);
            let a11 = sub_dn(0.95, m_mat[1][1]);
            if !(a00 > 0.0 && a11 > 0.0 && a00.is_finite() && a11.is_finite()) {
                return false;
            }
            let off_prod = mul_up(m_mat[0][1], m_mat[1][0]);
            off_prod.is_finite() && mul_dn(a00, a11) > off_prod
        };
        let check_u_dom =
            |u_lo: f64, u_hi: f64, v_lo: f64, v_hi: f64| -> Option<([[f64; 2]; 2], bool, bool)> {
                let mut checked_any = false;
                let mut m_max = [[0.0_f64; 2]; 2];
                let mut crossed_u = false;
                let mut crossed_v = false;
                for (idx, target) in self.pieces.iter().enumerate() {
                    if !can_cross_interior && idx != piece_idx {
                        continue;
                    }
                    let (tdu, tdv) = (target.u1 - target.u0, target.v1 - target.v0);
                    if !(tdu > 0.0 && tdv > 0.0) {
                        return None;
                    }
                    let ku_t = (div_dn(su, tdu), div_up(su, tdu));
                    let kv_t = (div_dn(sv, tdv), div_up(sv, tdv));
                    for &du_s in u_shifts {
                        for &dv_s in v_shifts {
                            let tu0 = target.u0 + du_s;
                            let tu1 = target.u1 + du_s;
                            let tv0 = target.v0 + dv_s;
                            let tv1 = target.v1 + dv_s;
                            let is_home = idx == piece_idx && du_s == 0.0 && dv_s == 0.0;
                            let (ov_u0, ov_u1, ov_v0, ov_v1) = if is_home {
                                let lo_u = u_lo.max(tu0.min(u - rad_u_dom));
                                let hi_u = u_hi.min(tu1.max(u + rad_u_dom));
                                let lo_v = v_lo.max(tv0.min(v - rad_v_dom));
                                let hi_v = v_hi.min(tv1.max(v + rad_v_dom));
                                (lo_u, hi_u, lo_v, hi_v)
                            } else {
                                (u_lo.max(tu0), u_hi.min(tu1), v_lo.max(tv0), v_hi.min(tv1))
                            };
                            if !(ov_u1 > ov_u0 && ov_v1 > ov_v0) {
                                continue;
                            }
                            let ts0 = (ov_u0 - tu0) / tdu;
                            let ts1 = (ov_u1 - tu0) / tdu;
                            let tt0 = (ov_v0 - tv0) / tdv;
                            let tt1 = (ov_v1 - tv0) / tdv;
                            if ts0 < -0.25 || ts1 > 1.25 || tt0 < -0.25 || tt1 > 1.25 {
                                return None;
                            }
                            let (ds_q, dt_q) = target.deriv_bounds_on(ts0, ts1, tt0, tt1)?;
                            let ju_q: Bounds3 = [
                                mul_ivl_inv(ku_t, ds_q[0]),
                                mul_ivl_inv(ku_t, ds_q[1]),
                                mul_ivl_inv(ku_t, ds_q[2]),
                            ];
                            let jv_q: Bounds3 = [
                                mul_ivl_inv(kv_t, dt_q[0]),
                                mul_ivl_inv(kv_t, dt_q[1]),
                                mul_ivl_inv(kv_t, dt_q[2]),
                            ];
                            let m_q = proj_krawczyk_matrix(q1, q2, c_inv_norm, ju_q, jv_q)?;
                            for (m_row, q_row) in m_max.iter_mut().zip(&m_q) {
                                for (m_val, &q_val) in m_row.iter_mut().zip(q_row) {
                                    *m_val = m_val.max(q_val);
                                }
                            }
                            if !spectral_ok(m_max) {
                                return None;
                            }
                            if du_s != 0.0 {
                                crossed_u = true;
                            }
                            if dv_s != 0.0 {
                                crossed_v = true;
                            }
                            checked_any = true;
                        }
                    }
                }
                if !checked_any || !spectral_ok(m_max) {
                    return None;
                }
                Some((m_max, crossed_u, crossed_v))
            };

        let mut uniq_dom: Option<UniqDom> = None;
        if self.pieces.len() == 1 {
            let u_lo = (u - rad_u_dom).min(piece.u0);
            let u_hi = (u + rad_u_dom).max(piece.u1);
            let v_lo = (v - rad_v_dom).min(piece.v0);
            let v_hi = (v + rad_v_dom).max(piece.v1);
            if let Some((m_max, cu, cv)) = check_u_dom(u_lo, u_hi, v_lo, v_hi) {
                uniq_dom = Some(([u_lo, u_hi, v_lo, v_hi], m_max, cu, cv));
            }
        }
        let make_bounds = |hu: f64, hv: f64| -> [f64; 4] {
            let (mut u_lo, mut u_hi) = (u - hu, u + hu);
            let (mut v_lo, mut v_hi) = (v - hv, v + hv);
            if !can_cross_interior {
                u_lo = u_lo.max(piece.u0.min(u - rad_u_dom));
                u_hi = u_hi.min(piece.u1.max(u + rad_u_dom));
                v_lo = v_lo.max(piece.v0.min(v - rad_v_dom));
                v_hi = v_hi.min(piece.v1.max(v + rad_v_dom));
            }
            [u_lo, u_hi, v_lo, v_hi]
        };
        if uniq_dom.is_none() {
            let mut h_frac = 0.5_f64;
            let mut cur_hu = rad_u_dom;
            let mut cur_hv = rad_v_dom;
            for _ in 0..40 {
                let hu = (h_frac * su).max(rad_u_dom);
                let hv = (h_frac * sv).max(rad_v_dom);
                let b = make_bounds(hu, hv);
                if let Some((m_max, cu, cv)) = check_u_dom(b[0], b[1], b[2], b[3]) {
                    uniq_dom = Some((b, m_max, cu, cv));
                    cur_hu = hu;
                    cur_hv = hv;
                    break;
                }
                if hu <= rad_u_dom && hv <= rad_v_dom {
                    break;
                }
                h_frac *= 0.5;
            }
            // Independently expand each axis (essential near collapsed poles like
            // `c7_tiny_loop_sphere_1e-7`, where `hv` must stay below distance to the pole
            // while periodic `hu` can safely grow tens of degrees to dwarf `r_excl`).
            if uniq_dom.is_some() {
                for _ in 0..40 {
                    let next_hu = (2.0 * cur_hu).min(0.5 * su);
                    if !(next_hu > cur_hu) {
                        break;
                    }
                    let b = make_bounds(next_hu, cur_hv);
                    if let Some((m_max, cu, cv)) = check_u_dom(b[0], b[1], b[2], b[3]) {
                        uniq_dom = Some((b, m_max, cu, cv));
                        cur_hu = next_hu;
                    } else {
                        break;
                    }
                }
                for _ in 0..40 {
                    let next_hv = (2.0 * cur_hv).min(0.5 * sv);
                    if !(next_hv > cur_hv) {
                        break;
                    }
                    let b = make_bounds(cur_hu, next_hv);
                    if let Some((m_max, cu, cv)) = check_u_dom(b[0], b[1], b[2], b[3]) {
                        uniq_dom = Some((b, m_max, cu, cv));
                        cur_hv = next_hv;
                    } else {
                        break;
                    }
                }
            }
        }

        let ([u_lo, u_hi, v_lo, v_hi], m_max, crossed_u, crossed_v) = uniq_dom.unwrap_or((
            [
                piece.u0 + (s - rad_s) * du,
                piece.u0 + (s + rad_s) * du,
                piece.v0 + (t - rad_t) * dv,
                piece.v0 + (t + rad_t) * dv,
            ],
            [[0.0; 2]; 2],
            false,
            false,
        ));

        // Rigorous 2×2 M-matrix FTC displacement bound if `U_dom` crossed a periodic seam
        // with non-zero jump `J` (e.g. `sin(2π) ≈ 2.45e-16` on NURBS spheres/cylinders).
        let seam_jump_used = add_up(
            if crossed_u { self.u_seam_jump } else { 0.0 },
            if crossed_v { self.v_seam_jump } else { 0.0 },
        );
        let (du_jump, dv_jump) = if seam_jump_used > 0.0 {
            let [c0, c1] = c_inv_norm.map(|row| seam_projected_row_bound(row, q1, q2));
            let a00 = sub_dn(1.0, m_max[0][0]);
            let a11 = sub_dn(1.0, m_max[1][1]);
            let det_m = sub_dn(mul_dn(a00, a11), mul_up(m_max[0][1], m_max[1][0]));
            if !(det_m > 0.0 && det_m.is_finite()) {
                return None;
            }
            let du_j = if active_u {
                div_up(
                    mul_up(
                        add_up(mul_up(a11, c0), mul_up(m_max[0][1], c1)),
                        seam_jump_used,
                    ),
                    det_m,
                )
            } else {
                0.0
            };
            let dv_j = if active_v {
                div_up(
                    mul_up(
                        add_up(mul_up(m_max[1][0], c0), mul_up(a00, c1)),
                        seam_jump_used,
                    ),
                    det_m,
                )
            } else {
                0.0
            };
            if !(du_j.is_finite() && dv_j.is_finite()) {
                return None;
            }
            (du_j, dv_j)
        } else {
            (0.0, 0.0)
        };
        let err_u_tot = add_up(base_err_u, du_jump);
        let err_v_tot = add_up(base_err_v, dv_jump);
        if !(err_u_tot.is_finite() && err_v_tot.is_finite()) {
            return None;
        }

        let pts_box = box_of(pts);
        let r_excl = add_up(mul_up(2.0, pad), mul_up(32.0 * f64::EPSILON, pos_scale));
        if !r_excl.is_finite() {
            return None;
        }

        for (idx, target) in self.pieces.iter().enumerate() {
            let (tdu, tdv) = (target.u1 - target.u0, target.v1 - target.v0);
            if !(tdu > 0.0 && tdv > 0.0) {
                return None;
            }
            let deg_max = target.du.max(target.dv);
            let mut rects = vec![(0.0_f64, 1.0_f64, 0.0_f64, 1.0_f64)];
            if can_cross_interior || idx == piece_idx {
                for &du_s in u_shifts {
                    for &dv_s in v_shifts {
                        if !can_cross_interior && (du_s != 0.0 || dv_s != 0.0) {
                            continue;
                        }
                        let tu0 = target.u0 + du_s;
                        let tv0 = target.v0 + dv_s;
                        let cs0 = ((u_lo - tu0) / tdu).clamp(0.0, 1.0);
                        let cs1 = ((u_hi - tu0) / tdu).clamp(0.0, 1.0);
                        let ct0 = ((v_lo - tv0) / tdv).clamp(0.0, 1.0);
                        let ct1 = ((v_hi - tv0) / tdv).clamp(0.0, 1.0);
                        if cs1 > cs0 && ct1 > ct0 {
                            rects = subtract_rect(&rects, (cs0, cs1, ct0, ct1));
                        }
                    }
                }
            }
            let mut stack: Vec<(f64, f64, f64, f64, usize)> = rects
                .into_iter()
                .map(|(a, b, c, e)| (a, b, c, e, 0))
                .collect();
            let mut budget = 2048usize;
            while let Some((qs0, qs1, qt0, qt1, depth)) = stack.pop() {
                if !(qs1 > qs0 && qt1 > qt0) {
                    continue;
                }
                let qu0 = target.u0 + qs0 * tdu;
                let qu1 = target.u0 + qs1 * tdu;
                let qv0 = target.v0 + qt0 * tdv;
                let qv1 = target.v0 + qt1 * tdv;
                if self.box_axis_margins_within(
                    qu0,
                    qu1,
                    qv0,
                    qv1,
                    (u, v),
                    (err_u_tot, err_v_tot),
                    (active_u, active_v),
                ) {
                    continue;
                }
                let sub_p = if qs0 == 0.0 && qs1 == 1.0 && qt0 == 0.0 && qt1 == 1.0 {
                    target.clone_shallow()
                } else {
                    target.restrict(qs0, qs1, qt0, qt1)
                };
                let mut w_min = f64::INFINITY;
                let mut w_max = 0.0_f64;
                for h in &sub_p.c {
                    w_min = w_min.min(h[3]);
                    w_max = w_max.max(h[3]);
                }
                if !(w_min > 0.0 && w_max.is_finite()) {
                    return None;
                }
                let w_cond = div_up(w_max, w_min);
                if !w_cond.is_finite() {
                    return None;
                }
                let hull_pad = mul_up(
                    mul_up(
                        64.0 * (((depth + 1) * (deg_max + 1)) as f64) * f64::EPSILON,
                        w_cond,
                    ),
                    pos_scale,
                );
                let he = sub_p.hom_cartesian_err()?;
                let r_linf = add_up(add_up(pad, hull_pad), he);
                let r_box = add_up(add_up(r_excl, mul_up(2.0, hull_pad)), he);
                if !r_box.is_finite() {
                    return None;
                }
                if boxes_apart(sub_p.bounds(), &pts_box, r_box)
                    || slab_apart_ivl(&sub_p, pts, q1, r_linf, r_box)
                    || slab_apart_ivl(&sub_p, pts, q2, r_linf, r_box)
                    || slab_apart_ivl(&sub_p, pts, n, r_linf, r_box)
                {
                    continue;
                }
                if depth >= 60 || budget == 0 {
                    return None;
                }
                budget -= 1;
                // Split along whichever axis has the larger 3D control-net span so
                // anisotropic pole strips (`||du|| ~ 1e-7 << ||dv|| ~ 1`) bisect `v`
                // instead of wasting budget over-refining the collapsed `u` direction.
                let sub_pts = sub_p.points();
                let (nu, nv) = (sub_p.du + 1, sub_p.dv + 1);
                let mut span_s = 0.0_f64;
                for i in 0..sub_p.du {
                    for j in 0..nv {
                        if let (Some(&a), Some(&b)) =
                            (sub_pts.get(i * nv + j), sub_pts.get((i + 1) * nv + j))
                        {
                            span_s = span_s.max(norm(sub(b, a)));
                        }
                    }
                }
                let mut span_t = 0.0_f64;
                for i in 0..nu {
                    for j in 0..sub_p.dv {
                        if let (Some(&a), Some(&b)) =
                            (sub_pts.get(i * nv + j), sub_pts.get(i * nv + j + 1))
                        {
                            span_t = span_t.max(norm(sub(b, a)));
                        }
                    }
                }
                let split_s = if (span_s - span_t).abs() > 1e-15 * span_s.max(span_t) {
                    span_s > span_t
                } else {
                    (qs1 - qs0) >= (qt1 - qt0)
                };
                if split_s {
                    let sm = 0.5 * (qs0 + qs1);
                    stack.push((sm, qs1, qt0, qt1, depth + 1));
                    stack.push((qs0, sm, qt0, qt1, depth + 1));
                } else {
                    let tm = 0.5 * (qt0 + qt1);
                    stack.push((qs0, qs1, tm, qt1, depth + 1));
                    stack.push((qs0, qs1, qt0, tm, depth + 1));
                }
            }
        }
        Some((err_u_tot, err_v_tot))
    }

    /// Proves rigorously via adaptive 3D convex-hull / separating-plane subdivision that
    /// NO point of `self.pieces` (restricted to `clip`, if any) lies within the certified
    /// `L∞` ball `p ± p_err` in `ℝ^3`.
    pub fn point_strictly_outside(&self, p: V3, p_err: f64, clip: Option<[f64; 4]>) -> bool {
        self.hull_strictly_outside(&[p], p_err, clip)
    }

    /// Proves rigorously via adaptive 3D convex-hull / separating-plane subdivision that
    /// NO point of `self.pieces` (restricted to `clip`, if any) intersects
    /// `conv(pts) ⊕ B_∞(0, pad)` in `ℝ^3`. Never calls Newton or relies on `self.place`.
    pub(crate) fn hull_strictly_outside(
        &self,
        pts: &[V3],
        pad: f64,
        clip: Option<[f64; 4]>,
    ) -> bool {
        if pts.is_empty()
            || !(pad.is_finite() && pad >= 0.0)
            || !pts.iter().all(|pt| pt.iter().all(|x| x.is_finite()))
        {
            return false;
        }
        let pos_scale = pts
            .iter()
            .flat_map(|pt| pt.iter())
            .fold(self.size, |acc, &x| acc.max(x.abs()))
            .max(f64::MIN_POSITIVE);
        let r_excl = add_up(mul_up(2.0, pad), mul_up(32.0 * f64::EPSILON, pos_scale));
        if !r_excl.is_finite() {
            return false;
        }
        let pts_box = box_of(pts);
        let pts_center = [
            0.5 * (pts_box[0] + pts_box[3]),
            0.5 * (pts_box[1] + pts_box[4]),
            0.5 * (pts_box[2] + pts_box[5]),
        ];
        for target in &self.pieces {
            let (tdu, tdv) = (target.u1 - target.u0, target.v1 - target.v0);
            if !(tdu > 0.0 && tdv > 0.0 && tdu.is_finite() && tdv.is_finite()) {
                return false;
            }
            if clip.is_none() && boxes_apart(target.bounds(), &pts_box, r_excl) {
                continue;
            }
            let (s0, s1, t0, t1) = if let Some([cu0, cu1, cv0, cv1]) = clip {
                let a0 = (((cu0 - target.u0) / tdu) - 4.0 * f64::EPSILON).clamp(0.0, 1.0);
                let a1 = (((cu1 - target.u0) / tdu) + 4.0 * f64::EPSILON).clamp(0.0, 1.0);
                let b0 = (((cv0 - target.v0) / tdv) - 4.0 * f64::EPSILON).clamp(0.0, 1.0);
                let b1 = (((cv1 - target.v0) / tdv) + 4.0 * f64::EPSILON).clamp(0.0, 1.0);
                if !(a1 > a0 && b1 > b0) {
                    continue;
                }
                (a0, a1, b0, b1)
            } else {
                (0.0, 1.0, 0.0, 1.0)
            };
            let deg_max = target.du.max(target.dv);
            let mut stack = vec![(s0, s1, t0, t1, 0usize)];
            let mut budget = 128usize;
            while let Some((qs0, qs1, qt0, qt1, depth)) = stack.pop() {
                if !(qs1 > qs0 && qt1 > qt0) {
                    continue;
                }
                let sub_p = if qs0 == 0.0 && qs1 == 1.0 && qt0 == 0.0 && qt1 == 1.0 {
                    target.clone_shallow()
                } else {
                    target.restrict(qs0, qs1, qt0, qt1)
                };
                let mut w_min = f64::INFINITY;
                let mut w_max = 0.0_f64;
                for h in &sub_p.c {
                    w_min = w_min.min(h[3]);
                    w_max = w_max.max(h[3]);
                }
                if !(w_min > 0.0 && w_max.is_finite()) {
                    return false;
                }
                let w_cond = div_up(w_max, w_min);
                if !w_cond.is_finite() {
                    return false;
                }
                let hull_pad = mul_up(
                    mul_up(
                        64.0 * (((depth + 1) * (deg_max + 1)) as f64) * f64::EPSILON,
                        w_cond,
                    ),
                    pos_scale,
                );
                let Some(he) = sub_p.hom_cartesian_err() else {
                    return false;
                };
                let r_linf = add_up(add_up(pad, hull_pad), he);
                let r_box = add_up(add_up(r_excl, mul_up(2.0, hull_pad)), he);
                if !r_box.is_finite() {
                    return false;
                }
                if boxes_apart(sub_p.bounds(), &pts_box, r_box) {
                    continue;
                }
                let mid = sub_p.evaluate(0.5, 0.5);
                let sep = sub(pts_center, mid.point);
                let sep_len = norm(sep);
                if pts.len() == 1 && sep_len <= r_box {
                    return false;
                }
                if sep_len > f64::MIN_POSITIVE && sep_len.is_finite() {
                    let sep_u = scale(sep, 1.0 / sep_len);
                    if slab_apart_ivl(&sub_p, pts, sep_u, r_linf, r_box) {
                        continue;
                    }
                }
                let n_raw = cross(mid.ds, mid.dt);
                let n_len = norm(n_raw);
                if n_len > f64::MIN_POSITIVE && n_len.is_finite() {
                    let n_u = scale(n_raw, 1.0 / n_len);
                    if slab_apart_ivl(&sub_p, pts, n_u, r_linf, r_box) {
                        continue;
                    }
                    // Tangent-plane dual axes separate curved/sheared boundary overhangs
                    // (e.g. `y23_t2_ex1_tangent_line`'s `9.64e-7` edge overhang along `w`).
                    let ds_len = norm(mid.ds);
                    if ds_len > f64::MIN_POSITIVE && ds_len.is_finite() {
                        let q1_u = scale(mid.ds, 1.0 / ds_len);
                        let q2_raw = cross(n_u, q1_u);
                        let q2_len = norm(q2_raw);
                        if slab_apart_ivl(&sub_p, pts, q1_u, r_linf, r_box)
                            || (q2_len > 0.5
                                && slab_apart_ivl(
                                    &sub_p,
                                    pts,
                                    scale(q2_raw, 1.0 / q2_len),
                                    r_linf,
                                    r_box,
                                ))
                        {
                            continue;
                        }
                    }
                }
                if depth >= 24 || budget == 0 {
                    return false;
                }
                budget -= 1;
                let sub_pts = sub_p.points();
                let (nu, nv) = (sub_p.du + 1, sub_p.dv + 1);
                let mut span_s = 0.0_f64;
                for i in 0..sub_p.du {
                    for j in 0..nv {
                        if let (Some(&a), Some(&b)) =
                            (sub_pts.get(i * nv + j), sub_pts.get((i + 1) * nv + j))
                        {
                            span_s = span_s.max(norm(sub(b, a)));
                        }
                    }
                }
                let mut span_t = 0.0_f64;
                for i in 0..nu {
                    for j in 0..sub_p.dv {
                        if let (Some(&a), Some(&b)) =
                            (sub_pts.get(i * nv + j), sub_pts.get(i * nv + j + 1))
                        {
                            span_t = span_t.max(norm(sub(b, a)));
                        }
                    }
                }
                let split_s = if (span_s - span_t).abs() > 1e-15 * span_s.max(span_t) {
                    span_s > span_t
                } else {
                    (qs1 - qs0) >= (qt1 - qt0)
                };
                if split_s {
                    let sm = 0.5 * (qs0 + qs1);
                    stack.push((sm, qs1, qt0, qt1, depth + 1));
                    stack.push((qs0, sm, qt0, qt1, depth + 1));
                } else {
                    let tm = 0.5 * (qt0 + qt1);
                    stack.push((qs0, qs1, tm, qt1, depth + 1));
                    stack.push((qs0, qs1, qt0, tm, depth + 1));
                }
            }
        }
        true
    }

    /// Margin inside the patch's open (non-seam) boundary edges only; returns
    /// `None` when both parameter axes are closed periodic seams (no boundary).
    pub fn open_margin(&self, (u, v): (f64, f64)) -> Option<f64> {
        if self.closed[0] && self.closed[1] {
            return None;
        }
        let d = self.domain;
        let (su, sv) = (d[1] - d[0], d[3] - d[2]);
        let mut m = f64::INFINITY;
        if !self.closed[0] {
            m = m.min((u - d[0]) / su).min((d[1] - u) / su);
        }
        if !self.closed[1] {
            m = m.min((v - d[2]) / sv).min((d[3] - v) / sv);
        }
        Some(m)
    }

    /// The parameters' margin inside the domain: positive inside, zero on its
    /// boundary, negative outside, in units of the domain's own size; less
    /// `shrink`, which moves the boundary in.
    pub fn margin(&self, (u, v): (f64, f64), shrink: f64) -> f64 {
        let d = self.domain;
        let (su, sv) = (d[1] - d[0], d[3] - d[2]);
        ((u - d[0]) / su)
            .min((d[1] - u) / su)
            .min((v - d[2]) / sv)
            .min((d[3] - v) / sv)
            - shrink
    }

    /// The four edges, counterclockwise in (u, v): each a map from t in [0, 1] to parameters.
    pub fn edge(&self, e: usize, t: f64) -> (f64, f64) {
        let d = self.domain;
        let lerp = |a: f64, b: f64| a + t * (b - a);
        match e {
            0 => (lerp(d[0], d[1]), d[2]),
            1 => (d[1], lerp(d[2], d[3])),
            2 => (lerp(d[1], d[0]), d[3]),
            _ => (d[0], lerp(d[3], d[2])),
        }
    }

    /// Whether `(u, v)` is within the legacy parameter tolerance of a proved collapsed edge.
    /// This does not prove the query parameter is exactly on that edge.
    pub fn on_collapsed_edge(&self, (u, v): (f64, f64)) -> bool {
        let d = self.domain;
        let (su, sv) = ((d[1] - d[0]).abs().max(1.0), (d[3] - d[2]).abs().max(1.0));
        (self.collapsed[0] && (u - d[0]).abs() <= 1e-12 * su)
            || (self.collapsed[1] && (u - d[1]).abs() <= 1e-12 * su)
            || (self.collapsed[2] && (v - d[2]).abs() <= 1e-12 * sv)
            || (self.collapsed[3] && (v - d[3]).abs() <= 1e-12 * sv)
    }
}

/// Detects boundary edges that are algebraically collapsed to a single exact point:
/// either every Cartesian pole of a clamped B-spline boundary row/column is bit-identical
/// (with finite positive weights, so `Σ N_i w_i P_0 / Σ N_i w_i ≡ P_0` identically over `ℝ`,
/// independent of homogeneous `w * P_0` rounding during Bézier extraction), or every
/// homogeneous Bézier edge control point satisfies exact projective equality `exact_hom_eq`.
fn detect_collapsed_edges(
    patch: &Patch,
    pieces: &[Piece],
    d: [f64; 4],
    hom_net: Option<(&[H], &[HIvl])>,
) -> [bool; 4] {
    let eps_u = 1e-12 * (d[1] - d[0]).abs().max(1.0);
    let eps_v = 1e-12 * (d[3] - d[2]).abs().max(1.0);
    let (m, n) = (patch.u_count, patch.v_count);
    let (p_deg, q_deg) = (patch.u_degree, patch.v_degree);
    let clamped = [
        patch
            .u_knots
            .get(0..=p_deg)
            .is_some_and(|ks| ks.iter().all(|&k| k == d[0])),
        patch
            .u_knots
            .get(m..m.saturating_add(p_deg + 1))
            .is_some_and(|ks| ks.len() == p_deg + 1 && ks.iter().all(|&k| k == d[1])),
        patch
            .v_knots
            .get(0..=q_deg)
            .is_some_and(|ks| ks.iter().all(|&k| k == d[2])),
        patch
            .v_knots
            .get(n..n.saturating_add(q_deg + 1))
            .is_some_and(|ks| ks.len() == q_deg + 1 && ks.iter().all(|&k| k == d[3])),
    ];
    let exact_patch_edge = |e: usize| -> bool {
        if !clamped.get(e).copied().unwrap_or(false) || m == 0 || n == 0 {
            return false;
        }
        let mut indices: Vec<usize> = Vec::new();
        match e {
            0 => indices.extend(0..n),
            1 => indices.extend((m - 1) * n..m * n),
            2 => indices.extend((0..m).map(|i| i * n)),
            _ => indices.extend((0..m).map(|i| i * n + (n - 1))),
        }
        let Some(&k0) = indices.first() else {
            return false;
        };
        if let Some((hom, ivls)) = hom_net {
            let is_exact_pt = |idx: usize| -> Option<H> {
                let &h = hom.get(idx)?;
                let &iv = ivls.get(idx)?;
                let exact = h[3] > 0.0
                    && h.iter()
                        .zip(&iv)
                        .all(|(&v, &(lo, hi))| v.is_finite() && lo == v && hi == v);
                exact.then_some(h)
            };
            let Some(h0) = is_exact_pt(k0) else {
                return false;
            };
            return indices
                .iter()
                .all(|&k| is_exact_pt(k).is_some_and(|hk| exact_hom_eq(hk, h0)));
        }
        let Some(&p0) = patch.poles.get(k0) else {
            return false;
        };
        if !p0.iter().all(|x| x.is_finite()) {
            return false;
        }
        indices.iter().all(|&k| {
            let w_ok = patch
                .weights
                .as_ref()
                .is_none_or(|ws| ws.get(k).is_some_and(|&w| w.is_finite() && w > 0.0));
            w_ok && patch.poles.get(k).is_some_and(|&pt| pt == p0)
        })
    };

    let mut out = [false; 4];
    for (e, slot) in out.iter_mut().enumerate() {
        if exact_patch_edge(e) {
            *slot = true;
            continue;
        }
        let edge_pieces: Vec<&Piece> = pieces
            .iter()
            .filter(|p| match e {
                0 => (p.u0 - d[0]).abs() <= eps_u,
                1 => (p.u1 - d[1]).abs() <= eps_u,
                2 => (p.v0 - d[2]).abs() <= eps_v,
                _ => (p.v1 - d[3]).abs() <= eps_v,
            })
            .collect();
        if edge_pieces.is_empty() || !edge_pieces.iter().all(|p| p.is_exact_from_patch()) {
            continue;
        }
        let hs: Vec<H> = edge_pieces.into_iter().flat_map(|p| p.edge(e)).collect();
        if let Some(&h0) = hs.first() {
            *slot = hs.iter().all(|&h| exact_hom_eq(h, h0));
        }
    }
    out
}

/// Exact rational Bézier curve identity under ONE common positive homogeneous scale
/// `c > 0` (`a_i = c * b_i` for ALL `i` and ALL 4 homogeneous components `0..4`,
/// including weights `w_i`, with all `w_i > 0` finite). Proves `C_A(t) == C_B(t)`
/// identically for every `t ∈ ℝ` (rejecting per-pole weight-ratio mismatches such as
/// `(1, 1, 1)` vs `(1, 2, 1)`).
pub(crate) fn edges_exact_equal(a: &[H], b: &[H]) -> bool {
    if a.is_empty() || a.len() != b.len() {
        return false;
    }
    let (Some(&a0), Some(&b0)) = (a.first(), b.first()) else {
        return false;
    };
    let (wa0, wb0) = (a0[3], b0[3]);
    if !(wa0 > 0.0 && wb0 > 0.0 && wa0.is_finite() && wb0.is_finite()) {
        return false;
    }
    a.iter().zip(b).all(|(&ha, &hb)| {
        ha[3] > 0.0
            && hb[3] > 0.0
            && ha.iter().all(|v| v.is_finite())
            && hb.iter().all(|v| v.is_finite())
            && exact_prod_pair_eq(ha[0], wb0, hb[0], wa0)
            && exact_prod_pair_eq(ha[1], wb0, hb[1], wa0)
            && exact_prod_pair_eq(ha[2], wb0, hb[2], wa0)
            && exact_prod_pair_eq(ha[3], wb0, hb[3], wa0)
    })
}

/// Checks whether every strictly interior knot in `(d0, d1)` has multiplicity `<= deg`,
/// proving the authoritative B-spline surface is mathematically `C^0` continuous over `ℝ`
/// across all interior knot lines.
fn patch_knots_interior_c0(knots: &[f64], deg: usize, d0: f64, d1: f64) -> bool {
    let mut i = 0usize;
    while i < knots.len() {
        let Some(&t) = knots.get(i) else {
            break;
        };
        let mut mult = 1usize;
        while knots.get(i + mult).is_some_and(|&u| u == t) {
            mult += 1;
        }
        if t > d0 && t < d1 && mult > deg {
            return false;
        }
        i += mult;
    }
    true
}

/// Proves directly from the authoritative `Patch` poles, weights, and clamped knot vector
/// that a closed periodic seam (`axis = 0` for `u`, `1` for `v`) has exact zero 3D jump
/// over `ℝ` (first and last control rows have identical Cartesian poles and one common
/// positive weight ratio via `exact_prod_pair_eq`).
fn patch_seam_exact_zero(patch: &Patch, axis: usize, hom_net: Option<(&[H], &[HIvl])>) -> bool {
    let (m, n) = (patch.u_count, patch.v_count);
    let (knots, deg, count) = if axis == 0 {
        (&patch.u_knots, patch.u_degree, m)
    } else {
        (&patch.v_knots, patch.v_degree, n)
    };
    let (Some(&k0), Some(&k1)) = (knots.get(deg), knots.get(count)) else {
        return false;
    };
    if !(knots
        .get(..=deg)
        .is_some_and(|s| s.iter().all(|&k| k == k0))
        && knots
            .get(count..=count + deg)
            .is_some_and(|s| s.iter().all(|&k| k == k1)))
    {
        return false;
    }
    let pair_count = if axis == 0 { n } else { m };
    if pair_count == 0 {
        return false;
    }
    let idx_a = |k: usize| if axis == 0 { k } else { k * n };
    let idx_b = |k: usize| {
        if axis == 0 {
            (m - 1) * n + k
        } else {
            k * n + (n - 1)
        }
    };
    if let Some((hom, ivls)) = hom_net {
        let is_exact_pt = |idx: usize| -> Option<H> {
            let &h = hom.get(idx)?;
            let &iv = ivls.get(idx)?;
            let exact = h[3] > 0.0
                && h.iter()
                    .zip(&iv)
                    .all(|(&v, &(lo, hi))| v.is_finite() && lo == v && hi == v);
            exact.then_some(h)
        };
        let mut row_a = Vec::with_capacity(pair_count);
        let mut row_b = Vec::with_capacity(pair_count);
        for k in 0..pair_count {
            let (Some(ha), Some(hb)) = (is_exact_pt(idx_a(k)), is_exact_pt(idx_b(k))) else {
                return false;
            };
            row_a.push(ha);
            row_b.push(hb);
        }
        return edges_exact_equal(&row_a, &row_b);
    }
    let (Some(wa0), Some(wb0)) = (patch.weight(idx_a(0)), patch.weight(idx_b(0))) else {
        return false;
    };
    if !(wa0 > 0.0 && wb0 > 0.0 && wa0.is_finite() && wb0.is_finite()) {
        return false;
    }
    (0..pair_count).all(|k| {
        let (ia, ib) = (idx_a(k), idx_b(k));
        match (
            patch.poles.get(ia),
            patch.poles.get(ib),
            patch.weight(ia),
            patch.weight(ib),
        ) {
            (Some(pa), Some(pb), Some(wa), Some(wb)) => {
                wa > 0.0 && wb > 0.0 && pa == pb && exact_prod_pair_eq(wa, wb0, wb, wa0)
            }
            _ => false,
        }
    })
}

/// Checks C0 continuity across every interior knot interface and closed periodic seam of
/// `pieces`, grounded in the authoritative `patch` (`patch_knots_interior_c0` and
/// `patch_seam_exact_zero`) plus per-piece `hom_cartesian_err()` so preprocessing rounding
/// is never confused with exact equality or discontinuity.
fn check_pieces_continuity(
    patch: &Patch,
    pieces: &[Piece],
    d: [f64; 4],
    closed: [bool; 2],
    size: f64,
    hom_net: Option<(&[H], &[HIvl])>,
) -> (bool, f64, f64) {
    let mut interior_exact = patch_knots_interior_c0(&patch.u_knots, patch.u_degree, d[0], d[1])
        && patch_knots_interior_c0(&patch.v_knots, patch.v_degree, d[2], d[3]);
    let u_seam_exact_patch = closed[0] && patch_seam_exact_zero(patch, 0, hom_net);
    let v_seam_exact_patch = closed[1] && patch_seam_exact_zero(patch, 1, hom_net);
    let mut u_seam_jump = 0.0_f64;
    let mut v_seam_jump = 0.0_f64;
    let edge_jump = |p: &Piece, e1: &[H], q: &Piece, e2: &[H]| -> Option<f64> {
        let (Some(ep), Some(eq)) = (p.hom_cartesian_err(), q.hom_cartesian_err()) else {
            return None;
        };
        if p.is_exact_from_patch() && q.is_exact_from_patch() && edges_exact_equal(e1, e2) {
            return Some(0.0);
        }
        let (wa0, wb0) = (e1.first()?[3], e2.first()?[3]);
        if e1.len() != e2.len() {
            return None;
        }
        // A common positive scale makes both rational Bernstein blends use
        // the same normalized coefficients. Without it, paired Cartesian
        // control distances say nothing about the seam at a common parameter.
        let mut max_d = 0.0_f64;
        for (&a, &b) in e1.iter().zip(e2) {
            if !(a[3] > 0.0
                && b[3] > 0.0
                && a.iter().chain(&b).all(|x| x.is_finite())
                && exact_prod_pair_eq(a[3], wb0, b[3], wa0))
            {
                return None;
            }
            let mut norm_sq = 0.0;
            for (&ak, &bk) in a.iter().zip(&b).take(3) {
                let lo = sub_dn(div_dn(ak, a[3]), div_up(bk, b[3]));
                let hi = sub_up(div_up(ak, a[3]), div_dn(bk, b[3]));
                let mag = lo.abs().max(hi.abs());
                if !mag.is_finite() {
                    return None;
                }
                norm_sq = add_up(norm_sq, mul_up(mag, mag));
            }
            let dist = if norm_sq == 0.0 {
                0.0
            } else {
                next_up_1ulp(norm_sq.sqrt())
            };
            if !(dist.is_finite() && dist <= 1e-12 * size) {
                return None;
            }
            max_d = max_d.max(dist);
        }
        // The two preprocessing bounds are L-infinity; convert to Euclidean.
        let hom_sum = mul_up(add_up(ep, eq), next_up_1ulp(3.0_f64.sqrt()));
        Some(add_up(max_d, hom_sum))
    };
    let interior_edges_ok = |p: &Piece, e1: &[H], q: &Piece, e2: &[H]| -> bool {
        if p.is_exact_from_patch() && q.is_exact_from_patch() {
            return edges_exact_equal(e1, e2);
        }
        // When preprocessing rounded `p` or `q`, `patch_knots_interior_c0` proves the
        // authoritative B-spline is strictly C^0 across this knot; verify the piece edges
        // still agree within their certified preprocessing error bounds so synthetic
        // discontinuous piece arrays are rejected.
        let (Some(ep), Some(eq)) = (p.hom_cartesian_err(), q.hom_cartesian_err()) else {
            return false;
        };
        if e1.len() != e2.len() {
            return false;
        }
        let tol = add_up(add_up(ep, eq), mul_up(32.0 * f64::EPSILON, size));
        e1.iter().zip(e2).all(|(&a, &b)| {
            a[3] > 0.0
                && b[3] > 0.0
                && a[3].is_finite()
                && b[3].is_finite()
                && norm(sub(
                    [a[0] / a[3], a[1] / a[3], a[2] / a[3]],
                    [b[0] / b[3], b[1] / b[3], b[2] / b[3]],
                )) <= tol
        })
    };
    for (i, p) in pieces.iter().enumerate() {
        for (j, q) in pieces.iter().enumerate() {
            // A single piece may be its own periodic seam neighbour. Skip
            // self-interior overlap, not the seam checks below.
            if i != j && p.u0.max(q.u0) < p.u1.min(q.u1) && p.v0.max(q.v0) < p.v1.min(q.v1) {
                interior_exact = false;
            }
            if p.u1 == q.u0
                && p.v0.max(q.v0) < p.v1.min(q.v1)
                && (p.v0 != q.v0
                    || p.v1 != q.v1
                    || !interior_edges_ok(p, &p.edge(1), q, &q.edge(0)))
            {
                interior_exact = false;
            }
            if p.v1 == q.v0
                && p.u0.max(q.u0) < p.u1.min(q.u1)
                && (p.u0 != q.u0
                    || p.u1 != q.u1
                    || !interior_edges_ok(p, &p.edge(3), q, &q.edge(2)))
            {
                interior_exact = false;
            }
            if closed[0] && p.u0 == d[0] && q.u1 == d[1] && p.v0.max(q.v0) < p.v1.min(q.v1) {
                if p.v0 == q.v0 && p.v1 == q.v1 {
                    if u_seam_exact_patch {
                        // Authoritative Patch proved zero seam jump; verify pieces stay consistent.
                        if !interior_edges_ok(p, &p.edge(0), q, &q.edge(1)) {
                            u_seam_jump = f64::INFINITY;
                        }
                    } else if let Some(j_d) = edge_jump(p, &p.edge(0), q, &q.edge(1)) {
                        u_seam_jump = u_seam_jump.max(j_d);
                    } else {
                        u_seam_jump = f64::INFINITY;
                    }
                } else {
                    u_seam_jump = f64::INFINITY;
                }
            }
            if closed[1] && p.v0 == d[2] && q.v1 == d[3] && p.u0.max(q.u0) < p.u1.min(q.u1) {
                if p.u0 == q.u0 && p.u1 == q.u1 {
                    if v_seam_exact_patch {
                        if !interior_edges_ok(p, &p.edge(2), q, &q.edge(3)) {
                            v_seam_jump = f64::INFINITY;
                        }
                    } else if let Some(j_d) = edge_jump(p, &p.edge(2), q, &q.edge(3)) {
                        v_seam_jump = v_seam_jump.max(j_d);
                    } else {
                        v_seam_jump = f64::INFINITY;
                    }
                } else {
                    v_seam_jump = f64::INFINITY;
                }
            }
        }
    }
    (interior_exact, u_seam_jump, v_seam_jump)
}

/// Subtracts `cut = (cs0, cs1, ct0, ct1)` from every rectangle in `rects`, returning
/// the remaining disjoint rectangles (at most 4 per input rectangle).
fn subtract_rect(
    rects: &[(f64, f64, f64, f64)],
    cut: (f64, f64, f64, f64),
) -> Vec<(f64, f64, f64, f64)> {
    let (cs0, cs1, ct0, ct1) = cut;
    let mut out = Vec::with_capacity(rects.len() + 3);
    for &(r0, r1, t0, t1) in rects {
        let os0 = r0.max(cs0);
        let os1 = r1.min(cs1);
        let ot0 = t0.max(ct0);
        let ot1 = t1.min(ct1);
        if !(os1 > os0 && ot1 > ot0) {
            out.push((r0, r1, t0, t1));
            continue;
        }
        if os0 > r0 {
            out.push((r0, os0, t0, t1));
        }
        if os1 < r1 {
            out.push((os1, r1, t0, t1));
        }
        if ot0 > t0 {
            out.push((os0, os1, t0, ot0));
        }
        if ot1 < t1 {
            out.push((os0, os1, ot1, t1));
        }
    }
    out
}

/// Necessary Bernstein box/normal separation check on local Krawczyk box `B`:
/// returns `true` ONLY when `P(B)` is proved strictly disjoint from `conv(pts) ⊕ B_∞(0, pad)`
/// via adaptive 4-level Bernstein subdivision (`boxes_apart` with exact `L∞` radius
/// `pad + hull_pad`, and directed slab projection with outward `L1(n) * (pad + hull_pad + he)`).
fn local_box_strictly_apart(
    piece: &Piece,
    (s0, s1, t0, t1): Rect,
    pts: &[V3],
    pad: f64,
    n: V3,
    pos_scale: f64,
) -> bool {
    if pts.is_empty()
        || !(s1 > s0
            && t1 > t0
            && s0.is_finite()
            && s1.is_finite()
            && t0.is_finite()
            && t1.is_finite())
    {
        return false;
    }
    let pts_box = box_of(pts);
    let n_l1 = add_up(add_up(n[0].abs(), n[1].abs()), n[2].abs());
    let deg_max = piece.du.max(piece.dv);
    let mut stack = vec![(s0, s1, t0, t1, 0usize)];
    let mut budget = 32usize;
    while let Some((qs0, qs1, qt0, qt1, depth)) = stack.pop() {
        let sub_p = piece.restrict(qs0, qs1, qt0, qt1);
        let mut w_min = f64::INFINITY;
        let mut w_max = 0.0_f64;
        for h in &sub_p.c {
            w_min = w_min.min(h[3]);
            w_max = w_max.max(h[3]);
        }
        if !(w_min > 0.0 && w_max.is_finite()) {
            return false;
        }
        let w_cond = div_up(w_max, w_min);
        if !w_cond.is_finite() {
            return false;
        }
        let hull_pad = mul_up(
            mul_up(
                64.0 * (((depth + 1) * (deg_max + 1)) as f64) * f64::EPSILON,
                w_cond,
            ),
            pos_scale,
        );
        let Some(he) = sub_p.hom_cartesian_err() else {
            return false;
        };
        let r_linf = add_up(add_up(pad, hull_pad), he);
        let r_slab = add_up(mul_up(n_l1, r_linf), mul_up(16.0 * f64::EPSILON, pos_scale));
        if !(r_linf.is_finite() && r_slab.is_finite()) {
            return false;
        }
        if boxes_apart(sub_p.bounds(), &pts_box, r_linf)
            || slab_apart_ivl(&sub_p, pts, n, r_linf, r_slab)
        {
            continue;
        }
        if depth >= 4 || budget == 0 {
            return false;
        }
        budget -= 1;
        if (qs1 - qs0) >= (qt1 - qt0) {
            let sm = 0.5 * (qs0 + qs1);
            stack.push((sm, qs1, qt0, qt1, depth + 1));
            stack.push((qs0, sm, qt0, qt1, depth + 1));
        } else {
            let tm = 0.5 * (qt0 + qt1);
            stack.push((qs0, qs1, tm, qt1, depth + 1));
            stack.push((qs0, qs1, qt0, tm, depth + 1));
        }
    }
    true
}

fn neg_bounds3(b: Bounds3) -> Bounds3 {
    [(-b[0].1, -b[0].0), (-b[1].1, -b[1].0), (-b[2].1, -b[2].0)]
}

fn add_ivl_inv(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (add_dn(a.0, b.0), add_up(a.1, b.1))
}

fn sub_ivl_inv(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (sub_dn(a.0, b.1), sub_up(a.1, b.0))
}

fn scale_ivl_inv(k: f64, a: (f64, f64)) -> (f64, f64) {
    if k >= 0.0 {
        (mul_dn(k, a.0), mul_up(k, a.1))
    } else {
        (mul_dn(k, a.1), mul_up(k, a.0))
    }
}

/// Bit-exact outward-enclosed local Bézier parameter `b = (x - p0) / (p1 - p0)` for
/// an exact domain coordinate `x ∈ [p0, p1]` (`p0 < p1`).
fn exact_local_param_ivl(x: f64, p0: f64, p1: f64) -> Option<(f64, f64)> {
    if !(x.is_finite() && p0.is_finite() && p1.is_finite() && p1 > p0 && x >= p0 && x <= p1) {
        return None;
    }
    if x == p0 {
        return Some((0.0, 0.0));
    }
    if x == p1 {
        return Some((1.0, 1.0));
    }
    let num_lo = sub_dn(x, p0).max(0.0);
    let num_hi = sub_up(x, p0);
    let den_lo = sub_dn(p1, p0);
    let den_hi = sub_up(p1, p0);
    if !(den_lo > 0.0 && den_hi.is_finite() && num_hi.is_finite()) {
        return None;
    }
    let b_lo = div_dn(num_lo, den_hi).clamp(0.0, 1.0);
    let b_hi = div_up(num_hi, den_lo).clamp(0.0, 1.0);
    (b_lo.is_finite() && b_hi.is_finite() && b_lo <= b_hi).then_some((b_lo, b_hi))
}

fn mul_ivl_inv(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let lo = mul_dn(a.0, b.0)
        .min(mul_dn(a.0, b.1))
        .min(mul_dn(a.1, b.0))
        .min(mul_dn(a.1, b.1));
    let hi = mul_up(a.0, b.0)
        .max(mul_up(a.0, b.1))
        .max(mul_up(a.1, b.0))
        .max(mul_up(a.1, b.1));
    (lo, hi)
}

fn dot_ivl_inv(v: V3, bnd: Bounds3) -> (f64, f64) {
    let mut acc = (0.0, 0.0);
    for (&vk, &iv) in v.iter().zip(&bnd) {
        acc = add_ivl_inv(acc, scale_ivl_inv(vk, iv));
    }
    acc
}

/// Outward L1 bound of the actual binary preconditioner row multiplied by Qᵀ.
/// The chart axes need not be perfectly orthonormal; L1 also bounds L2.
fn seam_projected_row_bound(row: [f64; 2], q1: V3, q2: V3) -> f64 {
    let [a, b] = row;
    q1.into_iter().zip(q2).fold(0.0, |sum, (x, y)| {
        let component = add_ivl_inv((mul_dn(a, x), mul_up(a, x)), (mul_dn(b, y), mul_up(b, y)));
        add_up(sum, max_abs_ivl_inv(component))
    })
}

/// Strict disjointness of projections of two control hulls, with outward
/// dot products and the actual axis L1 support of the Cartesian padding.
/// Retain the prior projected padding as a floor when it is larger.
fn slab_apart_ivl(a: &Piece, b: &[V3], axis: V3, linf_pad: f64, floor: f64) -> bool {
    if a.c.is_empty()
        || b.is_empty()
        || !(linf_pad.is_finite() && linf_pad >= 0.0 && floor.is_finite() && floor >= 0.0)
        || !axis.into_iter().all(f64::is_finite)
    {
        return false;
    }
    let axis_l1 = axis.into_iter().map(f64::abs).fold(0.0, add_up);
    if !axis_l1.is_finite() {
        return false;
    }
    let outward_radius = mul_up(axis_l1, linf_pad);
    if !outward_radius.is_finite() {
        return false;
    }
    let radius = outward_radius.max(floor);
    let bounds = |pts: &[V3]| {
        pts.iter()
            .try_fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), &p| {
                let (x, y) = dot_ivl_inv(axis, p.map(|q| (q, q)));
                (x.is_finite() && y.is_finite() && x <= y).then_some((lo.min(x), hi.max(y)))
            })
    };
    // Project the stored homogeneous net directly, so even exact-from-patch
    // rational controls incur no unaccounted Cartesian division rounding.
    let a_bounds = a.c.iter().try_fold(
        (f64::INFINITY, f64::NEG_INFINITY),
        |(lo, hi), &[x, y, z, w]| {
            if !(w > 0.0 && [x, y, z, w].into_iter().all(f64::is_finite)) {
                return None;
            }
            let (n_lo, n_hi) = dot_ivl_inv(axis, [(x, x), (y, y), (z, z)]);
            let (l, h) = (div_dn(n_lo, w), div_up(n_hi, w));
            (l.is_finite() && h.is_finite() && l <= h).then_some((lo.min(l), hi.max(h)))
        },
    );
    let (Some((a0, a1)), Some((b0, b1))) = (a_bounds, bounds(b)) else {
        return false;
    };
    add_up(a1, radius) < b0 || add_up(b1, radius) < a0
}

fn max_abs_ivl_inv(a: (f64, f64)) -> f64 {
    if a.0.is_finite() && a.1.is_finite() && a.0 <= a.1 {
        a.0.abs().max(a.1.abs())
    } else {
        f64::INFINITY
    }
}

/// Orthonormal basis `(q1, q2)` spanning `(ju, jv)` and the `2×2` inverse
/// `C = (Q^T [ju, jv])^{-1}`.
pub(crate) fn proj_chart_inverse(ju: V3, jv: V3) -> Option<(V3, V3, [[f64; 2]; 2])> {
    let nu = norm(ju);
    if !(nu > f64::MIN_POSITIVE && nu.is_finite()) {
        return None;
    }
    let q1 = scale(ju, 1.0 / nu);
    let proj = dot(q1, jv);
    let v_perp = sub(jv, scale(q1, proj));
    let nv = norm(v_perp);
    if !(nv > f64::MIN_POSITIVE && nv.is_finite()) {
        return None;
    }
    let q2 = scale(v_perp, 1.0 / nv);
    let a = dot(q1, ju);
    let b = dot(q1, jv);
    let c = dot(q2, ju);
    let d = dot(q2, jv);
    let det = a * d - b * c;
    let sc = a.abs().max(c.abs()) * b.abs().max(d.abs());
    if !(det.is_finite() && sc > 0.0 && det.abs() > 1e-14 * sc) {
        return None;
    }
    let inv = 1.0 / det;
    let c_inv = [[d * inv, -b * inv], [-c * inv, a * inv]];
    c_inv
        .iter()
        .flatten()
        .all(|x| x.is_finite())
        .then_some((q1, q2, c_inv))
}

/// Componentwise outward upper bound on `|I - C · Q^T [ju_bnd, jv_bnd]|`.
fn proj_krawczyk_matrix(
    q1: V3,
    q2: V3,
    c_inv: [[f64; 2]; 2],
    ju_bnd: Bounds3,
    jv_bnd: Bounds3,
) -> Option<[[f64; 2]; 2]> {
    let j_cols: [[(f64, f64); 2]; 2] = [
        [dot_ivl_inv(q1, ju_bnd), dot_ivl_inv(q2, ju_bnd)],
        [dot_ivl_inv(q1, jv_bnd), dot_ivl_inv(q2, jv_bnd)],
    ];
    let (mat, upper_norm) = contraction_matrix::<_, 2>(
        |i, j| {
            let Some((&c_row, &j_col)) = c_inv.get(i).zip(j_cols.get(j)) else {
                return f64::NAN;
            };
            let sum = add_ivl_inv(
                scale_ivl_inv(c_row[0], j_col[0]),
                scale_ivl_inv(c_row[1], j_col[1]),
            );
            let entry = if i == j {
                sub_ivl_inv((1.0, 1.0), sum)
            } else {
                (-sum.1, -sum.0)
            };
            max_abs_ivl_inv(entry)
        },
        |entry| entry,
        add_up,
    );
    upper_norm.is_finite().then_some(mat)
}

/// Exact real-number check `a * b == c * d` using an error-free
/// `two_prod_exact` (zero rounding error; refuses overflow/subnormal underflow).
pub(crate) fn exact_prod_pair_eq(a: f64, b: f64, c: f64, d: f64) -> bool {
    if !(a.is_finite() && b.is_finite() && c.is_finite() && d.is_finite()) {
        return false;
    }
    if b == d {
        return a == c || b == 0.0;
    }
    matches!(
        (two_prod_exact(a, b), two_prod_exact(c, d)),
        (Some(p1), Some(p2)) if p1 == p2
    )
}

/// Exact real-number check `a * b == target` (zero rounding error over `ℝ`).
pub(crate) fn exact_prod_eq(a: f64, b: f64, target: f64) -> bool {
    if !a.is_finite() || !b.is_finite() || !target.is_finite() {
        return false;
    }
    if b == 1.0 {
        return a == target;
    }
    if a == 0.0 || b == 0.0 {
        return target == 0.0;
    }
    two_prod_exact(a, b).is_some_and(|(hi, lo)| hi == target && lo == 0.0)
}

/// Exact projective equality of two positive-weight homogeneous points over `ℝ`:
/// `a[k] * b[3] == b[k] * a[3]` for `k = 0..3` with ZERO rounding tolerance.
pub(crate) fn exact_hom_eq(a: H, b: H) -> bool {
    if !(a[3].is_finite() && b[3].is_finite() && a[3] > 0.0 && b[3] > 0.0) {
        return false;
    }
    if a[3] == b[3] {
        return a[0] == b[0] && a[1] == b[1] && a[2] == b[2];
    }
    for (&ak, &bk) in a.iter().take(3).zip(b.iter().take(3)) {
        let (Some(p1), Some(p2)) = (two_prod_exact(ak, b[3]), two_prod_exact(bk, a[3])) else {
            return false;
        };
        if p1 != p2 {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active_closed_axis_fixture(transpose: bool) {
        let positions = [(0.0, 0.0), (1.0, 0.0), (-1.0, 1.0), (0.0, 0.0)];
        let (poles, degree, count) = if transpose {
            (
                [0.0, 1.0]
                    .into_iter()
                    .flat_map(|y| positions.map(|(x, z)| [x, y, z]))
                    .collect(),
                [1, 3],
                [2, 4],
            )
        } else {
            (
                positions
                    .into_iter()
                    .flat_map(|(x, z)| [[x, 0.0, z], [x, 1.0, z]])
                    .collect(),
                [3, 1],
                [4, 2],
            )
        };
        let knot = |d: usize| [vec![0.0; d + 1], vec![1.0; d + 1]].concat();
        let patch = Patch {
            poles,
            u_degree: degree[0],
            v_degree: degree[1],
            u_count: count[0],
            v_count: count[1],
            u_knots: knot(degree[0]),
            v_knots: knot(degree[1]),
            weights: None,
            analytic: None,
        };
        assert_eq!(patch.closed(), [!transpose, transpose]);
        let side = Side::from_patch(&patch, 0).unwrap();
        let (uv, other) = if transpose {
            ((0.5, 0.0), (0.5, 1.0))
        } else {
            ((0.0, 0.5), (1.0, 0.5))
        };
        let p = [0.0, 0.5, 0.0];
        assert_eq!(side.at(uv.0, uv.1).0, p);
        assert_eq!(side.at(other.0, other.1).0, p);
        let clipped = side.conditional_axis_margin_err_on_hull(&[p], uv, 0.0, true);
        let periodic = side.conditional_axis_margin_err_on_hull(&[p], uv, 0.0, false);
        eprintln!("active seam evidence transpose={transpose}: clipped={clipped:?}; periodic={periodic:?}");
        assert!(periodic.is_some_and(|(u, v)| if transpose { v == 0.0 } else { u == 0.0 }));
        assert!(
            clipped.is_none_or(|(u, v)| if transpose { v >= 1.0 } else { u >= 1.0 }),
            "active seam proof regression: a literal endpoint was dropped: {clipped:?}"
        );
    }

    #[test]
    fn astra_proof_regression_closed_u_with_active_clip_keeps_both_preimages() {
        active_closed_axis_fixture(false);
    }

    #[test]
    fn astra_proof_regression_closed_v_with_active_clip_keeps_both_preimages() {
        active_closed_axis_fixture(true);
    }

    #[test]
    fn astra_proof_regression_projected_seam_row_gain_encloses_actual_chart() {
        // [u_x,u_y] has a squared norm at the subnormal rounding edge.
        let h = f64::from_bits(0x1e63_8000_0000_0000);
        let (q1, q2, c) = proj_chart_inverse([h, h, 0.0], [-1.0, 0.25, 0.0]).unwrap();
        let row = c[0];
        // Squared length = (225 + 3721)/4096 < 1; directed dot gives a
        // lower bound for the required Euclidean projection gain of this row.
        let d: V3 = [15.0 / 64.0, 61.0 / 64.0, 0.0];
        let d_ivl = d.map(|x| (x, x));
        let lower = add_ivl_inv(
            scale_ivl_inv(row[0], dot_ivl_inv(q1, d_ivl)),
            scale_ivl_inv(row[1], dot_ivl_inv(q2, d_ivl)),
        )
        .0;
        let bound = seam_projected_row_bound(row, q1, q2);
        assert!(lower.is_finite() && lower > 0.0);
        eprintln!("gain subcertificate: bound={bound:e}; directed required gain >= {lower:e}");
        assert!(
            bound >= lower,
            "projected seam proof regression: understated gain"
        );
    }

    #[test]
    fn astra_proof_regression_underflow_axis_cannot_exclude_a_touching_hull() {
        let h = f64::from_bits(0x1e63_8000_0000_0000);
        let s = f64::from_bits(0x1de0_0000_0000_0000);
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let patch = Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles: vec![
                [0.0, 0.0, 0.0],
                [0.0, -s, 0.0],
                [-s, 0.0, 0.0],
                [-s, -s, 0.0],
            ],
            weights: None,
            u_knots: knots.clone(),
            v_knots: knots,
            analytic: None,
        };
        let side = Side::from_patch(&patch, 0).unwrap();
        let pts = [[h; 3], [h; 3]];
        // P(0, 0) belongs to the closed h-padded hull.
        assert_eq!(side.at(0.0, 0.0).0, [0.0; 3]);
        let outside = side.hull_strictly_outside(&pts, h, None);
        eprintln!("subnormal slab evidence: outside={outside}");
        assert!(
            !outside,
            "slab proof regression: pruned a true touching origin"
        );
    }

    #[test]
    fn astra_nonproportional_closed_seam_cannot_claim_control_point_gap() {
        for exponent in [-40, -41] {
            nonproportional_closed_seam_fixture(det::powi(2.0, exponent));
        }
    }

    fn nonproportional_closed_seam_fixture(delta: f64) {
        let mut patch = Patch {
            u_degree: 2,
            v_degree: 1,
            u_count: 3,
            v_count: 2,
            poles: [0.0, 1.0, 0.0]
                .into_iter()
                .flat_map(|x| [[x, 0.0, 0.0], [x, 1.0, 0.0]])
                .collect(),
            weights: Some(vec![1.0, 1.0, 1.0, 1.0, 1.0, 1.0 + delta]),
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        assert!(patch.closed()[0]);
        let make_side = |p: &Patch| Side::from_patch(p, 0).unwrap();
        let side = make_side(&patch);
        // Same projected poles, but at v=1/2 the jump is δ/(4+2δ).
        assert!(side.u_seam_jump.is_infinite());

        // A single scale for the entire edge leaves the parameterization unchanged.
        patch.weights = Some(vec![1.0, 1.0, 1.0, 1.0, 1.0 + delta, 1.0 + delta]);
        assert!(patch.closed()[0]);
        assert_eq!(make_side(&patch).u_seam_jump, 0.0);

        // Preserve the supported nonzero case, not just zero or infinity.
        // Both equal displacement components survive the common weight scale.
        patch.poles[4][0] = delta / 4.0;
        patch.poles[5][0] = delta / 4.0;
        patch.poles[4][2] = delta / 4.0;
        patch.poles[5][2] = delta / 4.0;
        assert!(patch.closed()[0]);
        let jump = make_side(&patch).u_seam_jump;
        let actual = (delta / 4.0) * 2.0_f64.sqrt();
        assert!(jump >= actual && jump < 2.0 * actual);
    }

    #[test]
    fn an_approximately_closed_slit_is_not_an_exact_ellipse_seam() {
        let tube = |gap, single_span| Patch {
            u_degree: if single_span { 4 } else { 1 },
            v_degree: 1,
            u_count: 5,
            v_count: 2,
            poles: [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0), (0.0, gap)]
                .into_iter()
                .flat_map(|(x, y)| [[x, y, 0.0], [x, y, 1.0]])
                .collect(),
            weights: None,
            u_knots: if single_span {
                vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0]
            } else {
                vec![0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0]
            },
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let make_side = |patch: &Patch| {
            Side::with_hom_pieces(patch, 0, patch.bezier_pieces(0).unwrap(), None).unwrap()
        };
        for single_span in [false, true] {
            let slit = tube(det::powi(2.0, -45), single_span);
            let closed = tube(0.0, single_span);
            assert!(slit.closed()[0]);
            assert!(!make_side(&slit).eligible_for_certified_ellipse_clip());
            assert!(make_side(&closed).eligible_for_certified_ellipse_clip());
        }
    }

    /// `P(u, v) = (u^2, v, (u + δ)^2)` on `[0, 1]^2` with `δ = 2^-20`,
    /// queried at exact interior point `p = P(δ, 1/2)` with wrong-branch seed `(-δ, 1/2)`:
    /// the projected residual `Q^T(P - p)` is identically zero and contracts locally, yet
    /// `n · (P - p) = -4 δ^2 != 0` and `(δ, 1/2) ∈ [0, 1]^2` is the true preimage.
    /// `Side::margin_err` MUST refuse the wrong branch (`None`) and certify the true branch!
    #[test]
    fn directed_slice_proves_incidence_of_two_affine_faces() {
        let patch = |poles| Patch {
            u_degree: 1,
            v_degree: 1,
            u_count: 2,
            v_count: 2,
            poles,
            weights: None,
            u_knots: vec![0.0, 0.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let a = patch(vec![
            [0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [1.0, 1.0, 0.0],
        ]);
        let b = patch(vec![
            [0.0, 0.5, -0.5],
            [0.0, 0.5, 0.5],
            [1.0, 0.5, -0.5],
            [1.0, 0.5, 0.5],
        ]);
        let sides = [
            Side::from_patch(&a, 0).unwrap(),
            Side::from_patch(&b, 1).unwrap(),
        ];
        assert!(certify_surface_pair_slice_4d(
            &sides,
            (0.5, 0.5),
            (0.5, 0.5),
            [0.5, 0.5, 0.0],
            [1.0, 0.0, 0.0],
            1e-6
        ));
    }

    #[test]
    fn projected_wrong_branch_refused() {
        let delta = det::powi(2.0, -20);
        // Quadratic Bernstein form of x(u) = u^2: [0, 0, 1]
        // Quadratic Bernstein form of z(u) = (u + δ)^2 = δ^2 + 2δ u + u^2:
        //   b0 = δ^2, b1 = δ^2 + δ, b2 = δ^2 + 2δ + 1
        let bx = [0.0_f64, 0.0, 1.0];
        let bz = [
            delta * delta,
            delta * delta + delta,
            delta * delta + 2.0 * delta + 1.0,
        ];
        let mut poles = Vec::with_capacity(6);
        for (&x, &z) in bx.iter().zip(&bz) {
            poles.push([x, 0.0, z]);
            poles.push([x, 1.0, z]);
        }
        let patch = Patch {
            u_degree: 2,
            v_degree: 1,
            u_count: 3,
            v_count: 2,
            poles,
            weights: None,
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces = patch.bezier_pieces(0).unwrap();
        let side = Side::with_hom_pieces(&patch, 0, pieces, None).unwrap();
        let p = [delta * delta, 0.5, 4.0 * delta * delta];
        assert!(
            side.conditional_margin_err(p, (-delta, 0.5)).is_none(),
            "projected wrong-branch seed (-δ, 1/2) MUST be refused by Side::conditional_margin_err"
        );
        assert!(
            side.conditional_margin_err_with_tol(
                p,
                (-delta, 0.5),
                256.0 * f64::EPSILON * side.size
            )
            .is_none(),
            "projected wrong-branch seed (-δ, 1/2) MUST ALSO be refused under NURBS tolerance"
        );
        let good_err = side.conditional_margin_err(p, (delta, 0.5));
        assert!(
            good_err.is_some_and(|e| e < 0.25 * delta),
            "true preimage (+δ, 1/2) must be certified cleanly, got {good_err:?}"
        );
    }

    /// cubic cusp `B(u, v) = (u^2, v, u^3)` restricted to `[0, 1]^2`
    /// queried at an off-patch point `p = (+δ^2, 1/2, -δ^3)` (`B(-δ, 1/2)` outside `[0, 1]^2`)
    /// with interior seed `(+δ, 1/2)`: normal distance is `2 δ^3 = 2e-12`, so
    /// `conditional_margin_err` (and `conditional_margin_err_with_tol` at `256 * eps * size`)
    /// MUST refuse (`None`), never accepting an off-patch point as inside.
    #[test]
    fn off_patch_cubic_cusp_refused_by_margin_err() {
        let delta = 1e-4_f64;
        // Degree-3 Bernstein coefficients on [0, 1]:
        //   x(u) = u^2 -> [0, 0, 1/3, 1]
        //   z(u) = u^3 -> [0, 0, 0, 1]
        let bx = [0.0_f64, 0.0, 1.0 / 3.0, 1.0];
        let bz = [0.0_f64, 0.0, 0.0, 1.0];
        let mut poles = Vec::with_capacity(8);
        for (&x, &z) in bx.iter().zip(&bz) {
            poles.push([x, 0.0, z]);
            poles.push([x, 1.0, z]);
        }
        let patch = Patch {
            u_degree: 3,
            v_degree: 1,
            u_count: 4,
            v_count: 2,
            poles,
            weights: None,
            u_knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces = patch.bezier_pieces(0).unwrap();
        let side = Side::with_hom_pieces(&patch, 0, pieces, None).unwrap();
        let p_off = [delta * delta, 0.5, -delta * delta * delta];
        assert!(
            side.conditional_margin_err(p_off, (delta, 0.5)).is_none(),
            "off-patch point B(-δ, 1/2) MUST be refused by conditional_margin_err at (+δ, 1/2)"
        );
        assert!(
            side.conditional_margin_err_with_tol(
                p_off,
                (delta, 0.5),
                256.0 * f64::EPSILON * side.size
            )
            .is_none(),
            "off-patch point B(-δ, 1/2) MUST be refused at 256*eps*size tolerance"
        );
    }

    /// unit-weight degree-(2, 1) patch `P(s, t) = (s, t, 8192 (s - 1/2)^2)`
    /// (Bernstein z controls `[2048, -2048, 2048]` in `s`), queried at `p = (1/2, 1/2, -2e)`
    /// with `e = 2^-13`, `p_err = e`, seed `(1/2, 1/2)`. The MVT normal interval spans zero,
    /// yet the entire query box lies below `z = 0` while `P >= 0`. The tightened
    /// necessary filter in `conditional_margin_err_with_tol` MUST reject it, and
    /// `point_strictly_outside` proves it apart.
    #[test]
    fn parabolic_normal_mvt_does_not_certify_off_surface_hit() {
        let bx = [0.0_f64, 0.5, 1.0];
        let bz = [2048.0_f64, -2048.0, 2048.0];
        let mut poles = Vec::with_capacity(6);
        for (&x, &z) in bx.iter().zip(&bz) {
            poles.push([x, 0.0, z]);
            poles.push([x, 1.0, z]);
        }
        let patch = Patch {
            u_degree: 2,
            v_degree: 1,
            u_count: 3,
            v_count: 2,
            poles,
            weights: None,
            u_knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces = patch.bezier_pieces(0).unwrap();
        let side = Side::with_hom_pieces(&patch, 0, pieces, None).unwrap();
        let e = det::powi(2.0, -13);
        let p = [0.5, 0.5, -2.0 * e];
        assert!(
            side.conditional_margin_err_with_tol(p, (0.5, 0.5), e)
                .is_none(),
            "off-surface parabolic query p=(1/2, 1/2, -2e), p_err=e MUST be rejected"
        );
        assert!(
            side.point_strictly_outside(p, 0.25 * e, None),
            "query box below z=0 must be certifiably outside P >= 0"
        );
    }

    /// genuine bit-exact directed rounding never collapses an
    /// underflowing nonzero product (`2^-600 * 2^-600`) to `[0, 0]`.
    #[test]
    fn directed_rounding_underflow_never_collapses_to_zero() {
        let tiny = det::powi(2.0, -600);
        let pos = mul_ivl_inv((tiny, tiny), (tiny, tiny));
        assert_eq!(pos.0, 0.0);
        assert!(
            pos.1 > 0.0,
            "positive underflowing product must round up strictly above zero, got {pos:?}"
        );
        let neg = mul_ivl_inv((-tiny, -tiny), (tiny, tiny));
        assert!(
            neg.0 < 0.0,
            "negative underflowing product must round down strictly below zero, got {neg:?}"
        );
        assert_eq!(neg.1, 0.0);
        let exact_zero = mul_ivl_inv((0.0, 0.0), (tiny, tiny));
        assert_eq!(exact_zero, (0.0, 0.0));
    }

    /// quartic fold `P(u, v) = ((u + δ)^4 / (32 δ^3), v, 0)` at `u = δ`
    /// has unit `∂x/∂u`, residual `< 0.5 δ` to `p = (0, 0, 0)`, yet true inverse at `u = -δ/2`
    /// (`1.5 δ` away, outside `[0, 1]^2`). `Side::margin_err` MUST NOT certify an error `< 1.5 δ`
    /// (it must return `None` when Krawczyk fails to contract across the fold at `u = -δ`).
    #[test]
    fn quartic_fold_margin_err_refuses_unverified_iterate() {
        let delta = 1e-4_f64;
        // Express f(u) = (u + δ)^4 / (32 δ^3) on u ∈ [0, 1] in degree-4 Bernstein basis.
        // Power coeffs c_k of u^k: C(4, k) * δ^(4-k) / (32 δ^3).
        let c = [
            delta / 32.0,
            4.0 / 32.0,
            6.0 / (32.0 * delta),
            4.0 / (32.0 * delta * delta),
            1.0 / (32.0 * delta * delta * delta),
        ];
        // Convert power basis c[0..5] to degree-4 Bernstein basis b[i] = Σ_{k=0}^i C(i,k)/C(4,k) c_k.
        let binom = |n: usize, k: usize| -> f64 {
            let mut r = 1.0;
            for j in 0..k {
                r = r * (n - j) as f64 / (j + 1) as f64;
            }
            r
        };
        let mut bx = [0.0_f64; 5];
        for i in 0..5 {
            let mut s = 0.0;
            for (k, &ck) in c.iter().enumerate().take(i + 1) {
                s += (binom(i, k) / binom(4, k)) * ck;
            }
            bx[i] = s;
        }
        let mut poles = Vec::with_capacity(10);
        for &x in &bx {
            poles.push([x, 0.0, 0.0]);
            poles.push([x, 1.0, 0.0]);
        }
        let patch = Patch {
            u_degree: 4,
            v_degree: 1,
            u_count: 5,
            v_count: 2,
            poles,
            weights: None,
            u_knots: vec![0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0],
            v_knots: vec![0.0, 0.0, 1.0, 1.0],
            analytic: None,
        };
        let pieces = patch.bezier_pieces(0).unwrap();
        let side = Side::with_hom_pieces(&patch, 0, pieces, None).unwrap();
        let p_target = [0.0, 0.5, 0.0];
        let err = side.conditional_margin_err(p_target, (delta, 0.5));
        assert!(
            err.is_none_or(|e| e >= 1.5 * delta),
            "conditional_margin_err understated error across quartic fold (true distance 1.5δ = {:e}): {err:?}",
            1.5 * delta
        );
    }
}
