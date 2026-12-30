//! Facades for the solidcore operations that make a model's geometry and that the crate root
//! otherwise re-exports as they are (`pub use solidcraft_kernel_solidcore::*`): called directly, they
//! never went through [`crate::which`], so a feature built with them saved a result tag naming no
//! family, and a release that changed what they make never reached a design saved before it. Each
//! facade marks its operation's family used ([`crate::result_versions`]) and runs solidcore's.
//! Nothing asks a kernel for these yet, so work that runs on another kernel
//! ([`crate::held_kernel::WorkKernel`]) is refused them, but for a body solidcore holds.
//! Queries, helpers and placement maths stay unnumbered, as [`crate::result_versions::Family::of`]
//! leaves them.

#![allow(clippy::wildcard_imports)]

use cad_geom::plane_geom::PlaneGeom as _;
use cad_geom::vec_geom::Vec3Geom as _;
use solidcraft_kernel_api::{Loop2, Mesh, OpKind, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel_solidcore::history::History;
use solidcraft_kernel_solidcore::*;

use crate::which;

/// [`solidcraft_kernel_solidcore::loft_along_centerline`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_along_centerline(sections: &[(Plane, Loop2)], centerline: &[PathSeg], homogeneous_spacing: bool) -> Result<Body> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::loft_along_centerline(sections, centerline, homogeneous_spacing)
}

/// [`solidcraft_kernel_solidcore::loft_sheet_along_centerline`], marking the Loft operation's family used.
pub fn loft_sheet_along_centerline(sections: &[(Plane, Loop2)], centerline: &[PathSeg], homogeneous_spacing: bool) -> Result<Body> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::loft_sheet_along_centerline(sections, centerline, homogeneous_spacing)
}

/// [`solidcraft_kernel_solidcore::loft_blend`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_blend(sections: &[Vec<Frame>], orders: [Continuity; 2], crown: [f64; 2], samples: usize) -> Result<Body> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::loft_blend(sections, orders, crown, samples)
}

/// [`solidcraft_kernel_solidcore::closed_loft`], marking the Loft operation's family used.
pub fn closed_loft(sections: &[ClosedLoftSection<'_, Body>], orders: [Continuity; 2], crown: [f64; 2], samples: usize) -> Result<(Body, bool)> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&section_bodies(sections), OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::closed_loft(sections, orders, crown, samples)
}

/// [`solidcraft_kernel_solidcore::loft_blend_strips`], marking the Loft operation's family used.
pub fn loft_blend_strips(strips: &[Vec<Vec<Frame>>], orders: [Continuity; 2], crown: [f64; 2], samples: usize) -> Result<Body> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::loft_blend_strips(strips, orders, crown, samples)
}

/// [`solidcraft_kernel_solidcore::loft_regions_shaped`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_regions_shaped(sections: &[(Plane, Region2)], joins: &[bool], shape: &LoftShape) -> Result<Body> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::loft_regions_shaped(sections, joins, shape)
}

/// [`solidcraft_kernel_solidcore::loft_with_rails_shaped`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_with_rails_shaped(sections: &[(Plane, Loop2)], joins: &[bool], rails: &[Vec<Vec3>], fit: RailFit, shape: &LoftShape) -> Result<Body> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::loft_with_rails_shaped(sections, joins, rails, fit, shape)
}

/// [`solidcraft_kernel_solidcore::loft_sheet_planar_g1`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_sheet_planar_g1(sections: &[(Plane, Vec<Seg2>); 2], tangent_at: usize, crown: f64, faced: bool) -> Result<Body> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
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
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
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
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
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
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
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
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::loft_sheet_space_with_rails_legacy_sides(sections, joins, rails, fit, homogeneous_spacing, steady)
}

/// [`solidcraft_kernel_solidcore::loft_sheet_relimited`], marking the Loft operation's family used.
pub fn loft_sheet_relimited(body: &Body, sections: &[SpaceLoftSection], keep: [usize; 2]) -> Result<Body> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[body], OpKind::Loft.name())?;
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
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::loft_sheet_square_ends(sections, joins, faced, continuity, crown, homogeneous_spacing, control_point_ends, steady)
}

/// [`solidcraft_kernel_solidcore::boundary_join`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn boundary_join(target: &Body, made: &Body) -> Result<Body> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[target, made], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::boundary_join(target, made)
}

/// [`solidcraft_kernel_solidcore::boundary_patch`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn boundary_patch(boundaries: &[Boundary], crown: f64, samples: usize) -> Result<Body> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::boundary_patch(boundaries, crown, samples)
}

/// [`solidcraft_kernel_solidcore::crown_loop_sheet`], marking the Loft operation's family used.
pub fn crown_loop_sheet(sheet: &Body, crown: f64, orders: &[Continuity]) -> Result<Body> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[sheet], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::crown_loop_sheet(sheet, crown, orders)
}

/// [`solidcraft_kernel_solidcore::boundary_surface`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn boundary_surface(u: &[BoundaryCurve], v: &[BoundaryCurve]) -> Result<Body> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&curve_bodies(u, v), OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::boundary_surface(u, v)
}

/// [`solidcraft_kernel_solidcore::boundary_surface_noted`], marking the Loft operation's family used.
pub fn boundary_surface_noted(u: &[BoundaryCurve], v: &[BoundaryCurve]) -> Result<(Body, Vec<crate::BoundaryNote>)> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&curve_bodies(u, v), OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::boundary_surface_noted(u, v)
}

/// [`solidcraft_kernel_solidcore::patch_region`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn patch_region(plane: &Plane, region: &Region2) -> Result<Body> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::patch_region(plane, region)
}

/// [`solidcraft_kernel_solidcore::patch_path`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn patch_path(path: &PointPath, crown: f64) -> Result<Body> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::patch_path(path, crown)
}

/// [`solidcraft_kernel_solidcore::ruled_surface_noted`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn ruled_surface_noted(body: &Body, at: &[Vec3], r: &Ruled, handles: &[Option<Vec<Vec3>>]) -> Result<(Body, Vec<crate::RuledNote>)> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[body], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::ruled_surface_noted(body, at, r, handles)
}

/// [`solidcraft_kernel_solidcore::sew_touching_traced`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn sew_touching_traced(faces: &[FaceSpec]) -> Result<(Body, Option<Vec<usize>>)> {
    let _ = which(OpKind::Loft);
    crate::held_kernel::only_solidcore(&[], OpKind::Loft.name())?;
    solidcraft_kernel_solidcore::sew_touching_traced(faces)
}

/// [`solidcraft_kernel_solidcore::extrude_sheet_tapered`], marking the Extrude operation's family used.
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
    crate::held_kernel::only_solidcore(&[], OpKind::Extrude.name())?;
    solidcraft_kernel_solidcore::extrude_sheet_tapered(plane, regions, corners, start, end, taper)
}

/// [`solidcraft_kernel_solidcore::split_body_not_continued`]: why Split Body by a face leaves the
/// body whole where the face's surface ends inside it and can't be continued past that edge.
/// `None` too for a body another kernel holds, in work on that kernel: solidcore's reasons are not
/// that kernel's, and the split's own answer stands without them.
pub fn split_body_not_continued(body: &Body, sheet: &Body, face: usize) -> Result<Option<String>> {
    let _ = which(OpKind::Split);
    if crate::held_kernel::only_solidcore(&[body, sheet], OpKind::Split.name()).is_err() {
        return Ok(None);
    }
    solidcraft_kernel_solidcore::split_body_not_continued(body, sheet, face)
}

/// [`solidcraft_kernel_solidcore::touch_on_plane`]: where a plane crosses a place at which a
/// body touches itself.
pub fn touch_on_plane(body: &Body, plane: &Plane) -> Result<Option<Vec3>> {
    let _ = which(OpKind::Split);
    crate::held_kernel::only_solidcore(&[body], OpKind::Split.name())?;
    solidcraft_kernel_solidcore::touch_on_plane(body, plane)
}

/// [`solidcraft_kernel_solidcore::split_sheet_where_it_cuts`], marking the Split operation's family used.
/// Asked first of the kernel holding both surfaces (or importing the sheet), each part adopted over
/// `[body]`; else solidcore's.
#[allow(clippy::too_many_arguments)]
pub fn split_sheet_where_it_cuts(body: &Body, sheet: &Body) -> Result<Option<Vec<Body>>> {
    crate::held_kernel::one_kernel(&[body, sheet], OpKind::Split.name())?;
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
    crate::held_kernel::only_solidcore(&[&[walls][..], bodies].concat(), OpKind::Split.name())?;
    solidcraft_kernel_solidcore::stop_at_bodies(walls, bodies, starts, along)
}

/// [`solidcraft_kernel_solidcore::trim_sheet_keep`], marking the Split operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn trim_sheet_keep(body: &Body, sheet: &Body, keep: TrimKeep) -> Result<Body> {
    let _ = which(OpKind::Split);
    crate::held_kernel::only_solidcore(&[body, sheet], OpKind::Split.name())?;
    solidcraft_kernel_solidcore::trim_sheet_keep(body, sheet, keep)
}

/// [`solidcraft_kernel_solidcore::extrude_to_next`], marking the Split operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn extrude_to_next(prism: &Body, bodies: &[&Body], along: Vec3) -> Result<ToNextEnd> {
    let _ = which(OpKind::Split);
    crate::held_kernel::only_solidcore(&[&[prism][..], bodies].concat(), OpKind::Split.name())?;
    solidcraft_kernel_solidcore::extrude_to_next(prism, bodies, along)
}

/// [`solidcraft_kernel_solidcore::cut_to_next`], marking the Split operation's family used.
pub fn cut_to_next(prism: &Body, bodies: &[&Body], along: Vec3) -> Result<ToNextEnd> {
    let _ = which(OpKind::Split);
    crate::held_kernel::only_solidcore(&[&[prism][..], bodies].concat(), OpKind::Split.name())?;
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
    crate::held_kernel::only_solidcore(bodies, OpKind::Split.name())?;
    if draft.is_some() {
        let _ = which(OpKind::Draft);
    }
    solidcraft_kernel_solidcore::wall_to_next(wall, draft, bodies)
}

/// [`solidcraft_kernel_solidcore::face_split_extended`], marking the Split operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn face_split_extended(tool: &Body, target: &Body, face: usize, plane: &Plane, start: f64, far: f64) -> Result<Option<Vec<Body>>> {
    let _ = which(OpKind::Split);
    crate::held_kernel::only_solidcore(&[tool, target], OpKind::Split.name())?;
    solidcraft_kernel_solidcore::face_split_extended(tool, target, face, plane, start, far)
}

/// [`solidcraft_kernel_solidcore::face_split_if_on_face`], marking the Split operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn face_split_if_on_face(tool: &Body, target: &Body, face: usize, near: Vec3, plane: &Plane, start: f64, far: f64) -> Result<Option<Vec<Body>>> {
    let _ = which(OpKind::Split);
    crate::held_kernel::only_solidcore(&[tool, target], OpKind::Split.name())?;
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
    crate::held_kernel::only_solidcore(&[body], OpKind::Split.name())?;
    crate::held_kernel::reran(OpKind::Split.name(), || solidcraft_kernel_solidcore::untrim(body, face, holes, outer, in_place))
}

/// [`solidcraft_kernel_solidcore::stitch_split`], marking the Split operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn stitch_split(bodies: &[&Body], tolerance: f64) -> Result<Body> {
    let _ = which(OpKind::Split);
    crate::held_kernel::only_solidcore(bodies, OpKind::Split.name())?;
    solidcraft_kernel_solidcore::stitch_split(bodies, tolerance)
}

/// [`solidcraft_kernel_solidcore::faceted_boolean`], marking the Boolean operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn faceted_boolean(a: &Body, b: &Mesh, op: BoolOp, tol: f64) -> Result<Option<Body>> {
    let _ = which(OpKind::Boolean);
    crate::held_kernel::only_solidcore(&[a], OpKind::Boolean.name())?;
    solidcraft_kernel_solidcore::faceted_boolean(a, b, op, tol)
}

/// The bodies whose edges the sections of a closed loft are.
fn section_bodies<'a>(sections: &[ClosedLoftSection<'a, Body>]) -> Vec<&'a Body> {
    sections
        .iter()
        .filter_map(|section| match section {
            ClosedLoftSection::Edges { body, .. } => Some(*body),
            ClosedLoftSection::Curves { .. } => None,
        })
        .collect()
}

/// The bodies whose edges the curves of a boundary surface are.
fn curve_bodies<'a>(u: &[BoundaryCurve<'a>], v: &[BoundaryCurve<'a>]) -> Vec<&'a Body> {
    u.iter()
        .chain(v)
        .filter_map(|curve| match &curve.source {
            solidcraft_kernel_api::op_values::CurveSource::Edges { body, .. } => Some(*body),
            _ => None,
        })
        .collect()
}

/// `body`, which another kernel holds, met with `tool`, a box or a region of planes solidcore just
/// made for the cut. The tool crosses to the kernel of `body` by design: its flat faces cross
/// exactly, and it is dropped after the cut. `body` itself does not cross.
fn cut_by_own(body: &Body, tool: &Body) -> Result<Option<Body>> {
    crate::held_kernel::one_kernel(&[body], OpKind::Boolean.name())?;
    crate::held_kernel::crossing(|| crate::boolean(body, tool, BoolOp::Intersect))
}

/// [`solidcraft_kernel_solidcore::half_space`], marking the Boolean operation's family used. For
/// a body another kernel holds, the intersection with the box is the router's boolean
/// ([`crate::boolean`]), which that kernel makes; the box is solidcore's.
#[allow(clippy::too_many_arguments)]
pub fn half_space(body: &Body, plane: &Plane, positive: bool) -> Result<(Option<Body>, Body)> {
    let _ = which(OpKind::Boolean);
    if body.held_body().is_some() {
        return solidcraft_kernel_solidcore::half_space_with(body, plane, positive, cut_by_own);
    }
    solidcraft_kernel_solidcore::half_space(body, plane, positive)
}

/// [`solidcraft_kernel_solidcore::half_space_part`], marking the Boolean operation's family
/// used. For a body another kernel holds, the intersection with the box is the router's boolean
/// ([`crate::boolean`]), which that kernel makes; the box is solidcore's.
pub fn half_space_part(body: &Body, plane: &Plane, positive: bool) -> Result<Option<Body>> {
    let _ = which(OpKind::Boolean);
    if body.held_body().is_some() {
        return solidcraft_kernel_solidcore::half_space_part_with(body, plane, positive, cut_by_own);
    }
    solidcraft_kernel_solidcore::half_space_part(body, plane, positive)
}

/// [`solidcraft_kernel_solidcore::half_space_body_sized`], marking the Boolean operation's family
/// used. For a body another kernel holds, the intersection with the box is the router's boolean
/// ([`crate::boolean`]), which that kernel makes; the box is solidcore's.
pub fn half_space_body_sized(body: &Body, plane: &Plane, positive: bool) -> Result<(Option<Body>, Body)> {
    let _ = which(OpKind::Boolean);
    if body.held_body().is_some() {
        return solidcraft_kernel_solidcore::half_space_body_sized_with(body, plane, positive, cut_by_own);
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
        return solidcraft_kernel_solidcore::behind_planes_with(body, planes, cut_by_own);
    }
    solidcraft_kernel_solidcore::behind_planes(body, planes)
}

/// [`solidcraft_kernel_solidcore::intersect_prism`], marking the Boolean operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn intersect_prism(body: &Body, plane: &Plane, region: &Region2, start: f64, end: f64) -> Result<Option<Body>> {
    let _ = which(OpKind::Boolean);
    crate::held_kernel::only_solidcore(&[body], OpKind::Boolean.name())?;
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
    crate::held_kernel::only_solidcore(&[body], OpKind::OffsetFaces.name())?;
    solidcraft_kernel_solidcore::inset_face(body, face, distance, keep, tolerance)
}

/// [`solidcraft_kernel_solidcore::offset_on_face`], marking the OffsetFaces operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn offset_on_face(body: &Body, face: usize, from: OffsetFrom<'_>, distance: f64, toward: Vec3, tolerance: f64) -> Result<FaceOffset> {
    let _ = which(OpKind::OffsetFaces);
    crate::held_kernel::only_solidcore(&[body], OpKind::OffsetFaces.name())?;
    solidcraft_kernel_solidcore::offset_on_face(body, face, from, distance, toward, tolerance)
}

/// [`solidcraft_kernel_solidcore::offset_on_face_to`], the form a linked sketch uses. It marks no
/// family, as before: a sketch's curves are no feature's result.
pub fn offset_on_face_to(
    body: &Body,
    face: usize,
    from: OffsetFrom<'_>,
    distance: f64,
    toward: impl Into<solidcraft_kernel_api::op_values::OffsetToward>,
    tolerance: f64,
    flip: bool,
) -> Result<FaceOffset> {
    crate::held_kernel::only_solidcore(&[body], OpKind::OffsetFaces.name())?;
    solidcraft_kernel_solidcore::offset_on_face_to(body, face, from, distance, toward, tolerance, flip)
}

/// [`solidcraft_kernel_solidcore::offset_surface`], marking the OffsetFaces operation's family
/// used: the faces picked by index moved along their normals and stitched
/// ([`crate::surfaces::offset_faces`]), so a feature built on it (Frame Trim's cope to a surface
/// body, a weld's face copy, Midsurface's sheets) is rebuilt by an `offset-` pending file. Only
/// the mark is added: solidcore's runs, as it did when this name was its re-export.
pub fn offset_surface(body: &Body, faces: &[usize], distance: f64, tolerance: f64) -> Result<Body> {
    let _ = which(OpKind::OffsetFaces);
    crate::held_kernel::only_solidcore(&[body], OpKind::OffsetFaces.name())?;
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
    crate::held_kernel::only_solidcore(&[body], OpKind::OffsetFaces.name())?;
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
    crate::held_kernel::only_solidcore(&[base, skin], OpKind::Split.name())?;
    solidcraft_kernel_solidcore::replace_matched_face(base, face, skin, cut, tolerance)
}

/// [`solidcraft_kernel_solidcore::fair_faces`], marking the OffsetFaces operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn fair_faces(body: &Body, faces: &[usize], opts: &FairOptions) -> Result<(Body, FairReport)> {
    let _ = which(OpKind::OffsetFaces);
    crate::held_kernel::only_solidcore(&[body], OpKind::OffsetFaces.name())?;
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
    crate::held_kernel::only_solidcore(&[body, target], OpKind::OffsetFaces.name())?;
    crate::result_versions::mark_family(crate::result_versions::Family::Split);
    solidcraft_kernel_solidcore::match_surface_with_warning(body, faces, target, target_pick, order, turned_side, keep_others)
}

/// [`solidcraft_kernel_solidcore::thicken_opposite_sides`], marking the Thicken operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn thicken_opposite_sides(body: &Body, thickness: f64) -> Result<(Body, History)> {
    let _ = which(OpKind::Thicken);
    crate::held_kernel::only_solidcore(&[body], OpKind::Thicken.name())?;
    solidcraft_kernel_solidcore::thicken_opposite_sides(body, thickness)
}

/// [`solidcraft_kernel_solidcore::thicken_tapered`], marking the Thicken operation's family used:
/// a sheet thickened `from_thickness` at `from` changing at a constant rate to `to_thickness` at
/// `to` (tangency-labs/solidcraft#34045). The Boolean operation's too: the slab is cut back by one, so
/// a change to what a boolean makes must rebuild a saved tapered Thicken as well.
pub fn thicken_tapered(body: &Body, from: Vec3, from_thickness: f64, to: Vec3, to_thickness: f64, symmetric: bool) -> Result<Body> {
    let _ = which(OpKind::Thicken);
    crate::held_kernel::only_solidcore(&[body], OpKind::Thicken.name())?;
    let _ = which(OpKind::Boolean);
    solidcraft_kernel_solidcore::thicken_tapered(body, from, from_thickness, to, to_thickness, symmetric)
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
    crate::held_kernel::only_solidcore(&[body], OpKind::Exchange.name())?;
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
    crate::held_kernel::only_solidcore(&[body], OpKind::Exchange.name())?;
    solidcraft_kernel_solidcore::reduce_mesh(body, target)
}

/// What the refusal of a Form's sheet calls it.
const FORM_SHEET: &str = "form sheet";

/// [`solidcraft_kernel_solidcore::nurbs_sheet`], a sheet of a Form. No operation's family is marked used by the
/// sheets of a Form, as before: marking one would change the tag designs with a Form are saved with.
pub fn nurbs_sheet(surface: &TensorSurface) -> Result<Body> {
    crate::held_kernel::only_solidcore(&[], FORM_SHEET)?;
    solidcraft_kernel_solidcore::nurbs_sheet(surface)
}

/// [`solidcraft_kernel_solidcore::nurbs_region_sheet`], as [`nurbs_sheet`].
pub fn nurbs_region_sheet(surface: &TensorSurface, boundaries: &[Vec<[f64; 2]>]) -> Result<Body> {
    crate::held_kernel::only_solidcore(&[], FORM_SHEET)?;
    solidcraft_kernel_solidcore::nurbs_region_sheet(surface, boundaries)
}

/// [`solidcraft_kernel_solidcore::nurbs_region_sheet_with_planar_support`], as [`nurbs_sheet`].
pub fn nurbs_region_sheet_with_planar_support(surface: &TensorSurface, boundaries: &[Vec<[f64; 2]>]) -> Result<Body> {
    crate::held_kernel::only_solidcore(&[], FORM_SHEET)?;
    solidcraft_kernel_solidcore::nurbs_region_sheet_with_planar_support(surface, boundaries)
}

/// [`solidcraft_kernel_solidcore::fitted_nurbs_sheet`], as [`nurbs_sheet`].
pub fn fitted_nurbs_sheet(surface: &TensorSurface, tolerance: f64) -> Result<(Body, f64)> {
    crate::held_kernel::only_solidcore(&[], FORM_SHEET)?;
    solidcraft_kernel_solidcore::fitted_nurbs_sheet(surface, tolerance)
}

/// [`solidcraft_kernel_solidcore::fitted_nurbs_region_sheet`], as [`nurbs_sheet`].
pub fn fitted_nurbs_region_sheet(surface: &TensorSurface, boundaries: &[Vec<[f64; 2]>], tolerance: f64) -> Result<(Body, f64)> {
    crate::held_kernel::only_solidcore(&[], FORM_SHEET)?;
    solidcraft_kernel_solidcore::fitted_nurbs_region_sheet(surface, boundaries, tolerance)
}

// The makers below were called straight in solidcore's adapter. Each is only held to the rule that
// the body decides, and marks no family, as before: a design that uses one keeps the result tag it
// is saved with.

/// [`solidcraft_kernel_solidcore::dome`], refused on a body another kernel holds.
pub fn dome(body: &Body, face: usize, height: f64, shape: DomeShape, reverse: bool) -> Result<Body> {
    crate::held_kernel::only_solidcore(&[body], "dome")?;
    solidcraft_kernel_solidcore::dome(body, face, height, shape, reverse)
}

/// [`solidcraft_kernel_solidcore::sew`]: a body made from nothing, so solidcore's work only.
pub fn sew(faces: &[FaceSpec]) -> Result<Body> {
    crate::held_kernel::only_solidcore(&[], "sew")?;
    solidcraft_kernel_solidcore::sew(faces)
}

/// [`solidcraft_kernel_solidcore::solid_from_faces`]: a body made from nothing, as [`sew`].
pub fn solid_from_faces(solid: &solidcraft_kernel_api::faces::Solid) -> Result<Body> {
    crate::held_kernel::only_solidcore(&[], "solid from faces")?;
    solidcraft_kernel_solidcore::solid_from_faces(solid)
}

/// [`solidcraft_kernel_solidcore::sweep_smooth`]: a body made from nothing, as [`sew`].
pub fn sweep_smooth(plane: &Plane, region: &Region2, path: &[PathSeg], tolerance: f64, ends: [PathEnd; 2]) -> Result<Option<Body>> {
    crate::held_kernel::only_solidcore(&[], OpKind::Sweep.name())?;
    solidcraft_kernel_solidcore::sweep_smooth(plane, region, path, tolerance, ends)
}

/// [`solidcraft_kernel_solidcore::patch_edges_report`], refused on a body another kernel holds.
pub fn patch_edges_report(body: &Body, at: &[Vec3], spec: &PatchSpec) -> Result<(Body, PatchReport)> {
    crate::held_kernel::only_solidcore(&[body], "patch")?;
    solidcraft_kernel_solidcore::patch_edges_report(body, at, spec)
}

/// [`solidcraft_kernel_solidcore::patch_edges_across`], as [`patch_edges_report`].
pub fn patch_edges_across(bodies: &[&Body], at: &[Vec3], spec: &PatchSpec) -> Result<(Body, PatchReport)> {
    crate::held_kernel::only_solidcore(bodies, "patch")?;
    solidcraft_kernel_solidcore::patch_edges_across(bodies, at, spec)
}

/// [`solidcraft_kernel_solidcore::paired_riser_rounds`]. On a body another kernel holds the fillet's
/// own refusal stands: the pair is solidcore's second try at what it refused.
pub fn paired_riser_rounds(refused: KernelError, body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn) -> Result<(Body, Vec<Vec3>)> {
    if crate::held_kernel::only_solidcore(&[body], OpKind::Fillet.name()).is_err() {
        return Err(refused);
    }
    solidcraft_kernel_solidcore::paired_riser_rounds(refused, body, edges, radius, turn)
}

/// [`solidcraft_kernel_solidcore::rounded_parts`], refused on a body another kernel holds.
pub fn rounded_parts(body: &Body, a: Vec3, b: Vec3) -> Result<(Body, Vec<Body>)> {
    crate::held_kernel::only_solidcore(&[body], "rounded parts")?;
    solidcraft_kernel_solidcore::rounded_parts(body, a, b)
}

/// [`solidcraft_kernel_solidcore::faces_crossed_from`], refused on a body another kernel holds.
pub fn faces_crossed_from(
    solid: &Body,
    sheet: &Body,
    at: Vec3,
    kept: Vec3,
    extend: bool,
    sides: ShortSides,
) -> Result<Option<(Body, Option<FurtherSide>)>> {
    crate::held_kernel::only_solidcore(&[solid, sheet], "faces a seam crosses")?;
    solidcraft_kernel_solidcore::faces_crossed_from(solid, sheet, at, kept, extend, sides)
}

/// [`solidcraft_kernel_solidcore::seam_ends_rejoined`], refused on a body another kernel holds.
pub fn seam_ends_rejoined(apart: &SeamEndsSetApart, blended: &Body) -> Result<Body> {
    crate::held_kernel::only_solidcore(&[blended], "seam ends")?;
    solidcraft_kernel_solidcore::seam_ends_rejoined(apart, blended)
}

/// [`solidcraft_kernel_solidcore::split_at_facing_side`], refused on a body another kernel holds.
pub fn split_at_facing_side(tool: &Body, sheet: &Body, face: usize, near: Vec3, travel: Vec3) -> Result<Vec<Body>> {
    crate::held_kernel::only_solidcore(&[tool, sheet], OpKind::Split.name())?;
    solidcraft_kernel_solidcore::split_at_facing_side(tool, sheet, face, near, travel)
}

/// [`solidcraft_kernel_solidcore::trim_dropped_keep`], refused on a body another kernel holds.
pub fn trim_dropped_keep(body: &Body, plane: &Plane, curves: &[Vec<Seg2>], keep: TrimKeep) -> Result<Body> {
    crate::held_kernel::only_solidcore(&[body], "trim")?;
    solidcraft_kernel_solidcore::trim_dropped_keep(body, plane, curves, keep)
}

/// [`solidcraft_kernel_solidcore::bridge`]: a body made from nothing, as [`sew`].
pub fn bridge(a: &[Frame], b: &[Frame], orders: [Continuity; 2], crown: [f64; 2]) -> Result<Body> {
    crate::held_kernel::only_solidcore(&[], "bridge")?;
    solidcraft_kernel_solidcore::bridge(a, b, orders, crown)
}

/// The most rounds a search for the radius that fits builds on another kernel, those that ask
/// which groups of edges fit as they are and the one it ends on included: twice what solidcore's
/// search spends on one radius. A refusal that names the size settles it in a few.
const MOST_ROUNDS: usize = 44;

/// [`solidcraft_kernel_solidcore::fillet_max_each_removing`]. On a body another kernel holds the same
/// search builds that kernel's rounds ([`crate::fillet_removing`]), at most [`MOST_ROUNDS`] of them,
/// and stops before the next one on a cancel.
#[allow(clippy::type_complexity)]
pub fn fillet_max_each_removing(
    body: &Body,
    edges: &[Vec3],
    radius: f64,
    turn: FilletTurn,
    hint: Option<f64>,
) -> Result<Option<(Vec<f64>, Body, Vec<Vec3>)>> {
    if !crate::held_kernel::on_another(&[body], "reduced fillet")? {
        return solidcraft_kernel_solidcore::fillet_max_each_removing(body, edges, radius, turn, hint);
    }
    let at = |picks: &[Vec3], r: f64| crate::fillet_removing(body, picks, r, turn);
    // The interface's rounds at a radius per edge don't say which edges are gone.
    let each = |radii: &[f64]| crate::fillet_each(body, edges, radii, turn).map(|b| (b, None));
    // Of all the rounds tried only the one kept says something about the result.
    let search = || solidcraft_kernel_solidcore::fillet_max_each_by(body, edges, radius, hint, MOST_ROUNDS, &at, &each);
    let found = crate::held_kernel::noting(search).0.map_err(crate::held_kernel::or_a_stop)?;
    if let Some(kept) = found.as_ref().and_then(|(_, made, _)| made.held_body()) {
        crate::held_kernel::noted(kept.notes());
    }
    Ok(found)
}

/// [`solidcraft_kernel_solidcore::chamfer_max_why`], refused on a body another kernel holds: the
/// sizes solidcore builds there are not that kernel's.
pub fn chamfer_max_why(body: &Body, edges: &[Vec3], distance: f64, hint: Option<f64>) -> Result<FitSearch> {
    crate::held_kernel::only_solidcore(&[body], "largest chamfer")?;
    solidcraft_kernel_solidcore::chamfer_max_why(body, edges, distance, hint)
}

/// [`solidcraft_kernel_solidcore::chamfer_sides_max_why`], refused as [`chamfer_max_why`].
pub fn chamfer_sides_max_why(
    body: &Body,
    edges: &[Vec3],
    d1: f64,
    side: ChamferSide,
    first: impl Into<solidcraft_kernel_api::FirstFace>,
) -> Result<FitSearch> {
    crate::held_kernel::only_solidcore(&[body], "largest chamfer")?;
    solidcraft_kernel_solidcore::chamfer_sides_max_why(body, edges, d1, side, first)
}

/// [`solidcraft_kernel_solidcore::revolve_about_axis`]. In work that runs on another kernel that
/// kernel turns the same profile, as [`crate::revolve`] asks it.
#[must_use]
pub fn revolve_about_axis(at: Vec3, dir: Vec3, pts: &[[f64; 2]]) -> Vec<Body> {
    if crate::held_kernel::held_to().is_none_or(|work| work.name() == solidcraft_kernel_api::route::SOLIDCORE) {
        return solidcraft_kernel_solidcore::revolve_about_axis(at, dir, pts);
    }
    let up = -dir;
    let Some(plane) = Plane::new(at, up.any_perp(), up) else { return Vec::new() };
    let pts: Vec<Vec2> = pts.iter().map(|p| Vec2::new(p[0], p[1])).collect();
    let region = Region2 { outer: Loop2::polygon(&pts), holes: Vec::new() };
    crate::revolve(&plane, &[region], Vec2::ZERO, Vec2::Y, std::f64::consts::TAU).unwrap_or_else(|e| {
        log::warn!("a profile turned about an axis: {e}");
        Vec::new()
    })
}

/// [`solidcraft_kernel_solidcore::seam_ends_set_apart`], refused on a body another kernel holds.
pub fn seam_ends_set_apart(sewn: &Body) -> Result<Option<SeamEndsSetApart>> {
    crate::held_kernel::only_solidcore(&[sewn], "seam ends")?;
    solidcraft_kernel_solidcore::seam_ends_set_apart(sewn)
}

/// [`solidcraft_kernel_solidcore::split_by_plane`]; a body another kernel holds is parted by that
/// kernel, each side by [`half_space_part`].
pub fn split_by_plane(body: &Body, plane: &Plane) -> Result<Vec<Body>> {
    if body.held_body().is_none() {
        return solidcraft_kernel_solidcore::split_by_plane(body, plane);
    }
    let mut out = Vec::new();
    for positive in [true, false] {
        out.extend(half_space_part(body, plane, positive)?);
    }
    Ok(out)
}

/// [`solidcraft_kernel_solidcore::reduce_mesh_with_cleanup`], as [`reduce_mesh`].
pub fn reduce_mesh_with_cleanup(body: &Body, target: usize) -> Result<(Body, usize, usize)> {
    crate::held_kernel::only_solidcore(&[body], OpKind::Exchange.name())?;
    solidcraft_kernel_solidcore::reduce_mesh_with_cleanup(body, target)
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
