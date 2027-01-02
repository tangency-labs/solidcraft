//! The words SolidCraft gives a drawing (#19884): each built-in message and its English, and how a
//! drawing's file keeps them so that a release from before them still opens it.
//!
//! In the record a title block's label, a table's heading, a view label's words and a built-in
//! template's text over a cell are [`PaperText`] messages, words can sit at their start side
//! ([`CellAlign::Start`]), a date's cell can print the date's format and a cell can read the name of the
//! drawing's file or the title of what its sheet documents. A release from before reads none of these: one of them in a sheet, a table or a view
//! makes it set that whole record aside. So a save writes what such a release wrote, the English text and the side English puts it, and what it
//! left out in a field of its own at the record's top level ([`FIELD`]), which that release keeps as it
//! came, opening the rest, as it does an image part. Reading puts them back ([`take_back`]).

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_geom::cell::{CellAlign, Content, PaperText, Part, Source};
use solidcraft_geom::title_block::CellKind;

use super::Drawing;
use super::fields::{FILE_NAME, TITLE};
use crate::ids;

/// The built-in paper messages and their English text: the labels of the built-in title blocks
/// (`drawing.paper.cell.<cell>`), the headings of a new table (`drawing.paper.heading.<column>`), the
/// words a built-in template gives its cells (`drawing.paper.template.*`), the words of a new view
/// label (`drawing.paper.view_label.*`), a callout's (`drawing.paper.callout.*`), a parts list's
/// press-in hardware (`drawing.paper.hardware.*`), a flat pattern's bend notes (`drawing.paper.bend.*`)
/// and the description a placed revision table gives its first row. Sorted by id.
pub const MESSAGES: &[(&str, &str)] = &[
    ("drawing.paper.bend.down", "DOWN"),
    ("drawing.paper.bend.up", "UP"),
    ("drawing.paper.callout.flush_nut", "FLUSH NUT"),
    ("drawing.paper.callout.folded_seam", "Folded seam"),
    ("drawing.paper.callout.nut", "NUT"),
    ("drawing.paper.callout.pressed_joint", "Pressed joint"),
    ("drawing.paper.callout.standoff", "STANDOFF"),
    ("drawing.paper.callout.stud", "STUD"),
    ("drawing.paper.callout.through", "THRU"),
    ("drawing.paper.cell.approved_by", "Approved by"),
    ("drawing.paper.cell.created_by", "Created by"),
    ("drawing.paper.cell.date_of_issue", "Date of issue"),
    ("drawing.paper.cell.department", "Department"),
    ("drawing.paper.cell.document_status", "Document status"),
    ("drawing.paper.cell.document_type", "Document type"),
    ("drawing.paper.cell.finish", "Finish"),
    ("drawing.paper.cell.general_tolerances", "General tolerances"),
    ("drawing.paper.cell.identification_number", "Identification number"),
    ("drawing.paper.cell.language", "Lang."),
    ("drawing.paper.cell.legal_owner", "Legal owner"),
    ("drawing.paper.cell.mass", "Mass"),
    ("drawing.paper.cell.material", "Material"),
    ("drawing.paper.cell.projection", "Projection"),
    ("drawing.paper.cell.reference", "Reference"),
    ("drawing.paper.cell.revision", "Revision"),
    ("drawing.paper.cell.scale", "Scale"),
    ("drawing.paper.cell.sheet", "Sheet"),
    ("drawing.paper.cell.title", "Title"),
    ("drawing.paper.cell.units", "Dimensions in"),
    ("drawing.paper.frame.duplicate_inventory", "Duplicate inv."),
    ("drawing.paper.frame.first_used", "First used"),
    ("drawing.paper.frame.format", "Format"),
    ("drawing.paper.frame.original_inventory", "Original inv."),
    ("drawing.paper.frame.reference_number", "Ref. no."),
    ("drawing.paper.frame.replacement_inventory", "Replacement inv."),
    ("drawing.paper.frame.signature_date", "Sign. and date"),
    ("drawing.paper.gost.change.document", "Doc. no."),
    ("drawing.paper.gost.change.number", "Chg."),
    ("drawing.paper.gost.change.signature", "Sign."),
    ("drawing.paper.gost.date", "Date"),
    ("drawing.paper.gost.letter", "Letter"),
    ("drawing.paper.gost.role.approved", "Appr."),
    ("drawing.paper.gost.role.checked", "Checked"),
    ("drawing.paper.gost.role.developed", "Drawn"),
    ("drawing.paper.gost.role.standards_check", "Norm."),
    ("drawing.paper.gost.role.technical_check", "Tech."),
    ("drawing.paper.gost.sheets", "Sheets"),
    ("drawing.paper.hardware.flush_nut", "Flush nut"),
    ("drawing.paper.hardware.nut", "Self-clinching nut"),
    ("drawing.paper.hardware.standoff", "Standoff"),
    ("drawing.paper.hardware.stud", "Stud"),
    ("drawing.paper.heading.ballooned", "BALLOONED"),
    ("drawing.paper.heading.checker", "CHECKED"),
    ("drawing.paper.heading.date", "DATE"),
    ("drawing.paper.heading.description", "DESCRIPTION"),
    ("drawing.paper.heading.designer", "DRAWN"),
    ("drawing.paper.heading.item", "ITEM"),
    ("drawing.paper.heading.mass", "MASS"),
    ("drawing.paper.heading.material", "MATERIAL"),
    ("drawing.paper.heading.name", "NAME"),
    ("drawing.paper.heading.quantity", "QTY"),
    ("drawing.paper.heading.revision", "REV"),
    ("drawing.paper.template.assembly_note", "Unless stated: positions ±0.5 mm, angles ±1°. Part tolerances: part drawings."),
    ("drawing.paper.template.assembly_type", "Assembly"),
    ("drawing.paper.template.part_note", "Unless stated: linear ±0.2 mm, angles ±0.5°. Break sharp edges 0.2 mm."),
    ("drawing.paper.template.part_type", "Part drawing"),
    ("drawing.paper.view_label.detail", "DETAIL"),
    ("drawing.paper.view_label.scale", "SCALE"),
    ("drawing.paper.view_label.view", "VIEW"),
    ("revision.first_issue", "First Issue"),
];

/// Message `id`'s English.
pub fn english(id: &str) -> Option<&'static str> {
    MESSAGES.iter().find(|(known, _)| *known == id).map(|(_, text)| *text)
}

/// The drawing's field written in place of its file's name.
const NUMBER: &str = "number";
/// The component's field written in place of its title: what the title was before.
const NAME: &str = "name";

/// The field of a drawing's file that keeps what [`set_aside`] takes out of its records.
pub(super) const FIELD: &str = "paper_words";

/// What is set aside, by where it goes back: the id of its sheet, table or view and the name of its
/// cell, its column or its part of a view's label, as `<id>/<name>`. Not the id alone, which a release
/// that can't read this field takes for a reference and then won't delete the object.
pub(super) type Asides = BTreeMap<String, Aside>;

/// What one cell, column or part of a view's label has that a release from before can't read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Aside {
    /// The message its label, heading or words are.
    #[serde(skip_serializing_if = "Option::is_none")]
    words: Option<Said>,
    /// The side its label sits at.
    #[serde(skip_serializing_if = "Option::is_none")]
    label_align: Option<CellAlign>,
    /// The side its value sits at.
    #[serde(skip_serializing_if = "Option::is_none")]
    align: Option<CellAlign>,
    /// The message shown over its value.
    #[serde(skip_serializing_if = "Option::is_none")]
    value: Option<Said>,
    /// Its date's format is printed under its date.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    date_format: bool,
    /// The parts of its value that read the drawing's file name, by their place: the drawing's number is
    /// written there, the nearest thing such a release can read.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    file_name: Vec<usize>,
    /// The parts that read the documented component's title, by their place: its name is written there.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    title: Vec<usize>,
    /// What its value reads with those written in: the places are only of this, so a value another
    /// release has changed keeps what it has there.
    #[serde(skip_serializing_if = "Option::is_none")]
    reads: Option<Content>,
}

/// A message, and the text written in its place: a text typed over since keeps the text.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Said {
    message: String,
    text: String,
}

fn key(id: u64, name: &str) -> String {
    format!("{}/{name}", ids::encode(id))
}

/// Writes `text`'s English in its place when it is a message: this build's, or the text a later build
/// gave one this build doesn't know.
fn say(text: &mut PaperText) -> Option<Said> {
    let message = text.message()?.to_string();
    let english = english(&message).or(text.otherwise())?.to_string();
    *text = PaperText::typed(english.clone());
    Some(Said { message, text: english })
}

/// Puts `said`'s message back over the text written in its place. One a later build made, which this
/// build doesn't know, prints that text and goes back into the file with it.
fn unsay(text: &mut PaperText, said: Option<Said>) {
    if let Some(Said { message, text: written }) = said.filter(|said| text.typed_text() == Some(said.text.as_str())) {
        *text = if english(&message).is_some() { PaperText::built_in(&message) } else { PaperText::built_in_or(&message, &written) };
    }
}

/// The side of the paper a start or an end is at in English.
fn plain(align: CellAlign) -> CellAlign {
    CellAlign::from(align.on_paper(false))
}

/// The field `key` of `of`, when `part` reads it.
fn field_in<'a>(part: &'a mut Part, of: Source, key: &str) -> Option<&'a mut String> {
    match part {
        Part::Field { source, key: read, .. } if *source == of && read.as_str() == key => Some(read),
        _ => None,
    }
}

/// Reads `known` of `of`, a field every release has, wherever `content` reads its `new`, and answers where.
fn known_for_new(content: &mut Content, of: Source, [known, new]: [&str; 2]) -> Vec<usize> {
    let read = |(at, part)| {
        *field_in(part, of, new)? = known.into();
        Some(at)
    };
    content.0.iter_mut().enumerate().filter_map(read).collect()
}

/// Reads `new` again at `places`, wherever `known` is still read there.
fn new_for_known(content: &mut Content, of: Source, [known, new]: [&str; 2], places: &[usize]) {
    for at in places {
        if let Some(key) = content.0.get_mut(*at).and_then(|part| field_in(part, of, known)) {
            *key = new.into();
        }
    }
}

fn side(align: &mut CellAlign) -> Option<CellAlign> {
    let was = *align;
    *align = plain(was);
    (*align != was).then_some(was)
}

fn unside(align: &mut CellAlign, was: Option<CellAlign>) {
    if let Some(was) = was.filter(|was| *align == plain(*was)) {
        *align = was;
    }
}

/// `d` as a release from before built-in words reads it, and what that leaves out: `d` itself and
/// nothing when it has none.
pub(super) fn set_aside(d: &Drawing) -> (Cow<'_, Drawing>, Asides) {
    let mut out = d.clone();
    let mut asides = Asides::new();
    let mut keep = |id: u64, name: &str, aside: Aside| {
        if aside != Aside::default() {
            asides.insert(key(id, name), aside);
        }
    };
    for sheet in &mut out.sheets {
        let sheet = Arc::make_mut(sheet);
        let mut over: BTreeMap<String, Said> =
            sheet.title_block_overrides.iter_mut().filter_map(|(name, text)| Some((name.clone(), say(text)?))).collect();
        for cell in sheet.title_block.iter_mut().flat_map(|block| &mut block.cells) {
            let mut aside = Aside { value: over.remove(&cell.name), ..Aside::default() };
            if let Some(label) = &mut cell.label {
                (aside.words, aside.label_align) = (say(&mut label.text), side(&mut label.align));
            }
            if let CellKind::Text(text) = &mut cell.kind {
                (aside.align, aside.date_format) = (side(&mut text.align), std::mem::take(&mut text.date_format));
                aside.file_name = known_for_new(&mut text.content, Source::Drawing, [NUMBER, FILE_NAME]);
                aside.title = known_for_new(&mut text.content, Source::Component, [NAME, TITLE]);
                aside.reads = (!aside.file_name.is_empty() || !aside.title.is_empty()).then(|| text.content.clone());
            }
            keep(sheet.id, &cell.name, aside);
        }
        // A frame-only override names no cell in the title block: keep its message identity too,
        // so reopening restores what it shows in the drawing's language.
        for (name, said) in over {
            keep(sheet.id, &name, Aside { value: Some(said), ..Aside::default() });
        }
    }
    for table in out.tables.iter_mut() {
        let table = Arc::make_mut(table);
        for column in &mut table.table.columns {
            keep(table.id, &column.name, Aside { words: say(&mut column.heading), align: side(&mut column.align), ..Aside::default() });
        }
    }
    for view in &mut out.views {
        if view.label.as_ref().is_none_or(|label| label.words.message().or(label.scale_words.message()).is_none()) {
            continue;
        }
        let view = Arc::make_mut(view);
        if let Some(label) = &mut view.label {
            keep(view.id, "words", Aside { words: say(&mut label.words), ..Aside::default() });
            keep(view.id, "scale_words", Aside { words: say(&mut label.scale_words), ..Aside::default() });
        }
    }
    if asides.is_empty() { (Cow::Borrowed(d), asides) } else { (Cow::Owned(out), asides) }
}

/// Puts what [`set_aside`] took out back in `d`. What is for a record, a cell or a column that is gone,
/// or that another release changed since, is left out.
pub(super) fn take_back(d: &mut Drawing, mut asides: Asides) {
    if asides.is_empty() {
        return;
    }
    for sheet in &mut d.sheets {
        let sheet = Arc::make_mut(sheet);
        for cell in sheet.title_block.iter_mut().flat_map(|block| &mut block.cells) {
            let Some(aside) = asides.remove(&key(sheet.id, &cell.name)) else { continue };
            if let Some(label) = &mut cell.label {
                unsay(&mut label.text, aside.words);
                unside(&mut label.align, aside.label_align);
            }
            if let CellKind::Text(text) = &mut cell.kind {
                unside(&mut text.align, aside.align);
                text.date_format |= aside.date_format;
                if aside.reads.as_ref() == Some(&text.content) {
                    new_for_known(&mut text.content, Source::Drawing, [NUMBER, FILE_NAME], &aside.file_name);
                    new_for_known(&mut text.content, Source::Component, [NAME, TITLE], &aside.title);
                }
            }
            if let Some(over) = sheet.title_block_overrides.get_mut(&cell.name) {
                unsay(over, aside.value);
            }
        }
        for (name, over) in &mut sheet.title_block_overrides {
            if let Some(aside) = asides.remove(&key(sheet.id, name)) {
                unsay(over, aside.value);
            }
        }
    }
    for table in d.tables.iter_mut() {
        let table = Arc::make_mut(table);
        for column in &mut table.table.columns {
            let Some(aside) = asides.remove(&key(table.id, &column.name)) else { continue };
            unsay(&mut column.heading, aside.words);
            unside(&mut column.align, aside.align);
        }
    }
    for view in &mut d.views {
        let [words, scale_words] = ["words", "scale_words"].map(|part| asides.remove(&key(view.id, part)));
        if words.is_none() && scale_words.is_none() {
            continue;
        }
        if let Some(label) = &mut Arc::make_mut(view).label {
            unsay(&mut label.words, words.and_then(|aside| aside.words));
            unsay(&mut label.scale_words, scale_words.and_then(|aside| aside.words));
        }
    }
}

/// Whether [`FIELD`] in a drawing's JSON is as this build writes it, or not there.
pub(super) fn readable(v: &Value) -> bool {
    v.get(FIELD).is_none_or(|asides| Asides::deserialize(asides).is_ok())
}

/// Takes [`FIELD`] out of a drawing's JSON, for [`take_back`] once the rest is read.
pub(super) fn taken(v: &mut Value) -> serde_json::Result<Asides> {
    match v.as_object_mut().and_then(|top| top.remove(FIELD)) {
        Some(asides) => serde_json::from_value(asides),
        None => Ok(Asides::new()),
    }
}

/// A drawing's record as its file has it, with what [`set_aside`] took out of it in [`FIELD`].
#[derive(Serialize)]
pub(super) struct Saved<'a> {
    #[serde(flatten)]
    pub drawing: &'a Drawing,
    pub paper_words: &'a Asides,
}

/// Takes out of a newer drawing's JSON what is set aside for a record of it this build can't read, to go
/// back with that record: `v`'s own lists hold the ones it can.
pub(super) fn without_record(v: &mut Value) -> BTreeMap<String, Value> {
    let ids: BTreeSet<String> = ["sheets", "tables", "views"]
        .iter()
        .filter_map(|list| v.get(list)?.as_array())
        .flatten()
        .filter_map(|record| Some(record.get("id")?.as_str()?.to_string()))
        .collect();
    let Some(asides) = v.get_mut(FIELD).and_then(Value::as_object_mut) else { return BTreeMap::new() };
    let gone: Vec<String> = asides.keys().filter(|key| !key.split_once('/').is_some_and(|(id, _)| ids.contains(id))).cloned().collect();
    gone.into_iter().filter_map(|key| Some((key.clone(), asides.remove(&key)?))).collect()
}

#[cfg(test)]
#[path = "words_tests.rs"]
mod tests;
