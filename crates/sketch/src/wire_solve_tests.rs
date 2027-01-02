use cad_geom::det::DetMath;
use cad_values::Vec3;

use super::*;
use crate::WireSpace;

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn line(sk: &mut Sketch, a: Vec3, b: Vec3) -> String {
    sk.add_drawn_wire_in(&[a, b], WireSpace::Component).unwrap()
}

fn at(sk: &Sketch, r: &str) -> Vec3 {
    sk.wire_point_at(&sk.wire_point(r).unwrap()).unwrap()
}

fn close(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-7
}

#[test]
fn references_name_ends_through_points_and_fit_indices() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let a = sk.add_drawn_arc_in(&[v(0.0, 0.0, 0.0), v(5.0, 5.0, 0.0), v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let q = sk.add_drawn_wire_in(&[v(1.0, 2.0, 3.0)], WireSpace::Component).unwrap();
    assert_eq!(sk.wire_point(&format!("{l}.start")), Some(WirePoint { wire: l.clone(), index: 0 }));
    assert_eq!(sk.wire_point(&format!("{l}.end")), Some(WirePoint { wire: l.clone(), index: 1 }));
    assert_eq!(sk.wire_point(&format!("{l}.1")), Some(WirePoint { wire: l.clone(), index: 1 }));
    assert_eq!(sk.wire_point(&format!("{a}.through")), Some(WirePoint { wire: a.clone(), index: 1 }));
    assert_eq!(sk.wire_point(&q), Some(WirePoint { wire: q.clone(), index: 0 }));
    // `@` names the same points as `.` (#31004).
    assert_eq!(sk.wire_point(&format!("{l}@1")), Some(WirePoint { wire: l.clone(), index: 1 }));
    assert_eq!(sk.wire_point(&format!("{a}@through")), Some(WirePoint { wire: a.clone(), index: 1 }));
    assert_eq!(sk.wire_point(&format!("{l}@2")), None);
    // A line has no through point, no third fit point, and a line alone is not a point.
    assert_eq!(sk.wire_point(&format!("{l}.through")), None);
    assert_eq!(sk.wire_point(&format!("{l}.2")), None);
    assert_eq!(sk.wire_point(&l), None);
    assert!(sk.is_drawn_line(&l) && !sk.is_drawn_line(&a) && !sk.is_drawn_line(&q));
}

#[test]
fn a_sketch_without_3d_constraints_moves_nothing_and_counts_three_freedoms_per_point() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 3.0, 4.0));
    let before = sk.clone();
    let rep = sk.solve_wires(None);
    assert!(rep.ok);
    assert_eq!(rep.dof, 6);
    assert_eq!(sk, before);
    let _ = l;
}

#[test]
fn along_axis_turns_a_line_onto_the_axis_and_keeps_its_length_along_it() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(100.0, 2.0, -3.0));
    sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: l.clone(), axis: Axis::X }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let (a, b) = (at(&sk, &format!("{l}.start")), at(&sk, &format!("{l}.end")));
    // Only the ends' y and z need to agree: 2 of the 6 freedoms go.
    assert!((a.y - b.y).abs() < 1e-9 && (a.z - b.z).abs() < 1e-9, "{a:?} {b:?}");
    assert!(((b.x - a.x) - 100.0).abs() < 1e-6, "least motion keeps the run along x");
    assert_eq!(rep.dof, 4);
    // The polyline follows the fit points.
    let w = &sk.wires[sk.wire_index(&l).unwrap()];
    assert!(close(w.pts[0], a) && close(w.pts[1], b));
}

#[test]
fn a_fixed_corner_holds_and_joined_lines_stay_joined() {
    // An L in 3D: a run along X, then a rise along Z, joined at the corner and fixed at the start.
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(0.0, 0.0, 0.0), v(50.0, 1.0, 1.0));
    let b = line(&mut sk, v(50.0, 1.0, 1.0), v(49.0, 2.0, 40.0));
    let joints = sk.join_drawn_ends(&[a.clone(), b.clone()]).unwrap();
    assert_eq!(joints.len(), 1);
    let start = sk.wire_point(&format!("{a}.start")).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Fix { p: start, at: v(0.0, 0.0, 0.0), exprs: None }).unwrap();
    sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: a.clone(), axis: Axis::X }).unwrap();
    sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: b.clone(), axis: Axis::Z }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    assert!(close(at(&sk, &format!("{a}.start")), v(0.0, 0.0, 0.0)));
    let corner = at(&sk, &format!("{a}.end"));
    assert!(close(corner, at(&sk, &format!("{b}.start"))), "the joint holds");
    assert!(corner.y.abs() < 1e-9 && corner.z.abs() < 1e-9, "the run lies on the X axis: {corner:?}");
    let top = at(&sk, &format!("{b}.end"));
    assert!((top.x - corner.x).abs() < 1e-9 && (top.y - corner.y).abs() < 1e-9, "the rise is vertical: {top:?}");
    // 12 coordinates; the fix takes 3, the joint 3, each axis 2: two lengths are left.
    assert_eq!(rep.dof, 2);
}

#[test]
fn a_point_on_a_line_slides_onto_it() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let q = sk.add_drawn_wire_in(&[v(4.0, 3.0, 4.0)], WireSpace::Component).unwrap();
    for end in ["start", "end"] {
        let p = sk.wire_point(&format!("{l}.{end}")).unwrap();
        let at = sk.wire_point_at(&p).unwrap();
        sk.add_wire_constraint(WireConstraintKind::Fix { p, at, exprs: None }).unwrap();
    }
    sk.add_wire_constraint(WireConstraintKind::PointOnLine { p: sk.wire_point(&q).unwrap(), line: l.clone() }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    // The nearest point of the X axis: least motion drops it straight down onto the line.
    assert!(close(at(&sk, &q), v(4.0, 0.0, 0.0)), "{:?}", at(&sk, &q));
    // The line is fixed (6), the point keeps its slide along it.
    assert_eq!(rep.dof, 1);
}

#[test]
fn conflicting_constraints_fail_name_the_conflict_and_move_nothing() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    for (end, to) in [("start", v(0.0, 0.0, 0.0)), ("end", v(0.0, 10.0, 0.0))] {
        let p = sk.wire_point(&format!("{l}.{end}")).unwrap();
        sk.add_wire_constraint(WireConstraintKind::Fix { p, at: to, exprs: None }).unwrap();
    }
    let k = sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: l.clone(), axis: Axis::X }).unwrap();
    let before = sk.wires.clone();
    let rep = sk.solve_wires(None);
    assert!(!rep.ok);
    assert_eq!(rep.failing, vec![k], "the axis between two fixed ends is the conflict");
    assert_eq!(sk.wires, before);
}

/// The formulas of a 3D equation curve edited, so it has another number of points (#45626): the
/// line joined to its end stays on its end and the one joined to its start on its start, for more
/// points and for fewer. A constraint on a point in between, which is made again, goes; it does
/// not pass to the end that has its number now. With as many points as before it stays.
#[test]
fn a_3d_equation_curve_with_another_number_of_points_keeps_what_is_joined_to_its_ends() {
    // Points 10 mm apart along X, `n` of them.
    let along_x = |n: usize| (0..n).map(|i| v(10.0 * i as f64, 0.0, 0.0)).collect::<Vec<_>>();
    for (n, middle_kept) in [(9, false), (3, false), (5, true)] {
        let mut sk = Sketch::new();
        let c = sk.add_equation_wire(&along_x(5), equation()).unwrap();
        let first = line(&mut sk, v(0.0, 0.0, 0.0), v(0.0, 30.0, 0.0));
        let last = line(&mut sk, v(40.0, 0.0, 0.0), v(40.0, 30.0, 0.0));
        let middle = line(&mut sk, v(20.0, 0.0, 0.0), v(20.0, 30.0, 0.0));
        let mut joints = Vec::new();
        for (l, index) in [(&first, 0), (&last, 4), (&middle, 2)] {
            let (a, b) = (WirePoint { wire: l.clone(), index: 0 }, WirePoint { wire: c.clone(), index });
            joints.push(sk.add_wire_constraint(WireConstraintKind::Coincident { a, b }).unwrap());
        }
        if !middle_kept {
            joints.pop();
        }
        sk.replace_equation_wire(&c, &along_x(n), equation()).unwrap();
        assert_eq!(sk.wire_constraints.iter().map(|k| k.id.clone()).collect::<Vec<_>>(), joints, "{n} points");
        let rep = sk.solve_wires(None);
        assert!(rep.ok, "{n} points: {rep:?}");
        assert_eq!(sk.wires[sk.wire_index(&c).unwrap()].fit, along_x(n));
        assert_eq!(at(&sk, &format!("{first}.start")), v(0.0, 0.0, 0.0));
        assert_eq!(at(&sk, &format!("{last}.start")), v(10.0 * (n - 1) as f64, 0.0, 0.0), "{n} points");
        assert_eq!(at(&sk, &format!("{middle}.start")), v(20.0, 0.0, 0.0));
    }
}

/// A closed 3D equation curve ends where it starts, so a line drawn from there is joined to both
/// ends. The range edited so that the curve opens, the line stays at its start, joined once, and
/// the new end is free (#45626): it is not pulled back to the start.
#[test]
fn a_closed_3d_equation_curve_that_opens_keeps_a_line_at_its_start() {
    let corner = v(0.0, 0.0, 0.0);
    let closed = [corner, v(10.0, 0.0, 0.0), v(10.0, 10.0, 5.0), v(0.0, 10.0, 0.0), corner];
    let open = [corner, v(10.0, 0.0, 0.0), v(10.0, 10.0, 5.0), v(0.0, 10.0, 0.0), v(-10.0, 10.0, 0.0)];
    for open in [&open[..], &open[..4]] {
        let mut sk = Sketch::new();
        let c = sk.add_equation_wire(&closed, equation()).unwrap();
        let l = line(&mut sk, corner, v(0.0, 0.0, 30.0));
        let joints = sk.join_drawn_ends(std::slice::from_ref(&l)).unwrap();
        assert_eq!(joints.len(), 2, "to the start and to the end");
        sk.replace_equation_wire(&c, open, equation()).unwrap();
        assert_eq!(sk.wire_constraints.len(), 1);
        assert!(
            matches!(&sk.wire_constraints[0].kind, WireConstraintKind::Coincident { a, b } if [a, b].iter().any(|p| p.wire == c && p.index == 0))
        );
        let rep = sk.solve_wires(None);
        assert!(rep.ok, "{rep:?}");
        assert_eq!(sk.wires[sk.wire_index(&c).unwrap()].fit, open.to_vec());
        assert_eq!(at(&sk, &format!("{l}.start")), corner);
    }
}

/// A closed 3D equation curve with constraints on both of its ends, which are one point, opens
/// (#45626): each thing they say is kept once, at the start. A joint is kept once whichever end
/// was joined first, of two dimensions the one that drives stays, and the two ends mirrored
/// across a plane become the start on that plane.
#[test]
fn a_closed_3d_equation_curve_that_opens_keeps_what_held_both_ends_once() {
    let corner = v(0.0, 0.0, 5.0);
    let closed = [corner, v(10.0, 0.0, 5.0), v(10.0, 10.0, 5.0), v(0.0, 10.0, 5.0), corner];
    let opened = |hold: &dyn Fn(&mut Sketch, WirePoint, WirePoint)| {
        let mut sk = Sketch::new();
        let c = sk.add_equation_wire(&closed, equation()).unwrap();
        let (start, end) = (WirePoint { wire: c.clone(), index: 0 }, WirePoint { wire: c.clone(), index: 4 });
        hold(&mut sk, start.clone(), end);
        assert!(!sk.wire_constraints.is_empty());
        sk.replace_equation_wire(&c, &closed[..4], equation()).unwrap();
        (sk, start)
    };
    let (sk, start) = opened(&|sk, start, end| {
        let l = line(sk, corner, v(0.0, 0.0, 30.0));
        for b in [end, start] {
            sk.add_wire_constraint(WireConstraintKind::Coincident { a: WirePoint { wire: l.clone(), index: 0 }, b }).unwrap();
        }
    });
    assert_eq!(sk.wire_constraints.len(), 1);
    assert!(matches!(&sk.wire_constraints[0].kind, WireConstraintKind::Coincident { b, .. } if *b == start));
    for driven_first in [true, false] {
        let (sk, start) = opened(&|sk, start, end| {
            for (p, driven) in [(start, driven_first), (end, !driven_first)] {
                let height = WireConstraintKind::PlaneDistance { p, plane: OriginPlane::Xy.into(), reversed: false, value: 5.0 };
                sk.add_wire_dimension(height, None, driven).unwrap();
            }
        });
        assert_eq!(sk.wire_constraints.len(), 1);
        assert!(!sk.wire_constraints[0].driven, "the driving one is kept");
        assert!(matches!(&sk.wire_constraints[0].kind, WireConstraintKind::PlaneDistance { p, .. } if *p == start));
    }
    let (sk, start) = opened(&|sk, a, b| {
        sk.add_wire_constraint(WireConstraintKind::Symmetric { a, b, plane: OriginPlane::Xy.into() }).unwrap();
    });
    assert_eq!(sk.wire_constraints.len(), 1);
    assert_eq!(sk.wire_constraints[0].kind, WireConstraintKind::OnPlane { p: start, plane: OriginPlane::Xy.into() });
}

/// A Fix on the ends of a 3D equation curve holds them where the edited formulas put them, not
/// where they were: the curve is not pulled back to its old end (#45626).
#[test]
fn a_fix_on_a_3d_equation_curves_ends_takes_their_new_places() {
    let mut sk = Sketch::new();
    let c = sk.add_equation_wire(&[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0), v(20.0, 0.0, 0.0)], equation()).unwrap();
    for (index, place) in [(0, v(0.0, 0.0, 0.0)), (2, v(20.0, 0.0, 0.0))] {
        sk.add_wire_constraint(WireConstraintKind::Fix { p: WirePoint { wire: c.clone(), index }, at: place, exprs: None }).unwrap();
    }
    let longer = [v(0.0, 0.0, 1.0), v(10.0, 0.0, 1.0), v(20.0, 0.0, 1.0), v(30.0, 0.0, 1.0)];
    sk.replace_equation_wire(&c, &longer, equation()).unwrap();
    let fixes: Vec<(usize, Vec3)> = sk
        .wire_constraints
        .iter()
        .filter_map(|k| match &k.kind {
            WireConstraintKind::Fix { p, at, .. } => Some((p.index, *at)),
            _ => None,
        })
        .collect();
    assert_eq!(fixes, vec![(0, longer[0]), (3, longer[3])]);
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    assert_eq!(sk.wires[sk.wire_index(&c).unwrap()].fit, longer.to_vec());
}

/// The formulas a test's 3D equation curve is kept with; the test places its points itself.
fn equation() -> crate::EquationCurve {
    crate::EquationCurve {
        curve: String::new(),
        x: Some("t".into()),
        y: "0".into(),
        z: Some("0".into()),
        start: "0".into(),
        end: "1".into(),
        tolerance: 0.01,
        variable_unit: crate::VariableUnit::Number,
        radians_trig: false,
        units: None,
        coordinates: crate::Coordinates::Cartesian,
    }
}

#[test]
fn a_held_point_stays_where_it_was_put_and_the_rest_follows() {
    // Two joined lines; dragging the free end of the second one keeps the joint and the first
    // line's fixed start.
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let b = line(&mut sk, v(10.0, 0.0, 0.0), v(10.0, 0.0, 10.0));
    sk.join_drawn_ends(&[a.clone(), b.clone()]).unwrap();
    let start = sk.wire_point(&format!("{a}.start")).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Fix { p: start, at: v(0.0, 0.0, 0.0), exprs: None }).unwrap();
    sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: b.clone(), axis: Axis::Z }).unwrap();
    // Drag the joint to (20, 5, 0): the rise goes with it.
    let joint = sk.wire_point(&format!("{b}.start")).unwrap();
    let w = sk.wire_index(&b).unwrap();
    sk.wires[w].fit[0] = v(20.0, 5.0, 0.0);
    let rep = sk.solve_wires(Some(&joint));
    assert!(rep.ok, "{rep:?}");
    assert!(close(at(&sk, &format!("{b}.start")), v(20.0, 5.0, 0.0)));
    assert!(close(at(&sk, &format!("{a}.end")), v(20.0, 5.0, 0.0)));
    let top = at(&sk, &format!("{b}.end"));
    assert!((top.x - 20.0).abs() < 1e-9 && (top.y - 5.0).abs() < 1e-9, "{top:?}");
}

#[test]
fn an_arc_squeezed_into_a_line_fails_instead_of_breaking_the_curve() {
    let mut sk = Sketch::new();
    let a = sk.add_drawn_arc_in(&[v(0.0, 0.0, 0.0), v(5.0, 5.0, 0.0), v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    for end in ["start", "end"] {
        let p = sk.wire_point(&format!("{l}.{end}")).unwrap();
        let at = sk.wire_point_at(&p).unwrap();
        sk.add_wire_constraint(WireConstraintKind::Fix { p, at, exprs: None }).unwrap();
    }
    sk.add_wire_constraint(WireConstraintKind::PointOnLine { p: sk.wire_point(&format!("{a}.through")).unwrap(), line: l.clone() }).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Coincident {
        a: sk.wire_point(&format!("{a}.start")).unwrap(),
        b: sk.wire_point(&format!("{l}.start")).unwrap(),
    })
    .unwrap();
    sk.add_wire_constraint(WireConstraintKind::Coincident {
        a: sk.wire_point(&format!("{a}.end")).unwrap(),
        b: sk.wire_point(&format!("{l}.end")).unwrap(),
    })
    .unwrap();
    let before = sk.wires.clone();
    let rep = sk.solve_wires(None);
    assert!(!rep.ok);
    assert_eq!(sk.wires, before, "the arc keeps its shape");
}

/// New ids, made one at a time or by a batch (an SVG or DXF insert), never take a 3D
/// constraint's id, also when a damaged counter starts over and the probe goes past a taken id.
#[test]
fn a_solved_control_spline_stays_the_spline_over_its_control_points() {
    let mut sk = Sketch::new();
    let ctrl = [v(0.0, 0.0, 0.0), v(10.0, 20.0, 5.0), v(30.0, 25.0, -10.0), v(50.0, 0.0, 15.0)];
    let w = sk.add_drawn_control_in(&ctrl, 3, WireSpace::Component).unwrap();
    // Its points take refs as any drawn curve's do; it is no line, and has no through point.
    assert_eq!(sk.wire_point(&format!("{w}.start")), Some(WirePoint { wire: w.clone(), index: 0 }));
    assert_eq!(sk.wire_point(&format!("{w}.end")), Some(WirePoint { wire: w.clone(), index: 3 }));
    assert_eq!(sk.wire_point(&format!("{w}.2")), Some(WirePoint { wire: w.clone(), index: 2 }));
    assert_eq!(sk.wire_point(&format!("{w}.through")), None);
    assert!(!sk.is_drawn_line(&w));
    assert_eq!(sk.solve_wires(None).dof, 12);
    // A control point held on the XY plane, and its start a set distance from a fixed point.
    let p = WirePoint { wire: w.clone(), index: 2 };
    sk.add_wire_constraint(WireConstraintKind::OnPlane { p: p.clone(), plane: OriginPlane::Xy.into() }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    assert_eq!(rep.dof, 11);
    let moved = at(&sk, &format!("{w}.2"));
    assert!(moved.z.abs() < 1e-9 && close(moved, v(30.0, 25.0, 0.0)), "{moved:?}");
    let wire = sk.wires.iter().find(|x| x.id == w).unwrap();
    let mut want = ctrl;
    want[2] = moved;
    assert_eq!(wire.fit, want.to_vec());
    assert_eq!(wire.control, Some(crate::WireControl { degree: 3 }));
    assert_eq!(wire.pts, crate::control_polyline(&want, 3));
    // The curve's middle is where the four control points put it, not on a curve through them.
    let mid = (want[0] + want[1] * 3.0 + want[2] * 3.0 + want[3]) * 0.125;
    assert!(close(wire.pts[12], mid), "{:?} is not {mid:?}", wire.pts[12]);
    sk.validate_wires().unwrap();
}

#[test]
fn a_new_id_never_takes_a_3d_constraint_s_id() {
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let b = line(&mut sk, v(0.0, 5.0, 0.0), v(10.0, 5.0, 3.0));
    let k1 = sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: a.clone(), axis: Axis::X }).unwrap();
    let k2 = sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: b.clone(), axis: Axis::Y }).unwrap();
    // A saved constraint may carry an id another prefix makes, as long as nothing else has it.
    sk.wire_constraints.push(WireConstraint {
        id: "p1".into(),
        kind: WireConstraintKind::AlongAxis { line: a, axis: Axis::Z },
        param: None,
        driven: false,
        driven_param: None,
    });
    sk.validate_wire_constraints().unwrap();
    sk.clear_id_counters();
    let taken: Vec<String> = sk.wire_constraints.iter().map(|c| c.id.clone()).collect();
    let mut one = sk.clone();
    let fresh = one.fresh("k").unwrap();
    assert!(!taken.contains(&fresh), "{fresh} is a 3D constraint's id ({k1}, {k2})");
    let p = one.add_point(cad_values::Vec2::new(1.0, 1.0), None).unwrap();
    assert!(!taken.contains(&one.points[p].id));
    let mut batched = sk.clone();
    let mut batch = batched.batch();
    let q = batch.add_point(cad_values::Vec2::new(1.0, 1.0), None).unwrap();
    assert!(!taken.contains(&batch.sketch().points[q].id), "a batch made the 3D constraint id {}", batch.sketch().points[q].id);
    assert!(matches!(batch.add_point(cad_values::Vec2::new(2.0, 2.0), Some(&k2)), Err(crate::SketchError::Duplicate(_))));
    assert!(matches!(batch.add_point(cad_values::Vec2::new(2.0, 2.0), Some("p1")), Err(crate::SketchError::Duplicate(_))));
}

#[test]
fn constraints_are_checked_deduplicated_and_pruned_with_their_curves() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let world = sk.add_drawn_wire_in(&[v(0.0, 5.0, 0.0), v(10.0, 5.0, 0.0)], WireSpace::World).unwrap();
    let a = sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: l.clone(), axis: Axis::X }).unwrap();
    let again = sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: l.clone(), axis: Axis::X }).unwrap();
    assert_eq!(a, again, "the same relation is not added twice");
    // Different coordinate spaces, an unknown curve, a point coincident with itself.
    let start = sk.wire_point(&format!("{l}.start")).unwrap();
    let other = sk.wire_point(&format!("{world}.start")).unwrap();
    assert!(sk.add_wire_constraint(WireConstraintKind::Coincident { a: start.clone(), b: other }).is_err());
    assert!(sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: "nope".into(), axis: Axis::Y }).is_err());
    assert!(sk.add_wire_constraint(WireConstraintKind::Coincident { a: start.clone(), b: start }).is_err());
    // Removing the line removes what named it; the round trip keeps the rest.
    let text = serde_json::to_string(&sk).unwrap();
    let back: Sketch = serde_json::from_str(&text).unwrap();
    assert_eq!(back.wire_constraints, sk.wire_constraints);
    back.validate_wire_constraints().unwrap();
    sk.remove_wires(std::slice::from_ref(&l));
    assert!(sk.wire_constraints.is_empty());
}

#[test]
fn hostile_saved_constraints_are_refused() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    sk.wire_constraints.push(WireConstraint {
        id: "k9".into(),
        kind: WireConstraintKind::Fix { p: WirePoint { wire: l.clone(), index: 7 }, at: v(0.0, 0.0, 0.0), exprs: None },
        param: None,
        driven: false,
        driven_param: None,
    });
    assert!(sk.validate_wire_constraints().is_err());
    // As a design is opened, one naming a point its curve no longer has is dropped instead.
    assert_eq!(sk.prune_wire_constraints(), 1);
    sk.validate_wire_constraints().unwrap();
    sk.wire_constraints.push(WireConstraint {
        id: "k9".into(),
        kind: WireConstraintKind::Fix { p: WirePoint { wire: l.clone(), index: 0 }, at: v(f64::NAN, 0.0, 0.0), exprs: None },
        param: None,
        driven: false,
        driven_param: None,
    });
    assert!(sk.validate_wire_constraints().is_err());
    sk.wire_constraints.clear();
    for _ in 0..2 {
        sk.wire_constraints.push(WireConstraint {
            id: "k9".into(),
            kind: WireConstraintKind::AlongAxis { line: l.clone(), axis: Axis::X },
            param: None,
            driven: false,
            driven_param: None,
        });
    }
    assert!(sk.validate_wire_constraints().is_err(), "duplicate ids");
    // A design made where the sketch limit was raised (#10874) holds more 3D constraints than
    // the default limit: it opens up to the ceiling, and past it is refused.
    let along = |i: usize| WireConstraint {
        id: format!("k{}", i + 1),
        kind: WireConstraintKind::AlongAxis { line: l.clone(), axis: Axis::X },
        param: None,
        driven: false,
        driven_param: None,
    };
    sk.wire_constraints = (0..crate::MAX_CONSTRAINTS + 1).map(along).collect();
    sk.validate_wire_constraints().unwrap();
    sk.wire_constraints = (0..crate::CEILING_CONSTRAINTS + 1).map(along).collect();
    assert!(matches!(sk.validate_wire_constraints(), Err(SketchError::TooLarge)));
}

#[test]
fn curves_drawn_one_at_a_time_join_the_ends_they_meet_once() {
    // Three lines meeting at one corner, drawn one call each, and a 3D point on the far end.
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 1.0, 1.0));
    let b = line(&mut sk, v(10.0, 1.0, 1.0), v(10.0, 10.0, 1.0));
    assert_eq!(sk.join_drawn_ends(std::slice::from_ref(&b)).unwrap().len(), 1);
    let c = line(&mut sk, v(10.0, 1.0, 1.0), v(10.0, 1.0, 10.0));
    // The corner is joined already: one more Coincident ties the third line in, not two.
    assert_eq!(sk.join_drawn_ends(std::slice::from_ref(&c)).unwrap().len(), 1);
    let q = sk.add_drawn_wire_in(&[v(10.0, 10.0, 1.0)], WireSpace::Component).unwrap();
    assert_eq!(sk.join_drawn_ends(std::slice::from_ref(&q)).unwrap().len(), 1);
    assert!(sk.join_drawn_ends(&[a.clone(), b.clone(), c.clone(), q.clone()]).unwrap().is_empty(), "nothing joined twice");
    // A world-space curve at the same place is not joined.
    let w = sk.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), v(0.0, 5.0, 0.0)], WireSpace::World).unwrap();
    assert!(sk.join_drawn_ends(std::slice::from_ref(&w)).unwrap().is_empty());
    // Turning the first line onto X moves the corner, and all three ends go with it.
    let start = sk.wire_point(&format!("{a}.start")).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Fix { p: start, at: v(0.0, 0.0, 0.0), exprs: None }).unwrap();
    sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: a.clone(), axis: Axis::X }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let corner = at(&sk, &format!("{a}.end"));
    assert!(corner.y.abs() < 1e-9 && corner.z.abs() < 1e-9, "{corner:?}");
    for r in [format!("{b}.start"), format!("{c}.start")] {
        assert!(close(at(&sk, &r), corner), "{r} stays on the corner");
    }
    assert!(close(at(&sk, &q), at(&sk, &format!("{b}.end"))));
    // 4 classes of points free (12) and the world line (6); the axis takes 2.
    assert_eq!(rep.dof, 3 * 3 + 6 - 2 + 3 - 3);
}

#[test]
fn explicitly_joined_ink_ends_do_not_add_redundant_automatic_joints() {
    let mut sk = Sketch::new();
    let corner = v(10.0, 1.0, 1.0);
    let a = line(&mut sk, corner, v(0.0, 0.0, 0.0));
    let b = line(&mut sk, corner, v(10.0, 10.0, 1.0));
    let ink = line(&mut sk, corner, v(10.0, 1.0, 10.0));
    sk.wires.last_mut().unwrap().ink_diameter = Some(1.0);
    let ink_end = WirePoint { wire: ink.clone(), index: 0 };
    assert!(sk.join_drawn_ends(&[ink]).unwrap().is_empty());
    for wire in [&a, &b] {
        let end = WirePoint { wire: wire.clone(), index: 0 };
        sk.add_wire_constraint(WireConstraintKind::Coincident { a: end, b: ink_end.clone() }).unwrap();
    }
    assert!(sk.join_drawn_ends(&[a, b]).unwrap().is_empty());
    assert_eq!(sk.wire_constraints.len(), 2);
}

#[test]
fn freedoms_are_counted_exactly_far_from_the_origin() {
    // A point on a long oblique line, 400 m out: one slide left, as near the origin.
    let mut sk = Sketch::new();
    let o = v(4.0e5, -3.0e5, 2.5e5);
    let l = line(&mut sk, o, o + v(3.0e5, 4.0e5, 1.2e5));
    for end in ["start", "end"] {
        let p = sk.wire_point(&format!("{l}.{end}")).unwrap();
        let at = sk.wire_point_at(&p).unwrap();
        sk.add_wire_constraint(WireConstraintKind::Fix { p, at, exprs: None }).unwrap();
    }
    let q = sk.add_drawn_wire_in(&[o + v(1.0e5, 1.0e5, 3.0e4)], WireSpace::Component).unwrap();
    sk.add_wire_constraint(WireConstraintKind::PointOnLine { p: sk.wire_point(&q).unwrap(), line: l.clone() }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    assert_eq!(rep.dof, 1);
}

#[test]
fn joined_points_fixed_in_two_places_conflict() {
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let b = line(&mut sk, v(10.0, 0.0, 0.0), v(10.0, 10.0, 0.0));
    sk.join_drawn_ends(std::slice::from_ref(&b)).unwrap();
    let (end, start) = (sk.wire_point(&format!("{a}.end")).unwrap(), sk.wire_point(&format!("{b}.start")).unwrap());
    sk.add_wire_constraint(WireConstraintKind::Fix { p: end, at: v(10.0, 0.0, 0.0), exprs: None }).unwrap();
    let k = sk.add_wire_constraint(WireConstraintKind::Fix { p: start, at: v(11.0, 0.0, 0.0), exprs: None }).unwrap();
    let before = sk.wires.clone();
    assert!(!sk.wire_constraints_hold());
    let rep = sk.solve_wires(None);
    assert!(!rep.ok && rep.failing == vec![k], "{rep:?}");
    assert_eq!(sk.wires, before);
}

#[test]
fn a_group_too_large_to_solve_fails_saying_so_and_moves_nothing() {
    // 520 lines end to end, each along an axis: 521 joined points, 1,563 unknowns.
    let mut sk = Sketch::new();
    let mut ids = Vec::new();
    for i in 0..520 {
        let x = i as f64;
        ids.push(line(&mut sk, v(x, 0.0, 0.0), v(x + 1.0, 0.1, 0.0)));
        if i > 0 {
            let (prev, this) = (ids[i - 1].clone(), ids[i].clone());
            let (end, start) = (sk.wire_point(&format!("{prev}.end")).unwrap(), sk.wire_point(&format!("{this}.start")).unwrap());
            let w = sk.wire_index(&this).unwrap();
            sk.wires[w].fit[0] = sk.wire_point_at(&end).unwrap();
            sk.add_wire_constraint(WireConstraintKind::Coincident { a: end, b: start }).unwrap();
        }
    }
    for id in &ids {
        sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: id.clone(), axis: Axis::X }).unwrap();
    }
    let before = sk.wires.clone();
    let rep = sk.solve_wires(None);
    assert!(!rep.ok);
    assert_eq!(rep.oversized, Some(1563));
    assert!(rep.failure(|f| f.to_string()).contains("1500"), "{}", rep.failure(|f| f.to_string()));
    assert_eq!(sk.wires, before);
}

#[test]
fn constraints_on_a_rebuilt_curve_can_be_dropped() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let m = line(&mut sk, v(0.0, 5.0, 0.0), v(10.0, 5.0, 0.0));
    sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: l.clone(), axis: Axis::X }).unwrap();
    sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: m.clone(), axis: Axis::X }).unwrap();
    assert_eq!(sk.drop_wire_constraints_on(&l), 1);
    assert_eq!(sk.wire_constraints.len(), 1);
}

#[test]
fn a_line_cannot_be_joined_to_itself() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let (a, b) = (sk.wire_point(&format!("{l}.start")).unwrap(), sk.wire_point(&format!("{l}.end")).unwrap());
    assert!(sk.add_wire_constraint(WireConstraintKind::Coincident { a, b }).is_err());
}

#[test]
fn a_failing_group_leaves_the_others_to_solve() {
    let mut sk = Sketch::new();
    // A conflict: a line fixed at both ends held along X off the axis.
    let bad = line(&mut sk, v(0.0, 0.0, 0.0), v(0.0, 10.0, 0.0));
    for end in ["start", "end"] {
        let p = sk.wire_point(&format!("{bad}.{end}")).unwrap();
        let at = sk.wire_point_at(&p).unwrap();
        sk.add_wire_constraint(WireConstraintKind::Fix { p, at, exprs: None }).unwrap();
    }
    sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: bad.clone(), axis: Axis::X }).unwrap();
    // An unrelated line that can go along Z.
    let good = line(&mut sk, v(20.0, 0.0, 0.0), v(21.0, 1.0, 30.0));
    sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: good.clone(), axis: Axis::Z }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(!rep.ok);
    let d = at(&sk, &format!("{good}.end")) - at(&sk, &format!("{good}.start"));
    assert!(d.x.abs() < 1e-9 && d.y.abs() < 1e-9, "the other line solved: {d:?}");
    assert!(close(at(&sk, &format!("{bad}.end")), v(0.0, 10.0, 0.0)), "the failing one stays");
}

#[test]
fn a_saved_constraint_cannot_take_another_entity_s_id() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    sk.wire_constraints.push(WireConstraint {
        id: l.clone(),
        kind: WireConstraintKind::AlongAxis { line: l.clone(), axis: Axis::X },
        param: None,
        driven: false,
        driven_param: None,
    });
    assert!(sk.validate_wire_constraints().is_err());
    // A direction a hair off an axis is not along it.
    assert_eq!(Axis::along(v(1.0, 1e-5, 0.0)), None);
    assert_eq!(Axis::along(v(0.0, 0.0, -3.0)), Some(Axis::Z));
}

#[test]
fn a_curve_that_cannot_be_rebuilt_holds_back_only_its_own_group() {
    // An arc pulled into a line (as in the test above), and an unrelated line held along Z.
    let mut sk = Sketch::new();
    let a = sk.add_drawn_arc_in(&[v(0.0, 0.0, 0.0), v(5.0, 5.0, 0.0), v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    for end in ["start", "end"] {
        let p = sk.wire_point(&format!("{l}.{end}")).unwrap();
        let at = sk.wire_point_at(&p).unwrap();
        sk.add_wire_constraint(WireConstraintKind::Fix { p, at, exprs: None }).unwrap();
    }
    sk.add_wire_constraint(WireConstraintKind::PointOnLine { p: sk.wire_point(&format!("{a}.through")).unwrap(), line: l.clone() }).unwrap();
    let good = line(&mut sk, v(20.0, 0.0, 0.0), v(21.0, 1.0, 30.0));
    sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: good.clone(), axis: Axis::Z }).unwrap();
    let arc_before = sk.wires[sk.wire_index(&a).unwrap()].clone();
    let rep = sk.solve_wires(None);
    assert!(!rep.ok);
    assert_eq!(sk.wires[sk.wire_index(&a).unwrap()], arc_before, "the arc keeps its shape");
    let d = at(&sk, &format!("{good}.end")) - at(&sk, &format!("{good}.start"));
    assert!(d.x.abs() < 1e-9 && d.y.abs() < 1e-9, "the other line still solved: {d:?}");
}

fn fix_all(sk: &mut Sketch, r: &str) {
    let p = sk.wire_point(r).unwrap();
    let at = sk.wire_point_at(&p).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Fix { p, at, exprs: None }).unwrap();
}

#[test]
fn a_length_dimension_stretches_a_line_along_itself() {
    // A 3-4-5 line from a fixed start, dimensioned to 10: least motion keeps its direction.
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(3.0, 4.0, 0.0));
    fix_all(&mut sk, &format!("{l}.start"));
    let (a, b) = (sk.wire_point(&format!("{l}.start")).unwrap(), sk.wire_point(&format!("{l}.end")).unwrap());
    sk.add_wire_dimension(WireConstraintKind::Distance { a, b, value: 10.0 }, Some("d1".into()), false).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    assert!(close(at(&sk, &format!("{l}.end")), v(6.0, 8.0, 0.0)), "{:?}", at(&sk, &format!("{l}.end")));
    // 6 coordinates, less the fix (3) and the length (1).
    assert_eq!(rep.dof, 2);
}

#[test]
fn an_axis_distance_keeps_its_side() {
    // b lies 7 before a along X: the dimension keeps it before a, at 20.
    let mut sk = Sketch::new();
    let qa = sk.add_drawn_wire_in(&[v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let qb = sk.add_drawn_wire_in(&[v(3.0, 5.0, 1.0)], WireSpace::Component).unwrap();
    fix_all(&mut sk, &qa);
    let (a, b) = (sk.wire_point(&qa).unwrap(), sk.wire_point(&qb).unwrap());
    sk.add_wire_dimension(WireConstraintKind::AxisDistance { a, b, axis: Axis::X, reversed: true, value: 20.0 }, None, false).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    // Only x moves: y and z are free and least motion leaves them.
    assert!(close(at(&sk, &qb), v(-10.0, 5.0, 1.0)), "{:?}", at(&sk, &qb));
}

#[test]
fn an_angle_dimension_turns_the_free_line() {
    // Two lines from a fixed corner, the first fixed along X; the second at 90° after the solve.
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let b = line(&mut sk, v(0.0, 0.0, 0.0), v(5.0, 0.0, 5.0));
    fix_all(&mut sk, &format!("{a}.start"));
    fix_all(&mut sk, &format!("{a}.end"));
    fix_all(&mut sk, &format!("{b}.start"));
    let mut k = sk.angle_kind(&a, &b).unwrap();
    k.set_value(std::f64::consts::FRAC_PI_2);
    sk.add_wire_dimension(k, None, false).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let end = at(&sk, &format!("{b}.end"));
    assert!(end.x.abs() < 1e-7 && end.z > 0.0, "the second line stands square to the first: {end:?}");
    let k = sk.wire_constraints.last().unwrap().kind.clone();
    assert!((sk.measure_wire_dimension(&k).unwrap() - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
}

#[test]
fn a_radius_dimension_resizes_an_arc_through_fixed_ends() {
    // A half circle of radius 5 between fixed ends 10 apart: radius 8 puts the middle point on
    // the circle of radius 8 through the ends.
    let mut sk = Sketch::new();
    let arc = sk.add_drawn_arc_in(&[v(-5.0, 0.0, 0.0), v(0.0, 5.0, 0.0), v(5.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    fix_all(&mut sk, &format!("{arc}.start"));
    fix_all(&mut sk, &format!("{arc}.end"));
    sk.add_wire_dimension(WireConstraintKind::Radius { arc: arc.clone(), value: 8.0 }, None, false).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let w = &sk.wires[sk.wire_index(&arc).unwrap()];
    assert!((w.arc.unwrap().radius - 8.0).abs() < 1e-7, "{:?}", w.arc);
}

#[test]
fn a_point_is_dimensioned_from_a_line_it_need_not_be_beside() {
    // The point is past the line's end, 3 and 4 off it: 5 from the infinite line.
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let q = sk.add_drawn_wire_in(&[v(20.0, 3.0, 4.0)], WireSpace::Component).unwrap();
    fix_all(&mut sk, &format!("{l}.start"));
    fix_all(&mut sk, &format!("{l}.end"));
    let mut k = sk.line_distance_kind(&l, &q).unwrap();
    assert_eq!(sk.line_distance_kind(&q, &l), Some(k.clone()), "either order");
    assert!((sk.measure_wire_dimension(&k).unwrap() - 5.0).abs() < 1e-12);
    k.set_value(10.0);
    sk.add_wire_dimension(k.clone(), None, false).unwrap();
    let rep = sk.solve_wires(None);
    // It slides along the line and turns about it.
    assert!(rep.ok && rep.dof == 2, "{rep:?}");
    assert!(close(at(&sk, &q), v(20.0, 6.0, 8.0)), "straight away from the line: {:?}", at(&sk, &q));
    assert!(sk.add_wire_dimension(k, None, false).is_err(), "a second one");
    let end = sk.wire_point(&format!("{l}.end")).unwrap();
    assert!(sk.add_wire_dimension(WireConstraintKind::LineDistance { p: end, line: l, value: 5.0 }, None, false).is_err());
    // A point drawn on the line still finds its way off it.
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let q = sk.add_drawn_wire_in(&[v(5.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    fix_all(&mut sk, &format!("{l}.start"));
    fix_all(&mut sk, &format!("{l}.end"));
    let mut k = sk.line_distance_kind(&q, &l).unwrap();
    k.set_value(2.0);
    sk.add_wire_dimension(k, None, false).unwrap();
    let rep = sk.solve_wires(None);
    let p = at(&sk, &q);
    assert!(rep.ok && ((p.y * p.y + p.z * p.z).sqrt() - 2.0).abs() < 1e-7, "{rep:?} {p:?}");
}

#[test]
fn points_lines_arcs_and_splines_are_held_symmetric_across_a_plane() {
    let mirrored = |p: Vec3| v(-p.x, p.y, p.z);
    let plane = PlaneOf::Origin(OriginPlane::Yz);
    let hold = |sk: &mut Sketch, a: &str, b: &str| {
        for k in sk.symmetric_kinds(a, b, &plane).unwrap() {
            sk.add_wire_constraint(k).unwrap();
        }
        let rep = sk.solve_wires(None);
        assert!(rep.ok, "{rep:?}");
        rep.dof
    };
    let fit = |sk: &Sketch, id: &str| sk.wires[sk.wire_index(id).unwrap()].fit.clone();
    // A line drawn the other way round pairs with the end it is nearest to.
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(10.0, 0.0, 0.0), v(40.0, 5.0, 20.0));
    let b = line(&mut sk, v(-38.0, 6.0, 19.0), v(-11.0, 1.0, 1.0));
    fix_all(&mut sk, &format!("{a}.start"));
    fix_all(&mut sk, &format!("{a}.end"));
    assert_eq!(hold(&mut sk, &a, &b), 0);
    assert!(close(at(&sk, &format!("{b}.end")), v(-10.0, 0.0, 0.0)) && close(at(&sk, &format!("{b}.start")), v(-40.0, 5.0, 20.0)));
    // An arc and a spline, neither fixed: either may move, and they end as mirror images.
    let mut sk = Sketch::new();
    let a = sk.add_drawn_arc_in(&[v(10.0, 0.0, 0.0), v(20.0, 10.0, 3.0), v(30.0, 0.0, 6.0)], WireSpace::Component).unwrap();
    let b = sk.add_drawn_arc_in(&[v(-11.0, 0.0, 0.0), v(-20.0, 9.0, 3.0), v(-31.0, 1.0, 6.0)], WireSpace::Component).unwrap();
    hold(&mut sk, &a, &b);
    assert!(fit(&sk, &a).iter().zip(fit(&sk, &b)).all(|(p, q)| mirrored(*p).dist(q) < 1e-6));
    let points = [v(5.0, 0.0, 0.0), v(9.0, 4.0, 2.0), v(15.0, 5.0, 9.0), v(20.0, 0.0, 9.0)];
    let c = sk.add_drawn_wire_in(&points, WireSpace::Component).unwrap();
    let d = sk.add_drawn_wire_in(&points.map(|p| mirrored(p) + v(1.0, 1.0, -1.0)), WireSpace::Component).unwrap();
    hold(&mut sk, &c, &d);
    assert!(fit(&sk, &c).iter().zip(fit(&sk, &d)).all(|(p, q)| mirrored(*p).dist(q) < 1e-6));
    // Curves of different kinds do not pair, and a point is no pair with itself.
    assert!(sk.symmetric_kinds(&a, &c, &plane).is_none());
    let p = sk.wire_point(&format!("{a}.start")).unwrap();
    assert!(sk.add_wire_constraint(WireConstraintKind::Symmetric { a: p.clone(), b: p, plane }).is_err());
}

#[test]
fn a_diameter_and_an_arc_length_resize_an_arc_through_fixed_ends() {
    // Half a turn of radius 5 between fixed ends 10 apart, so 5π long.
    let half = || {
        let mut sk = Sketch::new();
        let arc = sk.add_drawn_arc_in(&[v(-5.0, 0.0, 0.0), v(0.0, 5.0, 0.0), v(5.0, 0.0, 0.0)], WireSpace::Component).unwrap();
        fix_all(&mut sk, &format!("{arc}.start"));
        fix_all(&mut sk, &format!("{arc}.end"));
        (sk, arc)
    };
    let shape = |sk: &Sketch, arc: &str| sk.wires[sk.wire_index(arc).unwrap()].arc.unwrap();
    let (mut sk, arc) = half();
    let length = sk.measure_wire_dimension(&WireConstraintKind::ArcLength { arc: arc.clone(), value: 0.0 }).unwrap();
    assert!((length - 5.0 * std::f64::consts::PI).abs() < 1e-9, "{length}");
    sk.add_wire_dimension(WireConstraintKind::Diameter { arc: arc.clone(), value: 16.0 }, None, false).unwrap();
    assert!(sk.solve_wires(None).ok);
    assert!((shape(&sk, &arc).radius - 8.0).abs() < 1e-7, "{:?}", shape(&sk, &arc));
    // A radius would only repeat or contradict the diameter.
    assert!(sk.add_wire_dimension(WireConstraintKind::Radius { arc, value: 8.0 }, None, false).is_err());
    // Shorter than half a turn, and longer.
    for want in [12.0, 25.0] {
        let (mut sk, arc) = half();
        sk.add_wire_dimension(WireConstraintKind::ArcLength { arc: arc.clone(), value: want }, None, false).unwrap();
        let rep = sk.solve_wires(None);
        assert!(rep.ok, "{want}: {rep:?}");
        let made = shape(&sk, &arc);
        let length = made.radius * crate::arc_sweep(&made);
        assert!((length - want).abs() < 1e-6, "{want}: {length}");
    }
    let (mut sk, arc) = half();
    assert!(sk.add_wire_dimension(WireConstraintKind::ArcLength { arc: arc.clone(), value: 0.0 }, None, false).is_err());
    // The whole arc's length would not fit its pieces.
    sk.add_wire_dimension(WireConstraintKind::ArcLength { arc: arc.clone(), value: 12.0 }, None, false).unwrap();
    assert!(sk.solve_wires(None).ok);
    let middle = at(&sk, &format!("{arc}.through"));
    let e = sk.break_drawn_wire(&arc, &[middle]).unwrap_err().to_string();
    assert!(e.contains("sets the length"), "{e}");
}

#[test]
fn a_driven_dimension_measures_without_constraining_and_a_second_one_is_refused() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(3.0, 4.0, 12.0));
    let (a, b) = (sk.wire_point(&format!("{l}.start")).unwrap(), sk.wire_point(&format!("{l}.end")).unwrap());
    let d = sk.add_wire_dimension(WireConstraintKind::Distance { a: a.clone(), b: b.clone(), value: 1.0 }, Some("ignored".into()), true).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok && rep.dof == 6, "a driven dimension takes no freedom: {rep:?}");
    let c = sk.wire_constraints.iter().find(|c| c.id == d).unwrap();
    assert!(c.driven && c.param.is_none());
    assert!((c.kind.value().unwrap() - 13.0).abs() < 1e-9, "it measures the 3-4-12 line: 13");
    let e = sk.add_wire_dimension(WireConstraintKind::Distance { a: b.clone(), b: a.clone(), value: 13.0 }, None, false).unwrap_err().to_string();
    assert!(e.contains(&d), "{e}");
    // What holds is what a move or an edit must keep: the driving constraints and dimensions,
    // never a measurement.
    let fix = sk.add_wire_constraint(WireConstraintKind::Fix { p: a.clone(), at: v(0.0, 0.0, 0.0), exprs: None }).unwrap();
    let rise = sk
        .add_wire_dimension(WireConstraintKind::AxisDistance { a: a.clone(), b: b.clone(), axis: Axis::Z, reversed: false, value: 12.0 }, None, false)
        .unwrap();
    assert!(sk.solve_wires(None).ok);
    assert_eq!(sk.wire_constraints_holding(), [fix, rise].into_iter().collect(), "{d} is driven");
    // Out-of-range values are refused.
    let arc = sk.add_drawn_arc_in(&[v(-5.0, 0.0, 0.0), v(0.0, 5.0, 0.0), v(5.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    assert!(sk.add_wire_dimension(WireConstraintKind::Radius { arc, value: -1.0 }, None, false).is_err());
    assert_eq!(sk.dimension_params().len(), 0);
}

/// An angle dimension of `value` degrees between lines `a` and `b`, as `sketch.dimension` adds it.
fn angle(sk: &mut Sketch, a: &str, b: &str, value: f64) -> String {
    let mut k = sk.angle_kind(a, b).unwrap();
    k.set_value(value.to_radians());
    sk.add_wire_dimension(k, None, false).unwrap()
}

#[test]
fn an_angle_at_a_joint_is_the_corner_and_turns_parallel_lines_apart() {
    // A bracket: two lines from one corner, drawn parallel (both along X). 60° opens the corner
    // to 60°, not 120°, though the second line runs back towards the first's start.
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(10.0, 0.0, 0.0), v(0.0, 0.0, 0.0));
    let b = line(&mut sk, v(10.0, 0.0, 0.0), v(20.0, 0.0, 0.0));
    sk.join_drawn_ends(std::slice::from_ref(&b)).unwrap();
    fix_all(&mut sk, &format!("{a}.start"));
    fix_all(&mut sk, &format!("{a}.end"));
    let k = angle(&mut sk, &a, &b, 60.0);
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "the parallel start is nudged off: {rep:?}");
    let kind = sk.wire_constraints.iter().find(|c| c.id == k).unwrap().kind.clone();
    assert!((sk.measure_wire_dimension(&kind).unwrap() - 60f64.to_radians()).abs() < 1e-9);
    let (corner, tip, far) = (at(&sk, &format!("{b}.start")), at(&sk, &format!("{b}.end")), at(&sk, &format!("{a}.end")));
    let (u, w) = (far - corner, tip - corner);
    assert!((u.dot(w) / (u.len() * w.len()) - 0.5).abs() < 1e-9, "the corner's own angle is 60°");
    // The leg turns: it keeps about its length, in the plane it was nudged into.
    assert!((w.len() - 10.0).abs() < 2.0, "leg {} long", w.len());
}

#[test]
fn angles_of_0_and_180_degrees_hold_lines_parallel_either_way() {
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let b = line(&mut sk, v(0.0, 5.0, 0.0), v(8.0, 9.0, 3.0));
    let c = line(&mut sk, v(0.0, -5.0, 0.0), v(-8.0, -7.0, 1.0));
    fix_all(&mut sk, &format!("{a}.start"));
    fix_all(&mut sk, &format!("{a}.end"));
    fix_all(&mut sk, &format!("{b}.start"));
    fix_all(&mut sk, &format!("{c}.start"));
    angle(&mut sk, &a, &b, 0.0);
    angle(&mut sk, &a, &c, 180.0);
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let (db, dc) = (at(&sk, &format!("{b}.end")) - at(&sk, &format!("{b}.start")), at(&sk, &format!("{c}.end")) - at(&sk, &format!("{c}.start")));
    assert!(db.y.abs() < 1e-9 && db.z.abs() < 1e-9 && db.x > 0.0, "{db:?}");
    assert!(dc.y.abs() < 1e-9 && dc.z.abs() < 1e-9 && dc.x < 0.0, "{dc:?}");
    // Each end keeps its length along the line: one freedom each.
    assert_eq!(rep.dof, 2);
}

#[test]
fn a_driven_dimension_takes_any_number_it_measures_and_opens_again() {
    // A driven distance of 1.5 km and a driven radius of an arc squeezed nearly flat.
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(1.5e6, 0.0, 0.0));
    let arc = sk.add_drawn_arc_in(&[v(0.0, 0.0, 0.0), v(5.0, 1e-3, 0.0), v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let (s, e) = (sk.wire_point(&format!("{l}.start")).unwrap(), sk.wire_point(&format!("{l}.end")).unwrap());
    let long = sk.add_wire_dimension(WireConstraintKind::Distance { a: s, b: e, value: 0.0 }, None, true).unwrap();
    let r = sk.add_wire_dimension(WireConstraintKind::Radius { arc: arc.clone(), value: 0.0 }, None, true).unwrap();
    assert!(sk.solve_wires(None).ok);
    let value = |sk: &Sketch, id: &str| sk.wire_constraints.iter().find(|c| c.id == id).and_then(|c| c.kind.value()).unwrap();
    assert!((value(&sk, &long) - 1.5e6).abs() < 1e-6);
    assert!(value(&sk, &r) > 1e3, "{}", value(&sk, &r));
    let back: Sketch = serde_json::from_str(&serde_json::to_string(&sk).unwrap()).unwrap();
    back.validate_wire_constraints().unwrap();
    // A driving distance that long is refused.
    let (s, e) = (sk.wire_point(&format!("{l}.start")).unwrap(), sk.wire_point(&format!("{l}.end")).unwrap());
    sk.remove_wire_constraints(std::slice::from_ref(&long));
    assert!(sk.add_wire_dimension(WireConstraintKind::Distance { a: s, b: e, value: 1.5e6 }, None, false).is_err());
}

#[test]
fn an_angle_stalled_beside_a_solved_distance_is_still_turned() {
    // Two lines meeting at a fixed corner, drawn parallel and long; one also carries a length that
    // holds to rounding only (an oblique 1000 mm). The angle's stalled start must still open.
    let mut sk = Sketch::new();
    let dir = v(3.0, 4.0, 12.0) * (1.0 / 13.0);
    let a = line(&mut sk, v(0.0, 0.0, 0.0), dir * 1000.0);
    let b = line(&mut sk, v(0.0, 0.0, 0.0), dir * 700.0);
    sk.join_drawn_ends(std::slice::from_ref(&b)).unwrap();
    fix_all(&mut sk, &format!("{a}.start"));
    fix_all(&mut sk, &format!("{a}.end"));
    let (s, e) = (sk.wire_point(&format!("{b}.start")).unwrap(), sk.wire_point(&format!("{b}.end")).unwrap());
    sk.add_wire_dimension(WireConstraintKind::Distance { a: s, b: e, value: 700.0 }, None, false).unwrap();
    angle(&mut sk, &a, &b, 40.0);
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let w = at(&sk, &format!("{b}.end"));
    assert!((w.len() - 700.0).abs() < 1e-6 && (w.dot(dir) / w.len() - 40f64.to_radians().det_cos()).abs() < 1e-9, "{w:?}");
}

#[test]
fn an_angle_beside_a_length_solves_at_building_scale() {
    // Lines 1 to 20 m long, a hair off parallel, the free one also holding its length.
    for l in [1000.0f64, 5000.0, 20000.0] {
        let mut sk = Sketch::new();
        let a = line(&mut sk, v(0.0, 0.0, 0.0), v(l, 0.0, 0.0));
        let b = line(&mut sk, v(0.0, l / 2.0, 0.0), v(l, l / 2.0, 1e-10 * l));
        fix_all(&mut sk, &format!("{a}.start"));
        fix_all(&mut sk, &format!("{a}.end"));
        fix_all(&mut sk, &format!("{b}.start"));
        let (s, e) = (sk.wire_point(&format!("{b}.start")).unwrap(), sk.wire_point(&format!("{b}.end")).unwrap());
        sk.add_wire_dimension(WireConstraintKind::Distance { a: s, b: e, value: l }, None, false).unwrap();
        let k = angle(&mut sk, &a, &b, 50.0);
        let rep = sk.solve_wires(None);
        assert!(rep.ok, "{l}: {rep:?}");
        let kind = sk.wire_constraints.iter().find(|c| c.id == k).unwrap().kind.clone();
        assert!((sk.measure_wire_dimension(&kind).unwrap() - 50f64.to_radians()).abs() < 1e-9, "{l}");
    }
}

#[test]
fn parallel_perpendicular_and_equal_hold_between_free_lines() {
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let b = line(&mut sk, v(0.0, 5.0, 0.0), v(8.0, 6.0, 2.0));
    let c = line(&mut sk, v(0.0, 0.0, 0.0), v(1.0, 9.0, 3.0));
    for end in ["start", "end"] {
        fix_all(&mut sk, &format!("{a}.{end}"));
    }
    fix_all(&mut sk, &format!("{b}.start"));
    fix_all(&mut sk, &format!("{c}.start"));
    sk.add_wire_constraint(WireConstraintKind::Parallel { a: a.clone(), b: b.clone() }).unwrap();
    sk.add_wire_constraint(sk.equal_kind(&a, &b).unwrap()).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Perpendicular { a: a.clone(), b: c.clone() }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    // b runs along X from its fixed start, as long as a: it ends at (10, 5, 0).
    assert!(close(at(&sk, &format!("{b}.end")), v(10.0, 5.0, 0.0)), "{:?}", at(&sk, &format!("{b}.end")));
    assert!(at(&sk, &format!("{c}.end")).x.abs() < 1e-7, "c stands square to a");
}

#[test]
fn collinear_puts_the_second_line_on_the_first() {
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let b = line(&mut sk, v(20.0, 3.0, 4.0), v(30.0, 3.0, 4.0));
    for end in ["start", "end"] {
        fix_all(&mut sk, &format!("{a}.{end}"));
    }
    sk.add_wire_constraint(WireConstraintKind::Collinear { a: a.clone(), b: b.clone() }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    for end in ["start", "end"] {
        let q = at(&sk, &format!("{b}.{end}"));
        assert!(q.y.abs() < 1e-7 && q.z.abs() < 1e-7, "{q:?}");
    }
}

#[test]
fn a_line_turns_tangent_to_the_arc_it_leaves() {
    // A quarter arc from (10,0,0) round to (0,10,0) about the origin, fixed; a line leaving its
    // end. Tangent there means running along -X, square to the radius (0,10,0).
    let mut sk = Sketch::new();
    let d = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    let arc = sk.add_drawn_arc_in(&[v(10.0, 0.0, 0.0), v(d, d, 0.0), v(0.0, 10.0, 0.0)], WireSpace::Component).unwrap();
    for k in 0..3 {
        fix_all(&mut sk, &format!("{arc}.{k}"));
    }
    let l = line(&mut sk, v(0.0, 10.0, 0.0), v(-8.0, 13.0, 1.0));
    let k = sk.tangent_kind(&l, &arc).expect("they meet");
    sk.add_wire_constraint(k).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let end = at(&sk, &format!("{l}.end"));
    assert!((end.y - 10.0).abs() < 1e-7 && end.z.abs() < 1e-7 && end.x < 0.0, "{end:?}");
    assert!(close(at(&sk, &format!("{l}.start")), v(0.0, 10.0, 0.0)));
    // A line that does not touch the arc has no tangent to take.
    let far = line(&mut sk, v(50.0, 50.0, 0.0), v(60.0, 50.0, 0.0));
    assert!(sk.tangent_kind(&far, &arc).is_none());
}

#[test]
fn plane_relations_and_dimensions_use_the_origin_planes() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 1.0, 7.0));
    fix_all(&mut sk, &format!("{l}.start"));
    // Parallel to XY: the end comes down to z = 0.
    sk.add_wire_constraint(WireConstraintKind::ParallelToPlane { line: l.clone(), plane: OriginPlane::Xy.into() }).unwrap();
    let q = sk.add_drawn_wire_in(&[v(3.0, 4.0, 5.0)], WireSpace::Component).unwrap();
    sk.add_wire_constraint(WireConstraintKind::OnPlane { p: sk.wire_point(&q).unwrap(), plane: OriginPlane::Yz.into() }).unwrap();
    let r = sk.add_drawn_wire_in(&[v(1.0, -2.0, 3.0)], WireSpace::Component).unwrap();
    let dist = WireConstraintKind::PlaneDistance { p: sk.wire_point(&r).unwrap(), plane: OriginPlane::Xz.into(), reversed: true, value: 6.0 };
    sk.add_wire_dimension(dist, None, false).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    assert!(at(&sk, &format!("{l}.end")).z.abs() < 1e-7);
    assert!(close(at(&sk, &q), v(0.0, 4.0, 5.0)), "onto YZ: {:?}", at(&sk, &q));
    assert!(close(at(&sk, &r), v(1.0, -6.0, 3.0)), "6 behind XZ: {:?}", at(&sk, &r));
    // A line at 30° to XY, measured.
    let m = line(&mut sk, v(0.0, 0.0, 0.0), v(3.0f64.sqrt(), 0.0, 1.0));
    let k = WireConstraintKind::PlaneAngle { line: m, plane: OriginPlane::Xy.into(), reversed: false, value: 0.0 };
    assert!((sk.measure_wire_dimension(&k).unwrap() - std::f64::consts::FRAC_PI_6).abs() < 1e-12);
    assert_eq!(OriginPlane::from_name("ZX"), Some(OriginPlane::Xz));
}

#[test]
fn angles_to_a_plane_drive_from_lying_in_it_to_standing_square() {
    // Three lines from fixed starts: one lying in XY driven to 80°, one at 30° driven to 0°, one
    // upright held at 90°.
    let mut sk = Sketch::new();
    let flat = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let slope = line(&mut sk, v(0.0, 5.0, 0.0), v(3.0f64.sqrt() * 5.0, 5.0, 5.0));
    let up = line(&mut sk, v(0.0, 9.0, 0.0), v(0.1, 9.0, 10.0));
    for l in [&flat, &slope, &up] {
        fix_all(&mut sk, &format!("{l}.start"));
    }
    for (l, deg) in [(&flat, 80.0), (&slope, 0.0), (&up, 90.0)] {
        let k = WireConstraintKind::PlaneAngle { line: l.clone(), plane: OriginPlane::Xy.into(), reversed: false, value: f64::to_radians(deg) };
        sk.add_wire_dimension(k, None, false).unwrap();
    }
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "the flat start is nudged off the plane: {rep:?}");
    let dir = |l: &str| {
        let d = at(&sk, &format!("{l}.end")) - at(&sk, &format!("{l}.start"));
        d * (1.0 / d.len())
    };
    assert!((dir(&flat).z - 80f64.to_radians().det_sin()).abs() < 1e-9, "{:?}", dir(&flat));
    assert!(dir(&slope).z.abs() < 1e-9, "{:?}", dir(&slope));
    assert!((dir(&up).z - 1.0).abs() < 1e-9, "{:?}", dir(&up));
}

#[test]
fn perpendicular_turns_lines_that_start_parallel() {
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let b = line(&mut sk, v(0.0, 5.0, 0.0), v(10.0, 5.0, 0.0));
    fix_all(&mut sk, &format!("{a}.start"));
    fix_all(&mut sk, &format!("{a}.end"));
    fix_all(&mut sk, &format!("{b}.start"));
    sk.add_wire_constraint(WireConstraintKind::Perpendicular { a: a.clone(), b: b.clone() }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let d = at(&sk, &format!("{b}.end")) - at(&sk, &format!("{b}.start"));
    assert!(d.x.abs() < 1e-9 && d.len() > 1.0, "{d:?}");
}

#[test]
fn a_tangent_line_leaves_the_arc_the_way_it_runs_and_never_folds_back() {
    // A quarter arc from (10, 0) to (0, 10) about the origin, in XY. At its end it runs on in −X.
    let mut sk = Sketch::new();
    let h = std::f64::consts::FRAC_1_SQRT_2 * 10.0;
    let arc = sk.add_drawn_arc_in(&[v(10.0, 0.0, 0.0), v(h, h, 0.0), v(0.0, 10.0, 0.0)], WireSpace::Component).unwrap();
    // A line from the arc's end drawn back over the arc (a cusp if it were only parallel).
    let l = line(&mut sk, v(0.0, 10.0, 0.0), v(8.0, 10.5, 0.0));
    sk.join_drawn_ends(std::slice::from_ref(&l)).unwrap();
    for i in 0..3 {
        fix_all(&mut sk, &format!("{arc}.{i}"));
    }
    let k = sk.tangent_kind(&l, &arc).unwrap();
    sk.add_wire_constraint(k).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let d = at(&sk, &format!("{l}.end")) - at(&sk, &format!("{l}.start"));
    assert!(d.x < 0.0 && d.y.abs() < 1e-9 && d.z.abs() < 1e-9, "runs on in −X: {d:?}");
}

#[test]
fn equal_arcs_hold_one_radius_survive_a_save_and_go_with_an_arc() {
    let mut sk = Sketch::new();
    let a = sk.add_drawn_arc_in(&[v(0.0, 0.0, 0.0), v(5.0, 5.0, 0.0), v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let b = sk.add_drawn_arc_in(&[v(0.0, 20.0, 0.0), v(3.0, 23.0, 0.0), v(6.0, 20.0, 0.0)], WireSpace::Component).unwrap();
    for i in 0..3 {
        fix_all(&mut sk, &format!("{a}.{i}"));
    }
    fix_all(&mut sk, &format!("{b}.start"));
    fix_all(&mut sk, &format!("{b}.end"));
    let k = sk.equal_kind(&a, &b).unwrap();
    assert!(matches!(k, WireConstraintKind::Equal { arcs: true, .. }));
    let id = sk.add_wire_constraint(k).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let radius = |sk: &Sketch, arc: &str| sk.measure_wire_dimension(&WireConstraintKind::Radius { arc: arc.to_string(), value: 0.0 }).unwrap();
    assert!((radius(&sk, &a) - radius(&sk, &b)).abs() < 1e-7 && (radius(&sk, &a) - 5.0).abs() < 1e-9);
    // Saved, the ids stay plain wire ids.
    let text = serde_json::to_string(&sk.wire_constraints).unwrap();
    assert!(text.contains("\"arcs\":true") && !text.contains("arc:"), "{text}");
    let back: Sketch = serde_json::from_str(&serde_json::to_string(&sk).unwrap()).unwrap();
    assert_eq!(back.wire_constraints, sk.wire_constraints);
    back.validate_wire_constraints().unwrap();
    sk.remove_wires(std::slice::from_ref(&b));
    assert!(sk.wire_constraints.iter().all(|c| c.id != id));
}

#[test]
fn no_constraint_reads_more_points_than_its_jacobian_holds() {
    let p = |w: &str| WirePoint { wire: w.into(), index: 0 };
    let kinds = [
        WireConstraintKind::Equal { a: "a".into(), b: "b".into(), arcs: true },
        WireConstraintKind::Tangent { line: "l".into(), arc: "a".into(), line_end: 0, arc_end: 0 },
        WireConstraintKind::Collinear { a: "a".into(), b: "b".into() },
        WireConstraintKind::Angle { a: "a".into(), b: "b".into(), a_reversed: false, b_reversed: false, value: 1.0 },
        WireConstraintKind::PointOnLine { p: p("q"), line: "l".into() },
        WireConstraintKind::PlaneDistance { p: p("q"), plane: OriginPlane::Xy.into(), reversed: false, value: 1.0 },
    ];
    for k in kinds {
        assert!(3 * k.points().len() <= dual::N, "{k:?}");
    }
}

#[test]
fn perpendicular_turns_lines_a_hair_off_parallel_beside_a_length() {
    // 1e-10 rad off parallel: too little for a step to register, too much for a zero gradient.
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(0.0, 0.0, 0.0), v(5000.0, 0.0, 0.0));
    let b = line(&mut sk, v(0.0, 2500.0, 0.0), v(5000.0, 2500.0, 5e-7));
    fix_all(&mut sk, &format!("{a}.start"));
    fix_all(&mut sk, &format!("{a}.end"));
    fix_all(&mut sk, &format!("{b}.start"));
    let (s, e) = (sk.wire_point(&format!("{b}.start")).unwrap(), sk.wire_point(&format!("{b}.end")).unwrap());
    sk.add_wire_dimension(WireConstraintKind::Distance { a: s, b: e, value: 5000.0 }, None, false).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Perpendicular { a: a.clone(), b: b.clone() }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let d = at(&sk, &format!("{b}.end")) - at(&sk, &format!("{b}.start"));
    assert!(d.x.abs() < 1e-6 && (d.len() - 5000.0).abs() < 1e-6, "{d:?}");
}

#[test]
fn equal_arcs_from_a_semicircle_follow_a_radius() {
    // b starts as a semicircle (its least radius for that chord): its through point must move.
    let mut sk = Sketch::new();
    let a = sk.add_drawn_arc_in(&[v(0.0, 0.0, 0.0), v(3.0, 3.0, 0.0), v(6.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let b = sk.add_drawn_arc_in(&[v(0.0, 20.0, 0.0), v(3.0, 23.0, 0.0), v(6.0, 20.0, 0.0)], WireSpace::Component).unwrap();
    for arc in [&a, &b] {
        fix_all(&mut sk, &format!("{arc}.start"));
        fix_all(&mut sk, &format!("{arc}.end"));
    }
    sk.add_wire_dimension(WireConstraintKind::Radius { arc: a.clone(), value: 5.0 }, None, false).unwrap();
    sk.add_wire_constraint(sk.equal_kind(&a, &b).unwrap()).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let radius = |arc: &str| sk.measure_wire_dimension(&WireConstraintKind::Radius { arc: arc.to_string(), value: 0.0 }).unwrap();
    assert!((radius(&a) - 5.0).abs() < 1e-7 && (radius(&b) - 5.0).abs() < 1e-7, "{} {}", radius(&a), radius(&b));
}

#[test]
fn a_tangent_at_the_arc_s_start_from_the_line_s_end_runs_back_before_it() {
    // The quarter arc from (10, 0) runs on past its start in −Y; a line ending there leaves it so.
    let mut sk = Sketch::new();
    let h = std::f64::consts::FRAC_1_SQRT_2 * 10.0;
    let arc = sk.add_drawn_arc_in(&[v(10.0, 0.0, 0.0), v(h, h, 0.0), v(0.0, 10.0, 0.0)], WireSpace::Component).unwrap();
    let l = line(&mut sk, v(11.0, -8.0, 0.5), v(10.0, 0.0, 0.0));
    sk.join_drawn_ends(std::slice::from_ref(&l)).unwrap();
    for i in 0..3 {
        fix_all(&mut sk, &format!("{arc}.{i}"));
    }
    let k = sk.tangent_kind(&l, &arc).unwrap();
    assert!(matches!(k, WireConstraintKind::Tangent { line_end: 1, arc_end: 0, .. }), "{k:?}");
    sk.add_wire_constraint(k).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let d = at(&sk, &format!("{l}.start")) - at(&sk, &format!("{l}.end"));
    assert!(d.y < 0.0 && d.x.abs() < 1e-9 && d.z.abs() < 1e-9, "{d:?}");
}

/// A 3D curve included from the model (a link's wire), with its exact curve.
fn included(sk: &mut Sketch, pts: &[Vec3], curve: Option<solidcraft_kernel::api::record::brep::Curve>) -> String {
    let source = crate::LinkSource::Edge { body: "Body1".into(), at: pts[0] };
    let link = sk.add_link_with_wires(crate::LinkKind::Include, source, &[], &[pts.to_vec()]).unwrap();
    if let Some(curve) = curve {
        sk.set_link_wire_curves(&link, &[vec![crate::WireCurve { curve, interval: [0.0, 1.0] }]]).unwrap();
    }
    sk.wires.iter().find(|w| w.link.as_deref() == Some(link.as_str())).unwrap().id.clone()
}

#[test]
fn a_drawn_point_is_held_to_an_included_model_edge_its_end_line_and_circle() {
    use solidcraft_kernel::api::record::brep::{Curve, Frame};
    let mut sk = Sketch::new();
    // A straight model edge from (0,0,10) to (50,0,10), and a circular one of radius 20 about
    // (0,0,30) in a plane parallel to XY.
    let straight = Curve::Line { start: [0.0, 0.0, 10.0], end: [50.0, 0.0, 10.0] };
    let edge = included(&mut sk, &[v(0.0, 0.0, 10.0), v(50.0, 0.0, 10.0)], Some(straight));
    let rim_pts: Vec<Vec3> = (0..=16)
        .map(|k| {
            let t = k as f64 * std::f64::consts::TAU / 16.0;
            v(20.0 * t.det_cos(), 20.0 * t.det_sin(), 30.0)
        })
        .collect();
    let circle = Curve::Circle { frame: Frame { origin: [0.0, 0.0, 30.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 20.0 };
    let rim = included(&mut sk, &rim_pts, Some(circle));
    let a = line(&mut sk, v(1.0, 2.0, 12.0), v(30.0, 5.0, 15.0));
    let q = sk.add_drawn_wire_in(&[v(3.0, 25.0, 31.0)], WireSpace::Component).unwrap();
    // a's start on the edge's end, a's end on the edge's line, q on the rim.
    let edge_start = sk.point_operand(&format!("{edge}.start")).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Coincident { a: sk.wire_point(&format!("{a}.start")).unwrap(), b: edge_start }).unwrap();
    sk.add_wire_constraint(WireConstraintKind::PointOnLine { p: sk.wire_point(&format!("{a}.end")).unwrap(), line: edge.clone() }).unwrap();
    sk.add_wire_constraint(WireConstraintKind::PointOnCurve { p: sk.wire_point(&q).unwrap(), curve: rim.clone() }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    assert!(close(at(&sk, &format!("{a}.start")), v(0.0, 0.0, 10.0)));
    let end = at(&sk, &format!("{a}.end"));
    assert!(end.y.abs() < 1e-7 && (end.z - 10.0).abs() < 1e-7, "{end:?}");
    let qa = at(&sk, &q);
    assert!((qa.z - 30.0).abs() < 1e-7 && ((qa.x * qa.x + qa.y * qa.y).sqrt() - 20.0).abs() < 1e-7, "{qa:?}");
    // The included curves never move: a's start is held, its end slides along the edge's line
    // (1 freedom), q runs round the rim (1 freedom).
    assert_eq!(rep.dof, 2);
    // A distance from the model edge's end: 10 along the line from (50,0,10).
    let from = sk.point_operand(&format!("{edge}.end")).unwrap();
    let to = sk.wire_point(&format!("{a}.end")).unwrap();
    sk.add_wire_dimension(WireConstraintKind::Distance { a: from, b: to, value: 10.0 }, None, false).unwrap();
    assert!(sk.solve_wires(None).ok);
    let end = at(&sk, &format!("{a}.end"));
    assert!(close(end, v(40.0, 0.0, 10.0)) || close(end, v(60.0, 0.0, 10.0)), "{end:?}");
}

#[test]
fn a_drawn_point_is_held_to_the_sketchs_own_2d_point_line_and_circle() {
    use cad_values::Vec2;
    let mut sk = Sketch::new();
    // The sketch on a plane 10 above XY, its x along world X and y along world Y.
    sk.frame = crate::model::SketchFrame(cad_values::Plane::new(v(0.0, 0.0, 10.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0)));
    let p2 = sk.add_point(Vec2::new(5.0, 5.0), None).unwrap();
    let p2 = sk.points[p2].id.clone();
    let l2 = sk.add_line(Vec2::new(0.0, 20.0), Vec2::new(10.0, 20.0), None, None, None).unwrap();
    let l2 = sk.curves[l2].id.clone();
    let c2 = sk.add_circle(Vec2::new(40.0, 0.0), 8.0, None, None).unwrap();
    let c2 = sk.curves[c2].id.clone();
    let a = line(&mut sk, v(4.0, 6.0, 30.0), v(3.0, 22.0, 31.0));
    let q = sk.add_drawn_wire_in(&[v(45.0, 3.0, 14.0)], WireSpace::Component).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Coincident { a: sk.wire_point(&format!("{a}.start")).unwrap(), b: sk.point_operand(&p2).unwrap() })
        .unwrap();
    sk.add_wire_constraint(WireConstraintKind::PointOnLine { p: sk.wire_point(&format!("{a}.end")).unwrap(), line: l2.clone() }).unwrap();
    sk.add_wire_constraint(WireConstraintKind::PointOnCurve { p: sk.wire_point(&q).unwrap(), curve: c2.clone() }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    assert!(close(at(&sk, &format!("{a}.start")), v(5.0, 5.0, 10.0)), "{:?}", at(&sk, &format!("{a}.start")));
    let end = at(&sk, &format!("{a}.end"));
    assert!((end.y - 20.0).abs() < 1e-7 && (end.z - 10.0).abs() < 1e-7, "on the 2D line, in the sketch plane: {end:?}");
    let qa = at(&sk, &q);
    assert!((qa.z - 10.0).abs() < 1e-7 && (((qa.x - 40.0).det_powi(2) + qa.y * qa.y).sqrt() - 8.0).abs() < 1e-7, "{qa:?}");
    // Without the sketch's plane the 2D geometry has no place: the constraints do not solve.
    sk.frame = crate::model::SketchFrame(None);
    let rep = sk.solve_wires(None);
    assert!(!rep.ok && rep.failing.len() == 3, "{rep:?}");
}

#[test]
fn equal_takes_included_model_edges_and_2d_curves() {
    use cad_values::Vec2;
    use solidcraft_kernel::api::record::brep::{Curve, Frame};
    let mut sk = Sketch::new();
    sk.frame = crate::model::SketchFrame(cad_values::Plane::new(v(0.0, 0.0, 10.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0)));
    let l2 = sk.add_line(Vec2::new(0.0, 20.0), Vec2::new(12.0, 20.0), None, None, None).unwrap();
    let l2 = sk.curves[l2].id.clone();
    let c2 = sk.add_circle(Vec2::new(40.0, 0.0), 8.0, None, None).unwrap();
    let c2 = sk.curves[c2].id.clone();
    let edge = included(&mut sk, &[v(0.0, 0.0, 10.0), v(50.0, 0.0, 10.0)], Some(Curve::Line { start: [0.0, 0.0, 10.0], end: [50.0, 0.0, 10.0] }));
    let circle = Curve::Circle { frame: Frame { origin: [0.0, 0.0, 30.0], x_axis: [1.0, 0.0, 0.0], y_axis: [0.0, 1.0, 0.0] }, radius: 20.0 };
    let rim = included(&mut sk, &[v(20.0, 0.0, 30.0), v(0.0, 20.0, 30.0), v(-20.0, 0.0, 30.0), v(20.0, 0.0, 30.0)], Some(circle));
    let arc = |sk: &mut Sketch, x: f64| {
        sk.add_drawn_arc_in(&[v(x, 0.0, 0.0), v(x + 10.0, 10.0, 3.0), v(x + 20.0, 0.0, 6.0)], WireSpace::Component).unwrap()
    };
    let (a, b) = (line(&mut sk, v(1.0, 2.0, 12.0), v(30.0, 5.0, 15.0)), line(&mut sk, v(1.0, 9.0, 12.0), v(30.0, 9.0, 19.0)));
    let (c, d) = (arc(&mut sk, 0.0), arc(&mut sk, 100.0));
    // Either order.
    for (x, y) in [(&a, &l2), (&edge, &b), (&c, &c2), (&rim, &d)] {
        let k = sk.equal_kind(x, y).unwrap();
        sk.add_wire_constraint(k).unwrap();
    }
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let length = |sk: &Sketch, id: &str| at(sk, &format!("{id}.start")).dist(at(sk, &format!("{id}.end")));
    assert!((length(&sk, &a) - 12.0).abs() < 1e-7 && (length(&sk, &b) - 50.0).abs() < 1e-7);
    let radius = |sk: &Sketch, id: &str| sk.measure_wire_dimension(&WireConstraintKind::Radius { arc: id.into(), value: 1.0 }).unwrap();
    assert!((radius(&sk, &c) - 8.0).abs() < 1e-6 && (radius(&sk, &d) - 20.0).abs() < 1e-6, "{} {}", radius(&sk, &c), radius(&sk, &d));
    // A line is not equal to a circle, and two fixed curves hold nothing.
    assert!(sk.equal_kind(&a, &c2).is_none() && sk.equal_kind(&edge, &l2).is_none() && sk.equal_kind(&rim, &c2).is_none());
}

#[test]
fn a_drawn_point_is_held_on_a_model_plane_once_it_is_resolved() {
    let mut sk = Sketch::new();
    let q = sk.add_drawn_wire_in(&[v(10.0, 0.0, 10.0)], WireSpace::Component).unwrap();
    // A face plane through (0,0,5) whose normal leans in XZ.
    let source = crate::LinkSource::Face { body: "Body1".into(), at: v(0.0, 0.0, 5.0) };
    let plane = ModelPlane { source, face_name: Some("f1".into()), resolved: None, resolved_face: None };
    let k = sk.add_wire_constraint(WireConstraintKind::OnPlane { p: sk.wire_point(&q).unwrap(), plane: PlaneOf::Model(Box::new(plane)) }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(!rep.ok && rep.failing == vec![k.clone()], "unresolved: {rep:?}");
    let n = v(1.0, 0.0, 1.0) * std::f64::consts::FRAC_1_SQRT_2;
    let resolved = cad_values::Plane::from_normal(v(0.0, 0.0, 5.0), n).unwrap();
    if let Some(PlaneOf::Model(m)) = sk.wire_constraints[0].kind.plane_mut() {
        m.resolved = Some(resolved);
    }
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    assert!((at(&sk, &q) - v(0.0, 0.0, 5.0)).dot(n).abs() < 1e-9, "{:?}", at(&sk, &q));
    // Saved, it keeps the reference and not where it was: it is resolved again on open.
    let text = serde_json::to_string(&sk.wire_constraints).unwrap();
    assert!(text.contains(r#""face_name":"f1""#) && !text.contains("resolved"), "{text}");
    let back: Vec<WireConstraint> = serde_json::from_str(&text).unwrap();
    assert_eq!(back, sk.wire_constraints);
    // Origin planes still save as their names.
    assert_eq!(serde_json::to_string(&PlaneOf::from(OriginPlane::Xz)).unwrap(), r#""xz""#);
}

#[test]
fn constraints_that_move_nothing_or_fix_fixed_geometry_are_refused() {
    let mut sk = Sketch::new();
    let edge = included(&mut sk, &[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)], None);
    let other = included(&mut sk, &[v(0.0, 5.0, 0.0), v(10.0, 5.0, 0.0)], None);
    let s = sk.point_operand(&format!("{edge}.start")).unwrap();
    let e = sk.point_operand(&format!("{other}.end")).unwrap();
    let err = sk.add_wire_constraint(WireConstraintKind::Coincident { a: s.clone(), b: e }).unwrap_err().to_string();
    assert!(err.contains("nothing the 3D sketch can move"), "{err}");
    let err = sk.add_wire_constraint(WireConstraintKind::Fix { p: s, at: Vec3::ZERO, exprs: None }).unwrap_err().to_string();
    assert!(err.contains("only those can be fixed"), "{err}");
    // A curve fixed in the world cannot lean on the sketch's 2D geometry.
    sk.frame = crate::model::SketchFrame(cad_values::Plane::new(Vec3::ZERO, v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0)));
    let p2 = sk.add_point(cad_values::Vec2::new(1.0, 1.0), None).unwrap();
    let p2 = sk.points[p2].id.clone();
    let w = sk.add_drawn_wire_in(&[v(2.0, 2.0, 2.0)], WireSpace::World).unwrap();
    let held = WireConstraintKind::Coincident { a: sk.wire_point(&w).unwrap(), b: sk.point_operand(&p2).unwrap() };
    let err = sk.add_wire_constraint(held).unwrap_err().to_string();
    assert!(err.contains("fixed in the world"), "{err}");
}

#[test]
fn a_rejected_anchor_keeps_its_dependent_group_but_valid_groups_still_commit() {
    let mut sk = Sketch::new();
    sk.frame = crate::model::SketchFrame(Some(cad_values::Plane::XY));
    let reference = sk.add_point(cad_values::Vec2::new(0.0, 0.0), None).unwrap();
    let reference_id = sk.points[reference].id.clone();
    let a = sk.add_drawn_wire_in(&[Vec3::ZERO], WireSpace::Component).unwrap();
    let b = sk.add_drawn_wire_in(&[v(5.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let c = sk.add_drawn_wire_in(&[Vec3::ZERO], WireSpace::Component).unwrap();
    let d = sk.add_drawn_wire_in(&[v(5.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let free = sk.add_drawn_wire_in(&[v(0.0, 0.0, 9.0)], WireSpace::Component).unwrap();
    let p = |wire: &str| WirePoint { wire: wire.to_string(), index: 0 };
    sk.add_wire_constraint(WireConstraintKind::Coincident { a: p(&a), b: sk.point_operand(&reference_id).unwrap() }).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Fix { p: p(&a), at: Vec3::ZERO, exprs: None }).unwrap();
    let dependent = sk
        .add_wire_dimension(WireConstraintKind::AxisDistance { a: p(&a), b: p(&b), axis: Axis::X, reversed: false, value: 5.0 }, None, false)
        .unwrap();
    sk.add_wire_constraint(WireConstraintKind::Fix { p: p(&c), at: Vec3::ZERO, exprs: None }).unwrap();
    sk.add_wire_dimension(WireConstraintKind::AxisDistance { a: p(&c), b: p(&d), axis: Axis::X, reversed: false, value: 8.0 }, None, false).unwrap();
    sk.add_wire_constraint(WireConstraintKind::OnPlane { p: p(&free), plane: OriginPlane::Xy.into() }).unwrap();
    sk.points[reference].pos.x = 10.0;
    let report = sk.solve_wires(None);
    assert!(!report.ok && report.failing.contains(&dependent), "{report:?}");
    assert_eq!(at(&sk, &a), Vec3::ZERO);
    assert_eq!(at(&sk, &b), v(5.0, 0.0, 0.0), "A stays at zero, so B must not commit the trial X=15");
    assert!((at(&sk, &d).x - 8.0).abs() < 1e-7, "valid fixed anchor still drives its group");
    assert!(at(&sk, &free).z.abs() < 1e-7, "independent group still commits");
}

#[test]
fn model_plane_constraints_never_mix_component_planes_with_world_fixed_points() {
    let mut sk = Sketch::new();
    let q = sk.add_drawn_wire_in(&[v(3.0, 4.0, 20.0)], WireSpace::World).unwrap();
    let p = sk.wire_point(&q).unwrap();
    let plane = PlaneOf::Model(Box::new(ModelPlane {
        source: crate::LinkSource::ConstructionPlane { feature: 7 },
        face_name: None,
        resolved_face: None,
        resolved: Some(cad_values::Plane::new(v(0.0, 0.0, 10.0), v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0)).unwrap()),
    }));
    let kind = WireConstraintKind::OnPlane { p: p.clone(), plane };
    let error = sk.add_wire_constraint(kind.clone()).unwrap_err().to_string();
    assert!(error.contains("fixed in the world"), "{error}");
    // A constraint read from an old design must also fail without moving its world point.
    sk.wire_constraints.push(WireConstraint { id: "loaded".into(), kind, param: None, driven: false, driven_param: None });
    let report = sk.solve_wires(None);
    assert!(!report.ok && report.failing == ["loaded"], "{report:?}");
    assert_eq!(at(&sk, &q), v(3.0, 4.0, 20.0));
    sk.wire_constraints.clear();
    sk.add_wire_constraint(WireConstraintKind::OnPlane { p, plane: OriginPlane::Xy.into() }).unwrap();
    assert!(sk.solve_wires(None).ok, "legacy world-origin constraints still solve");
    assert!(at(&sk, &q).z.abs() < 1e-7);
}

#[test]
fn face_dimension_identity_keeps_pick_coordinates_without_accepting_duplicate_picks() {
    let mut sk = Sketch::new();
    let q = sk.add_drawn_wire_in(&[v(0.0, 0.0, 5.0)], WireSpace::Component).unwrap();
    let p = sk.wire_point(&q).unwrap();
    let target = |name: &str, at| {
        PlaneOf::Model(Box::new(ModelPlane {
            source: crate::LinkSource::Face { body: "Body1".into(), at },
            face_name: Some(name.into()),
            resolved_face: Some(if name == "top" { 0 } else { 1 }),
            resolved: Some(cad_values::Plane::XY),
        }))
    };
    sk.add_wire_dimension(
        WireConstraintKind::PlaneDistance { p: p.clone(), plane: target("top", v(1.0, 2.0, 0.0)), reversed: false, value: 5.0 },
        None,
        true,
    )
    .unwrap();
    let duplicate = WireConstraintKind::PlaneDistance { p: p.clone(), plane: target("top", v(8.0, 9.0, 0.0)), reversed: false, value: 5.0 };
    assert!(sk.add_wire_dimension(duplicate, None, true).is_err());
    let mut split_target = target("top", v(8.0, 9.0, 0.0));
    if let PlaneOf::Model(plane) = &mut split_target {
        plane.resolved_face = Some(2);
    }
    sk.add_wire_dimension(WireConstraintKind::PlaneDistance { p: p.clone(), plane: split_target, reversed: false, value: 5.0 }, None, true).unwrap();
    sk.add_wire_dimension(
        WireConstraintKind::PlaneDistance { p, plane: target("bottom", v(8.0, 9.0, 0.0)), reversed: false, value: 5.0 },
        None,
        true,
    )
    .unwrap();
    assert!(matches!(&sk.wire_constraints[0].kind.model_plane().unwrap().source,
        crate::LinkSource::Face { at, .. } if *at == v(1.0,2.0,0.0)));
}

/// Build a perturbed 3D staircase of `segments` joined lines starting at the fixed origin,
/// cycling along +X, +Y, +Z with length 10 mm each (`3 * segments` free unknowns, 0 DOF).
/// Constraints are added in a coprime stride order (valid when `segments` is not a multiple of
/// 37) so the variable numbering is non-sequential, as in interactive 3D sketches.
fn staircase_chain(segments: usize) -> (Sketch, Vec<String>, Vec<Vec3>) {
    const AXES: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];
    let target = |m: usize| v(10.0 * m.div_ceil(3) as f64, 10.0 * ((m + 1) / 3) as f64, 10.0 * (m / 3) as f64);
    let init = |m: usize| {
        let p = target(m);
        if m == 0 {
            p
        } else {
            let f = m as f64;
            p + v(0.8 * (f * 0.7).det_sin(), 0.8 * (f * 1.1).det_cos(), 0.8 * (f * 0.5).det_sin())
        }
    };
    let expected: Vec<Vec3> = (0..=segments).map(target).collect();
    let mut sk = Sketch::new();
    let mut ids = Vec::with_capacity(segments);
    for i in 0..segments {
        let id = line(&mut sk, init(i), init(i + 1));
        if i > 0 {
            let a = sk.wire_point(&format!("{}.end", ids[i - 1])).unwrap();
            let b = sk.wire_point(&format!("{id}.start")).unwrap();
            sk.add_wire_constraint(WireConstraintKind::Coincident { a, b }).unwrap();
        }
        ids.push(id);
    }
    let origin = sk.wire_point(&format!("{}.start", ids[0])).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Fix { p: origin, at: Vec3::ZERO, exprs: None }).unwrap();
    for k in 0..segments {
        let i = (k * 37) % segments;
        let id = &ids[i];
        sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: id.clone(), axis: AXES[i % 3] }).unwrap();
        let a = sk.wire_point(&format!("{id}.start")).unwrap();
        let b = sk.wire_point(&format!("{id}.end")).unwrap();
        sk.add_wire_dimension(WireConstraintKind::Distance { a, b, value: 10.0 }, None, false).unwrap();
    }
    (sk, ids, expected)
}

/// Build the raw LM `WireConstraintKind`s, initial vector `x0`, and expected point positions for
/// the same perturbed 3D staircase of `segments` segments, with unknowns permuted by stride 37.
fn staircase_lm_problem(segments: usize) -> (Vec<WireConstraintKind>, Vec<f64>, Vec<Vec3>) {
    const AXES: [Axis; 3] = [Axis::X, Axis::Y, Axis::Z];
    let target = |m: usize| v(10.0 * m.div_ceil(3) as f64, 10.0 * ((m + 1) / 3) as f64, 10.0 * (m / 3) as f64);
    let init = |m: usize| {
        let p = target(m);
        let f = m as f64;
        p + v(0.8 * (f * 0.7).det_sin(), 0.8 * (f * 1.1).det_cos(), 0.8 * (f * 0.5).det_sin())
    };
    let expected: Vec<Vec3> = (1..=segments).map(target).collect();
    let mut x0 = vec![0.0; 3 * segments];
    for i in 0..segments {
        let var = (i * 37) % segments;
        let coords = xyz(init(i + 1));
        x0[3 * var..3 * var + 3].copy_from_slice(&coords);
    }
    let dummy = WirePoint { wire: String::new(), index: 0 };
    let mut kinds = Vec::with_capacity(2 * segments);
    for i in 0..segments {
        kinds.push(WireConstraintKind::AlongAxis { line: String::new(), axis: AXES[i % 3] });
        kinds.push(WireConstraintKind::Distance { a: dummy.clone(), b: dummy.clone(), value: 10.0 });
    }
    (kinds, x0, expected)
}

fn staircase_blocks(kinds: &[WireConstraintKind], segments: usize) -> Vec<Block<'_>> {
    kinds
        .as_chunks::<2>()
        .0
        .iter()
        .enumerate()
        .flat_map(|(i, pair)| {
            let p0 = if i == 0 { Pt::At(Vec3::ZERO) } else { Pt::Var(((i - 1) * 37) % segments) };
            let p1 = Pt::Var((i * 37) % segments);
            [Block::new("axis", &pair[0], vec![p0, p1]), Block::new("dist", &pair[1], vec![p0, p1])]
        })
        .collect()
}

#[test]
fn sparse_3d_wire_chain_matches_dense_across_threshold() {
    // Both below (n = 30 < 64, dense) and above (n = 90 >= 64, sparse) SPARSE_MIN_VARS.
    for segments in [10usize, 30usize] {
        let (mut sk, ids, expected) = staircase_chain(segments);
        let rep = sk.solve_wires(None);
        assert!(rep.ok, "segments={segments}: {rep:?}");
        assert_eq!(rep.dof, 0, "segments={segments}");
        for (i, id) in ids.iter().enumerate() {
            assert!(close(at(&sk, &format!("{id}.start")), expected[i]), "seg {i} start");
            assert!(close(at(&sk, &format!("{id}.end")), expected[i + 1]), "seg {i} end");
        }
    }
    // Direct A/B parity on n = 90: sparse Cholesky matches dense coordinates and uses far fewer FLOPs.
    let segments = 30;
    let n = 3 * segments;
    let (kinds, x0, expected) = staircase_lm_problem(segments);
    let blocks = staircase_blocks(&kinds, segments);
    let mut dense_work = 0.0;
    let Lm::Done(dense_x) = lm_with_threshold(&blocks, n, &x0, None, &mut dense_work, usize::MAX) else {
        panic!("dense LM did not finish");
    };
    let mut sparse_work = 0.0;
    let Lm::Done(sparse_x) = lm_with_threshold(&blocks, n, &x0, None, &mut sparse_work, SPARSE_MIN_VARS) else {
        panic!("sparse LM did not finish");
    };
    assert!(blocks.iter().all(|b| b.holds(&dense_x)));
    assert!(blocks.iter().all(|b| b.holds(&sparse_x)));
    for (i, want) in expected.iter().enumerate() {
        let var = (i * 37) % segments;
        let pd = Block::at(&dense_x, var);
        let ps = Block::at(&sparse_x, var);
        assert!(close(pd, *want) && close(ps, *want), "point {i}: dense={pd:?} sparse={ps:?} want={want:?}");
        assert!(pd.dist(ps) < 1e-9, "dense vs sparse mismatch at {i}: {pd:?} vs {ps:?}");
    }
    assert!(sparse_work < dense_work / 10.0, "expected sparse work ({sparse_work}) << dense work ({dense_work})");
    // Exercise the `hold` (drag) path above SPARSE_MIN_VARS (n = 90): leave the last length free.
    let (mut sk, ids, expected) = staircase_chain(30);
    let last_id = ids[29].clone();
    sk.wire_constraints.retain(|c| !matches!(&c.kind, WireConstraintKind::Distance { a, .. } if a.wire == last_id));
    let dragged = sk.wire_point(&format!("{last_id}.end")).unwrap();
    let w = sk.wire_index(&last_id).unwrap();
    let pulled = expected[30] + v(0.0, 0.0, 5.0);
    sk.wires[w].fit[1] = pulled;
    let rep = sk.solve_wires(Some(&dragged));
    assert!(rep.ok, "held sparse solve failed: {rep:?}");
    assert_eq!(rep.dof, 1);
    assert!(close(at(&sk, &format!("{last_id}.end")), pulled), "{:?} != {pulled:?}", at(&sk, &format!("{last_id}.end")));
}

#[test]
#[ignore = "A+B benchmark comparing dense vs sparse Cholesky on a 150-point 3D wire chain (n = 450)"]
fn bench_3d_wire_lm_150_point_chain_sparse_vs_dense() {
    use std::time::Instant;

    let segments = 150;
    let n = 3 * segments;
    let (kinds, x0, expected) = staircase_lm_problem(segments);
    let blocks = staircase_blocks(&kinds, segments);

    let t_dense = Instant::now();
    let mut dense_work = 0.0;
    let Lm::Done(dense_x) = lm_with_threshold(&blocks, n, &x0, None, &mut dense_work, usize::MAX) else {
        panic!("dense LM did not finish");
    };
    let dense_ms = t_dense.elapsed().as_secs_f64() * 1e3;

    let t_sparse = Instant::now();
    let mut sparse_work = 0.0;
    let Lm::Done(sparse_x) = lm_with_threshold(&blocks, n, &x0, None, &mut sparse_work, SPARSE_MIN_VARS) else {
        panic!("sparse LM did not finish");
    };
    let sparse_ms = t_sparse.elapsed().as_secs_f64() * 1e3;

    assert!(blocks.iter().all(|b| b.holds(&dense_x)));
    assert!(blocks.iter().all(|b| b.holds(&sparse_x)));
    let max_diff = expected.iter().enumerate().fold(0.0_f64, |acc, (i, want)| {
        let var = (i * 37) % segments;
        let pd = Block::at(&dense_x, var);
        let ps = Block::at(&sparse_x, var);
        assert!(close(pd, *want) && close(ps, *want), "point {i}: dense={pd:?} sparse={ps:?} want={want:?}");
        acc.max(pd.dist(ps))
    });
    assert!(max_diff < 1e-8, "dense vs sparse max_diff={max_diff:e}");
    assert!(sparse_work < dense_work / 50.0, "expected sparse work ({sparse_work}) << dense work ({dense_work})");

    let (mut sk, ids, sk_expected) = staircase_chain(segments);
    let t_e2e = Instant::now();
    let rep = sk.solve_wires_with(None, false);
    let e2e_ms = t_e2e.elapsed().as_secs_f64() * 1e3;
    assert!(rep.ok, "{rep:?}");
    for (i, id) in ids.iter().enumerate() {
        assert!(close(at(&sk, &format!("{id}.end")), sk_expected[i + 1]), "e2e seg {i} end");
    }

    println!(
        "3D wire LM {segments}-point chain (n={n}): dense={dense_ms:.2} ms (work={dense_work:.0} ops) | sparse={sparse_ms:.2} ms (work={sparse_work:.0} ops) | speedup={:.1}x | max_diff={max_diff:.2e} | solve_wires_with(count=false)={e2e_ms:.2} ms",
        dense_ms / sparse_ms.max(1e-9),
    );
}

/// #31004: a 2D point named like `<wire>@<n>` stays that point as a constraint operand.
#[test]
fn a_2d_point_with_an_at_in_its_id_is_not_read_as_a_wire_point() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let id = format!("{l}@1");
    sk.add_point(cad_values::Vec2::new(3.0, 4.0), Some(&id)).unwrap();
    assert_eq!(sk.point_operand(&id), Some(WirePoint { wire: id.clone(), index: 0 }));
    // Without such a point, the `@` form still names the wire's point.
    assert_eq!(sk.point_operand(&format!("{l}@0")), Some(WirePoint { wire: l.clone(), index: 0 }));
}

#[test]
fn a_filleted_3d_corner_tied_to_moved_anchors_solves_with_zero_dof() {
    let mut sk = Sketch::new();
    let p0 = v(0.0, 0.0, -20.0);
    let p1 = v(0.0, 0.0, -10.0);
    let p2 = v(20.0, 0.0, -10.0);
    let l0 = line(&mut sk, p0, p1);
    let l1 = line(&mut sk, p1, p2);
    sk.join_drawn_ends(&[l0.clone(), l1.clone()]).unwrap();
    fix_all(&mut sk, &format!("{l0}.start"));
    fix_all(&mut sk, &format!("{l0}.end"));
    fix_all(&mut sk, &format!("{l1}.end"));

    let done = sk.fillet_drawn_lines(&l0, &l1, 3.0).unwrap();
    let corner = done.corner.expect("fixed corner creates virtual point");
    sk.add_wire_dimension(WireConstraintKind::Radius { arc: done.arc.clone(), value: 3.0 }, None, false).unwrap();

    let rep = sk.solve_wires(None);
    assert!(rep.ok && rep.dof == 0, "initial fillet should have 0 dof: {rep:?}");

    let rot_y = |p: Vec3, deg: f64| -> Vec3 {
        let (s, c) = deg.to_radians().det_sin_cos();
        Vec3::new(p.x * c + p.z * s, p.y, -p.x * s + p.z * c)
    };
    let set_fix = |sk: &mut Sketch, wire: &str, pos: Vec3| {
        for c in &mut sk.wire_constraints {
            if let WireConstraintKind::Fix { p, at, .. } = &mut c.kind
                && p.wire == wire
            {
                *at = pos;
            }
        }
    };

    for deg in [10.0_f64, 20.0, 40.0, 60.0, 0.0] {
        set_fix(&mut sk, &l0, rot_y(p0, deg));
        set_fix(&mut sk, &corner, rot_y(p1, deg));
        let rep = sk.solve_wires(None);
        assert!(rep.ok, "deg={deg}: {rep:?}");
        assert_eq!(rep.dof, 0, "deg={deg}: {rep:?}");
        assert!(sk.wire_constraints_hold(), "deg={deg}: {:?}", sk.wire_constraints);
        let w = &sk.wires[sk.wire_index(&done.arc).unwrap()];
        let arc = w.arc.expect("valid arc");
        assert!((arc.radius - 3.0).abs() < 1e-6, "deg={deg}: radius={}", arc.radius);
        let mid_off = cad_geom::constraint::arc_midpoint(
            cad_geom::constraint::values::of::<f64>(w.fit[0]),
            cad_geom::constraint::values::of::<f64>(w.fit[1]),
            cad_geom::constraint::values::of::<f64>(w.fit[2]),
        );
        assert!(mid_off.abs() < 1e-6, "deg={deg}: arc midpoint off bisector by {mid_off}");
    }
}

#[test]
fn a_filleted_corner_whose_ends_were_symmetric_stays_on_the_plane() {
    let mut sk = Sketch::new();
    let l0 = line(&mut sk, v(0.0, 0.0, -20.0), v(0.0, 0.0, -10.0));
    let l1 = line(&mut sk, v(0.0, 0.0, -10.0), v(20.0, 0.0, -10.0));
    sk.join_drawn_ends(&[l0.clone(), l1.clone()]).unwrap();
    let plane = PlaneOf::Origin(OriginPlane::Yz);
    let ends = [format!("{l0}.end"), format!("{l1}.start")].map(|r| sk.wire_point(&r).unwrap());
    let [a, b] = ends;
    let held = sk.add_wire_constraint(WireConstraintKind::Symmetric { a, b, plane: plane.clone() }).unwrap();
    let done = sk.fillet_drawn_lines(&l0, &l1, 3.0).unwrap();
    let corner = WirePoint { wire: done.corner.unwrap(), index: 0 };
    assert_eq!(sk.point_operand_at(&corner), Some(v(0.0, 0.0, -10.0)));
    let kept = sk.wire_constraints.iter().find(|c| c.id == held).unwrap();
    assert_eq!(kept.kind, WireConstraintKind::OnPlane { p: corner, plane });
}

#[test]
fn a_multi_corner_filleted_chain_tied_to_moved_anchors_solves_with_zero_dof() {
    let mut sk = Sketch::new();
    let pts = [v(0.0, 0.0, -30.0), v(0.0, 0.0, -15.0), v(20.0, 0.0, -15.0), v(20.0, 15.0, -15.0), v(40.0, 15.0, -15.0)];
    let lines: Vec<String> = pts.windows(2).map(|w| line(&mut sk, w[0], w[1])).collect();
    sk.join_drawn_ends(&lines).unwrap();
    fix_all(&mut sk, &format!("{}.start", lines[0]));
    for l in &lines {
        fix_all(&mut sk, &format!("{l}.end"));
    }

    let mut arcs: Vec<String> = Vec::new();
    let mut corners: Vec<String> = Vec::new();
    for pair in lines.windows(2) {
        let done = sk.fillet_drawn_lines(&pair[0], &pair[1], 2.5).unwrap();
        corners.push(done.corner.expect("virtual corner"));
        if let Some(first) = arcs.first() {
            sk.add_wire_constraint(WireConstraintKind::Equal { a: first.clone(), b: done.arc.clone(), arcs: true }).unwrap();
        } else {
            sk.add_wire_dimension(WireConstraintKind::Radius { arc: done.arc.clone(), value: 2.5 }, None, false).unwrap();
        }
        arcs.push(done.arc);
    }

    let rep = sk.solve_wires(None);
    assert!(rep.ok && rep.dof == 0, "initial multi-corner: {rep:?}");

    let rot_y = |p: Vec3, deg: f64| -> Vec3 {
        let (s, c) = deg.to_radians().det_sin_cos();
        Vec3::new(p.x * c + p.z * s, p.y, -p.x * s + p.z * c)
    };
    for c in &mut sk.wire_constraints {
        if let WireConstraintKind::Fix { p, at, .. } = &mut c.kind {
            if p.wire == lines[0] {
                *at = rot_y(pts[0], 45.0);
            } else if p.wire == corners[0] {
                *at = rot_y(pts[1], 45.0);
            }
        }
    }

    let rep = sk.solve_wires(None);
    assert!(rep.ok, "rotated multi-corner failed: {rep:?}");
    assert_eq!(rep.dof, 0, "rotated multi-corner dof: {rep:?}");
    assert!(sk.wire_constraints_hold());
    for arc_id in &arcs {
        let arc = sk.wires[sk.wire_index(arc_id).unwrap()].arc.unwrap();
        assert!((arc.radius - 2.5).abs() < 1e-6, "{arc_id}: radius={}", arc.radius);
    }
}

#[test]
fn an_impossible_moved_fillet_fails_and_reports_only_real_constraint_ids() {
    let mut sk = Sketch::new();
    let l0 = line(&mut sk, v(0.0, 0.0, -20.0), v(0.0, 0.0, -10.0));
    let l1 = line(&mut sk, v(0.0, 0.0, -10.0), v(20.0, 0.0, -10.0));
    sk.join_drawn_ends(&[l0.clone(), l1.clone()]).unwrap();
    fix_all(&mut sk, &format!("{l0}.start"));
    fix_all(&mut sk, &format!("{l0}.end"));
    fix_all(&mut sk, &format!("{l1}.end"));

    let done = sk.fillet_drawn_lines(&l0, &l1, 3.0).unwrap();
    let corner = done.corner.unwrap();
    sk.add_wire_dimension(WireConstraintKind::Radius { arc: done.arc, value: 3.0 }, None, false).unwrap();

    // Collapse the first leg shorter than the 3 mm setback so the fillet can no longer fit.
    for c in &mut sk.wire_constraints {
        if let WireConstraintKind::Fix { p, at, .. } = &mut c.kind
            && p.wire == corner
        {
            *at = v(0.0, 0.0, -19.0);
        }
    }
    let rep = sk.solve_wires(None);
    assert!(!rep.ok, "impossible fillet must fail");
    assert!(!rep.failing.is_empty(), "failing list must not be empty");
    let known: std::collections::HashSet<&str> = sk.wire_constraints.iter().map(|c| c.id.as_str()).collect();
    assert!(rep.failing.iter().all(|id| !id.is_empty() && known.contains(id.as_str())), "unexpected ids: {:?}", rep.failing);
}

#[test]
fn perpendicular_to_plane_lifts_even_from_in_plane_start_and_tangent_plane_works() {
    let mut sk = Sketch::new();
    // Line drawn flat inside XY, start fixed at (2, 3, 0): nudge lifts it perpendicular to XY.
    let l = line(&mut sk, v(2.0, 3.0, 0.0), v(12.0, 3.0, 0.0));
    fix_all(&mut sk, &format!("{l}.start"));
    sk.add_wire_constraint(WireConstraintKind::PerpendicularToPlane { line: l.clone(), plane: OriginPlane::Xy.into() }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let d = at(&sk, &format!("{l}.end")) - at(&sk, &format!("{l}.start"));
    assert!(d.x.abs() < 1e-6 && d.y.abs() < 1e-6 && d.z.abs() > 1.0, "lifted along Z: {d:?}");

    // Drawn 3D arc in a vertical XZ plane tangent to XY at its start.
    let arc = sk.add_drawn_arc_in(&[v(0.0, 0.0, 4.0), v(5.0, 0.0, 9.0), v(10.0, 0.0, 4.0)], WireSpace::Component).unwrap();
    let k = sk.tangent_to_plane(&arc, OriginPlane::Xy.into()).unwrap();
    sk.add_wire_constraint(k).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let s = at(&sk, &format!("{arc}.start"));
    assert!(s.z.abs() < 1e-6, "arc end on XY: {s:?}");
    let arc_tan = arc_end_tangent(&sk, &arc, false);
    assert!(arc_tan.z.abs() < 1e-6, "arc tangent in XY: {arc_tan:?}");

    // Drawn 3D control-point spline tangent to XY at its start.
    let sp = sk.add_drawn_control_in(&[v(0.0, 0.0, 2.0), v(4.0, 0.0, 6.0), v(8.0, 2.0, 9.0), v(12.0, 4.0, 12.0)], 3, WireSpace::Component).unwrap();
    let k = sk.tangent_to_plane(&format!("{sp}.start"), OriginPlane::Xy.into()).unwrap();
    sk.add_wire_constraint(k).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    let (sp0, sp1) = (at(&sk, &format!("{sp}.0")), at(&sk, &format!("{sp}.1")));
    assert!(sp0.z.abs() < 1e-6 && sp1.z.abs() < 1e-6);
    let sp_tan = (sp1 - sp0).normalized().unwrap();
    assert!(sp_tan.z.abs() < 1e-6, "spline start leg in XY: {sp_tan:?}");

    // JSON round-trip and validation without frame resolved.
    let json = serde_json::to_string(&sk.wire_constraints).unwrap();
    let back: Vec<WireConstraint> = serde_json::from_str(&json).unwrap();
    assert_eq!(back, sk.wire_constraints);
    sk.validate_wire_constraints().unwrap();
}

#[test]
fn tangent_curve_solves_3d_lines_arcs_and_control_splines_to_2d_curves() {
    use cad_values::Vec2;
    let mut sk = Sketch::new();
    sk.frame = crate::model::SketchFrame(Some(cad_values::Plane::XY));
    let l2 = sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(20.0, 0.0), None, None, None).unwrap();
    let l2 = sk.curves[l2].id.clone();
    let c2 = sk.add_circle(Vec2::new(0.0, 0.0), 10.0, None, None).unwrap();
    let c2 = sk.curves[c2].id.clone();

    // 1. Free 3D line tangent to 2D circle.
    let l3 = line(&mut sk, v(-5.0, 14.0, 3.0), v(8.0, 15.0, 5.0));
    let k1 = sk.tangent_relation(&l3, &c2).unwrap();
    sk.add_wire_constraint(k1).unwrap();

    // 2. Drawn 3D arc (in XZ plane, perpendicular to XY!) tangent to 2D circle at (10, 0, 0).
    let a3 = sk.add_drawn_arc_in(&[v(11.0, 0.5, 2.0), v(15.0, 0.5, 7.0), v(20.0, 0.5, 2.0)], WireSpace::Component).unwrap();
    let k2 = sk.tangent_relation(&a3, &c2).unwrap();
    sk.add_wire_constraint(k2).unwrap();

    // 3. Drawn 3D control-point spline tangent to 2D line at its start.
    let sp = sk.add_drawn_control_in(&[v(4.0, 2.0, 3.0), v(9.0, 4.0, 5.0), v(14.0, 8.0, 9.0), v(18.0, 10.0, 14.0)], 3, WireSpace::Component).unwrap();
    let k3 = sk.tangent_relation(&format!("{sp}.start"), &l2).unwrap();
    sk.add_wire_constraint(k3).unwrap();

    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");

    // 3D line lies in XY at distance 10 from origin.
    let (ls, le) = (at(&sk, &format!("{l3}.start")), at(&sk, &format!("{l3}.end")));
    assert!(ls.z.abs() < 1e-6 && le.z.abs() < 1e-6, "l3 in XY: {ls:?} {le:?}");
    let d = (le - ls).normalized().unwrap();
    assert!((ls.cross(d).len() - 10.0).abs() < 1e-5, "l3 tangent distance 10: {ls:?} {le:?}");

    // 3D arc start lies on 2D circle and shares tangent there.
    let a_s = at(&sk, &format!("{a3}.start"));
    assert!(a_s.z.abs() < 1e-6 && ((a_s.x * a_s.x + a_s.y * a_s.y).sqrt() - 10.0).abs() < 1e-5, "a3 on circle: {a_s:?}");
    let a_tan = arc_end_tangent(&sk, &a3, false);
    let c_tan = Vec3::Z.cross(a_s).normalized().unwrap();
    assert!(a_tan.cross(c_tan).len() < 1e-6, "a3 tangent parallel to circle: a_tan={a_tan:?} c_tan={c_tan:?}");

    // Control spline's first two control points lie on l2 (y = 0, z = 0) and first leg is parallel to l2.
    let (sp0, sp1) = (at(&sk, &format!("{sp}.0")), at(&sk, &format!("{sp}.1")));
    assert!(sp0.y.abs() < 1e-6 && sp0.z.abs() < 1e-6 && sp1.y.abs() < 1e-6 && sp1.z.abs() < 1e-6, "{sp0:?} {sp1:?}");
    let sp_tan = (sp1 - sp0).normalized().unwrap();
    assert!(sp_tan.cross(Vec3::X).len() < 1e-6, "sp tangent parallel to l2: {sp_tan:?}");
}

fn arc_end_tangent(sk: &Sketch, id: &str, at_end: bool) -> Vec3 {
    let w = sk.wires.iter().find(|w| w.id == id).unwrap();
    let arc = w.arc.as_ref().unwrap();
    let pt = if at_end { arc.end } else { arc.start };
    arc.normal.cross(pt - arc.center).normalized().unwrap()
}

#[test]
fn operand_classification_for_2d_curves_works_without_resolved_frame() {
    use cad_values::Vec2;
    let mut sk = Sketch::new();
    let l2 = sk.add_line(Vec2::new(0.0, 0.0), Vec2::new(10.0, 0.0), None, None, None).unwrap();
    let l2 = sk.curves[l2].id.clone();
    let c2 = sk.add_circle(Vec2::new(5.0, 5.0), 4.0, None, None).unwrap();
    let c2 = sk.curves[c2].id.clone();
    let a2 = sk.add_arc(Vec2::new(0.0, 0.0), Vec2::new(4.0, 0.0), Vec2::new(0.0, 4.0), [None, None, None], None).unwrap();
    let a2 = sk.curves[a2].id.clone();
    assert!(sk.frame.0.is_none());
    assert!(sk.is_line_operand(&l2));
    assert!(!sk.is_line_operand(&c2));
    assert!(!sk.is_line_operand(&a2));
    assert!(sk.is_curve_operand(&l2));
    assert!(sk.is_curve_operand(&c2));
    assert!(sk.is_curve_operand(&a2));
}

#[test]
fn tangent_endpoint_order_and_plane_line_endpoint_are_preserved() {
    let mut sk = Sketch::new();
    // Line starting touching arc.start (1,0,0) while explicit target requests arc.end (-1,0,0).
    let l = line(&mut sk, v(1.0, 0.0, 0.0), v(1.0, 1.0, 0.0));
    let arc = sk.add_drawn_arc_in(&[v(1.0, 0.0, 0.0), v(0.0, 1.0, 0.0), v(-1.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    // Both explicit endpoints are rejected instead of dropping either.
    assert!(sk.tangent_relation(&format!("{arc}.start"), &format!("{l}.end")).is_none());
    // Explicit endpoint on the second operand is preserved as the constrained source curve.
    let k = sk.tangent_relation(&l, &format!("{arc}.end")).unwrap();
    match &k {
        WireConstraintKind::TangentCurve { curve, target, end, curve_is_arc } => {
            assert_eq!(curve, &arc);
            assert_eq!(target, &l);
            assert_eq!(*end, Some(2));
            assert!(*curve_is_arc);
        }
        other => panic!("expected TangentCurve on arc.end, got {other:?}"),
    }

    // Explicit line endpoint tangent to a plane puts that endpoint on the plane and lies along it.
    let lp = line(&mut sk, v(0.0, 0.0, 4.0), v(10.0, 0.0, 9.0));
    let kp = sk.tangent_to_plane(&format!("{lp}.start"), OriginPlane::Xy.into()).unwrap();
    assert!(matches!(&kp, WireConstraintKind::TangentToPlane { end: Some(0), curve_is_arc: false, .. }));
    sk.add_wire_constraint(kp).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    assert!(at(&sk, &format!("{lp}.start")).z.abs() < 1e-6);
    assert!(at(&sk, &format!("{lp}.end")).z.abs() < 1e-6);
}

#[test]
fn fillet_allows_corner_when_line_has_unpinned_infinite_tangent() {
    use cad_values::Vec2;
    let mut sk = Sketch::new();
    sk.frame = crate::model::SketchFrame(Some(cad_values::Plane::XY));
    let c = sk.add_circle(Vec2::new(0.0, 0.0), 1.0, None, None).unwrap();
    let c = sk.curves[c].id.clone();
    let a = line(&mut sk, v(-10.0, 1.0, 0.0), v(10.0, 1.0, 0.0));
    let b = line(&mut sk, v(10.0, 1.0, 0.0), v(10.0, 11.0, 0.0));
    sk.add_wire_constraint(WireConstraintKind::Coincident { a: WirePoint { wire: a.clone(), index: 1 }, b: WirePoint { wire: b.clone(), index: 0 } })
        .unwrap();
    let k = sk.tangent_relation(&a, &c).unwrap();
    assert!(matches!(&k, WireConstraintKind::TangentCurve { end: None, .. }));
    sk.add_wire_constraint(k).unwrap();
    sk.fillet_drawn_lines(&a, &b, 1.0).unwrap();
}

#[test]
fn midpoint_break_target_is_refused_without_changing_the_sketch() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let q = sk.add_drawn_wire_in(&[v(5.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Midpoint { p: sk.wire_point(&q).unwrap(), line: l.clone() }).unwrap();
    let before = sk.clone();
    let err = sk.break_drawn_wire(&l, &[v(8.0, 0.0, 0.0)]).unwrap_err();
    assert!(err.to_string().contains("midpoint"));
    assert_eq!(sk, before);
}

#[test]
fn midpoint_trim_drops_the_relation_and_uses_its_point_as_a_boundary() {
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let held = sk.add_drawn_wire_in(&[v(5.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    // Ink is excluded from geometric intersections; the relation still supplies a boundary.
    sk.wires.iter_mut().find(|w| w.id == held).unwrap().ink_diameter = Some(1.0);
    let p = sk.point_operand(&held).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Midpoint { p, line: l.clone() }).unwrap();
    let frame = crate::WireFrame::identity(cad_values::Plane::XY);
    sk.trim_drawn_wire(&l, &frame, crate::WirePick::World(v(9.0, 0.0, 0.0))).unwrap();
    // Removing the right half leaves [0,5], while the held point stays at the old midpoint 5.
    assert!(close(at(&sk, &format!("{l}.start")), v(0.0, 0.0, 0.0)));
    assert!(close(at(&sk, &format!("{l}.end")), v(5.0, 0.0, 0.0)));
    assert!(sk.wire_constraints.is_empty());
    assert!(close(at(&sk, &held), v(5.0, 0.0, 0.0)));
}

#[test]
fn midpoint_extend_releases_the_moved_line_or_arc_end() {
    for arc in [false, true] {
        let mut sk = Sketch::new();
        let w = if arc {
            sk.add_drawn_arc_in(&[v(0.0, 0.0, 0.0), v(5.0, 5.0, 0.0), v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap()
        } else {
            line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0))
        };
        let target = line(&mut sk, v(10.0, -2.0, 0.0), v(10.0, 2.0, 0.0));
        sk.add_wire_constraint(WireConstraintKind::Midpoint { p: sk.wire_point(&format!("{w}.end")).unwrap(), line: target }).unwrap();
        if arc {
            // The upper semicircle continues clockwise from (10,0) to (5,-5).
            // Its midpoint target at x=10 only meets the circle at the current end.
            line(&mut sk, v(4.0, -5.0, 0.0), v(6.0, -5.0, 0.0));
        }
        let frame = crate::WireFrame::identity(cad_values::Plane::XY);
        sk.extend_drawn_wire(&w, &frame, crate::WirePick::World(v(10.0, 0.0, 0.0))).unwrap();
        assert!(sk.wire_constraints.is_empty());
        assert!(!close(at(&sk, &format!("{w}.end")), v(10.0, 0.0, 0.0)));
        if arc {
            assert!(close(at(&sk, &format!("{w}.end")), v(5.0, -5.0, 0.0)));
        }
    }
}

#[test]
fn midpoint_planar_endpoint_alias_resolves_to_the_shared_point() {
    let mut sk = Sketch::new();
    sk.frame = crate::model::SketchFrame(Some(cad_values::Plane::XY));
    sk.add_line(cad_values::Vec2::new(0.0, 0.0), cad_values::Vec2::new(5.0, 0.0), None, None, Some("l1")).unwrap();
    let shared = sk.resolve_point("l1.end").unwrap();
    sk.add_line(cad_values::Vec2::new(5.0, 0.0), cad_values::Vec2::new(5.0, 4.0), Some(shared), None, Some("l2")).unwrap();
    let p = sk.point_operand("l2.start").unwrap();
    assert_eq!(p, sk.point_operand("l1.end").unwrap());
    let l = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    sk.add_wire_constraint(WireConstraintKind::Midpoint { p, line: l }).unwrap();
    assert!(sk.solve_wires(None).ok);
    assert_eq!(sk.point_by_ref("l2.start").unwrap().pos, cad_values::Vec2::new(5.0, 0.0));
}

#[test]
fn move_towards_allows_an_unrelated_unresolved_face_constraint() {
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0));
    let b = line(&mut sk, v(0.0, 5.0, 0.0), v(10.0, 5.0, 0.0));
    let plane = ModelPlane {
        source: crate::LinkSource::Face { body: "Body1".into(), at: Vec3::ZERO },
        face_name: Some("gone".into()),
        resolved: None,
        resolved_face: None,
    };
    let missing = sk
        .add_wire_constraint(WireConstraintKind::OnPlane { p: sk.wire_point(&format!("{a}.start")).unwrap(), plane: PlaneOf::Model(Box::new(plane)) })
        .unwrap();
    let original_a = sk.wires[sk.wire_index(&a).unwrap()].clone();
    // Translating B by (0, 2, 0) puts its ends at y = 7 and leaves A untouched.
    sk.move_drawn_points_towards(&[(b.clone(), 0, v(0.0, 7.0, 0.0)), (b.clone(), 1, v(10.0, 7.0, 0.0))]).unwrap();
    assert_eq!(at(&sk, &format!("{b}.start")), v(0.0, 7.0, 0.0));
    assert_eq!(at(&sk, &format!("{b}.end")), v(10.0, 7.0, 0.0));
    assert_eq!(sk.wires[sk.wire_index(&a).unwrap()], original_a);
    assert!(!sk.wire_constraints_holding().contains(&missing));
}

#[test]
fn move_towards_accepts_a_small_translation_and_rejects_fixed_motion() {
    let mut sk = Sketch::new();
    let a = line(&mut sk, v(0.0, 5.0, 0.0), v(10.0, 5.0, 0.0));
    let b = line(&mut sk, Vec3::ZERO, v(10.0, 0.0, 0.0));
    for (index, position) in [(0, v(0.0, 5.0, 0.0)), (1, v(10.0, 5.0, 0.0))] {
        sk.add_wire_constraint(WireConstraintKind::Fix { p: WirePoint { wire: a.clone(), index }, at: position, exprs: None }).unwrap();
    }
    // A translation by 1e-5 in X adds that amount to each endpoint's X coordinate. It is small,
    // but ten times the 1e-6 mm a move must reach towards its target to count (below that is
    // the solver's own rounding), so it is carried out.
    let targets = [(b.clone(), 0, v(1e-5, 0.0, 0.0)), (b.clone(), 1, v(10.0 + 1e-5, 0.0, 0.0))];
    sk.move_drawn_points_towards(&targets).unwrap();
    assert_eq!(at(&sk, &format!("{b}.start")), targets[0].2);
    assert_eq!(at(&sk, &format!("{b}.end")), targets[1].2);
    assert!(sk.wire_constraints_hold());
    let before = sk.clone();
    // Both ends of A are fixed: neither can progress towards a unit Y translation.
    assert!(sk.move_drawn_points_towards(&[(a.clone(), 0, v(0.0, 6.0, 0.0)), (a, 1, v(10.0, 6.0, 0.0))]).is_err());
    assert_eq!(sk, before, "a rejected candidate must leave the whole sketch intact");
}

/// A line with a fixed start turns a quarter about it: the targets are the line turned 90 degrees
/// about Z through the start, so the end goes from (10, 0, 0) to (0, 10, 0) and the 10 mm stays.
#[test]
fn move_towards_turns_a_line_about_its_fixed_start_and_keeps_its_length() {
    let mut sk = Sketch::new();
    let a = line(&mut sk, Vec3::ZERO, v(10.0, 0.0, 0.0));
    sk.add_wire_constraint(WireConstraintKind::Fix { p: WirePoint { wire: a.clone(), index: 0 }, at: Vec3::ZERO, exprs: None }).unwrap();
    sk.move_drawn_points_towards(&[(a.clone(), 0, Vec3::ZERO), (a.clone(), 1, v(0.0, 10.0, 0.0))]).unwrap();
    let (start, end) = (at(&sk, &format!("{a}.start")), at(&sk, &format!("{a}.end")));
    assert!(start.len() < 1e-6, "{start:?}");
    assert!((end.dist(start) - 10.0).abs() < 1e-6, "{end:?}");
    assert!(end.dist(v(0.0, 10.0, 0.0)) < 1e-4, "{end:?}");
}

/// A 3D equation curve whose formulas placed its points at `at`.
fn equation_curve(sk: &mut Sketch, at: &[Vec3]) -> String {
    let equation = crate::EquationCurve {
        curve: String::new(),
        x: Some("t".into()),
        y: "0".into(),
        z: Some("t".into()),
        start: "0".into(),
        end: "1".into(),
        tolerance: 0.01,
        variable_unit: crate::VariableUnit::Number,
        radians_trig: false,
        units: None,
        coordinates: crate::Coordinates::Cartesian,
    };
    sk.add_equation_wire(at, equation).unwrap()
}

fn join(sk: &mut Sketch, a: &str, b: &str) -> String {
    let (a, b) = (sk.wire_point(a).unwrap(), sk.wire_point(b).unwrap());
    sk.add_wire_constraint(WireConstraintKind::Coincident { a, b }).unwrap()
}

/// The formulas place every point of a 3D equation curve, so none is a freedom (#45530): alone
/// it leaves 0, and beside it only the line's 6 count, less the 2 that lying along X takes.
#[test]
fn a_3d_equation_curves_points_are_no_freedoms() {
    let mut sk = Sketch::new();
    equation_curve(&mut sk, &[v(10.0, 0.0, 0.0), v(0.0, 10.0, 1.0), v(-10.0, 0.0, 2.0)]);
    assert_eq!(sk.solve_wires(None).dof, 0);
    let l = line(&mut sk, v(20.0, 0.0, 0.0), v(35.0, 0.0, 0.0));
    assert_eq!(sk.solve_wires(None).dof, 6);
    sk.add_wire_constraint(WireConstraintKind::AlongAxis { line: l, axis: Axis::X }).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    assert_eq!(rep.dof, 4);
}

/// A line drawn before a 3D equation curve and joined to its start goes to the curve; the curve
/// was pulled 10 mm off its formulas to the line (#45530). The line's other end keeps its 3
/// freedoms.
#[test]
fn a_line_joined_to_a_3d_equation_curve_goes_to_the_curve() {
    let points = [v(10.0, 0.0, 0.0), v(0.0, 10.0, 1.0), v(-10.0, 0.0, 2.0)];
    let mut sk = Sketch::new();
    let l = line(&mut sk, v(20.0, 0.0, 0.0), v(35.0, 0.0, 0.0));
    let c = equation_curve(&mut sk, &points);
    join(&mut sk, &format!("{l}.start"), &format!("{c}.start"));
    let curve = sk.wires[sk.wire_index(&c).unwrap()].clone();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    assert_eq!(sk.wires[sk.wire_index(&c).unwrap()], curve, "the curve stays on its formulas");
    assert_eq!(at(&sk, &format!("{l}.start")), points[0]);
    assert_eq!(at(&sk, &format!("{l}.end")), v(35.0, 0.0, 0.0));
    assert_eq!(rep.dof, 3);
}

/// A point joined to the ends of two 3D equation curves 5 mm apart cannot be at both: both joints
/// are named, and nothing moves.
#[test]
fn a_point_joined_to_two_3d_equation_curves_apart_fails_and_moves_nothing() {
    let mut sk = Sketch::new();
    let q = sk.add_drawn_wire_in(&[v(1.0, 1.0, 1.0)], WireSpace::Component).unwrap();
    let a = equation_curve(&mut sk, &[v(0.0, 0.0, 0.0), v(0.0, 0.0, 10.0)]);
    let b = equation_curve(&mut sk, &[v(5.0, 0.0, 0.0), v(5.0, 0.0, 10.0)]);
    let joints = vec![join(&mut sk, &q, &format!("{a}.start")), join(&mut sk, &q, &format!("{b}.start"))];
    let before = sk.wires.clone();
    let rep = sk.solve_wires(None);
    assert!(!rep.ok);
    assert_eq!(rep.failing, joints);
    assert_eq!(sk.wires, before);
}

/// A Fix on a 3D equation curve's point says where it was when it was added. The formulas place
/// the point: moved 7 mm up by a parameter, it stays there, and the line joined to it follows.
#[test]
fn a_fix_on_a_3d_equation_curves_point_follows_the_formulas() {
    let mut sk = Sketch::new();
    let c = equation_curve(&mut sk, &[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)]);
    let l = line(&mut sk, v(10.0, 0.0, 0.0), v(20.0, 0.0, 0.0));
    let end = sk.wire_point(&format!("{c}.end")).unwrap();
    sk.add_wire_constraint(WireConstraintKind::Fix { p: end, at: v(10.0, 0.0, 0.0), exprs: None }).unwrap();
    join(&mut sk, &format!("{c}.end"), &format!("{l}.start"));
    let wi = sk.wire_index(&c).unwrap();
    sk.place_equation_wire_points(wi, &[v(0.0, 0.0, 7.0), v(10.0, 0.0, 7.0)]).unwrap();
    let rep = sk.solve_wires(None);
    assert!(rep.ok, "{rep:?}");
    assert_eq!(at(&sk, &format!("{c}.end")), v(10.0, 0.0, 7.0));
    assert_eq!(at(&sk, &format!("{l}.start")), v(10.0, 0.0, 7.0));
    assert_eq!(rep.dof, 3);
}

/// A 3D equation curve's points are fixed, and so is a line's end joined to one. A line that only
/// touches the curve moves away and leaves the curve where it was.
#[test]
fn a_3d_equation_curves_points_are_fixed_and_do_not_move() {
    let mut sk = Sketch::new();
    let c = equation_curve(&mut sk, &[v(0.0, 0.0, 0.0), v(10.0, 0.0, 5.0)]);
    let joined = line(&mut sk, v(0.0, 0.0, 0.0), v(0.0, 20.0, 0.0));
    let touching = line(&mut sk, v(10.0, 0.0, 5.0), v(20.0, 0.0, 5.0));
    join(&mut sk, &format!("{joined}.start"), &format!("{c}.start"));
    let fixed = |sk: &Sketch, r: String| sk.wire_point_fixed(&sk.wire_point(&r).unwrap());
    assert!(fixed(&sk, format!("{c}.start")) && fixed(&sk, format!("{c}.end")) && fixed(&sk, format!("{joined}.start")));
    assert!(!fixed(&sk, format!("{joined}.end")) && !fixed(&sk, format!("{touching}.start")));
    let before = sk.clone();
    assert!(sk.move_drawn_point(&c, 1, v(10.0, 9.0, 5.0)).is_err());
    assert_eq!(sk, before);
    assert_eq!(sk.move_drawn_point(&touching, 0, v(10.0, 9.0, 5.0)).unwrap(), 1);
    assert_eq!(at(&sk, &format!("{touching}.start")), v(10.0, 9.0, 5.0));
    assert_eq!(at(&sk, &format!("{c}.end")), v(10.0, 0.0, 5.0));
}

/// A point held 12 mm along X and 16 mm along Y from a fixed point at `o`, `z` above it, with the
/// distance `value` between the two when there is one. What is left to it is its height, where a
/// distance d asks for z² = d² - 12² - 16²: two heights above 20 mm, one at 20 mm, none below.
fn raised_point(o: Vec3, z: f64, value: Option<f64>) -> (Sketch, WirePoint, WirePoint) {
    let mut sk = Sketch::new();
    let [a, b] = [o, o + v(12.0, 16.0, z)].map(|p| {
        let id = sk.add_drawn_wire_in(&[p], WireSpace::Component).unwrap();
        sk.wire_point(&id).unwrap()
    });
    sk.add_wire_constraint(WireConstraintKind::Fix { p: a.clone(), at: o, exprs: None }).unwrap();
    for (axis, value) in [(Axis::X, 12.0), (Axis::Y, 16.0)] {
        sk.add_wire_constraint(WireConstraintKind::AxisDistance { a: a.clone(), b: b.clone(), axis, reversed: false, value }).unwrap();
    }
    if let Some(value) = value {
        sk.add_wire_constraint(WireConstraintKind::Distance { a: a.clone(), b: b.clone(), value }).unwrap();
    }
    (sk, a, b)
}

/// At 20 mm the distance does not change to first order as the point rises, but any height makes it
/// longer: the point cannot move, and the distance is not one the others settle (#44708).
#[test]
fn a_distance_at_its_shortest_takes_the_last_freedom() {
    for o in [Vec3::ZERO, v(4.0e5, -3.0e5, 2.5e5)] {
        let (mut sk, a, b) = raised_point(o, 0.0, None);
        assert_eq!(sk.solve_wires(None).dof, 1);
        let shortest = WireConstraintKind::Distance { a, b: b.clone(), value: 20.0 };
        // A reference measures it and holds nothing.
        let mut measured = sk.clone();
        measured.add_wire_dimension(shortest.clone(), None, true).unwrap();
        assert_eq!(measured.solve_wires(None).dof, 1);

        sk.add_wire_constraint(shortest).unwrap();
        let rep = sk.solve_wires(None);
        assert!(rep.ok && rep.dof == 0, "{rep:?}");
        assert_eq!(sk.wire_point_at(&b).unwrap(), o + v(12.0, 16.0, 0.0), "it already was there");

        // A third point 5 mm from it turns about it: 3 - 1 = 2 freedoms, which stay.
        let c = sk.add_drawn_wire_in(&[o + v(12.0, 21.0, 0.0)], WireSpace::Component).unwrap();
        let c = sk.wire_point(&c).unwrap();
        sk.add_wire_constraint(WireConstraintKind::Distance { a: b, b: c, value: 5.0 }).unwrap();
        let rep = sk.solve_wires(None);
        assert!(rep.ok && rep.dof == 2, "{rep:?}");
    }
}

/// Two distances from one place say the same: the point keeps the sphere's two freedoms.
#[test]
fn a_distance_said_twice_takes_one_freedom() {
    let mut sk = Sketch::new();
    let [a, b, p] = [Vec3::ZERO, Vec3::ZERO, v(12.0, 16.0, 0.0)].map(|p| {
        let id = sk.add_drawn_wire_in(&[p], WireSpace::Component).unwrap();
        sk.wire_point(&id).unwrap()
    });
    for q in [a, b] {
        sk.add_wire_constraint(WireConstraintKind::Fix { p: q.clone(), at: Vec3::ZERO, exprs: None }).unwrap();
        sk.add_wire_constraint(WireConstraintKind::Distance { a: q, b: p.clone(), value: 20.0 }).unwrap();
    }
    let rep = sk.solve_wires(None);
    assert!(rep.ok && rep.dof == 2, "{rep:?}");
}

/// From either side and from the middle: 25 mm keeps the side it is on (z² = 625 - 400), 20 mm
/// ends in the middle with nothing left free, and 19.999 mm cannot be.
#[test]
fn a_distance_near_its_shortest_solves_from_both_sides() {
    for z in [15.0, 3.0, 0.01, 1e-5, 1e-7, 0.0, -1e-7, -1e-5, -0.01, -3.0, -15.0] {
        let (mut sk, _, b) = raised_point(Vec3::ZERO, z, Some(25.0));
        let rep = sk.solve_wires(None);
        let height = sk.wire_point_at(&b).unwrap().z;
        assert!(rep.ok && rep.dof == 0, "from {z}: {rep:?}");
        assert!((height.abs() - 15.0).abs() < 1e-6 && (z == 0.0 || height * z > 0.0), "from {z}: {height}");

        let (mut sk, _, b) = raised_point(Vec3::ZERO, z, Some(20.0));
        let rep = sk.solve_wires(None);
        assert!(rep.ok && rep.dof == 0, "from {z}: {rep:?}");
        let end = sk.wire_point_at(&b).unwrap();
        // 1e-5 mm up the distance is 2.5e-12 mm too long, which holds: the point stays.
        let off = if z.abs() > 1e-5 { 1e-6 } else { z.abs() };
        assert!(end.dist(v(12.0, 16.0, 0.0)) <= off, "from {z}: {end:?}");

        let (mut sk, _, b) = raised_point(Vec3::ZERO, z, Some(19.999));
        assert!(!sk.solve_wires(None).ok, "from {z}");
        assert_eq!(sk.wire_point_at(&b).unwrap(), v(12.0, 16.0, z), "a refused distance moves nothing");
    }
}
