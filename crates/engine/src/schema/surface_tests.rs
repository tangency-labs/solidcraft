use serde_json::{Value, json};

use super::{
    FairParams, OffsetParams, PatchParams, PatchResult, ReverseNormalParams, StitchParams, SurfaceExtendParams, SurfaceLoftParams, SurfaceTrimParams,
    ThickenParams, UnstitchParams, UntrimParams,
};
use crate::Session;
use crate::schema::features::FeatureResult;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn session(level: ParamCheck, calls: &[(&str, Value)]) -> Session {
    let mut s = Session { param_check: level, ..Session::default() };
    for (id, p) in calls {
        s.execute(id, p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    }
    s
}

/// A 10 mm cube, `Box`.
fn cube(level: ParamCheck) -> Session {
    session(level, &[("solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Box"}))])
}

/// A flat 10 × 10 mm surface on XY, `Sheet`.
fn sheet(level: ParamCheck) -> Session {
    session(
        level,
        &[
            ("sketch.create", json!({"plane": "XY", "name": "S"})),
            ("sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [10, 10]})),
            ("sketch.finish", json!({})),
            ("surface.patch", json!({"sketch": "S", "body_name": "Sheet"})),
        ],
    )
}

/// A 40 × 20 × 2 mm plate, `Plate`, with three round holes through it at x = 10, 20 and 30.
fn plate(level: ParamCheck) -> Session {
    let mut calls = vec![("solid.box", json!({"length": 40, "width": 20, "height": 2, "body_name": "Plate"}))];
    for x in [10, 20, 30] {
        calls.push(("solid.cylinder", json!({"radius": 2, "height": 4, "base": [x, 10, -1], "operation": "cut", "targets": ["Plate"]})));
    }
    session(level, &calls)
}

/// A fitted B-spline surface, `Shell`: the patch on the rim of a box whose top a sideways
/// cylinder cut away, as Fair Surface's own test makes it.
fn shell(level: ParamCheck) -> Session {
    let z = |x: f64| 50.0 - (1600.0 - x * x).sqrt();
    let rim = json!([[14, 0, z(14.0)], [0, 14, z(0.0)], [-14, 0, z(-14.0)], [0, -14, z(0.0)]]);
    session(
        level,
        &[
            ("solid.box", json!({"length": 28, "width": 28, "height": 20, "corner": [-14, -14, 0], "body_name": "Saddle"})),
            ("solid.cylinder", json!({"radius": 40, "height": 120, "base": [0, -60, 50], "axis": "Y", "operation": "cut", "targets": ["Saddle"]})),
            ("surface.patch", json!({"edges": rim, "body": "Saddle", "body_name": "Shell"})),
        ],
    )
}

/// The holed plate's top face, for Untrim.
fn plate_top() -> Value {
    json!({"body": "Plate", "point": [5, 5, 2]})
}

/// `n` copies of a point.
fn points(n: usize) -> Value {
    json!(vec![[5, 5, 10]; n])
}

#[test]
fn schemas_and_the_key_check_agree() {
    let common = ["body_name", "body_names", "name", "participants"];
    let with = |own: &[&'static str]| {
        let mut keys: Vec<&str> = own.iter().chain(common.iter()).copied().collect();
        keys.sort_unstable();
        keys
    };
    assert_keys(input_schema_for::<StitchParams>(), &with(&["bodies", "tolerance"]));
    assert_keys(
        input_schema_for::<PatchParams>(),
        &["body", "body_name", "body_names", "continuity", "crown", "edges", "name", "participants", "points", "profiles", "profiles_3d", "sketch"],
    );
    assert_keys(input_schema_for::<UnstitchParams>(), &with(&["body", "faces"]));
    assert_keys(input_schema_for::<ReverseNormalParams>(), &with(&["body", "faces"]));
    assert_keys(input_schema_for::<ThickenParams>(), &with(&["bodies", "operation", "symmetric", "targets", "thickness", "touching"]));
    assert_keys(input_schema_for::<OffsetParams>(), &with(&["body", "chain", "distance", "faces", "stays_surface", "tolerance"]));
    assert_keys(input_schema_for::<UntrimParams>(), &with(&["face", "holes", "in_place", "outer"]));
    assert_keys(input_schema_for::<FairParams>(), &with(&["body", "faces", "iterations", "keep_edges", "strength", "tolerance"]));
}

/// As `assert_strict_keeps_todays_errors`, on the design `fixture` makes: for the calls that need
/// a body to get past the handler's first checks.
fn assert_strict_keeps_errors_on(fixture: fn(ParamCheck) -> Session, cases: &[(&str, Value)]) {
    for (id, p) in cases {
        let off = fixture(ParamCheck::Off).execute(id, p).err().map(|e| e.to_string());
        assert!(off.is_some(), "{id} {p} should fail today");
        assert_eq!(fixture(ParamCheck::Strict).execute(id, p).err().map(|e| e.to_string()), off, "{id} {p}");
    }
}

/// #12627: a `null` or empty `bodies` (Stitch, Thicken), and a `null` `faces` (Offset Surface)
/// or `face` (Untrim), which the handlers refuse, are refused by the contracts too, with the
/// handlers' messages. So the check (warn, strict, MCP validation, batch preflight) catches them
/// before the handler runs. Only a key left out goes on to the handler, for its own message.
#[test]
fn the_contracts_refuse_null_and_empty_where_the_handlers_do() {
    for (id, p, message) in [
        ("surface.stitch", json!({"bodies": null}), "`bodies` must list bodies"),
        ("surface.stitch", json!({"bodies": []}), "`bodies` must list bodies"),
        ("surface.thicken", json!({"bodies": null, "thickness": 1}), "`bodies` must list bodies"),
        ("surface.thicken", json!({"bodies": [], "thickness": 1}), "`bodies` must list bodies"),
        ("surface.offset", json!({"faces": null, "distance": 1}), "`faces` must list points on the faces to offset"),
        ("surface.untrim", json!({"face": null}), "`face.body` must name a body"),
    ] {
        let messages: Vec<String> = crate::schema::issues(id, &p).into_iter().map(|i| i.message).collect();
        assert_eq!(messages, [message], "{id} {p}");
    }
    for (id, p) in [("surface.stitch", json!({})), ("surface.offset", json!({"distance": 1})), ("surface.untrim", json!({}))] {
        assert!(crate::schema::issues(id, &p).is_empty(), "{id} {p}: left out, the handler refuses it");
    }
}

/// #12627: calls that fail today get the same message in strict. The first ones fail on the
/// shared helper's sketch, which has no body; the rest need the cube, the sheet, the plate or the
/// shell to get past the handler's check of the body.
#[test]
fn strict_keeps_todays_errors() {
    assert_strict_keeps_todays_errors(&[
        ("surface.stitch", json!({})),
        ("surface.stitch", json!({"bodies": null})),
        ("surface.stitch", json!({"bodies": []})),
        ("surface.stitch", json!({"bodies": 5})),
        ("surface.stitch", json!({"bodies": ["Sheet", 5]})),
        ("surface.stitch", json!({"bodies": ["Nope"]})),
        ("surface.unstitch", json!({})),
        ("surface.unstitch", json!({"body": null})),
        ("surface.unstitch", json!({"body": 5})),
        ("surface.unstitch", json!({"body": "Nope"})),
        ("surface.reverse_normal", json!({"body": ["Sheet"]})),
        ("surface.thicken", json!({"bodies": null, "thickness": 1})),
        ("surface.thicken", json!({"bodies": ["Nope"], "thickness": 1})),
        ("surface.offset", json!({"distance": 1})),
        ("surface.offset", json!({"faces": null, "distance": 1})),
        ("surface.offset", json!({"faces": [], "distance": 1})),
        ("surface.offset", json!({"faces": 5, "distance": 1})),
        ("surface.offset", json!({"faces": ["top"], "distance": 1})),
        ("surface.offset", json!({"faces": points(10_001), "distance": 1})),
        ("surface.offset", json!({"faces": [[5, 5, 10]]})),
        ("surface.offset", json!({"faces": [[5, 5, 10]], "distance": "nope + 1"})),
        ("surface.offset", json!({"faces": [[5, 5, 10]], "distance": 1, "tolerance": "2 deg"})),
        ("surface.untrim", json!({})),
        ("surface.untrim", json!({"face": null})),
        ("surface.untrim", json!({"face": 5})),
        ("surface.untrim", json!({"face": {"point": [5, 5, 2]}})),
        ("surface.untrim", json!({"face": {"body": "Nope", "point": [5, 5, 2]}})),
        ("surface.fair", json!({"body": 5})),
        ("surface.fair", json!({"body": "Nope"})),
    ]);
    assert_strict_keeps_errors_on(cube, &[("surface.unstitch", json!({"body": "Box", "faces": points(10_001)}))]);
    assert_strict_keeps_errors_on(
        sheet,
        &[
            ("surface.stitch", json!({"bodies": ["Sheet"], "tolerance": "2 deg"})),
            ("surface.thicken", json!({"bodies": ["Sheet"], "thickness": "nope"})),
            ("surface.thicken", json!({"bodies": ["Sheet"], "thickness": 1, "operation": "glue"})),
            ("surface.thicken", json!({"bodies": ["Sheet"], "thickness": 1, "targets": 5})),
        ],
    );
    let many = vec![[22, 10, 2]; 10_001];
    assert_strict_keeps_errors_on(
        plate,
        &[
            ("surface.untrim", json!({"face": {"body": "Plate"}})),
            ("surface.untrim", json!({"face": {"body": "Plate", "point": [5, 5]}})),
            ("surface.untrim", json!({"face": plate_top(), "holes": "some"})),
            ("surface.untrim", json!({"face": plate_top(), "holes": 5})),
            ("surface.untrim", json!({"face": plate_top(), "holes": [[22, 10]]})),
            ("surface.untrim", json!({"face": plate_top(), "holes": many})),
            // Nothing to untrim: no holes, and the outer boundary kept.
            ("surface.untrim", json!({"face": plate_top(), "holes": []})),
        ],
    );
    assert_strict_keeps_errors_on(
        shell,
        &[
            ("surface.fair", json!({"body": "Shell", "strength": 2})),
            ("surface.fair", json!({"body": "Shell", "strength": 0})),
            ("surface.fair", json!({"body": "Shell", "iterations": 0})),
            ("surface.fair", json!({"body": "Shell", "iterations": 1001})),
            ("surface.fair", json!({"body": "Shell", "tolerance": "nope"})),
        ],
    );
}

/// #12627: keys of the wrong type that the handlers ignore today (an item of `faces` that isn't
/// a point is skipped; a `chain`, `outer` or `strength` that isn't the right type is read as left
/// out) are refused by the contracts: in Warn the call still works, with a warning.
#[test]
fn the_contracts_refuse_what_the_handlers_ignore() {
    let fair = |extra: Value| {
        let mut p = json!({"body": "Shell", "tolerance": 1.0});
        if let (Some(p), Value::Object(extra)) = (p.as_object_mut(), extra) {
            p.extend(extra);
        }
        p
    };
    let cases: Vec<(fn(ParamCheck) -> Session, &str, Value, &str)> = vec![
        (cube, "surface.unstitch", json!({"body": "Box", "faces": [[5, 5, 10], "top"]}), "faces"),
        (cube, "surface.unstitch", json!({"body": "Box", "faces": 5}), "faces"),
        (sheet, "surface.reverse_normal", json!({"body": "Sheet", "faces": "all"}), "faces"),
        (sheet, "surface.stitch", json!({"bodies": ["Sheet"], "tolerance": true}), "tolerance"),
        (sheet, "surface.thicken", json!({"bodies": ["Sheet"], "thickness": 1, "symmetric": "yes"}), "symmetric"),
        (sheet, "surface.thicken", json!({"bodies": ["Sheet"], "thickness": 1, "operation": 5}), "operation"),
        (cube, "surface.offset", json!({"faces": [[5, 5, 10], "top"], "distance": 1}), "faces"),
        (cube, "surface.offset", json!({"faces": [[5, 5, 10]], "distance": 1, "body": 5}), "body"),
        (cube, "surface.offset", json!({"faces": [[5, 5, 10]], "distance": 1, "chain": "yes"}), "chain"),
        (cube, "surface.offset", json!({"faces": [[5, 5, 10]], "distance": 1, "tolerance": true}), "tolerance"),
        (plate, "surface.untrim", json!({"face": plate_top(), "outer": "yes"}), "outer"),
        (plate, "surface.untrim", json!({"face": plate_top(), "in_place": 1}), "in_place"),
        (shell, "surface.fair", fair(json!({"keep_edges": "no"})), "keep_edges"),
    ];
    for (fixture, id, p, key) in cases {
        assert!(fixture(ParamCheck::Off).execute(id, &p).is_ok(), "{id} {p} works today");
        let warned = fixture(ParamCheck::Warn).execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        assert!(warned["param_warnings"].to_string().contains(key), "{warned}");
        let error = fixture(ParamCheck::Strict).execute(id, &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(error.contains(&format!("`{key}`")), "{id} {p}: {error}");
    }
}

/// A number given as a text was given and cannot be used: `surface.fair` refuses it naming the key
/// in every check level, rather than fairing with the default strength or iterations as if the
/// key were left out.
#[test]
fn a_fairing_number_given_as_text_is_refused_naming_the_key() {
    for (key, value) in [("strength", "0.5"), ("iterations", "3")] {
        for level in [ParamCheck::Off, ParamCheck::Warn, ParamCheck::Strict] {
            let p = json!({"body": "Shell", "tolerance": 1.0, key: value});
            let e = shell(level).execute("surface.fair", &p).err().map(|e| e.to_string()).unwrap_or_default();
            assert!(e.contains(&format!("`{key}`")) && e.contains("surface.fair"), "{level:?} {key}: {e}");
        }
    }
}

/// A design saved before text for a number was refused still opens and rebuilds as it did. The
/// fairing feature stores its strength and iterations as numbers (a text given for either was
/// read as left out and saved as the default), and reopening reads the saved feature, never the
/// command's parameters again, so the new refusal reaches new calls only.
#[test]
fn a_saved_fairing_reopens_with_its_old_result_though_text_for_a_number_is_now_refused() {
    let mut old = shell(ParamCheck::Off);
    old.execute("surface.fair", &json!({"body": "Shell", "tolerance": 1.0})).unwrap_or_else(|e| panic!("{e}"));
    let saved = old.doc.to_json();
    let fair = saved.matches("\"strength\"").count();
    assert_eq!(fair, 1, "{saved}");
    // What an old call with the text "0.5" saved: the default strength, a number.
    let strength = serde_json::from_str::<Value>(&saved).ok().and_then(|v| find_key(&v, "strength"));
    assert_eq!(strength, Some(json!(1.0)), "{saved}");
    let area = |s: &Session| solidcraft_kernel::measure(&s.world_state().unwrap().body("Shell").unwrap().body).unwrap().area;
    let reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap_or_else(|e| panic!("{e}")));
    assert!((area(&reopened) - area(&old)).abs() < 1e-6, "{} vs {}", area(&reopened), area(&old));
    // A new call with the text is refused, the design is untouched.
    let e = shell(ParamCheck::Off).execute("surface.fair", &json!({"body": "Shell", "tolerance": 1.0, "strength": "0.5"}));
    assert!(e.is_err());
}

fn find_key(v: &Value, key: &str) -> Option<Value> {
    match v {
        Value::Object(o) => o.get(key).cloned().or_else(|| o.values().find_map(|x| find_key(x, key))),
        Value::Array(a) => a.iter().find_map(|x| find_key(x, key)),
        _ => None,
    }
}

/// #12627: the schemas take what the handlers take. Each call is checked against both the schema
/// and the handler, with the check off, so the two can't drift apart: Offset Surface on the cube,
/// Untrim on the plate and Fair Surface on the shell.
#[test]
fn the_schemas_take_what_the_handlers_take() {
    let agree = |fixture: fn(ParamCheck) -> Session, id: &str, schema: schemars::Schema, calls: &[Value]| {
        let schema = schema.as_value();
        for p in calls {
            let takes = fixture(ParamCheck::Off).execute(id, p).is_ok();
            assert_eq!(conforms(schema, schema, p), takes, "{id} {p}");
        }
    };
    agree(
        cube,
        "surface.offset",
        input_schema_for::<OffsetParams>(),
        &[
            json!({"faces": [[5, 5, 10]], "distance": 2}),
            json!({"faces": [{"x": 5, "y": 5, "z": 10}], "distance": "2 mm", "chain": true, "tolerance": "0.05 mm", "body": "Box"}),
            json!({"faces": [[5, 5, 10]], "distance": 0, "body_name": "Copy"}),
            json!({"faces": [], "distance": 2}),
            json!({"faces": [[5, 5]], "distance": 2}),
            json!({"faces": [[5, 5, 10]], "distance": ""}),
            json!({"faces": [[5, 5, 10]]}),
        ],
    );
    agree(
        plate,
        "surface.untrim",
        input_schema_for::<UntrimParams>(),
        &[
            json!({"face": plate_top()}),
            json!({"face": plate_top(), "holes": "all"}),
            json!({"face": plate_top(), "holes": null}),
            json!({"face": plate_top(), "holes": [[22, 10, 2]], "body_name": "Two"}),
            json!({"face": {"body": "Plate", "point": [5, 5, 2], "note": "top"}}),
            json!({"face": plate_top(), "holes": "All"}),
            json!({"face": plate_top(), "holes": [[22, 10]]}),
            json!({"face": {"body": 5, "point": [5, 5, 2]}}),
            json!({"holes": "all"}),
        ],
    );
    agree(
        shell,
        "surface.fair",
        input_schema_for::<FairParams>(),
        &[
            json!({"body": "Shell", "tolerance": 1.0}),
            json!({"body": "Shell", "tolerance": 1.0, "strength": 0.5, "iterations": 2.5, "keep_edges": false}),
            json!({"body": "Shell", "tolerance": 1.0, "strength": 1, "iterations": 1}),
            json!({"body": "Shell", "tolerance": 1.0, "strength": 1.5}),
            json!({"body": "Shell", "tolerance": 1.0, "iterations": 0.5}),
            json!({"body": "Shell", "tolerance": 1.0, "faces": [[0, 0, 10]]}),
        ],
    );
}

/// #12627: each command replies as a feature command does, in Warn without warnings: a cube taken
/// apart and stitched back, a sheet turned over and thickened, a face offset, the plate's top
/// untrimmed and the shell faired. A misspelt key is ignored today: Warn says so, and strict
/// refuses it.
#[test]
fn surface_edits_reply_with_their_schemas() {
    let schema = output_schema_for::<FeatureResult>();
    let schema = schema.as_value();
    let check = |s: &mut Session, id: &str, p: Value| {
        let r = s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{r}");
        r
    };
    let mut s = cube(ParamCheck::Warn);
    check(&mut s, "surface.offset", json!({"faces": [[5, 5, 10]], "distance": 2, "body_name": "Lid"}));
    let apart = check(&mut s, "surface.unstitch", json!({"body": "Box"}));
    let pieces = apart["created_bodies"].clone();
    assert_eq!(pieces.as_array().map(Vec::len), Some(6), "six faces, six surfaces: {apart}");
    let back = check(&mut s, "surface.stitch", json!({"bodies": pieces}));
    assert_eq!(
        back["created_bodies"].as_array().map(Vec::len).unwrap_or(0) + back["changed_bodies"].as_array().map(Vec::len).unwrap_or(0),
        1,
        "{back}"
    );
    let mut s = sheet(ParamCheck::Warn);
    check(&mut s, "surface.reverse_normal", json!({"body": "Sheet"}));
    check(&mut s, "surface.thicken", json!({"bodies": "Sheet", "thickness": 2, "body_name": "Slab"}));
    let mut s = plate(ParamCheck::Warn);
    check(&mut s, "surface.untrim", json!({"face": plate_top(), "body_name": "Top"}));
    let mut s = shell(ParamCheck::Warn);
    let faired = check(&mut s, "surface.fair", json!({"body": "Shell", "tolerance": 1.0, "iterations": 3}));
    assert!(faired["warning"].is_string(), "the energies before and after: {faired}");
    // A misspelt key.
    let p = json!({"faces": [[5, 5, 10]], "distance": 2, "chian": true});
    let r = cube(ParamCheck::Warn).execute("surface.offset", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
    assert!(r["param_warnings"].to_string().contains("chian"), "{r}");
    let error = cube(ParamCheck::Strict).execute("surface.offset", &p).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("`chian`"), "{error}");
}

/// The error `id` gives on `sheet` at the check level.
fn sheet_error(level: ParamCheck, id: &str, p: &Value) -> Option<String> {
    sheet(level).execute(id, p).err().map(|e| e.to_string())
}

/// Each call fails with the same message whether or not the contract reads it first. On the
/// sheet, so the handler gets past its check that the body exists.
fn assert_sheet_keeps_todays_errors(id: &str, calls: &[Value]) {
    for p in calls {
        let off = sheet_error(ParamCheck::Off, id, p);
        assert!(off.is_some(), "{p} should fail today");
        assert_eq!(sheet_error(ParamCheck::Strict, id, p), off, "{p}");
    }
}

/// Surface Extend and Surface Trim describe their keys, keep today's errors, and each form's reply
/// fits the feature result.
#[test]
fn surface_extend_and_trim_contracts_and_replies() {
    assert_keys(
        input_schema_for::<SurfaceExtendParams>(),
        &["angle", "body", "body_name", "body_names", "distance", "edges", "mode", "name", "neighbours", "participants", "stays_surface", "up_to"],
    );
    assert_keys(
        input_schema_for::<SurfaceTrimParams>(),
        &["body", "body_name", "body_names", "curves", "extend", "keep", "keep_with", "name", "participants", "plane", "stitch", "tool", "with"],
    );
    let trim_schema = input_schema_for::<SurfaceTrimParams>();
    let trim_schema = trim_schema.as_value();
    for tool in [json!({"body": "Cutter"}), json!({"body": "Cutter", "point": [0, 3, 0]})] {
        let params = json!({"body": "Sheet", "tool": tool, "keep": [2, 1, 0]});
        assert!(conforms(trim_schema, trim_schema, &params), "{params}");
    }
    assert_strict_keeps_todays_errors(&[
        ("surface.extend", json!({})),
        ("surface.extend", json!({"body": 3})),
        ("surface.trim", json!({})),
        ("surface.trim", json!({"body": 3})),
    ]);
    assert_sheet_keeps_todays_errors(
        "surface.extend",
        &[
            json!({"body": "Sheet"}),
            json!({"body": "Sheet", "edges": 3, "distance": 5}),
            json!({"body": "Sheet", "edges": [], "distance": 5}),
            json!({"body": "Sheet", "edges": [true], "distance": 5}),
            json!({"body": "Sheet", "edges": [[10, 5, 0]]}),
            json!({"body": "Sheet", "edges": [[10, 5, 0]], "distance": 5, "mode": "wavy"}),
            json!({"body": "Sheet", "edges": [[10, 5, 0]], "up_to": {"body": 3}}),
            json!({"body": "Sheet", "edges": [[10, 5, 0]], "up_to": "bounds", "mode": "tangent"}),
            json!({"body": "Sheet", "edges": [[10, 5, 0]], "distance": 5, "angle": "10 deg"}),
            json!({"body": "Sheet", "edges": [[10, 5, 0]], "distance": 5, "mode": "law", "angle": "5 mm"}),
        ],
    );
    assert_sheet_keeps_todays_errors(
        "surface.trim",
        &[
            json!({"body": "Sheet", "plane": "XY"}),
            json!({"body": "Sheet", "plane": "XY", "keep": 3}),
            json!({"body": "Sheet", "plane": "XY", "keep": []}),
            json!({"body": "Sheet", "plane": "XY", "keep": [true]}),
            json!({"body": "Sheet", "keep": [8, 5, 0], "with": 3}),
            json!({"body": "Sheet", "keep": [8, 5, 0], "with": "Sheet"}),
            json!({"body": "Sheet", "keep": [8, 5, 0], "tool": {"point": [0, 0, 0]}}),
            json!({"body": "Sheet", "keep": [8, 5, 0], "tool": {"body": "Sheet"}}),
            json!({"body": "Sheet", "keep": [8, 5, 0], "tool": {"body": "Sheet", "point": null}}),
            json!({"body": "Sheet", "keep": [8, 5, 0], "tool": {"body": "Sheet", "point": [0, 0, 0]}, "curves": {"sketch": "S"}}),
            json!({"body": "Sheet", "keep": [8, 5, 0], "curves": {"sketch": "Nope"}}),
            json!({"body": "Sheet", "keep": [8, 5, 0], "plane": "XY", "stitch": true}),
        ],
    );
    let schema = output_schema_for::<FeatureResult>();
    let schema = schema.as_value();
    let cut = json!({"origin": [3, 0, 0], "normal": [1, 0, 0]});
    let calls = [
        ("surface.extend", json!({"body": "Sheet", "edges": [[10, 5, 0]], "distance": "5 mm", "name": "Out"})),
        ("surface.extend", json!({"body": "Sheet", "edges": [[10, 5, 0]], "distance": 5, "mode": "tangent", "neighbours": false})),
        ("surface.extend", json!({"body": "Sheet", "edges": [[10, 5, 0]], "up_to": {"origin": [15, 0, 0], "normal": [1, 0, 0]}})),
        ("surface.extend", json!({"body": "Sheet", "edges": [[10, 5, 0]], "distance": 5, "mode": "law", "angle": "30 deg"})),
        ("surface.trim", json!({"body": "Sheet", "plane": cut, "keep": [8, 5, 0], "name": "Half"})),
        ("surface.trim", json!({"body": "Sheet", "plane": cut, "keep": [[8, 5, 0]]})),
    ];
    for (id, p) in calls {
        let r = sheet(ParamCheck::Strict).execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    }
}

/// With their contracts, Surface Extend and Surface Trim refuse an unknown key in strict.
#[test]
fn surface_extend_and_trim_check_their_keys() {
    let calls = [
        ("surface.extend", json!({"body": "Sheet", "edges": [[10, 5, 0]], "distance": 5, "flp": true})),
        ("surface.trim", json!({"body": "Sheet", "plane": {"origin": [3, 0, 0], "normal": [1, 0, 0]}, "keep": [8, 5, 0], "flp": true})),
    ];
    for (id, p) in calls {
        let error = sheet_error(ParamCheck::Strict, id, &p).unwrap_or_default();
        assert!(error.contains("`flp`"), "{id}: {error}");
    }
}

/// Two sketches with an open line each, `A` (`a`) at z = 0 and `B` (`b`) at z = 20, for Surface
/// Loft.
fn two_lines(level: ParamCheck) -> Session {
    let plane = |z: i32| json!({"origin": [0, 0, z], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    session(
        level,
        &[
            ("sketch.create", json!({"name": "A", "plane": plane(0)})),
            ("sketch.line", json!({"points": [[-10, 0], [10, 0]], "ids": ["a"]})),
            ("sketch.finish", json!({})),
            ("sketch.create", json!({"name": "B", "plane": plane(20)})),
            ("sketch.line", json!({"points": [[-10, 0], [10, 0]], "ids": ["b"]})),
            ("sketch.finish", json!({})),
        ],
    )
}

/// The two lines of [`two_lines`], as sections.
fn line_sections() -> Value {
    json!([{"sketch": "A", "curves": ["a"]}, {"sketch": "B", "curves": ["b"]}])
}

/// [`line_sections`], as a Surface Loft call with `extra` too.
fn loft(extra: Value) -> Value {
    let mut p = json!({"sections": line_sections()});
    if let (Some(p), Value::Object(extra)) = (p.as_object_mut(), extra) {
        p.extend(extra);
    }
    p
}

/// A call with `section` first and a good section after it.
fn loft_of(section: Value) -> Value {
    json!({"sections": [section, {"sketch": "B", "curves": ["b"]}]})
}

/// #2829: Surface Loft publishes its keys, its schema takes the calls the handler reads, and it
/// replies as a feature command does.
#[test]
fn surface_loft_contract_and_reply() {
    assert_keys(
        input_schema_for::<SurfaceLoftParams>(),
        &["body_name", "body_names", "continuity", "crown", "faced", "name", "participants", "rail_fit", "rails", "sections", "stays_surface"],
    );
    let schema = input_schema_for::<SurfaceLoftParams>();
    let schema = schema.as_value();
    for p in [
        loft(json!({})),
        loft(json!({"continuity": ["g0", "G1"], "crown": [0.5, -0.9]})),
        loft(json!({"crown": null, "body_name": "Skin", "name": "Loft"})),
        loft(json!({"rails": [{"sketch": "A", "curves": "a"}], "rail_fit": "stretch"})),
        loft_of(json!({"sketch": 1, "profiles": [0]})),
        loft_of(json!({"body": "Box", "edges": [[0, 0, 10], {"x": 1, "y": 0, "z": 10}]})),
    ] {
        assert!(conforms(schema, schema, &p), "{p} doesn't match {schema}");
    }
    let replies = output_schema_for::<FeatureResult>();
    let replies = replies.as_value();
    let r = two_lines(ParamCheck::Off).execute("surface.loft", &loft(json!({"body_name": "Skin"}))).unwrap_or_else(|e| panic!("{e}"));
    assert!(conforms(replies, replies, &r), "{r} doesn't match {replies}");
}

/// #2829: calls that fail today get the same message in strict.
#[test]
fn surface_loft_keeps_todays_errors() {
    let many = vec![json!({"sketch": "A", "curves": ["a"]}); 51];
    assert_strict_keeps_errors_on(
        two_lines,
        &[
            ("surface.loft", json!({})),
            ("surface.loft", json!({"sections": null})),
            ("surface.loft", json!({"sections": 5})),
            ("surface.loft", json!({"sections": [{"sketch": "A", "curves": ["a"]}]})),
            ("surface.loft", json!({"sections": many})),
            ("surface.loft", loft_of(json!(5))),
            ("surface.loft", loft_of(json!({"curves": ["a"]}))),
            ("surface.loft", loft_of(json!({"sketch": true}))),
            ("surface.loft", loft_of(json!({"sketch": "Nope"}))),
            ("surface.loft", loft_of(json!({"sketch": "A", "curves": 5}))),
            ("surface.loft", loft_of(json!({"sketch": "A", "curves": [5]}))),
            ("surface.loft", loft_of(json!({"sketch": "A", "curves": vec!["a"; 1001]}))),
            ("surface.loft", loft_of(json!({"sketch": "A", "profiles": "some"}))),
            ("surface.loft", loft_of(json!({"body": "Box"}))),
            ("surface.loft", loft_of(json!({"body": "Box", "edges": []}))),
            ("surface.loft", loft_of(json!({"body": "Box", "edges": vec![[0, 0, 0]; 10_001]}))),
            ("surface.loft", loft_of(json!({"body": "Box", "edges": [[0, 0, 0]], "sketch": "A"}))),
            ("surface.loft", loft(json!({"continuity": null}))),
            ("surface.loft", loft(json!({"continuity": "g1"}))),
            ("surface.loft", loft(json!({"continuity": ["g1"]}))),
            ("surface.loft", loft(json!({"continuity": ["g9", "g0"]}))),
            ("surface.loft", loft(json!({"continuity": [1, "g0"]}))),
            ("surface.loft", loft(json!({"crown": 1}))),
            ("surface.loft", loft(json!({"crown": [1]}))),
            ("surface.loft", loft(json!({"crown": [4, 0]}))),
            ("surface.loft", loft(json!({"crown": ["a", 0]}))),
            ("surface.loft", loft(json!({"rails": 5}))),
            ("surface.loft", loft(json!({"rails": []}))),
            ("surface.loft", loft(json!({"rails": [{"curves": ["a"]}]}))),
            ("surface.loft", loft(json!({"rails": [{"sketch": true, "curves": ["a"]}]}))),
            ("surface.loft", loft(json!({"rails": [{"sketch": "A", "curves": []}]}))),
            ("surface.loft", loft(json!({"rail_fit": "wobble"}))),
        ],
    );
}

/// #2829: an unknown key, which the handler ignores today, is refused by the contract, and so are
/// a section's keys of the wrong kind: in Warn the call still works, with a warning.
#[test]
fn surface_loft_checks_its_keys() {
    for (p, key) in [
        (loft(json!({"sectoins": 1})), "sectoins"),
        (loft_of(json!({"sketch": "A", "curves": ["a"], "note": 1})), "note"),
        (loft_of(json!({"sketch": "A", "curves": ["a"], "body": 5})), "sections.body"),
    ] {
        assert!(two_lines(ParamCheck::Off).execute("surface.loft", &p).is_ok(), "{p} works today");
        let warned = two_lines(ParamCheck::Warn).execute("surface.loft", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(warned["param_warnings"].to_string().contains(key), "{warned}");
        let error = two_lines(ParamCheck::Strict).execute("surface.loft", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(error.contains(key), "{p}: {error}");
    }
    // The handler skips an edge point that isn't a point.
    let p = loft_of(json!({"body": "Box", "edges": [[0, 0, 0], "top"]}));
    assert!(!crate::schema::issues("surface.loft", &p).is_empty(), "{p}");
    // How many rails a loft takes is the handler's to say.
    let p = loft(json!({"rails": vec![json!({"sketch": "A", "curves": ["a"]}); 3]}));
    assert!(crate::schema::issues("surface.loft", &p).is_empty(), "{p}");
    // A good call has nothing to warn about.
    let r = two_lines(ParamCheck::Warn).execute("surface.loft", &loft(json!({}))).unwrap_or_else(|e| panic!("{e}"));
    assert!(r.get("param_warnings").is_none(), "{r}");
}

/// #741: `surface.patch` describes its keys, keeps today's errors, and every form's reply fits
/// its output schema: a patch of a sketch's regions, and a fitted patch on a loop of a body's
/// edges with continuity and crown.
#[test]
fn surface_patch_contract_and_reply() {
    assert_strict_keeps_todays_errors(&[
        ("surface.patch", json!({"crown": 5})),
        ("surface.patch", json!({"crown": "0.5"})),
        ("surface.patch", json!({"crown": null})),
        ("surface.patch", json!({"points": points(65)})),
        ("surface.patch", json!({"points": [[1, 2]]})),
        ("surface.patch", json!({"continuity": 5})),
        ("surface.patch", json!({"continuity": "g9"})),
        ("surface.patch", json!({"continuity": [{"edge": [1, 2]}]})),
        ("surface.patch", json!({"continuity": {"all": "g9"}})),
        ("surface.patch", json!({"profiles_3d": "x"})),
        ("surface.patch", json!({"profiles_3d": []})),
        ("surface.patch", json!({"profiles_3d": [1.5]})),
        ("surface.patch", json!({"sketch": null})),
        ("surface.patch", json!({"profiles": null})),
        ("surface.patch", json!({"edges": vec![[0, 0, 0]; 10_001]})),
    ]);
    let schema = output_schema_for::<PatchResult>();
    let schema = schema.as_value();
    let check = |s: &mut Session, p: Value| {
        let r = s.execute("surface.patch", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{r}");
        r
    };
    let mut s = sheet(ParamCheck::Warn);
    let r = check(&mut s, json!({"sketch": "S", "body_name": "Sheet2"}));
    assert_eq!(r["crown"], json!(0.0), "{r}");
    assert_eq!(r["continuity"], json!({}), "every edge g0: {r}");
    check(&mut s, json!({"sketch": "S", "profiles": 0, "body_name": "Sheet3"}));
    // A fitted patch on the saddle's rim: the crown comes back in the reply.
    let z = |x: f64| 50.0 - (1600.0 - x * x).sqrt();
    let rim = json!([[14, 0, z(14.0)], [0, 14, z(0.0)], [-14, 0, z(-14.0)], [0, -14, z(0.0)]]);
    let mut s = shell(ParamCheck::Warn);
    let r = check(&mut s, json!({"edges": rim, "body": "Saddle", "body_name": "Lid", "crown": 0.5}));
    assert_eq!(r["crown"], json!(0.5), "{r}");
    assert_eq!(r["continuity"], json!({}), "every edge g0: {r}");
}

/// #741: keys of the wrong type that the patch handler ignores today (an `edges` that isn't a
/// list, a `body` beside a sketch patch) are refused by the contract: in Warn the call still
/// works, with a warning.
#[test]
fn surface_patch_checks_what_the_handler_ignores() {
    for (p, key) in [(json!({"sketch": "S", "body_name": "P1", "edges": 5}), "edges"), (json!({"sketch": "S", "body_name": "P2", "body": 5}), "body")]
    {
        assert!(sheet(ParamCheck::Off).execute("surface.patch", &p).is_ok(), "{p} works today");
        let warned = sheet(ParamCheck::Warn).execute("surface.patch", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(warned["param_warnings"].to_string().contains(key), "{warned}");
        let error = sheet(ParamCheck::Strict).execute("surface.patch", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(error.contains(&format!("`{key}`")), "{p}: {error}");
    }
}

/// A patch edge picked where the body has none names the point as a command writes it,
/// `[x, y, z]`, not as the program's own record of it (`Vec3 { x: … }`).
#[test]
fn surface_patch_names_a_missed_edge_point_as_parameters_write_it() {
    let p = json!({"edges": [[100.5, -100, 0.0001], [0, 0, 10], [10, 0, 10]], "body": "Box", "body_name": "Patch"});
    let error = cube(ParamCheck::Off).execute("surface.patch", &p).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("no edge at [100.5, -100, 0]"), "{error}");
    assert!(!error.contains("Vec3"), "{error}");
}
