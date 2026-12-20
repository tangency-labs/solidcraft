//! Welds: saved and undoable, with no timeline feature. Each weld that builds has its beads built
//! after every feature, display only (`solidcraft_doc::weld_beads`): they are not bodies.
use super::CommandSpec;
use crate::params::{bad, req_expr};
use crate::schema::weld::{
    WeldCreateParams, WeldCreated, WeldDeleteParams, WeldDeleted, WeldDesignStandard, WeldDesignStandardParams, WeldEditParams, WeldEdited,
    WeldExecutionClass, WeldExecutionClassParams, WeldSequence, WeldSequenceParams, WeldSequenceStep, WeldSizeMeasured, WeldSizeUpToParams,
    WeldStatusEntry, WeldStatusKind, WeldStatusNote, WeldStatusParams, WeldStatuses, WeldSymbolPlaceParams, WeldSymbolPlaced, WeldSymbolVisibility,
    WeldSymbolVisibilityParams,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};
use serde_json::Value;
use solidcraft_doc::expr::Kind;
use solidcraft_doc::weld::{MAX_WELDS, WeldPick, WeldRecord, WeldSettings};
use solidcraft_doc::weld_symbol_place::Placement;
const CREATE: TypedContract<WeldCreateParams> = TypedContract::new();
const DELETE: TypedContract<WeldDeleteParams> = TypedContract::new();
const EDIT: TypedContract<WeldEditParams> = TypedContract::new();
const STANDARD: TypedContract<WeldDesignStandardParams> = TypedContract::new();
const EXECUTION_CLASS: TypedContract<WeldExecutionClassParams> = TypedContract::new();
const SEQUENCE: TypedContract<WeldSequenceParams> = TypedContract::new();
const SIZE_UP_TO: TypedContract<WeldSizeUpToParams> = TypedContract::new();
const STATUS: TypedContract<WeldStatusParams> = TypedContract::new();
const SYMBOL_PLACE: TypedContract<WeldSymbolPlaceParams> = TypedContract::new();
const SYMBOL_VISIBILITY: TypedContract<WeldSymbolVisibilityParams> = TypedContract::new();
pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("weld.create", "Weld", crate::checked!("weld.create", create)).begins_edit()
        .at("WELDMENTS", "CREATE").icon("weld").contract(&CREATE).output(output_schema_for::<WeldCreated>)
        .params("weld_type: fillet|butt|edge|plug|spot|seam|stud|surfacing|tack; size?: type-specific {a,z,z1,z2,h,h2,s,d,w,t,l,e: length expr; n: positive integer}; face2?: a fillet's second half's face (flat|convex|concave) with different_halves; picks?: grouped exact references; side?: arrow|other; process?: ISO 4063 text (135, 131-D, 522+15); position?: PA..PK; quality?: e.g. ISO 5817-C; wps?, tail_text?, filler?: text; treatment?: {preheat?, pwht?: text, low_hydrogen?: bool}; ndt?: {methods: {VT|PT|MT|UT|RT: extent %}, note?}; density?, overlap?: optional expressions; spans?: {count,length_mm,pitch_mm}; symbol_standard?: iso2553_2019_a|iso2553_2019_b|aws_a2_4_2020; groove?, penetration?, root?, tack_mode?: names; root_gap?: length; add_fillet?: bool; ends?, spot_look?, reference_plane?: names; nugget_depth?: seam nugget depth, fraction of each sheet (0..1, default 0.5); symbol?: settings symbol → id, number"),
    CommandSpec::new("weld.delete", "Delete Weld", crate::checked!("weld.delete", delete))
        .icon("delete").contract(&DELETE).output(output_schema_for::<WeldDeleted>).params("id: weld graphic identity → deleted"),
    CommandSpec::new("weld.edit", "Edit Welds", crate::checked!("weld.edit", edit))
        .icon("weld").contract(&EDIT).output(output_schema_for::<WeldEdited>)
        .params("ids: weld identities (1..1000); set?: {process?, position?, quality?, wps?, filler?, tail_text?, ndt?} as weld.create takes them; clear?: names of those fields to remove → edited: ids. All welds or none, one undo step; a symbol built from a weld's settings follows them, one given its own stays"),
    CommandSpec::new("weld.execution_class", "Execution Class", crate::checked!("weld.execution_class", execution_class))
        .icon("weld").contract(&EXECUTION_CLASS).output(output_schema_for::<WeldExecutionClass>)
        .params("class?: EXC1|EXC2|EXC3|EXC4, sets the design's execution class to EN 1090-2; clear?: true removes it; neither: reads it → execution_class (null when none). The class is saved as given; nothing is derived from it"),
    CommandSpec::new("weld.standard", "Weld Standard", crate::checked!("weld.standard", standard))
        .icon("weld").contract(&STANDARD).output(output_schema_for::<WeldDesignStandard>)
        .params("standard?: iso2553_2019_a|iso2553_2019_b|aws_a2_4_2020, sets the design's weld symbol standard: every weld's symbol_standard is rewritten to it in one undo step, under AWS a fillet sized by its throat a taking the equal leg z = a·√2 (refused, naming the weld, when one has no symbol under it), a new weld takes it when it names none and is refused when it names another; clear?: true removes it, only in a design with no welds; neither: reads it → standard (null when none)"),
    CommandSpec::new("weld.sequence", "Weld Sequence", crate::checked!("weld.sequence", sequence))
        .icon("weld").contract(&SEQUENCE).output(output_schema_for::<WeldSequence>)
        .params("order?: weld identities, each once, first made first: the design's weld sequence (welds left out have no place in it; [] or clear: true removes it); neither: reads it → sequence: [{step, id, weld}] in order"),
    CommandSpec::new("weld.size_up_to", "Size Up To", crate::checked!("weld.size_up_to", size_up_to))
        .icon("weld").noundo().read_only().contract(&SIZE_UP_TO).output(output_schema_for::<WeldSizeMeasured>)
        .params("weld: weld.create's parameters (its line picks name the joint; its sizes are not read); size: z|a|z1|z2 (fillet); target: an edge, face or fixed point (a vertex) pick → value_mm, measured once, nothing saved"),
    CommandSpec::new("weld.status", "Weld Status", crate::checked!("weld.status", status))
        .icon("weld").noundo().read_only().contract(&STATUS).output(output_schema_for::<WeldStatuses>)
        .params("id?: one weld's identity (else every weld) → welds: [{id, number, status: built|no_longer_fits|lost|ambiguous|failed|suppressed, why?, notices?, size?, fits_mm?, part?, faces?, last_good_shape?: true when its bead on show is its last good shape, drawn in the error colour}], each weld found again by its picks' names on the parts as they are now; notices: a built weld's builder's words about it (a gap bridged, a leg cut short); nothing saved"),
    CommandSpec::new("weld.symbol.place", "Move Weld Symbol", crate::checked!("weld.symbol.place", symbol_place))
        .icon("move").contract(&SYMBOL_PLACE).output(output_schema_for::<WeldSymbolPlaced>)
        .params("id: weld graphic identity; offset?: [x,y,z] mm, the symbol's elbow from its arrow in the weld's frame (along the run, toward the leader's side, across both), moving with the parts; along?: 0..1, where the arrow lands along the run; reset?: bool, back to the default place first → id, offset?, along?"),
    CommandSpec::new("weld.symbol.visibility", "Show or Hide Weld Symbols", crate::checked!("weld.symbol.visibility", symbol_visibility))
        .icon("eye").contract(&SYMBOL_VISIBILITY).output(output_schema_for::<WeldSymbolVisibility>)
        .params("ids: [weld graphic identity], 1..10000, each once; visible: bool → changed: [ids whose symbol changed], visible; each weld's symbol in the 3D view on its own, beside the Weld Symbols kind's eye that shows or hides them all; one undo step, none when nothing changes"),
];
fn create(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.create";
    // Deserialize the contract even in schema-off mode: wrong types must never turn into defaults.
    let _: WeldCreateParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let (settings, symbol) = settings_from(s, CMD, p)?;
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
    // A source id names one spot in the design: existing welds stay as they are.
    if let Some((weld, source)) = solidcraft_doc::weld::source_taken(&s.doc.welds, &settings) {
        return Err(bad(CMD, format!("the source id {source} is already on a point of weld {}", weld.name())));
    }
    let number = solidcraft_doc::weld::next_number(&s.doc.welds).ok_or_else(|| bad(CMD, "too many weld numbers"))?;
    if s.doc.next_item_id()? > solidcraft_doc::MAX_FEATURE_ID {
        return Err(bad(CMD, "too many document identities"));
    }
    let id = s.doc_mut().allocate_id()?;
    s.doc_mut().welds.push(WeldRecord { id, number, label: None, settings, symbol, symbol_place: None });
    serde_json::to_value(WeldCreated { id, number: format!("W{number}"), param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// A fillet weld's size measured up to a picked edge, face or vertex (T355, the Size tab's "Up to"
/// button): once, as a number the panel writes into the size field. Nothing is saved; a refusal
/// comes back in the builder's words.
fn size_up_to(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.size_up_to";
    let _: WeldSizeUpToParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let mut weld = p.get("weld").and_then(Value::as_object).cloned().ok_or_else(|| bad(CMD, "weld must be an object"))?;
    // the weld's own sizes and symbol are not read: a size half typed never stops the measure
    weld.remove("size");
    weld.remove("symbol");
    let (settings, _) = settings_from(s, CMD, &Value::Object(weld))?;
    let key = p.get("size").and_then(Value::as_str).ok_or_else(|| bad(CMD, "size must be a size name"))?;
    let mut target = p.get("target").cloned().ok_or_else(|| bad(CMD, "target is required"))?;
    exact_coordinates(CMD, &mut target)?;
    let target: WeldPick = serde_json::from_value(target).map_err(|e| bad(CMD, e.to_string()))?;
    let state = s.world_state().map_err(|e| bad(CMD, e.to_string()))?;
    let mut names: Vec<&str> = settings.picks.values().flatten().chain([&target]).filter_map(|pick| pick.body.as_deref()).collect();
    names.sort_unstable();
    names.dedup();
    let mut parts = Vec::new();
    for name in names {
        let body = state.body(name).ok_or_else(|| bad(CMD, "picked body does not exist"))?;
        parts.push((name, &body.body));
    }
    let value_mm = solidcraft_doc::weld_build::size_up_to(&settings, &parts, key, &target).map_err(|e| bad(CMD, e.to_string()))?;
    serde_json::to_value(WeldSizeMeasured { value_mm, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// Where the design's welds stand with their parts as they are now (T80): each found again by its
/// picks' names on the final model and built there ([`solidcraft_doc::weld_follow::follow_document`]),
/// on a copy of the design: nothing is saved, the bodies built are dropped.
fn status(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.status";
    let params: WeldStatusParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let mut doc = (*s.doc).clone();
    if let Some(id) = params.id {
        let record = doc.welds.iter().find(|w| w.id == id).cloned().ok_or_else(|| bad(CMD, "weld graphic does not exist"))?;
        doc.welds = vec![record];
    }
    let welds = statuses_of(s, doc, CMD)?;
    serde_json::to_value(WeldStatuses { welds, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}

/// Where each weld of `doc` (the session's design, or a copy holding some of its welds) stands
/// with its parts as they are now, in `doc`'s order: weld.status's entries, read by `weld.export`
/// too. Built on `doc`, which is dropped.
pub(crate) fn statuses_of(s: &Session, mut doc: solidcraft_doc::Document, cmd: &str) -> Result<Vec<WeldStatusEntry>> {
    use solidcraft_doc::weld_follow::{WeldStatus, follow_document};
    let state = s.world_state().map_err(|e| bad(cmd, e.to_string()))?;
    let numbers: Vec<u32> = doc.welds.iter().map(|w| w.number).collect();
    let welds = follow_document(&mut doc, &state)
        .into_iter()
        .zip(numbers)
        .map(|(w, number)| {
            let mut entry = WeldStatusEntry {
                id: w.id,
                number: format!("W{number}"),
                status: WeldStatusKind::Built,
                why: None,
                notices: Vec::new(),
                size: None,
                fits_mm: None,
                part: None,
                faces: Vec::new(),
                notes: Vec::new(),
                last_good_shape: false,
            };
            entry.last_good_shape = !matches!(w.status, WeldStatus::Built) && s.model.weld_shows_last_good(w.id);
            match w.status {
                WeldStatus::Built => {
                    let notices = w.built.map(|b| b.notices).unwrap_or_default();
                    entry.notices = notices.iter().map(ToString::to_string).collect();
                    entry.notes = notices
                        .iter()
                        .filter_map(solidcraft_doc::weld_build::WeldNotice::told)
                        .map(|t| WeldStatusNote {
                            code: t.code.to_owned(),
                            values: t.values.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
                            words: t.words.into_iter().map(|(k, v)| (k.to_owned(), v)).collect(),
                        })
                        .collect();
                }
                WeldStatus::NoLongerFits { why, size, fits } => {
                    (entry.status, entry.why, entry.size, entry.fits_mm) =
                        (WeldStatusKind::NoLongerFits, Some(why), Some(size.to_owned()), Some(fits));
                }
                WeldStatus::Lost(why) => (entry.status, entry.why) = (WeldStatusKind::Lost, Some(why)),
                WeldStatus::Ambiguous { why, part, faces } => {
                    (entry.status, entry.why, entry.part, entry.faces) = (WeldStatusKind::Ambiguous, Some(why), Some(part), faces);
                }
                WeldStatus::Failed(why) => (entry.status, entry.why) = (WeldStatusKind::Failed, Some(why)),
                WeldStatus::Suppressed(why) => (entry.status, entry.why) = (WeldStatusKind::Suppressed, Some(why)),
            }
            entry
        })
        .collect();
    Ok(welds)
}
/// A pick's point, edge and face coordinates, given as weld.create takes them, as `[x, y, z]`.
fn exact_coordinates(cmd: &str, item: &mut Value) -> Result<()> {
    for key in ["point", "edge", "face"] {
        if let Some(value) = item.get_mut(key).filter(|v| !v.is_null()) {
            let p = crate::params::vec3(value).ok_or_else(|| bad(cmd, "invalid pick coordinates"))?;
            *value = serde_json::json!([p.x, p.y, p.z]);
        }
    }
    Ok(())
}
/// The weld settings `p` describes (weld.create's parameters), its expressions evaluated and
/// validated, and the symbol it gives or its settings build.
fn settings_from(s: &Session, cmd: &str, p: &Value) -> Result<(WeldSettings, Option<solidcraft_feature_weld::symbol_drawing::Weld>)> {
    let mut raw = p.as_object().cloned().ok_or_else(|| bad(cmd, "parameters must be an object"))?;
    let symbol = raw
        .remove("symbol")
        .filter(|v| !v.is_null())
        .map(serde_json::from_value::<solidcraft_feature_weld::symbol_drawing::Weld>)
        .transpose()
        .map_err(|e| bad(cmd, e.to_string()))?;
    if let Some(symbol) = &symbol {
        symbol.validate().map_err(|e| bad(cmd, e.to_string()))?;
    }
    // Optional null has the same meaning as omission in the contract.
    raw.retain(|_, v| !v.is_null());
    if let Some(picks) = raw.get_mut("picks") {
        let groups = picks.as_object_mut().ok_or_else(|| bad(cmd, "picks must be grouped lists"))?;
        let mut total = 0usize;
        for group in groups.values_mut() {
            let items = group.as_array_mut().ok_or_else(|| bad(cmd, "a pick group must be a list"))?;
            total = total.saturating_add(items.len());
            if total > solidcraft_doc::weld::MAX_PICKS {
                return Err(bad(cmd, "too many weld picks"));
            }
            for item in items {
                exact_coordinates(cmd, item)?;
            }
        }
    }
    // Omitted sizes use just the chosen type's basic fields, never the fillet default.
    if !raw.contains_key("size") {
        let sizes = match raw.get("weld_type").and_then(Value::as_str) {
            Some("butt") => serde_json::json!({"h":1}),
            // an edge weld's width only when asked: without it the cap spans the stack
            Some("edge") => serde_json::json!({}),
            Some("seam") => serde_json::json!({"w":6}),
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
    // A weld that names no standard takes the design's; one that names another is refused: a
    // design has one weld standard and every weld follows it (W42, AlexanderMech's review).
    if let Some(standard) = &s.doc.weld_standard {
        match raw.get("symbol_standard").and_then(Value::as_str) {
            None => {
                raw.insert("symbol_standard".into(), Value::String(standard.clone()));
            }
            Some(given) if given != standard => {
                return Err(bad(
                    cmd,
                    format!("the design's weld standard is {standard}: every weld follows it (weld.standard changes it for all welds)"),
                ));
            }
            Some(_) => {}
        }
    }
    if !raw.contains_key("face") && raw.get("weld_type").and_then(Value::as_str).is_some_and(|t| matches!(t, "butt" | "plug")) {
        raw.insert("face".into(), serde_json::json!("flat"));
    }
    if let Some(size) = raw.get("size") {
        let values = size.as_object().ok_or_else(|| bad(cmd, "size must be an object"))?;
        if values.len() > solidcraft_doc::weld::SIZE_KEYS.len() {
            return Err(bad(cmd, "too many size fields"));
        }
        let mut evaluated = serde_json::Map::new();
        for key in values.keys() {
            let expr = req_expr(cmd, size, key)?;
            let value = s.doc.eval(&expr, if key == "n" { Kind::Unitless } else { Kind::Length }).map_err(|e| bad(cmd, e.to_string()))?;
            evaluated.insert(key.clone(), serde_json::json!(value));
        }
        raw.insert("size".into(), Value::Object(evaluated));
    }
    if let Some(spans) = raw.get_mut("spans") {
        for key in ["length_mm", "pitch_mm"] {
            let expr = req_expr(cmd, spans, key)?;
            let value = s.doc.eval(&expr, Kind::Length).map_err(|e| bad(cmd, e.to_string()))?;
            spans[key] = serde_json::json!(value);
        }
    }
    if raw.contains_key("density") {
        let expr = req_expr(cmd, p, "density")?;
        let value = s.doc.eval(&expr, Kind::Unitless).map_err(|e| bad(cmd, e.to_string()))?;
        raw.insert("density".into(), serde_json::json!(value));
    }
    if raw.contains_key("overlap") {
        let expr = req_expr(cmd, p, "overlap")?;
        let value = s.doc.eval(&expr, Kind::Length).map_err(|e| bad(cmd, e.to_string()))?;
        raw.insert("overlap".into(), serde_json::json!(value));
    }
    if raw.contains_key("root_gap") {
        let expr = req_expr(cmd, p, "root_gap")?;
        let value = s.doc.eval(&expr, Kind::Length).map_err(|e| bad(cmd, e.to_string()))?;
        raw.insert("root_gap".into(), serde_json::json!(value));
    }
    let settings: WeldSettings = serde_json::from_value(Value::Object(raw)).map_err(|e| bad(cmd, e.to_string()))?;
    settings.validate().map_err(|e| bad(cmd, e))?;
    // The form may contain expressions it cannot evaluate locally. Build the same supported
    // symbol after evaluation, retaining null for unsupported types and groove shapes.
    let symbol = symbol.or_else(|| settings.symbol().ok());
    Ok((settings, symbol))
}
fn delete(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.delete";
    let params: WeldDeleteParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let index = s.doc.welds.iter().position(|w| w.id == params.id).ok_or_else(|| bad(CMD, "weld graphic does not exist"))?;
    let record = s.doc_mut().welds.remove(index);
    // A deleted weld leaves the sequence; the welds after it move up a step.
    if s.doc.weld_sequence.contains(&record.id) {
        s.doc_mut().weld_sequence.retain(|id| *id != record.id);
    }
    // The deleted weld's id leaves the hidden list, as a deleted joint's does.
    s.visibility.hidden_weld_symbols.retain(|h| *h != record.id);
    serde_json::to_value(WeldDeleted { deleted: record.id, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// The design's weld symbol standard (#24180 W42): set, cleared or read. One standard per design:
/// setting or changing it rewrites every weld's `symbol_standard` to it, in the same undo step,
/// because ISO 2553:2019 (4.7.2.1, Table 5) marks the side differently in system A and B, so a
/// drawing that mixes them misreads. Every weld switches or none does: one whose symbol has no
/// callout under the new standard refuses the switch, named. Clearing is allowed only in a
/// design with no welds, so standards never mix. Setting the standard it already has, or reading
/// it, changes nothing (no undo step).
fn standard(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_doc::weld::SYMBOL_STANDARDS;
    const CMD: &str = "weld.standard";
    let params: WeldDesignStandardParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let standard = match (params.standard, params.clear.unwrap_or(false)) {
        (Some(_), true) => return Err(bad(CMD, "give standard or clear, not both")),
        (Some(name), false) if SYMBOL_STANDARDS.contains(&name.as_str()) => Some(name),
        (Some(_), false) => return Err(bad(CMD, "standard must be iso2553_2019_a, iso2553_2019_b or aws_a2_4_2020")),
        (None, true) => None,
        (None, false) => s.doc.weld_standard.clone(),
    };
    if s.doc.weld_standard != standard {
        // Cleared with welds in it, new welds would take the preference while the old ones keep
        // theirs: the standards would mix.
        if standard.is_none() && !s.doc.welds.is_empty() {
            return Err(bad(CMD, "the weld standard is cleared only in a design with no welds: every weld follows it"));
        }
        // Every weld updates or none does, in this one undo step: under AWS a fillet sized by its
        // throat takes the equal leg of that throat (AWS calls a fillet out by its leg), and one
        // whose symbol still has no form under the new standard refuses the switch, named.
        if let Some(name) = &standard {
            let mut welds = s.doc.welds.clone();
            for weld in &mut welds {
                weld.settings.symbol_standard = name.clone();
                if name == "aws_a2_4_2020" {
                    // a symbol built from the settings follows them, as weld.edit's does; one the
                    // weld was given stays
                    let built = weld.symbol.is_some() && weld.symbol == weld.settings.symbol().ok();
                    by_leg(&mut weld.settings);
                    if built {
                        weld.symbol = weld.settings.symbol().ok();
                    }
                }
            }
            if let Some(why) = no_form_under(&welds, name) {
                return Err(bad(CMD, why));
            }
            s.doc_mut().welds = welds;
        }
        s.doc_mut().weld_standard = standard.clone();
    }
    serde_json::to_value(WeldDesignStandard { standard, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// A fillet sized by its throat `a` sized instead by the equal leg the kernel builds for that
/// throat between faces at a right angle (z = a·√2), the same bead at 90°; other welds and
/// fillets already sized by their leg are left alone. Its own size meaning is the symbol's when the
/// weld has none of its own.
fn by_leg(settings: &mut solidcraft_doc::weld::WeldSettings) {
    use solidcraft_kernel::bead::{self, Size};
    if settings.weld_type != "fillet" || settings.size_by_leg || settings.size.contains_key("s") {
        return;
    }
    let Some(&a) = settings.size.get("a") else { return };
    let Some(([leg, _], _)) = bead::legs_and_throat(Size::Throat(a), std::f64::consts::FRAC_PI_2, 0.0) else { return };
    settings.size.remove("a");
    settings.size.insert("z".into(), leg);
    settings.size_by_leg = true;
}
/// The first weld of `welds` whose symbol has no callout under the standard `name`, in words:
/// its number and the drawing's reason. `None` when every weld can be drawn under it.
fn no_form_under(welds: &[solidcraft_doc::weld::WeldRecord], name: &str) -> Option<String> {
    use solidcraft_feature_weld::symbol_drawing::{Convention, IdentificationLine, Style};
    let convention = match name {
        "aws_a2_4_2020" => Convention::AwsA2_4_2020,
        "iso2553_2019_b" => Convention::Iso2553_2019B,
        _ => Convention::Iso2553_2019A { identification: IdentificationLine::Above },
    };
    welds.iter().find_map(|w| {
        let symbol = w.symbol.clone().or_else(|| w.settings.symbol().ok())?;
        let drawn = symbol.draw(convention, Style::default(), |v| Ok((format!("{v}"), v)), |text, h| text.chars().count() as f64 * h * 0.6);
        drawn.err().map(|why| {
            let label = w.label.clone().unwrap_or_else(|| format!("W{}", w.number));
            format!("{label} has no symbol under {name} ({why}): give it a size that standard draws, then switch")
        })
    })
}
/// The design's weld sequence (#24180 W55): set, cleared or read. Setting the order it already has
/// changes nothing (no undo step).
fn sequence(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.sequence";
    let params: WeldSequenceParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let order = match (params.order, params.clear.unwrap_or(false)) {
        (Some(_), true) => return Err(bad(CMD, "give order or clear, not both")),
        (Some(order), false) => {
            let mut seen = std::collections::BTreeSet::new();
            for id in &order {
                if !s.doc.welds.iter().any(|w| w.id == *id) {
                    return Err(bad(CMD, format!("weld {id} does not exist")));
                }
                if !seen.insert(*id) {
                    return Err(bad(CMD, format!("weld {id} is in the order twice")));
                }
            }
            order
        }
        (None, true) => Vec::new(),
        (None, false) => s.doc.weld_sequence.clone(),
    };
    if s.doc.weld_sequence != order {
        s.doc_mut().weld_sequence.clone_from(&order);
    }
    // A saved id whose weld is gone (an older file) is skipped, not shown.
    let sequence = order
        .iter()
        .filter_map(|id| s.doc.welds.iter().find(|w| w.id == *id))
        .zip(1u32..)
        .map(|(w, step)| WeldSequenceStep { step, id: w.id, weld: w.name() })
        .collect();
    serde_json::to_value(WeldSequence { sequence, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// The manufacturing data fields [`edit`] sets or clears on several welds at once.
const EDITABLE: &[&str] = &["process", "position", "quality", "wps", "filler", "tail_text", "ndt"];
/// Edit the manufacturing data of several welds at once (#24180 W65): every weld or none, in one
/// undo step. Each weld's settings are checked as weld.create checks them. A symbol that was built
/// from the weld's settings is built again from the new ones; one the weld was given stays.
fn edit(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.edit";
    let params: WeldEditParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    if params.ids.is_empty() || params.ids.len() > MAX_WELDS {
        return Err(bad(CMD, "ids must name 1 to 1000 welds"));
    }
    let set = params.set.unwrap_or_default();
    let unknown = set.keys().chain(params.clear.iter()).find(|k| !EDITABLE.contains(&k.as_str()));
    if let Some(key) = unknown {
        return Err(bad(CMD, format!("`{key}` cannot be edited here; editable: {}", EDITABLE.join(", "))));
    }
    if let Some(key) = params.clear.iter().find(|k| set.contains_key(k.as_str())) {
        return Err(bad(CMD, format!("`{key}` is both set and cleared")));
    }
    if set.is_empty() && params.clear.is_empty() {
        return Err(bad(CMD, "give set or clear"));
    }
    let mut edited: Vec<(usize, WeldSettings, Option<solidcraft_feature_weld::symbol_drawing::Weld>)> = Vec::new();
    for (n, id) in params.ids.iter().enumerate() {
        if params.ids[..n].contains(id) {
            return Err(bad(CMD, format!("weld {id} is given twice")));
        }
        let index = s.doc.welds.iter().position(|w| w.id == *id).ok_or_else(|| bad(CMD, format!("weld {id} does not exist")))?;
        let record = &s.doc.welds[index];
        let mut raw = serde_json::to_value(&record.settings).map_err(|e| bad(CMD, e.to_string()))?;
        let fields = raw.as_object_mut().ok_or_else(|| bad(CMD, "weld settings are not an object"))?;
        for key in &params.clear {
            fields.remove(key);
        }
        for (key, value) in &set {
            if value.is_null() {
                fields.remove(key);
            } else {
                fields.insert(key.clone(), value.clone());
            }
        }
        let name = record.name();
        let settings: WeldSettings = serde_json::from_value(raw).map_err(|e| bad(CMD, format!("{name}: {e}")))?;
        settings.validate().map_err(|e| bad(CMD, format!("{name}: {e}")))?;
        let built = record.symbol.is_some() && record.symbol == record.settings.symbol().ok();
        let symbol = if built { settings.symbol().ok() } else { record.symbol.clone() };
        edited.push((index, settings, symbol));
    }
    let changed: Vec<_> = edited.into_iter().filter(|(i, settings, _)| s.doc.welds[*i].settings != *settings).collect();
    if !changed.is_empty() {
        let doc = s.doc_mut();
        for (index, settings, symbol) in changed {
            doc.welds[index].settings = settings;
            doc.welds[index].symbol = symbol;
        }
    }
    serde_json::to_value(WeldEdited { edited: params.ids, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
/// The design's execution class to EN 1090-2 (#24180 W43): set, cleared or read. Setting the class
/// it already has changes nothing (no undo step).
fn execution_class(s: &mut Session, p: &Value) -> Result<Value> {
    use solidcraft_doc::weld::ExecutionClass;
    const CMD: &str = "weld.execution_class";
    let params: WeldExecutionClassParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    let class = match (params.class.as_deref(), params.clear.unwrap_or(false)) {
        (Some(_), true) => return Err(bad(CMD, "give class or clear, not both")),
        (Some(name), false) => Some(ExecutionClass::named(name).ok_or_else(|| bad(CMD, "class must be EXC1, EXC2, EXC3 or EXC4"))?),
        (None, true) => None,
        (None, false) => s.doc.weld_execution_class,
    };
    if s.doc.weld_execution_class != class {
        s.doc_mut().weld_execution_class = class;
    }
    serde_json::to_value(WeldExecutionClass { execution_class: class.map(|c| c.name().to_owned()), param_warnings: Vec::new() })
        .map_err(|e| bad(CMD, e.to_string()))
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

/// Most welds one call shows or hides.
const MAX_VISIBILITY_IDS: usize = 10_000;
fn symbol_visibility(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "weld.symbol.visibility";
    let params: WeldSymbolVisibilityParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    if params.ids.is_empty() || params.ids.len() > MAX_VISIBILITY_IDS {
        return Err(bad(CMD, format!("`ids` must list 1..{MAX_VISIBILITY_IDS} welds")));
    }
    let mut ids: Vec<u64> = Vec::with_capacity(params.ids.len());
    // The ids and the hidden list go into sets once, so the checks stay flat for many ids (#29397).
    let mut seen: std::collections::HashSet<u64> = std::collections::HashSet::with_capacity(params.ids.len());
    for id in &params.ids {
        if !s.doc.welds.iter().any(|w| w.id == *id) {
            return Err(bad(CMD, format!("weld graphic {id} does not exist")));
        }
        if !seen.insert(*id) {
            return Err(bad(CMD, format!("weld graphic {id} is listed twice")));
        }
        ids.push(*id);
    }
    // Hidden symbols live in the design's visibility list, as hidden joints do (`browser.visibility`):
    // saved with the design, undone as a step of its own, and the welds themselves are untouched.
    let list = &mut s.visibility.hidden_weld_symbols;
    let mut changed = Vec::new();
    if params.visible {
        // Asking for the state it already has leaves the list exactly as it was: no reordering,
        // so a redundant show is no change at all (no undo step, no unsaved changes).
        let asked: std::collections::HashSet<u64> = seen.iter().copied().collect();
        list.retain(|id| {
            if asked.contains(id) {
                changed.push(*id);
                false
            } else {
                true
            }
        });
    } else {
        let mut hidden: std::collections::HashSet<u64> = list.iter().copied().collect();
        for id in &ids {
            if hidden.insert(*id) {
                list.push(*id);
                changed.push(*id);
            }
        }
    }
    serde_json::to_value(WeldSymbolVisibility { changed, visible: params.visible, param_warnings: Vec::new() }).map_err(|e| bad(CMD, e.to_string()))
}
