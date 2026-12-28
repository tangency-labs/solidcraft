//! What an import's reply says of the attributes, part numbers and material values its STEP file
//! states (#36637): how many of them the design keeps, and each one it does not, with why. The
//! reader says what it made of each ([`AttributeFate`]); whether the design has it depends on how
//! the file came in.

use std::collections::{BTreeMap, BTreeSet};

use solidcraft_kernel::{AttributeFate, AttributeOn, AttributeUnused, AttributeValue, FileAttribute, FileAttributes};

use crate::schema::insert_step::{AttributeRow, AttributesRead, FileValue};

/// How a file came in, as far as its attributes go.
pub(super) struct CameIn<'a> {
    /// The products of the file's tree whose metadata went to components, with these, and whether
    /// what is made of a component keeps its free properties. `None`: no metadata was kept.
    pub metadata: Option<(&'a BTreeMap<usize, Vec<u64>>, &'a dyn Fn(u64) -> bool)>,
    /// The import's bodies that were given the material the file states for them. `None`: the
    /// files the import is split into keep no material.
    pub materials: Option<&'a BTreeSet<usize>>,
}

impl CameIn<'_> {
    /// Why the design has nothing of an attribute of `fate`; `None` when it keeps it.
    fn lost(&self, fate: AttributeFate) -> Option<String> {
        match fate {
            AttributeFate::Metadata(product) | AttributeFate::Property(product) => {
                let Some((made, keeps_properties)) = self.metadata else { return Some("only_with_split_to_files".into()) };
                match made.get(&product) {
                    None => Some(word(&AttributeUnused::NoComponent)),
                    Some(components) if matches!(fate, AttributeFate::Property(_)) && !components.iter().any(|c| keeps_properties(*c)) => {
                        Some(word(&AttributeUnused::TooMany))
                    }
                    Some(_) => None,
                }
            }
            AttributeFate::Material(body) => match self.materials {
                Some(given) => (!given.contains(&body)).then(|| "material_not_used".into()),
                None => Some("not_with_split_to_files".into()),
            },
            AttributeFate::Unused(why) => Some(word(&why)),
        }
    }
}

/// The id a value of the reader's goes by in the reply.
fn word(x: &impl serde::Serialize) -> String {
    serde_json::to_value(x).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// The reply for the attributes `stated` by a file that came in as `how`; `None` when it states
/// none. The ones not kept come first, and each reason has the first of its own.
pub(super) fn attributes_read(stated: &FileAttributes, how: &CameIn<'_>) -> Option<AttributesRead> {
    // Each fate is asked for once: several values share one.
    let lost: BTreeMap<AttributeFate, Option<String>> = stated.counts.iter().map(|(fate, _)| (*fate, how.lost(*fate))).collect();
    let (mut kept, mut not_kept) = (0usize, 0usize);
    for (fate, n) in &stated.counts {
        let count = if lost.get(fate).is_some_and(Option::is_none) { &mut kept } else { &mut not_kept };
        *count = count.saturating_add(*n);
    }
    if kept == 0 && not_kept == 0 {
        return None;
    }
    // Each reason has rows, however many values are lost for another one.
    let mut of_reason: BTreeMap<Option<&str>, usize> = BTreeMap::new();
    let mut listed: Vec<(bool, bool, usize)> = Vec::with_capacity(stated.listed.len());
    for (k, a) in stated.listed.iter().enumerate() {
        let reason = lost.get(&a.fate).and_then(Option::as_deref);
        let of_reason = of_reason.entry(reason).or_default();
        *of_reason += 1;
        listed.push((reason.is_none(), *of_reason > FileAttributes::LISTED_EACH, k));
    }
    listed.sort_unstable();
    listed.truncate(FileAttributes::LISTED);
    listed.sort_unstable_by_key(|(kept, _, k)| (*kept, *k));
    let rows: Vec<AttributeRow> =
        listed.into_iter().filter_map(|(_, _, k)| stated.listed.get(k)).map(|a| row(a, lost.get(&a.fate).cloned().flatten())).collect();
    let left_out = kept.saturating_add(not_kept).saturating_sub(rows.len());
    Some(AttributesRead { kept, not_kept, rows, rows_left_out: (left_out > 0).then_some(left_out) })
}

fn row(a: &FileAttribute, reason: Option<String>) -> AttributeRow {
    let (kind, value) = match &a.value {
        Some(AttributeValue::Text(text)) => ("text", Some(FileValue::Text(text.clone()))),
        Some(AttributeValue::Integer(n)) => ("integer", Some(FileValue::Integer(*n))),
        Some(AttributeValue::Real(x)) => ("real", Some(FileValue::Real(*x))),
        Some(AttributeValue::Boolean(b)) => ("boolean", Some(FileValue::Boolean(*b))),
        Some(AttributeValue::Measure(x)) => ("measure", Some(FileValue::Real(*x))),
        None => ("none", None),
    };
    AttributeRow {
        part: a.part.clone(),
        on: word(&a.on),
        occurrence: a.occurrence.clone().filter(|_| a.on == AttributeOn::Occurrence),
        name: a.name.clone(),
        component: a.component.clone(),
        class: word(&a.class),
        kind: kind.to_string(),
        value,
        unit: a.unit.clone(),
        kept: reason.is_none(),
        reason,
    }
}
