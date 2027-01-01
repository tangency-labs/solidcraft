//! A live plugin screen's picture as renderable geometry: a thin sheet over its face, and the
//! planar frame that maps the picture onto it (top left at (0, 0), bottom right at (1, 1)).

use solidcraft_geom::Mesh;

use crate::job::textures::PlanarFrame;

/// The sheet for a picture laid out as `tiles` (each one's corners: bottom left, bottom right, top
/// right, top left), two triangles a tile, and the frame of `plane` (the picture's top left corner,
/// the vector across it and the one down it, in mm). Every vertex faces out of the face. None for
/// no tiles, a corner that isn't finite, or a rectangle that isn't one.
pub fn screen_sheet(tiles: &[[[f32; 3]; 4]], plane: [[f64; 3]; 3]) -> Option<(Mesh, PlanarFrame)> {
    let [origin, across, down] = plane;
    let frame = PlanarFrame { origin, u: across, v: down };
    frame.validate().ok()?;
    // Out of the face: down x across, for a picture seen from the front.
    let n = [down[1] * across[2] - down[2] * across[1], down[2] * across[0] - down[0] * across[2], down[0] * across[1] - down[1] * across[0]];
    let len = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(1e-12);
    let normal = n.map(|c| c / len);
    let mut mesh = Mesh::default();
    for corners in tiles {
        if corners.iter().flatten().any(|c| !c.is_finite()) {
            return None;
        }
        let at = u32::try_from(mesh.positions.len()).ok()?;
        for corner in corners {
            mesh.positions.push(corner.map(f64::from).into());
            mesh.normals.push(normal.into());
        }
        mesh.triangles.push([at, at + 1, at + 2]);
        mesh.triangles.push([at, at + 2, at + 3]);
        mesh.tri_face.extend([0, 0]);
    }
    (!mesh.triangles.is_empty()).then_some((mesh, frame))
}

/// The sheet for a face decal laid out on `corners` (bottom left, bottom right, top right, top
/// left, already lifted slightly along the outward `normal` in mm), optionally clipped to `cover`
/// triangles in world coordinates that arrive already wound to face `normal`. Every vertex uses
/// `normal`; when `flip_winding` is true (e.g. a mirrored decal whose corner order runs clockwise
/// from outside), the unclipped quad's triangle winding is reversed so front-facing rays still
/// meet `normal`. `None` for non-finite inputs, empty cover triangles, or a non-rectangular frame.
pub fn decal_sheet(corners: [[f64; 3]; 4], normal: [f64; 3], flip_winding: bool, cover: Option<&[[[f64; 3]; 3]]>) -> Option<(Mesh, PlanarFrame)> {
    if corners.iter().flatten().chain(normal.iter()).any(|c| !c.is_finite()) {
        return None;
    }
    let [bl, br, _, tl] = corners;
    let across = [br[0] - bl[0], br[1] - bl[1], br[2] - bl[2]];
    let down = [bl[0] - tl[0], bl[1] - tl[1], bl[2] - tl[2]];
    let frame = PlanarFrame { origin: tl, u: across, v: down };
    frame.validate().ok()?;
    let n = normal.into();
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut triangles = Vec::new();
    let mut tri_face = Vec::new();
    match cover {
        Some(tris) => {
            if tris.is_empty() {
                return None;
            }
            for tri in tris {
                if tri.iter().flatten().any(|c| !c.is_finite()) {
                    return None;
                }
                let at = u32::try_from(positions.len()).ok()?;
                for point in tri {
                    positions.push((*point).into());
                    normals.push(n);
                }
                triangles.push([at, at + 1, at + 2]);
                tri_face.push(0);
            }
        }
        None => {
            for corner in corners {
                positions.push(corner.into());
                normals.push(n);
            }
            if flip_winding {
                triangles.push([0, 2, 1]);
                triangles.push([0, 3, 2]);
            } else {
                triangles.push([0, 1, 2]);
                triangles.push([0, 2, 3]);
            }
            tri_face.extend([0, 0]);
        }
    }
    let mesh = Mesh { positions, normals, triangles, tri_face, ..Mesh::default() };
    Some((mesh, frame))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// The sheet covers the picture once: its top left corner is the picture's (0, 0) and its
    /// bottom right (1, 1), and it faces out of the face.
    #[test]
    fn a_screen_sheet_maps_its_picture_corner_to_corner() {
        // A 40 x 20 rectangle facing -Y at y = -0.1.
        let tiles = [[[0.0, -0.1, 0.0], [40.0, -0.1, 0.0], [40.0, -0.1, 20.0], [0.0, -0.1, 20.0]]];
        let (mesh, frame) = screen_sheet(&tiles, [[0.0, -0.1, 20.0], [40.0, 0.0, 0.0], [0.0, 0.0, -20.0]]).unwrap();
        assert_eq!(mesh.triangles.len(), 2);
        let uv = |p: [f64; 3]| frame.uv(p.into()).unwrap();
        let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9;
        assert!(near(uv([0.0, -0.1, 20.0]), [0.0, 0.0]), "top left");
        assert!(near(uv([40.0, -0.1, 0.0]), [1.0, 1.0]), "bottom right");
        assert!(mesh.normals[0].y < -0.99, "faces -Y, out of the face");
        assert!(screen_sheet(&[], [[0.0; 3], [40.0, 0.0, 0.0], [0.0, 0.0, -20.0]]).is_none());
    }

    #[test]
    fn a_decal_sheet_maps_corners_flips_winding_and_clips_cover() {
        let corners = [[0.0, 0.0, 10.01], [20.0, 0.0, 10.01], [20.0, 10.0, 10.01], [0.0, 10.0, 10.01]];
        let (mesh, frame) = decal_sheet(corners, [0.0, 0.0, 1.0], false, None).unwrap();
        assert_eq!(mesh.triangles, vec![[0, 1, 2], [0, 2, 3]]);
        let uv = |p: [f64; 3]| frame.uv(p.into()).unwrap();
        let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9;
        assert!(near(uv(corners[3]), [0.0, 0.0]), "top left maps to (0, 0)");
        assert!(near(uv(corners[1]), [1.0, 1.0]), "bottom right maps to (1, 1)");
        assert_eq!(mesh.normals[0], [0.0, 0.0, 1.0].into());

        // Mirrored decal keeps outward normal and flips triangle winding.
        let mirrored = [corners[1], corners[0], corners[3], corners[2]];
        let (flipped, f_frame) = decal_sheet(mirrored, [0.0, 0.0, 1.0], true, None).unwrap();
        assert_eq!(flipped.triangles, vec![[0, 2, 1], [0, 3, 2]]);
        assert_eq!(flipped.normals[0], [0.0, 0.0, 1.0].into());
        assert!(near(f_frame.uv(mirrored[3].into()).unwrap(), [0.0, 0.0]));

        // Clipped cover triangles replace the full quad and arrive already outward-wound, so
        // `flip_winding` does not reverse them.
        let cover = [[[0.0, 0.0, 10.01], [10.0, 0.0, 10.01], [10.0, 10.0, 10.01]]];
        let (clipped, _) = decal_sheet(corners, [0.0, 0.0, 1.0], false, Some(&cover)).unwrap();
        assert_eq!(clipped.triangles, vec![[0, 1, 2]]);
        let (flipped_clipped, _) = decal_sheet(mirrored, [0.0, 0.0, 1.0], true, Some(&cover)).unwrap();
        assert_eq!(flipped_clipped.triangles, vec![[0, 1, 2]]);
        assert!(decal_sheet(corners, [0.0, 0.0, 1.0], false, Some(&[])).is_none());
    }
}
