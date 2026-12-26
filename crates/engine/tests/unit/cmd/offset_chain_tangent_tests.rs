#![allow(clippy::unwrap_used, clippy::panic)]
//! #11597: offsetting a chain of an arc, a line and a spline.
use cad_geom::det::DetMath;
use cad_geom::prelude::*;
use serde_json::Value;
use solidcraft_derive::json;

use crate::Session;

fn run(s: &mut Session, command: &str, params: Value) -> Value {
    s.execute(command, &params).unwrap_or_else(|error| panic!("{command} {params}: {error}"))
}

/// An arc, a line and a control-point spline meeting end to end (the line leaves the arc's end
/// and the spline leaves the line's end going the same way).
fn chain() -> (Session, Vec<String>) {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let mut ids = Vec::new();
    let mut id_of = |v: Value| ids.push(v["curves"][0].as_str().unwrap().to_string());
    id_of(run(
        &mut s,
        "sketch.arc.three_point",
        json!({"start": [27.057152168740334, 4.6392170815647855], "through": [29.1011788575, 6.683243770299466], "end": [27.057152168731445, 8.7272704590365]}),
    ));
    id_of(run(
        &mut s,
        "sketch.line",
        json!({"points": [[27.057152168728745, 8.72727045903728], [3.3203869526962912, 8.727270459038918]], "connect": false}),
    ));
    id_of(run(
        &mut s,
        "sketch.spline.control_point",
        json!({"connect": false, "points": [[3.320386952696254, 8.727270459038918], [1.8337408439045355, 8.7272704590], [1.2130077051, 10.6284037520], [1.6440729637, 13.3010122908], [3.3203869527, 16.7840253217], [6.0690326225, 19.6015032445], [9.8223501930, 21.9267287781], [14.9488315292, 22.8085245156], [16.7566174523, 22.8085245156]]}),
    ));
    (s, ids)
}

#[test]
fn offsetting_an_arc_line_and_spline_chain_works() {
    for (all, chain_on) in [(true, true), (true, false), (false, true)] {
        for distance in [1.0, 0.5, -1.0] {
            let (mut s, ids) = chain();
            let curves = if all { json!(ids) } else { json!([ids[0]]) };
            let r = s.execute("sketch.offset", &json!({"curves": curves, "distance": distance, "chain": chain_on}));
            assert!(r.is_ok(), "{curves} chain {chain_on} distance {distance}: {:?}", r.err());
        }
    }
}

/// The 1 mm chain offset is the right curves, not just some curves: the chain's two ends are
/// offset by exactly 1 mm. On main this fails with "offset source has a stationary tangent"
/// (#11597). The chain meets without a corner, so its offset is one curve per kind (#4590 on the
/// tracker): the arc's an arc, the line's a line, the spline's a spline.
#[test]
fn the_chain_offset_ends_lie_one_millimetre_from_the_source_ends() {
    let (mut s, ids) = chain();
    let r = run(&mut s, "sketch.offset", json!({"curves": ids, "distance": 1.0, "chain": true}));
    let curves = r["curves"].as_array().unwrap();
    let sk = s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone();
    let kinds: Vec<&str> = curves
        .iter()
        .map(|c| match sk.curves[sk.curve_index(c.as_str().unwrap()).unwrap()].kind {
            solidcraft_sketch::CurveKind::Arc { .. } => "arc",
            solidcraft_sketch::CurveKind::Line { .. } => "line",
            solidcraft_sketch::CurveKind::Spline { .. } => "spline",
            _ => "other",
        })
        .collect();
    assert_eq!(kinds, ["arc", "line", "spline"], "the chain offsets to one curve per kind: {curves:?}");
    let ends: Vec<_> = curves
        .iter()
        .flat_map(|c| {
            let k = &sk.curves[sk.curve_index(c.as_str().unwrap()).unwrap()].kind;
            let (a, b) = k.ends().unwrap();
            [sk.points[a].pos, sk.points[b].pos]
        })
        .collect();
    let near = |x: f64, y: f64| ends.iter().any(|p| (((p.x - x).det_powi(2) + (p.y - y).det_powi(2)).sqrt() - 1.0).abs() < 1e-6);
    assert!(near(27.057152168740334, 4.6392170815647855), "the arc's free end: {ends:?}");
    assert!(near(16.7566174523, 22.8085245156), "the spline's free end: {ends:?}");
}

fn curve_id(reply: Value) -> String {
    reply["curves"][0].as_str().unwrap().to_string()
}

fn sketch_of(s: &Session) -> solidcraft_sketch::Sketch {
    s.model.state().sketch(s.active_sketch.unwrap()).unwrap().sketch.clone()
}

/// Right-hand semicircle, radius 10, centre at the origin, stored from (0, −10) through
/// (10, 0) to (0, 10). At (10, 0) the walk runs upward, so its left side is −x, inward.
/// The line stored from (10, 0) to (10, −40) runs downward, so its left side is +x, outward.
/// The same positive distance would put the arc at radius 5 and the line at x = 15.
fn arc_and_tangent_line() -> (Session, String, String) {
    let mut s = crate::session();
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    let arc = curve_id(run(
        &mut s,
        "sketch.arc.center_point",
        json!({"center": [0.0, 0.0], "start": [0.0, -10.0], "end": [0.0, 10.0], "clockwise": false}),
    ));
    let line = curve_id(run(&mut s, "sketch.line", json!({"points": [[10.0, 0.0], [10.0, -40.0]], "connect": false})));
    run(&mut s, "sketch.constraint.fix", json!({"entity": arc, "fixed": true}));
    run(&mut s, "sketch.constraint.fix", json!({"entity": line, "fixed": true}));
    run(&mut s, "sketch.constraint.tangent", json!({"a": format!("{line}.start"), "b": arc}));
    (s, arc, line)
}

/// Offsetting the arc and the line one at a time, each by 0.01 mm on its own left, leaves a
/// 0.02 mm gap. That gap is not a fitted miss, so the line stays at x = 10.01 instead of being
/// pulled across the arc to x = 9.99.
#[test]
fn separate_tiny_offsets_of_a_tangent_arc_and_line_keep_their_own_places() {
    let (mut s, arc, line) = arc_and_tangent_line();
    run(&mut s, "sketch.offset", json!({"curves": [arc], "distance": 0.01, "chain": false}));
    run(&mut s, "sketch.offset", json!({"curves": [line], "distance": 0.01, "chain": false}));
    let sk = sketch_of(&s);
    let mut saw = false;
    for curve in &sk.curves {
        if curve.id == line {
            continue;
        }
        let solidcraft_sketch::CurveKind::Line { a, b } = curve.kind else { continue };
        let (a, b) = (sk.points[a].pos, sk.points[b].pos);
        if (a.y + 40.0).abs() > 1e-4 && (b.y + 40.0).abs() > 1e-4 {
            continue;
        }
        saw = true;
        assert!((a.x - 10.01).abs() < 1e-4 && (b.x - 10.01).abs() < 1e-4, "the line was pulled off its own offset: {a:?} {b:?}");
    }
    assert!(saw, "the offset line is missing");
}

/// A sketch saved with that offset line 0.02 mm short of the arc. Opening it solves
/// the sketch, and the line's end meets the arc.
#[test]
fn an_offset_line_saved_short_of_its_arc_meets_the_arc_on_open() {
    let (mut s, arc, line) = arc_and_tangent_line();
    let sketch = s.active_sketch.unwrap();
    run(&mut s, "sketch.offset", json!({"curves": [arc, line], "distance": 5.0, "chain": true}));
    let mut doc = (*s.doc).clone();
    let mut shortened = false;
    for feature in &mut doc.features {
        let solidcraft_doc::FeatureKind::Sketch { sketch: held, .. } = &mut feature.kind else { continue };
        if feature.id != sketch {
            continue;
        }
        for curve in &held.curves {
            let solidcraft_sketch::CurveKind::Line { a, b } = curve.kind else { continue };
            let (pa, pb) = (held.points[a].pos, held.points[b].pos);
            if (pa.x - 5.0).abs() > 1e-3 || (pb.x - 5.0).abs() > 1e-3 {
                continue;
            }
            let end = if pa.y.abs() <= pb.y.abs() { a } else { b };
            held.points[end].pos.y -= 0.02;
            shortened = true;
        }
    }
    assert!(shortened, "the offset line is missing from the saved sketch");
    let opened = Session::opened(doc, None);
    assert!(opened.model.results.iter().all(|r| r.error.is_none()), "{:?}", opened.model.results.iter().map(|r| &r.error).collect::<Vec<_>>());
    let state = opened.model.state();
    let sk = &state.sketch(sketch).unwrap().sketch;
    let mut saw = false;
    for curve in &sk.curves {
        let solidcraft_sketch::CurveKind::Line { a, b } = curve.kind else { continue };
        let (pa, pb) = (sk.points[a].pos, sk.points[b].pos);
        if (pa.x - 5.0).abs() > 1e-3 || (pb.x - 5.0).abs() > 1e-3 {
            continue;
        }
        let (contact, far) = if pa.y.abs() <= pb.y.abs() { (pa, pb) } else { (pb, pa) };
        assert!(contact.dist(cad_values::Vec2::new(5.0, 0.0)) < 1e-6, "the line stayed short of the arc: {contact:?}");
        assert!((far.y + 40.0).abs() < 1e-4, "the far end moved: {far:?}");
        saw = true;
    }
    assert!(saw, "the offset line is missing after open");
}

/// The arc decides the side. Positive 5 mm is to the arc's left, so the offset arc has
/// radius 5 and the line, which would otherwise step the other way, stands at x = 5 with
/// its contact on that arc. Flip keeps both on the grown side, radius 15 and x = 15.
/// Either curve may be picked first: the arc's own walk does not depend on that order.
#[test]
fn a_tangent_line_ending_on_an_arc_offsets_to_the_arcs_side() {
    for flip in [false, true] {
        for line_first in [false, true] {
            let (mut s, arc, line) = arc_and_tangent_line();
            let curves = if line_first { vec![line, arc] } else { vec![arc, line] };
            let made = run(&mut s, "sketch.offset", json!({"curves": curves, "distance": 5.0, "chain": true, "flip": flip}));
            let sk = sketch_of(&s);
            let radius = if flip { 15.0 } else { 5.0 };
            let mut saw_arc = false;
            let mut saw_line = false;
            for id in made["curves"].as_array().unwrap() {
                let id = id.as_str().unwrap();
                match sk.curves[sk.curve_index(id).unwrap()].kind {
                    solidcraft_sketch::CurveKind::Arc { c, a, .. } => {
                        let centre = sk.points[c].pos;
                        let start = sk.points[a].pos;
                        assert!(centre.x.abs() < 1e-6 && centre.y.abs() < 1e-6, "flip {flip}: {centre:?}");
                        assert!((start.dist(centre) - radius).abs() < 1e-6, "flip {flip}: radius {}", start.dist(centre));
                        saw_arc = true;
                    }
                    solidcraft_sketch::CurveKind::Line { a, b } => {
                        let (a, b) = (sk.points[a].pos, sk.points[b].pos);
                        assert!((a.x - radius).abs() < 1e-6 && (b.x - radius).abs() < 1e-6, "flip {flip} line first {line_first}: {a:?} {b:?}");
                        let contact = if a.y.abs() <= b.y.abs() { a } else { b };
                        let far = if a.y.abs() <= b.y.abs() { b } else { a };
                        assert!(contact.dist(cad_values::Vec2::new(radius, 0.0)) < 1e-6, "flip {flip}: contact {contact:?}");
                        assert!((far.y + 40.0).abs() < 1e-6, "flip {flip}: far {far:?}");
                        saw_line = true;
                    }
                    ref other => panic!("flip {flip}: {other:?}"),
                }
            }
            assert!(saw_arc && saw_line, "flip {flip} line first {line_first}: {}", made);
        }
    }
}

/// Conic from (0, 0) through (20, 15) to (40, 0), rho 0.5. At the top the walk runs in +x,
/// so its left side is +y. The line is stored the other way, from (20, 15) to (−10, 15), so
/// its own left side is −y. Positive 5 mm must move the line up to y = 20, and the end that
/// met the conic must lie on the conic's offset within the 1e-5 mm a profile joins.
#[test]
fn a_tangent_line_ending_on_a_conic_meets_the_offset() {
    for flip in [false, true] {
        for line_first in [false, true] {
            let mut s = crate::session();
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            let conic = curve_id(run(
                &mut s,
                "sketch.conic",
                json!({"start": [0.0, 0.0], "apex": [20.0, 30.0], "end": [40.0, 0.0], "rho": 0.5, "connect": false}),
            ));
            let line = curve_id(run(&mut s, "sketch.line", json!({"points": [[20.0, 15.0], [-10.0, 15.0]], "connect": false})));
            run(&mut s, "sketch.constraint.fix", json!({"entity": conic, "fixed": true}));
            run(&mut s, "sketch.constraint.fix", json!({"entity": line, "fixed": true}));
            run(&mut s, "sketch.constraint.tangent", json!({"a": format!("{line}.start"), "b": conic}));
            let curves = if line_first { vec![line.clone(), conic] } else { vec![conic, line.clone()] };
            let made = run(&mut s, "sketch.offset", json!({"curves": curves, "distance": 5.0, "chain": true, "flip": flip}));
            let sk = sketch_of(&s);
            let y = if flip { 10.0 } else { 20.0 };
            let mut line_ends = None;
            let mut hosts = Vec::new();
            for id in made["curves"].as_array().unwrap() {
                let id = id.as_str().unwrap();
                let curve = &sk.curves[sk.curve_index(id).unwrap()];
                match curve.kind {
                    solidcraft_sketch::CurveKind::Line { a, b } => line_ends = Some((sk.points[a].pos, sk.points[b].pos)),
                    _ => hosts.push(sk.curve_index(id).unwrap()),
                }
            }
            let (a, b) = line_ends.unwrap_or_else(|| panic!("flip {flip}: {made}"));
            let (contact, far) = if a.x >= b.x { (a, b) } else { (b, a) };
            assert!(far.dist(cad_values::Vec2::new(-10.0, y)) < 1e-6, "flip {flip} line first {line_first}: far {far:?}");
            assert!(contact.dist(cad_values::Vec2::new(20.0, y)) < 0.05, "flip {flip} line first {line_first}: contact {contact:?}");
            let gap = hosts.iter().flat_map(|ci| sk.exact_pieces(*ci)).map(|piece| piece.distance_to(contact)).fold(f64::INFINITY, f64::min);
            assert!(gap <= 1e-5, "flip {flip} line first {line_first}: the line ends {gap} mm from the conic offset");
        }
    }
}

/// The right-hand side of an ellipse, kept as one rational quadratic, the same kind of curve a
/// projected split-face edge keeps. It runs from 60° below the +x axis to 60° above it, so the
/// point (20, 0) is in the middle of the span, not an end. There the walk leaves upward and its
/// left side is −x. The line is stored downward, from (20, 0) to (20, −40), so its own left side
/// is +x. The two do not share an end, so they are not one chain: each would otherwise step to
/// the left of the way it was drawn. The tightest bend there has radius 11.25 mm, so 5 mm still
/// fits. Positive 5 mm follows the ellipse, to x = 15. Flip keeps both at x = 25. The end that
/// met the ellipse lies on the ellipse's offset within 1e-4 mm, the gap a profile joins.
#[test]
fn a_tangent_line_on_a_rational_ellipse_arc_offsets_to_the_arcs_side() {
    // A 120° circular arc of radius 20, then the y coordinates scaled by 3/4, is that elliptical
    // arc (half-widths 20 and 15). The shoulder weight is cos(60°) = 1/2, and (20, 0) is the
    // point in the middle.
    let root3 = 3.0_f64.sqrt();
    let p0 = [10.0, -7.5 * root3];
    let p2 = [10.0, 7.5 * root3];
    for flip in [false, true] {
        for line_first in [false, true] {
            let mut s = crate::session();
            run(&mut s, "sketch.create", json!({"plane": "XY"}));
            let arc = curve_id(run(
                &mut s,
                "sketch.spline.control_knots",
                json!({
                    "points": [p0, [40.0, 0.0], p2],
                    "degree": 2,
                    "knots": [0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                    "weights": [1.0, 0.5, 1.0]
                }),
            ));
            let line = curve_id(run(&mut s, "sketch.line", json!({"points": [[20.0, 0.0], [20.0, -40.0]], "connect": false})));
            run(&mut s, "sketch.constraint.fix", json!({"entity": arc, "fixed": true}));
            run(&mut s, "sketch.constraint.fix", json!({"entity": line, "fixed": true}));
            run(&mut s, "sketch.constraint.tangent", json!({"a": format!("{line}.start"), "b": arc}));
            let curves = if line_first { vec![line, arc] } else { vec![arc, line] };
            let made = run(&mut s, "sketch.offset", json!({"curves": curves, "distance": 5.0, "chain": true, "flip": flip}));
            let sk = sketch_of(&s);
            let x = if flip { 25.0 } else { 15.0 };
            let mut line_ends = None;
            let mut hosts = Vec::new();
            for id in made["curves"].as_array().unwrap() {
                let id = id.as_str().unwrap();
                let curve = &sk.curves[sk.curve_index(id).unwrap()];
                match curve.kind {
                    solidcraft_sketch::CurveKind::Line { a, b } => line_ends = Some((sk.points[a].pos, sk.points[b].pos)),
                    _ => hosts.push(sk.curve_index(id).unwrap()),
                }
            }
            let (a, b) = line_ends.unwrap_or_else(|| panic!("flip {flip} line first {line_first}: {made}"));
            let (contact, far) = if a.y.abs() <= b.y.abs() { (a, b) } else { (b, a) };
            assert!((far.x - x).abs() < 1e-4 && (far.y + 40.0).abs() < 1e-4, "flip {flip} line first {line_first}: far {far:?}");
            assert!((contact.x - x).abs() < 0.05, "flip {flip} line first {line_first}: contact {contact:?}");
            let gap = hosts.iter().flat_map(|ci| sk.exact_pieces(*ci)).map(|piece| piece.distance_to(contact)).fold(f64::INFINITY, f64::min);
            assert!(gap <= 1e-4, "flip {flip} line first {line_first}: the line ends {gap} mm from the ellipse offset");
        }
    }
}
