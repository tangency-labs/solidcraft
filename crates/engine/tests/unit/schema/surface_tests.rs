use serde_json::Value;
use solidcraft_derive::json;

use super::{
    FairParams, OffsetParams, PatchParams, PatchResult, ReverseNormalParams, SolidLoftParams, StitchParams, SurfaceExtendParams, SurfaceLoftParams,
    SurfaceTrimParams, ThickenParams, UnstitchParams, UntrimParams,
};
use crate::Session;
use crate::schema::features::FeatureResult;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

fn session(level: ParamCheck, calls: &[(&str, Value)]) -> Session {
    let mut s = crate::schema::tests::session_at(level);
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
    assert_keys(
        input_schema_for::<StitchParams>(),
        &with(&["allow_open", "bodies", "body_features", "faced", "faces_one_way", "stays_surface", "tolerance"]),
    );
    assert_keys(
        input_schema_for::<PatchParams>(),
        &["body", "body_name", "body_names", "continuity", "crown", "edges", "name", "participants", "points", "profiles", "profiles_3d", "sketch"],
    );
    assert_keys(input_schema_for::<UnstitchParams>(), &with(&["body", "edges", "faces"]));
    assert_keys(input_schema_for::<ReverseNormalParams>(), &with(&["body", "faces"]));
    assert_keys(
        input_schema_for::<ThickenParams>(),
        &with(&[
            "all_bodies_touched",
            "bodies",
            "body_features",
            "component_name",
            "keep_removed",
            "new_component",
            "operation",
            "symmetric",
            "target_features",
            "targets",
            "thickness",
            "touching",
        ]),
    );
    assert_keys(input_schema_for::<OffsetParams>(), &with(&["body", "chain", "corners", "distance", "faces", "stays_surface", "tolerance"]));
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
        (plate, "surface.untrim", json!({"face": plate_top(), "outer": 1}), "outer"),
        (plate, "surface.untrim", json!({"face": plate_top(), "in_place": 1}), "in_place"),
        (shell, "surface.fair", fair(json!({"strength": "0.5"})), "strength"),
        (shell, "surface.fair", fair(json!({"iterations": "3"})), "iterations"),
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

/// #34053: a string `outer` is a mode since `"full"`, so one that names no mode (`"yes"`, which
/// was read as left out before) is refused whatever the check, the reply naming `outer`, rather
/// than read as `false` (a typo of `"full"` would quietly keep the outer boundary).
#[test]
fn an_outer_string_that_is_no_mode_is_refused() {
    let p = json!({"face": plate_top(), "outer": "yes"});
    for check in ParamCheck::ALL {
        let error = plate(check).execute("surface.untrim", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(error.contains("`outer`"), "{check:?}: {error}");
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
            json!({"face": plate_top(), "outer": "full"}),
            json!({"face": plate_top(), "outer": true}),
            json!({"face": plate_top(), "outer": "whole"}),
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
        &[
            "angle",
            "body",
            "body_name",
            "body_names",
            "distance",
            "edges",
            "extend_target",
            "mode",
            "name",
            "neighbours",
            "participants",
            "stays_surface",
            "up_to",
        ],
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
    // Two faces extended at each other: `up_to` is the word `each_other`, with two edges.
    let extend_schema = input_schema_for::<SurfaceExtendParams>();
    let extend_schema = extend_schema.as_value();
    let params = json!({"body": "Sheet", "edges": [[22, 20, 1], [20, 24, 1]], "up_to": "each_other"});
    assert!(conforms(extend_schema, extend_schema, &params), "{params}");
    // `conforms` reads no `const`, so the words `up_to` takes are read from the schema itself:
    // its alternatives' consts are the two words, and no other.
    fn up_to_words(node: &Value) -> Option<Vec<String>> {
        match node {
            Value::Object(m) => {
                if let Some(Value::Array(alts)) = m.get("anyOf") {
                    let words: Vec<String> = alts.iter().filter_map(|a| a.get("const").and_then(Value::as_str)).map(str::to_string).collect();
                    if words.iter().any(|w| w == "bounds") {
                        return Some(words);
                    }
                }
                m.values().find_map(up_to_words)
            }
            Value::Array(a) => a.iter().find_map(up_to_words),
            _ => None,
        }
    }
    assert_eq!(up_to_words(extend_schema), Some(vec!["bounds".to_string(), "each_other".to_string()]));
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
            json!({"body": "Sheet", "edges": [[10, 5, 0]], "up_to": "each_other"}),
            json!({"body": "Sheet", "edges": [[10, 5, 0], [5, 10, 0]], "up_to": "each_other", "mode": "law"}),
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

/// #39926: the sheet of the issue, a flat between a small bend and a large one. Its left end run
/// off flat by 25 mm goes through the large bend after 21.688 mm, at (11.922, -18.75), as worked
/// out at `extension_crossings`: the sheet is built as before (each mm adds 1 x 10 mm²) and Extend
/// says where, by a distance and up to a plane 25 mm out. 15 mm stops before the bend: no word.
#[test]
fn an_extension_through_another_face_of_its_sheet_is_built_and_says_where() {
    let r = 0.5_f64.sqrt();
    let end = [-3.414213562, -3.414213562];
    let plane = json!({"origin": [end[0] + 25.0 * r, end[1] - 25.0 * r, 5], "normal": [r, -r, 0]});
    for (to, by, crosses) in [(json!({"distance": 15}), 15.0, false), (json!({"distance": 25}), 25.0, true), (json!({"up_to": plane}), 25.0, true)] {
        let mut s = session(
            ParamCheck::Strict,
            &[
                ("sketch.create", json!({"plane": "XY", "name": "S"})),
                ("sketch.arc.three_point", json!({"start": end, "through": [-3.847759065, -1.234633135], "end": [-2, 0]})),
                ("sketch.line", json!({"points": [[-2, 0], [2, 0]]})),
                ("sketch.arc.three_point", json!({"start": [2, 0], "through": [13.954336377, -10.954131087], "end": [4.083778132, -23.817693036]})),
                ("sketch.finish", json!({})),
                ("surface.extrude", json!({"sketch": "S", "curves": ["a1", "l1", "a2"], "distance": 10, "body_name": "W"})),
            ],
        );
        let area = |s: &mut Session| s.execute("inspect.measure", &json!({})).unwrap()["bodies"][0]["area_mm2"].as_f64().unwrap();
        let before = area(&mut s);
        let mut params = json!({"body": "W", "edges": [[end[0], end[1], 5]], "mode": "tangent"});
        params.as_object_mut().unwrap().extend(to.as_object().unwrap().clone());
        let reply = s.execute("surface.extend", &params).unwrap();
        assert!((area(&mut s) - before - 10.0 * by).abs() < 1e-3, "{to}: {} from {before}", area(&mut s));
        let said = reply["warning"].as_str().unwrap_or_default();
        assert_eq!(said.contains("runs through the sheet's own surface at [11.922, -18.75, 5]"), crosses, "{to}: {reply}");
        assert!(crosses || said.is_empty(), "{to}: {reply}");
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
        &[
            "body_name",
            "body_names",
            "centerline",
            "connectors",
            "continuity",
            "crown",
            "faced",
            "keep_between",
            "leave",
            "name",
            "omit_construction",
            "participants",
            "rail_fit",
            "rails",
            "sampled_ends",
            "sampled_sections",
            "sections",
            "stays_surface",
        ],
    );
    let schema = input_schema_for::<SurfaceLoftParams>();
    let schema = schema.as_value();
    for p in [
        loft(json!({})),
        loft(json!({"continuity": ["g0", "G1"], "crown": [0.5, -0.9]})),
        loft(json!({"crown": null, "body_name": "Skin", "name": "Loft"})),
        loft(json!({"rails": [{"sketch": "A", "curves": "a"}], "rail_fit": "stretch"})),
        loft(json!({"keep_between": [0, 1]})),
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

/// Two circular sections 40 mm apart, an apex and an arc through the two rims.
fn circles_for_loft(level: ParamCheck) -> Session {
    let top = json!({"origin": [0, 0, 40], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
    session(
        level,
        &[
            ("sketch.create", json!({"name": "Base", "plane": "XY"})),
            ("sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "c"})),
            ("sketch.finish", json!({})),
            ("sketch.create", json!({"name": "Top", "plane": top})),
            ("sketch.circle.center", json!({"center": [0, 0], "radius": 10, "id": "c"})),
            ("sketch.finish", json!({})),
            ("sketch.create", json!({"name": "Tip", "plane": top})),
            ("sketch.point", json!({"point": [0, 0], "id": "apex"})),
            ("sketch.finish", json!({})),
            ("sketch.create", json!({"name": "Rail", "plane": "XZ"})),
            ("sketch.arc.three_point", json!({"start": [10, 0], "end": [10, -40], "through": [15, -20], "id": "arc"})),
            ("sketch.finish", json!({})),
        ],
    )
}

fn solid_loft(extra: Value) -> Value {
    let mut p = json!({"sections": [{"sketch": "Base"}, {"sketch": "Top"}]});
    p.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
    p
}

#[test]
fn solid_loft_contract_describes_sections_guides_and_operations() {
    assert_keys(
        input_schema_for::<SolidLoftParams>(),
        &[
            "all_bodies_touched",
            "body",
            "body_name",
            "body_names",
            "centerline",
            "component_name",
            "connectors",
            "continuity",
            "exact_regions",
            "face_body",
            "keep_circle_starts",
            "keep_removed",
            "leave",
            "name",
            "new_component",
            "operation",
            "participants",
            "rail_fit",
            "rails",
            "sections",
            "targets",
            "touching",
        ],
    );
    let schema = input_schema_for::<SolidLoftParams>();
    let schema = schema.as_value();
    assert!(!conforms(schema, schema, &json!({})));
    for p in [
        solid_loft(json!({"sections": [{"sketch": 1, "profiles": "all"}, {"sketch": "Tip", "point": "apex", "tip": "Tangent"}]})),
        solid_loft(json!({"sections": [{"face": {"x": 0, "y": 2, "z": 4}, "body": "Box"}, {"sketch": "Top", "profiles": [0]}]})),
        solid_loft(json!({"sections": vec![json!({"sketch": "A"}); 50]})),
        solid_loft(json!({"rails": [{"sketch": 3, "curves": ["a", {"sketch": "End", "curve": "b"}]}], "rail_fit": "stretch"})),
        solid_loft(json!({"centerline": {"sketch": "Path", "curves": ["l1", "a1"]}})),
        solid_loft(json!({"centerline": {"sketch": 4, "curves": "a1"}})),
        solid_loft(json!({"connectors": [[{"curve": "c", "at": 0}, {"curve": "c", "at": 1}]], "leave": [null, {"angle": 35, "strength": 1.5}]})),
        solid_loft(json!({"continuity": ["G1", "g3"], "leave": null, "connectors": null, "rails": null, "centerline": null})),
        solid_loft(json!({"keep_circle_starts": true})),
        solid_loft(json!({"operation": "join", "touching": "one_body", "all_bodies_touched": true})),
        solid_loft(json!({"operation": "subtract", "targets": "Pin", "keep_removed": true, "participants": ["Pin"]})),
        solid_loft(json!({"operation": "intersect", "targets": ["Pin"], "body_names": "Stem"})),
        // Flat 3D sketch loops (#32026), `profiles` null or empty beside one.
        solid_loft(json!({"sections": [{"sketch": "Lo", "profiles_3d": [0]}, {"sketch": "Hi", "profiles_3d": [1], "profiles": null}]})),
        solid_loft(json!({"sections": [{"sketch": "Lo", "profiles_3d": [0], "profiles": []}, {"sketch": "Hi", "profiles_3d": [1]}]})),
    ] {
        assert!(conforms(schema, schema, &p), "{p}");
        assert!(crate::schema::issues("solid.loft", &p).is_empty(), "{p}");
    }
    // An empty `profiles` with no 3D loop picked still picks nothing.
    for p in [
        solid_loft(json!({"sections": [{"sketch": "Lo", "profiles": []}, {"sketch": "Top"}]})),
        solid_loft(json!({"sections": [{"sketch": "Lo", "profiles_3d": [], "profiles": []}, {"sketch": "Top"}]})),
    ] {
        assert!(!crate::schema::issues("solid.loft", &p).is_empty(), "{p}");
    }
    for p in [
        solid_loft(json!({"sections": [{"sketch": "Base", "point": 5}, {"sketch": "Top"}]})),
        solid_loft(json!({"sections": [{"sketch": "Base", "profiles": [0], "point": "apex"}, {"sketch": "Top"}]})),
        solid_loft(json!({"sections": [{"face": [1, 2, 3], "boddy": "Pin"}, {"sketch": "Top"}]})),
        solid_loft(json!({"centerline": {"sketch": "Path", "curves": [{"sketch": 4, "curve": "a1"}]}})),
        solid_loft(json!({"continuity": null})),
        solid_loft(json!({"sections": [{"sketch": "Lo", "profiles_3d": [0], "point": "apex"}, {"sketch": "Top"}]})),
        solid_loft(json!({"sections": [{"face": [1, 2, 3], "profiles_3d": [0]}, {"sketch": "Top"}]})),
        solid_loft(json!({"sections": [{"sketch": "Lo", "profiles_3d": ["first"]}, {"sketch": "Top"}]})),
    ] {
        assert!(!conforms(schema, schema, &p), "{p}");
        assert!(!crate::schema::issues("solid.loft", &p).is_empty(), "{p}");
    }
}

#[test]
fn solid_loft_replies_match_the_feature_schema_without_warnings() {
    let schema = output_schema_for::<FeatureResult>();
    let schema = schema.as_value();
    let mut s = circles_for_loft(ParamCheck::Warn);
    for p in [
        solid_loft(json!({"sections": [{"sketch": "Base", "profiles": [0]}, {"sketch": "Top"}], "exact_regions": true, "body_name": "Barrel"})),
        solid_loft(json!({"rails": [{"sketch": "Rail", "curves": "arc"}], "rail_fit": "scale", "body_name": "Drum"})),
        solid_loft(json!({"sections": [{"sketch": "Base"}, {"sketch": "Tip", "point": "apex", "tip": "Pointed"}], "body_name": "Cone"})),
        solid_loft(json!({"operation": "new_component", "component_name": "Sleeve", "body_name": "Tube"})),
    ] {
        let reply = s.execute("solid.loft", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(reply.get("param_warnings").is_none(), "{reply}");
        assert!(conforms(schema, schema, &reply), "{reply}");
        assert_eq!(reply["created_bodies"], json!([p["body_name"]]));
        assert_eq!(reply.get("component").is_some(), p["operation"] == "new_component");
    }

    let mut boxes = cube(ParamCheck::Warn);
    boxes.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 20], "body_name": "Lid"})).unwrap();
    let p = json!({"sections": [{"face": [5, 5, 10]}, {"face": [5, 5, 20], "body": "Lid"}], "body_name": "Neck"});
    let reply = boxes.execute("solid.loft", &p).unwrap();
    assert!(reply.get("param_warnings").is_none(), "{reply}");
    assert!(conforms(schema, schema, &reply), "{reply}");
    assert_eq!(reply["created_bodies"], json!(["Neck"]));
}

#[test]
fn solid_loft_keeps_the_handlers_errors() {
    let calls = [
        json!({}),
        json!({"sections": null}),
        json!({"sections": [{"sketch": "Base"}]}),
        json!({"sections": vec![json!({"sketch": "Base"}); 51]}),
        json!({"sections": [{"sketch": true}, {"sketch": "Top"}]}),
        json!({"sections": [{"sketch": "Base", "profiles": "some"}, {"sketch": "Top"}]}),
        json!({"sections": [{"sketch": "Base", "face": [0, 0, 0]}, {"sketch": "Top"}]}),
        json!({"sections": [{"face": 5}, {"sketch": "Top"}]}),
        json!({"sections": [{"face": [0, 0, 0], "body": 1}, {"sketch": "Top"}]}),
        json!({"sections": [{"sketch": "Base", "tip": "pointed"}, {"sketch": "Top"}]}),
        json!({"sections": [{"sketch": "Base"}, {"sketch": "Tip", "point": "apex", "tip": "sharp"}]}),
        solid_loft(json!({"centerline": 5})),
        solid_loft(json!({"centerline": {"curves": "arc"}})),
        solid_loft(json!({"centerline": {"sketch": false, "curves": "arc"}})),
        solid_loft(json!({"centerline": {"sketch": "Rail", "curves": []}})),
        solid_loft(json!({"centerline": {"sketch": "Rail", "curves": vec!["a"; 1001]}})),
        solid_loft(json!({"rails": [{"curves": "arc"}]})),
        solid_loft(json!({"rail_fit": "other"})),
        solid_loft(json!({"leave": [null, {"strength": 3}]})),
        solid_loft(json!({"connectors": [[{"curve": "c", "at": -1}, {"curve": "c", "at": 1}]]})),
        solid_loft(json!({"continuity": ["g0", "g4"]})),
    ];
    let mut off = circles_for_loft(ParamCheck::Off);
    let mut strict = circles_for_loft(ParamCheck::Strict);
    for p in calls {
        let before = off.execute("solid.loft", &p).unwrap_err().to_string();
        assert_eq!(strict.execute("solid.loft", &p).unwrap_err().to_string(), before, "{p}");
        if p.get("sections").is_some() {
            assert!(!crate::schema::issues("solid.loft", &p).is_empty(), "{p}");
        }
    }
}

#[test]
fn solid_loft_checks_each_profile_id_and_rail_piece() {
    let schema = input_schema_for::<SolidLoftParams>();
    let schema = schema.as_value();
    let mut off = circles_for_loft(ParamCheck::Off);
    let mut warn = circles_for_loft(ParamCheck::Warn);
    let mut strict = circles_for_loft(ParamCheck::Strict);
    for (good, bad, key) in [
        (
            solid_loft(json!({"sections": [{"sketch": "Base", "profiles": [["c"]]}, {"sketch": "Top"}]})),
            solid_loft(json!({"sections": [{"sketch": "Base", "profiles": [["c", 123]]}, {"sketch": "Top"}]})),
            "profiles[0]",
        ),
        (
            solid_loft(json!({"rails": [{"sketch": "Rail", "curves": [{"sketch": "Rail", "curve": "arc"}]}]})),
            solid_loft(json!({"rails": [{"sketch": "Rail", "curves": [{"sketch": "Rail", "curve": "arc", "extra": 1}]}]})),
            "extra",
        ),
    ] {
        assert!(conforms(schema, schema, &good), "{good}");
        assert!(!conforms(schema, schema, &bad), "{bad}");
        strict.execute("solid.loft", &good).unwrap();
        assert!(warn.execute("solid.loft", &good).unwrap().get("param_warnings").is_none());
        assert!(off.execute("solid.loft", &bad).unwrap().get("param_warnings").is_none());
        let reply = warn.execute("solid.loft", &bad).unwrap();
        assert!(reply["param_warnings"].to_string().contains(key), "{reply}");
        let error = strict.execute("solid.loft", &bad).unwrap_err().to_string();
        assert!(error.contains(key), "{error}");
    }
}

#[test]
fn solid_loft_warns_or_refuses_unknown_keys() {
    let mut warn = circles_for_loft(ParamCheck::Warn);
    let mut strict = circles_for_loft(ParamCheck::Strict);
    let schema = output_schema_for::<FeatureResult>();
    for (p, key) in [
        (solid_loft(json!({"rail_fitt": "stretch"})), "rail_fitt"),
        (solid_loft(json!({"sections": [{"sketch": "Base", "profiels": [0]}, {"sketch": "Top"}]})), "profiels"),
        (solid_loft(json!({"rails": [{"sketch": "Rail", "curves": "arc", "extra": 1}]})), "extra"),
    ] {
        let error = strict.execute("solid.loft", &p).unwrap_err().to_string();
        assert!(error.contains(key), "{error}");
        let reply = warn.execute("solid.loft", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(reply["param_warnings"].to_string().contains(key), "{reply}");
        assert!(conforms(schema.as_value(), schema.as_value(), &reply), "{reply}");
    }
    let p = solid_loft(json!({"centerline": {"sketch": "Rail", "curves": "arc", "extra": 1}}));
    assert!(strict.execute("solid.loft", &p).unwrap_err().to_string().contains("extra"));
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

/// A point of an edge list that cannot be read (text for a number, two numbers for three) is
/// refused, whatever the check: skipped, the surface was made from the edges left.
#[test]
fn an_edge_point_that_cannot_be_read_is_refused_not_skipped() {
    let z = |x: f64| 50.0 - (1600.0 - x * x).sqrt();
    // The rim the shell fixture patches, with one more point written as text.
    let rim = json!([[14, 0, z(14.0)], [0, 14, z(0.0)], [-14, 0, z(-14.0)], [0, -14, z(0.0)], "top"]);
    let good = json!([5, 0, 10]);
    // A flat surface and a line 20 mm over its near edge, for a loft between the two.
    fn sheet_and_line(level: ParamCheck) -> Session {
        let mut s = sheet(level);
        let plane = json!({"origin": [0, 0, 20], "x_dir": [1, 0, 0], "y_dir": [0, 1, 0]});
        for (id, p) in [
            ("sketch.create", json!({"name": "B", "plane": plane})),
            ("sketch.line", json!({"points": [[0, 0], [10, 0]], "ids": ["b"]})),
            ("sketch.finish", json!({})),
        ] {
            s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        }
        s
    }
    let cases: Vec<(fn(ParamCheck) -> Session, &str, Value, &str)> = vec![
        (
            sheet,
            "surface.extend",
            json!({"body": "Sheet", "edges": [[10, 5, 0], ["0", "5", "0"]], "distance": 5}),
            "`edges` must list points on the edges to extend",
        ),
        (
            sheet,
            "surface.extend",
            json!({"body": "Sheet", "edges": [[10, 5, 0], [5, 0]], "distance": 5}),
            "`edges` must list points on the edges to extend",
        ),
        (shell, "surface.patch", json!({"edges": rim, "body": "Saddle"}), "`edges` must list points [x, y, z] on a closed loop of a body's edges"),
        (
            cube,
            "surface.blend",
            json!({"from": {"body": "Box", "edges": [good, "top"]}, "to": {"body": "Box", "edges": [[5, 0, 0]]}}),
            "`from.edges`: a point must be [x, y, z]",
        ),
        (
            cube,
            "surface.blend",
            json!({"from": {"body": "Box", "edges": [good]}, "to": {"body": "Box", "edges": [[5, 0, 0], [5]]}}),
            "`to.edges`: a point must be [x, y, z]",
        ),
        (
            sheet_and_line,
            "surface.loft",
            loft_of(json!({"body": "Sheet", "edges": [[5, 0, 0], "top"]})),
            "`sections.edges` must list 1 to 10000 points on the edges of a chain",
        ),
    ];
    let mut wrong = Vec::new();
    for (fixture, id, p, message) in cases {
        let mut s = fixture(ParamCheck::Off);
        let before = s.doc.features.len();
        match s.execute(id, &p) {
            Err(e) if e.to_string().contains(message) && s.doc.features.len() == before => {}
            other => wrong.push(format!("{id} {p}: {}", other.map(|r| r.to_string()).unwrap_or_else(|e| e.to_string()))),
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// `surface-extend-curved-split-far-rim-0.69.0.sc` was saved by the SolidCraft 0.69.0 release
/// CLI: a curved half-cylinder (`R = 10, z = 0..10`) sewn along its top rim `z = 10` to two
/// quarter-cylinders (splitting its far rim into two edges), then extended `5 mm` along its free
/// bottom rim (`z = 0`), saved at `785.3981633974483 mm²` with 3 faces and 10 edges (#34349).
/// Opened now, the recheck keeps the exact same area, face count, and 10 split edges without
/// reporting that the body came out differently.
#[test]
fn a_curved_surface_extend_with_split_far_rim_saved_by_0_69_0_open_and_rechecks_as_saved() {
    let saved_area = 785.3981633974483;
    let measure = |s: &mut Session| {
        let m = s.execute("inspect.measure", &json!({"bodies": ["Shell"]})).unwrap();
        let b = &m["bodies"][0];
        (b["area_mm2"].as_f64().unwrap(), b["kernel"]["faces"].as_u64().unwrap(), b["kernel"]["edges"].as_u64().unwrap())
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-extend-curved-split-far-rim-0.69.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    opened.execute("doc.open", &json!({"path": path})).unwrap();
    let (a0, f0, e0) = measure(&mut opened);
    assert!((a0 - saved_area).abs() < 1e-6 && f0 == 3 && e0 == 10, "shown as saved: area={a0} faces={f0} edges={e0}");
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "unchanged split-far-rim extend should not warn: {said:?}");
    let (a1, f1, e1) = measure(&mut opened);
    assert!((a1 - saved_area).abs() < 1e-6 && f1 == 3 && e1 == 10, "recheck unchanged: area={a1} faces={f1} edges={e1}");
}

/// Regression for #34349 review: an imported cylinder (r = 5.3248, h = 19.609, free rim vertex at
/// -25.1 deg, lid vertex at -26.1 deg) extended 7.8436 mm with Curvature and then Offset on the
/// wall, saved by 0.70.0. Trying the no-split extend first preserves `main`'s face order and names
/// so `OffsetSurface1` rebuilds cleanly with no warning.
#[test]
fn a_lidded_cylinder_curvature_extend_and_offset_saved_by_0_70_0_opens_without_warning() {
    let shell_area = 1007.5486747993177;
    let offset_area = 1090.9633160419376;
    let measure = |s: &mut Session, body: &str| {
        let m = s.execute("inspect.measure", &json!({"bodies": [body]})).unwrap();
        let b = &m["bodies"][0];
        (b["area_mm2"].as_f64().unwrap(), b["kernel"]["faces"].as_u64().unwrap(), b["kernel"]["edges"].as_u64().unwrap())
    };
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures/surface-extend-lidded-wall-offset-0.70.0.sc");
    let mut opened = crate::session();
    opened.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
    opened.execute("doc.open", &json!({"path": path})).unwrap();
    let said = opened.settle_recheck(true).join(" ");
    assert!(said.is_empty(), "lidded cylinder curvature extend + offset saved by 0.70.0 must open without warning: {said:?}");
    let (sa, sf, se) = measure(&mut opened, "Shell");
    assert!((sa - shell_area).abs() < 1e-6 && sf == 2 && se == 4, "Shell changed: area={sa} faces={sf} edges={se}");
    let (oa, of, oe) = measure(&mut opened, "Body1");
    assert!((oa - offset_area).abs() < 1e-6 && of == 1 && oe == 4, "Offset Body1 changed: area={oa} faces={of} edges={oe}");
}

// Stitch's `stays_surface` (#34050): the closed surface body it keeps is trimmed, thickened,
// matched and weighed as a surface. These need only the public API, so they are here and not
// in the library's own tests.
mod stays_surface {
    use serde_json::{Value, json};

    use crate::Session;

    fn run(s: &mut Session, c: &str, p: Value) -> Value {
        s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"))
    }

    fn volume(s: &Session, name: &str) -> f64 {
        let st = s.world_state().unwrap();
        solidcraft_kernel::measure(&st.body(name).unwrap().body).unwrap().volume
    }

    fn area(s: &Session, name: &str) -> f64 {
        solidcraft_kernel::measure(&s.world_state().unwrap().body(name).unwrap().body).unwrap().area
    }

    /// The four walls (W) and two end patches (B, Top) of a 20 mm cube, made in the active component.
    fn tube_and_ends(s: &mut Session) {
        run(s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.extrude", json!({"sketch": "S", "distance": 20, "body_name": "W"}));
        run(s, "surface.patch", json!({"sketch": "S", "body_name": "B"}));
        run(s, "sketch.create", json!({"plane": "XY", "offset": 20, "name": "T"}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": "T", "body_name": "Top"}));
    }

    /// The closed surface body `stays_surface` keeps is worked on as a surface: a cutting surface at
    /// z = 8, or a mutual trim with it, leaves its bottom and four walls 8 high,
    /// 400 + 4 · 20 · 8 = 1040 (the other surface its 400 inside the walls); thickened half a
    /// millimetre each way it is a hollow box, 21³ - 19³ = 2402. The solid the option left out
    /// makes is still no surface to trim.
    #[test]
    fn a_stitch_kept_a_surface_is_trimmed_and_thickened_as_one() {
        let build = |stays_surface: bool| {
            let mut s = Session::default();
            tube_and_ends(&mut s);
            run(&mut s, "surface.stitch", json!({"bodies": ["W", "B", "Top"], "stays_surface": stays_surface}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 8, "name": "K"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [-5, -5], "p1": [25, 25]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "surface.patch", json!({"sketch": "K", "body_name": "Knife"}));
            s
        };
        let by_sheet = json!({"body": "W", "tool": {"body": "Knife"}, "keep": [10, 10, 0]});
        let mutual = json!({"body": "W", "keep": [10, 10, 0], "with": "Knife", "keep_with": [10, 10, 8]});
        for (trim, knife) in [(&by_sheet, 900.0), (&mutual, 400.0)] {
            let mut s = build(true);
            run(&mut s, "surface.trim", trim.clone());
            assert!((area(&s, "W") - 1040.0).abs() < 1040.0 * 1e-9, "{trim}: {}", area(&s, "W"));
            assert!((area(&s, "Knife") - knife).abs() < knife * 1e-9, "{trim}: {}", area(&s, "Knife"));
            let b = s.world_state().unwrap().body("W").unwrap().clone();
            assert_eq!((b.is_surface(), b.is_closed_sheet(), b.body.open_edge_count().unwrap()), (true, false, 4), "{trim}");
            assert!(build(false).execute("surface.trim", trim).is_err(), "{trim}: a solid");
        }
        // Surface Fillet and Chamfer take it as the surface they need beside a solid.
        let round = json!({"a": {"body": "W", "point": [20, 10, 10]}, "b": {"body": "Block", "point": [40, 10, 10]}, "radius": 1});
        for stays_surface in [true, false] {
            let mut s = build(stays_surface);
            run(&mut s, "solid.box", json!({"corner": [40, 0, 0], "length": 5, "width": 20, "height": 20, "body_name": "Block"}));
            let refused = s.execute("surface.fillet", &round).err().map(|e| e.to_string()).unwrap_or_default();
            assert_eq!(refused.contains("are both solids"), !stays_surface, "{refused}");
        }
        let mut s = build(true);
        run(&mut s, "surface.thicken", json!({"bodies": ["W"], "thickness": 1, "symmetric": true, "operation": "new_body", "body_name": "Wall"}));
        assert!((volume(&s, "Wall") - 2402.0).abs() < 2402.0 * 1e-7, "{}", volume(&s, "Wall"));
    }

    /// Match rebuilds the top (z = 20, x and y from 0 to 20) of a closed surface body `stays_surface`
    /// kept, its side x = 20 moved to the edge x = 25 of a sheet in the same plane: the flat 25 x 20
    /// = 500 mm². It keeps that face alone, and says that the other five are gone. The solid the same
    /// surfaces make is refused.
    #[test]
    fn a_stitch_kept_a_surface_is_matched_as_one() {
        for stays_surface in [true, false] {
            let mut s = Session::default();
            tube_and_ends(&mut s);
            run(&mut s, "surface.stitch", json!({"bodies": ["W", "B", "Top"], "stays_surface": stays_surface}));
            run(&mut s, "sketch.create", json!({"plane": "XY", "offset": 20, "name": "N"}));
            run(&mut s, "sketch.rectangle.two_point", json!({"p0": [25, 0], "p1": [35, 20]}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "surface.patch", json!({"sketch": "N", "body_name": "Next"}));
            let to_next = json!({"body": "W", "faces": [[10, 10, 20]], "target": "Next", "edges": [[25, 10, 20]], "order": "g1"});
            if !stays_surface {
                assert!(s.execute("surface.match", &to_next).is_err(), "a solid is not matched");
                continue;
            }
            let reply = run(&mut s, "surface.match", to_next);
            assert!(reply["warning"].as_str().is_some_and(|w| w.contains("loses its other faces (5)")), "{reply}");
            assert!((area(&s, "W") - 500.0).abs() < 500.0 * 1e-6, "{}", area(&s, "W"));
            let b = s.world_state().unwrap().body("W").unwrap().clone();
            assert_eq!((b.is_surface(), b.is_closed_sheet(), b.body.face_count()), (true, false, 1));
        }
    }

    /// The bill of materials and the component's physical properties weigh a closed surface body as
    /// they do an open one: nothing. The solid the same surfaces make weighs its 8000 mm³.
    #[test]
    fn a_stitch_kept_a_surface_weighs_nothing() {
        for stays_surface in [true, false] {
            let mut s = Session::default();
            run(&mut s, "component.create", json!({"name": "Can"}));
            tube_and_ends(&mut s);
            run(&mut s, "surface.stitch", json!({"bodies": ["W", "B", "Top"], "stays_surface": stays_surface}));
            run(&mut s, "component.activate", json!({"component": 0}));
            let list = run(&mut s, "assembly.bom", json!({"mass": true}));
            let row = &list["rows"][0];
            assert_eq!(row["definition"], "Can", "{list}");
            let mass = row["mass_g"].as_f64().unwrap();
            assert!(if stays_surface { mass.abs() < 1e-9 } else { mass > 1.0 }, "{stays_surface}: {list}");
            let total = run(&mut s, "component.properties", json!({"component": "Can"}))["total"].clone();
            let grams = total["mass_g"].as_f64().unwrap();
            assert!((grams - mass).abs() <= 1e-9 * mass.max(1.0), "{stays_surface}: {total}, the list {mass}");
            assert_eq!(total["open_bodies_skipped"], u64::from(stays_surface), "{total}");
        }
    }
}

// Stitch's `faced` (#39001): the side an open sheet faces, read off a one-sided Thicken of it.
mod stitch_side {
    use std::path::Path;

    use serde_json::{Value, json};
    use solidcraft_doc::Document;

    use crate::Session;

    fn run(s: &mut Session, c: &str, p: Value) -> Value {
        s.execute(c, &p).unwrap_or_else(|e| panic!("{c}: {e}"))
    }

    /// The surface body `P<name>`: the flat rectangle x `x`…`x + 10`, y 0…10 in XY, facing up
    /// unless `down`.
    fn patch(s: &mut Session, name: &str, x: f64, down: bool) {
        run(s, "sketch.create", json!({"plane": "XY", "name": name}));
        run(s, "sketch.rectangle.two_point", json!({"p0": [x, 0], "p1": [x + 10.0, 10]}));
        run(s, "sketch.finish", json!({}));
        run(s, "surface.patch", json!({"sketch": name, "body_name": format!("P{name}")}));
        if down {
            run(s, "surface.reverse_normal", json!({"body": format!("P{name}")}));
        }
    }

    /// The bounds in z of body `name`.
    fn heights(s: &Session, name: &str) -> (f64, f64) {
        let st = s.world_state().unwrap();
        let b = solidcraft_kernel::measure(&st.body(name).unwrap().body).unwrap().bbox;
        (b.min.z, b.max.z)
    }

    /// The side of the flat sheet in z = 0 the 1 mm wall `name` was thickened to: up, or down.
    #[track_caller]
    fn up(s: &Session, name: &str) -> bool {
        let (low, high) = heights(s, name);
        let up = high > 0.5;
        let want = if up { (0.0, 1.0) } else { (-1.0, 0.0) };
        assert!((low - want.0).abs() < 1e-6 && (high - want.1).abs() < 1e-6, "{name}: {low} to {high}");
        up
    }

    /// The Stitch `name` as a saved design holds its `faced`.
    fn saved_faced(s: &Session, name: &str) -> Option<bool> {
        let v: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        let f = v["features"].as_array().unwrap().iter().find(|f| f["name"] == name).unwrap().clone();
        assert_eq!(f["type"], "stitch");
        f.get("faced").map(|v| v.as_bool().unwrap())
    }

    /// The design as one saved before `faced` holds it, opened.
    fn before_faced(s: &Session) -> Session {
        let mut v: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        for f in v["features"].as_array_mut().unwrap() {
            f.as_object_mut().unwrap().remove("faced");
        }
        Session::new(Document::from_json(&v.to_string()).unwrap())
    }

    fn reopened(s: &Session) -> Session {
        Session::new(Document::from_json(&s.doc.to_json()).unwrap())
    }

    /// Three squares in a row, the first facing up and the other two down, stitched (`extra`
    /// added to the call) and thickened by 1 mm on one side.
    fn row(extra: Value) -> Session {
        let mut s = Session::default();
        for (name, x, down) in [("A", 0.0, false), ("B", 10.0, true), ("C", 20.0, true)] {
            patch(&mut s, name, x, down);
        }
        let mut stitch = json!({"bodies": ["PA", "PB", "PC"], "allow_open": true, "name": "Sew"});
        stitch.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        run(&mut s, "surface.stitch", stitch);
        run(&mut s, "surface.thicken", json!({"bodies": ["PA"], "thickness": "1 mm", "body_name": "Part"}));
        s
    }

    /// Edit Feature's call: the Stitch dialog's own fields, `faced` not among them.
    fn redefine(s: &mut Session, tolerance: &str) {
        let params = json!({"bodies": ["PA", "PB", "PC"], "tolerance": tolerance});
        run(s, "timeline.redefine", json!({"feature": "Sew", "command": "surface.stitch", "params": params}));
    }

    /// A new Stitch saves `faced` and its open sheet faces its first patch's way, though the two
    /// others face down: the wall goes up. One without it (saved before, or asked for with
    /// `false`) faces the way most of its patches do: the wall goes down. Each keeps its side
    /// through Edit Feature, a recompute, undo and a reopening.
    #[test]
    fn a_new_stitch_faces_its_first_patchs_way_and_a_saved_one_keeps_its_side() {
        let new = row(json!({}));
        assert_eq!(saved_faced(&new, "Sew"), Some(true));
        let old = before_faced(&new);
        assert_eq!(saved_faced(&old, "Sew"), None);
        for (what, mut s, faced) in [("new", new, true), ("saved before", old, false), ("asked for", row(json!({"faced": false})), false)] {
            let check = |s: &Session, when: &str| {
                assert_eq!(up(s, "Part"), faced, "{what}, {when}");
                assert_eq!(saved_faced(s, "Sew"), faced.then_some(true), "{what}, {when}");
            };
            check(&s, "made");
            redefine(&mut s, "0.01 mm");
            check(&s, "redefined");
            run(&mut s, "timeline.edit", json!({"feature": "Sew", "set": {"tolerance": "0.02 mm"}}));
            check(&s, "edited");
            run(&mut s, "edit.undo", json!({}));
            run(&mut s, "timeline.compute_all", json!({}));
            check(&s, "undone and computed");
            check(&reopened(&s), "reopened");
        }
    }

    /// An edit that does not say the side keeps it, however it is written: with the command's
    /// name in other letters, and with null for the side.
    #[test]
    fn an_edit_that_leaves_the_side_open_keeps_it() {
        for (made, faced) in [(row(json!({})), true), (before_faced(&row(json!({}))), false)] {
            for (command, side) in
                [("SURFACE.STITCH", json!({})), ("surface.stitch", json!({"faced": null})), ("Surface.Stitch", json!({"faced": null}))]
            {
                let mut s = Session::new(Document::from_json(&made.doc.to_json()).unwrap());
                let mut params = json!({"bodies": ["PA", "PB", "PC"], "tolerance": "0.02 mm"});
                params.as_object_mut().unwrap().extend(side.as_object().unwrap().clone());
                run(&mut s, "timeline.redefine", json!({"feature": "Sew", "command": command, "params": params}));
                assert_eq!(up(&s, "Part"), faced, "{command} {side}");
                assert_eq!(saved_faced(&s, "Sew"), faced.then_some(true), "{command} {side}");
            }
        }
    }

    /// The side can be changed on a saved Stitch by asking for it, a new Stitch in an old design
    /// follows its first patch, and a value that is no truth value is refused.
    #[test]
    fn a_saved_stitch_takes_the_new_side_when_asked() {
        let mut s = before_faced(&row(json!({})));
        for (name, x, down) in [("D", 50.0, false), ("E", 60.0, true), ("F", 70.0, true)] {
            patch(&mut s, name, x, down);
        }
        run(&mut s, "surface.stitch", json!({"bodies": ["PD", "PE", "PF"], "allow_open": true, "name": "New"}));
        run(&mut s, "surface.thicken", json!({"bodies": ["PD"], "thickness": "1 mm", "body_name": "Beside"}));
        assert!(!up(&s, "Part") && up(&s, "Beside"));
        let params = json!({"bodies": ["PA", "PB", "PC"], "faced": true});
        run(&mut s, "timeline.redefine", json!({"feature": "Sew", "command": "surface.stitch", "params": params}));
        assert!(up(&s, "Part"));
        assert_eq!(saved_faced(&s, "Sew"), Some(true));
        let err = s.execute("surface.stitch", &json!({"bodies": ["PA"], "faced": "yes"})).unwrap_err().to_string();
        assert!(err.contains("faced"), "{err}");
    }

    /// A lofted strip facing up with a sheet of two patches facing down stitched on to it. The
    /// copies a mirror and a pattern of the loft and the Stitch make face the way the Stitch's
    /// own sheet does, on the strip's side for a new Stitch and on the two patches' for one saved
    /// before `faced`; and so does the sheet of the pasted features.
    #[test]
    fn copies_of_a_stitch_keep_its_side() {
        let mut s = Session::default();
        run(&mut s, "sketch.create3d", json!({"name": "L"}));
        run(&mut s, "sketch.line3d", json!({"points": [[5, 0, 0], [5, 10, 0]]}));
        run(&mut s, "sketch.line3d", json!({"points": [[15, 0, 0], [15, 10, 0]]}));
        run(&mut s, "sketch.finish", json!({}));
        let sections = json!([{"sketch": "L", "curves": ["w1"]}, {"sketch": "L", "curves": ["w2"]}]);
        run(&mut s, "surface.loft", json!({"sections": sections, "body_name": "PA", "name": "Strip"}));
        patch(&mut s, "B", 15.0, true);
        patch(&mut s, "C", 25.0, true);
        run(&mut s, "surface.stitch", json!({"bodies": ["PB", "PC"], "allow_open": true, "name": "Pre"}));
        run(&mut s, "surface.stitch", json!({"bodies": ["PA", "PB"], "allow_open": true, "name": "Sew"}));
        let mut old: Value = serde_json::from_str(&s.doc.to_json()).unwrap();
        for f in old["features"].as_array_mut().unwrap().iter_mut().filter(|f| f["type"] == "stitch") {
            f.as_object_mut().unwrap().remove("faced");
        }
        let old = old.to_string();
        let features: Vec<String> = s.doc.features.iter().map(|f| f.name.clone()).collect();
        for (design, faced) in [(s.doc.to_json(), true), (old, false)] {
            for (command, params) in [
                ("solid.mirror", json!({"features": ["Strip", "Sew"], "plane": "YZ"})),
                ("solid.pattern.rectangular", json!({"features": ["Strip", "Sew"], "dir1": [0, 1, 0], "count1": 2, "spacing1": 20})),
                ("timeline.paste", json!({})),
            ] {
                let mut s = Session::new(Document::from_json(&design).unwrap());
                if command == "timeline.paste" {
                    run(&mut s, "timeline.copy", json!({"features": features}));
                }
                run(&mut s, command, params);
                let sheets: Vec<String> = s.world_state().unwrap().bodies.iter().map(|b| b.name.clone()).collect();
                assert_eq!(sheets.len(), 2, "{command}: {sheets:?}");
                for (k, sheet) in sheets.iter().enumerate() {
                    let wall = format!("Wall{k}");
                    assert_eq!(s.world_state().unwrap().body(sheet).unwrap().body.face_count(), 3, "{command}: {sheet}");
                    run(&mut s, "surface.thicken", json!({"bodies": [sheet], "thickness": "1 mm", "body_name": wall}));
                    assert_eq!(up(&s, &wall), faced, "{command}, faced {faced}: {sheet}");
                }
            }
        }
    }

    /// The design at `path` opened as the app opens it, shown as saved, then rebuilt: the rebuild
    /// says nothing, and no body is kept as it was saved (as a base feature), so the design holds
    /// the features it was saved with and its bodies are this build's.
    #[track_caller]
    fn opened_and_rebuilt(path: &Path) -> Session {
        let mut s = crate::session();
        s.open_stale = Some(Box::new(|_| panic!("nothing view-only is shown")));
        run(&mut s, "doc.open", json!({"path": path}));
        let features = |s: &Session| s.doc.features.iter().map(|f| f.name.clone()).collect::<Vec<_>>();
        let saved = features(&s);
        let said = s.settle_recheck(true);
        assert!(said.is_empty(), "{path:?}: {said:?}");
        assert_eq!(features(&s), saved, "{path:?}");
        s
    }

    /// The design `file` saved by SolidCraft 0.71.0, opened and rebuilt ([`opened_and_rebuilt`]):
    /// its body `Part` reaches down to `low`, and does after every feature is computed again,
    /// `edit` is made and the design is saved and opened.
    #[track_caller]
    fn keeps_its_part(file: &str, low: f64, edit: impl Fn(&mut Session)) {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/fixtures").join(file);
        let mut s = opened_and_rebuilt(&path);
        let check = |s: &Session, when: &str| {
            let (at, _) = heights(s, "Part");
            assert!((at - low).abs() < 1e-6, "{file}, {when}: down to {at}, not {low}");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{file}, {when}: {:?}", s.model.results);
        };
        check(&s, "opened");
        run(&mut s, "timeline.compute_all", json!({}));
        check(&s, "computed again");
        edit(&mut s);
        check(&s, "edited");
        let dir = tempfile::tempdir().unwrap();
        let saved = dir.path().join("again.sc");
        run(&mut s, "file.save", json!({"path": saved}));
        let mut s = opened_and_rebuilt(&saved);
        run(&mut s, "timeline.compute_all", json!({}));
        check(&s, "saved and opened again");
    }

    /// `stitch-first-patch-outnumbered-0.71.0.sc` was saved by the SolidCraft 0.71.0 release CLI:
    /// three 10 mm squares in a row, the first facing up and the other two down, stitched with
    /// the first one first and `allow_open`, and thickened by 1 mm on one side. The part lies
    /// below the sheet there (z -1 to 0), and does here, whatever is done to the Stitch.
    #[test]
    fn a_stitched_sheet_saved_by_0_71_0_is_thickened_on_the_same_side() {
        keeps_its_part("stitch-first-patch-outnumbered-0.71.0.sc", -1.0, |s| {
            assert_eq!(saved_faced(s, "Sew"), None);
            redefine(s, "0.01 mm");
            assert_eq!(saved_faced(s, "Sew"), None);
            assert!(!up(s, "Part"));
        });
    }

    /// `trim-stitch-first-surface-outnumbered-0.71.0.sc` was saved by the SolidCraft 0.71.0
    /// release CLI: a floor facing up and a wall of two patches trimmed by each other and sewn
    /// into the floor by the Trim's own `stitch`, the wall facing so that the floor is the one
    /// turned over, then thickened by 1 mm: below the floor (z -1). A Trim sews its sheet facing
    /// the way most of its faces do, as it did.
    #[test]
    fn a_trim_that_stitches_saved_by_0_71_0_is_thickened_on_the_same_side() {
        keeps_its_part("trim-stitch-first-surface-outnumbered-0.71.0.sc", -1.0, |s| {
            run(s, "timeline.edit", json!({"feature": "Thicken1", "set": {"thickness": "1.0 mm"}}));
        });
    }
}
