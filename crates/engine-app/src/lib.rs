//! The engine with every command family. Most commands live in `solidcraft-engine`; a family
//! that moved into a crate of its own (crates/engine-*) can't be named by the engine, so every
//! program calls [`install`] once, before the first command lookup. A lookup before it panics, so
//! a program that forgets the call fails at once instead of quietly running without those
//! commands. Test binaries get the call for free: a crate that lists this one under
//! `[dev-dependencies]` with the `test-support` feature has [`install`] run when the binary loads.

use solidcraft_engine::doc::{Document, SavedModel};
use solidcraft_engine::{CommandSpec, Session};

/// Hands the engine the command families that live in crates of their own. Call it first thing
/// in `main`; tests needn't (the `test-support` feature calls it at load). Calling it again does
/// nothing.
pub fn install() {
    solidcraft_engine::cmd::install(&[("cam", solidcraft_engine_cam::COMMANDS)]);
}

/// Test binaries: [`install`] runs when the binary loads, before the test harness starts, so no
/// test has to remember the call and a test that makes a session or looks a command up directly
/// still sees every family. Only the `test-support` feature brings it in, and only
/// `[dev-dependencies]` turn that on, so the programs we ship still panic at their first lookup
/// when their `main` skips [`install`].
///
/// The loader runs the functions listed in its start-up section (`.init_array` on ELF,
/// `__mod_init_func` on Mach-O, `.CRT$XCU` on Windows) before `main`; `#[used]` keeps the entry
/// when nothing names it. On any other target nothing runs early and a lookup without
/// [`install`] panics as it does in a program.
#[cfg(feature = "test-support")]
#[allow(unsafe_code)]
mod install_at_load {
    extern "C" fn install_at_load() {
        super::install();
    }

    #[used]
    #[cfg_attr(
        any(
            target_os = "linux",
            target_os = "android",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
            target_os = "dragonfly",
            target_os = "illumos"
        ),
        unsafe(link_section = ".init_array")
    )]
    #[cfg_attr(target_vendor = "apple", unsafe(link_section = "__DATA,__mod_init_func"))]
    #[cfg_attr(windows, unsafe(link_section = ".CRT$XCU"))]
    static INSTALL_AT_LOAD: extern "C" fn() = install_at_load;
}

/// [`Session::default`], with every command family installed first: for tests and tools that make
/// a session without a program's `main` (or `SolveApp::new`) having called [`install`].
pub fn session() -> Session {
    install();
    Session::default()
}

/// [`Session::new`], with every command family installed first.
pub fn session_new(doc: Document) -> Session {
    install();
    Session::new(doc)
}

/// [`solidcraft_engine::command_specs`], with every command family installed first.
pub fn command_specs() -> Vec<&'static CommandSpec> {
    install();
    solidcraft_engine::command_specs()
}

/// [`solidcraft_engine::find_command`], with every command family installed first.
pub fn find_command(id: &str) -> Option<&'static CommandSpec> {
    install();
    solidcraft_engine::find_command(id)
}

/// [`Session::opened_at`], with every command family installed first.
pub fn session_opened_at(doc: Document, saved: Option<&SavedModel>, path: Option<&str>) -> Session {
    install();
    Session::opened_at(doc, saved, path)
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_family_is_found_after_install() {
        super::install();
        super::install();
        let cam = solidcraft_engine::cmd::find_command("solid.cam").expect("solid.cam is installed");
        assert_eq!(cam.label, "Lift Cam");
        let ids: Vec<&str> = solidcraft_engine::cmd::command_specs().iter().map(|c| c.id).collect();
        let at = ids.iter().position(|id| *id == "solid.cam").expect("solid.cam is listed");
        // Toolbar order is unchanged: Lift Cam still sits between the features and the cell grid.
        assert!(at > 0 && at + 1 < ids.len());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn precomputed_wasm_schemas_match_live_schemars() {
        let captured = solidcraft_engine::schema::check::capture_precomputed_schemas(|| {
            for spec in super::command_specs() {
                if let Some(contract) = spec.contract {
                    let _ = contract.input_schema();
                }
                if let Some(output) = spec.output {
                    let _ = solidcraft_engine::schema::published_output_schema(spec.id, output);
                }
            }
        });
        assert!(!captured.input.is_empty(), "expected registered command input schemas");
        assert!(!captured.output.is_empty(), "expected registered command output schemas");

        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../engine/src/schema/precomputed_schemas.json.z");
        if std::env::var_os("SOLIDCRAFT_UPDATE_PRECOMPUTED_SCHEMAS").is_some() {
            let encoded = solidcraft_engine::schema::check::encode_precomputed_schemas(&captured).expect("encode precomputed schemas");
            std::fs::write(&path, encoded).expect("write precomputed_schemas.json.z");
        }
        let packed = std::fs::read(&path).unwrap_or_else(|e| {
            panic!(
                "missing {}: {e} (regenerate with SOLIDCRAFT_UPDATE_PRECOMPUTED_SCHEMAS=1 cargo test -p solidcraft-engine-app precomputed_wasm_schemas_match_live_schemars)",
                path.display()
            )
        });
        let decoded = solidcraft_engine::schema::check::decode_precomputed_schemas(&packed).expect("decode precomputed schemas");
        assert_eq!(
            decoded, captured,
            "precomputed_schemas.json.z drifted from live schemars; regenerate with SOLIDCRAFT_UPDATE_PRECOMPUTED_SCHEMAS=1 cargo test -p solidcraft-engine-app precomputed_wasm_schemas_match_live_schemars"
        );
    }

    #[test]
    fn value_path_deserializer_matches_serde_path_to_error_and_contracts() {
        use std::collections::BTreeMap;

        use serde::Deserialize;
        use serde_json::{Value, json};
        use solidcraft_engine::schema::check::issues;
        use solidcraft_engine::schema::path_de::deserialize_value;

        fn assert_parity<T: serde::de::DeserializeOwned + std::fmt::Debug>(value: &Value) {
            let ours = deserialize_value::<T>(value);
            let theirs = serde_path_to_error::deserialize::<_, T>(value);
            match (ours, theirs) {
                (Ok(_), Ok(_)) => {}
                (Err(a), Err(b)) => {
                    let b_path = b.path().to_string();
                    let b_path = if b_path == "." { "" } else { b_path.as_str() };
                    assert_eq!(a.path(), b_path, "path mismatch for {value}");
                    assert_eq!(a.inner().to_string(), b.inner().to_string(), "message mismatch for {value}");
                }
                (a, b) => panic!("result mismatch for {value}: ours={a:?}, theirs={b:?}"),
            }
        }

        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Item {
            name: String,
            count: u32,
            flag: Option<bool>,
        }

        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        enum Choice {
            Unit,
            Newtype(u32),
            Tuple(u32, String),
            Struct { x: f64 },
        }

        #[derive(Debug, Deserialize)]
        #[serde(untagged)]
        #[allow(dead_code)]
        enum Untagged {
            Num(f64),
            Text(String),
        }

        #[derive(Debug, Deserialize)]
        #[allow(dead_code)]
        struct Root {
            items: Vec<Item>,
            choice: Choice,
            untagged: Untagged,
            by_id: BTreeMap<u32, String>,
        }

        let cases = [
            json!("not an object"),
            json!({"items": [{"name": "ok", "count": "bad"}], "choice": "Unit", "untagged": 1.0, "by_id": {}}),
            json!({"items": [{"name": "ok"}], "choice": "Unit", "untagged": 1.0, "by_id": {}}),
            json!({"items": [], "choice": "Bogus", "untagged": 1.0, "by_id": {}}),
            json!({"items": [], "choice": {"Newtype": "bad"}, "untagged": 1.0, "by_id": {}}),
            json!({"items": [], "choice": {"Tuple": [1, 2]}, "untagged": 1.0, "by_id": {}}),
            json!({"items": [], "choice": {"Struct": {"x": "bad"}}, "untagged": 1.0, "by_id": {}}),
            json!({"items": [], "choice": {"Unit": 123}, "untagged": 1.0, "by_id": {}}),
            json!({"items": [], "choice": {"A": 1, "B": 2}, "untagged": 1.0, "by_id": {}}),
            json!({"items": [], "choice": "Unit", "untagged": [1, 2], "by_id": {}}),
            json!({"items": [], "choice": "Unit", "untagged": 1.0, "by_id": {"42": 99}}),
            json!({"items": [{"name": "ok", "count": 1, "flag": null}], "choice": "Unit", "untagged": "hi", "by_id": {"7": "v"}}),
        ];
        for case in &cases {
            assert_parity::<Root>(case);
        }

        // Invalid numeric map key still produces serde_json's "key must be a number" error.
        let bad_key = json!({"items": [], "choice": "Unit", "untagged": 1.0, "by_id": {"notnum": "ok"}});
        let err = deserialize_value::<Root>(&bad_key).expect_err("non-numeric map key must fail");
        assert_eq!(err.path(), "by_id.notnum");
        assert_eq!(err.inner().to_string(), "key must be a number");

        // Leading zeros in numeric map keys match serde_json and are rejected.
        let leading_zero = json!({"items": [], "choice": "Unit", "untagged": 1.0, "by_id": {"01": "ok"}});
        let err = deserialize_value::<Root>(&leading_zero).expect_err("leading-zero map key must fail");
        assert_eq!(err.path(), "by_id.01");
        assert_eq!(err.inner().to_string(), "key must be a number");
        assert_parity::<Root>(&json!({"items": [], "choice": "Unit", "untagged": 1.0, "by_id": {"0": "ok"}}));

        // End-to-end contract checks on real registered commands (including `located` & `whole`).
        crate::install();
        assert_eq!(issues("solid.box", &json!({"length": 10, "width": 10, "height": 10})), Vec::new());
        let bad_box = issues("solid.box", &json!({"length": 10, "width": true, "height": 10}));
        assert!(!bad_box.is_empty());
        assert_eq!(bad_box[0].path, "width");

        let bad_save = issues("file.save_as", &json!({"path": 5}));
        assert!(!bad_save.is_empty());
        assert_eq!(bad_save[0].path, "path");

        let bad_extrude = issues("solid.extrude", &json!({"distance": "10", "thin": "yes"}));
        assert!(!bad_extrude.is_empty());
        assert_eq!(bad_extrude[0].path, "thin");

        let bad_nested = issues("solid.box", &json!({"length": 10, "width": 10, "height": 10, "corner": [0, true, 0]}));
        assert!(!bad_nested.is_empty());
        assert_eq!(bad_nested[0].path, "corner");
    }
}
