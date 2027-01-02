//! Configurations: the design's configuration table (rows of parameter values and feature
//! suppressions) and switching between its rows.

use std::collections::{BTreeMap, BTreeSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Weak};

use serde_json::{Value, json};
use solidcraft_doc::config::{Column, ConfigRow, MAX_COLUMNS, RowKey, RuleEffect, RuleTrace};
use solidcraft_doc::ids::ObjectId;
use solidcraft_doc::{DEFAULT_MATERIAL, Document};

use super::CommandSpec;
use crate::params::{bad, bool_, str_, string_list};
use crate::schema::config::{
    ConfigActivateParams, ConfigActivation, ConfigActivationOutput, ConfigActivationSummary, ConfigColumnParams, ConfigConfigureParams,
    ConfigRebuildAll, ConfigRebuildAllParams, ConfigRowEditParams, ConfigRowParams, ConfigRowReply, ConfigRowSummary, ConfigRuleParams, ConfigTable,
    ConfigTableOutput, ConfigTableParams, ConfigTableReadParams, ConfigTableReply, ConfigTableRow, ConfigTableSummary, ConfigTarget, ConfigUpdate,
    ConfigUpdateParams, RowProblems, RowReplyKind,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Session};

const TABLE_CONTRACT: TypedContract<ConfigTableParams> = TypedContract::new();
const TABLE_READ_CONTRACT: TypedContract<ConfigTableReadParams> = TypedContract::new();
const ACTIVATE_CONTRACT: TypedContract<ConfigActivateParams> = TypedContract::new();
const ROW_CONTRACT: TypedContract<ConfigRowParams> = TypedContract::new();
const CONFIGURE_CONTRACT: TypedContract<ConfigConfigureParams> = TypedContract::new();
const COLUMN_CONTRACT: TypedContract<ConfigColumnParams> = TypedContract::new();
const ROW_EDIT_CONTRACT: TypedContract<ConfigRowEditParams> = TypedContract::new();
const RULE_CONTRACT: TypedContract<ConfigRuleParams> = TypedContract::new();
const UPDATE_CONTRACT: TypedContract<ConfigUpdateParams> = TypedContract::new();
const REBUILD_ALL_CONTRACT: TypedContract<ConfigRebuildAllParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("config.configure", "Configure", crate::checked!("config.configure", configure))
        .at("SOLID", "CONFIGURE")
        .icon("params")
        .contract(&CONFIGURE_CONTRACT)
        .output(output_schema_for::<ConfigTableReply>)
        .params(
        "params?: [parameter names]; features?: [feature names or ids]; joints?: [joint ids or names]; occurrences?: [placement ids]; materials?: [body names]; appearances?: [body names]; folders?: [folder ids or names]; welds?: [weld ids] (columns to add; with no rows yet, a \"Default\" row takes the current values)",
    ),
    CommandSpec::new("config.table", "Display Configuration Table", crate::checked!("config.table", show_table))
        .at("SOLID", "CONFIGURE")
        .icon("configuration_table")
        .noundo()
        .contract(&TABLE_READ_CONTRACT)
        .output(output_schema_for::<ConfigTableOutput>)
        .params("reply?: full (default, the whole table) or short (column keys, row ids and names, row_count and active row); in the full table a row not built since the design or its cells last changed has unchecked: true"),
    CommandSpec::new("config.column", "Configuration Column", crate::checked!("config.column", column))
        .icon("configuration_table")
        .contract(&COLUMN_CONTRACT)
        .output(output_schema_for::<ConfigTableReply>)
        .params("param? | feature? | joint? | occurrence? (id) | material? | appearance? | folder? (target name or id) | weld? (weld id); delete?: bool"),
    CommandSpec::new("config.row", "Configuration Row", crate::checked!("config.row", row))
        .icon("configuration_table")
        .contract(&ROW_EDIT_CONTRACT)
        .output(output_schema_for::<crate::schema::config::ConfigRowOutput>)
        .params(
        "name (a row's name, or its id from config.table); from? (row to copy, by name or id; default current values); values?: {column key: expression, suppression, material name, appearance name or Look object}; rename?; index? (move the row to this place, 0 = first); delete?: bool; reply?: full (default, the whole table) or short (the row only)"
    ),
    CommandSpec::new("config.activate", "Activate Configuration", crate::checked!("config.activate", activate))
        .icon("activate")
        .contract(&ACTIVATE_CONTRACT)
        .output(output_schema_for::<ConfigActivationOutput>)
        .params("row: a row's name, or its id from config.table — sets its parameter values and suppressions; feature failures are listed in errors; refuse_failures?: true to refuse a failing row; reply?: full (default) or short (active row, row_count, errors, row diagnostics and created/changed/removed body names)"),
    CommandSpec::new("config.update_from_design", "Update Configuration from Design", crate::checked!("config.update_from_design", update_from_design))
        .icon("configuration_table")
        .contract(&UPDATE_CONTRACT)
        .output(output_schema_for::<ConfigUpdate>)
        .params(
            "row?: a row's name, or its id from config.table (default: the active row) — sets its cells to the design's current values and makes it the active row; only the table's columns, other changes are listed in not_captured",
        ),
    CommandSpec::new("config.preview", "Preview Configuration", crate::checked!("config.preview", preview))
        .icon("eye")
        .noundo()
        .contract(&ROW_CONTRACT)
        .output(output_schema_for::<ConfigActivation>)
        .params("row: a row's name, or its id from config.table — validates a rebuild without changing the design or history"),
    CommandSpec::new("config.rebuild_all", "Rebuild All Configurations", crate::checked!("config.rebuild_all", rebuild_all))
        .icon("compute")
        .noundo()
        .contract(&REBUILD_ALL_CONTRACT)
        .output(output_schema_for::<ConfigRebuildAll>)
        .params("→ the table, each row with what fails to rebuild in it (failures), features built with warnings (warnings) and unsolved sketches (sketches), how many rows fail (failed) and how many only warn (warned); the design and history are unchanged"),
    CommandSpec::new("config.rule", "Configuration Rule", crate::checked!("config.rule", rule))
        .icon("configuration_table")
        .contract(&RULE_CONTRACT)
        .output(output_schema_for::<ConfigTableReply>)
        .params(
        "rule?: {id,name,enabled,condition,effect}; rules?: [rule…] (added or replaced together, then the rows checked once); id? + delete?; id? + index? (ordered move)",
    ),
    CommandSpec::new("config.rules", "Configuration Rules", crate::checked!("config.rules", show))
        .icon("list")
        .noundo()
        .contract(&TABLE_CONTRACT)
        .output(output_schema_for::<ConfigTableReply>)
        .params("ordered typed rules, rows and active state"),
];

fn folder_id(s: &Session, value: &Value, cmd: &str) -> Result<ObjectId> {
    if let Some(id) = value.as_u64().map(ObjectId::numbered) {
        return s.doc.timeline_group(id).map(|_| id).ok_or_else(|| bad(cmd, format!("no timeline folder {id}")));
    }
    let Some(name) = value.as_str().filter(|n| !n.is_empty()) else {
        return Err(bad(cmd, "folder name or ID required"));
    };
    let matches: Vec<ObjectId> = s.doc.timeline_groups.iter().filter(|g| g.name == name).map(|g| g.id).collect();
    match matches.as_slice() {
        [] => Err(bad(cmd, format!("no timeline folder `{name}`"))),
        [id] => Ok(*id),
        many => {
            let ids = many.iter().map(ObjectId::to_string).collect::<Vec<_>>().join(", ");
            Err(bad(cmd, format!("several timeline folders are named `{name}` (ids: {ids}); give the folder id")))
        }
    }
}

fn column_of(s: &Session, p: &Value, cmd: &str) -> Result<Column> {
    const TARGETS: &[&str] =
        &["param", "feature", "joint", "occurrence", "material", "appearance", "component_appearance", "face_appearance", "folder", "weld"];
    if TARGETS.iter().filter(|k| p.get(**k).is_some()).count() != 1 {
        let named = TARGETS.iter().map(|k| format!("`{k}`")).collect::<Vec<_>>();
        let mut message = format!("give exactly one configuration target: {} or {}", named[..named.len() - 1].join(", "), named[named.len() - 1]);
        // A key that is no target and no other parameter is likely a misspelt one: name it.
        let unknown: Vec<String> = p
            .as_object()
            .into_iter()
            .flat_map(|o| o.keys())
            .filter(|k| !TARGETS.contains(&k.as_str()) && *k != "delete")
            .map(|k| format!("`{k}`"))
            .collect();
        if !unknown.is_empty() {
            let are = if unknown.len() == 1 { "is not a parameter" } else { "are not parameters" };
            message.push_str(&format!(" ({} {are} of {cmd})", unknown.join(", ")));
        }
        return Err(bad(cmd, message));
    }
    if let Some(value) = p.get("component_appearance") {
        let key = value
            .as_str()
            .map(str::to_string)
            .or_else(|| value.as_u64().map(|id| id.to_string()))
            .ok_or_else(|| bad(cmd, "component name or ID required"))?;
        if bool_(p, "delete") == Some(true)
            && let Some(column) = s.doc.configs.columns.iter().find(|column| matches!(column,Column::ComponentAppearance(id) if id.to_string()==key))
        {
            return Ok(column.clone());
        }
        let id = s
            .doc
            .resolve_component(&key)
            .map_err(|error| bad(cmd, error.to_string()))?
            .or_else(|| s.doc.occurrences.iter().find(|occurrence| occurrence.name == key).map(|occurrence| occurrence.component))
            .filter(|id| *id != 0)
            .ok_or_else(|| bad(cmd, "no component definition"))?;
        return Ok(Column::ComponentAppearance(id));
    }
    if let Some(value) = p.get("face_appearance") {
        if bool_(p, "delete") == Some(true) {
            let key = value.as_str().ok_or_else(|| bad(cmd, "face column key required for deletion"))?;
            return s
                .doc
                .configs
                .columns
                .iter()
                .find(|column| matches!(column, Column::FaceAppearance(_)) && s.doc.config_key(column) == key)
                .cloned()
                .ok_or_else(|| bad(cmd, "no face column"));
        }
        if let Some(target) = value.get("target") {
            solidcraft_doc::config::validate_face_target_json(target).map_err(|error| bad(cmd, error.to_string()))?;
            let target: solidcraft_doc::config::ConfigFaceTarget =
                serde_json::from_value(target.clone()).map_err(|error| bad(cmd, error.to_string()))?;
            let state = s.model.state();
            let body = state.body(&target.body).ok_or_else(|| bad(cmd, "no face definition"))?;
            s.doc.configuration_face_indices(body, &target).map_err(|error| bad(cmd, error.to_string()))?;
            return Ok(Column::FaceAppearance(target));
        }
        let body_name = value.get("body").and_then(Value::as_str).ok_or_else(|| bad(cmd, "face body required"))?;
        let point = value.get("point").and_then(crate::params::vec3).ok_or_else(|| bad(cmd, "finite face point required"))?;
        let world = s.world_state()?;
        let body = world.body(body_name).ok_or_else(|| bad(cmd, "no face body"))?;
        if body.body.is_mesh() {
            return Err(bad(cmd, "mesh faces have no supported semantic lineage"));
        }
        let index = solidcraft_doc::appearance::face_index_at(body, point).ok_or_else(|| bad(cmd, "no face at picked point"))?;
        let target = s.doc.configuration_face_target(body, index, point).map_err(|error| bad(cmd, error.to_string()))?;
        s.doc.certify_config_face(&target).map_err(|error| bad(cmd, error.to_string()))?;
        s.doc.configuration_face_indices(body, &target).map_err(|error| bad(cmd, error.to_string()))?;
        return Ok(Column::FaceAppearance(target));
    }
    for (key, appearance) in [("material", false), ("appearance", true)] {
        if let Some(body) = str_(p, key) {
            let c = if appearance { Column::Appearance(body.to_string()) } else { Column::Material(body.to_string()) };
            if s.doc.configs.columns.contains(&c) {
                return Ok(c);
            }
            // A placed copy's name means the body it shows (#9740); the column is keyed by that body's own name.
            let body = s.own_body_name(body).ok_or_else(|| bad(cmd, format!("no body `{body}`")))?;
            return Ok(if appearance { Column::Appearance(body) } else { Column::Material(body) });
        }
    }
    if let Some(value) = p.get("occurrence") {
        let id = value.as_u64().ok_or_else(|| bad(cmd, "`occurrence` must be a placement id"))?;
        if bool_(p, "delete") != Some(true) && !s.doc.occurrences.iter().any(|o| o.id == id) {
            return Err(bad(cmd, format!("no occurrence {id}")));
        }
        return Ok(Column::SuppressOccurrence(id));
    }
    if let Some(value) = p.get("joint") {
        let key = value
            .as_str()
            .map(str::to_string)
            .or_else(|| value.as_u64().map(|id| id.to_string()))
            .ok_or_else(|| bad(cmd, "`joint` must be an id or a name"))?;
        if bool_(p, "delete") == Some(true)
            && let Some(column) = s.doc.configs.columns.iter().find(|column| {
                matches!(
                    column,
                    Column::SuppressJoint(id)
                        if id.to_string() == key
                            || (!value.is_number()
                                && (s.doc.config_key(column) == key || s.doc.joint(*id).is_some_and(|j| j.name == key)))
                )
            })
        {
            return Ok(column.clone());
        }
        let id = super::joints::joint_id(s, Some(value), cmd)?;
        return Ok(Column::SuppressJoint(id));
    }
    if let Some(n) = str_(p, "param") {
        // The column of a parameter that is gone can still be deleted (#43992).
        let column = Column::Param(n.to_string());
        if bool_(p, "delete") == Some(true) && s.doc.configs.columns.contains(&column) {
            return Ok(column);
        }
        if !s.doc.all_param_exprs().iter().any(|(m, _, _)| m == n) && s.doc.text_param(n).is_none() {
            return Err(bad(cmd, format!("no parameter `{n}`")));
        }
        return Ok(column);
    }
    if let Some(value) = p.get("folder") {
        let id = folder_id(s, value, cmd)?;
        return Ok(Column::SuppressFolder(id));
    }
    if let Some(id) = p.get("feature").and_then(Value::as_u64) {
        return s.doc.feature(id).map(|_| Column::Suppress(id)).ok_or_else(|| bad(cmd, format!("no feature {id}")));
    }
    if let Some(value) = p.get("weld") {
        let id = value.as_u64().ok_or_else(|| bad(cmd, "`weld` must be a weld's id, as weld.create returned it"))?;
        if !s.doc.welds.iter().any(|w| w.id == id) {
            return Err(bad(cmd, format!("weld {id} does not exist")));
        }
        return Ok(Column::SuppressWeld(id));
    }
    let f = str_(p, "feature").ok_or_else(|| bad(cmd, "give `param` or `feature`"))?;
    feature_id(s, f, cmd).map(Column::Suppress)
}

/// The one feature the text `name` names (its name, else its id); several features with that
/// name are refused, as for folders, instead of taking the first.
fn feature_id(s: &Session, name: &str, cmd: &str) -> Result<u64> {
    match s.doc.find_one_feature_in(name, None, |_| true) {
        Ok(Some(f)) => Ok(f.id),
        Ok(None) => Err(bad(cmd, format!("no feature `{name}`"))),
        Err(ids) => {
            let ids = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
            Err(bad(cmd, format!("several features are named `{name}` (ids: {ids}); give the feature id")))
        }
    }
}

/// Add a column, filling existing rows with the design's current value.
fn add_column(s: &mut Session, c: Column, cmd: &str) -> Result<()> {
    if s.doc.configs.columns.iter().any(|existing| {
        *existing == c || matches!((existing,&c),(Column::FaceAppearance(a),Column::FaceAppearance(b)) if a.body == b.body && a.name == b.name)
    }) {
        return Ok(());
    }
    if s.doc.configs.columns.len() >= MAX_COLUMNS {
        return Err(bad(cmd, "too many columns"));
    }
    let cur = s.doc.config_current(&c).unwrap_or_default();
    let t = &mut s.doc_mut().configs;
    t.columns.push(c);
    for r in &mut t.rows {
        let r = std::sync::Arc::make_mut(r);
        r.cells.push(cur.clone());
    }
    Ok(())
}

fn configure(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "config.configure";
    for n in string_list(cmd, p, "params")? {
        let c = column_of(s, &json!({ "param": n }), cmd)?;
        add_column(s, c, cmd)?;
    }
    // Each by name or id: a name two features share is refused, so an id picks out either.
    let features = match p.get("features") {
        Some(Value::Number(id)) => vec![Value::Number(id.clone())],
        Some(Value::Array(list)) if list.len() <= crate::params::MAX_STRING_LIST => {
            for (i, v) in list.iter().enumerate() {
                if !v.is_string() && v.as_u64().is_none() {
                    return Err(bad(cmd, format!("`features` must list names or ids; the entry {} is {}", i + 1, crate::params::json_brief(v))));
                }
            }
            list.clone()
        }
        _ => string_list(cmd, p, "features")?.into_iter().map(Value::String).collect(),
    };
    for n in features {
        let c = column_of(s, &json!({ "feature": n }), cmd)?;
        add_column(s, c, cmd)?;
    }
    for key in ["materials", "appearances"] {
        for n in string_list(cmd, p, key)? {
            let field = if key == "materials" { "material" } else { "appearance" };
            let c = column_of(s, &json!({ field: n }), cmd)?;
            add_column(s, c, cmd)?;
        }
    }
    for (plural, singular) in [
        ("joints", "joint"),
        ("occurrences", "occurrence"),
        ("component_appearances", "component_appearance"),
        ("face_appearances", "face_appearance"),
        ("folders", "folder"),
        ("welds", "weld"),
    ] {
        if let Some(values) = p.get(plural) {
            let values = values
                .as_array()
                .filter(|values| values.len() <= MAX_COLUMNS)
                .ok_or_else(|| bad(cmd, "configuration targets must be a bounded array"))?;
            for value in values {
                let c = column_of(s, &json!({singular:value}), cmd)?;
                add_column(s, c, cmd)?;
            }
        }
    }
    if s.doc.configs.rows.is_empty() {
        let cells = s.doc.configs.columns.iter().map(|c| s.doc.config_current(c).unwrap_or_default()).collect();
        s.doc_mut().add_configuration_row("Default".into(), cells).map_err(|e| bad(cmd, e.to_string()))?;
        s.doc_mut().configs.active = Some("Default".into());
        s.config_baseline = Some((s.document_id.clone(), s.doc.clone()));
    }
    show(s, p)
}

fn show(s: &mut Session, _p: &Value) -> Result<Value> {
    let table = table(s, "config.table")?;
    to_reply("config.table", ConfigTableReply { table, note: None, param_warnings: Vec::new() })
}

fn reply_kind(p: &Value, cmd: &str) -> Result<RowReplyKind> {
    match p.get("reply") {
        None | Some(Value::Null) => Ok(RowReplyKind::Full),
        Some(Value::String(reply)) if reply == "full" => Ok(RowReplyKind::Full),
        Some(Value::String(reply)) if reply == "short" => Ok(RowReplyKind::Short),
        _ => Err(bad(cmd, "`reply` must be full or short")),
    }
}

fn show_table(s: &mut Session, p: &Value) -> Result<Value> {
    if reply_kind(p, "config.table")? == RowReplyKind::Full {
        return show(s, p);
    }
    let t = &s.doc.configs;
    to_reply(
        "config.table",
        ConfigTableSummary {
            columns: t.columns.iter().map(|column| s.doc.config_key(column)).collect(),
            rows: t.rows.iter().map(|row| ConfigRowSummary { id: row.id, name: row.name.clone() }).collect(),
            row_count: t.rows.len(),
            active: t.active.clone(),
            param_warnings: Vec::new(),
        },
    )
}

fn to_reply(cmd: &str, reply: impl serde::Serialize) -> Result<Value> {
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// The table as the read-only commands, and an activation after its switch, return it.
fn table(s: &Session, cmd: &str) -> Result<ConfigTable> {
    let t = &s.doc.configs;
    let keys: Vec<String> = t.columns.iter().map(|c| s.doc.config_key(c)).collect();
    let styles = s.doc.configuration_style_status(&s.model.state());
    let matches = s.doc.configuration_matches() && styles.is_ok();
    let unchecked = s.unchecked_rows();
    let rows = t
        .rows
        .iter()
        .map(|r| ConfigTableRow {
            id: r.id,
            name: r.name.clone(),
            values: keys.iter().cloned().zip(r.cells.iter().cloned()).collect(),
            // The active row's as the design builds now, while the design is the row's.
            problems: if matches && t.active.as_deref() == Some(r.name.as_str()) {
                problems_now(s)
            } else {
                s.row_failures.get(&r.id).cloned().unwrap_or_default()
            },
            unchecked: unchecked.contains(&r.id),
        })
        .collect();
    let targets = t
        .columns
        .iter()
        .map(|column| {
            let label = match column {
                Column::SuppressOccurrence(id) => {
                    format!(
                        "Suppress Occurrence: {}",
                        s.doc.occurrences.iter().find(|o| o.id == *id).map(|o| o.name.clone()).unwrap_or_else(|| id.to_string())
                    )
                }
                Column::SuppressJoint(id) => {
                    format!("Suppress Joint: {}", s.doc.joint(*id).map(|j| j.name.clone()).unwrap_or_else(|| id.to_string()))
                }
                Column::ComponentAppearance(id) => {
                    format!("Component: {}", s.doc.components.iter().find(|c| c.id == *id).map(|c| c.name.clone()).unwrap_or_else(|| id.to_string()))
                }
                Column::FaceAppearance(target) => {
                    format!(
                        "Face: {} / {}",
                        target.body,
                        solidcraft_doc::persistent_name::split_feature(&target.name).map(|(_, role)| role).unwrap_or(&target.name)
                    )
                }
                Column::SuppressWeld(id) => format!(
                    "Suppress Weld: {}",
                    s.doc
                        .welds
                        .iter()
                        .find(|w| w.id == *id)
                        .map_or_else(|| id.to_string(), |w| w.label.clone().unwrap_or_else(|| format!("W{}", w.number)))
                ),
                Column::SuppressFolder(id) => {
                    format!("Suppress Folder: {}", s.doc.timeline_group(*id).map(|g| g.name.clone()).unwrap_or_else(|| id.to_string()))
                }
                _ => s.doc.config_key(column),
            };
            let target = serde_json::to_value(column).map_err(|e| bad(cmd, e.to_string()))?;
            Ok(ConfigTarget { key: s.doc.config_key(column), label, target })
        })
        .collect::<Result<Vec<_>>>()?;
    let rules = t.rules.iter().map(|r| serde_json::to_value(r).map_err(|e| bad(cmd, e.to_string()))).collect::<Result<Vec<_>>>()?;
    Ok(ConfigTable {
        columns: keys,
        targets,
        rows,
        rules,
        active: t.active.clone(),
        matches,
        style_error: styles.as_ref().err().map(|error| error.to_string()),
        style_status: styles.ok(),
    })
}

fn column(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "config.column";
    let c = column_of(s, p, cmd)?;
    // The column of an input that is gone (#43992) goes with the rules that name it, and the reply says so. The
    // rows are not checked then: with another such column none of them could be activated yet.
    if bool_(p, "delete") == Some(true)
        && let Column::Param(name) = &c
        && !s.doc.has_parameter(name)
    {
        let note = s.doc_mut().remove_configuration_inputs(std::slice::from_ref(name));
        let table = table(s, cmd)?;
        return to_reply(cmd, ConfigTableReply { table, note, param_warnings: Vec::new() });
    }
    if bool_(p, "delete").unwrap_or(false) {
        let t = &mut s.doc_mut().configs;
        let i = t.columns.iter().position(|x| *x == c).ok_or_else(|| bad(cmd, "not a column of the table"))?;
        t.columns.remove(i);
        for r in &mut t.rows {
            let r = std::sync::Arc::make_mut(r);
            if i < r.cells.len() {
                r.cells.remove(i);
            }
        }
        // Placements have no manual suppression switch. Removing the column releases this
        // override, while a suppressed pattern can still keep the same placement inactive.
        if let Column::SuppressOccurrence(id) = c
            && t.suppressed_occurrences.remove(&id)
        {
            s.refresh();
        }
    } else {
        add_column(s, c, cmd)?;
    }
    if !s.doc.configs.rules.is_empty() {
        validate_rows(s, None, cmd)?;
    }
    show(s, p)
}

fn row(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "config.row";
    // By id, the row must be there; by name, a name the table doesn't have adds a row.
    let (idx, name) = match p.get("name").and_then(RowKey::read) {
        Some(RowKey::Id(id)) => {
            let i = s.doc.configs.rows.iter().position(|r| r.id == id).ok_or_else(|| bad(cmd, format!("no row {id}")))?;
            (Some(i), s.doc.configs.rows.get(i).map(|r| r.name.clone()).unwrap_or_default())
        }
        _ => {
            let given = str_(p, "name");
            let name = given
                .map(str::trim)
                .filter(|n| !n.is_empty() && n.len() <= 128)
                .ok_or_else(|| bad(cmd, crate::schema::config::row_name_refusal(given)))?
                .to_string();
            (s.doc.configs.rows.iter().position(|r| r.name == name), name)
        }
    };
    if bool_(p, "delete").unwrap_or(false) {
        let i = idx.ok_or_else(|| bad(cmd, format!("no row `{name}`")))?;
        if s.doc.configs.rows.len() == 1 && !s.doc.configs.rules.is_empty() {
            return Err(bad(cmd, "delete rules before deleting the last configuration row"));
        }
        // A study that switches to this row would take a row of the same name made later.
        let keyed: Vec<&str> =
            s.doc.assembly.studies.iter().filter(|m| m.configs.iter().any(|k| k.config == name)).map(|m| m.name.as_str()).collect();
        if !keyed.is_empty() {
            return Err(bad(
                cmd,
                format!(
                    "motion {} {} switch to `{name}`: change {} first",
                    if keyed.len() == 1 { "study" } else { "studies" },
                    keyed.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", "),
                    if keyed.len() == 1 { "it" } else { "them" }
                ),
            ));
        }
        let t = &mut s.doc_mut().configs;
        let removed = t.rows.remove(i);
        std::sync::Arc::make_mut(&mut t.row_identities).remove(&removed.id);
        if t.active.as_deref() == Some(name.as_str()) {
            t.active = None;
        }
        return row_reply(s, p, removed.id, removed.name.clone(), None, true);
    }
    if p.get("index").is_some() {
        // Only moves the row: the others keep their order, and the active row stays active.
        let i = idx.ok_or_else(|| bad(cmd, format!("no row `{name}` to move")))?;
        let rows = &mut s.doc_mut().configs.rows;
        let position = p
            .get("index")
            .and_then(Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .filter(|v| *v < rows.len())
            .ok_or_else(|| bad(cmd, "valid index required"))?;
        let row = rows.remove(i);
        let (id, name) = (row.id, row.name.clone());
        rows.insert(position, row);
        return row_reply(s, p, id, name, Some(position), false);
    }
    if idx.is_none() && s.doc.configs.rows.len() >= solidcraft_doc::config::MAX_ROWS {
        return Err(bad(cmd, format!("configuration table limit is {} rows", solidcraft_doc::config::MAX_ROWS)));
    }
    let from = match p.get("from") {
        None | Some(Value::Null) => None,
        Some(given) => Some(RowKey::read(given).ok_or_else(|| bad(cmd, "`from` must be a row's name or id"))?),
    };
    let mut cells: Vec<String> = match (idx, from) {
        (_, Some(f)) => s.doc.configs.row(f).map(|r| r.cells.clone()).ok_or_else(|| bad(cmd, format!("no row `{f}`")))?,
        (Some(i), None) => s.doc.configs.rows.get(i).map(|r| r.cells.clone()).unwrap_or_default(),
        (None, None) => s.doc.configs.columns.iter().map(|c| s.doc.config_current(c).unwrap_or_default()).collect(),
    };
    if let Some(vals) = p.get("values") {
        let vals = vals.as_object().ok_or_else(|| bad(cmd, "`values` must map columns to values"))?;
        for (k, v) in vals {
            let mut text = match v {
                Value::String(t) => t.clone(),
                Value::Bool(b) => b.to_string(),
                Value::Number(n) => n.to_string(),
                Value::Object(_) if k.starts_with("appearance:") || k.starts_with("component_appearance:") || k.starts_with("face_appearance:") => {
                    serde_json::to_string(v).map_err(|e| bad(cmd, e.to_string()))?
                }
                _ => return Err(bad(cmd, format!("value for `{k}` must be an expression or true/false"))),
            };
            if text.len() > 4096 {
                return Err(bad(cmd, "value too long"));
            }
            let col = s
                .doc
                .configs
                .columns
                .iter()
                .position(|c| s.doc.config_key(c) == *k)
                .or_else(|| {
                    s.doc.configs.columns.iter().position(|c| match c {
                        Column::Param(n) => n == k,
                        Column::Suppress(id) => {
                            *k == format!("suppress:{id}")
                                || s.doc
                                    .feature(*id)
                                    .is_some_and(|f| f.name == *k && s.doc.features.iter().filter(|other| other.name == f.name).count() == 1)
                        }
                        Column::SuppressJoint(id) => *k == format!("suppress_joint:{id}") || s.doc.joint(*id).is_some_and(|j| j.name == *k),
                        Column::SuppressWeld(id) => *k == format!("suppress_weld:{id}"),
                        Column::SuppressFolder(id) => s
                            .doc
                            .timeline_group(*id)
                            .is_some_and(|g| g.name == *k && s.doc.timeline_groups.iter().filter(|other| other.name == g.name).count() == 1),
                        Column::SuppressOccurrence(_)
                        | Column::Material(_)
                        | Column::Appearance(_)
                        | Column::ComponentAppearance(_)
                        | Column::FaceAppearance(_) => false,
                    })
                })
                .ok_or_else(|| bad(cmd, format!("`{k}` is not a column (config.column adds one)")))?;
            match s.doc.configs.columns.get(col) {
                Some(Column::Material(_)) => {
                    text = s.doc.material_cell(&text).map_err(|e| bad(cmd, e.to_string()))?.unwrap_or_else(|| DEFAULT_MATERIAL.into());
                }
                Some(Column::Appearance(_) | Column::ComponentAppearance(_) | Column::FaceAppearance(_)) => {
                    text = match solidcraft_doc::config::appearance_cell(&text).map_err(|e| bad(cmd, e.to_string()))? {
                        Some(look) => serde_json::to_string(&look).map_err(|e| bad(cmd, e.to_string()))?,
                        None => String::new(),
                    };
                }
                _ => {}
            }
            // A value given here, not one copied from a saved row.
            if let Some(Column::Param(name)) = s.doc.configs.columns.get(col)
                && s.doc.text_param(name).is_none()
            {
                crate::cmd::features::typed(&text).map_err(|why| bad(cmd, format!("`{k}`: {why}")))?;
            }
            if let Some(cell) = cells.get_mut(col) {
                *cell = text;
            }
        }
    }
    let rename = str_(p, "rename").map(str::trim).filter(|n| !n.is_empty() && n.len() <= 128).map(str::to_string);
    if p.get("rename").is_some() && (rename.is_none() || idx.is_none()) {
        return Err(bad(cmd, "rename requires an existing row and a nonempty name up to 128 bytes"));
    }
    if rename.as_ref().is_some_and(|n| n != &name && s.doc.configs.rows.iter().any(|r| &r.name == n)) {
        return Err(bad(cmd, "configuration name already exists"));
    }
    for (column, value) in s.doc.configs.columns.iter().zip(&cells) {
        if matches!(
            column,
            Column::Suppress(_) | Column::SuppressJoint(_) | Column::SuppressOccurrence(_) | Column::SuppressFolder(_) | Column::SuppressWeld(_)
        ) {
            solidcraft_doc::config::suppression_cell(value).map_err(|e| bad(cmd, e.to_string()))?;
        }
    }
    let changes: Vec<_> = s
        .doc
        .configs
        .columns
        .iter()
        .zip(&cells)
        .filter_map(|(column, value)| match column {
            Column::Param(name) => Some((name.clone(), value.clone())),
            _ => None,
        })
        .collect();
    if !changes.is_empty() {
        // Check the final parameter graph without activating the row or rebuilding geometry.
        let mut trial = s.doc.as_ref().clone();
        trial.change_params_atomic(&changes).map_err(|e| bad(cmd, e.to_string()))?;
    }
    let validated_name = rename.clone().unwrap_or_else(|| name.clone());
    match idx {
        Some(i) => {
            let t = &mut s.doc_mut().configs;
            let mut renamed_config = None;
            if let Some(r) = t.rows.get_mut(i) {
                let r = std::sync::Arc::make_mut(r);
                r.cells = cells;
                if let Some(n) = rename {
                    let old_name = r.name.clone();
                    if t.active.as_deref() == Some(old_name.as_str()) {
                        t.active = Some(n.clone());
                    }
                    r.name = n.clone();
                    renamed_config = Some((old_name, n));
                }
            }
            if let Some((old_name, new_name)) = renamed_config {
                for study in &mut s.doc_mut().assembly.studies {
                    for cfg in &mut study.configs {
                        if cfg.config == old_name {
                            cfg.config = new_name.clone();
                        }
                    }
                }
                // A saved clash check names the row each finding was made in.
                let review = &mut s.doc_mut().assembly.clash_review;
                let found = review.findings.iter_mut().map(|f| &mut f.configuration);
                for saved in review.check.iter_mut().map(|c| &mut c.configuration).chain(found) {
                    if saved.as_deref() == Some(old_name.as_str()) {
                        *saved = Some(new_name.clone());
                    }
                }
            }
        }
        None => {
            s.doc_mut().add_configuration_row(name, cells).map_err(|e| bad(cmd, e.to_string()))?;
        }
    }
    if !s.doc.configs.rules.is_empty() {
        let mut trial = s.scratch();
        activation(&mut trial, &json!({"row":validated_name}), Failures::Refuse).map_err(|e| bad(cmd, e.to_string()))?;
    }
    let index = s.doc.configs.rows.iter().position(|r| r.name == validated_name).ok_or_else(|| bad(cmd, "saved row missing"))?;
    let id = s.doc.configs.rows.get(index).ok_or_else(|| bad(cmd, "saved row missing"))?.id;
    row_reply(s, p, id, validated_name, Some(index), false)
}

/// `config.row`'s reply: the whole table unless the call asks for `reply: short`.
fn row_reply(s: &mut Session, p: &Value, id: u64, name: String, index: Option<usize>, deleted: bool) -> Result<Value> {
    if p.get("reply").and_then(Value::as_str) != Some("short") {
        return show(s, p);
    }
    to_reply(
        "config.row",
        ConfigRowReply {
            id,
            name,
            index,
            deleted,
            row_count: s.doc.configs.rows.len(),
            active: s.doc.configs.active.clone(),
            param_warnings: Vec::new(),
        },
    )
}

#[cfg(test)]
thread_local! {
    /// Rows [`validate_rows`] sent for checking, including those built on a helper thread.
    static ROWS_BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Whether row `id` puts the same design on the table's rules now as on the rules of `before`,
/// the document before a rule edit: the rule edit changes nothing the row sets, so the row builds
/// as it did. A row either document refuses is not the same.
fn row_as_before(now: &solidcraft_doc::Document, before: &solidcraft_doc::Document, id: u64) -> bool {
    let (mut now, mut before) = (now.clone(), before.clone());
    if now.apply_configuration(RowKey::Id(id)).is_err() || before.apply_configuration(RowKey::Id(id)).is_err() {
        return false;
    }
    // The rules themselves are what was edited; everything they set is compared.
    before.configs.rules.clone_from(&now.configs.rules);
    now == before
}

/// Checks that every row builds, each on a copy of the design. With `before`, the document before
/// a rule edit, only the rows the edit changes are built ([`row_as_before`]): each row costs a
/// rebuild of the design, and a rule edit rebuilt them all (#31847).
fn validate_rows(s: &Session, before: Option<&solidcraft_doc::Document>, cmd: &str) -> Result<()> {
    if !s.doc.configs.rules.is_empty() && s.doc.configs.rows.is_empty() {
        return Err(bad(cmd, "rules require at least one configuration row"));
    }
    let check = |row: &ConfigRow| {
        let mut trial = s.scratch();
        activation(&mut trial, &json!({"row": row.id}), Failures::Refuse).map(|_| ()).map_err(|e| bad(cmd, format!("row `{}`: {e}", row.name)))
    };
    // Stop before comparing the next two documents, even when no row needs rebuilding.
    // Session::execute discards the cancelled command.
    let rows = s.doc.configs.rows.iter().take_while(|_| !solidcraft_doc::progress::cancelled()).map(Arc::as_ref);
    let rows = rows.filter(|row| !before.is_some_and(|old| row_as_before(&s.doc, old, row.id)));
    #[cfg(test)]
    let rows = rows.inspect(|_| ROWS_BUILT.with(|n| n.set(n.get() + 1)));
    let mut rows = rows;

    // A rule often drives every affected row to the same value. Build one first so the
    // others can take its results from the shared model cache instead of racing to build it.
    let Some(first) = rows.next() else { return Ok(()) };
    check(first)?;
    if before.is_none()
        || cfg!(target_arch = "wasm32")
        || rows.size_hint().1.is_some_and(|remaining| remaining < 2)
        // A plugin reports a denied path anywhere in a failed command as a permission
        // error. A later row must never change how the first failure reaches the plugin.
        || solidcraft_io::vfs::current_scope().is_some()
        || !solidcraft_kernel::available_memory_bytes().is_some_and(|free| free >= 2 << 30 && s.model.state().retained_bytes() as u64 <= free / 8)
    {
        return rows.try_for_each(check);
    }

    // Only one extra scratch build at a time. Read each pair in table order so the user
    // gets the same first failing row, even when the later row finishes first.
    let caller = std::thread::current().id();
    let progress = solidcraft_doc::progress::current();
    let files = solidcraft_io::vfs::ThreadContext::current();
    while let Some(left) = rows.next() {
        let Some(right) = rows.next() else { return check(left) };
        let pair = [left, right];
        let checked = solidcraft_kernel::map_on_threads(&pair, 2, |row| {
            if std::thread::current().id() == caller {
                check(row)
            } else {
                files.run(|| solidcraft_doc::progress::watch_nested(progress.clone(), || check(row)))
            }
        });
        for (row, result) in pair.into_iter().zip(checked) {
            result.unwrap_or_else(|| check(row))?;
        }
    }
    Ok(())
}

/// Adds `value` as a rule, or replaces the rule with its id.
/// A rule names a feature by its id; a name (`"Rail cap 1"`) is looked up here, at any depth of the
/// rule's condition and effect, so a script need not know ids.
fn resolve_feature_names(s: &Session, value: &mut Value, cmd: &str) -> Result<()> {
    match value {
        Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                match (key.as_str(), &*v) {
                    ("feature", Value::String(name)) => {
                        let ids: Vec<u64> = s.doc.features.iter().filter(|f| f.name == *name).map(|f| f.id).collect();
                        let id = match ids.as_slice() {
                            [] => return Err(bad(cmd, format!("there is no feature named `{name}`"))),
                            [id] => *id,
                            many => {
                                let ids = many.iter().map(u64::to_string).collect::<Vec<_>>().join(", ");
                                return Err(bad(cmd, format!("several features are named `{name}` (ids: {ids}); give the feature id")));
                            }
                        };
                        *v = Value::from(id);
                    }
                    _ => resolve_feature_names(s, v, cmd)?,
                }
            }
        }
        Value::Array(items) => {
            for v in items {
                resolve_feature_names(s, v, cmd)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn put_rule(s: &mut Session, value: &Value, cmd: &str) -> Result<()> {
    let mut value = value.clone();
    resolve_feature_names(s, &mut value, cmd)?;
    let value = &value;
    solidcraft_doc::config::validate_rules_json(&json!({"configs":{"rules":[value]}})).map_err(|e| bad(cmd, e.to_string()))?;
    let mut rule: solidcraft_doc::config::ConfigRule = serde_json::from_value(value.clone()).map_err(|e| bad(cmd, e.to_string()))?;
    if rule.length_unit.is_none() {
        rule.length_unit = s
            .doc
            .configs
            .rules
            .iter()
            .find(|existing| existing.id == rule.id)
            .and_then(|existing| existing.length_unit.clone())
            .or_else(|| Some(s.doc.units.clone()));
    }
    let rules = &mut s.doc_mut().configs.rules;
    if let Some(index) = rules.iter().position(|r| r.id == rule.id) {
        rules[index] = rule;
    } else {
        if rules.len() >= solidcraft_doc::config::MAX_RULES {
            return Err(bad(cmd, "too many rules"));
        }
        rules.push(rule);
    }
    Ok(())
}

fn rule(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "config.rule";
    let before = s.doc.clone();
    if let Some(value) = p.get("rule") {
        put_rule(s, value, cmd)?;
    } else if let Some(values) = p.get("rules") {
        // Several rules in one step: each row is checked once, with all of them in place (one
        // rebuild per row instead of one per row and rule, and rules that only hold together,
        // such as a body's and its cut's, can be added).
        let values = values.as_array().ok_or_else(|| bad(cmd, "`rules` is a list of rules"))?;
        if values.len() > solidcraft_doc::config::MAX_RULES {
            return Err(bad(cmd, "too many rules"));
        }
        for value in values {
            put_rule(s, value, cmd)?;
        }
    } else {
        let id = str_(p, "id").ok_or_else(|| bad(cmd, "give rule, rules or id"))?;
        let rules = &mut s.doc_mut().configs.rules;
        let index = rules.iter().position(|r| r.id == id).ok_or_else(|| bad(cmd, "unknown rule"))?;
        if bool_(p, "delete").unwrap_or(false) {
            rules.remove(index);
        } else {
            let position = p
                .get("index")
                .and_then(Value::as_u64)
                .and_then(|v| usize::try_from(v).ok())
                .filter(|v| *v < rules.len())
                .ok_or_else(|| bad(cmd, "valid index required"))?;
            let rule = rules.remove(index);
            rules.insert(position, rule);
        }
    }
    validate_rows(s, Some(&before), cmd)?;
    show(s, p)
}

/// The features and sketches that fail in the design as it builds now, `<name>: <error>` each,
/// so the user can find them (#28994).
fn failing_now(s: &Session) -> Vec<String> {
    s.model.results.iter().filter_map(|r| Some(format!("{}: {}", r.name, crate::schema::parameters::FailedFeature::message(r)?))).collect()
}

/// What is wrong in the design as it builds now, sorted (#28994): a feature or sketch with an
/// error built nothing (`failures`); a sketch that couldn't be solved kept its last shape, and a
/// sketch's warning (`sketches`); a feature that built with a warning (`warnings`).
fn problems_now(s: &Session) -> RowProblems {
    let mut problems = RowProblems::default();
    // Sketches a switch left in their stored shape rather than refuse it.
    problems.sketches.extend(s.kept_sketches.iter().cloned());
    for r in s.model.results.iter().filter(|r| !r.skipped && !r.stale) {
        let named = |message: &str| format!("{}: {message}", r.name);
        if let Some(error) = &r.error {
            problems.failures.push(named(error));
        } else if let Some(sketch) = r.state.sketch(r.id) {
            if !sketch.report.ok() {
                let why = r.warning.clone().unwrap_or_else(|| sketch.report.failure(|f| format!("sketch constraints could not be satisfied ({f})")));
                problems.sketches.push(named(&why));
            } else if let Some(warning) = &r.warning {
                problems.sketches.push(named(warning));
            }
        } else if let Some(warning) = &r.warning {
            problems.warnings.push(named(warning));
        }
    }
    // Joints the row breaks, and face colours it can't place: failures too.
    if !s.doc.assembly.joints.is_empty() {
        let joints = solidcraft_doc::joints::solve(&s.doc, &s.model.state());
        problems.failures.extend(joints.errors.iter().map(|(_, name, why)| format!("{name}: {why}")));
        problems.failures.extend(joints.conflicts.iter().map(|(_, name, why)| format!("{name}: conflict: {why}")));
    }
    if let Err(error) = s.doc.configuration_style_status(&s.model.state()) {
        problems.failures.push(format!("Face colours: {error}"));
    }
    problems
}

/// The designs a configuration row's last build answers for, with the cells it was built from:
/// the design it was built on, and the ones switching rows or saving made of it since. Held
/// weakly: a design counts while the session or its history still holds it, so a check keeps
/// no design alive.
#[derive(Clone)]
pub(crate) struct RowCheck {
    cells: Vec<String>,
    designs: Vec<Weak<Document>>,
}

/// How many designs one row's check keeps, the newest: each may be compared with the design.
const CHECKED_DESIGNS: usize = 32;

impl RowCheck {
    pub(crate) fn hash_into(&self, hasher: &mut impl Hasher) {
        self.cells.hash(hasher);
        for design in &self.designs {
            design.as_ptr().hash(hasher);
        }
    }
}

/// Whether `now` builds every row as `then` did: the same design but for its name, the table's
/// rows and which of them is on (each row's cells are compared on their own), and the ids
/// handed out.
fn builds_rows_alike(then: &Arc<Document>, now: &Arc<Document>) -> bool {
    if Arc::ptr_eq(then, now) {
        return true;
    }
    let mut then = Document::clone(then);
    then.name.clone_from(&now.name);
    then.next_id = now.next_id;
    then.configs.rows.clone_from(&now.configs.rows);
    then.configs.row_identities.clone_from(&now.configs.row_identities);
    then.configs.active.clone_from(&now.configs.active);
    then == **now
}

impl Session {
    /// A design just opened: nothing has changed it, so no row is marked until something does.
    pub(crate) fn assume_rows_checked(&mut self) {
        let design = Arc::downgrade(&self.doc);
        self.row_checks = self.doc.configs.rows.iter().map(|r| (r.id, RowCheck { cells: r.cells.clone(), designs: vec![design.clone()] })).collect();
    }

    /// The rows not built since the design or their cells last changed. The active row is built
    /// while the design matches it.
    pub(crate) fn unchecked_rows(&self) -> BTreeSet<u64> {
        let table = &self.doc.configs;
        let active = table.active_row().map(|r| r.id).filter(|_| self.doc.configuration_matches());
        // Rows mostly share a design: compare each once.
        let mut compared: Vec<(*const Document, bool)> = Vec::new();
        let mut alike = |then: &Weak<Document>| {
            let key = then.as_ptr();
            if let Some((_, same)) = compared.iter().find(|(at, _)| *at == key) {
                return *same;
            }
            let same = then.upgrade().is_some_and(|then| builds_rows_alike(&then, &self.doc));
            compared.push((key, same));
            same
        };
        table
            .rows
            .iter()
            .filter(|r| Some(r.id) != active)
            .filter(|r| !self.row_checks.get(&r.id).is_some_and(|check| check.cells == r.cells && check.designs.iter().rev().any(&mut alike)))
            .map(|r| r.id)
            .collect()
    }

    /// Row `id`'s build answers for the design as it is now.
    fn check_row(&mut self, id: u64) {
        let Some(row) = self.doc.configs.rows.iter().find(|r| r.id == id) else { return };
        let check = self.row_checks.entry(id).or_insert_with(|| RowCheck { cells: row.cells.clone(), designs: Vec::new() });
        if check.cells != row.cells {
            check.cells.clone_from(&row.cells);
            check.designs.clear();
        }
        let now = Arc::as_ptr(&self.doc);
        check.designs.retain(|design| design.as_ptr() != now);
        check.designs.push(Arc::downgrade(&self.doc));
        // Designs gone from the history can't come back, nor can a row none is left for.
        self.row_checks.retain(|_, check| {
            check.designs.retain(|design| design.strong_count() > 0);
            let excess = check.designs.len().saturating_sub(CHECKED_DESIGNS);
            check.designs.drain(..excess);
            !check.designs.is_empty()
        });
    }

    /// Run `change`, which leaves every row building as it did (a switch of rows, a save): the
    /// rows checked before it, and with `switches` the row then on, are checked after it.
    pub(crate) fn keeping_row_checks<T>(&mut self, switches: bool, change: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        if self.doc.configs.rows.is_empty() {
            return change(self);
        }
        let unchecked = self.unchecked_rows();
        let mut checked: Vec<u64> = self.doc.configs.rows.iter().map(|r| r.id).filter(|id| !unchecked.contains(id)).collect();
        let before = self.doc.clone();
        let out = change(self)?;
        if switches {
            checked.extend(self.doc.configs.active_row().map(|r| r.id));
        }
        if switches || !Arc::ptr_eq(&before, &self.doc) {
            for id in checked {
                self.check_row(id);
            }
        }
        Ok(out)
    }
}

/// Remember what row `id` had wrong when it was last built; a row that built without problems
/// is taken off, the only way it is.
fn remember(s: &mut Session, id: u64, problems: RowProblems) {
    // Designs checked before answer for this build too only where it found the same.
    if s.row_failures.get(&id).cloned().unwrap_or_default() != problems {
        s.row_checks.remove(&id);
    }
    s.check_row(id);
    if problems.is_empty() {
        s.row_failures.remove(&id);
    } else {
        s.row_failures.insert(id, problems);
    }
}

/// Builds each row on a copy of the design, as switching to it would, and remembers what fails
/// in it. A row refused outright (it would break assembly joints) is remembered with why.
fn rebuild_all(s: &mut Session, _p: &Value) -> Result<Value> {
    let cmd = "config.rebuild_all";
    let ids: Vec<u64> = s.doc.configs.rows.iter().map(|r| r.id).collect();
    for id in ids {
        let mut trial = s.scratch();
        let built = match activation(&mut trial, &json!({"row": id}), Failures::Report) {
            Ok(_) => problems_now(&trial),
            Err(e) => RowProblems { failures: vec![e.to_string()], ..RowProblems::default() },
        };
        remember(s, id, built);
    }
    let table = table(s, cmd)?;
    let failed = table.rows.iter().filter(|r| !r.problems.failures.is_empty()).count();
    let warned = table.rows.iter().filter(|r| r.problems.failures.is_empty() && !r.problems.is_empty()).count();
    to_reply(cmd, ConfigRebuildAll { table, failed, warned, param_warnings: Vec::new() })
}

/// Switches to a row even when some of its features fail to build (#28994): the row opens with
/// those features marked, as any failing feature is, and the reply's `errors` names them, so the
/// user can go to the failing feature and fix it in that configuration.
fn activate(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "config.activate";
    let short = reply_kind(p, cmd)? == RowReplyKind::Short;
    let before = short.then(|| s.model.state());
    let mut out = s.keeping_row_checks(true, |s| activation(s, p, failures_asked(p)))?;
    // The reply's table was made before the other rows' checks were carried over.
    let unchecked = s.unchecked_rows();
    for row in &mut out.table.rows {
        row.unchecked = unchecked.contains(&row.id);
    }
    let Some(before) = before else {
        return to_reply(cmd, out);
    };
    let after = s.model.state();
    let old: BTreeMap<_, _> = before.bodies.iter().map(|body| (body.name.as_str(), &body.body)).collect();
    let now: std::collections::BTreeSet<_> = after.bodies.iter().map(|body| body.name.as_str()).collect();
    let created_bodies = after.bodies.iter().filter(|body| !old.contains_key(body.name.as_str())).map(|body| body.name.clone()).collect();
    let changed_bodies = after
        .bodies
        .iter()
        .filter(|body| {
            old.get(body.name.as_str()).is_some_and(|previous| {
                // Mesh bodies have empty B-rep records; compare their held shapes instead.
                if previous.is_mesh() || body.body.is_mesh() { !previous.same_shape(&body.body) } else { !previous.same_content(&body.body) }
            })
        })
        .map(|body| body.name.clone())
        .collect();
    let removed_bodies = before.bodies.iter().filter(|body| !now.contains(body.name.as_str())).map(|body| body.name.clone()).collect();
    let problems =
        out.table.rows.iter().find(|row| out.table.active.as_deref() == Some(row.name.as_str())).map(|row| row.problems.clone()).unwrap_or_default();
    to_reply(
        cmd,
        ConfigActivationSummary {
            active: out.table.active,
            row_count: out.table.rows.len(),
            errors: out.errors,
            problems,
            style_error: out.table.style_error,
            created_bodies,
            changed_bodies,
            removed_bodies,
            param_warnings: Vec::new(),
        },
    )
}

/// What a switch's caller asked for features the row makes fail: reported, unless the call says
/// `refuse_failures`.
fn failures_asked(p: &Value) -> Failures {
    if bool_(p, "refuse_failures").unwrap_or(false) { Failures::Refuse } else { Failures::Report }
}

/// What [`activation`] does with features the row makes fail that didn't fail before.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Failures {
    /// Switch anyway; the reply's `errors` lists them. What the user's switch does.
    Report,
    /// Refuse the switch. For checking that a table change (a rule, a row with rules) leaves
    /// every row building.
    Refuse,
}

impl Failures {
    /// What the switch's value edit does with a sketch it would leave unsolved or squeezed.
    fn unsolvable(self) -> crate::Unsolvable {
        match self {
            Failures::Report => crate::Unsolvable::Keep,
            Failures::Refuse => crate::Unsolvable::Refuse,
        }
    }
}

/// Switch to the row `p` names and say what that did, as `config.activate` and
/// `config.preview` return it.
fn activation(s: &mut Session, p: &Value, failures: Failures) -> Result<ConfigActivation> {
    let cmd = "config.activate";
    let key = p.get("row").and_then(RowKey::read).ok_or_else(|| bad(cmd, "`row` is required"))?;
    let target = s.doc.configs.row(key).map(|r| r.id);
    // The row being left and what it built, kept below for a return to it.
    // (without what a caller offered it for this command alone)
    let left = s.doc.configs.active_row().map(|r| r.id).filter(|id| Some(*id) != target).map(|id| {
        let mut m = s.model.clone();
        m.unprime();
        (id, m)
    });
    // What the row being left builds now, while the design is still that row's.
    let left_failures = left.as_ref().filter(|_| s.doc.configuration_matches()).map(|(id, _)| (*id, problems_now(s)));
    let mut trial = s.scratch();
    // Rows built before (the one activated first): a feature on the same inputs as in one of
    // them takes its result there, in the trial and in the session's own evaluation (results
    // taken that way are not cached again). A new row shares most of its features with another.
    let mut built: Vec<solidcraft_doc::Model> = s.row_models.iter().filter(|(id, _)| Some(*id) == target).map(|(_, m)| m.clone()).collect();
    built.extend(s.row_models.iter().filter(|(id, _)| Some(*id) != target).map(|(_, m)| m.clone()));
    let offered = trial.model.primed_count();
    for m in &built {
        trial.model.prime_also(m);
    }
    let put = put_row(&mut trial, key, cmd, failures);
    trial.model.unprime_after(offered);
    let put = put?;
    // The row by its name in what follows, however it was given.
    let r = trial.doc.configs.active.clone().unwrap_or_default();
    if failures == Failures::Refuse && !put.new_errors.is_empty() {
        return Err(bad(cmd, format!("configuration `{r}` would fail to rebuild: {}", put.new_errors.join("; "))));
    }
    // Face colours the row can't place are refused only when asked; switched to anyway, the
    // row reports them (`problems_now`).
    let styles = match trial.doc.configuration_style_status(&trial.model.state()) {
        Ok(styles) => styles,
        Err(error) if failures == Failures::Refuse => return Err(bad(cmd, format!("configuration `{r}`: {error}"))),
        Err(_) => Vec::new(),
    };
    let solved = s.solved_sketches();
    s.doc = trial.doc;
    let offered = s.model.primed_count();
    for m in &built {
        s.model.prime_also(m);
    }
    let settled = s.settle_value_edit_as(&solved, failures.unsolvable()).map(|_| ());
    s.model.unprime_after(offered);
    settled?;
    s.config_baseline = Some((s.document_id.clone(), s.doc.clone()));
    // The row now active is built in the model itself; the one left is kept, with the one before.
    s.row_models.retain(|(id, _)| Some(*id) != target && left.as_ref().is_none_or(|(l, _)| l != id));
    if let Some(left) = left {
        s.row_models.insert(0, left);
        s.row_models.truncate(2);
    }
    // Each named by its feature, so the user can go to it (#28994).
    let errors = failing_now(s);
    if let Some((id, left_failures)) = left_failures {
        remember(s, id, left_failures);
    }
    if let Some(id) = s.doc.configs.active_row().map(|r| r.id) {
        remember(s, id, problems_now(s));
    }
    let trace = put.trace.iter().map(|t| serde_json::to_value(t).map_err(|e| bad(cmd, e.to_string()))).collect::<Result<Vec<_>>>()?;
    Ok(ConfigActivation { table: table(s, cmd)?, errors, trace, styles, preview: None, parameters: None, param_warnings: Vec::new() })
}

/// A row of the configuration table put on a session ([`put_row`]).
pub(crate) struct PutRow {
    /// What each of the table's rules did.
    pub(crate) trace: Vec<RuleTrace>,
    /// Each feature that fails now with an error it didn't have before, as `name: error`.
    pub(crate) new_errors: Vec<String>,
}

/// Puts row `key` of `s`'s configuration table on `s`, as activating it does (#13048): its values set
/// all or nothing (refused as `cmd` says), its rules run, and the design evaluated with its sketch
/// patterns' counts rewritten ([`Session::settle_value_edit`]). The one way a row goes on a session:
/// `config.activate` and `config.preview` switch to a row whatever fails in it and list it, a
/// check of the table's rules (`Failures::Refuse`) refuses it, and a drawing view draws what it
/// builds, so the failures are returned, not refused. With `Failures::Refuse`, a row that breaks
/// joints or leaves a sketch unsolved or squeezed is refused here, the design put back.
pub(crate) fn put_row(s: &mut Session, key: RowKey<'_>, cmd: &str, failures: Failures) -> Result<PutRow> {
    let failing: BTreeMap<u64, String> =
        s.model.results.iter().filter_map(|r| Some((r.id, crate::schema::parameters::FailedFeature::message(r)?))).collect();
    let solved_before = s.solved_sketches();
    let before_doc = s.doc.clone();
    let before_state = s.model.state();
    let trace = s.doc_mut().apply_configuration_with_trace(key).map_err(|e| bad(cmd, e.to_string()))?;
    let joint_solution = s.settle_value_edit_as(&solved_before, failures.unsolvable())?;
    if let Some(sol) = joint_solution
        && (!sol.errors.is_empty() || !sol.conflicts.is_empty())
    {
        let prior = solidcraft_doc::joints::solve(&before_doc, &before_state);
        let mut before_problems: BTreeMap<(bool, u64), String> = BTreeMap::new();
        for (id, _, why) in prior.errors {
            before_problems.insert((false, id), why);
        }
        for (id, _, why) in prior.conflicts {
            before_problems.insert((true, id), why);
        }
        let new_joint_problems: Vec<String> = sol
            .errors
            .iter()
            .filter(|(id, _, why)| before_problems.get(&(false, *id)) != Some(why))
            .map(|(_, name, why)| format!("{name}: {why}"))
            .chain(
                sol.conflicts
                    .iter()
                    .filter(|(id, _, why)| before_problems.get(&(true, *id)) != Some(why))
                    .map(|(_, name, why)| format!("{name} conflict: {why}")),
            )
            .collect();
        // Switched to anyway, the row reports its joints (`problems_now`, #28994).
        if failures == Failures::Refuse && !new_joint_problems.is_empty() {
            s.doc = before_doc;
            s.refresh();
            let row = s.doc.configs.row(key).map(|r| r.name.as_str()).unwrap_or("");
            return Err(bad(cmd, format!("configuration `{row}` would break assembly joints: {}", new_joint_problems.join("; "))));
        }
    }
    let new_errors = s
        .model
        .results
        .iter()
        .filter_map(|r| {
            let error = crate::schema::parameters::FailedFeature::message(r)?;
            (failing.get(&r.id) != Some(&error)).then(|| format!("{}: {error}", r.name))
        })
        .collect();
    Ok(PutRow { trace, new_errors })
}

/// Take the design's current values into a row (T-686): each cell becomes
/// [`solidcraft_doc::Document::config_current`] for its column, the same value a new column
/// starts with. A parameter cell takes the parameter's expression, not its number, so a cell that
/// says `base * 2` keeps saying it until the parameter's own expression is edited. A column a
/// rule drives in this row keeps its cell: activating the row gives the rule's value anyway.
fn update_from_design(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "config.update_from_design";
    let key = match p.get("row") {
        None | Some(Value::Null) => RowKey::Name(s.doc.configs.active.as_deref().ok_or_else(|| bad(cmd, "no configuration is active; give `row`"))?),
        Some(given) => RowKey::read(given).ok_or_else(|| bad(cmd, "`row` must be a row's name or id"))?,
    };
    let t = &s.doc.configs;
    let index = t
        .rows
        .iter()
        .position(|r| match key {
            RowKey::Id(id) => r.id == id,
            RowKey::Name(name) => r.name == name,
        })
        .ok_or_else(|| bad(cmd, format!("no row `{key}`")))?;
    let row = t.rows[index].clone();
    if row.cells.len() != t.columns.len() {
        return Err(bad(cmd, format!("row `{}` has the wrong number of cells", row.name)));
    }
    // A column whose target is gone keeps its cell; activating the row reports it.
    let mut cells: Vec<String> =
        t.columns.iter().zip(&row.cells).map(|(column, cell)| s.doc.config_current(column).unwrap_or_else(|| cell.clone())).collect();
    let mut driven_by_rule = Vec::new();
    if !t.rules.is_empty() {
        let mut trial = (*s.doc).clone();
        if let Some(r) = trial.configs.rows.get_mut(index) {
            let r = std::sync::Arc::make_mut(r);
            r.cells = cells.clone();
        }
        let trace = trial.apply_configuration_with_trace(row.id).map_err(|e| bad(cmd, e.to_string()))?;
        let driven: Vec<Column> = trace
            .iter()
            .filter(|rule| rule.matched)
            .filter_map(|rule| match &rule.effect {
                RuleEffect::DriveParameter { parameter, .. } => Some(Column::Param(parameter.clone())),
                RuleEffect::DriveSuppression { feature, .. } => Some(Column::Suppress(*feature)),
                _ => None,
            })
            .collect();
        for ((column, cell), old) in t.columns.iter().zip(cells.iter_mut()).zip(&row.cells) {
            if driven.contains(column) {
                *cell = old.clone();
                driven_by_rule.push(s.doc.config_key(column));
            }
        }
    }
    let updated: Vec<String> =
        t.columns.iter().zip(cells.iter().zip(&row.cells)).filter(|(_, (new, old))| new != old).map(|(column, _)| s.doc.config_key(column)).collect();
    let not_captured = not_captured(s);
    let name = row.name.clone();
    let configs = &mut s.doc_mut().configs;
    if let Some(r) = configs.rows.get_mut(index) {
        let r = std::sync::Arc::make_mut(r);
        r.cells = cells;
    }
    configs.active = Some(name.clone());
    if !s.doc.configs.rules.is_empty() {
        validate_rows(s, None, cmd)?;
    }
    s.config_baseline = Some((s.document_id.clone(), s.doc.clone()));
    // The row is now what the design builds: remembered as that, so a failure it had before
    // doesn't come back once the design is edited away from it (#28994).
    remember(s, row.id, problems_now(s));
    to_reply(cmd, ConfigUpdate { table: table(s, cmd)?, row: name, updated, driven_by_rule, not_captured, param_warnings: Vec::new() })
}

/// The changes to features and parameters the configuration table has no column for, since a row
/// was last put on the design or took the design's values in this session (or else since the
/// design was opened or saved): each as the column key that would hold it.
fn not_captured(s: &Session) -> Vec<String> {
    // Before any row was put on the design in this session: the design as it was opened or last saved.
    // A row put on the design and undone since (another active row) falls back the same way.
    // The row by its id, which a rename keeps.
    let baseline = match &s.config_baseline {
        Some((id, baseline)) if *id == s.document_id && baseline.configs.active_row().map(|r| r.id) == s.doc.configs.active_row().map(|r| r.id) => {
            baseline
        }
        _ => &s.saved,
    };
    let columns = &s.doc.configs.columns;
    let mut captured_feature_state = BTreeMap::new();
    let mut captured_joint_state = BTreeMap::new();
    for column in columns {
        match column {
            Column::Suppress(id) => {
                if let Some(f) = s.doc.feature(*id) {
                    captured_feature_state.insert(*id, f.suppressed);
                }
            }
            Column::SuppressJoint(id) => {
                if let Some(j) = s.doc.joint(*id) {
                    captured_joint_state.insert(*id, j.suppressed);
                }
            }
            Column::SuppressFolder(gid) => {
                let (features, joints) = s.doc.timeline_group_contents(*gid);
                if let Some(on) = s.doc.config_current(column).and_then(|v| v.parse::<bool>().ok()) {
                    for fid in features {
                        captured_feature_state.insert(fid, on);
                    }
                    for jid in joints {
                        captured_joint_state.insert(jid, on);
                    }
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for feature in &s.doc.features {
        let uncaptured = match captured_feature_state.get(&feature.id) {
            Some(&captured) => captured != feature.suppressed,
            None => baseline.feature(feature.id).is_some_and(|before| before.suppressed != feature.suppressed),
        };
        if uncaptured {
            out.push(s.doc.config_key(&Column::Suppress(feature.id)));
        }
    }
    for joint in &s.doc.assembly.joints {
        let uncaptured = match captured_joint_state.get(&joint.id) {
            Some(&captured) => captured != joint.suppressed,
            None => baseline.joint(joint.id).is_some_and(|before| before.suppressed != joint.suppressed),
        };
        if uncaptured {
            out.push(s.doc.config_key(&Column::SuppressJoint(joint.id)));
        }
    }
    // Parameters, numeric and text: a changed one, and a user parameter added since. A new
    // feature's own inputs come with the feature and aren't listed.
    let before: BTreeMap<String, String> = baseline
        .all_param_exprs()
        .into_iter()
        .map(|(name, expr, _)| (name, expr))
        .chain(baseline.text_params.iter().map(|p| (p.name.clone(), p.text.clone())))
        .collect();
    let user: std::collections::BTreeSet<&str> =
        s.doc.params.iter().map(|p| p.name.as_str()).chain(s.doc.text_params.iter().map(|p| p.name.as_str())).collect();
    let now = s
        .doc
        .all_param_exprs()
        .into_iter()
        .map(|(name, expr, _)| (name, expr))
        .chain(s.doc.text_params.iter().map(|p| (p.name.clone(), p.text.clone())));
    for (name, expr) in now {
        let changed = match before.get(&name) {
            Some(old) => *old != expr,
            None => user.contains(name.as_str()),
        };
        if changed && !columns.contains(&Column::Param(name.clone())) {
            out.push(format!("param:{name}"));
        }
    }
    out
}

fn preview(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "config.preview";
    let mut trial = s.scratch();
    let mut out = activation(&mut trial, p, failures_asked(p))?;
    // The preview built the row: it is remembered as built.
    if let Some(id) = trial.doc.configs.active_row().map(|r| r.id) {
        remember(s, id, problems_now(&trial));
    }
    out.preview = Some(true);
    out.parameters =
        Some(trial.doc.param_rows().iter().map(|r| serde_json::to_value(r).map_err(|e| bad(cmd, e.to_string()))).collect::<Result<Vec<_>>>()?);
    to_reply(cmd, out)
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use serde_json::{Value, json};

    use crate::Session;

    // Exercise the command sequence, including the temporary overlap when switching back
    // to the first alternative before suppressing the last one.
    fn check_alternative_body_names(count: usize) {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "Repro"}));
        for i in 0..count {
            let height = 4.0 + 0.5 * i as f64;
            run(&mut s, "sketch.create", json!({"plane": "YZ", "name": format!("Profile {i}")}));
            run(&mut s, "sketch.line", json!({"points": [[-5, 0], [5, 0], [5, height], [-5, height]], "closed": true}));
            run(&mut s, "sketch.finish", json!({}));
            run(&mut s, "solid.extrude", json!({"distance": 10, "name": format!("Nut {i}"), "body_name": "Nut"}));
            if i + 1 < count {
                for feature in [format!("Profile {i}"), format!("Nut {i}")] {
                    run(&mut s, "timeline.suppress", json!({"feature": feature, "suppressed": true}));
                }
            }
        }
        for feature in ["Profile 0", "Nut 0"] {
            run(&mut s, "timeline.suppress", json!({"feature": feature, "suppressed": false}));
        }
        for feature in [format!("Profile {}", count - 1), format!("Nut {}", count - 1)] {
            run(&mut s, "timeline.suppress", json!({"feature": feature, "suppressed": true}));
        }
        run(
            &mut s,
            "solid.cylinder",
            json!({"diameter": 3, "height": 8, "base": [5, 0, -1], "axis": "Z", "operation": "cut", "targets": ["Nut"], "name": "Pilot bore"}),
        );
        let features: Vec<String> = (0..count).flat_map(|i| [format!("Profile {i}"), format!("Nut {i}")]).collect();
        run(&mut s, "config.configure", json!({"params": [], "features": features}));
        for i in 0..count {
            let mut values = serde_json::Map::new();
            for j in 0..count {
                values.insert(format!("suppress:Profile {j}"), json!(i != j));
                values.insert(format!("suppress:Nut {j}"), json!(i != j));
            }
            run(&mut s, "config.row", json!({"name": format!("row{i}"), "values": values}));
        }
        for i in 0..count {
            run(&mut s, "config.activate", json!({"row": format!("row{i}")}));
            assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
            assert_eq!(s.model.state().bodies.len(), 1);
            let state = s.model.state();
            let body = state.body("Nut").expect("active alternative keeps Nut");
            // YZ rectangle: x=0..10, y=-5..5, z=0..h. Bore radius 1.5,
            // centered at (5,0), spans z=-1..7, hence removes pi*1.5^2*h.
            // For h=4,4.5,5: 400-9pi, 450-10.125pi, 500-11.25pi mm^3.
            let height = 4.0 + 0.5 * i as f64;
            let expected = (100.0 - std::f64::consts::PI * 2.25) * height;
            let actual = solidcraft_kernel::measure(&body.body).unwrap().volume;
            assert!((actual - expected).abs() < 1e-5, "row{i}: {actual} != {expected}");
        }
    }

    #[test]
    fn row_reply_size_is_bounded() {
        let mut s = Session::default();
        let names: Vec<_> = (0..40).map(|i| format!("p{i}")).collect();
        for name in &names {
            run(&mut s, "parameters.add", json!({"name":name,"expression":"10 mm"}));
        }
        run(&mut s, "config.configure", json!({"params":names}));
        let mut tenth = 0;
        for i in 1..=300 {
            let reply = run(&mut s, "config.row", json!({"name":format!("row{i:03}"),"reply":"short"}));
            let size = serde_json::to_vec(&reply).unwrap().len();
            if i == 10 {
                tenth = size;
            }
            if i == 300 {
                assert!(size <= tenth + 4, "{size} versus {tenth}");
            }
        }
        let moved = run(&mut s, "config.row", json!({"name":"row300","index":1,"reply":"short"}));
        assert_eq!(moved["index"], 1);
        assert_eq!(moved["row_count"], 301);
        let renamed = run(&mut s, "config.row", json!({"name":"row300","rename":"Renamed","reply":"short"}));
        assert_eq!(renamed["id"], moved["id"]);
        assert_eq!(renamed["name"], "Renamed");
        let deleted = run(&mut s, "config.row", json!({"name":"Renamed","delete":true,"reply":"short"}));
        assert_eq!(deleted["id"], moved["id"]);
        assert_eq!(deleted["deleted"], true);
        assert_eq!(deleted["index"], Value::Null);
        assert_eq!(deleted["row_count"], 300);
        // Without `reply`, an edit still replies with the whole table.
        let full = run(&mut s, "config.row", json!({"name":"row001","values":{"p0":"11 mm"}}));
        assert_eq!(full["rows"].as_array().map(Vec::len), Some(300), "{full}");
    }

    #[test]
    fn configuration_short_replies_keep_row_identity_without_cell_values() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"width","expression":"10 mm"}));
        run(&mut s, "config.configure", json!({"params":["width"]}));
        for i in 0..30 {
            run(&mut s, "config.row", json!({"name":format!("row{i}"),"values":{"width":format!("{} mm", i + 1)},"reply":"short"}));
        }
        let full = run(&mut s, "config.table", json!({}));
        assert_eq!(full, run(&mut s, "config.table", json!({"reply":"full"})));
        let short = run(&mut s, "config.table", json!({"reply":"short"}));
        assert_eq!(short["columns"], full["columns"]);
        assert_eq!(short["active"], full["active"]);
        assert_eq!(short["row_count"], 31);
        for (row, complete) in short["rows"].as_array().unwrap().iter().zip(full["rows"].as_array().unwrap()) {
            assert_eq!(row, &json!({"id":complete["id"],"name":complete["name"]}));
        }
        assert!(short.get("rules").is_none());
        assert!(short.get("style_status").is_none());
        assert!(serde_json::to_vec(&short).unwrap().len() < serde_json::to_vec(&full).unwrap().len());
    }

    #[test]
    fn configuration_short_activation_reports_changed_created_and_removed_bodies() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"width","expression":"10 mm"}));
        run(&mut s, "solid.box", json!({"length":"width","width":5,"height":5,"body_name":"A","name":"Block"}));
        run(&mut s, "solid.box", json!({"length":2,"width":2,"height":2,"corner":[30,0,0],"body_name":"B"}));
        run(&mut s, "config.configure", json!({"params":["width"],"features":["Block"]}));
        run(&mut s, "config.row", json!({"name":"Big","values":{"width":"20 mm"},"reply":"short"}));
        run(&mut s, "config.row", json!({"name":"Without","values":{"suppress:Block":true},"reply":"short"}));
        let short = run(&mut s, "config.activate", json!({"row":"Big","reply":"short"}));
        assert_eq!(short, json!({"active":"Big","row_count":3,"errors":[],"created_bodies":[],"changed_bodies":["A"],"removed_bodies":[]}));
        let unchanged = run(&mut s, "config.activate", json!({"row":"Big","reply":"short"}));
        assert_eq!(unchanged["changed_bodies"], json!([]));
        let removed = run(&mut s, "config.activate", json!({"row":"Without","reply":"short"}));
        assert_eq!(removed["removed_bodies"], json!(["A"]));
        assert_eq!(removed["created_bodies"], json!([]));
        let created = run(&mut s, "config.activate", json!({"row":"Default","reply":"short"}));
        assert_eq!(created["created_bodies"], json!(["A"]));
        assert_eq!(created["removed_bodies"], json!([]));
        let full = run(&mut s, "config.activate", json!({"row":"Default"}));
        for key in ["rows", "columns", "trace", "styles"] {
            assert!(full.get(key).is_some(), "{key}: {full}");
        }
        assert_eq!(full, run(&mut s, "config.activate", json!({"row":"Default","reply":"full"})));
    }

    #[test]
    fn configuration_short_activation_keeps_rebuild_errors() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"radius","expression":"5 mm"}));
        run(&mut s, "solid.sphere", json!({"radius":"radius","name":"Ball"}));
        run(&mut s, "config.configure", json!({"params":["radius"]}));
        run(&mut s, "config.row", json!({"name":"Invalid","values":{"radius":"-1 mm"},"reply":"short"}));
        let full = run(&mut s, "config.activate", json!({"row":"Invalid"}));
        assert!(!full["errors"].as_array().unwrap().is_empty());
        run(&mut s, "config.activate", json!({"row":"Default"}));
        let short = run(&mut s, "config.activate", json!({"row":"Invalid","reply":"short"}));
        assert_eq!(short["active"], "Invalid");
        assert_eq!(short["errors"], full["errors"]);
        assert!(short.get("rows").is_none());
        run(&mut s, "config.activate", json!({"row":"Default"}));
        assert!(s.execute("config.activate", &json!({"row":"Invalid","reply":"short","refuse_failures":true})).is_err());
        assert_eq!(s.doc.configs.active.as_deref(), Some("Default"));
    }

    #[test]
    fn configuration_short_reply_rejects_invalid_modes_before_switching() {
        for level in crate::schema::ParamCheck::ALL {
            let mut s = Session::default();
            run(&mut s, "config.configure", json!({}));
            run(&mut s, "config.row", json!({"name":"Other"}));
            s.param_check = level;
            for reply in [json!(false), json!(1), json!([]), json!({}), json!("brief")] {
                assert!(s.execute("config.activate", &json!({"row":"Other","reply":reply})).is_err(), "{level:?}: {reply}");
                assert_eq!(s.doc.configs.active.as_deref(), Some("Default"));
                assert!(s.execute("config.table", &json!({"reply":reply})).is_err(), "{level:?}: {reply}");
            }
        }
    }

    #[test]
    fn configuration_short_activation_keeps_joint_failures_outside_feature_errors() {
        use solidcraft_doc::joints::{Joint, JointExprs, JointKind, JointOrigin, Snap};

        let mut s = Session::default();
        let arm = run(&mut s, "component.create", json!({"name":"Arm"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "joint.as_built", json!({"type":"rigid","a":0,"b":"Arm","name":"Fixed joint"}));
        let conflict = s.doc_mut().allocate_id().unwrap();
        s.doc_mut().assembly.joints.push(Joint {
            id: conflict,
            name: "Conflicting joint".into(),
            kind: JointKind::Rigid,
            a: JointOrigin::new(0, Snap::Frame { origin: [0.0, 0.0, 0.0].into(), z: [0.0, 0.0, 1.0].into(), x: None }),
            b: JointOrigin::new(arm, Snap::Frame { origin: [25.0, 0.0, 0.0].into(), z: [0.0, 0.0, 1.0].into(), x: None }),
            values: Vec::new(),
            limits: Vec::new(),
            flip: false,
            offset: 0.0,
            offset_xy: [0.0, 0.0],
            angle: 0.0,
            suppressed: true,
            exprs: JointExprs::default(),
            captured: None,
            base_values: None,
            base_exprs: Vec::new(),
            starts_at: None,
            constraint: None,
            center_faces: false,
            dynamics: Vec::new(),
            reverse: false,
        });
        s.refresh();
        let group = run(&mut s, "timeline.group", json!({"name":"Conflict","joints":[conflict]}))["group"].clone();
        run(&mut s, "config.configure", json!({"folders":[group]}));
        run(&mut s, "config.row", json!({"name":"Other","values":{"Conflict":false}}));
        let full = run(&mut s, "config.activate", json!({"row":"Other"}));
        let row = full["rows"].as_array().unwrap().iter().find(|row| row["name"] == "Other").unwrap();
        assert_eq!(full["errors"], json!([]));
        assert!(
            row["failures"]
                .as_array()
                .is_some_and(|failures| failures.iter().any(|failure| failure.as_str().is_some_and(|message| message.contains("Conflicting joint")))),
            "{row}"
        );
        let short = run(&mut s, "config.activate", json!({"row":"Other","reply":"short"}));
        assert_eq!(short["errors"], full["errors"]);
        assert_eq!(short["failures"], row["failures"]);
    }

    #[test]
    fn configuration_short_activation_reports_replaced_mesh_bodies() {
        let mut doc = solidcraft_doc::Document::default();
        doc.add_feature(
            solidcraft_doc::FeatureKind::MeshImport {
                file: "triangle.stl".into(),
                meshes: vec![solidcraft_doc::MeshData {
                    name: "Mesh".into(),
                    positions: vec![0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0].into(),
                    triangles: vec![0, 1, 2].into(),
                    color: None,
                    corner_normals: Default::default(),
                    fan_diagonals: Default::default(),
                }],
            },
            Some("Imported mesh"),
        )
        .unwrap();
        let mut s = Session::new(doc);
        run(&mut s, "parameters.add", json!({"name":"shift","expression":"1 mm"}));
        run(&mut s, "solid.move", json!({"bodies":["Mesh"],"translate":["shift",0,0]}));
        run(&mut s, "config.configure", json!({"params":["shift"]}));
        run(&mut s, "config.row", json!({"name":"Moved","values":{"shift":"2 mm"},"reply":"short"}));
        let reply = run(&mut s, "config.activate", json!({"row":"Moved","reply":"short"}));
        assert_eq!(reply["changed_bodies"], json!(["Mesh"]));
        assert_eq!(reply["errors"], json!([]));
    }

    /// A row's text built from a parameter (`'LONG-' + number(k, 0)`) follows the parameter's
    /// rename, as the text parameter's own expression does, and keeps the parameter from being
    /// deleted while it reads it.
    #[test]
    fn a_text_cell_built_from_a_parameter_follows_its_rename() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "k", "expression": "4", "unit": ""}));
        run(&mut s, "parameters.add", json!({"name": "code", "expression": "'STRIP-' + number(k, 0)", "unit": "text"}));
        run(&mut s, "parameters.add", json!({"name": "tag", "expression": "'T'", "unit": "text"}));
        run(&mut s, "config.configure", json!({"params": ["code", "tag"]}));
        run(&mut s, "config.row", json!({"name": "Long", "values": {"code": "'LONG-' + number(k, 0)", "tag": "k plain"}}));
        run(&mut s, "parameters.rename", json!({"name": "k", "new_name": "n"}));
        let long = s.doc.configs.row(solidcraft_doc::config::RowKey::Name("Long")).map(|r| r.cells.clone());
        assert_eq!(long, Some(vec!["'LONG-' + number(n, 0)".to_string(), "k plain".to_string()]), "a text as typed is not renamed");
        run(&mut s, "config.activate", json!({"row": "Long"}));
        assert_eq!(s.doc.text_value("code", &s.doc.param_values().0).ok().as_deref(), Some("LONG-4"));
        run(&mut s, "config.activate", json!({"row": "Default"}));
        // Only the row reads n now: deleting it is refused, naming the row.
        run(&mut s, "parameters.change", json!({"name": "code", "expression": "'X'"}));
        let e = s.execute("parameters.delete", &json!({"name": "n"})).unwrap_err().to_string();
        assert!(e.contains("Long"), "{e}");
    }

    #[test]
    fn configuration_alternative_body_names_two() {
        check_alternative_body_names(2);
    }

    #[test]
    fn configuration_alternative_body_names_three() {
        check_alternative_body_names(3);
    }

    fn check_coexisting_body_names(configured: bool) {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"name": "First", "body_name": "Nut", "length": 10, "width": 10, "height": 10, "operation": "new"}));
        if configured {
            run(&mut s, "timeline.suppress", json!({"feature": "First", "suppressed": true}));
        }
        run(
            &mut s,
            "solid.box",
            json!({"name": "Second", "body_name": "Nut", "corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new"}),
        );
        if configured {
            run(&mut s, "config.configure", json!({"params": [], "features": ["First", "Second"]}));
            run(&mut s, "config.row", json!({"name": "Both", "values": {"suppress:First": false, "suppress:Second": false}}));
            run(&mut s, "config.row", json!({"name": "Second only", "values": {"suppress:First": true, "suppress:Second": false}}));
            run(&mut s, "config.activate", json!({"row": "Both"}));
        }
        // new_name cannot use the held Nut slot (k=0 < body_names.len()), so it
        // numbers a Body instead. Nut did not advance the counter; Body1 is free
        // and unreserved, hence the second coexisting box gets Body1.
        assert_eq!(s.doc.features.iter().find(|f| f.name == "Second").unwrap().body_names, vec!["Body1"]);
        run(
            &mut s,
            "solid.cylinder",
            json!({"name": "Bore", "diameter": 2, "height": 12, "base": [25, 5, -1], "axis": "Z", "operation": "cut", "targets": ["Body1"]}),
        );
        run(&mut s, "timeline.suppress", json!({"feature": "First", "suppressed": true}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        assert!(s.model.state().body("Body1").is_some());
        assert_eq!(s.doc.features.iter().find(|f| f.name == "Second").unwrap().body_names, vec!["Body1"]);
        let bore = s.doc.features.iter().find(|f| f.name == "Bore").unwrap();
        let result = s.model.result(bore.id).unwrap();
        assert!(!result.skipped && result.error.is_none());
    }

    #[test]
    fn coexisting_body_names_stay_pinned_after_plain_suppression() {
        check_coexisting_body_names(false);
    }

    /// Renaming the active row keeps what Update from Design compares with: it still lists only
    /// the changes made since the row was put on the design, not every change since the design
    /// was opened.
    #[test]
    fn renaming_the_active_row_keeps_what_update_from_design_compares_with() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
        run(&mut s, "config.configure", json!({"params": ["w"]}));
        run(&mut s, "parameters.add", json!({"name": "extra", "expression": "5 mm"}));
        run(&mut s, "config.row", json!({"name": "Wide", "values": {"w": "20 mm"}}));
        run(&mut s, "config.activate", json!({"row": "Wide"}));
        let res = run(&mut s, "config.update_from_design", json!({}));
        assert_eq!(res["not_captured"], json!([]), "{res}");
        run(&mut s, "config.row", json!({"name": "Wide", "rename": "Broad"}));
        let res = run(&mut s, "config.update_from_design", json!({}));
        assert_eq!(res["not_captured"], json!([]), "{res}");
        // A change made after the rename is still listed.
        run(&mut s, "parameters.change", json!({"name": "extra", "expression": "6 mm"}));
        let res = run(&mut s, "config.update_from_design", json!({}));
        assert_eq!(res["not_captured"], json!(["param:extra"]), "{res}");
    }

    /// A saved clash check names the row it was made in, so a rename takes the check with it: a
    /// clash fixed afterwards is still reported fixed.
    #[test]
    fn renaming_a_row_keeps_its_saved_clash_findings() {
        let mut s = Session::default();
        for (name, x) in [("Plate", 0), ("Clash", 5)] {
            run(
                &mut s,
                "solid.box",
                json!({"body_name": name, "length": 10, "width": 10, "height": 10, "corner": [x, 0, 0], "operation": "new_body"}),
            );
        }
        run(&mut s, "parameters.add", json!({"name": "w", "expression": "10 mm"}));
        run(&mut s, "config.configure", json!({"params": ["w"]}));
        run(&mut s, "assembly.clash_review.save_check", json!({"clearance": 0.5}));
        run(&mut s, "config.row", json!({"name": "Default", "rename": "Base"}));
        let saved = &s.doc.assembly.clash_review;
        assert_eq!(saved.check.as_ref().and_then(|c| c.configuration.as_deref()), Some("Base"));
        assert!(saved.findings.iter().all(|f| f.configuration.as_deref() == Some("Base")), "{saved:?}");
        run(&mut s, "solid.move", json!({"bodies": ["Clash"], "translate": [40, 0, 0]}));
        let r = run(&mut s, "inspect.clearance", json!({"clearance": 0.5, "review": true}));
        assert_eq!(r["review"]["counts"]["fixed"], 1, "{r}");
    }

    #[test]
    fn configuration_coexisting_body_names_stay_pinned() {
        check_coexisting_body_names(true);
    }

    #[test]
    fn editing_rows_to_prove_alternatives_restores_an_existing_pin_immediately() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"name": "First", "body_name": "Nut", "length": 10, "width": 10, "height": 10, "operation": "new"}));
        run(
            &mut s,
            "solid.box",
            json!({"name": "Second", "body_name": "Nut", "corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new"}),
        );
        run(&mut s, "timeline.suppress", json!({"feature": "First", "suppressed": true}));
        run(&mut s, "config.configure", json!({"params": [], "features": ["First", "Second"]}));
        run(&mut s, "config.row", json!({"name": "Variant", "values": {"suppress:First": false, "suppress:Second": false}}));
        assert!(s.model.state().body("Nut").is_some());
        run(&mut s, "config.row", json!({"name": "Variant", "values": {"suppress:First": true, "suppress:Second": false}}));
        assert_eq!(s.doc.features.iter().find(|f| f.name == "Second").unwrap().body_names, vec!["Nut"]);
        assert!(s.model.state().body("Nut").is_some());
        assert!(s.model.state().body("Body1").is_none());
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
    }

    #[test]
    fn explicitly_numbered_body_name_without_alternative_stays_unchanged() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"name": "First", "body_name": "Nut", "length": 10, "width": 10, "height": 10, "operation": "new"}));
        run(
            &mut s,
            "solid.box",
            json!({"name": "Second", "body_name": "Nut (2)", "corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new"}),
        );
        run(&mut s, "config.configure", json!({"params": [], "features": ["First"]}));
        run(&mut s, "config.row", json!({"name": "Without first", "values": {"suppress:First": true}}));
        run(&mut s, "config.activate", json!({"row": "Without first"}));
        assert!(s.model.state().body("Nut (2)").is_some());
        assert_eq!(s.doc.features.iter().find(|f| f.name == "Second").unwrap().body_names, vec!["Nut (2)"]);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
    }

    #[test]
    fn two_features_with_one_name_get_a_column_each_keyed_by_id() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"name": "Plate", "body_name": "Plate", "length": 40, "width": 10, "height": 2, "operation": "new"}));
        for (body, x) in [("A", 2), ("B", 20)] {
            run(
                &mut s,
                "solid.box",
                json!({"name": "Peg", "body_name": body, "corner": [x, 2, 2], "length": 2, "width": 2, "height": 4, "operation": "new"}),
            );
        }
        let ids: Vec<u64> = s.doc.features.iter().filter(|f| f.name == "Peg").map(|f| f.id).collect();
        let [first, second] = ids[..] else { panic!("two pegs: {ids:?}") };
        let refused = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_err().to_string();
        // The shared name picks out neither peg: refused, naming both ids, not the first taken.
        let shared = format!("several features are named `Peg` (ids: {first}, {second})");
        assert!(refused(&mut s, "config.configure", json!({"features": ["Peg"]})).contains(&shared));
        assert!(s.doc.configs.columns.is_empty());
        run(&mut s, "config.configure", json!({"features": [second]}));
        run(&mut s, "config.column", json!({"feature": first}));
        let (first_key, second_key) = (format!("suppress:{first}"), format!("suppress:{second}"));
        let table = run(&mut s, "config.table", json!({}));
        assert_eq!(table["columns"], json!([second_key, first_key]));
        assert_eq!(table["rows"][0]["values"], json!({&second_key: "false", &first_key: "false"}));
        // Each peg's cell is set by its own key; the bare shared name is no column.
        run(&mut s, "config.row", json!({"name": "No B", "values": {&second_key: true}}));
        let row = &run(&mut s, "config.table", json!({}))["rows"][1]["values"];
        assert_eq!(row, &json!({&second_key: "true", &first_key: "false"}));
        assert!(refused(&mut s, "config.row", json!({"name": "X", "values": {"Peg": true}})).contains("`Peg` is not a column"));
        let rule = json!({"id": "r1", "name": "r", "condition": {"type": "always"}, "effect": {"type": "drive_suppression", "feature": "Peg", "value": true}});
        assert!(refused(&mut s, "config.rule", json!({ "rule": rule })).contains(&shared));
        run(&mut s, "config.activate", json!({"row": "No B"}));
        assert_eq!(s.doc.features.iter().filter(|f| f.name == "Peg").map(|f| f.suppressed).collect::<Vec<_>>(), [false, true]);
        // A change no column holds is named by the same key.
        run(&mut s, "config.column", json!({"feature": first, "delete": true}));
        run(&mut s, "timeline.suppress", json!({"feature": first, "suppressed": true}));
        assert_eq!(run(&mut s, "config.update_from_design", json!({"row": "No B"}))["not_captured"], json!([first_key]));
        // Renamed apart, each peg is keyed by its own name again.
        run(&mut s, "timeline.rename", json!({"feature": second, "name": "Pin"}));
        assert_eq!(run(&mut s, "config.table", json!({}))["columns"], json!(["suppress:Pin"]));
    }

    #[test]
    fn explicitly_numbered_configuration_alternative_keeps_its_cut_target() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"name": "First", "body_name": "Nut", "length": 10, "width": 10, "height": 10, "operation": "new"}));
        run(
            &mut s,
            "solid.box",
            json!({"name": "Second", "body_name": "Nut (2)", "corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new"}),
        );
        run(
            &mut s,
            "solid.cylinder",
            json!({"name": "Bore", "diameter": 2, "height": 12, "base": [25, 5, -1], "axis": "Z", "operation": "cut", "targets": ["Nut (2)"]}),
        );
        run(&mut s, "timeline.suppress", json!({"feature": "First", "suppressed": true}));
        run(&mut s, "config.configure", json!({"params": [], "features": ["First", "Second"]}));
        run(&mut s, "config.row", json!({"name": "First only", "values": {"suppress:First": false, "suppress:Second": true}}));
        run(&mut s, "config.row", json!({"name": "Second only", "values": {"suppress:First": true, "suppress:Second": false}}));
        run(&mut s, "config.activate", json!({"row": "Second only"}));
        let second = s.doc.features.iter().find(|f| f.name == "Second").unwrap();
        assert_eq!(second.body_names, vec!["Nut (2)"]);
        assert_eq!(second.requested_body_names, vec!["Nut (2)"]);
        assert!(s.model.state().body("Nut (2)").is_some());
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let bore = s.doc.features.iter().find(|f| f.name == "Bore").unwrap();
        let result = s.model.result(bore.id).unwrap();
        assert!(!result.skipped && result.error.is_none());
    }

    #[test]
    fn recorded_body_name_request_survives_save_before_configuration_authoring() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"name": "First", "body_name": "Nut", "length": 10, "width": 10, "height": 10, "operation": "new"}));
        run(
            &mut s,
            "solid.box",
            json!({"name": "Second", "body_name": "Nut", "corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new"}),
        );
        let second = s.doc.features.iter().find(|f| f.name == "Second").unwrap();
        assert_eq!(second.body_names, vec!["Body1"]);
        assert_eq!(second.requested_body_names, vec!["Nut"]);
        let saved = s.doc.to_json();
        let mut s = Session::new(solidcraft_doc::format::read(&saved).unwrap());
        assert_eq!(s.doc.features.iter().find(|f| f.name == "Second").unwrap().requested_body_names, vec!["Nut"]);
        run(&mut s, "timeline.suppress", json!({"feature": "First", "suppressed": true}));
        run(&mut s, "config.configure", json!({"params": [], "features": ["First", "Second"]}));
        run(&mut s, "config.row", json!({"name": "First only", "values": {"suppress:First": false, "suppress:Second": true}}));
        run(&mut s, "config.row", json!({"name": "Second only", "values": {"suppress:First": true, "suppress:Second": false}}));
        run(&mut s, "config.activate", json!({"row": "Second only"}));
        let second = s.doc.features.iter().find(|f| f.name == "Second").unwrap();
        assert_eq!(second.body_names, vec!["Nut"]);
        assert_eq!(second.requested_body_names, vec!["Nut"]);
        assert!(s.model.state().body("Nut").is_some());
        assert!(s.model.state().body("Body1").is_none());
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
    }

    /// #29393: two cuts that keep what they remove, both asked to name it Slug, are configuration
    /// alternatives. Created while both are active, the second's kept body gets another name;
    /// with only the second active it is Slug, the 2 × 2 × 10 core it took at x 26..28.
    #[test]
    fn a_kept_body_name_request_returns_when_its_configuration_alternative_is_suppressed() {
        use solidcraft_geom::MeshGeom as _;
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"name": "Plate", "body_name": "Plate", "length": 40, "width": 10, "height": 10, "operation": "new"}));
        let core = |s: &mut Session, name: &str, x: f64| {
            let sketch = format!("{name} hole");
            run(s, "sketch.create", json!({"plane": "XY", "name": sketch}));
            run(s, "sketch.rectangle.two_point", json!({"p0": [x, 4], "p1": [x + 2.0, 6]}));
            run(s, "sketch.finish", json!({}));
            run(
                s,
                "solid.extrude",
                json!({"sketch": sketch, "distance": 10, "operation": "cut", "targets": ["Plate"], "name": name, "keep_removed": true, "body_name": "Slug"}),
            );
        };
        core(&mut s, "First", 6.0);
        core(&mut s, "Second", 26.0);
        assert!(s.model.state().body("Slug").is_some());
        run(&mut s, "timeline.suppress", json!({"feature": "First", "suppressed": true}));
        run(&mut s, "config.configure", json!({"params": [], "features": ["First", "Second"]}));
        run(&mut s, "config.row", json!({"name": "First only", "values": {"suppress:First": false, "suppress:Second": true}}));
        run(&mut s, "config.row", json!({"name": "Second only", "values": {"suppress:First": true, "suppress:Second": false}}));
        run(&mut s, "config.activate", json!({"row": "Second only"}));
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        let world = s.world_state().unwrap();
        let slug = world.body("Slug").unwrap_or_else(|| panic!("no Slug: {names:?}")).mesh().bounds();
        assert_eq!([slug.min.x, slug.max.x].map(|x| (x * 1e6).round() / 1e6), [26.0, 28.0]);
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
    }

    /// #29393: as above, but a box outside the table took Slug while the first cut was
    /// suppressed. The second cut's kept body cannot have Slug back while the box holds it, so it
    /// keeps the name it has, that is the name saved for it, and no pass tries to restore Slug.
    #[test]
    fn a_kept_body_name_request_held_by_an_active_body_outside_the_table_is_not_restored() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"name": "Plate", "body_name": "Plate", "length": 40, "width": 10, "height": 10, "operation": "new"}));
        let core = |s: &mut Session, name: &str, x: f64| {
            let sketch = format!("{name} hole");
            run(s, "sketch.create", json!({"plane": "XY", "name": sketch}));
            run(s, "sketch.rectangle.two_point", json!({"p0": [x, 4], "p1": [x + 2.0, 6]}));
            run(s, "sketch.finish", json!({}));
            run(
                s,
                "solid.extrude",
                json!({"sketch": sketch, "distance": 10, "operation": "cut", "targets": ["Plate"], "name": name, "keep_removed": true, "body_name": "Slug"}),
            );
        };
        core(&mut s, "First", 6.0);
        run(&mut s, "timeline.suppress", json!({"feature": "First", "suppressed": true}));
        run(
            &mut s,
            "solid.box",
            json!({"name": "Tag", "body_name": "Slug", "corner": [0, 20, 0], "length": 5, "width": 5, "height": 5, "operation": "new"}),
        );
        core(&mut s, "Second", 26.0);
        run(&mut s, "config.configure", json!({"params": [], "features": ["First", "Second"]}));
        run(&mut s, "config.row", json!({"name": "First only", "values": {"suppress:First": false, "suppress:Second": true}}));
        run(&mut s, "config.row", json!({"name": "Second only", "values": {"suppress:First": true, "suppress:Second": false}}));
        run(&mut s, "config.activate", json!({"row": "Second only"}));
        let second = s.doc.features.iter().find(|f| f.name == "Second").unwrap().kept_names.clone();
        let names: Vec<String> = s.model.state().bodies.iter().map(|b| b.name.clone()).collect();
        assert_eq!(second.len(), 1, "{second:?}");
        assert_ne!(second[0], "Slug", "bodies {names:?}");
        assert!(names.contains(&second[0]), "saved {second:?}, bodies {names:?}");
        assert!(names.contains(&"Slug".to_string()), "{names:?}");
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        // Nothing is left to restore, so opening the design does not rebuild it to restore Slug.
        assert!(!Session::doc_needs_configuration_body_name_restoration(&s.doc));
    }

    /// Regression (#25969): two features created unsuppressed with the same `body_name` can be
    /// switched by configuration rows even when the auto-created `Default` row keeps both active,
    /// including after saving/reopening, previewing, switching back through `Default`, and driving
    /// suppression by rules.
    #[test]
    fn configuration_rows_switch_between_coexisting_default_alternatives() {
        let mut s = Session::default();
        run(
            &mut s,
            "solid.box",
            json!({"length": "20 mm", "width": "10 mm", "height": "2 mm", "corner": [0, 0, 0], "operation": "new", "body_name": "plate", "name": "plate"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"length": "2 mm", "width": "2 mm", "height": "3 mm", "corner": [4, 4, 2], "operation": "new", "body_name": "peg", "name": "peg_A"}),
        );
        run(
            &mut s,
            "solid.box",
            json!({"length": "2 mm", "width": "2 mm", "height": "8 mm", "corner": [4, 4, 2], "operation": "new", "body_name": "peg", "name": "peg_B"}),
        );
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"bodies": ["peg"], "dir1": [1, 0, 0], "count1": 3, "spacing1": "5 mm", "body_name_template": "peg_{i}", "body_name_start": 2}),
        );
        run(&mut s, "appearance.assign", json!({"bodies": ["peg"], "color": "#ff8000"}));
        let orange = s.doc.appearances.bodies.get("peg").cloned().expect("peg is orange");
        // Both peg_A and peg_B are unsuppressed when configuring, so Default has both active.
        run(&mut s, "config.configure", json!({"features": ["peg_A", "peg_B"]}));
        run(&mut s, "config.row", json!({"name": "A", "values": {"suppress:peg_A": false, "suppress:peg_B": true}}));
        run(&mut s, "config.row", json!({"name": "B", "values": {"suppress:peg_A": true, "suppress:peg_B": false}}));
        run(&mut s, "config.activate", json!({"row": "A"}));

        // Save and reopen before activating row B, matching #25969's workflow.
        let saved = s.doc.to_json();
        let mut s = Session::new(solidcraft_doc::format::read(&saved).unwrap());
        let before_preview = s.doc.clone();
        run(&mut s, "config.preview", json!({"row": "B"}));
        assert_eq!(s.doc, before_preview, "previewing row B must not mutate the document");

        // Row B activates peg_B under its requested name `peg`, so downstream pattern & look work.
        run(&mut s, "config.activate", json!({"row": "B"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        assert_eq!(s.doc.features.iter().find(|f| f.name == "peg_B").unwrap().body_names, vec!["peg"]);
        let st = s.model.state();
        for name in ["plate", "peg", "peg_2", "peg_3"] {
            assert!(st.body(name).is_some(), "missing body `{name}` in row B");
        }
        assert_eq!(s.doc.model_body_look(st.body("peg").unwrap()), Some(orange.clone()));
        // plate (400) + 3 tall pegs (3 * 2 * 2 * 8 = 96) = 496 mm^3.
        assert!((volume(&mut s) - 496.0).abs() < 1e-4, "row B volume={}", volume(&mut s));

        // Switching through Default (both active) and back to B and A keeps working cleanly.
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert!(s.model.results.iter().all(|r| r.error.is_none()), "{:?}", s.model.results);
        let default_b_names = s.doc.features.iter().find(|f| f.name == "peg_B").unwrap().body_names.clone();
        assert_eq!(default_b_names.len(), 1);
        assert_ne!(default_b_names[0], "peg", "coexisting Default row must disambiguate peg_B");
        assert!(s.model.state().body(&default_b_names[0]).is_some());
        run(&mut s, "config.activate", json!({"row": "B"}));
        assert_eq!(s.doc.features.iter().find(|f| f.name == "peg_B").unwrap().body_names, vec!["peg"]);
        assert!((volume(&mut s) - 496.0).abs() < 1e-4, "row B after Default volume={}", volume(&mut s));
        run(&mut s, "config.activate", json!({"row": "A"}));
        // plate (400) + 3 short pegs (3 * 2 * 2 * 3 = 36) = 436 mm^3.
        assert!((volume(&mut s) - 436.0).abs() < 1e-4, "row A volume={}", volume(&mut s));

        // Unconfigured active feature holding `peg` prevents a configured alternative from taking it.
        let mut guarded = Session::default();
        run(
            &mut guarded,
            "solid.box",
            json!({"length": "2 mm", "width": "2 mm", "height": "2 mm", "corner": [0, 0, 0], "operation": "new", "body_name": "peg", "name": "Fixed"}),
        );
        run(
            &mut guarded,
            "solid.box",
            json!({"length": "2 mm", "width": "2 mm", "height": "3 mm", "corner": [10, 0, 0], "operation": "new", "body_name": "peg", "name": "peg_A"}),
        );
        run(
            &mut guarded,
            "solid.box",
            json!({"length": "2 mm", "width": "2 mm", "height": "8 mm", "corner": [20, 0, 0], "operation": "new", "body_name": "peg", "name": "peg_B"}),
        );
        run(&mut guarded, "config.configure", json!({"features": ["peg_A", "peg_B"]}));
        run(&mut guarded, "config.row", json!({"name": "B", "values": {"suppress:peg_A": true, "suppress:peg_B": false}}));
        run(&mut guarded, "config.activate", json!({"row": "B"}));
        assert_eq!(guarded.doc.features.iter().find(|f| f.name == "Fixed").unwrap().body_names, vec!["peg"]);
        assert_ne!(guarded.doc.features.iter().find(|f| f.name == "peg_B").unwrap().body_names, vec!["peg"]);

        // Rule-driven suppression via parameters.change also restores the active alternative's name.
        let mut ruled = Session::default();
        run(&mut ruled, "parameters.add", json!({"name": "tall", "expression": "0", "unit": ""}));
        let peg_a = run(
            &mut ruled,
            "solid.box",
            json!({"length": "2 mm", "width": "2 mm", "height": "3 mm", "corner": [0, 0, 0], "operation": "new", "body_name": "peg", "name": "peg_A"}),
        )["feature"]
            .as_u64()
            .unwrap();
        let peg_b = run(
            &mut ruled,
            "solid.box",
            json!({"length": "2 mm", "width": "2 mm", "height": "8 mm", "corner": [0, 0, 0], "operation": "new", "body_name": "peg", "name": "peg_B"}),
        )["feature"]
            .as_u64()
            .unwrap();
        run(&mut ruled, "solid.pattern.rectangular", json!({"bodies": ["peg"], "dir1": [1, 0, 0], "count1": 2, "spacing1": "5 mm"}));
        run(&mut ruled, "config.configure", json!({"params": ["tall"]}));
        run(
            &mut ruled,
            "config.rule",
            json!({"rules": [
                {"id": "off_a", "name": "Suppress A when tall", "enabled": true,
                 "condition": {"type": "parameter", "parameter": "tall", "operator": "ge", "expression": "1"},
                 "effect": {"type": "drive_suppression", "feature": peg_a, "value": true}},
                {"id": "on_b", "name": "Keep B when tall", "enabled": true,
                 "condition": {"type": "parameter", "parameter": "tall", "operator": "ge", "expression": "1"},
                 "effect": {"type": "drive_suppression", "feature": peg_b, "value": false}}
            ]}),
        );
        run(&mut ruled, "parameters.change", json!({"name": "tall", "expression": "1"}));
        assert!(ruled.model.results.iter().all(|r| r.error.is_none()), "{:?}", ruled.model.results);
        assert!(ruled.model.state().body("peg").is_some());
        assert!((volume(&mut ruled) - 64.0).abs() < 1e-4, "rule-switched volume={}", volume(&mut ruled));

        // An unrelated rule switch must not rename a coexisting feature whose peer was plainly suppressed.
        let mut isolated = Session::default();
        run(&mut isolated, "parameters.add", json!({"name": "hide_c", "expression": "0", "unit": ""}));
        run(
            &mut isolated,
            "solid.box",
            json!({"length": 10, "width": 10, "height": 10, "corner": [0, 0, 0], "operation": "new", "body_name": "peg", "name": "peg_A"}),
        );
        run(
            &mut isolated,
            "solid.box",
            json!({"length": 10, "width": 10, "height": 10, "corner": [20, 0, 0], "operation": "new", "body_name": "peg", "name": "peg_B"}),
        );
        let extra = run(
            &mut isolated,
            "solid.box",
            json!({"length": 5, "width": 5, "height": 5, "corner": [40, 0, 0], "operation": "new", "body_name": "Extra", "name": "Extra"}),
        )["feature"]
            .as_u64()
            .unwrap();
        run(
            &mut isolated,
            "solid.cylinder",
            json!({"name": "Bore", "diameter": 2, "height": 12, "base": [25, 5, -1], "axis": "Z", "operation": "cut", "targets": ["Body1"]}),
        );
        run(&mut isolated, "config.configure", json!({"params": ["hide_c"], "features": ["peg_A", "peg_B", "Extra"]}));
        run(
            &mut isolated,
            "config.rule",
            json!({"rule": {"id": "hide_extra", "name": "Hide Extra", "enabled": true,
                "condition": {"type": "parameter", "parameter": "hide_c", "operator": "ge", "expression": "1"},
                "effect": {"type": "drive_suppression", "feature": extra, "value": true}}}),
        );
        run(&mut isolated, "timeline.suppress", json!({"feature": "peg_A", "suppressed": true}));
        assert_eq!(isolated.doc.features.iter().find(|f| f.name == "peg_B").unwrap().body_names, vec!["Body1"]);
        run(&mut isolated, "parameters.change", json!({"name": "hide_c", "expression": "1"}));
        assert_eq!(
            isolated.doc.features.iter().find(|f| f.name == "peg_B").unwrap().body_names,
            vec!["Body1"],
            "unrelated rule switch must preserve Body1 pin for downstream Bore"
        );
        assert!(isolated.model.results.iter().all(|r| r.error.is_none()), "{:?}", isolated.model.results);
    }

    #[test]
    fn explicit_body_name_changes_update_a_recorded_request() {
        for (command, params) in [
            ("body.rename", json!({"body": "Body1", "name": "Chosen"})),
            ("timeline.edit", json!({"feature": "Second", "set": {"body_names": ["Nut (2)"]}})),
            (
                "timeline.redefine",
                json!({"feature": "Second", "command": "solid.box", "params": {"body_name": "Nut (2)", "corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new"}}),
            ),
        ] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"name": "First", "body_name": "Nut", "length": 10, "width": 10, "height": 10, "operation": "new"}));
            run(
                &mut s,
                "solid.box",
                json!({"name": "Second", "body_name": "Nut", "corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "operation": "new"}),
            );
            assert_eq!(s.doc.features.iter().find(|f| f.name == "Second").unwrap().requested_body_names, vec!["Nut"]);
            run(&mut s, command, params);
            assert_eq!(
                s.doc.features.iter().find(|f| f.name == "Second").unwrap().requested_body_names,
                vec![if command == "body.rename" { "Chosen" } else { "Nut (2)" }],
                "{command}"
            );
            run(&mut s, "timeline.suppress", json!({"feature": "First", "suppressed": true}));
            run(&mut s, "config.configure", json!({"params": [], "features": ["First", "Second"]}));
            run(&mut s, "config.row", json!({"name": "Second only", "values": {"suppress:First": true, "suppress:Second": false}}));
            let name = if command == "body.rename" { "Chosen" } else { "Nut (2)" };
            assert!(s.model.state().body(name).is_some(), "{command}");
            assert!(s.model.results.iter().all(|r| r.error.is_none()));
        }
    }

    /// A placed copy's body name (`KB (K:2)`, as inspect.measure lists it) means the body it
    /// shows: the column is keyed by that body's own name, for every placement.
    #[test]
    fn a_column_by_a_placed_copys_name_is_keyed_by_the_body_it_shows() {
        let mut s = Session::default();
        run(&mut s, "component.create", json!({"name": "K"}));
        run(&mut s, "solid.box", json!({"body_name": "KB", "length": 10, "width": 10, "height": 10}));
        run(&mut s, "occurrence.copy", json!({"component": "K", "translate": [30, 0, 0]}));
        run(&mut s, "config.column", json!({"material": "KB (K:2)"}));
        assert!(s.doc.configs.columns.contains(&super::Column::Material("KB".into())), "{:?}", s.doc.configs.columns);
        let err = s.execute("config.column", &json!({"material": "KB (K:9)"})).unwrap_err().to_string();
        assert!(err.contains("no body `KB (K:9)`"), "{err}");
    }

    /// A row a motion study switches to is not deleted: a row made later under its name would be switched to.
    #[test]
    fn a_row_a_motion_study_switches_to_is_not_deleted() {
        let mut s = Session::default();
        run(&mut s, "config.row", json!({"name": "Closed"}));
        run(&mut s, "config.row", json!({"name": "Open"}));
        run(&mut s, "motion.study", json!({"name": "S", "steps": 10, "configs": [{"step": 0, "config": "Closed"}, {"step": 5, "config": "Open"}]}));
        let e = s.execute("config.row", &json!({"name": "Open", "delete": true})).unwrap_err().to_string();
        assert!(e.contains("motion study `S`") && e.contains("`Open`"), "{e}");
        assert_eq!(s.doc.configs.rows.len(), 2);
        let study = s.doc.assembly.studies[0].id;
        run(&mut s, "motion.study", json!({"study": study, "configs": [{"step": 0, "config": "Closed"}]}));
        run(&mut s, "config.row", json!({"name": "Open", "delete": true}));
        assert_eq!(s.doc.configs.rows.len(), 1);
    }

    fn run(s: &mut Session, id: &str, p: Value) -> Value {
        match s.execute(id, &p) {
            Ok(v) => v,
            Err(e) => panic!("{id} {p}: {e}"),
        }
    }

    fn volume(s: &mut Session) -> f64 {
        run(s, "inspect.measure", json!({}))["total"]["volume_mm3"].as_f64().unwrap_or(f64::NAN)
    }

    /// A mirror of a placed body depends on where the body is shown, which its fingerprint
    /// leaves out: going back to a row after the body moved mirrors it where it is now, not where
    /// it was when the row was built.
    #[test]
    fn going_back_to_a_row_mirrors_a_placed_body_where_it_is_now() {
        use solidcraft_geom::MeshGeom as _;
        let mut s = Session::default();
        let c = run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
        let occurrence = c["occurrence"].as_u64().unwrap();
        run(&mut s, "solid.box", json!({"corner": [10, 0, 0], "length": 20, "width": 4, "height": 6, "body_name": "ArmBody"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "translate": [30, 50, 0]}));
        let copy = run(&mut s, "solid.mirror", json!({"bodies": ["ArmBody"], "plane": "YZ"}))["created_bodies"][0].as_str().unwrap().to_string();
        run(&mut s, "solid.box", json!({"corner": [0, -40, 0], "length": 5, "width": 5, "height": 5, "name": "Extra", "operation": "new"}));
        run(&mut s, "config.configure", json!({"features": ["Extra"]}));
        run(&mut s, "config.row", json!({"name": "A"}));
        run(&mut s, "config.row", json!({"name": "B", "values": {"suppress:Extra": true}}));
        run(&mut s, "config.activate", json!({"row": "A"}));
        run(&mut s, "config.activate", json!({"row": "B"}));
        run(&mut s, "occurrence.move", json!({"occurrence": occurrence, "space": "world", "translate": [0, 200, 0]}));
        run(&mut s, "config.activate", json!({"row": "A"}));
        let bounds = |s: &Session, body: &str| s.world_state().unwrap().body(body).unwrap().mesh().bounds();
        let (arm, mirrored) = (bounds(&s, "ArmBody"), bounds(&s, &copy));
        assert!((mirrored.min.y - arm.min.y).abs() < 1e-6 && (mirrored.max.x + arm.min.x).abs() < 1e-6, "{arm:?} {mirrored:?}");
    }

    /// A new row whose features are on the inputs another row built them on takes that row's
    /// results (a copy of a row with a later feature suppressed shares all the features before).
    #[test]
    fn a_new_row_takes_the_results_of_a_row_built_before() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "name": "Base"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [2, 2, 5], "name": "Boss"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [30, 0, 0], "operation": "new", "name": "Late"}));
        run(&mut s, "config.configure", json!({"features": ["Boss", "Late"]}));
        run(&mut s, "config.row", json!({"name": "With"}));
        run(&mut s, "config.row", json!({"name": "Without", "values": {"suppress:Boss": true}}));
        run(&mut s, "config.activate", json!({"row": "With"}));
        *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
        let built: Vec<_> = s.model.results.iter().map(|r| r.state.clone()).collect();
        run(&mut s, "config.activate", json!({"row": "Without"}));
        run(&mut s, "config.row", json!({"name": "With, no late box", "from": "With", "values": {"suppress:Late": true}}));
        run(&mut s, "config.activate", json!({"row": "With, no late box"}));
        for (r, b) in s.model.results.iter().zip(&built).take(2) {
            assert!(std::sync::Arc::ptr_eq(&r.state, b), "{} computed again", r.name);
        }
        assert!((volume(&mut s) - 1125.0).abs() < 1e-6);
    }

    /// Going back to a row built before takes that row's results, though the cache dropped them
    /// (it holds only the last state here, as for a large design): the features it changes are
    /// not computed again, so each result is the very state the row built.
    #[test]
    fn going_back_to_a_row_takes_the_results_it_built() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 10, "height": 5, "name": "Base"}));
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [2, 2, 5], "name": "Boss"}));
        for x in [30, 40, 50] {
            run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [x, 0, 0], "operation": "new"}));
        }
        run(&mut s, "config.configure", json!({"features": ["Boss"]}));
        run(&mut s, "config.row", json!({"name": "With"}));
        run(&mut s, "config.row", json!({"name": "Without", "values": {"suppress:Boss": true}}));
        run(&mut s, "config.activate", json!({"row": "With"}));
        *s.model.cache.lock().unwrap() = solidcraft_doc::EvalCache::with_budget(1);
        let built: Vec<_> = s.model.results.iter().map(|r| r.state.clone()).collect();
        run(&mut s, "config.activate", json!({"row": "Without"}));
        assert!((volume(&mut s) - (1000.0 + 3.0 * 125.0)).abs() < 1e-6);
        run(&mut s, "config.activate", json!({"row": "With"}));
        assert_eq!(s.model.results.len(), built.len());
        for (r, b) in s.model.results.iter().zip(&built) {
            assert!(std::sync::Arc::ptr_eq(&r.state, b), "{} computed again", r.name);
        }
        assert!((volume(&mut s) - (1125.0 + 3.0 * 125.0)).abs() < 1e-6);
        // A feature added at the end since the row was left: the features before it still take
        // what the row built.
        let without: Vec<_> = s
            .row_models
            .iter()
            .find(|(id, _)| Some(*id) == s.doc.configs.row(solidcraft_doc::config::RowKey::Name("Without")).map(|r| r.id))
            .map(|(_, m)| m.results.iter().map(|r| r.state.clone()).collect())
            .unwrap();
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [70, 0, 0], "operation": "new", "name": "Late"}));
        run(&mut s, "config.activate", json!({"row": "Without"}));
        for (r, b) in s.model.results.iter().zip(&without) {
            assert!(std::sync::Arc::ptr_eq(&r.state, b), "{} computed again after a feature was added", r.name);
        }
        // Only the last two rows left are kept.
        for name in ["Third", "Fourth"] {
            run(&mut s, "config.row", json!({"name": name, "values": {"suppress:Boss": true}}));
            run(&mut s, "config.activate", json!({"row": name}));
        }
        run(&mut s, "config.activate", json!({"row": "Without"}));
        let names: Vec<_> = s.row_models.iter().map(|(id, _)| s.doc.configs.rows.iter().find(|r| r.id == *id).map(|r| r.name.clone())).collect();
        assert_eq!(names, [Some("Fourth".to_string()), Some("Third".to_string())]);
        // Compute All starts again from nothing: it forgets them.
        run(&mut s, "timeline.compute_all", json!({}));
        assert!(s.row_models.is_empty());
        // So does a rebuild on another kernel: a row built on the kernel before is not taken.
        run(&mut s, "config.activate", json!({"row": "With"}));
        assert!(!s.row_models.is_empty());
        s.rebuild_on_kernel();
        assert!(s.row_models.is_empty(), "rows built on the kernel before are forgotten");
    }

    /// Rows have fixed ids (#14750): `config.table` lists them, and activate, preview and row take
    /// a row by its id or its name. A rename keeps the id and the active row, a row named after
    /// another's id is still that name, and a new row never takes a deleted row's id.
    #[test]
    fn rows_are_named_by_their_id_or_their_name() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "W", "expression": "10 mm"}));
        run(&mut s, "solid.box", json!({"length": "W", "width": 10, "height": 10}));
        run(&mut s, "config.configure", json!({"params": ["W"]}));
        let id_of =
            |t: &Value, name: &str| t["rows"].as_array().and_then(|rows| rows.iter().find(|r| r["name"] == name)).and_then(|r| r["id"].as_u64());
        let t = run(&mut s, "config.row", json!({"name": "Long", "values": {"W": "30 mm"}}));
        let (default, long) = (id_of(&t, "Default").unwrap(), id_of(&t, "Long").unwrap());
        assert_ne!(default, long);
        run(&mut s, "config.activate", json!({"row": long}));
        assert!((volume(&mut s) - 3000.0).abs() < 1e-6, "{}", volume(&mut s));
        assert_eq!(run(&mut s, "config.table", json!({}))["active"], json!("Long"));
        let t = run(&mut s, "config.row", json!({"name": long, "rename": "Longer"}));
        assert_eq!((id_of(&t, "Longer"), &t["active"]), (Some(long), &json!("Longer")));
        assert_eq!(run(&mut s, "config.preview", json!({"row": long}))["preview"], true);
        // A row named after Longer's id, a copy of Default: the text is its name, the number Longer's id.
        run(&mut s, "config.row", json!({"name": long.to_string(), "from": default}));
        run(&mut s, "config.activate", json!({"row": long.to_string()}));
        assert!((volume(&mut s) - 1000.0).abs() < 1e-6, "the row named {long}");
        run(&mut s, "config.activate", json!({"row": long}));
        assert!((volume(&mut s) - 3000.0).abs() < 1e-6, "row {long}");
        let unknown = long + 1000;
        for (cmd, p) in [
            ("config.activate", json!({"row": unknown})),
            ("config.preview", json!({"row": unknown})),
            ("config.row", json!({"name": unknown})),
            ("config.row", json!({"name": "R", "from": unknown})),
            ("config.row", json!({"name": "R", "from": true})),
        ] {
            assert!(s.execute(cmd, &p).is_err(), "{cmd} {p}");
        }
        run(&mut s, "config.row", json!({"name": long, "delete": true}));
        assert_eq!(run(&mut s, "config.table", json!({}))["active"], Value::Null);
        let t = run(&mut s, "config.row", json!({"name": "Again"}));
        assert!(id_of(&t, "Again").unwrap() > long, "{t}");
    }

    /// A row's name is 1 to 128 bytes once spaces at either end are dropped. A name over that says
    /// how long it is and what the limit is.
    #[test]
    fn a_row_name_over_the_limit_says_how_long_it_is() {
        let mut s = Session::default();
        for (name, bytes) in [("n".repeat(129), 129), ("é".repeat(65), 130), (format!("  {}  ", "n".repeat(200)), 200)] {
            let error = s.execute("config.row", &json!({"name": name})).unwrap_err().to_string();
            assert!(error.contains(&format!("is {bytes} bytes")) && error.contains("at most 128"), "{bytes} bytes: {error}");
        }
    }

    /// A name that is empty, only spaces, or not text is still a name that was not given.
    #[test]
    fn an_empty_or_untextual_row_name_is_still_required() {
        let mut s = Session::default();
        for name in [json!(""), json!("   "), json!(null), json!(true)] {
            let error = s.execute("config.row", &json!({"name": name})).unwrap_err().to_string();
            assert!(error.contains("`name` is required"), "{name}: {error}");
        }
    }

    /// 128 bytes are taken, as 128 letters or as 64 letters of two bytes each.
    #[test]
    fn a_row_name_of_128_bytes_is_taken() {
        let mut s = Session::default();
        for name in ["n".repeat(128), "é".repeat(64)] {
            run(&mut s, "config.row", json!({"name": name}));
            assert!(run(&mut s, "config.table", json!({}))["rows"].as_array().is_some_and(|rows| rows.iter().any(|r| r["name"] == name)));
        }
    }

    /// The rows `config.table` says were not built since the last change.
    fn unchecked(s: &mut Session) -> Vec<String> {
        let table = run(s, "config.table", json!({}));
        let rows = table["rows"].as_array().cloned().unwrap_or_default();
        rows.iter().filter(|r| r["unchecked"] == true).filter_map(|r| r["name"].as_str().map(str::to_owned)).collect()
    }

    /// Two boxes and a Remove of the second, which the rows switch off or on; `with-tab`, the row
    /// that keeps it, is on and every row has been rebuilt.
    fn two_boxes() -> Session {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10, "name": "base", "body_name": "base"}));
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "corner": [30, 0, 0], "name": "tab", "body_name": "tab"}));
        run(&mut s, "solid.remove", json!({"bodies": ["tab"], "name": "remove-tab"}));
        run(&mut s, "config.configure", json!({"features": ["remove-tab"]}));
        run(&mut s, "config.row", json!({"name": "with-tab", "values": {"suppress:remove-tab": "true"}}));
        run(&mut s, "config.row", json!({"name": "without-tab", "values": {"suppress:remove-tab": "false"}}));
        run(&mut s, "config.activate", json!({"row": "with-tab"}));
        run(&mut s, "config.rebuild_all", json!({}));
        s
    }

    /// An edit that breaks other rows marks them as not built since (#37784): a fillet on the body
    /// two of the three rows remove. The row on is built as it stands.
    #[test]
    fn rows_are_unchecked_after_an_edit_until_they_are_rebuilt() {
        let mut s = two_boxes();
        assert_eq!(unchecked(&mut s), Vec::<String>::new());
        let fillet = json!({"body": "tab", "edges": [[35, 0, 10]], "radius": 1, "name": "round-tab"});
        run(&mut s, "solid.fillet", fillet);
        assert_eq!(unchecked(&mut s), ["Default", "without-tab"]);
        // Undone, the design is the one the rows were built on.
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(unchecked(&mut s), Vec::<String>::new());
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(unchecked(&mut s), ["Default", "without-tab"]);
        // `Default` and `without-tab` remove `tab`, so both fail.
        let all = run(&mut s, "config.rebuild_all", json!({}));
        assert_eq!(all["failed"], 2, "{all}");
        assert_eq!(unchecked(&mut s), Vec::<String>::new());
        // What they were found to have belongs to the filleted design.
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(unchecked(&mut s), ["Default", "without-tab"]);
    }

    /// Switching, previewing and saving change no row's build, so they mark nothing (#37784); a
    /// new row is marked alone, and a design opened from disk is not marked until it changes.
    #[test]
    fn rows_stay_checked_while_nothing_changes_them() {
        let mut s = two_boxes();
        for row in ["without-tab", "Default", "with-tab"] {
            run(&mut s, "config.activate", json!({"row": row}));
            assert_eq!(unchecked(&mut s), Vec::<String>::new(), "{row}");
        }
        run(&mut s, "config.row", json!({"name": "new"}));
        assert_eq!(unchecked(&mut s), ["new"]);
        run(&mut s, "config.preview", json!({"row": "new"}));
        assert_eq!(unchecked(&mut s), Vec::<String>::new());
        let dir = std::env::temp_dir().join(format!("solidcraft-rows-unchecked-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.sc").to_string_lossy().into_owned();
        run(&mut s, "file.save", json!({"path": path}));
        assert_eq!(unchecked(&mut s), Vec::<String>::new());
        let mut opened = Session::default();
        run(&mut opened, "doc.open", json!({"path": path}));
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(unchecked(&mut opened), Vec::<String>::new());
        run(&mut opened, "solid.fillet", json!({"body": "tab", "edges": [[35, 0, 10]], "radius": 1}));
        assert_eq!(unchecked(&mut opened), ["Default", "without-tab", "new"]);
    }

    /// Undo goes back past any few switches to designs the rows were checked on (#37784).
    #[test]
    fn rows_stay_checked_after_undoing_many_switches() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "width", "expression": "10 mm"}));
        run(&mut s, "config.configure", json!({"params": ["width"]}));
        let rows: Vec<String> = (11..17).map(|w| format!("w{w}")).collect();
        for (row, w) in rows.iter().zip(11..17) {
            run(&mut s, "config.row", json!({"name": row, "values": {"width": format!("{w} mm")}}));
        }
        run(&mut s, "config.activate", json!({"row": "Default"}));
        run(&mut s, "config.rebuild_all", json!({}));
        for row in &rows {
            run(&mut s, "config.activate", json!({"row": row}));
        }
        for row in &rows {
            run(&mut s, "edit.undo", json!({}));
            assert_eq!(unchecked(&mut s), Vec::<String>::new(), "{row}");
        }
    }

    /// The reply to a switch says what the table then says (#37784).
    #[test]
    fn a_switch_replies_with_the_checks_it_carried_over() {
        let mut s = two_boxes();
        let reply = run(&mut s, "config.activate", json!({"row": "without-tab"}));
        let rows = reply["rows"].as_array().cloned().unwrap_or_default();
        assert_eq!(rows.len(), 3, "{reply}");
        assert!(rows.iter().all(|r| r["unchecked"] != true), "{reply}");
        assert_eq!(unchecked(&mut s), Vec::<String>::new());
    }

    /// A cancelled command checks no row (#37784).
    #[test]
    fn a_cancelled_rebuild_leaves_rows_unchecked() {
        let mut s = two_boxes();
        run(&mut s, "config.row", json!({"name": "new"}));
        let commands = [("config.rebuild_all", json!({})), ("config.preview", json!({"row": "new"})), ("config.activate", json!({"row": "new"}))];
        for (command, params) in commands {
            let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
            progress.cancel();
            let out = solidcraft_doc::progress::watch(progress, || s.execute(command, &params));
            assert!(matches!(out, Err(crate::EngineError::Cancelled(_))), "{command}: {out:?}");
            assert_eq!(unchecked(&mut s), ["new"], "{command}");
        }
    }

    /// Designs the history no longer holds are dropped from the checks, and with them the entries
    /// of rows that are gone (#37784).
    #[test]
    fn checks_of_designs_that_are_gone_are_dropped() {
        let mut s = two_boxes();
        let gone = super::RowCheck { cells: Vec::new(), designs: vec![std::sync::Weak::new()] };
        s.row_checks.insert(u64::MAX, gone);
        run(&mut s, "config.preview", json!({"row": "without-tab"}));
        assert!(!s.row_checks.contains_key(&u64::MAX));
        assert_eq!(s.row_checks.len(), 3);
    }

    /// A row put on a copy of the session ([`super::put_row`]) is what activating it makes: a row that
    /// sets a sketch pattern's count rewrites the pattern's copies in the design as `config.activate`
    /// does, and the model draws them, while the session it was copied from is left as it was.
    #[test]
    fn a_row_put_on_a_copy_is_what_activating_it_makes() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "holes", "expression": "5", "unit": ""}));
        run(&mut s, "sketch.create", json!({"plane": "XY"}));
        run(&mut s, "sketch.circle.center", json!({"center": [20, 0], "radius": 2, "id": "seed"}));
        run(&mut s, "sketch.pattern.circular", json!({"entities": ["seed"], "center": "origin", "count": "holes"}));
        run(&mut s, "sketch.finish", json!({}));
        let sketch = s.doc.features.last().map_or(0, |f| f.id);
        run(&mut s, "config.configure", json!({"params": ["holes"]}));
        run(&mut s, "config.row", json!({"name": "Seven", "values": {"holes": "7"}}));
        let curves = |s: &Session| s.model.state().sketch(sketch).map(|k| k.sketch.curves.len());
        let before = s.doc.clone();
        let mut put = s.scratch();
        let row = super::put_row(&mut put, super::RowKey::Name("Seven"), "test", super::Failures::Report).unwrap();
        assert!(row.new_errors.is_empty(), "{:?}", row.new_errors);
        assert!(std::sync::Arc::ptr_eq(&s.doc, &before) && curves(&s) == Some(5), "the session copied is untouched");
        run(&mut s, "config.activate", json!({"row": "Seven"}));
        assert_eq!((curves(&put), curves(&s)), (Some(7), Some(7)));
        assert_eq!(put.doc.features, s.doc.features, "the pattern's copies are rewritten in the design alike");
        assert_eq!(put.doc.configs, s.doc.configs);
    }

    /// A row whose features fail to build is still switched to by `config.activate` and
    /// `config.preview` (#28994), so the user can open it and fix the failing feature; the reply
    /// names the failure and the feature is marked failing. Put on a copy ([`super::put_row`]) it
    /// comes with those features and why; a failure the design already has is not the row's.
    #[test]
    fn a_row_that_fails_to_build_is_activated_with_its_errors() {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name": "radius", "expression": "10 mm"}));
        run(&mut s, "solid.sphere", json!({"radius": "radius"}));
        let sphere = s.doc.features[0].name.clone();
        let sphere_id = s.doc.features[0].id;
        run(&mut s, "config.configure", json!({"params": ["radius"]}));
        run(&mut s, "config.row", json!({"name": "Default", "values": {"radius": "10 mm"}}));
        run(&mut s, "config.row", json!({"name": "Inside out", "values": {"radius": "-1 mm"}}));
        run(&mut s, "config.activate", json!({"row": "Default"}));
        let before = s.doc.clone();
        let preview = s.execute("config.preview", &json!({"row": "Inside out"})).unwrap();
        assert!(preview["errors"].to_string().contains(&sphere), "{preview}");
        assert_eq!(s.doc, before, "a preview leaves the design as it was");
        let reply = s.execute("config.activate", &json!({"row": "Inside out"})).unwrap();
        let errors = reply["errors"].as_array().cloned().unwrap_or_default();
        assert_eq!(errors.len(), 1, "{reply}");
        assert!(errors[0].as_str().is_some_and(|e| e.starts_with(&format!("{sphere}: "))), "{reply}");
        assert_eq!(s.doc.configs.active.as_deref(), Some("Inside out"));
        assert!(s.model.result(sphere_id).is_some_and(|r| r.error.is_some()), "the failing feature is marked where it is");
        // Fixed while that configuration is open, the feature builds again.
        run(&mut s, "parameters.change", json!({"name": "radius", "expression": "4 mm"}));
        assert!(s.model.result(sphere_id).is_some_and(|r| r.error.is_none()));
        // Back on a row that builds, the row's failure is its own when put on a copy.
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert!(s.model.result(sphere_id).is_some_and(|r| r.error.is_none()));
        let mut put = s.scratch();
        let row = super::put_row(&mut put, super::RowKey::Name("Inside out"), "test", super::Failures::Report).unwrap();
        assert_eq!(row.new_errors.len(), 1, "{:?}", row.new_errors);
        assert!(row.new_errors[0].starts_with(&format!("{sphere}: ")), "{:?}", row.new_errors);
        assert_eq!(put.doc.configs.active.as_deref(), Some("Inside out"));
        // Failing already, the row adds no failure of its own.
        let mut failing = put.scratch();
        assert!(super::put_row(&mut failing, super::RowKey::Name("Inside out"), "test", super::Failures::Report).unwrap().new_errors.is_empty());
        // A row the table hasn't got is refused as the command names it.
        let e = super::put_row(&mut s.scratch(), super::RowKey::Id(999_999), "config.activate", super::Failures::Report)
            .err()
            .map(|e| e.to_string())
            .unwrap_or_default();
        assert!(e.contains("config.activate") && e.contains("999999"), "{e}");
    }

    /// A row remembers what it failed to rebuild on (#28994), after it is left too, and is taken
    /// off only by building it without failures: switched to, previewed, `config.rebuild_all`, or
    /// as the active row once the design is the row's again.
    #[test]
    fn a_row_remembers_what_it_failed_on_until_it_builds() {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name": "radius", "expression": "10 mm"}));
        run(&mut s, "solid.sphere", json!({"radius": "radius", "name": "Ball"}));
        run(&mut s, "config.configure", json!({"params": ["radius"]}));
        run(&mut s, "config.row", json!({"name": "Inside out", "values": {"radius": "-1 mm"}}));
        let failing = |s: &mut Session, name: &str| -> Vec<Value> {
            let t = run(s, "config.table", json!({}));
            t["rows"].as_array().into_iter().flatten().find(|r| r["name"] == name).and_then(|r| r["failures"].as_array().cloned()).unwrap_or_default()
        };
        assert!(failing(&mut s, "Inside out").is_empty(), "not built yet");
        run(&mut s, "config.activate", json!({"row": "Inside out"}));
        assert_eq!(failing(&mut s, "Inside out"), vec![json!("Ball: invalid input: radius must be positive")]);
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert_eq!(failing(&mut s, "Inside out").len(), 1, "remembered after it is left");
        assert!(failing(&mut s, "Default").is_empty());
        // Fixed but not rebuilt: still marked. Rebuild All builds it, changing nothing.
        run(&mut s, "config.row", json!({"name": "Inside out", "values": {"radius": "4 mm"}}));
        assert_eq!(failing(&mut s, "Inside out").len(), 1);
        let before = s.doc.clone();
        let all = run(&mut s, "config.rebuild_all", json!({}));
        assert_eq!(all["failed"], 0, "{all}");
        assert!(failing(&mut s, "Inside out").is_empty());
        assert_eq!(s.doc, before, "Rebuild All leaves the design as it was");
        run(&mut s, "config.row", json!({"name": "Inside out", "values": {"radius": "-1 mm"}}));
        let all = run(&mut s, "config.rebuild_all", json!({}));
        assert_eq!(all["failed"], 1, "{all}");
        // A preview builds the row too.
        run(&mut s, "config.row", json!({"name": "Inside out", "values": {"radius": "4 mm"}}));
        run(&mut s, "config.preview", json!({"row": "Inside out"}));
        assert!(failing(&mut s, "Inside out").is_empty());
        // The active row: fixed by hand, it stays marked until the design is the row's again.
        run(&mut s, "config.row", json!({"name": "Inside out", "values": {"radius": "-1 mm"}}));
        run(&mut s, "config.activate", json!({"row": "Inside out"}));
        run(&mut s, "parameters.change", json!({"name": "radius", "expression": "4 mm"}));
        assert_eq!(failing(&mut s, "Inside out").len(), 1, "the row still says -1 mm");
        run(&mut s, "config.update_from_design", json!({}));
        assert!(failing(&mut s, "Inside out").is_empty(), "the row now builds");
        // Edited away from the updated row, its old failure doesn't come back.
        run(&mut s, "parameters.change", json!({"name": "radius", "expression": "5 mm"}));
        assert!(failing(&mut s, "Inside out").is_empty(), "updated at 4 mm, the row built");
    }

    /// A row whose values make a sketch's constraints conflict is switched to (#28994): the
    /// sketch keeps its last solved shape, and the row lists it under `sketches`, not `failures`.
    /// A plain parameter edit to the same value is still refused, and going back solves again.
    #[test]
    fn a_row_that_leaves_a_sketch_unsolved_opens_with_the_sketch_listed() {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name": "r", "expression": "10 mm"}));
        run(&mut s, "parameters.change", json!({"name": "h", "expression": "10 mm"}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "Tangent circle"}));
        run(&mut s, "sketch.line", json!({"points": [["0*h-20", "h"], ["0*h+20", "h"]]}));
        run(&mut s, "sketch.circle.center", json!({"center": ["0*h", "0*h"], "radius": "r"}));
        run(&mut s, "sketch.constraint.tangent", json!({"a": "l1", "b": "c1"}));
        run(&mut s, "sketch.finish", json!({}));
        let sketch = s.doc.features[0].id;
        let stored = s.doc.sketch(sketch).unwrap().clone();
        run(&mut s, "config.configure", json!({"params": ["r"]}));
        run(&mut s, "config.row", json!({"name": "Small circle", "values": {"r": "5 mm"}}));
        // A parameter edit still refuses what can't be solved.
        let e = s.execute("parameters.change", &json!({"name": "r", "expression": "5 mm"})).unwrap_err().to_string();
        assert!(e.contains("would conflict"), "{e}");
        // A switch goes ahead.
        let reply = run(&mut s, "config.activate", json!({"row": "Small circle"}));
        assert_eq!(s.doc.configs.active.as_deref(), Some("Small circle"));
        let row = |t: &Value, name: &str| t["rows"].as_array().unwrap().iter().find(|r| r["name"] == name).cloned().unwrap();
        let small = row(&reply, "Small circle");
        assert!(small["failures"].is_null(), "{small}");
        assert!(small["sketches"][0].as_str().is_some_and(|m| m.starts_with("Tangent circle: ")), "{small}");
        assert_eq!(s.doc.sketch(sketch).unwrap().points, stored.points, "the sketch keeps its shape");
        // Back to a row it solves in, it is taken off when it was left as the active row's.
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert!(s.model.result(sketch).is_some_and(|r| r.state.sketch(sketch).is_some_and(|k| k.report.ok())));
        let all = run(&mut s, "config.rebuild_all", json!({}));
        assert_eq!((all["failed"].as_u64(), all["warned"].as_u64()), (Some(0), Some(1)), "{all}");
    }

    #[test]
    fn configuration_creation_identity_survives_edits_and_undo_but_not_replacement() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "L", "expression": "25 mm"}));
        run(&mut s, "config.configure", json!({"params": ["L"]}));
        run(&mut s, "config.row", json!({"name": "First", "values": {"L": "30 mm"}}));
        let id = s.doc.configs.row("First".into()).unwrap().id;
        let identity = s.doc.configs.row_identity(id).unwrap();
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.configs.row_identity(id), None);
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.configs.row_identity(id), Some(identity));
        run(&mut s, "config.row", json!({"name": id, "rename": "Renamed", "values": {"L": "35 mm"}}));
        assert_eq!(s.doc.configs.row_identity(id), Some(identity));
        run(&mut s, "config.row", json!({"name": id, "delete": true}));
        assert_eq!(s.doc.configs.row_identity(id), None);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.configs.row_identity(id), Some(identity));
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        // Save and reopen after undo: the numeric counter can rewind, but a new row is distinct.
        let reopened = solidcraft_doc::Document::from_json(&s.doc.to_json()).unwrap();
        let mut s = Session::new(reopened);
        run(&mut s, "config.row", json!({"name": "Replacement", "values": {"L": "80 mm"}}));
        let replacement = s.doc.configs.row("Replacement".into()).unwrap().id;
        assert_eq!(replacement, id);
        assert_ne!(s.doc.configs.row_identity(replacement), Some(identity));
        assert!(s.doc.configs.row_identity(replacement).is_some());
    }

    /// A row moves to the place `index` gives (#17287): the others keep their order, ids and the
    /// active row stay, and an index off the table, a row that isn't there, or a move together with
    /// nothing else to do is refused with the table as it was. One undo step.
    #[test]
    fn a_row_moves_to_a_place_in_the_table() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "W", "expression": "10 mm"}));
        run(&mut s, "solid.box", json!({"length": "W", "width": 10, "height": 10}));
        run(&mut s, "config.configure", json!({"params": ["W"]}));
        for (name, w) in [("10 mm", "10 mm"), ("12 mm", "12 mm"), ("20 mm", "20 mm"), ("16 mm", "16 mm")] {
            run(&mut s, "config.row", json!({"name": name, "values": {"W": w}}));
        }
        run(&mut s, "config.row", json!({"name": "Default", "delete": true}));
        run(&mut s, "config.activate", json!({"row": "20 mm"}));
        let names = |s: &mut Session| -> Vec<String> {
            run(s, "config.table", json!({}))["rows"]
                .as_array()
                .map(|rows| rows.iter().filter_map(|r| r["name"].as_str().map(str::to_string)).collect())
                .unwrap_or_default()
        };
        assert_eq!(names(&mut s), ["10 mm", "12 mm", "20 mm", "16 mm"]);
        let t = run(&mut s, "config.row", json!({"name": "16 mm", "index": 2}));
        assert_eq!(names(&mut s), ["10 mm", "12 mm", "16 mm", "20 mm"], "16 mm goes above 20 mm");
        assert_eq!(t["active"], json!("20 mm"), "the active row stays active");
        run(&mut s, "config.row", json!({"name": "10 mm", "index": 3}));
        assert_eq!(names(&mut s), ["12 mm", "16 mm", "20 mm", "10 mm"], "the first row goes last");
        run(&mut s, "config.row", json!({"name": "10 mm", "index": 0}));
        assert_eq!(names(&mut s), ["10 mm", "12 mm", "16 mm", "20 mm"]);
        for p in [json!({"name": "12 mm", "index": 4}), json!({"name": "Nope", "index": 0}), json!({"name": "12 mm", "index": -1})] {
            assert!(s.execute("config.row", &p).is_err(), "{p}");
        }
        assert_eq!(names(&mut s), ["10 mm", "12 mm", "16 mm", "20 mm"], "a refused move changes nothing");
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(names(&mut s), ["12 mm", "16 mm", "20 mm", "10 mm"], "one undo step undoes one move");
    }

    #[test]
    fn a_switch_parameter_alone_switches_the_features_its_rules_suppress() {
        // A 10 mm cube with a 4 mm hole cut through it; `Enable` and the hole's suppression are
        // configured, with one rule each way. A plain parameter edit runs them: no activation.
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "Enable", "expression": "1", "unit": ""}));
        run(&mut s, "parameters.add", json!({"name": "W", "expression": "10 mm"}));
        run(&mut s, "solid.box", json!({"length": "W", "width": 10, "height": 10, "body_name": "A"}));
        run(&mut s, "solid.hole", json!({"position": [5, 5, 10], "diameter": 4, "name": "Hole"}));
        let hole = s.doc.features.last().map_or(0, |f| f.id);
        run(&mut s, "config.configure", json!({"params": ["Enable"], "features": ["Hole"]}));
        let rule = |id: &str, when: &str, off: bool| {
            json!({"rule": {"id": id, "name": id, "enabled": true,
                "condition": {"type": "parameter", "parameter": "Enable", "operator": "eq", "expression": when},
                "effect": {"type": "drive_suppression", "feature": hole, "value": off}}})
        };
        run(&mut s, "config.rule", rule("off", "0", true));
        run(&mut s, "config.rule", rule("on", "1", false));
        let full = 1000.0;
        let drilled = full - std::f64::consts::PI * 4.0 * 10.0;
        assert!((volume(&mut s) - drilled).abs() < 0.5, "{}", volume(&mut s));
        let r = run(&mut s, "parameters.change", json!({"name": "Enable", "expression": "0"}));
        assert_eq!(r["switched"], json!([{"feature": hole, "name": "Hole", "suppressed": true}]), "{r}");
        assert!((volume(&mut s) - full).abs() < 1e-6, "the hole is off: {}", volume(&mut s));
        // Back on, through the `changes` form; one undo takes the edit and its switch back.
        let r = run(&mut s, "parameters.change", json!({"changes": {"Enable": "1"}}));
        assert_eq!(r["switched"][0]["suppressed"], json!(false), "{r}");
        assert!((volume(&mut s) - drilled).abs() < 0.5);
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.features.iter().any(|f| f.id == hole && f.suppressed), "undo restores the switch with the value");
        run(&mut s, "edit.redo", json!({}));
        // The hole switched off by hand stays off through an edit its rules do not read.
        run(&mut s, "timeline.suppress", json!({"feature": hole, "suppressed": true}));
        let r = run(&mut s, "parameters.change", json!({"name": "W", "expression": "12 mm"}));
        assert!(r.get("switched").is_none() && s.doc.features.iter().any(|f| f.id == hole && f.suppressed), "{r}");
    }

    #[test]
    fn configuration_activation_reports_existing_errors_and_a_reenabled_failure() {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name":"radius","expression":"10 mm"}));
        run(&mut s, "solid.sphere", json!({"radius":"radius"}));
        let feature = s.doc.features[0].name.clone();
        run(&mut s, "config.configure", json!({"params":["radius"],"features":[feature]}));
        run(&mut s, "config.row", json!({"name":"Existing error","values":{"radius":"-1 mm"}}));
        run(&mut s, "parameters.change", json!({"name":"radius","expression":"-1 mm"}));
        assert!(s.model.results[0].error.is_some());
        let existing = run(&mut s, "config.activate", json!({"row":"Existing error"}));
        assert_eq!(existing["errors"].as_array().unwrap().len(), 1);
        s.doc_mut().features[0].suppressed = true;
        s.refresh();
        assert!(s.model.results[0].error.is_none());
        run(&mut s, "config.row", json!({"name":"Reenabled failure","values":{"radius":"-1 mm",format!("suppress:{feature}"):false}}));
        // The row switches the failing feature back on: it opens with the failure, to be fixed there (#28994).
        let reenabled = run(&mut s, "config.activate", json!({"row":"Reenabled failure"}));
        assert_eq!(reenabled["errors"].as_array().map(Vec::len), Some(1), "{reenabled}");
        assert_eq!(s.doc.configs.active.as_deref(), Some("Reenabled failure"));
        assert!(!s.doc.features[0].suppressed);
        assert!(s.model.results[0].error.is_some());
    }

    #[test]
    fn configuration_rows_and_literal_rule_thresholds_keep_physical_units_on_switch() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10}));
        let length = s.doc.features[0].param_names[0].clone();
        run(&mut s, "config.configure", json!({"params":[length]}));
        run(
            &mut s,
            "config.rule",
            json!({"rule":{"id":"limit","name":"Metric stock","condition":{"type":"parameter","parameter":length,"operator":"le","expression":"20"},"effect":{"type":"parameter_range","parameter":length,"minimum":"5","maximum":"20"}}}),
        );
        run(&mut s, "document.units", json!({"units":"in"}));
        assert_eq!(s.doc.configs.rows[0].cells[0], "10 mm");
        let rule = serde_json::to_value(&s.doc.configs.rules[0]).unwrap();
        assert_eq!(rule["condition"]["expression"], "20 mm");
        assert_eq!(rule["effect"]["minimum"], "5 mm");
        let preview = run(&mut s, "config.preview", json!({"row":"Default"}));
        assert_eq!(preview["trace"][0]["matched"], true);
        run(&mut s, "config.activate", json!({"row":"Default"}));
        assert!((volume(&mut s) - 1000.0).abs() < 1e-6);
        assert!(s.doc.configuration_matches());
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.units, "mm");
        assert_eq!(s.doc.configs.rows[0].cells[0], "10");
    }

    /// A row's value typed with a decimal comma, as a mixed number or after a formula's `=` is a
    /// bare number as much as `12.5` is: it keeps its millimetres on a switch.
    #[test]
    fn configuration_numbers_typed_with_a_comma_or_as_a_fraction_keep_physical_units_on_switch() {
        for typed in ["12,5", "=12.5", "12 1/2"] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10}));
            let length = s.doc.features[0].param_names[0].clone();
            run(&mut s, "config.configure", json!({"params":[length]}));
            run(&mut s, "config.row", json!({"name":"Long","values":{length.clone(): typed}}));
            run(&mut s, "document.units", json!({"units":"in"}));
            let kept = format!("{typed} mm");
            assert_eq!(s.doc.configs.rows.iter().find(|row| row.name == "Long").map(|row| row.cells[0].as_str()), Some(kept.as_str()));
            run(&mut s, "config.activate", json!({"row":"Long"}));
            assert!((volume(&mut s) - 1250.0).abs() < 1e-6, "{typed}: still 12.5 mm long");
        }
        // A design in inches captures a box's length typed that way in millimetres, as it is stored.
        for typed in ["12,5", "12 1/2"] {
            let mut s = Session::default();
            run(&mut s, "solid.box", json!({"length":typed,"width":10,"height":10}));
            run(&mut s, "document.units", json!({"units":"in"}));
            let length = s.doc.features[0].param_names[0].clone();
            run(&mut s, "config.configure", json!({"params":[length]}));
            assert_eq!(s.doc.configs.rows[0].cells[0], format!("{typed} mm"));
            run(&mut s, "config.activate", json!({"row":"Default"}));
            assert!((volume(&mut s) - 1250.0).abs() < 1e-6, "{typed}: still 12.5 mm long");
        }
    }

    /// A sum in a row keeps its length on a switch as a plain number does: `100/2` stayed as it was
    /// and read as 50 inches. A text that names its unit, or takes it from a parameter, is not
    /// touched.
    #[test]
    fn configuration_sums_keep_physical_units_on_switch() {
        for units in ["in", "cm"] {
            for (typed, kept) in [
                ("100/2", "(100/2) * 1 mm"),
                ("=45+5", "(45+5) * 1 mm"),
                ("w + 30", "w + 30 mm"),
                ("100 mm/2", "100 mm/2"),
                ("(100) / 2", "(100 mm) / 2"),
                ("w * 2.5", "w * 2.5"),
            ] {
                let mut s = Session::default();
                run(&mut s, "parameters.add", json!({"name":"w","expression":"20 mm"}));
                run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10}));
                let length = s.doc.features[0].param_names[0].clone();
                run(&mut s, "config.configure", json!({"params":[length]}));
                run(&mut s, "config.row", json!({"name":"Long","values":{length.clone(): typed}}));
                run(&mut s, "config.activate", json!({"row":"Default"}));
                run(&mut s, "document.units", json!({"units":units}));
                assert_eq!(s.doc.configs.rows.iter().find(|row| row.name == "Long").map(|row| row.cells[0].as_str()), Some(kept));
                run(&mut s, "config.activate", json!({"row":"Long"}));
                assert!((volume(&mut s) - 5000.0).abs() < 1e-6, "{typed} in {units}: still 50 mm long");
            }
        }
        // A cell is judged by its own row's `n` of 1 or 2, not by the 0 of the row in use: with 0 a
        // unit after the plain numbers would seem right, or the cell would not read at all. In a row
        // where `n` is 0 the text still stays, as `n` can be 1 later. `k` is a length: the 1 added
        // to it can't be left without a unit inside brackets that get one.
        for units in ["in", "cm"] {
            for (typed, n, kept, long) in [
                ("w * (n + 1) / (n + 2)", "1", "w * (n + 1) / (n + 2)", 40.0 / 3.0),
                ("w * (n + 1) / (n + 2)", "0", "w * (n + 1) / (n + 2)", 10.0),
                ("w / n + 5", "2", "w / n + 5 mm", 15.0),
                ("w / (k + 1)", "1", "w / (k + 1)", 20.0),
            ] {
                let mut s = Session::default();
                run(&mut s, "parameters.add", json!({"name":"w","expression":"20 mm"}));
                run(&mut s, "parameters.add", json!({"name":"n","expression":"0","unit":"none"}));
                run(&mut s, "parameters.add", json!({"name":"k","expression":"0 mm"}));
                run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10}));
                let length = s.doc.features[0].param_names[0].clone();
                run(&mut s, "config.configure", json!({"params":[length, "n"]}));
                run(&mut s, "config.row", json!({"name":"Big","values":{length.clone(): typed, "n": n}}));
                run(&mut s, "config.activate", json!({"row":"Default"}));
                run(&mut s, "document.units", json!({"units":units}));
                assert_eq!(s.doc.configs.rows.iter().find(|row| row.name == "Big").map(|row| row.cells[0].as_str()), Some(kept));
                run(&mut s, "config.activate", json!({"row":"Big"}));
                assert!((volume(&mut s) - long * 100.0).abs() < 1e-6, "{typed} in {units}: still {long} mm long");
            }
        }
        // From inches: `max(h, 1)` is the 1 there and in cm, and `h` in mm, so the text stays.
        let mut s = Session::default();
        run(&mut s, "document.units", json!({"units":"in"}));
        run(&mut s, "parameters.add", json!({"name":"w","expression":"20 mm"}));
        run(&mut s, "parameters.add", json!({"name":"h","expression":"5 mm"}));
        run(&mut s, "solid.box", json!({"length":"10 mm","width":"10 mm","height":"10 mm"}));
        let length = s.doc.features[0].param_names[0].clone();
        run(&mut s, "config.configure", json!({"params":[length]}));
        run(&mut s, "config.row", json!({"name":"Ratio","values":{length: "w / max(h, 1)"}}));
        run(&mut s, "config.activate", json!({"row":"Default"}));
        run(&mut s, "document.units", json!({"units":"cm"}));
        assert_eq!(s.doc.configs.rows.iter().find(|row| row.name == "Ratio").map(|row| row.cells[0].as_str()), Some("w / max(h, 1)"));
        run(&mut s, "config.activate", json!({"row":"Ratio"}));
        assert!((volume(&mut s) - 2000.0).abs() < 1e-6, "still 20 mm long");
        // The row in use when the unit changes keeps its size and stays the row in use.
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10}));
        let length = s.doc.features[0].param_names[0].clone();
        run(&mut s, "config.configure", json!({"params":[length]}));
        run(&mut s, "config.row", json!({"name":"Long","values":{length: "100/2"}}));
        run(&mut s, "config.activate", json!({"row":"Long"}));
        run(&mut s, "document.units", json!({"units":"in"}));
        assert!((volume(&mut s) - 5000.0).abs() < 1e-6);
        assert!(s.doc.configuration_matches());
        assert_eq!(s.doc.configs.active.as_deref(), Some("Long"));
    }

    #[test]
    fn configuration_mixed_rule_expressions_keep_authoring_units_without_rewriting_source() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":10,"width":20,"height":10}));
        let length = s.doc.features[0].param_names[0].clone();
        let width = s.doc.features[0].param_names[1].clone();
        run(&mut s, "config.configure", json!({"params":[length,width]}));
        let expression = format!("{width} + 1");
        run(
            &mut s,
            "config.rule",
            json!({"rule":{"id":"drive","name":"Stock extra","condition":{"type":"always"},"effect":{"type":"drive_parameter","parameter":length,"expression":expression}}}),
        );
        run(
            &mut s,
            "config.rule",
            json!({"rule":{"id":"range","name":"Stock bound","condition":{"type":"parameter","parameter":length,"operator":"lt","expression":format!("{width} + 2")},"effect":{"type":"parameter_range","parameter":length,"minimum":width,"maximum":format!("{width} + 2")}}}),
        );
        run(&mut s, "config.activate", json!({"row":"Default"}));
        let before = volume(&mut s);
        assert!((before - 4200.0).abs() < 1e-6);
        run(&mut s, "document.units", json!({"units":"in"}));
        assert!((volume(&mut s) - before).abs() < 1e-6, "matched row rederives drives in their authoring unit");
        assert!(s.doc.configuration_matches());
        let rule = serde_json::to_value(&s.doc.configs.rules[0]).unwrap();
        assert_eq!(rule["effect"]["expression"], expression);
        assert_eq!(rule["length_unit"], "mm");
        let preview = run(&mut s, "config.preview", json!({"row":"Default"}));
        assert_eq!(preview["trace"][1]["matched"], true);
    }

    /// A rule keeps the unit it was written in. Edited after the design went to inches, its bare
    /// number for a feature length is still read in mm, so the next unit change writes `mm` after
    /// it, not the inches the design had.
    #[test]
    fn a_rule_with_its_own_unit_keeps_its_feature_length_through_two_unit_changes() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":10,"width":20,"height":10}));
        let length = s.doc.features[0].param_names[0].clone();
        run(&mut s, "config.configure", json!({"params":[length]}));
        let rule = |value: &str| json!({"rule":{"id":"drive","name":"Stock","condition":{"type":"always"},"effect":{"type":"drive_parameter","parameter":length,"expression":value}}});
        run(&mut s, "config.rule", rule("12"));
        run(&mut s, "document.units", json!({"units":"in"}));
        run(&mut s, "config.rule", rule("13"));
        assert_eq!(s.doc.configs.rules[0].length_unit.as_deref(), Some("mm"));
        run(&mut s, "config.activate", json!({"row":"Default"}));
        assert!((volume(&mut s) - 2600.0).abs() < 1e-6, "13 mm long in the inch design");
        run(&mut s, "document.units", json!({"units":"cm"}));
        let rule = serde_json::to_value(&s.doc.configs.rules[0]).unwrap();
        assert_eq!(rule["effect"]["expression"], "13 mm");
        run(&mut s, "config.activate", json!({"row":"Default"}));
        assert!((volume(&mut s) - 2600.0).abs() < 1e-6, "still 13 mm long in the cm design");
    }

    #[test]
    fn configuration_rule_edits_enforce_existing_rows_and_are_undoable() {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name":"length","expression":"10 mm"}));
        run(&mut s, "solid.box", json!({"length":"length","width":10,"height":10}));
        run(&mut s, "config.configure", json!({"params":["length"]}));
        let rule = json!({"id":"limit","name":"Length limit","condition":{"type":"always"},"effect":{"type":"parameter_range","parameter":"length","minimum":"5 mm","maximum":"20 mm"}});
        run(&mut s, "config.rule", json!({"rule":rule}));
        let before = s.doc.clone();
        assert!(s.execute("config.row", &json!({"name":"Default","delete":true})).is_err());
        assert_eq!(s.doc, before, "last row remains while rules exist");
        assert!(s.execute("config.row", &json!({"name":"Too large","values":{"length":"30 mm"}})).is_err());
        assert_eq!(s.doc, before);
        let impossible = json!({"id":"limit","name":"Length limit","condition":{"type":"always"},"effect":{"type":"parameter_range","parameter":"length","minimum":"15 mm","maximum":"20 mm"}});
        assert!(s.execute("config.rule", &json!({"rule":impossible})).is_err());
        assert_eq!(s.doc, before);
        let preview = run(&mut s, "config.preview", json!({"row":"Default"}));
        assert_eq!(preview["trace"][0]["name"], "Length limit");
        assert_eq!(preview["trace"][0]["matched"], true);
        assert_eq!(s.doc, before);
        run(&mut s, "config.rule", json!({"id":"limit","delete":true}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc, before);
        let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
        assert_eq!(reopened.configs.rules, s.doc.configs.rules);
    }

    /// A 20 x 20 block, 10 mm to one side and 4 mm to the other, a table of both distances with the row `Long`,
    /// a rule that reads the second distance and one that doesn't.
    fn two_sided_table() -> Session {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.rectangle.two_point", json!({"p0": [0, 0], "p1": [20, 20]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "solid.extrude", json!({"sketch": "S", "distance": 10, "distance2": 4, "operation": "new", "name": "Block"}));
        run(&mut s, "config.configure", json!({"params": ["d1", "d2"]}));
        run(&mut s, "config.row", json!({"name": "Long", "values": {"param:d1": "30", "param:d2": "9"}}));
        for (id, name, parameter) in [("a", "Second", "d2"), ("b", "First", "d1")] {
            let range = json!({"type": "parameter_range", "parameter": parameter, "minimum": "1 mm", "maximum": "90 mm"});
            run(&mut s, "config.rule", json!({"rule": {"id": id, "name": name, "condition": {"type": "always"}, "effect": range}}));
        }
        s
    }

    fn one_sided(s: &mut Session, command: &str) -> Value {
        let params = match command {
            "timeline.edit" => json!({"feature": "Block", "set": {"extent.distance2": null}}),
            _ => json!({"feature": "Block", "command": "solid.extrude", "params": {"sketch": "S", "distance": 10, "operation": "new"}}),
        };
        run(s, command, params)
    }

    fn block_volume(s: &Session) -> f64 {
        s.model.state().bodies[0].measure().unwrap().volume
    }

    /// #43992: an edit that takes a configured input away takes its column and the rules that read it, as deleting
    /// the feature does, and says so. The rows still set what is left, and Undo brings it all back.
    #[test]
    fn an_edit_that_takes_an_input_away_takes_its_column() {
        for command in ["timeline.redefine", "timeline.edit"] {
            let mut s = two_sided_table();
            let before = s.doc.clone();
            let note = one_sided(&mut s, command)["note"].as_str().unwrap_or_default().to_string();
            assert!(note.contains("no longer has the column `param:d2`, the rule `Second` (Undo"), "{command}: {note}");
            assert!(!note.contains("still reads"), "{command}: {note}");
            let short = run(&mut s, "config.table", json!({"reply": "short"}));
            assert_eq!(short["columns"], json!(["param:d1"]), "{command}");
            assert_eq!(s.doc.configs.rules.iter().map(|rule| rule.name.as_str()).collect::<Vec<_>>(), ["First"], "{command}");
            let mut reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
            for s in [&mut s, &mut reopened] {
                for (row, length) in [("Long", 30.0), ("Default", 10.0)] {
                    run(s, "config.activate", json!({"row": row}));
                    assert!((block_volume(s) - 400.0 * length).abs() < 1e-6, "{command}, {row}: {}", block_volume(s));
                }
            }
            for _ in 0..3 {
                run(&mut s, "edit.undo", json!({}));
            }
            assert_eq!(s.doc, before, "{command}: undone");
            run(&mut s, "config.activate", json!({"row": "Long"}));
            assert!((block_volume(&s) - 400.0 * 39.0).abs() < 1e-6, "{command}: {}", block_volume(&s));
        }
        // An edit that keeps both distances leaves the table alone and says nothing of it.
        let mut s = two_sided_table();
        let table = s.doc.configs.clone();
        let params = json!({"sketch": "S", "distance": 12, "distance2": 5, "operation": "new"});
        let reply = run(&mut s, "timeline.redefine", json!({"feature": "Block", "command": "solid.extrude", "params": params}));
        assert!(reply.get("note").is_none(), "{reply}");
        assert_eq!(s.doc.configs, table);
    }

    /// #43992: a cell of another column that reads the input that is gone stays as it was typed, and the reply names it.
    #[test]
    fn an_edit_names_the_cells_that_still_read_an_input_it_took_away() {
        let mut s = two_sided_table();
        run(&mut s, "config.row", json!({"name": "Twice", "values": {"param:d1": "d2 * 2", "param:d2": "9"}}));
        let note = one_sided(&mut s, "timeline.redefine")["note"].as_str().unwrap_or_default().to_string();
        assert!(note.ends_with("its row can't be activated: `param:d1` of `Twice`"), "{note}");
        run(&mut s, "config.activate", json!({"row": "Long"}));
        run(&mut s, "config.row", json!({"name": "Twice", "values": {"param:d1": "18"}}));
        run(&mut s, "config.activate", json!({"row": "Twice"}));
        assert!((block_volume(&s) - 400.0 * 18.0).abs() < 1e-6, "{}", block_volume(&s));
    }

    /// #43992: a table that an older version left with the column of an input that is gone says which column stops
    /// its rows, and the column can be deleted.
    #[test]
    fn a_column_an_older_edit_left_behind_is_named_and_can_be_deleted() {
        let mut s = two_sided_table();
        let table = s.doc.configs.clone();
        one_sided(&mut s, "timeline.redefine");
        s.doc_mut().configs = table;
        for row in ["Long", "Default"] {
            let error = s.execute("config.activate", &json!({"row": row})).unwrap_err().to_string();
            assert!(error.contains("the column `param:d2` sets `d2`, which the design has no more: delete that column"), "{error}");
        }
        run(&mut s, "config.column", json!({"param": "d2", "delete": true}));
        run(&mut s, "config.activate", json!({"row": "Long"}));
        assert!((block_volume(&s) - 400.0 * 30.0).abs() < 1e-6, "{}", block_volume(&s));
        assert!(s.execute("config.column", &json!({"param": "d2"})).is_err(), "it can't be added again");
    }

    /// #43992: deleting the column of an input that is gone says which rules went with it and which cells still
    /// read the input, as the edit that takes the input away does.
    #[test]
    fn deleting_a_column_left_behind_names_what_goes_with_it() {
        let mut s = two_sided_table();
        run(&mut s, "config.row", json!({"name": "Twice", "values": {"param:d1": "d2 * 2", "param:d2": "9"}}));
        let table = s.doc.configs.clone();
        let edited = one_sided(&mut s, "timeline.redefine")["note"].clone();
        s.doc_mut().configs = table.clone();
        let reply = run(&mut s, "config.column", json!({"param": "d2", "delete": true}));
        let note = reply["note"].as_str().unwrap_or_default();
        assert!(note.contains("no longer has the column `param:d2`, the rule `Second` (Undo"), "{reply}");
        assert!(note.ends_with("its row can't be activated: `param:d1` of `Twice`"), "{reply}");
        assert_eq!(reply["note"], edited, "as the edit says it");
        assert_eq!(reply["columns"], json!(["param:d1"]));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.configs, table, "one undo step");
        // The column of an input that is there has nothing to say.
        let reply = run(&mut two_sided_table(), "config.column", json!({"param": "d1", "delete": true}));
        assert!(reply.get("note").is_none(), "{reply}");
    }

    /// #43992: a call that names two targets is refused, also where one is a column left behind.
    #[test]
    fn deleting_a_column_left_behind_takes_one_target() {
        let mut s = two_sided_table();
        let table = s.doc.configs.clone();
        one_sided(&mut s, "timeline.redefine");
        s.doc_mut().configs = table.clone();
        let error = s.execute("config.column", &json!({"param": "d2", "feature": "Block", "delete": true})).unwrap_err().to_string();
        assert!(error.contains("exactly one"), "{error}");
        assert_eq!(s.doc.configs, table, "nothing is deleted");
    }

    /// #31847: a rule edit builds only the rows it changes. A rule that drives the rows with the
    /// switch off builds those; an edit of it that changes nothing a row sets builds none; a row it
    /// changes that cannot build is still refused, by name.
    #[test]
    fn a_rule_edit_builds_only_the_rows_it_changes() {
        let built = |s: &mut Session, p: Value| {
            super::ROWS_BUILT.with(|n| n.set(0));
            let result = s.execute("config.rule", &p);
            (result, super::ROWS_BUILT.with(|n| n.get()))
        };
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"W","expression":"50 mm"}));
        run(&mut s, "parameters.add", json!({"name":"on","expression":"1","unit":""}));
        run(&mut s, "solid.box", json!({"length":"W","width":20,"height":10}));
        run(&mut s, "solid.hole", json!({"position":[25,10,10],"diameter":4}));
        run(&mut s, "config.configure", json!({"params":["W","on"]}));
        for (name, width, on) in [("a", 60, 0), ("b", 70, 1), ("c", 80, 0), ("d", 90, 1)] {
            run(&mut s, "config.row", json!({"name":name,"values":{"param:W":format!("{width} mm"),"param:on":on.to_string()}}));
        }
        let rule = |width: &str, name: &str| {
            json!({"rule":{"id":"off","name":name,"enabled":true,
            "condition":{"type":"parameter","parameter":"on","operator":"eq","expression":"0"},
            "effect":{"type":"drive_parameter","parameter":"W","expression":width}}})
        };
        let (result, rows) = built(&mut s, rule("55 mm", "off"));
        result.unwrap();
        assert_eq!(rows, 2, "rows a and c have the switch off; the other three keep their values");
        let (result, rows) = built(&mut s, rule("55 mm", "Off, renamed"));
        result.unwrap();
        assert_eq!(rows, 0, "a rename changes nothing a row sets");
        let (result, rows) = built(&mut s, rule("65 mm", "Off, renamed"));
        result.unwrap();
        assert_eq!(rows, 2);
        // A plate of no width cannot be built: the rows the rule changes are built and refused.
        let before = s.doc.clone();
        let (result, rows) = built(&mut s, rule("0 mm", "Off, renamed"));
        let refused = result.unwrap_err().to_string();
        assert!(refused.contains("row `a`"), "{refused}");
        assert_eq!(rows, 1, "the first row that fails ends the check");
        assert_eq!(s.doc, before);
        // The rule deleted, the rows it drove are built on their own values again.
        let (result, rows) = built(&mut s, json!({"id":"off","delete":true}));
        result.unwrap();
        assert_eq!(rows, 2);
    }

    /// #31847: the first row builds. Both rows of the next pair fail, in reverse name order.
    /// A later valid edit must still give each row its own dimensions and keep both bodies in order.
    #[cfg(all(feature = "solidcore", not(target_arch = "wasm32")))]
    #[test]
    fn a_rule_checked_in_pairs_gives_the_same_first_error_and_sizes_as_serial_checks() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"W","expression":"50 mm"}));
        run(&mut s, "parameters.add", json!({"name":"size","expression":"40 mm"}));
        run(&mut s, "solid.box", json!({"length":"W","width":2,"height":3,"body_name":"Plate"}));
        run(&mut s, "solid.box", json!({"corner":[0,10,0],"length":4,"width":2,"height":3,"body_name":"Foot","operation":"new"}));
        run(&mut s, "config.configure", json!({"params":["W","size"]}));
        for (name, size) in [("Z", 0), ("A", 0), ("Last", 25)] {
            run(&mut s, "config.row", json!({"name":name,"values":{"param:size":format!("{size} mm")}}));
        }
        let save = |s: &mut Session, gib: u64, expression: &str| {
            let rule = json!({"id":"width","name":"Width","enabled":true,"condition":{"type":"always"},
                "effect":{"type":"drive_parameter","parameter":"W","expression":expression}});
            super::ROWS_BUILT.with(|n| n.set(0));
            solidcraft_kernel::with_available_memory_for_test(Some(gib << 30), || s.execute("config.rule", &json!({"rule":rule})))
        };

        let before = s.doc.clone();
        let mut serial = s.scratch();
        serial.model.no_cache = true;
        let progress = std::sync::Arc::new(solidcraft_doc::progress::Progress::default());
        progress.cancel();
        let cancelled = solidcraft_doc::progress::watch(progress, || save(&mut s, 16, "size"));
        assert!(matches!(cancelled, Err(crate::EngineError::Cancelled(_))));
        assert_eq!(super::ROWS_BUILT.with(|n| n.get()), 0);
        assert_eq!(s.doc, before);
        let refused = save(&mut serial, 1, "size").unwrap_err().to_string();
        assert!(refused.contains("row `Z`"), "{refused}");
        assert_eq!(super::ROWS_BUILT.with(|n| n.get()), 2);
        let scoped = solidcraft_io::vfs::scoped(Some(Default::default()), || save(&mut serial, 16, "size"));
        assert_eq!(scoped.unwrap_err().to_string(), refused);
        assert_eq!(super::ROWS_BUILT.with(|n| n.get()), 2, "a scoped command must stop at the first refusal");
        assert_eq!(save(&mut s, 16, "size").unwrap_err().to_string(), refused);
        assert_eq!(super::ROWS_BUILT.with(|n| n.get()), 3, "the failed pair stops the check before Last");
        assert_eq!(s.doc, before);
        assert!((block_volume(&s) - 300.0).abs() < 1e-6);

        // Once the first row of the pair builds, the second failure must still be reported.
        for trial in [&mut serial, &mut s] {
            run(trial, "config.row", json!({"name":"Z","values":{"param:size":"5 mm"}}));
        }
        let refused = save(&mut serial, 1, "size").unwrap_err().to_string();
        assert!(refused.contains("row `A`"), "{refused}");
        assert_eq!(save(&mut s, 16, "size").unwrap_err().to_string(), refused);

        let expected = save(&mut serial, 1, "size + 20 mm").unwrap();
        assert_eq!(save(&mut s, 16, "size + 20 mm").unwrap(), expected);
        assert_eq!(s.doc, serial.doc);
        let bodies = |trial: &Session| trial.model.state().bodies.iter().map(|b| (b.name.clone(), b.measure().unwrap().volume)).collect::<Vec<_>>();
        for (name, width) in [("Default", 60.0), ("Z", 25.0), ("A", 20.0), ("Last", 45.0)] {
            run(&mut serial, "config.activate", json!({"row":name}));
            run(&mut s, "config.activate", json!({"row":name}));
            let actual = bodies(&s);
            assert_eq!(actual, bodies(&serial), "{name}");
            assert_eq!(actual.len(), 2);
            assert_eq!((actual[0].0.as_str(), actual[1].0.as_str()), ("Plate", "Foot"));
            assert!((actual[0].1 - 6.0 * width).abs() < 1e-6);
            assert!((actual[1].1 - 24.0).abs() < 1e-6);
        }
    }

    /// What saving one rule costs on a table of ten rows, each a plate with 400 patterned holes
    /// (#31847's design), and what a rule that drives half the rows to one width costs. Run with
    /// `--ignored --nocapture`.
    #[test]
    #[ignore = "manual rule check measurement"]
    fn rule_check_cost() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"W","expression":"500 mm"}));
        run(&mut s, "parameters.add", json!({"name":"Enable","expression":"1","unit":""}));
        run(&mut s, "solid.box", json!({"length":"W","width":500,"height":10,"body_name":"A"}));
        run(&mut s, "solid.hole", json!({"position":[5,5,10],"diameter":4,"name":"Hole"}));
        run(
            &mut s,
            "solid.pattern.rectangular",
            json!({"features":["Hole"],"dir1":[1,0,0],"count1":20,"spacing1":"10 mm","dir2":[0,1,0],"count2":20,"spacing2":"10 mm"}),
        );
        run(&mut s, "config.configure", json!({"params":["W","Enable"],"features":["Hole"]}));
        for i in 0..10 {
            let values = json!({"param:W":format!("{} mm", 300 + 10 * i),"param:Enable":(i % 2).to_string()});
            run(&mut s, "config.row", json!({"name":format!("row{i}"),"reply":"short","values":values}));
        }
        let rule = json!({"id":"off","name":"off","enabled":true,
            "condition":{"type":"parameter","parameter":"Enable","operator":"eq","expression":"0"},
            "effect":{"type":"drive_parameter","parameter":"W","expression":"250 mm"}});
        let t = std::time::Instant::now();
        run(&mut s, "config.rule", json!({"rule":rule}));
        println!("RULECHECK rows={} rule_ms={:.0}", s.doc.configs.rows.len(), t.elapsed().as_secs_f64() * 1000.0);
    }

    #[test]
    fn configuration_rules_given_together_are_checked_with_all_of_them_in_place() {
        // A cut on a box: suppressing the box alone leaves the cut without a body, so a row that
        // switches both off fails while only the box's rule is in; the two rules together pass.
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"on","expression":"1","unit":""}));
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10}));
        run(&mut s, "solid.cylinder", json!({"radius":2,"height":20,"base":[5,5,-5],"axis":"Z","operation":"cut"}));
        let (body, cut) = (s.doc.features[0].id, s.doc.features[1].id);
        let names = [s.doc.features[0].name.clone(), s.doc.features[1].name.clone()];
        run(&mut s, "config.configure", json!({"params":["on"],"features":names}));
        run(&mut s, "config.row", json!({"name":"Off","values":{"param:on":"0"}}));
        let off = |id: u64| {
            json!({"id":format!("off_{id}"),"name":format!("off_{id}"),"enabled":true,
            "condition":{"type":"parameter","parameter":"on","operator":"eq","expression":"0"},
            "effect":{"type":"drive_suppression","feature":id,"value":true}})
        };
        let before = s.doc.clone();
        assert!(s.execute("config.rule", &json!({"rule":off(body)})).is_err(), "the box off alone leaves its cut nothing to cut");
        assert_eq!(s.doc, before);
        run(&mut s, "config.rule", json!({"rules":[off(body), off(cut)]}));
        assert_eq!(s.doc.configs.rules.len(), 2);
        run(&mut s, "config.activate", json!({"row":"Off"}));
        assert!(s.doc.features.iter().all(|f| f.suppressed));
        assert!(s.model.results.iter().all(|r| r.error.is_none()));
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert!(s.doc.configs.rules.is_empty(), "one undo step for the rules given together");
        // A bad rule among them adds none of them.
        let mut bad = off(cut);
        bad["effect"]["feature"] = json!("nothing");
        assert!(s.execute("config.rule", &json!({"rules":[off(body), bad]})).is_err());
        assert!(s.execute("config.rule", &json!({"rules":{"id":"x"}})).is_err());
        assert!(s.doc.configs.rules.is_empty());
    }

    #[test]
    fn configuration_preview_and_failed_geometry_leave_design_unchanged() {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name":"length", "expression":"10 mm"}));
        run(&mut s, "solid.box", json!({"length":"length", "width":10, "height":10}));
        run(&mut s, "config.configure", json!({"params":["length"]}));
        run(&mut s, "config.row", json!({"name":"Large", "values":{"length":"20 mm"}}));
        run(&mut s, "config.row", json!({"name":"Degenerate", "values":{"length":"0 mm"}}));
        let before = s.doc.clone();
        let revision = s.revision;
        assert_eq!(run(&mut s, "config.preview", json!({"row":"Large"}))["preview"], true);
        assert_eq!(s.doc, before);
        assert_eq!(s.revision, revision);
        let degenerate = run(&mut s, "config.preview", json!({"row":"Degenerate"}));
        assert_eq!(degenerate["errors"].as_array().map(Vec::len), Some(1), "{degenerate}");
        assert_eq!(s.doc, before);
        assert_eq!(s.revision, revision);
        assert!((volume(&mut s) - 1000.0).abs() < 1e-6);
        // Activated, a row whose geometry fails opens with the failure (#28994).
        let degenerate = run(&mut s, "config.activate", json!({"row":"Degenerate"}));
        assert_eq!(degenerate["errors"].as_array().map(Vec::len), Some(1), "{degenerate}");
        assert_eq!(s.doc.configs.active.as_deref(), Some("Degenerate"));
        run(&mut s, "config.activate", json!({"row":"Large"}));
        assert!((volume(&mut s) - 2000.0).abs() < 1e-6);
    }

    #[test]
    fn configuration_rows_reject_invalid_parameter_expressions_without_changes() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"L", "expression":"10 mm"}));
        run(&mut s, "config.configure", json!({"params":["L"]}));
        let before = s.doc.clone();
        let undo_len = s.undo.len();
        for expression in ["abc", "1/", "1/0"] {
            for params in [
                json!({"name":"Bad", "values":{"param:L":expression}}),
                json!({"name":"Copy", "from":"Default", "values":{"L":expression}}),
                json!({"name":"Default", "rename":"Renamed", "values":{"L":expression}}),
            ] {
                let error = s.execute("config.row", &params).expect_err("invalid expressions must be rejected when saving a row");
                assert!(error.to_string().contains("parameter `L`"), "{params}: {error}");
                assert_eq!(s.doc, before, "{params}");
                assert_eq!(s.undo.len(), undo_len, "{params}");
            }
        }
    }

    #[test]
    fn configuration_rows_reject_invalid_suppression_without_changes() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY", "name":"TestSketch"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "config.configure", json!({"features":["TestSketch"]}));
        let before = s.doc.clone();
        let undo_len = s.undo.len();
        for value in [json!("banana"), json!(""), json!(2), json!(-1)] {
            for params in [
                json!({"name":"Bad", "values":{"suppress:TestSketch":value}}),
                json!({"name":"Copy", "from":"Default", "values":{"TestSketch":value}}),
                json!({"name":"Default", "rename":"Renamed", "values":{"TestSketch":value}}),
            ] {
                let error = s.execute("config.row", &params).expect_err("invalid suppression must be rejected when saving a row");
                assert!(error.to_string().contains("suppression must be true or false"), "{params}: {error}");
                assert_eq!(s.doc, before, "{params}");
                assert_eq!(s.undo.len(), undo_len, "{params}");
            }
        }
    }

    #[test]
    fn configuration_rows_validate_inherited_suppression_and_allow_repair() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY", "name":"TestSketch"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "config.configure", json!({"features":["TestSketch"]}));
        // A row saved by an older reader may already contain invalid suppression text.
        std::sync::Arc::make_mut(&mut s.doc_mut().configs.rows[0]).cells[0] = "banana".into();
        let before = s.doc.clone();
        let undo_len = s.undo.len();
        for params in [json!({"name":"Copy", "from":"Default"}), json!({"name":"Default", "rename":"Renamed"})] {
            let error = s.execute("config.row", &params).expect_err("inherited invalid suppression must also be checked");
            assert!(error.to_string().contains("suppression must be true or false"), "{params}: {error}");
            assert_eq!(s.doc, before, "{params}");
            assert_eq!(s.undo.len(), undo_len, "{params}");
        }
        run(&mut s, "config.row", json!({"name":"Default", "values":{"TestSketch":false}}));
        assert_eq!(s.doc.configs.rows[0].cells[0], "false");
        run(&mut s, "config.activate", json!({"row":"Default"}));
        assert!(!s.doc.features[0].suppressed);
    }

    #[test]
    fn configuration_rows_keep_supported_suppression_spellings() {
        let mut s = Session::default();
        run(&mut s, "sketch.create", json!({"plane":"XY", "name":"TestSketch"}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "config.configure", json!({"features":["TestSketch"]}));
        for (value, suppressed) in [
            (json!(true), true),
            (json!(false), false),
            (json!(1), true),
            (json!(0), false),
            (json!("true"), true),
            (json!("false"), false),
            (json!(" YES "), true),
            (json!(" No "), false),
            (json!("1"), true),
            (json!("0"), false),
        ] {
            let before = s.doc.features.clone();
            run(&mut s, "config.row", json!({"name":"Accepted", "values":{"suppress:TestSketch":value}}));
            assert_eq!(s.doc.features, before, "saving a row does not activate it");
            let text = value.as_str().map(str::to_owned).unwrap_or_else(|| value.to_string());
            assert_eq!(s.doc.configs.rows[1].cells[0], text, "accepted spellings are preserved");
            run(&mut s, "config.activate", json!({"row":"Accepted"}));
            assert_eq!(s.doc.features[0].suppressed, suppressed, "{value}");
        }
    }

    #[test]
    fn configuration_rows_validate_the_final_parameter_graph_without_activating_it() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"L", "expression":"10 mm"}));
        run(&mut s, "parameters.add", json!({"name":"W", "expression":"L + 2 mm"}));
        run(&mut s, "config.configure", json!({"params":["L", "W"]}));
        let before = s.doc.clone();
        // Changing L first would make a cycle with W's current expression. The final row is valid.
        run(&mut s, "config.row", json!({"name":"Reordered", "values":{"L":"W + 2 mm", "W":"20 mm"}}));
        assert_eq!(s.doc.params, before.params);
        assert_eq!(s.doc.configs.active, before.configs.active);
        let saved = s.doc.clone();
        let undo_len = s.undo.len();
        assert!(s.execute("config.row", &json!({"name":"Cycle", "from":"Reordered", "values":{"W":"L"}})).is_err());
        assert_eq!(s.doc, saved);
        assert_eq!(s.undo.len(), undo_len);
        run(&mut s, "config.activate", json!({"row":"Reordered"}));
        let (values, errors) = s.doc.param_values();
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(values["L"].v, 22.0);
        assert_eq!(values["W"].v, 20.0);
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc, saved);
    }

    #[test]
    fn configured_feature_inputs_and_suppression_match_typed_cells() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length":10, "width":10, "height":10}));
        let feature = s.doc.features[0].name.clone();
        let length = s.doc.features[0].param_names[0].clone();
        s.doc_mut().units = "in".into();
        run(&mut s, "config.configure", json!({"params":[length], "features":[feature]}));
        assert_eq!(s.doc.configs.rows[0].cells[0], "10 mm", "Default captures stored feature literals in their base unit");
        run(&mut s, "config.activate", json!({"row":"Default"}));
        assert!((volume(&mut s) - 1000.0).abs() < 1e-6, "captured Default preserves geometry in an inch design");
        run(&mut s, "config.row", json!({"name":"Inches", "values":{length.clone():"2", format!("suppress:{feature}"):"NO"}}));
        run(&mut s, "config.activate", json!({"row":"Inches"}));
        assert_eq!(s.doc.config_current(&solidcraft_doc::config::Column::Param(length.clone())).as_deref(), Some("2 in"));
        assert!(s.doc.configuration_matches());
        assert!((volume(&mut s) - 5080.0).abs() < 1e-6);
        let feature_id = s.doc.features[0].id;
        run(
            &mut s,
            "config.rule",
            json!({"rule":{"id":"inch-condition","name":"Inch condition","condition":{"type":"parameter","parameter":length,"operator":"gt","expression":"5"},"effect":{"type":"drive_suppression","feature":feature_id,"value":true}}}),
        );
        run(
            &mut s,
            "config.rule",
            json!({"rule":{"id":"inch-range","name":"Inch range","condition":{"type":"always"},"effect":{"type":"parameter_range","parameter":length,"minimum":"0","maximum":"5"}}}),
        );
        let preview = run(&mut s, "config.preview", json!({"row":"Inches"}));
        assert_eq!(preview["trace"][0]["matched"], false, "bare comparison means inches for a feature length");
        assert_eq!(preview["trace"][1]["matched"], true);
    }

    #[test]
    fn configured_parameters_cannot_be_deleted_and_deleted_features_prune_columns() {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name":"spare", "expression":"10 mm"}));
        run(&mut s, "config.configure", json!({"params":["spare"]}));
        assert!(s.doc_mut().remove_param("spare").is_err());
        run(&mut s, "config.column", json!({"param":"spare", "delete":true}));
        s.doc_mut().remove_param("spare").unwrap();
        run(&mut s, "solid.box", json!({"length":10,"width":10,"height":10}));
        let feature = &s.doc.features[0];
        let id = feature.id;
        let length = feature.param_names[0].clone();
        let name = feature.name.clone();
        run(&mut s, "config.configure", json!({"params":[length], "features":[name]}));
        s.doc_mut().delete_feature(id).unwrap();
        assert!(s.doc.configs.columns.is_empty());
        assert!(s.doc.configs.rows.iter().all(|row| row.cells.is_empty()));
    }

    #[test]
    fn configurations_switch_sizes_and_suppressions() {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name": "len", "expression": "40 mm"}));
        run(&mut s, "solid.box", json!({"length": "len", "width": 20, "height": 10}));
        run(&mut s, "solid.fillet", json!({"edges": [[0, 0, 5]], "radius": 3}));
        let fillet = s.doc.features.last().map(|f| f.name.clone()).unwrap_or_default();
        let t = run(&mut s, "config.configure", json!({"params": ["len"], "features": [fillet]}));
        assert_eq!(t["rows"][0]["name"], "Default");
        run(&mut s, "config.row", json!({"name": "Long", "values": {"len": "80 mm"}}));
        run(&mut s, "config.row", json!({"name": "Sharp", "from": "Long", "values": {fillet.clone(): true}}));
        let filleted = 8000.0 - (9.0 - std::f64::consts::PI * 9.0 / 4.0) * 10.0;
        assert!((volume(&mut s) - filleted).abs() < 0.5);
        run(&mut s, "config.activate", json!({"row": "Long"}));
        assert!((volume(&mut s) - (16000.0 - (9.0 - std::f64::consts::PI * 9.0 / 4.0) * 10.0)).abs() < 0.5, "{}", volume(&mut s));
        run(&mut s, "config.activate", json!({"row": "Sharp"}));
        assert!((volume(&mut s) - 16000.0).abs() < 1e-6);
        let t = run(&mut s, "config.table", json!({}));
        assert_eq!((t["active"].as_str(), t["matches"].as_bool()), (Some("Sharp"), Some(true)), "{t}");
        // Undo goes back to the previous configuration's values.
        run(&mut s, "edit.undo", json!({}));
        assert!(volume(&mut s) > 15000.0 && volume(&mut s) < 16000.0);
        // Renaming the parameter keeps the column; editing it by hand breaks the match.
        run(&mut s, "parameters.rename", json!({"name": "len", "new_name": "length"}));
        let t = run(&mut s, "config.table", json!({}));
        assert_eq!(t["columns"][0], "param:length", "{t}");
        run(&mut s, "parameters.change", json!({"name": "length", "expression": "50 mm"}));
        assert_eq!(run(&mut s, "config.table", json!({}))["matches"], false);
        // Bad input.
        assert!(s.execute("config.row", &json!({"name": "X", "values": {"nope": 1}})).is_err());
        assert!(s.execute("config.activate", &json!({"row": "Missing", "refuse_failures": true})).is_err());
        assert!(s.execute("config.row", &json!({"name": "Broken", "values": {"length": "1/"}})).is_err());
        run(&mut s, "config.column", json!({"feature": fillet, "delete": true}));
        assert_eq!(run(&mut s, "config.table", json!({}))["columns"].as_array().map(Vec::len), Some(1));
    }

    #[test]
    fn configuration_materials_and_looks_are_undoable_and_persistent() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        let body = s.model.state().bodies.first().unwrap().name.clone();
        run(&mut s, "config.configure", json!({"materials": [body], "appearances": [body]}));
        let material = format!("material:{body}");
        let appearance = format!("appearance:{body}");
        run(&mut s, "config.row", json!({"name": "Metal", "values": {material.clone(): "steel", appearance.clone(): "ABS - Red"}}));
        run(
            &mut s,
            "config.row",
            json!({"name": "Custom", "from": "Metal", "values": {
                material.clone(): "Aluminum", appearance.clone(): {"name": "Ocean", "color": [1, 2, 3], "opacity": 0.4}
            }}),
        );
        run(&mut s, "config.activate", json!({"row": "Metal"}));
        assert_eq!(s.doc.materials.get(&body).map(String::as_str), Some("Steel"));
        assert_eq!(s.doc.appearances.bodies.get(&body).unwrap().color, [196, 40, 40]);
        let mass = run(&mut s, "inspect.measure", json!({}));
        assert!((mass["bodies"][0]["mass_g"].as_f64().unwrap() - 7.85).abs() < 1e-6);
        assert_eq!(run(&mut s, "config.table", json!({}))["matches"], true);
        run(&mut s, "config.activate", json!({"row": "Custom"}));
        let mass = run(&mut s, "inspect.measure", json!({}));
        assert!((mass["bodies"][0]["mass_g"].as_f64().unwrap() - 2.7).abs() < 1e-6);
        assert_eq!(s.doc.appearances.bodies.get(&body).unwrap().opacity, 0.4);
        let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
        assert_eq!(reopened, *s.doc);
        assert!(reopened.configuration_matches());
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.materials.get(&body).map(String::as_str), Some("Steel"));
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert!(!s.doc.materials.contains_key(&body));
        assert!(!s.doc.appearances.bodies.contains_key(&body));
        run(&mut s, "config.activate", json!({"row": "Metal"}));
        run(&mut s, "appearance.assign", json!({"bodies": [body], "appearance": "ABS - Blue"}));
        assert!(!s.doc.configuration_matches());
        run(&mut s, "config.column", json!({"appearance": body, "delete": true}));
        assert_eq!(s.doc.configs.columns.len(), 1);
        assert!(s.doc.configs.rows.iter().all(|r| r.cells.len() == 1));
    }

    #[test]
    fn configuration_styles_reject_hostile_values_without_changes() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        let body = s.model.state().bodies.first().unwrap().name.clone();
        run(&mut s, "config.configure", json!({"materials": [body], "appearances": [body]}));
        let material = format!("material:{body}");
        let appearance = format!("appearance:{body}");
        for params in [
            json!({"name": "Bad", "values": {material: "Unobtainium"}}),
            json!({"name": "Bad", "values": {appearance.clone(): "#oops"}}),
            json!({"name": "Bad", "values": {appearance.clone(): {"name": "Invalid", "color": [1, 2, 300], "opacity": 1}}}),
            json!({"name": "Bad", "values": {appearance: {"name": "Invalid", "color": [1, 2, 3], "opacity": -1}}}),
            json!({"name": "Default", "rename": ""}),
        ] {
            let before = s.doc.clone();
            assert!(s.execute("config.row", &params).is_err(), "{params}");
            assert_eq!(s.doc, before);
        }
        assert!(s.execute("config.column", &json!({"appearance": "missing"})).is_err());
        assert!(s.execute("config.column", &json!({"appearance": body, "material": body})).is_err());
        run(&mut s, "config.row", json!({"name": "Other"}));
        assert!(s.execute("config.row", &json!({"name": "Other", "rename": "Default"})).is_err());
        // A malformed persisted row must fail atomically rather than silently apply its prefix.
        std::sync::Arc::make_mut(s.doc_mut().configs.rows.first_mut().unwrap()).cells.pop();
        let before = s.doc.clone();
        assert!(s.execute("config.activate", &json!({"row": "Default", "refuse_failures": true})).is_err());
        assert_eq!(s.doc, before);
    }

    #[test]
    fn configuration_captures_unicode_custom_appearance_names() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10}));
        let body = s.model.state().bodies.first().unwrap().name.clone();
        let name = "é".repeat(128);
        run(&mut s, "appearance.assign", json!({"bodies": [body], "appearance": name, "color": [40, 90, 186]}));
        run(&mut s, "config.configure", json!({"appearances": [body]}));
        run(&mut s, "appearance.assign", json!({"bodies": [body]}));
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert_eq!(s.doc.appearances.bodies.get(&body).unwrap().name, name);
        assert!(s.doc.configuration_matches());
        let reopened = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
        assert!(reopened.configuration_matches());
    }

    #[test]
    fn configuration_styles_survive_parameter_and_body_renames() {
        let mut s = Session::default();
        run(&mut s, "parameters.change", json!({"name": "Steel", "expression": "10 mm"}));
        run(&mut s, "parameters.change", json!({"name": "double", "expression": "Steel * 2"}));
        run(&mut s, "solid.box", json!({"length": "double", "width": 10, "height": 10, "body_name": "Block"}));
        run(&mut s, "config.configure", json!({"params": ["Steel", "double"], "materials": ["Block"], "appearances": ["Block"]}));
        run(
            &mut s,
            "config.row",
            json!({"name": "Styled", "values": {
                "param:Steel": "20 mm", "param:double": "Steel * 3", "material:Block": "Steel", "appearance:Block": "Steel - Satin"
            }}),
        );
        run(&mut s, "config.activate", json!({"row": "Styled"}));
        let styles: Vec<Vec<String>> = s.doc.configs.rows.iter().map(|r| r.cells.iter().skip(2).cloned().collect()).collect();
        run(&mut s, "parameters.rename", json!({"name": "Steel", "new_name": "gauge"}));
        let after: Vec<Vec<String>> = s.doc.configs.rows.iter().map(|r| r.cells.iter().skip(2).cloned().collect()).collect();
        assert_eq!(after, styles, "renaming an expression reference must preserve style cells verbatim");
        let table = run(&mut s, "config.table", json!({}));
        assert_eq!(table["columns"][0], "param:gauge");
        assert_eq!(table["rows"][1]["values"]["param:double"], "gauge * 3");
        assert!(s.doc.configuration_matches());
        run(&mut s, "body.rename", json!({"body": "Block", "name": "Housing"}));
        let table = run(&mut s, "config.table", json!({}));
        assert_eq!(table["columns"][2], "material:Housing");
        assert_eq!(table["columns"][3], "appearance:Housing");
        assert!(s.doc.configuration_matches());
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(run(&mut s, "config.table", json!({}))["columns"][2], "material:Block");
        run(&mut s, "edit.redo", json!({}));
        let mut reopened = Session::new(solidcraft_doc::format::read(&s.doc.to_json()).unwrap());
        run(&mut reopened, "config.activate", json!({"row": "Default"}));
        assert!(!reopened.doc.materials.contains_key("Housing"));
        assert!(!reopened.doc.appearances.bodies.contains_key("Housing"));
        run(&mut reopened, "config.activate", json!({"row": "Styled"}));
        assert_eq!(reopened.doc.materials.get("Housing").map(String::as_str), Some("Steel"));
        assert_eq!(reopened.doc.appearances.bodies.get("Housing").unwrap().name, "Steel - Satin");
        assert!(!reopened.doc.materials.contains_key("Block"));
        assert!(!reopened.doc.appearances.bodies.contains_key("Block"));
        assert!((volume(&mut reopened) - 6000.0).abs() < 1e-6);
        assert!(reopened.doc.configuration_matches());
    }

    /// Update from design (T-686) writes the design's current value of each column into the
    /// active row as one undo step, lists a change the table has no column for, keeps a parameter
    /// cell's expression rather than its number, and leaves a rule-driven cell alone.
    #[test]
    fn update_from_design_takes_the_designs_values_into_the_row() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name":"base","expression":"10 mm"}));
        run(&mut s, "parameters.add", json!({"name":"width","expression":"20 mm"}));
        run(&mut s, "solid.box", json!({"length":"width","width":10,"height":10}));
        run(&mut s, "solid.box", json!({"length":5,"width":5,"height":5,"base":[0,0,20]}));
        run(&mut s, "solid.box", json!({"length":4,"width":4,"height":4,"base":[0,0,40]}));
        let (tower, cap) = (s.doc.features[1].id, s.doc.features[2].id);
        let names = [s.doc.features[0].name.clone(), s.doc.features[1].name.clone()];
        run(&mut s, "config.configure", json!({"params":["width"],"features":names}));
        run(&mut s, "config.row", json!({"name":"Short","values":{"param:width":"12 mm"}}));
        assert!((volume(&mut s) - (2000.0 + 125.0 + 64.0)).abs() < 1e-6, "20×10×10 + 5³ + 4³");
        // Edit the design by hand: a new width, the tower suppressed, and the cap too (no column).
        run(&mut s, "parameters.change", json!({"name":"width","expression":"30 mm"}));
        run(&mut s, "timeline.suppress", json!({"feature": tower, "suppressed": true}));
        run(&mut s, "timeline.suppress", json!({"feature": cap, "suppressed": true}));
        assert!(!s.doc.configuration_matches());
        let undo = s.undo.len();
        let reply = run(&mut s, "config.update_from_design", json!({}));
        assert_eq!(reply["row"], "Default");
        let tower_key = format!("suppress:{}", names[1]);
        assert_eq!(reply["updated"], json!(["param:width", tower_key]));
        assert_eq!(reply["not_captured"], json!([format!("suppress:{}", s.doc.feature(cap).unwrap().name)]));
        assert_eq!(s.doc.configs.rows[0].cells, ["30 mm", "false", "true"]);
        assert!(s.doc.configuration_matches(), "the design now is the row");
        assert_eq!(s.undo.len(), undo + 1, "one undo step");
        // The other row is untouched, and activating back and forth keeps both.
        assert_eq!(s.doc.configs.rows[1].cells, ["12 mm", "false", "false"]);
        run(&mut s, "config.activate", json!({"row":"Short"}));
        run(&mut s, "config.activate", json!({"row":"Default"}));
        assert!((volume(&mut s) - 3000.0).abs() < 1e-6, "30×10×10, tower and cap suppressed");
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.configs.rows[0].cells, ["20 mm", "false", "false"], "undo puts the row back");
        run(&mut s, "edit.redo", json!({}));

        // A parameter cell takes the expression: it keeps `base * 3` when `base` changes.
        run(&mut s, "parameters.change", json!({"name":"width","expression":"base * 3"}));
        run(&mut s, "config.update_from_design", json!({"row":"Default"}));
        assert_eq!(s.doc.configs.rows[0].cells[0], "base * 3");
        run(&mut s, "parameters.change", json!({"name":"base","expression":"12 mm"}));
        let reply = run(&mut s, "config.update_from_design", json!({}));
        assert_eq!(reply["updated"], json!([]));
        assert_eq!(reply["not_captured"], json!(["param:base"]), "base has no column");
        run(&mut s, "parameters.add", json!({"name":"spare","expression":"5 mm"}));
        let reply = run(&mut s, "config.update_from_design", json!({}));
        assert_eq!(reply["not_captured"], json!(["param:spare"]), "a parameter added since is listed too");
        assert_eq!(s.doc.configs.rows[0].cells[0], "base * 3");

        // A row by name that isn't active takes the design's values and becomes the active row.
        run(&mut s, "config.update_from_design", json!({"row":"Short"}));
        assert_eq!(s.doc.configs.active.as_deref(), Some("Short"));
        assert_eq!(s.doc.configs.rows[1].cells[0], "base * 3");

        // A rule that drives the tower's suppression keeps the tower's cell.
        let rule = json!({"id":"tower","name":"tower","enabled":true,"condition":{"type":"always"},
            "effect":{"type":"drive_suppression","feature":tower,"value":true}});
        run(&mut s, "config.rule", json!({"rule":rule}));
        run(&mut s, "config.activate", json!({"row":"Short"}));
        assert!(s.doc.feature(tower).unwrap().suppressed);
        let reply = run(&mut s, "config.update_from_design", json!({}));
        assert_eq!(reply["driven_by_rule"], json!([tower_key]));
        assert_eq!(s.doc.configs.rows[1].cells[1], "false", "the rule's value isn't written into the cell");

        for (p, message) in [(json!({"row":"Nope"}), "no row `Nope`"), (json!({"row":true}), "`row` must be a row's name or id")] {
            let err = s.execute("config.update_from_design", &p).unwrap_err().to_string();
            assert!(err.contains(message), "{p}: {err}");
        }
        let mut empty = Session::default();
        let err = empty.execute("config.update_from_design", &json!({})).unwrap_err().to_string();
        assert!(err.contains("no configuration is active"), "{err}");
    }

    fn hinged_arm_session() -> (Session, u64) {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "theta", "expression": "30 deg"}));
        run(&mut s, "component.create", json!({"name": "Base", "grounded": true}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 0, 10]}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        let arm_occ = s.doc.occurrence_of(s.doc.find_component("Arm").unwrap()).unwrap().id;
        run(
            &mut s,
            "joint.as_built",
            json!({
                "type": "revolute",
                "name": "Hinge",
                "a": "Base",
                "b": "Arm",
                "at": {"occurrence": "Base", "point": [0, 0, 10], "z": [0, 0, 1]},
                "limits": [[0, 180]]
            }),
        );
        run(
            &mut s,
            "assembly.constraint.create",
            json!({
                "type": "angle",
                "name": "FixedAngle",
                "a": {"occurrence": "Base", "face": [10, 0, 5]},
                "b": {"occurrence": "Arm", "face": [20, 0, 15]},
                "angle": "theta"
            }),
        );
        (s, arm_occ)
    }

    fn arm_angle_deg(s: &Session, arm_occ: u64) -> f64 {
        let m = solidcraft_doc::joints::occurrence_world(&s.doc, arm_occ);
        m[0][1].det_atan2(m[0][0]).to_degrees().rem_euclid(360.0)
    }

    #[test]
    fn suppress_joint_switches_between_fixed_angles_and_free_revolute() {
        let (mut s, arm_occ) = hinged_arm_session();
        run(&mut s, "config.configure", json!({"params": ["theta"], "joints": ["FixedAngle"]}));
        run(&mut s, "config.row", json!({"name": "Fixed 90", "values": {"param:theta": "90 deg", "suppress_joint:FixedAngle": false}}));
        run(&mut s, "config.row", json!({"name": "Free", "values": {"suppress_joint:FixedAngle": true}}));

        let r = run(&mut s, "config.activate", json!({"row": "Free"}));
        assert_eq!(r["active"], "Free");
        assert!(s.doc.joint(s.doc.assembly.joints[1].id).unwrap().suppressed);
        let list = run(&mut s, "joint.list", json!({}));
        let arm_dof = list["dof"].as_array().unwrap().iter().find(|d| d["occurrence"] == json!(arm_occ)).unwrap()["dof"].as_u64();
        assert_eq!(arm_dof, Some(1), "{list}");
        let driven = run(&mut s, "joint.drive", json!({"joint": "Hinge", "value": 120}));
        assert_eq!(driven["moved"], json!(true), "{driven}");
        assert!((arm_angle_deg(&s, arm_occ) - 120.0).abs() < 1e-4);

        run(&mut s, "config.activate", json!({"row": "Fixed 90"}));
        assert!(!s.doc.joint(s.doc.assembly.joints[1].id).unwrap().suppressed);
        let list = run(&mut s, "joint.list", json!({}));
        let arm_dof = list["dof"].as_array().unwrap().iter().find(|d| d["occurrence"] == json!(arm_occ)).unwrap()["dof"].as_u64();
        assert_eq!(arm_dof, Some(0), "{list}");
        let angle90 = arm_angle_deg(&s, arm_occ);
        assert!((angle90 - 90.0).abs() < 1e-4 || (angle90 - 270.0).abs() < 1e-4, "angle90={angle90}");

        run(&mut s, "config.activate", json!({"row": "Default"}));
        let angle30 = arm_angle_deg(&s, arm_occ);
        assert!((angle30 - 150.0).abs() < 1e-4 || (angle30 - 210.0).abs() < 1e-4, "angle30={angle30}");
        assert!(s.doc.configuration_matches());
    }

    /// #24180 W36: a configuration can suppress a weld: its column is keyed by the weld's label or
    /// W-number, a row turns it off or on, the table says whether the design matches, the column is
    /// saved, and deleting the weld removes its column.
    #[test]
    fn a_configuration_suppresses_a_weld() {
        let mut s = Session::default();
        let [w1, w2] = [1, 2].map(|n| {
            let weld = crate::tests::tee_weld(&mut s, n, json!({"size": {"z": 4}}));
            run(&mut s, "weld.create", weld)["id"].as_u64().unwrap()
        });
        // labelled as the weld panel's Q210 label names it
        s.doc_mut().welds[1].label = Some("Root".into());
        let table = run(&mut s, "config.configure", json!({"welds": [w1, w2]}));
        assert_eq!(s.doc.configs.columns, vec![super::Column::SuppressWeld(w1), super::Column::SuppressWeld(w2)]);
        assert!(table.to_string().contains("suppress_weld:W1") && table.to_string().contains("suppress_weld:Root"), "{table}");
        run(&mut s, "config.row", json!({"name": "Without W1", "values": {"suppress_weld:W1": true}}));

        run(&mut s, "config.activate", json!({"row": "Without W1"}));
        let on = |s: &Session, id: u64| s.doc.welds.iter().find(|w| w.id == id).map(|w| w.suppressed);
        assert_eq!((on(&s, w1), on(&s, w2)), (Some(true), Some(false)));
        assert!(s.doc.configuration_matches());
        run(&mut s, "weld.suppress", json!({"ids": [w2], "suppressed": true}));
        assert!(!s.doc.configuration_matches(), "W2 off is not the row");
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert_eq!((on(&s, w1), on(&s, w2)), (Some(false), Some(false)));
        assert!(s.doc.configuration_matches());

        let bad = s.execute("config.row", &json!({"name": "Bad", "values": {"suppress_weld:W1": "maybe"}}));
        assert!(matches!(bad, Err(crate::EngineError::BadParams { .. })), "{bad:?}");
        let gone = s.execute("config.column", &json!({"weld": w2 + 1000}));
        assert!(matches!(gone, Err(crate::EngineError::BadParams { .. })), "{gone:?}");

        let read = solidcraft_doc::format::read(&s.doc.to_json()).unwrap();
        assert_eq!(read.configs.columns, s.doc.configs.columns);

        run(&mut s, "weld.delete", json!({"id": w1}));
        assert_eq!(s.doc.configs.columns, vec![super::Column::SuppressWeld(w2)]);
        assert!(s.doc.configs.rows.iter().all(|r| r.cells.len() == 1));
    }

    #[test]
    fn suppress_joint_refuses_new_conflicts_and_errors_but_allows_existing_conflicts() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "theta", "expression": "30 deg"}));
        run(&mut s, "component.create", json!({"name": "Base", "grounded": true}));
        run(&mut s, "solid.box", json!({"length": 20, "width": 20, "height": 10}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(&mut s, "component.create", json!({"name": "Arm", "grounded": false}));
        run(&mut s, "solid.box", json!({"length": 40, "width": 10, "height": 10, "corner": [0, 0, 10]}));
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(
            &mut s,
            "joint.as_built",
            json!({
                "type": "revolute",
                "name": "Hinge",
                "a": "Base",
                "b": "Arm",
                "at": {"occurrence": "Base", "point": [0, 0, 10], "z": [0, 0, 1]},
                "limits": [[0, 180]]
            }),
        );
        // Create ConflictRigid at 0 deg before FixedAngle rotates Arm to 150 deg.
        run(
            &mut s,
            "joint.create",
            json!({
                "type": "rigid",
                "name": "ConflictRigid",
                "a": {"occurrence": "Base", "point": [0, 0, 10], "x": [1, 0, 0]},
                "b": {"occurrence": "Arm", "point": [0, 0, 10], "x": [1, 0, 0]}
            }),
        );
        run(&mut s, "joint.edit", json!({"joint": "ConflictRigid", "suppressed": true}));
        run(
            &mut s,
            "assembly.constraint.create",
            json!({
                "type": "angle",
                "name": "FixedAngle",
                "a": {"occurrence": "Base", "face": [10, 0, 5]},
                "b": {"occurrence": "Arm", "face": [20, 0, 15]},
                "angle": "theta"
            }),
        );
        run(&mut s, "config.configure", json!({"params": ["theta"], "joints": ["ConflictRigid"]}));
        run(&mut s, "config.row", json!({"name": "Conflicting", "values": {"suppress_joint:ConflictRigid": false}}));

        let before = s.doc.clone();
        let preview_err = s.execute("config.preview", &json!({"row": "Conflicting", "refuse_failures": true})).unwrap_err().to_string();
        assert!(preview_err.contains("ConflictRigid") && preview_err.contains("conflict"), "{preview_err}");
        assert_eq!(s.doc, before);

        let activate_err = s.execute("config.activate", &json!({"row": "Conflicting", "refuse_failures": true})).unwrap_err().to_string();
        assert!(activate_err.contains("ConflictRigid") && activate_err.contains("conflict"), "{activate_err}");
        assert_eq!(s.doc, before);

        // Lost origin error when a feature referenced by an unsuppressed joint is suppressed.
        run(&mut s, "component.activate", json!({"component": "Base"}));
        let extra = run(
            &mut s,
            "solid.box",
            json!({"length": 5, "width": 5, "height": 5, "corner": [30, 0, 20], "operation": "new", "name": "Extra"}),
        )["feature"]
            .as_u64()
            .unwrap();
        run(&mut s, "component.activate", json!({"component": "root"}));
        run(
            &mut s,
            "joint.as_built",
            json!({
                "type": "rigid",
                "name": "ExtraRigid",
                "a": "Base",
                "b": "Arm",
                "at": {"occurrence": "Base", "face": [32, 0, 22]}
            }),
        );
        run(&mut s, "config.column", json!({"feature": "Extra"}));
        run(&mut s, "config.column", json!({"joint": "ExtraRigid"}));
        run(&mut s, "config.row", json!({"name": "MissingOrigin", "values": {"suppress:Extra": true, "suppress_joint:ExtraRigid": false}}));
        run(&mut s, "config.row", json!({"name": "CleanHidden", "values": {"suppress:Extra": true, "suppress_joint:ExtraRigid": true}}));

        let before_missing = s.doc.clone();
        let missing_err = s.execute("config.preview", &json!({"row": "MissingOrigin", "refuse_failures": true})).unwrap_err().to_string();
        assert!(missing_err.contains("ExtraRigid"), "{missing_err}");
        assert!(s.execute("config.activate", &json!({"row": "MissingOrigin", "refuse_failures": true})).is_err());
        assert_eq!(s.doc, before_missing);
        run(&mut s, "config.activate", json!({"row": "CleanHidden"}));
        assert!(s.doc.feature(extra).unwrap().suppressed);

        // An unchanged pre-existing conflict does not block switching another row.
        run(&mut s, "joint.delete", json!({"joint": "ExtraRigid"}));
        run(&mut s, "config.activate", json!({"row": "Default"}));
        run(&mut s, "parameters.add", json!({"name": "W", "expression": "20 mm"}));
        run(&mut s, "config.column", json!({"param": "W"}));
        run(&mut s, "joint.edit", json!({"joint": "ConflictRigid", "suppressed": false}));
        run(&mut s, "config.column", json!({"joint": "ConflictRigid", "delete": true}));
        run(&mut s, "config.row", json!({"name": "Wide", "values": {"param:W": "30 mm"}}));
        run(&mut s, "config.activate", json!({"row": "Wide"}));
        assert_eq!(s.doc.configs.active.as_deref(), Some("Wide"));
    }

    #[test]
    fn suppress_joint_update_cleanup_and_script_export() {
        let (mut s, _) = hinged_arm_session();
        let hinge_id = s.doc.assembly.joints[0].id;
        let angle_id = s.doc.assembly.joints[1].id;
        run(&mut s, "config.configure", json!({"joints": [angle_id]}));
        run(&mut s, "config.row", json!({"name": "Free", "values": {"suppress_joint:FixedAngle": true}}));

        // Capture changed joint suppression and flag unconfigured joint suppression in not_captured.
        run(&mut s, "joint.edit", json!({"joint": angle_id, "suppressed": true}));
        run(&mut s, "joint.edit", json!({"joint": hinge_id, "suppressed": true}));
        let updated = run(&mut s, "config.update_from_design", json!({}));
        assert_eq!(updated["updated"], json!(["suppress_joint:FixedAngle"]));
        assert_eq!(updated["not_captured"], json!(["suppress_joint:Hinge"]));
        assert_eq!(s.doc.configs.rows[0].cells, ["true"]);

        // Deleting a joint removes its configuration column and preserves row cell alignment.
        run(&mut s, "joint.delete", json!({"joint": angle_id}));
        assert!(s.doc.configs.columns.is_empty());
        assert!(s.doc.configs.rows.iter().all(|r| r.cells.is_empty()));

        // Script export with a plain joint column (`Hinge`) emits config.column {"joint": "Hinge"}.
        run(&mut s, "config.column", json!({"joint": "Hinge"}));
        let script = run(&mut s, "timeline.export_script", json!({}));
        let commands = script["script"]["commands"].as_array().unwrap();
        assert!(commands.iter().any(|step| step["command"] == "config.column" && step["params"] == json!({"joint": "Hinge"})), "{script}");

        // Deleting a component removes columns for joints referencing its occurrences.
        run(&mut s, "component.delete", json!({"component": "Arm"}));
        assert!(s.doc.configs.columns.is_empty());
        assert!(s.doc.configs.rows.iter().all(|r| r.cells.is_empty()));
    }

    #[test]
    fn suppress_joint_numeric_name_column_delete_row_edit_and_script_export() {
        let (mut s, _) = hinged_arm_session();
        let hinge_id = s.doc.assembly.joints[0].id;
        let angle_id = s.doc.assembly.joints[1].id;
        run(&mut s, "joint.edit", json!({"joint": hinge_id, "name": angle_id.to_string()}));
        run(&mut s, "config.configure", json!({"joints": [hinge_id, angle_id]}));

        // `hinge_id` has numeric name `angle_id.to_string()`, so `config_key` falls back to its id (`suppress_joint:{hinge_id}`).
        assert_eq!(s.doc.config_key(&s.doc.configs.columns[0]), format!("suppress_joint:{hinge_id}"));
        assert_eq!(s.doc.config_key(&s.doc.configs.columns[1]), "suppress_joint:FixedAngle");

        // Numeric `{"joint": angle_id, "delete": true}` must delete `angle_id`, not `hinge_id` named `"{angle_id}"`.
        run(&mut s, "config.column", json!({"joint": angle_id, "delete": true}));
        assert_eq!(s.doc.configs.columns, vec![solidcraft_doc::config::Column::SuppressJoint(hinge_id)]);

        // Script export must refuse `hinge_id` because its name equals another joint's id / is numeric.
        let err = s.execute("timeline.export_script", &json!({})).unwrap_err().to_string();
        assert!(err.contains("joint"), "{err}");

        // Canonical key still resolves `hinge_id` when another joint's column follows.
        run(&mut s, "joint.edit", json!({"joint": hinge_id, "name": "Clamp"}));
        run(&mut s, "config.column", json!({"joint": angle_id}));
        run(
            &mut s,
            "config.row",
            json!({"name": "Check", "values": {format!("suppress_joint:{hinge_id}"): true, "suppress_joint:FixedAngle": false}}),
        );
        let row = s.doc.configs.rows.iter().find(|r| r.name == "Check").unwrap();
        assert_eq!(row.cells, vec!["true", "false"]);
    }

    #[test]
    fn suppress_occurrence_changes_only_one_placement_of_a_linked_part() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("plate.sc");
        let parent = dir.path().join("parent.sc");
        let mut part = Session::default();
        run(&mut part, "solid.box", json!({"length":10,"width":5,"height":2}));
        run(&mut part, "file.save", json!({"path":source}));
        let mut s = Session::default();
        let link = run(&mut s, "component.insert_design", json!({"path":source,"name":"Plate"}));
        let first = s.doc.occurrence_of(link["component"].as_u64().unwrap()).unwrap().id;
        let copy = run(&mut s, "occurrence.copy", json!({"component":link["component"],"translate":[50,0,0]}))["occurrence"].as_u64().unwrap();
        let key = format!("suppress_occurrence:{first}");
        let table = run(&mut s, "config.configure", json!({"occurrences":[first]}));
        assert_eq!(table["columns"], json!([key]));
        assert_eq!(table["rows"][0]["values"][&key], "false");
        assert!(s.execute("config.row", &json!({"name":"One","values":{&key:"maybe"}})).is_err());
        run(&mut s, "config.row", json!({"name":"One","values":{&key:true}}));
        run(&mut s, "config.column", json!({"occurrence":copy}));
        run(&mut s, "config.row", json!({"name":"None","values":{&key:true,format!("suppress_occurrence:{copy}"):true}}));
        let mass = |s: &mut Session, count: usize| {
            assert_eq!(s.world_state().unwrap().bodies.len(), count);
            let bom = run(s, "assembly.bom", json!({"mass":true}));
            assert_eq!(bom["rows"][0]["count"], count as u64);
            assert!((volume(s) - 100.0 * count as f64).abs() < 1e-6);
            bom["total_mass_g"].as_f64().unwrap()
        };
        let both = mass(&mut s, 2);
        // The centre of the bodies the model shows: the plates are equal, so the mean of theirs.
        let centre = |s: &mut Session| -> [f64; 3] {
            let measured = run(s, "inspect.measure", json!({}));
            let bodies = measured["bodies"].as_array().unwrap();
            let mut sum = [0.0; 3];
            for body in bodies {
                for (axis, sum) in sum.iter_mut().enumerate() {
                    *sum += body["center_of_mass"][axis].as_f64().unwrap();
                }
            }
            sum.map(|v| v / bodies.len() as f64)
        };
        // Two equal plates 50 mm apart along X: the pair's centre is midway, so the copy alone is
        // 25 mm past it and the first alone 25 mm before it, at the same Y and Z.
        let pair = centre(&mut s);
        let alone = |s: &mut Session, dx: f64| {
            let c = centre(s);
            assert!((c[0] - pair[0] - dx).abs() < 1e-6 && (c[1] - pair[1]).abs() < 1e-6 && (c[2] - pair[2]).abs() < 1e-6, "{c:?} against {pair:?}");
        };
        run(&mut s, "config.row", json!({"name":"Copy out","values":{format!("suppress_occurrence:{copy}"):true}}));
        run(&mut s, "config.activate", json!({"row":"Copy out"}));
        assert_eq!(s.doc.active_occurrences().map(|o| o.id).collect::<Vec<_>>(), vec![first]);
        assert!(both > 0.0 && (mass(&mut s, 1) * 2.0 - both).abs() < 1e-6);
        alone(&mut s, -25.0);
        run(&mut s, "config.activate", json!({"row":"One"}));
        assert!(s.doc.configuration_matches());
        assert_eq!(s.doc.active_occurrences().map(|o| o.id).collect::<Vec<_>>(), vec![copy]);
        assert!((mass(&mut s, 1) * 2.0 - both).abs() < 1e-6);
        alone(&mut s, 25.0);
        for every in [false, true] {
            let listed = run(&mut s, "assembly.mass_properties", json!({"every_placement":every}));
            assert_eq!(listed["occurrences"].as_array().unwrap().len(), 2);
            assert_eq!(listed["occurrences"][1]["occurrence"], copy);
            assert!((listed["occurrences"][1]["mass"]["mass_kg"].as_f64().unwrap() * 2000.0 - both).abs() < 1e-6);
        }
        // Undo goes back to the row before, redo to this one.
        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.active_occurrences().map(|o| o.id).collect::<Vec<_>>(), vec![first]);
        alone(&mut s, -25.0);
        run(&mut s, "edit.redo", json!({}));
        alone(&mut s, 25.0);
        run(&mut s, "file.save", json!({"path":parent}));
        let mut back = Session::default();
        run(&mut back, "doc.open", json!({"path":parent}));
        assert!(back.doc.configuration_matches());
        assert!((mass(&mut back, 1) * 2.0 - both).abs() < 1e-6);
        alone(&mut back, 25.0);
        // Link this assembly one level deeper. Keep the surviving placement's
        // frame, and make sure suppressing the parent leaves no orphan mass.
        let mut outer = Session::default();
        let top = run(&mut outer, "component.insert_design", json!({"path":parent,"structure":true}));
        let id = outer.doc.occurrence_of(top["component"].as_u64().unwrap()).unwrap().id;
        assert!((volume(&mut outer) - 100.0).abs() < 1e-6);
        alone(&mut outer, 25.0);
        run(&mut outer, "config.configure", json!({"occurrences":[id]}));
        run(&mut outer, "config.row", json!({"name":"Empty","values":{format!("suppress_occurrence:{id}"):true}}));
        run(&mut outer, "config.activate", json!({"row":"Empty"}));
        assert!(outer.world_state().unwrap().bodies.is_empty());
        assert_eq!(run(&mut outer, "assembly.mass_properties", json!({}))["occurrences"].as_array().unwrap().len(), 1);
        run(&mut back, "config.activate", json!({"row":"None"}));
        assert!(back.world_state().unwrap().bodies.is_empty());
        assert_eq!(run(&mut back, "assembly.bom", json!({}))["rows"], json!([]));
        run(&mut back, "config.activate", json!({"row":"Default"}));
        assert_eq!(mass(&mut back, 2), both);
        run(&mut back, "config.activate", json!({"row":"One"}));
        run(&mut back, "config.column", json!({"occurrence":first,"delete":true}));
        assert_eq!(mass(&mut back, 2), both);
        back.doc_mut().remove_occurrences(&std::collections::BTreeSet::from([copy]));
        assert!(back.doc.configs.columns.is_empty());
        assert!(back.doc.configs.rows.iter().all(|row| row.cells.is_empty()));
    }

    /// A part placed at 20, 70 and 120 mm along X, with a 1 mm cube and a sketch `S` on XY, a
    /// column for each placement, and the rows `Without first` and `None`. Returns the component
    /// and its three placements.
    fn part_placed_three_times() -> (Session, u64, [u64; 3]) {
        let mut s = Session::default();
        let part = run(&mut s, "component.create", json!({"name": "Part", "grounded": false}));
        let (component, first) = (part["component"].as_u64().unwrap(), part["occurrence"].as_u64().unwrap());
        run(&mut s, "solid.box", json!({"length": 1, "width": 1, "height": 1}));
        run(&mut s, "sketch.create", json!({"plane": "XY", "name": "S"}));
        run(&mut s, "sketch.point", json!({"point": [0, 0]}));
        run(&mut s, "sketch.finish", json!({}));
        run(&mut s, "occurrence.move", json!({"occurrence": first, "translate": [20, 0, 0]}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let second = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [50, 0, 0]}))["occurrence"].as_u64().unwrap();
        let third = run(&mut s, "occurrence.copy", json!({"occurrence": first, "translate": [100, 0, 0]}))["occurrence"].as_u64().unwrap();
        let x = |id: u64| s.doc.occurrences.iter().find(|o| o.id == id).unwrap().transform[3][0];
        assert_eq!([x(first), x(second), x(third)], [20.0, 70.0, 120.0]);
        let key = |id: u64| format!("suppress_occurrence:{id}");
        run(&mut s, "config.configure", json!({"occurrences": [first, second, third]}));
        run(&mut s, "config.row", json!({"name": "Without first", "values": {key(first): true}}));
        run(&mut s, "config.row", json!({"name": "None", "values": {key(first): true, key(second): true, key(third): true}}));
        (s, component, [first, second, third])
    }

    /// Where the world shows the cubes of side `side`: the X of each one's lowest corner, in order.
    fn cubes_at(s: &Session, side: f64) -> Vec<f64> {
        use solidcraft_geom::MeshGeom as _;
        let world = s.world_state().unwrap();
        let bounds = world.bodies.iter().map(|b| b.mesh().bounds());
        let mut at: Vec<f64> = bounds.filter(|b| (b.max.x - b.min.x - side).abs() < 1e-9).map(|b| (b.min.x * 1e6).round() / 1e6).collect();
        at.sort_by(f64::total_cmp);
        at
    }

    /// #33176: a row that suppresses the placement being edited leaves the edit in its component,
    /// as a deleted placement does, at the first placement still placed: a box made at a world
    /// point shows at that point. With no placement left, the frame is the first placement's own,
    /// so the box stands at the typed point once a row places the part again. Before, both cases
    /// took the world point as the component's own, and the box stood a placement away from it.
    #[test]
    fn a_row_that_suppresses_the_edited_placement_keeps_world_input_where_it_is_typed() {
        let (mut s, component, [first, second, third]) = part_placed_three_times();
        run(&mut s, "component.activate", json!({"component": component, "occurrence": first, "path": [first]}));
        assert_eq!(s.active_component_frame()[3][0], 20.0);

        run(&mut s, "config.activate", json!({"row": "Without first"}));
        assert_eq!(s.active_component, component);
        // 100 mm in the world is 30 mm in the part where the second placement shows it, so the
        // third placement, 50 mm on, shows it at 150 mm.
        run(&mut s, "solid.box", json!({"length": 5, "width": 5, "height": 5, "corner": [100, 0, 0], "operation": "new"}));
        assert_eq!(cubes_at(&s, 5.0), [100.0, 150.0]);
        assert_eq!((s.active_occurrence_path.clone(), s.active_path()), (Some(vec![second]), vec![second]));
        assert_eq!(s.active_component_frame()[3][0], 70.0);
        // A sketch on the box's top face, picked where the second placement shows it, lies there:
        // the face is found from the placement that is edited.
        run(&mut s, "sketch.create", json!({"plane": {"face": [102.5, 2.5, 5]}, "name": "Top"}));
        run(&mut s, "sketch.point", json!({"point": [1, 1]}));
        run(&mut s, "sketch.finish", json!({}));
        let top = s.doc.find_feature("Top").unwrap().id;
        let plane = s.world_state().unwrap().sketches.iter().find(|sk| sk.feature == top).unwrap().plane;
        assert!((plane.origin.z - 5.0).abs() < 1e-9 && plane.x.z.abs() < 1e-9 && plane.y.z.abs() < 1e-9, "{plane:?}");
        // The same with the part activated only after the row.
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "component.activate", json!({"component": component}));
        assert_eq!(s.active_occurrence_path, Some(vec![second]));
        assert_eq!(s.active_component_frame()[3][0], 70.0);
        // A placement of its own stays the one edited: the row does not suppress it.
        run(&mut s, "component.activate", json!({"component": component, "occurrence": third, "path": [third]}));
        run(&mut s, "config.activate", json!({"row": "Default"}));
        run(&mut s, "config.activate", json!({"row": "Without first"}));
        assert_eq!(s.active_occurrence_path, Some(vec![third]));
        assert_eq!(s.active_component_frame()[3][0], 120.0);

        // Nothing places the part: the first placement's own frame, 20 mm along X.
        run(&mut s, "config.activate", json!({"row": "None"}));
        assert!(s.world_state().unwrap().bodies.is_empty());
        assert_eq!((s.active_component, s.active_occurrence_path.clone()), (component, None));
        assert_eq!(s.active_component_frame()[3][0], 20.0);
        run(&mut s, "solid.box", json!({"length": 3, "width": 3, "height": 3, "corner": [200, 0, 0], "operation": "new"}));
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert_eq!(cubes_at(&s, 3.0), [200.0, 250.0, 300.0]);
    }

    /// #33176: with the first of three placements suppressed, the part's sketch is drawn at the
    /// second and copied to the third, also while the second is the placement being edited.
    /// Before, the copies were worked out from the suppressed first placement, so the third
    /// showed no sketch, and the edited placement drew its sketch a placement away.
    #[test]
    fn a_sketch_is_shown_on_every_placement_left_when_the_first_is_suppressed() {
        let (mut s, component, [first, second, third]) = part_placed_three_times();
        let sketch = s.doc.find_feature("S").unwrap().id;
        // Where the sketch is drawn, and the placements it is copied to with the move to each.
        let shown = |s: &Session| {
            let world = s.world_state().unwrap();
            let mm = |x: f64| (x * 1e6).round() / 1e6;
            let drawn = world.sketches.iter().find(|sk| sk.feature == sketch).unwrap().plane.origin.x;
            let copies =
                world.sketch_copies.get(&sketch).map(|copies| copies.iter().map(|c| (c.path.clone(), mm(c.delta[3][0]))).collect::<Vec<_>>());
            (mm(drawn), copies.unwrap_or_default())
        };
        assert_eq!(shown(&s), (20.0, vec![(vec![second], 50.0), (vec![third], 100.0)]));
        run(&mut s, "config.activate", json!({"row": "Without first"}));
        assert_eq!(shown(&s), (70.0, vec![(vec![third], 50.0)]));
        assert_eq!(s.feature_path(component), [second]);
        run(&mut s, "component.activate", json!({"component": component, "occurrence": second, "path": [second]}));
        assert_eq!(shown(&s), (70.0, vec![(vec![third], 50.0)]));
        run(&mut s, "component.activate", json!({"component": component, "occurrence": third, "path": [third]}));
        assert_eq!(shown(&s), (120.0, vec![(vec![second], -50.0)]));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert_eq!(shown(&s), (20.0, vec![(vec![second], 50.0), (vec![third], 100.0)]));
        assert_eq!(s.feature_path(component), [first]);
    }

    /// #33176: a construction point of the design on a point of the part's sketch stands where
    /// the world shows that sketch: at the part's first placement, and at the second while a row
    /// suppresses the first. Before, a row switch kept the point the row before it had built, so
    /// what a row gave depended on the rows activated before it.
    #[test]
    fn a_design_point_on_a_part_sketch_follows_the_row_that_is_active() {
        let (mut s, _, [_, second, _]) = part_placed_three_times();
        let sketch = run(&mut s, "sketch.inspect", json!({"sketch": "S"}));
        let point = sketch["points"][0]["id"].as_str().unwrap().to_string();
        run(&mut s, "construct.point.vertex", json!({"point": {"sketch": "S", "point": point}, "name": "Pin"}));
        let pin = |s: &Session| {
            let state = s.model.state();
            match &state.construct.iter().find(|c| c.name == "Pin").unwrap().geom {
                solidcraft_doc::construct::ConstructGeom::Point(p) => (p.x * 1e6).round() / 1e6,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(pin(&s), 20.0);
        run(&mut s, "config.activate", json!({"row": "Without first"}));
        assert_eq!(pin(&s), 70.0);
        // The same as a design evaluated from nothing gives.
        run(&mut s, "timeline.compute_all", json!({}));
        assert_eq!(pin(&s), 70.0);
        // After a move of the placement that stands in for the first one, too.
        run(&mut s, "occurrence.move", json!({"occurrence": second, "translate": [10, 0, 0]}));
        let moved = pin(&s);
        run(&mut s, "timeline.compute_all", json!({}));
        assert_eq!(moved, pin(&s));
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert_eq!(pin(&s), 20.0);
    }

    /// #33176: a construction plane of the part is shown where the world has it and a feature
    /// reads it: at the part's first placement, and at the second while a row suppresses the
    /// first. Before, the view kept drawing it at the suppressed placement, where no part is.
    #[test]
    fn a_part_plane_is_shown_at_the_first_placement_left_when_the_first_is_suppressed() {
        let (mut s, component, _) = part_placed_three_times();
        run(&mut s, "component.activate", json!({"component": component}));
        run(&mut s, "construct.plane.offset", json!({"base": "YZ", "offset": 5, "name": "Wall"}));
        run(&mut s, "component.activate", json!({"component": 0}));
        let mm = |x: f64| (x * 1e6).round() / 1e6;
        // Where the view draws the plane, and where the world has it.
        let wall = |s: &Session| {
            let shown = crate::view::construction_planes(s).into_iter().find(|(_, name, _)| name == "Wall").unwrap().2;
            let world = s.world_state().unwrap();
            let placed = match &world.construct.iter().find(|c| c.name == "Wall").unwrap().geom {
                solidcraft_doc::construct::ConstructGeom::Plane(p) => p.origin.x,
                other => panic!("{other:?}"),
            };
            (mm(shown.origin.x), mm(placed))
        };
        assert_eq!(wall(&s), (25.0, 25.0));
        run(&mut s, "config.activate", json!({"row": "Without first"}));
        assert_eq!(wall(&s), (75.0, 75.0));
        // The same while the part is the one edited, at the second placement.
        run(&mut s, "component.activate", json!({"component": component}));
        assert_eq!(wall(&s), (75.0, 75.0));
        run(&mut s, "component.activate", json!({"component": 0}));
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert_eq!(wall(&s), (25.0, 25.0));
    }

    #[test]
    fn suppress_folder_toggles_nested_features_and_joints_per_row() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Base", "name": "Base"}));
        run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Addon", "name": "Addon"}));
        run(&mut s, "solid.box", json!({"corner": [40, 0, 0], "length": 10, "width": 10, "height": 10, "body_name": "Extra", "name": "Extra"}));
        run(&mut s, "component.create", json!({"name": "Arm"}));
        let joint = run(&mut s, "joint.as_built", json!({"type": "revolute", "a": 0, "b": "Arm", "name": "Hinge"}))["joint"].as_u64().unwrap();
        let chain = run(&mut s, "timeline.group", json!({"name": "Chain", "features": ["Addon"], "joints": [joint]}))["group"].as_u64().unwrap();
        let details = run(&mut s, "timeline.group", json!({"name": "Details", "features": ["Extra"], "parent": chain}))["group"].as_u64().unwrap();
        let _ = details;

        let table = run(&mut s, "config.configure", json!({"folders": ["Chain"]}));
        assert_eq!(table["columns"], json!(["suppress_folder:Chain"]));
        assert_eq!(table["targets"][0]["label"], "Suppress Folder: Chain");
        assert_eq!(table["rows"][0]["values"], json!({"suppress_folder:Chain": "false"}));

        // Partially suppressing features inside the configured folder leaves a mixed state
        // that is reported alongside unconfigured Base; suppressing the entire folder captures it.
        let base_id = s.doc.find_feature("Base").unwrap().id;
        let addon_id = s.doc.find_feature("Addon").unwrap().id;
        let extra_id = s.doc.find_feature("Extra").unwrap().id;
        run(&mut s, "timeline.suppress", json!({"feature": addon_id, "suppressed": true}));
        assert!(!s.doc.configuration_matches());
        run(&mut s, "timeline.suppress", json!({"feature": base_id, "suppressed": true}));
        let updated = run(&mut s, "config.update_from_design", json!({"row": "Default"}));
        assert_eq!(updated["not_captured"], json!(["suppress:Base", "suppress:Addon"]));
        run(&mut s, "timeline.suppress", json!({"feature": extra_id, "suppressed": true}));
        run(&mut s, "joint.edit", json!({"joint": joint, "suppressed": true}));
        run(&mut s, "timeline.suppress", json!({"feature": base_id, "suppressed": false}));
        let updated = run(&mut s, "config.update_from_design", json!({"row": "Default"}));
        assert_eq!(updated["not_captured"], json!(["suppress:Base"]));
        run(&mut s, "timeline.suppress", json!({"feature": addon_id, "suppressed": false}));
        run(&mut s, "timeline.suppress", json!({"feature": extra_id, "suppressed": false}));
        run(&mut s, "joint.edit", json!({"joint": joint, "suppressed": false}));
        run(&mut s, "config.update_from_design", json!({"row": "Default"}));
        assert!(s.doc.configuration_matches());

        // Switching rows toggles every nested feature and joint together.
        run(&mut s, "config.row", json!({"name": "NoChain", "values": {"Chain": true}}));
        run(&mut s, "config.activate", json!({"row": "NoChain"}));
        assert!(s.doc.feature(addon_id).unwrap().suppressed);
        assert!(s.doc.feature(extra_id).unwrap().suppressed);
        assert!(s.doc.assembly.joints.iter().find(|j| j.id == joint).unwrap().suppressed);
        run(&mut s, "config.activate", json!({"row": "Default"}));
        assert!(!s.doc.feature(addon_id).unwrap().suppressed);
        assert!(!s.doc.feature(extra_id).unwrap().suppressed);
        assert!(!s.doc.assembly.joints.iter().find(|j| j.id == joint).unwrap().suppressed);

        // Duplicate folder names require numeric id and key by id.
        let dup = run(&mut s, "timeline.group", json!({"name": "Chain"}))["group"].as_u64().unwrap();
        let err = s.execute("config.column", &json!({"folder": "Chain"})).unwrap_err().to_string();
        assert!(err.contains("several timeline folders are named `Chain`"), "{err}");
        let table = run(&mut s, "config.column", json!({"folder": dup}));
        assert_eq!(table["columns"], json!([format!("suppress_folder:{chain}"), format!("suppress_folder:{dup}")]));
    }

    #[test]
    fn suppress_folder_refuses_new_joint_conflicts_but_allows_existing_conflicts() {
        use solidcraft_doc::joints::{Joint, JointExprs, JointKind, JointOrigin, Snap};
        let make_joint = |id: u64, name: &str, a_occ: u64, b_occ: u64, b_origin: [f64; 3], suppressed: bool| Joint {
            id,
            name: name.into(),
            kind: JointKind::Rigid,
            a: JointOrigin::new(a_occ, Snap::Frame { origin: [0.0, 0.0, 0.0].into(), z: [0.0, 0.0, 1.0].into(), x: None }),
            b: JointOrigin::new(b_occ, Snap::Frame { origin: b_origin.into(), z: [0.0, 0.0, 1.0].into(), x: None }),
            values: Vec::new(),
            limits: Vec::new(),
            flip: false,
            offset: 0.0,
            offset_xy: [0.0, 0.0],
            angle: 0.0,
            suppressed,
            exprs: JointExprs::default(),
            captured: None,
            base_values: None,
            base_exprs: Vec::new(),
            starts_at: None,
            constraint: None,
            center_faces: false,
            dynamics: Vec::new(),
            reverse: false,
        };

        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "name": "ExtraBox"}));
        let occ_arm = run(&mut s, "component.create", json!({"name": "Arm"}))["occurrence"].as_u64().unwrap();
        run(&mut s, "joint.as_built", json!({"type": "rigid", "a": 0, "b": "Arm", "name": "OkJoint"}));

        let conflict_id = s.doc_mut().allocate_id().unwrap();
        let existing_id = s.doc_mut().allocate_id().unwrap();
        {
            let doc = s.doc_mut();
            // Suppressed by default; unsuppressing it conflicts rigidly with OkJoint.
            doc.assembly.joints.push(make_joint(conflict_id, "ConflictJoint", 0, occ_arm, [25.0, 0.0, 0.0], true));
            // Already broken in the baseline design (outside any folder).
            doc.assembly.joints.push(make_joint(existing_id, "ExistingBroken", 999_999, occ_arm, [0.0, 0.0, 0.0], false));
        }
        s.refresh();

        let broken = run(&mut s, "timeline.group", json!({"name": "Broken", "joints": [conflict_id]}))["group"].as_u64().unwrap();
        let extra = run(&mut s, "timeline.group", json!({"name": "Extra", "features": ["ExtraBox"]}))["group"].as_u64().unwrap();
        run(&mut s, "config.configure", json!({"folders": [broken, extra]}));
        run(&mut s, "config.row", json!({"name": "EnableConflict", "values": {"Broken": false}}));
        run(&mut s, "config.row", json!({"name": "ToggleExtra", "values": {"Extra": true}}));

        let err = s.execute("config.activate", &json!({"row": "EnableConflict", "refuse_failures": true})).unwrap_err().to_string();
        assert!(err.contains("would break assembly joints"), "{err}");
        assert!(err.contains("ConflictJoint"), "{err}");
        assert_eq!(s.doc.configs.active.as_deref(), Some("Default"));

        // Existing baseline joint errors do not block switching another folder's row.
        run(&mut s, "config.activate", json!({"row": "ToggleExtra"}));
        assert!(s.doc.find_feature("ExtraBox").unwrap().suppressed);

        // A switch nothing asks to refuse opens the row that breaks a joint, so it can be fixed
        // there (#28994): the joint is the row's failure.
        let reply = run(&mut s, "config.activate", json!({"row": "EnableConflict"}));
        assert_eq!(s.doc.configs.active.as_deref(), Some("EnableConflict"));
        let row = reply["rows"].as_array().unwrap().iter().find(|r| r["name"] == "EnableConflict").cloned().unwrap();
        assert!(row["failures"].as_array().is_some_and(|f| f.iter().any(|m| m.as_str().is_some_and(|m| m.contains("ConflictJoint")))), "{row}");
    }

    #[test]
    fn suppress_folder_cleans_up_on_ungroup_delete_and_script_omits() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "B1"}));
        run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "name": "B2"}));
        let f1 = run(&mut s, "timeline.group", json!({"name": "F1", "features": ["B1"]}))["group"].as_u64().unwrap();
        let f2 = super::ObjectId::from_json(&run(&mut s, "timeline.group", json!({"name": "F2", "features": ["B2"]}))["group"]).unwrap();
        run(&mut s, "config.configure", json!({"folders": [f1, f2]}));
        run(&mut s, "config.row", json!({"name": "R2", "values": {"F1": true, "F2": false}}));

        let script = run(&mut s, "timeline.export_script", json!({}));
        let omitted: Vec<&str> = script["omitted"].as_array().unwrap().iter().filter_map(|v| v.as_str()).collect();
        assert!(omitted.iter().any(|item| item.contains("folder")), "{omitted:?}");

        run(&mut s, "timeline.ungroup", json!({"group": f1}));
        assert_eq!(s.doc.configs.columns, vec![super::Column::SuppressFolder(f2)]);
        assert!(s.doc.configs.rows.iter().all(|r| r.cells.len() == 1));

        run(&mut s, "timeline.delete", json!({"groups": [f2]}));
        assert!(s.doc.configs.columns.is_empty());
        assert!(s.doc.configs.rows.iter().all(|r| r.cells.is_empty()));
    }

    #[test]
    fn suppress_folder_not_captured_reports_mixed_folder_members_and_respects_overrides() {
        let mut s = Session::default();
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "name": "Addon"}));
        run(&mut s, "solid.box", json!({"corner": [20, 0, 0], "length": 10, "width": 10, "height": 10, "name": "Extra"}));
        let group = run(&mut s, "timeline.group", json!({"name": "Bundle", "features": ["Addon", "Extra"]}))["group"].as_u64().unwrap();
        run(&mut s, "config.configure", json!({"folders": [group]}));

        // Suppressing only Addon creates a mixed state that the `false` folder cell cannot reproduce.
        run(&mut s, "timeline.suppress", json!({"feature": "Addon", "suppressed": true}));
        let res = run(&mut s, "config.update_from_design", json!({}));
        assert_eq!(res["not_captured"], json!(["suppress:Addon"]));

        // Uniform suppressed state omits both members.
        run(&mut s, "timeline.suppress", json!({"feature": "Extra", "suppressed": true}));
        let res = run(&mut s, "config.update_from_design", json!({}));
        assert_eq!(res["not_captured"], json!([]));

        // Unsuppressing Addon leaves Extra suppressed, so Extra cannot be reproduced by `false`.
        run(&mut s, "timeline.suppress", json!({"feature": "Addon", "suppressed": false}));
        let res = run(&mut s, "config.update_from_design", json!({}));
        assert_eq!(res["not_captured"], json!(["suppress:Extra"]));

        // Adding a trailing Suppress(Extra) override captures Extra alongside the folder column.
        run(&mut s, "config.column", json!({"feature": "Extra"}));
        let res = run(&mut s, "config.update_from_design", json!({}));
        assert_eq!(res["not_captured"], json!([]));
    }
    /// A text with spaces at its ends, or quotes of its own, is put in a row so that applying the
    /// row gives back that text: the table matches the design it was taken from, and switching
    /// away and back returns the same text.
    #[test]
    fn a_text_taken_into_a_row_comes_back_unchanged() {
        let mut s = Session::default();
        run(&mut s, "parameters.add", json!({"name": "k", "expression": "4", "unit": ""}));
        for (name, typed) in [("padded", "'  padded  '"), ("quoted", "'''quoted'''"), ("looks_built", "'''A'' + k'")] {
            run(&mut s, "parameters.add", json!({"name": name, "expression": typed, "unit": "text"}));
        }
        let before = s.doc.text_params.clone();
        let table = run(&mut s, "config.configure", json!({"params": ["padded", "quoted", "looks_built"]}));
        assert_eq!(table["matches"], true, "{table}");
        run(&mut s, "config.row", json!({"name": "Other", "values": {"padded": "x", "quoted": "y", "looks_built": "z"}}));
        run(&mut s, "config.activate", json!({"row": "Other"}));
        let back = run(&mut s, "config.activate", json!({"row": "Default"}));
        assert_eq!(s.doc.text_params, before);
        assert_eq!(back["matches"], true, "{back}");
    }
}
