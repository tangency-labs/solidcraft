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
}
