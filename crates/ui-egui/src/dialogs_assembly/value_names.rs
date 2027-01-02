//! Parameter names for a joint's values, typed in Edit Joint and Drive Joints. A name makes the
//! value a read-only parameter that features and expressions read (`parameters.name_joint_value`);
//! an emptied field clears it. The dialogs keep what was typed; OK sends one command per value
//! whose text differs from the name it has.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use solidcraft_engine::doc::Document;
use solidcraft_engine::doc::joints::{Joint, JointKind};

use crate::dialogs::tool_body::ToolBody;
use crate::tool_form::Field;

/// What was typed in the Parameter name fields, by (joint id, value index); a value nothing was
/// typed for is absent and shows the name it has. Also the last refusals found for it.
#[derive(Clone, Debug, Default)]
pub struct ValueNames {
    typed: BTreeMap<(u64, usize), String>,
    /// The refusals (by joint id) for what was typed, as of a design revision: tried again only
    /// when either changes.
    checked: Option<Checked>,
    /// The field to give the keyboard when it is drawn, its text selected ([`ValueNames::offer`]).
    keyboard: Option<(u64, usize)>,
}

#[derive(Clone, Debug)]
struct Checked {
    revision: u64,
    typed: BTreeMap<(u64, usize), String>,
    problems: BTreeMap<u64, String>,
}

impl ValueNames {
    pub(crate) fn insert(&mut self, key: (u64, usize), text: String) {
        self.typed.insert(key, text);
    }

    /// Name Value as Parameter: the first value of `joint` without a name gets the suggested one as
    /// typed text, so OK creates the parameter; its field takes the keyboard with the text selected,
    /// so typing replaces it. With every value named, the first name is selected.
    pub(crate) fn offer(&mut self, doc: &Document, joint: &Joint) {
        let unnamed = (0..joint.kind.dofs().len()).find(|&i| joint.value_param(i).is_none());
        if let Some(index) = unnamed {
            self.insert((joint.id, index), suggested(doc, joint, index));
        }
        self.keyboard = Some((joint.id, unnamed.unwrap_or(0)));
    }

    fn get(&self, key: &(u64, usize)) -> Option<&String> {
        self.typed.get(key)
    }

    /// Why the typed names would be refused, by joint, in the engine's own words.
    fn problems(&mut self, doc: &Document, revision: u64) -> &BTreeMap<u64, String> {
        let fresh = self.checked.as_ref().is_some_and(|c| c.revision == revision && c.typed == self.typed);
        if !fresh {
            self.checked = None;
        }
        let typed = &self.typed;
        &self.checked.get_or_insert_with(|| Checked { revision, typed: typed.clone(), problems: problems(doc, typed) }).problems
    }
}

/// The command that names or clears a joint value.
const NAME: &str = "parameters.name_joint_value";
/// The command that renames a name a joint value already has.
const RENAME: &str = "parameters.rename";

/// Whether `command` is one of the commands these fields send (a preview leaves them out).
pub(crate) fn is_command(command: &str) -> bool {
    command == NAME || command == RENAME
}

/// The name [`ValueNames::offer`] gives a value: the joint's name, without what a parameter name
/// can't have, and the value's own name, such as `SliderJoint1_distance`; numbered when taken.
pub(crate) fn suggested(doc: &Document, joint: &Joint, index: usize) -> String {
    let dof = joint.kind.dofs().get(index).copied().unwrap_or("value");
    let mut name: String = joint.name.chars().filter(|c| c.is_alphanumeric() || *c == '_').collect();
    // A parameter name has at most 64 bytes: room for the value's name and a number.
    while name.len() > 48 {
        name.pop();
    }
    if !name.starts_with(|c: char| c.is_alphabetic() || c == '_') {
        name.insert_str(0, "Joint");
    }
    doc.free_param_name(&format!("{name}_{dof}"))
}

/// One value whose name the dialog changes: the name it has, and the one typed.
struct Change {
    joint: u64,
    index: usize,
    from: Option<String>,
    to: Option<String>,
}

/// The values whose typed name differs from the name they have: clears first, then renames (one
/// into a name another leaves after it), then new names, so a name moved from one value to
/// another is free when it is taken again.
fn changes(doc: &Document, typed: &BTreeMap<(u64, usize), String>) -> Vec<Change> {
    let mut out: Vec<Change> = typed
        .iter()
        .filter_map(|(&(joint, index), text)| {
            let j = doc.assembly.joints.iter().find(|j| j.id == joint)?;
            j.kind.dofs().get(index)?;
            let from = j.value_param(index).map(str::to_string);
            let to = Some(text.trim().to_string()).filter(|t| !t.is_empty());
            (from != to).then_some(Change { joint, index, from, to })
        })
        .collect();
    // A rename into a name another rename leaves goes after that one.
    let leaving: Vec<Option<String>> = out.iter().filter(|c| c.from.is_some() && c.to.is_some()).map(|c| c.from.clone()).collect();
    out.sort_by_key(|c| match (&c.from, &c.to) {
        (Some(_), None) => 0,
        (Some(_), Some(_)) if leaving.contains(&c.to) => 2,
        (Some(_), Some(_)) => 1,
        _ => 3,
    });
    out
}

/// The commands that give the typed names (see [`changes`] for the order): clear a value (typed
/// empty), rename one that has a name, or name one that has none.
pub(crate) fn commands(doc: &Document, names: &ValueNames) -> Vec<(String, Value)> {
    changes(doc, &names.typed)
        .into_iter()
        .map(|c| match (c.from, c.to) {
            (Some(old), Some(new)) => (RENAME.to_string(), json!({"name": old, "new_name": new})),
            (_, to) => (NAME.to_string(), json!({"joint": c.joint, "value": c.index, "name": to})),
        })
        .collect()
}

/// Why the typed names would be refused, by joint: the same document rules the commands run, in
/// their order, tried on a copy. A refused change is left out, so the rest are still tried.
fn problems(doc: &Document, typed: &BTreeMap<(u64, usize), String>) -> BTreeMap<u64, String> {
    let pending = changes(doc, typed);
    let mut out = BTreeMap::new();
    if pending.is_empty() {
        return out;
    }
    let mut next = doc.clone();
    for c in pending {
        let done = match (&c.from, &c.to) {
            (Some(old), Some(new)) => next.rename_param(old, new).map(|_| ()),
            (_, to) => next.set_joint_value_param(c.joint, c.index, to.as_deref()),
        };
        if let Err(e) = done {
            out.entry(c.joint).or_insert_with(|| e.to_string());
        }
    }
    out
}

/// The Parameter name fields for the values of `joint` (as `kind`), why any typed name is refused
/// right under them, and what a name is for. In a section when `section` says whether to open it
/// now (Edit Joint), else loose (Drive Joints). An Edit Joint whose type was changed in the dialog
/// has no fields: the names belong to the type the joint has, so the hint asks for the type change
/// to be applied first, or, where a name in use stops that change, says what can be done instead.
/// Reports Enter in a field.
pub(crate) fn show(
    host: &mut impl ToolBody,
    doc: &Document,
    revision: u64,
    joint: &Joint,
    kind: JointKind,
    names: &mut ValueNames,
    section: Option<bool>,
) -> bool {
    let dofs = kind.dofs();
    let many = dofs.len() > 1;
    let retyped = kind != joint.kind;
    let mut rows: Vec<Row> = dofs
        .iter()
        .enumerate()
        .filter(|_| !retyped)
        .map(|(index, dof)| Row {
            index,
            shown: names.get(&(joint.id, index)).cloned().unwrap_or_else(|| joint.value_param(index).unwrap_or_default().to_string()),
            label: if many { tr!("joint.value_name_of", value = &super::capital(dof)) } else { tr!("joint.value_name").to_string() },
            id: format!("value_name_{}_{dof}", joint.id),
            changed: false,
            keyboard: names.keyboard == Some((joint.id, index)),
        })
        .collect();
    let mut fields = Vec::new();
    for row in &mut rows {
        // No grey suggestion in an empty field: it read as a name already filled in.
        fields.push(Field::tracked_text(&row.id, &row.label, &mut row.shown, "", &mut row.changed).takes_keyboard(&mut row.keyboard));
    }
    // What any joint's typed names would be refused for (Drive Joints keeps names for several).
    let lines: Vec<String> = if retyped {
        Vec::new()
    } else {
        names
            .problems(doc, revision)
            .iter()
            .filter_map(|(id, why)| {
                let name = &doc.assembly.joints.iter().find(|j| j.id == *id)?.name;
                Some(if *id == joint.id { why.clone() } else { format!("{name}: {why}") })
            })
            .collect()
    };
    let ids: Vec<String> = (0..lines.len()).map(|i| format!("value_name_error_{i}")).collect();
    for (id, line) in ids.iter().zip(&lines) {
        fields.push(Field::error_status(id, line));
    }
    let hint = match doc.joint_value_lost_as(joint, kind).filter(|_| retyped) {
        // OK refuses this type: don't ask for it to be pressed.
        Some((name, _)) => tr!("joint.value_name_in_use", name = &name),
        None if retyped => tr!("joint.value_name_retyped").to_string(),
        None => tr!("joint.value_name_hint").to_string(),
    };
    fields.push(Field::hint("value_name_hint", &hint));
    let enter = match section {
        Some(open) => host.show([Field::section("joint_value_names", tr!("joint.value_names"), false, fields).reveal_in_view(open)]),
        None => host.show(fields),
    };
    if rows.iter().any(|row| names.keyboard == Some((joint.id, row.index)) && !row.keyboard) {
        names.keyboard = None;
    }
    for row in rows.into_iter().filter(|row| row.changed) {
        names.insert((joint.id, row.index), row.shown);
    }
    enter
}

/// One Parameter name field as it is drawn.
struct Row {
    index: usize,
    shown: String,
    label: String,
    id: String,
    changed: bool,
    keyboard: bool,
}
