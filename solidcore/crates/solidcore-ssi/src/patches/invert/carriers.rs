//! Boundary carriers with geometric and source-net provenance.

use super::{dot, exact_prod_eq, norm, scale, Piece, Side, Surf, H, V3};

/// A finite rational Bézier boundary curve and its extraction enclosures.
#[derive(Clone, Debug)]
pub struct EdgeCarrier {
    /// Homogeneous Bézier control points.
    pub curve: Vec<H>,
    /// Certified componentwise homogeneous preprocessing error bound on `curve`.
    pub hom_err: [f64; 4],
    /// Optional per-control-point homogeneous error bounds along `curve`.
    pub c_err: Option<Vec<[f64; 4]>>,
}

/// An exact coordinate (or collapsed-pole axial) carrier plane paired with the
/// exact original rational Bézier edge segments that lie in it, retained as a
/// fallback whenever a sweep lies in (or cannot be resolved against) the plane.
#[derive(Clone, Debug)]
pub struct PlaneCarrier {
    /// A point on the plane.
    pub origin: V3,
    /// Nonzero plane normal.
    pub normal: V3,
    /// Finite edges covered by this plane.
    pub fallback_edges: Vec<EdgeCarrier>,
}

/// Exact 3D boundary carriers of a patch (or single Bézier piece) used to
/// locate every parameter where an intersection curve meets its boundary:
/// verified transversal cutting planes (with their finite fallback edges) and
/// any residual curved or non-planar rational Bézier boundary segments.
#[derive(Clone, Debug, Default)]
pub struct BoundaryCarriers {
    /// Exact planar carriers.
    pub planes: Vec<PlaneCarrier>,
    /// Edges without a proved carrier plane.
    pub edges: Vec<EdgeCarrier>,
}

impl Side {
    /// Exact boundary carriers for every non-seam boundary side of this patch:
    /// exact coordinate planes `(origin, axis_normal)` proved with zero real-number
    /// residual on every homogeneous control point, and exact original rational
    /// Bézier edge segments for every other boundary side.
    pub fn boundary_carriers(&self) -> BoundaryCarriers {
        let d = self.domain;
        let mut out = BoundaryCarriers::default();
        for e in 0..4 {
            // Closed periodic seams are chart joins, never exit boundaries.
            if self.can_wrap_axis(usize::from(e >= 2)).is_some() {
                continue;
            }
            let seg_pieces: Vec<(usize, &Piece)> = self
                .pieces
                .iter()
                .enumerate()
                .filter(|(_, p)| match e {
                    0 => p.u0 == d[0],
                    1 => p.u1 == d[1],
                    2 => p.v0 == d[2],
                    _ => p.v1 == d[3],
                })
                .collect();
            let segs: Vec<EdgeCarrier> = seg_pieces
                .iter()
                .map(|&(_, p)| EdgeCarrier {
                    curve: p.edge(e),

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
                // A collapsed exact rational point need not be representable
                // exactly in Cartesian binary64. Rounding it to a plane origin
                // would not certify incidence. Keep its finite edge unless all
                // authoritative points are proved to equal the chosen origin.
                let origin_exact = segs.iter().all(|seg| seg.hom_err == [0.0; 4])
                    && all_h.iter().all(|h| {
                        h[3].is_finite()
                            && h[3] > 0.0
                            && p0
                                .iter()
                                .zip(h)
                                .all(|(&coord, &x)| exact_prod_eq(coord, h[3], x))
                    });
                if let Some(f) = self
                    .analytic
                    .as_ref()
                    .and_then(Surf::frame)
                    .filter(|_| origin_exact)
                {
                    push_unique_plane(&mut out, p0, [f.z.x, f.z.y, f.z.z], segs);
                } else {
                    out.edges.extend(segs);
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
                push_unique_plane(&mut out, o, n, segs);
                continue;
            }
            out.edges.extend(segs);
        }
        out
    }
}

fn push_unique_plane(
    carriers: &mut BoundaryCarriers,
    origin: V3,
    normal: V3,
    fallback_edges: Vec<EdgeCarrier>,
) {
    let len = norm(normal);
    if !(len > f64::MIN_POSITIVE && len.is_finite()) {
        carriers.edges.extend(fallback_edges);
        return;
    }
    let n = scale(normal, 1.0 / len);
    if n.iter().any(|v| !v.is_finite()) || n.iter().all(|&v| v == 0.0) {
        carriers.edges.extend(fallback_edges);
        return;
    }
    let planes = &mut carriers.planes;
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
