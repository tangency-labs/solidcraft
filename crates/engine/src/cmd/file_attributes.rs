//! What an import's reply says of the attributes, part numbers and material values its STEP file
//! states (#36637): how many of them the design keeps, and each one it does not, with why. The
//! reader says what it made of each ([`AttributeFate`]); whether the design has it depends on how
//! the file came in.

use std::collections::BTreeSet;

use solidcraft_kernel::{AttributeFate, AttributeOn, AttributeValue, FileAttribute, FileAttributes};

use crate::schema::insert_step::{AttributeRow, AttributesRead, FileValue};

/// How a file came in, as far as its attributes go.
pub(super) struct CameIn<'a> {
    /// Its parts' metadata went to their components.
    pub metadata: bool,
    /// The import's bodies that were given the material the file states for them. `None`: the
    /// files the import is split into keep no material.
    pub materials: Option<&'a BTreeSet<usize>>,
}

impl CameIn<'_> {
    /// Why the design has nothing of an attribute of `fate`; `None` when it keeps it.
    fn lost(&self, fate: AttributeFate) -> Option<String> {
        match fate {
            AttributeFate::Metadata => (!self.metadata).then(|| "only_with_split_to_files".into()),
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
/// none. The ones not kept come first.
pub(super) fn attributes_read(stated: &FileAttributes, how: &CameIn<'_>) -> Option<AttributesRead> {
    let count = |kept: bool| stated.counts.iter().filter(|(fate, _)| how.lost(*fate).is_none() == kept).map(|(_, n)| n).sum::<usize>();
    let (kept, not_kept) = (count(true), count(false));
    if kept + not_kept == 0 {
        return None;
    }
    let mut rows: Vec<AttributeRow> = stated.listed.iter().map(|a| row(a, how.lost(a.fate))).collect();
    rows.sort_by_key(|row| row.kept);
    rows.truncate(FileAttributes::LISTED);
    let left_out = (kept + not_kept).saturating_sub(rows.len());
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
