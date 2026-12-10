//! A face's analytic surface ([`FaceSurface`]): a plane, cylinder, cone, sphere or torus, as a
//! kernel recognises it, on `cad-values`' points and `cad-geom`'s unit vectors, so an
//! application names it without naming a kernel. Moved unchanged from solidcore's adapter, which
//! re-exports it; [`FaceSurface::nearest`] keeps the adapter's arithmetic operation for operation
//! (its tests pin it to the bit).

use cad_geom::UnitVec3;
use cad_values::Vec3;

/// `a · b`, summed in order x, y, z.
fn dot(a: Vec3, b: Vec3) -> f64 {
    a.x * b.x + a.y * b.y + a.z * b.z
}

/// `v` scaled to length 1, as `cad-geom`'s unit vector makes it; `None` with no length.
fn normalized(v: Vec3) -> Option<Vec3> {
    UnitVec3::new(v).map(UnitVec3::vec)
}

/// A face's analytic surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FaceSurface {
    /// Outward unit normal and a point on the plane.
    Plane {
        normal: UnitVec3,
        point: Vec3,
    },
    Cylinder {
        origin: Vec3,
        axis: UnitVec3,
        radius: f64,
    },
    /// Apex, axis pointing into the cone, half-angle (radians).
    Cone {
        apex: Vec3,
        axis: UnitVec3,
        half_angle: f64,
    },
    Sphere {
        center: Vec3,
        radius: f64,
    },
    /// Centre of the ring, its axis, the ring (major) and tube (minor) radii.
    Torus {
        center: Vec3,
        axis: UnitVec3,
        major: f64,
        minor: f64,
    },
}

impl FaceSurface {
    /// The analytic surface a held body's kernel gave ([`crate::HeldBody::face_surface`]); `None`
    /// for a spline or other surface, or a direction with no length.
    #[must_use]
    pub fn from_held(s: crate::HeldSurface) -> Option<FaceSurface> {
        use crate::HeldSurface;
        let unit = |v: [f64; 3]| UnitVec3::from_unit(Vec3::from(v));
        Some(match s {
            HeldSurface::Plane { point, normal } => FaceSurface::Plane { normal: unit(normal)?, point: Vec3::from(point) },
            HeldSurface::Cylinder { origin, axis, radius } => FaceSurface::Cylinder { origin: Vec3::from(origin), axis: unit(axis)?, radius },
            HeldSurface::Cone { apex, axis, half_angle } => FaceSurface::Cone { apex: Vec3::from(apex), axis: unit(axis)?, half_angle },
            HeldSurface::Sphere { center, radius } => FaceSurface::Sphere { center: Vec3::from(center), radius },
            HeldSurface::Torus { center, axis, major, minor } => FaceSurface::Torus { center: Vec3::from(center), axis: unit(axis)?, major, minor },
            HeldSurface::Spline | HeldSurface::Other => return None,
        })
    }
}

impl FaceSurface {
    /// The point of the whole surface (not only of its face) nearest `p`. `None` where every
    /// point of a ring is as near (on a cylinder's or cone's axis, at a sphere's or torus's
    /// centre), and for a point that is not finite.
    pub fn nearest(&self, p: Vec3) -> Option<Vec3> {
        if !p.is_finite() {
            return None;
        }
        match *self {
            FaceSurface::Plane { normal, point } => Some(p - normal * dot(p - point, normal.vec())),
            FaceSurface::Cylinder { origin, axis, radius } => {
                let w = p - origin;
                let along = axis * dot(w, axis.vec());
                Some(origin + along + normalized(w - along)? * radius)
            }
            FaceSurface::Cone { apex, axis, half_angle } => {
                let w = p - apex;
                let out = normalized(w - axis * dot(w, axis.vec()))?;
                // The cone's line through the apex that p is nearest, in the plane of the axis and p.
                let line = axis * cad_geom::det::cos(half_angle) + out * cad_geom::det::sin(half_angle);
                Some(apex + line * dot(w, line).max(0.0))
            }
            FaceSurface::Sphere { center, radius } => Some(center + normalized(p - center)? * radius),
            FaceSurface::Torus { center, axis, major, minor } => {
                let w = p - center;
                let tube = center + normalized(w - axis * dot(w, axis.vec()))? * major;
                Some(tube + normalized(p - tube)? * minor)
            }
        }
    }
}
