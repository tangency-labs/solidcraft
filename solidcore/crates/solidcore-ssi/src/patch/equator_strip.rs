//! Source-bound equatorial strip for the finite native chart, not the ideal sphere.
//! The guarded terminal fitter consumes only fully certified single-chart cuts.

#[cfg(test)]
use super::patch_with_exact;
use super::{ExactPatchSource, Patch};
use crate::patches::piece::{add_dn, add_up, sub_dn, sub_up, Piece};
use crate::patches::surface3::Surf;
#[cfg(test)]
use solidcore::geom::extent2d::Extent2d;
use solidcore::geom::vector3d::Vec3;
#[cfg(test)]
use solidcore::surface::sphere::{Sphere, SphereOptions};
use solidcore::{surface::surface::Surface, Kernel};

type Ivl = (f64, f64);

/// The two source-bound bands meet at the native latitude knot. Each is
/// parameterized locally by [0,1]^2. Keep actual world UV ranges in Piece for
/// subsequent homogeneous plane-rectangle event isolation.
struct StripColumn {
    lower: Piece,
    upper: Piece,
}

fn controls(piece: &Piece) -> Option<Vec<Ivl>> {
    if piece
        .c_err
        .as_ref()
        .is_some_and(|e| e.len() != piece.c.len())
    {
        return None;
    }
    piece
        .c
        .iter()
        .enumerate()
        .map(|(i, h)| {
            let e = match &piece.c_err {
                Some(e) => *e.get(i)?,
                None => piece.hom_err,
            };
            if !(h[2].is_finite()
                && h[3].is_finite()
                && e[2].is_finite()
                && e[2] >= 0.0
                && e[3].is_finite()
                && e[3] >= 0.0
                && sub_dn(h[3], e[3]) > 0.0)
            {
                return None;
            }
            let a = if e[2] == 0.0 {
                (h[2], h[2])
            } else {
                (sub_dn(h[2], e[2]), add_up(h[2], e[2]))
            };
            (a.0.is_finite() && a.1.is_finite()).then_some(a)
        })
        .collect()
}

fn increases(piece: &Piece) -> Option<bool> {
    let controls = controls(piece)?;
    let width = piece.dv.checked_add(1)?;
    if width < 2 || controls.len() != (piece.du + 1).checked_mul(width)? {
        return None;
    }
    // d/dt numerator Bernstein controls are dv*(b[k+1]-b[k]).
    // The degree is positive, so only the directed difference sign is needed.
    Some(controls.chunks_exact(width).all(|column| {
        column.windows(2).all(|p| match p {
            [a, b] => sub_dn(b.0, a.1) > 0.0,
            _ => false,
        })
    }))
}

fn native_strip_source(patch: &Patch, source: &ExactPatchSource) -> Option<()> {
    if !matches!(patch.analytic, Some(Surf::Sphere { .. }))
        || source.clip_domain.is_some()
        || patch.domain()? != [0.0, 1.0, 0.0, 1.0]
        || (source.u_degree, source.v_degree) != (2, 2)
        // Canonical sweep has four C0-connected Bézier quarters. This guards
        // interior chart continuity but does not claim periodic endpoint identity.
        || source.u_knots != [0.0, 0.0, 0.0, 0.25, 0.25, 0.5, 0.5, 0.75, 0.75, 1.0, 1.0, 1.0]
        // Single interior v knot with C0 continuity (no independent side).
        || source.v_knots != [0.0, 0.0, 0.0, 0.5, 0.5, 1.0, 1.0, 1.0]
        || !source
            .hom_poles
            .iter()
            .all(|h| h.iter().all(|x| x.is_finite()) && h[3] > 0.0)
    {
        return None;
    }
    Some(())
}

fn columns_from_net(
    patch: &Patch,
    raw: &[[f64; 4]],
    exact: &[[(f64, f64); 4]],
) -> Option<Vec<StripColumn>> {
    let mut pieces = patch.bezier_pieces_from_hom(0, raw, exact).ok()?;
    pieces.sort_by(|a, b| a.u0.total_cmp(&b.u0).then_with(|| a.v0.total_cmp(&b.v0)));
    let mut columns = Vec::new();
    let mut u_end = 0.0;
    for group in pieces.chunks(2) {
        let [south, north] = group else {
            return None;
        };
        if south.u0 != u_end
            || south.u0 != north.u0
            || south.u1 != north.u1
            || !(south.u1 > south.u0)
            || [south.v0, south.v1, north.v0, north.v1] != [0.0, 0.5, 0.5, 1.0]
        {
            return None;
        }
        u_end = south.u1;
        // Since both parent latitude spans are length 1/2, these local dyadic
        // cuts are exact in native v. No rounded gap at the strip boundary.
        let outside_s = south.restrict(0.0, 1.0, 0.0, 0.875);
        let outside_n = north.restrict(0.0, 1.0, 0.125, 1.0);
        if !controls(&outside_s)?.iter().all(|p| p.1 < 0.0)
            || !controls(&outside_n)?.iter().all(|p| p.0 > 0.0)
        {
            return None;
        }
        let lower = south.restrict(0.0, 1.0, 0.875, 1.0);
        let upper = north.restrict(0.0, 1.0, 0.0, 0.125);
        if !increases(&lower)? || !increases(&upper)? {
            return None;
        }
        // The continuous signed numerator has one root per u in this strip,
        // independently of whether the shared v=0.5 control row is zero.
        columns.push(StripColumn { lower, upper });
    }
    (u_end == 1.0).then_some(columns)
}

#[cfg(test)]
fn native_sphere(k: &Kernel, center: Vec3) -> Surface {
    let mut sphere = Sphere::new(
        k,
        center,
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0),
        1.0,
        SphereOptions::default(),
    )
    .unwrap();
    sphere.make_nurb(k).unwrap();
    Surface::from(sphere)
}

/// Prove the first and last sweep edge *curves* equal by a common positive
/// projective scale, not by independent per-pole weights. Independent scales
/// would preserve their control positions but can change parameterization.
fn exact_sweep_seam(source: &ExactPatchSource) -> Option<()> {
    use solidcore::geom::expansion::two_product;
    let (m, n) = (source.u_count, source.v_count);
    if m < 2 || n < 2 || source.hom_poles.len() != m.checked_mul(n)? {
        return None;
    }
    let first = source.hom_poles.get(..n)?;
    let last = source.hom_poles.get((m - 1).checked_mul(n)?..)?;
    let (aw, bw) = (first.first()?[3], last.first()?[3]);
    if !(aw > 0.0 && bw > 0.0) {
        return None;
    }
    for (a, b) in first.iter().zip(last) {
        for (&x, &y) in a.iter().zip(b) {
            if !x.is_finite() || !y.is_finite() {
                return None;
            }
            if x == y && aw == bw {
                continue;
            }
            // Option-returning error-free products refuse unreliable ranges.
            if two_product(x, bw)? != two_product(y, aw)? {
                return None;
            }
        }
    }
    Some(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenBox {
    Empty,
    Inside,
    Outside,
}

fn coordinate_controls(piece: &Piece, axis: usize) -> Option<Vec<Ivl>> {
    if piece
        .c_err
        .as_ref()
        .is_some_and(|e| e.len() != piece.c.len())
    {
        return None;
    }
    piece
        .c
        .iter()
        .enumerate()
        .map(|(i, pole)| {
            let v = *pole.get(axis)?;
            let err = match &piece.c_err {
                Some(e) => *e.get(i)?.get(axis)?,
                None => *piece.hom_err.get(axis)?,
            };
            if !(v.is_finite() && err.is_finite() && err >= 0.0) {
                return None;
            }
            let bound = if err == 0.0 {
                (v, v)
            } else {
                (sub_dn(v, err), add_up(v, err))
            };
            (bound.0.is_finite() && bound.1.is_finite()).then_some(bound)
        })
        .collect()
}

fn merged(a: OpenBox, b: OpenBox) -> Option<OpenBox> {
    match (a, b) {
        (OpenBox::Empty, x) | (x, OpenBox::Empty) => Some(x),
        (a, b) if a == b => Some(a),
        _ => None,
    }
}

fn interval_mul(a: Ivl, b: Ivl) -> Ivl {
    use crate::patches::piece::{mul_dn, mul_up};
    let pairs = [(a.0, b.0), (a.0, b.1), (a.1, b.0), (a.1, b.1)];
    (
        pairs
            .iter()
            .fold(f64::INFINITY, |v, &(x, y)| v.min(mul_dn(x, y))),
        pairs
            .iter()
            .fold(f64::NEG_INFINITY, |v, &(x, y)| v.max(mul_up(x, y))),
    )
}

fn interval_sub(a: Ivl, b: Ivl) -> Ivl {
    (sub_dn(a.0, b.1), sub_up(a.1, b.0))
}

/// Derivative interval from the homogeneous Bernstein numerator coefficients.
fn deriv_hull(p: &Piece, c: &[Ivl], v: bool) -> Option<Ivl> {
    let deg = if v { p.dv } else { p.du };
    if deg == 0 || c.len() != (p.du + 1).checked_mul(p.dv + 1)? {
        return None;
    }
    let mut bound = (f64::INFINITY, f64::NEG_INFINITY);
    for i in 0..=p.du {
        for j in 0..=p.dv {
            if (v && j == p.dv) || (!v && i == p.du) {
                continue;
            }
            let index = i * (p.dv + 1) + j;
            let next = if v { index + 1 } else { index + p.dv + 1 };
            let d = interval_mul(
                interval_sub(*c.get(next)?, *c.get(index)?),
                (deg as f64, deg as f64),
            );
            bound.0 = bound.0.min(d.0);
            bound.1 = bound.1.max(d.1);
        }
    }
    (bound.0.is_finite() && bound.1.is_finite() && bound.0 <= bound.1).then_some(bound)
}

/// Sign of derivative along Z=0 for X−cut W. Zero is an empty Z box only.
fn transverse(column: &StripColumn, u: [f64; 2]) -> Option<i8> {
    fn combine(a: i8, b: i8) -> Option<i8> {
        if a == 0 || a == b {
            Some(b)
        } else if b == 0 {
            Some(a)
        } else {
            None
        }
    }
    fn visit(p: &Piece, u: [f64; 2], v: [f64; 2], budget: &mut usize) -> Option<i8> {
        *budget = budget.checked_sub(1)?;
        let b = p.restrict(u[0], u[1], v[0], v[1]);
        let g = controls(&b)?;
        if g.iter().all(|p| p.0 > 0.0) || g.iter().all(|p| p.1 < 0.0) {
            return Some(0);
        }
        let q = coordinate_controls(&b, 0)?;
        let gv = deriv_hull(&b, &g, true)?;
        let det = interval_sub(
            interval_mul(deriv_hull(&b, &q, false)?, gv),
            interval_mul(deriv_hull(&b, &q, true)?, deriv_hull(&b, &g, false)?),
        );
        if gv.0 > 0.0 && det.0.is_finite() && det.1.is_finite() {
            if det.0 > 0.0 {
                return Some(1);
            }
            if det.1 < 0.0 {
                return Some(-1);
            }
        }
        let m = 0.5 * (v[0] + v[1]);
        if !(v[0] < m && m < v[1]) {
            return None;
        }
        combine(
            visit(p, u, [v[0], m], budget)?,
            visit(p, u, [m, v[1]], budget)?,
        )
    }
    let mut budget = 96;
    combine(
        visit(&column.lower, u, [0.0, 1.0], &mut budget)?,
        visit(&column.upper, u, [0.0, 1.0], &mut budget)?,
    )
    .filter(|&x| x != 0)
}

pub(crate) fn terminal_pair(
    k: &Kernel,
    surfaces: [&Surface; 2],
    patches: [&Patch; 2],
    exact: [Option<&ExactPatchSource>; 2],
    requested_tol: Option<f64>,
    requested_turn: Option<f64>,
) -> Option<solidcore::surface::surface::p2::SurfaceIntersection> {
    affine_source_forms::terminal_pair(k, surfaces, patches, exact, requested_tol, requested_turn)
}

// Exact affine plane forms.
mod affine_source_forms {
    use super::{
        add_dn, add_up, columns_from_net, controls, coordinate_controls, deriv_hull,
        exact_sweep_seam, merged, native_strip_source, sub_dn, sub_up, transverse,
        ExactPatchSource, Ivl, Kernel, OpenBox, Patch, Piece, StripColumn, Surf, Surface, Vec3,
    };
    #[cfg(test)]
    use super::{native_sphere, patch_with_exact, Extent2d, Sphere, SphereOptions};
    use solidcore::geom::expansion::{add, is_zero, scale, sign, sub, to_f64};
    use solidcore::math::det;

    const SEED_DENSITY: f64 = 512.0;

    type E = Vec<f64>;
    type V = [E; 3];

    fn valid(e: E) -> Option<E> {
        e.iter().all(|x| x.is_finite()).then_some(e)
    }

    fn sum(a: &[f64], b: &[f64]) -> Option<E> {
        valid(add(a, b))
    }

    fn difference(a: &[f64], b: &[f64]) -> Option<E> {
        valid(sub(a, b))
    }

    fn product(a: &[f64], b: &[f64]) -> Option<E> {
        let mut s = Vec::new();
        for &x in b {
            s = sum(&s, &scale(a, x)?)?;
        }
        Some(s)
    }

    fn vector_difference(a: [f64; 3], b: [f64; 3]) -> Option<V> {
        let [ax, ay, az] = a;
        let [bx, by, bz] = b;
        Some([
            difference(&[ax], &[bx])?,
            difference(&[ay], &[by])?,
            difference(&[az], &[bz])?,
        ])
    }

    fn cross([ax, ay, az]: &V, [bx, by, bz]: &V) -> Option<V> {
        Some([
            difference(&product(ay, bz)?, &product(az, by)?)?,
            difference(&product(az, bx)?, &product(ax, bz)?)?,
            difference(&product(ax, by)?, &product(ay, bx)?)?,
        ])
    }

    fn dot([ax, ay, az]: &V, [bx, by, bz]: &V) -> Option<E> {
        sum(
            &sum(&product(ax, bx)?, &product(ay, by)?)?,
            &product(az, bz)?,
        )
    }

    fn relative_hom([x, y, z, w]: [f64; 4], [ox, oy, oz]: [f64; 3]) -> Option<V> {
        if !(w.is_finite() && w > 0.0) {
            return None;
        }
        Some([
            difference(&[x], &scale(&[ox], w)?)?,
            difference(&[y], &scale(&[oy], w)?)?,
            difference(&[z], &scale(&[oz], w)?)?,
        ])
    }

    #[derive(Clone)]
    struct Forms {
        origin: [f64; 3],
        normal: V,
        dual_u: V,
        dual_v: V,
        denominator: E,
        domain: [f64; 4],
        clip: [f64; 4],
    }

    impl Forms {
        fn new(poles: [[f64; 4]; 4], domain: [f64; 4], clip: [f64; 4]) -> Option<Self> {
            let [u0, u1, v0, v1] = domain;
            let [a, b, c, d] = clip;
            if !(domain.iter().chain(&clip).all(|x| x.is_finite())
                && u0 <= a
                && a < b
                && b <= u1
                && v0 <= c
                && c < d
                && d <= v1
                && poles
                    .iter()
                    .all(|p| p.iter().all(|x| x.is_finite()) && p[3] == 1.0))
            {
                return None;
            }
            let [[ox, oy, oz, _], [vx, vy, vz, _], [ux, uy, uz, _], [tx, ty, tz, _]] = poles;
            let origin = [ox, oy, oz];
            let eu = vector_difference([ux, uy, uz], origin)?;
            let ev = vector_difference([vx, vy, vz], origin)?;
            let et = vector_difference([tx, ty, tz], origin)?;
            // The four source poles, not the analytic label, prove affinity.
            for ((t, u), v) in et.iter().zip(&eu).zip(&ev) {
                if !is_zero(&difference(t, &sum(u, v)?)?) {
                    return None;
                }
            }
            let normal = cross(&eu, &ev)?;
            let denominator = dot(&normal, &normal)?;
            if sign(&denominator) <= 0 {
                return None;
            }
            let dual_u = cross(&ev, &normal)?;
            let dual_v = cross(&normal, &eu)?;
            Some(Self {
                origin,
                normal,
                dual_u,
                dual_v,
                denominator,
                domain,
                clip,
            })
        }

        fn from_patch(patch: &Patch, source: &ExactPatchSource) -> Option<Self> {
            if !matches!(patch.analytic, Some(Surf::Plane { .. }))
                || (
                    source.u_degree,
                    source.v_degree,
                    source.u_count,
                    source.v_count,
                ) != (1, 1, 2, 2)
            {
                return None;
            }
            let ([u0a, u0, u1, u1b], [v0a, v0, v1, v1b]) =
                (source.u_knots.as_slice(), source.v_knots.as_slice())
            else {
                return None;
            };
            if !(u0a == u0 && u1 == u1b && u0 < u1 && v0a == v0 && v1 == v1b && v0 < v1) {
                return None;
            }
            let domain = [*u0, *u1, *v0, *v1];
            let clip = source.clip_domain.unwrap_or(domain);
            if patch.domain()? != clip {
                return None;
            }
            Self::new(source.hom_poles.as_slice().try_into().ok()?, domain, clip)
        }

        fn side_columns(
            &self,
            patch: &Patch,
            source: &ExactPatchSource,
            side: usize,
        ) -> Option<Vec<StripColumn>> {
            native_strip_source(patch, source)?;
            let g0 = sign(self.evaluate(*source.hom_poles.first()?)?.first()?);
            let g1 = sign(
                self.evaluate(*source.hom_poles.get(source.v_count.checked_sub(1)?)?)?
                    .first()?,
            );
            let orientation = match (g0, g1) {
                (-1, 1) => 1.0,
                (1, -1) => -1.0,
                _ => return None,
            };
            let mut raw = Vec::new();
            let mut exact = Vec::new();
            for &h in &source.hom_poles {
                let forms = self.evaluate(h)?;
                let (q, qb) = bound(forms.get(side.checked_add(1)?)?)?;
                let (g, gb) = bound(&scale(forms.first()?, orientation)?)?;
                // Q and G are scalar forms of the *same* homogeneous source.
                // Propagate their exact bounds before any knot insertion or restriction.
                raw.push([q, 0.0, g, h[3]]);
                exact.push([qb, (0.0, 0.0), gb, (h[3], h[3])]);
            }
            columns_from_net(patch, &raw, &exact)
        }

        // G = N · (H.xyz - p00 W). For the u-coordinate, U = Ev × N,
        // and D = N · N > 0; u = u0 + (u1-u0) U·(H.xyz-p00 W)/(DW).
        // No division or rounded world coordinate is required for side signs.
        fn evaluate(&self, h: [f64; 4]) -> Option<[E; 5]> {
            let rel = relative_hom(h, self.origin)?;
            let g = dot(&self.normal, &rel)?;
            let u = dot(&self.dual_u, &rel)?;
            let v = dot(&self.dual_v, &rel)?;
            let dw = scale(&self.denominator, h[3])?;
            let [u0, u1, v0, v1] = self.domain;
            let [a, b, c, d] = self.clip;
            let us = product(&difference(&[u1], &[u0])?, &u)?;
            let vs = product(&difference(&[v1], &[v0])?, &v)?;
            let cut = |q: &[f64], edge, lo| -> Option<E> {
                difference(q, &product(&difference(&[edge], &[lo])?, &dw)?)
            };
            Some([
                g,
                cut(&us, a, u0)?,
                scale(&cut(&us, b, u0)?, -1.0)?,
                cut(&vs, c, v0)?,
                scale(&cut(&vs, d, v0)?, -1.0)?,
            ])
        }
    }

    // Preserve the sign of a small cancellation residual before interval
    // restriction. The expansion's exact sum, not its approximate estimate,
    // is enclosed. Zero/singleton components need no unnecessary widening.
    fn bound(e: &[f64]) -> Option<(f64, Ivl)> {
        let estimate = to_f64(e);
        let (lo, hi) = match e {
            [] => (0.0, 0.0),
            [x] => (*x, *x),
            [first, rest @ ..] => rest
                .iter()
                .fold((*first, *first), |(l, h), &x| (add_dn(l, x), add_up(h, x))),
        };
        (estimate.is_finite()
            && lo.is_finite()
            && hi.is_finite()
            && lo <= estimate
            && estimate <= hi)
            .then_some((estimate, (lo, hi)))
    }

    // World coordinates for geometry and derivative bounds are kept separately
    // from projected scalar forms. These two strips use identical native cells.
    fn world_columns(patch: &Patch, source: &ExactPatchSource) -> Option<Vec<StripColumn>> {
        native_strip_source(patch, source)?;
        let exact: Vec<_> = source.hom_poles.iter().map(|h| h.map(|x| (x, x))).collect();
        let mut pieces = patch
            .bezier_pieces_from_hom(0, &source.hom_poles, &exact)
            .ok()?;
        pieces.sort_by(|a, b| a.u0.total_cmp(&b.u0).then_with(|| a.v0.total_cmp(&b.v0)));
        let mut columns = Vec::new();
        let mut u_end = 0.0;
        for group in pieces.chunks(2) {
            let [south, north] = group else {
                return None;
            };
            if south.u0 != u_end
                || south.u0 != north.u0
                || south.u1 != north.u1
                || south.u1 <= south.u0
                || [south.v0, south.v1, north.v0, north.v1] != [0.0, 0.5, 0.5, 1.0]
            {
                return None;
            }
            u_end = south.u1;
            columns.push(StripColumn {
                lower: south.restrict(0.0, 1.0, 0.875, 1.0),
                upper: north.restrict(0.0, 1.0, 0.0, 0.125),
            });
        }
        (u_end == 1.0).then_some(columns)
    }

    impl Forms {
        fn direction(&self, source: &ExactPatchSource) -> Option<i32> {
            let g0 = sign(self.evaluate(*source.hom_poles.first()?)?.first()?);
            let g1 = sign(
                self.evaluate(*source.hom_poles.get(source.v_count.checked_sub(1)?)?)?
                    .first()?,
            );
            match (g0, g1) {
                (-1, 1) => Some(1),
                (1, -1) => Some(-1),
                _ => None,
            }
        }

        fn uv(&self, point: Vec3) -> Option<[f64; 2]> {
            let rel = relative_hom([point.x, point.y, point.z, 1.0], self.origin)?;
            let d = to_f64(&self.denominator);
            if !(d.is_finite() && d > 0.0) {
                return None;
            }
            let [u0, u1, v0, v1] = self.domain;
            let parameter = |dual: &V, lo: f64, hi: f64| -> Option<f64> {
                let numerator = sum(
                    &product(&difference(&[hi], &[lo])?, &dot(dual, &rel)?)?,
                    &scale(&self.denominator, lo)?,
                )?;
                let result = to_f64(&numerator) / d;
                result.is_finite().then_some(result)
            };
            Some([
                parameter(&self.dual_u, u0, u1)?,
                parameter(&self.dual_v, v0, v1)?,
            ])
        }

        fn uv_norms(&self) -> Option<[f64; 3]> {
            use crate::patches::piece::{div_up, mul_up};
            let (_, (dlo, _)) = bound(&self.denominator)?;
            if dlo <= 0.0 {
                return None;
            }
            let [u0, u1, v0, v1] = self.domain;
            let uv_u = sub_up(u1, u0);
            let uv_v = sub_up(v1, v0);
            let mut result = [0.0; 3];
            for ((out, u), v) in result.iter_mut().zip(&self.dual_u).zip(&self.dual_v) {
                let (_, (ul, uh)) = bound(u)?;
                let (_, (vl, vh)) = bound(v)?;
                *out = add_up(
                    div_up(mul_up(uv_u, ul.abs().max(uh.abs())), dlo),
                    div_up(mul_up(uv_v, vl.abs().max(vh.abs())), dlo),
                );
            }
            result.iter().all(|x| x.is_finite()).then_some(result)
        }

        fn lift(
            &self,
            k: &Kernel,
            sphere: &Surface,
            plane: &Surface,
            u: f64,
            tol: f64,
            orientation: i32,
        ) -> Option<(Vec3, f64, [f64; 2])> {
            use solidcore::geom::vector2d::Point2;
            let (mut lo, mut hi) = (0.4375, 0.5625);
            for _ in 0..52 {
                let v = 0.5 * (lo + hi);
                let p = sphere.evaluate_point(k, Point2::new(u, v)).ok()?;
                let g = relative_hom([p.x, p.y, p.z, 1.0], self.origin)
                    .and_then(|r| dot(&self.normal, &r))?;
                let uv = self.uv(p)?;
                let projected = plane.evaluate_point(k, Point2::new(uv[0], uv[1])).ok()?;
                let error = (projected - p).length();
                // Root existence/topology was certified on source forms. This is
                // solely the separate geometric realization error of the UV lift.
                if error.is_finite() && error <= tol * 0.125 {
                    return Some((projected, v, uv));
                }
                if !(lo < v && v < hi) {
                    return None;
                }
                match sign(&g) * orientation {
                    -1 => lo = v,
                    1 => hi = v,
                    _ => return None,
                }
            }
            None
        }

        fn orientation(&self, center: [f64; 3], a: Vec3, b: Vec3) -> Option<i32> {
            let ra = vector_difference([a.x, a.y, a.z], center)?;
            let ab = vector_difference([b.x, b.y, b.z], [a.x, a.y, a.z])?;
            let result = sign(&dot(&cross(&self.normal, &ra)?, &ab)?);
            (result != 0).then_some(result)
        }
    }

    fn affine_tail_column(
        world: &StripColumn,
        form: &StripColumn,
        [u0, u1]: [f64; 2],
        uv_norms: [f64; 3],
    ) -> Option<[f64; 3]> {
        use crate::patches::piece::{div_dn, div_up, mul_up};
        let mut xyz: f64 = 0.0;
        let mut uv: f64 = 0.0;
        let mut sphere_v: f64 = 0.0;
        let abs = |(a, b): Ivl| a.abs().max(b.abs());
        for (p, gp) in [(&world.lower, &form.lower), (&world.upper, &form.upper)] {
            if [p.u0, p.u1, p.v0, p.v1] != [gp.u0, gp.u1, gp.v0, gp.v1] || p.u1 - p.u0 != 0.25 {
                return None;
            }
            let a = if u0 == p.u0 {
                0.0
            } else {
                div_dn(sub_dn(u0, p.u0), 0.25)
            };
            let b = if u1 == p.u1 {
                1.0
            } else {
                div_up(sub_up(u1, p.u0), 0.25)
            };
            if !(0.0 <= a && a < b && b <= 1.0) {
                return None;
            }
            let w = p.restrict(a, b, 0.0, 1.0);
            let q = gp.restrict(a, b, 0.0, 1.0);
            let g = controls(&q)?;
            let gv = deriv_hull(&q, &g, true)?;
            if gv.0 <= 0.0 {
                return None;
            }
            let ratio = div_up(abs(deriv_hull(&q, &g, false)?), gv.0);
            let (ps, pt) = w.deriv_bounds_on(0.0, 1.0, 0.0, 1.0)?;
            let mut xyz_bound = 0.0;
            let mut uv_bound = 0.0;
            for ((ds, dt), coeff) in ps.iter().zip(&pt).zip(uv_norms) {
                let d = add_up(abs(*ds), mul_up(abs(*dt), ratio));
                xyz_bound = add_up(xyz_bound, d);
                uv_bound = add_up(uv_bound, mul_up(coeff, d));
            }
            xyz = xyz.max(xyz_bound);
            uv = uv.max(uv_bound);
            sphere_v = sphere_v.max(mul_up(sub_up(q.v1, q.v0), ratio));
        }
        let result = [xyz, uv, add_up(sub_up(u1, u0), sphere_v)];
        result.iter().all(|x| x.is_finite()).then_some(result)
    }

    fn affine_tail(
        world: &[StripColumn],
        forms: &[StripColumn],
        [u0, u1]: [f64; 2],
        uv_norms: [f64; 3],
    ) -> Option<[f64; 3]> {
        if !(0.0 <= u0 && u0 < u1 && u1 <= 1.0) || world.len() != forms.len() {
            return None;
        }
        let mut covered = u0;
        let mut total = [0.0; 3];
        for (w, g) in world.iter().zip(forms) {
            let a = u0.max(w.lower.u0);
            let b = u1.min(w.lower.u1);
            if a >= b {
                continue;
            }
            if a != covered {
                return None;
            }
            for (sum, x) in total
                .iter_mut()
                .zip(affine_tail_column(w, g, [a, b], uv_norms)?)
            {
                *sum = add_up(*sum, x);
            }
            covered = b;
        }
        (covered == u1 && total.iter().all(|v| v.is_finite())).then_some(total)
    }

    fn affine_event_tail(
        world: &[StripColumn],
        forms: &[StripColumn],
        event: &Event,
        norms: [f64; 3],
    ) -> Option<[f64; 3]> {
        let [a, b] = event.bracket;
        if b <= 1.0 {
            return affine_tail(world, forms, [a, b], norms);
        }
        let l = affine_tail(world, forms, [a, 1.0], norms)?;
        let r = affine_tail(world, forms, [0.0, b - 1.0], norms)?;
        Some([add_up(l[0], r[0]), add_up(l[1], r[1]), add_up(l[2], r[2])])
    }

    fn spans_exclude_affine_gap(
        curve: &solidcore::curve::curve::Curve,
        gate: &Forms,
        side: usize,
    ) -> Option<bool> {
        use solidcore::curve::curve::CurveKind;
        let CurveKind::BSpline(bs) = curve.kind() else {
            return Some(false);
        };
        let net = bs.gw_nurb()?;
        let (degree, knots, controls) = (net.degree(), net.knots(), net.cpts());
        if net.is_rational()
            || degree == 0
            || controls.len() <= degree
            || knots.len() != controls.len() + degree + 1
        {
            return Some(false);
        }
        let perp = if side < 2 { 2 } else { 0 };
        let mut spans = 0usize;
        for i in degree..controls.len() {
            let (&a, &b) = (knots.get(i)?, knots.get(i + 1)?);
            if !(a.is_finite() && b.is_finite() && a <= b) {
                return Some(false);
            }
            if a == b {
                continue;
            }
            let active = controls.get(i - degree..=i)?;
            let mut behind = true;
            let mut below = true;
            let mut above = true;
            for p in active {
                let forms = gate.evaluate([p.x, p.y, p.z, 1.0])?;
                behind &= sign(forms.get(side.checked_add(1)?)?) >= 0;
                below &= sign(forms.get(perp + 1)?) < 0;
                above &= sign(forms.get(perp + 2)?) < 0;
            }
            if !(behind || below || above) {
                return Some(false);
            }
            spans = spans.checked_add(1)?;
        }
        Some(spans > 0)
    }

    pub(super) fn terminal_pair(
        k: &Kernel,
        surfaces: [&Surface; 2],
        patches: [&Patch; 2],
        exact: [Option<&ExactPatchSource>; 2],
        requested_tol: Option<f64>,
        requested_turn: Option<f64>,
    ) -> Option<solidcore::surface::surface::p2::SurfaceIntersection> {
        use crate::patches::{CurvePoint, Param};
        use solidcore::surface::surface::SurfaceKind;
        let s = match (surfaces[0].kind(), surfaces[1].kind()) {
            (SurfaceKind::Sphere(_), SurfaceKind::Plane(_)) => 0,
            (SurfaceKind::Plane(_), SurfaceKind::Sphere(_)) => 1,
            _ => return None,
        };
        let p = 1 - s;
        let sphere_source = (*exact.get(s)?)?;
        let plane_source = (*exact.get(p)?)?;
        let sphere = *surfaces.get(s)?;
        let plane = *surfaces.get(p)?;
        let sphere_patch = *patches.get(s)?;
        let plane_patch = *patches.get(p)?;
        let Surf::Sphere { f, r } = sphere_patch.analytic.as_ref()? else {
            return None;
        };
        if !(*r > 0.0 && r.is_finite()) {
            return None;
        }
        let center = [f.o.x, f.o.y, f.o.z];
        let tol = requested_tol.unwrap_or(1e-8);
        if !(tol.is_finite() && tol >= 1e-13)
            || requested_turn.is_some_and(|turn| !turn.is_finite() || turn < 0.02)
        {
            return None;
        }
        exact_sweep_seam(sphere_source)?;
        let forms = Forms::from_patch(plane_patch, plane_source)?;
        let orientation = forms.direction(sphere_source)?;
        // Prove three sides strictly inactive. Permit any single active side,
        // rather than deciding by its absolute world coordinate or cut axis.
        let mut active = None;
        for side in 0..4 {
            let cols = forms.side_columns(sphere_patch, sphere_source, side)?;
            if cols
                .iter()
                .all(|c| classify_side(c, [0.0, 1.0]) == Some(OpenBox::Inside))
            {
                continue;
            }
            if active.is_some() {
                return None;
            }
            active = Some((side, cols));
        }
        let (side, form_cols) = active?;
        let world_cols = world_columns(sphere_patch, sphere_source)?;
        let norms = forms.uv_norms()?;
        let mut scale = 1.0_f64;
        for (w, g) in world_cols.iter().zip(&form_cols) {
            for d in affine_tail_column(w, g, [w.lower.u0, w.lower.u1], norms)? {
                scale = scale.max(d);
            }
        }
        // The event bracket size is dimensionless native u; bound the actual
        // omitted world and UV lengths before accepting it, at every scale.
        let max_span = det::powi(2.0, -37).min(tol / (16.0 * scale));
        let events = isolate_events(&form_cols, max_span)?;
        for event in &events {
            if affine_event_tail(&world_cols, &form_cols, event, norms)?
                .iter()
                .any(|&x| x > tol * 0.25)
            {
                return None;
            }
        }
        let mut ranges = retained_ranges(&events)?;
        ranges.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let c = Vec3::new(center[0], center[1], center[2]);
        // For a major or half arc, forbid a shortcut through the gap, using
        // true plane coordinates from the represented source. Ends come from
        // the certified crossings, never from sampled proximity.
        let center_forms = forms.evaluate([center[0], center[1], center[2], 1.0])?;
        let gap = if sign(center_forms.get(side.checked_add(1)?)?) >= 0 {
            let [ea, eb] = events.as_slice() else {
                return None;
            };
            let inside = |e: &Event| {
                if e.direction == 1 {
                    e.bracket[1]
                } else {
                    e.bracket[0]
                }
            };
            let canonical = |u: f64| if u >= 1.0 { u - 1.0 } else { u };
            let (_, _, uv_a) =
                forms.lift(k, sphere, plane, canonical(inside(ea)), tol, orientation)?;
            let (_, _, uv_b) =
                forms.lift(k, sphere, plane, canonical(inside(eb)), tol, orientation)?;
            let center_uv = forms.uv(c)?;
            let axis = side / 2;
            let perp = 1 - axis;
            let da = uv_a.get(perp)? - center_uv.get(perp)?;
            let db = uv_b.get(perp)? - center_uv.get(perp)?;
            if !(da.is_finite() && db.is_finite() && da * db < 0.0) {
                return None;
            }
            let gate = 0.5 * da.abs().min(db.abs());
            if !(gate > 0.0 && gate.is_finite()) {
                return None;
            }
            let mut gate_forms = forms.clone();
            let center_axis = *center_uv.get(axis)?;
            let threshold = *forms.clip.get(side)?;
            *gate_forms.clip.get_mut(side)? = center_axis + 0.5 * (threshold - center_axis);
            *gate_forms.clip.get_mut(2 * perp)? = *center_uv.get(perp)? - gate;
            *gate_forms.clip.get_mut(2 * perp + 1)? = *center_uv.get(perp)? + gate;
            Some(gate_forms)
        } else {
            None
        };
        // Start with the established native-chart sampling density; exact knot
        // partitioning and measured adaptive refinement handle world scale.
        let mut runs = Vec::new();
        for [a, b] in ranges {
            // The rational longitude has a change of higher derivative at each
            // native quarter knot. The fitted UV must not interpolate across
            // those boundaries. Insert the exact knot, not a snapped terminal.
            let mut cuts = vec![a];
            for &u in &sphere_source.u_knots {
                if a < u && u < b && cuts.last().is_some_and(|last| *last < u) {
                    cuts.push(u);
                }
            }
            cuts.push(b);
            let mut run = Vec::new();
            let mut samples = Vec::new();
            for (span, ends) in cuts.windows(2).enumerate() {
                let [a, b] = ends else {
                    return None;
                };
                let n = 4.max(((b - a) * SEED_DENSITY).ceil() as u32);
                for j in u32::from(span != 0)..=n {
                    let u = if j == n {
                        *b
                    } else {
                        a + (b - a) * f64::from(j) / f64::from(n)
                    };
                    let (xyz, v, [pu, pv]) = forms.lift(k, sphere, plane, u, tol, orientation)?;
                    let sphere_uv = Param { patch: 0, u, v };
                    let plane_uv = Param {
                        patch: 0,
                        u: pu,
                        v: pv,
                    };
                    let (pa, pb) = if s == 0 {
                        (sphere_uv, plane_uv)
                    } else {
                        (plane_uv, sphere_uv)
                    };
                    run.push(CurvePoint {
                        p: [xyz.x, xyz.y, xyz.z],
                        a: pa,
                        b: pb,
                    });
                    samples.push(xyz);
                }
            }
            let [first, second, ..] = samples.as_slice() else {
                return None;
            };
            let dir = forms.orientation(center, *first, *second)?;
            if (s == 0 && dir > 0) || (s == 1 && dir < 0) {
                run.reverse();
            }
            runs.push(run);
        }
        let midpoint = |a: [[f64; 2]; 2], b: [[f64; 2]; 2]| -> Option<CurvePoint> {
            let (ua, ub) = (*a.get(s)?.first()?, *b.get(s)?.first()?);
            let u = 0.5 * (ua + ub);
            if !(ua.min(ub) < u && u < ua.max(ub)) {
                return None;
            }
            let (xyz, v, [pu, pv]) = forms.lift(k, sphere, plane, u, tol, orientation)?;
            let sphere_uv = Param { patch: 0, u, v };
            let plane_uv = Param {
                patch: 0,
                u: pu,
                v: pv,
            };
            let (a, b) = if s == 0 {
                (sphere_uv, plane_uv)
            } else {
                (plane_uv, sphere_uv)
            };
            Some(CurvePoint {
                p: [xyz.x, xyz.y, xyz.z],
                a,
                b,
            })
        };
        let fit_result =
            crate::curves::build_terminal_open(k, surfaces, patches, &runs, &midpoint, tol * 0.5);
        let fitted = fit_result.ok()?;
        if fitted.curves_3d.len() != runs.len()
            || fitted.deviations.len() != runs.len()
            || fitted.deviations.iter().any(|d| !d.is_finite() || *d > tol)
        {
            return None;
        }
        if let Some(gate) = gap {
            for curve in &fitted.curves_3d {
                if !spans_exclude_affine_gap(curve, &gate, side)? {
                    return None;
                }
            }
        }
        Some(fitted)
    }

    #[test]
    fn exact_affine_forms_preserve_signed_local_clearance_under_joint_proper_rotation() {
        for rotate in [false, true] {
            let map = |[x, y, z, w]: [f64; 4]| {
                let p = [x, y + 2.0 * w, z + 3.0 * w, w];
                if rotate {
                    [p[2], p[0], p[1], p[3]]
                } else {
                    p
                }
            };
            let poles = [
                [-8.0, -8.0, 0.0, 1.0],
                [-8.0, 8.0, 0.0, 1.0],
                [8.0, -8.0, 0.0, 1.0],
                [8.0, 8.0, 0.0, 1.0],
            ]
            .map(map);
            for r in [0.1, 1.0, 100.0] {
                // Keep the plane's natural rectangle larger than the sphere.
                let wide = poles.map(|[x, y, z, w]| {
                    // Scale the fixture in its local axes while retaining the exact translated origin.
                    if rotate {
                        [x, (y * 128.0), (z - 2.0) * 128.0 + 2.0, w]
                    } else {
                        [x * 128.0, (y - 2.0) * 128.0 + 2.0, z, w]
                    }
                });
                let cut = r * (1.0 - det::powi(2.0, -50));
                let f = Forms::new(
                    wide,
                    [-1024.0, 1024.0, -1024.0, 1024.0],
                    [cut, 256.0, -256.0, 256.0],
                )
                .unwrap();
                let on = f.evaluate(map([cut, 0.0, 0.0, 1.0])).unwrap();
                assert!(is_zero(&on[0]));
                assert!(is_zero(&on[1]));
                let inside = f.evaluate(map([r, 0.0, 0.0, 1.0])).unwrap();
                assert_eq!(sign(&inside[1]), 1);
                assert!(bound(&inside[1]).unwrap().1 .0 > 0.0);
                assert!(inside[2..].iter().all(|p| sign(p) > 0));
                let outside = f.evaluate(map([0.0, 0.0, 0.0, 1.0])).unwrap();
                assert_eq!(sign(&outside[1]), -1);
                assert!(bound(&outside[1]).unwrap().1 .1 < 0.0);
            }
        }
    }

    fn classify_side(column: &StripColumn, u: [f64; 2]) -> Option<OpenBox> {
        fn visit(piece: &Piece, u: [f64; 2], v: [f64; 2], budget: &mut usize) -> Option<OpenBox> {
            *budget = budget.checked_sub(1)?;
            let p = piece.restrict(u[0], u[1], v[0], v[1]);
            let g = controls(&p)?;
            if g.iter().all(|q| q.0 > 0.0) || g.iter().all(|q| q.1 < 0.0) {
                return Some(OpenBox::Empty);
            }
            let q = coordinate_controls(&p, 0)?;
            if q.iter().all(|q| q.0 > 0.0) {
                return Some(OpenBox::Inside);
            }
            if q.iter().all(|q| q.1 < 0.0) {
                return Some(OpenBox::Outside);
            }
            let midpoint = 0.5 * (v[0] + v[1]);
            if !(v[0] < midpoint && midpoint < v[1]) {
                return None;
            }
            merged(
                visit(piece, u, [v[0], midpoint], budget)?,
                visit(piece, u, [midpoint, v[1]], budget)?,
            )
        }
        if !(0.0 <= u[0] && u[0] <= u[1] && u[1] <= 1.0) {
            return None;
        }
        let mut budget = 160;
        merged(
            visit(&column.lower, u, [0.0, 1.0], &mut budget)?,
            visit(&column.upper, u, [0.0, 1.0], &mut budget)?,
        )
        .filter(|result| *result != OpenBox::Empty)
    }

    #[derive(Clone, Copy, Debug)]
    struct Event {
        bracket: [f64; 2],
        direction: i8,
    }

    fn crossing(a: Option<OpenBox>, b: Option<OpenBox>) -> Option<i8> {
        match (a, b) {
            (Some(OpenBox::Outside), Some(OpenBox::Inside)) => Some(1),
            (Some(OpenBox::Inside), Some(OpenBox::Outside)) => Some(-1),
            _ => None,
        }
    }

    // First reserve roots crossing shared knots. A common projective seam
    // proof is required by the caller for the last/first pair as well.
    // Every remaining cell is then proved event-free or contributes one
    // strictly transverse bracket, with no overlap or silent skipped spans.
    fn isolate_events(cols: &[StripColumn], max_span: f64) -> Option<Vec<Event>> {
        if cols.len() != 4 || !(max_span.is_finite() && 0.0 < max_span && max_span < 0.25) {
            return None;
        }
        let mut starts = [0.0; 4];
        let mut ends = [1.0; 4];
        let mut events = Vec::new();
        let h = max_span * 0.25;
        if !(0.0 < h && h < 1.0 && 1.0 - h < 1.0) {
            return None;
        }
        for (i, left) in cols.iter().enumerate() {
            let j = if i + 1 == cols.len() { 0 } else { i + 1 };
            let right = cols.get(j)?;
            let knot = left.lower.u1;
            let expected_right = if j == 0 { 0.0 } else { knot };
            if left.lower.u1 - left.lower.u0 != 0.25
                || right.lower.u1 - right.lower.u0 != 0.25
                || right.lower.u0 != expected_right
            {
                return None;
            }
            let a = classify_side(left, [1.0 - h, 1.0 - h]);
            let b = classify_side(right, [h, h]);
            let Some(dir) = crossing(a, b) else {
                continue;
            };
            if transverse(left, [1.0 - h, 1.0]) != Some(dir)
                || transverse(right, [0.0, h]) != Some(dir)
            {
                continue;
            }
            *ends.get_mut(i)? = 1.0 - h;
            *starts.get_mut(j)? = h;
            events.push(Event {
                bracket: [knot - h * 0.25, knot + h * 0.25],
                direction: dir,
            });
        }
        let mut budget = 600usize;
        for (i, c) in cols.iter().enumerate() {
            let world = |u| c.lower.u0 + 0.25 * u;
            let mut stack = vec![(*starts.get(i)?, *ends.get(i)?, 0u8)];
            while let Some((a, b, depth)) = stack.pop() {
                budget = budget.checked_sub(1)?;
                if !(0.0 <= a && a < b && b <= 1.0) {
                    return None;
                }
                if classify_side(c, [a, b]).is_some() {
                    continue;
                }
                if b - a <= max_span {
                    if let Some(dir) = crossing(classify_side(c, [a, a]), classify_side(c, [b, b]))
                    {
                        if transverse(c, [a, b]) == Some(dir) {
                            events.push(Event {
                                bracket: [world(a), world(b)],
                                direction: dir,
                            });
                            continue;
                        }
                    }
                }
                let m = 0.5 * (a + b);
                if depth >= 52 || !(a < m && m < b) {
                    return None;
                }
                // A root exactly at a subdivision midpoint must be owned by
                // one bracket rather than two unresolved half intervals.
                if classify_side(c, [m, m]).is_none() {
                    let w = h.min(0.25 * (b - a));
                    let l = m - w;
                    let r = m + w;
                    if a < l && l < m && m < r && r < b {
                        if let Some(dir) =
                            crossing(classify_side(c, [l, l]), classify_side(c, [r, r]))
                        {
                            if transverse(c, [l, r]) == Some(dir) {
                                events.push(Event {
                                    bracket: [world(l), world(r)],
                                    direction: dir,
                                });
                                stack.push((r, b, depth + 1));
                                stack.push((a, l, depth + 1));
                                continue;
                            }
                        }
                    }
                }
                stack.push((m, b, depth + 1));
                stack.push((a, m, depth + 1));
            }
        }
        events.sort_by(|a, b| a.bracket[0].total_cmp(&b.bracket[0]));
        if !events.windows(2).all(|pair| match pair {
            [a, b] => a.bracket[1] < b.bracket[0],
            _ => false,
        }) {
            return None;
        }
        if let (Some(first), Some(last)) = (events.first(), events.last()) {
            if !(last.bracket[1] < first.bracket[0] + 1.0) {
                return None;
            }
        }
        Some(events)
    }

    // Opposite simple crossings bound the unique retained open arc on the
    // periodic native chart. Keep the curve split at the native UV seam;
    // never join directly across an excluded side or across a seam bracket.
    fn retained_ranges(events: &[Event]) -> Option<Vec<[f64; 2]>> {
        let [a, b] = events else {
            return None;
        };
        if a.direction != -b.direction || a.bracket[1] >= b.bracket[0] {
            return None;
        }
        let (mut lo, mut hi) = if a.direction == 1 {
            (a.bracket[1], b.bracket[0])
        } else if b.direction == 1 {
            (b.bracket[1], a.bracket[0] + 1.0)
        } else {
            return None;
        };
        if !(lo.is_finite() && hi.is_finite() && lo < hi && hi - lo < 1.0) {
            return None;
        }
        if lo >= 1.0 {
            lo -= 1.0;
            hi -= 1.0;
        }
        if hi <= 1.0 {
            return Some(vec![[lo, hi]]);
        }
        if !(0.0 < lo && lo < 1.0 && 1.0 < hi && hi < 2.0) {
            return None;
        }
        Some(vec![[lo, 1.0], [0.0, hi - 1.0]])
    }

    #[test]
    fn native_affine_side_forms_certify_the_active_clearance_and_inactive_sides() {
        use solidcore::geom::vector2d::Vec2;
        use solidcore::surface::plane::Plane;
        let k = Kernel::default();
        // Joint proper rotation tests world frame. A y cut with the same sphere
        // chart independently moves the cap around the interior quarter knot.
        for (radius, offset, rotate, cut_y) in [
            (0.1, false, false, false),
            (1.0, false, false, false),
            (100.0, false, false, false),
            (1.0, true, false, false),
            (1.0, true, true, false),
            (1.0, false, false, true),
        ] {
            let map = |[x, y, z]: [f64; 3]| {
                if rotate {
                    Vec3::new(z, x, y)
                } else {
                    Vec3::new(x, y, z)
                }
            };
            let center = map(if offset {
                [0.0, 2.0, 3.0]
            } else {
                [0.0, 0.0, 0.0]
            });
            let ex = map([1.0, 0.0, 0.0]);
            let ey = map([0.0, 1.0, 0.0]);
            let mut sphere = Sphere::new(
                &k,
                center,
                ex,
                ey,
                Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0),
                radius,
                SphereOptions::default(),
            )
            .unwrap();
            sphere.make_nurb(&k).unwrap();
            let sphere = Surface::from(sphere);
            let (sp, ss) =
                patch_with_exact(&k, &sphere, &sphere.natural_uv_domain_if_built()).unwrap();
            let ss = ss.unwrap();
            assert!(exact_sweep_seam(&ss).is_some());
            let mut plane = Plane::new(
                center,
                ex,
                ey,
                Vec2::new(1.0, 1.0),
                &Extent2d::from_bounds(-1024.0, -1024.0, 1024.0, 1024.0),
            );
            plane.make_nurb().unwrap();
            let plane = Surface::from(plane);
            let cut = radius * (1.0 - det::powi(2.0, -50));
            let clip = if cut_y {
                Extent2d::from_bounds(-2.0 * radius, cut, 2.0 * radius, 2.0 * radius)
            } else {
                Extent2d::from_bounds(cut, -2.0 * radius, 2.0 * radius, 2.0 * radius)
            };
            let (pp, ps) = patch_with_exact(&k, &plane, &clip).unwrap();
            let f =
                Forms::from_patch(&pp, &ps.unwrap()).expect("actual finite affine plane source");
            let active = if cut_y { 2 } else { 0 };
            for side in 0..4 {
                let cols = f.side_columns(&sp, &ss, side).expect("actual native strip");
                assert_eq!(cols.len(), 4);
                if side == active {
                    let events = isolate_events(&cols, det::powi(2.0, -37))
                        .expect("actual certified active-side events");
                    assert_eq!(
                        events.len(),
                        2,
                        "radius={radius}, offset={offset}, rotate={rotate}, cut_y={cut_y}"
                    );
                    let ranges = retained_ranges(&events).expect("one retained arc");
                    assert_eq!(ranges.len(), if cut_y { 1 } else { 2 });

                    let (peak, far) = if cut_y {
                        ((&cols[0], [1.0, 1.0]), (&cols[2], [1.0, 1.0]))
                    } else {
                        ((&cols[0], [0.0, 0.0]), (&cols[2], [0.0, 0.0]))
                    };
                    assert_eq!(classify_side(peak.0,peak.1),Some(OpenBox::Inside),
                        "represented near-cap sign must survive, radius={radius}, offset={offset}, rotate={rotate}, cut_y={cut_y}");
                    assert_eq!(classify_side(far.0, far.1), Some(OpenBox::Outside));
                } else {
                    assert!(cols
                        .iter()
                        .all(|c| classify_side(c, [0.0, 1.0]) == Some(OpenBox::Inside)));
                }
            }
        }
    }

    #[test]
    fn native_affine_events_cover_major_gap_and_cyclic_half_circle() {
        use solidcore::geom::vector2d::Vec2;
        use solidcore::surface::plane::Plane;
        let k = Kernel::default();
        let sphere = native_sphere(&k, Vec3::new(0.0, 0.0, 0.0));
        let (sp, ss) = patch_with_exact(&k, &sphere, &sphere.natural_uv_domain_if_built()).unwrap();
        let ss = ss.unwrap();
        assert!(exact_sweep_seam(&ss).is_some());
        let mut plane = Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-8.0, -8.0, 8.0, 8.0),
        );
        plane.make_nurb().unwrap();
        let plane = Surface::from(plane);
        for y in [false, true] {
            for cut in [1.0 - det::powi(2.0, -40), 0.0] {
                let clip = if y {
                    Extent2d::from_bounds(-2.0, -2.0, 2.0, cut)
                } else {
                    Extent2d::from_bounds(-2.0, -2.0, cut, 2.0)
                };
                let (pp, ps) = patch_with_exact(&k, &plane, &clip).unwrap();
                let f = Forms::from_patch(&pp, &ps.unwrap()).unwrap();
                let cols = f.side_columns(&sp, &ss, if y { 3 } else { 1 }).unwrap();
                let events = isolate_events(&cols, det::powi(2.0, -37))
                    .expect("exact two boundary crossings");
                assert_eq!(events.len(), 2);
                let ranges = retained_ranges(&events).unwrap();
                if y && cut == 0.0 {
                    assert!(
                        events
                            .iter()
                            .any(|e| e.bracket[0] < 1.0 && e.bracket[1] > 1.0),
                        "cyclic seam crossing must be one jointly owned bracket"
                    );
                }
                assert_eq!(ranges.len(), if y && cut > 0.0 { 2 } else { 1 });
                assert!(ranges
                    .iter()
                    .all(|r| r[0] >= 0.0 && r[1] <= 1.0 && r[0] < r[1]));
            }
        }
    }

    #[test]
    fn generalized_public_terminals_are_certified_not_legacy_fallback() {
        use solidcore::curve::curve::{Curve, CurveKind};
        use solidcore::geom::vector2d::{Point2, Vec2};
        use solidcore::surface::plane::Plane;
        use solidcore::surface::surface::p2::TsectCurveType;
        let k = Kernel::default();
        let sample = |curve: &Curve, t: f64| {
            let iv = curve.natural_interval();
            curve
                .evaluate_point(&k, iv.min() + t * (iv.max() - iv.min()))
                .unwrap()
        };
        for (r, offset, rotate, cut_y) in [
            (0.1, false, false, false),
            (1.0, false, false, false),
            (100.0, false, false, false),
            (1.0, true, false, false),
            (1.0, true, true, false),
            (1.0, false, false, true),
        ] {
            let map = |[x, y, z]: [f64; 3]| {
                if rotate {
                    Vec3::new(z, x, y)
                } else {
                    Vec3::new(x, y, z)
                }
            };
            let shift = if offset {
                [0.0, 2.0, 3.0]
            } else {
                [0.0, 0.0, 0.0]
            };
            let center = map(shift);
            let ex = map([1.0, 0.0, 0.0]);
            let ey = map([0.0, 1.0, 0.0]);
            let local = |q: Vec3| {
                let d = q - center;
                let [x, y, z] = if rotate {
                    [d.y, d.z, d.x]
                } else {
                    [d.x, d.y, d.z]
                };
                if cut_y {
                    [y, x, z]
                } else {
                    [x, y, z]
                }
            };
            let mut sphere = Sphere::new(
                &k,
                center,
                ex,
                ey,
                Extent2d::from_bounds(0.0, -90.0, 360.0, 90.0),
                r,
                SphereOptions::default(),
            )
            .unwrap();
            sphere.make_nurb(&k).unwrap();
            let sphere = Surface::from(sphere);
            let sd = sphere.natural_uv_domain_if_built();
            let (sp, ss) = patch_with_exact(&k, &sphere, &sd).unwrap();
            let ss = ss.unwrap();
            let mut plane = Plane::new(
                center,
                ex,
                ey,
                Vec2::new(1.0, 1.0),
                &Extent2d::from_bounds(-1024.0, -1024.0, 1024.0, 1024.0),
            );
            plane.make_nurb().unwrap();
            let plane = Surface::from(plane);
            for retained in [false, true] {
                let cut = r * (1.0 - det::powi(2.0, if retained { -50 } else { -40 }));
                let h = ((r - cut) * (r + cut)).sqrt();
                let (a, b) = if retained {
                    (cut, 2.0 * r)
                } else {
                    (-2.0 * r, cut)
                };
                let pd = if cut_y {
                    Extent2d::from_bounds(-2.0 * r, a, 2.0 * r, b)
                } else {
                    Extent2d::from_bounds(a, -2.0 * r, b, 2.0 * r)
                };
                let (pp, ps) = patch_with_exact(&k, &plane, &pd).unwrap();
                let ps = ps.unwrap();
                // This independent analytic hull check is in the actual local
                // circle coordinates, not the implementation's affine dual forms.
                let excludes_bridge = |points: &[Vec3]| {
                    points.iter().all(|&p| local(p)[0] <= 0.5 * r)
                        || points.iter().all(|&p| local(p)[1] >= 0.5 * h)
                        || points.iter().all(|&p| local(p)[1] <= -0.5 * h)
                };
                if !retained {
                    let endpoint = |y| {
                        if cut_y {
                            center + map([y, cut, 0.0])
                        } else {
                            center + map([cut, y, 0.0])
                        }
                    };
                    assert!(
                        !excludes_bridge(&[endpoint(-h), endpoint(h)]),
                        "independent transformed bad chord must fail"
                    );
                }
                for flipped in [false, true] {
                    let (surfaces, patches, exact, domains) = if flipped {
                        (
                            [&sphere, &plane],
                            [&sp, &pp],
                            [Some(&ss), Some(&ps)],
                            [&sd, &pd],
                        )
                    } else {
                        (
                            [&plane, &sphere],
                            [&pp, &sp],
                            [Some(&ps), Some(&ss)],
                            [&pd, &sd],
                        )
                    };
                    let expected = if retained == cut_y { 1 } else { 2 };
                    let direct=super::terminal_pair(&k,surfaces,patches,exact,Some(1e-10),None)
                        .unwrap_or_else(||panic!("certified terminal path declined: r={r}, offset={offset}, rotate={rotate}, cut_y={cut_y}, retained={retained}, flipped={flipped}"));
                    let public = crate::global_surface_intersect(
                        &k,
                        surfaces[0],
                        domains[0],
                        surfaces[1],
                        domains[1],
                        Some(1e-10),
                        None,
                    )
                    .unwrap()
                    .curves;
                    for result in [direct, public] {
                        assert_eq!(result.curves_3d.len(), expected);
                        let mut low = f64::INFINITY;
                        let mut high = f64::NEG_INFINITY;
                        let mut ends = [false, false];
                        let mut far = false;
                        for (i, curve) in result.curves_3d.iter().enumerate() {
                            assert_eq!(result.curve_types[i], TsectCurveType::Crossing);
                            for j in 0..=64 {
                                let t = f64::from(j) / 64.0;
                                let point = sample(curve, t);
                                let [x, y, z] = local(point);
                                assert!(
                                    z.abs() < 2e-9 && ((x * x + y * y).sqrt() - r).abs() < 2e-9
                                );
                                low = low.min(y);
                                high = high.max(y);
                                far |= x < -0.95 * r;
                                if j == 0 || j == 64 {
                                    ends[0] |= (x - cut).abs() < 2e-9 && (y + h).abs() < 0.35 * h;
                                    ends[1] |= (x - cut).abs() < 2e-9 && (y - h).abs() < 0.35 * h;
                                }
                                for (uv, surface) in [
                                    (result.surface1_uv_curves[i].as_ref().unwrap(), surfaces[0]),
                                    (result.surface2_uv_curves[i].as_ref().unwrap(), surfaces[1]),
                                ] {
                                    let q = sample(uv, t);
                                    let raw =
                                        surface.evaluate_point(&k, Point2::new(q.x, q.y)).unwrap();
                                    assert!((raw - point).length() < 2e-9, "raw UV lift");
                                }
                            }
                            if !retained {
                                let CurveKind::BSpline(bs) = curve.kind() else {
                                    panic!("expected fitted spline");
                                };
                                let net = bs.gw_nurb().unwrap();
                                assert!(!net.is_rational());
                                let d = net.degree();
                                for j in d..net.cpts().len() {
                                    if net.knots()[j] == net.knots()[j + 1] {
                                        continue;
                                    }
                                    let cp: Vec<_> = net.cpts()[j - d..=j]
                                        .iter()
                                        .map(|p| Vec3::new(p.x, p.y, p.z))
                                        .collect();
                                    assert!(
                                        excludes_bridge(&cp),
                                        "continuous independent transformed gap gate"
                                    );
                                }
                            }
                        }
                        assert!(ends[0] && ends[1], "both actual clip ends required");
                        if retained {
                            assert!(low>=-1.35*h&&low<=-0.65*h&&high>=0.65*h&&high<=1.35*h&&!far,
                                "retained tiny arc: radius {r}, expected ±{h}, measured [{low},{high}]");
                        } else {
                            assert!(far);
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn native_strip_proof_rejects_trimmed_sphere_missing_root_and_broken_seam() {
        use solidcore::geom::vector2d::Vec2;
        use solidcore::surface::plane::Plane;
        let k = Kernel::default();
        let mut plane = Plane::new(
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            Vec2::new(1.0, 1.0),
            &Extent2d::from_bounds(-8.0, -8.0, 8.0, 8.0),
        );
        plane.make_nurb().unwrap();
        let plane = Surface::from(plane);
        let pd = Extent2d::from_bounds(1.0 - det::powi(2.0, -50), -2.0, 2.0, 2.0);
        let (pp, ps) = patch_with_exact(&k, &plane, &pd).unwrap();
        let f = Forms::from_patch(&pp, &ps.unwrap()).unwrap();
        assert_eq!(f.clip, [1.0 - det::powi(2.0, -50), 2.0, -2.0, 2.0]);
        let sphere = native_sphere(&k, Vec3::new(0.0, 0.0, 0.0));
        let (sp, ss) = patch_with_exact(&k, &sphere, &sphere.natural_uv_domain_if_built()).unwrap();
        let mut ss = ss.unwrap();
        let cols = f.side_columns(&sp, &ss, 0).unwrap();
        assert!(exact_sweep_seam(&ss).is_some());
        for c in cols {
            assert_eq!(
                [c.lower.v0, c.lower.v1, c.upper.v0, c.upper.v1],
                [0.4375, 0.5, 0.5, 0.5625]
            );
        }
        let i = (ss.u_count - 1) * ss.v_count + 2;
        ss.hom_poles[i][1] += det::powi(2.0, -48);
        assert!(exact_sweep_seam(&ss).is_none());
        let shifted = native_sphere(&k, Vec3::new(0.0, 0.0, 0.5));
        let (sp, ss) =
            patch_with_exact(&k, &shifted, &shifted.natural_uv_domain_if_built()).unwrap();
        assert!(f.side_columns(&sp, &ss.unwrap(), 0).is_none());
        let (sp, ss) =
            patch_with_exact(&k, &sphere, &Extent2d::from_bounds(0.125, 0.0, 1.0, 1.0)).unwrap();
        assert!(f.side_columns(&sp, &ss.unwrap(), 0).is_none());
    }

    #[test]
    fn represented_local_cut_is_not_the_rounded_world_scalar() {
        let delta = det::powi(2.0, -50);
        assert_eq!(8.0 + 1.0, 8.0 + (1.0 - delta));
        let f = Forms::new(
            [
                [0.0, -8.0, 0.0, 1.0],
                [0.0, 8.0, 0.0, 1.0],
                [16.0, -8.0, 0.0, 1.0],
                [16.0, 8.0, 0.0, 1.0],
            ],
            [-8.0, 8.0, -8.0, 8.0],
            [1.0 - delta, 2.0, -2.0, 2.0],
        )
        .unwrap();
        let inside = f.evaluate([9.0, 0.0, 0.0, 1.0]).unwrap();
        assert_eq!(sign(&inside[1]), 1);
        assert!(bound(&inside[1]).unwrap().1 .0 > 0.0);
        let beyond = Forms::new(
            [
                [0.0, -8.0, 0.0, 1.0],
                [0.0, 8.0, 0.0, 1.0],
                [16.0, -8.0, 0.0, 1.0],
                [16.0, 8.0, 0.0, 1.0],
            ],
            [-8.0, 8.0, -8.0, 8.0],
            [1.0 + delta, 2.0, -2.0, 2.0],
        )
        .unwrap();
        assert_eq!(sign(&beyond.evaluate([9.0, 0.0, 0.0, 1.0]).unwrap()[1]), -1);
    }

    #[test]
    fn affine_forms_reject_nonaffine_or_singular_source() {
        let mut poles = [
            [0.0, 0.0, 0.0, 1.0],
            [0.0, 1.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0, 1.0],
        ];
        let d = [0.0, 1.0, 0.0, 1.0];
        assert!(Forms::new(poles, d, d).is_some());
        poles[3][2] = det::powi(2.0, -50);
        assert!(Forms::new(poles, d, d).is_none());
        poles[3] = poles[1];
        poles[2] = poles[0];
        assert!(Forms::new(poles, d, d).is_none());
    }
}
