//! Points on STEP curves and surfaces, in STEP's own parameterisation (ISO 10303-42), so tests
//! and the topology reader can check that vertices lie on their curves. `None` for a parameter
//! the geometry is not defined at, or for geometry too inconsistent to evaluate.

use crate::geom::{BSplineCurve, BSplineSurface, Curve, P3, Surface, add, cross, dot, norm, scale, sub};
use solidcore::math::det;

/// Every knot repeated by its multiplicity, for `points` control points of degree `degree`:
/// `None` unless there are more points than the degree and the multiplicities add up to
/// `points + degree + 1`. Both are read from the file, so this is checked before anything is
/// built: the knots are then at most twice the points, which are already in memory.
fn expanded(knots: &[f64], mults: &[usize], points: usize, degree: usize) -> Option<Vec<f64>> {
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

/// Index `i` of the knot span `[U[i], U[i+1])` holding `t`, with `degree <= i < n` for `n`
/// control points (the last span takes the domain's upper end).
fn span(u: &[f64], degree: usize, n: usize, t: f64) -> Option<usize> {
    let lo = *u.get(degree)?;
    let hi = *u.get(n)?;
    if !(t >= lo - 1e-12 * (1.0 + lo.abs()) && t <= hi + 1e-12 * (1.0 + hi.abs())) {
        return None;
    }
    let mut i = degree;
    while i + 1 < n && *u.get(i + 1)? <= t {
        i += 1;
    }
    Some(i)
}

/// De Boor on homogeneous points `[x·w, y·w, z·w, w]`.
fn de_boor(u: &[f64], degree: usize, ctrl: &[[f64; 4]], t: f64) -> Option<[f64; 4]> {
    let k = span(u, degree, ctrl.len(), t)?;
    let mut d: Vec<[f64; 4]> = (0..=degree).map(|j| ctrl.get(j + k - degree).copied()).collect::<Option<_>>()?;
    for r in 1..=degree {
        for j in (r..=degree).rev() {
            let i = j + k - degree;
            let a = *u.get(i)?;
            let b = *u.get(i + 1 + degree - r)?;
            let alpha = if b - a > 0.0 { (t - a) / (b - a) } else { 0.0 };
            let p = *d.get(j - 1)?;
            let q = *d.get(j)?;
            let mut r = [0.0; 4];
            for ((r, p), q) in r.iter_mut().zip(p).zip(q) {
                *r = (1.0 - alpha) * p + alpha * q;
            }
            *d.get_mut(j)? = r;
        }
    }
    d.get(degree).copied()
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
        let u = expanded(&self.knots, &self.multiplicities, self.points.len(), self.degree)?;
        Some((*u.get(self.degree)?, *u.get(self.points.len())?))
    }
    pub fn point(&self, t: f64) -> Option<P3> {
        let u = expanded(&self.knots, &self.multiplicities, self.points.len(), self.degree)?;
        let ctrl: Vec<[f64; 4]> = match &self.weights {
            Some(w) if w.len() == self.points.len() => self.points.iter().zip(w).map(|(p, w)| homogeneous(*p, *w)).collect(),
            Some(_) => return None,
            None => self.points.iter().map(|p| homogeneous(*p, 1.0)).collect(),
        };
        from_homogeneous(de_boor(&u, self.degree, &ctrl, t)?)
    }
}

impl BSplineSurface {
    pub fn point(&self, s: f64, t: f64) -> Option<P3> {
        let nu = self.points.len();
        let nv = self.points.first()?.len();
        let uk = expanded(&self.u_knots, &self.u_multiplicities, nu, self.u_degree)?;
        let vk = expanded(&self.v_knots, &self.v_multiplicities, nv, self.v_degree)?;
        // Each u row evaluated along v, then the column of results along u.
        let mut column = Vec::with_capacity(nu);
        for (i, row) in self.points.iter().enumerate() {
            if row.len() != nv {
                return None;
            }
            let ctrl: Vec<[f64; 4]> = match &self.weights {
                Some(w) => {
                    let w = w.get(i).filter(|w| w.len() == nv)?;
                    row.iter().zip(w).map(|(p, w)| homogeneous(*p, *w)).collect()
                }
                None => row.iter().map(|p| homogeneous(*p, 1.0)).collect(),
            };
            column.push(de_boor(&vk, self.v_degree, &ctrl, t)?);
        }
        from_homogeneous(de_boor(&uk, self.u_degree, &column, s)?)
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
