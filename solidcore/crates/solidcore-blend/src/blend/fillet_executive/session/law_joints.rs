//! Where two variable rounds meet with their radius turning at the joint, the round there as
//! the union of its balls, as at a corner of a radius law inside one edge (not upstream).
//!
//! Two blended edges that continue each other end their rounds on one shared section (the
//! blend corner's Join). A variable round ends on the touch circle its ball has there, tilted
//! along the edge by the radius's slope, so where the slope differs on the two sides (a law
//! that peaks or dips at the joint of a closed rim's edges) the two rounds end on two circles
//! of one ball, through the same two rail points, and one section can lie on neither. The
//! merge covers the gap with the edge's tolerance; past what a valid edge may have, the body
//! is refused.
//!
//! Such a joint is a law corner between two edges' rounds instead of inside one, and is built
//! as one ([`FilletSession::build_corners_between`]): where the radius dips the ball's own
//! sphere fills the zone between the circles, where it peaks the rounds end on their crossing.
//! Only a joint whose gap no valid edge covers is built so; every other is left as the merge
//! made it. A joint that cannot be built is left so too, for the result's check to read.

use super::law_corners::{defect, edge_ends, face_edges, same_procedural_blend};
use super::{FilletSession, SolverObject};
use crate::blend::law_corners::{LawCorner, LawCornerKind, LawCornerPieces};
use crate::error::{Result, SM_ERR};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_surface_n_lib::p2::EvaluateFlags;
use crate::nurbs::knots::Side;
use crate::surface::surface::Surface;
use crate::topology::brep::p1::{edges as brep_edges, faces as brep_faces};
use crate::topology::brep::p3;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{get_or_create_uv_trim_curve, within_edge_tolerance_limit};
use crate::topology::face::p1::calculate_uv_domain_from_uv_trim_curves;
use crate::topology::face::p2::surface as face_surface;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId};

/// The Newton steps that take a trim's end onto its rail point: the trim is within the edge's
/// tolerance of it already, and each step squares what is left.
const RAIL_STEPS: usize = 4;

/// A joint of two variable rounds: its rail points, and the tolerance the rounds were skinned
/// within.
#[derive(Debug, Clone, Copy)]
pub(super) struct RoundJoint {
    rails: (Point3, Point3),
    tolerance: f64,
}

/// One round's side of a joint.
struct JointSide {
    /// The round's surface, ended on its touch circle at the joint.
    piece: Surface,
    /// The u of that circle on `piece`.
    u: f64,
    /// The circle's middle.
    middle: Point3,
    /// The direction off the round's end there.
    off: Vec3,
    /// The unit normal at each rail point.
    normals: [Vec3; 2],
}

impl FilletSession<'_> {
    /// Notes the surfaces of the variable rounds whose laws are joined
    /// ([`FilletLaw::joined`](crate::blend::fillet_standard_solver::p1::FilletLaw)), as the
    /// merge copies them into the target.
    ///
    /// # Errors
    /// Those of the geometries' surfaces.
    pub(super) fn note_variable_rounds(&mut self) -> Result<()> {
        let mut noted = Vec::new();
        for solver in self.objects.solvers.iter().flatten() {
            let SolverObject::VariableRadius(vr) = solver else {
                continue;
            };
            if !vr.fillet_law().joined {
                continue;
            }
            let base = &vr.curve_based.solver;
            for geom in base.fillet_geoms() {
                if let Some(surface) = self.objects.fillet_surface(geom)? {
                    noted.push((surface.clone(), base.approx_tol_3d));
                }
            }
        }
        self.objects.variable_rounds = noted;
        Ok(())
    }

    /// The joints of the noted variable rounds in the target, before their faces are split at
    /// the law's corners: each edge two of their faces share. Empties the noted list.
    ///
    /// # Errors
    /// Those of the surface equality and of the topology queries.
    pub(super) fn joints_of_variable_rounds(&mut self, k: &Kernel) -> Result<Vec<RoundJoint>> {
        let noted = std::mem::take(&mut self.objects.variable_rounds);
        if noted.len() < 2 {
            return Ok(Vec::new());
        }
        let target = &*self.objects.target;
        let mut rounds: Vec<(FaceId, f64)> = Vec::new();
        for face in brep_faces(target, None)? {
            let Some(surface) = face_surface(target, face)? else {
                continue;
            };
            for (round, tolerance) in &noted {
                if same_surface(k, round, surface)? {
                    rounds.push((face, *tolerance));
                    break;
                }
            }
        }
        let mut seen: Vec<EdgeId> = Vec::new();
        let mut joints = Vec::new();
        for &(face, tolerance) in &rounds {
            for e in face_edges(target, face)? {
                let other = edge::faces(target, e, None)?
                    .into_iter()
                    .find(|f| *f != face)
                    .and_then(|f| rounds.iter().find(|(g, _)| *g == f));
                if let (Some(&(_, theirs)), false) = (other, seen.contains(&e)) {
                    seen.push(e);
                    joints.push(RoundJoint {
                        rails: edge_ends(target, e)?,
                        tolerance: tolerance.max(theirs),
                    });
                }
            }
        }
        Ok(joints)
    }

    /// (not upstream) Why the first joint of two variable rounds this session was to build
    /// was left as the merge made it, with the distance measured where there is one.
    #[must_use]
    pub fn unbuilt_law_joint(&self) -> Option<&str> {
        self.objects.unbuilt_law_joint.as_deref()
    }

    /// Builds each of `joints` whose two rounds end too far apart for one edge. Where one
    /// cannot be built, the target is put back as it was before them.
    ///
    /// # Errors
    /// Cancellation (and a spent work budget); the target's snapshot.
    pub(super) fn build_law_joints(&mut self, k: &mut Kernel, joints: &[RoundJoint]) -> Result<()> {
        if joints.is_empty() {
            return Ok(());
        }
        crate::profile::profile_scope!(k, "blend::session::build_law_joints");
        let saved = self.objects.target.snapshot()?;
        let records = self.objects.notification_records.clone();
        let attributes = self.objects.attributes.clone();
        // (the new curves are named by the session's identity and rebound to the target's
        // naming, with the target's editing on, as `cut_end_ribs_at_knees` does)
        let recorded = self.objects.target.geometry_owner_keys().clone();
        let editing = self.objects.target.editing_enabled();
        self.objects.target.set_editing_enabled(true);
        let mut result = Ok(());
        let mut unbuilt = None;
        for joint in joints {
            match self.build_law_joint(k, joint) {
                Ok(why) => unbuilt = unbuilt.or(why),
                Err(e) => {
                    result = Err(e);
                    break;
                }
            }
        }
        self.objects.target.set_editing_enabled(editing);
        let naming = self.objects.target.naming();
        let serial = self.objects.target_serial;
        let session_owner = |e| p3::topology_ref(serial, e);
        let restored =
            super::piecewise::normalize_session_owners(self.objects.target, session_owner, |e| {
                super::piecewise::naming_owner(naming, recorded.get(&e).copied(), e)
                    .unwrap_or_else(|| session_owner(e))
            });
        match result.and(restored) {
            Err(e) if !e.is_cancelled() => {
                self.objects.target.restore(saved);
                self.objects.notification_records = records;
                self.objects.attributes = attributes;
                self.objects.unbuilt_law_joint = Some(format!("building it failed: {e}"));
                Ok(())
            }
            result => {
                self.objects.unbuilt_law_joint = unbuilt;
                result
            }
        }
    }

    /// Builds one joint as a law corner between its two rounds, where no valid edge covers the
    /// distance between their touch circles. `Some` says why a joint it was to build was left
    /// as the merge made it.
    ///
    /// # Errors
    /// Those of the evaluations and of [`Self::build_corners_between`].
    fn build_law_joint(&mut self, k: &mut Kernel, joint: &RoundJoint) -> Result<Option<String>> {
        let target = &mut *self.objects.target;
        let Some((shared, faces)) = joint_edge(target, joint)? else {
            return Ok(Some(
                "no edge two faces share runs between its rail points".to_owned(),
            ));
        };
        let before = match side_of(k, target, faces[0], shared, joint)? {
            Ok(side) => side,
            Err(why) => return Ok(Some(format!("on its first round, {why}"))),
        };
        let after = match side_of(k, target, faces[1], shared, joint)? {
            Ok(side) => side,
            Err(why) => return Ok(Some(format!("on its second round, {why}"))),
        };
        // the circles' middles are where they are farthest apart, and the merge's edge between
        // them has twice its distance from its faces as its tolerance
        let gap = after.middle - before.middle;
        let covered = |b: &Brep, tolerance: f64| within_edge_tolerance_limit(b, tolerance);
        if gap.length() <= joint.tolerance
            || (covered(target, 2.0 * gap.length())
                && covered(target, edge::tolerance(target, shared)?))
        {
            return Ok(None);
        }
        let Some((centre, radius)) = ball_through(joint.rails, before.normals) else {
            return Ok(Some(
                "no ball touches both rounds at its rail points".to_owned(),
            ));
        };
        let ahead = gap.dot(before.off);
        let kind = if ahead > joint.tolerance {
            LawCornerKind::Dip
        } else if ahead < -joint.tolerance {
            LawCornerKind::Peak
        } else {
            return Ok(Some(format!(
                "its circles are {:e} apart but {ahead:e} along the first round, within {:e}",
                gap.length(),
                joint.tolerance
            )));
        };

        // the edge's tolerance covered the gap, and its vertices took it: both are back to
        // what their other edges need, as the circles run between the rail points themselves
        let tolerance = joint.tolerance.max(target.tolerance());
        edge::set_tolerance(target, shared, tolerance, false, false)?;
        let (start, end) = edge::start_end_vertices(target, shared)?;
        for v in [start, end].into_iter().flatten() {
            let mut needed = tolerance;
            for e in vertex::edges(target, v, None)? {
                needed = needed.max(edge::tolerance(target, e)?);
            }
            vertex::set_tolerance(target, v, needed, false, false)?;
        }

        // the two faces' surfaces, to find the faces again once they are unstitched
        let mut surfaces = Vec::new();
        for face in faces {
            surfaces.push(
                face_surface(target, face)?
                    .cloned()
                    .ok_or_else(no_surface)?,
            );
        }
        let ends = [[before.u, after.u]];
        let kept = LawCornerPieces {
            pieces: vec![before.piece, after.piece],
            corners: vec![LawCorner {
                kind,
                centre,
                radius,
            }],
            tol_3d: joint.tolerance,
            ..LawCornerPieces::default()
        };
        self.build_corners_between(k, &faces, &kept, &ends, |k, b, made| {
            let mut of = Vec::new();
            for surface in &surfaces {
                let mut found = None;
                for &f in &made {
                    if let Some(s) = face_surface(b, f)? {
                        if same_surface(k, surface, s)? {
                            found = Some(f);
                            break;
                        }
                    }
                }
                of.push(found.ok_or_else(no_surface)?);
            }
            Ok(of)
        })?;
        Ok(None)
    }
}

/// A face of a joint without the surface it was found by.
fn no_surface() -> crate::error::SolidError {
    defect(
        "a round's face at a joint has no surface, or is not found again once unstitched: the \
         unstitch copies each face with its surface",
        SM_ERR,
    )
}

/// Whether `a` and `b` are one surface, blends by their definitions included.
fn same_surface(k: &Kernel, a: &Surface, b: &Surface) -> Result<bool> {
    Ok(a.approx_eq(k, b)? || same_procedural_blend(k, a, b)?)
}

/// The edge between `joint`'s rail points that two faces share, with the two faces; `None`
/// where the target has none any more.
fn joint_edge(b: &Brep, joint: &RoundJoint) -> Result<Option<(EdgeId, [FaceId; 2])>> {
    let (p, q) = joint.rails;
    let near = |a: Point3, b: Point3| a.closer_than(joint.tolerance, b);
    for e in brep_edges(b, None)? {
        let (Some(start), Some(end)) = edge::start_end_vertices(b, e)? else {
            continue;
        };
        let (s, t) = (vertex::point(b, start)?, vertex::point(b, end)?);
        if !((near(s, p) && near(t, q)) || (near(s, q) && near(t, p))) {
            continue;
        }
        if let [first, second] = *edge::faces(b, e, None)?.as_slice() {
            return Ok(Some((e, [first, second])));
        }
    }
    Ok(None)
}

/// `face`'s side of the joint at its edge `e`: its surface ended on the section through both
/// rail points. The inner error says why where no one section of the surface runs through both.
fn side_of(
    k: &Kernel,
    b: &mut Brep,
    face: FaceId,
    e: EdgeId,
    joint: &RoundJoint,
) -> Result<std::result::Result<JointSide, String>> {
    let Some(surface) = face_surface(b, face)?.cloned() else {
        return Ok(Err("its face has no surface".to_owned()));
    };
    let mut on_face = None;
    for eu in edge::edgeuses(b, e, None, None)? {
        if eu1::face(b, eu)? == Some(face) {
            on_face = Some(eu);
            break;
        }
    }
    let Some(eu) = on_face else {
        return Ok(Err("its face does not use the edge".to_owned()));
    };
    get_or_create_uv_trim_curve(k, b, eu, false, false, false)?.status?;
    let (Some(trim), _) = eu1::uv_trim_curve(b, eu)? else {
        return Ok(Err("the edge has no trim on its face".to_owned()));
    };
    let interval = trim.natural_interval();
    let ends = [
        trim.evaluate_point(k, interval.min())?,
        trim.evaluate_point(k, interval.max())?,
    ];
    let mut ends = ends.map(|p| Point2::new(p.x, p.y));
    let (p, q) = joint.rails;
    if surface.evaluate_point(k, ends[0])?.distance(p)
        > surface.evaluate_point(k, ends[0])?.distance(q)
    {
        ends.reverse();
    }

    // each end taken along its rail onto the rail point
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    for (uv, rail) in ends.iter_mut().zip([p, q]) {
        for _ in 0..RAIL_STEPS {
            let at = surface.evaluate(k, *uv, 1, 1, EvaluateFlags::default())?;
            let (Some(&point), Some(&along)) = (
                at.first().and_then(|row| row.first()),
                at.get(1).and_then(|row| row.first()),
            ) else {
                return Ok(Err("its surface has no derivative along a rail".to_owned()));
            };
            let speed = along.dot(along);
            if speed <= EFF_ZERO || speed.is_nan() {
                return Ok(Err("its surface stands still along a rail".to_owned()));
            }
            let along_rail = uv.x + (rail - point).dot(along) / speed;
            uv.x = along_rail.max(domain.min().x).min(domain.max().x);
        }
    }
    let u = 0.5 * (ends[0].x + ends[1].x);
    for (uv, rail) in ends.iter_mut().zip([p, q]) {
        uv.x = u;
        if !surface
            .evaluate_point(k, *uv)?
            .closer_than(joint.tolerance, rail)
        {
            let off = surface.evaluate_point(k, *uv)?.distance(rail);
            return Ok(Err(format!(
                "its section at u {u} is {off:e} off a rail point, past {:e}, at v {} of \
                 {} to {}",
                joint.tolerance,
                uv.y,
                domain.min().y,
                domain.max().y
            )));
        }
    }
    let normals = [
        surface.evaluate_normal(k, ends[0], Side::Left, Side::Left)?,
        surface.evaluate_normal(k, ends[1], Side::Left, Side::Left)?,
    ];

    // the side of that section the face lies on
    let middle = calculate_uv_domain_from_uv_trim_curves(k, b, face, true, false, false)?
        .domain
        .mid();
    let ends_here = u > middle.x;
    let mut side = if ends_here {
        Extent2d::from_bounds(domain.min().x, domain.min().y, u, domain.max().y)
    } else {
        Extent2d::from_bounds(u, domain.min().y, domain.max().x, domain.max().y)
    };
    let mut piece = surface;
    if side != domain {
        piece.trim_with_domain(k, &mut side)?;
    }
    let own = piece.natural_uv_domain_with_nurb(k)?;
    let u = if ends_here { own.max().x } else { own.min().x };
    let at = piece.evaluate(
        k,
        Point2::new(u, 0.5 * (own.min().y + own.max().y)),
        1,
        1,
        EvaluateFlags::default(),
    )?;
    let (Some(&middle), Some(&along)) = (
        at.first().and_then(|row| row.first()),
        at.get(1).and_then(|row| row.first()),
    ) else {
        return Ok(Err("its surface has no derivative at its end".to_owned()));
    };
    let length = along.length();
    if length <= EFF_ZERO || length.is_nan() {
        return Ok(Err("its end has no direction off the round".to_owned()));
    }
    let off = along * (if ends_here { 1.0 } else { -1.0 } / length);
    Ok(Ok(JointSide {
        piece,
        u,
        middle,
        off,
        normals,
    }))
}

/// The ball through the two `rails` points with these unit `normals` there: its centre and
/// radius, the mean of what each normal gives. `None` where a normal is square to the line
/// between them, as no ball touches both then.
fn ball_through(rails: (Point3, Point3), normals: [Vec3; 2]) -> Option<(Point3, f64)> {
    let (p, q) = rails;
    let mut centres = [Point3::ZERO; 2];
    for (centre, (at, other, normal)) in centres
        .iter_mut()
        .zip([(p, q, normals[0]), (q, p, normals[1])])
    {
        // |at - r n - other| = r
        let chord = at - other;
        let across = 2.0 * chord.dot(normal);
        if across.abs() <= EFF_ZERO * chord.length() || across.is_nan() {
            return None;
        }
        *centre = at - normal * (chord.dot(chord) / across);
    }
    let centre = centres[0] + (centres[1] - centres[0]) * 0.5;
    let radius = 0.5 * (centre.distance(p) + centre.distance(q));
    (radius > 0.0 && radius.is_finite()).then_some((centre, radius))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A ball of radius 5 at (1, 2, 3) touched at two points a right angle apart: the normals
    /// there, pointing either way, give it back.
    #[test]
    fn the_ball_at_a_joint_is_the_one_its_rail_points_and_normals_give() {
        let centre = Point3::new(1.0, 2.0, 3.0);
        let normals = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.6, 0.8)];
        let rails = (centre + normals[0] * 5.0, centre + normals[1] * 5.0);
        for sign in [1.0, -1.0] {
            let (c, r) = ball_through(rails, normals.map(|n| n * sign)).unwrap();
            assert!(
                c.distance(centre) < 1e-12 && (r - 5.0).abs() < 1e-12,
                "{c:?} {r}"
            );
        }
        // both normals square to the line between the points: no ball
        let flat = [Vec3::new(0.0, 0.0, 1.0); 2];
        assert!(ball_through((Point3::ZERO, Point3::new(1.0, 0.0, 0.0)), flat).is_none());
    }
}
