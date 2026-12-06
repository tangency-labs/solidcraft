//! A patch ready to have points of its surface inverted onto it: the
//! parameters of a point, found by Newton on the right Bézier piece, free to
//! run past the patch's boundary where the exact surface goes on. The piece
//! comes from a hint (the previous point along a curve) or, failing that, from
//! `ImplicitCAM`'s certified closest point.

use crate::patches::geom3::V3 as Exact3;
use crate::patches::surface3::{NurbsSurf, Surf};

use crate::patches::patch::Patch;
use crate::patches::piece::{cross, dot, norm, scale, sub, unit, Piece, H, V3};
use crate::patches::small::{solve_regularized, System};
use crate::patches::Error;

/// A knot rectangle: [u0, u1] x [v0, v1].
type Rect = (f64, f64, f64, f64);

/// Exact 3D boundary carriers of a patch (or single Bézier piece) used to
/// locate every parameter where an intersection curve meets its boundary:
/// verified transversal cutting planes `(origin, unit_normal)` and any
/// residual curved or non-planar rational Bézier boundary segments.
#[derive(Clone, Debug, Default)]
pub(crate) struct BoundaryCarriers {
    pub planes: Vec<(V3, V3)>,
    pub edges: Vec<Vec<H>>,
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
    /// The patch's size, for the inversion's own check.
    pub size: f64,
}

impl Side {
    /// The patch, with its Bézier pieces (made once by the caller, who has them).
    pub fn with_pieces(patch: &Patch, index: usize, pieces: Vec<Piece>) -> Result<Self, Error> {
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
        let collapsed = detect_collapsed_edges(&pieces, domain, size);
        Ok(Side {
            index,
            pieces,
            nurbs: patch.nurbs()?,
            analytic: patch.analytic.clone(),
            domain,
            closed: patch.closed(),
            collapsed,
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

    /// The piece holding (u, v) clamped to the domain, else the first piece
    /// (there is always one).
    fn piece_at(&self, u: f64, v: f64) -> Option<&Piece> {
        let d = self.domain;
        let (u, v) = (u.clamp(d[0], d[1]), v.clamp(d[2], d[3]));
        self.pieces
            .iter()
            .find(|p| p.u0 <= u && u <= p.u1 && p.v0 <= v && v <= p.v1)
            .or_else(|| self.pieces.first())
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
        // accept a boundary-clamped closest point on a non-collapsed edge (which
        // would turn an outside point (-delta, v) into u = 0 inside). Only accept
        // `hit` directly when strictly interior or on a collapsed pole/apex edge
        // where Newton's Jacobian degenerates.
        match self.newton_from(p, hit.u, hit.v) {
            Some((uv, true)) => Some(uv),
            _ if self.margin((hit.u, hit.v), 0.0) > 1e-9
                && norm(sub(self.at(hit.u, hit.v).0, p)) <= 1e-10 * self.size =>
            {
                Some((hit.u, hit.v))
            }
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

    /// Parameters a little outside the domain clamped into it, when the
    /// clamped ones name the same point p (to the inversion's own 1e-9 of the
    /// patch): on a collapsed edge any u names the pole.
    pub fn clamped(&self, p: V3, (u, v): (f64, f64)) -> Option<(f64, f64)> {
        let d = self.domain;
        let uv = (u.clamp(d[0], d[1]), v.clamp(d[2], d[3]));
        (norm(sub(self.at(uv.0, uv.1).0, p)) <= 1e-9 * self.size).then_some(uv)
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

    /// Whether `(u, v)` lies on one of the patch's collapsed pole/apex edges.
    fn on_collapsed_edge(&self, (u, v): (f64, f64)) -> bool {
        let d = self.domain;
        let (su, sv) = ((d[1] - d[0]).abs().max(1.0), (d[3] - d[2]).abs().max(1.0));
        (self.collapsed[0] && (u - d[0]).abs() <= 1e-12 * su)
            || (self.collapsed[1] && (u - d[1]).abs() <= 1e-12 * su)
            || (self.collapsed[2] && (v - d[2]).abs() <= 1e-12 * sv)
            || (self.collapsed[3] && (v - d[3]).abs() <= 1e-12 * sv)
    }

    /// Exact boundary carriers for every non-seam boundary side of this patch:
    /// verified transversal planes `(origin, unit_normal)` whose homogeneous
    /// residual vanishes to rounding on every boundary control point, and any
    /// residual curved or non-planar rational Bézier edge segments.
    pub fn boundary_carriers(&self) -> BoundaryCarriers {
        let fit_tol = 64.0 * f64::EPSILON * self.size;
        let d = self.domain;
        let eps_u = 1e-12 * (d[1] - d[0]).abs().max(1.0);
        let eps_v = 1e-12 * (d[3] - d[2]).abs().max(1.0);
        let planar_patch = match &self.analytic {
            Some(Surf::Plane { f }) => Some([f.z.x, f.z.y, f.z.z]),
            None => {
                let all_h: Vec<H> = self
                    .pieces
                    .iter()
                    .flat_map(|p| p.c.iter().copied())
                    .collect();
                let all_poles: Vec<V3> = self
                    .pieces
                    .iter()
                    .flat_map(|p| p.points().iter().copied())
                    .collect();
                fit_plane(&all_poles, fit_tol)
                    .filter(|&(o, n)| all_h_in_plane(&all_h, o, n))
                    .map(|(_, n)| n)
            }
            Some(_) => None,
        };
        let mut out = BoundaryCarriers::default();
        for e in 0..4 {
            // Closed periodic seams are chart joins, never exit boundaries.
            if (e < 2 && self.closed[0]) || (e >= 2 && self.closed[1]) {
                continue;
            }
            let segs: Vec<Vec<H>> = self
                .pieces
                .iter()
                .filter(|p| match e {
                    0 => (p.u0 - d[0]).abs() <= eps_u,
                    1 => (p.u1 - d[1]).abs() <= eps_u,
                    2 => (p.v0 - d[2]).abs() <= eps_v,
                    _ => (p.v1 - d[3]).abs() <= eps_v,
                })
                .map(|p| p.edge(e))
                .collect();
            let all_h: Vec<H> = segs.iter().flat_map(|seg| seg.iter().copied()).collect();
            let pts: Vec<V3> = all_h
                .iter()
                .map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]])
                .collect();
            let Some(&p0) = pts.first() else {
                continue;
            };
            if self.collapsed.get(e).copied().unwrap_or(false) {
                // Collapsed pole or cone apex: add an axial separator plane so
                // curves crossing the apex (e.g. cone nappes) get an exact event.
                if let Some(f) = self.analytic.as_ref().and_then(Surf::frame) {
                    push_unique_plane(&mut out.planes, p0, [f.z.x, f.z.y, f.z.z], self.size);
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
                        if norm(axis) > fit_tol {
                            push_unique_plane(&mut out.planes, p0, axis, self.size);
                        }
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
            let transversal = |n: V3| {
                [0.15, 0.5, 0.85].iter().all(|&t| {
                    let (u, v) = side_uv(t);
                    let ns = self.at(u, v).1;
                    let len = norm(ns);
                    len > f64::MIN_POSITIVE && dot(n, ns).abs() < 0.99 * len
                })
            };
            if let Some(n_patch) = planar_patch {
                if let Some((o, dir)) = fit_line(&pts, fit_tol) {
                    let n_edge = cross(n_patch, dir);
                    let len = norm(n_edge);
                    if len > f64::MIN_POSITIVE {
                        let n_unit = scale(n_edge, 1.0 / len);
                        if all_h_in_plane(&all_h, o, n_unit) {
                            push_unique_plane(&mut out.planes, o, n_unit, self.size);
                            continue;
                        }
                    }
                }
                out.edges.extend(segs);
                continue;
            }
            if let Some(f) = self.analytic.as_ref().and_then(Surf::frame) {
                let axis = [f.z.x, f.z.y, f.z.z];
                let orig = [f.o.x, f.o.y, f.o.z];
                if all_h_in_plane(&all_h, p0, axis) && transversal(axis) {
                    push_unique_plane(&mut out.planes, p0, axis, self.size);
                    continue;
                }
                let p_far = pts
                    .iter()
                    .copied()
                    .max_by(|&a, &b| {
                        norm(cross(sub(a, orig), axis)).total_cmp(&norm(cross(sub(b, orig), axis)))
                    })
                    .unwrap_or(p0);
                let n_raw = cross(axis, sub(p_far, orig));
                let len = norm(n_raw);
                if len > fit_tol {
                    let n_mer = scale(n_raw, 1.0 / len);
                    if all_h_in_plane(&all_h, orig, n_mer) && transversal(n_mer) {
                        push_unique_plane(&mut out.planes, orig, n_mer, self.size);
                        continue;
                    }
                }
                out.edges.extend(segs);
                continue;
            }
            if let Some((o, n)) = fit_plane(&pts, fit_tol) {
                if all_h_in_plane(&all_h, o, n) && transversal(n) {
                    push_unique_plane(&mut out.planes, o, n, self.size);
                    continue;
                }
            }
            out.edges.extend(segs);
        }
        out
    }
}

fn detect_collapsed_edges(pieces: &[Piece], d: [f64; 4], size: f64) -> [bool; 4] {
    let eps_u = 1e-12 * (d[1] - d[0]).abs().max(1.0);
    let eps_v = 1e-12 * (d[3] - d[2]).abs().max(1.0);
    let mut out = [false; 4];
    for (e, slot) in out.iter_mut().enumerate() {
        let pts: Vec<V3> = pieces
            .iter()
            .filter(|p| match e {
                0 => (p.u0 - d[0]).abs() <= eps_u,
                1 => (p.u1 - d[1]).abs() <= eps_u,
                2 => (p.v0 - d[2]).abs() <= eps_v,
                _ => (p.v1 - d[3]).abs() <= eps_v,
            })
            .flat_map(|p| p.edge(e))
            .map(|h| [h[0] / h[3], h[1] / h[3], h[2] / h[3]])
            .collect();
        if let Some(&p0) = pts.first() {
            let max_r = pts
                .iter()
                .map(|&p| norm(sub(p, p0)))
                .fold(0.0_f64, f64::max);
            *slot = max_r <= 64.0 * f64::EPSILON * size;
        }
    }
    out
}

fn push_unique_plane(planes: &mut Vec<(V3, V3)>, origin: V3, normal: V3, size: f64) {
    let len = norm(normal);
    if !(len > f64::MIN_POSITIVE) {
        return;
    }
    let n = scale(normal, 1.0 / len);
    let tol = 64.0 * f64::EPSILON * size;
    let dup = planes.iter().any(|&(eo, en)| {
        dot(en, n).abs() >= 1.0 - 64.0 * f64::EPSILON && dot(en, sub(origin, eo)).abs() <= tol
    });
    if !dup {
        planes.push((origin, n));
    }
}

/// Exact homogeneous plane identity test: `|n · (X_k - o W_k)| <= 64 * eps * coord_scale`
/// for every homogeneous control point. Rejects slightly curved edges so only
/// true algebraic planes become planar carriers.
fn all_h_in_plane(hs: &[H], origin: V3, normal: V3) -> bool {
    let o_mag = origin[0].abs() + origin[1].abs() + origin[2].abs();
    hs.iter().all(|h| {
        let dx = h[0] - origin[0] * h[3];
        let dy = h[1] - origin[1] * h[3];
        let dz = h[2] - origin[2] * h[3];
        let residual = (normal[0] * dx + normal[1] * dy + normal[2] * dz).abs();
        let coord_scale = h[0].abs() + h[1].abs() + h[2].abs() + o_mag * h[3].abs();
        residual <= 64.0 * f64::EPSILON * coord_scale.max(f64::MIN_POSITIVE)
    })
}

fn all_in_plane(pts: &[V3], origin: V3, normal: V3, tol: f64) -> bool {
    pts.iter()
        .all(|&p| dot(normal, sub(p, origin)).abs() <= tol)
}

fn fit_line(pts: &[V3], tol: f64) -> Option<(V3, V3)> {
    let &p0 = pts.first()?;
    let p1 = pts
        .iter()
        .copied()
        .max_by(|&a, &b| norm(sub(a, p0)).total_cmp(&norm(sub(b, p0))))?;
    let len = norm(sub(p1, p0));
    if !(len > tol) {
        return None;
    }
    let dir = scale(sub(p1, p0), 1.0 / len);
    pts.iter()
        .all(|&p| norm(cross(sub(p, p0), dir)) <= tol)
        .then_some((p0, dir))
}

fn fit_plane(pts: &[V3], tol: f64) -> Option<(V3, V3)> {
    let &p0 = pts.first()?;
    let p1 = pts
        .iter()
        .copied()
        .max_by(|&a, &b| norm(sub(a, p0)).total_cmp(&norm(sub(b, p0))))?;
    let len = norm(sub(p1, p0));
    if !(len > tol) {
        return None;
    }
    let u = scale(sub(p1, p0), 1.0 / len);
    let p2 = pts
        .iter()
        .copied()
        .max_by(|&a, &b| norm(cross(sub(a, p0), u)).total_cmp(&norm(cross(sub(b, p0), u))))?;
    let n_raw = cross(sub(p2, p0), u);
    if !(norm(n_raw) > tol) {
        return None;
    }
    let n = unit(n_raw);
    all_in_plane(pts, p0, n, tol).then_some((p0, n))
}
