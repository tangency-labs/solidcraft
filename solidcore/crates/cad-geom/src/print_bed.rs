//! Where a print stands on a slicer's bed: the move that puts a set of points on the bed, their
//! lowest point at z = 0 and the middle of their box across the bed at the bed's middle.
//! SolidCraft's 3MF writer calls it with the vertices a file keeps when it writes the file into a
//! Bambu Studio or `OrcaSlicer` project, so every object takes the one move and they keep their
//! places to each other (#34951).

use cad_values::Vec3;

use crate::Aabb3;

/// The move that stands `points` on a slicer's bed: their lowest point to z = 0, and the middle of
/// their box across the bed to `centre` (the bed's middle) or, with none, where it is. `None` for
/// no point.
pub fn onto_bed(points: impl IntoIterator<Item = Vec3>, centre: Option<[f64; 2]>) -> Option<Vec3> {
    let mut bounds = Aabb3::EMPTY;
    for p in points {
        bounds.add(p);
    }
    onto_bed_of_box(&bounds, centre)
}

/// [`onto_bed`] for the corners of `meshes`' triangles: each mesh is its vertices and its
/// triangles' vertex indices, as a file writes them. A vertex no triangle names is not part of
/// the print, so it does not move it (#34951 review); an index past the vertices is skipped.
/// `None` for no triangle.
pub fn onto_bed_of_meshes<V, T>(
    meshes: impl IntoIterator<Item = (V, T)>,
    centre: Option<[f64; 2]>,
) -> Option<Vec3>
where
    V: AsRef<[[f64; 3]]>,
    T: IntoIterator<Item = [u32; 3]>,
{
    let mut bounds = Aabb3::EMPTY;
    for (vertices, triangles) in meshes {
        let vertices = vertices.as_ref();
        for corners in triangles {
            for i in corners {
                if let Some(&[x, y, z]) = usize::try_from(i).ok().and_then(|i| vertices.get(i)) {
                    bounds.add(Vec3::new(x, y, z));
                }
            }
        }
    }
    onto_bed_of_box(&bounds, centre)
}

/// The move [`onto_bed`] makes for points whose box is `bounds`.
fn onto_bed_of_box(bounds: &Aabb3, centre: Option<[f64; 2]>) -> Option<Vec3> {
    if bounds.is_empty() {
        return None;
    }
    let middle = bounds.center();
    let target = centre.map_or(middle, |[x, y]| Vec3::new(x, y, middle.z));
    Some(target - middle + Vec3::new(0.0, 0.0, -bounds.min.z))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A box from (-50, 20, 5) to (-20, 30, 25) moves so the middle of its footprint is the bed's
    /// (128, 128) and its bottom is at z = 0; with no bed middle only its bottom moves; no point
    /// gives no move.
    #[test]
    fn points_stand_on_the_middle_of_the_bed() {
        let points = [Vec3::new(-50.0, 20.0, 5.0), Vec3::new(-20.0, 30.0, 25.0)];
        assert_eq!(
            onto_bed(points, Some([128.0, 128.0])),
            Some(Vec3::new(163.0, 103.0, -5.0))
        );
        assert_eq!(onto_bed(points, None), Some(Vec3::new(0.0, 0.0, -5.0)));
        assert_eq!(onto_bed(std::iter::empty(), Some([128.0, 128.0])), None);
    }

    /// Only the triangles' corners count: a vertex no triangle names (1000, 0, -20) and an index
    /// past the vertices do not move the print; no triangle gives no move.
    #[test]
    fn only_the_corners_of_triangles_stand_on_the_bed() {
        let vertices = [
            [-50.0, 20.0, 5.0],
            [-20.0, 30.0, 25.0],
            [-35.0, 25.0, 5.0],
            [1000.0, 0.0, -20.0],
        ];
        let triangles = [[0, 1, 2], [0, 1, 9]];
        assert_eq!(
            onto_bed_of_meshes([(&vertices[..], triangles)], Some([128.0, 128.0])),
            Some(Vec3::new(163.0, 103.0, -5.0))
        );
        assert_eq!(
            onto_bed_of_meshes([(&vertices[..], [])], Some([128.0, 128.0])),
            None
        );
    }
}
