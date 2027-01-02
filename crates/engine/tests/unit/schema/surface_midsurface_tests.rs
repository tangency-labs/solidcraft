use cad_geom::det::DetMath;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_geom::Vec3Geom as _;

use super::{MidsurfaceAnalysis, MidsurfaceAnalyzeParams, MidsurfaceParams};
use crate::Session;
use crate::schema::features::FeatureResult;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<MidsurfaceParams>(),
        &[
            "body",
            "body_name",
            "body_names",
            "bridge_root_fillets",
            "carry_holes",
            "exclude",
            "faces_one_way",
            "include_review_pairs",
            "keep_original",
            "max_thickness",
            "min_aspect",
            "min_thickness",
            "name",
            "pairs",
            "participants",
            "stitch",
            "suppress_holes_below",
            "tolerance",
        ],
    );
    assert_keys(input_schema_for::<MidsurfaceAnalyzeParams>(), &["body", "max_thickness", "min_aspect", "min_thickness", "tolerance"]);
}

/// A plate 40 x 30 x 2 named `Plate`, at `level`.
fn plate(level: ParamCheck) -> Session {
    let mut s = crate::schema::tests::session_at(level);
    s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 2, "body_name": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
    s
}

/// Calls that fail today give the same message in strict: a missing or misnamed body, a body the
/// design lacks, and limits that don't evaluate or have the wrong unit.
#[test]
fn strict_keeps_todays_errors() {
    for cmd in ["surface.midsurface", "surface.midsurface_analyze"] {
        for p in [
            json!({}),
            json!({"body": 5}),
            json!({"body": null}),
            json!({"body": "Nope"}),
            json!({"body": "Plate", "max_thickness": "nonsense"}),
            json!({"body": "Plate", "max_thickness": "30 deg"}),
            json!({"body": "Plate", "min_thickness": "nonsense"}),
        ] {
            let error = |level: ParamCheck| plate(level).execute(cmd, &p).err().map(|e| e.to_string());
            let off = error(ParamCheck::Off);
            assert!(off.is_some(), "{cmd} {p} should fail today");
            assert_eq!(error(ParamCheck::Strict), off, "{cmd} {p}");
        }
    }
}

/// A limit given that is not a number or an expression is refused, not read as absent and
/// defaulted; an empty `pairs` list chooses nothing and is refused, not read as "the confident
/// ones" (which would build them, and with `keep_original: false` remove the solid). Even with
/// the parameter check off, and with nothing added to the design.
#[test]
fn unreadable_limits_and_an_empty_pair_list_are_refused_not_defaulted() {
    for p in [
        json!({"body": "Plate", "max_thickness": ""}),
        json!({"body": "Plate", "max_thickness": "5 mm", "min_thickness": " "}),
        json!({"body": "Plate", "max_thickness": "5 mm", "suppress_holes_below": ""}),
        json!({"body": "Plate", "max_thickness": "5 mm", "suppress_holes_below": true}),
        json!({"body": "Plate", "max_thickness": "5 mm", "pairs": [], "keep_original": false}),
        // A pair of three points, or of one, is refused before its points are read.
        json!({"body": "Plate", "max_thickness": "5 mm", "pairs": [[[0, 0, 0], [0, 0, 1], [0, 0, 2]]]}),
        json!({"body": "Plate", "max_thickness": "5 mm", "pairs": [[[0, 0, 0]]]}),
        // A true/false option given as anything but true or false is refused, not read as absent:
        // "false" would otherwise build one sewn body, or (`keep_original`) keep the solid.
        json!({"body": "Plate", "max_thickness": "5 mm", "stitch": "false"}),
        json!({"body": "Plate", "max_thickness": "5 mm", "carry_holes": 0}),
        json!({"body": "Plate", "max_thickness": "5 mm", "keep_original": "false"}),
        json!({"body": "Plate", "max_thickness": "5 mm", "include_review_pairs": "yes"}),
    ] {
        let mut s = plate(ParamCheck::Off);
        let before = s.doc.features.len();
        assert!(s.execute("surface.midsurface", &p).is_err(), "{p}");
        assert_eq!(s.doc.features.len(), before, "{p}");
        assert!(s.model.state().body("Plate").is_some(), "{p}");
    }
    // The pair list is read before the body is scanned: an empty one is refused as such even
    // where the body could not be analysed.
    let mut s = plate(ParamCheck::Off);
    let error = s.execute("surface.midsurface", &json!({"body": "Nope", "pairs": []})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("`pairs` is empty"), "{error}");
    // So are the true/false options.
    let mut s = plate(ParamCheck::Off);
    let error = s.execute("surface.midsurface", &json!({"body": "Nope", "stitch": "false"})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("`stitch` must be true or false"), "{error}");
    // Left out or null, the defaults stand: the plate's one pair is built, one surface body, and
    // the plate is kept.
    let mut s = plate(ParamCheck::Off);
    let reply = s
        .execute(
            "surface.midsurface",
            &json!({"body": "Plate", "max_thickness": "5 mm", "min_thickness": null, "pairs": null, "stitch": null, "keep_original": null}),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    let created: Vec<&str> =
        reply.get("created_bodies").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    assert_eq!(created.len(), 1, "{reply}");
    assert!(created.iter().all(|n| s.model.state().body(n).is_some_and(|b| b.body.is_surface())), "{reply}");
    assert!(s.model.state().body("Plate").is_some(), "{reply}");
}

/// An aspect limit past what a design file holds (1e9 either way) was stored in the feature, and
/// the design then did not open again: "damaged design: the number 10000000000 is out of range".
#[test]
fn an_aspect_limit_past_what_a_design_file_holds_is_refused() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
    let saved = s.doc.to_json();
    for min_aspect in [json!(1e10), json!(1e300), json!(-1e10)] {
        let p = json!({"body": "Plate", "max_thickness": "11 mm", "min_aspect": min_aspect});
        for id in ["surface.midsurface", "surface.midsurface_analyze"] {
            let e = s.execute(id, &p).unwrap_err().to_string();
            assert!(e.contains("`min_aspect`") && e.contains("below 1e9"), "{id} {min_aspect}: {e}");
        }
        assert_eq!(s.doc.to_json(), saved, "{min_aspect}: a refused call changed the design");
    }
}

/// A plate 40 x 30 x 10 spans sqrt(1200) / 10 = 3.46 times its thickness: below the default 5
/// it needs a decision, but with `min_aspect: 0` it is sure and built. The feature keeps the 0,
/// so its rebuild judges by the same limit, and the warning asks for no decision.
#[test]
fn the_aspect_limit_asked_for_is_stored_and_the_warning_asks_no_decision() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
    let reply =
        s.execute("surface.midsurface", &json!({"body": "Plate", "max_thickness": "11 mm", "min_aspect": 0})).unwrap_or_else(|e| panic!("{e}"));
    let warning = reply.get("warning").and_then(Value::as_str).unwrap_or("");
    assert!(!warning.contains("need a decision"), "{reply}");
    let stored = s.doc.features.iter().rev().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::SurfaceMidsurface { min_aspect, .. } => Some(*min_aspect),
        _ => None,
    });
    assert_eq!(stored, Some(Some(0.0)), "{reply}");

    // The rebuild's warning judges the pairs left out by the stored limit. Up to 41 mm the
    // block's three pairs of opposite faces are walls: 10 apart over 40 x 30 (aspect 3.46), 30
    // apart over 40 x 10 (sqrt(400) / 30 = 0.67) and 40 apart over 30 x 10 (sqrt(300) / 40 =
    // 0.43). With the 10 mm pair chosen, the other two are below an aspect of 5 and need a
    // decision; with 0 they are sure, and the warning asks for none.
    let analysis = s
        .execute("surface.midsurface_analyze", &json!({"body": "Plate", "max_thickness": "41 mm", "min_aspect": 0}))
        .unwrap_or_else(|e| panic!("{e}"));
    let pairs = analysis.get("pairs").and_then(Value::as_array).cloned().unwrap_or_default();
    assert_eq!(pairs.len(), 3, "{analysis}");
    let wall = pairs
        .iter()
        .find(|p| p.get("thickness").and_then(Value::as_f64).is_some_and(|t| (t - 10.0).abs() < 1e-9))
        .and_then(|p| p.get("points"))
        .cloned()
        .unwrap_or_else(|| panic!("{analysis}"));
    for (aspect, asks) in [(5.0, true), (0.0, false)] {
        let mut s = crate::session();
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
        let reply = s
            .execute("surface.midsurface", &json!({"body": "Plate", "max_thickness": "41 mm", "min_aspect": aspect, "pairs": [wall]}))
            .unwrap_or_else(|e| panic!("{e}"));
        let warning = reply.get("warning").and_then(Value::as_str).unwrap_or("");
        assert_eq!(warning.contains("2 pairs need a decision"), asks, "min_aspect {aspect}: {reply}");
    }
}

/// A plate placed 100 along x (a body offset) gives its midsurface where the plate is: the sheet
/// is read in the plate's own frame and takes its placement, so in the world it spans the plate's
/// 40 x 30 and lies halfway up its 2, not at the origin.
#[test]
fn a_placed_plates_midsurface_is_where_the_plate_is() {
    use solidcraft_geom::MeshGeom;
    // A body's own placement applies within a component (a part), as an inserted part's does.
    let mut s = crate::session();
    s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap_or_else(|e| panic!("{e}"));
    s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 2, "body_name": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
    s.doc_mut().body_offsets.insert("Plate".into(), solidcraft_doc::rigid(Vec3::new(100.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    s.refresh();
    let reply = s.execute("surface.midsurface", &json!({"body": "Plate", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    let name = reply.get("created_bodies").and_then(|c| c.get(0)).and_then(Value::as_str).unwrap_or_else(|| panic!("{reply}")).to_string();
    let world = s.world_state().unwrap();
    let bounds = |n: &str| world.bodies.iter().find(|b| b.definition_name() == n).map(|b| b.mesh().bounds()).unwrap_or_else(|| panic!("{n}"));
    let (plate, sheet) = (bounds("Plate"), bounds(&name));
    assert!((plate.max.x - plate.min.x - 40.0).abs() < 1e-6 && plate.min.x > 50.0, "{plate:?}");
    let mid_z = 0.5 * (plate.min.z + plate.max.z);
    for (got, want) in [
        (sheet.min.x, plate.min.x),
        (sheet.max.x, plate.max.x),
        (sheet.min.y, plate.min.y),
        (sheet.max.y, plate.max.y),
        (sheet.min.z, mid_z),
        (sheet.max.z, mid_z),
    ] {
        assert!((got - want).abs() < 1e-6, "{sheet:?} against {plate:?}");
    }
    // The plate moved on to 200 along x (only its offset changes): the midsurface is built again
    // and goes with it, 100 further, not left where the plate was.
    s.doc_mut().body_offsets.insert("Plate".into(), solidcraft_doc::rigid(Vec3::new(200.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    s.refresh();
    let world = s.world_state().unwrap();
    let bounds = |n: &str| world.bodies.iter().find(|b| b.definition_name() == n).map(|b| b.mesh().bounds()).unwrap_or_else(|| panic!("{n}"));
    let (moved, again) = (bounds("Plate"), bounds(&name));
    assert!((moved.min.x - plate.min.x - 100.0).abs() < 1e-6, "{moved:?} against {plate:?}");
    assert!((again.min.x - moved.min.x).abs() < 1e-6 && (again.max.x - moved.max.x).abs() < 1e-6, "{again:?} against {moved:?}");
    // From the root, whose frame is not the part's, the plate's midsurface is refused, as a
    // reduced mesh is: its sheets would be placed by the root, away from the plate.
    s.execute("component.activate", &json!({"component": "root"})).unwrap_or_else(|e| panic!("{e}"));
    let before = s.doc.features.len();
    let error = s.execute("surface.midsurface", &json!({"body": "Plate", "max_thickness": "5 mm"})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("activate the solid's component"), "{error}");
    assert_eq!(s.doc.features.len(), before);
}

/// With no `max_thickness`, the limit suggested lies past the `min_thickness` given. A plate 2
/// thick suggests 2 x 1.5 = 3 when probed from 0; with a minimum of 3.5 the probe takes no wall
/// under 3.5 and finds none, so the scan looks as far as a fifth of the plate's size (more than
/// 3.5) and is not refused for a limit below its minimum.
#[test]
fn a_suggested_limit_lies_past_the_minimum_given() {
    let mut s = plate(ParamCheck::Off);
    let reply = s.execute("surface.midsurface_analyze", &json!({"body": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
    let limit = reply.get("max_thickness").and_then(Value::as_f64);
    assert!(limit.is_some_and(|m| (m - 3.0).abs() < 1e-9), "{reply}");
    let reply = s.execute("surface.midsurface_analyze", &json!({"body": "Plate", "min_thickness": "3.5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    let limit = reply.get("max_thickness").and_then(Value::as_f64);
    assert!(limit.is_some_and(|m| m > 3.5), "{reply}");
}

/// A sheet whose stored name another body holds is numbered `BodyN` instead. Built from a plate
/// placed 100 along x, it first takes the plate's placement; given a placement of its own (0 along
/// x, 50 up), it is built again in the plate's frame and placed by that alone, so it spans the
/// plate's 0..40 in x again, not 100..140 from a cached sheet that still holds the plate's 100.
#[test]
fn a_numbered_sheets_own_placement_builds_it_again() {
    use solidcraft_geom::MeshGeom;
    let mut s = Session::default();
    s.execute("component.create", &json!({"name": "Part", "grounded": false})).unwrap_or_else(|e| panic!("{e}"));
    s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 2, "body_name": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
    s.doc_mut().body_offsets.insert("Plate".into(), solidcraft_doc::rigid(Vec3::new(100.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0));
    s.refresh();
    s.execute("surface.midsurface", &json!({"body": "Plate", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    // The stored name is now one the plate holds: the sheet falls back to a numbered name.
    let id = s.doc.features.last().map(|f| f.id).unwrap_or_else(|| panic!("no feature"));
    if let Some(f) = s.doc_mut().features.last_mut() {
        f.body_names = vec!["Plate".into()];
    }
    s.refresh();
    let name = s.model.state().bodies.iter().find(|b| b.feature == id).map(|b| b.name.clone()).unwrap_or_else(|| panic!("no sheet"));
    assert!(solidcraft_doc::is_counted_body_name(&name), "{name}");
    let bounds = |s: &Session, n: &str| {
        let world = s.world_state().unwrap();
        world.bodies.iter().find(|b| b.definition_name() == n).map(|b| b.mesh().bounds()).unwrap_or_else(|| panic!("{n}"))
    };
    let (plate, placed) = (bounds(&s, "Plate"), bounds(&s, &name));
    assert!((placed.min.x - plate.min.x).abs() < 1e-6 && (placed.max.x - plate.max.x).abs() < 1e-6, "{placed:?} against {plate:?}");
    s.doc_mut().body_offsets.insert(name.clone(), solidcraft_doc::rigid(Vec3::new(0.0, 0.0, 50.0), Vec3::ZERO, Vec3::Z, 0.0));
    s.refresh();
    let own = bounds(&s, &name);
    let mid_z = 0.5 * (plate.min.z + plate.max.z);
    for (got, want) in [(own.min.x, plate.min.x - 100.0), (own.max.x, plate.max.x - 100.0), (own.min.z, mid_z + 50.0)] {
        assert!((got - want).abs() < 1e-6, "{own:?} against {plate:?}");
    }
}

/// A session that ran `commands`, each a command and its parameters.
fn design(commands: &[(&str, Value)]) -> Session {
    let mut s = crate::session();
    for (cmd, p) in commands {
        s.execute(cmd, p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"));
    }
    s
}

/// `body`'s midsurface built with walls up to 5 mm (and `extra` parameters): its area, from the
/// kernel's measure of the body made, and the reply's warning.
fn midsurface_area(s: &mut Session, body: &str, extra: Value) -> (f64, String) {
    let mut p = json!({"body": body, "max_thickness": "5 mm", "body_name": "Mid"});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    let reply = s.execute("surface.midsurface", &p).unwrap_or_else(|e| panic!("{e}"));
    let warning = reply.get("warning").and_then(Value::as_str).unwrap_or_default().to_string();
    let state = s.model.state();
    let mid = state.body("Mid").unwrap_or_else(|| panic!("no midsurface: {reply}"));
    (solidcraft_kernel::measure(&mid.body).unwrap_or_else(|e| panic!("{e}")).area, warning)
}

/// The analysis reply's joints of one kind.
fn joints_of(reply: &Value, kind: &str) -> Vec<Value> {
    reply
        .get("joints")
        .and_then(Value::as_array)
        .map(|j| j.iter().filter(|x| x.get("kind").and_then(Value::as_str) == Some(kind)).cloned().collect())
        .unwrap_or_default()
}

/// A 100 x 40 wall, 3 thick, stands on a 100 x 60 x 4 plate (its front at y = 31.5), with `change`
/// made to it by a box: the area of the default mid-surface and the reply's warning.
fn wall_on_a_plate(change: Value) -> (f64, String) {
    wall_on_a_plate_with("solid.box", change)
}

/// [`wall_on_a_plate`] with `change` made by `command`.
fn wall_on_a_plate_with(command: &str, change: Value) -> (f64, String) {
    let mut s = design(&[
        ("solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 60, "height": 4, "body_name": "Part"})),
        ("solid.box", json!({"corner": [0, 28.5, 4], "length": 100, "width": 3, "height": 40, "operation": "join", "targets": ["Part"]})),
        (command, change),
    ]);
    let reply = s.execute("surface.midsurface", &json!({"body": "Part", "body_name": "Mid"})).unwrap_or_else(|e| panic!("{e}"));
    let warning = reply.get("warning").and_then(Value::as_str).unwrap_or_default().to_string();
    let state = s.model.state();
    let mid = state.body("Mid").unwrap_or_else(|| panic!("no midsurface: {reply}"));
    (solidcraft_kernel::measure(&mid.body).unwrap_or_else(|e| panic!("{e}")).area, warning)
}

/// A 10 x 10 pad or shallow recess covers 100 of the wall's 4000 mm², a fortieth: the wall is
/// built from its own two faces and the patch is left for a decision. The plate's sheet at z = 2
/// is 100 x 60 = 6000 mm², and the wall's at y = 30 runs from z = 2 to 44: 100 x 42 = 4200.
#[test]
fn a_small_pad_or_recess_leaves_the_wall_built() {
    let pad = |d: f64| json!({"corner": [45, 31.5, 20], "length": 10, "width": d, "height": 10, "operation": "join", "targets": ["Part"]});
    let recess = json!({"corner": [45, 30.5, 20], "length": 10, "width": 1, "height": 10, "operation": "cut", "targets": ["Part"]});
    for change in [pad(0.5), pad(1.0), pad(2.0), recess] {
        let (area, warning) = wall_on_a_plate(change.clone());
        assert!((area - 10_200.0).abs() < 1e-6, "{change}: {area}, {warning}");
    }
    // A round one of radius 5 covers 25 pi, 78.5 mm², a fiftieth.
    for (y, height, operation) in [(31.0, 1.5, "join"), (31.0, 1.0, "join"), (30.5, 1.0, "cut")] {
        let round = json!({"base": [50, y, 25], "axis": "Y", "radius": 5, "height": height, "operation": operation, "targets": ["Part"]});
        let (area, warning) = wall_on_a_plate_with("solid.cylinder", round.clone());
        assert!((area - 10_200.0).abs() < 1e-6, "{round}: {area}, {warning}");
    }
    // The pad whose pair is within the thickness limit is said to be left.
    let (_, warning) = wall_on_a_plate(pad(1.0));
    assert!(warning.contains("need a decision"), "{warning}");
}

/// A pad 80 x 25 covers half of the wall: the wall is as much 4 thick as 3, and which to build
/// stays a decision. Only the plate's two halves beside the wall are built, 100 x 28.5 each.
#[test]
fn a_wall_half_covered_by_a_pad_is_left_for_a_decision() {
    let (area, warning) =
        wall_on_a_plate(json!({"corner": [10, 31.5, 12], "length": 80, "width": 1, "height": 25, "operation": "join", "targets": ["Part"]}));
    assert!((area - 5_700.0).abs() < 1e-6, "{area}");
    assert!(warning.contains("2 pairs need a decision"), "{warning}");
}

/// A bore of radius 0.33 runs along a whole wall 125.78 x 34.47, 2.43 thick, on a 125.78 x 67.71 x
/// 3.86 plate: the wall is left for a decision, also where the bore breaks into a small recess. Only
/// the plate's sheet beside the wall is built: 125.78 (67.71 - 2.43) = 8210.9184.
#[test]
fn a_bore_along_a_wall_is_seen_where_it_breaks_into_a_recess() {
    let recess = (
        "solid.box",
        json!({"corner": [85.65, 31.64, 27.66], "length": 6.69, "width": 2.41, "height": 6.48, "operation": "cut", "targets": ["Part"]}),
    );
    let bore = (
        "solid.cylinder",
        json!({"base": [-1, 33.855, 33.25], "axis": "X", "radius": 0.33, "height": 127.78, "operation": "cut", "targets": ["Part"]}),
    );
    for changes in [vec![bore.clone()], vec![recess, bore]] {
        let mut commands = vec![
            ("solid.box", json!({"corner": [0, 0, 0], "length": 125.78, "width": 67.71, "height": 3.86, "body_name": "Part"})),
            (
                "solid.box",
                json!({"corner": [0, 32.64, 3.86], "length": 125.78, "width": 2.43, "height": 34.47, "operation": "join", "targets": ["Part"]}),
            ),
        ];
        commands.extend(changes);
        let mut s = design(&commands);
        let reply = s.execute("surface.midsurface", &json!({"body": "Part", "body_name": "Mid"})).unwrap_or_else(|e| panic!("{e}"));
        let warning = reply.get("warning").and_then(Value::as_str).unwrap_or_default();
        assert!(warning.contains("a decision"), "{warning}");
        let state = s.model.state();
        let mid = state.body("Mid").unwrap_or_else(|| panic!("no midsurface: {reply}"));
        let area = solidcraft_kernel::measure(&mid.body).unwrap_or_else(|e| panic!("{e}")).area;
        assert!((area - 8_210.918_4).abs() < 1e-6, "{area}, {warning}");
    }
}

/// A tube of radii 8 and 10 standing on a plate 60 x 60 x 4, its bore on through the plate: the
/// tube's sheet (radius 9) runs down to the plate's halfway plane z = 2, and the plate's sheet
/// reaches in to radius 9. 3600 - 81 pi + 2 pi 9 (40 - 2) = 3600 + 603 pi.
#[test]
fn a_tube_on_a_plate_is_joined_on_a_circle() {
    let mut s = design(&[
        ("solid.box", json!({"length": 60, "width": 60, "height": 4, "center": [0, 0, 2], "body_name": "Part"})),
        ("solid.cylinder", json!({"radius": 10, "height": 38, "base": [0, 0, 2], "operation": "join", "targets": ["Part"]})),
        ("solid.cylinder", json!({"radius": 8, "height": 42, "base": [0, 0, -1], "operation": "cut", "targets": ["Part"]})),
    ]);
    let analysis = s.execute("surface.midsurface_analyze", &json!({"body": "Part", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    let circles = joints_of(&analysis, "circle");
    assert_eq!(circles.len(), 1, "{analysis}");
    let radius = circles[0].get("radius").and_then(Value::as_f64);
    assert!(radius.is_some_and(|r| (r - 9.0).abs() < 1e-9), "{analysis}");
    let centre_z = circles[0].get("centre").and_then(|c| c.get(2)).and_then(Value::as_f64);
    assert!(centre_z.is_some_and(|z| (z - 2.0).abs() < 1e-9), "{analysis}");
    let (area, warning) = midsurface_area(&mut s, "Part", json!({}));
    let expected = 3600.0 + 603.0 * std::f64::consts::PI;
    assert!((area - expected).abs() < expected * 1e-4, "{area} against {expected}");
    assert!(!warning.contains("a joint") && !warning.contains("filled over"), "{warning}");
}

/// A ring of radii 10 to 30, z 18..22, round a tube of radii 8 and 10, z 0..40: a T. The ring's
/// sheet at z = 20 reaches in to radius 9, pi (900 - 81); the tube's two halves run to z = 20,
/// 2 pi 9 40 together. 1539 pi.
#[test]
fn a_ring_round_a_tube_is_a_t_joined_on_a_circle() {
    let mut s = design(&[
        ("solid.cylinder", json!({"radius": 10, "height": 40, "base": [0, 0, 0], "body_name": "Part"})),
        ("solid.cylinder", json!({"radius": 30, "height": 4, "base": [0, 0, 18], "operation": "join", "targets": ["Part"]})),
        ("solid.cylinder", json!({"radius": 8, "height": 42, "base": [0, 0, -1], "operation": "cut", "targets": ["Part"]})),
    ]);
    let analysis = s.execute("surface.midsurface_analyze", &json!({"body": "Part", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(joints_of(&analysis, "circle").len(), 2, "{analysis}");
    let (area, warning) = midsurface_area(&mut s, "Part", json!({}));
    let expected = 1539.0 * std::f64::consts::PI;
    assert!((area - expected).abs() < expected * 1e-4, "{area} against {expected}");
    assert!(!warning.contains("a joint"), "{warning}");
}

/// A plate 40 x 30 x 2 with a round hole of radius 5 through it: the sheet carries the hole,
/// 1200 - 25 pi. With a bore of radius 3 through (20, 15, 1) tilted 30 degrees, the hole is the
/// ellipse the bore cuts the halfway plane in: 1200 - 9 pi / cos 30.
#[test]
fn a_plates_round_and_slanted_holes_are_carried_exactly() {
    let plate = || ("solid.box", json!({"length": 40, "width": 30, "height": 2, "corner": [0, 0, 0], "body_name": "Plate"}));
    let mut s =
        design(&[plate(), ("solid.cylinder", json!({"radius": 5, "height": 4, "base": [20, 15, -1], "operation": "cut", "targets": ["Plate"]}))]);
    let (area, _) = midsurface_area(&mut s, "Plate", json!({}));
    let expected = 1200.0 - 25.0 * std::f64::consts::PI;
    assert!((area - expected).abs() < 0.05, "{area} against {expected}");
    let (sin, cos) = (30f64.to_radians().det_sin(), 30f64.to_radians().det_cos());
    let mut s = design(&[
        plate(),
        (
            "solid.cylinder",
            json!({"radius": 3, "height": 20, "base": [20.0 - 10.0 * sin, 15, 1.0 - 10.0 * cos], "axis": [sin, 0, cos], "operation": "cut", "targets": ["Plate"]}),
        ),
    ]);
    let analysis = s.execute("surface.midsurface_analyze", &json!({"body": "Plate", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    let expected = 1200.0 - 9.0 * std::f64::consts::PI / cos;
    let pair_area = analysis.get("pairs").and_then(|p| p.get(0)).and_then(|p| p.get("area")).and_then(Value::as_f64);
    assert!(pair_area.is_some_and(|a| (a - expected).abs() < 1e-6), "{analysis}");
    let (area, warning) = midsurface_area(&mut s, "Plate", json!({}));
    assert!((area - expected).abs() < expected * 1e-5, "{area} against {expected}");
    assert!(!warning.contains("filled over"), "{warning}");
}

/// A rib 2 thick standing along a tube's length: its halfway plane runs along the tube's axis,
/// a joint not made yet. The analysis says so, and so does the build's warning.
#[test]
fn a_rib_along_a_tube_is_reported_not_joined() {
    let mut s = design(&[
        ("solid.cylinder", json!({"radius": 10, "height": 40, "base": [0, 0, 0], "body_name": "Part"})),
        ("solid.box", json!({"length": 2, "width": 21, "height": 40, "corner": [-1, 9, 0], "operation": "join", "targets": ["Part"]})),
        ("solid.cylinder", json!({"radius": 8, "height": 42, "base": [0, 0, -1], "operation": "cut", "targets": ["Part"]})),
    ]);
    let analysis = s.execute("surface.midsurface_analyze", &json!({"body": "Part", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    let open = joints_of(&analysis, "not_joined");
    assert!(!open.is_empty() && open.iter().all(|j| j.get("why").and_then(Value::as_str).is_some()), "{analysis}");
    assert!(joints_of(&analysis, "circle").is_empty(), "{analysis}");
    let (_, warning) = midsurface_area(&mut s, "Part", json!({"include_review_pairs": true}));
    assert!(warning.contains("a joint with the round wall"), "{warning}");
}

/// A floor 100 x 100 x 4 with two ribs 3 thick and 20 tall through it, one along x and one along
/// y, crossing at the origin. The analysis lists the joints the build makes between them: a T of
/// each rib on the floor's halfway plane z = 2, the floor's four pairs and the rib's two on it,
/// the rib's whole length; and the X where the ribs cross, on x = y = 0 from z = 2 to z = 24 (the
/// ribs' four pairs). Built: the floor 100 x 100 and each rib 100 x 22, 14400 in all, with no
/// joint left unmade. The reply fits its schema.
#[test]
fn crossing_ribs_on_a_floor_list_two_tees_and_a_cross() {
    let mut s = design(&[
        ("solid.box", json!({"length": 100, "width": 100, "height": 4, "center": [0, 0, 2], "body_name": "Part"})),
        ("solid.box", json!({"length": 100, "width": 3, "height": 24, "corner": [-50, -1.5, 0], "operation": "join", "targets": ["Part"]})),
        ("solid.box", json!({"length": 3, "width": 100, "height": 24, "corner": [-1.5, -50, 0], "operation": "join", "targets": ["Part"]})),
    ]);
    let analysis = s.execute("surface.midsurface_analyze", &json!({"body": "Part", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<MidsurfaceAnalysis>().as_value().clone();
    assert!(conforms(&schema, &schema, &analysis), "{analysis}");
    let ends = |j: &Value| -> Vec<Vec<f64>> {
        let mut e: Vec<Vec<f64>> = serde_json::from_value(j.get("ends").cloned().unwrap_or(Value::Null)).unwrap_or_else(|e| panic!("{e}: {j}"));
        e.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        e
    };
    let pairs = |j: &Value| j.get("pairs").and_then(Value::as_array).map_or(0, Vec::len);
    let near = |got: Vec<Vec<f64>>, want: [[f64; 3]; 2]| {
        got.len() == 2 && got.iter().zip(want).all(|(g, w)| g.len() == 3 && g.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-9))
    };
    let tees = joints_of(&analysis, "t");
    assert_eq!(tees.len(), 2, "{analysis}");
    assert!(tees.iter().any(|j| pairs(j) == 6 && near(ends(j), [[-50.0, 0.0, 2.0], [50.0, 0.0, 2.0]])), "{analysis}");
    assert!(tees.iter().any(|j| pairs(j) == 6 && near(ends(j), [[0.0, -50.0, 2.0], [0.0, 50.0, 2.0]])), "{analysis}");
    let crosses = joints_of(&analysis, "x");
    assert!(crosses.len() == 1 && pairs(&crosses[0]) == 4 && near(ends(&crosses[0]), [[0.0, 0.0, 2.0], [0.0, 0.0, 24.0]]), "{analysis}");
    assert!(joints_of(&analysis, "not_joined").is_empty() && joints_of(&analysis, "l").is_empty(), "{analysis}");
    let (area, warning) = midsurface_area(&mut s, "Part", json!({}));
    assert!((area - 14400.0).abs() < 1e-6, "{area}");
    assert!(!warning.contains("a joint"), "{warning}");
}

/// #38412: a plate 100 x 100 x 4 with two walls 4 thick crossing on it, from z = 2 inside it to
/// z = 24. The plate's sheet lies at z = 2 in four quarters, each two of them ending on one seam
/// with the wall's sheet between them, and every quarter faces the same way: offset by 1 all four
/// lie at z = 3, 4 x 50 x 50 = 10000 in area (some were at z = 1). The midsurface itself is the
/// plate and each wall's 100 x 22: 10000 + 2 x 2200 = 14400.
#[test]
fn a_plate_under_crossing_walls_faces_one_way_in_all_four_quarters() {
    let mut s = design(&[
        ("solid.box", json!({"corner": [-50, -50, 0], "length": 100, "width": 100, "height": 4, "body_name": "Part"})),
        ("sketch.create", json!({"name": "SRX", "plane": {"origin": [-50, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}})),
        ("sketch.rectangle.two_point", json!({"p0": [-2, 2], "p1": [2, 24]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "SRX", "distance": 100, "operation": "new", "body_name": "RX"})),
        ("sketch.create", json!({"name": "SRY", "plane": {"origin": [0, -50, 0], "x_dir": [0, 0, 1], "y_dir": [1, 0, 0]}})),
        ("sketch.rectangle.two_point", json!({"p0": [2, -2], "p1": [24, 2]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "SRY", "distance": 100, "operation": "new", "body_name": "RY"})),
        ("solid.combine", json!({"target": "Part", "tools": ["RX", "RY"], "operation": "join"})),
    ]);
    let (area, _) = midsurface_area(&mut s, "Part", json!({}));
    assert!((area - 14400.0).abs() < 1e-6, "{area}");
    let quarters = json!([[-25, -25, 2], [25, -25, 2], [-25, 25, 2], [25, 25, 2]]);
    let p = json!({"body": "Mid", "faces": quarters, "distance": 1, "body_name": "Up"});
    s.execute("surface.offset", &p).unwrap_or_else(|e| panic!("{e}"));
    let state = s.model.state();
    let up = state.body("Up").unwrap_or_else(|| panic!("no offset"));
    let up = solidcraft_kernel::measure(&up.body).unwrap_or_else(|e| panic!("{e}"));
    assert!((up.area - 10000.0).abs() < 1e-6, "{}", up.area);
    assert!((up.bbox.min.z - 3.0).abs() < 1e-9 && (up.bbox.max.z - 3.0).abs() < 1e-9, "{:?}", up.bbox);
}

/// A plate 100 x 60 x 4 with `ribs` on top, each (x, y, length along x, length along y), 20 tall.
fn ribbed_plate(ribs: &[[f64; 4]]) -> Session {
    let mut commands = vec![("solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 60, "height": 4, "body_name": "Part"}))];
    for [x, y, l, w] in ribs {
        commands.push(("solid.box", json!({"corner": [x, y, 4], "length": l, "width": w, "height": 20, "operation": "join", "targets": ["Part"]})));
    }
    design(&commands)
}

/// #37954: a rib 3 thick that starts at the plate's edge and stops short was refused ("Face has
/// Coincident Edges"): both edges of its foot are moved onto its halfway plane, a slit in the
/// plate's outline. The plate's sheet is whole under it, 100 x 60 at z = 2, and the rib's is its
/// length by 22 (z = 2 to 24), each checked face by face. The rib that starts at no edge, and the
/// one from edge to edge, are as they were. So are the plate and rib as bodies of their own.
#[test]
fn a_rib_that_starts_at_the_plates_edge_and_stops_short_builds() {
    let rib = |y0: f64, y1: f64| [48.5, y0, 3.0, y1 - y0];
    // A rib along x from the end of one along y: its sheet starts at x = 50, and the first one's
    // ends at its halfway plane, y = 38.5.
    let bent = [rib(0.0, 40.0), [51.5, 37.0, 27.0, 3.0]];
    let cases: [(&str, &[[f64; 4]], f64, bool); 7] = [
        ("from y = 0", &[rib(0.0, 40.0)], 40.0 * 22.0, true),
        ("from y = 60", &[rib(20.0, 60.0)], 40.0 * 22.0, true),
        ("one from each side", &[rib(0.0, 20.0), rib(40.0, 60.0)], 40.0 * 22.0, true),
        ("two from one side", &[[28.5, 0.0, 3.0, 40.0], [58.5, 0.0, 3.0, 30.0]], 70.0 * 22.0, true),
        ("bent", &bent, (38.5 + 28.5) * 22.0, true),
        ("from no edge", &[rib(10.0, 50.0)], 40.0 * 22.0, false),
        ("edge to edge", &[rib(0.0, 60.0)], 60.0 * 22.0, false),
    ];
    for (what, ribs, standing, slit) in cases {
        for stitch in [true, false] {
            let mut s = ribbed_plate(ribs);
            let p = json!({"body": "Part", "max_thickness": 7, "body_name": "Mid", "stitch": stitch});
            let reply = s.execute("surface.midsurface", &p).unwrap_or_else(|e| panic!("{what}, stitch {stitch}: {e}"));
            let state = s.model.state();
            let (mut flat, mut upright) = (0.0, 0.0);
            for b in state.bodies.iter().filter(|b| b.name.starts_with("Mid")) {
                assert_eq!(solidcraft_kernel::failing_check(&b.body), Ok(solidcraft_kernel::Checked::Passed), "{what}, stitch {stitch}, {}", b.name);
                let area = solidcraft_kernel::measure(&b.body).unwrap_or_else(|e| panic!("{e}")).area;
                let boxes = b.body.face_boxes().unwrap_or_else(|| panic!("{what}: {} has no boxes", b.name));
                let level: f64 = boxes
                    .iter()
                    .enumerate()
                    .filter(|(_, x)| x.max.z - x.min.z < 1e-3)
                    .filter_map(|(f, _)| b.body.face_area(f).unwrap_or_else(|e| panic!("{e}")))
                    .sum();
                flat += level;
                upright += area - level;
            }
            assert!((flat - 6000.0).abs() < 1e-6, "{what}, stitch {stitch}: the plate's sheet is {flat}");
            assert!((upright - standing).abs() < 1e-6, "{what}, stitch {stitch}: the ribs' sheets are {upright}, not {standing}");
            let warning = reply.get("warning").and_then(Value::as_str).unwrap_or_default();
            assert_eq!(warning.contains("stops inside it: the two lie together there, but are not sewn"), slit, "{what}: {warning}");
        }
    }
}

/// The plate's side is one edge again where the rib starts on it: extending it by 5 beside the rib
/// moves all of it, 100 x 5 more, as on the plate whose rib touches no edge.
#[test]
fn a_plates_side_extends_whole_past_the_rib_that_starts_on_it() {
    for ribs in [[48.5, 0.0, 3.0, 40.0], [48.5, 10.0, 3.0, 40.0]] {
        for x in [25.0, 90.0] {
            let mut s = ribbed_plate(&[ribs]);
            let p = json!({"body": "Part", "max_thickness": 7, "body_name": "Mid", "stitch": false});
            s.execute("surface.midsurface", &p).unwrap_or_else(|e| panic!("{e}"));
            let areas = |s: &Session| -> Vec<(String, f64)> {
                let state = s.model.state();
                let area = |b: &solidcraft_kernel::Body| solidcraft_kernel::measure(b).unwrap_or_else(|e| panic!("{e}")).area;
                state.bodies.iter().filter(|b| b.name.starts_with("Mid")).map(|b| (b.name.clone(), area(&b.body))).collect()
            };
            let plate = areas(&s).into_iter().find(|(_, a)| (a - 6000.0).abs() < 1e-6).map(|(name, _)| name);
            let plate = plate.unwrap_or_else(|| panic!("no sheet of 6000: {:?}", areas(&s)));
            s.execute("surface.extend", &json!({"body": plate, "edges": [[x, 0, 2]], "distance": 5})).unwrap_or_else(|e| panic!("{e}"));
            let after = areas(&s);
            assert!(after.iter().any(|(name, a)| *name == plate && (a - 6500.0).abs() < 1e-6), "{ribs:?}, picked at {x}: {after:?}");
        }
    }
}

/// A floor 100 x 100 x 4 with its four outer corners rounded (radius 5) and a rib 3 thick and 20
/// tall from x = -20 to 20 standing on its middle: one T on the floor's halfway plane, along the
/// rib, as on a floor with square corners. The reply fits its schema.
#[test]
fn a_rib_on_a_floor_with_rounded_corners_is_listed_a_tee() {
    let mut s = design(&[
        ("solid.box", json!({"length": 100, "width": 100, "height": 4, "center": [0, 0, 2], "body_name": "Part"})),
        ("solid.fillet", json!({"edges": [[50, 50, 2], [-50, 50, 2], [-50, -50, 2], [50, -50, 2]], "radius": 5})),
        ("solid.box", json!({"length": 40, "width": 3, "height": 24, "corner": [-20, -1.5, 0], "operation": "join", "targets": ["Part"]})),
    ]);
    let analysis = s.execute("surface.midsurface_analyze", &json!({"body": "Part", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<MidsurfaceAnalysis>().as_value().clone();
    assert!(conforms(&schema, &schema, &analysis), "{analysis}");
    let tees = joints_of(&analysis, "t");
    assert_eq!(tees.len(), 1, "{analysis}");
    assert_eq!(tees[0].get("pairs").and_then(Value::as_array).map(Vec::len), Some(2), "{analysis}");
    let ends = tees[0].get("ends").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut at: Vec<f64> = ends.iter().filter_map(|e| e.get(0).and_then(Value::as_f64)).collect();
    at.sort_by(f64::total_cmp);
    assert!(at.len() == 2 && (at[0] + 20.0).abs() < 1e-6 && (at[1] - 20.0).abs() < 1e-6, "{analysis}");
    assert!(joints_of(&analysis, "unread").is_empty() && joints_of(&analysis, "not_joined").is_empty(), "{analysis}");
}

/// #38546: a plate 100 x 60 x 4 with a rib 3 thick and 30 tall across it, square: 6000 + 100 x 32 =
/// 9200. Rounding two corners by r takes 2 (r^2 - pi r^2 / 4) off, and changes no joint: the rib's
/// far corners, by 5 and by 0.5, or the plate's, by 8. Nothing is left to warn of.
#[test]
fn a_wall_or_plate_with_rounded_corners_is_joined_to_the_others() {
    let rib = [[0, 30, 34], [100, 30, 34]];
    let plate = [[0, 0, 2], [100, 0, 2]];
    for (edges, r) in [(rib, 5.0), (rib, 0.5), (plate, 8.0)] {
        let mut s = design(&[
            ("solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 60, "height": 4, "body_name": "Part"})),
            ("solid.box", json!({"corner": [0, 28.5, 4], "length": 100, "width": 3, "height": 30, "operation": "join", "targets": ["Part"]})),
            ("solid.fillet", json!({"edges": edges, "radius": r, "body": "Part"})),
        ]);
        let want = 9200.0 - 2.0 * r * r * (1.0 - std::f64::consts::FRAC_PI_4);
        let (area, warning) = midsurface_area(&mut s, "Part", json!({}));
        assert!((area - want).abs() < want * 1e-6, "{edges:?} by {r}: {area} against {want}; {warning}");
        assert_eq!(warning, "", "{edges:?} by {r}");
    }
}

/// #38546 with a rib that starts at the rounded plate's edge and stops short: both sides of its foot
/// go to its halfway plane, a slit beside the rounds. The plate's sheet is whole under it, 6000 less
/// the two rounds, and the rib's is 40 x 22.
#[test]
fn a_short_rib_on_a_plate_with_rounded_corners_builds() {
    let mut s = design(&[
        ("solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 60, "height": 4, "body_name": "Part"})),
        ("solid.box", json!({"corner": [48.5, 0, 4], "length": 3, "width": 40, "height": 20, "operation": "join", "targets": ["Part"]})),
        ("solid.fillet", json!({"edges": [[0, 0, 2], [100, 0, 2]], "radius": 8, "body": "Part"})),
    ]);
    let want = 6000.0 - 128.0 * (1.0 - std::f64::consts::FRAC_PI_4) + 880.0;
    let (area, warning) = midsurface_area(&mut s, "Part", json!({}));
    assert!((area - want).abs() < want * 1e-6, "{area} against {want}; {warning}");
    assert!(warning.contains("stops inside it: the two lie together there, but are not sewn"), "{warning}");
}

#[test]
fn replies_match_the_output_schemas() {
    let check = |schema: schemars::Schema, reply: &Value| {
        let schema = schema.as_value().clone();
        assert!(conforms(&schema, &schema, reply), "{reply}");
        assert!(reply.get("param_warnings").is_none(), "{reply}");
    };
    let mut s = plate(ParamCheck::Warn);
    let (before, undo) = (s.doc.clone(), s.undo.len());
    let analysis = s.execute("surface.midsurface_analyze", &json!({"body": "Plate", "max_thickness": 5})).unwrap_or_else(|e| panic!("{e}"));
    // Read-only: the analysis adds no feature and no undo step.
    assert_eq!(s.doc, before, "{analysis}");
    assert_eq!(s.undo.len(), undo, "{analysis}");
    // So a caller with read authority alone may run it; building stays an edit.
    let effect = |id: &str| crate::cmd::find_command(id).map(|c| c.effect);
    assert_eq!(effect("surface.midsurface_analyze"), Some(craft_plugin::Effect::Read));
    assert_eq!(effect("surface.midsurface"), Some(craft_plugin::Effect::Edit));
    check(output_schema_for::<MidsurfaceAnalysis>(), &analysis);
    let built = s
        .execute(
            "surface.midsurface",
            &json!({"body": "Plate", "max_thickness": "5 mm", "carry_holes": true, "stitch": false, "keep_original": true}),
        )
        .unwrap_or_else(|e| panic!("{e}"));
    check(output_schema_for::<FeatureResult>(), &built);
    let points = analysis.get("pairs").and_then(|p| p.get(0)).and_then(|p| p.get("points")).cloned().unwrap_or(Value::Null);
    let again = s
        .execute("surface.midsurface", &json!({"body": "Plate", "pairs": [points], "exclude": [], "min_aspect": 3}))
        .unwrap_or_else(|e| panic!("{e}"));
    check(output_schema_for::<FeatureResult>(), &again);
}

/// A wall 3 thick, 30 wide and 40 tall, its face x = 3 drafted 2 degrees about the floor: the
/// analysis pairs it as a drafted wall, says its draft and its thinnest and thickest in closed
/// form, and the midsurface builds its sheet.
#[test]
fn a_drafted_wall_is_analysed_and_built_through_the_commands() {
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length": 3, "width": 30, "height": 40, "body_name": "Wall"})).unwrap_or_else(|e| panic!("{e}"));
    s.execute("solid.draft", &json!({"body": "Wall", "faces": [[3, 15, 20]], "angle": "2 deg", "neutral": "XY"})).unwrap_or_else(|e| panic!("{e}"));
    let reply = s.execute("surface.midsurface_analyze", &json!({"body": "Wall", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<MidsurfaceAnalysis>().as_value().clone();
    assert!(conforms(&schema, &schema, &reply), "{reply}");
    let pairs = reply.get("pairs").and_then(Value::as_array).unwrap_or_else(|| panic!("{reply}"));
    let drafted: Vec<&Value> = pairs.iter().filter(|p| p.get("draft").and_then(Value::as_f64).is_some_and(|d| d > 0.0)).collect();
    assert_eq!(drafted.len(), 1, "{reply}");
    let p = drafted[0];
    let num = |k: &str| p.get(k).and_then(Value::as_f64).unwrap_or_else(|| panic!("{k}: {p}"));
    assert!((num("draft") - 2.0).abs() < 1e-6, "{p}");
    // Along the bisector's normal, tilted 1 degree: the sheet's bottom end comes from the corner
    // (0, 0) of the face x = 0, which stands 3 cos 2 degrees in front of the drafted face; its top
    // end from the drafted face's top corner, 3 - 40 tan 2 degrees from x = 0.
    let (d, half) = (2.0_f64.to_radians(), 1.0_f64.to_radians());
    assert!((num("thickest") - 3.0 * d.det_cos() / half.det_cos()).abs() < 1e-6, "{p}");
    assert!((num("thinnest") - (3.0 - 40.0 * d.det_tan()) / half.det_cos()).abs() < 1e-6, "{p}");
    assert!(num("thinnest") < num("thickness") && num("thickness") < num("thickest"), "{p}");
    assert_eq!(p.get("confidence").and_then(Value::as_str), Some("high"), "{p}");
    let built = s.execute("surface.midsurface", &json!({"body": "Wall", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    assert!(built.get("created_bodies").and_then(Value::as_array).is_some_and(|b| b.len() == 1), "{built}");
}

/// The acceptance stiffened panel (`examples/acceptance/midsurface_stiffened_panel.json`): a pocketed web with a
/// thickness joggle, drafted cap walls under a cap flange, drafted stiffeners and an angled one,
/// lightening holes, a reinforced hole, and two lofted features. The analysis pairs every wall,
/// drafted ones with their draft and thickness range, reports the lofted faces, and leaves only
/// the decisions that are real for review; the confident pairs build.
#[test]
fn the_acceptance_stiffened_panel_pairs_its_drafted_walls_and_reports_its_lofts() {
    let mut s = crate::session();
    let script: Value =
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/examples/acceptance/midsurface_stiffened_panel.json")))
            .unwrap_or_else(|e| panic!("{e}"));
    s.run_script(&script).unwrap_or_else(|e| panic!("{e}"));
    let a = s.execute("surface.midsurface_analyze", &json!({"body": "Panel", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<MidsurfaceAnalysis>().as_value().clone();
    assert!(conforms(&schema, &schema, &a), "{a}");
    let pairs = a.get("pairs").and_then(Value::as_array).unwrap_or_else(|| panic!("{a}"));
    let num = |p: &Value, k: &str| p.get(k).and_then(Value::as_f64).unwrap_or_else(|| panic!("{k}: {p}"));
    let high = |p: &&Value| p.get("confidence").and_then(Value::as_str) == Some("high");
    let with_draft = |deg: f64| -> Vec<&Value> { pairs.iter().filter(|p| (num(p, "draft") - deg).abs() < 1e-6).collect() };
    // The cap walls: five, one per side of the outline, their inner faces drafted 2 degrees, 3 thick
    // at the floor and 3 - 28 tan 2 = 2.02 at the top (along the bisector's normal, within its
    // half-draft factor).
    let caps = with_draft(2.0);
    assert_eq!(caps.len(), 5, "{a}");
    assert!(caps.iter().all(|p| high(p) && (num(p, "thinnest") - 2.022).abs() < 0.01 && num(p, "thickest") < 3.0), "{caps:?}");
    // The stiffeners: both sides drafted 1.5 degrees, 3 degrees between them; the crossings split
    // them into eight walls, the angled one among them.
    let ribs = with_draft(3.0);
    assert_eq!(ribs.len(), 8, "{a}");
    assert!(ribs.iter().all(|p| high(p) && num(p, "thinnest") > 1.8 && num(p, "thickest") < 3.0), "{ribs:?}");
    // The joggle's ramp, 2 to 3 thick over 10: drafted atan(1 / 10), one pair for each bay it crosses.
    let ramp = with_draft(0.1_f64.det_atan().to_degrees());
    assert_eq!(ramp.len(), 3, "{a}");
    assert!(ramp.iter().all(|p| high(p) && (num(p, "thinnest") - 2.0).abs() < 0.01 && (num(p, "thickest") - 3.0).abs() < 0.01), "{ramp:?}");
    // Flat walls: the web at 2 and 3 thick, the flange at 2.5, the reinforced hole's pad at 4.
    let flat: Vec<f64> = pairs.iter().filter(|p| num(p, "draft") == 0.0).map(|p| num(p, "thickness")).collect();
    for t in [2.0, 2.5, 3.0, 4.0] {
        assert!(flat.iter().any(|x| (x - t).abs() < 1e-6), "no flat wall {t} thick: {flat:?}");
    }
    // Only real decisions wait: the pad against the web bay it stands in (two thicknesses over the
    // pad's footprint), and the web bay under the lofted fairing (a freeform face over it cannot
    // be ruled out exactly).
    let confidence = |p: &&Value| p.get("confidence").and_then(Value::as_str).map(str::to_string);
    assert!(pairs.iter().all(|p| matches!(confidence(&p).as_deref(), Some("high" | "review"))), "{pairs:?}");
    let review: Vec<&Value> = pairs.iter().filter(|p| confidence(p).as_deref() == Some("review")).collect();
    assert_eq!(review.len(), 3, "{review:?}");
    let notes = |p: &Value| {
        p.get("notes")
            .and_then(Value::as_array)
            .map(|n| n.iter().filter_map(Value::as_str).map(str::to_string).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    // Three distinct decisions: two pairs that compete (and are not unchecked), and a third,
    // unchecked, that competes with nothing.
    let has = |p: &Value, start: &str| notes(p).iter().any(|n| n.starts_with(start));
    let competing = review.iter().filter(|p| has(p, "competes") && !has(p, "unchecked")).count();
    let unchecked = review.iter().filter(|p| has(p, "unchecked") && !has(p, "competes")).count();
    assert!(competing == 2 && unchecked == 1, "{review:?}");
    // The lofted faces are reported, nothing is left out unaccounted, and no candidate failed.
    let leftovers = a.get("leftovers").and_then(Value::as_array).unwrap_or_else(|| panic!("{a}"));
    let reason = |r: &str| leftovers.iter().filter(|l| l.get("reason").and_then(Value::as_str) == Some(r)).count();
    // The lofted faces: the fairing's one wall over its arcs, and the lug's four walls. The lug
    // lofts the 30 x 20 rectangle to the circle of radius 8, so each long side pairs with an arc
    // of 180 - 2 atan(10 / 15) = 112.6 degrees: two rational spans meeting at a double knot, where
    // the arc's weight turns and the line's does not. The loft used to skin that arc as it was
    // and SMLib parted the wall at the knot (six lug walls, seven such faces, 69 faces). The loft
    // is now as smooth as its sections (#17014): the arc is reparametrized to be smooth there, so
    // each side is one wall: five such faces, and the body has 67.
    assert_eq!(reason("not_plane_or_cylinder"), 5, "{a}");
    assert_eq!(reason("unchecked"), 0, "{a}");
    let c = a.get("completeness").unwrap_or_else(|| panic!("{a}"));
    let count = |k: &str| c.get(k).and_then(Value::as_u64).unwrap_or_else(|| panic!("{k}: {c}"));
    let uncovered = c.get("uncovered").and_then(Value::as_array).map_or(0, Vec::len) as u64;
    assert_eq!((count("faces"), count("paired") + count("rims") + uncovered), (67, 67), "{c}");
    assert_eq!((count("paired"), count("rims")), (40, 14), "{c}");
    // The confident pairs build: the sheets of the stiffened panel.
    let built = s.execute("surface.midsurface", &json!({"body": "Panel", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    assert!(built.get("created_bodies").and_then(Value::as_array).is_some_and(|b| !b.is_empty()), "{built}");
}

/// The drafted iso-grid joint (`examples/acceptance/midsurface_isogrid_drafted.json`): a floor 4
/// thick and two crossing ribs whose sides are drafted 3 degrees each, 4.048 thick at the floor,
/// 3.0 at mid-height (z = 14) and 1.952 at the top, their mid-planes x = 0 and y = 0. The rib
/// pairs are drafted walls at 6 degrees, and their thickness field gives the taper everywhere:
/// what a shell model needs, where the mean alone would be wrong. The sheets build on the right
/// planes, the floor whole and the ribs from the floor's mid-plane to the top (the T joints).
/// Not yet: the X at the crossing. Each rib half's sheet stops on the other rib's tapered face,
/// an edge 3 degrees off the joint line, which the joints do not move onto it (they move an edge
/// that runs along the joint line): the build says so.
#[test]
fn the_drafted_isogrid_pairs_its_tapered_ribs_with_their_thickness_field() {
    let mut s = crate::session();
    let script: Value =
        serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/package-inputs/examples/acceptance/midsurface_isogrid_drafted.json")))
            .unwrap_or_else(|e| panic!("{e}"));
    s.run_script(&script).unwrap_or_else(|e| panic!("{e}"));
    let a = s.execute("surface.midsurface_analyze", &json!({"body": "Part"})).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<MidsurfaceAnalysis>().as_value().clone();
    assert!(conforms(&schema, &schema, &a), "{a}");
    let pairs = a.get("pairs").and_then(Value::as_array).unwrap_or_else(|| panic!("{a}"));
    let num = |p: &Value, k: &str| p.get(k).and_then(Value::as_f64).unwrap_or_else(|| panic!("{k}: {p}"));
    let vec3 = |p: &Value, k: &str| -> [f64; 3] {
        let v: Vec<f64> = p.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
        [v.first().copied().unwrap_or(f64::NAN), v.get(1).copied().unwrap_or(f64::NAN), v.get(2).copied().unwrap_or(f64::NAN)]
    };
    assert!(pairs.iter().all(|p| p.get("confidence").and_then(Value::as_str) == Some("high")), "{a}");
    // The floor: four pairs 4 thick, flat (no gradient).
    let floor: Vec<&Value> = pairs.iter().filter(|p| num(p, "draft") == 0.0).collect();
    assert!(floor.len() == 4 && floor.iter().all(|p| (num(p, "thickness") - 4.0).abs() < 1e-9 && vec3(p, "thickness_gradient") == [0.0; 3]), "{a}");
    // The ribs: four drafted pairs (each rib split by the other), 6 degrees between their faces,
    // 1.952 to 4.048 thick: 3 + 2 tan 3 x 10 at the floor, 3 - 2 tan 3 x 10 at the top.
    let k = 3.0_f64.to_radians().det_tan();
    let ribs: Vec<&Value> = pairs.iter().filter(|p| num(p, "draft") > 0.0).collect();
    assert_eq!(ribs.len(), 4, "{a}");
    // Each pair's half-rib, from its face picks (points inside its two faces): +x, -x, +y or -y
    // of the crossing, one of each, and its origin on that half (checked below).
    let half_of = |q: [f64; 3]| -> (i32, i32) {
        if q[0].abs() > q[1].abs() { (if q[0] > 0.0 { 1 } else { -1 }, 0) } else { (0, if q[1] > 0.0 { 1 } else { -1 }) }
    };
    let picks = |p: &Value| -> (i32, i32) {
        let pts: Vec<[f64; 3]> = p
            .get("points")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|q| {
                        let v: Vec<f64> = q.as_array().map(|c| c.iter().filter_map(Value::as_f64).collect()).unwrap_or_default();
                        [v.first().copied().unwrap_or(0.0), v.get(1).copied().unwrap_or(0.0), 0.0]
                    })
                    .collect()
            })
            .unwrap_or_default();
        pts.first().map_or((0, 0), |q| half_of(*q))
    };
    let mut halves: Vec<(i32, i32)> = ribs.iter().map(|p| picks(p)).collect();
    halves.sort_unstable();
    assert_eq!(halves, vec![(-1, 0), (0, -1), (0, 1), (1, 0)], "{a}");
    for p in &ribs {
        assert_eq!(half_of(vec3(p, "thickness_origin")), picks(p), "{p}");
    }
    for p in &ribs {
        assert!((num(p, "draft") - 6.0).abs() < 1e-9, "{p}");
        assert!((num(p, "thinnest") - (3.0 - 20.0 * k)).abs() < 1e-6 && (num(p, "thickest") - (3.0 + 20.0 * k)).abs() < 1e-6, "{p}");
        // The field: the thickness falls 2 tan 3 per mm up, and gives 4.048 at the floor
        // (z = 4), 3.0 at z = 14 and 1.952 at the top (z = 24); its origin lies on the rib's
        // mid-plane, x = 0 or y = 0.
        let (o, g, t) = (vec3(p, "thickness_origin"), vec3(p, "thickness_gradient"), num(p, "thickness"));
        assert!(g[0].abs() < 1e-12 && g[1].abs() < 1e-12 && (g[2] + 2.0 * k).abs() < 1e-9, "{p}");
        // On its own half-rib: on one rib's mid-plane (x = 0 or y = 0), and along it within that
        // half (2 to 50 out from the crossing, the centroid of the half's sheet near the middle).
        let (on, along) = if o[0].abs() < 1e-9 { (o[0], o[1]) } else { (o[1], o[0]) };
        assert!(on.abs() < 1e-9 && along.abs() > 20.0 && along.abs() < 30.0, "{p}");
        let at = |z: f64| t + g[2] * (z - o[2]);
        assert!((at(4.0) - (3.0 + 20.0 * k)).abs() < 1e-6 && (at(14.0) - 3.0).abs() < 1e-6 && (at(24.0) - (3.0 - 20.0 * k)).abs() < 1e-6, "{p}");
    }
    // The build: the floor whole at z = 2 (4 x 2500), the rib sheets from z = 2 to the top. The
    // crossing's four slivers, between each half's slanted inner edge (the other rib's half-width,
    // 1.5 + 12 tan 3 = 2.129 at z = 2 to 1.5 - 10 tan 3 = 0.976 at the top) and the other rib's
    // mid-plane, are what the X would add: 4 x 22 x (1.5 + tan 3) = 136.6 of the 14400 the
    // joined sheets would be.
    let built = s.execute("surface.midsurface", &json!({"body": "Part", "body_name": "Mid"})).unwrap_or_else(|e| panic!("{e}"));
    let warning = built.get("warning").and_then(Value::as_str).unwrap_or_default();
    assert!(warning.contains("a joint with the sheet of faces") && warning.contains("was not made"), "{built}");
    let m = s.execute("inspect.measure", &json!({"bodies": ["Mid"]})).unwrap_or_else(|e| panic!("{e}"));
    let area = m.pointer("/bodies/0/area_mm2").and_then(Value::as_f64).unwrap_or_else(|| panic!("{m}"));
    let slivers = 4.0 * 22.0 * (1.5 + k);
    assert!((area - (14400.0 - slivers)).abs() < 1e-3, "{area} against {}", 14400.0 - slivers);
}

/// The analysis's pairs of `body` with walls up to 5 mm (and `extra` parameters), and the reply.
fn analysed(s: &mut Session, body: &str, extra: Value) -> (Vec<Value>, Value) {
    let mut p = json!({"body": body, "max_thickness": "5 mm"});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    let a = s.execute("surface.midsurface_analyze", &p).unwrap_or_else(|e| panic!("{e}"));
    let schema = output_schema_for::<MidsurfaceAnalysis>().as_value().clone();
    assert!(conforms(&schema, &schema, &a), "{a}");
    (a.get("pairs").and_then(Value::as_array).cloned().unwrap_or_default(), a)
}

/// A number of a reply.
fn num(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(Value::as_f64).unwrap_or_else(|| panic!("{k}: {v}"))
}

/// The leftovers of an analysis with `reason`.
fn leftovers_with(a: &Value, reason: &str) -> usize {
    a.get("leftovers").and_then(Value::as_array).map_or(0, |l| l.iter().filter(|x| x.get("reason").and_then(Value::as_str) == Some(reason)).count())
}

/// The one freeform pair of `pairs`, checked exact, confident, `t` thick within `within`, and
/// its sheet within the tolerance.
fn one_exact_wall(pairs: &[Value], t: f64, within: f64) -> Value {
    assert_eq!(pairs.len(), 1, "{pairs:?}");
    let p = pairs[0].clone();
    assert_eq!(p.get("wall").and_then(Value::as_str), Some("freeform"), "{p}");
    assert_eq!(p.get("exact").and_then(Value::as_bool), Some(true), "{p}");
    assert_eq!(p.get("confidence").and_then(Value::as_str), Some("high"), "{p}");
    assert!((num(&p, "thickness") - t).abs() <= within, "{p}");
    assert!(num(&p, "deviation") <= num(&p, "tolerance"), "{p}");
    assert!(p.get("thickness_field").and_then(Value::as_array).is_some_and(|f| !f.is_empty()), "{p}");
    p
}

/// #24341: a hollow sphere (radius 20, wall 2) is a wall between concentric spheres, one the
/// other's offset exactly: its mid-surface is the sphere of radius 19, area 4 pi 19^2. A hollow
/// torus (major 30, minor 8, wall 2) gives the torus of minor radius 7, area 4 pi^2 30 7.
#[test]
fn a_hollow_sphere_and_torus_give_their_exact_mid_surfaces() {
    use std::f64::consts::PI;
    // The pair's `area` is the mean of its faces' areas, the sheet's plus (t/2)^2 times the total
    // Gaussian curvature (Steiner): 4 pi more for the sphere, the same for the torus (whose total
    // curvature is 0).
    for (make, want, curvature) in [
        (("solid.sphere", json!({"radius": 20, "body_name": "P"})), 4.0 * PI * 19.0 * 19.0, 4.0 * PI),
        (("solid.torus", json!({"major": 30, "minor": 8, "body_name": "P"})), 4.0 * PI * PI * 30.0 * 7.0, 0.0),
    ] {
        let mut s = design(&[make, ("solid.shell", json!({"body": "P", "faces": [], "thickness": 2}))]);
        let (pairs, _) = analysed(&mut s, "P", json!({}));
        let p = one_exact_wall(&pairs, 2.0, 1e-9);
        let estimate = want + curvature;
        assert!((num(&p, "area") - estimate).abs() <= 1e-6 * estimate, "{p} against {estimate}");
        let (area, _) = midsurface_area(&mut s, "P", json!({}));
        assert!((area - want).abs() <= 1e-6 * want, "{area} against {want}");
    }
}

/// Points along each open edge of the body `name` (its ends and seven between on each edge), one
/// list an edge, and its vertices.
fn sheet_ends(s: &Session, name: &str) -> (Vec<Vec<Vec3>>, Vec<Vec3>) {
    use solidcraft_kernel::query::Query;
    let state = s.model.state();
    let body = &state.body(name).unwrap_or_else(|| panic!("no {name}")).body;
    let q = Query::of(body);
    let ends = (0..body.try_record().unwrap().edges.len())
        .filter(|e| q.edge_faces(*e).len() == 1)
        .map(|e| {
            let [t0, t1] = q.edge_interval(e).unwrap();
            (0..=8).map(|k| q.edge_at(e, t0 + (t1 - t0) * f64::from(k) / 8.0).unwrap().0).collect()
        })
        .collect();
    let vertices = body.try_record().unwrap().vertices.iter().map(|v| Vec3::new(v.point[0], v.point[1], v.point[2])).collect();
    (ends, vertices)
}

/// Each end of a sheet about the z axis lies on one of `circles` (a level and a radius) within
/// 1e-6, every circle holds one, and every vertex lies within `z` (1e-6 over).
fn ends_on_circles(s: &Session, circles: &[(f64, f64)], z: [f64; 2]) {
    let (ends, vertices) = sheet_ends(s, "Mid");
    let mut held = vec![false; circles.len()];
    for end in &ends {
        let on = |(level, r): (f64, f64)| end.iter().all(|p| (p.z - level).abs() <= 1e-6 && ((p.x * p.x + p.y * p.y).sqrt() - r).abs() <= 1e-6);
        let k = circles.iter().position(|c| on(*c)).unwrap_or_else(|| panic!("an end off the circles {circles:?}: {end:?}"));
        held[k] = true;
    }
    assert!(held.iter().all(|h| *h), "{circles:?}: {held:?}");
    for v in &vertices {
        assert!(v.z >= z[0] - 1e-6 && v.z <= z[1] + 1e-6, "{v:?} outside {z:?}");
    }
}

/// #24341: a shelled frustum (radii 20 and 10, height 30, ends open, wall t of 2 and of 4) is a
/// wall between coaxial cones of one half-angle a (tan a = 1/3), its end rings square to the axis
/// crossing it at a slant. Its sheet is the cone halfway between, ending where that cone meets the
/// end rings: every vertex within 0 <= z <= 30, the ends on the circles of radius 20 - (t/2)/cos a
/// at z = 0 and 10 - (t/2)/cos a at z = 30, and its area pi (r_bottom + r_top) L, L = sqrt(1000)
/// the slant length, the sum 30 - t/cos a. The face's offset alone would stand (t/2) sin a off
/// both end planes, one end outside the part: the sheet is the whole mid cone cut at the rings,
/// and the warning says so.
#[test]
fn a_shelled_frustum_gives_the_cone_halfway_between() {
    use std::f64::consts::PI;
    for t in [2.0_f64, 4.0] {
        let mut s = design(&[
            ("solid.cone", json!({"radius": 20, "top_radius": 10, "height": 30, "body_name": "P"})),
            ("solid.shell", json!({"body": "P", "faces": [[0, 0, 0], [0, 0, 30]], "thickness": t})),
        ]);
        let (pairs, a) = analysed(&mut s, "P", json!({}));
        let cos = 3.0 / 10.0_f64.sqrt();
        one_exact_wall(&pairs, t, 1e-9);
        assert_eq!(leftovers_with(&a, "rim"), 2, "{t}: {a}");
        let (area, warning) = midsurface_area(&mut s, "P", json!({}));
        let true_mid = PI * (30.0 - t / cos) * 1000.0_f64.sqrt();
        assert!((area - true_mid).abs() <= 1e-6 * true_mid, "{t}: {area} against {true_mid}");
        assert!(warning.contains("its whole surface cut where it meets faces"), "{t}: {warning}");
        ends_on_circles(&s, &[(0.0, 20.0 - 0.5 * t / cos), (30.0, 10.0 - 0.5 * t / cos)], [0.0, 30.0]);
    }
}

/// A sphere's and a torus's rims cut off their centres cross the wall at a slant, as a frustum's
/// end rings do, and their sheets are made the same way: the whole mid-surface cut at the rims.
/// A sphere of radius 20 cut at z = 5 and shelled 2 there (the inner sphere radius 18): the true
/// mid-surface is the sphere of radius 19, and the rim is the plane z = 5, so the sheet's end is
/// the circle where they meet, of radius sqrt(19^2 - 5^2) = sqrt(336) at z = 5 (the outer face's
/// offset alone would end at z = 5 * 19/20 = 4.75, outside the part). Its area is the zone of the
/// sphere of radius 19 from z = 5 to the top, 2 pi 19 (19 - 5). A torus (major 30, minor 8) cut
/// at z = 3 and shelled 2 there: the true mid-surface is the torus of minor radius 7, met by the
/// plane z = 3 where 7 sin(phi) = 3 on the tube, at the circles of radius 30 -+ sqrt(7^2 - 3^2)
/// = 30 -+ sqrt(40). Its area over phi from asin(3/7) to pi - asin(3/7), with
/// dA = 7 (30 + 7 cos(phi)) dphi dtheta, is 2 pi 7 30 (pi - 2 asin(3/7)) (the cos terms cancel).
#[test]
fn a_sphere_and_torus_cut_off_centre_end_their_sheets_on_their_rims_mid_lines() {
    use std::f64::consts::PI;
    let sphere = [
        ("solid.sphere", json!({"radius": 20, "body_name": "P"})),
        ("solid.box", json!({"length": 60, "width": 60, "height": 30, "center": [0, 0, -10], "operation": "cut", "targets": ["P"]})),
        ("solid.shell", json!({"body": "P", "faces": [[0, 0, 5]], "thickness": 2})),
    ];
    let mut s = design(&sphere);
    let (pairs, _) = analysed(&mut s, "P", json!({}));
    one_exact_wall(&pairs, 2.0, 1e-9);
    let (area, warning) = midsurface_area(&mut s, "P", json!({}));
    let want = 2.0 * PI * 19.0 * 14.0;
    assert!((area - want).abs() <= 1e-6 * want, "{area} against {want}");
    assert!(warning.contains("its whole surface cut where it meets faces"), "{warning}");
    ends_on_circles(&s, &[(5.0, 336.0_f64.sqrt())], [5.0, 19.0]);

    let torus = [
        ("solid.torus", json!({"major": 30, "minor": 8, "body_name": "P"})),
        ("solid.box", json!({"length": 100, "width": 100, "height": 30, "center": [0, 0, -12], "operation": "cut", "targets": ["P"]})),
        ("solid.shell", json!({"body": "P", "faces": [[30, 0, 3]], "thickness": 2})),
    ];
    let mut s = design(&torus);
    let (pairs, _) = analysed(&mut s, "P", json!({}));
    one_exact_wall(&pairs, 2.0, 1e-9);
    let (area, warning) = midsurface_area(&mut s, "P", json!({}));
    let want = 2.0 * PI * 7.0 * 30.0 * (PI - 2.0 * (3.0_f64 / 7.0).det_asin());
    assert!((area - want).abs() <= 1e-6 * want, "{area} against {want}");
    assert!(warning.contains("its whole surface cut where it meets faces"), "{warning}");
    let r = 40.0_f64.sqrt();
    ends_on_circles(&s, &[(3.0, 30.0 - r), (3.0, 30.0 + r)], [3.0, 7.0]);
}

/// The loft of two cubic splines, thickened 2 (#24360's case): the wall between the loft and its
/// thickened offset is an offset wall by definition (the thickened face keeps its offset
/// definition, whose base is the loft), its four side strips its rims, and the sheet is built. A
/// ruled surface's Gauss curvature is at most 0, so by Steiner's formula the sheet halfway
/// (A(1) = (A(0) + A(2)) / 2 - integral of K) is no smaller than the mean of the two faces' areas
/// (the pair's `area`) and, the loft twisting little, within a percent of it.
#[test]
fn a_thickened_spline_loft_gives_its_mid_sheet() {
    let mut s = design(&spline_loft([[0, 6], [10, -9], [20, 12], [30, 3]]));
    let (pairs, a) = analysed(&mut s, "Body1", json!({}));
    let p = one_exact_wall(&pairs, 2.0, 1e-6);
    assert_eq!(leftovers_with(&a, "rim"), 4, "{a}");
    let (area, warning) = midsurface_area(&mut s, "Body1", json!({}));
    let mean = num(&p, "area");
    assert!(area >= mean * (1.0 - 1e-6) && area <= mean * 1.01, "{area} against {mean}");
    assert!(warning.contains("freeform wall"), "{warning}");
}

/// The loft of one spline to the same spline 20 higher is an extruded spline wall: developable,
/// its Gauss curvature 0, so the sheet halfway has exactly the mean of the two faces' areas.
#[test]
fn a_thickened_extruded_spline_gives_the_mean_area() {
    let mut s = design(&spline_loft([[0, 0], [10, 15], [20, -15], [30, 0]]));
    let (pairs, _) = analysed(&mut s, "Body1", json!({}));
    let p = one_exact_wall(&pairs, 2.0, 1e-6);
    let (area, _) = midsurface_area(&mut s, "Body1", json!({}));
    let mean = num(&p, "area");
    assert!((area - mean).abs() <= 1e-4 * mean, "{area} against {mean}");
}

/// With "Certify geometry" off (a new design's setting), the thickened face keeps its offset
/// definition with a sampled bound, not a proved one. The wall's reading proves it (on its own
/// copy) before it is used, so the wall is exact as with the setting on, and its sheet is built.
#[test]
fn a_thickened_spline_loft_without_certified_geometry_is_exact_once_its_sheet_is_proved() {
    solidcraft_engine::kernel::rigor::following_designs(|| {
        let mut s = design(&spline_loft([[0, 6], [10, -9], [20, 12], [30, 3]]));
        assert!(!s.doc.certify_geometry);
        let (pairs, _) = analysed(&mut s, "Body1", json!({}));
        let p = one_exact_wall(&pairs, 2.0, 1e-6);
        let (area, _) = midsurface_area(&mut s, "Body1", json!({}));
        let mean = num(&p, "area");
        assert!(area >= mean * (1.0 - 1e-6) && area <= mean * 1.01, "{area} against {mean}");
    });
}

/// The sheet of a freeform wall is an offset of one face, made within a bound of its own, and the
/// deviation the build reports covers it: on the thickened loft (exact, so the wall's bound is
/// nil), the reported `d` is the offset's bound, more than nothing, and at points of the sheet
/// spread over it, half the difference of the distances to the two faces (how far the point lies
/// off the true mid-surface along the wall) is within `d`.
#[test]
fn a_freeform_sheets_reported_deviation_covers_its_distance_from_the_true_mid_surface() {
    use solidcraft_kernel::query::FaceSurface;
    let mut s = design(&spline_loft([[0, 6], [10, -9], [20, 12], [30, 3]]));
    let (pairs, _) = analysed(&mut s, "Body1", json!({}));
    let p = one_exact_wall(&pairs, 2.0, 1e-6);
    let (_, warning) = midsurface_area(&mut s, "Body1", json!({}));
    let d: f64 =
        warning.split("within ").nth(1).and_then(|w| w.split(" mm").next()).and_then(|w| w.parse().ok()).unwrap_or_else(|| panic!("{warning}"));
    assert!(d > 0.0 && d <= num(&p, "tolerance"), "{d}: {p}");
    let state = s.model.state();
    let (part, mid) = (state.body("Body1").unwrap(), state.body("Mid").unwrap());
    let faces: Vec<usize> = p["faces"].as_array().unwrap().iter().map(|f| f.as_u64().unwrap() as usize).collect();
    let (a, b) = (FaceSurface::of(part.body.try_record().unwrap(), faces[0]).unwrap(), FaceSurface::of(mid.body.try_record().unwrap(), 0).unwrap());
    let c = FaceSurface::of(part.body.try_record().unwrap(), faces[1]).unwrap();
    let mid_uv = |f: &FaceSurface| {
        let [[u0, u1], [v0, v1]] = f.domain();
        [0.5 * (u0 + u1), 0.5 * (v0 + v1)]
    };
    let mut read = 0;
    for x in [3.0, 8.0, 13.0, 18.0, 23.0, 27.0] {
        for z in [2.0, 6.0, 10.0, 14.0, 18.0] {
            let Ok(on) = b.closest_point([x, 0.0, z], mid_uv(&b)) else { continue };
            let (Ok(pa), Ok(pc)) = (a.closest_point(on.point, mid_uv(&a)), c.closest_point(on.point, mid_uv(&c))) else { continue };
            let off = 0.5 * (pa.distance - pc.distance).abs();
            assert!(off <= d, "{off} past {d} at {:?}", on.point);
            read += 1;
        }
    }
    assert!(read >= 20, "{read}");
}

/// The commands of a loft from the cubic spline through `[[0, 0], [10, 15], [20, -15], [30, 0]]`
/// at z = 0 to the one through `top` at z = 20, thickened 2 into `Body1`.
fn spline_loft(top: [[i32; 2]; 4]) -> Vec<(&'static str, Value)> {
    vec![
        ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "A"})),
        ("sketch.spline.control_point", json!({"points": [[0, 0], [10, 15], [20, -15], [30, 0]]})),
        ("sketch.finish", json!({})),
        ("sketch.create", json!({"plane": {"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "B"})),
        ("sketch.spline.control_point", json!({"points": top})),
        ("sketch.finish", json!({})),
        ("surface.loft", json!({"sections": [{"sketch": "A", "curves": ["s1"]}, {"sketch": "B", "curves": ["s1"]}], "body_name": "L"})),
        ("surface.thicken", json!({"bodies": ["L"], "thickness": 2, "operation": "new"})),
    ]
}

/// `tolerance` is a length more than 0, stored with the feature so a rebuild proves the walls
/// against it; none given stores none (each wall's default).
#[test]
fn the_tolerance_is_checked_and_stored() {
    for bad in [json!("0 mm"), json!("-1 mm"), json!("30 deg"), json!("nonsense")] {
        let mut s = plate(ParamCheck::Off);
        let p = json!({"body": "Plate", "max_thickness": "5 mm", "tolerance": bad});
        assert!(s.execute("surface.midsurface", &p).is_err(), "{p}");
        assert!(s.execute("surface.midsurface_analyze", &p).is_err(), "{p}");
    }
    let mut s = design(&spline_loft([[0, 6], [10, -9], [20, 12], [30, 0]]));
    let (pairs, _) = analysed(&mut s, "Body1", json!({"tolerance": "0.001 mm"}));
    assert!((num(&pairs[0], "tolerance") - 0.001).abs() < 1e-12, "{pairs:?}");
    s.execute("surface.midsurface", &json!({"body": "Body1", "max_thickness": "5 mm", "tolerance": "0.001 mm"})).unwrap_or_else(|e| panic!("{e}"));
    let stored = s.doc.features.iter().rev().find_map(|f| match &f.kind {
        solidcraft_doc::FeatureKind::SurfaceMidsurface { tolerance, .. } => Some(tolerance.as_ref().map(ToString::to_string)),
        _ => None,
    });
    assert_eq!(stored, Some(Some("0.001 mm".to_string())));
}

/// #24285, the issue's own script: a floor 100 x 100 x 4 and two ribs 3 thick crossing, each
/// leaning 15 degrees, their sections drawn through the points the script gives (to ten digits).
/// Each rib's halfway plane runs through the middles of its section's bottom and top, at z = 2
/// and z = 24, rising m across it per mm up: its sheet is 100 long and 22 sqrt(1 + m^2) up its
/// slope, from the floor's halfway plane z = 2 to its top z = 24, whichever half of it the other
/// rib's crossing leaves. With the floor's, 10000 + 4400 sqrt(1 + m^2) = 14555.2151938. The
/// crossing is an X, each rib's foot a T, and no joint is left unmade.
#[test]
fn the_issue_24285_crossing_leaning_ribs_are_joined() {
    let (bottom, top) = ISSUE_24285_SECTION;
    let section = |swap: bool| {
        let p = |u: f64, z: f64| if swap { json!([z, u]) } else { json!([u, z]) };
        json!([p(bottom[0], 2.0), p(bottom[1], 2.0), p(top[1], 24.0), p(top[0], 24.0), p(bottom[0], 2.0)])
    };
    let mut s = design(&[
        ("solid.box", json!({"length": 100, "width": 100, "height": 4, "corner": [-50, -50, 0], "body_name": "Part"})),
        ("sketch.create", json!({"plane": {"origin": [-50, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]}, "name": "SRibX"})),
        ("sketch.line", json!({"points": section(false)})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "SRibX", "distance": 100, "operation": "new", "body_name": "RibX"})),
        ("sketch.create", json!({"plane": {"origin": [0, -50, 0], "x_dir": [0, 0, 1], "y_dir": [1, 0, 0]}, "name": "SRibY"})),
        ("sketch.line", json!({"points": section(true)})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "SRibY", "distance": 100, "operation": "new", "body_name": "RibY"})),
        ("solid.combine", json!({"target": "Part", "tools": ["RibX", "RibY"], "operation": "join"})),
    ]);
    let analysis = s.execute("surface.midsurface_analyze", &json!({"body": "Part", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(joints_of(&analysis, "x").len(), 1, "{analysis}");
    assert_eq!(joints_of(&analysis, "t").len(), 2, "{analysis}");
    assert!(joints_of(&analysis, "not_joined").is_empty(), "{analysis}");
    let want = issue_24285_area();
    let (area, warning) = midsurface_area(&mut s, "Part", json!({}));
    assert!((area - want).abs() < want * 1e-9, "{area} against {want}");
    assert!(!warning.contains("a joint") && !warning.contains("was not moved"), "{warning}");
}

/// The section of each of #24285's ribs: its bottom corners at z = 2 and its top ones at z = 24,
/// across the rib, as the issue's script gives them (to ten digits).
const ISSUE_24285_SECTION: ([f64; 2], [f64; 2]) = ([-2.0888126555, 1.0170158857], [3.806069578, 6.9118981192]);

/// The midsurface area of #24285's part, 10000 + 4400 sqrt(1 + m^2) = 14555.2151938 mm², derived
/// at [`the_issue_24285_crossing_leaning_ribs_are_joined`]: m is the rise of a rib's halfway plane
/// per mm up, from the middle of its section's bottom (z = 2) to the middle of its top (z = 24).
fn issue_24285_area() -> f64 {
    let (bottom, top) = ISSUE_24285_SECTION;
    let m = (0.5 * (top[0] + top[1]) - 0.5 * (bottom[0] + bottom[1])) / 22.0;
    10000.0 + 4400.0 * (1.0 + m * m).sqrt()
}

/// Opens the design saved at `fixture` (in `src/tests/fixtures/`) as a window does: the rebuild
/// runs beside it and is taken by `settle_recheck`.
fn open_saved(fixture: &str) -> Session {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(fixture);
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    opened.execute("doc.open", &json!({"path": path})).unwrap_or_else(|e| panic!("{e}"));
    opened
}

/// The area of body `Mid`, from the kernel's measure, and the warning of the feature that made it,
/// `Midsurface1` (empty when it has none).
fn saved_mid(s: &Session) -> (f64, String) {
    let state = s.model.state();
    let mid = state.body("Mid").unwrap_or_else(|| panic!("no body Mid"));
    let area = solidcraft_kernel::measure(&mid.body).unwrap_or_else(|e| panic!("{e}")).area;
    let id = s.doc.find_feature("Midsurface1").map(|f| f.id).unwrap_or_else(|| panic!("no feature Midsurface1"));
    (area, s.model.result(id).and_then(|r| r.warning.clone()).unwrap_or_default())
}

/// `midsurface-leaning-ribs-0.67.0.sc` was saved by the SolidCraft 0.67.0 release CLI from the
/// issue's own script (#24285: the floor, the two crossing ribs leaning 15 degrees, and
/// `surface.midsurface` with its defaults). 0.67.0 left the ribs' sheets short of the floor's
/// sheet, the crossing and the tops: 14086.418020966352 mm², with "was not made" joints in the
/// warning. This build makes every joint (the make family's pending result version,
/// `make-midsurface-closing-lines.txt`), so the saved sheets are not this build's: opened, they are
/// shown as saved, the rebuild says the midsurface came out differently and keeps them, and Undo
/// shows them rebuilt, [`issue_24285_area`] to 1e-9 relative with no joint left unmade, as the
/// design built fresh here.
#[test]
fn the_issue_24285_part_saved_by_0_67_0_says_its_midsurface_came_out_differently() {
    let saved = 14086.418020966352;
    let mut opened = open_saved("midsurface-leaning-ribs-0.67.0.sc");
    let (area, warning) = saved_mid(&opened);
    assert!((area - saved).abs() < 1e-6, "shown as 0.67.0 saved it at first: {area}");
    assert!(warning.contains("was not made"), "the saved warning: {warning}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Mid"), "{said}");
    let (area, _) = saved_mid(&opened);
    assert!((area - saved).abs() < 1e-6, "kept as saved: {area}");
    opened.execute("edit.undo", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    let (area, warning) = saved_mid(&opened);
    let want = issue_24285_area();
    assert!((area - want).abs() < want * 1e-9, "rebuilt as built here: {area} against {want}");
    assert!(!warning.contains("a joint") && !warning.contains("was not moved"), "{warning}");
}

/// `midsurface-square-tee-0.67.0.sc` was saved by the SolidCraft 0.67.0 release CLI: a floor
/// 100 x 80 x 4 and a rib 3 thick, drawn square from z = 2 to 24 through y = 0 along x and joined
/// to it, with `surface.midsurface` at its defaults. Every face closing a wall is square to its halfway
/// plane, so this build makes the same sheets on the same edges: the floor's 100 x 80 at z = 2
/// and the rib's 100 x 22 from z = 2 to 24, 10200 mm², with no note. The pending result version
/// rebuilds it on open, and the rebuild matches what was saved: nothing comes out differently,
/// and the body is still 10200 mm².
#[test]
fn a_square_tee_saved_by_0_67_0_reopens_unchanged() {
    let mut opened = open_saved("midsurface-square-tee-0.67.0.sc");
    let (area, warning) = saved_mid(&opened);
    assert!((area - 10200.0).abs() < 1e-9, "shown as saved: {area}");
    assert!(warning.is_empty(), "{warning}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(!said.contains("came out differently"), "{said}");
    let (area, warning) = saved_mid(&opened);
    assert!((area - 10200.0).abs() < 1e-9, "after the rebuild: {area}");
    assert!(warning.is_empty(), "{warning}");
}

/// A 3 mm wall, 20 high, on a 120 x 80 x 4 floor is 10 thick and 50 high over its middle 40 mm,
/// flush on either side or centred. The floor's sheet at z = 2 is 120 x 80 = 9600 mm², covered
/// once: on each side of the wall it steps with the wall's halfway plane. The thin ends' sheets
/// run from z = 2 to 24, 2 x 40 x 22 = 1760 mm², and the thick part's from z = 2 to 54,
/// 40 x 52 = 2080: 13440 mm² together.
#[test]
fn a_floor_beside_a_wall_that_thickens_is_covered_once() {
    for y in [-1.5, -8.5, -5.0] {
        let mut s = design(&[
            ("solid.box", json!({"corner": [0, -40, 0], "length": 120, "width": 80, "height": 4, "body_name": "Part"})),
            ("solid.box", json!({"corner": [0, -1.5, 4], "length": 120, "width": 3, "height": 20, "operation": "join", "targets": ["Part"]})),
            ("solid.box", json!({"corner": [40, y, 4], "length": 40, "width": 10, "height": 50, "operation": "join", "targets": ["Part"]})),
        ]);
        let p = json!({"body": "Part", "body_name": "Mid", "max_thickness": "11 mm", "include_review_pairs": true});
        let reply = s.execute("surface.midsurface", &p).unwrap_or_else(|e| panic!("{e}"));
        let state = s.model.state();
        let mid = state.body("Mid").unwrap_or_else(|| panic!("no midsurface: {reply}"));
        let area = solidcraft_kernel::measure(&mid.body).unwrap_or_else(|e| panic!("{e}")).area;
        assert!((area - 13_440.0).abs() < 1e-6, "thick from y = {y}: {area}, {reply}");
    }
}

/// The same with root fillets along the wall's feet (#34068): the floor steps with the wall behind
/// them as it does beside a sharp corner. A floor 100 x 60 x 3 (sheet at z = 1.5) and a wall 2 thick
/// and 20 high, 4 thick from y = 19.97 to 47.88: the floor's 6000 mm² once and 60 x 21.5 = 1290 of
/// wall. Before, its two sides lay over each other by the 1 mm the halfway plane steps, 32.09 mm².
///
/// On a floor 100 x 60 x 4 (z = 2) a wall 3 thick and 12 high is 6 thick from y = 45.2 on, where its
/// span needs a decision and is not built. There the floor ends at x = 47 on one side and on the thin
/// length's halfway plane, x = 51.5, on the other: 6000 - 14.8 x 4.5 mm², and 45.2 x 14 of wall. It
/// thickens as the sharp one does: 0.4 of the area, less the 0.4 x 0.4 the two share along 45.2.
#[test]
fn a_floor_beside_a_wall_that_thickens_is_covered_once_behind_root_fillets() {
    let box_at = |corner: Value, width: f64, thick: i32, height: i32| json!({"corner": corner, "length": thick, "width": width, "height": height, "operation": "join", "targets": ["P"]});
    let first = (
        3,
        [box_at(json!([50, 0, 3]), 60.0, 2, 20), box_at(json!([48, 19.97, 3]), 27.91, 2, 20)],
        json!([[50, 10, 3], [52, 10, 3], [48, 34, 3], [52, 34, 3], [50, 54, 3], [52, 54, 3]]),
        0.5,
        7_290.0,
        None,
    );
    let second = (
        4,
        [box_at(json!([50, 0, 4]), 60.0, 3, 12), box_at(json!([47, 45.2, 4]), 14.8, 3, 12)],
        json!([[50, 22.6, 4], [53, 22.6, 4], [47, 52.6, 4], [53, 52.6, 4]]),
        2.0,
        6_566.2,
        Some(0.4 * 6_566.2 - 0.16 * 45.2),
    );
    for (floor, walls, edges, radius, area, thickened) in [first, second] {
        for filleted in [false, true] {
            let mut commands = vec![("solid.box", json!({"corner": [0, 0, 0], "length": 100, "width": 60, "height": floor, "body_name": "P"}))];
            commands.extend(walls.iter().map(|wall| ("solid.box", wall.clone())));
            if filleted {
                commands.push(("solid.fillet", json!({"body": "P", "radius": radius, "edges": edges})));
            }
            let mut s = design(&commands);
            let p = json!({"body": "P", "body_name": "Mid", "max_thickness": 9});
            let reply = s.execute("surface.midsurface", &p).unwrap_or_else(|e| panic!("{e}"));
            let measured = |s: &Session, name: &str| {
                let state = s.model.state();
                let body = &state.body(name).unwrap_or_else(|| panic!("no {name}: {reply}")).body;
                assert_eq!(solidcraft_kernel::failing_check(body), Ok(solidcraft_kernel::Checked::Passed), "{name}, filleted {filleted}");
                solidcraft_kernel::measure(body).unwrap_or_else(|e| panic!("{e}"))
            };
            let made = measured(&s, "Mid").area;
            assert!((made - area).abs() < 1e-6, "filleted {filleted}: {made} against {area}, {reply}");
            if let Some(volume) = thickened {
                let p = json!({"bodies": ["Mid"], "thickness": 0.4, "body_name": "Thick"});
                s.execute("surface.thicken", &p).unwrap_or_else(|e| panic!("filleted {filleted}: {e}"));
                let made = measured(&s, "Thick").volume;
                assert!((made - volume).abs() < 1e-6, "filleted {filleted}: {made} against {volume}");
            }
        }
    }
}

/// The midsurface of body `P` built unstitched with `extra` parameters: the areas of its level
/// sheets (each face lying in a plane of constant z), smallest first, the area of all its upright
/// ones together, and the reply's warning. Every body passes the kernel's check.
fn level_and_upright(s: &mut Session, extra: Value) -> (Vec<f64>, f64, String) {
    let mut p = json!({"body": "P", "body_name": "Mid", "stitch": false});
    if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
        p.extend(extra.clone());
    }
    let reply = s.execute("surface.midsurface", &p).unwrap_or_else(|e| panic!("{e}"));
    let state = s.model.state();
    let (mut level, mut upright) = (Vec::new(), 0.0);
    for b in state.bodies.iter().filter(|b| b.name.starts_with("Mid")) {
        assert_eq!(solidcraft_kernel::failing_check(&b.body), Ok(solidcraft_kernel::Checked::Passed), "{}", b.name);
        let boxes = b.body.face_boxes().unwrap_or_else(|| panic!("{} has no boxes", b.name));
        for (f, x) in boxes.iter().enumerate() {
            let area = b.body.face_area(f).unwrap_or_else(|e| panic!("{e}")).unwrap_or_else(|| panic!("{}: face {f} has no area", b.name));
            if x.max.z - x.min.z < 1e-3 {
                level.push(area);
            } else {
                upright += area;
            }
        }
    }
    level.sort_by(f64::total_cmp);
    (level, upright, reply.get("warning").and_then(Value::as_str).unwrap_or_default().to_string())
}

/// A floor 200 x 100 x 3 and a wall flush at y = -0.49, 3 thick and 30 high, but 10 thick and 45
/// high from x = 60 to 124, with a rib 3 thick and 30 high from the flush side out to y = -25.49,
/// from x = `rib`.
fn ribbed_stepped_wall(rib: f64) -> Session {
    design(&[
        ("solid.box", json!({"corner": [0, -50, 0], "length": 200, "width": 100, "height": 3, "body_name": "P"})),
        ("solid.box", json!({"corner": [0, -0.49, 3], "length": 60, "width": 3, "height": 30, "operation": "join", "targets": ["P"]})),
        ("solid.box", json!({"corner": [60, -0.49, 3], "length": 64, "width": 10, "height": 45, "operation": "join", "targets": ["P"]})),
        ("solid.box", json!({"corner": [124, -0.49, 3], "length": 76, "width": 3, "height": 30, "operation": "join", "targets": ["P"]})),
        ("solid.box", json!({"corner": [rib, -25.49, 3], "length": 3, "width": 25, "height": 30, "operation": "join", "targets": ["P"]})),
    ])
}

/// A rib on the flush side of a stepped wall leaves a slit in the floor's sheet, both sides of its
/// foot on its halfway plane. The floor's two sheets at z = 1.5 cover its 200 x 100 = 20000 mm²
/// once, whole under the rib, which the warning says. With the rib at x = 184 the sheets standing
/// on it are the thin lengths', z = 1.5 to 33, (60 + 76) x 31.5 = 4284 mm², the thick one's, z = 1.5
/// to 48, 64 x 46.5 = 2976, and the rib's, from y = -25.49 to the thin wall's halfway plane at
/// y = 1.01, 26.5 x 31.5 = 834.75: 28094.75 mm² with the floor's. The floor is covered once too
/// with the rib beside the thick length (x = 110, whose parts either side of the rib are thick for
/// their size and so built as review pairs), and centred on either end of it (58.5, 122.5), where
/// the slit's two sides end on different halfway planes.
#[test]
fn a_rib_on_the_flush_side_of_a_stepped_wall_builds() {
    for (rib, review, total) in [(184.0, false, Some(28_094.75)), (110.0, true, None), (58.5, false, None), (122.5, false, None)] {
        let limits = json!({"max_thickness": 11.5, "include_review_pairs": review});
        let (level, upright, warning) = level_and_upright(&mut ribbed_stepped_wall(rib), limits);
        let floor: f64 = level.iter().sum();
        assert_eq!(level.len(), 2, "rib at {rib}: {level:?}");
        assert!((floor - 20_000.0).abs() < 1e-6, "rib at {rib}: {level:?}");
        assert!(warning.contains("stops inside it: the two lie together there, but are not sewn"), "rib at {rib}: {warning}");
        if let Some(total) = total {
            assert!((floor + upright - total).abs() < 1e-6, "rib at {rib}: {level:?}, {upright}");
        }
    }
}

/// The same with a rib lower than the wall, sewn (the default): a floor 120 x 80 x 4, a wall 30
/// high and 4 thick (y = 3.16 to 7.16) that is 10 thick from x = 36 to 74.4 (y = -2.84 to 7.16),
/// and on the flush side at x = 110.4 a rib 2 thick, 20 long and 18 high. The sheets cut at the
/// steps could not be sewn (status 1005), which failed the command: they are then built uncut.
///
/// The floor's two sheets are 120 x 80 = 9600 mm², the wall's, z = 2 to 34, 120 x 32 = 3840, and
/// the rib's, y = 5.16 to 27.16 and z = 2 to 22, 440: 13880 together. Uncut, a floor sheet ends on
/// one of the wall's halfway planes, y = 5.16 or 2.16, along all its length, so the area may be off
/// by up to the 3 mm between them along 120 mm, 360 mm².
#[test]
fn a_stepped_wall_with_a_low_rib_is_sewn() {
    let mut s = design(&[
        ("solid.box", json!({"corner": [0, -40, 0], "length": 120, "width": 80, "height": 4, "body_name": "P"})),
        ("solid.box", json!({"corner": [0, 3.16, 4], "length": 36, "width": 4, "height": 30, "operation": "join", "targets": ["P"]})),
        ("solid.box", json!({"corner": [36, -2.84, 4], "length": 38.4, "width": 10, "height": 30, "operation": "join", "targets": ["P"]})),
        ("solid.box", json!({"corner": [74.4, 3.16, 4], "length": 45.6, "width": 4, "height": 30, "operation": "join", "targets": ["P"]})),
        ("solid.box", json!({"corner": [110.4, 7.16, 4], "length": 2, "width": 20, "height": 18, "operation": "join", "targets": ["P"]})),
    ]);
    let p = json!({"body": "P", "body_name": "Mid", "max_thickness": 11.5, "min_aspect": 0});
    let reply = s.execute("surface.midsurface", &p).unwrap_or_else(|e| panic!("{e}"));
    let state = s.model.state();
    let mids: Vec<_> = state.bodies.iter().filter(|b| b.name.starts_with("Mid")).collect();
    let [mid] = mids.as_slice() else { panic!("{} bodies: {reply}", mids.len()) };
    assert_eq!(solidcraft_kernel::failing_check(&mid.body), Ok(solidcraft_kernel::Checked::Passed));
    let area = solidcraft_kernel::measure(&mid.body).unwrap_or_else(|e| panic!("{e}")).area;
    assert!((area - 13_880.0).abs() < 360.0 + 1e-6, "{area}, {reply}");
}

/// A floor 120 x 80 x 4 (y from -40) and a wall 31 high in 24 mm lengths, 3 thick from y = 0.07,
/// but 8 thick in some of them, from y = 0.07 or from y = -4.93: flush on opposite sides. Its
/// halfway plane is at y = 1.57 in a thin length, 4.07 or -0.93 in a thick one, and the floor's
/// sheet on each side ends there in every length. The -y sheet is 40 deep and that much more, the
/// +y one that much less: with the second length thick toward +y and the fourth toward -y, 24 x
/// (200 + 1.57 + 4.07 + 1.57 - 0.93 + 1.57) = 4988.4 mm² and 9600 - 4988.4 = 4611.6. With three
/// thick lengths, the second and the fifth toward +y and the third toward -y, it is 24 x (200 +
/// 1.57 + 4.07 - 0.93 + 1.57 + 4.07) = 5048.4 and 4551.6. The wall's sheets run from z = 2 to 35,
/// 120 x 33 = 3960 mm².
#[test]
fn a_wall_thick_on_opposite_sides_in_turn_has_the_floor_covered_once() {
    for (starts, plus, minus) in [
        ([(0.07, 3), (0.07, 8), (0.07, 3), (-4.93, 8), (0.07, 3)], 4_611.6, 4_988.4),
        ([(0.07, 3), (0.07, 8), (-4.93, 8), (0.07, 3), (0.07, 8)], 4_551.6, 5_048.4),
    ] {
        let mut commands = vec![("solid.box", json!({"corner": [0, -40, 0], "length": 120, "width": 80, "height": 4, "body_name": "P"}))];
        for (n, (y, t)) in starts.iter().enumerate() {
            let x = 24 * n;
            commands.push(("solid.box", json!({"corner": [x, y, 4], "length": 24, "width": t, "height": 31, "operation": "join", "targets": ["P"]})));
        }
        let (level, upright, _) = level_and_upright(&mut design(&commands), json!({"max_thickness": 9.5, "include_review_pairs": true}));
        let [a, b] = level.as_slice() else { panic!("{starts:?}: {level:?}") };
        assert!((a - plus).abs() < 1e-6 && (b - minus).abs() < 1e-6, "{starts:?}: {level:?}");
        assert!((upright - 3_960.0).abs() < 1e-6, "{starts:?}: {upright}");
    }
}

/// `midsurface-stepped-wall-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI from the
/// script of #38552 (the wall above, flush at y = -1.5, with `include_review_pairs`): its two
/// floor sheets lie over each other beside the thin ends, 13720 mm². The pending result version
/// rebuilds it on open; the rebuild says the midsurface came out differently and keeps it, and
/// Undo shows it rebuilt, 13440 mm².
#[test]
fn a_stepped_wall_saved_by_0_69_0_says_its_midsurface_came_out_differently() {
    let mut opened = open_saved("midsurface-stepped-wall-0.69.0.sc");
    let (area, _) = saved_mid(&opened);
    assert!((area - 13_720.0).abs() < 1e-6, "shown as 0.69.0 saved it at first: {area}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Mid"), "{said}");
    opened.execute("edit.undo", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    let (area, _) = saved_mid(&opened);
    assert!((area - 13_440.0).abs() < 1e-6, "rebuilt: {area}");
}

/// `midsurface-short-rib-0.69.0.sc` was saved by the SolidCraft 0.69.0 release CLI: a plate
/// 100 x 60 x 4 and a rib 3 thick and 20 tall from its edge y = 0 to y = 40, with
/// `surface.midsurface` at `stitch` off, which 0.69.0 built with a slit in the plate's sheet
/// (#37954). It opens as it was saved; the plate rebuilt here is the same 6000 mm² without the
/// slit, and passes the kernel's check.
#[test]
fn a_plate_saved_by_0_69_0_with_a_slit_under_its_rib_rebuilds_whole() {
    let mut opened = open_saved("midsurface-short-rib-0.69.0.sc");
    let check = |s: &Session| solidcraft_kernel::failing_check(&s.model.state().body("Mid").unwrap_or_else(|| panic!("no body Mid")).body);
    let (area, warning) = saved_mid(&opened);
    assert!((area - 6000.0).abs() < 1e-6 && warning.is_empty(), "shown as saved: {area}, {warning}");
    assert!(matches!(check(&opened), Ok(solidcraft_kernel::Checked::Failed(_))), "the saved plate has the slit");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Mid"), "{said}");
    let maker = opened
        .doc
        .features
        .iter()
        .find(|f| matches!(f.kind, solidcraft_doc::FeatureKind::SurfaceMidsurface { .. }))
        .unwrap_or_else(|| panic!("no midsurface"));
    assert!(said.contains(&format!("Mid, the midsurface of {}, came out differently", maker.name)), "{said}");
    assert!(said.contains("Undo shows the rebuilt one instead, and so does Use Rebuilt Body"), "{said}");
    opened.execute("edit.undo", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    let (area, warning) = saved_mid(&opened);
    assert!((area - 6000.0).abs() < 1e-6, "rebuilt: {area}");
    assert!(warning.contains("stops inside it"), "{warning}");
    assert_eq!(check(&opened), Ok(solidcraft_kernel::Checked::Passed));
}

/// #39192: designs the SolidCraft 0.70.0 release CLI saved, each a plate 110 x 60 x 4 (halfway
/// plane z = 2) with a rib 2 thick, 20 high and 40 long from its edge at x = 30, its midsurface,
/// and an Offset by 5 of every sheet, `Off0` on. 0.70.0's plate has a slit under the rib, and the
/// Offsets pick a sheet by its number. Rebuilt whole, the sheets keep those numbers, so each
/// Offset is of the sheet it was drawn on, when opened and after an edit: the plate 5 up at
/// z = 7, a rib's sheet (22 high, z = 2 to 24) 5 to the side. The second design has another rib
/// right across at x = 70, which parts the plate at x = 71.
#[test]
fn offsets_saved_by_0_70_0_stay_on_their_sheets_when_the_slit_under_a_rib_goes() {
    type Sheet = (f64, [f64; 3]);
    let one: &[Sheet] = &[(110.0 * 60.0, [55.0, 30.0, 7.0]), (40.0 * 22.0, [26.0, 20.0, 13.0])];
    let two: &[Sheet] =
        &[(60.0 * 22.0, [76.0, 30.0, 13.0]), (39.0 * 60.0, [90.5, 30.0, 7.0]), (71.0 * 60.0, [35.5, 30.0, 7.0]), (40.0 * 22.0, [26.0, 20.0, 13.0])];
    for (fixture, sheets) in [("midsurface-one-rib-offsets-0.70.0.sc", one), ("midsurface-two-ribs-offsets-0.70.0.sc", two)] {
        let mut opened = open_saved(fixture);
        let shown = |s: &Session, when: &str| {
            for (i, (area, [x, y, z])) in sheets.iter().enumerate() {
                let state = s.model.state();
                let off = state.body(&format!("Off{i}")).unwrap_or_else(|| panic!("{fixture}, {when}: no body Off{i}"));
                let m = solidcraft_kernel::measure(&off.body).unwrap_or_else(|e| panic!("{e}"));
                assert_eq!(off.body.face_count(), 1, "{fixture}, {when}: Off{i}");
                let (_, at) = off.body.face_centroid(0).unwrap_or_else(|e| panic!("{e}")).unwrap_or_else(|| panic!("no face"));
                assert!((m.area - area).abs() < 1e-6, "{fixture}, {when}: Off{i} is {} mm², not {area}", m.area);
                let off_by = (at.x - x).abs().max((at.y - y).abs()).max((at.z - z).abs());
                assert!(off_by < 1e-6, "{fixture}, {when}: Off{i} is at {at:?}");
            }
        };
        shown(&opened, "opened");
        opened.settle_recheck(true);
        shown(&opened, "after the recheck");
        opened.execute("timeline.compute_all", &json!({})).unwrap_or_else(|e| panic!("{e}"));
        shown(&opened, "rebuilt");
        assert!(saved_mid(&opened).1.contains("stops inside it"), "{fixture}: the plate is whole");
    }
}

/// #39192: an Offset of a Midsurface's sheet follows that sheet through edits, though the sheets
/// come in another order after them: its saved point still lies on the sheet it was drawn on. A
/// plate 110 x 60 with a rib 40 long, its sheets offset by 5. The rib 30 long comes before the
/// plate, as it did in 0.70.0, which put each Offset on the other sheet. The plate 120 long, or
/// the rib 15 high, 0.70.0 refused.
#[test]
fn offsets_of_a_midsurface_follow_their_sheets_through_an_edit() {
    for (parameter, value, plate, rib) in [
        ("RibLength", "30", 110.0 * 60.0, 30.0 * 22.0),
        ("PlateLength", "120", 120.0 * 60.0, 40.0 * 22.0),
        ("RibHeight", "15", 110.0 * 60.0, 40.0 * 17.0),
        ("RibHeight", "25", 110.0 * 60.0, 40.0 * 27.0),
    ] {
        let mut s = design(&[
            ("parameters.add", json!({"name": "PlateLength", "value": "110"})),
            ("parameters.add", json!({"name": "RibLength", "value": "40"})),
            ("parameters.add", json!({"name": "RibHeight", "value": "20"})),
            ("solid.box", json!({"corner": [0, 0, 0], "length": "PlateLength", "width": 60, "height": 4, "body_name": "P"})),
            (
                "solid.box",
                json!({"corner": [30, 0, 4], "length": 2, "width": "RibLength", "height": "RibHeight", "operation": "join", "targets": ["P"]}),
            ),
            ("surface.midsurface", json!({"body": "P", "body_name": "Mid", "max_thickness": 7})),
            ("surface.offset", json!({"faces": [[89, 33, 2]], "distance": 5, "body_name": "OffPlate"})),
            ("surface.offset", json!({"faces": [[31, 25, 10]], "distance": 5, "body_name": "OffRib"})),
        ]);
        let area = |s: &Session, name: &str| {
            let state = s.model.state();
            let body = state.body(name).unwrap_or_else(|| panic!("{parameter} = {value}: no body {name}"));
            solidcraft_kernel::measure(&body.body).unwrap_or_else(|e| panic!("{e}")).area
        };
        assert!((area(&s, "OffPlate") - 6600.0).abs() < 1e-6 && (area(&s, "OffRib") - 880.0).abs() < 1e-6, "as drawn");
        s.execute("parameters.change", &json!({"name": parameter, "value": value})).unwrap_or_else(|e| panic!("{e}"));
        let (p, r) = (area(&s, "OffPlate"), area(&s, "OffRib"));
        assert!((p - plate).abs() < 1e-6 && (r - rib).abs() < 1e-6, "{parameter} = {value}: {p} and {r}, not {plate} and {rib}");
    }
}

/// #39192: ribs moved by their spacing, or swapped, put one rib where the other's saved point is.
/// The number still names the sheet each Offset was drawn on, so each stays with its own rib. A
/// plate 110 x 60 with a rib right across at `X0` (its sheet 60 x 22) and one 40 long and 25 high
/// at `X1` (40 x 27), both 2 thick, so that their sheets stand 1 past those.
#[test]
fn offsets_of_a_midsurface_stay_on_their_ribs_when_these_trade_places() {
    for (x0, x1) in [(35.0, 55.0), (35.0, 15.0)] {
        let mut s = design(&[
            ("parameters.add", json!({"name": "X0", "value": "15"})),
            ("parameters.add", json!({"name": "X1", "value": "35"})),
            ("solid.box", json!({"corner": [0, 0, 0], "length": 110, "width": 60, "height": 4, "body_name": "P"})),
            ("solid.box", json!({"corner": ["X0", 0, 4], "length": 2, "width": 60, "height": 20, "operation": "join", "targets": ["P"]})),
            ("solid.box", json!({"corner": ["X1", 0, 4], "length": 2, "width": 40, "height": 25, "operation": "join", "targets": ["P"]})),
            ("surface.midsurface", json!({"body": "P", "body_name": "Mid", "max_thickness": 7})),
            ("surface.offset", json!({"faces": [[16, 50, 15]], "distance": 5, "body_name": "OffAcross"})),
            ("surface.offset", json!({"faces": [[36, 30, 11]], "distance": 5, "body_name": "OffShort"})),
        ]);
        let off = |s: &Session, name: &str| {
            let state = s.model.state();
            let body = state.body(name).unwrap_or_else(|| panic!("X0 = {x0}, X1 = {x1}: no body {name}"));
            body.body.face_centroid(0).unwrap_or_else(|e| panic!("{e}")).unwrap_or_else(|| panic!("no face"))
        };
        for (name, value) in [("X0", x0), ("X1", x1)] {
            s.execute("parameters.change", &json!({"name": name, "value": value.to_string()})).unwrap_or_else(|e| panic!("{e}"));
        }
        for (name, area, x) in [("OffAcross", 60.0 * 22.0, x0 + 1.0), ("OffShort", 40.0 * 27.0, x1 + 1.0)] {
            let (got, at) = off(&s, name);
            // 5 to one side of its rib: which side is the sheet's own.
            let beside = (at.x - x).abs();
            assert!((got - area).abs() < 1e-6 && (beside - 5.0).abs() < 1e-6, "X0 = {x0}, X1 = {x1}: {name} is {got} mm² at {at:?}");
            assert!(!doubtful(&s, name), "X0 = {x0}, X1 = {x1}: {name} is told by its walls");
        }
    }
}

/// Whether the Offset `name` says that more than one sheet of the Midsurface can be its own.
fn doubtful(s: &Session, name: &str) -> bool {
    off_warning(s, name).contains("check that this is still on the right sheet")
}

/// The design saved by a build before `sheet_walls`, without the walls of the sheets picked, and
/// opened by this one, which finds them again.
fn opened_without_sheet_walls(s: &Session) -> Session {
    let mut doc = (*s.doc).clone();
    assert!(doc.features.iter().any(|f| !f.sheet_walls.is_empty()), "a pick keeps the walls of its sheet");
    doc.features.iter_mut().for_each(|f| f.sheet_walls.clear());
    let doc = solidcraft_doc::Document::from_json(&doc.to_json()).unwrap_or_else(|e| panic!("{e}"));
    let s = Session::opened_at(doc, None, None);
    assert!(s.doc.features.iter().any(|f| !f.sheet_walls.is_empty()), "the opened design keeps the walls");
    s
}

/// What the feature that made the body `name` warns of.
fn off_warning(s: &Session, name: &str) -> String {
    let state = s.model.state();
    let made = state.body(name).unwrap_or_else(|| panic!("no body {name}")).feature;
    s.model.result(made).and_then(|r| r.warning.clone()).unwrap_or_default()
}

/// #39192, from the review of its fix: two ribs of one size, 25 long and 20 high at x = 15 and
/// x = 30 on a plate 130 x 60 x 3. Made 25 high, the second's sheet (25 x 26.5) comes before the
/// first's, so the numbers trade places and nothing but the walls tells the two apart. One then cut
/// short of its Offset's saved point (#39456) keeps its own too.
#[test]
fn offsets_of_a_midsurface_stay_on_ribs_of_one_size() {
    let picks = [("OffFirst", [16.0, 12.0, 14.0]), ("OffSecond", [31.0, 20.0, 14.0]), ("OffPlate", [100.0, 40.0, 1.5])];
    // The same in a design saved without the walls of the sheets picked: as it opens, number, point
    // and walls agree.
    let edits: [&[(&str, f64)]; 4] = [&[("H1", 25.0)], &[("H0", 25.0)], &[("X1", 45.0), ("X0", 30.0)], &[("H1", 25.0), ("L1", 15.0)]];
    for (edit, kept) in edits.iter().flat_map(|edit| [(*edit, false), (*edit, true)]) {
        let mut size = std::collections::BTreeMap::from([("X0", 15.0), ("X1", 30.0), ("L0", 25.0), ("L1", 25.0), ("H0", 20.0), ("H1", 20.0)]);
        let mut commands: Vec<(&str, Value)> =
            size.iter().map(|(name, value)| ("parameters.add", json!({"name": name, "value": value.to_string()}))).collect();
        commands.push(("solid.box", json!({"corner": [0, 0, 0], "length": 130, "width": 60, "height": 3, "body_name": "P"})));
        for k in 0..2 {
            commands.push((
                "solid.box",
                json!({"corner": [format!("X{k}"), 0, 3], "length": 2, "width": format!("L{k}"), "height": format!("H{k}"), "operation": "join", "targets": ["P"]}),
            ));
        }
        commands.push(("surface.midsurface", json!({"body": "P", "body_name": "Mid", "max_thickness": 7})));
        commands.extend(picks.iter().map(|(name, at)| ("surface.offset", json!({"faces": [at], "distance": 5, "body_name": name}))));
        let mut s = design(&commands);
        if !kept {
            s = opened_without_sheet_walls(&s);
        }
        for (name, value) in edit {
            size.insert(name, *value);
            s.execute("parameters.change", &json!({"name": name, "value": value.to_string()})).unwrap_or_else(|e| panic!("{e}"));
        }
        let off = |name: &str| {
            let state = s.model.state();
            let body = state.body(name).unwrap_or_else(|| panic!("{edit:?}: no body {name}"));
            body.body.face_centroid(0).unwrap_or_else(|e| panic!("{e}")).unwrap_or_else(|| panic!("no face"))
        };
        for (name, x, long, high) in [("OffFirst", "X0", "L0", "H0"), ("OffSecond", "X1", "L1", "H1")] {
            let ((area, at), want) = (off(name), size[long] * (size[high] + 1.5));
            assert!((area - want).abs() < 1e-6, "{edit:?}: {name} is {area} mm², not {want}");
            assert!(((at.x - size[x] - 1.0).abs() - 5.0).abs() < 1e-6, "{edit:?}: {name} is at {at:?}");
            assert!(!doubtful(&s, name), "{edit:?}, walls kept: {kept}: {name}");
        }
        let (area, at) = off("OffPlate");
        assert!((area - 7800.0).abs() < 1e-6 && ((at.z - 1.5).abs() - 5.0).abs() < 1e-6, "{edit:?}: the plate's is {area} mm² at {at:?}");
    }
}

/// #39192: two ribs of one size, 30 long and 12 high on a plate 150 x 70 x 4, trade places before
/// their sheets are picked. Each sheet is then where the other's walls were when the Midsurface was
/// made. The picks keep the walls their sheets are between, so after each of a row of edits, a
/// saved copy opened again among them, each rib keeps its own Offset (30 x (its height + 2), 5
/// beside it) and nothing is in doubt.
#[test]
fn an_offset_picked_after_the_ribs_traded_places_stays_on_its_rib() {
    let mut s = ribs_that_traded_places();
    let mut size = std::collections::BTreeMap::from([("X0", 29.0), ("X1", 14.0), ("H0", 12.0), ("H1", 12.0)]);
    for (name, value) in [("X1", 17.0), ("H0", 15.0), ("X0", 14.0), ("X1", 29.0), ("H1", 18.0), ("X0", 44.0), ("H0", 12.0)] {
        size.insert(name, value);
        s.execute("parameters.change", &json!({"name": name, "value": value.to_string()})).unwrap_or_else(|e| panic!("{e}"));
        if name == "H1" {
            let saved = s.doc.to_json();
            assert!(saved.contains("sheet_walls"), "the picks are saved with their walls");
            s = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap_or_else(|e| panic!("{e}")));
        }
        for (body, x, high) in [("OffFirst", "X0", "H0"), ("OffSecond", "X1", "H1")] {
            let state = s.model.state();
            let made = state.body(body).unwrap_or_else(|| panic!("no body {body}"));
            let (area, at) = made.body.face_centroid(0).unwrap_or_else(|e| panic!("{e}")).unwrap_or_else(|| panic!("no face"));
            let want = 30.0 * (size[high] + 2.0);
            assert!((area - want).abs() < 1e-6, "{name} = {value}: {body} is {area} mm², not {want}");
            assert!(((at.x - size[x] - 1.0).abs() - 5.0).abs() < 1e-6, "{name} = {value}: {body} is at {at:?}");
            assert!(!doubtful(&s, body), "{name} = {value}: {body} is told by its walls");
        }
    }
}

/// #39192: the same design saved without the walls of the sheets picked, as 0.71.0 saves it. Walls
/// and number do not agree, and 0.71.0 had the number right. Opened, each rib keeps its own Offset
/// (30 x 14, 5 beside it) through every edit, also one that puts it where the other was, and says
/// that it could be the other's until its sheet is picked again.
#[test]
fn an_offset_saved_without_its_walls_says_it_can_be_another_ribs_until_picked_again() {
    let mut s = opened_without_sheet_walls(&ribs_that_traded_places());
    let on_its_rib = |s: &Session, name: &str, x: f64| {
        let state = s.model.state();
        let body = state.body(name).unwrap_or_else(|| panic!("no body {name}"));
        let (area, at) = body.body.face_centroid(0).unwrap_or_else(|e| panic!("{e}")).unwrap_or_else(|| panic!("no face"));
        assert!((area - 420.0).abs() < 1e-6 && ((at.x - x).abs() - 5.0).abs() < 1e-6, "{name} is {area} mm² at {at:?}");
    };
    for (name, value, first, second) in [("X1", 17.0, 30.0, 18.0), ("X0", 44.0, 45.0, 18.0), ("X1", 29.0, 45.0, 30.0), ("X0", 14.0, 15.0, 30.0)] {
        s.execute("parameters.change", &json!({"name": name, "value": value.to_string()})).unwrap_or_else(|e| panic!("{e}"));
        for (body, x) in [("OffFirst", first), ("OffSecond", second)] {
            on_its_rib(&s, body, x);
            assert!(doubtful(&s, body), "{name} = {value}: {body} could be the other rib's");
        }
    }
    let id = s.model.state().body("OffSecond").unwrap_or_else(|| panic!("no body")).feature;
    s.execute("timeline.edit", &json!({"feature": id, "set": {"faces": [[30, 9, 11]]}})).unwrap_or_else(|e| panic!("{e}"));
    let kept = s.doc.feature(id).map(|f| f.sheet_walls.clone()).unwrap_or_default();
    assert!(matches!(kept.as_slice(), [walls] if !walls.unsure), "the new pick keeps its walls: {kept:?}");
    for x in [17.0, 20.0, 32.0] {
        s.execute("parameters.change", &json!({"name": "X1", "value": x.to_string()})).unwrap_or_else(|e| panic!("{e}"));
        on_its_rib(&s, "OffSecond", x + 1.0);
        assert!(!doubtful(&s, "OffSecond"), "X1 = {x}: picked again, its walls tell");
    }
}

/// Two ribs of one size at x = `X0` and `X1`, `H0` and `H1` high, that trade places (14 and 29)
/// between the Midsurface and the Offsets of their sheets, `OffFirst` and `OffSecond`.
fn ribs_that_traded_places() -> Session {
    let rib = |x: &str, h: &str| json!({"corner": [x, 0, 4], "length": 2, "width": 30, "height": h, "operation": "join", "targets": ["P"]});
    design(&[
        ("parameters.add", json!({"name": "X0", "value": "14"})),
        ("parameters.add", json!({"name": "X1", "value": "29"})),
        ("parameters.add", json!({"name": "H0", "value": "12"})),
        ("parameters.add", json!({"name": "H1", "value": "12"})),
        ("solid.box", json!({"corner": [0, 0, 0], "length": 150, "width": 70, "height": 4, "body_name": "P"})),
        ("solid.box", rib("X0", "H0")),
        ("solid.box", rib("X1", "H1")),
        ("surface.midsurface", json!({"body": "P", "body_name": "Mid", "max_thickness": 7})),
        ("parameters.change", json!({"name": "X0", "value": "29"})),
        ("parameters.change", json!({"name": "X1", "value": "14"})),
        ("surface.offset", json!({"faces": [[30, 9, 11]], "distance": 5, "body_name": "OffFirst"})),
        ("surface.offset", json!({"faces": [[15, 9, 11]], "distance": 5, "body_name": "OffSecond"})),
    ])
}

/// #39192: two ribs in line, 20 and 24 long at x = 30 on a plate 110 x 60 x 3, have one halfway
/// plane, so the walls leave both. Moved to x = 36, the point moved with them is on its own only.
#[test]
fn offsets_of_a_midsurface_stay_on_ribs_in_line() {
    let rib = |y: f64, long: f64| json!({"corner": ["X", y, 3], "length": 2, "width": long, "height": 20, "operation": "join", "targets": ["P"]});
    let mut s = design(&[
        ("parameters.add", json!({"name": "X", "value": "30"})),
        ("solid.box", json!({"corner": [0, 0, 0], "length": 110, "width": 60, "height": 3, "body_name": "P"})),
        ("solid.box", rib(0.0, 20.0)),
        ("solid.box", rib(36.0, 24.0)),
        ("surface.midsurface", json!({"body": "P", "body_name": "Mid", "max_thickness": 7})),
        ("surface.offset", json!({"faces": [[31, 6, 8]], "distance": 5, "body_name": "Off20"})),
        ("surface.offset", json!({"faces": [[31, 53, 8]], "distance": 5, "body_name": "Off24"})),
        ("surface.offset", json!({"faces": [[89, 32, 1.5]], "distance": 5, "body_name": "OffPlate"})),
    ]);
    s.execute("parameters.change", &json!({"name": "X", "value": "36"})).unwrap_or_else(|e| panic!("{e}"));
    for (name, area) in [("Off20", 20.0 * 21.5), ("Off24", 24.0 * 21.5), ("OffPlate", 110.0 * 60.0)] {
        let state = s.model.state();
        let body = state.body(name).unwrap_or_else(|| panic!("no body {name}"));
        let got = solidcraft_kernel::measure(&body.body).unwrap_or_else(|e| panic!("{e}")).area;
        assert!((got - area).abs() < 1e-6 && !doubtful(&s, name), "{name} is {got} mm², not {area}");
    }
}

/// #39192: ribs in a U, 2 thick, from the edge of a plate 160 x 50 x 4 cut its sheet in two, at one
/// height and over one underside: 48 x 36.966 inside the U, the rest outside it, each up to the
/// middle of the ribs. Ribs 22 instead of 12 high change the order of the sheets. Only the upper
/// walls tell the two apart, so each Offset stays on its own part, with nothing in doubt, also in a
/// design saved without the walls.
#[test]
fn offsets_of_a_plate_that_ribs_part_in_two_stay_on_their_parts() {
    let rib = |corner: Value, length: f64, width: f64| json!({"corner": corner, "length": length, "width": width, "height": "H", "operation": "join", "targets": ["P"]});
    let made = design(&[
        ("parameters.add", json!({"name": "H", "value": "12"})),
        ("solid.box", json!({"corner": [0, 0, 0], "length": 160, "width": 50, "height": 4, "body_name": "P"})),
        ("solid.box", rib(json!([30, 0, 4]), 2.0, 37.966)),
        ("solid.box", rib(json!([78, 0, 4]), 2.0, 37.966)),
        ("solid.box", rib(json!([30, 35.966, 4]), 48.0, 2.0)),
        ("surface.midsurface", json!({"body": "P", "body_name": "Mid", "max_thickness": 7})),
        ("surface.offset", json!({"faces": [[141.7, 28.5, 2]], "distance": 5, "body_name": "Outside"})),
        ("surface.offset", json!({"faces": [[66.8, 12.2, 2]], "distance": 5, "body_name": "Inside"})),
    ]);
    let inside = 48.0 * 36.966;
    for mut s in [opened_without_sheet_walls(&made), made] {
        for high in ["12", "22", "9"] {
            s.execute("parameters.change", &json!({"name": "H", "value": high})).unwrap_or_else(|e| panic!("{e}"));
            for (name, area) in [("Inside", inside), ("Outside", 160.0 * 50.0 - inside)] {
                let state = s.model.state();
                let body = state.body(name).unwrap_or_else(|| panic!("no body {name}"));
                let got = solidcraft_kernel::measure(&body.body).unwrap_or_else(|e| panic!("{e}")).area;
                assert!((got - area).abs() < 1e-3, "H = {high}: {name} is {got} mm², not {area}");
                assert!(!doubtful(&s, name), "H = {high}: {name} is told by its upper wall");
            }
        }
    }
}

/// #39192: a wall cut shorter than the saved point is not the one picked there, though the two are
/// parallel. A plate 160 x 50 x 3 with a rib 2 thick along its edge x = 0 and one 40 long at
/// x = 30, both 12 high; an Offset by 5 of the first's sheet, picked 44 along it, past the other's
/// end. Both ribs 22 high, their sheets change places in the order: the Offset stays on the one at
/// the edge, 50 x 23.5.
#[test]
fn an_offset_of_a_midsurface_does_not_go_to_a_shorter_rib() {
    let mut s = design(&[
        ("parameters.add", json!({"name": "H", "value": "12"})),
        ("solid.box", json!({"corner": [0, 0, 0], "length": 160, "width": 50, "height": 3, "body_name": "P"})),
        ("solid.box", json!({"corner": [0, 0, 3], "length": 2, "width": 50, "height": "H", "operation": "join", "targets": ["P"]})),
        ("solid.box", json!({"corner": [30, 0, 3], "length": 2, "width": 40, "height": "H", "operation": "join", "targets": ["P"]})),
        ("surface.midsurface", json!({"body": "P", "body_name": "Mid", "max_thickness": 7})),
        ("surface.offset", json!({"faces": [[1, 44, 7.3]], "distance": 5, "body_name": "Off"})),
    ]);
    let off = |s: &Session| {
        let state = s.model.state();
        let body = state.body("Off").unwrap_or_else(|| panic!("no body Off"));
        body.body.face_centroid(0).unwrap_or_else(|e| panic!("{e}")).unwrap_or_else(|| panic!("no face"))
    };
    let (area, _) = off(&s);
    assert!((area - 50.0 * 13.5).abs() < 1e-6 && off_warning(&s, "Off").is_empty(), "as drawn: {area}");
    s.execute("parameters.change", &json!({"name": "H", "value": "22"})).unwrap_or_else(|e| panic!("{e}"));
    let (area, at) = off(&s);
    assert!((area - 50.0 * 23.5).abs() < 1e-6 && ((at.x - 1.0).abs() - 5.0).abs() < 1e-6, "{area} at {at:?}");
    assert!(!doubtful(&s, "Off"), "its walls tell");
}

/// #39192: `midsurface-swapped-offset-0.70.0.sc` is that plate with its rib cut from 40 to 30 long
/// by the 0.70.0 release CLI, which put the plate's Offset on the rib's sheet (30 x 22) and saved
/// it so, the pick still at its point on the plate. It opens as it was saved and says that the
/// Offset came out differently; rebuilt, the Offset is of the plate, 110 x 60.
#[test]
fn an_offset_0_70_0_saved_on_the_wrong_sheet_opens_as_saved_and_says_so() {
    let mut opened = open_saved("midsurface-swapped-offset-0.70.0.sc");
    let area = |s: &Session| {
        let state = s.model.state();
        let body = state.body("OffPlate").unwrap_or_else(|| panic!("no body OffPlate"));
        solidcraft_kernel::measure(&body.body).unwrap_or_else(|e| panic!("{e}")).area
    };
    assert!((area(&opened) - 30.0 * 22.0).abs() < 1e-6, "shown as saved: {}", area(&opened));
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("OffPlate"), "{said}");
    assert!((area(&opened) - 30.0 * 22.0).abs() < 1e-6, "kept as saved: {}", area(&opened));
    opened.execute("edit.undo", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    assert!((area(&opened) - 110.0 * 60.0).abs() < 1e-6, "rebuilt: {}", area(&opened));
}

/// #24285: a hopper, a 60 x 60 square drawn on z = 0 and extruded 30 up with its sides tapered 20
/// degrees outward, shelled 3 inward with its top open. Each wall's halfway plane stands
/// 1.5 / cos 20 in from its outer face, c + z tan 20 from the axis (c = 30 - 1.5 / cos 20); the
/// floor's is z = 1.5. Every wall meets its neighbours and the floor at a slant, and ends at the
/// rim z = 30, which is not square to it either. The floor's sheet (2 (c + 1.5 tan 20))^2, each
/// wall's the trapezium between the floor's line and the rim, 2 / cos 20 times the integral of
/// c + z tan 20 from 1.5 to 30. Before #24285 the joints were made but each wall stopped short of
/// the rim by 1.5 tan 20 up its slope.
#[test]
fn a_hopper_of_leaning_walls_closes_on_its_halfway_planes_and_its_rim() {
    let mut s = design(&[
        ("sketch.create", json!({"plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}, "name": "SB"})),
        ("sketch.line", json!({"points": [[-30, -30], [30, -30], [30, 30], [-30, 30], [-30, -30]]})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "SB", "distance": 30, "operation": "new", "body_name": "Part", "taper": 20})),
        ("solid.shell", json!({"faces": [[0, 0, 30]], "thickness": 3, "direction": "inside", "body": "Part"})),
    ]);
    let (tan, cos) = (20.0_f64.to_radians().det_tan(), 20.0_f64.to_radians().det_cos());
    let c = 30.0 - 1.5 / cos;
    let side = 2.0 * (c + 1.5 * tan);
    let floor = side * side;
    let wall = 2.0 / cos * (c * 28.5 + tan * (900.0 - 2.25) / 2.0);
    let want = floor + 4.0 * wall;
    let (area, warning) = midsurface_area(&mut s, "Part", json!({"include_review_pairs": true}));
    assert!((area - want).abs() < want * 1e-9, "{area} against {want}");
    assert!(!warning.contains("a joint") && !warning.contains("was not moved"), "{warning}");
}

/// The R2 corners of this ribbed floor contain ball patches that the exact ray can intersect.
/// The four opposite rib-face pairs, 3 mm apart, must remain high confidence, and the default
/// build must produce the floor and all four rib half-sheets despite those local patches.
#[test]
fn a_filleted_ribbed_floors_rib_pairs_build_despite_local_sphere_patches() {
    let mut s = Session::default();
    let script = json!({"commands": [
        {"command": "solid.box", "params": {"length": 100, "width": 100, "height": 4, "corner": [-50, -50, 0], "body_name": "Part"}},
        {"command": "solid.box", "params": {"length": 100, "width": 3, "height": 20, "corner": [-50, -1.5, 4], "body_name": "RibX"}},
        {"command": "solid.box", "params": {"length": 3, "width": 100, "height": 20, "corner": [-1.5, -50, 4], "body_name": "RibY"}},
        {"command": "solid.combine", "params": {"target": "Part", "tools": ["RibX", "RibY"], "operation": "join"}},
        {"command": "solid.fillet", "params": {"body": "Part", "radius": 2, "edges": [[1.5, 1.5, 14], [-1.5, 1.5, 14], [1.5, -1.5, 14], [-1.5, -1.5, 14], [25, 1.5, 4], [25, -1.5, 4], [-25, 1.5, 4], [-25, -1.5, 4], [1.5, 25, 4], [-1.5, 25, 4], [1.5, -25, 4], [-1.5, -25, 4]]}},
    ]});
    s.run_script(&script).unwrap_or_else(|e| panic!("{e}"));
    assert!(s.model.state().body("Part").is_some_and(|b| b.is_closed()));
    let analysis = s.execute("surface.midsurface_analyze", &json!({"body": "Part"})).unwrap_or_else(|e| panic!("{e}"));
    let pairs = analysis.get("pairs").and_then(Value::as_array).unwrap_or_else(|| panic!("{analysis}"));
    // The crossing splits each rib into two walls: four pairs, between x = +/-1.5 or
    // y = +/-1.5. The floor is 4 thick, so the 3 mm pairs identify just these rib walls.
    let ribs: Vec<&Value> = pairs.iter().filter(|p| p.get("thickness").and_then(Value::as_f64).is_some_and(|t| (t - 3.0).abs() < 1e-9)).collect();
    assert_eq!(ribs.len(), 4, "{analysis}");
    for rib in ribs {
        assert_eq!(rib.get("confidence").and_then(Value::as_str), Some("high"), "{analysis}");
    }
    // No pairs remain review in this reproduction (the four floor pairs are high too).
    // Ball patches 30..33 remain uncovered, not paired: they are neither planes nor
    // cylinders. The exact ray can intersect them; their presence must not stop the rib sheets.
    let built = s.execute("surface.midsurface", &json!({"body": "Part", "body_name": "Mid"})).unwrap_or_else(|e| panic!("{e}"));
    let bodies = built.get("created_bodies").and_then(Value::as_array).unwrap_or_else(|| panic!("{built}"));
    assert_eq!(bodies.len(), 1, "{built}");
    let name = bodies[0].as_str().unwrap_or_else(|| panic!("{built}"));
    assert!(s.model.state().body(name).is_some_and(|b| b.body.is_surface()), "{built}");
    let listed = s.execute("model.faces", &json!({"body": name})).unwrap_or_else(|e| panic!("{e}"));
    let faces = listed["faces"].as_array().unwrap_or_else(|| panic!("{listed}"));
    let component = |f: &Value, key: &str, axis: usize| f[key][axis].as_f64().unwrap_or_else(|| panic!("{listed}"));
    let on_plane = |f: &Value, axis: usize, offset: f64| {
        f["plane_normal"].is_array()
            && (component(f, "plane_normal", axis).abs() - 1.0).abs() < 1e-6
            && (component(f, "centroid", axis) - offset).abs() < 1e-6
    };
    let area = |f: &Value| f["area"].as_f64().unwrap_or_else(|| panic!("{listed}"));
    // The 4 mm floor gives z = 2; the 3 mm ribs give x = 0 and y = 0.
    // Outside half-width 1.5 + R2 = 3.5, four 46.5-square floor regions survive.
    // Each of the four rib halves contains a 46.5 x 18 rectangle (along 3.5..50,
    // z = 6..24), clear of both R2 blends. These are lower bounds, not fitted areas.
    let floor_area: f64 = faces.iter().filter(|f| on_plane(f, 2, 2.0)).map(area).sum();
    assert!(floor_area >= 4.0 * 46.5 * 46.5 - 1e-3, "{listed}");
    for (axis, along) in [(0, 1), (1, 0)] {
        for sign in [-1.0, 1.0] {
            let rib_area: f64 = faces.iter().filter(|f| on_plane(f, axis, 0.0) && sign * component(f, "centroid", along) > 0.0).map(area).sum();
            assert!(rib_area >= 46.5 * 18.0 - 1e-3, "missing rib half on axis {axis}, sign {sign}: {listed}");
        }
    }
}

/// A 100 x 60 x 4 plate with its corners rounded 2 mm and then its top edge 1 mm (#24333). The
/// rounds along the corners' arcs are blend faces, which the kernel's exact ray left untested
/// wherever it went: the plate's one pair was left for review, the suggested limit was 23.3 mm
/// and the default build refused. Bounded by their parameter nets, they are passed over where the
/// ray runs clear of them: the pair is `high`, the suggested limit is the wall's 4 mm and half
/// again, 6 mm, and the default build makes the mid-surface.
#[test]
fn a_plate_rounded_at_its_corners_and_then_along_its_top_edge_builds_by_default() {
    let sides = json!([[0, 0, 1.5], [100, 0, 1.5], [0, 60, 1.5], [100, 60, 1.5]]);
    let top = json!([[50, 0, 4], [50, 60, 4], [0, 30, 4], [100, 30, 4]]);
    let mut s = design(&[
        ("solid.box", json!({"length": 100, "width": 60, "height": 4, "body_name": "Plate"})),
        ("solid.fillet", json!({"body": "Plate", "radius": 2, "edges": sides})),
        ("solid.fillet", json!({"body": "Plate", "radius": 1, "edges": top})),
    ]);
    assert!(s.model.state().body("Plate").is_some_and(|b| b.is_closed()));
    let a = s.execute("surface.midsurface_analyze", &json!({"body": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
    let pairs = a.get("pairs").and_then(Value::as_array).unwrap_or_else(|| panic!("{a}"));
    assert_eq!(pairs.len(), 1, "{a}");
    assert_eq!(pairs[0].get("confidence").and_then(Value::as_str), Some("high"), "{a}");
    assert!(pairs[0].get("notes").and_then(Value::as_array).is_some_and(Vec::is_empty), "{a}");
    let limit = a.get("max_thickness").and_then(Value::as_f64).unwrap_or_else(|| panic!("{a}"));
    assert!((limit - 6.0).abs() < 1e-9, "{a}");
    let built = s.execute("surface.midsurface", &json!({"body": "Plate", "body_name": "Mid"})).unwrap_or_else(|e| panic!("{e}"));
    assert!(s.model.state().body("Mid").is_some(), "{built}");
}

/// #38546: `midsurface-rounded-rib-0.72.0.sc` was saved by the SolidCraft 0.72.0 release CLI from
/// the issue's script: a plate 100 x 60 x 4 and a rib 3 thick and 30 tall across it, the rib's two
/// far corners rounded by 5. 0.72.0 left the rib's sheet 2 mm short of the plate's: 6000 + 100 x 30
/// less the two rounds. It opens so; the rebuild says that the midsurface came out differently and
/// keeps it, and Undo shows the two joined, 100 x 2 more.
#[test]
fn a_rib_with_rounded_corners_saved_by_0_72_0_says_its_midsurface_came_out_differently() {
    let want = 9200.0 - 50.0 * (1.0 - std::f64::consts::FRAC_PI_4);
    let mut opened = open_saved("midsurface-rounded-rib-0.72.0.sc");
    let (area, warning) = saved_mid(&opened);
    assert!((area - (want - 200.0)).abs() < 1e-6 && warning.contains("curved outlines"), "shown as saved: {area}, {warning}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Mid"), "{said}");
    let (area, _) = saved_mid(&opened);
    assert!((area - (want - 200.0)).abs() < 1e-6, "kept as saved: {area}");
    opened.execute("edit.undo", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    let (area, warning) = saved_mid(&opened);
    assert!((area - want).abs() < 1e-6 && warning.is_empty(), "rebuilt: {area}, {warning}");
}

/// Issue #34068: a 100 x 100 x 4 floor with two 3 x 20 ribs and R2 root fillets along all four
/// rib-floor roots bridges the fillets to sharp T-joints, matching the sharp panel's 14,400 mm²
/// in 1 joined shell of 5 faces, recognising both end faces as covered rims, reporting the four
/// bridged fillet faces in `completeness.bridged` and the build warning, and keeping stored face
/// picks valid across rebuild.
#[test]
fn root_fillets_between_ribs_and_floor_bridge_to_sharp_t_joints() {
    let mut s = design(&[
        ("solid.box", json!({"length": 100, "width": 100, "height": 4, "center": [50, 50, 2], "body_name": "Panel"})),
        ("solid.box", json!({"length": 3, "width": 100, "height": 20, "center": [30, 50, 14], "operation": "join", "targets": ["Panel"]})),
        ("solid.box", json!({"length": 3, "width": 100, "height": 20, "center": [70, 50, 14], "operation": "join", "targets": ["Panel"]})),
        ("solid.fillet", json!({"body": "Panel", "radius": "2 mm", "edges": [[28.5, 50, 4], [31.5, 50, 4], [68.5, 50, 4], [71.5, 50, 4]]})),
    ]);
    let (pairs, a) = analysed(&mut s, "Panel", json!({}));
    assert_eq!(pairs.len(), 5, "{a}");
    assert!(pairs.iter().all(|p| p.get("confidence").and_then(Value::as_str) == Some("high")), "{a}");
    assert_eq!(leftovers_with(&a, "root_fillet"), 4, "{a}");
    assert_eq!(a.pointer("/completeness/bridged").and_then(Value::as_u64), Some(4), "{a}");
    assert_eq!(a.pointer("/completeness/uncovered").and_then(Value::as_array).map(Vec::len), Some(0), "{a}");
    let tees = joints_of(&a, "t");
    assert_eq!(tees.len(), 2, "{a}");

    let (area, warning) = midsurface_area(&mut s, "Panel", json!({}));
    assert!((area - 14400.0).abs() < 1e-3, "{area} against 14400.0");
    assert!(warning.contains("4 root fillet faces") && warning.contains("bridged"), "{warning}");
    let m = s.execute("inspect.measure", &json!({"bodies": ["Mid"]})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(m.pointer("/bodies/0/kernel/faces").and_then(Value::as_u64), Some(5), "{m}");
    assert_eq!(m.pointer("/bodies/0/kernel/shells").and_then(Value::as_u64), Some(1), "{m}");

    // Stored pair picks must lie on real B-rep faces so a full rebuild succeeds identically.
    let rebuilt = s.execute("timeline.compute_all", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(rebuilt.get("errors").and_then(Value::as_u64), Some(0), "{rebuilt}");
    s.refresh();
    let state = s.model.state();
    let mid = state.body("Mid").unwrap_or_else(|| panic!("no Mid after refresh"));
    let rebuilt_area = solidcraft_kernel::measure(&mid.body).unwrap_or_else(|e| panic!("{e}")).area;
    assert!((rebuilt_area - 14400.0).abs() < 1e-3, "{rebuilt_area}");
}

/// A semicircular notch at the far end of the horizontal leg gives its sheet a curved outline. Its
/// edge at the root lies between two straight ones and moves to the joint, so the two sheets meet:
/// 38 x 20 and 28 x 20 less half a disc of radius 3, and the root fillet counts as bridged in
/// `surface.midsurface_analyze` and in the build warning.
#[test]
fn root_fillet_is_bridged_when_a_leg_is_notched_at_its_far_end() {
    let mut s = design(&[
        ("solid.box", json!({"length": 40, "width": 4, "height": 20, "center": [20, 2, 10], "body_name": "Bracket"})),
        ("solid.box", json!({"length": 4, "width": 30, "height": 20, "center": [2, 15, 10], "operation": "join", "targets": ["Bracket"]})),
        ("solid.fillet", json!({"body": "Bracket", "radius": "2 mm", "edges": [[4, 4, 10]]})),
        ("solid.cylinder", json!({"radius": 3, "height": 6, "base": [40, -1, 10], "axis": [0, 1, 0], "operation": "cut", "targets": ["Bracket"]})),
    ]);
    let (pairs, a) = analysed(&mut s, "Bracket", json!({"max_thickness": "6 mm"}));
    assert_eq!(pairs.len(), 2, "{a}");
    assert_eq!(leftovers_with(&a, "root_fillet"), 1, "{a}");
    assert_eq!(a.pointer("/completeness/bridged").and_then(Value::as_u64), Some(1), "{a}");
    let (area, warning) = midsurface_area(&mut s, "Bracket", json!({"max_thickness": "6 mm"}));
    let want = 66.0 * 20.0 - 4.5 * std::f64::consts::PI;
    assert!((area - want).abs() < 1e-6, "{area} against {want}");
    assert!(warning.contains("were bridged to sharp wall joints"), "{warning}");
    assert!(!warning.contains("did not meet at a sharp joint"), "{warning}");
}

/// #38813: a 120 x 60 x 2 floor (y = -30 to 30) with a wall on it that is `t` thick in some lengths
/// and `2 t` in others, flush on one side at y = 1.65. The thin lengths' other face then lies exactly
/// on the thick ones' halfway plane, and the floor's sheet on that side stopped half a wall short of
/// one thin length's. It ends on y = 1.65 + t/2 beside a thin length and 1.65 + t beside a thick one,
/// at y = 30 opposite: with t = 3 and lengths of 36, 38.4 (thick) and 45.6, 120 x 26.85 less
/// 38.4 x 1.5 = 3164.4 mm², where it was 3096. Turned round, the part is mirrored in y = 0.
#[test]
fn a_floor_beside_a_wall_twice_as_thick_in_places_reaches_every_halfway_plane() {
    let issue: &[(f64, f64)] = &[(36.0, 1.0), (38.4, 2.0), (45.6, 1.0)];
    let twice: &[(f64, f64)] = &[(20.0, 1.0), (25.0, 2.0), (30.0, 1.0), (15.0, 2.0), (30.0, 1.0)];
    let thick_ends: &[(f64, f64)] = &[(40.0, 2.0), (30.0, 1.0), (50.0, 2.0)];
    for (lengths, turned) in [(issue, false), (issue, true), (twice, false), (thick_ends, false)] {
        let t = 3.0;
        let mut commands = vec![("solid.box", json!({"corner": [0, -30, 0], "length": 120, "width": 60, "height": 2, "body_name": "P"}))];
        let (mut x, mut expected) = (0.0, 0.0);
        for (length, times) in lengths {
            let y = if turned { -1.65 - t * times } else { 1.65 };
            let height = if *times > 1.0 { 51 } else { 31 };
            let wall = json!({"corner": [x, y, 2], "length": length, "width": t * times, "height": height, "operation": "join", "targets": ["P"]});
            commands.push(("solid.box", wall));
            x += length;
            expected += length * (30.0 - 1.65 - t * times / 2.0);
        }
        let mut s = design(&commands);
        let p = json!({"body": "P", "body_name": "Mid", "max_thickness": 7.5, "include_review_pairs": true, "stitch": false});
        let reply = s.execute("surface.midsurface", &p).unwrap_or_else(|e| panic!("{e}"));
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).filter(|n| n.starts_with("Mid")).collect();
        let mut floors = Vec::new();
        for name in &names {
            let listed = s.execute("model.faces", &json!({"body": name})).unwrap_or_else(|e| panic!("{e}"));
            for f in listed["faces"].as_array().unwrap_or_else(|| panic!("{listed}")) {
                let at = |key: &str, axis: usize| f[key][axis].as_f64().unwrap_or_else(|| panic!("{listed}"));
                if at("plane_normal", 2).abs() > 0.5 && (at("centroid", 1) > 0.0) != turned {
                    floors.push(f["area"].as_f64().unwrap_or_else(|| panic!("{listed}")));
                }
            }
        }
        let [floor] = floors.as_slice() else { panic!("{lengths:?}, turned {turned}: {floors:?} of {names:?}, {reply}") };
        assert!((floor - expected).abs() < 1e-6, "{lengths:?}, turned {turned}: {floor} against {expected}, {reply}");
    }
}

/// A floor whose edge beside one length of a wall (12.2 long, from x = 57.2) still stops 1.4625 mm
/// short says so, though its edge beside another length of the same thickness (from x = 13.3)
/// reached the line both are meant for. The wall is flush at y = 6.53; the lengths' halfway planes
/// give the floor 1963.4 mm² on the stepped side.
#[test]
fn a_floor_that_stops_short_beside_one_length_of_a_wall_says_so() {
    let mut commands = vec![("solid.box", json!({"corner": [0, -30, 0], "length": 91.4, "width": 60, "height": 2, "body_name": "P"}))];
    let (mut x, mut expected) = (0.0, 0.0);
    for (length, t) in [(13.3, 5.85), (17.0, 2.925), (26.9, 5.85), (12.2, 2.925), (22.0, 1.95)] {
        let wall = json!({"corner": [x, 6.53, 2], "length": length, "width": t, "height": 31, "operation": "join", "targets": ["P"]});
        commands.push(("solid.box", wall));
        x += length;
        expected += length * (30.0 - 6.53 - t / 2.0);
    }
    let mut s = design(&commands);
    let p = json!({"body": "P", "body_name": "Mid", "max_thickness": 7.5, "include_review_pairs": true, "stitch": false});
    let reply = s.execute("surface.midsurface", &p).unwrap_or_else(|e| panic!("{e}"));
    let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).filter(|n| n.starts_with("Mid")).collect();
    let mut floor = 0.0_f64;
    for name in &names {
        let listed = s.execute("model.faces", &json!({"body": name})).unwrap_or_else(|e| panic!("{e}"));
        for f in listed["faces"].as_array().unwrap_or_else(|| panic!("{listed}")) {
            if f["plane_normal"][2].as_f64().is_some_and(|z| z.abs() > 0.5) && f["centroid"][1].as_f64().is_some_and(|y| y > 6.53) {
                floor = f["area"].as_f64().unwrap_or_else(|| panic!("{listed}"));
            }
        }
    }
    // Once the floor reaches every halfway plane, it has nothing to say: then this test can go.
    assert!(floor < expected - 1.0, "{floor} against {expected}, {reply}");
    assert!(reply["warning"].as_str().is_some_and(|w| w.contains("was not made")), "{floor} against {expected}, {reply}");
}

/// A box from corner `[x, y, z]`, `[l, w, h]` along x, y and z, joined to the plate or cut from it.
type Block = ([f64; 3], [f64; 3]);

/// A plate from x = 0 and y = 0, 4 thick from z = 0, `plate` wide and deep, with `cuts` through
/// it, and the walls standing on it.
fn plate_with_walls(plate: [f64; 2], cuts: &[Block], walls: &[Block]) -> Session {
    let block = |(corner, [l, w, h]): &Block, operation: &str| {
        ("solid.box", json!({"corner": corner, "length": l, "width": w, "height": h, "operation": operation, "targets": ["Part"]}))
    };
    let mut commands = vec![("solid.box", json!({"corner": [0, 0, 0], "length": plate[0], "width": plate[1], "height": 4, "body_name": "Part"}))];
    commands.extend(cuts.iter().map(|b| block(b, "cut")));
    commands.extend(walls.iter().map(|b| block(b, "join")));
    design(&commands)
}

/// `Part`'s midsurface has area `want`, is one body sewn into one shell that passes the kernel's
/// check, and no joint is left unmade.
fn assert_joined_whole(s: &mut Session, what: &str, extra: Value, want: f64) {
    let warning = assert_one_shell(s, what, extra, want);
    assert!(!warning.contains("was not made") && !warning.contains("was not moved"), "{what}: {warning}");
}

/// `Part`'s midsurface has area `want` and is one body sewn into one shell that passes the kernel's
/// check. The build's warning.
fn assert_one_shell(s: &mut Session, what: &str, extra: Value, want: f64) -> String {
    let (area, warning) = midsurface_area(s, "Part", extra);
    assert!((area - want).abs() < want * 1e-9, "{what}: {area}, not {want}: {warning}");
    let state = s.model.state();
    let mids: Vec<_> = state.bodies.iter().filter(|b| b.name.starts_with("Mid")).collect();
    let [mid] = mids.as_slice() else { panic!("{what}: {} bodies", mids.len()) };
    assert_eq!(mid.body.shell_count(), 1, "{what}");
    assert_eq!(solidcraft_kernel::failing_check(&mid.body), Ok(solidcraft_kernel::Checked::Passed), "{what}");
    warning
}

/// A wall 4 thick whose underside is level with the plate's top (z = 4), 20 high, on y = 30: its
/// side there is one edge, longer than the one it shares with the plate, and stayed 2 above the
/// plate's sheet whole. The part over the plate goes down to z = 2 and the rest keeps its height:
/// the wall's sheet is its length by 20 and 2 more over the plate, whatever of it that is (past
/// both ends, past one, from the middle past one, over a slot 10 x 20 cut through the plate). So
/// with two walls crossing. With the plate cut away to y = 30 on the wall's far side for x > 50
/// and on its near side for x < 40, one of the wall's faces stands on the plate everywhere (both
/// from x = 40 to 50): 2 more all along. Under half the wall's thickness (a plate to y = 30) the
/// wall is on the plate's edge, and past it at both ends.
#[test]
fn a_wall_that_runs_past_its_plate_comes_down_to_the_plates_sheet() {
    let wall = |x0: f64, x1: f64| ([x0, 28.0, 4.0], [x1 - x0, 4.0, 20.0]);
    let across = ([28.0, -10.0, 4.0], [4.0, 110.0, 20.0]);
    let slot = ([40.0, 20.0, -1.0], [10.0, 20.0, 6.0]);
    let offset = [([50.0, -1.0, -1.0], [50.0, 31.0, 6.0]), ([-1.0, 30.0, -1.0], [41.0, 70.0, 6.0])];
    let square = [90.0, 90.0];
    let cases: [(&str, [f64; 2], &[Block], &[Block], f64); 7] = [
        ("past both ends", square, &[], &[wall(-10.0, 100.0)], 8_100.0 + 110.0 * 20.0 + 90.0 * 2.0),
        ("past one end", square, &[], &[wall(-10.0, 90.0)], 8_100.0 + 100.0 * 20.0 + 90.0 * 2.0),
        ("from the middle past one end", square, &[], &[wall(-10.0, 50.0)], 8_100.0 + 60.0 * 20.0 + 50.0 * 2.0),
        ("two crossing", square, &[], &[wall(-10.0, 100.0), across], 8_100.0 + 2.0 * (110.0 * 20.0 + 90.0 * 2.0)),
        ("over a slot", square, &[slot], &[wall(0.0, 90.0)], 7_900.0 + 90.0 * 20.0 + 80.0 * 2.0),
        ("the plate's halves apart", square, &offset, &[wall(0.0, 90.0)], 50.0 * 30.0 + 50.0 * 60.0 + 90.0 * 22.0),
        ("on the plate's edge", [90.0, 30.0], &[], &[wall(-10.0, 100.0)], 2_700.0 + 110.0 * 20.0 + 90.0 * 2.0),
    ];
    for (what, plate, cuts, walls, want) in cases {
        assert_joined_whole(&mut plate_with_walls(plate, cuts, walls), what, json!({}), want);
    }
    // The analysis lists the joint as the build makes it.
    let mut s = plate_with_walls(square, &[], &[wall(-10.0, 100.0)]);
    let analysis = s.execute("surface.midsurface_analyze", &json!({"body": "Part", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(joints_of(&analysis, "t").len(), 1, "{analysis}");
    assert!(joints_of(&analysis, "not_joined").is_empty(), "{analysis}");
}

/// A wall on x = 30 ending on the face of a lower one on y = 30 (14 high from z = 0, its sheet up
/// to z = 14): the taller wall's end is one edge, on the lower wall below z = 14 and free above
/// it. Its sheet runs to y = 30 below and stops at y = 28 above: 30 x 12 and 28 x the rest. The
/// lower wall's sheet is 90 x 12.
#[test]
fn a_taller_wall_ending_on_a_lower_one_reaches_its_sheet_as_high_as_that_goes() {
    for (height, above) in [(24.0, 10.0), (44.0, 30.0)] {
        let walls = [([0.0, 28.0, 0.0], [90.0, 4.0, 14.0]), ([28.0, 0.0, 0.0], [4.0, 28.0, height])];
        let want = 8_100.0 + 90.0 * 12.0 + 30.0 * 12.0 + 28.0 * above;
        let mut s = plate_with_walls([90.0, 90.0], &[], &walls);
        assert_joined_whole(&mut s, &format!("{height} high"), json!({"min_aspect": 3}), want);
    }
}

/// A slot through the 90 x 90 plate, 10 long from x = `x`, across the wall on y = 30.
const fn slot_at(x: f64) -> Block {
    ([x, 20.0, -1.0], [10.0, 20.0, 6.0])
}

/// A wall 4 thick and 20 high on y = 30, on the plate's top from x = `x0` to `x1`.
const fn wall_on(x0: f64, x1: f64) -> Block {
    ([x0, 28.0, 4.0], [x1 - x0, 4.0, 20.0])
}

/// `s` with `Part` turned `angle` degrees about `axis` through a point beside it.
fn turned(mut s: Session, axis: [i32; 3], angle: i32) -> Session {
    let turn = json!({"bodies": ["Part"], "axis": axis, "angle": format!("{angle} deg"), "origin": [3, -7, 11]});
    s.execute("solid.move", &turn).unwrap_or_else(|e| panic!("{e}"));
    s
}

/// Turns that leave no face of a part along an axis, or none but one.
const TURNS: [([i32; 3], i32); 5] = [([1, 2, 3], 37), ([0, 0, 1], 30), ([1, 0, 0], 90), ([3, -1, 2], 115), ([0, 1, 0], 20)];

/// A wall over a slot that stops on the plate: both sides of its foot go onto one line, where the
/// plate's outline then runs in from the plate's end to the slot and back out. The plate's sheet is
/// closed there and the slot is a hole in it: the plate less its slots, the wall's length by 20, and
/// 2 more over the plate. With the wall past the plate's end or level with it, two slots, a slot
/// open at the plate's side y = 0, and the wall ending inside the slot or at it; each as it is and turned.
/// Without a slot it is 9840, as before.
#[test]
fn a_wall_over_a_slot_that_stops_on_the_plate_leaves_the_slot_a_hole() {
    let open = ([40.0, -1.0, -1.0], [10.0, 41.0, 6.0]);
    let cases: [(&str, &[Block], Block, f64); 8] = [
        ("past the plate's end", &[slot_at(40.0)], wall_on(-10.0, 70.0), 7_900.0 + 80.0 * 20.0 + 60.0 * 2.0),
        ("level with the plate's end", &[slot_at(40.0)], wall_on(0.0, 70.0), 7_900.0 + 70.0 * 20.0 + 60.0 * 2.0),
        ("two slots", &[slot_at(20.0), slot_at(40.0)], wall_on(-10.0, 70.0), 7_700.0 + 80.0 * 20.0 + 50.0 * 2.0),
        ("three slots, past the other end", &[slot_at(20.0), slot_at(40.0), slot_at(62.0)], wall_on(15.0, 100.0), 7_500.0 + 85.0 * 20.0 + 45.0 * 2.0),
        ("a slot open at the plate's side", &[open], wall_on(-10.0, 70.0), 7_700.0 + 80.0 * 20.0 + 60.0 * 2.0),
        ("ending inside the slot", &[slot_at(40.0)], wall_on(-10.0, 45.0), 7_900.0 + 55.0 * 20.0 + 40.0 * 2.0),
        ("ending at the slot", &[slot_at(40.0)], wall_on(-10.0, 40.0), 7_900.0 + 50.0 * 20.0 + 40.0 * 2.0),
        ("no slot", &[], wall_on(-10.0, 70.0), 9_840.0),
    ];
    for (what, slots, wall, want) in cases {
        let part = || plate_with_walls([90.0, 90.0], slots, &[wall]);
        assert_joined_whole(&mut part(), what, json!({}), want);
        for (axis, angle) in TURNS {
            assert_joined_whole(&mut turned(part(), axis, angle), &format!("{what}, turned {angle} about {axis:?}"), json!({}), want);
        }
    }
}

/// With holes filled the slot under such a wall is filled too, as a hole beside it would be: the
/// plate whole, 200 more a slot, and the wall as before, over one, two and three slots, and ending
/// inside one. As it is and in every turn, those a sewing refused before among them. A slot open at
/// the plate's side is no hole.
#[test]
fn a_slot_under_a_wall_is_filled_with_the_other_holes() {
    let open = ([40.0, -1.0, -1.0], [10.0, 41.0, 6.0]);
    let cases: [(&str, &[Block], Block, f64); 5] = [
        ("one slot", &[slot_at(40.0)], wall_on(-10.0, 70.0), 8_100.0 + 80.0 * 20.0 + 60.0 * 2.0),
        ("two slots", &[slot_at(20.0), slot_at(40.0)], wall_on(-10.0, 70.0), 8_100.0 + 80.0 * 20.0 + 50.0 * 2.0),
        ("three slots", &[slot_at(20.0), slot_at(40.0), slot_at(62.0)], wall_on(15.0, 100.0), 8_100.0 + 85.0 * 20.0 + 45.0 * 2.0),
        ("ending inside the slot", &[slot_at(40.0)], wall_on(-10.0, 45.0), 8_100.0 + 55.0 * 20.0 + 40.0 * 2.0),
        ("a slot open at the plate's side", &[open], wall_on(-10.0, 70.0), 7_700.0 + 80.0 * 20.0 + 60.0 * 2.0),
    ];
    for (what, slots, wall, want) in cases {
        let part = || plate_with_walls([90.0, 90.0], slots, &[wall]);
        assert_joined_whole(&mut part(), what, json!({"carry_holes": false}), want);
        for (axis, angle) in TURNS.into_iter().chain(TURNS_REFUSED) {
            let what = format!("{what}, turned {angle} about {axis:?}");
            assert_joined_whole(&mut turned(part(), axis, angle), &what, json!({"carry_holes": false}), want);
        }
    }
}

/// The plate's sheet over a slot under a wall is one face with the slot a hole: two loops.
#[test]
fn a_slot_under_a_wall_that_stops_on_the_plate_is_a_loop_of_its_own() {
    let mut s = plate_with_walls([90.0, 90.0], &[slot_at(40.0)], &[wall_on(-10.0, 70.0)]);
    let (area, warning) = midsurface_area(&mut s, "Part", json!({}));
    assert!((area - 9_620.0).abs() < 1e-6, "{area}: {warning}");
    assert!(warning.contains("runs on under a wall that starts at its edge"), "{warning}");
    let state = s.model.state();
    let mid = state.body("Mid").unwrap();
    let mut loops: Vec<usize> = mid.body.try_record().unwrap().faces.iter().map(|f| f.loops.len()).collect();
    loops.sort_unstable();
    assert_eq!(loops, [1, 2]);
}

/// Turns in which the wall over two or three slots, over two plates in line or across another was
/// refused as long as all the sheets were sewn at once: how the part lies decides which two of the
/// three sheets on a line are joined first. Measured on 0.75.0 with walls on feet that bring them
/// down to the plate's sheet whole.
const TURNS_REFUSED: [([i32; 3], i32); 9] = [
    ([1, 1, 2], 35),
    ([0, 2, 2], 40),
    ([-1, -1, 1], 126),
    ([3, -2, -1], 45),
    ([2, -2, 2], 74),
    ([2, -1, 1], 48),
    ([-3, -1, 2], 45),
    ([-3, 2, -2], 129),
    ([1, -3, -1], 6),
];

/// `part` is joined whole with area `want`, as it is and in each of [`TURNS`] and [`TURNS_REFUSED`].
fn assert_joined_in_every_turn(part: impl Fn() -> Session, what: &str, want: f64) {
    assert_joined_whole(&mut part(), what, json!({"min_aspect": 3}), want);
    for (axis, angle) in TURNS.into_iter().chain(TURNS_REFUSED) {
        let what = format!("{what}, turned {angle} about {axis:?}");
        assert_joined_whole(&mut turned(part(), axis, angle), &what, json!({"min_aspect": 3}), want);
    }
}

/// A slot 8 x 20 across y = 30 from x = `x`, through a plate.
const fn narrow_slot_at(x: f64) -> Block {
    ([x, 20.0, -1.0], [8.0, 20.0, 5.0])
}

/// A wall over three slots in each of two plates in line, 0 to 90 and 110 to 200.
fn two_plates_under_a_wall() -> Session {
    let mut s =
        plate_with_walls([90.0, 90.0], &[12.0, 40.0, 62.0].map(narrow_slot_at), &[wall_on(-10.0, 210.0), ([110.0, 0.0, 0.0], [90.0, 90.0, 4.0])]);
    for (corner, [l, w, h]) in [122.0, 150.0, 172.0].map(narrow_slot_at) {
        let slot = json!({"corner": corner, "length": l, "width": w, "height": h, "operation": "cut", "targets": ["Part"]});
        s.execute("solid.box", &slot).unwrap_or_else(|e| panic!("{e}"));
    }
    s
}

/// Two walls across the plate, 30 and 14 high, the higher one over two slots on each side of the
/// other.
fn crossing_walls_over_slots() -> Session {
    let walls = [([-10.0, 28.0, 4.0], [110.0, 4.0, 30.0]), ([43.0, -10.0, 4.0], [4.0, 110.0, 14.0])];
    plate_with_walls([90.0, 90.0], &[8.0, 24.0, 58.0, 74.0].map(narrow_slot_at), &walls)
}

/// A wall past both ends of the plate, over one, two and three slots: the two halves of the plate's
/// sheet and the wall's end on one line in up to four pieces, and at every piece the halves are sewn to
/// each other. Sewn piece by piece in the order they come, the three could be joined two and two in
/// turn, which faces no one way, and the build was refused, for some turns of the part and not others.
#[test]
fn a_wall_over_slots_past_both_ends_is_sewn_the_same_way_at_every_piece() {
    let slots = [slot_at(40.0), slot_at(20.0), slot_at(62.0)];
    for (n, gone) in [(1, 1.0), (2, 2.0), (3, 3.0)] {
        let want = 8_100.0 - 200.0 * gone + 110.0 * 20.0 + (90.0 - 10.0 * gone) * 2.0;
        assert_joined_in_every_turn(|| plate_with_walls([90.0, 90.0], &slots[..n], &[wall_on(-10.0, 100.0)]), &format!("{n} slots"), want);
    }
}

/// On one line there can be more than one such pair of halves: two plates in line under one wall, and
/// a plate parted by a wall that crosses. Each pair is sewn first. The plates less their slots, the
/// walls as long and high as they are, and 2 more where they stand on the plate.
#[test]
fn every_plate_under_a_wall_over_slots_has_its_halves_sewn_first() {
    let want = 2.0 * 8_100.0 - 6.0 * 160.0 + 220.0 * 20.0 + 2.0 * (180.0 - 48.0);
    assert_joined_in_every_turn(two_plates_under_a_wall, "two plates in line", want);
    let want = 8_100.0 - 4.0 * 160.0 + 110.0 * 30.0 + 2.0 * (90.0 - 32.0) + 110.0 * 14.0 + 2.0 * 90.0;
    assert_joined_in_every_turn(crossing_walls_over_slots, "two walls crossing", want);
}

/// Slots cut through the plate and 2 up into the wall on it, after the wall is joined: the wall's
/// sheet loses 10 x 2 at each. Past both ends of the plate, and stopping on it.
#[test]
fn a_slot_through_the_plate_and_the_foot_of_its_wall_is_joined_beside_it() {
    let part = |xs: &[f64], x1: f64| {
        let mut s = plate_with_walls([90.0, 90.0], &[], &[wall_on(-10.0, x1)]);
        for x in xs {
            let slot = json!({"corner": [x, 20, -1], "length": 10, "width": 20, "height": 7, "operation": "cut", "targets": ["Part"]});
            s.execute("solid.box", &slot).unwrap_or_else(|e| panic!("{e}"));
        }
        s
    };
    assert_joined_in_every_turn(|| part(&[20.0, 40.0, 62.0], 100.0), "past both ends", 7_500.0 + 2_200.0 - 60.0 + 2.0 * 60.0);
    // 0.75.0 refused this one turned like this.
    assert_joined_whole(&mut turned(part(&[20.0, 40.0, 62.0], 100.0), [2, -3, -1], 31), "past both ends, turned", json!({}), 9_760.0);
    assert_joined_in_every_turn(|| part(&[40.0], 70.0), "stopping on the plate", 7_900.0 + 1_600.0 - 20.0 + 2.0 * 60.0);
}

/// Walls 4 thick and 24 high whose underside is level with the plate's (z = 0), not its top: past the
/// plate and over a slot each keeps its full height, and over the plate it goes down to the plate's
/// sheet at z = 2, 22 high. Past both ends over one slot and three, the foot is on the plate in two and
/// four pieces, each moved whole, and the plate's halves are sewn to each other at all of them; from
/// past one end over a slot and stopping on the plate, the slot stays a hole. Each in every turn.
#[test]
fn a_wall_level_with_the_plates_underside_is_sewn_at_every_piece_of_its_foot() {
    let wall = |x1: f64| ([-10.0, 28.0, 0.0], [x1 + 10.0, 4.0, 24.0]);
    let slots = [slot_at(40.0), slot_at(20.0), slot_at(62.0)];
    for (what, slots, x1, want) in [
        ("over a slot", &slots[..1], 100.0, 7_900.0 + 110.0 * 24.0 - 80.0 * 2.0),
        ("over three slots", &slots[..], 100.0, 7_500.0 + 110.0 * 24.0 - 60.0 * 2.0),
        ("stopping on the plate", &slots[..1], 70.0, 7_900.0 + 80.0 * 24.0 - 60.0 * 2.0),
    ] {
        assert_joined_in_every_turn(|| plate_with_walls([90.0, 90.0], slots, &[wall(x1)]), what, want);
    }
    // A slot 10 x 18 up to the wall's far face alone: the near half and the wall's foot run past it in
    // one piece, and the far half, which goes 2 further to the wall's halfway plane beside it, ends in two.
    let beside = ([40.0, 32.0, -1.0], [10.0, 18.0, 6.0]);
    let want = 90.0 * 30.0 + 90.0 * 60.0 - 10.0 * 20.0 + 110.0 * 24.0 - 90.0 * 2.0;
    assert_joined_in_every_turn(|| plate_with_walls([90.0, 90.0], &[beside], &[wall(100.0)]), "beside a slot", want);
}

/// A tab 3 thick hangs 20 down from part of the plate's end x = 0, its outer face one with that end, and
/// a wall on the plate's top crosses above it, past both ends. The plate's sheet starts at x = 1.5 along
/// the tab and at 0 beside it, and the wall steps down where the sheet under it starts, though the
/// plate's top runs to x = 0 all along: at 1.5 with the tab under the wall and past it on both sides, or
/// on one. With the tab up to the wall's near face alone, the sheet's near half starts at 1.5 and its far
/// half at 0: the wall comes down at 0, joined to the far half all along, and the near half is joined
/// from 1.5 on. The far half starts at y = 30 and the tab stops at y = 28: those two sheets do not meet,
/// though the tab stands on the underside both halves share, and the build says that and nothing else.
/// Each in a mirror (y to 90 - y) too, which changes the wall's faces about, and turned.
#[test]
fn a_wall_over_a_tab_under_the_plates_end_steps_down_where_the_sheet_under_it_starts() {
    // The faces of the plate's far half and of the tab, as it is and mirrored, where they do not meet.
    let apart = [([4, 8], [1, 5]), ([4, 9], [1, 7])];
    let cases: [(&str, [f64; 2], f64, f64, bool); 3] = [
        ("past the wall on both sides", [10.0, 50.0], 8_100.0 - 40.0 * 1.5, 1.5, true),
        ("past the wall on one side", [0.0, 50.0], 8_100.0 - 50.0 * 1.5, 1.5, true),
        // (the near half goes 2 further, to y = 30)
        ("up to the wall", [0.0, 28.0], 8_100.0 - 30.0 * 1.5, 0.0, false),
    ];
    for (what, [y0, y1], plate, start, all_meet) in cases {
        let want = plate + (y1 - y0) * 22.0 + 110.0 * 20.0 + (90.0 - start) * 2.0;
        for (mirrored, (far, hanging)) in [false, true].into_iter().zip(apart) {
            let (tab, wall) = if mirrored { (90.0 - y1, 58.0) } else { (y0, 28.0) };
            let walls = [([0.0, tab, -20.0], [3.0, y1 - y0, 20.0]), ([-10.0, wall, 4.0], [110.0, 4.0, 20.0])];
            let part = || plate_with_walls([90.0, 90.0], &[], &walls);
            let what = format!("{what}, mirrored {mirrored}");
            if all_meet {
                assert_joined_in_every_turn(part, &what, want);
                continue;
            }
            let note = format!(
                "Midsurface: the sheet of faces {far:?}: a joint with the sheet of faces {hanging:?} was not made: no edge of this sheet lies along it, so the two sheets may not meet"
            );
            assert_eq!(assert_one_shell(&mut part(), &what, json!({"min_aspect": 3}), want), note, "{what}");
            for (axis, angle) in TURNS.into_iter().chain(TURNS_REFUSED) {
                let what = format!("{what}, turned {angle} about {axis:?}");
                assert_eq!(assert_one_shell(&mut turned(part(), axis, angle), &what, json!({"min_aspect": 3}), want), note, "{what}");
            }
        }
    }
}

/// The plate's top runs on over a block 30 thick beside it, which has no sheet: a wall from x = 40 past
/// the block's end at 120 to 140 is on the plate's sheet up to that one's end at x = 60, and there it
/// steps back up: 60 x 90, 100 x 20, and 2 more over 20.
#[test]
fn a_wall_that_runs_from_a_plate_onto_a_block_steps_up_where_the_plates_sheet_ends() {
    let walls = [([60.0, 0.0, -26.0], [60.0, 90.0, 30.0]), ([40.0, 28.0, 4.0], [100.0, 4.0, 20.0])];
    let mut part = plate_with_walls([60.0, 90.0], &[], &walls);
    assert_joined_whole(&mut part, "onto a block", json!({}), 5_400.0 + 2_000.0 + 40.0);
    // With the corner under the plate rounded 1, its sheet ends where the round starts, at x = 59.
    let mut part = plate_with_walls([60.0, 90.0], &[], &walls);
    part.execute("solid.fillet", &json!({"edges": [[60, 45, 0]], "radius": 1, "body": "Part"})).unwrap_or_else(|e| panic!("{e}"));
    assert_joined_whole(&mut part, "onto a block, rounded", json!({}), 59.0 * 90.0 + 2_000.0 + 38.0);
}

/// A plate with one edge of its end x = 0 rounded 1 or chamfered 1, under it or on top: its two faces
/// share what lies from x = 1 on, so its sheet starts there, and a wall on it past that end steps down
/// square at x = 1, not along the chamfer. So does a wall that starts at x = -2. An end that runs from
/// (0, 0) to (45, 90), chamfered under it, is moved in by 1 across it, sqrt(1.25) along x.
#[test]
fn a_wall_past_a_plates_rounded_or_chamfered_end_steps_where_the_plates_sheet_ends() {
    for (command, size) in [("solid.fillet", "radius"), ("solid.chamfer", "distance")] {
        for z in [0, 4] {
            for start in [-10.0, -2.0] {
                let mut s = plate_with_walls([90.0, 90.0], &[], &[]);
                s.execute(command, &json!({"edges": [[0, 45, z]], size: 1, "body": "Part"})).unwrap_or_else(|e| panic!("{e}"));
                let wall =
                    json!({"corner": [start, 28, 4], "length": 100.0 - start, "width": 4, "height": 20, "operation": "join", "targets": ["Part"]});
                s.execute("solid.box", &wall).unwrap_or_else(|e| panic!("{e}"));
                let want = 89.0 * 90.0 + (100.0 - start) * 20.0 + 89.0 * 2.0;
                assert_joined_whole(&mut s, &format!("{command} at z = {z}, the wall from {start}"), json!({}), want);
            }
        }
    }
    let mut s = drawn_plate_with_a_wall(&json!("XY"), &json!([[0, 0], [90, 0], [90, 90], [45, 90]]), 4, 0.0);
    s.execute("solid.chamfer", &json!({"edges": [[22.5, 45, 0]], "distance": 1, "body": "Part"})).unwrap_or_else(|e| panic!("{e}"));
    let along = 1.25_f64.sqrt();
    assert_joined_whole(&mut s, "a slanted end", json!({}), 6_075.0 - 90.0 * along + 90.0 * 20.0 + (75.0 - along) * 2.0);
}

/// The taller wall of [`a_taller_wall_ending_on_a_lower_one_reaches_its_sheet_as_high_as_that_goes`],
/// 24 high, with the lower one's far top edge rounded 1: that one's sheet ends at z = 13, and the taller
/// wall's steps back there: 90 x 11, 30 x 11 and 28 x 11.
#[test]
fn a_taller_wall_steps_back_where_the_sheet_of_a_lower_rounded_one_ends() {
    let walls = [([0.0, 28.0, 0.0], [90.0, 4.0, 14.0]), ([28.0, 0.0, 0.0], [4.0, 28.0, 24.0])];
    let mut s = plate_with_walls([90.0, 90.0], &[], &walls);
    s.execute("solid.fillet", &json!({"edges": [[45, 32, 14]], "radius": 1, "body": "Part"})).unwrap_or_else(|e| panic!("{e}"));
    assert_joined_whole(&mut s, "a rounded far top edge", json!({"min_aspect": 3}), 8_100.0 + 90.0 * 11.0 + 30.0 * 11.0 + 28.0 * 11.0);
}

/// Such a wall that also lies on another along part of a side. Ending on the face x = 60 of a wall 14
/// high, its end goes 2 further, to x = 62, from z = 2 to 14: 10 x 24, 60 x 22 and 2 x 12, beside the
/// plate and 90 x 12. Its foot past the plate standing from x = -10 to -5 on a second plate, 2 thick
/// with its top at z = 0, goes 1 down there, to that one's sheet (25 x 90), and stays at z = 0 for the 5
/// between the two: 110 x 24 less 90 x 2 and 5 x 1 more. Along the plate's side y = 0, its outer face one
/// with the plate's, the plate's sheet ends on its halfway plane y = 2. And with both faces drafted, 4.8
/// thick at the bottom and 3.2 at the top: its halfway plane is still y = 30.
#[test]
fn a_wall_level_with_the_plates_underside_steps_onto_the_others_it_meets() {
    let square = [90.0, 90.0];
    let past = ([-10.0, 28.0, 0.0], [110.0, 4.0, 24.0]);
    let cases: [(&str, &[Block], f64); 3] = [
        (
            "ending on a lower wall",
            &[([60.0, 0.0, 0.0], [4.0, 90.0, 14.0]), ([-10.0, 28.0, 0.0], [70.0, 4.0, 24.0])],
            8_100.0 + 90.0 * 12.0 + 10.0 * 24.0 + 60.0 * 22.0 + 2.0 * 12.0,
        ),
        ("on a lower plate", &[past, ([-30.0, 0.0, -2.0], [25.0, 90.0, 2.0])], 8_100.0 + 25.0 * 90.0 + 110.0 * 24.0 - 90.0 * 2.0 + 5.0),
        ("along the plate's side", &[([-10.0, 0.0, 0.0], [110.0, 4.0, 24.0])], 90.0 * 88.0 + 110.0 * 24.0 - 90.0 * 2.0),
    ];
    for (what, walls, want) in cases {
        assert_joined_whole(&mut plate_with_walls(square, &[], walls), what, json!({"min_aspect": 3}), want);
    }
    let side = json!({"origin": [-10, 0, 0], "x_dir": [0, 1, 0], "y_dir": [0, 0, 1]});
    let mut drafted = design(&[
        ("solid.box", json!({"corner": [0, 0, 0], "length": 90, "width": 90, "height": 4, "body_name": "Part"})),
        ("sketch.create", json!({"name": "SWall", "plane": side})),
        ("sketch.line", json!({"points": [[27.6, 0], [32.4, 0], [31.6, 24], [28.4, 24]], "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "SWall", "distance": 110, "operation": "new", "body_name": "Wall"})),
        ("solid.combine", json!({"target": "Part", "tools": ["Wall"], "operation": "join"})),
    ]);
    assert_joined_whole(&mut drafted, "drafted", json!({}), 8_100.0 + 110.0 * 24.0 - 90.0 * 2.0);
}

/// The middles of the open edges of `Mid` that lie on another open one, each once, along x, then y, then
/// z, and the length of them all.
fn doubled(s: &Session) -> (Vec<Vec3>, f64) {
    let (ends, _) = sheet_ends(s, "Mid");
    let on = |a: &[Vec3], b: &[Vec3]| a[4].dist(b[4]) < 1e-6 && a[0].dist(b[0]).min(a[0].dist(b[8])) < 1e-6;
    let mut found: Vec<&Vec<Vec3>> = ends.iter().enumerate().filter(|(i, e)| ends[..*i].iter().any(|o| on(e, o))).map(|(_, e)| e).collect();
    let key = |v: Vec3| [v.x, v.y, v.z].map(|x| (x * 1e4).round());
    found.sort_by(|a, b| key(a[4]).partial_cmp(&key(b[4])).unwrap());
    (found.iter().map(|e| e[4]).collect(), found.iter().map(|e| e[0].dist(e[8])).sum())
}

/// `part` as [`assert_joined_whole`] has it, its sheets facing one way or not, and one joint made in part:
/// the wall's sheet and the plate's lie on one line at a slot on either side of the wall, and are sewn at
/// those on one side, the longer in all; at the others, `open` long, they lie on each other.
fn assert_joined_on_one_side(part: impl Fn() -> Session, what: &str, want: f64, open: f64) {
    for one_way in [true, false] {
        let extra = json!({"min_aspect": 3, "faces_one_way": one_way});
        let mut s = part();
        let (_, warning) = midsurface_area(&mut s, "Part", extra.clone());
        assert_eq!(warning.matches("was made in part").count(), 1, "{what}, one way {one_way}: {warning}");
        let (_, length) = doubled(&s);
        assert!((length - open).abs() < 1e-6, "{what}, one way {one_way}: {length} open, not {open}");
        assert_joined_whole(&mut part(), &format!("{what}, one way {one_way}"), extra, want);
    }
}

/// Slots through the 90 x 90 plate that end under the middle of the wall on it, on y = `y`, 4 thick, 20
/// high: some reach there from the near side and some from the far one. Half the wall's foot is on the
/// plate everywhere, so the sheet is the plate less its slots, the wall's length by 20 and 2 more along
/// the plate. The wall ends on the plate's sheet with one half of it alone at each slot, and joined to
/// the near half at some and to the far half at others, the sheets would turn over: the build was
/// refused. It's joined to the plate on one side, the one with more slot in all, and says so. Past both ends of the plate, where the
/// plate's sheet is in two halves, stopping on it, where it is one with holes, and with a slot at either
/// end, where the halves meet in one piece; each as it is and turned.
#[test]
fn a_wall_with_slots_to_its_middle_from_both_sides_is_joined_to_the_plate_on_one() {
    // A slot to y = `y` from the near side (`deep` below 0) or the far one.
    let slot = |x: f64, long: f64, y: f64, deep: f64| -> Block { ([x, y + f64::min(deep, 0.0), -1.0], [long, f64::abs(deep), 6.0]) };
    let wall = |x0: f64, x1: f64, y: f64| -> Block { ([x0, y - 2.0, 4.0], [x1 - x0, 4.0, 20.0]) };
    let cases: [(&str, Vec<Block>, Block, f64, f64); 5] = [
        ("stopping on the plate", vec![slot(21.0, 9.0, 28.0, -13.0), slot(8.0, 6.0, 28.0, 13.0)], wall(-10.0, 87.0, 28.0), 9_919.0 + 100.0, 6.0),
        (
            "past both ends",
            vec![slot(34.0, 9.0, 57.0, -13.0), slot(21.0, 9.0, 57.0, 13.0), slot(47.0, 7.0, 57.0, 13.0)],
            wall(-10.0, 95.0, 57.0),
            8_100.0 - 25.0 * 13.0 + 105.0 * 20.0 + 90.0 * 2.0,
            9.0,
        ),
        (
            "two on one side",
            vec![slot(8.0, 4.0, 55.0, -13.0), slot(21.0, 7.0, 55.0, -13.0), slot(73.0, 8.0, 55.0, 13.0)],
            wall(-1.0, 87.0, 55.0),
            8_100.0 - 19.0 * 13.0 + 88.0 * 20.0 + 87.0 * 2.0,
            8.0,
        ),
        (
            "a slot at either end",
            vec![slot(-1.0, 11.0, 30.0, -10.0), slot(80.0, 11.0, 30.0, 10.0)],
            wall(-10.0, 100.0, 30.0),
            8_100.0 - 200.0 + 110.0 * 20.0 + 90.0 * 2.0,
            10.0,
        ),
        (
            "three on each side",
            (0..6).map(|i| slot(5.0 + 14.0 * f64::from(i), 6.0, 45.0, if i % 2 == 0 { -10.0 } else { 10.0 })).collect(),
            wall(-10.0, 100.0, 45.0),
            8_100.0 - 360.0 + 110.0 * 20.0 + 90.0 * 2.0,
            18.0,
        ),
    ];
    for (what, slots, wall, want, open) in cases {
        let part = || plate_with_walls([90.0, 90.0], &slots, &[wall]);
        assert_joined_on_one_side(part, what, want, open);
        for (axis, angle) in TURNS.into_iter().chain(TURNS_REFUSED) {
            assert_joined_on_one_side(|| turned(part(), axis, angle), &format!("{what}, turned {angle} about {axis:?}"), want, open);
        }
        // Seen in a mirror (x to 90 - x, then y to 90 - y), and turned upside down.
        let across = |k: usize| {
            move |(corner, size): &Block| -> Block { (std::array::from_fn(|i| if i == k { 90.0 - corner[i] - size[i] } else { corner[i] }), *size) }
        };
        for k in [0, 1] {
            let slots: Vec<Block> = slots.iter().map(across(k)).collect();
            assert_joined_on_one_side(|| plate_with_walls([90.0, 90.0], &slots, &[across(k)(&wall)]), &format!("{what}, mirrored {k}"), want, open);
        }
        assert_joined_on_one_side(|| turned(part(), [1, 0, 0], 180), &format!("{what}, upside down"), want, open);
        // The faces in other orders (the slots cut the other way round, the wall standing before them) and
        // the walls picked in both: the same places stay open.
        let mut s = part();
        midsurface_area(&mut s, "Part", json!({"min_aspect": 3}));
        let (places, _) = doubled(&s);
        let slots_back: Vec<Block> = slots.iter().rev().copied().collect();
        let wall_first = || {
            let mut s = plate_with_walls([90.0, 90.0], &[], &[wall]);
            for (corner, [l, w, _]) in &slots {
                let slot = json!({"corner": corner, "length": l, "width": w, "height": 5, "operation": "cut", "targets": ["Part"]});
                s.execute("solid.box", &slot).unwrap_or_else(|e| panic!("{e}"));
            }
            s
        };
        for (order, made) in
            [&part as &dyn Fn() -> Session, &|| plate_with_walls([90.0, 90.0], &slots_back, &[wall]), &wall_first].into_iter().enumerate()
        {
            let analysis = made()
                .execute("surface.midsurface_analyze", &json!({"body": "Part", "max_thickness": "5 mm", "min_aspect": 3}))
                .unwrap_or_else(|e| panic!("{e}"));
            let pairs = analysis.get("pairs").and_then(Value::as_array).cloned().unwrap_or_default();
            let sure = |p: &&Value| p.get("thickness").and_then(Value::as_f64).is_some_and(|t| (t - 4.0).abs() < 1e-9);
            let mut points: Vec<Value> = pairs.iter().filter(sure).filter_map(|p| p.get("points").cloned()).collect();
            // The wall and the plate, or the plate's two halves.
            assert!(matches!(points.len(), 2 | 3), "{what}: {analysis}");
            let picked = points.clone();
            points.reverse();
            for extra in [json!({"min_aspect": 3}), json!({"min_aspect": 3, "pairs": picked}), json!({"min_aspect": 3, "pairs": points})] {
                let mut s = made();
                let (area, warning) = midsurface_area(&mut s, "Part", extra.clone());
                let (now, length) = doubled(&s);
                assert!((area - want).abs() < 1e-6 && (length - open).abs() < 1e-6, "{what}, order {order}, {extra}: {area}, {length} open");
                assert!(
                    now.len() == places.len() && now.iter().zip(&places).all(|(a, b)| a.dist(*b) < 1e-6),
                    "{what}, order {order}, {extra}: {now:?}, not {places:?}"
                );
                assert_eq!(warning.matches("was made in part").count(), 1, "{what}, order {order}, {extra}: {warning}");
            }
        }
        // All the slots from one side: joined at each of them.
        let near: Vec<Block> = slots.iter().copied().filter(|([_, y, _], _)| *y < wall.0[1]).collect();
        let gone: f64 = slots.iter().filter(|b| !near.contains(b)).map(|(_, [l, w, _])| if *l > 10.0 { (l - 1.0) * w } else { l * w }).sum();
        let mut s = plate_with_walls([90.0, 90.0], &near, &[wall]);
        let (area, warning) = midsurface_area(&mut s, "Part", json!({"min_aspect": 3}));
        assert!((area - want - gone).abs() < 1e-6 && !warning.contains("was made in part"), "{what}: {area}: {warning}");
    }
}

/// Two parts of a comparison of slotted plates that were refused, as they came: a wall 4 thick and 20
/// high from x = -11 to 86 on y = 28 over slots 5 x 13 up to it and 8 x 13 from it, and one from
/// x = -14 to 87 on y = 45 over two up to it, 6 and 7 x 13, and one from it, 7 x 13, each turned.
#[test]
fn two_turned_plates_with_slots_to_the_middle_of_a_wall_are_built() {
    type Part = (Vec<Block>, Block, (Value, i32, Value), f64, f64);
    let parts: [Part; 2] = [
        (
            vec![([8.0, 15.0, -1.0], [5.0, 13.0, 6.0]), ([21.0, 28.0, -1.0], [8.0, 13.0, 6.0])],
            ([-11.0, 26.0, 4.0], [97.0, 4.0, 20.0]),
            (json!([3, -3, -1]), 153, json!([-14, 25, 46])),
            8_100.0 - 65.0 - 104.0 + 1_940.0 + 172.0,
            5.0,
        ),
        (
            vec![([8.0, 32.0, -1.0], [6.0, 13.0, 6.0]), ([47.0, 32.0, -1.0], [7.0, 13.0, 6.0]), ([73.0, 45.0, -1.0], [7.0, 13.0, 6.0])],
            ([-14.0, 43.0, 4.0], [101.0, 4.0, 20.0]),
            (json!([2, 3, 2]), 176, json!([16, 38, 16])),
            8_100.0 - 78.0 - 91.0 - 91.0 + 2_020.0 + 174.0,
            7.0,
        ),
    ];
    for (i, (slots, wall, (axis, angle, origin), want, open)) in parts.into_iter().enumerate() {
        let part = || {
            let mut s = plate_with_walls([90.0, 90.0], &slots, &[wall]);
            s.execute("solid.move", &json!({"bodies": ["Part"], "axis": axis, "angle": angle, "origin": origin})).unwrap_or_else(|e| panic!("{e}"));
            s
        };
        assert_joined_on_one_side(part, &format!("part {i}"), want, open);
    }
}

/// A saved design picks a sheet by its number, and the two halves of a plate lie between the same
/// two walls, so the number tells them apart. The sheets come in the order 0.75.0 numbered them in,
/// though the wall was not sewn to the plate there: a point on each, in the order of the numbers its
/// release CLI saved for a pick there.
#[test]
fn the_sheets_beside_a_wall_over_slots_keep_the_numbers_0_75_0_gave_them() {
    let three = || plate_with_walls([90.0, 90.0], &[slot_at(20.0), slot_at(40.0), slot_at(62.0)], &[wall_on(-10.0, 100.0)]);
    let (near, far) = ([5.0, 5.0, 2.0], [5.0, 80.0, 2.0]);
    let cases: [(&str, Session, Vec<[f64; 3]>); 3] = [
        ("three slots", three(), vec![near, far, [5.0, 30.0, 15.0]]),
        ("two plates", two_plates_under_a_wall(), vec![near, far, [100.0, 30.0, 15.0], [195.0, 5.0, 2.0], [195.0, 80.0, 2.0]]),
        (
            "two walls crossing",
            crossing_walls_over_slots(),
            vec![[85.0, 5.0, 2.0], near, far, [85.0, 80.0, 2.0], [45.0, 5.0, 10.0], [45.0, 85.0, 10.0], [5.0, 30.0, 25.0]],
        ),
    ];
    for (what, mut s, points) in cases {
        let (_, warning) = midsurface_area(&mut s, "Part", json!({"min_aspect": 3, "faces_one_way": false}));
        let state = s.model.state();
        let mid = state.body("Mid").unwrap_or_else(|| panic!("{what}: no midsurface: {warning}"));
        assert_eq!(mid.body.face_count(), points.len(), "{what}");
        let numbers: Vec<Option<usize>> = points
            .iter()
            .map(|[x, y, z]| {
                let p = Vec3::new(*x, *y, *z);
                (0..points.len()).find(|f| mid.body.point_lies_on_face(*f, p, 1e-6).is_ok_and(|on| on.is_some()))
            })
            .collect();
        assert_eq!(numbers, (0..points.len()).map(Some).collect::<Vec<_>>(), "{what}");
    }
}

/// `midsurface-wall-over-slots-offsets-0.75.0.sc` was saved by the SolidCraft 0.75.0 release CLI:
/// [`two_plates_under_a_wall`], its midsurface (19640, the wall not joined) and an Offset by 5 of
/// each sheet. Rebuilt it is 19904, and each Offset is still of the sheet it was drawn on: a near
/// half 90 x 30 less three times 8 x 10, a far half 90 x 60 less the same, and the wall
/// 220 x 20 and 2 more over 132.
#[test]
fn offsets_saved_by_0_75_0_stay_on_their_halves_of_the_plate() {
    let mut opened = open_saved("midsurface-wall-over-slots-offsets-0.75.0.sc");
    let shown = |s: &Session, when: &str, mid: f64, wall: f64| {
        let (area, warning) = saved_mid(s);
        assert!((area - mid).abs() < 1e-6, "{when}: {area}: {warning}");
        for (name, area, right, far) in
            [("near1", 2_460.0, false, false), ("far1", 5_160.0, false, true), ("near2", 2_460.0, true, false), ("far2", 5_160.0, true, true)]
        {
            let state = s.model.state();
            let off = state.body(&format!("Off-{name}")).unwrap_or_else(|| panic!("{when}: no body {name}"));
            let (got, at) = off.body.face_centroid(0).unwrap_or_else(|e| panic!("{e}")).unwrap_or_else(|| panic!("no face"));
            assert!((got - area).abs() < 1e-6, "{when}: {name} is {got} mm²");
            assert!((at.x > 100.0) == right && (at.y > 30.0) == far && ((at.z - 2.0).abs() - 5.0).abs() < 1e-6, "{when}: {name} is at {at:?}");
        }
        let state = s.model.state();
        let off = state.body("Off-wall").unwrap_or_else(|| panic!("{when}: no body of the wall"));
        let (got, _) = off.body.face_centroid(0).unwrap_or_else(|e| panic!("{e}")).unwrap_or_else(|| panic!("no face"));
        assert!((got - wall).abs() < 1e-6, "{when}: the wall's is {got} mm²");
    };
    shown(&opened, "opened", 19_640.0, 4_400.0);
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Mid"), "{said}");
    opened.execute("edit.undo", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    shown(&opened, "rebuilt", 19_904.0, 4_664.0);
}

/// The step from the plate's sheet up to the rest of the wall runs along the plate's own end
/// there, whatever its angle, so the two sheets end together. A plate whose end runs from (0, 0)
/// to (45, 90) meets the wall's halfway plane y = 30 at x = 15: the wall from x = 0 to 90 is on it
/// for 75. One whose end leans in from x = 0 at its bottom to 4 at its top has its sheet from
/// x = 2 on, and the step leans with it: 86 long at z = 4 and 88 at z = 2.
#[test]
fn a_wall_steps_along_the_plates_own_end() {
    let slanted = (json!("XY"), json!([[0, 0], [90, 0], [90, 90], [45, 90]]), 4, 0.0, 6_075.0 + 90.0 * 20.0 + 75.0 * 2.0);
    let side = json!({"origin": [0, 90, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]});
    let bevelled = (side, json!([[0, 0], [90, 0], [90, 4], [4, 4]]), 90, -10.0, 88.0 * 90.0 + 100.0 * 20.0 + (86.0 + 88.0) / 2.0 * 2.0);
    for (plane, points, distance, from, want) in [slanted, bevelled] {
        let mut s = drawn_plate_with_a_wall(&plane, &points, distance, from);
        assert_joined_whole(&mut s, &points.to_string(), json!({}), want);
    }
}

/// A plate extruded `distance` from the outline through `points` on `plane`, its top at z = 4, and
/// a wall 4 thick on y = 30, 20 high from there, from x = `from` to 90.
fn drawn_plate_with_a_wall(plane: &Value, points: &Value, distance: i32, from: f64) -> Session {
    let wall = json!({"corner": [from, 28, 4], "length": 90.0 - from, "width": 4, "height": 20, "operation": "join", "targets": ["Part"]});
    design(&[
        ("sketch.create", json!({"name": "SPlate", "plane": plane})),
        ("sketch.line", json!({"points": points, "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": "SPlate", "distance": distance, "operation": "new", "body_name": "Part"})),
        ("solid.box", wall),
    ])
}

/// A plate 4 thick and 90 deep, flat for 90 from x = 0 and bent down by `bend` degrees there, 60
/// long down the slope (both along its top), and a wall on the flat part from x = -10 to 90.
fn bent_plate_with_a_wall(bend: f64) -> Session {
    let bend = bend.to_radians();
    let (sin, cos, inner) = (bend.det_sin(), bend.det_cos(), 4.0 * (bend / 2.0).det_tan());
    let (x, z) = (-60.0 * cos, 4.0 - 60.0 * sin);
    let points = json!([[90, 4], [0, 4], [x, z], [x + 4.0 * sin, z - 4.0 * cos], [inner, 0], [90, 0]]);
    drawn_plate_with_a_wall(&json!({"origin": [0, 90, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}), &points, 90, -10.0)
}

/// Where the plate bends down under the wall, its flat sheet ends where the two halfway planes
/// meet, at x = m = 2 tan(bend / 2), and the wall's sheet steps down square to the plate there: at
/// every bend the flat sheet is 90 (90 - m), the sloping one 90 (60 - m) and the wall's 100 x 20
/// and 2 (90 - m). At 10 degrees that is 15648.154.
#[test]
fn a_wall_past_a_bend_steps_down_where_the_flat_sheet_ends() {
    for bend in [10.0_f64, 5.0, 1.0] {
        let m = 2.0 * (bend.to_radians() / 2.0).det_tan();
        let want = 90.0 * (90.0 - m) + 90.0 * (60.0 - m) + 2_000.0 + 2.0 * (90.0 - m);
        assert_joined_whole(&mut bent_plate_with_a_wall(bend), &format!("bent by {bend}"), json!({}), want);
    }
}

/// A plate bent by less than the angular tolerance has no line its two sheets meet in, so nothing
/// says where the wall's sheet should step: its side stays whole, and the warning gives that
/// reason. The plate's sheets are what their faces share, 90 x (90 - 2 m) and 90 x (60 - 2 m).
#[test]
fn a_wall_past_a_very_slight_bend_is_left_whole_and_says_why() {
    let m = 2.0 * (0.3_f64.to_radians() / 2.0).det_tan();
    let (area, warning) = midsurface_area(&mut bent_plate_with_a_wall(0.3), "Part", json!({}));
    let want = 90.0 * (150.0 - 4.0 * m) + 2_000.0;
    assert!((area - want).abs() < 1e-6, "{area}, not {want}: {warning}");
    assert!(warning.contains("so slight an angle to it"), "{warning}");
}

/// The face a wall stands on can run on past the sheet of the pair it is in, and then there is no
/// sheet for the wall to come down to: its side stays whole and both sheets say the joint was not
/// made. A block 30 thick with a pocket 40 x 70 under a skin 4 thick, the wall 50 long on it, away
/// from the pocket and past the block's end: 40 x 70 + 50 x 20. A plate 60 x 90 flush with a block
/// beside it, the wall 70 long on the block and past it: 60 x 90 + 70 x 20.
#[test]
fn a_wall_on_a_face_with_no_sheet_under_it_stays_as_high_as_it_was() {
    let block = |corner: [f64; 3], [l, w, h]: [f64; 3], operation: &str| {
        ("solid.box", json!({"corner": corner, "length": l, "width": w, "height": h, "operation": operation, "targets": ["Part"]}))
    };
    let first = |l: f64, h: f64| ("solid.box", json!({"corner": [0, 0, 0], "length": l, "width": 90, "height": h, "body_name": "Part"}));
    let pocketed = [first(90.0, 30.0), block([10.0, 10.0, -1.0], [40.0, 70.0, 27.0], "cut"), block([60.0, 40.0, 30.0], [50.0, 4.0, 20.0], "join")];
    let beside = [first(60.0, 4.0), block([60.0, 0.0, -26.0], [60.0, 90.0, 30.0], "join"), block([70.0, 28.0, 4.0], [70.0, 4.0, 20.0], "join")];
    for (what, commands, want) in [("over a pocket", pocketed, 3_800.0), ("beside a block", beside, 6_800.0)] {
        let (area, warning) = midsurface_area(&mut design(&commands), "Part", json!({}));
        assert!((area - want).abs() < 1e-6, "{what}: {area}, not {want}: {warning}");
        assert_eq!(warning.matches("was not made").count(), 2, "{what}: {warning}");
    }
}

/// With two of the plate's corners rounded (radius 10), the wall past the plate's straight end comes
/// down to its sheet as it does without them: the plate without the rounds' corners, and the wall
/// 100 x 20 and 90 x 2.
#[test]
fn a_wall_past_a_plate_with_rounded_corners_comes_down_to_it() {
    let mut s = plate_with_walls([90.0, 90.0], &[], &[]);
    round_off(&mut s, &[[90.0, 90.0, 2.0], [90.0, 0.0, 2.0]], 10.0);
    join_block(&mut s, wall_on(-10.0, 90.0));
    assert_joined_whole(&mut s, "two corners rounded", json!({}), 8_100.0 - 2.0 * cut_off(10.0) + 2_180.0);
}

/// `edges` of `Part`, each picked by a point on it, rounded with `radius`.
fn round_off(s: &mut Session, edges: &[[f64; 3]], radius: f64) {
    s.execute("solid.fillet", &json!({"edges": edges, "radius": radius, "body": "Part"})).unwrap_or_else(|e| panic!("{e}"));
}

/// What rounding one square corner with `radius` takes off a sheet: the square less a quarter disc.
fn cut_off(radius: f64) -> f64 {
    radius * radius * (1.0 - std::f64::consts::FRAC_PI_4)
}

/// `block` joined to `Part`.
fn join_block(s: &mut Session, (corner, [l, w, h]): Block) {
    let block = json!({"corner": corner, "length": l, "width": w, "height": h, "operation": "join", "targets": ["Part"]});
    s.execute("solid.box", &block).unwrap_or_else(|e| panic!("{e}"));
}

/// The four corners of the 90 x 90 plate.
const PLATE_CORNERS: [[f64; 3]; 4] = [[0.0, 0.0, 2.0], [90.0, 0.0, 2.0], [90.0, 90.0, 2.0], [0.0, 90.0, 2.0]];

/// A rounded corner stays on its curve, and the straight sides beside it are moved in parts as they
/// are without it. The plate 90 x 90, its corners rounded by 10 or not, and the wall on y = 30, its
/// two top corners rounded by 5 or not: past the plate's both ends (110 x 20 and 90 x 2), and from
/// end to end over a slot 10 x 20 (90 x 20 and 80 x 2, the plate 200 less). Turned in space too.
#[test]
fn a_rounded_wall_or_plate_is_joined_in_part_with_its_rounds_kept() {
    let cases: [(&str, &[Block], [f64; 2], f64); 2] = [
        ("past both ends", &[], [-10.0, 100.0], 8_100.0 + 110.0 * 20.0 + 90.0 * 2.0),
        ("over a slot", &[slot_at(40.0)], [0.0, 90.0], 7_900.0 + 90.0 * 20.0 + 80.0 * 2.0),
    ];
    for (what, cuts, [x0, x1], want) in cases {
        for (plate, wall) in [(true, false), (false, true), (true, true)] {
            let part = || {
                let mut s = plate_with_walls([90.0, 90.0], cuts, &[]);
                if plate {
                    round_off(&mut s, &PLATE_CORNERS, 10.0);
                }
                join_block(&mut s, wall_on(x0, x1));
                if wall {
                    round_off(&mut s, &[[x0, 30.0, 24.0], [x1, 30.0, 24.0]], 5.0);
                }
                s
            };
            let off = if plate { 4.0 * cut_off(10.0) } else { 0.0 } + if wall { 2.0 * cut_off(5.0) } else { 0.0 };
            let what = format!("{what}, plate rounded: {plate}, wall rounded: {wall}");
            assert_joined_whole(&mut part(), &what, json!({}), want - off);
            let (axis, angle) = TURNS[0];
            assert_joined_whole(&mut turned(part(), axis, angle), &format!("{what}, turned"), json!({}), want - off);
        }
    }
}

/// A wall from the end of a plate with rounded corners over a slot, stopping on the plate: the slot is a
/// hole in the plate's sheet, whole under the wall. The slot is 10 x 20, square or with its own four
/// corners rounded by 3, which stay round in the hole. The wall is 70 x 20, and 60 x 2 either side of
/// the slot.
#[test]
fn a_slot_under_a_wall_on_a_rounded_plate_is_a_hole_with_its_own_rounds() {
    let slot_corners = [[40.0, 20.0, 2.0], [50.0, 20.0, 2.0], [50.0, 40.0, 2.0], [40.0, 40.0, 2.0]];
    for rounded in [false, true] {
        let mut s = plate_with_walls([90.0, 90.0], &[slot_at(40.0)], &[]);
        round_off(&mut s, &PLATE_CORNERS, 10.0);
        if rounded {
            round_off(&mut s, &slot_corners, 3.0);
        }
        join_block(&mut s, wall_on(0.0, 70.0));
        let slot = 200.0 - if rounded { 4.0 * cut_off(3.0) } else { 0.0 };
        let want = 8_100.0 - 4.0 * cut_off(10.0) - slot + 70.0 * 20.0 + 60.0 * 2.0;
        let (area, warning) = midsurface_area(&mut s, "Part", json!({}));
        assert!((area - want).abs() < want * 1e-9, "slot rounded: {rounded}: {area}, not {want}: {warning}");
        assert!(!warning.contains("was not made"), "{warning}");
    }
}

/// The plate's own side between two rounded corners (radius 10), with a wall 40 wide at it: from
/// y = 20 to 60 the plate's sheet goes 2 further over the wall's width and the rounds stay. From y = 10,
/// where a round ends, the side's corner would have to slide along the curve: the side stays whole, as
/// before, and the warning says why. The wall's sheet is 40 x 22 both times.
#[test]
fn a_side_between_rounds_is_stepped_but_not_up_to_a_round() {
    for (start, further) in [(20.0, 80.0), (10.0, 0.0)] {
        let mut s = plate_with_walls([90.0, 90.0], &[], &[]);
        round_off(&mut s, &[[90.0, 90.0, 2.0], [90.0, 0.0, 2.0]], 10.0);
        join_block(&mut s, ([90.0, start, 0.0], [4.0, 40.0, 24.0]));
        let want = 8_100.0 - 2.0 * cut_off(10.0) + further + 40.0 * 22.0;
        if further > 0.0 {
            assert_joined_whole(&mut s, "between the rounds", json!({}), want);
        } else {
            let (area, warning) = midsurface_area(&mut s, "Part", json!({}));
            assert!((area - want).abs() < want * 1e-9, "{area}, not {want}: {warning}");
            assert!(warning.contains("was not made") && warning.contains("a rounded corner"), "{warning}");
        }
    }
}

/// The other way round, the plate's side meets a wall narrower than it: the wall 40 wide at the
/// end of the plate 90 deep takes the plate's sheet 2 further over its width (90 x 90 + 40 x 2),
/// and its own is 40 x 22. And a cap 70 x 20 on a web 90 long: the web's sheet, 90 x 24 up to the
/// cap, goes 2 further over 70.
#[test]
fn a_wall_narrower_than_the_side_it_meets_is_joined_over_its_width() {
    let narrow = [([90.0, 20.0, 0.0], [4.0, 40.0, 24.0])];
    assert_joined_whole(&mut plate_with_walls([90.0, 90.0], &[], &narrow), "at the plate's end", json!({}), 8_180.0 + 40.0 * 22.0);
    let mut capped = design(&[
        ("solid.box", json!({"corner": [0, 28, 0], "length": 90, "width": 4, "height": 24, "body_name": "Part"})),
        ("solid.box", json!({"corner": [10, 20, 24], "length": 70, "width": 20, "height": 4, "operation": "join", "targets": ["Part"]})),
    ]);
    assert_joined_whole(&mut capped, "a cap on a web", json!({}), 90.0 * 24.0 + 70.0 * 2.0 + 70.0 * 20.0);
}

/// A wall 90 long and 44 high, 4 thick over half its length and 5 over the other, the step on its
/// far side, with a plate 40 deep on each side of it at half its height. The near plate runs past
/// both ends of the wall, or past one: its side is one edge there, along two walls whose halfway
/// planes lie 2 and 2.5 behind it, and it goes 2 further over 45 and 2.5 over the other 45. The far
/// plate's sheet, no longer than the wall, is 45 x (40 + 2) and 45 x (39 + 2.5). Whichever order the
/// pairs are in.
#[test]
fn a_plate_past_a_wall_of_two_thicknesses_reaches_the_sheets_of_both() {
    let part = |start: f64, plate: f64| {
        let wall = [([start, 40.0, -20.0], [90.0, 4.0, 44.0]), ([start + 45.0, 44.0, -20.0], [45.0, 1.0, 44.0])];
        let far = [([start, 44.0, 0.0], [45.0, 40.0, 4.0]), ([start + 45.0, 45.0, 0.0], [45.0, 39.0, 4.0])];
        plate_with_walls([plate, 40.0], &[], &[wall[0], wall[1], far[0], far[1]])
    };
    let want = |plate: f64| plate * 40.0 + 45.0 * 2.0 + 45.0 * 2.5 + 45.0 * 42.0 + 45.0 * 41.5 + 90.0 * 44.0;
    let limit = json!({"max_thickness": "6 mm"});
    for (what, start, plate) in [("past both ends", 10.0, 110.0), ("past the thin end", 10.0, 100.0), ("past the thick end", 0.0, 100.0)] {
        assert_joined_whole(&mut part(start, plate), what, limit.clone(), want(plate));
    }
    let analysis =
        part(10.0, 110.0).execute("surface.midsurface_analyze", &json!({"body": "Part", "max_thickness": "6 mm"})).unwrap_or_else(|e| panic!("{e}"));
    let mut pairs: Vec<Value> =
        analysis.get("pairs").and_then(Value::as_array).into_iter().flatten().filter_map(|p| p.get("points").cloned()).collect();
    assert!(pairs.len() >= 6, "{analysis}");
    pairs.reverse();
    assert_joined_whole(&mut part(10.0, 110.0), "the last pair first", json!({"max_thickness": "6 mm", "pairs": pairs}), want(110.0));
}

/// A tab 20 wide and `t` thick from y = `y` on, leaning out 30 degrees from the end x = 0 of a plate 4
/// thick, its inner face from the plate's top edge up to z = 24.
fn leaning_tab(name: &str, t: f64, y: f64) -> [(&'static str, Value); 4] {
    let lean = 30.0_f64.to_radians();
    let x = |z: f64, off: f64| (z - 4.0) * lean.det_tan() + off / lean.det_cos();
    let points = json!([[x(0.0, 0.0), 0], [x(0.0, t), 0], [x(24.0, t), 24], [x(24.0, 0.0), 24]]);
    [
        ("sketch.create", json!({"name": format!("S{name}"), "plane": {"origin": [0, y + 20.0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}})),
        ("sketch.line", json!({"points": points, "closed": true})),
        ("sketch.finish", json!({})),
        ("solid.extrude", json!({"sketch": format!("S{name}"), "distance": 20, "operation": "new", "body_name": name})),
    ]
}

/// Two tabs lean out 30 degrees from the end x = 0 of a plate 60 x 100 x 4 ([`leaning_tab`]). At the
/// plate's halfway plane, 2 below its top edge, the halfway plane of a tab `t` thick is at
/// x = t / (2 cos 30) - 2 tan 30 = (t - 2) tan 30. So the plate's sheet goes 20 tan 30 further under the
/// tab 3 thick, and it already ends on the other's line, 2 thick: that part of its side stays, and
/// doesn't keep the first from being joined, whichever comes first along the side. Each tab's own
/// sheet is 20 by 22 / cos 30.
#[test]
fn a_part_of_a_side_that_lies_on_its_line_leaves_the_others_to_be_joined() {
    let lean = 30.0_f64.to_radians();
    let want = 6_000.0 + 2.0 * 20.0 * 22.0 / lean.det_cos() + 20.0 * lean.det_tan();
    for (what, thick, thin) in [("the part to move first", 10.0, 60.0), ("the part on its line first", 60.0, 10.0)] {
        let mut commands = vec![("solid.box", json!({"corner": [-60, 0, 0], "length": 60, "width": 100, "height": 4, "body_name": "Part"}))];
        commands.extend(leaning_tab("Thick", 3.0, thick));
        commands.extend(leaning_tab("Thin", 2.0, thin));
        commands.push(("solid.combine", json!({"target": "Part", "tools": ["Thick", "Thin"], "operation": "join"})));
        assert_joined_whole(&mut design(&commands), what, json!({"max_thickness": "6 mm"}), want);
    }
}

/// The same two tabs on a plate whose end has a corner where the thin one stops, and runs on from it
/// in the same line, or 0.2 back over the last 40 (0.29 degrees, less than the angular tolerance): the
/// thin tab's part of the plate's side runs to that corner, which stays on its line, and the thick
/// tab is still joined. Bent back, the plate is 40 * 0.2 / 2 smaller. With the corner at either end of
/// the side.
#[test]
fn a_part_that_stays_up_to_a_corner_the_plates_end_runs_on_from_leaves_the_others_to_be_joined() {
    let lean = 30.0_f64.to_radians();
    let joined = 2.0 * 20.0 * 22.0 / lean.det_cos() + 20.0 * lean.det_tan();
    for back in [0.0, 0.2] {
        let after = json!([[-60, 0], [0, 0], [0, 60], [-back, 100], [-60, 100]]);
        let before = json!([[-60, 0], [-back, 0], [0, 40], [0, 100], [-60, 100]]);
        for (what, points, thick) in [("the corner after it", after, 10.0), ("the corner before it", before, 70.0)] {
            let mut commands = vec![
                ("sketch.create", json!({"name": "S", "plane": {"origin": [0, 0, 0], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]}})),
                ("sketch.line", json!({"points": points, "closed": true})),
                ("sketch.finish", json!({})),
                ("solid.extrude", json!({"sketch": "S", "distance": 4, "operation": "new", "body_name": "Part"})),
            ];
            commands.extend(leaning_tab("Thick", 3.0, thick));
            commands.extend(leaning_tab("Thin", 2.0, 40.0));
            commands.push(("solid.combine", json!({"target": "Part", "tools": ["Thick", "Thin"], "operation": "join"})));
            let what = format!("{what}, {back} back");
            assert_joined_whole(&mut design(&commands), &what, json!({"max_thickness": "6 mm"}), 6_000.0 - 20.0 * back + joined);
        }
    }
}

/// Two walls of different thickness go down from the plate's end x = 0, 4 thick from y = 60 on and
/// 3 up to y = 20, with nothing under the plate between them. There the plate's end closes it, though
/// the walls' outer faces are one with it, and its sheet keeps that end, x = 0. A wall on y = 30 past
/// the end steps down at the same x.
#[test]
fn a_wall_steps_down_where_the_plates_sheet_ends_between_two_end_walls() {
    let walls = [([0.0, 60.0, -20.0], [4.0, 30.0, 20.0]), ([0.0, 0.0, -20.0], [3.0, 20.0, 20.0]), ([-10.0, 28.0, 4.0], [110.0, 4.0, 20.0])];
    let (area, warning) = midsurface_area(&mut plate_with_walls([90.0, 90.0], &[], &walls), "Part", json!({}));
    // The plate's sheet starts at x = 2 over the 30 of the one end wall, at 1.5 over the 20 of the
    // other and at 0 over the 40 between them. The two end walls are 22 high; the wall is 110 x 20 and
    // 2 more over the plate's 90.
    let want = 8_100.0 - 30.0 * 2.0 - 20.0 * 1.5 + 50.0 * 22.0 + 110.0 * 20.0 + 2.0 * 90.0;
    assert!((area - want).abs() < 1e-6, "{area}, not {want}: {warning}");
}

/// The wall past both ends of its plate (10480 mm²) comes out the same turned and far from the
/// origin, a hundred times smaller and larger, and with its pairs given in either order.
#[test]
fn a_wall_past_its_plate_is_joined_wherever_it_is_and_at_any_size() {
    let plate = || plate_with_walls([90.0, 90.0], &[], &[([-10.0, 28.0, 4.0], [110.0, 4.0, 20.0])]);
    let mut turned = plate();
    for params in [
        json!({"bodies": ["Part"], "axis": [1, 2, 3], "angle": "37 deg", "origin": [0, 0, 0]}),
        json!({"bodies": ["Part"], "translate": [1000, -2000, 500]}),
    ] {
        turned.execute("solid.move", &params).unwrap_or_else(|e| panic!("{e}"));
    }
    assert_joined_whole(&mut turned, "turned and far off", json!({}), 10_480.0);
    for by in [0.01, 100.0] {
        let mut s = design(&[
            ("solid.box", json!({"corner": [0, 0, 0], "length": 90.0 * by, "width": 90.0 * by, "height": 4.0 * by, "body_name": "Part"})),
            (
                "solid.box",
                json!({"corner": [-10.0 * by, 28.0 * by, 4.0 * by], "length": 110.0 * by, "width": 4.0 * by, "height": 20.0 * by, "operation": "join", "targets": ["Part"]}),
            ),
        ]);
        assert_joined_whole(&mut s, &format!("{by} times the size"), json!({"max_thickness": 5.0 * by}), 10_480.0 * by * by);
    }
    let analysis = plate().execute("surface.midsurface_analyze", &json!({"body": "Part", "max_thickness": "5 mm"})).unwrap_or_else(|e| panic!("{e}"));
    let mut pairs: Vec<Value> =
        analysis.get("pairs").and_then(Value::as_array).into_iter().flatten().filter_map(|p| p.get("points").cloned()).collect();
    assert_eq!(pairs.len(), 3, "{analysis}");
    for order in ["as listed", "the last first"] {
        assert_joined_whole(&mut plate(), order, json!({"pairs": pairs}), 10_480.0);
        pairs.reverse();
    }
}

/// A round plate has no straight end for the wall's sheet to step along, and the straight side of
/// each of its own two sheets has the round at both ends, along which no corner slides: everything
/// stays as it was, and the warning says so for both.
/// The disc, of radius 45, without the strip 4 wide the wall stands on, and the wall 110 x 20.
#[test]
fn a_wall_past_a_round_plate_keeps_its_side_whole() {
    use std::f64::consts::PI;
    let mut s = design(&[
        ("solid.cylinder", json!({"base": [45, 30, 0], "radius": 45, "height": 4, "body_name": "Part"})),
        ("solid.box", json!({"corner": [-10, 28, 4], "length": 110, "width": 4, "height": 20, "operation": "join", "targets": ["Part"]})),
    ]);
    let (area, warning) = midsurface_area(&mut s, "Part", json!({}));
    let half = 2.0_f64;
    let strip = 2.0 * (half * (2025.0 - half * half).sqrt() + 2025.0 * (half / 45.0).det_asin());
    let want = 2025.0 * PI - strip + 2_200.0;
    assert!((area - want).abs() < 1e-3, "{area}, not {want}");
    assert!(warning.contains("the face where that part ends is not flat") && warning.contains("a rounded corner"), "{warning}");
}

/// Where one wall ends partway past another it crosses, or is lower than the one it crosses, both
/// sides of its foot (or of the slot it leaves in the other) come together on its halfway plane.
/// The sheets are whole there and sewn: the plate 90 x 90, the wall along x 90 x 22, and the one
/// along y 60 x 22, or 90 x 12 where it is 14 high. That one is 28 x 10 on one side of the other wall,
/// an aspect of sqrt(280) / 4 = 4.2, under the 5 a wall is taken from by default.
#[test]
fn a_wall_that_ends_past_a_crossing_or_is_lower_there_is_sewn() {
    let along = ([0.0, 28.0, 0.0], [90.0, 4.0, 24.0]);
    for (what, size, standing) in [("ends partway", [4.0, 60.0, 24.0], 60.0 * 22.0), ("lower", [4.0, 90.0, 14.0], 90.0 * 12.0)] {
        let mut s = plate_with_walls([90.0, 90.0], &[], &[along, ([28.0, 0.0, 0.0], size)]);
        assert_joined_whole(&mut s, what, json!({"min_aspect": 3}), 8_100.0 + 90.0 * 22.0 + standing);
    }
}

/// `midsurface-wall-past-its-plate-0.72.0.sc` was saved by the SolidCraft 0.72.0 release CLI: a
/// plate 90 x 90 x 4 and a wall from x = -10 to 100, whose sheet it left 2 above the plate's:
/// 10300 mm². The make family's pending result version rebuilds it on open; the rebuild says the
/// midsurface came out differently and keeps it, and Undo shows it rebuilt: 180 mm² more.
#[test]
fn a_wall_past_its_plate_saved_by_0_72_0_says_its_midsurface_came_out_differently() {
    let mut opened = open_saved("midsurface-wall-past-its-plate-0.72.0.sc");
    let (area, _) = saved_mid(&opened);
    assert!((area - 10_300.0).abs() < 1e-6, "shown as 0.72.0 saved it at first: {area}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.contains("came out differently") && said.contains("Mid"), "{said}");
    opened.execute("edit.undo", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    let (area, warning) = saved_mid(&opened);
    assert!((area - 10_480.0).abs() < 1e-6, "rebuilt: {area}");
    assert!(!warning.contains("was not made"), "{warning}");
}
