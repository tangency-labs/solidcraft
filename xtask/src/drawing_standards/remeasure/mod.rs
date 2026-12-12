//! Adapt the exact dimension re-measure pass to the shared drawing checker.

pub(crate) mod measure;

#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use measure::{InspectedDimension, KernelBody, ViewBasis};
pub(super) use measure::{RemeasureBundle, RemeasureReport, check_bundle};

use super::scene::SheetBundle;
use super::{McpSession, ModelInspection, sufficiency};

pub(super) fn gather(
    session: &mut McpSession,
    models: &mut ModelInspection,
    sheet: &SheetBundle,
    drawing: &Value,
    view_replies: &BTreeMap<String, Value>,
    inspections: Vec<Value>,
) -> Result<RemeasureBundle, String> {
    let mut paper_texts = BTreeMap::<String, Vec<String>>::new();
    for group in sheet.scene.groups.iter().filter(|group| group.kind == "dimension") {
        if let Some(id) = group.object_key() {
            paper_texts.entry(id).or_default().extend(group.items.iter().filter(|item| item.kind == "text").filter_map(|item| item.text.clone()));
        }
    }
    let drawn_flags = sheet.dimensions.iter().map(|dimension| (dimension.dimension.clone(), dimension.drawn)).collect();
    let mut views = BTreeMap::new();
    for (id, meta) in &sheet.view_info {
        if let Some(view) = view_replies.get(id)
            && sufficiency::supports_view(drawing, view)?
            && let Some(basis) = &meta.direction
            && let (Some(x), Some(y), Some(direction)) = (basis.x, basis.y, basis.direction)
        {
            views.insert(id.clone(), ViewBasis { x, y, direction });
        }
    }

    let mut body_names = BTreeSet::new();
    let mut dimensions = Vec::new();
    for inspection in inspections {
        let mut dimension: InspectedDimension = serde_json::from_value(inspection).map_err(|error| format!("drawing.dimension.inspect: {error}"))?;
        if dimension.status == "ok" {
            if !views.contains_key(&dimension.view) {
                dimension.status = "unchecked".into();
                dimension.why = Some("the view uses an unavailable model or view basis".into());
            } else if let Some(kind) = dimension.record.get_mut("kind")
                && !bind_references(session, models, kind, &mut body_names)?
            {
                dimension.status = "unchecked".into();
                dimension.why = Some("a model body could not be identified by its occurrence path".into());
            }
        }
        dimensions.push(dimension);
    }
    let mut bodies = BTreeMap::new();
    for name in body_names {
        let faces = models.read(session, "model.faces", &name)?;
        let edges = models.read(session, "model.edges", &name)?;
        let body: KernelBody = serde_json::from_value(serde_json::json!({"faces": faces["faces"], "edges": edges["edges"]}))
            .map_err(|error| format!("inspect model {name}: {error}"))?;
        bodies.insert(name, body);
    }

    Ok(RemeasureBundle { sheet: sheet.sheet.clone(), units: units(session, drawing)?, bodies, views, dimensions, paper_texts, drawn_flags })
}

fn units(session: &mut McpSession, drawing: &Value) -> Result<String, String> {
    if let Some(unit) = drawing["units"]["fixed"]["unit"].as_str() {
        return Ok(unit.to_string());
    }
    let inspected = session.cmd("document.inspect", serde_json::json!({"timeline": false, "bodies": false}))?;
    inspected["units"].as_str().map(str::to_string).ok_or_else(|| "document.inspect returned no length unit".to_string())
}

fn bind_references(session: &mut McpSession, models: &mut ModelInspection, value: &mut Value, names: &mut BTreeSet<String>) -> Result<bool, String> {
    match value {
        Value::Object(fields) => {
            if let Some(body) = fields.get("body").and_then(Value::as_str) {
                let path = fields
                    .get("path")
                    .and_then(Value::as_array)
                    .map(|path| path.iter().map(Value::as_u64).collect::<Option<Vec<_>>>())
                    .unwrap_or_else(|| Some(Vec::new()));
                let Some(path) = path else { return Ok(false) };
                let Some(name) = models.placed_name(session, body, &path)? else { return Ok(false) };
                names.insert(name.clone());
                fields.insert("body".into(), Value::String(name));
            } else {
                for entry in fields.values_mut() {
                    if !bind_references(session, models, entry, names)? {
                        return Ok(false);
                    }
                }
            }
        }
        Value::Array(values) => {
            for entry in values {
                if !bind_references(session, models, entry, names)? {
                    return Ok(false);
                }
            }
        }
        _ => {}
    }
    Ok(true)
}
