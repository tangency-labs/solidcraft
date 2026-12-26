//! SolidCore implements the path and cage geometry behind a pipe feature.
use super::Solidcore;
use solidcore_ops::form_pipe;
use solidcraft_kernel_api::Vec3;
use solidcraft_kernel_api::pipe::{CagePiece, JunctionPort, PipeEnd, PipeGeometry, PipeRefused, PreparedPaths, SweptCage};

fn refused(error: impl std::fmt::Display) -> PipeRefused {
    PipeRefused(error.to_string())
}

impl PipeGeometry for Solidcore {
    fn prepare_network(&self, paths: &[&[Vec3]]) -> Result<PreparedPaths, PipeRefused> {
        let prepared = form_pipe::prepare_network(paths).map_err(refused)?;
        Ok(PreparedPaths { paths: prepared.paths, nodes: prepared.nodes, ends: prepared.ends })
    }

    fn sample(&self, paths: &[(&[Vec3], bool)], average: usize, minimum: usize) -> Result<Vec<Vec3>, PipeRefused> {
        form_pipe::sample(paths, average, minimum).map_err(refused)
    }

    fn clearance(&self, chords: &[([Vec3; 2], f64)]) -> Result<f64, PipeRefused> {
        form_pipe::clearance(chords).map_err(refused)
    }

    fn trim(&self, points: &[Vec3], start: f64, end: f64) -> Result<Vec<Vec3>, PipeRefused> {
        form_pipe::trim(points, start, end).map_err(refused)
    }

    fn sweep(
        &self,
        points: &[Vec3],
        radius: f64,
        density: usize,
        closed: bool,
        ends: [PipeEnd; 2],
        directions: [Option<Vec3>; 2],
    ) -> Result<SweptCage, PipeRefused> {
        let ends = ends.map(|end| match end {
            PipeEnd::Open => form_pipe::End::Open,
            PipeEnd::Soft => form_pipe::End::Soft,
            PipeEnd::Flat => form_pipe::End::Flat,
            PipeEnd::Round => form_pipe::End::Round,
            PipeEnd::Point => form_pipe::End::Point,
        });
        let sweep = form_pipe::sweep(points, radius, density, closed, ends, directions).map_err(refused)?;
        Ok(SweptCage {
            cage: CagePiece { points: sweep.cage.points, faces: sweep.cage.faces },
            ends: sweep.ends,
            tangents: sweep.tangents,
            sharp_edges: sweep.sharp_edges,
            sharp_points: sweep.sharp_points,
        })
    }

    fn outward_port(&self, tangent: Vec3, end: usize) -> Result<Vec3, PipeRefused> {
        form_pipe::outward_port(tangent, end).map_err(refused)
    }

    fn junction(&self, points: &[Vec3], faces: usize, center: Vec3, ports: Vec<JunctionPort>, density: usize) -> Result<CagePiece, PipeRefused> {
        let ports = ports
            .into_iter()
            .map(|p| form_pipe::JunctionPort { direction: p.direction, ring: p.ring, radius: p.radius, reverse: p.reverse })
            .collect::<Vec<_>>();
        let cage = form_pipe::append_junction(points, faces, center, &ports, density).map_err(refused)?;
        Ok(CagePiece { points: cage.points, faces: cage.faces })
    }
}
