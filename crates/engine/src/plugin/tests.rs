/// Sessions made in the engine's own tests start with the time-limit clock stopped, so how busy the machine is
/// cannot change a result; the tests of the time limit itself set it running. Cargo builds one feature set per build: building a test target beside an app (`--all-targets`
/// with ui-egui) compiles the `test-support` hooks into the app too. So only test code may stop a
/// plugin call's time-limit clock: then no build of the app can, because nothing it runs sets it
/// and a session starts with the clock running. Every place that could stop it is checked here.
#[test]
fn only_test_code_can_stop_a_plugin_time_limit_clock() {
    fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if path.is_dir() && name != "target" && name != "node_modules" {
                rust_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    // Defining the hooks: the trait's default (false), the engine's setter and getter, and the
    // engine host reading its session's flag.
    let definitions = [
        ("crates/craft-plugin/src/lib.rs", "fn time_limit_clock_stopped(&self) -> bool {"),
        ("crates/engine/src/plugin.rs", "pub fn set_time_limit_clock_stopped(&mut self, stopped: bool) {"),
        ("crates/engine/src/plugin.rs", "pub fn time_limit_clock_stopped(&self) -> bool {"),
        ("crates/engine/src/plugin.rs", "fn time_limit_clock_stopped(&self) -> bool {"),
    ];
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut files = Vec::new();
    for dir in ["crates", "apps"] {
        rust_files(&root.join(dir), &mut files);
    }
    let mut found = 0;
    let mut outside_tests = Vec::new();
    for path in files {
        let relative = path.strip_prefix(&root).unwrap().components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/");
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        let lines: Vec<&str> = text.lines().collect();
        let test_file = relative.ends_with("tests.rs") || relative.contains("/tests/");
        for (at, line) in lines.iter().enumerate() {
            let line = line.trim();
            if !(line.contains("set_time_limit_clock_stopped(") || line.contains("fn time_limit_clock_stopped(")) || line.starts_with("//") {
                continue;
            }
            found += 1;
            let defined = definitions.iter().any(|(file, definition)| relative == *file && line == *definition);
            // An item marked `#[cfg(test)]` (comments and blank lines may sit between).
            let under_cfg_test = lines[..at].iter().map(|l| l.trim()).rev().find(|l| !l.is_empty() && !l.starts_with("//")) == Some("#[cfg(test)]");
            if !(defined || test_file || under_cfg_test) {
                outside_tests.push(format!("{relative}:{}: {line}", at + 1));
            }
        }
    }
    assert!(found > definitions.len(), "the scan found the hooks and their test callers");
    assert!(outside_tests.is_empty(), "only test code may stop a plugin call's time-limit clock:\n{}", outside_tests.join("\n"));
}

use super::*;
use serde_json::Value;
use solidcraft_derive::json;

#[test]
fn edit_form_prefill_validates_fields_and_programmatic_open_is_refused() {
    let mut s = Session::default();
    let schema = json!({"type":"object","required":["depth","edges"],"properties":{
        "depth":{"type":"number","minimum":0,"maximum":20},
        "edges":{"type":"array","x-solidcraft-selection":{"version":1,"accept":["edge"]}}
    }});
    assert!(form_errors(&s, &schema, &json!({"depth":5,"edges":[]})).is_empty());
    let errors = form_errors(&s, &schema, &json!({"depth":-1,"edges":[{"type":"edge","body":"gone","index":0,"point":[0,0,0]}]}));
    assert!(errors.contains_key("depth") && errors.contains_key("edges"), "{errors:?}");
    let face_schema = json!({"type":"object","properties":{"face":{"type":"array","x-solidcraft-selection":{"version":1,"accept":["face"]}}}});
    assert!(matches!(
        form_errors(&s, &face_schema, &json!({"face":[{"type":"face","body":"gone","index":0,"point":[0,0,0]}]})).get("face"),
        Some(crate::schema::plugin::FormFieldError::MissingPick)
    ));

    let before = s.doc.clone();
    let error = s.execute("plugin.edit", &json!({"plugin":"sample","entry":"make","params":{}})).unwrap_err();
    assert!(matches!(error.host_error(), Some(HostError::InteractiveRequired { .. })), "{error}");
    assert!(error.to_string().contains("call the entry with params"));
    assert_eq!(
        structured_tool_error(&error.to_string()),
        Some(json!({"kind":"interactive_required","entry":"sample.make","action":"call_entry_with_params"}))
    );
    let scripted = s.run_script(&json!([{"command":"plugin.edit","params":{"plugin":"sample","entry":"make","params":{}}}])).unwrap_err();
    assert!(scripted.to_string().contains("call the entry with params"), "{scripted}");
    assert_eq!(structured_tool_error(&scripted.to_string()), structured_tool_error(&error.to_string()));
    assert_eq!(s.doc, before);
}

#[test]
fn edit_form_prefill_uses_visible_controllers_and_reports_condition_errors() {
    let s = Session::default();
    let mut schema = json!({"type":"object","required":["secret"],"properties":{
        "gate":{"type":"boolean"},
        "mode":{"type":"boolean","x-solidcraft-visible-when":{"field":"gate","eq":true}},
        "secret":{"type":"integer","x-solidcraft-visible-when":{"field":"mode","eq":true}}
    }});
    let before = s.doc.clone();
    assert!(form_errors(&s, &schema, &json!({"gate":false,"mode":true,"secret":"hidden"})).is_empty());
    assert!(form_errors(&s, &schema, &json!({"gate":false,"mode":true})).is_empty());
    assert!(form_errors(&s, &schema, &json!({"gate":true,"mode":true,"secret":"invalid"})).contains_key("secret"));
    assert!(form_errors(&s, &schema, &json!({"gate":true,"mode":true})).contains_key("secret"));
    schema["properties"]["mode"]["x-solidcraft-visible-when"] = json!({"field":"missing","eq":true});
    let errors = form_errors(&s, &schema, &json!({"gate":false,"mode":true}));
    assert!(matches!(errors.get("params"), Some(crate::schema::plugin::FormFieldError::InvalidValue { .. })));
    assert_eq!(s.doc, before, "validating visibility never changes the design");
}

#[test]
fn edit_form_validates_conditional_root_alternatives_under_the_field_key() {
    let s = Session::default();
    let schema = json!({"type":"object","additionalProperties":true,"properties":{
        "gate":{"type":"boolean"},
        "mode":{"type":"boolean","x-solidcraft-visible-when":{"field":"gate","eq":true}}
    },"oneOf":[{
        "type":"object","properties":{
            "mode":{"type":"boolean"},
            "secret":{"type":"integer","x-solidcraft-visible-when":{"field":"mode","eq":true}}
        }
    }]});
    let invalid = json!({"gate":true,"mode":true,"secret":"invalid"});
    assert!(matches!(check_input(&schema, &invalid), Err(HostError::InvalidInput { field, .. }) if field == "params.secret"));
    let errors = form_errors(&s, &schema, &invalid);
    assert!(matches!(errors.get("secret"), Some(crate::schema::plugin::FormFieldError::InvalidValue { .. })), "{errors:?}");
    assert!(!errors.contains_key("params"), "{errors:?}");
    assert!(form_errors(&s, &schema, &json!({"gate":false,"mode":true,"secret":"hidden"})).is_empty());
    assert!(form_errors(&s, &schema, &json!({"gate":true,"mode":true,"secret":7})).is_empty());
}

#[test]
fn edit_form_validates_values_against_an_additional_property_schema() {
    let s = Session::default();
    let mut schema = json!({"type":"object","properties":{"depth":{"type":"integer"}},"additionalProperties":{"type":"integer"}});
    assert!(form_errors(&s, &schema, &json!({"depth":2,"operation_id":7})).is_empty());
    let errors = form_errors(&s, &schema, &json!({"depth":"invalid","operation_id":"invalid"}));
    assert!(matches!(errors.get("depth"), Some(crate::schema::plugin::FormFieldError::InvalidValue { .. })));
    assert!(matches!(errors.get("operation_id"), Some(crate::schema::plugin::FormFieldError::InvalidValue { .. })));
    schema["additionalProperties"] = json!(false);
    assert!(form_errors(&s, &schema, &json!({"operation_id":7})).contains_key("operation_id"));
    schema["additionalProperties"] = json!(true);
    assert!(form_errors(&s, &schema, &json!({"operation_id":"allowed"})).is_empty());
}

#[test]
fn edit_form_keeps_selection_context_in_alternatives_and_ordinary_object_arrays_closed() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":1,"width":1,"height":1,"body_name":"Stock"})).unwrap();
    let selection = json!({"targets":[{"type":"body","name":"Stock"}]});
    let schema = json!({"type":"object","properties":{
        "targets":{"oneOf":[{"type":"array","items":{"type":"object"}}]}
    }});
    assert!(check_input(&schema, &selection).is_ok());
    assert!(form_errors(&s, &schema, &selection).is_empty());
    let ordinary = json!({"type":"object","properties":{
        "records":{"oneOf":[{"type":"array","items":{"type":"object"}}]}
    }});
    let values = json!({"records":[{"type":"body","name":"Stock"}]});
    assert!(check_input(&ordinary, &values).is_err());
    assert!(matches!(form_errors(&s, &ordinary, &values).get("records"), Some(crate::schema::plugin::FormFieldError::InvalidValue { .. })));
}

#[test]
fn edit_form_checks_pick_existence_in_selection_array_alternatives() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":1,"width":1,"height":1,"body_name":"Stock"})).unwrap();
    for composition in ["oneOf", "anyOf"] {
        let schema = json!({"type":"object","properties":{
            "enabled":{"type":"boolean"},
            "picks":{composition:[{"type":"array","items":{"type":"object"}}],"x-solidcraft-selection":{"version":1,"accept":["body"]},
                "x-solidcraft-visible-when":{"field":"enabled","eq":true}}
        }});
        let values = json!({"enabled":true,"picks":[{"type":"body","name":"Stock"}]});
        assert!(check_input(&schema, &values).is_ok());
        assert!(form_errors(&s, &schema, &values).is_empty(), "{composition}");
        let deleted = json!({"enabled":true,"picks":[{"type":"body","name":"deleted"}]});
        assert!(check_input(&schema, &deleted).is_ok());
        assert!(matches!(form_errors(&s, &schema, &deleted).get("picks"), Some(crate::schema::plugin::FormFieldError::MissingPick)), "{composition}");
    }
    let filtered = json!({"type":"object","properties":{
        "enabled":{"type":"boolean"},
        "picks":{"x-solidcraft-selection":{"version":1,"accept":["body"]},"oneOf":[{
            "type":"array","items":{"type":"object"},"x-solidcraft-when":{"field":"enabled","eq":true}
        }]}
    }});
    assert!(form_errors(&s, &filtered, &json!({"enabled":true,"picks":[{"type":"body","name":"Stock"}]})).is_empty());
    assert!(matches!(
        form_errors(&s, &filtered, &json!({"enabled":false,"picks":[{"type":"body","name":"Stock"}]})).get("picks"),
        Some(crate::schema::plugin::FormFieldError::InvalidValue { .. })
    ));
}

#[test]
fn edit_form_accepts_approximate_pick_coordinates_without_substituting_indices() {
    use cad_values::Vec3;
    let mut s = Session::default();
    s.execute("solid.cylinder", &json!({"radius":10,"height":20,"body_name":"Stock"})).unwrap();
    let state = s.model.state();
    let body = state.body("Stock").unwrap();
    let wall = body.body.nearest_face(Vec3::new(10.0, 0.0, 10.0)).unwrap().1;
    let cap = body.body.nearest_face(Vec3::new(0.0, 0.0, 20.0)).unwrap().1;
    let bottom = crate::kernel::blend_edges(&body.body, &[Vec3::new(10.0, 0.0, 0.0)]).unwrap()[0];
    let top = crate::kernel::blend_edges(&body.body, &[Vec3::new(10.0, 0.0, 20.0)]).unwrap()[0];
    let schema = json!({"type":"object","properties":{
        "faces":{"type":"array","items":{"type":"object"},"x-solidcraft-selection":{"version":1,"accept":["face"]}},
        "edges":{"type":"array","items":{"type":"object"},"x-solidcraft-selection":{"version":1,"accept":["edge"]}}
    }});
    // A 1 micrometre chord inset is larger than the modelling tolerance but smaller than
    // the shared pick coordinate allowance (0.1% of this 20 x 20 x 20 mm body's exact bounds).
    let mut values = json!({
        "faces":[{"type":"face","body":"Stock","index":wall,"point":[9.999,0,10]}],
        "edges":[{"type":"edge","body":"Stock","index":bottom,"point":[9.999,0,0]}]
    });
    let before = s.doc.clone();
    assert!(form_errors(&s, &schema, &values).is_empty(), "normal picks can be approximate");
    values["faces"][0]["index"] = json!(cap);
    values["edges"][0]["index"] = json!(top);
    let errors = form_errors(&s, &schema, &values);
    assert!(matches!(errors.get("faces"), Some(crate::schema::plugin::FormFieldError::MissingPick)));
    assert!(matches!(errors.get("edges"), Some(crate::schema::plugin::FormFieldError::MissingPick)));
    assert_eq!(s.doc, before, "validation never substitutes a nearby entity or changes the design");
}

#[test]
fn edit_form_takes_vertex_picks_on_a_body_that_exists() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":20,"width":10,"height":5,"body_name":"Plate"})).unwrap();
    let schema = json!({"type":"object","properties":{
        "corners":{"type":"array","items":{"type":"object"},"x-solidcraft-selection":{"version":1,"accept":["vertex"]}},
        "faces":{"type":"array","items":{"type":"object"},"x-solidcraft-selection":{"version":1,"accept":["face"]}}
    }});
    // A corner and a snap point off the body (a hole's centre is not on it): both name the body.
    let corners = json!([{"type":"vertex","body":"Plate","point":[0,0,0]},{"type":"vertex","body":"Plate","point":[10,5,2.5]}]);
    let before = s.doc.clone();
    assert!(form_errors(&s, &schema, &json!({"corners": corners})).is_empty(), "points clicked on the body are taken in order");
    let gone = json!([{"type":"vertex","body":"Gone","point":[0,0,0]}]);
    assert!(matches!(form_errors(&s, &schema, &json!({"corners": gone})).get("corners"), Some(crate::schema::plugin::FormFieldError::MissingPick)));
    // A point on no body (the origin, a sketch line's middle) is its world point alone.
    let loose = json!([{"type":"vertex","body":"","point":[0,0,0]},{"type":"vertex","body":"","point":[5,0,0]}]);
    assert!(form_errors(&s, &schema, &json!({"corners": loose})).is_empty(), "points on no body are taken");
    let wrong_kind = json!([{"type":"vertex","body":"Plate","point":[0,0,0]}]);
    assert!(
        matches!(form_errors(&s, &schema, &json!({"faces": wrong_kind})).get("faces"), Some(crate::schema::plugin::FormFieldError::MissingPick)),
        "a face field does not take a vertex"
    );
    assert_eq!(s.doc, before, "validation does not change the design");
}

#[test]
fn deferred_forms_are_scoped_to_interactive_plugin_entries_and_rollback() {
    let mut host = SolidCraftHost {
        user_data: None,
        session: Session::default(),
        input_folders: Vec::new(),
        transaction: None,
        sketch_exits: vec![],
        view: None,
        groups: BTreeSet::new(),
        file_folders: vec![],
        file_read_folders: vec![],
        evaluation: None,
        forms: vec![],
        form_source: Some(("sample".into(), parse_manifest(&serde_json::to_vec(&manifest()).unwrap(), "sample").unwrap().runtime.unwrap().entries)),
        messages: vec![],
        usage: None,
    };
    assert!(matches!(host.open_form("make", &json!({})), Err(HostError::InteractiveRequired { .. })));
    host.session.plugin_forms_interactive = true;
    assert!(host.open_form("unknown", &json!({})).is_err());
    host.begin_transaction().unwrap();
    host.open_form("make", &json!({"depth":-10,"edges":["missing"]})).unwrap();
    assert_eq!(host.forms.len(), 1, "invalid prefill opens a form, not a failed run");
    assert_eq!(host.forms[0].plugin, "sample");
    host.rollback_transaction().unwrap();
    assert!(host.forms.is_empty());
}

#[test]
fn named_tool_refusals_keep_plugin_file_and_budget_details() {
    let session = Session::default();
    let mut m = manifest();
    m["runtime"]["permissions"] = json!({"files":[{"name":"project","write":true}]});
    let manifest = parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").unwrap();
    for file in [None, Some("part.smp")] {
        for (error, structured) in [
            (
                HostError::PermissionDenied { permission: "files.write:project".into() },
                json!({"plugin":"sample","grant":"files.write:project","approve":tools::APPROVE}),
            ),
            (
                HostError::PermissionDenied { permission: format!("{}write-file", craft_plugin::READ_ENTRY_IMPORT) },
                json!({"plugin":"sample","entry":"make","refused_import":"write-file"}),
            ),
            (
                HostError::OverCeiling { limit: "memory_mib".into(), requested: 2048, allowed: 128 },
                json!({"plugin":"sample","grant":"memory_mib","approve":tools::APPROVE}),
            ),
            (
                HostError::OverCeiling { limit: "fuel".into(), requested: MAX_APPROVED_FUEL, allowed: 100_000_000_000 },
                json!({"plugin":"sample","grant":"fuel","approve":tools::APPROVE}),
            ),
        ] {
            let failure = PluginFailure {
                requested_limits: None,
                fixed_budget: false,
                messages: Vec::new(),
                plugin: "Sample".into(),
                file: file.map(String::from),
                exporting: false,
                error,
            };
            let original = failure.text();
            let explained = explain_named(&session, &manifest, "make", EngineError::PluginFailed(Box::new(failure))).to_string();
            assert!(explained.starts_with(&original), "{explained}");
            assert_eq!(structured_tool_error(&explained), Some(structured), "{explained}");
        }
        for error in [
            HostError::Exhausted { limit: "fuel".into(), allowed: 100000 },
            HostError::OverCeiling { limit: "fuel".into(), requested: MAX_APPROVED_FUEL + 1, allowed: 100_000_000_000 },
        ] {
            let unchanged = explain_named(&session, &manifest, "make", error.clone().into());
            assert!(matches!(&unchanged, EngineError::Plugin(actual) if actual == &error));
            assert!(structured_tool_error(&unchanged.to_string()).is_none());
            let failure = PluginFailure {
                requested_limits: None,
                fixed_budget: false,
                messages: Vec::new(),
                plugin: "Sample".into(),
                file: file.map(String::from),
                exporting: false,
                error,
            };
            let original = failure.text();
            let unchanged = explain_named(&session, &manifest, "make", EngineError::PluginFailed(Box::new(failure)));
            assert!(matches!(unchanged, EngineError::PluginFailed(_)));
            assert_eq!(unchanged.to_string(), original);
            assert!(structured_tool_error(&unchanged.to_string()).is_none());
        }
    }
    assert!(matches!(explain_named(&session, &manifest, "make", HostError::Cancelled.into()), EngineError::Plugin(HostError::Cancelled)));
}

fn manifest() -> Value {
    json!({"id":"sample", "name":"Sample", "version":"0.1.0", "capabilities":["commands@0.1"],"runtime":{
        "module":"plugin.wasm","entries":["make"],"commands":["solid.box"],
        "limits":{"fuel":100000,"memory_mib":1,"deadline_ms":5000}}})
}

fn workspace_manifest() -> Value {
    let mut value = manifest();
    value["capabilities"] = json!(["commands@0.2", "ui@0.1"]);
    value["runtime"]["entries"] =
        json!([{"name":"make", "effect":"read", "input_schema":{"type":"object","properties":{"workspace":{"type":"string"}}}}]);
    value["runtime"]["ui"] = json!({"ui_version":1,"panels":[],"workspaces":[{
        "id":"manufacture","name":"Manufacture","icon":"wrench","applies_to":["part"],
        "ribbon":[],"panels":[],"builtin_panels":["browser"],"on_enter":"make","on_exit":"make"
    }]});
    value
}

#[test]
fn workspace_hook_budgets_are_capped_without_raising_smaller_limits() {
    let limits = workspace_hook_limits(&Limits::default(), HostLimits::default());
    assert_eq!((limits.fuel, limits.memory_mib, limits.deadline_ms), (1_000_000, 32, 1000));
    let requested = Limits { fuel: 100, memory_mib: 1, deadline_ms: 5, stack_kib: Some(64), ..Limits::default() };
    let limits = workspace_hook_limits(&requested, HostLimits::default());
    assert_eq!((limits.fuel, limits.memory_mib, limits.deadline_ms, limits.stack_kib), (100, 1, 5, Some(64)));
    let limits = workspace_hook_limits(
        &Limits { stack_kib: Some(1024), ..Limits::default() },
        HostLimits { max_fuel: 500, max_memory_mib: 2, ..HostLimits::default() },
    );
    assert_eq!((limits.fuel, limits.memory_mib, limits.deadline_ms, limits.stack_kib), (500, 2, 1000, Some(256)));
}

#[test]
fn workspace_hooks_require_enabled_plugins_and_the_ui_capability() {
    let mut session = Session::default();
    let package = |value: Value| Package {
        requested_limits: None,
        manifest: parse_manifest(&serde_json::to_vec(&value).unwrap(), "sample").unwrap(),
        approval: "approved".into(),
        component: vec![],
    };
    let before = session.doc.clone();
    let state = session.plugin_state.clone();
    assert!(run_workspace_hook(&mut session, package(manifest()), "manufacture", true).unwrap_err().to_string().contains("ui@0.1"));
    session.disabled_plugins.insert("sample".into());
    assert!(run_workspace_hook(&mut session, package(workspace_manifest()), "manufacture", false).unwrap_err().to_string().contains("disabled"));
    session.disabled_plugins.clear();
    assert!(run_workspace_hook(&mut session, package(workspace_manifest()), "missing", true).unwrap_err().to_string().contains("unknown workspace"));
    let mut value = workspace_manifest();
    value["runtime"]["ui"]["workspaces"][0]["on_enter"] = Value::Null;
    assert_eq!(run_workspace_hook(&mut session, package(value), "manufacture", true).unwrap().0.result, json!({}));
    assert!(std::sync::Arc::ptr_eq(&session.doc, &before));
    assert_eq!(session.plugin_state, state);
    assert!(session.undo.is_empty() && session.redo.is_empty());
}

#[test]
fn manifest_is_inert_bounded_and_refuses_unknown_capabilities() {
    assert!(parse_manifest(br#"{"id":"sample","name":"Sample","version":"1"}"#, "sample").unwrap().runtime.is_none());
    assert!(parse_manifest(&serde_json::to_vec(&manifest()).unwrap(), "sample").is_ok());
    let mut explicit = manifest();
    explicit["runtime"]["limits"]["fuel"] = json!(100_000_000_000_u64);
    assert!(parse_manifest(&serde_json::to_vec(&explicit).unwrap(), "sample").is_ok());
    assert_eq!(Limits::default().fuel, 10_000_000);
    let old = parse_manifest(br#"{"id":"sample","name":" Sample ","version":" 1 ","description":" Old metadata "}"#, "sample").unwrap();
    assert_eq!((old.name.as_str(), old.version.as_str(), old.description.as_str()), ("Sample", "1", "Old metadata"));
    assert!(old.min_host_version.is_none() && old.optional_capabilities.is_empty() && old.extensions.is_empty());
    assert!(old.granted_capabilities().is_empty());
    for mutate in [
        |m: &mut Value| m["runtime"]["module"] = json!("../other.wasm"),
        |m: &mut Value| m["runtime"]["commands"] = json!(["file.export"]),
        |m: &mut Value| m["runtime"]["commands"] = json!(["plugin.run"]),
        |m: &mut Value| m["runtime"]["entries"] = json!(["make", "make"]),
        |m: &mut Value| m["runtime"]["limits"]["memory_mib"] = json!(4097),
        |m: &mut Value| m["runtime"]["limits"]["fuel"] = json!(0),
        |m: &mut Value| m["runtime"]["limits"]["deadline_ms"] = json!(0),
        |m: &mut Value| m["runtime"]["api"] = json!("solidcraft:plugin@1.0.0"),
        |m: &mut Value| m["capabilities"] = json!(["commands@0.3"]),
        |m: &mut Value| m["capabilities"] = json!([]),
        |m: &mut Value| m["runtime"]["commands"] = json!(["solid.no_such_command"]),
        |m: &mut Value| m["runtime"]["permissions"] = json!({"command_groups":["network"]}),
        |m: &mut Value| m["network"] = json!(true),
        |m: &mut Value| m["permissions"] = json!(["net"]),
        |m: &mut Value| m["runtime"]["permissions"] = json!(["net"]),
        |m: &mut Value| m["runtime"]["permissions"] = json!({"net":true}),
    ] {
        let mut m = manifest();
        mutate(&mut m);
        assert!(parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").is_err(), "{m}");
    }
    assert_eq!(MAX_MANIFEST_BYTES, 128 * 1024);
    assert!(parse_manifest(&vec![b' '; MAX_MANIFEST_BYTES + 1], "sample").is_err());
}
#[test]
fn manifest_checks_the_host_version_before_unknown_fields_and_capabilities() {
    let mut m = manifest();
    m["min_host_version"] = json!("999999.0.0");
    m["capabilities"] = json!(["future@0.1"]);
    m["future_field"] = json!(true);
    let refused = parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").unwrap_err();
    assert!(matches!(refused.host_error(), Some(HostError::InvalidManifest { field, .. }) if field == "min_host_version"), "{refused}");
    let text = refused.to_string();
    assert!(text.contains("SolidCraft") && text.contains("999999.0.0") && text.contains(env!("CARGO_PKG_VERSION")), "{text}");
}

#[test]
fn optional_storage_is_a_capability_without_permission_grants() {
    let mut m = manifest();
    m["min_host_version"] = json!(env!("CARGO_PKG_VERSION"));
    m["optional_capabilities"] = json!(["storage@0.1", "future@0.1"]);
    m["runtime"]["commands"] = json!(["storage.get"]);
    m["runtime"]["data_format"] = json!(1);
    m["extensions"] = json!({"future":{"settings":[1,true,null]},"permissions":{"net":true,"command_groups":["app"]}});
    let accepted = parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").unwrap();
    assert_eq!(accepted.granted_capabilities(), ["commands@0.1", "storage@0.1"]);
    assert_eq!(accepted.extensions["future"], json!({"settings":[1,true,null]}));
    assert_eq!(accepted.runtime.as_ref().unwrap().permissions, craft_plugin::Permissions::default());
    // Future metadata cannot approve commands that the manifest did not request.
    m["runtime"]["commands"] = json!(["settings.profile.list"]);
    let refused = parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").unwrap_err();
    assert!(matches!(refused.host_error(), Some(HostError::InvalidManifest { field, .. }) if field == "runtime.commands"), "{refused}");
    m["runtime"]["commands"] = json!(["storage.get"]);
    m["future_field"] = json!(true);
    assert!(parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").is_err());
}

#[test]
fn unavailable_optional_commands_are_inert_manifest_declarations() {
    let mut m = manifest();
    m["optional_capabilities"] = json!(["storage@0.2"]);
    // Both a current command and a future command must reach the runtime's unsupported reply.
    m["runtime"]["commands"] = json!(["storage.get", "storage.future"]);
    let parsed = parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").unwrap();
    assert_eq!(parsed.granted_capabilities(), ["commands@0.1"]);
    assert_eq!(parsed.runtime.unwrap().commands.into_iter().collect::<Vec<_>>(), ["storage.future", "storage.get"]);

    // An unrelated optional capability never excuses a missing storage grant.
    m["optional_capabilities"] = json!(["future@0.1"]);
    assert!(parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").is_err());
    // Nor does an unavailable optional interface excuse an unrelated missing command.
    m["optional_capabilities"] = json!(["storage@0.2"]);
    m["runtime"]["commands"] = json!(["solid.future"]);
    assert!(parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").is_err());
    // Supported optional capabilities retain normal catalog and permission validation.
    m["optional_capabilities"] = json!(["storage@0.1"]);
    m["runtime"]["data_format"] = json!(1);
    m["runtime"]["commands"] = json!(["storage.future"]);
    assert!(parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").is_err());
}

#[test]
fn plugin_entries_cannot_shadow_host_commands() {
    let mut m = manifest();
    m["id"] = json!("solid");
    m["runtime"]["entries"] = json!(["box"]);
    let error = parse_manifest(&serde_json::to_vec(&m).unwrap(), "solid").unwrap_err();
    assert!(matches!(error.host_error(), Some(HostError::InvalidManifest { field, .. }) if field == "runtime.entries"), "{error}");
    assert!(error.to_string().contains("solid.box"));
}

fn panel_manifest() -> Value {
    let mut m = manifest();
    m["capabilities"] = json!(["commands@0.2", "ui@0.1"]);
    m["runtime"]["ui"] = json!({"ui_version":1,"panels":[{
        "id":"jobs","title":"Jobs","zones":["right"],"layout":{"root":0,"nodes":[{"widget":{"table":{
            "bind":"/jobs","row_id":"id","columns":[{"key":"name","label":"Operation","unit":null}],
            "select":"single","on_select":null,"on_edit":"make"
        }}}]}
    }],"workspaces":[]});
    m
}

#[test]
fn layout_file_matches_inline_for_install_and_package_reads() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-layout-file-equivalence-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("sample");
    std::fs::create_dir_all(dir.join("layouts")).unwrap();
    let inline = panel_manifest();
    let layout = serde_json::to_vec(&inline["runtime"]["ui"]["panels"][0]["layout"]).unwrap();
    let mut external = inline.clone();
    external["runtime"]["ui"]["panels"][0]["layout"] = json!({"file":"layouts/operations.json"});
    let text = serde_json::to_vec(&external).unwrap();
    std::fs::write(dir.join("plugin.json"), &text).unwrap();
    std::fs::write(dir.join("plugin.wasm"), b"\0asm").unwrap();
    std::fs::write(dir.join("layouts/operations.json"), &layout).unwrap();
    let expected = parse_manifest(&serde_json::to_vec(&inline).unwrap(), "sample").unwrap();
    let package = read_package(&dir.to_string_lossy()).unwrap();
    let zip = solidcraft_io::safe_zip::write(&[
        ("plugin.json", text.as_slice()),
        ("plugin.wasm", b"\0asm"),
        ("layouts/operations.json", layout.as_slice()),
    ])
    .unwrap();
    let installed = install::unpack(&zip).unwrap();
    assert_eq!(serde_json::to_value(&package.manifest).unwrap(), serde_json::to_value(&expected).unwrap());
    assert_eq!(package.manifest.runtime.as_ref().unwrap().ui, installed.manifest.runtime.as_ref().unwrap().ui);
    assert_eq!(package.approval, installed.approval);
    assert_eq!(import::read_manifest(&dir.to_string_lossy()).unwrap().runtime.unwrap().ui, expected.runtime.as_ref().unwrap().ui);
    let inline_text = serde_json::to_vec(&inline).unwrap();
    assert_eq!(resolved_package_hash(&inline_text, b"\0asm", &expected), package_hash(&inline_text, b"\0asm"));
    let before = package.approval;
    let changed = json!({"root":0,"nodes":[{"widget":{"text":"Changed"}}]});
    std::fs::write(dir.join("layouts/operations.json"), changed.to_string()).unwrap();
    assert_ne!(before, read_package(&dir.to_string_lossy()).unwrap().approval);
    std::fs::remove_dir_all(root).unwrap();
}

/// `plugin.json` and its layout files saved with a byte order mark install and load. What the user
/// approves still covers the files as they are, layout files included.
#[test]
fn a_package_saved_with_a_byte_order_mark_loads_and_keeps_its_approval_rules() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-plugin-bom-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("sample");
    std::fs::create_dir_all(dir.join("layouts")).unwrap();
    let marked = |bytes: Vec<u8>| [b"\xEF\xBB\xBF".to_vec(), bytes].concat();
    let mut m = panel_manifest();
    let layout = marked(serde_json::to_vec(&m["runtime"]["ui"]["panels"][0]["layout"]).unwrap());
    m["runtime"]["ui"]["panels"][0]["layout"] = json!({"file":"layouts/operations.json"});
    let text = marked(serde_json::to_vec(&m).unwrap());
    std::fs::write(dir.join("plugin.json"), &text).unwrap();
    std::fs::write(dir.join("plugin.wasm"), b"\0asm").unwrap();
    std::fs::write(dir.join("layouts/operations.json"), &layout).unwrap();
    let package = read_package(&dir.to_string_lossy()).unwrap();
    assert_eq!(package.requested_limits.as_ref(), Some(&m["runtime"]["limits"]));
    let session = Session::default();
    assert_eq!(messages::format_limits(&session, &dir.to_string_lossy()), package.requested_limits);
    let zip = solidcraft_io::safe_zip::write(&[
        ("plugin.json", text.as_slice()),
        ("plugin.wasm", b"\0asm"),
        ("layouts/operations.json", layout.as_slice()),
    ])
    .unwrap();
    let unpacked = install::unpack(&zip).unwrap();
    assert_eq!((unpacked.manifest.id.as_str(), &unpacked.approval), ("sample", &package.approval));
    let published = install::with_repository(unpacked, "maker/sample").unwrap();
    assert_eq!(published.manifest.updates.unwrap().github, "maker/sample");
    let changed = json!({"root":0,"nodes":[{"widget":{"text":"Changed"}}]});
    std::fs::write(dir.join("layouts/operations.json"), changed.to_string()).unwrap();
    assert_ne!(package.approval, read_package(&dir.to_string_lossy()).unwrap().approval);
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn layout_file_refuses_missing_unreadable_invalid_oversized_and_escaping_paths() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-layout-file-refusals-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("sample");
    std::fs::create_dir_all(dir.join("layouts")).unwrap();
    let mut m = panel_manifest();
    m["runtime"]["ui"]["panels"][0]["layout"] = json!({"file":"layouts/operations.json"});
    let text = serde_json::to_vec(&m).unwrap();
    let read = || parse_package_manifest(&text, "sample", &dir);
    assert!(read().unwrap_err().to_string().contains("layouts/operations.json"));
    let missing = solidcraft_io::safe_zip::write(&[("plugin.json", text.as_slice()), ("plugin.wasm", b"\0asm")]).unwrap();
    assert!(install::unpack(&missing).unwrap_err().to_string().contains("layouts/operations.json"));
    // A directory is unreadable as a layout, including when tests run as root.
    std::fs::create_dir(dir.join("layouts/operations.json")).unwrap();
    assert!(read().unwrap_err().to_string().contains("layouts/operations.json"));
    std::fs::remove_dir(dir.join("layouts/operations.json")).unwrap();
    for bytes in [
        b"{".to_vec(),
        vec![255],
        b"{}".to_vec(),
        br#"{"root":2,"nodes":[{"widget":{"text":"hi"}}]}"#.to_vec(),
        vec![b' '; craft_plugin::ui::MAX_LAYOUT_FILE_BYTES + 1],
    ] {
        std::fs::write(dir.join("layouts/operations.json"), bytes).unwrap();
        assert!(read().unwrap_err().to_string().contains("layouts/operations.json"));
        let zip = solidcraft_io::safe_zip::write(&[
            ("plugin.json", text.as_slice()),
            ("plugin.wasm", b"\0asm"),
            ("layouts/operations.json", std::fs::read(dir.join("layouts/operations.json")).unwrap().as_slice()),
        ])
        .unwrap();
        assert!(install::unpack(&zip).unwrap_err().to_string().contains("layouts/operations.json"));
    }
    for path in ["../outside.json", "/outside.json", "layouts/../outside.json", "./outside.json", "layouts//a.json", "C:/a.json", r"layouts\a.json"] {
        m["runtime"]["ui"]["panels"][0]["layout"] = json!({"file":path});
        let text = serde_json::to_vec(&m).unwrap();
        let error = parse_package_manifest(&text, "sample", &dir).unwrap_err().to_string();
        assert!(error.contains(path), "{error}");
        let zip = solidcraft_io::safe_zip::write(&[("plugin.json", text.as_slice()), ("plugin.wasm", b"\0asm")]).unwrap();
        assert!(install::unpack(&zip).unwrap_err().to_string().contains(path));
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[cfg(unix)]
#[test]
fn layout_file_refuses_file_and_directory_links() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-layout-file-links-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let dir = root.join("sample");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir(root.join("outside")).unwrap();
    std::fs::write(root.join("outside/a.json"), r#"{"root":0,"nodes":[{"widget":{"text":"hi"}}]}"#).unwrap();
    std::os::unix::fs::symlink(root.join("outside"), dir.join("layouts")).unwrap();
    std::os::unix::fs::symlink(root.join("outside/a.json"), dir.join("a.json")).unwrap();
    for file in ["layouts/a.json", "a.json"] {
        let mut m = panel_manifest();
        m["runtime"]["ui"]["panels"][0]["layout"] = json!({"file":file});
        let error = parse_package_manifest(&serde_json::to_vec(&m).unwrap(), "sample", &dir).unwrap_err().to_string();
        assert!(error.contains(file), "{error}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn layout_file_budgets_are_separate_from_manifest_and_count_distinct_files() {
    let mut m = panel_manifest();
    let panel = m["runtime"]["ui"]["panels"][0].clone();
    let mut panels = Vec::new();
    for i in 0..5 {
        let mut panel = panel.clone();
        panel["id"] = json!(format!("panel-{i}"));
        panel["layout"] = json!({"file":format!("layouts/{i}.json")});
        panels.push(panel);
    }
    m["runtime"]["ui"]["panels"] = json!(panels);
    let mut bytes = serde_json::to_vec(&panel["layout"]).unwrap();
    bytes.resize(craft_plugin::ui::MAX_LAYOUT_FILE_BYTES, b' ');
    let parse = |m: &Value| {
        craft_plugin::parse_manifest_with_layouts(&serde_json::to_vec(m).unwrap(), "sample", "SolidCraft", env!("CARGO_PKG_VERSION"), |_| {
            Ok(bytes.clone())
        })
    };
    let error = parse(&m).unwrap_err().to_string();
    assert!(error.contains("layouts/4.json") && error.contains("1 MiB"), "{error}");
    m["runtime"]["ui"]["panels"].as_array_mut().unwrap().pop();
    assert!(parse(&m).is_ok(), "four 256 KiB files fit the separate 1 MiB budget");
    let package_files = |m: &Value, count: usize| {
        let mut files = vec![
            solidcraft_io::safe_zip::File { path: "plugin.json".into(), bytes: serde_json::to_vec(m).unwrap() },
            solidcraft_io::safe_zip::File { path: "plugin.wasm".into(), bytes: b"\0asm".to_vec() },
        ];
        files.extend((0..count).map(|i| solidcraft_io::safe_zip::File { path: format!("layouts/{i}.json"), bytes: bytes.clone() }));
        files
    };
    assert!(install::from_files(package_files(&m, 4), String::new()).is_ok());
    let mut fifth = m["runtime"]["ui"]["panels"][0].clone();
    fifth["id"] = json!("panel-4");
    fifth["layout"] = json!({"file":"layouts/4.json"});
    m["runtime"]["ui"]["panels"].as_array_mut().unwrap().push(fifth);
    let error = install::from_files(package_files(&m, 5), String::new()).unwrap_err().to_string();
    assert!(error.contains("layouts/4.json") && error.contains("1 MiB"), "{error}");
    for panel in m["runtime"]["ui"]["panels"].as_array_mut().unwrap() {
        panel["layout"] = json!({"file":"layouts/shared.json"});
    }
    assert!(parse(&m).is_ok());
    let mut oversized = serde_json::to_vec(&m).unwrap();
    oversized.resize(MAX_MANIFEST_BYTES + 1, b' ');
    assert!(craft_plugin::parse_manifest_with_layouts(&oversized, "sample", "SolidCraft", env!("CARGO_PKG_VERSION"), |_| Ok(Vec::new())).is_err());
}

fn design_host(session: Session) -> SolidCraftHost {
    SolidCraftHost {
        user_data: None,
        session,
        input_folders: Vec::new(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        messages: Vec::new(),
        usage: None,
    }
}

/// Host calls carry the same world picks as scripts, even while plugin.run is on the stack.
#[test]
fn host_world_picks_on_linked_and_unlinked_bodies() {
    fn guest_call(host: &mut SolidCraftHost, command: &str, params: &Value) -> Value {
        // Reproduce the ambient stack of plugin.run without needing a compiled guest.
        let (_guest, outer) = crate::frames::Nested::enter("plugin.run");
        assert!(outer);
        let reply = host.run_command(command, params).unwrap();
        assert_eq!(crate::frames::depth(), 1);
        reply
    }
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-plugin-world-picks-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let path = root.join("part.sc");
    let mut part = Session::default();
    part.execute("solid.box", &json!({"length":10,"width":10,"height":4,"body_name":"Block"})).unwrap();
    part.execute("file.save", &json!({"path":path})).unwrap();
    for linked in [false, true] {
        let mut session = if linked { Session::default() } else { part.scratch() };
        if linked {
            let inserted = session.execute("component.insert_design", &json!({"path":path,"name":"P"})).unwrap();
            let occurrence = inserted["occurrence"].clone();
            session.execute("occurrence.ground", &json!({"occurrence":occurrence,"grounded":false})).unwrap();
            session.execute("occurrence.move", &json!({"occurrence":occurrence,"matrix":[[1,0,0,100],[0,1,0,50],[0,0,1,5]]})).unwrap();
        }
        let mut script = session.scratch();
        let mut host = design_host(session);
        host.begin_transaction().unwrap();
        let faces = guest_call(&mut host, "model.faces", &json!({"body":"Block"}));
        let top = faces["faces"].as_array().unwrap().iter().find(|f| f["plane_normal"] == json!([0., 0., 1.])).unwrap();
        let point = top["point"].clone();
        assert_eq!(point[2], if linked { json!(9.) } else { json!(4.) });
        let params = json!({"body":"Block","faces":[point],"color":"#ff0000"});
        guest_call(&mut host, "appearance.assign", &params);
        script.execute("appearance.assign", &params).unwrap();
        let painted = guest_call(&mut host, "appearance.list", &json!({"body":"Block"}));
        assert_eq!(painted["body"]["faces"].as_array().unwrap().len(), 1);
        assert_eq!(painted["body"]["faces"][0]["face"], top["index"]);
        assert_eq!(host.transaction.as_ref().unwrap().doc.appearances, script.doc.appearances);
        // Other commands use the same face/edge mapping table. Exercise both kinds with
        // fresh sessions so neither operation changes the other's picked topology.
        let edges = guest_call(&mut host, "model.edges", &json!({"body":"Block"}));
        for (command, params) in [
            ("solid.shell", json!({"body":"Block","faces":[point],"thickness":"1 mm"})),
            ("solid.chamfer", json!({"body":"Block","edges":[edges["edges"][0]["mid"]],"distance":"0.5 mm"})),
        ] {
            let mut expected = script.scratch();
            let expected_reply = expected.execute(command, &params).unwrap();
            let mut other = design_host(script.scratch());
            other.begin_transaction().unwrap();
            let reply = guest_call(&mut other, command, &params);
            assert_eq!(reply, expected_reply, "{command}, linked={linked}");
            assert!(other.transaction.as_ref().unwrap().model.results.iter().all(|r| r.error.is_none()), "{command}");
        }
    }
    std::fs::remove_dir_all(root).unwrap();
}

/// Assemble permits geometry made by a running plug-in, just as on the nested host path.
#[test]
fn host_geometry_stays_nested_in_assemble_mode() {
    let mut session = Session::default();
    session.execute("assemble.begin", &json!({})).unwrap();
    let params = json!({"length":10,"width":6,"height":4});
    // A direct geometry command is blocked, so success below exercises the nested gate.
    assert!(session.execute("solid.box", &params).is_err());
    let mut host = design_host(session);
    let (_guest, outer) = crate::frames::Nested::enter("plugin.run");
    assert!(outer);
    host.begin_transaction().unwrap();
    let history = host.transaction.as_ref().unwrap().undo.len();
    host.run_command("solid.box", &params).unwrap();
    let scratch = host.transaction.as_ref().unwrap();
    assert!(scratch.assembling());
    assert_eq!(scratch.undo.len(), history, "a host call must not save its own outermost undo step");
    assert!(crate::frames::inner_undoable(), "the enclosing command must see the geometry edit");
    assert_eq!(crate::frames::depth(), 1);
    host.commit_transaction().unwrap();
    assert!(host.session.assembling());
    let measured = host.session.execute("inspect.measure", &json!({})).unwrap();
    // Rectangular prism: 10 * 6 * 4 = 240 cubic millimetres.
    assert!((measured["total"]["volume_mm3"].as_f64().unwrap() - 240.0).abs() < 1e-6);
    assert_eq!(host.session.model.state().bodies.len(), 1);
}

/// A 6 mm wall does not fit in a 10 mm cube, so this shell fails to compute.
fn failing_shell(suppressed: bool) -> Value {
    json!({"feature": {"type": "shell", "name": "Thin", "faces": [[5, 5, 10]], "thickness": "6 mm", "suppressed": suppressed}})
}

/// A `sketch.edit` for a sketch that is not there first closes the open sketch, as it does from a
/// script, then fails. The plugin's run goes on and keeps that exit (#25682).
#[test]
fn a_failed_sketch_edit_keeps_the_exit_of_the_sketch_it_closed() {
    let mut session = Session::default();
    session.execute("sketch.create", &json!({"plane": "XY", "name": "Base"})).unwrap();
    let base = session.active_sketch.unwrap();
    let mut host = design_host(session);
    host.begin_transaction().unwrap();
    let refused = host.run_command("sketch.edit", &json!({"sketch": "Nope"}));
    assert!(matches!(&refused, Err(HostError::CommandFailed { .. })), "{refused:?}");
    assert_eq!(host.transaction.as_ref().unwrap().active_sketch, None, "the sketch stays closed");
    assert_eq!(host.sketch_exits, vec![Some(base)]);
    host.commit_transaction().unwrap();
    assert_eq!(host.session.active_sketch, None);
}

/// A run whose only change is which component is active or which drawing is open keeps it.
#[test]
fn a_transaction_that_only_activates_or_opens_something_keeps_it() {
    let design = || {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "name": "Block"})).unwrap();
        s.execute("component.create", &json!({"name": "Part"})).unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        s.execute("drawing.create", &json!({})).unwrap();
        s.execute("drawing.close", &json!({})).unwrap();
        s
    };
    let drawing = design().doc.drawings[0].name.clone();
    let cases = [("drawing.open", json!({"drawing": drawing})), ("component.activate", json!({"component": "Part"}))];
    for (command, params) in cases {
        let mut direct = design();
        direct.execute(command, &params).unwrap();
        let mut host = design_host(design());
        host.begin_transaction().unwrap();
        host.run_command(command, &params).unwrap();
        host.commit_transaction().unwrap();
        assert_eq!(host.session.active_component, direct.active_component, "{command}");
        let open = |s: &Session| s.open_drawing.and_then(|id| s.doc.drawing(id)).map(|d| d.name.clone());
        assert_eq!(open(&host.session), open(&direct), "{command}");
    }
}

/// A feature that fails to compute comes back in the command's reply, as it does from a script,
/// and the run goes on (#24815). The run may not commit while that feature still fails.
#[test]
fn a_failing_feature_is_in_the_reply_and_refuses_only_the_commit_that_keeps_it() {
    let mut host = design_host(Session::default());
    host.begin_transaction().unwrap();
    host.run_command("solid.box", &json!({"length": 10, "width": 10, "height": 10, "name": "Block"})).unwrap();
    let reply = host.run_command("timeline.add", &failing_shell(false)).unwrap();
    assert!(reply["error"].as_str().is_some_and(|e| !e.is_empty()), "{reply}");
    // Calls after it still run, and see the error on the feature.
    let inspected = host.run_command("timeline.inspect", &json!({"feature": "Thin"})).unwrap();
    assert_eq!(inspected["error"], reply["error"], "{inspected}");
    let refused = host.commit_transaction();
    assert!(matches!(&refused, Err(HostError::CommandFailed { reason, .. }) if reason.contains("`Thin`")), "{refused:?}");
    assert!(host.session.doc.features.is_empty(), "a refused commit changes nothing");
    // Deleting the feature that failed lets the same run commit what worked.
    host.run_command("timeline.delete", &json!({"features": ["Thin"]})).unwrap();
    host.commit_transaction().unwrap();
    let names: Vec<_> = host.session.doc.features.iter().map(|f| f.name.as_str()).collect();
    assert_eq!(names, ["Block"]);

    // Added suppressed, then switched on: the same.
    host.begin_transaction().unwrap();
    host.run_command("timeline.add", &failing_shell(true)).unwrap();
    host.run_command("timeline.suppress", &json!({"feature": "Thin", "suppressed": false})).unwrap();
    assert!(host.commit_transaction().is_err());
    host.run_command("timeline.suppress", &json!({"feature": "Thin", "suppressed": true})).unwrap();
    host.commit_transaction().unwrap();
    assert_eq!(host.session.doc.features.len(), 2, "a suppressed feature that would fail may stay");
}

/// A feature that failed before the run, and that the run leaves alone, does not refuse it; once
/// the run changes that feature, it must compute. A feature the run breaks without touching it
/// refuses the run too.
#[test]
fn a_feature_that_failed_before_the_run_refuses_it_only_when_the_run_changes_it() {
    let mut session = Session::default();
    session.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "name": "Block"})).unwrap();
    let reply = session.execute("timeline.add", &failing_shell(false)).unwrap();
    assert!(reply["error"].is_string(), "{reply}");
    let mut host = design_host(session);
    host.begin_transaction().unwrap();
    host.run_command("solid.cylinder", &json!({"radius": 2, "height": 4, "name": "Pin"})).unwrap();
    host.commit_transaction().unwrap();
    host.begin_transaction().unwrap();
    host.run_command("timeline.rename", &json!({"feature": "Thin", "name": "Thinner"})).unwrap();
    assert!(host.commit_transaction().is_err());
    host.rollback_transaction().unwrap();

    let mut session = Session::default();
    session.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "name": "Block"})).unwrap();
    session.execute("solid.shell", &json!({"faces": [[5, 5, 10]], "thickness": "2 mm", "name": "Walls"})).unwrap();
    assert!(session.model.results.iter().all(|r| r.error.is_none()));
    let mut host = design_host(session);
    host.begin_transaction().unwrap();
    host.run_command("timeline.edit", &json!({"feature": "Block", "set": {"height": "1.5"}})).unwrap();
    let refused = host.commit_transaction();
    assert!(matches!(&refused, Err(HostError::CommandFailed { reason, .. }) if reason.contains("`Walls`")), "{refused:?}");
}

/// Sketches, origin items, Isolate and locks changed inside a transaction land as they do from a
/// script, on top of what the live session hid or showed meanwhile.
#[test]
fn a_transaction_keeps_the_sketches_origin_items_isolate_and_locks_it_changed() {
    let design = || {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "name": "Block"})).unwrap();
        let sketch = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
        s.execute("sketch.finish", &json!({})).unwrap();
        s.execute("component.create", &json!({"name": "Part"})).unwrap();
        s.execute("component.activate", &json!({"component": 0})).unwrap();
        (s, sketch)
    };
    let sketch = design().1;
    let show = |visible: bool, items: Value| json!({"items": items, "visible": visible});
    let isolate = json!({"items": ["Body1"], "visible": true, "isolate": true});
    let cases = [
        (vec![], show(false, json!([sketch]))),
        (vec![show(false, json!([sketch]))], show(true, json!([sketch]))),
        (vec![], show(false, json!(["XY"]))),
        (vec![show(false, json!(["XY"]))], show(true, json!(["XY"]))),
        (vec![], json!({"folder": "all", "visible": false})),
        (vec![], isolate.clone()),
        (vec![isolate], json!({"visible": true, "unisolate": true})),
    ];
    for (setup, params) in cases {
        let mut direct = design().0;
        let mut host = design_host(design().0);
        for earlier in &setup {
            direct.execute("browser.visibility", earlier).unwrap();
            host.session.execute("browser.visibility", earlier).unwrap();
        }
        direct.execute("browser.visibility", &params).unwrap();
        host.begin_transaction().unwrap();
        host.run_command("browser.visibility", &params).unwrap();
        host.commit_transaction().unwrap();
        assert_eq!(host.session.visibility, direct.visibility, "{params}");
    }

    let mut host = design_host(design().0);
    host.begin_transaction().unwrap();
    host.run_command("browser.visibility", &show(false, json!([sketch]))).unwrap();
    host.session.execute("browser.visibility", &show(false, json!(["XZ"]))).unwrap();
    host.commit_transaction().unwrap();
    assert_eq!(host.session.visibility.hidden_sketches, [sketch]);
    assert_eq!(host.session.visibility.hidden_origin, ["XZ"]);

    let mut host = design_host(design().0);
    host.session.visibility.locked_bodies = vec!["Body1".into()];
    host.begin_transaction().unwrap();
    host.run_command("body.rename", &json!({"body": "Body1", "name": "Base"})).unwrap();
    host.commit_transaction().unwrap();
    assert_eq!(host.session.visibility.locked_bodies, ["Base"]);
}

/// What a computation hid or showed beside this session's own changes: a sketch the computation
/// showed is not also hidden, and Isolate that this session ended stays ended after a rename.
#[test]
fn accepting_a_computation_keeps_sketch_flags_apart_and_a_live_unisolate() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "name": "Block"})).unwrap();
    let mut computed = s.scratch();
    computed.visibility.shown_sketches.push(7);
    s.visibility.hidden_sketches.push(7);
    s.accept_computed(computed).unwrap();
    assert!(s.visibility.hidden_sketches.is_empty(), "{:?}", s.visibility);
    assert_eq!(s.visibility.shown_sketches, [7]);

    let isolate = json!({"items": ["Body1"], "visible": true, "isolate": true});
    for unisolated in [false, true] {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "name": "Block"})).unwrap();
        s.execute("browser.visibility", &isolate).unwrap();
        let mut computed = s.scratch();
        computed.execute("body.rename", &json!({"body": "Body1", "name": "Base"})).unwrap();
        if unisolated {
            s.execute("browser.visibility", &json!({"visible": true, "unisolate": true})).unwrap();
        }
        s.accept_computed(computed).unwrap();
        match &s.visibility.before_isolate {
            None => assert!(unisolated),
            Some(before) => assert!(before.shown_bodies.contains("Base"), "{before:?}"),
        }
    }
}

fn panel_host() -> SolidCraftHost {
    let package = Package {
        requested_limits: None,
        manifest: parse_manifest(panel_manifest().to_string().as_bytes(), "sample").unwrap(),
        approval: "approved".into(),
        component: Vec::new(),
    };
    let mut session = Session::default();
    panels::register_package(&mut session, &package).unwrap();
    session.plugin_state.ui_caller = Some("sample".into());
    SolidCraftHost {
        user_data: None,
        session,
        input_folders: Vec::new(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        messages: Vec::new(),
        usage: None,
    }
}

#[test]
fn a_panel_declared_hidden_waits_for_show_panel() {
    let mut manifest = panel_manifest();
    manifest["runtime"]["ui"]["panels"][0]["initially_visible"] = json!(false);
    let package = Package {
        requested_limits: None,
        manifest: parse_manifest(manifest.to_string().as_bytes(), "sample").unwrap(),
        approval: "approved".into(),
        component: Vec::new(),
    };
    let mut session = Session::default();
    panels::register_package(&mut session, &package).unwrap();
    assert!(!session.plugin_panels()[0].visible);
    assert!(panel_host().session.plugin_panels()[0].visible, "without the key a panel starts visible");
    session.plugin_state.ui_caller = Some("sample".into());
    panels::show_panel(Some(&mut session), "jobs", true).unwrap();
    assert!(session.plugin_panels()[0].visible);
}

#[test]
fn panel_updates_are_namespaced_transactional_and_merged_once_per_frame() {
    let mut host = panel_host();
    let updates = [
        ui::Datum { path: "/jobs/0/id".into(), value: ui::UiValue::Text("op1".into()) },
        ui::Datum { path: "/jobs/0/name".into(), value: ui::UiValue::Text("Pocket".into()) },
    ];
    assert!(host.ui_set_data("jobs", &updates).is_err(), "updates need an active command transaction");
    host.begin_transaction().unwrap();
    assert!(host.ui_set_data("another-plugins-panel", &updates).is_err());
    host.ui_set_data("jobs", &updates).unwrap();
    host.commit_transaction().unwrap();
    assert!(host.session.plugin_panels()[0].data.rows("/jobs").is_empty());
    host.session.merge_plugin_panel_data();
    assert_eq!(host.session.plugin_panels()[0].data.rows("/jobs").len(), 1);
    assert_eq!(host.session.plugin_panels()[0].data.get("/jobs/0/name"), Some(&ui::UiValue::Text("Pocket".into())));
    host.begin_transaction().unwrap();
    host.ui_clear_data("jobs").unwrap();
    host.ui_show_panel("jobs", false).unwrap();
    host.rollback_transaction().unwrap();
    host.session.merge_plugin_panel_data();
    assert_eq!(host.session.plugin_panels()[0].data.rows("/jobs").len(), 1);
    assert!(host.session.plugin_panels()[0].visible);
    assert_eq!(host.session.plugin_panels()[0].visibility_revision, 0, "failed commands discard visibility requests");
    host.begin_transaction().unwrap();
    host.ui_show_panel("jobs", true).unwrap();
    host.ui_show_panel("jobs", true).unwrap();
    host.commit_transaction().unwrap();
    assert_eq!(host.session.plugin_panels()[0].visibility_revision, 2, "repeated show calls are distinct requests");
    let mut live = host.session;
    let prepared = live.scratch().compute_commands(&[("inspect.measure".into(), json!({}))], None).unwrap();
    panels::show_panel(Some(&mut live), "jobs", false).unwrap();
    live.accept_commands(prepared).unwrap();
    assert!(!live.plugin_panels()[0].visible, "a model worker must keep a panel closed meanwhile");
    live.replace_design(Session::default());
    assert!(live.plugin_panels()[0].data.rows("/jobs").is_empty(), "panel data belongs to the design that closed");
    live.disabled_plugins.insert("sample".into());
    assert!(live.plugin_panels().is_empty());
}

#[test]
fn panel_namespace_survives_design_replacement_within_a_component_transaction() {
    let mut host = panel_host();
    host.groups.insert("file".into());
    host.begin_transaction().unwrap();
    host.ui_set_data("jobs", &[ui::Datum { path: "/old".into(), value: ui::UiValue::Flag(true) }]).unwrap();
    host.run_command("file.new", &json!({"name":"New part"})).unwrap();
    host.ui_set_data("jobs", &[ui::Datum { path: "/new".into(), value: ui::UiValue::Flag(true) }]).unwrap();
    host.ui_show_panel("jobs", false).unwrap();
    host.commit_transaction().unwrap();
    host.session.merge_plugin_panel_data();
    let panel = host.session.plugin_panels().remove(0);
    assert_eq!(panel.data.get("/old"), None, "data from the closed design is cleared");
    assert_eq!(panel.data.get("/new"), Some(&ui::UiValue::Flag(true)));
    assert!(!panel.visible);
    host.session.replace_design(Session::default());
    assert_eq!(host.session.plugin_state.ui_caller, None, "a live design switch never keeps a guest call active");
}

#[test]
fn panel_outer_cancellation_restores_published_data_and_visibility() {
    let mut session = panel_host().session;
    panels::set_data(Some(&mut session), "jobs", &[ui::Datum { path: "/before".into(), value: ui::UiValue::Flag(true) }]).unwrap();
    session.merge_plugin_panel_data();
    let before = session.plugin_state.panels.clone();
    let command = crate::cmd::CommandSpec::new("plugin.run", "Run Plugin", |session, _| {
        panels::set_data(Some(&mut *session), "jobs", &[ui::Datum { path: "/after".into(), value: ui::UiValue::Flag(true) }])?;
        panels::show_panel(Some(&mut *session), "jobs", false)?;
        solidcraft_doc::progress::current().unwrap().cancel();
        Ok(json!({}))
    })
    .icon("play");
    let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
    let result = solidcraft_doc::progress::watch(progress, || session.execute_spec(&command, &json!({})));
    assert!(matches!(result, Err(EngineError::Cancelled(_))), "{result:?}");
    assert_eq!(session.plugin_state.panels, before, "the outer cancellation discards data and visibility published by the runtime");
    session.merge_plugin_panel_data();
    assert_eq!(session.plugin_panels()[0].data.get("/after"), None);
}

#[test]
fn panel_actions_resolve_only_the_declared_entry_and_binding() {
    let panel_plugin = parse_manifest(panel_manifest().to_string().as_bytes(), "sample").unwrap();
    let event = json!({"panel":"jobs","event":"edit","path":"/jobs","row":"op1","value":null});
    let typed_event: ui::UiEvent = serde_json::from_value(event.clone()).unwrap();
    assert!(panels::event_for(&panel_plugin, "make", Some(&typed_event)).unwrap().is_some());
    assert!(panels::event_for(&panel_plugin, "delete", Some(&typed_event)).is_err());
    for change in [json!({"panel":"other"}), json!({"path":"/tools"}), json!({"event":"press"})] {
        let mut bad = event.clone();
        for (key, value) in change.as_object().unwrap() {
            bad[key] = value.clone();
        }
        let bad = serde_json::from_value(bad).unwrap();
        assert!(panels::event_for(&panel_plugin, "make", Some(&bad)).is_err(), "{bad:?}");
    }
    assert!(panels::event_for(&panel_plugin, "make", None).unwrap().is_none());
    let ordinary = parse_manifest(manifest().to_string().as_bytes(), "sample").unwrap();
    assert!(panels::event_for(&ordinary, "make", None).unwrap().is_none());
    let refused = panels::event_for(&ordinary, "make", Some(&typed_event)).unwrap_err();
    assert!(matches!(refused.host_error(), Some(HostError::InvalidInput { field, .. }) if field == "ui_event"));
}

#[test]
fn named_calls_refuse_a_key_outside_the_call_envelope() {
    let mut session = Session::default();
    session.plugin_state.packages.insert("sample".into(), "sample-folder".into());
    // An entry's parameter written beside `approval` never reached the plugin: it ran on defaults.
    let refused = session.execute("sample.make", &json!({"approval":"reviewed","width":5})).unwrap_err().to_string();
    assert!(refused.contains("`width`") && refused.contains("`params`"), "{refused}");
    // Nor do plugin.run's other keys: `preview` here would have run the entry for real.
    for key in ["param", "preview", "path", "entry", "named"] {
        let mut call = json!({"approval":"reviewed","params":{}});
        call[key] = json!(true);
        let refused = resolve_call(&session, "sample.make", &call).unwrap_err().to_string();
        assert!(refused.contains(&format!("`{key}`")), "{refused}");
    }
    let design = json!({"document_id":"d","revision":"r"});
    let call = json!({"approval":"reviewed","params":{"width":5},"ui_event":null,"expected_design":design});
    let call = resolve_call(&session, "sample.make", &call).unwrap().unwrap();
    assert_eq!(call["params"], json!({"width":5}));
    assert_eq!(call["expected_design"], design);
}

#[test]
fn panel_named_calls_keep_the_explicit_event_envelope_separate_from_entry_params() {
    let mut session = Session::default();
    session.plugin_state.packages.insert("sample".into(), "sample-folder".into());
    let event = json!({"panel":"jobs","event":"edit","path":"/jobs","row":"op1","value":null});
    let params = json!({"panel":"application-domain-panel","event":"rebuild"});
    let call = resolve_call(&session, "sample.make", &json!({"approval":"reviewed","params":params,"ui_event":event})).unwrap().unwrap();
    assert_eq!(call["params"], params);
    assert_eq!(call["ui_event"], event);
}

#[test]
fn capability_refusals_are_plain_and_name_solidcraft() {
    let refusal = |capabilities: Value| {
        let mut m = manifest();
        m["capabilities"] = capabilities;
        parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").unwrap_err().to_string()
    };
    assert_eq!(refusal(json!(["commands@0.3"])), "plugin: needs commands 0.3; update SolidCraft or the plugin");
    assert!(refusal(json!(["commands@0.1", "viewport@0.1"])).contains("needs viewport 0.1, which this version of SolidCraft does not have"));
    let mut old = manifest();
    old["runtime"]["api"] = json!("solidcraft:plugin@1.0.0");
    let old = parse_manifest(&serde_json::to_vec(&old).unwrap(), "sample").unwrap_err().to_string();
    assert!(old.contains("was built for solidcraft:plugin@1.0.0") && old.contains("update the plugin"), "{old}");
}
#[test]
fn an_importer_checks_its_own_design_apart_from_the_open_one() {
    let mut host = SolidCraftHost {
        input_folders: Vec::new(),
        session: Session::default(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    let mut made = Session::new(solidcraft_doc::Document::new("Bracket"));
    made.execute("solid.box", &json!({"length":10,"width":20,"height":5})).unwrap();
    host.evaluate_open(&solidcraft_io::write_design(&made.doc).unwrap()).unwrap();
    let measured = host.evaluate_run("inspect.measure", &json!({})).unwrap();
    assert_eq!(measured["bodies"].as_array().map(Vec::len), Some(1), "{measured}");
    assert!(host.evaluate_run("document.inspect", &json!({})).unwrap()["timeline"].is_array());
    // A command that fails is an answer; a command outside the list is refused.
    let missing = host.evaluate_run("model.edges", &json!({"body":"No such body"})).unwrap();
    assert!(missing["error"].is_string(), "{missing}");
    for refused in ["solid.box", "file.export_stl", "doc.open", "plugin.install"] {
        assert!(matches!(host.evaluate_run(refused, &json!({})), Err(HostError::PermissionDenied { .. })), "{refused}");
    }
    assert!(host.session.doc.features.is_empty(), "the open design is untouched");
    host.evaluate_close();
    assert!(host.evaluate_run("inspect.measure", &json!({})).is_err(), "nothing stays open");
    // A later design shares the evaluation cache and measures as it would on its own.
    let measure = |host: &mut SolidCraftHost, s: &Session| {
        host.evaluate_open(&solidcraft_io::write_design(&s.doc).unwrap()).unwrap();
        let measured = host.evaluate_run("inspect.measure", &json!({})).unwrap();
        host.evaluate_close();
        measured["bodies"].clone()
    };
    let alone = made.execute("inspect.measure", &json!({})).unwrap()["bodies"].clone();
    made.execute("solid.cylinder", &json!({"base":[5,5,5],"radius":2,"height":3,"operation":"join"})).unwrap();
    let grown = made.execute("inspect.measure", &json!({})).unwrap()["bodies"].clone();
    assert_ne!(alone, grown);
    assert_eq!(measure(&mut host, &made), grown);
    made.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(measure(&mut host, &made), alone);
    assert!(matches!(host.evaluate_open(b"not a design"), Err(HostError::InvalidInput { .. })));
}

#[test]
fn every_built_command_is_reachable_and_sensitive_ones_need_their_group() {
    let host = SolidCraftHost {
        input_folders: Vec::new(),
        session: Session::default(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    let catalog = host.command_catalog();
    let built = crate::command_specs().into_iter().filter(|c| c.planned.is_none()).count();
    assert_eq!(catalog.len(), built, "the plugin catalog is the whole MCP catalog");
    let group = |id: &str| catalog.iter().find(|c| c.name == id).unwrap_or_else(|| panic!("{id} is in the catalog")).group.clone();
    for (id, expected) in [
        ("solid.box", None),
        ("sketch.line", None),
        ("timeline.inspect", None),
        ("parameters.change", None),
        ("file.save", Some("file")),
        ("file.export_step", Some("file")),
        ("sketch.insert_dxf", None),
        ("sketch.insert_svg", None),
        ("sketch.insert_airfoil", None),
        ("canvas.insert", Some("file")),
        ("library.export", Some("file")),
        ("library.places.add", Some("app")),
        ("doc.open", Some("doc")),
        ("doc.info", Some("doc")),
        ("settings.get", Some("app")),
        ("plugin.run", Some("plugin")),
    ] {
        if crate::find_command(id).is_some() {
            assert_eq!(group(id).as_deref(), expected, "{id}");
        }
    }
    for c in &catalog {
        if let Some(g) = &c.group {
            assert!(COMMAND_GROUPS.contains(&g.as_str()), "{}: {g}", c.name);
        }
    }
    // A manifest names the group for each sensitive command it lists; then it loads.
    let mut m = manifest();
    m["runtime"]["commands"] = json!(["solid.box", "file.export_step"]);
    let refused = parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").unwrap_err().to_string();
    assert!(refused.contains("needs \"file\" in runtime.permissions.command_groups"), "{refused}");
    m["runtime"]["permissions"] = json!({"command_groups":["file"]});
    assert!(parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").is_ok());
}

/// #34836: `sketch.insert_*` with inline `text` and no file `path` is an in-memory operation and
/// needs no `file` permission; passing a `path` still requires `file`.
#[test]
fn sketch_insert_inline_text_needs_no_file_permission_but_path_does() {
    let dxf = "0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n10\n21\n0\n0\nENDSEC\n0\nEOF\n";
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><line x1="0" y1="0" x2="10" y2="0"/></svg>"#;
    let airfoil = "Six\n1 0.002\n0.5 0.06\n0.1 0.04\n0 0\n0.1 -0.03\n0.5 -0.04\n1 -0.002\n";

    for cmd in ["sketch.insert_dxf", "sketch.insert_svg", "sketch.insert_airfoil"] {
        assert_eq!(command_group(cmd), None, "{cmd}");
        assert_eq!(command_group_for(cmd, &json!({"text": "data"})), None, "{cmd} inline text");
        assert_eq!(command_group_for(cmd, &json!({"text": "data", "path": null})), None, "{cmd} null path");
        assert_eq!(command_group_for(cmd, &json!({"path": "a.dxf"})), Some("file"), "{cmd} path");
        assert_eq!(command_group_for(cmd, &json!({"text": "data", "path": "a.dxf"})), Some("file"), "{cmd} text+path");
        assert_eq!(command_group_for(cmd, &json!({})), Some("file"), "{cmd} missing text");
    }

    let mut m = manifest();
    m["runtime"]["commands"] = json!(["sketch.insert_dxf", "sketch.insert_svg", "sketch.insert_airfoil"]);
    assert!(parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").is_ok());

    let mut session = Session::default();
    let sketch = session.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
    let mut host = SolidCraftHost {
        input_folders: Vec::new(),
        session,
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    host.begin_transaction().unwrap();
    host.run_command("sketch.insert_dxf", &json!({"text": dxf, "sketch": sketch})).unwrap();
    host.run_command("sketch.insert_svg", &json!({"text": svg, "sketch": sketch})).unwrap();
    #[cfg(feature = "solidcore")]
    host.run_command("sketch.insert_airfoil", &json!({"text": airfoil, "chord": 50, "sketch": sketch})).unwrap();
    #[cfg(not(feature = "solidcore"))]
    assert!(
        !matches!(
            host.run_command("sketch.insert_airfoil", &json!({"text": airfoil, "chord": 50, "sketch": sketch})),
            Err(HostError::PermissionDenied { .. })
        ),
        "inline airfoil text should not be blocked by permission check"
    );
    for (cmd, params) in [
        ("sketch.insert_dxf", json!({"path": "a.dxf", "sketch": sketch})),
        ("sketch.insert_dxf", json!({"text": dxf, "path": "a.dxf", "sketch": sketch})),
        ("sketch.insert_svg", json!({"path": "a.svg", "sketch": sketch})),
        ("sketch.insert_airfoil", json!({"path": "a.dat", "chord": 50, "sketch": sketch})),
    ] {
        let err = host.run_command(cmd, &params).unwrap_err();
        assert!(matches!(&err, HostError::PermissionDenied { permission } if permission.contains("`file`")), "{cmd}: {err}");
    }
    host.commit_transaction().unwrap();
}

#[test]
fn plugin_log_messages_accumulate_with_levels_and_appear_in_run_result() {
    let mut host = SolidCraftHost {
        session: Session::default(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        input_folders: Vec::new(),
        forms: Vec::new(),
        form_source: None,
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    host.begin_transaction().unwrap();
    craft_plugin::PluginHost::log_level(&mut host, craft_plugin::LogLevel::Warn, "mortise cheek 6.0 mm under 8 mm");
    craft_plugin::PluginHost::log_level(&mut host, craft_plugin::LogLevel::Info, "27 joints updated");
    host.commit_transaction().unwrap();

    assert_eq!(
        host.messages,
        vec![
            crate::schema::plugin::PluginMessage { level: craft_plugin::LogLevel::Warn, message: "mortise cheek 6.0 mm under 8 mm".into() },
            crate::schema::plugin::PluginMessage { level: craft_plugin::LogLevel::Info, message: "27 joints updated".into() },
        ]
    );
    assert!(host.session.log.iter().any(|l| l == "plugin: mortise cheek 6.0 mm under 8 mm"));
    assert!(host.session.log.iter().any(|l| l == "plugin: 27 joints updated"));
}
/// A read-only folder must pass the importer's scope check without granting write access.
/// Both the user's grant and the package's manifest must allow the intended operation.
#[test]
fn file_scopes_require_separate_read_and_write_approvals() {
    let folder = solidcraft_io::vfs::temp_dir().join("sc-readonly-grant-18793");
    let approved = vec![FileGrant { name: "data".into(), folder: folder.clone(), read: true, write: false }];
    let manifest = vec![craft_plugin::FilePermission { name: "data".into(), read: true, write: false }];
    assert_eq!(approved_file_folders(&approved, &manifest, false), vec![folder.clone()]);
    assert!(approved_file_folders(&approved, &manifest, true).is_empty());

    let mut more_grant = approved.clone();
    more_grant[0].write = true;
    assert!(approved_file_folders(&more_grant, &manifest, true).is_empty(), "a grant cannot override a read-only manifest");
    let mut more_manifest = manifest.clone();
    more_manifest[0].write = true;
    assert!(approved_file_folders(&approved, &more_manifest, true).is_empty(), "the manifest cannot override read-only approval");
    assert_eq!(approved_file_folders(&more_grant, &more_manifest, true), vec![folder.clone()]);
    assert!(approved_file_folders(&more_grant, &[], false).is_empty(), "a missing manifest declaration confers no access");
    assert!(approved_file_folders(&[], &more_manifest, false).is_empty(), "a missing user grant confers no access");

    for command in [
        "component.insert_design",
        "component.links",
        "component.relink",
        "component.replace_with_link",
        "component.update_links",
        "inspect.where_used",
        "file.insert_step",
        "file.insert_mesh",
        "file.insert_gerber",
        "file.gerber_files",
        "sketch.insert_dxf",
        "sketch.insert_svg",
    ] {
        assert!(input_only_command(command), "{command} reads its supplied file");
    }
    for command in [
        "file.list",
        "file.save_as",
        "file.copy",
        "file.move",
        "file.trash",
        "file.export_step",
        "doc.open",
        "doc.recovery_discard",
        "library.export",
    ] {
        assert!(!input_only_command(command), "{command} needs the stricter write-capable scope");
    }
}

/// Importing a STEP may change the design without modifying its source file. Even after this
/// read-only command succeeds, write commands must not gain access to the same folder.
#[test]
fn read_only_folder_allows_step_insert_but_refuses_file_writes() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-plugin-read-scope-{}", std::process::id()));
    let read = root.join("read");
    std::fs::create_dir_all(&read).unwrap();
    let source_path = read.join("source.step");
    let mut source = Session::default();
    source.execute("solid.box", &json!({"length":10,"width":20,"height":5})).unwrap();
    source.execute("file.export_step", &json!({"path":source_path})).unwrap();
    assert!(source_path.is_file());

    let mut host = SolidCraftHost {
        input_folders: Vec::new(),
        session: Session::default(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::from(["file".into()]),
        file_folders: Vec::new(),
        file_read_folders: vec![read.clone()],
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    host.begin_transaction().unwrap();
    let inserted = host.run_command("file.insert_step", &json!({"path":source_path}));
    assert!(inserted.is_ok(), "read-only insert should work: {inserted:?}");
    let output = read.join("forbidden.sc");
    let write = host.run_command("file.save_as", &json!({"path":output}));
    assert!(matches!(&write, Err(HostError::PermissionDenied { .. })), "the same grant cannot save files: {write:?}");
    assert!(!output.exists(), "no file was written under a read-only grant");
    let output = read.join("forbidden.stl");
    assert!(host.run_command("file.export_stl", &json!({"path":output})).is_err(), "export also requires write authority");
    assert!(!output.exists());
    assert!(source_path.exists(), "the imported STEP is unchanged");
    host.rollback_transaction().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// A STEP insert reads from a folder granted for reading only, but its `split_to_files` writes
/// `.sc` files: they go only to a folder granted for writing. Into the read-only folder (the
/// STEP's own, by default, or named in `split_folder`) the run is refused, naming the folder that
/// needs write access, and nothing is written there.
#[test]
fn read_only_grant_refuses_step_split_to_files() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-plugin-split-read-only-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (outbox, input) = (root.join("outbox"), root.join("input"));
    std::fs::create_dir_all(&outbox).unwrap();
    std::fs::create_dir_all(&input).unwrap();
    let source_path = input.join("source.step");
    let mut source = Session::default();
    source.execute("solid.box", &json!({"length":10,"width":20,"height":5})).unwrap();
    source.execute("file.export_step", &json!({"path":source_path})).unwrap();
    let source_bytes = std::fs::read(&source_path).unwrap();
    let mut host = SolidCraftHost {
        session: Session::default(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::from(["file".into()]),
        file_folders: vec![outbox.clone()],
        file_read_folders: vec![outbox.clone(), input.clone()],
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        input_folders: Vec::new(),
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    host.session.plugin_state.file_grants = vec![
        FileGrant { name: "outbox".into(), folder: outbox.clone(), read: true, write: true },
        FileGrant { name: "input".into(), folder: input.clone(), read: true, write: false },
    ];
    let input_shown = input.canonicalize().unwrap().display().to_string();
    host.begin_transaction().unwrap();
    for split in [
        json!({"path":"grant:input/source.step","split_to_files":true}),
        json!({"path":"grant:input/source.step","split_to_files":true,"split_folder":"grant:input"}),
        json!({"path":"grant:input/source.step","split_to_files":true,"split_folder":"grant:input/parts"}),
        json!({"path":"grant:input/source.step","split_to_files":true,"overwrite":true}),
    ] {
        let refused = host.run_command("file.insert_step", &split);
        assert!(
            matches!(&refused, Err(HostError::PermissionDenied { permission }) if permission.contains(&format!("needs write access to {input_shown}"))),
            "{split}: {refused:?}"
        );
    }
    let mut left: Vec<_> = std::fs::read_dir(&input).unwrap().map(|e| e.unwrap().file_name()).collect();
    left.sort();
    assert_eq!(left, vec![std::ffi::OsString::from("source.step")], "nothing was written in the read-only folder");
    assert_eq!(std::fs::read(&source_path).unwrap(), source_bytes, "the STEP is unchanged");
    // With a folder granted for writing the split works as before.
    let split = host.run_command("file.insert_step", &json!({"path":"grant:input/source.step","split_to_files":true,"split_folder":"grant:outbox"}));
    assert!(split.is_ok(), "a write grant still splits: {split:?}");
    assert!(outbox.join("source.sc").is_file(), "{:?}", std::fs::read_dir(&outbox).unwrap().map(|e| e.unwrap().file_name()).collect::<Vec<_>>());
    // A plain insert from the read-only folder still works.
    assert!(host.run_command("file.insert_step", &json!({"path":"grant:input/source.step"})).is_ok());
    host.rollback_transaction().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// A granted `file` command names a file by its grant's name; the reply names the real file.
/// A read-only grant serves only input readers; a name the command may not use is refused first.
#[test]
fn file_commands_name_files_in_granted_folders_by_the_grants_name() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-plugin-grant-paths-{}", std::process::id()));
    let (outbox, input) = (root.join("outbox"), root.join("input"));
    std::fs::create_dir_all(&outbox).unwrap();
    std::fs::create_dir_all(&input).unwrap();
    let mut host = SolidCraftHost {
        session: Session::default(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::from(["file".into()]),
        file_folders: vec![outbox.clone()],
        file_read_folders: vec![outbox.clone(), input.clone()],
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        input_folders: Vec::new(),
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    host.session.plugin_state.file_grants = vec![
        FileGrant { name: "outbox".into(), folder: outbox.clone(), read: true, write: true },
        FileGrant { name: "input".into(), folder: input.clone(), read: true, write: false },
    ];
    host.begin_transaction().unwrap();
    s_box(&mut host);
    let exported = host.run_command("file.export_step", &json!({"path":"grant:outbox/part.step"})).unwrap();
    assert!(outbox.join("part.step").is_file());
    assert_eq!(exported["path"], json!(outbox.join("part.step").to_string_lossy()), "the reply names the file where it is");
    std::fs::copy(outbox.join("part.step"), input.join("part.step")).unwrap();
    let inserted = host.run_command("file.insert_step", &json!({"path":"grant:input/part.step"}));
    assert!(inserted.is_ok(), "an input reader uses a read-only grant: {inserted:?}");
    for path in ["grant:input/copy.step", "grant:elsewhere/copy.step", "grant:outbox/../copy.step"] {
        let refused = host.run_command("file.export_step", &json!({"path": path}));
        assert!(matches!(&refused, Err(HostError::PermissionDenied { permission }) if permission.starts_with(path)), "{path}: {refused:?}");
    }
    // The rewritten path is then judged by the command's scope like any other (here Windows' rules
    // for device names and streams), so the grant form reaches nothing a full path could not.
    if cfg!(windows) {
        for path in ["grant:outbox/nul.step", "grant:outbox/part.step:stream"] {
            let refused = host.run_command("file.export_step", &json!({"path": path}));
            assert!(
                matches!(&refused, Err(HostError::PermissionDenied { permission }) if permission.contains("not allowed for this plugin")),
                "{path}: {refused:?}"
            );
        }
    }
    assert!(!input.join("copy.step").exists() && !root.join("copy.step").exists());
    host.rollback_transaction().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// #33495: drawing template, image, logo, export and print commands accept `grant:<name>/<path>`
/// inside granted folders under the `file` group, with read-only grants serving readers and
/// read-write grants required for writes, while `drawing.create` with no file template still
/// works without the `file` group.
#[test]
fn drawing_file_commands_use_granted_folders_with_read_and_write_scopes() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-plugin-drawing-grants-{}", std::process::id()));
    let (outbox, shop) = (root.join("outbox"), root.join("shop"));
    std::fs::create_dir_all(&outbox).unwrap();
    std::fs::create_dir_all(&shop).unwrap();
    let svg = concat!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="210mm" height="297mm" viewBox="0 0 210 297">"#,
        r#"<rect x="10" y="10" width="190" height="277" fill="none" stroke="black"/></svg>"#,
    );
    std::fs::write(shop.join("titleblock.svg"), svg).unwrap();
    std::fs::write(shop.join("logo.png"), crate::drawing_pictures::tests::red_blue()).unwrap();

    // Without the `file` group, `drawing.create` with no file template still succeeds, while
    // passing a template file is refused.
    let mut no_file = SolidCraftHost {
        session: Session::default(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        input_folders: Vec::new(),
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    no_file.begin_transaction().unwrap();
    s_box(&mut no_file);
    let no_file_created = no_file.run_command("drawing.create", &json!({})).unwrap();
    let no_file_sheet = no_file_created["sheets"][0]["id"].as_str().unwrap().to_owned();
    let inline_svg = no_file.run_command("drawing.export", &json!({"sheet": no_file_sheet, "format": "svg"})).unwrap();
    assert!(inline_svg.get("svg").and_then(Value::as_str).is_some(), "inline SVG export works without `file`: {inline_svg}");
    let denied_export = no_file.run_command("drawing.export", &json!({"sheet": no_file_sheet, "format": "svg", "path": "grant:outbox/no.svg"}));
    assert!(matches!(&denied_export, Err(HostError::PermissionDenied { permission }) if permission.contains("`file`")), "{denied_export:?}");
    no_file.run_command("drawing.template.apply", &json!({"template": "iso-a3-part"})).unwrap();
    let clear_logo = no_file.run_command("drawing.title_block.logo", &json!({"cell": "title", "file": null}));
    assert!(!matches!(&clear_logo, Err(HostError::PermissionDenied { .. })), "clearing a logo needs no `file`: {clear_logo:?}");
    let denied_logo = no_file.run_command("drawing.title_block.logo", &json!({"cell": "title", "file": "grant:shop/logo.png"}));
    assert!(matches!(&denied_logo, Err(HostError::PermissionDenied { permission }) if permission.contains("`file`")), "{denied_logo:?}");
    let denied = no_file.run_command("drawing.create", &json!({"template": "grant:shop/custom.scdwgt"}));
    assert!(matches!(&denied, Err(HostError::PermissionDenied { permission }) if permission.contains("`file`")), "{denied:?}");
    no_file.rollback_transaction().unwrap();

    let mut host = SolidCraftHost {
        session: Session::default(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::from(["file".into()]),
        file_folders: vec![outbox.clone()],
        file_read_folders: vec![outbox.clone(), shop.clone()],
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        input_folders: Vec::new(),
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    host.session.plugin_state.file_grants = vec![
        FileGrant { name: "outbox".into(), folder: outbox.clone(), read: true, write: true },
        FileGrant { name: "shop".into(), folder: shop.clone(), read: true, write: false },
    ];
    host.begin_transaction().unwrap();
    s_box(&mut host);

    // Import SVG from read-only `shop` into writable `outbox` (and refuse writing back to `shop`).
    let ro_write = host.run_command("drawing.template.import", &json!({"file": "grant:shop/titleblock.svg", "path": "grant:shop/bad.scdwg"}));
    assert!(ro_write.is_err() && !shop.join("bad.scdwg").exists(), "read-only folder must not accept writes: {ro_write:?}");
    let imported =
        host.run_command("drawing.template.import", &json!({"file": "grant:shop/titleblock.svg", "path": "grant:outbox/imported.scdwg"})).unwrap();
    let imported_path = std::path::PathBuf::from(imported["path"].as_str().unwrap());
    assert!(imported_path.is_file());
    let imported_name = imported_path.file_name().unwrap().to_string_lossy().into_owned();
    std::fs::copy(&imported_path, shop.join(&imported_name)).unwrap();

    // Start a drawing from the imported template in read-only `shop`, then save a template to `outbox`.
    let created = host.run_command("drawing.create", &json!({"template": format!("grant:shop/{imported_name}")})).unwrap();
    let sheet = created["sheets"][0]["id"].as_str().unwrap().to_owned();
    let saved = host.run_command("drawing.template.save", &json!({"path": "grant:outbox/saved.scdwgt"})).unwrap();
    assert!(outbox.join("saved.scdwgt").is_file(), "{saved}");
    assert!(host.run_command("drawing.template.save", &json!({"path": "grant:shop/denied.scdwgt"})).is_err());

    // Apply a template, place an image and a title-block logo from read-only `shop`.
    host.run_command("drawing.template.apply", &json!({"template": "iso-a3-part"})).unwrap();
    host.run_command("drawing.image.add", &json!({"sheet": sheet, "file": "grant:shop/logo.png", "rect_mm": [10, 10, 40, 30]})).unwrap();
    host.run_command("drawing.title_block.logo", &json!({"cell": "title", "file": "grant:shop/logo.png"})).unwrap();
    std::fs::copy(outbox.join("saved.scdwgt"), shop.join("saved.scdwgt")).unwrap();
    host.run_command("drawing.template.apply", &json!({"template": "grant:shop/saved.scdwgt"})).unwrap();

    // Export and print into writable `outbox`, refusing writes into read-only `shop`.
    host.run_command("drawing.export", &json!({"sheet": sheet, "format": "svg", "path": "grant:outbox/sheet.svg"})).unwrap();
    assert!(outbox.join("sheet.svg").is_file());
    host.run_command("drawing.print", &json!({"path": "grant:outbox/sheet.pdf"})).unwrap();
    assert!(outbox.join("sheet.pdf").is_file());
    assert!(host.run_command("drawing.export", &json!({"sheet": sheet, "format": "svg", "path": "grant:shop/no.svg"})).is_err());
    assert!(host.run_command("drawing.print", &json!({"path": "grant:shop/no.pdf"})).is_err());

    host.rollback_transaction().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// A plugin keeps the designs it links current, as it inserts them: List Links, Update Links,
/// Relink Source and Replace with Link read designs in its folders, named by `grant:`, under a
/// read-only grant. A design outside them is refused, and so is a plugin without `file`.
#[test]
fn link_commands_read_designs_in_granted_folders_by_the_grants_name() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-plugin-link-grants-{}", std::process::id()));
    let lib = root.join("lib");
    std::fs::create_dir_all(&lib).unwrap();
    let save_box = |path: &Path, height: u32| {
        let mut design = Session::default();
        design.execute("solid.box", &json!({"length":10,"width":10,"height":height})).unwrap();
        design.execute("file.save_as", &json!({"path":path})).unwrap();
    };
    save_box(&lib.join("part.sc"), 10);
    save_box(&lib.join("other.sc"), 15);
    save_box(&lib.join("plate.sc"), 5);
    save_box(&root.join("outside.sc"), 30);
    let mut host = SolidCraftHost {
        session: Session::default(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::from(["file".into()]),
        file_folders: Vec::new(),
        file_read_folders: vec![lib.clone()],
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        input_folders: Vec::new(),
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    host.session.plugin_state.file_grants = vec![FileGrant { name: "lib".into(), folder: lib.clone(), read: true, write: false }];
    host.begin_transaction().unwrap();
    host.run_command("component.insert_design", &json!({"path":"grant:lib/part.sc","name":"Part"})).unwrap();
    save_box(&lib.join("part.sc"), 20);

    let links = host.run_command("component.links", &json!({})).unwrap();
    assert_eq!((&links["links"][0]["found"], &links["links"][0]["changed"]), (&json!(true), &json!(true)), "{links}");
    let updated = host.run_command("component.update_links", &json!({})).unwrap();
    assert_eq!(updated["updated"], json!(["Part"]), "{updated}");
    let relinked = host.run_command("component.relink", &json!({"component":"Part","path":"grant:lib/other.sc"})).unwrap();
    assert_eq!(relinked["path"], json!(lib.join("other.sc").to_string_lossy()), "{relinked}");

    let outside = host.run_command("component.relink", &json!({"component":"Part","path":root.join("outside.sc")}));
    assert!(matches!(&outside, Err(HostError::PermissionDenied { .. })), "a design outside the folders is refused: {outside:?}");
    let links = host.run_command("component.links", &json!({})).unwrap();
    assert_eq!(links["links"][0]["file"], json!(lib.join("other.sc").to_string_lossy()), "the refused relink changed nothing: {links}");

    host.run_command("component.activate", &json!({"component":0})).unwrap();
    host.run_command("component.create", &json!({"name":"Plate"})).unwrap();
    host.run_command("solid.box", &json!({"length":10,"width":10,"height":5})).unwrap();
    let replaced = host.run_command("component.replace_with_link", &json!({"component":"Plate","path":"grant:lib/plate.sc"}));
    assert!(replaced.is_ok(), "a copy is replaced by a link to a granted design: {replaced:?}");

    host.groups.clear();
    for id in ["component.links", "component.update_links", "component.relink", "component.replace_with_link"] {
        let refused = host.run_command(id, &json!({"component":"Part","path":"grant:lib/part.sc"}));
        assert!(matches!(&refused, Err(HostError::PermissionDenied { permission }) if permission.contains("`file` permission")), "{id}: {refused:?}");
    }
    host.rollback_transaction().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn native_file_commands_preserve_caller_scope_and_default_hidden_restrictions() {
    use solidcraft_io::vfs::{self, PathScope};
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    // Claim a fresh fixture, including when a previous test process left a folder behind.
    let root = (0_u64..)
        .find_map(|n| {
            let path = vfs::temp_dir().join(format!("solidcraft-plugin-native-file-scope-{}-{n}", std::process::id()));
            match std::fs::create_dir(&path) {
                Ok(()) => Some(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(e) => panic!("create fixture {}: {e}", path.display()),
            }
        })
        .unwrap();
    let _cleanup = Cleanup(root.clone());
    let mut results = Vec::new();
    for mode in ["automatic", "unscoped", "explicit"] {
        let granted = root.join(mode);
        std::fs::create_dir_all(granted.join(".hidden")).unwrap();
        let caller = match mode {
            "automatic" => Some(PathScope::default().with_design_folder(&granted)),
            "explicit" => Some(PathScope::new([granted.clone()])),
            _ => None,
        };
        let hidden = granted.join(".hidden/export.sc");
        if let Some(scope) = &caller {
            assert!(scope.check(&granted.to_string_lossy()).is_ok(), "{mode}: root is admitted");
            assert_eq!(scope.check(&hidden.to_string_lossy()).is_ok(), mode == "explicit", "{mode}: caller policy");
        }
        let mut session = Session::default();
        session.plugin_state.file_grants.push(FileGrant { name: "project".into(), folder: granted.clone(), read: true, write: true });
        let mut host = SolidCraftHost {
            session,
            input_folders: Vec::new(),
            view: None,
            evaluation: None,
            forms: Vec::new(),
            form_source: None,
            messages: Vec::new(),
            usage: None,
            user_data: None,
            file_read_folders: vec![granted.clone()],
            transaction: None,
            sketch_exits: Vec::new(),
            groups: BTreeSet::from(["file".into()]),
            file_folders: vec![granted.clone()],
        };
        host.begin_transaction().unwrap();
        vfs::scoped(caller, || {
            assert_eq!(host.granted_folders().len(), 1, "{mode}: filtering the root cannot protect its descendants");
            let public = granted.join("public.sc");
            host.run_command("file.save_as", &json!({"path":public.to_string_lossy(), "format":"json"})).unwrap();
            assert!(public.is_file(), "{mode}: an empty design can be saved inside the grant");
            let reply = host.run_command("file.save_as", &json!({"path":hidden.to_string_lossy(), "format":"json"}));
            // Collect all three cases before asserting so the before-proof shows both refusals.
            results.push((mode, reply.is_ok(), hidden.is_file(), reply.err().map(|e| e.to_string())));
        });
    }
    let actual: Vec<_> = results.iter().map(|(mode, succeeded, written, _)| (*mode, *succeeded, *written)).collect();
    assert_eq!(
        actual,
        vec![("automatic", false, false), ("unscoped", false, false), ("explicit", false, false)],
        "native file commands must preserve caller restrictions and exclude hidden children even for explicit callers: {results:?}",
    );
}

#[test]
fn a_sensitive_command_is_refused_unless_granted_and_a_granted_file_command_sees_only_its_folders() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-plugin-groups-{}", std::process::id()));
    let granted = root.join("granted");
    std::fs::create_dir_all(&granted).unwrap();
    let mut host = SolidCraftHost {
        input_folders: Vec::new(),
        session: Session::default(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    host.begin_transaction().unwrap();
    s_box(&mut host);
    let save = |host: &mut SolidCraftHost, path: &std::path::Path| host.run_command("file.save_as", &json!({"path": path.to_string_lossy()}));
    let refused = save(&mut host, &granted.join("a.sc")).unwrap_err();
    assert!(matches!(&refused, HostError::PermissionDenied { permission } if permission.contains("`file` permission")), "{refused}");
    for id in ["doc.open", "plugin.list"] {
        assert!(matches!(host.run_command(id, &json!({})), Err(HostError::PermissionDenied { .. })), "{id}");
    }
    host.groups.insert("file".into());
    host.file_folders = vec![granted.clone()];
    save(&mut host, &granted.join("a.sc")).unwrap();
    assert!(granted.join("a.sc").is_file());
    let outside = save(&mut host, &root.join("outside.sc")).unwrap_err();
    assert!(matches!(outside, HostError::PermissionDenied { .. }), "{outside}");
    assert!(!root.join("outside.sc").exists());
    std::fs::remove_dir_all(&root).unwrap();
}
#[test]
fn nested_plugin_edits_save_their_current_token_without_retagging_at_acceptance() {
    let folder = crate::tests::Folder::new("nested-plugin-save-token");
    let path = folder.path("edited.sc");
    let mut host = SolidCraftHost {
        forms: Vec::new(),
        form_source: None,
        input_folders: Vec::new(),
        session: Session::default(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::from(["file".to_string()]),
        file_folders: vec![folder.0.clone()],
        file_read_folders: Vec::new(),
        evaluation: None,
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    let before = host.session.design_token();
    let mut accepted = Session::default();
    let identity = accepted.document_id.clone();
    // The real plugin entry owns this outer frame and one undo transaction.
    let (_frame, outermost) = crate::frames::Nested::enter("plugin.run");
    assert!(outermost);
    host.begin_transaction().unwrap();
    host.run_command("parameters.add", &json!({"name": "width", "expression": "10 mm"})).unwrap();
    let added = host.transaction.as_ref().unwrap().design_token();
    assert_ne!(added, before);
    host.run_command("parameters.change", &json!({"name": "width", "expression": "20 mm"})).unwrap();
    let edited = host.transaction.as_ref().unwrap().design_token();
    assert_ne!(edited, added, "each nested mutation receives a distinct token");
    host.run_command("file.save_as", &json!({"path": path})).unwrap();
    let saved = solidcraft_io::read_design(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(saved.to_json(), host.transaction.as_ref().unwrap().doc.to_json());
    assert_eq!(host.transaction.as_ref().unwrap().design_token(), edited);
    host.commit_transaction().unwrap();
    assert_eq!(host.session.design_token(), edited);
    accepted.accept_computed(host.session).unwrap();
    assert_eq!(accepted.design_token().revision, edited.revision);
    assert_eq!(accepted.design_token().document_id, identity);
}

/// A plugin reaches a command only by its exact registered id: another
/// case, whitespace around it or a look-alike letter is not a granted command, so it can't slip
/// past a command group, nor a manifest list a command under another spelling.
#[test]
fn a_command_in_another_spelling_is_never_granted() {
    let mut host = SolidCraftHost {
        input_folders: Vec::new(),
        session: Session::default(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    host.begin_transaction().unwrap();
    for id in ["file.save_as", "file.export_step", "doc.open", "plugin.run", "plugin.list", "settings.get", "diagnostics.crash_reports", "solid.box"]
    {
        let mixed: String = id.chars().enumerate().map(|(i, c)| if i % 2 == 0 { c.to_ascii_uppercase() } else { c }).collect();
        for spelled in [
            id.to_ascii_uppercase(),
            mixed,
            format!(" {id}"),
            format!("{id}\n"),
            format!("\u{a0}{id}"),
            id.replacen('o', "\u{043e}", 1),
            id.replacen('.', "\u{ff0e}", 1),
            format!("\u{200b}{id}"),
        ]
        .into_iter()
        .filter(|spelled| spelled != id)
        {
            let refused = host.run_command(&spelled, &json!({"path": "x.sc", "length": 1, "width": 1, "height": 1}));
            assert!(
                matches!(&refused, Err(HostError::PermissionDenied { permission }) if permission.contains("is not granted")),
                "{spelled:?}: {refused:?}"
            );
            let mut m = manifest();
            m["runtime"]["commands"] = json!([spelled.clone()]);
            m["runtime"]["permissions"] = json!({"command_groups": ["app", "doc", "file", "plugin"]});
            assert!(parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").is_err(), "manifest lists {spelled:?}");
        }
    }
    let catalog = host.command_catalog();
    assert!(catalog.iter().all(|c| crate::find_command(&c.name).is_some_and(|spec| spec.id == c.name)), "the catalog lists registered ids");
}
fn s_box(host: &mut SolidCraftHost) {
    host.run_command("solid.box", &json!({"length":10,"width":10,"height":10})).unwrap();
}
#[test]
fn disabled_ids_survive_scratch_and_new_design() {
    let mut s = Session::default();
    s.disabled_plugins.insert("sample".into());
    assert!(s.scratch().disabled_plugins.contains("sample"));
    s.execute("file.new", &json!({})).unwrap();
    assert!(s.disabled_plugins.contains("sample"));
}

#[test]
fn guest_deadline_messages_preserve_the_exact_millisecond_budget() {
    for allowed in [1, 50, 5000] {
        let failure = PluginFailure {
            requested_limits: None,
            fixed_budget: false,
            messages: Vec::new(),
            plugin: "Sample".into(),
            file: None,
            exporting: false,
            error: HostError::Exhausted { limit: "deadline_ms".into(), allowed },
        };
        let text = failure.text();
        let budget = if allowed == 5000 { "5,000".into() } else { allowed.to_string() };
        assert!(text.contains(&format!("all {budget} ms of guest time")), "{text}");
        assert_eq!(text.contains("Preferences › Plugins › Max plugin guest time (ms)"), allowed < 5000, "{text}");
        assert!(!text.contains("It asks for"), "{text}");
    }
}

/// #39250: a plugin stopped at the most memory any plugin can have is told so. Its own request is
/// left out, as an importer gets the most whatever it asks for, and so is the advice to raise a
/// limit. One MiB below, the ordinary advice stands.
#[test]
fn a_stop_at_the_most_memory_there_is_asks_for_no_higher_limit() {
    let most = craft_plugin::MAX_MEMORY_MIB as u64;
    for requested in [None, Some(2048), Some(most)] {
        let text = |allowed: u64| {
            PluginFailure {
                requested_limits: requested.map(|mib| json!({"memory_mib": mib})),
                fixed_budget: false,
                messages: Vec::new(),
                plugin: "Sample".into(),
                file: Some("part.f3d".into()),
                exporting: false,
                error: HostError::Exhausted { limit: "memory_mib".into(), allowed },
            }
            .text()
        };
        let stopped = text(most);
        assert!(stopped.contains("4,096 MiB of memory, the most any plugin can have") && stopped.contains("smaller file"), "{stopped}");
        assert!(["2,048", "runtime.limits", "Preferences", "approve"].iter().all(|part| !stopped.contains(part)), "{stopped}");
        let below = text(most - 1);
        assert!(below.contains("runtime.limits") || below.contains("Preferences"), "{below}");
    }
}

#[test]
fn limit_stop_advice_identifies_the_budget_that_must_change() {
    for limit in ["fuel", "memory_mib", "deadline_ms"] {
        for requested in [50, 100, 150] {
            let failure = PluginFailure {
                requested_limits: Some(json!({(limit): requested})),
                fixed_budget: false,
                messages: Vec::new(),
                plugin: "Sample".into(),
                file: None,
                exporting: false,
                error: HostError::Exhausted { limit: limit.into(), allowed: 100 },
            };
            let text = failure.text();
            assert_eq!(text.contains("Ask the plugin author"), requested <= 100, "{text}");
            assert_eq!(text.contains("runtime.limits"), requested <= 100, "{text}");
            assert_eq!(text.contains("reinstall the plugin and approve the new request"), requested <= 100, "{text}");
            assert_eq!(text.contains("Preferences"), requested > 100, "{text}");
        }
    }
}

#[test]
fn a_failure_message_shows_braces_in_a_file_name_or_reason_as_they_are() {
    let failure = |file: &str, reason: &str| PluginFailure {
        requested_limits: None,
        fixed_budget: false,
        messages: Vec::new(),
        plugin: "Sample".into(),
        file: Some(file.into()),
        exporting: false,
        error: craft_plugin::HostError::Unsupported { reason: reason.into() },
    };
    assert_eq!(failure("part{reason}.smp", "no {file} solids").text(), "Sample does not support part{reason}.smp: no {file} solids");
    assert_eq!(failure("part.smp", "no solids").text(), "Sample does not support part.smp: no solids");
}
/// An original component whose `function` of `interface` logs one error line, then traps on
/// `unreachable`: a command (`entry`), a dialog hook (`dialog-provider`), an exporter
/// (`formats-provider`) or an `importer`.
#[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
fn log_then_trap(interface: &str, function: &str) -> Vec<u8> {
    let (package, version) = API.split_once('@').unwrap();
    // The shared types instance and its import, taken from the fixture as they are.
    let fixture = include_str!("fixture.wat").replace("\r\n", "\n");
    let types = &fixture[fixture.find("  (type $ty-").unwrap()..fixture.find("  (alias export").unwrap()];
    let file_info = r#"  (import "__PACKAGE__/source@__VERSION__" (instance $source
      (type $info (record (field "name" string) (field "size" u64)))
      (export "file-info" (type (eq $info)))))
  (alias export $source "file-info" (type $file-info))
"#;
    // What the function takes, the same as core values, what it gives back, and the types its
    // interface names beside `json` and `plugin-error`.
    let (source, params, core, ok, named) = match function {
        "execute" => ("", r#"(param "entry" string) (param "params" $json)"#, "i32 i32 i32 i32", "$json", ""),
        "update-fields" => ("", r#"(param "entry" string) (param "values" $json)"#, "i32 i32 i32 i32", "$json", ""),
        "export-file" => ("", r#"(param "slot" string) (param "options" $json)"#, "i32 i32 i32 i32", "$bytes", ""),
        "import-file" => (
            file_info,
            r#"(param "entry" string) (param "file" $file-info) (param "options" $json)"#,
            "i32 i32 i32 i32 i64 i32 i32",
            "$json",
            r#"(export "file-info" (type $file-info))"#,
        ),
        _ => panic!("{function}"),
    };
    let wat = format!(
        r#"(component
{types}{source}  (alias export $__PACKAGE__/types@__VERSION__ "json" (type $json))
  (alias export $__PACKAGE__/types@__VERSION__ "plugin-error" (type $plugin-error))
  (type $ty-log (instance
      (type $level (enum "debug" "info" "warn" "error"))
      (export "level" (type $level-export (eq $level)))
      (type $log-type (func (param "level" $level-export) (param "message" string)))
      (export "log" (func (type $log-type)))))
  (import "__PACKAGE__/log@__VERSION__" (instance $log (type $ty-log)))
  (core module $memory-module (memory (export "memory") 1))
  (core instance $memory-instance (instantiate $memory-module))
  (alias core export $memory-instance "memory" (core memory $memory))
  (alias export $log "log" (func $log-func))
  (core func $log-core (canon lower (func $log-func) (memory $memory) string-encoding=utf8))
  (core module $main
    (import "env" "memory" (memory 1))
    (import "log" "log" (func $log (param i32 i32 i32)))
    (data (i32.const 64) "LOGGED: about to stop")
    (func (export "cabi_realloc") (param i32 i32 i32 i32) (result i32) i32.const 4096)
    (func (export "run") (param {core}) (result i32)
      i32.const 3 i32.const 64 i32.const 21 call $log
      unreachable))
  (core instance $main (instantiate $main
      (with "env" (instance (export "memory" (memory $memory))))
      (with "log" (instance (export "log" (func $log-core))))))
  (alias core export $main "cabi_realloc" (core func $realloc))
  (alias core export $main "run" (core func $run-core))
  (type $bytes (list u8))
  (type $result (result {ok} (error $plugin-error)))
  (type $run-type (func {params} (result $result)))
  (func $run (type $run-type) (canon lift (core func $run-core) (memory $memory) (realloc $realloc) string-encoding=utf8))
  (instance $provider (export "json" (type $json)) (export "plugin-error" (type $plugin-error)) {named} (export "{function}" (func $run)))
  (export "__PACKAGE__/{interface}@__VERSION__" (instance $provider))
)"#
    )
    .replace("__PACKAGE__", package)
    .replace("__VERSION__", version);
    wat::parse_str(wat).unwrap()
}

#[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
mod native {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    struct Fixture(std::path::PathBuf);
    impl Fixture {
        fn new(code: &str) -> Self {
            let root =
                solidcraft_io::vfs::temp_dir().join(format!("solidcraft-plugin-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
            let dir = root.join("sample");
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("plugin.json"), serde_json::to_vec(&manifest()).unwrap()).unwrap();
            std::fs::write(dir.join("plugin.wasm"), component(code)).unwrap();
            Self(root)
        }
        fn path(&self) -> String {
            self.0.join("sample").to_string_lossy().into_owned()
        }
        fn run(&self, s: &mut Session) -> crate::Result<Value> {
            let approval = s.execute("plugin.inspect", &json!({"path":self.path()}))?["approval"].clone();
            s.execute("plugin.run", &json!({"path":self.path(),"approval":approval,"entry":"make","params":{}}))
        }
        fn install(&self, s: &mut Session, approve: Value) -> String {
            let bytes = solidcraft_io::safe_zip::write(&[
                ("plugin.json", &std::fs::read(self.0.join("sample/plugin.json")).unwrap()),
                ("plugin.wasm", &std::fs::read(self.0.join("sample/plugin.wasm")).unwrap()),
            ])
            .unwrap();
            let zip = self.0.join("package.zip");
            std::fs::write(&zip, bytes).unwrap();
            s.plugin_state.plugins_dir = Some(self.0.join("installed"));
            s.execute("plugin.install", &json!({"path":zip,"replace":true,"approve":approve})).unwrap()["folder"].as_str().unwrap().into()
        }
    }
    /// A call that names an entry the plugin lacks is told which entries it has; it was told only
    /// "unknown entry", naming neither the entry it gave nor the right ones.
    #[test]
    fn a_mistyped_entry_names_the_entries_the_plugin_has() {
        let fixture = Fixture::new("call $box");
        let mut s = Session::new(solidcraft_doc::Document::new("P"));
        s.plugin_state.plugins_dir = Some(fixture.0.join("installed"));
        let approval = s.execute("plugin.inspect", &json!({"path": fixture.path()})).unwrap()["approval"].clone();
        let run = |s: &mut Session, entry: &str| {
            s.execute("plugin.run", &json!({"path": fixture.path(), "approval": approval, "entry": entry, "params": {}}))
        };
        let message = run(&mut s, "mak").unwrap_err().to_string();
        assert!(message.contains("Sample") && message.contains("no entry `mak`; the plugin has make"), "{message}");
        // With a form guard the same refusal is still a bad parameter of `plugin.run`, as it was.
        let (document_id, revision) = (s.document_id.clone(), s.design_revision());
        let guarded = s.execute(
            "plugin.run",
            &json!({"path": fixture.path(), "approval": approval, "entry": "mak", "params": {},
                "form_guard": {"document_id": document_id, "revision": revision}}),
        );
        assert!(
            matches!(&guarded, Err(EngineError::BadParams { cmd, msg }) if cmd == "plugin.run" && msg.contains("no entry `mak`; the plugin has make")),
            "{guarded:?}"
        );
        let message = run(&mut s, &"x".repeat(5000)).unwrap_err().to_string();
        assert!(message.contains("no entry `xxxx") && message.len() < 400, "an entry name is cut: {}", message.len());
        assert!(run(&mut s, "make").is_ok(), "the right name still runs");
    }

    #[test]
    fn limit_messages_preserve_explicit_requests_and_omit_missing_requests() {
        let fixture = Fixture::new("(loop $forever br $forever)");
        let path = fixture.0.join("sample/plugin.json");
        let mut manifest = manifest();
        for explicit in [true, false] {
            if explicit {
                manifest["runtime"]["limits"]["fuel"] = json!(670_960_576_380_u64);
            } else {
                manifest["runtime"].as_object_mut().unwrap().remove("limits");
            }
            std::fs::write(&path, manifest.to_string()).unwrap();
            let package = read_package(&fixture.path()).unwrap();
            let failure = PluginFailure {
                requested_limits: package.requested_limits,
                fixed_budget: false,
                messages: Vec::new(),
                plugin: "Sample".into(),
                file: None,
                exporting: false,
                error: HostError::Exhausted { limit: "fuel".into(), allowed: 100_000_000_000 },
            }
            .text();
            assert!(failure.contains("all 100,000,000,000 fuel allowed"), "{failure}");
            assert_eq!(failure.contains("Preferences › Plugins › Max plugin fuel"), explicit, "{failure}");
            assert_eq!(failure.contains("It asks for 670,960,576,380"), explicit, "{failure}");
            assert_eq!(failure.contains("It asks for"), explicit, "{failure}");
        }
        std::fs::remove_dir_all(&fixture.0).unwrap();
    }

    /// An entry asks `plugin.preview` whether it runs as a dialog's live preview (#22297): true in
    /// a run of a preview session or with `preview: true`, false otherwise, and with no command
    /// group. The flag stays with that run.
    #[test]
    fn an_entry_can_tell_that_it_runs_as_a_preview() {
        let fixture = Fixture::new("call $box");
        let mut manifest = manifest();
        manifest["runtime"]["commands"] = json!(["plugin.preview"]);
        std::fs::write(fixture.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        // The entry runs `plugin.preview` and returns its reply (its result is the command's).
        let source = component_template()
            .replace("      call $box\n      call $box\n", "      call $box\n")
            .replace("i32.const 9\n      i32.const 1024\n      i32.const 33", "i32.const 14\n      i32.const 1024\n      i32.const 2")
            .replace("\"solid.box\"", "\"plugin.preview\"")
            .replace(r#""{\22length\22:2,\22width\22:3,\22height\22:4}""#, r#""{}""#);
        std::fs::write(fixture.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
        let mut s = Session::default();
        let approval = s.execute("plugin.inspect", &json!({"path":fixture.path()})).unwrap()["approval"].clone();
        let run = |s: &mut Session, preview: Option<bool>| {
            let mut params = json!({"path":fixture.path(),"approval":approval,"entry":"make","params":{}});
            if let Some(preview) = preview {
                params["preview"] = json!(preview);
            }
            s.execute("plugin.run", &params).unwrap()["result"]["preview"].clone()
        };
        assert_eq!(run(&mut s, None), json!(false), "an ordinary run");
        assert_eq!(run(&mut s, Some(true)), json!(true), "a script asks for the preview path");
        assert!(!s.plugin_state.preview, "the flag stays with that run");
        assert_eq!(run(&mut s, Some(false)), json!(false));
        // A dialog's preview session (the host's dry run sets it) answers true without the param.
        let mut preview = s.scratch();
        preview.plugin_state.preview = true;
        assert_eq!(run(&mut preview, None), json!(true));
        // Outside any plugin run the command answers too.
        assert_eq!(s.execute("plugin.preview", &json!({})).unwrap()["preview"], json!(false));
        assert!(s.execute("plugin.preview", &json!({"x": 1})).is_err(), "it takes no parameters");
    }

    #[test]
    fn own_grants_command_uses_the_running_plugins_identity() {
        let f = Fixture::new("call $box");
        let mut manifest = manifest();
        manifest["runtime"]["commands"] = json!(["plugin.own_grants"]);
        manifest["runtime"]["permissions"] = json!({"clock":true});
        std::fs::write(f.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        let source = component_template()
            .replace("      call $box\n      call $box\n", "      call $box\n")
            .replace("i32.const 9\n      i32.const 1024\n      i32.const 33", "i32.const 17\n      i32.const 1024\n      i32.const 2")
            .replace("\"solid.box\"", "\"plugin.own_grants\"")
            .replace(r#""{\22length\22:2,\22width\22:3,\22height\22:4}""#, r#""{}""#);
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
        let mut session = Session::default();
        let reply = f.run(&mut session).unwrap();
        assert_eq!(
            reply["result"]["grants"],
            json!({
                "clock":true,"command_groups":[],"folders":[],"capabilities":["commands@0.1"]
            })
        );
        assert_eq!(session.execute("plugin.own_grants", &json!({})).unwrap()["grants"], Value::Null);
    }

    #[test]
    fn listener_own_grants_retains_approved_groups() {
        let f = Fixture::new("call $box");
        let mut manifest = manifest();
        manifest["runtime"]["commands"] = json!(["plugin.own_grants"]);
        manifest["runtime"]["permissions"] = json!({"clock":true,"command_groups":["doc"]});
        manifest["capabilities"] = json!(["commands@0.2", "design@0.1"]);
        manifest["runtime"]["entries"] = json!([{"name":"make","effect":"read","input_schema":{"type":"object"}}]);
        manifest["runtime"]["listeners"] = json!([{"entry":"make","on":["design.changed"]}]);
        std::fs::write(f.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        let source = component_template()
            .replace("      call $box\n      call $box\n", "      call $box\n")
            .replace("i32.const 9\n      i32.const 1024\n      i32.const 33", "i32.const 17\n      i32.const 1024\n      i32.const 2")
            .replace("\"solid.box\"", "\"plugin.own_grants\"")
            .replace(r#""{\22length\22:2,\22width\22:3,\22height\22:4}""#, r#""{}""#);
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
        let mut session = Session::default();
        f.install(&mut session, json!({"command_groups":["doc"]}));
        design_changed(&mut session, None);
        assert!(session.plugin_state.listener_failures.is_empty(), "{:?}", session.plugin_state.listener_failures);
        assert_eq!(
            session.plugin_state.listener_data["sample.make"]["grants"],
            json!({
                "clock":true,"command_groups":["doc"],"folders":[],"capabilities":["commands@0.2","design@0.1"]
            })
        );
        assert_eq!(session.execute("plugin.own_grants", &json!({})).unwrap()["grants"], Value::Null);
    }

    /// A listener may see that the user approved a group (the test above), but can't use it: the
    /// same plugin may call `doc.info` from an entry the user runs, never from its listener.
    #[test]
    fn a_listener_cannot_call_a_command_of_an_approved_group() {
        let f = Fixture::new("call $box");
        let mut manifest = manifest();
        manifest["runtime"]["commands"] = json!(["doc.info"]);
        manifest["runtime"]["permissions"] = json!({"command_groups":["doc"]});
        manifest["capabilities"] = json!(["commands@0.2", "design@0.1"]);
        manifest["runtime"]["entries"] = json!([{"name":"make","effect":"read","input_schema":{"type":"object"}}]);
        manifest["runtime"]["listeners"] = json!([{"entry":"make","on":["design.changed"]}]);
        std::fs::write(f.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        let source = component_template()
            .replace("      call $box\n      call $box\n", "      call $box\n")
            .replace("i32.const 9\n      i32.const 1024\n      i32.const 33", "i32.const 8\n      i32.const 1024\n      i32.const 2")
            .replace("\"solid.box\"", "\"doc.info\"")
            .replace(r#""{\22length\22:2,\22width\22:3,\22height\22:4}""#, r#""{}""#);
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
        let mut session = Session::default();
        let folder = f.install(&mut session, json!({"command_groups":["doc"]}));
        design_changed(&mut session, None);
        let failure = session.plugin_state.listener_failures.get("sample").expect("the listener fails");
        assert!(failure.contains("doc.info"), "{failure}");
        assert!(session.plugin_state.listener_data.is_empty(), "nothing came back: {:?}", session.plugin_state.listener_data);
        let approval = session.execute("plugin.inspect", &json!({"path":folder})).unwrap()["approval"].clone();
        let reply = session.execute("plugin.run", &json!({"path":folder,"approval":approval,"entry":"make","params":{}})).unwrap();
        assert!(reply["result"].is_object(), "the approval itself is good: {reply}");
    }

    /// `ui.palette` is an ordinary command of the `app` group. The `ui` capability has nothing to
    /// do with it, so a missing optional `ui@0.2` neither answers for it nor excuses the group.
    #[test]
    fn a_missing_optional_ui_leaves_the_apps_own_ui_commands_alone() {
        let f = Fixture::new("call $box");
        let mut manifest = manifest();
        manifest["optional_capabilities"] = json!(["ui@0.2"]);
        manifest["runtime"]["commands"] = json!(["ui.palette"]);
        let error = parse_manifest(&serde_json::to_vec(&manifest).unwrap(), "sample").unwrap_err().to_string();
        assert!(error.contains("`ui.palette` needs \"app\""), "{error}");
        manifest["runtime"]["permissions"] = json!({"command_groups":["app"]});
        std::fs::write(f.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        let source = component_template()
            .replace("      call $box\n      call $box\n", "      call $box\n")
            .replace("i32.const 9\n      i32.const 1024\n      i32.const 33", "i32.const 10\n      i32.const 1024\n      i32.const 2")
            .replace("\"solid.box\"", "\"ui.palette\"")
            .replace(r#""{\22length\22:2,\22width\22:3,\22height\22:4}""#, r#""{}""#);
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
        let mut session = Session::default();
        let folder = f.install(&mut session, json!({"command_groups":["app"]}));
        let approval = session.execute("plugin.inspect", &json!({"path":folder})).unwrap()["approval"].clone();
        let error = session.execute("plugin.run", &json!({"path":folder,"approval":approval,"entry":"make","params":{}})).unwrap_err().to_string();
        // The command itself answers: it needs a window, which a test has none of.
        assert!(error.contains("headless session") && !error.contains("not supported"), "{error}");
    }

    /// Three patterns cover more commands than the 128 a manifest may write, and the plugin runs.
    /// It asks for no command group, so what `sketch.*` matches in the file group is left out: it
    /// is neither approved nor able to refuse the package, now or after an app update adds one.
    #[test]
    fn a_plugin_whose_patterns_cover_over_128_commands_installs_and_runs() {
        let f = Fixture::new("call $box");
        let mut manifest = manifest();
        manifest["capabilities"] = json!(["commands@0.2", "command-namespaces@0.1"]);
        manifest["runtime"]["commands"] = json!(["drawing.*", "sketch.*", "solid.*"]);
        std::fs::write(f.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        let mut session = Session::default();
        let folder = f.install(&mut session, json!({}));
        let approved = session.plugin_state.grants["sample"].commands.clone().unwrap();
        assert!(approved.len() > 128, "{} commands", approved.len());
        assert!(approved.contains("sketch.create") && !approved.contains("sketch.export_dxf"));
        assert!(approved.iter().all(|id| command_group(id).is_none()));
        let left_out = read_package(&folder).unwrap().manifest.runtime.unwrap().commands_left_out;
        assert!(left_out.contains("sketch.export_dxf"), "{left_out:?}");
        let approval = session.execute("plugin.inspect", &json!({"path":folder})).unwrap()["approval"].clone();
        session.execute("plugin.run", &json!({"path":folder,"approval":approval,"entry":"make","params":{}})).unwrap();
        assert_eq!(session.model.state().bodies.len(), 1, "the covered solid.box ran");
        // The limit still holds for the list as written.
        manifest["runtime"]["commands"] = (0..129).map(|n| json!(format!("solid.{n}.*"))).collect();
        assert!(parse_manifest(&serde_json::to_vec(&manifest).unwrap(), "sample").is_err());
    }

    /// An update review compares what the plugin could call with what it will be able to call, so
    /// the dry run says the first, for exact names and for approved patterns.
    #[test]
    fn a_dry_run_says_what_the_installed_plugin_may_call() {
        let f = Fixture::new("call $box");
        let mut session = Session::default();
        f.install(&mut session, json!({}));
        let exact = std::fs::read(f.0.join("package.zip")).unwrap();
        let mut manifest = manifest();
        manifest["capabilities"] = json!(["commands@0.2", "command-namespaces@0.1"]);
        manifest["runtime"]["commands"] = json!(["solid.*"]);
        std::fs::write(f.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        f.install(&mut session, json!({}));
        let zip = f.0.join("package.zip");
        let mut review = || session.execute("plugin.install", &json!({"path":zip,"replace":true,"dry_run":true})).unwrap();
        let patterns = review();
        assert_eq!(patterns["replaced_commands"], patterns["commands"], "the same patterns, already installed");
        assert!(patterns["commands"].as_array().unwrap().len() > 1);
        std::fs::write(&zip, exact).unwrap();
        let back = review();
        assert_eq!(back["replaced_commands"], patterns["commands"]);
        let named = back["commands"].clone();
        session.execute("plugin.install", &json!({"path":zip,"replace":true,"approve":{}})).unwrap();
        let again = session.execute("plugin.install", &json!({"path":zip,"replace":true,"dry_run":true})).unwrap();
        assert_eq!(again["replaced_commands"], named, "exact names come from the installed manifest");
    }

    /// A run the host stops (here: the plugin needs more memory than its limit) is kept as the
    /// plugin's last failure (#30451). Its next run reads it with `plugin.last_failure`, which needs
    /// no command group, and a successful run forgets it.
    #[test]
    fn a_failed_run_is_kept_for_the_plugin_until_a_run_of_it_succeeds() {
        // 2048 pages are 128 MiB, more than the fixture's 1 MiB: the grow fails and the entry traps.
        let f = Fixture::new("call $box i32.const 2048 memory.grow i32.const -1 i32.eq if unreachable end");
        let mut s = Session::default();
        let error = f.run(&mut s).unwrap_err().to_string();
        let failure = s.plugin_state.run_failures.get("sample").cloned().expect("the failed run is kept");
        assert_eq!(failure.entry, "make");
        assert_eq!(failure.message, error);
        assert!(failure.message.contains("needed more than the 1 MiB of memory allowed"), "{}", failure.message);
        assert!(failure.at_ms > 0);
        // Outside a plugin run, nobody's failure is answered.
        assert_eq!(s.execute("plugin.last_failure", &json!({})).unwrap()["failure"], Value::Null);
        assert!(s.execute("plugin.last_failure", &json!({"x": 1})).is_err(), "it takes no parameters");
        // The next run asks for its last failure and returns the reply as its result.
        let mut manifest = manifest();
        manifest["runtime"]["commands"] = json!(["plugin.last_failure"]);
        std::fs::write(f.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        let source = component_template()
            .replace("      call $box\n      call $box\n", "      call $box\n")
            .replace("i32.const 9\n      i32.const 1024\n      i32.const 33", "i32.const 19\n      i32.const 1024\n      i32.const 2")
            .replace("\"solid.box\"", "\"plugin.last_failure\"")
            .replace(r#""{\22length\22:2,\22width\22:3,\22height\22:4}""#, r#""{}""#);
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
        let reply = f.run(&mut s).unwrap();
        assert_eq!(reply["result"]["failure"]["message"], json!(error), "{reply}");
        assert_eq!(reply["result"]["failure"]["entry"], json!("make"));
        assert!(s.plugin_state.run_failures.get("sample").is_none(), "that run succeeded and forgot the failure");
        assert!(s.plugin_state.run_failures.is_empty());
        std::fs::remove_dir_all(&f.0).unwrap();
    }

    /// A plugin can try a feature, see it fail and delete it, and its run goes on and commits
    /// (#24815). Leaving the failing feature behind refuses the whole run.
    #[test]
    fn a_plugin_run_goes_on_after_a_feature_fails_and_commits_once_it_is_deleted() {
        let f = Fixture::new("call $box");
        let mut m = manifest();
        m["runtime"]["commands"] = json!(["solid.box", "timeline.add", "timeline.delete"]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        // A 6 mm shell on the top face of a 10 mm cube fails to compute.
        let shell = r#"{"feature":{"type":"shell","name":"Thin","faces":[[5,5,10]],"thickness":"6 mm"}}"#;
        let delete = r#"{"features":["Thin"]}"#;
        let data = |at: u32, text: &str| format!("(data (i32.const {at}) \"{}\")", text.replace('"', r"\22"));
        let call = |name: u32, name_len: usize, args: u32, args_len: usize| {
            format!("i32.const {name} i32.const {name_len} i32.const {args} i32.const {args_len} i32.const 0 call $run\n")
        };
        let add = call(2048, "timeline.add".len(), 2560, shell.len());
        let remove = call(3072, "timeline.delete".len(), 3328, delete.len());
        let segments = [data(2048, "timeline.add"), data(2560, shell), data(3072, "timeline.delete"), data(3328, delete)].join("\n    ");
        let write = |body: &str| {
            let source = component_template()
                .replace("      call $box\n      call $box\n", body)
                .replace("(data (;2;) (i32.const 2048) \"file.export\")", &segments);
            std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
        };
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10, "name": "Block"})).unwrap();

        write(&format!("      {add}      {remove}      call $box\n"));
        let run = f.run(&mut s).unwrap();
        assert_eq!(s.doc.features.len(), 2, "the cube and the plugin's box: {run}");
        assert!(s.doc.find_feature("Thin").is_none());
        assert!(s.model.results.iter().all(|r| r.error.is_none()));

        write(&format!("      {add}      call $box\n"));
        let before = s.doc.to_json();
        let refused = f.run(&mut s).unwrap_err().to_string();
        assert!(refused.contains("`Thin`"), "{refused}");
        assert_eq!(s.doc.to_json(), before, "a refused run changes nothing");
    }

    /// What a failed command is for the plugin that ran it (#25682): only its own error is
    /// `command_failed`, which the plugin gets back; the others end the run.
    #[test]
    fn a_failed_commands_error_keeps_the_hosts_refusals() {
        let denied = HostError::PermissionDenied { permission: "storage of plugin other".into() };
        let error = |e: EngineError, refused_path: bool| command_error("storage.get", e, refused_path);
        assert_eq!(error(EngineError::Plugin(denied.clone()), false), denied, "a typed host refusal stays");
        assert!(matches!(error(EngineError::Refused { cmd: "solid.box".into(), reason: "no".into() }, false), HostError::PermissionDenied { .. }));
        assert_eq!(error(EngineError::Cancelled("solid.box".into()), false), HostError::Cancelled);
        assert!(matches!(error(EngineError::Other("outside".into()), true), HostError::PermissionDenied { .. }), "a refused path");
        let own = error(EngineError::BadParams { cmd: "model.faces".into(), msg: "no body `Nope`".into() }, false);
        assert!(matches!(own, HostError::CommandFailed { .. }), "{own:?}");
        let nested = HostError::CommandFailed { command: "model.faces".into(), reason: "no body".into() };
        assert!(matches!(error(EngineError::Plugin(nested), false), HostError::CommandFailed { .. }));
    }

    /// A command that refuses its own input comes back to the plugin as an error, and the run
    /// goes on and commits (#25682): a read (`model.faces` for a body that is not there) and an
    /// edit that is undone (a shell too thick for its box), each followed by the plugin's box.
    #[test]
    fn a_plugin_run_goes_on_after_a_command_refuses_its_input() {
        let f = Fixture::new("call $box");
        let mut m = manifest();
        m["runtime"]["commands"] = json!(["solid.box", "solid.shell", "model.faces"]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let shell = r#"{"body":"S","faces":[[20,15,10]],"thickness":20,"name":"Sh"}"#;
        for (command, args) in [("model.faces", r#"{"body":"Nope"}"#), ("solid.shell", shell)] {
            let refused = format!("i32.const 2048 i32.const {} i32.const 2560 i32.const {} i32.const 0 call $run", command.len(), args.len());
            let segments = format!("(data (i32.const 2048) \"{command}\") (data (i32.const 2560) \"{}\")", args.replace('"', r"\22"));
            let source = component_template()
                .replace("      call $box\n      call $box\n", &format!("      {refused}\n      call $box\n"))
                .replace("(data (;2;) (i32.const 2048) \"file.export\")", &segments);
            std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
            let mut s = Session::default();
            s.execute("solid.box", &json!({"length": 40, "width": 30, "height": 10, "body_name": "S"})).unwrap();
            let run = f.run(&mut s).unwrap_or_else(|e| panic!("{command}: {e}"));
            assert_eq!(s.doc.features.len(), 2, "{command}: the box S and the plugin's box: {run}");
            assert!(s.doc.find_feature("Sh").is_none(), "{command}: the refused shell left nothing behind");
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{command}");
        }
    }

    /// A plugin granted `plugin` runs an installed plugin by name (`plugin.run` with `named`).
    /// When that run is refused a permission (a folder it was not granted, a write from a read
    /// entry), the refusal ends the calling plugin's run too, even though the caller handles the
    /// error and goes on to make its box (#25682).
    #[test]
    fn a_named_run_refused_a_permission_ends_the_run_of_the_plugin_that_called_it() {
        let f = Fixture::new("call $box");
        let mut s = Session::default();
        let mut inner = manifest();
        inner["id"] = json!("inner");
        inner["runtime"]["permissions"] = json!({"files":[{"name":"project","read":true,"write":true}]});
        let mut read_entry = inner.clone();
        read_entry["runtime"]["entries"] = json!([{"name":"make","effect":"read","input_schema":{"type":"object"}}]);
        let folder = json!({"folders":[{"name":"project","path":f.0,"read":true,"write":true}]});
        for (inner, approve, refusal) in [(inner, json!({}), "files.write:project"), (read_entry, folder, "write-file")] {
            let mut outer = manifest();
            outer["runtime"]["commands"] = json!(["solid.box", "plugin.run"]);
            outer["runtime"]["permissions"] = json!({"command_groups":["plugin"]});
            std::fs::write(f.0.join("sample/plugin.json"), outer.to_string()).unwrap();
            f.install(&mut s, json!({}));
            let package = f.0.join("inner.zip");
            let bytes =
                solidcraft_io::safe_zip::write(&[("plugin.json", &serde_json::to_vec(&inner).unwrap()), ("plugin.wasm", &file_component(true))]);
            std::fs::write(&package, bytes.unwrap()).unwrap();
            s.execute("plugin.install", &json!({"path":package,"replace":true,"approve":approve})).unwrap();
            let installed = s.plugin_state.packages["inner"].clone();
            let approval = read_package(&installed).unwrap().approval;
            // The caller ignores what its plugin.run returns and makes its box.
            let args = json!({"path":installed,"approval":approval,"entry":"make","named":true}).to_string();
            let call = format!("i32.const 2048 i32.const 10 i32.const 2560 i32.const {} i32.const 0 call $run", args.len());
            let segments =
                format!("(data (i32.const 2048) \"plugin.run\") (data (i32.const 2560) \"{}\")", args.replace('\\', r"\5c").replace('"', r"\22"));
            let source = component_template()
                .replace("      call $box\n      call $box\n", &format!("      {call}\n      call $box\n"))
                .replace("(data (;2;) (i32.const 2048) \"file.export\")", &segments);
            std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
            f.install(&mut s, json!({"command_groups":["plugin"]}));
            let error = f.run(&mut s).unwrap_err();
            assert!(
                matches!(error.host_error(), Some(HostError::PermissionDenied { permission }) if permission.contains(refusal)),
                "{refusal}: {error}"
            );
            assert!(s.doc.features.is_empty(), "{refusal}: the caller's box was not kept");
            assert!(!f.0.join("secret.txt").exists(), "{refusal}");
        }
    }

    #[test]
    fn plugin_selection_reaches_the_session_without_a_design_edit() {
        let f = Fixture::new("call $box");
        let mut manifest = manifest();
        manifest["runtime"]["commands"] = json!(["select.set"]);
        std::fs::write(f.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        // Forward the entry's JSON argument to select.set and return the command's reply.
        let source = component_template()
            .replace("solid.box", "select.set")
            .replace("      call $box\n      call $box\n", "      i32.const 512 i32.const 10 local.get 2 local.get 3 i32.const 0 call $run\n");
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();

        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":2,"width":3,"height":4,"body_name":"Block"})).unwrap();
        let approval = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        let args = |items: Value| json!({"path":f.path(),"approval":approval,"entry":"make","params":{"items":items}});
        let token = s.design_token();
        let history = s.undo.len();
        let pick = args(json!([{"type":"body","name":"Block"}]));
        assert_eq!(s.execute("plugin.run", &pick).unwrap()["result"]["selected"], 1);
        assert_eq!(s.selection, vec![crate::Sel::Body { name: "Block".into() }]);

        // Select All can hold every body with an empty list of named picks.
        s.clear_selection();
        s.selection_all_bodies = true;
        let prepared = s.scratch().compute_commands(&[("plugin.run".into(), args(json!([])))], None).unwrap();
        s.accept_commands(prepared).unwrap();
        assert!(!s.all_bodies_selected());
        assert!(s.selection.is_empty());
        assert_eq!(s.design_token(), token);
        assert_eq!(s.undo.len(), history);
    }

    #[test]
    fn plugin_surface_analysis_stays_on_after_the_run() {
        let f = Fixture::new("call $box");
        let mut manifest = manifest();
        manifest["runtime"]["commands"] = json!(["inspect.draft"]);
        std::fs::write(f.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        // Forward the entry's JSON argument to inspect.draft and return the command's reply.
        let source = component_template()
            .replace("solid.box", "inspect.draft")
            .replace("      call $box\n      call $box\n", "      i32.const 512 i32.const 13 local.get 2 local.get 3 i32.const 0 call $run\n");
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();

        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":2,"width":3,"height":4,"body_name":"Block"})).unwrap();
        let approval = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        assert!(s.analysis.is_none());
        s.execute("plugin.run", &json!({"path":f.path(),"approval":approval,"entry":"make","params":{"pull":[0,0,1],"angle":0.5}})).unwrap();
        assert!(matches!(s.analysis, Some(crate::SurfaceAnalysis::Draft { angle, .. }) if angle == 0.5), "{:?}", s.analysis);
        assert_eq!(s.execute("inspect.analysis", &json!({})).unwrap()["active"], "inspect.draft");
    }

    /// The same for a run that also changes the design, which is accepted on another path.
    #[test]
    fn plugin_surface_analysis_stays_on_after_a_run_that_adds_a_body() {
        let f = Fixture::new("call $box");
        let mut manifest = manifest();
        manifest["runtime"]["commands"] = json!(["solid.box", "inspect.draft"]);
        std::fs::write(f.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        // Make the box, then forward the entry's JSON argument to inspect.draft.
        let source = component_template().replace("\"file.export\"", "\"inspect.draft\"").replace(
            "      call $box\n      call $box\n",
            "      call $box\n      i32.const 2048 i32.const 13 local.get 2 local.get 3 i32.const 0 call $run\n",
        );
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();

        let mut s = Session::default();
        let approval = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        s.execute("plugin.run", &json!({"path":f.path(),"approval":approval,"entry":"make","params":{"pull":[0,0,1],"angle":0.5}})).unwrap();
        assert_eq!(s.doc.features.len(), 1, "the plugin's box is there");
        assert_eq!(s.model.state().bodies.len(), 1);
        assert!(matches!(s.analysis, Some(crate::SurfaceAnalysis::Draft { angle, .. }) if angle == 0.5), "{:?}", s.analysis);
        assert_eq!(s.execute("inspect.analysis", &json!({})).unwrap()["active"], "inspect.draft");
    }

    /// A 0.41 plugin runs as before, alone and with a background shader added.
    #[test]
    fn a_commands_plugin_from_041_installs_and_runs_unchanged_beside_shaders() {
        let root = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-plugin-041-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let mut s = Session::default();
        s.plugin_state.plugins_dir = Some(root.join("plugins"));
        std::fs::create_dir_all(&root).unwrap();
        let wasm = component("call $box");
        let shader = b"fn background(px: ScPixel) -> vec4<f32> { return sc.top; }
";
        let mut with_shader = manifest();
        with_shader["id"] = json!("shaded");
        with_shader["capabilities"] = json!(["commands@0.1", "shaders@0.1"]);
        with_shader["shaders"] = json!([{"id": "plain", "name": "Plain", "kind": "background", "source": "plain.wgsl"}]);
        for (id, plugin) in [("sample", manifest()), ("shaded", with_shader)] {
            let text = serde_json::to_vec(&plugin).unwrap();
            let zip = solidcraft_io::safe_zip::write(&[("plugin.json", &text[..]), ("plugin.wasm", &wasm[..]), ("plain.wgsl", &shader[..])]).unwrap();
            let path = root.join(format!("{id}.zip"));
            std::fs::write(&path, zip).unwrap();
            let installed = s.execute("plugin.install", &json!({"path": path.to_string_lossy()})).unwrap();
            assert_eq!(installed["entries"], json!([format!("{id}.make")]));
            let folder = root.join("plugins").join(id).to_string_lossy().into_owned();
            let approval = s.execute("plugin.inspect", &json!({"path": folder})).unwrap()["approval"].clone();
            let before = s.model.state().bodies.len();
            s.execute("plugin.run", &json!({"path": folder, "approval": approval, "entry": "make", "params": {}})).unwrap();
            assert_eq!(s.model.state().bodies.len(), before + 1, "{id} made its box");
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// A theme-only plugin (`themes@0.1`, no runtime) installs from its `.zip`. A package whose
    /// theme file is missing, or is not a theme file, does not.
    #[test]
    fn a_theme_only_plugin_installs_and_a_bad_theme_file_does_not() {
        let root = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-plugin-themes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut s = Session::default();
        s.plugin_state.plugins_dir = Some(root.join("plugins"));
        let plugin = json!({"id":"tints","name":"Tints","version":"1","capabilities":["themes@0.1"],"themes":[{"id":"night","source":"night.json"}]});
        let text = serde_json::to_vec(&plugin).unwrap();
        let theme: &[u8] = br#"{"format":"solidcraft-theme/1","name":"Night","base":"dark"}"#;
        let not_a_theme: &[u8] = br#"{"name":"Night"}"#;
        let packages =
            [("missing.zip", vec![("plugin.json", &text[..])]), ("bad.zip", vec![("plugin.json", &text[..]), ("night.json", not_a_theme)])];
        for (name, files) in packages {
            let zip = solidcraft_io::safe_zip::write(&files).unwrap();
            let path = root.join(name);
            std::fs::write(&path, zip).unwrap();
            assert!(s.execute("plugin.install", &json!({"path": path.to_string_lossy()})).is_err(), "{name} is refused");
        }
        let zip = solidcraft_io::safe_zip::write(&[("plugin.json", &text[..]), ("night.json", theme)]).unwrap();
        let path = root.join("good.zip");
        std::fs::write(&path, zip).unwrap();
        let dry = s.execute("plugin.install", &json!({"path": path.to_string_lossy(), "dry_run": true})).unwrap();
        assert_eq!(dry["themes"], json!([{"id":"night","source":"night.json"}]));
        let installed = s.execute("plugin.install", &json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(installed["id"], "tints");
        let _ = std::fs::remove_dir_all(root);
    }

    /// `plugin.check` reports a theme file the package lacks under `themes`, with advice about the
    /// theme list, not about the component.
    #[test]
    fn check_reports_a_missing_theme_file_under_themes() {
        let root = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-plugin-theme-check-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut s = Session::default();
        let plugin = json!({"id":"tints","name":"Tints","version":"1","capabilities":["themes@0.1"],"themes":[{"id":"night","source":"night.json"}]});
        let text = serde_json::to_vec(&plugin).unwrap();
        let path = root.join("tints.zip");
        std::fs::write(&path, solidcraft_io::safe_zip::write(&[("plugin.json", &text[..])]).unwrap()).unwrap();
        let reply = s.execute("plugin.check", &json!({"path": path.to_string_lossy()})).unwrap();
        assert_eq!(reply["ok"], false, "{reply}");
        let problem = &reply["problems"][0];
        assert_eq!(problem["field"], "themes", "{reply}");
        let fix = problem["fix"].as_str().unwrap();
        assert!(fix.contains("night.json") && !fix.contains("component"), "{fix}");
        let _ = std::fs::remove_dir_all(root);
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    // An original component fixture. A real canonical lift/lower crosses the host boundary.
    // $box asks for a 2 x 3 x 4 mm solid; memory at 0 is the canonical result area.
    fn component_template() -> String {
        let (package, version) = API.split_once('@').unwrap();
        include_str!("fixture.wat").replace("\r\n", "\n").replace("__PACKAGE__", package).replace("__VERSION__", version)
    }
    fn component(code: &str) -> Vec<u8> {
        component_with_memory_pages(code, 1)
    }
    fn component_with_memory_pages(code: &str, pages: u32) -> Vec<u8> {
        let template = component_template().replacen("(memory (;0;) 1)", &format!("(memory (;0;) {pages})"), 1);
        let original = "      call $box\n      call $box\n";
        assert!(template.contains(original));
        wat::parse_str(template.replacen(original, &format!("      {code}\n"), 1)).unwrap()
    }
    fn panel_fixture() -> Fixture {
        let fixture = Fixture::new("call $box");
        let manifest = json!({"id":"sample","name":"Sample","version":"1","capabilities":["commands@0.2","ui@0.1"],"runtime":{
            "module":"plugin.wasm","commands":["inspect.measure"],"entries":[{"name":"make","effect":"read"}],
            "limits":{"fuel":1000000,"memory_mib":2,"deadline_ms":5000},
            "ui":{"ui_version":1,"panels":[{"id":"jobs","title":"Jobs","zones":["bottom"],"layout":{"root":0,"nodes":[{"widget":{"table":{
                "bind":"/jobs","row_id":"id","columns":[{"key":"state","label":"state","unit":null}],"select":"single","on_select":"make","on_edit":"make"
            }}}]}}],"workspaces":[]}
        }});
        let (package, version) = API.split_once('@').unwrap();
        let source = include_str!("../../../craft-plugin-wasm/src/ui_fixture.wat")
            .replace("__PACKAGE__", package)
            .replace("__VERSION__", version)
            .replace("__COMMAND__", "inspect.measure")
            .replace("__COMMAND_LEN__", "15")
            .replace("__ARGS__", "{}")
            .replace("__ARGS_LEN__", "2");
        std::fs::write(fixture.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        std::fs::write(fixture.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
        fixture
    }
    #[test]
    fn panel_timers_fire_once_repeat_and_stop_on_close() {
        let fixture = panel_fixture();
        let mut session = Session::default();
        fixture.install(&mut session, json!({}));
        sync_panels(&mut session);
        session.plugin_state.ui_caller = Some("sample".into());
        session.plugin_state.timer_open_plugins = Some(BTreeSet::from(["sample".into()]));
        events::register_timer(&mut session, 250, "make", false).unwrap();
        timer_notifications(&mut session, 249);
        assert!(session.plugin_state.listener_data.is_empty());
        let token = session.design_token();
        timer_notifications(&mut session, 250);
        assert!(session.plugin_state.listener_failures.is_empty(), "{:?}", session.plugin_state.listener_failures);
        assert!(session.plugin_state.listener_data.contains_key("sample.make"));
        assert!(session.plugin_state.timers.is_empty());
        session.plugin_state.listener_data = Default::default();
        timer_notifications(&mut session, 500);
        assert!(session.plugin_state.listener_data.is_empty(), "one-shot is consumed");
        events::register_timer(&mut session, 250, "make", true).unwrap();
        timer_notifications(&mut session, 750);
        assert!(session.plugin_state.listener_data.contains_key("sample.make"));
        session.plugin_state.listener_data = Default::default();
        timer_notifications(&mut session, 5000);
        assert!(session.plugin_state.listener_data.contains_key("sample.make"));
        assert_eq!(session.plugin_state.timers.len(), 1, "missed intervals do not queue");
        assert_eq!(session.plugin_state.timers[0].due_ms, 5250);
        session.plugin_state.timer_open_plugins = Some(BTreeSet::new());
        session.plugin_state.listener_data = Default::default();
        timer_notifications(&mut session, 6000);
        assert!(session.plugin_state.timers.is_empty());
        assert!(session.plugin_state.listener_data.is_empty());
        assert_eq!(session.design_token(), token);
        session.plugin_state.timer_open_plugins = Some(BTreeSet::from(["sample".into()]));
        events::register_timer(&mut session, 250, "make", true).unwrap();
        session.disabled_plugins.insert("sample".into());
        timer_notifications(&mut session, 7000);
        assert!(session.plugin_state.timers.is_empty(), "stopping a plugin cancels timers");
    }

    /// An entry has one timer: another call replaces it and `cancel` ends it, also while its
    /// callback runs. Only a run whose result was thrown away is repeated.
    #[test]
    fn panel_timers_are_replaced_cancelled_and_repeated_only_when_their_result_is_lost() {
        let fixture = panel_fixture();
        let mut session = Session::default();
        fixture.install(&mut session, json!({}));
        sync_panels(&mut session);
        session.plugin_state.ui_caller = Some("sample".into());
        session.plugin_state.timer_open_plugins = Some(BTreeSet::from(["sample".into()]));
        for n in 0..7 {
            events::register_timer(&mut session, 250, &format!("other-{n}"), true).unwrap();
        }
        events::register_timer(&mut session, 250, "make", false).unwrap();
        events::register_timer(&mut session, 1000, "make", true).unwrap();
        assert_eq!(session.plugin_state.timers.len(), 8, "the new timer takes the old one's place");
        let make = session.plugin_state.timers.iter().find(|timer| timer.entry == "make").unwrap();
        assert_eq!((make.due_ms, make.interval_ms), (1000, Some(1000)));
        assert!(events::register_timer(&mut session, 250, "ninth", false).unwrap_err().to_string().contains("8 timers"));

        events::cancel_timer(&mut session, "make").unwrap();
        events::cancel_timer(&mut session, "make").unwrap();
        assert_eq!(session.plugin_state.timers.len(), 7);
        assert!(session.plugin_state.timers.iter().all(|timer| timer.entry != "make"));

        // Thrown away: due again at once, as often as that happens.
        session.plugin_state.timers.clear();
        events::register_timer(&mut session, 250, "make", false).unwrap();
        for _ in 0..5 {
            assert_eq!(advance_panel_timers(&mut session, 250).len(), 1);
            assert!(advance_panel_timers(&mut session, 250).is_empty(), "a running callback isn't called a second time");
            settle_panel_timers(&mut session, TimerRun::Discarded);
        }
        // Stopped while its callback runs: a lost result doesn't bring it back.
        assert_eq!(advance_panel_timers(&mut session, 250).len(), 1);
        events::cancel_timer(&mut session, "make").unwrap();
        settle_panel_timers(&mut session, TimerRun::Discarded);
        assert!(session.plugin_state.timers.is_empty());
        // Set again while its callback runs: that run's end leaves the new timer alone.
        events::register_timer(&mut session, 250, "make", false).unwrap();
        advance_panel_timers(&mut session, 250);
        events::register_timer(&mut session, 5000, "make", false).unwrap();
        settle_panel_timers(&mut session, TimerRun::Delivered);
        assert_eq!(session.plugin_state.timers[0].due_ms, 5000);
        // A worker that always stops without an answer is tried three times.
        for left in [1, 1, 0] {
            assert_eq!(advance_panel_timers(&mut session, 5000).len(), 1);
            settle_panel_timers(&mut session, TimerRun::Lost);
            assert_eq!(session.plugin_state.timers.len(), left);
        }
    }

    /// Another plugin's panel closes, and a repeating timer fires, while an action runs: the
    /// action's own timer changes still arrive, and nothing else comes back.
    #[test]
    fn a_panel_action_changes_only_its_own_timers() {
        let timer = |plugin: &str, entry: &str, due_ms| PanelTimer {
            plugin: plugin.into(),
            entry: entry.into(),
            approval: "approved".into(),
            due_ms,
            interval_ms: Some(1000),
            running: false,
            lost: 0,
        };
        let source = vec![timer("closed", "tick", 100), timer("sample", "tick", 200), timer("sample", "old", 300), timer("sample", "hint", 400)];
        let mut live = vec![timer("sample", "tick", 1200), timer("sample", "old", 300), timer("sample", "hint", 400)];
        let computed = vec![timer("closed", "tick", 100), timer("sample", "tick", 200), timer("sample", "hint", 900), timer("sample", "new", 500)];
        merge_panel_timers(&mut live, &source, &computed);
        assert_eq!(live, [timer("sample", "tick", 1200), timer("sample", "hint", 900), timer("sample", "new", 500)]);
    }

    /// A run that starts two seconds after the last frame still gets its whole delay.
    #[test]
    fn panel_timer_counts_from_the_run_not_from_the_last_frame() {
        let fixture = panel_fixture();
        let mut session = Session::default();
        fixture.install(&mut session, json!({}));
        sync_panels(&mut session);
        session.plugin_state.ui_caller = Some("sample".into());
        session.plugin_state.timer_open_plugins = Some(BTreeSet::from(["sample".into()]));
        session.plugin_state.timer_now_ms = 1000;
        session.plugin_state.timer_clock = web_time::Instant::now().checked_sub(std::time::Duration::from_secs(2));
        assert!(session.plugin_state.timer_clock.is_some());
        events::register_timer(&mut session, 250, "make", false).unwrap();
        assert!(session.plugin_state.timers[0].due_ms >= 3250, "due at {}", session.plugin_state.timers[0].due_ms);
        // A repeating timer called late also waits its whole interval again.
        session.plugin_state.timers[0].due_ms = 1000;
        session.plugin_state.timers[0].interval_ms = Some(250);
        assert_eq!(advance_panel_timers(&mut session, 1000).len(), 1);
        assert!(session.plugin_state.timers[0].due_ms >= 3250, "due again at {}", session.plugin_state.timers[0].due_ms);
    }

    #[test]
    fn panel_on_show_populates_initial_data_and_failure_keeps_it_open() {
        let fixture = panel_fixture();
        let path = fixture.0.join("sample/plugin.json");
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        manifest["capabilities"] = json!(["commands@0.2", "ui@0.1", "panel-on-show@0.1"]);
        manifest["runtime"]["ui"]["panels"][0]["on_show"] = json!("make");
        std::fs::write(&path, manifest.to_string()).unwrap();
        let mut session = Session::default();
        fixture.install(&mut session, json!({}));
        sync_panels(&mut session);
        let token = session.design_token();
        panel_shown(&mut session, "sample", "jobs");
        assert!(session.plugin_state.listener_failures.is_empty(), "{:?}", session.plugin_state.listener_failures);
        session.merge_plugin_panel_data();
        assert_eq!(session.plugin_panels()[0].data.get("/jobs/0/state"), Some(&ui::UiValue::Text("ready".into())));
        assert!(session.plugin_panels()[0].visible);
        assert_eq!(session.design_token(), token);
        let wasm = fixture.0.join("sample/plugin.wasm");
        let source = include_str!("../../../craft-plugin-wasm/src/ui_fixture.wat");
        let (package, version) = API.split_once('@').unwrap();
        let source = source
            .replace("__PACKAGE__", package)
            .replace("__VERSION__", version)
            .replace("__COMMAND__", "inspect.measure")
            .replace("__COMMAND_LEN__", "15")
            .replace("__ARGS__", "{}")
            .replace("__ARGS_LEN__", "2")
            .replace("      call $box", "      unreachable");
        std::fs::write(wasm, wat::parse_str(source).unwrap()).unwrap();
        fixture.install(&mut session, json!({}));
        sync_panels(&mut session);
        panel_shown(&mut session, "sample", "jobs");
        assert!(session.plugin_state.listener_failures.contains_key("sample"));
        assert!(session.plugin_panels()[0].visible);
    }

    /// An entry run when its panel opens sees that the user approved a command group, and can't use
    /// it, as a design listener.
    #[test]
    fn panel_on_show_sees_an_approved_group_and_cannot_use_it() {
        for command in ["plugin.own_grants", "doc.info"] {
            let fixture = panel_fixture();
            let path = fixture.0.join("sample/plugin.json");
            let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            manifest["capabilities"] = json!(["commands@0.2", "ui@0.1", "panel-on-show@0.1"]);
            manifest["runtime"]["commands"] = json!([command]);
            manifest["runtime"]["permissions"] = json!({"command_groups":["doc"]});
            manifest["runtime"]["ui"]["panels"][0]["on_show"] = json!("make");
            std::fs::write(&path, manifest.to_string()).unwrap();
            let (package, version) = API.split_once('@').unwrap();
            let source = include_str!("../../../craft-plugin-wasm/src/ui_fixture.wat")
                .replace("__PACKAGE__", package)
                .replace("__VERSION__", version)
                .replace("__COMMAND__", command)
                .replace("__COMMAND_LEN__", &command.len().to_string())
                .replace("__ARGS__", "{}")
                .replace("__ARGS_LEN__", "2");
            std::fs::write(fixture.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
            let mut session = Session::default();
            fixture.install(&mut session, json!({"command_groups":["doc"]}));
            sync_panels(&mut session);
            panel_shown(&mut session, "sample", "jobs");
            let state = &session.plugin_state;
            if command == "plugin.own_grants" {
                assert!(state.listener_failures.is_empty(), "{:?}", state.listener_failures);
                assert_eq!(state.listener_data["sample.make"]["grants"]["command_groups"], json!(["doc"]));
            } else {
                let failure = state.listener_failures.get("sample").expect("the entry fails");
                assert!(failure.contains("doc.info"), "{failure}");
                assert!(state.listener_data.is_empty(), "nothing came back: {:?}", state.listener_data);
            }
        }
    }

    /// Opening a panel runs its entry only for a plugin the user approved: not once the approval is
    /// revoked, nor for a package changed since, which the approval does not cover.
    #[test]
    fn panel_on_show_runs_nothing_without_an_approval_of_this_package() {
        let fixture = panel_fixture();
        let path = fixture.0.join("sample/plugin.json");
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        manifest["capabilities"] = json!(["commands@0.2", "ui@0.1", "panel-on-show@0.1"]);
        manifest["runtime"]["ui"]["panels"][0]["on_show"] = json!("make");
        std::fs::write(&path, manifest.to_string()).unwrap();
        let shown = |session: &mut Session| {
            panel_shown(session, "sample", "jobs");
            assert!(session.plugin_state.listener_failures.is_empty(), "{:?}", session.plugin_state.listener_failures);
            let ran = !session.plugin_state.listener_data.is_empty();
            session.merge_plugin_panel_data();
            ran || session.plugin_panels().iter().any(|panel| !panel.data.values().is_empty())
        };
        let mut session = Session::default();
        fixture.install(&mut session, json!({}));
        sync_panels(&mut session);
        session.execute("plugin.revoke", &json!({"id":"sample"})).unwrap();
        assert!(!shown(&mut session), "revoked");
        let changed = Grants { package_hash: Some("another package".into()), ..Default::default() };
        session.plugin_state.grants.insert("sample".into(), changed);
        assert!(!shown(&mut session), "approved for another package");
        fixture.install(&mut session, json!({}));
        sync_panels(&mut session);
        assert!(shown(&mut session), "approved again");
    }

    #[test]
    fn removed_panel_opening_hooks_clear_retained_failures() {
        for remove_panel in [false, true] {
            let fixture = panel_fixture();
            let path = fixture.0.join("sample/plugin.json");
            let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            manifest["capabilities"] = json!(["commands@0.2", "ui@0.1", "panel-on-show@0.1"]);
            manifest["runtime"]["ui"]["panels"][0]["on_show"] = json!("make");
            std::fs::write(&path, manifest.to_string()).unwrap();
            let mut session = Session::default();
            let installed = std::path::PathBuf::from(fixture.install(&mut session, json!({}))).join("plugin.json");
            session.plugin_state.listener_entry_failures.insert("sample".into(), BTreeMap::from([("on_show:jobs".into(), "old failure".into())]));
            session.plugin_state.listener_failures.insert("sample".into(), "on_show:jobs: old failure".into());
            design_notifications(&mut session, None, false, &[]);
            assert!(session.plugin_state.listener_entry_failures["sample"].contains_key("on_show:jobs"));
            assert!(session.plugin_state.listener_failures.contains_key("sample"));
            if remove_panel {
                manifest["runtime"]["ui"]["panels"] = json!([]);
            } else {
                manifest["runtime"]["ui"]["panels"][0].as_object_mut().unwrap().remove("on_show");
            }
            std::fs::write(&installed, manifest.to_string()).unwrap();
            design_notifications(&mut session, None, false, &[]);
            assert!(!session.plugin_state.listener_entry_failures.contains_key("sample"));
            assert!(!session.plugin_state.listener_failures.contains_key("sample"));
        }
    }

    #[test]
    fn design_listener_updates_only_its_open_panel() {
        let fixture = panel_fixture();
        let path = fixture.0.join("sample/plugin.json");
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        manifest["capabilities"] = json!(["commands@0.2", "design@0.1", "ui@0.1"]);
        manifest["runtime"]["listeners"] = json!([{"entry":"make","on":["design.changed"]}]);
        std::fs::write(path, manifest.to_string()).unwrap();
        let mut session = Session::default();
        fixture.install(&mut session, json!({}));
        sync_panels(&mut session);
        let token = session.design_token();
        design_changed(&mut session, Some(token));
        assert!(session.plugin_state.listener_data.is_empty(), "closed panels never run listeners");
        session.plugin_state.listener_open_plugins = Some(BTreeSet::from(["sample".into()]));
        session.execute("solid.box", &json!({"length":1,"width":2,"height":3})).unwrap();
        let token = session.design_token();
        design_changed(&mut session, Some(token.clone()));
        assert!(session.plugin_state.listener_failures.is_empty(), "{:?}", session.plugin_state.listener_failures);
        session.merge_plugin_panel_data();
        assert_eq!(session.plugin_panels()[0].data.get("/jobs/0/state"), Some(&ui::UiValue::Text("ready".into())));
        assert_eq!(session.design_token(), token);
    }

    #[test]
    fn panel_event_shaped_entry_params_remain_ordinary_inputs() {
        let fixture = panel_fixture();
        let mut session = Session::default();
        let approval = session.execute("plugin.inspect", &json!({"path":fixture.path()})).unwrap()["approval"].clone();
        let event = json!({"panel":"jobs","event":"select","path":"/jobs","row":"op1","value":null});
        session.execute("sample.make", &json!({"approval":approval,"params":event})).unwrap();
        session.merge_plugin_panel_data();
        assert_eq!(
            session.plugin_panels()[0].data.get("/jobs/0/state"),
            Some(&ui::UiValue::Text("ready".into())),
            "ordinary fields never call ui-provider.on-event"
        );
        session.execute("sample.make", &json!({"approval":approval,"params":event,"ui_event":event})).unwrap();
        session.merge_plugin_panel_data();
        assert_eq!(
            session.plugin_panels()[0].data.get("/jobs/0/state"),
            Some(&ui::UiValue::Text("posted".into())),
            "the explicit envelope delivers on-event before the entry"
        );
    }
    #[test]
    fn panel_frame_merges_keep_plugin_workers_current_and_grant_changes_stale() {
        let fixture = panel_fixture();
        let mut session = Session::default();
        fixture.run(&mut session).unwrap();
        let package = read_package(&fixture.path()).unwrap();
        let request = json!({"path":fixture.path(),"approval":package.approval,"entry":"make"});
        let prepared = session.scratch().compute_commands(&[("plugin.run".into(), request.clone())], None).unwrap();
        assert!(session.plugin_panels()[0].data.values().is_empty(), "successful data is pending before the frame");
        session.merge_plugin_panel_data();
        assert!(prepared.is_current(&session), "frame adoption changes presentation only");
        session.accept_commands(prepared).unwrap();
        assert_eq!(
            session.plugin_panels()[0].data.get("/jobs/0/state"),
            Some(&ui::UiValue::Text("ready".into())),
            "an unchanged worker keeps the merged live frame"
        );
        let prepared = session.scratch().compute_commands(&[("plugin.run".into(), request)], None).unwrap();
        session.plugin_state.grants.insert(
            "sample".into(),
            Grants { package_hash: Some(package.approval), command_groups: BTreeSet::from(["file".into()]), ..Default::default() },
        );
        assert!(!prepared.is_current(&session), "a real approval change still invalidates plugin work");
        assert!(session.accept_commands(prepared).is_err());
    }
    #[test]
    fn panel_data_changes_invalidate_computed_plugin_work() {
        let fixture = panel_fixture();
        let mut session = Session::default();
        fixture.run(&mut session).unwrap();
        let package = read_package(&fixture.path()).unwrap();
        let request = json!({"path":fixture.path(),"approval":package.approval,"entry":"make"});
        let prepared = session.scratch().compute_commands(&[("plugin.run".into(), request)], None).unwrap();
        session
            .plugin_state
            .panels
            .get_mut("sample")
            .unwrap()
            .data
            .get_mut("jobs")
            .unwrap()
            .set_data(&[ui::Datum { path: "/jobs/0/state".into(), value: ui::UiValue::Text("newer".into()) }])
            .unwrap();
        assert!(!prepared.is_current(&session), "newer logical panel data must not be overwritten by stale plugin work");
        assert!(session.accept_commands(prepared).is_err());
        session.merge_plugin_panel_data();
        assert_eq!(session.plugin_panels()[0].data.get("/jobs/0/state"), Some(&ui::UiValue::Text("newer".into())));
    }
    fn file_component(write: bool) -> Vec<u8> {
        file_component_path(write, "secret.txt")
    }
    fn file_component_path(write: bool, path: &str) -> Vec<u8> {
        let path_len = path.len();
        let (package, version) = API.split_once('@').unwrap();
        let template = component_template();
        // Keep exactly the shared WIT types, then exercise the real files interface.
        let (types, _) = template.split_once(&format!("  (type $ty-{package}/commands@{version}")).unwrap();
        let (operation, result, parameters, arguments) = if write {
            ("write-file", "(result (error $error))", "(param \"data\" (list u8))", "i32.const 128 i32.const 7")
        } else {
            ("read-file", "(result (list u8) (error $error))", "", "")
        };
        let core_parameters = if write { "i32 i32 i32 i32 i32 i32 i32" } else { "i32 i32 i32 i32 i32" };
        let source = format!(
            r#"{types}
  (type $files-type (instance
    (alias outer 1 $plugin-error (type $error))
    (export "plugin-error" (type (eq $error)))
    (type $file-result {result})
    (type $operation (func (param "grant" string) (param "path" string) {parameters} (result $file-result)))
    (export "{operation}" (func (type $operation)))
  ))
  (import "{package}/files@{version}" (instance $files (type $files-type)))
  (alias export $files "{operation}" (func $file))
  (core module $allocation
    (memory (export "memory") 1)
    (global $heap (mut i32) i32.const 4096)
    (func (export "realloc") (param i32 i32 i32 i32) (result i32)
      (local $at i32)
      global.get $heap local.tee $at local.get 3 i32.add global.set $heap local.get $at)
  )
  (core instance $allocation (instantiate $allocation))
  (alias core export $allocation "memory" (core memory $memory))
  (alias core export $allocation "realloc" (core func $realloc))
  (core func $file (canon lower (func $file) (memory $memory) (realloc $realloc)))
  (core instance $imports (export "file" (func $file)) (export "memory" (memory $memory)))
  (core module $main
    (import "host" "file" (func $file (param {core_parameters})))
    (import "host" "memory" (memory 1))
    (data (i32.const 64) "project")
    (data (i32.const 96) "{path}")
    (data (i32.const 128) "changed")
    (data (i32.const 0) "\00\00\00\00\10\00\00\00\02\00\00\00")
    (data (i32.const 16) "{{}}")
    (func (export "execute") (param i32 i32 i32 i32) (result i32)
      i32.const 64 i32.const 7 i32.const 96 i32.const {path_len} {arguments} i32.const 0 call $file
      i32.const 0)
  )
  (core instance $main (instantiate $main (with "host" (instance $imports))))
  (alias core export $main "execute" (core func $execute))
  (func $execute (param "entry" string) (param "params" $json) (result (result $json (error $plugin-error)))
    (canon lift (core func $execute) (memory $memory) (realloc $realloc)))
  (instance $command
    (export "json" (type $json))
    (export "plugin-error" (type $plugin-error))
    (export "execute" (func $execute)))
  (export "{package}/entry@{version}" (instance $command))
)"#
        );
        wat::parse_str(source).unwrap()
    }
    #[test]
    fn three_hundred_host_commands_need_raised_ceilings_and_current_approval() {
        let code = "call $box ".repeat(300);
        let f = Fixture::new(&code);
        let memory_mib = 64;
        // The fixture's bump allocator retains every host reply: give it the declared budget.
        // A MiB contains 16 Wasm pages of 65536 bytes.
        std::fs::write(f.0.join("sample/plugin.wasm"), component_with_memory_pages(&code, memory_mib * 16)).unwrap();
        let path = f.0.join("sample/plugin.json");
        let mut m = manifest();
        m["runtime"]["limits"] = json!({"fuel":10_000_000,"memory_mib":memory_mib,"host_calls":300,"deadline_ms":5000});
        std::fs::write(&path, m.to_string()).unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
        let before = s.doc.to_json();
        let undo = s.undo.len();
        let inspection = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap();
        assert_eq!(inspection["within_host_limits"], false);
        assert_eq!(inspection["host_limits"]["max_host_calls"], 256);
        let refusal = f.run(&mut s).unwrap_err();
        assert_eq!(refusal.host_error(), Some(&HostError::OverCeiling { limit: "host_calls".into(), requested: 300, allowed: 256 }));
        assert!(refusal.to_string().contains("max_host_calls in the --plugin-limits file"));
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);

        s.plugin_limits = serde_json::from_value(json!({"max_host_calls":300})).unwrap();
        m["runtime"]["limits"]["deadline_ms"] = json!(80000);
        std::fs::write(&path, m.to_string()).unwrap();
        let requested = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap();
        let refusal = f.run(&mut s).unwrap_err();
        assert_eq!(refusal.host_error(), Some(&HostError::OverCeiling { limit: "deadline_ms".into(), requested: 80000, allowed: 30000 }));
        assert!(refusal.to_string().contains("max_deadline_ms in the --plugin-limits file"));
        s.plugin_limits = serde_json::from_value(json!({"max_host_calls":300,"max_deadline_ms":80000})).unwrap();
        let approved = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap();
        assert_eq!(approved["within_host_limits"], true);
        assert_eq!(approved["approval"], requested["approval"], "the user's ceilings never change the approved package");
        s.execute("plugin.run", &json!({"path":f.path(),"approval":approved["approval"],"entry":"make"})).unwrap();
        assert_eq!(s.doc.features.len(), 301, "all 300 commands ran");
        assert_eq!(s.undo.len(), undo + 1);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.to_json(), before, "one undo removes the entire plugin edit");

        for (field, requested) in [("host_calls", 301), ("deadline_ms", 80001)] {
            let mut changed = m.clone();
            changed["runtime"]["limits"][field] = json!(requested);
            std::fs::write(&path, changed.to_string()).unwrap();
            let inspection = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap();
            assert_ne!(inspection["approval"], approved["approval"], "{field} is covered by approval");
            assert!(s.execute("plugin.run", &json!({"path":f.path(),"approval":approved["approval"],"entry":"make"})).is_err());
            assert_eq!(s.doc.to_json(), before);
        }

        // A plugin that keeps its default call request is stopped on call 257 and discards
        // its earlier successful native commands, even when it ignores the host's refusal.
        m["runtime"]["limits"].as_object_mut().unwrap().remove("host_calls");
        std::fs::write(&path, m.to_string()).unwrap();
        let refusal = f.run(&mut s).unwrap_err();
        assert_eq!(refusal.host_error(), Some(&HostError::Exhausted { limit: "host_calls".into(), allowed: 256 }));
        assert!(refusal.to_string().contains("runtime.limits.host_calls"));
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo);
    }
    #[test]
    fn larger_declared_budgets_need_user_ceilings_and_exact_content_approval() {
        let f = Fixture::new("call $box i32.const 2048 memory.grow i32.const -1 i32.eq if unreachable end");
        let path = f.0.join("sample/plugin.json");
        let mut m = manifest();
        m["runtime"]["limits"] = json!({"fuel":200_000_000_000_u64,"memory_mib":256,"deadline_ms":5000});
        std::fs::write(&path, m.to_string()).unwrap();
        let mut s = Session::default();
        let inspection = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap();
        assert_eq!(inspection["within_host_limits"], false);
        assert_eq!(inspection["host_limits"]["max_memory_mib"], 128);
        let refusal = "Sample: it asks for 200000000000 fuel, and plugins may use 100000000000. Install the plugin again and allow its fuel request, or raise Max plugin fuel in Preferences › Plugins (in solidcraft-cli, max_fuel in the --plugin-limits file).";
        assert_eq!(inspection["limits_error"], refusal);
        let before = s.doc.to_json();
        let error = f.run(&mut s).unwrap_err();
        assert_eq!(error.to_string(), refusal);
        assert_eq!(error.host_error(), Some(&HostError::OverCeiling { limit: "fuel".into(), requested: 200_000_000_000, allowed: 100_000_000_000 }));
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty());
        s.plugin_limits = HostLimits { max_fuel: 200_000_000_000, max_memory_mib: 256, ..Default::default() };
        let approved = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap();
        assert_eq!(approved["within_host_limits"], true);
        assert_eq!(approved["approval"], inspection["approval"], "approval pins the exact request; a ceiling change never changes its budget");
        f.run(&mut s).unwrap();
        assert_eq!(s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"], 24.);
        assert_eq!(s.undo.len(), 1);
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.to_json(), before);
        // Even the largest u64 budget reaches Wasmtime exactly; a new request needs new approval.
        m["runtime"]["limits"]["fuel"] = json!(u64::MAX);
        std::fs::write(&path, m.to_string()).unwrap();
        s.plugin_limits.max_fuel = u64::MAX;
        assert!(s.execute("plugin.run", &json!({"path":f.path(),"approval":approved["approval"],"entry":"make"})).is_err());
        assert_eq!(s.doc.to_json(), before);
        f.run(&mut s).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.to_json(), before);
        // Reducing the host policy blocks a previously reviewed package.
        s.plugin_limits = HostLimits::default();
        assert!(f.run(&mut s).is_err());
        assert_eq!(s.doc.to_json(), before);
    }
    #[test]
    fn approved_fuel_runs_without_changing_other_plugins_default_limit() {
        let f = Fixture::new("call $box");
        let path = f.0.join("sample/plugin.json");
        let mut m = manifest();
        let fuel = 10_000_000_000_000_u64;
        m["runtime"]["limits"]["fuel"] = json!(fuel);
        std::fs::write(&path, m.to_string()).unwrap();
        let mut s = Session::default();
        let installed = f.install(&mut s, json!({"fuel":fuel}));
        let inspection = s.execute("plugin.inspect", &json!({"path":installed})).unwrap();
        assert_eq!(inspection["within_host_limits"], true);
        s.execute("plugin.run", &json!({"path":installed,"approval":inspection["approval"],"entry":"make"})).unwrap();
        assert_eq!(s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"], 24.);
        m["runtime"]["limits"]["fuel"] = json!(fuel - 1);
        std::fs::write(Path::new(&installed).join("plugin.json"), m.to_string()).unwrap();
        let changed = s.execute("plugin.inspect", &json!({"path":installed})).unwrap();
        assert_eq!(changed["within_host_limits"], false);
        assert!(s.execute("plugin.run", &json!({"path":installed,"approval":changed["approval"],"entry":"make"})).is_err());
        // An omitted limits object still uses the manifest's default fuel under Max plugin fuel.
        m["runtime"].as_object_mut().unwrap().remove("limits");
        std::fs::write(&path, m.to_string()).unwrap();
        let installed = f.install(&mut s, json!({}));
        let approval = read_package(&installed).unwrap().approval;
        assert_eq!(host_limits_for(&s, "sample", &approval).max_fuel, HostLimits::default().max_fuel);
        s.execute("plugin.run", &json!({"path":installed,"approval":approval,"entry":"make"})).unwrap();
    }

    #[test]
    fn a_plugin_prepared_under_an_old_host_policy_is_not_adopted() {
        for command in ["plugin.run", "PLUGIN.RUN"] {
            let f = Fixture::new("call $box");
            let mut s = Session::default();
            let i = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap();
            let params = json!({"path":f.path(),"approval":i["approval"],"entry":"make"});
            let prepared = s.scratch().compute_commands(&[(command.into(), params)], None).unwrap();
            assert!(prepared.is_current(&s));
            s.plugin_limits.max_memory_mib = 512;
            assert!(!prepared.is_current(&s));
            let before = s.doc.to_json();
            assert!(s.accept_commands(prepared).is_err());
            assert_eq!(s.doc.to_json(), before);
            assert!(s.undo.is_empty());
        }
    }
    #[test]
    fn worker_settings_publish_only_on_current_acceptance_and_conflicts_reject_the_design() {
        let f = Fixture::new("");
        let settings = f.0.join("settings");
        let mut manifest = manifest();
        manifest["capabilities"] = json!(["commands@0.2", "user-storage@0.1"]);
        std::fs::write(f.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        let code = "i32.const 512 i32.const 5 i32.const 2048 i32.const 2 i32.const 128 call $set";
        let source = include_str!("../../../craft-plugin-wasm/src/user_storage_fixture.wat").replace("__CODE__", code);
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
        let mut session = Session::default();
        session.plugin_state.user.user_settings_dir = Some(settings.clone());
        let approval = session.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        let calls = vec![
            ("plugin.run".into(), json!({"path":f.path(),"approval":approval,"entry":"make","params":{}})),
            ("solid.box".into(), json!({"length":2,"width":3,"height":4})),
        ];
        session.preview(&calls).unwrap();
        assert!(user_storage::load(&settings, "sample").unwrap().is_empty(), "preview is not acceptance");
        let cancelled = session.scratch().compute_commands(&calls, None).unwrap();
        assert!(user_storage::load(&settings, "sample").unwrap().is_empty());
        drop(cancelled);
        let stale = session.scratch().compute_commands(&calls, None).unwrap();
        session.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
        let before = session.doc.clone();
        assert!(session.accept_commands(stale).is_err());
        assert!(std::sync::Arc::ptr_eq(&before, &session.doc));
        assert!(user_storage::load(&settings, "sample").unwrap().is_empty());
        let conflict = session.scratch().compute_commands(&calls, None).unwrap();
        user_storage::save(&settings, "sample", &BTreeMap::from([("external".into(), json!(true))])).unwrap();
        let undo = session.undo.len();
        let error = session.accept_commands(conflict).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::UserStorageConflict { .. })), "{error}");
        assert!(std::sync::Arc::ptr_eq(&before, &session.doc));
        assert_eq!(session.undo.len(), undo);
        assert_eq!(user_storage::load(&settings, "sample").unwrap(), BTreeMap::from([("external".into(), json!(true))]));
        let accepted = session.scratch().compute_commands(&calls, None).unwrap();
        assert_eq!(user_storage::load(&settings, "sample").unwrap().len(), 1);
        session.accept_commands(accepted).unwrap();
        assert_eq!(user_storage::load(&settings, "sample").unwrap()["hinge"], json!(42));
        assert_eq!(session.doc.features.len(), 2);
    }

    #[test]
    fn user_storage_component_runs_keep_settings_between_designs_without_undo_and_rollback_failures() {
        let f = Fixture::new("");
        let settings = f.0.join("settings");
        let mut m = manifest();
        m["capabilities"] = json!(["commands@0.2", "user-storage@0.1.0"]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let fixture = include_str!("../../../craft-plugin-wasm/src/user_storage_fixture.wat");
        let write = "i32.const 512 i32.const 5 i32.const 2048 i32.const 2 i32.const 128 call $set";
        let put_component = |code: &str| {
            std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(fixture.replace("__CODE__", code)).unwrap()).unwrap();
        };
        let mut first = Session::new(solidcraft_doc::Document::new("First design"));
        first.plugin_state.user.user_settings_dir = Some(settings.clone());
        let before = first.doc.clone();
        put_component(write);
        f.run(&mut first).unwrap();
        assert!(std::sync::Arc::ptr_eq(&before, &first.doc) && first.undo.is_empty());
        assert!(first.doc.plugin_data.is_empty());
        drop(first);
        let mut second = Session::new(solidcraft_doc::Document::new("Another design"));
        second.plugin_state.user.user_settings_dir = Some(settings.clone());
        put_component("i32.const 512 i32.const 5 i32.const 128 call $get i32.const 132 i32.load i32.const 1 i32.ne if unreachable end");
        f.run(&mut second).unwrap();
        assert_eq!(user_storage::load(&settings, "sample").unwrap()["hinge"], json!(42));
        put_component("i32.const 512 i32.const 5 i32.const 128 call $remove unreachable");
        assert!(f.run(&mut second).is_err());
        assert_eq!(user_storage::load(&settings, "sample").unwrap()["hinge"], json!(42));
        m["runtime"]["entries"] = json!([{"name":"make","effect":"read","input_schema":{"type":"object"}}]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        put_component(write);
        assert!(matches!(f.run(&mut second).unwrap_err().host_error(), Some(HostError::PermissionDenied { .. })));
        assert!(second.undo.is_empty() && second.doc.plugin_data.is_empty());
        assert_eq!(user_storage::load(&settings, "sample").unwrap()["hinge"], json!(42));
        // A second plugin with the identical guest component cannot read the first one's key.
        let other = f.0.join("other");
        std::fs::create_dir_all(&other).unwrap();
        m["id"] = json!("other");
        std::fs::write(other.join("plugin.json"), m.to_string()).unwrap();
        let missing = "i32.const 512 i32.const 5 i32.const 128 call $get i32.const 132 i32.load if unreachable end";
        std::fs::write(other.join("plugin.wasm"), wat::parse_str(fixture.replace("__CODE__", missing)).unwrap()).unwrap();
        let inspected = second.execute("plugin.inspect", &json!({"path":other})).unwrap();
        second.execute("plugin.run", &json!({"path":other,"approval":inspected["approval"],"entry":"make"})).unwrap();
        assert!(user_storage::load(&settings, "other").unwrap().is_empty());
    }

    #[test]
    fn component_edits_are_one_undo_step_and_reopen_without_the_plugin() {
        let f = Fixture::new("call $box call $box");
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
        let before = s.doc.to_json();
        let undo = s.undo.len();
        f.run(&mut s).unwrap();
        assert_eq!(s.doc.features.len(), 3);
        assert_eq!(s.undo.len(), undo + 1);
        assert_eq!(s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"], 72.);
        let saved = s.doc.to_json();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), undo, "one undo removes the entire plugin edit");
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc.to_json(), saved);
        assert_eq!(s.undo.len(), undo + 1);
        drop(f);
        let mut reopened = Session::new(solidcraft_doc::Document::from_json(&saved).unwrap());
        assert_eq!(reopened.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"], 72.);
    }
    #[test]
    fn plugin_own_undo_checks_top_owner_and_keeps_redo() {
        let f = Fixture::new("call $box");
        let mut s = Session::default();
        assert!(s.execute("plugin.undo_own", &json!({})).is_err());
        f.run(&mut s).unwrap();
        let made = s.doc.to_json();
        assert_eq!(s.undo.last().unwrap().plugin_owner.as_deref(), Some("sample"));
        assert!(undo_own(&mut s, "other").is_err());
        assert_eq!(s.doc.to_json(), made);
        s.open_drawing = Some(999);
        s.model_focus = true;
        undo_own(&mut s, "sample").unwrap();
        s.open_drawing = None;
        s.model_focus = false;
        assert!(s.doc.features.is_empty());
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc.to_json(), made);
        assert_eq!(s.undo.last().unwrap().plugin_owner.as_deref(), Some("sample"));
        s.execute("solid.box", &json!({"length": 2, "width": 3, "height": 4})).unwrap();
        let edited = s.doc.to_json();
        assert!(undo_own(&mut s, "sample").is_err());
        assert_eq!(s.doc.to_json(), edited);
    }

    /// Settings saved by a run that undoes its own step are kept with the undo, and not when it is
    /// refused.
    #[test]
    fn settings_of_a_run_that_undoes_its_own_step_go_with_the_undo() {
        let f = Fixture::new("call $box");
        let settings = f.0.join("settings");
        let mut s = Session::default();
        s.plugin_state.user.user_settings_dir = Some(settings.clone());
        f.run(&mut s).unwrap();
        s.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
        let mut manifest = manifest();
        manifest["capabilities"] = json!(["commands@0.2", "user-storage@0.1"]);
        std::fs::write(f.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        let code = "i32.const 512 i32.const 5 i32.const 2048 i32.const 2 i32.const 128 call $set";
        let source = include_str!("../../../craft-plugin-wasm/src/user_storage_fixture.wat").replace("__CODE__", code);
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
        let approval = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        let calls = vec![("plugin.run".into(), json!({"path":f.path(),"approval":approval,"entry":"make","params":{}}))];
        let undoing = |s: &Session| {
            let mut prepared = s.scratch().compute_commands(&calls, None).unwrap();
            prepared.computed.plugin_state.pending_own_undo = Some("sample".into());
            assert!(prepared.undoes_own_step());
            prepared
        };
        let prepared = undoing(&s);
        let error = s.accept_commands(prepared).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::CommandFailed { .. })), "{error}");
        assert!(user_storage::load(&settings, "sample").unwrap().is_empty());
        assert_eq!(s.doc.features.len(), 2);
        s.execute("edit.undo", &json!({})).unwrap();
        let prepared = undoing(&s);
        s.accept_commands(prepared).unwrap();
        assert!(s.doc.features.is_empty());
        assert_eq!(user_storage::load(&settings, "sample").unwrap()["hinge"], json!(42));
    }

    /// A finished run says what it used of its budgets, so an author sees the headroom before a
    /// heavier input fails (#26189). Until then only a run that trapped reported its fuel.
    #[test]
    fn a_finished_run_reports_what_it_used_of_each_budget() {
        let mut s = Session::default();
        let one = Fixture::new("call $box").run(&mut s).unwrap()["usage"].clone();
        let two = Fixture::new("call $box call $box").run(&mut s).unwrap()["usage"].clone();
        let figure = |usage: &Value, name: &str| usage[name].as_u64().unwrap_or_else(|| panic!("no {name} in {usage}"));
        for usage in [&one, &two] {
            assert_eq!((figure(usage, "fuel_limit"), figure(usage, "host_calls_limit")), (100_000, 256), "the manifest's budgets: {usage}");
            assert!(figure(usage, "fuel_consumed") > 0 && figure(usage, "fuel_consumed") < 100_000, "{usage}");
            // The fixture's memory is one 64 KiB page, of the 1 MiB the manifest asks for.
            assert_eq!((figure(usage, "memory_peak_bytes"), figure(usage, "memory_limit_bytes")), (65_536, 1_048_576), "{usage}");
            assert!(figure(usage, "running_ms") < 5000 && figure(usage, "deadline_ms") == 5000, "{usage}");
        }
        // A plugin whose memory starts at three pages reports three pages.
        let fixture = Fixture::new("call $box");
        std::fs::write(fixture.0.join("sample/plugin.wasm"), component_with_memory_pages("call $box", 3)).unwrap();
        assert_eq!(fixture.run(&mut s).unwrap()["usage"]["memory_peak_bytes"], 3 * 65_536);
        assert_eq!((figure(&one, "host_calls"), figure(&two, "host_calls")), (1, 2));
        assert!(figure(&two, "fuel_consumed") > figure(&one, "fuel_consumed"), "a second command costs fuel: {one} then {two}");
    }
    #[test]
    fn component_file_reads_and_writes_need_a_host_grant_even_when_declared() {
        for write in [false, true] {
            for declared in [false, true] {
                let f = Fixture::new("call $box");
                let secret = f.0.join("sample/secret.txt");
                std::fs::write(&secret, b"private contents").unwrap();
                std::fs::write(f.0.join("sample/plugin.wasm"), file_component(write)).unwrap();
                if declared {
                    let mut m = manifest();
                    m["runtime"]["permissions"] = json!({"files":[{"name":"project","read":true,"write":true}]});
                    std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
                }
                let mut s = Session::default();
                s.execute("solid.box", &json!({"length":1,"width":2,"height":3})).unwrap();
                let before = s.doc.to_json();
                let history = (s.undo.len(), s.redo.len());
                assert!(s.plugin_state.file_grants.is_empty());
                let error = f.run(&mut s).unwrap_err();
                let expected = if write { "files.write:project" } else { "files.read:project" };
                assert!(
                    matches!(error.host_error(), Some(craft_plugin::HostError::PermissionDenied { permission }) if permission == expected),
                    "write={write}, declared={declared}: {error}"
                );
                assert_eq!(std::fs::read(&secret).unwrap(), b"private contents");
                assert_eq!(s.doc.to_json(), before);
                assert_eq!((s.undo.len(), s.redo.len()), history);
                assert_eq!(solidcraft_io::vfs::current_scope(), None);
            }
        }
    }
    fn sync_panels_for_test(session: &mut Session, fixture: &Fixture) {
        panels::register_package(session, &read_package(&fixture.path()).unwrap()).unwrap();
    }
    /// The ui fixture's describe reply with one workspace (`manufacture`: part, builtin browser, hooks `make`):
    /// the header at 3000 points at the record at 5000, whose strings and lists follow it.
    const WORKSPACE_DESCRIPTION: &str = concat!(
        r#"(data (i32.const 3000) "\01\00\00\00\1c\0c\00\00\01\00\00\00\88\13\00\00\01\00\00\00")"#,
        r#"(data (i32.const 5000) "\ec\13\00\00\0b\00\00\00\f8\13\00\00\0b\00\00\00\04\14\00\00\06\00\00\00\14\14\00\00\01\00\00\00"#,
        r#"\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\00\28\14\00\00\01\00\00\00"#,
        r#"\01\00\00\00\32\14\00\00\04\00\00\00\01\00\00\00\32\14\00\00\04\00\00\00")"#,
        r#"(data (i32.const 5100) "manufacture")(data (i32.const 5112) "Manufacture")(data (i32.const 5124) "wrench")(data (i32.const 5140) "\00")"#,
        r#"(data (i32.const 5144) "browser")(data (i32.const 5160) "\18\14\00\00\07\00\00\00")(data (i32.const 5170) "make")"#,
    );
    /// A ui@0.1 plugin whose `make` entry is read-only and runs `command` once, then posts to its panel.
    fn workspace_fixture(command: &str, args: &str) -> Fixture {
        workspace_fixture_running(command, args, "call $box")
    }
    /// The same plugin, whose entry runs `code` in place of its one command call.
    fn workspace_fixture_running(command: &str, args: &str, code: &str) -> Fixture {
        let fixture = Fixture::new("call $box");
        let mut manifest = workspace_manifest();
        manifest["runtime"]["commands"] = json!([command]);
        // Ordinary commands may have generous limits; hooks always narrow them without
        // invalidating approvals for the exact manifest and component on disk.
        manifest["runtime"]["limits"] = json!({"fuel":200_000_000_000_u64,"memory_mib":256,"deadline_ms":5000});
        manifest["runtime"]["ui"]["panels"] = json!([{"id":"jobs","title":"Jobs","zones":["bottom"],"layout":{"root":0,"nodes":[{"widget":{"table":{
            "bind":"/jobs","row_id":"id","columns":[{"key":"state","label":"state","unit":null}],"select":"single","on_select":"make","on_edit":"make"
        }}}]}}]);
        let (package, version) = API.split_once('@').unwrap();
        let source = include_str!("../../../craft-plugin-wasm/src/ui_fixture.wat")
            .replace("__PACKAGE__", package)
            .replace("__VERSION__", version)
            .replace("__COMMAND__", command)
            .replace("__COMMAND_LEN__", &command.len().to_string())
            .replace("__ARGS__", &args.replace('"', "\\22"))
            .replace("__ARGS_LEN__", &args.len().to_string())
            .replacen("      call $box\n      i32.const 6016", &format!("      {code}\n      i32.const 6016"), 1);
        assert!(source.contains(code), "the entry body is replaced");
        // describe must repeat the manifest's one workspace, so it points `workspaces` at a record in memory.
        let (empty, declared) = (r#"(data (i32.const 3000) "\01\00\00\00\1c\0c\00\00\01\00\00\00\00\00\00\00\00\00\00\00")"#, WORKSPACE_DESCRIPTION);
        assert!(source.contains(empty), "the fixture describes no workspace");
        let source = source.replacen(empty, declared, 1);
        std::fs::write(fixture.0.join("sample/plugin.json"), manifest.to_string()).unwrap();
        std::fs::write(fixture.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
        fixture
    }
    #[test]
    fn workspace_enter_and_exit_hooks_read_without_adopting_session_state() {
        let f = workspace_fixture("document.inspect", "{}");
        let mut session = Session::default();
        session.execute("solid.box", &json!({"length":1,"width":2,"height":3})).unwrap();
        let package = read_package(&f.path()).unwrap();
        session.plugin_state.grants.insert("sample".into(), Grants { package_hash: Some(package.approval.clone()), ..Default::default() });
        let before = session.doc.clone();
        let state = session.plugin_state.clone();
        let history = (session.undo.len(), session.redo.len());
        let camera = session.camera;
        let token = session.design_token();
        for entering in [true, false] {
            let (result, _) = run_workspace_hook(&mut session, read_package(&f.path()).unwrap(), "manufacture", entering).unwrap();
            assert!(result.sketch_exits.is_empty() && result.view.is_none());
            assert!(std::sync::Arc::ptr_eq(&session.doc, &before));
            assert_eq!(session.plugin_state, state, "the hook's panel data and grants stay in its scratch session");
            assert_eq!((session.undo.len(), session.redo.len()), history);
            assert_eq!(session.camera, camera);
            assert_eq!(session.design_token(), token);
        }
    }

    #[test]
    fn a_fixed_budget_entry_that_runs_out_of_fuel_does_not_advise_the_preference() {
        // A listener and a workspace hook each have a fuel budget of 1,000,000 that no preference or
        // install approval raises, so the message must not send the user to Max plugin fuel.
        let fixed = |text: &str, what: &str| {
            assert!(text.contains("1,000,000"), "{what}: {text}");
            assert!(text.contains("fixed budget"), "{what}: {text}");
            assert!(!text.contains("Preferences"), "{what}: {text}");
            assert!(!text.contains("Max plugin fuel"), "{what}: {text}");
            assert!(!text.contains("when you install it"), "{what}: {text}");
        };
        let f = workspace_fixture_running("document.inspect", "{}", "(loop $forever br $forever)");
        let mut session = Session::default();
        let error = run_workspace_hook(&mut session, read_package(&f.path()).unwrap(), "manufacture", true).unwrap_err();
        fixed(&error.to_string(), "workspace hook");

        let path = f.0.join("sample/plugin.json");
        let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        m["capabilities"].as_array_mut().unwrap().push(json!("panel-on-show@0.1"));
        m["runtime"]["ui"]["panels"][0]["on_show"] = json!("make");
        std::fs::write(&path, m.to_string()).unwrap();
        f.install(&mut session, json!({}));
        sync_panels(&mut session);
        panel_shown(&mut session, "sample", "jobs");
        fixed(&session.plugin_state.listener_failures["sample"], "panel opening hook");

        let f = Fixture::new("(loop $forever br $forever)");
        let mut m = manifest();
        m["capabilities"] = json!(["commands@0.2", "design@0.1"]);
        m["runtime"]["commands"] = json!([]);
        m["runtime"]["limits"] = json!({"fuel":200_000_000_000_u64,"memory_mib":64,"deadline_ms":5000});
        m["runtime"]["entries"] = json!([{"name":"refresh","effect":"read","input_schema":{"type":"object"}}]);
        m["runtime"]["listeners"] = json!([{"entry":"refresh","on":["design.changed"]}]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        f.install(&mut s, json!({}));
        let token = s.design_token();
        design_changed(&mut s, Some(token));
        fixed(&s.plugin_state.listener_failures["sample"], "listener");
    }

    /// The fuel a workspace hook's stop names depends on what bound its budget: the preference, the
    /// manifest's own request, or the 1,000,000 cap that neither of them raises.
    fn workspace_hook_fuel_stop(max_fuel: Option<u64>, request: Option<u64>) -> (crate::EngineError, String) {
        let f = workspace_fixture_running("document.inspect", "{}", "(loop $forever br $forever)");
        if let Some(request) = request {
            let path = f.0.join("sample/plugin.json");
            let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            m["runtime"]["limits"]["fuel"] = json!(request);
            std::fs::write(path, m.to_string()).unwrap();
        }
        let mut session = Session::default();
        if let Some(max_fuel) = max_fuel {
            session.plugin_limits.max_fuel = max_fuel;
        }
        let error = run_workspace_hook(&mut session, read_package(&f.path()).unwrap(), "manufacture", true).unwrap_err();
        let text = error.to_string();
        (error, text)
    }

    #[test]
    fn a_hook_stopped_by_a_lowered_preference_still_advises_raising_it() {
        let (_, text) = workspace_hook_fuel_stop(Some(500_000), None);
        assert!(text.contains("all 500,000 fuel"), "{text}");
        assert!(text.contains("Max plugin fuel"), "{text}");
        assert!(!text.contains("fixed budget"), "{text}");
    }

    #[test]
    fn a_hook_stopped_by_a_small_manifest_request_advises_raising_the_request() {
        let (_, text) = workspace_hook_fuel_stop(None, Some(200_000));
        assert!(text.contains("all 200,000 fuel"), "{text}");
        assert!(text.contains("raise runtime.limits"), "{text}");
        assert!(!text.contains("fixed budget"), "{text}");
    }

    #[test]
    fn a_fixed_budget_fuel_stop_stays_a_plugin_failure() {
        // Callers and the usage counter tell plugin failures apart by the variant and its host error.
        let (error, text) = workspace_hook_fuel_stop(None, None);
        assert!(text.contains("fixed budget"), "{text}");
        assert!(matches!(error, crate::EngineError::PluginFailed(_)), "{error:?}");
        assert!(matches!(error.host_error(), Some(HostError::Exhausted { limit, allowed: 1_000_000 }) if limit == "fuel"), "{error:?}");
    }

    #[test]
    fn workspace_hooks_stop_at_the_fuel_and_memory_caps() {
        for (code, diagnostic) in [("(loop $forever br $forever)", "1,000,000 fuel"), ("i32.const 10000 memory.grow drop", "32 MiB")] {
            let f = workspace_fixture_running("document.inspect", "{}", code);
            let mut session = Session::default();
            let before = session.doc.clone();
            let token = session.design_token();
            let error = run_workspace_hook(&mut session, read_package(&f.path()).unwrap(), "manufacture", true).unwrap_err();
            assert!(error.to_string().contains(diagnostic), "{code}: {error}");
            assert!(std::sync::Arc::ptr_eq(&session.doc, &before));
            assert_eq!(session.design_token(), token);
        }
    }

    #[test]
    fn workspace_hooks_run_under_the_one_second_deadline() {
        // The fuel cap ends any guest loop in milliseconds, so the deadline is checked where it is
        // set: a package asking for minutes still gets one second, and a smaller ask is kept.
        let long = Limits { fuel: u64::MAX, memory_mib: 256, deadline_ms: 600_000, stack_kib: None, ..Limits::default() };
        assert_eq!(workspace_hook_limits(&long, HostLimits::default()).deadline_ms, 1000);
        assert_eq!(workspace_hook_limits(&Limits { deadline_ms: 50, ..long }, HostLimits::default()).deadline_ms, 50);
    }

    #[test]
    fn workspace_hooks_write_no_file_through_a_granted_folder() {
        // The guest's own write-file: an edit entry, so only the stripped write grant stands in the way.
        let f = Fixture::new("");
        let mut m = manifest();
        m["runtime"]["permissions"] = json!({"files":[{"name":"project","read":true,"write":true}]});
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        std::fs::write(f.0.join("sample/plugin.wasm"), file_component(true)).unwrap();
        let package = read_package(&f.path()).unwrap();
        let mut session = Session::default();
        session.plugin_state.grants.insert(
            "sample".into(),
            Grants {
                package_hash: Some(package.approval.clone()),
                folders: vec![FileGrant { name: "project".into(), folder: f.0.join("sample"), read: true, write: true }],
                ..Default::default()
            },
        );
        let state = session.plugin_state.clone();
        let error = run_package(&mut session.scratch(), package, "make", &json!({}), None, true).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { permission }) if permission.starts_with("files.write")), "{error}");
        assert!(!f.0.join("sample/secret.txt").exists());
        assert_eq!(session.plugin_state, state);
        // The same call without the hook flag does write: the refusal comes from the flag.
        let package = read_package(&f.path()).unwrap();
        let mut scratch = session.scratch();
        run_package(&mut scratch, package, "make", &json!({}), None, false).unwrap();
        assert!(f.0.join("sample/secret.txt").exists());
    }

    #[test]
    fn workspace_hooks_refuse_a_grouped_read_command_that_writes_a_file() {
        let f = workspace_fixture("file.export", r#"{"path":"hook-export.step","format":"step"}"#);
        let mut m: Value = serde_json::from_slice(&std::fs::read(f.0.join("sample/plugin.json")).unwrap()).unwrap();
        m["runtime"]["permissions"] = json!({"command_groups":["file"],"files":[{"name":"project","read":true,"write":true}]});
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let package = read_package(&f.path()).unwrap();
        let mut session = Session::default();
        session.execute("solid.box", &json!({"length":1,"width":2,"height":3})).unwrap();
        session.plugin_state.grants.insert(
            "sample".into(),
            Grants {
                package_hash: Some(package.approval.clone()),
                command_groups: BTreeSet::from(["file".into()]),
                folders: vec![FileGrant { name: "project".into(), folder: f.0.join("sample"), read: true, write: true }],
                ..Default::default()
            },
        );
        let error = run_workspace_hook(&mut session, package, "manufacture", true).unwrap_err();
        // Refused either as a file-writing command from a hook or, since `file.export` is an
        // edit command, as an edit from a read entry: in both cases nothing is written.
        let text = error.to_string();
        assert!(text.contains("from a workspace hook") || text.contains("from read entry"), "{error}");
        assert!(!f.0.join("sample/hook-export.step").exists());
    }

    #[test]
    fn a_failed_workspace_hook_leaves_plugin_state_and_grants_unchanged() {
        let f = workspace_fixture_running("document.inspect", "{}", "(loop $forever br $forever)");
        let package = read_package(&f.path()).unwrap();
        let mut session = Session::default();
        session.plugin_state.grants.insert("sample".into(), Grants { package_hash: Some(package.approval.clone()), ..Default::default() });
        let state = session.plugin_state.clone();
        assert!(run_workspace_hook(&mut session, package, "manufacture", true).is_err());
        assert_eq!(session.plugin_state, state);
    }

    #[test]
    fn workspace_hooks_hand_back_only_their_panel_updates() {
        let f = workspace_fixture("document.inspect", "{}");
        let package = read_package(&f.path()).unwrap();
        let approval = package.approval.clone();
        let mut session = Session::default();
        session.plugin_state.grants.insert("sample".into(), Grants { package_hash: Some(approval.clone()), ..Default::default() });
        sync_panels_for_test(&mut session, &f);
        let doc = session.doc.clone();
        let (_, updates) = run_workspace_hook(&mut session, package, "manufacture", true).unwrap();
        assert_eq!((updates.plugin.as_str(), updates.approval.as_str()), ("sample", approval.as_str()));
        assert!(updates.data.contains_key("jobs"), "the hook filled its panel");
        assert!(session.plugin_panels().iter().all(|panel| panel.data.values().is_empty()), "nothing is adopted until the window asks");
        adopt_panel_updates(&mut session, updates.clone());
        session.merge_plugin_panel_data();
        assert_eq!(session.plugin_panels()[0].data.get("/jobs/0/state"), Some(&ui::UiValue::Text("ready".into())));
        assert!(std::sync::Arc::ptr_eq(&session.doc, &doc));
        // Updates for another approval of the package are dropped.
        let mut stale = updates;
        stale.approval = "other".into();
        session.plugin_state.panels.get_mut("sample").unwrap().data.get_mut("jobs").unwrap().clear_data();
        session.merge_plugin_panel_data();
        assert_eq!(session.plugin_panels()[0].data.get("/jobs/0/state"), None);
        adopt_panel_updates(&mut session, stale);
        session.merge_plugin_panel_data();
        assert_eq!(session.plugin_panels()[0].data.get("/jobs/0/state"), None, "another approval's updates are not adopted");
    }

    #[test]
    fn workspace_hooks_refuse_design_edits() {
        let f = workspace_fixture("solid.box", r#"{"length":2,"width":3,"height":4}"#);
        let mut session = Session::default();
        let before = session.doc.clone();
        let token = session.design_token();
        let error = run_workspace_hook(&mut session, read_package(&f.path()).unwrap(), "manufacture", true).unwrap_err();
        assert!(error.to_string().contains("edit command solid.box from read entry"), "{error}");
        assert!(std::sync::Arc::ptr_eq(&session.doc, &before));
        assert_eq!(session.design_token(), token);
        assert!(session.undo.is_empty() && session.redo.is_empty());
    }

    #[test]
    fn nested_plugin_failure_restores_the_callers_session_token_and_authored_bytes() {
        let f = Fixture::new("call $box unreachable");
        let mut s = Session::default();
        let token = s.design_token();
        let before = s.doc.to_json();
        assert!(f.run(&mut s).is_err());
        assert_eq!(s.design_token(), token);
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty() && s.redo.is_empty());
    }

    #[test]
    fn traps_fuel_memory_and_denied_calls_leave_design_and_history_untouched() {
        for (code, diagnostic) in [
            ("call $box unreachable", "trap=UnreachableCodeReached"),
            ("call $box i32.const 8 i32.const 1 i32.store", "entry result is not JSON"),
            (
                "call $box (loop $forever br $forever)",
                "Sample: This plugin used all 100,000 fuel allowed. It asks for 100,000. Ask the plugin author to raise runtime.limits in its manifest, then reinstall the plugin and approve the new request.",
            ),
            ("call $box i32.const 10000 memory.grow drop", "Sample: This plugin needed more than the 1 MiB of memory allowed. It asks for 1."),
            ("call $box i32.const -1 i32.load drop", "trap=MemoryOutOfBounds"),
            ("call $box i32.const 1 i32.const 0 i32.div_u drop", "trap=IntegerDivisionByZero"),
            ("call $box i32.const 2048 i32.const 11 i32.const 1024 i32.const 33 i32.const 0 call $run", "not granted"),
            (
                "call $box i32.const 2048 i32.const 11 i32.const 1024 i32.const 33 i32.const 0 call $run i32.const 0 i32.const 0 i32.store i32.const 4 i32.const 1024 i32.store i32.const 8 i32.const 33 i32.store",
                "not granted",
            ),
        ] {
            let f = Fixture::new(code);
            let mut s = Session::default();
            s.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
            s.execute("edit.undo", &json!({})).unwrap();
            let before = s.doc.to_json();
            let history = (s.undo.len(), s.redo.len());
            let message = f.run(&mut s).unwrap_err().to_string();
            assert!(message.contains(diagnostic), "{code}: {message}");
            assert!(message.starts_with("Sample"), "a plugin's failure names it first: {message}");
            assert_eq!(s.doc.to_json(), before, "{code}");
            assert_eq!((s.undo.len(), s.redo.len()), history, "{code}");
            assert_eq!(s.active_sketch, None);
            assert_eq!(solidcraft_io::vfs::current_scope(), None);
        }
    }
    /// A plugin that logs a line and then panics or traps keeps that line: it is all its author
    /// gets (#26185). The full log stays in the failure and the message shows its last lines.
    #[test]
    fn a_trapping_plugin_keeps_the_lines_it_logged_before_it_stopped() {
        let f = Fixture::new("call $box");
        std::fs::write(f.0.join("sample/plugin.wasm"), log_then_trap("entry", "execute")).unwrap();
        let mut s = Session::default();
        let error = f.run(&mut s).unwrap_err();
        let text = error.to_string();
        assert!(text.starts_with("Sample"), "{text}");
        assert!(text.contains("trap=UnreachableCodeReached"), "{text}");
        assert!(text.ends_with("The last lines the plugin logged before it stopped:\nerror: LOGGED: about to stop"), "{text}");
        let crate::EngineError::PluginFailed(failure) = error else { panic!("not a plugin failure: {text}") };
        assert_eq!(
            failure.messages,
            vec![crate::schema::plugin::PluginMessage { level: craft_plugin::LogLevel::Error, message: "LOGGED: about to stop".into() }]
        );

        // A plugin that logged nothing keeps the message it had.
        let quiet = Fixture::new("call $box unreachable").run(&mut Session::default()).unwrap_err().to_string();
        assert!(!quiet.contains("logged"), "{quiet}");
    }

    /// Only the last three lines are shown, oldest first, and a long line is cut short.
    #[test]
    fn a_plugin_failure_shows_only_the_last_few_logged_lines() {
        let line = |message: String| crate::schema::plugin::PluginMessage { level: craft_plugin::LogLevel::Info, message };
        let mut lines: Vec<_> = (1..=5).map(|n| line(format!("step {n}"))).collect();
        lines.push(line("é".repeat(250)));
        let error = messages::with_log(HostError::Trap { reason: "wasm `unreachable`".into() }, lines);
        let crate::EngineError::PluginFailed(failure) = messages::named_with_limits("Gears", None, false, None)(error) else { panic!() };
        assert_eq!(failure.plugin, "Gears");
        assert_eq!(failure.messages.len(), 6, "the failure keeps every line");
        let text = failure.text();
        let shown = text.split_once("before it stopped:\n").unwrap().1;
        assert_eq!(shown, format!("info: step 4\ninfo: step 5\ninfo: {}…", "é".repeat(200)));
        // A cancel stays a cancel, whatever was logged.
        assert!(matches!(messages::with_log(HostError::Cancelled, vec![line("x".into())]), crate::EngineError::Plugin(HostError::Cancelled)));
    }
    #[test]
    fn a_granted_component_reads_only_the_evaluated_mesh_and_preserves_history() {
        let f = Fixture::new("call $box");
        let template = component_template();
        let old_args = r#"{\22length\22:2,\22width\22:3,\22height\22:4}"#;
        assert!(template.contains(old_args));
        assert_eq!(template.matches("i32.const 9\n").count(), 1);
        assert_eq!(template.matches("i32.const 33\n").count(), 1);
        let wat = template
            .replace("      call $box\n      call $box\n", "      call $box\n")
            .replace("solid.box", "model.mesh")
            .replace(old_args, r#"{\22body\22:\22Box\22}"#)
            .replace("i32.const 9\n", "i32.const 10\n")
            .replace("i32.const 33\n", "i32.const 14\n");
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(wat).unwrap()).unwrap();
        let mut m = manifest();
        m["runtime"]["commands"] = json!(["model.mesh"]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":2,"width":3,"height":4,"body_name":"Box"})).unwrap();
        let before = s.doc.to_json();
        let history = (s.undo.len(), s.redo.len());
        let result = f.run(&mut s).unwrap();
        assert_eq!(result["result"]["frame"], "component-local-mm");
        assert!(!result["result"]["triangles"].as_array().unwrap().is_empty());
        assert_eq!(s.doc.to_json(), before);
        assert_eq!((s.undo.len(), s.redo.len()), history);
    }

    #[test]
    fn approval_binds_exact_bytes_and_disabled_plugins_never_execute() {
        let f = Fixture::new("call $box");
        let mut s = Session::default();
        let inspected = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap();
        let args = json!({"path":f.path(),"approval":inspected["approval"],"entry":"make"});
        let path = f.0.join("sample/plugin.json");
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.push(b' ');
        std::fs::write(&path, bytes).unwrap();
        assert!(s.execute("plugin.run", &args).unwrap_err().to_string().contains("approval"));
        s.disabled_plugins.insert("sample".into());
        assert!(f.run(&mut s).unwrap_err().to_string().contains("disabled"));
        assert!(s.doc.features.is_empty());
        solidcraft_io::vfs::scoped(Some(Default::default()), || {
            assert!(s.execute("plugin.inspect", &json!({"path":f.path()})).is_err());
        });
    }

    #[test]
    fn net_manifest_permission_is_refused_before_execution() {
        let f = Fixture::new("call $box");
        let mut m = manifest();
        m["runtime"]["permissions"] = json!({"net":true});
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        let before = s.doc.to_json();
        let error = f.run(&mut s).unwrap_err();
        assert!(matches!(error.host_error(), Some(craft_plugin::HostError::PermissionDenied { permission }) if permission == "net"));
        assert_eq!(s.doc.to_json(), before);
        assert!(s.undo.is_empty());
    }

    #[test]
    fn sockets_and_http_imports_are_absent_from_the_linker() {
        let (package, version) = API.split_once('@').unwrap();
        for import in [
            "wasi:sockets/network@0.2.0".to_string(),
            "wasi:http/outgoing-handler@0.2.0".into(),
            format!("{package}/fetch@{version}"),
            "fetch".into(),
        ] {
            let f = Fixture::new("call $box");
            let template = component_template();
            let (prefix, _) = template.rsplit_once(')').unwrap();
            let wat = format!("{prefix}\n(type $network-type (instance))\n(import \"{import}\" (instance $network (type $network-type)))\n)");
            std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(wat).unwrap()).unwrap();
            let mut s = Session::default();
            let before = s.doc.to_json();
            let error = f.run(&mut s).unwrap_err();
            assert!(matches!(error.host_error(), Some(craft_plugin::HostError::PermissionDenied { .. })), "{import}: {error}");
            assert!(error.to_string().contains(&import), "{error}");
            assert_eq!(s.doc.to_json(), before);
            assert!(s.undo.is_empty());
        }
    }

    fn dialog_fixture(code: &str) -> Fixture {
        let f = Fixture::new("");
        let mut m = manifest();
        m["capabilities"] = json!(["commands@0.1", "dialog@0.1"]);
        m["runtime"]["entries"] = json!([{"name":"make","effect":"read","dialog_hook":true,"input_schema":{
        "type":"object","required":["width"],"properties":{
            "width":{"type":"number","minimum":1},
            "size":{"type":"string","oneOf":[{"const":"small"},{"const":"large"}]}
        }}}]);
        m["runtime"]["limits"] = json!({"fuel":10000000,"memory_mib":1,"deadline_ms":250});
        let reply = r#"{"width":{"default":24},"size":{"choices":["large"]}}"#;
        let bytes = include_str!("../../../craft-plugin-wasm/src/dialog_fixture.wat")
            .replace("__PACKAGE__", "craft:plugin")
            .replace("__VERSION__", "0.2.0")
            .replace("__HOOK_CODE__", code)
            .replace("__REPLY_LEN__", &reply.len().to_string())
            .replace("__REPLY__", &reply.replace('"', "\\22"));
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(bytes).unwrap()).unwrap();
        f
    }

    #[test]
    fn plugin_run_dialog_hook_fills_omissions_preserves_callers_and_rejects_narrowed_choices() {
        let f = dialog_fixture("");
        let mut s = Session::default();
        let approval = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        let args = |params: Value| json!({"path":f.path(),"approval":approval,"entry":"make","params":params});
        let tools = s.execute("plugin.tools", &json!({"name":"sample.make"})).unwrap();
        let schema = &tools["tools"][0]["input_schema"];
        check_input(schema, &json!({})).unwrap();
        assert!(schema.get("required").is_none(), "MCP accepts omitted keys for hook defaults");
        assert_eq!(s.execute("sample.make", &json!({"approval":approval,"params":{}})).unwrap()["result"]["width"], 24);
        assert_eq!(s.execute("plugin.run", &args(json!({}))).unwrap()["result"]["width"], 24);
        assert_eq!(s.execute("plugin.run", &args(json!({"width":12}))).unwrap()["result"]["width"], 12);
        let error = s.execute("plugin.run", &args(json!({"size":"small"}))).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::InvalidInput { field, .. }) if field == "params.size"), "{error}");
        assert!(s.undo.is_empty());
    }

    /// Hook code that runs `command` with `args` through `commands.run` and ignores the reply: the
    /// strings are stored at 2200 and 2400, below the realloc heap, and the result goes to 2600.
    fn hook_runs(command: &str, args: &str) -> String {
        let mut code = String::new();
        for (base, text) in [(2200, command), (2400, args)] {
            for (i, byte) in text.bytes().enumerate() {
                code.push_str(&format!("i32.const {} i32.const {byte} i32.store8\n", base + i));
            }
        }
        code + format!("i32.const 2200 i32.const {} i32.const 2400 i32.const {} i32.const 2600 call $run\n", command.len(), args.len()).as_str()
    }

    #[test]
    fn nested_dialog_hook_reads_callee_grants() {
        let expected = json!({"grants":{
            "clock":true,"command_groups":[],"folders":[],
            "capabilities":["commands@0.1","dialog@0.1"]
        }})
        .to_string();
        let mut code = hook_runs("plugin.own_grants", "{}");
        code.push_str("i32.const 2600 i32.load if unreachable end\n");
        code.push_str(&format!("i32.const 2608 i32.load i32.const {} i32.ne if unreachable end\n", expected.len()));
        for (offset, byte) in expected.bytes().enumerate() {
            code.push_str(&format!("i32.const 2604 i32.load i32.const {offset} i32.add i32.load8_u i32.const {byte} i32.ne if unreachable end\n"));
        }
        let f = dialog_fixture(&code);
        let path = f.0.join("sample/plugin.json");
        let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        m["runtime"]["commands"] = json!(["plugin.own_grants"]);
        m["runtime"]["permissions"] = json!({"clock":true});
        std::fs::write(path, m.to_string()).unwrap();
        let mut caller = Session::default();
        caller.plugin_state.ui_caller = Some("caller-a".into());
        caller.plugin_state.user.own_grants = Some(json!({"command_groups":["file"],"folders":[{"name":"private-a"}]}));
        let previous = caller.plugin_state.user.own_grants.clone();
        let reply = f.run(&mut caller).unwrap();
        assert_eq!(reply["result"]["width"], 24);
        assert_eq!(caller.plugin_state.ui_caller.as_deref(), Some("caller-a"));
        assert_eq!(caller.plugin_state.user.own_grants, previous);
        let package = read_package(&f.path()).unwrap();
        update_dialog(&Session::default(), &package, "make", &json!({}), &BTreeSet::new(), true).unwrap();
    }

    #[test]
    fn dialog_hook_starts_from_data_saved_by_a_previous_plugin_run() {
        // This tiny guest recognises the fixture's two-digit teeth setting in storage.get's
        // JSON reply and copies it into a width default. No data means the fallback is 12.
        let reply = r#"{"width":{"default":24},"size":{"choices":["large"]}}"#;
        let digits = 8192 + reply.find("24").unwrap();
        let mut code = String::from("(local $at i32) (local $end i32)\n");
        code.push_str(&hook_runs("storage.get", "{}"));
        code.push_str(&format!(
            "i32.const {digits} i32.const 12849 i32.store16
             i32.const 2600 i32.load if unreachable end
             i32.const 2604 i32.load local.tee $at
             i32.const 2608 i32.load i32.add local.set $end
             block $done loop $scan
               local.get $at i32.const 10 i32.add local.get $end i32.gt_u br_if $done
               local.get $at i64.load i64.const {} i64.eq
               if
                 i32.const {digits} local.get $at i32.const 8 i32.add i32.load16_u i32.store16
                 br $done
               end
               local.get $at i32.const 1 i32.add local.set $at
               br $scan
             end end",
            u64::from_le_bytes(*b"\"teeth\":"),
        ));
        let f = dialog_fixture(&code);
        let path = f.0.join("sample/plugin.json");
        let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        m["capabilities"] = json!(["commands@0.1", "dialog@0.1", "storage@0.1"]);
        m["runtime"]["data_format"] = json!(1);
        m["runtime"]["commands"] = json!(["storage.get"]);
        std::fs::write(&path, m.to_string()).unwrap();
        let mut s = Session::default();
        let package = read_package(&f.path()).unwrap();
        let empty = BTreeSet::new();
        assert_eq!(update_dialog(&s, &package, "make", &json!({}), &empty, false).unwrap().values["width"], 12);

        // A separate edit entry of the same plugin saves its settings in an ordinary run.
        let writer = Fixture::new("");
        let mut wm = manifest();
        wm["capabilities"] = json!(["commands@0.1", "storage@0.1"]);
        wm["runtime"]["data_format"] = json!(1);
        wm["runtime"]["commands"] = json!(["storage.set"]);
        std::fs::write(writer.0.join("sample/plugin.json"), wm.to_string()).unwrap();
        std::fs::write(writer.0.join("sample/plugin.wasm"), storage_component()).unwrap();
        writer.run(&mut s).unwrap();
        let before = (s.doc.to_json(), s.doc.plugin_data.clone(), s.undo.len());
        assert_eq!(update_dialog(&s, &package, "make", &json!({}), &empty, false).unwrap().values["width"], 24);
        let typed = BTreeSet::from(["width".into()]);
        assert_eq!(update_dialog(&s, &package, "make", &json!({"width":18}), &typed, false).unwrap().values["width"], 18);
        assert_eq!((s.doc.to_json(), s.doc.plugin_data.clone(), s.undo.len()), before);
    }

    /// #22038: a dialog hook runs as a read entry. It can list the components and read its own
    /// data, and a write is still refused.
    #[test]
    fn a_dialog_hook_lists_components_and_reads_its_own_data() {
        let code = hook_runs("component.list", r#"{"compact":true,"bodies":true}"#) + hook_runs("storage.get", "{}").as_str();
        let f = dialog_fixture(&code);
        let path = f.0.join("sample/plugin.json");
        let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        m["capabilities"] = json!(["commands@0.1", "dialog@0.1", "storage@0.1"]);
        m["runtime"]["data_format"] = json!(1);
        m["runtime"]["commands"] = json!(["component.list", "storage.get", "storage.set"]);
        std::fs::write(&path, m.to_string()).unwrap();
        let mut s = Session::default();
        s.execute("component.create", &json!({"name": "Bracket"})).unwrap();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();
        let before = s.doc.to_json();
        let undo = s.undo.len();
        let reply = f.run(&mut s).unwrap();
        assert_eq!(reply["result"]["width"], 24, "the hook ran and filled the default: {reply}");
        assert_eq!((s.doc.to_json(), s.undo.len()), (before, undo), "the hook changed nothing");

        // A write from the hook is still refused, and fails the run.
        let write = dialog_fixture(&hook_runs("storage.set", r#"{"document":{"teeth":24}}"#));
        std::fs::write(write.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let error = write.run(&mut s).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { .. })), "{error}");
    }

    /// #26186: `component.links` is a read command (still gated by the `file` command group), so
    /// a plugin entry with `"effect": "read"` can list links without adding an undo step or
    /// modifying the design, while omitting the `file` group approval is still refused.
    #[test]
    fn a_read_entry_with_file_group_can_list_links_without_an_undo_step() {
        let mut code = String::new();
        for (base, text) in [(2200, "component.links"), (2400, "{}")] {
            for (i, byte) in text.bytes().enumerate() {
                code.push_str(&format!("i32.const {} i32.const {byte} i32.store8\n", base + i));
            }
        }
        code.push_str("i32.const 2200 i32.const 15 i32.const 2400 i32.const 2 i32.const 0 call $run\n");
        let f = Fixture::new(&code);
        let path = f.0.join("sample/plugin.json");
        let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        m["runtime"]["commands"] = json!(["component.links"]);
        m["runtime"]["permissions"] = json!({"command_groups": ["file"]});
        m["runtime"]["entries"] = json!([{"name": "make", "effect": "read", "input_schema": {"type": "object"}}]);
        std::fs::write(&path, m.to_string()).unwrap();

        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 10})).unwrap();

        // Without approving the `file` command group, `component.links` is still refused.
        let error = f.run(&mut s).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { .. })), "{error}");

        // With `file` approved, the read entry runs `component.links` cleanly with no undo step.
        let package = read_package(&f.path()).unwrap();
        s.plugin_state.grants.insert(
            "sample".into(),
            Grants { package_hash: Some(package.approval), command_groups: BTreeSet::from(["file".into()]), ..Default::default() },
        );
        let before = s.doc.to_json();
        let undo = s.undo.len();
        let reply = f.run(&mut s).unwrap();
        assert_eq!(reply["result"]["links"], json!([]), "read entry with file group must return links: {reply}");
        assert_eq!((s.doc.to_json(), s.undo.len()), (before, undo), "read entry must leave doc and undo unchanged");
    }

    /// A dialog hook that logs a line and then panics or traps keeps that line, as a command does
    /// (#26185).
    #[test]
    fn a_trapping_dialog_hook_keeps_the_lines_it_logged_before_it_stopped() {
        let f = dialog_fixture("");
        std::fs::write(f.0.join("sample/plugin.wasm"), log_then_trap("dialog-provider", "update-fields")).unwrap();
        let mut s = Session::default();
        let failure = f.run(&mut s).unwrap_err().to_string();
        assert!(failure.contains("trap=UnreachableCodeReached"), "{failure}");
        assert!(failure.ends_with("The last lines the plugin logged before it stopped:\nerror: LOGGED: about to stop"), "{failure}");
        assert!(s.undo.is_empty());
    }

    #[test]
    fn plugin_run_dialog_hook_timeout_is_typed_and_never_runs_the_entry() {
        let f = dialog_fixture("(loop $forever br $forever)");
        let path = f.0.join("sample/plugin.json");
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        manifest["runtime"]["limits"]["deadline_ms"] = json!(1);
        std::fs::write(path, manifest.to_string()).unwrap();
        // The wall clock, as in the app: this test is about the time limit.
        let mut s = Session::default();
        s.plugin_state.set_time_limit_clock_stopped(false);
        let error = f.run(&mut s).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::Exhausted { limit, .. }) if limit == "deadline_ms"), "{error}");
        assert!(s.undo.is_empty());
    }

    #[test]
    fn dialog_hook_reads_only_its_own_user_settings_without_changing_the_callers_authority() {
        let f = Fixture::new("");
        let mut m = manifest();
        m["capabilities"] = json!(["commands@0.2", "dialog@0.1", "user-storage@0.1"]);
        m["runtime"]["entries"] = json!([{"name":"make","dialog_hook":true,"input_schema":{"type":"object","properties":{}}}]);
        let read = "i32.const 512 i32.const 5 i32.const 128 call $get
            i32.const 128 i32.load if unreachable end
            i32.const 132 i32.load i32.const 1 i32.ne if unreachable end
            i32.const 140 i32.load i32.const 2 i32.ne if unreachable end
            i32.const 136 i32.load i32.load16_u i32.const 12852 i32.ne if unreachable end";
        let source = include_str!("../../../craft-plugin-wasm/src/user_storage_fixture.wat").replace("__CODE__", read);
        let (prefix, _) = source.rsplit_once(')').unwrap();
        let source = format!(
            r#"{prefix}
  (func $update (param "entry" string) (param "values" $json) (result (result $json (error $error)))
    (canon lift (core func $execute-core) (memory $memory) (realloc $realloc)))
  (instance $dialog (export "json" (type $json)) (export "plugin-error" (type $error)) (export "update-fields" (func $update)))
  (export "craft:plugin/dialog-provider@0.2.0" (instance $dialog)))"#
        );
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
        let mut s = Session::default();
        let settings = f.0.join("settings");
        s.plugin_state.user.user_settings_dir = Some(settings.clone());
        s.plugin_state.user.user_storage_caller = Some("other".into());
        let saved = BTreeMap::from([("hinge".into(), json!(42))]);
        let other = BTreeMap::from([("hinge".into(), json!(17))]);
        user_storage::save(&settings, "sample", &saved).unwrap();
        user_storage::save(&settings, "other", &other).unwrap();
        let before = s.design_token();
        let package = read_package(&f.path()).unwrap();
        let update = update_dialog(&s, &package, "make", &json!({}), &BTreeSet::new(), false).unwrap();
        assert!(update.warning.is_none(), "{:?}", update.warning);
        assert_eq!(update.values, json!({}));
        assert_eq!(s.plugin_state.user.user_storage_caller.as_deref(), Some("other"));
        assert_eq!(s.design_token(), before);
        assert!(s.undo.is_empty());
        assert_eq!(user_storage::load(&settings, "sample").unwrap(), saved);
        assert_eq!(user_storage::load(&settings, "other").unwrap(), other);
    }

    #[test]
    fn plugin_run_omits_hidden_keys_and_refuses_unavailable_choices() {
        // Return the JSON argument received by the actual Wasm entry, using its canonical result area.
        let f = Fixture::new("i32.const 4 local.get 2 i32.store i32.const 8 local.get 3 i32.store");
        let mut m = manifest();
        m["runtime"]["entries"] = json!([{"name":"make","effect":"read","input_schema":{
        "type":"object","required":["shelves"],"properties":{
            "storage":{"type":"string","enum":["shelves","drawers"]},
            "shelves":{"type":"integer","x-solidcraft-visible-when":{"field":"storage","eq":"shelves"}},
            "size":{"type":"string","oneOf":[{"const":"small","x-solidcraft-when":{"field":"storage","eq":"shelves"}},{"const":"large"}]}
        }}}]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        let approval = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        let args = |params: Value| json!({"path":f.path(),"approval":approval,"entry":"make","params":params});
        let output = s.execute("plugin.run", &args(json!({"storage":"drawers","shelves":"ignored","size":"large"}))).unwrap();
        assert_eq!(output["result"], json!({"storage":"drawers","size":"large"}));
        let error = s.execute("plugin.run", &args(json!({"storage":"drawers","size":"small"}))).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::InvalidInput { field, .. }) if field == "params.size"));
        assert!(s.undo.is_empty(), "a read entry changes no design");
    }

    #[test]
    fn declared_entry_inputs_are_discoverable_and_namespaced_calls_share_approval() {
        let f = Fixture::new("call $box");
        let mut m = manifest();
        let schema = json!({"type":"object","properties":{"targets":{"type":"array","items":{"type":"string"}}}});
        m["runtime"]["entries"] = json!([{"name":"make","effect":"edit","input_schema":schema,"slots":[{"kind":"menu","name":"tools"}]}]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        let inspection = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap();
        let listed = s.execute("plugin.list", &json!({})).unwrap();
        let entry = listed["plugins"].as_array().unwrap().iter().find(|p| p["manifest"]["id"] == "sample").unwrap();
        assert_eq!(entry["commands"], json!(["sample.make"]));
        assert_eq!(entry["manifest"]["runtime"]["entries"][0]["input_schema"], schema);
        let description = s.execute("engine.describe", &json!({"command":"sample.make"})).unwrap();
        assert_eq!(description["input"]["properties"]["params"], craft_plugin::strict_input_schema(&schema), "as strict as the check");
        assert_eq!(description["tool"]["input"], description["input"]["properties"]["params"], "the tool takes the inputs alone");
        assert_eq!(description["effect"], "edit");
        assert!(s.doc.features.is_empty());
        assert!(s.execute("sample.make", &json!({"params":{}})).is_err());
        s.execute("sample.make", &json!({"approval":inspection["approval"],"params":{"targets":[]}})).unwrap();
        assert_eq!(s.undo.len(), 1);
        assert_eq!(s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"], 24.);
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc.features.is_empty());
    }

    #[test]
    fn stale_plugin_worker_is_refused_after_edit_and_undo_restore_the_authored_snapshot() {
        let f = Fixture::new("call $box");
        let mut s = Session::default();
        let expected = s.design_token();
        let original = s.doc.clone();
        let bytes = s.doc.to_json();
        let approval = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        let args = json!({"path":f.path(),"approval":approval,"entry":"make","expected_design":expected});
        let prepared = s.scratch().compute_commands(&[("plugin.run".into(), args)], None).unwrap();
        s.execute("parameters.add", &json!({"name":"width","expression":"10 mm"})).unwrap();
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(std::sync::Arc::ptr_eq(&s.doc, &original));
        assert_eq!(s.doc.to_json(), bytes);
        let actual = s.design_token();
        assert_ne!(actual, expected);
        assert!(!prepared.is_current(&s));
        let error = s.accept_commands(prepared).unwrap_err();
        assert_eq!(error.host_error(), Some(&HostError::StaleRevision { expected, actual }));
        assert_eq!(s.doc.to_json(), bytes);
    }

    #[test]
    fn stale_plugin_worker_result_is_refused_at_commit() {
        let f = Fixture::new("call $box");
        let mut s = Session::default();
        let expected = s.design_token();
        let approval = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        let args = json!({"path":f.path(),"approval":approval,"entry":"make","expected_design":expected});
        let prepared = s.scratch().compute_commands(&[("plugin.run".into(), args)], None).unwrap();
        s.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
        let actual = s.design_token();
        let before = s.doc.to_json();
        let history = s.undo.len();
        let error = s.accept_commands(prepared).unwrap_err();
        assert!(
            matches!(error.host_error(), Some(HostError::StaleRevision { expected: was, actual: now }) if was == &expected && now == &actual),
            "{error}"
        );
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), history);
    }

    #[test]
    fn listener_panel_cache_is_shared_and_bounded() {
        let mut s = Session::default();
        let oversized = Value::String("x".repeat(MAX_JSON_BYTES));
        assert!(matches!(events::listener_panel_data(&mut s, "sample", "oversized", oversized), Err(HostError::LimitExceeded { .. })));
        assert!(s.plugin_state.listener_data.is_empty());
        for index in 0..16 {
            let data = Value::String("x".repeat(MAX_JSON_BYTES - 128));
            events::listener_panel_data(&mut s, "sample", &format!("refresh{index}"), data).unwrap();
        }
        let scratch = s.scratch();
        assert!(std::sync::Arc::ptr_eq(&s.plugin_state.listener_data, &scratch.plugin_state.listener_data), "scratch copies share cache payloads");
        let error = events::listener_panel_data(&mut s, "sample", "extra", Value::String("x".repeat(4096))).unwrap_err();
        assert!(matches!(error, HostError::LimitExceeded { .. }), "{error}");
        assert_eq!(s.plugin_state.listener_data.len(), 16);
        assert!(
            std::sync::Arc::ptr_eq(&s.plugin_state.listener_data, &scratch.plugin_state.listener_data),
            "refusal does not copy or change the cache"
        );
    }

    #[test]
    fn listener_cache_updates_do_not_invalidate_computed_plugin_edits() {
        let f = Fixture::new("call $box");
        let mut s = Session::default();
        let approval = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        let args = json!({"path":f.path(),"approval":approval,"entry":"make","expected_design":s.design_token()});
        let prepared = s.scratch().compute_commands(&[("plugin.run".into(), args)], None).unwrap();
        s.plugin_state.user.dialog_folders = Some(folders::DialogFolders {
            plugin: "sample".into(),
            approval: approval.as_str().unwrap().into(),
            entry: "make".into(),
            folders: Vec::new(),
            files: Vec::new(),
        });
        assert!(!prepared.is_current(&s), "changed folder consent invalidates the worker's execution context");
        s.plugin_state.user.dialog_folders = None;
        std::sync::Arc::make_mut(&mut s.plugin_state.listener_data).insert("sample.refresh".into(), json!({"status":"updated"}));
        s.plugin_state.listener_failures.insert("another".into(), "refused edit".into());
        s.accept_commands(prepared).unwrap();
        assert_eq!(s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"], 24.);
        assert_eq!(s.plugin_state.listener_data["sample.refresh"], json!({"status":"updated"}));
    }

    #[test]
    fn stale_plugin_edits_name_both_tokens_and_leave_history_unchanged() {
        let f = Fixture::new("call $box");
        let mut s = Session::default();
        let expected = s.design_token();
        s.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
        let actual = s.design_token();
        let before = s.doc.to_json();
        let history = (s.undo.len(), s.redo.len());
        let approval = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        let args = json!({"path":f.path(),"approval":approval,"entry":"make","expected_design":expected});
        let error = s.execute("plugin.run", &args).unwrap_err();
        assert!(
            matches!(error.host_error(), Some(HostError::StaleRevision { expected: was, actual: now }) if was == &expected && now == &actual),
            "{error}"
        );
        assert_eq!(s.doc.to_json(), before);
        assert_eq!((s.undo.len(), s.redo.len()), history);
        let mut current = args;
        current["expected_design"] = json!(actual);
        s.execute("plugin.run", &current).unwrap();
        assert_ne!(s.design_token(), actual);
    }

    #[test]
    fn approved_design_listeners_receive_tokens_and_closed_design_without_editing() {
        let f = Fixture::new("i32.const 4 local.get 2 i32.store i32.const 8 local.get 3 i32.store");
        let mut m = manifest();
        m["capabilities"] = json!(["commands@0.2", "design@0.1"]);
        m["runtime"]["commands"] = json!([]);
        m["runtime"]["entries"] = json!([{"name":"make","effect":"read","input_schema":{"type":"object"}}]);
        m["runtime"]["listeners"] = json!([{"entry":"make","on":["design.changed"]}]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        // Merely inspecting a package must never authorize a background invocation.
        s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap();
        let token = s.design_token();
        design_changed(&mut s, Some(token.clone()));
        assert!(s.plugin_state.listener_data.is_empty());
        f.install(&mut s, json!({}));
        design_changed(&mut s, Some(token.clone()));
        assert!(s.plugin_state.listener_failures.is_empty(), "{:?}", s.plugin_state.listener_failures);
        assert_eq!(s.plugin_state.listener_data["sample.make"], json!({"design":token}));
        assert_eq!(s.design_token(), token);
        design_changed(&mut s, None);
        assert_eq!(s.plugin_state.listener_data["sample.make"], json!({"design":null}));
        s.disabled_plugins.insert("sample".into());
        design_changed(&mut s, Some(token));
        assert_eq!(s.plugin_state.listener_data["sample.make"], json!({"design":null}));
    }

    #[test]
    fn closed_view_subscription_preserves_separate_design_listener() {
        let f = Fixture::new("i32.const 4 local.get 2 i32.store i32.const 8 local.get 3 i32.store");
        let mut m = manifest();
        m["capabilities"] = json!(["commands@0.2", "design@0.1", "view@0.1"]);
        m["runtime"]["commands"] = json!([]);
        m["runtime"]["entries"] = json!([
            {"name":"make","effect":"read","input_schema":{"type":"object"}},
            {"name":"refresh","effect":"read","input_schema":{"type":"object"}}
        ]);
        m["runtime"]["listeners"] = json!([
            {"entry":"make","on":["design.changed"]},
            {"entry":"refresh","on":["view.changed"]}
        ]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        f.install(&mut s, json!({}));
        let token = s.design_token();
        for open in [None, Some(BTreeSet::new())] {
            s.plugin_state.listener_open_plugins = open;
            s.plugin_state.listener_data = Default::default();
            view_notifications(&mut s, Some(token.clone()), true, &[], true);
            assert_eq!(s.plugin_state.listener_data["sample.make"], json!({"design":token}));
            assert!(!s.plugin_state.listener_data.contains_key("sample.refresh"));
            assert!(s.plugin_state.listener_failures.is_empty(), "{:?}", s.plugin_state.listener_failures);
        }
    }

    #[test]
    fn view_listeners_run_only_while_open() {
        let f = Fixture::new("i32.const 4 local.get 2 i32.store i32.const 8 local.get 3 i32.store");
        let mut m = manifest();
        m["capabilities"] = json!(["commands@0.2", "view@0.1"]);
        m["runtime"]["commands"] = json!([]);
        m["runtime"]["entries"] = json!([{"name":"make","effect":"read","input_schema":{"type":"object"}}]);
        m["runtime"]["listeners"] = json!([{"entry":"make","on":["view.changed"]}]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        f.install(&mut s, json!({}));
        let token = s.design_token();
        view_notifications(&mut s, Some(token.clone()), false, &[], true);
        assert!(s.plugin_state.listener_data.is_empty());
        s.plugin_state.listener_open_plugins = Some(BTreeSet::from(["sample".into()]));
        view_notifications(&mut s, Some(token.clone()), false, &[], true);
        assert_eq!(s.plugin_state.listener_data["sample.make"], json!({"design":token}));
        s.plugin_state.listener_data = Default::default();
        view_notifications(&mut s, Some(token.clone()), true, &[], false);
        assert!(s.plugin_state.listener_data.is_empty());
        s.plugin_state.listener_open_plugins = Some(BTreeSet::new());
        view_notifications(&mut s, Some(token), false, &[], true);
        assert!(s.plugin_state.listener_data.is_empty());
    }

    #[test]
    fn linked_file_listeners_name_observed_and_read_sources_without_changing_legacy_payloads() {
        let f = Fixture::new("i32.const 4 local.get 2 i32.store i32.const 8 local.get 3 i32.store");
        let mut m = manifest();
        m["capabilities"] = json!(["commands@0.2", "design@0.1"]);
        m["runtime"]["commands"] = json!([]);
        m["runtime"]["permissions"]["files"] = json!([{"name":"project","read":true,"write":false}]);
        m["runtime"]["entries"] = json!([{"name":"make","effect":"read","input_schema":{"type":"object"}}]);
        m["runtime"]["listeners"] = json!([{"entry":"make","on":["design.links_changed"]}]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let source = f.0.join("part.sc");
        let mut part = Session::default();
        part.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
        part.execute("file.save", &json!({"path":source})).unwrap();
        let mut s = Session::default();
        f.install(&mut s, json!({"folders":[{"name":"project","path":f.0,"read":true,"write":false}]}));
        let inserted = s.execute("component.insert_design", &json!({"path":source,"name":"Bracket"})).unwrap();
        let component = inserted["component"].as_u64().unwrap();
        let token = s.design_token();
        let before = s.doc.to_json();
        let history = s.undo.len();
        part.execute("document.metadata.set", &json!({"key":"description","value":"New file contents"})).unwrap();
        part.execute("file.save", &json!({})).unwrap();
        let checked = s.scratch().compute_commands(&[("component.links".into(), json!({}))], None).unwrap();
        assert!(s.plugin_state.link_changes.is_empty(), "checks on a copy do not publish before acceptance");
        assert_eq!(s.accept_commands(checked).unwrap()[0].1["links"][0]["changed"], true);
        let observations = s.plugin_state.link_changes.clone();
        s.execute("component.links", &json!({})).unwrap();
        assert!(std::sync::Arc::ptr_eq(&observations, &s.plugin_state.link_changes), "identical checks do not enqueue events");
        let links: Vec<_> = observations.values().cloned().collect();
        design_notifications(&mut s, Some(token.clone()), false, &links);
        let expected = json!({"design":token,"links":[{"component":component,"name":"Bracket","path":source,"read":false}]});
        assert_eq!(s.plugin_state.listener_data["sample.make"], expected);
        assert!(s.plugin_state.listener_failures.is_empty(), "{:?}", s.plugin_state.listener_failures);
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(s.undo.len(), history);
        assert_eq!(s.design_token(), token);

        // The actual worker acceptance path must retain the successful read observation.
        let prepared = s.scratch().compute_commands(&[("component.update_links".into(), json!({}))], None).unwrap();
        assert!(!s.plugin_state.link_changes[&component].read, "computing alone does not read into the live design");
        s.accept_commands(prepared).unwrap();
        assert!(s.plugin_state.link_changes[&component].read);
        let links: Vec<_> = s.plugin_state.link_changes.values().cloned().collect();
        let updated_token = s.design_token();
        design_notifications(&mut s, Some(updated_token.clone()), true, &links);
        let mut expected = expected;
        expected["design"] = json!(updated_token);
        expected["links"][0]["read"] = json!(true);
        assert_eq!(s.plugin_state.listener_data["sample.make"], expected);
        assert_eq!(s.execute("component.links", &json!({})).unwrap()["links"][0]["changed"], false);
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.plugin_state.link_changes.is_empty(), "undo forgets observations of bytes the design no longer holds");
        let observations = s.plugin_state.link_changes.clone();
        s.execute("edit.redo", &json!({})).unwrap();
        assert!(std::sync::Arc::ptr_eq(&observations, &s.plugin_state.link_changes), "redo does not read a source file");
        let missing = f.0.join("missing.sc");
        assert!(s.execute("component.relink", &json!({"component":component,"path":missing})).is_err());
        assert!(std::sync::Arc::ptr_eq(&observations, &s.plugin_state.link_changes), "failed reads publish nothing");
        let replacement = f.0.join("replacement.sc");
        part.execute("file.save", &json!({"path":replacement})).unwrap();
        s.execute("component.relink", &json!({"component":component,"path":replacement})).unwrap();
        let links: Vec<_> = s.plugin_state.link_changes.values().cloned().collect();
        let updated_token = s.design_token();
        design_notifications(&mut s, Some(updated_token.clone()), true, &links);
        assert_eq!(
            s.plugin_state.listener_data["sample.make"],
            json!({"design":updated_token,"links":[{"component":component,"name":"Bracket","path":replacement,"read":true}]})
        );

        m["runtime"]["listeners"][0]["on"] = json!(["design.changed"]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        f.install(&mut s, json!({"folders":[{"name":"project","path":f.0,"read":true,"write":false}]}));
        s.plugin_state.listener_data = Default::default();
        design_notifications(&mut s, Some(updated_token.clone()), false, &links);
        assert!(s.plugin_state.listener_data.is_empty(), "old listeners skip disk-only observations");
        design_notifications(&mut s, Some(updated_token.clone()), true, &links);
        assert_eq!(s.plugin_state.listener_data["sample.make"], json!({"design":updated_token}));
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.plugin_state.link_changes.is_empty(), "undoing relink cannot replay an observation of the replaced path");
    }

    #[test]
    fn unread_link_notifications_require_approved_read_folders_but_read_versions_do_not() {
        let f = Fixture::new("i32.const 4 local.get 2 i32.store i32.const 8 local.get 3 i32.store");
        let inside = f.0.join("allowed");
        let outside = f.0.join("allowed-other");
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        let sources = [inside.join("part.sc"), outside.join("part.sc")];
        let mut m = manifest();
        m["capabilities"] = json!(["commands@0.2", "design@0.1"]);
        m["runtime"]["commands"] = json!([]);
        m["runtime"]["entries"] = json!([{"name":"make","effect":"read","input_schema":{"type":"object"}}]);
        m["runtime"]["listeners"] = json!([{"entry":"make","on":["design.links_changed"]}]);
        m["runtime"]["permissions"]["files"] = json!([{"name":"project","read":true,"write":false}]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        f.install(&mut s, json!({"folders":[{"name":"project","path":inside,"read":true,"write":false}]}));
        let mut part = Session::default();
        part.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
        part.execute("file.save", &json!({"path":sources[0]})).unwrap();
        std::fs::copy(&sources[0], &sources[1]).unwrap();
        let components: Vec<_> = sources
            .iter()
            .zip(["Allowed", "Private"])
            .map(|(path, name)| s.execute("component.insert_design", &json!({"path":path,"name":name})).unwrap()["component"].as_u64().unwrap())
            .collect();
        part.execute("document.metadata.set", &json!({"key":"description","value":"Changed source bytes"})).unwrap();
        part.execute("file.save", &json!({})).unwrap();
        std::fs::copy(&sources[0], &sources[1]).unwrap();
        let checked = s.execute("component.links", &json!({})).unwrap();
        assert!(checked["links"].as_array().unwrap().iter().all(|link| link["changed"] == true));
        let token = s.design_token();
        let links: Vec<_> = s.plugin_state.link_changes.values().cloned().collect();
        design_notifications(&mut s, Some(token.clone()), false, &links);
        assert_eq!(
            s.plugin_state.listener_data["sample.make"],
            json!({"design":token,"links":[{"component":components[0],"name":"Allowed","path":sources[0],"read":false}]})
        );
        assert!(s.plugin_state.listener_failures.is_empty(), "{:?}", s.plugin_state.listener_failures);
        s.plugin_state.listener_data = Default::default();
        let hidden: Vec<_> = links.iter().filter(|link| link.component == components[1]).cloned().collect();
        design_notifications(&mut s, Some(token.clone()), false, &hidden);
        assert!(s.plugin_state.listener_data.is_empty(), "a links-only listener is not invoked when every unread source is outside its folders");
        // The session's own scope narrows the grant too: with the granted folder outside it, the
        // unread link inside that folder stays hidden.
        let session_scope = solidcraft_io::vfs::PathScope::new(vec![outside.clone()]);
        solidcraft_io::vfs::scoped(Some(session_scope), || design_notifications(&mut s, Some(token.clone()), false, &links));
        assert!(s.plugin_state.listener_data.is_empty(), "a granted folder outside the session's scope reveals nothing unread");
        #[cfg(unix)]
        {
            let alias = inside.join("outside.sc");
            std::os::unix::fs::symlink(&sources[1], &alias).unwrap();
            let mut escaped = hidden[0].clone();
            escaped.path = alias.to_string_lossy().into_owned();
            design_notifications(&mut s, Some(token), false, &[escaped]);
            assert!(s.plugin_state.listener_data.is_empty(), "a symlink inside the approved folder cannot reveal an outside source");
        }

        s.execute("component.update_links", &json!({})).unwrap();
        let token = s.design_token();
        let links: Vec<_> = s.plugin_state.link_changes.values().cloned().collect();
        design_notifications(&mut s, Some(token.clone()), true, &links);
        assert_eq!(
            s.plugin_state.listener_data["sample.make"],
            json!({"design":token,"links":[
                {"component":components[0],"name":"Allowed","path":sources[0],"read":true},
                {"component":components[1],"name":"Private","path":sources[1],"read":true}
            ]})
        );
    }

    #[test]
    fn unread_link_notifications_skip_hidden_folders_inside_a_granted_folder() {
        let f = Fixture::new("i32.const 4 local.get 2 i32.store i32.const 8 local.get 3 i32.store");
        let grant = f.0.join("grant");
        let sources = [grant.join(".hidden/part.step"), grant.join("visible/part.step")];
        for source in &sources {
            std::fs::create_dir_all(source.parent().unwrap()).unwrap();
            std::fs::write(source, "part").unwrap();
        }
        let mut m = manifest();
        m["capabilities"] = json!(["commands@0.2", "design@0.1"]);
        m["runtime"]["commands"] = json!([]);
        m["runtime"]["entries"] = json!([{"name":"make","effect":"read","input_schema":{"type":"object"}}]);
        m["runtime"]["listeners"] = json!([{"entry":"make","on":["design.links_changed"]}]);
        m["runtime"]["permissions"]["files"] = json!([{"name":"project","read":true,"write":false}]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        f.install(&mut s, json!({"folders":[{"name":"project","path":grant,"read":true,"write":false}]}));
        let links: Vec<_> = sources
            .iter()
            .zip([1, 2])
            .map(|(path, component)| LinkChange {
                component,
                name: None,
                path: path.to_string_lossy().into_owned(),
                read: false,
                digest: String::new(),
            })
            .collect();
        let token = s.design_token();
        design_notifications(&mut s, Some(token.clone()), false, &links[..1]);
        assert!(s.plugin_state.listener_data.is_empty(), "an unread source in a hidden folder is not reported");
        design_notifications(&mut s, Some(token.clone()), false, &links);
        assert_eq!(
            s.plugin_state.listener_data["sample.make"],
            json!({"design":token,"links":[{"component":2,"name":null,"path":sources[1],"read":false}]})
        );
        assert!(s.plugin_state.listener_failures.is_empty(), "{:?}", s.plugin_state.listener_failures);
    }

    #[test]
    fn prepared_link_checks_preserve_newer_live_observations() {
        let f = Fixture::new("");
        let source = f.0.join("part.sc");
        let mut part = Session::default();
        part.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
        part.execute("file.save", &json!({"path":source})).unwrap();
        let original = std::fs::read(&source).unwrap();
        let mut s = Session::default();
        let component = s.execute("component.insert_design", &json!({"path":source})).unwrap()["component"].as_u64().unwrap();
        part.execute("document.metadata.set", &json!({"key":"description","value":"Changed source bytes"})).unwrap();
        part.execute("file.save", &json!({})).unwrap();
        let newer = std::fs::read(&source).unwrap();
        let prepared = s.scratch().compute_commands(&[("component.links".into(), json!({}))], None).unwrap();
        s.execute("component.links", &json!({})).unwrap();
        assert!(!s.plugin_state.link_changes[&component].read);
        std::fs::write(&source, &original).unwrap();
        s.execute("component.links", &json!({})).unwrap();
        assert!(s.plugin_state.link_changes[&component].read);
        let live = s.plugin_state.link_changes.clone();
        let token = s.design_token();
        s.accept_commands(prepared).unwrap();
        assert!(std::sync::Arc::ptr_eq(&live, &s.plugin_state.link_changes), "a stale check cannot overwrite the live observation");
        assert_eq!(s.design_token(), token);

        let inherited = s.scratch().compute_commands(&[("component.links".into(), json!({}))], None).unwrap();
        std::fs::write(&source, &newer).unwrap();
        s.execute("component.links", &json!({})).unwrap();
        let live = s.plugin_state.link_changes.clone();
        s.accept_commands(inherited).unwrap();
        assert!(std::sync::Arc::ptr_eq(&live, &s.plugin_state.link_changes), "inherited read flags are not new source reads");

        std::fs::write(&source, &original).unwrap();
        s.execute("component.links", &json!({})).unwrap();
        std::fs::write(&source, &newer).unwrap();
        let prepared = s.scratch().compute_commands(&[("component.links".into(), json!({}))], None).unwrap();
        s.accept_commands(prepared).unwrap();
        assert!(!s.plugin_state.link_changes[&component].read, "without an intervening observation acceptance still publishes the check");

        std::fs::write(&source, &original).unwrap();
        let held = s.scratch().compute_commands(&[("component.links".into(), json!({}))], None).unwrap();
        part.execute("document.metadata.set", &json!({"key":"description","value":"A third, newer observation of the source"})).unwrap();
        part.execute("file.save", &json!({"overwrite":true})).unwrap();
        s.execute("component.links", &json!({})).unwrap();
        let live = s.plugin_state.link_changes.clone();
        s.accept_commands(held).unwrap();
        assert!(std::sync::Arc::ptr_eq(&live, &s.plugin_state.link_changes), "a check's read:true also obeys the source observation guard");
    }

    #[test]
    fn unchanged_link_reads_supersede_stale_observations_only_for_successful_selected_links() {
        let f = Fixture::new("");
        let sources = [f.0.join("good.sc"), f.0.join("failed.sc"), f.0.join("unselected.sc")];
        let mut part = Session::default();
        part.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
        part.execute("file.save", &json!({"path":sources[0]})).unwrap();
        let original = std::fs::read(&sources[0]).unwrap();
        let mut s = Session::default();
        let components: Vec<_> = sources
            .iter()
            .map(|path| {
                std::fs::write(path, &original).unwrap();
                s.execute("component.insert_design", &json!({"path":path})).unwrap()["component"].as_u64().unwrap()
            })
            .collect();
        let digest = s.doc.links[&components[0]].file_sha256.clone();
        part.execute("document.metadata.set", &json!({"key":"description","value":"Changed source bytes"})).unwrap();
        part.execute("file.save", &json!({"overwrite":true})).unwrap();
        let newer = std::fs::read(&sources[0]).unwrap();
        for source in &sources {
            std::fs::write(source, &newer).unwrap();
        }
        s.execute("component.links", &json!({})).unwrap();
        assert!(components.iter().all(|component| !s.plugin_state.link_changes[component].read));
        std::fs::write(&sources[0], &original).unwrap();
        std::fs::write(&sources[1], b"invalid design").unwrap();
        let params = json!({"components":[components[0],components[1]]});
        let reply = s.execute("component.update_links", &params).unwrap();
        assert_eq!(reply["failed"][0]["component"], components[1]);
        assert_eq!(s.doc.links[&components[0]].file_sha256, digest);
        assert!(s.plugin_state.link_changes[&components[0]].read, "reading the held version clears the older disk observation");
        assert!(!s.plugin_state.link_changes[&components[1]].read, "failed links are not marked read");
        assert!(!s.plugin_state.link_changes[&components[2]].read, "unselected links are not marked read");

        // The same no-op source read must survive the worker's acceptance path too.
        std::fs::write(&sources[0], &newer).unwrap();
        s.execute("component.links", &json!({})).unwrap();
        std::fs::write(&sources[0], &original).unwrap();
        let prepared = s.scratch().compute_commands(&[("component.update_links".into(), params.clone())], None).unwrap();
        assert!(!s.plugin_state.link_changes[&components[0]].read);
        s.accept_commands(prepared).unwrap();
        assert_eq!(s.doc.links[&components[0]].file_sha256, digest);
        assert!(s.plugin_state.link_changes[&components[0]].read);
        assert!(!s.plugin_state.link_changes[&components[1]].read);
        assert!(!s.plugin_state.link_changes[&components[2]].read);

        // Plugin transactions accept evaluated sessions directly, sometimes in two layers.
        std::fs::write(&sources[0], &newer).unwrap();
        s.execute("component.links", &json!({})).unwrap();
        std::fs::write(&sources[0], &original).unwrap();
        let mut transaction = s.scratch();
        transaction.execute("component.update_links", &params).unwrap();
        let mut plugin_call = s.scratch();
        plugin_call.accept_computed(transaction).unwrap();
        s.accept_computed(plugin_call).unwrap();
        assert!(s.plugin_state.link_changes[&components[0]].read, "no-op reads survive nested transaction acceptance");
        assert!(!s.plugin_state.link_changes[&components[1]].read);
        assert!(!s.plugin_state.link_changes[&components[2]].read);
    }

    #[test]
    fn computed_noop_link_reads_preserve_newer_disk_observations() {
        fn accept(s: &mut Session, prepared: crate::ComputedCommands, commands: bool) {
            if commands {
                s.accept_commands(prepared).unwrap();
            } else {
                s.accept_computed(prepared.computed).unwrap();
            }
        }

        for commands in [false, true] {
            let f = Fixture::new("");
            let source = f.0.join("part.sc");
            let mut part = Session::default();
            part.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
            part.execute("file.save", &json!({"path":source})).unwrap();
            let original = std::fs::read(&source).unwrap();
            let mut s = Session::default();
            let component = s.execute("component.insert_design", &json!({"path":source})).unwrap()["component"].as_u64().unwrap();
            let held = s.doc.links[&component].file_sha256.clone();
            part.execute("document.metadata.set", &json!({"key":"description","value":"Changed source bytes"})).unwrap();
            part.execute("file.save", &json!({})).unwrap();
            let newer = std::fs::read(&source).unwrap();
            let update = [("component.update_links".into(), json!({"component":component}))];

            // The worker read A, then a live check observed B before that no-op was accepted.
            std::fs::write(&source, &original).unwrap();
            let prepared = s.scratch().compute_commands(&update, None).unwrap();
            std::fs::write(&source, &newer).unwrap();
            s.execute("component.links", &json!({})).unwrap();
            let observed = s.plugin_state.link_changes.clone();
            assert!(!observed[&component].read);
            accept(&mut s, prepared, commands);
            assert_eq!(s.doc.links[&component].file_sha256, held);
            assert!(std::sync::Arc::ptr_eq(&observed, &s.plugin_state.link_changes), "a no-op read cannot overwrite a newer disk check");

            // Without an intervening observation, the same no-op read is still published.
            std::fs::write(&source, &original).unwrap();
            let prepared = s.scratch().compute_commands(&update, None).unwrap();
            accept(&mut s, prepared, commands);
            assert!(s.plugin_state.link_changes[&component].read);
            assert_eq!(Some(&s.plugin_state.link_changes[&component].digest), held.as_ref());

            // Applying changed source bytes supersedes a check even when that check is newer.
            std::fs::write(&source, &newer).unwrap();
            let prepared = s.scratch().compute_commands(&update, None).unwrap();
            s.execute("component.links", &json!({})).unwrap();
            assert!(!s.plugin_state.link_changes[&component].read);
            accept(&mut s, prepared, commands);
            assert_ne!(s.doc.links[&component].file_sha256, held);
            assert!(s.plugin_state.link_changes[&component].read);
            assert_eq!(s.doc.links[&component].file_sha256.as_ref(), Some(&s.plugin_state.link_changes[&component].digest));
        }
    }

    #[test]
    fn listener_success_clears_only_that_entrys_failure() {
        let f = Fixture::new(
            "local.get 0 i32.load8_u i32.const 102 i32.eq if unreachable end
             i32.const 4 local.get 2 i32.store i32.const 8 local.get 3 i32.store",
        );
        let mut m = manifest();
        m["capabilities"] = json!(["commands@0.2", "design@0.1"]);
        m["runtime"]["commands"] = json!([]);
        m["runtime"]["entries"] = json!([
            {"name":"fail","effect":"read","input_schema":{"type":"object"}},
            {"name":"refresh","effect":"read","input_schema":{"type":"object"}}
        ]);
        m["runtime"]["listeners"] = json!([
            {"entry":"fail","on":["design.changed"]}, {"entry":"refresh","on":["design.links_changed"]}
        ]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        f.install(&mut s, json!({}));
        let token = s.design_token();
        design_changed(&mut s, Some(token.clone()));
        let failure = s.plugin_state.listener_entry_failures["sample"]["fail"].clone();
        let diagnostic = s.plugin_state.listener_failures["sample"].clone();
        let links = [LinkChange { component: 1, name: Some("Bracket".into()), path: "part.sc".into(), read: true, digest: "new".into() }];
        design_notifications(&mut s, Some(token.clone()), false, &links);
        assert!(s.plugin_state.listener_data.contains_key("sample.refresh"), "the other listener succeeded");
        assert_eq!(s.plugin_state.listener_entry_failures["sample"]["fail"], failure);
        assert_eq!(s.plugin_state.listener_failures["sample"], diagnostic, "links-only success retains the design listener's diagnostic");
        design_notifications(&mut s, Some(token.clone()), true, &links);
        assert_eq!(s.plugin_state.listener_entry_failures["sample"]["fail"], failure, "later success in the same delivery cannot clear it");

        std::fs::write(f.0.join("sample/plugin.wasm"), component("i32.const 4 local.get 2 i32.store i32.const 8 local.get 3 i32.store")).unwrap();
        f.install(&mut s, json!({}));
        design_changed(&mut s, Some(token));
        assert!(!s.plugin_state.listener_entry_failures.contains_key("sample"), "that entry's own success clears its failure");
        assert!(!s.plugin_state.listener_failures.contains_key("sample"));
    }

    #[test]
    fn design_listeners_refuse_point_cloud_work_before_it_starts() {
        let mut session = Session::default();
        session.plugin_state.listener_design = Some(Some(session.design_token()));
        let mut host = SolidCraftHost {
            forms: Vec::new(),
            form_source: None,
            input_folders: Vec::new(),
            session,
            transaction: None,
            sketch_exits: Vec::new(),
            view: None,
            groups: BTreeSet::new(),
            file_folders: Vec::new(),
            file_read_folders: Vec::new(),
            evaluation: None,
            messages: Vec::new(),
            usage: None,
            user_data: None,
        };
        assert_eq!(catalog_command("pointcloud.deviation").unwrap().effect, Effect::Read);
        host.begin_transaction().unwrap();
        let params = json!({"cloud":"scan","body":"part"});
        let error = host.run_command("pointcloud.deviation", &params).unwrap_err();
        assert!(matches!(error, HostError::PermissionDenied { permission }
            if permission.contains("pointcloud.deviation") && permission.contains("read entry")));
        // An explicit user invocation retains the existing read-only command contract.
        host.session.plugin_state.listener_design = None;
        assert!(matches!(host.run_command("pointcloud.deviation", &params), Err(HostError::CommandFailed { .. })));
        host.rollback_transaction().unwrap();
    }

    #[test]
    fn design_listeners_are_read_only_and_never_fail_the_triggering_action() {
        let f = Fixture::new("call $box");
        let mut m = manifest();
        m["capabilities"] = json!(["commands@0.2", "design@0.1"]);
        m["runtime"]["entries"] = json!([{"name":"make","effect":"read","input_schema":{"type":"object"}}]);
        m["runtime"]["listeners"] = json!([{"entry":"make","on":["design.changed"]}]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        f.install(&mut s, json!({}));
        s.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
        let token = s.design_token();
        let history = s.undo.len();
        design_changed(&mut s, Some(token.clone()));
        assert_eq!(s.design_token(), token);
        assert_eq!(s.undo.len(), history);
        assert!(s.plugin_state.listener_failures["sample"].contains("read entry"));
        assert_eq!(s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"], 1.);
        // A guest can return a long typed diagnostic. Keep its actionable start without
        // retaining or laying out the guest's whole string on the window thread.
        let long_error = Fixture::new(
            "i32.const 0 i32.const 1 i32.store i32.const 4 i32.const 5 i32.store
             i32.const 8 i32.const 8192 i32.store i32.const 12 i32.const 5000 i32.store
             i32.const 8192 i32.const 120 i32.const 5000 memory.fill",
        );
        std::fs::write(long_error.0.join("sample/plugin.json"), m.to_string()).unwrap();
        long_error.install(&mut s, json!({}));
        design_changed(&mut s, Some(token.clone()));
        let failure = &s.plugin_state.listener_failures["sample"];
        assert_eq!(failure.chars().count(), 4096);
        assert!(failure.contains(&"x".repeat(32)), "the guest diagnostic was retained");
        assert_eq!(s.design_token(), token);
        assert_eq!(s.undo.len(), history);
    }

    #[test]
    fn read_entries_cannot_edit_even_with_an_edit_command_grant() {
        for command in ["solid.box", "sketch.edit"] {
            let f = Fixture::new("call $box");
            if command == "sketch.edit" {
                let source = component_template()
                    .replace("      call $box\n      call $box\n", "      call $box\n")
                    .replace("solid.box", "sketch.edit")
                    .replace(r#"{\22length\22:2,\22width\22:3,\22height\22:4}"#, r#"{\22sketch\22:\22Sketch1\22}"#)
                    .replace("i32.const 9\n", "i32.const 11\n")
                    .replace("i32.const 33\n", "i32.const 20\n");
                std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
            }
            let mut m = manifest();
            m["runtime"]["commands"] = json!([command]);
            m["runtime"]["entries"] = json!([{"name":"make","effect":"read","input_schema":{"type":"object"}}]);
            std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
            let mut s = Session::default();
            s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
            s.execute("sketch.finish", &json!({})).unwrap();
            s.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
            let before = s.doc.to_json();
            let history = (s.undo.len(), s.redo.len());
            let error = f.run(&mut s).unwrap_err();
            assert!(
                matches!(error.host_error(), Some(craft_plugin::HostError::PermissionDenied { permission }) if permission.contains("read entry")),
                "{command}: {error}"
            );
            assert_eq!(s.doc.to_json(), before);
            assert_eq!(s.active_sketch, None);
            assert_eq!((s.undo.len(), s.redo.len()), history);
        }
    }

    #[test]
    fn accepted_plugin_replies_identify_inner_sketch_exits() {
        for command in ["sketch.finish", "sketch.cancel"] {
            for trap in [false, true] {
                let f = Fixture::new("call $box");
                let source = component_template()
                    .replace(
                        "      call $box\n      call $box\n",
                        if trap {
                            "      i32.const 2048 i32.const 11 i32.const 3072 i32.const 20 i32.const 0 call $run call $box unreachable\n"
                        } else {
                            "      i32.const 2048 i32.const 11 i32.const 3072 i32.const 20 i32.const 0 call $run call $box\n"
                        },
                    )
                    .replace("solid.box", command)
                    .replace(
                        "file.export",
                        r#"sketch.edit")
    (data (i32.const 3072) "{\22sketch\22:\22Sketch1\22}"#,
                    )
                    .replace(r#"{\22length\22:2,\22width\22:3,\22height\22:4}"#, "{}")
                    .replace("i32.const 9\n", &format!("i32.const {}\n", command.len()))
                    .replace("i32.const 33\n", "i32.const 2\n");
                std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
                let mut m = manifest();
                m["runtime"]["commands"] = json!(["sketch.edit", command]);
                std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
                let mut s = Session::default();
                s.execute("sketch.create", &json!({"plane":"XY"})).unwrap();
                let open = s.active_sketch.unwrap();
                let before = s.doc.to_json();
                let result = f.run(&mut s);
                if trap {
                    assert!(result.is_err());
                    assert_eq!(s.active_sketch, Some(open));
                    assert_eq!(s.doc.to_json(), before);
                } else {
                    assert_eq!(result.unwrap()["sketch_exits"], json!([open]));
                    assert_eq!(s.active_sketch, None);
                }
            }
        }
    }

    #[test]
    fn folder_grants_apply_the_caller_scope_to_each_hidden_read_and_write() {
        for write in [false, true] {
            for name in [".env", ".hidden/secret.txt"] {
                let f = Fixture::new("call $box");
                std::fs::create_dir_all(f.0.join("sample/.hidden")).unwrap();
                let target = f.0.join("sample").join(name);
                std::fs::write(&target, b"private contents").unwrap();
                std::fs::write(f.0.join("sample/plugin.wasm"), file_component_path(write, name)).unwrap();
                let mut m = manifest();
                m["runtime"]["permissions"] = json!({"files":[{"name":"project","read":true,"write":true}]});
                std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
                let mut s = Session::default();
                s.plugin_state.file_grants.push(FileGrant { name: "project".into(), folder: f.0.join("sample"), read: true, write: true });
                s.plugin_state.grants.insert(
                    "sample".into(),
                    Grants {
                        package_hash: Some(read_package(&f.path()).unwrap().approval),
                        commands: None,
                        command_groups: BTreeSet::new(),
                        folders: s.plugin_state.file_grants.clone(),
                        fuel: None,
                        memory_mib: None,
                        input_folder: false,
                    },
                );
                let scope = solidcraft_io::vfs::PathScope::default().with_design_folder(&f.0);
                assert!(scope.check(&f.path()).is_ok());
                for scope in [None, Some(scope)] {
                    solidcraft_io::vfs::scoped(scope, || {
                        let error = f.run(&mut s).unwrap_err();
                        assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { .. })), "{write} {name}: {error}");
                    });
                    assert_eq!(std::fs::read(&target).unwrap(), b"private contents");
                }
                let host = SolidCraftHost {
                    input_folders: Vec::new(),
                    session: s,
                    transaction: None,
                    sketch_exits: Vec::new(),
                    view: None,
                    groups: BTreeSet::new(),
                    file_folders: Vec::new(),
                    file_read_folders: Vec::new(),
                    evaluation: None,
                    forms: Vec::new(),
                    form_source: None,
                    messages: Vec::new(),
                    usage: None,
                    user_data: None,
                };
                solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([f.0.clone()])), || {
                    assert!(host.authorize_file_path(&target, write).is_ok(), "explicit scope grants hidden access");
                });
            }
        }
    }

    /// A plugin saves into its folder by the grant's name; under a read-only grant nothing is written.
    #[test]
    fn a_plugin_saves_into_its_granted_folder_by_the_grants_name() {
        for write in [true, false] {
            let f = Fixture::new("call $box");
            let outbox = f.0.join("outbox");
            std::fs::create_dir_all(&outbox).unwrap();
            let (command, args) = ("file.save_as", r#"{"path":"grant:outbox/part.sc"}"#);
            let call = format!("      i32.const 2048 i32.const {} i32.const 3072 i32.const {} i32.const 0 call $run\n", command.len(), args.len());
            let source = component_template()
                .replace("      call $box\n      call $box\n", &call)
                .replace("\"file.export\"", &format!("\"{command}\")\n    (data (i32.const 3072) \"{}\"", args.replace('"', "\\22")));
            std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
            let mut m = manifest();
            m["runtime"]["commands"] = json!([command]);
            m["runtime"]["permissions"] = json!({"command_groups":["file"],"files":[{"name":"outbox","read":true,"write":write}]});
            std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
            let mut s = Session::default();
            s.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
            s.plugin_state.grants.insert(
                "sample".into(),
                Grants {
                    package_hash: Some(read_package(&f.path()).unwrap().approval),
                    commands: None,
                    command_groups: BTreeSet::from(["file".into()]),
                    folders: vec![FileGrant { name: "outbox".into(), folder: outbox.clone(), read: true, write }],
                    fuel: None,
                    memory_mib: None,
                    input_folder: false,
                },
            );
            let saved = outbox.join("part.sc");
            let result = f.run(&mut s);
            if write {
                result.unwrap();
                assert!(saved.is_file(), "the design is saved in the granted folder");
            } else {
                let error = result.unwrap_err();
                assert!(
                    matches!(error.host_error(), Some(HostError::PermissionDenied { permission }) if permission.contains("`outbox` is not a folder this command may use")),
                    "{error}"
                );
                assert!(!saved.exists(), "a read-only grant writes nothing");
            }
        }
    }

    /// #43666: a file outside the plugin's folders is refused in words for the person who runs it,
    /// and in the agent's words when an agent does. Either way nothing is written.
    #[test]
    fn a_plugins_refused_file_is_explained_to_whoever_runs_it() {
        for agent in [false, true] {
            let f = Fixture::new("call $box");
            let outbox = f.0.join("outbox");
            std::fs::create_dir_all(&outbox).unwrap();
            let target = f.0.join("elsewhere.sc");
            let args = json!({"path": target.to_string_lossy().replace('\\', "/")}).to_string();
            let command = "file.save_as";
            let call = format!("      i32.const 2048 i32.const {} i32.const 3072 i32.const {} i32.const 0 call $run\n", command.len(), args.len());
            let source = component_template()
                .replace("      call $box\n      call $box\n", &call)
                .replace("\"file.export\"", &format!("\"{command}\")\n    (data (i32.const 3072) \"{}\"", args.replace('"', "\\22")));
            std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
            let mut m = manifest();
            m["runtime"]["commands"] = json!([command]);
            m["runtime"]["permissions"] = json!({"command_groups":["file"],"files":[{"name":"outbox","read":true,"write":true}]});
            std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
            let mut s = Session::default();
            s.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
            s.plugin_state.grants.insert(
                "sample".into(),
                Grants {
                    commands: None,
                    package_hash: Some(read_package(&f.path()).unwrap().approval),
                    command_groups: BTreeSet::from(["file".into()]),
                    folders: vec![FileGrant { name: "outbox".into(), folder: outbox.clone(), read: true, write: true }],
                    fuel: None,
                    memory_mib: None,
                    input_folder: false,
                },
            );
            let scope = agent.then(|| solidcraft_io::vfs::PathScope::new([f.0.clone()]));
            let error = solidcraft_io::vfs::scoped(scope, || f.run(&mut s)).unwrap_err().to_string();
            if agent {
                assert!(error.contains("outside the folders this agent may use"), "{error}");
            } else {
                assert!(error.contains("outside the folders this plugin may use") && error.contains("Preferences > Plugins"), "{error}");
                assert!(error.contains("outbox") && !error.contains("--allow-path") && !error.contains(r"\\?\"), "{error}");
            }
            assert!(!target.exists());
        }
    }

    #[test]
    fn hand_installed_plugins_get_no_legacy_or_other_plugins_folder_grants() {
        let f = Fixture::new("call $box");
        std::fs::write(f.0.join("sample/plugin.wasm"), file_component(false)).unwrap();
        std::fs::write(f.0.join("sample/secret.txt"), "test data").unwrap();
        let mut m = manifest();
        m["runtime"]["permissions"] = json!({"files":[{"name":"project","read":true,"write":false}]});
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        let grant = FileGrant { name: "project".into(), folder: f.0.join("sample"), read: true, write: false };
        s.plugin_state.file_grants.push(grant.clone());
        s.plugin_state.grants.insert("another-plugin".into(), Grants { folders: vec![grant], ..Default::default() });
        let error = f.run(&mut s).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { .. })), "{error}");
        assert!(s.doc.features.is_empty());
    }

    #[test]
    fn only_the_running_plugins_stored_command_groups_authorize_sensitive_calls() {
        let f = Fixture::new("call $box");
        let command = "settings.profile.list";
        let source = component_template();
        let arguments = r#"{\22length\22:2,\22width\22:3,\22height\22:4}"#;
        assert!(source.contains(arguments));
        let source = source
            .replace("\"solid.box\"", &format!("\"{command}\""))
            .replace(
                "i32.const 9\n      i32.const 1024\n      i32.const 33",
                &format!("i32.const {}\n      i32.const 1024\n      i32.const 2", command.len()),
            )
            .replace(arguments, "{}");
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(&source).unwrap()).unwrap();
        let mut m = manifest();
        m["runtime"]["commands"] = json!([command]);
        m["runtime"]["permissions"] = json!({"command_groups":["app"]});
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        s.plugin_state.command_groups.insert("app".into());
        s.plugin_state.grants.insert("another-plugin".into(), Grants { command_groups: BTreeSet::from(["app".into()]), ..Default::default() });
        let error = f.run(&mut s).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { permission }) if permission.contains("app")), "{error}");
        let bytes =
            solidcraft_io::safe_zip::write(&[("plugin.json", &serde_json::to_vec(&m).unwrap()), ("plugin.wasm", &wat::parse_str(&source).unwrap())])
                .unwrap();
        let zip = f.0.join("package.zip");
        std::fs::write(&zip, bytes).unwrap();
        s.plugin_state.plugins_dir = Some(f.0.join("installed"));
        s.execute("plugin.install", &json!({"path":zip,"approve":{"command_groups":["app"]}})).unwrap();
        assert_eq!(f.run(&mut s).unwrap()["result"], json!({}));
        s.plugin_state.grants.remove("sample");
        assert!(matches!(f.run(&mut s).err().as_ref().and_then(EngineError::host_error), Some(HostError::PermissionDenied { .. })));
        assert!(s.doc.features.is_empty());
    }

    #[test]
    fn doc_info_in_a_plugin_run_needs_the_doc_grant_and_names_the_users_design() {
        let f = Fixture::new("call $box");
        let source = component_template()
            .replace(
                "      call $box\n      call $box\n",
                "      call $box i32.const 2048 i32.const 8 i32.const 3072 i32.const 2 i32.const 0 call $run\n",
            )
            .replace("file.export", "doc.info\")\n    (data (i32.const 3072) \"{}");
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(&source).unwrap()).unwrap();
        let mut m = manifest();
        m["runtime"]["commands"] = json!(["solid.box", "doc.info"]);
        m["runtime"]["permissions"] = json!({"command_groups":["doc"]});
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let file = f.0.join("Bracket.sc").to_string_lossy().into_owned();
        let mut s = Session::default();
        s.execute("file.save_as", &json!({"path": file})).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        let before = s.execute("doc.info", &json!({})).unwrap();
        let error = f.run(&mut s).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { permission }) if permission.contains("`doc`")), "{error}");
        assert!(s.doc.features.is_empty() && s.undo.is_empty());
        let approval = read_package(&f.path()).unwrap().approval;
        s.plugin_state.grants.insert(
            "sample".into(),
            Grants { package_hash: Some(approval.clone()), command_groups: BTreeSet::from(["doc".to_string()]), ..Default::default() },
        );
        assert_eq!(f.run(&mut s).unwrap()["result"], before, "saved before the run, though the run's box came first");
        assert_eq!((s.doc.features.len(), s.path.as_deref()), (1, Some(file.as_str())));
        assert_eq!(std::fs::read(&file).unwrap(), bytes, "the run wrote nothing to the file");
        // What the run was told stays in the run: the user's session keeps none of it.
        assert_eq!((s.plugin_state.caller_design.as_ref(), s.source_path.as_deref()), (None, None));
        // The desktop's worker: a copy of a copy, neither with a `path`.
        let now = s.execute("doc.info", &json!({})).unwrap();
        assert_eq!(now["unsaved"], true);
        let params = json!({"path": f.path(), "approval": approval, "entry": "make", "params": {}});
        let prepared = s.scratch().compute_commands(&[("plugin.run".into(), params)], None).unwrap();
        assert!(prepared.is_current(&s));
        let replies = s.accept_commands(prepared).unwrap();
        assert_eq!(replies[0].1["result"], now, "{replies:?}");
        assert_eq!(s.doc.features.len(), 2);
        assert_eq!((s.plugin_state.caller_design.as_ref(), s.source_path.as_deref()), (None, None));
    }

    #[test]
    fn document_close_in_a_plugin_run_needs_the_doc_grant() {
        assert_eq!(command_group("document.close"), Some("doc"));
        let f = Fixture::new("call $box");
        let command = "document.close";
        let source = component_template();
        let arguments = r#"{\22length\22:2,\22width\22:3,\22height\22:4}"#;
        assert!(source.contains(arguments));
        let source = source
            .replace("\"solid.box\"", &format!("\"{command}\""))
            .replace(
                "i32.const 9\n      i32.const 1024\n      i32.const 33",
                &format!("i32.const {}\n      i32.const 1024\n      i32.const 2", command.len()),
            )
            .replace(arguments, "{}");
        std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(&source).unwrap()).unwrap();
        let mut m = manifest();
        m["runtime"]["commands"] = json!([command]);
        let missing_group = parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").unwrap_err().to_string();
        assert!(missing_group.contains("needs \"doc\" in runtime.permissions.command_groups"), "{missing_group}");
        m["runtime"]["permissions"] = json!({"command_groups":["doc"]});
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let file = f.0.join("Saved.sc").to_string_lossy().into_owned();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":2,"width":3,"height":4})).unwrap();
        s.execute("file.save_as", &json!({"path": file})).unwrap();
        let id_before = s.document_id.clone();
        let error = f.run(&mut s).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { permission }) if permission.contains("`doc`")), "{error}");
        assert_eq!((s.document_id.as_str(), s.path.as_deref(), s.doc.features.len()), (id_before.as_str(), Some(file.as_str()), 1));
    }

    /// #34836: a plugin calling `sketch.insert_dxf` with inline `text` needs no `file` permission;
    /// calling it with `path` is refused unless `file` is requested and granted.
    #[test]
    fn plugin_can_insert_inline_dxf_without_file_permission_but_not_from_path() {
        let dxf = r#"0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0\n20\n0\n11\n10\n21\n0\n0\nENDSEC\n0\nEOF\n"#;
        let command = "sketch.insert_dxf";
        let build_plugin = |f: &Fixture, args_json: &str| {
            let call =
                format!("      i32.const 2048 i32.const {} i32.const 3072 i32.const {} i32.const 0 call $run\n", command.len(), args_json.len());
            let escaped = args_json.replace('\\', "\\5c").replace('"', "\\22");
            let source = component_template()
                .replace("      call $box\n      call $box\n", &call)
                .replace("\"file.export\"", &format!("\"{command}\")\n    (data (i32.const 3072) \"{escaped}\""));
            std::fs::write(f.0.join("sample/plugin.wasm"), wat::parse_str(source).unwrap()).unwrap();
            let mut m = manifest();
            m["runtime"]["commands"] = json!([command]);
            std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        };

        // Inline text without `file` permission succeeds on an existing sketch.
        let f = Fixture::new("call $box");
        let mut s = Session::default();
        let sketch = s.execute("sketch.create", &json!({"plane": "XY"})).unwrap()["sketch"].as_u64().unwrap();
        let inline_args = format!(r#"{{"text":"{dxf}","sketch":{sketch}}}"#);
        build_plugin(&f, &inline_args);
        let reply = f.run(&mut s).unwrap();
        assert_eq!(reply["result"]["sketch"], json!(sketch), "{reply}");
        assert_eq!(reply["result"]["curves"], json!(1), "{reply}");

        // Live preview (`dry_run`) clears `grants.command_groups`; inline text still succeeds even
        // when the manifest requests `file` for normal runs.
        let mut preview_manifest = manifest();
        preview_manifest["runtime"]["commands"] = json!([command]);
        preview_manifest["runtime"]["permissions"] = json!({"command_groups": ["file"]});
        std::fs::write(f.0.join("sample/plugin.json"), preview_manifest.to_string()).unwrap();
        let mut preview = s.scratch();
        preview.plugin_state.preview = true;
        preview.plugin_state.grants.insert(
            "sample".into(),
            Grants { package_hash: Some(read_package(&f.path()).unwrap().approval), command_groups: BTreeSet::new(), ..Default::default() },
        );
        let preview_reply = f.run(&mut preview).unwrap();
        assert_eq!(preview_reply["result"]["sketch"], json!(sketch), "{preview_reply}");
        assert_eq!(preview_reply["result"]["curves"], json!(1), "{preview_reply}");

        // Reading from `path` (alone or combined with `text`) without `file` permission is refused.
        for args in [format!(r#"{{"path":"part.dxf","sketch":{sketch}}}"#), format!(r#"{{"text":"{dxf}","path":"part.dxf","sketch":{sketch}}}"#)] {
            let f_path = Fixture::new("call $box");
            build_plugin(&f_path, &args);
            let error = f_path.run(&mut s).unwrap_err();
            assert!(
                matches!(error.host_error(), Some(HostError::PermissionDenied { permission }) if permission.contains("`file`")),
                "{args}: {error}"
            );
        }
    }

    /// `plugin.check` finds what Install and a call would refuse, with a fix for each, and runs
    /// no plugin code: the fixture's component would trap if it ran.
    #[test]
    fn check_reports_each_refusal_with_its_fix_and_runs_nothing() {
        let f = Fixture::new("unreachable");
        let mut s = Session::default();
        let check = |s: &mut Session, path: &str| s.execute("plugin.check", &json!({"path":path})).unwrap();
        let good = check(&mut s, &f.path());
        assert_eq!((good["ok"].as_bool(), good["kind"].as_str()), (Some(true), Some("command")), "{good}");
        assert_eq!(good["problems"], json!([]));
        assert_eq!(good["approval"], s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"], "one hash for one package");
        // The package as it ships: a .zip, checked by the installer's own reader.
        let component = std::fs::read(f.0.join("sample/plugin.wasm")).unwrap();
        let zip = |manifest: &Value, component: &[u8]| {
            let path = f.0.join("package.zip");
            let manifest = serde_json::to_vec(manifest).unwrap();
            std::fs::write(&path, solidcraft_io::safe_zip::write(&[("plugin.json", &manifest), ("plugin.wasm", component)]).unwrap()).unwrap();
            path.to_string_lossy().into_owned()
        };
        let zipped = check(&mut s, &zip(&manifest(), &component));
        assert_eq!((zipped["ok"].as_bool(), &zipped["approval"]), (Some(true), &good["approval"]));
        // Hidden files and the tests folder stay out of a package folder's check.
        std::fs::create_dir_all(f.0.join("sample/tests")).unwrap();
        std::fs::write(f.0.join("sample/tests/big.bin"), vec![0u8; 17 << 20]).unwrap();
        std::fs::write(f.0.join("sample/.notes"), b"x").unwrap();
        assert_eq!(check(&mut s, &f.path())["problems"], json!([]));
        // A name the .zip reader refuses is refused in a folder too (Windows cannot even make it).
        #[cfg(unix)]
        {
            std::fs::write(f.0.join("sample/notes\\old.txt"), b"x").unwrap();
            let reply = check(&mut s, &f.path());
            assert_eq!((reply["ok"].as_bool(), reply["problems"][0]["field"].as_str()), (Some(false), Some("package")), "{reply}");
            assert!(reply["problems"][0]["problem"].as_str().unwrap().contains("backslash"), "{reply}");
            std::fs::remove_file(f.0.join("sample/notes\\old.txt")).unwrap();
            std::fs::create_dir_all(f.0.join("sample/notes")).unwrap();
            std::fs::write(f.0.join("sample/notes/old.txt"), b"x").unwrap();
            assert_eq!(check(&mut s, &f.path())["problems"], json!([]), "a plain path in a folder is fine");
            std::fs::remove_dir_all(f.0.join("sample/notes")).unwrap();
        }
        let fields = |reply: &Value| -> Vec<(String, String)> {
            reply["problems"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (p["severity"].as_str().unwrap().into(), p["field"].as_str().unwrap().into()))
                .collect()
        };
        for (mutate, field) in [
            ((|m: &mut Value| m["runtime"]["permissions"] = json!({"net": true})) as fn(&mut Value), "runtime.permissions.net"),
            (|m: &mut Value| m["id"] = json!("Sample"), "id"),
            (|m: &mut Value| m["capabilities"] = json!(["commands@0.3"]), "capabilities"),
            (|m: &mut Value| m["runtime"]["commands"] = json!(["file.export"]), "runtime.commands"),
            (|m: &mut Value| m["runtime"]["limits"]["deadline_ms"] = json!(60_000), "runtime.limits.deadline_ms"),
            (|m: &mut Value| m["runtime"]["limits"]["fuel"] = json!(10_000_000_000_001_u64), "runtime.limits.fuel"),
            (|m: &mut Value| m["runtime"]["limits"]["host_calls"] = json!(300), "runtime.limits.host_calls"),
            (|m: &mut Value| m["runtime"]["module"] = json!("missing.wasm"), "runtime.module"),
            (|m: &mut Value| m["surprise"] = json!(true), "manifest"),
        ] {
            let mut m = manifest();
            mutate(&mut m);
            let reply = check(&mut s, &zip(&m, &component));
            assert_eq!(reply["ok"], false, "{m}");
            assert_eq!(fields(&reply).first(), Some(&("error".to_string(), field.to_string())), "{reply}");
            assert!(reply["problems"].as_array().unwrap().iter().all(|p| !p["fix"].as_str().unwrap().is_empty()), "{reply}");
        }
        // Memory over the ceiling installs once the user approves it: a warning.
        let mut m = manifest();
        m["runtime"]["limits"]["memory_mib"] = json!(512);
        let reply = check(&mut s, &zip(&m, &component));
        assert_eq!((reply["ok"].as_bool(), fields(&reply)), (Some(true), vec![("warning".to_string(), "runtime.limits.memory_mib".to_string())]));
        m["runtime"]["limits"] = json!({"fuel":10_000_000_000_000_u64,"memory_mib":64,"deadline_ms":5000});
        let reply = check(&mut s, &zip(&m, &component));
        assert_eq!((reply["ok"].as_bool(), fields(&reply)), (Some(true), vec![("warning".to_string(), "runtime.limits.fuel".to_string())]));
        // An entry with no host UI is reported as declared; naming a slot as well is refused.
        let mut m = manifest();
        m["runtime"]["entries"] = json!([{"name":"make","effect":"edit","host_ui":false}]);
        let reply = check(&mut s, &zip(&m, &component));
        assert_eq!((reply["ok"].as_bool(), reply["entries"][0]["host_ui"].as_bool()), (Some(true), Some(false)), "{reply}");
        m["runtime"]["entries"][0]["slots"] = json!([{"kind":"menu","name":"File"}]);
        let reply = check(&mut s, &zip(&m, &component));
        assert_eq!(
            (reply["ok"].as_bool(), fields(&reply).first()),
            (Some(false), Some(&("error".to_string(), "runtime.entries.make.host_ui".to_string()))),
            "{reply}"
        );
        // A core module, and a command component declared as an importer, do not link.
        let core = wat::parse_str("(module)").unwrap();
        let reply = check(&mut s, &zip(&manifest(), &core));
        assert!(reply["problems"][0]["fix"].as_str().unwrap().contains("wasm-tools component new"), "{reply}");
        let importer = json!({"id":"sample","name":"Sample","version":"1","capabilities":["formats@0.1"],"runtime":{"module":"plugin.wasm",
            "commands":[],"entries":[{"name":"convert","kind":"importer","extensions":["smp"]}]}});
        assert_eq!(fields(&check(&mut s, &zip(&importer, &component))), vec![("error".to_string(), "component".to_string())]);
        // A folder named apart from its id still checks, with a note.
        std::fs::rename(f.0.join("sample"), f.0.join("sample-src")).unwrap();
        let renamed = check(&mut s, &f.0.join("sample-src").to_string_lossy());
        assert_eq!((renamed["ok"].as_bool(), fields(&renamed)), (Some(true), vec![("warning".to_string(), "id".to_string())]));
        std::fs::rename(f.0.join("sample-src"), f.0.join("sample")).unwrap();
        assert!(s.doc.features.is_empty() && s.undo.is_empty(), "checking changes nothing");
        assert!(!f.0.join("installed").exists(), "and installs nothing");
    }

    #[test]
    fn inspect_and_check_describe_capability_negotiation_without_running_plugins() {
        let f = Fixture::new("unreachable");
        let mut m = manifest();
        m["min_host_version"] = json!(env!("CARGO_PKG_VERSION"));
        m["optional_capabilities"] = json!(["storage@0.1", "future@0.1"]);
        m["runtime"]["data_format"] = json!(1);
        m["extensions"] = json!({"future":{"revision":2},"permissions":{"net":true}});
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        let inspected = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap();
        let checked = s.execute("plugin.check", &json!({"path":f.path()})).unwrap();
        assert_eq!(checked["ok"], true, "{checked}");
        assert_eq!(inspected["granted_capabilities"], json!(["commands@0.1", "storage@0.1"]));
        assert_eq!(checked["granted_capabilities"], inspected["granted_capabilities"]);
        for field in ["min_host_version", "optional_capabilities", "extensions"] {
            assert_eq!(inspected["manifest"][field], m[field]);
            assert_eq!(checked[field], m[field]);
        }
        assert!(s.plugin_state.grants.is_empty() && s.doc.features.is_empty() && s.undo.is_empty());
        // A future host requirement wins over both an unknown field and an unknown capability.
        m["min_host_version"] = json!("999999.0.0");
        m["capabilities"] = json!(["future@0.1"]);
        m["future_field"] = json!(true);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let checked = s.execute("plugin.check", &json!({"path":f.path()})).unwrap();
        assert_eq!(checked["ok"], false);
        assert_eq!(checked["problems"][0]["field"], "min_host_version");
        let problem = checked["problems"][0]["problem"].as_str().unwrap();
        assert!(problem.contains("999999.0.0") && problem.contains(env!("CARGO_PKG_VERSION")), "{checked}");
        assert!(!checked["problems"][0]["fix"].as_str().unwrap().is_empty());
        assert!(s.execute("plugin.inspect", &json!({"path":f.path()})).is_err());
    }

    #[test]
    fn check_reports_the_same_package_image_problems_for_commands_and_importers() {
        let valid = br#"<svg viewBox="0 0 64 64"><circle cx="32" cy="32" r="8" fill="currentColor"/></svg>"#;
        let invalid = br#"<svg viewBox="0 0 64 64"><rect width="64" height="64"/></svg>"#;
        let f = Fixture::new("unreachable");
        let mut s = Session::default();
        let command = std::fs::read(f.0.join("sample/plugin.wasm")).unwrap();
        let (package, version) = API.split_once('@').unwrap();
        let importer = wat::parse_str(include_str!("importer_fixture.wat").replace("__PACKAGE__", package).replace("__VERSION__", version)).unwrap();
        let mut command_problems = Vec::new();
        for kind in ["command", "importer"] {
            let mut m = manifest();
            m["runtime"]["entries"] = json!([{"name":"make","kind":kind,"input_schema":{"type":"object"}}]);
            let component = if kind == "importer" {
                m["capabilities"] = json!(["formats@0.1"]);
                m["runtime"]["commands"] = json!([]);
                m["runtime"]["entries"][0]["extensions"] = json!(["smp"]);
                &importer
            } else {
                &command
            };
            std::fs::write(f.0.join("sample/plugin.wasm"), component).unwrap();
            let large = vec![b' '; images::MAX_BYTES + 1];
            let files = [
                ("valid.svg", valid.as_slice()),
                ("invalid.svg", invalid.as_slice()),
                ("small.svg", b"<svg viewBox='0 0 32 32'></svg>".as_slice()),
                ("binary.svg", &[0xff]),
                ("large.svg", large.as_slice()),
                ("colour.svg", br##"<svg viewBox="0 0 64 64"><circle cx="32" cy="32" r="8" fill="#ff00ff"/></svg>"##.as_slice()),
                ("clip.svg", br#"<svg viewBox="0 0 64 64"><g clip-path="url(other.svg#c)"></g></svg>"#.as_slice()),
                ("mask.svg", br#"<svg viewBox="0 0 64 64"><path d="M8 8L56 56" mask="url(other.svg#m)"/></svg>"#.as_slice()),
                ("closing-tag.svg", br#"<svg viewBox="0 0 64 64"><g></defs></svg>"#.as_slice()),
                ("close-path.svg", br#"<svg viewBox="0 0 64 64"><path d="M8 8L56 8L56 56Z 1 2"/></svg>"#.as_slice()),
            ];
            for (name, bytes) in &files {
                std::fs::write(f.0.join("sample").join(name), bytes).unwrap();
            }
            let mut actual = Vec::new();
            for (annotation, warning) in [
                (None, false),
                (Some(json!("valid.svg")), false),
                (Some(json!("missing.svg")), true),
                (Some(json!("invalid.svg")), true),
                (Some(json!("small.svg")), true),
                (Some(json!("binary.svg")), true),
                (Some(json!("large.svg")), true),
                (Some(json!("colour.svg")), true),
                (Some(json!("clip.svg")), true),
                (Some(json!("mask.svg")), true),
                (Some(json!("closing-tag.svg")), true),
                (Some(json!("close-path.svg")), true),
                (Some(json!("../valid.svg")), true),
                (Some(json!(7)), true),
            ] {
                m["runtime"]["entries"][0]["input_schema"] = json!({"type":"object"});
                if let Some(annotation) = annotation {
                    m["runtime"]["entries"][0]["input_schema"][images::KEY] = annotation;
                }
                let manifest = serde_json::to_vec(&m).unwrap();
                std::fs::write(f.0.join("sample/plugin.json"), &manifest).unwrap();
                let folder = s.execute("plugin.check", &json!({"path":f.path()})).unwrap();
                assert_eq!((folder["ok"].as_bool(), folder["kind"].as_str()), (Some(true), Some(kind)), "{folder}");
                assert_eq!(folder["problems"].as_array().unwrap().len(), usize::from(warning), "{folder}");
                if warning {
                    assert_eq!(folder["problems"][0]["severity"], "warning");
                    assert_eq!(folder["problems"][0]["field"], "runtime.entries.make.input_schema.x-solidcraft-icon");
                    assert!(folder["problems"][0]["fix"].as_str().unwrap().contains("generic plugin icon"));
                }
                let mut zipped = vec![("plugin.json", manifest.as_slice()), ("plugin.wasm", component.as_slice())];
                zipped.extend(files.iter().copied());
                let path = f.0.join("package.zip");
                std::fs::write(&path, solidcraft_io::safe_zip::write(&zipped).unwrap()).unwrap();
                let zip = s.execute("plugin.check", &json!({"path":path})).unwrap();
                assert_eq!(zip["problems"], folder["problems"], "a folder and its zip use the same image checks");
                actual.push(folder["problems"].clone());
            }
            // A ribbon group's icon is loaded with the entries' images, so it gets their checks.
            if kind == "command" {
                std::fs::write(f.0.join("sample/relative.svg"), br#"<svg viewBox="0 0 64 64"><path d="M8 8H56V56Z"/></svg>"#).unwrap();
                for (icon, reason) in
                    [("valid.svg", None), ("relative.svg", Some("path command H is not supported")), ("missing.svg", Some("not found"))]
                {
                    m["runtime"]["entries"][0]["input_schema"] = json!({"type":"object"});
                    m["runtime"]["ribbon_groups"] = json!([{"label":"Group","icon":icon,"entries":["make"]}]);
                    std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
                    let grouped = s.execute("plugin.check", &json!({"path":f.path()})).unwrap();
                    assert_eq!(grouped["ok"], true, "{grouped}");
                    let problems = grouped["problems"].as_array().unwrap();
                    assert_eq!(problems.len(), usize::from(reason.is_some()), "{grouped}");
                    if let Some(reason) = reason {
                        assert_eq!(problems[0]["severity"], "warning");
                        assert_eq!(problems[0]["field"], "runtime.ribbon_groups.0.icon");
                        assert!(problems[0]["problem"].as_str().unwrap().contains(reason), "{grouped}");
                    }
                }
                m["runtime"].as_object_mut().unwrap().remove("ribbon_groups");
                std::fs::remove_file(f.0.join("sample/relative.svg")).unwrap();
            }
            let options: Vec<_> = (0..=images::MAX_IMAGES)
                .map(|index| {
                    let name = format!("option-{index:02}.svg");
                    std::fs::write(f.0.join("sample").join(&name), valid).unwrap();
                    json!({"const":index.to_string(),"x-solidcraft-icon":name})
                })
                .collect();
            m["runtime"]["entries"][0]["input_schema"] = json!({"type":"object","properties":{"choice":{"type":"string","oneOf":options}}});
            std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
            let crowded = s.execute("plugin.check", &json!({"path":f.path()})).unwrap();
            assert_eq!(crowded["ok"], true);
            assert_eq!(crowded["problems"].as_array().unwrap().len(), 1, "only images after the limit are left out");
            assert_eq!(crowded["problems"][0]["field"], "runtime.entries.make.input_schema.properties.choice.oneOf.64.x-solidcraft-icon");
            actual.push(crowded["problems"].clone());
            if kind == "command" {
                command_problems = actual;
            } else {
                assert_eq!(actual, command_problems, "importer annotations get exactly the command image checks");
            }
        }
    }

    #[test]
    fn check_reports_panel_button_package_icon_problems_and_ignores_registry_icons() {
        let valid = br#"<svg viewBox="0 0 64 64"><circle cx="32" cy="32" r="8" fill="currentColor"/></svg>"#;
        let valid_alt = br#"<svg viewBox="0 0 64 64"><circle cx="32" cy="32" r="12" fill="currentColor"/></svg>"#;
        let invalid = br#"<svg viewBox="0 0 64 64"><rect width="64" height="64"/></svg>"#;
        let colour = br##"<svg viewBox="0 0 64 64"><circle cx="32" cy="32" r="8" fill="#ff00ff"/></svg>"##;
        let small = br#"<svg viewBox="0 0 32 32"></svg>"#;
        let large = vec![b' '; images::MAX_BYTES + 1];
        let f = Fixture::new("unreachable");
        let mut s = Session::default();
        let (package, version) = API.split_once('@').unwrap();
        let command = wat::parse_str(
            include_str!("../../../craft-plugin-wasm/src/ui_fixture.wat")
                .replace("__PACKAGE__", package)
                .replace("__VERSION__", version)
                .replace("__COMMAND__", "solid.box")
                .replace("__COMMAND_LEN__", "9")
                .replace("__ARGS__", "{}")
                .replace("__ARGS_LEN__", "2"),
        )
        .unwrap();
        std::fs::write(f.0.join("sample/plugin.wasm"), &command).unwrap();
        let files = [
            ("icons/up.svg", valid.as_slice()),
            ("icons/invalid.svg", invalid.as_slice()),
            ("icons/colour.svg", colour.as_slice()),
            ("icons/small.svg", small.as_slice()),
            ("icons/large.svg", large.as_slice()),
        ];
        std::fs::create_dir_all(f.0.join("sample/icons")).unwrap();
        for (name, bytes) in &files {
            std::fs::write(f.0.join("sample").join(name), bytes).unwrap();
        }
        let panel_manifest = |toolbar_icon: serde_json::Value, button_icon: serde_json::Value| {
            let mut m = manifest();
            m["capabilities"] = json!(["commands@0.2", "ui@0.1"]);
            m["runtime"]["entries"] = json!([{"name":"make","kind":"command","input_schema":{"type":"object"}}]);
            m["runtime"]["ui"] = json!({
                "ui_version": 1,
                "panels": [{
                    "id": "ops",
                    "title": "Operations",
                    "zones": ["right"],
                    "layout": {
                        "root": 0,
                        "nodes": [
                            {"widget": {"group": [1, 2]}},
                            {"widget": {"toolbar": [
                                {"label": "Up", "icon": toolbar_icon, "entry": "make"},
                                {"label": "Stock", "icon": "box", "entry": "make"},
                                {"label": "Plain", "icon": null, "entry": "make"}
                            ]}},
                            {"widget": {"button": {"label": "Run", "icon": button_icon, "entry": "make"}}}
                        ]
                    }
                }]
            });
            m
        };
        for (toolbar_icon, button_icon, expected_field) in [
            (json!("icons/up.svg"), json!("icons/up.svg"), None),
            (json!("box"), json!(null), None),
            (json!("icons/missing.svg"), json!("icons/up.svg"), Some("runtime.ui.panels.ops.layout.nodes.1.widget.toolbar.0.icon")),
            (json!("icons/invalid.svg"), json!("icons/up.svg"), Some("runtime.ui.panels.ops.layout.nodes.1.widget.toolbar.0.icon")),
            (json!("icons/colour.svg"), json!("icons/up.svg"), Some("runtime.ui.panels.ops.layout.nodes.1.widget.toolbar.0.icon")),
            (json!("icons/small.svg"), json!("icons/up.svg"), Some("runtime.ui.panels.ops.layout.nodes.1.widget.toolbar.0.icon")),
            (json!("icons/large.svg"), json!("icons/up.svg"), Some("runtime.ui.panels.ops.layout.nodes.1.widget.toolbar.0.icon")),
            (json!("../up.svg"), json!("icons/up.svg"), Some("runtime.ui.panels.ops.layout.nodes.1.widget.toolbar.0.icon")),
            (json!("icons/up.svg"), json!("icons/missing.svg"), Some("runtime.ui.panels.ops.layout.nodes.2.widget.button.icon")),
        ] {
            let m = panel_manifest(toolbar_icon, button_icon);
            let bytes = serde_json::to_vec(&m).unwrap();
            std::fs::write(f.0.join("sample/plugin.json"), &bytes).unwrap();
            let folder = s.execute("plugin.check", &json!({"path":f.path()})).unwrap();
            assert_eq!(folder["ok"], true, "{folder}");
            let problems = folder["problems"].as_array().unwrap();
            assert_eq!(problems.len(), usize::from(expected_field.is_some()), "{folder}");
            if let Some(field) = expected_field {
                assert_eq!(problems[0]["severity"], "warning");
                assert_eq!(problems[0]["field"], field);
            }
            let mut zipped = vec![("plugin.json", bytes.as_slice()), ("plugin.wasm", command.as_slice())];
            zipped.extend(files.iter().copied());
            let zip_path = f.0.join("panel-icons.zip");
            std::fs::write(&zip_path, solidcraft_io::safe_zip::write(&zipped).unwrap()).unwrap();
            let zip = s.execute("plugin.check", &json!({"path":zip_path})).unwrap();
            assert_eq!(zip["problems"], folder["problems"], "a folder and its zip use the same panel icon checks");
        }

        // Changing a package SVG icon does not alter the plugin's approval hash.
        let m = panel_manifest(json!("icons/up.svg"), json!("box"));
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let before = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        std::fs::write(f.0.join("sample/icons/up.svg"), valid_alt).unwrap();
        let after = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        assert_eq!(before, after, "panel icons are excluded from the approval hash like entry icons");

        // Panel icons share the 64-image cap with entry icons.
        let options: Vec<_> = (0..images::MAX_IMAGES)
            .map(|index| {
                let name = format!("a-{index:02}.svg");
                std::fs::write(f.0.join("sample").join(&name), valid).unwrap();
                json!({"const":index.to_string(),"x-solidcraft-icon":name})
            })
            .collect();
        std::fs::write(f.0.join("sample/z-panel.svg"), valid).unwrap();
        let mut crowded_manifest = panel_manifest(json!("z-panel.svg"), json!(null));
        crowded_manifest["runtime"]["entries"][0]["input_schema"] =
            json!({"type":"object","properties":{"choice":{"type":"string","oneOf":options}}});
        std::fs::write(f.0.join("sample/plugin.json"), crowded_manifest.to_string()).unwrap();
        let crowded = s.execute("plugin.check", &json!({"path":f.path()})).unwrap();
        assert_eq!(crowded["ok"], true);
        let problems = crowded["problems"].as_array().unwrap();
        assert_eq!(problems.len(), 1, "{crowded}");
        assert_eq!(problems[0]["field"], "runtime.ui.panels.ops.layout.nodes.1.widget.toolbar.0.icon");
        assert!(problems[0]["problem"].as_str().unwrap().contains("more than 64 images"), "{crowded}");
    }

    /// What a plugin changed stays within its folders, whoever ran it, until the person's own next change.
    #[test]
    fn what_a_plugin_changed_stays_within_its_folders() {
        let f = Fixture::new("call $box");
        let mut s = Session::default();
        assert!(s.changed_within.is_none(), "a person's design has no limit");
        f.run(&mut s).unwrap();
        let within = s.changed_within.clone().expect("the plugin's folders");
        assert!(within.check(&std::env::current_exe().unwrap().to_string_lossy()).is_err(), "no other folder");
        s.execute("solid.box", &json!({"corner": [100, 0, 0], "length": 5, "width": 5, "height": 5})).unwrap();
        assert!(s.changed_within.is_none(), "the person's own change has no limit");
        // A round that doesn't fit is taken back after the design was changed for it.
        let refused = |s: &mut Session| {
            let generation = s.doc_generation;
            assert!(s.execute("solid.fillet", &json!({"edges": [[105, 2.5, 5]], "radius": 50})).is_err());
            assert_ne!(s.doc_generation, generation, "it was changed and put back");
        };
        solidcraft_io::vfs::scoped(Some(within), || refused(&mut s));
        assert!(s.changed_within.is_none(), "a refused command sets no limit");
        f.run(&mut s).unwrap();
        refused(&mut s);
        assert!(s.changed_within.is_some(), "nor does it lift one");
        // Run by an agent with folders of its own.
        let exe = std::env::current_exe().unwrap();
        let agent = solidcraft_io::vfs::PathScope::new([f.0.clone(), exe.parent().unwrap().to_path_buf()]);
        assert!(agent.check(&exe.to_string_lossy()).is_ok());
        let mut s = Session::default();
        solidcraft_io::vfs::scoped(Some(agent), || f.run(&mut s)).unwrap();
        let within = s.changed_within.clone().expect("the plugin's folders");
        assert!(within.check(&exe.to_string_lossy()).is_err(), "not all of the agent's");
    }

    #[test]
    fn installed_plugins_run_with_only_the_approved_folders() {
        let f = Fixture::new("call $box");
        std::fs::write(f.0.join("secret.txt"), "{}").unwrap();
        let mut m = manifest();
        m["runtime"]["permissions"] = json!({"files":[{"name":"project","read":true,"write":false}]});
        let bytes =
            solidcraft_io::safe_zip::write(&[("plugin.json", &serde_json::to_vec(&m).unwrap()), ("plugin.wasm", &file_component(false))]).unwrap();
        let zip = f.0.join("package.zip");
        std::fs::write(&zip, bytes).unwrap();
        let mut s = Session::default();
        s.plugin_state.plugins_dir = Some(f.0.join("installed"));
        let installed = s.execute("plugin.install", &json!({"path":zip})).unwrap();
        let path = installed["folder"].clone();
        let approval = s.execute("plugin.inspect", &json!({"path":path})).unwrap()["approval"].clone();
        let params = json!({"path":path,"approval":approval,"entry":"make"});
        assert!(matches!(
            s.execute("plugin.run", &params).err().as_ref().and_then(EngineError::host_error),
            Some(HostError::PermissionDenied { .. })
        ));
        s.execute(
            "plugin.install",
            &json!({"path":zip,"replace":true,"approve":{"folders":[{"name":"project","path":f.0,"read":true,"write":false}]}}),
        )
        .unwrap();
        assert_eq!(s.plugin_state.grants["sample"].folders[0].folder, f.0);
        assert!(s.execute("plugin.run", &params).is_ok());
        s.execute("plugin.remove", &json!({"id":"sample","remove_user_data":false})).unwrap();
        assert!(!s.plugin_state.grants.contains_key("sample"));
        assert!(s.execute("plugin.run", &params).is_err());
    }

    /// A last failed run belongs to the package that ran: after the plugin is replaced or removed,
    /// its panel and `plugin.last_failure` do not report it. A dry run installs nothing. So do its
    /// listeners' failures (shown in Preferences and its panels) and what they returned.
    #[test]
    fn replacing_or_removing_a_plugin_forgets_its_last_failed_run() {
        let f = Fixture::new("call $box");
        let component = std::fs::read(f.0.join("sample/plugin.wasm")).unwrap();
        let bytes =
            solidcraft_io::safe_zip::write(&[("plugin.json", &serde_json::to_vec(&manifest()).unwrap()), ("plugin.wasm", &component)]).unwrap();
        let zip = f.0.join("package.zip");
        std::fs::write(&zip, bytes).unwrap();
        let mut s = Session::default();
        s.plugin_state.plugins_dir = Some(f.0.join("installed"));
        s.execute("plugin.install", &json!({"path":zip})).unwrap();
        let fail = |s: &mut Session| {
            for plugin in ["sample", "another"] {
                s.plugin_state.run_failures.record(plugin, "make", "an earlier trap");
                s.plugin_state.listener_failures.insert(plugin.into(), "watch: an earlier trap".into());
                s.plugin_state.listener_entry_failures.entry(plugin.into()).or_default().insert("watch".into(), "an earlier trap".into());
                std::sync::Arc::make_mut(&mut s.plugin_state.listener_data).insert(format!("{plugin}.watch"), json!(1));
            }
        };
        let kept = |s: &Session| {
            let state = &s.plugin_state;
            let mut kept: Vec<String> = state.listener_failures.keys().chain(state.listener_entry_failures.keys()).cloned().collect();
            kept.extend(state.listener_data.keys().cloned());
            kept
        };
        fail(&mut s);
        s.execute("plugin.install", &json!({"path":zip,"replace":true,"dry_run":true})).unwrap();
        assert!(s.plugin_state.run_failures.get("sample").is_some(), "a dry run replaces nothing");
        s.execute("plugin.install", &json!({"path":zip,"replace":true})).unwrap();
        assert!(s.plugin_state.run_failures.get("sample").is_none(), "replaced");
        assert_eq!(kept(&s), ["another", "another", "another.watch"], "replaced");
        fail(&mut s);
        s.execute("plugin.remove", &json!({"id":"sample","remove_user_data":false})).unwrap();
        assert!(s.plugin_state.run_failures.get("sample").is_none(), "removed");
        assert_eq!(kept(&s), ["another", "another", "another.watch"], "removed");
        assert!(s.plugin_state.run_failures.get("another").is_some(), "another plugin keeps its own");
        std::fs::remove_dir_all(&f.0).unwrap();
    }

    #[test]
    fn stored_grants_refuse_same_id_packages_with_different_manifest_or_component() {
        let f = Fixture::new("call $box");
        let mut m = manifest();
        m["runtime"]["permissions"] = json!({"command_groups":["app"],"files":[{"name":"project","read":true,"write":true}]});
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        let installed = f.install(&mut s, json!({"command_groups":["app"],"folders":[{"name":"project","path":f.0,"read":true,"write":true}]}));
        let trusted = read_package(&installed).unwrap();
        assert_eq!(s.plugin_state.grants["sample"].package_hash.as_deref(), Some(trusted.approval.as_str()));
        let other = Fixture::new("call $box");
        m["version"] = json!("0.2.0");
        std::fs::write(other.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let grants = s.plugin_state.grants.clone();
        assert!(grants["sample"].command_groups.contains("app"));
        assert_eq!(grants["sample"].folders.len(), 1);
        for change_component in [false, true] {
            if change_component {
                std::fs::copy(f.0.join("sample/plugin.json"), other.0.join("sample/plugin.json")).unwrap();
                std::fs::write(other.0.join("sample/plugin.wasm"), component("call $box call $box")).unwrap();
            }
            let error = other.run(&mut s).unwrap_err();
            assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { permission }) if permission.contains("re-approval")), "{error}");
            assert!(s.doc.features.is_empty(), "refuse before even non-sensitive plugin edits");
            assert!(s.plugin_state.file_grants.is_empty() && s.plugin_state.command_groups.is_empty());
            assert_eq!(s.plugin_state.grants, grants, "inspection cannot change approved grants");
        }
        s.execute("plugin.run", &json!({"path":installed,"approval":trusted.approval,"entry":"make"})).unwrap();
        assert_eq!(s.doc.features.len(), 1, "the installed package still runs");
    }

    #[test]
    fn stored_grants_require_reapproval_after_installed_package_changes() {
        let f = Fixture::new("call $box");
        let mut s = Session::default();
        let installed = f.install(&mut s, json!({}));
        let old_hash = s.plugin_state.grants["sample"].package_hash.clone();
        let mut m = manifest();
        m["version"] = json!("0.2.0");
        for path in [f.0.join("sample/plugin.json"), Path::new(&installed).join("plugin.json")] {
            std::fs::write(path, m.to_string()).unwrap();
        }
        let inspected = s.execute("plugin.inspect", &json!({"path":installed})).unwrap();
        let args = json!({"path":installed,"approval":inspected["approval"],"entry":"make"});
        let error = s.execute("plugin.run", &args).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { permission }) if permission.contains("re-approval")), "{error}");
        assert!(s.doc.features.is_empty());
        assert_eq!(s.plugin_state.grants["sample"].package_hash, old_hash);
        f.install(&mut s, json!({}));
        assert_ne!(s.plugin_state.grants["sample"].package_hash, old_hash);
        s.execute("plugin.run", &args).unwrap();
        assert_eq!(s.doc.features.len(), 1);
    }

    #[test]
    fn legacy_stored_grants_require_reapproval_instead_of_trusting_an_inspection() {
        let f = Fixture::new("call $box");
        let mut s = Session::default();
        let legacy: Grants = serde_json::from_value(json!({"command_groups":["app"],"folders":[]})).unwrap();
        assert_eq!(legacy.package_hash, None);
        s.plugin_state.grants.insert("sample".into(), legacy.clone());
        let error = f.run(&mut s).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { permission }) if permission.contains("re-approval")), "{error}");
        assert_eq!(s.plugin_state.grants["sample"], legacy);
        assert!(s.doc.features.is_empty() && s.plugin_state.file_grants.is_empty());
        f.install(&mut s, json!({}));
        f.run(&mut s).unwrap();
        assert!(s.plugin_state.grants["sample"].command_groups.is_empty());
        assert_eq!(s.doc.features.len(), 1);
    }

    #[test]
    fn omitted_entry_params_are_objects_in_both_call_forms() {
        let f = Fixture::new("i32.const 0 i32.const 0 i32.store i32.const 4 local.get 2 i32.store i32.const 8 local.get 3 i32.store");
        let mut s = Session::default();
        let inspected = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap();
        let direct = s.execute("plugin.run", &json!({"path":f.path(),"approval":inspected["approval"],"entry":"make"})).unwrap();
        let namespaced = s.execute("sample.make", &json!({"approval":inspected["approval"]})).unwrap();
        assert_eq!(direct["result"], json!({}));
        assert_eq!(direct["result"], namespaced["result"]);
    }

    /// A component whose entry runs `storage.set` with `{"document":{"teeth":24}}`.
    fn storage_component() -> Vec<u8> {
        let template = component_template();
        let code = "      call $box\n      call $box\n";
        let data = "    (data (;2;) (i32.const 2048) \"file.export\")\n";
        assert!(template.contains(code) && template.contains(data));
        let source = template.replacen(code, "      i32.const 2560 i32.const 11 i32.const 3072 i32.const 25 i32.const 0 call $run\n", 1).replacen(
            data,
            &format!(
                "{data}    (data (i32.const 2560) \"storage.set\")\n    (data (i32.const 3072) \"{{\\22document\\22:{{\\22teeth\\22:24}}}}\")\n"
            ),
            1,
        );
        wat::parse_str(source).unwrap()
    }
    #[test]
    fn expected_design_and_form_guard_both_apply_to_the_same_plugin_call() {
        let f = Fixture::new("call $box");
        let mut s = Session::default();
        let expected = s.design_token();
        let revision = s.design_revision();
        let approval = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        let mut args = json!({"path":f.path(),"approval":approval,"entry":"make","expected_design":expected,
            "form_guard":{"document_id":"another-design","revision":revision}});
        let before = s.doc.clone();
        let reply = s.execute("plugin.run", &args).unwrap();
        assert_eq!(reply["form_validation"]["changed"], true, "a current design token still requires form acknowledgement");
        assert_eq!(s.doc, before);
        assert!(s.undo.is_empty(), "revalidation does not run the entry");

        args["form_guard"]["document_id"] = json!(s.document_id);
        let reply = s.execute("plugin.run", &args).unwrap();
        assert!(reply.get("form_validation").is_none(), "both current guards permit execution");
        assert_eq!(s.undo.len(), 1);
        let actual = s.design_token();
        assert_ne!(expected, actual);
        let after = s.doc.clone();
        let error = s.execute("plugin.run", &args).unwrap_err();
        assert_eq!(
            error.host_error(),
            Some(&HostError::StaleRevision { expected, actual }),
            "a stale explicit design token refuses the call even when its form guard is stale too"
        );
        assert_eq!(s.doc, after);
        assert_eq!(s.undo.len(), 1);
    }

    /// #35773: an undo puts back an older id counter, and the next edit raises it before it runs
    /// (#28014). That is no change of the design: a form opened after the undo runs at once. One
    /// opened before a real edit is reviewed once, and runs with the revision the review gave.
    #[test]
    fn a_form_opened_after_an_undo_runs_and_an_older_one_is_reviewed_once() {
        let f = Fixture::new("call $box");
        let approval = Session::default().execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        let call = |s: &Session, revision: u64| json!({"path":f.path(),"approval":approval,"entry":"make","form_guard":{"document_id":s.document_id,"revision":revision}});
        let plane = |s: &mut Session, offset: u32| s.execute("construct.plane.offset", &json!({"base":"XY","offset":offset})).unwrap();
        let mut s = Session::default();
        plane(&mut s, 10);
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc.next_id < s.issued_ids, "the undo left the id counter behind");
        let revision = s.design_revision();
        s.execute("construct.plane.offset", &json!({"base":"No such plane","offset":10})).unwrap_err();
        assert_eq!(s.design_revision(), revision, "a refused edit keeps the revision");
        let args = call(&s, revision);
        let reply = s.execute("plugin.run", &args).unwrap();
        assert!(reply.get("form_validation").is_none(), "nothing changed since the form opened: {reply}");
        assert_ne!(s.design_revision(), revision, "the run's own edit is a new revision");

        let mut s = Session::default();
        let opened = s.design_revision();
        plane(&mut s, 10);
        plane(&mut s, 20);
        s.execute("edit.undo", &json!({})).unwrap();
        let args = call(&s, opened);
        let reply = s.execute("plugin.run", &args).unwrap();
        assert_eq!(reply["form_validation"]["changed"], true, "a real edit is reviewed: {reply}");
        let checked = reply["form_validation"]["revision"].as_u64().unwrap();
        assert_eq!(checked, s.design_revision(), "the review names the revision the design still has");
        let args = call(&s, checked);
        let reply = s.execute("plugin.run", &args).unwrap();
        assert!(reply.get("form_validation").is_none(), "reviewed once: {reply}");
    }

    #[test]
    fn edit_form_apply_replaces_storage_once_and_stale_inputs_are_revalidated() {
        let f = Fixture::new("call $box");
        std::fs::write(f.0.join("sample/plugin.wasm"), storage_component()).unwrap();
        let mut m = manifest();
        m["capabilities"] = json!(["commands@0.1", "storage@0.1"]);
        m["runtime"]["commands"] = json!(["storage.set"]);
        m["runtime"]["data_format"] = json!(1);
        m["runtime"]["entries"] = json!([{"name":"make","input_schema":{"type":"object","properties":{
            "depth":{"type":"number","minimum":0},
            "edges":{"type":"array","x-solidcraft-selection":{"version":1,"accept":["edge"]}}
        }}}]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        s.plugin_state.storage_caller =
            Some(storage::StorageCaller { id: "sample".into(), name: "Sample".into(), version: "0.1.0".into(), data_format: 1 });
        s.execute("storage.set", &json!({"document":{"teeth":12}})).unwrap();
        s.plugin_state.storage_caller = None;
        let before = s.doc.clone();
        let undo = s.undo.len();
        let inspected = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap();
        let guard = json!({"document_id":s.document_id,"revision":s.design_revision()});
        let mut args = json!({"path":f.path(),"approval":inspected["approval"],"entry":"make","params":{"depth":5,"edges":[]},"form_guard":guard});
        let prepared = s.scratch().compute_commands(&[("plugin.run".into(), args.clone())], None).unwrap();
        assert_eq!(s.doc, before, "preview/cancel does not commit");
        drop(prepared);
        assert_eq!(s.doc, before, "cancel compares equal");
        let reply = s.execute("plugin.run", &args).unwrap();
        assert!(reply.get("form_validation").is_none(), "{reply}");
        assert_eq!(s.undo.len(), undo + 1);
        assert_eq!(s.execute("storage.get", &json!({"plugin":"sample"})).unwrap()["document"]["teeth"], 24);
        let after = s.doc.clone();
        s.execute("edit.undo", &json!({})).unwrap();
        assert_eq!(s.doc, before);
        s.execute("edit.redo", &json!({})).unwrap();
        assert_eq!(s.doc, after);
        let history = s.undo.len();
        args["params"]["edges"] = json!([{"type":"edge","body":"deleted","index":0,"point":[0,0,0]}]);
        let stale = s.execute("plugin.run", &args).unwrap();
        assert_eq!(stale["form_validation"]["changed"], true);
        assert_eq!(stale["form_validation"]["errors"]["edges"]["kind"], "missing_pick");
        assert_eq!(s.doc, after);
        assert_eq!(s.undo.len(), history, "revalidation never runs the entry");
        args["params"] = json!({"depth":-1});
        args["form_guard"]["revision"] = json!(s.design_revision());
        let invalid = s.execute("plugin.run", &args).unwrap();
        assert_eq!(invalid["form_validation"]["errors"]["depth"]["kind"], "invalid_value");
        args["params"] = json!({"depth":5});
        let prepared = s.scratch().compute_commands(&[("plugin.run".into(), args)], None).unwrap();
        s.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
        assert!(s.accept_commands(prepared).is_err(), "a design change between validation and acceptance rejects the transaction");
    }

    #[test]
    fn a_plugin_keeps_its_data_in_the_design_as_one_undo_step_and_a_newer_formats_data_stays_read_only() {
        let f = Fixture::new("call $box");
        std::fs::write(f.0.join("sample/plugin.wasm"), storage_component()).unwrap();
        let write_manifest = |data_format: u32| {
            let mut m = manifest();
            m["capabilities"] = json!(["commands@0.1", "storage@0.1"]);
            m["runtime"]["commands"] = json!(["storage.set"]);
            m["runtime"]["data_format"] = json!(data_format);
            std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        };
        write_manifest(2);
        let mut s = Session::default();
        s.plugin_state.plugins_dir = Some(f.0.join("installed"));
        f.run(&mut s).unwrap();
        assert_eq!(s.undo.len(), 1);
        let data = s.execute("storage.get", &json!({"plugin":"sample"})).unwrap();
        assert_eq!((data["document"].clone(), data["format"].clone(), data["name"].clone()), (json!({"teeth":24}), json!(2), json!("Sample")));
        // Only the plugin's own run writes it.
        assert!(s.execute("storage.set", &json!({"document":{}})).unwrap_err().to_string().contains("only a plugin changes its data"));
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc.plugin_data.is_empty(), "one undo takes the data out again");
        s.execute("edit.redo", &json!({})).unwrap();
        let saved = solidcraft_io::write_design_container(&s.doc).unwrap();
        // A plain JSON design can't carry the data: saving one is refused, and nothing is written.
        let json = f.0.join("with-data.json");
        let refused = s.execute("file.save", &json!({"path": json.to_string_lossy(), "format": "json"})).unwrap_err().to_string();
        assert!(refused.contains("plugin files that a .json design can't carry"), "{refused}");
        assert!(!json.exists());

        // Opened where the plugin is not installed, the data is kept and says whose it is.
        let mut elsewhere = Session::new(solidcraft_io::read_design(&saved).unwrap());
        elsewhere.plugin_state.plugins_dir = Some(f.0.join("installed"));
        let listed = elsewhere.execute("storage.list", &json!({})).unwrap();
        assert_eq!(listed["plugins"][0]["status"], "missing");
        assert_eq!((listed["plugins"][0]["name"].clone(), listed["plugins"][0]["read_only"].clone()), (json!("Sample"), json!(true)));
        assert_eq!(elsewhere.doc.plugin_data, s.doc.plugin_data);

        // An older version of the plugin reads the data but never changes it.
        write_manifest(1);
        let before = (s.doc.to_json(), s.doc.plugin_data.clone());
        let refused = f.run(&mut s).unwrap_err().to_string();
        assert!(refused.contains("saved by a newer version of the plugin (data format 2; this version writes 1)"), "{refused}");
        assert_eq!(((s.doc.to_json(), s.doc.plugin_data.clone()), s.undo.len()), (before, 1));
        assert_eq!(s.execute("storage.list", &json!({})).unwrap()["plugins"][0]["status"], "older");
        // A newer one migrates it: the next write saves it in the newer format.
        write_manifest(3);
        assert_eq!(s.execute("storage.list", &json!({})).unwrap()["plugins"][0]["status"], "migrate");
        f.run(&mut s).unwrap();
        assert_eq!(s.execute("storage.get", &json!({"plugin":"sample"})).unwrap()["format"], 3);
        // storage commands need the capability.
        let mut m = manifest();
        m["runtime"]["commands"] = json!(["storage.get"]);
        let refused = parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").unwrap_err().to_string();
        assert!(refused.contains("needs the storage capability"), "{refused}");
    }
    #[test]
    fn a_plugin_with_optional_storage_keeps_only_its_own_data() {
        let f = Fixture::new("call $box");
        let mut m = manifest();
        m["optional_capabilities"] = json!(["storage@0.1", "future@0.1"]);
        m["runtime"]["commands"] = json!(["storage.set"]);
        m["runtime"]["data_format"] = json!(1);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        std::fs::write(f.0.join("sample/plugin.wasm"), storage_component()).unwrap();
        let mut s = Session::default();
        s.doc_mut().plugin_data.insert("other/data.json".into(), br#"{"kept":true}"#.as_slice().into());
        f.run(&mut s).unwrap();
        assert_eq!(s.execute("storage.get", &json!({"plugin":"sample"})).unwrap()["document"], json!({"teeth":24}));
        assert_eq!(s.doc.plugin_data["other/data.json"].as_bytes(), br#"{"kept":true}"#);
        assert!(s.plugin_state.storage_caller.is_none() && s.plugin_state.grants.is_empty());
        assert!(s.execute("storage.set", &json!({"document":{}})).is_err());
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(!s.doc.plugin_data.contains_key("sample/data.json"));
        assert!(s.doc.plugin_data.contains_key("other/data.json"));
    }
    #[test]
    fn cancelling_a_long_job_changes_nothing() {
        let f = Fixture::new("call $box (loop br 0)");
        let mut m = manifest();
        m["runtime"]["entries"] = json!([{"name":"make","job":true}]);
        m["runtime"]["limits"]["fuel"] = json!(u64::MAX / 2);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        s.plugin_limits.max_fuel = u64::MAX;
        let before = s.doc.to_json();
        // Cancelled from the operations panel (its watch), it stops and nothing of it lands. The
        // job's own deadline is tested in the runtime crate.
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        let stop = progress.clone();
        let canceller = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            stop.cancel();
        });
        let failure = solidcraft_doc::progress::watch(progress, || f.run(&mut s)).unwrap_err().to_string();
        canceller.join().unwrap();
        assert!(failure.contains("cancelled"), "{failure}");
        assert_eq!((s.doc.to_json(), s.undo.len()), (before, 0));
    }

    #[test]
    fn named_calls_preserve_input_pass_through() {
        let f = Fixture::new("i32.const 0 i32.const 0 i32.store i32.const 4 local.get 2 i32.store i32.const 8 local.get 3 i32.store");
        let mut m = manifest();
        m["runtime"]["entries"] = json!([{"name":"make","input_schema":{"type":"object","properties":{"size":{"type":"number","minimum":1}}}}]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        let approval = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap()["approval"].clone();
        for inputs in [json!({"colour":"red"}), json!({"size":0}), json!({"size":"large"})] {
            let result = s.execute("sample.make", &json!({"approval":approval,"params":inputs})).unwrap();
            assert_eq!(result["result"], inputs, "direct calls pass inputs to the plugin unchanged");
        }
    }

    #[test]
    fn a_scoped_fresh_session_lists_installed_commands_before_tools_are_requested() {
        let f = Fixture::new("call $box");
        let mut installed = Session::default();
        f.install(&mut installed, json!({}));
        let mut s = Session::default();
        s.plugin_state.plugins_dir = installed.plugin_state.plugins_dir.clone();
        assert!(s.plugin_state.packages.is_empty());
        solidcraft_io::vfs::scoped(Some(Default::default()), || {
            let listed = s.execute("plugin.list", &json!({})).unwrap();
            assert_eq!(listed["plugins"].as_array().unwrap().len(), 1, "{listed}");
            assert_eq!(listed["plugins"][0]["commands"], json!(["sample.make"]));
        });
    }

    /// An installed plugin's entry is a tool: listed with its plugin's text and strict inputs,
    /// called by name as one undo step, gone from the listing once turned off or removed.
    #[test]
    fn installed_entries_are_tools_that_run_as_one_undo_step_until_removed() {
        let f = Fixture::new("call $box");
        let mut m = manifest();
        m["description"] = json!("Makes a box");
        m["runtime"]["entries"] = json!([{"name":"make","input_schema":{"type":"object","properties":{"size":{"type":"number"}}}}]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let mut s = Session::default();
        f.install(&mut s, json!({}));
        let listed = s.execute("plugin.tools", &json!({})).unwrap();
        let tools = listed["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 1, "{listed}");
        let tool = &tools[0];
        assert_eq!(
            (&tool["name"], &tool["kind"], &tool["plugin"], &tool["effect"]),
            (&json!("sample.make"), &json!("command"), &json!("sample"), &json!("edit"))
        );
        assert_eq!((&tool["plugin_name"], &tool["description"]), (&json!("Sample"), &json!("Makes a box")));
        assert_eq!(tool["input_schema"]["additionalProperties"], false, "the listed inputs are as strict as the check");
        assert!(tool.get("approval").is_none(), "a listing reads no component");
        let approval = s.execute("plugin.tools", &json!({"name":"sample.make"})).unwrap()["tools"][0]["approval"].clone();
        assert!(approval.is_string());
        let undo = s.undo.len();
        s.execute("sample.make", &json!({"approval": approval, "params": {"size": 2}})).unwrap();
        assert_eq!((s.doc.features.len(), s.undo.len()), (1, undo + 1));
        s.execute("edit.undo", &json!({})).unwrap();
        assert!(s.doc.features.is_empty(), "one undo takes back the whole call");
        s.disabled_plugins.insert("sample".into());
        assert_eq!(s.execute("plugin.tools", &json!({})).unwrap()["tools"], json!([]));
        s.disabled_plugins.clear();
        assert_eq!(s.execute("plugin.tools", &json!({})).unwrap()["tools"].as_array().unwrap().len(), 1);
        s.execute("plugin.remove", &json!({"id":"sample","remove_user_data":false})).unwrap();
        assert_eq!(s.execute("plugin.tools", &json!({})).unwrap()["tools"], json!([]));
    }

    #[test]
    fn a_named_refusal_distinguishes_an_approved_folder_outside_the_session_from_a_missing_grant() {
        use solidcraft_io::vfs::{PathScope, scoped};

        let f = Fixture::new("call $box");
        std::fs::write(f.0.join("sample/plugin.wasm"), file_component(true)).unwrap();
        let mut m = manifest();
        m["runtime"]["permissions"] = json!({"files":[{"name":"project","read":true,"write":true}]});
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let parent = f.0.join("projects");
        let folder = parent.join("private-output");
        std::fs::create_dir_all(&folder).unwrap();
        let mut installer = Session::default();
        installer.plugin_state.stored = Some(Default::default());
        f.install(&mut installer, json!({"folders":[{"name":"project","path":folder,"read":true,"write":true}]}));

        // A later agent session has to read the approval from the store.
        let mut s = Session::default();
        s.plugin_state.plugins_dir = installer.plugin_state.plugins_dir.clone();
        s.plugin_state.stored = Some(Default::default());
        let call = |s: &mut Session, scope| {
            scoped(Some(scope), || {
                let approval = s.execute("plugin.tools", &json!({"name":"sample.make"})).unwrap()["tools"][0]["approval"].clone();
                s.execute("sample.make", &json!({"approval":approval}))
            })
        };
        let target = folder.join("secret.txt");
        let denied = call(&mut s, PathScope::default()).unwrap_err().to_string();
        assert!(!target.exists());
        assert!(denied.contains("this session"), "{denied}");
        assert!(!denied.contains("private-output") && !denied.contains(tools::APPROVE), "{denied}");
        assert!(structured_tool_error(&denied).is_none(), "{denied}");
        // It says how to let the agent into the folder: approving the plugin again changes nothing.
        assert!(denied.contains("needs no new approval") && denied.contains("--allow-path") && !denied.contains("Preferences"), "{denied}");
        let assistant = call(&mut s, PathScope::default().for_assistant()).unwrap_err().to_string();
        assert!(assistant.contains("Preferences > Assistant > Allowed folders"), "{assistant}");
        assert!(!target.exists());

        call(&mut s, PathScope::new([parent])).unwrap();
        assert_eq!(std::fs::read(target).unwrap(), b"changed");
    }

    /// Called by name, a refusal says which grant the plugin lacks and how to approve it, or
    /// which host import a read entry was refused; nothing waits for a dialog.
    #[test]
    fn a_named_call_names_the_missing_grant_and_the_refused_import() {
        let f = Fixture::new("call $box");
        std::fs::write(f.0.join("sample/plugin.wasm"), file_component(true)).unwrap();
        let mut m = manifest();
        m["runtime"]["permissions"] = json!({"files":[{"name":"project","read":true,"write":true}]});
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        let secret = f.0.join("secret.txt");
        std::fs::write(&secret, b"original").unwrap();
        let mut s = Session::default();
        f.install(&mut s, json!({}));
        let call = |s: &mut Session| {
            let approval = s.execute("plugin.tools", &json!({"name":"sample.make"})).unwrap()["tools"][0]["approval"].clone();
            s.execute("sample.make", &json!({"approval": approval})).unwrap_err().to_string()
        };
        let missing = call(&mut s);
        assert_eq!(
            structured_tool_error(&missing),
            Some(json!({"plugin":"sample","grant":"files.write:project","approve":tools::APPROVE})),
            "{missing}"
        );
        assert!(missing.contains("--keep-plugin-approvals"), "a local run reads stored approvals only with it: {missing}");
        // A read entry with the folder granted for writing is still refused the write.
        m["runtime"]["entries"] = json!([{"name":"make","effect":"read","input_schema":{"type":"object"}}]);
        std::fs::write(f.0.join("sample/plugin.json"), m.to_string()).unwrap();
        f.install(&mut s, json!({"folders":[{"name":"project","path":f.0,"read":true,"write":true}]}));
        let refused = call(&mut s);
        assert_eq!(structured_tool_error(&refused), Some(json!({"plugin":"sample","entry":"make","refused_import":"write-file"})), "{refused}");
        assert_eq!(std::fs::read(&secret).unwrap(), b"original");
        assert!(s.doc.features.is_empty());
        // The same entry run by a person (plugin.run, not by name) is refused the same write.
        let installed = s.plugin_state.packages["sample"].clone();
        let approval = read_package(&installed).unwrap().approval;
        let direct = s.execute("plugin.run", &json!({"path":installed,"approval":approval,"entry":"make"})).unwrap_err();
        assert!(direct.to_string().contains("write-file"), "{direct}");
        assert_eq!(std::fs::read(&secret).unwrap(), b"original");
    }

    #[test]
    fn metadata_only_discovery_preserves_the_explicitly_inspected_path() {
        let f = Fixture::new("call $box");
        std::fs::write(f.0.join("sample/plugin.json"), r#"{"id":"sample","name":"Metadata","version":"1"}"#).unwrap();
        std::fs::remove_file(f.0.join("sample/plugin.wasm")).unwrap();
        let mut s = Session::default();
        let inspected = s.execute("plugin.inspect", &json!({"path":f.path()})).unwrap();
        assert_eq!(inspected["manifest"]["name"], "Metadata");
        assert!(read_package(&f.path()).unwrap().component.is_empty());
        s.plugin_state.register_discovered("sample".into(), f.0.join("installed/sample").to_string_lossy().into_owned());
        s.plugin_state.register_discovered("other".into(), "installed/other".into());
        assert_eq!(s.plugin_state.packages["sample"], f.path());
        assert_eq!(s.plugin_state.packages["other"], "installed/other");
        let listed = s.execute("plugin.list", &json!({})).unwrap();
        let entry = listed["plugins"].as_array().unwrap().iter().find(|p| p["manifest"]["id"] == "sample").unwrap();
        assert_eq!(entry["manifest"]["name"], "Metadata");
        assert_eq!(entry["commands"], json!([]));
        assert!(s.execute("engine.commands", &json!({})).is_ok());
        let error = s.execute("plugin.run", &json!({"path":f.path(),"approval":inspected["approval"],"entry":"make"})).unwrap_err();
        assert!(error.to_string().contains("no executable runtime"));
    }
}

#[test]
fn evaluated_mesh_transfer_is_bounded_and_does_not_edit_the_design() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":2,"width":3,"height":4,"body_name":"Box"})).unwrap();
    let before = s.doc.to_json();
    let undo = s.undo.len();
    let result = s.execute("model.mesh", &json!({"body":"Box"})).unwrap();
    assert_eq!(result["frame"], "component-local-mm");
    let positions: Vec<[f64; 3]> = serde_json::from_value(result["positions"].clone()).unwrap();
    let triangles: Vec<[u32; 3]> = serde_json::from_value(result["triangles"].clone()).unwrap();
    assert!(!positions.is_empty() && positions.len() <= 8192);
    assert_eq!(triangles.len(), 12);
    assert!(triangles.iter().flatten().all(|i| (*i as usize) < positions.len()));
    for (axis, max) in [2., 3., 4.].into_iter().enumerate() {
        assert_eq!(positions.iter().map(|p| p[axis]).fold(f64::INFINITY, f64::min), 0.);
        assert_eq!(positions.iter().map(|p| p[axis]).fold(f64::NEG_INFINITY, f64::max), max);
        assert!(positions.iter().all(|p| p[axis].is_finite() && (0. ..=max).contains(&p[axis])));
    }
    assert_eq!(s.doc.to_json(), before);
    assert_eq!(s.undo.len(), undo);
    assert!(s.execute("model.mesh", &json!({"body":"Box","tolerance":0})).is_err());
    assert!(s.execute("model.mesh", &json!({"body":"Missing"})).is_err());
}

#[test]
fn evaluated_mesh_transfer_refuses_an_oversized_input_without_truncation() {
    let mut doc = solidcraft_doc::Document::default();
    doc.add_feature(
        solidcraft_doc::FeatureKind::MeshImport {
            file: "budget.stl".into(),
            meshes: vec![solidcraft_doc::MeshData {
                name: "Many".into(),
                positions: (0..8193).flat_map(|i| [i as f64, (i % 2) as f64, 0.]).collect(),
                triangles: (0..2731).flat_map(|i| [3 * i, 3 * i + 1, 3 * i + 2]).collect(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Budget mesh"),
    )
    .unwrap();
    doc.features.last_mut().unwrap().body_names = vec!["Many".into()];
    let mut s = Session::new(doc);
    let before = s.doc.to_json();
    assert!(s.execute("model.mesh", &json!({"body":"Many"})).unwrap_err().to_string().contains("transfer budget"));
    assert_eq!(s.doc.to_json(), before);
}

/// A session holding one mesh body, "Strip": a flat strip of `triangles` triangles, triangle `t`
/// over the points (k, 0, 0) and (k, 1, 0) numbered `t % period` to `t % period + 2`, each
/// triangle with three corners of its own, as an STL gives them. Every other triangle writes its
/// zero coordinates as `-0` (the import writes them as 0, so the body holds one sign).
fn strip_of_unshared_triangles(triangles: u32, period: u32) -> Session {
    let point = |k: u32, zero: f64| [f64::from(k / 2), f64::from(k % 2) + zero, zero];
    let positions: Vec<f64> = (0..triangles)
        .flat_map(|t| {
            let (k, zero) = (t % period, if t.is_multiple_of(2) { 0. } else { -0. });
            [point(k, zero), point(k + 1, zero), point(k + 2, zero)]
        })
        .flatten()
        .collect();
    let mut doc = solidcraft_doc::Document::default();
    doc.add_feature(
        solidcraft_doc::FeatureKind::MeshImport {
            file: "strip.stl".into(),
            meshes: vec![solidcraft_doc::MeshData {
                name: "Strip".into(),
                positions: positions.into(),
                triangles: (0..3 * triangles).collect(),
                color: None,
                corner_normals: Default::default(),
                fan_diagonals: Default::default(),
            }],
        },
        Some("Strip mesh"),
    )
    .unwrap();
    doc.features.last_mut().unwrap().body_names = vec!["Strip".into()];
    Session::new(doc)
}

#[test]
fn evaluated_mesh_transfer_shares_the_corners_of_an_unshared_mesh_body() {
    // 3000 triangles hand over 9000 corners, past the 8192-vertex budget unshared (#20627); at
    // 3002 distinct points the body fits
    let mut s = strip_of_unshared_triangles(3000, 3000);
    let before = s.doc.to_json();
    let result = s.execute("model.mesh", &json!({"body":"Strip"})).unwrap();
    let positions: Vec<[f64; 3]> = serde_json::from_value(result["positions"].clone()).unwrap();
    let triangles: Vec<[usize; 3]> = serde_json::from_value(result["triangles"].clone()).unwrap();
    assert_eq!(triangles.len(), 3000);
    assert_eq!(positions.len(), 3002, "one vertex per distinct point");
    let mut distinct = positions.iter().map(|p| p.map(|c| (c + 0.).to_bits())).collect::<Vec<_>>();
    distinct.sort_unstable();
    distinct.dedup();
    assert_eq!(distinct.len(), positions.len(), "no point is handed over twice");
    // every triangle keeps its corners where they were: three consecutive points of the strip
    // (the body may turn a triangle round, so its corners are compared as a set)
    let mut corners: Vec<[u64; 3]> = triangles
        .iter()
        .map(|tri| {
            let mut ks = tri.map(|i| {
                let [x, y, z] = positions[i];
                assert_eq!(z, 0.);
                (2. * x + y) as u64
            });
            ks.sort_unstable();
            ks
        })
        .collect();
    corners.sort_unstable();
    let expected: Vec<[u64; 3]> = (0..3000).map(|k| [k, k + 1, k + 2]).collect();
    assert_eq!(corners, expected);
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn shared_corners_count_both_zeros_as_one_point_and_never_share_what_is_not_finite() {
    // a mesh body arrives with -0 already written as 0, so -0 is tested on the sharing itself: a
    // tessellation can compute either sign at a point two faces share
    let corners = [[0., 1., 0.], [-0., 1., -0.], [f64::NAN, 0., 0.], [f64::NAN, 0., 0.], [2., 0., 0.]];
    let (positions, triangles) = crate::cmd::plugin_shared_corners(corners.into_iter(), &[[0, 1, 4], [2, 3, 4]]).unwrap();
    assert_eq!(positions.len(), 4, "{positions:?}");
    assert_eq!(triangles, vec![[0, 0, 3], [1, 2, 3]]);
    assert_eq!(positions[0], [0., 1., 0.]);
    assert!(crate::cmd::plugin_shared_corners(corners.into_iter(), &[[0, 1, 5]]).is_err(), "a corner it does not have");
}

#[test]
fn evaluated_mesh_transfer_past_the_triangle_budget_names_its_count() {
    // 16385 triangles over 3002 distinct points: only the triangle limit is passed
    let mut s = strip_of_unshared_triangles(16385, 3000);
    let before = s.doc.to_json();
    let message = s.execute("model.mesh", &json!({"body":"Strip"})).unwrap_err().to_string();
    assert!(message.contains("transfer budget: 16385 triangles, at most 16384"), "{message}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn evaluated_mesh_transfer_past_the_vertex_budget_after_sharing_is_refused() {
    // 8200 triangles over 8202 distinct points: past the vertex limit even shared
    let mut s = strip_of_unshared_triangles(8200, 8200);
    let before = s.doc.to_json();
    let message = s.execute("model.mesh", &json!({"body":"Strip"})).unwrap_err().to_string();
    assert!(message.contains("transfer budget: more than 8192 distinct vertices"), "{message}");
    assert_eq!(s.doc.to_json(), before);
}

#[test]
fn host_resource_policy_is_exact_user_state_and_never_design_data() {
    let defaults = HostLimits::default();
    assert_eq!((defaults.max_fuel, defaults.max_memory_mib), (100_000_000_000, 128));
    assert_eq!(serde_json::to_value(defaults).unwrap()["max_host_calls"], 256);
    assert_eq!(serde_json::to_value(defaults).unwrap()["max_deadline_ms"], 30000);
    let request = Limits::default();
    assert_eq!((request.fuel, request.memory_mib, request.deadline_ms), (10_000_000, 64, 5000));
    assert_eq!(serde_json::to_value(&request).unwrap()["host_calls"], 256);
    assert!(defaults.check(&request).is_ok());
    for limits in
        [HostLimits { max_fuel: 0, ..defaults }, HostLimits { max_memory_mib: 0, ..defaults }, HostLimits { max_memory_mib: 4097, ..defaults }]
    {
        assert!(limits.validate().is_err());
    }
    let mut m = manifest();
    m["runtime"]["limits"] = json!({"fuel":u64::MAX,"memory_mib":4096,"deadline_ms":30000});
    assert!(parse_manifest(&serde_json::to_vec(&m).unwrap(), "sample").is_ok());
    let policy = HostLimits { max_fuel: u64::MAX, max_memory_mib: 4096, ..Default::default() };
    assert_eq!(serde_json::from_str::<HostLimits>(&serde_json::to_string(&policy).unwrap()).unwrap(), policy);
    let mut s = Session { plugin_limits: policy, ..Default::default() };
    assert_eq!(s.scratch().plugin_limits, policy);
    s.execute("file.new", &json!({})).unwrap();
    assert_eq!(s.plugin_limits, policy);
    assert!(!s.doc.to_json().contains("max_fuel"));
    assert!(command_group("plugin.configure") == Some("plugin") && catalog_command("plugin.configure").is_none());
}

#[test]
fn command_effects_are_explicit_and_independent_of_undo() {
    let mut host = SolidCraftHost {
        input_folders: Vec::new(),
        session: Session::default(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    let catalog = host.command_catalog();
    for command in ["sketch.edit", "sketch.finish", "sketch.cancel", "solid.box", "sketch.export_dxf"] {
        assert_eq!(catalog.iter().find(|c| c.name == command).unwrap().effect, Effect::Edit, "{command}");
    }
    for command in [
        "model.mesh",
        "model.faces",
        "model.edges",
        "document.inspect",
        "timeline.inspect",
        "inspect.classify_points",
        "inspect.distance_to_body",
        "inspect.measure",
        "sketch.inspect",
        "sketch.solve",
        "doc.info",
        // Listings of the design that change nothing (#22038, #26186).
        "component.links",
        "component.list",
        "component.metadata",
        "contact.list",
        "explode.list",
        "expr.evaluate",
        "joint.list",
        "model.threads",
        "motion.list",
        "note.list",
        "parameters.list",
        // Reading the selection changes nothing (#34835).
        "selection.get",
    ] {
        assert_eq!(catalog.iter().find(|c| c.name == command).unwrap().effect, Effect::Read, "{command}");
    }
    assert_eq!(command_group("component.links"), Some("file"));
    // A read listener has no command-group grants. It can query exact geometry anyway.
    host.session.execute("solid.box", &json!({"length":2, "width":3, "height":4, "body_name":"Block"})).unwrap();
    host.session.plugin_state.listener_design = Some(Some(host.session.design_token()));
    let before = host.session.doc.clone();
    host.begin_transaction().unwrap();
    let queried = host.run_command("inspect.classify_points", &json!({"body":"Block", "points":[[1,1,1], [0,1,1]]})).unwrap();
    assert_eq!(queried["results"][0]["class"], "inside");
    assert_eq!(queried["results"][1]["class"], "on");
    assert_eq!(queried["results"][1]["normal"], json!([-1., 0., 0.]));
    let distances = host.run_command("inspect.distance_to_body", &json!({"body":"Block", "points":[[0.5,1,1]]})).unwrap();
    assert_eq!(distances["results"][0]["distance_mm"], -0.5);
    host.commit_transaction().unwrap();
    assert_eq!(host.session.doc, before);
    // A test-only command: its id goes through a variable so the icon audit, which reads command ids
    // registered under crates/engine/src, doesn't take this fixture for a real command without an icon.
    let id = "sample.new";
    let new = crate::cmd::CommandSpec::new(id, "New", |_, _| Ok(json!({}))).noundo();
    assert_eq!(new.effect, Effect::Edit);
}

#[test]
fn granted_roots_allow_hidden_ancestors_but_exclude_hidden_descendants() {
    let root = solidcraft_io::vfs::temp_dir().join(".settings/AppData/granted");
    let mut session = Session::default();
    session.plugin_state.file_grants = vec![
        FileGrant { name: "project".into(), folder: root.clone(), read: true, write: true },
        FileGrant { name: "hidden".into(), folder: root.join(".hidden"), read: true, write: false },
    ];
    let host = SolidCraftHost {
        input_folders: Vec::new(),
        session,
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    solidcraft_io::vfs::scoped(None, || {
        for write in [false, true] {
            assert!(host.authorize_file_path(&root.join("public.txt"), write).is_ok());
            assert!(host.authorize_file_path(&root.join(".env"), write).is_err());
            assert!(host.authorize_file_path(&root.join(".hidden/.env"), write).is_err());
            assert!(host.authorize_file_path(&root.parent().unwrap().join("sibling/public.txt"), write).is_err());
        }
        assert!(host.authorize_file_path(&root.join(".hidden/public.txt"), false).is_ok());
        assert!(host.authorize_file_path(&root.join(".hidden/public.txt"), true).is_err());
    });
}

#[test]
fn a_write_may_reach_a_missing_folder_exactly_when_its_nearest_existing_folder_is_in_scope() {
    // #20493: under `--allow-path`, `New/Deep/x.json` in an allowed folder needs folders that do not exist yet.
    let root = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-plugin-new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let outside = root.with_file_name(format!("solidcraft-plugin-new-outside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&outside);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let mut session = Session::default();
    session.plugin_state.file_grants = vec![FileGrant { name: "project".into(), folder: root.clone(), read: true, write: true }];
    let host = SolidCraftHost {
        session,
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
        input_folders: Vec::new(),
        messages: Vec::new(),
        usage: None,
        user_data: None,
    };
    solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([root.clone()])), || {
        assert!(host.authorize_file_path(&root.join("New/Deep/x.json"), true).is_ok(), "two missing levels inside the scope");
        assert!(host.authorize_file_path(&root.join("New/Deep/x.json"), false).is_err(), "a read still needs the path to exist");
        assert!(host.authorize_file_path(&root.join("../elsewhere/New/x.json"), true).is_err(), "outside the scope");
        assert!(host.authorize_file_path(&outside.join("New/Deep/x.json"), true).is_err(), "a missing folder under an out-of-scope one");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("link")).unwrap();
            assert!(host.authorize_file_path(&root.join("link/New/Deep/x.json"), true).is_err(), "an existing link out of scope");
        }
    });
    assert!(!root.join("New").exists() && !outside.join("New").exists(), "checking creates nothing");
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
}

/// Importer plugins: an installed importer opens the files it claims as new, unsaved designs.
#[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
mod importers {
    use super::*;

    fn importer_manifest(id: &str, extensions: &[&str], input_folder: bool) -> Value {
        json!({"id":id,"name":"Sample Importer","version":"1","capabilities":["formats@0.1"],"runtime":{
            "module":"importer.wasm","commands":[],"entries":[{"name":"convert","kind":"importer","extensions":extensions}],
            "limits":{"fuel":10_000_000,"memory_mib":2,"deadline_ms":5000,"stack_kib":16384},"permissions":{"input_folder":input_folder}}})
    }
    /// A session whose plugins folder holds the original importer fixture as `id`, and a folder of
    /// files to open. The fixture copies the start of the file it imports into the design.
    fn installed(name: &str, plugins: &[(&str, &[&str], bool)]) -> (Session, std::path::PathBuf) {
        let root = solidcraft_io::vfs::temp_dir().join(format!("sc-plugin-importer-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (package, version) = API.split_once('@').unwrap();
        let component = wat::parse_str(include_str!("importer_fixture.wat").replace("__PACKAGE__", package).replace("__VERSION__", version)).unwrap();
        for (id, extensions, input_folder) in plugins {
            let dir = root.join("plugins").join(id);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(dir.join("plugin.json"), importer_manifest(id, extensions, *input_folder).to_string()).unwrap();
            std::fs::write(dir.join("importer.wasm"), &component).unwrap();
        }
        std::fs::create_dir_all(root.join("files")).unwrap();
        let mut s = Session::default();
        s.plugin_state.plugins_dir = Some(root.join("plugins"));
        (s, root)
    }
    /// A small design's file bytes: what the fixture hands back as the imported design.
    fn design() -> Vec<u8> {
        let mut made = Session::new(solidcraft_doc::Document::new("Bracket"));
        made.execute("solid.box", &json!({"length":10,"width":20,"height":5})).unwrap();
        solidcraft_io::write_design(&made.doc).unwrap()
    }
    fn put(root: &Path, name: &str, bytes: &[u8]) -> String {
        let path = root.join("files").join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    }

    /// An importer that logs a line and then panics or traps keeps that line, as a command does
    /// (#26185).
    #[test]
    fn a_trapping_importer_keeps_the_lines_it_logged_before_it_stopped() {
        let (mut s, root) = installed("logged-trap", &[("smp", &["smp"], false)]);
        std::fs::write(root.join("plugins/smp/importer.wasm"), log_then_trap("importer", "import-file")).unwrap();
        let path = put(&root, "part.smp", b"part");
        let failure = s.execute("doc.open", &json!({"path": path})).unwrap_err().to_string();
        assert!(failure.starts_with("Sample Importer") && failure.contains("part.smp"), "{failure}");
        assert!(failure.contains("trap=UnreachableCodeReached"), "{failure}");
        assert!(failure.contains("The last lines the plugin logged before it stopped:\nerror: LOGGED: about to stop"), "{failure}");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Owner: opening a file the user picked is never stopped by an arbitrary limit. The fixture's
    /// W works through about 100 million fuel, past the manifest's 50 million and its 1 ms, and
    /// still opens, on a stopped clock (a test's) and on the running one (the app's).
    #[test]
    fn an_importer_opening_a_file_runs_past_its_manifests_fuel_and_time_limits() {
        let (mut s, root) = installed("clock", &[("smp", &["smp"], false)]);
        let mut m = importer_manifest("smp", &["smp"], false);
        m["runtime"]["limits"] = json!({"fuel":50_000_000,"memory_mib":2,"deadline_ms":1,"stack_kib":16384});
        std::fs::write(root.join("plugins/smp/plugin.json"), m.to_string()).unwrap();
        let mut work = b"W".to_vec();
        work.extend(design());
        for stopped in [true, false] {
            s.plugin_state.set_time_limit_clock_stopped(stopped);
            let error = s.execute("doc.open", &json!({"path": put(&root, "work.smp", &work)})).unwrap_err();
            // It ran to the end: what it wrote (a W before the design) is what SolidCraft refuses.
            assert!(error.host_error().is_none_or(|e| !matches!(e, HostError::Exhausted { .. })), "{stopped}: {error}");
            assert!(error.to_string().contains("a design SolidCraft can't read"), "{stopped}: {error}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_claimed_file_opens_as_a_new_unsaved_design_with_its_loss_report() {
        let (mut s, root) = installed("open", &[("smp", &["smp", "stl"], false)]);
        let listed = s.execute("plugin.list", &json!({})).unwrap();
        assert_eq!(listed["importers"][0]["id"], "smp.convert");
        assert_eq!(listed["plugins"][0]["commands"], json!([]), "an importer is not a command");
        assert_eq!(listed["plugins"][0]["manifest"]["runtime"]["entries"][0]["effect"], "open", "it opens a new design, it does not edit");
        let opened = s.execute("doc.open", &json!({"path": put(&root, "bracket.smp", &design())})).unwrap();
        assert_eq!(
            (opened["format"].as_str(), opened["plugin"].as_str(), opened["bodies"].as_u64()),
            (Some("smp.convert"), Some("Sample Importer"), Some(1))
        );
        assert_eq!(opened["loss_report"]["summary"], "Copied the file");
        assert_eq!(opened["loss_report"]["items"][0]["severity"], "dropped");
        assert_eq!(s.doc.name, "Bracket");
        assert!(s.path.is_none() && s.is_dirty() && s.undo.is_empty(), "a new design, not saved anywhere yet");
        // SolidCraft reads .stl itself: doc.open keeps its own reader, file.import uses the plugin.
        let stl = put(&root, "part.stl", &design());
        assert!(s.execute("doc.open", &json!({"path": stl})).map_or(true, |r| r.get("loss_report").is_none()));
        assert_eq!(s.execute("file.import", &json!({"path": stl})).unwrap()["format"], "smp.convert");
        assert_eq!(s.execute("doc.open", &json!({"path": stl, "format": "smp.convert"})).unwrap()["bodies"], 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Insert Design with an importer's file: the importer's design comes in as a linked component
    /// and the link names the importer, so the file is read again by it.
    #[test]
    fn an_importers_file_inserts_as_a_linked_component_that_names_its_importer() {
        let (mut s, root) = installed("insert-linked", &[("smp", &["smp"], false)]);
        let file = put(&root, "bracket.smp", &design());
        assert!(crate::cmd::runs_plugin_importer(&s, "component.insert_design", &json!({"path": file})));
        assert!(!crate::cmd::runs_plugin_importer(&s, "component.insert_design", &json!({"path": "part.sc"})));
        let before = s.doc.name.clone();
        let inserted = s.execute("component.insert_design", &json!({"path": file, "name": "Bracket"})).unwrap();
        assert_eq!(inserted["bodies"].as_array().map(Vec::len), Some(1), "{inserted}");
        assert_eq!(s.doc.name, before, "the open design stays the open design");
        assert!(s.path.is_none());
        let comp = inserted["component"].as_u64().unwrap();
        let link = &s.doc.links[&comp];
        let importer = link.importer.as_ref().unwrap();
        assert_eq!((importer.format.as_str(), importer.plugin.as_deref(), importer.version.as_deref()), ("smp.convert", Some("smp"), Some("1")));
        assert!(importer.options.is_null() && link.step_names.is_none() && !link.is_design());
        assert_eq!(link.file_sha256, Some(solidcraft_doc::DesignLink::file_digest(&std::fs::read(&file).unwrap())));
        let listed = s.execute("component.links", &json!({})).unwrap();
        assert_eq!(listed["links"][0]["importer"], json!({"format": "smp.convert", "plugin": "smp", "version": "1", "available": true}), "{listed}");
        assert_eq!(listed["links"][0]["changed"], false, "{listed}");
        // The file's own bytes decide whether it changed, not the design the importer made.
        let mut bigger = design();
        bigger.push(b' ');
        std::fs::write(&file, bigger).unwrap();
        assert_eq!(s.execute("component.links", &json!({})).unwrap()["links"][0]["changed"], true);
        // A design has configurations and an importer's file has none; options are for importers.
        let refused = s.execute("component.insert_design", &json!({"path": file, "configuration": "A"})).unwrap_err().to_string();
        assert!(refused.contains("configuration"), "{refused}");
        let refused = s.execute("component.insert_design", &json!({"path": "part.sc", "options": {}})).unwrap_err().to_string();
        assert!(refused.contains("options"), "{refused}");
        // An importer's file has no components of its own to keep: it comes in as one component.
        assert!(s.doc.links[&comp].tree.is_none());
        for keep in [json!({"path": file, "structure": true}), json!({"path": file, "flexible": true})] {
            let refused = s.execute("component.insert_design", &keep).unwrap_err().to_string();
            assert!(refused.contains("one component"), "{refused}");
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn insert_part_routes_an_importer_plugin_file_to_its_importer() {
        let (mut s, root) = installed("insert-part-linked", &[("smp", &["smp"], false)]);
        let file = put(&root, "bracket.smp", &design());
        let direct = s.execute("component.insert_design", &json!({"path": file})).unwrap();
        let params = json!({"path": file, "format": "smp.convert", "options": {}, "name": "Part", "translate": [1, 2, 3]});
        assert!(crate::cmd::runs_plugin_importer(&s, "file.insert_step", &params));
        let part = s.execute("file.insert_step", &params).unwrap();
        assert_eq!(part["bodies"].as_array().map(Vec::len), Some(1));
        assert_eq!(part["bodies"].as_array().map(Vec::len), direct["bodies"].as_array().map(Vec::len));
        let component = part["component"].as_u64().unwrap();
        assert_eq!(s.doc.links[&component].importer.as_ref().unwrap().format, "smp.convert");
        for extra in [json!({"body_index": 0}), json!({"up": "z"}), json!({"link": false})] {
            let mut params = json!({"path": file});
            params.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
            let error = s.execute("file.insert_step", &params).unwrap_err().to_string();
            assert!(error.contains("importer files"), "{error}");
        }
        let error = s.execute("file.insert_step", &json!({"path": root.join("unknown.unclaimed")})).unwrap_err().to_string();
        assert!(error.contains("No installed importer plugin reads .unclaimed files"), "{error}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn insert_part_without_an_importer_explains_how_to_install_one() {
        let mut s = Session::default();
        let error = s.execute("file.insert_step", &json!({"path": "part.unclaimed"})).unwrap_err().to_string();
        assert!(error.contains("No installed importer plugin reads .unclaimed files"), "{error}");
        assert!(error.contains("Workshop") && error.contains("Insert Part or Insert Design"), "{error}");
    }

    /// A design's file bytes with a box of the given size: what the fixture hands back.
    fn sized_design(length: f64) -> Vec<u8> {
        let mut made = Session::new(solidcraft_doc::Document::new("Bracket"));
        made.execute("solid.box", &json!({"length": length, "width": 20, "height": 5})).unwrap();
        solidcraft_io::write_design(&made.doc).unwrap()
    }
    fn total_volume(s: &mut Session) -> f64 {
        s.execute("inspect.measure", &json!({})).unwrap()["total"]["volume_mm3"].as_f64().unwrap()
    }

    /// Update Links asks the importer that read the file to read it again: the bodies change, and
    /// the component keeps its placement and its bodies' names, as one undo step.
    #[test]
    fn update_links_reads_a_changed_importer_file_again_through_the_importer() {
        let (mut s, root) = installed("update-linked", &[("smp", &["smp"], false)]);
        let file = put(&root, "bracket.smp", &sized_design(10.0));
        let inserted = s.execute("component.insert_design", &json!({"path": file, "translate": [100, 0, 0]})).unwrap();
        let (comp, occurrence) = (inserted["component"].as_u64().unwrap(), inserted["occurrence"].as_u64().unwrap());
        let placed = s.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().transform;
        let names = |s: &Session| s.model.state().bodies.iter().map(|b| b.name.clone()).collect::<Vec<_>>();
        let before = names(&s);
        assert!((total_volume(&mut s) - 1000.0).abs() < 1e-6);
        let unchanged = s.execute("component.update_links", &json!({})).unwrap();
        assert_eq!(
            (unchanged["updated"].as_array().map(Vec::len), unchanged["unchanged"].as_array().map(Vec::len)),
            (Some(0), Some(1)),
            "{unchanged}"
        );
        std::fs::write(&file, sized_design(30.0)).unwrap();
        assert_eq!(s.execute("component.links", &json!({})).unwrap()["links"][0]["changed"], true);
        let undo = s.undo.len();
        let updated = s.execute("component.update_links", &json!({})).unwrap();
        assert_eq!(updated["updated"].as_array().map(Vec::len), Some(1), "{updated}");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        assert!((total_volume(&mut s) - 3000.0).abs() < 1e-6, "{}", total_volume(&mut s));
        assert_eq!(names(&s), before);
        assert_eq!(s.doc.occurrences.iter().find(|o| o.id == occurrence).unwrap().transform, placed);
        assert_eq!(s.execute("component.links", &json!({})).unwrap()["links"][0]["changed"], false);
        assert!(s.doc.links[&comp].importer.is_some());
        s.execute("edit.undo", &json!({})).unwrap();
        assert!((total_volume(&mut s) - 1000.0).abs() < 1e-6);
        // A file the importer refuses keeps the bodies the link has.
        std::fs::write(&file, b"T").unwrap();
        let refused = s.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert!(refused.contains("Sample Importer"), "{refused}");
        assert!((total_volume(&mut s) - 1000.0).abs() < 1e-6);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Two links of one file through two importers: each is read again by its own importer. What
    /// the other one gave is not taken for it, even where it is what this link holds now.
    #[test]
    fn update_links_reads_a_changed_file_again_through_each_links_own_importer() {
        let (mut s, root) = installed("two-importers", &[("smp", &["smp"], true), ("alt", &["smp"], true)]);
        // The second importer reads another file beside the one it is given.
        let (package, version) = API.split_once('@').unwrap();
        let other = include_str!("importer_fixture.wat").replace("__PACKAGE__", package).replace("__VERSION__", version);
        assert!(other.contains("\"part.bin\""));
        std::fs::write(root.join("plugins/alt/importer.wasm"), wat::parse_str(other.replace("\"part.bin\"", "\"more.bin\"")).unwrap()).unwrap();
        for plugin in ["smp", "alt"] {
            let package = read_package(&root.join("plugins").join(plugin).to_string_lossy()).unwrap();
            let grants = Grants { package_hash: Some(package.approval.clone()), input_folder: true, ..Default::default() };
            s.plugin_state.grants.insert(plugin.into(), grants);
        }
        let file = put(&root, "bracket.smp", b"S1");
        put(&root, "part.bin", &sized_design(10.0));
        put(&root, "more.bin", &sized_design(20.0));
        let first = s.execute("component.insert_design", &json!({"path": file, "format": "smp.convert", "name": "First"})).unwrap();
        let second = s.execute("component.insert_design", &json!({"path": file, "format": "alt.convert", "name": "Second"})).unwrap();
        assert!(first["component"] != second["component"]);
        assert!((total_volume(&mut s) - 3000.0).abs() < 1e-6, "{}", total_volume(&mut s));
        // The new file gives the first link what the second one holds, and the second what the first held.
        put(&root, "bracket.smp", b"S2");
        put(&root, "part.bin", &sized_design(20.0));
        put(&root, "more.bin", &sized_design(10.0));
        let updated = s.execute("component.update_links", &json!({})).unwrap();
        assert_eq!(updated["updated"], json!(["First", "Second"]), "{updated}");
        assert!((total_volume(&mut s) - 3000.0).abs() < 1e-6, "{}", total_volume(&mut s));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A design's file bytes whose fillet `Round` fails once `broken` suppresses the cut it rounds;
    /// `Block` and `Extra` (its height `extra`) survive.
    fn filleted_design(extra: f64, broken: bool) -> Vec<u8> {
        let mut made = Session::new(solidcraft_doc::Document::new("Bracket"));
        for (command, params) in [
            ("solid.box", json!({"length": 20, "width": 20, "height": 20, "name": "Block"})),
            ("solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [0, 0, 15], "operation": "cut", "name": "Pocket"})),
            ("solid.fillet", json!({"edges": [[2.5, 5, 15]], "radius": 1, "name": "Round"})),
            ("solid.box", json!({"length": 10, "width": 10, "height": extra, "corner": [40, 0, 0], "operation": "new", "name": "Extra"})),
        ] {
            made.execute(command, &params).unwrap();
        }
        if broken {
            made.execute("timeline.suppress", &json!({"feature": "Pocket", "suppressed": true})).unwrap();
        }
        assert_eq!(made.model.results.iter().any(|r| r.error.is_some()), broken);
        solidcraft_io::write_design(&made.doc).unwrap()
    }

    /// `allow_failing_features` on an importer's link: the opted-in update takes the surviving
    /// bodies, and neither its read nor the file's digest lets a later default update take them
    /// unasked, nor keep them once the file is fixed (#31862).
    #[test]
    fn update_links_refuses_an_importers_failing_design_again_after_allowing_it() {
        let (mut s, root) = installed("allow-failing", &[("smp", &["smp"], false)]);
        let inserted = filleted_design(10.0, false);
        let file = put(&root, "bracket.smp", &inserted);
        let comp = s.execute("component.insert_design", &json!({"path": file})).unwrap()["component"].as_u64().unwrap();
        let healthy = total_volume(&mut s);
        assert!(healthy > 8800.0 && healthy < 9000.0, "{healthy}");
        let changed = |s: &mut Session| s.execute("component.links", &json!({})).unwrap()["links"][0]["changed"].clone();
        let warned = |reply: &Value| reply["warnings"].as_array().unwrap().iter().any(|w| w.as_str().is_some_and(|w| w.contains("`Round`")));
        std::fs::write(&file, filleted_design(15.0, true)).unwrap();
        let refused = s.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert!(refused.contains("fix it before linking it"), "{refused}");
        let allowed = s.execute("component.update_links", &json!({"component": comp, "allow_failing_features": true})).unwrap();
        assert_eq!(allowed["updated"].as_array().map(Vec::len), Some(1), "{allowed}");
        assert!(warned(&allowed), "{allowed}");
        assert!((total_volume(&mut s) - 9500.0).abs() < 1e-6, "{}", total_volume(&mut s));
        // The link keeps no digest of a file it read with a failing feature: whether the file
        // changed since is not known.
        assert_eq!(s.doc.links[&comp].file_sha256, None);
        assert_eq!(changed(&mut s), Value::Null);
        let again = s.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert!(again.contains("fix it before linking it"), "a default update after an opted-in one: {again}");
        let batch = s.execute("component.update_links", &json!({})).unwrap_err().to_string();
        assert!(batch.contains("fix it before linking it"), "{batch}");
        assert!((total_volume(&mut s) - 9500.0).abs() < 1e-6, "the refused update keeps the bodies");
        let reread = s.execute("component.update_links", &json!({"component": comp, "allow_failing_features": true})).unwrap();
        assert_eq!(reread["failed"], json!([]), "{reread}");
        assert!(warned(&reread), "{reread}");
        // Fixed (back to the very bytes it was inserted from), the design updates by default and
        // the link takes the file's digest again.
        std::fs::write(&file, &inserted).unwrap();
        let fixed = s.execute("component.update_links", &json!({"component": comp})).unwrap();
        assert_eq!(fixed["updated"].as_array().map(Vec::len), Some(1), "{fixed}");
        assert!((total_volume(&mut s) - healthy).abs() < 1e-6, "{}", total_volume(&mut s));
        assert_eq!(s.doc.links[&comp].file_sha256, Some(solidcraft_doc::DesignLink::file_digest(&inserted)));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// The plugin a link needs is uninstalled, turned off or another version that refuses the file:
    /// the link says which plugin and version it needs and the component keeps its last bodies.
    #[test]
    fn a_link_whose_plugin_is_missing_says_which_one_it_needs_and_keeps_its_bodies() {
        let (mut s, root) = installed("missing-plugin", &[("smp", &["smp"], false)]);
        let file = put(&root, "bracket.smp", &sized_design(10.0));
        let comp = s.execute("component.insert_design", &json!({"path": file})).unwrap()["component"].as_u64().unwrap();
        let listed = |s: &mut Session| s.execute("component.links", &json!({})).unwrap()["links"][0]["importer"].clone();
        assert_eq!(listed(&mut s)["available"], true);
        std::fs::write(&file, sized_design(30.0)).unwrap();
        // Turned off.
        s.disabled_plugins.insert("smp".into());
        let off = listed(&mut s);
        assert_eq!((off["available"].clone(), off["installed_version"].clone()), (json!(false), json!("1")), "{off}");
        assert!(off["needs"].as_str().unwrap().contains("`smp` version 1") && off["needs"].as_str().unwrap().contains("turned off"), "{off}");
        let refused = s.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert!(refused.contains("`smp` version 1") && refused.contains("keeps its last bodies"), "{refused}");
        assert!((total_volume(&mut s) - 1000.0).abs() < 1e-6, "the last good bodies stay");
        s.disabled_plugins.clear();
        // Another version reads the file: the link takes the new version.
        let manifest = root.join("plugins/smp/plugin.json");
        let text = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(&manifest, text.replace("\"version\":\"1\"", "\"version\":\"2\"")).unwrap();
        let other = listed(&mut s);
        assert_eq!((other["available"].clone(), other["installed_version"].clone()), (json!(true), json!("2")), "{other}");
        // Another version that refuses the file says which version the link was read with.
        std::fs::write(&file, b"T").unwrap();
        let refused = s.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert!(refused.contains("version 1") && refused.contains("version 2 is installed"), "{refused}");
        std::fs::write(&file, sized_design(30.0)).unwrap();
        s.execute("component.update_links", &json!({"component": comp})).unwrap();
        assert!((total_volume(&mut s) - 3000.0).abs() < 1e-6);
        assert_eq!(s.doc.links[&comp].importer.as_ref().unwrap().version.as_deref(), Some("2"));
        // Uninstalled.
        std::fs::remove_dir_all(root.join("plugins/smp")).unwrap();
        let gone = listed(&mut s);
        assert_eq!((gone["available"].clone(), gone["installed_version"].clone()), (json!(false), Value::Null), "{gone}");
        assert!(gone["needs"].as_str().unwrap().contains("not installed"), "{gone}");
        std::fs::write(&file, sized_design(40.0)).unwrap();
        let refused = s.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert!(refused.contains("`smp` version 2") && refused.contains("not installed"), "{refused}");
        assert!((total_volume(&mut s) - 3000.0).abs() < 1e-6);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Break Link keeps an importer's bodies, forgets the file and the importer, and undo brings the
    /// link back with its importer.
    #[test]
    fn break_link_keeps_an_importers_bodies_and_forgets_the_file_and_the_importer() {
        let (mut s, root) = installed("break-linked", &[("smp", &["smp"], false)]);
        let file = put(&root, "bracket.smp", &sized_design(10.0));
        let comp = s.execute("component.insert_design", &json!({"path": file})).unwrap()["component"].as_u64().unwrap();
        let broken = s.execute("component.break_link", &json!({"component": comp})).unwrap();
        assert_eq!(broken["component"], comp, "{broken}");
        assert!(s.doc.links.is_empty());
        assert_eq!(s.execute("component.links", &json!({})).unwrap()["links"], json!([]));
        assert!((total_volume(&mut s) - 1000.0).abs() < 1e-6, "the bodies stay");
        // The file can change and nothing reads it: there is no link to update.
        std::fs::write(&file, sized_design(30.0)).unwrap();
        let reply = s.execute("component.update_links", &json!({})).unwrap();
        assert_eq!((reply["updated"].as_array().map(Vec::len), reply["unchanged"].as_array().map(Vec::len)), (Some(0), Some(0)), "{reply}");
        assert!((total_volume(&mut s) - 1000.0).abs() < 1e-6);
        let refused = s.execute("component.break_link", &json!({"component": comp})).unwrap_err().to_string();
        assert!(refused.contains("not linked"), "{refused}");
        s.execute("edit.undo", &json!({})).unwrap();
        let again = s.doc.links[&comp].importer.as_ref().unwrap();
        assert_eq!((again.format.as_str(), again.version.as_deref()), ("smp.convert", Some("1")));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A batch goes on past a link whose plugin is turned off: that one is named in `failed` with
    /// what it needs and keeps its bodies, and the others are updated.
    #[test]
    fn a_batch_names_the_link_whose_plugin_is_off_and_updates_the_others() {
        let (mut s, root) = installed("batch-off", &[("smp", &["smp"], false), ("oth", &["oth"], false)]);
        let (a, b) = (put(&root, "a.smp", &sized_design(10.0)), put(&root, "b.oth", &sized_design(10.0)));
        let first = s.execute("component.insert_design", &json!({"path": a, "name": "A"})).unwrap()["component"].as_u64().unwrap();
        let second =
            s.execute("component.insert_design", &json!({"path": b, "name": "B", "translate": [100, 0, 0]})).unwrap()["component"].as_u64().unwrap();
        std::fs::write(&a, sized_design(30.0)).unwrap();
        std::fs::write(&b, sized_design(30.0)).unwrap();
        s.disabled_plugins.insert("smp".into());
        let reply = s.execute("component.update_links", &json!({"components": [first, second]})).unwrap();
        assert_eq!(reply["updated"], json!(["B"]), "{reply}");
        assert_eq!((reply["failed"][0]["component"].as_u64(), reply["failed"][0]["name"].as_str()), (Some(first), Some("A")), "{reply}");
        let error = reply["failed"][0]["error"].as_str().unwrap();
        assert!(error.contains("`smp` version 1") && error.contains("turned off"), "{error}");
        assert!((total_volume(&mut s) - 4000.0).abs() < 1e-6, "A keeps 1000, B has 3000: {}", total_volume(&mut s));
        std::fs::remove_dir_all(root).unwrap();
    }

    /// An unchanged file is not read by the plugin again: with the plugin uninstalled or off, or at
    /// another version, Update Links reports it unchanged and keeps the bodies, with no error.
    #[test]
    fn an_unchanged_importer_file_runs_no_plugin_and_needs_none() {
        let (mut s, root) = installed("unchanged-linked", &[("smp", &["smp"], false)]);
        let file = put(&root, "bracket.smp", &sized_design(10.0));
        let comp = s.execute("component.insert_design", &json!({"path": file})).unwrap()["component"].as_u64().unwrap();
        let unchanged = |s: &mut Session| {
            let reply = s.execute("component.update_links", &json!({})).unwrap();
            assert_eq!((reply["unchanged"].as_array().map(Vec::len), reply["updated"].as_array().map(Vec::len)), (Some(1), Some(0)), "{reply}");
            assert!(reply["failed"].as_array().is_none_or(|f| f.is_empty()), "{reply}");
        };
        // Another version of the plugin: nothing changed in the file, so nothing runs.
        let manifest = root.join("plugins/smp/plugin.json");
        let text = std::fs::read_to_string(&manifest).unwrap();
        std::fs::write(&manifest, text.replace("\"version\":\"1\"", "\"version\":\"2\"")).unwrap();
        unchanged(&mut s);
        assert_eq!(s.doc.links[&comp].importer.as_ref().unwrap().version.as_deref(), Some("1"), "the bodies are still the first version's");
        // Turned off, then uninstalled.
        s.disabled_plugins.insert("smp".into());
        unchanged(&mut s);
        s.disabled_plugins.clear();
        std::fs::remove_dir_all(root.join("plugins/smp")).unwrap();
        unchanged(&mut s);
        assert!((total_volume(&mut s) - 1000.0).abs() < 1e-6);
        // A failed update leaves the design and its undo history as they were; undo takes the
        // component back out.
        std::fs::write(&file, sized_design(30.0)).unwrap();
        let undo = s.undo.len();
        s.execute("component.update_links", &json!({"component": comp})).unwrap_err();
        assert_eq!(s.undo.len(), undo, "a failed update is no undo step");
        assert!((total_volume(&mut s) - 1000.0).abs() < 1e-6);
        for _ in 0..6 {
            if !s.doc.links.is_empty() {
                s.execute("edit.undo", &json!({})).unwrap();
            }
        }
        assert!(s.doc.links.is_empty(), "undo took back the insert");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// #32000: selecting an importer's file again allows Update Links to read
    /// that file in this session, even if the insertion only adds a placement.
    #[test]
    fn reusing_an_importer_link_remembers_only_the_selected_file() {
        let (mut s, root) = installed("reuse-consent", &[("smp", &["smp"], false)]);
        let file = put(&root, "bracket.smp", &sized_design(10.0));
        let other = put(&root, "other.smp", &sized_design(20.0));
        let insert = "component.insert_design";
        let comp = s.execute(insert, &json!({"path": file})).unwrap()["component"].as_u64().unwrap();
        let sibling = s.execute(insert, &json!({"path": other})).unwrap()["component"].as_u64().unwrap();
        // As after reopening the design, neither file has been selected in this session.
        s.plugin_state.linked_files.clear();
        assert!(s.execute(insert, &json!({"path": file, "reuse": true, "parent": comp})).is_err());
        assert!(s.plugin_state.linked_files.is_empty(), "a refused placement grants nothing");
        let alternate = root.join("files/Bracket.smp");
        for path in [std::path::Path::new(&file), alternate.as_path()] {
            if !path.exists() {
                continue; // Only case-insensitive file systems accept both spellings.
            }
            s.plugin_state.linked_files.clear();
            let reused = s.execute(insert, &json!({"path": path, "reuse": true})).unwrap();
            assert_eq!(reused["component"], comp, "{reused}");
            assert_eq!(s.plugin_state.linked_files.len(), 1);
            s.execute("component.update_links", &json!({"component": comp})).unwrap();
        }
        std::fs::write(&file, sized_design(30.0)).unwrap();
        let updated = s.execute("component.update_links", &json!({"component": comp})).unwrap();
        assert_eq!(updated["updated"].as_array().map(Vec::len), Some(1), "{updated}");
        let refused = s.execute("component.update_links", &json!({"component": sibling})).unwrap_err().to_string();
        assert!(refused.contains("outside the design's folder"), "{refused}");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// An Insert Design refused once it has run (a virtual component holds nothing, which is
    /// checked after the command) leaves Update Links no permission for the file it named, whether
    /// it reused a link or read the file for a new one; what was allowed before stays allowed.
    #[test]
    fn an_insert_refused_after_it_ran_allows_update_links_nothing() {
        let (mut s, root) = installed("refused-consent", &[("smp", &["smp"], false)]);
        let file = put(&root, "bracket.smp", &sized_design(10.0));
        let other = put(&root, "other.smp", &sized_design(20.0));
        let insert = "component.insert_design";
        let comp = s.execute(insert, &json!({"path": file})).unwrap()["component"].as_u64().unwrap();
        s.execute("component.create", &json!({"name": "Tape", "virtual": true})).unwrap();
        // As after reopening the design, no file has been selected in this session.
        s.plugin_state.linked_files.clear();
        let design = s.doc.to_json();
        let mut granted = Vec::new();
        for refused in [json!({"path": file, "reuse": true, "parent": "Tape"}), json!({"path": other, "parent": "Tape"})] {
            let why = s.execute(insert, &refused).unwrap_err().to_string();
            assert!(why.contains("virtual component"), "{refused}: {why}");
            assert_eq!(s.doc.to_json(), design, "{refused}");
            granted.push(std::mem::take(&mut s.plugin_state.linked_files).len());
        }
        assert_eq!(granted, [0, 0], "files allowed by the refused reuse and by the refused new link");
        std::fs::write(&file, sized_design(30.0)).unwrap();
        for refused in [json!({"path": file, "reuse": true, "parent": "Tape"}), json!({"path": other, "parent": "Tape"})] {
            s.execute(insert, &refused).unwrap_err();
            let again = s.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
            assert!(again.contains("outside the design's folder"), "{refused}: {again}");
        }
        // A file selected by an insert that went through stays allowed when a later one is refused.
        s.execute(insert, &json!({"path": file, "reuse": true})).unwrap();
        let allowed = s.plugin_state.linked_files.clone();
        assert_eq!(allowed.len(), 1);
        s.execute(insert, &json!({"path": other, "parent": "Tape"})).unwrap_err();
        assert_eq!(s.plugin_state.linked_files, allowed);
        let updated = s.execute("component.update_links", &json!({"component": comp})).unwrap();
        assert_eq!(updated["updated"].as_array().map(Vec::len), Some(1), "{updated}");
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A design that came from elsewhere may name any file: an importer's link outside the design's
    /// folder is not read, not even hashed, and no plugin runs, until its folder is allowed.
    #[test]
    fn an_importers_file_outside_the_designs_folder_waits_for_its_folder_to_be_allowed() {
        let (mut s, root) = installed("consent-linked", &[("smp", &["smp"], false)]);
        let file = put(&root, "bracket.smp", &sized_design(10.0));
        let comp = s.execute("component.insert_design", &json!({"path": file})).unwrap()["component"].as_u64().unwrap();
        // As a design opened later: this session did not name the file.
        s.plugin_state.linked_files.clear();
        // The plugin traps on this one: it would say so, naming itself, if it ran.
        std::fs::write(&file, b"T").unwrap();
        let listed = s.execute("component.links", &json!({})).unwrap();
        let link = &listed["links"][0];
        assert_eq!(link["state"], "not_allowed", "{listed}");
        assert!(link["changed"].is_null() && link["reason"].as_str().unwrap().contains("not allowed yet"), "{listed}");
        let refused = s.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert!(refused.contains("outside the design's folder") && !refused.contains("Sample Importer"), "{refused}");
        assert!((total_volume(&mut s) - 1000.0).abs() < 1e-6);
        // A link kept for a file in some other folder is refused the same way.
        s.doc_mut().links.get_mut(&comp).unwrap().path = "../../.ssh/id_rsa".into();
        let refused = s.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert!(refused.contains("outside the design's folder"), "{refused}");
        s.doc_mut().links.get_mut(&comp).unwrap().path = file.clone();
        // The user allows the folder: it is read, and the plugin runs.
        std::fs::write(&file, sized_design(30.0)).unwrap();
        s.plugin_state.link_folders.push(root.join("files"));
        assert_eq!(s.execute("component.links", &json!({})).unwrap()["links"][0]["changed"], true);
        s.execute("component.update_links", &json!({"component": comp})).unwrap();
        assert!((total_volume(&mut s) - 3000.0).abs() < 1e-6);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A nested importer link inside a linked subassembly follows the same consent rule, judged
    /// against the open design's folder rather than the subassembly's: outside the open design's
    /// folder and not yet allowed, Update Links does not hash it or warn about it; once its
    /// folder is allowed, Update Links reports that the subassembly holds older bodies of it.
    #[test]
    fn a_nested_importers_file_outside_the_open_designs_folder_waits_for_its_folder_to_be_allowed() {
        let (mut sub, root) = installed("consent-nested", &[("smp", &["smp"], false)]);
        let file = put(&root, "bracket.smp", &sized_design(10.0));
        sub.execute("component.insert_design", &json!({"path": file})).unwrap();
        let sub_dir = root.join("sub");
        let host_dir = root.join("host");
        std::fs::create_dir_all(&sub_dir).unwrap();
        std::fs::create_dir_all(&host_dir).unwrap();
        let sub_path = sub_dir.join("sub.sc");
        sub.execute("file.save", &json!({"path": sub_path})).unwrap();

        let mut host = Session { path: Some(host_dir.join("host.sc").to_string_lossy().into_owned()), ..Session::default() };
        host.execute("component.insert_design", &json!({"path": sub_path})).unwrap();
        // As a design opened later: this session did not name the nested importer file.
        host.plugin_state.linked_files.clear();
        // Modify the nested importer file after the subassembly was saved.
        std::fs::write(&file, sized_design(30.0)).unwrap();

        let refused = host.execute("component.update_links", &json!({})).unwrap();
        let warnings: Vec<&str> = refused["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        assert!(
            !warnings.iter().any(|w| w.contains("holds older bodies")),
            "unconsented nested importer link must not be hashed or warned about: {refused}"
        );

        // Once the open design allows the importer's folder, Update Links detects the stale file.
        host.plugin_state.link_folders.push(root.join("files"));
        let allowed = host.execute("component.update_links", &json!({})).unwrap();
        let warnings: Vec<&str> = allowed["warnings"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        assert!(
            warnings.iter().any(|w| w.contains("holds older bodies") && w.contains("bracket.smp")),
            "allowed nested importer link must be reported stale: {allowed}"
        );

        std::fs::remove_dir_all(root).unwrap();
    }

    /// An importer's link reads the file the path really opens: a link in the design's folder that
    /// is a symlink to a file outside it is not read and runs no plugin, and a folder alias that
    /// stays inside is read.
    #[cfg(unix)]
    #[test]
    fn an_importers_symlink_out_of_the_designs_folder_is_not_read() {
        let (mut s, root) = installed("symlink-linked", &[("smp", &["smp"], false)]);
        let (inside, outside) = (root.join("files"), root.join("outside"));
        std::fs::create_dir_all(inside.join("sub")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        s.path = Some(inside.join("main.sc").to_string_lossy().into_owned());
        let link = inside.join("part.smp");
        std::fs::write(&link, sized_design(10.0)).unwrap();
        let comp = s.execute("component.insert_design", &json!({"path": link})).unwrap()["component"].as_u64().unwrap();
        // As a design opened later: this session did not name the file. The plugin traps on "T".
        s.plugin_state.linked_files.clear();
        // The file is now a symlink to one outside the design's folder.
        std::fs::write(outside.join("real.smp"), b"T").unwrap();
        std::fs::remove_file(&link).unwrap();
        std::os::unix::fs::symlink(outside.join("real.smp"), &link).unwrap();
        // Nothing is read, and the plugin (which would trap on this file, naming itself) never runs.
        let refused = s.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert!(refused.contains("outside the design's folder") && !refused.contains("Sample Importer"), "{refused}");
        assert!((total_volume(&mut s) - 1000.0).abs() < 1e-6);
        // A folder alias that stays inside the design's folder is read: the file is really there.
        std::os::unix::fs::symlink(inside.join("sub"), inside.join("alias")).unwrap();
        std::fs::write(inside.join("sub/part.smp"), sized_design(30.0)).unwrap();
        s.doc_mut().links.get_mut(&comp).unwrap().path = inside.join("alias/part.smp").to_string_lossy().into_owned();
        let reply = s.execute("component.update_links", &json!({"component": comp})).unwrap();
        assert_eq!(reply["updated"].as_array().map(Vec::len), Some(1), "{reply}");
        assert!((total_volume(&mut s) - 3000.0).abs() < 1e-6);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A record that names no plugin, or another plugin than the one that offers its format, is
    /// refused with a clear message and runs nothing.
    #[test]
    fn a_crafted_importer_record_is_refused_and_runs_nothing() {
        let (mut s, root) = installed("crafted-linked", &[("smp", &["smp"], false), ("oth", &["oth"], false)]);
        let file = put(&root, "bracket.smp", &sized_design(10.0));
        let comp = s.execute("component.insert_design", &json!({"path": file})).unwrap()["component"].as_u64().unwrap();
        std::fs::write(&file, b"T").unwrap();
        let listed = |s: &mut Session| s.execute("component.links", &json!({})).unwrap()["links"][0]["importer"].clone();
        s.doc_mut().links.get_mut(&comp).unwrap().importer.as_mut().unwrap().plugin = None;
        let refused = s.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert!(refused.contains("names no importer plugin") && !refused.contains("Sample Importer"), "{refused}");
        let shown = listed(&mut s);
        assert!(shown["available"] == false && shown["needs"].as_str().unwrap().contains("names no importer plugin"), "{shown}");
        // Another installed plugin does not offer `smp.convert`.
        s.doc_mut().links.get_mut(&comp).unwrap().importer.as_mut().unwrap().plugin = Some("oth".into());
        let refused = s.execute("component.update_links", &json!({"component": comp})).unwrap_err().to_string();
        assert!(refused.contains("`oth` version 1") && refused.contains("not offering") && !refused.contains("Sample Importer"), "{refused}");
        assert_eq!(listed(&mut s)["available"], false);
        assert!((total_volume(&mut s) - 1000.0).abs() < 1e-6);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// Options the importer's own schema refuses are refused before anything is inserted.
    #[test]
    fn options_the_importers_schema_refuses_insert_nothing() {
        let (mut s, root) = conditional_importer("insert-options");
        let file = put(&root, "bracket.smp", &design());
        let components = s.doc.components.len();
        let refused = s.execute("component.insert_design", &json!({"path": file, "options": {"mode": false, "size": "small"}}));
        assert!(refused.is_err(), "{refused:?}");
        assert!(s.doc.links.is_empty() && s.doc.components.len() == components, "nothing came in");
        let kept = s.execute("component.insert_design", &json!({"path": file, "options": {"mode": false, "size": "large"}})).unwrap();
        let comp = kept["component"].as_u64().unwrap();
        assert_eq!(s.doc.links[&comp].importer.as_ref().unwrap().options, json!({"mode": false, "size": "large"}));
        std::fs::remove_dir_all(root).unwrap();
    }

    const STORE_OPTIONS: &str = "i32.const 512 i32.const 5 i32.const 2048 i32.const 2 i32.const 128 call $set";

    fn storage_importer(name: &str, code: &str, capability: bool) -> (Session, std::path::PathBuf) {
        let (mut s, root) = installed(name, &[("smp", &["smp"], false)]);
        let mut manifest = importer_manifest("smp", &["smp"], false);
        manifest["capabilities"] = if capability { json!(["formats@0.2", "user-storage@0.1"]) } else { json!(["formats@0.2"]) };
        std::fs::write(root.join("plugins/smp/plugin.json"), manifest.to_string()).unwrap();
        let fixture = craft_plugin_wasm::IMPORTER_STORAGE_FIXTURE;
        std::fs::write(root.join("plugins/smp/importer.wasm"), wat::parse_str(fixture.replace("__CODE__", code)).unwrap()).unwrap();
        s.plugin_state.user.user_settings_dir = Some(root.join("settings"));
        (s, root)
    }

    #[test]
    fn file_first_import_with_folder_consent_saves_optional_user_settings_after_validation() {
        let (mut session, root) = storage_importer("file-first-folder-settings", STORE_OPTIONS, true);
        let plugin = root.join("plugins/smp");
        let library = root.join("library");
        std::fs::create_dir_all(&library).unwrap();
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(plugin.join("plugin.json")).unwrap()).unwrap();
        manifest["capabilities"] = json!(["formats@0.2", "folders@0.1"]);
        manifest["optional_capabilities"] = json!(["user-storage@0.1"]);
        manifest["runtime"]["entries"][0]["input_schema"] = json!({"type":"object","properties":{
            "library":{"type":"string","format":"directory","x-solidcraft-grant":"read",
                "x-solidcraft-visible-when":{"file":"extension","eq":"smp"}}
        }});
        std::fs::write(plugin.join("plugin.json"), manifest.to_string()).unwrap();
        let folder = plugin.to_string_lossy();
        let package = read_package(&folder).unwrap();
        let file = put(&root, "part.smp", &design());
        let options = json!({"library":library});
        let dialog = import_dialog(&session, &folder, &package.approval, "convert", &file, 1, &options).unwrap();
        assert_eq!(dialog.file.extension, "smp");
        assert!(!dialog.hook);
        assert!(!root.join("settings/plugin-user-data/smp.json").exists(), "choosing a file executes no importer");
        session.plugin_state.user.dialog_folders = Some(folders::DialogFolders {
            plugin: "smp".into(),
            approval: package.approval,
            entry: "convert".into(),
            folders: vec![FileGrant { name: "library".into(), folder: folders::directory(&library).unwrap(), read: true, write: false }],
            files: Vec::new(),
        });
        session.execute("file.import", &json!({"path":file,"options":options})).unwrap();
        assert_eq!(user_storage::load(&root.join("settings"), "smp").unwrap()["hinge"], json!(42));
        assert!(session.plugin_state.user.dialog_folders.is_none());
        assert!(session.doc.plugin_data.is_empty() && session.undo.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn importer_user_settings_are_read_on_the_next_successful_import_and_private_to_the_plugin() {
        // Empty options require an absent key. A later run with options requires the saved 42.
        let code = format!(
            "i32.const 512 i32.const 5 i32.const 128 call $get
             i32.const 128 i32.load if unreachable end
             local.get 6 i32.const 2 i32.eq
             if
               i32.const 132 i32.load if unreachable end
             else
               i32.const 132 i32.load i32.const 1 i32.ne if unreachable end
               i32.const 140 i32.load i32.const 2 i32.ne if unreachable end
               i32.const 136 i32.load i32.load16_u i32.const 12852 i32.ne if unreachable end
             end
             {STORE_OPTIONS}"
        );
        let (mut first, root) = storage_importer("user-storage-success", &code, true);
        // This optional input distinguishes the fixture's first and subsequent calls. The
        // settings themselves remain private host storage, never command parameters.
        let manifest_path = root.join("plugins/smp/plugin.json");
        let mut manifest: Value = serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
        manifest["runtime"]["entries"][0]["input_schema"] = json!({"type":"object","properties":{"again":{"type":"boolean"}}});
        std::fs::write(manifest_path, manifest.to_string()).unwrap();
        let settings = root.join("settings");
        user_storage::save(&settings, "other", &BTreeMap::from([("private".into(), json!(true))])).unwrap();
        let file = put(&root, "bracket.smp", &design());
        first.execute("doc.open", &json!({"path":file})).unwrap();
        assert_eq!(user_storage::load(&settings, "smp").unwrap(), BTreeMap::from([("hinge".into(), json!(42))]));
        assert!(first.undo.is_empty() && first.doc.plugin_data.is_empty());
        drop(first);
        let mut second = Session::default();
        second.plugin_state.plugins_dir = Some(root.join("plugins"));
        second.plugin_state.user.user_settings_dir = Some(settings.clone());
        let importer = importer_for(&second, &file, None).unwrap().unwrap();
        import_file(&mut second, &importer, &file, &json!({"again":true})).unwrap();
        assert!(second.undo.is_empty() && second.doc.plugin_data.is_empty());
        assert_eq!(user_storage::load(&settings, "other").unwrap(), BTreeMap::from([("private".into(), json!(true))]));
        // The same component running under a different plugin id must see an absent key.
        let other = root.join("plugins/another");
        std::fs::create_dir_all(&other).unwrap();
        let mut manifest = importer_manifest("another", &["oth"], false);
        manifest["capabilities"] = json!(["formats@0.2", "user-storage@0.1"]);
        std::fs::write(other.join("plugin.json"), manifest.to_string()).unwrap();
        std::fs::copy(root.join("plugins/smp/importer.wasm"), other.join("importer.wasm")).unwrap();
        second.execute("doc.open", &json!({"path":put(&root, "bracket.oth", &design())})).unwrap();
        assert_eq!(user_storage::load(&settings, "another").unwrap()["hinge"], json!(42));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn importer_failures_cancellation_and_invalid_designs_never_publish_user_settings() {
        let cancelled = "i32.const 0 i32.const 1 i32.store
            i32.const 4 i32.const 6 i32.store
            i32.const 0 return";
        for (name, after_write, bytes, expected) in [
            ("trap", "unreachable", design(), "trap"),
            ("cancel", cancelled, design(), "cancelled"),
            ("invalid-design", "", b"not a design".to_vec(), "design"),
            ("empty-design", "", Vec::new(), "design"),
        ] {
            let code = format!("{STORE_OPTIONS} {after_write}");
            let (mut s, root) = storage_importer(&format!("user-storage-{name}"), &code, true);
            let settings = root.join("settings");
            let file = put(&root, "broken.smp", &bytes);
            let before = s.doc.clone();
            let failure = s.execute("doc.open", &json!({"path":file})).unwrap_err();
            let expected_error = match expected {
                "trap" => matches!(failure.host_error(), Some(HostError::Trap { .. })),
                "cancelled" => matches!(failure.host_error(), Some(HostError::Cancelled)),
                _ => matches!(failure.host_error(), Some(HostError::InvalidInput { field, .. }) if field == "design"),
            };
            assert!(expected_error, "{failure}");
            assert!(std::sync::Arc::ptr_eq(&before, &s.doc));
            assert!(!settings.join("plugin-user-data/smp.json").exists());
            // A failed run must preserve existing settings too.
            let saved = BTreeMap::from([("hinge".into(), json!(17))]);
            user_storage::save(&settings, "smp", &saved).unwrap();
            assert!(s.execute("doc.open", &json!({"path":file})).is_err());
            assert_eq!(user_storage::load(&settings, "smp").unwrap(), saved);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn importer_user_storage_requires_the_capability_and_keeps_package_approval_checks() {
        for (name, code) in [("read", "i32.const 512 i32.const 5 i32.const 128 call $get"), ("write", STORE_OPTIONS)] {
            let (mut s, root) = storage_importer(&format!("user-storage-no-capability-{name}"), code, false);
            let file = put(&root, "bracket.smp", &design());
            let before = s.doc.clone();
            let failure = s.execute("doc.open", &json!({"path":file})).unwrap_err();
            assert!(matches!(failure.host_error(), Some(HostError::PermissionDenied { .. })), "{failure}");
            assert!(std::sync::Arc::ptr_eq(&before, &s.doc));
            assert!(!root.join("settings/plugin-user-data/smp.json").exists());
            std::fs::remove_dir_all(root).unwrap();
        }
        let (mut s, root) = storage_importer("user-storage-stale-approval", STORE_OPTIONS, true);
        s.plugin_state.grants.insert("smp".into(), Grants { package_hash: Some("stale".into()), ..Default::default() });
        let failure = s.execute("doc.open", &json!({"path":put(&root, "bracket.smp", &design())})).unwrap_err();
        assert!(matches!(failure.host_error(), Some(HostError::PermissionDenied { .. })), "{failure}");
        assert!(!root.join("settings/plugin-user-data/smp.json").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn importer_settings_commit_failure_leaves_the_open_design_and_saved_settings_unchanged() {
        let (mut s, root) = storage_importer("user-storage-commit-failure", STORE_OPTIONS, true);
        let settings = root.join("settings");
        let saved = BTreeMap::from([("hinge".into(), json!(17))]);
        user_storage::save(&settings, "smp", &saved).unwrap();
        let lock = std::fs::OpenOptions::new().read(true).write(true).open(settings.join("plugin-user-data/smp.lock")).unwrap();
        lock.try_lock().unwrap();
        let before = s.doc.clone();
        let failure = s.execute("doc.open", &json!({"path":put(&root, "bracket.smp", &design())})).unwrap_err();
        assert!(matches!(failure.host_error(), Some(HostError::UserStorageConflict { plugin }) if plugin == "smp"), "{failure}");
        assert!(std::sync::Arc::ptr_eq(&before, &s.doc));
        assert_eq!(user_storage::load(&settings, "smp").unwrap(), saved);
        drop(lock);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn removing_an_importer_keeps_user_settings_unless_deletion_is_requested_and_in_scope() {
        for remove in [false, true] {
            let (mut s, root) = storage_importer(&format!("user-storage-remove-{remove}"), STORE_OPTIONS, true);
            s.execute("doc.open", &json!({"path":put(&root, "bracket.smp", &design())})).unwrap();
            let settings = root.join("settings");
            let scope = solidcraft_io::vfs::PathScope::new([root.join("plugins")]);
            solidcraft_io::vfs::scoped(Some(scope), || {
                let failure = s.execute("plugin.remove", &json!({"id":"smp", "remove_user_data":true})).unwrap_err();
                assert!(matches!(failure.host_error(), Some(HostError::PermissionDenied { .. })), "{failure}");
                assert!(root.join("plugins/smp").is_dir());
            });
            s.execute("plugin.remove", &json!({"id":"smp", "remove_user_data":remove})).unwrap();
            assert_eq!(user_storage::load(&settings, "smp").unwrap().is_empty(), remove);
            assert!(!root.join("plugins/smp").exists());
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn importer_dialog_consent_is_consumed_and_cannot_be_replayed_as_options() {
        let (mut s, root) = installed("entry-folder-consent", &[("smp", &["smp"], false)]);
        let library = root.join("library");
        std::fs::create_dir_all(&library).unwrap();
        let library = std::fs::canonicalize(library).unwrap();
        let mut manifest = importer_manifest("smp", &["smp"], false);
        manifest["capabilities"] = json!(["formats@0.2", "folders@0.1"]);
        manifest["runtime"]["entries"][0]["input_schema"] = json!({"type":"object","properties":{
            "library":{"type":"string","format":"directory","x-solidcraft-grant":"read"}
        }});
        std::fs::write(root.join("plugins/smp/plugin.json"), manifest.to_string()).unwrap();
        let package = read_package(&root.join("plugins/smp").to_string_lossy()).unwrap();
        let file = put(&root, "bracket.smp", &design());
        let importer = importer_for(&s, &file, None).unwrap().unwrap();
        let params = json!({"library":library});
        let refused = s.execute("file.import", &json!({"path": file, "options": params})).unwrap_err();
        assert!(matches!(refused.host_error(), Some(HostError::PermissionDenied { .. })), "{refused}");
        assert!(refused.to_string().contains("the option library needs read approval for its folder"), "{refused}");
        s.plugin_state.user.dialog_folders = Some(folders::DialogFolders {
            plugin: "smp".into(),
            approval: package.approval,
            entry: "convert".into(),
            folders: vec![FileGrant { name: "library".into(), folder: library, read: true, write: false }],
            files: Vec::new(),
        });
        assert!(import_file(&mut s, &importer, &file, &params).is_ok());
        assert!(s.plugin_state.user.dialog_folders.is_none() && s.plugin_state.grants.is_empty());
        assert!(import_file(&mut s, &importer, &file, &params).is_err(), "a later programmatic call gets no consent");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn imported_documents_do_not_share_the_converter_templates_identity() {
        let (mut s, root) = installed("distinct-identities", &[("smp", &["smp"], false)]);
        let bytes = design();
        let original_identity = s.document_id.clone();
        let first = put(&root, "first.smp", &bytes);
        let second = put(&root, "second.smp", &bytes);
        s.execute("file.import", &json!({"path":first})).unwrap();
        let first = s.design_token();
        s.execute("file.import", &json!({"path":second})).unwrap();
        let second = s.design_token();
        assert_ne!(first.document_id, original_identity);
        assert_ne!(second.document_id, original_identity);
        assert_ne!(first.document_id, second.document_id);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn conditional_importer(name: &str) -> (Session, std::path::PathBuf) {
        let (s, root) = installed(name, &[("smp", &["smp"], false)]);
        let mut manifest = importer_manifest("smp", &["smp"], false);
        manifest["runtime"]["entries"][0]["input_schema"] = json!({"type":"object","properties":{
            "mode":{"type":"boolean"},
            "count":{"type":"integer","x-solidcraft-visible-when":{"field":"mode","eq":true}},
            "size":{"type":"string","oneOf":[
                {"const":"small","x-solidcraft-when":{"field":"mode","eq":true}},
                {"const":"large","x-solidcraft-when":{"field":"mode","eq":false}}]}
        }});
        std::fs::write(root.join("plugins/smp/plugin.json"), manifest.to_string()).unwrap();
        (s, root)
    }

    #[test]
    fn importer_options_without_conditions_validate_before_entering_wasm() {
        let (mut s, root) = installed("plain-options", &[("smp", &["smp"], false)]);
        let mut manifest = importer_manifest("smp", &["smp"], false);
        manifest["runtime"]["entries"][0]["input_schema"] = json!({"type":"object","required":["width"],"properties":{
            "width":{"type":"number","minimum":1,"maximum":10}
        }});
        std::fs::write(root.join("plugins/smp/plugin.json"), manifest.to_string()).unwrap();
        let file = put(&root, "bracket.smp", &design());
        let mut importer = importer_for(&s, &file, None).unwrap().unwrap();
        let before = s.doc.to_json();
        for options in [json!({"width":0}), json!({}), json!({"width":"2"}), json!({"width":11})] {
            let error = import_file(&mut s, &importer, &file, &options).unwrap_err();
            assert!(matches!(error.host_error(), Some(HostError::InvalidInput { field, .. }) if field == "params.width"), "{error}");
            assert_eq!(s.doc.to_json(), before);
        }
        assert!(import_file(&mut s, &importer, &file, &json!({"width":2})).is_ok());
        // A cached catalog schema must not weaken the schema of the package being executed.
        importer.input_schema = json!({});
        let error = import_file(&mut s, &importer, &file, &json!({"width":0})).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::InvalidInput { field, .. }) if field == "params.width"), "{error}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn importer_options_omit_hidden_fields_before_entering_wasm() {
        let (mut s, root) = conditional_importer("conditional-hidden");
        // The guest traps unless the serialized options contain only {"mode":false}.
        let (package, version) = API.split_once('@').unwrap();
        let fixture = include_str!("importer_fixture.wat").replace("\r\n", "\n").replace("__PACKAGE__", package).replace("__VERSION__", version);
        let signature = "(func $import (;3;) (type 3) (param i32 i32 i32 i32 i64 i32 i32) (result i32)\n";
        assert!(fixture.contains(signature));
        let fixture = fixture.replacen(
            signature,
            &format!("{signature}      local.get 6\n      i32.const 14\n      i32.ne\n      if\n        unreachable\n      end\n"),
            1,
        );
        std::fs::write(root.join("plugins/smp/importer.wasm"), wat::parse_str(fixture).unwrap()).unwrap();
        let file = put(&root, "bracket.smp", &design());
        let importer = importer_for(&s, &file, None).unwrap().unwrap();
        let imported = import_file(&mut s, &importer, &file, &json!({"mode":false,"count":"hidden"}));
        assert!(imported.is_ok(), "{imported:?}");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn importer_options_reject_unavailable_choices_before_entering_wasm() {
        let (mut s, root) = conditional_importer("conditional-choice");
        let file = put(&root, "bracket.smp", &design());
        let importer = importer_for(&s, &file, None).unwrap().unwrap();
        let error = import_file(&mut s, &importer, &file, &json!({"mode":false,"size":"small"})).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::InvalidInput { field, .. }) if field == "params.size"), "{error}");
        assert!(import_file(&mut s, &importer, &file, &json!({"mode":false,"size":"large"})).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn importer_dialog_facts_bind_conditions_but_direct_calls_never_run_the_hook() {
        let (mut session, root) = installed("dialog-file-facts", &[("smp", &["smp", "other"], false)]);
        let mut manifest = importer_manifest("smp", &["smp", "other"], false);
        manifest["runtime"]["entries"][0]["input_schema"] = json!({"type":"object","required":["parts"],"properties":{
            "parts":{"type":"integer","minimum":1,"x-solidcraft-visible-when":{"file":"extension","eq":"smp"}}
        }});
        let folder = root.join("plugins/smp").to_string_lossy().into_owned();
        std::fs::write(root.join("plugins/smp/plugin.json"), manifest.to_string()).unwrap();
        let file = put(&root, "Bracket.SMP", &design());
        let package = read_package(&folder).unwrap();
        let dialog = import_dialog(&session, &folder, &package.approval, "convert", &file, 7, &json!({})).unwrap();
        assert_eq!(dialog.file.name, "Bracket.SMP");
        assert_eq!(dialog.file.extension, "smp");
        assert_eq!(dialog.file.size, std::fs::metadata(&file).unwrap().len());
        assert_eq!(dialog.file.format, "smp.convert");
        assert_eq!(dialog.file.generation, 7);
        assert!(file_facts(&root.join("files").to_string_lossy(), "smp.convert", 7).is_err(), "directories are not files");
        assert!(file_facts(&file, &"x".repeat(162), 7).is_err(), "format facts are bounded");
        let long_extension = put(&root, &format!("part.{}", "a".repeat(33)), b"header");
        assert!(file_facts(&long_extension, "smp.convert", 7).is_err(), "extension facts are bounded");
        assert!(!dialog.hook);
        assert!(craft_plugin::check_input(&dialog.schema, &json!({})).is_err());
        assert!(import_dialog(&session, &folder, "replaced", "convert", &file, 8, &json!({})).is_err());
        let error = session.execute("file.import", &json!({"path":file,"options":{}})).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::InvalidInput { .. })), "{error}");
        let other = put(&root, "Bracket.other", &design());
        assert!(session.execute("file.import", &json!({"path":other,"options":{"parts":"hidden"}})).is_ok());
        // A copied package requesting the hook, but lacking its export, still imports directly:
        // the command calls importer.import-file only. Opening the interactive form fails.
        manifest["capabilities"] = json!(["formats@0.2", "dialog@0.1"]);
        std::fs::write(root.join("plugins/smp/plugin.json"), manifest.to_string()).unwrap();
        assert!(session.execute("file.import", &json!({"path":file,"options":{"parts":2}})).is_ok());
        let package = read_package(&folder).unwrap();
        assert!(import_dialog(&session, &folder, &package.approval, "convert", &file, 9, &json!({})).is_err());
        manifest["capabilities"] = json!(["formats@0.2"]);
        manifest["optional_capabilities"] = json!(["dialog@0.1"]);
        std::fs::write(root.join("plugins/smp/plugin.json"), manifest.to_string()).unwrap();
        let package = read_package(&folder).unwrap();
        assert!(import_dialog(&session, &folder, &package.approval, "convert", &file, 10, &json!({})).is_err(), "a supported optional hook runs");
        manifest["optional_capabilities"] = json!(["dialog@0.2"]);
        std::fs::write(root.join("plugins/smp/plugin.json"), manifest.to_string()).unwrap();
        let package = read_package(&folder).unwrap();
        assert!(
            !import_dialog(&session, &folder, &package.approval, "convert", &file, 11, &json!({})).unwrap().hook,
            "unsupported optional hooks are ignored"
        );
        let scope = solidcraft_io::vfs::PathScope::new(vec![root.join("plugins")]);
        solidcraft_io::vfs::scoped(Some(scope), || {
            assert!(file_facts(&file, "smp.convert", 10).is_err(), "dialog facts obey the caller's file scope");
        });
        std::fs::remove_dir_all(root).unwrap();
    }

    /// An agent that may use only the folder of its input file still sees and uses the installed
    /// importer: the registry is the app's, not the agent's (finding 2 of a new-user walk). The
    /// input file itself is still checked, and refused with the path named.
    #[test]
    fn an_agent_with_only_its_input_folder_lists_describes_and_uses_an_installed_importer() {
        let (mut s, root) = installed("scoped", &[("smp", &["smp"], false)]);
        let file = put(&root, "bracket.smp", &design());
        let elsewhere = root.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let outside = elsewhere.join("other.smp");
        std::fs::write(&outside, design()).unwrap();
        let scope = solidcraft_io::vfs::PathScope::new([root.join("files")]);
        solidcraft_io::vfs::scoped(Some(scope), || {
            let listed = s.execute("plugin.list", &json!({})).unwrap();
            assert_eq!(listed["importers"][0]["id"], "smp.convert", "{listed}");
            assert_eq!(listed["plugins"].as_array().unwrap().len(), 1, "{listed}");
            let tools = s.execute("plugin.tools", &json!({})).unwrap();
            assert_eq!(tools["tools"][0]["name"], "smp.convert", "{tools}");
            // Described as the tool tools/list gives (finding 9): its schema, not "unknown command".
            let described = s.execute("engine.describe", &json!({"command":"smp.convert"})).unwrap();
            assert_eq!(described["kind"], "importer");
            assert_eq!(described["tool"]["input"], tools["tools"][0]["input_schema"]);
            assert_eq!(described["input"]["required"], json!(["path"]));
            assert_eq!(s.execute("doc.open", &json!({"path": file})).unwrap()["format"], "smp.convert");
            assert_eq!(s.execute("file.import", &json!({"path": file, "format": "smp.convert"})).unwrap()["bodies"], 1);
            let refused = s.execute("file.import", &json!({"path": outside.to_string_lossy(), "format": "smp.convert"})).unwrap_err().to_string();
            assert!(refused.contains("other.smp") || refused.contains("elsewhere"), "the input file's own refusal names it: {refused}");
            assert!(!refused.contains("no installed"), "{refused}");
        });
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_trap_fails_that_one_import_and_a_disabled_or_ambiguous_importer_opens_nothing() {
        let (mut s, root) = installed("trap", &[("smp", &["smp"], false)]);
        s.execute("solid.box", &json!({"length":1,"width":1,"height":1})).unwrap();
        let before = s.doc.to_json();
        let failure = s.execute("doc.open", &json!({"path": put(&root, "broken.smp", b"T")})).unwrap_err().to_string();
        assert!(failure.starts_with("Sample Importer could not open broken.smp: it stopped on an error inside the plugin ("), "{failure}");
        assert!(failure.contains("UnreachableCodeReached") && failure.ends_with("Report this to its author."), "{failure}");
        assert_eq!(s.doc.to_json(), before, "the open design is untouched");
        assert_eq!(s.execute("doc.open", &json!({"path": put(&root, "good.smp", &design())})).unwrap()["bodies"], 1);
        s.disabled_plugins.insert("smp".into());
        assert!(s.execute("file.import", &json!({"path": put(&root, "off.smp", &design())})).is_err());
        let (mut two, root2) = installed("two", &[("smp", &["smp"], false), ("other", &["smp"], false)]);
        let ambiguous = two.execute("doc.open", &json!({"path": put(&root2, "x.smp", &design())})).unwrap_err().to_string();
        assert!(ambiguous.contains("other.convert, smp.convert"), "{ambiguous}");
        assert!(two.execute("doc.open", &json!({"path": put(&root2, "x.smp", &design()), "format": "other.convert"})).is_ok());
        std::fs::remove_dir_all(root).unwrap();
        std::fs::remove_dir_all(root2).unwrap();
    }

    #[test]
    fn importer_deadline_keeps_its_existing_ceiling_and_can_be_raised() {
        let (mut s, root) = installed("deadline-ceiling", &[("smp", &["smp"], false)]);
        let path = root.join("plugins/smp");
        let mut m = importer_manifest("smp", &["smp"], false);
        m["runtime"]["limits"]["deadline_ms"] = json!(600000);
        std::fs::write(path.join("plugin.json"), m.to_string()).unwrap();
        assert_eq!(s.execute("plugin.inspect", &json!({"path":path})).unwrap()["within_host_limits"], true);
        assert_eq!(s.execute("plugin.check", &json!({"path":path})).unwrap()["ok"], true);
        assert!(s.execute("file.import", &json!({"path":put(&root,"legacy.smp",&design())})).is_ok());

        m["runtime"]["limits"]["deadline_ms"] = json!(800000);
        std::fs::write(path.join("plugin.json"), m.to_string()).unwrap();
        let error = s.execute("file.import", &json!({"path":put(&root,"larger.smp",&design())})).unwrap_err();
        assert_eq!(error.host_error(), Some(&HostError::OverCeiling { limit: "deadline_ms".into(), requested: 800000, allowed: 600000 }));
        s.plugin_limits = serde_json::from_value(json!({"max_deadline_ms":800000})).unwrap();
        assert_eq!(s.execute("plugin.inspect", &json!({"path":path})).unwrap()["within_host_limits"], true);
        assert!(s.execute("file.import", &json!({"path":put(&root,"approved.smp",&design())})).is_ok());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_import_failure_names_the_plugin_and_the_file_and_says_not_supported_plainly() {
        let (mut s, root) = installed("errors", &[("smp", &["smp"], false)]);
        // A valid file the importer does not convert: "does not support", not "invalid".
        let error = s.execute("doc.open", &json!({"path": put(&root, "sketch.smp", b"U")})).unwrap_err();
        assert_eq!(error.to_string(), "Sample Importer does not support sketch.smp: the model has no solids");
        assert_eq!(error.host_error(), Some(&HostError::Unsupported { reason: "the model has no solids".into() }));
        // An importer built before 0.2 could only say invalid-input: still named, without the jargon.
        let error = s.execute("doc.open", &json!({"path": put(&root, "broken.smp", b"I")})).unwrap_err();
        assert_eq!(error.to_string(), "Sample Importer could not open broken.smp: the model has no solids");
        // More memory than plugins may use: both numbers, and the two ways to allow it.
        let path = root.join("plugins/smp/plugin.json");
        let mut m = importer_manifest("smp", &["smp"], false);
        m["runtime"]["limits"]["memory_mib"] = json!(2048);
        std::fs::write(&path, m.to_string()).unwrap();
        let error = s.execute("doc.open", &json!({"path": put(&root, "big.smp", &design())})).unwrap_err();
        assert_eq!(
            error.to_string(),
            "Sample Importer could not open big.smp: it asks for 2048 MiB of memory, and plugins may use 128 MiB. Install the plugin again and allow its memory request, or raise Max plugin memory (MiB) in Preferences › Plugins (in solidcraft-cli, max_memory_mib in the --plugin-limits file)."
        );
        // Opening a file has no time limit (Cancel stops it), so there is no time-limit message to
        // check here: see an_importer_opening_a_file_runs_past_its_manifests_fuel_and_time_limits.
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn importer_refusals_return_the_typed_message_without_changing_the_design() {
        let (mut s, root) = installed("refusal", &[("smp", &["smp"], false)]);
        let path = put(&root, "refused.smp", b"U");
        let before = s.doc.to_json();
        for command in ["doc.open", "file.import"] {
            let error = s.execute(command, &json!({"path": path})).unwrap_err();
            let EngineError::PluginFailed(failure) = &error else { panic!("{error:?}") };
            assert_eq!(failure.plugin, "Sample Importer");
            assert_eq!(failure.file.as_deref(), Some("refused.smp"));
            assert_eq!(error.host_error(), Some(&HostError::Unsupported { reason: "the model has no solids".into() }));
            assert_eq!(serde_json::to_value(error.host_error()).unwrap(), json!({"kind":"unsupported","reason":"the model has no solids"}));
            assert_eq!(s.doc.to_json(), before);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_assembly_reads_the_files_beside_it_only_when_asked_and_granted_at_install() {
        for (asked, granted) in [(false, false), (true, false), (true, true)] {
            let (mut s, root) = installed(&format!("folder-{asked}-{granted}"), &[("smp", &["smp"], asked)]);
            let package = read_package(&root.join("plugins/smp").to_string_lossy()).unwrap();
            if granted {
                s.plugin_state
                    .grants
                    .insert("smp".into(), Grants { package_hash: Some(package.approval.clone()), input_folder: true, ..Default::default() });
            }
            put(&root, "part.bin", &design());
            let reply = s.execute("doc.open", &json!({"path": put(&root, "assembly.smp", b"S")}));
            match granted {
                false => assert!(reply.unwrap_err().to_string().contains("input_folder"), "asked {asked}"),
                true => assert_eq!(reply.unwrap()["bodies"], 1),
            }
            // Approving the folder for an importer that doesn't ask for it is refused.
            let approval = Grants { input_folder: true, ..Default::default() };
            assert_eq!(validate_grants(&package.manifest, &approval).is_ok(), asked);
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    /// The files beside an import leave out the names every other file access of a plugin does.
    #[test]
    fn an_import_reads_no_hidden_folder_beside_its_file() {
        let (package, version) = API.split_once('@').unwrap();
        for (part, read) in [("parts/part.bin", true), (".private/part.bin", false), ("AppData/part.bin", !cfg!(windows))] {
            let (mut s, root) = installed("hidden-beside", &[("smp", &["smp"], true)]);
            let source = include_str!("importer_fixture.wat").replace("__PACKAGE__", package).replace("__VERSION__", version);
            let length = "i32.const 2048\n        i32.const 8\n";
            assert!(source.contains(length) && source.contains("\"part.bin\""), "the fixture's path");
            let source =
                source.replace(length, &format!("i32.const 2048\n        i32.const {}\n", part.len())).replace("\"part.bin\"", &format!("{part:?}"));
            std::fs::write(root.join("plugins/smp/importer.wasm"), wat::parse_str(source).unwrap()).unwrap();
            let approval = read_package(&root.join("plugins/smp").to_string_lossy()).unwrap().approval;
            s.plugin_state.grants.insert("smp".into(), Grants { package_hash: Some(approval), input_folder: true, ..Default::default() });
            std::fs::create_dir_all(root.join("files").join(part).parent().unwrap()).unwrap();
            put(&root, part, &design());
            let reply = s.execute("doc.open", &json!({"path": put(&root, "assembly.smp", b"S")}));
            match read {
                true => assert_eq!(reply.unwrap()["bodies"], 1, "{part}"),
                false => assert!(reply.unwrap_err().to_string().contains("is not a plain path inside the folder"), "{part}"),
            }
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    /// A session that keeps its grants in the store of `plugins`, as the command line's do.
    fn stored_session(plugins: &Path) -> Session {
        let mut s = Session::default();
        s.plugin_state.plugins_dir = Some(plugins.to_path_buf());
        s.plugin_state.stored = Some(Default::default());
        s
    }

    #[test]
    fn an_import_uses_approvals_from_an_earlier_session_until_the_component_changes_or_is_revoked() {
        let (_, root) = installed("stored", &[]);
        let plugins = root.join("plugins");
        let (package, version) = API.split_once('@').unwrap();
        let component = wat::parse_str(include_str!("importer_fixture.wat").replace("__PACKAGE__", package).replace("__VERSION__", version)).unwrap();
        let manifest = importer_manifest("smp", &["smp"], true).to_string();
        let zip = |component: &[u8]| solidcraft_io::safe_zip::write(&[("plugin.json", manifest.as_bytes()), ("importer.wasm", component)]).unwrap();
        let original = put(&root, "smp.zip", &zip(&component));
        put(&root, "part.bin", &design());
        let assembly = put(&root, "assembly.smp", b"S");
        let open = |s: &mut Session| s.execute("doc.open", &json!({"path": assembly}));

        // Installed and approved in one session, used by the next.
        stored_session(&plugins).execute("plugin.install", &json!({"path": original, "approve": {"input_folder": true}})).unwrap();
        assert!(plugins.join(".grants/smp.json").is_file());
        let mut later = stored_session(&plugins);
        assert_eq!(open(&mut later).unwrap()["bodies"], 1);
        let listed = later.execute("plugin.grants", &json!({})).unwrap();
        assert_eq!((listed["grants"][0]["id"].as_str(), listed["grants"][0]["status"].as_str()), (Some("smp"), Some("current")));
        assert_eq!(listed["grants"][0]["input_folder"], true);
        // A session that does not keep grants between runs gets nothing from the store.
        let mut session_only = Session::default();
        session_only.plugin_state.plugins_dir = Some(plugins.clone());
        assert!(open(&mut session_only).unwrap_err().to_string().contains("input_folder"));

        // The installed component changes: refused until it is installed and approved again.
        let mut changed = component.clone();
        changed.extend([0, 4, 3, b'n', b'e', b'w']);
        std::fs::write(plugins.join("smp/importer.wasm"), &changed).unwrap();
        let mut after_change = stored_session(&plugins);
        assert!(open(&mut after_change).unwrap_err().to_string().contains("re-approval"));
        assert_eq!(after_change.execute("plugin.grants", &json!({})).unwrap()["grants"][0]["status"], "changed");
        let reviewed = put(&root, "changed.zip", &zip(&changed));
        after_change.execute("plugin.install", &json!({"path": reviewed, "replace": true, "approve": {"input_folder": true}})).unwrap();
        assert_eq!(open(&mut stored_session(&plugins)).unwrap()["bodies"], 1);

        // Revoked in one session: the next runs it with nothing granted.
        let revoked = stored_session(&plugins).execute("plugin.revoke", &json!({"id": "smp"})).unwrap();
        assert_eq!(revoked["revoked"], true);
        assert!(!plugins.join(".grants/smp.json").exists());
        let mut after_revoke = stored_session(&plugins);
        assert_eq!(after_revoke.execute("plugin.grants", &json!({})).unwrap()["grants"], json!([]));
        assert!(open(&mut after_revoke).unwrap_err().to_string().contains("input_folder"));
        assert_eq!(after_revoke.execute("doc.open", &json!({"path": put(&root, "one.smp", &design())})).unwrap()["bodies"], 1);
        assert_eq!(after_revoke.execute("plugin.revoke", &json!({"id": "smp"})).unwrap()["revoked"], false);
        assert!(after_revoke.execute("plugin.revoke", &json!({"id": "../smp"})).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_removal_whose_approvals_cannot_be_taken_back_keeps_the_package_installed() {
        let (_, root) = installed("stored-remove", &[]);
        let plugins = root.join("plugins");
        let (package, version) = API.split_once('@').unwrap();
        let component = wat::parse_str(include_str!("importer_fixture.wat").replace("__PACKAGE__", package).replace("__VERSION__", version)).unwrap();
        let manifest = importer_manifest("smp", &["smp"], true).to_string();
        let zip = solidcraft_io::safe_zip::write(&[("plugin.json", manifest.as_bytes()), ("importer.wasm", &component)]).unwrap();
        let original = put(&root, "smp.zip", &zip);
        stored_session(&plugins).execute("plugin.install", &json!({"path": original, "approve": {"input_folder": true}})).unwrap();
        let record = plugins.join(".grants/smp.json");
        // A file scope that reaches the package but not the grant store: the record cannot be
        // deleted, so nothing is removed and the error says why.
        let mut s = stored_session(&plugins);
        let scope = solidcraft_io::vfs::PathScope::new([plugins.join("smp")]);
        let refused = solidcraft_io::vfs::scoped(Some(scope), || s.execute("plugin.remove", &json!({"id": "smp","remove_user_data":false})));
        assert!(refused.unwrap_err().to_string().contains("approvals"));
        assert!(record.is_file() && plugins.join("smp/plugin.json").is_file());
        s.execute("plugin.remove", &json!({"id": "smp","remove_user_data":false})).unwrap();
        assert!(!record.exists() && !plugins.join("smp").exists());
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// Exporter plugins: an export slot writes the open design as a file of an extension it claims.
#[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
mod exporters {
    use super::*;

    fn exporter_manifest(commands: Value) -> Value {
        let slot = |name: &str, extension: &str| json!({"name":name,"kind":"exporter","extensions":[extension]});
        json!({"id":"smp","name":"Sample Exporter","version":"1","capabilities":["formats@0.1"],"runtime":{
            "module":"exporter.wasm","commands":commands,
            "entries":[slot("copy","smp"),json!({"name":"zip","kind":"exporter","extensions":["bundle"],"output":"files"}),slot("error","bad"),slot("trap","bad"),slot("loop","bad"),slot("write","bad")],
            "limits":{"fuel":10_000_000,"memory_mib":2,"deadline_ms":5000}}})
    }
    struct Fixture(std::path::PathBuf);
    impl Fixture {
        fn new(name: &str) -> Self {
            let root = Self(solidcraft_io::vfs::temp_dir().join(format!("sc-plugin-exporter-{}-{name}", std::process::id())));
            let _ = std::fs::remove_dir_all(&root.0);
            root
        }
    }
    impl std::ops::Deref for Fixture {
        type Target = Path;

        fn deref(&self) -> &Self::Target {
            &self.0
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// A session with a box whose plugins folder holds the original exporter fixture, and a folder
    /// to export into. The fixture's `copy` slot writes the reply of `document.inspect`.
    fn installed(name: &str) -> (Session, Fixture) {
        let root = Fixture::new(name);
        let (package, version) = API.split_once('@').unwrap();
        let component = wat::parse_str(include_str!("exporter_fixture.wat").replace("__PACKAGE__", package).replace("__VERSION__", version)).unwrap();
        let dir = root.join("plugins/smp");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("plugin.json"), exporter_manifest(json!(["document.inspect"])).to_string()).unwrap();
        std::fs::write(dir.join("exporter.wasm"), &component).unwrap();
        std::fs::create_dir_all(root.join("files")).unwrap();
        let mut s = Session::new(solidcraft_doc::Document::new("Bracket"));
        s.execute("solid.box", &json!({"length":10,"width":20,"height":5})).unwrap();
        s.plugin_state.plugins_dir = Some(root.join("plugins"));
        (s, root)
    }
    fn at(root: &Path, name: &str) -> String {
        root.join("files").join(name).to_string_lossy().into_owned()
    }
    fn files(root: &Path) -> Vec<String> {
        let mut names: Vec<String> =
            std::fs::read_dir(root.join("files")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    #[test]
    fn the_exporter_fixture_cleans_up_on_return_and_unwind() {
        for unwind in [false, true] {
            let fixture = Fixture::new(if unwind { "cleanup-unwind" } else { "cleanup-return" });
            let path = fixture.0.clone();
            let result = std::panic::catch_unwind(move || {
                let root = fixture;
                std::fs::create_dir_all(root.join("plugins")).unwrap();
                std::fs::write(root.join("partial.wasm"), b"partial setup").unwrap();
                if unwind {
                    panic!("fixture setup interrupted");
                }
            });
            assert_eq!(result.is_err(), unwind);
            assert!(!path.exists(), "fixture files remain at {}", path.display());
        }
    }

    #[test]
    fn an_installed_exporter_id_takes_precedence_over_a_native_file_name() {
        let (mut s, root) = installed("native-name");
        let mut manifest = exporter_manifest(json!(["document.inspect"]));
        manifest["runtime"]["entries"][0]["name"] = json!("step");
        std::fs::write(root.join("plugins/smp/plugin.json"), manifest.to_string()).unwrap();
        let reply = s.execute("file.export", &json!({"path": at(&root, "bracket.step"), "format": "smp.step"})).unwrap();
        assert_eq!(reply["format"], "smp.step");
        let written: Value = serde_json::from_slice(&std::fs::read(at(&root, "bracket.step")).unwrap()).unwrap();
        let mut inspected = s.execute("document.inspect", &json!({})).unwrap();
        inspected["undo"] = json!(0);
        assert_eq!(written, inspected);
    }

    #[test]
    fn a_files_export_slot_writes_a_folder_or_the_original_zip_and_lists_files() {
        let (mut s, root) = installed("multi-file");
        let before = s.doc.to_json();
        let listed = s.execute("plugin.list", &json!({})).unwrap();
        let slot = listed["exporters"].as_array().unwrap().iter().find(|e| e["id"] == "smp.zip").unwrap();
        assert_eq!(slot["output"], "files");
        let tools = s.execute("plugin.tools", &json!({"name":"smp.zip"})).unwrap();
        assert!(tools["tools"][0]["input_schema"]["properties"]["path"]["description"].as_str().unwrap().contains("destination folder"));
        let schema = &tools["tools"][0]["input_schema"];
        assert_eq!(schema["properties"]["overwrite"]["type"], "boolean", "a tool call can replace an earlier export's files");
        assert_eq!(schema["additionalProperties"], false);
        let reply = s.execute("file.export", &json!({"path":at(&root,"sheets"),"format":"smp.zip"})).unwrap();
        let destination = std::path::PathBuf::from(at(&root, "sheets"));
        assert_eq!(reply["files"], json!([destination.join("parts/side.dxf").to_string_lossy(), destination.join("cutlist.csv").to_string_lossy(),]));
        assert_eq!(std::fs::read(at(&root, "sheets/parts/side.dxf")).unwrap(), b"side");
        assert_eq!(std::fs::read(at(&root, "sheets/cutlist.csv")).unwrap(), b"part,count\nside,1\n");
        let reply = s.execute("file.export", &json!({"path":at(&root,"sheets.ZIP"),"format":"smp.zip"})).unwrap();
        assert_eq!(reply["files"], json!([at(&root, "sheets.ZIP")]));
        let zip = std::fs::read(at(&root, "sheets.ZIP")).unwrap();
        assert!(zip.starts_with(b"PK\x03\x04"));
        let payload = include_str!("exporter_fixture.wat").lines().find(|line| line.ends_with(";; archive payload")).unwrap();
        let encoded = payload.split('"').nth(1).unwrap();
        let original: Vec<u8> = encoded.split('\\').filter(|s| !s.is_empty()).map(|s| u8::from_str_radix(s, 16).unwrap()).collect();
        assert_eq!(zip, original, "a zip target keeps the plugin's archive byte for byte");
        let unpacked = solidcraft_io::safe_zip::read(
            &zip,
            solidcraft_io::safe_zip::Limits { max_entries: 10_000, max_entry_bytes: 256 << 20, max_total_bytes: 256 << 20 },
        )
        .unwrap();
        assert_eq!(unpacked.len(), 2);
        assert_eq!(s.doc.to_json(), before);
        assert_eq!(files(&root), ["sheets", "sheets.ZIP"]);
        // A folder that already exists receives the files, even when its name ends with .zip.
        std::fs::create_dir(at(&root, "folder.zip")).unwrap();
        let reply = s.execute("file.export", &json!({"path":at(&root,"folder.zip"),"format":"smp.zip"})).unwrap();
        assert_eq!(reply["files"].as_array().unwrap().len(), 2);
        assert_eq!(std::fs::read(at(&root, "folder.zip/parts/side.dxf")).unwrap(), b"side");
    }

    fn install_archive(root: &Path, bytes: &[u8]) {
        let source = include_str!("exporter_fixture.wat");
        let escaped: String = bytes.iter().map(|b| format!("\\{b:02x}")).collect();
        let source = source
            .lines()
            .map(|line| {
                if line.ends_with(";; archive payload") {
                    format!("    (data (i32.const 4096) \"{escaped}\") ;; archive payload")
                } else if line.ends_with(";; archive length") {
                    format!("        i32.const {} ;; archive length", bytes.len())
                } else {
                    line.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        let (package, version) = API.split_once('@').unwrap();
        let source = source
            .replace("__PACKAGE__", package)
            .replace("__VERSION__", version)
            .replace("(memory (;0;) 4)", "(memory (;0;) 64)")
            .replace("i32.const 8192", "i32.const 2097152");
        std::fs::write(root.join("plugins/smp/exporter.wasm"), wat::parse_str(source).unwrap()).unwrap();
        let mut manifest = exporter_manifest(json!(["document.inspect"]));
        manifest["runtime"]["limits"]["memory_mib"] = json!(8);
        std::fs::write(root.join("plugins/smp/plugin.json"), manifest.to_string()).unwrap();
    }

    #[test]
    fn hostile_export_archives_return_typed_errors_and_write_nothing() {
        let (mut s, root) = installed("hostile-archives");
        let zip = |files: &[(&str, &[u8])]| solidcraft_io::safe_zip::write(files).unwrap();
        let mut archives = vec![b"not a zip".to_vec()];
        for path in ["../escape", "/absolute", "C:/drive", "a\\b", "nested/../../escape"] {
            archives.push(zip(&[(path, b"bad")]));
        }
        archives.push(zip(&[("Side.dxf", b"a"), ("side.dxf", b"b")]));
        archives.push(zip(&[("part", b"a"), ("part/side.dxf", b"b")]));
        let mut link = zip(&[("link", b"elsewhere")]);
        let central = link.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        link[central + 5] = 3; // Unix creator, with a symlink's type bits.
        link[central + 38..central + 42].copy_from_slice(&(0o120777u32 << 16).to_le_bytes());
        archives.push(link);
        for bytes in archives {
            install_archive(&root, &bytes);
            for target in ["sheets", "sheets.zip"] {
                let failure = s.execute("file.export", &json!({"path":at(&root,target),"format":"smp.zip"})).unwrap_err();
                assert!(matches!(failure, EngineError::PluginFailed(ref f) if matches!(f.error, HostError::InvalidInput { .. })), "{failure:?}");
                assert!(files(&root).is_empty());
            }
        }
        let names: Vec<String> = (0..10_001).map(|i| format!("part{i}")).collect();
        let entries: Vec<(&str, &[u8])> = names.iter().map(|name| (name.as_str(), &b""[..])).collect();
        let many = zip(&entries);
        let mut oversized = zip(&[("part", b"x")]);
        let central = oversized.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        oversized[central + 24..central + 28].copy_from_slice(&((256u32 << 20) + 1).to_le_bytes());
        let mut total = zip(&[("part1", b"x"), ("part2", b"x")]);
        let headers: Vec<usize> = total.windows(4).enumerate().filter_map(|(i, w)| (w == b"PK\x01\x02").then_some(i)).collect();
        for central in headers {
            total[central + 24..central + 28].copy_from_slice(&((128u32 << 20) + 1).to_le_bytes());
        }
        for bytes in [many, oversized, total] {
            install_archive(&root, &bytes);
            for target in ["sheets", "sheets.zip"] {
                let failure = s.execute("file.export", &json!({"path":at(&root,target),"format":"smp.zip"})).unwrap_err();
                assert!(matches!(failure, EngineError::PluginFailed(ref f) if matches!(f.error, HostError::LimitExceeded { .. })), "{failure:?}");
                assert!(files(&root).is_empty());
            }
        }
    }

    #[test]
    fn a_files_export_refuses_existing_files_unless_overwrite_is_requested() {
        let (mut s, root) = installed("multi-overwrite");
        std::fs::create_dir_all(at(&root, "sheets/parts")).unwrap();
        std::fs::write(at(&root, "sheets/parts/side.dxf"), b"old").unwrap();
        std::fs::write(at(&root, "sheets/keep.txt"), b"keep").unwrap();
        let params = json!({"path":at(&root,"sheets"),"format":"smp.zip"});
        assert!(s.execute("file.export", &params).is_err());
        assert_eq!(std::fs::read(at(&root, "sheets/parts/side.dxf")).unwrap(), b"old");
        assert!(!Path::new(&at(&root, "sheets/cutlist.csv")).exists());
        let mut params = params;
        params["overwrite"] = json!(true);
        s.execute("file.export", &params).unwrap();
        assert_eq!(std::fs::read(at(&root, "sheets/parts/side.dxf")).unwrap(), b"side");
        assert_eq!(std::fs::read(at(&root, "sheets/keep.txt")).unwrap(), b"keep");
        assert_eq!(files(&root), ["sheets"]);
    }

    #[test]
    fn an_export_slot_writes_what_it_read_of_the_design_and_changes_nothing() {
        let (mut s, root) = installed("round-trip");
        let listed = s.execute("plugin.list", &json!({})).unwrap();
        assert_eq!(listed["exporters"][0]["id"], "smp.copy");
        assert_eq!(listed["plugins"][0]["commands"], json!([]), "an exporter is not a command");
        // An agent's output folder grants no access to the installed package itself.
        solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([root.join("files")])), || {
            let tools = s.execute("plugin.tools", &json!({"name":"smp.copy"})).unwrap();
            assert_eq!(tools["tools"][0]["kind"], "exporter");
            assert!(tools["tools"][0].get("approval").is_none(), "format tools use the package's stored grants");
            let described = s.execute("engine.describe", &json!({"command":"smp.copy"})).unwrap();
            assert_eq!(described["kind"], "exporter");
            assert_eq!(described["tool"]["input"], tools["tools"][0]["input_schema"]);
        });
        let (before, undo) = (s.doc.to_json(), s.undo.len());
        let mut inspected = s.execute("document.inspect", &json!({})).unwrap();
        // The plugin reads a copy of the session that carries no undo history, so it counts none.
        assert_eq!(inspected["undo"], 1);
        inspected["undo"] = json!(0);
        // The extension picks the slot; the file holds exactly what the plugin read.
        let reply = solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([root.join("files")])), || {
            s.execute("file.export", &json!({"path": at(&root, "bracket.smp")}))
        })
        .unwrap();
        assert_eq!((reply["format"].as_str(), reply["plugin"].as_str()), (Some("smp.copy"), Some("Sample Exporter")));
        let written: Value = serde_json::from_slice(&std::fs::read(at(&root, "bracket.smp")).unwrap()).unwrap();
        assert_eq!(written, inspected);
        assert_eq!(reply["bytes"].as_u64(), Some(std::fs::metadata(at(&root, "bracket.smp")).unwrap().len()));
        assert_eq!((s.doc.to_json(), s.undo.len()), (before, undo), "an export leaves the design and its history alone");
        // `format` names a slot even for an extension SolidCraft writes; without it, SolidCraft does.
        assert_eq!(s.execute("file.export", &json!({"path": at(&root, "copy.json"), "format": "smp.copy"})).unwrap()["format"], "smp.copy");
        assert_eq!(s.execute("file.export", &json!({"path": at(&root, "own.json")})).unwrap()["format"], "Design");
        assert!(s.execute("file.export", &json!({"path": at(&root, "own.stl"), "options": {}})).is_err(), "options are a plugin's");
        assert!(s.execute("file.export", &json!({"path": at(&root, "b.smp"), "bodies": ["Box"]})).is_err());
        // A plugin writes its own mesh: SolidCraft's mesh controls are refused, not dropped (#20393).
        for key in [json!({"quality": "fine"}), json!({"chord": 0.05})] {
            let mut p = json!({"path": at(&root, "c.smp")});
            p.as_object_mut().unwrap().extend(key.as_object().unwrap().clone());
            let e = s.execute("file.export", &p).unwrap_err().to_string();
            assert!(e.contains("own formats"), "{p}: {e}");
        }
        // The flat-face mode is SolidCraft's mesh control too: refused, not dropped (#24520).
        let e = s.execute("file.export", &json!({"path": at(&root, "c.smp"), "flat_faces": "compact"})).unwrap_err().to_string();
        assert!(e.contains("`flat_faces` is for SolidCraft's own formats"), "{e}");
        // So is the curved-face mode (#25950): refused, not dropped; absent or null is accepted.
        let e = s.execute("file.export", &json!({"path": at(&root, "c.smp"), "curved_faces": "chord"})).unwrap_err().to_string();
        assert!(e.contains("`curved_faces` is for SolidCraft's own formats"), "{e}");
        assert_eq!(files(&root), ["bracket.smp", "copy.json", "own.json"]);
        // A disabled plugin writes nothing.
        s.disabled_plugins.insert("smp".into());
        assert!(s.execute("file.export", &json!({"path": at(&root, "off.smp")})).is_err());
    }

    #[test]
    fn exporter_hooks_fill_omitted_options_preserve_callers_and_fail_before_writing() {
        let (mut s, root) = installed("dialog-hook");
        let mut manifest = exporter_manifest(json!([]));
        manifest["capabilities"] = json!(["formats@0.2", "dialog@0.1"]);
        manifest["runtime"]["entries"] = json!([{"name":"copy","kind":"exporter","extensions":["smp"],"dialog_hook":true,
        "input_schema":{"type":"object","required":["width"],"properties":{
            "width":{"type":"number","minimum":1},
            "size":{"type":"string","oneOf":[{"const":"small"},{"const":"large"}]}
        }}}]);
        std::fs::write(root.join("plugins/smp/plugin.json"), manifest.to_string()).unwrap();
        let reply = r#"{"width":{"default":24},"size":{"choices":["large"]}}"#;
        // The command fixture echoes its inputs. Give that echo the export-file signature
        // (string and list<u8> share the canonical layout), retaining its update-fields export.
        let source = include_str!("../../../craft-plugin-wasm/src/dialog_fixture.wat")
            .replace(
                r##"(type (;7;) (func (param "entry" string) (param "params" $"#type4 json") (result 6)))"##,
                r##"(type $export-bytes (list u8))
                (type $export-result (result $export-bytes (error $"#type5 plugin-error")))
                (type $export-type (func (param "slot" string) (param "options" $"#type4 json") (result $export-result)))"##,
            )
            .replace("(func $execute (;1;) (type 7)", "(func $execute (;1;) (type $export-type)")
            .replace(r#"(export "execute" (func $execute))"#, r#"(export "export-file" (func $execute))"#)
            .replace(
                r#"(export "__PACKAGE__/entry@__VERSION__" (instance $command))"#,
                r#"(export "__PACKAGE__/formats-provider@__VERSION__" (instance $command))"#,
            )
            .replace("__PACKAGE__", "craft:plugin")
            .replace("__VERSION__", "0.2.0")
            .replace("__REPLY_LEN__", &reply.len().to_string())
            .replace("__REPLY__", &reply.replace('"', "\\22"));
        let component_path = root.join("plugins/smp/exporter.wasm");
        std::fs::write(&component_path, wat::parse_str(source.replace("__HOOK_CODE__", "")).unwrap()).unwrap();
        let tools = s.execute("plugin.tools", &json!({"name":"smp.copy"})).unwrap();
        let schema = &tools["tools"][0]["input_schema"];
        check_input(schema, &json!({"path":at(&root, "defaults.smp"),"options":{}})).unwrap();
        assert!(schema["properties"]["options"].get("required").is_none());
        for (name, options, width) in [("defaults.smp", json!({}), 24), ("explicit.smp", json!({"width":12}), 12)] {
            s.execute("file.export", &json!({"path":at(&root, name),"options":options})).unwrap();
            let written: Value = serde_json::from_slice(&std::fs::read(at(&root, name)).unwrap()).unwrap();
            assert_eq!(written["width"], width);
        }
        let path = at(&root, "refused.smp");
        std::fs::write(&path, b"original").unwrap();
        assert!(s.execute("file.export", &json!({"path":path,"options":{"size":"small"}})).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"original");
        for code in ["unreachable", "(loop $forever br $forever)", "call $box"] {
            std::fs::write(&component_path, wat::parse_str(source.replace("__HOOK_CODE__", code)).unwrap()).unwrap();
            assert!(s.execute("file.export", &json!({"path":path})).is_err(), "{code}");
            assert_eq!(std::fs::read(&path).unwrap(), b"original");
        }
    }

    #[test]
    fn an_export_that_errors_traps_or_runs_away_leaves_the_folder_as_it_was() {
        let (mut s, root) = installed("failures");
        std::fs::write(at(&root, "keep.bad"), b"original").unwrap();
        for (slot, says) in [("error", "refused this design"), ("trap", "UnreachableCodeReached"), ("loop", "fuel")] {
            for name in ["keep.bad", "new.bad"] {
                let failure = s.execute("file.export", &json!({"path": at(&root, name), "format": format!("smp.{slot}")})).unwrap_err().to_string();
                assert!(failure.contains(says), "{slot}: {failure}");
                assert!(failure.starts_with(&format!("Sample Exporter could not export {name}:")), "{failure}");
                if slot == "loop" {
                    assert!(failure.contains("runtime.limits"), "{failure}");
                    assert!(!failure.contains("Preferences"), "{failure}");
                }
            }
        }
        assert_eq!(std::fs::read(at(&root, "keep.bad")).unwrap(), b"original");
        assert_eq!(files(&root), ["keep.bad"], "no new file and no partial or temporary file");
        // The next export gets a fresh instance.
        assert!(s.execute("file.export", &json!({"path": at(&root, "after.smp")})).is_ok());
    }

    /// An exporter that logs a line and then panics or traps keeps that line, as a command does
    /// (#26185), and still writes nothing.
    #[test]
    fn a_trapping_exporter_keeps_the_lines_it_logged_before_it_stopped() {
        let (mut s, root) = installed("logged-trap");
        std::fs::write(root.join("plugins/smp/exporter.wasm"), log_then_trap("formats-provider", "export-file")).unwrap();
        let failure = s.execute("file.export", &json!({"path": at(&root, "part.smp")})).unwrap_err().to_string();
        assert!(failure.starts_with("Sample Exporter could not export part.smp:"), "{failure}");
        assert!(failure.contains("trap=UnreachableCodeReached"), "{failure}");
        assert!(failure.contains("The last lines the plugin logged before it stopped:\nerror: LOGGED: about to stop"), "{failure}");
        assert!(files(&root).is_empty(), "{:?}", files(&root));
    }

    #[test]
    fn an_exporter_reaches_no_other_path_and_may_only_read() {
        let (mut s, root) = installed("no-files");
        let failure = s.execute("file.export", &json!({"path": at(&root, "x.bad"), "format": "smp.write"})).unwrap_err().to_string();
        assert!(failure.contains("file.export"), "{failure}");
        assert_eq!(files(&root), Vec::<String>::new());
        assert!(!Path::new("stolen.txt").exists());
        // A manifest asking for a command that writes, edits or reaches a file is refused at once.
        for commands in [json!(["file.export"]), json!(["solid.box"])] {
            let refused = parse_manifest(exporter_manifest(commands.clone()).to_string().as_bytes(), "smp");
            assert!(refused.is_err(), "{commands}");
        }
        let mut grants = exporter_manifest(json!([]));
        grants["runtime"]["permissions"] = json!({"files":[{"name":"out","write":true}]});
        assert!(parse_manifest(grants.to_string().as_bytes(), "smp").is_err());
        // The caller's file scope decides where an export may go, before any plugin code runs.
        let outside = solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([root.join("plugins")])), || {
            s.execute("file.export", &json!({"path": at(&root, "y.smp")}))
        });
        assert!(outside.is_err());
        assert_eq!(files(&root), Vec::<String>::new());
    }
}

mod install_zip {
    use super::*;
    use crate::plugin::install::{InstallError, unpack};
    use solidcraft_io::safe_zip;

    fn manifest_bytes(id: &str, capabilities: Value) -> Vec<u8> {
        let mut m = manifest();
        m["id"] = json!(id);
        m["name"] = json!("Gears");
        m["capabilities"] = capabilities;
        serde_json::to_vec(&m).unwrap()
    }
    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        safe_zip::write(files).unwrap()
    }
    fn gears(version: &str) -> Vec<u8> {
        let mut m: Value = serde_json::from_slice(&manifest_bytes("gears", json!(["commands@0.1"]))).unwrap();
        m["version"] = json!(version);
        zip(&[("gears-0.1.0/plugin.json", &serde_json::to_vec(&m).unwrap()[..]), ("gears-0.1.0/plugin.wasm", b"\0asm"), ("__MACOSX/._x", b"")])
    }
    /// #29468: a file over the 80 MiB a package may be is first told whether it is a plugin
    /// package at all, from the `.zip`'s list of entries, without reading it whole. A large `.zip`
    /// with no plugin.json, as an app's download is, and a file that is not a `.zip` are "not a
    /// SolidCraft plugin package"; only a package with a plugin.json is "too large". Install and
    /// Check give the same answer.
    #[test]
    fn an_oversized_file_says_whether_it_is_a_plugin_package() {
        use std::io::Write as _;
        let root = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-plugin-oversized-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut s = Session::default();
        s.plugin_state.plugins_dir = Some(root.join("plugins"));
        let limit = crate::plugin::install::MAX_ZIP_BYTES;
        // An app's .zip: one stored entry just past the limit, and no plugin.json.
        let app = root.join("SolidCraft-app.zip");
        {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&app).unwrap());
            let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zip.start_file("SolidCraft/solidcraft.bin", stored).unwrap();
            let chunk = vec![0u8; 1 << 20];
            for _ in 0..=(limit >> 20) {
                zip.write_all(&chunk).unwrap();
            }
            zip.finish().unwrap();
        }
        // Not a .zip at all: zeros past the limit (sparse where the file system allows).
        let data = root.join("data.zip");
        std::fs::File::create(&data).unwrap().set_len(limit as u64 + 1).unwrap();
        for (path, says) in [(&app, "the .zip has no plugin.json"), (&data, "it is not a .zip file")] {
            let path = path.to_string_lossy();
            let expected = format!("{path} is not a SolidCraft plugin package: {says}");
            let installed = s.execute("plugin.install", &json!({"path": path})).unwrap_err().to_string();
            assert!(installed.contains(&expected), "{installed}");
            assert!(!installed.contains("too large"), "{installed}");
            let checked = s.execute("plugin.check", &json!({"path": path})).unwrap();
            assert_eq!(checked["problems"][0]["problem"], expected, "{checked}");
        }
        assert!(!root.join("plugins").exists(), "nothing was installed");
        // A package with a plugin.json is told its size against the limit.
        let package = root.join("gears.zip");
        std::fs::write(&package, zip(&[("gears/plugin.json", &manifest_bytes("gears", json!(["commands@0.1"]))[..])])).unwrap();
        let path = package.to_string_lossy();
        let message = crate::plugin::install::oversized(&path, limit as u64 + 1);
        assert_eq!(message, format!("{path} is too large for a plugin package: 81 MiB, where a package may be at most 80 MiB"));
        let _ = std::fs::remove_dir_all(root);
    }

    /// A package folder that can't be read is named in the error, with the file: the operating
    /// system's words alone ("No such file or directory") named neither the plugin nor the file.
    #[test]
    fn a_package_that_cannot_be_read_is_named_in_the_error() {
        let (mut s, root) = session("unreadable");
        let missing = root.join("plugins/ghost").to_string_lossy().into_owned();
        for (command, params) in
            [("plugin.inspect", json!({"path": missing})), ("plugin.run", json!({"path": missing, "approval": "x", "entry": "make", "params": {}}))]
        {
            let message = s.execute(command, &params).unwrap_err().to_string();
            assert!(message.contains("could not read") && message.contains("ghost") && message.contains("plugin.json"), "{command}: {message}");
        }
        let big = root.join("plugins/big");
        std::fs::create_dir_all(&big).unwrap();
        std::fs::write(big.join("plugin.json"), vec![b' '; MAX_MANIFEST_BYTES + 1]).unwrap();
        let message = s.execute("plugin.inspect", &json!({"path": big.to_string_lossy()})).unwrap_err().to_string();
        assert!(message.contains("big") && message.contains("plugin.json") && message.contains("too large"), "{message}");
        let _ = std::fs::remove_dir_all(root);
    }

    /// Removing a plugin that is not installed, or giving what is not a plugin id, names the id and
    /// says what an id is; both said "invalid ..." with no id, or the operating system's words.
    #[test]
    fn removing_what_is_not_installed_names_the_id() {
        let (mut s, root) = session("remove-unknown");
        std::fs::create_dir_all(root.join("plugins")).unwrap();
        let message = s.execute("plugin.remove", &json!({"id": "ghost"})).unwrap_err().to_string();
        assert!(message.contains("no plugin `ghost` is installed"), "{message}");
        let message = s.execute("plugin.remove", &json!({"id": "Sample"})).unwrap_err().to_string();
        assert!(message.contains("`Sample` is not a plugin id") && message.contains("lowercase"), "{message}");
        let message = s.execute("plugin.remove", &json!({"id": "x".repeat(5000) + "!"})).unwrap_err().to_string();
        assert!(message.contains("is not a plugin id") && message.len() < 400, "an id is cut: {}", message.len());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn uninstall_keeps_user_data_unless_explicitly_removed() {
        let (mut s, root) = session("user-data-removal");
        s.plugin_state.user.user_settings_dir = Some(root.join("settings"));
        let settings = s.plugin_state.user.user_settings_dir.clone().unwrap();
        user_storage::save(&settings, "sample", &BTreeMap::from([("hinge".into(), json!(42))])).unwrap();
        user_storage::save(&settings, "other", &BTreeMap::from([("keep".into(), json!(true))])).unwrap();
        for params in [json!({"id":"sample"}), json!({"id":"sample", "remove_user_data":false}), json!({"id":"sample", "remove_user_data":true})] {
            std::fs::create_dir_all(root.join("plugins/sample")).unwrap();
            assert_eq!(s.execute("plugin.remove", &params).unwrap()["removed"], true);
            assert!(!root.join("plugins/sample").exists());
            assert_eq!(user_storage::load(&settings, "sample").unwrap().is_empty(), params["remove_user_data"] == true);
            assert_eq!(user_storage::load(&settings, "other").unwrap()["keep"], true);
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn uninstall_refuses_user_data_outside_the_callers_scope_before_removing_anything() {
        let (mut s, root) = session("user-data-removal-scope");
        let plugins = root.join("plugins");
        let settings = root.join("settings");
        s.plugin_state.user.user_settings_dir = Some(settings.clone());
        s.plugin_state.stored = Some(Default::default());
        std::fs::create_dir_all(plugins.join("sample")).unwrap();
        let saved = BTreeMap::from([("hinge".into(), json!(42))]);
        user_storage::save(&settings, "sample", &saved).unwrap();
        s.plugin_state.grants.insert("sample".into(), Grants::default());
        s.plugin_state.persist_stored().unwrap();
        let record = plugins.join(".grants/sample.json");
        let approval = std::fs::read(&record).unwrap();
        let scope = solidcraft_io::vfs::PathScope::new([plugins.join("sample"), plugins.join(".grants")]);
        solidcraft_io::vfs::scoped(Some(scope), || {
            let error = s.execute("plugin.remove", &json!({"id":"sample", "remove_user_data":true})).unwrap_err();
            assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { .. })), "{error}");
            assert!(plugins.join("sample").is_dir());
            assert_eq!(std::fs::read(&record).unwrap(), approval);
            assert!(s.plugin_state.grants.contains_key("sample"));
            // The same caller can remove the package and its grants while retaining settings.
            assert_eq!(s.execute("plugin.remove", &json!({"id":"sample"})).unwrap()["removed"], true);
        });
        assert!(!record.exists() && !plugins.join("sample").exists());
        assert_eq!(user_storage::load(&settings, "sample").unwrap(), saved);
        std::fs::remove_dir_all(root).unwrap();
    }

    /// A session whose plugins folder is a fresh temporary one, and the folder of the zip files.
    fn session(name: &str) -> (Session, std::path::PathBuf) {
        let root = solidcraft_io::vfs::temp_dir().join(format!("sc-plugin-install-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("zips")).unwrap();
        let mut s = Session::default();
        s.plugin_state.plugins_dir = Some(root.join("plugins"));
        (s, root)
    }
    fn put(root: &Path, name: &str, bytes: &[u8]) -> String {
        let path = root.join("zips").join(name);
        std::fs::write(&path, bytes).unwrap();
        path.to_string_lossy().into_owned()
    }

    /// A package of a plugin that does not ask for themes is reviewed and installed as it always was:
    /// its review names no theme, and the installed manifest has none.
    #[test]
    fn a_plugin_without_themes_reviews_and_installs_as_before() {
        let (mut s, root) = session("legacy");
        let path = put(&root, "gears.zip", &gears("0.1.0"));
        let dry = s.execute("plugin.install", &json!({"path": path, "dry_run": true})).unwrap();
        assert_eq!(dry["capabilities"], json!(["commands@0.1"]), "{dry}");
        assert!(dry.get("themes").is_none(), "{dry}");
        let reply = s.execute("plugin.install", &json!({"path": path, "approval": dry["approval"], "archive": dry["archive"]})).unwrap();
        assert_eq!(reply["id"], "gears");
        let installed: Value = serde_json::from_slice(&std::fs::read(root.join("plugins/gears/plugin.json")).unwrap()).unwrap();
        assert!(installed.get("themes").is_none());
        assert_eq!(installed["capabilities"], json!(["commands@0.1"]));
    }

    #[test]
    fn invalid_swatches_warn_in_check_and_install_review_but_install_succeeds() {
        let (mut s, root) = session("swatches");
        let mut m: Value = serde_json::from_slice(&manifest_bytes("gears", json!(["commands@0.1"]))).unwrap();
        m["runtime"]["entries"] = json!([{"name":"make","input_schema":{"type":"object","properties":{"finish":{"type":"string","oneOf":[
            {"const":"oak","x-solidcraft-swatch":"bad.png"}, {"const":"plain","x-solidcraft-swatch":"../outside.png"}
        ]}}}}]);
        let (package, version) = API.split_once('@').unwrap();
        let component = wat::parse_str(include_str!("fixture.wat").replace("__PACKAGE__", package).replace("__VERSION__", version)).unwrap();
        let zip = zip(&[("plugin.json", &serde_json::to_vec(&m).unwrap()), ("plugin.wasm", &component), ("bad.png", b"not an image")]);
        let path = put(&root, "swatches.zip", &zip);
        let dry = s.execute("plugin.install", &json!({"path":path,"dry_run":true})).unwrap();
        assert_eq!(dry["param_warnings"].as_array().unwrap().len(), 2);
        let checked = s.execute("plugin.check", &json!({"path":path})).unwrap();
        assert_eq!(checked["ok"], true, "{checked}");
        let warnings: Vec<_> = checked["problems"].as_array().unwrap().iter().filter(|p| p["field"] == "x-solidcraft-swatch").collect();
        assert_eq!(warnings.len(), 2);
        assert!(warnings.iter().all(|p| p["severity"] == "warning"));
        let installed = s.execute("plugin.install", &json!({"path":path})).unwrap();
        assert_eq!(installed["installed"], true);
        let folder = root.join("plugins/gears");
        let checked_folder = s.execute("plugin.check", &json!({"path":folder})).unwrap();
        assert_eq!(checked_folder["ok"], true, "{checked_folder}");
        // Builds without plugin execution also report an unrelated component warning.
        let folder_warnings: Vec<_> = checked_folder["problems"].as_array().unwrap().iter().filter(|p| p["field"] == "x-solidcraft-swatch").collect();
        assert_eq!(folder_warnings.len(), 2);
        assert!(folder_warnings.iter().all(|p| p["severity"] == "warning"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg_attr(feature = "mas", allow(dead_code))] // only the URL install tests use it, and the store build leaves them out
    fn release_metadata(archive: &[u8]) -> Value {
        use sha2::Digest;
        json!({
            "tag_name":"v0.1.0", "draft":false, "prerelease":false,
            "assets":[{"name":"gears.zip",
                "browser_download_url":"https://github.com/maker/gears/releases/download/v0.1.0/gears.zip",
                "digest":format!("sha256:{:x}", sha2::Sha256::digest(archive))}]
        })
    }

    #[cfg_attr(feature = "mas", allow(dead_code))] // only the URL install tests use it, and the store build leaves them out
    fn stub_fetch(s: &mut Session, metadata: Value, archive: Vec<u8>) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
        stub_host(
            s,
            "https://api.github.com/repos/maker/gears/releases/latest",
            "https://github.com/maker/gears/releases/download/v0.1.0/gears.zip",
            metadata,
            archive,
        )
    }

    /// Recorded answers: the release API at `api` says `metadata`, and the one asset is at `asset`.
    #[cfg_attr(feature = "mas", allow(dead_code))] // only the URL install tests use it, and the store build leaves them out
    fn stub_host(
        s: &mut Session,
        api: &'static str,
        asset: &'static str,
        metadata: Value,
        archive: Vec<u8>,
    ) -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
        use crate::plugin::github::{Client, FetchError};
        let downloads = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let download_count = downloads.clone();
        s.plugin_state.http = Some(Client {
            get: std::sync::Arc::new(move |url| {
                assert_eq!(url, api);
                Ok(serde_json::to_vec(&metadata).unwrap())
            }),
            download: std::sync::Arc::new(move |url, to, progress| {
                download_count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                assert_eq!(url, asset);
                assert!(progress(archive.len() as u64, Some(archive.len() as u64)));
                assert!(!progress(crate::plugin::install::MAX_ZIP_BYTES as u64 + 1, None));
                std::fs::write(to, &archive).map_err(|e| FetchError::Failed(e.to_string()))
            }),
        });
        downloads
    }

    #[test]
    fn github_install_sources_accept_only_repository_and_release_urls() {
        use crate::plugin::github::Source;
        for (suffix, tag) in [
            ("", None),
            ("/", None),
            (".git", None),
            ("/releases/latest", None),
            ("/releases/tag/v0.1.0", Some("v0.1.0")),
            ("/tree/v0.1.0", Some("v0.1.0")),
        ] {
            let source = Source::parse(&format!("https://github.com/maker/gears{suffix}")).unwrap();
            assert_eq!(source.repository, "maker/gears");
            assert_eq!(source.tag.as_deref(), tag);
            assert_eq!(
                source.release_url(),
                match tag {
                    Some(tag) => format!("https://api.github.com/repos/maker/gears/releases/tags/{tag}"),
                    None => "https://api.github.com/repos/maker/gears/releases/latest".into(),
                }
            );
        }
        let too_long = format!("https://github.com/maker/gears/tree/{}", "a".repeat(513));
        for url in [
            "http://github.com/maker/gears",
            "https://example.com/maker/gears",
            "ftp://github.com/maker/gears",
            "git@github.com:maker/gears.git",
            "https://github.com.evil.test/maker/gears",
            "https://github.com@evil.test/maker/gears",
            "https://user:secret@github.com/maker/gears",
            "https://github.com:443/maker/gears",
            "https://github.com/maker/gears?ref=main",
            "https://github.com/maker/gears#readme",
            "https://github.com/maker/gears/releases/tag/v0.1.0?download=1",
            "https://github.com/maker/gears/tree/v0.1.0#file",
            "https://github.com/maker/ge%61rs",
            "https://github.com/maker/gears/tree/%2e%2e",
            "https://github.com/maker/../gears",
            "https://github.com/maker/gears/tree/..",
            "https://github.com/maker/gears/tree/.",
            "https://github.com/maker/gears/tree/v0.1.0/../../other",
            "https://github.com/maker/gears\\other",
            "https://github.com/maker",
            "https://github.com//gears",
            "maker",
            "maker/gears@",
            "maker/gears@../x",
            "maker/ge ars",
            "https://gitlab.com/maker",
            "https://gitlab.com/maker/gears/-/blob/main/plugin.json",
            "https://gitlab.com/maker/gears/-/releases/v1?download=1",
            "https://codeberg.org/maker/gears/archive/main.zip",
            "https://codeberg.org/maker/gears/releases/tag/..",
            too_long.as_str(),
        ] {
            let error = Source::parse(url).unwrap_err();
            assert!(
                matches!(error, HostError::InvalidInput { field, reason }
                if field == "url" && reason.contains("https://github.com/")),
                "{url}"
            );
        }
    }

    #[test]
    fn shorthand_and_github_urls_resolve_to_the_release_api() {
        use crate::plugin::github::Source;
        for (input, repository, tag, api) in [
            ("maker/gears", "maker/gears", None, "https://api.github.com/repos/maker/gears/releases/latest"),
            ("maker/gears@v0.1.0", "maker/gears", Some("v0.1.0"), "https://api.github.com/repos/maker/gears/releases/tags/v0.1.0"),
            ("https://github.com/maker/gears.git", "maker/gears", None, "https://api.github.com/repos/maker/gears/releases/latest"),
        ] {
            let source = Source::parse(input).unwrap();
            assert_eq!((source.repository.as_str(), source.tag.as_deref()), (repository, tag), "{input}");
            assert_eq!(source.release_url(), api, "{input}");
            assert_eq!(source.display(), format!("github.com/{repository}"));
        }
    }

    // URL installs: every build but the Mac App Store one (`NETWORK_INSTALLS`).
    #[test]
    #[cfg(not(feature = "mas"))]
    fn a_shorthand_with_a_ref_installs_that_githubs_tagged_release() {
        let (mut s, root) = session("url-shorthand");
        let archive = gears("0.1.0");
        let _ = stub_host(
            &mut s,
            "https://api.github.com/repos/maker/gears/releases/tags/v0.1.0",
            "https://github.com/maker/gears/releases/download/v0.1.0/gears.zip",
            release_metadata(&archive),
            archive,
        );
        let dry = s.execute("plugin.install", &json!({"url":"maker/gears@v0.1.0","dry_run":true})).unwrap();
        assert_eq!((dry["source"].clone(), dry["repository"].clone()), (json!("github.com/maker/gears"), json!("maker/gears")));
        std::fs::remove_dir_all(root).unwrap();
    }

    // URL installs: every build but the Mac App Store one (`NETWORK_INSTALLS`).
    #[test]
    #[cfg(not(feature = "mas"))]
    fn install_url_refuses_unsupported_hosts_with_a_typed_error() {
        let (mut s, root) = session("url-refusal");
        for url in [
            "http://github.com/maker/gears",
            "https://example.com/maker/gears",
            "git@github.com:maker/gears.git",
            "https://gitlab.com/maker/gears",
            "https://codeberg.org/maker/gears",
        ] {
            let error = s.execute("plugin.install", &json!({"url":url,"dry_run":true})).unwrap_err();
            assert!(
                matches!(error.host_error(), Some(HostError::InvalidInput { field, reason })
                if field == "url" && reason.contains("https://github.com/")),
                "{error}"
            );
        }
        let error = s.execute("plugin.install", &json!({"path":"ignored.zip","url":"https://github.com/maker/gears","dry_run":true})).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::InvalidInput { field, .. }) if field == "url"), "{error}");
        assert!(!root.join("plugins").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    /// Every build but the Mac App Store one installs from an address (issue #26091).
    #[test]
    #[cfg(not(feature = "mas"))]
    fn every_other_build_installs_plugins_from_urls() {
        let (mut s, root) = session("url-other-builds");
        let downloads = stub_fetch(&mut s, release_metadata(&gears("0.1.0")), gears("0.1.0"));
        let dry = s.execute("plugin.install", &json!({"url":"maker/gears","dry_run":true})).unwrap();
        assert_eq!(dry["source"], json!("github.com/maker/gears"), "{dry}");
        assert_eq!(downloads.load(std::sync::atomic::Ordering::Relaxed), 1);
        let _ = std::fs::remove_dir_all(root);
    }

    /// The Mac App Store build (`mas`, issue #26091) refuses installs from an address with a typed
    /// error before anything is asked or downloaded, dry run or not, and still installs a `.zip`
    /// the user picked (App Review guideline 2.5.2).
    #[test]
    #[cfg(feature = "mas")]
    fn the_store_build_refuses_url_installs_and_keeps_zip_installs() {
        use crate::plugin::github::Client;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let (mut s, root) = session("url-store-build");
        let asked = std::sync::Arc::new(AtomicUsize::new(0));
        let (get_count, download_count) = (asked.clone(), asked.clone());
        s.plugin_state.http = Some(Client {
            get: std::sync::Arc::new(move |_| {
                get_count.fetch_add(1, Ordering::Relaxed);
                Ok(Vec::new())
            }),
            download: std::sync::Arc::new(move |_, _, _| {
                download_count.fetch_add(1, Ordering::Relaxed);
                Ok(())
            }),
        });
        for params in [
            json!({"url":"maker/gears","dry_run":true}),
            json!({"url":"https://github.com/maker/gears","dry_run":true}),
            json!({"url":"maker/gears@v0.1.0","approval":"a","archive":"b"}),
        ] {
            let error = s.execute("plugin.install", &params).unwrap_err();
            assert!(
                matches!(error.host_error(), Some(HostError::UnsupportedCapability { capability, reason })
                if capability == "install_from_url" && reason.contains("from a file")),
                "{params}: {error}"
            );
        }
        assert_eq!(asked.load(Ordering::Relaxed), 0, "nothing asked or downloaded");
        assert!(!root.join("plugins").exists());
        let path = put(&root, "gears.zip", &gears("0.1.0"));
        let dry = s.execute("plugin.install", &json!({"path": path, "dry_run": true})).unwrap();
        let reply = s.execute("plugin.install", &json!({"path": path, "approval": dry["approval"], "archive": dry["archive"]})).unwrap();
        assert_eq!(reply["id"], "gears");
        assert!(root.join("plugins/gears/plugin.json").is_file());
        let _ = std::fs::remove_dir_all(root);
    }

    // URL installs: every build but the Mac App Store one (`NETWORK_INSTALLS`).
    #[test]
    #[cfg(not(feature = "mas"))]
    fn a_fetched_url_uses_zip_review_and_records_the_repository_before_approval() {
        let (mut s, root) = session("url-valid");
        let archive = gears("0.1.0");
        let original = unpack(&archive).unwrap();
        assert!(original.manifest.updates.is_none());
        let _ = stub_fetch(&mut s, release_metadata(&archive), archive);
        let url = "https://github.com/maker/gears";
        let dry = s.execute("plugin.install", &json!({"url":url,"dry_run":true})).unwrap();
        assert_eq!(dry["repository"], "maker/gears");
        assert_eq!(dry["installed"], false);
        assert_ne!(dry["approval"], original.approval, "the repository belongs to the reviewed manifest");
        assert!(!root.join("plugins").exists());
        assert!(s.plugin_state.grants.is_empty() && s.plugin_state.packages.is_empty());
        for missing in [json!({"url":url}), json!({"url":url,"approval":dry["approval"]}), json!({"url":url,"archive":dry["archive"]})] {
            let error = s.execute("plugin.install", &missing).unwrap_err();
            assert!(
                matches!(error.host_error(), Some(HostError::InvalidInput { field, .. })
                if field == "approval" || field == "archive"),
                "{error}"
            );
            assert!(!root.join("plugins").exists() && s.plugin_state.grants.is_empty());
        }
        let installed = s.execute("plugin.install", &json!({"url":url,"approval":dry["approval"],"archive":dry["archive"]})).unwrap();
        assert_eq!(installed["installed"], true);
        assert_eq!(installed["repository"], "maker/gears");
        assert_eq!(installed["approval"], dry["approval"]);
        assert_eq!(installed["archive"], dry["archive"]);
        let package = read_package(&root.join("plugins/gears").to_string_lossy()).unwrap();
        assert_eq!(package.manifest.updates.unwrap().github, "maker/gears");
        assert_eq!(json!(package.approval), dry["approval"]);
        assert_eq!(s.plugin_state.grants["gears"].package_hash.as_deref(), dry["approval"].as_str());
        assert!(s.plugin_state.grants["gears"].command_groups.is_empty());
        assert!(s.plugin_state.grants["gears"].folders.is_empty());
        assert_eq!(std::fs::read(root.join("plugins/gears/plugin.wasm")).unwrap(), b"\0asm", "installation runs no guest code");
        assert!(s.doc.features.is_empty());
        assert_eq!(std::fs::read_dir(root.join("plugins")).unwrap().count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    // URL installs: every build but the Mac App Store one (`NETWORK_INSTALLS`).
    #[test]
    #[cfg(not(feature = "mas"))]
    fn a_url_archive_changed_after_review_is_refused_without_publishing_or_grants() {
        let (mut s, root) = session("url-changed");
        let original = gears("0.1.0");
        let _ = stub_fetch(&mut s, release_metadata(&original), original.clone());
        let url = "https://github.com/maker/gears";
        let dry = s.execute("plugin.install", &json!({"url":url,"dry_run":true})).unwrap();
        let original = unpack(&original).unwrap();
        let mut files: Vec<_> = original.files.iter().map(|file| (file.path.as_str(), file.bytes.as_slice())).collect();
        files.push(("extra.txt", b"changed after review"));
        let changed = zip(&files);
        let _ = stub_fetch(&mut s, release_metadata(&changed), changed);
        let error = s.execute("plugin.install", &json!({"url":url,"approval":dry["approval"],"archive":dry["archive"]})).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::InvalidInput { field, .. }) if field == "archive"), "{error}");
        assert!(!root.join("plugins").exists());
        assert!(s.plugin_state.grants.is_empty() && s.plugin_state.packages.is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    // URL installs: every build but the Mac App Store one (`NETWORK_INSTALLS`).
    #[test]
    #[cfg(not(feature = "mas"))]
    fn fetched_packages_reject_bad_digests_archives_versions_repositories_and_ambiguous_assets() {
        let archive = gears("0.1.0");
        let metadata = release_metadata(&archive);
        let mut bad_digest = metadata.clone();
        bad_digest["assets"][0]["digest"] = json!(format!("sha256:{}", "0".repeat(64)));
        let invalid_zip = b"not a zip archive".to_vec();
        let wrong_version = gears("0.2.0");
        let invalid_version = gears("vv0.1.0");
        let mut manifest: Value = serde_json::from_slice(&manifest_bytes("gears", json!(["commands@0.1"]))).unwrap();
        manifest["updates"] = json!({"github":"someone/else"});
        let wrong_repository = zip(&[("plugin.json", &serde_json::to_vec(&manifest).unwrap()), ("plugin.wasm", b"\0asm")]);
        let mut ambiguous = metadata.clone();
        let mut second = ambiguous["assets"][0].clone();
        second["name"] = json!("other.zip");
        second["browser_download_url"] = json!("https://github.com/maker/gears/releases/download/v0.1.0/other.zip");
        ambiguous["assets"].as_array_mut().unwrap().push(second);
        let asset_url = |url: &str| {
            let mut metadata = metadata.clone();
            metadata["assets"][0]["browser_download_url"] = json!(url);
            metadata
        };
        let mut missing_digest = metadata.clone();
        missing_digest["assets"][0].as_object_mut().unwrap().remove("digest");
        let mut malformed_digest = metadata.clone();
        malformed_digest["assets"][0]["digest"] = json!("sha256:12345");
        let mut no_assets = metadata.clone();
        no_assets["assets"] = json!([]);
        for (name, metadata, archive, expected_downloads) in [
            ("digest", bad_digest, archive.clone(), 1),
            ("zip", release_metadata(&invalid_zip), invalid_zip, 1),
            ("version", release_metadata(&wrong_version), wrong_version, 1),
            ("invalid-version", release_metadata(&invalid_version), invalid_version, 1),
            ("repository", release_metadata(&wrong_repository), wrong_repository, 1),
            ("ambiguous", ambiguous, archive.clone(), 0),
            ("dot-traversal", asset_url("https://github.com/maker/gears/releases/download/v0.1.0/../../../other/gears.zip"), archive.clone(), 0),
            ("escaped-traversal", asset_url("https://github.com/maker/gears/releases/download/v0.1.0/%2e%2e/gears.zip"), archive.clone(), 0),
            ("asset-host", asset_url("https://evil.test/maker/gears/releases/download/v0.1.0/gears.zip"), archive.clone(), 0),
            ("missing-digest", missing_digest, archive.clone(), 0),
            ("malformed-digest", malformed_digest, archive.clone(), 0),
            ("no-assets", no_assets, archive, 0),
        ] {
            let (mut s, root) = session(&format!("url-refused-{name}"));
            let downloads = stub_fetch(&mut s, metadata, archive);
            s.execute("plugin.install", &json!({"url":"https://github.com/maker/gears","dry_run":true})).unwrap_err();
            assert_eq!(downloads.load(std::sync::atomic::Ordering::Relaxed), expected_downloads, "{name}");
            assert!(!root.join("plugins").exists(), "{name}: no package published");
            assert!(s.plugin_state.grants.is_empty() && s.plugin_state.packages.is_empty(), "{name}");
            std::fs::remove_dir_all(root).unwrap();
        }
    }

    #[test]
    fn a_valid_zip_installs_and_its_entries_resolve() {
        let (mut s, root) = session("valid");
        let path = put(&root, "gears.zip", &gears("0.1.0"));
        let dry = s.execute("plugin.install", &json!({"path": path, "dry_run": true})).unwrap();
        assert_eq!((dry["installed"].clone(), root.join("plugins/gears").exists()), (json!(false), false));
        // A changed auxiliary file keeps the manifest-and-component hash but not the archive's:
        // installing with the reviewed archive hash refuses it and publishes nothing.
        let (m, w) = (
            serde_json::to_vec(&{
                let mut m: Value = serde_json::from_slice(&manifest_bytes("gears", json!(["commands@0.1"]))).unwrap();
                m["version"] = json!("0.1.0");
                m
            })
            .unwrap(),
            b"\0asm",
        );
        let reviewed = zip(&[("gears-0.1.0/plugin.json", &m[..]), ("gears-0.1.0/plugin.wasm", w), ("gears-0.1.0/data.txt", b"reviewed")]);
        let changed = zip(&[("gears-0.1.0/plugin.json", &m[..]), ("gears-0.1.0/plugin.wasm", w), ("gears-0.1.0/data.txt", b"changed")]);
        // Not aux.zip. Windows 10 keeps AUX for a device, whatever the extension.
        let aux = put(&root, "auxiliary.zip", &reviewed);
        let aux_dry = s.execute("plugin.install", &json!({"path": aux, "dry_run": true})).unwrap();
        std::fs::write(&aux, &changed).unwrap();
        let error = s.execute("plugin.install", &json!({"path": aux, "approval": aux_dry["approval"], "archive": aux_dry["archive"]})).unwrap_err();
        assert!(error.to_string().contains("archive"), "{error}");
        assert!(!root.join("plugins/gears").exists() && s.plugin_state.grants.is_empty());
        let reply = s.execute("plugin.install", &json!({"path": path, "approval": dry["approval"], "archive": dry["archive"]})).unwrap();
        assert_eq!(reply["approval"], dry["approval"]);
        assert_eq!(reply["archive"], dry["archive"]);
        assert_eq!(reply["id"], "gears");
        assert_eq!(reply["name"], "Gears");
        assert_eq!(reply["version"], "0.1.0");
        assert_eq!(reply["capabilities"], json!(["commands@0.1"]));
        assert_eq!(reply["granted_capabilities"], reply["capabilities"]);
        assert!(reply.get("min_host_version").is_none() && reply.get("optional_capabilities").is_none() && reply.get("extensions").is_none());
        assert_eq!(reply["entries"], json!(["gears.make"]));
        assert_eq!(reply["commands"], json!(["solid.box"]));
        assert!(reply["permissions"].is_object() && reply.get("replaces").is_none());
        assert_eq!(std::fs::read(root.join("plugins/gears/plugin.wasm")).unwrap(), b"\0asm");
        assert!(!root.join("plugins/gears/__MACOSX").exists());
        // Installed means loaded: the package reads back and plugin.list shows it.
        assert!(read_package(&root.join("plugins/gears").to_string_lossy()).is_ok());
        let list = s.execute("plugin.list", &json!({})).unwrap();
        assert_eq!(list["plugins"][0]["commands"], json!(["gears.make"]));
        let only = std::fs::read_dir(root.join("plugins")).unwrap().count();
        assert_eq!(only, 1, "no staging folders are left behind");
        let _ = std::fs::remove_dir_all(root);
    }

    fn sky(shader: &[u8], extra: &[(&str, &[u8])]) -> Vec<u8> {
        let manifest = json!({"id": "sky", "name": "Sky", "version": "1.0.0", "capabilities": ["shaders@0.1"], "shaders": [
            {"id": "dusk", "name": "Dusk", "kind": "background", "source": "dusk.wgsl", "textures": [{"name": "stars", "file": "stars.png"}]}
        ]});
        let text = serde_json::to_vec(&manifest).unwrap();
        let mut files: Vec<(&str, &[u8])> = vec![("plugin.json", &text[..]), ("dusk.wgsl", shader)];
        files.extend_from_slice(extra);
        zip(&files)
    }
    const DUSK: &[u8] = b"fn background(px: ScPixel) -> vec4<f32> {
    return mix(sc.bottom, textureSample(stars, sc_repeat, px.uv), 0.5);
}
";

    #[test]
    fn a_shader_plugin_installs_without_a_runtime() {
        let (mut s, root) = session("shaders");
        let path = put(&root, "sky.zip", &sky(DUSK, &[("stars.png", b"png")]));
        let reply = s.execute("plugin.install", &json!({"path": path})).unwrap();
        assert_eq!((reply["shaders"].clone(), reply["entries"].clone()), (json!(["sky/dusk"]), json!([])));
        let list = s.execute("plugin.list", &json!({})).unwrap();
        assert_eq!(list["plugins"][0]["manifest"]["shaders"][0]["source"], "dusk.wgsl");
        assert!(root.join("plugins/sky/dusk.wgsl").is_file() && root.join("plugins/sky/stars.png").is_file());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_panel_shader_installs_and_is_reported_apart_from_backgrounds() {
        let (mut s, root) = session("panels");
        let manifest = json!({"id": "frost", "name": "Frost", "version": "1.0.0", "capabilities": ["shaders@0.2"], "shaders": [
            {"id": "frost", "name": "Frost", "kind": "panel", "source": "frost.wgsl", "blur": 16}
        ]});
        let text = serde_json::to_vec(&manifest).unwrap();
        let wgsl = b"fn panel(px: ScPanel) -> vec4<f32> {
    return vec4<f32>(sc_blurred(px.position).rgb, 0.9);
}
";
        let path = put(&root, "frost.zip", &zip(&[("plugin.json", &text[..]), ("frost.wgsl", &wgsl[..])]));
        let reply = s.execute("plugin.install", &json!({"path": path})).unwrap();
        assert_eq!(reply["panel_shaders"], json!(["frost/frost"]));
        assert!(reply["shaders"].as_array().is_none_or(Vec::is_empty), "not a background: {reply}");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_shader_that_cannot_draw_is_refused_at_install() {
        let missing_texture = unpack(&sky(DUSK, &[])).unwrap_err();
        assert_eq!(missing_texture, InstallError::MissingModule("stars.png".into()));
        let broken = unpack(&sky(
            b"fn background(px: ScPixel) -> vec4<f32> {
    return 1.0;
}
",
            &[("stars.png", b"png")],
        ))
        .unwrap_err();
        assert!(broken.to_string().contains("dusk.wgsl: line ") && broken.to_string().contains("vec4<f32>"), "{broken}");
        let bound = b"@group(0) @binding(7) var<storage, read_write> out: array<u32>;
fn background(px: ScPixel) -> vec4<f32> { return sc.top; }
";
        assert!(unpack(&sky(bound, &[("stars.png", b"png")])).unwrap_err().to_string().contains("resource `out`"));
        let text = serde_json::to_vec(&json!({"id": "sky", "name": "Sky", "version": "1", "capabilities": ["shaders@0.1"],
            "shaders": [{"id": "dusk", "name": "Dusk", "kind": "background", "source": "dusk.wgsl"}]}))
        .unwrap();
        assert_eq!(unpack(&zip(&[("plugin.json", &text[..])])).unwrap_err(), InstallError::MissingModule("dusk.wgsl".into()));
    }

    #[test]
    fn install_describes_optional_capabilities_and_preserves_permissions_and_metadata() {
        let (mut s, root) = session("optional-capabilities");
        let mut m = manifest();
        m["min_host_version"] = json!(env!("CARGO_PKG_VERSION"));
        m["optional_capabilities"] = json!(["storage@0.1", "future@0.1"]);
        m["runtime"]["data_format"] = json!(1);
        m["extensions"] = json!({"future":{"revision":2},"permissions":{"net":true,"command_groups":["app"]}});
        let path = put(&root, "optional.zip", &zip(&[("plugin.json", &serde_json::to_vec(&m).unwrap()), ("plugin.wasm", b"x")]));
        let dry = s.execute("plugin.install", &json!({"path":path,"dry_run":true})).unwrap();
        assert_eq!(dry["granted_capabilities"], json!(["commands@0.1", "storage@0.1"]));
        for field in ["min_host_version", "optional_capabilities", "extensions"] {
            assert_eq!(dry[field], m[field]);
        }
        assert!(!root.join("plugins").exists() && s.plugin_state.grants.is_empty());
        let installed = s.execute("plugin.install", &json!({"path":path,"approval":dry["approval"],"archive":dry["archive"]})).unwrap();
        assert_eq!(installed["granted_capabilities"], dry["granted_capabilities"]);
        let stored = read_package(&root.join("plugins/sample").to_string_lossy()).unwrap();
        assert_eq!(stored.manifest.extensions, m["extensions"].as_object().unwrap().clone());
        let grants = &s.plugin_state.grants["sample"];
        assert!(grants.command_groups.is_empty() && grants.folders.is_empty() && !grants.input_folder && grants.memory_mib.is_none());
        assert!(grants.package_hash.is_some());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn install_checks_the_host_version_before_unknown_metadata_and_writes_nothing() {
        let (mut s, root) = session("minimum-host-version");
        let mut m = manifest();
        m["min_host_version"] = json!("999999.0.0");
        m["capabilities"] = json!(["future@0.1"]);
        m["future_field"] = json!(true);
        let path = put(&root, "future.zip", &zip(&[("plugin.json", &serde_json::to_vec(&m).unwrap()), ("plugin.wasm", b"x")]));
        for dry_run in [true, false] {
            let refused = s.execute("plugin.install", &json!({"path":path,"dry_run":dry_run})).unwrap_err();
            assert!(matches!(refused.host_error(), Some(HostError::InvalidManifest { field, .. }) if field == "min_host_version"), "{refused}");
            let text = refused.to_string();
            assert!(text.contains("SolidCraft") && text.contains("999999.0.0") && text.contains(env!("CARGO_PKG_VERSION")), "{text}");
            assert!(!root.join("plugins").exists() && s.plugin_state.grants.is_empty());
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_zip_replaced_after_review_is_refused_before_files_or_grants_are_written() {
        let (mut s, root) = session("swapped-after-review");
        let path = requested_package(&root);
        let dry = s.execute("plugin.install", &json!({"path":path,"dry_run":true})).unwrap();
        assert!(dry["approval"].as_str().is_some_and(|hash| !hash.is_empty()));
        // The same manifest with different component bytes must also invalidate the review.
        let mut replacement = unpack(&std::fs::read(&path).unwrap()).unwrap();
        replacement.files.iter_mut().find(|file| file.path == "plugin.wasm").unwrap().bytes = b"replaced component".to_vec();
        let files: Vec<_> = replacement.files.iter().map(|file| (file.path.as_str(), file.bytes.as_slice())).collect();
        std::fs::write(&path, zip(&files)).unwrap();
        let approve = json!({"command_groups":["file"],"folders":[{"name":"project","path":root,"read":true,"write":false}]});
        let error = s.execute("plugin.install", &json!({"path":path,"approval":dry["approval"],"approve":approve})).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::InvalidInput { field, .. }) if field == "approval"));
        assert!(!root.join("plugins").exists(), "even the plugins root and staging folders stay unwritten");
        assert!(s.plugin_state.grants.is_empty());
        assert!(s.plugin_state.packages.is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    /// #20814: a write that finds another write in progress waits for it, so a job the app gave up on
    /// never overlaps the next install or removal.
    #[test]
    fn a_package_write_waits_for_the_write_in_progress() {
        let (_s, root) = session("write-lock");
        let plugin = unpack(&gears("0.1.0")).unwrap();
        let dir = root.join("plugins");
        let held = crate::plugin::install::write_lock();
        let (finished, done) = std::sync::mpsc::channel();
        let worker = std::thread::spawn({
            let dir = dir.clone();
            move || {
                let result = crate::plugin::install::install(&plugin, &dir, false);
                let _ = finished.send(());
                result
            }
        });
        assert!(done.recv_timeout(std::time::Duration::from_millis(300)).is_err(), "the second write started while the first held the lock");
        assert!(!dir.exists(), "nothing was written yet");
        drop(held);
        assert!(done.recv_timeout(std::time::Duration::from_secs(60)).is_ok(), "the waiting write runs once the lock is free");
        assert!(worker.join().unwrap().is_ok());
        assert!(dir.join("gears").join("plugin.json").exists());
        let _ = std::fs::remove_dir_all(root);
    }

    /// #23591: a rename or a removal refused because a file in the folder is open for a moment is
    /// tried again, and gives up after the set number of attempts; any other error is returned at once.
    #[test]
    fn a_refused_rename_is_tried_again_while_a_file_is_held() {
        use crate::plugin::install::retry_while_held;
        let held = |e: &std::io::Error| e.raw_os_error() == Some(5);
        let pause = std::time::Duration::from_millis(1);
        let mut refusals = 2;
        let mut calls = 0;
        let result = retry_while_held(
            || {
                calls += 1;
                if refusals > 0 {
                    refusals -= 1;
                    Err(std::io::Error::from_raw_os_error(5))
                } else {
                    Ok(())
                }
            },
            held,
            40,
            pause,
        );
        assert!(result.is_ok() && calls == 3, "two refusals, then success: {result:?} after {calls} calls");
        let mut calls = 0;
        let result = retry_while_held(
            || {
                calls += 1;
                Err(std::io::Error::from_raw_os_error(5))
            },
            held,
            4,
            pause,
        );
        assert!(result.is_err() && calls == 4, "gives up after four attempts: {calls}");
        let mut calls = 0;
        let result = retry_while_held(
            || {
                calls += 1;
                Err(std::io::Error::new(std::io::ErrorKind::NotFound, "gone"))
            },
            held,
            40,
            pause,
        );
        assert!(result.is_err() && calls == 1, "another error is not tried again: {calls}");
    }

    /// #23591, on Windows: replacing an installed plugin while another thread holds one of its files
    /// open (as the app's plugin-folder watcher does for a moment) waits for the file and succeeds,
    /// instead of failing with "Access is denied (os error 5)".
    #[cfg(windows)]
    #[test]
    fn replacing_a_plugin_waits_for_a_file_held_open_in_its_folder() {
        let (_s, root) = session("replace-held");
        let dir = root.join("plugins");
        crate::plugin::install::install(&unpack(&gears("0.1.0")).unwrap(), &dir, false).unwrap();
        let file = std::fs::File::open(dir.join("gears").join("plugin.json")).unwrap();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(300));
            drop(file);
        });
        let replaced = crate::plugin::install::install(&unpack(&gears("0.2.0")).unwrap(), &dir, true);
        releaser.join().unwrap();
        assert!(replaced.is_ok(), "{replaced:?}");
        assert_eq!(read_package(&dir.join("gears").to_string_lossy()).unwrap().manifest.version, "0.2.0");
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn replacing_an_installed_plugin_needs_replace() {
        let (mut s, root) = session("replace");
        s.execute("plugin.install", &json!({"path": put(&root, "a.zip", &gears("0.1.0"))})).unwrap();
        let newer = put(&root, "b.zip", &gears("0.2.0"));
        let dry = s.execute("plugin.install", &json!({"path": newer, "dry_run": true})).unwrap();
        assert_eq!(dry["replaces"], "Gears 0.1.0");
        let refused = s.execute("plugin.install", &json!({"path": newer})).unwrap_err().to_string();
        assert!(refused.contains("already installed"), "{refused}");
        let dir = root.join("plugins");
        let error = crate::plugin::install::install(&unpack(&gears("0.2.0")).unwrap(), &dir, false).unwrap_err();
        assert_eq!(error, InstallError::AlreadyInstalled { id: "gears".into(), name: "Gears".into(), version: "0.1.0".into() });
        assert_eq!(read_package(&dir.join("gears").to_string_lossy()).unwrap().manifest.version, "0.1.0", "kept as it was");
        s.execute("plugin.install", &json!({"path": newer, "replace": true})).unwrap();
        assert_eq!(read_package(&dir.join("gears").to_string_lossy()).unwrap().manifest.version, "0.2.0");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "the old folder is gone");
        let _ = std::fs::remove_dir_all(root);
    }

    fn requested_package(root: &Path) -> String {
        let mut m = manifest();
        m["runtime"]["permissions"] = json!({"command_groups":["app","file"],"files":[{"name":"project","read":true,"write":true}]});
        m["runtime"]["entries"] = json!([{"name":"make","slots":[{"kind":"menu","name":"File"},{"kind":"ribbon","name":"Model"}]}]);
        put(root, "requested.zip", &zip(&[("plugin.json", &serde_json::to_vec(&m).unwrap()), ("plugin.wasm", b"inert bytes")]))
    }

    #[test]
    fn a_scoped_caller_can_check_installed_grants_without_access_to_the_package() {
        use solidcraft_io::vfs::{PathScope, scoped};

        let (mut s, root) = session("scoped-grants");
        let path = requested_package(&root);
        let approve = json!({"folders":[{"name":"project","path":root.join("zips"),"read":true,"write":true}]});
        s.execute("plugin.install", &json!({"path":path,"approve":approve})).unwrap();
        let package = root.join("plugins/sample");
        let status = |s: &mut Session| {
            scoped(Some(PathScope::default()), || {
                let listed = s.execute("plugin.grants", &json!({})).unwrap();
                assert!(read_package(&package.to_string_lossy()).is_err(), "the caller still cannot read the package");
                listed["grants"][0]["status"].clone()
            })
        };
        assert_eq!(status(&mut s), "current");
        std::fs::write(package.join("plugin.wasm"), b"changed bytes").unwrap();
        assert_eq!(status(&mut s), "changed");
        std::fs::remove_file(package.join("plugin.json")).unwrap();
        assert_eq!(status(&mut s), "unreadable");
        std::fs::remove_dir_all(&package).unwrap();
        assert_eq!(status(&mut s), "not_installed");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn install_approvals_are_validated_before_writing_and_dry_run_never_stores_them() {
        let (mut s, root) = session("approval");
        let path = requested_package(&root);
        let approve = json!({"command_groups":["file"],"folders":[{"name":"project","path":root,"read":true,"write":false}]});
        let dry = s.execute("plugin.install", &json!({"path":path,"dry_run":true,"approve":approve})).unwrap();
        assert_eq!(dry["entry_points"][0]["slots"].as_array().unwrap().len(), 2);
        assert!(s.plugin_state.grants.is_empty() && !root.join("plugins").exists());
        for unasked in [
            json!({"command_groups":["plugin"]}),
            json!({"folders":[{"name":"unasked","path":root,"read":true,"write":false}]}),
            json!({"folders":[{"name":"project","path":"relative","read":true,"write":false}]}),
            json!({"folders":[{"name":"project","path":root,"read":false,"write":false}]}),
            json!({"folders":[{"name":"project","path":root,"read":true,"write":false},{"name":"project","path":root,"read":true,"write":false}]}),
        ] {
            for dry_run in [false, true] {
                let error = s.execute("plugin.install", &json!({"path":path,"dry_run":dry_run,"approve":unasked})).unwrap_err();
                assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { .. })), "{error}");
                assert!(s.plugin_state.grants.is_empty() && !root.join("plugins").exists());
            }
        }
        // Reject a write escalation even when the folder's name is requested.
        let mut m = manifest();
        m["runtime"]["permissions"] = json!({"files":[{"name":"project","read":true,"write":false}]});
        let read_only = put(&root, "read-only.zip", &zip(&[("plugin.json", &serde_json::to_vec(&m).unwrap()), ("plugin.wasm", b"x")]));
        let error = s
            .execute("plugin.install", &json!({"path":read_only,"approve":{"folders":[{"name":"project","path":root,"read":true,"write":true}]}}))
            .unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { .. })));
        s.execute("plugin.install", &json!({"path":path,"approve":approve})).unwrap();
        let granted = s.plugin_state.grants["sample"].clone();
        assert_eq!(granted.package_hash.as_deref(), Some(read_package(&root.join("plugins/sample").to_string_lossy()).unwrap().approval.as_str()));
        assert_eq!(granted.command_groups, BTreeSet::from(["file".into()]));
        assert_eq!(granted.folders, vec![FileGrant { name: "project".into(), folder: root.clone(), read: true, write: false }]);
        // A refused replacement cannot discard the original grants or package.
        assert!(s.execute("plugin.install", &json!({"path":path})).is_err());
        assert_eq!(s.plugin_state.grants["sample"], granted);
        assert!(s.execute("plugin.remove", &json!({"id":"../outside","remove_user_data":false})).is_err());
        s.disabled_plugins.insert("sample".into());
        let removed = s.execute("plugin.remove", &json!({"id":"sample","remove_user_data":false})).unwrap();
        assert_eq!(removed["removed"], true);
        assert!(!root.join("plugins/sample").exists());
        assert!(
            !s.plugin_state.grants.contains_key("sample")
                && !s.plugin_state.packages.contains_key("sample")
                && !s.disabled_plugins.contains("sample")
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn approved_memory_raises_the_ceiling_for_that_exact_package_only() {
        let (mut s, root) = session("memory");
        let mut m = manifest();
        m["runtime"]["limits"]["memory_mib"] = json!(1024);
        let path = put(&root, "memory.zip", &zip(&[("plugin.json", &serde_json::to_vec(&m).unwrap()), ("plugin.wasm", b"inert bytes")]));
        let dry = s.execute("plugin.install", &json!({"path":path,"dry_run":true})).unwrap();
        assert_eq!((dry["limits"]["memory_mib"].as_u64(), dry["host_limits"]["max_memory_mib"].as_u64()), (Some(1024), Some(128)));
        for wrong in [json!(512), json!(2048), json!(0), json!(-1), json!("1024")] {
            assert!(s.execute("plugin.install", &json!({"path":path,"approve":{"memory_mib":wrong}})).is_err(), "{wrong}");
            assert!(s.plugin_state.grants.is_empty() && !root.join("plugins").exists());
        }
        s.execute("plugin.install", &json!({"path":path,"approve":{"memory_mib":1024}})).unwrap();
        let approval = read_package(&root.join("plugins/sample").to_string_lossy()).unwrap().approval;
        assert_eq!(s.plugin_state.grants["sample"].memory_mib, Some(1024));
        assert_eq!(host_limits_for(&s, "sample", &approval).max_memory_mib, 1024);
        assert_eq!(host_limits_for(&s, "sample", "another package").max_memory_mib, 128);
        assert_eq!(s.plugin_limits.max_memory_mib, 128, "the user's ceiling for other plugins is unchanged");
        let inspected = s.execute("plugin.inspect", &json!({"path":root.join("plugins/sample")})).unwrap();
        assert_eq!(inspected["within_host_limits"], true);
        // Reinstalling without approving memory takes the grant away.
        s.execute("plugin.install", &json!({"path":path,"replace":true})).unwrap();
        assert_eq!(host_limits_for(&s, "sample", &approval).max_memory_mib, 128);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn approved_fuel_is_stored_for_the_exact_package_and_replacement_asks_again() {
        let (mut s, root) = session("fuel");
        let fuel = 10_000_000_000_000_u64;
        let mut m = manifest();
        m["runtime"]["limits"]["fuel"] = json!(fuel);
        let path = put(&root, "fuel.zip", &zip(&[("plugin.json", &serde_json::to_vec(&m).unwrap()), ("plugin.wasm", b"inert bytes")]));
        let dry = s.execute("plugin.install", &json!({"path":path,"dry_run":true})).unwrap();
        assert_eq!(dry["limits"]["fuel"], fuel);
        assert_eq!(dry["host_limits"]["max_fuel"], 100_000_000_000_u64);
        assert!(s.plugin_state.grants.is_empty());
        for wrong in [json!(fuel - 1), json!(fuel + 1), json!(0), json!(-1), json!("10000000000000")] {
            assert!(s.execute("plugin.install", &json!({"path":path,"approve":{"fuel":wrong}})).is_err(), "{wrong}");
            assert!(!root.join("plugins").exists());
        }
        s.plugin_state.stored = Some(Default::default());
        s.execute("plugin.install", &json!({"path":path,"approval":dry["approval"],"approve":{"fuel":fuel}})).unwrap();
        let installed = root.join("plugins/sample");
        let approval = read_package(&installed.to_string_lossy()).unwrap().approval;
        assert_eq!(serde_json::to_value(&s.plugin_state.grants["sample"]).unwrap()["fuel"], fuel);
        assert_eq!(host_limits_for(&s, "sample", &approval).max_fuel, fuel);
        assert_eq!(host_limits_for(&s, "other", &approval).max_fuel, s.plugin_limits.max_fuel);
        assert_eq!(s.plugin_limits.max_fuel, 100_000_000_000);
        let mut later = Session::default();
        later.plugin_state.plugins_dir = Some(root.join("plugins"));
        later.plugin_state.stored = Some(Default::default());
        later.plugin_state.refresh_stored();
        assert_eq!(later.execute("plugin.grants", &json!({})).unwrap()["grants"][0]["fuel"], fuel);
        assert_eq!(host_limits_for(&later, "sample", &approval).max_fuel, fuel);
        m["runtime"]["limits"]["fuel"] = json!(fuel - 1);
        std::fs::write(installed.join("plugin.json"), m.to_string()).unwrap();
        let changed = read_package(&installed.to_string_lossy()).unwrap().approval;
        assert_ne!(approval, changed);
        assert_eq!(host_limits_for(&later, "sample", &changed).max_fuel, later.plugin_limits.max_fuel);
        assert_eq!(later.execute("plugin.grants", &json!({})).unwrap()["grants"][0]["status"], "changed");
        s.execute("plugin.install", &json!({"path":path,"replace":true})).unwrap();
        assert_eq!(host_limits_for(&s, "sample", &approval).max_fuel, s.plugin_limits.max_fuel);
        s.execute("plugin.revoke", &json!({"id":"sample"})).unwrap();
        assert!(s.execute("plugin.grants", &json!({})).unwrap()["grants"].as_array().unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn fuel_above_the_hard_ceiling_is_refused_before_installation() {
        let (mut s, root) = session("fuel-hard-ceiling");
        let mut m = manifest();
        let ceiling = 10_000_000_000_000_u64;
        m["runtime"]["limits"]["fuel"] = json!(ceiling + 1);
        let path = put(&root, "fuel.zip", &zip(&[("plugin.json", &serde_json::to_vec(&m).unwrap()), ("plugin.wasm", b"inert bytes")]));
        s.plugin_limits.max_fuel = u64::MAX;
        for args in [json!({"path":path,"dry_run":true}), json!({"path":path,"approve":{"fuel":ceiling + 1}})] {
            let error = s.execute("plugin.install", &args).unwrap_err();
            assert_eq!(error.host_error(), Some(&HostError::OverCeiling { limit: "fuel".into(), requested: ceiling + 1, allowed: ceiling }));
            assert!(error.to_string().contains(&(ceiling + 1).to_string()) && error.to_string().contains(&ceiling.to_string()));
            assert!(!root.join("plugins").exists() && s.plugin_state.grants.is_empty());
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn installs_without_approval_grant_nothing_and_replacement_drops_stale_grants() {
        let (mut s, root) = session("stale");
        let path = requested_package(&root);
        s.execute("plugin.install", &json!({"path":path})).unwrap();
        assert_eq!(s.plugin_state.grants["sample"].command_groups, BTreeSet::new());
        assert!(s.plugin_state.grants["sample"].folders.is_empty());
        assert!(s.plugin_state.grants["sample"].package_hash.is_some());
        s.execute("plugin.install", &json!({"path":path,"replace":true,"approve":{"command_groups":["app","file"],"folders":[{"name":"project","path":root,"read":true,"write":true}]}})).unwrap();
        let mut m = manifest();
        m["runtime"]["permissions"] = json!({"command_groups":["app"]});
        let newer = put(&root, "newer.zip", &zip(&[("plugin.json", &serde_json::to_vec(&m).unwrap()), ("plugin.wasm", b"new bytes")]));
        s.execute("plugin.install", &json!({"path":newer,"replace":true,"approve":{"command_groups":["app"]}})).unwrap();
        let package_hash = Some(read_package(&root.join("plugins/sample").to_string_lossy()).unwrap().approval);
        assert_eq!(
            s.plugin_state.grants["sample"],
            Grants { package_hash: package_hash.clone(), command_groups: BTreeSet::from(["app".into()]), ..Default::default() }
        );
        s.execute("plugin.install", &json!({"path":newer,"replace":true})).unwrap();
        assert_eq!(s.plugin_state.grants["sample"], Grants { package_hash, ..Default::default() });
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn hostile_install_approvals_and_remove_scopes_leave_the_package_unchanged() {
        let (mut s, root) = session("hostile");
        let path = requested_package(&root);
        for approve in [
            json!(false),
            json!([]),
            json!([["file"], []]),
            json!({"folders":[["project",root,true,true]]}),
            json!({"extra":true}),
            json!({"folders":[{"name":"project","folder":root,"read":true,"write":true}]}),
            json!({"folders":[{"name":"project","path":root,"read":"yes","write":true}]}),
        ] {
            assert!(
                s.execute("plugin.install", &json!({"path":path,"approve":approve})).is_err(),
                "refuse non-object or invalid approval: {approve}"
            );
            assert!(!root.join("plugins").exists());
        }
        let approve = json!({"folders":[{"name":"project","path":root,"read":true,"write":true}]});
        assert!(s.execute("plugin.install", &json!([path, false, false, approve])).is_err(), "install parameters must be an object");
        assert!(!root.join("plugins").exists());
        solidcraft_io::vfs::scoped(Some(Default::default()), || {
            assert!(s.execute("plugin.install", &json!({"path":path,"approve":approve})).is_err());
        });
        solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([root.join("zips")])), || {
            assert!(s.execute("plugin.install", &json!({"path":path,"approve":approve})).is_err(), "folder approval retains caller scope");
        });
        assert!(!root.join("plugins").exists());
        s.execute("plugin.install", &json!({"path":path,"approve":approve})).unwrap();
        let hidden = root.join("plugins/sample/.private");
        std::fs::write(&hidden, "private").unwrap();
        solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::default().with_design_folder(&root)), || {
            assert!(s.execute("plugin.remove", &json!({"id":"sample","remove_user_data":false})).is_err());
        });
        // Replacement must not erase hidden descendants that this caller cannot remove.
        let prior_grants = s.plugin_state.grants["sample"].clone();
        solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::default().with_design_folder(&root)), || {
            assert!(s.execute("plugin.install", &json!({"path":path,"replace":true})).is_err());
        });
        assert_eq!(s.plugin_state.grants["sample"], prior_grants);
        assert!(hidden.exists() && s.plugin_state.grants.contains_key("sample"));
        solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([root.join("plugins")])), || {
            s.execute("plugin.remove", &json!({"id":"sample","remove_user_data":false})).unwrap();
        });
        let hidden_zip = put(
            &root,
            "hidden.zip",
            &zip(&[("plugin.json", &serde_json::to_vec(&manifest()).unwrap()), ("plugin.wasm", b"x"), (".private", b"new private data")]),
        );
        solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::default().with_design_folder(&root)), || {
            assert!(s.execute("plugin.install", &json!({"path":hidden_zip})).is_err());
        });
        assert!(!root.join("plugins/sample").exists());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn unsafe_oversized_and_incomplete_zips_are_refused_before_anything_is_written() {
        let good_bytes = manifest_bytes("gears", json!(["commands@0.1"]));
        let good: &[u8] = &good_bytes;
        let slip = unpack(&zip(&[("plugin.json", good), ("plugin.wasm", b"x"), ("../evil", b"x")])).unwrap_err();
        assert!(matches!(slip, InstallError::Archive(safe_zip::Error::UnsafeEntry { .. })), "{slip}");
        let absolute = unpack(&zip(&[("/plugin.json", good)])).unwrap_err();
        assert!(matches!(absolute, InstallError::Archive(safe_zip::Error::UnsafeEntry { .. })), "{absolute}");
        let huge = vec![0u8; craft_plugin::MAX_IMPORTER_COMPONENT_BYTES + 1];
        let bomb = unpack(&zip(&[("plugin.json", good), ("plugin.wasm", &huge[..])])).unwrap_err();
        assert!(matches!(bomb, InstallError::Archive(safe_zip::Error::EntryTooLarge { .. })), "{bomb}");
        // A command plugin's component stays within 16 MiB; only an importer's may be larger.
        let big = vec![0u8; MAX_COMPONENT_BYTES + 1];
        let command = unpack(&zip(&[("plugin.json", good), ("plugin.wasm", &big[..])])).unwrap_err();
        assert!(matches!(command, InstallError::Manifest(HostError::LimitExceeded { .. })), "{command}");
        let chunk = vec![0u8; 15 << 20];
        let many: Vec<String> = (0..6).map(|i| format!("data/{i}.bin")).collect();
        let mut files: Vec<(&str, &[u8])> = vec![("plugin.json", good), ("plugin.wasm", b"x")];
        files.extend(many.iter().map(|n| (n.as_str(), chunk.as_slice())));
        assert_eq!(unpack(&zip(&files)).unwrap_err(), InstallError::Archive(safe_zip::Error::TooLarge { limit: 80 << 20 }));
        assert_eq!(unpack(&zip(&[("plugin.wasm", b"x")])).unwrap_err(), InstallError::MissingManifest);
        assert_eq!(unpack(&zip(&[("plugin.json", good)])).unwrap_err(), InstallError::MissingModule("plugin.wasm".into()));
        // GitHub's "Source code" archive of a release: one folder with the manifest and the
        // sources, but no built module. The refusal points to the plugin's own .zip (#16736).
        let source = zip(&[("gears-0.1.1/plugin.json", good), ("gears-0.1.1/Cargo.toml", b"[package]"), ("gears-0.1.1/src/lib.rs", b"")]);
        let error = unpack(&source).unwrap_err();
        assert_eq!(error, InstallError::SourceOnly("plugin.wasm".into()));
        assert!(error.to_string().contains("the plugin's own .zip from its release"), "{error}");
        let two = zip(&[("a/plugin.json", good), ("a/plugin.wasm", b"x"), ("b/plugin.json", good), ("b/plugin.wasm", b"x")]);
        assert_eq!(unpack(&two).unwrap_err(), InstallError::NotOnePlugin);
        let stray = zip(&[("a/plugin.json", good), ("a/plugin.wasm", b"x"), ("other.txt", b"x")]);
        assert_eq!(unpack(&stray).unwrap_err(), InstallError::NotOnePlugin);
        let deep = zip(&[("a/b/plugin.json", good), ("a/b/plugin.wasm", b"x")]);
        assert_eq!(unpack(&deep).unwrap_err(), InstallError::NotOnePlugin);
        let newer = unpack(&zip(&[("plugin.json", &manifest_bytes("gears", json!(["commands@0.3"]))[..]), ("plugin.wasm", b"x")])).unwrap_err();
        assert!(matches!(&newer, InstallError::Manifest(HostError::UnsupportedCapability { .. })), "{newer}");
        assert_eq!(newer.to_string(), "needs commands 0.3; update SolidCraft or the plugin");
        // Through the command: refused, and the plugins folder is never created.
        let (mut s, root) = session("refused");
        let path = put(&root, "slip.zip", &zip(&[("plugin.json", good), ("plugin.wasm", b"x"), ("../evil", b"x")]));
        assert!(s.execute("plugin.install", &json!({"path": path})).is_err());
        let path = put(&root, "newer.zip", &zip(&[("plugin.json", &manifest_bytes("gears", json!(["commands@0.3"]))[..]), ("plugin.wasm", b"x")]));
        let error = s.execute("plugin.install", &json!({"path": path})).unwrap_err();
        assert!(matches!(error.host_error(), Some(HostError::UnsupportedCapability { .. })), "{error}");
        assert!(!root.join("plugins").exists() && !root.join("evil").exists());
        let _ = std::fs::remove_dir_all(root);
    }
}

fn user_storage_host(root: &Path, id: &str) -> SolidCraftHost {
    let mut session = Session::new(solidcraft_doc::Document::new("A different design"));
    session.plugin_state.user.user_settings_dir = Some(root.to_path_buf());
    session.plugin_state.user.user_storage_caller = Some(id.into());
    SolidCraftHost {
        input_folders: Vec::new(),
        forms: Vec::new(),
        form_source: None,
        session,
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        messages: Vec::new(),
        usage: None,
        user_data: None,
    }
}

#[test]
fn user_storage_persists_across_sessions_and_designs_and_is_private_and_undo_free() {
    let root = std::env::temp_dir().join(format!("solidcraft-user-storage-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut host = user_storage_host(&root, "gears");
    let original = host.session.doc.clone();
    host.begin_transaction().unwrap();
    host.user_storage_set("hinge", &json!({"type":"concealed"})).unwrap();
    assert_eq!(host.user_storage_get("hinge").unwrap(), Some(json!({"type":"concealed"})));
    host.commit_transaction().unwrap();
    host.publish_committed().unwrap();
    assert!(std::sync::Arc::ptr_eq(&original, &host.session.doc));
    assert!(host.session.undo.is_empty() && host.session.doc.plugin_data.is_empty());
    let mut reopened = user_storage_host(&root, "gears");
    reopened.begin_transaction().unwrap();
    assert_eq!(reopened.user_storage_list().unwrap(), vec!["hinge"]);
    assert_eq!(reopened.user_storage_get("hinge").unwrap(), Some(json!({"type":"concealed"})));
    reopened.user_storage_set("hinge", &json!("discarded")).unwrap();
    reopened.rollback_transaction().unwrap();
    let mut other = user_storage_host(&root, "other");
    other.begin_transaction().unwrap();
    assert_eq!(other.user_storage_get("hinge").unwrap(), None);
    other.user_storage_set("hinge", &json!(17)).unwrap();
    other.commit_transaction().unwrap();
    other.publish_committed().unwrap();
    reopened.begin_transaction().unwrap();
    assert_eq!(reopened.user_storage_get("hinge").unwrap(), Some(json!({"type":"concealed"})));
    assert!(reopened.user_storage_remove("hinge").unwrap());
    assert!(!reopened.user_storage_remove("hinge").unwrap());
    reopened.commit_transaction().unwrap();
    reopened.publish_committed().unwrap();
    assert_eq!(user_storage::load(&root, "other").unwrap()["hinge"], json!(17));
    host.session.plugin_state.user.user_storage_caller = None;
    host.begin_transaction().unwrap();
    assert!(matches!(host.user_storage_list(), Err(HostError::PermissionDenied { .. })));
    assert!(user_storage::load(&root, "../other").is_err());
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn user_storage_stale_commits_conflict_without_losing_keys_and_can_be_retried() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-user-storage-conflict-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    for initial in [None, Some(BTreeMap::from([("existing".into(), json!(0))]))] {
        if let Some(data) = &initial {
            user_storage::save(&root, "gears", data).unwrap();
        }
        let mut first = user_storage_host(&root, "gears");
        let mut second = user_storage_host(&root, "gears");
        let mut reader = user_storage_host(&root, "gears");
        first.begin_transaction().unwrap();
        second.begin_transaction().unwrap();
        reader.begin_transaction().unwrap();
        assert_eq!(reader.user_storage_get("first").unwrap(), None);
        first.user_storage_set("first", &json!(1)).unwrap();
        second.user_storage_set("second", &json!(2)).unwrap();
        let original = second.session.doc.clone();
        second.transaction.as_mut().unwrap().doc_mut().name = "Uncommitted".into();
        first.commit_transaction().unwrap();
        first.publish_committed().unwrap();
        reader.commit_transaction().unwrap();
        reader.publish_committed().unwrap();
        let committed = user_storage::load(&root, "gears").unwrap();
        let error = second.commit_transaction().unwrap_err();
        assert_eq!(error, HostError::UserStorageConflict { plugin: "gears".into() });
        assert_eq!(serde_json::to_value(&error).unwrap(), json!({"kind":"user_storage_conflict", "plugin":"gears"}));
        let message = PluginFailure {
            requested_limits: None,
            fixed_budget: false,
            plugin: "Gears".into(),
            file: None,
            exporting: false,
            error,
            messages: Vec::new(),
        }
        .text();
        assert!(message.starts_with("Gears:"), "{message}");
        assert!(message.contains("Retry the plugin run"), "{message}");
        assert!(std::sync::Arc::ptr_eq(&original, &second.session.doc));
        assert_eq!(user_storage::load(&root, "gears").unwrap(), committed);
        assert!(second.session.undo.is_empty() && second.session.doc.plugin_data.is_empty());
        second.rollback_transaction().unwrap();
        second.begin_transaction().unwrap();
        assert_eq!(second.user_storage_get("first").unwrap(), Some(json!(1)));
        second.user_storage_set("second", &json!(2)).unwrap();
        second.commit_transaction().unwrap();
        second.publish_committed().unwrap();
        let mut expected = initial.unwrap_or_default();
        expected.extend([("first".into(), json!(1)), ("second".into(), json!(2))]);
        assert_eq!(user_storage::load(&root, "gears").unwrap(), expected);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn user_storage_serialises_publication_and_refuses_a_deleted_snapshot() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("solidcraft-user-storage-lock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    user_storage::save(&root, "gears", &BTreeMap::from([("existing".into(), json!(0))])).unwrap();
    let mut host = user_storage_host(&root, "gears");
    host.begin_transaction().unwrap();
    host.user_storage_set("new", &json!(1)).unwrap();
    let lock = std::fs::OpenOptions::new().read(true).write(true).open(root.join("plugin-user-data/gears.lock")).unwrap();
    lock.try_lock().unwrap();
    let conflict = HostError::UserStorageConflict { plugin: "gears".into() };
    assert_eq!(host.commit_transaction().unwrap_err(), conflict);
    assert_eq!(user_storage::save(&root, "gears", &BTreeMap::new()).unwrap_err(), conflict);
    assert_eq!(user_storage::remove(&root, "gears").unwrap_err(), conflict);
    assert_eq!(user_storage::load(&root, "gears").unwrap(), BTreeMap::from([("existing".into(), json!(0))]));
    drop(lock);
    user_storage::remove(&root, "gears").unwrap();
    assert_eq!(host.commit_transaction().unwrap_err(), conflict, "a stale run must not resurrect removed settings");
    assert!(user_storage::load(&root, "gears").unwrap().is_empty());
    host.rollback_transaction().unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn user_storage_bounds_hostile_files_and_keys_before_writing() {
    let root = std::env::temp_dir().join(format!("solidcraft-user-storage-limits-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut host = user_storage_host(&root, "gears");
    host.begin_transaction().unwrap();
    for key in ["", "bad\nkey", &"x".repeat(129)] {
        assert!(matches!(host.user_storage_set(key, &json!(1)), Err(HostError::InvalidInput { .. })));
    }
    for n in 0..craft_plugin::MAX_USER_STORAGE_KEYS {
        host.user_storage_set(&format!("k{n}"), &json!(null)).unwrap();
    }
    assert_eq!(host.user_storage_set("overflow", &json!(1)).unwrap_err(), HostError::LimitExceeded { limit: "user-storage keys (128)".into() });
    assert_eq!(
        host.user_storage_set("k0", &json!("x".repeat(craft_plugin::MAX_USER_STORAGE_BYTES))).unwrap_err(),
        HostError::LimitExceeded { limit: "user-storage total bytes (65536)".into() }
    );
    host.commit_transaction().unwrap();
    host.publish_committed().unwrap();
    let path = root.join("plugin-user-data/gears.json");
    std::fs::write(&path, vec![b' '; craft_plugin::MAX_USER_STORAGE_BYTES + 1]).unwrap();
    assert!(matches!(user_storage::load(&root, "gears"), Err(HostError::LimitExceeded { .. })));
    std::fs::write(&path, b"invalid JSON").unwrap();
    assert!(matches!(user_storage::load(&root, "gears"), Err(HostError::InvalidInput { .. })));
    #[cfg(unix)]
    {
        std::fs::remove_file(&path).unwrap();
        let outside = root.join("outside.json");
        std::fs::write(&outside, b"{}").unwrap();
        std::os::unix::fs::symlink(&outside, &path).unwrap();
        assert!(user_storage::load(&root, "gears").is_err());
        assert!(user_storage::save(&root, "gears", &BTreeMap::new()).is_err());
        assert_eq!(std::fs::read(&outside).unwrap(), b"{}");
    }
    std::fs::remove_dir_all(root).unwrap();
}

/// The `storage.*` commands as a running plugin sees them: its own data only, files in parts, a
/// merge patch, and the size limits.
#[test]
fn storage_commands_reach_only_the_running_plugins_data_within_its_limits() {
    let mut s = Session::default();
    let other = br#"{"kept":true}"#;
    s.doc_mut().plugin_data.insert("other-tool/data.json".into(), other.into());
    s.plugin_state.storage_caller =
        Some(storage::StorageCaller { id: "gears".into(), name: "Gears".into(), version: "1.4.0".into(), data_format: 3 });
    s.execute("storage.set", &json!({"document":{"teeth":24,"module":{"value":2,"unit":"mm"}}})).unwrap();
    s.execute("storage.patch", &json!({"patch":{"teeth":30,"module":{"unit":null},"name":"spur"}})).unwrap();
    let data = s.execute("storage.get", &json!({})).unwrap();
    assert_eq!(data["document"], json!({"teeth":30,"module":{"value":2},"name":"spur"}));
    assert_eq!((data["format"].clone(), data["plugin_format"].clone(), data["read_only"].clone()), (json!(3), json!(3), json!(false)));
    let meta = solidcraft_doc::plugin_data::meta(&s.doc.plugin_data, "gears");
    assert_eq!((meta.name.as_str(), meta.plugin_version.as_str(), meta.format), ("Gears", "1.4.0", 3));
    // A plugin reads only its own data, and never changes another's.
    assert!(s.execute("storage.get", &json!({"plugin":"other-tool"})).unwrap_err().to_string().contains("only its own data"));
    assert_eq!(s.doc.plugin_data["other-tool/data.json"].as_bytes(), other);

    // A file written in parts reads back in parts, as bytes; writing it as a cache file moves it.
    assert_eq!(storage::write_blob(&mut s, "paths/op3.bin", &[1, 2, 3], false, false).unwrap(), 3);
    assert_eq!(storage::write_blob(&mut s, "paths/op3.bin", &[4, 5], false, true).unwrap(), 5);
    let part = storage::read_blob(&s, None, "paths/op3.bin", 3, 10).unwrap();
    assert_eq!(part, storage::BlobBytes { data: vec![4, 5], cache: false, bytes: 5 });
    assert!(storage::read_blob(&s, None, "paths/op3.bin", 99, 10).unwrap().data.is_empty(), "past the end");
    storage::write_blob(&mut s, "paths/op3.bin", &[9], true, false).unwrap();
    let blobs = s.execute("storage.get", &json!({})).unwrap()["blobs"].clone();
    assert_eq!(blobs, json!([{"name":"paths/op3.bin","cache":true,"bytes":1}]));
    assert!(storage::write_blob(&mut s, "../escape", &[], false, false).is_err());
    assert!(storage::read_blob(&s, None, "missing.bin", 0, 10).unwrap_err().to_string().contains("keeps no file named"));
    // The base64 commands are gone: a file's bytes are never text.
    for retired in ["storage.put_blob", "storage.get_blob"] {
        assert!(crate::find_command(retired).is_none(), "{retired}");
    }
    assert_eq!(s.execute("storage.delete_blob", &json!({"name":"paths/op3.bin"})).unwrap()["deleted"], true);
    assert_eq!(s.execute("storage.delete_blob", &json!({"name":"paths/op3.bin"})).unwrap()["deleted"], false);
    // Over the main document's limit, nothing changes.
    let before = s.doc.plugin_data.clone();
    let big = "x".repeat(storage::MAX_DOCUMENT_BYTES);
    assert!(s.execute("storage.set", &json!({"document":big})).unwrap_err().to_string().contains("16 MiB"));
    assert_eq!(s.doc.plugin_data, before);
    // Outside a plugin's run, reads name the plugin and writes are refused.
    s.plugin_state.storage_caller = None;
    assert!(s.execute("storage.get", &json!({})).is_err());
    assert_eq!(s.execute("storage.get", &json!({"plugin":"other-tool"})).unwrap()["document"], json!({"kept":true}));
    assert!(s.execute("storage.patch", &json!({"patch":{}})).is_err());
}

#[test]
fn storage_large_main_document_reads_in_bounded_parts() {
    let mut s = Session::default();
    s.plugin_state.storage_caller = Some(storage::StorageCaller { id: "gears".into(), name: "Gears".into(), version: "1".into(), data_format: 1 });
    assert_eq!(storage::read_document(&s, None, 0, 10).unwrap(), (Vec::new(), 0));
    let first = "x".repeat(600 * 1024);
    // Include multibyte JSON text: parts are bytes, not independently parsed JSON strings.
    let second = "é".repeat(300 * 1024);
    s.execute("storage.patch", &json!({"patch":{"first":first}})).unwrap();
    s.execute("storage.patch", &json!({"patch":{"second":second}})).unwrap();
    let expected = json!({"first":first,"second":second});
    assert!(serde_json::to_vec(&expected).unwrap().len() > 1 << 20);
    let mut joined = Vec::new();
    loop {
        let (part, bytes) = storage::read_document(&s, None, joined.len() as u64, storage::MAX_READ_BYTES).unwrap();
        assert!(!part.is_empty() && part.len() <= storage::MAX_READ_BYTES as usize);
        joined.extend_from_slice(&part);
        if joined.len() as u64 == bytes {
            break;
        }
    }
    assert_eq!(serde_json::from_slice::<Value>(&joined).unwrap(), expected);
    assert_eq!(storage::read_document(&s, None, 0, 5).unwrap().0, joined[..5]);
    assert!(storage::read_document(&s, None, u64::MAX, 5).unwrap().0.is_empty());
    for len in [0, storage::MAX_READ_BYTES + 1] {
        assert!(storage::read_document(&s, None, 0, len).is_err());
    }
    assert!(storage::read_document(&s, Some("other-tool"), 0, 5).is_err());
    // The command takes no offset or length any more: its reply is the data itself.
    assert!(s.execute("storage.get", &json!({"offset":0})).is_err());
    s.plugin_state.storage_caller = None;
    assert!(storage::read_document(&s, None, 0, 5).is_err());
    assert_eq!(storage::read_document(&s, Some("gears"), 0, 5).unwrap().0, joined[..5]);
}

// Fill a quota with one shared chunk, keeping boundary tests small in memory.
fn fill_storage_bytes(s: &mut Session, bytes: u64) {
    let chunk = 1 << 20;
    let shared = solidcraft_doc::blob::Blob::from(vec![0; chunk]);
    for i in 0..bytes / chunk as u64 {
        s.doc_mut().plugin_data.insert(format!("filler/blobs/{i}"), shared.clone());
    }
    let tail = bytes as usize % chunk;
    if tail != 0 {
        s.doc_mut().plugin_data.insert("filler/blobs/tail".into(), vec![0; tail].into());
    }
}

#[test]
fn storage_append_preserves_bytes_when_changing_categories() {
    let mut s = Session::default();
    s.plugin_state.storage_caller = Some(storage::StorageCaller { id: "gears".into(), name: "Gears".into(), version: "1".into(), data_format: 1 });
    storage::write_blob(&mut s, "tool.bin", &[1, 2, 3], true, false).unwrap();
    for (cache, next, expected) in [(false, 4, vec![1, 2, 3, 4]), (true, 5, vec![1, 2, 3, 4, 5])] {
        storage::write_blob(&mut s, "tool.bin", &[next], cache, true).unwrap();
        let read = storage::read_blob(&s, None, "tool.bin", 0, storage::MAX_READ_BYTES).unwrap();
        assert_eq!((read.data, read.cache), (expected, cache));
        assert_eq!(s.doc.plugin_data.len(), 2);
    }
}

#[test]
fn storage_category_replacement_uses_final_file_and_byte_counts() {
    let mut s = Session::default();
    s.plugin_state.storage_caller = Some(storage::StorageCaller { id: "gears".into(), name: "Gears".into(), version: "1".into(), data_format: 1 });
    storage::write_blob(&mut s, "tool.bin", &[1, 2, 3], false, false).unwrap();
    for i in 0..solidcraft_doc::plugin_data::MAX_FILES - 2 {
        s.doc_mut().plugin_data.insert(format!("filler/blobs/{i}"), Default::default());
    }
    storage::write_blob(&mut s, "tool.bin", &[4], true, false).unwrap();
    assert_eq!(s.doc.plugin_data.len(), solidcraft_doc::plugin_data::MAX_FILES);
    assert_eq!(storage::blob(&s.doc, "gears", "cache/tool.bin"), Some(&[4][..]));
    let before = s.doc.plugin_data.clone();
    assert!(storage::write_blob(&mut s, "new.bin", &[], false, false).is_err());
    assert_eq!(s.doc.plugin_data, before);

    s.doc_mut().plugin_data.retain(|key, _| key.starts_with("gears/"));
    let meta_bytes = storage::blob(&s.doc, "gears", "meta.json").unwrap().len() as u64;
    fill_storage_bytes(&mut s, storage::MAX_TOTAL_BYTES - meta_bytes - 1);
    // The final total is exactly the limit even though the destination is new.
    storage::write_blob(&mut s, "tool.bin", &[5], false, false).unwrap();
    let before = s.doc.plugin_data.clone();
    assert!(storage::write_blob(&mut s, "tool.bin", &[6, 7], true, false).is_err());
    assert_eq!(s.doc.plugin_data, before);
    assert_eq!(storage::blob(&s.doc, "gears", "blobs/tool.bin"), Some(&[5][..]));
}

#[test]
fn storage_total_counts_metadata_creation_growth_and_shrinkage_before_mutation() {
    let mut s = Session::default();
    let mut caller = storage::StorageCaller { id: "gears".into(), name: "Gears".into(), version: "1".into(), data_format: 1 };
    fill_storage_bytes(&mut s, storage::MAX_TOTAL_BYTES - 1);
    let before = s.doc.plugin_data.clone();
    assert!(storage::put(&mut s, &caller, "blobs/tool.bin", Some(&[1])).is_err());
    assert_eq!(s.doc.plugin_data, before);

    s.doc_mut().plugin_data.clear();
    storage::put(&mut s, &caller, "blobs/tool.bin", Some(&[1])).unwrap();
    let meta_bytes = storage::blob(&s.doc, "gears", "meta.json").unwrap().len() as u64;
    fill_storage_bytes(&mut s, storage::MAX_TOTAL_BYTES - meta_bytes - 1);
    let before = s.doc.plugin_data.clone();
    caller.name.push('s');
    assert!(storage::put(&mut s, &caller, "blobs/tool.bin", Some(&[1])).is_err());
    assert_eq!(s.doc.plugin_data, before);
    // Even deleting a payload must account for a metadata increase larger than that payload.
    caller.name.push('s');
    assert!(storage::put(&mut s, &caller, "blobs/tool.bin", None).is_err());
    assert_eq!(s.doc.plugin_data, before);
    // A shrinking payload can pay for a growing metadata record.
    caller.name.pop();
    storage::put(&mut s, &caller, "blobs/tool.bin", None).unwrap();
    // A shrinking metadata record can pay for a growing payload.
    caller.name = "Gears".into();
    storage::put(&mut s, &caller, "blobs/tool.bin", Some(&[2])).unwrap();
}

/// The grant store the desktop app, the command line and headless MCP share.
#[cfg(not(target_arch = "wasm32"))]
mod stored_grants {
    use super::*;
    use crate::plugin::grant_store::{self, Synced};

    fn root(name: &str) -> PathBuf {
        let root = solidcraft_io::vfs::temp_dir().join(format!("sc-plugin-grant-store-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }
    fn approved(groups: &[&str]) -> Grants {
        Grants { package_hash: Some("a".repeat(64)), command_groups: groups.iter().map(|g| g.to_string()).collect(), ..Default::default() }
    }

    #[test]
    fn hostile_records_are_ignored_and_grant_nothing() {
        let plugins = root("hostile");
        grant_store::write(&plugins, "good", &approved(&["file"])).unwrap();
        let dir = grant_store::folder(&plugins);
        let record = |grants: Value| serde_json::to_vec(&grants).unwrap();
        for (name, bytes) in [
            ("broken.json", b"{".to_vec()),
            ("unknown.json", record(json!({"command_groups":["file"],"net":true}))),
            ("group.json", record(json!({"command_groups":["everything"]}))),
            ("memory.json", record(json!({"memory_mib":1_000_000}))),
            ("fuel.json", record(json!({"fuel":10_000_000_000_001_u64}))),
            ("zero-fuel.json", record(json!({"fuel":0}))),
            ("hash.json", record(json!({"package_hash":"not a hash"}))),
            ("relative.json", record(json!({"folders":[{"name":"out","folder":"out","read":true,"write":true}]}))),
            ("Bad_Id.json", record(json!({}))),
            ("large.json", vec![b' '; 70 << 10]),
            ("notes.txt", record(json!({}))),
        ] {
            std::fs::write(dir.join(name), bytes).unwrap();
        }
        std::fs::create_dir(dir.join("folder.json")).unwrap();
        assert_eq!(grant_store::read_all(&plugins), BTreeMap::from([("good".to_string(), approved(&["file"]))]));
        assert!(grant_store::write(&plugins, "../evil", &approved(&[])).is_err() && grant_store::delete(&plugins, "../evil").is_err());
        assert!(grant_store::write(&plugins, "bad", &approved(&["everything"])).is_err());
        assert!(!plugins.join("evil.json").exists() && !dir.join("bad.json").exists());
        grant_store::delete(&plugins, "absent").unwrap();
        std::fs::remove_dir_all(plugins).unwrap();
    }

    #[test]
    fn a_store_outside_the_file_scope_is_neither_read_nor_written() {
        let (plugins, elsewhere) = (root("scope"), root("scope-elsewhere"));
        grant_store::write(&plugins, "gears", &approved(&["file"])).unwrap();
        let (mut synced, mut working) = (Synced::default(), BTreeMap::new());
        synced.refresh(&plugins, &mut working);
        solidcraft_io::vfs::scoped(Some(solidcraft_io::vfs::PathScope::new([elsewhere.clone()])), || {
            assert!(grant_store::read_all(&plugins).is_empty());
            assert!(grant_store::write(&plugins, "bolts", &approved(&[])).is_err());
            assert!(grant_store::delete(&plugins, "gears").is_err());
            synced.refresh(&plugins, &mut working);
        });
        assert_eq!(working.keys().collect::<Vec<_>>(), ["gears"], "a store out of reach is no revocation");
        assert_eq!(grant_store::read_all(&plugins).keys().collect::<Vec<_>>(), ["gears"]);
        std::fs::remove_dir_all(plugins).unwrap();
        std::fs::remove_dir_all(elsewhere).unwrap();
    }

    #[test]
    fn each_host_writes_its_own_changes_and_takes_in_the_others() {
        let plugins = root("sync");
        let (mut desktop, mut cli) = (Synced::default(), Synced::default());
        let mut desktop_grants = BTreeMap::from([("gears".to_string(), approved(&["file"]))]);
        // No store yet: the desktop's grants move to it.
        desktop.adopt(&plugins, &mut desktop_grants).unwrap();
        assert_eq!(grant_store::read_all(&plugins), desktop_grants);
        let mut cli_grants = BTreeMap::new();
        cli.refresh(&plugins, &mut cli_grants);
        assert_eq!(cli_grants, desktop_grants);
        // The command line approves another plugin and revokes the desktop's.
        cli_grants.insert("bolts".into(), approved(&["doc"]));
        cli_grants.remove("gears");
        cli.persist(&plugins, &cli_grants).unwrap();
        // The desktop changed nothing of either meanwhile, so it takes both in.
        desktop_grants.insert("nuts".into(), approved(&[]));
        desktop.persist(&plugins, &desktop_grants).unwrap();
        desktop.refresh(&plugins, &mut desktop_grants);
        assert_eq!(desktop_grants.keys().collect::<Vec<_>>(), ["bolts", "nuts"]);
        assert_eq!(grant_store::read_all(&plugins), desktop_grants);
        // Once the store exists it is the whole truth: an old desktop record is not brought back.
        let mut restarted = BTreeMap::from([("gears".to_string(), approved(&["file"]))]);
        Synced::default().adopt(&plugins, &mut restarted).unwrap();
        assert_eq!(restarted, desktop_grants);
        std::fs::remove_dir_all(plugins).unwrap();
    }
}

#[test]
fn annotated_folders_need_bound_ui_consent_or_a_current_read_approval() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-entry-folders-{}", std::process::id()));
    let library = root.join("library");
    let other = root.join("other");
    std::fs::create_dir_all(library.join("parts")).unwrap();
    std::fs::create_dir_all(&other).unwrap();
    let library = std::fs::canonicalize(library).unwrap();
    let other = std::fs::canonicalize(other).unwrap();
    let schema = json!({"type":"object","properties":{
        "use_library":{"type":"boolean"},
        "library":{"type":"string","format":"directory","x-solidcraft-grant":"read",
            "x-solidcraft-visible-when":{"field":"use_library","eq":true}}
    }});
    let manifest = parse_manifest(
        json!({"id":"sample","name":"Sample","version":"1","capabilities":["commands@0.2","folders@0.1"],
        "runtime":{"module":"plugin.wasm","commands":[],"entries":[{"name":"make","input_schema":schema}],
            "permissions":{"files":[{"name":"work","read":true,"write":false}]}}})
        .to_string()
        .as_bytes(),
        "sample",
    )
    .unwrap();
    let package = Package { requested_limits: None, manifest, approval: "reviewed".into(), component: Vec::new() };
    let mut s = Session::default();
    let params = json!({"use_library":true,"library":library});
    assert!(folders::for_entry(&s, &package, "make", &params, None).is_err(), "a field value grants nothing");
    let grant = FileGrant { name: "library".into(), folder: library.clone(), read: true, write: false };
    let consent = folders::DialogFolders {
        plugin: "sample".into(),
        approval: "reviewed".into(),
        entry: "make".into(),
        folders: vec![grant.clone()],
        files: Vec::new(),
    };
    let host = SolidCraftHost {
        messages: Vec::new(),
        usage: None,
        user_data: None,
        session: Session::default(),
        input_folders: vec![InputGrant::Folder(grant.clone())],
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
    };
    assert!(host.authorize_input_file_path(&library.join("parts/part.bin")).is_ok());
    assert!(host.authorize_file_path(&library.join("parts/part.bin"), false).is_err(), "legacy file reads gain nothing");
    assert!(host.authorize_file_path(&library.join("parts/part.bin"), true).is_err(), "no writes are granted");
    assert_eq!(folders::for_entry(&s, &package, "make", &params, Some(&consent)).unwrap(), vec![grant.clone()]);
    for changed in [
        folders::DialogFolders { plugin: "another".into(), ..consent.clone() },
        folders::DialogFolders { approval: "changed".into(), ..consent.clone() },
        folders::DialogFolders { entry: "other".into(), ..consent.clone() },
        folders::DialogFolders { folders: vec![FileGrant { folder: other, ..grant.clone() }], ..consent.clone() },
    ] {
        assert!(folders::for_entry(&s, &package, "make", &params, Some(&changed)).is_err());
    }
    let hidden = craft_plugin::prepare_input(&schema, &json!({"use_library":false,"library":"/unapproved"})).unwrap();
    assert!(folders::for_entry(&s, &package, "make", &hidden, Some(&consent)).unwrap().is_empty());
    assert!(s.plugin_state.grants.is_empty(), "one-run consent never persists");
    let approved = FileGrant { name: "work".into(), ..grant };
    s.plugin_state.grants.insert("sample".into(), Grants { package_hash: Some("reviewed".into()), folders: vec![approved], ..Default::default() });
    let child = json!({"use_library":true,"library":library.join("parts")});
    assert_eq!(folders::for_entry(&s, &package, "make", &child, None).unwrap()[0].folder, library.join("parts"));
    s.plugin_state.grants.get_mut("sample").unwrap().folders[0].read = false;
    assert!(folders::for_entry(&s, &package, "make", &params, None).is_err(), "write approval cannot imply read");
    s.plugin_state.grants.get_mut("sample").unwrap().folders[0].read = true;
    s.plugin_state.grants.get_mut("sample").unwrap().package_hash = Some("stale".into());
    assert!(folders::for_entry(&s, &package, "make", &params, None).is_err());
    for path in [Path::new("relative"), Path::new("/missing-folder-for-plugin-test")] {
        assert!(folders::directory(path).is_err());
    }
    let scoped = solidcraft_io::vfs::PathScope::new([root.join("other")]);
    solidcraft_io::vfs::scoped(Some(scoped), || assert!(folders::for_entry(&s, &package, "make", &params, Some(&consent)).is_err()));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_panel_file_control_grants_its_one_chosen_file_with_bound_ui_consent_or_a_read_approval_of_its_folder() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-panel-file-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("meshes")).unwrap();
    std::fs::write(root.join("meshes/part.stl"), b"solid part").unwrap();
    std::fs::write(root.join("meshes/notes.txt"), b"other").unwrap();
    let meshes = std::fs::canonicalize(root.join("meshes")).unwrap();
    let part = meshes.join("part.stl");
    let notes = meshes.join("notes.txt");
    let package = |tree: Value| {
        let manifest = parse_manifest(
            json!({"id":"sample","name":"Sample","version":"1","capabilities":["commands@0.2","folders@0.1","ui@0.1"],
            "runtime":{"module":"plugin.wasm","commands":[],"entries":[{"name":"make","input_schema":{"type":"object"}},{"name":"other","input_schema":{"type":"object"}}],
                "permissions":{"files":[{"name":"work","read":true,"write":false}]},
                "ui":{"ui_version":3,"panels":[{"id":"tools","title":"Tools","zones":["right"],
                    "layout":{"root":0,"nodes":[{"widget":{"controls":{"root":tree}}}]}}],"workspaces":[]}}})
            .to_string()
            .as_bytes(),
            "sample",
        )
        .unwrap();
        Package { requested_limits: None, manifest, approval: "reviewed".into(), component: Vec::new() }
    };
    let control = json!({"control":"file","id":"mesh","label":"Mesh","extensions":"stl","grant":"read","on_change":"make"});
    let granted = package(control.clone());
    let event = |path: &Path| ui::UiEvent {
        panel: "tools".into(),
        event: ui::EventKind::Change,
        path: "mesh".into(),
        row: None,
        value: Some(ui::UiValue::Text(path.to_string_lossy().into())),
    };
    let mut s = Session::default();
    let chosen = event(&part);
    let refused = folders::for_panel_event(&s, &granted, "make", Some(&chosen), None).unwrap_err();
    assert!(refused.to_string().contains("the option mesh needs read approval for its folder"), "{refused}");
    let grant = FileGrant { name: "mesh".into(), folder: part.clone(), read: true, write: false };
    let consent = folders::DialogFolders {
        plugin: "sample".into(),
        approval: "reviewed".into(),
        entry: "make".into(),
        folders: Vec::new(),
        files: vec![grant.clone()],
    };
    assert_eq!(folders::for_panel_event(&s, &granted, "make", Some(&chosen), Some(&consent)).unwrap(), vec![grant.clone()]);
    // The extensions only filter the file dialog: a chosen file of another kind is the one granted.
    let other = FileGrant { folder: notes.clone(), ..grant.clone() };
    let other_consent = folders::DialogFolders { files: vec![other.clone()], ..consent.clone() };
    assert_eq!(folders::for_panel_event(&s, &granted, "make", Some(&event(&notes)), Some(&other_consent)).unwrap(), vec![other]);
    // Consent for one file is not consent for its neighbour, its folder, another run or plugin, or
    // a folder field of the same name.
    for changed in [
        folders::DialogFolders { files: vec![FileGrant { folder: meshes.clone(), ..grant.clone() }], ..consent.clone() },
        folders::DialogFolders { plugin: "another".into(), ..consent.clone() },
        folders::DialogFolders { approval: "changed".into(), ..consent.clone() },
        folders::DialogFolders { entry: "other".into(), ..consent.clone() },
        folders::DialogFolders { folders: vec![grant.clone()], files: Vec::new(), ..consent.clone() },
    ] {
        assert!(folders::for_panel_event(&s, &granted, "make", Some(&chosen), Some(&changed)).is_err(), "{changed:?}");
    }
    assert!(folders::for_panel_event(&s, &granted, "make", Some(&event(&notes)), Some(&consent)).is_err());
    // A file control takes a file.
    let error = folders::for_panel_event(&s, &granted, "make", Some(&event(&meshes)), Some(&consent)).unwrap_err();
    assert!(error.to_string().contains("not a file"), "{error}");
    // Only a declared `file` control asking for the grant, on the entry its change runs, grants;
    // everything else about the event grants nothing and is left to the entry.
    let none = |package: &Package, entry: &str, event: &ui::UiEvent| {
        assert_eq!(folders::for_panel_event(&s, package, entry, Some(event), Some(&consent)).unwrap(), Vec::new(), "{event:?}");
    };
    none(&package(json!({"control":"file","id":"mesh","label":"Mesh","on_change":"make"})), "make", &chosen);
    none(&package(json!({"control":"file","id":"mesh","label":"Mesh","grant":"none","on_change":"make"})), "make", &chosen);
    none(&package(json!({"control":"file","id":"mesh","label":"Mesh","grant":"read","on_change":"other"})), "make", &chosen);
    none(&package(json!({"control":"checkbox","id":"mesh","label":"Mesh","on_change":"make"})), "make", &chosen);
    none(&granted, "other", &chosen);
    none(&granted, "make", &ui::UiEvent { path: "elsewhere".into(), ..chosen.clone() });
    none(&granted, "make", &ui::UiEvent { panel: "other".into(), ..chosen.clone() });
    none(&granted, "make", &ui::UiEvent { event: ui::EventKind::Press, ..chosen.clone() });
    none(&granted, "make", &ui::UiEvent { value: Some(ui::UiValue::Text(String::new())), ..chosen.clone() });
    none(&granted, "make", &ui::UiEvent { value: Some(ui::UiValue::Number(1.0)), ..chosen.clone() });
    none(&granted, "make", &ui::UiEvent { value: None, ..chosen.clone() });
    assert_eq!(folders::for_panel_event(&s, &granted, "make", None, Some(&consent)).unwrap(), Vec::new());
    for path in [Path::new("relative.stl"), Path::new("/missing-file-for-plugin-test.stl")] {
        assert!(folders::chosen(path, folders::Chosen::File).is_err(), "{}", path.display());
    }
    assert!(folders::chosen(&part, folders::Chosen::Folder).is_err());
    assert!(folders::check_chosen_path(Path::new("relative.stl"), folders::Chosen::File).unwrap_err().to_string().contains("file path"));
    // The runtime asks again for each path it opens: only the chosen file is covered, and it is
    // handed over as a file, not a folder.
    let host = SolidCraftHost {
        messages: Vec::new(),
        usage: None,
        user_data: None,
        session: Session::default(),
        input_folders: vec![InputGrant::File(grant.clone())],
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::new(),
        file_folders: Vec::new(),
        file_read_folders: Vec::new(),
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
    };
    assert_eq!(host.granted_input_files(), vec![grant.clone()]);
    assert!(host.granted_input_folders().is_empty());
    assert!(host.authorize_input_file_path(&part).is_ok());
    assert!(host.authorize_input_file_path(&notes).is_err(), "a neighbour is not covered");
    assert!(host.authorize_file_path(&part, false).is_err(), "legacy file reads gain nothing");
    assert!(s.plugin_state.grants.is_empty(), "one-run consent never persists");
    // Scripts and agents: a read approval of the file's folder covers it, and nothing else does.
    let approved = FileGrant { name: "work".into(), folder: meshes.clone(), read: true, write: false };
    s.plugin_state.grants.insert("sample".into(), Grants { package_hash: Some("reviewed".into()), folders: vec![approved], ..Default::default() });
    assert_eq!(folders::for_panel_event(&s, &granted, "make", Some(&chosen), None).unwrap(), vec![grant]);
    s.plugin_state.grants.get_mut("sample").unwrap().folders[0].read = false;
    assert!(folders::for_panel_event(&s, &granted, "make", Some(&chosen), None).is_err(), "write approval cannot imply read");
    let scoped = solidcraft_io::vfs::PathScope::new([root.join("elsewhere")]);
    solidcraft_io::vfs::scoped(Some(scoped), || assert!(folders::for_panel_event(&s, &granted, "make", Some(&chosen), Some(&consent)).is_err()));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn the_host_hands_a_chosen_file_to_the_plugin_as_a_file_and_an_input_folder_as_a_folder() {
    let grant = |name: &str| FileGrant { name: name.into(), folder: std::path::PathBuf::from(name), read: true, write: false };
    let host = SolidCraftHost {
        user_data: None,
        session: Session::default(),
        input_folders: vec![InputGrant::Folder(grant("work")), InputGrant::File(grant("mesh"))],
        transaction: None,
        sketch_exits: vec![],
        view: None,
        groups: BTreeSet::new(),
        file_folders: vec![],
        file_read_folders: vec![],
        evaluation: None,
        forms: vec![],
        form_source: None,
        messages: vec![],
        usage: None,
    };
    let names = |grants: Vec<FileGrant>| grants.into_iter().map(|g| g.name).collect::<Vec<_>>();
    // The runtime opens a file grant's parent folder for that one file only; a folder handed over
    // as a file would open its parent instead.
    assert_eq!(names(host.granted_input_folders()), ["work"]);
    assert_eq!(names(host.granted_input_files()), ["mesh"]);
}

#[test]
fn a_settings_batch_conflict_publishes_none_of_its_records() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-settings-batch-{}", std::process::id()));
    // An earlier failed or interrupted run may have left records that would become the base.
    let _ = std::fs::remove_dir_all(&root);
    let mut state = AppState::default();
    for id in ["first", "last"] {
        let mut data = user_storage::Pending::load(&root, id).unwrap();
        data.set("candidate", &json!(true)).unwrap();
        state.user.pending_user_settings.insert(id.into(), (root.clone(), data));
    }
    user_storage::save(&root, "last", &BTreeMap::from([("external".into(), json!(true))])).unwrap();
    assert!(matches!(state.publish_user_settings(), Err(HostError::UserStorageConflict { .. })));
    assert!(user_storage::load(&root, "first").unwrap().is_empty());
    assert_eq!(user_storage::load(&root, "last").unwrap(), BTreeMap::from([("external".into(), json!(true))]));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_failed_settings_save_in_a_batch_restores_the_records_already_replaced() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-settings-batch-io-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let before = BTreeMap::from([("keep".into(), json!(1))]);
    user_storage::save(&root, "first", &before).unwrap();
    let mut state = AppState::default();
    for id in ["first", "last"] {
        let mut data = user_storage::Pending::load(&root, id).unwrap();
        data.set("candidate", &json!(true)).unwrap();
        state.user.pending_user_settings.insert(id.into(), (root.clone(), data));
    }
    // "first" saves, then the save of "last" fails.
    user_storage::fail_batch_save_at(Some(1));
    assert!(state.publish_user_settings().is_err());
    user_storage::fail_batch_save_at(None);
    assert_eq!(user_storage::load(&root, "first").unwrap(), before, "the first record is put back");
    assert!(user_storage::load(&root, "last").unwrap().is_empty());
    // The same pending batch can be retried and now publishes both.
    state.publish_user_settings().unwrap();
    assert_eq!(user_storage::load(&root, "first").unwrap()["candidate"], json!(true));
    assert_eq!(user_storage::load(&root, "last").unwrap()["candidate"], json!(true));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn user_settings_are_published_only_after_the_files_and_a_failed_publication_leaves_them() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-settings-after-files-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut host = user_storage_host(&root, "gears");
    host.begin_transaction().unwrap();
    host.user_storage_set("hinge", &json!(1)).unwrap();
    host.commit_transaction().unwrap();
    assert!(user_storage::load(&root, "gears").unwrap().is_empty(), "committing the run does not yet publish settings");
    // The file publication fails: the caller rolls back instead of publishing.
    host.rollback_transaction().unwrap();
    host.publish_committed().unwrap();
    assert!(user_storage::load(&root, "gears").unwrap().is_empty(), "a failed publication leaves the stored setting unchanged");
    host.begin_transaction().unwrap();
    host.user_storage_set("hinge", &json!(1)).unwrap();
    host.commit_transaction().unwrap();
    host.publish_committed().unwrap();
    assert_eq!(user_storage::load(&root, "gears").unwrap()["hinge"], json!(1));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn settings_staged_by_a_nested_import_survive_the_outer_commit() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-settings-nested-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut host = user_storage_host(&root, "gears");
    host.session.plugin_state.user.defer_user_settings = true;
    host.begin_transaction().unwrap();
    host.user_storage_set("outer", &json!(1)).unwrap();
    // A `doc.open` through an importer with user-storage stages its settings in the transaction.
    let transaction = host.transaction.as_mut().unwrap();
    for (id, key) in [("nested", "inner"), ("gears", "inner")] {
        let mut data = user_storage::Pending::load(&root, id).unwrap();
        data.set(key, &json!(2)).unwrap();
        transaction.plugin_state.user.pending_user_settings.insert(id.into(), (root.clone(), data));
    }
    host.commit_transaction().unwrap();
    assert!(user_storage::load(&root, "nested").unwrap().is_empty(), "deferred until the outer run is accepted");
    host.session.plugin_state.publish_user_settings().unwrap();
    assert_eq!(user_storage::load(&root, "nested").unwrap(), BTreeMap::from([("inner".into(), json!(2))]));
    // An id staged by both: the later, inner stage wins.
    assert_eq!(user_storage::load(&root, "gears").unwrap(), BTreeMap::from([("inner".into(), json!(2))]));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_clean_nested_settings_read_does_not_replace_the_outer_write() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-settings-nested-read-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut host = user_storage_host(&root, "gears");
    host.session.plugin_state.user.defer_user_settings = true;
    host.begin_transaction().unwrap();
    host.user_storage_set("outer", &json!(1)).unwrap();
    // The nested entry only read the record: its staged copy is clean.
    let clean = user_storage::Pending::load(&root, "gears").unwrap();
    host.transaction.as_mut().unwrap().plugin_state.user.pending_user_settings.insert("gears".into(), (root.clone(), clean));
    host.commit_transaction().unwrap();
    host.session.plugin_state.publish_user_settings().unwrap();
    assert_eq!(user_storage::load(&root, "gears").unwrap(), BTreeMap::from([("outer".into(), json!(1))]));
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_failed_batch_save_restores_a_formatted_record_so_the_batch_can_retry() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-settings-formatted-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    user_storage::save(&root, "first", &BTreeMap::from([("keep".into(), json!(1))])).unwrap();
    let record = root.join("plugin-user-data").join("first.json");
    let formatted = b"{\n  \"keep\": 1\n}\n".to_vec();
    std::fs::write(&record, &formatted).unwrap();
    let mut state = AppState::default();
    for id in ["first", "last"] {
        let mut data = user_storage::Pending::load(&root, id).unwrap();
        data.set("candidate", &json!(true)).unwrap();
        state.user.pending_user_settings.insert(id.into(), (root.clone(), data));
    }
    user_storage::fail_batch_save_at(Some(1));
    assert!(state.publish_user_settings().is_err());
    user_storage::fail_batch_save_at(None);
    assert_eq!(std::fs::read(&record).unwrap(), formatted, "the original bytes are put back");
    state.publish_user_settings().unwrap();
    assert_eq!(user_storage::load(&root, "first").unwrap()["candidate"], json!(true));
    std::fs::remove_dir_all(root).unwrap();
}

/// The shader examples in docs/plugin-examples parse and compile. The test lives here, not in
/// craft-plugin, because a shared crate's tests may not read files outside the crate.
#[test]
fn the_documented_shader_examples_compile() {
    for (folder, manifest_text, source) in [
        ("dusk", crate::PLUGIN_DUSK_MANIFEST, include_str!("../../../../docs/plugin-examples/dusk/dusk.wgsl")),
        ("panorama", crate::PLUGIN_PANORAMA_MANIFEST, include_str!("../../../../docs/plugin-examples/panorama/panorama.wgsl")),
        (
            "trails",
            include_str!("../../../../docs/plugin-examples/trails/plugin.json"),
            include_str!("../../../../docs/plugin-examples/trails/trails.wgsl"),
        ),
    ] {
        let manifest = craft_plugin::parse_manifest(manifest_text.as_bytes(), folder).unwrap();
        craft_plugin::shader::compile(&manifest.shaders[0], source).unwrap_or_else(|e| panic!("{folder}: {e}"));
    }
}

/// The tint example in docs/plugin-examples/accent-sweep parses with its two settings and compiles.
#[test]
fn the_documented_tint_example_compiles() {
    let manifest =
        craft_plugin::parse_manifest(include_str!("../../../../docs/plugin-examples/accent-sweep/plugin.json").as_bytes(), "accent-sweep").unwrap();
    assert_eq!(manifest.shaders[0].settings.len(), 2);
    craft_plugin::shader::compile(&manifest.shaders[0], include_str!("../../../../docs/plugin-examples/accent-sweep/accent-sweep.wgsl")).unwrap();
}

/// Shader plugins written before pictures could be chosen parse, validate and serialize as they
/// did: no `choose`, the shipped `file` kept, nothing new in the manifest's JSON.
#[test]
fn legacy_shader_manifests_without_a_chosen_texture_are_unchanged() {
    for (folder, text) in [("dusk", crate::PLUGIN_DUSK_MANIFEST), ("panorama", crate::PLUGIN_PANORAMA_MANIFEST)] {
        let plugin = craft_plugin::parse_manifest(text.as_bytes(), folder).unwrap();
        craft_plugin::shader::validate(&plugin.shaders).unwrap();
        let original: serde_json::Value = serde_json::from_str(text).unwrap();
        let again = serde_json::to_value(&plugin).unwrap();
        for (got, want) in again["shaders"].as_array().unwrap().iter().zip(original["shaders"].as_array().unwrap()) {
            assert_eq!(got.get("textures"), want.get("textures"), "{folder}");
        }
        for texture in plugin.shaders.iter().flat_map(|shader| &shader.textures) {
            assert!(texture.choose.is_none() && texture.file.is_some(), "{folder}");
        }
    }
}

/// A plugin written before `state` existed (the dusk example): no `state` key, so it parses,
/// validates, serialises without one, and compiles to a module that declares none of the state
/// bindings.
#[test]
fn a_plugin_without_a_state_grid_is_unchanged() {
    let manifest_text = crate::PLUGIN_DUSK_MANIFEST;
    let manifest = craft_plugin::parse_manifest(manifest_text.as_bytes(), "dusk").unwrap();
    let shader = &manifest.shaders[0];
    assert_eq!(shader.state, None);
    assert!(shader.animated);
    assert!(!serde_json::to_string(shader).unwrap().contains("state"));
    craft_plugin::shader::validate(&manifest.shaders).unwrap();
    let compiled = craft_plugin::shader::compile(shader, include_str!("../../../../docs/plugin-examples/dusk/dusk.wgsl")).unwrap();
    assert!(!compiled.wgsl.contains("sc_state"), "{}", compiled.wgsl);
    assert!(!compiled.wgsl.contains("@binding(7)") && !compiled.wgsl.contains("@binding(8)"), "{}", compiled.wgsl);
}

#[test]
fn a_body_a_plugin_run_hides_stays_hidden_beside_one_hidden_meanwhile() {
    // #22153: the run's hide was lost when the window accepted the run.
    let mut live = Session::default();
    for name in ["Master", "Cabinet", "Door"] {
        live.execute("solid.box", &json!({"length": 1, "width": 1, "height": 1, "body_name": name})).unwrap();
    }
    live.execute("browser.visibility", &json!({"items": ["Door"], "visible": false})).unwrap();
    let command = crate::cmd::CommandSpec::new("plugin.run", "Run Plugin", |session, _| {
        let mut host = SolidCraftHost { session: session.scratch(), ..panel_host() };
        host.begin_transaction().unwrap();
        host.run_command("browser.visibility", &json!({"items": ["Master"], "visible": false})).unwrap();
        host.run_command("browser.visibility", &json!({"items": ["Door"], "visible": true})).unwrap();
        host.commit_transaction().unwrap();
        assert!(changed_by(session, &host.session), "a run that only hides is accepted");
        session.accept_computed(host.session)?;
        Ok(json!({}))
    })
    .icon("play");
    // The window runs the plugin on a copy; the user hides Cabinet before it is accepted.
    let mut computed = live.scratch();
    computed.execute_spec(&command, &json!({})).unwrap();
    live.execute("browser.visibility", &json!({"items": ["Cabinet"], "visible": false})).unwrap();
    live.accept_computed(computed).unwrap();
    let shown = |s: &Session| ["Master", "Cabinet", "Door"].map(|name| s.body_visible(name));
    assert_eq!(shown(&live), [false, false, true], "the run's hide and show, and the hide made meanwhile");
    live.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(shown(&live), [true, false, false], "undo takes back the run and keeps the hide made meanwhile");
    live.execute("edit.redo", &json!({})).unwrap();
    assert_eq!(shown(&live), [false, false, true]);
}

#[test]
fn precompile_refuses_unknown_plugin() {
    let mut s = Session::default();
    let error = s.execute("plugin.precompile", &json!({"plugin":"missing-precompile-plugin"})).unwrap_err();
    #[cfg(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64")))]
    assert!(error.to_string().contains("unknown installed plugin") || error.to_string().contains("no plugins folder"), "{error}");
    #[cfg(not(all(feature = "plugins", any(target_arch = "x86_64", target_arch = "aarch64"))))]
    assert!(error.to_string().contains("requires the plugins feature"), "{error}");
}

#[test]
fn listener_panel_authority_refuses_other_panels_and_design_edits() {
    let mut host = panel_host();
    host.session.plugin_state.listener_design = Some(Some(host.session.design_token()));
    host.session.plugin_state.on_show_panel = Some("jobs".into());
    let package = host.session.plugin_state.panels.get_mut("sample").unwrap();
    let mut other = package.declarations.panels[0].clone();
    other.id = "other".into();
    package.declarations.panels.push(other);
    package.data.insert("other".into(), ui::PanelData::default());
    let before = host.session.doc.to_json();
    host.begin_transaction().unwrap();
    assert!(host.ui_set_data("other", &[ui::Datum { path: "/value".into(), value: ui::UiValue::Flag(true) }]).is_err());
    assert!(host.ui_set_data("another-plugins-panel", &[ui::Datum { path: "/value".into(), value: ui::UiValue::Flag(true) }]).is_err());
    host.ui_set_data("jobs", &[ui::Datum { path: "/value".into(), value: ui::UiValue::Flag(true) }]).unwrap();
    assert!(host.run_command("solid.box", &json!({"length":1,"width":1,"height":1})).is_err());
    assert!(host.ui_clear_data("jobs").is_err());
    assert!(host.ui_show_panel("jobs", false).is_err());
    host.rollback_transaction().unwrap();
    assert_eq!(host.session.doc.to_json(), before);
    host.session.merge_plugin_panel_data();
    assert!(host.session.plugin_panels()[0].data.get("/value").is_none());
}

#[test]
fn panel_retained_data_limit_includes_pending_updates_across_plugins() {
    let mut session = panel_host().session;
    let package = session.plugin_state.panels["sample"].clone();
    for index in 0..18 {
        let id = format!("panel{index}");
        session.plugin_state.panels.insert(id.clone(), package.clone());
        session.plugin_state.ui_caller = Some(id.clone());
        let before = session.plugin_state.panels.clone();
        let result =
            panels::set_data(Some(&mut session), "jobs", &[ui::Datum { path: "/payload".into(), value: ui::UiValue::Text("x".repeat(950_000)) }]);
        if index == 17 {
            assert!(matches!(result, Err(HostError::LimitExceeded { .. })));
            assert_eq!(session.plugin_state.panels, before, "oversized pending data is never retained");
        } else {
            result.unwrap();
        }
    }
}

#[test]
fn importer_folder_answers_persist_only_always() {
    use super::import_consent::{Answer, Prompt};
    for answer in [Answer::Once, Answer::Always, Answer::Cancel] {
        let root = std::env::temp_dir().join(format!("sc-import-consent-{}-{answer:?}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let grants = Grants { input_folder: true, package_hash: Some("a".repeat(64)), ..Default::default() };
        let installed = Grants { input_folder: false, ..grants.clone() };
        super::grant_store::write(&root, "sample", &installed).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let prompt = Prompt::new(tx).for_import("Importer".into(), root.display().to_string(), root.clone(), "sample".into(), grants.clone());
        let worker = std::thread::spawn(move || {
            let first = prompt.ask().unwrap();
            assert_eq!(prompt.ask().unwrap(), first, "one question per open, including Cancel");
            first
        });
        rx.recv().unwrap().reply.send(answer).unwrap();
        assert_eq!(worker.join().unwrap(), answer != Answer::Cancel);
        assert!(rx.try_recv().is_err());
        let stored = super::grant_store::read_all(&root);
        if answer == Answer::Always {
            assert_eq!(stored.get("sample"), Some(&grants));
        } else {
            assert_eq!(stored.get("sample"), Some(&installed));
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn importer_always_uses_current_permissions_after_the_question() {
    use super::import_consent::{Answer, Prompt};
    for change in ["revoke", "remove", "edit"] {
        let root = std::env::temp_dir().join(format!("sc-import-current-{}-{change}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let installed = Grants { package_hash: Some("a".repeat(64)), fuel: Some(100), ..Default::default() };
        super::grant_store::write(&root, "sample", &installed).unwrap();
        let proposed = Grants { input_folder: true, ..installed.clone() };
        let (tx, rx) = std::sync::mpsc::channel();
        let prompt = Prompt::new(tx).for_import("Importer".into(), root.display().to_string(), root.clone(), "sample".into(), proposed);
        let worker = std::thread::spawn(move || prompt.ask());
        let question = rx.recv().unwrap();
        let mut current = installed.clone();
        current.fuel = None;
        if change == "revoke" {
            current.package_hash = None;
        }
        if change == "remove" {
            super::grant_store::delete(&root, "sample").unwrap();
        } else {
            super::grant_store::write(&root, "sample", &current).unwrap();
        }
        question.reply.send(Answer::Always).unwrap();
        let result = worker.join().unwrap();
        let stored = super::grant_store::read_all(&root);
        if change == "edit" {
            assert!(result.unwrap());
            current.input_folder = true;
            assert_eq!(stored.get("sample"), Some(&current), "only the folder approval is added");
        } else {
            assert!(result.unwrap_err().to_string().contains("permissions changed while you were answering"));
            if change == "remove" {
                assert!(stored.is_empty());
            } else {
                assert_eq!(stored.get("sample"), Some(&current), "revocation stays revoked");
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }
}

/// A linked design a plugin inserts is remembered with the folders that plugin could read, so the
/// app's later reads of that link stay within them.
#[test]
fn a_design_a_plugin_links_keeps_the_plugins_folders_for_later_reads() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-plugin-link-scope-{}", std::process::id()));
    let library = root.join("library");
    std::fs::create_dir_all(&library).unwrap();
    let part = library.join("bracket.solidcraft");
    let mut source = Session::default();
    source.execute("solid.box", &json!({"length":10,"width":20,"height":5})).unwrap();
    source.execute("file.save", &json!({"path":part})).unwrap();
    let mut host = SolidCraftHost {
        messages: Vec::new(),
        usage: None,
        user_data: None,
        session: Session::default(),
        input_folders: Vec::new(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::from(["file".into()]),
        file_folders: vec![library.clone()],
        file_read_folders: vec![library.clone()],
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
    };
    host.begin_transaction().unwrap();
    let inserted = host.run_command("component.insert_design", &json!({"path":part})).unwrap();
    host.commit_transaction().unwrap();
    let component = inserted["component"].as_u64().unwrap();
    let link = host.session.doc.links[&component].path.clone();
    let scope = link_read_scope(&link).expect("the link keeps the plugin's folders");
    assert!(scope.check(&part.to_string_lossy()).is_ok());
    assert!(scope.check(&root.to_string_lossy()).is_err(), "nothing outside the plugin's folders");
    std::fs::remove_dir_all(root).unwrap();
}

/// The links of a design a plugin opens are remembered with that plugin's folders as well, so a
/// design a plugin puts in the tab does not read its links later outside them.
#[test]
fn the_links_of_a_design_a_plugin_opens_keep_the_plugins_folders() {
    let root = solidcraft_io::vfs::temp_dir().join(format!("sc-plugin-open-link-scope-{}", std::process::id()));
    let library = root.join("library");
    std::fs::create_dir_all(&library).unwrap();
    let part = library.join("plate.solidcraft");
    let mut source = Session::default();
    source.execute("solid.box", &json!({"length":10,"width":20,"height":5})).unwrap();
    source.execute("file.save", &json!({"path":part})).unwrap();
    let assembly = library.join("assembly.solidcraft");
    let mut source = Session::default();
    source.execute("component.insert_design", &json!({"path":part})).unwrap();
    source.execute("file.save", &json!({"path":assembly})).unwrap();
    let mut host = SolidCraftHost {
        messages: Vec::new(),
        usage: None,
        user_data: None,
        session: Session::default(),
        input_folders: Vec::new(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::from(["doc".into(), "file".into()]),
        file_folders: vec![library.clone()],
        file_read_folders: vec![library.clone()],
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
    };
    host.begin_transaction().unwrap();
    host.run_command("doc.open", &json!({"path":assembly})).unwrap();
    host.commit_transaction().unwrap();
    let link = host.session.doc.links.values().next().expect("the opened design links the plate").path.clone();
    let scope = link_read_scope(&link).expect("the link keeps the plugin's folders");
    assert!(scope.check(&part.to_string_lossy()).is_ok());
    assert!(scope.check(&root.to_string_lossy()).is_err(), "nothing outside the plugin's folders");
    std::fs::remove_dir_all(root).unwrap();
}

/// A live screen's face is kept by its persistent name: it survives an upstream edit and a save,
/// reports itself lost when its face goes, and clears.
#[test]
fn a_plugin_screen_face_follows_edits_reports_when_gone_and_clears() {
    let mut s = Session::default();
    let reply = s.execute("solid.box", &json!({"length":40,"width":20,"height":30,"corner":[0,0,0],"body_name":"Cabinet"})).unwrap();
    let feature = reply["feature"].as_u64().unwrap();
    // The face looking down -Y: the front of the cabinet.
    let marked = s.execute("plugin.screen", &json!({"plugin":"arcade","body":"Cabinet","point":[20, 0, 15]})).unwrap();
    assert_eq!(marked["body"], json!("Cabinet"));
    let face = marked["face"].as_str().unwrap().to_string();
    let status = |s: &mut Session| s.execute("plugin.screens", &json!({})).unwrap()["screens"][0].clone();
    assert_eq!(status(&mut s)["status"], json!("set"));

    s.execute("timeline.edit", &json!({"feature": feature, "set": {"length": "60"}})).unwrap();
    let after = status(&mut s);
    assert_eq!((after["status"].clone(), after["face"].clone()), (json!("set"), json!(face)), "a wider cabinet keeps its screen");
    let world = s.world_state().unwrap();
    let screen = s.doc.plugin_screen(&world, "arcade").unwrap().unwrap();
    let plane = screen.body.body.planar_face(screen.face).unwrap();
    use solidcraft_geom::prelude::*;
    assert!(plane.normal().y < -0.99, "still the front face");

    let saved = serde_json::to_value(&s.doc).unwrap();
    let reopened: solidcraft_doc::Document = serde_json::from_value(saved).unwrap();
    assert_eq!(reopened.plugin_screens, s.doc.plugin_screens, "the screen is saved with the design");

    s.execute("timeline.delete", &json!({"feature": feature.to_string()})).unwrap();
    assert_eq!(status(&mut s)["status"], json!("lost"));

    s.execute("plugin.screen", &json!({"plugin":"arcade"})).unwrap();
    assert!(s.doc.plugin_screens.is_empty());
    assert!(s.execute("plugin.screen", &json!({"plugin":"Arcade!","body":"Cabinet","point":[0,0,0]})).is_err());
    assert!(s.execute("plugin.screen", &json!({"plugin":"arcade","body":"Cabinet"})).is_err(), "a body needs a point");

    let run = s.execute("plugin.screen_run", &json!({"plugin":"arcade","action":"play"})).unwrap();
    assert_eq!((run["plugin"].clone(), run["action"].clone()), (json!("arcade"), json!("play")), "the app carries out the checked request");
    assert!(s.execute("plugin.screen_run", &json!({"plugin":"arcade","action":"rewind"})).is_err());
    assert!(s.execute("plugin.screen_run", &json!({"plugin":"Arcade!","action":"stop"})).is_err());
}

/// Plugins (including workspace hooks) may not browse directories with `file.list` or ask any
/// command to create missing parent folders via `create_folders: true`, regardless of grants.
#[test]
fn file_list_and_create_folders_are_refused_for_plugins() {
    let root_dir = tempfile::tempdir().unwrap();
    let data = root_dir.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let existing = data.join("Part.sc");
    let mut source = Session::default();
    source.execute("solid.box", &json!({"length": 10, "width": 10, "height": 5})).unwrap();
    source.execute("file.save_as", &json!({"path": existing})).unwrap();
    assert!(existing.is_file());

    let mut host = SolidCraftHost {
        messages: Vec::new(),
        usage: None,
        user_data: None,
        session: Session::default(),
        input_folders: Vec::new(),
        transaction: None,
        sketch_exits: Vec::new(),
        view: None,
        groups: BTreeSet::from(["file".into(), "doc".into()]),
        file_folders: vec![data.clone()],
        file_read_folders: vec![data.clone()],
        evaluation: None,
        forms: Vec::new(),
        form_source: None,
    };

    host.begin_transaction().unwrap();
    for list_id in ["file.list", "File.List"] {
        let err = host.run_command(list_id, &json!({"path": data})).unwrap_err();
        assert!(matches!(err, HostError::PermissionDenied { .. }), "{list_id}: {err:?}");
    }

    let missing_dir = data.join("nested").join("deep");
    let missing_file = missing_dir.join("Out.sc");
    for (cmd, params) in [
        ("file.save", json!({"path": missing_file, "create_folders": true})),
        ("file.save_as", json!({"path": missing_file, "create_folders": true})),
        ("file.copy", json!({"path": existing, "destination": missing_file, "create_folders": true})),
        ("file.move", json!({"path": existing, "destination": missing_file, "create_folders": true})),
    ] {
        let err = host.run_command(cmd, &params).unwrap_err();
        assert!(matches!(err, HostError::PermissionDenied { .. }), "{cmd} with create_folders: true must be refused: {err:?}");
        assert!(!data.join("nested").exists(), "{cmd} must not create any directory when refused");
    }

    // Even inside a workspace hook, both remain refused.
    host.session.plugin_state.workspace_hook = true;
    assert!(matches!(host.run_command("file.list", &json!({"path": data})), Err(HostError::PermissionDenied { .. })));
    assert!(matches!(
        host.run_command("file.save_as", &json!({"path": missing_file, "create_folders": true})),
        Err(HostError::PermissionDenied { .. })
    ));
    host.session.plugin_state.workspace_hook = false;

    // Without `create_folders: true`, normal granted saves inside the existing folder still work.
    let sibling = data.join("Saved.sc");
    host.run_command("file.save_as", &json!({"path": sibling})).unwrap();
    assert!(sibling.is_file());
    host.commit_transaction().unwrap();
}

/// A live screen follows its body through a rename: the screen is still set, on the renamed body,
/// and a body later given the old name is not drawn on in its place.
#[test]
fn a_plugin_screen_follows_its_body_through_a_rename() {
    let mut s = Session::default();
    s.execute("solid.box", &json!({"length":40,"width":20,"height":30,"corner":[0,0,0],"body_name":"Cabinet"})).unwrap();
    s.execute("plugin.screen", &json!({"plugin":"arcade","body":"Cabinet","point":[20, 0, 15]})).unwrap();
    s.execute("body.rename", &json!({"body":"Cabinet","name":"Case"})).unwrap();
    let screen = s.execute("plugin.screens", &json!({})).unwrap()["screens"][0].clone();
    assert_eq!((screen["body"].clone(), screen["status"].clone()), (json!("Case"), json!("set")), "{screen}");
    s.execute("solid.box", &json!({"length":40,"width":20,"height":30,"corner":[100,0,0],"body_name":"Cabinet"})).unwrap();
    let world = s.world_state().unwrap();
    let on = s.doc.plugin_screen(&world, "arcade").unwrap().unwrap();
    assert_eq!(on.body.name, "Case");
}

#[test]
fn own_grants_reports_only_approved_names_and_refreshes_for_each_run() {
    let mut value = manifest();
    value["runtime"]["permissions"] = json!({"clock":true,"command_groups":["file","doc"]});
    value["optional_capabilities"] = json!(["host@0.1", "future-grants@0.1"]);
    let manifest = parse_manifest(&serde_json::to_vec(&value).unwrap(), "sample").unwrap();
    let mut grants = Grants { command_groups: BTreeSet::from(["file".into(), "app".into()]), ..Grants::default() };
    grants.folders.push(FileGrant { name: "reports".into(), folder: "/private/location".into(), read: true, write: false });
    let result = own_grants(&manifest, &grants);
    assert_eq!(result["clock"], true);
    assert_eq!(result["command_groups"], json!(["file"]));
    assert_eq!(result["folders"], json!([{"name":"reports","read":true,"write":false}]));
    assert_eq!(result["capabilities"], json!(["commands@0.1", "host@0.1"]));
    assert!(!result.to_string().contains("/private"));
    grants.folders.push(FileGrant { name: "later".into(), folder: "/another/location".into(), read: false, write: true });
    assert_eq!(own_grants(&manifest, &grants)["folders"][1], json!({"name":"later","read":false,"write":true}));
    let mut session = crate::Session::default();
    assert_eq!(session.execute("plugin.own_grants", &json!({})).unwrap()["grants"], Value::Null);
    assert!(session.execute("plugin.own_grants", &json!({"plugin":"someone-else"})).is_err());
    session.plugin_state.grants.insert("someone-else".into(), Grants { command_groups: BTreeSet::from(["app".into()]), ..Grants::default() });
    session.plugin_state.ui_caller = Some("sample".into());
    session.plugin_state.user.own_grants = Some(result.clone());
    assert_eq!(session.execute("plugin.own_grants", &json!({})).unwrap()["grants"], result);
    session.plugin_state.ui_caller = None;
    assert_eq!(session.execute("plugin.own_grants", &json!({})).unwrap()["grants"], Value::Null);
}

fn command_namespace_manifest(commands: Value) -> Value {
    let mut value = manifest();
    value["capabilities"] = json!(["commands@0.2", "command-namespaces@0.1"]);
    value["runtime"]["commands"] = commands;
    value["runtime"]["permissions"] = json!({"command_groups":["app","doc","file","plugin"]});
    value
}

#[test]
fn command_namespaces_install_more_than_200_commands_with_three_items() {
    let value = command_namespace_manifest(json!(["drawing.*", "sketch.*", "solid.*"]));
    let manifest = parse_manifest(&serde_json::to_vec(&value).unwrap(), "sample").unwrap();
    let runtime = manifest.runtime.as_ref().unwrap();
    assert_eq!(runtime.command_patterns.len(), 3);
    assert!(runtime.commands.len() >= 200, "three namespaces cover {} commands", runtime.commands.len());
    assert!(runtime.commands.iter().all(|id| !id.contains('*')));
    for (pattern, commands) in &runtime.command_patterns {
        assert!(!commands.is_empty());
        assert!(commands.iter().all(|id| id.starts_with(pattern.strip_suffix('*').unwrap()) && runtime.commands.contains(id)));
    }
    let expanded = runtime.commands.clone();
    let package = install::Unpacked { manifest, approval: "snapshot".into(), archive: "archive".into(), files: vec![] };
    let mut session = Session::default();
    package::store_grants(
        &mut session,
        &package,
        Grants { command_groups: COMMAND_GROUPS.iter().map(|group| (*group).into()).collect(), ..Default::default() },
    )
    .unwrap();
    let stored = &session.plugin_state.grants["sample"];
    assert_eq!(stored.commands.as_ref(), Some(&expanded));
    let saved = serde_json::to_value(stored).unwrap();
    let reopened: Grants = serde_json::from_value(saved).unwrap();
    assert_eq!(reopened.commands.as_ref(), Some(&expanded));
    assert!(reopened.commands.unwrap().iter().all(|id| !id.contains('*')));
}

#[test]
fn command_namespaces_refuse_empty_matches_and_require_command_groups() {
    let value = command_namespace_manifest(json!(["no_such_namespace.*"]));
    let error = parse_manifest(&serde_json::to_vec(&value).unwrap(), "sample").unwrap_err();
    assert!(error.to_string().contains("no_such_namespace.*"), "{error}");
    let mut value = command_namespace_manifest(json!(["file.*"]));
    value["runtime"]["permissions"] = json!({"command_groups":[]});
    let error = parse_manifest(&serde_json::to_vec(&value).unwrap(), "sample").unwrap_err();
    assert!(error.to_string().contains("command_groups") && error.to_string().contains("file"), "{error}");
    // Beside commands that need no group, those of the file group are only left out.
    value["runtime"]["commands"] = json!(["sketch.*"]);
    let runtime = parse_manifest(&serde_json::to_vec(&value).unwrap(), "sample").unwrap().runtime.unwrap();
    assert!(runtime.commands_left_out.contains("sketch.export_dxf") && !runtime.commands.contains("sketch.export_dxf"));
    // Asked for by its exact name, it still needs the group.
    value["runtime"]["commands"] = json!(["sketch.*", "sketch.export_dxf"]);
    assert!(parse_manifest(&serde_json::to_vec(&value).unwrap(), "sample").is_err());
    value["runtime"]["permissions"] = json!({"command_groups":["file"]});
    let runtime = parse_manifest(&serde_json::to_vec(&value).unwrap(), "sample").unwrap().runtime.unwrap();
    assert!(runtime.commands_left_out.is_empty() && runtime.commands.contains("sketch.export_dxf"));
}

#[test]
fn command_namespace_snapshot_refuses_new_commands_and_read_entry_edits() {
    let value = command_namespace_manifest(json!(["solid.*"]));
    let manifest = parse_manifest(&serde_json::to_vec(&value).unwrap(), "sample").unwrap();
    let mut approved = manifest.runtime.unwrap().commands;
    assert!(approved.remove("solid.box"));
    let mut session = Session::default();
    session.plugin_state.ui_caller = Some("sample".into());
    session.plugin_state.grants.insert("sample".into(), Grants { commands: Some(approved), ..Default::default() });
    let mut host = design_host(session);
    assert!(matches!(host.run_command("solid.box", &json!({})), Err(HostError::PermissionDenied { .. })));
    host.session.plugin_state.grants.get_mut("sample").unwrap().commands = Some(BTreeSet::from(["solid.box".into()]));
    host.session.plugin_state.listener_design = Some(Some(host.session.design_token()));
    assert!(
        matches!(host.run_command("solid.box", &json!({})), Err(HostError::PermissionDenied { permission }) if permission.contains("read entry"))
    );
    host.session.plugin_state.listener_design = None;
    host.session.plugin_state.grants.get_mut("sample").unwrap().commands = None;
    let mut package = Package {
        manifest: parse_manifest(&serde_json::to_vec(&value).unwrap(), "sample").unwrap(),
        approval: "snapshot".into(),
        component: vec![],
        requested_limits: None,
    };
    host.session.plugin_state.grants.get_mut("sample").unwrap().package_hash = Some(package.approval.clone());
    let error = apply_command_snapshot(&host.session, &mut package).unwrap_err();
    assert!(matches!(error.host_error(), Some(HostError::PermissionDenied { permission }) if permission.contains("install approval")), "{error}");
    assert!(host.session.doc.features.is_empty());
}

#[test]
fn panel_timer_limits_and_open_panel_authority_are_plain_errors() {
    let mut host = panel_host();
    let source = parse_manifest(panel_manifest().to_string().as_bytes(), "sample").unwrap();
    let mut entries = source.runtime.unwrap().entries;
    entries[0].effect = craft_plugin::Effect::Read;
    let entry = entries[0].name.clone();
    host.form_source = Some(("sample".into(), entries));
    host.begin_transaction().unwrap();
    assert!(host.schedule_timer(250, &entry, false).unwrap_err().to_string().contains("open panel"));
    host.rollback_transaction().unwrap();
    host.session.plugin_state.timer_open_plugins = Some(BTreeSet::from(["sample".into()]));
    host.begin_transaction().unwrap();
    assert!(host.schedule_timer(249, &entry, false).unwrap_err().to_string().contains("250"));
    assert!(host.schedule_timer(250, "missing", false).unwrap_err().to_string().contains("read entry"));
    // A second timer for one entry replaces the first, so eight need eight entries.
    let entries = &mut host.form_source.as_mut().unwrap().1;
    for n in 0..8 {
        let mut other = entries[0].clone();
        other.name = format!("other-{n}");
        entries.push(other);
    }
    for n in 0..8 {
        host.schedule_timer(250, &format!("other-{n}"), true).unwrap();
    }
    assert!(host.schedule_timer(250, &entry, true).unwrap_err().to_string().contains("8 timers"));
    host.rollback_transaction().unwrap();
    assert!(host.session.plugin_state.timers.is_empty(), "failed runs cannot retain timers");
}
