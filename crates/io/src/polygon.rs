//! Splitting the polygons of mesh files (OBJ, PLY and VRML faces) into triangles.

use solidcraft_math::outline_a_fan_leaves;
use solidcraft_values::Vec3;

/// The most corners of a polygon that is split inside its outline: the work grows with their
/// square, and the file is untrusted. A face of a real model has far fewer. One with more keeps its fan.
const MAX_CORNERS: usize = 10_000;

/// The triangles that fill a polygon a fan about its first corner does not (a concave face, such
/// as an L), as places in `corners`, two fewer than the corners and turning the way they do. A
/// corner written twice, such as the first one again at the end, has a triangle without area.
/// `None` when the fan is right, and when the polygon crosses itself, so nothing fills it better.
pub(crate) fn beyond_a_fan(corners: &[Vec3]) -> Option<Vec<[usize; 3]>> {
    if corners.len() > MAX_CORNERS {
        return None;
    }
    // The corners at places of their own, and each other one after the one it repeats.
    let mut own: Vec<usize> = Vec::with_capacity(corners.len());
    let mut repeats: Vec<(usize, usize)> = Vec::new();
    for (i, corner) in corners.iter().enumerate() {
        match own.last() {
            Some(&last) if corners.get(last) == Some(corner) => repeats.push((own.len() - 1, i)),
            _ => own.push(i),
        }
    }
    while own.len() > 1 && own.last().and_then(|&last| corners.get(last)) == corners.first() {
        repeats.extend(own.pop().map(|last| (0, last)));
    }
    let polygon: Vec<Vec3> = own.iter().filter_map(|&i| corners.get(i).copied()).collect();
    let outline = outline_a_fan_leaves(&polygon)?;
    let (points, triangles) = solidcraft_kernel::tessellate::triangulate_planar(&[outline]).ok()?;
    // Points of its own mark a crossing outline.
    if points.len() != polygon.len() || triangles.len() + 2 != polygon.len() {
        return None;
    }
    let place = |k: usize| own.get(k % own.len()).copied();
    let filled = triangles.into_iter().map(|[a, b, c]| Some([place(a as usize)?, place(b as usize)?, place(c as usize)?]));
    filled.chain(repeats.iter().map(|&(k, i)| Some([place(k)?, i, place(k + 1)?]))).collect()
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

    /// An L whose first corner is written again at the end, and one with a corner twice in a row, are
    /// filled as the L is. Each repeated corner adds a triangle without area.
    #[test]
    fn a_corner_written_twice_does_not_bring_the_fan_back() {
        let ell = [(2.0, 0.0), (2.0, 1.0), (1.0, 1.0), (1.0, 2.0), (0.0, 2.0), (0.0, 0.0)].map(|(x, y)| Vec3::new(x, y, 0.0));
        let closed: Vec<Vec3> = ell.into_iter().chain([ell[0], ell[0]]).collect();
        let doubled: Vec<Vec3> = ell.into_iter().flat_map(|p| [p, p]).collect();
        for corners in [ell.to_vec(), closed, doubled] {
            let split = beyond_a_fan(&corners).unwrap();
            let areas = areas(&corners, &split, Vec3::Z);
            assert_eq!(split.len(), corners.len() - 2);
            assert_eq!(areas.iter().filter(|a| **a > 1e-12).count(), 4, "{areas:?}");
            assert!(areas.iter().all(|a| *a >= 0.0), "{areas:?}");
            assert!((areas.iter().sum::<f64>() - 3.0).abs() < 1e-12, "{areas:?}");
        }
    }

    /// The work of filling an outline grows with the square of its corners, so a huge one from a
    /// file keeps its fan.
    #[test]
    fn a_polygon_with_too_many_corners_keeps_its_fan() {
        let comb = |teeth: u32| -> Vec<Vec3> {
            let top = f64::from(2 * teeth);
            [Vec3::new(top, 0.0, 0.0), Vec3::new(top, 3.0, 0.0)]
                .into_iter()
                .chain((0..teeth).rev().flat_map(|k| [(2 * k + 1, 1.0), (2 * k, 3.0)].map(|(x, y)| Vec3::new(f64::from(x), y, 0.0))))
                .chain([Vec3::ZERO])
                .collect()
        };
        assert!(beyond_a_fan(&comb(100)).is_some());
        assert_eq!(beyond_a_fan(&comb(5_000)), None);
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
