//! Environment and customization-layer inspection commands (#42504).

use serde_json::Value;

use super::CommandSpec;
use crate::params::bad;
use crate::schema::env::{EnvLayersParams, EnvLayersResult, LayerDiagnosticInfo, LayerInfo, LayerOriginInfo, PluginRootInfo};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session, checked};

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("env.layers", "Customization Layers", checked!("env.layers", layers))
        .icon("inspect")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&TypedContract::<EnvLayersParams>::new())
        .output(output_schema_for::<EnvLayersResult>)
        .params("No parameters. Reports the active customization directory stack (SOLIDCRAFT_CUSTOM_DIRS / SOLIDCRAFT_CUSTOM_DIRS_FILE / --custom-dirs / --custom-dirs-file and the per-user layer), any non-fatal resolution diagnostics, and the ordered plugin roots."),
];

fn layers(s: &mut Session, p: &Value) -> Result<Value> {
    let _: EnvLayersParams = crate::schema::read("env.layers", p)?;
    let stack = s.plugin_state.layer_stack();
    let plugin_roots = s
        .plugin_state
        .plugin_roots()
        .into_iter()
        .map(|(origin, path)| PluginRootInfo { origin: LayerOriginInfo::from(&origin), path: path.to_string_lossy().into_owned() })
        .collect();
    serde_json::to_value(EnvLayersResult {
        layers: stack.layers.iter().map(LayerInfo::from).collect(),
        diagnostics: stack.diagnostics.iter().map(LayerDiagnosticInfo::from).collect(),
        plugin_roots,
        param_warnings: vec![],
    })
    .map_err(|e| bad("env.layers", e.to_string()))
}
