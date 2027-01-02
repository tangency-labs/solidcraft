//! A drawing (#3890): sheets of paper that draw a design. A drawing lives in the file of the design
//! it draws ([`Document::drawings`](crate::Document::drawings)): a design container keeps each in
//! its own entry, a plain JSON design inline. Each is a record of its own family,
//! `"format": "solidcraft-drawing/N"`, versioned by the same code as designs ([`DRAWING`]), so a
//! change to the record is a drawing change, not a design one.
//!
//! - Each drawing has an **id**, unique among its design's drawings, and a design lists its
//!   drawings by name, then id ([`in_design`]): nothing to merge when two people add drawings.
//! - **Sources** are the designs it draws, by id: the design it is in (at most one source, with no
//!   path) and other design files, each by its path ([`Source::path`]), at most [`MAX_SOURCES`] in
//!   all. What a design was when the drawing last saw it is not saved here.
//! - **Sheets**: the paper, a copy of its drawing border and of its title block with the text typed
//!   over its cells' values, the resolution its pictures are rendered at, the component it
//!   documents, and whether it is left out of the sheet count or of printing. The border and the
//!   block are copies of what they were made with, never names, so a later built-in never changes a
//!   saved drawing.
//! - **Units** follow each view's design or are one length unit for the whole drawing. The
//!   **language** is the content's, a BCP 47 tag chosen when the drawing is made, whatever the
//!   interface's is. **Properties** follow [`Metadata`]'s rules.
//! - The **font** its text is set in: a font family's name, never a file, so the drawing travels
//!   (none: the built-in font; [`solidcraft_sketch::check_family`]).
//! - **Views** of its designs on its sheets, base and projected ([`view`]), and the **projection**
//!   (first or third angle) every projected view follows.
//! - **Dimensions** on its views, each measuring named corners or edges of the view's model
//!   ([`dimension`]).
//! - **Sketches** authored on sheets, in paper millimetres, stored with the shared sketch payload
//!   ([`SheetSketch`]) and independent of every model sketch and view scale.
//! - **Balloons** on its views, each pointing at a placed part by a named edge of it ([`balloon`]).
//! - **Images** on its sheets, each file kept once however many places it sits ([`image`]).
//! - **Tables** on its sheets: parts lists and revision tables ([`table`]).
//! - **Centre marks and lines** on views, attached to named model references ([`centre_mark`],
//!   [`centre_line`]), and pitch circles through several holes ([`centre_circle`]), drawn in the
//!   drawing's centre style ([`centre_mark::CentreStyle`]); automatic ones in the kinds and sizes the
//!   drawing's rule takes ([`auto_marks::AutoCentres`]).
//! - **Revisions**: one revision record for the whole drawing ([`RevisionRecord`]), its rows in the
//!   order they were added, the newest last.
//! - **Weld symbols** on its views, each pointing at a named edge or curved face outline ([`weld`]).
//!
//! The rules, which every later kind of record (views, annotations, tables) keeps too:
//! - Every object has an id of [`crate::ids`]: random, so objects added side by side never take
//!   the same one, and written as 13 characters of base32. No two objects share an id, and a run
//!   never gives a removed object's id again ([`Drawing::allocate_id`]).
//! - Every reference between records is an id and must resolve: a file with one that doesn't is
//!   damaged and refused, never patched.
//! - 1 to [`MAX_SHEETS`] sheets; names of 1 to [`MAX_NAME_BYTES`] bytes.
//! - Nothing derived is saved, and a drawing always saves as the same bytes: fields in their
//!   order, maps sorted, and lists of records in a fixed order (sheets as arranged; sources and
//!   later records by id), never the order they were added in. Records listed by id read in that
//!   order whatever order a file lists them in: the order means nothing, so it is never damage.
//! - A later change to the record is one file in `src/drawing/format/pending/` (its README).
//!
//! [`Drawing::from_json`] reads a drawing in this order: at most [`MAX_DRAWING_BYTES`] of text,
//! the family's format check, every number in range, the upgrade, the typed record with its views,
//! dimensions, balloons, images and notes by id, then [`Drawing::validate`] and each image's file
//! ([`Drawing::read_image_files`]); [`Drawing::from_value`] the same from the format check on.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use cad_values::Vec2;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use solidcraft_geom::Aabb2;
use solidcraft_geom::cell::{PaperText, Projection};
use solidcraft_geom::date::DateFormat;
use solidcraft_geom::drawing_sheet::{self, DrawingBorderProfile, Margins, SheetLayout};
use solidcraft_geom::drawing_view::Scale;
use solidcraft_geom::paper::annotate::EndStyle;
use solidcraft_geom::paper::line::{LayerColours, LineGroup, LineWeights, Pens};
use solidcraft_geom::revision::{RevisionRecord, Tag};
use solidcraft_geom::title_block::{TitleBlock, TitleBlockLayout};

use crate::display_units::{AlternateUnit, DecimalMarker, NumberFormat, unit_scale};
use crate::drafting_profile::DraftingProfile;
use crate::format::{CheckNumbers as _, DRAWING};
use crate::ids::{self, IdSource};
use crate::{DocError, Metadata, Result, expr};

pub mod auto_marks;
pub mod balloon;
pub mod by_id;
pub mod centre_circle;
pub mod centre_line;
pub mod centre_mark;
pub mod coverage;
pub mod cutting_line;
pub mod dimension;
pub mod fields;
mod fill;
pub mod flat_ref;
pub mod fold;
pub mod gdt;
pub mod hardware_callout;
pub mod hatch;
pub mod hole_callout;
pub mod image;
pub mod joint_types;
pub mod length_format;
pub mod line_maths;
pub mod measure;
mod moved;
mod newer;
pub mod note;
pub mod projection_symbol;
pub mod remade;
pub mod sheet_set;
mod sketch;
pub mod symbol;
pub mod table;
pub mod template;
pub mod thread_lines;
pub mod view;
pub mod weld;
pub mod words;

pub use fill::{
    FillPaint, FillRegionStatus, MAX_FILL_REGION_PIECES, MAX_FILLED_SKETCHES, MAX_PATTERN_SNAPSHOTS, MAX_SKETCH_FILLS, PatternSnapshot,
    ResolvedSketchFill, SheetFillProfile, SheetFillProfiles, SketchFill,
};
pub use newer::NewerDrawing;
pub use sketch::{MAX_SHEET_SKETCHES, MAX_SHEET_SPLINE_DEGREE, Owner, SheetSketch, SketchWeights, SolvedSheetSketch};

use balloon::Balloon;
use by_id::ById;
use centre_circle::CentreCircle;
use centre_line::CentreLine;
use centre_mark::{CentreMark, CentreStyle};
use dimension::{Dimension, DimensionSpacing};
use image::{ImageFile, SheetImage};
use length_format::LengthFormat;
use note::{Anchor, Note};
use symbol::{PlacedSymbol, Symbol};
use table::SheetTable;
use view::{CutOnly, HatchedSection, View, ViewLetters};

/// The most drawings a design may hold.
pub const MAX_DRAWINGS: usize = 1000;
/// The most designs a drawing may draw.
pub const MAX_SOURCES: usize = 64;
/// The most sheets a drawing may have.
pub const MAX_SHEETS: usize = 1000;
/// The longest name of a drawing or a sheet, in bytes.
pub const MAX_NAME_BYTES: usize = 256;
/// The longest language tag: what RFC 5646 asks every reader to take (§4.4.1).
pub const MAX_LANGUAGE_CHARS: usize = 35;
/// The largest drawing read, as JSON text.
pub const MAX_DRAWING_BYTES: usize = 16 << 20;
/// The resolution a sheet's pictures (its shaded views) are rendered at unless it says, in dots
/// per inch.
pub const DEFAULT_DPI: f64 = 300.0;
/// The lowest resolution a sheet may ask for.
pub const MIN_DPI: f64 = 25.0;
/// The highest resolution a sheet may ask for.
pub const MAX_DPI: f64 = 2400.0;
/// The height a dimension's capitals are set at on paper, in millimetres, unless the drawing sets
/// another ([`Drawing::text_height`]) or the dimension does ([`dimension::Dimension::text_height`]).
pub const DEFAULT_TEXT_MM: f64 = 3.5;
/// The heights a drawing's text may be set at, in millimetres on paper.
pub const TEXT_HEIGHT_MM: std::ops::RangeInclusive<f64> = 1.0..=50.0;

/// When a drawing's views follow what they draw.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Updates {
    /// As it changes.
    #[default]
    Automatic,
    /// When asked (`drawing.update`): until then each view shows its last lines, out of date.
    Deferred,
}

/// A drawing: its sheets and the designs they draw.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Drawing {
    /// `solidcraft-drawing/N`: the format this build writes, whatever the file said.
    pub format: String,
    /// The changes of `format` this drawing has while they are pending
    /// ([`Family::pending_names`](crate::format::Family::pending_names)). Empty, and not saved,
    /// otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub format_pending: Vec<String>,
    /// Unique among its design's drawings: a design container's entry for it is named by it.
    #[serde(with = "crate::ids")]
    pub id: u64,
    pub name: String,
    /// The designs the drawing draws, by id ([`Source`]).
    pub sources: Vec<Source>,
    /// The drawing's properties and other tools' data, kept as they are, behind an `Arc` as the
    /// sheets are, so an undo step shares them while they don't change.
    #[serde(default, skip_serializing_if = "no_properties")]
    pub properties: Arc<Metadata>,
    #[serde(default)]
    pub units: Units,
    /// The drawing's own copy of a drafting profile, if specified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drafting_profile: Option<DraftingProfile>,
    /// How a dimension writes its length: a decimal, or fractional inches where the unit is the
    /// inch. Saved only when it isn't the decimal.
    #[serde(default, skip_serializing_if = "LengthFormat::is_default")]
    pub length_format: LengthFormat,
    /// Whether a dimension writes the unit after its length, as `80 mm`. An angle keeps its degree
    /// sign. Saved only when it does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub show_units: bool,
    /// The second unit its dimensions' lengths show after or under the first (#22084), unless a
    /// dimension chooses its own; none by default. Saved only when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternate_unit: Option<AlternateUnit>,
    /// How it shows a day, a revision's date (#22084): ISO 8601 (`2026-12-21`) unless it chooses
    /// another. The drawing's own, apart from its profile: a day is read the same whichever standard
    /// the numbers follow. One saved before this field keeps the order its computer writes dates in
    /// ([`DateFormat::Computer`], set as it opens). Saved only when it isn't ISO.
    #[serde(default, skip_serializing_if = "DateFormat::is_iso")]
    pub dates: DateFormat,
    /// It was saved before the words and numbers SolidCraft gives a sheet followed the drawing
    /// (#19884), so those it doesn't hold as text print as they did: a part nobody named and a bend's
    /// direction in English, and its mass, its scale, its quantities and its callouts with a point,
    /// whatever its language and profile ([`Drawing::words_language`], [`Drawing::decimal_marker`]).
    /// Until its language or its profile is set again. Saved only when it does.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prints_as_saved: bool,
    /// First or third angle: what every projected view shows, and the title block's symbol.
    #[serde(default)]
    pub projection: Projection,
    /// When its views follow a changed model. Saved only when deferred.
    #[serde(default, skip_serializing_if = "follows_at_once")]
    pub updates: Updates,
    /// The language of the drawing's content, a BCP 47 tag (`en-GB`).
    pub language: String,
    /// The font family its text is set in, by name; empty: the built-in font.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub font: String,
    /// The ISO 128 line group its lines are drawn in, unless a sheet or a view chooses another
    /// ([`Drawing::resolve_view`]). Always written, so a later default can't change an old drawing.
    #[serde(default)]
    pub line_group: LineGroup,
    /// The line weights it sets by layer (#25625), over its line group's widths: a sheet may set its
    /// own over them ([`Drawing::sheet_pens`]). Saved only when it sets one, so a template carries
    /// them into every drawing made from it.
    #[serde(default, skip_serializing_if = "LineWeights::is_empty")]
    pub line_weights: LineWeights,
    /// The colours it sets by layer (#33220), over a person's own and SolidCraft's, on the sheet page
    /// and in a file that shows its kinds of line in colour. Saved only when it sets one, so a template
    /// carries them into every drawing made from it.
    #[serde(default, skip_serializing_if = "LayerColours::is_empty")]
    pub line_colours: LayerColours,
    /// The height of a dimension's capitals on paper, in millimetres, unless the dimension sets its
    /// own ([`dimension::Dimension::text_height`]); a note's height is its own ([`note::Note::cap_mm`]).
    /// Always written, so a later default can't change an old drawing.
    #[serde(default = "default_text_mm")]
    pub text_height: f64,
    /// Whether its views draw tangent edges unless a view chooses ([`Drawing::resolve_view`]). None:
    /// the built-in default, hide. Saved only when chosen, so a template can carry the choice into
    /// every drawing made from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tangent_edges: Option<crate::drawing_view::TangentEdges>,
    /// How its centre marks and lines are drawn ([`Drawing::centre_style`]). None: the default,
    /// today's look. Saved only when set, so a drawing with none saves as before, and a template can
    /// carry a style into every drawing made from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub centre_style: Option<CentreStyle>,
    /// The text a new pitch circle dimension starts with ([`Drawing::pitch_text`]), copied into it so
    /// each one's text stays its own. None: the default, `{value} PCD`. Saved only when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pitch_text: Option<String>,
    /// Which automatic centre marks and lines its views draw, and whether new views start with them
    /// ([`Drawing::auto_centres`]). None: the default, what every drawing drew before. Saved only when
    /// set, so a drawing with none saves as before, and a template can carry a rule into every drawing
    /// made from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_centres: Option<auto_marks::AutoCentres>,
    /// How far a new dimension sits from what it measures ([`Drawing::dimension_spacing`]). None: the
    /// default, the 10 mm every new dimension has always taken. Saved only when set, so a drawing with
    /// none saves as before, and a template can carry a spacing into every drawing made from it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dimension_spacing: Option<DimensionSpacing>,
    /// How its views' letters are given ([`Drawing::give_letter`]). Saved only when it isn't the default.
    #[serde(default, skip_serializing_if = "ViewLetters::is_default")]
    pub view_letters: ViewLetters,
    /// In order, each behind its own `Arc`, so an undo step shares every sheet it didn't change.
    pub sheets: Vec<Arc<Sheet>>,
    /// By id ([`Drawing::add_views`]), each behind its own `Arc`, as the sheets are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<Arc<View>>,
    /// Section views that hatch thin faces. Keeping their ids outside the view records lets
    /// older readers draw every section and preserve the choice as a single unknown field.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub thin_section_hatches: BTreeSet<HatchedSection>,
    /// Section views that show their cut faces alone, and where each puts them ([`CutOnly`]). Kept
    /// outside the view records as the thin faces are: an older reader draws the whole section.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub cut_only_sections: BTreeMap<HatchedSection, CutOnly>,
    /// By id ([`Drawing::add_dimensions`]), each behind its own `Arc`, as the views are.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dimensions: Vec<Arc<Dimension>>,
    #[serde(default, skip_serializing_if = "ById::is_empty")]
    pub balloons: ById<Balloon>,
    /// The image files, once each however many places they sit.
    #[serde(default, skip_serializing_if = "ById::is_empty")]
    pub images: ById<ImageFile>,
    /// Where they sit on the sheets.
    #[serde(default, skip_serializing_if = "ById::is_empty")]
    pub sheet_images: ById<SheetImage>,
    /// The saved tables on its sheets: parts lists and revision tables.
    #[serde(default, skip_serializing_if = "ById::is_empty")]
    pub tables: ById<SheetTable>,
    /// The notes on its sheets and in its views.
    #[serde(default, skip_serializing_if = "ById::is_empty")]
    pub notes: ById<Note>,
    /// Manually placed centre marks, by id, each attached to a view's model edge.
    #[serde(default, skip_serializing_if = "ById::is_empty")]
    pub centre_marks: ById<CentreMark>,
    /// Manual centre lines, by id.
    #[serde(default, skip_serializing_if = "ById::is_empty")]
    pub centre_lines: ById<CentreLine>,
    /// Pitch circles through several holes, by id.
    #[serde(default, skip_serializing_if = "ById::is_empty")]
    pub centre_circles: ById<CentreCircle>,
    /// The symbols of its own it places: each made once, however many places it sits.
    #[serde(default, skip_serializing_if = "ById::is_empty")]
    pub symbols: ById<Symbol>,
    /// Where its symbols sit: each on a sheet, a view or a view's model, as a note is.
    #[serde(default, skip_serializing_if = "ById::is_empty")]
    pub placed_symbols: ById<PlacedSymbol>,
    /// ISO or ASME for its dimensions and GD&T, once chosen, or kept when its paper changed
    /// ([`Drawing::gdt_standard_in_use`], [`Drawing::keep_standard`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gdt_standard: Option<solidcraft_geom::gdt::Standard>,
    /// Its feature control frames, by id ([`gdt`]).
    #[serde(default, skip_serializing_if = "ById::is_empty")]
    pub feature_frames: ById<gdt::FeatureFrame>,
    /// Its datum features, by id ([`gdt`]).
    #[serde(default, skip_serializing_if = "ById::is_empty")]
    pub datum_features: ById<gdt::DatumFeature>,
    /// Its weld symbols, by id ([`weld`]).
    #[serde(default, skip_serializing_if = "ById::is_empty")]
    pub weld_annotations: ById<weld::WeldAnnotation>,
    /// Behind an `Arc` as the sheets are, so an undo step shares it while it doesn't change.
    #[serde(default, skip_serializing_if = "no_revisions")]
    pub revisions: Arc<RevisionRecord>,
    /// Authored sheet sketches, ordered by id on disk, with their original paper-mm payload.
    #[serde(default, skip_serializing_if = "Vec::is_empty", serialize_with = "sketch::serialize_sorted")]
    pub sketches: Vec<Arc<SheetSketch>>,
    /// Exact whole-profile fills, with last admitted regions retained on loss.
    #[serde(default, skip_serializing_if = "Vec::is_empty", serialize_with = "fill::serialize_fills")]
    pub fills: Vec<Arc<SketchFill>>,
    /// Imported or original pattern snapshots; names need not be unique.
    #[serde(default, skip_serializing_if = "Vec::is_empty", serialize_with = "fill::serialize_patterns")]
    pub patterns: Vec<Arc<PatternSnapshot>>,
    /// Set when a newer SolidCraft saved the file this came from.
    #[serde(skip)]
    pub newer_file: Option<Arc<NewerDrawing>>,
    /// Repairs made while opening this drawing, prefixed with the sheet name.
    #[serde(skip)]
    pub load_warnings: Vec<String>,
}

/// The fields a drawing's record has: anything else in a file is a newer build's.
const RECORD_FIELDS: &[&str] = &[
    "format",
    "format_pending",
    "id",
    "name",
    "sources",
    "properties",
    "units",
    "drafting_profile",
    "length_format",
    "show_units",
    "alternate_unit",
    "dates",
    "prints_as_saved",
    words::FIELD,
    "projection",
    "updates",
    "language",
    "font",
    "line_group",
    "line_weights",
    "line_colours",
    "text_height",
    "tangent_edges",
    "centre_style",
    "pitch_text",
    "auto_centres",
    "dimension_spacing",
    "view_letters",
    "sheets",
    "views",
    "thin_section_hatches",
    "cut_only_sections",
    "dimensions",
    "balloons",
    "images",
    "sheet_images",
    "sketches",
    "fills",
    "patterns",
    "tables",
    "notes",
    "centre_marks",
    "centre_lines",
    "centre_circles",
    "symbols",
    "placed_symbols",
    "gdt_standard",
    "feature_frames",
    "datum_features",
    "weld_annotations",
    "revisions",
    // Where image files, placements and logos are set aside (`image::set_aside`).
    "image_files",
    "placed_images",
    "logo_cells",
];

/// A design the drawing draws: the design the drawing is in (no `path`), or another design file.
/// Views, sheets and tables name it by its id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    #[serde(with = "crate::ids")]
    pub id: u64,
    /// The design file: whole in memory; in a file relative to the folder of the design the
    /// drawing is in, with `/` (whole when the two share no root), as a component link keeps its
    /// file. `None`: the design the drawing is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
}

/// A source's path: not empty, not only spaces, without control characters. Its length is
/// bounded by the drawing's only, as a component link's is: a design deep in folders makes it long.
pub fn check_source_path(path: &str) -> Result<()> {
    require(!path.trim().is_empty() && !path.chars().any(char::is_control), || {
        "a source's path is not empty, not only spaces, without control characters".into()
    })
}

/// The length unit a drawing gives its measurements in.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Units {
    /// Each view's design's own units.
    #[default]
    FollowModel,
    /// One length unit for the whole drawing, by its name in [`expr::UNITS`] (`mm`, `in`).
    Fixed { unit: String },
}

/// One sheet of a drawing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sheet {
    #[serde(with = "crate::ids")]
    pub id: u64,
    pub name: String,
    /// The paper: its size and the way it lies.
    pub sheet: drawing_sheet::Sheet,
    /// A copy of the drawing border's profile (`None`: no drawing border).
    pub border: Option<DrawingBorderProfile>,
    /// A copy of its title block's definition (`None`: no title block), on the drawing border's
    /// lower-right corner, so only a sheet with a border has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_block: Option<TitleBlock>,
    /// Text shown in place of a title block cell's value, by the cell's name: the value is still
    /// worked out, so it can be shown beside it. Typed text, or a built-in message that prints in the
    /// drawing's language (a built-in template's note and document type, #19884).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub title_block_overrides: BTreeMap<String, PaperText>,
    /// The resolution its pictures (its shaded views) are rendered at, in dots per inch.
    #[serde(default = "default_dpi")]
    pub dpi: f64,
    /// The scale its views draw at, each that has none of its own ([`Drawing::resolve_view`]): with
    /// none, each base and flat pattern view on it has its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scale: Option<Scale>,
    /// The component the sheet documents, which its title block reads.
    pub documents: Option<SheetComponent>,
    #[serde(default)]
    pub excluded: Excluded,
    /// Its own line group: none follows the drawing's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_group: Option<LineGroup>,
    /// How its dimension lines, leaders and balloons' leaders end, unless a dimension sets its own:
    /// none is a filled arrow, as every drawing had before end styles.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terminator: Option<EndStyle>,
    /// It was laid out before ASME's border had 6 mm zone labels, so it keeps its border as saved,
    /// whatever zones the drawing's profile gives, until a standard or profile is set again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub saved_zones: bool,
    /// Its own line weights, layer by layer over the drawing's: a layer it doesn't set follows the drawing.
    #[serde(default, skip_serializing_if = "LineWeights::is_empty")]
    pub line_weights: LineWeights,
}

/// A component of one of the drawing's designs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SheetComponent {
    /// The [`Source`]'s id.
    #[serde(with = "crate::ids")]
    pub source: u64,
    /// The component's id in that design, as the design writes it (0: the design itself).
    pub component: u64,
}

impl SheetComponent {
    /// A template parts list waiting for the design chosen when a drawing is created.
    /// Only a drawing with no sources can carry this value on a parts list.
    pub const UNBOUND: Self = Self { source: 0, component: 0 };
}

/// What a sheet is left out of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Excluded {
    /// The sheet count ("sheet 2 of 3" on the other sheets).
    pub count: bool,
    /// Printing and exporting every sheet.
    pub print: bool,
}

impl Sheet {
    /// Where the sheet's drawing goes, in paper millimetres: inside its drawing border, or the
    /// whole paper when it has none. Nothing on a sheet is saved against its border, so a change
    /// of paper regrows the border and its zones by itself.
    pub fn drawing_space(&self) -> Result<Aabb2> {
        match &self.border {
            Some(border) => Ok(border.layout(&self.sheet).map_err(from_sheet)?.drawing_border),
            None => Ok(Aabb2 { min: Vec2::ZERO, max: self.sheet.size_mm().map_err(from_sheet)? }),
        }
    }

    /// Where its title block sits, in paper millimetres (none without one), once its drawing border
    /// and the block on it lay out on the paper: the rule a sheet is held to, as drawing them uses it.
    pub fn title_block_outline(&self) -> Result<Option<Aabb2>> {
        Ok(self.title_block_layout()?.map(|layout| layout.outline))
    }

    /// Its title block laid out on its drawing border (none without a block): each cell's place.
    pub fn title_block_layout(&self) -> Result<Option<TitleBlockLayout>> {
        self.title_block_on(self.border_layout()?.as_ref())
    }

    /// The border layout used for this sheet's drawing space, title block and printed marks.
    pub fn border_layout(&self) -> Result<Option<SheetLayout>> {
        self.border.as_ref().map(|border| border.layout(&self.sheet)).transpose().map_err(from_sheet)
    }

    /// Its title block on the resolved border layout.
    pub fn title_block_on(&self, border: Option<&SheetLayout>) -> Result<Option<TitleBlockLayout>> {
        let Some(block) = &self.title_block else { return Ok(None) };
        let border = border.ok_or_else(|| DocError::Invalid("its title block sits on a drawing border, and it has none".into()))?;
        Ok(Some(block.layout(border).map_err(|e| DocError::Invalid(e.to_string()))?))
    }

    /// Gives the sheet `block` (`None`: no title block). Text typed over a cell stays while `block`
    /// has a text cell of that name; answers the cells whose typed text is dropped.
    pub fn set_title_block(&mut self, block: Option<TitleBlock>) -> Vec<String> {
        let kept = |name: &String| fields::overridable(block.as_ref(), name);
        let lost = self.title_block_overrides.keys().filter(|name| !kept(name)).cloned().collect();
        self.title_block_overrides.retain(|name, _| kept(name));
        self.title_block = block;
        lost
    }
}

/// What is on one of a drawing's sheets ([`Drawing::on_sheet`]), each kind by id.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OnSheet {
    pub views: Vec<u64>,
    /// The dimensions in its views.
    pub dimensions: Vec<u64>,
    /// The balloons in its views.
    pub balloons: Vec<u64>,
    /// The images placed on it.
    pub images: Vec<u64>,
    /// The revision tags on it.
    pub tags: Vec<u64>,
    /// The tables on it.
    pub tables: Vec<u64>,
    /// The notes on it and in its views.
    pub notes: Vec<u64>,
    /// The manual centre marks in its views.
    pub centre_marks: Vec<u64>,
    /// The manual centre lines in its views.
    pub centre_lines: Vec<u64>,
    /// The pitch circles in its views.
    pub centre_circles: Vec<u64>,
    /// The sketches on it and in its views, each in its owner's frame: paper millimetres for the
    /// sheet's own, model millimetres in the view's plane for a view's.
    pub sketches: Vec<u64>,
    pub fills: Vec<u64>,
    /// The symbols placed on it and in its views.
    pub placed_symbols: Vec<u64>,
    /// The feature control frames in its views.
    pub feature_frames: Vec<u64>,
    /// The datum features in its views.
    pub datum_features: Vec<u64>,
    /// The weld annotations in its views.
    pub weld_annotations: Vec<u64>,
}

impl OnSheet {
    /// Every kind's ids, each with the kind of record they are. The struct is taken apart field by field,
    /// so a new kind does not compile until it is listed here, and [`OnSheet::is_empty`],
    /// [`OnSheet::contains`] and every reader of the kinds (the Browser's rows) count it.
    pub fn by_kind(&self) -> [(RecordKind, &[u64]); 16] {
        let OnSheet {
            views,
            dimensions,
            balloons,
            images,
            tags,
            tables,
            notes,
            centre_marks,
            centre_lines,
            centre_circles,
            sketches,
            fills,
            placed_symbols,
            feature_frames,
            datum_features,
            weld_annotations,
        } = self;
        [
            (RecordKind::View, views.as_slice()),
            (RecordKind::Dimension, dimensions.as_slice()),
            (RecordKind::Balloon, balloons.as_slice()),
            (RecordKind::SheetImage, images.as_slice()),
            (RecordKind::RevisionTag, tags.as_slice()),
            (RecordKind::Table, tables.as_slice()),
            (RecordKind::Note, notes.as_slice()),
            (RecordKind::CentreMark, centre_marks.as_slice()),
            (RecordKind::CentreLine, centre_lines.as_slice()),
            (RecordKind::CentreCircle, centre_circles.as_slice()),
            (RecordKind::Sketch, sketches.as_slice()),
            (RecordKind::Fill, fills.as_slice()),
            (RecordKind::PlacedSymbol, placed_symbols.as_slice()),
            (RecordKind::FeatureFrame, feature_frames.as_slice()),
            (RecordKind::DatumFeature, datum_features.as_slice()),
            (RecordKind::WeldAnnotation, weld_annotations.as_slice()),
        ]
    }

    /// Nothing is on the sheet.
    pub fn is_empty(&self) -> bool {
        self.by_kind().iter().all(|(_, ids)| ids.is_empty())
    }

    /// Whether `object` is on the sheet, of any kind.
    pub fn contains(&self, object: u64) -> bool {
        self.by_kind().iter().any(|(_, ids)| ids.contains(&object))
    }
}

/// What a drawing id names among the records a sheet shows ([`Drawing::record_kind`]): one kind for
/// each list of them. Each layer says what a user can do with each kind in an exhaustive `match`, so a
/// new kind does not compile until every layer has said it: here whether a click selects it, the
/// engine how it moves and is deleted, the UI how it is edited and dragged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordKind {
    View,
    Dimension,
    Balloon,
    Note,
    CentreMark,
    CentreLine,
    CentreCircle,
    PlacedSymbol,
    SheetImage,
    RevisionTag,
    FeatureFrame,
    DatumFeature,
    WeldAnnotation,
    Table,
    Sketch,
    Fill,
}

impl RecordKind {
    /// Whether a click on a sheet selects it, so a selection holds it ([`Drawing::has_object`]): every
    /// kind but a sheet sketch and its fills, which are changed by editing the sketch.
    pub fn selectable(self) -> bool {
        match self {
            RecordKind::View
            | RecordKind::Dimension
            | RecordKind::Balloon
            | RecordKind::Note
            | RecordKind::CentreMark
            | RecordKind::CentreLine
            | RecordKind::CentreCircle
            | RecordKind::PlacedSymbol
            | RecordKind::SheetImage
            | RecordKind::RevisionTag
            | RecordKind::FeatureFrame
            | RecordKind::DatumFeature
            | RecordKind::WeldAnnotation
            | RecordKind::Table => true,
            RecordKind::Sketch | RecordKind::Fill => false,
        }
    }
}

fn default_dpi() -> f64 {
    DEFAULT_DPI
}

fn default_text_mm() -> f64 {
    DEFAULT_TEXT_MM
}

impl Drawing {
    /// What sheet `sheet`'s own lines are drawn with: its line group, else the drawing's, and its
    /// line weights over the drawing's. A sheet it doesn't have draws in the drawing's.
    pub fn sheet_pens(&self, sheet: u64) -> Pens {
        let on = self.sheets.iter().find(|one| one.id == sheet);
        let group = on.and_then(|one| one.line_group).unwrap_or(self.line_group);
        let weights = on.map_or(self.line_weights, |one| one.line_weights.over(self.line_weights));
        Pens::new(group, weights)
    }

    /// A drawing of no designs yet, named `name` and written in `language`, with one sheet named
    /// `sheet`: the paper `paper` with a copy of `border`. Its id, and then its sheet's, come from
    /// `id_source`, the drawing's differing from every one in `taken` (its design's drawings').
    pub fn new(
        name: &str,
        language: &str,
        sheet: &str,
        paper: drawing_sheet::Sheet,
        border: Option<DrawingBorderProfile>,
        taken: &BTreeSet<u64>,
        id_source: &mut IdSource,
    ) -> Result<Drawing> {
        let id = id_source.next(taken)?;
        let sheet_id = id_source.next(&BTreeSet::from([id]))?;
        let first = Sheet {
            id: sheet_id,
            name: sheet.into(),
            sheet: paper,
            border,
            title_block: None,
            title_block_overrides: BTreeMap::new(),
            dpi: DEFAULT_DPI,
            scale: None,
            documents: None,
            excluded: Excluded::default(),
            line_group: None,
            terminator: None,
            saved_zones: false,
            line_weights: LineWeights::default(),
        };
        let drawing = Drawing {
            format: DRAWING.format_string(DRAWING.current()),
            format_pending: DRAWING.pending_names(),
            id,
            name: name.into(),
            sources: Vec::new(),
            properties: Arc::default(),
            units: Units::default(),
            drafting_profile: None,
            length_format: LengthFormat::default(),
            show_units: false,
            alternate_unit: None,
            dates: DateFormat::default(),
            prints_as_saved: false,
            projection: Projection::default(),
            updates: Updates::default(),
            language: language.into(),
            font: String::new(),
            line_group: LineGroup::DEFAULT,
            line_weights: LineWeights::default(),
            line_colours: LayerColours::default(),
            text_height: DEFAULT_TEXT_MM,
            tangent_edges: None,
            centre_style: None,
            pitch_text: None,
            auto_centres: None,
            dimension_spacing: None,
            view_letters: ViewLetters::default(),
            sheets: vec![Arc::new(first)],
            views: Vec::new(),
            thin_section_hatches: BTreeSet::new(),
            cut_only_sections: BTreeMap::new(),
            dimensions: Vec::new(),
            balloons: ById::default(),
            images: ById::default(),
            sheet_images: ById::default(),
            tables: ById::default(),
            notes: ById::default(),
            centre_marks: ById::default(),
            centre_lines: ById::default(),
            centre_circles: ById::default(),
            symbols: ById::default(),
            placed_symbols: ById::default(),
            gdt_standard: None,
            feature_frames: ById::default(),
            datum_features: ById::default(),
            weld_annotations: ById::default(),
            revisions: Arc::default(),
            newer_file: None,
            load_warnings: Vec::new(),
            sketches: Vec::new(),
            fills: Vec::new(),
            patterns: Vec::new(),
        };
        drawing.validate()?;
        Ok(drawing)
    }

    /// The saved profile, or the built-in for a drawing's standard when it has no profile.
    pub fn drafting_profile(&self) -> &DraftingProfile {
        self.drafting_profile.as_ref().unwrap_or_else(|| {
            use solidcraft_geom::gdt::Standard;
            let [default, _, asme] = DraftingProfile::built_ins();
            match self.gdt_standard_in_use() {
                Standard::AsmeY14_5_2018 => asme,
                Standard::Iso1101_2017Iso5459_2024 => default,
            }
        })
    }

    /// The effective profile for inspection, with a refusal when a newer file's profile was retained unread.
    pub fn readable_drafting_profile(&self) -> Result<&DraftingProfile> {
        if self.newer_file.as_ref().is_some_and(|file| file.has_unread_profile()) {
            return Err(DocError::Invalid("the drafting profile was saved by a newer SolidCraft; update SolidCraft to read it".into()));
        }
        Ok(self.drafting_profile())
    }

    /// Number presentation for dimensions in their resolved length unit.
    pub fn dimension_number_format(&self, units: &str) -> NumberFormat {
        let profile = self.drafting_profile();
        let mut number = profile.number;
        if profile.trailing_zeros_outside_mm && unit_scale(units).1 != "mm" {
            number.trailing_zeros = true;
        }
        number
    }

    /// Number presentation for a dimension's tolerance or limits: the drawing's decimal mark
    /// ([`Drawing::decimal_marker`]) and every zero up to its decimals.
    pub fn tolerance_number_format(&self) -> NumberFormat {
        NumberFormat { marker: self.decimal_marker(), ..NumberFormat::default() }
    }

    /// The decimal mark the drawing's own numbers print with (a title block's mass and sheet metal
    /// fields, its scale, a parts list's quantities, a view label's turn and scale, a callout's sizes,
    /// the tolerance of a dimension or a frame):
    /// its drafting profile's, as its dimensions' values (#4897), so one whose profile writes a comma
    /// writes it everywhere. A drawing saved before that wrote these with a point under any profile, and
    /// still does ([`Drawing::prints_as_saved`]).
    pub fn decimal_marker(&self) -> DecimalMarker {
        if self.prints_as_saved { DecimalMarker::Point } else { self.drafting_profile().number.marker }
    }

    /// The language of the words SolidCraft gives a sheet that the drawing doesn't hold (the name of a
    /// design nobody named, a bend's direction): the drawing's; English, as they printed, in one saved
    /// before they followed it ([`Drawing::prints_as_saved`]).
    pub fn words_language(&self) -> &str {
        if self.prints_as_saved { "en" } else { &self.language }
    }

    /// Read a drawing's JSON (any format this build knows; older ones are upgraded). A drawing
    /// with inconsistent spline guides is repaired with load warnings; other damage is refused.
    pub fn from_json(s: &str) -> Result<Drawing> {
        Self::from_json_inner(s, true)
    }

    /// Read a drawing embedded inline in a plain JSON design (`format::read`), without applying
    /// [`MAX_DRAWING_BYTES`] independently of the design's size limit.
    pub(crate) fn from_json_inline(s: &str) -> Result<Drawing> {
        Self::from_json_inner(s, false)
    }

    fn from_json_inner(s: &str, check_size: bool) -> Result<Drawing> {
        if check_size && s.len() > MAX_DRAWING_BYTES {
            return Err(DocError::Invalid(format!("drawing too large (at most {} MiB)", MAX_DRAWING_BYTES >> 20)));
        }
        let header = crate::json_budget::peek_header(&DRAWING, s, false, false)?;
        if DRAWING.newer(header.version, header.applied.as_deref()).is_some() || DRAWING.needs_upgrade(header.version, header.applied.as_deref()) {
            let v = crate::json_budget::from_str_bounded(s, crate::json_budget::MAX_VALUE_MEMORY_BYTES)
                .map_err(|e| DocError::Invalid(format!("not a SolidCraft drawing: {e}")))?;
            return Self::read_value(v, Some(s));
        }
        Self::check_raw_streaming(s)?;
        let wire: DrawingWire<'_> =
            crate::json_budget::from_str_bounded_typed(s, crate::json_budget::MAX_VALUE_MEMORY_BYTES).map_err(damaged_json)?;
        let mut d = wire.into_drawing()?;
        d = Self::finish_decode(d)?;
        Ok(Drawing { format: DRAWING.format_string(DRAWING.current()), format_pending: DRAWING.pending_names(), ..d })
    }

    /// Stream-validate numbers, depth, and raw sketch/fill/pattern bounds without building a
    /// whole-document `serde_json::Value` tree.
    fn check_raw_streaming(s: &str) -> Result<()> {
        use serde::de::{Deserializer as _, IgnoredAny, MapAccess, Visitor};
        use serde_json::value::RawValue;

        struct Root<'a, 'de> {
            error: &'a mut Option<DocError>,
            sketches: &'a mut Option<&'de RawValue>,
            fills: &'a mut Option<&'de RawValue>,
            patterns: &'a mut Option<&'de RawValue>,
        }
        impl<'de> Visitor<'de> for Root<'_, 'de> {
            type Value = ();
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a drawing JSON object")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> std::result::Result<(), A::Error> {
                while let Some(key) = map.next_key::<crate::json_budget::BorrowedKey<'de>>()? {
                    match key.0.as_ref() {
                        "properties" => {
                            map.next_value::<IgnoredAny>()?;
                        }
                        "sketches" => {
                            let raw = map.next_value::<&'de RawValue>()?;
                            if let Err(err) = crate::json_budget::check_numbers_str(raw.get(), "drawing", 1) {
                                *self.error = Some(err);
                                return Err(serde::de::Error::custom("invalid"));
                            }
                            *self.sketches = Some(raw);
                        }
                        "fills" => {
                            let raw = map.next_value::<&'de RawValue>()?;
                            if let Err(err) = crate::json_budget::check_numbers_str(raw.get(), "drawing", 1) {
                                *self.error = Some(err);
                                return Err(serde::de::Error::custom("invalid"));
                            }
                            *self.fills = Some(raw);
                        }
                        "patterns" => {
                            let raw = map.next_value::<&'de RawValue>()?;
                            if let Err(err) = crate::json_budget::check_numbers_str(raw.get(), "drawing", 1) {
                                *self.error = Some(err);
                                return Err(serde::de::Error::custom("invalid"));
                            }
                            *self.patterns = Some(raw);
                        }
                        _ => {
                            map.next_value_seed(crate::json_budget::NumberDepthSeed { noun: "drawing", depth: 1, error: self.error })?;
                        }
                    }
                }
                Ok(())
            }
        }
        let (mut error, mut sketches, mut fills, mut patterns) = (None, None, None, None);
        let mut de = serde_json::Deserializer::from_str(s);
        let res = de
            .deserialize_map(Root { error: &mut error, sketches: &mut sketches, fills: &mut fills, patterns: &mut patterns })
            .and_then(|()| de.end());
        if let Some(err) = error {
            return Err(err);
        }
        res.map_err(|e| DocError::Invalid(format!("not a SolidCraft drawing: {e}")))?;
        if let Some(raw) = sketches {
            let val = crate::json_budget::from_str_bounded(raw.get(), 64 << 20).map_err(damaged)?;
            let mut wrapper = serde_json::Map::new();
            wrapper.insert("sketches".into(), val);
            sketch::check_raw(&Value::Object(wrapper)).map_err(damaged)?;
        }
        if fills.is_some() || patterns.is_some() {
            let mut wrapper = serde_json::Map::new();
            if let Some(raw) = fills {
                let val = crate::json_budget::from_str_bounded(raw.get(), 32 << 20).map_err(damaged)?;
                wrapper.insert("fills".into(), val);
            }
            if let Some(raw) = patterns {
                let val = crate::json_budget::from_str_bounded(raw.get(), 32 << 20).map_err(damaged)?;
                wrapper.insert("patterns".into(), val);
            }
            fill::check_raw(&Value::Object(wrapper)).map_err(damaged)?;
        }
        Ok(())
    }

    /// Read a drawing from its JSON value, as a plain JSON design holds it: [`Drawing::from_json`]
    /// once the text is parsed.
    pub fn from_value(v: Value) -> Result<Drawing> {
        Self::read_value(v, None)
    }

    pub(crate) fn read_value(mut v: Value, text: Option<&str>) -> Result<Drawing> {
        let (version, applied) = DRAWING.take_version(&mut v)?;
        if let Some(newer) = DRAWING.newer(version, applied.as_deref()) {
            return Self::from_newer(v, version, applied, newer, text);
        }
        let d = Self::decode(v, version, applied.as_deref())?;
        Ok(Drawing { format: DRAWING.format_string(DRAWING.current()), format_pending: DRAWING.pending_names(), ..d })
    }

    fn decode(mut v: Value, version: u32, applied: Option<&[String]>) -> Result<Drawing> {
        DRAWING.check_numbers(&v, "properties")?;
        DRAWING.upgrade(&mut v, version, applied)?;
        Self::decode_record(v)
    }

    fn decode_record(mut v: Value) -> Result<Drawing> {
        image::take_back(&mut v);
        sketch::check_raw(&v).map_err(damaged)?;
        fill::check_raw(&v).map_err(damaged)?;
        let asides = words::taken(&mut v).map_err(damaged)?;
        let mut d: Drawing = serde_json::from_value(v).map_err(damaged)?;
        words::take_back(&mut d, asides);
        Self::finish_decode(d)
    }

    fn finish_decode(mut d: Drawing) -> Result<Drawing> {
        d.sources.sort_by_key(|s| s.id);
        let (views, dimensions) = (std::mem::take(&mut d.views), std::mem::take(&mut d.dimensions));
        d.add_views(views);
        d.add_dimensions(dimensions);
        d.balloons.put_in_order();
        d.images.put_in_order();
        d.sheet_images.put_in_order();
        d.tables.put_in_order();
        d.notes.put_in_order();
        d.centre_marks.put_in_order();
        d.centre_lines.put_in_order();
        d.centre_circles.put_in_order();
        d.sketches.sort_by_key(|record| record.id);
        d.fills.sort_by_key(|record| record.id);
        d.patterns.sort_by_key(|record| record.id);
        d.symbols.put_in_order();
        d.placed_symbols.put_in_order();
        d.feature_frames.put_in_order();
        d.datum_features.put_in_order();
        d.weld_annotations.put_in_order();
        d.validate().map_err(damaged)?;
        for index in 0..d.sketches.len() {
            let sheet = d.sketch_sheet(&d.sketches[index]).and_then(|id| d.sheets.iter().find(|sheet| sheet.id == id));
            let prefix = sheet.map(|sheet| sheet.name.clone()).unwrap_or_default();
            let record = Arc::make_mut(&mut d.sketches[index]);
            for note in crate::format::repair_spline_handles(&mut record.sketch).map_err(damaged)? {
                d.load_warnings.push(format!("{prefix} sketch: {note}"));
            }
            record.sketch.validate_spline_handles().map_err(damaged)?;
        }
        d.validate().map_err(damaged)?;
        d.read_image_files().map_err(damaged)?;
        Ok(d)
    }

    /// Open the readable records of a newer drawing and keep the rest for the next save.
    fn from_newer(mut v: Value, version: u32, applied: Option<Vec<String>>, newer: crate::format::Newer, text: Option<&str>) -> Result<Drawing> {
        let mut file = NewerDrawing::new(newer);
        let d = DRAWING
            .upgrade(&mut v, version, applied.as_deref())
            .and_then(|()| file.salvage(&mut v, text))
            .and_then(|()| DRAWING.check_numbers(&v, "properties"))
            .and_then(|()| Self::decode_record(v))
            .map_err(|why| {
                DocError::Invalid(format!(
                    "this drawing was saved by a newer SolidCraft (format {}, this version reads up to {}) and this version can't read it: {why}. Update SolidCraft to open it",
                    file.format, file.reads_up_to
                ))
            })?;
        file.remember_references(&d);
        let (format, format_pending) = if file.format > file.reads_up_to {
            (DRAWING.format_string(file.format), applied.unwrap_or_default())
        } else {
            let mut pending = DRAWING.pending_names();
            pending.extend(file.unknown_changes.iter().cloned());
            (DRAWING.format_string(DRAWING.current()), pending)
        };
        Ok(Drawing { format, format_pending, newer_file: Some(Arc::new(file)), ..d })
    }

    /// The drawing's JSON: the same bytes for the same drawing. JSON longer than a read takes
    /// ([`MAX_DRAWING_BYTES`]) is refused, so every drawing saved opens again: other tools'
    /// properties are kept as they came, and indenting them can make a drawing that read in
    /// under the limit save over it.
    pub fn to_json(&self) -> Result<String> {
        self.validate()?;
        let unsaved = |e: serde_json::Error| DocError::Invalid(format!("drawing not saved: {e}"));
        let text = serde_json::to_string_pretty(&self.saved_record()?).map_err(unsaved)?;
        require(text.len() <= MAX_DRAWING_BYTES, || format!("drawing too large to save (at most {} MiB)", MAX_DRAWING_BYTES >> 20))?;
        Ok(text)
    }

    fn saved_record(&self) -> Result<newer::SavedValue<'_>> {
        let mut value = self.with_words_aside()?;
        image::set_aside(&mut value);
        match &self.newer_file {
            Some(file) => file.saved_record(value),
            None => Ok(newer::SavedValue::Value(value)),
        }
    }

    /// Its record as JSON, its built-in words where a release from before them leaves them be ([`words`]).
    fn with_words_aside(&self) -> Result<Value> {
        let (plain, asides) = words::set_aside(self);
        let written = if asides.is_empty() {
            serde_json::to_value(&*plain)
        } else {
            serde_json::to_value(words::Saved { drawing: &plain, paper_words: &asides })
        };
        written.map_err(|e| DocError::Invalid(format!("drawing not saved: {e}")))
    }

    /// Images and opaque container parts also need a container when the drawing is in a design.
    pub(crate) fn has_binary_data(&self) -> bool {
        !self.images.is_empty() || self.newer_file.as_ref().is_some_and(|file| file.part_names().next().is_some())
    }

    /// An id for a new object: one no object of the drawing has, from `id_source`, which never
    /// gives one twice.
    pub fn allocate_id(&self, id_source: &mut IdSource) -> Result<u64> {
        id_source.next(&self.object_ids().collect())
    }

    /// The position of the sheet `named` names: by id, else by a name only one sheet has.
    pub fn sheet_index(&self, named: &str) -> Result<usize> {
        by_id::named_index(&self.sheets, named, "sheet", |sheet| sheet.id, |sheet| &sheet.name)
    }

    /// How the lines on the sheet at `at` in `sheets` end: its own end style, else a filled arrow.
    pub fn sheet_terminator(&self, at: usize) -> EndStyle {
        self.sheets.get(at).and_then(|sheet| sheet.terminator).unwrap_or_default()
    }

    /// How the dimension lines and leaders on view `view` end: its sheet's end style, else a filled
    /// arrow.
    pub fn view_terminator(&self, view: u64) -> EndStyle {
        let sheet = self.view(view).map(|view| view.sheet);
        self.sheets.iter().find(|one| Some(one.id) == sheet).and_then(|one| one.terminator).unwrap_or_default()
    }

    /// How `dimension`'s lines end at its first end and at its second: each its own end style, else
    /// its view's ([`Drawing::view_terminator`]).
    pub fn dimension_ends(&self, dimension: &Dimension) -> [EndStyle; 2] {
        let sheets = self.view_terminator(dimension.view);
        [dimension.first_end, dimension.second_end].map(|own| own.unwrap_or(sheets))
    }

    /// Whether `id` names an object a sheet shows that a click selects ([`RecordKind::selectable`]).
    pub fn has_object(&self, id: u64) -> bool {
        self.record_kind(id).is_some_and(RecordKind::selectable)
    }

    /// The kind of record a sheet shows that `id` names, by the list it is in; none for any other id
    /// (the drawing's, a sheet's, a source's, an image file's, a symbol's, a pattern's, a revision's).
    pub fn record_kind(&self, id: u64) -> Option<RecordKind> {
        self.view(id)
            .map(|_| RecordKind::View)
            .or_else(|| self.dimension(id).map(|_| RecordKind::Dimension))
            .or_else(|| self.balloons.by_id(id).map(|_| RecordKind::Balloon))
            .or_else(|| self.centre_mark(id).map(|_| RecordKind::CentreMark))
            .or_else(|| self.centre_line(id).map(|_| RecordKind::CentreLine))
            .or_else(|| self.centre_circle(id).map(|_| RecordKind::CentreCircle))
            .or_else(|| self.notes.by_id(id).map(|_| RecordKind::Note))
            .or_else(|| self.placed_symbols.by_id(id).map(|_| RecordKind::PlacedSymbol))
            .or_else(|| self.sheet_images.by_id(id).map(|_| RecordKind::SheetImage))
            .or_else(|| self.revision_tag(id).map(|_| RecordKind::RevisionTag))
            .or_else(|| self.feature_frames.by_id(id).map(|_| RecordKind::FeatureFrame))
            .or_else(|| self.datum_features.by_id(id).map(|_| RecordKind::DatumFeature))
            .or_else(|| self.weld_annotations.by_id(id).map(|_| RecordKind::WeldAnnotation))
            .or_else(|| self.tables.by_id(id).map(|_| RecordKind::Table))
            .or_else(|| self.sheet_sketch(id).map(|_| RecordKind::Sketch))
            .or_else(|| self.fills.iter().any(|fill| fill.id == id).then_some(RecordKind::Fill))
    }

    /// Revision tag `id`. The drawing's record keeps its tags in the order they were added.
    pub fn revision_tag(&self, id: u64) -> Option<&Tag> {
        self.revisions.tags().iter().find(|tag| tag.id == id)
    }

    /// What is on sheet `id`: its views and their annotations, and its images, sketches and fills.
    /// Each later kind of record on a sheet adds its own here, and goes with the sheet
    /// ([`Drawing::remove_sheet`]).
    pub fn on_sheet(&self, id: u64) -> OnSheet {
        // The views are listed by id, so the sheet's are too, and so are its images, revision tags, tables and notes.
        let mut on = self.with_contents(self.views.iter().filter(|v| v.sheet == id).map(|v| v.id).collect());
        on.images = self.sheet_images.iter().filter(|i| i.sheet == id).map(|i| i.id).collect();
        on.tags = self.revisions.tags().iter().filter(|t| t.sheet == id).map(|t| t.id).collect();
        on.tables = self.tables.iter().filter(|t| t.sheet == id).map(|t| t.id).collect();
        on.notes = self.notes.iter().filter(|n| n.anchor.within(Some(id), &on.views)).map(|n| n.id).collect();
        on.placed_symbols = self.placed_symbols.iter().filter(|p| p.anchor.within(Some(id), &on.views)).map(|p| p.id).collect();
        on.sketches = self.sketches.iter().filter(|record| self.sketch_sheet(record) == Some(id)).map(|record| record.id).collect();
        on.sketches.sort_unstable();
        on.fills = self.fills.iter().filter(|fill| on.sketches.binary_search(&fill.sketch).is_ok()).map(|fill| fill.id).collect();
        on.fills.sort_unstable();
        on
    }

    /// `views`, listed by id, with the dimensions, balloons, notes, manual centre marks, centre lines
    /// and sketches in them, and those sketches' fills. An image sits on a sheet, never in a view, so
    /// there are none.
    pub fn with_contents(&self, views: Vec<u64>) -> OnSheet {
        let dimensions = self.dimensions.iter().filter(|d| views.binary_search(&d.view).is_ok()).map(|d| d.id).collect();
        let balloons = self.balloons.iter().filter(|b| views.binary_search(&b.view).is_ok()).map(|b| b.id).collect();
        let notes = self.notes.iter().filter(|n| n.anchor.within(None, &views)).map(|n| n.id).collect();
        let placed_symbols = self.placed_symbols.iter().filter(|p| p.anchor.within(None, &views)).map(|p| p.id).collect();
        let centre_marks = self.centre_marks.iter().filter(|m| views.binary_search(&m.view).is_ok()).map(|m| m.id).collect();
        let centre_lines = self.centre_lines.iter().filter(|line| views.binary_search(&line.view).is_ok()).map(|line| line.id).collect();
        let centre_circles = self.centre_circles.iter().filter(|circle| views.binary_search(&circle.view).is_ok()).map(|circle| circle.id).collect();
        let in_views = |record: &&Arc<SheetSketch>| record.owner.view().is_some_and(|view| views.binary_search(&view).is_ok());
        let mut sketches: Vec<u64> = self.sketches.iter().filter(in_views).map(|record| record.id).collect();
        sketches.sort_unstable();
        let mut fills: Vec<u64> = self.fills.iter().filter(|fill| sketches.binary_search(&fill.sketch).is_ok()).map(|fill| fill.id).collect();
        fills.sort_unstable();
        let feature_frames = self.feature_frames.iter().filter(|f| views.binary_search(&f.view).is_ok()).map(|f| f.id).collect();
        let datum_features = self.datum_features.iter().filter(|d| views.binary_search(&d.view).is_ok()).map(|d| d.id).collect();
        let weld_annotations = self.weld_annotations.iter().filter(|w| views.binary_search(&w.view).is_ok()).map(|w| w.id).collect();
        OnSheet {
            views,
            dimensions,
            centre_marks,
            centre_lines,
            centre_circles,
            balloons,
            images: Vec::new(),
            tags: Vec::new(),
            tables: Vec::new(),
            notes,
            sketches,
            fills,
            placed_symbols,
            feature_frames,
            datum_features,
            weld_annotations,
        }
    }

    /// Takes sheet `id` out with everything on it ([`Drawing::on_sheet`]), and answers what that
    /// was. A view on another sheet projected from one of its views is left without its parent,
    /// which [`Drawing::validate`] refuses: what becomes of it is the caller's to decide first.
    pub fn remove_sheet(&mut self, id: u64) -> OnSheet {
        let on = self.on_sheet(id);
        self.sheets.retain(|s| s.id != id);
        self.remove_objects(&on);
        on
    }

    /// Takes `objects` out, each list by id: the one rule a sheet's delete and a selection's delete
    /// remove by, with the image files nothing uses any more. As in [`Drawing::remove_sheet`], what is
    /// left must still keep the record's rules.
    pub fn remove_objects(&mut self, objects: &OnSheet) {
        self.views.retain(|v| objects.views.binary_search(&v.id).is_err());
        self.thin_section_hatches.retain(|v| objects.views.binary_search(&v.0).is_err());
        self.cut_only_sections.retain(|v, _| objects.views.binary_search(&v.0).is_err());
        self.dimensions.retain(|d| objects.dimensions.binary_search(&d.id).is_err());
        self.balloons.retain(|b| objects.balloons.binary_search(&b.id).is_err());
        self.centre_marks.retain(|mark| objects.centre_marks.binary_search(&mark.id).is_err());
        self.centre_lines.retain(|line| objects.centre_lines.binary_search(&line.id).is_err());
        self.centre_circles.retain(|circle| objects.centre_circles.binary_search(&circle.id).is_err());
        self.sheet_images.retain(|i| objects.images.binary_search(&i.id).is_err());
        self.drop_unused_images();
        self.tables.retain(|t| objects.tables.binary_search(&t.id).is_err());
        self.notes.retain(|n| objects.notes.binary_search(&n.id).is_err());
        self.placed_symbols.retain(|p| objects.placed_symbols.binary_search(&p.id).is_err());
        // A frame or a datum on a dimension goes with it, as an annotation in a view goes with the view.
        let on_gone = |c: &gdt::Controls| c.dimension().is_some_and(|d| objects.dimensions.binary_search(&d).is_ok());
        self.feature_frames.retain(|f| objects.feature_frames.binary_search(&f.id).is_err() && !on_gone(&f.controls));
        self.datum_features.retain(|d| objects.datum_features.binary_search(&d.id).is_err() && !on_gone(&d.controls));
        self.weld_annotations.retain(|w| objects.weld_annotations.binary_search(&w.id).is_err());
        // A balloon outlives the list it named, and goes back to the lists it could read.
        for balloon in self.balloons.iter_mut() {
            if balloon.parts_list.is_some_and(|list| objects.tables.binary_search(&list).is_ok()) {
                Arc::make_mut(balloon).parts_list = None;
            }
        }
        if !objects.tags.is_empty() {
            Arc::make_mut(&mut self.revisions).delete_tags(&objects.tags);
        }
        self.sketches.retain(|s| objects.sketches.binary_search(&s.id).is_err());
        self.fills.retain(|fill| objects.fills.binary_search(&fill.id).is_err());
    }

    /// Read only this drawing's sketch. Identical local sketch ids in another drawing are unrelated.
    pub fn sheet_sketch(&self, id: u64) -> Option<&Arc<SheetSketch>> {
        self.sketches.iter().find(|record| record.id == id)
    }

    /// The sheet `record` is on: its own sheet, or its view's. None when its owner is not one of
    /// this drawing's sheets or views.
    pub fn sketch_sheet(&self, record: &SheetSketch) -> Option<u64> {
        match record.owner {
            Owner::Sheet(sheet) => self.sheets.iter().any(|s| s.id == sheet).then_some(sheet),
            Owner::View(view) => self.view(view).map(|v| v.sheet),
        }
    }

    /// The drawing-global namespace, including ids reserved by newer records.
    pub fn object_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.ids().chain(self.newer_file.iter().flat_map(|file| file.reserved.iter().copied()))
    }

    fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        std::iter::once(self.id)
            .chain(self.sources.iter().map(|s| s.id))
            .chain(self.sheets.iter().map(|s| s.id))
            .chain(self.views.iter().map(|v| v.id))
            .chain(self.dimensions.iter().map(|d| d.id))
            .chain(self.balloons.iter().map(|b| b.id))
            .chain(self.images.iter().map(|i| i.id))
            .chain(self.sheet_images.iter().map(|i| i.id))
            .chain(self.tables.iter().map(|t| t.id))
            .chain(self.notes.iter().map(|n| n.id))
            .chain(self.centre_marks.iter().map(|m| m.id))
            .chain(self.centre_lines.iter().map(|line| line.id))
            .chain(self.centre_circles.iter().map(|circle| circle.id))
            .chain(self.symbols.iter().map(|s| s.id))
            .chain(self.placed_symbols.iter().map(|p| p.id))
            .chain(self.feature_frames.iter().map(|f| f.id))
            .chain(self.datum_features.iter().map(|d| d.id))
            .chain(self.weld_annotations.iter().map(|w| w.id))
            .chain(self.revisions.ids())
            .chain(self.sketches.iter().map(|s| s.id))
            .chain(self.fills.iter().map(|fill| fill.id))
            .chain(self.patterns.iter().map(|pattern| pattern.id))
    }

    /// The record's rules (the module's notes): what reading a drawing checks, and what every edit
    /// keeps.
    pub fn validate(&self) -> Result<()> {
        self.validate_structure()?;
        sketch::check_drawing(self)
    }

    /// Ownership/header checks also used before staging one sketch edit. Deep
    /// payload validation remains at the full publication and file boundaries.
    fn validate_structure(&self) -> Result<()> {
        require(self.sketches.len() <= MAX_SHEET_SKETCHES, || "too many sheet sketches".into())?;
        require((1..=MAX_SHEETS).contains(&self.sheets.len()), || format!("a drawing has 1 to {MAX_SHEETS} sheets"))?;
        self.check_sources()?;
        check_name(&self.name, "the drawing's")?;
        require(is_language_tag(&self.language), || {
            format!("the language is not a BCP 47 tag of 2 to {MAX_LANGUAGE_CHARS} characters (such as `en` or `en-GB`)")
        })?;
        solidcraft_sketch::check_family(&self.font).map_err(|e| DocError::Invalid(format!("the drawing's font: {e}")))?;
        require(TEXT_HEIGHT_MM.contains(&self.text_height), || {
            format!("the drawing's text height is {} to {} mm", TEXT_HEIGHT_MM.start(), TEXT_HEIGHT_MM.end())
        })?;
        if let Units::Fixed { unit } = &self.units {
            require(is_length_unit(unit), || "the drawing's unit is not a length unit (such as `mm` or `in`)".into())?;
        }
        if let Some(profile) = &self.drafting_profile {
            profile.validate()?;
        }
        require(self.length_format.validate().is_ok(), || "the drawing's length format rounds to 1/2, 1/4, 1/8, 1/16, 1/32 or 1/64".into())?;
        require(self.alternate_unit.as_ref().is_none_or(|unit| unit.validate().is_ok()), || {
            "the drawing's second unit is a length unit with at most 8 decimals".into()
        })?;
        for record in &self.sketches {
            require(self.sketch_sheet(record).is_some(), || "drawing sketch owner is not one of this drawing's sheets or views".into())?;
        }
        let mut seen = BTreeSet::new();
        for id in self.ids() {
            require(id != 0, || "an object has the id 0, which is never one".into())?;
            require(seen.insert(id), || format!("two objects have the id {}", ids::encode(id)))?;
        }
        if let Some(file) = &self.newer_file {
            file.check_edits(self, &seen)?;
        }
        for sheet in &self.sheets {
            self.check_sheet(sheet).map_err(|e| DocError::Invalid(format!("sheet {}: {e}", ids::encode(sheet.id))))?;
        }
        // One record for the whole drawing until sheets keep their own (#3874).
        require(!self.revisions.per_sheet, || "a drawing keeps one revision record for all its sheets".into())?;
        self.revisions.validate().map_err(|e| DocError::Invalid(e.to_string()))?;
        require(self.revisions.tags().iter().all(|t| self.sheets.iter().any(|s| s.id == t.sheet)), || {
            "a revision tag is on one of the drawing's sheets".into()
        })?;
        self.check_views()?;
        self.check_dimension_spacing()?;
        self.check_dimensions()?;
        self.check_tables()?;
        self.check_balloons()?;
        self.check_centre_style()?;
        self.check_pitch_text()?;
        self.check_auto_centres()?;
        self.check_centre_marks()?;
        self.check_centre_lines()?;
        self.check_centre_circles()?;
        self.check_images()?;
        self.check_notes()?;
        self.check_symbols()?;
        self.check_placed_symbols()?;
        self.check_gdt()?;
        self.check_weld_annotations()?;
        fill::check_drawing(self)
    }

    /// The sources' rules: at most [`MAX_SOURCES`], by id, the design the drawing is in at most once,
    /// and each path keeping [`check_source_path`]. Whether two paths name one file is not judged
    /// here: only the file system can say (`a/../p.sc` and `p.sc`), so the engine refuses one file
    /// twice when a source is added, and a record holding it still opens and can be edited.
    fn check_sources(&self) -> Result<()> {
        require(self.sources.len() <= MAX_SOURCES, || format!("a drawing draws at most {MAX_SOURCES} designs"))?;
        require(self.sources.is_sorted_by_key(|s| s.id), || "a drawing lists its sources by id".into())?;
        let own = self.sources.iter().filter(|s| s.path.is_none()).count();
        require(own <= 1, || "a drawing draws the design it is in at most once".into())?;
        self.sources.iter().filter_map(|s| s.path.as_deref()).try_for_each(check_source_path)
    }

    /// The source that is the design the drawing is in, if it draws it.
    pub fn own_source(&self) -> Option<u64> {
        self.sources.iter().find(|s| s.path.is_none()).map(|s| s.id)
    }

    /// The zone dimensions supplied by the selected drafting profile, if any.
    fn sheet_border_zones(&self) -> Option<crate::drafting_profile::BorderZones> {
        use solidcraft_geom::gdt::Standard;

        // A saved profile (even one with no zone override) takes precedence. Without it,
        // use only an explicitly set standard. Paper size must not move existing borders.
        let [default, _, asme] = DraftingProfile::built_ins();
        let profile = self.drafting_profile.as_ref().unwrap_or(match self.gdt_standard {
            Some(Standard::AsmeY14_5_2018) => asme,
            Some(Standard::Iso1101_2017Iso5459_2024) => default,
            None => default,
        });
        profile.border_zones
    }

    /// The sheet used for layout, with its drafting profile applied without changing its stored border.
    /// Consumers should resolve once then use the sheet's ordinary layout methods.
    pub fn resolved_sheet<'a>(&self, sheet: &'a Sheet) -> Result<Cow<'a, Sheet>> {
        let replace = |border| {
            if sheet.border == Some(border) { Cow::Borrowed(sheet) } else { Cow::Owned(Sheet { border: Some(border), ..(*sheet).clone() }) }
        };
        let Some(base) = sheet.border else { return Ok(Cow::Borrowed(sheet)) };
        if sheet.saved_zones {
            return Ok(Cow::Borrowed(sheet));
        }
        let layout = |border: &DrawingBorderProfile| border.layout(&sheet.sheet).map_err(from_sheet);
        layout(&base)?;
        if !base.zone_labels {
            return Ok(Cow::Borrowed(sheet));
        }

        let Some(zones) = self.sheet_border_zones() else { return Ok(Cow::Borrowed(sheet)) };
        zones.validate()?;
        let border = DrawingBorderProfile { zone_label_cap_mm: zones.cap_mm, zone_label_min_cap_mm: zones.min_cap_mm, ..base };

        // Keep the outside edge of the strip fixed when adding width. Only the resolved copy
        // is inset; separately saved border settings never change.
        let m = base.laid_out_margins();
        let extra = (zones.strip_mm - base.grid_border_mm).max(0.0);
        let preferred = DrawingBorderProfile {
            margins: Margins { left_mm: m.left_mm + extra, right_mm: m.right_mm + extra, top_mm: m.top_mm + extra, bottom_mm: m.bottom_mm + extra },
            filing_margin: false,
            grid_border_mm: zones.strip_mm,
            ..border
        };
        // If the title block needs the original drawing space, widen into the margin instead.
        let tight = DrawingBorderProfile { grid_border_mm: zones.tight_strip_mm, ..border };
        for candidate in [preferred, tight] {
            if let Ok(placed) = layout(&candidate)
                && sheet.title_block_on(Some(&placed)).is_ok()
            {
                return Ok(replace(candidate));
            }
        }
        // A custom border can leave no room for either strip; never shrink its title block or
        // print labels below the resolved minimum to try to make them fit.
        layout(&border)?;
        Ok(replace(border))
    }

    /// Whether a sheet keeps the border it had before ASME's zones ([`Sheet::saved_zones`]).
    pub fn keeps_saved_zones(&self) -> bool {
        self.sheets.iter().any(|sheet| sheet.saved_zones)
    }

    /// Every sheet takes its border zones from the profile: a standard or a profile was just set.
    pub fn use_profile_zones(&mut self) {
        for sheet in self.sheets.iter_mut().filter(|sheet| sheet.saved_zones) {
            Arc::make_mut(sheet).saved_zones = false;
        }
    }

    /// The sheet's border in drawing coordinates after applying its profile.
    pub fn sheet_border_layout(&self, sheet: &Sheet) -> Result<Option<SheetLayout>> {
        self.resolved_sheet(sheet)?.border_layout()
    }

    /// The sheet's drawing space, or the whole paper for a sheet without a border.
    pub fn sheet_drawing_space(&self, sheet: &Sheet) -> Result<Aabb2> {
        self.resolved_sheet(sheet)?.drawing_space()
    }

    /// The sheet's title block on its resolved drawing border.
    pub fn sheet_title_block_layout(&self, sheet: &Sheet) -> Result<Option<TitleBlockLayout>> {
        self.resolved_sheet(sheet)?.title_block_layout()
    }

    /// A sheet's own rules, and that the source it documents is one of the drawing's.
    fn check_sheet(&self, sheet: &Sheet) -> Result<()> {
        check_name(&sheet.name, "its")?;
        sheet.sheet.size_mm().map_err(from_sheet)?;
        self.sheet_title_block_layout(sheet)?;
        if let Some(block) = &sheet.title_block {
            fields::check_block(block)?;
        }
        // Each override names a text cell of its block, and its text is a cell's.
        for name in sheet.title_block_overrides.keys() {
            let named = || {
                let other =
                    fields::standard_block_with(name).map(|block| format!("; the standard block \"{block}\" has one (\"title_block\": \"{block}\")"));
                format!("its title block has no text cell `{name}` to override{}", other.unwrap_or_default())
            };
            require(fields::overridable(sheet.title_block.as_ref(), name), named)?;
        }
        // Typed text by a cell's rule, a message by its id's; both count toward a cell's bytes.
        let overrides = sheet.title_block_overrides.values();
        let saved = overrides.clone().filter_map(|text| text.typed_text().or(text.message()));
        solidcraft_geom::cell::check_text(saved).map_err(|e| DocError::Invalid(e.to_string()))?;
        overrides.filter(|text| text.message().is_some()).try_for_each(PaperText::check).map_err(|e| DocError::Invalid(e.to_string()))?;
        require((MIN_DPI..=MAX_DPI).contains(&sheet.dpi), || format!("its pictures are {MIN_DPI} to {MAX_DPI} dpi"))?;
        match sheet.documents {
            Some(SheetComponent { source, .. }) => {
                let named = || format!("it documents source {}, which the drawing doesn't have", ids::encode(source));
                require(self.sources.iter().any(|s| s.id == source), named)
            }
            None => Ok(()),
        }
    }

    /// How a message names this drawing: by its name and id.
    pub fn label(&self) -> String {
        format!("drawing {:?} ({})", self.name, ids::encode(self.id))
    }
}

/// A design's drawings as read, each checked on its own already: in their order (by name, then id)
/// and keeping [`check_in_design`]'s rules.
pub fn in_design(drawings: Vec<Drawing>) -> Result<Vec<Arc<Drawing>>> {
    let mut drawings: Vec<_> = drawings.into_iter().map(Arc::new).collect();
    sort(&mut drawings);
    check_in_design(&drawings)?;
    Ok(drawings)
}

/// Plain JSON designs share the drawing writer's preservation rules for newer records.
pub(crate) fn serialize_inline<S: serde::Serializer>(drawings: &[Arc<Drawing>], serializer: S) -> std::result::Result<S::Ok, S::Error> {
    use serde::ser::{Error as _, SerializeSeq as _};

    let mut seq = serializer.serialize_seq(Some(drawings.len()))?;
    for drawing in drawings {
        if drawing.newer_file.is_some() {
            drawing.validate().map_err(S::Error::custom)?;
            seq.serialize_element(&drawing.saved_record().map_err(S::Error::custom)?)?;
        } else {
            let (plain, asides) = words::set_aside(drawing);
            if asides.is_empty() {
                seq.serialize_element(drawing)?;
            } else {
                seq.serialize_element(&words::Saved { drawing: &plain, paper_words: &asides })?;
            }
        }
    }
    seq.end()
}

/// Serialize a newer design's restored metadata with its editable drawing records.
pub(crate) struct InlineDocument<'a> {
    pub fields: &'a serde_json::Map<String, Value>,
    pub drawings: &'a [Arc<Drawing>],
}

impl Serialize for InlineDocument<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap as _;

        struct Drawings<'a>(&'a [Arc<Drawing>]);
        impl Serialize for Drawings<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
                serialize_inline(self.0, serializer)
            }
        }

        let mut map = serializer.serialize_map(Some(self.fields.len()))?;
        for (key, value) in self.fields {
            if key == "drawings" {
                map.serialize_entry(key, &Drawings(self.drawings))?;
            } else {
                map.serialize_entry(key, value)?;
            }
        }
        map.end()
    }
}

/// Put a design's drawings in their order: by name, then id. Nothing stores the order, so two
/// people adding drawings have nothing to merge.
pub fn sort(drawings: &mut [Arc<Drawing>]) {
    drawings.sort_by(|a, b| (&a.name, a.id).cmp(&(&b.name, b.id)));
}

/// The rules for a design's drawings: at most [`MAX_DRAWINGS`], and no two with one id.
pub fn check_in_design(drawings: &[Arc<Drawing>]) -> Result<()> {
    check_count(drawings.len())?;
    let mut seen = BTreeSet::new();
    drawings.iter().try_for_each(|d| take_id(&mut seen, d.id))
}

/// A drawing takes `id`, which no drawing before it in its design (`seen`) has.
fn take_id(seen: &mut BTreeSet<u64>, id: u64) -> Result<()> {
    require(seen.insert(id), || format!("two drawings have the id {}", ids::encode(id)))
}

/// A design of `count` drawings keeps the cap: what a reader checks before it reads any of them.
pub fn check_count(count: usize) -> Result<()> {
    require(count <= MAX_DRAWINGS, || format!("a design holds at most {MAX_DRAWINGS} drawings"))
}

/// Whether the drawing has no properties, so its file leaves them out.
fn no_properties(properties: &Arc<Metadata>) -> bool {
    properties.is_empty()
}

/// Whether the drawing's views follow the model as it changes, so its file leaves `updates` out.
fn follows_at_once(updates: &Updates) -> bool {
    *updates == Updates::Automatic
}

/// Adds `more` to `records`, each where its id puts it: the order every list of records after the
/// sheets keeps (the module's rule), whatever order they come in.
fn add_by_id<T>(records: &mut Vec<Arc<T>>, more: impl IntoIterator<Item = Arc<T>>, id: impl Fn(&T) -> u64) {
    records.extend(more);
    records.sort_by_key(|r| id(r));
}

/// Whether `records` are in the order [`add_by_id`] keeps.
fn in_id_order<T>(records: &[Arc<T>], id: impl Fn(&T) -> u64) -> bool {
    records.is_sorted_by_key(|r| id(r))
}

fn no_revisions(revisions: &Arc<RevisionRecord>) -> bool {
    **revisions == RevisionRecord::default()
}

/// `doc` without the drawings that break a rule, and a line naming each one left out and the
/// rule. Reading refuses a design whole for one such drawing, so a copy that must open again (an
/// autosave, a crash report's design) keeps the rest: the first [`MAX_DRAWINGS`], the first of
/// two with one id, and only those keeping their own rules and small enough to save.
pub fn openable(doc: &crate::Document) -> (Cow<'_, crate::Document>, Vec<String>) {
    let (mut seen, mut left_out) = (BTreeSet::new(), Vec::new());
    let kept: Vec<_> = doc
        .drawings
        .iter()
        .filter(|d| {
            // Its own rules and its size before its id: a drawing left out takes no id from a later one.
            let checked =
                check_count(seen.len() + 1).and_then(|()| d.validate()).and_then(|()| d.to_json().map(drop)).and_then(|()| take_id(&mut seen, d.id));
            checked.map_err(|e| left_out.push(format!("{} left out: {e}", d.label()))).is_ok()
        })
        .cloned()
        .collect();
    if left_out.is_empty() {
        return (Cow::Borrowed(doc), left_out);
    }
    let mut doc = doc.clone();
    doc.drawings = kept;
    (Cow::Owned(doc), left_out)
}

/// `Ok` when `ok`, else the rule `broken` names.
fn require(ok: bool, broken: impl FnOnce() -> String) -> Result<()> {
    if ok { Ok(()) } else { Err(DocError::Invalid(broken())) }
}

/// Why [`kept_by_number`] refuses an edit: a number past the list's end (`last`, its last number;
/// none when it is empty), a number given twice, or a count the record's own rule refuses.
#[derive(Debug)]
pub enum ByNumber {
    Past { last: Option<usize> },
    Twice,
    Count(DocError),
}

/// `list` edited by number, judged before anything it adds is looked up: the items it keeps, in
/// order, without those numbered in `remove` (each once, numbered as the list is now), or why not.
/// `added` more follow them, and `count`, the record's rule for how many it holds, judges the number
/// in all. A refusal's words are the caller's, as they name its list.
pub fn kept_by_number<T: Clone>(
    list: &[T],
    remove: &[usize],
    added: usize,
    count: impl FnOnce(usize) -> Result<()>,
) -> std::result::Result<Vec<T>, ByNumber> {
    if remove.iter().any(|at| *at >= list.len()) {
        return Err(ByNumber::Past { last: list.len().checked_sub(1) });
    }
    // Every number is in range here, so more numbers than items must repeat one: no sort needed.
    if remove.len() > list.len() {
        return Err(ByNumber::Twice);
    }
    let mut gone = remove.to_vec();
    gone.sort_unstable();
    if gone.windows(2).any(|pair| pair.first() == pair.get(1)) {
        return Err(ByNumber::Twice);
    }
    count(list.len().saturating_sub(gone.len()).saturating_add(added)).map_err(ByNumber::Count)?;
    Ok(list.iter().enumerate().filter(|(at, _)| gone.binary_search(at).is_err()).map(|(_, item)| item.clone()).collect())
}

/// A name: 1 to [`MAX_NAME_BYTES`] bytes, not only spaces, without control characters.
fn check_name(name: &str, whose: &str) -> Result<()> {
    require(!name.trim().is_empty() && name.len() <= MAX_NAME_BYTES && !name.chars().any(char::is_control), || {
        format!("{whose} name is 1 to {MAX_NAME_BYTES} bytes, not only spaces, without control characters")
    })
}

/// Whether `unit` is a length unit of the expression unit table, written as the table writes it:
/// what a drawing may fix its unit to, and what a hole callout's text takes.
pub(crate) fn is_length_unit(unit: &str) -> bool {
    unit.trim() == unit && expr::unit_info(unit).is_some_and(|(kind, _)| kind == expr::Kind::Length)
}

/// A well-formed language tag, as far as a drawing needs (RFC 5646 §2.1): 2 to
/// [`MAX_LANGUAGE_CHARS`] characters, subtags of 1 to 8 ASCII letters and digits joined by `-`,
/// the first of 2 to 8 letters (`en`, `en-GB`, `zh-Hans-CN`). Whether the subtags are registered
/// isn't checked, and a private-use tag alone (`x-…`) isn't taken.
fn is_language_tag(tag: &str) -> bool {
    let mut subtags = tag.split('-');
    let first = subtags.next().unwrap_or_default();
    (2..=MAX_LANGUAGE_CHARS).contains(&tag.len())
        && (2..=8).contains(&first.len())
        && first.bytes().all(|b| b.is_ascii_alphabetic())
        && subtags.all(|s| (1..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// Capture a present JSON field as `&RawValue` even when its value is `null`, while allowing
/// `#[serde(default)]` to leave an absent field as `None`.
fn deserialize_present_raw<'de, D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Option<&'de serde_json::value::RawValue>, D::Error> {
    <&'de serde_json::value::RawValue as Deserialize>::deserialize(d).map(Some)
}

/// Direct wire representation of a current-version [`Drawing`], accepting the set-aside image
/// fields (`image_files`, `placed_images`, `logo_cells`) without constructing a full `Value` tree.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DrawingWire<'a> {
    format: String,
    #[serde(default)]
    format_pending: Vec<String>,
    #[serde(with = "crate::ids")]
    id: u64,
    name: String,
    sources: Vec<Source>,
    #[serde(default)]
    properties: Arc<Metadata>,
    #[serde(default)]
    units: Units,
    #[serde(default)]
    drafting_profile: Option<DraftingProfile>,
    #[serde(default)]
    length_format: LengthFormat,
    #[serde(default)]
    show_units: bool,
    #[serde(default)]
    alternate_unit: Option<AlternateUnit>,
    #[serde(default)]
    dates: DateFormat,
    #[serde(default)]
    prints_as_saved: bool,
    #[serde(default)]
    paper_words: words::Asides,
    #[serde(default)]
    projection: Projection,
    #[serde(default)]
    updates: Updates,
    language: String,
    #[serde(default)]
    font: String,
    #[serde(default)]
    line_group: LineGroup,
    #[serde(default)]
    line_weights: LineWeights,
    #[serde(default)]
    line_colours: LayerColours,
    #[serde(default = "default_text_mm")]
    text_height: f64,
    #[serde(default)]
    tangent_edges: Option<crate::drawing_view::TangentEdges>,
    #[serde(default)]
    centre_style: Option<CentreStyle>,
    #[serde(default)]
    pitch_text: Option<String>,
    auto_centres: Option<auto_marks::AutoCentres>,
    #[serde(default)]
    dimension_spacing: Option<DimensionSpacing>,
    #[serde(default)]
    view_letters: ViewLetters,
    sheets: Vec<Arc<Sheet>>,
    #[serde(default)]
    views: Vec<Arc<View>>,
    #[serde(default)]
    thin_section_hatches: BTreeSet<HatchedSection>,
    #[serde(default)]
    cut_only_sections: BTreeMap<HatchedSection, CutOnly>,
    #[serde(default)]
    dimensions: Vec<Arc<Dimension>>,
    #[serde(default)]
    balloons: ById<Balloon>,
    #[serde(borrow, default, deserialize_with = "deserialize_present_raw")]
    images: Option<&'a serde_json::value::RawValue>,
    #[serde(borrow, default, deserialize_with = "deserialize_present_raw")]
    sheet_images: Option<&'a serde_json::value::RawValue>,
    #[serde(default)]
    tables: ById<SheetTable>,
    #[serde(default)]
    notes: ById<Note>,
    #[serde(default)]
    centre_marks: ById<CentreMark>,
    #[serde(default)]
    centre_lines: ById<CentreLine>,
    #[serde(default)]
    centre_circles: ById<CentreCircle>,
    #[serde(default)]
    symbols: ById<Symbol>,
    #[serde(default)]
    placed_symbols: ById<PlacedSymbol>,
    #[serde(default)]
    gdt_standard: Option<solidcraft_geom::gdt::Standard>,
    #[serde(default)]
    feature_frames: ById<gdt::FeatureFrame>,
    #[serde(default)]
    datum_features: ById<gdt::DatumFeature>,
    #[serde(default)]
    weld_annotations: ById<weld::WeldAnnotation>,
    #[serde(default)]
    revisions: Arc<RevisionRecord>,
    #[serde(default)]
    sketches: Vec<Arc<SheetSketch>>,
    #[serde(default)]
    fills: Vec<Arc<SketchFill>>,
    #[serde(default)]
    patterns: Vec<Arc<PatternSnapshot>>,
    #[serde(borrow, default, deserialize_with = "deserialize_present_raw")]
    image_files: Option<&'a serde_json::value::RawValue>,
    #[serde(borrow, default, deserialize_with = "deserialize_present_raw")]
    placed_images: Option<&'a serde_json::value::RawValue>,
    #[serde(borrow, default, deserialize_with = "deserialize_present_raw")]
    logo_cells: Option<&'a serde_json::value::RawValue>,
}

impl DrawingWire<'_> {
    fn into_drawing(self) -> Result<Drawing> {
        let mut d = Drawing {
            format: self.format,
            format_pending: self.format_pending,
            id: self.id,
            name: self.name,
            sources: self.sources,
            properties: self.properties,
            units: self.units,
            drafting_profile: self.drafting_profile,
            length_format: self.length_format,
            show_units: self.show_units,
            alternate_unit: self.alternate_unit,
            dates: self.dates,
            prints_as_saved: self.prints_as_saved,
            projection: self.projection,
            updates: self.updates,
            language: self.language,
            font: self.font,
            line_group: self.line_group,
            line_weights: self.line_weights,
            line_colours: self.line_colours,
            text_height: self.text_height,
            tangent_edges: self.tangent_edges,
            centre_style: self.centre_style,
            pitch_text: self.pitch_text,
            auto_centres: self.auto_centres,
            dimension_spacing: self.dimension_spacing,
            view_letters: self.view_letters,
            sheets: self.sheets,
            views: self.views,
            thin_section_hatches: self.thin_section_hatches,
            cut_only_sections: self.cut_only_sections,
            dimensions: self.dimensions,
            balloons: self.balloons,
            images: ById::default(),
            sheet_images: ById::default(),
            tables: self.tables,
            notes: self.notes,
            centre_marks: self.centre_marks,
            centre_lines: self.centre_lines,
            centre_circles: self.centre_circles,
            symbols: self.symbols,
            placed_symbols: self.placed_symbols,
            gdt_standard: self.gdt_standard,
            feature_frames: self.feature_frames,
            datum_features: self.datum_features,
            weld_annotations: self.weld_annotations,
            revisions: self.revisions,
            sketches: self.sketches,
            fills: self.fills,
            patterns: self.patterns,
            newer_file: None,
            load_warnings: Vec::new(),
        };
        words::take_back(&mut d, self.paper_words);
        image::take_back_typed(&mut d, self.images, self.sheet_images, self.image_files, self.placed_images, self.logo_cells).map_err(damaged)?;
        Ok(d)
    }
}

/// A file that breaks a rule of the record.
fn damaged(e: impl std::fmt::Display) -> DocError {
    DocError::Invalid(format!("damaged drawing: {e}"))
}

/// Format a direct streaming `serde_json::Error` matching `serde_json::from_value`'s message (no
/// trailing ` at line L column C` location suffix on data validation errors).
fn damaged_json(e: serde_json::Error) -> DocError {
    let text = e.to_string();
    let msg = if e.is_data() {
        let suffix = format!(" at line {} column {}", e.line(), e.column());
        text.strip_suffix(&suffix).unwrap_or(&text)
    } else {
        &text
    };
    DocError::Invalid(format!("damaged drawing: {msg}"))
}

fn from_sheet(e: drawing_sheet::Invalid) -> DocError {
    DocError::Invalid(e.to_string())
}

impl crate::Document {
    /// Whether a drawing of this design has anything to draw: a design with no features is empty.
    /// `drawing.create` refuses an empty design, and the app greys its New Drawing entry by the same rule.
    pub fn has_something_to_draw(&self) -> bool {
        !self.features.is_empty()
    }
}

/// What a new table's headings and a new view label's words print in English: this crate's tests have
/// no catalog.
#[cfg(test)]
pub(crate) fn english(text: &PaperText) -> Cow<'_, str> {
    Cow::Borrowed(text.typed_text().or_else(|| words::english(text.message()?)).unwrap_or_default())
}

impl Drawing {
    /// Follow simultaneous body renames in every saved model reference, including closed drawings.
    /// A view's hidden bodies (#22107) and a flat view's body stay as saved: neither follows a
    /// rename.
    pub(crate) fn rename_bodies(&mut self, renames: &std::collections::HashMap<&str, &str>) {
        self.each_reference_mut(&mut |r| {
            if let Some(&new) = renames.get(r.body.as_str()) {
                *r.body = new.to_string();
            }
        });
    }

    /// Call `f` with each saved reference to a body of the model, to change in place: those of
    /// the dimensions, balloons, centre annotations, notes, placed symbols, frames, datum features
    /// and weld symbols, and the edges a view's centre marks leave out. A centre annotation used as
    /// a point names no body itself. A view's hidden bodies and a flat view's body are not given.
    pub(crate) fn each_reference_mut(&mut self, f: &mut dyn FnMut(BodyReference<'_>)) {
        use dimension::{AngleLine, CentreEnd, DimensionKind as K, ModelEdge, ModelFace, ModelLine, ModelPoint};
        use note::{Anchor, Branch};
        type Visit<'v> = dyn FnMut(BodyReference<'_>) + 'v;
        fn edge(e: &mut ModelEdge, f: &mut Visit<'_>) {
            f(BodyReference { body: &mut e.body, feature: Some(&mut e.origin_feature), path: Some(&mut e.path), names: vec![&mut e.name] });
        }
        fn face(e: &mut ModelFace, f: &mut Visit<'_>) {
            f(BodyReference { body: &mut e.body, feature: Some(&mut e.origin_feature), path: Some(&mut e.path), names: vec![&mut e.name] });
        }
        fn line(l: &mut ModelLine, f: &mut Visit<'_>) {
            match l {
                ModelLine::Edge(e) => edge(e, f),
                ModelLine::Axis(a) => face(a, f),
            }
        }
        fn point(p: &mut ModelPoint, f: &mut Visit<'_>) {
            match p {
                ModelPoint::Body(p) => f(BodyReference {
                    body: &mut p.body,
                    feature: Some(&mut p.origin_feature),
                    path: Some(&mut p.path),
                    names: p.edges.iter_mut().collect(),
                }),
                ModelPoint::Intersection(p) => {
                    line(&mut p.intersection.a, f);
                    line(&mut p.intersection.b, f);
                }
                // A centre annotation names no body: its own references are given with it.
                ModelPoint::Centre(_) => {}
                ModelPoint::Crossing(p) => edge(&mut p.crossing.edge, f),
            }
        }
        fn arm(a: &mut dimension::AngleArm, f: &mut Visit<'_>) {
            match a {
                dimension::AngleArm::Edge(e) => edge(e, f),
                dimension::AngleArm::Axis(l) => face(&mut l.axis, f),
            }
        }
        fn anchor(a: &mut Anchor, f: &mut Visit<'_>) {
            match a {
                Anchor::Edge { edge: e, .. } => edge(e, f),
                Anchor::Corner { point: p, .. } => point(p, f),
                // A centre annotation is given with the annotation.
                Anchor::Sheet(_) | Anchor::View(_) | Anchor::Centre { .. } => {}
            }
        }
        fn controls(c: &mut gdt::Controls, f: &mut Visit<'_>) {
            match c {
                gdt::Controls::Edge { edge: e, .. } | gdt::Controls::Axis(gdt::AxisPick::Edge { edge: e, .. }) => edge(e, f),
                gdt::Controls::Face { face: e, .. } | gdt::Controls::Axis(gdt::AxisPick::Face { face: e, .. }) => face(e, f),
                gdt::Controls::Dimension(_) => {}
            }
        }
        // Every field by name, so one added later does not build until it says here whether it refers to
        // the model. The first eleven are the ones gone through below.
        let Drawing {
            views: _,
            dimensions: _,
            balloons: _,
            centre_marks: _,
            centre_lines: _,
            centre_circles: _,
            notes: _,
            placed_symbols: _,
            feature_frames: _,
            datum_features: _,
            weld_annotations: _,
            format: _,
            format_pending: _,
            id: _,
            name: _,
            sources: _,
            properties: _,
            units: _,
            drafting_profile: _,
            length_format: _,
            alternate_unit: _,
            dates: _,
            prints_as_saved: _,
            projection: _,
            updates: _,
            language: _,
            font: _,
            line_group: _,
            line_weights: _,
            line_colours: _,
            text_height: _,
            tangent_edges: _,
            centre_style: _,
            pitch_text: _,
            auto_centres: _,
            dimension_spacing: _,
            view_letters: _,
            sheets: _,
            thin_section_hatches: _,
            cut_only_sections: _,
            images: _,
            sheet_images: _,
            tables: _,
            symbols: _,
            gdt_standard: _,
            revisions: _,
            sketches: _,
            fills: _,
            patterns: _,
            newer_file: _,
            show_units: _,
            load_warnings: _,
        } = &*self;
        for view in &mut self.views {
            let v = Arc::make_mut(view);
            if let Some(marks) = &mut v.centre_marks {
                for e in &mut marks.exclude {
                    edge(e, f);
                }
            }
        }
        for d in &mut self.dimensions {
            match &mut Arc::make_mut(d).kind {
                K::Linear { a, b, .. } => {
                    point(a, f);
                    point(b, f);
                }
                K::Length { edge: e, .. } | K::Radial { edge: e, .. } => edge(e, f),
                K::Angle { a, b, .. } => {
                    arm(a, f);
                    arm(b, f);
                }
                K::Chain { points, .. } => {
                    for p in points {
                        point(p, f);
                    }
                }
                K::Baseline { origin, targets, .. } | K::Ordinate { origin, targets, .. } => {
                    point(origin, f);
                    for p in targets {
                        point(p, f);
                    }
                }
                K::Cylinder { face: e } | K::Sphere { face: e } | K::Cone { face: e } | K::Torus { face: e } => face(e, f),
                K::Faces { a, b, .. } => {
                    face(a, f);
                    face(b, f);
                }
                K::Silhouettes { a, b, .. } => {
                    face(&mut a.face, f);
                    face(&mut b.face, f);
                }
                // Its circle's holes are given with the circle.
                K::Pitch { .. } => {}
                // A centre annotation end is given with the annotation.
                K::Centres { a, b, .. } => {
                    for end in [a, b] {
                        match end {
                            CentreEnd::Point(p) => point(p, f),
                            CentreEnd::Edge(e) => edge(e, f),
                            _ => {}
                        }
                    }
                }
                K::CentreAngle { a, b, .. } => {
                    for l in [a, b] {
                        if let AngleLine::Edge(e) | AngleLine::Radius { hole: e, .. } = l {
                            edge(e, f);
                        }
                    }
                }
                K::FlatDistance { body, .. } | K::FlatLength { body, .. } | K::FlatRadial { body, .. } => {
                    f(BodyReference { body, feature: None, path: None, names: Vec::new() });
                }
            }
        }
        for b in self.balloons.iter_mut() {
            edge(&mut Arc::make_mut(b).edge, f);
        }
        for m in self.centre_marks.iter_mut() {
            let m = Arc::make_mut(m);
            edge(&mut m.edge, f);
            if let Some(along) = &mut m.along {
                edge(along, f);
            }
        }
        for c in self.centre_circles.iter_mut() {
            for hole in &mut Arc::make_mut(c).holes {
                edge(hole, f);
            }
        }
        for l in self.centre_lines.iter_mut() {
            match &mut Arc::make_mut(l).runs {
                centre_line::LineEnds::Points { a, b } => {
                    point(a, f);
                    point(b, f);
                }
                centre_line::LineEnds::Between { a, b } => {
                    edge(a, f);
                    edge(b, f);
                }
            }
        }
        for n in self.notes.iter_mut() {
            let n = Arc::make_mut(n);
            anchor(&mut n.anchor, f);
            for b in &mut n.branches {
                match b {
                    Branch::Edge(e) => edge(e, f),
                    Branch::Corner(p) => point(p, f),
                    Branch::Centre(_) => {}
                }
            }
        }
        for s in self.placed_symbols.iter_mut() {
            anchor(&mut Arc::make_mut(s).anchor, f);
        }
        for fr in self.feature_frames.iter_mut() {
            controls(&mut Arc::make_mut(fr).controls, f);
        }
        for d in self.datum_features.iter_mut() {
            controls(&mut Arc::make_mut(d).controls, f);
        }
        for w in self.weld_annotations.iter_mut() {
            controls(&mut Arc::make_mut(w).controls, f);
        }
    }
}

/// One saved reference of a drawing to a body of the model ([`Drawing::each_reference_mut`]), to
/// change in place.
pub(crate) struct BodyReference<'a> {
    /// The body's name.
    pub body: &'a mut String,
    /// The feature that made the body; `None` for a flat view's dimension, which names the body only.
    pub feature: Option<&'a mut u64>,
    /// The occurrences the body is placed through, from the top; `None` as for `feature`.
    pub path: Option<&'a mut Vec<u64>>,
    /// The persistent names of its faces or edges it names.
    pub names: Vec<&'a mut String>,
}

/// `drawing` with the bodies of `renames` (name to new name) renamed in its model references, all
/// at once, so names may chain or swap. `None` when it refers to none of them.
pub(crate) fn with_bodies_renamed(drawing: &Drawing, renames: &[(&str, &str)]) -> Option<Drawing> {
    if renames.is_empty() {
        return None;
    }
    let map: std::collections::HashMap<&str, &str> = renames.iter().copied().collect();
    let mut out = drawing.clone();
    out.rename_bodies(&map);
    (out != *drawing).then_some(out)
}

/// `drawing` with the parameters its sheet sketches use renamed by `rename`, which rewrites one
/// expression, and how many expressions changed. `None` when none does.
pub(crate) fn with_params_renamed(drawing: &Drawing, old: &str, new: &str, rename: &dyn Fn(&str) -> String) -> Result<Option<(Drawing, usize)>> {
    let mut changed = Vec::new();
    for (at, record) in drawing.sketches.iter().enumerate() {
        if let Some((next, count)) = record.with_params_renamed(old, new, rename)? {
            changed.push((at, next, count));
        }
    }
    if changed.is_empty() {
        return Ok(None);
    }
    let mut out = drawing.clone();
    let mut n = 0;
    for (at, next, count) in changed {
        if let Some(slot) = out.sketches.get_mut(at) {
            *slot = Arc::new(next);
            n += count;
        }
    }
    Ok(Some((out, n)))
}

/// `drawing`, taken from another step of the design's history, with the parameters named as they
/// are now: `renames` (name to new name), all at once.
pub fn with_params_as_named(drawing: &Drawing, renames: &std::collections::BTreeMap<String, String>) -> Option<Drawing> {
    let rename = |e: &str| crate::expr::rename_references(e, &|name| renames.get(name).map(String::as_str));
    if renames.is_empty() {
        return None;
    }
    // The names were taken by a rename that checked the lengths.
    with_params_renamed(drawing, "", "", &rename).ok().flatten().map(|(drawing, _)| drawing)
}

#[cfg(test)]
#[path = "drawing_tests.rs"]
mod tests;

#[test]
fn a_drawing_keeps_its_saved_drafting_profile() {
    let mut drawing = tests::plate();
    let saved = drawing.to_json().unwrap();
    let value: Value = serde_json::from_str(&saved).unwrap();
    assert!(value.get("drafting_profile").is_none());
    assert_eq!(Drawing::from_json(&saved).unwrap().drafting_profile().id, "iso_decimal_point");

    let profile = DraftingProfile::library().into_iter().find(|p| p.id == "asme_y14_5").unwrap();
    drawing.drafting_profile = Some(profile.clone());
    let saved = drawing.to_json().unwrap();
    assert_eq!(Drawing::from_json(&saved).unwrap().drafting_profile(), &profile);
    let mut value: Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(Drawing::from_value(value.clone()).unwrap().drafting_profile(), &profile);
    value["drafting_profile"]["version"] = serde_json::json!(0);
    assert!(Drawing::from_json(&value.to_string()).unwrap_err().to_string().contains("version starts at 1"));
}
