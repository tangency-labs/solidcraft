//! An End on a chamfer's face: which sides of that face the band's end needs continued.
//!
//! The end rib and the cap lie on the end face's surface continued ([`super`]), by a multiple of
//! the blend's offset past every side. Where the end face is itself a chamfer by its definition
//! (the mouth of a hole), its two sides along the chamfered edge are continued by solving that
//! definition on past its last station, as far as its leader's end span carries it. That is
//! often less than the multiple asks, and the whole End was refused for it, though the band ended
//! well inside the face's own length (#38632).
//!
//! The surface is made of straight lines, one chord across the chamfer at each place along the
//! edge. So where the band ends on it is decided here first, on the surface continued only along
//! those lines: a chamfer of constant offsets between two planes has straight rails, known in
//! closed form before the trace. If both rails end on that surface, so do the rib and the cap:
//! each of their edges lies in a plane (a blended face's, or the band's own), a line meets a plane
//! once, and so an edge that left the surface over its first or last chord could not come back
//! over it. Continuing the end face along the chamfered edge would add nothing the band reaches.
//!
//! Not upstream. No recursion.

use crate::blend::fillet_geom::p4::rail_crossing_nearest;
use crate::blend::fillet_solver::p1::{
    FilletSolver, FilletSurfaceGenerator, FilletSurfaceGeneratorType,
};
use crate::blend::fillet_tangent_rollover::planar_section;
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::surface::extend::Continuity;
use crate::surface::side::BoxSide;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{p4::NoObject, Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{vertex, Brep, VertexId};

/// An end face continued only along its chords.
pub(super) struct AlongChords {
    pub(super) surface: Surface,
    /// The sides it is continued past.
    pub(super) sides: &'static [BoxSide],
}

/// The end face's surface `own` continued by `distance` along its chords only, where the band of
/// the constant chamfer `solver` between two planes ends wholly on that at the corner's vertex
/// `at` (module docs). `None` where `own` is not a chamfer by its definition, the blend is
/// another one, or a rail does not end there: the end face is then continued past every side.
///
/// # Errors
/// A cancellation or an unported path. Any other failure decides nothing (`None`).
#[allow(clippy::too_many_arguments)] // the End as `finish_nx1_end` holds it
pub(super) fn band_ends_along_chords(
    k: &Kernel,
    target: &Brep,
    solver: &FilletSolver,
    own: &Surface,
    how: Continuity,
    distance: f64,
    at: VertexId,
    tol: f64,
) -> Result<Option<AlongChords>> {
    match decided(k, target, solver, own, how, distance, at, tol) {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
        decided => decided,
    }
}

#[allow(clippy::too_many_arguments)] // as [`band_ends_along_chords`]
fn decided(
    k: &Kernel,
    target: &Brep,
    solver: &FilletSolver,
    own: &Surface,
    how: Continuity,
    distance: f64,
    at: VertexId,
    tol: f64,
) -> Result<Option<AlongChords>> {
    let SurfaceKind::ProceduralBlend(mouth) = own.kind() else {
        return Ok(None);
    };
    let linear = solver
        .fsg
        .as_ref()
        .map(FilletSurfaceGenerator::fillet_surface_generator_type)
        == Some(FilletSurfaceGeneratorType::Linear);
    if mouth.order() != 0 || !linear {
        return Ok(None);
    }
    // the rails: straight lines along the blended edge, through the section's contacts
    let [Some(u0), Some(u1)] = solver.edgeuses else {
        return Ok(None);
    };
    let (Some(edge), Some(f0), Some(f1)) = (
        eu1::edge(target, u0)?,
        eu1::face(target, u0)?,
        eu1::face(target, u1)?,
    ) else {
        return Ok(None);
    };
    let (Some(s0), Some(s1)) = (solver.surface(0)?, solver.surface(1)?) else {
        return Ok(None);
    };
    let offsets = [s0.surface.offset_distance(), s1.surface.offset_distance()];
    let Some(section) = planar_section(k, target, edge, [f0, f1], offsets)? else {
        return Ok(None);
    };
    // the blended edge is the one that ends at this corner
    let from = vertex::point(target, at)?;
    if section.ends.iter().all(|end| end.distance(from) > tol) {
        return Ok(None);
    }
    let (Some(c0), Some(c1)) = (
        section.contact(0, offsets[0]),
        section.contact(1, offsets[1]),
    ) else {
        return Ok(None);
    };
    // the chords run across the definition's stations: along v, or along u when it is swapped
    let along_u = mouth.definition_map().2;
    let sides: &'static [BoxSide; 2] = if along_u {
        &[BoxSide::UMin, BoxSide::UMax]
    } else {
        &[BoxSide::VMin, BoxSide::VMax]
    };
    let surface = own.extended_sides(k, sides, how, distance)?.surface;
    let face_box = own.natural_uv_domain_with_nurb(k)?;
    let over = surface.natural_uv_domain_with_nurb(k)?;
    // the direction of the chord through a point of that surface (the vertex, or a crossing)
    let chord = |point: Point3| -> Result<Option<Vec3>> {
        let foot = surface.drop_point::<NoObject>(k, point, &over, &DropPointOptions::default())?;
        if !foot.success {
            return Ok(None);
        }
        let uv = foot.result_uv;
        let on = |side: &BoxSide| {
            let across = side.at(&face_box);
            if along_u {
                Point2::new(across, uv.y)
            } else {
                Point2::new(uv.x, across)
            }
        };
        let [low, high] = sides.each_ref().map(on);
        Ok(Some(
            surface.evaluate_point(k, high)? - surface.evaluate_point(k, low)?,
        ))
    };
    // the chord on which the rail through `contact` ends there
    let end = |contact: Point3| -> Result<Option<Vec3>> {
        let near = contact + section.d * (from - contact).dot(section.d);
        let rail = Curve::from(Line::create_line_segment(
            3,
            near - section.d * distance,
            near + section.d * distance,
            None,
        )?);
        match rail_crossing_nearest(k, &rail, &surface, from, tol)? {
            Some((_, point)) => chord(point),
            None => Ok(None),
        }
    };
    let (Some(start), Some(end0), Some(end1)) = (chord(from)?, end(c0)?, end(c1)?) else {
        return Ok(None);
    };
    // The edges run from the vertex to each rail's end in that rail's face, and between the rails'
    // ends in the band's plane. Each is one run of points, one a chord, while no chord between its
    // ends is parallel to its plane: the chords at both its ends cross the plane the same way.
    let [n0, n1] = section.n2.map(|(x, y)| section.x * x + section.y * y);
    let band = section.d.cross(c1 - c0);
    let same_way = |n: Vec3, p: Vec3, q: Vec3| p.dot(n) * q.dot(n) > 0.0;
    if !(same_way(n0, start, end0) && same_way(n1, start, end1) && same_way(band, end0, end1)) {
        return Ok(None);
    }
    Ok(Some(AlongChords { surface, sides }))
}
