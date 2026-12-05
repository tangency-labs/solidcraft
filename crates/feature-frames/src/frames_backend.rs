//! [`Frames`] for solidcore: each method is the route function of its name
//! (`crate::frames_route`). Nothing calls the trait; for deletion with it.

use cad_values::{Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel::KernelError;
use solidcraft_kernel::backend::Solidcore;

use crate::frame_data::{Axis, Cut, Dimensions, End, Extent, MemberData, PieceData, Placement, Prepared, SupportData, SupportFrames};
use crate::frames_api::{Frames, GussetFailure, MemberRefusal, PathFailure, RunOn, TrimRefusal, TrimTarget};
use crate::frames_route as route;

impl Frames for Solidcore {
    const VERTICAL_TOLERANCE: f64 = route::FRAME_VERTICAL_TOLERANCE;
    const MAX_REACH: f64 = route::FRAME_MAX_REACH;

    fn stock_line(&self, a: Vec3, b: Vec3) -> Result<PieceData, PathFailure> {
        route::stock_line(a, b)
    }

    fn stock_spatial_arc(&self, a: Vec3, b: Vec3, center: Vec3, normal: Vec3, radius: f64) -> Result<PieceData, PathFailure> {
        route::stock_spatial_arc(a, b, center, normal, radius)
    }

    fn stock_planar(&self, plane: &Plane, segment: &Seg2) -> Result<PieceData, PathFailure> {
        route::stock_planar(plane, segment)
    }

    fn stock_retained_line(&self, start: Vec3, end: Vec3, interval: [f64; 2]) -> Result<PieceData, PathFailure> {
        route::stock_retained_line(start, end, interval)
    }

    fn stock_line_length(&self, p: &PieceData) -> Result<Option<f64>, PathFailure> {
        route::stock_line_length(p)
    }

    fn orient_stock(&self, path: &mut [PieceData]) -> Result<(), PathFailure> {
        route::orient_stock(path)
    }

    fn member_axes(&self, direction: Vec3, turn: f64) -> Result<Option<(Vec3, Vec3)>, PathFailure> {
        route::member_axes(direction, turn)
    }

    fn stock_section_plane(&self, first: &PieceData, at: Vec2, turn: f64) -> Result<Plane, PathFailure> {
        route::stock_section_plane(first, at, turn)
    }

    fn stock_terminal_planes(&self, path: &[PieceData], at: Vec2, turn: f64) -> Result<[Plane; 2], PathFailure> {
        route::stock_terminal_planes(path, at, turn)
    }

    fn check_bend_clearance(&self, path: &[PieceData], region: &Region2, at: Vec2, turn: f64) -> Result<(), PathFailure> {
        route::check_bend_clearance(path, region, at, turn)
    }

    fn member_along(&self, section: &Plane, start: Vec3, end: Vec3, lo: Vec2, hi: Vec2) -> Result<MemberData, MemberRefusal> {
        route::member_along(section, start, end, lo, hi)
    }

    fn member_axis(&self, m: &MemberData, ends: &[Option<Plane>; 2]) -> Result<Axis, MemberRefusal> {
        route::member_axis(m, ends)
    }

    fn member_extent(&self, m: &MemberData, ends: &[Option<Plane>; 2]) -> Result<Extent, MemberRefusal> {
        route::member_extent(m, ends)
    }

    fn trim_member(
        &self,
        m: &MemberData,
        ends: &[Option<Plane>; 2],
        end: End,
        targets: &[TrimTarget<'_>],
        gap: f64,
    ) -> Result<[Option<Cut>; 2], TrimRefusal> {
        route::trim_member(m, ends, end, targets, gap)
    }

    fn member_run_on(&self, m: &MemberData, ends: &[Option<Plane>; 2], end: End, lo: Vec3, hi: Vec3, inside: Vec2) -> Result<RunOn, MemberRefusal> {
        route::member_run_on(m, ends, end, lo, hi, inside)
    }

    fn cope_gap_moves(&self, normals: &[[f64; 3]], gap: f64) -> Vec<[f64; 3]> {
        route::cope_gap_moves(normals, gap)
    }

    fn gusset_support_plane(&self, first: Option<&Plane>, candidate: &Plane, size: f64, tolerance: f64) -> Result<Plane, GussetFailure<KernelError>> {
        route::gusset_support_plane(first, candidate, size, tolerance)
    }

    fn gusset_support(&self, frames: &SupportFrames, faces: &[Vec<Vec<Seg2>>]) -> Result<SupportData, GussetFailure<KernelError>> {
        route::gusset_support(frames, faces)
    }

    fn gusset_prepare(
        &self,
        [a, b]: [&SupportData; 2],
        dimensions: Dimensions,
        placement: Placement,
    ) -> Result<Prepared, GussetFailure<KernelError>> {
        route::gusset_prepare([a, b], dimensions, placement)
    }

    fn gusset_support_pick(&self, plane: &Plane, at: Vec3) -> Vec3 {
        route::gusset_support_pick(plane, at)
    }
}
