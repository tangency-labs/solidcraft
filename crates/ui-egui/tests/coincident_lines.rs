//! Coincident accepts clicked line bodies as well as explicit sketch points: two lines become collinear (#18232).

use crate::support;
use cad_geom::det::DetMath;

use serde_json::json;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::sketch::{ConstraintKind, WireConstraintKind};
use solidcraft_ui_egui::scenario::Harness;

fn setup() -> Harness {
    support::sketch_lines(&[[[10, 10], [30, 10]], [[35, 15], [35, 40]]], Some(false))
}

#[test]
fn clicked_lines_become_collinear_in_both_orders() {
    support::run_parallel(&[false, true], |&reverse| {
        let mut h = setup();
        let before = serde_json::to_value(&h.app.session.doc).unwrap();
        let undo = h.app.session.undo.len();
        // Away from each line's middle, which Coincident takes as a point (#26244).
        let picks = if reverse { [[35.0, 20.0], [13.0, 10.0]] } else { [[13.0, 10.0], [35.0, 20.0]] };
        h.run(
            &json!([{"start":"sketch.constraint.coincident"}, {"click":{"sketch":picks[0]}}, {"click":{"sketch":picks[1]}}, {"expect":{"errors":0}}]),
        )
        .unwrap();
        assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let collinear = sk.constraints.iter().filter(|c| matches!(c.kind, ConstraintKind::Collinear { .. })).count();
        assert_eq!(collinear, 1, "Coincident on two lines makes them collinear");
        assert!(!sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Coincident { .. })), "no endpoint is joined");
        // Both lines lie on one line: the second pick's ends are on the first's line.
        let (first, second) = if reverse { ("l2", "l1") } else { ("l1", "l2") };
        let end = |id: &str| sk.point(sk.resolve_point(id).unwrap()).unwrap();
        let (a, b) = (end(&format!("{first}.start")), end(&format!("{first}.end")));
        let len = (b.x - a.x).det_hypot(b.y - a.y);
        let dir = ((b.x - a.x) / len, (b.y - a.y) / len);
        for q in [end(&format!("{second}.start")), end(&format!("{second}.end"))] {
            let off = q - a;
            assert!((off.x * dir.1 - off.y * dir.0).abs() < 1e-6, "{second} is on {first}'s line");
        }
        assert_eq!(h.app.session.undo.len(), undo + 1);
        let after = serde_json::to_value(&h.app.session.doc).unwrap();
        h.run(&json!([{"call":"engine.execute","params":{"command":"edit.undo","params":{}}}])).unwrap();
        assert_eq!(serde_json::to_value(&h.app.session.doc).unwrap(), before);
        h.run(&json!([{"call":"engine.execute","params":{"command":"edit.redo","params":{}}}])).unwrap();
        assert_eq!(serde_json::to_value(&h.app.session.doc).unwrap(), after);
    });
}

#[test]
fn fixed_line_pair_rejects_without_changing_document_or_history() {
    let mut h = setup();
    h.run(&json!([
        {"call":"engine.execute","params":{"command":"sketch.constraint.fix","params":{"entity":"l1"}}},
        {"call":"engine.execute","params":{"command":"sketch.constraint.fix","params":{"entity":"l2"}}}
    ]))
    .unwrap();
    let before = serde_json::to_value(&h.app.session.doc).unwrap();
    let undo = h.app.session.undo.len();
    h.run(&json!([{"start":"sketch.constraint.coincident"},{"click":{"sketch":[13,10]}},{"click":{"sketch":[35,20]}}])).unwrap();
    assert!(h.app.status.as_ref().is_some_and(|(_, _, error)| *error));
    assert_eq!(serde_json::to_value(&h.app.session.doc).unwrap(), before);
    assert_eq!(h.app.session.undo.len(), undo);
}

/// A drawn 3D line's end is a point of its own in Coincident (#29210). With 3D curve points
/// selectable, clicking that end holds it to the 2D point, instead of the whole 3D line swinging
/// so that it passes through that point.
#[test]
fn clicking_a_3d_lines_end_holds_that_end_to_the_2d_point() {
    let mut h = Harness::new();
    h.run(&json!([
        {"call":"engine.execute","params":{"command":"sketch.create","params":{"plane":"XY"}}},
        {"call":"engine.execute","params":{"command":"sketch.line","params":{"points":[[10,10],[30,10]],"infer":false}}},
        {"call":"engine.execute","params":{"command":"sketch.options","params":{"sketch_3d":true}}},
        {"call":"engine.execute","params":{"command":"sketch.line3d","params":{"points":[[40,40,0],[60,50,20]]}}},
        {"call":"ui.prefs","params":{"select_3d_curve_points":true}},
        {"call":"ui.view","params":{"view":"top"}},
        {"call":"ui.view","params":{"view":"fit"}},
        {"frames":2},
        {"start":"sketch.constraint.coincident"},
        {"click":{"world":[60,50,20]}},
        {"click":{"sketch":[30,10]}}
    ]))
    .unwrap();
    assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", h.app.status);
    let state = h.app.session.world_state().unwrap();
    let ss = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
    let sk = &ss.sketch;
    assert!(
        !sk.wire_constraints.iter().any(|c| matches!(c.kind, WireConstraintKind::PointOnLine { .. })),
        "the whole 3D line is not swung onto the 2D point: {:?}",
        sk.wire_constraints
    );
    assert!(
        sk.wire_constraints.iter().any(|c| matches!(c.kind, WireConstraintKind::Coincident { .. })),
        "the clicked end is held to the 2D point: {:?}",
        sk.wire_constraints
    );
    let wire = sk.wires.iter().find(|w| w.fit.len() == 2).expect("the drawn 3D line");
    let target = ss.plane.to_world(sk.point(sk.resolve_point("l1.end").unwrap()).unwrap());
    assert!(wire.fit[1].dist(target) < 1e-5, "the clicked end is at the 2D point: {:?} vs {:?}", wire.fit[1], target);
}

/// The middle of a line is a pick of its own in Coincident: it takes `{midpoint: line}`, so the
/// line's middle lands on the other line instead of the two lines becoming collinear (#26244).
#[test]
fn clicking_a_lines_middle_puts_that_middle_on_the_other_line() {
    support::run_parallel(&[false, true], |&reverse| {
        let mut h = setup();
        let undo = h.app.session.undo.len();
        // l1's middle is (20, 10); l2's middle is (35, 27.5). The other pick is off the middle.
        let picks = if reverse { [[35.0, 20.0], [20.0, 10.0]] } else { [[20.0, 10.0], [35.0, 20.0]] };
        h.run(&json!([{"start":"sketch.constraint.coincident"}, {"click":{"sketch":picks[0]}}, {"click":{"sketch":picks[1]}}])).unwrap();
        assert!(!h.app.status.as_ref().is_some_and(|(_, _, error)| *error), "{:?}", h.app.status);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        let state = h.app.session.world_state().unwrap();
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        assert!(!sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Collinear { .. })), "not made collinear");
        let held = sk.constraints.iter().find_map(|c| match c.kind {
            ConstraintKind::Midpoint { p, l: 0 } => Some(p),
            _ => None,
        });
        let p = sk.point(held.expect("a point is held at l1's middle")).unwrap();
        let (a, b) = (sk.point(sk.resolve_point("l1.start").unwrap()).unwrap(), sk.point(sk.resolve_point("l1.end").unwrap()).unwrap());
        assert!(p.dist((a + b) * 0.5) < 1e-6);
        let (c, d) = (sk.point(sk.resolve_point("l2.start").unwrap()).unwrap(), sk.point(sk.resolve_point("l2.end").unwrap()).unwrap());
        let dir = (d - c).normalized().unwrap();
        assert!((p - c).cross(dir).abs() < 1e-6, "l1's middle is on l2");
    });
}
