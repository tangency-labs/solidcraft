//! Facades for the solidcore operations that make a model's geometry and that the crate root
//! otherwise re-exports as they are (`pub use solidcraft_kernel_solidcore::*`): called directly, they
//! never went through [`crate::which`], so a feature built with them saved a result tag naming no
//! family, and a release that changed what they make never reached a design saved before it. Each
//! facade marks its operation's family used ([`crate::result_versions`]) and runs solidcore's.
//! Those made of operations the router asks a kernel for run on the kernel that holds the bodies,
//! step by step ([`by_its_kernel`], and the cuts at a plane), and the lofts ([`lofted`]) and what runs
//! To Next ask the kernel for the whole of it. Nothing asks a kernel for the others
//! yet, so work that runs on another kernel ([`crate::held_kernel::WorkKernel`]) is refused them,
//! but for a body solidcore holds.
//! Queries, helpers and placement maths stay unnumbered, as [`crate::result_versions::Family::of`]
//! leaves them.

#![allow(clippy::wildcard_imports)]

use cad_geom::plane_geom::PlaneGeom as _;
use cad_geom::vec_geom::Vec3Geom as _;
use solidcraft_kernel_api::op_values::{MatchSeam, SpaceLoftGuides};
use solidcraft_kernel_api::{BackendError, HeldBody, HeldKernel, Loop2, Mesh, OpKind, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_kernel_solidcore::adopt;
use solidcraft_kernel_solidcore::history::History;
use solidcraft_kernel_solidcore::*;

use crate::which;

/// A loft from no bodies: made by the kernel the route asks first (`ask`), and adopted, or by
/// solidcore (`run`) where none is asked or it doesn't take it, as every routed loft.
///
/// # Errors
/// The refusal of whichever makes it, or [`crate::KernelError::Refused`] in work on another kernel
/// that didn't make it.
fn lofted(
    ask: impl FnOnce(&dyn HeldKernel) -> Option<std::result::Result<std::sync::Arc<dyn HeldBody>, BackendError>>,
    run: impl FnOnce() -> Result<Body>,
) -> Result<Body> {
    let op = OpKind::Loft;
    let _ = which(op);
    if let Some(made) = crate::held_kernel::ask(op.name(), ask) {
        return made.and_then(adopt::made_from_nothing);
    }
    crate::held_kernel::reran(op.name(), run)
}

/// Whether an operation made of routed ones (`op` names it) runs through the router on `bodies`,
/// so that the kernel holding them makes each step: where another kernel holds one of them. Else
/// solidcore's own runs, unchanged.
///
/// # Errors
/// [`crate::KernelError::Refused`] in work on one kernel, where `bodies` are of two kernels.
fn by_its_kernel(bodies: &[&Body], op: OpKind) -> Result<bool> {
    if bodies.iter().any(|b| b.held_body().is_some()) {
        crate::held_kernel::one_kernel(bodies, op.name())?;
        return Ok(true);
    }
    crate::held_kernel::only_solidcore(bodies, op.name())?;
    Ok(false)
}

/// [`solidcraft_kernel_solidcore::loft_along_centerline`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_along_centerline(sections: &[(Plane, Loop2)], centerline: &[PathSeg], homogeneous_spacing: bool) -> Result<Body> {
    lofted(
        |k| k.loft_along_centerline(sections, &adopt::sweep_path(centerline), homogeneous_spacing),
        || solidcraft_kernel_solidcore::loft_along_centerline(sections, centerline, homogeneous_spacing),
    )
}

/// [`solidcraft_kernel_solidcore::loft_sheet_along_centerline`], marking the Loft operation's family used.
pub fn loft_sheet_along_centerline(sections: &[(Plane, Loop2)], centerline: &[PathSeg], homogeneous_spacing: bool) -> Result<Body> {
    let solid = loft_along_centerline(sections, centerline, homogeneous_spacing)?;
    if by_its_kernel(&[&solid], OpKind::Loft)? {
        return solidcraft_kernel_solidcore::walls_of_loft(&solid, crate::remove_faces);
    }
    solidcraft_kernel_solidcore::walls_of_loft(&solid, solidcraft_kernel_solidcore::remove_faces)
}

/// [`solidcraft_kernel_solidcore::loft_blend`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_blend(sections: &[Vec<Frame>], orders: [Continuity; 2], crown: [f64; 2], samples: usize) -> Result<Body> {
    lofted(
        |k| k.loft_blend(&[sections.to_vec()], orders, crown, samples),
        || solidcraft_kernel_solidcore::loft_blend(sections, orders, crown, samples),
    )
}

/// [`solidcraft_kernel_solidcore::closed_loft`], marking the Loft operation's family used. Made by
/// the kernel that holds the bodies of the picked edges.
pub fn closed_loft(sections: &[ClosedLoftSection<'_, Body>], orders: [Continuity; 2], crown: [f64; 2], samples: usize) -> Result<(Body, bool)> {
    let op = OpKind::Loft;
    let _ = which(op);
    if let Some(operands) = crate::held_kernel::holds_all(&section_bodies(sections), op.name()) {
        let operands = operands?;
        let ask = |k: &dyn HeldKernel| {
            // The bodies of the picked edges in the sections' order, as `section_bodies` has them.
            let mut bodies = operands.iter();
            let held = sections.iter().map(|section| match section {
                ClosedLoftSection::Edges { edges, .. } => bodies.next().map(|body| ClosedLoftSection::Edges { body: body.held(), edges }),
                ClosedLoftSection::Curves { section, chords } => Some(ClosedLoftSection::Curves { section, chords }),
            });
            k.closed_loft(&held.collect::<Option<Vec<_>>>()?, orders, crown, samples)
        };
        if let Some(made) = crate::held_kernel::ask(op.name(), ask) {
            return made.and_then(|(body, corners)| Ok((adopt::made_from_nothing(body)?, corners)));
        }
    }
    crate::held_kernel::reran(op.name(), || solidcraft_kernel_solidcore::closed_loft(sections, orders, crown, samples))
}

/// [`solidcraft_kernel_solidcore::loft_blend_strips`], marking the Loft operation's family used.
pub fn loft_blend_strips(strips: &[Vec<Vec<Frame>>], orders: [Continuity; 2], crown: [f64; 2], samples: usize) -> Result<Body> {
    lofted(|k| k.loft_blend(strips, orders, crown, samples), || solidcraft_kernel_solidcore::loft_blend_strips(strips, orders, crown, samples))
}

/// [`solidcraft_kernel_solidcore::loft_regions_shaped`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_regions_shaped(sections: &[(Plane, Region2)], joins: &[bool], shape: &LoftShape) -> Result<Body> {
    lofted(|k| k.loft_regions_shaped(sections, joins, shape), || solidcraft_kernel_solidcore::loft_regions_shaped(sections, joins, shape))
}

/// [`solidcraft_kernel_solidcore::loft_with_rails_shaped`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_with_rails_shaped(sections: &[(Plane, Loop2)], joins: &[bool], rails: &[Vec<Vec3>], fit: RailFit, shape: &LoftShape) -> Result<Body> {
    lofted(
        |k| k.loft_shaped(sections, joins, rails, fit, shape),
        || solidcraft_kernel_solidcore::loft_with_rails_shaped(sections, joins, rails, fit, shape),
    )
}

/// [`solidcraft_kernel_solidcore::loft_sheet_planar_g1`], marking the Loft operation's family used.
#[allow(clippy::too_many_arguments)]
pub fn loft_sheet_planar_g1(sections: &[(Plane, Vec<Seg2>); 2], tangent_at: usize, crown: f64, faced: bool) -> Result<Body> {
    lofted(
        |k| k.loft_sheet_planar_g1(sections, tangent_at, crown, faced),
        || solidcraft_kernel_solidcore::loft_sheet_planar_g1(sections, tangent_at, crown, faced),
    )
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
    lofted(
        |k| k.loft_sheet_shaped(sections, joins, rails, fit, faced, shape),
        || solidcraft_kernel_solidcore::loft_sheet_shaped(sections, joins, rails, fit, faced, shape),
    )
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
    lofted(
        |k| k.loft_sheet_space(sections, joins, SpaceLoftGuides::Rails { rails, fit }, true, homogeneous_spacing, steady),
        || solidcraft_kernel_solidcore::loft_sheet_space_with_rails_joined(sections, joins, rails, fit, homogeneous_spacing, steady),
    )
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
    lofted(
        |k| k.loft_sheet_space(sections, joins, SpaceLoftGuides::Connectors(connectors), faced, homogeneous_spacing, steady),
        || solidcraft_kernel_solidcore::loft_sheet_space_connected(sections, joins, connectors, faced, homogeneous_spacing, steady),
    )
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
    lofted(
        |k| k.loft_sheet_space(sections, joins, SpaceLoftGuides::Rails { rails, fit }, false, homogeneous_spacing, steady),
        || solidcraft_kernel_solidcore::loft_sheet_space_with_rails_legacy_sides(sections, joins, rails, fit, homogeneous_spacing, steady),
    )
}

/// [`solidcraft_kernel_solidcore::loft_sheet_relimited`], marking the Loft operation's family used.
pub fn loft_sheet_relimited(body: &Body, sections: &[SpaceLoftSection], keep: [usize; 2]) -> Result<Body> {
    let ask = |k: &dyn HeldKernel, h: &dyn HeldBody| k.loft_sheet_relimited(h, sections, keep);
    if let Some(made) = crate::modelling::held_as(body, OpKind::Loft, ask, |made| adopt::made_on(made, body)) {
        return made;
    }
    let _ = which(OpKind::Loft);
    crate::held_kernel::reran(OpKind::Loft.name(), || solidcraft_kernel_solidcore::loft_sheet_relimited(body, sections, keep))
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
    let shape = LoftShape { continuity, homogeneous_spacing, control_point_ends, steady_halves: steady, ..LoftShape::default() };
    lofted(
        |k| k.loft_sheet_square_ends(sections, joins, faced, crown, &shape),
        || {
            solidcraft_kernel_solidcore::loft_sheet_square_ends(
                sections,
                joins,
                faced,
                continuity,
                crown,
                homogeneous_spacing,
                control_point_ends,
                steady,
            )
        },
    )
}

/// [`solidcraft_kernel_solidcore::boundary_join`], marking the Loft operation's family used.
/// For bodies another kernel holds, that kernel makes each step ([`by_its_kernel`]).
#[allow(clippy::too_many_arguments)]
pub fn boundary_join(target: &Body, made: &Body) -> Result<Body> {
    let _ = which(OpKind::Loft);
    if by_its_kernel(&[target, made], OpKind::Loft)? {
        return solidcraft_kernel_solidcore::boundary_join_with(target, made, crate::stitch);
    }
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

/// [`solidcraft_kernel_solidcore::boundary_side_seams`]: a measurement, which marks no family.
pub fn boundary_side_seams(
    made: &Body,
    curve: &BoundaryCurve,
    samples: usize,
    tolerances: crate::ContinuityTolerances,
) -> Result<Option<crate::ContinuityReport>> {
    solidcraft_kernel_solidcore::boundary_side_seams(made, curve, samples, tolerances)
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

/// [`solidcraft_kernel_solidcore::ruled_chain_edge_direction`].
pub fn ruled_chain_edge_direction(
    body: &Body,
    old_edges: &[Vec3],
    old_chain_side: Option<(Vec3, Vec3)>,
    new_edges: &[Vec3],
) -> Result<Option<(Vec3, Vec3)>> {
    solidcraft_kernel_solidcore::ruled_chain_edge_direction(body, old_edges, old_chain_side, new_edges)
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
    crate::held_kernel::only_solidcore(&[], OpKind::Extrude.name())?;
    crate::held_kernel::reran(what, || solidcraft_kernel_solidcore::extrude_sheet_tapered(plane, regions, corners, start, end, taper))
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

/// Those of `bodies` that are exact, each with its position in `bodies`: a mesh stops nothing and is
/// no kernel's, so no kernel is asked about it.
fn exact<'a>(bodies: &[&'a Body]) -> (Vec<&'a Body>, Vec<usize>) {
    bodies.iter().enumerate().filter(|(_, body)| !body.is_mesh()).map(|(at, body)| (*body, at)).unzip()
}

/// [`solidcraft_kernel_solidcore::stop_at_bodies`], marking the Split operation's family used. Asked
/// first of the kernel holding the walls and the bodies.
#[allow(clippy::too_many_arguments)]
pub fn stop_at_bodies(walls: &Body, bodies: &[&Body], starts: &[Vec3], along: Vec3) -> Result<(Body, bool)> {
    let op = OpKind::Split;
    let _ = which(op);
    let operands = [&[walls][..], &exact(bodies).0].concat();
    let ask = |k: &dyn HeldKernel, held: &[&dyn HeldBody]| {
        let (walls, bodies) = held.split_first()?;
        k.stop_at_bodies(*walls, bodies, starts, along)
    };
    let adopt = |kept: Option<std::sync::Arc<dyn HeldBody>>| match kept {
        Some(kept) => Ok((adopt::made_from(kept, walls)?.with_color(walls.color()), true)),
        None => Ok((walls.clone(), false)),
    };
    if let Some(made) = crate::surface_ops::held_as(&operands, op.name(), || Ok(()), ask, adopt) {
        return made;
    }
    crate::held_kernel::reran(op.name(), || solidcraft_kernel_solidcore::stop_at_bodies(walls, bodies, starts, along))
}

/// [`solidcraft_kernel_solidcore::trim_sheet_keep`], marking the Split operation's family used.
/// For bodies another kernel holds, that kernel makes each step ([`by_its_kernel`]).
#[allow(clippy::too_many_arguments)]
pub fn trim_sheet_keep(body: &Body, sheet: &Body, keep: TrimKeep) -> Result<Body> {
    let _ = which(OpKind::Split);
    if by_its_kernel(&[body, sheet], OpKind::Split)? {
        let ops = SheetTrimOps { as_surface: &crate::as_surface, split: &split_sheet_where_it_cuts, stitch: &|regions| crate::stitch(regions, 0.0) };
        return solidcraft_kernel_solidcore::trim_sheet_keep_with(body, sheet, keep, &ops);
    }
    solidcraft_kernel_solidcore::trim_sheet_keep(body, sheet, keep)
}

/// `prism` run To Next by the kernel holding it and the bodies, or by solidcore (`run`) where none is
/// asked or it doesn't take it.
fn prism_to_next(
    prism: &Body,
    bodies: &[&Body],
    along: Vec3,
    keep_inside: bool,
    run: impl FnOnce(&Body, &[&Body], Vec3) -> Result<ToNextEnd>,
) -> Result<ToNextEnd> {
    let op = OpKind::Split;
    let _ = which(op);
    let (solids, given) = exact(bodies);
    let ask = |k: &dyn HeldKernel, held: &[&dyn HeldBody]| {
        let (prism, bodies) = held.split_first()?;
        let found = k.prism_to_next(*prism, None, bodies, along, keep_inside)?;
        Some(found.map(|found| (found, k.backend().0)))
    };
    let adopt = |(found, kernel)| adopt::to_next(found, kernel, prism, bodies, &given);
    if let Some(made) = crate::surface_ops::held_as(&[&[prism][..], &solids].concat(), op.name(), || Ok(()), ask, adopt) {
        return made;
    }
    crate::held_kernel::reran(op.name(), || run(prism, bodies, along))
}

/// [`solidcraft_kernel_solidcore::extrude_to_next`], marking the Split operation's family used. Asked
/// first of the kernel holding the prism and the bodies.
pub fn extrude_to_next(prism: &Body, bodies: &[&Body], along: Vec3) -> Result<ToNextEnd> {
    prism_to_next(prism, bodies, along, false, solidcraft_kernel_solidcore::extrude_to_next)
}

/// [`solidcraft_kernel_solidcore::cut_to_next`], marking the Split operation's family used. Asked
/// first of the kernel holding the prism and the bodies.
pub fn cut_to_next(prism: &Body, bodies: &[&Body], along: Vec3) -> Result<ToNextEnd> {
    prism_to_next(prism, bodies, along, true, solidcraft_kernel_solidcore::cut_to_next)
}

/// [`solidcraft_kernel_solidcore::wall_to_next`], marking the Split operation's family used, and the
/// Draft operation's where the wall's sides lean. The kernel holding the bodies makes the wall and
/// runs it, else solidcore does both.
pub fn wall_to_next(
    wall: &cad_geom::plane_geom::DirectedWall,
    travel: f64,
    thickness: f64,
    draft: Option<(Vec3, f64)>,
    bodies: &[&Body],
) -> Result<(Body, Vec<cad_geom::plane_geom::WallFace>, ToNextEnd)> {
    let op = OpKind::Split;
    let _ = which(op);
    if draft.is_some() {
        let _ = which(OpKind::Draft);
    }
    let (solids, given) = exact(bodies);
    let ask = |k: &dyn HeldKernel, held: &[&dyn HeldBody]| {
        let made = match k.straight_wall(wall, travel, thickness, draft)? {
            Ok(made) => made,
            Err(refused) => return Some(Err(refused)),
        };
        let found = k.prism_to_next(&*made.wall, Some(&made.ends()), held, wall.along(), false)?;
        Some(found.map(|found| (made, found, k.backend().0)))
    };
    let adopt = |(made, found, kernel): (solidcraft_kernel_api::HeldWall, _, _)| {
        let (body, faces) = adopt::wall(&made, kernel)?;
        let end = adopt::to_next(found, kernel, &body, bodies, &given)?;
        Ok((body, faces, end))
    };
    if let Some(made) = crate::surface_ops::held_as(&solids, op.name(), || Ok(()), ask, adopt) {
        return made;
    }
    crate::held_kernel::reran(op.name(), || solidcraft_kernel_solidcore::wall_to_next(wall, travel, thickness, draft, bodies))
}

/// [`solidcraft_kernel_solidcore::face_split_extended`], marking the Split operation's family used.
/// For bodies another kernel holds, that kernel makes each step ([`by_its_kernel`]).
#[allow(clippy::too_many_arguments)]
pub fn face_split_extended(tool: &Body, target: &Body, face: usize, plane: &Plane, start: f64, far: f64) -> Result<Option<Vec<Body>>> {
    let _ = which(OpKind::Split);
    if by_its_kernel(&[tool, target], OpKind::Split)? {
        return solidcraft_kernel_solidcore::face_split_extended_with(tool, target, face, plane, start, far, crate::split_body);
    }
    solidcraft_kernel_solidcore::face_split_extended(tool, target, face, plane, start, far)
}

/// [`solidcraft_kernel_solidcore::face_split_if_on_face`], marking the Split operation's family used.
/// Asked first of the kernel holding the prism and the target.
#[allow(clippy::too_many_arguments)]
pub fn face_split_if_on_face(tool: &Body, target: &Body, face: usize, near: Vec3, plane: &Plane, start: f64, far: f64) -> Result<Option<Vec<Body>>> {
    let op = OpKind::Split;
    let _ = which(op);
    let run = || solidcraft_kernel_solidcore::face_split_if_on_face(tool, target, face, near, plane, start, far);
    // A mesh has no face to stop at: refused in solidcore's words, whoever holds the prism.
    if target.is_mesh() {
        return run();
    }
    let ask = |k: &dyn HeldKernel, held: &[&dyn HeldBody]| {
        let [tool, sheet] = held else { return None };
        let face = adopt::face_ids(target, k.backend().0, &[face])?.first().copied()?;
        k.face_split_if_on_face(*tool, *sheet, face, near, plane, start, far)
    };
    let adopt = |parts: Option<Vec<_>>| parts.map(|parts| adopt::pieces(parts, tool)).transpose();
    if let Some(made) = crate::surface_ops::held_as(&[tool, target], op.name(), || Ok(()), ask, adopt) {
        return made;
    }
    crate::held_kernel::reran(op.name(), run)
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
/// For bodies another kernel holds, that kernel makes each step ([`by_its_kernel`]).
#[allow(clippy::too_many_arguments)]
pub fn stitch_split(bodies: &[&Body], tolerance: f64) -> Result<Body> {
    let _ = which(OpKind::Split);
    if by_its_kernel(bodies, OpKind::Split)? {
        return solidcraft_kernel_solidcore::stitch_split_with(bodies, tolerance, crate::stitch);
    }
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

/// The bodies whose edges the curves of a boundary surface are, those in a mirror plane too.
fn curve_bodies<'a>(u: &[BoundaryCurve<'a>], v: &[BoundaryCurve<'a>]) -> Vec<&'a Body> {
    u.iter()
        .chain(v)
        .filter_map(|curve| match curve.source.curve() {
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
/// For bodies another kernel holds, that kernel makes each step ([`by_its_kernel`]).
#[allow(clippy::too_many_arguments)]
pub fn intersect_prism(body: &Body, plane: &Plane, region: &Region2, start: f64, end: f64) -> Result<Option<Body>> {
    let _ = which(OpKind::Boolean);
    if by_its_kernel(&[body], OpKind::Boolean)? {
        let prism = || crate::extrude_whole_sides(plane, std::slice::from_ref(region), start, end, &|_, _| false);
        return solidcraft_kernel_solidcore::intersect_prism_with(body, prism, |body, tool| crate::boolean(body, tool, BoolOp::Intersect));
    }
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
/// body, a weld's face copy, Midsurface's sheets) is rebuilt by an `offset-` pending file. For a
/// body another kernel holds, that kernel is asked for it, as [`crate::surfaces::offset_faces`] asks.
pub fn offset_surface(body: &Body, faces: &[usize], distance: f64, tolerance: f64) -> Result<Body> {
    let _ = which(OpKind::OffsetFaces);
    if by_its_kernel(&[body], OpKind::OffsetFaces)? {
        let picked = solidcraft_kernel_solidcore::offset_surface_picks(body, faces, distance, tolerance)?;
        let ask = |k: &dyn solidcraft_kernel_api::HeldKernel, h: &dyn solidcraft_kernel_api::HeldBody| {
            k.offset_surface(h, &solidcraft_kernel_solidcore::adopt::face_ids(body, k.backend().0, &picked)?, distance, tolerance)
        };
        let adopt = |made| solidcraft_kernel_solidcore::adopt::made_from(made, body);
        if let Some(made) = crate::modelling::held_as(body, OpKind::OffsetFaces, ask, adopt) {
            return made;
        }
        return crate::held_kernel::reran(OpKind::OffsetFaces.name(), || {
            solidcraft_kernel_solidcore::offset_surface(body, faces, distance, tolerance)
        });
    }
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
/// used: it removes the face and stitches the skin in, as [`stitch_split`] does. For bodies another
/// kernel holds, that kernel makes both steps ([`by_its_kernel`]); a skin that lies on walls of
/// `base` is left to the caller's boolean then (`None`).
#[allow(clippy::too_many_arguments)]
pub fn replace_matched_face(base: &Body, face: usize, skin: &Body, cut: bool, tolerance: f64) -> Result<Option<Body>> {
    let _ = which(OpKind::Split);
    if by_its_kernel(&[base, skin], OpKind::Split)? {
        let remove = |base: &Body| crate::remove_faces(base, &[face]);
        return solidcraft_kernel_solidcore::replace_matched_face_with(base, face, skin, cut, tolerance, remove, stitch_split);
    }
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
/// alone, for a match saved before the others were kept. `seam` is an order, or a mirror plane the
/// seam lies in, which the face leaves square (#40202).
#[allow(clippy::too_many_arguments)]
pub fn match_surface(
    body: &Body,
    faces: &[Vec3],
    target: &Body,
    target_pick: &[Vec3],
    seam: MatchSeam,
    turned_side: bool,
    keep_others: bool,
) -> Result<(Body, Option<String>)> {
    let _ = which(OpKind::OffsetFaces);
    crate::held_kernel::only_solidcore(&[body, target], OpKind::OffsetFaces.name())?;
    crate::result_versions::mark_family(crate::result_versions::Family::Split);
    solidcraft_kernel_solidcore::match_surface_with_warning(body, faces, target, target_pick, seam, turned_side, keep_others)
}

/// [`solidcraft_kernel_solidcore::thicken_opposite_sides`], marking the Thicken operation's family used.
/// For bodies another kernel holds, that kernel makes each step ([`by_its_kernel`]).
#[allow(clippy::too_many_arguments)]
pub fn thicken_opposite_sides(body: &Body, thickness: f64) -> Result<(Body, History)> {
    let _ = which(OpKind::Thicken);
    if by_its_kernel(&[body], OpKind::Thicken)? {
        let thicken = |b: &Body, t: f64| crate::thicken(b, t, false);
        return solidcraft_kernel_solidcore::thicken_opposite_sides_with(body, thickness, thicken, |a, b| crate::boolean(a, b, BoolOp::Union));
    }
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
    crate::held_kernel::only_solidcore(&[body], OpKind::Thicken.name())?;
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

/// [`solidcraft_kernel_solidcore::fillet_max_why`], refused as [`chamfer_max_why`].
pub fn fillet_max_why(body: &Body, edges: &[Vec3], radius: f64, turn: FilletTurn, hint: Option<f64>) -> Result<FitSearch> {
    crate::held_kernel::only_solidcore(&[body], "largest fillet")?;
    solidcraft_kernel_solidcore::fillet_max_why(body, edges, radius, turn, hint)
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
    use cad_geom::plane_geom::PlaneGeom;
    use cad_geom::vec_geom::Vec3Geom;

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

    /// In work on another kernel that kernel makes both tapered operations and holds what it made:
    /// it is asked before solidcore is refused there. The areas and volumes are those worked out at
    /// [`a_registered_kernel_makes_the_tapered_sheets`] and
    /// [`a_registered_kernel_makes_the_tapered_thicken`]. A sheet solidcore holds stays with it, and
    /// a kernel that takes neither operation is not replaced by solidcore.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn tapered_operations_run_on_the_kernel_the_work_is_on() {
        use crate::held_kernel::WorkKernel;
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let both = holed_square_and_disc();
        let square = flat_sheet([0.0, 0.0], [20.0, 20.0], None);
        let held = hold(square.clone());
        let end = solidcraft_kernel_api::record::Vec3::new(20.0, 0.0, 0.0);
        let sheet = || extrude_sheet_tapered(&Plane::XY, &both, &[DraftCorner::PreserveCurvature; 2], 1.0, 5.0, 0.75_f64.atan());
        let thick = |b: &Body| thicken_tapered(b, Vec3::ZERO, 1.0, end, 3.0, false);

        let made = WorkKernel::only(std::sync::Arc::new(LoopbackKernel)).run(|| [sheet(), thick(&held), thick(&square)]);
        let refused: Vec<String> = made.iter().filter_map(|m| m.as_ref().err()).map(ToString::to_string).collect();
        assert!(refused.is_empty(), "{refused:#?}");
        // (what, whether the kernel of the work holds it, area or volume, faces)
        let by_hand = [
            ("a tapered sheet", true, 460.0 + 90.0 * std::f64::consts::PI, 6),
            ("a tapered Thicken of its sheet", true, 800.0, 6),
            ("a tapered Thicken of solidcore's sheet", false, 800.0, 6),
        ];
        for (body, (what, by_loopback, want, faces)) in made.into_iter().flatten().zip(by_hand) {
            assert_eq!(body.held_body().is_some_and(|b| b.backend().0 == NAME), by_loopback, "{what}: who holds it");
            let mass = crate::measure::measure_mass(&body).expect("measured");
            let got = if body.is_surface() { mass.area } else { mass.volume };
            assert!((got - want).abs() < 1e-9 * want, "{what}: {got}, by hand {want}");
            assert_eq!(body.face_count(), faces, "{what}");
        }

        for made in WorkKernel::only(std::sync::Arc::new(OneThickness::default())).run(|| [sheet(), thick(&held)]) {
            assert!(matches!(made, Err(crate::KernelError::Refused { .. })), "a kernel that takes neither: {made:?}");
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

    /// The flat sheet from `a` to `b` at height `z`.
    fn flat(a: [f64; 2], b: [f64; 2], z: f64) -> Body {
        let at = |x: f64, y: f64| solidcraft_kernel_api::record::Vec2::new(x, y);
        let outer = Loop2::polygon(&[at(a[0], a[1]), at(b[0], a[1]), at(b[0], b[1]), at(a[0], b[1])]);
        patch_region(&Plane::XY.offset(z), &Region2 { outer, holes: vec![] }).expect("a flat sheet")
    }

    /// The flat face of `b` facing along `n`.
    fn facing(b: &Body, n: Vec3) -> usize {
        (0..b.face_count()).find(|f| b.planar_face(*f).is_some_and(|p| p.normal().dot(n) > 0.99)).expect("a face that way")
    }

    /// The operations made of routed ones, on bodies `of` gives, each with its name, the volume (a
    /// solid) or area (a sheet) it has by hand, its faces and what was made.
    fn made_of_routed(of: impl Fn(Body) -> Body) -> Vec<(&'static str, f64, usize, Body)> {
        use std::f64::consts::PI;
        let v = |x: f64, y: f64, z: f64| solidcraft_kernel_api::record::Vec3::new(x, y, z);
        // Made by solidcore, also inside another kernel's work, then handed over by `of`.
        let given = |make: &dyn Fn() -> Body| of(crate::held_kernel::WorkKernel::solidcore().run(make));
        let boxed = |a: Vec3, b: Vec3| given(&|| crate::box_solid(a, b).expect("a box"));
        let without = |b: &Body, n: Vec3| crate::remove_faces(b, &[facing(b, n)]).expect("a face taken off");
        let (up, down) = (v(0.0, 0.0, 1.0), v(0.0, 0.0, -1.0));
        let block = boxed(v(0.0, 0.0, 0.0), v(10.0, 20.0, 30.0));
        let mut out = Vec::new();

        // A round section of radius 2, 10 long, inside the block.
        let disc = Region2 { outer: Loop2::circle(solidcraft_kernel_api::record::Vec2::new(5.0, 9.0), 2.0), holes: vec![] };
        out.push(("intersect_prism", 40.0 * PI, 3, intersect_prism(&block, &Plane::XY, &disc, 5.0, 15.0).expect("met").expect("something")));
        // 1 to each side of a 10 x 20 sheet.
        let sheet = given(&|| flat([0.0, 0.0], [10.0, 20.0], 0.0));
        let wall = thicken_opposite_sides(&sheet, 2.0).expect("thickened").0;
        out.push(("thicken_opposite_sides", 400.0, wall.face_count(), wall));
        // Two sheets of 100 and 50 with one edge between them.
        let (left, right) = (given(&|| flat([0.0, 0.0], [10.0, 10.0], 0.0)), given(&|| flat([10.0, 0.0], [15.0, 10.0], 0.0)));
        out.push(("boundary_join", 150.0, 2, boundary_join(&left, &right).expect("joined")));
        // A strip of 25 on half of the first sheet's side, from its corner: as many edges as the two
        // had apart (#44508).
        let strip = given(&|| flat([10.0, 0.0], [15.0, 5.0], 0.0));
        out.push(("boundary_join, part of an edge", 125.0, 2, boundary_join(&left, &strip).expect("joined")));
        // A 2 mm cube without its top, closed by four quarters: the rim's edges split at their corners.
        let open = without(&boxed(v(0.0, 0.0, 0.0), v(2.0, 2.0, 2.0)), up);
        let lid = given(&|| {
            let quarters = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]].map(|[x, y]| flat([x, y], [x + 1.0, y + 1.0], 2.0));
            crate::stitch(&quarters.each_ref(), 1e-6).expect("the lid")
        });
        out.push(("stitch_split", 8.0, 9, stitch_split(&[&open, &lid], 1e-6).expect("closed")));
        // A cube's top face replaced by the five other faces of a box of half its height on it.
        let cube = boxed(v(0.0, 0.0, -2.0), v(2.0, 2.0, 0.0));
        let hood = without(&boxed(v(0.0, 0.0, 0.0), v(2.0, 2.0, 1.0)), down);
        out.push((
            "replace_matched_face",
            12.0,
            10,
            replace_matched_face(&cube, facing(&cube, up), &hood, false, 1e-6).expect("asked").expect("fits"),
        ));
        // A 10 mm square cut by a sheet of two faces along y = 3 to x = 5 and up to y = 5 at x = 10.
        let square = given(&|| flat([0.0, 0.0], [10.0, 10.0], 0.0));
        let at = |x: f64, y: f64| solidcraft_kernel_api::record::Vec2::new(x, y);
        let bent = vec![Seg2::Line { a: at(-5.0, 3.0), b: at(5.0, 3.0) }, Seg2::Line { a: at(5.0, 3.0), b: at(15.0, 7.0) }];
        let knife = given(&|| crate::extrude_sheet(&Plane::XY, std::slice::from_ref(&bent), -5.0, 5.0).expect("the cutter"));
        let (low, high) = (v(2.0, 1.0, 0.0), v(2.0, 9.0, 0.0));
        let trimmed = |by: &Body, keep: TrimKeep<'_>| trim_sheet_keep(&square, by, keep).expect("trimmed");
        out.push(("trim_sheet_keep, below", 35.0, 1, trimmed(&knife, TrimKeep::Side(low))));
        out.push(("trim_sheet_keep, above", 65.0, 1, trimmed(&knife, TrimKeep::Regions(&[high]))));
        out.push(("trim_sheet_keep, both", 100.0, 2, trimmed(&knife, TrimKeep::Regions(&[low, high]))));
        // The square in three by two walls, x = 3 and x = 6: the outer two kept, 30 and 40, apart.
        let wall_at = |x: f64| vec![Seg2::Line { a: at(x, -5.0), b: at(x, 15.0) }];
        let walls = given(&|| crate::extrude_sheet(&Plane::XY, &[wall_at(3.0), wall_at(6.0)], -5.0, 5.0).expect("two walls"));
        let outer = TrimKeep::Regions(&[v(1.0, 5.0, 0.0), v(8.0, 5.0, 0.0)]);
        out.push(("trim_sheet_keep, two apart", 70.0, 2, trimmed(&walls, outer)));
        // The same square cut by a block over x < 4.
        let tool = boxed(v(-1.0, -1.0, -1.0), v(4.0, 11.0, 1.0));
        out.push(("trim_sheet_keep, in the block", 40.0, 1, trimmed(&tool, TrimKeep::Side(v(1.0, 1.0, 0.5)))));
        out.push(("trim_sheet_keep, outside the block", 60.0, 1, trimmed(&tool, TrimKeep::Side(v(8.0, 1.0, 5.0)))));
        // The six faces of a 2 mm cube, a surface closed on itself, cut at half height, both halves
        // kept: still a surface, its four sides in two.
        let shell = crate::as_surface(&boxed(v(0.0, 0.0, 0.0), v(2.0, 2.0, 2.0))).expect("its faces");
        let across = given(&|| flat([-1.0, -1.0], [3.0, 3.0], 1.0));
        let halves = TrimKeep::Regions(&[Vec3::ZERO, v(2.0, 2.0, 2.0)]);
        out.push(("trim_sheet_keep, a closed surface", 24.0, 10, trim_sheet_keep(&shell, &across, halves).expect("trimmed")));
        // A 4 x 4 prism half over the edge of a 10 mm cube ends at the cube's top, carried on.
        let target = boxed(v(0.0, 0.0, 0.0), v(10.0, 10.0, 10.0));
        let prism = boxed(v(8.0, 2.0, 0.0), v(12.0, 6.0, 20.0));
        let mut parts = face_split_extended(&prism, &target, facing(&target, up), &Plane::XY, 0.0, 20.0).expect("cut").expect("ends there");
        assert_eq!(parts.len(), 1);
        out.push(("face_split_extended", 160.0, 6, parts.pop().expect("one part")));
        out.push(("offset_surface", 200.0, 1, offset_surface(&block, &[facing(&block, up)], 5.0, 0.01).expect("offset")));
        out
    }

    /// `made` against the volume or area and the faces it has by hand.
    fn measures(made: &[(&'static str, f64, usize, Body)]) {
        for (what, want, faces, body) in made {
            let mass = crate::measure::measure_mass(body).unwrap_or_else(|e| panic!("{what}: {e}"));
            let got = if body.is_surface() { mass.area } else { mass.volume };
            assert!((got - want).abs() < 1e-9 * want, "{what}: {got}, by hand {want}");
            let shells = if *what == "trim_sheet_keep, two apart" { 2 } else { 1 };
            assert_eq!((body.face_count(), body.shell_count()), (*faces, shells), "{what}");
        }
    }

    /// On solidcore's bodies the operations made of routed ones give the shapes worked out by hand.
    #[test]
    fn operations_made_of_routed_ones_give_solidcores_shapes() {
        let made = made_of_routed(|b| b);
        measures(&made);
        assert!(made.iter().all(|(.., b)| b.held_body().is_none()), "solidcore's own");
    }

    /// In work on another kernel the same operations run on that kernel, step by step: it holds
    /// every result, of the same measure, and no operation falls back or is refused. Their faces
    /// and edges come from the same ones as solidcore's.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn operations_made_of_routed_ones_run_on_the_kernel_that_holds_the_bodies() {
        use crate::held_kernel::WorkKernel;
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME, hold};
        let want = made_of_routed(|b| b);
        let work = WorkKernel::only(std::sync::Arc::new(LoopbackKernel));
        let got = work.run(|| made_of_routed(hold));
        measures(&got);
        for ((what, .., got), (.., want)) in got.iter().zip(&want) {
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the kernel of the bodies holds it");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            let origins = |b: &Body| b.history().map(|h| h.faces.iter().map(|f| f.origins.clone()).collect::<std::collections::BTreeSet<_>>());
            assert_eq!(origins(got), origins(want), "{what}: from the same faces");
        }
    }

    /// What the operations made of routed ones refuse or leave alone, `of` handing the bodies over:
    /// the words of each.
    #[cfg(feature = "backend-loopback")]
    fn refused_of_routed(of: impl Fn(Body) -> Body) -> Vec<String> {
        let v = |x: f64, y: f64, z: f64| solidcraft_kernel_api::record::Vec3::new(x, y, z);
        let given = |make: &dyn Fn() -> Body| of(crate::held_kernel::WorkKernel::solidcore().run(make));
        let boxed = |a: Vec3, b: Vec3| given(&|| crate::box_solid(a, b).expect("a box"));
        let square = given(&|| flat([0.0, 0.0], [10.0, 10.0], 0.0));
        let above = given(&|| flat([0.0, 0.0], [10.0, 10.0], 1.0));
        let tool = boxed(v(-1.0, -1.0, -1.0), v(4.0, 11.0, 1.0));
        let around = boxed(v(-1.0, -1.0, -1.0), v(11.0, 11.0, 1.0));
        let inside = TrimKeep::Side(v(1.0, 1.0, 0.0));
        let trims = [
            trim_sheet_keep(&square, &above, inside),
            trim_sheet_keep(&square, &around, inside),
            trim_sheet_keep(&square, &tool, TrimKeep::Side(v(4.0, 5.0, 0.0))),
            trim_sheet_keep(&square, &tool, TrimKeep::Regions(&[v(4.0, 5.0, 0.0)])),
            trim_sheet_keep(&square, &tool, TrimKeep::Regions(&[])),
            trim_sheet_keep(&tool, &square, inside),
            boundary_join(&square, &above),
            stitch_split(&[&square], f64::NAN),
            offset_surface(&square, &[7], 1.0, 0.01),
            offset_surface(&square, &[], 1.0, 0.01),
            // A block's top and bottom moved onto the plane half way between them.
            offset_surface(&tool, &[facing(&tool, v(0.0, 0.0, 1.0)), facing(&tool, v(0.0, 0.0, -1.0))], -1.0, 0.01),
        ];
        trims.into_iter().map(|r| r.err().map_or_else(|| "made".to_owned(), |e| e.to_string())).collect()
    }

    /// The operations made of routed ones refuse the same on another kernel's bodies as on
    /// solidcore's, in the same words, also where the kernel itself fails: a design's own kernel is
    /// not named before each of them. The log names it, and so do a problem report and a crash report.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn operations_made_of_routed_ones_refuse_the_same_on_another_kernel() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, hold};
        let want = refused_of_routed(|b| b);
        assert!(want.iter().all(|w| w != "made"), "{want:?}");
        let work = crate::held_kernel::WorkKernel::only(std::sync::Arc::new(LoopbackKernel));
        let got = work.run(|| refused_of_routed(hold));
        assert_eq!(got, want);
    }

    /// Outside work on one kernel a mesh body can stand beside a body another kernel holds: the
    /// operations that sew exact faces refuse it, as they do beside solidcore's.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_mesh_beside_a_held_body_is_refused() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, hold};
        let v = |x: f64, y: f64, z: f64| solidcraft_kernel_api::record::Vec3::new(x, y, z);
        let corners = [v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(0.0, 0.0, 1.0)];
        let mesh = mesh_body(&corners, &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]]).expect("a mesh");
        let sheet = hold(flat([0.0, 0.0], [10.0, 10.0], 0.0));
        crate::held_kernel::with(std::sync::Arc::new(LoopbackKernel), || {
            let keep = TrimKeep::Side(v(5.0, 5.0, 0.0));
            for refused in [
                boundary_join(&mesh, &sheet),
                boundary_join(&sheet, &mesh),
                stitch_split(&[&sheet, &mesh], 1e-6),
                trim_sheet_keep(&sheet, &mesh, keep),
                trim_sheet_keep(&mesh, &sheet, keep),
            ] {
                let words = refused.err().map(|e| e.to_string()).unwrap_or_default();
                assert!(words.contains("mesh bodies can only be moved"), "{words:?}");
            }
        });
    }

    /// The segments of a `side` mm square from `at`, in order round it.
    fn square_at(at: f64, side: f64) -> Loop2 {
        let p = |x: f64, y: f64| solidcraft_kernel_api::Vec2::new(at + x * side, at + y * side);
        Loop2::polygon(&[p(0.0, 0.0), p(1.0, 0.0), p(1.0, 1.0), p(0.0, 1.0)])
    }

    /// A loft of each kind through sections 10 mm wide and 10 mm apart up z, with the volume, or
    /// the area of a surface, and the faces it has by hand.
    fn lofts() -> Vec<(&'static str, f64, usize, Body)> {
        use solidcraft_kernel_api::op_values::SpaceLoftPoint;
        let v = |x: f64, y: f64, z: f64| solidcraft_kernel_api::record::Vec3::new(x, y, z);
        let up = |z: f64| Plane { origin: v(0.0, 0.0, z), ..Plane::XY };
        let line = |x0: f64, x1: f64| vec![Seg2::Line { a: solidcraft_kernel_api::Vec2::new(x0, 0.0), b: solidcraft_kernel_api::Vec2::new(x1, 0.0) }];
        let plain = LoftShape::default();
        let square = square_at(0.0, 10.0);
        let squares = [(up(0.0), square.clone()), (up(10.0), square.clone())];
        let chains = [(up(0.0), square.segs.clone()), (up(10.0), square.segs.clone())];
        let holed = Region2 { outer: square.clone(), holes: vec![square_at(3.0, 4.0)] };
        let lines = [(up(0.0), line(0.0, 10.0)), (up(10.0), line(0.0, 10.0))];
        let apart = [vec![false], vec![false]];
        // Two sides of the square: a single line has no plane for an end to be square to.
        let corner: Vec<Seg2> = square.segs.iter().take(2).cloned().collect();
        let corners = [(up(0.0), corner.clone()), (up(10.0), corner)];
        let middle = [PathSeg::Line { a: v(5.0, 5.0, 0.0), b: v(5.0, 5.0, 10.0) }];
        let rail = [vec![v(0.0, 0.0, 0.0), v(0.0, 0.0, 10.0)]];
        let space = |z: f64| SpaceLoftSection::Planar { plane: up(z), segs: line(0.0, 10.0) };
        let in_space = [space(0.0), space(10.0)];
        // The same two sides in space, and a connector up the edge between them.
        let bent = [0.0, 10.0].map(|z| SpaceLoftSection::Planar { plane: up(z), segs: square.segs.iter().take(2).cloned().collect() });
        let connector = [[0.0, 10.0].map(|z| SpaceLoftPoint { at: v(10.0, 0.0, z), piece: 0, fraction: 1.0 }).to_vec()];
        // Five stations along a line 10 mm long from `x`, the surface leaving straight up or down.
        let stations = |x: f64, z: f64, leave: f64| -> Vec<Frame> {
            let still = v(0.0, 0.0, 0.0);
            (0..5).map(|i| Frame { p: v(x + 2.5 * f64::from(i), 0.0, z), leave: v(0.0, 0.0, leave), bend: still, bend_change: still }).collect()
        };
        let strip = |x: f64| vec![stations(x, 0.0, 1.0), stations(x, 10.0, -1.0)];
        let (g0, g1) = ([Continuity::G0; 2], [Continuity::G1; 2]);
        let scale = RailFit::Scale;
        let three = [space(0.0), space(10.0), space(20.0)];
        let long =
            loft_sheet_space_with_rails_joined(&three, &[vec![false], vec![false], vec![false]], &[], scale, false, true).expect("a long loft");
        vec![
            ("loft_along_centerline", 1000.0, 6, loft_along_centerline(&squares, &middle, false).expect("a loft along a line")),
            ("loft_sheet_along_centerline", 400.0, 4, loft_sheet_along_centerline(&squares, &middle, false).expect("its walls")),
            ("loft_with_rails_shaped", 1000.0, 6, loft_with_rails_shaped(&squares, &[false; 8], &rail, scale, &plain).expect("a railed loft")),
            (
                "loft_regions_shaped",
                840.0,
                10,
                loft_regions_shaped(&[(up(0.0), holed.clone()), (up(10.0), holed)], &[false; 16], &plain).expect("a holed loft"),
            ),
            ("loft_sheet_shaped", 100.0, 1, loft_sheet_shaped(&lines, &apart, &[], scale, true, &plain).expect("a sheet")),
            (
                "loft_sheet_square_ends",
                200.0,
                2,
                loft_sheet_square_ends(&corners, &[vec![false; 2], vec![false; 2]], true, g1, [0.0; 2], false, false, true).expect("square ends"),
            ),
            ("loft_sheet_planar_g1", 400.0, 4, loft_sheet_planar_g1(&chains, 0, 0.0, true).expect("a tangent end")),
            (
                "loft_sheet_space_with_rails_joined",
                100.0,
                1,
                loft_sheet_space_with_rails_joined(&in_space, &apart, &rail, scale, false, true).expect("in space"),
            ),
            (
                "loft_sheet_space_with_rails_legacy_sides",
                100.0,
                1,
                loft_sheet_space_with_rails_legacy_sides(&in_space, &apart, &[], scale, false, true).expect("legacy sides"),
            ),
            (
                "loft_sheet_space_connected",
                200.0,
                2,
                loft_sheet_space_connected(&bent, &[vec![false; 2], vec![false; 2]], &connector, true, false, true).expect("connected"),
            ),
            ("loft_blend", 100.0, 1, loft_blend(&strip(0.0), g1, [0.0; 2], 5).expect("a blend")),
            ("loft_blend_strips", 200.0, 2, loft_blend_strips(&[strip(0.0), strip(10.0)], g0, [0.0; 2], 5).expect("two strips")),
            ("loft_sheet_relimited", 100.0, 1, loft_sheet_relimited(&long, &three, [0, 1]).expect("cut back")),
        ]
    }

    /// On solidcore the lofts give the shapes worked out by hand.
    #[test]
    fn lofts_give_solidcores_shapes() {
        let made = lofts();
        measures(&made);
        assert!(made.iter().all(|(.., b)| b.held_body().is_none()), "solidcore's own");
    }

    /// In work on another kernel that kernel makes every loft and holds it, with solidcore's
    /// faces and history: nothing falls back, which such work refuses.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn lofts_run_on_the_kernel_the_work_is_on() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let want = lofts();
        let got = crate::held_kernel::WorkKernel::only(std::sync::Arc::new(LoopbackKernel)).run(lofts);
        measures(&got);
        for ((what, .., got), (.., want)) in got.iter().zip(&want) {
            assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the kernel of the work holds it");
            assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
            if what.starts_with("loft_blend") {
                // Made from stations, which name nothing (solidcore's strips keep their sewing's).
                assert!(got.history().is_none(), "{what}: names no faces");
                continue;
            }
            assert!(want.history().is_some(), "{what}: solidcore names its faces");
            assert_eq!(got.history(), want.history(), "{what}");
        }
    }

    /// What a To Next found, its body left out: the outcome, the bodies and the face it names.
    fn outcome(end: &ToNextEnd) -> String {
        match end {
            ToNextEnd::Stopped { hit, inside, .. } => format!("stopped at {hit:?}, inside {inside}"),
            other => format!("{other:?}"),
        }
    }

    /// Each operation that runs To Next, on bodies the kernel of the run makes, with a mesh in the
    /// list before the body that counts: what it is, its outcome, and the bodies it made with their
    /// volume or area.
    fn to_next_runs() -> Vec<(&'static str, String, Vec<(f64, Body)>)> {
        use cad_geom::plane_geom::{DirectedWall, WallFace};
        let v = |x: f64, y: f64, z: f64| solidcraft_kernel_api::record::Vec3::new(x, y, z);
        let boxed = |a: [f64; 3], b: [f64; 3]| crate::box_solid(v(a[0], a[1], a[2]), v(b[0], b[1], b[2])).expect("a box");
        let corners = [v(4.0, 4.0, 5.0), v(6.0, 4.0, 5.0), v(4.0, 6.0, 5.0), v(4.0, 4.0, 7.0)];
        let mesh = mesh_body(&corners, &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]]).expect("a mesh");
        let up = v(0.0, 0.0, 1.0);
        let column = boxed([0.0, 0.0, 0.0], [10.0, 10.0, 50.0]);
        let aside = boxed([40.0, 40.0, 0.0], [50.0, 50.0, 10.0]);
        let slab = boxed([-1.0, -1.0, 20.0], [11.0, 11.0, 22.0]);
        let half = boxed([-1.0, -1.0, 20.0], [5.0, 11.0, 22.0]);
        let high = boxed([-1.0, -1.0, 30.0], [11.0, 11.0, 32.0]);
        let over_start = boxed([-1.0, -1.0, -5.0], [5.0, 11.0, 20.0]);
        let mut runs = Vec::new();
        let mut solid = |what, end: Result<ToNextEnd>, volume: f64| {
            let end = end.unwrap_or_else(|e| panic!("{what}: {e}"));
            let said = outcome(&end);
            runs.push((what, said, if let ToNextEnd::Stopped { body, .. } = end { vec![(volume, *body)] } else { Vec::new() }));
        };
        solid("an extrude to the slab", extrude_to_next(&column, &[&aside, &mesh, &slab], up), 2000.0);
        solid("an extrude past the side of a body", extrude_to_next(&column, &[&mesh, &half, &high], up), 0.0);
        solid("an extrude part of which meets nothing", extrude_to_next(&column, &[&mesh, &half], up), 0.0);
        solid("an extrude that starts partly inside", extrude_to_next(&column, &[&mesh, &over_start], up), 0.0);
        solid("a cut that starts partly inside", cut_to_next(&column, &[&mesh, &over_start], up), 1000.0);
        solid("an extrude with only a mesh in its way", extrude_to_next(&column, &[&mesh], up), 0.0);

        // The wall of `a_drafted_wall_to_next_ends_at_the_first_body_however_far_it_would_run` in
        // the solidcore adapter: 2 thick, up to y = 10, holding 400 (1 + 6.25 tan) mm3.
        let wall = DirectedWall::new([v(0.0, 0.0, 0.0), v(20.0, 0.0, 0.0)], v(3.0, 4.0, 0.0), false).expect("a wall");
        let near = boxed([-20.0, 10.0, -5.0], [60.0, 12.0, 5.0]);
        for (what, degrees, closes) in [("a wall", 0.0_f64, false), ("a wall that widens", 2.0, false), ("a wall that closes", -2.0, true)] {
            let angle = degrees.to_radians();
            let lean = (degrees != 0.0).then(|| (wall.along() * -1.0, angle));
            let (body, faces, end) = wall_to_next(&wall, 60.0, 2.0, lean, &[&mesh, &near]).unwrap_or_else(|e| panic!("{what}: {e}"));
            assert_eq!((body.face_count(), faces.contains(&WallFace::Far)), (faces.len(), !closes), "{what}: {faces:?}");
            let said = format!("{faces:?}, {}", outcome(&end));
            let ToNextEnd::Stopped { body: kept, .. } = end else { panic!("{what}: {said}") };
            runs.push((what, said, vec![(400.0 * (1.0 + 6.25 * cad_geom::det::tan(angle)), *kept)]));
        }
        let (body, faces, end) = wall_to_next(&wall, 60.0, 2.0, None, &[&mesh]).expect("a wall with only a mesh in its way");
        // 20 wide, 60 along the travel, of which 0.8 is square to the line, and 2 thick.
        runs.push(("a wall with only a mesh in its way", format!("{faces:?}, {}", outcome(&end)), vec![(20.0 * 60.0 * 0.8 * 2.0, body)]));

        let line = vec![Seg2::Line { a: solidcraft_kernel_api::Vec2::new(0.0, 0.0), b: solidcraft_kernel_api::Vec2::new(10.0, 0.0) }];
        let sheet = crate::extrude_sheet(&Plane::XY, &[line], 0.0, 50.0).expect("a sheet");
        let across = boxed([-1.0, -1.0, 20.0], [11.0, 1.0, 22.0]);
        let (kept, met) = stop_at_bodies(&sheet, &[&mesh, &across], &[v(0.0, 0.0, 0.0)], up).expect("a sheet to the body");
        runs.push(("a sheet to the body", format!("{met}"), vec![(200.0, kept)]));
        let (whole, met) = stop_at_bodies(&sheet, &[&mesh, &aside], &[v(0.0, 0.0, 0.0)], up).expect("a sheet past the body");
        runs.push(("a sheet with nothing in its way", format!("{met}"), vec![(500.0, whole)]));

        let under = (0..slab.face_count()).find(|&f| slab.planar_face(f).is_some_and(|p| (p.origin.z - 20.0).abs() < 1e-9 && p.normal().z < 0.0));
        let under = under.expect("the slab's underside");
        let on = |body: &Body, what| match face_split_if_on_face(body, &slab, under, v(5.0, 5.0, 20.0), &Plane::XY, 0.0, 50.0) {
            Ok(parts) => (what, format!("{:?}", parts.as_ref().map(Vec::len)), parts.unwrap_or_default().into_iter().map(|p| (2000.0, p)).collect()),
            Err(e) => panic!("{what}: {e}"),
        };
        runs.push(on(&column, "a prism onto a face"));
        runs.push(on(&boxed([5.0, 0.0, 0.0], [15.0, 10.0, 50.0]), "a prism partly off the face"));
        runs
    }

    /// On solidcore what runs To Next gives the outcomes and the shapes worked out by hand.
    #[test]
    fn to_next_gives_solidcores_shapes() {
        let runs = to_next_runs();
        for (what, _, made) in &runs {
            for (want, body) in made {
                let mass = crate::measure::measure_mass(body).unwrap_or_else(|e| panic!("{what}: {e}"));
                let got = if body.is_surface() { mass.area } else { mass.volume };
                assert!((got - want).abs() < 1e-9 * want, "{what}: {got}, by hand {want}");
                assert!(body.held_body().is_none(), "{what}: solidcore's own");
            }
        }
        let said = |what: &str| runs.iter().find(|(w, ..)| *w == what).map(|(_, said, _)| said.as_str()).expect("a run of that name");
        assert_eq!(said("an extrude to the slab"), "stopped at [2], inside false");
        assert!(said("an extrude past the side of a body").starts_with("RunsOnPast { body: 1,"), "{runs:?}");
        assert!(said("an extrude part of which meets nothing").starts_with("Missed"), "{runs:?}");
        assert_eq!(said("an extrude that starts partly inside"), "Mixed");
        assert_eq!(said("a cut that starts partly inside"), "stopped at [1], inside true");
        assert_eq!(said("an extrude with only a mesh in its way"), "NoBody");
        assert!(said("a wall with only a mesh in its way").ends_with("NoBody"), "{runs:?}");
        assert_eq!((said("a sheet to the body"), said("a sheet with nothing in its way")), ("true", "false"));
        assert_eq!((said("a prism onto a face"), said("a prism partly off the face")), ("Some(1)", "None"));
    }

    /// In work on another kernel that kernel runs them all and holds what they make: the same
    /// outcomes, bodies and faces by our numbers (a mesh in the list is not handed to it, and still
    /// counts), measures and histories as solidcore's.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn to_next_runs_on_the_kernel_that_holds_the_bodies() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let want = to_next_runs();
        let got = crate::held_kernel::WorkKernel::only(std::sync::Arc::new(LoopbackKernel)).run(to_next_runs);
        assert_eq!(got.len(), want.len());
        for ((what, got_said, got), (_, want_said, want)) in got.iter().zip(&want) {
            assert_eq!((got_said, got.len()), (want_said, want.len()), "{what}");
            for ((by_hand, got), (_, want)) in got.iter().zip(want) {
                assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "{what}: the kernel of the bodies holds it");
                let mass = crate::measure::measure_mass(got).unwrap_or_else(|e| panic!("{what}: {e}"));
                let measured = if got.is_surface() { mass.area } else { mass.volume };
                assert!((measured - by_hand).abs() < 1e-9 * by_hand, "{what}: {measured}, by hand {by_hand}");
                assert_eq!((got.face_count(), got.edge_count()), (want.face_count(), want.edge_count()), "{what}");
                assert_eq!(got.history(), want.history(), "{what}");
            }
        }
    }

    /// A kernel that takes none of them: its bodies are refused in work on it, a wall with nothing in
    /// its way too, and solidcore does not run them in its place. Solidcore's own bodies still run.
    #[test]
    fn to_next_a_kernel_does_not_take_is_refused_in_its_work() {
        use solidcraft_kernel_probe::ProbeKernel;
        let v = |x: f64, y: f64, z: f64| solidcraft_kernel_api::record::Vec3::new(x, y, z);
        let make = || [(0.0, 50.0), (20.0, 22.0)].map(|(low, high)| crate::box_solid(v(0.0, 0.0, low), v(10.0, 10.0, high)).expect("a box"));
        let wall = cad_geom::plane_geom::DirectedWall::new([v(0.0, 0.0, 0.0), v(5.0, 0.0, 0.0)], v(0.0, 0.0, 1.0), false).expect("a wall");
        let up = v(0.0, 0.0, 1.0);
        let own = make();
        crate::held_kernel::WorkKernel::only(std::sync::Arc::new(ProbeKernel)).run(|| {
            let [column, slab] = &make();
            for (what, refused) in [
                ("extrude", extrude_to_next(column, &[slab], up).map(drop)),
                ("cut", cut_to_next(column, &[slab], up).map(drop)),
                ("wall", wall_to_next(&wall, 60.0, 2.0, None, &[slab]).map(drop)),
                ("wall alone", wall_to_next(&wall, 60.0, 2.0, None, &[]).map(drop)),
                ("sheet", stop_at_bodies(column, &[slab], &[v(0.0, 0.0, 0.0)], up).map(drop)),
                ("face", face_split_if_on_face(column, slab, 0, v(5.0, 5.0, 20.0), &Plane::XY, 0.0, 50.0).map(drop)),
            ] {
                assert!(matches!(refused, Err(crate::KernelError::Refused { .. })), "{what}: {refused:?}");
            }
            assert_eq!(outcome(&extrude_to_next(&own[0], &[&own[1]], up).expect("solidcore's bodies")), "stopped at [0], inside false");
        });
    }

    /// A kernel whose face ids are not our face numbers (the probe's boxes have ids of their own):
    /// the face a To Next names, and what each face of a wall is, come back under our numbers. A
    /// kernel that leaves a face of the wall unnamed, or names a face the body doesn't have, is
    /// refused. The answers are made up; only whose faces they name counts.
    #[test]
    fn to_next_names_faces_by_our_numbers_whatever_the_kernels_ids() {
        use cad_geom::plane_geom::{DirectedWall, WallFace};
        use solidcraft_kernel_api::{HeldPrismEnds, HeldToNextEnd, HeldWall};
        use solidcraft_kernel_probe::{ProbeBox, ProbeKernel};
        type Normal = solidcraft_kernel_api::record::Vec3;
        fn v(x: f64, y: f64, z: f64) -> Normal {
            Normal::new(x, y, z)
        }
        fn role(n: Normal) -> WallFace {
            match (n.y.round(), n.z.round()) {
                (-1.0, _) => WallFace::Start,
                (1.0, _) => WallFace::Far,
                (_, -1.0) => WallFace::Below,
                (_, 1.0) => WallFace::Above,
                _ => WallFace::End,
            }
        }
        /// Each face of `body` by its kernel's id, with its normal.
        fn faces(body: &dyn HeldBody) -> Vec<(u64, Normal)> {
            let topology = body.topology().expect("a topology").expect("a topology");
            let normal = |id: u64| {
                let plane = body.face_plane(id).expect("a plane").expect("a plane").expect("flat");
                Normal::from(plane.x).cross(Normal::from(plane.y))
            };
            topology.faces.iter().map(|f| (f.id, normal(f.id))).collect()
        }
        /// Names the underside of the last body it is given; leaves the last face of a wall unnamed
        /// when `lapse` says so, and names a face no body has.
        #[derive(Debug)]
        struct Names {
            lapse: bool,
        }
        impl HeldKernel for Names {
            fn backend(&self) -> solidcraft_kernel_api::BackendId {
                ProbeKernel.backend()
            }
            fn prism_to_next(
                &self,
                _: &dyn HeldBody,
                _: Option<&HeldPrismEnds>,
                bodies: &[&dyn HeldBody],
                _: Normal,
                _: bool,
            ) -> Option<std::result::Result<HeldToNextEnd, BackendError>> {
                let Some(last) = bodies.last() else { return Some(Ok(HeldToNextEnd::NoBody)) };
                let (under, _) = faces(*last).into_iter().find(|(_, n)| n.z < -0.5)?;
                Some(Ok(HeldToNextEnd::RunsOnPast { body: bodies.len() - 1, face: if self.lapse { 1 } else { under } }))
            }
            fn straight_wall(
                &self,
                _: &DirectedWall,
                _: f64,
                _: f64,
                _: Option<(Normal, f64)>,
            ) -> Option<std::result::Result<HeldWall, BackendError>> {
                let wall = std::sync::Arc::new(ProbeBox::new([0.0; 3], [10.0, 60.0, 2.0])?);
                let mut named: Vec<_> = faces(&*wall).into_iter().map(|(id, n)| (id, role(n))).collect();
                named.truncate(if self.lapse { 5 } else { 6 });
                Some(Ok(HeldWall { wall, faces: named, tip: Vec::new() }))
            }
        }
        let boxes = |low: f64, high: f64| crate::box_solid(v(0.0, 0.0, low), v(10.0, 10.0, high)).expect("a box");
        let corners = [v(4.0, 4.0, 5.0), v(6.0, 4.0, 5.0), v(4.0, 6.0, 5.0), v(4.0, 4.0, 7.0)];
        let mesh = mesh_body(&corners, &[[0, 2, 1], [0, 1, 3], [1, 2, 3], [0, 3, 2]]).expect("a mesh");
        let wall = DirectedWall::new([v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)], v(0.0, 1.0, 0.0), false).expect("a wall");
        let up = v(0.0, 0.0, 1.0);
        let [column, near, far] =
            crate::held_kernel::WorkKernel::only(std::sync::Arc::new(ProbeKernel)).run(|| [boxes(0.0, 50.0), boxes(20.0, 22.0), boxes(30.0, 32.0)]);
        let in_work = |lapse| crate::held_kernel::WorkKernel::only(std::sync::Arc::new(Names { lapse }));
        in_work(false).run(|| {
            let end = extrude_to_next(&column, &[&near, &mesh, &far], up).expect("an answer");
            let ToNextEnd::RunsOnPast { body: 2, face } = end else { panic!("{end:?}") };
            assert!(far.planar_face(face).expect("a flat face").normal().z < -0.5, "face {face} is not the underside");
            let (body, roles, end) = wall_to_next(&wall, 60.0, 2.0, None, &[&mesh]).expect("a wall");
            assert!(matches!(end, ToNextEnd::NoBody), "{end:?}");
            let want: Vec<_> = (0..body.face_count()).map(|f| role(body.planar_face(f).expect("a flat face").normal())).collect();
            assert_eq!((roles.len(), roles), (6, want));
        });
        in_work(true).run(|| {
            let e = extrude_to_next(&column, &[&near], up).expect_err("a face the body doesn't have").to_string();
            assert!(e.contains("names a face To Next that its body doesn't have"), "{e}");
            let e = wall_to_next(&wall, 60.0, 2.0, None, &[]).expect_err("a face without a name").to_string();
            assert!(e.contains("doesn't say what each face of a wall is"), "{e}");
        });
    }

    /// The loft from the rim of one round body to the rim of another, 20 mm further up, and from
    /// that rim to a square drawn in space; each with whether a section has a corner.
    fn closed_lofts(cans: &[Body; 2]) -> Result<[(Body, bool); 2]> {
        use solidcraft_kernel_api::{PointPath, PointPiece};
        let v = |x: f64, y: f64, z: f64| solidcraft_kernel_api::record::Vec3::new(x, y, z);
        let corners = [v(20.0, 20.0, 30.0), v(-20.0, 20.0, 30.0), v(-20.0, -20.0, 30.0), v(20.0, -20.0, 30.0), v(20.0, 20.0, 30.0)];
        let square = SpaceLoftSection::Space(PointPath { pieces: corners.windows(2).map(|side| PointPiece::Polyline(side.to_vec())).collect() });
        let (top, bottom) = ([v(0.0, -10.0, 10.0)], [v(0.0, -10.0, 30.0)]);
        let first = || ClosedLoftSection::Edges { body: &cans[0], edges: &top };
        let loft = |last| closed_loft(&[first(), last], [Continuity::G0; 2], [0.0; 2], 41);
        Ok([loft(ClosedLoftSection::Edges { body: &cans[1], edges: &bottom })?, loft(ClosedLoftSection::Curves { section: &square, chords: &[] })?])
    }

    /// Two round bodies of radius 10 mm, one from 0 to 10 mm up and one from 30 to 40 mm.
    fn cans() -> [Body; 2] {
        let v = |z: f64| solidcraft_kernel_api::record::Vec3::new(0.0, 0.0, z);
        [0.0, 30.0].map(|z| crate::cylinder(v(z), v(1.0), 10.0, 10.0).expect("a round body"))
    }

    /// On solidcore the closed loft between two rims is the round wall between them, 400 pi mm2
    /// (through 41 stations of each rim, so not to the last digit), without a corner; a square
    /// has corners.
    #[test]
    fn closed_lofts_give_solidcores_shapes() {
        let [(wall, round), (_, square)] = closed_lofts(&cans()).expect("closed lofts");
        let want = 400.0 * std::f64::consts::PI;
        let area = crate::measure::measure_mass(&wall).expect("measured").area;
        assert!((area - want).abs() < 1e-4 * want, "{area}, by hand {want}");
        assert_eq!((wall.face_count(), round, square), (1, false, true));
        assert!(wall.held_body().is_none(), "solidcore's own");
    }

    /// In work on another kernel the kernel that holds the bodies makes the closed lofts of their
    /// edges and holds them, as solidcore makes them. Bodies of two kernels are refused.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn closed_lofts_run_on_the_kernel_that_holds_the_bodies() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        let own = cans();
        let want = closed_lofts(&own).expect("solidcore's");
        crate::held_kernel::WorkKernel::only(std::sync::Arc::new(LoopbackKernel)).run(|| {
            let held = cans();
            for ((got, corner), (want, want_corner)) in closed_lofts(&held).expect("the loopback's").iter().zip(&want) {
                assert!(got.held_body().is_some_and(|b| b.backend().0 == NAME), "the kernel of the bodies holds it");
                let area = |b: &Body| crate::measure::measure_mass(b).expect("measured").area;
                assert!((area(got) - area(want)).abs() < 1e-9 * area(want));
                assert_eq!((got.face_count(), got.edge_count(), corner), (want.face_count(), want.edge_count(), want_corner));
                assert_eq!((got.history(), want.history()), (None, None), "names no faces");
            }
            let [first, _] = held;
            let [_, second] = own.clone();
            assert!(matches!(closed_lofts(&[first, second]), Err(crate::KernelError::Refused { .. })), "bodies of two kernels");
            let solidcores = closed_lofts(&own).expect("solidcore's bodies stay with it");
            assert!(solidcores.iter().all(|(b, _)| b.held_body().is_none()));
        });
    }

    /// A kernel that takes none of the lofts: work on it is refused each, and solidcore makes none.
    #[test]
    fn lofts_a_kernel_does_not_take_are_refused_in_its_work() {
        #[derive(Debug)]
        struct Takes;
        impl HeldKernel for Takes {
            fn backend(&self) -> solidcraft_kernel_api::BackendId {
                solidcraft_kernel_api::BackendId("takes-none")
            }
        }
        let up = |z: f64| Plane { origin: solidcraft_kernel_api::record::Vec3::new(0.0, 0.0, z), ..Plane::XY };
        let squares = [(up(0.0), square_at(0.0, 10.0)), (up(10.0), square_at(0.0, 10.0))];
        let work = crate::held_kernel::WorkKernel::only(std::sync::Arc::new(Takes));
        let refused = work.run(|| loft_with_rails_shaped(&squares, &[false; 8], &[], RailFit::Scale, &LoftShape::default()));
        assert!(matches!(refused, Err(crate::KernelError::Refused { .. })), "{refused:?}");
    }
}
