//! The path and cage geometry behind a pipe feature, over scx's pipe networks
//! (`scx_forms::pipe`): main's `PipeGeometry` (kernel-api `pipe`), which solidcore's adapter
//! answered from `solidcore_ops::form_pipe`.

use solidcraft_kernel_api::Vec3;
use solidcraft_kernel_api::pipe::{CagePiece, JunctionPort, PipeEnd, PipeGeometry, PipeRefused, PreparedPaths, SweptCage};

use super::ScxKernel;
use crate::scx_values::{of_point3, of_vector3, point3, vector3};
use scx_forms::pipe;
use scx_num::vector3d::Point3;

fn refused(error: impl std::fmt::Display) -> PipeRefused {
    PipeRefused(error.to_string())
}

fn points(p: &[Vec3]) -> Vec<Point3> {
    p.iter().copied().map(point3).collect()
}

fn of_points(p: Vec<Point3>) -> Vec<Vec3> {
    p.into_iter().map(of_point3).collect()
}

/// Main's end shapes (#38687) from scx's flat caps, which are the soft ones: a flat end is the same
/// grid behind a sharp rim. A round one's grid points are put on the half sphere about the end's
/// middle, a point a fraction `d` of the way out at `d` of a quarter turn from its pole; a pointed
/// one's are drawn `radius (1 - d)` out along the path, to a tip.
fn shape_ends(swept: &mut SweptCage, radius: f64, density: usize, ends: [PipeEnd; 2]) -> Result<(), PipeRefused> {
    use solidcraft_geom::Vec3Geom as _;
    use solidcraft_math::det::DetMath as _;
    let lost = || PipeRefused("pipe cap lost a grid vertex".into());
    // scx appends each closed end's inner grid points after the rings, row by row, the first end's
    // before the last's; the middle one is halfway through.
    let inner = (2 * density - 1) * (2 * density - 1);
    let caps = ends.iter().filter(|end| **end != PipeEnd::Open).count();
    let mut from = swept.cage.points.len().checked_sub(caps * inner).ok_or_else(lost)?;
    for (at_start, (end, ring)) in [true, false].into_iter().zip(ends.into_iter().zip(&swept.ends)) {
        if end == PipeEnd::Open {
            continue;
        }
        let grid = from..from + inner;
        from = grid.end;
        let middle = grid.start + inner / 2;
        match end {
            PipeEnd::Open | PipeEnd::Soft => {}
            PipeEnd::Flat => swept.sharp_edges.extend(ring.iter().zip(ring.iter().cycle().skip(1)).map(|(&a, &b)| [a, b])),
            PipeEnd::Round | PipeEnd::Point => {
                let center = *swept.cage.points.get(middle).ok_or_else(lost)?;
                let [first, last] = swept.tangents;
                let outward = if at_start { -first } else { last };
                for p in swept.cage.points.get_mut(grid).ok_or_else(lost)? {
                    let across = *p - center;
                    let d = across.len() / radius;
                    *p = if end == PipeEnd::Point {
                        *p + outward * (radius * (1.0 - d))
                    } else {
                        let polar = std::f64::consts::FRAC_PI_2 * d;
                        let out = if d > 0.0 { polar.det_sin() / d } else { 0.0 };
                        center + across * out + outward * (radius * polar.det_cos())
                    };
                }
                if end == PipeEnd::Point {
                    swept.sharp_points.push(middle);
                }
            }
        }
    }
    Ok(())
}

impl PipeGeometry for ScxKernel {
    fn prepare_network(&self, paths: &[&[Vec3]]) -> Result<PreparedPaths, PipeRefused> {
        let prepared = pipe::prepare_network(paths.iter().map(|p| points(p)).collect()).map_err(refused)?;
        Ok(PreparedPaths { paths: prepared.paths.into_iter().map(of_points).collect(), nodes: of_points(prepared.nodes), ends: prepared.ends })
    }

    fn sample(&self, paths: &[(&[Vec3], bool)], average: usize, minimum: usize) -> Result<Vec<Vec3>, PipeRefused> {
        let owned: Vec<(Vec<Point3>, bool)> = paths.iter().map(|(p, forward)| (points(p), *forward)).collect();
        let borrowed: Vec<(&[Point3], bool)> = owned.iter().map(|(p, forward)| (p.as_slice(), *forward)).collect();
        pipe::sample(&borrowed, average, minimum).map(of_points).map_err(refused)
    }

    fn clearance(&self, chords: &[([Vec3; 2], f64)]) -> Result<f64, PipeRefused> {
        let chords: Vec<([Point3; 2], f64)> = chords.iter().map(|([a, b], d)| ([point3(*a), point3(*b)], *d)).collect();
        pipe::clearance(&chords).map_err(refused)
    }

    fn trim(&self, points_in: &[Vec3], start: f64, end: f64) -> Result<Vec<Vec3>, PipeRefused> {
        pipe::trim(&points(points_in), start, end).map(of_points).map_err(refused)
    }

    fn sweep(&self, points_in: &[Vec3], radius: f64, density: usize, closed: bool, ends: [PipeEnd; 2]) -> Result<SweptCage, PipeRefused> {
        let sweep = pipe::sweep::tube(&points(points_in), radius, density, closed, ends.map(|end| end != PipeEnd::Open)).map_err(refused)?;
        let tangents = sweep.tangents.map(of_vector3);
        let mut out = SweptCage {
            cage: CagePiece { points: of_points(sweep.cage.points), faces: sweep.cage.faces },
            ends: sweep.ends,
            tangents,
            sharp_edges: Vec::new(),
            sharp_points: Vec::new(),
        };
        if !closed {
            shape_ends(&mut out, radius, density, ends)?;
        }
        Ok(out)
    }

    fn outward_port(&self, tangent: Vec3, end: usize) -> Result<Vec3, PipeRefused> {
        pipe::outward_port(vector3(tangent), end).map(of_vector3).map_err(refused)
    }

    fn junction(&self, points_in: &[Vec3], faces: usize, center: Vec3, ports: Vec<JunctionPort>, density: usize) -> Result<CagePiece, PipeRefused> {
        // scx's ports carry each ring control's coordinates beside its index.
        let ports = ports
            .into_iter()
            .map(|p| {
                let ring = p
                    .ring
                    .iter()
                    .map(|&i| {
                        points_in
                            .get(i)
                            .map(|v| (i, point3(*v)))
                            .ok_or_else(|| PipeRefused(format!("pipe junction ring control {i} is not in the cage")))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(pipe::junction::Port { direction: vector3(p.direction), ring, radius: p.radius, reverse: p.reverse })
            })
            .collect::<Result<Vec<_>, PipeRefused>>()?;
        let cage = pipe::junction::append_geometry(points_in.len(), faces, point3(center), &ports, density).map_err(refused)?;
        Ok(CagePiece { points: of_points(cage.points), faces: cage.faces })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_geom::Vec3Geom as _;

    /// A pipe of radius 5 from (0, 0, 0) to (30, 0, 0) with these ends.
    fn straight(ends: [PipeEnd; 2], density: usize) -> SweptCage {
        let path = [Vec3::ZERO, Vec3::new(15.0, 0.0, 0.0), Vec3::new(30.0, 0.0, 0.0)];
        ScxKernel.sweep(&path, 5.0, density, false, ends).unwrap()
    }

    /// Main's end shapes (#38687), each on the soft end's grid: a flat one keeps every point and
    /// has the ring as its sharp rim; a pointed one's tip and a round one's pole are one radius
    /// past the end; a round one's grid is on the half sphere of the pipe's radius about the end,
    /// and a pointed one's in the cone; an open end adds nothing.
    #[test]
    fn a_pipes_ends_take_their_shapes() {
        for density in [1, 2, 3] {
            let rings = 3 * 8 * density;
            let inner = (2 * density - 1) * (2 * density - 1);
            let soft = straight([PipeEnd::Soft; 2], density);
            assert_eq!(soft.cage.points.len(), rings + 2 * inner);
            assert!(soft.sharp_edges.is_empty() && soft.sharp_points.is_empty());

            let flat = straight([PipeEnd::Open, PipeEnd::Flat], density);
            assert_eq!(flat.cage.points[..rings], soft.cage.points[..rings]);
            assert_eq!(flat.cage.points[rings..], soft.cage.points[rings + inner..]);
            assert_eq!(flat.sharp_edges.len(), 8 * density);
            assert!(flat.sharp_edges.iter().flatten().all(|i| flat.ends[1].contains(i)));

            for (end, x, out) in [(0, 0.0, -1.0), (1, 30.0, 1.0)] {
                let grid = rings + end * inner..rings + (end + 1) * inner;
                let middle = grid.start + inner / 2;
                let (at, tip) = (Vec3::new(x, 0.0, 0.0), Vec3::new(x + out * 5.0, 0.0, 0.0));
                let round = straight([PipeEnd::Round; 2], density);
                assert!(round.cage.points[middle].dist(tip) < 1e-12);
                for p in &round.cage.points[grid.clone()] {
                    assert!((p.dist(at) - 5.0).abs() < 1e-12 && (p.x - x) * out > 0.0, "{p:?}");
                }
                let point = straight([PipeEnd::Point; 2], density);
                assert_eq!(point.sharp_points[end], middle);
                assert!(point.cage.points[middle].dist(tip) < 1e-12);
                for p in &point.cage.points[grid.clone()] {
                    let across = Vec3::new(0.0, p.y, p.z).len();
                    assert!((across + (p.x - x) * out - 5.0).abs() < 1e-12, "{p:?}");
                }
            }
        }
    }
}
