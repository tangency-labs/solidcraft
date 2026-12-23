//! Design Info's rows (#19012): every field a sheet's text can read, by group, each as the token a
//! pick inserts (`{component.part_number}`, `{parameter.Width}`: [`field_token`]) and what it reads
//! now, by the same [`Values`] a sheet's text is read, so a row never says what its field on paper
//! doesn't. The title block's window offers them.
//!
//! The words here are keys, not text: the window translates each [`InfoGroup`] and shows the rows in
//! its own list.
//!
//! A parameter renamed in a design renames the parameter fields of the drawings it holds, as the
//! rename does every formula naming it ([`Drawing::rename_parameter_fields`]).

use std::collections::BTreeSet;
use std::sync::Arc;

use solidcraft_geom::cell::{Content, Part, Source};
use solidcraft_geom::revision::Field;
use solidcraft_geom::title_block::CellKind;

use super::Drawing;
use super::dimension::{text_reads_parameter, text_with_parameter_renamed};
use super::fields::{COMPONENT, DRAWING, Documented, FieldState, ParamGroup, SHEET, SHEET_METAL, Values};
pub use super::fields::{field_token, parse_field_token};
use super::rich_content::RichContent;
use super::symbol::Piece;

/// A group of Design Info's rows, in the order they show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum InfoGroup {
    /// The design's properties: the fields of the component the sheet documents (the design itself,
    /// on a drawing of it) and its free properties.
    Design,
    /// The drawing's fields and properties.
    Drawing,
    /// The sheet's.
    Sheet,
    /// The newest revision's.
    Revision,
    /// The design's parameters, by what made them.
    Parameter(ParamGroup),
}

/// One row: its group, the token a pick inserts, and what the field reads now (empty when nothing).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InfoRow {
    pub group: InfoGroup,
    pub token: String,
    pub value: String,
}

/// Every field `values`' sheet can read, as Design Info lists it ([`InfoGroup`]'s order, each once).
/// A sheet that documents no component offers no component fields; sheet metal fields only for a
/// sheet metal part; parameters only when the caller read the design's.
pub fn info_rows(values: &Values) -> Vec<InfoRow> {
    let mut rows = Vec::new();
    let mut add = |group: InfoGroup, source: Source, key: &str| {
        let value = match values.state(source, key) {
            FieldState::Shown(value) => value,
            FieldState::Empty | FieldState::Lost | FieldState::Unknown => String::new(),
        };
        rows.push(InfoRow { group, token: field_token(source, key), value });
    };
    if let Documented::Present(component) = values.component {
        for key in COMPONENT {
            add(InfoGroup::Design, Source::Component, key);
        }
        if component.sheet_metal.is_some() {
            for key in SHEET_METAL {
                add(InfoGroup::Design, Source::Component, key);
            }
        }
        // Its free properties, and its part properties no field above already shows.
        let free = component.properties.into_iter().flat_map(|properties| properties.keys().map(String::as_str));
        let part = component.metadata.texts().map(|(key, _)| key).filter(|key| !COMPONENT.contains(key));
        let names: BTreeSet<&str> = free.chain(part).collect();
        for name in names {
            add(InfoGroup::Design, Source::Component, &format!("properties.{name}"));
        }
    }
    for key in DRAWING {
        add(InfoGroup::Drawing, Source::Drawing, key);
    }
    let drawing = values.drawing;
    // Its properties no field above already shows (`number` is its part number).
    let shown = |key: &str| DRAWING.contains(&key) || key == "part_number";
    for (key, _) in drawing.properties.texts().filter(|(key, _)| !shown(key)) {
        add(InfoGroup::Drawing, Source::Drawing, &format!("properties.{key}"));
    }
    for key in SHEET {
        add(InfoGroup::Sheet, Source::Sheet, key);
    }
    for field in Field::ALL {
        add(InfoGroup::Revision, Source::Revision, field.key());
    }
    if let Some(parameters) = values.parameters {
        for group in [ParamGroup::User, ParamGroup::Sketch, ParamGroup::Feature, ParamGroup::Driven] {
            for parameter in parameters.iter().filter(|p| p.group == group) {
                add(InfoGroup::Parameter(group), Source::Parameter, &parameter.name);
            }
        }
    }
    rows
}

/// Whether `content` reads the parameter `name`.
fn names(content: &Content, name: &str) -> bool {
    content.0.iter().any(|part| matches!(part, Part::Field { source: Source::Parameter, key, .. } if key == name))
}

/// The parameter fields of `content` that read `old` read `new`: how many.
fn rename(content: &mut Content, old: &str, new: &str) -> usize {
    let mut renamed = 0;
    for part in &mut content.0 {
        if let Part::Field { source: Source::Parameter, key, .. } = part
            && key == old
        {
            *key = new.to_string();
            renamed += 1;
        }
    }
    renamed
}

/// [`names`] and [`rename`] for styled content: a note's, or what is typed over a cell.
fn styled_names(content: &RichContent, name: &str) -> bool {
    content.has_field(|source, key| source == Source::Parameter && key == name)
}

fn styled_rename(content: &mut RichContent, old: &str, new: &str) -> usize {
    content.rename_fields(|source, key| {
        let reads = source == Source::Parameter && key == old;
        if reads {
            *key = new.to_string();
        }
        reads
    })
}

impl Drawing {
    /// Whether any of its texts reads the parameter `name`.
    pub fn reads_parameter(&self, name: &str) -> bool {
        let blocks = self.sheets.iter().filter_map(|sheet| sheet.title_block.as_ref()).flat_map(|block| &block.cells);
        blocks.filter_map(|cell| if let CellKind::Text(text) = &cell.kind { Some(&text.content) } else { None }).any(|c| names(c, name))
            || self.sheets.iter().flat_map(|sheet| sheet.title_block_content.values()).any(|content| styled_names(content, name))
            || self.notes.iter().any(|note| styled_names(&note.content, name))
            || self
                .dimensions
                .iter()
                .filter_map(|d| d.override_text.as_deref())
                .chain(self.pitch_text.as_deref())
                .any(|t| text_reads_parameter(t, name))
            || self.symbols.iter().flat_map(|symbol| &symbol.pieces).any(|piece| matches!(piece, Piece::Text { content, .. } if names(content, name)))
    }

    /// The parameter `old` renamed `new` in the design: each of its texts that reads `old` (a title
    /// block's cell, a note, a dimension's text, a symbol's) reads `new`, as each formula naming it does. How many
    /// fields changed. A record that reads no such field is left as it is (it stays shared).
    pub fn rename_parameter_fields(&mut self, old: &str, new: &str) -> usize {
        let mut renamed = 0;
        for sheet in &mut self.sheets {
            let reads = sheet
                .title_block
                .as_ref()
                .is_some_and(|block| block.cells.iter().any(|cell| matches!(&cell.kind, CellKind::Text(text) if names(&text.content, old))));
            if reads && let Some(block) = &mut Arc::make_mut(sheet).title_block {
                for cell in &mut block.cells {
                    if let CellKind::Text(text) = &mut cell.kind {
                        renamed += rename(&mut text.content, old, new);
                    }
                }
            }
        }
        for sheet in self.sheets.iter_mut().filter(|sheet| sheet.title_block_content.values().any(|content| styled_names(content, old))) {
            for content in Arc::make_mut(sheet).title_block_content.values_mut() {
                renamed += styled_rename(content, old, new);
            }
        }
        for note in self.notes.iter_mut().filter(|note| styled_names(&note.content, old)) {
            renamed += styled_rename(&mut Arc::make_mut(note).content, old, new);
        }
        let reads = |text: &Option<String>| text.as_deref().is_some_and(|text| text_reads_parameter(text, old));
        let mut follow = |text: &mut Option<String>| {
            if let Some(text) = text {
                let (now, times) = text_with_parameter_renamed(text, old, new);
                *text = now;
                renamed += times;
            }
        };
        for dimension in self.dimensions.iter_mut().filter(|dimension| reads(&dimension.override_text)) {
            follow(&mut Arc::make_mut(dimension).override_text);
        }
        if reads(&self.pitch_text) {
            follow(&mut self.pitch_text);
        }
        let reads = |piece: &Piece| matches!(piece, Piece::Text { content, .. } if names(content, old));
        for symbol in self.symbols.iter_mut().filter(|symbol| symbol.pieces.iter().any(reads)) {
            for piece in &mut Arc::make_mut(symbol).pieces {
                if let Piece::Text { content, .. } = piece {
                    renamed += rename(content, old, new);
                }
            }
        }
        renamed
    }
}

#[cfg(test)]
#[path = "design_info_tests.rs"]
mod tests;
