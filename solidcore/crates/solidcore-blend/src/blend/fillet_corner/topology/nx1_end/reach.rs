//! How far round its axis an End's end face is continued: to the rails' ends on it.
//!
//! The end rib and the cap lie on the end face's surface continued past the side edge at the
//! corner's vertex. The topology continues it before the blends are traced, round an axis by a
//! quarter of the turn the face leaves open on each side (the extension's own rule, which keeps
//! the two sides from lapping). Where the end face is most of a turn, a rail can end on its
//! surface past that quarter: the continuation then held only the crossing on the far side of the
//! face, the rail was ended there, and the end rib and the cap could not be built. Here, with
//! the rails traced, each rail's end is found on the surface closed round its axis, and the end
//! face is continued again to hold the run from the corner's vertex to every such end
//! ([`Surface::extended_sides_to_hold`]): where the topology's continuation holds every run, the
//! very same one.
//!
//! Not upstream. No recursion.

use std::collections::BTreeMap;

use super::along_rulings::on_own_label;
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_geom::p1::{FilletBrep, FilletSolverId, FilletVertexType};
use crate::blend::fillet_geom::p4::rail_crossing_nearest;
use crate::error::{Result, SolidError};
use crate::kernel::Kernel;
use crate::math::Point3;
use crate::surface::extend::{AxisRun, Continuity, ExtendRefusal};
use crate::surface::offset_surface::OffsetSurface;
use crate::surface::side::BoxSide;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::{vertex, Brep, FaceId};

/// How a corner's topology continued its end face ([`Surface::extended_sides`]).
#[derive(Debug, Clone, Copy)]
pub(crate) struct EndExtension {
    /// The end face.
    pub face: FaceId,
    /// The sides of its surface continued.
    pub sides: &'static [BoxSide],
    /// The continuity asked.
    pub how: Continuity,
    /// The distance asked past each side.
    pub distance: f64,
}

impl EndExtension {
    /// The continuation of one face that holds this one and `other`: the farther of the two, past
    /// the sides of both. A corner whose end lies between two rulings of the face continues only
    /// those (`along_rulings`); beside a corner that goes on round the axis, every side is
    /// continued.
    fn with(self, other: Self) -> Self {
        let farther = if other.distance > self.distance {
            other
        } else {
            self
        };
        let holds = |a: Self, b: Self| b.sides.iter().all(|side| a.sides.contains(side));
        let sides = if holds(self, other) {
            self.sides
        } else if holds(other, self) {
            other.sides
        } else {
            &BoxSide::ALL
        };
        Self { sides, ..farther }
    }
}

/// The traced rails' ends of `corner` on its end face's surface closed round its axis: the run to
/// each from the corner's vertex, the crossing nearest the vertex, `None` for a rail that meets
/// that whole surface nowhere.
/// No rails for a corner that is no such End, for one whose blend is not traced, and on an end
/// face that is not closed as itself (it stays as the topology continued it).
///
/// # Errors
/// Those of the topology queries, of `tolerance` (a solver's approximation tolerance), of the
/// surface's continuation and of the crossings.
fn ends_on_the_closed_face(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    tolerance: &impl Fn(FilletSolverId) -> Result<f64>,
    extended_surfaces: &BTreeMap<FaceId, Surface>,
) -> Result<Vec<Option<AxisRun>>> {
    let (Some(made), Some(at), None) = (
        corner.end_extension,
        corner.filleted_vertex(),
        corner.end_cap.as_ref(),
    ) else {
        return Ok(Vec::new());
    };
    let (Some(own), Some(extended)) = (
        target.face(made.face)?.surface.as_ref(),
        extended_surfaces.get(&made.face),
    ) else {
        return Ok(Vec::new());
    };
    if !OffsetSurface::continues_as_itself(own) {
        return Ok(Vec::new());
    }
    // the rails traced and still to be ended on the end face, each with the tolerance its
    // crossing is solved to
    let mut rails = Vec::new();
    for &v in &corner.vertices {
        let end = pseudo.fillet_vertex(v)?;
        if end.is_processed() || end.fillet_vertex_type() != FilletVertexType::RailXExtendedEdgeuse
        {
            continue;
        }
        let Some((rib, geom, rail)) = pseudo.rail_to_end_rib(v)? else {
            continue;
        };
        if pseudo.fillet_edge(rib)?.original_face() == Some(made.face) {
            if let Some(solver) = pseudo.geom(geom)?.fillet_solver() {
                rails.push((rail, tolerance(solver)?));
            }
        }
    }
    if rails.is_empty() {
        return Ok(Vec::new());
    }
    let over = extended.natural_uv_domain_with_nurb(k)?;
    // An end face that cannot be closed round its axis keeps the topology's continuation, as
    // it did before this step: the rails are ended on that as before, not refused here.
    let closed = match OffsetSurface::closed_round_its_axis(k, own, &over) {
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(Vec::new()),
        Ok(closed) => closed,
    };
    let from = vertex::point(target, at)?;
    let mut ends = Vec::new();
    for (rail, beyond) in rails {
        let on = |surface: &Surface| -> Result<Option<Point3>> {
            Ok(rail_crossing_nearest(k, &rail, surface, from, beyond)?.map(|(_, at)| at))
        };
        let made = on(extended)?;
        // (a surface closed already is continued round its axis by nothing)
        let whole = closed.as_ref().map_or(Ok(made), on)?;
        // of two crossings equally near, the one on the topology's continuation
        let end = made
            .filter(|end| {
                whole.is_none_or(|whole| end.distance(from) <= whole.distance(from) + beyond)
            })
            .or(whole);
        ends.push(end.map(|to| AxisRun { from, to, beyond }));
    }
    Ok(ends)
}

/// Continue the Ends' end faces in `extended_surfaces` far enough round their axes to hold the
/// traced rails' ends (module docs). All corners' rails that end on one face are held together:
/// two Ends on the two sides of one face share the turn it leaves open. `false` where the rails'
/// ends on a face together take all of that turn: a blend's rail has then left the face it rolls
/// on, past the end face's other side.
///
/// # Errors
/// Those of [`ends_on_the_closed_face`] and of the continuation. `extended_surfaces` is then as
/// it was.
pub(crate) fn reach_rail_ends(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    corners: &[FilletCorner],
    tolerance: impl Fn(FilletSolverId) -> Result<f64>,
    extended_surfaces: &mut BTreeMap<FaceId, Surface>,
) -> Result<bool> {
    // each end face's widest extension and the runs to the rails' ends on it
    let mut faces: BTreeMap<FaceId, (EndExtension, Vec<AxisRun>)> = BTreeMap::new();
    for corner in corners {
        let ends =
            ends_on_the_closed_face(k, target, pseudo, corner, &tolerance, extended_surfaces)?;
        let Some(made) = corner.end_extension else {
            continue;
        };
        for run in ends.into_iter().flatten() {
            faces
                .entry(made.face)
                .or_insert((made, Vec::new()))
                .1
                .push(run);
        }
    }
    // every corner's continuation counts, also one whose rails are not ended here: the face made
    // again below replaces the one that held them all
    for made in corners.iter().filter_map(|corner| corner.end_extension) {
        if let Some((widest, _)) = faces.get_mut(&made.face) {
            *widest = widest.with(made);
        }
    }
    // every face's continuation is made before any is kept, so an error leaves the end faces as
    // the topology continued them
    let mut continued = Vec::new();
    for (face, (made, runs)) in faces {
        let Some(surface) = target.face(face)?.surface.as_ref() else {
            continue;
        };
        let reached =
            match surface.extended_sides_to_hold(k, made.sides, made.how, made.distance, &runs) {
                Err(SolidError::ExtendRefused {
                    refusal: ExtendRefusal::OverATurn,
                    ..
                }) => return Ok(false),
                reached => reached?,
            };
        // a cylinder or cone continued along its rulings alone is that cylinder or cone, on its
        // own axis and radius, as the topology kept it
        let kept = matches!(surface.kind(), SurfaceKind::Cone(_)) && made.sides.len() == 2;
        let reached = if kept {
            on_own_label(k, surface, reached.surface)?
        } else {
            reached.surface
        };
        continued.push((face, reached.copy_and_add_analytics(k)?));
    }
    extended_surfaces.extend(continued);
    Ok(true)
}

/// Whether a traced rail of `corner`, an End, meets its end face's surface nowhere, though that
/// surface is closed round its axis: the blend passes over the whole of it, so no section of the
/// end face ends the blend at this size.
///
/// # Errors
/// Those of [`ends_on_the_closed_face`].
pub(crate) fn a_rail_passes_over_the_closed_face(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    tolerance: impl Fn(FilletSolverId) -> Result<f64>,
    extended_surfaces: &BTreeMap<FaceId, Surface>,
) -> Result<bool> {
    let ends = ends_on_the_closed_face(k, target, pseudo, corner, &tolerance, extended_surfaces)?;
    Ok(ends.iter().any(Option::is_none))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two corners on one face, either way round: one continues it 8 along its rulings, the other
    /// 3 past every side. Together that is 8 past every side, neither the rulings alone nor 3.
    /// Two that ask for the same sides keep them.
    #[test]
    fn a_face_two_corners_continue_goes_past_the_sides_of_both() {
        let made = |sides: &'static [BoxSide], distance: f64| EndExtension {
            face: FaceId::from_index(0),
            sides,
            how: Continuity::Natural,
            distance,
        };
        let rulings: &'static [BoxSide] = &[BoxSide::VMin, BoxSide::VMax];
        let across: &'static [BoxSide] = &[BoxSide::UMin, BoxSide::UMax];
        let (long, short) = (made(rulings, 8.0), made(&BoxSide::ALL, 3.0));
        for both in [long.with(short), short.with(long)] {
            assert_eq!(both.sides, BoxSide::ALL);
            assert!((both.distance - 8.0).abs() < f64::EPSILON);
        }
        assert_eq!(long.with(made(rulings, 3.0)).sides, rulings);
        assert_eq!(long.with(made(across, 3.0)).sides, BoxSide::ALL);
    }
}
