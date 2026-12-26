//! Inspect Convert Mesh's Reconstruct groups without building a solid.
//! The two separate walls exercise only the painting stage.
mod sources;

use cad_geom::det::DetMath;
use solidcraft_feature_mesh_fit::untessellator::{
    mesh::Mesh,
    paint::{Painted, auto_paint_watched},
    watch::Watch,
};

const SIDES: usize = 64;

// Two closed cylinders of radius 3 mm with axes 12 mm apart. Interleave
// their facets so neither wall is a contiguous range in the source.
fn sample() -> Result<Mesh, String> {
    let mut flat = Vec::new();
    for i in 0..SIDES {
        for x in [0.0, 12.0] {
            let rim = |j: usize, z: f64| {
                let angle = std::f64::consts::TAU * (j % SIDES) as f64 / SIDES as f64;
                [x + 3.0 * angle.det_cos(), 3.0 * angle.det_sin(), z]
            };
            let (a, b) = (rim(i, 0.0), rim(i + 1, 0.0));
            let (c, d) = (rim(i, 10.0), rim(i + 1, 10.0));
            for face in [[a, b, d], [a, d, c], [[x, 0.0, 0.0], b, a], [[x, 0.0, 10.0], c, d]] {
                flat.extend(face.into_iter().flatten());
            }
        }
    }
    let mut mesh = Mesh::new(flat)?;
    mesh.set_tolerance(0.01)?;
    Ok(mesh)
}

fn paint(mesh: &Mesh) -> Result<Painted, String> {
    auto_paint_watched(mesh, &Watch::none()).map_err(|error| error.to_string())
}

fn main() -> Result<(), String> {
    let mesh = sample()?;
    let painted = paint(&mesh)?;
    let sources = sources::collect(&painted, mesh.count)?;
    for (ids, surface) in &sources.groups {
        println!("{surface:?} {ids:?}");
    }
    println!("unassigned {:?}", sources.unassigned);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_feature_mesh_fit::untessellator::surface::Surface;

    #[test]
    fn equal_radii_keep_their_own_source_triangles() {
        let mesh = sample().unwrap();
        let painted = paint(&mesh).unwrap();
        let sources = sources::collect(&painted, mesh.count).unwrap();
        let mut walls = Vec::new();
        for (ids, surface) in &sources.groups {
            if let Some(Surface::Cylinder { point, radius, .. }) = surface {
                assert!((radius - 3.0).abs() < 0.01);
                walls.push((point[0], ids));
            }
        }
        assert_eq!(walls.len(), 2);
        for (offset, (x, ids)) in [0, 4].into_iter().zip(walls) {
            assert!((x - if offset == 0 { 0.0 } else { 12.0 }).abs() < 0.01);
            let expected: Vec<_> = (0..SIDES).flat_map(|i| [8 * i + offset, 8 * i + offset + 1]).collect();
            assert_eq!(ids, &expected);
        }
    }

    #[test]
    fn an_unassigned_triangle_keeps_its_slot() {
        let mut painted = paint(&sample().unwrap()).unwrap();
        let n = painted.owner.len();
        let id = usize::try_from(painted.owner[1]).unwrap();
        painted.groups[id].tris.retain(|&t| t != 1);
        painted.owner[1] = -1;
        painted.unpainted += 1;
        let before = sources::collect(&painted, n).unwrap();
        assert_eq!(before.unassigned, [1]);
        assert_eq!(before.groups[0].0[..2], [0, 8]);
        painted.groups.reverse();
        for (index, group) in painted.groups.iter_mut().enumerate() {
            group.id = index;
            group.tris.reverse();
            for &t in &group.tris {
                painted.owner[t] = index as i64;
            }
        }
        assert_eq!(sources::collect(&painted, n).unwrap(), before);
    }

    #[test]
    fn inconsistent_source_data_is_refused() {
        let mut painted = paint(&sample().unwrap()).unwrap();
        let n = painted.owner.len();
        assert!(sources::collect(&painted, n - 1).is_err());
        let id = usize::try_from(painted.owner[0]).unwrap();
        let ids = &mut painted.groups[id].tris;
        let original = ids[1];
        ids[1] = ids[0];
        assert!(sources::collect(&painted, n).is_err());
        painted.groups[id].tris[1] = original;
        painted.owner[0] = i64::MAX;
        assert!(sources::collect(&painted, n).is_err());
    }
}
