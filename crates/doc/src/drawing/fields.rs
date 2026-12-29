//! A title block's fields (#3875): the keys each source has, and what they read. Stateless: the
//! drawing gives its own fields, its sheets' and its newest revision's, and the caller hands in the
//! component a sheet documents with what the model says of it (its material and mass, worked out
//! by the bill of materials). A key its source doesn't have is refused when a block is given or
//! read; a value that isn't there, or is empty, shows [`MISSING`]. Each field is shown, empty or
//! lost ([`Values::state`]): lost when the sheet documents a component the design no longer has,
//! so a reader can tell the two apart while the paper shows neither as stale text. A note's field its
//! source doesn't have is refused when it is given ([`unknown_field`]), but a drawing saved with one
//! still opens: the field reads unknown. Sheet tables'
//! cells (B3) and notes read the same fields.
//!
//! - **component:** `name`, `part_number`, `description`, `revision`, `finish` (its part properties; a part with no
//!   finish property shows its free property of that name), `material`, `mass`, and `properties.<name>`
//!   (its free-text properties); `title`, what a drawing of it is called: its description, else its name (#22084);
//!   for a sheet metal part ([`SheetMetal`]), `thickness`, `sheet_rule`, `k_factor`, `bend_radius`,
//!   `flat_length` and `flat_width`, each shown only when every sheet metal body it owns gives the
//!   same value;
//! - **drawing:** `name`, `number` (its `part_number` property: the drawing's identification
//!   number; without one, the part number of the component the sheet documents, else its name),
//!   `file_name` (the name of the file the drawing is in, without its extension: its own drawing file's,
//!   else the design's; nothing until it is saved, #22084),
//!   `organization`, `author`, `project` (each its own property, else the documented component's),
//!   `language` (its language code in capitals, `EN`), `units` (the drawing's resolved primary length
//!   unit, such as `mm` or `in`), and `properties.<key>` (any of its properties);
//! - **sheet:** `name`, `number`, `count`: sheets left out of the count are neither counted nor
//!   numbered, and such a sheet shows neither; `scale`: the scale its base views share (neither a
//!   drawing nor a sheet sets a scale of its own), written `1:2`; a sheet with no base view, such as
//!   one of projected views only, shows the scale its views draw at. A sheet whose base views (or,
//!   without any, its views) differ in scale shows none, as each view then carries its own scale label;
//! - **revision:** the newest revision row's fields ([`Field`]);
//! - **prompt:** any key; a placed symbol's answers fill them ([`Values::answers`]), and anywhere
//!   else, or unanswered, a prompt shows [`MISSING`].

use std::collections::BTreeMap;

use solidcraft_geom::cell::{Content, MISSING, Part, Source};
use solidcraft_geom::date;
use solidcraft_geom::revision::{Field, RevisionRow};
use solidcraft_geom::title_block::{CellKind, TitleBlock, compact_block, default_block, iso_7200_block};

use super::Drawing;
use crate::display_units::{DecimalMarker, format_length};
use crate::{ComponentNameSplit, DocError, Metadata, Result};

const COMPONENT: [&str; 7] = ["name", "part_number", "description", "revision", "finish", "material", "mass"];
/// The component's field that titles a drawing of it: its description, or its name while it has none. Design Info and
/// a note's fields offer the two by themselves. Releases up to 0.70 don't have it, so a title block is saved with the
/// name in its place ([`super::words`]).
pub const TITLE: &str = "title";
/// A component's sheet metal fields ([`SheetMetal`]).
pub const SHEET_METAL: [&str; 6] = ["bend_radius", "flat_length", "flat_width", "k_factor", "sheet_rule", "thickness"];
/// The decimals a sheet metal length is shown with: a new dimension's.
const SHEET_DECIMALS: u8 = 2;
const DRAWING: [&str; 8] = ["name", "number", FILE_NAME, "organization", "author", "project", "language", "units"];
/// The drawing's field that names the file it is in ([`Values::file_name`]). Releases up to 0.70 don't have
/// it, so a title block is saved without it ([`super::words`]).
pub(super) const FILE_NAME: &str = "file_name";
const SHEET: [&str; 4] = ["name", "number", "count", "scale"];
/// Before a property's name: the field reads that property.
const PROPERTIES: &str = "properties.";

/// The component a sheet documents, as its fields read it.
#[derive(Clone, Copy, Debug)]
pub struct Component<'a> {
    pub name: &'a str,
    /// Its part properties.
    pub metadata: &'a Metadata,
    /// Its free-text properties (the design's own: none).
    pub properties: Option<&'a BTreeMap<String, String>>,
    /// An optional fallback from the current name for missing free-text properties.
    pub name_split: Option<&'a ComponentNameSplit>,
    /// What it is made of, as its bill of materials row would say: none when nothing is assigned.
    pub material: Option<&'a str>,
    /// Its finish as the drawing prints it: none for the one its properties name.
    pub finish: Option<&'a str>,
    /// What one of it weighs, written for the sheet: none when it can't be weighed.
    pub mass: Option<&'a str>,
    /// What its sheet metal bodies agree on: none when no field asked, or it has none.
    pub sheet_metal: Option<&'a SheetMetal>,
}

/// One sheet metal body as a component's fields read it (lengths in mm).
#[derive(Clone, Debug, PartialEq)]
pub struct SheetBody<'a> {
    /// The name of the sheet rule it was made with.
    pub rule: &'a str,
    /// The sheet's thickness, in mm.
    pub thickness: f64,
    /// The K-factor its bends unfold by (no unit), as its rule works it out.
    pub k_factor: f64,
    /// The inner radius every bend of its bend table shares: none when it has no bend, its bends
    /// differ, or its flat doesn't describe it.
    pub bend_radius: Option<f64>,
    /// Its flat pattern's extent along the flat's two axes: none when the flat doesn't describe the
    /// body (a feature the sheet can't hold changed it).
    pub flat: Option<[f64; 2]>,
}

/// What a component's sheet metal fields read, each as the sheet shows it: the value every one of
/// its sheet metal bodies gives, written the same; none when it has no such body, or they differ.
/// Lengths are in the drawing's units with a new dimension's decimals; the flat's length is its
/// longer side and its width the shorter, whichever way its axes run.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SheetMetal {
    /// The sheet thickness, a length in the drawing's units; none when the bodies differ.
    pub thickness: Option<String>,
    /// The name of the sheet rule; none when the bodies were made with different rules.
    pub sheet_rule: Option<String>,
    /// The K-factor (no unit); none when the bodies differ.
    pub k_factor: Option<String>,
    /// The inner radius all bends share, a length in the drawing's units; none when a body has
    /// no bend, bends differ in radius, or a flat doesn't describe its body.
    pub bend_radius: Option<String>,
    /// The flat pattern's longer side, a length in the drawing's units; none when the bodies'
    /// flats differ or a flat doesn't describe its body.
    pub flat_length: Option<String>,
    /// The flat pattern's shorter side, a length in the drawing's units; none as for `flat_length`.
    pub flat_width: Option<String>,
}

impl SheetMetal {
    /// What `bodies` agree on, written in `units` with decimal mark `marker` (the drawing's own,
    /// [`Drawing::decimal_marker`]).
    pub fn of(bodies: &[SheetBody], units: &str, marker: DecimalMarker) -> SheetMetal {
        let length = |mm: f64| mm.is_finite().then(|| marker.written(&format_length(mm, units, SHEET_DECIMALS)).into_owned());
        let agreed = |read: &dyn Fn(&SheetBody) -> Option<String>| {
            let mut values = bodies.iter().map(read);
            let first = values.next()??;
            values.all(|value| value.as_ref() == Some(&first)).then_some(first)
        };
        let sides = |body: &SheetBody| body.flat.filter(|[x, y]| x.is_finite() && y.is_finite()).map(|[x, y]| (x.max(y), x.min(y)));
        SheetMetal {
            thickness: agreed(&|b| length(b.thickness)),
            sheet_rule: agreed(&|b| Some(b.rule.to_string())),
            k_factor: agreed(&|b| unitless(b.k_factor).map(|k| marker.written(&k).into_owned())),
            bend_radius: agreed(&|b| b.bend_radius.and_then(length)),
            flat_length: agreed(&|b| sides(b).and_then(|(long, _)| length(long))),
            flat_width: agreed(&|b| sides(b).and_then(|(_, short)| length(short))),
        }
    }

    /// The field `key` ([`SHEET_METAL`]), when it has a value.
    fn get(&self, key: &str) -> Option<&str> {
        match key {
            "thickness" => self.thickness.as_deref(),
            "sheet_rule" => self.sheet_rule.as_deref(),
            "k_factor" => self.k_factor.as_deref(),
            "bend_radius" => self.bend_radius.as_deref(),
            "flat_length" => self.flat_length.as_deref(),
            "flat_width" => self.flat_width.as_deref(),
            _ => None,
        }
    }
}

/// A unit-less number to at most three decimals, without trailing zeros (`0.44`, `0.5`).
fn unitless(v: f64) -> Option<String> {
    if !v.is_finite() {
        return None;
    }
    let text = format!("{v:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    Some(if text == "-0" { "0".into() } else { text.into() })
}

/// The component a sheet documents, as its fields find it.
#[derive(Clone, Copy, Debug)]
pub enum Documented<'a> {
    /// The sheet documents none.
    Nothing,
    /// The sheet documents a component the design no longer has: its fields are lost.
    Gone,
    Present(Component<'a>),
}

impl<'a> Component<'a> {
    /// The finish its properties name: its part property, else its free property of that name.
    pub fn own_finish(&self) -> Option<&'a str> {
        self.metadata.finish().or_else(|| self.properties?.get("finish").map(String::as_str))
    }
}

impl<'a> Documented<'a> {
    /// The component it documents, while the design has it.
    pub fn component(self) -> Option<Component<'a>> {
        match self {
            Documented::Present(component) => Some(component),
            Documented::Nothing | Documented::Gone => None,
        }
    }
}

/// What a field reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FieldState {
    Shown(String),
    /// Its source has no value for it, or an empty one.
    Empty,
    /// Its source is gone: the sheet documents a component the design no longer has.
    Lost,
    /// Its source has no such field ([`no_field`] says why).
    Unknown,
}

/// Whether `source` has the field `key`.
pub fn has_key(source: Source, key: &str) -> bool {
    let property = key.strip_prefix(PROPERTIES).is_some_and(|name| !name.is_empty());
    match source {
        Source::Component => COMPONENT.contains(&key) || key == TITLE || SHEET_METAL.contains(&key) || property,
        Source::Drawing => DRAWING.contains(&key) || property,
        Source::Sheet => SHEET.contains(&key),
        Source::Revision => Field::ALL.iter().any(|f| f.key() == key),
        Source::Prompt => !key.is_empty(),
        Source::Row => false,
    }
}

/// Why `source` can't have the field `key`, when it can't.
pub fn no_field(source: Source, key: &str) -> Option<String> {
    (!has_key(source, key)).then(|| format!("the {} has no field `{key}`", source_name(source)))
}

/// Why `content` can't be read, when it can't: the first of its fields its source doesn't have.
pub fn unknown_field(content: &Content) -> Option<String> {
    let unknown = |part: &Part| match part {
        Part::Field { source, key, .. } => no_field(*source, key),
        Part::Text(_) => None,
    };
    content.0.iter().find_map(unknown)
}

/// Whether `block` has a text cell `name`, or a GOST frame carries the field `name`: what a
/// sheet's override may name. `gost_frame` is whether the sheet's border lays out that frame.
pub fn overridable(block: Option<&TitleBlock>, gost_frame: bool, name: &str) -> bool {
    block.is_some_and(|block| {
        block.cells.iter().any(|cell| cell.name == name && matches!(cell.kind, CellKind::Text(_)))
            || (gost_frame && solidcraft_geom::drawing_sheet::is_gost_frame_field(name))
    })
}

/// The standard block with a text cell `name`, by the name a script asks for it with (`title_block`): the
/// built-in one before the older ones. None for a cell none of them has.
pub fn standard_block_with(name: &str) -> Option<&'static str> {
    let blocks: [(&str, fn() -> TitleBlock); 3] = [("built-in", default_block), ("iso-7200", iso_7200_block), ("compact", compact_block)];
    blocks.into_iter().find(|(_, block)| overridable(Some(&block()), false, name)).map(|(called, _)| called)
}

/// Each field of `block` names a key its source has: what a sheet holds its block to.
pub fn check_block(block: &TitleBlock) -> Result<()> {
    for cell in &block.cells {
        let CellKind::Text(text) = &cell.kind else { continue };
        if let Some(why) = unknown_field(&text.content) {
            return Err(DocError::Invalid(format!("cell `{}`: {why}", cell.name)));
        }
    }
    Ok(())
}

/// A field's source as a block names it: `component`, `drawing`, `sheet` and so on.
fn source_name(source: Source) -> String {
    serde_json::to_value(source).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// What a sheet's fields read: its drawing, its place among the drawing's sheets, and the component
/// it documents.
#[derive(Clone, Copy, Debug)]
pub struct Values<'a> {
    pub drawing: &'a Drawing,
    pub sheet: usize,
    pub component: Documented<'a>,
    /// The design's length unit (such as `"mm"` or `"in"`), read when `drawing.units` follows the model.
    pub model_units: Option<&'a str>,
    /// The name of the file the drawing is in, without its extension: none until it is saved.
    pub file_name: Option<&'a str>,
    /// A placed symbol's answers to its prompts, by key: none for anything else.
    pub answers: Option<&'a BTreeMap<String, String>>,
}

impl Values<'_> {
    /// `content` as its cell shows it: text as written, each field its value or [`MISSING`].
    pub fn text(&self, content: &Content) -> String {
        let part = |part: &Part| match part {
            Part::Text(text) => text.clone(),
            Part::Field { source, key, .. } => match self.state(*source, key) {
                FieldState::Shown(value) => value,
                FieldState::Empty | FieldState::Lost | FieldState::Unknown => MISSING.into(),
            },
        };
        content.0.iter().map(part).collect()
    }

    /// What the field `key` of `source` reads.
    pub fn state(&self, source: Source, key: &str) -> FieldState {
        if !has_key(source, key) {
            return FieldState::Unknown;
        }
        match self.field(source, key) {
            Some(value) if !value.is_empty() => FieldState::Shown(value),
            _ if source == Source::Component && matches!(self.component, Documented::Gone) => FieldState::Lost,
            _ => FieldState::Empty,
        }
    }

    /// The fields of `content` that read no value ([`state`](Values::state): empty, lost or unknown),
    /// each as `source.key` (`component.part_number`): what [`text`](Values::text) shows as [`MISSING`].
    /// A revision field before the sheet's first revision row reads empty but isn't one: the drawing
    /// has no revision to show yet.
    pub fn empty_fields(&self, content: &Content) -> Vec<String> {
        let unrevised = self.newest().is_none();
        let empty = |part: &Part| match part {
            Part::Field { source: Source::Revision, .. } if unrevised => None,
            Part::Field { source, key, .. } => {
                (!matches!(self.state(*source, key), FieldState::Shown(_))).then(|| format!("{}.{key}", source_name(*source)))
            }
            Part::Text(_) => None,
        };
        content.0.iter().filter_map(empty).collect()
    }

    /// The newest revision row in the sheet's scope: the drawing's, or the sheet's own once rows are
    /// per sheet.
    fn newest(&self) -> Option<&RevisionRow> {
        let d = self.drawing;
        let scope = if d.revisions.per_sheet { Some(d.sheets.get(self.sheet)?.id) } else { None };
        d.revisions.newest(scope)
    }

    /// The author of the design or drawing: its own `author` property, else the documented
    /// component's.
    fn author(&self) -> Option<String> {
        self.drawing
            .properties
            .text("author")
            .or_else(|| self.component.component().and_then(|c| c.metadata.text("author")))
            .map(str::to_string)
    }

    /// The developer printed in GOST 2.104's "Разраб.": the newest revision's designer, else the
    /// author of the drawing or documented model. Generic revision fields read only their row.
    pub fn gost_developer(&self) -> Option<String> {
        self.newest()
            .and_then(|row| row.field("designer"))
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .or_else(|| self.author())
    }

    /// The field `key` of `source`, when it has a value.
    fn field(&self, source: Source, key: &str) -> Option<String> {
        let d = self.drawing;
        let property = |metadata: &Metadata| key.strip_prefix(PROPERTIES).and_then(|name| metadata.text(name)).map(str::to_string);
        match source {
            Source::Drawing => match key {
                "name" => Some(d.name.clone()),
                // Without its own, the drawing takes the documented component's: its part number
                // (else its name), and the project, author and organisation of its properties.
                "number" => {
                    let c = self.component.component();
                    d.properties.part_number().or_else(|| c.and_then(|c| c.metadata.part_number())).or(c.map(|c| c.name)).map(str::to_string)
                }
                "author" => self.author(),
                "organization" | "project" => {
                    d.properties.text(key).or_else(|| self.component.component().and_then(|c| c.metadata.text(key))).map(str::to_string)
                }
                FILE_NAME => self.file_name.map(str::to_string),
                "language" => Some(d.language.to_uppercase()),
                "units" => match &d.units {
                    super::Units::Fixed { unit } => Some(unit.clone()),
                    super::Units::FollowModel => self.model_units.map(str::to_string),
                },
                _ => property(&d.properties),
            },
            Source::Sheet => {
                let sheet = d.sheets.get(self.sheet)?;
                if key == "scale" {
                    return d.sheet_scale(sheet.id).map(|s| d.decimal_marker().written(&s.to_string()).into_owned());
                }
                if sheet.excluded.count {
                    return (key == "name").then(|| sheet.name.clone());
                }
                let counted = |s: &&std::sync::Arc<super::Sheet>| !s.excluded.count;
                match key {
                    "name" => Some(sheet.name.clone()),
                    "number" => Some((d.sheets.iter().take(self.sheet).filter(counted).count() + 1).to_string()),
                    "count" => Some(d.sheets.iter().filter(counted).count().to_string()),
                    _ => None,
                }
            }
            // A date in the drawing's format (#22084), other fields as typed.
            Source::Revision if key == "date" => self.newest()?.field(key).map(|text| date::shown(text, d.dates).into_owned()),
            Source::Revision => self.newest()?.field(key).map(str::to_string),
            Source::Component => {
                let c = self.component.component()?;
                match key {
                    "name" => Some(c.name.to_string()),
                    TITLE => c.metadata.text(crate::metadata::DESCRIPTION).or(Some(c.name)).map(str::to_string),
                    // What its bodies are made of, else the material its properties name.
                    "material" => c.material.or_else(|| c.metadata.text(crate::metadata::MATERIAL)).map(str::to_string),
                    "mass" => c.mass.map(str::to_string),
                    "part_number" | "description" | "revision" => c.metadata.text(key).map(str::to_string),
                    _ if SHEET_METAL.contains(&key) => c.sheet_metal?.get(key).map(str::to_string),
                    "finish" => c.finish.or_else(|| c.own_finish()).map(str::to_string),
                    _ => {
                        let property = key.strip_prefix(PROPERTIES)?;
                        c.properties
                            .and_then(|properties| properties.get(property))
                            .map(String::as_str)
                            .or_else(|| c.name_split?.property(c.name, property))
                            // A part property of that name (the design's own finish, say).
                            .or_else(|| c.metadata.text(property))
                            .map(str::to_string)
                    }
                }
            }
            Source::Prompt => self.answers?.get(key).cloned(),
            Source::Row => None,
        }
    }
}

#[cfg(test)]
#[path = "fields_tests.rs"]
mod tests;
