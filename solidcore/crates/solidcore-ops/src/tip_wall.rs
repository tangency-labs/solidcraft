//! The wall behind the point of a pointed hole ([`tip_walls`]): from the tip of a hollow cone (a
//! drill's point) along the cone's axis into the material, to the first boundary of the body
//! there. The boundary is read on the body's trimmed faces, so a face the axis passes beside is
//! never measured on its surface continued past its edge. The wall is the one along the axis: the
//! material may be thinner in another direction.

use crate::affine::direction_cosine;
use crate::measure::{point_bounds_center, point_distance};
use crate::probe::Probe;

/// A cone face of a body with the material outside the cone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HollowCone {
    /// The record face.
    pub face: usize,
    /// The cone's apex.
    pub apex: [f64; 3],
    /// The axis from the apex away from the cone: into the material behind its point.
    pub ahead: [f64; 3],
}

/// What lies behind the tip of a [`HollowCone`] whose face runs to its apex.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TipWall {
    /// The cone's record face; of a cone held in several faces, the first of them.
    pub face: usize,
    /// The tip.
    pub tip: [f64; 3],
    /// The boundary behind it. `None` where the kernel could not establish it: the axis meets no
    /// face, or no material is proved between the tip and the face it meets.
    pub behind: Option<Behind>,
}

/// The first boundary behind a tip ([`TipWall::behind`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Behind {
    /// The record face met.
    pub face: usize,
    /// Where the axis meets it.
    pub point: [f64; 3],
    /// The middle of the wall.
    pub middle: [f64; 3],
    /// The material between the tip and `point` (mm).
    pub thickness: f64,
}

/// The wall behind the tip of each of `cones`, in their order. A cone whose face stops short of
/// its apex (a countersink, a through hole) has no tip and is left out. Faces that share one tip
/// (a cone in two halves) are one hole, and two holes point to point share one wall: the first is
/// kept.
#[must_use]
pub fn tip_walls(p: &mut Probe<'_>, cones: &[HollowCone]) -> Vec<TipWall> {
    let tol = p.zone_tolerance();
    let mut out: Vec<TipWall> = Vec::new();
    let mut ahead: Vec<[f64; 3]> = Vec::new();
    for cone in cones {
        if crate::cancel::is_cancelled() {
            break;
        }
        // a face that could not be asked keeps its tip, as one with an unknown wall
        let (behind, known) = match p.on_face(cone.face, cone.apex, tol) {
            Some(false) => continue,
            Some(true) => (behind(p, cone, tol), true),
            None => (None, false),
        };
        let twin = out.iter().zip(&ahead).any(|(w, a)| {
            let same_tip = near(w.tip, cone.apex, tol) && !opposed(*a, cone.ahead);
            let same_wall = known
                && matches!((w.behind, behind), (Some(there), Some(here))
                    if near(there.point, cone.apex, tol) && near(here.point, w.tip, tol));
            same_tip || same_wall
        });
        if !twin {
            out.push(TipWall {
                face: cone.face,
                tip: cone.apex,
                behind,
            });
            ahead.push(cone.ahead);
        }
    }
    out
}

/// The first face the axis of `cone` meets past its tip, with material proved between the two.
fn behind(p: &mut Probe<'_>, cone: &HollowCone, tol: f64) -> Option<Behind> {
    let hits = p.ray_hits(cone.apex, cone.ahead)?;
    let hit = hits.into_iter().find(|h| h.distance > tol)?;
    // No face crosses the axis between the tip and the first one met, so one point tells for all
    // of the stretch whether it is material.
    let middle = point_bounds_center([cone.apex, hit.point])?;
    if p.classifier().material_at(middle, tol) != Some(true) {
        return None;
    }
    Some(Behind {
        face: hit.face?,
        point: hit.point,
        middle,
        thickness: hit.distance,
    })
}

fn near(a: [f64; 3], b: [f64; 3], tol: f64) -> bool {
    point_distance(a, b).is_ok_and(|d| d.value <= tol)
}

fn opposed(a: [f64; 3], b: [f64; 3]) -> bool {
    direction_cosine(a, b).is_some_and(|c| c < 0.0)
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::disallowed_methods
)] // test
mod tests {
    use super::*;
    use crate::boolean::boolean;
    use crate::{make_box, make_cone, make_cylinder, session, Body, BooleanOp};

    /// The depth of a 118 degree point on a 10 mm drill: 5 / tan 59 degrees, 5 x 0.600860619.
    const POINT: f64 = 3.004_303_095;
    /// The tips below are at 12 + `POINT`.
    const TIP: [f64; 3] = [20.0, 20.0, 12.0 + POINT];
    const UP: [f64; 3] = [0.0, 0.0, 1.0];
    const DOWN: [f64; 3] = [0.0, 0.0, -1.0];

    fn subtract(a: Body, b: Body) -> Body {
        boolean(a, b, BooleanOp::Subtract).unwrap().unwrap()
    }

    /// `b` drilled upward from below at (20, 20): 10 mm across, 12 mm deep, with a 118 degree
    /// point.
    fn drilled(b: Body) -> Body {
        let b = subtract(b, make_cylinder([20.0, 20.0, 0.0], 5.0, 12.0).unwrap());
        subtract(b, make_cone([20.0, 20.0, 12.0], 5.0, 0.0, POINT).unwrap())
    }

    /// A 40 x 40 x 20 plate with a 20 x 20 pocket from above, its corner at (`x`, 10) and its
    /// floor at 16, drilled from below.
    fn plate(x: f64) -> Body {
        session::set_thread_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
            .unwrap();
        let plate = make_box([0.0; 3], [40.0, 40.0, 20.0]).unwrap();
        drilled(subtract(
            plate,
            make_box([x, 10.0, 16.0], [20.0, 20.0, 10.0]).unwrap(),
        ))
    }

    /// The walls behind the tips of the faces of `b` that hold one of `tips`, each a point and
    /// the way ahead of it. Every face is offered as a cone: the cone alone runs to its tip.
    fn walls(b: &Body, tips: &[([f64; 3], [f64; 3])]) -> Vec<TipWall> {
        let (record, order) = b.to_record().unwrap();
        let mut cones = Vec::new();
        for (face, f) in record.faces.iter().enumerate() {
            if matches!(f.surface, solidcore_record::brep::Surface::Cone { .. }) {
                cones.extend(
                    tips.iter()
                        .map(|&(apex, ahead)| HollowCone { face, apex, ahead }),
                );
            }
        }
        assert!(!cones.is_empty(), "the body has a cone");
        b.probe(&order, "tip_wall test", |p| tip_walls(p, &cones))
            .unwrap()
    }

    #[test]
    fn the_wall_behind_a_drill_point_ends_on_the_face_the_axis_meets() {
        // the pocket over the hole: its floor at 16
        // the pocket from x = 26: the axis passes beside it to the plate's top at 20
        for (x, end) in [(10.0, 16.0), (26.0, 20.0)] {
            // offered twice, as the two halves of a cone are: one hole
            let found = walls(&plate(x), &[(TIP, UP), (TIP, UP)]);
            let [wall] = found.as_slice() else {
                panic!("one tip at x = {x}: {found:?}")
            };
            let behind = wall.behind.unwrap();
            assert_eq!(wall.tip, TIP);
            assert!(near(behind.point, [20.0, 20.0, end], 1e-9), "{behind:?}");
            assert!(
                (behind.thickness - (end - TIP[2])).abs() < 1e-8,
                "{behind:?}"
            );
            let middle = [20.0, 20.0, (TIP[2] + end) / 2.0];
            assert!(near(behind.middle, middle, 1e-9), "{behind:?}");
        }
    }

    #[test]
    fn an_axis_that_meets_an_edge_ends_there() {
        // the pocket from x = 20: the axis meets the edge of its floor at 16
        let found = walls(&plate(20.0), &[(TIP, UP)]);
        let behind = found[0].behind.unwrap();
        assert_eq!(found.len(), 1);
        assert!(near(behind.point, [20.0, 20.0, 16.0], 1e-9), "{behind:?}");
    }

    #[test]
    fn holes_point_to_point_share_one_wall() {
        // a plate 32 thick, drilled from both sides: tips at 12 + POINT and 20 - POINT
        let half = drilled(make_box([0.0; 3], [40.0, 40.0, 16.0]).unwrap());
        let other = drilled(make_box([0.0; 3], [40.0, 40.0, 16.0]).unwrap());
        // half a turn about the line y = 20, z = 16
        other
            .transform(&[
                [1.0, 0.0, 0.0, 0.0],
                [0.0, -1.0, 0.0, 0.0],
                [0.0, 0.0, -1.0, 0.0],
                [0.0, 40.0, 32.0, 1.0],
            ])
            .unwrap();
        let both = boolean(half, other, BooleanOp::Union).unwrap().unwrap();
        let far = [20.0, 20.0, 20.0 - POINT];
        let found = walls(&both, &[(TIP, UP), (far, DOWN)]);
        assert_eq!(found.len(), 1, "{found:?}");
        let thickness = found[0].behind.unwrap().thickness;
        assert!((thickness - (8.0 - 2.0 * POINT)).abs() < 1e-8, "{found:?}");
    }

    #[test]
    fn a_wall_that_cannot_be_established_is_kept_without_one() {
        // the hole closed from below at z = 0: down from the tip there is air, then a face
        let cover = make_box([0.0, 0.0, -5.0], [40.0, 40.0, 5.0]).unwrap();
        let b = boolean(plate(10.0), cover, BooleanOp::Union)
            .unwrap()
            .unwrap();
        let (_, order) = b.to_record().unwrap();
        let cone = |face, ahead| HollowCone {
            face,
            apex: TIP,
            ahead,
        };
        let on_tip = b
            .probe(&order, "tip_wall test", |p| {
                (0..order.faces.len()).find(|f| p.on_face(*f, TIP, 1e-6) == Some(true))
            })
            .unwrap()
            .unwrap();
        let read = |c: HollowCone| {
            b.probe(&order, "tip_wall test", |p| tip_walls(p, &[c]))
                .unwrap()
        };
        assert_eq!(read(cone(on_tip, UP)).len(), 1);
        assert!(read(cone(on_tip, UP))[0].behind.is_some());
        for unread in [cone(on_tip, DOWN), cone(999, UP)] {
            let found = read(unread);
            assert_eq!(found.len(), 1, "{unread:?}");
            assert_eq!(found[0].behind, None, "{unread:?}");
        }
    }

    #[test]
    fn a_cone_cut_short_of_its_apex_has_no_tip() {
        // the plate 14 thick: the point comes through its top, and the cone stops at 14
        session::set_thread_fixes(crate::test_corpus::solidcraft_fixes::solidcraft_fix_names())
            .unwrap();
        let through = drilled(make_box([0.0; 3], [40.0, 40.0, 14.0]).unwrap());
        assert_eq!(walls(&through, &[(TIP, UP)]), Vec::new());
    }
}
