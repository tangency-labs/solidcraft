//! A title block's text (#3875, #4890 B3): what each text cell shows on a sheet, and the block's
//! labels and values set on paper by the cell text rule ([`solidcraft_geom::cell`]), in the
//! drawing's font and language.
//!
//! - [`shown`] works out each text cell's text: what is typed over it on the sheet, plain or styled
//!   with fields of its own (#19010), or its content, with each field read ([`read`],
//!   [`Values::text`]). `drawing.inspect` lists it, and the sheet scene sets it. A note's text reads its fields by the same [`read`], and a dimension's text the
//!   fields it names by the same values ([`dimension_texts`]).
//! - [`lay`] measures each label as one line at its place, and each value's lines in its value box,
//!   broken between words to the box's width when its fit wraps. A label or a line too wide is set
//!   smaller, then clipped; what else doesn't fit is shown whole. Each is noted ([`Warning`]). A text the drawing's font can't set is left off the sheet and noted
//!   with why, so one name in a script no font has never fails the sheet or its export. The window's
//!   sheet doesn't wait for the search for fonts to fall back to: a text it is still looking for is
//!   off the sheet until then ([`Laid::pending`]), never noted as refused.
//!   `drawing.inspect` reads the notes; the sheet scene sets what was measured ([`Laid::set`]),
//!   without measuring again.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use cad_values::Vec2;
use solidcraft_doc::bom::{Mass, Tree};
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::cell_content::Typed;
use solidcraft_doc::drawing::design_info::{InfoRow, info_rows};
use solidcraft_doc::drawing::dimension::{text_fields, text_with_fields};
use solidcraft_doc::drawing::fields::{Component, Documented, ParamField, SHEET_METAL, SheetBody, SheetMetal, Values};
use solidcraft_doc::drawing::note::Anchor;
use solidcraft_doc::drawing::rich_content::RichContent;
use solidcraft_doc::{Document, ModelState};
use solidcraft_geom::cell::{Content, HAlign, Part, Source, Warning, place_lines};
use solidcraft_geom::drawing_sheet::{LabelAlign, SheetLayout};
use solidcraft_geom::paper::text::{Font, TextRun};
use solidcraft_geom::title_block::{CellKind, MassUnit, TextCell, TitleBlock, TitleBlockLayout};
use solidcraft_geom::{Aabb2, EPS, Seg2Geom};
use solidcraft_sketch::{LineBreaks, Outcome, PaperFonts, PaperLines, PaperRichLines, Rich, RichStroke, SketchError, TextAlign, TextStyle};

use crate::Session;

/// A text cell as its sheet shows it: its name, its text, and the value typed text hides.
#[derive(Clone, Debug, PartialEq)]
pub struct CellText {
    pub name: String,
    pub text: String,
    /// Its text with its styles, when what is typed over it has any or reads a field: `text` is what
    /// that says.
    pub styled: Option<Rich<String>>,
    /// Where its plain text may break ([`solidcraft_doc::drawing::Sheet::line_breaks`]); styled text always
    /// breaks inside Japanese and Chinese text too.
    pub breaks: LineBreaks,
    /// The cell's own value, when text typed over it is shown instead.
    pub replaced: Option<String>,
}

/// What a cell's text on paper says of itself: what doesn't fit, or why the text is off the sheet.
#[derive(Clone, Debug, PartialEq)]
pub enum Note {
    Fit(Warning),
    Refused(String),
}

/// A block's text measured in its cells: each label's and value's lines with where the first
/// starts, in cell order (each cell's label, then its value), and each cell's notes by its name.
#[derive(Debug, Default)]
pub struct Laid {
    texts: Vec<(CellLines, Vec2)>,
    pub notes: Vec<(String, Note)>,
    /// Whether a text is off the sheet only until the search for a font to fall back to answers.
    pub pending: bool,
}

/// A block's text set on paper: its runs in cell order, and the fonts they are set in (a font may be
/// listed more than once; the scene keeps each once).
#[derive(Clone, Debug, Default)]
pub struct Set {
    pub runs: Vec<TextRun>,
    /// What the block's styled cells draw beside their runs: underlines and strikethroughs.
    pub strokes: Vec<RichStroke>,
    /// The frame's text, set apart from the block's ([`lay_frame`]): it belongs to the border, which
    /// a sheet has with no title block.
    pub frame: Vec<TextRun>,
    pub fonts: Vec<Font>,
}

impl Set {
    /// The faces it is set in, each once, in order of id: one family name can mean another face once
    /// a font is installed or removed, and that face has another id.
    pub fn faces(&self) -> Vec<[u8; 32]> {
        let ids: std::collections::BTreeSet<[u8; 32]> = self.fonts.iter().map(|font| font.id).collect();
        ids.into_iter().collect()
    }
}

/// The text cells of sheet `at`'s title block as the sheet shows them, in the block's order: each
/// the text typed over it, or its content as [`read`] reads it. A cell that shows a logo shows no
/// text (`TextCell::image`).
pub fn shown(s: &Session, tree: &mut Tree<'_>, d: &Drawing, at: usize) -> Vec<CellText> {
    let mut out = Vec::new();
    shown_with(s, tree, d, at, |cell, _, _| out.push(cell));
    out
}

/// [`shown`], each cell given to `each` with the content it shows (its own, or what is typed over it) and
/// the values its fields read, for a caller that reads more of them than the sheet shows
/// (`drawing.check`'s empty fields).
pub fn shown_with(s: &Session, tree: &mut Tree<'_>, d: &Drawing, at: usize, mut each: impl FnMut(CellText, &Content, &Values)) {
    let Some(sheet) = d.sheets.get(at) else { return };
    let Some(block) = &sheet.title_block else { return };
    let texts: Vec<(&String, &Content, MassUnit)> = block
        .cells
        .iter()
        .filter_map(|cell| match &cell.kind {
            CellKind::Text(text) if text.image.is_none() => Some((&cell.name, &text.content, text.mass_unit())),
            _ => None,
        })
        .collect();
    // The fields of a cell's styled content are read with its own: each cell in its own mass unit.
    let typed: Vec<Content> = sheet.title_block_content.values().map(RichContent::joined).collect();
    let resolved = SheetValues::new(s, tree, d, at, texts.iter().map(|(_, content, _)| *content).chain(&typed));
    for &(name, content, mass_unit) in &texts {
        resolved.with(mass_unit, |values| {
            let value = values.text(content);
            let name = name.clone();
            match sheet.typed(&name) {
                Some(Typed::Text(typed)) => {
                    let shows = Content(vec![Part::Text(typed.into())]);
                    let breaks = sheet.line_breaks(&name);
                    each(CellText { name, text: typed.into(), styled: None, breaks, replaced: Some(value) }, &shows, values);
                }
                Some(Typed::Content(typed)) => {
                    let said = typed.said(typed.reads().iter().map(|content| values.text(content)).collect());
                    let text = said.text();
                    each(CellText { name, text, styled: Some(said), breaks: LineBreaks::ByScript, replaced: Some(value) }, &typed.joined(), values);
                }
                None => each(CellText { name, text: value, styled: None, breaks: LineBreaks::AtSpaces, replaced: None }, content, values),
            }
        });
    }
}

/// `contents` as sheet `at` of `d` shows them, in their order: text as written, each field read
/// ([`Values::text`]). The component the sheet documents is weighed in `tree` only when a field reads
/// its material or mass. A title block's cells and a note's text read their fields by this one rule.
pub fn read<'c>(s: &Session, tree: &mut Tree<'_>, d: &Drawing, at: usize, contents: impl Iterator<Item = &'c Content> + Clone) -> Vec<String> {
    with_values(s, tree, d, at, contents.clone(), |values| contents.map(|content| values.text(content)).collect())
}

/// `answer` given what sheet `at` of `d` reads its fields from ([`Values`]), for `contents`: the
/// component the sheet documents, in the design its source names ([`Session::drawn`]; one that
/// can't be read has nothing to show), weighed in `tree`, the tree of `s`'s design, only when one of
/// them reads its material or mass, and its sheet metal bodies read ([`sheet_metal`]) only when one
/// reads a sheet metal field. [`read`] and a note's inspect read through this one rule; a placed
/// symbol's answers its prompts as well ([`Values::answers`]).
pub fn with_values<'c, R>(
    s: &Session,
    tree: &mut Tree<'_>,
    d: &Drawing,
    at: usize,
    contents: impl Iterator<Item = &'c Content>,
    answer: impl FnOnce(&Values) -> R,
) -> R {
    SheetValues::new(s, tree, d, at, contents).with(MassUnit::default(), answer)
}

/// The texts of dimensions `ids` of `d` that name their sheet's fields, each with them written in as
/// a note on that sheet reads them ([`with_values`]), by dimension: what
/// [`solidcraft_doc::Document::resolve_dimensions_with`] shows in place of each one's own. A text that
/// names no field costs a read of it here, nothing more; the component a sheet documents is weighed
/// once for all its texts, and only when one of them reads its material or mass.
pub fn dimension_texts(s: &Session, d: &Drawing, ids: &[u64]) -> BTreeMap<u64, String> {
    let mut on: BTreeMap<usize, Vec<(u64, &str, Content)>> = BTreeMap::new();
    for &id in ids {
        let Some(dimension) = d.dimension(id) else { continue };
        let Some(text) = dimension.override_text.as_deref() else { continue };
        let fields = text_fields(text);
        if let (false, Some(at)) = (fields.0.is_empty(), d.sheet_of(&Anchor::View(dimension.view))) {
            on.entry(at).or_default().push((id, text, fields));
        }
    }
    let mut texts = BTreeMap::new();
    if on.is_empty() {
        return texts;
    }
    let state = s.model.state();
    let mut tree = Tree::new(&s.doc, &state);
    for (at, dimensions) in &on {
        with_values(s, &mut tree, d, *at, dimensions.iter().map(|(_, _, fields)| fields), |values| {
            // Each field read by the one rule a note's are ([`Values::text`]).
            let read = |source, key: &str| values.text(&Content(vec![Part::Field { source, key: key.to_owned(), format: Default::default() }]));
            for (id, text, _) in dimensions {
                texts.insert(*id, text_with_fields(text, read));
            }
        });
    }
    texts
}

/// Every field sheet `at` of `d` can read, as Design Info lists it ([`info_rows`]): the component
/// it documents weighed and its sheet metal read, and the parameters of the design it documents (of
/// `s`'s design when it documents none). Each row reads what its field on paper shows. The design's
/// parameters are kept between calls ([`design_parameters`]).
pub fn design_info(s: &Session, tree: &mut Tree<'_>, d: &Drawing, at: usize) -> Vec<InfoRow> {
    SheetValues::reading(s, tree, d, at, Reads { weighs: true, sheets: true, parameters: true }).with(MassUnit::default(), info_rows)
}

/// What a sheet's fields need read beyond the drawing's own.
#[derive(Clone, Copy)]
struct Reads {
    /// The documented component's material or mass.
    weighs: bool,
    /// Its sheet metal bodies.
    sheets: bool,
    /// The design's parameters.
    parameters: bool,
}

/// The parameters of `design` as its drawings' fields read them ([`ParamField`]), in its parameter
/// table's order. Kept ([`ParamsAnswer`]) until the design or its model changes: each parameter is
/// evaluated to read it, and Design Info and every field that reads one ask for them all.
pub fn design_parameters(design: &Session) -> Arc<Vec<ParamField>> {
    let state = design.model.state();
    let now = || -> Arc<Vec<ParamField>> {
        let driven = state.driven_params();
        Arc::new(design.doc.param_completion_rows_with(Some(&driven)).iter().map(ParamField::of).collect())
    };
    let Ok(mut answer) = design.design_parameters_cache().lock() else { return now() };
    if let Some(kept) = answer.as_ref().filter(|a| a.doc.as_ptr() == Arc::as_ptr(&design.doc) && a.state.as_ptr() == Arc::as_ptr(&state)) {
        return kept.parameters.clone();
    }
    let parameters = now();
    *answer = Some(ParamsAnswer { doc: Arc::downgrade(&design.doc), state: Arc::downgrade(&state), parameters: parameters.clone() });
    parameters
}

/// The parameters [`design_parameters`] last read, and the design and model they were read from, both
/// held weakly: an edit in place moves a weakly held value to an allocation of its own, so a list is
/// never given for a design or a model it wasn't read from. The session lets it go before it edits its
/// design in place, so that edit stays in place.
pub(crate) struct ParamsAnswer {
    doc: Weak<Document>,
    state: Weak<ModelState>,
    parameters: Arc<Vec<ParamField>>,
}

/// The documented component of sheet `at` weighed and measured at most once across all cells on the
/// sheet, so each cell formats `component.mass` in its own [`MassUnit`] without re-evaluating the
/// tree or sheet metal bodies.
struct SheetValues<'a> {
    drawing: &'a Drawing,
    at: usize,
    model_units: &'a str,
    design: Option<Option<&'a Session>>,
    id: Option<u64>,
    grams: Option<f64>,
    material: Option<String>,
    sheet: Option<SheetMetal>,
    parameters: Option<Arc<Vec<ParamField>>>,
}

impl<'a> SheetValues<'a> {
    fn new<'c>(s: &'a Session, tree: &mut Tree<'_>, d: &'a Drawing, at: usize, contents: impl Iterator<Item = &'c Content>) -> Self {
        let mut component_keys: Vec<&str> = Vec::new();
        let mut parameters = false;
        for part in contents.flat_map(|content| &content.0) {
            match part {
                Part::Field { source: Source::Component, key, .. } => component_keys.push(key.as_str()),
                Part::Field { source: Source::Parameter, .. } => parameters = true,
                _ => {}
            }
        }
        let weighs = component_keys.iter().any(|key| *key == "material" || *key == "mass");
        let sheets = component_keys.iter().any(|key| SHEET_METAL.contains(key));
        Self::reading(s, tree, d, at, Reads { weighs, sheets, parameters })
    }

    fn reading(s: &'a Session, tree: &mut Tree<'_>, d: &'a Drawing, at: usize, reads: Reads) -> Self {
        let Reads { weighs, sheets, parameters } = reads;
        // What the model says of the component it documents: a component since deleted, or of a design
        // that can't be read, has nothing.
        let documents = d.sheets.get(at).and_then(|sheet| sheet.documents);
        let design = documents.map(|documents| s.drawn(d, documents.source).ok());
        let id = documents.map(|documents| documents.component);
        let weighed = id.filter(|_| weighs && matches!(design, Some(Some(design)) if std::ptr::eq(design, s)));
        let (mass, materials) = weighed.and_then(|id| tree.component(id).ok()).unzip();
        let grams = mass.and_then(|mass| if let Mass::Grams(grams) = mass { Some(grams) } else { None });
        let material = materials.filter(|m| !m.is_empty()).map(|m| m.join("; "));
        let sheet = match (design, id) {
            (Some(Some(design)), Some(id)) if sheets => Some(sheet_metal(design, d, id)),
            _ => None,
        };
        // The parameters of the design it documents; of this design, when it documents none.
        let parameters = match design {
            _ if !parameters => None,
            Some(Some(design)) => Some(design_parameters(design)),
            Some(None) => None,
            None => Some(design_parameters(s)),
        };
        Self { drawing: d, at, model_units: &s.doc.units, design, id, grams, material, sheet, parameters }
    }

    fn with<R>(&self, unit: MassUnit, answer: impl FnOnce(&Values) -> R) -> R {
        let mass = self.grams.map(|grams| format_mass(grams, unit));
        let component = match (self.design, self.id) {
            (Some(Some(design)), Some(id)) => documented(&design.doc, id, self.material.as_deref(), mass.as_deref(), self.sheet.as_ref())
                .map_or(Documented::Gone, Documented::Present),
            (Some(None), _) => Documented::Gone,
            _ => Documented::Nothing,
        };
        let parameters = self.parameters.as_deref().map(Vec::as_slice);
        answer(&Values { drawing: self.drawing, sheet: self.at, component, model_units: Some(self.model_units), answers: None, parameters })
    }
}

/// Component `id` of the design (0: the design itself) as a title block's fields read it, with
/// what the model says of it; none when the design has no such component.
fn documented<'a>(
    doc: &'a Document,
    id: u64,
    material: Option<&'a str>,
    mass: Option<&'a str>,
    sheet_metal: Option<&'a SheetMetal>,
) -> Option<Component<'a>> {
    if id == 0 {
        return Some(Component { name: &doc.name, metadata: &doc.metadata, properties: None, name_split: None, material, mass, sheet_metal });
    }
    let c = doc.components.iter().find(|c| c.id == id)?;
    Some(Component {
        name: &c.name,
        metadata: &c.metadata,
        properties: Some(&c.properties),
        name_split: c.name_split.as_ref(),
        material,
        mass,
        sheet_metal,
    })
}

/// What the sheet metal bodies component `id` (0: the design) of `design` owns agree on, as
/// drawing `d` writes it ([`SheetMetal::of`], in the drawing's units). Its own bodies only, not
/// those of the components it places; its bodies that aren't sheet metal don't count.
fn sheet_metal(design: &Session, d: &Drawing, id: u64) -> SheetMetal {
    let state = design.model.state();
    let owners = design.doc.model_body_components(&state);
    let own: std::collections::HashSet<&str> =
        state.bodies.iter().zip(owners).filter(|(_, owner)| *owner == id).map(|(body, _)| body.name.as_str()).collect();
    let bodies: Vec<SheetBody> = state.surface_sheets.iter().filter(|sheet| own.contains(sheet.body.as_str())).map(sheet_body).collect();
    SheetMetal::of(&bodies, design.doc.drawing_units(d))
}

/// A sheet metal body as a component's fields read it: its rule, thickness and K-factor; the
/// radius its bend table's bends share; and its flat's exact extent. The bends and the flat only
/// while the flat describes the body (`sheet.flat_pattern` refuses it otherwise).
fn sheet_body(sheet: &solidcraft_doc::SurfaceSheet) -> SheetBody<'_> {
    let described = sheet.flat_matches_body().is_ok();
    let radii: Vec<f64> = if described { sheet.bend_infos().iter().map(|bend| bend.radius).collect() } else { Vec::new() };
    let bend_radius = radii.first().copied().filter(|first| radii.iter().all(|r| (r - first).abs() <= EPS));
    let flat = described.then(|| {
        let outline = sheet.regions.iter().flat_map(|region| &region.outer.segs);
        let size = outline.fold(Aabb2::EMPTY, |b, seg| b.union(&seg.bounds())).size();
        [size.x, size.y]
    });
    SheetBody { rule: &sheet.rule, thickness: sheet.thickness, k_factor: sheet.k_factor, bend_radius, flat }
}

/// A mass in grams as a cell shows it in `unit` .
fn format_mass(grams: f64, unit: MassUnit) -> String {
    let grams = if grams.is_finite() && grams > 0.0 { grams } else { 0.0 };
    match unit {
        MassUnit::Kg => format!("{:.2} kg", grams / 1000.0),
        MassUnit::G => format!("{grams:.1} g"),
        MassUnit::Auto if grams < 999.95 => format!("{grams:.1} g"),
        MassUnit::Auto => format!("{:.2} kg", grams / 1000.0),
        MassUnit::Both => format!("{grams:.1} g ({:.4} kg)", grams / 1000.0),
    }
}

/// `block`'s labels, and its text cells' values as `shown` gives them, measured in the drawing's
/// lettering (`fonts`) where `layout` places them.
pub fn lay(block: &TitleBlock, layout: &TitleBlockLayout, fonts: &PaperFonts, shown: &[CellText]) -> Laid {
    let mut out = Laid::default();
    for (cell, placed) in block.cells.iter().zip(&layout.cells) {
        let mut notes = Vec::new();
        let label = cell.label.as_ref().zip(placed.label_at);
        // A label has the width its value has below it: both are padded in from the cell's sides.
        let width = placed.value_box.size().x;
        let label =
            label.map(|(label, at)| label_lines(&label.text, label.cap_mm, width, fonts, &mut notes).map(|lines| (CellLines::Plain(lines), at)));
        let value = match (&cell.kind, shown.iter().find(|shown| shown.name == cell.name)) {
            (CellKind::Text(text), Some(value)) => {
                let says = value.styled.as_ref().map_or(Says::Plain(&value.text), Says::Styled);
                Some(value_lines(text, placed.value_box, fonts, says, value.breaks, &mut notes))
            }
            _ => None,
        };
        for text in [label, value].into_iter().flatten() {
            match Outcome::from(text) {
                Outcome::Set(text) => out.texts.push(text),
                Outcome::Pending => out.pending = true,
                Outcome::Refused(why) => notes.push(Note::Refused(why)),
            }
        }
        out.notes.extend(notes.into_iter().map(|note| (cell.name.clone(), note)));
    }
    out
}

/// The least a value is shrunk to fit its box's width, as a part of its cap height.
const MIN_SHRINK: f64 = 0.4;

/// The least cap height a value is shrunk to, in millimetres (#25953): the smallest lettering for a
/// title block's entries (ASME Y14.2, ISO 3098-0). A cell whose own size is smaller isn't shrunk.
const MIN_CAP_MM: f64 = 2.5;

/// What stands for the characters a clipped value leaves off.
const ELLIPSIS: &str = "...";

/// The least cap height a value set at `cap_mm` is shrunk to: [`MIN_CAP_MM`], or `cap_mm` when
/// that is smaller, and never less than [`MIN_SHRINK`] of `cap_mm`.
fn least_cap(cap_mm: f64) -> f64 {
    cap_mm.min(MIN_CAP_MM).max(cap_mm * MIN_SHRINK)
}

/// What a cell's value says, plain or styled.
#[derive(Clone, Copy)]
enum Says<'a> {
    Plain(&'a str),
    Styled(&'a Rich<String>),
}

/// A value's lines, measured.
#[derive(Debug)]
enum CellLines {
    Plain(PaperLines),
    Styled(PaperRichLines),
}

impl CellLines {
    fn widths(&self) -> &[(String, f64)] {
        match self {
            CellLines::Plain(lines) => &lines.lines,
            CellLines::Styled(lines) => &lines.lines,
        }
    }

    /// The widest of them, in millimetres.
    fn widest(&self) -> f64 {
        widest(self.widths())
    }

    /// Where they go in `value_box` for a text `cap_mm` high, by the cell text rule ([`place_lines`]):
    /// styled lines by their first line's own capitals and how far apart they stand. Measured at `at_cap`,
    /// less when they were set smaller to fit, they start where the text's own size puts them.
    fn place(&self, value_box: Aabb2, cap_mm: f64, at_cap: f64, align: HAlign, wrap: bool) -> Result<(Vec2, Option<Warning>), SketchError> {
        let count = self.widths().len();
        let (cap, pitch) = match self {
            CellLines::Plain(lines) => (cap_mm, lines.pitch),
            CellLines::Styled(lines) => {
                // One line has no pitch: any will do.
                let pitch = if lines.drop > 0.0 { lines.drop / count.saturating_sub(1).max(1) as f64 } else { cap_mm };
                (lines.first_cap * cap_mm / at_cap, pitch)
            }
        };
        place_lines(value_box, count, cap, pitch, align, wrap).map_err(|e| SketchError::Invalid(e.to_string()))
    }
}

impl Says<'_> {
    /// It at the cap height `cap` in a cell whose own is `own`: styled, its runs' own sizes change in the
    /// same proportion, and a paragraph with its own alignment lines up in the cell, `width` wide.
    fn lines(self, fonts: &PaperFonts, own: f64, cap: f64, wrap: Option<f64>, width: f64, style: &TextStyle) -> Result<CellLines, SketchError> {
        match self {
            Says::Plain(text) => fonts.lines(text, cap, wrap, style).map(CellLines::Plain),
            Says::Styled(rich) => {
                // Styled cells are new with the line breaks by script, so none was ever drawn without them.
                let style = TextStyle { breaks: LineBreaks::ByScript, ..style.clone() };
                let scaled;
                let rich = if cap == own {
                    rich
                } else {
                    scaled = rich.scaled(cap / own);
                    &scaled
                };
                fonts.rich_lines_in_box(rich, cap, wrap, width, &style).map(CellLines::Styled)
            }
        }
    }

    fn char_count(self) -> usize {
        match self {
            Says::Plain(text) => text.chars().count(),
            Says::Styled(rich) => rich.char_count(),
        }
    }

    fn text(self) -> String {
        match self {
            Says::Plain(text) => text.to_string(),
            Says::Styled(rich) => rich.text(),
        }
    }
}

/// `value`'s lines in `value_box`, as `fonts` sets them, by the cell text rule, and where the
/// first starts. A line wider than the box is set smaller, down to [`least_cap`] of the cell's cap
/// height. Past that, a value that stays on one line breaks between words onto more lines when
/// they fit the box ([`broken_to_fit`]); otherwise it is clipped to the box with [`ELLIPSIS`], so
/// no ink reaches past the box (its first baseline stays where the cell's own size puts it). A
/// value set smaller or clipped is added to `notes` as [`Warning::Width`], and a clipped one as
/// [`Warning::Clipped`] too. What else doesn't fit is added to `notes`. A plain value's lines break as
/// `breaks` says.
fn value_lines(
    text: &TextCell,
    value_box: Aabb2,
    fonts: &PaperFonts,
    value: Says,
    breaks: LineBreaks,
    notes: &mut Vec<Note>,
) -> Result<(CellLines, Vec2), SketchError> {
    let width = value_box.size().x;
    let align = match text.align {
        HAlign::Left => TextAlign::Left,
        HAlign::Centre => TextAlign::Center,
        HAlign::Right => TextAlign::Right,
    };
    let style = TextStyle { align, breaks, ..TextStyle::default() };
    let wrap = text.fit.wrap.then_some(width);
    let mut cap = text.cap_mm;
    let mut lines = value.lines(fonts, cap, cap, wrap, width, &style)?;
    notes.extend(text.fit.warn_chars(&value.text()).map(Note::Fit));
    if lines.widest() > width + EPS {
        cap = (cap * width / lines.widest() * (1.0 - 1e-9)).max(least_cap(cap));
        lines = value.lines(fonts, text.cap_mm, cap, wrap, width, &style)?;
        if lines.widest() > width + EPS
            && !text.fit.wrap
            && let Some((broken, broken_cap, at)) = broken_to_fit(text, value_box, fonts, value, &style)?
        {
            if broken_cap < text.cap_mm - EPS {
                notes.push(Note::Fit(Warning::Width));
            }
            return Ok((broken, at));
        }
        notes.push(Note::Fit(Warning::Width));
        if lines.widest() > width + EPS {
            lines = clipped(value, text.cap_mm, cap, wrap, width, fonts, &style)?;
            notes.push(Note::Fit(Warning::Clipped));
        }
    }
    let (at, height) = lines.place(value_box, text.cap_mm, cap, text.align, text.fit.wrap)?;
    notes.extend(height.map(Note::Fit));
    Ok((lines, at))
}

/// The widest of `lines`, in millimetres.
fn widest(lines: &[(String, f64)]) -> f64 {
    lines.iter().map(|(_, w)| *w).fold(0.0, f64::max)
}

/// `value` at `cap`, in a cell whose own cap height is `own`, with the most of its characters that fit
/// `width`, then [`ELLIPSIS`]; nothing at all when not even the ellipsis fits.
fn clipped(value: Says, own: f64, cap: f64, wrap: Option<f64>, width: f64, fonts: &PaperFonts, style: &TextStyle) -> Result<CellLines, SketchError> {
    let with = |kept: usize, end: &str| match value {
        Says::Plain(text) => {
            let cut: String = text.chars().take(kept).chain(end.chars()).collect();
            Says::Plain(&cut).lines(fonts, own, cap, wrap, width, style)
        }
        Says::Styled(rich) => Says::Styled(&rich.cut(kept, end)).lines(fonts, own, cap, wrap, width, style),
    };
    let (mut fits, mut over) = (None, value.char_count());
    let mut low = 0;
    while low < over {
        let mid = low + (over - low).div_ceil(2);
        let tried = with(mid, ELLIPSIS)?;
        if tried.widest() > width + EPS {
            over = mid - 1;
        } else {
            low = mid;
            fits = Some(tried);
        }
    }
    let lines = match fits {
        Some(lines) => lines,
        None => with(0, ELLIPSIS)?,
    };
    if lines.widest() > width + EPS {
        // Not even the ellipsis fits: the text draws nothing, and the notes say so.
        return with(0, "");
    }
    Ok(lines)
}

/// A label's one line at `cap_mm`, no wider than `width` (#24621), by the rule a value's line has:
/// set smaller down to [`least_cap`], and past that clipped with [`ELLIPSIS`], so no ink reaches
/// past the cell. Either is added to `notes` as [`Warning::Width`], a clipped one as
/// [`Warning::Clipped`] too.
fn label_lines(text: &str, cap_mm: f64, width: f64, fonts: &PaperFonts, notes: &mut Vec<Note>) -> Result<PaperLines, SketchError> {
    let style = TextStyle::default();
    let mut lines = fonts.lines(text, cap_mm, None, &style)?;
    if widest(&lines.lines) > width + EPS {
        notes.push(Note::Fit(Warning::Width));
        let cap = (cap_mm * width / widest(&lines.lines) * (1.0 - 1e-9)).max(least_cap(cap_mm));
        lines = fonts.lines(text, cap, None, &style)?;
        if widest(&lines.lines) > width + EPS {
            if let CellLines::Plain(cut) = clipped(Says::Plain(text), cap_mm, cap, None, width, fonts, &style)? {
                lines = cut;
            }
            notes.push(Note::Fit(Warning::Clipped));
        }
    }
    Ok(lines)
}

/// The most sizes [`broken_to_fit`] tries between a cell's own cap height and its least.
const BREAK_TRIES: f64 = 32.0;

/// `value` broken between words onto lines that fit `value_box`'s width and height, running down
/// from its top, at the largest cap height that fits from the cell's own down to [`least_cap`] of
/// it (in steps of at least 0.25 mm): its lines, that cap height and where the first starts. `None`
/// when no size fits, as for one word wider than the box or a box too short for a second line.
fn broken_to_fit(
    text: &TextCell,
    value_box: Aabb2,
    fonts: &PaperFonts,
    value: Says,
    style: &TextStyle,
) -> Result<Option<(CellLines, f64, Vec2)>, SketchError> {
    let width = value_box.size().x;
    let least = least_cap(text.cap_mm);
    let step = ((text.cap_mm - least) / BREAK_TRIES).max(0.25);
    let mut cap = text.cap_mm;
    loop {
        let lines = value.lines(fonts, text.cap_mm, cap, Some(width), width, style)?;
        if lines.widths().iter().all(|(_, w)| *w <= width + EPS) {
            let (at, height) = lines.place(value_box, cap, cap, text.align, true)?;
            if height.is_none() {
                return Ok(Some((lines, cap, at)));
            }
        }
        // `max` keeps `least` when the step leaves no number, so this always ends.
        if cap.is_nan() || cap <= least {
            return Ok(None);
        }
        cap = (cap - step).max(least);
    }
}

/// The frame's labels on `sheet` ([`SheetLayout::frame_labels`]: the zone letters and numbers and the
/// sheet's size), each as one line in the drawing's lettering (`fonts`), centred or left on its place.
/// A label no font can set is left off and goes unnoted: the frame's text is never a reason to refuse
/// a sheet.
pub fn lay_frame(sheet: &SheetLayout, fonts: &PaperFonts) -> Laid {
    let mut out = Laid::default();
    for label in sheet.frame_labels() {
        let align = match label.align {
            LabelAlign::Centre => TextAlign::Center,
            LabelAlign::Left => TextAlign::Left,
        };
        let style = TextStyle { align, ..TextStyle::default() };
        // The anchor is the first baseline's start: the capitals are centred on the label's place.
        let at = Vec2::new(label.at.x, label.at.y - label.cap_mm / 2.0);
        match Outcome::from(fonts.lines(&label.text, label.cap_mm, None, &style).map(|lines| (CellLines::Plain(lines), at))) {
            Outcome::Set(text) => out.texts.push(text),
            Outcome::Pending => out.pending = true,
            Outcome::Refused(_) => {}
        }
    }
    out
}

impl Laid {
    /// The measured text set on paper, upright. Measuring admitted the font and found every glyph,
    /// so what was measured is set.
    pub fn set(&self) -> Set {
        let mut out = Set::default();
        for (lines, at) in &self.texts {
            match lines {
                CellLines::Plain(lines) => {
                    if let Ok(Some((runs, fonts))) = lines.set(*at, 0.0) {
                        out.runs.extend(runs);
                        out.fonts.extend(fonts);
                    }
                }
                CellLines::Styled(lines) => {
                    if let Ok(Some(set)) = lines.set(*at, 0.0) {
                        out.runs.extend(set.runs);
                        out.fonts.extend(set.fonts);
                        out.strokes.extend(set.strokes);
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "title_block_text_tests.rs"]
mod tests;
