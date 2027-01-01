use serde_json::Value;
use solidcraft_derive::json;

use super::{BoundaryFillParams, CoilParams, EmbossParams, RemoveParams, ReplaceFaceParams, RibParams};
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

/// An L bracket, `L` (a 40 × 20 × 5 base and a 5 × 20 × 40 wall), and `RibSketch` on its middle
/// plane with one line, `l1`, across the inside corner: a rib or web there fills a triangle.
fn bracket(level: ParamCheck) -> Session {
    session(
        level,
        &[
            ("solid.box", json!({"length": 40, "width": 20, "height": 5, "corner": [0, 0, 0], "body_name": "L"})),
            ("solid.box", json!({"length": 5, "width": 20, "height": 40, "corner": [0, 0, 0], "operation": "join"})),
            ("sketch.create", json!({"plane": {"origin": [0, 10, 0], "x_dir": [1, 0, 0], "y_dir": [0, 0, 1]}, "name": "RibSketch"})),
            ("sketch.line", json!({"points": [[5, 25], [25, 5]], "ids": ["l1"]})),
            ("sketch.finish", json!({})),
        ],
    )
}

/// A straight path clear of its support. The diagonal on the L bracket
/// starts against the wall, so a tilted cap can start inside the part.
fn above_plate(level: ParamCheck) -> Session {
    session(
        level,
        &[
            ("solid.box", json!({"corner":[0,0,-5],"length":40,"width":40,"height":5})),
            ("sketch.create", json!({"plane":"XY","offset":10,"name":"RibSketch"})),
            ("sketch.line", json!({"points":[[10,10],[30,10]],"ids":["l1"]})),
            ("sketch.finish", json!({})),
        ],
    )
}

/// Two 20 mm cubes, `A` and `B`, overlapping where 10 ≤ x ≤ 20.
fn boxes(level: ParamCheck) -> Session {
    session(
        level,
        &[
            ("solid.box", json!({"length": 20, "width": 20, "height": 20, "body_name": "A"})),
            ("solid.box", json!({"corner": [10, 0, 0], "length": 20, "width": 20, "height": 20, "body_name": "B"})),
        ],
    )
}

/// `Section`, a 1 mm square 10 mm from the Z axis on a plane through it, to coil.
fn coil_section(level: ParamCheck) -> Session {
    session(
        level,
        &[
            ("sketch.create", json!({"plane": "YZ", "name": "Section"})),
            ("sketch.rectangle.two_point", json!({"p0": [10, -0.5], "p1": [11, 0.5]})),
            ("sketch.finish", json!({})),
        ],
    )
}

fn coil() -> Value {
    json!({"diameter": 40, "revolutions": 2, "pitch": 8, "section_size": 4})
}

/// `Sleeve`, a cylinder, and `Badge`, a rectangle on the plane touching it at Y = 10.
fn badge(level: ParamCheck) -> Session {
    session(
        level,
        &[
            ("solid.cylinder", json!({"radius": 10, "height": 20, "body_name": "Sleeve"})),
            ("sketch.create", json!({"name": "Badge", "plane": {"origin": [0, 10, 0], "x_dir": [-1, 0, 0], "y_dir": [0, 0, 1]}})),
            ("sketch.rectangle.two_point", json!({"p0": [-2, 5], "p1": [2, 10]})),
            ("sketch.finish", json!({})),
        ],
    )
}

fn emboss() -> Value {
    json!({"sketch": "Badge", "face": [0, 10, 7.5], "depth": 1})
}

fn rib() -> Value {
    json!({"sketch": "RibSketch", "curves": ["l1"], "thickness": 4})
}

/// `base` with `key` set to `value`.
fn with(base: &Value, key: &str, value: Value) -> Value {
    let mut p = base.clone();
    p[key] = value;
    p
}

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<RibParams>(),
        &[
            "body_name",
            "body_names",
            "copies_keep_side",
            "curves",
            "depth",
            "direction",
            "draft",
            "end_mode",
            "end_offset",
            "extend",
            "fillet",
            "flip",
            "growth",
            "name",
            "operation",
            "participants",
            "pull",
            "sketch",
            "start_mode",
            "start_offset",
            "symmetric",
            "thickness",
            "thickness_at",
            "thickness_side",
            "touching",
            "whole_curves",
        ],
    );
    assert_keys(input_schema_for::<RemoveParams>(), &["bodies", "body_features", "body_name", "body_names", "name", "participants"]);
    assert_keys(
        input_schema_for::<EmbossParams>(),
        &[
            "angle",
            "body_name",
            "body_names",
            "depth",
            "face",
            "mode",
            "name",
            "offset_x",
            "offset_y",
            "participants",
            "profiles",
            "sketch",
            "target_features",
            "targets",
        ],
    );
    assert_keys(
        input_schema_for::<BoundaryFillParams>(),
        &[
            "body_name",
            "body_names",
            "cells",
            "component_name",
            "name",
            "new_component",
            "operation",
            "participants",
            "planes",
            "remove_tools",
            "tool_features",
            "tools",
            "touching",
        ],
    );
    assert_keys(
        input_schema_for::<CoilParams>(),
        &[
            "all_bodies_touched",
            "axis",
            "base",
            "body_name",
            "body_names",
            "clockwise",
            "component_name",
            "diameter",
            "end_cut",
            "height",
            "height_measure",
            "keep_removed",
            "name",
            "new_component",
            "operation",
            "participants",
            "pitch",
            "profiles",
            "reversed",
            "revolutions",
            "section",
            "section_position",
            "section_size",
            "sketch",
            "start_angle",
            "target_features",
            "targets",
            "turns",
        ],
    );
}

#[test]
fn coil_axis_contract_accepts_directions_and_revolve_references() {
    let schema = input_schema_for::<CoilParams>();
    for axis in [
        json!("X"),
        json!(" y "),
        json!("z"),
        json!([1, 2, 3]),
        json!({"x": 1, "y": 2, "z": 3}),
        json!("Helix axis"),
        json!("@origin/1/X"),
        json!({"dir": [0, 0, 1]}),
        json!({"origin": ["offset = 10 mm", 0, 0], "dir": [0, 1, 0]}),
        json!({"curve": "l1"}),
        json!({"sketch": "Section", "curve": "l1"}),
        json!({"type": "sketch_line", "sketch": "Section", "curve": "l1"}),
        json!({"edge": [10, 0, 0]}),
        json!({"face": [10, 0, 0]}),
        json!({"type": "edge", "at": [10, 0, 0]}),
        json!({"type": "face", "at": [10, 0, 0]}),
        json!({"type": "sketch_axis", "axis": "x"}),
        json!({"type": "sketch_axis", "axis": "y"}),
        json!({"type": "world", "axis": "Y"}),
        json!({"type": "placed_edge", "body": "Stock", "path": [4], "at": [10, 0, 0], "name": "F5:top|F5:side"}),
    ] {
        let p = with(&coil(), "axis", axis.clone());
        let parsed: CoilParams = serde_json::from_value(p.clone()).unwrap();
        assert_eq!(parsed.axis.unwrap().0, axis);
        assert!(conforms(schema.as_value(), schema.as_value(), &p), "{p}");
    }
    for axis in [json!(null), json!(""), json!(" \t\n"), json!([0, 0, 0]), json!([1, 2]), json!({"x": 1}), json!(true), json!(7)] {
        let p = with(&coil(), "axis", axis.clone());
        let error = serde_json::from_value::<CoilParams>(p).unwrap_err().to_string();
        let original = serde_json::from_value::<crate::schema::AxisDir>(axis).unwrap_err().to_string();
        assert!(error.contains(&original), "{error} does not preserve {original}");
    }
    assert!(serde_json::from_value::<CoilParams>(coil()).unwrap().axis.is_none());
    for axis in [
        json!({"origin": [0, 0, 0]}),
        json!({"dir": [1, 0]}),
        json!({"curve": 7}),
        json!({"edge": [1, 2]}),
        json!({"face": null}),
        json!({"type": "sketch_axis", "axis": "z"}),
        json!({"type": "sketch_axis"}),
        json!({"type": "world", "axis": "y"}),
        json!({"type": "world"}),
    ] {
        let error = serde_json::from_value::<CoilParams>(with(&coil(), "axis", axis.clone())).unwrap_err().to_string();
        let original = serde_json::from_value::<crate::schema::RevolveAxis>(axis).unwrap_err().to_string();
        assert!(error.contains(&original), "{error} does not preserve {original}");
    }
}

#[test]
fn coil_axis_contract_rejects_malformed_tags_with_other_axis_fields() {
    let schema = input_schema_for::<CoilParams>();
    for axis in [
        json!({"type": "sketch_axis", "axis": "z", "curve": "l1"}),
        json!({"type": "sketch_axis", "curve": "l1", "dir": [0, 1, 0]}),
        json!({"type": "sketch_axis", "axis": "y", "edge": null}),
        json!({"type": "world", "axis": "x", "curve": "l1"}),
        json!({"type": "world", "curve": "l1"}),
        json!({"type": "world", "axis": "X", "face": [0, 0]}),
        json!({"edge": null, "curve": "l1"}),
        json!({"face": [0, 0], "curve": "l1"}),
        json!({"type": "placed_edge", "curve": "l1"}),
        json!({"type": "placed_edge", "dir": [0, 1, 0]}),
        json!({"type": "placed_edge", "x": 0, "y": 1, "z": 0}),
    ] {
        let params = with(&coil(), "axis", axis);
        assert!(serde_json::from_value::<CoilParams>(params.clone()).is_err(), "{params}");
        assert!(!conforms(schema.as_value(), schema.as_value(), &params), "{params}");
    }
}

#[test]
fn coil_reverse_contract_is_independent_of_clockwise() {
    let schema = input_schema_for::<CoilParams>();
    for reversed in [false, true] {
        for clockwise in [false, true] {
            let p = with(&with(&coil(), "reversed", json!(reversed)), "clockwise", json!(clockwise));
            let parsed: CoilParams = serde_json::from_value(p.clone()).unwrap();
            assert_eq!(parsed.reversed, Some(reversed));
            assert_eq!(parsed.clockwise, Some(clockwise));
            assert!(conforms(schema.as_value(), schema.as_value(), &p), "{p}");
        }
    }
    assert!(serde_json::from_value::<CoilParams>(coil()).unwrap().reversed.is_none());
    for value in [json!(null), json!("true"), json!(1), json!([])] {
        let p = with(&coil(), "reversed", value);
        assert!(serde_json::from_value::<CoilParams>(p.clone()).is_err(), "{p}");
        assert!(!conforms(schema.as_value(), schema.as_value(), &p), "{p}");
        let messages: Vec<String> = crate::schema::issues("solid.coil", &p).into_iter().map(|issue| issue.message).collect();
        assert_eq!(messages, ["`reversed` must be true or false"], "{p}");
    }
}

/// As `assert_strict_keeps_todays_errors`, on the design `fixture` makes: for the calls that need
/// the sketch's curve or the bodies to get past the handler's first checks.
fn assert_strict_keeps_errors_on(fixture: fn(ParamCheck) -> Session, cases: &[(&str, Value)]) {
    let base = fixture(ParamCheck::Off);
    crate::run_parallel(cases.len(), |i| {
        let (id, ref p) = cases[i];
        let error = |level: ParamCheck| {
            let mut s = base.scratch();
            s.param_check = level;
            s.execute(id, p).err().map(|e| e.to_string())
        };
        let off = error(ParamCheck::Off);
        assert!(off.is_some(), "{id} {p} should fail today");
        assert_eq!(error(ParamCheck::Strict), off, "{id} {p}");
    });
}

/// #12655: a `null` or empty `curves`, `bodies`, `tools` or `cells`, which the handlers refuse,
/// is refused by the contracts too, with the handlers' messages. So the check (warn, strict, MCP
/// validation, batch preflight) catches it before the handler runs. Only a key left out goes on
/// to the handler, for its own message.
#[test]
fn the_contracts_refuse_null_and_empty_where_the_handlers_do() {
    let curves = "`curves` must list 1…1000 sketch curve ids";
    let cells = "`cells` must list 1…1000 points [x, y, z], one inside each cell";
    for (id, p, message) in [
        ("solid.rib", json!({"curves": null, "thickness": 1}), curves),
        ("solid.web", json!({"curves": [], "thickness": 1}), curves),
        ("solid.remove", json!({"bodies": null}), "`bodies` must list bodies"),
        ("solid.remove", json!({"bodies": []}), "`bodies` must list bodies"),
        ("solid.boundary_fill", json!({"tools": null, "cells": [[1, 2, 3]]}), "`tools` must list 1…64 bodies"),
        ("solid.boundary_fill", json!({"tools": ["A"], "cells": null}), cells),
        ("solid.boundary_fill", json!({"tools": ["A"], "cells": []}), cells),
    ] {
        let messages: Vec<String> = crate::schema::issues(id, &p).into_iter().map(|i| i.message).collect();
        assert_eq!(messages, [message], "{id} {p}");
    }
    for (id, p) in [("solid.rib", json!({"thickness": 1})), ("solid.remove", json!({})), ("solid.boundary_fill", json!({}))] {
        assert!(crate::schema::issues(id, &p).is_empty(), "{id} {p}: left out, the handler refuses it");
    }
}

/// #12655: calls that fail today get the same message in strict. The first ones fail on the
/// shared helper's sketch; the rest need the bracket's curve or the two boxes.
#[test]
fn strict_keeps_todays_errors() {
    let many_curves = vec!["l1"; 1001];
    let many_tools: Vec<String> = (0..65).map(|i| format!("T{i}")).collect();
    assert_strict_keeps_todays_errors(&[
        ("solid.rib", json!({"curves": null, "thickness": 1})),
        ("solid.rib", json!({"curves": [], "thickness": 1})),
        ("solid.rib", json!({"curves": 5, "thickness": 1})),
        ("solid.rib", json!({"curves": ["l1", 5], "thickness": 1})),
        ("solid.rib", json!({"curves": many_curves, "thickness": 1})),
        ("solid.rib", json!({"curves": ["nope"], "thickness": 1})),
        ("solid.rib", json!({"sketch": true, "curves": ["l1"], "thickness": 1})),
        ("solid.rib", json!({"sketch": "Nope", "curves": ["l1"], "thickness": 1})),
        ("solid.web", json!({"curves": [], "thickness": 1})),
        ("solid.coil", json!({"diameter": 40, "section_size": 4, "revolutions": 2})),
        ("solid.coil", json!({"diameter": 40, "section_size": 4, "revolutions": 2, "pitch": 8, "section": "Hexagon"})),
        ("solid.coil", json!({"diameter": 40, "section_size": 4, "revolutions": 2, "pitch": 8, "section_position": "Middle"})),
        ("solid.coil", json!({"diameter": 40, "section_size": 4, "revolutions": 2, "pitch": 8, "base": null})),
        ("solid.coil", json!({"diameter": 40, "section_size": 4, "revolutions": 2, "pitch": 8, "base": [1, 2]})),
        ("solid.coil", json!({"diameter": 40, "section_size": 4, "revolutions": 2, "pitch": 8, "axis": null})),
        ("solid.coil", json!({"diameter": 40, "section_size": 4, "revolutions": 2, "pitch": 8, "axis": [0, 0, 0]})),
        ("solid.coil", with(&coil(), "reversed", json!(null))),
        ("solid.coil", json!({"diameter": 40, "section_size": 4, "revolutions": 2, "pitch": 8, "profiles": [0]})),
        ("solid.coil", json!({"diameter": 40, "section_size": 4, "revolutions": 2, "pitch": 8, "operation": "glue"})),
        ("solid.coil", json!({"sketch": "Nope", "revolutions": 2, "pitch": 8})),
        ("solid.remove", json!({})),
        ("solid.remove", json!({"bodies": null})),
        ("solid.remove", json!({"bodies": []})),
        ("solid.remove", json!({"bodies": 5})),
        ("solid.remove", json!({"bodies": ["Nope"]})),
        ("solid.boundary_fill", json!({})),
        ("solid.boundary_fill", json!({"tools": null, "cells": [[5, 5, 5]]})),
        ("solid.boundary_fill", json!({"tools": [], "cells": [[5, 5, 5]]})),
        ("solid.boundary_fill", json!({"tools": many_tools, "cells": [[5, 5, 5]]})),
        ("solid.boundary_fill", json!({"tools": ["A"], "cells": [[5, 5, 5]]})),
    ]);
    assert_strict_keeps_errors_on(
        bracket,
        &[
            ("solid.rib", with(&rib(), "thickness", json!(null))),
            ("solid.rib", with(&rib(), "thickness", json!("nope"))),
            ("solid.rib", with(&rib(), "depth", json!("2 deg"))),
            ("solid.rib", with(&rib(), "draft", json!("2 mm"))),
            ("solid.web", with(&with(&rib(), "draft", json!("2 deg")), "pull", json!([0, 0, 0]))),
            ("solid.rib", with(&rib(), "direction", json!("sideways"))),
            ("solid.rib", with(&rib(), "thickness_side", json!("sideways"))),
            ("solid.web", with(&rib(), "direction", json!("SIDEWAYS"))),
        ],
    );
    let many_cells = vec![[5, 5, 5]; 1001];
    assert_strict_keeps_errors_on(
        boxes,
        &[
            ("solid.boundary_fill", json!({"tools": ["A"]})),
            ("solid.boundary_fill", json!({"tools": ["A"], "cells": null})),
            ("solid.boundary_fill", json!({"tools": ["A"], "cells": []})),
            ("solid.boundary_fill", json!({"tools": ["A"], "cells": ["x"]})),
            ("solid.boundary_fill", json!({"tools": ["A"], "cells": many_cells})),
            ("solid.boundary_fill", json!({"tools": ["A"], "cells": [[5, 5, 5]], "operation": "glue"})),
        ],
    );
}

/// #12655: keys of the wrong type that the handlers ignore today (a `flip` or `remove_tools` that
/// isn't true or false is read as false) are refused by the contracts: in Warn the call still
/// works, with a warning naming the key.
#[test]
fn the_contracts_refuse_what_the_handlers_ignore() {
    let bases = crate::run_parallel(2, |i| if i == 0 { bracket(ParamCheck::Off) } else { boxes(ParamCheck::Off) });
    let fill = json!({"tools": ["A", "B"], "cells": [[15, 10, 10]]});
    let cases: Vec<(usize, &str, Value, &str)> = vec![
        (0, "solid.rib", with(&rib(), "flip", json!("yes")), "flip"),
        (0, "solid.web", with(&rib(), "direction", json!(5)), "direction"),
        (1, "solid.boundary_fill", with(&fill, "remove_tools", json!("yes")), "remove_tools"),
        (1, "solid.boundary_fill", with(&fill, "operation", json!(5)), "operation"),
    ];
    crate::run_parallel(cases.len(), |i| {
        let (fi, id, ref p, key) = cases[i];
        let mut s_off = bases[fi].scratch();
        s_off.param_check = ParamCheck::Off;
        assert!(s_off.execute(id, p).is_ok(), "{id} {p} works today");
        let mut s_warn = bases[fi].scratch();
        s_warn.param_check = ParamCheck::Warn;
        let warned = s_warn.execute(id, p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        assert!(warned["param_warnings"].to_string().contains(key), "{warned}");
        let mut s_strict = bases[fi].scratch();
        s_strict.param_check = ParamCheck::Strict;
        let error = s_strict.execute(id, p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(error.contains(&format!("`{key}`")), "{id} {p}: {error}");
    });
    // A depth of the wrong kind is refused by the handler too, never read as left out.
    let p = with(&rib(), "depth", json!(true));
    for level in [ParamCheck::Off, ParamCheck::Warn, ParamCheck::Strict] {
        let mut s = bases[0].scratch();
        s.param_check = level;
        let error = s.execute("solid.rib", &p).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(error.contains("`depth`"), "{p}: {error}");
    }
}

#[test]
fn rib_path_end_contract_checks_both_modes_and_lengths() {
    let schema = input_schema_for::<RibParams>();
    let schema = schema.as_value();
    for id in ["solid.rib", "solid.web"] {
        let valid = with(&with(&rib(), "start_mode", json!("distance")), "start_offset", json!("1 mm"));
        assert!(conforms(schema, schema, &valid));
        assert!(crate::schema::issues(id, &valid).is_empty());
        for (key, v) in [
            ("start_mode", json!("nearest")),
            ("end_mode", json!({"auto":null})),
            ("end_mode", json!(false)),
            ("start_offset", json!(true)),
            ("end_offset", json!(1e10)),
        ] {
            let p = with(&valid, key, v);
            assert!(!conforms(schema, schema, &p), "{id} {p}");
            assert!(!crate::schema::issues(id, &p).is_empty(), "{id} {p}");
            assert!(bracket(ParamCheck::Strict).execute(id, &p).is_err(), "{p}");
        }
    }
}

#[test]
fn rib_thickness_reference_contract_takes_its_two_keywords() {
    let schema = input_schema_for::<RibParams>();
    let schema = schema.as_value();
    for id in ["solid.rib", "solid.web"] {
        for value in [json!("sketch"), json!("support"), json!(null)] {
            let p = with(&rib(), "thickness_at", value);
            assert!(conforms(schema, schema, &p), "{id} {p}");
            assert!(crate::schema::issues(id, &p).is_empty(), "{id} {p}");
            bracket(ParamCheck::Strict).execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        }
        for value in [json!("root"), json!(""), json!(false), json!({"support": null})] {
            let p = with(&rib(), "thickness_at", value);
            assert!(!conforms(schema, schema, &p), "{id} {p}");
            assert!(!crate::schema::issues(id, &p).is_empty(), "{id} {p}");
            let error = bracket(ParamCheck::Strict).execute(id, &p).unwrap_err();
            assert!(error.to_string().contains("`thickness_at`"), "{id} {p}: {error}");
        }
    }
}

#[test]
fn rib_root_fillet_accepts_blank_lengths_in_strict_mode() {
    let schema = input_schema_for::<RibParams>();
    let schema = schema.as_value();
    for id in ["solid.rib", "solid.web"] {
        for value in [json!(""), json!(" \t\u{2003}"), json!(null), json!(0)] {
            let p = with(&rib(), "fillet", value);
            assert!(conforms(schema, schema, &p), "{id} {p}");
            bracket(ParamCheck::Strict).execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        }
        for value in [json!(true), json!([]), json!(1e10)] {
            let p = with(&rib(), "fillet", value);
            assert!(!conforms(schema, schema, &p), "{id} {p}");
            let error = bracket(ParamCheck::Strict).execute(id, &p).unwrap_err();
            assert!(error.to_string().contains("`fillet`"), "{id} {p}: {error}");
        }
    }
}

/// Calls Emboss refuses today get the same message in strict; a `mode` that isn't text, which
/// the handler ignores, is refused by the contract, and so is a misspelt key.
#[test]
fn emboss_contract_keeps_the_handlers_errors() {
    assert_strict_keeps_errors_on(
        badge,
        &[
            ("solid.emboss", with(&emboss(), "depth", json!(null))),
            ("solid.emboss", with(&emboss(), "depth", json!("nope"))),
            ("solid.emboss", with(&emboss(), "depth", json!("2 deg"))),
            ("solid.emboss", with(&emboss(), "mode", json!("sideways"))),
            ("solid.emboss", with(&emboss(), "face", json!(null))),
            ("solid.emboss", with(&emboss(), "face", json!([0, 10]))),
            ("solid.emboss", with(&emboss(), "face", json!([500, 500, 500]))),
            ("solid.emboss", with(&emboss(), "sketch", json!(true))),
            ("solid.emboss", with(&emboss(), "sketch", json!("Nope"))),
            ("solid.emboss", with(&emboss(), "targets", json!(5))),
            ("solid.emboss", with(&emboss(), "profiles", json!(true))),
            ("solid.emboss", with(&emboss(), "offset_x", json!("2 deg"))),
            ("solid.emboss", with(&emboss(), "offset_y", json!("nope"))),
            ("solid.emboss", with(&emboss(), "angle", json!("2 mm"))),
            ("solid.emboss", with(&emboss(), "offset_x", json!(true))),
            ("solid.emboss", with(&emboss(), "offset_y", json!({"mm": 2}))),
            ("solid.emboss", with(&emboss(), "angle", json!(""))),
        ],
    );
    assert!(!crate::schema::issues("solid.emboss", &with(&emboss(), "mode", json!(5))).is_empty());
    assert!(badge(ParamCheck::Strict).execute("solid.emboss", &with(&emboss(), "depht", json!(1))).is_err());
}

/// #12655: the schemas take what the handlers take. Each call is checked against both the schema
/// and the handler, with the check off, so the two can't drift apart.
#[test]
fn the_schemas_take_what_the_handlers_take() {
    let bases = crate::run_parallel(5, |i| match i {
        0 => bracket(ParamCheck::Off),
        1 => boxes(ParamCheck::Off),
        2 => badge(ParamCheck::Off),
        3 => coil_section(ParamCheck::Off),
        _ => above_plate(ParamCheck::Off),
    });
    let rib_schema = input_schema_for::<RibParams>();
    let fill_schema = input_schema_for::<BoundaryFillParams>();
    let remove_schema = input_schema_for::<RemoveParams>();
    let emboss_schema = input_schema_for::<EmbossParams>();
    let coil_schema = input_schema_for::<CoilParams>();
    let custom = with(&rib(), "direction", json!("custom"));
    // The Z axis and the plate's vertical edge point up. Flip them towards the plate.
    let down = with(&custom, "flip", json!(true));
    let above_plate_calls = vec![
        with(&custom, "growth", json!([0, 3, -4])),
        with(&down, "growth", json!({"axis":"Z"})),
        with(&down, "growth", json!({"edge":[0,0,-2.5]})),
    ];
    let cases: Vec<(usize, &str, &Value, Value)> = [
        (
            3,
            "solid.coil",
            coil_schema.as_value(),
            vec![coil(), with(&coil(), "section", json!("hexagon")), with(&coil(), "section_position", json!("middle"))],
        ),
        (
            2,
            "solid.emboss",
            emboss_schema.as_value(),
            vec![
                emboss(),
                with(&emboss(), "depth", json!("1 mm")),
                with(&emboss(), "mode", json!("emboss")),
                with(&emboss(), "profiles", json!("all")),
                with(&emboss(), "targets", json!(["Sleeve"])),
                with(&emboss(), "face", json!({"x": 0, "y": 10, "z": 7.5})),
                with(&emboss(), "offset_x", json!(1)),
                with(&emboss(), "offset_y", json!("2 mm")),
                with(&emboss(), "angle", json!("10 deg")),
                with(&emboss(), "offset_x", json!(null)),
                with(&emboss(), "offset_x", json!(true)),
                with(&emboss(), "offset_y", json!({"mm": 2})),
                with(&emboss(), "angle", json!("")),
                with(&emboss(), "depth", json!("")),
                with(&emboss(), "mode", json!("glue")),
                with(&emboss(), "face", json!([0, 10])),
            ],
        ),
        (
            0,
            "solid.rib",
            rib_schema.as_value(),
            vec![
                rib(),
                with(&rib(), "curves", json!("l1")),
                with(&rib(), "thickness", json!("4 mm")),
                with(&rib(), "depth", json!(2)),
                with(&with(&rib(), "draft", json!("2 deg")), "pull", json!("Z")),
                with(&with(&rib(), "flip", json!(false)), "direction", json!("in_plane")),
                with(&rib(), "curves", json!([])),
                with(&rib(), "thickness", json!("")),
                with(&rib(), "sketch", json!([1])),
            ],
        ),
        (4, "solid.rib", rib_schema.as_value(), above_plate_calls.clone()),
        (4, "solid.web", rib_schema.as_value(), above_plate_calls),
        (
            1,
            "solid.boundary_fill",
            fill_schema.as_value(),
            vec![
                json!({"tools": ["A", "B"], "cells": [[15, 10, 10]]}),
                json!({"tools": ["A", "B"], "cells": [{"x": 5, "y": 10, "z": 10}, [25, 10, 10]], "remove_tools": true}),
                json!({"tools": "A", "cells": [[5, 10, 10]], "operation": "new", "body_name": "Fill"}),
                json!({"tools": [], "cells": [[15, 10, 10]]}),
                json!({"tools": ["A", "B"], "cells": []}),
                json!({"tools": ["A", "B"], "cells": [[15, 10]]}),
                json!({"tools": ["A", "B"], "cells": [[15, 10, 10]], "operation": "glue"}),
            ],
        ),
        (
            1,
            "solid.remove",
            remove_schema.as_value(),
            vec![json!({"bodies": "B"}), json!({"bodies": ["A", "B"], "name": "Gone"}), json!({"bodies": []}), json!({"bodies": [5]}), json!({})],
        ),
    ]
    .into_iter()
    .flat_map(|(fi, id, schema, calls)| calls.into_iter().map(move |p| (fi, id, schema, p)))
    .collect();
    crate::run_parallel(cases.len(), |i| {
        let (fi, id, schema, ref p) = cases[i];
        let mut s = bases[fi].scratch();
        s.param_check = ParamCheck::Off;
        let takes = s.execute(id, p).is_ok();
        assert_eq!(conforms(schema, schema, p), takes, "{id} {p}");
    });
}

/// #12655: each command replies as a feature command does, in Warn without warnings: a rib and a
/// web on the bracket, the two boxes' shared lens filled, and a box removed. A misspelt key is
/// ignored today: Warn says so, and strict refuses it.
#[test]
fn the_features_reply_with_their_schemas() {
    let schema = output_schema_for::<FeatureResult>();
    let schema = schema.as_value();
    let check = |s: &mut Session, id: &str, p: Value| {
        let r = s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
        assert!(r.get("param_warnings").is_none(), "{r}");
        r
    };
    let r = check(&mut bracket(ParamCheck::Warn), "solid.rib", with(&rib(), "name", json!("Brace")));
    assert_eq!((&r["name"], &r["changed_bodies"]), (&json!("Brace"), &json!(["L"])), "{r}");
    check(&mut bracket(ParamCheck::Warn), "solid.web", rib());
    let r = check(&mut badge(ParamCheck::Warn), "solid.emboss", with(&emboss(), "name", json!("Mark")));
    assert_eq!((&r["name"], &r["changed_bodies"]), (&json!("Mark"), &json!(["Sleeve"])), "{r}");
    let mut s = boxes(ParamCheck::Warn);
    let r = check(&mut s, "solid.boundary_fill", json!({"tools": ["A", "B"], "cells": [[15, 10, 10]], "body_name": "Lens"}));
    assert_eq!(r["created_bodies"], json!(["Lens"]), "{r}");
    let r = check(&mut s, "solid.remove", json!({"bodies": "Lens"}));
    assert_eq!(r["removed_bodies"], json!(["Lens"]), "{r}");
    // Every form Coil takes: the three ways to give its length, each option, and a sketch section.
    for p in [
        coil(),
        json!({"diameter": 40, "turns": 2, "height": 16, "section_size": 4, "body_name": "Spring"}),
        json!({"diameter": "40 mm", "height": 16, "pitch": "8 mm", "section_size": 4, "section": "Square", "section_position": "outside"}),
        json!({"diameter": 40, "revolutions": 2, "pitch": 8, "section_size": 4, "section": "circle", "section_position": "on_center", "base": [50, "2 mm", 0], "axis": "Y", "start_angle": "30 deg", "clockwise": true}),
        json!({"diameter": 40, "revolutions": 2, "pitch": 8, "section_size": 4, "axis": [0, 0, 1], "section_position": "inside", "operation": "new", "name": "Helix"}),
    ] {
        check(&mut crate::schema::tests::session_at(ParamCheck::Warn), "solid.coil", p);
    }
    for p in [
        json!({"sketch": "Section", "revolutions": 3, "pitch": 8}),
        json!({"sketch": "Section", "profiles": [0], "revolutions": 3, "pitch": 8, "clockwise": true}),
    ] {
        check(&mut coil_section(ParamCheck::Warn), "solid.coil", p);
    }
    let mut s = boxes(ParamCheck::Warn);
    let r = check(
        &mut s,
        "solid.coil",
        json!({"diameter": 12, "revolutions": 2, "pitch": 6, "section_size": 3, "base": [10, 10, 4], "operation": "join", "targets": ["A"]}),
    );
    assert_eq!(r["changed_bodies"], json!(["A"]), "{r}");
    // A misspelt key.
    let p = with(&rib(), "flp", json!(true));
    let r = bracket(ParamCheck::Warn).execute("solid.rib", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
    assert!(r["param_warnings"].to_string().contains("flp"), "{r}");
    let error = bracket(ParamCheck::Strict).execute("solid.rib", &p).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("`flp`"), "{error}");
}

/// A low block, 20 mm wide and 10 high, and a high one 20 high beside it at x = 30.
fn low_and_high(level: ParamCheck) -> Session {
    session(
        level,
        &[
            ("solid.box", json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Low"})),
            ("solid.box", json!({"length": 20, "width": 20, "height": 20, "corner": [30, 0, 0], "body_name": "High"})),
        ],
    )
}

/// Replace Face describes its keys, keeps today's errors, and takes both kinds of target; its
/// reply fits the feature result.
#[test]
fn replace_face_contract_and_reply() {
    assert_keys(
        input_schema_for::<ReplaceFaceParams>(),
        &["body", "body_name", "body_names", "faces", "name", "participants", "target", "target_face"],
    );
    assert_strict_keeps_todays_errors(&[
        ("solid.replace_face", json!({"target": "XY"})),
        ("solid.replace_face", json!({"faces": 3, "target": "XY"})),
        ("solid.replace_face", json!({"faces": [], "target": "XY"})),
        ("solid.replace_face", json!({"faces": [true], "target": "XY"})),
    ]);
    let schema = output_schema_for::<FeatureResult>();
    let schema = schema.as_value();
    let calls = [
        json!({"faces": [[10, 10, 10]], "target": {"origin": [0, 0, 15], "normal": [0, 0, 1]}}),
        json!({"faces": [[10, 10, 10]], "target_face": [40, 10, 20], "name": "Flush", "body": "Low"}),
    ];
    for p in calls {
        let r = low_and_high(ParamCheck::Strict).execute("solid.replace_face", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(conforms(schema, schema, &r), "{r} doesn't match {schema}");
    }
}

/// With its contract, Replace Face refuses an unknown key in strict.
#[test]
fn replace_face_checks_its_keys() {
    let p = json!({"faces": [[10, 10, 10]], "target": "XY", "flp": true});
    let error = low_and_high(ParamCheck::Strict).execute("solid.replace_face", &p).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(error.contains("`flp`"), "{error}");
}

/// Boundary Fill's `planes` may be empty (the handler reads `[]` as none); its `tools` may not.
#[test]
fn boundary_fill_schema_takes_an_empty_planes_list_but_not_empty_tools() {
    let schema = input_schema_for::<BoundaryFillParams>();
    let schema = schema.as_value();
    let call = |tools: Value, planes: Value| json!({"tools": tools, "planes": planes, "cells": [[1, 2, 3]]});
    assert!(conforms(schema, schema, &call(json!(["A"]), json!([]))));
    assert!(conforms(schema, schema, &call(json!(["A"]), json!(["XY"]))));
    assert!(!conforms(schema, schema, &call(json!([]), json!([]))));
}
