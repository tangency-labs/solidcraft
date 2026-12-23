//! The chart split of a circular thread end can disappear when its rail
//! crosses the old seam. Rechart the selected pieces on the same supports
//! before building the offset so the vanished piece need not be offset.
//! A thread ending on a chamfer's cone has the same trouble with its lands ([`cone_rail`]).

use super::{boxed, dot, subtract, Box3};
use crate::error::{Result, SolidError};
use crate::geom::axis2_placement::Axis2Placement;
use crate::kernel::Kernel;
use crate::math::Vec3;
use crate::surface::procedural_blend::exact::circle_round_torus;
use crate::surface::procedural_sweep::section_order::thread_cap_corner;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::seam_turn::{join_split_ends, turn_seam, turned_by};
use crate::topology::brep::{p1 as brep1, p3 as brep3, p4 as brep4};
use crate::topology::{edge, face, vertex, Brep, EdgeId, FaceId, VertexId};

#[derive(Clone, Copy)]
struct Split {
    edge: EdgeId,
    faces: [FaceId; 2],
    frame: Axis2Placement,
}

pub(in crate::offset) struct SplitRound {
    land: Split,
    round: Split,
    join_rail_ends: bool,
    turn: f64,
}

mod cone_rail;
mod inner_rail;

pub(in crate::offset) enum RoundedSeam {
    Join(SplitRound),
    Turn {
        seam: EdgeId,
        owner: FaceId,
        rounds: Vec<FaceId>,
        frame: Axis2Placement,
    },
    ConeRail(Vec<cone_rail::ConeSeam>),
}

impl RoundedSeam {
    pub(in crate::offset) fn crossed(
        k: &Kernel,
        body: &Brep,
        moved: &[FaceId],
        replacements: &[(FaceId, Surface)],
    ) -> Result<Option<Self>> {
        if let Some(split) = SplitRound::crossed(k, body, moved, replacements)? {
            return Ok(Some(Self::Join(split)));
        }
        if let Some(inner) = inner_rail::crossed(k, body, moved, replacements)? {
            return Ok(Some(inner));
        }
        let seams = cone_rail::crossed(k, body, moved, replacements)?;
        Ok((!seams.is_empty()).then_some(Self::ConeRail(seams)))
    }

    pub(in crate::offset) fn joins_charts(&self) -> bool {
        matches!(self, Self::Join(_))
    }

    pub(in crate::offset) fn rechart(self, k: &mut Kernel, body: &mut Brep) -> Result<bool> {
        match self {
            Self::Join(split) => split.join(k, body).map(|()| true),
            // where the pieces do not join, the offset goes on with the body as it was
            Self::ConeRail(seams) => {
                Ok(crate::error::ignored(cone_rail::join(k, body, &seams))?.unwrap_or(false))
            }
            Self::Turn {
                seam,
                owner,
                rounds,
                frame,
            } => {
                // Classifying a periodic seam may materialize its missing UV trim.
                // Keep it inside the same rollback scope as turning the chart.
                if !edge::is_seam_of_surface(k, body, seam, owner)? {
                    return Ok(false);
                }
                for face in rounds {
                    let turned = turned_by(k, surface(body, face)?, &frame, std::f64::consts::PI)?;
                    turn_seam(k, body, face, turned)?;
                }
                Ok(true)
            }
        }
    }
}

fn surface(body: &Brep, face: FaceId) -> Result<&Surface> {
    body.face(face)?.surface.as_ref().ok_or_else(|| {
        SolidError::invalid_input("offset::rounded_seam", "a joined face has no surface")
    })
}

fn replacement(replacements: &[(FaceId, Surface)], face: FaceId) -> Option<&Surface> {
    replacements
        .iter()
        .find(|(id, _)| *id == face)
        .map(|(_, s)| s)
}

fn seam_generator(body: &Brep, edge: EdgeId, frame: &Axis2Placement) -> Result<bool> {
    use crate::curve::curve::{Curve, CurveKind};
    let Some(CurveKind::Line(line)) = body.edge(edge)?.curve.as_ref().map(Curve::kind) else {
        return Ok(false);
    };
    let line = line.canonical();
    let at = line.point - frame.origin();
    let tolerance = body.tolerance();
    Ok(line.vector.cross(frame.z_axis()) == Vec3::ZERO
        && at.dot(frame.x_axis()) > tolerance
        && at.dot(frame.y_axis()).abs() <= tolerance / 8.0)
}

/// A cut ray is clear of the angular interval between the two rail endpoints
/// if their radial vectors are both behind it, or strictly to the same side.
/// Each half-plane also contains every positive combination of those vectors.
fn clears_ray([old, new]: [Box3; 2], ray: Vec3, side: Vec3, tolerance: f64) -> bool {
    let a = dot(old, boxed(side.to_array()));
    let b = dot(new, boxed(side.to_array()));
    a.lo > tolerance && b.lo > tolerance
        || a.hi < -tolerance && b.hi < -tolerance
        || dot(old, boxed(ray.to_array())).hi < -tolerance
            && dot(new, boxed(ray.to_array())).hi < -tolerance
}

impl SplitRound {
    pub(in crate::offset) fn crossed(
        k: &Kernel,
        body: &Brep,
        moved: &[FaceId],
        replacements: &[(FaceId, Surface)],
    ) -> Result<Option<Self>> {
        for e in brep1::edges(body, None)? {
            let faces = edge::faces(body, e, None)?;
            let &[a, b] = faces.as_slice() else { continue };
            if !moved.contains(&a) || !moved.contains(&b) {
                continue;
            }
            let (SurfaceKind::Cone(first), SurfaceKind::Cone(second)) =
                (surface(body, a)?.kind(), surface(body, b)?.kind())
            else {
                continue;
            };
            if !first.is_cylinder()
                || !second.is_cylinder()
                || first.canonical() != second.canonical()
                || !seam_generator(body, e, first.rev().position())?
            {
                continue;
            }
            let (start, end) = edge::start_end_vertices(body, e)?;
            for v in [start, end].into_iter().flatten() {
                let frame = *first.rev().position();
                let land = Split {
                    edge: e,
                    faces: [a, b],
                    frame,
                };
                if let Some(found) = Self::at_vertex(k, body, moved, replacements, land, v)? {
                    return Ok(Some(found));
                }
            }
        }
        Ok(None)
    }

    fn at_vertex(
        k: &Kernel,
        body: &Brep,
        moved: &[FaceId],
        replacements: &[(FaceId, Surface)],
        land: Split,
        at: VertexId,
    ) -> Result<Option<Self>> {
        let neighbours = vertex::faces(body, at)?;
        let rounds = neighbours
            .into_iter()
            .filter(|f| !land.faces.contains(f))
            .collect::<Vec<_>>();
        let &[a, b] = rounds.as_slice() else {
            return Ok(None);
        };
        if !moved.contains(&a) || !moved.contains(&b) {
            return Ok(None);
        }
        let Some((origin, axis, major, minor)) = circle_round_torus(surface(body, a)?)? else {
            return Ok(None);
        };
        if circle_round_torus(surface(body, b)?)? != Some((origin, axis, major, minor))
            || axis.cross(land.frame.z_axis()) != Vec3::ZERO
        {
            return Ok(None);
        }
        let point = body.vertex(at)?.point;
        let along = (point - origin).dot(axis);
        let radial = point - origin - axis * along;
        let tolerance = body.tolerance();
        if along.abs() > tolerance || (radial.length() - major - minor).abs() > tolerance {
            return Ok(None);
        }
        let radial = radial.unitize()?;
        let normal = axis.cross(radial);
        if let Some((e, turn)) = Self::split_and_turn(
            k,
            body,
            replacements,
            land,
            [a, b],
            at,
            [origin, axis, radial],
        )? {
            let frame = Axis2Placement::new(origin, radial, normal);
            let round = Split {
                edge: e,
                faces: [a, b],
                frame,
            };
            let (SurfaceKind::Cone(before), Some(SurfaceKind::Cone(after))) = (
                surface(body, land.faces[0])?.kind(),
                replacement(replacements, land.faces[0]).map(Surface::kind),
            ) else {
                return Ok(None);
            };
            return Ok(Some(Self {
                land,
                round,
                join_rail_ends: after.canonical().radius < before.canonical().radius,
                turn,
            }));
        }
        Ok(None)
    }

    /// Keep the usual quarter turn when it clears the end of each flank.
    /// Use the opposite meridian only when both distinct rail contacts clear it.
    fn split_and_turn(
        k: &Kernel,
        body: &Brep,
        replacements: &[(FaceId, Surface)],
        land: Split,
        rounds: [FaceId; 2],
        at: VertexId,
        [origin, axis, radial]: [Vec3; 3],
    ) -> Result<Option<(EdgeId, f64)>> {
        let normal = axis.cross(radial);
        let tolerance = body.tolerance();
        let edges = vertex::edges(body, at, None)?;
        let [first_round, second_round] = rounds;
        let mut round_edge = None;
        let mut crossed = false;
        let mut quarter_clear = true;
        let mut opposite_clear = true;
        let mut known_contacts = 0;
        let mut previous_end = None;
        let land_quarter = land.frame.z_axis().cross(radial);
        for edge in edges {
            let faces = edge::faces(body, edge, None)?;
            if faces.len() != 2 {
                continue;
            }
            if faces.contains(&first_round) && faces.contains(&second_round) {
                round_edge = Some(edge);
                continue;
            }
            let Some(&cylinder) = faces.iter().find(|f| land.faces.contains(f)) else {
                continue;
            };
            let Some(&round) = faces.iter().find(|f| rounds.contains(f)) else {
                continue;
            };
            let Some(other) = edge::other_vertex(body, edge, Some(at))? else {
                opposite_clear = false;
                continue;
            };
            let Some(ends) = Self::rail_passage(
                k,
                body,
                replacements,
                [cylinder, round],
                other,
                [origin, axis, radial],
            )?
            else {
                opposite_clear = false;
                continue;
            };
            let [old, new] = ends;
            let a = dot(old, boxed(normal.to_array()));
            let b = dot(new, boxed(normal.to_array()));
            crossed |= dot(old, boxed(radial.to_array())).lo > tolerance
                && dot(new, boxed(radial.to_array())).lo > tolerance
                && (a.hi < -tolerance && b.lo > tolerance || a.lo > tolerance && b.hi < -tolerance);
            quarter_clear &= clears_ray(ends, normal, radial, tolerance)
                && clears_ray(ends, land_quarter, radial, tolerance);
            opposite_clear &= previous_end.replace(other) != Some(other)
                && clears_ray(ends, -radial, normal, tolerance);
            known_contacts += 1;
        }
        let turn = if known_contacts == 2 && !quarter_clear && opposite_clear {
            std::f64::consts::PI
        } else {
            std::f64::consts::FRAC_PI_2
        };
        Ok(round_edge.filter(|_| crossed).map(|edge| (edge, turn)))
    }

    fn rail_passage(
        k: &Kernel,
        body: &Brep,
        replacements: &[(FaceId, Surface)],
        [cylinder, round]: [FaceId; 2],
        other: VertexId,
        [origin, axis, radial]: [Vec3; 3],
    ) -> Result<Option<[Box3; 2]>> {
        let neighbours = vertex::faces(body, other)?;
        let [a, b, c] = neighbours.as_slice() else {
            return Ok(None);
        };
        let Some(screw) = [a, b, c]
            .into_iter()
            .copied()
            .find(|f| *f != cylinder && *f != round)
        else {
            return Ok(None);
        };
        let (Some(wall), Some(cylinder), Some(round)) = (
            replacement(replacements, screw).and_then(|s| s.kept_sweep()),
            replacement(replacements, cylinder),
            replacement(replacements, round),
        ) else {
            return Ok(None);
        };
        let SurfaceKind::Cone(cylinder) = cylinder.kind() else {
            return Ok(None);
        };
        let Some((shifted, _, _, _)) = circle_round_torus(round)? else {
            return Ok(None);
        };
        let normal = axis.cross(radial);
        let plane = Axis2Placement::new(shifted, radial, normal);
        let tolerance = body.tolerance();
        let Some(target) = crate::error::ignored(thread_cap_corner(
            k,
            wall,
            cylinder,
            &plane,
            tolerance / 16.0,
        ))?
        .flatten() else {
            return Ok(None);
        };
        Ok(Some([
            subtract(
                boxed(body.vertex(other)?.point.to_array()),
                boxed(origin.to_array()),
            ),
            subtract(boxed(target.to_array()), boxed(shifted.to_array())),
        ]))
    }

    pub(in crate::offset) fn join(self, k: &mut Kernel, body: &mut Brep) -> Result<()> {
        let (a, b) = edge::start_end_vertices(body, self.round.edge)?;
        let round_ends = [a, b];
        let mut joins = Vec::new();
        for (split, is_land) in [(self.round, false), (self.land, true)] {
            let (start, end) = edge::start_end_vertices(body, split.edge)?;
            let turned = turned_by(k, surface(body, split.faces[0])?, &split.frame, self.turn)?;
            for id in split.faces {
                turn_seam(k, body, id, turned.clone())?;
            }
            let survivor = brep3::edit_brep(k, body, |k, body, scope| {
                let mut env = brep4::DeleteEnv::from_notify(scope.env);
                brep4::delete_edge(k, body, &mut env, split.edge, Some(split.faces[0]))?;
                let survivor = split
                    .faces
                    .into_iter()
                    .find(|f| body.face(*f).is_ok())
                    .ok_or_else(|| {
                        SolidError::invalid_input(
                            "offset::rounded_seam",
                            "the joined face did not survive",
                        )
                    })?;
                face::p1::complete_merged_face_seam(k, body, Some(scope.env), survivor)?;
                face::p1::remove_uv_trim_curves_with_notifications(body, survivor, scope.env)?;
                face::p3::create_uv_trim_curves_notified(
                    k,
                    body,
                    survivor,
                    true,
                    None,
                    Some(scope.env),
                )?;
                Ok(survivor)
            })?;
            joins.push((survivor, [start, end], is_land));
        }
        // Both neighbouring chart splits must be removed before the old seam's
        // corner can become a degree-two vertex on one continuous rail.
        for (face, ends, is_land) in joins {
            // When the land grows, its old meridian can also split the flank
            // beyond the new point of contact. The two former rails then
            // retrace one another. Only join an end away from the round's
            // split; join_split_ends also requires G1 continuation between
            // precisely two distinct edges on the same pair of faces.
            let ends: Vec<_> = ends
                .into_iter()
                .flatten()
                .filter(|v| self.join_rail_ends || (is_land && !round_ends.contains(&Some(*v))))
                .collect();
            if !ends.is_empty() {
                join_split_ends(k, body, face, &ends)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{boxed, clears_ray, Box3, Vec3};
    fn xy(x: f64, y: f64) -> Box3 {
        boxed(Vec3::new(x, y, 0.0).to_array())
    }

    #[test]
    fn one_flank_crosses_the_quarter_ray_but_both_clear_the_opposite_cut() {
        let reach = 1e-4;
        let quarter = Vec3::Y;
        let front = Vec3::X;
        let first = [xy(3.0, 3.0), xy(-2.0, 4.0)];
        let other = [xy(5.0, -0.5), xy(4.0, 3.0)];
        assert!(!clears_ray(first, quarter, front, reach));
        assert!(clears_ray(other, quarter, front, reach));
        assert!(clears_ray(first, -front, quarter, reach));
        assert!(clears_ray(other, -front, quarter, reach));
        assert!(!clears_ray(
            [xy(-5.0, 1.0), xy(-4.0, -2.0)],
            -front,
            quarter,
            reach
        ));
    }

    #[test]
    fn the_cut_needs_clearance_beyond_the_zone_at_both_ends() {
        let tolerance = 0.125;
        let cut = Vec3::Y;
        for x in [tolerance / 2.0, tolerance] {
            assert!(!clears_ray(
                [xy(x, 3.0), xy(2.0, 3.0)],
                cut,
                Vec3::X,
                tolerance
            ));
        }
        assert!(clears_ray(
            [xy(2.0 * tolerance, 3.0), xy(2.0, 3.0)],
            cut,
            Vec3::X,
            tolerance
        ));
        assert!(clears_ray(
            [xy(-5.0, -2.0), xy(5.0, -2.0)],
            cut,
            Vec3::X,
            tolerance
        ));
        assert!(!clears_ray(
            [xy(0.0, 3.0), xy(0.0, 5.0)],
            cut,
            Vec3::X,
            tolerance
        ));
    }
}
