//! Facades for the solidcore operations that make a model's geometry and that the crate root
//! otherwise re-exports as they are (`pub use solidcraft_kernel_solidcore::*`): called directly, they
//! never went through [`crate::which`], so a feature built with them saved a result tag naming no
//! family, and a release that changed what they make never reached a design saved before it. Each
//! facade marks its operation's family used ([`crate::result_versions`]) and runs solidcore's.
//! Queries, helpers and placement maths stay unnumbered, as [`crate::result_versions::Family::of`]
//! leaves them.

#![allow(clippy::wildcard_imports)]

use solidcraft_kernel_api::{Loop2, Mesh, OpKind, Plane, Region2, Seg2, Vec3};
use solidcraft_kernel_solidcore::history::History;
use solidcraft_kernel_solidcore::*;

use crate::which;

/// [`solidcraft_kernel_solidcore::loft_along_centerline`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_along_centerline(sections: &[(Plane, Loop2)], centerline: &[PathSeg], homogeneous_spacing: bool) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::loft_along_centerline(sections, centerline, homogeneous_spacing)
}

/// [`solidcraft_kernel_solidcore::loft_sheet_along_centerline`], marking the Loft operation's family used.
pub fn loft_sheet_along_centerline(sections: &[(Plane, Loop2)], centerline: &[PathSeg], homogeneous_spacing: bool) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::loft_sheet_along_centerline(sections, centerline, homogeneous_spacing)
}

/// [`solidcraft_kernel_solidcore::loft_blend`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_blend(sections: &[Vec<Frame>], orders: [Continuity; 2], crown: [f64; 2], samples: usize) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::loft_blend(sections, orders, crown, samples)
}

/// [`solidcraft_kernel_solidcore::closed_loft`], marking the Loft operation's family used.
pub fn closed_loft(sections: &[ClosedLoftSection<'_, Body>], orders: [Continuity; 2], crown: [f64; 2], samples: usize) -> Result<(Body, bool)> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::closed_loft(sections, orders, crown, samples)
}

/// [`solidcraft_kernel_solidcore::loft_blend_strips`], marking the Loft operation's family used.
pub fn loft_blend_strips(strips: &[Vec<Vec<Frame>>], orders: [Continuity; 2], crown: [f64; 2], samples: usize) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::loft_blend_strips(strips, orders, crown, samples)
}

/// [`solidcraft_kernel_solidcore::loft_regions_shaped`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_regions_shaped(sections: &[(Plane, Region2)], joins: &[bool], shape: &LoftShape) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::loft_regions_shaped(sections, joins, shape)
}

/// [`solidcraft_kernel_solidcore::loft_with_rails_shaped`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_with_rails_shaped(sections: &[(Plane, Loop2)], joins: &[bool], rails: &[Vec<Vec3>], fit: RailFit, shape: &LoftShape) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::loft_with_rails_shaped(sections, joins, rails, fit, shape)
}

/// [`solidcraft_kernel_solidcore::loft_sheet_planar_g1`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_sheet_planar_g1(sections: &[(Plane, Vec<Seg2>); 2], tangent_at: usize, crown: f64, faced: bool) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::loft_sheet_planar_g1(sections, tangent_at, crown, faced)
}

/// [`solidcraft_kernel_solidcore::loft_sheet_shaped`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_sheet_shaped(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    faced: bool,
    shape: &LoftShape,
) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::loft_sheet_shaped(sections, joins, rails, fit, faced, shape)
}

/// [`solidcraft_kernel_solidcore::loft_sheet_space_with_rails_joined`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_sheet_space_with_rails_joined(
    sections: &[SpaceLoftSection],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    homogeneous_spacing: bool,
    steady: bool,
) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::loft_sheet_space_with_rails_joined(sections, joins, rails, fit, homogeneous_spacing, steady)
}

/// [`solidcraft_kernel_solidcore::loft_sheet_space_connected`], marking the Loft operation's family used.
pub fn loft_sheet_space_connected(
    sections: &[SpaceLoftSection],
    joins: &[Vec<bool>],
    connectors: &[Vec<SpaceLoftPoint>],
    faced: bool,
    homogeneous_spacing: bool,
    steady: bool,
) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::loft_sheet_space_connected(sections, joins, connectors, faced, homogeneous_spacing, steady)
}

/// [`solidcraft_kernel_solidcore::loft_sheet_space_with_rails_legacy_sides`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_sheet_space_with_rails_legacy_sides(
    sections: &[SpaceLoftSection],
    joins: &[Vec<bool>],
    rails: &[Vec<Vec3>],
    fit: crate::RailFit,
    homogeneous_spacing: bool,
    steady: bool,
) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::loft_sheet_space_with_rails_legacy_sides(sections, joins, rails, fit, homogeneous_spacing, steady)
}

/// [`solidcraft_kernel_solidcore::loft_sheet_relimited`], marking the Loft operation's family used.
pub fn loft_sheet_relimited(body: &Body, sections: &[SpaceLoftSection], keep: [usize; 2]) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::loft_sheet_relimited(body, sections, keep)
}

/// [`solidcraft_kernel_solidcore::loft_sheet_square_ends`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_sheet_square_ends(
    sections: &[(Plane, Vec<Seg2>)],
    joins: &[Vec<bool>],
    faced: bool,
    continuity: [crate::Continuity; 2],
    crown: [f64; 2],
    homogeneous_spacing: bool,
    control_point_ends: bool,
    steady: bool,
) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::loft_sheet_square_ends(sections, joins, faced, continuity, crown, homogeneous_spacing, control_point_ends, steady)
}

/// [`solidcraft_kernel_solidcore::boundary_join`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn boundary_join(target: &Body, made: &Body) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::boundary_join(target, made)
}

/// [`solidcraft_kernel_solidcore::boundary_patch`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn boundary_patch(boundaries: &[Boundary], crown: f64, samples: usize) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::boundary_patch(boundaries, crown, samples)
}

/// [`solidcraft_kernel_solidcore::crown_loop_sheet`], marking the Loft operation's family used.
pub fn crown_loop_sheet(sheet: &Body, crown: f64, orders: &[Continuity]) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::crown_loop_sheet(sheet, crown, orders)
}

/// [`solidcraft_kernel_solidcore::boundary_surface`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn boundary_surface(u: &[BoundaryCurve], v: &[BoundaryCurve]) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::boundary_surface(u, v)
}

/// [`solidcraft_kernel_solidcore::boundary_surface_noted`], marking the Loft operation's family used.
pub fn boundary_surface_noted(u: &[BoundaryCurve], v: &[BoundaryCurve]) -> Result<(Body, Vec<crate::BoundaryNote>)> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::boundary_surface_noted(u, v)
}

/// [`solidcraft_kernel_solidcore::patch_region`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn patch_region(plane: &Plane, region: &Region2) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::patch_region(plane, region)
}

/// [`solidcraft_kernel_solidcore::patch_path`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn patch_path(path: &PointPath, crown: f64) -> Result<Body> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::patch_path(path, crown)
}

/// [`solidcraft_kernel_solidcore::ruled_surface_noted`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn ruled_surface_noted(body: &Body, at: &[Vec3], r: &Ruled, handles: &[Option<Vec<Vec3>>]) -> Result<(Body, Vec<crate::RuledNote>)> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::ruled_surface_noted(body, at, r, handles)
}

/// [`solidcraft_kernel_solidcore::sew_touching_traced`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn sew_touching_traced(faces: &[FaceSpec]) -> Result<(Body, Option<Vec<usize>>)> {
    let _ = which(OpKind::Loft);
    solidcraft_kernel_solidcore::sew_touching_traced(faces)
}

/// [`solidcraft_kernel_solidcore::extrude_sheet_tapered`], marking the Extrude operation's family used.
/// Asked first of the registered kernel the route names for a sheet extrusion, with inputs solidcore
/// takes ([`solidcraft_kernel_solidcore::checks::extrude_sheet_tapered`]); else solidcore's.
#[allow(clippy::too_many_arguments)]
pub fn extrude_sheet_tapered(
    plane: &Plane,
    regions: &[Region2],
    corners: &[solidcraft_kernel_solidcore::DraftCorner],
    start: f64,
    end: f64,
    taper: f64,
) -> Result<Body> {
    let _ = which(OpKind::Extrude);
    // The router's name for it, as for a sheet with upright walls ([`crate::extrude_sheet`]).
    let what = "extrude sheet";
    if solidcraft_kernel_api::asked::active_for(what).is_some() {
        let (base, tapers) = solidcraft_kernel_solidcore::checks::extrude_sheet_tapered(plane, regions, corners, start, end, taper)?;
        if let Some(made) = crate::held_kernel::ask(what, |k| k.extrude_sheet_tapered(&base, regions, &tapers)) {
            return made.and_then(solidcraft_kernel_solidcore::adopt::made_from_nothing);
        }
    }
    crate::held_kernel::reran(what, || solidcraft_kernel_solidcore::extrude_sheet_tapered(plane, regions, corners, start, end, taper))
}

/// [`solidcraft_kernel_solidcore::split_body_not_continued`]: why Split Body by a face leaves the
/// body whole where the face's surface ends inside it and can't be continued past that edge.
pub fn split_body_not_continued(body: &Body, sheet: &Body, face: usize) -> Result<Option<String>> {
    let _ = which(OpKind::Split);
    solidcraft_kernel_solidcore::split_body_not_continued(body, sheet, face)
}

/// [`solidcraft_kernel_solidcore::touch_on_plane`]: where a plane crosses a place at which a
/// body touches itself.
pub fn touch_on_plane(body: &Body, plane: &Plane) -> Result<Option<Vec3>> {
    let _ = which(OpKind::Split);
    solidcraft_kernel_solidcore::touch_on_plane(body, plane)
}

/// [`solidcraft_kernel_solidcore::split_sheet_where_it_cuts`], marking the Split operation's family used.
/// Asked first of the kernel holding both surfaces (or importing the sheet), each part adopted over
/// `[body]`; else solidcore's.
#[allow(clippy::too_many_arguments)]
pub fn split_sheet_where_it_cuts(body: &Body, sheet: &Body) -> Result<Option<Vec<Body>>> {
    let ask = |k: &dyn solidcraft_kernel_api::HeldKernel, h: &dyn solidcraft_kernel_api::HeldBody| {
        let tool = crate::modelling::held_sheet(sheet, k)?;
        k.split_sheet_where_it_cuts(h, tool.held())
    };
    let adopt = |made: Option<Vec<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>>>| {
        made.map(|parts| solidcraft_kernel_solidcore::adopt::pieces(parts, body)).transpose()
    };
    if let Some(made) = crate::modelling::held_as(body, OpKind::Split, ask, adopt) {
        return made;
    }
    let _ = which(OpKind::Split);
    crate::held_kernel::reran(OpKind::Split.name(), || solidcraft_kernel_solidcore::split_sheet_where_it_cuts(body, sheet))
}

/// [`solidcraft_kernel_solidcore::stop_at_bodies`], marking the Split operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn stop_at_bodies(walls: &Body, bodies: &[&Body], starts: &[Vec3], along: Vec3) -> Result<(Body, bool)> {
    let _ = which(OpKind::Split);
    solidcraft_kernel_solidcore::stop_at_bodies(walls, bodies, starts, along)
}

/// [`solidcraft_kernel_solidcore::trim_sheet_keep`], marking the Split operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn trim_sheet_keep(body: &Body, sheet: &Body, keep: TrimKeep) -> Result<Body> {
    let _ = which(OpKind::Split);
    solidcraft_kernel_solidcore::trim_sheet_keep(body, sheet, keep)
}

/// [`solidcraft_kernel_solidcore::extrude_to_next`], marking the Split operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn extrude_to_next(prism: &Body, bodies: &[&Body], along: Vec3) -> Result<ToNextEnd> {
    let _ = which(OpKind::Split);
    solidcraft_kernel_solidcore::extrude_to_next(prism, bodies, along)
}

/// [`solidcraft_kernel_solidcore::cut_to_next`], marking the Split operation's family used.
pub fn cut_to_next(prism: &Body, bodies: &[&Body], along: Vec3) -> Result<ToNextEnd> {
    let _ = which(OpKind::Split);
    solidcraft_kernel_solidcore::cut_to_next(prism, bodies, along)
}

/// [`solidcraft_kernel_solidcore::wall_to_next`], marking the Split operation's family used, and the
/// Draft operation's where the wall's sides lean.
pub fn wall_to_next(
    wall: &cad_geom::plane_geom::WallPlanes,
    draft: Option<(&Plane, Vec3, f64)>,
    bodies: &[&Body],
) -> Result<(Body, Vec<cad_geom::plane_geom::WallFace>, ToNextEnd)> {
    let _ = which(OpKind::Split);
    if draft.is_some() {
        let _ = which(OpKind::Draft);
    }
    solidcraft_kernel_solidcore::wall_to_next(wall, draft, bodies)
}

/// [`solidcraft_kernel_solidcore::face_split_extended`], marking the Split operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn face_split_extended(tool: &Body, target: &Body, face: usize, plane: &Plane, start: f64, far: f64) -> Result<Option<Vec<Body>>> {
    let _ = which(OpKind::Split);
    solidcraft_kernel_solidcore::face_split_extended(tool, target, face, plane, start, far)
}

/// [`solidcraft_kernel_solidcore::face_split_if_on_face`], marking the Split operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn face_split_if_on_face(tool: &Body, target: &Body, face: usize, near: Vec3, plane: &Plane, start: f64, far: f64) -> Result<Option<Vec<Body>>> {
    let _ = which(OpKind::Split);
    solidcraft_kernel_solidcore::face_split_if_on_face(tool, target, face, near, plane, start, far)
}

/// [`solidcraft_kernel_solidcore::untrim`], marking the Split operation's family used. Asked
/// first of the kernel holding the body (the face named by its id), adopted over `[body]`; else
/// solidcore's. A held kernel is asked for a kept or span outer boundary (its `outer`), never
/// for a full one ([`solidcraft_kernel_api::op_values::UntrimOuter::Full`]), which solidcore's runs.
#[allow(clippy::too_many_arguments)]
pub fn untrim(
    body: &Body,
    face: usize,
    holes: UntrimHoles,
    outer: impl Into<solidcraft_kernel_api::op_values::UntrimOuter>,
    in_place: bool,
) -> Result<Body> {
    use solidcraft_kernel_api::op_values::UntrimOuter;
    let outer = outer.into();
    let held_outer = match outer {
        UntrimOuter::Kept => Some(false),
        UntrimOuter::Span => Some(true),
        UntrimOuter::Full => None,
    };
    if let Some(held_outer) = held_outer {
        let ask = |k: &dyn solidcraft_kernel_api::HeldKernel, h: &dyn solidcraft_kernel_api::HeldBody| {
            let id = *solidcraft_kernel_solidcore::adopt::face_ids(body, k.backend().0, &[face])?.first()?;
            k.untrim(h, id, holes, held_outer, in_place)
        };
        if let Some(made) = crate::modelling::held_as(body, OpKind::Split, ask, |made| solidcraft_kernel_solidcore::adopt::made_from(made, body)) {
            return made;
        }
    }
    let _ = which(OpKind::Split);
    crate::held_kernel::reran(OpKind::Split.name(), || solidcraft_kernel_solidcore::untrim(body, face, holes, outer, in_place))
}

/// [`solidcraft_kernel_solidcore::stitch_split`], marking the Split operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn stitch_split(bodies: &[&Body], tolerance: f64) -> Result<Body> {
    let _ = which(OpKind::Split);
    solidcraft_kernel_solidcore::stitch_split(bodies, tolerance)
}

/// [`solidcraft_kernel_solidcore::faceted_boolean`], marking the Boolean operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn faceted_boolean(a: &Body, b: &Mesh, op: BoolOp, tol: f64) -> Result<Option<Body>> {
    let _ = which(OpKind::Boolean);
    solidcraft_kernel_solidcore::faceted_boolean(a, b, op, tol)
}

/// [`solidcraft_kernel_solidcore::half_space`], marking the Boolean operation's family used. For
/// a body another kernel holds, the intersection with the box is the router's boolean
/// ([`crate::boolean`]), which that kernel makes; the box is solidcore's.
#[allow(clippy::too_many_arguments)]
pub fn half_space(body: &Body, plane: &Plane, positive: bool) -> Result<(Option<Body>, Body)> {
    let _ = which(OpKind::Boolean);
    if body.held_body().is_some() {
        return solidcraft_kernel_solidcore::half_space_with(body, plane, positive, |body, tool| crate::boolean(body, tool, BoolOp::Intersect));
    }
    solidcraft_kernel_solidcore::half_space(body, plane, positive)
}

/// [`solidcraft_kernel_solidcore::half_space_part`], marking the Boolean operation's family
/// used. For a body another kernel holds, the intersection with the box is the router's boolean
/// ([`crate::boolean`]), which that kernel makes; the box is solidcore's.
pub fn half_space_part(body: &Body, plane: &Plane, positive: bool) -> Result<Option<Body>> {
    let _ = which(OpKind::Boolean);
    if body.held_body().is_some() {
        return solidcraft_kernel_solidcore::half_space_part_with(body, plane, positive, |body, tool| crate::boolean(body, tool, BoolOp::Intersect));
    }
    solidcraft_kernel_solidcore::half_space_part(body, plane, positive)
}

/// [`solidcraft_kernel_solidcore::half_space_body_sized`], marking the Boolean operation's family
/// used. For a body another kernel holds, the intersection with the box is the router's boolean
/// ([`crate::boolean`]), which that kernel makes; the box is solidcore's.
pub fn half_space_body_sized(body: &Body, plane: &Plane, positive: bool) -> Result<(Option<Body>, Body)> {
    let _ = which(OpKind::Boolean);
    if body.held_body().is_some() {
        return solidcraft_kernel_solidcore::half_space_body_sized_with(body, plane, positive, |body, tool| {
            crate::boolean(body, tool, BoolOp::Intersect)
        });
    }
    solidcraft_kernel_solidcore::half_space_body_sized(body, plane, positive)
}

/// [`solidcraft_kernel_solidcore::behind_planes`], marking the Boolean operation's family used.
/// For a body another kernel holds, the intersection with the region is the router's boolean
/// ([`crate::boolean`]), which that kernel makes; the region is solidcore's.
#[allow(clippy::too_many_arguments)]
pub fn behind_planes(body: &Body, planes: &[Plane]) -> Result<(Option<Body>, Option<Body>)> {
    let _ = which(OpKind::Boolean);
    if body.held_body().is_some() {
        return solidcraft_kernel_solidcore::behind_planes_with(body, planes, |body, region| crate::boolean(body, region, BoolOp::Intersect));
    }
    solidcraft_kernel_solidcore::behind_planes(body, planes)
}

/// [`solidcraft_kernel_solidcore::intersect_prism`], marking the Boolean operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn intersect_prism(body: &Body, plane: &Plane, region: &Region2, start: f64, end: f64) -> Result<Option<Body>> {
    let _ = which(OpKind::Boolean);
    solidcraft_kernel_solidcore::intersect_prism(body, plane, region, start, end)
}

/// [`solidcraft_kernel_solidcore::planar_regions_boolean_with_history`], marking the Boolean operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn planar_regions_boolean_with_history(a: &[Region2], b: &[Region2], op: BoolOp, tolerance: f64) -> Result<Vec<RegionWithHistory>> {
    let _ = which(OpKind::Boolean);
    solidcraft_kernel_solidcore::planar_regions_boolean_with_history(a, b, op, tolerance)
}

/// [`solidcraft_kernel_solidcore::inset_face`], marking the OffsetFaces operation's family used.
pub fn inset_face(body: &Body, face: usize, distance: f64, keep: &[Vec3], tolerance: f64) -> Result<Body> {
    let _ = which(OpKind::OffsetFaces);
    solidcraft_kernel_solidcore::inset_face(body, face, distance, keep, tolerance)
}

/// [`solidcraft_kernel_solidcore::offset_on_face`], marking the OffsetFaces operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn offset_on_face(body: &Body, face: usize, from: OffsetFrom<'_>, distance: f64, toward: Vec3, tolerance: f64) -> Result<FaceOffset> {
    let _ = which(OpKind::OffsetFaces);
    solidcraft_kernel_solidcore::offset_on_face(body, face, from, distance, toward, tolerance)
}

/// [`solidcraft_kernel_solidcore::offset_surface`], marking the OffsetFaces operation's family
/// used: the faces picked by index moved along their normals and stitched
/// ([`crate::surfaces::offset_faces`]), so a feature built on it (Frame Trim's cope to a surface
/// body, a weld's face copy, Midsurface's sheets) is rebuilt by an `offset-` pending file. Only
/// the mark is added: solidcore's runs, as it did when this name was its re-export.
pub fn offset_surface(body: &Body, faces: &[usize], distance: f64, tolerance: f64) -> Result<Body> {
    let _ = which(OpKind::OffsetFaces);
    solidcraft_kernel_solidcore::offset_surface(body, faces, distance, tolerance)
}

/// [`solidcraft_kernel_solidcore::offset_surface_with`], marking the OffsetFaces operation's
/// family used, as [`offset_surface`] does.
pub fn offset_surface_with(
    body: &Body,
    faces: &[usize],
    distance: f64,
    tolerance: f64,
    corners: OffsetCorners,
) -> Result<(Body, Vec<OffsetKeptApart>)> {
    let _ = which(OpKind::OffsetFaces);
    solidcraft_kernel_solidcore::offset_surface_with(body, faces, distance, tolerance, corners)
}

/// [`solidcraft_kernel_solidcore::offset_tool`], marking the OffsetFaces operation's family used.
/// Asked first of the kernel holding the body, adopted over `[b]`; else solidcore's.
#[allow(clippy::too_many_arguments)]
pub fn offset_tool(b: &Body, faces: Option<&[Vec3]>, distance: f64, round: Option<f64>) -> Result<Body> {
    let ask = |k: &dyn solidcraft_kernel_api::HeldKernel, h: &dyn solidcraft_kernel_api::HeldBody| k.offset_tool(h, faces, distance, round);
    if let Some(made) = crate::modelling::held_as(b, OpKind::OffsetFaces, ask, |made| solidcraft_kernel_solidcore::adopt::made_from(made, b)) {
        return made;
    }
    let _ = which(OpKind::OffsetFaces);
    crate::held_kernel::reran(OpKind::OffsetFaces.name(), || solidcraft_kernel_solidcore::offset_tool(b, faces, distance, round))
}

/// [`solidcraft_kernel_solidcore::offset_loop`], marking the OffsetFaces operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn offset_loop(lp: &Loop2, d: f64) -> Result<Vec<Option<Seg2>>> {
    let _ = which(OpKind::OffsetFaces);
    solidcraft_kernel_solidcore::offset_loop(lp, d)
}

/// [`solidcraft_kernel_solidcore::replace_matched_face`], marking the Split operation's family
/// used: it removes the face and stitches the skin in, as [`stitch_split`] does.
#[allow(clippy::too_many_arguments)]
pub fn replace_matched_face(base: &Body, face: usize, skin: &Body, cut: bool, tolerance: f64) -> Result<Option<Body>> {
    let _ = which(OpKind::Split);
    solidcraft_kernel_solidcore::replace_matched_face(base, face, skin, cut, tolerance)
}

/// [`solidcraft_kernel_solidcore::fair_faces`], marking the OffsetFaces operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn fair_faces(body: &Body, faces: &[usize], opts: &FairOptions) -> Result<(Body, FairReport)> {
    let _ = which(OpKind::OffsetFaces);
    solidcraft_kernel_solidcore::fair_faces(body, faces, opts)
}

/// [`solidcraft_kernel_solidcore::match_surface_with_warning`], marking the OffsetFaces operation's family used,
/// and the split family's too: a match cuts the face's holes again with Surface Trim's
/// dropped-curve cut (#34058), and reads a kept side cut short whole through Untrim (#34302), so
/// a change to either must rebuild a saved match as well. A sheet's other faces are sewn back to
/// the rebuilt one (#36287), as Surface Extend sews its own under the OffsetFaces family. The
/// warning names a trim at the kept side the match could not keep, and a face of the sheet no
/// longer joined to the rebuilt one or crossed by it. `keep_others` off gives the rebuilt face
/// alone, for a match saved before the others were kept.
#[allow(clippy::too_many_arguments)]
pub fn match_surface(
    body: &Body,
    faces: &[Vec3],
    target: &Body,
    target_pick: &[Vec3],
    order: Continuity,
    turned_side: bool,
    keep_others: bool,
) -> Result<(Body, Option<String>)> {
    let _ = which(OpKind::OffsetFaces);
    crate::result_versions::mark_family(crate::result_versions::Family::Split);
    solidcraft_kernel_solidcore::match_surface_with_warning(body, faces, target, target_pick, order, turned_side, keep_others)
}

/// [`solidcraft_kernel_solidcore::thicken_opposite_sides`], marking the Thicken operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn thicken_opposite_sides(body: &Body, thickness: f64) -> Result<(Body, History)> {
    let _ = which(OpKind::Thicken);
    solidcraft_kernel_solidcore::thicken_opposite_sides(body, thickness)
}

/// [`solidcraft_kernel_solidcore::thicken_tapered`], marking the Thicken operation's family used:
/// a sheet thickened `from_thickness` at `from` changing at a constant rate to `to_thickness` at
/// `to` (tangency-labs/solidcraft#34045). The Boolean operation's too: the slab is cut back by one, so
/// a change to what a boolean makes must rebuild a saved tapered Thicken as well.
/// Asked first of the kernel holding the sheet, with inputs solidcore takes
/// ([`solidcraft_kernel_solidcore::checks::thicken_tapered`]), a thickness that is the same all over
/// the sheet as a plain [`crate::thicken`]; else solidcore's.
pub fn thicken_tapered(body: &Body, from: Vec3, from_thickness: f64, to: Vec3, to_thickness: f64, symmetric: bool) -> Result<Body> {
    let _ = which(OpKind::Thicken);
    let _ = which(OpKind::Boolean);
    let op = OpKind::Thicken;
    if solidcraft_kernel_api::asked::active_for(op.name()).is_some() {
        if let Some(even) = solidcraft_kernel_solidcore::checks::thicken_tapered(body, from, from_thickness, to, to_thickness)? {
            return crate::thicken(body, even, symmetric);
        }
        let ask = |k: &dyn solidcraft_kernel_api::HeldKernel, h: &dyn solidcraft_kernel_api::HeldBody| {
            k.thicken_tapered(h, (from, from_thickness), (to, to_thickness), symmetric)
        };
        let adopt = |made| solidcraft_kernel_solidcore::adopt::made_from(made, body);
        if let Some(made) = crate::modelling::held_as(body, op, ask, adopt) {
            return made;
        }
    }
    crate::held_kernel::reran(op.name(), || solidcraft_kernel_solidcore::thicken_tapered(body, from, from_thickness, to, to_thickness, symmetric))
}

/// [`solidcraft_kernel_solidcore::draft_corners`], marking the Draft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn draft_corners(region: &Region2, distance: f64, taper: f64) -> Result<Vec<CornerReport>> {
    let _ = which(OpKind::Draft);
    solidcraft_kernel_solidcore::draft_corners(region, distance, taper)
}

/// [`solidcraft_kernel_solidcore::repair`], marking the Exchange operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn repair(body: &Body, opts: &RepairOptions) -> Result<(Body, RepairReport)> {
    let _ = which(OpKind::Exchange);
    solidcraft_kernel_solidcore::repair(body, opts)
}

/// [`solidcraft_kernel_solidcore::mesh_body`], marking the Exchange operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn mesh_body(positions: &[Vec3], triangles: &[[u32; 3]]) -> Result<Body> {
    let _ = which(OpKind::Exchange);
    solidcraft_kernel_solidcore::mesh_body(positions, triangles)
}

/// [`solidcraft_kernel_solidcore::reduce_mesh`], marking the Exchange operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn reduce_mesh(body: &Body, target: usize) -> Result<(Body, usize)> {
    let _ = which(OpKind::Exchange);
    solidcraft_kernel_solidcore::reduce_mesh(body, target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::result_versions::{Family, take_used};

    /// Each facade marks its family, as a routed operation does: a join of bodies apart is a
    /// boolean, a mesh read into a body an exchange.
    #[test]
    fn a_facade_marks_its_family() {
        let _ = take_used();
        let v = |x: f64, y: f64, z: f64| solidcraft_kernel_api::record::Vec3::new(x, y, z);
        let a = crate::box_solid(v(0.0, 0.0, 0.0), v(1.0, 1.0, 1.0)).expect("a box");
        let _ = take_used();
        let _ = crate::join_apart(&[a]);
        assert!(take_used().has(Family::Boolean));
        let _ = mesh_body(&[v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)], &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]]);
        assert!(take_used().has(Family::Exchange));
    }

    /// The square of side 20 with its bottom side drawn as two lines and a round hole of radius 4,
    /// and a disc of radius 5 apart from it: 5 + 1 + 1 segments.
    #[cfg(feature = "backend-loopback")]
    fn holed_square_and_disc() -> [Region2; 2] {
        let at = solidcraft_kernel_api::record::Vec2::new;
        let square = Loop2::polygon(&[at(0.0, 0.0), at(10.0, 0.0), at(20.0, 0.0), at(20.0, 20.0), at(0.0, 20.0)]);
        [
            Region2 { outer: square, holes: vec![Loop2::circle(at(10.0, 10.0), 4.0)] },
            Region2 { outer: Loop2::circle(at(50.0, 0.0), 5.0), holes: vec![] },
        ]
    }

    /// With the loopback registered, a surface extruded with a taper is made by it and held by it,
    /// with solidcore's faces, history and place. The slope is that of a 3-4-5 triangle: over a
    /// height of 4 every wall moves 3 and is 5 along the slope.
    ///
    /// Leaning out, the square's four walls run from side 20 to 26, 4 · 23 · 5 = 460, its hole
    /// shrinks from radius 4 to 1, π (4 + 1) 5 = 25π, and the disc grows from 5 to 8,
    /// π (5 + 8) 5 = 65π. The hole's circle and the disc's are one segment and one wall each. With
    /// rounded corners a square's walls keep their width, 4 · 20 · 5 = 400, and a quarter cone of
    /// radius 0 to 3 stands at each corner, together π · 3 · 5 = 15π, which comes from no segment.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernel_makes_the_tapered_sheets() {
        use solidcraft_kernel_api::history::FaceOrigin;
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        use std::f64::consts::PI;
        let slope = 0.75_f64.atan();
        let both = holed_square_and_disc();
        let plain = [Region2 { holes: vec![], ..both[0].clone() }];
        let sharp = [DraftCorner::PreserveCurvature, DraftCorner::Tangent];
        let sheets = || {
            [
                ("out and up", extrude_sheet_tapered(&Plane::XY, &both, &sharp, 1.0, 5.0, slope).expect("a sheet")),
                ("out and down", extrude_sheet_tapered(&Plane::XY, &both, &sharp, 3.0, -1.0, slope).expect("a sheet")),
                ("rounded", extrude_sheet_tapered(&Plane::XY, &plain, &[DraftCorner::Round], 0.0, 4.0, slope).expect("a sheet")),
            ]
        };
        // Each wall's segments, sorted: the bottom side is one wall over its two lines.
        let of_both = vec![vec![0, 1], vec![2], vec![3], vec![4], vec![5], vec![6]];
        let of_plain = vec![vec![], vec![], vec![], vec![], vec![0, 1], vec![2], vec![3], vec![4]];
        let by_hand = [
            (460.0 + 90.0 * PI, [1.0, 5.0], [-3.0, 58.0], &of_both),
            (460.0 + 90.0 * PI, [-1.0, 3.0], [-3.0, 58.0], &of_both),
            (400.0 + 15.0 * PI, [0.0, 4.0], [-3.0, 23.0], &of_plain),
        ];
        let want = sheets();
        let got = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), sheets);
        for (made, held) in [(&want, false), (&got, true)] {
            for ((what, body), (area, z, x, walls)) in made.iter().zip(&by_hand) {
                assert_eq!(body.held_body().is_some_and(|b| b.backend().0 == NAME), held, "{what}: who holds it");
                let mass = crate::measure::measure_mass(body).expect("measured");
                assert!((mass.area - area).abs() < 1e-9 * area, "{what}: {}, by hand {area}", mass.area);
                let b = body.exact_bounds().expect("a box");
                for (got, want) in [(b.min.z, z[0]), (b.max.z, z[1]), (b.min.x, x[0]), (b.max.x, x[1])] {
                    assert!((got - want).abs() < 1e-9, "{what}: {b:?}");
                }
                let segment = |o: &FaceOrigin| if let FaceOrigin::Profile { segment } = o { Some(*segment) } else { None };
                let faces = &body.history().expect("a history").faces;
                let mut from: Vec<Vec<usize>> = faces.iter().map(|f| f.origins.iter().filter_map(segment).collect()).collect();
                from.sort();
                assert_eq!(&from, *walls, "{what}");
                assert_eq!((body.is_surface(), body.face_count()), (true, walls.len()), "{what}");
            }
        }
        for ((what, got), (_, want)) in got.iter().zip(&want) {
            assert_eq!(got.edge_count(), want.edge_count(), "{what}");
            assert_eq!(got.history(), want.history(), "{what}: solidcore's history, renumbered");
        }
    }

    /// Inputs of a tapered sheet that solidcore refuses are refused in the same words before a
    /// registered kernel is asked; inputs it takes are asked of the kernel, and a kernel that does
    /// not take the operation leaves it to solidcore.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernel_is_asked_only_for_tapered_sheets_solidcore_takes() {
        #[derive(Debug)]
        struct TakesNothing;
        impl solidcraft_kernel_api::HeldKernel for TakesNothing {
            fn backend(&self) -> solidcraft_kernel_api::BackendId {
                solidcraft_kernel_api::BackendId("takes-no-tapered-sheet")
            }
        }
        type Case<'a> = (&'a str, Plane, &'a [Region2], &'a [DraftCorner], [f64; 3]);
        let asked = || {
            let counts = solidcraft_kernel_api::asked::counts();
            counts.iter().filter(|((_, by), _)| by == "takes-no-tapered-sheet").map(|(_, c)| c.made + c.declined + c.failed).sum::<u64>()
        };
        let at = solidcraft_kernel_api::record::Vec2::new;
        let [square, disc] = holed_square_and_disc();
        let line = |a, b| Seg2::Line { a, b };
        let region = |segs: Vec<Seg2>| Region2 { outer: Loop2 { segs }, holes: vec![] };
        let open = [region(vec![line(at(0.0, 0.0), at(9.0, 0.0)), line(at(9.0, 0.0), at(9.0, 9.0))])];
        let gap = [region(vec![line(at(0.0, 0.0), at(9.0, 0.0)), line(at(9.0, 1.0), at(0.0, 0.0))])];
        let flat = region(vec![line(at(0.0, 0.0), at(9.0, 0.0)), line(at(9.0, 0.0), at(0.0, 0.0))]);
        let second_flat = [square.clone(), flat.clone()];
        let flat = [flat];
        let skewed = Plane { y: Plane::XY.x, ..Plane::XY };
        let corner = [DraftCorner::PreserveCurvature; 2];
        let good = [square, disc];
        let refused: [Case<'_>; 11] = [
            ("not finite and orthonormal", skewed, &good, &corner, [0.0, 4.0, 0.1]),
            ("distance is not finite", Plane::XY, &good, &corner, [0.0, f64::INFINITY, 0.1]),
            ("pick the profiles to extrude", Plane::XY, &[], &[], [0.0, 4.0, 0.1]),
            ("one corner rule for each profile", Plane::XY, &good, &corner[..1], [0.0, 4.0, 0.1]),
            ("has a gap", Plane::XY, &gap, &corner[..1], [0.0, 4.0, 0.1]),
            ("a chain of curves is open", Plane::XY, &open, &corner[..1], [0.0, 4.0, 0.1]),
            ("taper = NaN", Plane::XY, &good, &corner, [0.0, 4.0, f64::NAN]),
            ("extrude distance is zero", Plane::XY, &good, &corner, [2.0, 2.0, 0.1]),
            ("between −90° and 90°", Plane::XY, &good, &corner, [0.0, 4.0, std::f64::consts::FRAC_PI_2]),
            ("profile has no area", Plane::XY, &flat, &corner[..1], [0.0, 4.0, 0.1]),
            ("profile has no area", Plane::XY, &second_flat, &corner, [0.0, 4.0, 0.1]),
        ];
        for (words, plane, regions, corners, [start, end, taper]) in refused {
            let run = || extrude_sheet_tapered(&plane, regions, corners, start, end, taper).map(drop).map_err(|e| e.to_string());
            let ours = run();
            assert!(ours.as_ref().is_err_and(|e| e.contains(words)), "{words}: {ours:?}");
            assert_eq!(crate::held_kernel::with(std::sync::Arc::new(TakesNothing), run), ours);
            assert_eq!(asked(), 0, "{words}: the kernel was asked");
        }
        let run = || extrude_sheet_tapered(&Plane::XY, &good, &corner, 0.0, 4.0, 0.1).expect("a sheet");
        let (ours, left) = (run(), crate::held_kernel::with(std::sync::Arc::new(TakesNothing), run));
        assert_eq!(asked(), 1, "a sheet solidcore takes is asked of the kernel once");
        assert_eq!((left.record(), left.history()), (ours.record(), ours.history()), "and solidcore makes it");
    }

    /// The flat sheet on XY over x, y from `lo` to `hi`, less the rectangle `hole`.
    #[cfg(feature = "backend-loopback")]
    fn flat_sheet(lo: [f64; 2], hi: [f64; 2], hole: Option<[[f64; 2]; 2]>) -> Body {
        let at = solidcraft_kernel_api::record::Vec2::new;
        let rectangle = |a: [f64; 2], b: [f64; 2]| Loop2::polygon(&[at(a[0], a[1]), at(b[0], a[1]), at(b[0], b[1]), at(a[0], b[1])]);
        patch_region(&Plane::XY, &Region2 { outer: rectangle(lo, hi), holes: hole.iter().map(|[a, b]| rectangle(*a, *b)).collect() })
            .expect("a flat sheet")
    }

    /// With the loopback registered, a Thicken whose thickness varies is made by it and held by it,
    /// on a sheet it holds (reading no record of it) and on one it imports, with solidcore's
    /// history. The volume is the thickness's integral over the 20 by 20 sheet. From 1 at x = 0 to 3
    /// at x = 20 it is 1 + x/10, 2 on average: 800, along the normal, against it and half each way.
    /// From corner to corner it is 1 + (x + y)/20, again 2 on average. A hole over x, y from 5 to 10
    /// takes 25 · 1.75 = 43.75. To one side the skin away from the sheet is its offset, and the one
    /// on it the sheet; half each way the upper is the offset and the lower the sheet.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernel_makes_the_tapered_thicken() {
        use cad_geom::plane_geom::PlaneGeom as _;
        use solidcraft_kernel_api::history::FaceOrigin;
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let v = solidcraft_kernel_api::record::Vec3::new;
        let square = flat_sheet([0.0, 0.0], [20.0, 20.0], None);
        let holed = flat_sheet([0.0, 0.0], [20.0, 20.0], Some([[5.0, 5.0], [10.0, 10.0]]));
        let (side, corner) = (v(20.0, 0.0, 0.0), v(20.0, 20.0, 0.0));
        // (what, sheet, the thicknesses, where the second is, symmetric, volume, z, faces)
        let cases = [
            ("along the normal", &square, [1.0, 3.0], side, false, 800.0, [0.0, 3.0], 6),
            ("against it", &square, [-1.0, -3.0], side, false, 800.0, [-3.0, 0.0], 6),
            ("half each way", &square, [1.0, 3.0], side, true, 800.0, [-1.5, 1.5], 6),
            ("round a hole", &holed, [1.0, 3.0], side, false, 756.25, [0.0, 3.0], 10),
            ("corner to corner", &square, [1.0, 3.0], corner, false, 800.0, [0.0, 3.0], 6),
        ];
        for (what, sheet, [from, to], end, symmetric, volume, z, faces) in cases {
            let make = |b: &Body| thicken_tapered(b, Vec3::ZERO, from, end, to, symmetric).expect("a wedge");
            let (want, held) = (make(sheet), hold(sheet.clone()));
            let [of_held, of_imported] = crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), || [make(&held), make(sheet)]);
            for (body, by_loopback) in [(&want, false), (&of_held, true), (&of_imported, true)] {
                assert_eq!(body.held_body().is_some_and(|b| b.backend().0 == NAME), by_loopback, "{what}: who holds it");
                let got = crate::measure::measure_mass(body).expect("measured").volume;
                assert!((got - volume).abs() < 1e-9 * volume, "{what}: {got}, by hand {volume}");
                let b = body.exact_bounds().expect("a box");
                assert!((b.min.z - z[0]).abs() < 1e-9 && (b.max.z - z[1]).abs() < 1e-9, "{what}: {b:?}");
                assert_eq!((body.is_surface(), body.face_count()), (false, faces), "{what}");
                assert_eq!(body.edge_count(), want.edge_count(), "{what}");
                assert_eq!(body.history(), want.history(), "{what}: solidcore's history, renumbered");
                let history = &body.history().expect("a history").faces;
                // Whether each face from `origin` alone faces up, out of the solid.
                let up = |f: usize| body.planar_face(f).is_some_and(|p| p.normal().z > 0.0);
                let from = |origin: FaceOrigin| {
                    let faces = history.iter().enumerate().filter(|(_, f)| f.origins == [origin.clone()]);
                    faces.map(|(f, _)| up(f)).collect::<Vec<_>>()
                };
                let offset_up = z[1] > 0.0;
                assert_eq!(from(FaceOrigin::Offset { operand: 0, face: 0 }), [offset_up], "{what}: the sheet's offset");
                assert_eq!(from(FaceOrigin::Face { operand: 0, face: 0 }), [!offset_up], "{what}: the sheet");
            }
            // Its reach along an axis is its kernel's own box; along a slanted line solidcore measures it.
            let read = held.held_record_reads().is_some_and(|(made, _)| made);
            assert!(!read || what == "corner to corner", "{what}: {:?}", crate::record_reads().sites);
        }
    }

    /// A kernel that takes a body from its record and thickens a sheet by one thickness, with how
    /// often it did either.
    #[cfg(feature = "backend-loopback")]
    #[derive(Debug, Default)]
    struct OneThickness {
        imported: std::sync::atomic::AtomicU32,
        thickened: std::sync::atomic::AtomicU32,
    }

    #[cfg(feature = "backend-loopback")]
    impl solidcraft_kernel_api::HeldKernel for OneThickness {
        fn backend(&self) -> solidcraft_kernel_api::BackendId {
            solidcraft_kernel_api::BackendId(solidcraft_kernel_solidcore::loopback::NAME)
        }

        fn import(
            &self,
            exported: &solidcraft_kernel_api::Exported,
        ) -> Option<std::result::Result<solidcraft_kernel_api::Imported, solidcraft_kernel_api::BackendError>> {
            self.imported.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            solidcraft_kernel_solidcore::loopback::LoopbackKernel.import(exported)
        }

        fn thicken(
            &self,
            body: &dyn solidcraft_kernel_api::HeldBody,
            thickness: f64,
            symmetric: bool,
        ) -> Option<std::result::Result<std::sync::Arc<dyn solidcraft_kernel_api::HeldBody>, solidcraft_kernel_api::BackendError>> {
            self.thickened.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            solidcraft_kernel_solidcore::loopback::LoopbackKernel.thicken(body, thickness, symmetric)
        }
    }

    #[cfg(feature = "backend-loopback")]
    impl OneThickness {
        /// What `run` gives with this kernel asked first, and how often it imported and thickened.
        fn asked<T>(run: impl FnOnce() -> T) -> (T, [u32; 2]) {
            let kernel = std::sync::Arc::new(OneThickness::default());
            let made = crate::held_kernel::with(kernel.clone(), run);
            (made, [&kernel.imported, &kernel.thickened].map(|n| n.load(std::sync::atomic::Ordering::Relaxed)))
        }
    }

    /// A thickness the same all over the sheet is the plain Thicken, asked of the kernel as that:
    /// two equal thicknesses, and a ramp square to the sheet (2 on it, 7 at 10 above). A 20 by 20
    /// sheet thickened by 2 holds 800. One that varies is not asked as a plain Thicken: a kernel
    /// that takes only that one leaves it to solidcore.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernel_is_asked_for_an_even_thickness_as_a_thicken() {
        let v = solidcraft_kernel_api::record::Vec3::new;
        for (what, end, to, asked_as) in [
            ("equal", v(20.0, 0.0, 0.0), 2.0, [1, 1]),
            ("square to the sheet", v(0.0, 0.0, 10.0), 7.0, [1, 1]),
            ("varying", v(20.0, 0.0, 0.0), 2.5, [1, 0]),
        ] {
            let sheet = flat_sheet([0.0, 0.0], [20.0, 20.0], None);
            let (made, asked) = OneThickness::asked(|| thicken_tapered(&sheet, Vec3::ZERO, 2.0, end, to, false).expect("a wall"));
            assert_eq!(asked, asked_as, "{what}");
            assert_eq!(made.held_body().is_some(), asked_as[1] == 1, "{what}: who holds it");
            // 2 to 2.5 is 2.25 on average.
            let volume = if what == "varying" { 900.0 } else { 800.0 };
            let got = crate::measure::measure_mass(&made).expect("measured").volume;
            assert!((got - volume).abs() < 1e-9 * volume, "{what}: {got}, by hand {volume}");
        }
    }

    /// Inputs of a tapered Thicken that solidcore refuses are refused in the same words before a
    /// registered kernel is asked, or handed the sheet: a ramp with no line, a thickness that
    /// changes sign or reaches zero at the sheet's edge, a solid, a mesh, a curved sheet, faces on
    /// two planes, and faces turned opposite ways. A sheet it takes is handed to the kernel.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernel_is_asked_only_for_tapered_thickens_solidcore_takes() {
        let v = solidcraft_kernel_api::record::Vec3::new;
        let at = solidcraft_kernel_api::record::Vec2::new;
        let square = flat_sheet([0.0, 0.0], [20.0, 20.0], None);
        let solid = crate::box_solid(Vec3::ZERO, v(20.0, 20.0, 20.0)).expect("a box");
        let shell = crate::as_surface(&solid).expect("its faces");
        let corners = [v(0.0, 0.0, 0.0), v(20.0, 0.0, 0.0), v(0.0, 20.0, 0.0), v(0.0, 0.0, 20.0)];
        let mesh = mesh_body(&corners, &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]]).expect("a mesh");
        let arc = Seg2::Arc { center: at(10.0, 0.0), radius: 10.0, start: 0.0, sweep: std::f64::consts::PI };
        let bowed = crate::extrude_sheet(&Plane::XY, &[vec![arc]], 0.0, 10.0).expect("half a tube");
        let beside = flat_sheet([20.0, 0.0], [40.0, 20.0], None);
        let pair = crate::stitch(&[&square, &beside], 1e-6).expect("two faces, one sheet");
        let turned = crate::reverse_faces(&pair, &[v(30.0, 10.0, 0.0)]).expect("one turned over");
        let end = v(20.0, 0.0, 0.0);
        for (words, body, end, [from, to]) in [
            ("two different points", &square, Vec3::ZERO, [1.0, 3.0]),
            ("finite thicknesses", &square, end, [1.0, f64::NAN]),
            ("one side of zero", &square, end, [-1.0, 3.0]),
            ("one side of zero", &square, end, [0.0, 3.0]),
            ("a closed sheet", &solid, end, [1.0, 3.0]),
            ("needs a solid body", &mesh, end, [1.0, 3.0]),
            ("a curved face", &bowed, end, [1.0, 3.0]),
            ("faces on different planes", &shell, end, [1.0, 3.0]),
            ("faces turned opposite ways", &turned, end, [1.0, 3.0]),
        ] {
            let run = || thicken_tapered(body, Vec3::ZERO, from, end, to, false).map(drop).map_err(|e| e.to_string());
            let ours = run();
            assert!(ours.as_ref().is_err_and(|e| e.contains(words)), "{words}: {ours:?}");
            assert_eq!(OneThickness::asked(run), (ours, [0, 0]), "{words}: refused alike, the kernel not asked");
        }
        let run = || thicken_tapered(&square, Vec3::ZERO, 1.0, end, 3.0, false).map(drop).map_err(|e| e.to_string());
        assert_eq!(OneThickness::asked(run), (Ok(()), [1, 0]), "a sheet solidcore takes is handed to the kernel");
    }

    /// What the registered kernel fails to make goes to solidcore, whose own refusal is given, or
    /// is refused naming that kernel in a run that takes no fallback. Both inputs pass the checks
    /// and fail as they are built: no slope over a profile with a hole, and a slab past the 1000 m
    /// a Thicken takes.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_registered_kernels_failed_tapered_operations_are_solidcores_or_refused() {
        use solidcraft_kernel_api::asked::{Fallback, with_fallback};
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let holed = [holed_square_and_disc()[0].clone()];
        let square = flat_sheet([0.0, 0.0], [20.0, 20.0], None);
        let end = solidcraft_kernel_api::record::Vec3::new(20.0, 0.0, 0.0);
        let sheet = || extrude_sheet_tapered(&Plane::XY, &holed, &[DraftCorner::Round], 0.0, 4.0, 0.0);
        let thick = || thicken_tapered(&square, Vec3::ZERO, 1.0, end, 6e5, false);
        let cases: [(&str, &dyn Fn() -> Result<Body>); 2] = [("needs a taper", &sheet), ("at most 1000000 mm", &thick)];
        for (words, make) in cases {
            let refused = || make().map(drop).expect_err("neither kernel makes it");
            let ours = refused().to_string();
            assert!(ours.contains(words), "{ours}");
            let with = |fallback| crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), || with_fallback(fallback, refused));
            assert_eq!(with(Fallback::Solidcore).to_string(), ours, "solidcore's own refusal");
            let named = with(Fallback::Refuse);
            assert!(matches!(&named, crate::KernelError::Refused { kernel, .. } if kernel == NAME), "{words}: {named}");
        }
    }

    /// The offset of faces picked by index marks the offset family whichever entry is called
    /// (#33587: Frame Trim's cope offsets a surface body's faces through [`offset_surface`]), and
    /// gives what solidcore's own gives: the six faces of a 10 mm cube moved 1 out apart (each a
    /// plane moved along its normal, none meeting another), so six faces in six sheets.
    #[test]
    fn the_offset_of_faces_by_index_marks_the_offset_family() {
        let v = |x: f64, y: f64, z: f64| solidcraft_kernel_api::record::Vec3::new(x, y, z);
        let cube = crate::box_solid(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0)).expect("a cube");
        let all: Vec<usize> = (0..cube.face_count()).collect();
        let _ = take_used();
        let moved = offset_surface(&cube, &all, 1.0, 0.01).expect("offset");
        assert_eq!(take_used().families().collect::<Vec<_>>(), vec![Family::Offset]);
        let (with, kept_apart) = offset_surface_with(&cube, &all, 1.0, 0.01, OffsetCorners::Apart).expect("offset");
        assert_eq!(take_used().families().collect::<Vec<_>>(), vec![Family::Offset]);
        let direct = solidcraft_kernel_solidcore::offset_surface(&cube, &all, 1.0, 0.01).expect("offset");
        assert!(take_used().is_empty(), "solidcore's own marks nothing");
        assert!(kept_apart.is_empty());
        for b in [&moved, &with] {
            assert_eq!((b.face_count(), b.shell_count()), (6, 6));
            assert_eq!((b.face_count(), b.shell_count()), (direct.face_count(), direct.shell_count()));
        }
    }
}
