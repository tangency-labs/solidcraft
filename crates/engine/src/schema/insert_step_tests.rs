use std::path::{Path, PathBuf};

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_derive::json;
use solidcraft_kernel::{ExportBody, ExportProduct, StepHeader, box_solid, step_export_products};

use super::{InsertStepParams, StepInserted};
use crate::Session;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<InsertStepParams>(),
        &[
            "angle",
            "axis",
            "body_index",
            "envelope",
            "flatten",
            "folder",
            "format",
            "history",
            "link",
            "matrix",
            "name",
            "names",
            "options",
            "origin",
            "overwrite",
            "parent",
            "path",
            "pmi",
            "reader",
            "split_folder",
            "split_to_files",
            "structure",
            "tolerance",
            "translate",
            "up",
        ],
    );
}

#[test]
fn strict_keeps_todays_errors() {
    let long = "x".repeat(4096);
    assert_strict_keeps_todays_errors(&[
        ("file.insert_step", json!({})),
        ("file.insert_step", json!({"path": ""})),
        ("file.insert_step", json!({"path": "  "})),
        ("file.insert_step", json!({"path": 5})),
        ("file.insert_step", json!({"path": null})),
        ("file.insert_step", json!({"path": long})),
        // A file of another kind is refused before any other key is read.
        ("file.insert_step", json!({"path": "x.stl"})),
        ("file.insert_step", json!({"path": "x.stl", "up": "q", "names": 5, "folder": "x", "matrix": 5, "tolerance": 5})),
        ("file.insert_step", json!({"path": "x.3mf", "name": 5})),
        ("file.insert_step", json!({"path": "x.txt", "up": "y"})),
        ("file.insert_step", json!({"path": "X.STL", "up": "y"})),
        // The keys of a CAD file, read in the handler's order.
        ("file.insert_step", json!({"path": "a.step", "up": "q"})),
        ("file.insert_step", json!({"path": "a.step", "up": 5})),
        ("file.insert_step", json!({"path": "a.stp", "up": "y", "names": "bogus"})),
        ("file.insert_step", json!({"path": "a.igs", "names": 5})),
        ("file.insert_step", json!({"path": "a.iges", "names": []})),
        ("file.insert_step", json!({"path": "a.fcstd", "folder": "yes"})),
        ("file.insert_step", json!({"path": "a.3dm", "folder": 1})),
        ("file.insert_step", json!({"path": "a.step", "envelope": "hull"})),
        ("file.insert_step", json!({"path": "a.step", "envelope": true})),
        ("file.insert_step", json!({"path": "x.stl", "envelope": 5})),
        ("file.insert_step", json!({"path": "a.step", "flatten": "yes"})),
        ("file.insert_step", json!({"path": "x.stl", "flatten": 1})),
        // `matrix` is the handler's to read; `tolerance` only with it.
        ("file.insert_step", json!({"path": "a.step", "matrix": "turn it"})),
        ("file.insert_step", json!({"path": "a.step", "matrix": [2, 0, 0, 0, 0, 2, 0, 0, 0, 0, 2, 0]})),
        ("file.insert_step", json!({"path": "a.step", "matrix": [1, 0, 0, "dy", 0, 1, 0, 0, 0, 0, 1, 0, 0, 0, 0, "dy"]})),
        ("file.insert_step", json!({"path": "a.step", "matrix": [1, 0, 0, "nope", 0, 1, 0, 0, 0, 0, 1, 0]})),
        ("file.insert_step", json!({"path": "a.step", "matrix": [1, 2, 3], "tolerance": "loose"})),
        ("file.insert_step", json!({"path": "a.step", "matrix": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], "tolerance": 0})),
        ("file.insert_step", json!({"path": "a.step", "matrix": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], "tolerance": 0.01})),
        ("file.insert_step", json!({"path": "a.step", "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0], "translate": [1, 0, 0]})),
        ("file.insert_step", json!({"path": "a.step", "translate": [1, 2]})),
        ("file.insert_step", json!({"path": "a.step", "translate": "shift"})),
        ("file.insert_step", json!({"path": "a.step", "link": "yes"})),
        ("file.insert_step", json!({"path": "a.stl", "link": "yes"})),
        // A file that isn't there.
        ("file.insert_step", json!({"path": "does-not-exist.step"})),
        ("file.insert_step", json!({"path": "does-not-exist.step", "up": "Z", "names": " Auto ", "folder": false})),
    ]);
}

fn parse(p: Value) -> Result<InsertStepParams, String> {
    serde_json::from_value(p).map_err(|e| e.to_string())
}

/// The keys read as the handler reads them: the same words in any case, `null` as left out, and
/// the keys it doesn't read in a call left unread, so a bad one there is no problem.
#[test]
fn the_types_read_each_key_as_the_handler_does() {
    let keys = |p: Value| parse(p).unwrap_or_else(|e| panic!("{e}")).0;
    let k = keys(json!({"path": "a.step", "name": "Mine", "up": " Y ", "names": " Solid ", "folder": true}));
    assert_eq!(k.path.as_deref(), Some("a.step"));
    assert_eq!(k.name.as_deref(), Some("Mine"));
    assert_eq!(k.up, Some(super::UpParam(true)));
    assert_eq!(k.names.map(|names| names.0), Some(solidcraft_io::StepNames::Solid));
    assert_eq!(k.folder, Some(true));
    assert_eq!(keys(json!({"path": "a.iges", "up": "Z"})).up, Some(super::UpParam(false)));
    assert_eq!(keys(json!({"path": "a.3dm", "names": " Instance "})).names.map(|names| names.0), Some(solidcraft_io::StepNames::Instance));
    assert!(keys(json!({"path": "a.step"})).folder.is_none());
    assert_eq!(keys(json!({"path": "a.step", "flatten": true})).flatten, Some(true));
    assert!(keys(json!({"path": "a.step", "flatten": null})).flatten.is_none());
    assert_eq!(keys(json!({"path": "a.step", "structure": true})).structure, Some(true));
    assert!(keys(json!({"path": "a.step", "structure": null})).structure.is_none());
    let none = keys(json!({"path": "a.step", "name": null, "up": null, "names": null, "folder": null, "matrix": null, "tolerance": null}));
    assert!(none.name.is_none() && none.up.is_none() && none.names.is_none() && none.folder.is_none() && none.matrix.is_none());
    for matrix in [json!([0, -1, 0, 100, 1, 0, 0, 0, 0, 0, 1, 0]), json!({"m": 1}), json!("turn")] {
        assert_eq!(keys(json!({"path": "a.step", "matrix": matrix.clone()})).matrix.map(|m| m.0), Some(matrix.clone()), "{matrix}");
    }
    assert_eq!(
        keys(json!({"path": "a.step", "matrix": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], "tolerance": 0.001})).tolerance.map(|t| t.0),
        Some(json!(0.001))
    );

    // Not read: `tolerance` without a `matrix`, and everything but `path` for a file the command
    // refuses before it reads another key.
    for p in [
        json!({"path": "a.step", "tolerance": "loose"}),
        json!({"path": "a.step", "matrix": null, "tolerance": []}),
        json!({"path": "a.stl", "up": "sideways", "names": 5, "folder": 5, "matrix": 5, "tolerance": 5}),
        json!({"path": "x.txt", "name": 5, "up": 1, "names": 5, "folder": 5, "matrix": 5, "tolerance": 5}),
    ] {
        parse(p.clone()).unwrap_or_else(|e| panic!("{p}: {e}"));
    }
    parse(json!({"path": "A.STP", "up": "y", "names": "auto", "folder": false})).unwrap_or_else(|e| panic!("{e}"));
    assert!(parse(json!({"path": "A.STP", "up": "y", "names": "x"})).is_err());
    let k = keys(json!({"path": "a.step", "tolerance": 5}));
    assert!(k.tolerance.is_none() && k.matrix.is_none());

    // With `matrix` it is read as given, as `occurrence.move` reads it: the published schema
    // shapes it, and `matrix::tolerance` is the one that refuses a bad one, in its own words
    // (see `strict_keeps_todays_errors`).
    let with_matrix = json!({"path": "a.step", "matrix": [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], "tolerance": "loose"});
    assert_eq!(keys(with_matrix.clone()).tolerance.map(|t| t.0), Some(json!("loose")));
    assert!(crate::schema::issues("file.insert_step", &with_matrix).is_empty(), "the check leaves the refusal to the handler");

    // Read, and refused with the handler's message.
    let refused = |p: Value| crate::schema::issues("file.insert_step", &p).into_iter().next().map(|i| i.message).unwrap_or_default();
    for (p, message) in [
        (json!({"path": "a.step", "up": "x"}), "`up` must be \"z\" (the file's axes are kept) or \"y\" (the file has Y up: its Y becomes Z)"),
        (json!({"path": "a.step", "up": "y", "names": "x"}), "`names` must be \"auto\", \"solid\", \"product\" or \"instance\""),
        (
            json!({"path": "a.step", "folder": 0}),
            "`folder` must be true (an import that brings more than one item goes into a `Group #N` history folder) or false (no folder)",
        ),
        (json!({"path": "a.step", "flatten": "yes"}), super::FLATTEN_MESSAGE),
        (json!({"path": "a.step", "structure": "yes"}), super::STRUCTURE_MESSAGE),
        (json!({}), "`path` is required"),
        (json!({"path": " "}), "`path` is required"),
        (json!({"up": "x", "path": 5}), "`path` is required"),
        (json!({"up": "x", "names": 5, "folder": 5}), "`path` is required"),
    ] {
        let e = refused(p.clone());
        assert!(e.starts_with(message), "{p}: {e}");
    }
}

/// The check names what is wrong, in the handler's words, and a key the handler would ignore is
/// still a known key.
#[test]
fn the_check_names_what_is_wrong() {
    let issues = |p: Value| crate::schema::issues("file.insert_step", &p).into_iter().map(|i| i.message).collect::<Vec<_>>();
    assert_eq!(issues(json!({"path": "a.step", "toleranc": 1})), ["unknown key `toleranc`; did you mean `tolerance`?"]);
    assert_eq!(
        issues(json!({"path": "a.step", "up": "q"})),
        ["`up` must be \"z\" (the file's axes are kept) or \"y\" (the file has Y up: its Y becomes Z)"]
    );
    assert_eq!(issues(json!({"path": "a.step", "name": 5})), ["`name` must be text"]);
    assert_eq!(issues(json!({})), ["`path` is required"]);
    // `name` is read as text or not at all; a number is ignored by the handler but is a mistake.
    assert_eq!(issues(json!({"path": "a.step", "name": null})), Vec::<String>::new());
    // The kind of file, and whether a matrix is a rigid move, are the handler's to refuse.
    assert!(issues(json!({"path": "a.stl", "up": "y", "names": 5, "folder": "x", "matrix": 5})).is_empty());
    assert!(issues(json!({"path": "a.step", "matrix": "turn it", "tolerance": 5})).is_empty(), "no `matrix` given means no `tolerance`");
    assert!(issues(json!({"path": "a.step", "matrix": [2, 0, 0, 0, 0, 2, 0, 0, 0, 0, 2, 0]})).is_empty());
    assert_eq!(
        issues(json!({"path": "a.step", "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0], "translate": [1, 0, 0]})),
        ["give either matrix or translate, not both"]
    );
    assert_eq!(issues(json!({"path": "a.step", "translate": [1, 2]})), ["`translate` must be [x, y, z] in mm"]);
}

/// The published schema: `path` is required and shaped as the handler reads it; `tolerance` has
/// its shape only where it is read.
#[test]
fn the_schema_takes_what_the_handler_reads() {
    let schema = input_schema_for::<InsertStepParams>();
    let schema = schema.as_value();
    let matrix = json!([0, -1, 0, 100, 1, 0, 0, 0, 0, 0, 1, 0]);
    for (p, takes) in [
        (json!({"path": "a.step"}), true),
        (json!({"path": "a.step", "link": false}), true),
        (json!({"path": "a.step", "link": null}), true),
        (json!({"path": "a.step", "link": "yes"}), false),
        (json!({"path": "a.STP", "name": "N", "up": "y", "names": "auto", "folder": true, "flatten": true}), true),
        (json!({"path": "a.iges", "up": null, "names": null, "folder": null, "matrix": null, "tolerance": null}), true),
        (json!({"path": "a.fcstd", "matrix": matrix, "tolerance": 1e-9}), true),
        (json!({"path": "a.3dm", "matrix": [[1, 0, 0, 0], [0, 1, 0, 0], [0, 0, 1, 0], [0, 0, 0, 1]], "tolerance": 0.001}), true),
        // Which kinds of file the command takes is the handler's to refuse, so the schema asks
        // nothing of the extension; `tolerance` without `matrix` is the case it does describe.
        (json!({"path": "a.stl", "up": "y", "names": "auto", "folder": true}), true),
        (json!({"path": "a.step", "tolerance": "x"}), true),
        (json!({"path": "a.step", "matrix": null, "tolerance": []}), true),
        (json!({}), false),
        (json!({"path": 5}), false),
        (json!({"path": "a.step", "name": 5}), false),
        (json!({"path": "a.stl", "up": 5}), false),
        (json!({"path": "a.step", "up": 5}), false),
        (json!({"path": "a.step", "up": "q"}), false),
        (json!({"path": "a.step", "names": 5}), false),
        (json!({"path": "a.step", "up": "y", "names": "other"}), false),
        (json!({"path": "a.step", "folder": "yes"}), false),
        (json!({"path": "a.step", "folder": 1}), false),
        // A matrix is shaped as `occurrence.move` publishes it; `matrix::rigid` still decides
        // whether it is a rigid move.
        (json!({"path": "a.step", "matrix": "turn it"}), false),
        (json!({"path": "a.step", "matrix": [1, 2, 3]}), false),
        (json!({"path": "a.step", "matrix": matrix, "tolerance": "x"}), false),
        (json!({"path": "a.step", "matrix": matrix, "tolerance": 0}), false),
        (json!({"path": "a.step", "matrix": matrix, "tolerance": 0.01}), false),
    ] {
        assert_eq!(conforms(schema, schema, &p), takes, "{p}");
    }
}

/// `up`, `names`, `matrix` and `tolerance` are the shapes `doc.open` and `occurrence.move`
/// publish, not copies of them; `path` is shaped as the handler reads it.
#[test]
fn the_shared_shapes_are_the_ones_published() {
    let mine = input_schema_for::<InsertStepParams>();
    let mine = mine.as_value();
    let open = input_schema_for::<crate::schema::file::OpenParams>();
    let open = open.as_value();
    let move_ = input_schema_for::<crate::schema::component::MoveParams>();
    let move_ = move_.as_value();
    for name in ["UpParam", "NamesParam"] {
        let shape = &mine["$defs"][name];
        assert!(shape.is_object(), "{name} is in my schema");
        assert_eq!(shape, &open["$defs"][name], "{name} is doc.open's shape");
    }
    for name in ["MoveMatrixExprs", "MatrixTolerance"] {
        let shape = &mine["$defs"][name];
        assert!(shape.is_object(), "{name} is in my schema");
        assert_eq!(shape, &move_["$defs"][name], "{name} is occurrence.move's shape");
    }
    assert_eq!(mine["properties"]["path"]["pattern"], json!(crate::schema::types::not_blank_pattern()));
    assert_eq!(mine["properties"]["path"]["maxLength"], json!(4095));
}

/// A fresh directory for one test's STEP files.
fn folder(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-insert-step-schema-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    dir
}

fn write_step(dir: &Path, name: &str, products: &[ExportProduct<'_>]) -> String {
    let text = step_export_products(products, 0, &StepHeader::default()).unwrap_or_else(|e| panic!("{e}"));
    let path = dir.join(name);
    std::fs::write(&path, text).unwrap_or_else(|e| panic!("{e}"));
    path.to_string_lossy().to_string()
}

/// A STEP file holding one solid: a box 10 mm on a side.
fn block_file(dir: &Path) -> String {
    let block = box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap();
    let part = |name: &str, label: &str, body| ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: name.into(),
        bodies: vec![ExportBody { name: label.into(), body, color: None }],
        children: Vec::new(),
    };
    write_step(dir, "block.step", &[part("Block", "Block", &block)])
}

/// A STEP file holding an assembly: a plate 40 wide, 4 high and 20 deep with two posts standing
/// on it, as a Y-up file has it, so the import makes components and rigid joints of its own.
fn frame_file(dir: &Path) -> String {
    let plate = box_solid(Vec3::ZERO, Vec3::new(40.0, 4.0, 20.0)).unwrap();
    let post = box_solid(Vec3::ZERO, Vec3::new(4.0, 30.0, 4.0)).unwrap();
    let at = |x: f64, y: f64, z: f64| [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [x, y, z, 1.0]];
    let part = |name: &str, label: &str, body| ExportProduct {
        part_number: String::new(),
        revision: String::new(),
        name: name.into(),
        bodies: vec![ExportBody { name: label.into(), body, color: None }],
        children: Vec::new(),
    };
    let products = [
        ExportProduct {
            part_number: String::new(),
            revision: String::new(),
            name: "Frame".into(),
            bodies: Vec::new(),
            children: vec![
                (1, at(0.0, 0.0, 0.0), "Plate-1".into()),
                (2, at(10.0, 4.0, 8.0), "Post-1".into()),
                (2, at(26.0, 4.0, 8.0), "Post-2".into()),
            ],
        },
        part("Plate", "Plate", &plate),
        part("Post", "Post", &post),
    ];
    write_step(dir, "frame.step", &products)
}

fn matches(reply: &Value) {
    let schema = output_schema_for::<StepInserted>();
    let schema = schema.as_value();
    assert!(conforms(schema, schema, reply), "{reply} doesn't match {schema}");
}

/// Every form the command takes, run in Warn: each reply matches its output schema and carries no
/// warning (Warn runs a call the contract refuses anyway, so this shows the contract takes each
/// call). The keys the handler leaves unread are given bad values on purpose.
#[test]
fn replies_match_the_output_schema() {
    let dir = folder("replies");
    let block = block_file(&dir);
    let frame = frame_file(&dir);
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let mut run = |p: Value| {
        let r = s.execute("file.insert_step", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        assert!(r.get("param_warnings").is_none(), "{p}: {r}");
        matches(&r);
        r
    };
    let plain = run(json!({"path": block}));
    assert_eq!(plain["component_name"], "block", "{plain}");
    assert_eq!(plain["name"], "Block", "{plain}");
    assert!(plain["bodies"] == plain["created_bodies"] && plain["occurrence"].is_u64(), "{plain}");
    assert!(plain.get("subcomponents").is_none() && plain.get("rigid_members").is_none(), "{plain}");
    assert!(plain.get("stand_up").is_none() && plain.get("group").is_none() && plain.get("transform").is_none(), "{plain}");

    let named = run(json!({"path": block, "name": "Brake", "up": " Z ", "names": " Solid ", "folder": false}));
    assert_eq!(named["component_name"], "Brake", "{named}");
    assert_eq!(named["name"], "Brake", "{named}");
    run(json!({"path": block, "name": null, "up": null, "names": null, "folder": null, "matrix": null, "tolerance": null}));
    // Keys left unread, with values that would be refused if they were read.
    run(json!({"path": block, "tolerance": "x"}));
    run(json!({"path": block, "matrix": null, "tolerance": []}));

    let stood = run(json!({"path": frame}));
    assert!(stood["subcomponents"].is_u64() && stood["rigid_members"].is_u64(), "{stood}");
    assert!(stood.get("stand_up").is_none(), "{stood}");
    let turned = run(json!({"path": frame, "up": " y "}));
    assert_eq!(turned["stand_up"], turned["occurrence"], "{turned}");
    let grouped = run(json!({"path": frame, "up": "z", "names": " Instance ", "folder": true}));
    assert!(grouped["group"].is_u64() && grouped.get("stand_up").is_none(), "{grouped}");
    let flat = run(json!({"path": frame, "flatten": true, "folder": true}));
    assert!(flat.get("subcomponents").is_none() && flat.get("rigid_members").is_none() && flat.get("group").is_none(), "{flat}");
    assert_eq!(flat["bodies"].as_array().map(Vec::len), Some(3), "{flat}");
    let quarter = json!([0, -1, 0, 100, 1, 0, 0, 0, 0, 0, 1, 0]);
    let placed = run(json!({"path": frame, "up": "y", "matrix": quarter, "tolerance": 1e-9}));
    assert_eq!(placed["transform"][3][0], json!(100.0), "{placed}");
    let shifted = run(json!({"path": block, "translate": [10, 0, 0]}));
    assert_eq!(shifted["transform"][3][0], json!(10.0), "{shifted}");
    run(json!({"path": block, "translate": null}));
    // With an envelope: a hidden box around the plate and both posts, in the import's component.
    let enveloped = run(json!({"path": frame, "envelope": "box", "matrix": [1, 0, 0, 100, 0, 1, 0, 0, 0, 0, 1, 0]}));
    assert_eq!(enveloped["envelope"], json!(format!("{} Envelope", enveloped["component_name"].as_str().unwrap_or(""))), "{enveloped}");
    run(json!({"path": block, "envelope": null}));

    // Split to files: still a `file.insert_step` reply (system, content_sha256, …), plus split_*.
    let parts = dir.join("parts");
    std::fs::create_dir_all(&parts).unwrap();
    let split = run(json!({
        "path": frame,
        "split_to_files": true,
        "split_folder": parts.to_string_lossy(),
        "overwrite": true,
    }));
    assert_eq!(split["path"], json!(frame), "{split}");
    assert!(split["system"].is_string() && split["content_sha256"].is_string(), "{split}");
    assert!(split["content_sha256"].as_str().unwrap().len() == 64, "{split}");
    assert!(split["split_root"].is_string() && split["split_files"].as_array().is_some_and(|f| f.len() >= 2), "{split}");
    assert!(split["component"].is_u64() && split["occurrence"].is_u64(), "{split}");

    // A misspelt key still runs in Warn, says so, and the reply still matches.
    let warned = s.execute("file.insert_step", &json!({"path": block, "toleranc": 1})).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(warned["param_warnings"], json!(["unknown key `toleranc`; did you mean `tolerance`?"]), "{warned}");
    matches(&warned);
}

/// In Strict a call that works today is not refused, and one that fails fails with the handler's
/// message (see `strict_keeps_todays_errors`).
#[test]
fn strict_runs_the_calls_that_work() {
    let dir = folder("strict");
    let block = block_file(&dir);
    let frame = frame_file(&dir);
    let mut s = Session { param_check: ParamCheck::Strict, ..Session::default() };
    for p in [
        json!({"path": block}),
        json!({"path": block, "name": "Brake"}),
        json!({"path": block, "link": false}),
        json!({"path": block, "link": true}),
        json!({"path": block, "up": "z", "names": "auto", "folder": true}),
        json!({"path": block, "tolerance": "x"}),
        json!({"path": block, "matrix": null, "tolerance": []}),
        json!({"path": frame, "up": "y", "names": "instance", "folder": true}),
        json!({"path": frame, "flatten": true}),
        json!({"path": frame, "flatten": null}),
        json!({"path": frame, "matrix": [0, -1, 0, 100, 1, 0, 0, 0, 0, 0, 1, 0], "tolerance": 1e-9}),
        json!({"path": block, "translate": [10, 0, 0]}),
        json!({"path": block, "translate": null}),
        json!({"path": frame, "envelope": "box"}),
    ] {
        s.execute("file.insert_step", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
    }
    let e = s.execute("file.insert_step", &json!({"path": block, "uints": 1})).err().map(|e| e.to_string()).unwrap_or_default();
    assert!(e.contains("unknown key `uints`"), "{e}");
}

/// A STEP file holding a unit cube written as a closed shell of five faces (the top is missing):
/// the shell is open, so no solid can be made of it and it comes in as surfaces.
fn open_cube_file(dir: &Path) -> String {
    let pts: [[f64; 3]; 8] = [[0., 0., 0.], [1., 0., 0.], [1., 1., 0.], [0., 1., 0.], [0., 0., 1.], [1., 0., 1.], [1., 1., 1.], [0., 1., 1.]];
    let mut t = String::from(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('open','',(''),(''),'','hand','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n",
    );
    for (i, p) in pts.iter().enumerate() {
        t += &format!("#{}=CARTESIAN_POINT('',({:.1},{:.1},{:.1}));\n#{}=VERTEX_POINT('',#{});\n", 200 + i, p[0], p[1], p[2], 220 + i, 200 + i);
    }
    // Corners counter-clockwise about the outward normal, and that normal.
    let faces: [([usize; 4], [f64; 3]); 5] = [
        ([0, 3, 2, 1], [0., 0., -1.]),
        ([0, 1, 5, 4], [0., -1., 0.]),
        ([1, 2, 6, 5], [1., 0., 0.]),
        ([2, 3, 7, 6], [0., 1., 0.]),
        ([3, 0, 4, 7], [-1., 0., 0.]),
    ];
    let mut edges: Vec<(usize, usize)> = Vec::new();
    let mut face_ids = Vec::new();
    for (f, (corners, n)) in faces.iter().enumerate() {
        let base = 400 + f * 20;
        let mut uses = Vec::new();
        for k in 0..4 {
            let (a, z) = (corners[k], corners[(k + 1) % 4]);
            let key = (a.min(z), a.max(z));
            let e = match edges.iter().position(|x| *x == key) {
                Some(e) => e,
                None => {
                    edges.push(key);
                    edges.len() - 1
                }
            };
            t += &format!("#{}=ORIENTED_EDGE('',*,*,#{},{});\n", base + k, 320 + e, if a < z { ".T." } else { ".F." });
            uses.push(format!("#{}", base + k));
        }
        let o = pts[corners[0]];
        t += &format!("#{}=EDGE_LOOP('',({}));\n#{}=FACE_OUTER_BOUND('',#{},.T.);\n", base + 5, uses.join(","), base + 6, base + 5);
        t += &format!(
            "#{}=CARTESIAN_POINT('',({:.1},{:.1},{:.1}));\n#{}=DIRECTION('',({:.1},{:.1},{:.1}));\n",
            base + 7,
            o[0],
            o[1],
            o[2],
            base + 8,
            n[0],
            n[1],
            n[2]
        );
        t += &format!("#{}=AXIS2_PLACEMENT_3D('',#{},#{},$);\n#{}=PLANE('',#{});\n", base + 9, base + 7, base + 8, base + 10, base + 9);
        t += &format!("#{}=ADVANCED_FACE('',(#{}),#{},.T.);\n", base + 11, base + 6, base + 10);
        face_ids.push(format!("#{}", base + 11));
    }
    for (e, (a, z)) in edges.iter().enumerate() {
        let d: Vec<f64> = (0..3).map(|k| pts[*z][k] - pts[*a][k]).collect();
        t += &format!("#{}=DIRECTION('',({:.1},{:.1},{:.1}));\n#{}=VECTOR('',#{},1.);\n", 340 + 2 * e, d[0], d[1], d[2], 341 + 2 * e, 340 + 2 * e);
        t += &format!(
            "#{}=LINE('',#{},#{});\n#{}=EDGE_CURVE('',#{},#{},#{},.T.);\n",
            300 + e,
            200 + a,
            341 + 2 * e,
            320 + e,
            220 + a,
            220 + z,
            300 + e
        );
    }
    t += &format!("#100=CLOSED_SHELL('',({}));\n#101=MANIFOLD_SOLID_BREP('Cube',#100);\n", face_ids.join(","));
    t += "#10=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#11))GLOBAL_UNIT_ASSIGNED_CONTEXT((#12,#13))REPRESENTATION_CONTEXT('',''));\n";
    t += "#11=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-6),#12,'','');\n#12=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n";
    t += "#13=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n#9=ADVANCED_BREP_SHAPE_REPRESENTATION('Open',(#101),#10);\n";
    t += "ENDSEC;\nEND-ISO-10303-21;\n";
    let path = dir.join("open.step");
    std::fs::write(&path, t).unwrap_or_else(|e| panic!("{e}"));
    path.to_string_lossy().to_string()
}

/// `surface_bodies` names each body that came in as open surfaces because no closed solid could be
/// made of it, with why, and is left out of the reply when every body is a solid; with
/// `split_to_files` too.
#[test]
fn surface_bodies_are_listed_only_when_a_body_fell_back_to_surfaces() {
    let dir = folder("surface-bodies");
    let block = block_file(&dir);
    let frame = frame_file(&dir);
    let open = open_cube_file(&dir);
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let mut run = |p: Value| {
        let r = s.execute("file.insert_step", &p).unwrap_or_else(|e| panic!("{p}: {e}"));
        matches(&r);
        r
    };

    // Closed solids, in one part and in an assembly, flat or split: nothing falls back, and the
    // reply carries no such key.
    let plain = run(json!({"path": block}));
    assert!(plain.get("surface_bodies").is_none(), "{plain}");
    let assembly = run(json!({"path": frame}));
    assert!(assembly.get("surface_bodies").is_none(), "{assembly}");
    let flat = run(json!({"path": frame, "flatten": true}));
    assert!(flat.get("surface_bodies").is_none(), "{flat}");

    // An open shell: its body is listed with the reason, which the warnings give too.
    let surfaced = run(json!({"path": open}));
    let listed = surfaced["surface_bodies"].as_array().unwrap_or_else(|| panic!("{surfaced}"));
    assert_eq!(listed.len(), 1, "{surfaced}");
    assert!(listed[0]["name"].as_str().is_some_and(|n| !n.is_empty()), "{surfaced}");
    let why = listed[0]["reason"].as_str().unwrap_or_default();
    assert!(why.contains("not closed"), "{surfaced}");
    assert!(
        surfaced["warnings"]
            .as_array()
            .is_some_and(|w| w.iter().any(|w| w.as_str().is_some_and(|w| w.contains("imported as surfaces") && w.contains(why)))),
        "{surfaced}"
    );

    // Split to files: the same list, and still none for a file of solids.
    let parts = dir.join("parts");
    std::fs::create_dir_all(&parts).unwrap();
    let split = run(json!({"path": open, "split_to_files": true, "split_folder": parts.to_string_lossy(), "overwrite": true}));
    assert_eq!(split["surface_bodies"].as_array().map(Vec::len), Some(1), "{split}");
    let solids = run(json!({"path": frame, "split_to_files": true, "split_folder": parts.to_string_lossy(), "overwrite": true}));
    assert!(solids.get("surface_bodies").is_none(), "{solids}");
}

/// The STEP file at `path` again as `name`, with `entities` in its DATA section, `VERSION_OF_<name>`
/// in them the version of the product called so, and `after` behind its end.
fn stating(path: &str, name: &str, entities: &str, after: &str) -> String {
    let text = std::fs::read_to_string(path).unwrap();
    let id = |line: &str| line.split('=').next().unwrap_or_default().trim().to_string();
    let mut entities = entities.to_string();
    for product in text.lines().filter(|line| line.contains("=PRODUCT(")) {
        let called = product.split('\'').nth(3).unwrap_or_default();
        let version =
            text.lines().find(|line| line.contains("=PRODUCT_DEFINITION_FORMATION(") && line.contains(&format!(",{})", id(product)))).unwrap();
        entities = entities.replace(&format!("VERSION_OF_{called}"), &id(version));
    }
    assert!(!entities.contains("VERSION_OF_"), "{entities}");
    let (head, tail) = text.rsplit_once("ENDSEC;").unwrap();
    let to = Path::new(path).with_file_name(name);
    std::fs::write(&to, format!("{head}{entities}ENDSEC;{tail}{after}")).unwrap();
    to.to_string_lossy().to_string()
}

/// #40825: `handling` quotes the security class of one of two parts, with the part and its two
/// placements, and says that the file is signed: the same from `file.insert_step`, for one body and
/// split to files too, and from `doc.open`, also when the import is reused. It is no warning. A long
/// text is whole in its own field and cut in the line.
#[test]
fn handling_quotes_what_the_file_states() {
    let dir = folder("handling");
    let frame = frame_file(&dir);
    let long = "export controlled ".repeat(600);
    let marks = format!(
        "#90001=SECURITY_CLASSIFICATION_LEVEL('confidential');\n#90002=SECURITY_CLASSIFICATION('Rule 7','{long}',#90001);\n\
         #90003=APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT(#90002,(VERSION_OF_Post));\n"
    );
    let marked = stating(&frame, "marked.step", &marks, "SIGNATURE;\nAAAA\nENDSEC;\n");
    let cut: String = long.chars().take(100).collect();
    let expected = json!([
        {
            "kind": "security_class",
            "text": format!("security class \"confidential\", name \"Rule 7\", purpose \"{cut}…\", for Post (2 placements)"),
            "level": "confidential",
            "name": "Rule 7",
            "purpose": long.trim(),
            "targets": [{"kind": "part", "name": "Post", "placements": 2}],
        },
        {"kind": "signature", "text": "1 signature, not checked", "count": 1},
    ]);

    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let plain = s.execute("file.insert_step", &json!({"path": frame})).unwrap();
    matches(&plain);
    assert!(plain.get("handling").is_none() && plain.get("skipped_sections").is_none(), "{plain}");
    let read = s.execute("file.insert_step", &json!({"path": marked})).unwrap();
    matches(&read);
    assert_eq!(read["handling"], expected, "{read}");
    assert!(read.get("skipped_sections").is_none(), "a signature is in `handling`: {read}");
    assert_eq!(read["warnings"], plain["warnings"], "it is no warning");
    let one = s.execute("file.insert_step", &json!({"path": marked, "body_index": 0})).unwrap();
    assert_eq!(one["handling"], expected, "the file's rules hold for one of its bodies: {one}");
    let parts = dir.join("parts");
    std::fs::create_dir_all(&parts).unwrap();
    let split = json!({"path": marked, "split_to_files": true, "split_folder": parts.to_string_lossy()});
    let split = s.execute("file.insert_step", &split).unwrap();
    matches(&split);
    assert_eq!(split["handling"], expected, "{split}");
    for _ in 0..2 {
        let opened = Session::default().execute("doc.open", &json!({"path": marked})).unwrap();
        assert_eq!(opened["handling"], expected, "{opened}");
    }
}

/// The class without a name and a purpose is marked as such. A class on nothing, on more things
/// than a line names, and on a document say so, and the sections passed over are counted.
#[test]
fn handling_tells_bare_classes_and_names_what_a_class_is_on() {
    let dir = folder("handling-bare");
    let frame = frame_file(&dir);
    let marks = "#90001=SECURITY_CLASSIFICATION_LEVEL('unclassified');\n#90002=SECURITY_CLASSIFICATION('',' ',#90001);\n\
                 #90003=CC_DESIGN_SECURITY_CLASSIFICATION(#90002,(VERSION_OF_Frame));\n\
                 #90004=SECURITY_CLASSIFICATION('','drawings\n  only',$);\n\
                 #90005=SECURITY_CLASSIFICATION('Rule 7','',#90001);\n#90006=DOCUMENT('D-7','','',$);\n\
                 #90007=APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT(#90005,(#90006,VERSION_OF_Post,VERSION_OF_Plate,VERSION_OF_Frame));\n";
    let marked = stating(&frame, "marked.step", marks, "");
    let text = std::fs::read_to_string(&marked).unwrap().replacen("DATA;", "ANCHOR;\n<a>=#1;\nENDSEC;\nDATA;", 1);
    std::fs::write(&marked, text).unwrap();
    let read = Session::default().execute("file.insert_step", &json!({"path": marked})).unwrap();
    matches(&read);
    let rules = read["handling"].as_array().unwrap();
    let lines: Vec<_> = rules.iter().map(|rule| (rule["text"].as_str().unwrap(), rule["bare"] == true)).collect();
    assert_eq!(
        lines,
        [
            ("security class, purpose \"drawings only\", for no part the file names", false),
            ("security class \"unclassified\", name \"Rule 7\", for D-7, Post (2 placements), Plate and 1 more", false),
            ("security class \"unclassified\", for Frame", true),
        ]
    );
    assert_eq!(rules[1]["targets"][0], json!({"kind": "document", "name": "D-7"}));
    assert_eq!(read["skipped_sections"], json!({"anchor": 1, "reference": 0}));
}

/// The reply says what it leaves out: a class past the first 100, and the end of a text that is
/// longer than what is kept of a file's texts. Neither is a warning.
#[test]
fn handling_says_what_it_leaves_out() {
    let dir = folder("handling-limits");
    let frame = frame_file(&dir);
    let mut marks = String::from("#90001=SECURITY_CLASSIFICATION_LEVEL('secret');\n");
    for k in 0..101 {
        let purpose = if k == 0 { "x".repeat(1_100_000) } else { "drawings only".into() };
        marks += &format!("#{}=SECURITY_CLASSIFICATION('Rule {k}','{purpose}',#90001);\n", 90_010 + k);
    }
    let marked = stating(&frame, "marked.step", &marks, "");
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let plain = s.execute("file.insert_step", &json!({"path": frame})).unwrap();
    let read = s.execute("file.insert_step", &json!({"path": marked})).unwrap();
    matches(&read);
    assert_eq!(read["warnings"], plain["warnings"]);
    let rules = read["handling"].as_array().unwrap();
    assert_eq!(rules.len(), 101);
    assert_eq!((&rules[0]["purpose"], &rules[0]["shortened"]), (&json!(format!("{}…", "x".repeat(100))), &json!(true)));
    let whole = json!({
        "kind": "security_class",
        "text": "security class \"secret\", name \"Rule 99\", purpose \"drawings only\", for no part the file names",
        "level": "secret",
        "name": "Rule 99",
        "purpose": "drawings only",
    });
    assert_eq!(rules[99], whole);
    assert_eq!(rules[100], json!({"kind": "more_security_classes", "text": "1 more security class, not listed", "count": 1}));
}
