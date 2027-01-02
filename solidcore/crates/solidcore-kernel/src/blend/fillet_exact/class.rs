//! The exact class of a round from its supports: the quadric of each face, the spine of the
//! ball's centre, and the implicit surface of the round. The surface layer names it.

use crate::error::blend::BlendFailure;
use crate::error::{Result, SolidError};
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::{det, Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::knots::Side;
use crate::surface::cone::Cone;
use crate::surface::sphere::Sphere;
use crate::surface::surface::p2::PLANE_TYPE;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::torus::Torus;

/// The operation this module's failures name.
pub const OP: &str = "blend::fillet_exact";

/// `SmBlendQuadric::Kind`: the natural quadric a surface lies on, or an offset of a
/// cylinder or sphere by its radius collapsed onto its axis (a line) or centre (a point).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuadricKind {
    /// `SM_BQ_NONE`: no natural quadric.
    #[default]
    None,
    /// `SM_BQ_PLANE`.
    Plane,
    /// `SM_BQ_SPHERE`.
    Sphere,
    /// `SM_BQ_CYLINDER` (circular).
    Cylinder,
    /// `SM_BQ_CONE` (circular).
    Cone,
    /// `SM_BQ_LINE`: a cylinder moved in by its radius.
    Line,
    /// `SM_BQ_POINT`: a sphere moved in by its radius.
    Point,
    /// Not in the fork (solidcore #2403): a torus, its tube of
    /// radius [`BlendQuadric::tube`] about the circle of radius [`BlendQuadric::radius`] about
    /// the axis. No class of its own: it is read so that its offset by its tube radius is
    /// known as [`QuadricKind::Circle`].
    Torus,
    /// Not in the fork (solidcore #2403): a torus moved in by its tube radius, the circle its
    /// tube is centred on.
    Circle,
}

/// `SmBlendQuadric`: a surface as the natural quadric it lies on, with the surface's own
/// normal.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlendQuadric {
    /// `m_eKind`.
    pub kind: QuadricKind,
    /// `m_sPoint`: plane, a point on it; sphere, point: the centre; cylinder, line: a point
    /// of the axis; cone: the apex; torus, circle: the centre.
    pub point: Point3,
    /// `m_sDir`: plane: the surface's unit normal; cylinder, line: the unit axis; cone: the
    /// unit axis from the apex into the nappe the surface is on; torus, circle: the unit axis.
    pub dir: Vec3,
    /// `m_dRadius`: sphere, cylinder: the radius; torus, circle: the radius of the circle the
    /// tube is centred on.
    pub radius: f64,
    /// `m_dAngle`: cone: the half-angle in radians, in `(0, pi/2)`.
    pub angle: f64,
    /// `m_dSide`: sphere, cylinder, cone: `+1` when the surface's normal points away from the
    /// centre or axis, `-1` when toward it; torus: from the circle its tube is centred on.
    pub side: f64,
    /// Not in the fork (solidcore #2403): torus, the tube's radius.
    pub tube: f64,
    /// Not in the fork (solidcraft#39425): cone: the point of its axis level with the point it was
    /// read at, and its radius there (below 0 past the apex, for an offset). A cone of half-angle
    /// `a` has its apex `r / tan a` from where it is `r` wide: 2.3e10 mm for a rod of radius 25
    /// leaning 1.1e-9, whose coordinates hold 4e-6 mm at best. Where the cone is read near a
    /// station, it is read from here. `None` for the other kinds and for a cone read from its apex:
    /// one given by it, and every cone of a real taper ([`narrow_or_far`]), whose rounds keep the
    /// last digits they had. Read from its level such a wall differs in the last digits only, but the
    /// curve two of its rounds meet in is traced with other stations, and what builds on that curve
    /// can change with them.
    pub level: Option<(Point3, f64)>,
}

impl Default for BlendQuadric {
    fn default() -> Self {
        Self {
            kind: QuadricKind::None,
            point: Point3::ZERO,
            dir: Vec3::ZERO,
            radius: 0.0,
            angle: 0.0,
            side: 1.0,
            tube: 0.0,
            level: None,
        }
    }
}

/// `sm_Across`: the component of `v` square to the unit `dir`.
pub fn across(v: Vec3, dir: Vec3) -> Vec3 {
    v - dir * v.dot(dir)
}

/// `SM_CAST_PTR(SmBSplineSurface, pSurface)`: the B-spline part of the kinds derived from
/// `SmBSplineSurface`, `None` for the others.
fn bspline_part<'a>(k: &Kernel, surface: &'a Surface) -> Result<Option<&'a BSplineSurface>> {
    Ok(match surface.kind_with_nurb(k)? {
        SurfaceKind::BSpline(b) => Some(b),
        SurfaceKind::Plane(p) => Some(p.base()),
        SurfaceKind::SurfOfRevolution(r) => Some(r.base()),
        SurfaceKind::SurfOfExtrusion(r) => Some(r.base()),
        SurfaceKind::Cone(c) => Some(c.rev().base()),
        SurfaceKind::Sphere(s) => Some(s.base().base()),
        SurfaceKind::Torus(s) => Some(s.base().base()),
        // (the fork's SmProceduralBlend is an SmBSplineSurface: its net)
        SurfaceKind::ProceduralBlend(pb) => Some(pb.net()),
        // (the fork's SmBallPatch is an SmBSplineSurface too: its net)
        SurfaceKind::BallPatch(pb) => Some(pb.net()),
        _ => None,
    })
}

/// `pSurface->EvaluatePoint(crUV)` and `EvaluateNormal(crUV, TRUE, TRUE)`.
pub fn point_and_normal(k: &Kernel, surface: &Surface, uv: Point2) -> Result<(Point3, Vec3)> {
    let p = surface.evaluate_point(k, uv)?;
    let n = surface.evaluate_normal(k, uv, Side::Left, Side::Left)?;
    Ok((p, n))
}

/// The cone's data (`GetZAxis`, `GetRadius(0)`, `GetRadius(1)`, `IsCylinder`,
/// `GetOrigin`).
struct ConeData {
    z: Vec3,
    r0: f64,
    r1: f64,
    cylinder: bool,
    origin: Point3,
}

impl ConeData {
    fn of(c: &Cone) -> Self {
        let frame = c.canonical().origin;
        Self {
            z: frame.z_axis(),
            r0: c.radius(0.0),
            r1: c.radius(1.0),
            cylinder: c.is_cylinder(),
            origin: frame.origin(),
        }
    }
}

/// A torus's data (its placement's origin and Z axis, its major and minor radii).
struct TorusData {
    origin: Point3,
    axis: Vec3,
    major: f64,
    minor: f64,
}

impl TorusData {
    fn of(t: &Torus) -> Self {
        let frame = t.base.position;
        Self {
            origin: frame.origin(),
            axis: frame.z_axis(),
            major: t.major_radius,
            minor: t.minor_radius,
        }
    }
}

/// `sm_QuadricOfSurface`: the natural quadric of an analytic surface (not an offset
/// surface), oriented by its normal at `uv`, or [`QuadricKind::None`]; a torus as well
/// (solidcore #2403).
fn quadric_of_surface(k: &Kernel, surface: &Surface, uv: Point2, tol: f64) -> Result<BlendQuadric> {
    let mut q = BlendQuadric::default();

    let (p, n) = point_and_normal(k, surface, uv)?;

    let Some(bss) = bspline_part(k, surface)? else {
        return Ok(q);
    };
    // (the recognisers' corner points come from the virtual EvaluatePoint: a procedural
    // blend's definition)
    let this = matches!(surface.kind(), SurfaceKind::ProceduralBlend(_)).then_some(surface);

    // the analytic kinds, or a B-spline that is one (a plane, a cone or cylinder, a sphere)
    let mut cone = match surface.kind() {
        SurfaceKind::Cone(c) => Some(ConeData::of(c)),
        _ => None,
    };
    let mut sphere = match surface.kind() {
        SurfaceKind::Sphere(s) => Some((s.base().position().origin(), s.radius())),
        _ => None,
    };
    // Not in the fork (solidcore #2403): a torus is read too, as the last kind (it has no
    // class of its own; see `QuadricKind::Torus`)
    let mut torus = match surface.kind() {
        SurfaceKind::Torus(t) => Some(TorusData::of(t)),
        _ => None,
    };
    let mut plane = surface.type_code() == PLANE_TYPE;
    if !plane && cone.is_none() && sphere.is_none() && torus.is_none() {
        if surface.is_planar(k, tol)?.is_planar {
            plane = true;
        } else if let Some(c) = Cone::is_nurb_surface_cone_on(k, bss, 1.0, this)? {
            cone = Some(ConeData::of(&c));
        } else {
            match Sphere::is_nurb_surface_sphere_on(k, bss, 1.0, this) {
                Ok(Some(s)) => sphere = Some((s.base().position().origin(), s.radius())),
                Err(e)
                    if matches!(
                        e,
                        SolidError::Unported { .. }
                            | SolidError::Cancelled { .. }
                            | SolidError::OutOfFuel { .. }
                    ) || e.is_not_certified() =>
                {
                    return Err(e)
                }
                // no sphere, or TRUE without a sphere (its SER statuses)
                Ok(None) | Err(_) => {}
            }
            if sphere.is_none() {
                match Torus::is_nurb_surface_torus(k, bss, 1.0) {
                    Ok(Some(t)) => torus = Some(TorusData::of(&t)),
                    Err(e)
                        if matches!(
                            e,
                            SolidError::Unported { .. }
                                | SolidError::Cancelled { .. }
                                | SolidError::OutOfFuel { .. }
                        ) || e.is_not_certified() =>
                    {
                        return Err(e)
                    }
                    // no torus, or TRUE without a torus (its SER statuses)
                    Ok(None) | Err(_) => {}
                }
            }
        }
    }

    if plane {
        q.kind = QuadricKind::Plane;
        q.point = p;
        q.dir = n;
    } else if let Some(c) = cone {
        // Rad(v) = R0 + tan(semi-angle) v about the axis through the origin along z
        let z = c.z.unitize()?;
        let r0 = c.r0;
        let tan_b = c.r1 - r0;
        if c.cylinder {
            q.kind = QuadricKind::Cylinder;
            q.point = c.origin;
            q.dir = z;
            q.radius = r0.abs();
        } else {
            q.kind = QuadricKind::Cone;
            q.point = c.origin + z * (-r0 / tan_b);
            q.dir = if tan_b > 0.0 { z } else { -z };
            q.angle = det::atan(tan_b.abs());
            // from the cone's own frame, not back from an apex too far to be read from
            let up = (p - c.origin).dot(z);
            let wide = (r0 + tan_b * up).abs();
            if narrow_or_far(wide, q.angle, tol) {
                q.level = Some((c.origin + z * up, wide));
            }
        }
        // the nappe the surface point is on
        if q.kind == QuadricKind::Cone && (p - q.point).dot(q.dir) < 0.0 {
            q.dir = -q.dir;
        }
        let out = q.normal(p);
        q.side = if out.dot(n) >= 0.0 { 1.0 } else { -1.0 };
    } else if let Some((origin, radius)) = sphere {
        q.kind = QuadricKind::Sphere;
        q.point = origin;
        q.radius = radius;
        q.side = if (p - q.point).dot(n) >= 0.0 {
            1.0
        } else {
            -1.0
        };
    } else if let Some(t) = torus {
        q.kind = QuadricKind::Torus;
        q.point = t.origin;
        q.dir = t.axis.unitize()?;
        q.radius = t.major;
        q.tube = t.minor;
        // (solidcore #3650) a station past the face's edge (on the extension a trace makes)
        // is judged at the face's own point nearest it in its domain: a B-spline evaluated
        // past its domain leaves the torus, which holds only the face (its normal there was
        // 73 degrees off the torus's)
        let d = surface.natural_uv_domain_with_nurb(k)?;
        let inside = Point2::new(
            uv.x.max(d.min.x).min(d.max.x),
            uv.y.max(d.min.y).min(d.max.y),
        );
        let (p, n) = if inside == uv {
            (p, n)
        } else {
            point_and_normal(k, surface, inside)?
        };
        q.side = if q.normal(p).dot(n) >= 0.0 { 1.0 } else { -1.0 };
        // a torus read off the surface that is not it is no torus: the torus is read only to
        // tell a round of the ball's radius, never an error of the kinds the fork reads
        if q.distance(p) > tol || q.normal(p).dot(n) < 1.0 - EFF_ZERO_SQRT {
            return Ok(BlendQuadric::default());
        }
        return Ok(q);
    } else {
        return Ok(q);
    }

    // what was read off the surface is the surface
    if q.distance(p) > tol || q.normal(p).dot(n) < 1.0 - EFF_ZERO_SQRT {
        return Err(SolidError::blend(
            OP,
            BlendFailure::QuadricReadbackMismatch {
                distance: q.distance(p),
                tolerance: tol,
                normal_dot: q.normal(p).dot(n),
                minimum_normal_dot: 1.0 - EFF_ZERO_SQRT,
            },
        ));
    }
    Ok(q)
}

impl BlendQuadric {
    /// `SmBlendQuadric::FromSurface`: the natural quadric `surface` lies on
    /// ([`QuadricKind::None`] if none), oriented by its normal at `uv`; an offset surface is
    /// its base's quadric moved by its offset there.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a surface of a quadric's kind that lies farther than `tol` from the
    /// quadric read off it at `uv`; those of the evaluations and recognisers.
    pub fn from_surface(k: &Kernel, surface: &Surface, uv: Point2, tol: f64) -> Result<Self> {
        Self::from_surface_at_depth(k, surface, uv, tol, 0)
    }

    fn from_surface_at_depth(
        k: &Kernel,
        surface: &Surface,
        uv: Point2,
        tol: f64,
        depth: usize,
    ) -> Result<Self> {
        let SurfaceKind::OffsetSurface(offset) = surface.kind() else {
            return quadric_of_surface(k, surface, uv, tol);
        };
        // bound (see the header): two levels of offset
        if depth >= 2 {
            return Ok(Self::default());
        }
        let base = offset.base_surface();
        let base_q = Self::from_surface_at_depth(k, base, uv, tol, depth + 1)?;
        if base_q.kind == QuadricKind::None {
            return Ok(Self::default());
        }

        // the offset there, along the base's normal at its foot (SolidCraft #19679: past a
        // periodic seam, `uv` wrapped as the offset wraps it)
        let (_, n) = point_and_normal(k, base, offset.evaluated_uv(k, uv)?)?;
        let dist = offset.signed_offset_along(k, uv, n)?;
        Ok(base_q.offset(dist, tol))
    }

    /// `SmBlendQuadric::Offset`: this quadric moved `dist` along its normal (a cylinder or
    /// sphere moved in by its radius, within `tol`, is its axis or its centre).
    #[must_use]
    pub fn offset(&self, dist: f64, tol: f64) -> Self {
        let mut o = *self;
        match self.kind {
            QuadricKind::Plane => {
                o.point = self.point + self.dir * dist;
            }
            QuadricKind::Sphere | QuadricKind::Cylinder => {
                o.radius = self.radius + self.side * dist;
                if o.radius.abs() <= tol {
                    o.kind = if self.kind == QuadricKind::Sphere {
                        QuadricKind::Point
                    } else {
                        QuadricKind::Line
                    };
                    o.radius = 0.0;
                } else if o.radius < 0.0 {
                    // moved in past its centre or axis: the same surface the other way round
                    o.radius = -o.radius;
                    o.side = -self.side;
                }
            }
            QuadricKind::Cone => {
                // the normal away from the axis is cos(a) radial - sin(a) d: the apex moves
                // back along d
                o.point = self.point - self.dir * (self.side * dist / det::sin(self.angle));
                // level with the same point of the axis, wider by the offset across the slope
                o.level = self
                    .level
                    .map(|(at, r)| (at, r + self.side * dist / det::cos(self.angle)));
            }
            // (solidcore #2403) a torus moved in by its tube radius is its tube's circle
            QuadricKind::Torus => {
                o.tube = self.tube + self.side * dist;
                if o.tube.abs() <= tol {
                    o.kind = QuadricKind::Circle;
                    o.tube = 0.0;
                } else if o.tube < 0.0 {
                    o.tube = -o.tube;
                    o.side = -self.side;
                }
            }
            // a collapsed line, point or circle moved off it is the cylinder, sphere or torus of
            // that radius about it, on the side the offset goes
            QuadricKind::Line if dist.abs() > tol => {
                o.kind = QuadricKind::Cylinder;
                o.radius = dist.abs();
                o.side = dist.signum();
            }
            QuadricKind::Point if dist.abs() > tol => {
                o.kind = QuadricKind::Sphere;
                o.radius = dist.abs();
                o.side = dist.signum();
            }
            QuadricKind::Circle if dist.abs() > tol => {
                o.kind = QuadricKind::Torus;
                o.tube = dist.abs();
                o.side = dist.signum();
            }
            QuadricKind::None | QuadricKind::Line | QuadricKind::Point | QuadricKind::Circle => {}
        }
        o
    }

    /// Not the fork's: the radius of this sphere or cylinder (a torus's tube radius) where a
    /// ball whose centre is `off` along its normal is wider than it: moved by `off` it passes
    /// its centre, its axis or its tube's circle by more than `tol`, where
    /// [`BlendQuadric::offset`] gives it back the other way round. `None` for the other kinds,
    /// for a ball on its outer side and for one no wider than it (one as wide collapses its
    /// offset: [`QuadricKind::Point`], [`QuadricKind::Line`], [`QuadricKind::Circle`]).
    #[must_use]
    pub fn narrower_than_a_ball(&self, off: f64, tol: f64) -> Option<f64> {
        match self.kind {
            QuadricKind::Sphere | QuadricKind::Cylinder if self.radius + self.side * off < -tol => {
                Some(self.radius)
            }
            QuadricKind::Torus if self.tube + self.side * off < -tol => Some(self.tube),
            _ => None,
        }
    }

    /// Not the fork (#2405, #19182): the foot of `m` on a plane, cylinder, sphere, cone or
    /// torus, the point
    /// of it nearest `m` (on a cylinder, along `m`'s radial line from the axis; on a sphere,
    /// along the line from its centre; on a torus, from its nearest tube centre; on a cone,
    /// on the line of the nappe in the half-plane through the axis and `m`, #17263); `None` for other kinds and for `m` on a cylinder's
    /// or cone's axis, at a sphere's centre, or on a torus's axis or tube-centre circle.
    #[must_use]
    pub fn foot(&self, m: Point3) -> Option<Point3> {
        match self.kind {
            QuadricKind::Plane => Some(m - self.dir * self.dir.dot(m - self.point)),
            QuadricKind::Cylinder => {
                let axis = self.point + self.dir * (m - self.point).dot(self.dir);
                let radial = (m - axis).unitize().ok()?;
                Some(axis + radial * self.radius)
            }
            QuadricKind::Sphere => {
                let radial = (m - self.point).unitize().ok()?;
                Some(self.point + radial * self.radius)
            }
            QuadricKind::Torus => {
                let radial = across(m - self.point, self.dir).unitize().ok()?;
                let centre = self.point + radial * self.radius;
                let tube = (m - centre).unitize().ok()?;
                Some(centre + tube * self.tube)
            }
            QuadricKind::Cone => {
                let (at, r) = self.level.unwrap_or((self.point, 0.0));
                let radial = across(m - at, self.dir).unitize().ok()?;
                let nappe = radial * det::sin(self.angle) + self.dir * det::cos(self.angle);
                let on = at + radial * r;
                Some(on + nappe * (m - on).dot(nappe))
            }
            QuadricKind::Line => Some(self.point + self.dir * (m - self.point).dot(self.dir)),
            QuadricKind::Point => Some(self.point),
            // the circle the tube is centred on, as a torus of tube radius 0
            QuadricKind::Circle => {
                let radial = across(m - self.point, self.dir).unitize().ok()?;
                Some(self.point + radial * self.radius)
            }
            QuadricKind::None => None,
        }
    }

    /// Torus, circle (solidcore #2403): the distance of `point` from the circle the tube is
    /// centred on.
    fn circle_distance(&self, point: Point3) -> f64 {
        let w = point - self.point;
        let along = w.dot(self.dir);
        let off = across(w, self.dir).length() - self.radius;
        (off * off + along * along).sqrt()
    }

    /// Torus, circle (solidcore #2403): the point of the circle the tube is centred on nearest
    /// `point` (the centre for a point on the axis).
    fn circle_point(&self, point: Point3) -> Point3 {
        let r = across(point - self.point, self.dir);
        let len = r.length();
        if len > 0.0 {
            self.point + r * (self.radius / len)
        } else {
            self.point
        }
    }

    /// `SmBlendQuadric::Normal`: the unit normal at `point` (on the quadric), as the
    /// surface's.
    #[must_use]
    pub fn normal(&self, point: Point3) -> Vec3 {
        let n = match self.kind {
            QuadricKind::Plane => return self.dir,
            QuadricKind::Sphere => point - self.point,
            QuadricKind::Cylinder => across(point - self.point, self.dir),
            QuadricKind::Cone => {
                let r = across(point - self.point, self.dir);
                let len = r.length();
                if len > 0.0 {
                    r * (det::cos(self.angle) / len) - self.dir * det::sin(self.angle)
                } else {
                    Vec3::ZERO
                }
            }
            QuadricKind::Torus => point - self.circle_point(point),
            QuadricKind::None | QuadricKind::Line | QuadricKind::Point | QuadricKind::Circle => {
                return Vec3::ZERO
            }
        };
        let len = n.length();
        if len > 0.0 {
            n * (self.side / len)
        } else {
            n
        }
    }

    /// `SmBlendQuadric::Distance`: the distance of `point` from the quadric (from the cone's
    /// nappe, measured in the plane through the axis); `SM_BIG_DOUBLE` for no quadric.
    #[must_use]
    pub fn distance(&self, point: Point3) -> f64 {
        let w = point - self.point;
        match self.kind {
            QuadricKind::Plane => w.dot(self.dir).abs(),
            QuadricKind::Sphere | QuadricKind::Point => (w.length() - self.radius).abs(),
            QuadricKind::Cylinder | QuadricKind::Line => {
                (across(w, self.dir).length() - self.radius).abs()
            }
            QuadricKind::Cone => {
                let (at, r) = self.level.unwrap_or((self.point, 0.0));
                let w = point - at;
                ((across(w, self.dir).length() - r) * det::cos(self.angle)
                    - w.dot(self.dir) * det::sin(self.angle))
                .abs()
            }
            QuadricKind::Torus => (self.circle_distance(point) - self.tube).abs(),
            QuadricKind::Circle => self.circle_distance(point),
            QuadricKind::None => BIG_DOUBLE,
        }
    }

    /// `SmBlendQuadric::Implicit`: the implicit form `x.A.x + 2 b.x + c = 0` as `(A, b, c)`
    /// (sphere, cylinder, cone: the double cone; plane: `A = 0`, `b` the half normal; no
    /// quadric, a torus or its circle: all zero).
    ///
    /// A cone uses `cos²(a) |d × (x - p)|² - sin²(a) (d · (x - p))²`.
    /// Expanding `cos²(a) I - d dᵀ` instead loses the small axial coefficient
    /// to cancellation on shallow cones; forming its constant as `pᵀ A p`
    /// also cancels terms of the distant apex's squared coordinates.
    #[must_use]
    pub fn implicit(&self) -> ([[f64; 3]; 3], [f64; 3], f64) {
        let ap = [self.point.x, self.point.y, self.point.z];
        let ad = [self.dir.x, self.dir.y, self.dir.z];
        let mut a = [[0.0; 3]; 3];
        let mut b = [0.0; 3];
        // |x - p|^2 kI - (d.(x - p))^2 kD - k0
        let (mut ki, mut kd, mut k0) = (0.0, 0.0, 0.0);
        match self.kind {
            QuadricKind::Plane => {
                for (bi, di) in b.iter_mut().zip(ad) {
                    *bi = 0.5 * di;
                }
                let c = -(ap[0] * ad[0] + ap[1] * ad[1] + ap[2] * ad[2]);
                return (a, b, c);
            }
            QuadricKind::Sphere | QuadricKind::Point => {
                ki = 1.0;
                k0 = self.radius * self.radius;
            }
            QuadricKind::Cylinder | QuadricKind::Line => {
                ki = 1.0;
                kd = 1.0;
                k0 = self.radius * self.radius;
            }
            QuadricKind::Cone => {
                let (sin, cos) = det::sin_cos(self.angle);
                let (ss, cc) = (sin * sin, cos * cos);
                let [dx, dy, dz] = ad;
                let (xy, xz, yz) = (-dx * dy, -dx * dz, -dy * dz);
                a = [
                    [cc * (dy * dy + dz * dz) - ss * dx * dx, xy, xz],
                    [xy, cc * (dx * dx + dz * dz) - ss * dy * dy, yz],
                    [xz, yz, cc * (dx * dx + dy * dy) - ss * dz * dz],
                ];
                let cross = self.point.cross(self.dir);
                let along = self.point.dot(self.dir);
                let linear = self.dir.cross(cross) * (-cc) + self.dir * (ss * along);
                let constant = cc * cross.length_squared() - ss * along * along;
                return (a, [linear.x, linear.y, linear.z], constant);
            }
            QuadricKind::None | QuadricKind::Torus | QuadricKind::Circle => {}
        }
        for (i, row) in a.iter_mut().enumerate() {
            for (j, aij) in row.iter_mut().enumerate() {
                let di = ad.get(i).copied().unwrap_or(0.0);
                let dj = ad.get(j).copied().unwrap_or(0.0);
                *aij = (if i == j { ki } else { 0.0 }) - kd * di * dj;
            }
        }
        // b = -A p
        for (bi, row) in b.iter_mut().zip(a.iter()) {
            *bi = -(row[0] * ap[0] + row[1] * ap[1] + row[2] * ap[2]);
        }
        // c = p.A.p - k0
        let mut pap = 0.0;
        for (pi, row) in ap.iter().zip(a.iter()) {
            for (aij, pj) in row.iter().zip(ap.iter()) {
                pap += pi * aij * pj;
            }
        }
        (a, b, pap - k0)
    }

    /// Not the fork (#23148): the size of the terms [`Self::implicit`]'s linear part `b` (its
    /// largest component's) and constant `c` are computed from, for a check of a curve on the
    /// quadric to round them at ([`crate::surface::implicit::QuadricSizes`]): both cancel to
    /// far below those terms where the quadric's point lies far from the world origin along a
    /// plane or a cylinder's axis. A plane's `b` is its half normal (no terms) and `c` the
    /// `|p_i d_i|` summed; a sphere's, cylinder's or line's `b_i` the `|A_ij p_j|` summed and
    /// `c` the `|p_i A_ij p_j|` summed and `k0`; a cone's each of its terms; 0 for no quadric.
    #[must_use]
    pub fn implicit_term_sizes(&self) -> [f64; 2] {
        let ap = [self.point.x, self.point.y, self.point.z];
        let ad = [self.dir.x, self.dir.y, self.dir.z];
        let (kd, k0) = match self.kind {
            QuadricKind::Plane => {
                return [0.0, ap.iter().zip(ad).map(|(p, d)| (p * d).abs()).sum()];
            }
            QuadricKind::Sphere | QuadricKind::Point => (0.0, self.radius * self.radius),
            QuadricKind::Cylinder | QuadricKind::Line => (1.0, self.radius * self.radius),
            QuadricKind::Cone => {
                let (sin, cos) = det::sin_cos(self.angle);
                let (ss, cc) = (sin * sin, cos * cos);
                let cross = self.point.cross(self.dir);
                let along = self.point.dot(self.dir).abs();
                // b = -cc d x (p x d) + ss (d.p) d, of terms cc (|p_i| + |d_i| |d.p|) + ss |d_i| |d.p|
                let linear = ap
                    .iter()
                    .zip(ad)
                    .map(|(p, d)| cc * (p.abs() + d.abs() * along) + ss * d.abs() * along)
                    .fold(0.0_f64, f64::max);
                return [linear, cc * cross.length_squared() + ss * along * along];
            }
            QuadricKind::None | QuadricKind::Torus | QuadricKind::Circle => return [0.0; 2],
        };
        let (mut linear, mut constant) = (0.0_f64, k0);
        for (i, (pi, di)) in ap.iter().zip(ad).enumerate() {
            let mut row = 0.0;
            for (j, (pj, dj)) in ap.iter().zip(ad).enumerate() {
                let aij = (if i == j { 1.0 } else { 0.0 }) - kd * di * dj;
                row += (aij * pj).abs();
                constant += (pi * aij * pj).abs();
            }
            linear = linear.max(row);
        }
        [linear, constant]
    }

    /// Not in the fork (solidcraft#39425): a point of the axis of a quadric that has one: a cone's
    /// level with where it was read ([`Self::level`]), else [`Self::point`].
    #[must_use]
    pub fn axis_point(&self) -> Point3 {
        self.level.map_or(self.point, |(at, _)| at)
    }

    /// `SmBlendQuadric::IsRevolved`: a sphere, cylinder, cone or line.
    #[must_use]
    pub fn is_revolved(&self) -> bool {
        matches!(
            self.kind,
            QuadricKind::Sphere | QuadricKind::Cylinder | QuadricKind::Cone | QuadricKind::Line
        )
    }
}

/// `SmBlendSpine`: the curve a constant round's rolling ball's centre runs on, by the
/// faces' kinds and placement. All but [`BlendSpine::Traced`] are rational.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlendSpine {
    /// `SM_BS_TRACED`: none of the others; the round is traced and fitted.
    #[default]
    Traced,
    /// `SM_BS_LINE`: a line (two planes; a plane, or a cylinder, parallel to a cylinder's
    /// axis): the round is a cylinder.
    Line,
    /// `SM_BS_CIRCLE`: a circle about a common axis (coaxial quadrics; a plane square to
    /// the axis; a sphere with its centre on it): the ball's section turned about the axis.
    Circle,
    /// `SM_BS_POINT`: one point (two cylinders as wide as the ball, their axes meeting): a
    /// piece of the ball. Also an offset collapsed onto a line
    /// or a circle (a cylinder or torus as wide as the ball) that the other offset crosses
    /// ([`classify_ball_on_collapsed_offset`], solidcore #2403): the ball's triangle.
    Point,
    /// `SM_BS_CONIC`: a plane section of the other quadric (a plane and a cylinder or cone
    /// at any other angle).
    Conic,
    /// `SM_BS_CONIC_PAIR`: one of two plane conics (two cylinders or cones whose offsets
    /// touch a common ball the same way round).
    ConicPair,
    /// `SM_BS_NODAL_QUARTIC`: a quartic with a node where the offsets touch.
    NodalQuartic,
}

/// `SmExactBlend`: a blend's exact class: its faces' quadrics, their offsets (the ball's
/// centre lies on both), and the spine's data.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExactBlend {
    /// `m_eSpine`.
    pub spine: BlendSpine,
    /// `m_aFaces`.
    pub faces: [BlendQuadric; 2],
    /// `m_aOffsets`.
    pub offsets: [BlendQuadric; 2],
    /// `m_adContact[i]`: the ball touches face `i` at its centre plus the radius times this
    /// times the face's normal there (`+1` or `-1`).
    pub contact: [f64; 2],
    /// `m_dRadius`.
    pub radius: f64,
    /// `m_sPoint`: circle, a point of the common axis; point, the ball's centre; conic
    /// (pair), a point of the conic's plane; nodal quartic, the node; line (not the fork,
    /// #2405), the point of the line nearest the classified centre.
    pub point: Point3,
    /// `m_sDir`: circle, the axis's unit direction; conic (pair), the plane's unit normal;
    /// line (not the fork, #2405), its unit direction.
    pub dir: Vec3,
    /// Not the fork (#2485): what [`classify_exact_blend`] read the class from, so that
    /// [`classify_supports`] reads it again from the round's supports alone; `None` for a
    /// blend not classified from a solver.
    pub inputs: Option<ClassInputs>,
}

impl Default for ExactBlend {
    fn default() -> Self {
        Self {
            spine: BlendSpine::Traced,
            faces: [BlendQuadric::default(); 2],
            offsets: [BlendQuadric::default(); 2],
            contact: [1.0, 1.0],
            radius: 0.0,
            point: Point3::ZERO,
            dir: Vec3::ZERO,
            inputs: None,
        }
    }
}

/// Not the fork (#2485): the numbers a classification reads off a round's two faces (its
/// supports) beside the faces themselves: where each face's quadric is read, how far the
/// ball's centre is off each along its normal, the centre, the tolerance placements are
/// decided within and the classification's own switches. With the supports they decide
/// the class ([`classify_supports`]), as [`classify_exact_blend`] decided it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClassInputs {
    /// The `(u, v)` each face's quadric is read at.
    pub uv: [Point2; 2],
    /// The signed offset of the ball's centre from each face, along the face's normal.
    pub offsets: [f64; 2],
    /// The ball's centre the spine is classified at.
    pub centre: Point3,
    /// The tolerance placements are decided within (the body's).
    pub tol: f64,
    /// Whether a face's offset collapsed onto its spine and crossed by the other is the
    /// ball's piece ([`classify_ball_on_collapsed_offset`], with a constant ball).
    pub ball_on_collapsed: bool,
    /// Whether the solver's radii can change along the edge (only the line, circle and
    /// point classes are kept then).
    pub radii_can_change: bool,
}

/// Not the fork (#2405): the line two offsets of a line spine meet in, `O1 ∩ O2`, as its
/// point nearest `centre` and its unit direction. Two planes meet along `n1 x n2`; a plane
/// parallel to a cylinder's axis meets the cylinder along the axis, `w = sqrt(R^2 - h^2)`
/// either side of the axis's foot on the plane (`h` the axis's height over it); two
/// cylinders with parallel axes along the axes through their sections' crossing,
/// `x = (d^2 + Ra^2 - Rb^2) / 2d` along their centres' line and `sqrt(Ra^2 - x^2)` across
/// it. A crossing within rounding of touching is the touching point. `None` for other
/// kinds or offsets that do not meet in a line (parallel planes, coaxial cylinders).
fn line_spine(a: &BlendQuadric, b: &BlendQuadric, centre: Point3) -> Option<(Point3, Vec3)> {
    use QuadricKind as Q;
    // of two crossings, the one nearer the centre
    let nearer = |p: Point3, q: Point3| {
        if centre.distance(p) <= centre.distance(q) {
            p
        } else {
            q
        }
    };
    match (a.kind, b.kind) {
        (Q::Plane, Q::Plane) => {
            let c = a.dir.dot(b.dir);
            let s = 1.0 - c * c;
            let dir = a.dir.cross(b.dir).unitize().ok()?;
            if s.is_nan() || s <= 0.0 {
                return None;
            }
            // centre + x n1 + y n2 on both planes
            let r1 = a.dir.dot(a.point - centre);
            let r2 = b.dir.dot(b.point - centre);
            let p = centre + a.dir * ((r1 - c * r2) / s) + b.dir * ((r2 - c * r1) / s);
            Some((p, dir))
        }
        (Q::Plane, Q::Cylinder) | (Q::Cylinder, Q::Plane) => {
            let (pl, x) = if a.kind == Q::Plane { (a, b) } else { (b, a) };
            let u = x.dir;
            let n = across(pl.dir, u).unitize().ok()?;
            let axis = x.point + u * (centre - x.point).dot(u);
            let h = n.dot(axis - pl.point);
            let foot = axis - n * h;
            let w = (x.radius * x.radius - h * h).max(0.0).sqrt();
            let t = u.cross(n);
            Some((nearer(foot + t * w, foot - t * w), u))
        }
        (Q::Cylinder, Q::Cylinder) => {
            let u = a.dir;
            let ca = a.point + u * (centre - a.point).dot(u);
            let ab = across(b.point - ca, u);
            let d = ab.length();
            if d.is_nan() || d <= 0.0 {
                return None;
            }
            let e = ab / d;
            let x = (d * d + a.radius * a.radius - b.radius * b.radius) / (2.0 * d);
            let w = (a.radius * a.radius - x * x).max(0.0).sqrt();
            let base = ca + e * x;
            let t = u.cross(e);
            Some((nearer(base + t * w, base - t * w), u))
        }
        _ => None,
    }
}

/// `sm_LinesMeet`: the point where two lines meet within `tol` (their nearest points'
/// midpoint), `None` when they are parallel or miss each other.
pub fn lines_meet(p0: Point3, d0: Vec3, p1: Point3, d1: Vec3, tol: f64) -> Option<Point3> {
    let w = p0 - p1;
    let b = d0.dot(d1);
    let den = d0.dot(d0) * d1.dot(d1) - b * b;
    if den <= EFF_ZERO_SQRT * d0.dot(d0) * d1.dot(d1) {
        return None;
    }
    let d = d0.dot(w);
    let e = d1.dot(w);
    let q0 = p0 + d0 * ((b * e - d1.dot(d1) * d) / den);
    let q1 = p1 + d1 * ((d0.dot(d0) * e - b * d) / den);
    if q0.distance(q1) > tol {
        return None;
    }
    Some(q0 + (q1 - q0) * 0.5)
}

/// Not in the fork (solidcraft#39425): the sine two directions meant to be one can be read apart by,
/// a few units in the last place of their components.
const SAME_DIRECTION: f64 = 8.0 * f64::EPSILON;

/// Not in the fork (solidcraft#39425): whether a cone of half-angle `angle`, `wide` in radius where
/// it is read, is not judged from its apex ([`coaxial_reach`]): over its diameter its wall leans by
/// no more than `tol`, or the apex is so far off that `tol` over the way there is less than two
/// directions meant to be one can be read apart by.
fn narrow_or_far(wide: f64, angle: f64, tol: f64) -> bool {
    let sin = det::sin(angle);
    2.0 * wide * sin <= tol || wide * SAME_DIRECTION >= tol * sin
}

/// Not in the fork (solidcraft#39425): the reach [`coaxial`] decides the axis of a round between
/// `a` and `b` over, a ball of radius `ball` rolling at `at`: how far `at` lies from the quadrics'
/// points (at least the ball's radius), over which a lean of `tol / reach` moves a point by `tol`.
///
/// A plane and a cone so narrow that over the diameter of the circle the ball sweeps about its
/// axis, `2 (rho + ball)`, its own wall leans by no more than `tol`: that diameter. A plane off
/// square by a lean `s` crosses the circle's cylinder at heights at most `2 (rho + ball) s` apart,
/// so within that reach every point of the round lies within `tol` of the circle's. How far off
/// the cone's apex is has no part in it: that of a wall leaning 1e-9 is 2.5e10 mm away, `tol` over
/// that is less than the rounding of two directions, and the plane that closes the wall was read
/// as slanted by chance. A wider cone is judged from its apex, as before: there a plane off square
/// gives a conic that is exact. But never over so far that `tol` leaves less lean than the rounding
/// of two directions (`SAME_DIRECTION`): the apex of a disc 1 m in radius leaning 1.2e-8 is 8e10
/// mm away, and its square end was read as slanted by chance as well.
#[must_use]
pub fn coaxial_reach(a: &BlendQuadric, b: &BlendQuadric, at: Point3, ball: f64, tol: f64) -> f64 {
    use QuadricKind as Q;
    let mut reach = tol.max(ball);
    for q in [a, b] {
        if q.kind != Q::Plane {
            reach = reach.max(at.distance(q.point));
        }
    }
    let cone = match (a.kind, b.kind) {
        (Q::Plane, Q::Cone) => b,
        (Q::Cone, Q::Plane) => a,
        _ => return reach,
    };
    let circle = 2.0 * (across(at - cone.axis_point(), cone.dir).length() + ball);
    if circle * det::sin(cone.angle) <= tol {
        reach.min(circle.max(tol))
    } else {
        reach.min(circle.max(tol / SAME_DIRECTION))
    }
}

/// `sm_Coaxial`: whether two quadrics of revolution (or a plane, or a sphere's centre)
/// share their axis within `tol` at a distance `reach` from it; the axis.
pub fn coaxial(a: &BlendQuadric, b: &BlendQuadric, tol: f64, reach: f64) -> Option<(Point3, Vec3)> {
    use QuadricKind as Q;
    let point_a = matches!(a.kind, Q::Sphere | Q::Point);
    let point_b = matches!(b.kind, Q::Sphere | Q::Point);
    let axis_a = matches!(a.kind, Q::Cylinder | Q::Cone | Q::Line | Q::Torus);
    let axis_b = matches!(b.kind, Q::Cylinder | Q::Cone | Q::Line | Q::Torus);
    let ang_tol = crate::geom::tol::lean_sine(reach, tol);

    if point_a && point_b {
        let d = b.point - a.point;
        if d.length() <= tol {
            return None; // concentric: no circle
        }
        let d = d.unitize().ok()?;
        return Some((a.point, d));
    }
    if (point_a && axis_b) || (axis_a && point_b) {
        let (p, x) = if point_a { (a, b) } else { (b, a) };
        if across(p.point - x.point, x.dir).length() > tol {
            return None;
        }
        return Some((x.axis_point(), x.dir));
    }
    if axis_a && axis_b {
        if a.dir.cross(b.dir).length() > ang_tol {
            return None;
        }
        if across(b.point - a.point, a.dir).length() > tol {
            return None;
        }
        return Some((a.axis_point(), a.dir));
    }
    // a plane square to an axis, or through a sphere's centre's normal line
    let (pl, x) = if a.kind == Q::Plane { (a, b) } else { (b, a) };
    if pl.kind != Q::Plane || x.kind == Q::Plane {
        return None;
    }
    if x.kind == Q::Sphere {
        return Some((x.point, pl.dir));
    }
    if axis_a || axis_b {
        if pl.dir.cross(x.dir).length() > ang_tol {
            return None;
        }
        return Some((x.axis_point(), x.dir));
    }
    None
}

/// `sm_InscribedRadius`: the radius of the ball about `c`, a point of the axis, that the
/// cylinder or cone touches along a circle (negative: `c` beyond the apex).
pub fn inscribed_radius(q: &BlendQuadric, c: Point3) -> f64 {
    if q.kind == QuadricKind::Cylinder {
        return q.radius;
    }
    (c - q.point).dot(q.dir) * det::sin(q.angle)
}

/// `sm_PairPlane`: two cylinders or cones (offsets) touching a common ball about `c` of
/// radius `rho` the same way round: the plane of the conic of their intersection through
/// `centre`, as a point and unit normal (`None` when neither is within `tol` of it).
fn pair_plane(
    q: &[BlendQuadric; 2],
    c: Point3,
    rho: f64,
    centre: Point3,
    tol: f64,
) -> Option<(Point3, Vec3)> {
    let mut best = BIG_DOUBLE;
    let mut out = None;
    for sign in [1.0, -1.0] {
        let Some((n, k, len)) = pair_plane_form(q, rho, sign) else {
            continue;
        };
        let off = (n.dot(centre - c) - k).abs() / len;
        if off < best {
            best = off;
            let normal = n * (1.0 / len);
            out = Some((c + normal * (k / len), normal));
        }
    }
    if best <= tol {
        out
    } else {
        None
    }
}

/// One of the pair's two planes, by `sign`: (x - c).n = k, as `n`, `k` and the length of
/// `n`; `None` for a plane not defined (the quadrics' axes along each other). `n` depends
/// on the quadrics' axes alone, so a sign names the same plane's normal for every offset.
pub fn pair_plane_form(q: &[BlendQuadric; 2], rho: f64, sign: f64) -> Option<(Vec3, f64, f64)> {
    let mut u = [Vec3::ZERO; 2];
    let mut kk = [0.0; 2];
    let mut s = [0.0; 2];
    for (i, qi) in q.iter().enumerate() {
        // P_i(x) = (x - c).u_i - k_i, u_i from c toward the apex (along -d), k_i = rho sin(a)
        let cone = qi.kind == QuadricKind::Cone;
        if let (Some(ui), Some(ki), Some(si)) = (u.get_mut(i), kk.get_mut(i), s.get_mut(i)) {
            *ui = -qi.dir;
            *ki = if cone { rho * det::sin(qi.angle) } else { 0.0 };
            *si = if cone { 1.0 / det::cos(qi.angle) } else { 1.0 };
        }
    }
    let n = u[1] * s[1] - u[0] * (sign * s[0]);
    let k = kk[1] * s[1] - kk[0] * sign * s[0];
    let len = n.length();
    (len > EFF_ZERO_SQRT).then_some((n, k, len))
}

/// `sm_PointsWithContact`: the points of `q` where the ball touching it has contact
/// direction `e`: a line of a cylinder or cone (`(point, dir, true)`), a point of a sphere
/// (`(point, _, false)`); `None` where there are none.
fn points_with_contact(q: &BlendQuadric, contact: f64, e: Vec3) -> Option<(Point3, Vec3, bool)> {
    // the surface's normal there: e / contact
    let n = e * contact;
    match q.kind {
        QuadricKind::Sphere => Some((q.point + n * (q.side * q.radius), Vec3::ZERO, false)),
        QuadricKind::Cylinder => {
            if n.dot(q.dir).abs() > EFF_ZERO_SQRT {
                return None;
            }
            Some((q.point + n * (q.side * q.radius), q.dir, true))
        }
        QuadricKind::Cone => {
            // the normal is side (cos a radial - sin a d): along the generator in the plane
            // of d and n
            if (n.dot(q.dir) + q.side * det::sin(q.angle)).abs() > EFF_ZERO_SQRT {
                return None;
            }
            let g = across(q.dir, n).unitize().ok()?;
            Some((q.point, g, true))
        }
        _ => None,
    }
}

/// `sm_DirectionsWithDots`: the unit directions `e` with `e.d0 = s0` and `e.d1 = s1`
/// (none, or two).
fn directions_with_dots(d0: Vec3, s0: f64, d1: Vec3, s1: f64) -> Vec<Vec3> {
    let c = d0.dot(d1);
    let den = 1.0 - c * c;
    if den <= EFF_ZERO_SQRT {
        return Vec::new();
    }
    let al = (s0 - c * s1) / den;
    let be = (s1 - c * s0) / den;
    let inside = d0 * al + d1 * be;
    let x = d0.cross(d1);
    let g2 = (1.0 - inside.dot(inside)) / x.dot(x);
    if g2 < 0.0 {
        return Vec::new();
    }
    let g = g2.sqrt();
    vec![inside + x * g, inside - x * g]
}

/// `sm_TouchingPoint`: a point where two offsets (cylinders, cones, or one and a sphere)
/// touch with the ball's contact directions agreeing, within `tol`: the node of their
/// quartic intersection.
fn touching_point(q: &[BlendQuadric; 2], contact: [f64; 2], tol: f64) -> Option<Point3> {
    use QuadricKind as Q;
    let curved = |k: Q| matches!(k, Q::Cylinder | Q::Cone);
    let dot_of = |qi: &BlendQuadric, ci: f64| {
        if qi.kind == Q::Cylinder {
            0.0
        } else {
            -ci * qi.side * det::sin(qi.angle)
        }
    };
    // the candidate contact directions e: from the kinds' normal constraints
    let sphere_index = if q[0].kind == Q::Sphere {
        Some(0)
    } else if q[1].kind == Q::Sphere {
        Some(1)
    } else {
        None
    };
    let es = if let Some(is) = sphere_index {
        let (ps, x, cx) = if is == 0 {
            (&q[0], &q[1], contact[1])
        } else {
            (&q[1], &q[0], contact[0])
        };
        if !curved(x.kind) {
            return None;
        }
        // e in the plane through the axis and the centre
        // the centre on the axis: coaxial
        let w = across(ps.point - x.point, x.dir).unitize().ok()?;
        let dot = dot_of(x, cx);
        let across_len = (1.0 - dot * dot).max(0.0).sqrt();
        vec![x.dir * dot + w * across_len, x.dir * dot - w * across_len]
    } else {
        if !curved(q[0].kind) || !curved(q[1].kind) {
            return None;
        }
        let dots = [dot_of(&q[0], contact[0]), dot_of(&q[1], contact[1])];
        directions_with_dots(q[0].dir, dots[0], q[1].dir, dots[1])
    };

    for e in es {
        let Ok(e) = e.unitize() else {
            continue;
        };
        let (Some((p0, d0, line0)), Some((p1, d1, line1))) = (
            points_with_contact(&q[0], contact[0], e),
            points_with_contact(&q[1], contact[1], e),
        ) else {
            continue;
        };
        let sq = if line0 && line1 {
            // both lines lie square to e: they meet when they lie in one plane
            if (p1 - p0).dot(e).abs() > tol {
                continue;
            }
            let Some(m) = lines_meet(p0, d0, p1, d1, tol) else {
                continue;
            };
            m
        } else {
            let (pt, other, other_dir) = if line0 { (p1, p0, d0) } else { (p0, p1, d1) };
            if across(pt - other, other_dir).length() > tol {
                continue;
            }
            pt
        };
        // on both, the ball touching each along e there
        let mut touch = true;
        for (qi, ci) in q.iter().zip(contact) {
            if qi.distance(sq) > tol
                || (qi.kind == Q::Cone && (sq - qi.point).dot(qi.dir) <= tol)
                || (qi.normal(sq) * ci).dot(e) < 1.0 - EFF_ZERO_SQRT
            {
                touch = false;
            }
        }
        if touch {
            return Some(sq);
        }
    }
    None
}

/// `blend.spine = SM_BS_LINE`, with (not the fork, #2405) the line its offsets meet in
/// ([`line_spine`]); offsets that meet in no line are no line spine.
fn set_line_spine(blend: &mut ExactBlend, centre: Point3) {
    let [a, b] = blend.offsets;
    if let Some((point, dir)) = line_spine(&a, &b, centre) {
        blend.spine = BlendSpine::Line;
        blend.point = point;
        blend.dir = dir;
    }
}

/// `sm_ClassifyBlendSpine`: the one classification of the spine of a constant round of
/// radius `blend.radius` between faces on `blend.faces`, given their offsets
/// `blend.offsets` and `centre`, a point of the spine, from the faces' kinds and
/// placement (decided within `tol`). Sets `blend.spine` (and `point`, `dir`).
pub fn classify_blend_spine(centre: Point3, tol: f64, blend: &mut ExactBlend) {
    use QuadricKind as Q;
    blend.spine = BlendSpine::Traced;
    let [a, b] = blend.offsets;
    if a.kind == Q::None || b.kind == Q::None {
        return;
    }
    // A collapsed torus's circle keeps its point-spine construction (#2403).
    if a.kind == Q::Circle || b.kind == Q::Circle {
        return;
    }

    // the reach over which an angle of tol / reach moves a point by tol
    let reach = coaxial_reach(&a, &b, centre, blend.radius, tol);

    // a common axis: circles (a plane square to it, a sphere's centre on it, the same axis)
    if let Some((axis_point, axis_dir)) = coaxial(&a, &b, tol, reach) {
        // two coaxial cylinders meet nowhere or all along: no spine
        if matches!(a.kind, Q::Cylinder | Q::Line) && matches!(b.kind, Q::Cylinder | Q::Line) {
            return;
        }
        if a.kind == Q::Torus || b.kind == Q::Torus {
            let (Some(ma), Some(mb)) = (
                circle_offset_meridian(blend, 0, axis_point, axis_dir),
                circle_offset_meridian(blend, 1, axis_point, axis_dir),
            ) else {
                return;
            };
            let near = Point2::new(
                across(centre - axis_point, axis_dir).length(),
                (centre - axis_point).dot(axis_dir),
            );
            let dist = |x: &Point2| det::hypot(x.x - near.x, x.y - near.y);
            let crossing = meridians_cross(ma, mb)
                .into_iter()
                .filter(|x| x.x >= 0.0)
                .min_by(|x, y| dist(x).total_cmp(&dist(y)));
            // Coincident meridians and an axis crossing supply no circle spine.
            if !crossing.is_some_and(|x| x.x > 0.0) {
                return;
            }
        }
        blend.spine = BlendSpine::Circle;
        blend.point = axis_point;
        blend.dir = axis_dir;
        return;
    }

    // A noncoaxial torus is outside the remaining quadric intersection classes.
    if a.kind == Q::Torus || b.kind == Q::Torus {
        return;
    }

    let ang_tol = crate::geom::tol::lean_sine(reach, tol);
    let (ea, eb) = (a.kind, b.kind);

    // two planes: a line
    if ea == Q::Plane && eb == Q::Plane {
        if a.dir.cross(b.dir).length() > ang_tol {
            set_line_spine(blend, centre);
        }
        return;
    }

    // a plane and a cylinder or cone: a line along a cylinder parallel to the plane, else a
    // conic
    if ea == Q::Plane || eb == Q::Plane {
        let (pl, x) = if ea == Q::Plane { (&a, &b) } else { (&b, &a) };
        if x.kind == Q::Cylinder {
            if pl.dir.dot(x.dir).abs() <= ang_tol {
                set_line_spine(blend, centre);
            } else {
                blend.spine = BlendSpine::Conic;
            }
        } else if x.kind == Q::Cone {
            // a plane through the apex meets the cone in lines: not a blend's conic
            if pl.distance(x.point) > tol {
                blend.spine = BlendSpine::Conic;
            }
        }
        if blend.spine == BlendSpine::Conic {
            blend.point = pl.point;
            blend.dir = pl.dir;
        }
        return;
    }

    // two lines (cylinders as wide as the ball) meeting: a point
    if ea == Q::Line && eb == Q::Line {
        if let Some(meet) = lines_meet(a.point, a.dir, b.point, b.dir, tol) {
            blend.spine = BlendSpine::Point;
            blend.point = meet;
        }
        return;
    }
    if ea == Q::Line || eb == Q::Line || ea == Q::Point || eb == Q::Point {
        return;
    }

    // two cylinders with parallel axes: lines
    if ea == Q::Cylinder && eb == Q::Cylinder && a.dir.cross(b.dir).length() <= ang_tol {
        set_line_spine(blend, centre);
        return;
    }

    // two cylinders or cones touching a common ball the same way round: two plane conics
    // (the inscribed radius moves by -side * contact * r as the ball's radius r does: alike
    // for both)
    #[allow(clippy::float_cmp)] // the fork compares the +-1 products exactly
    let same_way = a.side * blend.contact[0] == b.side * blend.contact[1];
    if ea != Q::Sphere && eb != Q::Sphere && same_way {
        if let Some(c) = lines_meet(a.point, a.dir, b.point, b.dir, tol) {
            let rho_a = inscribed_radius(&a, c);
            let rho_b = inscribed_radius(&b, c);
            if rho_a > tol && (rho_a - rho_b).abs() <= tol {
                if let Some((p, d)) = pair_plane(&[a, b], c, 0.5 * (rho_a + rho_b), centre, tol) {
                    blend.point = p;
                    blend.dir = d;
                    blend.spine = BlendSpine::ConicPair;
                    return;
                }
            }
        }
    }

    // touching at one point the same way round: a quartic with a node there
    if let Some(node) = touching_point(&[a, b], blend.contact, tol) {
        blend.spine = BlendSpine::NodalQuartic;
        blend.point = node;
    }
}

/// The curve `c` (a [`QuadricKind::Line`] or [`QuadricKind::Circle`]) crossing the quadric
/// surface `q` (a plane, sphere, cylinder or cone) nearest `near`: Newton's method on the
/// curve's parameter on `q`'s implicit form (about `near`, at most 50 steps), from the
/// curve's point nearest `near`. `None` where it does not converge, or where the curve runs
/// along `q` there (its unit tangent's part along `q`'s unit normal within `ang_tol`): the
/// crossing is then not one point.
pub fn curve_crosses_quadric(
    c: &BlendQuadric,
    q: &BlendQuadric,
    near: Point3,
    ang_tol: f64,
) -> Option<Point3> {
    // the curve about its point nearest `near`: x(s) and x'(s), relative to `near`
    let (foot, e1, e2) = match c.kind {
        QuadricKind::Line => (
            c.point + c.dir * (near - c.point).dot(c.dir),
            c.dir,
            Vec3::ZERO,
        ),
        QuadricKind::Circle => {
            let r = across(near - c.point, c.dir);
            let len = r.length();
            if len <= 0.0 {
                return None;
            }
            let e1 = r * (1.0 / len);
            (c.point, e1, c.dir.cross(e1))
        }
        _ => return None,
    };
    let at = |s: f64| -> (Vec3, Vec3) {
        if c.kind == QuadricKind::Line {
            (foot - near + e1 * s, e1)
        } else {
            let (sn, cs) = det::sin_cos(s);
            (
                foot - near + (e1 * cs + e2 * sn) * c.radius,
                (e1 * (-sn) + e2 * cs) * c.radius,
            )
        }
    };
    let mut local = *q;
    local.point = q.point - near;
    let (a, b, k0) = local.implicit();
    let value = |x: Vec3| -> (f64, Vec3) {
        let v = [x.x, x.y, x.z];
        let mut f = k0;
        let mut g = [0.0; 3];
        for ((gi, row), (bi, xi)) in g.iter_mut().zip(a.iter()).zip(b.iter().zip(v.iter())) {
            let ax = row[0] * v[0] + row[1] * v[1] + row[2] * v[2];
            f += xi * ax + 2.0 * bi * xi;
            *gi = 2.0 * (ax + bi);
        }
        (f, Vec3::new(g[0], g[1], g[2]))
    };
    let mut s = 0.0f64;
    let mut converged = false;
    for _ in 0..50 {
        let (x, dx) = at(s);
        let (f, g) = value(x);
        let slope = g.dot(dx);
        if slope == 0.0 {
            return None;
        }
        let step = f / slope;
        s -= step;
        if step.abs() <= EFF_ZERO * (1.0 + s.abs()) {
            converged = true;
            break;
        }
    }
    if !converged {
        return None;
    }
    let (x, dx) = at(s);
    let (_, g) = value(x);
    let (t, n) = (dx.unitize().ok()?, g.unitize().ok()?);
    if t.dot(n).abs() <= ang_tol {
        return None;
    }
    Some(near + x)
}

/// Not in the fork (solidcore #3650): the ends of the chord the line through `p` along the
/// unit `d` cuts from `circle`, the line taken in the circle's plane (its distance from the
/// centre measured in that plane): none where it misses the circle or touches it, its chord
/// at most `tol` long (both ends one point within `tol`).
fn chord_ends(p: Point3, d: Vec3, circle: &BlendQuadric, tol: f64) -> [Option<Point3>; 2] {
    let foot = p + d * (circle.point - p).dot(d);
    let h = across(foot - circle.point, circle.dir).length();
    let r = circle.radius;
    // (a NaN is neither less nor greater: none)
    if h.partial_cmp(&r) != Some(std::cmp::Ordering::Less) {
        return [None, None];
    }
    let half = ((r - h) * (r + h)).sqrt();
    if (2.0 * half).partial_cmp(&tol) != Some(std::cmp::Ordering::Greater) {
        return [None, None];
    }
    [Some(foot + d * half), Some(foot - d * half)]
}

/// Not in the fork (solidcore #3650): where the curves `a` and `b` (each a
/// [`QuadricKind::Line`] or [`QuadricKind::Circle`]) cross, nearest `near`, in closed form.
/// Two lines meet as [`lines_meet`] has it. A line crosses a circle where it crosses the
/// circle's plane, or, lying in it, at the ends of the chord it cuts ([`chord_ends`]); a
/// circle crosses a circle at the ends of the chord that the line their planes share (in
/// one plane, their radical line) cuts from either, on the other. A crossing lies on both
/// curves within `tol`; `None` where there is none, or the curves touch (a chord at most
/// `tol` long) or are one circle (no radical line).
pub fn curves_cross(a: &BlendQuadric, b: &BlendQuadric, near: Point3, tol: f64) -> Option<Point3> {
    use QuadricKind as Q;
    if a.kind == Q::Line && b.kind == Q::Line {
        return lines_meet(a.point, a.dir, b.point, b.dir, tol);
    }
    let (c, circle) = if b.kind == Q::Circle { (a, b) } else { (b, a) };
    if circle.kind != Q::Circle || !matches!(c.kind, Q::Line | Q::Circle) {
        return None;
    }
    let n = circle.dir;
    let mut points = [None; 7];
    if c.kind == Q::Line {
        // across the circle's plane: the one point there
        let dn = c.dir.dot(n);
        if dn != 0.0 {
            points[0] = Some(c.point + c.dir * ((circle.point - c.point).dot(n) / dn));
        }
        // in it: the chord's ends
        [points[1], points[2]] = chord_ends(c.point, c.dir, circle, tol);
    } else {
        let (m, w) = (c.dir, c.point - circle.point);
        // the line the two planes share: x = O + ((n x m) x n) (m.w) / |n x m|^2, along
        // n x m; (n x m) x n is m - n (n.m) for a unit n, but square to n for any n, and
        // m.((n x m) x n) = |n x m|^2, so the point stays on both planes however far
        // near-parallel planes scale it out
        let shared = n.cross(m);
        let len2 = shared.length_squared();
        if len2 > 0.0 {
            // the chord of each circle: the line may touch one where it cuts the other (an
            // upright circle standing on the first), a crossing all the same
            let on = circle.point + shared.cross(n) * (m.dot(w) / len2);
            let along = shared * (1.0 / len2.sqrt());
            [points[1], points[2]] = chord_ends(on, along, circle, tol);
            [points[5], points[6]] = chord_ends(on, along, c, tol);
        }
        // one plane (each centre in the other's, and neither circle leaving the other's plane
        // by more than tol): the radical line, square to the centres' line at a from O,
        // a = (D^2 + R^2 - r^2) / 2D
        let u = across(w, n);
        let dist = u.length();
        let one_plane = w.dot(n).abs() <= tol
            && w.dot(m).abs() <= tol
            && len2.sqrt() * circle.radius.max(c.radius) <= tol;
        if one_plane && dist > 0.0 {
            let unit = u * (1.0 / dist);
            let a = 0.5 * (dist * dist + (circle.radius - c.radius) * (circle.radius + c.radius))
                / dist;
            [points[3], points[4]] =
                chord_ends(circle.point + unit * a, n.cross(unit), circle, tol);
        }
    }
    points
        .into_iter()
        .flatten()
        .filter(|&p| c.distance(p) <= tol && circle.distance(p) <= tol)
        .min_by(|x, y| x.distance(near).total_cmp(&y.distance(near)))
}

/// Not in the fork (solidcore #2403): a constant round one of
/// whose faces is itself a round of the ball's radius on the ball's side (a cylinder or a
/// torus as wide as the ball), whose offset `blend.offsets` is therefore collapsed onto that
/// round's spine, a line or a circle, which the other offset (a plane, sphere, cylinder or
/// cone) crosses at `centre` (within `tol`): every ball touching both faces is the one
/// about that crossing, so the spine is that point ([`BlendSpine::Point`], `blend.point`)
/// and the round is a piece of that ball: its triangle between the end sections and its
/// contact circle with the collapsed face. This is the round along an earlier round's end
/// curve, run on by a tangent chain of the same radius: the corner ball of the faces the
/// two rounds roll on. A curve that runs along the other offset (a line parallel to a
/// plane, a circle in it) is not one point and stays traced. (solidcore #3650) Where both
/// faces are such rounds, both offsets are curves, and the spine is where they cross
/// ([`curves_cross`]): the round along the crease between two earlier rounds of the ball's
/// radius, a piece of the ball they both hold.
pub fn classify_ball_on_collapsed_offset(centre: Point3, tol: f64, blend: &mut ExactBlend) {
    use QuadricKind as Q;
    let [a, b] = blend.offsets;
    let curve = |q: &BlendQuadric| matches!(q.kind, Q::Line | Q::Circle);
    let surface = |q: &BlendQuadric| matches!(q.kind, Q::Plane | Q::Sphere | Q::Cylinder | Q::Cone);
    let (c, q) = if curve(&a) && surface(&b) {
        (a, b)
    } else if curve(&b) && surface(&a) {
        (b, a)
    } else {
        // (solidcore #3650) both faces rounds of the ball's radius: every ball touching
        // both is the one about where their collapsed offsets cross
        if curve(&a) && curve(&b) {
            if let Some(p) = curves_cross(&a, &b, centre, tol).filter(|p| p.distance(centre) <= tol)
            {
                blend.spine = BlendSpine::Point;
                blend.point = p;
            }
        }
        return;
    };
    // the reach, as `classify_blend_spine` takes it: an angle of tol / reach moves a point
    // by tol
    let mut reach = tol.max(blend.radius);
    for x in [&c, &q] {
        if x.kind != Q::Plane {
            reach = reach.max(centre.distance(x.point));
        }
    }
    let Some(p) = curve_crosses_quadric(&c, &q, centre, tol / reach.max(tol)) else {
        return;
    };
    if p.distance(centre) > tol || q.distance(p) > tol || c.distance(p) > tol {
        return;
    }
    blend.spine = BlendSpine::Point;
    blend.point = p;
}

/// The class of a round on faces whose quadrics are `faces`, read with `inputs`
/// ([`classify_exact_blend`]'s, past the faces): each face moved by its offset, the spine
/// classified at the centre ([`classify_blend_spine`]; then, as solidcore #2403 does, a
/// collapsed offset the other crosses), and with radii that can change only the line,
/// circle and point classes kept.
///
/// Not the fork (solidcore #2652): with `inputs.ball_on_collapsed`, a round one of whose
/// faces has no natural quadric ([`QuadricKind::None`], a B-spline) and the other a surface
/// quadric is the ball's piece about the centre ([`BlendSpine::Point`]) where that face is
/// as wide as the ball: whether it is is decided from the geometry where the round is built
/// ([`calc_exact_fillet_geom`]: the ball's centre is the same at every point and the ball
/// lies on that face along its contact arc), else it is traced. Its offset is read as the
/// line through the centre ([`QuadricKind::Line`]), its direction that contact arc's axis,
/// set where it is built.
pub fn classify_faces(faces: [BlendQuadric; 2], inputs: &ClassInputs) -> ExactBlend {
    let tol = inputs.tol;
    let mut blend = ExactBlend {
        inputs: Some(*inputs),
        ..ExactBlend::default()
    };
    let generic = faces.iter().filter(|f| f.kind == QuadricKind::None).count();
    if generic > 0 && !(generic == 1 && inputs.ball_on_collapsed) {
        return ExactBlend::default();
    }
    for (i, (face, off)) in faces.iter().zip(inputs.offsets).enumerate() {
        let offset = if face.kind == QuadricKind::None {
            BlendQuadric {
                kind: QuadricKind::Line,
                point: inputs.centre,
                ..BlendQuadric::default()
            }
        } else {
            face.offset(off, tol)
        };
        if let (Some(f), Some(o), Some(c)) = (
            blend.faces.get_mut(i),
            blend.offsets.get_mut(i),
            blend.contact.get_mut(i),
        ) {
            *f = *face;
            *o = offset;
            *c = if off > 0.0 { -1.0 } else { 1.0 };
        }
        blend.radius = off.abs();
    }
    if generic > 0 {
        let surface = |q: &BlendQuadric| {
            matches!(
                q.kind,
                QuadricKind::Plane
                    | QuadricKind::Sphere
                    | QuadricKind::Cylinder
                    | QuadricKind::Cone
            )
        };
        if blend
            .faces
            .iter()
            .zip(&blend.offsets)
            .any(|(f, o)| f.kind != QuadricKind::None && surface(o))
        {
            blend.spine = BlendSpine::Point;
            blend.point = inputs.centre;
        }
        return blend;
    }

    classify_blend_spine(inputs.centre, tol, &mut blend);
    // Not in the fork (solidcore #2403): a face that is a round of the ball's radius, its
    // offset collapsed onto its spine, which the other offset crosses: the ball's piece
    if blend.spine == BlendSpine::Traced && inputs.ball_on_collapsed {
        classify_ball_on_collapsed_offset(inputs.centre, tol, &mut blend);
    }

    if inputs.radii_can_change
        && !matches!(
            blend.spine,
            BlendSpine::Line | BlendSpine::Circle | BlendSpine::Point
        )
    {
        blend.spine = BlendSpine::Traced;
    }
    blend
}

/// Not the fork (#2485): the class of a round read again from its two supports alone (the
/// faces [`classify_exact_blend`] read, as the round keeps them) with the numbers it read
/// beside them, `inputs`. On the same supports it is that classification, bit for bit; on
/// supports rebuilt from a record, whose analytic parameters are derived from their NURBS
/// forms to rounding, it is the same class to rounding.
///
/// # Errors
///
/// Those of [`BlendQuadric::from_surface`].
pub fn classify_supports(
    k: &Kernel,
    supports: [&Surface; 2],
    inputs: &ClassInputs,
) -> Result<ExactBlend> {
    let mut faces = [BlendQuadric::default(); 2];
    for ((face, support), uv) in faces.iter_mut().zip(supports).zip(inputs.uv) {
        *face = BlendQuadric::from_surface(k, support, uv, inputs.tol)?;
        // (solidcore #2652) a face of no natural quadric is read on with a constant ball
        if face.kind == QuadricKind::None && !inputs.ball_on_collapsed {
            return Ok(ExactBlend::default());
        }
    }
    Ok(classify_faces(faces, inputs))
}

/// Not the fork (solidcraft#39425): `blend`, a circle of a plane and a cone, as the conic it is
/// too: a plane off square to the cone's axis within the tolerance meets the cone's offset in an
/// ellipse all but a circle ([`coaxial_reach`]). A round built and saved as that conic keeps its
/// definition, which is exact. Any other blend comes back as it is.
#[must_use]
pub fn circle_as_conic(mut blend: ExactBlend) -> ExactBlend {
    let [a, b] = blend.offsets;
    let plane = match (a.kind, b.kind) {
        (QuadricKind::Plane, QuadricKind::Cone) => a,
        (QuadricKind::Cone, QuadricKind::Plane) => b,
        _ => return blend,
    };
    if blend.spine == BlendSpine::Circle {
        blend.spine = BlendSpine::Conic;
        blend.point = plane.point;
        blend.dir = plane.dir;
    }
    blend
}

/// Not the fork (#2485): a quadric of revolution about the axis through `a` along the
/// unit `d`, as its meridian in the half-plane `(rho, z)`, `rho` the distance from the
/// axis and `z` the height along it from `a`: a line `p + t e` or a circle about `c` of
/// radius `r`. `None` for a quadric that is not coaxial with it.
#[derive(Debug, Clone, Copy)]
pub enum Meridian {
    /// The line `p + t e`.
    Line {
        /// A point of the line.
        p: Point2,
        /// Its direction.
        e: Point2,
    },
    /// The circle about `c` of radius `r`.
    Circle {
        /// Its centre.
        c: Point2,
        /// Its radius.
        r: f64,
    },
}

/// The [`Meridian`] of `q` about the axis through `a` along the unit `d`; `None` for a quadric that is not coaxial with it.
pub fn meridian(q: &BlendQuadric, a: Point3, d: Vec3) -> Option<Meridian> {
    let z = |x: Point3| (x - a).dot(d);
    let rho = |x: Point3| across(x - a, d).length();
    Some(match q.kind {
        // a plane square to the axis: z = h
        QuadricKind::Plane => Meridian::Line {
            p: Point2::new(0.0, z(q.point)),
            e: Point2::new(1.0, 0.0),
        },
        // a coaxial cylinder: rho = R
        QuadricKind::Cylinder => Meridian::Line {
            p: Point2::new(q.radius, 0.0),
            e: Point2::new(0.0, 1.0),
        },
        // a cylinder as wide as the ball, collapsed onto the axis: rho = 0
        QuadricKind::Line => Meridian::Line {
            p: Point2::new(0.0, 0.0),
            e: Point2::new(0.0, 1.0),
        },
        // a sphere about a point of the axis
        QuadricKind::Sphere => Meridian::Circle {
            c: Point2::new(rho(q.point), z(q.point)),
            r: q.radius,
        },
        // a coaxial torus: its tube's circle in the radial half-plane
        QuadricKind::Torus => Meridian::Circle {
            c: Point2::new(q.radius, z(q.point)),
            r: q.tube,
        },
        // a coaxial cone: the line at its half-angle into its nappe, through its radius level
        // with where it was read, else from its apex
        QuadricKind::Cone => Meridian::Line {
            p: q.level.map_or_else(
                || Point2::new(rho(q.point), z(q.point)),
                |(at, r)| Point2::new(r, z(at)),
            ),
            e: Point2::new(det::sin(q.angle), det::cos(q.angle) * q.dir.dot(d).signum()),
        },
        _ => return None,
    })
}

/// The [`Meridian`] of offset `i` of a circle-class `blend` about the axis `(a, d)`.
///
/// Classification ([`BlendQuadric::offset`]) collapses a cylinder or sphere whose offset radius
/// is within `inputs.tol` onto its axis or centre (`radius = 0`) so coaxial and collapsed-offset
/// checks stay tolerance-stable. For the circle class's torus ([`class_surface`]), chord
/// ([`circle_chord_feet`]) and station (`circle_spine_station`), collapsing a genuine positive
/// remaining radius `R - r` (such as `1e-5` for an `r = 9.99999` fillet on an `R = 10`
/// cylinder, #29930) to `0` shifts the class surface by `R - r`, up to the full tolerance,
/// leaving near-full rim rounds without margin for rigid-motion rounding. Keep a sphere's
/// positive remaining radius and a cylinder's signed remaining radius. A cylinder
/// offset past its axis then keeps its signed radius, so a line-line crossing retains the
/// original supports' meridian rather than the other side of the offset cylinder.
pub fn circle_offset_meridian(
    blend: &ExactBlend,
    i: usize,
    a: Point3,
    d: Vec3,
) -> Option<Meridian> {
    let offset = blend.offsets.get(i)?;
    // An inward cylinder offset past its axis is still the same signed meridian.
    // `offset` stores its positive radius for quadric classification, but using that
    // radius here moves its crossing with a cone to the opposite side of the axis.
    if offset.kind == QuadricKind::Cylinder {
        if let (Some(face), Some(inputs)) = (blend.faces.get(i), blend.inputs) {
            if let Some(&off) = inputs.offsets.get(i) {
                let rem = face.radius + face.side * off;
                if face.kind == QuadricKind::Cylinder && rem < 0.0 {
                    return Some(Meridian::Line {
                        p: Point2::new(rem, 0.0),
                        e: Point2::new(0.0, 1.0),
                    });
                }
            }
        }
    }
    if matches!(offset.kind, QuadricKind::Line | QuadricKind::Point) {
        if let (Some(face), Some(inputs)) = (blend.faces.get(i), blend.inputs) {
            if let Some(&off) = inputs.offsets.get(i) {
                let rem = face.radius + face.side * off;
                if rem.abs() > 0.0 {
                    match (offset.kind, face.kind) {
                        (QuadricKind::Line, QuadricKind::Cylinder) => {
                            return Some(Meridian::Line {
                                p: Point2::new(rem, 0.0),
                                e: Point2::new(0.0, 1.0),
                            });
                        }
                        (QuadricKind::Point, QuadricKind::Sphere) if rem > 0.0 => {
                            return Some(Meridian::Circle {
                                c: Point2::new(
                                    across(face.point - a, d).length(),
                                    (face.point - a).dot(d),
                                ),
                                r: rem,
                            });
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    meridian(offset, a, d)
}

/// The circle spine's signed meridian station nearest `near`. Straight support
/// meridians keep their crossing beyond the axis: its negative radius describes the
/// inner sheet of a spindle torus. Curved meridians retain their radial half-plane.
#[must_use]
pub fn circle_spine_meridian(blend: &ExactBlend, near: Point3) -> Option<Point2> {
    if blend.spine != BlendSpine::Circle {
        return None;
    }
    let (a, d) = (blend.point, blend.dir);
    let ma = circle_offset_meridian(blend, 0, a, d)?;
    let mb = circle_offset_meridian(blend, 1, a, d)?;
    let signed = matches!(ma, Meridian::Line { .. }) && matches!(mb, Meridian::Line { .. });
    let at = Point2::new(across(near - a, d).length(), (near - a).dot(d));
    let dist = |x: &Point2| det::hypot(x.x.abs() - at.x, x.y - at.y);
    meridians_cross(ma, mb)
        .into_iter()
        .filter(|x| x.x >= 0.0 || signed)
        .min_by(|x, y| dist(x).total_cmp(&dist(y)))
}

/// The crossings of two meridians (at most two).
pub fn meridians_cross(a: Meridian, b: Meridian) -> Vec<Point2> {
    let cross2 = |u: Point2, v: Point2| u.x * v.y - u.y * v.x;
    let sub = |u: Point2, v: Point2| Point2::new(u.x - v.x, u.y - v.y);
    let line_circle = |p: Point2, e: Point2, c: Point2, r: f64| {
        // |p + t e - c|^2 = r^2
        let w = sub(p, c);
        let ee = e.x * e.x + e.y * e.y;
        let be = w.x * e.x + w.y * e.y;
        let disc = be * be - ee * (w.x * w.x + w.y * w.y - r * r);
        if !(disc >= 0.0 && ee > 0.0) {
            return Vec::new();
        }
        let root = disc.sqrt();
        [(-be - root) / ee, (-be + root) / ee]
            .iter()
            .map(|t| Point2::new(p.x + t * e.x, p.y + t * e.y))
            .collect()
    };
    match (a, b) {
        (Meridian::Line { p: p0, e: e0 }, Meridian::Line { p: p1, e: e1 }) => {
            let den = cross2(e0, e1);
            if den == 0.0 {
                return Vec::new();
            }
            let t = cross2(sub(p1, p0), e1) / den;
            vec![Point2::new(p0.x + t * e0.x, p0.y + t * e0.y)]
        }
        (Meridian::Line { p, e }, Meridian::Circle { c, r })
        | (Meridian::Circle { c, r }, Meridian::Line { p, e }) => line_circle(p, e, c, r),
        (Meridian::Circle { c: c0, r: r0 }, Meridian::Circle { c: c1, r: r1 }) => {
            // the radical line, then a line-circle crossing
            let d = sub(c1, c0);
            let dd = d.x * d.x + d.y * d.y;
            if dd == 0.0 {
                return Vec::new();
            }
            let along = (dd + r0 * r0 - r1 * r1) / (2.0 * dd);
            let p = Point2::new(c0.x + along * d.x, c0.y + along * d.y);
            line_circle(p, Point2::new(-d.y, d.x), c0, r0)
        }
    }
}

/// Not the fork (#2486): the plane a chamfer between two planes lies on, from its offsets
/// alone: the plane through the feet, on the two faces, of the line the offsets meet in
/// (its unit normal `d x (F_2 - F_1)`). `None` for a blend that is not a line spine
/// between planes, or feet that coincide.
#[must_use]
pub fn chord_implicit(blend: &ExactBlend) -> Option<crate::surface::implicit::Implicit> {
    let planes = blend.faces.iter().all(|f| f.kind == QuadricKind::Plane);
    if blend.spine != BlendSpine::Line || !planes {
        return None;
    }
    let (p, d) = (blend.point, blend.dir);
    let [a, b] = &blend.faces;
    let foot = |f: &BlendQuadric| p - f.dir * (p - f.point).dot(f.dir);
    let (f1, f2) = (foot(a), foot(b));
    let normal = d.cross(f2 - f1).unitize().ok()?;
    Some(crate::surface::implicit::Implicit::Plane { origin: f1, normal })
}

/// Not the fork (#17875): a chamfer of the circle class (its section a line turned about
/// the faces' common axis, WR-421) in the half-plane `(rho, z)` about the class's axis
/// (`blend.point`, `blend.dir`): the spine's circle, where the offsets' meridians cross
/// nearest the classified centre, and its feet on the two faces' meridians, the centre's
/// nearest points on them. `None` for another class, a blend classified without its inputs,
/// faces of no meridian about the axis, a centre on a face's circular meridian's centre and
/// feet that coincide. A foot at `rho = 0` is the cone's apex (a cylinder chamfered by its
/// radius).
#[must_use]
pub fn circle_chord_feet(blend: &ExactBlend) -> Option<(Point2, [Point2; 2])> {
    if blend.spine != BlendSpine::Circle {
        return None;
    }
    let centre = blend.inputs?.centre;
    let (a, d) = (blend.point, blend.dir);
    let ma = circle_offset_meridian(blend, 0, a, d)?;
    let mb = circle_offset_meridian(blend, 1, a, d)?;
    let near = Point2::new(across(centre - a, d).length(), (centre - a).dot(d));
    let dist = |x: &Point2| det::hypot(x.x - near.x, x.y - near.y);
    // (a crossing on the axis may round a hair below rho = 0: it is the axis's point)
    let on_axis = EFF_ZERO * (1.0 + near.x.abs() + near.y.abs());
    let spine = meridians_cross(ma, mb)
        .into_iter()
        .filter(|x| x.x >= -on_axis)
        .map(|x| Point2::new(x.x.max(0.0), x.y))
        .min_by(|x, y| dist(x).total_cmp(&dist(y)))?;
    let mut feet = [spine; 2];
    for (foot, face) in feet.iter_mut().zip(&blend.faces) {
        *foot = match meridian(face, a, d)? {
            Meridian::Line { p, e } => {
                let t = ((spine.x - p.x) * e.x + (spine.y - p.y) * e.y) / (e.x * e.x + e.y * e.y);
                Point2::new(p.x + t * e.x, p.y + t * e.y)
            }
            Meridian::Circle { c, r } => {
                let l = det::hypot(spine.x - c.x, spine.y - c.y);
                if l.partial_cmp(&0.0) != Some(core::cmp::Ordering::Greater) {
                    return None;
                }
                Point2::new(c.x + (spine.x - c.x) * r / l, c.y + (spine.y - c.y) * r / l)
            }
        };
    }
    let [f1, f2] = feet;
    if det::hypot(f2.x - f1.x, f2.y - f1.y) <= EFF_ZERO {
        return None;
    }
    Some((spine, feet))
}

/// The wedge between the faces' tangents at a circle chamfer's feet ([`circle_chord_feet`]),
/// each face's normal there turned towards the other foot. For a distance and an angle, whose
/// spine may lie on or behind the face the angle is measured from (`HeldAngle`): the direction
/// from a foot to the spine is then none or the outward one. `None` where the feet have none.
#[must_use]
pub fn circle_chord_wedge(blend: &ExactBlend) -> Option<f64> {
    let (_, [f1, f2]) = circle_chord_feet(blend)?;
    let (a, d) = (blend.point, blend.dir);
    let mut inward = [Point2::new(0.0, 0.0); 2];
    for (((n, face), foot), other) in inward
        .iter_mut()
        .zip(&blend.faces)
        .zip([f1, f2])
        .zip([f2, f1])
    {
        let (x, y) = match meridian(face, a, d)? {
            Meridian::Line { e, .. } => (-e.y, e.x),
            Meridian::Circle { c, .. } => (foot.x - c.x, foot.y - c.y),
        };
        let to = x * (other.x - foot.x) + y * (other.y - foot.y);
        let l = det::hypot(x, y).copysign(to);
        if !(l.is_finite() && l != 0.0) {
            return None;
        }
        *n = Point2::new(x / l, y / l);
    }
    let [n1, n2] = inward;
    Some(core::f64::consts::PI - det::acos((n1.x * n2.x + n1.y * n2.y).clamp(-1.0, 1.0)))
}

/// Not the fork (#17875): the surface a chamfer of the circle class lies on, from its
/// offsets alone: the line between its feet ([`circle_chord_feet`]) turned about the
/// class's axis, the cone `rho = rho_1 + (z - z_1) (rho_2 - rho_1) / (z_2 - z_1)` (a
/// cylinder for feet at one radius), or for feet at one height the plane square to the
/// axis there (an annulus). `None` where the feet have none.
#[must_use]
pub fn circle_chord_implicit(blend: &ExactBlend) -> Option<crate::surface::implicit::Implicit> {
    let (_, [f1, f2]) = circle_chord_feet(blend)?;
    let rise = f2.y - f1.y;
    if rise.abs() <= EFF_ZERO * (1.0 + f1.x.abs().max(f2.x.abs())) {
        return Some(crate::surface::implicit::Implicit::Plane {
            origin: blend.point + blend.dir * (0.5 * (f1.y + f2.y)),
            normal: blend.dir,
        });
    }
    Some(crate::surface::implicit::Implicit::Cone {
        origin: blend.point + blend.dir * f1.y,
        axis: blend.dir,
        radius: f1.x,
        tan_angle: (f2.x - f1.x) / rise,
    })
}

/// Not the fork (#15129): the surface an order-0 section with sagitta `sagitta` lies on
/// between two planes, from its offsets alone: the circular cylinder along the line the
/// offsets meet in whose circle passes through the feet ([`chord_implicit`]'s) with its
/// middle `sagitta` off the chord, away from the edge (to the offsets' line's side) for a
/// positive sagitta and towards it for a negative one: radius `R = (c^2 / 4 + h^2) / (2 |h|)`.
/// The chord's plane for a sagitta of 0. `None` where [`chord_implicit`] has none or the
/// offsets' line lies on the chord. The offsets' line lies on the edge's side of the chord
/// only where both offsets are positive (no obtuse toe: `ChamferDefinition::offsets`), which
/// every exact chord's definition requires (`ExactRound::chord`).
#[must_use]
pub fn arc_section_implicit(
    blend: &ExactBlend,
    sagitta: f64,
) -> Option<crate::surface::implicit::Implicit> {
    let plane = chord_implicit(blend)?;
    if sagitta == 0.0 {
        return Some(plane);
    }
    let (p, d) = (blend.point, blend.dir);
    let [a, b] = &blend.faces;
    let foot = |f: &BlendQuadric| p - f.dir * (p - f.point).dot(f.dir);
    let (f1, f2) = (foot(a), foot(b));
    let chord = f2 - f1;
    let c = chord.length();
    let middle = f1 + chord * 0.5;
    // the side away from the edge: the offsets' line's, square to the chord and the line
    let off = p - middle;
    let unit = chord.unitize().ok()?;
    let toward = (off - unit * off.dot(unit) - d * off.dot(d))
        .unitize()
        .ok()?;
    let h = sagitta.abs();
    let radius = (c * c / 4.0 + h * h) / (2.0 * h);
    let apex = middle + toward * sagitta;
    let origin = apex - toward * (sagitta.signum() * radius);
    Some(crate::surface::implicit::Implicit::Cone {
        origin,
        axis: d,
        radius,
        tan_angle: 0.0,
    })
}

/// Not the fork (#2485): the surface a classified round lies on, from its offsets alone:
/// for the line, circle and point classes the analytic surface by its implicit equation
/// (the cylinder of the ball's radius about the line the offsets meet in, the ball about
/// the point, and the torus about the common axis whose centre circle is where the
/// offsets' meridians cross, the crossing nearest the classified centre); for the conic,
/// conic-pair and nodal-quartic classes the canal surface of the ball's radius about
/// `leader`, the round's rational centre line (its parameter the net's through `map`),
/// which must lie on both offsets. `None` for
/// a traced round, a blend classified without its inputs, offsets whose meridians do not
/// cross and a rational class without its leader.
pub fn class_surface(
    blend: &ExactBlend,
    leader: Option<&crate::nurbs::b_spline_curve::BSplineCurve>,
    map: &crate::surface::implicit::LeaderMap,
) -> Option<crate::surface::implicit::ClassSurface> {
    use crate::surface::implicit::{ClassSurface, Implicit};
    let r = blend.radius;
    let implicit = match blend.spine {
        BlendSpine::Line => Some(Implicit::Cone {
            origin: blend.point,
            axis: blend.dir,
            radius: r,
            tan_angle: 0.0,
        }),
        BlendSpine::Point => Some(Implicit::Sphere {
            centre: blend.point,
            radius: r,
        }),
        BlendSpine::Circle => {
            let centre = blend.inputs?.centre;
            let (a, d) = (blend.point, blend.dir);
            let spine = circle_spine_meridian(blend, centre)?;
            Some(Implicit::Torus {
                centre: a + d * spine.y,
                axis: d,
                major: spine.x,
                minor: r,
            })
        }
        BlendSpine::Conic | BlendSpine::ConicPair | BlendSpine::NodalQuartic => {
            return Some(ClassSurface::Canal {
                spine: Box::new(leader?.clone()),
                map: *map,
                offsets: [blend.offsets[0].implicit(), blend.offsets[1].implicit()],
                sizes: Box::new([
                    blend.offsets[0].implicit_term_sizes(),
                    blend.offsets[1].implicit_term_sizes(),
                ]),
                radius: r,
            });
        }
        BlendSpine::Traced => None,
    };
    implicit.map(ClassSurface::Implicit)
}

/// Where two meridian lines meet (`None` when parallel).
pub fn meet(a: ([f64; 2], [f64; 2]), b: ([f64; 2], [f64; 2])) -> Option<[f64; 2]> {
    let ([px, py], [dx, dy]) = a;
    let ([qx, qy], [ex, ey]) = b;
    let cross = dx * ey - dy * ex;
    if cross.abs() <= EFF_ZERO {
        return None;
    }
    let s = ((qx - px) * ey - (qy - py) * ex) / cross;
    Some([px + s * dx, py + s * dy])
}
