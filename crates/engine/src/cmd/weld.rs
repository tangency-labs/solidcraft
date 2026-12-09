//! Welds: saved and undoable, with no timeline feature or body; the view draws their beads
//! ([`crate::weld_beads`]).
use super::CommandSpec;
use crate::params::{bad, req_expr};
use crate::schema::weld::{WeldCreateParams, WeldCreated, WeldDeleteParams, WeldDeleted};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};
use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::weld::{MAX_WELDS, WeldRecord, WeldSettings};
const CREATE: TypedContract<WeldCreateParams> = TypedContract::new();
const DELETE: TypedContract<WeldDeleteParams> = TypedContract::new();
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("weld.create", "Weld", crate::checked!("weld.create", create)).begins_edit()
        .at("WELDMENTS", "CREATE").icon("weld").contract(&CREATE).output(output_schema_for::<WeldCreated>)
        .params("weld_type: fillet|butt|edge|plug|spot|seam|stud|surfacing|tack; replace?: weld id an edit replaces; size?: type-specific {a,z,z1,z2,h,s,d,w,t,l,e: length expr; n: positive integer}; picks?: grouped exact references; side?: arrow|other; process?: ISO 4063 text (135, 131-D, 522+15); position?: PA..PK; quality?: e.g. ISO 5817-C; wps?, tail_text?, filler?: text; ndt?: {methods: {VT|PT|MT|UT|RT: extent %}, note?}; density?, overlap?: optional expressions; spans?: {count,length_mm,pitch_mm}; symbol_standard?: iso2553_2019_a|iso2553_2019_b|aws_a2_4_2020; groove?, penetration?, root?, tack_mode?: names; root_gap?: length; add_fillet?: bool; ends?, last_end?, spot_look?, reference_plane?: names; symbol?: settings symbol → id, number"),
    CommandSpec::new("weld.delete", "Delete Weld", crate::checked!("weld.delete", delete))
        .icon("delete").contract(&DELETE).output(output_schema_for::<WeldDeleted>).params("id: weld graphic identity → deleted"),
];
/// What a symbol drawing saves with a weld.
type Symbol = solidcraft_feature_weld::symbol_drawing::Weld;

fn create(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.create";
    let (settings, symbol, replace) = parse(s, p)?;
    create_parsed(s, settings, symbol, replace)
}

/// The weld settings `weld.create` with `p` saves (sizes evaluated, checked), without building
/// its bead: the Weld panel's preview builds them as it is filled in.
pub(crate) fn settings_of(s: &Session, p: &Value) -> Result<WeldSettings> {
    parse(s, p).map(|(settings, ..)| settings)
}

/// `p` as weld.create's settings, its symbol and the weld it replaces.
fn parse(s: &Session, p: &Value) -> Result<(WeldSettings, Option<Symbol>, Option<u64>)> {
    const CMD: &str = "weld.create";
    // Deserialize the contract even in schema-off mode: wrong types must never turn into defaults.
    let _: WeldCreateParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let mut raw = p.as_object().cloned().ok_or_else(|| bad(CMD, "parameters must be an object"))?;
    let symbol = raw
        .remove("symbol")
        .filter(|v| !v.is_null())
        .map(serde_json::from_value::<Symbol>)
        .transpose()
        .map_err(|e| bad(CMD, e.to_string()))?;
    if let Some(symbol) = &symbol {
        symbol.validate().map_err(|e| bad(CMD, e.to_string()))?;
    }
    // Optional null has the same meaning as omission in the contract.
    raw.retain(|_, v| !v.is_null());
    let replace = raw.remove("replace").and_then(|v| v.as_u64());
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
    if let Some(extent) = raw.get_mut("extent") {
        let pair = extent.as_array().filter(|a| a.len() == 2).ok_or_else(|| bad(CMD, "extent must be [start, length]"))?;
        let mut mm = Vec::new();
        for (key, value) in ["extent start", "extent length"].into_iter().zip(pair) {
            let expr = req_expr(CMD, &serde_json::json!({ key: value }), key)?;
            mm.push(s.doc.eval(&expr, Kind::Length).map_err(|e| bad(CMD, e.to_string()))?);
        }
        *extent = serde_json::json!(mm);
    }
    if let Some(sections) = raw.get_mut("sections").and_then(Value::as_array_mut) {
        for section in sections {
            for key in ["start", "length"] {
                if section.get(key).is_some() {
                    let value = s.doc.eval(&req_expr(CMD, section, key)?, Kind::Length).map_err(|e| bad(CMD, e.to_string()))?;
                    section[key] = serde_json::json!(value);
                }
            }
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
    Ok((settings, symbol, replace))
}

fn create_parsed(s: &mut Session, mut settings: WeldSettings, symbol: Option<Symbol>, replace: Option<u64>) -> Result<Value> {
    const CMD: &str = "weld.create";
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
    // A weld placed on the model must build: one whose bead cannot is refused, never saved. A weld
    // without picks is a symbol only.
    let mut placed = None;
    if settings.picks.values().any(|group| !group.is_empty()) {
        let state = s.world_state().map_err(|e| bad(CMD, e.to_string()))?;
        // the bead the weld tool previewed for exactly this weld on this model is placed as it
        // is: building it again here would hold the window for as long as the preview took
        // (either way the weld keeps the start its From/To or intermittent lengths chose, T345)
        let beads = match s.previewed_weld_beads(&settings, &state) {
            Some((beads, start)) => {
                if let Some(start) = start {
                    settings.picks.entry("start".into()).or_insert(start);
                }
                beads
            }
            None => {
                let parts: Vec<(&str, &solidcraft_doc::kernel::Body)> = state.bodies.iter().map(|b| (b.name.as_str(), &b.body)).collect();
                crate::weld_beads::build_saving_start(&mut settings, &parts).map_err(|why| bad(CMD, why))?
            }
        };
        placed = Some((state.clone(), beads));
    }
    if let Some(old) = replace {
        let at = s.doc.welds.iter().position(|w| w.id == old).ok_or_else(|| bad(CMD, "the weld to replace does not exist"))?;
        let weld = &mut s.doc_mut().welds[at];
        (weld.settings, weld.symbol) = (settings, symbol);
        let (id, number) = (weld.id, weld.number);
        if let Some((world, beads)) = placed {
            s.keep_weld_beads(id, &world, beads);
        }
        return serde_json::to_value(WeldCreated { id, number: format!("W{number}"), param_warnings: Vec::new() })
            .map_err(|e| bad(CMD, e.to_string()));
    }
    if s.doc.welds.len() >= MAX_WELDS {
        return Err(bad(CMD, "too many weld graphics"));
    }
    let number = solidcraft_doc::weld::next_number(&s.doc.welds).ok_or_else(|| bad(CMD, "too many weld numbers"))?;
    if s.doc.next_item_id()? > solidcraft_doc::MAX_FEATURE_ID {
        return Err(bad(CMD, "too many document identities"));
    }
    let id = s.doc_mut().allocate_id()?;
    s.doc_mut().welds.push(WeldRecord { id, number, label: None, settings, symbol });
    if let Some((world, beads)) = placed {
        s.keep_weld_beads(id, &world, beads);
    }
    serde_json::to_value(WeldCreated { id, number: format!("W{number}"), param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.delete";
    let params: WeldDeleteParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let index = s.doc.welds.iter().position(|w| w.id == params.id).ok_or_else(|| bad(CMD, "weld graphic does not exist"))?;
    let record = s.doc_mut().welds.remove(index);
    serde_json::to_value(WeldDeleted { deleted: record.id, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
