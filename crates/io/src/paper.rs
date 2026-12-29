//! A sheet's paper scene (`geom::paper`) in a file: SVG (A3, #4890), sheet PNG (A4), PDF (P1) and
//! DXF.

use std::fmt::Write;

pub use solidcraft_color::SheetLines;
use solidcraft_geom::paper::line::{Layer, LayerColours, Pen};
use solidcraft_geom::paper::{Grid, GridItem, Item, ObjectKind};

use crate::{IoError, Result};

mod dxf;
mod flatten;
mod pdf;
mod png;
mod svg;

pub use dxf::{DxfReport, paper_dxf};
pub use pdf::{
    PdfMetadata, PdfOptions, PdfPictures, PdfReport, PdfText, paper_pdf, paper_pdf_pages, paper_pdf_pages_with, paper_pdf_pages_with_metadata,
};
pub use png::{DPI, MAX_PICTURE_DPI, MAX_POINTS, PICTURE_DPI, PngColour, PngOptions, PngReport, paper_png, paper_png_with};
pub use svg::{SvgReport, paper_svg, paper_svg_on};

/// A coloured paper a sheet can be exported on, besides the default white (#10679). It belongs to
/// the export: a sheet holds no colour, and nothing here is saved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaperColour {
    /// The deep end of the blueprint in the macOS installer art (`make_background.py`).
    Blueprint,
    /// The pigment's listed value.
    PrussianBlue,
}

impl PaperColour {
    /// What is drawn on either paper: lines, dimensions and text. The installer art's line colour.
    pub const INK: [u8; 3] = [0xE2, 0xEE, 0xFC];

    /// The paper, as sRGB.
    pub const fn rgb(self) -> [u8; 3] {
        match self {
            PaperColour::Blueprint => [0x12, 0x3A, 0x76],
            PaperColour::PrussianBlue => [0x00, 0x31, 0x53],
        }
    }
}

/// What a mark on a sheet draws, for the colour it is drawn in (#18989). The page and every writer
/// ask [`line_role`], so a kind of line is the same colour wherever it shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineRole {
    /// Visible edges, hatching, borders, the title block, tables, sketches: the sheet's ink.
    Ink,
    Hidden,
    Centre,
    /// Dimension, extension and leader lines, arrowheads and a balloon's circle.
    Line,
    /// The words of dimensions, notes, balloons and view labels.
    Text,
}

impl LineRole {
    /// Its colour: `ink`, or one of `lines` (hidden, centre, line, text: [`SheetLines::all`]'s order).
    pub fn colour<T: Copy>(self, ink: T, lines: [T; 4]) -> T {
        let [hidden, centre, line, text] = lines;
        match self {
            LineRole::Ink => ink,
            LineRole::Hidden => hidden,
            LineRole::Centre => centre,
            LineRole::Line => line,
            LineRole::Text => text,
        }
    }
}

/// What [`line_role`] reads of an item: a stroke's number of dash lengths, or what else it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Stroke { dashes: Option<usize> },
    Fill,
    Text,
    Picture,
}

impl From<&Item> for Shape {
    fn from(item: &Item) -> Self {
        match item {
            Item::Stroke { pattern, .. } => Shape::Stroke { dashes: pattern.as_ref().map(|p| p.lengths_mm.len()) },
            Item::Fill { .. } => Shape::Fill,
            Item::Text(_) => Shape::Text,
            Item::Picture(_) => Shape::Picture,
        }
    }
}

impl From<&GridItem> for Shape {
    fn from(item: &GridItem) -> Self {
        match item {
            GridItem::Stroke { dashes, .. } => Shape::Stroke { dashes: dashes.as_ref().map(|d| d.lengths.len()) },
            GridItem::Fill { .. } => Shape::Fill,
            GridItem::Text { .. } => Shape::Text,
            GridItem::Picture { .. } => Shape::Picture,
        }
    }
}

/// A dashed line's role by its pattern, as ISO 128-20 names the line types: a dash and a gap
/// (type 02, dashed) is a hidden line; any longer pattern (types 04 and 05, chain) a centre line.
pub fn dashed_role(lengths: usize) -> LineRole {
    if lengths == 2 { LineRole::Hidden } else { LineRole::Centre }
}

/// The role of an item of `shape` in a group of `kind`. Every kind is named, with no catch-all: a
/// new kind of object chooses its colour here.
pub fn line_role(kind: ObjectKind, shape: Shape) -> LineRole {
    match kind {
        // A view's dashed lines are its hidden lines and its chain lines (centre lines, a flat
        // pattern's bend lines); the rest is what the view shows.
        ObjectKind::View => match shape {
            Shape::Stroke { dashes: Some(lengths) } => dashed_role(lengths),
            Shape::Stroke { dashes: None } | Shape::Fill | Shape::Text | Shape::Picture => LineRole::Ink,
        },
        // Annotation: its lines, leaders and arrowheads, and its words. A feature control frame, a
        // datum feature symbol and a weld symbol are annotations too, painted with the dimensions
        // ([`ObjectKind::band`]).
        ObjectKind::Dimension
        | ObjectKind::Note
        | ObjectKind::Balloon
        | ObjectKind::FeatureFrame
        | ObjectKind::DatumFeature
        | ObjectKind::WeldAnnotation => match shape {
            Shape::Text => LineRole::Text,
            Shape::Stroke { .. } | Shape::Fill => LineRole::Line,
            Shape::Picture => LineRole::Ink,
        },
        // Centre marks and centre lines, drawn solid or as chain lines.
        ObjectKind::CentreMark | ObjectKind::CentreLine => match shape {
            Shape::Stroke { .. } | Shape::Fill => LineRole::Centre,
            Shape::Text => LineRole::Text,
            Shape::Picture => LineRole::Ink,
        },
        // A view label's words; a detail view's outline and the rest stay ink.
        ObjectKind::ViewLabel => match shape {
            Shape::Text => LineRole::Text,
            Shape::Stroke { .. } | Shape::Fill | Shape::Picture => LineRole::Ink,
        },
        ObjectKind::SheetBorder
        | ObjectKind::DrawingBorder
        | ObjectKind::TitleBlock
        | ObjectKind::PartsList
        | ObjectKind::RevisionTable
        | ObjectKind::SheetImage
        | ObjectKind::RevisionTag
        | ObjectKind::Sketch
        | ObjectKind::Provenance
        | ObjectKind::Fill
        | ObjectKind::PlacedSymbol => LineRole::Ink,
    }
}

/// The layer of a `shape` in a group of `kind`, whose colour a drawing may set (#33220): the one its
/// stroke is `on`, else what the kind and the dashes say. None for what no layer holds: pictures
/// and an export's stamp. Every kind is named, as in
/// [`line_role`].
pub fn layer(kind: ObjectKind, shape: Shape, on: Option<Layer>) -> Option<Layer> {
    if on.is_some() {
        return on;
    }
    let dashed = |lengths| if dashed_role(lengths) == LineRole::Hidden { Pen::Hidden } else { Pen::Centre };
    let pen = match (kind, shape) {
        (_, Shape::Picture) => return None,
        (ObjectKind::SheetImage | ObjectKind::Provenance, _) => return None,
        (ObjectKind::DrawingBorder | ObjectKind::SheetBorder | ObjectKind::TitleBlock, _) => return Some(Layer::TitleBlock),
        (ObjectKind::PartsList | ObjectKind::RevisionTable, _) => return Some(Layer::Table),
        (ObjectKind::Fill, _) => return Some(Layer::SketchFill),
        (_, Shape::Text) => return Some(Layer::Text),
        (ObjectKind::View, Shape::Stroke { dashes }) => dashes.map_or(Pen::Visible, dashed),
        // A cut face too thin to hatch, painted solid.
        (ObjectKind::View, Shape::Fill) => Pen::Hatching,
        (ObjectKind::Dimension, _) => Pen::Dimension,
        (ObjectKind::Note | ObjectKind::Balloon | ObjectKind::RevisionTag, _) => return Some(Layer::Notes),
        (ObjectKind::FeatureFrame | ObjectKind::DatumFeature | ObjectKind::WeldAnnotation | ObjectKind::PlacedSymbol, _) => {
            return Some(Layer::Symbol);
        }
        (ObjectKind::CentreMark | ObjectKind::CentreLine, _) => Pen::Centre,
        // A cutting line is a chain line with arrowheads; a detail's outline is solid.
        (ObjectKind::ViewLabel, Shape::Stroke { dashes: None }) => Pen::Dimension,
        (ObjectKind::ViewLabel, _) => Pen::SectionLine,
        (ObjectKind::Sketch, Shape::Stroke { dashes: Some(lengths) }) => dashed(lengths),
        (ObjectKind::Sketch, _) => Pen::Sketch,
    };
    Some(Layer::Pen(pen))
}

/// What a mark is coloured by: its layer, for the drawing's own colour, and its role, for the colour it
/// has without one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarkInk {
    pub role: LineRole,
    pub layer: Option<Layer>,
}

impl From<Layer> for MarkInk {
    /// What a layer's own marks are coloured by, for a sample of its colour.
    fn from(layer: Layer) -> MarkInk {
        let role = match layer {
            Layer::Pen(Pen::Hidden) => LineRole::Hidden,
            Layer::Pen(Pen::Centre) => LineRole::Centre,
            Layer::Pen(Pen::Dimension) | Layer::Notes => LineRole::Line,
            Layer::Pen(Pen::Visible | Pen::Tangent | Pen::SectionLine | Pen::Hatching | Pen::SectionOutline | Pen::Sketch)
            | Layer::Thread
            | Layer::Reference
            | Layer::SketchFill
            | Layer::TitleBlock
            | Layer::Table => LineRole::Ink,
            // Its weld symbols and frames; a placed symbol is ink.
            Layer::Symbol => LineRole::Line,
            Layer::Text => LineRole::Text,
        };
        MarkInk { role, layer: Some(layer) }
    }
}

impl MarkInk {
    /// A mark of `shape` in a group of `kind`, `on` the layer its stroke names, when it names one. A sketch's
    /// line put on another layer has that layer's role too, so it looks as that layer's lines do.
    pub fn new(kind: ObjectKind, shape: Shape, on: Option<Layer>) -> MarkInk {
        let role = match (kind, on) {
            (ObjectKind::Sketch, Some(Layer::Pen(Pen::Hidden))) => LineRole::Hidden,
            (ObjectKind::Sketch, Some(Layer::Pen(Pen::Centre))) => LineRole::Centre,
            (ObjectKind::Sketch, Some(Layer::Pen(Pen::Dimension))) => LineRole::Line,
            _ => line_role(kind, shape),
        };
        MarkInk { role, layer: layer(kind, shape, on) }
    }

    /// `item`'s in a group of `kind`.
    pub fn of(kind: ObjectKind, item: &Item) -> MarkInk {
        let on = if let Item::Stroke { layer, .. } = item { *layer } else { None };
        MarkInk::new(kind, item.into(), on)
    }

    /// `item`'s in a group of `kind`, on the grid.
    fn on_grid(kind: ObjectKind, item: &GridItem) -> MarkInk {
        let on = if let GridItem::Stroke { layer, .. } = item { *layer } else { None };
        MarkInk::new(kind, item.into(), on)
    }
}

/// The colours a writer draws in on white paper: `None` stands for the ink.
#[derive(Clone, Copy, Debug)]
struct WhiteInks {
    lines: SheetLines,
    own: LayerColours,
}

impl WhiteInks {
    /// The colour of `ink`, the drawing's own for its layer over its role's; none for the sheet's ink.
    fn colour(&self, ink: MarkInk) -> Option<[u8; 3]> {
        ink.layer.and_then(|layer| self.own.get(layer)).or_else(|| ink.role.colour(None, self.lines.all().map(Some)))
    }
}

/// How a sheet file colours its lines on white paper. On a blue paper, and in a grey or black and
/// white PNG, every mark is the one ink either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lines {
    /// Each kind of line in its colour in this set: [`SheetLines::LIGHT`], or a person's own.
    Kinds(SheetLines),
    /// As `Kinds`, with the colours the drawing sets for its layers over them (#33220).
    Layers(SheetLines, LayerColours),
    /// Every mark in black.
    Black,
}

/// One ink: a file's lines are black unless its kinds of line are asked for (#18991).
impl Default for Lines {
    fn default() -> Self {
        Lines::Black
    }
}

impl Lines {
    /// The colours a writer draws each kind of line in on white paper, or `None` for one ink.
    fn on_white(self) -> Option<WhiteInks> {
        match self {
            Lines::Kinds(lines) => Some(WhiteInks { lines, own: LayerColours::default() }),
            Lines::Layers(lines, own) => Some(WhiteInks { lines, own }),
            Lines::Black => None,
        }
    }
}

/// Grid steps written as millimetres onto `out`, on a grid of 10^`decimals` steps a millimetre:
/// the integer part, then up to `decimals` decimals without trailing zeros. No exponent, no "-0",
/// nothing that depends on the locale.
fn push_mm(out: &mut String, n: i64, decimals: u32) {
    let unit = 10_u64.pow(decimals);
    let (sign, n) = if n < 0 { ("-", n.unsigned_abs()) } else { ("", n.unsigned_abs()) };
    let (whole, mut part, mut digits) = (n / unit, n % unit, decimals as usize);
    let _ = write!(out, "{sign}{whole}");
    if part != 0 {
        while part % 10 == 0 {
            (part, digits) = (part / 10, digits - 1);
        }
        let _ = write!(out, ".{part:0digits$}");
    }
}

/// A writer's numbers: millimetres on a grid of 10^`decimals` steps a millimetre, written with up
/// to that many decimals. One value, so a writer's grid and its number text can't disagree.
#[derive(Clone, Copy)]
struct Decimals(u32);

/// Whole nanometres: SVG's numbers, and the grid PNG draws on.
const NANOMETRES: Decimals = Decimals(6);
/// 10 nm: PDF's numbers, Annex C's five decimals.
const TEN_NANOMETRES: Decimals = Decimals(5);

impl Decimals {
    /// Steps a millimetre.
    const fn per_mm(self) -> f64 {
        10_u64.pow(self.0) as f64
    }

    /// The grid the writer puts a scene on.
    fn grid(self) -> Result<Grid> {
        Grid::new(self.per_mm()).ok_or_else(|| IoError::Invalid(format!("a paper writer has no grid of {} decimals", self.0)))
    }

    /// Grid steps written as millimetres onto `out` ([`push_mm`]).
    fn push(self, out: &mut String, n: i64) {
        push_mm(out, n, self.0);
    }
}

/// Every grid a paper writer puts a scene on, finest first: for a check that a mark survives every
/// writer (the engine's hatch dots).
pub fn writer_grids() -> Result<[Grid; 2]> {
    Ok([NANOMETRES.grid()?, TEN_NANOMETRES.grid()?])
}

#[cfg(test)]
#[path = "paper_tests.rs"]
mod tests;
