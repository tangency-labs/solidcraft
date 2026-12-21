use std::{env, error::Error, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    let wit = "../craft-plugin/wit/plugin.wit";
    println!("cargo:rerun-if-changed={wit}");
    let source = fs::read_to_string(wit)?;
    let package =
        source.lines().find_map(|line| line.strip_prefix("package ").and_then(|line| line.strip_suffix(';'))).ok_or("missing WIT package")?;
    let (namespace, rest) = package.split_once(':').ok_or("missing WIT namespace")?;
    let (name, _) = rest.split_once('@').ok_or("missing WIT version")?;
    let namespace = namespace.replace('-', "_");
    let name = name.replace('-', "_");
    let output = format!(
        "use bindings::{namespace}::{name}::{{clock, commands, control, design_state, files, forms, log, storage, user_storage, types::{{self, PluginError}}}};\n\
         macro_rules! call_entry {{ ($guest:expr, $store:expr, $entry:expr, $params:expr) => {{ $guest.{namespace}_{name}_entry().call_execute($store, $entry, $params) }}; }}\n"
    );
    fs::write(PathBuf::from(env::var("OUT_DIR")?).join("aliases.rs"), output)?;
    // The importer world shares its common interfaces with the command world, so one host state
    // serves both. `with` needs the package's literal name, which only this script knows.
    let package_name = package.split_once('@').map(|(name, _)| name).ok_or("missing WIT version")?;
    let importer = format!(
        "mod importer_bindings {{\n\
             wasmtime::component::bindgen!({{\n\
                 path: \"../craft-plugin/wit\",\n\
                 world: \"importer-plugin\",\n\
                 with: {{\n\
                     \"{package_name}/types\": super::bindings::{namespace}::{name}::types,\n\
                     \"{package_name}/log\": super::bindings::{namespace}::{name}::log,\n\
                     \"{package_name}/control\": super::bindings::{namespace}::{name}::control,\n\
                     \"{package_name}/clock\": super::bindings::{namespace}::{name}::clock,\n\
                 }},\n\
             }});\n\
         }}\n\
         use importer_bindings::{namespace}::{name}::{{design, evaluate, source}};\n\
         macro_rules! call_import {{ ($guest:expr, $store:expr, $entry:expr, $file:expr, $options:expr) => {{ $guest.{namespace}_{name}_importer().call_import_file($store, $entry, $file, $options) }}; }}\n"
    );
    fs::write(PathBuf::from(env::var("OUT_DIR")?).join("importer.rs"), importer)?;
    let importer_storage = format!(
        "mod importer_storage_bindings {{\n\
             wasmtime::component::bindgen!({{\n\
                 path: \"../craft-plugin/wit\",\n\
                 world: \"importer-plugin-with-storage\",\n\
                 with: {{\n\
                     \"{package_name}/types\": super::bindings::{namespace}::{name}::types,\n\
                     \"{package_name}/log\": super::bindings::{namespace}::{name}::log,\n\
                     \"{package_name}/control\": super::bindings::{namespace}::{name}::control,\n\
                     \"{package_name}/clock\": super::bindings::{namespace}::{name}::clock,\n\
                     \"{package_name}/source\": super::importer_bindings::{namespace}::{name}::source,\n\
                     \"{package_name}/design\": super::importer_bindings::{namespace}::{name}::design,\n\
                     \"{package_name}/evaluate\": super::importer_bindings::{namespace}::{name}::evaluate,\n\
                     \"{package_name}/user-storage\": super::bindings::{namespace}::{name}::user_storage,\n\
                 }},\n\
             }});\n\
         }}\n"
    );
    fs::write(PathBuf::from(env::var("OUT_DIR")?).join("importer_storage.rs"), importer_storage)?;
    let dialog = format!(
        "mod importer_dialog_bindings {{\n\
             wasmtime::component::bindgen!({{\n\
                 path: \"../craft-plugin/wit\",\n\
                 world: \"importer-dialog-plugin\",\n\
                 with: {{\n\
                     \"{package_name}/types\": super::bindings::{namespace}::{name}::types,\n\
                     \"{package_name}/log\": super::bindings::{namespace}::{name}::log,\n\
                     \"{package_name}/control\": super::bindings::{namespace}::{name}::control,\n\
                     \"{package_name}/clock\": super::bindings::{namespace}::{name}::clock,\n\
                     \"{package_name}/source\": super::importer_bindings::{namespace}::{name}::source,\n\
                     \"{package_name}/design\": super::importer_bindings::{namespace}::{name}::design,\n\
                     \"{package_name}/evaluate\": super::importer_bindings::{namespace}::{name}::evaluate,\n\
                 }},\n\
             }});\n\
         }}\n\
         macro_rules! call_dialog {{ ($guest:expr, $store:expr, $entry:expr, $context:expr) => {{ $guest.{namespace}_{name}_dialog_provider().call_update_fields($store, $entry, $context) }}; }}\n"
    );
    fs::write(PathBuf::from(env::var("OUT_DIR")?).join("dialog.rs"), dialog)?;
    let folders = format!(
        "mod folder_bindings {{ wasmtime::component::bindgen!({{ path: \"../craft-plugin/wit\", world: \"folder-reader\", with: {{ \"{package_name}/types\": super::bindings::{namespace}::{name}::types }} }}); }}\n\
         use folder_bindings::{namespace}::{name}::folders;\n"
    );
    fs::write(PathBuf::from(env::var("OUT_DIR")?).join("folders.rs"), folders)?;
    // An exporter reads the design through the command world's `commands`, so it shares that
    // world's host state too.
    let exporter = format!(
        "mod exporter_bindings {{\n\
             wasmtime::component::bindgen!({{\n\
                 path: \"../craft-plugin/wit\",\n\
                 world: \"exporter-plugin\",\n\
                 with: {{\n\
                     \"{package_name}/types\": super::bindings::{namespace}::{name}::types,\n\
                     \"{package_name}/commands\": super::bindings::{namespace}::{name}::commands,\n\
                     \"{package_name}/log\": super::bindings::{namespace}::{name}::log,\n\
                     \"{package_name}/control\": super::bindings::{namespace}::{name}::control,\n\
                     \"{package_name}/clock\": super::bindings::{namespace}::{name}::clock,\n\
                 }},\n\
             }});\n\
         }}\n\
         macro_rules! call_export {{ ($guest:expr, $store:expr, $slot:expr, $options:expr) => {{ $guest.{namespace}_{name}_formats_provider().call_export_file($store, $slot, $options) }}; }}\n"
    );
    fs::write(PathBuf::from(env::var("OUT_DIR")?).join("exporter.rs"), exporter)?;
    let panel = format!(
        "mod panel_bindings {{\n\
             wasmtime::component::bindgen!({{\n\
                 path: \"../craft-plugin/wit\",\n\
                 world: \"panel-plugin\",\n\
                 with: {{\n\
                     \"{package_name}/types\": super::bindings::{namespace}::{name}::types,\n\
                     \"{package_name}/commands\": super::bindings::{namespace}::{name}::commands,\n\
                     \"{package_name}/log\": super::bindings::{namespace}::{name}::log,\n\
                     \"{package_name}/control\": super::bindings::{namespace}::{name}::control,\n\
                     \"{package_name}/files\": super::bindings::{namespace}::{name}::files,\n\
                     \"{package_name}/clock\": super::bindings::{namespace}::{name}::clock,\n\
                     \"{package_name}/forms\": super::bindings::{namespace}::{name}::forms,\n\
                     \"{package_name}/design-state\": super::bindings::{namespace}::{name}::design_state,\n\
                     \"{package_name}/storage\": super::bindings::{namespace}::{name}::storage,\n\
                     \"{package_name}/user-storage\": super::bindings::{namespace}::{name}::user_storage,\n\
                 }},\n\
             }});\n\
         }}\n\
         use panel_bindings::{namespace}::{name}::ui as panel_ui;\n\
         macro_rules! panel_provider {{ ($guest:expr) => {{ $guest.{namespace}_{name}_ui_provider() }}; }}\n"
    );
    let panel_v2 = panel
        .replace("mod panel_bindings", "mod panel_v2_bindings")
        .replace("world: \"panel-plugin\"", "world: \"panel-plugin-v2\"")
        .replace("use panel_bindings", "use panel_v2_bindings")
        .replace("::ui as panel_ui", "::ui_v2 as panel_v2_ui")
        .replace("macro_rules! panel_provider", "macro_rules! panel_v2_provider")
        .replace("_ui_provider()", "_ui_provider_v2()");
    let panel_v3 = panel_v2
        .replace("panel_v2", "panel_v3")
        .replace("panel-plugin-v2", "panel-plugin-v3")
        .replace("::ui_v2", "::ui_v3")
        .replace("_ui_provider_v2", "_ui_provider_v3");
    fs::write(PathBuf::from(env::var("OUT_DIR")?).join("panels_v3.rs"), panel_v3)?;
    fs::write(PathBuf::from(env::var("OUT_DIR")?).join("panels_v2.rs"), panel_v2)?;
    // The panel ABIs share an adapter; v2 adds availability, and v3 adds controls.
    println!("cargo:rerun-if-changed=src/native/ui.rs");
    let adapter = fs::read_to_string("src/native/ui.rs")?
        .replace("//!", "//")
        .replace("panel_ui as wit", "panel_v2_ui as wit")
        .replace("panel_bindings::PanelPlugin", "panel_v2_bindings::PanelPluginV2")
        .replace("panel_provider!", "panel_v2_provider!")
        // `State` is one type for both ABIs, so its own helper method needs a name per ABI.
        .replace("fn panel(&mut self", "fn panel_v2(&mut self")
        .replace("self.panel(", "self.panel_v2(")
        .replace("enabled: None", "enabled: value.enabled.map(|enabled| match enabled { wit::BindableBool::Literal(flag) => model::BindableBool::Literal(flag), wit::BindableBool::Bind(bind) => model::BindableBool::Binding { bind } })");
    let start = adapter.find("pub(super) fn enabled").ok_or("missing UI helpers")?;
    let end = adapter.find("fn value(").ok_or("missing UI conversion")?;
    let adapter = format!("{}use super::ui::{{enabled, validate_manifest}};\n{}", &adapter[..start], &adapter[end..]);
    let adapter_v3 = adapter
        .replace("panel_v2", "panel_v3")
        .replace("PanelPluginV2", "PanelPluginV3")
        .replace(
            "fn set_data(&mut self",
            r#"fn set_controls(&mut self, panel: String, tree: wit::ControlTree) -> std::result::Result<(), PluginError> {
            self.panel_v3(&panel)?;
            let tree = control_tree(tree).map_err(|error| self.fail(error))?;
            let runtime = self.ui_runtime.clone().ok_or_else(|| self.fail(component_error("no active panel runtime")))?;
            let mut candidate = self.panels.clone().ok_or_else(|| self.fail(component_error("no panel declarations")))?;
            candidate.set_controls(&panel, tree.clone(), &runtime).map_err(|error| self.fail(error))?;
            self.host.ui_set_controls(&panel, &tree, &runtime).map_err(|error| self.fail(error))?;
            self.panels = Some(candidate);
            Ok(())
        }
        fn set_data(&mut self"#,
        )
        .replace(
            "wit::Widget::Group(children)",
            "wit::Widget::Controls(tree) => model::Widget::Controls(control_tree(tree)?),\n        wit::Widget::Group(children)",
        );
    let extra = fs::read_to_string("src/native/ui_controls.rs")?;
    println!("cargo:rerun-if-changed=src/native/ui_controls.rs");
    fs::write(PathBuf::from(env::var("OUT_DIR")?).join("ui_v3.rs"), format!("{adapter_v3}\n{extra}"))?;
    fs::write(PathBuf::from(env::var("OUT_DIR")?).join("ui_v2.rs"), adapter)?;
    fs::write(PathBuf::from(env::var("OUT_DIR")?).join("panels.rs"), panel)?;
    // Keep the shipped 0.1 WIT frozen. Only the optional export world is additive, generated
    // against its original error type so legacy command/importer bindings remain unchanged.
    let older = "../craft-plugin/wit-0.1/plugin.wit";
    println!("cargo:rerun-if-changed={older}");
    let (_, additive) = source.split_once("\ninterface dialog-provider").ok_or("missing dialog interfaces")?;
    let older_wit = format!("{}\ninterface dialog-provider{additive}", fs::read_to_string(older)?);
    let dialog = format!(
        "mod dialog_bindings {{\n\
             wasmtime::component::bindgen!({{\n\
                 inline: {older_wit:?}, world: \"dialog-plugin\",\n\
                 with: {{\n\
                     \"{package_name}/types\": super::bindings::{namespace}::{name}::types,\n\
                     \"{package_name}/commands\": super::bindings::{namespace}::{name}::commands,\n\
                     \"{package_name}/log\": super::bindings::{namespace}::{name}::log,\n\
                     \"{package_name}/control\": super::bindings::{namespace}::{name}::control,\n\
                     \"{package_name}/files\": super::bindings::{namespace}::{name}::files,\n\
                     \"{package_name}/clock\": super::bindings::{namespace}::{name}::clock,\n\
                 }},\n\
             }});\n\
         }}\n"
    );
    fs::write(PathBuf::from(env::var("OUT_DIR")?).join("dialog_0_1.rs"), dialog)?;
    Ok(())
}
