#![allow(clippy::unwrap_used, clippy::panic)]

use crate::{Constraint, ConstraintKind, CurveKind, Sketch, UsedUpLine, solve_after_value_edit};
use cad_values::Vec2;
use solidcraft_geom::prelude::*;

fn point(sk: &mut Sketch, x: f64, y: f64) -> usize {
    sk.add_point(Vec2::new(x, y), None).unwrap()
}

fn on(sk: &mut Sketch, p: usize, c: usize) {
    sk.add_constraint(ConstraintKind::PointOnCurve { p, c }, None).unwrap();
}

#[test]
fn virtual_corner_extensions_keep_constraint_order_and_distinct_curves() {
    let mut sk = Sketch::new();
    let p = point(&mut sk, 10., 10.);
    let horizontal = sk.add_line(Vec2::new(0., 10.), Vec2::new(8., 10.), None, None, None).unwrap();
    let vertical = sk.add_line(Vec2::new(10., 0.), Vec2::new(10., 7.), None, None, None).unwrap();
    on(&mut sk, p, vertical);
    on(&mut sk, p, vertical);
    assert!(sk.virtual_corners().is_empty(), "one curve is not a sharp corner even with duplicate constraints");
    on(&mut sk, p, horizontal);
    assert_eq!(sk.virtual_corners(), vec![(p, vec![(Vec2::new(10., 10.), Vec2::new(10., 7.)), (Vec2::new(10., 10.), Vec2::new(8., 10.))])]);
    let copy = serde_json::from_str::<Sketch>(&serde_json::to_string(&sk).unwrap()).unwrap();
    assert_eq!(copy.virtual_corners(), sk.virtual_corners());
}

#[test]
fn virtual_corner_inside_lines_stays_visible_without_extensions_and_origin_is_excluded() {
    let mut sk = Sketch::new();
    let p = point(&mut sk, 1., 1.);
    let a = sk.add_line(Vec2::new(0., 1.), Vec2::new(2., 1.), None, None, None).unwrap();
    let b = sk.add_line(Vec2::new(1., 0.), Vec2::new(1., 2.), None, None, None).unwrap();
    for c in [a, b] {
        on(&mut sk, p, c);
        on(&mut sk, 0, c);
    }
    assert_eq!(sk.virtual_corners(), vec![(p, vec![])]);
}

#[test]
fn curve_centres_and_spline_interior_points_are_used_and_invalid_incidence_is_safe() {
    let mut sk = Sketch::new();
    let centre = point(&mut sk, 10., 10.);
    let interior = point(&mut sk, 20., 20.);
    let a = sk.add_line(Vec2::new(0., 10.), Vec2::new(8., 10.), None, None, None).unwrap();
    let b = sk.add_line(Vec2::new(10., 0.), Vec2::new(10., 8.), None, None, None).unwrap();
    sk.add_arc(Vec2::new(10., 10.), Vec2::new(11., 10.), Vec2::new(10., 11.), [Some(centre), None, None], None).unwrap();
    let first = point(&mut sk, 19., 19.);
    let last = point(&mut sk, 21., 21.);
    let mut spline = sk.curves[a].clone();
    spline.id = "interior_spline".into();
    spline.kind =
        CurveKind::Spline { pts: vec![first, interior, last], control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
    sk.curves.push(spline);
    for p in [centre, interior] {
        for c in [a, b] {
            on(&mut sk, p, c);
        }
    }
    for (p, c) in [(usize::MAX, a), (centre, usize::MAX)] {
        sk.constraints.push(Constraint {
            id: format!("damaged{p}{c}"),
            kind: ConstraintKind::PointOnCurve { p, c },
            param: None,
            driven: false,
            driven_param: None,
            text: None,
            tolerance: None,
            role: Default::default(),
            count: None,
        });
    }
    assert!(sk.virtual_corners().is_empty());
}

#[test]
fn many_virtual_corners_are_indexed_in_point_order() {
    let mut sk = Sketch::new();
    let mut expected = Vec::new();
    for i in 0..3500 {
        let x = i as f64 * 3. + 1.;
        let p = point(&mut sk, x, 1.);
        let a = sk.add_line(Vec2::new(x - 1., 1.), Vec2::new(x - 0.5, 1.), None, None, None).unwrap();
        let b = sk.add_line(Vec2::new(x, 0.), Vec2::new(x, 0.5), None, None, None).unwrap();
        on(&mut sk, p, a);
        on(&mut sk, p, b);
        expected.push((p, vec![(Vec2::new(x, 1.), Vec2::new(x - 0.5, 1.)), (Vec2::new(x, 1.), Vec2::new(x, 0.5))]));
    }
    assert_eq!(sk.virtual_corners(), expected);
}

#[test]
fn oversized_reference_input_is_refused_without_scanning_or_mutating_it() {
    let mut sk = Sketch::new();
    let a = sk.add_line(Vec2::new(0., 1.), Vec2::new(2., 1.), None, None, None).unwrap();
    let before = sk.points.clone();
    sk.curves[a].kind =
        CurveKind::Spline { pts: vec![usize::MAX; 1_000_001], control: false, degree: 3, periodic: false, nurbs: None, handles: Vec::new() };
    assert!(sk.virtual_corners().is_empty());
    assert_eq!(sk.points, before);
    assert_eq!(sk.curves[a].kind.point_ids().len(), 1_000_001);
}

#[test]
fn a_corner_on_an_arc_itself_draws_no_extension_to_its_end() {
    // A slot end projected as an arc from (0, -6) round through (6, 0) to (0, 6), and a point on
    // it and on a line across it: a straight dash ran from the point to the arc's top end.
    let mut sk = Sketch::new();
    let p = point(&mut sk, 6., 0.);
    let arc = sk.add_arc(Vec2::new(0., 0.), Vec2::new(0., -6.), Vec2::new(0., 6.), [None; 3], None).unwrap();
    let line = sk.add_line(Vec2::new(8., 0.), Vec2::new(-10., 0.), None, None, None).unwrap();
    on(&mut sk, p, line);
    on(&mut sk, p, arc);
    assert_eq!(sk.virtual_corners(), vec![(p, vec![])]);
}

#[test]
fn a_corner_past_an_arcs_end_extends_it_round_its_circle() {
    // A quarter arc from (6, 0) to (0, 6) and a corner 30 degrees past its end, at 120 degrees.
    let mut sk = Sketch::new();
    let corner = Vec2::new(-3., 27f64.sqrt());
    let p = point(&mut sk, corner.x, corner.y);
    let arc = sk.add_arc(Vec2::new(0., 0.), Vec2::new(6., 0.), Vec2::new(0., 6.), [None; 3], None).unwrap();
    let line = sk.add_line(Vec2::new(-3., 10.), Vec2::new(-3., 8.), None, None, None).unwrap();
    on(&mut sk, p, arc);
    on(&mut sk, p, line);
    let corners = sk.virtual_corners();
    assert_eq!(corners.len(), 1);
    let (i, ext) = &corners[0];
    assert_eq!(*i, p);
    // In constraint order: the arc's extension round in 5 degree pieces, then the line's.
    assert_eq!(ext.len(), 7);
    assert_eq!(ext[6], (corner, Vec2::new(-3., 8.)));
    let round = &ext[..6];
    assert_eq!(round[0].0, corner);
    assert!(round.last().unwrap().1.dist(Vec2::new(0., 6.)) < 1e-9);
    for pair in round.windows(2) {
        assert_eq!(pair[0].1, pair[1].0, "the pieces join");
    }
    for (a, b) in round {
        assert!((a.dist(Vec2::new(0., 0.)) - 6.).abs() < 1e-9 && (b.dist(Vec2::new(0., 0.)) - 6.).abs() < 1e-9, "on the circle");
    }
}

/// A 20 x 10 mm rectangle from the origin whose lower right corner has a chamfer of 3 mm, held as
/// the Rectangle and Chamfer tools hold it: the sharp corner stays on both lines, and the chamfer's
/// ends are dimensioned from it. Gives the ids of the side's length and of the chamfer's distances.
fn chamfered_rectangle() -> (Sketch, [String; 3]) {
    let mut sk = Sketch::new();
    let [start, corner, right, left, cut_x, cut_y] =
        [(0., 0.), (20., 0.), (20., 10.), (0., 10.), (17., 0.), (20., 3.)].map(|(x, y)| point(&mut sk, x, y));
    let mut line = |a: usize, b: usize, id: &str| {
        let (p, q) = (sk.point(a).unwrap(), sk.point(b).unwrap());
        sk.add_line(p, q, Some(a), Some(b), Some(id)).unwrap()
    };
    let bottom = line(start, cut_x, "bottom");
    let side = line(cut_y, right, "side");
    let top = line(right, left, "top");
    let back = line(left, start, "back");
    line(cut_x, cut_y, "chamfer");
    let mut add = |kind: ConstraintKind| sk.add_constraint(kind, None).unwrap();
    add(ConstraintKind::Horizontal { l: bottom });
    add(ConstraintKind::Horizontal { l: top });
    add(ConstraintKind::Vertical { l: side });
    add(ConstraintKind::Vertical { l: back });
    add(ConstraintKind::Coincident { p: 0, q: start });
    add(ConstraintKind::Distance { p: start, q: corner, value: 20. });
    let length = add(ConstraintKind::Distance { p: corner, q: right, value: 10. });
    add(ConstraintKind::PointOnCurve { p: corner, c: bottom });
    add(ConstraintKind::PointOnCurve { p: corner, c: side });
    let first = add(ConstraintKind::Distance { p: corner, q: cut_x, value: 3. });
    let second = add(ConstraintKind::Distance { p: corner, q: cut_y, value: 3. });
    (sk, [length, first, second])
}

/// `sk` solved after the dimensions `values` names are changed. Whether the solver also calls the
/// result turned over is its own question: the chamfer check reads the geometry alone.
fn with_values(sk: &Sketch, values: &[(&String, f64)]) -> Sketch {
    let (mut after, old) = (sk.clone(), sk.driving_values());
    for (id, value) in values {
        after.constraints.iter_mut().find(|c| c.id == **id).unwrap().kind.set_value(*value);
    }
    let report = solve_after_value_edit(&mut after, &old);
    assert!(report.ok(), "{values:?}: the dimensions are met: {report:?}");
    after
}

#[test]
fn a_chamfer_longer_than_the_line_beside_it_has_no_room() {
    let (sk, [length, first, second]) = chamfered_rectangle();
    let side = Some(UsedUpLine { chamfer: "chamfer".into(), line: "side".into() });
    // The 10 mm side has room up to 10 mm; past it, the side runs back from the chamfer's end.
    assert_eq!(sk.chamfer_without_room(&with_values(&sk, &[(&first, 9.), (&second, 9.)])), None);
    let crossed = with_values(&sk, &[(&first, 12.), (&second, 12.)]);
    assert_eq!(sk.chamfer_without_room(&crossed), side);
    assert_eq!(sk.chamfer_without_room(&with_values(&sk, &[(&second, 12.)])), side);
    // The same where the side gets shorter than its chamfer.
    assert_eq!(sk.chamfer_without_room(&with_values(&sk, &[(&length, 4.)])), None);
    assert_eq!(sk.chamfer_without_room(&with_values(&sk, &[(&length, 2.)])), side);
    // A first edit that leaves next to nothing of the side does not open the way for a second one.
    let tight = with_values(&sk, &[(&first, 9.9995), (&second, 9.9995)]);
    assert_eq!(sk.chamfer_without_room(&tight), None);
    assert_eq!(tight.chamfer_without_room(&with_values(&tight, &[(&first, 12.), (&second, 12.)])), side);
    // A sketch that was stored crossed can still be edited, and brought back.
    assert_eq!(crossed.chamfer_without_room(&with_values(&crossed, &[(&first, 11.), (&second, 11.)])), None);
    assert_eq!(crossed.chamfer_without_room(&with_values(&crossed, &[(&first, 3.), (&second, 3.)])), None);
}

#[test]
fn a_line_without_a_sharp_corner_kept_for_it_is_no_chamfer() {
    // The same outline and the same change, the corner held on one of the two lines only.
    let (mut sk, [_, first, second]) = chamfered_rectangle();
    let crossed = with_values(&sk, &[(&first, 12.), (&second, 12.)]);
    let bottom = sk.curve_index("bottom").unwrap();
    sk.constraints.retain(|c| !matches!(c.kind, ConstraintKind::PointOnCurve { c, .. } if c == bottom));
    assert_eq!(sk.chamfer_without_room(&crossed), None);
}
