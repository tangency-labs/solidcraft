//! The shared endpoint of a thread wall and a rounded cylindrical land.

use super::{
    curve_of, surface_of, ClassObject, OffsetBrep, OffsetExecutive, OffsetGeometryCreation,
    SolutionObject, SolutionRequested, SolutionType, SolverOperation,
};
use crate::curve::curve::CurveKind;
use crate::curve::ellipse::Ellipse;
use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3};
use crate::surface::cone::Cone;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::procedural_blend::exact::circle_round_torus;
use crate::surface::procedural_sweep::section_order::{
    parallel_cylinder_band, slab_cylinder_band, thread_cap_corner, thread_cap_corner_at,
};
use crate::surface::procedural_sweep::{ProceduralSweep, ScrewMotion};
use crate::surface::surface::{Surface, SurfaceKind};
use solidcore_kernel::blend::fillet_section::interval::box3::{boxed, dot, norm};
use solidcore_kernel::blend::fillet_section::interval::Ivl;
use std::f64::consts::TAU;

/// A shifted tangent circle is trimmed at the intersections with the screw
/// flanks. Reserve half the quarter-zone endpoint budget for locating those
/// intersections on the lifted curve. A reconstructed edge may have a larger zone.
pub(super) fn rail_lift_tolerance(edge_tolerance: f64, shifted_rail_tolerance: Option<f64>) -> f64 {
    let edge_budget = edge_tolerance / 3.0;
    shifted_rail_tolerance.map_or(edge_budget, |zone| edge_budget.min(zone / 8.0))
}

pub(super) enum ThreadCornerEnd {
    Ordinary,
    BranchMissesCorner,
    Parameter(f64),
}

struct RoundRail<'a> {
    center: Point3,
    radius: f64,
    motion: &'a ScrewMotion,
    cylinder: &'a Cone,
}

fn round_rail(surfaces: [&Surface; 3], tolerance: f64) -> Result<Option<RoundRail<'_>>> {
    let Some(motion) = surfaces
        .into_iter()
        .find_map(|surface| surface.kept_sweep().and_then(|wall| wall.screw()))
    else {
        return Ok(None);
    };
    let Some(cylinder) = surfaces
        .into_iter()
        .find_map(|surface| match surface.kind() {
            SurfaceKind::Cone(cone) if cone.is_cylinder() => Some(cone),
            _ => None,
        })
    else {
        return Ok(None);
    };
    for surface in surfaces {
        if let Some(circle) = tangent_circle(surface, cylinder, tolerance)? {
            if circle.axis.cross(motion.axis()) == Vec3::ZERO {
                return Ok(Some(RoundRail {
                    center: circle.center,
                    radius: circle.radius.mid(),
                    motion,
                    cylinder,
                }));
            }
        }
    }
    Ok(None)
}

struct TangentCircle {
    center: Point3,
    axis: Vec3,
    radius: Ivl,
}

/// The outer circle where an exact circular round meets its cylindrical land.
fn tangent_circle(round: &Surface, land: &Cone, tolerance: f64) -> Result<Option<TangentCircle>> {
    let Some((center, round_axis, major, minor)) = circle_round_torus(round)? else {
        return Ok(None);
    };
    if !(major > minor && minor > tolerance) {
        return Ok(None);
    }
    let frame = land.canonical();
    if frame.semi_angle_deg != 0.0 {
        return Ok(None);
    }
    let land_axis = frame.origin.z_axis();
    let parallel = round_axis.cross(land_axis) == Vec3::ZERO && round_axis.dot(land_axis) != 0.0;
    let band = if parallel {
        parallel_cylinder_band(land, center, land_axis, tolerance / 128.0)?
    } else {
        None
    };
    let (axis, land_radius) = if let Some(band) = band {
        (land_axis, band.radius)
    } else {
        // At the round's axial centre its tangent circle has this exact
        // meridian. Enclose the land on those same rays instead of assuming
        // its reconstructed axis is parallel to the round.
        let Some(band) = slab_cylinder_band(
            &frame.origin,
            center,
            round_axis,
            Ivl::from(0.0),
            Ivl::from(frame.radius),
        ) else {
            return Ok(None);
        };
        (round_axis, band.radius)
    };
    let radius = Ivl::from(major) + Ivl::from(minor);
    Ok(
        ((land_radius - radius).mag() <= tolerance / 64.0).then_some(TangentCircle {
            center,
            axis,
            radius,
        }),
    )
}

impl TangentCircle {
    fn supplies_shifted_rail(&self, moved: &Self, arc: &Ellipse, tolerance: f64) -> bool {
        let arc = arc.canonical();
        let shift = moved.center - self.center;
        // A stored trim can keep the land's frame when the round has its own
        // slightly different frame. Bound the height of every point on the
        // arc about its centre in the round's plane.
        let axis = boxed(self.axis.to_array());
        let x = dot(axis, boxed(arc.position.x_axis().to_array())).mul_f64(arc.radius_x);
        let y = dot(axis, boxed(arc.position.y_axis().to_array())).mul_f64(arc.radius_y);
        let plane_error = (norm([x, y, Ivl::from(0.0)]) / norm(axis)).hi;
        // The unshifted land keeps its axial parameters. After the round translates
        // along the axis, lifting the old land trim would put it on the old height.
        self.axis.cross(moved.axis) == Vec3::ZERO
            && shift.dot(self.axis).abs() > tolerance
            && shift.cross(self.axis).length() <= tolerance / 128.0
            && plane_error <= tolerance / 128.0
            && arc.position.origin().distance(self.center) <= tolerance / 128.0
            && (self.radius - Ivl::from(arc.radius_x)).mag() <= tolerance / 64.0
            && (self.radius - Ivl::from(arc.radius_y)).mag() <= tolerance / 64.0
    }
    /// A generator fixes the angular coordinate of its point on either circle.
    fn moved_generator_end(
        &self,
        moved: &Self,
        point: Point3,
        direction: Vec3,
        tolerance: f64,
    ) -> Option<Point3> {
        if direction == Vec3::ZERO
            || direction.cross(self.axis) != Vec3::ZERO
            || self.axis.cross(moved.axis) != Vec3::ZERO
        {
            return None;
        }
        let q = point - self.center;
        let height = q.dot(self.axis);
        let radial = q - self.axis * height;
        let length = radial.length();
        if !length.is_finite()
            || length <= tolerance
            || height.abs() > tolerance / 4.0
            || (self.radius - Ivl::from(length)).mag() > tolerance / 4.0
        {
            return None;
        }
        Some(moved.center + radial * (moved.radius.mid() / length))
    }
}

/// The plane square to the screw's axis in which a coaxial cone meets a cylinder of
/// `radius` about that axis: there the cone is a flat end. A cone axis `e` beside the
/// screw's or tilted by `s` moves the height of that rim (`e / tan` and `s` times its reach),
/// and a helix's end moves along the helix by `sqrt(radius^2 + lead^2) / lead` times that,
/// which must stay within `tolerance`.
fn cone_rim(
    cone: &Implicit,
    radius: f64,
    motion: &ScrewMotion,
    tolerance: f64,
) -> Option<Axis2Placement> {
    let Implicit::Cone {
        origin,
        axis,
        radius: base,
        tan_angle,
    } = *cone
    else {
        return None;
    };
    let screw = motion.axis();
    let lead = motion.pitch().abs() / TAU;
    let length = axis.length();
    if tan_angle == 0.0 || lead <= 0.0 || length <= 0.0 {
        return None;
    }
    let height = (radius - base) / tan_angle;
    let from = origin - motion.origin();
    let tilt = axis.cross(screw).length() / length;
    let beside = (from - screw * from.dot(screw)).length() + tilt * height.abs();
    let along = (radius * radius + lead * lead).sqrt() / lead;
    let shift = (beside / tan_angle.abs() + tilt * (radius + height.abs())) * along;
    if !(shift.is_finite() && shift <= tolerance) {
        return None;
    }
    let centre = origin + axis * (height / length);
    if !(centre.x.is_finite() && centre.y.is_finite() && centre.z.is_finite()) {
        return None;
    }
    let [radial, across] = square_to(screw)?;
    Some(Axis2Placement::new(centre, radial, across))
}

/// Two unit directions square to the unit `axis` and each other, right-handed about it. An
/// axis along a coordinate gives coordinate directions exactly.
fn square_to(axis: Vec3) -> Option<[Vec3; 2]> {
    let least = [Vec3::X, Vec3::Y, Vec3::Z]
        .into_iter()
        .min_by(|a, b| axis.dot(*a).abs().total_cmp(&axis.dot(*b).abs()))?;
    let radial = axis.cross(least).unitize().ok()?;
    Some([radial, axis.cross(radial)])
}

/// `angle` less its whole turns, within half a turn of zero.
fn wrapped(angle: f64) -> f64 {
    angle - TAU * (angle / TAU).round()
}

/// Turns about a screw's axis.
struct Turning {
    origin: Point3,
    axis: Vec3,
    frame: [Vec3; 2],
    /// The rise per radian, signed.
    lead: f64,
}

impl Turning {
    fn of(motion: &ScrewMotion) -> Option<Self> {
        Some(Self {
            origin: motion.origin(),
            axis: motion.axis(),
            frame: square_to(motion.axis())?,
            lead: motion.pitch() / TAU,
        })
    }

    fn azimuth(&self, point: Point3) -> f64 {
        let from = point - self.origin;
        let [x, y] = self.frame;
        det::atan2(from.dot(y), from.dot(x))
    }

    /// How far a corner turns when it moves from `old` to `new` along its helix. Its azimuths
    /// give that but for whole turns, and its climb those, as the flank's own move is less
    /// than half a turn's rise; `None` where the two leave the turn in doubt.
    fn travel(&self, old: Point3, new: Point3) -> Option<f64> {
        let climb = (new - old).dot(self.axis) / self.lead;
        let turn = wrapped(self.azimuth(new) - self.azimuth(old));
        let travel = turn + TAU * ((climb - turn) / TAU).round();
        ((travel - climb).abs() <= 2.5).then_some(travel)
    }
}

/// Whether a corner that turns by `travel` stays `margin` short of a point `ahead` of it, both
/// signed from where it starts.
fn stops_short_of(travel: f64, ahead: f64, margin: f64) -> bool {
    if ahead < 0.0 {
        travel - margin > ahead
    } else {
        travel + margin < ahead
    }
}

/// Whether a corner at azimuth `from` that turns by `travel` stays `margin` clear of the
/// azimuth `seam`, on either side of it.
fn stays_clear_of_seam(from: f64, travel: f64, seam: f64, margin: f64) -> bool {
    let after = (seam - from).rem_euclid(TAU);
    stops_short_of(travel, after, margin) && stops_short_of(travel, after - TAU, margin)
}

fn two_distinct_faces<F: Copy + PartialEq>(faces: &[F]) -> Option<[F; 2]> {
    match faces {
        [a, b] if a != b => Some([*a, *b]),
        _ => None,
    }
}

/// The two contacts must come from different rounds whose own common edge
/// meets the generator at this vertex. Both circles must give the same point.
fn common_round_contact<F: Copy + PartialEq>(
    rails: [Option<(F, Point3)>; 2],
    rounds: Option<[F; 2]>,
    tolerance: f64,
) -> Option<Point3> {
    let [Some((a, p)), Some((b, q))] = rails else {
        return None;
    };
    let rounds = rounds?;
    (a != b && rounds.contains(&a) && rounds.contains(&b) && p.distance(q) <= tolerance / 4.0)
        .then_some(p)
}

impl OffsetGeometryCreation {
    /// Selects the round's original UV trim when the common tangent circle moves
    /// along the axis. The usual lift and trim still run on the extended surfaces.
    ///
    /// The result is whether the round is on the radial side of the edge use.
    pub(super) fn shifted_thread_rail_uses_radial<O: ClassObject>(
        brep: &impl OffsetBrep<O>,
        edge: O,
        [edgeuse, radial]: [O; 2],
        [offset, radial_offset]: [Option<O>; 2],
    ) -> Result<Option<bool>> {
        Ok(
            Self::shifted_thread_rail(brep, edge, [edgeuse, radial], [offset, radial_offset])?
                .map(|(radial, _, _)| radial),
        )
    }

    fn shifted_thread_rail<O: ClassObject>(
        brep: &impl OffsetBrep<O>,
        edge: O,
        [edgeuse, radial]: [O; 2],
        [offset, radial_offset]: [Option<O>; 2],
    ) -> Result<Option<(bool, TangentCircle, TangentCircle)>> {
        let (Some(offset), Some(radial_offset), Some(curve)) =
            (offset, radial_offset, brep.edge_curve(edge)?)
        else {
            return Ok(None);
        };
        let CurveKind::Ellipse(arc) = curve_of(brep, curve)?.kind() else {
            return Ok(None);
        };
        let surface = |edgeuse| -> Result<_> {
            let Some(face) = brep.edgeuse_face(edgeuse)? else {
                return Ok(None);
            };
            brep.face_surface(face)?
                .map(|s| surface_of(brep, s))
                .transpose()
        };
        let (Some(a), Some(b), Some(moved_a), Some(moved_b)) = (
            surface(edgeuse)?,
            surface(radial)?,
            surface(offset)?,
            surface(radial_offset)?,
        ) else {
            return Ok(None);
        };
        let tolerance = brep.edge_tolerance(edge)?;
        for (use_radial, [round, land], [moved_round, moved_land]) in [
            (false, [a, b], [moved_a, moved_b]),
            (true, [b, a], [moved_b, moved_a]),
        ] {
            let (SurfaceKind::Cone(land), SurfaceKind::Cone(moved_land)) =
                (land.kind(), moved_land.kind())
            else {
                continue;
            };
            if let (Some(old), Some(moved)) = (
                tangent_circle(round, land, tolerance)?,
                tangent_circle(moved_round, moved_land, tolerance)?,
            ) {
                if old.supplies_shifted_rail(&moved, arc, tolerance) {
                    return Ok(Some((use_radial, old, moved)));
                }
            }
        }
        Ok(None)
    }

    /// Two cylindrical land faces share a generator where the surface with
    /// the round has also been split. Two distinct tangent arcs bound its
    /// end. Their new circle and the generator's original meridian determine
    /// the very same point from both sides of the split.
    pub(super) fn split_land_end<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        base_edge: O,
        vertex: O,
        curve: O,
        tolerance: f64,
    ) -> Result<Option<f64>> {
        let Some(source) = brep.edge_curve(base_edge)? else {
            return Ok(None);
        };
        let CurveKind::Line(line) = curve_of(brep, source)?.kind() else {
            return Ok(None);
        };
        let Some(lands) = two_distinct_faces(&brep.edge_faces(base_edge)?) else {
            return Ok(None);
        };
        for &face in &lands {
            let Some(surface) = brep.face_surface(face)? else {
                return Ok(None);
            };
            if !matches!(surface_of(brep, surface)?.kind(), SurfaceKind::Cone(land) if land.is_cylinder())
            {
                return Ok(None);
            }
        }
        let incident = brep.vertex_edges(vertex)?;
        if incident.len() != 4 {
            return Ok(None);
        }
        let base = brep.vertex_point(vertex)?;
        let mut rails = [None, None];
        let mut other_edge = None;
        for edge in incident.into_iter().filter(|e| *e != base_edge) {
            let Some([a, b]) = two_distinct_faces(&brep.edge_faces(edge)?) else {
                return Ok(None);
            };
            let (land, round) = match (lands.contains(&a), lands.contains(&b)) {
                (true, false) => (a, b),
                (false, true) => (b, a),
                (false, false) if other_edge.is_none() => {
                    other_edge = Some([a, b]);
                    continue;
                }
                _ => return Ok(None),
            };
            let mut matched = None;
            for eu in brep.edge_edgeuses(edge)? {
                let Some(off) = executive.offset_edgeuse(eu) else {
                    continue;
                };
                if brep.edgeuse_face(eu)? != Some(land) {
                    continue;
                }
                let Some(radial) = brep.edgeuse_radial(eu)? else {
                    continue;
                };
                if brep.edgeuse_face(radial)? != Some(round) {
                    continue;
                }
                let Some((true, old, new)) = Self::shifted_thread_rail(
                    brep,
                    edge,
                    [eu, radial],
                    [Some(off), executive.offset_edgeuse(radial)],
                )?
                else {
                    continue;
                };
                matched = old.moved_generator_end(&new, base, line.line_vector(), tolerance);
                break;
            }
            let Some(point) = matched else {
                return Ok(None);
            };
            let slot = if land == lands[0] {
                &mut rails[0]
            } else {
                &mut rails[1]
            };
            if slot.replace((round, point)).is_some() {
                return Ok(None);
            }
        }
        let Some(point) = common_round_contact(rails, other_edge, tolerance) else {
            return Ok(None);
        };
        Self::project_thread_endpoint(k, brep, curve, point, tolerance, tolerance / 4.0)
    }

    /// The faces at `vertex`, each with the face its offset lies on.
    fn mapped_corner<O: ClassObject + SolutionObject>(
        brep: &impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        vertex: O,
    ) -> Result<Vec<(O, Option<O>)>> {
        let mut faces: Vec<(O, Option<O>)> = Vec::new();
        for edge in brep.vertex_edges(vertex)? {
            for edgeuse in brep.edge_edgeuses(edge)? {
                let Some(face) = brep.edgeuse_face(edgeuse)? else {
                    continue;
                };
                let target = match executive.offset_edgeuse(edgeuse) {
                    Some(target) => brep.edgeuse_face(target)?,
                    None => None,
                };
                match faces.iter_mut().find(|(source, _)| *source == face) {
                    Some((_, mapped @ None)) => *mapped = target,
                    Some(_) => {}
                    None => faces.push((face, target)),
                }
            }
        }
        Ok(faces)
    }

    /// The surfaces of an offset flank, a cylindrical land and a flat or conical end that the
    /// three faces at a corner are mapped to, in that order; `None` for any other corner.
    fn end_supports<O: ClassObject + SolutionObject>(
        brep: &impl OffsetBrep<O>,
        faces: &[(O, Option<O>)],
    ) -> Result<Option<[O; 3]>> {
        let [(_, Some(a)), (_, Some(b)), (_, Some(c))] = faces else {
            return Ok(None);
        };
        let (mut wall, mut land, mut end) = (None, None, None);
        for face in [*a, *b, *c] {
            let Some(id) = brep.face_surface(face)? else {
                return Ok(None);
            };
            let surface = surface_of(brep, id)?;
            let slot = if surface
                .kept_sweep()
                .is_some_and(|sweep| sweep.normal_offset_source().is_some())
            {
                &mut wall
            } else {
                match surface.kind() {
                    SurfaceKind::Cone(cone) if cone.is_cylinder() => &mut land,
                    SurfaceKind::Cone(_) | SurfaceKind::Plane(_) => &mut end,
                    _ => return Ok(None),
                }
            };
            if slot.replace(id).is_some() {
                return Ok(None);
            }
        }
        Ok(match (wall, land, end) {
            (Some(wall), Some(land), Some(end)) => Some([wall, land, end]),
            _ => None,
        })
    }

    /// How far `edge` turns from its end at `from` to its other end; `None` where that cannot
    /// be followed.
    fn edge_turn<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        edge: O,
        from: Point3,
        turning: &Turning,
    ) -> Result<Option<f64>> {
        const STEPS: u32 = 64;
        let Some(curve) = brep.edge_curve(edge)? else {
            return Ok(None);
        };
        let curve = curve_of(brep, curve)?;
        let span = brep.edge_interval(edge)?;
        let first = curve.evaluate_point(k, span.min())?;
        let (mut last, mut turn) = (first, 0.0);
        for i in 1..=STEPS {
            let at = span.evaluate(f64::from(i) / f64::from(STEPS));
            let point = curve.evaluate_point(k, at)?;
            let step = wrapped(turning.azimuth(point) - turning.azimuth(last));
            // (a step this long may be one of another turn)
            if step.abs() > 1.0 {
                return Ok(None);
            }
            turn += step;
            last = point;
        }
        Ok(Some(if first.distance(from) <= last.distance(from) {
            turn
        } else {
            -turn
        }))
    }

    /// Whether the end corner that moves from `vertex` to `corner` stays on the pieces of the
    /// three edges it ends: short of the split at the far end of each, and of the cone's seam.
    /// Past one, the pieces beyond hold the same flank, land and cone, so the corner would lie
    /// on their surfaces and curves, but on another piece's edge. A split keeps its turn on
    /// the flank and its meridian on a land, so it moves by no more than `margin`; an edge's
    /// far end that is itself such an end corner moves with the thread, whose certified order
    /// keeps the two apart.
    #[allow(clippy::too_many_arguments)]
    fn end_corner_keeps_its_pieces<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        vertex: O,
        corner: Point3,
        end: &Surface,
        turning: &Turning,
        margin: f64,
    ) -> Result<bool> {
        let base = brep.vertex_point(vertex)?;
        let Some(travel) = turning.travel(base, corner) else {
            return Ok(false);
        };
        if travel.abs() + margin >= TAU {
            return Ok(false);
        }
        if matches!(end.kind(), SurfaceKind::Cone(_)) {
            let seam = end.evaluate_point(k, end.natural_uv_domain_with_nurb(k)?.min())?;
            let seam = turning.azimuth(seam);
            if !stays_clear_of_seam(turning.azimuth(base), travel, seam, margin) {
                return Ok(false);
            }
        }
        for edge in brep.vertex_edges(vertex)? {
            let Some(other) = brep.edge_other_vertex(edge, vertex)? else {
                return Ok(false);
            };
            let there = Self::mapped_corner(brep, executive, other)?;
            if Self::end_supports(brep, &there)?.is_some() {
                continue;
            }
            let Some(ahead) = Self::edge_turn(k, brep, edge, base, turning)? else {
                return Ok(false);
            };
            if !stops_short_of(travel, ahead, margin) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The corner of an offset flank, a coaxial land and a flat or conical end, taken from
    /// the flank's section ([`thread_cap_corner`]) instead of cutting the edge's whole curve
    /// with the third surface. A helix crosses such an end once, so the corner is the end of
    /// all three edges that meet there. It must stay on those edges' own pieces
    /// ([`Self::end_corner_keeps_its_pieces`]) and lie on this edge's own curve within a
    /// quarter of the tolerance. `None` where any of that is not so: the general cut then
    /// decides.
    pub(super) fn thread_end_corner_parameter<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &mut impl OffsetExecutive<O>,
        vertex: O,
        curve: O,
        tolerance: f64,
    ) -> Result<Option<f64>> {
        let faces = Self::mapped_corner(brep, executive, vertex)?;
        let Some([wall, land, end]) = Self::end_supports(brep, &faces)? else {
            return Ok(None);
        };
        // the distance the flank stood at before
        let mut before = 0.0;
        for (face, _) in &faces {
            if let Some(id) = brep.face_surface(*face)? {
                if let Some(source) = surface_of(brep, id)?
                    .kept_sweep()
                    .and_then(ProceduralSweep::normal_offset_source)
                {
                    before = source.distance;
                }
            }
        }
        // The moved corner can lie past the turns the flank's own support covers.
        let (wall, _) = executive.get_create_extended_surface(k, brep, wall)?;
        let net = surface_of(brep, wall)?;
        let Some(wall) = net.kept_sweep() else {
            return Ok(None);
        };
        let round = surface_of(brep, land)?;
        let (Some(motion), SurfaceKind::Cone(land)) = (wall.screw(), round.kind()) else {
            return Ok(None);
        };
        let end = surface_of(brep, end)?;
        let budget = tolerance / 64.0;
        let cap = match end.kind() {
            SurfaceKind::Plane(plane) => Some(*plane.position()),
            _ => AnalyticSupport::of(end).and_then(|cone| {
                cone_rim(&cone.implicit(), land.canonical().radius, motion, budget)
            }),
        };
        let Some(cap) = cap else {
            return Ok(None);
        };
        let Some((_, near)) =
            super::ignore_soft(thread_cap_corner_at(k, wall, land, &cap, budget))?.flatten()
        else {
            return Ok(None);
        };
        // The three edges lie on the flank's net, so their corner is taken there.
        let Some(corner) = net.offset_screw_corner(near, round, end, budget)? else {
            return Ok(None);
        };
        let (Some(turning), Some(source)) = (Turning::of(motion), wall.normal_offset_source())
        else {
            return Ok(None);
        };
        // A flank's point moved by `d` turns by at most about `d` over its radius: twice that
        // covers a split's own turn.
        let moved = (source.distance - before).abs();
        let margin = (2.0 * moved + tolerance) / land.canonical().radius;
        if !Self::end_corner_keeps_its_pieces(
            k, brep, executive, vertex, corner, end, &turning, margin,
        )? {
            return Ok(None);
        }
        Self::project_thread_endpoint(k, brep, curve, corner, tolerance, tolerance / 4.0)
    }

    /// The cylinder and torus are tangent on their outer rail. Use the rail's
    /// perpendicular plane to isolate the screw corner, then prove the
    /// resulting point belongs to the actual edge curve.
    pub(super) fn thread_round_end_parameter<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &mut impl OffsetBrep<O>,
        executive: &impl OffsetExecutive<O>,
        base_edge: O,
        vertex: O,
        curve: O,
        tolerance: f64,
    ) -> Result<ThreadCornerEnd> {
        if let Some(root) =
            Self::terminal_meridian_end(k, brep, executive, base_edge, vertex, curve, tolerance)?
        {
            return Ok(ThreadCornerEnd::Parameter(root));
        }
        let faces = Self::mapped_corner(brep, executive, vertex)?;
        let [(a, Some(x)), (b, Some(y)), (c, Some(z))] = faces.as_slice() else {
            return Ok(ThreadCornerEnd::Ordinary);
        };
        let surface = |face| -> Result<_> {
            brep.face_surface(face)?
                .map(|s| surface_of(brep, s))
                .transpose()
        };
        let (Some(a), Some(b), Some(c), Some(x), Some(y), Some(z)) = (
            surface(*a)?,
            surface(*b)?,
            surface(*c)?,
            surface(*x)?,
            surface(*y)?,
            surface(*z)?,
        ) else {
            return Ok(ThreadCornerEnd::Ordinary);
        };
        let Some(old) = round_rail([a, b, c], tolerance)? else {
            return Ok(ThreadCornerEnd::Ordinary);
        };
        let Some(new) = round_rail([x, y, z], tolerance)? else {
            return Ok(ThreadCornerEnd::Ordinary);
        };
        let axis = old.motion.axis();
        let base = brep.vertex_point(vertex)?;
        let q = base - old.center;
        let height = q.dot(axis);
        if old.motion != new.motion
            || height.abs() > tolerance
            || ((q - axis * height).length() - old.radius).abs() > tolerance
        {
            return Ok(ThreadCornerEnd::Ordinary);
        }
        let Some(wall) = [x, y, z].into_iter().find_map(|surface| {
            surface
                .kept_sweep()
                .filter(|wall| wall.normal_offset_source().is_some())
        }) else {
            return Ok(ThreadCornerEnd::Ordinary);
        };
        let radial = if axis.x == 0.0 { Vec3::X } else { Vec3::Y };
        let plane = Axis2Placement::new(new.center, radial, axis.cross(radial));
        let Some(corner) = super::ignore_soft(thread_cap_corner(
            k,
            wall,
            new.cylinder,
            &plane,
            tolerance / 16.0,
        ))?
        .flatten() else {
            return Ok(ThreadCornerEnd::Ordinary);
        };
        let offset = corner - new.center;
        let radial = offset - axis * offset.dot(axis);
        if (corner - base).dot(axis).abs() >= old.motion.pitch().abs() * 0.5 || radial.dot(q) <= 0.0
        {
            return Ok(ThreadCornerEnd::Ordinary);
        }
        let root =
            Self::project_thread_endpoint(k, brep, curve, corner, tolerance, tolerance / 4.0)?;
        Ok(root.map_or(
            ThreadCornerEnd::BranchMissesCorner,
            ThreadCornerEnd::Parameter,
        ))
    }

    /// The constructed point must have one passage on the actual intersection
    /// curve. Repeated reports of one parameter do not represent another passage.
    pub(super) fn project_thread_endpoint<O: ClassObject + SolutionObject>(
        k: &Kernel,
        brep: &impl OffsetBrep<O>,
        curve: O,
        point: Point3,
        tolerance: f64,
        distance_limit: f64,
    ) -> Result<Option<f64>> {
        let roots = Self::point_solve(
            k,
            brep,
            curve,
            SolverOperation::Minimize,
            point,
            tolerance,
            None,
            SolutionRequested::All,
        )?;
        unique_thread_projection(k, curve_of(brep, curve)?, &roots, point, distance_limit)
    }
}

fn unique_thread_projection<O: SolutionObject>(
    k: &Kernel,
    curve: &super::Curve,
    roots: &super::SolutionArray<O>,
    point: Point3,
    distance_limit: f64,
) -> Result<Option<f64>> {
    let mut closest: Option<(f64, f64)> = None;
    for solution in roots.as_slice() {
        let t = solution.start.param(0)?;
        let gap = curve.evaluate_point(k, t)?.distance(point);
        if gap > distance_limit {
            continue;
        }
        if solution.solution_type == SolutionType::RangeOfValues {
            return Ok(None);
        }
        if let Some((prior, _)) = closest {
            let parameter_tol = 64.0 * f64::EPSILON * (1.0 + prior.abs().max(t.abs()));
            if (prior - t).abs() > parameter_tol {
                return Ok(None);
            }
        }
        if closest.is_none_or(|(_, prior_gap)| gap < prior_gap) {
            closest = Some((t, gap));
        }
    }
    Ok(closest.map(|(t, _)| t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_shifted_tangent_circle_reserves_half_the_endpoint_zone() {
        let zone = 1.0 / 1024.0;
        let edge_at: f64 = 3.0 * zone / 8.0;
        assert_eq!(
            rail_lift_tolerance(edge_at.next_down(), Some(zone)),
            edge_at.next_down() / 3.0
        );
        assert_eq!(rail_lift_tolerance(edge_at, Some(zone)), zone / 8.0);
        assert_eq!(
            rail_lift_tolerance(edge_at.next_up(), Some(zone)),
            zone / 8.0
        );
    }

    #[test]
    fn an_ordinary_edge_keeps_its_own_lift_tolerance() {
        let body_zone = 1e-5;
        let reconstructed_edge_zone = 4.0 * body_zone;
        let ordinary = rail_lift_tolerance(reconstructed_edge_zone, None);
        let shifted = rail_lift_tolerance(reconstructed_edge_zone, Some(body_zone));
        assert_eq!(ordinary, reconstructed_edge_zone / 3.0);
        assert!(ordinary > body_zone / 4.0);
        assert_eq!(shifted, body_zone / 8.0);
    }

    #[test]
    fn split_land_needs_two_distinct_faces_and_two_independent_contacts() {
        let p = Vec3::new(1.0, 2.0, 3.0);
        let a = Some((10, p));
        let b = Some((20, p));
        let both = Some([20, 10]);
        assert_eq!(two_distinct_faces(&[8]), None); // same face on both sides of a periodic seam
        assert_eq!(two_distinct_faces(&[8, 8]), None);
        assert_eq!(two_distinct_faces(&[8, 9, 10]), None); // a foreign radial use
        assert_eq!(two_distinct_faces(&[8, 9]), Some([8, 9]));
        assert_eq!(common_round_contact([a, b], both, 2e-5), Some(p));
        assert_eq!(common_round_contact([a, None], both, 2e-5), None);
        assert_eq!(common_round_contact([None, b], both, 2e-5), None);
        assert_eq!(common_round_contact([a, a], both, 2e-5), None);
        assert_eq!(common_round_contact([a, b], Some([10, 30]), 2e-5), None);
        assert_eq!(
            common_round_contact([a, Some((20, p + Vec3::Y * 0.001))], both, 2e-5),
            None
        );
    }

    #[test]
    fn the_source_generator_end_must_be_inside_the_quarter_zone() {
        // Binary-exact coordinates distinguish contact and either adjacent float.
        let old = TangentCircle {
            center: Vec3::ZERO,
            axis: Vec3::Y,
            radius: Ivl::from(4.),
        };
        let new = TangentCircle {
            center: Vec3::Y * 0.25,
            axis: Vec3::Y,
            radius: Ivl::from(5.),
        };
        let tolerance = 1.0 / 1024.0;
        let h: f64 = tolerance / 4.;
        for (height, allowed) in [(h.next_down(), true), (h, true), (h.next_up(), false)] {
            assert_eq!(
                old.moved_generator_end(&new, Vec3::new(4., height, 0.), Vec3::Y, tolerance)
                    .is_some(),
                allowed
            );
        }
        // The radius check encloses floating point subtraction. Exactly on the
        // zone boundary its outward-rounded interval can reach beyond it.
        let at = 4.0 + h;
        for (radius, allowed) in [(at.next_down(), true), (at, false), (at.next_up(), false)] {
            assert_eq!(
                old.moved_generator_end(&new, Vec3::X * radius, Vec3::Y, tolerance)
                    .is_some(),
                allowed
            );
        }
    }

    #[test]
    fn a_coaxial_cone_is_a_flat_end_at_its_land() {
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 1.5, None).unwrap();
        // a chamfer r = 5 - (z - 1), narrowing upwards
        let cone = |origin| Implicit::Cone {
            origin,
            axis: Vec3::Z,
            radius: 5.0,
            tan_angle: -1.0,
        };
        let rim = cone_rim(&cone(Vec3::Z), 4.25, &motion, 1e-7).unwrap();
        assert_eq!(rim.origin(), Vec3::new(0.0, 0.0, 1.75));
        assert_eq!(rim.z_axis().cross(Vec3::Z), Vec3::ZERO);
        // 1e-8 beside the axis moves a helix's end by about 18 times that
        let beside = cone(Vec3::new(1e-8, 0.0, 1.0));
        assert!(cone_rim(&beside, 4.25, &motion, 1e-7).is_none());
        assert!(cone_rim(&beside, 4.25, &motion, 2e-7).is_some());
        // a cylinder has no rim, and a tilted cone no flat one
        let mut other = cone(Vec3::Z);
        if let Implicit::Cone { tan_angle, .. } = &mut other {
            *tan_angle = 0.0;
        }
        assert!(cone_rim(&other, 4.25, &motion, 1e-7).is_none());
        // a tilt of a rounding is allowed for, a real one refused
        for (tilt, flat) in [(1.8e-16, true), (1e-7, false)] {
            if let Implicit::Cone {
                tan_angle, axis, ..
            } = &mut other
            {
                *tan_angle = -1.0;
                *axis = Vec3::new(tilt, 0.0, 1.0);
            }
            assert_eq!(cone_rim(&other, 4.25, &motion, 1e-7).is_some(), flat);
        }
    }

    #[test]
    fn a_rim_square_to_any_axis_and_its_frame_are_right_handed() {
        for axis in [Vec3::X, Vec3::Y, Vec3::Z, -Vec3::Z] {
            let [x, y] = square_to(axis).unwrap();
            assert_eq!(x.dot(axis), 0.0);
            assert_eq!(x.cross(y), axis);
        }
        let axis = Vec3::new(1.0, 2.0, 2.0) * (1.0 / 3.0);
        let motion = ScrewMotion::new(Vec3::ZERO, axis, 1.5, None).unwrap();
        let cone = Implicit::Cone {
            origin: Vec3::ZERO,
            axis: motion.axis(),
            radius: 5.0,
            tan_angle: -1.0,
        };
        let rim = cone_rim(&cone, 4.0, &motion, 1e-7).unwrap();
        assert!(rim.z_axis().distance(axis) <= 1e-14);
        assert!(rim.x_axis().dot(axis).abs() <= 1e-14);
        assert!(rim.origin().distance(axis) <= 1e-14);
    }

    #[test]
    fn an_end_corner_is_followed_over_more_than_half_a_turn() {
        for pitch in [1.5, -1.5] {
            let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, pitch, None).unwrap();
            let turning = Turning::of(&motion).unwrap();
            let on_helix = |angle: f64, lifted: f64| {
                let [x, y] = turning.frame;
                (x * det::cos(angle) + y * det::sin(angle)) * 5.0
                    + Vec3::Z * (pitch * angle / TAU + lifted)
            };
            // the flank's own move lifts the helix by a fifth of a turn's rise
            for turn in [-4.0, -1.0, 0.0, 2.0, 4.0] {
                let travel = turning
                    .travel(on_helix(1.0, 0.0), on_helix(1.0 + turn, 0.3))
                    .unwrap();
                assert!((travel - turn).abs() <= 1e-12, "{travel} is not {turn}");
            }
            // half a turn's rise leaves the turn in doubt
            assert!(turning
                .travel(on_helix(1.0, 0.0), on_helix(1.0, 0.74))
                .is_none());
        }
    }

    #[test]
    fn an_end_corner_stops_short_of_a_split_ahead_and_of_a_seam_either_side() {
        // a split 2 radians ahead, either way round
        for side in [1.0, -1.0] {
            assert!(stops_short_of(side * 1.8, side * 2.0, 0.1));
            assert!(!stops_short_of(side * 1.95, side * 2.0, 0.1));
            assert!(!stops_short_of(side * 3.0, side * 2.0, 0.1));
            // moving away from it is never held up
            assert!(stops_short_of(-side * 5.0, side * 2.0, 0.1));
        }
        // from azimuth 3 a seam at -3 is 0.28 ahead, across the half turn
        assert!(stays_clear_of_seam(3.0, 0.2, -3.0, 0.01));
        assert!(!stays_clear_of_seam(3.0, 0.3, -3.0, 0.01));
        assert!(stays_clear_of_seam(3.0, -5.9, -3.0, 0.01));
        assert!(!stays_clear_of_seam(3.0, -6.0, -3.0, 0.01));
        assert!(!stays_clear_of_seam(-3.0, 0.0, -3.0, 0.01));
    }

    #[test]
    fn two_separate_passages_of_the_same_physical_corner_have_no_projection() {
        use crate::curve::curve::p1::GlobalPointSolveOptions;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::surface::surface::p4::NoObject;
        let k = Kernel::default();
        // Two diagonal segments pass through the origin at different parameters.
        let points =
            [(-1., -1.), (1., 1.), (-1., 1.), (1., -1.)].map(|(x, y)| CPoint::new(x, y, 0., NOW));
        let curve = super::super::Curve::from(
            BSplineCurve::from_data(3, 3, 5, 1, &points, &[0., 0., 1., 2., 3., 3.]).unwrap(),
        );
        let measure = |point| {
            let roots: super::super::SolutionArray<NoObject> = curve
                .global_point_solve(
                    &k,
                    &curve.natural_interval(),
                    SolverOperation::Minimize,
                    point,
                    1e-8,
                    SolutionRequested::All,
                    &GlobalPointSolveOptions::default(),
                )
                .unwrap();
            if point == Vec3::ZERO {
                let matches = |expected: f64| {
                    roots.as_slice().iter().any(|root| {
                        let t = root.start.param(0).unwrap();
                        (t - expected).abs() <= 1e-8
                            && curve.evaluate_point(&k, t).unwrap().distance(point) <= 1e-7
                    })
                };
                assert!(matches(0.5) && matches(2.5));
            }
            unique_thread_projection(&k, &curve, &roots, point, 1e-7).unwrap()
        };
        assert!(measure(Vec3::new(-0.5, -0.5, 0.)).is_some());
        assert_eq!(measure(Vec3::ZERO), None);
        assert_eq!(measure(Vec3::Z), None);
    }

    #[test]
    fn a_split_generator_uses_the_shifted_tangent_circle_on_its_own_meridian() {
        let old = TangentCircle {
            center: Vec3::new(1.0, 33.0, -50.0),
            axis: Vec3::Y,
            radius: Ivl::from(5.0),
        };
        let moved = TangentCircle {
            center: Vec3::new(1.0, 32.95, -50.0),
            axis: -Vec3::Y,
            radius: Ivl::from(5.05),
        };
        let point = Vec3::new(1.0, 33.0, -55.0);
        let expected = Vec3::new(1.0, 32.95, -55.05);
        assert_eq!(
            old.moved_generator_end(&moved, point, Vec3::Y, 2e-5),
            Some(expected)
        );
        assert_eq!(
            old.moved_generator_end(&moved, point, -Vec3::Y, 2e-5),
            Some(expected)
        );
        assert_eq!(
            old.moved_generator_end(&moved, point + Vec3::Y * 0.005, Vec3::Y, 2e-5),
            None
        );
        assert_eq!(
            old.moved_generator_end(&moved, point + Vec3::Z * 0.005, Vec3::Y, 2e-5),
            None
        );
        assert_eq!(old.moved_generator_end(&moved, point, Vec3::Z, 2e-5), None);
        assert_eq!(
            old.moved_generator_end(&moved, point, Vec3::ZERO, 2e-5),
            None
        );
    }

    #[test]
    fn only_a_common_circle_translated_along_the_axis_uses_the_round_trim() {
        let k = Kernel::default();
        let tolerance = 2e-5;
        let original = TangentCircle {
            center: Vec3::ZERO,
            axis: Vec3::Z,
            radius: Ivl::from(5.0),
        };
        let moved = TangentCircle {
            center: Vec3::Z * 0.2,
            axis: Vec3::Z,
            radius: Ivl::from(4.8),
        };
        let circle = |center, radius| {
            let frame = Axis2Placement::new(center, Vec3::X, Vec3::Y);
            Ellipse::create_canonical_circle(&k, &frame, radius, None, None).unwrap()
        };
        let arc = circle(Vec3::ZERO, 5.0);
        assert!(original.supplies_shifted_rail(&moved, &arc, tolerance));
        assert!(!original.supplies_shifted_rail(&original, &arc, tolerance));
        assert!(!original.supplies_shifted_rail(&moved, &circle(Vec3::ZERO, 4.9), tolerance));
        assert!(!original.supplies_shifted_rail(&moved, &circle(Vec3::Z * 0.1, 5.0), tolerance));
        let transverse = TangentCircle {
            center: Vec3::new(0.1, 0.0, 0.2),
            ..moved
        };
        assert!(!original.supplies_shifted_rail(&transverse, &arc, tolerance));
    }
}
