//! Faceted screw sweeps on plain points, for mesh bodies and reference inputs.

use crate::det::DetMath;
use crate::plane_geom::PlaneGeom;
use crate::vec_geom::Vec3Geom;
use cad_mesh::Mesh;
use cad_values::{Plane, Vec2, Vec3};

/// Rotate `v` about the unit axis `k` by `ang` (Rodrigues).
fn rot(v: Vec3, k: Vec3, ang: f64) -> Vec3 {
    v * ang.det_cos() + k.cross(v) * ang.det_sin() + k * (k.dot(v) * (1.0 - ang.det_cos()))
}

/// Sweep a convex polygon by screw motion into a closed, outward-wound mesh.
/// Retains the historical station layout and cap triangulation.
///
/// # Errors
/// Returns the invalid parameter's description for an unusable axis or sampling range.
pub fn sweep_helix_mesh(
    plane: &Plane,
    polygon: &[Vec2],
    axis_origin: Vec3,
    axis: Vec3,
    pitch: f64,
    turns: f64,
    stations: usize,
) -> Result<Mesh, &'static str> {
    let k = axis.normalized().ok_or("helix axis")?;
    let m = polygon.len();
    if !(pitch.is_finite()
        && turns.is_finite()
        && turns > 0.0
        && turns <= 200.0
        && (3..=64).contains(&m)
        && (8..=720).contains(&stations))
    {
        return Err("helix mesh: turns in (0, 200], 3…64 corners, 8…720 stations");
    }
    let n = (turns * stations as f64).ceil() as usize;
    let total = std::f64::consts::TAU * turns;
    let mut mesh = Mesh::default();
    for i in 0..=n {
        let a = total * i as f64 / n as f64;
        for q in polygon {
            let w = plane.to_world(*q);
            mesh.positions.push(
                axis_origin + rot(w - axis_origin, k, a) + k * (pitch * a / std::f64::consts::TAU),
            );
        }
    }
    let id = |i: usize, j: usize| u32::try_from(i * m + j % m).unwrap_or(0);
    for i in 0..n {
        for j in 0..m {
            mesh.triangles
                .push([id(i, j), id(i + 1, j), id(i + 1, j + 1)]);
            mesh.triangles
                .push([id(i, j), id(i + 1, j + 1), id(i, j + 1)]);
        }
    }
    for j in 1..m - 1 {
        mesh.triangles.push([id(0, 0), id(0, j), id(0, j + 1)]);
        mesh.triangles.push([id(n, 0), id(n, j + 1), id(n, j)]);
    }
    mesh.tri_face = vec![0; mesh.triangles.len()];
    // Keep the historical signed-volume winding rule, including the origin-based
    // sum when the mesh has no certified closed-surface measurement.
    let volume = crate::mass::closed_surface_volume(&mesh.positions, mesh.triangle_indices())
        .map_or_else(
            || {
                mesh.triangles
                    .iter()
                    .filter_map(|t| {
                        let [a, b, c] = *t;
                        Some(
                            mesh.positions.get(a as usize)?.dot(
                                mesh.positions
                                    .get(b as usize)?
                                    .cross(*mesh.positions.get(c as usize)?),
                            ),
                        )
                    })
                    .sum::<f64>()
                    / 6.0
            },
            |(volume, _)| volume,
        );
    if volume < 0.0 {
        for t in &mut mesh.triangles {
            t.swap(1, 2);
        }
    }
    Ok(mesh)
}
