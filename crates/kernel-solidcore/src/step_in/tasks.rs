//! Work instructions in the AP242 Edition 4 MIM. The Part 21 reader has already decoded
//! the records. Keep their references as data: neither a name nor a condition is a command.
//! In particular, a SET of tasks does not impose an order on its members.

use std::collections::{BTreeMap, BTreeSet};

use solidcore_record::step::protocol::{Ap242Edition, Protocol};
use solidcraft_kernel_api::import::StepTaskRecord;

use super::p21::{Entity, Exchange, Param};

// Bound the whole report, including repeated uses of a document or a target. If the limit
// is reached, omit the report rather than present a truncated graph as the supplied one.
const MAX_RECORDS: usize = 4096;
const MAX_REFS: usize = 16384;
const MAX_TEXT: usize = 1 << 20;
const LIMIT: &str = "the task graph exceeds the report limit";

fn element(kind: &str) -> bool {
    matches!(
        kind,
        "TASK_STEP"
            | "ADVISORY_TASK_STEP"
            | "TASK_ELEMENT"
            | "TASK_ELEMENT_SEQUENCE"
            | "TASK_INVOCATION"
            | "START_TASK"
            | "END_TASK"
            | "DECISION_POINT"
            | "LOOPING_ELEMENT"
            | "EXIT_LOOP"
            | "CONCURRENT_TASK_ELEMENT"
            | "SIMULTANEOUS_TASK_ELEMENT"
    )
}

fn method(kind: &str) -> bool {
    element(kind) || matches!(kind, "TASK_METHOD" | "TASK_METHOD_VERSION" | "TASK_OBJECTIVE")
}

fn link(kind: &str) -> bool {
    matches!(kind, "TASK_ELEMENT_RELATIONSHIP" | "TASK_METHOD_RELATIONSHIP" | "TASK_METHOD_VERSION_RELATIONSHIP")
}

fn action_link(kind: &str) -> bool {
    matches!(kind, "SERIAL_ACTION_METHOD" | "CONCURRENT_ACTION_METHOD" | "ACTION_METHOD_RELATIONSHIP")
}

/// A complex instance can start with ACTION_METHOD or ACTION_METHOD_RELATIONSHIP.
/// Find the task constituent even then, but never decode its partial parameter list.
fn task_kind(entity: &Entity) -> &str {
    if !entity.is_complex() {
        return entity.name();
    }
    entity
        .records
        .iter()
        .map(|record| record.name.as_str())
        .filter(|kind| method(kind) || link(kind))
        .min_by_key(|kind| *kind == "TASK_ELEMENT")
        .unwrap_or_else(|| entity.name())
}

/// One end must be a task. These generic action relationships also occur in files
/// without work instructions. Do not copy their conditions or documents into the report.
fn joins_task(ex: &Exchange, entity: &Entity) -> bool {
    action_link(entity.name())
        && entity.params().iter().skip(2).take(2).filter_map(Param::as_ref_id).filter_map(|id| ex.get(id)).any(|e| method(task_kind(e)))
}

#[derive(Default)]
pub(super) struct Index {
    found: bool,
    ids: Vec<u64>,
}

impl Index {
    /// Called in the structural index pass. Other files need no additional scan.
    pub(super) fn observe(&mut self, id: u64, entity: &Entity) {
        let kind = task_kind(entity);
        if method(kind) || link(kind) {
            self.found = true;
        } else if !matches!(
            kind,
            "RELATIONSHIP_CONDITION"
                | "APPLIED_ACTION_METHOD_ASSIGNMENT"
                | "APPLIED_DOCUMENT_REFERENCE"
                | "SERIAL_ACTION_METHOD"
                | "CONCURRENT_ACTION_METHOD"
                | "ACTION_METHOD_RELATIONSHIP"
        ) {
            return;
        }
        if self.ids.len() <= MAX_RECORDS {
            self.ids.push(id);
        }
    }

    pub(super) fn read(self, ex: &Exchange, protocol: Protocol) -> Result<Vec<StepTaskRecord>, &'static str> {
        if !self.found {
            return Ok(Vec::new());
        }
        if protocol != Protocol::Ap242(Some(Ap242Edition::Fourth)) {
            return Err("task records require AP242 Edition 4");
        }
        if self.ids.len() > MAX_RECORDS || ex.duplicates.len() > MAX_REFS {
            return Err(LIMIT);
        }
        let mut budget = Budget { refs: MAX_REFS, text: MAX_TEXT };
        let mut wanted = BTreeSet::new();
        for id in self.ids {
            let Some(entity) = ex.get(id) else { continue };
            let kind = task_kind(entity);
            let p = entity.params();
            let task = |param: &Param| {
                param.as_ref_id().and_then(|i| ex.get(i)).is_some_and(|e| {
                    let kind = task_kind(e);
                    method(kind) || link(kind) || joins_task(ex, e)
                })
            };
            let relevant = match kind {
                "APPLIED_ACTION_METHOD_ASSIGNMENT" => p.first().is_some_and(task),
                "RELATIONSHIP_CONDITION" | "APPLIED_DOCUMENT_REFERENCE" => {
                    let i = if kind == "RELATIONSHIP_CONDITION" { 1 } else { 2 };
                    let set = p.get(i).and_then(Param::as_list).unwrap_or_default();
                    if set.len() > MAX_REFS {
                        return Err(LIMIT);
                    }
                    set.iter().any(task)
                }
                _ if action_link(kind) => joins_task(ex, entity),
                _ => true,
            };
            if relevant {
                wanted.insert(id);
            }
        }
        let duplicates: BTreeSet<_> = ex.duplicates.iter().copied().collect();
        let mut rows = BTreeMap::new();
        while let Some(id) = wanted.pop_first() {
            if rows.contains_key(&id) {
                continue;
            }
            if rows.len() >= MAX_RECORDS {
                return Err(LIMIT);
            }
            let Some(e) = ex.get(id) else { continue };
            if duplicates.contains(&id) {
                return Err("a task or a referenced record has a duplicate entity number");
            }
            let mut row = StepTaskRecord { id, kind: task_kind(e).to_owned(), ..Default::default() };
            if e.is_complex() {
                row.issues.push("complex task record not interpreted".into());
            } else {
                budget.decode(&mut row, e.params())?;
            }
            for (&target, field) in row.references.iter().flat_map(|(key, ids)| ids.iter().map(move |id| (id, key.as_str()))) {
                match ex.get(target) {
                    None => row.issues.push(format!("missing {field} #{target}")),
                    Some(item) if accepts(&row.kind, field, task_kind(item)) => {
                        if !rows.contains_key(&target) {
                            wanted.insert(target);
                        }
                    }
                    Some(_) => row.issues.push(format!("unsupported {field} #{target}")),
                }
            }
            rows.insert(id, row);
        }
        classify(&mut rows);
        Ok(rows.into_values().collect())
    }
}

/// Follow only the declared paths. For example, a method can target a property of a hole
/// occurrence. Never guess its occurrence from a diameter, a display name or a shared definition.
fn accepts(owner: &str, field: &str, kind: &str) -> bool {
    match field {
        "relating_method" | "related_method" | "assigned_action_method" => method(kind) || matches!(kind, "PROCESS_OPERATION" | "CONDITION"),
        "role" => kind == "ACTION_METHOD_ROLE",
        "items" if owner == "APPLIED_DOCUMENT_REFERENCE" => method(kind) || link(kind) || action_link(kind),
        "items" => matches!(kind, "PROPERTY_DEFINITION" | "PRODUCT_DEFINITION" | "NEXT_ASSEMBLY_USAGE_OCCURRENCE") || method(kind),
        "definition" if owner == "PRODUCT_DEFINITION_SHAPE" => kind == "PRODUCT_DEFINITION",
        "definition" if owner == "BASIC_ROUND_HOLE_OCCURRENCE" => kind == "BASIC_ROUND_HOLE",
        "definition" => matches!(kind, "BASIC_ROUND_HOLE_OCCURRENCE" | "SHAPE_ASPECT"),
        "of_shape" => kind == "PRODUCT_DEFINITION_SHAPE",
        "assigned_document" => kind == "DOCUMENT",
        "kind" => kind == "DOCUMENT_TYPE",
        "applicable_relationships" => link(kind) || action_link(kind),
        _ => false,
    }
}

enum Field {
    Text(&'static str),
    Optional(&'static str),
    Reference(&'static str),
    Set(&'static str),
    Derived,
    Skip,
}

struct Budget {
    refs: usize,
    text: usize,
}

impl Budget {
    fn decode(&mut self, row: &mut StepTaskRecord, p: &[Param]) -> Result<(), &'static str> {
        use Field::*;
        let kind = row.kind.as_str();
        // Names and descriptions on relationships are supplied labels, not a vocabulary
        // of scheduling rules. Keep the two derived slots on DECISION_POINT out of the text.
        let fields: &[Field] = match kind {
            "DECISION_POINT" => &[Text("name"), Optional("description"), Text("consequence"), Derived, Derived],
            "TASK_ELEMENT_RELATIONSHIP"
            | "TASK_METHOD_RELATIONSHIP"
            | "TASK_METHOD_VERSION_RELATIONSHIP"
            | "SERIAL_ACTION_METHOD"
            | "CONCURRENT_ACTION_METHOD"
            | "ACTION_METHOD_RELATIONSHIP" => &[Text("name"), Optional("description"), Reference("relating_method"), Reference("related_method")],
            "RELATIONSHIP_CONDITION" => &[Text("name"), Set("applicable_relationships"), Text("condition_description")],
            "APPLIED_ACTION_METHOD_ASSIGNMENT" => &[Reference("assigned_action_method"), Reference("role"), Set("items")],
            "APPLIED_DOCUMENT_REFERENCE" => &[Reference("assigned_document"), Text("source"), Set("items")],
            "ACTION_METHOD_ROLE" => &[Text("name"), Optional("description")],
            "DOCUMENT" => &[Text("id"), Text("name"), Optional("description"), Reference("kind")],
            "DOCUMENT_TYPE" => &[Text("product_data_type")],
            "PROPERTY_DEFINITION" | "PRODUCT_DEFINITION_SHAPE" => &[Text("name"), Optional("description"), Reference("definition")],
            "BASIC_ROUND_HOLE_OCCURRENCE" => &[Text("name"), Optional("description"), Reference("of_shape"), Skip, Reference("definition")],
            "SHAPE_ASPECT" => &[Text("name"), Optional("description"), Reference("of_shape"), Skip],
            "BASIC_ROUND_HOLE" => &[Text("name"), Optional("description"), Skip, Skip, Skip, Skip, Skip, Skip],
            "PRODUCT_DEFINITION" => &[Text("id"), Optional("description"), Skip, Skip],
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE" => &[Text("id"), Text("name"), Optional("description"), Skip, Skip, Optional("reference_designator")],
            _ => &[Text("name"), Optional("description"), Text("consequence"), Text("purpose")],
        };
        if p.len() != fields.len() {
            row.issues.push(format!("expected {} attributes, found {}", fields.len(), p.len()));
            return Ok(());
        }
        for (field, value) in fields.iter().zip(p) {
            match (field, value) {
                (Skip, _) | (Derived, Param::Derived) | (Optional(_), Param::Null) => {}
                (Derived, _) => row.issues.push("expected a derived attribute".into()),
                (Reference(key), Param::Ref(id)) => {
                    self.refs = self.refs.checked_sub(1).ok_or(LIMIT)?;
                    row.references.insert((*key).into(), vec![*id]);
                }
                (Set(key), Param::List(set)) if !set.is_empty() => {
                    self.refs = self.refs.checked_sub(set.len()).ok_or(LIMIT)?;
                    let refs: BTreeSet<_> = set.iter().filter_map(Param::as_ref_id).collect();
                    if refs.len() != set.len() {
                        row.issues.push(format!("invalid or repeated reference in {key}"));
                    }
                    row.references.insert((*key).into(), refs.into_iter().collect());
                }
                (Text(key) | Optional(key), Param::Str(text)) => {
                    self.text = self.text.checked_sub(text.len()).ok_or(LIMIT)?;
                    if *key == "condition_description" && text.trim().is_empty() {
                        row.issues.push("empty condition description".into());
                    }
                    row.text.insert((*key).into(), text.clone());
                }
                (Text(key) | Optional(key) | Reference(key) | Set(key), _) => row.issues.push(format!("invalid {key}")),
            }
        }
        Ok(())
    }
}

fn classify(rows: &mut BTreeMap<u64, StepTaskRecord>) {
    let mut edges = Vec::new();
    let mut decisions = BTreeSet::new();
    let mut loops = BTreeSet::new();
    let mut conditions = BTreeSet::new();
    for (&id, row) in rows.iter() {
        match row.kind.as_str() {
            "DECISION_POINT" => {
                decisions.insert(id);
            }
            "LOOPING_ELEMENT" => {
                loops.insert(id);
            }
            "RELATIONSHIP_CONDITION" if row.issues.is_empty() => {
                conditions.extend(row.references.get("applicable_relationships").into_iter().flatten().copied());
            }
            "TASK_ELEMENT_RELATIONSHIP" | "SERIAL_ACTION_METHOD" => {
                let endpoint = |key| row.references.get(key).and_then(|v| v.first()).copied();
                if let (Some(a), Some(b)) = (endpoint("relating_method"), endpoint("related_method"))
                    && element_at(rows, a)
                    && element_at(rows, b)
                {
                    edges.push((id, a, b));
                }
            }
            _ => {}
        }
    }

    // Removing the explicit loop controls must leave the ordinary dependencies acyclic.
    // A loop elsewhere in the same component cannot excuse a second, unmarked cycle.
    let ordinary = components(edges.iter().filter(|(_, a, b)| !loops.contains(a) && !loops.contains(b)));
    let all = (!loops.is_empty()).then(|| components(edges.iter()));
    let mut outgoing = BTreeSet::new();
    for (id, from, to) in edges {
        let Some(row) = rows.get_mut(&id) else { continue };
        outgoing.insert(from);
        if decisions.contains(&from) && !conditions.contains(&id) {
            row.issues.push("decision branch has no readable relationship condition".into());
        }
        let same = |labels: &BTreeMap<u64, u64>| labels.get(&from).is_some_and(|label| Some(label) == labels.get(&to));
        if same(&ordinary) {
            row.cycle = Some("unmarked".into());
            row.issues.push("cyclic task dependency without a loop element".into());
        } else if loops.contains(&from) && all.as_ref().is_some_and(same) {
            row.cycle = Some("loop_return".into());
        }
    }
    for id in decisions {
        if !outgoing.contains(&id)
            && let Some(row) = rows.get_mut(&id)
        {
            row.issues.push("decision has no readable target".into());
        }
    }
}

fn element_at(rows: &BTreeMap<u64, StepTaskRecord>, id: u64) -> bool {
    rows.get(&id).is_some_and(|r| element(&r.kind) && r.issues.is_empty())
}

/// Strongly connected components in two iterative passes. Each edge is visited once per
/// pass, even for branching paths that repeatedly rejoin. No file-controlled recursion.
fn components<'a>(edges: impl Iterator<Item = &'a (u64, u64, u64)>) -> BTreeMap<u64, u64> {
    let mut next = BTreeMap::<u64, Vec<u64>>::new();
    let mut previous = BTreeMap::<u64, Vec<u64>>::new();
    for &(_, from, to) in edges {
        next.entry(from).or_default().push(to);
        previous.entry(to).or_default().push(from);
    }
    let mut seen = BTreeSet::new();
    let mut finished = Vec::new();
    let mut stack = Vec::new();
    for &root in next.keys() {
        stack.push((root, false));
        while let Some((id, leaving)) = stack.pop() {
            if leaving {
                finished.push(id);
            } else if seen.insert(id) {
                stack.push((id, true));
                if let Some(children) = next.get(&id) {
                    stack.extend(children.iter().map(|&child| (child, false)));
                }
            }
        }
    }
    let mut labels = BTreeMap::new();
    let mut pending = Vec::new();
    for root in finished.into_iter().rev() {
        pending.push(root);
        while let Some(id) = pending.pop() {
            if seen.remove(&id) {
                labels.insert(id, root);
                if let Some(parents) = previous.get(&id) {
                    pending.extend(parents);
                }
            }
        }
    }
    labels
}
