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
    /// Centre of the ring, its axis, the ring (major) and tube (minor) radii. The ring radius is
    /// negative on the lemon-shaped inner part of a torus whose tube is wider than its ring (a
    /// turned barrel's side, #34092), as a STEP file gives it: there the tube's circle through a
    /// point is about the ring point across the axis, `center + out * major` with `out` the unit
    /// way from the axis to the point, as it is on its own side for a positive one.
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
    /// centre), and for a point that is not finite. On a torus, the point of the tube's circle
    /// about the ring point on the side of the axis its signed ring radius names
    /// ([`FaceSurface::Torus`]): a lemon's own sheet, never the torus's outer one.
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

impl FaceSurface {
    /// Whether this is a lemon: a torus whose ring radius is negative, the side of a turned barrel
    /// (#34092). Such a face had no analytic surface before it was read as a torus, so a feature
    /// that takes another path on an analytic face asks this to keep the path it took then: what
    /// it builds on that face, and what it refuses, stay as they were.
    #[must_use]
    pub fn is_lemon(&self) -> bool {
        matches!(*self, FaceSurface::Torus { major, .. } if major < 0.0)
    }
}

impl FaceSurface {
    /// Whether every number of the surface is finite and in range: a radius more than 0 (a torus's
    /// ring radius may be negative, down to more than minus its tube's), a cone's half-angle more
    /// than 0 and less than a right angle.
    #[must_use]
    pub fn well_formed(&self) -> bool {
        let finite = |v: Vec3| v.x.is_finite() && v.y.is_finite() && v.z.is_finite();
        let positive = |r: f64| r.is_finite() && r > 0.0;
        match *self {
            FaceSurface::Plane { normal, point } => finite(normal.vec()) && finite(point),
            FaceSurface::Cylinder { origin, axis, radius } => finite(origin) && finite(axis.vec()) && positive(radius),
            FaceSurface::Cone { apex, axis, half_angle } => {
                finite(apex) && finite(axis.vec()) && positive(half_angle) && half_angle < std::f64::consts::FRAC_PI_2
            }
            FaceSurface::Sphere { center, radius } => finite(center) && positive(radius),
            // A negative ring radius is a lemon: only where the tube is wider than the ring.
            FaceSurface::Torus { center, axis, major, minor } => {
                finite(center) && finite(axis.vec()) && positive(minor) && (positive(major) || (positive(-major) && -major < minor))
            }
        }
    }
}

/// What kind of surface a face lies on, with the defining data of an analytic one. Unlike a
/// refused face's kind in a refusal report, a torus held as a spline is a torus here and a spline
/// is told from other kinds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FaceSurfaceKind {
    /// A plane, cylinder, cone, sphere or torus whose numbers are well formed.
    Analytic(FaceSurface),
    /// A B-spline or NURBS surface in which no analytic surface is found. A flat face held as a
    /// B-spline is one too: the record's label is read, not the face's shape.
    Spline,
    /// Any other face: a blend or sweep held by its definition that is not a torus, a profile
    /// revolved and placed, an analytic face whose outward side or numbers could not be read, a
    /// face of a mesh body, or an index past the body's faces.
    Other,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #34092: only a torus whose ring radius is negative is a lemon; a torus with a positive ring
    /// radius and every other surface is not.
    #[test]
    fn only_a_torus_with_a_negative_ring_radius_is_a_lemon() {
        let (Some(z), Some(x)) = (UnitVec3::new(Vec3::new(0.0, 0.0, 1.0)), UnitVec3::new(Vec3::new(1.0, 0.0, 0.0))) else { panic!("unit") };
        let torus = |major: f64| FaceSurface::Torus { center: Vec3::ZERO, axis: z, major, minor: 24.0 };
        assert!(torus(-10.0).is_lemon());
        assert!(!torus(10.0).is_lemon() && !torus(0.0).is_lemon());
        for s in [
            FaceSurface::Plane { normal: z, point: Vec3::ZERO },
            FaceSurface::Cylinder { origin: Vec3::ZERO, axis: z, radius: 5.0 },
            FaceSurface::Cone { apex: Vec3::ZERO, axis: x, half_angle: 0.3 },
            FaceSurface::Sphere { center: Vec3::ZERO, radius: 5.0 },
        ] {
            assert!(!s.is_lemon(), "{s:?}");
        }
    }
}
