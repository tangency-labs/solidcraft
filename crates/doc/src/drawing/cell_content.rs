//! What is typed over a title block's cells (#19010): plain text, or content with styles or fields
//! of its own ([`RichContent`]).
//!
//! - **Plain text** stays where it was, in [`Sheet::title_block_overrides`], and saves the same
//!   bytes as before.
//! - **Styled or linked content** is in [`Sheet::title_block_content`]. A cell is in one of the two,
//!   never both: [`Sheet::type_over`] is the way to change one.
//! - **Saved beside the sheets**, in a field of its own at the top of the drawing's record
//!   ([`FIELD`]), as logos are. A sheet's record is read whole or not at all, so a release that
//!   can't read a styled cell would leave out the drawing if the sheet held it; beside, that release
//!   opens everything, shows the block's own value in the cell, and writes the content back. If it
//!   types over that cell, its text is the newer edit and wins when this version reads the file.
//! - **Line breaks:** plain text typed since #19010 also breaks inside Japanese and Chinese text, which
//!   has no spaces between words. Text typed before keeps its breaks at spaces, so its drawing prints as
//!   it did, until it is edited ([`Sheet::type_text`]). Which cells do is beside the sheets for the same
//!   reason ([`BREAKS`]), each with the text it is for: text an older release typed since has none.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{Value, json};
use solidcraft_geom::cell::Part;
use solidcraft_sketch::{LineBreaks, has_script_breaks};

use super::note::CAP_MM;
use super::rich_content::RichContent;
use super::{Drawing, Sheet, fields};
use crate::{DocError, Result};

/// The field of a drawing's record that keeps its sheets' styled cells, and of a sheet in memory.
pub(super) const FIELD: &str = "title_block_content";
/// The field of a drawing's record that says which cells' plain text breaks inside Japanese and Chinese
/// text, and of a sheet in memory.
pub(super) const BREAKS: &str = "title_block_breaks";

/// What is typed over a cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Typed<'a> {
    /// Plain text.
    Text(&'a str),
    /// Content with a style or a field.
    Content(&'a RichContent),
}

impl Sheet {
    /// What is typed over cell `name`; none when it shows its block's own content.
    pub fn typed(&self, name: &str) -> Option<Typed<'_>> {
        let text = self.title_block_overrides.get(name).map(|text| Typed::Text(text));
        text.or_else(|| self.title_block_content.get(name).map(Typed::Content))
    }

    /// Types `content` over cell `name`, in place of what was; `None` gives the cell its block's own
    /// content back. Content that is only text, with no style, is kept as that text.
    pub fn type_over(&mut self, name: &str, content: Option<RichContent>) {
        if let Some(text) = content.as_ref().and_then(plain_text) {
            return self.type_text(name, text);
        }
        self.title_block_overrides.remove(name);
        self.title_block_breaks.remove(name);
        self.title_block_content.remove(name);
        if let Some(content) = content {
            self.title_block_content.insert(name.into(), content);
        }
    }

    /// Types plain `text` over cell `name`, as it is written, in place of what was. Its lines break inside
    /// Japanese and Chinese text; the text the cell had already is no edit, and keeps its breaks.
    pub fn type_text(&mut self, name: &str, text: String) {
        self.title_block_content.remove(name);
        if self.title_block_overrides.get(name) == Some(&text) {
            return;
        }
        if has_script_breaks(&text) {
            self.title_block_breaks.insert(name.into());
        } else {
            self.title_block_breaks.remove(name);
        }
        self.title_block_overrides.insert(name.into(), text);
    }

    /// Gives every cell its block's own content back.
    pub fn clear_typed(&mut self) {
        self.title_block_overrides.clear();
        self.title_block_content.clear();
        self.title_block_breaks.clear();
    }

    /// Where the plain text typed over cell `name` may break its lines.
    pub fn line_breaks(&self, name: &str) -> LineBreaks {
        if self.title_block_breaks.contains(name) { LineBreaks::ByScript } else { LineBreaks::AtSpaces }
    }

    /// The rules of its styled cells: each a text cell of its block that has no plain text typed over
    /// it too, its content by [`rules`]. A field whose key this version doesn't know is no broken rule: it
    /// reads unknown, as a note's does, and saves as it came; the commands take none.
    pub(super) fn check_content(&self) -> Result<()> {
        for (name, content) in &self.title_block_content {
            let refused = |why: String| Err(DocError::Invalid(format!("cell `{name}`: {why}")));
            if !fields::overridable(self.title_block.as_ref(), name) {
                return Err(DocError::Invalid(format!("its title block has no text cell `{name}` to override")));
            }
            if self.title_block_overrides.contains_key(name) {
                return refused("it has text and styled content typed over it".into());
            }
            if let Err(why) = rules(content) {
                return refused(why);
            }
        }
        Ok(())
    }
}

/// What a cell's styled content is held to: the rich text's rules, a cell's own, and each word's text
/// height a note's ([`CAP_MM`]), in a sentence when one is broken.
fn rules(content: &RichContent) -> std::result::Result<(), String> {
    content.check()?;
    content.joined().validate().map_err(|why| why.to_string())?;
    let mut sizes = content.rich().paragraphs.iter().flat_map(|p| &p.runs).filter_map(|run| run.style.size_mm);
    if sizes.all(|size| CAP_MM.contains(&size)) {
        Ok(())
    } else {
        Err(format!("each word's text height is {} to {} mm", CAP_MM.start(), CAP_MM.end()))
    }
}

/// The text `content` is, when it is only text and has no style.
fn plain_text(content: &RichContent) -> Option<String> {
    if !content.is_unstyled() {
        return None;
    }
    content.parts().0.into_iter().map(|part| if let Part::Text(text) = part { Some(text) } else { None }).collect()
}

/// One styled cell as a file keeps it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SavedCell {
    #[serde(with = "crate::ids")]
    pub sheet: u64,
    cell: String,
    content: RichContent,
}

/// A styled cell a newer build saved, read only when it keeps this build's rules too ([`rules`]): one that
/// doesn't is set aside whole ([`super::newer`]), and the rest of the drawing opens.
pub(super) struct Readable(pub(super) SavedCell);

impl<'de> Deserialize<'de> for Readable {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> std::result::Result<Self, D::Error> {
        let cell = SavedCell::deserialize(deserializer)?;
        rules(&cell.content).map_err(serde::de::Error::custom)?;
        Ok(Readable(cell))
    }
}

/// One cell whose plain text breaks inside Japanese and Chinese text, as a file keeps it.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SavedBreaks {
    #[serde(with = "crate::ids")]
    pub sheet: u64,
    cell: String,
    /// The text that breaks so: another text in the cell is an older release's, and doesn't.
    text: String,
}

/// Whether a sheet of `drawing` has something [`set_aside`] moves.
pub(super) fn any(drawing: &Drawing) -> bool {
    drawing.sheets.iter().any(|sheet| !sheet.title_block_content.is_empty() || !sheet.title_block_breaks.is_empty())
}

/// Moves the styled cells of a drawing's record out of its sheets, to [`FIELD`] at its top, and which
/// cells' plain text breaks inside Japanese and Chinese text to [`BREAKS`].
pub(super) fn set_aside(record: &mut Value) {
    let Some(top) = record.as_object_mut() else { return };
    let (mut saved, mut breaks) = (Vec::new(), Vec::new());
    for sheet in top.get_mut("sheets").and_then(Value::as_array_mut).into_iter().flatten() {
        let id = sheet.get("id").cloned().unwrap_or(Value::Null);
        let cells = sheet.as_object_mut().and_then(|sheet| sheet.remove(FIELD));
        if let Some(Value::Object(cells)) = cells {
            saved.extend(cells.into_iter().map(|(cell, content)| json!({"sheet": id, "cell": cell, "content": content})));
        }
        let cells = sheet.as_object_mut().and_then(|sheet| sheet.remove(BREAKS));
        for cell in cells.iter().filter_map(Value::as_array).flatten().filter_map(Value::as_str) {
            if let Some(text) = sheet.get("title_block_overrides").and_then(|typed| typed.get(cell)) {
                breaks.push(json!({"sheet": id, "cell": cell, "text": text}));
            }
        }
    }
    for (field, cells) in [(FIELD, saved), (BREAKS, breaks)] {
        if !cells.is_empty() {
            top.insert(field.into(), Value::Array(cells));
        }
    }
}

/// Puts a record's styled cells back on `drawing`'s sheets, and which cells' plain text breaks inside
/// Japanese and Chinese text. A styled cell whose sheet or cell is gone, or that has plain text typed over
/// it, is left out, and so are the breaks of a text the cell no longer has: an older release changed the
/// drawing around them.
fn put_back(drawing: &mut Drawing, Taken { cells, breaks }: Taken) {
    for SavedBreaks { sheet, cell, text } in breaks {
        let Some(sheet) = drawing.sheets.iter_mut().find(|one| one.id == sheet) else { continue };
        if sheet.title_block_overrides.get(&cell) == Some(&text) {
            Arc::make_mut(sheet).title_block_breaks.insert(cell);
        }
    }
    for SavedCell { sheet, cell, content } in cells {
        let Some(sheet) = drawing.sheets.iter_mut().find(|one| one.id == sheet) else { continue };
        if fields::overridable(sheet.title_block.as_ref(), &cell) && !sheet.title_block_overrides.contains_key(&cell) {
            Arc::make_mut(sheet).title_block_content.insert(cell, content);
        }
    }
}

/// Takes the styled cells, and which cells' plain text breaks inside Japanese and Chinese text, out of a
/// record that is read as a [`Value`]: [`Taken::put_back`] gives them to the drawing read from the rest.
pub(super) fn take(record: &mut Value) -> Result<Taken> {
    let mut field = |name: &str| record.as_object_mut().and_then(|top| top.remove(name));
    let (cells, breaks) = (field(FIELD), field(BREAKS));
    Ok(Taken {
        cells: cells.map(serde_json::from_value).transpose().map_err(super::damaged)?.unwrap_or_default(),
        breaks: breaks.map(serde_json::from_value).transpose().map_err(super::damaged)?.unwrap_or_default(),
    })
}

/// What [`FIELD`] and [`BREAKS`] of a file say, not yet on the sheets.
pub(super) struct Taken {
    cells: Vec<SavedCell>,
    breaks: Vec<SavedBreaks>,
}

impl Taken {
    /// [`take`] for a record read as it streams.
    pub(super) fn from_raw(cells: Option<&RawValue>, breaks: Option<&RawValue>) -> Result<Taken> {
        Ok(Taken {
            cells: cells.map(|raw| serde_json::from_str(raw.get())).transpose().map_err(super::damaged)?.unwrap_or_default(),
            breaks: breaks.map(|raw| serde_json::from_str(raw.get())).transpose().map_err(super::damaged)?.unwrap_or_default(),
        })
    }

    pub(super) fn put_back(self, drawing: &mut Drawing) {
        put_back(drawing, self);
    }
}

/// No styled cells, so a sheet saves none.
pub(super) fn none(cells: &BTreeMap<String, RichContent>) -> bool {
    cells.is_empty()
}

#[cfg(test)]
#[path = "cell_content_tests.rs"]
mod tests;
