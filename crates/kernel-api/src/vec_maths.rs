//! The vector maths kernel-api's own computations take (the record's NURBS forms, [`crate::forms`],
//! and the surface a face lies on, [`crate::brep_values::surf_from`]), on `cad-geom`'s: the same
//! operations, in the same order, as the application maths' `Vec3Geom` they were written on (`dot`
//! sums x, y, z in that order, `len` is the square root of that sum, `dist` the `len` of the
//! difference, `normalized` divides by `len` above `1e-9`), so every value is bit-identical to the
//! one computed before the move. A test in the kernel services pins the two together.

use cad_values::Vec3;

pub(crate) trait VecMaths {
    fn dot(self, o: Vec3) -> f64;
    fn cross(self, o: Vec3) -> Vec3;
    fn len(self) -> f64;
    fn dist(self, o: Vec3) -> f64;
    fn normalized(self) -> Option<Vec3>;
}

impl VecMaths for Vec3 {
    fn dot(self, o: Vec3) -> f64 {
        cad_geom::vector::dot(self.into(), o.into())
    }
    fn cross(self, o: Vec3) -> Vec3 {
        cad_geom::vector::cross(self.into(), o.into()).into()
    }
    fn len(self) -> f64 {
        cad_geom::vector::length(self.into())
    }
    fn dist(self, o: Vec3) -> f64 {
        (self - o).len()
    }
    fn normalized(self) -> Option<Vec3> {
        cad_geom::UnitVec3::new(self).map(cad_geom::UnitVec3::vec)
    }
}
