//! The NURBS forms of the record's analytic curves and surfaces: kernel-api's
//! [`forms`](solidcraft_kernel_api::forms) (the maths is `cad-geom`'s), re-exported here under
//! their old path. A face's parameter box over its boundary is solidcore's
//! (`solidcore_ops::eval_surface::extent`).

pub use solidcraft_kernel_api::forms::*;

/// The forms (`cad_geom::forms`) and a face's analytic surface (`cad_geom::surf`) run on
/// `cad-geom`'s vector maths; these pin it bit for bit to the application maths' `Vec3Geom` they
/// were written on, so every form and surface is the one built before the move.
#[cfg(test)]
mod tests {
    use cad_values::Vec3;
    use solidcraft_math::prelude::*;

    fn vectors() -> Vec<Vec3> {
        let xs = [0.0, -0.0, 1.0, -1.0, 0.1, 1e-12, 3e-10, 1e-9, 7.25, -1e154, 1e200, f64::MIN_POSITIVE, f64::INFINITY, f64::NAN];
        let mut out = Vec::new();
        for &x in &xs {
            for &y in &[0.0, 0.3, -2.5, 1e-11, 1e155] {
                for &z in &[0.0, 1.0, -0.7, 4e-10] {
                    out.push(Vec3::new(x, y, z));
                    out.push(Vec3::new(z, x, y));
                }
            }
        }
        out
    }

    fn bits(v: Vec3) -> [u64; 3] {
        [v.x.to_bits(), v.y.to_bits(), v.z.to_bits()]
    }

    fn same(a: f64, b: f64) -> bool {
        a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
    }

    #[test]
    fn forms_vector_maths_is_the_application_maths() {
        let vs = vectors();
        for &a in &vs {
            assert!(same(cad_geom::vector::length(a.into()), a.len()), "len {a:?}");
            let ours = cad_geom::UnitVec3::new(a).map(cad_geom::UnitVec3::vec);
            match (ours, a.normalized()) {
                (Some(o), Some(m)) => assert!(bits(o) == bits(m) || o.x.is_nan(), "normalized {a:?}"),
                (o, m) => assert_eq!(o.is_some(), m.is_some(), "normalized {a:?}"),
            }
            for &b in vs.iter().step_by(7) {
                assert!(same(cad_geom::vector::dot(a.into(), b.into()), a.dot(b)), "dot {a:?} {b:?}");
                assert!(same(cad_geom::vector::length((a - b).into()), a.dist(b)), "dist {a:?} {b:?}");
                let (o, m) = (Vec3::from(cad_geom::vector::cross(a.into(), b.into())), a.cross(b));
                assert!([(o.x, m.x), (o.y, m.y), (o.z, m.z)].iter().all(|&(p, q)| same(p, q)), "cross {a:?} {b:?}");
            }
        }
    }
}
