//! Weld graphics: saved and undoable, with no timeline feature or body.
use super::CommandSpec;
use crate::params::{bad, req_expr};
use crate::schema::weld::{WeldCreateParams, WeldCreated, WeldDeleteParams, WeldDeleted, WeldSymbolPlaceParams, WeldSymbolPlaced};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};
use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::weld::{MAX_WELDS, WeldRecord, WeldSettings};
use solidcraft_doc::weld_symbol_place::Placement;
const CREATE: TypedContract<WeldCreateParams> = TypedContract::new();
const DELETE: TypedContract<WeldDeleteParams> = TypedContract::new();
const SYMBOL_PLACE: TypedContract<WeldSymbolPlaceParams> = TypedContract::new();
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("weld.create", "Weld", crate::checked!("weld.create", create)).begins_edit()
        .at("WELDMENTS", "CREATE").icon("weld").contract(&CREATE).output(output_schema_for::<WeldCreated>)
        .params("weld_type: fillet|butt|edge|plug|spot|seam|stud|surfacing|tack; size?: type-specific {a,z,z1,z2,h,s,d,w,t,l,e: length expr; n: positive integer}; picks?: grouped exact references; side?: arrow|other; process?: ISO 4063 text (135, 131-D, 522+15); position?: PA..PK; quality?: e.g. ISO 5817-C; wps?, tail_text?, filler?: text; ndt?: {methods: {VT|PT|MT|UT|RT: extent %}, note?}; density?, overlap?: optional expressions; spans?: {count,length_mm,pitch_mm}; symbol_standard?: iso2553_2019_a|iso2553_2019_b|aws_a2_4_2020; groove?, penetration?, root?, tack_mode?: names; root_gap?: length; add_fillet?: bool; ends?, spot_look?, reference_plane?: names; symbol?: settings symbol → id, number"),
    CommandSpec::new("weld.delete", "Delete Weld", crate::checked!("weld.delete", delete))
        .icon("delete").contract(&DELETE).output(output_schema_for::<WeldDeleted>).params("id: weld graphic identity → deleted"),
    CommandSpec::new("weld.symbol.place", "Move Weld Symbol", crate::checked!("weld.symbol.place", symbol_place))
        .icon("move").contract(&SYMBOL_PLACE).output(output_schema_for::<WeldSymbolPlaced>)
        .params("id: weld graphic identity; offset?: [x,y,z] mm, the symbol's elbow from its arrow in the weld's frame (along the run, toward the leader's side, across both), moving with the parts; along?: 0..1, where the arrow lands along the run; reset?: bool, back to the default place first → id, offset?, along?"),
];
fn create(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.create";
    // Deserialize the contract even in schema-off mode: wrong types must never turn into defaults.
    let _: WeldCreateParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let mut raw = p.as_object().cloned().ok_or_else(|| bad(CMD, "parameters must be an object"))?;
    let symbol = raw
        .remove("symbol")
        .filter(|v| !v.is_null())
        .map(serde_json::from_value::<solidcraft_feature_weld::symbol_drawing::Weld>)
        .transpose()
        .map_err(|e| bad(CMD, e.to_string()))?;
    if let Some(symbol) = &symbol {
        symbol.validate().map_err(|e| bad(CMD, e.to_string()))?;
    }
    // Optional null has the same meaning as omission in the contract.
    raw.retain(|_, v| !v.is_null());
    if let Some(picks) = raw.get_mut("picks") {
        let groups = picks.as_object_mut().ok_or_else(|| bad(CMD, "picks must be grouped lists"))?;
        let mut total = 0usize;
        for group in groups.values_mut() {
            let items = group.as_array_mut().ok_or_else(|| bad(CMD, "a pick group must be a list"))?;
            total = total.saturating_add(items.len());
            if total > solidcraft_doc::weld::MAX_PICKS {
                return Err(bad(CMD, "too many weld picks"));
            }
            for item in items {
                for key in ["point", "edge", "face"] {
                    if let Some(value) = item.get_mut(key).filter(|v| !v.is_null()) {
                        let p = crate::params::vec3(value).ok_or_else(|| bad(CMD, "invalid pick coordinates"))?;
                        *value = serde_json::json!([p.x, p.y, p.z]);
                    }
                }
            }
        }
    }
    // Omitted sizes use just the chosen type's basic fields, never the fillet default.
    if !raw.contains_key("size") {
        let sizes = match raw.get("weld_type").and_then(Value::as_str) {
            Some("butt") => serde_json::json!({"h":1}),
            Some("edge" | "seam") => serde_json::json!({"w":6}),
            Some("plug") => serde_json::json!({"h":20}),
            Some("spot" | "stud") => serde_json::json!({"d":5}),
            Some("surfacing") => serde_json::json!({"t":2}),
            Some("tack") => match raw.get("tack_mode").and_then(Value::as_str) {
                Some("count") => serde_json::json!({"l":5,"n":4}),
                Some("points") => serde_json::json!({"l":5}),
                _ => serde_json::json!({"l":5,"e":40}),
            },
            _ => serde_json::json!({"a":3}),
        };
        raw.insert("size".into(), sizes);
    }
    if !raw.contains_key("face") && raw.get("weld_type").and_then(Value::as_str).is_some_and(|t| matches!(t, "butt" | "plug")) {
        raw.insert("face".into(), serde_json::json!("flat"));
    }
    if let Some(size) = raw.get("size") {
        let values = size.as_object().ok_or_else(|| bad(CMD, "size must be an object"))?;
        if values.len() > solidcraft_doc::weld::SIZE_KEYS.len() {
            return Err(bad(CMD, "too many size fields"));
        }
        let mut evaluated = serde_json::Map::new();
        for key in values.keys() {
            let expr = req_expr(CMD, size, key)?;
            let value = s.doc.eval(&expr, if key == "n" { Kind::Unitless } else { Kind::Length }).map_err(|e| bad(CMD, e.to_string()))?;
            evaluated.insert(key.clone(), serde_json::json!(value));
        }
        raw.insert("size".into(), Value::Object(evaluated));
    }
    if let Some(spans) = raw.get_mut("spans") {
        for key in ["length_mm", "pitch_mm"] {
            let expr = req_expr(CMD, spans, key)?;
            let value = s.doc.eval(&expr, Kind::Length).map_err(|e| bad(CMD, e.to_string()))?;
            spans[key] = serde_json::json!(value);
        }
    }
    if raw.contains_key("density") {
        let expr = req_expr(CMD, p, "density")?;
        let value = s.doc.eval(&expr, Kind::Unitless).map_err(|e| bad(CMD, e.to_string()))?;
        raw.insert("density".into(), serde_json::json!(value));
    }
    if raw.contains_key("overlap") {
        let expr = req_expr(CMD, p, "overlap")?;
        let value = s.doc.eval(&expr, Kind::Length).map_err(|e| bad(CMD, e.to_string()))?;
        raw.insert("overlap".into(), serde_json::json!(value));
    }
    if raw.contains_key("root_gap") {
        let expr = req_expr(CMD, p, "root_gap")?;
        let value = s.doc.eval(&expr, Kind::Length).map_err(|e| bad(CMD, e.to_string()))?;
        raw.insert("root_gap".into(), serde_json::json!(value));
    }
    let settings: WeldSettings = serde_json::from_value(Value::Object(raw)).map_err(|e| bad(CMD, e.to_string()))?;
    settings.validate().map_err(|e| bad(CMD, e))?;
    // The form may contain expressions it cannot evaluate locally. Build the same supported
    // symbol after evaluation, retaining null for unsupported types and groove shapes.
    let symbol = symbol.or_else(|| settings.symbol().ok());
    // Validate saved references against exact topology, never the display mesh.
    if settings.picks.values().flatten().any(|pick| pick.body.is_some()) {
        let state = s.world_state().map_err(|e| bad(CMD, e.to_string()))?;
        for (group, picks) in &settings.picks {
            for pick in picks {
                if let Some(body) = &pick.body {
                    let body = state.body(body).ok_or_else(|| bad(CMD, "picked body does not exist"))?;
                    if body.body.is_mesh() {
                        return Err(bad(CMD, "a weld topology pick requires an exact body"));
                    }
                    let exact = &body.body;
                    let face = pick.face.is_some() || (pick.edge.is_none() && ["groove", "area", "backing"].contains(&group.as_str()));
                    let count = if face { exact.face_count() } else { exact.edge_count() };
                    if pick.index.is_none_or(|index| index >= count) {
                        return Err(bad(CMD, "picked topology index does not exist"));
                    }
                }
            }
        }
    }
    if s.doc.welds.len() >= MAX_WELDS {
        return Err(bad(CMD, "too many weld graphics"));
    }
    let number = solidcraft_doc::weld::next_number(&s.doc.welds).ok_or_else(|| bad(CMD, "too many weld numbers"))?;
    if s.doc.next_item_id()? > solidcraft_doc::MAX_FEATURE_ID {
        return Err(bad(CMD, "too many document identities"));
    }
    let id = s.doc_mut().allocate_id()?;
    s.doc_mut().welds.push(WeldRecord { id, number, label: None, settings, symbol, symbol_place: None });
    serde_json::to_value(WeldCreated { id, number: format!("W{number}"), param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.delete";
    let params: WeldDeleteParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let index = s.doc.welds.iter().position(|w| w.id == params.id).ok_or_else(|| bad(CMD, "weld graphic does not exist"))?;
    let record = s.doc_mut().welds.remove(index);
    serde_json::to_value(WeldDeleted { deleted: record.id, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
fn symbol_place(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.symbol.place";
    let params: WeldSymbolPlaceParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let index = s.doc.welds.iter().position(|w| w.id == params.id).ok_or_else(|| bad(CMD, "weld graphic does not exist"))?;
    let mut place = if params.reset.unwrap_or(false) { Placement::default() } else { s.doc.welds[index].symbol_place.unwrap_or_default() };
    if params.offset.is_some() {
        place.offset = params.offset;
    }
    if params.along.is_some() {
        place.along = params.along;
    }
    place.validate().map_err(|e| bad(CMD, e))?;
    // Asking for the place it already has changes nothing (no undo step).
    let saved = (!place.is_default()).then_some(place);
    if s.doc.welds[index].symbol_place != saved {
        s.doc_mut().welds[index].symbol_place = saved;
    }
    serde_json::to_value(WeldSymbolPlaced { id: params.id, offset: place.offset, along: place.along, param_warnings: Vec::new() })
        .map_err(|e| bad(CMD, e.to_string()))
}
