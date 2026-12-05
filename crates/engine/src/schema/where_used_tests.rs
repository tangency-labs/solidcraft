use std::path::{Path, PathBuf};

use serde_json::Value;
use solidcraft_derive::json;

use super::{PropagateParams, PropagateResult, WhereUsedParams, WhereUsedResult};
use crate::Session;
use crate::schema::tests::{assert_keys, conforms};
use crate::schema::{ParamCheck, input_schema_for, output_schema_for};

#[test]
fn schemas_and_the_key_check_agree() {
    assert_keys(input_schema_for::<WhereUsedParams>(), &["max_depth", "path", "root"]);
    assert_keys(input_schema_for::<PropagateParams>(), &["dry_run", "max_depth", "path", "root"]);
}

/// The contracts say what the handlers need: a design and a folder, a depth from 1 to 256, and
/// `dry_run` a boolean.
#[test]
fn the_schemas_take_what_the_handlers_read() {
    let takes = |schema: schemars::Schema, cases: &[(Value, bool)]| {
        let schema = schema.as_value();
        for (p, takes) in cases {
            assert_eq!(conforms(schema, schema, p), *takes, "{p}");
        }
    };
    takes(
        input_schema_for::<WhereUsedParams>(),
        &[
            (json!({"path": "a.sc", "root": "work"}), true),
            (json!({"path": "a.sc", "root": "work", "max_depth": 1}), true),
            (json!({"path": "a.sc", "root": "work", "max_depth": 256}), true),
            (json!({"path": "a.sc", "root": "work", "max_depth": null}), true),
            (json!({"path": "a.sc", "root": "work", "max_depth": 0}), false),
            (json!({"path": "a.sc", "root": "work", "max_depth": 257}), false),
            (json!({"path": "a.sc", "root": "work", "max_depth": "2"}), false),
            (json!({"path": "a.sc"}), false),
            (json!({"root": "work"}), false),
            (json!({"path": "", "root": "work"}), false),
            (json!({"path": "a.sc", "root": "work", "dry_run": true}), false),
        ],
    );
    takes(
        input_schema_for::<PropagateParams>(),
        &[
            (json!({"path": "a.sc", "root": "work"}), true),
            (json!({"path": "a.sc", "root": "work", "dry_run": false, "max_depth": 3}), true),
            (json!({"path": "a.sc", "root": "work", "dry_run": "no"}), false),
            (json!({"path": "a.sc", "root": "work", "max_depth": 0}), false),
            (json!({"root": "work"}), false),
            (json!({"path": "a.sc", "root": "work", "recursive": true}), false),
        ],
    );
}

#[test]
fn the_check_names_what_is_wrong_with_a_key() {
    let issues = |id: &str, p: Value| crate::schema::issues(id, &p).into_iter().map(|i| i.message).collect::<Vec<_>>();
    assert!(issues("inspect.where_used", json!({"path": "a.sc", "root": "work"})).is_empty());
    assert!(!issues("inspect.where_used", json!({"root": "work"})).is_empty());
    assert!(!issues("inspect.where_used", json!({"path": "a.sc", "root": "work", "max_depth": "deep"})).is_empty());
    assert!(!issues("assembly.propagate", json!({"path": "a.sc", "root": "work", "dry_run": "no"})).is_empty());
    assert!(!issues("assembly.propagate", json!({"path": "a.sc", "root": "work", "recursive": true})).is_empty());
}

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn save_box(path: &Path, height: f64) {
    let mut part = Session::default();
    run(&mut part, "solid.box", json!({"length": 10, "width": 20, "height": height, "body_name": "Plate"}));
    run(&mut part, "file.save", json!({"path": path}));
}

fn matches(schema: schemars::Schema, id: &str, reply: &Value) {
    let schema = schema.as_value();
    assert!(conforms(schema, schema, reply), "{id}: {reply} doesn't match {schema}");
    assert!(reply.get("param_warnings").is_none(), "{id}: {reply}");
}

/// Both commands, over a child, a subassembly and a master, in Warn: each real reply matches its
/// output schema and carries no warning, a dry run and a real one alike.
#[test]
fn replies_match_the_output_schema() {
    let root: PathBuf = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-where-used-schema-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    let (child, sub, master) = (root.join("child.sc"), root.join("sub.sc"), root.join("master.sc"));
    save_box(&child, 30.0);
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    run(&mut s, "component.insert_design", json!({"path": child}));
    run(&mut s, "file.save", json!({"path": sub}));
    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    run(&mut s, "component.insert_design", json!({"path": sub}));
    run(&mut s, "file.save", json!({"path": master}));
    std::fs::write(root.join("broken.sc"), b"not a design").unwrap();

    let mut s = Session { param_check: ParamCheck::Warn, ..Session::default() };
    let found = run(&mut s, "inspect.where_used", json!({"path": child, "root": root}));
    assert_eq!(found["parents"].as_array().map(Vec::len), Some(2), "{found}");
    assert_eq!(found["unreadable_count"], 1, "{found}");
    matches(output_schema_for::<WhereUsedResult>(), "inspect.where_used", &found);
    let empty = run(&mut s, "inspect.where_used", json!({"path": master, "root": root, "max_depth": 3}));
    assert_eq!(empty["parents"], json!([]), "{empty}");
    matches(output_schema_for::<WhereUsedResult>(), "inspect.where_used", &empty);

    save_box(&child, 40.0);
    let planned = run(&mut s, "assembly.propagate", json!({"path": child, "root": root}));
    assert_eq!(planned["steps"][0]["status"], "planned", "{planned}");
    matches(output_schema_for::<PropagateResult>(), "assembly.propagate", &planned);
    let done = run(&mut s, "assembly.propagate", json!({"path": child, "root": root, "dry_run": false}));
    assert_eq!(done["steps"][0]["status"], "updated", "{done}");
    assert_eq!(done["saved"], 2, "{done}");
    matches(output_schema_for::<PropagateResult>(), "assembly.propagate", &done);

    // A misspelt key still runs in Warn, and says so, with a reply that matches.
    let warned = run(&mut s, "inspect.where_used", json!({"path": child, "root": root, "depth": 2}));
    assert!(warned["param_warnings"].as_array().is_some_and(|w| !w.is_empty()), "{warned}");
    let _ = std::fs::remove_dir_all(&root);
}
