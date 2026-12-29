use serde_json::Value;
use solidcraft_derive::json;

use super::HoleParams;
use crate::Session;
use crate::schema::features::FeatureResult;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

/// A 60 x 40 x 20 plate, `Plate`, from the origin: its top face is at z = 20.
fn plate(level: ParamCheck) -> Session {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 60, "width": 40, "height": 20, "body_name": "Plate"})).unwrap_or_else(|e| panic!("{e}"));
    s.param_check = level;
    s
}

fn plate_volume(s: &Session) -> f64 {
    solidcraft_kernel::measure(&s.model.state().body("Plate").unwrap_or_else(|| panic!("no Plate")).body).unwrap_or_else(|e| panic!("{e}")).volume
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<HoleParams>(),
        &[
            "allowance",
            "body",
            "body_name",
            "body_names",
            "bridge",
            "cb_depth",
            "cb_diameter",
            "clearance",
            "cs_angle",
            "cs_diameter",
            "depth",
            "diameter",
            "direction",
            "ease_out",
            "far",
            "fit",
            "flip",
            "from_position",
            "hand",
            "head",
            "head_clearance",
            "head_gap",
            "measure_from",
            "mirror_outward",
            "modeled",
            "name",
            "old_surface_start",
            "participants",
            "points",
            "position",
            "references",
            "series",
            "single",
            "sketch",
            "target_features",
            "targets",
            "thread",
            "thread_class",
            "thread_depth",
            "tip_angle",
            "to",
            "type",
        ],
    );
}

/// RFC #32260: a misspelt key (`dpeth` for `depth`) is refused in strict, naming the key it
/// meant, and drills nothing. With the check off it is still read as left out, as before: a
/// through hole.
#[test]
fn a_misspelt_key_is_refused_in_strict_and_names_the_key_it_meant() {
    let typo = json!({"position": [10, 10, 20], "diameter": 6, "dpeth": "3 mm"});
    let mut s = plate(ParamCheck::Strict);
    let before = (s.doc.features.len(), plate_volume(&s));
    let err = s.execute("solid.hole", &typo).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err.contains("unknown key `dpeth`; did you mean `depth`?"), "{err}");
    assert_eq!((s.doc.features.len(), plate_volume(&s)), before, "nothing drilled");

    let mut warn = plate(ParamCheck::Warn);
    let r = warn.execute("solid.hole", &typo).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(r["param_warnings"], json!(["unknown key `dpeth`; did you mean `depth`?"]), "{r}");

    let mut off = plate(ParamCheck::Off);
    let full = plate_volume(&off);
    off.execute("solid.hole", &typo).unwrap_or_else(|e| panic!("{e}"));
    let through = std::f64::consts::PI * 9.0 * 20.0;
    assert!((full - plate_volume(&off) - through).abs() < 1e-6 * through, "off: a through hole, as before");
}

#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("solid.hole", json!({"position": [1, 2], "diameter": 3})),
        ("solid.hole", json!({"position": [true, "a", 1], "diameter": 3})),
        ("solid.hole", json!({"position": [0, 0, 0], "diameter": 3, "hand": "middle"})),
        ("solid.hole", json!({"position": [0, 0, 0], "diameter": 3, "measure_from": "top"})),
        ("solid.hole", json!({"position": [0, 0, 0], "diameter": 3, "ease_out": true})),
        ("solid.hole", json!({"position": [0, 0, 0], "diameter": 3, "depth": 3, "direction": "Z"})),
    ]);
}

/// The plate with a sketch `Spots` on its top face holding two points, and their ids.
fn plate_with_spots() -> (Session, Vec<Value>) {
    let mut s = plate(ParamCheck::Off);
    s.execute("sketch.create", &json!({"plane": {"face": [30, 20, 20]}, "name": "Spots"})).unwrap_or_else(|e| panic!("{e}"));
    let mut ids = Vec::new();
    for x in [10, 20] {
        let r = s.execute("sketch.point", &json!({"point": [x, 15]})).unwrap_or_else(|e| panic!("{e}"));
        ids.push(r["created"]["points"][0].clone());
    }
    s.execute("sketch.finish", &json!({})).unwrap_or_else(|e| panic!("{e}"));
    (s, ids)
}

/// Every key the hole takes, in calls that drill: each reply matches `FeatureResult`, has no
/// `param_warnings` in warn, and strict runs the same call. Each call drills a fresh plate.
#[test]
fn every_key_drills_and_replies_with_feature_result() {
    let schema = output_schema_for::<FeatureResult>();
    let schema = schema.as_value();
    let check = |make: &dyn Fn() -> Session, p: &Value| {
        for level in [ParamCheck::Warn, ParamCheck::Strict] {
            let mut s = make();
            s.param_check = level;
            let before = plate_volume(&s);
            let r = s.execute("solid.hole", p).unwrap_or_else(|e| panic!("{level:?} {p}: {e}"));
            assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
            assert!(r.get("param_warnings").is_none(), "{p}: {r}");
            assert!(plate_volume(&s) < before - 1e-6, "{p} drilled nothing");
        }
    };
    let calls = [
        json!({"position": [10, 10, 20], "diameter": 4, "depth": 5, "type": "drilled", "tip_angle": "118 deg", "name": "H",
               "targets": ["Plate"], "body": "Plate", "old_surface_start": false, "mirror_outward": false}),
        json!({"position": ["5 mm", "5", "20"], "direction": [0, 0, -1], "diameter": "3 mm", "depth": "", "measure_from": "entry_face",
               "participants": ["Plate"]}),
        json!({"position": {"x": 30, "y": 20, "z": 20}, "clearance": "M4", "fit": "close", "head": "ISO 4762", "head_gap": "0.5 mm",
               "allowance": "0.2 mm"}),
        json!({"position": [50, 10, 20], "diameter": 3, "type": "counterbore", "cb_diameter": 6, "cb_depth": 2, "bridge": 0.2, "depth": 8,
               "body_name": "Plate"}),
        json!({"position": [50, 30, 20], "diameter": 3, "type": "countersink", "cs_diameter": 6, "cs_angle": "", "head_clearance": 1,
               "depth": 8, "body_names": ["Plate"]}),
        json!({"position": [20, 30, 20], "diameter": 4, "type": "counterbore", "cb_diameter": 7, "cb_depth": 2, "far": "same"}),
        json!({"position": [40, 30, 20], "diameter": 4, "far": {"type": "countersink", "cs_diameter": 7, "cs_angle": "90 deg"}}),
        json!({"position": [15, 25, 20], "thread": "M6", "series": "iso_metric_coarse", "hand": "left", "thread_class": "6H",
               "thread_depth": 5, "depth": 8}),
        json!({"position": [45, 20, 20], "thread": "M10", "modeled": true, "ease_out": "short", "depth": 15, "thread_depth": 10}),
        json!({"position": [10, 30, 20], "direction": [0, 0, -1], "diameter": 3, "to": {"plane": "XY"}}),
        json!({"position": [30, 10, 20], "diameter": 5, "depth": 4,
               "references": [{"edge": [0, 20, 20], "distance": 25}, {"edge": [25, 0, 20], "distance": 20}]}),
        json!({"position": [20, 20, 26], "direction": [0, 0, -1], "from_position": true, "diameter": 4, "depth": 11}),
    ];
    for p in &calls {
        check(&|| plate(ParamCheck::Off), p);
    }
    // At the points of a sketch on the top face: all of them, named ones (flip false), and a
    // Single hole at one.
    let spots = || plate_with_spots().0;
    let ids = plate_with_spots().1;
    check(&spots, &json!({"sketch": "Spots", "diameter": 3}));
    check(&spots, &json!({"sketch": "Spots", "points": ids.clone(), "flip": false, "diameter": 3, "depth": 4}));
    check(&spots, &json!({"sketch": "Spots", "points": [ids[0].clone()], "single": true, "diameter": 3, "depth": 3}));
}

/// A seat's size with no `type` is refused, not dropped from a plain hole that reports success.
#[test]
fn a_seat_size_without_its_seat_is_refused() {
    let mut s = plate(ParamCheck::Off);
    let before = plate_volume(&s);
    for (extra, key, seat) in [
        (json!({"cb_diameter": 8, "cb_depth": 2}), "cb_diameter", "counterbore"),
        (json!({"cb_depth": "2 mm"}), "cb_depth", "counterbore"),
        (json!({"cs_diameter": 8}), "cs_diameter", "countersink"),
        (json!({"cs_angle": "90 deg"}), "cs_angle", "countersink"),
    ] {
        let mut p = json!({"position": [10, 10, 20], "diameter": 3});
        p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let err = s.execute("solid.hole", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(err.contains(&format!("`{key}` needs `type: {seat}`")), "{p}: {err}");
        assert_eq!(plate_volume(&s), before, "{p}");
    }
    // Blank and null sizes are none given.
    s.execute("solid.hole", &json!({"position": [10, 10, 20], "diameter": 3, "cb_diameter": "", "cs_diameter": null}))
        .unwrap_or_else(|e| panic!("{e}"));
}

/// A design saved by 0.62.0 with a hole (`hole-run-on-every-body-0.62.0.sc`) opens in a strict
/// session, and its hole is redefined there with the keys it has; a misspelt key in the redefine is
/// refused and leaves the hole as it was. A saved design never runs `solid.hole` again on opening
/// (its features are rebuilt from the file), so the contract only meets new calls and edits.
#[test]
fn a_hole_saved_by_0_62_0_opens_and_is_redefined_in_strict() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/hole-run-on-every-body-0.62.0.sc");
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    s.execute("doc.open", &json!({"path": path})).unwrap_or_else(|e| panic!("{e}"));
    let hole = |s: &Session| s.doc.find_feature("Hole").map(|f| f.kind.clone()).unwrap_or_else(|| panic!("no Hole"));
    let saved = hole(&s);
    let redefine = |depth_key: &str| {
        let mut params = json!({"position": [0, 0, 0], "direction": [0, 0, -1], "diameter": 5, "targets": ["Wedge"], "name": "Hole"});
        params[depth_key] = json!(15);
        json!({"feature": "Hole", "command": "solid.hole", "params": params})
    };
    let err = s.execute("timeline.redefine", &redefine("dpeth")).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(err.contains("unknown key `dpeth`; did you mean `depth`?"), "{err}");
    assert_eq!(hole(&s), saved, "the refused edit leaves the hole as it was");
    s.execute("timeline.redefine", &redefine("depth")).unwrap_or_else(|e| panic!("{e}"));
    let solidcraft_doc::FeatureKind::Hole { diameter, depth: Some(depth), .. } = hole(&s) else { panic!("not a blind hole") };
    let mm = |e: &solidcraft_doc::Expr| s.doc.eval(e, solidcraft_doc::expr::Kind::Length).unwrap_or(f64::NAN);
    assert_eq!((mm(&diameter), mm(&depth)), (5.0, 15.0), "redefined: Ø5 x 15");
}
