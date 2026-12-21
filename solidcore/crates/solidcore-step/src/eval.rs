//! Points on STEP curves and surfaces, in STEP's own parameterisation (ISO 10303-42), so tests
//! and the topology reader can check that vertices lie on their curves. `None` for a parameter
//! the geometry is not defined at, or for geometry too inconsistent to evaluate.

use crate::geom::{BSplineCurve, BSplineSurface, Curve, P3, Surface, add, cross, dot, norm, scale, sub};
use solidcore::math::det;

/// Stack capacity for active de Boor control points (`degree <= 16`, matching `MAX_SPLINE_DEGREE`).
const STACK_CTRL: usize = 17;
/// Stack capacity for the active knot window `2 * degree`.
const STACK_KNOTS: usize = 32;

/// Checks that `knots` and `mults` form a valid expanded knot vector for `points` control points
/// of degree `degree`, returning the expanded length (`points + degree + 1`).
fn validate_knots(knots: &[f64], mults: &[usize], points: usize, degree: usize) -> Option<usize> {
    if knots.len() != mults.len() || degree >= points {
        return None;
    }
    let total = mults.iter().try_fold(0usize, |a, m| a.checked_add(*m))?;
    if total != points.checked_add(degree)?.checked_add(1)? {
        return None;
    }
    Some(total)
}

/// Expanded knot vector `[lo, hi]` domain endpoints (`U[degree]` and `U[n]`) without allocating.
fn domain_ends(knots: &[f64], mults: &[usize], degree: usize, n: usize) -> Option<(f64, f64)> {
    let mut pos = 0usize;
    let mut lo = None;
    let mut hi = None;
    for (&val, &m) in knots.iter().zip(mults) {
        let end = pos + m;
        if lo.is_none() && degree >= pos && degree < end {
            lo = Some(val);
        }
        if hi.is_none() && n >= pos && n < end {
            hi = Some(val);
            if lo.is_some() {
                break;
            }
        }
        pos = end;
    }
    Some((lo?, hi?))
}

/// Active knot window `U[k - degree + 1 ..= k + degree]`, stack-allocated for `degree <= 16`.
#[allow(clippy::large_enum_variant)]
enum KnotWindow {
    Stack([f64; STACK_KNOTS], usize),
    Heap(Vec<f64>),
}

impl KnotWindow {
    fn as_slice(&self) -> &[f64] {
        match self {
            Self::Stack(buf, len) => buf.get(..*len).unwrap_or(&[]),
            Self::Heap(v) => v.as_slice(),
        }
    }
}

/// Finds the knot span `k` holding `t` (`degree <= k < n`) and extracts the `2 * degree` knots
/// `U[k - degree + 1 ..= k + degree]` read by de Boor, without allocating an expanded knot vector.
fn span_and_window(knots: &[f64], mults: &[usize], degree: usize, n: usize, t: f64) -> Option<(usize, KnotWindow)> {
    validate_knots(knots, mults, n, degree)?;
    let (lo, hi) = domain_ends(knots, mults, degree, n)?;
    if !(t >= lo - 1e-12 * (1.0 + lo.abs()) && t <= hi + 1e-12 * (1.0 + hi.abs())) {
        return None;
    }
    let mut pos = 0usize;
    let mut k = degree;
    let mut stopped = false;
    for (&val, &m) in knots.iter().zip(mults) {
        let end_group = pos + m;
        if !stopped {
            let start = pos.max(degree + 1);
            let end = end_group.min(n);
            if start < end {
                if val <= t {
                    k = end - 1;
                } else {
                    stopped = true;
                }
            }
        }
        pos = end_group;
    }
    let win_len = degree.checked_mul(2)?;
    let base = k + 1 - degree;
    let win_end = base + win_len;
    let fill = |dst: &mut [f64]| {
        let mut p = 0usize;
        for (&val, &m) in knots.iter().zip(mults) {
            let eg = p + m;
            let s = p.max(base);
            let e = eg.min(win_end);
            if let Some(slice) = (s < e).then(|| dst.get_mut(s - base..e - base)).flatten() {
                slice.fill(val);
            }
            p = eg;
            if p >= win_end {
                break;
            }
        }
    };
    let window = if win_len <= STACK_KNOTS {
        let mut buf = [0.0; STACK_KNOTS];
        fill(buf.get_mut(..win_len)?);
        KnotWindow::Stack(buf, win_len)
    } else {
        let mut v = vec![0.0; win_len];
        fill(&mut v);
        KnotWindow::Heap(v)
    };
    Some((k, window))
}

/// De Boor on `degree + 1` active homogeneous control points in `d` using knot window
/// `win = U[k - degree + 1 ..= k + degree]`.
fn de_boor_in_place(win: &[f64], degree: usize, d: &mut [[f64; 4]], t: f64) -> Option<[f64; 4]> {
    for r in 1..=degree {
        for j in (r..=degree).rev() {
            let a = *win.get(j - 1)?;
            let b = *win.get(j + degree - r)?;
            let alpha = if b - a > 0.0 { (t - a) / (b - a) } else { 0.0 };
            let p = *d.get(j - 1)?;
            let q = *d.get(j)?;
            let mut res = [0.0; 4];
            for ((out, pv), qv) in res.iter_mut().zip(p).zip(q) {
                *out = (1.0 - alpha) * pv + alpha * qv;
            }
            *d.get_mut(j)? = res;
        }
    }
    d.get(degree).copied()
}

/// Evaluates de Boor on `degree + 1` active homogeneous points fetched lazily by `ctrl(idx)`.
fn de_boor_lazy<F>(win: &[f64], degree: usize, k: usize, t: f64, mut ctrl: F) -> Option<[f64; 4]>
where
    F: FnMut(usize) -> Option<[f64; 4]>,
{
    let count = degree + 1;
    let first = k - degree;
    if count <= STACK_CTRL {
        let mut buf = [[0.0; 4]; STACK_CTRL];
        let slice = buf.get_mut(..count)?;
        for (j, slot) in slice.iter_mut().enumerate() {
            *slot = ctrl(first + j)?;
        }
        de_boor_in_place(win, degree, slice, t)
    } else {
        let mut buf = Vec::with_capacity(count);
        for j in 0..count {
            buf.push(ctrl(first + j)?);
        }
        de_boor_in_place(win, degree, &mut buf, t)
    }
}

fn from_homogeneous(h: [f64; 4]) -> Option<P3> {
    (h[3].abs() > 1e-300).then(|| [h[0] / h[3], h[1] / h[3], h[2] / h[3]]).filter(|p| p.iter().all(|x| x.is_finite()))
}

fn homogeneous(p: P3, w: f64) -> [f64; 4] {
    [p[0] * w, p[1] * w, p[2] * w, w]
}

impl BSplineCurve {
    /// Parameter range: from knot `degree` to knot `n` of the expanded knot vector.
    pub fn domain(&self) -> Option<(f64, f64)> {
        validate_knots(&self.knots, &self.multiplicities, self.points.len(), self.degree)?;
        domain_ends(&self.knots, &self.multiplicities, self.degree, self.points.len())
    }
    pub fn point(&self, t: f64) -> Option<P3> {
        if let Some(w) = &self.weights
            && w.len() != self.points.len()
        {
            return None;
        }
        let (k, win) = span_and_window(&self.knots, &self.multiplicities, self.degree, self.points.len(), t)?;
        let h = de_boor_lazy(win.as_slice(), self.degree, k, t, |idx| {
            let p = *self.points.get(idx)?;
            let w = match &self.weights {
                Some(ws) => *ws.get(idx)?,
                None => 1.0,
            };
            Some(homogeneous(p, w))
        })?;
        from_homogeneous(h)
    }
}

impl BSplineSurface {
    pub fn point(&self, s: f64, t: f64) -> Option<P3> {
        let nu = self.points.len();
        let nv = self.points.first()?.len();
        // Validate every row and weight slice before evaluating only the active u-band.
        if self.points.iter().any(|row| row.len() != nv) {
            return None;
        }
        if let Some(ws) = &self.weights
            && (ws.len() < nu || ws.iter().take(nu).any(|row| row.len() != nv))
        {
            return None;
        }
        let (ku, uwin) = span_and_window(&self.u_knots, &self.u_multiplicities, self.u_degree, nu, s)?;
        let (kv, vwin) = span_and_window(&self.v_knots, &self.v_multiplicities, self.v_degree, nv, t)?;
        let v_slice = vwin.as_slice();
        let h = de_boor_lazy(uwin.as_slice(), self.u_degree, ku, s, |i| {
            let row = self.points.get(i)?;
            let wrow = match &self.weights {
                Some(ws) => Some(ws.get(i)?),
                None => None,
            };
            de_boor_lazy(v_slice, self.v_degree, kv, t, |j| {
                let p = *row.get(j)?;
                let w = match wrow {
                    Some(wr) => *wr.get(j)?,
                    None => 1.0,
                };
                Some(homogeneous(p, w))
            })
        })?;
        from_homogeneous(h)
    }
}

impl Curve {
    /// The point at parameter `t`.
    pub fn point(&self, t: f64) -> Option<P3> {
        self.point_at(t, 0)
    }

    fn point_at(&self, t: f64, depth: usize) -> Option<P3> {
        if depth > 16 || !t.is_finite() {
            return None;
        }
        let p = match self {
            Curve::Line { origin, direction, magnitude } => add(*origin, scale(*direction, t * magnitude)),
            Curve::Circle { position, radius } => position.at(radius * det::cos(t), radius * det::sin(t), 0.0),
            Curve::Ellipse { position, semi_axis_1, semi_axis_2 } => position.at(semi_axis_1 * det::cos(t), semi_axis_2 * det::sin(t), 0.0),
            Curve::Hyperbola { position, semi_axis, semi_imag_axis } => position.at(semi_axis * det::cosh(t), semi_imag_axis * det::sinh(t), 0.0),
            Curve::Parabola { position, focal_dist } => position.at(focal_dist * t * t, 2.0 * focal_dist * t, 0.0),
            Curve::BSpline(b) => b.point(t)?,
            Curve::Polyline(pts) => {
                if pts.len() < 2 || t < 0.0 || t > (pts.len() - 1) as f64 {
                    return None;
                }
                let i = (t.floor() as usize).min(pts.len() - 2);
                let (a, b) = (*pts.get(i)?, *pts.get(i + 1)?);
                add(a, scale(sub(b, a), t - i as f64))
            }
            Curve::Trimmed { basis, .. } => basis.point_at(t, depth + 1)?,
            Curve::SurfaceCurve { curve_3d, .. } => curve_3d.point_at(t, depth + 1)?,
            // Needs the basis curve's derivative; not evaluated yet.
            Curve::OffsetCurve3d { .. } => return None,
            Curve::Replica { parent, transform } => transform.point(parent.point_at(t, depth + 1)?),
        };
        p.iter().all(|x| x.is_finite()).then_some(p)
    }
}

impl Surface {
    /// The point at parameters `(u, v)`.
    pub fn point(&self, u: f64, v: f64) -> Option<P3> {
        self.point_at(u, v, 0)
    }

    /// The unit normal `∂S/∂u × ∂S/∂v` at `(u, v)`, by central differences.
    pub fn normal(&self, u: f64, v: f64) -> Option<P3> {
        self.normal_at(u, v, 0)
    }

    /// Whether wrapping `RECTANGULAR_TRIMMED_SURFACE` sense flags reverse the surface normal
    /// relative to its leaf basis's `(u, v)` parameterisation (`u_sense != v_sense` flips the
    /// sign of `∂S/∂u × ∂S/∂v`).
    fn senses_reversed(&self, depth: usize) -> Option<bool> {
        if depth > 16 {
            return None;
        }
        match self {
            Surface::RectangularTrimmed { basis, u_sense, v_sense, .. } => Some(basis.senses_reversed(depth + 1)? ^ (*u_sense != *v_sense)),
            Surface::Offset { basis, .. } => basis.senses_reversed(depth + 1),
            _ => Some(false),
        }
    }

    fn normal_at(&self, u: f64, v: f64, depth: usize) -> Option<P3> {
        let flipped = self.senses_reversed(depth)?;
        let h = 1e-6;
        let du = sub(self.point_at(u + h, v, depth)?, self.point_at(u - h, v, depth)?);
        let dv = sub(self.point_at(u, v + h, depth)?, self.point_at(u, v - h, depth)?);
        let n = cross(du, dv);
        let m = norm(n);
        (m > 1e-30 && m.is_finite()).then(|| scale(n, if flipped { -1.0 / m } else { 1.0 / m }))
    }

    fn point_at(&self, u: f64, v: f64, depth: usize) -> Option<P3> {
        if depth > 16 || !u.is_finite() || !v.is_finite() {
            return None;
        }
        let p = match self {
            Surface::Plane { position } => position.at(u, v, 0.0),
            Surface::Cylinder { position, radius } => position.at(radius * det::cos(u), radius * det::sin(u), v),
            Surface::Cone { position, radius, semi_angle } => {
                let r = radius + v * det::tan(*semi_angle);
                position.at(r * det::cos(u), r * det::sin(u), v)
            }
            Surface::Sphere { position, radius } => {
                position.at(radius * det::cos(v) * det::cos(u), radius * det::cos(v) * det::sin(u), radius * det::sin(v))
            }
            Surface::Torus { position, major_radius, minor_radius } | Surface::DegenerateTorus { position, major_radius, minor_radius, .. } => {
                let r = major_radius + minor_radius * det::cos(v);
                position.at(r * det::cos(u), r * det::sin(u), minor_radius * det::sin(v))
            }
            Surface::BSpline(b) => b.point(u, v)?,
            Surface::Revolution { profile, axis } => {
                // Rodrigues: the profile point turned by u about the axis.
                let q = sub(profile.point_at(v, depth + 1)?, axis.origin);
                let k = axis.direction;
                let (s, c) = det::sin_cos(u);
                add(axis.origin, add(add(scale(q, c), scale(cross(k, q), s)), scale(k, dot(k, q) * (1.0 - c))))
            }
            Surface::Extrusion { profile, direction, magnitude } => add(profile.point_at(u, depth + 1)?, scale(*direction, v * magnitude)),
            Surface::Offset { basis, distance, .. } => add(basis.point_at(u, v, depth + 1)?, scale(basis.normal_at(u, v, depth + 1)?, *distance)),
            Surface::RectangularTrimmed { basis, .. } => basis.point_at(u, v, depth + 1)?,
        };
        p.iter().all(|x| x.is_finite()).then_some(p)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use crate::geom::{CurveForm, KnotSpec, Logical, SurfaceForm};

    fn ref_expanded(knots: &[f64], mults: &[usize], points: usize, degree: usize) -> Option<Vec<f64>> {
        if knots.len() != mults.len() || degree >= points {
            return None;
        }
        let total = mults.iter().try_fold(0usize, |a, m| a.checked_add(*m))?;
        if total != points.checked_add(degree)?.checked_add(1)? {
            return None;
        }
        let mut v = Vec::with_capacity(total);
        for (k, m) in knots.iter().zip(mults) {
            v.extend(std::iter::repeat_n(*k, *m));
        }
        Some(v)
    }

    fn ref_de_boor(u: &[f64], degree: usize, ctrl: &[[f64; 4]], t: f64) -> Option<[f64; 4]> {
        let lo = *u.get(degree)?;
        let hi = *u.get(ctrl.len())?;
        if !(t >= lo - 1e-12 * (1.0 + lo.abs()) && t <= hi + 1e-12 * (1.0 + hi.abs())) {
            return None;
        }
        let mut k = degree;
        while k + 1 < ctrl.len() && *u.get(k + 1)? <= t {
            k += 1;
        }
        let mut d: Vec<[f64; 4]> = (0..=degree).map(|j| ctrl.get(j + k - degree).copied()).collect::<Option<_>>()?;
        for r in 1..=degree {
            for j in (r..=degree).rev() {
                let i = j + k - degree;
                let a = *u.get(i)?;
                let b = *u.get(i + 1 + degree - r)?;
                let alpha = if b - a > 0.0 { (t - a) / (b - a) } else { 0.0 };
                let p = *d.get(j - 1)?;
                let q = *d.get(j)?;
                let mut out = [0.0; 4];
                for ((out, pv), qv) in out.iter_mut().zip(p).zip(q) {
                    *out = (1.0 - alpha) * pv + alpha * qv;
                }
                *d.get_mut(j)? = out;
            }
        }
        d.get(degree).copied()
    }

    #[test]
    fn bspline_curve_and_surface_match_reference_bit_for_bit() {
        let curve = BSplineCurve {
            degree: 3,
            points: vec![[0.0, 0.0, 0.0], [1.0, 2.0, -0.5], [3.0, 1.5, 1.0], [4.0, -1.0, 2.0], [6.0, 0.5, 0.0], [7.0, 3.0, -1.0]],
            weights: Some(vec![1.0, 0.8, 1.3, 0.7, 1.1, 1.0]),
            knots: vec![-1.0, 0.25, 1.5, 3.0],
            multiplicities: vec![4, 1, 1, 4],
            form: CurveForm::Unspecified,
            closed: Logical::False,
            self_intersect: Logical::False,
            knot_spec: KnotSpec::Unspecified,
        };
        let u_ref = ref_expanded(&curve.knots, &curve.multiplicities, curve.points.len(), curve.degree).unwrap();
        assert_eq!(curve.domain(), Some((*u_ref.get(3).unwrap(), *u_ref.get(6).unwrap())));
        let ctrl: Vec<[f64; 4]> = curve.points.iter().zip(curve.weights.as_ref().unwrap()).map(|(p, w)| homogeneous(*p, *w)).collect();
        for step in 0..=40 {
            let t = -1.0 + 4.0 * (step as f64 / 40.0);
            let got = curve.point(t).unwrap();
            let want = from_homogeneous(ref_de_boor(&u_ref, curve.degree, &ctrl, t).unwrap()).unwrap();
            for (g, w) in got.iter().zip(want.iter()) {
                assert_eq!(g.to_bits(), w.to_bits(), "curve mismatch at t={t}");
            }
        }
        assert!(curve.point(-1.5).is_none());
        assert!(curve.point(3.5).is_none());

        let surf = BSplineSurface {
            u_degree: 2,
            v_degree: 3,
            points: (0..5).map(|i| (0..6).map(|j| [i as f64 * 1.2, j as f64 * 0.9, solidcore::math::det::sin((i * j) as f64)]).collect()).collect(),
            weights: Some((0..5).map(|i| (0..6).map(|j| 0.7 + 0.1 * ((i + j) % 5) as f64).collect()).collect()),
            u_knots: vec![0.0, 1.0, 2.5, 4.0],
            u_multiplicities: vec![3, 1, 1, 3],
            v_knots: vec![-2.0, -0.5, 0.5, 2.0],
            v_multiplicities: vec![4, 1, 1, 4],
            form: SurfaceForm::Unspecified,
            u_closed: Logical::False,
            v_closed: Logical::False,
            self_intersect: Logical::False,
            knot_spec: KnotSpec::Unspecified,
        };
        let uk = ref_expanded(&surf.u_knots, &surf.u_multiplicities, 5, 2).unwrap();
        let vk = ref_expanded(&surf.v_knots, &surf.v_multiplicities, 6, 3).unwrap();
        for iu in 0..=8 {
            let s = 4.0 * (iu as f64 / 8.0);
            for iv in 0..=8 {
                let t = -2.0 + 4.0 * (iv as f64 / 8.0);
                let got = surf.point(s, t).unwrap();
                let col: Vec<[f64; 4]> = surf
                    .points
                    .iter()
                    .zip(surf.weights.as_ref().unwrap())
                    .map(|(row, wrow)| {
                        let c: Vec<[f64; 4]> = row.iter().zip(wrow).map(|(p, w)| homogeneous(*p, *w)).collect();
                        ref_de_boor(&vk, 3, &c, t).unwrap()
                    })
                    .collect();
                let want = from_homogeneous(ref_de_boor(&uk, 2, &col, s).unwrap()).unwrap();
                for (g, w) in got.iter().zip(want.iter()) {
                    assert_eq!(g.to_bits(), w.to_bits(), "surface mismatch at ({s}, {t})");
                }
            }
        }
    }
}
