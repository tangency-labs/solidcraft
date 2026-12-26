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
//! Which of the two continuations is made is read off the geometry, never off a failure. The end
//! face must be a chamfer whose net is straight across, with equal weights, and wider than the
//! corner's tolerance ([`chords_of`]). Its chords are then lines run at an even speed, and they
//! can be carried on by any distance: no weight vanishes, no turn closes, and the length is the
//! distance asked but for rounding. What can still fail there (the distance itself, a net that
//! cannot be read) is asked in the same way by the continuation past every side. So a failure is
//! the End's own, and is passed on. A failure of the rails' crossings is passed on too, as it is
//! when the traced rails are ended on the same face.
//!
//! Not upstream. No recursion.

use crate::blend::fillet_geom::p4::rail_crossing_nearest;
use crate::blend::fillet_solver::p1::{
    FilletSolver, FilletSurfaceGenerator, FilletSurfaceGeneratorType,
};
use crate::blend::fillet_tangent_rollover::planar_section;
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::{ignored, Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3};
use crate::nurbs::b_spline_surface::SurfParamType;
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

/// The straight chords a chamfer's face is made of ([`chords_of`]).
struct Chords {
    /// The chords run along u, the stations along v (the definition's map is swapped).
    along_u: bool,
    /// The sides the chords end on, the low one first.
    sides: &'static [BoxSide; 2],
    /// The face's own box.
    face_box: Extent2d,
}

impl Chords {
    /// The chord of `surface` at `station`, from the face's low side to its high one.
    fn at(&self, k: &Kernel, surface: &Surface, station: f64) -> Result<Vec3> {
        let [low, high] = self.sides.each_ref().map(|side| {
            let across = side.at(&self.face_box);
            if self.along_u {
                Point2::new(across, station)
            } else {
                Point2::new(station, across)
            }
        });
        Ok(surface.evaluate_point(k, high)? - surface.evaluate_point(k, low)?)
    }
}

/// The chords of `own`, where it is a chamfer by its definition whose net is of degree 1 across
/// with equal weights, and whose chord at the face's middle station, where a continuation is
/// measured, is longer than `tol`. `None` for any other surface.
///
/// # Errors
/// Those of reading the surface's net and of the evaluations.
fn chords_of(k: &Kernel, own: &Surface, tol: f64) -> Result<Option<Chords>> {
    let SurfaceKind::ProceduralBlend(mouth) = own.kind() else {
        return Ok(None);
    };
    if mouth.order() != 0 {
        return Ok(None);
    }
    // the chords run across the definition's stations: along v, or along u when it is swapped
    let along_u = mouth.definition_map().2;
    let (across, sides): (_, &'static [BoxSide; 2]) = if along_u {
        (SurfParamType::U, &[BoxSide::UMin, BoxSide::UMax])
    } else {
        (SurfParamType::V, &[BoxSide::VMin, BoxSide::VMax])
    };
    let weights = mouth.net().control_point_net()?.weights;
    let even = weights
        .first()
        .is_none_or(|&first| weights.iter().all(|&w| w == first));
    if mouth.net().degree(across) != 1 || !even {
        return Ok(None);
    }
    let face_box = own.natural_uv_domain_with_nurb(k)?;
    let chords = Chords {
        along_u,
        sides,
        face_box,
    };
    let (low, high) = (face_box.min(), face_box.max());
    let middle = if along_u {
        0.5 * (low.y + high.y)
    } else {
        0.5 * (low.x + high.x)
    };
    let width = chords.at(k, own, middle)?.length();
    Ok((width > tol).then_some(chords))
}

/// A chamfer's face `own` ([`chords_of`]) continued past its sides, for a blend that runs off that
/// face at its end and is cut there by its surface (the crease trim's open ends, #39817): along
/// the chamfered edge first, which is only done on whole chords, and then along the chords.
///
/// The chords carry on by any `distance`. Along the edge the chamfer's definition is solved on,
/// each way by `distance` or, where it does not go so far, by the longest distance it names. A
/// way it does not go at all is left as it is. Where the surface then does not reach across the
/// blend, the cut leaves the blend's face whole, as it does with any section that does not part
/// it, and the crease trim ends it on the body's faces or refuses it. `None` for a surface that is
/// no such chamfer.
///
/// # Errors
/// Those of reading the surface's net, of the continuation along the chords, and a cancellation.
pub(crate) fn continued_chamfer_face(
    k: &Kernel,
    own: &Surface,
    distance: f64,
    tol: f64,
) -> Result<Option<Surface>> {
    let Some(chords) = chords_of(k, own, tol)? else {
        return Ok(None);
    };
    let ways = if chords.along_u {
        [BoxSide::VMin, BoxSide::VMax]
    } else {
        [BoxSide::UMin, BoxSide::UMax]
    };
    let mut surface = own.copy(k)?;
    for way in ways {
        let asked = |reach: f64| surface.extended_sides(k, &[way], Continuity::Natural, reach);
        let made = match asked(distance) {
            Err(SolidError::ExtendRefused {
                distance: Some(reach),
                ..
            }) if reach > 0.0 && reach < distance => asked(reach),
            made => made,
        };
        if let Some(made) = ignored(made)? {
            surface = made.surface;
        }
    }
    let along = surface.extended_sides(k, chords.sides, Continuity::Natural, distance)?;
    Ok(Some(along.surface))
}

/// The end face's surface `own` continued by `distance` along its chords only, where the band of
/// the constant chamfer `solver` between two planes ends wholly on that at the corner's vertex
/// `at` (module docs). `None` where `own` is not made of straight chords ([`chords_of`]), the
/// blend is another one, or a rail does not end there: the end face is then continued past every
/// side.
///
/// # Errors
/// Those of the topology queries, of the blend's section, of the continuation along the chords
/// ([`Surface::extended_sides`]), and of the rails' crossings with it. None of them means `None`.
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
    let linear = solver
        .fsg
        .as_ref()
        .map(FilletSurfaceGenerator::fillet_surface_generator_type)
        == Some(FilletSurfaceGeneratorType::Linear);
    if !linear {
        return Ok(None);
    }
    let Some(chords) = chords_of(k, own, tol)? else {
        return Ok(None);
    };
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
    let surface = own.extended_sides(k, chords.sides, how, distance)?.surface;
    let over = surface.natural_uv_domain_with_nurb(k)?;
    // the direction of the chord through a point of that surface (the vertex, or a crossing)
    let chord = |point: Point3| -> Result<Option<Vec3>> {
        let foot = surface.drop_point::<NoObject>(k, point, &over, &DropPointOptions::default())?;
        if !foot.success {
            return Ok(None);
        }
        let uv = foot.result_uv;
        let station = if chords.along_u { uv.y } else { uv.x };
        chords.at(k, &surface, station).map(Some)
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
    Ok(Some(AlongChords {
        surface,
        sides: chords.sides,
    }))
}
