//! Coordinate scaling, facet normals, and triangle-group area accumulation for mesh exports.
//!
//! Plain arithmetic on [`Vec3`] and [`Mesh`], independent of any modelling kernel or file format.

use cad_mesh::Mesh;
use cad_values::Vec3;

use crate::vec_geom::Vec3Geom as _;

/// One outward facet ready for text mesh serialization: its unit normal and its three corners
/// already scaled into the target length unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScaledFacet {
    /// Outward unit normal computed from the unscaled millimetre vertices (`Vec3::ZERO` if degenerate).
    pub normal: Vec3,
    /// Triangle corner positions in the target length unit.
    pub vertices: [Vec3; 3],
}

/// Welded triangles of one body assigned to a single export group, with their total facet area.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroupedBodyFacets {
    /// Zero-based vertex index triples into the body's welded position buffer.
    pub indices: Vec<[u32; 3]>,
    /// Outward normals and scaled corner positions, one per surviving triangle in [`Self::indices`].
    pub facets: Vec<ScaledFacet>,
    /// Total area of the surviving triangles in squared target length units.
    pub area: f64,
}

/// Borrow a mesh's indexed triangles without exposing a field query at the call site.
#[must_use]
pub fn mesh_triangles(mesh: &Mesh) -> &[[u32; 3]] {
    &mesh.triangles
}

/// Borrow a mesh's per-triangle originating face indices.
#[must_use]
pub fn mesh_tri_faces(mesh: &Mesh) -> &[u32] {
    &mesh.tri_face
}

/// Divide a millimetre coordinate by `mm_per_unit`, returning `p` unchanged when `mm_per_unit` is `1.0`
/// and canonicalizing `-0.0` to `0.0` otherwise.
#[must_use]
pub fn scale_point(p: Vec3, mm_per_unit: f64) -> Vec3 {
    if mm_per_unit == 1.0 {
        return p;
    }
    Vec3::new(
        (p.x / mm_per_unit) + 0.0,
        (p.y / mm_per_unit) + 0.0,
        (p.z / mm_per_unit) + 0.0,
    )
}

/// Scale a slice of millimetre vertex positions into a target unit (`mm_per_unit` millimetres per unit).
///
/// When `mm_per_unit == 1.0`, the input positions are cloned bit-for-bit without arithmetic.
#[must_use]
pub fn scaled_positions(positions: &[Vec3], mm_per_unit: f64) -> Vec<Vec3> {
    if mm_per_unit == 1.0 {
        return positions.to_vec();
    }
    positions
        .iter()
        .copied()
        .map(|p| scale_point(p, mm_per_unit))
        .collect()
}

/// Outward unit normal and area (in squared target units) of a triangle given in millimetres.
///
/// The cross product is evaluated in millimetres prior to unit scaling so micro-facets do not
/// underflow normalisation thresholds when exporting in metres or feet.
#[must_use]
pub fn facet_normal_and_area(tri_mm: [Vec3; 3], mm_per_unit: f64) -> (Vec3, f64) {
    let [a, b, c] = tri_mm;
    let cross = (b - a).cross(c - a);
    let area_mm2 = 0.5 * cross.len();
    let normal = cross.normalized().unwrap_or(Vec3::ZERO);
    let area = if mm_per_unit == 1.0 {
        area_mm2
    } else {
        area_mm2 / (mm_per_unit * mm_per_unit)
    };
    (normal, area)
}

/// Build scaled outward facets for every readable triangle of `mesh` (positions in millimetres).
#[must_use]
pub fn scaled_mesh_facets(mesh: &Mesh, mm_per_unit: f64) -> Vec<ScaledFacet> {
    let mut out = Vec::new();
    for tri in &mesh.triangles {
        let Some([a, b, c]) = mesh.tri(tri) else {
            continue;
        };
        let (normal, _) = facet_normal_and_area([a, b, c], mm_per_unit);
        let vertices = [
            scale_point(a, mm_per_unit),
            scale_point(b, mm_per_unit),
            scale_point(c, mm_per_unit),
        ];
        out.push(ScaledFacet { normal, vertices });
    }
    out
}

/// Partition a welded body mesh into `group_count` buckets according to each triangle's B-rep face.
///
/// * `positions_mm`: welded vertex positions of the body, in millimetres.
/// * `triangles`: welded vertex index triples into `positions_mm`.
/// * `origins`: pre-weld triangle index for each entry in `triangles`.
/// * `raw_tri_faces`: B-rep face index for each pre-weld triangle.
/// * `face_to_group`: target group index (`0..group_count`) for each 0-based B-rep face.
/// * `default_group`: fallback group index used when a face index lies past `face_to_group`.
/// * `mm_per_unit`: millimetres per target output unit (`1.0` for millimetres, `1000.0` for metres).
#[must_use]
pub fn partition_welded_facets(
    positions_mm: &[Vec3],
    triangles: &[[u32; 3]],
    origins: &[u32],
    raw_tri_faces: &[u32],
    face_to_group: &[usize],
    default_group: usize,
    group_count: usize,
    mm_per_unit: f64,
) -> Vec<GroupedBodyFacets> {
    let mut groups: Vec<GroupedBodyFacets> = (0..group_count)
        .map(|_| GroupedBodyFacets::default())
        .collect();
    if groups.is_empty() {
        return groups;
    }
    for (tri, &orig) in triangles.iter().zip(origins) {
        let [i0, i1, i2] = *tri;
        let (Some(&a), Some(&b), Some(&c)) = (
            positions_mm.get(i0 as usize),
            positions_mm.get(i1 as usize),
            positions_mm.get(i2 as usize),
        ) else {
            continue;
        };
        let face = raw_tri_faces.get(orig as usize).copied().unwrap_or(0);
        let target = face_to_group
            .get(face as usize)
            .copied()
            .unwrap_or(default_group);
        let Some(bucket) = groups.get_mut(target) else {
            continue;
        };
        let (normal, area) = facet_normal_and_area([a, b, c], mm_per_unit);
        let vertices = [
            scale_point(a, mm_per_unit),
            scale_point(b, mm_per_unit),
            scale_point(c, mm_per_unit),
        ];
        bucket.indices.push(*tri);
        bucket.facets.push(ScaledFacet { normal, vertices });
        bucket.area += area;
    }
    groups
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_point_preserves_millimetres_and_converts_to_metres_without_negative_zero() {
        let raw = Vec3::new(-0.0, 100.0, -250.0);
        let kept = scale_point(raw, 1.0);
        assert_eq!(
            kept.x.to_bits(),
            (-0.0_f64).to_bits(),
            "mm identity leaves bits untouched"
        );
        let metres = scale_point(raw, 1000.0);
        assert_eq!(
            metres.x.to_bits(),
            0.0_f64.to_bits(),
            "scaled -0.0 canonicalizes to +0.0"
        );
        assert_eq!(metres, Vec3::new(0.0, 0.1, -0.25));
    }

    #[test]
    fn micro_facet_normal_stays_unit_length_when_scaled_to_metres() {
        let a = Vec3::new(0.0, 0.0, 0.0);
        let b = Vec3::new(0.002, 0.0, 0.0);
        let c = Vec3::new(0.0, 0.002, 0.0);
        let (normal, area_m2) = facet_normal_and_area([a, b, c], 1000.0);
        assert_eq!(normal, Vec3::new(0.0, 0.0, 1.0));
        assert!((area_m2 - 2.0e-12).abs() < 1.0e-24, "area_m2={area_m2:e}");
    }

    #[test]
    fn partition_welded_facets_groups_by_face_and_accumulates_scaled_areas() {
        let positions_mm = vec![
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::new(100.0, 200.0, 0.0),
            Vec3::new(0.0, 200.0, 0.0),
        ];
        let triangles = vec![[0, 1, 2], [0, 2, 3], [99, 0, 1]];
        let origins = vec![0, 1, 2];
        let raw_tri_faces = vec![0, 1, 0];
        let face_to_group = vec![0, 1];
        let groups = partition_welded_facets(
            &positions_mm,
            &triangles,
            &origins,
            &raw_tri_faces,
            &face_to_group,
            1,
            2,
            1000.0,
        );
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].indices, vec![[0, 1, 2]]);
        assert_eq!(groups[1].indices, vec![[0, 2, 3]]);
        assert!((groups[0].area - 0.01).abs() < 1.0e-15);
        assert!((groups[1].area - 0.01).abs() < 1.0e-15);
        assert_eq!(groups[0].facets[0].normal, Vec3::new(0.0, 0.0, 1.0));
        assert_eq!(groups[0].facets[0].vertices[2], Vec3::new(0.1, 0.2, 0.0));
    }
}
