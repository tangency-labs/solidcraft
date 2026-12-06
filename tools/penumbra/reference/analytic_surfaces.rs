//! CPU f64 analytic reference intersections for simple CAD surfaces.
//! Ray direction is normalized on construction; t is signed physical distance.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3(pub f64, pub f64, pub f64);
impl Vec3 {
    fn finite(self) -> bool {
        self.0.is_finite() && self.1.is_finite() && self.2.is_finite()
    }
    fn max_abs(self) -> f64 {
        self.0.abs().max(self.1.abs()).max(self.2.abs())
    }
    fn div(self, n: f64) -> Self {
        Self(self.0 / n, self.1 / n, self.2 / n)
    }
    fn mul(self, n: f64) -> Self {
        Self(self.0 * n, self.1 * n, self.2 * n)
    }
    fn sub(self, b: Self) -> Self {
        Self(self.0 - b.0, self.1 - b.1, self.2 - b.2)
    }
    fn dot(self, b: Self) -> f64 {
        self.0.mul_add(b.0, self.1.mul_add(b.1, self.2 * b.2))
    }
    fn cross(self, b: Self) -> Self {
        Self(
            dop(self.1, b.2, self.2, b.1),
            dop(self.2, b.0, self.0, b.2),
            dop(self.0, b.1, self.1, b.0),
        )
    }
    fn length(self) -> f64 {
        self.0.hypot(self.1).hypot(self.2)
    }
    fn normalized(self) -> Result<Self, Error> {
        if !self.finite() || self.max_abs() == 0.0 {
            return Err(Error::BadInput);
        }
        let scaled = self.div(self.max_abs());
        Ok(scaled.div(scaled.length()))
    }
}
// Compensated a*b-c*d: useful for close radial discriminants and cross products.
fn dop(a: f64, b: f64, c: f64, d: f64) -> f64 {
    let product = c * d;
    a.mul_add(b, -product) + (-c).mul_add(d, product)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    BadInput,
    NumericRange,
}
#[derive(Clone, Copy, Debug)]
pub struct Ray {
    origin: Vec3,
    unit: Vec3,
}
impl Ray {
    pub fn new(origin: Vec3, direction: Vec3) -> Result<Self, Error> {
        if !origin.finite() {
            return Err(Error::BadInput);
        }
        Ok(Self {
            origin,
            unit: direction.normalized()?,
        })
    }
    pub fn point(self, t: f64) -> Vec3 {
        Vec3(
            self.unit.0.mul_add(t, self.origin.0),
            self.unit.1.mul_add(t, self.origin.1),
            self.unit.2.mul_add(t, self.origin.2),
        )
    }
}
/// Inclusive ray interval; negative values are allowed for line diagnostics.
#[derive(Clone, Copy, Debug)]
pub struct Span {
    min: f64,
    max: f64,
}
impl Span {
    pub fn new(min: f64, max: f64) -> Result<Self, Error> {
        if min.is_nan()
            || max.is_nan()
            || min > max
            || min == f64::INFINITY
            || max == f64::NEG_INFINITY
        {
            return Err(Error::BadInput);
        }
        Ok(Self { min, max })
    }
    fn contains(self, v: f64) -> bool {
        v.is_finite() && v >= self.min && v <= self.max
    }
}
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Face {
    Plane,
    Sphere,
    CylinderBottom,
    CylinderTop,
    CylinderSide,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub t: f64,
    pub position: Vec3,
    pub normal: Vec3,
    pub face: Face,
}
fn push(
    out: &mut Vec<Hit>,
    ray: Ray,
    span: Span,
    t: f64,
    normal: Vec3,
    face: Face,
) -> Result<(), Error> {
    if !t.is_finite() {
        return Err(Error::NumericRange);
    }
    if span.contains(t) {
        let p = ray.point(t);
        if !p.finite() || !normal.finite() {
            return Err(Error::NumericRange);
        }
        out.push(Hit {
            t,
            position: p,
            normal,
            face,
        });
    }
    Ok(())
}
fn relative(a: Vec3, b: Vec3) -> Result<Vec3, Error> {
    let q = a.sub(b);
    if q.finite() {
        Ok(q)
    } else {
        Err(Error::NumericRange)
    }
}
fn checked(v: f64) -> Result<f64, Error> {
    if v.is_finite() {
        Ok(v)
    } else {
        Err(Error::NumericRange)
    }
}
fn axial(a: Vec3, unit: Vec3) -> Result<f64, Error> {
    let k = a.max_abs();
    if k == 0.0 {
        Ok(0.0)
    } else {
        checked(a.div(k).dot(unit) * k)
    }
}
// Intersections of a line with a sphere/circle; all quantities are scaled
// before taking squares. Using the transverse distance avoids catastrophic
// cancellation in dot(origin,d)^2-|origin|^2 for a far-away center.
fn radial_roots(unit: Vec3, q: Vec3, radius: f64) -> Result<Vec<f64>, Error> {
    let scale = q.max_abs().max(radius);
    let scaled = q.div(scale);
    let r = radius / scale;
    let r2 = r * r;
    if r2 == 0.0 {
        return Err(Error::NumericRange);
    }
    let b = scaled.dot(unit);
    let perpendicular = scaled.cross(unit);
    let p = perpendicular.length();
    let delta = dop(r, r, p, p);
    if delta < 0.0 {
        return Ok(Vec::new());
    }
    if delta == 0.0 {
        return Ok(vec![checked(-b * scale)?]);
    }
    let root = delta.sqrt();
    let large = -b - root.copysign(b);
    let magnitude = scaled.length();
    let c = dop(magnitude, magnitude, r, r);
    // Product-of-roots formula protects a small root near the ray origin.
    let small = if large == 0.0 { -b + root } else { c / large };
    let a = checked(large * scale)?;
    let b = checked(small * scale)?;
    if a == b {
        Err(Error::NumericRange)
    } else {
        Ok(vec![a.min(b), a.max(b)])
    }
}
fn place(q: Vec3, dir: Vec3, t: f64) -> Vec3 {
    Vec3(
        dir.0.mul_add(t, q.0),
        dir.1.mul_add(t, q.1),
        dir.2.mul_add(t, q.2),
    )
}

#[derive(Clone, Copy, Debug)]
pub struct Plane {
    point: Vec3,
    normal: Vec3,
    trim: Option<(Vec3, Vec3, f64, f64)>,
}
impl Plane {
    pub fn new(point: Vec3, normal: Vec3) -> Result<Self, Error> {
        if !point.finite() {
            return Err(Error::BadInput);
        }
        Ok(Self {
            point,
            normal: normal.normalized()?,
            trim: None,
        })
    }
    /// Rectangular trim with positive half sizes and a nonparallel in-plane hint.
    pub fn rectangular(
        point: Vec3,
        normal: Vec3,
        u_hint: Vec3,
        half_u: f64,
        half_v: f64,
    ) -> Result<Self, Error> {
        let mut plane = Self::new(point, normal)?;
        positive(half_u)?;
        positive(half_v)?;
        let v = plane.normal.cross(u_hint.normalized()?).normalized()?;
        let u = v.cross(plane.normal).normalized()?;
        plane.trim = Some((u, v, half_u, half_v));
        Ok(plane)
    }
    /// Parallel and coplanar rays yield no discrete intersection.
    pub fn intersect(self, ray: Ray, span: Span) -> Result<Vec<Hit>, Error> {
        let d = ray.unit.dot(self.normal);
        if d == 0.0 {
            return Ok(Vec::new());
        }
        let q = relative(ray.origin, self.point)?;
        let t = checked(-axial(q, self.normal)? / d)?;
        let mut out = Vec::new();
        if !span.contains(t) {
            return Ok(out);
        }
        if let Some((u, v, hu, hv)) = self.trim {
            let at = place(q, ray.unit, t);
            if axial(at, u)?.abs() > hu || axial(at, v)?.abs() > hv {
                return Ok(out);
            }
        }
        push(&mut out, ray, span, t, self.normal, Face::Plane)?;
        Ok(out)
    }
}
fn positive(v: f64) -> Result<(), Error> {
    if v.is_finite() && v > 0.0 {
        Ok(())
    } else {
        Err(Error::BadInput)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Sphere {
    center: Vec3,
    radius: f64,
}
impl Sphere {
    pub fn new(center: Vec3, radius: f64) -> Result<Self, Error> {
        if !center.finite() {
            return Err(Error::BadInput);
        }
        positive(radius)?;
        Ok(Self { center, radius })
    }
    pub fn intersect(self, ray: Ray, span: Span) -> Result<Vec<Hit>, Error> {
        let q = relative(ray.origin, self.center)?;
        let mut out = Vec::new();
        for t in radial_roots(ray.unit, q, self.radius)? {
            if span.contains(t) {
                let n = place(q, ray.unit, t)
                    .normalized()
                    .map_err(|_| Error::NumericRange)?;
                push(&mut out, ray, span, t, n, Face::Sphere)?;
            }
        }
        Ok(out)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Cylinder {
    base: Vec3,
    axis: Vec3,
    radius: f64,
    height: f64,
    capped: bool,
}
impl Cylinder {
    pub fn new(
        base: Vec3,
        axis: Vec3,
        radius: f64,
        height: f64,
        capped: bool,
    ) -> Result<Self, Error> {
        if !base.finite() {
            return Err(Error::BadInput);
        }
        positive(radius)?;
        positive(height)?;
        Ok(Self {
            base,
            axis: axis.normalized()?,
            radius,
            height,
            capped,
        })
    }
    pub fn intersect(self, ray: Ray, span: Span) -> Result<Vec<Hit>, Error> {
        let q = relative(ray.origin, self.base)?;
        let dz = ray.unit.dot(self.axis);
        let z = axial(q, self.axis)?;
        // The cross product rotates the perpendicular plane without an unstable
        // subtraction of nearly parallel axial vectors.
        let rho = q.cross(self.axis);
        if !rho.finite() {
            return Err(Error::NumericRange);
        }
        let slope = ray.unit.cross(self.axis);
        let rate = slope.length();
        let mut out = Vec::new();
        if rate > 0.0 {
            let cross_dir = slope.normalized()?;
            for distance in radial_roots(cross_dir, rho, self.radius)? {
                let t = checked(distance / rate)?;
                let h = checked(dz.mul_add(t, z))?;
                if h >= 0.0 && h <= self.height && span.contains(t) {
                    let radial = self.axis.cross(place(rho, slope, t));
                    let n = radial.normalized().map_err(|_| Error::NumericRange)?;
                    push(&mut out, ray, span, t, n, Face::CylinderSide)?;
                }
            }
        }
        if self.capped && dz != 0.0 {
            for (cap, n, face) in [
                (0.0, self.axis.mul(-1.0), Face::CylinderBottom),
                (self.height, self.axis, Face::CylinderTop),
            ] {
                let t = checked(checked(cap - z)? / dz)?;
                if span.contains(t) && place(rho, slope, t).length() <= self.radius {
                    push(&mut out, ray, span, t, n, face)?;
                }
            }
        }
        out.sort_by(|a, b| a.t.total_cmp(&b.t).then_with(|| a.face.cmp(&b.face)));
        // At an exactly coincident cap/side rim, return one boundary with the
        // cap normal. Distinct near-rim roots are not silently coalesced.
        out.dedup_by(|a, b| a.t == b.t);
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const O: Vec3 = Vec3(0., 0., 0.);
    const X: Vec3 = Vec3(1., 0., 0.);
    const Y: Vec3 = Vec3(0., 1., 0.);
    const Z: Vec3 = Vec3(0., 0., 1.);
    fn ray(p: Vec3, d: Vec3) -> Ray {
        Ray::new(p, d).unwrap()
    }
    fn forward() -> Span {
        Span::new(0., f64::INFINITY).unwrap()
    }
    fn round(a: f64, b: f64, e: f64) {
        assert!((a - b).abs() <= e, "{a} vs {b}, tolerance={e}");
    }
    #[test]
    fn rejects_invalid_and_unrepresentable_inputs() {
        assert!(Ray::new(O, O).is_err());
        assert!(Sphere::new(O, f64::INFINITY).is_err());
        assert!(Cylinder::new(O, Z, 1., -1., true).is_err());
        assert!(Span::new(f64::NAN, 1.).is_err());
        assert!(Plane::rectangular(O, Z, Z, 1., 1.).is_err());
        let s = Sphere::new(Vec3(-f64::MAX, 0., 0.), 1.).unwrap();
        assert_eq!(
            s.intersect(ray(Vec3(f64::MAX, 0., 0.), X), forward()),
            Err(Error::NumericRange)
        );
    }
    #[test]
    fn ray_distances_use_physical_units_even_for_extreme_direction_magnitudes() {
        for d in [f64::MAX, f64::from_bits(1)] {
            let r = ray(O, Vec3(d, d, 0.));
            round(r.point(1.).length(), 1., 1e-14);
        }
    }
    #[test]
    fn plane_uses_closed_rectangle_and_has_no_coplanar_discrete_hit() {
        let p = Plane::rectangular(O, Z, X, 2., 1.).unwrap();
        assert!(p.intersect(ray(O, X), forward()).unwrap().is_empty());
        assert!(
            p.intersect(ray(Vec3(0., 1.001, 2.), Z.mul(-1.)), forward())
                .unwrap()
                .is_empty()
        );
        let h = p
            .intersect(ray(Vec3(2., 1., 2.), Z.mul(-2.)), forward())
            .unwrap();
        assert_eq!(
            h,
            [Hit {
                t: 2.,
                position: Vec3(2., 1., 0.),
                normal: Z,
                face: Face::Plane
            }]
        );
    }
    #[test]
    fn sphere_two_roots_sorted_and_outward_normals() {
        let s = Sphere::new(O, 2.).unwrap();
        let hits = s.intersect(ray(Vec3(-3., 0., 0.), X), forward()).unwrap();
        assert_eq!(hits.len(), 2);
        round(hits[0].t, 1., 1e-15);
        assert_eq!(hits[0].normal, X.mul(-1.));
        round(hits[1].t, 5., 1e-15);
        assert_eq!(hits[1].normal, X);
    }
    #[test]
    fn sphere_inside_and_filtered_exit() {
        let s = Sphere::new(O, 1.).unwrap();
        let hits = s.intersect(ray(O, X), forward()).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].t, 1.);
        assert!(
            s.intersect(ray(O, X), Span::new(0., 0.9).unwrap())
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn sphere_tangent_and_just_outside_are_not_confused() {
        let s = Sphere::new(O, 1.).unwrap();
        let hits = s.intersect(ray(Vec3(-2., 1., 0.), X), forward()).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].t, 2.);
        assert_eq!(hits[0].normal, Y);
        let y = f64::from_bits(1.0_f64.to_bits() + 1);
        assert!(
            s.intersect(ray(Vec3(-2., y, 0.), X), forward())
                .unwrap()
                .is_empty()
        );
    }
    #[test]
    fn far_center_sphere_preserves_distinct_roots() {
        let s = Sphere::new(Vec3(1e8, 0., 0.), 1.).unwrap();
        let h = s.intersect(ray(O, X), forward()).unwrap();
        assert_eq!(h.len(), 2);
        round(h[0].t, 1e8 - 1., 2e-8);
        round(h[1].t, 1e8 + 1., 2e-8);
        assert_eq!(h[0].normal, X.mul(-1.));
        assert_eq!(h[1].normal, X);
    }
    #[test]
    fn finite_cylinder_excludes_surface_beyond_axial_trim() {
        let c = Cylinder::new(O, Z, 1., 2., true).unwrap();
        assert!(
            c.intersect(ray(Vec3(-3., 0., 2.001), X), forward())
                .unwrap()
                .is_empty()
        );
        let h = c.intersect(ray(Vec3(-3., 0., 1.), X), forward()).unwrap();
        assert_eq!(h.len(), 2);
        round(h[0].t, 2., 2e-15);
        round(h[1].t, 4., 2e-15);
        assert_eq!(h[0].normal, X.mul(-1.));
        assert_eq!(h[1].normal, X);
    }
    #[test]
    fn oblique_axis_cylinder_caps_and_inside_out() {
        let c = Cylinder::new(O, Vec3(0., 1., 1.), 1., 2., true).unwrap();
        let d = Vec3(0., 1., 1.).normalized().unwrap();
        let h = c.intersect(ray(d.mul(-1.), d), forward()).unwrap();
        assert_eq!(h.len(), 2);
        round(h[0].t, 1., 2e-15);
        round(h[1].t, 3., 2e-15);
        assert_eq!(
            (h[0].face, h[1].face),
            (Face::CylinderBottom, Face::CylinderTop)
        );
        let h = c.intersect(ray(d.mul(0.5), X), forward()).unwrap();
        assert_eq!(h.len(), 1);
        round(h[0].t, 1., 2e-15);
        assert_eq!(h[0].face, Face::CylinderSide);
    }
    #[test]
    fn uncapped_cylinder_and_cap_radial_trim() {
        let open = Cylinder::new(O, Z, 1., 2., false).unwrap();
        assert!(
            open.intersect(ray(Vec3(0., 0., -1.), Z), forward())
                .unwrap()
                .is_empty()
        );
        let closed = Cylinder::new(O, Z, 1., 2., true).unwrap();
        assert!(
            closed
                .intersect(ray(Vec3(1.001, 0., -1.), Z), forward())
                .unwrap()
                .is_empty()
        );
        let h = closed
            .intersect(ray(Vec3(1., 0., -1.), Z), forward())
            .unwrap();
        assert_eq!(h.len(), 2);
        assert_eq!((h[0].t, h[1].t), (1., 3.));
    }
}
