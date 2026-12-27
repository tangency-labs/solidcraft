//! Parametric all-quad layouts for the Forms primitive families.
use super::{Cage, Result, bad};
use cad_values::Vec3;
use serde::Deserialize;
#[cfg(test)]
use solidcraft_geom::prelude::*;
#[cfg(test)]
use std::f64::consts::TAU;

#[derive(Clone, Debug, PartialEq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Parameters {
    pub kind: String,
    pub dimensions: [f64; 3],
    pub segments: [usize; 3],
    /// Torus major/minor radii, or tube outer/inner radii.
    pub radii: [f64; 2],
    pub path: Vec<Vec3>,
}
impl Default for Parameters {
    fn default() -> Self {
        Self { kind: "box".into(), dimensions: [40.0; 3], segments: [2; 3], radii: [20.0, 7.0], path: Vec::new() }
    }
}
impl Parameters {
    fn family(&self) -> Result<solidcraft_kernel::form_services::form_cage::Primitive> {
        use solidcraft_kernel::form_services::form_cage::Primitive;
        Ok(match self.kind.as_str() {
            "box" => Primitive::Box,
            "plane" | "face" => Primitive::Plane,
            "quadball" => Primitive::Quadball,
            "cylinder" => Primitive::Cylinder,
            "sphere" => Primitive::Sphere,
            "torus" => Primitive::Torus,
            "tube" => Primitive::Tube,
            "pipe" => Primitive::Pipe,
            _ => return Err(bad("unknown Forms primitive")),
        })
    }
    pub fn validate(&self) -> Result<()> {
        solidcraft_kernel::form_services::form_cage::validate(self.dimensions, self.segments, self.radii, &self.path)
            .map_err(|error| bad(&error.to_string()))?;
        self.family()?;
        Ok(())
    }
    pub fn build(&self) -> Result<Cage> {
        let solidcraft_kernel::form_services::form_cage::CageGeometry { points, faces } =
            solidcraft_kernel::form_services::form_cage::build(self.family()?, self.dimensions, self.segments, self.radii, &self.path)
                .map_err(|error| bad(&error.to_string()))?;
        let cage = Cage { points, faces, ..Default::default() };
        cage.validate()?;
        Ok(cage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_geom::det::DetMath;
    #[test]
    fn dense_cylinder_caps_stay_inside_the_radius_and_perimeter_angles_are_uniform() {
        for sides in [1, 2, 4, 8] {
            let c =
                Parameters { kind: "cylinder".into(), dimensions: [6.0, 6.0, 5.0], segments: [sides, 3, 1], ..Default::default() }.build().unwrap();
            assert!(c.points.iter().all(|p| p.x.det_hypot(p.y) <= 3.0 + 1e-10));
            let mut angles: Vec<_> = c
                .points
                .iter()
                .filter(|p| (p.z - 2.5).abs() < 1e-10 && (p.x.det_hypot(p.y) - 3.0).abs() < 1e-10)
                .map(|p| p.y.det_atan2(p.x).rem_euclid(TAU))
                .collect();
            angles.sort_by(f64::total_cmp);
            assert_eq!(angles.len(), 8 * sides);
            let expected = TAU / angles.len() as f64;
            for (a, b) in angles.iter().zip(angles.iter().cycle().skip(1)).take(angles.len()) {
                assert!(((b - a).rem_euclid(TAU) - expected).abs() < 1e-10);
            }
        }
    }
    #[test]
    fn primitive_topology_and_orientation() {
        for kind in ["box", "plane", "face", "quadball", "sphere", "cylinder", "torus", "tube", "pipe"] {
            let p = Parameters { kind: kind.into(), segments: [1; 3], ..Default::default() };
            let c = p.build().unwrap();
            c.validate().unwrap();
            let m = c.mesh(2).unwrap();
            assert!(!m.triangles.is_empty());
            assert!(m.positions.iter().all(|p| p.is_finite()));
            if !matches!(kind, "plane" | "face" | "pipe") {
                let volume: f64 = m
                    .triangles
                    .iter()
                    .map(|t| {
                        let [a, b, c] = t.map(|v| m.positions[v as usize]);
                        a.dot(b.cross(c)) / 6.0
                    })
                    .sum();
                assert!(volume > 0.0, "{kind}: {volume}");
            }
        }
    }
    #[test]
    fn independent_box_dimensions_and_caps() {
        let c = Parameters { dimensions: [10., 20., 30.], segments: [2, 3, 4], ..Default::default() }.build().unwrap();
        assert_eq!(c.faces.len(), 2 * (2 * 3 + 3 * 4 + 4 * 2));
        let b: solidcraft_geom::Aabb3 = c.points.iter().copied().collect();
        assert_eq!(b.size(), Vec3::new(10., 20., 30.));
        assert!(Parameters { kind: "tube".into(), radii: [5., 8.], ..Default::default() }.build().is_err());
        assert!(Parameters { radii: [f64::NAN, 1.0], ..Default::default() }.build().is_err());
        assert!(Parameters { path: vec![Vec3::new(f64::INFINITY, 0., 0.)], ..Default::default() }.build().is_err());
    }
}
