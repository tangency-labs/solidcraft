//! solidcore's faces about an axis and surfaces carried on ([`SurfaceAxes`]): the calls of this
//! crate's surface-kind module, with solidcore-ops' axis values moved to kernel-api's.

use solidcore_ops::axial_section as ops;
use solidcore_record::brep::Surface;
use solidcore_record::{Plane, Vec3};
use solidcraft_geom::Aabb3;
use solidcraft_kernel_api::FaceExact;
use solidcraft_kernel_api::axes::{AxialPiece, AxialSectionLine, AxisSpread, CommonAxis, SurfaceAxes};
use solidcraft_kernel_api::face_surface::FaceSurface;

use super::Solidcore;
use crate::Result;
use crate::body::Body;
use crate::surface_kind as sk;

fn piece(p: ops::AxialPiece) -> AxialPiece {
    match p {
        ops::AxialPiece::Line { start, end } => AxialPiece::Line { start, end },
        ops::AxialPiece::Arc { centre, start, end } => AxialPiece::Arc { centre, start, end },
        ops::AxialPiece::Circle { centre, radius } => AxialPiece::Circle { centre, radius },
    }
}

fn ops_piece(p: AxialPiece) -> ops::AxialPiece {
    match p {
        AxialPiece::Line { start, end } => ops::AxialPiece::Line { start, end },
        AxialPiece::Arc { centre, start, end } => ops::AxialPiece::Arc { centre, start, end },
        AxialPiece::Circle { centre, radius } => ops::AxialPiece::Circle { centre, radius },
    }
}

fn pieces(found: Result<Option<Vec<ops::AxialPiece>>>) -> Result<Option<Vec<AxialPiece>>> {
    found.map(|o| o.map(|v| v.into_iter().map(piece).collect()))
}

impl SurfaceAxes for Solidcore {
    fn axial_face_section(&self, body: &Body, face: usize, plane: &Plane) -> Result<Option<Vec<AxialPiece>>> {
        pieces(sk::axial_face_section(body, face, plane))
    }

    fn revolved_face_section(&self, body: &Body, face: usize, plane: &Plane) -> Result<Option<Vec<AxialPiece>>> {
        pieces(sk::revolved_face_section(body, face, plane))
    }

    fn axial_section_lines(&self, body: &Body, face: usize, plane: &Plane) -> Result<Option<Vec<AxialSectionLine>>> {
        let lines = sk::axial_section_lines(body, face, plane)?;
        Ok(lines.map(|lines| {
            lines.into_iter().map(|l| AxialSectionLine { ends: l.ends, outward: l.outward, edges: l.edges, on_cylinder: l.on_cylinder }).collect()
        }))
    }

    fn weld_section_ends(&self, body: &Body, found: &mut [AxialPiece]) {
        let mut welded: Vec<ops::AxialPiece> = found.iter().copied().map(ops_piece).collect();
        sk::weld_section_ends(body, &mut welded);
        for (slot, p) in found.iter_mut().zip(welded) {
            *slot = piece(p);
        }
    }

    fn common_axis(&self, faces: &[(&Body, usize)]) -> Result<CommonAxis> {
        Ok(match sk::common_axis(faces)? {
            ops::CommonAxis::About { origin, axis, by } => CommonAxis::About { origin, axis, by },
            ops::CommonAxis::Undetermined => CommonAxis::Undetermined,
            ops::CommonAxis::NotAbout { face } => CommonAxis::NotAbout { face },
            ops::CommonAxis::Unproved { face } => CommonAxis::Unproved { face },
        })
    }

    fn revolution_axis(&self, body: &Body) -> Result<Option<([f64; 3], [f64; 3])>> {
        sk::revolution_axis(body)
    }

    fn faces_about_axis(&self, body: &Body, faces: &[usize], on: Vec3, dir: Vec3) -> Result<AxisSpread> {
        let ops::AxisSpread { near, far, gap, lean } = sk::faces_about_axis(body, faces, on, dir)?;
        Ok(AxisSpread { near, far, gap, lean })
    }

    fn points_round_axis(&self, on: Vec3, dir: Vec3, level: f64, radius: f64, count: usize) -> Option<Vec<Vec3>> {
        sk::points_round_axis(on, dir, level, radius, count)
    }

    fn extended_levels(&self, surface: &FaceSurface, plane: &Plane, points: &[Vec3]) -> Vec<f64> {
        sk::extended_levels(surface, plane, points)
    }

    fn meeting_levels(&self, surface: &FaceSurface, plane: &Plane, points: &[Vec3]) -> Vec<f64> {
        sk::meeting_levels(surface, plane, points)
    }

    fn meeting_levels_on_axis(&self, surface: &FaceSurface, on: Vec3, dir: Vec3) -> Option<Vec<f64>> {
        sk::meeting_levels_on_axis(surface, on, dir)
    }

    fn same_surface(&self, a: &FaceSurface, b: &FaceSurface, tol: f64, region: &Aabb3) -> bool {
        sk::same_surface(a, b, tol, region)
    }

    fn same_exact_surface(&self, a: &FaceExact, b: &FaceExact, tol: f64) -> bool {
        sk::same_exact_surface(a, b, tol)
    }

    fn turns_about(&self, surface: &Surface, origin: Vec3, axis: Vec3, tol: f64, reach: f64) -> bool {
        sk::turns_about(surface, origin, axis, tol, reach)
    }

    fn face_neighbours(&self, body: &Body, face: usize) -> Vec<usize> {
        sk::face_neighbours(body, face)
    }

    fn walls_draft_to(&self, body: &Body, face: usize) -> Option<Option<f64>> {
        sk::walls_draft_to(body, face)
    }
}
