use std::f64::consts::PI;

use serde_json::{Value, json};
use solidcraft_kernel::PointClass;
use solidcraft_kernel::api::Vec3;

use crate::Session;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
}

fn volume(s: &Session, name: &str) -> f64 {
    let st = s.model.state();
    solidcraft_kernel::measure(&st.body(name).unwrap().body).unwrap().volume
}

fn close(got: f64, want: f64, what: &str) {
    assert!((got - want).abs() < 1e-2, "{what}: {got} is not {want}");
}

/// The class of the point (x, y, z) in the body `name`.
fn class(s: &Session, name: &str, x: f64, y: f64, z: f64) -> PointClass {
    let st = s.model.state();
    st.body(name).unwrap().body.classify_point(Vec3::new(x, y, z)).unwrap()
}

/// A BaseBlock 60 x 20 x 20, a MidSpacer 8 thick above it and a TopPlate 6 thick above that, each
/// `gap` clear of the one below, and a sketch `lift` above the top plate with the points `a` and
/// `b` over the block's two ends.
fn stack(gap: f64, lift: f64) -> Session {
    let mut s = Session::default();
    let mid = 20.0 + gap;
    let top = mid + 8.0 + gap;
    for (name, z, height) in [("BaseBlock", 0.0, 20.0), ("MidSpacer", mid, 8.0), ("TopPlate", top, 6.0)] {
        run(&mut s, "solid.box", json!({"corner": [0, 0, z], "length": 60, "width": 20, "height": height, "body_name": name, "operation": "new"}));
    }
    run(&mut s, "sketch.create", json!({"plane": {"origin": [0, 0, top + 6.0 + lift], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "Pts"}));
    run(&mut s, "sketch.point", json!({"point": [15, 10], "id": "a"}));
    run(&mut s, "sketch.point", json!({"point": [45, 10], "id": "b"}));
    run(&mut s, "sketch.finish", json!({}));
    s
}

/// The three stages of a screw's holes: a counterbore through the top plate, a clearance hole
/// through the spacer and an M6 tapped hole, 12 deep, in the block.
fn screw_stages() -> Value {
    json!([
        {"body": "TopPlate", "diameter": 6, "type": "counterbore", "cb_diameter": 11, "cb_depth": 3},
        {"body": "MidSpacer", "diameter": 6},
        {"body": "BaseBlock", "thread": "M6", "depth": 12}
    ])
}

/// What the screw's holes leave of the three bodies, at two points.
fn assert_screw_volumes(s: &Session) {
    close(volume(s, "TopPlate"), 7200.0 - 2.0 * PI * (5.5 * 5.5 * 3.0 + 9.0 * 3.0), "TopPlate");
    close(volume(s, "MidSpacer"), 9600.0 - 2.0 * PI * 9.0 * 8.0, "MidSpacer");
    close(volume(s, "BaseBlock"), 24000.0 - 2.0 * PI * 6.25 * 12.0, "BaseBlock");
}

#[test]
fn a_touching_stack_gets_each_stages_own_hole() {
    let mut s = stack(0.0, 0.0);
    let reply = run(&mut s, "solid.hole_series", json!({"sketch": "Pts", "points": ["a", "b"], "stages": screw_stages(), "name": "Screws"}));
    assert_eq!(reply["name"], "Screws", "{reply}");
    assert_eq!(reply["warning"], Value::Null, "{reply}");
    assert_eq!(
        reply["stages"],
        json!([{"body": "TopPlate", "cut": true}, {"body": "MidSpacer", "cut": true}, {"body": "BaseBlock", "cut": true}]),
        "{reply}"
    );
    assert_screw_volumes(&s);
    // The tapped hole stops 12 below the block's top, whatever lies above it.
    assert_eq!(class(&s, "BaseBlock", 15.0, 10.0, 9.0), PointClass::Outside);
    assert_eq!(class(&s, "BaseBlock", 15.0, 10.0, 7.0), PointClass::Inside);
    // The feature keeps the stages as they were asked for, the thread's tap drill as its diameter.
    let f = s.doc.features.last().unwrap();
    let solidcraft_doc::FeatureKind::HoleSeries { source, stages } = &f.kind else { panic!("{:?}", f.kind) };
    assert!(matches!(source, solidcraft_doc::HoleSeriesSource::SketchPoints { points } if points.ids == ["a", "b"]));
    assert_eq!(stages.len(), 3);
    assert_eq!((stages[2].thread.as_deref(), stages[2].diameter.to_string().as_str()), (Some("M6"), "5 mm"));
}

#[test]
fn air_gaps_between_the_bodies_change_no_depth() {
    // The same stack with 7 mm of air between the bodies, and the sketch 5 mm above the top plate:
    // each stage measures from where the axis enters its own body.
    let mut s = stack(7.0, 5.0);
    let reply = run(&mut s, "solid.hole_series", json!({"sketch": "Pts", "stages": screw_stages()}));
    assert_eq!(reply["warning"], Value::Null, "{reply}");
    assert_screw_volumes(&s);
    // The block's top is at 20: the tapped hole ends at 8. The plate's top is at 48: its counterbore
    // (Ø11) is 3 deep, down to 45, and its bore (Ø6) goes on through.
    assert_eq!(class(&s, "BaseBlock", 45.0, 10.0, 9.0), PointClass::Outside);
    assert_eq!(class(&s, "BaseBlock", 45.0, 10.0, 7.0), PointClass::Inside);
    assert_eq!(class(&s, "TopPlate", 45.0 + 4.0, 10.0, 46.5), PointClass::Outside);
    assert_eq!(class(&s, "TopPlate", 45.0 + 4.0, 10.0, 43.5), PointClass::Inside);
}

#[test]
fn a_stage_cuts_only_its_own_body() {
    let mut s = stack(0.0, 0.0);
    run(&mut s, "solid.hole_series", json!({"sketch": "Pts", "stages": [{"body": "BaseBlock", "diameter": 5}]}));
    close(volume(&s, "BaseBlock"), 24000.0 - 2.0 * PI * 6.25 * 20.0, "BaseBlock");
    close(volume(&s, "MidSpacer"), 9600.0, "MidSpacer");
    close(volume(&s, "TopPlate"), 7200.0, "TopPlate");
}

#[test]
fn flip_drills_the_other_way_and_a_stage_the_axis_misses_is_told() {
    // Above the stack the series drills down; flipped it drills up, into nothing.
    let mut s = stack(0.0, 5.0);
    let reply = run(&mut s, "solid.hole_series", json!({"sketch": "Pts", "flip": true, "stages": screw_stages()}));
    let warning = reply["warning"].as_str().unwrap_or_default().to_string();
    for body in ["TopPlate", "MidSpacer", "BaseBlock"] {
        assert!(warning.contains(&format!("({body}): no axis meets the body")), "{warning}");
    }
    assert_eq!(reply["stages"][0]["cut"], false, "{reply}");
    close(volume(&s, "BaseBlock"), 24000.0, "BaseBlock");
    close(volume(&s, "TopPlate"), 7200.0, "TopPlate");
    // The feature, edited to run the other way, cuts them.
    let id = reply["feature"].as_u64().unwrap();
    run(&mut s, "timeline.edit", json!({"feature": id, "set": {"source": {"points": {"flip": false}}}}));
    assert_screw_volumes(&s);
}

/// A LinearRail 6 thick with a Ø6 hole through it, and a CarriagePlate and a BaseBlock below it.
fn rail_stack() -> Session {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 40], "length": 60, "width": 20, "height": 6, "body_name": "LinearRail", "operation": "new"}));
    run(&mut s, "solid.hole", json!({"position": [30, 10, 46], "diameter": 6, "name": "RailHole"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 20], "length": 60, "width": 20, "height": 8, "body_name": "CarriagePlate", "operation": "new"}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 60, "width": 20, "height": 20, "body_name": "BaseBlock", "operation": "new"}));
    s
}

fn rail_series() -> Value {
    json!({
        "faces": [{"point": [33, 10, 43], "body": "LinearRail"}],
        "stages": [{"body": "CarriagePlate", "diameter": 4.5}, {"body": "BaseBlock", "diameter": 4.5, "depth": 10}],
        "name": "Series"
    })
}

fn assert_rail_volumes(s: &Session) {
    close(volume(s, "LinearRail"), 7200.0 - 54.0 * PI, "LinearRail");
    close(volume(s, "CarriagePlate"), 9600.0 - 40.5 * PI, "CarriagePlate");
    close(volume(s, "BaseBlock"), 24000.0 - 50.625 * PI, "BaseBlock");
}

#[test]
fn the_series_follows_a_round_hole_into_the_bodies_below_it() {
    let mut s = rail_stack();
    let reply = run(&mut s, "solid.hole_series", rail_series());
    assert_eq!(reply["warning"], Value::Null, "{reply}");
    // The master body is not changed; the slave holes are coaxial with its hole.
    assert_rail_volumes(&s);
    assert_eq!(class(&s, "CarriagePlate", 30.0, 10.0, 24.0), PointClass::Outside);
    assert_eq!(class(&s, "CarriagePlate", 30.0 + 3.0, 10.0, 24.0), PointClass::Inside);
    assert_eq!(class(&s, "BaseBlock", 30.0, 10.0, 11.0), PointClass::Outside);
    assert_eq!(class(&s, "BaseBlock", 30.0, 10.0, 9.0), PointClass::Inside);
    // The pick is named after the wall it is on, and kept with the body.
    let f = s.doc.features.last().unwrap();
    assert_eq!(f.face_names.len(), 1);
    assert!(f.face_names.iter().all(|n| !n.is_empty()), "{:?}", f.face_names);
}

#[test]
fn two_picks_on_one_wall_are_one_axis() {
    let mut s = rail_stack();
    let mut p = rail_series();
    p["faces"] = json!([{"point": [33, 10, 43], "body": "LinearRail"}, {"point": [27, 10, 43], "body": "LinearRail"}, [30, 13, 43]]);
    let reply = run(&mut s, "solid.hole_series", p);
    assert_eq!(reply["warning"], Value::Null, "{reply}");
    assert_rail_volumes(&s);
}

#[test]
fn the_series_follows_the_hole_when_the_hole_moves() {
    let mut s = rail_stack();
    run(&mut s, "solid.hole_series", rail_series());
    run(&mut s, "timeline.edit", json!({"feature": "RailHole", "set": {"position": [20, 10, 46]}}));
    assert_rail_volumes(&s);
    assert_eq!(class(&s, "CarriagePlate", 20.0, 10.0, 24.0), PointClass::Outside);
    assert_eq!(class(&s, "CarriagePlate", 30.0, 10.0, 24.0), PointClass::Inside);
    assert_eq!(class(&s, "BaseBlock", 20.0, 10.0, 11.0), PointClass::Outside);
    assert_eq!(class(&s, "BaseBlock", 30.0, 10.0, 11.0), PointClass::Inside);
}

#[test]
fn flipped_the_series_runs_away_from_the_bodies_and_says_so() {
    let mut s = rail_stack();
    let mut p = rail_series();
    p["flip"] = json!(true);
    let reply = run(&mut s, "solid.hole_series", p);
    assert!(reply["warning"].as_str().is_some_and(|w| w.contains("no axis meets the body")), "{reply}");
    close(volume(&s, "CarriagePlate"), 9600.0, "CarriagePlate");
    close(volume(&s, "BaseBlock"), 24000.0, "BaseBlock");
}

#[test]
fn a_redefined_series_drills_its_new_stages() {
    let mut s = stack(0.0, 0.0);
    let reply = run(&mut s, "solid.hole_series", json!({"sketch": "Pts", "stages": screw_stages()}));
    let id = reply["feature"].as_u64().unwrap();
    let mut stages = screw_stages();
    stages[1]["diameter"] = json!(7);
    run(&mut s, "timeline.redefine", json!({"feature": id, "command": "solid.hole_series", "params": {"sketch": "Pts", "stages": stages}}));
    close(volume(&s, "MidSpacer"), 9600.0 - 2.0 * PI * 12.25 * 8.0, "MidSpacer");
    close(volume(&s, "BaseBlock"), 24000.0 - 2.0 * PI * 6.25 * 12.0, "BaseBlock");
}

#[test]
fn a_stage_can_name_a_clearance_hole_for_its_screw() {
    let mut s = stack(0.0, 0.0);
    run(&mut s, "solid.hole_series", json!({"sketch": "Pts", "points": ["a"], "stages": [{"body": "MidSpacer", "clearance": "M6", "fit": "close"}]}));
    // ISO 273's close fit for M6 is Ø6.4.
    close(volume(&s, "MidSpacer"), 9600.0 - PI * 3.2 * 3.2 * 8.0, "MidSpacer");
}

fn refused(s: &mut Session, p: Value) -> String {
    s.execute("solid.hole_series", &p).unwrap_err().to_string()
}

#[test]
fn a_series_that_cannot_be_built_is_refused_and_changes_nothing() {
    let mut s = stack(0.0, 0.0);
    let features = s.doc.features.len();
    let stage = |body: &str| json!({"body": body, "diameter": 6});
    let many: Vec<Value> = (0..65).map(|_| stage("TopPlate")).collect();
    for (p, words) in [
        (json!({"stages": [stage("TopPlate")]}), "needs `sketch`"),
        (json!({"sketch": "Pts", "faces": [[1, 2, 3]], "stages": [stage("TopPlate")]}), "not both"),
        (json!({"sketch": "Pts", "stages": []}), "1 to 64"),
        (json!({"sketch": "Pts", "stages": many}), "1 to 64"),
        (json!({"sketch": "Pts", "stages": [stage("TopPlate"), stage("TopPlate")]}), "a stage twice"),
        (json!({"sketch": "Pts", "stages": [stage("Ghost")]}), "no body named Ghost"),
        (json!({"sketch": "Pts", "points": ["nope"], "stages": [stage("TopPlate")]}), "no point `nope`"),
        (json!({"sketch": "Pts", "stages": [{"body": "TopPlate"}]}), "needs `diameter`"),
        (json!({"sketch": "Pts", "stages": [{"body": "TopPlate", "diameter": 6, "colour": 1}]}), "unknown key `colour`"),
        (json!({"sketch": "Pts", "stages": [{"body": "TopPlate", "diameter": 6, "thread_depth": 3}]}), "`thread_depth` requires `thread`"),
        (json!({"sketch": "Pts", "stages": [{"body": "TopPlate", "diameter": 6, "modeled": true}]}), "`modeled` needs `thread`"),
        (json!({"sketch": "Pts", "stages": [{"body": "TopPlate", "diameter": 6, "type": "round"}]}), "unknown hole type"),
        (json!({"sketch": "Pts", "stages": [{"body": "TopPlate", "diameter": 0}]}), "more than 0"),
        (json!({"sketch": "Pts", "stages": [{"body": "TopPlate", "diameter": 6, "type": "counterbore"}]}), "cb_diameter"),
        (json!({"sketch": "Pts", "stages": [{"diameter": 6}]}), "`body` must name"),
        (json!({"sketch": "Pts", "flip": "yes", "stages": [stage("TopPlate")]}), "`flip` must be true or false"),
    ] {
        let e = refused(&mut s, p.clone());
        assert!(e.contains(words), "{words}: {e}");
    }
    assert_eq!(s.doc.features.len(), features);
}

#[test]
fn a_body_with_the_followed_hole_cannot_be_a_stage_and_a_shaft_is_no_hole() {
    let mut s = rail_stack();
    let e = refused(&mut s, json!({"faces": [{"point": [33, 10, 43], "body": "LinearRail"}], "stages": [{"body": "LinearRail", "diameter": 4}]}));
    assert!(e.contains("holds a hole the series follows"), "{e}");
    let e = refused(&mut s, json!({"faces": [{"point": [33, 10, 43], "body": "Ghost"}], "stages": [{"body": "BaseBlock", "diameter": 4}]}));
    assert!(e.contains("no body named Ghost"), "{e}");
    // The side of a pin is the outside of a round face: no hole.
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [10, 10, 60], "axis": [0, 0, 1], "radius": 3, "height": 10, "body_name": "Pin", "operation": "new"}),
    );
    let e = refused(&mut s, json!({"faces": [{"point": [13, 10, 65], "body": "Pin"}], "stages": [{"body": "BaseBlock", "diameter": 4}]}));
    assert!(e.contains("shaft"), "{e}");
    // A pick on a flat face is no round hole either.
    let e = refused(&mut s, json!({"faces": [{"point": [10, 10, 46], "body": "LinearRail"}], "stages": [{"body": "BaseBlock", "diameter": 4}]}));
    assert!(e.contains("round hole"), "{e}");
}

#[test]
fn two_tilted_holes_within_1e_4_at_pick_stay_two_axes_over_stage_span() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 40], "length": 60, "width": 20, "height": 6, "body_name": "RailA", "operation": "new"}));
    run(&mut s, "solid.hole", json!({"position": [30, 10, 46], "direction": [0, 0, -1], "diameter": 6}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 40], "length": 60, "width": 20, "height": 6, "body_name": "RailB", "operation": "new"}));
    // Tilt by 5e-5 rad around (30, 10, 43) so midpoint coincides within SAME_AXIS but stage depth diverges (>0.15 mm at z = -3005).
    run(&mut s, "solid.hole", json!({"position": [30.0 - 3.0 * 5e-5, 10, 46], "direction": [5e-5, 0, -1], "diameter": 6, "targets": ["RailB"]}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, -3010], "length": 60, "width": 20, "height": 10, "body_name": "DeepBlock", "operation": "new"}));

    let reply = run(
        &mut s,
        "solid.hole_series",
        json!({
            "faces": [{"point": [33, 10, 43], "body": "RailA"}, {"point": [33, 10, 43], "body": "RailB"}],
            "stages": [{"body": "DeepBlock", "diameter": 4}],
        }),
    );
    assert_eq!(reply["warning"], Value::Null, "{reply}");
    let one_hole = 12000.0 - PI * 4.0 * 10.0;
    assert!(
        volume(&s, "DeepBlock") < one_hole - 1.0,
        "expected two tilted axes to remove extra volume (got {}, one_hole={one_hole})",
        volume(&s, "DeepBlock")
    );
}

#[test]
fn an_oblique_end_shaft_is_refused_as_a_shaft() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 20], "length": 20, "width": 20, "height": 10, "body_name": "StageBlock", "operation": "new"}));
    run(
        &mut s,
        "solid.cylinder",
        json!({"base": [1, 10, -7], "axis": [0.6, 0, 0.8], "radius": 3, "height": 30, "body_name": "ObliqueShaft", "operation": "new"}),
    );
    run(
        &mut s,
        "solid.box",
        json!({"corner": [0, 0, 0], "length": 20, "width": 20, "height": 10, "operation": "intersect", "targets": ["ObliqueShaft"]}),
    );
    let err = s
        .execute(
            "solid.hole_series",
            &json!({"faces": [{"point": [10, 13, 5], "body": "ObliqueShaft"}], "stages": [{"body": "StageBlock", "diameter": 4}]}),
        )
        .expect_err("expected oblique-end shaft outside face to be refused")
        .to_string();
    assert!(err.contains("outside of a shaft"), "{err}");
}

#[test]
fn a_tilted_hole_is_followed_along_its_tilted_axis() {
    let mut s = Session::default();
    run(&mut s, "solid.box", json!({"corner": [0, 0, 40], "length": 60, "width": 20, "height": 6, "body_name": "Rail", "operation": "new"}));
    run(&mut s, "solid.hole", json!({"position": [30, 10, 46], "direction": [0.6, 0, -0.8], "diameter": 6, "targets": ["Rail"]}));
    run(&mut s, "solid.box", json!({"corner": [0, 0, 0], "length": 80, "width": 20, "height": 10, "body_name": "Plate", "operation": "new"}));

    let reply = run(
        &mut s,
        "solid.hole_series",
        json!({"faces": [{"point": [32.25, 13.0, 43.0], "body": "Rail"}], "stages": [{"body": "Plate", "diameter": 4}]}),
    );
    assert_eq!(reply["warning"], Value::Null, "{reply}");
    close(volume(&s, "Plate"), 16000.0 - 50.0 * PI, "Plate");
    assert_eq!(class(&s, "Plate", 60.75, 10.0, 5.0), PointClass::Outside);
    assert_eq!(class(&s, "Plate", 32.25, 10.0, 5.0), PointClass::Inside);
}

#[test]
fn timeline_edit_hole_series_with_marker_before_stage_body_edits_diameter_and_refuses_new_body() {
    let mut s = stack(0.0, 0.0);
    let reply = run(
        &mut s,
        "solid.hole_series",
        json!({"sketch": "Pts", "stages": [{"body": "TopPlate", "diameter": 6}, {"body": "MidSpacer", "diameter": 6}], "name": "Series"}),
    );
    let id = reply["feature"].as_u64().unwrap();

    // Roll marker just after BaseBlock so MidSpacer, TopPlate, and Pts sit unbuilt ahead of Series.
    run(&mut s, "timeline.roll_to", json!({"position": 1}));
    let err = s.execute("timeline.edit", &json!({"feature": id, "set": {"stages": [{"body": "BaseBlock", "diameter": 8}]}})).unwrap_err().to_string();
    assert!(err.contains("is past the history marker"), "{err}");

    run(
        &mut s,
        "timeline.edit",
        json!({"feature": id, "set": {"stages": [{"body": "TopPlate", "diameter": 8}, {"body": "MidSpacer", "diameter": 6}]}}),
    );
    run(&mut s, "timeline.roll_to", json!({}));
    close(volume(&s, "TopPlate"), 7200.0 - 2.0 * PI * 16.0 * 6.0, "TopPlate");
    close(volume(&s, "MidSpacer"), 9600.0 - 2.0 * PI * 9.0 * 8.0, "MidSpacer");
}

#[test]
fn modeled_thread_stage_builds_thread_without_short_warning() {
    let mut s = stack(0.0, 0.0);
    let reply = run(
        &mut s,
        "solid.hole_series",
        json!({
            "sketch": "Pts",
            "stages": [{"body": "BaseBlock", "thread": "M6", "depth": 12, "modeled": true}],
        }),
    );
    assert_eq!(reply["warning"], Value::Null, "{reply}");
    assert!(!s.model.state().modelled_threads.is_empty(), "expected modelled threads on BaseBlock");
}

/// The stack's three bodies drilled with the same Ø5 bore, the block's an M6 tapped hole (its tap
/// drill is Ø5 too, as the first test asserts). The bores of the plate and the spacer lie above the
/// block, behind the way the series drills from the block's entry, so `parallel_tapped_wall` never
/// meets them: these two tests check where the thread goes, not the `only` filter (see
/// `a_tapped_stage_over_bores_of_its_size_threads_only_its_own_body` for that).
fn same_size_bores(modeled: bool) -> Session {
    let mut s = stack(0.0, 0.0);
    let tapped = json!({"body": "BaseBlock", "thread": "M6", "depth": 12, "modeled": modeled});
    let reply = run(
        &mut s,
        "solid.hole_series",
        json!({"sketch": "Pts", "stages": [{"body": "TopPlate", "diameter": 5}, {"body": "MidSpacer", "diameter": 5}, tapped]}),
    );
    assert_eq!(reply["warning"], Value::Null, "{reply}");
    close(volume(&s, "TopPlate"), 7200.0 - 2.0 * PI * 6.25 * 6.0, "TopPlate");
    close(volume(&s, "MidSpacer"), 9600.0 - 2.0 * PI * 6.25 * 8.0, "MidSpacer");
    s
}

#[test]
fn the_cosmetic_thread_is_on_the_tapped_body_below_bores_of_its_size() {
    let s = same_size_bores(false);
    close(volume(&s, "BaseBlock"), 24000.0 - 2.0 * PI * 6.25 * 12.0, "BaseBlock");
    let state = s.model.state();
    assert!(!state.threads.is_empty(), "the tapped hole has its thread");
    let bodies: Vec<&str> = state.threads.iter().map(|t| t.body.as_str()).collect();
    assert!(bodies.iter().all(|b| *b == "BaseBlock"), "{bodies:?}: only the tapped body has a thread, TopPlate's and MidSpacer's bores have none");
    assert!(state.threads.iter().all(|t| t.designation.contains("M6")), "{:?}", state.threads.iter().map(|t| &t.designation).collect::<Vec<_>>());
}

#[test]
fn the_modelled_thread_is_cut_into_the_tapped_body_below_bores_of_its_size() {
    let s = same_size_bores(true);
    let state = s.model.state();
    let bodies: Vec<&str> = state.modelled_threads.values().flatten().map(|t| t.body.as_str()).collect();
    assert!(!bodies.is_empty(), "the modelled thread is recorded");
    assert!(bodies.iter().all(|b| *b == "BaseBlock"), "{bodies:?}");
}

/// The series drills downwards from the top of the plate. The tapped stage is the plate's, last and
/// with no `depth` (it reaches on without end), and the spacer's and the block's bores of the same
/// Ø5 lie ahead of its entry, on its axis: without the `only` filter their walls are walls of the
/// plate's hole too, and its thread would go on them.
fn tapped_plate_over_bores(modeled: bool) -> Session {
    let mut s = stack(0.0, 0.0);
    let reply = run(
        &mut s,
        "solid.hole_series",
        json!({
            "sketch": "Pts",
            "stages": [
                {"body": "BaseBlock", "diameter": 5},
                {"body": "MidSpacer", "diameter": 5},
                {"body": "TopPlate", "thread": "M6", "modeled": modeled}
            ]
        }),
    );
    assert_eq!(reply["warning"], Value::Null, "{reply}");
    close(volume(&s, "MidSpacer"), 9600.0 - 2.0 * PI * 6.25 * 8.0, "MidSpacer");
    close(volume(&s, "BaseBlock"), 24000.0 - 2.0 * PI * 6.25 * 20.0, "BaseBlock");
    s
}

#[test]
fn a_tapped_stage_over_bores_of_its_size_threads_only_its_own_body() {
    let s = tapped_plate_over_bores(false);
    close(volume(&s, "TopPlate"), 7200.0 - 2.0 * PI * 6.25 * 6.0, "TopPlate");
    let state = s.model.state();
    assert!(!state.threads.is_empty(), "the tapped hole has its thread");
    let bodies: Vec<&str> = state.threads.iter().map(|t| t.body.as_str()).collect();
    assert!(bodies.iter().all(|b| *b == "TopPlate"), "{bodies:?}: the spacer's and the block's bores are no wall of the plate's hole");
}

#[test]
fn a_modelled_tapped_stage_over_bores_keeps_its_thread_on_its_own_body() {
    let s = tapped_plate_over_bores(true);
    let state = s.model.state();
    let bodies: Vec<&str> = state.modelled_threads.values().flatten().map(|t| t.body.as_str()).collect();
    assert!(!bodies.is_empty(), "the modelled thread is recorded");
    assert!(bodies.iter().all(|b| *b == "TopPlate"), "{bodies:?}");
}
