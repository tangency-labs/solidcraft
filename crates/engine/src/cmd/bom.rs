//! Part properties and the bill of materials. `component.metadata` and
//! `component.metadata.set` read and change a component definition's part number, description,
//! revision and free properties (shared by every occurrence, saved with the component; the keys
//! and their checks are `solidcraft_doc::metadata`'s `KEYS` and `PART_ONLY`, the rows a component
//! takes); `occurrence.bom_type` lets one occurrence count as another bill of materials type.
//!
//! `assembly.bom` presents the rows of a bill of materials view of the design, or of one
//! component, as JSON, optionally written to a CSV or JSON file. `assembly.bom.renumber` and
//! `assembly.bom.item.set` number a view, which saves its item numbers; [`record_item_numbers`]
//! saves a numbered view's new rows' numbers after each change. The rows and every rule behind
//! them (bill of materials types, folding, materials, mass, item numbers) are
//! `solidcraft_doc::bom`'s.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};
use solidcraft_doc::bom::{self, Bom, Group, ItemNumbers, MAX_ITEM, Mass, Numbering, Order, Quantity, Request, Row, Tree, Uncounted, View};
use solidcraft_doc::metadata::{
    BOM_KEYS, BOM_QUANTITY, DESCRIPTION, FINISH, MATERIAL, MAX_KEYS, Owner, PART_NUMBER, PART_ONLY, REVISION, check_text, key_list,
};
use solidcraft_doc::{BomType, ComponentNameSplit};

use super::CommandSpec;
use crate::params::{bad, str_};
use crate::schema::bom::{
    BomParams, ComponentMetadataParams, ComponentMetadataResult, ComponentMetadataSetParams, ComponentMetadataSetResult, OccurrenceBomTypeParams,
    OccurrenceBomTypeResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const BOM_CONTRACT: TypedContract<BomParams> = TypedContract::new();
const OCCURRENCE_BOM_TYPE_CONTRACT: TypedContract<OccurrenceBomTypeParams> = TypedContract::new();
const METADATA_CONTRACT: TypedContract<ComponentMetadataParams> = TypedContract::new();
const METADATA_SET_CONTRACT: TypedContract<ComponentMetadataSetParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[
    CommandSpec::new("component.metadata", "Part Properties", crate::checked!("component.metadata", read))
        .icon("settings")
        .noundo()
        .read_only()
        .doc_only()
        .contract(&METADATA_CONTRACT)
        .output(output_schema_for::<ComponentMetadataResult>)
        .params(
            "component: id or name (0 or \"root\": the design's own properties) → component, name, part_number, description, revision, \
         material (its static material or null), finish (or null), bom_type, bom_quantity (or null) and virtual (components only), metadata (as saved, other tools' keys too), \
         properties: {name: text} (authored values), name_split?: the component's rule for drawing properties",
        ),
    CommandSpec::new("component.metadata.set", "Change Part Properties", crate::checked!("component.metadata.set", set))
        .icon("settings")
        .doc_only()
        .contract(&METADATA_SET_CONTRACT)
        .output(output_schema_for::<ComponentMetadataSetResult>)
        .params(
            "component: id or name (not the root: use document.metadata.set, which takes material and finish too); part_number?, description?, revision?: text (empty or null \
         removes); part_number_expression?: a text expression the part number follows as parameters change, as a sketch text's words \
         (\"'STRIP-' + number(k, 0)\", or a text parameter's name; empty or null removes it and keeps the part number; a part_number \
         given as text ends it); finish?: text, the part's finish, free (\"powder coat, RAL 9005, matt\", \"zinc plate, clear\", \"#4 brushed\"; empty or null removes it); bom_type?: normal|phantom|reference|purchased|inseparable (empty or null: normal); material?: text, a static \
         material: what its bill of materials rows say it is made of, in place of its bodies' materials (it doesn't change the \
         mass; empty or null clears it); bom_quantity?: an expression, what one placement means in a bill of materials: a \
         number of pieces (\"4\") or a length (\"2.5 m\", \"2 * span + 50 mm\"), evaluated with the design's parameters, above \
         0 (empty or null removes it: one piece); virtual?: true|false (a component with no geometry, such as grease or a \
         label: it can't be the active component or hold bodies, sketches or components); values?: {key: value} (SolidCraft's \
         keys, as document.metadata's properties lists them (material and finish too), bom_type, bom_quantity, virtual, or a reverse-DNS key \
         holding an object); properties?: {name: text, …} (free properties; empty or null removes); name_split?: {separator, left_property, right_property} \
         derives missing drawing properties from the current name, split at the first literal separator (null removes the rule). All or nothing, one undo step \
         → component, metadata, properties, name_split?, changed: [keys]",
        ),
    CommandSpec::new("occurrence.bom_type", "Bill of Materials Type", crate::checked!("occurrence.bom_type", occurrence_type))
        .icon("bom")
        .doc_only()
        .contract(&OCCURRENCE_BOM_TYPE_CONTRACT)
        .output(output_schema_for::<OccurrenceBomTypeResult>)
        .params(
        "occurrence: id or name; path?: [occurrence ids] (checked when given); bom_type: normal|phantom|reference|purchased|inseparable \
         (this occurrence counts as that type in every bill of materials, in place of its component's; an occurrence inside a \
         subassembly belongs to its definition, so the type holds wherever the subassembly is placed) | same_as_component or null \
         (as its component again). One undo step → occurrence, bom_type (its own, or same_as_component), effective (the type it \
         counts as), changed",
    ),
    CommandSpec::new("assembly.bom", "Bill of Materials", crate::checked!("assembly.bom", bom))
        .at("SOLID", "INSPECT")
        .icon("bom")
        .noundo()
        .contract(&BOM_CONTRACT)
        .output(output_schema_for::<crate::schema::bom::Bom>)
        .params(
        "component?: id or name (default the design); levels?: flat (default: every part at any depth, counted through its \
         subassemblies) | top (the component's direct children, subassemblies as one row each) | all (as top, each subassembly's \
         own rows listed after it, to any depth: items 1.1, 1.1.1, as in the CSV); show_purchased_contents?: true (in all, a \
         purchased part's contents listed under it too); show_suppressed_parts?: true (a part a configuration switches off, with \
         no bodies and a suppressed feature of its own, or a suppressed linked design with all its parts, listed as placed; by \
         default it counts nowhere); group_by?: [\"part_number\"] \
         (default; components without a part number get a row per definition) | [\"definition\"]; group_children?: true (a component \
         with a part number is one row, the parts placed inside it listed under it as children: [{item, part_number, description, \
         revision, each, count, definition, material, mass_g?}], not as rows of their own); mass?: true (measures each part: \
         mass_g, what one of the row's parts weighs in grams with what is placed inside it, except what the list shows as rows of \
         their own beside it (in parts only a part's contents are rows of their own, but not a folded part's or a purchased one's, \
         and of an inseparable one's only its purchased parts are), so the rows add up to the assembly; a reference placement \
         adds nothing; null when nothing in it has a body, a body can't be measured or the row's definitions differ); welds?: true (the design's or the component's welds too, \
         the part rows unchanged: welds: {rows, types (as weld.export gives them with report table), parts_mass_g, weld_mass_g, \
         total_mass_g, in_parts (the numbers of welds that are bodies now, weighed with the parts), without_mass (the numbers of \
         those in no mass), linked? (the welds of each linked design, read from its own file: {design, quantity, rows, types, \
         weld_mass_g (of one), in_parts, without_mass}, in weld_mass_g and total_mass_g quantity times), linked_unread? (the linked \
         designs whose welds could not be read, and why)}; with a .csv path they go in a second file, <name>-welds.csv → welds_path); path?: write \
         a .csv (columns item, part_number, description, revision, count, definition, material, quantity, finish, and mass_g with mass) or .json file (children as \
         items 1.1, 1.2…); format?: csv|json (default from the path). Each placement counts as \
         its occurrence's bom_type, else its component's: phantom has no row (what it holds counts here; its own bodies, \
         if it has any, are a row of their own), reference counts nowhere, purchased and inseparable are one row (in flat, an inseparable one's purchased parts are listed too, under it with group_children and a part number); placements \
         of one component that count as different types are different rows → rows: [{item, part_number, description, revision, \
         bom_type, count, definition, finish (the part's finish property, else a free property named finish), material (the physical materials of the definitions' own bodies, \"; \" between them; a \
         row that weighs what is placed inside it shows the one material all of that shares, else \"\"), mass_g?, quantity? \
         (when its definitions have a bom_quantity: what its placements add up to, a number with quantity_unit pieces or mm, a \
         placement without one counting 1 piece; null with quantity_unknown mixed (pieces and a length) or invalid (a quantity \
         that no longer evaluates)), components, \
         properties, children?, static? ([\"material\"]: a value typed in for the component, shown in place of the worked-out \
         one)}] sorted by part number, total_occurrences (children included), total_mass_g (with mass: \
         what the assembly weighs, measured from the design rather than added up from rows; null when unknown), numbered \
         (the view's item numbers are saved: assembly.bom.renumber), warnings? (older links whose suppressed parts may be \
         counted until Update Links reads them; with mass, the first few bodies weighed at the default density, as \
         no usable material is assigned to them and no mass is given). In a numbered view each level is listed by item number \
         and a row says provisional (its number not saved yet: a row added since shows the next number at its level, saved \
         by the next change), locked and duplicate when true",
        ),
    CommandSpec::new("assembly.bom.renumber", "Renumber Items", renumber).icon("bom").params(
        "component?, levels?, group_by?, group_children?, show_purchased_contents?, show_suppressed_parts?: the view, as assembly.bom takes them; \
         start?: 1; step?: 1 (whole numbers, 1 to 999999); order?: list (default: by part number, as an unnumbered view \
         lists) | item (in item-number order, closing the gaps). Numbers every row from start by step, each level on its \
         own (in all levels, within its parent); locked rows keep their numbers and the others skip them; rows that are \
         gone are forgotten. Saves the view's numbers, with these list options: after it, a row added takes the highest \
         number at its level + 1 and a row removed leaves a gap until the next renumber. One undo step → the view as \
         assembly.bom gives it",
    ),
    CommandSpec::new("assembly.bom.item.set", "Change Item Number", item_set).icon("bom").params(
        "component?, levels?, group_by?, group_children?, show_purchased_contents?, show_suppressed_parts?: the view, as assembly.bom takes them; \
         row: the row's item as the view shows it now (\"3\", or \"1.2\" under row 1); item?: 1 to 999999 (a number \
         another row has is allowed: both are marked duplicate); locked?: true|false (a renumber keeps a locked number). \
         A view not numbered yet is numbered first, every row keeping the number it shows. One undo step → the view as \
         assembly.bom gives it, with duplicates: [item numbers used twice at the row's level]",
    ),
];

/// Longest free property name, in bytes.
const MAX_PROPERTY_NAME_BYTES: usize = 128;

fn key(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::Number(n)) => Some(n.to_string()),
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

fn component_id(s: &Session, p: &Value, cmd: &str) -> Result<u64> {
    let k = key(p.get("component")).ok_or_else(|| bad(cmd, "`component` must be a component id or name"))?;
    s.doc.resolve_component(&k).map_err(|error| bad(cmd, error.to_string()))?.ok_or_else(|| bad(cmd, format!("no component `{k}`")))
}

fn read(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.metadata";
    let id = component_id(s, p, cmd)?;
    // The root is the design: its own properties, and no free ones.
    let (name, m, properties, name_split) = if id == 0 {
        (&s.doc.name, &s.doc.metadata, BTreeMap::new(), None)
    } else {
        let c = s.doc.components.iter().find(|c| c.id == id).ok_or_else(|| bad(cmd, format!("no component `{id}`")))?;
        (&c.name, &c.metadata, c.properties.clone(), c.name_split.clone())
    };
    let text = |k: &str| m.text(k).map(str::to_string);
    // A bill of materials type, quantity and virtual flag are a component's; the design has none.
    // A material and a finish are a design's too: a single part has no component to hold them.
    let part = id != 0;
    let reply = ComponentMetadataResult {
        component: id,
        name: name.clone(),
        part_number: text(PART_NUMBER),
        description: text(DESCRIPTION),
        revision: text(REVISION),
        bom_type: part.then(|| m.bom_type().as_str().to_string()),
        material: Some(m.material().map(str::to_string)),
        finish: Some(m.finish().map(str::to_string)),
        bom_quantity: part.then(|| m.bom_quantity().map(str::to_string)),
        r#virtual: part.then(|| m.is_virtual()),
        metadata: m.0.clone(),
        properties,
        name_split,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

fn check_property_name(name: &str, cmd: &str) -> Result<()> {
    if name.trim().is_empty() || name.len() > MAX_PROPERTY_NAME_BYTES || name.chars().any(char::is_control) {
        let shown: String = name.chars().take(64).collect();
        return Err(bad(cmd, format!("property name `{shown}` must be 1…{MAX_PROPERTY_NAME_BYTES} bytes of text without control characters")));
    }
    Ok(())
}

/// A free property as it may be saved (`None`: remove it), or why not.
fn property(name: &str, value: &Value, cmd: &str) -> Result<Option<String>> {
    check_property_name(name, cmd)?;
    let shown: String = name.chars().take(64).collect();
    let text = match value {
        Value::Null => return Ok(None),
        Value::String(t) if t.is_empty() => return Ok(None),
        Value::String(t) => t.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => return Err(bad(cmd, format!("property `{shown}` takes text"))),
    };
    // The same text rule as SolidCraft's keys.
    check_text(&format!("property `{shown}`"), &text).map_err(|e| bad(cmd, e.to_string()))?;
    Ok(Some(text))
}

fn read_name_split(value: &Value, cmd: &str) -> Result<Option<ComponentNameSplit>> {
    let rule: Option<ComponentNameSplit> = serde_json::from_value(value.clone()).map_err(|e| bad(cmd, format!("`name_split`: {e}")))?;
    if let Some(rule) = &rule {
        if rule.separator.is_empty() || rule.separator.len() > MAX_PROPERTY_NAME_BYTES || rule.separator.chars().any(char::is_control) {
            return Err(bad(cmd, format!("`name_split.separator` must be 1…{MAX_PROPERTY_NAME_BYTES} bytes of text without control characters")));
        }
        check_property_name(&rule.left_property, cmd)?;
        check_property_name(&rule.right_property, cmd)?;
        if rule.left_property == rule.right_property {
            return Err(bad(cmd, "`name_split` must use two distinct property names"));
        }
    }
    Ok(rule)
}

/// `component.metadata.set`: changes a component's part properties and free properties, all or
/// nothing, and replies with what changed. The root is refused here: the design's own properties
/// are `document.metadata.set`'s.
fn set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "component.metadata.set";
    let id = component_id(s, p, cmd)?;
    if id == 0 {
        return Err(bad(cmd, "the root is the design: its properties are document.metadata.set's"));
    }
    // Its part properties are the linked design's, which Update Links writes again.
    if let Some(why) = super::component_link::kept_component_refusal(s, id) {
        return Err(bad(cmd, why));
    }
    let c = s.doc.components.iter().find(|c| c.id == id).ok_or_else(|| bad(cmd, format!("no component `{id}`")))?;
    let (mut metadata, mut properties) = (c.metadata.clone(), c.properties.clone());
    let name_split = p.get("name_split").map(|v| read_name_split(v, cmd)).transpose()?.unwrap_or_else(|| c.name_split.clone());
    let mut entries: Vec<(String, Value)> = Vec::new();
    match p.get("values") {
        None => {}
        Some(Value::Object(v)) if v.len() <= MAX_KEYS => entries.extend(v.iter().map(|(k, v)| (k.clone(), v.clone()))),
        Some(Value::Object(_)) => return Err(bad(cmd, format!("`values` can hold at most {MAX_KEYS} keys"))),
        Some(_) => return Err(bad(cmd, "`values` must be an object: {key: value, …}")),
    }
    for k in BOM_KEYS.iter().chain([&MATERIAL, &FINISH, &solidcraft_doc::metadata::PART_NUMBER_EXPRESSION]).chain(PART_ONLY.iter()) {
        if let Some(v) = p.get(*k) {
            entries.push((k.to_string(), v.clone()));
        }
    }
    let props: Vec<(&String, &Value)> = match p.get("properties") {
        None => Vec::new(),
        Some(Value::Object(v)) if v.len() <= MAX_KEYS => v.iter().collect(),
        Some(Value::Object(_)) => return Err(bad(cmd, format!("`properties` can hold at most {MAX_KEYS} names"))),
        Some(_) => return Err(bad(cmd, "`properties` must be an object: {name: text, …}")),
    };
    if entries.is_empty() && props.is_empty() && p.get("name_split").is_none() {
        return Err(bad(
            cmd,
            format!(
                "give {}, {MATERIAL}, {FINISH}, {}, values or properties ({})",
                BOM_KEYS.join(", "),
                PART_ONLY.join(", "),
                key_list(Owner::Component)
            ),
        ));
    }
    let mut changed: Vec<String> = Vec::new();
    if name_split != c.name_split {
        changed.push("name_split".to_string());
    }
    for (k, v) in entries {
        if metadata.set(Owner::Component, &k, v).map_err(|e| bad(cmd, e.to_string()))? && !changed.contains(&k) {
            changed.push(k);
        }
    }
    super::metadata::built_part_number(cmd, &s.doc, Owner::Component, &mut metadata, &mut changed)?;
    if changed.iter().any(|k| k == BOM_QUANTITY)
        && let Some(text) = metadata.bom_quantity()
    {
        crate::cmd::features::typed(text).and_then(|()| bom::amount(&s.doc, text)).map_err(|e| bad(cmd, format!("`{BOM_QUANTITY}`: {e}")))?;
    }
    // What a virtual component may not hold is `Session::execute`'s check, for every command.
    if metadata.is_virtual() && s.active_component == id {
        return Err(bad(cmd, "the active component can't be virtual: activate another one first"));
    }
    for (name, value) in props {
        let was = properties.get(name).cloned();
        match property(name, value, cmd)? {
            Some(text) => {
                properties.insert(name.clone(), text);
            }
            None => {
                properties.remove(name);
            }
        }
        if properties.get(name) != was.as_ref() {
            changed.push(format!("properties.{name}"));
        }
    }
    if properties.len() > MAX_KEYS {
        return Err(bad(cmd, format!("a component holds at most {MAX_KEYS} properties")));
    }
    // Only a real change touches the design (an undo step, unsaved changes).
    if !changed.is_empty()
        && let Some(c) = s.doc_mut().components.iter_mut().find(|c| c.id == id)
    {
        c.metadata = metadata;
        c.properties = properties;
        c.name_split = name_split;
    }
    let c = s.doc.components.iter().find(|c| c.id == id).ok_or_else(|| bad(cmd, format!("no component `{id}`")))?;
    let reply = ComponentMetadataSetResult {
        component: id,
        metadata: c.metadata.0.clone(),
        properties: c.properties.clone(),
        name_split: c.name_split.clone(),
        changed,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| bad(cmd, e.to_string()))
}

/// The word that clears an occurrence's own bill of materials type.
pub(crate) const SAME_AS_COMPONENT: &str = "same_as_component";

/// `occurrence.bom_type`'s `bom_type`: a type, or `None` for the component's (`same_as_component`
/// or null); the handler's message for anything else, or for none given.
pub(crate) fn occurrence_bom_type(v: Option<&Value>) -> std::result::Result<Option<BomType>, String> {
    let words = || format!("{}, or {SAME_AS_COMPONENT}", BomType::ALL.map(BomType::as_str).join(", "));
    match v {
        Some(Value::Null) => Ok(None),
        Some(Value::String(w)) if w == SAME_AS_COMPONENT => Ok(None),
        Some(Value::String(w)) => BomType::parse(w).map(Some).ok_or_else(|| format!("`bom_type` is one of {}", words())),
        _ => Err(format!("give `bom_type`: {}", words())),
    }
}

fn occurrence_type(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "occurrence.bom_type";
    let id = super::component::occurrence(s, p, cmd)?;
    if p.get("path").is_some() {
        super::component::occurrence_path(s, p, id, cmd)?;
    }
    let want = occurrence_bom_type(p.get("bom_type")).map_err(|e| bad(cmd, e))?;
    let changed = s.doc.occurrences.iter().find(|o| o.id == id).ok_or_else(|| bad(cmd, "no occurrence"))?.bom_type != want;
    // Only a real change touches the design (an undo step, unsaved changes).
    if changed && let Some(o) = s.doc_mut().occurrences.iter_mut().find(|o| o.id == id) {
        o.bom_type = want;
    }
    let effective = s.doc.occurrences.iter().zip(s.doc.occurrence_bom_types()).find(|(o, _)| o.id == id).map(|(_, t)| t).unwrap_or_default();
    let reply = OccurrenceBomTypeResult {
        occurrence: id,
        bom_type: want.map_or(SAME_AS_COMPONENT, BomType::as_str).to_string(),
        effective: effective.as_str().to_string(),
        changed,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| EngineError::Other(e.to_string()))
}

/// What `assembly.bom`'s parameters ask for: the design's bill of materials unless `component`
/// names one.
fn request(s: &Session, p: &Value, cmd: &str) -> Result<Request> {
    let source = if p.get("component").is_some_and(|v| !v.is_null()) { component_id(s, p, cmd)? } else { 0 };
    let views = || format!("`levels` is {}", View::ALL.map(View::as_str).join(" or "));
    let view = match p.get("levels") {
        None | Some(Value::Null) => View::default(),
        Some(Value::String(l)) => View::parse(l).ok_or_else(|| bad(cmd, views()))?,
        Some(_) => return Err(bad(cmd, views())),
    };
    let group_by = || bad(cmd, "`group_by` is [\"part_number\"] or [\"definition\"]");
    let group = match p.get("group_by") {
        None | Some(Value::Null) => Group::default(),
        Some(Value::String(g)) => group_key(g, cmd)?,
        Some(Value::Array(a)) => match a.as_slice() {
            [Value::String(g)] => group_key(g, cmd)?,
            _ => return Err(group_by()),
        },
        Some(_) => return Err(group_by()),
    };
    let flag = |k: &str| match p.get(k) {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(b)) => Ok(*b),
        Some(_) => Err(bad(cmd, format!("`{k}` is true or false"))),
    };
    Ok(Request {
        source,
        view,
        group,
        fold: flag("group_children")?,
        mass: flag("mass")?,
        purchased_contents: flag("show_purchased_contents")?,
        suppressed_parts: flag("show_suppressed_parts")?,
    })
}

fn group_key(g: &str, cmd: &str) -> Result<Group> {
    Group::parse(g).ok_or_else(|| bad(cmd, format!("can't group by `{g}` (part_number or definition)")))
}

/// A mass as `assembly.bom` gives it: grams, or null when it isn't known.
fn grams(mass: Mass) -> Value {
    match mass {
        Mass::Grams(grams) => json!(grams),
        Mass::NotAsked | Mass::Unknown(_) => Value::Null,
    }
}

/// The rows as `assembly.bom` gives them. In all levels they come one after another, each followed
/// by the rows under it (items 1, 1.1, 1.1.1), as the CSV lists them: nested, 64 levels would be
/// two containers a level, deeper than JSON readers take (serde_json stops at 128). Otherwise a
/// row's children (a folded part's contents, one level) are listed in it.
fn rows_json(list: &Bom, view: View, mass: bool) -> Vec<Value> {
    if view == View::AllLevels {
        list.rows_deep().iter().map(|(item, row)| row_json(row, item, mass, list.numbered, false)).collect()
    } else {
        list.rows.iter().map(|row| row_json(row, &[row.item], mass, list.numbered, true)).collect()
    }
}

/// One row, `item` its item numbers from the top (`[2, 1]` reads 2.1), with its children in it when
/// `nested`. A row listed under another reads its item as "2.1" and gives `each`, and leaves out
/// its components and properties (the output #1888 set). Its numbering flags are given when true;
/// provisional only in a `numbered` view (in one never numbered every number is).
fn row_json(row: &Row, item: &[u32], mass: bool, numbered: bool, nested: bool) -> Value {
    let mut v = json!({"part_number": row.part_number, "description": row.description, "revision": row.revision,
        "bom_type": row.bom_type.as_str(), "count": row.count, "definition": row.names.join("; "), "material": row.materials.join("; "),
        "finish": row.finish});
    if item.len() <= 1 {
        v["item"] = json!(row.item);
        v["components"] = json!(row.components);
        v["properties"] = json!(row.properties);
    } else {
        v["item"] = json!(bom::item_text(item));
        v["each"] = json!(row.each);
    }
    if mass {
        v["mass_g"] = grams(row.mass);
    }
    match row.quantity {
        Quantity::Count => {}
        Quantity::Pieces(n) => (v["quantity"], v["quantity_unit"]) = (json!(n), json!("pieces")),
        Quantity::Length(mm) => (v["quantity"], v["quantity_unit"]) = (json!(mm), json!("mm")),
        Quantity::Unknown(why) => {
            v["quantity"] = Value::Null;
            v["quantity_unknown"] = json!(match why {
                Uncounted::Mixed => "mixed",
                Uncounted::Invalid => "invalid",
            });
        }
    }
    for (flag, on) in [("provisional", numbered && row.provisional), ("locked", row.locked), ("duplicate", row.duplicate)] {
        if on {
            v[flag] = json!(true);
        }
    }
    if !row.statics.is_empty() {
        v["static"] = json!(row.statics.iter().map(|s| s.key()).collect::<Vec<_>>());
    }
    if nested && !row.children.is_empty() {
        let mut under = item.to_vec();
        under.push(0);
        v["children"] = row
            .children
            .iter()
            .map(|c| {
                if let Some(last) = under.last_mut() {
                    *last = c.item;
                }
                row_json(c, &under, mass, numbered, true)
            })
            .collect();
    }
    v
}

/// The bill of materials as CSV: fixed columns, every field quoted, and a field a spreadsheet
/// would run as a formula written as text; each row followed by the rows listed under it. A column
/// added later goes at the end, so the others keep their places. With `mass`, `mass_g` ends each
/// row: the row's mass in grams in the text JSON writes, empty where JSON has null.
fn csv(list: &Bom, mass: bool) -> String {
    let quote = solidcraft_doc::csv::quoted;
    let mut out = ["item", "part_number", "description", "revision", "count", "definition", "material", "quantity", "finish"].map(quote).join(",");
    if mass {
        out.push(',');
        out.push_str(&quote("mass_g"));
    }
    out.push('\n');
    for (item, r) in list.rows_deep() {
        let (item, count, definition, material) = (bom::item_text(&item), r.count.to_string(), r.names.join("; "), r.materials.join("; "));
        let quantity = match r.quantity {
            Quantity::Pieces(n) => n.to_string(),
            Quantity::Length(mm) => format!("{mm} mm"),
            Quantity::Count | Quantity::Unknown(_) => String::new(),
        };
        let fields: [&str; 9] = [&item, &r.part_number, &r.description, &r.revision, &count, &definition, &material, &quantity, &r.finish];
        out.push_str(&fields.map(quote).join(","));
        if mass {
            // The text JSON writes for the same mass (`1290.0`, `1.29e-9`), so both files agree.
            let text = match grams(r.mass) {
                number @ Value::Number(_) => serde_json::to_string(&number).unwrap_or_default(),
                _ => String::new(),
            };
            out.push(',');
            out.push_str(&quote(&text));
        }
        out.push('\n');
    }
    out
}

/// How deep links inside linked designs are followed for their welds.
const DEEPEST_LINK: usize = 16;
/// How many linked designs' weld tables are kept, read again only once their file has changed.
const KEPT_TABLES: usize = 32;
static TABLES: std::sync::Mutex<Vec<(String, [String; 2])>> = std::sync::Mutex::new(Vec::new());

/// The welds of a linked design, as its own file has them.
struct LinkedWelds {
    /// Its component's name, behind those of the linked designs it is in.
    design: String,
    /// How many times it is placed.
    quantity: u64,
    /// Its weld table, as JSON and as CSV.
    table: Value,
    csv: String,
}

/// How many times component `component` is placed in component `source` (0: the design), without the copies at
/// rest past a pattern's count.
fn placed(doc: &solidcraft_doc::Document, source: u64, component: u64, deep: usize) -> u64 {
    if component == source {
        return 1;
    }
    // (deeper only in a design whose components hold each other)
    if deep > doc.components.len() {
        return 0;
    }
    let there = |o: &&solidcraft_doc::Occurrence| o.component == component && !doc.configs.resting_copies.contains(&o.id);
    doc.occurrences.iter().filter(there).map(|o| placed(doc, source, o.parent, deep + 1)).sum()
}

/// Adds to `found` the welds of the designs linked in component `source` of `s`, and of those linked in them; to `unread` the
/// designs that cannot be read, and why. `open`: the files being read.
fn linked_welds(s: &Session, source: u64, open: &mut Vec<std::path::PathBuf>, found: &mut Vec<LinkedWelds>, unread: &mut Vec<String>) {
    use super::design_link::{link_stat, resolve, same_file};
    // (a linked assembly's own components are read with its file)
    let trees = s.doc.links.values().filter_map(|link| link.tree.as_ref());
    let inside: std::collections::BTreeSet<u64> = trees.flat_map(|tree| tree.components.values().copied()).collect();
    for (&component, link) in s.doc.links.iter().filter(|(component, link)| link.is_design() && !inside.contains(*component)) {
        let quantity = placed(&s.doc, source, component, 0);
        if quantity == 0 {
            continue;
        }
        let design = s.doc.components.iter().find(|c| c.id == component).map(|c| c.name.clone()).unwrap_or_default();
        let file = resolve(s.path.as_deref(), &link.path);
        if open.len() >= DEEPEST_LINK || open.iter().any(|f| same_file(f, &file)) {
            unread.push(format!("{design}: it links back to a design it is in, or lies too deep"));
            continue;
        }
        let stamp = link_stat(&file, s.path.as_deref()).2;
        let built = (&link.configuration, &link.configuration_identity, &link.parameters);
        let key = stamp.map(|stamp| format!("{}|{stamp:?}|{built:?}", file.display()));
        let kept = key.as_ref().and_then(|key| TABLES.lock().ok()?.iter().find(|(of, _)| of == key).map(|(_, texts)| texts.clone()));
        if let Some([table, csv]) = kept {
            found.push(LinkedWelds { design, quantity, table: serde_json::from_str(&table).unwrap_or_default(), csv });
            continue;
        }
        let mut part = match super::component_link::opened_for_welds(s, link) {
            Ok(Some(part)) => part,
            Ok(None) => continue,
            Err(why) => {
                unread.push(format!("{design}: {why}"));
                continue;
            }
        };
        if !part.doc.welds.is_empty() {
            let read = super::weld_export::table_of(&mut part, 0).and_then(|table| Ok((table, super::weld_export::table_csv(&mut part, 0)?)));
            match read {
                Ok((table, csv)) => {
                    // (one that links others changes with their files as well)
                    if let Some(key) = key.filter(|_| part.doc.links.is_empty())
                        && let Ok(mut kept) = TABLES.lock()
                    {
                        if kept.len() >= KEPT_TABLES {
                            kept.remove(0);
                        }
                        kept.push((key, [table.to_string(), csv.clone()]));
                    }
                    found.push(LinkedWelds { design: design.clone(), quantity, table, csv });
                }
                Err(why) => unread.push(format!("{design}: {why}")),
            }
        }
        let (first, first_unread) = (found.len(), unread.len());
        open.push(file);
        linked_welds(&part, 0, open, found, unread);
        open.pop();
        for inner in found.iter_mut().skip(first) {
            inner.design = format!("{design} / {}", inner.design);
            inner.quantity *= quantity;
        }
        unread.iter_mut().skip(first_unread).for_each(|why| *why = format!("{design} / {why}"));
    }
}

/// The weld table `own` as CSV with the rows of `linked` under it, each with its design and how many times that is placed.
fn csv_with_linked(own: &str, linked: &[LinkedWelds]) -> String {
    let mut lines = own.lines();
    let mut out = format!("{},linked_design,quantity\n", lines.next().unwrap_or_default());
    lines.for_each(|line| out.push_str(&format!("{line},,1\n")));
    for part in linked {
        let of = format!("{},{}", solidcraft_doc::csv::quoted(&part.design), part.quantity);
        part.csv.lines().skip(1).for_each(|line| out.push_str(&format!("{line},{of}\n")));
    }
    out
}

/// The welds of component `source` (0: the design) as `assembly.bom` gives them with `welds`: the weld table, and what the
/// parts and the weld metal weigh, each on its own and together; and those of the designs linked in it.
fn welds_of(s: &mut Session, source: u64) -> Result<(Value, Vec<LinkedWelds>)> {
    let table = super::weld_export::table_of(s, source)?;
    let state = s.model.state();
    let parts = match Tree::new(&s.doc, &state).component(source) {
        Ok((Mass::Grams(grams), _)) => Some(grams),
        _ => None,
    };
    let weight = &table["weight"];
    let metal_of = |weight: &Value| weight["weld_metal_kg"].as_f64().map(|kg| kg * 1000.0);
    let (mut linked, mut unread) = (Vec::new(), Vec::new());
    linked_welds(s, source, &mut Vec::new(), &mut linked, &mut unread);
    let of_linked = linked.iter().filter_map(|part| Some(metal_of(&part.table["weight"])? * part.quantity as f64));
    let metal = metal_of(weight).into_iter().chain(of_linked).reduce(|a, b| a + b);
    let total = parts.map(|parts| parts + metal.unwrap_or(0.0));
    let mut welds = json!({"rows": table["welds"], "types": table["types"], "parts_mass_g": parts, "weld_mass_g": metal, "total_mass_g": total,
        "in_parts": weight["welds_in_parts"], "without_mass": weight["welds_without_mass"]});
    if !linked.is_empty() {
        let part = |part: &LinkedWelds| {
            let (table, weight) = (&part.table, &part.table["weight"]);
            json!({"design": part.design, "quantity": part.quantity, "rows": table["welds"], "types": table["types"],
                "weld_mass_g": metal_of(weight), "in_parts": weight["welds_in_parts"], "without_mass": weight["welds_without_mass"]})
        };
        welds["linked"] = linked.iter().map(part).collect();
    }
    if !unread.is_empty() {
        welds["linked_unread"] = json!(unread);
    }
    Ok((welds, linked))
}

fn bom(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "assembly.bom";
    let request = request(s, p, cmd)?;
    let state = s.model.state();
    let mut tree = Tree::new(&s.doc, &state);
    let list = bom::list(&mut tree, &request).map_err(|e| bad(cmd, e.to_string()))?;
    let unmade = if request.mass { super::drawing_check::no_material(&tree.at_default_density_in(request.source)) } else { None };
    let rows = rows_json(&list, request.view, request.mass);
    let (welds, linked) = match p.get("welds") {
        None | Some(Value::Null | Value::Bool(false)) => (None, Vec::new()),
        Some(Value::Bool(true)) => welds_of(s, request.source).map(|(welds, linked)| (Some(welds), linked))?,
        Some(_) => return Err(bad(cmd, "`welds` is true or false")),
    };
    let mut out = Map::new();
    out.insert("component".into(), json!(request.source));
    out.insert("levels".into(), json!(request.view.as_str()));
    out.insert("group_by".into(), json!([request.group.as_str()]));
    out.insert("group_children".into(), json!(request.fold));
    out.insert("show_purchased_contents".into(), json!(request.purchased_contents));
    out.insert("show_suppressed_parts".into(), json!(request.suppressed_parts));
    out.insert("mass".into(), json!(request.mass));
    let mut warnings = Vec::new();
    // A drawing prints no mass for a body without a material (#22084), so the list says what its number is worth (#44557).
    if let Some(why) = unmade {
        warnings.push(format!(
            "{why}: weighed at the default density, {} g/cm³. A new drawing prints no mass where a body has no material (material.assign).",
            solidcraft_doc::DEFAULT_DENSITY
        ));
    }
    if !request.suppressed_parts && s.doc.links.values().filter_map(|link| link.tree.as_ref()).any(|tree| tree.missing_suppressions()) {
        // Only warn for linked parts in this view. A list of another component may have none.
        let listed: std::collections::HashSet<_> = list.rows_deep().into_iter().flat_map(|(_, row)| row.components.iter().copied()).collect();
        for component in &s.doc.components {
            let Some(tree) = s.doc.links.get(&component.id).and_then(|link| link.tree.as_ref()) else { continue };
            if tree.missing_suppressions() && tree.components.values().any(|id| listed.contains(id)) {
                warnings.push(format!(
                    "Suppressed parts were not recorded for the linked design `{}`. This list may count them. Run Update Links to read the design again.",
                    component.name
                ));
            }
        }
    }
    if !warnings.is_empty() {
        out.insert("warnings".into(), json!(warnings));
    }
    if let Some(path) = str_(p, "path") {
        let format = match str_(p, "format").map(str::to_ascii_lowercase) {
            Some(f) => f,
            None if path.to_ascii_lowercase().ends_with(".json") => "json".into(),
            None if path.to_ascii_lowercase().ends_with(".csv") => "csv".into(),
            None => return Err(bad(cmd, "`path` must end in .csv or .json, or give `format`")),
        };
        let text = match format.as_str() {
            "csv" => csv(&list, request.mass),
            "json" => {
                let mut file = json!({"rows": rows, "total_occurrences": list.total.occurrences});
                if request.mass {
                    file["total_mass_g"] = grams(list.total.mass);
                }
                if let Some(welds) = &welds {
                    file["welds"] = welds.clone();
                }
                serde_json::to_string_pretty(&file).map_err(|e| bad(cmd, e.to_string()))?
            }
            other => return Err(bad(cmd, format!("unknown format `{other}` (csv or json)"))),
        };
        solidcraft_io::vfs::write(path, text.as_bytes()).map_err(|e| EngineError::Other(format!("{path}: {e}")))?;
        // (parts and welds share no columns)
        if welds.is_some() && format == "csv" {
            let beside = format!("{}-welds.csv", std::path::Path::new(path).with_extension("").to_string_lossy());
            if linked.is_empty() {
                super::weld_export::table_to(s, request.source, &beside)?;
            } else {
                let text = csv_with_linked(&super::weld_export::table_csv(s, request.source)?, &linked);
                solidcraft_io::vfs::write(&beside, text.as_bytes()).map_err(|e| EngineError::Other(format!("{beside}: {e}")))?;
            }
            out.insert("welds_path".into(), json!(beside));
        }
        out.insert("path".into(), json!(path));
        out.insert("format".into(), json!(format));
    }
    out.insert("rows".into(), Value::Array(rows));
    out.insert("total_occurrences".into(), json!(list.total.occurrences));
    if request.mass {
        out.insert("total_mass_g".into(), grams(list.total.mass));
    }
    out.insert("numbered".into(), json!(list.numbered));
    if let Some(welds) = welds {
        out.insert("welds".into(), welds);
    }
    Ok(Value::Object(out))
}

/// A whole number from 1 to [`MAX_ITEM`] (`default` when not given).
fn item_number(p: &Value, k: &str, default: Option<u32>, cmd: &str) -> Result<Option<u32>> {
    match p.get(k) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| (1..=MAX_ITEM).contains(n))
            .map(Some)
            .ok_or_else(|| bad(cmd, format!("`{k}` is a whole number from 1 to {MAX_ITEM}"))),
    }
}

/// The view numbered as `how` says, its numbers saved (only a real change touches the design), and
/// the view as `assembly.bom` gives it.
fn save_numbers(s: &mut Session, numbers: ItemNumbers) {
    let saved = &mut s.doc_mut().assembly.item_numbers;
    match saved.iter_mut().find(|n| n.source == numbers.source && n.view == numbers.view) {
        Some(old) => *old = numbers,
        None => saved.push(numbers),
    }
}

/// Saves the numbers a view shows, if it hasn't any saved: what placing it on a sheet does, so what
/// is printed doesn't move. Its rows' positions are the numbers an unnumbered view shows.
pub(super) fn keep_shown_numbers(s: &mut Session, request: &Request) -> solidcraft_doc::Result<()> {
    if s.doc.assembly.item_numbers.iter().any(|n| n.source == request.source && n.view == request.view) {
        return Ok(());
    }
    let state = s.model.state();
    let how = Numbering::Renumber { start: 1, step: 1, order: Order::List };
    if let Some(numbers) = bom::number(&mut Tree::new(&s.doc, &state), request, how)? {
        save_numbers(s, numbers);
    }
    Ok(())
}

fn renumbered(s: &mut Session, p: &Value, how: Numbering, cmd: &str) -> Result<(Value, Bom)> {
    let request = request(s, p, cmd)?;
    renumber_view(s, &request, how, cmd)
}

/// The view `request` lists numbered as `how` says, its numbers saved (only a real change touches
/// the design), and the view as `assembly.bom` lists it: what `assembly.bom.renumber`,
/// `assembly.bom.item.set` and `drawing.parts_list.renumber` do.
pub(super) fn renumber_view(s: &mut Session, request: &Request, how: Numbering, cmd: &str) -> Result<(Value, Bom)> {
    let request = Request { mass: false, ..*request };
    let state = s.model.state();
    let numbers = bom::number(&mut Tree::new(&s.doc, &state), &request, how).map_err(|e| bad(cmd, e.to_string()))?;
    if let Some(numbers) = numbers {
        save_numbers(s, numbers);
        // Numbered on purpose: a drawing step's undo puts it back, even to no numbers at all.
        s.numbered_views.push((request.source, request.view));
    }
    let list = bom::list(&mut Tree::new(&s.doc, &state), &request).map_err(|e| bad(cmd, e.to_string()))?;
    let reply = json!({"component": request.source, "levels": request.view.as_str(), "numbered": list.numbered,
        "rows": rows_json(&list, request.view, false), "total_occurrences": list.total.occurrences});
    Ok((reply, list))
}

/// A renumber as `p`'s `start`, `step` and `order` ask for it, `order` being `default` when not
/// given: the parameters `assembly.bom.renumber` and `drawing.parts_list.renumber` share.
pub(super) fn renumbering(p: &Value, default: Order, cmd: &str) -> Result<Numbering> {
    let start = item_number(p, "start", Some(1), cmd)?.unwrap_or(1);
    let step = item_number(p, "step", Some(1), cmd)?.unwrap_or(1);
    let order = match p.get("order") {
        None | Some(Value::Null) => default,
        Some(Value::String(o)) if o == "list" => Order::List,
        Some(Value::String(o)) if o == "item" => Order::Item,
        Some(_) => return Err(bad(cmd, "`order` is list or item")),
    };
    Ok(Numbering::Renumber { start, step, order })
}

fn renumber(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "assembly.bom.renumber";
    let how = renumbering(p, Order::List, cmd)?;
    Ok(renumbered(s, p, how, cmd)?.0)
}

fn item_set(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "assembly.bom.item.set";
    let shown = || bad(cmd, "`row` is the row's item as the view shows it: \"3\", or \"1.2\" under row 1");
    let row: Vec<u32> = match p.get("row") {
        Some(Value::Number(n)) => vec![n.as_u64().and_then(|n| u32::try_from(n).ok()).ok_or_else(shown)?],
        Some(Value::String(text)) if text.len() <= 1024 => {
            text.split('.').map(|n| n.trim().parse::<u32>().map_err(|_| shown())).collect::<Result<_>>()?
        }
        _ => return Err(shown()),
    };
    let item = item_number(p, "item", None, cmd)?;
    let locked = match p.get("locked") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(b)) => Some(*b),
        Some(_) => return Err(bad(cmd, "`locked` is true or false")),
    };
    if item.is_none() && locked.is_none() {
        return Err(bad(cmd, "give `item`, `locked` or both"));
    }
    let (mut reply, list) = renumbered(s, p, Numbering::Set { row: row.clone(), item, locked }, cmd)?;
    // The rows listed with it: under the row above it (the top level for a row of its own).
    let above = row.split_last().map_or(&[][..], |(_, above)| above);
    let mut level: &[Row] = &list.rows;
    for &i in above {
        level = level.iter().find(|r| r.item == i).map_or(&[][..], |r| r.children.as_slice());
    }
    let mut duplicates: Vec<u32> = level.iter().filter(|r| r.duplicate).map(|r| r.item).collect();
    duplicates.dedup();
    reply["duplicates"] = json!(duplicates);
    Ok(reply)
}

/// After a change, each numbered view's new rows get their numbers in the design ([`bom::record`]),
/// so they are saved in the change's undo step. A design with no view numbered lists nothing.
/// Whether the design changed.
pub(crate) fn record_item_numbers(s: &mut Session) -> bool {
    if s.doc.assembly.item_numbers.is_empty() {
        return false;
    }
    let state = s.model.state();
    let Some(numbers) = bom::record(&mut Tree::new(&s.doc, &state)) else { return false };
    s.doc_mut().assembly.item_numbers = numbers;
    true
}

#[cfg(test)]
#[path = "bom_tests.rs"]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests;
