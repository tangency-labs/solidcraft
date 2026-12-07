//! A patch ready to have points of its surface inverted onto it: the
//! parameters of a point, found by Newton on the right Bézier piece, free to
//! run past the patch's boundary where the exact surface goes on. The piece
//! comes from a hint (the previous point along a curve) or, failing that, from
//! `ImplicitCAM`'s certified closest point.

use solidcore::math::det;

use crate::patches::geom3::V3 as Exact3;
use crate::patches::surface3::{NurbsSurf, Surf};

use crate::patches::patch::Patch;
use crate::patches::piece::{
    add_dn, add_up, box_of, boxes_apart, cross, curve_hull, div_dn, div_up, dot, mul_dn, mul_up,
    next_up_1ulp, norm, restrict_curve, scale, slab_apart, sub, sub_dn, sub_up, Bounds3, HIvl,
    Piece, H, V3,
};
use crate::patches::small::{solve_regularized, System};
use crate::patches::Error;

/// A knot rectangle: [u0, u1] x [v0, v1].
type Rect = (f64, f64, f64, f64);

/// Margin-strip radius in ULPs of `min_stretch` (matching `trace2d::MARGIN_STRIP_ULPS`).
const COLLAR_STRIP_ULPS: f64 = 512.0;

/// A single rational Bézier boundary curve segment of a patch together with a
/// certified lower bound on the owning patch's normalized domain Jacobian
/// minimum singular value across a two-sided collar `[-cert_hw, +cert_hw]`
/// (`cert_hw >= 1e-10`) around that edge (`0.0` if not proved strictly positive),
/// with global same-branch separation certified across all pieces of the patch.
#[derive(Clone, Debug)]
pub(crate) struct EdgeCarrier {
    pub curve: Vec<H>,
    pub min_stretch: f64,
    /// Boundary side index (`0`: `u = u0`, `1`: `u = u1`, `2`: `v = v0`, `3`: `v = v1`).
    pub side_edge: usize,
    /// Owning span index in `Side::pieces` when constructed from `Side::boundary_carriers`.
    pub piece_idx: Option<usize>,
    /// Whether the owning piece was extracted bit-exactly with ZERO rounding from the
    /// authoritative input `Patch` (`piece.is_exact_from_patch()`).
    pub exact_from_patch: bool,
    /// Certified 3D Cartesian preprocessing error bound (`hom_cartesian_err`) on `curve`
    /// relative to the authoritative `Patch` (`0.0` when `exact_from_patch`).
    pub hom_err_3d: f64,
    /// Certified componentwise homogeneous preprocessing error bound on `curve`.
    pub hom_err: [f64; 4],
    /// Optional per-control-point homogeneous error bounds along `curve`.
    pub c_err: Option<Vec<[f64; 4]>>,
}

/// An exact coordinate (or collapsed-pole axial) carrier plane paired with the
/// exact original rational Bézier edge segments that lie in it, retained as a
/// fallback whenever a sweep lies in (or cannot be resolved against) the plane.
#[derive(Clone, Debug)]
pub(crate) struct PlaneCarrier {
    pub origin: V3,
    pub normal: V3,
    pub fallback_edges: Vec<EdgeCarrier>,
}

/// Exact 3D boundary carriers of a patch (or single Bézier piece) used to
/// locate every parameter where an intersection curve meets its boundary:
/// verified transversal cutting planes (with their finite fallback edges) and
/// any residual curved or non-planar rational Bézier boundary segments.
#[derive(Clone, Debug, Default)]
pub(crate) struct BoundaryCarriers {
    pub planes: Vec<PlaneCarrier>,
    pub edges: Vec<EdgeCarrier>,
}

pub(crate) struct Side {
    pub index: usize,
    pieces: Vec<Piece>,
    nurbs: NurbsSurf,
    pub analytic: Option<Surf>,
    pub domain: [f64; 4],
    /// Whether the patch closes on itself in u and in v (a seam).
    pub closed: [bool; 2],
    /// Which of the four domain edges (u=u0, u=u1, v=v0, v=v1) are collapsed to a single point.
    collapsed: [bool; 4],
    /// Whether all adjacent pieces across interior knots meet with exact projective
    /// equality (`edges_exact_equal`), and the maximum 3D seam jump across closed
    /// periodic `u` and `v` seams (`0.0` when exact, `f64::INFINITY` if discontinuous).
    interior_exact: bool,
    u_seam_jump: f64,
    v_seam_jump: f64,
    /// The patch's size, for the inversion's own check.
    pub size: f64,
}

impl Side {
    /// The patch, with its Bézier pieces (made once by the caller, who has them).
    #[cfg(test)]
    pub fn with_pieces(patch: &Patch, index: usize, pieces: Vec<Piece>) -> Result<Self, Error> {
        Self::with_hom_pieces(patch, index, pieces, None)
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
        let collapsed = detect_collapsed_edges(patch, &pieces, domain, hom_net);
        let (interior_exact, u_seam_jump, v_seam_jump) =
            check_pieces_continuity(patch, &pieces, domain, closed, size, hom_net);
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
        // Where it does not reproduce the point the parameters are unknown: never
        // accept a closest point on a smooth region or non-collapsed boundary edge
        // (an ill-conditioned patch can pass a residual check while turning outside
        // into inside). Only accept `hit` directly on a verified collapsed pole/apex
        // edge where Newton's Jacobian is algebraically singular.
        match self.newton_from(p, hit.u, hit.v) {
            Some((uv, true)) => Some(uv),
            _ if self.on_collapsed_edge((hit.u, hit.v))
                && norm(sub(self.at(hit.u, hit.v).0, p)) <= 1e-12 * self.size =>
            {
                Some((hit.u, hit.v))
            }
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

    /// Returns the certified closest-point parameter seed on `self.nurbs`, used
    /// only as a Newton starting seed (never trusted without exact verification).
    pub(crate) fn closest_uv(&self, p: V3) -> Option<(f64, f64)> {
        self.nurbs
            .closest(Exact3::new(p[0], p[1], p[2]), f64::INFINITY)
            .map(|hit| (hit.u, hit.v))
    }

    /// Solves the exact 3×3 surface-surface incidence system
    /// `piece_a(s, t) = self(u, v)` holding the swept coordinate (`s` when
    /// `dir == 0`, `t` when `dir == 1`) fixed and starting from `(s0, t0)` and
    /// `hint = (u0, v0)`. Recovers full-precision `(s, t, u, v)` when an implicit
    /// algebraic form is singular along a double curve / C0 closed seam (where
    /// `g(s, t) = 0` has a double root with `O(sqrt(eps))` error), without ever
    /// clamping or relaxing open domain boundaries.
    pub(crate) fn polish_iso_hit(
        &self,
        piece_a: &Piece,
        dir: usize,
        s0: f64,
        t0: f64,
        hint: (f64, f64),
    ) -> Option<((f64, f64), (f64, f64))> {
        let y0 = if dir == 0 { t0 } else { s0 };
        let (mut y, mut u, mut v) = (y0, hint.0, hint.1);
        let d = self.domain;
        let (su, sv) = (d[1] - d[0], d[3] - d[2]);
        if !(su > 0.0 && sv > 0.0 && su.is_finite() && sv.is_finite()) {
            return None;
        }
        for _ in 0..4 {
            let pb = self.piece_at(u, v)?;
            let (du, dv) = (pb.u1 - pb.u0, pb.v1 - pb.v0);
            if !(du > 0.0 && dv > 0.0 && du.is_finite() && dv.is_finite()) {
                return None;
            }
            let (mut bu, mut bv) = ((u - pb.u0) / du, (v - pb.v0) / dv);
            for _ in 0..30 {
                let (sa, ta) = if dir == 0 { (s0, y) } else { (y, t0) };
                let ea = piece_a.evaluate(sa, ta);
                let eb = pb.evaluate(bu, bv);
                let da = if dir == 0 { ea.dt } else { ea.ds };
                let r = sub(ea.point, eb.point);
                let mut sys = System::new(3, 3);
                for ((row, rk), (((&dak, &dsk), &dtk), &rv)) in sys
                    .j
                    .iter_mut()
                    .zip(&mut sys.r)
                    .zip(da.iter().zip(&eb.ds).zip(&eb.dt).zip(&r))
                {
                    *row = [-dak, dsk, dtk, 0.0];
                    *rk = rv;
                }
                let damping = 1e-24 * (dot(da, da) + dot(eb.ds, eb.ds) + dot(eb.dt, eb.dt));
                let step = solve_regularized(&sys, damping)?;
                y += step[0];
                bu += step[1];
                bv += step[2];
                if !(y.is_finite() && bu.is_finite() && bv.is_finite())
                    || bu.abs() > 3.0
                    || bv.abs() > 3.0
                    || (y - y0).abs() > 1e-3
                {
                    return None;
                }
                if step[0].abs().max(step[1].abs()).max(step[2].abs()) < 1e-15 {
                    break;
                }
            }
            u = pb.u0 + bu * du;
            v = pb.v0 + bv * dv;
            let in_domain = (d[0]..=d[1]).contains(&u) && (d[2]..=d[3]).contains(&v);
            let slack = 1e-12;
            let in_piece = u >= pb.u0 - slack
                && u <= pb.u1 + slack
                && v >= pb.v0 - slack
                && v <= pb.v1 + slack;
            if !in_domain || in_piece {
                break;
            }
        }
        if (y - y0).abs() > 1e-4 {
            return None;
        }
        if !(-4.0 * f64::EPSILON..=1.0 + 4.0 * f64::EPSILON).contains(&y) {
            return None;
        }
        y = y.clamp(0.0, 1.0);
        // Wrap/snap closed periodic seam coordinates into `[d_lo, d_hi]` only on
        // axes explicitly marked `closed` (never an open domain boundary).
        if self.closed[0] {
            if u < d[0] && d[0] - u <= 1e-12 * su {
                u = d[0];
            } else if u > d[1] && u - d[1] <= 1e-12 * su {
                u = d[1];
            } else if u < d[0] || u > d[1] {
                u = d[0] + (u - d[0]).rem_euclid(su);
            }
        }
        if self.closed[1] {
            if v < d[2] && d[2] - v <= 1e-12 * sv {
                v = d[2];
            } else if v > d[3] && v - d[3] <= 1e-12 * sv {
                v = d[3];
            } else if v < d[2] || v > d[3] {
                v = d[2] + (v - d[2]).rem_euclid(sv);
            }
        }
        let (sa, ta) = if dir == 0 { (s0, y) } else { (y, t0) };
        let pa = piece_a.evaluate(sa, ta).point;
        let pb_pt = self.at(u, v).0;
        if !(pa.iter().all(|x| x.is_finite()) && pb_pt.iter().all(|x| x.is_finite())) {
            return None;
        }
        if norm(sub(pa, pb_pt)) > 1e-12 * self.size {
            return None;
        }
        Some(((sa, ta), (u, v)))
    }

    /// Parameters a little outside the domain clamped onto a proved collapsed
    /// pole/apex edge, when the clamped pole names the same point `p`: never
    /// proximity-snaps an ordinary non-collapsed boundary edge.
    pub fn clamped(&self, p: V3, (u, v): (f64, f64)) -> Option<(f64, f64)> {
        let d = self.domain;
        let uv = (u.clamp(d[0], d[1]), v.clamp(d[2], d[3]));
        (self.on_collapsed_edge(uv) && norm(sub(self.at(uv.0, uv.1).0, p)) <= 1e-9 * self.size)
            .then_some(uv)
    }

    /// Certified edge collar `min_stretch` for a single subdivided sub-piece `sub`
    /// of this patch (used by `trace_local` so sub-piece boundary edges carry a
    /// verified normalized Jacobian stretch lower bound).
    pub fn certified_subpiece_edge_min_stretch(&self, sub: &Piece, e: usize) -> f64 {
        certified_edge_min_stretch(&[sub.clone_shallow()], 0, e, self.domain)
    }

    /// Conditional outward upper bound on the normalized domain-margin error of an
    /// inverted `(u, v)` for exact 3D surface point `p` (`p_err = 0.0`).
    ///
    /// **Conditional semantics:** proves only that *if* a point `q_true = P_B(u_true, v_true)`
    /// in `self.domain` lies within `B_∞(p, 0.0)`, then `|m(u_true, v_true) - m(u, v)| <= err`.
    /// Callers MUST NOT certify `Inside` without a separate constructive incidence witness
    /// (`certify_iso_hit_3d`, `certify_iso_crossing_ivt`, or `certify_exact_coincident_edge_in_domain`).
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

    /// Helper: checks exact directed affine domain/clip image of `[bu_lo, bu_hi] × [bv_lo, bv_hi]`
    /// on concrete Bézier piece `pb`, requiring strict interior on every non-coincident active
    /// boundary axis and closed containment on proved coincident boundary edges.
    fn piece_box_in_domain(
        &self,
        pb: &Piece,
        bu_ivl: (f64, f64),
        bv_ivl: (f64, f64),
        clip: Option<[f64; 4]>,
        coincident_edges: [bool; 4],
    ) -> bool {
        let Some(u_ivl) = piece_param_ivl(bu_ivl, pb.u0, pb.u1) else {
            return false;
        };
        let Some(v_ivl) = piece_param_ivl(bv_ivl, pb.v0, pb.v1) else {
            return false;
        };
        self.domain_box_in_bounds(u_ivl, v_ivl, clip, coincident_edges)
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

    /// 3×3 Clarke/Brouwer Krawczyk ray-projection solver in domain coordinates `(u, v)`
    /// for a SINGLE exact point `pa_ivl`: solves `Ψ(u, v, λ) = P_B(u, v) - λ n - p_a = 0`
    /// in bit-exact directed interval arithmetic (crossing exact zero-jump interior knots
    /// cleanly via `deriv_bounds_domain`). Its Jacobian `[P_Bu, P_Bv, -n]` is nonsingular
    /// even when `n_A ∥ n_B`. Returns certified `((u_lo, u_hi), (v_lo, v_hi), (λ_lo, λ_hi))`.
    #[allow(clippy::type_complexity)]
    pub(crate) fn certify_ray_at_point_domain(
        &self,
        uv_seed: (f64, f64),
        n: V3,
        pa_ivl: Bounds3,
    ) -> Option<((f64, f64), (f64, f64), (f64, f64))> {
        let d = self.domain;
        let (su, sv) = (d[1] - d[0], d[3] - d[2]);
        if !(su > 0.0 && sv > 0.0 && su.is_finite() && sv.is_finite()) {
            return None;
        }
        let can_u = self.can_wrap_axis(0).is_some();
        let can_v = self.can_wrap_axis(1).is_some();
        let pa_mid = [
            0.5 * (pa_ivl[0].0 + pa_ivl[0].1),
            0.5 * (pa_ivl[1].0 + pa_ivl[1].1),
            0.5 * (pa_ivl[2].0 + pa_ivl[2].1),
        ];
        let mut u = uv_seed.0;
        let mut v = uv_seed.1;
        let (p_init, _, _) = self.eval_domain(u, v)?;
        let mut lam = dot(sub(p_init, pa_mid), n);
        if !lam.is_finite() {
            return None;
        }
        let u_pad = if can_u { 0.05 * su } else { 0.0 };
        let v_pad = if can_v { 0.05 * sv } else { 0.0 };
        for _ in 0..6 {
            let Some((pt, ju, jv)) = self.eval_domain(u, v) else {
                break;
            };
            let rhs = sub(sub(pt, scale(n, lam)), pa_mid);
            if norm(rhs) <= 1e-15 * self.size.max(1.0) {
                break;
            }
            let Some(c_inv) = invert_3x3([ju, jv, [-n[0], -n[1], -n[2]]]) else {
                break;
            };
            let d0 = dot(c_inv[0], rhs);
            let d1 = dot(c_inv[1], rhs);
            let d2 = dot(c_inv[2], rhs);
            if !(d0.is_finite() && d1.is_finite() && d2.is_finite()) {
                break;
            }
            let (nu, nv, nlam) = (u - d0, v - d1, lam - d2);
            if !(nu >= d[0] - u_pad
                && nu <= d[1] + u_pad
                && nv >= d[2] - v_pad
                && nv <= d[3] + v_pad)
            {
                break;
            }
            u = nu;
            v = nv;
            lam = nlam;
        }
        if !(u.is_finite() && v.is_finite() && lam.is_finite()) {
            return None;
        }
        let pb_ivl = self.eval_ivl_domain(u, v)?;
        let (_, ju0, jv0) = self.eval_domain(u, v)?;
        let c_inv = invert_3x3([ju0, jv0, [-n[0], -n[1], -n[2]]])?;
        let phi0: Bounds3 = [
            sub_ivl_inv(
                sub_ivl_inv(pb_ivl[0], scale_ivl_inv(lam, (n[0], n[0]))),
                pa_ivl[0],
            ),
            sub_ivl_inv(
                sub_ivl_inv(pb_ivl[1], scale_ivl_inv(lam, (n[1], n[1]))),
                pa_ivl[1],
            ),
            sub_ivl_inv(
                sub_ivl_inv(pb_ivl[2], scale_ivl_inv(lam, (n[2], n[2]))),
                pa_ivl[2],
            ),
        ];
        let mut r0 = [0.0_f64; 3];
        for (slot, c_row) in r0.iter_mut().zip(&c_inv) {
            let s01 = add_ivl_inv(
                scale_ivl_inv(c_row[0], phi0[0]),
                scale_ivl_inv(c_row[1], phi0[1]),
            );
            let s012 = add_ivl_inv(s01, scale_ivl_inv(c_row[2], phi0[2]));
            *slot = max_abs_ivl_inv(s012);
        }
        if !r0.iter().all(|x| x.is_finite()) {
            return None;
        }
        let lam_scale = lam.abs().max(self.size).max(1.0);
        let tight_floors = [
            mul_up(f64::EPSILON, u.abs()).max(f64::MIN_POSITIVE),
            mul_up(f64::EPSILON, v.abs()).max(f64::MIN_POSITIVE),
            mul_up(f64::EPSILON, lam.abs()).max(f64::MIN_POSITIVE),
        ];
        let floors = [
            mul_up(f64::EPSILON, u.abs()).max(1e-18),
            mul_up(f64::EPSILON, v.abs()).max(1e-18),
            mul_up(f64::EPSILON, lam_scale).max(1e-18),
        ];
        let r0_rel = (r0[0] / su).max(r0[1] / sv).max(r0[2] / lam_scale);
        let lam_quarter = if lam == 0.0 {
            tight_floors[2]
        } else {
            mul_dn(0.25, lam.abs()).max(tight_floors[2])
        };
        let candidates: [[f64; 3]; 7] = [
            [
                mul_up(1.5, r0[0]).max(tight_floors[0]),
                mul_up(1.5, r0[1]).max(tight_floors[1]),
                mul_up(1.5, r0[2]).max(tight_floors[2]),
            ],
            [
                mul_up(4.0, r0[0]).max(tight_floors[0]),
                mul_up(4.0, r0[1]).max(tight_floors[1]),
                mul_up(4.0, r0[2]).max(tight_floors[2]),
            ],
            [
                mul_up(4.0, r0[0]).max(tight_floors[0]),
                mul_up(4.0, r0[1]).max(tight_floors[1]),
                mul_up(4.0, r0[2]).max(lam_quarter),
            ],
            [
                mul_up(1.5, r0[0]).max(floors[0]),
                mul_up(1.5, r0[1]).max(floors[1]),
                mul_up(1.5, r0[2]).max(floors[2]),
            ],
            [
                mul_up(4.0, r0[0]).max(floors[0]),
                mul_up(4.0, r0[1]).max(floors[1]),
                mul_up(4.0, r0[2]).max(floors[2]),
            ],
            [
                mul_up(1.5, mul_up(r0_rel, su)).max(floors[0]),
                mul_up(1.5, mul_up(r0_rel, sv)).max(floors[1]),
                mul_up(1.5, mul_up(r0_rel, lam_scale)).max(floors[2]),
            ],
            [
                mul_up(4.0, mul_up(r0_rel, su)).max(floors[0]),
                mul_up(4.0, mul_up(r0_rel, sv)).max(floors[1]),
                mul_up(4.0, mul_up(r0_rel, lam_scale)).max(floors[2]),
            ],
        ];
        let neg_n: Bounds3 = [(-n[0], -n[0]), (-n[1], -n[1]), (-n[2], -n[2])];
        for rad in candidates {
            if !(rad[0].is_finite()
                && rad[1].is_finite()
                && rad[2].is_finite()
                && rad[0] <= 0.25 * su
                && rad[1] <= 0.25 * sv)
            {
                continue;
            }
            let u_lo = sub_dn(u, rad[0]);
            let u_hi = add_up(u, rad[0]);
            let v_lo = sub_dn(v, rad[1]);
            let v_hi = add_up(v, rad[1]);
            let Some((ju_b, jv_b)) = self.deriv_bounds_domain(u_lo, u_hi, v_lo, v_hi) else {
                continue;
            };
            let j_cols: [Bounds3; 3] = [ju_b, jv_b, neg_n];
            let mut contracted = true;
            for (i, (c_row, (&r0_i, &rad_i))) in c_inv.iter().zip(r0.iter().zip(&rad)).enumerate() {
                let mut step_i = 0.0_f64;
                for (j, (j_col, &rad_j)) in j_cols.iter().zip(&rad).enumerate() {
                    let s01 = add_ivl_inv(
                        scale_ivl_inv(c_row[0], j_col[0]),
                        scale_ivl_inv(c_row[1], j_col[1]),
                    );
                    let sum = add_ivl_inv(s01, scale_ivl_inv(c_row[2], j_col[2]));
                    let entry = if i == j {
                        sub_ivl_inv((1.0, 1.0), sum)
                    } else {
                        (-sum.1, -sum.0)
                    };
                    let val = max_abs_ivl_inv(entry);
                    if !val.is_finite() {
                        contracted = false;
                        break;
                    }
                    step_i = add_up(step_i, mul_up(val, rad_j));
                }
                if !(contracted && step_i < mul_dn(0.5, rad_i) && add_up(r0_i, step_i) < rad_i) {
                    contracted = false;
                    break;
                }
            }
            if contracted {
                return Some((
                    (u_lo, u_hi),
                    (v_lo, v_hi),
                    (sub_dn(lam, rad[2]), add_up(lam, rad[2])),
                ));
            }
        }
        None
    }

    /// Uniform 3×3 Clarke/Brouwer Krawczyk ray-projection solver in domain coordinates `(u, v)`
    /// over a convex hull `conv(pts) ⊕ B_∞(0, pad)`: proves that for EVERY
    /// `p_a ∈ conv(pts) ⊕ B_∞(0, pad)`, there exists a unique continuous `(u, v, λ)` inside
    /// `B = [u_lo, u_hi] × [v_lo, v_hi] × [λ_lo, λ_hi]` solving `P_B(u, v) - λ n == p_a`,
    /// with `B` gap-free covered across exact `C^0` interior knots by `deriv_bounds_domain`
    /// and strictly inside `self.domain ∩ clip` on all non-coincident open axes.
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn certify_ray_at_hull_domain(
        &self,
        (u_c, v_c): (f64, f64),
        n: V3,
        pts: &[V3],
        pad: f64,
        clip: Option<[f64; 4]>,
        coincident_edges: [bool; 4],
    ) -> Option<((f64, f64), (f64, f64), (f64, f64))> {
        let d = self.domain;
        let (su, sv) = (d[1] - d[0], d[3] - d[2]);
        if pts.is_empty()
            || !(su > 0.0 && sv > 0.0 && su.is_finite() && sv.is_finite())
            || !(pad.is_finite() && pad >= 0.0)
        {
            return None;
        }
        let pb_ivl = self.eval_ivl_domain(u_c, v_c)?;
        let (pb_pt, ju0, jv0) = self.eval_domain(u_c, v_c)?;
        let c_inv = invert_3x3([ju0, jv0, [-n[0], -n[1], -n[2]]])?;
        let (mut lam_min, mut lam_max) = (f64::INFINITY, f64::NEG_INFINITY);
        for &pt in pts {
            let l = dot(sub(pb_pt, pt), n);
            if !l.is_finite() {
                return None;
            }
            lam_min = lam_min.min(l);
            lam_max = lam_max.max(l);
        }
        let lam0 = 0.5 * (lam_min + lam_max);
        if !lam0.is_finite() {
            return None;
        }
        let mut r0 = [0.0_f64; 3];
        for &pt in pts {
            let mut diff_k: Bounds3 = [(0.0, 0.0); 3];
            for (slot, ((&pb_k, &nk), &pk)) in diff_k.iter_mut().zip(pb_ivl.iter().zip(&n).zip(&pt))
            {
                let shifted = sub_ivl_inv(pb_k, scale_ivl_inv(lam0, (nk, nk)));
                let (dl, el) = two_sum_inv(shifted.0, -pk);
                let (dh, eh) = two_sum_inv(shifted.1, -pk);
                *slot = (
                    sub_dn(sub_dn(dl, el.abs()), pad),
                    add_up(add_up(dh, eh.abs()), pad),
                );
            }
            for (slot, c_row) in r0.iter_mut().zip(&c_inv) {
                let s01 = add_ivl_inv(
                    scale_ivl_inv(c_row[0], diff_k[0]),
                    scale_ivl_inv(c_row[1], diff_k[1]),
                );
                let s012 = add_ivl_inv(s01, scale_ivl_inv(c_row[2], diff_k[2]));
                *slot = slot.max(max_abs_ivl_inv(s012));
            }
        }
        if !r0.iter().all(|v| v.is_finite()) {
            return None;
        }
        let neg_n: Bounds3 = [(-n[0], -n[0]), (-n[1], -n[1]), (-n[2], -n[2])];
        let lam_scale = lam0.abs().max(self.size).max(1.0);
        let floors = [
            mul_up(f64::EPSILON, u_c.abs()).max(1e-18),
            mul_up(f64::EPSILON, v_c.abs()).max(1e-18),
            mul_up(f64::EPSILON, lam_scale).max(1e-18),
        ];
        let try_box = |rad: [f64; 3]| -> Option<(bool, [f64; 3], (f64, f64), (f64, f64))> {
            if !(rad[0].is_finite()
                && rad[1].is_finite()
                && rad[2].is_finite()
                && rad[0] <= 0.25 * su
                && rad[1] <= 0.25 * sv)
            {
                return None;
            }
            let u_lo = sub_dn(u_c, rad[0]);
            let u_hi = add_up(u_c, rad[0]);
            let v_lo = sub_dn(v_c, rad[1]);
            let v_hi = add_up(v_c, rad[1]);
            if !self.domain_box_in_bounds((u_lo, u_hi), (v_lo, v_hi), clip, coincident_edges) {
                return None;
            }
            let (ju_b, jv_b) = self.deriv_bounds_domain(u_lo, u_hi, v_lo, v_hi)?;
            let j_cols: [Bounds3; 3] = [ju_b, jv_b, neg_n];
            let mut steps = [0.0_f64; 3];
            let mut ok = true;
            for (i, (c_row, ((&r0_i, &rad_i), st_slot))) in c_inv
                .iter()
                .zip(r0.iter().zip(&rad).zip(&mut steps))
                .enumerate()
            {
                let mut step_i = 0.0_f64;
                for (j, (j_col, &rad_j)) in j_cols.iter().zip(&rad).enumerate() {
                    let s01 = add_ivl_inv(
                        scale_ivl_inv(c_row[0], j_col[0]),
                        scale_ivl_inv(c_row[1], j_col[1]),
                    );
                    let sum = add_ivl_inv(s01, scale_ivl_inv(c_row[2], j_col[2]));
                    let entry = if i == j {
                        sub_ivl_inv((1.0, 1.0), sum)
                    } else {
                        (-sum.1, -sum.0)
                    };
                    let val = max_abs_ivl_inv(entry);
                    if !val.is_finite() {
                        return None;
                    }
                    step_i = add_up(step_i, mul_up(val, rad_j));
                }
                *st_slot = step_i;
                if !(step_i < mul_dn(0.5, rad_i) && add_up(r0_i, step_i) < rad_i) {
                    ok = false;
                }
            }
            Some((ok, steps, (u_lo, u_hi), (v_lo, v_hi)))
        };
        let r0_rel = (r0[0] / su).max(r0[1] / sv).max(r0[2] / lam_scale);
        let candidates: [[f64; 3]; 4] = [
            [
                mul_up(1.5, r0[0]).max(floors[0]),
                mul_up(1.5, r0[1]).max(floors[1]),
                mul_up(1.5, r0[2]).max(floors[2]),
            ],
            [
                mul_up(4.0, r0[0]).max(floors[0]),
                mul_up(4.0, r0[1]).max(floors[1]),
                mul_up(4.0, r0[2]).max(floors[2]),
            ],
            [
                mul_up(1.5, mul_up(r0_rel, su)).max(floors[0]),
                mul_up(1.5, mul_up(r0_rel, sv)).max(floors[1]),
                mul_up(1.5, mul_up(r0_rel, lam_scale)).max(floors[2]),
            ],
            [
                mul_up(4.0, mul_up(r0_rel, su)).max(floors[0]),
                mul_up(4.0, mul_up(r0_rel, sv)).max(floors[1]),
                mul_up(4.0, mul_up(r0_rel, lam_scale)).max(floors[2]),
            ],
        ];
        for rad in candidates {
            if let Some((ok, steps, u_ivl, v_ivl)) = try_box(rad) {
                if ok {
                    return Some((u_ivl, v_ivl, (sub_dn(lam0, rad[2]), add_up(lam0, rad[2]))));
                }
                let adj = [
                    rad[0].max(mul_up(4.0, add_up(r0[0], steps[0]))),
                    rad[1].max(mul_up(4.0, add_up(r0[1], steps[1]))),
                    rad[2].max(mul_up(4.0, add_up(r0[2], steps[2]))),
                ];
                if adj != rad {
                    if let Some((ok2, _, u2, v2)) = try_box(adj) {
                        if ok2 {
                            return Some((u2, v2, (sub_dn(lam0, adj[2]), add_up(lam0, adj[2]))));
                        }
                    }
                }
            }
        }
        None
    }

    /// True 3D IVT surface-surface crossing proof along fixed iso-line `x_piece` (works even
    /// when `n_A ∥ n_B`, e.g. odd-order tangent crossings like `y23_t2_ex1_tangent_line` `d u^3`,
    /// `y23_t2_ex2`, `y23_t2_ex4`, `y23_fig1f`, `y23_t6_ex1`, and Viviani saddles):
    /// 1. Proves via nonsingular 3×3 ray-Krawczyk `P_B(u, v) - λ n == P_A(x_piece, y)` at
    ///    two endpoints `y_lo < y_hi` inside `y_band ⊆ [0, 1]` that `λ(y_lo)` and `λ(y_hi)`
    ///    have strictly opposite signs (`λ(y_lo) · λ(y_hi) < 0`).
    /// 2. Proves via uniform 3×3 Clarke/Brouwer ray-Krawczyk over the entire 1D iso-curve
    ///    hull `P_A(x_piece, [y_lo, y_hi])` that a single unique continuous branch
    ///    `(u(y), v(y), λ(y))` containing BOTH endpoint roots stays strictly inside
    ///    `self.domain ∩ clip` (crossing exact zero-jump interior knots seamlessly).
    ///
    /// By the Intermediate Value Theorem, `∃ y* ∈ (y_lo, y_hi) ⊆ y_band` with `λ(y*) == 0`,
    /// i.e., `P_A(x_piece, y*) == P_B(u*, v*)` EXACTLY in `ℝ^3` inside `domain ∩ clip`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn certify_iso_crossing_ivt(
        &self,
        piece_a: &Piece,
        dir: usize,
        x_piece: f64,
        y_seed: f64,
        uv_seed: (f64, f64),
        y_band: (f64, f64),
        clip: Option<[f64; 4]>,
        coincident_edges: [bool; 4],
    ) -> bool {
        if !(x_piece.is_finite()
            && y_seed.is_finite()
            && uv_seed.0.is_finite()
            && uv_seed.1.is_finite()
            && y_band.0.is_finite()
            && y_band.1.is_finite()
            && y_band.1 > y_band.0)
        {
            return false;
        }
        let y_lim_lo = y_band.0.max(0.0);
        let y_lim_hi = y_band.1.min(1.0);
        if !(y_lim_hi > y_lim_lo) {
            return false;
        }
        let y0 = y_seed.clamp(y_lim_lo, y_lim_hi);
        let half_band = 0.5 * (y_lim_hi - y_lim_lo);
        let steps = [
            1e-11_f64,
            1e-10,
            1e-9,
            1e-8,
            1e-7,
            1e-6,
            1e-5,
            5e-5,
            2e-4,
            1e-3,
            5e-3,
            2e-2,
            half_band,
            y_lim_hi - y_lim_lo,
        ];
        let (u_c, v_c) = self.wrap_domain_uv(uv_seed.0, uv_seed.1);
        let Some((_, ju0, jv0)) = self.eval_domain(u_c, v_c) else {
            return false;
        };
        let n_raw = cross(ju0, jv0);
        let n_len = norm(n_raw);
        if !(n_len > f64::MIN_POSITIVE && n_len.is_finite()) {
            return false;
        }
        let n = scale(n_raw, 1.0 / n_len);

        let eval_a = |y_val: f64| -> Option<Bounds3> {
            if dir == 0 {
                piece_a.eval_ivl(x_piece, y_val)
            } else {
                piece_a.eval_ivl(y_val, x_piece)
            }
        };
        let try_bracket = |ya: f64,
                           yb: f64,
                           ra: ((f64, f64), (f64, f64), (f64, f64)),
                           rb: ((f64, f64), (f64, f64), (f64, f64))|
         -> bool {
            if !(yb > ya) {
                return false;
            }
            let (u0_ivl, v0_ivl, l0_ivl) = ra;
            let (u1_ivl, v1_ivl, l1_ivl) = rb;
            let opp_sign = (l0_ivl.1 < 0.0 && l1_ivl.0 > 0.0) || (l0_ivl.0 > 0.0 && l1_ivl.1 < 0.0);
            if !opp_sign {
                return false;
            }
            let sub_seg = if dir == 0 {
                piece_a.restrict(x_piece, x_piece, ya, yb)
            } else {
                piece_a.restrict(ya, yb, x_piece, x_piece)
            };
            let mut w_min = f64::INFINITY;
            let mut w_max = 0.0_f64;
            for hc in &sub_seg.c {
                w_min = w_min.min(hc[3]);
                w_max = w_max.max(hc[3]);
            }
            if !(w_min > 0.0 && w_max.is_finite()) {
                return false;
            }
            let w_cond = div_up(w_max, w_min);
            if !w_cond.is_finite() {
                return false;
            }
            let pos_scale = sub_seg
                .bounds()
                .iter()
                .fold(self.size, |acc, &v| acc.max(v.abs()))
                .max(f64::MIN_POSITIVE);
            let seg_pad = mul_up(
                mul_up(
                    128.0 * ((piece_a.du + piece_a.dv + 2) as f64) * f64::EPSILON,
                    w_cond,
                ),
                pos_scale,
            );
            let Some((u_u, v_u, l_u)) = self.certify_ray_at_hull_domain(
                (u_c, v_c),
                n,
                sub_seg.points(),
                seg_pad,
                clip,
                coincident_edges,
            ) else {
                return false;
            };
            // Verify both endpoint roots lie inside the single uniform contracting
            // Krawczyk box `B_unif`, proving they belong to the SAME continuous branch
            // `λ: [ya, yb] -> ℝ` (no branch jumping).
            u0_ivl.0 >= u_u.0
                && u0_ivl.1 <= u_u.1
                && v0_ivl.0 >= v_u.0
                && v0_ivl.1 <= v_u.1
                && l0_ivl.0 >= l_u.0
                && l0_ivl.1 <= l_u.1
                && u1_ivl.0 >= u_u.0
                && u1_ivl.1 <= u_u.1
                && v1_ivl.0 >= v_u.0
                && v1_ivl.1 <= v_u.1
                && l1_ivl.0 >= l_u.0
                && l1_ivl.1 <= l_u.1
        };

        let mid_ray = eval_a(y0).and_then(|pa| self.certify_ray_at_point_domain((u_c, v_c), n, pa));

        for h in steps {
            let y_lo = (y0 - h).max(y_lim_lo);
            let y_hi = (y0 + h).min(y_lim_hi);
            let r_lo = (y_lo < y0)
                .then(|| {
                    eval_a(y_lo).and_then(|pa| self.certify_ray_at_point_domain((u_c, v_c), n, pa))
                })
                .flatten();
            let r_hi = (y_hi > y0)
                .then(|| {
                    eval_a(y_hi).and_then(|pa| self.certify_ray_at_point_domain((u_c, v_c), n, pa))
                })
                .flatten();
            if let (Some(rl), Some(rh)) = (r_lo, r_hi) {
                if try_bracket(y_lo, y_hi, rl, rh) {
                    return true;
                }
            }
            if let (Some(rl), Some(rm)) = (r_lo, mid_ray) {
                if try_bracket(y_lo, y0, rl, rm) {
                    return true;
                }
            }
            if let (Some(rm), Some(rh)) = (mid_ray, r_hi) {
                if try_bracket(y0, y_hi, rm, rh) {
                    return true;
                }
            }
        }
        false
    }

    /// Exact shared-edge incidence AND domain certification (ZERO tolerance, ZERO
    /// float restriction, ZERO 1D Krawczyk or componentwise zero-inclusion shortcut):
    /// proves directly from the UNMODIFIED original control nets `piece_a.edge(a_e)`
    /// and `pb.edge(b_e)` on the SPECIFIC owning span `(b_e, p_idx)` that:
    /// 1. `(sa, ta)` lies literally on `piece_a`'s outer boundary edge `a_e`
    ///    (`sa == 0.0` / `sa == 1.0` / `ta == 0.0` / `ta == 1.0`, free parameter `tau_a ∈ [0, 1]`),
    /// 2. `piece_a.edge(a_e)` and `pb.edge(b_e)` satisfy exact ONE-COMMON-SCALE curve
    ///    identity (`edges_exact_equal` forward or reversed: `a_i = c * b_i` for ONE
    ///    common `c > 0` across all 4 homogeneous coordinates including weights), giving
    ///    exact real-number parameter transfer `tau_b = tau_a` (forward) or
    ///    `tau_b = 1 - tau_a ∈ [sub_dn(1, tau_a), sub_up(1, tau_a)]` (reversed), AND
    /// 3. The exact transferred parameter interval `(bu_ivl, bv_ivl)` on `pb` lies
    ///    inside `self.domain ∩ clip` on every axis (`piece_box_in_domain`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn certify_exact_coincident_edge_in_domain(
        &self,
        piece_a: &Piece,
        (sa, ta): (f64, f64),
        clip: Option<[f64; 4]>,
        exact_coincident_edges: [bool; 4],
        exact_coincident_spans: &[(usize, usize)],
    ) -> bool {
        if !piece_a.is_exact_from_patch()
            || exact_coincident_spans.is_empty()
            || !(0.0..=1.0).contains(&sa)
            || !(0.0..=1.0).contains(&ta)
        {
            return false;
        }
        let mut a_edges: [(usize, f64); 4] = [(0, 0.0); 4];
        let mut n_a = 0usize;
        for (cond, a_e, tau_a) in [
            (sa == 0.0, 0usize, ta),
            (sa == 1.0, 1, ta),
            (ta == 0.0, 2, sa),
            (ta == 1.0, 3, sa),
        ] {
            if cond {
                if let Some(slot) = a_edges.get_mut(n_a) {
                    *slot = (a_e, tau_a);
                    n_a += 1;
                }
            }
        }
        if n_a == 0 {
            return false;
        }
        for &(b_e, p_idx) in exact_coincident_spans {
            if !exact_coincident_edges.get(b_e).copied().unwrap_or(false) {
                continue;
            }
            let Some(pb) = self.pieces.get(p_idx) else {
                continue;
            };
            if !pb.is_exact_from_patch() {
                continue;
            }
            let on_outer = match b_e {
                0 => pb.u0 == self.domain[0],
                1 => pb.u1 == self.domain[1],
                2 => pb.v0 == self.domain[2],
                _ => pb.v1 == self.domain[3],
            };
            if !on_outer {
                continue;
            }
            let b_edge = pb.edge(b_e);
            let b_edge_rev: Vec<H> = b_edge.iter().rev().copied().collect();
            let fixed_u = b_e < 2;
            let fixed_val = if b_e % 2 == 0 { 0.0_f64 } else { 1.0_f64 };
            for &(a_e, tau_a) in a_edges.iter().take(n_a) {
                let a_edge = piece_a.edge(a_e);
                let tau_b_ivl = if edges_exact_equal(&a_edge, &b_edge) {
                    (tau_a, tau_a)
                } else if edges_exact_equal(&a_edge, &b_edge_rev) {
                    (sub_dn(1.0, tau_a).max(0.0), sub_up(1.0, tau_a).min(1.0))
                } else {
                    continue;
                };
                let (bu_ivl, bv_ivl) = if fixed_u {
                    ((fixed_val, fixed_val), tau_b_ivl)
                } else {
                    (tau_b_ivl, (fixed_val, fixed_val))
                };
                if self.piece_box_in_domain(pb, bu_ivl, bv_ivl, clip, exact_coincident_edges) {
                    return true;
                }
            }
        }
        false
    }

    /// Explicitly tolerance-classified boundary-edge probe (NOT an exact incidence witness
    /// over `ℝ`; callers MUST NEVER promote this to exact `MarginClass::Inside`):
    /// for 1-ULP JSON-rounded shared boundary edges (`strip_coincident_edges`, e.g.
    /// `y23_t6_ex5` `u = 1` / `y23_fig1c` `v = 0`), certifies via 1D Krawczyk along outer
    /// boundary edge `E_e(τ)` that `[t_lo, t_hi]` lies strictly inside `self.domain ∩ clip`
    /// AND the ENTIRE 3D residual interval over `[t_lo, t_hi]` is strictly CONTAINED in
    /// `[-32·eps·pos_scale, +32·eps·pos_scale]` (strict containment, never mere overlap).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn probe_strip_edge_within_tol(
        &self,
        piece_a: &Piece,
        (sa, ta): (f64, f64),
        uv_seed: (f64, f64),
        clip: Option<[f64; 4]>,
        exact_coincident_edges: [bool; 4],
        strip_coincident_edges: [bool; 4],
    ) -> bool {
        let Some(pa_ivl) = piece_a.eval_ivl(sa, ta) else {
            return false;
        };
        let pa_mid = [
            0.5 * (pa_ivl[0].0 + pa_ivl[0].1),
            0.5 * (pa_ivl[1].0 + pa_ivl[1].1),
            0.5 * (pa_ivl[2].0 + pa_ivl[2].1),
        ];
        let mut all_coinc = [false; 4];
        for ((slot, &ex), &st) in all_coinc
            .iter_mut()
            .zip(&exact_coincident_edges)
            .zip(&strip_coincident_edges)
        {
            *slot = ex || st;
        }
        let active_edges: Vec<usize> = strip_coincident_edges
            .iter()
            .enumerate()
            .filter_map(|(e, &st)| st.then_some(e))
            .collect();
        if active_edges.is_empty() {
            return false;
        }
        let pos_scale = pa_mid
            .iter()
            .fold(self.size, |acc, &x| acc.max(x.abs()))
            .max(1.0);
        let round_tol = mul_up(32.0 * f64::EPSILON, pos_scale);
        for e_idx in active_edges {
            let fixed_u = e_idx < 2;
            let fixed_val = if e_idx % 2 == 0 { 0.0_f64 } else { 1.0_f64 };
            for pb in &self.pieces {
                let on_outer = match e_idx {
                    0 => pb.u0 == self.domain[0],
                    1 => pb.u1 == self.domain[1],
                    2 => pb.v0 == self.domain[2],
                    _ => pb.v1 == self.domain[3],
                };
                if !on_outer {
                    continue;
                }
                let (du, dv) = (pb.u1 - pb.u0, pb.v1 - pb.v0);
                if !(du > 0.0 && dv > 0.0 && du.is_finite() && dv.is_finite()) {
                    continue;
                }
                let mut tau = if fixed_u {
                    (uv_seed.1 - pb.v0) / dv
                } else {
                    (uv_seed.0 - pb.u0) / du
                };
                if !((-1e-6..=1.0 + 1e-6).contains(&tau)) {
                    continue;
                }
                tau = tau.clamp(0.0, 1.0);
                for _ in 0..6 {
                    let (bu, bv) = if fixed_u {
                        (fixed_val, tau)
                    } else {
                        (tau, fixed_val)
                    };
                    let eb = pb.evaluate(bu, bv);
                    let tang = if fixed_u { eb.dt } else { eb.ds };
                    let denom = dot(tang, tang);
                    if !(denom > f64::MIN_POSITIVE && denom.is_finite()) {
                        break;
                    }
                    let step = dot(sub(eb.point, pa_mid), tang) / denom;
                    if !step.is_finite() {
                        break;
                    }
                    let next = tau - step;
                    if !((-0.05..=1.05).contains(&next)) {
                        break;
                    }
                    tau = next;
                    if step.abs() <= 1e-15 {
                        break;
                    }
                }
                if !(0.0..=1.0).contains(&tau) {
                    continue;
                }
                let (bu, bv) = if fixed_u {
                    (fixed_val, tau)
                } else {
                    (tau, fixed_val)
                };
                let Some(pb_ivl) = pb.eval_ivl(bu, bv) else {
                    continue;
                };
                let eb = pb.evaluate(bu, bv);
                let tang = if fixed_u { eb.dt } else { eb.ds };
                let t_len = norm(tang);
                if !(t_len > f64::MIN_POSITIVE && t_len.is_finite()) {
                    continue;
                }
                let t_u = scale(tang, 1.0 / t_len);
                let diff0: Bounds3 = [
                    sub_ivl_inv(pb_ivl[0], pa_ivl[0]),
                    sub_ivl_inv(pb_ivl[1], pa_ivl[1]),
                    sub_ivl_inv(pb_ivl[2], pa_ivl[2]),
                ];
                let f0 = dot_ivl_inv(t_u, diff0);
                let slope0 = dot(t_u, tang);
                if !(slope0.abs() > f64::MIN_POSITIVE && slope0.is_finite()) {
                    continue;
                }
                let r0 = div_up(max_abs_ivl_inv(f0), slope0.abs());
                if !r0.is_finite() {
                    continue;
                }
                for mult in [1.5_f64, 4.0, 16.0] {
                    let rad = mul_up(mult, r0).max(f64::EPSILON);
                    if !(rad.is_finite() && rad <= 0.05) {
                        continue;
                    }
                    let t_lo = sub_dn(tau, rad);
                    let t_hi = add_up(tau, rad);
                    if !(t_lo >= 0.0 && t_hi <= 1.0) {
                        continue;
                    }
                    let (bu_ivl, bv_ivl) = if fixed_u {
                        ((fixed_val, fixed_val), (t_lo, t_hi))
                    } else {
                        ((t_lo, t_hi), (fixed_val, fixed_val))
                    };
                    if !self.piece_box_in_domain(pb, bu_ivl, bv_ivl, clip, all_coinc) {
                        continue;
                    }
                    let (ds_b, dt_b) = if fixed_u {
                        let (s0, s1) = if fixed_val == 0.0 {
                            (0.0, 1e-12)
                        } else {
                            (1.0 - 1e-12, 1.0)
                        };
                        let Some(b) = pb.deriv_bounds_on(s0, s1, t_lo, t_hi) else {
                            continue;
                        };
                        b
                    } else {
                        let (v0, v1) = if fixed_val == 0.0 {
                            (0.0, 1e-12)
                        } else {
                            (1.0 - 1e-12, 1.0)
                        };
                        let Some(b) = pb.deriv_bounds_on(t_lo, t_hi, v0, v1) else {
                            continue;
                        };
                        b
                    };
                    let d_tau = if fixed_u { dt_b } else { ds_b };
                    let slope_ivl = dot_ivl_inv(t_u, d_tau);
                    let m_ivl = sub_ivl_inv((1.0, 1.0), scale_ivl_inv(1.0 / slope0, slope_ivl));
                    let step = mul_up(max_abs_ivl_inv(m_ivl), rad);
                    if !(step < mul_dn(0.5, rad) && add_up(r0, step) < rad) {
                        continue;
                    }
                    // Strict containment (NOT mere overlap): every point on `E_e([t_lo, t_hi])`
                    // lies within `round_tol` of `P_A(sa, ta)` in all 3 coordinates.
                    let contained = diff0.iter().zip(&d_tau).all(|(&d0_k, &dt_k)| {
                        let iv = add_ivl_inv(d0_k, mul_ivl_inv(dt_k, (-rad, rad)));
                        max_abs_ivl_inv(iv) <= round_tol
                    });
                    if contained {
                        return true;
                    }
                }
            }
        }
        false
    }

    /// Explicitly tolerance-classified closed-seam contact probe (NOT an exact incidence
    /// witness over `ℝ`; callers MUST NEVER promote this to exact `MarginClass::Inside`):
    /// handles tolerance-classified tangent curves lying on or within 1 ULP of a CLOSED
    /// periodic seam with non-zero float seam jump (e.g. `shapes::cone` `2.45e-16` at
    /// `u = 0/360` on `c2_cones_tangent_ruling`) without extrapolating across the seam.
    /// Certifies strict containment of the 3D residual inside the 1-ULP tolerance band
    /// AND strict open-axis membership inside `self.domain ∩ clip`.
    pub(crate) fn probe_closed_seam_within_1ulp(
        &self,
        piece_a: &Piece,
        (sa, ta): (f64, f64),
        uv_seed: (f64, f64),
        clip: Option<[f64; 4]>,
        coincident_edges: [bool; 4],
    ) -> bool {
        let Some(pa_ivl) = piece_a.eval_ivl(sa, ta) else {
            return false;
        };
        let pa_mid = [
            0.5 * (pa_ivl[0].0 + pa_ivl[0].1),
            0.5 * (pa_ivl[1].0 + pa_ivl[1].1),
            0.5 * (pa_ivl[2].0 + pa_ivl[2].1),
        ];
        let d = self.domain;
        let (su, sv) = (d[1] - d[0], d[3] - d[2]);
        if !(su > 0.0 && sv > 0.0 && su.is_finite() && sv.is_finite()) {
            return false;
        }
        let u_open = !self.closed[0] || clip.is_some_and(|c| c[0] > d[0] || c[1] < d[1]);
        let v_open = !self.closed[1] || clip.is_some_and(|c| c[2] > d[2] || c[3] < d[3]);
        let mut seam_edges: Vec<usize> = Vec::with_capacity(4);
        if !u_open {
            let tol_u = 1e-6 * su;
            if (uv_seed.0 - d[0]).abs() <= tol_u || (uv_seed.0 - d[1]).abs() <= tol_u {
                seam_edges.push(0);
                seam_edges.push(1);
            }
        }
        if !v_open {
            let tol_v = 1e-6 * sv;
            if (uv_seed.1 - d[2]).abs() <= tol_v || (uv_seed.1 - d[3]).abs() <= tol_v {
                seam_edges.push(2);
                seam_edges.push(3);
            }
        }
        for e_idx in seam_edges {
            let fixed_u = e_idx < 2;
            let fixed_val = if e_idx % 2 == 0 { 0.0_f64 } else { 1.0_f64 };
            for pb in &self.pieces {
                let on_seam = match e_idx {
                    0 => pb.u0 == d[0],
                    1 => pb.u1 == d[1],
                    2 => pb.v0 == d[2],
                    _ => pb.v1 == d[3],
                };
                if !on_seam {
                    continue;
                }
                let (du, dv) = (pb.u1 - pb.u0, pb.v1 - pb.v0);
                if !(du > 0.0 && dv > 0.0 && du.is_finite() && dv.is_finite()) {
                    continue;
                }
                let mut tau = if fixed_u {
                    (uv_seed.1 - pb.v0) / dv
                } else {
                    (uv_seed.0 - pb.u0) / du
                };
                if !((-1e-6..=1.0 + 1e-6).contains(&tau)) {
                    continue;
                }
                tau = tau.clamp(0.0, 1.0);
                for _ in 0..6 {
                    let (bu, bv) = if fixed_u {
                        (fixed_val, tau)
                    } else {
                        (tau, fixed_val)
                    };
                    let eb = pb.evaluate(bu, bv);
                    let tang = if fixed_u { eb.dt } else { eb.ds };
                    let denom = dot(tang, tang);
                    if !(denom > f64::MIN_POSITIVE && denom.is_finite()) {
                        break;
                    }
                    let step = dot(sub(eb.point, pa_mid), tang) / denom;
                    if !step.is_finite() {
                        break;
                    }
                    let next = tau - step;
                    if !((-0.05..=1.05).contains(&next)) {
                        break;
                    }
                    tau = next;
                    if step.abs() <= 1e-15 {
                        break;
                    }
                }
                if !(0.0..=1.0).contains(&tau) {
                    continue;
                }
                let (bu, bv) = if fixed_u {
                    (fixed_val, tau)
                } else {
                    (tau, fixed_val)
                };
                let Some(pb_ivl) = pb.eval_ivl(bu, bv) else {
                    continue;
                };
                let eb = pb.evaluate(bu, bv);
                let tang = if fixed_u { eb.dt } else { eb.ds };
                let t_len = norm(tang);
                if !(t_len > f64::MIN_POSITIVE && t_len.is_finite()) {
                    continue;
                }
                let t_u = scale(tang, 1.0 / t_len);
                let diff0: Bounds3 = [
                    sub_ivl_inv(pb_ivl[0], pa_ivl[0]),
                    sub_ivl_inv(pb_ivl[1], pa_ivl[1]),
                    sub_ivl_inv(pb_ivl[2], pa_ivl[2]),
                ];
                let f0 = dot_ivl_inv(t_u, diff0);
                let slope0 = dot(t_u, tang);
                if !(slope0.abs() > f64::MIN_POSITIVE && slope0.is_finite()) {
                    continue;
                }
                let r0 = div_up(max_abs_ivl_inv(f0), slope0.abs());
                if !r0.is_finite() {
                    continue;
                }
                for mult in [1.5_f64, 4.0, 16.0] {
                    let rad = mul_up(mult, r0).max(f64::EPSILON);
                    if !(rad.is_finite() && rad <= 0.05) {
                        continue;
                    }
                    let t_lo = sub_dn(tau, rad);
                    let t_hi = add_up(tau, rad);
                    if !(t_lo >= 0.0 && t_hi <= 1.0) {
                        continue;
                    }
                    let (bu_ivl, bv_ivl) = if fixed_u {
                        ((fixed_val, fixed_val), (t_lo, t_hi))
                    } else {
                        ((t_lo, t_hi), (fixed_val, fixed_val))
                    };
                    if !self.piece_box_in_domain(pb, bu_ivl, bv_ivl, clip, coincident_edges) {
                        continue;
                    }
                    let (ds_b, dt_b) = if fixed_u {
                        let (s0, s1) = if fixed_val == 0.0 {
                            (0.0, 1e-12)
                        } else {
                            (1.0 - 1e-12, 1.0)
                        };
                        let Some(b) = pb.deriv_bounds_on(s0, s1, t_lo, t_hi) else {
                            continue;
                        };
                        b
                    } else {
                        let (v0, v1) = if fixed_val == 0.0 {
                            (0.0, 1e-12)
                        } else {
                            (1.0 - 1e-12, 1.0)
                        };
                        let Some(b) = pb.deriv_bounds_on(t_lo, t_hi, v0, v1) else {
                            continue;
                        };
                        b
                    };
                    let d_tau = if fixed_u { dt_b } else { ds_b };
                    let slope_ivl = dot_ivl_inv(t_u, d_tau);
                    let m_ivl = sub_ivl_inv((1.0, 1.0), scale_ivl_inv(1.0 / slope0, slope_ivl));
                    let step = mul_up(max_abs_ivl_inv(m_ivl), rad);
                    if !(step < mul_dn(0.5, rad) && add_up(r0, step) < rad) {
                        continue;
                    }
                    // Strict containment inside the 1-ULP tolerance band (NOT mere zero overlap;
                    // caller classifies this as `ToleranceContact`, never exact `Inside`).
                    let pos_scale = pa_mid
                        .iter()
                        .fold(self.size, |acc, &x| acc.max(x.abs()))
                        .max(1.0);
                    let round_tol = mul_up(32.0 * f64::EPSILON, pos_scale);
                    let ok_3d = diff0.iter().zip(&d_tau).all(|(&d0_k, &dt_k)| {
                        let iv = add_ivl_inv(d0_k, mul_ivl_inv(dt_k, (-rad, rad)));
                        max_abs_ivl_inv(iv) <= round_tol
                    });
                    if ok_3d {
                        return true;
                    }
                }
                // Piece-local 3×3 ray-Krawczyk strictly inside `pb`'s `[0, 1]^2` (never
                // extrapolating across the periodic seam): handles contacts offset from
                // the seam by ~1 ULP (`bu* ~ 1e-16` inside the bordering piece, e.g.
                // `shapes::cone` `sin(180°)` on `c2_cones_tangent_ruling`). Uses bit-exact
                // axis reversal for high-end seams (`e_idx ∈ {1, 3}`) so the seam is
                // always at `0.0` with full 53-bit sub-`1e-16` resolution.
                let flipped = e_idx % 2 == 1;
                let flipped_piece = if flipped {
                    flip_piece_axis(pb, fixed_u)
                } else {
                    None
                };
                let pb_work = if let Some(ref fp) = flipped_piece {
                    fp
                } else if flipped {
                    continue;
                } else {
                    pb
                };
                let (mut bu, mut bv) = if fixed_u { (0.0, tau) } else { (tau, 0.0) };
                let e_init = pb_work.evaluate(bu, bv);
                let n_raw = cross(e_init.ds, e_init.dt);
                let n_len = norm(n_raw);
                if !(n_len > f64::MIN_POSITIVE && n_len.is_finite()) {
                    continue;
                }
                let n = scale(n_raw, 1.0 / n_len);
                let mut lam = dot(sub(e_init.point, pa_mid), n);
                if !lam.is_finite() {
                    continue;
                }
                for _ in 0..8 {
                    let eb_it = pb_work.evaluate(bu, bv);
                    let rhs = sub(sub(eb_it.point, scale(n, lam)), pa_mid);
                    let Some(c_it) = invert_3x3([eb_it.ds, eb_it.dt, [-n[0], -n[1], -n[2]]]) else {
                        break;
                    };
                    let d0 = dot(c_it[0], rhs);
                    let d1 = dot(c_it[1], rhs);
                    let d2 = dot(c_it[2], rhs);
                    if !(d0.is_finite() && d1.is_finite() && d2.is_finite()) {
                        break;
                    }
                    let (nbu, nbv, nlam) = (bu - d0, bv - d1, lam - d2);
                    if !((-1e-6..=1.0 + 1e-6).contains(&nbu)
                        && (-1e-6..=1.0 + 1e-6).contains(&nbv)
                        && nlam.is_finite())
                    {
                        break;
                    }
                    bu = nbu;
                    bv = nbv;
                    lam = nlam;
                    if d0.abs().max(d1.abs()).max(d2.abs()) <= 1e-30 {
                        break;
                    }
                }
                let seam_coord = if fixed_u { bu } else { bv };
                let tau_coord = if fixed_u { bv } else { bu };
                if !(seam_coord > 0.0
                    && seam_coord < 1.0
                    && (0.0..=1.0).contains(&tau_coord)
                    && lam.is_finite())
                {
                    continue;
                }
                let Some(pb_w_ivl) = pb_work.eval_ivl(bu, bv) else {
                    continue;
                };
                let eb_w = pb_work.evaluate(bu, bv);
                let Some(c_inv) = invert_3x3([eb_w.ds, eb_w.dt, [-n[0], -n[1], -n[2]]]) else {
                    continue;
                };
                let phi0: Bounds3 = [
                    sub_ivl_inv(
                        sub_ivl_inv(pb_w_ivl[0], scale_ivl_inv(lam, (n[0], n[0]))),
                        pa_ivl[0],
                    ),
                    sub_ivl_inv(
                        sub_ivl_inv(pb_w_ivl[1], scale_ivl_inv(lam, (n[1], n[1]))),
                        pa_ivl[1],
                    ),
                    sub_ivl_inv(
                        sub_ivl_inv(pb_w_ivl[2], scale_ivl_inv(lam, (n[2], n[2]))),
                        pa_ivl[2],
                    ),
                ];
                let mut r0 = [0.0_f64; 3];
                for (slot, c_row) in r0.iter_mut().zip(&c_inv) {
                    let s01 = add_ivl_inv(
                        scale_ivl_inv(c_row[0], phi0[0]),
                        scale_ivl_inv(c_row[1], phi0[1]),
                    );
                    let s012 = add_ivl_inv(s01, scale_ivl_inv(c_row[2], phi0[2]));
                    *slot = max_abs_ivl_inv(s012);
                }
                if !r0.iter().all(|v| v.is_finite()) {
                    continue;
                }
                let lam_scale = lam.abs().max(self.size).max(1.0);
                let lam_floor = mul_up(f64::EPSILON, lam_scale).max(1e-18);
                let lam_cap = mul_up(16.0 * f64::EPSILON, lam_scale).max(1e-17);
                let r0_seam = if fixed_u { r0[0] } else { r0[1] };
                let r0_tau = if fixed_u { r0[1] } else { r0[0] };
                let seam_floor = mul_up(f64::EPSILON, seam_coord.abs()).max(1e-30);
                let tau_floor = mul_up(f64::EPSILON, tau_coord.abs()).max(1e-18);
                let seam_cands = [
                    mul_dn(0.25, seam_coord).min(0.05),
                    mul_dn(0.5, seam_coord).min(0.05),
                    mul_up(4.0, r0_seam).max(seam_floor).min(0.05),
                ];
                let neg_n: Bounds3 = [(-n[0], -n[0]), (-n[1], -n[1]), (-n[2], -n[2])];
                for &rad_s in &seam_cands {
                    if !(rad_s > 0.0 && rad_s.is_finite() && rad_s >= mul_up(1.5, r0_seam)) {
                        continue;
                    }
                    for &mult in &[1.5_f64, 4.0] {
                        let rad_t = mul_up(mult, r0_tau).max(tau_floor);
                        let rad_l = mul_up(mult, r0[2]).max(lam_floor);
                        if !(rad_t <= 0.05 && rad_l <= lam_cap) {
                            continue;
                        }
                        let rad = if fixed_u {
                            [rad_s, rad_t, rad_l]
                        } else {
                            [rad_t, rad_s, rad_l]
                        };
                        let lam_lo = sub_dn(lam, rad[2]);
                        let lam_hi = add_up(lam, rad[2]);
                        if max_abs_ivl_inv((lam_lo, lam_hi)) > lam_cap {
                            continue;
                        }
                        let bu_lo = sub_dn(bu, rad[0]);
                        let bu_hi = add_up(bu, rad[0]);
                        let bv_lo = sub_dn(bv, rad[1]);
                        let bv_hi = add_up(bv, rad[1]);
                        if !(bu_lo >= 0.0 && bu_hi <= 1.0 && bv_lo >= 0.0 && bv_hi <= 1.0) {
                            continue;
                        }
                        let (orig_bu, orig_bv) = if flipped {
                            if fixed_u {
                                ((sub_dn(1.0, bu_hi), sub_up(1.0, bu_lo)), (bv_lo, bv_hi))
                            } else {
                                ((bu_lo, bu_hi), (sub_dn(1.0, bv_hi), sub_up(1.0, bv_lo)))
                            }
                        } else {
                            ((bu_lo, bu_hi), (bv_lo, bv_hi))
                        };
                        if !self.piece_box_in_domain(pb, orig_bu, orig_bv, clip, coincident_edges) {
                            continue;
                        }
                        let Some((ju_b, jv_b)) =
                            pb_work.deriv_bounds_on(bu_lo, bu_hi, bv_lo, bv_hi)
                        else {
                            continue;
                        };
                        let j_cols: [Bounds3; 3] = [ju_b, jv_b, neg_n];
                        let mut contracted = true;
                        for (i, (c_row, (&r0_i, &rad_i))) in
                            c_inv.iter().zip(r0.iter().zip(&rad)).enumerate()
                        {
                            let mut step_i = 0.0_f64;
                            for (j, (j_col, &rad_j)) in j_cols.iter().zip(&rad).enumerate() {
                                let s01 = add_ivl_inv(
                                    scale_ivl_inv(c_row[0], j_col[0]),
                                    scale_ivl_inv(c_row[1], j_col[1]),
                                );
                                let sum = add_ivl_inv(s01, scale_ivl_inv(c_row[2], j_col[2]));
                                let entry = if i == j {
                                    sub_ivl_inv((1.0, 1.0), sum)
                                } else {
                                    (-sum.1, -sum.0)
                                };
                                let val = max_abs_ivl_inv(entry);
                                if !val.is_finite() {
                                    contracted = false;
                                    break;
                                }
                                step_i = add_up(step_i, mul_up(val, rad_j));
                            }
                            if !(contracted
                                && step_i < mul_dn(0.5, rad_i)
                                && add_up(r0_i, step_i) < rad_i)
                            {
                                contracted = false;
                                break;
                            }
                        }
                        if contracted {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    /// Explicitly tolerance-classified 1-ULP ray-contact probe (NOT an exact incidence
    /// witness over `ℝ`; callers MUST NEVER promote this to exact `MarginClass::Inside`):
    /// for tolerance-discovered even-order tangent curves (`found.tangents`) or 1-ULP
    /// JSON-rounded boundary-edge sweeps (`divide_zero_edges`), polishes `y* ∈ y_band`
    /// and certifies:
    /// 1. Tight 3×3 ray-Krawczyk `(u_pt, v_pt, λ_pt)` strictly inside `domain ∩ clip` with
    ///    strict containment `max_abs(λ_pt) <= 128·eps·max(piece_a.size(), self.size, 1)` (ZERO `pe` inflation),
    /// 2. When any open boundary axis exists (`has_open_axes == true`), uniform 3×3
    ///    ray-Krawczyk over `conv(sub_pts) ⊕ B_∞(0, curve_pad)` inside `domain ∩ clip`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn probe_ray_within_1ulp(
        &self,
        piece_a: &Piece,
        dir: usize,
        x_piece: f64,
        y_seed: f64,
        y_band: (f64, f64),
        uv_seed: (f64, f64),
        sub_pts: &[V3],
        curve_pad: f64,
        clip: Option<[f64; 4]>,
        coincident_edges: [bool; 4],
        has_open_axes: bool,
    ) -> bool {
        if !(x_piece.is_finite()
            && y_seed.is_finite()
            && y_band.0.is_finite()
            && y_band.1.is_finite()
            && y_band.1 >= y_band.0)
        {
            return false;
        }
        let y_lim_lo = y_band.0.max(0.0);
        let y_lim_hi = y_band.1.min(1.0);
        if !(y_lim_hi >= y_lim_lo) {
            return false;
        }
        let y0 = y_seed.clamp(y_lim_lo, y_lim_hi);
        let (u_c, v_c) = self.wrap_domain_uv(uv_seed.0, uv_seed.1);
        let Some((_, ju0, jv0)) = self.eval_domain(u_c, v_c) else {
            return false;
        };
        let n_raw = cross(ju0, jv0);
        let n_len = norm(n_raw);
        if !(n_len > f64::MIN_POSITIVE && n_len.is_finite()) {
            return false;
        }
        let n = scale(n_raw, 1.0 / n_len);
        let tol_scale = self.size.max(piece_a.size()).max(1.0);
        let lam_tol = mul_up(128.0 * f64::EPSILON, tol_scale);

        let check_y = |y_cand: f64, uv_guess: (f64, f64)| -> bool {
            let (sa, ta) = if dir == 0 {
                (x_piece, y_cand)
            } else {
                (y_cand, x_piece)
            };
            let Some(pa_ivl) = piece_a.eval_ivl(sa, ta) else {
                return false;
            };
            let Some((u_pt, v_pt, lam_pt)) = self.certify_ray_at_point_domain(uv_guess, n, pa_ivl)
            else {
                return false;
            };
            // Strict containment of the certified λ enclosure inside `[-lam_tol, +lam_tol]`
            // (never an inflated zero-overlap test; still tolerance-classified, never exact `Inside`).
            if max_abs_ivl_inv(lam_pt) > lam_tol {
                return false;
            }
            if !self.domain_box_in_bounds(u_pt, v_pt, clip, coincident_edges) {
                return false;
            }
            if has_open_axes {
                self.certify_ray_at_hull_domain(
                    uv_guess,
                    n,
                    sub_pts,
                    curve_pad,
                    clip,
                    coincident_edges,
                )
                .is_some()
            } else {
                true
            }
        };

        if check_y(y0, (u_c, v_c)) {
            return true;
        }
        if !(y_lim_hi > y_lim_lo) {
            return false;
        }

        // Fast approximate ray projection `(u, v, λ)` of `P_A(x_piece, y)` onto `self`
        // along `n` for golden-section polishing of `y* ∈ [y_lim_lo, y_lim_hi]`.
        let eval_ray = |y_val: f64| -> Option<(f64, (f64, f64))> {
            let (sa, ta) = if dir == 0 {
                (x_piece, y_val)
            } else {
                (y_val, x_piece)
            };
            let pa = piece_a.evaluate(sa, ta).point;
            let (mut u, mut v, mut lam) = (u_c, v_c, 0.0_f64);
            for _ in 0..4 {
                let (pb, ju, jv) = self.eval_domain(u, v)?;
                let rhs = [
                    pb[0] + lam * n[0] - pa[0],
                    pb[1] + lam * n[1] - pa[1],
                    pb[2] + lam * n[2] - pa[2],
                ];
                let inv = invert_3x3([ju, jv, n])?;
                let du = inv[0][0] * rhs[0] + inv[0][1] * rhs[1] + inv[0][2] * rhs[2];
                let dv = inv[1][0] * rhs[0] + inv[1][1] * rhs[1] + inv[1][2] * rhs[2];
                let dl = inv[2][0] * rhs[0] + inv[2][1] * rhs[1] + inv[2][2] * rhs[2];
                if !(du.is_finite() && dv.is_finite() && dl.is_finite()) {
                    return None;
                }
                u -= du;
                v -= dv;
                lam -= dl;
                if du.abs().max(dv.abs()).max(dl.abs()) <= 1e-15 {
                    break;
                }
            }
            let (uw, vw) = self.wrap_domain_uv(u, v);
            lam.is_finite().then_some((lam, (uw, vw)))
        };

        let mut grid = [
            y_lim_lo,
            y_lim_hi,
            y0,
            (y0 - 1e-8).clamp(y_lim_lo, y_lim_hi),
            (y0 + 1e-8).clamp(y_lim_lo, y_lim_hi),
            (y0 - 1e-7).clamp(y_lim_lo, y_lim_hi),
            (y0 + 1e-7).clamp(y_lim_lo, y_lim_hi),
            0.5 * (y_lim_lo + y0),
            0.5 * (y0 + y_lim_hi),
            0.25 * y_lim_lo + 0.75 * y_lim_hi,
            0.75 * y_lim_lo + 0.25 * y_lim_hi,
        ];
        grid.sort_by(f64::total_cmp);
        let mut best_idx = 0usize;
        let mut best_abs = f64::INFINITY;
        let mut best_uv = (u_c, v_c);
        for (idx, &yg) in grid.iter().enumerate() {
            if let Some((lam, uv)) = eval_ray(yg) {
                if lam.abs() < best_abs {
                    best_abs = lam.abs();
                    best_idx = idx;
                    best_uv = uv;
                }
            }
        }
        if !best_abs.is_finite() {
            return false;
        }
        let mut a = grid
            .get(best_idx.saturating_sub(1))
            .copied()
            .unwrap_or(y_lim_lo);
        let mut b = grid
            .get((best_idx + 1).min(grid.len() - 1))
            .copied()
            .unwrap_or(y_lim_hi);
        let phi = 0.618_033_988_749_894_9_f64;
        for _ in 0..52 {
            if !(b > a) || b - a <= 4.0 * f64::EPSILON * a.abs().max(1.0) {
                break;
            }
            let c1 = b - phi * (b - a);
            let c2 = a + phi * (b - a);
            let (Some((l1, uv1)), Some((l2, uv2))) = (eval_ray(c1), eval_ray(c2)) else {
                break;
            };
            if l1.abs() <= l2.abs() {
                b = c2;
                if l1.abs() < best_abs {
                    best_abs = l1.abs();
                    best_uv = uv1;
                }
            } else {
                a = c1;
                if l2.abs() < best_abs {
                    best_abs = l2.abs();
                    best_uv = uv2;
                }
            }
        }
        let y_best = (0.5 * (a + b)).clamp(y_lim_lo, y_lim_hi);
        check_y(y_best, best_uv)
    }

    /// Global 3D disjointness proof along `piece_a`'s fixed iso-line `x_piece` across the
    /// entire branch band `y_band = [y_a, y_b]`: returns `true` ONLY when it is rigorously
    /// proved that `∀ y ∈ [y_a, y_b]`, `∀ pb ∈ self.pieces` (restricted to `clip`),
    /// `P_A(x_piece, y) != P_pb(bu, bv)`.
    ///
    /// Adaptively covers `[y_a, y_b]` with sub-intervals `[ya, yb]` enclosed by 1-ULP
    /// `eval_ivl` + recentered MVT `deriv_bounds_on` (zero de Casteljau restriction bloat).
    /// On each piece `pb`:
    /// 1. Fast directed AABB / separating-slab exclusion.
    /// 2. Piece-local 3×3 ray-Krawczyk exclusion box `U = [bu_lo, bu_hi] × [bv_lo, bv_hi]`
    ///    with `0 ∉ [λ_lo, λ_hi]`: because `∂Ψ/∂λ = -n` is constant and `||I - C J(U)||_{∞,rad} < 0.5`,
    ///    `Ψ(bu, bv, λ) = 0` has a UNIQUE solution over ALL `λ ∈ ℝ` on `U`, ruling out `λ = 0`
    ///    on `U` with zero seam continuity assumptions.
    /// 3. Adaptive 2D directed AABB / orthonormal-and-dual-slab exclusion over `[s0, s1] × [t0, t1] \ U`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn certify_iso_band_disjoint_3d(
        &self,
        piece_a: &Piece,
        dir: usize,
        x_piece: f64,
        y_band: (f64, f64),
        uv_seed: (f64, f64),
        clip: Option<[f64; 4]>,
    ) -> bool {
        if !(x_piece.is_finite()
            && y_band.0.is_finite()
            && y_band.1.is_finite()
            && y_band.1 >= y_band.0)
        {
            return false;
        }
        let y_lo_all = y_band.0.max(0.0);
        let y_hi_all = y_band.1.min(1.0);
        if !(y_hi_all >= y_lo_all) {
            return false;
        }
        let hx = mul_up(f64::EPSILON, x_piece.abs().max(1.0)).max(1e-15);
        let x_lo = sub_dn(x_piece, hx);
        let x_hi = add_up(x_piece, hx);
        let mut y_stack: Vec<(f64, f64, usize)> = vec![(y_lo_all, y_hi_all, 0)];
        let mut y_budget = 64usize;
        while let Some((ya, yb, y_depth)) = y_stack.pop() {
            let ym = 0.5 * (ya + yb);
            let hy = if yb > ya {
                sub_up(yb, ym).max(sub_up(ym, ya))
            } else {
                0.0
            };
            let (sa_m, ta_m) = if dir == 0 {
                (x_piece, ym)
            } else {
                (ym, x_piece)
            };
            let Some(pa_mid_ivl) = piece_a.eval_ivl(sa_m, ta_m) else {
                return false;
            };
            let da_bnd: Bounds3 = if yb > ya {
                if dir == 0 {
                    let Some((_, dt_a)) = piece_a.deriv_bounds_on(x_lo, x_hi, ya, yb) else {
                        return false;
                    };
                    dt_a
                } else {
                    let Some((ds_a, _)) = piece_a.deriv_bounds_on(ya, yb, x_lo, x_hi) else {
                        return false;
                    };
                    ds_a
                }
            } else {
                [(0.0, 0.0); 3]
            };
            let pa_box_ivl: Bounds3 = [
                add_ivl_inv(pa_mid_ivl[0], mul_ivl_inv(da_bnd[0], (-hy, hy))),
                add_ivl_inv(pa_mid_ivl[1], mul_ivl_inv(da_bnd[1], (-hy, hy))),
                add_ivl_inv(pa_mid_ivl[2], mul_ivl_inv(da_bnd[2], (-hy, hy))),
            ];
            if !pa_box_ivl
                .iter()
                .all(|&(lo, hi)| lo.is_finite() && hi.is_finite() && lo <= hi)
            {
                return false;
            }
            let mut all_pieces_apart = true;
            let mut hit_at_mid = false;
            for pb in &self.pieces {
                match self.piece_disjoint_from_iso_ivl(
                    pb, pa_mid_ivl, da_bnd, hy, pa_box_ivl, uv_seed, clip,
                ) {
                    PieceDisjoint::Apart => {}
                    PieceDisjoint::MidHit => {
                        hit_at_mid = true;
                        all_pieces_apart = false;
                        break;
                    }
                    PieceDisjoint::NeedSplit => {
                        all_pieces_apart = false;
                        break;
                    }
                }
            }
            if all_pieces_apart {
                continue;
            }
            if hit_at_mid || !(yb > ya) || y_depth >= 10 || y_budget == 0 {
                return false;
            }
            y_budget -= 1;
            if !(ym > ya && ym < yb) {
                return false;
            }
            y_stack.push((ym, yb, y_depth + 1));
            y_stack.push((ya, ym, y_depth + 1));
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn piece_disjoint_from_iso_ivl(
        &self,
        pb: &Piece,
        pa_mid_ivl: Bounds3,
        da_bnd: Bounds3,
        hy: f64,
        pa_box_ivl: Bounds3,
        uv_seed: (f64, f64),
        clip: Option<[f64; 4]>,
    ) -> PieceDisjoint {
        let (tdu, tdv) = (pb.u1 - pb.u0, pb.v1 - pb.v0);
        if !(tdu > 0.0 && tdv > 0.0 && tdu.is_finite() && tdv.is_finite()) {
            return PieceDisjoint::NeedSplit;
        }
        let (s0, s1, t0, t1) = if let Some([cu0, cu1, cv0, cv1]) = clip {
            let a0 = (((cu0 - pb.u0) / tdu) - 4.0 * f64::EPSILON).clamp(0.0, 1.0);
            let a1 = (((cu1 - pb.u0) / tdu) + 4.0 * f64::EPSILON).clamp(0.0, 1.0);
            let b0 = (((cv0 - pb.v0) / tdv) - 4.0 * f64::EPSILON).clamp(0.0, 1.0);
            let b1 = (((cv1 - pb.v0) / tdv) + 4.0 * f64::EPSILON).clamp(0.0, 1.0);
            if !(a1 > a0 && b1 > b0) {
                return PieceDisjoint::Apart;
            }
            (a0, a1, b0, b1)
        } else {
            (0.0, 1.0, 0.0, 1.0)
        };
        let pos_scale = pa_box_ivl
            .iter()
            .flat_map(|&(lo, hi)| [lo.abs(), hi.abs()])
            .fold(self.size, f64::max)
            .max(f64::MIN_POSITIVE);
        let deg_max = pb.du.max(pb.dv);
        let piece_r_box = |piece_ref: &Piece, depth: usize| -> Option<f64> {
            let mut w_min = f64::INFINITY;
            let mut w_max = 0.0_f64;
            for h in &piece_ref.c {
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
            let he = piece_ref.hom_cartesian_err()?;
            let r = add_up(
                add_up(
                    mul_up(2.0, hull_pad),
                    mul_up(32.0 * f64::EPSILON, pos_scale),
                ),
                he,
            );
            r.is_finite().then_some(r)
        };
        if clip.is_none() {
            if let Some(r0_box) = piece_r_box(pb, 0) {
                if boxes_apart_ivl_directed(pb.bounds(), pa_box_ivl, r0_box) {
                    return PieceDisjoint::Apart;
                }
            }
        }
        let pa_mid = [
            0.5 * (pa_mid_ivl[0].0 + pa_mid_ivl[0].1),
            0.5 * (pa_mid_ivl[1].0 + pa_mid_ivl[1].1),
            0.5 * (pa_mid_ivl[2].0 + pa_mid_ivl[2].1),
        ];
        // Choose closest initial seed on `pb` (comparing 3×3 grid + wrapped `uv_seed`).
        let mut best_seed = (0.5 * (s0 + s1), 0.5 * (t0 + t1));
        let mut best_d2 = f64::INFINITY;
        for &su_f in &[s0, 0.5 * (s0 + s1), s1] {
            for &sv_f in &[t0, 0.5 * (t0 + t1), t1] {
                let d_vec = sub(pb.evaluate(su_f, sv_f).point, pa_mid);
                let d2 = dot(d_vec, d_vec);
                if d2 < best_d2 {
                    best_d2 = d2;
                    best_seed = (su_f, sv_f);
                }
            }
        }
        let d_dom = self.domain;
        let (su_dom, sv_dom) = (d_dom[1] - d_dom[0], d_dom[3] - d_dom[2]);
        let u_shifts: &[f64] = if self.closed[0] {
            &[0.0, -su_dom, su_dom]
        } else {
            &[0.0]
        };
        let v_shifts: &[f64] = if self.closed[1] {
            &[0.0, -sv_dom, sv_dom]
        } else {
            &[0.0]
        };
        for &du_s in u_shifts {
            for &dv_s in v_shifts {
                let bs = (uv_seed.0 + du_s - pb.u0) / tdu;
                let bt = (uv_seed.1 + dv_s - pb.v0) / tdv;
                if (-0.05..=1.05).contains(&bs) && (-0.05..=1.05).contains(&bt) {
                    let cs = bs.clamp(s0, s1);
                    let ct = bt.clamp(t0, t1);
                    let d_vec = sub(pb.evaluate(cs, ct).point, pa_mid);
                    let d2 = dot(d_vec, d_vec);
                    if d2 < best_d2 {
                        best_d2 = d2;
                        best_seed = (bs, bt);
                    }
                }
            }
        }

        let mut extra_axes: Vec<V3> = Vec::with_capacity(3);
        let init_rects =
            match certify_ray_disjoint_box_on_piece(pb, best_seed, pa_mid_ivl, da_bnd, hy) {
                RayDisjoint::Box {
                    bu,
                    bv,
                    u_dual,
                    v_dual,
                    n,
                } => {
                    extra_axes.push(n);
                    extra_axes.push(u_dual);
                    extra_axes.push(v_dual);
                    subtract_rect(&[(s0, s1, t0, t1)], (bu.0, bu.1, bv.0, bv.1))
                }
                RayDisjoint::MidHit => return PieceDisjoint::MidHit,
                RayDisjoint::None => vec![(s0, s1, t0, t1)],
            };
        let mut stack: Vec<(f64, f64, f64, f64, usize)> = init_rects
            .into_iter()
            .map(|(a, b, c, e)| (a, b, c, e, 0))
            .collect();
        let mut budget = if extra_axes.is_empty() {
            96usize
        } else {
            512usize
        };
        let pa_center = [
            0.5 * (pa_box_ivl[0].0 + pa_box_ivl[0].1),
            0.5 * (pa_box_ivl[1].0 + pa_box_ivl[1].1),
            0.5 * (pa_box_ivl[2].0 + pa_box_ivl[2].1),
        ];
        while let Some((qs0, qs1, qt0, qt1, depth)) = stack.pop() {
            if !(qs1 > qs0 && qt1 > qt0) {
                continue;
            }
            let sub_p = if qs0 == 0.0 && qs1 == 1.0 && qt0 == 0.0 && qt1 == 1.0 {
                pb.clone_shallow()
            } else {
                pb.restrict(qs0, qs1, qt0, qt1)
            };
            let Some(r_box) = piece_r_box(&sub_p, depth) else {
                return PieceDisjoint::NeedSplit;
            };
            if boxes_apart_ivl_directed(sub_p.bounds(), pa_box_ivl, r_box) {
                continue;
            }
            let sub_pts = sub_p.points();
            let mut apart = false;
            for &ax in &extra_axes {
                if slab_apart_ivl_box(sub_pts, pa_box_ivl, ax, r_box) {
                    apart = true;
                    break;
                }
            }
            if apart {
                continue;
            }
            let mid = sub_p.evaluate(0.5, 0.5);
            let sep = sub(pa_center, mid.point);
            let sep_len = norm(sep);
            if sep_len > f64::MIN_POSITIVE && sep_len.is_finite() {
                let sep_u = scale(sep, 1.0 / sep_len);
                if slab_apart_ivl_box(sub_pts, pa_box_ivl, sep_u, r_box) {
                    continue;
                }
            }
            let n_raw = cross(mid.ds, mid.dt);
            let n_len = norm(n_raw);
            if n_len > f64::MIN_POSITIVE && n_len.is_finite() {
                let n_u = scale(n_raw, 1.0 / n_len);
                if slab_apart_ivl_box(sub_pts, pa_box_ivl, n_u, r_box) {
                    continue;
                }
                let ds_len = norm(mid.ds);
                if ds_len > f64::MIN_POSITIVE && ds_len.is_finite() {
                    let q1_u = scale(mid.ds, 1.0 / ds_len);
                    let q2_raw = cross(n_u, q1_u);
                    let q2_len = norm(q2_raw);
                    if slab_apart_ivl_box(sub_pts, pa_box_ivl, q1_u, r_box)
                        || (q2_len > 0.5
                            && slab_apart_ivl_box(
                                sub_pts,
                                pa_box_ivl,
                                scale(q2_raw, 1.0 / q2_len),
                                r_box,
                            ))
                    {
                        continue;
                    }
                }
            }
            if depth >= 6 {
                match certify_ray_disjoint_box_on_piece(
                    pb,
                    (0.5 * (qs0 + qs1), 0.5 * (qt0 + qt1)),
                    pa_mid_ivl,
                    da_bnd,
                    hy,
                ) {
                    RayDisjoint::Box { bu, bv, .. }
                        if bu.0 <= qs0 && bu.1 >= qs1 && bv.0 <= qt0 && bv.1 >= qt1 =>
                    {
                        continue;
                    }
                    RayDisjoint::MidHit => return PieceDisjoint::MidHit,
                    _ => {}
                }
            }
            if depth >= 32 || budget == 0 {
                return PieceDisjoint::NeedSplit;
            }
            budget -= 1;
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
        PieceDisjoint::Apart
    }

    /// True 3D Clarke/Brouwer Krawczyk surface-surface intersection existence proof in
    /// genuine bit-exact directed interval arithmetic: proves there rigorously EXISTS
    /// an exact real solution `(y_true, u_true, v_true)` with
    /// `piece_a(x_piece, y_true) == self(u_true, v_true)`, `y_true` inside the
    /// owning sweep's certified branch band `y_band`, and `(u_true, v_true)` inside
    /// `self.domain ∩ clip` (strictly inside on every non-coincident open axis, crossing
    /// exact zero-jump interior knots seamlessly via `deriv_bounds_domain`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn certify_iso_hit_3d(
        &self,
        piece_a: &Piece,
        dir: usize,
        x_piece: f64,
        y_seed: f64,
        uv_seed: (f64, f64),
        y_band: (f64, f64),
        clip: Option<[f64; 4]>,
        coincident_edges: [bool; 4],
    ) -> Option<((f64, f64), (f64, f64))> {
        if !(x_piece.is_finite()
            && y_seed.is_finite()
            && uv_seed.0.is_finite()
            && uv_seed.1.is_finite()
            && y_band.0.is_finite()
            && y_band.1.is_finite()
            && y_band.1 >= y_band.0)
        {
            return None;
        }
        let d = self.domain;
        let (su, sv) = (d[1] - d[0], d[3] - d[2]);
        if !(su > 0.0 && sv > 0.0 && su.is_finite() && sv.is_finite()) {
            return None;
        }
        let (s0, t0) = if dir == 0 {
            (x_piece, y_seed)
        } else {
            (y_seed, x_piece)
        };
        let ((sa, ta), quv_raw) = self
            .polish_iso_hit(piece_a, dir, s0, t0, uv_seed)
            .filter(|&((ps, pt), _)| {
                let py = if dir == 0 { pt } else { ps };
                py >= y_band.0 && py <= y_band.1
            })
            .unwrap_or(((s0, t0), uv_seed));
        let quv = self.wrap_domain_uv(quv_raw.0, quv_raw.1);
        let y = if dir == 0 { ta } else { sa };
        if !(y >= y_band.0 && y <= y_band.1 && y.is_finite()) {
            return None;
        }
        let y_lo_lim = y_band.0.max(0.0);
        let y_hi_lim = y_band.1.min(1.0);
        let pa_ivl = piece_a.eval_ivl(sa, ta)?;
        let ea = piece_a.evaluate(sa, ta);
        let da = if dir == 0 { ea.dt } else { ea.ds };
        if !da.iter().all(|v| v.is_finite()) {
            return None;
        }
        let pb_ivl = self.eval_ivl_domain(quv.0, quv.1)?;
        let (_, ju0, jv0) = self.eval_domain(quv.0, quv.1)?;
        let phi0: Bounds3 = [
            sub_ivl_inv(pa_ivl[0], pb_ivl[0]),
            sub_ivl_inv(pa_ivl[1], pb_ivl[1]),
            sub_ivl_inv(pa_ivl[2], pb_ivl[2]),
        ];
        let j0 = [da, [-ju0[0], -ju0[1], -ju0[2]], [-jv0[0], -jv0[1], -jv0[2]]];
        let c_inv = invert_3x3(j0)?;
        let mut r0 = [0.0_f64; 3];
        for (slot, c_row) in r0.iter_mut().zip(&c_inv) {
            let s01 = add_ivl_inv(
                scale_ivl_inv(c_row[0], phi0[0]),
                scale_ivl_inv(c_row[1], phi0[1]),
            );
            let s012 = add_ivl_inv(s01, scale_ivl_inv(c_row[2], phi0[2]));
            *slot = max_abs_ivl_inv(s012);
        }
        if !r0.iter().all(|v| v.is_finite()) {
            return None;
        }
        let hx = mul_up(f64::EPSILON, x_piece.abs().max(1.0)).max(1e-15);
        let floors = [
            mul_up(f64::EPSILON, y.abs()).max(1e-18),
            mul_up(f64::EPSILON, quv.0.abs()).max(1e-18),
            mul_up(f64::EPSILON, quv.1.abs()).max(1e-18),
        ];
        let r0_rel = r0[0].max(r0[1] / su).max(r0[2] / sv);
        let candidates: [[f64; 3]; 4] = [
            [
                mul_up(1.5, r0[0]).max(floors[0]),
                mul_up(1.5, r0[1]).max(floors[1]),
                mul_up(1.5, r0[2]).max(floors[2]),
            ],
            [
                mul_up(4.0, r0[0]).max(floors[0]),
                mul_up(4.0, r0[1]).max(floors[1]),
                mul_up(4.0, r0[2]).max(floors[2]),
            ],
            [
                mul_up(1.5, r0_rel).max(floors[0]),
                mul_up(1.5, mul_up(r0_rel, su)).max(floors[1]),
                mul_up(1.5, mul_up(r0_rel, sv)).max(floors[2]),
            ],
            [
                mul_up(4.0, r0_rel).max(floors[0]),
                mul_up(4.0, mul_up(r0_rel, su)).max(floors[1]),
                mul_up(4.0, mul_up(r0_rel, sv)).max(floors[2]),
            ],
        ];
        for rad in candidates {
            if !(rad[0].is_finite()
                && rad[1].is_finite()
                && rad[2].is_finite()
                && rad[0] <= 0.25
                && rad[1] <= 0.25 * su
                && rad[2] <= 0.25 * sv)
            {
                continue;
            }
            let y_lo = sub_dn(y, rad[0]);
            let y_hi = add_up(y, rad[0]);
            if !(y_lo >= y_lo_lim && y_hi <= y_hi_lim) {
                continue;
            }
            let u_lo = sub_dn(quv.0, rad[1]);
            let u_hi = add_up(quv.0, rad[1]);
            let v_lo = sub_dn(quv.1, rad[2]);
            let v_hi = add_up(quv.1, rad[2]);
            if !self.domain_box_in_bounds((u_lo, u_hi), (v_lo, v_hi), clip, coincident_edges) {
                continue;
            }
            let da_bnd = if dir == 0 {
                let Some((_, dt_a)) =
                    piece_a.deriv_bounds_on(sub_dn(x_piece, hx), add_up(x_piece, hx), y_lo, y_hi)
                else {
                    continue;
                };
                dt_a
            } else {
                let Some((ds_a, _)) =
                    piece_a.deriv_bounds_on(y_lo, y_hi, sub_dn(x_piece, hx), add_up(x_piece, hx))
                else {
                    continue;
                };
                ds_a
            };
            let Some((ju_b, jv_b)) = self.deriv_bounds_domain(u_lo, u_hi, v_lo, v_hi) else {
                continue;
            };
            let j_cols: [Bounds3; 3] = [da_bnd, neg_bounds3(ju_b), neg_bounds3(jv_b)];
            let mut m_mat = [[0.0_f64; 3]; 3];
            let mut m_ok = true;
            for (i, (c_row, m_row)) in c_inv.iter().zip(&mut m_mat).enumerate() {
                for (j, (j_col, slot)) in j_cols.iter().zip(m_row).enumerate() {
                    let s01 = add_ivl_inv(
                        scale_ivl_inv(c_row[0], j_col[0]),
                        scale_ivl_inv(c_row[1], j_col[1]),
                    );
                    let sum = add_ivl_inv(s01, scale_ivl_inv(c_row[2], j_col[2]));
                    let entry = if i == j {
                        sub_ivl_inv((1.0, 1.0), sum)
                    } else {
                        (-sum.1, -sum.0)
                    };
                    let val = max_abs_ivl_inv(entry);
                    if !val.is_finite() {
                        m_ok = false;
                        break;
                    }
                    *slot = val;
                }
                if !m_ok {
                    break;
                }
            }
            if !m_ok {
                continue;
            }
            let mut contracted = true;
            for ((m_row, &r0_i), &rad_i) in m_mat.iter().zip(&r0).zip(&rad) {
                let st = add_up(
                    add_up(mul_up(m_row[0], rad[0]), mul_up(m_row[1], rad[1])),
                    mul_up(m_row[2], rad[2]),
                );
                if !(st < mul_dn(0.5, rad_i) && add_up(r0_i, st) < rad_i) {
                    contracted = false;
                    break;
                }
            }
            if contracted {
                return Some(((sa, ta), quv));
            }
        }
        None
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
    ///    seams when `seam_jump <= 1e-12 * self.size`). When a non-zero periodic seam jump is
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
        let can_cross_u_seam =
            self.interior_exact && self.closed[0] && self.u_seam_jump <= 1e-12 * self.size;
        let can_cross_v_seam =
            self.interior_exact && self.closed[1] && self.v_seam_jump <= 1e-12 * self.size;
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
            let q_defect = add_up(
                (dot(q1, q1) - 1.0)
                    .abs()
                    .max((dot(q2, q2) - 1.0).abs())
                    .max(dot(q1, q2).abs()),
                16.0 * f64::EPSILON,
            );
            let q_op = next_up_1ulp(add_up(1.0, q_defect).sqrt());
            let c0 = mul_up(
                next_up_1ulp(det::hypot(c_inv_norm[0][0], c_inv_norm[0][1])),
                q_op,
            );
            let c1 = mul_up(
                next_up_1ulp(det::hypot(c_inv_norm[1][0], c_inv_norm[1][1])),
                q_op,
            );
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
                let r_box = add_up(add_up(r_excl, mul_up(2.0, hull_pad)), he);
                if !r_box.is_finite() {
                    return None;
                }
                if boxes_apart(sub_p.bounds(), &pts_box, r_box)
                    || slab_apart(sub_p.points(), pts, q1, r_box)
                    || slab_apart(sub_p.points(), pts, q2, r_box)
                    || slab_apart(sub_p.points(), pts, n, r_box)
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
    pub(crate) fn point_strictly_outside(&self, p: V3, p_err: f64, clip: Option<[f64; 4]>) -> bool {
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
                    if slab_apart(sub_p.points(), pts, sep_u, r_box) {
                        continue;
                    }
                }
                let n_raw = cross(mid.ds, mid.dt);
                let n_len = norm(n_raw);
                if n_len > f64::MIN_POSITIVE && n_len.is_finite() {
                    let n_u = scale(n_raw, 1.0 / n_len);
                    if slab_apart(sub_p.points(), pts, n_u, r_box) {
                        continue;
                    }
                    // Tangent-plane dual axes separate curved/sheared boundary overhangs
                    // (e.g. `y23_t2_ex1_tangent_line`'s `9.64e-7` edge overhang along `w`).
                    let ds_len = norm(mid.ds);
                    if ds_len > f64::MIN_POSITIVE && ds_len.is_finite() {
                        let q1_u = scale(mid.ds, 1.0 / ds_len);
                        let q2_raw = cross(n_u, q1_u);
                        let q2_len = norm(q2_raw);
                        if slab_apart(sub_p.points(), pts, q1_u, r_box)
                            || (q2_len > 0.5
                                && slab_apart(
                                    sub_p.points(),
                                    pts,
                                    scale(q2_raw, 1.0 / q2_len),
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

    /// Whether `(u, v)` lies on one of the patch's proved collapsed pole/apex edges.
    pub(crate) fn on_collapsed_edge(&self, (u, v): (f64, f64)) -> bool {
        let d = self.domain;
        let (su, sv) = ((d[1] - d[0]).abs().max(1.0), (d[3] - d[2]).abs().max(1.0));
        (self.collapsed[0] && (u - d[0]).abs() <= 1e-12 * su)
            || (self.collapsed[1] && (u - d[1]).abs() <= 1e-12 * su)
            || (self.collapsed[2] && (v - d[2]).abs() <= 1e-12 * sv)
            || (self.collapsed[3] && (v - d[3]).abs() <= 1e-12 * sv)
    }

    /// Exact boundary carriers for every non-seam boundary side of this patch:
    /// exact coordinate planes `(origin, axis_normal)` proved with zero real-number
    /// residual on every homogeneous control point, and exact original rational
    /// Bézier edge segments for every other boundary side.
    pub fn boundary_carriers(&self) -> BoundaryCarriers {
        let d = self.domain;
        let eps_u = 1e-12 * (d[1] - d[0]).abs().max(1.0);
        let eps_v = 1e-12 * (d[3] - d[2]).abs().max(1.0);
        let mut out = BoundaryCarriers::default();
        for e in 0..4 {
            // Closed periodic seams are chart joins, never exit boundaries.
            if (e < 2 && self.closed[0]) || (e >= 2 && self.closed[1]) {
                continue;
            }
            let seg_pieces: Vec<(usize, &Piece)> = self
                .pieces
                .iter()
                .enumerate()
                .filter(|(_, p)| match e {
                    0 => (p.u0 - d[0]).abs() <= eps_u,
                    1 => (p.u1 - d[1]).abs() <= eps_u,
                    2 => (p.v0 - d[2]).abs() <= eps_v,
                    _ => (p.v1 - d[3]).abs() <= eps_v,
                })
                .collect();
            let segs: Vec<EdgeCarrier> = seg_pieces
                .iter()
                .map(|&(p_idx, p)| EdgeCarrier {
                    curve: p.edge(e),
                    min_stretch: certified_edge_min_stretch(&self.pieces, p_idx, e, d),
                    side_edge: e,
                    piece_idx: Some(p_idx),
                    exact_from_patch: p.is_exact_from_patch(),
                    hom_err_3d: p.hom_cartesian_err().unwrap_or(f64::INFINITY),
                    hom_err: p.edge_hom_err(e),
                    c_err: p.edge_c_err(e),
                })
                .collect();
            let all_h: Vec<H> = segs
                .iter()
                .flat_map(|seg| seg.curve.iter().copied())
                .collect();
            let Some(&h0) = all_h.first() else {
                continue;
            };
            if !(h0[3].is_finite() && h0[3] > 0.0) {
                out.edges.extend(segs);
                continue;
            }
            let p0 = [h0[0] / h0[3], h0[1] / h0[3], h0[2] / h0[3]];
            if self.collapsed.get(e).copied().unwrap_or(false) {
                // Collapsed pole or cone apex (proved exact): add an axial separator
                // plane through the pole (retaining the collapsed edge segments as fallback).
                if let Some(f) = self.analytic.as_ref().and_then(Surf::frame) {
                    push_unique_plane(&mut out.planes, p0, [f.z.x, f.z.y, f.z.z], segs);
                } else {
                    let (mut sum, mut count) = ([0.0; 3], 0usize);
                    for piece in &self.pieces {
                        for &pt in piece.points() {
                            sum = [sum[0] + pt[0], sum[1] + pt[1], sum[2] + pt[2]];
                            count += 1;
                        }
                    }
                    if count > 0 {
                        let inv = 1.0 / count as f64;
                        let centroid = [sum[0] * inv, sum[1] * inv, sum[2] * inv];
                        let axis = sub(centroid, p0);
                        if norm(axis) > f64::MIN_POSITIVE {
                            push_unique_plane(&mut out.planes, p0, axis, segs);
                        } else {
                            out.edges.extend(segs);
                        }
                    } else {
                        out.edges.extend(segs);
                    }
                }
                continue;
            }
            let side_uv = |t: f64| match e {
                0 => (d[0], d[2] + t * (d[3] - d[2])),
                1 => (d[1], d[2] + t * (d[3] - d[2])),
                2 => (d[0] + t * (d[1] - d[0]), d[2]),
                _ => (d[0] + t * (d[1] - d[0]), d[3]),
            };
            // Only substitute a plane carrier when every homogeneous control point lies
            // on an exact coordinate plane `x = c`, `y = c`, or `z = c` with ZERO real-number
            // residual (`h[axis] = c * h[3]`); never promote an approximately fitted plane.
            // Always retain the original finite Bézier edge segments on `PlaneCarrier.fallback_edges`
            // so a sweep lying inside the plane still resolves against the finite edge!
            let axis_exact = [
                seg_pieces
                    .iter()
                    .all(|(_, p)| p.hom_err[0] == 0.0 && p.hom_err[3] == 0.0),
                seg_pieces
                    .iter()
                    .all(|(_, p)| p.hom_err[1] == 0.0 && p.hom_err[3] == 0.0),
                seg_pieces
                    .iter()
                    .all(|(_, p)| p.hom_err[2] == 0.0 && p.hom_err[3] == 0.0),
            ];
            if let Some((o, n)) =
                exact_coord_plane(&all_h, axis_exact, 1e-6 * self.size, |axis_n| {
                    let mut max_dot = 0.0_f64;
                    for &t in &[0.15, 0.5, 0.85] {
                        let (u, v) = side_uv(t);
                        let ns = self.at(u, v).1;
                        let len = norm(ns);
                        if !(len > f64::MIN_POSITIVE) {
                            return None;
                        }
                        let c = dot(axis_n, ns).abs() / len;
                        if !(c < 0.99) {
                            return None;
                        }
                        max_dot = max_dot.max(c);
                    }
                    Some(max_dot)
                })
            {
                push_unique_plane(&mut out.planes, o, n, segs);
                continue;
            }
            out.edges.extend(segs);
        }
        out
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
        let hom_sum = add_up(ep, eq);
        if p.is_exact_from_patch() && q.is_exact_from_patch() && edges_exact_equal(e1, e2) {
            return Some(0.0);
        }
        if e1.len() != e2.len() {
            return None;
        }
        let mut max_d = 0.0_f64;
        for (&a, &b) in e1.iter().zip(e2) {
            if !(a[3] > 0.0 && b[3] > 0.0 && a[3].is_finite() && b[3].is_finite()) {
                return None;
            }
            let pa = [a[0] / a[3], a[1] / a[3], a[2] / a[3]];
            let pb = [b[0] / b[3], b[1] / b[3], b[2] / b[3]];
            let dist = norm(sub(pa, pb));
            if !(dist.is_finite() && dist <= 1e-12 * size) {
                return None;
            }
            max_d = max_d.max(dist);
        }
        Some(add_up(
            add_up(max_d, hom_sum),
            mul_up(16.0 * f64::EPSILON, size),
        ))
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
            if i == j {
                continue;
            }
            // Reject overlapping interiors so `interior_exact` implies single-valuedness.
            if p.u0.max(q.u0) < p.u1.min(q.u1) && p.v0.max(q.v0) < p.v1.min(q.v1) {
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

/// Rigorous lower bound on `piece`'s normalized domain inverse-stretch across a
/// two-sided collar of half-width `cert_hw >= 1e-10` around boundary edge `e`
/// (`0.0` if not proved strictly positive), WITH global same-branch separation
/// across all pieces in `pieces` so no folded second sheet can masquerade as the
/// edge collar.
///
/// On each of 8 overlapping sub-strips `S_k` covering edge `e` with full two-sided
/// `L∞` margin `cert_hw` in BOTH normal and tangential directions:
/// 1. Computes recentered outward-enclosed derivative intervals via
///    `Piece::deriv_bounds_on` (never restricting un-recentered coordinates first).
/// 2. Forms a fixed orthonormal projected chart `Q = [q1, q2]` and `2×2` inverse
///    `C = (Q^T J_0)^{-1}` in normalized domain coordinates.
/// 3. Proves Krawczyk contraction `alpha = ||I - C Q^T J([S_k])||_∞ <= 0.5` across
///    the entire strip `S_k` (global injectivity + 3D lower bound
///    `||P(x) - P(y)||_2 >= s_min · ||x - y||_∞` on `S_k`).
/// 4. Proves global same-branch separation: every sub-box of `piece \ S_k` and
///    every other piece in `pieces` is either `boxes_apart` from `E_k` padded by
///    the collar strip radius `COLLAR_STRIP_ULPS * eps * s_min` (plus convex-hull
///    rounding), or abuts `S_k` across an exact continuous knot line with the
///    EXACT same chart `(Q, C)` contracting at `alpha <= 0.5`.
fn certified_edge_min_stretch(
    pieces: &[Piece],
    piece_idx: usize,
    e: usize,
    domain: [f64; 4],
) -> f64 {
    const STRIP_NORM: f64 = 1e-4;
    let Some(piece) = pieces.get(piece_idx) else {
        return 0.0;
    };
    let (du, dv) = (piece.u1 - piece.u0, piece.v1 - piece.v0);
    let (su, sv) = (domain[1] - domain[0], domain[3] - domain[2]);
    if !(du > 0.0
        && dv > 0.0
        && su > 0.0
        && sv > 0.0
        && du.is_finite()
        && dv.is_finite()
        && su.is_finite()
        && sv.is_finite())
    {
        return 0.0;
    }
    let hs = (STRIP_NORM * su / du).min(0.125);
    let ht = (STRIP_NORM * sv / dv).min(0.125);
    let cert_hw = (hs * du / su).min(ht * dv / sv);
    if !(cert_hw >= 1e-10) {
        return 0.0;
    }
    let ku_ivl = (div_dn(su, du), div_up(su, du));
    let kv_ivl = (div_dn(sv, dv), div_up(sv, dv));
    if !(ku_ivl.0 > 0.0 && ku_ivl.1.is_finite() && kv_ivl.0 > 0.0 && kv_ivl.1.is_finite()) {
        return 0.0;
    }

    let full_edge = piece.edge(e);
    let n_strips = 8usize;
    let mut min_stretch = f64::INFINITY;
    for k in 0..n_strips {
        let a0 = k as f64 / n_strips as f64;
        let a1 = (k + 1) as f64 / n_strips as f64;
        let am = 0.5 * (a0 + a1);
        // Extend each strip by ±hs / ±ht in BOTH axes so every point on the edge
        // segment `[a0, a1]` (including strip boundaries and corners) has its full
        // two-sided `L∞` ball `B_∞((u0, v0), cert_hw)` strictly inside `S_k`.
        let (s0, s1, t0, t1, sm, tm) = match e {
            0 => (-hs, hs, a0 - ht, a1 + ht, 0.0, am),
            1 => (1.0 - hs, 1.0 + hs, a0 - ht, a1 + ht, 1.0, am),
            2 => (a0 - hs, a1 + hs, -ht, ht, am, 0.0),
            _ => (a0 - hs, a1 + hs, 1.0 - ht, 1.0 + ht, am, 1.0),
        };
        let Some((ds_bnd, dt_bnd)) = piece.deriv_bounds_on(s0, s1, t0, t1) else {
            return 0.0;
        };
        let ju_bnd: Bounds3 = [
            mul_ivl_inv(ku_ivl, ds_bnd[0]),
            mul_ivl_inv(ku_ivl, ds_bnd[1]),
            mul_ivl_inv(ku_ivl, ds_bnd[2]),
        ];
        let jv_bnd: Bounds3 = [
            mul_ivl_inv(kv_ivl, dt_bnd[0]),
            mul_ivl_inv(kv_ivl, dt_bnd[1]),
            mul_ivl_inv(kv_ivl, dt_bnd[2]),
        ];
        let em = piece.evaluate(sm, tm);
        let j0_u = scale(em.ds, su / du);
        let j0_v = scale(em.dt, sv / dv);
        let Some((q1, q2, c_inv)) = proj_chart_inverse(j0_u, j0_v) else {
            return 0.0;
        };
        let Some(alpha) = proj_krawczyk_alpha(q1, q2, c_inv, ju_bnd, jv_bnd) else {
            return 0.0;
        };
        if !(alpha <= 0.5) {
            return 0.0;
        }
        // Outward upper bound on `||C Q^T||_{2→∞}` including `Q`'s floating-point
        // orthonormality defect (`||q1||, ||q2||, |q1·q2|`).
        let q_defect = add_up(
            (dot(q1, q1) - 1.0)
                .abs()
                .max((dot(q2, q2) - 1.0).abs())
                .max(dot(q1, q2).abs()),
            16.0 * f64::EPSILON,
        );
        let q_op = next_up_1ulp(add_up(1.0, q_defect).sqrt());
        let row0 = next_up_1ulp(det::hypot(c_inv[0][0], c_inv[0][1]));
        let row1 = next_up_1ulp(det::hypot(c_inv[1][0], c_inv[1][1]));
        let c_op = mul_up(row0.max(row1), q_op);
        if !(c_op > 0.0 && c_op.is_finite()) {
            return 0.0;
        }
        let s_min = div_dn(sub_dn(1.0, alpha), c_op);
        if !(s_min > 0.0 && s_min.is_finite()) {
            return 0.0;
        }

        // Global same-branch separation for strip `S_k`:
        // 1. Expand `S_k` to the largest box `U_k ⊇ S_k` on `piece` (trying whole piece `[0, 1]^2`
        //    first!) where `(q1, q2, c_inv)` contracts with `alpha_u < 0.9` — proving global
        //    injectivity on `U_k` without needing AABB complement checks on translated/bilinear pieces.
        // 2. Prove every remaining complement rectangle of `piece \ U_k` and every other piece in
        //    `pieces` is separated from `E_k` padded by `pad_k` using AABB + orthonormal frame slabs
        //    `(q1, q2, n)` (or abuts `U_k` continuously under the exact same chart).
        let n_raw = cross(q1, q2);
        let n_len = norm(n_raw);
        if !(n_len > 0.5 && n_len.is_finite()) {
            return 0.0;
        }
        let n_axis = scale(n_raw, 1.0 / n_len);
        let mut us0 = s0.clamp(0.0, 1.0);
        let mut us1 = s1.clamp(0.0, 1.0);
        let mut ut0 = t0.clamp(0.0, 1.0);
        let mut ut1 = t1.clamp(0.0, 1.0);
        let check_piece_box = |bs0: f64, bs1: f64, bt0: f64, bt1: f64| -> bool {
            let Some((ds_u, dt_u)) = piece.deriv_bounds_on(bs0, bs1, bt0, bt1) else {
                return false;
            };
            let ju_u: Bounds3 = [
                mul_ivl_inv(ku_ivl, ds_u[0]),
                mul_ivl_inv(ku_ivl, ds_u[1]),
                mul_ivl_inv(ku_ivl, ds_u[2]),
            ];
            let jv_u: Bounds3 = [
                mul_ivl_inv(kv_ivl, dt_u[0]),
                mul_ivl_inv(kv_ivl, dt_u[1]),
                mul_ivl_inv(kv_ivl, dt_u[2]),
            ];
            proj_krawczyk_alpha(q1, q2, c_inv, ju_u, jv_u).is_some_and(|a| a < 0.9)
        };
        if check_piece_box(s0.min(0.0), s1.max(1.0), t0.min(0.0), t1.max(1.0)) {
            (us0, us1, ut0, ut1) = (0.0, 1.0, 0.0, 1.0);
        } else {
            for h in [0.5_f64, 0.25, 0.1, 0.04, 0.01] {
                let (bs0, bs1, bt0, bt1) = match e {
                    0 => (-hs, h.max(hs), (a0 - h).max(0.0), (a1 + h).min(1.0)),
                    1 => (
                        (1.0 - h).min(1.0 - hs),
                        1.0 + hs,
                        (a0 - h).max(0.0),
                        (a1 + h).min(1.0),
                    ),
                    2 => ((a0 - h).max(0.0), (a1 + h).min(1.0), -ht, h.max(ht)),
                    _ => (
                        (a0 - h).max(0.0),
                        (a1 + h).min(1.0),
                        (1.0 - h).min(1.0 - ht),
                        1.0 + ht,
                    ),
                };
                if check_piece_box(bs0, bs1, bt0, bt1) {
                    us0 = bs0.clamp(0.0, 1.0);
                    us1 = bs1.clamp(0.0, 1.0);
                    ut0 = bt0.clamp(0.0, 1.0);
                    ut1 = bt1.clamp(0.0, 1.0);
                    break;
                }
            }
        }

        let comp = subtract_rect(&[(0.0, 1.0, 0.0, 1.0)], (us0, us1, ut0, ut1));
        let need_other = pieces.len() > 1;
        if !comp.is_empty() || need_other {
            let e_k = restrict_curve(&full_edge, a0, a1);
            let e_k_hull = curve_hull(&e_k);
            let pos_sc = e_k_hull
                .bounds
                .iter()
                .fold(piece.size(), |acc, &x| acc.max(x.abs()))
                .max(f64::MIN_POSITIVE);
            let pad_k = add_up(
                mul_up(COLLAR_STRIP_ULPS * f64::EPSILON, s_min),
                mul_up(32.0 * f64::EPSILON, pos_sc),
            );
            let frame = [q1, q2, n_axis];
            if !comp.is_empty()
                && !edge_strip_boxes_apart(
                    piece,
                    &e_k_hull.bounds,
                    &e_k_hull.points,
                    frame,
                    pad_k,
                    comp,
                    None,
                )
            {
                return 0.0;
            }
            let strip_dom = (
                piece.u0 + us0 * du,
                piece.u0 + us1 * du,
                piece.v0 + ut0 * dv,
                piece.v0 + ut1 * dv,
            );
            for (o_idx, other) in pieces.iter().enumerate() {
                if o_idx == piece_idx {
                    continue;
                }
                if boxes_apart(other.bounds(), &e_k_hull.bounds, pad_k)
                    || slab_apart(other.points(), &e_k_hull.points, q1, pad_k)
                    || slab_apart(other.points(), &e_k_hull.points, q2, pad_k)
                    || slab_apart(other.points(), &e_k_hull.points, n_axis, pad_k)
                {
                    continue;
                }
                let adj_ctx = EdgeAdjCtx {
                    piece,
                    strip_dom,
                    su,
                    sv,
                    q1,
                    q2,
                    c_inv,
                };
                if !edge_strip_boxes_apart(
                    other,
                    &e_k_hull.bounds,
                    &e_k_hull.points,
                    frame,
                    pad_k,
                    vec![(0.0, 1.0, 0.0, 1.0)],
                    Some(&adj_ctx),
                ) {
                    return 0.0;
                }
            }
        }
        min_stretch = min_stretch.min(s_min);
    }
    if min_stretch.is_finite() && min_stretch > 0.0 {
        min_stretch
    } else {
        0.0
    }
}

struct EdgeAdjCtx<'a> {
    piece: &'a Piece,
    strip_dom: (f64, f64, f64, f64),
    su: f64,
    sv: f64,
    q1: V3,
    q2: V3,
    c_inv: [[f64; 2]; 2],
}

/// Certifies that every sub-box in `init` of `target` is strictly separated from
/// `edge_bounds`/`edge_points` padded by `pad` (via AABB or orthonormal frame slabs
/// `[q1, q2, n]`), OR (when `adj` is provided) abuts `adj.piece`'s strip across an
/// exact continuous knot line with the exact same normalized-domain chart `(q1, q2, c_inv)`
/// contracting at `alpha < 0.9`.
fn edge_strip_boxes_apart(
    target: &Piece,
    edge_bounds: &[f64; 6],
    edge_points: &[V3],
    frame: [V3; 3],
    pad: f64,
    init: Vec<(f64, f64, f64, f64)>,
    adj: Option<&EdgeAdjCtx<'_>>,
) -> bool {
    let (tdu, tdv) = (target.u1 - target.u0, target.v1 - target.v0);
    if !(tdu > 0.0 && tdv > 0.0) {
        return false;
    }
    let adj_edge: Option<usize> = adj.and_then(|ctx| {
        let p = ctx.piece;
        if target.u0 == p.u1
            && target.v0 == p.v0
            && target.v1 == p.v1
            && edges_exact_equal(&p.edge(1), &target.edge(0))
        {
            Some(0)
        } else if target.u1 == p.u0
            && target.v0 == p.v0
            && target.v1 == p.v1
            && edges_exact_equal(&p.edge(0), &target.edge(1))
        {
            Some(1)
        } else if target.v0 == p.v1
            && target.u0 == p.u0
            && target.u1 == p.u1
            && edges_exact_equal(&p.edge(3), &target.edge(2))
        {
            Some(2)
        } else if target.v1 == p.v0
            && target.u0 == p.u0
            && target.u1 == p.u1
            && edges_exact_equal(&p.edge(2), &target.edge(3))
        {
            Some(3)
        } else {
            None
        }
    });
    let mut stack: Vec<(f64, f64, f64, f64, usize)> = init
        .into_iter()
        .map(|(a, b, c, e)| (a, b, c, e, 0))
        .collect();
    let mut budget = 256usize;
    while let Some((qs0, qs1, qt0, qt1, depth)) = stack.pop() {
        if !(qs1 > qs0 && qt1 > qt0) {
            continue;
        }
        let sub_p = if qs0 == 0.0 && qs1 == 1.0 && qt0 == 0.0 && qt1 == 1.0 {
            target.clone_shallow()
        } else {
            target.restrict(qs0, qs1, qt0, qt1)
        };
        let Some(he) = sub_p.hom_cartesian_err() else {
            return false;
        };
        let pad_eff = add_up(pad, he);
        if boxes_apart(sub_p.bounds(), edge_bounds, pad_eff)
            || slab_apart(sub_p.points(), edge_points, frame[0], pad_eff)
            || slab_apart(sub_p.points(), edge_points, frame[1], pad_eff)
            || slab_apart(sub_p.points(), edge_points, frame[2], pad_eff)
        {
            continue;
        }
        if let (Some(ctx), Some(ae)) = (adj, adj_edge) {
            let (bu0, bu1, bv0, bv1) = ctx.strip_dom;
            let qu0 = target.u0 + qs0 * tdu;
            let qu1 = target.u0 + qs1 * tdu;
            let qv0 = target.v0 + qt0 * tdv;
            let qv1 = target.v0 + qt1 * tdv;
            let abuts = match ae {
                0 => qs0 == 0.0 && qv0 >= bv0 && qv1 <= bv1,
                1 => qs1 == 1.0 && qv0 >= bv0 && qv1 <= bv1,
                2 => qt0 == 0.0 && qu0 >= bu0 && qu1 <= bu1,
                _ => qt1 == 1.0 && qu0 >= bu0 && qu1 <= bu1,
            };
            if abuts {
                if let Some((ds_q, dt_q)) = target.deriv_bounds_on(qs0, qs1, qt0, qt1) {
                    let ku_t = (div_dn(ctx.su, tdu), div_up(ctx.su, tdu));
                    let kv_t = (div_dn(ctx.sv, tdv), div_up(ctx.sv, tdv));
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
                    if proj_krawczyk_alpha(ctx.q1, ctx.q2, ctx.c_inv, ju_q, jv_q)
                        .is_some_and(|alpha| alpha < 0.9)
                    {
                        continue;
                    }
                }
            }
        }
        if depth >= 14 || budget == 0 {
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

/// Necessary Bernstein box/normal separation check on local Krawczyk box `B`:
/// returns `true` ONLY when `P(B)` is proved strictly disjoint from `conv(pts) ⊕ B_∞(0, pad)`
/// via adaptive 4-level Bernstein subdivision (`boxes_apart` with exact `L∞` radius
/// `pad + hull_pad`, and `slab_apart` along unit `n` with exact `L1(n) * (pad + hull_pad)`).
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
            || slab_apart(sub_p.points(), pts, n, r_slab)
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum PieceDisjoint {
    Apart,
    NeedSplit,
    MidHit,
}

enum RayDisjoint {
    Box {
        bu: (f64, f64),
        bv: (f64, f64),
        u_dual: V3,
        v_dual: V3,
        n: V3,
    },
    MidHit,
    None,
}

/// Bit-exact axis reversal of a Bézier piece (`P_rev(s, t) ≡ P(1 - s, t)` if `flip_u`,
/// or `P(s, 1 - t)` if `!flip_u`): zero floating-point arithmetic, preserving exact control
/// points so high-end seams (`s = 1` or `t = 1`) move to `0.0` with full sub-`1e-16` resolution.
fn flip_piece_axis(pb: &Piece, flip_u: bool) -> Option<Piece> {
    let nu = pb.du + 1;
    let nv = pb.dv + 1;
    if pb.c.len() != nu * nv {
        return None;
    }
    let mut c = Vec::with_capacity(pb.c.len());
    let mut c_err_rev = pb.c_err.as_ref().map(|_| Vec::with_capacity(pb.c.len()));
    for i in 0..nu {
        let src_i = if flip_u { pb.du - i } else { i };
        for j in 0..nv {
            let src_j = if flip_u { j } else { pb.dv - j };
            let src_idx = src_i * nv + src_j;
            c.push(*pb.c.get(src_idx)?);
            if let (Some(dst), Some(src)) = (c_err_rev.as_mut(), pb.c_err.as_ref()) {
                dst.push(*src.get(src_idx)?);
            }
        }
    }
    Some(
        Piece::new(
            pb.patch, pb.u0, pb.u1, pb.v0, pb.v1, pb.du, pb.dv, c, pb.above,
        )
        .with_hom_errs(pb.hom_err, c_err_rev),
    )
}

/// Directed-rounded AABB separation between `piece_box` padded by `r_box` and exact interval
/// box `ivl_box`.
fn boxes_apart_ivl_directed(piece_box: &[f64; 6], ivl_box: Bounds3, r_box: f64) -> bool {
    let (p_lo, p_hi) = piece_box.split_at(3);
    p_lo.iter()
        .zip(p_hi)
        .zip(&ivl_box)
        .any(|((&al, &ah), &(bl, bh))| add_up(ah, r_box) < bl || add_up(bh, r_box) < al)
}

/// Bit-exact directed-rounded separating-slab test between `conv(pts) ⊕ B_∞(0, r_box)` and
/// exact interval box `ivl_box` along `axis`.
fn slab_apart_ivl_box(pts: &[V3], ivl_box: Bounds3, axis: V3, r_box: f64) -> bool {
    if pts.is_empty() || !axis.iter().all(|v| v.is_finite()) || !(r_box >= 0.0 && r_box.is_finite())
    {
        return false;
    }
    let mut a_lo = f64::INFINITY;
    let mut a_hi = f64::NEG_INFINITY;
    for &p in pts {
        let d = dot_ivl_inv(axis, [(p[0], p[0]), (p[1], p[1]), (p[2], p[2])]);
        a_lo = a_lo.min(d.0);
        a_hi = a_hi.max(d.1);
    }
    let (b_lo, b_hi) = dot_ivl_inv(axis, ivl_box);
    let axis_l1 = add_up(add_up(axis[0].abs(), axis[1].abs()), axis[2].abs());
    let pad = mul_up(axis_l1, r_box);
    if !(a_lo.is_finite()
        && a_hi.is_finite()
        && b_lo.is_finite()
        && b_hi.is_finite()
        && pad.is_finite())
    {
        return false;
    }
    add_up(a_hi, pad) < b_lo || add_up(b_hi, pad) < a_lo
}

/// Piece-local 3×3 Clarke/Brouwer ray-Krawczyk disjointness certificate over `U = [bu_lo, bu_hi] × [bv_lo, bv_hi]`:
/// proves that `Ψ(bu, bv, λ) = P_pb(bu, bv) - λ n - p_a = 0` has a UNIQUE solution inside `U`
/// over ALL `λ ∈ ℝ` (because `∂Ψ/∂λ = -n` is constant and `||I - C J(U)||_{∞,rad} < 0.5`),
/// with `0 ∉ [λ_lo, λ_hi]`, hence `P_pb(bu, bv) != p_a` for EVERY `(bu, bv) ∈ U` and EVERY
/// `p_a ∈ pa_mid_ivl + [-hy, hy] * da_bnd`.
fn certify_ray_disjoint_box_on_piece(
    pb: &Piece,
    seed: (f64, f64),
    pa_mid_ivl: Bounds3,
    da_bnd: Bounds3,
    hy: f64,
) -> RayDisjoint {
    let pa_mid = [
        0.5 * (pa_mid_ivl[0].0 + pa_mid_ivl[0].1),
        0.5 * (pa_mid_ivl[1].0 + pa_mid_ivl[1].1),
        0.5 * (pa_mid_ivl[2].0 + pa_mid_ivl[2].1),
    ];
    let (mut bu, mut bv) = (seed.0.clamp(-0.04, 1.04), seed.1.clamp(-0.04, 1.04));
    let mut n = {
        let e0 = pb.evaluate(bu, bv);
        let nr = cross(e0.ds, e0.dt);
        let nl = norm(nr);
        if !(nl > f64::MIN_POSITIVE && nl.is_finite()) {
            return RayDisjoint::None;
        }
        scale(nr, 1.0 / nl)
    };
    let mut lam = dot(sub(pb.evaluate(bu, bv).point, pa_mid), n);
    if !lam.is_finite() {
        return RayDisjoint::None;
    }
    for iter in 0..10 {
        let eb = pb.evaluate(bu, bv);
        if iter == 6 {
            let nr = cross(eb.ds, eb.dt);
            let nl = norm(nr);
            if nl > f64::MIN_POSITIVE && nl.is_finite() {
                n = scale(nr, 1.0 / nl);
                lam = dot(sub(eb.point, pa_mid), n);
            }
        }
        let rhs = sub(sub(eb.point, scale(n, lam)), pa_mid);
        let Some(c_it) = invert_3x3([eb.ds, eb.dt, [-n[0], -n[1], -n[2]]]) else {
            break;
        };
        let d0 = dot(c_it[0], rhs);
        let d1 = dot(c_it[1], rhs);
        let d2 = dot(c_it[2], rhs);
        if !(d0.is_finite() && d1.is_finite() && d2.is_finite()) {
            break;
        }
        let (nbu, nbv, nlam) = (bu - d0, bv - d1, lam - d2);
        if !((-0.05..=1.05).contains(&nbu) && (-0.05..=1.05).contains(&nbv) && nlam.is_finite()) {
            break;
        }
        bu = nbu;
        bv = nbv;
        lam = nlam;
        if iter >= 6 && d0.abs().max(d1.abs()).max(d2.abs()) <= 1e-15 {
            break;
        }
    }
    if !((-0.05..=1.05).contains(&bu) && (-0.05..=1.05).contains(&bv) && lam.is_finite()) {
        return RayDisjoint::None;
    }
    let Some(pb_ivl) = pb.eval_ivl(bu, bv) else {
        return RayDisjoint::None;
    };
    let eb0 = pb.evaluate(bu, bv);
    let Some(c_inv) = invert_3x3([eb0.ds, eb0.dt, [-n[0], -n[1], -n[2]]]) else {
        return RayDisjoint::None;
    };
    let diff0: Bounds3 = [
        sub_ivl_inv(
            sub_ivl_inv(pb_ivl[0], scale_ivl_inv(lam, (n[0], n[0]))),
            pa_mid_ivl[0],
        ),
        sub_ivl_inv(
            sub_ivl_inv(pb_ivl[1], scale_ivl_inv(lam, (n[1], n[1]))),
            pa_mid_ivl[1],
        ),
        sub_ivl_inv(
            sub_ivl_inv(pb_ivl[2], scale_ivl_inv(lam, (n[2], n[2]))),
            pa_mid_ivl[2],
        ),
    ];
    let mut base_r0 = [0.0_f64; 3];
    let mut r0 = [0.0_f64; 3];
    for ((b_slot, r_slot), c_row) in base_r0.iter_mut().zip(&mut r0).zip(&c_inv) {
        let base_01 = add_ivl_inv(
            scale_ivl_inv(c_row[0], diff0[0]),
            scale_ivl_inv(c_row[1], diff0[1]),
        );
        let base = add_ivl_inv(base_01, scale_ivl_inv(c_row[2], diff0[2]));
        *b_slot = max_abs_ivl_inv(base);
        let tot = if hy > 0.0 {
            let sl_01 = add_ivl_inv(
                scale_ivl_inv(c_row[0], da_bnd[0]),
                scale_ivl_inv(c_row[1], da_bnd[1]),
            );
            let sl = add_ivl_inv(sl_01, scale_ivl_inv(c_row[2], da_bnd[2]));
            sub_ivl_inv(base, mul_ivl_inv(sl, (-hy, hy)))
        } else {
            base
        };
        *r_slot = max_abs_ivl_inv(tot);
    }
    if !(base_r0.iter().all(|v| v.is_finite()) && r0.iter().all(|v| v.is_finite())) {
        return RayDisjoint::None;
    }
    let abs_lam = lam.abs();
    // If the single midpoint `pa_mid` itself is already within its 1-ULP normal band of `pb`
    // (`|lam| <= base_r0[2]`) AND `(bu, bv)` lies on `pb` (`[0, 1]^2`), no `y`-bisection can
    // separate `pa_mid` from `pb` -> signal immediate early-out.
    if (0.0..=1.0).contains(&bu) && (0.0..=1.0).contains(&bv) && abs_lam <= base_r0[2] {
        return RayDisjoint::MidHit;
    }
    let rad_l = mul_dn(0.95, abs_lam);
    if !(rad_l > r0[2] && rad_l.is_finite()) {
        return RayDisjoint::None;
    }
    let lam_lo = sub_dn(lam, rad_l);
    let lam_hi = add_up(lam, rad_l);
    if !(lam_hi < 0.0 || lam_lo > 0.0) {
        return RayDisjoint::None;
    }
    let u_len = norm(c_inv[0]);
    let v_len = norm(c_inv[1]);
    if !(u_len > f64::MIN_POSITIVE
        && v_len > f64::MIN_POSITIVE
        && u_len.is_finite()
        && v_len.is_finite())
    {
        return RayDisjoint::None;
    }
    let u_dual = scale(c_inv[0], 1.0 / u_len);
    let v_dual = scale(c_inv[1], 1.0 / v_len);
    let neg_n: Bounds3 = [(-n[0], -n[0]), (-n[1], -n[1]), (-n[2], -n[2])];
    let min_r0 = r0[0].max(1e-12);
    let min_r1 = r0[1].max(1e-12);
    // Try larger tangent radii first so the excluded hole `U` is as big as possible
    // (minimizing Whitney complement subdivision depth).
    for &mult in &[64.0_f64, 16.0, 4.0, 2.0, 1.5] {
        let rad = [
            mul_up(mult, min_r0).min(0.05),
            mul_up(mult, min_r1).min(0.05),
            rad_l,
        ];
        if !(rad[0] > r0[0] && rad[1] > r0[1]) {
            continue;
        }
        let bu_lo = sub_dn(bu, rad[0]);
        let bu_hi = add_up(bu, rad[0]);
        let bv_lo = sub_dn(bv, rad[1]);
        let bv_hi = add_up(bv, rad[1]);
        if !(bu_lo >= -0.05 && bu_hi <= 1.05 && bv_lo >= -0.05 && bv_hi <= 1.05) {
            continue;
        }
        let Some((ju_b, jv_b)) = pb.deriv_bounds_on(bu_lo, bu_hi, bv_lo, bv_hi) else {
            continue;
        };
        let j_cols: [Bounds3; 3] = [ju_b, jv_b, neg_n];
        let mut contracted = true;
        for (i, (c_row, (&r0_i, &rad_i))) in c_inv.iter().zip(r0.iter().zip(&rad)).enumerate() {
            let mut step_i = 0.0_f64;
            for (j, (j_col, &rad_j)) in j_cols.iter().zip(&rad).enumerate() {
                let s01 = add_ivl_inv(
                    scale_ivl_inv(c_row[0], j_col[0]),
                    scale_ivl_inv(c_row[1], j_col[1]),
                );
                let sum = add_ivl_inv(s01, scale_ivl_inv(c_row[2], j_col[2]));
                let entry = if i == j {
                    sub_ivl_inv((1.0, 1.0), sum)
                } else {
                    (-sum.1, -sum.0)
                };
                let val = max_abs_ivl_inv(entry);
                if !val.is_finite() {
                    contracted = false;
                    break;
                }
                step_i = add_up(step_i, mul_up(val, rad_j));
            }
            if !(contracted && step_i < mul_dn(0.5, rad_i) && add_up(r0_i, step_i) < rad_i) {
                contracted = false;
                break;
            }
        }
        if contracted {
            return RayDisjoint::Box {
                bu: (bu_lo, bu_hi),
                bv: (bv_lo, bv_hi),
                u_dual,
                v_dual,
                n,
            };
        }
    }
    RayDisjoint::None
}

/// Approximate 3×3 matrix inverse of column matrix `[c0, c1, c2]` via explicit
/// cofactors (`C = adj(J) / det(J)`). Used solely as a Krawczyk preconditioner;
/// soundness is verified independently by directed interval bounds on `I - C J(B)`.
fn invert_3x3(cols: [V3; 3]) -> Option<[[f64; 3]; 3]> {
    let r0 = cross(cols[1], cols[2]);
    let r1 = cross(cols[2], cols[0]);
    let r2 = cross(cols[0], cols[1]);
    let det = dot(cols[0], r0);
    if !(det.is_finite() && det.abs() > 1e-300) {
        return None;
    }
    let inv = 1.0 / det;
    let out = [scale(r0, inv), scale(r1, inv), scale(r2, inv)];
    out.iter().flatten().all(|v| v.is_finite()).then_some(out)
}

/// True 4×4 Clarke/Brouwer Krawczyk surface-surface intersection existence proof in
/// domain coordinates `(u0, v0, u1, v1)` on the normal slice `T · (P_0 - pm) = 0` for
/// `quadric::classify_open`: proves `∃ (u0*, v0*, u1*, v1*)` strictly inside both open
/// domains (crossing exact zero-jump interior knots via `deriv_bounds_domain`) with
/// `P_0(u0*, v0*) == P_1(u1*, v1*)` EXACTLY in `ℝ^3`, `T · (P_0(u0*, v0*) - pm) == 0`,
/// and `||P_0(u0*, v0*) - pm||_∞ <= branch_tol` tying the hit to the queried ellipse gap.
pub(crate) fn certify_surface_pair_slice_4d(
    sides: &[Side; 2],
    q0: (f64, f64),
    q1: (f64, f64),
    pm: V3,
    tangent: V3,
    branch_tol: f64,
) -> bool {
    if !(q0.0.is_finite()
        && q0.1.is_finite()
        && q1.0.is_finite()
        && q1.1.is_finite()
        && pm.iter().all(|x| x.is_finite())
        && tangent.iter().all(|x| x.is_finite())
        && norm(tangent) > 0.5
        && branch_tol.is_finite()
        && branch_tol >= 0.0)
    {
        return false;
    }
    let d0 = sides[0].domain;
    let d1 = sides[1].domain;
    let spans = [d0[1] - d0[0], d0[3] - d0[2], d1[1] - d1[0], d1[3] - d1[2]];
    if !spans.iter().all(|&s| s > 0.0 && s.is_finite()) {
        return false;
    }
    let pads = [
        if sides[0].can_wrap_axis(0).is_some() {
            0.05 * spans[0]
        } else {
            0.0
        },
        if sides[0].can_wrap_axis(1).is_some() {
            0.05 * spans[1]
        } else {
            0.0
        },
        if sides[1].can_wrap_axis(0).is_some() {
            0.05 * spans[2]
        } else {
            0.0
        },
        if sides[1].can_wrap_axis(1).is_some() {
            0.05 * spans[3]
        } else {
            0.0
        },
    ];
    let lo_lim = [
        d0[0] - pads[0],
        d0[2] - pads[1],
        d1[0] - pads[2],
        d1[2] - pads[3],
    ];
    let hi_lim = [
        d0[1] + pads[0],
        d0[3] + pads[1],
        d1[1] + pads[2],
        d1[3] + pads[3],
    ];
    let w0 = sides[0].wrap_domain_uv(q0.0, q0.1);
    let w1 = sides[1].wrap_domain_uv(q1.0, q1.1);
    let mut x = [w0.0, w0.1, w1.0, w1.1];
    for _ in 0..10 {
        let (Some((p0_pt, ju0, jv0)), Some((p1_pt, ju1, jv1))) = (
            sides[0].eval_domain(x[0], x[1]),
            sides[1].eval_domain(x[2], x[3]),
        ) else {
            break;
        };
        let diff = sub(p0_pt, p1_pt);
        let sl = dot(tangent, sub(p0_pt, pm));
        let rhs = [diff[0], diff[1], diff[2], sl];
        let cols = [
            [ju0[0], ju0[1], ju0[2], dot(tangent, ju0)],
            [jv0[0], jv0[1], jv0[2], dot(tangent, jv0)],
            [-ju1[0], -ju1[1], -ju1[2], 0.0],
            [-jv1[0], -jv1[1], -jv1[2], 0.0],
        ];
        let Some(c_inv) = invert_4x4(cols) else {
            break;
        };
        let mut next = [0.0_f64; 4];
        let mut valid = true;
        let mut max_rel_step = 0.0_f64;
        for (idx, ((n_slot, &xi), c_row)) in next.iter_mut().zip(&x).zip(&c_inv).enumerate() {
            let delta = c_row
                .iter()
                .zip(&rhs)
                .fold(0.0_f64, |acc, (&a, &b)| acc + a * b);
            let nv = xi - delta;
            let (l_b, h_b) = (
                lo_lim.get(idx).copied().unwrap_or(f64::INFINITY),
                hi_lim.get(idx).copied().unwrap_or(f64::NEG_INFINITY),
            );
            if !(nv.is_finite() && nv >= l_b && nv <= h_b) {
                valid = false;
                break;
            }
            let sp = spans.get(idx).copied().unwrap_or(1.0);
            max_rel_step = max_rel_step.max(delta.abs() / sp);
            *n_slot = nv;
        }
        if !valid {
            break;
        }
        x = next;
        if max_rel_step <= 4.0 * f64::EPSILON {
            break;
        }
    }
    let (Some(p0_ivl), Some(p1_ivl)) = (
        sides[0].eval_ivl_domain(x[0], x[1]),
        sides[1].eval_ivl_domain(x[2], x[3]),
    ) else {
        return false;
    };
    let (Some((_, ju0, jv0)), Some((_, ju1, jv1))) = (
        sides[0].eval_domain(x[0], x[1]),
        sides[1].eval_domain(x[2], x[3]),
    ) else {
        return false;
    };
    let cols = [
        [ju0[0], ju0[1], ju0[2], dot(tangent, ju0)],
        [jv0[0], jv0[1], jv0[2], dot(tangent, jv0)],
        [-ju1[0], -ju1[1], -ju1[2], 0.0],
        [-jv1[0], -jv1[1], -jv1[2], 0.0],
    ];
    let Some(c_inv) = invert_4x4(cols) else {
        return false;
    };
    let mut p0_minus_pm: Bounds3 = [(0.0, 0.0); 3];
    for (slot, (&(lo, hi), &pk)) in p0_minus_pm.iter_mut().zip(p0_ivl.iter().zip(&pm)) {
        let (dl, el) = two_sum_inv(lo, -pk);
        let (dh, eh) = two_sum_inv(hi, -pk);
        *slot = (sub_dn(dl, el.abs()), add_up(dh, eh.abs()));
    }
    let phi0: [(f64, f64); 4] = [
        sub_ivl_inv(p0_ivl[0], p1_ivl[0]),
        sub_ivl_inv(p0_ivl[1], p1_ivl[1]),
        sub_ivl_inv(p0_ivl[2], p1_ivl[2]),
        dot_ivl_inv(tangent, p0_minus_pm),
    ];
    let mut r0 = [0.0_f64; 4];
    for (slot, c_row) in r0.iter_mut().zip(&c_inv) {
        let mut acc = (0.0, 0.0);
        for (&ck, &fk) in c_row.iter().zip(&phi0) {
            acc = add_ivl_inv(acc, scale_ivl_inv(ck, fk));
        }
        *slot = max_abs_ivl_inv(acc);
    }
    if !r0.iter().all(|v| v.is_finite()) {
        return false;
    }
    let floors = [
        mul_up(f64::EPSILON, x[0].abs()).max(1e-18),
        mul_up(f64::EPSILON, x[1].abs()).max(1e-18),
        mul_up(f64::EPSILON, x[2].abs()).max(1e-18),
        mul_up(f64::EPSILON, x[3].abs()).max(1e-18),
    ];
    let r0_rel = r0
        .iter()
        .zip(&spans)
        .fold(0.0_f64, |m, (&r, &s)| m.max(r / s));
    let candidates: [[f64; 4]; 4] = [
        [
            mul_up(1.5, r0[0]).max(floors[0]),
            mul_up(1.5, r0[1]).max(floors[1]),
            mul_up(1.5, r0[2]).max(floors[2]),
            mul_up(1.5, r0[3]).max(floors[3]),
        ],
        [
            mul_up(4.0, r0[0]).max(floors[0]),
            mul_up(4.0, r0[1]).max(floors[1]),
            mul_up(4.0, r0[2]).max(floors[2]),
            mul_up(4.0, r0[3]).max(floors[3]),
        ],
        [
            mul_up(1.5, mul_up(r0_rel, spans[0])).max(floors[0]),
            mul_up(1.5, mul_up(r0_rel, spans[1])).max(floors[1]),
            mul_up(1.5, mul_up(r0_rel, spans[2])).max(floors[2]),
            mul_up(1.5, mul_up(r0_rel, spans[3])).max(floors[3]),
        ],
        [
            mul_up(4.0, mul_up(r0_rel, spans[0])).max(floors[0]),
            mul_up(4.0, mul_up(r0_rel, spans[1])).max(floors[1]),
            mul_up(4.0, mul_up(r0_rel, spans[2])).max(floors[2]),
            mul_up(4.0, mul_up(r0_rel, spans[3])).max(floors[3]),
        ],
    ];
    for rad in candidates {
        if !rad
            .iter()
            .zip(&spans)
            .all(|(&r, &s)| r.is_finite() && r <= 0.25 * s)
        {
            continue;
        }
        let lo = [
            sub_dn(x[0], rad[0]),
            sub_dn(x[1], rad[1]),
            sub_dn(x[2], rad[2]),
            sub_dn(x[3], rad[3]),
        ];
        let hi = [
            add_up(x[0], rad[0]),
            add_up(x[1], rad[1]),
            add_up(x[2], rad[2]),
            add_up(x[3], rad[3]),
        ];
        if !sides[0].domain_box_in_bounds((lo[0], hi[0]), (lo[1], hi[1]), None, [false; 4])
            || !sides[1].domain_box_in_bounds((lo[2], hi[2]), (lo[3], hi[3]), None, [false; 4])
        {
            continue;
        }
        let (Some((ju0_b, jv0_b)), Some((ju1_b, jv1_b))) = (
            sides[0].deriv_bounds_domain(lo[0], hi[0], lo[1], hi[1]),
            sides[1].deriv_bounds_domain(lo[2], hi[2], lo[3], hi[3]),
        ) else {
            continue;
        };
        let nju1 = neg_bounds3(ju1_b);
        let njv1 = neg_bounds3(jv1_b);
        let j_cols: [[(f64, f64); 4]; 4] = [
            [ju0_b[0], ju0_b[1], ju0_b[2], dot_ivl_inv(tangent, ju0_b)],
            [jv0_b[0], jv0_b[1], jv0_b[2], dot_ivl_inv(tangent, jv0_b)],
            [nju1[0], nju1[1], nju1[2], (0.0, 0.0)],
            [njv1[0], njv1[1], njv1[2], (0.0, 0.0)],
        ];
        let mut contracted = true;
        for (i, (c_row, (&r0_i, &rad_i))) in c_inv.iter().zip(r0.iter().zip(&rad)).enumerate() {
            let mut step_i = 0.0_f64;
            for (j, (j_col, &rad_j)) in j_cols.iter().zip(&rad).enumerate() {
                let mut sum = (0.0, 0.0);
                for (&ck, &jk) in c_row.iter().zip(j_col) {
                    sum = add_ivl_inv(sum, scale_ivl_inv(ck, jk));
                }
                let entry = if i == j {
                    sub_ivl_inv((1.0, 1.0), sum)
                } else {
                    (-sum.1, -sum.0)
                };
                let val = max_abs_ivl_inv(entry);
                if !val.is_finite() {
                    contracted = false;
                    break;
                }
                step_i = add_up(step_i, mul_up(val, rad_j));
            }
            if !(contracted && step_i < mul_dn(0.5, rad_i) && add_up(r0_i, step_i) < rad_i) {
                contracted = false;
                break;
            }
        }
        if !contracted {
            continue;
        }
        // Branch ownership: verify the entire contracted 3D image `P_0(B_0)` lies
        // within `branch_tol` of `pm` (tying the proved 3D hit to this exact open gap).
        let mut owned = true;
        for ((&ju_k, &jv_k), &off0_k) in ju0_b.iter().zip(&jv0_b).zip(&p0_minus_pm) {
            let disp = add_ivl_inv(
                mul_ivl_inv(ju_k, (-rad[0], rad[0])),
                mul_ivl_inv(jv_k, (-rad[1], rad[1])),
            );
            let off = add_ivl_inv(off0_k, disp);
            if max_abs_ivl_inv(off) > branch_tol {
                owned = false;
                break;
            }
        }
        if owned {
            return true;
        }
    }
    false
}

/// Exact partial-pivoting 4×4 matrix inverse (columns given in `cols`; returns row-major inverse).
fn invert_4x4(cols: [[f64; 4]; 4]) -> Option<[[f64; 4]; 4]> {
    let mut a = [[0.0_f64; 8]; 4];
    for (r, row) in a.iter_mut().enumerate() {
        for (c, col) in cols.iter().enumerate() {
            if let (Some(slot), Some(&val)) = (row.get_mut(c), col.get(r)) {
                *slot = val;
            }
        }
        if let Some(slot) = row.get_mut(4 + r) {
            *slot = 1.0;
        }
    }
    for piv in 0..4 {
        let mut best_r = piv;
        let mut best_v = 0.0_f64;
        for (r, row) in a.iter().enumerate().skip(piv) {
            let v = row.get(piv).copied().unwrap_or(0.0).abs();
            if v > best_v {
                best_v = v;
                best_r = r;
            }
        }
        if !(best_v > 0.0 && best_v.is_finite()) {
            return None;
        }
        a.swap(piv, best_r);
        let pivot_val = a.get(piv).and_then(|row| row.get(piv)).copied()?;
        let inv_p = 1.0 / pivot_val;
        if !inv_p.is_finite() {
            return None;
        }
        if let Some(piv_row) = a.get_mut(piv) {
            for val in piv_row.iter_mut() {
                *val *= inv_p;
            }
        }
        let piv_copy = a.get(piv).copied()?;
        for (r, row) in a.iter_mut().enumerate() {
            if r == piv {
                continue;
            }
            let fac = row.get(piv).copied().unwrap_or(0.0);
            if fac == 0.0 {
                continue;
            }
            for (slot, &pv) in row.iter_mut().zip(&piv_copy) {
                *slot -= fac * pv;
            }
        }
    }
    let mut out = [[0.0_f64; 4]; 4];
    for (out_row, a_row) in out.iter_mut().zip(&a) {
        for (slot, &val) in out_row.iter_mut().zip(a_row.iter().skip(4)) {
            if !val.is_finite() {
                return None;
            }
            *slot = val;
        }
    }
    Some(out)
}

fn two_sum_inv(a: f64, b: f64) -> (f64, f64) {
    let s = a + b;
    let z = s - a;
    (s, (a - (s - z)) + (b - z))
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

/// Bit-exact directed affine image of local Bézier interval `[b_lo, b_hi] ⊆ [0, 1]`
/// under `u(b) = (1 - b) * p0 + b * p1` (`p0 <= p1`).
fn piece_param_ivl((b_lo, b_hi): (f64, f64), p0: f64, p1: f64) -> Option<(f64, f64)> {
    if !(b_lo.is_finite()
        && b_hi.is_finite()
        && p0.is_finite()
        && p1.is_finite()
        && b_lo >= 0.0
        && b_hi <= 1.0
        && b_lo <= b_hi
        && p0 <= p1)
    {
        return None;
    }
    let at = |b: f64| {
        let one_m = (sub_dn(1.0, b), sub_up(1.0, b));
        add_ivl_inv(mul_ivl_inv(one_m, (p0, p0)), mul_ivl_inv((b, b), (p1, p1)))
    };
    let lo = at(b_lo).0;
    let hi = at(b_hi).1;
    (lo.is_finite() && hi.is_finite() && lo <= hi).then_some((lo, hi))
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

fn max_abs_ivl_inv(a: (f64, f64)) -> f64 {
    a.0.abs().max(a.1.abs())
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
    let mut mat = [[0.0_f64; 2]; 2];
    for (i, (c_row, m_row)) in c_inv.iter().zip(&mut mat).enumerate() {
        for (j, (j_col, slot)) in j_cols.iter().zip(m_row).enumerate() {
            let sum = add_ivl_inv(
                scale_ivl_inv(c_row[0], j_col[0]),
                scale_ivl_inv(c_row[1], j_col[1]),
            );
            let entry = if i == j {
                sub_ivl_inv((1.0, 1.0), sum)
            } else {
                (-sum.1, -sum.0)
            };
            let v = max_abs_ivl_inv(entry);
            if !v.is_finite() {
                return None;
            }
            *slot = v;
        }
    }
    Some(mat)
}

/// Outward upper bound on `||I - C · Q^T [ju_bnd, jv_bnd]||_∞`.
pub(crate) fn proj_krawczyk_alpha(
    q1: V3,
    q2: V3,
    c_inv: [[f64; 2]; 2],
    ju_bnd: Bounds3,
    jv_bnd: Bounds3,
) -> Option<f64> {
    let mat = proj_krawczyk_matrix(q1, q2, c_inv, ju_bnd, jv_bnd)?;
    let alpha = add_up(mat[0][0], mat[0][1]).max(add_up(mat[1][0], mat[1][1]));
    alpha.is_finite().then_some(alpha)
}

fn push_unique_plane(
    planes: &mut Vec<PlaneCarrier>,
    origin: V3,
    normal: V3,
    fallback_edges: Vec<EdgeCarrier>,
) {
    let len = norm(normal);
    if !(len > f64::MIN_POSITIVE) {
        return;
    }
    let n = scale(normal, 1.0 / len);
    // Exact bit-identity dedup only: never merge distinct nearby planes, and retain
    // all fallback finite edge segments belonging to the same exact carrier plane.
    if let Some(existing) = planes
        .iter_mut()
        .find(|pc| pc.origin == origin && pc.normal == n)
    {
        existing.fallback_edges.extend(fallback_edges);
    } else {
        planes.push(PlaneCarrier {
            origin,
            normal: n,
            fallback_edges,
        });
    }
}

/// Exact Veltkamp/Dekker two-product `a * b = hi + lo` (exact over `ℝ` when inputs
/// and product stay away from overflow/underflow).
pub(crate) fn two_prod_exact(a: f64, b: f64) -> Option<(f64, f64)> {
    const SPLIT: f64 = 134_217_729.0; // 2^27 + 1
    if !a.is_finite() || !b.is_finite() {
        return None;
    }
    if a == 0.0 || b == 0.0 {
        return Some((0.0, 0.0));
    }
    let prod = a * b;
    if !prod.is_finite() || a.abs() > 1e140 || b.abs() > 1e140 || prod.abs() < 1e-140 {
        return None;
    }
    let ca = SPLIT * a;
    let a_hi = ca - (ca - a);
    let a_lo = a - a_hi;
    let cb = SPLIT * b;
    let b_hi = cb - (cb - b);
    let b_lo = b - b_hi;
    let err = ((a_hi * b_hi - prod) + a_hi * b_lo + a_lo * b_hi) + a_lo * b_lo;
    err.is_finite().then_some((prod, err))
}

/// Exact real-number check `a * b == c * d` using error-free Veltkamp-Dekker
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

/// Checks if every homogeneous control point lies identically on a coordinate
/// plane `x = c`, `y = c`, or `z = c` with ZERO real-number residual (`X_k = c W_k`),
/// picking the most transversal exact plane accepted by `transversal_score`.
/// Rejects degenerate / micro-span edges (`tangential_span <= min_span`) so a
/// near-collapsed pole (e.g. `5e-32` trig rounding in `Sphere::make_nurb`) is
/// never promoted to an unrelated infinite plane slicing through the surface interior.
fn exact_coord_plane<F: Fn(V3) -> Option<f64>>(
    hs: &[H],
    axis_exact: [bool; 3],
    min_span: f64,
    transversal_score: F,
) -> Option<(V3, V3)> {
    let h0 = hs.first()?;
    if !h0[3].is_finite() || !(h0[3] > 0.0) {
        return None;
    }
    let candidates: [(usize, V3); 3] = [
        (0, [1.0, 0.0, 0.0]),
        (1, [0.0, 1.0, 0.0]),
        (2, [0.0, 0.0, 1.0]),
    ];
    let mut best: Option<(f64, V3, V3)> = None;
    for (axis, normal) in candidates {
        if !axis_exact.get(axis).copied().unwrap_or(false) {
            continue;
        }
        let h0_coord = match axis {
            0 => h0[0],
            1 => h0[1],
            _ => h0[2],
        };
        let c = h0_coord / h0[3];
        if !c.is_finite() {
            continue;
        }
        let all_exact = hs.iter().all(|h| {
            let coord = match axis {
                0 => h[0],
                1 => h[1],
                _ => h[2],
            };
            h[3].is_finite() && h[3] > 0.0 && exact_prod_eq(c, h[3], coord)
        });
        if !all_exact {
            continue;
        }
        // Never promote a degenerate 0D collapsed point into an infinite coordinate plane
        // that may slice through the interior of the surface (e.g. sphere pole `z = 0`).
        let (t1_ax, t2_ax) = match axis {
            0 => (1usize, 2usize),
            1 => (2, 0),
            _ => (0, 1),
        };
        let (mut lo1, mut hi1) = (f64::INFINITY, f64::NEG_INFINITY);
        let (mut lo2, mut hi2) = (f64::INFINITY, f64::NEG_INFINITY);
        for &h in hs {
            let v1 = match t1_ax {
                0 => h[0] / h[3],
                1 => h[1] / h[3],
                _ => h[2] / h[3],
            };
            let v2 = match t2_ax {
                0 => h[0] / h[3],
                1 => h[1] / h[3],
                _ => h[2] / h[3],
            };
            lo1 = lo1.min(v1);
            hi1 = hi1.max(v1);
            lo2 = lo2.min(v2);
            hi2 = hi2.max(v2);
        }
        if !((hi1 - lo1).max(hi2 - lo2) > min_span) {
            continue;
        }
        let Some(score) = transversal_score(normal) else {
            continue;
        };
        let origin = match axis {
            0 => [c, 0.0, 0.0],
            1 => [0.0, c, 0.0],
            _ => [0.0, 0.0, c],
        };
        if best.is_none_or(|(bs, _, _)| score < bs) {
            best = Some((score, origin, normal));
        }
    }
    best.map(|(_, o, n)| (o, n))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Doot Round 7d #1: translated bilinear patch `P(s, t) = (2^40 + 1.5s, 16t, 0)` on `[0, 1]^2`
    /// MUST certify `0.0 < min_stretch <= 1.5` (never overstating to `~1.819` from un-recentered
    /// coordinate restriction).
    #[test]
    fn doot_r7d_translated_bilinear_collar_stretch_does_not_overstate() {
        let base = 1099511627776.0_f64; // 2^40
        let piece = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            1.0,
            1,
            1,
            vec![
                [base, 0.0, 0.0, 1.0],
                [base, 16.0, 0.0, 1.0],
                [base + 1.5, 0.0, 0.0, 1.0],
                [base + 1.5, 16.0, 0.0, 1.0],
            ],
            [false, false],
        );
        let stretch = certified_edge_min_stretch(&[piece], 0, 0, [0.0, 1.0, 0.0, 1.0]);
        assert!(
            stretch > 1.499 && stretch <= 1.5,
            "translated bilinear collar min_stretch must satisfy 0 < stretch <= 1.5, got {stretch}"
        );
    }

    /// Doot Round 7e #1: `P(u, v) = (u^2, v, (u + δ)^2)` on `[0, 1]^2` with `δ = 2^-20`,
    /// queried at exact interior point `p = P(δ, 1/2)` with wrong-branch seed `(-δ, 1/2)`:
    /// the projected residual `Q^T(P - p)` is identically zero and contracts locally, yet
    /// `n · (P - p) = -4 δ^2 != 0` and `(δ, 1/2) ∈ [0, 1]^2` is the true preimage.
    /// `Side::margin_err` MUST refuse the wrong branch (`None`) and certify the true branch!
    #[test]
    fn doot_r7e_projected_wrong_branch_refused() {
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
        let side = Side::with_pieces(&patch, 0, pieces).unwrap();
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

    /// Proactive Round 7f test: cubic cusp `B(u, v) = (u^2, v, u^3)` restricted to `[0, 1]^2`
    /// queried at an off-patch point `p = (+δ^2, 1/2, -δ^3)` (`B(-δ, 1/2)` outside `[0, 1]^2`)
    /// with interior seed `(+δ, 1/2)`: normal distance is `2 δ^3 = 2e-12`, so
    /// `conditional_margin_err` (and `conditional_margin_err_with_tol` at `256 * eps * size`)
    /// MUST refuse (`None`), never accepting an off-patch point as inside.
    #[test]
    fn doot_r7f_off_patch_cubic_cusp_refused_by_margin_err() {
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
        let side = Side::with_pieces(&patch, 0, pieces).unwrap();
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

    /// Doot Round 7f #1: unit-weight degree-(2, 1) patch `P(s, t) = (s, t, 8192 (s - 1/2)^2)`
    /// (Bernstein z controls `[2048, -2048, 2048]` in `s`), queried at `p = (1/2, 1/2, -2e)`
    /// with `e = 2^-13`, `p_err = e`, seed `(1/2, 1/2)`. The MVT normal interval spans zero,
    /// yet the entire query box lies below `z = 0` while `P >= 0`. The tightened
    /// necessary filter in `conditional_margin_err_with_tol` MUST reject it, and
    /// `point_strictly_outside` proves it apart.
    #[test]
    fn doot_r7f_parabolic_normal_mvt_does_not_certify_off_surface_hit() {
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
        let side = Side::with_pieces(&patch, 0, pieces).unwrap();
        let e = det::powi(2.0, -13);
        let p = [0.5, 0.5, -2.0 * e];
        assert!(
            side.conditional_margin_err_with_tol(p, (0.5, 0.5), e)
                .is_none(),
            "off-surface parabolic query p=(1/2, 1/2, -2e), p_err=e MUST be rejected"
        );
        // Plane `z = -2e` never intersects `P(s, t) >= 0`: both 3D Krawczyk and IVT
        // crossing proofs MUST refuse to certify an `Inside` hit.
        let plane_a = Piece::new(
            1,
            0.0,
            1.0,
            0.0,
            1.0,
            1,
            1,
            vec![
                [0.0, 0.0, -2.0 * e, 1.0],
                [0.0, 1.0, -2.0 * e, 1.0],
                [1.0, 0.0, -2.0 * e, 1.0],
                [1.0, 1.0, -2.0 * e, 1.0],
            ],
            [false, false],
        );
        assert!(
            side.certify_iso_hit_3d(
                &plane_a,
                0,
                0.5,
                0.5,
                (0.5, 0.5),
                (0.0, 1.0),
                None,
                [false; 4],
            )
            .is_none(),
            "3D iso-hit proof MUST fail on disjoint plane z = -2e vs P >= 0"
        );
        assert!(
            !side.certify_iso_crossing_ivt(
                &plane_a,
                0,
                0.5,
                0.5,
                (0.5, 0.5),
                (0.0, 1.0),
                None,
                [false; 4],
            ),
            "IVT crossing proof MUST fail on disjoint plane z = -2e vs P >= 0"
        );
        assert!(
            side.point_strictly_outside(p, 0.25 * e, None),
            "query box below z=0 must be certifiably outside P >= 0"
        );
    }

    /// Doot Round 7f #3: genuine bit-exact directed rounding never collapses an
    /// underflowing nonzero product (`2^-600 * 2^-600`) to `[0, 0]`.
    #[test]
    fn doot_r7f_directed_rounding_underflow_never_collapses_to_zero() {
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

    /// Doot Round 7e #1 (edge collar): a self-folding patch whose interior `u = 1` returns
    /// to coincide with edge `u = 0` (`x(u) = 4 u (1 - u)`, `z(u) = 0`) MUST refuse edge
    /// collar `min_stretch` (`0.0`) because a second sheet touches the `u = 0` edge.
    #[test]
    fn doot_r7e_folded_second_sheet_refuses_edge_min_stretch() {
        // Quadratic Bernstein form of x(u) = 4u(1-u) is [0, 2, 0]; u = 0 and u = 1 coincide.
        let piece = Piece::new(
            0,
            0.0,
            1.0,
            0.0,
            1.0,
            2,
            1,
            vec![
                [0.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
                [2.0, 0.0, 0.0, 1.0],
                [2.0, 1.0, 0.0, 1.0],
                [0.0, 0.0, 0.0, 1.0],
                [0.0, 1.0, 0.0, 1.0],
            ],
            [false, false],
        );
        let stretch = certified_edge_min_stretch(&[piece], 0, 0, [0.0, 1.0, 0.0, 1.0]);
        assert_eq!(
            stretch, 0.0,
            "patch whose second sheet returns to edge u=0 must refuse collar min_stretch"
        );
    }

    /// Doot Round 7d #4: quartic fold `P(u, v) = ((u + δ)^4 / (32 δ^3), v, 0)` at `u = δ`
    /// has unit `∂x/∂u`, residual `< 0.5 δ` to `p = (0, 0, 0)`, yet true inverse at `u = -δ/2`
    /// (`1.5 δ` away, outside `[0, 1]^2`). `Side::margin_err` MUST NOT certify an error `< 1.5 δ`
    /// (it must return `None` when Krawczyk fails to contract across the fold at `u = -δ`).
    #[test]
    fn doot_r7d_quartic_fold_margin_err_refuses_unverified_iterate() {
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
        let side = Side::with_pieces(&patch, 0, pieces).unwrap();
        let p_target = [0.0, 0.5, 0.0];
        let err = side.conditional_margin_err(p_target, (delta, 0.5));
        assert!(
            err.is_none_or(|e| e >= 1.5 * delta),
            "conditional_margin_err understated error across quartic fold (true distance 1.5δ = {:e}): {err:?}",
            1.5 * delta
        );
    }
}
