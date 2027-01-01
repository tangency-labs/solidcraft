//! Normal-turn radius estimates for triangle meshes, never B-rep surfaces.

use crate::prelude::*;
use cad_values::Vec3;

/// Smallest radius of curvature over each of the `count` faces numbered from `first` of a mesh,
/// from the turn of the vertex normals along each triangle side: (radius, where), one entry a face.
///
/// One pass over the triangles serves every face, instead of one pass a face (#28127). The result
/// is the same as scanning the mesh once for each face: a face's entry is updated only by its own
/// triangles (those whose `tri_face` is that face), still in triangle order and with the same sums,
/// so each face keeps the same smallest radius, and the first of equal ones, bit for bit.
pub fn face_min_radius<'a>(
    positions: &[Vec3],
    normals: &[Vec3],
    triangles: impl Iterator<Item = (&'a [u32; 3], &'a u32)>,
    first: u32,
    count: u32,
) -> Vec<Option<(f64, Vec3)>> {
    let mut found: Vec<Option<(f64, Vec3)>> = vec![None; count as usize];
    // A triangle without a `tri_face` entry is on no face, as `zip` leaves it out.
    for (t, face) in triangles {
        let Some(best) = face
            .checked_sub(first)
            .and_then(|i| found.get_mut(i as usize))
        else {
            continue;
        };
        let &[a, b, c] = t;
        for (i, j) in [(a, b), (b, c), (c, a)] {
            let (i, j) = (i as usize, j as usize);
            let (Some(pi), Some(pj), Some(ni), Some(nj)) = (
                positions.get(i),
                positions.get(j),
                normals.get(i),
                normals.get(j),
            ) else {
                continue;
            };
            let d = *pj - *pi;
            let dd = d.dot(d);
            if dd < 1e-18 {
                continue;
            }
            let kappa = ((*nj - *ni).dot(d) / dd).abs();
            if kappa > 1e-6 && best.is_none_or(|b| 1.0 / kappa < b.0) {
                *best = Some((1.0 / kappa, (*pi + *pj) * 0.5));
            }
        }
    }
    found
}

/// The minimum radius per face of a display mesh, from its normals' turn: face `face` alone, or every face the
/// mesh labels (at most `limit` of them).
#[must_use]
pub fn mesh_minimum_radii(
    mesh: &cad_mesh::Mesh,
    face: Option<u32>,
    limit: u32,
) -> Vec<Option<(f64, Vec3)>> {
    let (first, count) = match face {
        Some(f) => (f, 1),
        None => (
            0,
            mesh.tri_face
                .iter()
                .copied()
                .max()
                .map_or(0, |f| f.saturating_add(1))
                .min(limit),
        ),
    };
    face_min_radius(
        &mesh.positions,
        &mesh.normals,
        mesh.triangles.iter().zip(&mesh.tri_face),
        first,
        count,
    )
}
