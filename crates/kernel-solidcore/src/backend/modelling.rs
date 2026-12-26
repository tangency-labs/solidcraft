//! solidcore's body-making operations ([`Modelling`]): each the call this crate made before the
//! interface existed.

use solidcore_record::brep::history::FaceProv;
use solidcore_record::{Loop2, Plane, Region2, Vec3};
use solidcraft_kernel_api::assembly::Assembly;
use solidcraft_kernel_api::{
    Axis2, BoolOp, ChamferSide, ExtrudeSides, FilletTurn, FirstFace, Modelling, Primitive, RevolveSides, Taper, ThickWall, TrimKeep,
};
use solidcraft_kernel_api::{Helix, PathSpan, PointPath, RailFit, SweepOptions};

use crate::SplitTool;

use super::Solidcore;
use crate::Result;
use crate::body::Body;

impl Modelling for Solidcore {
    fn primitive(&self, p: &Primitive) -> Result<Body> {
        match *p {
            Primitive::Box { a, b } => crate::build::box_solid(a, b),
            Primitive::Cylinder { base, axis, radius, height } => crate::build::cylinder(base, axis, radius, height),
            Primitive::Sphere { center, radius } => crate::build::sphere(center, radius),
            Primitive::Torus { center, major, minor } => crate::build::torus(center, major, minor),
            Primitive::Wedge { corner, size, top_x, top_z } => crate::build::wedge(corner, size, top_x, top_z),
        }
    }

    fn extrude(&self, plane: &Plane, regions: &[Region2], start: f64, end: f64, sides: ExtrudeSides<'_>) -> Result<Vec<Body>> {
        match sides {
            ExtrudeSides::AsDrawn => crate::build::extrude(plane, regions, start, end),
            ExtrudeSides::Whole(one_curve) => crate::build::extrude_whole_sides(plane, regions, start, end, one_curve),
            ExtrudeSides::WholeWithKnots(joint_mult) => crate::build::extrude_whole_sides_with_knots(plane, regions, start, end, joint_mult),
        }
    }

    fn extrude_material(&self, plane: &Plane, regions: &[Region2], start: f64, end: f64) -> Result<Body> {
        crate::prism::extrude_planar_regions(plane, regions, start, end)
    }

    fn extrude_tapered(&self, plane: &Plane, region: &Region2, t: &Taper) -> Result<Body> {
        crate::build::extrude_tapered_between(plane, region, t.from, t.to, t.foot, t.dir_sign, t.angle, t.corner)
    }

    fn revolve(&self, plane: &Plane, regions: &[Region2], axis: Axis2, angle: f64, whole: bool, sides: RevolveSides<'_>) -> Result<Vec<Body>> {
        let (o, d) = (axis.origin, axis.dir);
        match sides {
            RevolveSides::AsDrawn if whole => crate::build::revolve_whole(plane, regions, o, d, angle),
            RevolveSides::AsDrawn => crate::build::revolve(plane, regions, o, d, angle),
            RevolveSides::JoinArcs => crate::build::revolve_joining_arcs(plane, regions, o, d, angle),
            RevolveSides::JoinFreeForm(one_curve) => crate::build::revolve_whole_sides(plane, regions, o, d, angle, one_curve),
            RevolveSides::JoinFreeFormWithKnots(joint_mult) => crate::build::revolve_whole_sides_with_knots(plane, regions, o, d, angle, joint_mult),
            RevolveSides::JoinArcsAndFreeForm(one_curve) => crate::build::revolve_joining_arcs_and_curves(plane, regions, o, d, angle, one_curve),
            RevolveSides::JoinArcsAndFreeFormWithKnots(joint_mult) => {
                crate::build::revolve_joining_arcs_and_curves_with_knots(plane, regions, o, d, angle, joint_mult)
            }
        }
    }

    fn mirror_symmetric(&self, parts: &[&Body], origin: Vec3, normal: Vec3) -> Result<Option<bool>> {
        crate::ops::mirror_symmetric(parts, origin, normal).map(Some)
    }

    fn boolean(&self, a: &Body, b: &Body, op: BoolOp) -> Result<Option<Body>> {
        crate::ops::boolean(a, b, op)
    }

    fn fillet(&self, body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<Body> {
        crate::blend::fillet_turning(body, edges, radius, turn)
    }

    fn fillet_removing(&self, body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
        crate::blend::fillet_removing(body, edges, radius, turn)
    }

    fn fillet_each(&self, body: &Body, edges: &[Vec3], radii: &[f64], turn: FilletTurn) -> Result<Body> {
        crate::blend::fillet_each(body, edges, radii, turn)
    }

    fn fillet_setback(&self, body: &Body, edges: &[Vec3], radius: f64, setbacks: &[(Vec3, f64)]) -> Result<Body> {
        crate::blend::fillet_setback(body, edges, radius, setbacks)
    }

    fn chamfer(&self, body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
        crate::blend::chamfer(body, edges, distance)
    }

    fn chamfer_carrying_face(&self, body: &Body, edges: &[Vec3], distance: f64) -> Result<Body> {
        crate::blend::chamfer_carrying_face(body, edges, distance)
    }

    fn chamfer_sides_carrying_face(&self, body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, first: impl Into<FirstFace>) -> Result<Body> {
        crate::blend::chamfer_sides_carrying_face(body, edges, d1, side, first)
    }

    fn chamfer_sides(&self, body: &Body, edges: &[Vec3], d1: f64, side: ChamferSide, flip: bool) -> Result<Body> {
        crate::blend::chamfer_sides(body, edges, d1, side, flip)
    }

    fn chamfer_end(&self, body: &Body, end: &solidcraft_kernel_api::EndChamfer) -> Result<Body> {
        crate::blend::chamfer_end(body, end)
    }

    fn shell(&self, body: &Body, open: &[Vec3], thickness: f64) -> Result<Body> {
        crate::polyhedron::shell(body, open, thickness)
    }

    fn shell_with_walls(&self, body: &Body, open: &[Vec3], thickness: f64) -> Result<(Body, Vec<ThickWall>)> {
        crate::polyhedron::shell_with_walls(body, open, thickness)
    }

    fn thicken(&self, sheet: &Body, thickness: f64, symmetric: bool) -> Result<Body> {
        crate::surfaces::thicken(sheet, thickness, symmetric)
    }

    fn offset_faces(&self, body: &Body, at: &[Vec3], distance: f64) -> Result<Body> {
        crate::polyhedron::offset_faces(body, at, distance)
    }

    fn transform_face(&self, body: &Body, at: Vec3, translate: Vec3, origin: Vec3, axis: Vec3, angle: f64) -> Result<Body> {
        crate::offset_backend::transform_face(body, at, translate, origin, axis, angle)
    }

    fn draft(&self, body: &Body, faces: &[Vec3], neutral: &Plane, pull: Vec3, angle: f64) -> Result<Body> {
        crate::polyhedron::draft(body, faces, neutral, pull, angle)
    }

    fn split_faces(&self, body: &Body, faces: &[usize], tool: &SplitTool<'_>) -> Result<(Body, Vec<usize>)> {
        crate::splitface::split_faces_with_map(body, faces, tool)
    }

    fn split_body(&self, body: &Body, tool: &SplitTool<'_>) -> Result<Vec<Body>> {
        crate::splitface::split_body(body, tool)
    }

    fn split_body_by_faces(&self, body: &Body, sheet: &Body, face: usize, faces: &[usize]) -> Result<Vec<Body>> {
        crate::splitface::split_body_by_faces(body, sheet, face, faces)
    }

    fn split_body_by_sheet_where_it_cuts(&self, body: &Body, sheet: &Body, face: usize) -> Result<Option<Vec<Body>>> {
        crate::splitface::split_body_by_sheet_where_it_cuts(body, sheet, face)
    }

    fn trim_keep(&self, body: &Body, tool: &SplitTool<'_>, keep: TrimKeep<'_>) -> Result<Body> {
        crate::surface_trim::trim_keep(body, tool, keep)
    }

    fn sweep(&self, plane: &Plane, region: &Region2, path: &[PathSpan], options: &SweepOptions, sides: ExtrudeSides<'_>) -> Result<Body> {
        let path = crate::sweep_api::segs(path)?;
        match sides {
            ExtrudeSides::AsDrawn => crate::build::sweep_with(plane, region, &path, options),
            ExtrudeSides::Whole(one_curve) => crate::build::sweep_whole_sides(plane, region, &path, options, one_curve),
            ExtrudeSides::WholeWithKnots(joint_mult) => crate::build::sweep_whole_sides_with_knots(plane, region, &path, options, joint_mult),
        }
    }

    fn sweep_points(&self, plane: &Plane, region: &Region2, path: &PointPath, options: &SweepOptions) -> Result<Body> {
        crate::point_path::sweep_point_path_with(plane, region, &crate::sweep_api::path_of_points(path)?, options)
    }

    fn sweep_helix(&self, plane: &Plane, region: &Region2, h: &Helix<'_>) -> Result<Body> {
        match h.law {
            None => crate::helix::sweep_helix(plane, region, h.origin, h.axis, h.pitch, h.turns),
            Some(law) => crate::helix::sweep_helix_radial(plane, region, h.origin, h.axis, h.pitch, h.turns, law, h.continuous_flanks),
        }
    }

    fn swept_volume(&self, body: &Body, motion: &solidcraft_kernel_api::sweep::SolidMotion) -> Result<Body> {
        crate::swept_volume::swept_volume(body, motion)
    }

    fn swept_volume_direct(&self, body: &Body, motion: &solidcraft_kernel_api::sweep::SolidMotion) -> Result<Body> {
        crate::swept_volume::swept_volume_direct(body, motion)
    }

    fn swept_parts(&self, body: &Body, motion: &solidcraft_kernel_api::sweep::SolidMotion) -> Result<Vec<Body>> {
        crate::swept_volume::swept_parts(body, motion)
    }

    fn swept_volume_along(&self, body: &Body, path: &[PathSpan]) -> Result<Body> {
        crate::swept_volume::swept_volume_along(body, path)
    }

    fn loft(&self, sections: &[(Plane, Loop2)], rails: &[Vec<Vec3>], fit: RailFit) -> Result<Body> {
        crate::build::loft_with_rails(sections, rails, fit)
    }

    fn loft_regions(&self, sections: &[(Plane, Region2)]) -> Result<Body> {
        crate::build::loft_regions(sections)
    }

    fn loft_to_point(&self, plane: &Plane, section: &Loop2, apex: Vec3, rails: &[Vec<Vec3>], fit: RailFit) -> Result<Body> {
        crate::helix::loft_to_point_with_rails(plane, section, apex, rails, fit)
    }

    fn loft_to_point_tangent(&self, plane: &Plane, section: &Loop2, apex: Vec3) -> Result<Body> {
        crate::helix::loft_to_point_tangent(plane, section, apex)
    }

    fn assemble(&self, assembly: &Assembly, from: Option<(&Body, Vec<FaceProv>)>) -> Result<Body> {
        let finished = crate::assemble::Finish::finish(assembly)?;
        match from {
            Some((from, faces)) => crate::assemble::body_with_history(finished, assembly, from, faces),
            None => Body::from_record(finished.record),
        }
    }
}
