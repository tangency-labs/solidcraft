use std::time::Duration;

use serde_json::Value;
use solidcraft_derive::json;

use super::{
    Export3mfParams, ExportMeshParams, ExportMjcfParams, ExportParams, ExportResult, ExportSdfParams, ExportStepParams, ExportStlParams,
    ExportUrdfParams, FileExportResult, NewerFileReport, OpenElsewhere, OpenParams, OpenResult, OpenedDesign, RecoverParams, RecoverResult,
    RecoveryDiscardParams, RecoveryDiscardResult, RecoveryListParams, RecoveryListResult, UsdPurpose,
};
use crate::Session;
use crate::recovery::Autosaver;
use crate::schema::tests::{assert_keys, assert_strict_keeps_todays_errors, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(
        input_schema_for::<ExportStepParams>(),
        &[
            "ap242_edition",
            "bodies",
            "check_uncertainty",
            "dry_run",
            "face_names",
            "instance_suffix",
            "named_selections",
            "path",
            "persistent_face_names",
            "pmi",
            "sketch_curves",
            "stamp",
            "structure",
            "units",
            "visible_only",
        ],
    );
    assert_keys(
        input_schema_for::<ExportMeshParams>(),
        &[
            "bodies",
            "chord",
            "curved_faces",
            "face_names",
            "feature_edges",
            "flat_faces",
            "named_selections",
            "path",
            "quality",
            "require_named_faces",
            "require_watertight",
            "solids",
            "stamp",
            "units",
            "unnamed_solid",
            "visible_only",
        ],
    );
    assert_keys(
        input_schema_for::<ExportStlParams>(),
        &[
            "ascii",
            "bodies",
            "chord",
            "curved_faces",
            "face_names",
            "flat_faces",
            "lay_on_print_faces",
            "named_selections",
            "path",
            "quality",
            "require_named_faces",
            "require_watertight",
            "side_by_side",
            "solids",
            "units",
            "unnamed_solid",
            "visible_only",
        ],
    );
    assert_keys(
        input_schema_for::<Export3mfParams>(),
        &[
            "bodies",
            "chord",
            "curved_faces",
            "flat_faces",
            "lay_on_print_faces",
            "objects",
            "path",
            "quality",
            "require_watertight",
            "side_by_side",
            "visible_only",
        ],
    );
    assert_keys(
        input_schema_for::<ExportUrdfParams>(),
        &["chord", "effort", "expand_linked", "images", "mesh_prefix", "mimic", "path", "place_meshes", "pose", "quality", "velocity"],
    );
    assert_keys(
        input_schema_for::<ExportSdfParams>(),
        &[
            "bodies",
            "chord",
            "expand_linked",
            "gravity",
            "kinematics",
            "mesh_uris",
            "model_uris",
            "name",
            "path",
            "pose",
            "quality",
            "simple_collisions",
            "static",
        ],
    );
    assert_keys(input_schema_for::<ExportMjcfParams>(), &["expand_linked", "path", "pose", "tendons"]);
    assert_keys(
        input_schema_for::<ExportParams>(),
        &[
            "base_frame",
            "bodies",
            "chord",
            "couplings",
            "curved_faces",
            "effort",
            "exact_brep",
            "expand_linked",
            "face_ids",
            "face_names",
            "feature_edges",
            "flat_faces",
            "floating_base",
            "follower_margin",
            "format",
            "gravity",
            "hierarchy",
            "images",
            "instance_suffix",
            "kinematics",
            "lay_on_print_faces",
            "link_names",
            "mesh_prefix",
            "mesh_uris",
            "mimic",
            "model_threads",
            "model_uris",
            "name",
            "named_selections",
            "objects",
            "options",
            "overwrite",
            "path",
            "physics",
            "physics_scene",
            "place_meshes",
            "pose",
            "purpose",
            "quality",
            "read_back",
            "render_setup",
            "require_named_faces",
            "require_watertight",
            "self_collision",
            "side_by_side",
            "simple_collisions",
            "sketch_curves",
            "sketch_curves_only",
            "solids",
            "stamp",
            "static",
            "tendons",
            "thread_clearance",
            "units",
            "unnamed_solid",
            "velocity",
            "visible_only",
            "writer",
        ],
    );
    assert_keys(
        input_schema_for::<OpenParams>(),
        &[
            "body_index",
            "color",
            "component_bodies",
            "components",
            "copper",
            "design_units",
            "folder",
            "format",
            "geometry",
            "history",
            "holes",
            "linked_bodies",
            "max_points",
            "names",
            "new_tab",
            "options",
            "origin",
            "overwrite",
            "path",
            "pmi",
            "read_only",
            "reader",
            "representation",
            "reuse_import",
            "silkscreen",
            "solder_mask",
            "split_folder",
            "split_to_files",
            "stackup",
            "structure",
            "svg_placement",
            "tab",
            "thickness",
            "units",
            "unlocked",
            "up",
            "verify",
        ],
    );
    assert_keys(input_schema_for::<RecoveryListParams>(), &["dir"]);
    assert_keys(input_schema_for::<RecoverParams>(), &["dir", "discard", "id", "linked_bodies"]);
    assert_keys(input_schema_for::<RecoveryDiscardParams>(), &["all", "dir", "id"]);
}

/// The input and reply schemas list the same AP242 editions as the command.
#[test]
fn the_step_edition_schema_lists_what_the_type_reads() {
    for schema in [input_schema_for::<ExportStepParams>(), output_schema_for::<ExportResult>()] {
        assert_eq!(schema.as_value()["$defs"]["StepEditionParam"]["enum"], json!([1, 2, 3, 4]));
    }
    for (edition, reads) in [
        (json!(1), true),
        (json!(2), true),
        (json!(3), true),
        (json!(4), true),
        (json!(null), true),
        (json!(0), false),
        (json!(5), false),
        (json!("3"), false),
    ] {
        let read = serde_json::from_value::<ExportStepParams>(json!({"path": "a.step", "ap242_edition": edition}));
        assert_eq!(read.is_ok(), reads, "{edition}");
    }
}

/// The schema lists the STEP length units the type reads, and nothing else.
#[test]
fn the_step_unit_schema_lists_what_the_type_reads() {
    let schema = input_schema_for::<ExportStepParams>();
    assert_eq!(schema.as_value()["$defs"]["StepUnitParam"]["enum"], json!(["mm", "cm", "m", "in", "ft"]));
    for (units, reads) in [(json!("mm"), true), (json!("ft"), true), (json!(null), true), (json!("inch"), false), (json!(1), false)] {
        let read = serde_json::from_value::<ExportStepParams>(json!({"path": "a.step", "units": units}));
        assert_eq!(read.is_ok(), reads, "{units}");
    }
}

/// `file.export_step` accepts `named_selections` as either a boolean or a non-empty list of
/// saved face-only selection names, allowing callers to export one discipline's face set even
/// when other saved selections overlap the same faces.
#[cfg(feature = "solidcore")]
#[test]
fn export_step_accepts_a_list_of_named_selections_and_skips_unlisted_overlaps() {
    let d = folder("step-named-list");
    let at = |name: &str| d.join(name).to_string_lossy().to_string();
    for level in [ParamCheck::Off, ParamCheck::Strict] {
        let mut s = crate::schema::tests::session_at(level);
        s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 20, "body_name": "Manifold"})).unwrap();
        s.execute("named_selection.save", &json!({"name": "cfd_inlet", "items": [{"type": "face", "body": "Manifold", "point": [0, 15, 10]}]}))
            .unwrap();
        s.execute("named_selection.save", &json!({"name": "fea_flange_load", "items": [{"type": "face", "body": "Manifold", "point": [0, 15, 10]}]}))
            .unwrap();
        s.execute("named_selection.save", &json!({"name": "fea_fixed_base", "items": [{"type": "face", "body": "Manifold", "point": [20, 15, 0]}]}))
            .unwrap();

        // Exporting all selections (`true`) fails fast on the overlapping -X face.
        let all_err = s.execute("file.export_step", &json!({"path": at("all.step"), "named_selections": true})).unwrap_err().to_string();
        assert!(all_err.contains("cfd_inlet") && all_err.contains("fea_flange_load"), "{all_err}");
        assert!(!d.join("all.step").exists());

        // Selecting the FEA subset exports cleanly with `fea_flange_load` and `fea_fixed_base`,
        // omitting `cfd_inlet`.
        let step_path = at(&format!("fea_{level:?}.step"));
        let reply = s.execute("file.export_step", &json!({"path": step_path, "named_selections": ["fea_flange_load", "fea_fixed_base"]})).unwrap();
        assert!(reply.get("param_warnings").is_none(), "{reply}");
        let step_text = std::fs::read_to_string(&step_path).unwrap();
        assert!(step_text.contains("ADVANCED_FACE('fea_flange_load'"), "{step_text}");
        assert!(step_text.contains("ADVANCED_FACE('fea_fixed_base'"), "{step_text}");
        assert!(!step_text.contains("cfd_inlet"), "{step_text}");

        // Invalid lists, unknown selection names, and `structure` combinations fail without writing.
        for bad_call in [
            json!({"path": at("bad_empty.step"), "named_selections": []}),
            json!({"path": at("bad_blank.step"), "named_selections": ["  "]}),
            json!({"path": at("bad_missing.step"), "named_selections": ["no_such_selection"]}),
            json!({"path": at("bad_struct.step"), "named_selections": ["fea_flange_load"], "structure": "products"}),
        ] {
            assert!(s.execute("file.export_step", &bad_call).is_err(), "{level:?}: {bad_call}");
        }
        for name in ["bad_empty.step", "bad_blank.step", "bad_missing.step", "bad_struct.step"] {
            assert!(!d.join(name).exists(), "{name}");
        }
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// `require_watertight` reports per-body closure counts on STL, OBJ, and 3MF exports, refuses
/// open surfaces before writing when true, and is refused on non-mesh formats.
#[cfg(feature = "solidcore")]
#[test]
fn export_require_watertight_reports_topology_and_refuses_open_surface() {
    let d = folder("mesh-watertight");
    let at = |name: &str| d.join(name).to_string_lossy().to_string();
    for level in [ParamCheck::Off, ParamCheck::Strict] {
        let mut s = crate::schema::tests::session_at(level);
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 20, "body_name": "Block"})).unwrap();

        // Default export omits `mesh_topology`.
        let default_reply = s.execute("file.export_obj", &json!({"path": at(&format!("default_{level:?}.obj"))})).unwrap();
        assert!(default_reply.get("mesh_topology").is_none(), "{default_reply}");

        // Closed solid with `require_watertight: true` passes across OBJ, STL, 3MF, and save_mesh.
        for (cmd, file) in [
            ("file.export_obj", format!("closed_{level:?}.obj")),
            ("file.export_stl", format!("closed_{level:?}.stl")),
            ("file.export_3mf", format!("closed_{level:?}.3mf")),
            ("file.save_mesh", format!("saved_{level:?}.stl")),
        ] {
            let reply = s.execute(cmd, &json!({"path": at(&file), "require_watertight": true})).unwrap();
            assert!(reply.get("param_warnings").is_none(), "{cmd}: {reply}");
            assert_eq!(
                reply["mesh_topology"],
                json!([{"body": "Block", "watertight": true, "open_edges": 0, "non_manifold_edges": 0, "inverted_edges": 0}]),
                "{cmd}: {reply}"
            );
        }

        // Non-mesh format refuses `require_watertight` before writing.
        let step_path = at(&format!("bad_{level:?}.step"));
        assert!(s.execute("file.export", &json!({"path": step_path, "require_watertight": true})).is_err());
        assert!(!std::path::Path::new(&step_path).exists());

        // Unstitching one face opens the shell: `require_watertight: true` refuses before writing,
        // while `require_watertight: false` writes and reports `watertight: false` with open edges.
        s.execute("surface.unstitch", &json!({"body": "Block", "faces": [[10, 10, 20]]})).unwrap();
        let refused_path = at(&format!("open_refused_{level:?}.obj"));
        let err =
            s.execute("file.export_obj", &json!({"path": refused_path, "bodies": ["Block"], "require_watertight": true})).unwrap_err().to_string();
        assert!(err.contains("watertight") && err.contains("Block") && err.contains("open edge"), "{err}");
        assert!(!std::path::Path::new(&refused_path).exists());

        let report_path = at(&format!("open_report_{level:?}.obj"));
        let report_reply = s.execute("file.export_obj", &json!({"path": report_path, "bodies": ["Block"], "require_watertight": false})).unwrap();
        assert!(std::path::Path::new(&report_path).exists());
        let topo = report_reply["mesh_topology"].as_array().unwrap();
        assert_eq!(topo.len(), 1);
        assert_eq!(topo[0]["body"], json!("Block"));
        assert_eq!(topo[0]["watertight"], json!(false));
        assert!(topo[0]["open_edges"].as_u64().unwrap() > 0, "{report_reply}");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// The words the open contract takes are the ones the handler's readers take, and its limits
/// are the point cloud command's.
#[test]
fn open_values_are_read_as_the_handler_reads_them() {
    let ok = |p: Value| serde_json::from_value::<OpenParams>(p).is_ok();
    assert!(ok(json!({"path": "a.step", "up": " Y ", "names": "Product"})));
    assert!(ok(json!({"path": "a.step", "up": null, "names": null, "read_only": null})));
    assert!(ok(json!({"path": "a.ply", "units": "FT", "max_points": 20_000_000})));
    assert!(!ok(json!({"path": "a.ply", "units": "yd"})));
    assert!(!ok(json!({"path": "a.ply", "max_points": 0})));
    assert!(!ok(json!({"path": "a.ply", "max_points": 20_000_001})));
    assert!(!ok(json!({"path": "a.ply", "max_points": 1.5})));
    assert!(!ok(json!({"path": "x".repeat(4096)})));
    assert!(ok(json!({"path": "x".repeat(4095)})));
    let units: Vec<&str> = solidcraft_doc::point_cloud::UNITS.iter().map(|(u, _)| *u).collect();
    let schema = input_schema_for::<OpenParams>();
    assert_eq!(schema.as_value()["$defs"]["CloudUnits"]["enum"], json!(units));
    // The same words as pointcloud.insert says them.
    let mut s = crate::session();
    for (key, bad) in [("units", json!("yd")), ("max_points", json!(0))] {
        let said = s.execute("pointcloud.insert", &json!({"path": "a.ply", key: bad})).unwrap_err().to_string();
        let mine = serde_json::from_value::<OpenParams>(json!({"path": "a.ply", key: bad})).unwrap_err().to_string();
        let words = mine.split(" at line").next().unwrap_or_default();
        assert!(said.contains(words), "{said} / {words}");
    }
}

fn dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("solidcraft-open-schemas-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap_or_else(|e| panic!("{e}"));
    d
}

/// Every kind of file `doc.open` opens, and the recovery commands, in Warn: each reply matches its
/// output schema and carries no warning; a misspelt key's warning still matches.
#[test]
fn replies_match_the_output_schema() {
    let d = dir("replies");
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"));
    let matches = |schema: schemars::Schema, id: &str, reply: &Value| {
        let schema = schema.as_value();
        assert!(conforms(schema, schema, reply), "{id}: {reply} doesn't match {schema}");
    };
    let opened = |reply: &Value| {
        assert!(reply.get("param_warnings").is_none(), "{reply}");
        matches(output_schema_for::<OpenResult>(), "doc.open", reply);
    };
    let at = |name: &str| d.join(name).to_string_lossy().to_string();

    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    // A design, plain and read-only.
    run(&mut s, "file.save_as", json!({"path": at("part.sc")}));
    let design = run(&mut s, "doc.open", json!({"path": at("part.sc")}));
    assert_eq!((design["features"].as_u64(), design.get("read_only")), (Some(1), None), "{design}");
    opened(&design);
    let read_only = run(&mut s, "doc.open", json!({"path": at("part.sc"), "read_only": true}));
    assert_eq!(read_only["read_only"], true, "{read_only}");
    opened(&read_only);
    // STEP, with its options, and meshes.
    let exported = run(&mut s, "file.export_step", json!({"path": at("part.step"), "ap242_edition": 2}));
    assert_eq!(exported["ap242_edition"], 2);
    assert!(exported.get("param_warnings").is_none(), "{exported}");
    matches(output_schema_for::<ExportResult>(), "file.export_step", &exported);
    for options in [json!({}), json!({"up": "y", "names": "Product"}), json!({"up": "Z", "names": null})] {
        let mut p = json!({"path": at("part.step")});
        if let Some(o) = p.as_object_mut() {
            o.extend(options.as_object().cloned().unwrap_or_default());
        }
        let step = run(&mut s, "doc.open", p);
        assert!(step["component"].is_u64() && step["bodies"].is_array(), "{step}");
        assert!(step.get("system").is_some() && step.get("occurrence").is_some() && step.get("feature").is_none(), "{step}");
        opened(&step);
    }
    let turned = run(&mut s, "doc.open", json!({"path": at("part.step"), "up": "y"}));
    assert!(turned["stand_up"].is_u64(), "{turned}");
    run(&mut s, "file.export_stl", json!({"path": at("part.stl")}));
    run(&mut s, "file.export_3mf", json!({"path": at("part.3mf")}));
    run(&mut s, "file.export_obj", json!({"path": at("part.obj")}));
    for name in ["part.stl", "part.3mf", "part.obj"] {
        let mesh = run(&mut s, "doc.open", json!({"path": at(name)}));
        assert!(mesh["component"].is_u64() && mesh.get("system").is_none(), "{name}: {mesh}");
        opened(&mesh);
    }
    // An STL file in another unit.
    let scaled = run(&mut s, "doc.open", json!({"path": at("part.stl"), "units": "cm"}));
    assert!(scaled["component"].is_u64(), "{scaled}");
    opened(&scaled);
    // A drawing, as DXF and as SVG.
    run(&mut s, "sketch.create", json!({"plane": "XY"}));
    run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [30, 20]}));
    run(&mut s, "sketch.export_dxf", json!({"path": at("drawing.dxf")}));
    run(&mut s, "sketch.finish", json!({}));
    std::fs::write(
        at("drawing.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="30"><rect x="0" y="0" width="40" height="30"/></svg>"#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    for name in ["drawing.dxf", "drawing.svg"] {
        let drawing = run(&mut s, "doc.open", json!({"path": at(name)}));
        assert!(drawing["sketch"].is_u64() && drawing.get("created_sketch").is_some(), "{name}: {drawing}");
        let mut keys: Vec<&str> = drawing.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
        keys.sort();
        assert_eq!(keys, ["created_sketch", "curves", "errors", "features", "info", "name", "path", "sketch", "texts"], "{drawing}");
        opened(&drawing);
    }
    // A point cloud.
    std::fs::write(at("cloud.xyz"), "0 0 0\n1 0 0\n0 1 0\n0 0 1\n").unwrap_or_else(|e| panic!("{e}"));
    let cloud = run(&mut s, "doc.open", json!({"path": at("cloud.xyz"), "units": "cm", "max_points": 100}));
    assert_eq!(cloud["points"], 4, "{cloud}");
    let mut keys: Vec<&str> = cloud.as_object().map(|o| o.keys().map(String::as_str).collect()).unwrap_or_default();
    keys.sort();
    assert_eq!(keys, ["bounds", "cloud", "errors", "features", "path", "points", "source_points", "warnings"], "{cloud}");
    opened(&cloud);
    // Another app's lock, and a misspelt key.
    let busy = OpenedDesign {
        path: "a.sc".into(),
        features: 0,
        errors: 0,
        name: "a".into(),
        read_only: None,
        read_only_on_disk: None,
        open_elsewhere: Some(OpenElsewhere { host: "h".into(), user: "u".into(), app: "1".into(), opened: 7 }),
        newer_file: None,
        warnings: None,
        link_warning: None,
        print_faces_left_out: Vec::new(),
        param_warnings: Vec::new(),
        signature: None,
        drawing_file: None,
    };
    matches(output_schema_for::<OpenResult>(), "doc.open", &serde_json::to_value(OpenResult::Design(busy)).unwrap_or_default());
    // A design a newer SolidCraft saved: the notice and what wasn't read.
    let newer = OpenedDesign {
        path: "a.sc".into(),
        features: 0,
        errors: 0,
        name: "a".into(),
        read_only: None,
        read_only_on_disk: None,
        open_elsewhere: None,
        newer_file: Some(NewerFileReport {
            format: 99,
            reads_up_to: 50,
            unknown_changes: vec!["gyroid_lattice".into()],
            not_understood: vec!["feature 3".into()],
            notice: "Saved by a newer SolidCraft".into(),
        }),
        warnings: Some(vec!["Saved by a newer SolidCraft".into(), "Not read: feature 3. Saving keeps it.".into()]),
        link_warning: None,
        print_faces_left_out: Vec::new(),
        param_warnings: Vec::new(),
        signature: None,
        drawing_file: None,
    };
    matches(output_schema_for::<OpenResult>(), "doc.open", &serde_json::to_value(OpenResult::Design(newer)).unwrap_or_default());
    let warned = run(&mut s, "doc.open", json!({"path": at("part.sc"), "pathh": 1}));
    assert!(warned["param_warnings"].as_array().is_some_and(|w| !w.is_empty()), "{warned}");
    matches(output_schema_for::<OpenResult>(), "doc.open", &warned);

    // The recovery commands, on a folder with two entries.
    let rec = at("recovery");
    let mut ids = Vec::new();
    for _ in 0..2 {
        let mut made = crate::session();
        made.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap_or_else(|e| panic!("{e}"));
        let mut saver = Autosaver::new(std::path::Path::new(&rec), Duration::from_secs(3600)).unwrap_or_else(|e| panic!("{e}"));
        assert!(saver.save(&made).unwrap_or(false));
        ids.push(saver.id.clone());
    }
    let list = run(&mut s, "doc.recovery_list", json!({"dir": rec}));
    assert!(list.get("param_warnings").is_none() && list["designs"].as_array().map(Vec::len) == Some(2), "{list}");
    matches(output_schema_for::<RecoveryListResult>(), "doc.recovery_list", &list);
    let empty = run(&mut s, "doc.recovery_list", json!({"dir": at("nothing")}));
    assert_eq!(empty["designs"], json!([]), "{empty}");
    matches(output_schema_for::<RecoveryListResult>(), "doc.recovery_list", &empty);
    let default = run(&mut s, "doc.recovery_list", json!({}));
    matches(output_schema_for::<RecoveryListResult>(), "doc.recovery_list", &default);
    let recovered = run(&mut s, "doc.recover", json!({"dir": rec, "id": ids[0]}));
    assert!(recovered.get("param_warnings").is_none() && recovered["features"] == 1, "{recovered}");
    matches(output_schema_for::<RecoverResult>(), "doc.recover", &recovered);
    let recovered = run(&mut s, "doc.recover", json!({"dir": rec, "id": ids[0], "discard": true}));
    matches(output_schema_for::<RecoverResult>(), "doc.recover", &recovered);
    let one = run(&mut s, "doc.recovery_discard", json!({"dir": rec, "id": ids[1]}));
    assert!(one.get("param_warnings").is_none() && one["discarded"] == json!([ids[1]]), "{one}");
    matches(output_schema_for::<RecoveryDiscardResult>(), "doc.recovery_discard", &one);
    let all = run(&mut s, "doc.recovery_discard", json!({"dir": rec, "all": true}));
    assert_eq!(all["discarded"], json!([]), "{all}");
    matches(output_schema_for::<RecoveryDiscardResult>(), "doc.recovery_discard", &all);
    let warned = run(&mut s, "doc.recovery_discard", json!({"dir": rec, "all": true, "al": true}));
    assert!(warned["param_warnings"].as_array().is_some_and(|w| !w.is_empty()), "{warned}");
    matches(output_schema_for::<RecoveryDiscardResult>(), "doc.recovery_discard", &warned);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn bad_calls_say_what_is_wrong_and_write_nothing() {
    let dir = std::env::temp_dir().join(format!("solidcraft-export-schemas-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    let mut s = crate::session();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap_or_else(|e| panic!("{e}"));
    for cmd in
        ["file.export_step", "file.export_stl", "file.export_3mf", "file.export_obj", "file.export_urdf", "file.export_sdf", "file.export_mjcf"]
    {
        let e = s.execute(cmd, &json!({})).unwrap_err().to_string();
        assert!(e.contains(cmd) && e.contains("path"), "{cmd}: {e}");
    }
    let at = dir.join("a.stl").to_string_lossy().to_string();
    let e = s.execute("file.export_stl", &json!({"path": at, "quality": "rough"})).unwrap_err().to_string();
    assert!(e.contains("quality"), "{e}");
    s.param_check = ParamCheck::Strict;
    let e = s.execute("file.export_stl", &json!({"path": at, "objects": "component"})).unwrap_err().to_string();
    assert!(e.contains("objects"), "objects is for 3MF only: {e}");
    let e = s.execute("file.export_mjcf", &json!({"path": dir.join("r.xml").to_string_lossy(), "effort": 1})).unwrap_err().to_string();
    assert!(e.contains("effort"), "MJCF takes no effort: {e}");
    s.param_check = ParamCheck::Off;
    let e = s.execute("file.export_urdf", &json!({"path": at, "effort": -1})).unwrap_err().to_string();
    assert!(e.contains("effort"), "{e}");
    let e = s
        .execute("file.export", &json!({"path": dir.join("r.xml").to_string_lossy(), "format": "mjcf", "bodies": ["Body1"]}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("whole assembly"), "{e}");
    let model = dir.join("Model").to_string_lossy().to_string();
    for (key, value) in [("static", json!("yes")), ("model_uris", json!(1)), ("name", json!("a/b")), ("bodies", json!(["Nope"]))] {
        let e = s.execute("file.export_sdf", &json!({"path": model, key: value})).unwrap_err().to_string();
        assert!(e.contains(key) || e.contains("Nope") || e.contains("a/b"), "{key}: {e}");
    }
    // Mesh paths that are none of the four, a tick that is not true or false, and simple
    // collision shapes for a model of one link, which has no links to fit them to (#35273).
    for (key, value) in [("mesh_uris", json!("ftp")), ("simple_collisions", json!("yes")), ("simple_collisions", json!(true))] {
        let e = s.execute("file.export_sdf", &json!({"path": model, key: value})).unwrap_err().to_string();
        assert!(e.contains(key), "{key}: {e}");
    }
    // The older `model_uris` is `mesh_uris: model` when true and `relative` when false.
    for (model_uris, mesh_uris) in [(true, "file"), (false, "file"), (false, "model"), (true, "relative")] {
        let e = s.execute("file.export_sdf", &json!({"path": model, "model_uris": model_uris, "mesh_uris": mesh_uris})).unwrap_err().to_string();
        assert!(e.contains("disagree"), "{model_uris} {mesh_uris}: {e}");
    }
    assert_eq!(std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0), 0, "nothing written");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A fresh folder for one test's files.
fn folder(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("solidcraft-export-schema-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
    dir
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

/// Mark a print face on the first body of `s`, a box: its side at the lowest X.
fn mark_a_print_face(s: &mut Session) {
    let (name, bbox) = {
        let world = s.world_state().unwrap_or_else(|e| panic!("{e}"));
        let body = world.bodies.first().expect("a body");
        (body.name.clone(), solidcraft_kernel::measure_mass(&body.body).expect("measure").bbox)
    };
    let point = [bbox.min.x, (bbox.min.y + bbox.max.y) / 2.0, (bbox.min.z + bbox.max.z) / 2.0];
    run(s, "body.print_face", json!({"body": name, "point": point}));
}

/// 10 mm cubes in components A (grounded) and B, so a URDF and a 3MF with parts can be written.
fn two_cubes() -> Session {
    let mut s = crate::session();
    for (name, x) in [("A", 0), ("B", 20)] {
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": name}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [x, 0, 0]}));
        run(&mut s, "solid.box", json!({"length": 2, "width": 2, "height": 2, "corner": [x, 0, 10], "operation": "new"}));
    }
    let a = s.doc.find_component("A").and_then(|c| s.doc.occurrence_of(c)).map(|o| o.id).unwrap_or(0);
    run(&mut s, "occurrence.ground", json!({"occurrence": a, "grounded": true}));
    s
}

#[test]
fn strict_keeps_todays_errors() {
    let dir = folder("strict");
    let at = |name: &str| dir.join(name).to_string_lossy().to_string();
    assert_strict_keeps_todays_errors(&[
        ("file.export", json!({})),
        ("file.export", json!({"path": ""})),
        ("file.export", json!({"path": "  "})),
        ("file.export", json!({"path": 5})),
        ("file.export", json!({"path": null})),
        ("file.export", json!({"path": "x".repeat(4096)})),
        ("file.export", json!({"path": at("a.xyz")})),
        ("file.export", json!({"path": at("a.stl"), "format": "xyz"})),
        ("file.export", json!({"path": at("a.xyz"), "quality": "rough"})),
        ("file.export", json!({"path": at("a.stl"), "quality": "rough"})),
        ("file.export", json!({"path": at("a.stl"), "quality": 3})),
        ("file.export", json!({"path": at("a.stl"), "chord": 0})),
        ("file.export", json!({"path": at("a.stl"), "chord": 1e4})),
        ("file.export", json!({"path": at("a.stl"), "chord": "fine"})),
        ("file.export", json!({"path": at("a.stl"), "chord": 0.05, "quality": "fine"})),
        ("file.export", json!({"path": at("a.urdf"), "quality": "rough"})),
        ("file.export", json!({"path": at("a.urdf"), "chord": -1})),
        ("file.export_stl", json!({"path": at("a.stl"), "chord": 0.0001})),
        ("file.export_urdf", json!({"path": at("a.urdf"), "chord": 0.05, "quality": "standard"})),
        ("file.export", json!({"path": at("a.stl"), "objects": "component"})),
        ("file.export", json!({"path": at("a.3mf"), "objects": "parts"})),
        ("file.export", json!({"path": at("a.stl"), "bodies": [1]})),
        ("file.export", json!({"path": at("a.stl"), "bodies": 1})),
        ("file.export", json!({"path": at("a.json"), "bodies": ["Body1"]})),
        ("file.export", json!({"path": at("a.urdf"), "bodies": ["Body1"]})),
        ("file.export", json!({"path": at("a.urdf"), "effort": -1})),
        ("file.export", json!({"path": at("a.urdf"), "effort": 0})),
        ("file.export", json!({"path": at("a.urdf"), "velocity": "fast"})),
        ("file.export", json!({"path": at("a"), "format": "urdf", "velocity": 1e9})),
        ("file.export", json!({"path": at("a.step"), "lay_on_print_faces": true})),
        ("file.export", json!({"path": at("a.obj"), "lay_on_print_faces": true})),
        ("file.export", json!({"path": at("a.stl"), "lay_on_print_faces": "yes"})),
        ("file.export", json!({"path": at("a.3mf"), "lay_on_print_faces": 1})),
        ("file.export", json!({"path": at("a.urdf"), "physics": true})),
        ("file.export", json!({"path": at("a.sdf"), "physics": "yes"})),
        ("file.export", json!({"path": at("a.step"), "physics": true})),
        ("file.export", json!({"path": at("a.urdf"), "render_setup": "Studio"})),
        ("file.export", json!({"path": at("a.sdf"), "render_setup": 5})),
        ("file.export_stl", json!({"path": at("a.stl"), "lay_on_print_faces": "yes"})),
        ("file.export_3mf", json!({"path": at("a.3mf"), "lay_on_print_faces": [true]})),
        ("doc.open", json!({"path": ""})),
        ("doc.open", json!({"path": "  "})),
        ("doc.open", json!({"path": 5})),
        ("doc.open", json!({"path": null})),
        ("doc.open", json!({"path": "part.step", "up": "x"})),
        ("doc.open", json!({"path": "part.step", "up": 5})),
        ("doc.open", json!({"path": "part.glb", "up": "sideways"})),
        ("doc.open", json!({"path": "part.step", "names": "x"})),
        ("doc.open", json!({"path": "part.step", "names": 5})),
        ("doc.recover", json!({"id": 5})),
        ("doc.recover", json!({"id": null})),
        ("doc.recover", json!({"id": "nothing-here"})),
        ("doc.recovery_discard", json!({})),
        ("doc.recovery_discard", json!({"all": false})),
        ("doc.recovery_discard", json!({"id": "nothing-here"})),
        ("file.export", json!({"path": at("a.urdf"), "mimic": "yes"})),
        ("file.export", json!({"path": at("a.urdf"), "place_meshes": 1})),
    ]);
    assert_eq!(std::fs::read_dir(&dir).map(|d| d.count()).unwrap_or(0), 0, "nothing written");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Each format's keys are read only for that format, as the handler reads them: a key another
/// format takes is not checked, and `format` picks the format before the path's extension does.
#[test]
fn the_export_type_reads_each_key_only_for_its_format() {
    let read = |p: Value| serde_json::from_value::<ExportParams>(p).map_err(|e| e.to_string());
    let ok = |p: Value| read(p.clone()).unwrap_or_else(|e| panic!("{p}: {e}"));
    let p = ok(json!({"path": "a.urdf", "quality": "fine", "objects": 3, "effort": 5}));
    assert!(p.quality.is_some() && p.objects.is_none() && p.effort == Some(5.0), "{p:?}");
    // URDF meshes take `quality` or `chord` too (#20393), and refuse what the handler refuses.
    assert!(read(json!({"path": "a.urdf", "quality": "rough"})).is_err());
    let p = ok(json!({"path": "a.urdf", "chord": 0.05}));
    assert!(p.chord == Some(0.05) && p.quality.is_none(), "{p:?}");
    assert!(read(json!({"path": "a.stl", "chord": 0.05, "quality": "fine"})).is_err());
    assert!(ok(json!({"path": "a.stl", "chord": null, "quality": "fine"})).quality.is_some());
    let p = ok(json!({"path": "a.stl", "effort": -1, "velocity": "fast", "mesh_prefix": 3, "quality": " Fine "}));
    assert!(p.effort.is_none() && p.velocity.is_none() && p.mesh_prefix.is_none() && p.quality.is_some(), "{p:?}");
    assert!(ok(json!({"path": "a.stl", "format": "3mf", "objects": "component"})).objects.is_some());
    assert!(read(json!({"path": "a.3mf", "format": "stl", "objects": "component"})).is_err());
    assert!(read(json!({"path": "a", "format": "urdf", "effort": 0})).is_err());
    let p = ok(json!({"path": "a.urdf", "mimic": true, "place_meshes": false}));
    assert!(p.mimic == Some(true) && p.place_meshes == Some(false), "{p:?}");
    assert!(ok(json!({"path": "a.stl", "mimic": "yes", "place_meshes": 1})).mimic.is_none());
    // An unknown format, or no path to write to, is the handler's to refuse: nothing else is read.
    assert!(ok(json!({"path": "a.xyz", "quality": "rough", "effort": -1})).quality.is_none());
    assert!(ok(json!({"quality": "rough"})).path.is_none());
    assert!(ok(json!({"path": "a.stl", "bodies": null, "format": null, "quality": null, "objects": null})).bodies.is_none());
    // `lay_on_print_faces`: true for STL and 3MF only, false for any format, not read for URDF.
    for path in ["a.stl", "a.3mf"] {
        assert_eq!(ok(json!({"path": path, "lay_on_print_faces": true})).lay_on_print_faces, Some(true), "{path}");
    }
    assert_eq!(ok(json!({"path": "a", "format": "stla", "lay_on_print_faces": true})).lay_on_print_faces, Some(true));
    assert_eq!(ok(json!({"path": "a.step", "lay_on_print_faces": false})).lay_on_print_faces, Some(false));
    assert!(ok(json!({"path": "a.urdf", "lay_on_print_faces": "yes"})).lay_on_print_faces.is_none());
    for path in ["a.step", "a.obj", "a.glb", "a.json"] {
        let e = read(json!({"path": path, "lay_on_print_faces": true})).expect_err(path);
        assert!(e.contains("STL and 3MF"), "{path}: {e}");
    }
    let e = read(json!({"path": "a.stl", "lay_on_print_faces": "yes"})).expect_err("a string");
    assert!(e.contains("must be true or false"), "{e}");
    // `side_by_side`: read the same way.
    assert_eq!(ok(json!({"path": "a.3mf", "side_by_side": true})).side_by_side, Some(true));
    assert_eq!(ok(json!({"path": "a.step", "side_by_side": false})).side_by_side, Some(false));
    assert!(ok(json!({"path": "a.urdf", "side_by_side": "yes"})).side_by_side.is_none());
    for (path, given, why) in [("a.step", json!(true), "STL and 3MF"), ("a.stl", json!(1), "must be true or false")] {
        let e = read(json!({"path": path, "side_by_side": given})).expect_err(path);
        assert!(e.contains("side_by_side") && e.contains(why), "{path}: {e}");
    }
    // `purpose` is one of OpenUSD's two forms, as the type, the schema and the handler read it.
    assert_eq!(ok(json!({"path": "a.usda", "purpose": "distribution"})).purpose, Some(UsdPurpose::Distribution));
    let e = read(json!({"path": "a.usda", "purpose": "viewer"})).expect_err("a purpose OpenUSD does not have");
    assert!(e.contains("`purpose` must be interchange or distribution"), "{e}");
    // `require_watertight`: true or false for STL, OBJ and 3MF only.
    for path in ["a.stl", "a.obj", "a.3mf"] {
        assert_eq!(ok(json!({"path": path, "require_watertight": true})).require_watertight, Some(true), "{path}");
        assert_eq!(ok(json!({"path": path, "require_watertight": false})).require_watertight, Some(false), "{path}");
    }
    assert_eq!(ok(json!({"path": "a", "format": "stla", "require_watertight": true})).require_watertight, Some(true));
    assert_eq!(ok(json!({"path": "a", "format": "3mf-tagged", "require_watertight": true})).require_watertight, Some(true));
    for given in [json!(true), json!(false)] {
        let e = read(json!({"path": "a.step", "require_watertight": given})).expect_err("STEP");
        assert!(e.contains("STL, OBJ and 3MF"), "{given}: {e}");
    }
    let e = read(json!({"path": "a.stl", "require_watertight": "yes"})).expect_err("a string");
    assert!(e.contains("must be true or false"), "{e}");
}

/// #40200: `sketch_curves` is every shown sketch or a list by name or id, for STEP and IGES by
/// SolidCraft's own writers, and `sketch_curves_only` takes it and no choice of bodies. The type,
/// the schema and the handler read both the same.
#[test]
fn the_export_type_reads_the_curves_of_sketches_as_the_handler_does() {
    let schema = input_schema_for::<ExportParams>();
    let schema = schema.as_value();
    for path in ["a.step", "a.igs"] {
        for asked in [json!(true), json!("Rim"), json!(["Rim", 3])] {
            let p = json!({"path": path, "sketch_curves": asked, "sketch_curves_only": true});
            let read = serde_json::from_value::<ExportParams>(p.clone()).unwrap_or_else(|e| panic!("{p}: {e}"));
            assert!(read.sketch_curves.is_some_and(|c| c.0.is_some()) && read.sketch_curves_only == Some(true), "{p}");
            assert!(conforms(schema, schema, &p), "{p}");
        }
        for off in [Value::Null, json!(false), json!([])] {
            let read = serde_json::from_value::<ExportParams>(json!({"path": path, "sketch_curves": off, "sketch_curves_only": false})).unwrap();
            assert!(read.sketch_curves.is_none() && read.sketch_curves_only.is_none(), "{off}");
        }
    }
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    for (p, says) in [
        (json!({"path": "a.step", "sketch_curves": 5}), "`sketch_curves` must be"),
        (json!({"path": "a.stl", "sketch_curves": true}), "`sketch_curves` is for STEP and IGES"),
        (json!({"path": "a.igs", "sketch_curves": true, "writer": "cadmpeg"}), "not cadmpeg's"),
        (json!({"path": "a.step", "sketch_curves_only": true}), "needs `sketch_curves`"),
        (json!({"path": "a.step", "sketch_curves_only": true, "writer": "cadmpeg"}), "needs `sketch_curves`"),
        (json!({"path": "a.urdf", "sketch_curves_only": true}), "needs `sketch_curves`"),
        (json!({"path": "a.step", "sketch_curves": true, "sketch_curves_only": "yes"}), "must be true or false"),
        (json!({"path": "a.step", "sketch_curves": true, "sketch_curves_only": true, "bodies": ["Body1"]}), "leave out `bodies`"),
        (json!({"path": "a.step", "sketch_curves": true, "sketch_curves_only": true, "visible_only": true}), "leave out `bodies`"),
    ] {
        let typed = serde_json::from_value::<ExportParams>(p.clone()).expect_err("the type refuses").to_string();
        assert!(typed.contains(says), "{p}: {typed}");
        let handled = s.execute("file.export", &p).expect_err("the handler refuses").to_string();
        assert!(handled.contains(says), "{p}: {handled}");
    }
}

/// OpenUSD's `purpose` and `exact_brep` are refused for every other format, URDF, SDF and laid-out
/// prints included, by the type and by the handler alike.
#[test]
fn openusd_only_options_are_refused_for_every_other_format() {
    let mut s = crate::session();
    run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
    let calls = [
        (json!({"path": "robot.urdf", "purpose": "distribution"}), "`purpose` is for OpenUSD"),
        (json!({"path": "world.sdf", "purpose": "interchange"}), "`purpose` is for OpenUSD"),
        (json!({"path": "robot.urdf", "exact_brep": true}), "`exact_brep` is for OpenUSD"),
        (json!({"path": "part.step", "exact_brep": false}), "`exact_brep` is for OpenUSD"),
        (json!({"path": "part.stl", "lay_on_print_faces": true, "exact_brep": false}), "`exact_brep` is for OpenUSD"),
    ];
    for (p, says) in calls {
        let typed = serde_json::from_value::<ExportParams>(p.clone()).expect_err("the type refuses").to_string();
        assert!(typed.contains(says), "{p}: {typed}");
        let handled = s.execute("file.export", &p).expect_err("the handler refuses").to_string();
        assert!(handled.contains(says), "{p}: {handled}");
    }
    // Absent or null, they are the defaults for any format.
    assert!(serde_json::from_value::<ExportParams>(json!({"path": "robot.urdf", "purpose": null, "exact_brep": null})).is_ok());
}

/// (`conforms` does not read `oneOf`, so `quality` and `objects` values are checked by the type,
/// in `the_export_type_reads_each_key_only_for_its_format`.)
#[test]
fn the_export_schema_takes_what_the_handler_reads() {
    let schema = input_schema_for::<ExportParams>();
    let schema = schema.as_value();
    for (p, takes) in [
        (json!({"path": "a.stl"}), true),
        (json!({"path": "a.3mf", "format": "3mf-tagged", "bodies": ["A", "B"], "quality": "fine", "objects": "component"}), true),
        (json!({"path": "robot.urdf", "mesh_prefix": "package://robot/meshes/", "effort": 50, "velocity": 2.5}), true),
        (json!({"path": "a.step", "bodies": "Body1"}), true),
        (json!({"path": "a.stl", "lay_on_print_faces": true}), true),
        (json!({"path": "a.step", "writer": "cadmpeg"}), true),
        (json!({"path": "a.igs", "writer": "solidcraft"}), true),
        (json!({"path": "a.usda", "purpose": "distribution"}), true),
        (json!({}), false),
        (json!({"path": "a.stl", "lay_on_print_faces": "yes"}), false),
        (json!({"path": "a.stl", "bodies": [1]}), false),
        (json!({"path": "a.stl", "colour": true}), false),
    ] {
        assert_eq!(conforms(schema, schema, &p), takes, "{p}");
    }
    // OpenUSD's `purpose` offers its two forms in the schema, not any string.
    let mut allowed = allows(schema, &schema["properties"]["purpose"]);
    allowed.sort();
    assert_eq!(allowed, ["distribution", "interchange"], "{:?}", schema["properties"]["purpose"]);
}

/// The string values a property's schema allows, through a `$ref` and an `Option`'s, an `enum`'s
/// and a closed list's branches.
fn allows(root: &Value, node: &Value) -> Vec<String> {
    let node =
        node.get("$ref").and_then(Value::as_str).and_then(|r| r.strip_prefix("#/$defs/")).and_then(|name| root["$defs"].get(name)).unwrap_or(node);
    if let Some(list) = node.get("enum").and_then(Value::as_array) {
        return list.iter().filter_map(Value::as_str).map(str::to_string).collect();
    }
    if let Some(only) = node.get("const").and_then(Value::as_str) {
        return vec![only.to_string()];
    }
    ["anyOf", "oneOf"]
        .into_iter()
        .filter_map(|key| node.get(key).and_then(Value::as_array))
        .flatten()
        .flat_map(|branch| allows(root, branch))
        .collect()
}

/// Real exports of every format in warn: no `param_warnings`, and each reply matches the output
/// schema. The same calls go through in strict.
#[test]
fn export_replies_match_the_output_schema() {
    let dir = folder("replies");
    let at = |name: &str| dir.join(name).to_string_lossy().to_string();
    let schema = output_schema_for::<FileExportResult>();
    let schema = schema.as_value();
    let calls = [
        json!({"path": at("a.stl")}),
        json!({"path": at("b.stl"), "format": "stla", "quality": "finest"}),
        json!({"path": at("c.obj"), "quality": "fine"}),
        json!({"path": at("d.step")}),
        json!({"path": at("e.3mf"), "objects": "component"}),
        json!({"path": at("f.bin"), "format": "3mf-tagged"}),
        json!({"path": at("g.json")}),
        json!({"path": at("h.urdf"), "mesh_prefix": "package://robot/meshes/", "effort": 50, "velocity": 2}),
        // With a print face marked: `print_faces` in the first, and in the second a warning (the
        // body is a part of a component's object, so it stays as it lies).
        json!({"path": at("i.stl"), "lay_on_print_faces": true}),
        json!({"path": at("j.3mf"), "objects": "component", "lay_on_print_faces": true}),
        json!({"path": at("n.3mf"), "side_by_side": true}),
        json!({"path": at("k.step"), "writer": "cadmpeg"}),
        json!({"path": at("l.igs"), "writer": "cadmpeg"}),
        json!({"path": at("m.3dm")}),
    ];
    for level in [ParamCheck::Warn, ParamCheck::Strict] {
        let mut s = two_cubes();
        s.param_check = level;
        mark_a_print_face(&mut s);
        for p in &calls {
            let reply = run(&mut s, "file.export", p.clone());
            assert!(reply.get("param_warnings").is_none(), "{p}: {reply}");
            assert!(conforms(schema, schema, &reply), "{p}: {reply} doesn't match {schema}");
        }
        // #18780: ExportResult with skipped bodies conforms to schema
        let reply_with_skipped = json!({
            "path": at("k.3mf"),
            "bytes": 1024,
            "format": "ThreeMf",
            "skipped": ["BrokenBody"]
        });
        assert!(conforms(schema, schema, &reply_with_skipped));
        // #24613: a STEP export with modelled threads says how many it modelled, and the schema
        // declares that key (it accepts undeclared keys, so conforming alone would not show it).
        let reply_with_threads = json!({
            "path": at("n.step"),
            "bytes": 2048,
            "format": "Step",
            "modelled_threads": 2
        });
        assert!(conforms(schema, schema, &reply_with_threads), "{reply_with_threads} doesn't match {schema}");
        assert!(schema.to_string().contains("\"modelled_threads\""), "the export reply declares modelled_threads: {schema}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `file.export_step` answers with the file it wrote, and with `dry_run` without one: each reply is
/// one the output schema describes, and a dry run's own, without a path, goes through in strict.
#[test]
fn step_export_replies_match_the_output_schema_with_and_without_a_file() {
    let dir = folder("step-replies");
    let schema = output_schema_for::<super::StepExportResult>();
    let schema = schema.as_value();
    let written = json!({"path": dir.join("a.step").to_string_lossy(), "pmi": true, "visible_only": true, "ap242_edition": 4});
    for level in [ParamCheck::Warn, ParamCheck::Strict] {
        let mut s = two_cubes();
        s.param_check = level;
        run(&mut s, "note.add", json!({"text": "Deburr", "anchor": [0, 0, 0]}));
        for p in [written.clone(), json!({"dry_run": true, "pmi": true, "visible_only": true, "ap242_edition": 4})] {
            let reply = run(&mut s, "file.export_step", p.clone());
            assert!(reply.get("param_warnings").is_none(), "{p}: {reply}");
            assert!(conforms(schema, schema, &reply), "{p}: {reply} doesn't match {schema}");
            assert_eq!((reply["dry_run"].as_bool(), reply["ap242_edition"].as_u64()), (p.get("dry_run").map(|_| true), Some(4)), "{reply}");
            assert_eq!(reply["pmi"]["not_written"].as_array().map(Vec::len), Some(1), "{reply}");
        }
    }
    for key in ["dry_run", "not_written", "bytes"] {
        assert!(schema.to_string().contains(&format!("\"{key}\"")), "the reply declares {key}: {schema}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A misspelt key is reported in warn and refused in strict, before anything is written; a key of
/// the wrong type the handler reads as left out is reported too.
#[test]
fn a_misspelt_or_wrong_typed_export_key_is_reported() {
    let dir = folder("misspelt");
    let at = |name: &str| dir.join(name).to_string_lossy().to_string();
    let mut s = two_cubes();
    s.param_check = ParamCheck::Warn;
    let reply = run(&mut s, "file.export", json!({"path": at("a.stl"), "qualty": "fine"}));
    let warnings = reply["param_warnings"].to_string();
    assert!(warnings.contains("qualty"), "{reply}");
    let reply = run(&mut s, "file.export", json!({"path": at("b.stl"), "format": 3}));
    assert!(reply["param_warnings"].to_string().contains("format"), "{reply}");
    s.param_check = ParamCheck::Strict;
    let e = s.execute("file.export", &json!({"path": at("c.stl"), "qualty": "fine"})).unwrap_err().to_string();
    assert!(e.contains("qualty"), "{e}");
    assert!(!dir.join("c.stl").exists(), "nothing written");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The window can answer from a tab without loading the file. The counts then describe the
/// in-memory design. A fresh load has its own fields, such as `print_faces_left_out`.
#[test]
fn doc_open_describes_a_reused_tab() {
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    let described = s.execute("engine.describe", &json!({"command": "doc.open"})).unwrap();
    let output = &described["output"];
    let mut reused = json!({
        "path": "plate.sc", "name": "Plate", "features": 2, "errors": 0,
        "already_open": true, "reloaded": false, "dirty": true
    });
    assert!(conforms(output, output, &reused), "{reused}");
    reused["dirty"] = json!(false);
    reused["read_only"] = json!(true);
    assert!(conforms(output, output, &reused), "{reused}");
    for key in ["already_open", "reloaded", "dirty"] {
        let mut bad = reused.clone();
        bad[key] = json!("true");
        assert!(!conforms(output, output, &bad), "{bad}");
    }
}

/// The keys the desktop window adds to a `doc.open` reply when the design opened behind the shown
/// one (`background`, `note`) are in the command's published output schema, and the engine's own
/// reply leaves both out.
#[test]
fn doc_open_describes_the_opened_behind_keys_the_engine_leaves_out() {
    let d = dir("behind");
    let path = d.join("part.sc").to_string_lossy().to_string();
    let mut s = crate::schema::tests::session_at(ParamCheck::Warn);
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap_or_else(|e| panic!("{e}"));
    s.execute("file.save_as", &json!({"path": path})).unwrap_or_else(|e| panic!("{e}"));
    let design = s.execute("doc.open", &json!({"path": path})).unwrap_or_else(|e| panic!("{e}"));
    assert!(design.get("background").is_none() && design.get("note").is_none(), "{design}");

    let described = s.execute("engine.describe", &json!({"command": "doc.open"})).unwrap_or_else(|e| panic!("{e}"));
    let output = &described["output"];
    assert_eq!(output["properties"]["background"]["type"], "boolean", "{output}");
    assert!(output["properties"]["note"].is_object(), "{output}");
    let mut behind = design.clone();
    behind["background"] = json!(true);
    behind["note"] = json!("Opened behind the shown design.");
    for reply in [&design, &behind] {
        assert!(conforms(output, output, reply), "{reply} doesn't match {output}");
    }
    let _ = std::fs::remove_dir_all(&d);
}
