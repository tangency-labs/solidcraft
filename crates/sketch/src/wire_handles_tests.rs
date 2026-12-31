use super::*;
use crate::wire_solve::{Axis, OriginPlane, PlaneOf, WireConstraintKind};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn path() -> Vec<Vec3> {
    vec![v(0.0, 0.0, 0.0), v(20.0, 5.0, 12.0), v(45.0, -8.0, 20.0), v(70.0, 10.0, 6.0)]
}

fn drawn(fit: &[Vec3]) -> (Sketch, String) {
    let mut sk = Sketch::new();
    sk.view.three_d = true;
    let id = sk.add_drawn_wire_in(fit, WireSpace::Component).unwrap();
    (sk, id)
}

fn wire<'a>(sk: &'a Sketch, id: &str) -> &'a Wire {
    sk.wires.iter().find(|w| w.id == id).unwrap()
}

fn end(line: &str) -> WirePoint {
    WirePoint { wire: line.into(), index: 1 }
}

/// The farthest two polylines of as many points lie apart.
fn apart(a: &[Vec3], b: &[Vec3]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(p, q)| p.dist(*q)).fold(0.0, f64::max)
}

/// The unit direction the curve of `id` leaves its first point in, from its exact curve.
fn leaves(sk: &Sketch, id: &str) -> Vec3 {
    let [a, b, ..] = wire(sk, id).fit_pieces().unwrap()[0];
    (b - a).normalized().unwrap()
}

#[test]
fn new_handles_leave_the_curve_as_it_is() {
    let ring = vec![v(0.0, 0.0, 0.0), v(30.0, 4.0, 9.0), v(50.0, 40.0, -5.0), v(-6.0, 30.0, 3.0), v(0.0, 0.0, 0.0)];
    for (fit, count) in [(path(), 4), (ring, 4), (vec![v(0.0, 0.0, 0.0), v(9.0, 1.0, 4.0), v(11.0, 30.0, 8.0)], 3)] {
        let (mut sk, id) = drawn(&fit);
        let (before, preview) = (wire(&sk, &id).pts.clone(), sk.wire_handle_preview(&id).unwrap());
        let lines = sk.add_wire_handles(&id).unwrap();
        assert_eq!(lines.len(), count, "a closed spline has none for its last point");
        assert!(apart(&before, &wire(&sk, &id).pts) < 1e-9);
        for (k, line) in lines.iter().enumerate() {
            assert_eq!(wire(&sk, line).fit, vec![fit[k], preview[k]]);
            assert!(fit[k].dist(preview[k]) > 1.0, "long enough to take hold of");
        }
        assert!(sk.wire_handle_preview(&id).is_none());
        assert!(sk.add_wire_handles(&id).is_err(), "twice is refused");
        sk.validate_wires().unwrap();
    }
}

#[test]
fn a_dragged_handle_turns_the_curve_at_its_point_only() {
    let (mut sk, id) = drawn(&path());
    let lines = sk.add_wire_handles(&id).unwrap();
    let before = wire(&sk, &id).fit_pieces().unwrap();
    sk.move_drawn_point(&lines[1], 1, v(20.0, 5.0, 30.0)).unwrap();
    let w = wire(&sk, &id);
    assert_eq!(w.fit, path(), "the fit points stay");
    let after = w.fit_pieces().unwrap();
    // Up at the second point, on both sides of it, by as much per knot interval.
    let (arrives, departs) = (after[0][3] - after[0][2], after[1][1] - after[1][0]);
    for d in [arrives, departs] {
        assert!(d.x.abs() < 1e-9 && d.y.abs() < 1e-9 && d.z > 1.0, "{d:?}");
    }
    let knot = |p: &[Vec3; 4]| p[0].dist(p[3]).sqrt();
    assert!((arrives.z / knot(&after[0]) - departs.z / knot(&after[1])).abs() < 1e-9, "smooth in the spline's parameter");
    assert_eq!(after[2], before[2], "the span away from it is untouched");
    // Its samples, its exact curve and its pieces are one curve.
    let c = w.shaped_curve().unwrap();
    let Curve::Spline { knots, points } = &c.curve else { panic!("a spline") };
    assert_eq!((points.len(), knots.len()), (10, 14));
    assert_eq!(w.pts[24], path()[1]);
    assert_eq!(w.pts.last(), path().last());
}

#[test]
fn a_handle_held_square_to_a_plane_turns_the_curve_there() {
    let (mut sk, id) = drawn(&path());
    let lines = sk.add_wire_handles(&id).unwrap();
    sk.add_wire_constraint(WireConstraintKind::PerpendicularToPlane { line: lines[0].clone(), plane: PlaneOf::Origin(OriginPlane::Xy) }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    assert_eq!(wire(&sk, &id).fit, path(), "the handle turns, the points stay");
    let up = leaves(&sk, &id);
    assert!((up.z.abs() - 1.0).abs() < 1e-9, "{up:?}");
    // Its end is a point of its own (3), with two directions taken; every other point is free.
    assert_eq!(rep.dof, 8 * 3 - 2);
    // The far end along Y, held through a move of its point.
    sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: lines[3].clone(), axis: Axis::Y }).unwrap();
    assert!(sk.solve_wires(None).ok);
    sk.move_drawn_point(&id, 3, v(80.0, -4.0, 9.0)).unwrap();
    let rep = sk.solve_wires(Some(&WirePoint { wire: id.clone(), index: 3 }));
    assert!(rep.ok, "{rep:?}");
    let w = wire(&sk, &id);
    assert_eq!(w.fit[3], v(80.0, -4.0, 9.0));
    let [.., c, d] = *w.fit_pieces().unwrap().last().unwrap();
    let along = (d - c).normalized().unwrap();
    assert!((along.y.abs() - 1.0).abs() < 1e-9, "{along:?}");
}

#[test]
fn handles_go_with_their_points() {
    // Nobody has turned one: the spline stays the one through its points.
    let (mut sk, id) = drawn(&path());
    let lines = sk.add_wire_handles(&id).unwrap();
    let to = v(24.0, 30.0, -3.0);
    sk.move_drawn_point(&id, 1, to).unwrap();
    let mut fit = path();
    fit[1] = to;
    let (plain, plain_id) = drawn(&fit);
    assert!(apart(&wire(&sk, &id).pts, &wire(&plain, &plain_id).pts) < 1e-9);
    assert_eq!(wire(&sk, &lines[1]).fit[0], to);
    // One turned: each keeps its direction and length from its own point.
    sk.move_drawn_point(&lines[2], 1, v(45.0, 12.0, 20.0)).unwrap();
    let arms = |sk: &Sketch| lines.iter().map(|l| wire(sk, l).fit[1] - wire(sk, l).fit[0]).collect::<Vec<_>>();
    let was = arms(&sk);
    sk.move_drawn_point(&lines[2], 0, v(48.0, -9.0, 22.0)).unwrap();
    assert_eq!(wire(&sk, &id).fit[2], v(48.0, -9.0, 22.0), "a handle starts at its point: one moves the other");
    assert!(was.iter().zip(arms(&sk)).all(|(a, b)| a.dist(b) < 1e-9));
    // A dimension that moves a point takes its handle along.
    sk.add_wire_constraint(WireConstraintKind::Fix {
        p: WirePoint { wire: id.clone(), index: 3 },
        at: v(100.0, 10.0, 6.0),
        exprs: Default::default(),
    })
    .unwrap();
    assert!(sk.solve_wires(None).ok);
    assert_eq!(wire(&sk, &id).fit[3], v(100.0, 10.0, 6.0));
    assert!(was.iter().zip(arms(&sk)).all(|(a, b)| a.dist(b) < 1e-9));
}

#[test]
fn a_reference_to_a_handles_start_is_the_splines_point() {
    let (mut sk, id) = drawn(&path());
    let lines = sk.add_wire_handles(&id).unwrap();
    let start = sk.wire_point(&format!("{}.start", lines[2])).unwrap();
    assert_eq!(start, WirePoint { wire: id.clone(), index: 2 });
    let at = sk.wire_point_at(&start).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Fix { p: start, at, exprs: Default::default() }).unwrap();
    assert!(sk.wire_point_fixed(&WirePoint { wire: lines[2].clone(), index: 0 }));
    assert!(!sk.wire_point_fixed(&end(&lines[2])));
}

#[test]
fn a_handles_own_end_is_kept_where_a_curve_end_is_named() {
    // Tangent takes the line's start as an end of the line, though that point is the spline's.
    let (mut sk, id) = drawn(&path());
    let lines = sk.add_wire_handles(&id).unwrap();
    for role in ["start", "end"] {
        assert!(sk.tangent_to_plane(&format!("{}.{role}", lines[1]), PlaneOf::Origin(OriginPlane::Xy)).is_some(), "{role}");
    }
}

#[test]
fn a_fix_on_either_name_of_a_shared_point_fixes_it() {
    let (mut sk, id) = drawn(&path());
    let lines = sk.add_wire_handles(&id).unwrap();
    let (start, own) = (WirePoint { wire: lines[2].clone(), index: 0 }, WirePoint { wire: id.clone(), index: 2 });
    let at = sk.wire_point_at(&own).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Fix { p: start.clone(), at, exprs: Default::default() }).unwrap();
    assert!(sk.wire_point_fixed(&start) && sk.wire_point_fixed(&own));
    assert!(!sk.wire_point_fixed(&WirePoint { wire: id.clone(), index: 1 }));
    // A point joined to it is held too, near it and far down a chain of joined points.
    let mut last = start;
    for k in 0..40 {
        let line = sk.add_drawn_wire_in(&[at, at + v(1.0 + f64::from(k), 3.0, 0.0)], WireSpace::Component).unwrap();
        let p = WirePoint { wire: line, index: 0 };
        sk.add_wire_constraint(WireConstraintKind::Coincident { a: last, b: p.clone() }).unwrap();
        assert!(sk.wire_point_fixed(&p), "link {k}");
        last = p;
    }
}

#[test]
fn a_point_may_go_where_its_handle_ended() {
    let (mut sk, id) = drawn(&path());
    let lines = sk.add_wire_handles(&id).unwrap();
    sk.move_drawn_point(&lines[1], 1, v(20.0, 5.0, 25.0)).unwrap();
    let to = wire(&sk, &id).handles[1];
    let arm = to - path()[1];
    let mut solved = sk.clone();
    // A move, and a solve that puts the point there.
    sk.move_drawn_point(&id, 1, to).unwrap();
    let p = WirePoint { wire: id.clone(), index: 1 };
    solved.add_wire_constraint(WireConstraintKind::Fix { p, at: to, exprs: Default::default() }).unwrap();
    assert!(solved.solve_wires(None).ok);
    for sk in [&sk, &solved] {
        let w = wire(sk, &id);
        assert!(w.fit[1].dist(to) < 1e-9 && w.handles[1].dist(to + arm) < 1e-9, "{:?} {:?}", w.fit, w.handles);
        assert_eq!(wire(sk, &lines[1]).fit, vec![w.fit[1], w.handles[1]]);
        assert!(apart(&w.pts, &handled_polyline(&w.fit, &w.handles).unwrap()) < 1e-12);
    }
}

#[test]
fn a_whole_spline_moves_by_one_of_its_handles() {
    let (mut sk, id) = drawn(&path());
    let lines = sk.add_wire_handles(&id).unwrap();
    let before = wire(&sk, &id).clone();
    let by = before.handles[0] - before.fit[0];
    let moves: Vec<_> = (before.fit.iter().enumerate().map(|(k, p)| (id.clone(), k, *p + by)))
        .chain(lines.iter().zip(&before.handles).map(|(l, p)| (l.clone(), 1, *p + by)))
        .collect();
    sk.move_drawn_points(&moves).unwrap();
    let now = wire(&sk, &id);
    for (a, b) in [(&before.fit, &now.fit), (&before.handles, &now.handles), (&before.pts, &now.pts)] {
        let moved: Vec<Vec3> = a.iter().map(|p| *p + by).collect();
        assert!(apart(&moved, b) < 1e-9);
    }
}

#[test]
fn a_small_turn_far_from_the_origin_is_kept() {
    let far = v(1e7, 0.0, 0.0);
    let fit: Vec<Vec3> = path().iter().map(|p| *p + far).collect();
    let (mut sk, id) = drawn(&fit);
    let lines = sk.add_wire_handles(&id).unwrap();
    // Unturned there still counts as unturned.
    let to = fit[2] + v(3.0, 0.0, 0.0);
    sk.move_drawn_point(&id, 2, to).unwrap();
    let (plain, plain_id) = drawn(&[fit[0], fit[1], to, fit[3]]);
    assert!(apart(&wire(&sk, &id).pts, &wire(&plain, &plain_id).pts) < 1e-6);
    // Turned by 2 mm, it keeps its direction and length.
    let turned = wire(&sk, &id).handles[1] + v(0.0, 2.0, 0.0);
    sk.move_drawn_point(&lines[1], 1, turned).unwrap();
    sk.move_drawn_point(&id, 2, fit[2]).unwrap();
    assert_eq!(wire(&sk, &id).handles[1], turned);
}

#[test]
fn handles_fit_the_sketchs_budget_with_their_ends() {
    // Three handles take 12 points for their lines and 3 for the ends the spline keeps.
    let fit = [v(0.0, 0.0, 0.0), v(9.0, 1.0, 4.0), v(11.0, 30.0, 8.0)];
    for (room, fits) in [(15, true), (14, false), (12, false)] {
        let (mut sk, id) = drawn(&fit);
        let used = wire(&sk, &id).pts.len() + 3;
        let mut left = 1_000_000 - room - used;
        while left > 0 {
            let n = left.min(crate::MAX_WIRE_POINTS);
            let mut filler = sk.wires[0].clone();
            filler.id = format!("filler{left}");
            (filler.fit, filler.link, filler.pts) = (Vec::new(), Some("gone".into()), vec![Vec3::ZERO; n]);
            sk.wires.push(filler);
            left -= n;
        }
        assert!(sk.validate_wires().is_ok());
        assert_eq!(sk.add_wire_handles(&id).is_ok(), fits, "room for {room}");
        assert!(sk.validate_wires().is_ok());
    }
}

#[test]
fn reset_and_delete_take_the_handles_away() {
    let (mut sk, id) = drawn(&path());
    let plain = wire(&sk, &id).clone();
    let turned = |sk: &mut Sketch| {
        let lines = sk.add_wire_handles(&id).unwrap();
        sk.move_drawn_point(&lines[0], 1, v(0.0, 0.0, 9.0)).unwrap();
        sk.add_wire_constraint(WireConstraintKind::PerpendicularToPlane { line: lines[0].clone(), plane: PlaneOf::Origin(OriginPlane::Xy) }).unwrap();
        assert_ne!(*wire(sk, &id), plain);
        lines
    };
    let lines = turned(&mut sk);
    assert_eq!(sk.reset_wire_handles(&id).unwrap(), lines);
    assert_eq!((&sk.wires, sk.wire_constraints.len()), (&vec![plain.clone()], 0));
    assert!(sk.reset_wire_handles(&id).is_err());
    // Deleting one handle takes the others, as on the sketch plane.
    let lines = turned(&mut sk);
    sk.remove_wires(&lines[2..3]);
    assert_eq!((&sk.wires, sk.wire_constraints.len()), (&vec![plain.clone()], 0));
    turned(&mut sk);
    sk.remove_wires(std::slice::from_ref(&id));
    assert!(sk.wires.is_empty() && sk.wire_constraints.is_empty());
}

#[test]
fn a_handle_is_no_side_corner_or_path_end() {
    let (mut sk, id) = drawn(&path());
    let lines = sk.add_wire_handles(&id).unwrap();
    let side = sk.add_drawn_wire_in(&[path()[0], v(-20.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let joints = sk.join_drawn_ends(std::slice::from_ref(&side)).unwrap();
    assert_eq!(joints.len(), 1, "joined to the spline, not to its handle too");
    for why in
        [sk.break_drawn_wire(&lines[0], &[path()[0]]).unwrap_err().to_string(), sk.fillet_drawn_lines(&side, &lines[0], 1.0).unwrap_err().to_string()]
    {
        assert!(why.contains("tangent handle"), "{why}");
    }
    assert!(sk.add_wire_handles(&side).unwrap_err().to_string().contains("not a 3D spline"));
    // A refused move changes nothing.
    let before = sk.clone();
    assert!(sk.move_drawn_point(&lines[1], 1, path()[1]).is_err(), "a handle of no length");
    assert_eq!(sk.wires, before.wires);
}

#[test]
fn a_blend_follows_a_turned_end() {
    use crate::WireEnd;
    let (mut sk, id) = drawn(&path());
    let far = sk.add_drawn_wire_in(&[v(-40.0, 0.0, 0.0), v(-60.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let blend = sk.blend_wire_ends_to((&far, WireEnd::Start), (&id, WireEnd::Start), 1).unwrap();
    let lines = sk.add_wire_handles(&id).unwrap();
    sk.move_drawn_point(&lines[0], 1, v(0.0, 0.0, 9.0)).unwrap();
    // It arrives at the spline's start against the way the spline runs back past it.
    let [.., c, d] = wire(&sk, &blend).fit[..] else { panic!("a Bézier") };
    let arrives = (d - c).normalized().unwrap();
    assert!(arrives.dist(leaves(&sk, &id)) < 1e-9, "{arrives:?}");
    assert!((arrives.z - 1.0).abs() < 1e-9);
}

#[test]
fn saved_handles_are_checked() {
    let (mut sk, id) = drawn(&path());
    let plain = serde_json::to_string(&sk.wires).unwrap();
    assert!(!plain.contains("handle"), "a spline without them saves as before");
    let lines = sk.add_wire_handles(&id).unwrap();
    let text = serde_json::to_string(&sk.wires).unwrap();
    assert_eq!(serde_json::from_str::<Vec<Wire>>(&text).unwrap(), sk.wires);
    let broken = |change: &dyn Fn(&mut Vec<Wire>)| {
        let mut bad = sk.clone();
        change(&mut bad.wires);
        bad.validate_wires().is_err()
    };
    let line = sk.wire_index(&lines[0]).unwrap();
    assert!(broken(&|w| w[0].handles.truncate(1)));
    assert!(broken(&|w| w[0].handles.clear()));
    assert!(broken(&|w| w[0].handles[1].x = f64::NAN));
    assert!(broken(&|w| w[line].handle_of.as_mut().unwrap().index = 9));
    assert!(broken(&|w| w[line].handle_of.as_mut().unwrap().index = 1), "two at one point");
    assert!(broken(&|w| w[line].handle_of.as_mut().unwrap().wire = "gone".into()));
    assert!(!broken(&|w| drop(w.remove(line))), "a handle without its line still shapes the curve");
}
