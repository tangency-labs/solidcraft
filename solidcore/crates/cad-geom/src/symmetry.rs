//! The plane a symmetric shape is mirrored about.
use cad_values::Vec3;

use crate::vec_geom::Vec3Geom;

/// The plane of the points `p` with `normal · p = offset`, `normal` of unit length.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MirrorPlane {
    normal: Vec3,
    offset: f64,
}

impl MirrorPlane {
    /// The plane with the given normal, made unit here, `offset` along it from the origin. `None`
    /// for a normal of no length, as [`Vec3Geom::normalized`] measures it (not finite, or not above
    /// [`crate::vec_geom::EPS`]), or an offset that is not finite.
    #[must_use]
    pub fn new(normal: Vec3, offset: f64) -> Option<Self> {
        let normal = normal.normalized()?;
        offset.is_finite().then_some(Self { normal, offset })
    }
    /// The plane through `point` with the given normal, made unit as in [`Self::new`].
    #[must_use]
    pub fn through(point: Vec3, normal: Vec3) -> Option<Self> {
        let normal = normal.normalized()?;
        Self::new(normal, normal.dot(point))
    }
    /// The unit normal.
    #[must_use]
    pub fn normal(&self) -> Vec3 {
        self.normal
    }
    /// How far the plane lies from the origin along its normal.
    #[must_use]
    pub fn offset(&self) -> f64 {
        self.offset
    }
    /// The signed distance of `p` from the plane, positive on the normal's side.
    #[must_use]
    pub fn height(&self, p: Vec3) -> f64 {
        self.normal.dot(p) - self.offset
    }
    /// The mirror image of a point.
    #[must_use]
    pub fn reflect(&self, p: Vec3) -> Vec3 {
        p - self.normal * (2.0 * self.height(p))
    }
    /// The mirror image of a direction or displacement.
    #[must_use]
    pub fn reflect_vector(&self, v: Vec3) -> Vec3 {
        v - self.normal * (2.0 * self.normal.dot(v))
    }
    /// The foot of a point on the plane.
    #[must_use]
    pub fn project(&self, p: Vec3) -> Vec3 {
        p - self.normal * self.height(p)
    }
    /// The part of a displacement along the plane. `None` when nothing is left of it, or it is not
    /// finite.
    #[must_use]
    pub fn along(&self, v: Vec3) -> Option<Vec3> {
        Some(v - self.normal * self.normal.dot(v)).filter(|v| v.is_finite() && v.len() >= 1e-9)
    }
    /// The plane carried by a linear `map` of the coordinates; its normal keeps to the side its own
    /// image points to. `None` when the map flattens it: the images of two unit directions along
    /// the plane then span no normal that [`Self::new`] takes.
    #[must_use]
    pub fn mapped(&self, map: impl Fn(Vec3) -> Vec3) -> Option<Self> {
        let along = self.normal.any_perp();
        let normal = map(along).cross(map(self.normal.cross(along)));
        let side = normal.dot(map(self.normal));
        Self::through(
            map(self.normal * self.offset),
            if side < 0.0 { -normal } else { normal },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// About z = 2, looked at from below: heights change sides, images do not.
    #[test]
    fn a_mirror_reflects_and_projects() {
        let plane =
            MirrorPlane::through(Vec3::new(7.0, 0.0, 2.0), Vec3::new(0.0, 0.0, -3.0)).unwrap();
        assert_eq!((plane.normal(), plane.offset()), (-Vec3::Z, -2.0));
        let p = Vec3::new(1.0, 2.0, 5.0);
        assert_eq!(
            (plane.height(p), plane.reflect(p), plane.project(p)),
            (-3.0, Vec3::new(1.0, 2.0, -1.0), Vec3::new(1.0, 2.0, 2.0))
        );
        assert_eq!(
            (plane.reflect_vector(p), plane.along(p)),
            (Vec3::new(1.0, 2.0, -5.0), Some(Vec3::new(1.0, 2.0, 0.0)))
        );
        for v in [Vec3::Z, Vec3::new(1e-10, 0.0, 4.0), Vec3::X * f64::NAN] {
            assert_eq!(plane.along(v), None);
        }
        assert_eq!(MirrorPlane::new(Vec3::ZERO, 0.0), None);
        assert_eq!(MirrorPlane::new(Vec3::X, f64::NAN), None);
        assert_eq!(
            MirrorPlane::through(Vec3::new(f64::INFINITY, 0.0, 0.0), Vec3::X),
            None
        );
    }

    /// x + y = 2 scaled by 3 is x + y = 6; x = 1 under (2x, y, -z) is x = 2, still facing +X.
    #[test]
    fn a_plane_follows_a_linear_map() {
        let mapped = |normal, offset, map: fn(Vec3) -> Vec3| {
            let plane = MirrorPlane::new(normal, offset)?.mapped(map)?;
            Some((plane.normal(), plane.offset()))
        };
        let diagonal = Vec3::new(1.0, 1.0, 0.0) / 2.0_f64.sqrt();
        let (normal, offset) = mapped(diagonal, 2.0_f64.sqrt(), |v| v * 3.0).unwrap();
        assert!(normal.dist(diagonal) < 1e-15 && (offset - 18.0_f64.sqrt()).abs() < 1e-12);
        assert_eq!(
            mapped(Vec3::X, 1.0, |v| Vec3::new(2.0 * v.x, v.y, -v.z)),
            Some((Vec3::X, 2.0))
        );
        assert_eq!(mapped(Vec3::X, 1.0, |v| Vec3::new(v.x, 0.0, v.z)), None);
    }
}
