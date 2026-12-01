use super::*;
use crate::{LinkKind, LinkSource};

fn v(x: f64, y: f64, z: f64) -> Vec3 {
    Vec3::new(x, y, z)
}

fn wire<'a>(sk: &'a Sketch, id: &str) -> &'a Wire {
    sk.wires.iter().find(|w| w.id == id).unwrap()
}

/// Where a curve ends and the direction it runs on in, which must be there.
fn leaving(sk: &Sketch, id: &str, end: WireEnd) -> (Vec3, Vec3) {
    wire(sk, id).end_leaving(end).unwrap()
}

fn near(a: Vec3, b: Vec3) -> bool {
    a.dist(b) < 1e-9
}

/// The exact curve of a model edge from (20, 0, 30) to (0, 20, 30): a cubic that leaves its
/// start along +Y and arrives at its end along −X. `turned` keeps it the other way round, its
/// interval running from 1 down to 0.
fn bend(turned: bool) -> WireCurve {
    let piece = crate::wire::control_curve(&[v(20.0, 0.0, 30.0), v(20.0, 10.0, 30.0), v(10.0, 20.0, 30.0), v(0.0, 20.0, 30.0)], 3).unwrap();
    if turned { WireCurve { interval: [1.0, 0.0], ..piece } } else { piece }
}

/// The points [`bend`] is shown by: two coarse chords, neither along one of its end tangents.
fn bend_shown() -> [Vec3; 3] {
    [v(20.0, 0.0, 30.0), v(16.0, 16.0, 30.0), v(0.0, 20.0, 30.0)]
}

/// A 3D curve included from the model: its display points, and its exact curve.
fn included(sk: &mut Sketch, pts: &[Vec3], exact: Option<WireCurve>) -> String {
    let source = LinkSource::Edge { body: "Body1".into(), at: pts[0] };
    let link = sk.add_link_with_wires(LinkKind::Include, source, &[], &[pts.to_vec()]).unwrap();
    if let Some(piece) = exact {
        sk.set_link_wire_curves(&link, &[vec![piece]]).unwrap();
    }
    sk.wires.iter().find(|w| w.link.as_deref() == Some(link.as_str())).unwrap().id.clone()
}

/// A line along +X ending at (10, 0, 0) and a line along +Z starting at (20, 10, 5). The ends are
/// 15 mm apart (10² + 10² + 5² = 225), so each inner control point is 5 mm from its end: 5 mm on
/// along +X from the first, and 5 mm back along −Z from the second.
#[test]
fn a_blend_of_two_lines_is_the_cubic_a_third_of_the_span_along_each_tangent() {
    let mut sk = Sketch::new();
    let a = sk.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let b = sk.add_drawn_wire_in(&[v(20.0, 10.0, 5.0), v(20.0, 10.0, 25.0)], WireSpace::Component).unwrap();
    let id = sk.blend_wire_ends((&a, WireEnd::End), (&b, WireEnd::Start)).unwrap();
    let blend = wire(&sk, &id);
    let want = [v(10.0, 0.0, 0.0), v(15.0, 0.0, 0.0), v(20.0, 10.0, 0.0), v(20.0, 10.0, 5.0)];
    assert_eq!(blend.fit.len(), 4, "{:?}", blend.fit);
    for (got, want) in blend.fit.iter().zip(want) {
        assert!(near(*got, want), "{got:?} vs {want:?}");
    }
    assert_eq!(blend.control.map(|c| c.degree), Some(3), "kept as a cubic control point spline");
    assert_eq!((blend.space, blend.link.is_none(), blend.arc.is_none()), (WireSpace::Component, true, true));
    // Its samples start and end on the two ends and set off along +X.
    assert!(near(blend.pts[0], want[0]) && near(*blend.pts.last().unwrap(), want[3]));
    let first = (blend.pts[1] - blend.pts[0]).normalized().unwrap();
    assert!(first.x > 0.99, "{first:?}");
    // Tangent at both joints: read backwards from each of its ends, the blend runs on against
    // the direction its reference runs on in.
    assert!(near(leaving(&sk, &id, WireEnd::Start).1, v(-1.0, 0.0, 0.0)));
    assert!(near(leaving(&sk, &id, WireEnd::End).1, v(0.0, 0.0, 1.0)));
    sk.validate_wires().unwrap();
}

/// The same two lines taken in the other order give the same curve, read backwards.
#[test]
fn the_blend_does_not_depend_on_which_end_is_picked_first() {
    let mut sk = Sketch::new();
    let a = sk.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let b = sk.add_drawn_wire_in(&[v(20.0, 10.0, 5.0), v(20.0, 10.0, 25.0)], WireSpace::Component).unwrap();
    let forward = sk.blend_wire_ends((&a, WireEnd::End), (&b, WireEnd::Start)).unwrap();
    let backward = sk.blend_wire_ends((&b, WireEnd::Start), (&a, WireEnd::End)).unwrap();
    let (f, r) = (wire(&sk, &forward).fit.clone(), wire(&sk, &backward).fit.clone());
    assert!(f.iter().zip(r.iter().rev()).all(|(p, q)| near(*p, *q)), "{f:?} vs {r:?}");
}

/// An arc of radius 10 about the origin, counter-clockwise about +Z from (10, 0, 0) through
/// (0, 10, 0) to (−10, 0, 0): it arrives at its end heading −Y, and read backwards it leaves its
/// start heading −Y too.
#[test]
fn an_arc_runs_on_along_its_circles_tangent() {
    let mut sk = Sketch::new();
    let arc = sk.add_drawn_arc_in(&[v(10.0, 0.0, 0.0), v(0.0, 10.0, 0.0), v(-10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let (at, dir) = leaving(&sk, &arc, WireEnd::End);
    assert!(near(at, v(-10.0, 0.0, 0.0)) && near(dir, v(0.0, -1.0, 0.0)), "{at:?} {dir:?}");
    let (at, dir) = leaving(&sk, &arc, WireEnd::Start);
    assert!(near(at, v(10.0, 0.0, 0.0)) && near(dir, v(0.0, -1.0, 0.0)), "{at:?} {dir:?}");
}

/// A control point spline leaves each end along its control polygon's leg there; a fit point
/// spline leaves each end straight away from the next fit point (its mirrored end condition).
#[test]
fn splines_run_on_along_their_own_end_tangents() {
    let mut sk = Sketch::new();
    let control =
        sk.add_drawn_control_in(&[v(0.0, 0.0, 0.0), v(0.0, 0.0, 4.0), v(5.0, 0.0, 8.0), v(9.0, 0.0, 8.0)], 3, WireSpace::Component).unwrap();
    assert!(near(leaving(&sk, &control, WireEnd::Start).1, v(0.0, 0.0, -1.0)));
    assert!(near(leaving(&sk, &control, WireEnd::End).1, v(1.0, 0.0, 0.0)));
    let fit = sk.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), v(3.0, 4.0, 0.0), v(10.0, 4.0, 6.0)], WireSpace::Component).unwrap();
    assert!(near(leaving(&sk, &fit, WireEnd::Start).1, v(-0.6, -0.8, 0.0)));
    let last = 85.0_f64.sqrt();
    assert!(near(leaving(&sk, &fit, WireEnd::End).1, v(7.0 / last, 0.0, 6.0 / last)));
}

/// A model edge's curve ([`bend`]), shown by two coarse chords. Its exact tangent at its end is
/// −X and at its start +Y; the chords point elsewhere, so the direction can only have come from
/// the exact curve.
#[test]
fn an_included_edge_gives_its_exact_tangent_not_its_display_chord() {
    let shown = bend_shown();
    let mut sk = Sketch::new();
    let edge = included(&mut sk, &shown, Some(bend(false)));
    let (at, dir) = leaving(&sk, &edge, WireEnd::End);
    assert!(near(at, v(0.0, 20.0, 30.0)) && near(dir, v(-1.0, 0.0, 0.0)), "{at:?} {dir:?}");
    let (at, dir) = leaving(&sk, &edge, WireEnd::Start);
    assert!(near(at, v(20.0, 0.0, 30.0)) && near(dir, v(0.0, -1.0, 0.0)), "{at:?} {dir:?}");
    // The same edge kept the other way round (its interval runs from 1 down to 0).
    let turned: Vec<Vec3> = shown.iter().rev().copied().collect();
    let edge = included(&mut sk, &turned, Some(bend(true)));
    assert!(near(leaving(&sk, &edge, WireEnd::Start).1, v(-1.0, 0.0, 0.0)));
    assert!(near(leaving(&sk, &edge, WireEnd::End).1, v(0.0, -1.0, 0.0)));
    // A curve known only as its points runs on along its last segment.
    let points_only = included(&mut sk, &[v(0.0, 0.0, 0.0), v(1.0, 0.0, 0.0), v(1.0, 1.0, 0.0)], None);
    assert!(near(leaving(&sk, &points_only, WireEnd::End).1, v(0.0, 1.0, 0.0)));
    assert!(near(leaving(&sk, &points_only, WireEnd::Start).1, v(-1.0, 0.0, 0.0)));
}

/// A line ending at (0, 0, 0) heading −X, and the included edge above ending at
/// (0, 20, 30) heading −X: the ends are √(20² + 30²) = √1300 apart, and both inner control
/// points sit a third of that on along −X.
#[test]
fn a_blend_joins_a_drawn_line_to_an_included_edge() {
    let mut sk = Sketch::new();
    let line = sk.add_drawn_wire_in(&[v(10.0, 0.0, 0.0), v(0.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let edge = included(&mut sk, &bend_shown(), Some(bend(false)));
    let id = sk.blend_wire_ends((&line, WireEnd::End), (&edge, WireEnd::End)).unwrap();
    let reach = 1300.0_f64.sqrt() / 3.0;
    let want = [v(0.0, 0.0, 0.0), v(-reach, 0.0, 0.0), v(-reach, 20.0, 30.0), v(0.0, 20.0, 30.0)];
    let got = &wire(&sk, &id).fit;
    assert!(got.iter().zip(want).all(|(p, q)| near(*p, q)), "{got:?}");
}

#[test]
fn a_blend_is_refused_where_there_is_nothing_to_join() {
    let mut sk = Sketch::new();
    let a = sk.add_drawn_wire_in(&[v(0.0, 0.0, 0.0), v(10.0, 0.0, 0.0)], WireSpace::Component).unwrap();
    let b = sk.add_drawn_wire_in(&[v(10.0, 0.0, 0.0), v(10.0, 0.0, 10.0)], WireSpace::Component).unwrap();
    let point = sk.add_drawn_wire_in(&[v(5.0, 5.0, 5.0)], WireSpace::Component).unwrap();
    let world = sk.add_drawn_wire_in(&[v(50.0, 0.0, 0.0), v(60.0, 0.0, 0.0)], WireSpace::World).unwrap();
    let before = sk.clone();
    let refused = |sk: &mut Sketch, a: (&str, WireEnd), b: (&str, WireEnd)| sk.blend_wire_ends(a, b).unwrap_err().to_string();
    assert!(refused(&mut sk, (&a, WireEnd::End), (&b, WireEnd::Start)).contains("same place"));
    assert!(refused(&mut sk, (&a, WireEnd::End), (&a, WireEnd::End)).contains("same place"));
    assert!(refused(&mut sk, (&a, WireEnd::End), (&point, WireEnd::Start)).contains("is a 3D point"));
    assert!(refused(&mut sk, (&a, WireEnd::End), ("w99", WireEnd::Start)).contains("w99"));
    assert!(refused(&mut sk, (&a, WireEnd::End), (&world, WireEnd::Start)).contains("different coordinates"));
    assert_eq!(sk.wires, before.wires, "a refused blend leaves the sketch as it was");
    // The two ends of one curve can be joined: an open curve closed by its blend.
    let id = sk.blend_wire_ends((&b, WireEnd::End), (&a, WireEnd::Start)).unwrap();
    assert_eq!(wire(&sk, &id).fit.len(), 4);
}
