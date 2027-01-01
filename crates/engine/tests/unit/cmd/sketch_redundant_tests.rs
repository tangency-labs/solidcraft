//! Redundant but consistent constraints (#687): rectangles of one size drawn around a shared
//! corner (a "clover"), or onto each other's sides, imply some of their constraints twice. Those
//! are kept (and reported as redundant) or not added at all; only constraints that conflict
//! with the sketch are refused.

use cad_values::Vec2;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::prelude::*;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    match s.execute(id, &p) {
        Ok(v) => v,
        Err(e) => panic!("{id} {p}: {e}"),
    }
}

fn new_sketch() -> Session {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    s
}

fn sketch(s: &Session) -> solidcraft_sketch::Sketch {
    s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone()
}

fn report(s: &Session) -> solidcraft_sketch::SolveReport {
    s.model.state().sketch(s.active_sketch.unwrap()).unwrap().report.clone()
}

fn glyphs(s: &mut Session) -> Value {
    run(s, "sketch.glyphs", json!({}))
}

/// The four quadrants around `c`, each `w` square: bottom-left, bottom-right, top-right,
/// top-left (each next one shares a side with the one before; the last shares two).
fn quadrants(c: [f64; 2], w: f64) -> [([f64; 2], [f64; 2]); 4] {
    let [x, y] = c;
    [([x - w, y - w], [x, y]), ([x, y - w], [x + w, y]), ([x, y], [x + w, y + w]), ([x - w, y], [x, y + w])]
}

fn horizontal_vertical(sk: &solidcraft_sketch::Sketch) -> usize {
    sk.constraints
        .iter()
        .filter(|c| matches!(c.kind, solidcraft_sketch::ConstraintKind::Horizontal { .. } | solidcraft_sketch::ConstraintKind::Vertical { .. }))
        .count()
}

/// The owner's steps: rectangles of one size (typed 10 × 10) drawn snapped onto a shared
/// corner, 2, 3 and 4 of them. Every one is accepted; a size the sketch already has becomes a
/// driven (reference) dimension, and the sketch ends fully constrained.
#[test]
fn a_clover_of_same_size_rectangles_drawn_by_snapping_is_accepted() {
    for n in 2..=4 {
        let mut s = new_sketch();
        for (i, (a, b)) in quadrants([0.0, 0.0], 10.0).iter().take(n).enumerate() {
            let r = s.execute(
                "sketch.draw.dimensioned",
                &json!({"command": "sketch.rectangle.two_point", "params": {"p0": a, "p1": b}, "dimensions": {"width": 10, "height": 10}}),
            );
            let r = r.unwrap_or_else(|e| panic!("rectangle {i} of {n}: {e}"));
            assert_eq!(r["sketch"]["solved"], true, "{r}");
        }
        let g = glyphs(&mut s);
        assert_eq!(g["fully_constrained"], true, "{n} rectangles: {g}");
        assert_eq!(g["conflicts"], json!([]), "{g}");
        let sk = sketch(&s);
        assert_eq!(sk.curves.len(), 4 * n);
        // Shared sides carry one horizontal/vertical, not two: 4 for the first rectangle, 3 for
        // each with one shared side, 2 for the last of four (two shared sides).
        let expected = [0, 4, 7, 10, 12][n];
        assert_eq!(horizontal_vertical(&sk), expected, "{n} rectangles");
        // Each later rectangle's size along a shared side is a reference dimension.
        let driven = sk.constraints.iter().filter(|c| c.driven).count();
        assert_eq!(driven, [0, 0, 1, 2, 4][n], "{n} rectangles");
        for (a, b) in quadrants([0.0, 0.0], 10.0).iter().take(n) {
            for corner in [Vec2::new(a[0], a[1]), Vec2::new(b[0], b[1])] {
                assert!(sk.points.iter().any(|p| p.pos.dist(corner) < 1e-9), "{n} rectangles: corner {corner:?} moved");
            }
        }
    }
}

/// Undimensioned, the same clover is drawn without a single redundant constraint: shared
/// sides are not constrained twice, and the freedom left is the two column widths and the two
/// row heights.
#[test]
fn rectangles_sharing_sides_do_not_constrain_a_side_twice() {
    let mut s = new_sketch();
    for (a, b) in quadrants([50.0, 50.0], 10.0) {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": a, "p1": b}));
    }
    let rep = report(&s);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.redundant, Vec::<String>::new());
    // Free: the shared corner (2), two column widths, two row heights.
    assert_eq!(rep.dof, 6);
    assert_eq!(horizontal_vertical(&sketch(&s)), 12);
}

/// Two rectangles on one side: the second only adds its width.
#[test]
fn shared_edge_rectangles() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    let r = run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [25, 10]}));
    // Three of its sides' directions (the two corners on the first rectangle merge into its points).
    assert_eq!(r["constraints"].as_array().map(Vec::len), Some(3), "{r}");
    let rep = report(&s);
    assert_eq!(rep.dof, 3, "the first one's width and height, the second one's width");
    assert!(rep.redundant.is_empty());
    // Sized and placed, all of it is fixed.
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 10}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 10}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l5"], "value": 15}));
    assert_eq!(glyphs(&mut s)["fully_constrained"], true);
}

/// Two separately drawn 10 × 10 squares snapped corner to corner: the second snap is implied by
/// the first and the equal sizes. It is kept, reported as redundant along with what implies
/// it, and the degrees of freedom and the fully constrained state are unchanged.
#[test]
fn snapping_a_second_corner_of_same_size_rectangles_is_redundant_not_refused() {
    let mut s = new_sketch();
    for (a, b) in [([0.0, 0.0], [10.0, 10.0]), ([20.0, 0.0], [30.0, 10.0])] {
        run(
            &mut s,
            "sketch.draw.dimensioned",
            json!({"command": "sketch.rectangle.two_point", "params": {"p0": a, "p1": b}, "dimensions": {"width": 10, "height": 10}}),
        );
    }
    // The second square's bottom-left corner onto the first one's bottom-right.
    run(&mut s, "sketch.constraint.coincident", json!({"a": "l5.start", "b": "l1.end"}));
    let dof = report(&s).dof;
    assert_eq!(dof, 0, "the first square is on the origin, the second one placed by its corner");
    // Its top-left corner is already on the first one's top-right.
    let r = run(&mut s, "sketch.constraint.coincident", json!({"a": "l7.end", "b": "l2.end"}));
    assert_eq!(r["redundant"], true, "{r}");
    assert!(!r["determined_by"].as_array().is_none_or(Vec::is_empty), "{r}");
    let rep = report(&s);
    assert_eq!((rep.ok(), rep.dof), (true, 0));
    assert_eq!(rep.redundant, vec![r["constraint"].as_str().unwrap().to_string()]);
    let g = glyphs(&mut s);
    assert_eq!(g["fully_constrained"], true);
    let flagged: Vec<&Value> = g["glyphs"].as_array().unwrap().iter().filter(|x| x["redundant"] == true).collect();
    assert_eq!(flagged.len(), 1, "{g}");
    // Drawing-time inferences ask for redundant ones to be left out.
    let e = s.execute("sketch.constraint.horizontal_vertical", &json!({"line": "l8", "if_redundant": "refuse"})).unwrap_err().to_string();
    assert!(e.contains("already determined by"), "{e}");
}

/// A size the sketch already has, dimensioned again: refused as already determined (naming
/// what determines it), or placed as a driven dimension; an equal constraint the sketch already
/// implies is kept as redundant.
#[test]
fn redundant_equal_dimensions() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [20, 10]}));
    let height = run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 10}));
    let k = sketch(&s).constraints.iter().find(|c| c.param.as_deref() == height["param"].as_str()).map(|c| c.id.clone()).unwrap();
    // The second one's right side is as tall as the shared side.
    let e = s.execute("sketch.dimension", &json!({"entities": ["l6"], "value": 10})).unwrap_err().to_string();
    assert!(e.contains("already determined by") && e.contains(&k), "{e}");
    let d = run(&mut s, "sketch.dimension", json!({"entities": ["l6"], "value": 10, "if_redundant": "driven"}));
    assert_eq!((d["driven"].clone(), d["redundant"].clone()), (json!(true), json!(true)), "{d}");
    // Equal widths, twice: the second is implied by the first.
    run(&mut s, "sketch.constraint.equal", json!({"a": "l1", "b": "l5"}));
    let before = report(&s).dof;
    let r = run(&mut s, "sketch.constraint.equal", json!({"a": "l3", "b": "l7"}));
    assert_eq!(r["redundant"], true, "{r}");
    assert_eq!(report(&s).dof, before);
    // Its driving value changes still solve with the redundant constraints present.
    let pname = height["param"].as_str().unwrap().to_string();
    run(&mut s, "parameters.change", json!({"name": pname, "expression": "14 mm"}));
    let sk = sketch(&s);
    assert!(report(&s).ok());
    let len = |id: &str| {
        let c = sk.curve_index(id).unwrap();
        let solidcraft_sketch::CurveKind::Line { a, b } = sk.curves[c].kind else { panic!() };
        sk.points[a].pos.dist(sk.points[b].pos)
    };
    assert!((len("l6") - 14.0).abs() < 1e-7 && (len("l4") - 14.0).abs() < 1e-7);
}

/// A constraint that does not hold where the others put the geometry still conflicts.
#[test]
fn a_conflicting_constraint_is_still_refused() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [10, 0], "p1": [20, 10]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 10}));
    let before = sketch(&s).constraints.len();
    // The second one's right side cannot be 12 while the shared side is 10.
    let e = s.execute("sketch.dimension", &json!({"entities": ["l6"], "value": 12})).unwrap_err().to_string();
    assert!(e.contains("over-constrain") || e.contains("conflicts"), "{e}");
    let e = s.execute("sketch.dimension", &json!({"entities": ["l6"], "value": 12, "if_redundant": "driven"})).unwrap_err().to_string();
    assert!(e.contains("over-constrain") || e.contains("conflicts"), "{e}");
    // A vertical side cannot be horizontal.
    let e = s.execute("sketch.constraint.horizontal_vertical", &json!({"line": "l2", "mode": "horizontal"})).unwrap_err().to_string();
    assert!(e.contains("over-constrain"), "{e}");
    assert_eq!(sketch(&s).constraints.len(), before);
    assert!(report(&s).redundant.is_empty());
}

/// Dragging the shared corner of a clover moves all four rectangles with it, redundant
/// constraints and all.
#[test]
fn dragging_the_shared_corner_moves_every_rectangle() {
    let mut s = new_sketch();
    for (a, b) in quadrants([50.0, 50.0], 10.0) {
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": a, "p1": b}));
    }
    // A redundant equal and a redundant vertical, so the drag has some to carry.
    run(&mut s, "sketch.constraint.equal", json!({"a": "l1", "b": "l13"}));
    let r = run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l4"}));
    assert_eq!(r["redundant"], true, "{r}");
    assert!(!report(&s).redundant.is_empty());
    let centre = Vec2::new(50.0, 50.0);
    let id = sketch(&s).points.iter().find(|p| p.pos.dist(centre) < 1e-9).map(|p| p.id.clone()).unwrap();
    run(&mut s, "sketch.drag", json!({"entity": id, "from": [50, 50], "to": [56, 47]}));
    let sk = sketch(&s);
    let rep = report(&s);
    assert!(rep.ok(), "{rep:?}");
    let to = Vec2::new(56.0, 47.0);
    // Each rectangle still has a corner on the moved one and is still a rectangle.
    let shared_at_to: Vec<usize> = sk.points.iter().enumerate().filter(|(_, p)| p.pos.dist(to) < 1e-6).map(|(i, _)| i).collect();
    assert_eq!(shared_at_to.len(), 1, "all four rectangle corners share one merged point at the dragged spot: {shared_at_to:?}");
    let shared_idx = shared_at_to[0];
    let near_ends: usize = sk
        .curves
        .iter()
        .filter_map(|c| match c.kind {
            solidcraft_sketch::CurveKind::Line { a, b } => Some(usize::from(a == shared_idx) + usize::from(b == shared_idx)),
            _ => None,
        })
        .sum();
    assert_eq!(near_ends, 8, "{near_ends} rectangle side ends at the dragged spot");
    for l in &sk.curves {
        let solidcraft_sketch::CurveKind::Line { a, b } = l.kind else { continue };
        let d = sk.points[b].pos - sk.points[a].pos;
        assert!(d.x.abs() < 1e-7 || d.y.abs() < 1e-7, "{} is no longer axis-aligned: {d:?}", l.id);
    }
    assert!(sk.points.iter().all(|p| p.pos.dist(centre) > 1e-6), "nothing stayed behind at the old corner");
}

/// A horizontal on a line that already is (it was drawn so, inferred) is redundant, not an
/// error; the degrees of freedom do not change, and the sketch still turns fully constrained.
#[test]
fn an_explicit_redundant_constraint_keeps_the_dof_and_full_constraint() {
    let mut s = new_sketch();
    let l = run(&mut s, "sketch.line", json!({"points": [[0, 0], [10, 0]], "infer": true}))["curves"][0].as_str().unwrap().to_string();
    let r = run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": l}));
    assert_eq!(r["redundant"], true, "{r}");
    // Its start is on the origin (snapped): only its length is free.
    assert_eq!(report(&s).dof, 1);
    run(&mut s, "sketch.dimension", json!({"entities": [l], "value": 10}));
    let g = glyphs(&mut s);
    assert_eq!((g["dof"].clone(), g["fully_constrained"].clone()), (json!(0), json!(true)), "{g}");
    assert!(report(&s).point_determined.iter().all(|d| *d));
}

/// The centre and the radius of the arc `id` in `sk`.
fn arc_centre_radius(sk: &solidcraft_sketch::Sketch, id: &str) -> (Vec2, f64) {
    let c = sk.curve_index(id).unwrap();
    let solidcraft_sketch::CurveKind::Arc { c, a, .. } = sk.curves[c].kind else { panic!("{id} is an arc") };
    let centre = sk.points[c].pos;
    (centre, centre.dist(sk.points[a].pos))
}

/// The ends of the arc `id` in `sk`.
fn arc_ends(sk: &solidcraft_sketch::Sketch, id: &str) -> (Vec2, Vec2) {
    let c = sk.curve_index(id).unwrap();
    let solidcraft_sketch::CurveKind::Arc { a, b, .. } = sk.curves[c].kind else { panic!("{id} is an arc") };
    (sk.points[a].pos, sk.points[b].pos)
}

/// A line from (0, 0) to (20, 0), horizontal and dimensioned, with an arc over it whose third
/// point is `through`: an exact half circle when it is (10, 10), a hair off its chord when it is
/// (9, 10).
fn half_circle(through: [f64; 2]) -> Session {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
    run(&mut s, "sketch.arc.three_point", json!({"start": [20, 0], "end": [0, 0], "through": through}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1", "mode": "horizontal"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 20}));
    s
}

/// #21119: a radius dimension on an arc drawn as an exact half circle. The arc's centre lies on
/// the chord of its ends, so its radius is at a turning point: the dimension was called
/// redundant and placed as a reference dimension while the sketch still had a degree of freedom,
/// and a value typed for it was refused as over-constraining. It is a driving dimension: the
/// sketch becomes fully constrained, the half circle does not move, and a value moves the centre
/// off the chord.
#[test]
fn a_radius_dimension_on_an_exact_half_circle_is_driving_not_redundant() {
    let mut s = half_circle([10.0, 10.0]);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "radius"}));
    assert_ne!(r["redundant"], true, "{r}");
    assert_ne!(r["driven"], true, "{r}");
    let rep = report(&s);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 0, "{rep:?}");
    assert!(rep.redundant.is_empty(), "{rep:?}");
    let g = glyphs(&mut s);
    assert_eq!(g["fully_constrained"], true, "{g}");
    // The half circle did not move: its radius is still 10 mm and its centre still on the chord.
    let (centre, radius) = arc_centre_radius(&sketch(&s), "a1");
    assert!((radius - 10.0).abs() < 1e-9, "the radius moved: {radius}");
    assert!(centre.y.abs() < 1e-9, "the centre left the chord: {centre:?}");
}

/// #21119: the radius of an exact half circle and the arc's own geometry already put its centre
/// on the chord: the radius says how far the centre is from the ends, and the ends are the
/// line's, so the centre is on the chord. A constraint that says so again is redundant, and it
/// says what determines it.
#[test]
fn a_centre_on_the_chord_of_an_exact_half_circle_is_redundant() {
    let mut s = half_circle([10.0, 10.0]);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "radius"}));
    assert_ne!(r["redundant"], true, "{r}");
    let before = report(&s);
    assert_eq!(before.dof, 0, "{before:?}");
    // The centre on the chord of the line.
    let c = run(&mut s, "sketch.constraint.coincident", json!({"a": "l1", "b": "a1.center"}));
    assert_eq!(c["redundant"], true, "{c}");
    assert!(!c["determined_by"].as_array().is_none_or(Vec::is_empty), "{c}");
    // The constraint removes no degree of freedom: the sketch is as constrained as it was, and
    // the sketch's report names the constraint as the redundant one it is.
    let rep = report(&s);
    assert_eq!(rep.dof, before.dof, "{rep:?}");
    assert_eq!(rep.redundant, vec![c["constraint"].as_str().unwrap().to_string()], "{rep:?}");
}

/// #21119: two half circles that share a centre, each with a driving radius dimension. The
/// centre lies on the chord of both, so both radii are at a turning point; the analysis lifts
/// the centre off the chords to read their rows, and the lift of a centre is the sum of the
/// lifts of the arcs that use it. The second radius dimension drives as well.
#[test]
fn a_radius_dimension_on_each_of_two_arcs_that_share_a_centre_is_driving() {
    let mut s = new_sketch();
    // A line, and the half circle over it.
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [20, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [10, 0], "start": [20, 0], "end": [0, 0]}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1", "mode": "horizontal"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 20}));
    // A line across it, and the half circle over that line, with the same centre.
    run(&mut s, "sketch.line", json!({"points": [[10, -10], [10, 10]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": "a1.center", "start": [10, 10], "end": [10, -10]}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l2", "mode": "vertical"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 20}));
    // The second arc's radius first: both arcs are on their chord then, and the lift the
    // analysis makes is the one of both.
    run(&mut s, "sketch.dimension", json!({"entities": ["a2"], "type": "radius"}));
    let r1 = run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "radius"}));
    assert_ne!(r1["redundant"], true, "{r1}");
    assert_ne!(r1["driven"], true, "{r1}");
    let rep = report(&s);
    assert!(rep.ok(), "{rep:?}");
    assert!(rep.redundant.is_empty(), "{rep:?}");
}

/// #21119: two half circles that share a centre, with chords that are not perpendicular. The
/// lifts of the arcs that use the centre add up, and the sum can be parallel to one of the
/// chords: the centre would stay on that chord, where the radius of the arc over it is at a
/// turning point again, and the radius dimension on it would be called redundant. The centre
/// leaves every chord it lies on, and the radius dimension on the first arc drives.
#[test]
fn a_radius_dimension_on_an_arc_whose_shared_centre_lifts_onto_its_chord_is_driving() {
    let mut s = new_sketch();
    // The line of the first chord, and the half circle over it: the centre at the origin, the
    // radius 8.
    run(&mut s, "sketch.line", json!({"points": [[-8, 0], [8, 0]]}));
    run(&mut s, "sketch.arc.center_point", json!({"center": [0, 0], "start": [8, 0], "end": [-8, 0]}));
    run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1", "mode": "horizontal"}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 16}));
    // The half circle over the line from (-8, 6) to (8, -6), with the same centre: its radius
    // is 10 and its chord is not perpendicular to the first one.
    run(&mut s, "sketch.arc.center_point", json!({"center": "a1.center", "start": [-8, 6], "end": [8, -6]}));
    // The second arc's radius first: both arcs are on their chord then, and the lift the
    // analysis makes is the one of both.
    run(&mut s, "sketch.dimension", json!({"entities": ["a2"], "type": "radius"}));
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "radius"}));
    assert_ne!(r["redundant"], true, "{r}");
    assert_ne!(r["driven"], true, "{r}");
    let rep = report(&s);
    assert!(rep.ok(), "{rep:?}");
    assert!(rep.redundant.is_empty(), "{rep:?}");
}

/// The same arc a hair off its chord: the radius dimension was a driving one there already, and
/// it stays one (#21119). The arc measures 10.000125 mm and its centre is 0.05 mm off the
/// chord.
#[test]
fn a_radius_dimension_on_a_near_half_circle_stays_driving() {
    let mut s = half_circle([9.0, 10.0]);
    let r = run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "radius"}));
    assert_ne!(r["redundant"], true, "{r}");
    assert_ne!(r["driven"], true, "{r}");
    let rep = report(&s);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 0, "{rep:?}");
    assert!((r["measured"].as_f64().unwrap_or(0.0) - 10.000125).abs() < 1e-9, "{r}");
    let (centre, radius) = arc_centre_radius(&sketch(&s), "a1");
    assert!((radius - 10.000125).abs() < 1e-7, "the radius moved: {radius}");
    assert!((centre.y.abs() - 0.05).abs() < 1e-6, "the centre moved off its chord: {centre:?}");
}

/// A value typed for the radius of an exact half circle is accepted: the centre moves off the
/// chord and the arc keeps the line's two ends (#21119). The centre leaves the chord by
/// sqrt(12² − 10²) = 6.63325 mm, the height of the arc's triangle.
#[test]
fn a_radius_value_on_an_exact_half_circle_moves_the_centre_off_the_chord() {
    let mut s = half_circle([10.0, 10.0]);
    run(&mut s, "sketch.dimension", json!({"entities": ["a1"], "type": "radius", "value": 12}));
    let rep = report(&s);
    assert!(rep.ok(), "{rep:?}");
    assert_eq!(rep.dof, 0, "{rep:?}");
    let (centre, radius) = arc_centre_radius(&sketch(&s), "a1");
    assert!((radius - 12.0).abs() < 1e-7, "the radius did not take: {radius}");
    assert!((centre.y.abs() - 44.0_f64.sqrt()).abs() < 1e-6, "the centre is not 6.63325 off the chord: {centre:?}");
    let (start, end) = arc_ends(&sketch(&s), "a1");
    assert!((start.x - 20.0).abs() < 1e-7 && (start.y).abs() < 1e-7, "the start left the line: {start:?}");
    assert!(end.x.abs() < 1e-7 && end.y.abs() < 1e-7, "the end left the line: {end:?}");
}

/// A genuinely redundant constraint is still reported as redundant (#21119): a second vertical
/// on a line that is vertical already.
#[test]
fn a_second_vertical_on_a_vertical_line_stays_redundant() {
    let mut s = new_sketch();
    run(&mut s, "sketch.line", json!({"points": [[0, 0], [0, 10]], "infer": true}));
    let r = run(&mut s, "sketch.constraint.horizontal_vertical", json!({"line": "l1", "mode": "vertical"}));
    assert_eq!(r["redundant"], true, "{r}");
    assert_eq!(report(&s).dof, 1);
}

/// An arc slot is drawn with nothing redundant, as a straight slot is: its caps are tangent to
/// both sides, which already makes them equal (#8355). Its six degrees of freedom are the
/// centre, radius, start, sweep and width, and the two caps stay equal when the width changes.
#[test]
fn an_arc_slot_is_drawn_without_a_redundant_constraint() {
    for (cmd, p) in [
        ("sketch.slot.arc_center", json!({"center": [30, 30], "start": [50, 30], "end": [30, 50], "width": 6})),
        ("sketch.slot.arc_three_point", json!({"start": [30, 30], "through": [40, 35], "end": [50, 30], "width": 3})),
    ] {
        let mut s = new_sketch();
        let out = run(&mut s, cmd, p);
        let rep = report(&s);
        assert!(rep.ok(), "{cmd}: {rep:?}");
        assert_eq!((rep.dof, rep.redundant.clone()), (6, Vec::<String>::new()), "{cmd}: {rep:?}");
        let id = |i: usize| out["curves"][i].as_str().unwrap().to_string();
        let (end_cap, start_cap) = (id(1), id(3));
        let r = run(&mut s, "sketch.dimension", json!({"entities": [end_cap], "type": "diameter", "value": 8}));
        assert_ne!(r["redundant"], true, "{cmd}: {r}");
        let sk = sketch(&s);
        let radius = |c: &str| match sk.curves[sk.curve_index(c).unwrap()].kind {
            solidcraft_sketch::CurveKind::Arc { c, a, .. } => sk.points[c].pos.dist(sk.points[a].pos),
            _ => panic!("{c} is a cap arc"),
        };
        assert!(
            (radius(&end_cap) - 4.0).abs() < 1e-7 && (radius(&start_cap) - 4.0).abs() < 1e-7,
            "{cmd}: caps {} and {}",
            radius(&end_cap),
            radius(&start_cap)
        );
        let rep = report(&s);
        assert_eq!((rep.dof, rep.redundant), (5, Vec::<String>::new()), "{cmd}");
    }
}

/// The height of a line, as the sketch measures it.
fn line_height(sk: &solidcraft_sketch::Sketch, id: &str) -> f64 {
    let c = sk.curve_index(id).unwrap();
    let solidcraft_sketch::CurveKind::Line { a, b } = sk.curves[c].kind else { panic!() };
    solidcraft_sketch::measure_dimension(sk, &solidcraft_sketch::ConstraintKind::DistanceY { p: a, q: b, value: 0. }).unwrap().abs()
}

/// #32863: after a source dimension is deleted, the offset side still takes a driving
/// dimension: it moves the source rectangle with it, at the offset's own distance.
#[test]
fn a_driving_dimension_on_an_offset_side_moves_its_source() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [32.5, 47]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 65}));
    let height = run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 94}));
    let off = run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2", "l3", "l4"], "distance": 4, "side": [1, 1]}));
    // The offset's copies run in its sources' order: the second is the copy of the right side.
    let side = off["curves"][1].as_str().unwrap().to_string();
    let items = json!({"items": [{"type": "sketch_constraint", "id": height["created"]["dimensions"][0]}]});
    run(&mut s, "select.set", items.clone());
    run(&mut s, "selection.delete", items);
    assert_eq!(run(&mut s, "sketch.inspect", json!({}))["dof"], 1);
    let dim = run(&mut s, "sketch.dimension", json!({"entities": [side], "value": 80}));
    assert_eq!(dim["sketch"]["dof"], 0, "{dim}");
    let sk = sketch(&s);
    assert!((line_height(&sk, "l2") - 88.0).abs() < 1e-6, "the source side follows: {}", line_height(&sk, "l2"));
    assert!((line_height(&sk, &side) - 80.0).abs() < 1e-6);
    // The offset's own distance is untouched.
    assert_eq!(sk.offset_distance(&side), Some(4.0));
    let rep = report(&s);
    assert_eq!((rep.ok(), rep.dof, rep.redundant.len()), (true, 0, 0), "{rep:?}");
}

/// #6335: a circle of radius 20 with a ring 5 outside or inside it. The ring takes the size, 30 mm
/// radius given as a radius or a diameter, and the circle follows at 25 or 35: nothing is left to
/// drag. Another size moves both again, and a size on the circle as well is one too many.
#[test]
fn a_size_on_an_offset_ring_sizes_its_circle_too() {
    let radius = |s: &Session, id: &str| {
        let sk = sketch(s);
        let solidcraft_sketch::CurveKind::Circle { r, .. } = sk.curves[sk.curve_index(id).unwrap()].kind else { panic!("{id} is a circle") };
        r
    };
    for (side, gap) in [([40, 0], 5.0), ([1, 0], -5.0)] {
        for (kind, value) in [("radius", 30), ("diameter", 60)] {
            let mut s = new_sketch();
            let circle = run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}))["curves"][0].as_str().unwrap().to_string();
            let off = run(&mut s, "sketch.offset", json!({"curves": [circle], "distance": 5, "side": side}));
            let ring = off["curves"][0].as_str().unwrap().to_string();
            assert!((radius(&s, &ring) - 20.0 - gap).abs() < 1e-9 && off["sketch"]["dof"] == 1, "{off}");
            let dim = run(&mut s, "sketch.dimension", json!({"entities": [ring], "type": kind, "value": value}));
            assert_eq!(dim["sketch"]["dof"], 0, "{dim}");
            let sizes = |s: &Session, outer: f64| {
                assert!((radius(s, &ring) - outer).abs() < 1e-6, "{kind} {gap}: the ring is {}", radius(s, &ring));
                assert!((radius(s, &circle) - outer + gap).abs() < 1e-6, "{kind} {gap}: the circle is {}", radius(s, &circle));
                let rep = report(s);
                assert_eq!((rep.ok(), rep.dof, rep.redundant.len()), (true, 0, 0), "{rep:?}");
            };
            sizes(&s, 30.0);
            run(&mut s, "parameters.change", json!({"name": dim["param"], "expression": format!("{} mm", value * 2)}));
            sizes(&s, 60.0);
            // The offset's own distance still works: the ring keeps its size, the circle moves.
            run(&mut s, "parameters.change", json!({"name": off["param"], "expression": "8 mm"}));
            assert!((radius(&s, &ring) - 60.0).abs() < 1e-6, "{}", radius(&s, &ring));
            assert!((radius(&s, &circle) - 60.0 + gap.signum() * 8.0).abs() < 1e-6, "{}", radius(&s, &circle));
            let e = s.execute("sketch.dimension", &json!({"entities": [circle], "type": "radius", "value": 10})).unwrap_err().to_string();
            assert!(e.contains("over-constrain"), "{e}");
            // Without its size the pair is free again, and stays as it is.
            let gone = run(&mut s, "sketch.delete", json!({"entities": [dim["created"]["dimensions"][0]]}));
            assert_eq!(gone["sketch"]["dof"], 1, "{gone}");
            assert!((radius(&s, &ring) - radius(&s, &circle) - gap.signum() * 8.0).abs() < 1e-6);
        }
    }
}

/// #6335: a ring 5 outside its circle can't be 4 or 5 mm in radius: that leaves the circle no
/// radius. The size is refused and both keep theirs. At 6 the circle is 1.
#[test]
fn a_ring_too_small_for_its_offset_is_refused() {
    let mut s = new_sketch();
    run(&mut s, "sketch.circle.center", json!({"center": [0, 0], "radius": 20}));
    let off = run(&mut s, "sketch.offset", json!({"curves": ["c1"], "distance": 5, "side": [40, 0]}));
    let before = sketch(&s);
    for value in [4, 5] {
        let refused = s.execute("sketch.dimension", &json!({"entities": [off["curves"][0]], "type": "radius", "value": value}));
        assert!(refused.is_err(), "{value}: {refused:?}");
        assert_eq!(sketch(&s).curves, before.curves);
    }
    let dim = run(&mut s, "sketch.dimension", json!({"entities": [off["curves"][0]], "type": "radius", "value": 6}));
    let circle = |s: &Session| match sketch(s).curves[0].kind {
        solidcraft_sketch::CurveKind::Circle { r, .. } => r,
        ref other => panic!("{other:?}"),
    };
    assert!((circle(&s) - 1.0).abs() < 1e-6, "{}", circle(&s));
    // Edited down later, it is refused just the same.
    assert!(s.execute("parameters.change", &json!({"name": dim["param"], "expression": "4 mm"})).is_err());
    assert!((circle(&s) - 1.0).abs() < 1e-6, "{}", circle(&s));
}

/// #32863: a driven dimension on the offset side toggles driving once a source dimension is
/// gone, and the source keeps the side at the length the driven one measured.
#[test]
fn a_driven_dimension_on_an_offset_side_toggles_driving() {
    let mut s = new_sketch();
    run(&mut s, "sketch.rectangle.center", json!({"center": [0, 0], "corner": [32.5, 47]}));
    run(&mut s, "sketch.dimension", json!({"entities": ["l1"], "value": 65}));
    let height = run(&mut s, "sketch.dimension", json!({"entities": ["l2"], "value": 94}));
    let off = run(&mut s, "sketch.offset", json!({"curves": ["l1", "l2", "l3", "l4"], "distance": 4, "side": [1, 1]}));
    let side = off["curves"][1].as_str().unwrap().to_string();
    let items = json!({"items": [{"type": "sketch_constraint", "id": height["created"]["dimensions"][0]}]});
    run(&mut s, "select.set", items.clone());
    run(&mut s, "selection.delete", items);
    let driven = run(&mut s, "sketch.dimension", json!({"entities": [side], "driven": true}));
    assert_eq!(driven["measured"], json!(86.0), "{driven}");
    let cid = driven["created"]["dimensions"][0].as_str().unwrap().to_string();
    let toggled = run(&mut s, "sketch.toggle_driven", json!({"constraint": cid, "driven": false}));
    assert_eq!(toggled["sketch"]["dof"], 0, "{toggled}");
    let sk = sketch(&s);
    assert!((line_height(&sk, "l2") - 94.0).abs() < 1e-6, "the source keeps the side's measured length: {}", line_height(&sk, "l2"));
    let rep = report(&s);
    assert_eq!((rep.ok(), rep.dof), (true, 0), "{rep:?}");
}
