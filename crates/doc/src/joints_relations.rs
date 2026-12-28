//! Relations: joints that tie only some directions or points of two parts (B parallel to A, B's
//! point on A's plane…), so several of them between one pair of parts build up the placement the
//! way a designer thinks of it: on that face, square to that edge, 40 mm from that end. The
//! solver treats them as joints with more values; a second relation between the same parts closes
//! a loop, and the loop solver meets every relation at once (or reports the one that can't be).
//!
//! A relation is made where the parts are: its values start as the nearest that meet it, so B
//! moves no further than the relation needs.

use super::{Constraint, Joint, JointKind, Snap, component_bodies, component_of, flip_of, least_squares, link_of, occurrence_world, resolve_origin};
use crate::{Document, IDENTITY, Mat, ModelState, mat_inverse, mat_mul};

/// Starting turns tried for each angle value: the nearest values may lie a half turn away.
const TURNS: [f64; 4] = [0.0, std::f64::consts::FRAC_PI_2, std::f64::consts::PI, -std::f64::consts::FRAC_PI_2];

/// Starts tried at most (angle values beyond the first three start at 0).
const MAX_STARTS: usize = 64;

/// The values of joint `j` that move B least from where it is now: B's joint frame as it sits
/// in A's, met as nearly as the joint allows (its origin as near as it can be to where it is,
/// and its axes, each weighed as a point a part's size along it). Used for relations and for
/// typed joints that close a loop. `None` when the origins or finite values can't be found.
pub fn relation_values(doc: &Document, st: &ModelState, j: &Joint) -> Option<Vec<f64>> {
    let world = |occ: u64| if occ == 0 { IDENTITY } else { occurrence_world(doc, occ) };
    let fa = mat_mul(&world(j.a.occurrence), &j.offset_frame_a(resolve_origin(doc, st, &j.a).ok()?));
    let fb = mat_mul(&world(j.b.occurrence), &resolve_origin(doc, st, &j.b).ok()?);
    if j.kind == JointKind::Angle {
        return angle_values(j, &mat_mul(&mat_inverse(&fa)?, &fb));
    }
    // A turn weighs as far as it moves a point B's size away.
    let size = component_of(doc, j.b.part()).map(|c| component_bodies(doc, st, c).iter().map(|b| b.body.size()).fold(0.0, f64::max));
    values_between(j, &fa, &fb, size.unwrap_or(0.0))
}

/// [`relation_values`] for joint frames already found: A's (with its lateral offsets) and B's,
/// both in world coordinates, and B's size, which a turn weighs as. A Combine's placement uses it
/// for the tool's body, which no occurrence holds (#23542).
pub(super) fn values_between(j: &Joint, fa: &Mat, fb: &Mat, size: f64) -> Option<Vec<f64>> {
    // B's joint frame in A's as it is.
    let now = mat_mul(&mat_inverse(fa)?, fb);
    let scale = size.clamp(1.0, 1e5);
    let n = j.kind.dofs().len();
    let angles: Vec<usize> = (0..n).filter(|i| j.kind.is_angle(*i)).collect();
    let mut gaps = |q: &[f64]| -> Option<Vec<f64>> {
        let m: Mat = link_of(j, q);
        let mut out = Vec::with_capacity(12);
        for (k, (row, want)) in m.iter().zip(&now).enumerate() {
            let w = if k == 3 { 1.0 } else { scale };
            out.extend(row.iter().zip(want).take(3).map(|(a, b)| (a - b) * w));
        }
        out.iter().all(|v| v.is_finite()).then_some(out)
    };
    let cost = |r: &[f64]| r.iter().map(|v| v * v).sum::<f64>();
    let bounds = vec![(f64::NEG_INFINITY, f64::INFINITY); n];
    let mut best: Option<(f64, Vec<f64>)> = None;
    let tried = angles.len().min(3);
    for k in 0..TURNS.len().pow(tried as u32).min(MAX_STARTS) {
        let mut q = vec![0.0; n];
        let mut code = k;
        for i in angles.iter().take(tried) {
            if let (Some(slot), Some(t)) = (q.get_mut(*i), TURNS.get(code % TURNS.len())) {
                *slot = *t;
            }
            code /= TURNS.len();
        }
        // Tolerance 0: as near as it gets; `q` keeps the best values reached.
        least_squares(&mut gaps, &mut q, &bounds, 0.0);
        let Some(c) = gaps(&q).map(|r| cost(&r)) else { continue };
        if best.as_ref().is_none_or(|(b, _)| c < *b - 1e-12) {
            best = Some((c, q));
        }
    }
    // Angles within a half turn of 0.
    let mut q = best.map(|(_, mut q)| {
        for i in &angles {
            if let Some(v) = q.get_mut(*i) {
                *v = (*v + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU) - std::f64::consts::PI;
            }
        }
        q
    })?;
    // A mate asked to centre its faces makes them coincident: the two faces meet, so the lateral
    // offsets start at zero and the faces' centres come together, as the Planar joint puts them.
    // Every other rule, and a mate without the option, keeps the part where it is in the plane
    // (#14939).
    if centers_its_faces(j) {
        for (i, name) in j.kind.dofs().iter().enumerate() {
            if matches!(*name, "x" | "y")
                && let Some(v) = q.get_mut(i)
            {
                *v = 0.0;
            }
        }
    }
    Some(q)
}

/// [`relation_values`] of an Angle relation, in closed form, for B's joint frame in A's as it is
/// (`now`): B's origin stays, and B tilts the least it can. Parts that sit square on each other can
/// tilt about any line in the plane, each as near as the others. Comparing solved values let
/// rounding pick one, so a small change of the angle could take the part to a mirrored position
/// (#37133). A Combine's placement keeps [`values_between`]: it is worked out again on every
/// rebuild, so another line there would turn the tool in a saved design.
fn angle_values(j: &Joint, now: &Mat) -> Option<Vec<f64>> {
    let [[xx, xy, xz, _], [yx, yy, yz, _], [zx, zy, zz, _], [x, y, z, _]] = *now;
    // What the joint has before its own values: its offset, and z against A's when mated.
    let [_, _, [_, _, rest, _], [_, _, offset, _]] = flip_of(j);
    let [turn, spin] = cad_geom::frame::tilt_turns([[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]], rest < 0.0, j.angle)?;
    let q = vec![x, y, z - offset, turn, spin];
    q.iter().all(|v| v.is_finite()).then_some(q)
}

/// A mate between two planar faces whose centre-to-centre option is on: the rule then makes the
/// faces coincident, so the faces' centres meet. A datum side has no face centre to meet, so the
/// part keeps its place on the datum.
fn centers_its_faces(j: &Joint) -> bool {
    j.constraint == Some(Constraint::Mate)
        && j.center_faces
        && matches!(j.a.snap, Snap::FaceCenter { .. })
        && matches!(j.b.snap, Snap::FaceCenter { .. })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;
    use crate::joints::{JointKind, JointOrigin, Snap, rot_x, rot_z};
    use cad_geom::det::DetMath;
    use cad_values::Vec3;

    fn joint(kind: JointKind) -> Joint {
        let at = |occurrence| JointOrigin::new(occurrence, Snap::Point { point: Vec3::ZERO, z: None, x: None });
        Joint {
            id: 1,
            name: "R".into(),
            kind,
            a: at(0),
            b: at(1),
            values: Vec::new(),
            limits: Vec::new(),
            flip: false,
            offset: 0.0,
            angle: 0.6,
            suppressed: false,
            exprs: Default::default(),
            offset_xy: [0.0; 2],
            captured: None,
            base_values: None,
            base_exprs: Vec::new(),
            starts_at: None,
            constraint: None,
            center_faces: false,
            dynamics: Vec::new(),
        }
    }

    fn z_of(m: &Mat) -> Vec3 {
        Vec3::new(m[2][0], m[2][1], m[2][2])
    }

    /// Whatever its values, each relation keeps what it ties.
    #[test]
    fn relations_keep_what_they_tie() {
        let q = [13.0, -7.0, 21.0, 0.7, -1.9];
        let at = |kind| {
            let j = joint(kind);
            let n = kind.dofs().len();
            link_of(&j, q.get(..n).unwrap())
        };
        // Parallel: z against A's.
        assert!((z_of(&at(JointKind::Parallel)).z + 1.0).abs() < 1e-12);
        // Perpendicular: z square to A's.
        assert!(z_of(&at(JointKind::Perpendicular)).z.abs() < 1e-12);
        // Angle: 0.6 from mated.
        assert!((z_of(&at(JointKind::Angle)).z + 0.6f64.det_cos()).abs() < 1e-12);
        // Point on plane: the origin on A's plane.
        assert!(at(JointKind::PointOnPlane)[3][2].abs() < 1e-12);
        // Point on line: on A's z axis.
        let m = at(JointKind::PointOnLine);
        assert!(m[3][0].abs() < 1e-12 && m[3][1].abs() < 1e-12);
        // Line on plane: the origin on the plane and z along it.
        let m = at(JointKind::LineOnPlane);
        assert!(m[3][2].abs() < 1e-12 && z_of(&m).z.abs() < 1e-12);
        // Symmetric: B faces the opposite way across the plane, `distance` off it, free in the
        // plane; the test joint's tilt (0.6, as the Angle assertion above) tilts the facing.
        let m = at(JointKind::Symmetric);
        assert!((z_of(&m).z + 0.6f64.det_cos()).abs() < 1e-12, "B's z stays against A's, tilted as the Angle kind tilts");
        assert!((m[3][2] - q[3]).abs() < 1e-12, "B's origin sits `distance` off the reference plane");
        assert!((m[3][0] - q[0]).abs() < 1e-12 && (m[3][1] - q[1]).abs() < 1e-12, "B is free in the plane");
    }

    /// Whether `m`, a placement of B by the Angle relation `j`, is the nearest to `now`: the origin
    /// where it was, and B turned by no more than its z has to turn.
    fn nearest(j: &Joint, m: &Mat, now: &Mat) -> bool {
        let dot = |a: &[f64; 4], b: &[f64; 4]| a.iter().zip(b).take(3).map(|(a, b)| a * b).sum::<f64>();
        // The turn's cosine from the trace of the rotation between the two placements.
        let turned = (m.iter().zip(now).take(3).map(|(a, b)| dot(a, b)).sum::<f64>() - 1.0) / 2.0;
        // z as the relation holds it: the tilt from its rest, against A's z unless flipped.
        let held = j.angle.det_cos() * if j.flip { 1.0 } else { -1.0 };
        let origin = m[3].iter().zip(&now[3]).all(|(a, b)| (a - b).abs() < 1e-9);
        let least = (held.clamp(-1.0, 1.0).det_acos() - now[2][2].clamp(-1.0, 1.0).det_acos()).abs();
        origin && (m[2][2] - held).abs() < 1e-12 && (turned - least.det_cos()).abs() < 1e-6
    }

    /// B leaning any way, by a lot or by almost nothing, goes to the nearest placement that meets
    /// the angle, with and without an offset, and for angles past a half turn or below zero.
    #[test]
    fn an_angle_relation_moves_the_part_the_least_it_can() {
        for flip in [false, true] {
            for tilt in [1e-7, 1e-3, 0.4, 1.5, 3.0, std::f64::consts::PI] {
                for (turn, spin) in [(0.0, 0.0), (0.7, -1.9), (-2.8, 3.0), (std::f64::consts::PI, 0.0)] {
                    let mut fb = mat_mul(&mat_mul(&rot_z(turn), &rot_x(tilt)), &rot_z(spin));
                    fb[3] = [100.0, 30.0, 5.0, 1.0];
                    for deg in [-150, -20, 0, 44, 45, 64, 90, 179, 180, 200, 330] {
                        let mut j = joint(JointKind::Angle);
                        j.flip = flip;
                        j.offset = 4.0;
                        j.angle = f64::from(deg).to_radians();
                        let q = angle_values(&j, &fb).unwrap();
                        assert!(nearest(&j, &link_of(&j, &q), &fb), "flip {flip}, tilt {tilt}, {turn} {spin}, {deg} deg: {q:?}");
                    }
                }
            }
        }
    }

    /// A part whose face is square on the other's can tilt to an angle about any line in the face,
    /// all as near: a small change of the angle must keep to the same one (#37133).
    #[test]
    fn a_small_change_of_an_angle_turns_the_part_a_little() {
        for flip in [false, true] {
            for turned in (0..360).step_by(15) {
                for facing in [false, true] {
                    // B as it is: its face against A's or along it, turned in the plane.
                    let mut fb = rot_z(f64::from(turned).to_radians());
                    if facing {
                        fb = mat_mul(&fb, &rot_x(std::f64::consts::PI));
                    }
                    fb[3] = [100.0, 30.0, 5.0, 1.0];
                    let mut last: Option<Mat> = None;
                    for deg in 1..180 {
                        let mut j = joint(JointKind::Angle);
                        j.flip = flip;
                        j.angle = f64::from(deg).to_radians();
                        let q = angle_values(&j, &fb).unwrap();
                        let m = link_of(&j, &q);
                        assert!(nearest(&j, &m, &fb), "flip {flip}, turned {turned}, facing {facing}, {deg} deg: {q:?}");
                        if let Some(l) = last {
                            // Each axis turns by at most the 1 degree the angle changed by.
                            for (a, b) in m.iter().zip(&l).take(3) {
                                let moved = a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum::<f64>().sqrt();
                                assert!(moved < 0.0176, "flip {flip}, turned {turned}, facing {facing}, {deg} deg: an axis moved {moved}");
                            }
                        }
                        last = Some(m);
                    }
                }
            }
        }
    }
}
