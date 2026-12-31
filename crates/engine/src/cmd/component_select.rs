//! Select Components (`select.components`, #30151): every placement of the parts picked, however
//! often each was inserted and however deep it sits. Two components are one part when they are the
//! same component, or were made from the same thing: the same configuration of the same linked
//! file, the same component of one, or the same standard part. It changes nothing but the
//! selection.

use std::path::PathBuf;

use serde_json::Value;
use solidcraft_doc::StandardPart;

use super::component_link::{SelectedConfiguration, linked_options, selected_configuration};
use super::design_link::{link_target, resolve, same_link_target};
use super::edit::MAX_SELECTION;
use super::{CommandSpec, component};
use crate::params::bad;
use crate::schema::select::{ComponentsBy, SelectComponentsParams, SelectSetResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Sel, Session};

const CMD: &str = "select.components";

const CONTRACT: TypedContract<SelectComponentsParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("select.components", "Select All Instances", crate::checked!("select.components", select))
    .icon("select")
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<SelectSetResult>)
    .params(
        "component?: id or name (default: the selected components, or the ones the selected bodies, faces and edges are in), by?: definition (the default) \
         → selects every placement of the same part, nested and hidden ones too: the same component, or one inserted from the same configuration \
         of the same linked file or as the same standard part → selected (how many). Not an undo step",
    )];

/// What a component was made from, when that is something more than one component can be made from.
enum Origin<'a> {
    /// Component `inner` of a linked file (`None`: the file itself), as `configuration` has it, read
    /// with `importer`.
    Linked {
        file: PathBuf,
        configuration: Option<SelectedConfiguration>,
        importer: Option<(&'a str, &'a Value)>,
        inner: Option<u64>,
    },
    Standard(&'a StandardPart),
}

impl Origin<'_> {
    /// Whether both were made from the same thing, in the design saved at `design`.
    fn is(&self, other: &Origin<'_>, design: Option<&str>) -> bool {
        match (self, other) {
            (Origin::Standard(a), Origin::Standard(b)) => a == b,
            (
                Origin::Linked { file: a, configuration, importer, inner },
                Origin::Linked { file: b, configuration: configuration_b, importer: importer_b, inner: inner_b },
            ) => inner == inner_b && configuration == configuration_b && importer == importer_b && same_link_target(design, a, b),
            _ => false,
        }
    }
}

/// Each component of the design that a link or a standard part made, with what it was made from.
fn origins(s: &Session) -> Vec<(u64, Origin<'_>)> {
    let mut out: Vec<(u64, Origin<'_>)> = s.doc.parts.iter().map(|(id, part)| (*id, Origin::Standard(part))).collect();
    // A design inserted from memory has no file (`component.insert_design`): two such links name
    // nothing they could have in common.
    for (id, link) in s.doc.links.iter().filter(|(_, link)| !link.path.is_empty()) {
        let file = link_target(&resolve(s.path.as_deref(), &link.path));
        let configuration = selected_configuration(link);
        let importer = link.importer.as_ref().map(|i| (i.format.as_str(), linked_options(&i.options)));
        out.push((*id, Origin::Linked { file: file.clone(), configuration, importer, inner: None }));
        for (inner, here) in link.tree.iter().flat_map(|tree| &tree.components) {
            out.push((*here, Origin::Linked { file: file.clone(), configuration, importer, inner: Some(*inner) }));
        }
    }
    out
}

/// The components the call is about: the one it names, else the ones selected and the ones the
/// selected bodies, faces and edges are in.
fn asked(s: &Session, p: &SelectComponentsParams) -> Result<Vec<u64>> {
    let mut components = Vec::new();
    if let Some(key) = &p.component {
        let id = s.doc.resolve_component(&key.0).map_err(|e| bad(CMD, e.to_string()))?;
        components.push(id.ok_or_else(|| bad(CMD, format!("no component `{}`", key.0)))?);
    } else {
        let world = s.world_state()?;
        for item in &s.selected_items()? {
            let component = match item {
                Sel::Occurrence { path } => Some(s.occurrence_placement(path)?.component),
                other => other.body_name().and_then(|name| world.body(name)).map(|body| s.doc.model_body_component(body)),
            };
            if let Some(id) = component.filter(|id| !components.contains(id)) {
                components.push(id);
            }
        }
    }
    components.retain(|id| *id != 0);
    if components.is_empty() {
        return Err(bad(CMD, "select a component, or a body in one"));
    }
    Ok(components)
}

fn select(s: &mut Session, p: &Value) -> Result<Value> {
    let request: SelectComponentsParams = crate::schema::read(CMD, p)?;
    let ComponentsBy::Definition = request.by.unwrap_or(ComponentsBy::Definition);
    let mut parts = asked(s, &request)?;
    let origins = origins(s);
    let made: Vec<&Origin<'_>> = origins.iter().filter(|(id, _)| parts.contains(id)).map(|(_, origin)| origin).collect();
    for (id, origin) in &origins {
        if !parts.contains(id) && made.iter().any(|m| m.is(origin, s.path.as_deref())) {
            parts.push(*id);
        }
    }
    let mut paths = Vec::new();
    for id in parts {
        paths.extend(s.doc.component_placement_paths(id).ok_or_else(|| bad(CMD, "too many placements"))?);
        if paths.len() > MAX_SELECTION {
            return Err(bad(CMD, "too many placements"));
        }
    }
    if paths.is_empty() {
        return Err(bad(CMD, "that component is not placed in the design"));
    }
    paths.sort_unstable();
    s.selection_all_bodies = false;
    s.selection = paths.into_iter().map(|path| Sel::Occurrence { path }).collect();
    s.refresh_display();
    component::reply(SelectSetResult { selected: s.selection.len(), param_warnings: Vec::new() })
}
