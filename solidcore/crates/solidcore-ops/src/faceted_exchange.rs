//! Source-facet and swept-profile operations for file interchange.

pub use solidcore::faceted_exchange::*;

use solidcore::faceted_exchange::faces::{flat_faces, FaceRefusal, Faces};
use solidcore_record::facets::{Closure, Component};

/// The shells an edge-connected part of a mesh is written as, its points from `positions`: one
/// shell of the flat faces its facets tile at `precision`, or, for a non-manifold part, a shell
/// of each facet on its own. Shells without a face are left out.
pub fn component_shells(
    positions: &[[f64; 3]],
    component: &Component,
    precision: f64,
) -> Result<Vec<Faces>, FaceRefusal> {
    let groups: Vec<&[[u32; 3]]> = if component.closure == Closure::NonManifold {
        component
            .triangles
            .iter()
            .map(std::slice::from_ref)
            .collect()
    } else {
        vec![component.triangles.as_slice()]
    };
    let mut shells = Vec::new();
    for group in groups {
        let shell = flat_faces(positions, group, precision)?;
        if !shell.polygons.is_empty() {
            shells.push(shell);
        }
    }
    Ok(shells)
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::facets::components;

    const PRECISION: f64 = 1e-3;

    #[test]
    fn a_closed_part_is_one_shell_and_a_non_manifold_one_a_shell_per_facet() {
        // A tetrahedron, and apart from it three triangles on one edge.
        let mut positions = vec![[0., 0., 0.], [1., 0., 0.], [0., 1., 0.], [0., 0., 1.]];
        positions.extend([
            [5., 0., 0.],
            [6., 0., 0.],
            [5., 1., 0.],
            [5., -1., 0.],
            [5., 0., 1.],
        ]);
        let triangles = [
            [0, 2, 1],
            [0, 1, 3],
            [1, 2, 3],
            [2, 0, 3],
            [4, 5, 6],
            [5, 4, 7],
            [4, 5, 8],
        ];
        let parts = components(&triangles);
        let closures: Vec<_> = parts.iter().map(|p| p.closure).collect();
        assert_eq!(closures, [Closure::Closed, Closure::NonManifold]);
        let closed = component_shells(&positions, &parts[0], PRECISION).unwrap();
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].polygons.len(), 4);
        let fan = component_shells(&positions, &parts[1], PRECISION).unwrap();
        assert_eq!(fan.len(), 3);
        assert!(fan.iter().all(|shell| shell.polygons.len() == 1));
    }

    #[test]
    fn a_part_with_no_face_has_no_shell() {
        let positions = [[0., 0., 0.], [1., 0., 0.]];
        let parts = components(&[[0, 0, 1]]);
        assert!(component_shells(&positions, &parts[0], PRECISION)
            .unwrap()
            .is_empty());
    }
}
