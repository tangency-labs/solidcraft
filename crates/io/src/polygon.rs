//! Splitting the polygons of mesh files (OBJ, PLY and VRML faces) into triangles.

use cad_geom::ring::outline_a_fan_leaves;
use cad_values::Vec3;

/// The triangles that fill a polygon a fan about its first corner does not (a concave face, such
/// as an L), as places in `corners`, two fewer than the corners and turning the way they do.
/// `None` when the fan is right, and when the polygon crosses itself, so nothing fills it better.
pub(crate) fn beyond_a_fan(corners: &[Vec3]) -> Option<Vec<[usize; 3]>> {
    let outline = outline_a_fan_leaves(corners)?;
    let (points, triangles) = solidcraft_kernel::tessellate::triangulate_planar(&[outline]).ok()?;
    // Points of its own mark a crossing outline.
    (points.len() == corners.len() && triangles.len() + 2 == corners.len()).then(|| triangles.into_iter().map(|t| t.map(|i| i as usize)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_geom::prelude::*;

    /// Each triangle's area seen along `up`, positive when it turns the way the polygon does.
    fn areas(corners: &[Vec3], triangles: &[[usize; 3]], up: Vec3) -> Vec<f64> {
        triangles.iter().map(|&[a, b, c]| 0.5 * (corners[b] - corners[a]).cross(corners[c] - corners[a]).dot(up)).collect()
    }

    /// A comb of 40 teeth and a quad with one corner pushed in are filled
    /// to their own area by triangles that all turn one way.
    #[test]
    fn a_concave_polygon_is_filled_to_its_own_area() {
        let comb: Vec<Vec3> = [Vec3::new(80.0, 0.0, 1.0), Vec3::new(80.0, 3.0, 1.0)]
            .into_iter()
            .chain((0..40).rev().flat_map(|k| [(2 * k + 1, 1.0), (2 * k, 3.0)].map(|(x, y)| Vec3::new(f64::from(x), y, 1.0))))
            .chain([Vec3::new(0.0, 0.0, 1.0)])
            .collect();
        // The comb: 80 x 1 under the teeth, and as much again in 80 half teeth 1 wide and 2 high.
        let dart = vec![Vec3::new(4.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 0.0), Vec3::new(0.0, 4.0, 0.0), Vec3::ZERO];
        for (corners, area) in [(comb, 160.0), (dart, 4.0)] {
            let split = beyond_a_fan(&corners).unwrap();
            let areas = areas(&corners, &split, Vec3::Z);
            assert_eq!(split.len(), corners.len() - 2);
            assert!(areas.iter().all(|a| *a > 0.0), "{areas:?}");
            assert!((areas.iter().sum::<f64>() - area).abs() < 1e-9, "{areas:?}");
        }
    }

    /// A polygon that crosses itself has no filling of its own corners: it keeps its fan.
    #[test]
    fn a_polygon_that_crosses_itself_keeps_its_fan() {
        let crossed = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(3.0, 3.0, 0.0), Vec3::new(3.0, 0.0, 0.0), Vec3::new(0.0, 2.0, 0.0)];
        assert_eq!(beyond_a_fan(&crossed), None);
        // One that runs back along its own side, too: its second corner lies on its last side.
        let spike = [Vec3::new(0.0, 0.0, 0.0), Vec3::new(2.0, 0.0, 0.0), Vec3::new(2.0, 1.0, 0.0), Vec3::new(3.0, 0.0, 0.0)];
        assert_eq!(beyond_a_fan(&spike), None);
    }
}
