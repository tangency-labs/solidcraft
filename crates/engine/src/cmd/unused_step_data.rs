//! `inspect.unused_step_data` (#39239): what the STEP files a design was made from hold that
//! their import did not use, by the part it belongs to.
//!
//! The import says it once, when the file comes in ([`super::file`]). An Import feature keeps the
//! file's text, so the list can be made again at any time, also after saving and opening the
//! design: nothing of it is stored. Reading a large file again takes a while, so it is done only
//! when somebody asks, never when a design opens.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde_json::Value;
use solidcraft_doc::{Feature, FeatureKind};
use solidcraft_kernel::{NotUsedByPart, NotUsedOfPart, StepNode};

use super::CommandSpec;
use super::edit::feature_id;
use super::file::not_used_entry;
use crate::params::bad;
use crate::schema::unused_step_data::{MAX_PARTS, UnusedStepData, UnusedStepDataParams, UnusedStepImport, UnusedStepPart};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "inspect.unused_step_data";
const CONTRACT: TypedContract<UnusedStepDataParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Unused STEP Data", crate::checked!("inspect.unused_step_data", unused_step_data))
    .icon("inspect")
    .noundo()
    .read_only()
    .contract(&CONTRACT)
    .output(output_schema_for::<UnusedStepData>)
    .params(
        "feature?: an import's id or name; body?: name (default every import) → imports: [{feature, name, file, \
             parts: [{part, bodies: [names], not_used?, on_faces?}], more_parts?, not_used?, note?}]: what the STEP file of each import holds that \
             it did not use, as file.insert_step's `not_used` lists it ([{kind, name, count, records, more_records?}]). `not_used` of a part belongs \
             to the part as a whole, `on_faces` to some of its faces, edges or corners; the import's own `not_used` is what the file ties to no part \
             or to several. Read from the text of the file the design keeps, so also after saving and opening it. An import that keeps no text \
             (read through cadmpeg) says so in `note`. PMI is listed even when `pmi: true` brought it in, because the design does not \
             keep which of it did. At most 200 parts an import",
    )];

/// An import kept as the text of its STEP file, or none for one kept as bodies.
struct Import<'a> {
    feature: &'a Feature,
    file: &'a str,
    /// Empty for an import kept as bodies.
    step: &'a Arc<str>,
    components: &'a [StepNode],
    skip: &'a [u64],
    /// Only some of the file's bodies were read.
    selected: bool,
}

impl<'a> Import<'a> {
    /// `feature` as an import of a file: not a linked design's bodies, nor a mesh.
    fn of(feature: &'a Feature) -> Option<Self> {
        match &feature.kind {
            FeatureKind::Import { file, step, components, skip, records, body_index }
                if !step.is_empty() || records.as_ref().is_some_and(|r| !r.native) =>
            {
                Some(Import { feature, file, step, components, skip, selected: body_index.is_some() })
            }
            _ => None,
        }
    }

    /// The names of the bodies in `shown` read from each STEP item of the file, in its order.
    fn bodies(&self, shown: &HashSet<&str>) -> HashMap<u64, Vec<&'a str>> {
        let skip: HashSet<u64> = self.skip.iter().copied().collect();
        let mut out: HashMap<u64, Vec<&str>> = HashMap::new();
        let mut nodes: Vec<&StepNode> = self.components.iter().rev().collect();
        while let Some(node) = nodes.pop() {
            for (&slot, &item) in node.bodies.iter().zip(&node.items) {
                let name = self.feature.body_names.get(slot).filter(|name| !skip.contains(&(slot as u64)) && shown.contains(name.as_str()));
                out.entry(item).or_default().extend(name.map(String::as_str));
            }
            nodes.extend(node.children.iter().rev());
        }
        out
    }
}

fn unused_step_data(s: &mut Session, p: &Value) -> Result<Value> {
    let state = s.model.state();
    let shown: HashSet<&str> = state.bodies.iter().map(|b| b.name.as_str()).collect();
    let one = match p.get("feature").filter(|v| !v.is_null()) {
        None => None,
        given => Some(feature_id(s, given, CMD)?),
    };
    let body = match p.get("body") {
        None | Some(Value::Null) => None,
        // A placed copy's name (`KB (K:2)`) means the body it shows, as body.rename takes it.
        Some(Value::String(name)) => Some(s.own_body_name(name).ok_or_else(|| bad(CMD, format!("no body `{name}`")))?),
        Some(_) => return Err(bad(CMD, "`body` must be a body's name")),
    };
    let body = body.as_deref();
    let imports: Vec<Import> = s
        .doc
        .features
        .iter()
        .filter(|f| one.is_none_or(|id| f.id == id))
        .filter_map(Import::of)
        .filter(|import| body.is_none_or(|name| import.feature.body_names.iter().any(|n| n == name)))
        .collect();
    if imports.is_empty() {
        match (one.and_then(|id| s.doc.feature(id)), body) {
            (Some(f), None) => return Err(bad(CMD, format!("`{}` is no import of a STEP file", f.name))),
            (_, Some(name)) => return Err(bad(CMD, format!("`{name}` was not read from a STEP file"))),
            (None, None) => {}
        }
    }
    // Two imports of one file are read once.
    let mut read: HashMap<&str, std::result::Result<NotUsedByPart, String>> = HashMap::new();
    let mut out = Vec::with_capacity(imports.len());
    for import in &imports {
        if solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled()) {
            return Err(EngineError::Cancelled(CMD.into()));
        }
        let found = (!import.step.is_empty())
            .then(|| &*read.entry(import.step).or_insert_with(|| solidcraft_kernel::step_not_used_by_part(import.step).map_err(|e| e.to_string())));
        out.push(entry(import, found, body, &shown));
    }
    Ok(serde_json::to_value(UnusedStepData { imports: out, param_warnings: Vec::new() })?)
}

/// `import`'s part of the reply: `found` in its file, or no text of one to look in, and only what
/// concerns `body` when there is one.
fn entry(import: &Import, found: Option<&std::result::Result<NotUsedByPart, String>>, body: Option<&str>, shown: &HashSet<&str>) -> UnusedStepImport {
    let mut out = UnusedStepImport {
        feature: import.feature.id,
        name: import.feature.name.clone(),
        file: import.file.to_string(),
        parts: Vec::new(),
        more_parts: None,
        not_used: Vec::new(),
        note: None,
    };
    let found = match found {
        Some(Ok(found)) => found,
        Some(Err(why)) => {
            out.note = Some(format!("what else `{}` holds cannot be listed: {why}", import.file));
            return out;
        }
        None => {
            out.note = Some(format!(
                "the design keeps the bodies of `{}` and no STEP text, as for every file read through cadmpeg: what else the file holds cannot be listed",
                import.file
            ));
            return out;
        }
    };
    let bodies = import.bodies(shown);
    // Designs from before the solid of each body was kept have none.
    let known = !bodies.is_empty();
    let bodies_of = |part: &NotUsedOfPart| -> Vec<&str> { part.items.iter().filter_map(|item| bodies.get(item)).flatten().copied().collect() };
    let wanted = |part: &&NotUsedOfPart| match body {
        Some(name) => !known || bodies_of(part).contains(&name),
        // The rest of the file was left out on purpose.
        None => !(import.selected && known) || !bodies_of(part).is_empty(),
    };
    let mut parts = found.parts.iter().filter(wanted);
    let list = |found: &[solidcraft_kernel::NotUsed]| found.iter().map(not_used_entry).collect();
    out.parts = parts
        .by_ref()
        .take(MAX_PARTS)
        .map(|part| UnusedStepPart {
            part: part.name.clone(),
            bodies: bodies_of(part).into_iter().map(str::to_string).collect(),
            not_used: list(&part.whole),
            on_faces: list(&part.faces),
        })
        .collect();
    out.more_parts = Some(parts.count()).filter(|more| *more > 0);
    out.not_used = list(&found.file);
    if !known && !out.parts.is_empty() {
        out.note =
            Some("the design was saved before SolidCraft kept which solid of the file each body is: the parts go by their names in the file".into());
    }
    out
}

#[cfg(test)]
#[path = "unused_step_data_tests.rs"]
mod tests;
