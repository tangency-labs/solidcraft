//! A title block's text (#3875, #4890 B3): what each text cell shows on a sheet, and the block's
//! labels and values set on paper by the cell text rule ([`solidcraft_geom::cell`]), in the
//! drawing's font and language.
//!
//! - [`shown`] works out each text cell's text: the text given over it on the sheet (typed, or a
//!   built-in template's words in the drawing's language, [`crate::paper_words`]), or its content
//!   with each field read ([`read`], [`Values::text`]). `drawing.inspect` lists it, and the sheet scene
//!   sets it. A note's text reads its fields by the same [`read`].
//! - [`lay`] measures each label as one line at its place (a built-in one in the drawing's
//!   language, [`crate::paper_words`]), and each value's lines in its value box,
//!   broken between words, or between Chinese or Japanese characters, to the box's width when its fit wraps. A label or a line too wide is set
//!   smaller, on one row or two, and never cut ([`fitted`]), so no text prints over the cell below it or
//!   reads as whole when it isn't; and a value whose letters reach its label or the line under it (Devanagari's
//!   and Arabic's marks) is moved, then set smaller, to clear both ([`clear_of_edges`]); what else doesn't
//!   fit is shown whole. Each is noted ([`Warning`]). A text the drawing's font can't set is left off the sheet and noted
//!   with why, so one name in a script no font has never fails the sheet or its export. The window's
//!   sheet doesn't wait for the search for fonts to fall back to: a text it is still looking for is
//!   off the sheet until then ([`Laid::pending`]), never noted as refused.
//!   `drawing.inspect` reads the notes; the sheet scene sets what was measured ([`Laid::set`]),
//!   without measuring again.

use cad_values::Vec2;
use solidcraft_doc::Document;
use solidcraft_doc::bom::{Mass, Tree, Unmade};
use solidcraft_doc::display_units::legible_mass;
use solidcraft_doc::drawing::Drawing;
use solidcraft_doc::drawing::fields::{Component, Documented, SHEET_METAL, SheetBody, SheetMetal, Values};
use solidcraft_geom::cell::{Content, DESCENDER_OF_CAP, HAlign, PADDING_MM, Part, Source, Warning, place_lines, place_lines_middle, right_to_left};
use solidcraft_geom::date::DateFormat;
use solidcraft_geom::drawing_sheet::{FrameField, LabelAlign, SheetLayout};
use solidcraft_geom::paper::text::{Font, TextRun, font_in};
use solidcraft_geom::title_block::{CellKind, MassUnit, TextCell, TitleBlock, TitleBlockLayout};
use solidcraft_geom::{Aabb2, EPS, Seg2Geom};
use solidcraft_sketch::{Outcome, PaperFonts, PaperLines, SketchError, TextAlign, TextStyle};

use crate::Session;

/// A text cell as its sheet shows it: its name, its text, and the value typed text hides.
#[derive(Clone, Debug, PartialEq)]
pub struct CellText {
    pub name: String,
    pub text: String,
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
    texts: Vec<(PaperLines, Vec2, f64)>,
    /// The date formats under its dates ([`date_hint`]), kept apart from the text they only explain.
    hints: Vec<(PaperLines, Vec2)>,
    pub notes: Vec<(String, Note)>,
    /// Whether a text is off the sheet only until the search for a font to fall back to answers.
    pub pending: bool,
}

/// A block's text set on paper: its runs in cell order, and the fonts they are set in (a font may be
/// listed more than once; the scene keeps each once).
#[derive(Clone, Debug, Default)]
pub struct Set {
    pub runs: Vec<TextRun>,
    /// The frame's text, set apart from the block's ([`lay_frame`]): it belongs to the border, which
    /// a sheet has with no title block.
    pub frame: Vec<TextRun>,
    pub fonts: Vec<Font>,
}

impl Set {
    /// Whether it draws what `other` does, in the same faces.
    pub fn same(&self, other: &Set) -> bool {
        self.runs == other.runs && self.frame == other.frame && self.faces() == other.faces()
    }

    /// The faces it is set in, each once, in order of id: one family name can mean another face once
    /// a font is installed or removed, and that face has another id.
    pub fn faces(&self) -> Vec<[u8; 32]> {
        let ids: std::collections::BTreeSet<[u8; 32]> = self.fonts.iter().map(|font| font.id).collect();
        ids.into_iter().collect()
    }
}

/// The text cells of sheet `at`'s title block as the sheet shows them, in the block's order: each
/// the text given over it, in the drawing's language when it is a built-in message, or its content
/// as [`read`] reads it. A cell that shows a logo shows no text (`TextCell::image`).
pub fn shown(s: &Session, tree: &mut Tree<'_>, d: &Drawing, at: usize) -> Vec<CellText> {
    let mut out = Vec::new();
    shown_with(s, tree, d, at, |cell, _, _| out.push(cell));
    out
}

/// The fields of sheet `at`'s GOST frame as it shows them: the duplicate designation inside the
/// upper left of the frame (the title block's own designation, also when typed over there), and
/// the value cells beside the additional-column captions, empty until typed. The duplicate's
/// `replaced` is the designation the typed text hides, as a title cell's is.
pub fn shown_frame(s: &Session, tree: &mut Tree<'_>, d: &Drawing, at: usize) -> Vec<CellText> {
    let Some(sheet) = d.sheets.get(at) else { return Vec::new() };
    let Ok(Some(layout)) = d.sheet_border_layout(sheet) else { return Vec::new() };
    let fields = layout.frame_fields();
    if fields.is_empty() {
        return Vec::new();
    }
    let mut number = || {
        let content = Content(vec![Part::Field { source: Source::Drawing, key: "number".into(), format: Default::default() }]);
        let values = SheetValues::new(s, tree, d, at, std::iter::once(&content));
        values.with(MassUnit::default(), |values| values.text(&content))
    };
    // The duplicate repeats what the title block's designation cell shows, which can be a custom
    // block's own text or fields. Only a block without that cell falls back to the drawing number.
    let title_designation =
        sheet.title_block.as_ref().and_then(|block| block.cells.iter().find(|cell| cell.name == "identification_number")).and_then(
            |cell| match &cell.kind {
                CellKind::Text(text) if text.image.is_none() => Some(&text.content),
                _ => None,
            },
        );
    let designation = match title_designation {
        Some(content) => {
            let values = SheetValues::new(s, tree, d, at, std::iter::once(content));
            values.with(MassUnit::default(), |values| values.text(content))
        }
        None => number(),
    };
    fields
        .into_iter()
        .map(|field| {
            let automatic = if field.name == "identification_number" { designation.clone() } else { String::new() };
            match sheet.title_block_overrides.get(field.name) {
                Some(over) => {
                    let text = crate::paper_words::resolve(&d.language, over);
                    let text = if over.message().is_some() { d.decimal_marker().written_in(&text).into_owned() } else { text.into_owned() };
                    CellText { name: field.name.to_string(), text, replaced: Some(automatic) }
                }
                None => CellText { name: field.name.to_string(), text: automatic, replaced: None },
            }
        })
        .collect()
}

/// [`shown`], each cell given to `each` with its own content and the values its fields read, for a
/// caller that reads more of them than the sheet shows (`drawing.check`'s empty fields).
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
    let resolved = SheetValues::new(s, tree, d, at, texts.iter().map(|(_, content, _)| *content));
    // GOST 2.104's developer starts with the newest revision's designer and falls back to the
    // author of the model or drawing until a revision names one. This is the GOST cell's own
    // rule: the generic revision field, which ISO blocks also read, stays empty without a row.
    let gost_form = solidcraft_doc::drawing::gost::is_gost_block(Some(block));
    let gost_developer = gost_form;
    for &(name, content, mass_unit) in &texts {
        resolved.with(mass_unit, |values| {
            let mut value = if gost_developer && name == "developed_name" {
                values.gost_developer().unwrap_or_else(|| values.text(content))
            } else {
                values.text(content)
            };
            // GOST's own captions are messages in the drawing's language; the form keeps the
            // Russian words they fall back to, and a typed override below replaces them whole.
            if gost_form {
                if let Some(id) = solidcraft_doc::drawing::gost::caption_message(name) {
                    value = crate::paper_words::word(&d.language, id).to_string();
                } else if let Some((russian, id)) = solidcraft_doc::drawing::gost::caption_prefix(name)
                    && let Some(rest) = value.strip_prefix(russian)
                {
                    value = format!("{} {rest}", crate::paper_words::word(&d.language, id));
                }
            }
            let cell = match sheet.title_block_overrides.get(name) {
                Some(over) => {
                    let text = crate::paper_words::resolve(&d.language, over);
                    // A built-in template's note writes its tolerances as the dimensions beside it do.
                    let text = if over.message().is_some() { d.decimal_marker().written_in(&text).into_owned() } else { text.into_owned() };
                    CellText { name: name.clone(), text, replaced: Some(value) }
                }
                None => CellText { name: name.clone(), text: value, replaced: None },
            };
            each(cell, content, values);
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
/// can't be read has nothing to show), its name as the drawing prints it
/// ([`crate::paper_words::given_name`]), weighed in `tree`, the tree of `s`'s design, only when one of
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

/// The name of the file drawing `d` is in, without its extension, for its `drawing.file_name` field: its
/// own drawing file's when it is kept in one ([`Session::drawing_files`]), else its design's. None until
/// it is saved. A copy ([`Session::scratch`]), which exports, checks and a view's lines are read from beside the
/// window, has no file of its own to save to: it reads the one it was copied from.
pub(crate) fn file_name(s: &Session, d: &Drawing) -> Option<String> {
    let path = s.drawing_files.get(&d.id).map(String::as_str).or(s.design_path())?;
    let stem = std::path::Path::new(path).file_stem()?.to_string_lossy().trim().to_string();
    (!stem.is_empty()).then_some(stem)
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
    file_name: Option<String>,
}

impl<'a> SheetValues<'a> {
    fn new<'c>(s: &'a Session, tree: &mut Tree<'_>, d: &'a Drawing, at: usize, contents: impl Iterator<Item = &'c Content>) -> Self {
        let component_keys: Vec<&str> = contents
            .flat_map(|content| &content.0)
            .filter_map(|part| match part {
                Part::Field { source: Source::Component, key, .. } => Some(key.as_str()),
                _ => None,
            })
            .collect();
        let weighs = component_keys.iter().any(|key| *key == "material" || *key == "mass");
        let sheets = component_keys.iter().any(|key| SHEET_METAL.contains(key));
        // What the model says of the component it documents: a component since deleted, or of a design
        // that can't be read, has nothing.
        let documents = d.sheets.get(at).and_then(|sheet| sheet.documents);
        let design = documents.map(|documents| s.drawn(d, documents.source).ok());
        let id = documents.map(|documents| documents.component);
        let weighed = id.filter(|_| weighs && matches!(design, Some(Some(design)) if std::ptr::eq(design, s)));
        let (mass, materials) = weighed.and_then(|id| tree.component(id).ok()).unzip();
        let unmade = weighed.map(|id| unmade(tree, d, id)).unwrap_or_default();
        // A mass with a body of no material in it is a guess: it isn't printed (#22084).
        let grams = mass.filter(|_| unmade.is_empty()).and_then(|mass| if let Mass::Grams(grams) = mass { Some(grams) } else { None });
        let named = |m: Vec<String>| m.iter().map(|name| crate::paper_words::material_name(d, name)).collect::<Vec<_>>().join("; ");
        let material = materials.map(|m| crate::paper_words::materials(d, m, &unmade)).filter(|m| !m.is_empty()).map(named);
        let sheet = match (design, id) {
            (Some(Some(design)), Some(id)) if sheets => Some(sheet_metal(design, d, id)),
            _ => None,
        };
        Self { drawing: d, at, model_units: &s.doc.units, design, id, grams, material, sheet, file_name: file_name(s, d) }
    }

    fn with<R>(&self, unit: MassUnit, answer: impl FnOnce(&Values) -> R) -> R {
        let marker = self.drawing.decimal_marker();
        let mass = self.grams.map(|grams| marker.written(&format_mass(grams, unit)).into_owned());
        let component = match (self.design, self.id) {
            (Some(Some(design)), Some(id)) => documented(&design.doc, id, self.material.as_deref(), mass.as_deref(), self.sheet.as_ref())
                .map_or(Documented::Gone, Documented::Present),
            (Some(None), _) => Documented::Gone,
            _ => Documented::Nothing,
        };
        // What it says of itself as the drawing prints it: a default name in the drawing's language, as
        // the screen shows it (#19884), so an untitled design's Title cell reads "Sans titre" in French, and
        // SolidCraft's own materials and finishes too (#22084). A material its bodies have was named in `new`.
        let d = self.drawing;
        let printed = component.component().map(|c| {
            let material = c.metadata.text(solidcraft_doc::metadata::MATERIAL).filter(|_| c.material.is_none());
            let name = crate::paper_words::given_name(d.words_language(), c.name);
            (name, material.map(|m| crate::paper_words::material_name(d, m)), c.own_finish().map(|finish| crate::paper_words::finish(d, finish)))
        });
        let component = match (component, &printed) {
            (Documented::Present(c), Some((name, material, finish))) => {
                Documented::Present(Component { name, material: c.material.or(material.as_deref()), finish: finish.as_deref(), ..c })
            }
            (other, _) => other,
        };
        let file_name = self.file_name.as_deref();
        answer(&Values { drawing: self.drawing, sheet: self.at, component, model_units: Some(self.model_units), file_name, answers: None })
    }
}

/// The bodies of component `id` that keep drawing `d` from printing its mass: none in a drawing that prints as
/// saved.
fn unmade(tree: &mut Tree<'_>, d: &Drawing, id: u64) -> Unmade {
    if d.prints_as_saved { Unmade::default() } else { tree.unmade_in(id) }
}

/// The bodies with no material in what sheet `at` of `d` documents: why its mass, or its material too, is
/// empty.
pub(crate) fn unmade_on(s: &Session, tree: &mut Tree<'_>, d: &Drawing, at: usize) -> Unmade {
    let documents = d.sheets.get(at).and_then(|sheet| sheet.documents);
    let own = documents.filter(|documents| s.drawn(d, documents.source).is_ok_and(|design| std::ptr::eq(design, s)));
    own.map(|documents| unmade(tree, d, documents.component)).unwrap_or_default()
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
        return Some(Component {
            name: &doc.name,
            metadata: &doc.metadata,
            properties: None,
            name_split: None,
            material,
            finish: None,
            mass,
            sheet_metal,
        });
    }
    let c = doc.components.iter().find(|c| c.id == id)?;
    Some(Component {
        name: &c.name,
        metadata: &c.metadata,
        properties: Some(&c.properties),
        name_split: c.name_split.as_ref(),
        material,
        finish: None,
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
    SheetMetal::of(&bodies, design.doc.drawing_units(d), d.decimal_marker())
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
    let kg = |decimals: usize| legible_mass(format!("{:.decimals$}", grams / 1000.0), grams, "kg", decimals as u8);
    let g = || legible_mass(format!("{grams:.1}"), grams, "g", 1);
    match unit {
        MassUnit::Kg => format!("{} kg", kg(2)),
        MassUnit::G => format!("{} g", g()),
        MassUnit::Auto if grams < 999.95 => format!("{} g", g()),
        MassUnit::Auto => format!("{} kg", kg(2)),
        MassUnit::Both => format!("{} g ({} kg)", g(), kg(4)),
    }
}

/// `block`'s labels, built-in ones in the drawing's `language` ([`crate::paper_words`]), and its text
/// cells' values as `shown` gives them, measured in the drawing's lettering (`fonts`) where `layout`
/// places them. A label or a value at its start or end side sits by the language's direction
/// (#22084): at the right in Arabic or Hebrew.
///
/// Every text is there whole ([`fitted`]). In a drawing that prints `as_saved` a text that doesn't fit is what
/// it was in the release that saved it, cut with an ellipsis or over the cell below ([`value_as_saved`]).
pub fn lay(
    block: &TitleBlock,
    layout: &TitleBlockLayout,
    fonts: &PaperFonts,
    shown: &[CellText],
    language: &str,
    dates: DateFormat,
    as_saved: bool,
) -> Laid {
    let mut out = Laid::default();
    let right_to_left = right_to_left(language);
    let shown_in = |name: &str| shown.iter().find(|shown| shown.name == name).map(|shown| shown.text.as_str());
    let gost_block = solidcraft_doc::drawing::gost::is_gost_block(Some(block));
    for (cell, placed) in block.cells.iter().zip(&layout.cells) {
        let mut notes = Vec::new();
        let label = cell.label.as_ref().zip(placed.label_at);
        // A label has the width its value has below it: both are padded in from the cell's sides.
        let width = placed.value_box.size().x;
        let label =
            label.map(|(label, at)| (crate::paper_words::resolve(language, &label.text), label.cap_mm, label.align.on_paper(right_to_left), at));
        // Where the value goes: under the label's second row, when it has one.
        let mut value_box = placed.value_box;
        let label = label.map(|(words, cap_mm, side, at)| {
            // The layout's place is a left label's start: a centred or a right one is across that width.
            let across = match side {
                HAlign::Left => 0.0,
                HAlign::Centre => width / 2.0,
                HAlign::Right => width,
            };
            let at = at + Vec2::new(across, 0.0);
            if as_saved {
                return label_as_saved(&words, cap_mm, width, side, fonts, &mut notes).map(|lines| (lines, at));
            }
            // The room for a second row is the value's, down to one row of its smallest letters.
            let below = if matches!(cell.kind, CellKind::Text(_)) { value_box.size().y - LEAST_CAP_MM } else { 0.0 };
            let (lines, up) = label_rows(&words, cap_mm, [width, below], side, fonts, &mut notes)?;
            let at = at + Vec2::new(0.0, up);
            value_box.max.y -= (lines.pitch * lines.lines.len().saturating_sub(1) as f64 - up).max(0.0);
            Ok((lines, at))
        });
        let mut value = match (&cell.kind, shown_in(&cell.name)) {
            (CellKind::Text(text), Some(value)) => {
                let built_in_caption = cell.label.is_none()
                    && gost_block
                    && solidcraft_doc::drawing::gost::caption_message(&cell.name).is_some()
                    && shown.iter().find(|shown| shown.name == cell.name).is_some_and(|shown| shown.replaced.is_none());
                Some(value_lines(text, value_box, fonts, value, right_to_left, as_saved, built_in_caption, &mut notes))
            }
            _ => None,
        };
        if let (false, CellKind::Text(text), Some(Ok((lines, at)))) = (as_saved, &cell.kind, &mut value)
            && text.fit.wrap
            && cell.label.as_ref().is_some_and(|label| label.cap_mm < SMALL_LABEL_MM)
        {
            // Rows that run down from the label start as far under it as a single one does in the rows beside theirs,
            // or halfway down the room they leave when that is less.
            let spare = (*at - value_box.min).y - lines.pitch * lines.lines.len().saturating_sub(1) as f64;
            at.y -= (spare / 2.0).clamp(0.0, UNDER_A_SMALL_LABEL_MM);
        }
        if let (CellKind::Text(text), Some(shown), Some(Ok((lines, at)))) = (&cell.kind, shown_in(&cell.name), &mut value)
            && text.date_format
            && shows_a_date(&text.content)
            && dates.stands_by(shown)
            && lines.lines.len() <= 1
            && let Some((hint, date_y)) = date_hint(dates, text, value_box, *at, right_to_left, fonts)
        {
            at.y = date_y;
            out.hints.push(hint);
        } else if let (false, CellKind::Text(text), Some(Ok(set))) = (as_saved, &cell.kind, &mut value) {
            let label = label.as_ref().and_then(|label| label.as_ref().ok()).zip(cell.label.as_ref()).map(|((lines, at), label)| {
                // Its own marks count; a g's or a y's tail, for which the padding allows, doesn't.
                // From its last row's baseline.
                let last = lines.pitch * lines.lines.len().saturating_sub(1) as f64;
                at.y - last + ink(lines).map_or(0.0, |(low, _)| (low + last + label.cap_mm * DESCENDER_OF_CAP * 1.1).min(0.0))
            });
            // Without a label the value has the cell up to its own padding.
            let above = label.unwrap_or(value_box.max.y + PADDING_MM);
            clear_of_edges(set, text, [value_box.min.y - PADDING_MM, above], right_to_left, fonts);
        }
        for text in [label, value].into_iter().flatten() {
            match Outcome::from(text) {
                Outcome::Set((lines, at)) => out.texts.push((lines, at, 0.0)),
                Outcome::Pending => out.pending = true,
                Outcome::Refused(why) => notes.push(Note::Refused(why)),
            }
        }
        out.notes.extend(notes.into_iter().map(|note| (cell.name.clone(), note)));
    }
    out
}

/// Whether `content` shows a revision's date.
fn shows_a_date(content: &Content) -> bool {
    content.0.iter().any(|part| matches!(part, Part::Field { source: Source::Revision, key, .. } if key == "date"))
}

/// A label under this height, in millimetres, is a small one: the built-in block's, not ISO 7200's, whose text stays
/// where it is.
const SMALL_LABEL_MM: f64 = 2.5;

/// How much further under a small label rows that run down from it start, in millimetres: with the padding, as far as
/// a single one in the middle of the built-in block's 10 mm rows.
const UNDER_A_SMALL_LABEL_MM: f64 = 1.2;

/// A date format's hint's cap height, in millimetres: ISO 3098-0's smallest lettering, near enough.
const HINT_CAP_MM: f64 = 1.75;

/// The room between a date and its hint, in millimetres: this much where the cell has it, and no less
/// than [`HINT_LEAST_GAP_MM`].
const HINT_GAP_MM: f64 = 0.7;
const HINT_LEAST_GAP_MM: f64 = 0.5;

/// How far a hint stands into the padding under its cell's text, in millimetres: in the built-in block that leaves as
/// much between the label and the date as between the date and the hint, and between the hint and the line.
const HINT_DROP_MM: f64 = 0.3;

/// The drawing's date format as its pattern (`DD/MM/YYYY`), small under the date of a cell that shows a
/// revision's (#22084), so whoever fills the cell in or reads it knows which format the drawing writes:
/// its line with where it starts, and the baseline the date moves to, the two centred in `value_box`
/// together, the hint [`HINT_DROP_MM`] further down. It prints and exports as the cell's other text.
///
/// `at` is where the date's own line starts, and the hint starts at the same side. A cell too low or too
/// narrow for both has no hint, and its date stays where it was. Nor is there one for
/// [`DateFormat::Computer`], whose dates are in no one format, nor (as the caller asks) under a date that
/// isn't written in the format ([`DateFormat::stands_by`]).
fn date_hint(
    dates: DateFormat,
    text: &TextCell,
    value_box: Aabb2,
    at: Vec2,
    right_to_left: bool,
    fonts: &PaperFonts,
) -> Option<((PaperLines, Vec2), f64)> {
    let room = value_box.size();
    let gap = (room.y - text.cap_mm - HINT_CAP_MM).min(HINT_GAP_MM);
    if text.fit.wrap || gap < HINT_LEAST_GAP_MM - EPS {
        return None;
    }
    let style = TextStyle { align: text_align(text.align.on_paper(right_to_left)), ..TextStyle::default() };
    let lines = fonts.lines(dates.pattern()?, HINT_CAP_MM, None, &style).ok().filter(|lines| widest(lines) <= room.x + EPS)?;
    let hint_y = value_box.center().y - (text.cap_mm + gap + HINT_CAP_MM) / 2.0;
    Some(((lines, Vec2::new(at.x, hint_y - HINT_DROP_MM)), hint_y + HINT_CAP_MM + gap))
}

/// The least a value is shrunk to fit its box's width, as a part of its cap height.
const MIN_SHRINK: f64 = 0.4;

/// The least cap height a value is shrunk to, in millimetres (#25953): the smallest lettering for a
/// title block's entries (ASME Y14.2, ISO 3098-0). A cell whose own size is smaller isn't shrunk.
const MIN_CAP_MM: f64 = 2.5;

/// What stands for the characters a clipped value leaves off.
pub(crate) const ELLIPSIS: &str = "...";

/// The least cap height a value set at `cap_mm` is shrunk to: [`MIN_CAP_MM`], or `cap_mm` when
/// that is smaller, and never less than [`MIN_SHRINK`] of `cap_mm`.
fn least_cap(cap_mm: f64) -> f64 {
    cap_mm.min(MIN_CAP_MM).max(cap_mm * MIN_SHRINK)
}

/// The smallest letters a title block's text is set in before it is too long for its cell, in millimetres:
/// ISO 3098-0's smallest lettering, the built-in block's labels.
const LEAST_CAP_MM: f64 = 1.8;

/// The smallest letters of all: the longest text a cell takes, 4096 characters, still fits the smallest cell.
const FLOOR_CAP_MM: f64 = 0.02;

/// `value`'s lines in `value_box`, as `fonts` sets them, by the cell text rule, and where the first starts: at
/// the cell's own size where that fits, else as [`fitted`] sets it. A value at its start or end side sits by
/// the drawing's direction, `right_to_left`. A drawing that prints `as_saved` has [`value_as_saved`]'s.
pub(crate) fn value_lines(
    text: &TextCell,
    value_box: Aabb2,
    fonts: &PaperFonts,
    value: &str,
    right_to_left: bool,
    as_saved: bool,
    built_in_caption: bool,
    notes: &mut Vec<Note>,
) -> Result<(PaperLines, Vec2), SketchError> {
    let side = text.align.on_paper(right_to_left);
    let style = TextStyle { align: text_align(side), ..TextStyle::default() };
    if as_saved {
        return value_as_saved(text, value_box, fonts, value, side, &style, notes);
    }
    notes.extend(text.fit.warn_chars(value).map(Note::Fit));
    fitted(value_box, fonts, value, text.cap_mm, text.fit.wrap, text.fit.middle, side, &style, built_in_caption, notes)
}

/// `value` whole in `value_box` (#22084), as any text of a title block that is too large for its cell: in the
/// largest letters that fit, at most `cap_mm` high, on one row, or broken between words, and between Chinese or
/// Japanese characters ([`PaperFonts::rows`]), on as many as the box is high for, which in a row of the built-in
/// block is two. `wrap`: its rows run down from the box's top
/// however few they are; else a single one stands in the middle. Smaller than `cap_mm`, `notes` says so
/// ([`Warning::Width`]). Where it doesn't fit at [`LEAST_CAP_MM`] either, the letters get smaller until it
/// does, as a text cut short could be read as all there is, and `notes` says that it is too long
/// ([`Warning::TooLong`]). A built-in caption already authored at [`LEAST_CAP_MM`] or below
/// (`small_caption`) may shrink past it with only [`Warning::Width`]: the smallest standard size was
/// chosen for it, and it stays whole rather than being reported too long.
#[expect(clippy::too_many_arguments, reason = "a text's cell and its style, from its callers")]
fn fitted(
    value_box: Aabb2,
    fonts: &PaperFonts,
    value: &str,
    cap_mm: f64,
    wrap: bool,
    middle: bool,
    side: HAlign,
    style: &TextStyle,
    small_caption: bool,
    notes: &mut Vec<Note>,
) -> Result<(PaperLines, Vec2), SketchError> {
    let width = value_box.size().x;
    let place = |lines: &PaperLines, cap: f64, wrap: bool| {
        if middle {
            place_lines_middle(value_box, lines.lines.len(), cap, lines.pitch, side)
        } else {
            place_lines(value_box, lines.lines.len(), cap, lines.pitch, side, wrap)
        }
        .map_err(|e| SketchError::Invalid(e.to_string()))
    };
    // As typed, on its own rows alone: none when that is too wide or too high.
    let on_its_rows = |cap: f64| -> Result<Option<(PaperLines, Vec2)>, SketchError> {
        let lines = fonts.lines(value, cap, None, style)?;
        let (at, height) = place(&lines, cap, wrap)?;
        Ok((widest(&lines) <= width + EPS && height.is_none()).then_some((lines, at)))
    };
    let broken = |cap: f64| -> Result<Option<(PaperLines, Vec2)>, SketchError> {
        let lines = fonts.rows(value, cap, width, style)?;
        let (at, height) = place(&lines, cap, wrap || lines.lines.len() > 1)?;
        Ok((widest(&lines) <= width + EPS && height.is_none()).then_some((lines, at)))
    };
    let whole = if wrap { broken(cap_mm)? } else { on_its_rows(cap_mm)? };
    if let Some(set) = whole {
        return Ok(set);
    }
    // One row, in letters as large as its width lets them be.
    let own = fonts.lines(value, cap_mm, None, style)?;
    let one = (cap_mm * width / widest(&own).max(EPS) * (1.0 - 1e-9)).min(cap_mm);
    let least = if small_caption && cap_mm <= LEAST_CAP_MM + EPS { FLOOR_CAP_MM.min(cap_mm) } else { LEAST_CAP_MM.min(cap_mm) };
    // The largest between `low`, which may not fit itself, and `high`, which doesn't, with its rows.
    let largest = |mut low: f64, mut high: f64| -> Result<Option<(f64, (PaperLines, Vec2))>, SketchError> {
        let Some(set) = broken(low)? else { return Ok(None) };
        let mut best = (low, set);
        for _ in 0..FIT_TRIES {
            let middle = (low + high) / 2.0;
            match broken(middle)? {
                Some(set) => (low, best) = (middle, (middle, set)),
                None => high = middle,
            }
        }
        Ok(Some(best))
    };
    let rows = largest(least, cap_mm)?;
    let one_row = if one >= least { on_its_rows(one)? } else { None };
    notes.push(Note::Fit(Warning::Width));
    match (one_row, rows) {
        // On one row unless two let the letters be larger.
        (Some(set), Some((cap, _))) if one >= cap => return Ok(set),
        (Some(set), None) | (None, Some((_, set))) | (Some(_), Some((_, set))) => return Ok(set),
        (None, None) => {}
    }
    notes.push(Note::Fit(Warning::TooLong));
    // Letters this size would fill the box, rows and all, and a quarter more: none larger fit, and the largest
    // that do are seldom under half of it, however long the text is.
    // The length is that of its rows end to end, which have one space for each run of them.
    let end_to_end = fonts.rows(value, cap_mm, ONE_ROW_MM, style)?;
    let (long, pitch) = (end_to_end.lines.iter().map(|(_, wide)| wide).sum::<f64>().max(EPS) / cap_mm, own.pitch / cap_mm);
    let filled = cad_geom::label_place::filling_height(long, pitch, value_box.size());
    let mut high = (filled * 1.25).min(least);
    let rows = loop {
        let low = (high / 2.0).max(FLOOR_CAP_MM.min(high));
        match largest(low, high)? {
            None if low > FLOOR_CAP_MM => high = low,
            rows => break rows,
        }
    };
    match (on_its_rows(one.min(least))?, rows) {
        (Some(set), Some((cap, _))) if one >= cap => Ok(set),
        (_, Some((_, set))) | (Some(set), None) => Ok(set),
        // Nothing sets it that small: it stands as it is, and is too long.
        (None, None) => {
            let lines = fonts.rows(value, FLOOR_CAP_MM, width, style)?;
            let (at, _) = place(&lines, FLOOR_CAP_MM, true)?;
            Ok((lines, at))
        }
    }
}

/// A width no text reaches, in millimetres: a paragraph stays on one row.
const ONE_ROW_MM: f64 = 1e9;

/// How many sizes [`fitted`] tries between the largest that fits and the smallest that doesn't: the last is
/// less than 0.01 mm from it.
const FIT_TRIES: u32 = 9;

/// A label's rows at `cap_mm`, by the rule a value's text has ([`fitted`]), in its cell's width, and with what
/// a second row may take under the first (`below`). Also how much higher than a label's the first row stands: two rows of
/// smaller letters start where the label's capitals would.
fn label_rows(
    text: &str,
    cap_mm: f64,
    [width, below]: [f64; 2],
    side: HAlign,
    fonts: &PaperFonts,
    notes: &mut Vec<Note>,
) -> Result<(PaperLines, f64), SketchError> {
    let style = TextStyle { align: text_align(side), ..TextStyle::default() };
    // The box its rows fill, down from the top of its capitals. A second row takes the value's room, so it is
    // there only when one of the smallest letters doesn't do.
    let rows = |high: f64| Aabb2 { min: Vec2::ZERO, max: Vec2::new(width, cap_mm + high) };
    let mut said = Vec::new();
    let mut set = (fitted(rows(0.0), fonts, text, cap_mm, true, false, side, &style, false, &mut said)?.0, 0.0);
    if said.contains(&Note::Fit(Warning::TooLong)) && below > 0.0 {
        said.clear();
        let (lines, at) = fitted(rows(below), fonts, text, cap_mm, true, false, side, &style, false, &mut said)?;
        let up = if lines.lines.len() > 1 { at.y - below } else { 0.0 };
        set = (lines, up);
    }
    notes.append(&mut said);
    Ok(set)
}

/// `value` as a release before #22084 set it, for a drawing that prints as it was saved. A line wider than the
/// box is set smaller, down to [`least_cap`] of the cell's cap height. Past that, a value that stays on one line
/// breaks between words onto more lines when they fit the box ([`broken_to_fit`]); otherwise it is clipped to the
/// box with [`ELLIPSIS`] (its first baseline stays where the cell's own size puts it). A value set smaller or
/// clipped is added to `notes` as [`Warning::Width`], and a clipped one as [`Warning::Clipped`] too. What else
/// doesn't fit is shown whole and added to `notes`.
fn value_as_saved(
    text: &TextCell,
    value_box: Aabb2,
    fonts: &PaperFonts,
    value: &str,
    side: HAlign,
    style: &TextStyle,
    notes: &mut Vec<Note>,
) -> Result<(PaperLines, Vec2), SketchError> {
    let width = value_box.size().x;
    let wrap = text.fit.wrap.then_some(width);
    let mut lines = fonts.lines(value, text.cap_mm, wrap, style)?;
    let mut used_cap = text.cap_mm;
    notes.extend(text.fit.warn_chars(value).map(Note::Fit));
    if widest(&lines) > width + EPS {
        let cap = (text.cap_mm * width / widest(&lines) * (1.0 - 1e-9)).max(least_cap(text.cap_mm));
        used_cap = cap;
        lines = fonts.lines(value, cap, wrap, style)?;
        if widest(&lines) > width + EPS
            && !text.fit.wrap
            && let Some((broken, broken_cap, at)) = broken_to_fit(text, value_box, fonts, value, side, style, text.fit.middle)?
        {
            if broken_cap < text.cap_mm - EPS {
                notes.push(Note::Fit(Warning::Width));
            }
            return Ok((broken, at));
        }
        notes.push(Note::Fit(Warning::Width));
        if widest(&lines) > width + EPS {
            lines = clipped(value, cap, wrap, width, fonts, style)?;
            notes.push(Note::Fit(Warning::Clipped));
        }
    }
    // An explicit middle (GOST's centred cells) also centres a drawing that prints as saved; a
    // legacy cell without it keeps its first baseline at the cell's own cap height.
    let (at, height) = if text.fit.middle {
        place_lines_middle(value_box, lines.lines.len(), used_cap, lines.pitch, side)
    } else {
        place_lines(value_box, lines.lines.len(), text.cap_mm, lines.pitch, side, text.fit.wrap)
    }
    .map_err(|e| SketchError::Invalid(e.to_string()))?;
    notes.extend(height.map(Note::Fit));
    Ok((lines, at))
}

/// The room given to a value's letters that would touch its label or the line under its cell, in millimetres.
const CLEAR_MM: f64 = 0.25;

/// How far the letters of `lines` reach below and above the first line's baseline, in millimetres; none
/// when they draw nothing.
fn ink(lines: &PaperLines) -> Option<(f64, f64)> {
    let (runs, fonts) = lines.set(Vec2::ZERO, 0.0).ok().flatten()?;
    let mut reach: Option<(f64, f64)> = None;
    for run in &runs {
        let Some(font) = font_in(&fonts, &run.font) else { continue };
        for placed in &run.glyphs {
            let Some(glyph) = font.glyphs.get(&placed.id) else { continue };
            for seg in glyph.outline.iter().flat_map(|outline| &outline.segs) {
                let bounds = seg.bounds();
                let at = |y: f64| run.origin.y + placed.rise + y * run.scale;
                let (low, high) = reach.unwrap_or((f64::INFINITY, f64::NEG_INFINITY));
                reach = Some((low.min(at(bounds.min.y)), high.max(at(bounds.max.y))));
            }
        }
    }
    reach
}

/// Keeps a value's letters clear of its label above and the line below, whose heights are `edges`
/// (#22084): text whose marks reach further than a capital's height, as Devanagari's and Arabic's do, is
/// moved up or down as little as clears both, and set smaller, on the same lines, when no place does.
/// Never smaller than a value of its kind may be: past that it stands in the middle. Letters that touch
/// neither stay where the cell text rule puts them.
fn clear_of_edges((lines, at): &mut (PaperLines, Vec2), text: &TextCell, edges: [f64; 2], right_to_left: bool, fonts: &PaperFonts) {
    let Some((low, high)) = ink(lines) else { return };
    if at.y + low >= edges[0] - EPS && at.y + high <= edges[1] + EPS {
        return;
    }
    let [below, above] = [edges[0] + CLEAR_MM, edges[1] - CLEAR_MM];
    let mut reach = (low, high);
    if high - low > above - below {
        let style = TextStyle { align: text_align(text.align.on_paper(right_to_left)), ..TextStyle::default() };
        // The size they are set at now, which their pitch follows.
        let Ok(own) = fonts.lines("", text.cap_mm, None, &style) else { return };
        let run_cap = text.cap_mm * lines.pitch / own.pitch;
        let least = run_cap.min(LEAST_CAP_MM);
        let cap = (run_cap * (above - below) / (high - low) * (1.0 - 1e-9)).max(least);
        let whole: Vec<&str> = lines.lines.iter().map(|(line, _)| line.as_str()).collect();
        // The words were set a moment ago: should a smaller size of them not be, they stay as they are.
        let Some((smaller, now)) = fonts.lines(&whole.join("\n"), cap, None, &style).ok().and_then(|set| ink(&set).map(|now| (set, now))) else {
            return;
        };
        (*lines, reach) = (smaller, now);
    }
    let (low, high) = reach;
    at.y = if high - low <= above - below { at.y.clamp(below - low, above - high) } else { (below + above - low - high) / 2.0 };
}

/// How lines stand on `side`'s anchor: from it at the left, round it in the middle, up to it at the right.
fn text_align(side: HAlign) -> TextAlign {
    match side {
        HAlign::Left => TextAlign::Left,
        HAlign::Centre => TextAlign::Center,
        HAlign::Right => TextAlign::Right,
    }
}

/// The widest of `lines`, in millimetres.
fn widest(lines: &PaperLines) -> f64 {
    lines.lines.iter().map(|(_, w)| *w).fold(0.0, f64::max)
}

/// `text` at `cap` with the most of its characters that fit `width`, then [`ELLIPSIS`]; nothing
/// at all when not even the ellipsis fits.
fn clipped(text: &str, cap: f64, wrap: Option<f64>, width: f64, fonts: &PaperFonts, style: &TextStyle) -> Result<PaperLines, SketchError> {
    let chars: Vec<char> = text.chars().collect();
    let with = |kept: usize| chars.iter().take(kept).chain(ELLIPSIS.chars().collect::<Vec<_>>().iter()).collect::<String>();
    let (mut fits, mut over) = (None, chars.len());
    let mut low = 0;
    while low < over {
        let mid = low + (over - low).div_ceil(2);
        let tried = fonts.lines(&with(mid), cap, wrap, style)?;
        if widest(&tried) > width + EPS {
            over = mid - 1;
        } else {
            low = mid;
            fits = Some(tried);
        }
    }
    let lines = match fits {
        Some(lines) => lines,
        None => fonts.lines(&with(0), cap, wrap, style)?,
    };
    if widest(&lines) > width + EPS {
        // Not even the ellipsis fits: the text draws nothing, and the notes say so.
        return fonts.lines("", cap, wrap, style);
    }
    Ok(lines)
}

/// A label's one line at `cap_mm`, no wider than `width` (#24621), in a drawing that prints as it was saved, by
/// the rule a value's line has there:
/// set smaller down to [`least_cap`], and past that clipped with [`ELLIPSIS`], so no ink reaches
/// past the cell. Either is added to `notes` as [`Warning::Width`], a clipped one as
/// [`Warning::Clipped`] too.
fn label_as_saved(text: &str, cap_mm: f64, width: f64, side: HAlign, fonts: &PaperFonts, notes: &mut Vec<Note>) -> Result<PaperLines, SketchError> {
    let style = TextStyle { align: text_align(side), ..TextStyle::default() };
    let mut lines = fonts.lines(text, cap_mm, None, &style)?;
    if widest(&lines) > width + EPS {
        notes.push(Note::Fit(Warning::Width));
        let cap = (cap_mm * width / widest(&lines) * (1.0 - 1e-9)).max(least_cap(cap_mm));
        lines = fonts.lines(text, cap, None, &style)?;
        if widest(&lines) > width + EPS {
            lines = clipped(text, cap, None, width, fonts, &style)?;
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
    value: &str,
    side: HAlign,
    style: &TextStyle,
    middle: bool,
) -> Result<Option<(PaperLines, f64, Vec2)>, SketchError> {
    let width = value_box.size().x;
    let least = least_cap(text.cap_mm);
    let step = ((text.cap_mm - least) / BREAK_TRIES).max(0.25);
    let mut cap = text.cap_mm;
    loop {
        let lines = fonts.lines(value, cap, Some(width), style)?;
        if lines.lines.iter().all(|(_, w)| *w <= width + EPS) {
            let (at, height) = if middle {
                place_lines_middle(value_box, lines.lines.len(), cap, lines.pitch, side)
            } else {
                place_lines(value_box, lines.lines.len(), cap, lines.pitch, side, true)
            }
            .map_err(|e| SketchError::Invalid(e.to_string()))?;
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

/// One non-empty GOST frame value, fitted whole in its field and centred as a block on both axes.
/// Its lines stay in the field's own frame until the result is turned onto the sheet; explicit
/// line breaks are kept, words may wrap, and a value still too large at the smallest letters is
/// clipped with an ellipsis so no ink leaves the cell. Answers its lines, their baseline anchor in
/// sheet millimetres, the field's angle and the fit notes of what was set.
fn frame_text(field: &FrameField, text: &str, fonts: &PaperFonts) -> Result<(PaperLines, Vec2, Vec<Note>), SketchError> {
    let style = TextStyle { align: TextAlign::Center, ..TextStyle::default() };
    let local = cad_geom::drawing_frame::field_box(field.along_mm, field.across_mm, PADDING_MM);
    let (along_room, across_room) = (local.max.x, local.max.y);
    let mut notes = Vec::new();
    let (mut lines, mut at) = fitted(local, fonts, text, field.cap_mm, true, true, HAlign::Centre, &style, false, &mut notes)?;
    let own = fonts.lines("", field.cap_mm, None, &style)?;
    let cap = cad_geom::drawing_frame::pitch_scaled_cap(field.cap_mm, lines.pitch, own.pitch);
    let height = cad_geom::drawing_frame::text_block_height(cap, lines.pitch, lines.lines.len());
    if widest(&lines) > along_room + EPS || height > across_room + EPS {
        // Even the smallest lettering does not fit every row: one bounded, clipped row stays in
        // the field rather than crossing its neighbouring cell.
        let flat = text.replace('\n', " ");
        let floor = FLOOR_CAP_MM.min(field.cap_mm).min(across_room);
        lines = clipped(&flat, floor, None, along_room, fonts, &style)?;
        (at, _) =
            place_lines_middle(local, lines.lines.len(), floor, lines.pitch, HAlign::Centre).map_err(|e| SketchError::Invalid(e.to_string()))?;
        notes.push(Note::Fit(Warning::Clipped));
    }
    // Local x runs along the baseline and local y across it, about the field's centre on the
    // sheet; solidcore places that offset in the field's turned frame.
    let anchor = cad_geom::drawing_frame::turned_block_anchor(field.rect.center(), field.angle, local, at);
    Ok((lines, anchor, notes))
}

/// The cap height of a one-row frame caption, reduced from `cap_mm` until its measured width fits
/// `room_mm`, the length inside its cell. A typed label with no room keeps its cap height.
fn frame_caption_cap(fonts: &PaperFonts, text: &str, cap_mm: f64, room_mm: Option<f64>, style: &TextStyle) -> Result<f64, SketchError> {
    let Some(room) = room_mm.filter(|room| *room > EPS) else { return Ok(cap_mm) };
    let least = FLOOR_CAP_MM.min(cap_mm);
    let mut cap = cap_mm;
    // Width follows cap height closely; remeasure so a face whose outlines do not scale exactly
    // still fits. Stop at the floor or when no lower value is reachable.
    for _ in 0..8 {
        let width = widest(&fonts.lines(text, cap, None, style)?);
        if width <= room + EPS {
            return Ok(cap);
        }
        let next = cad_geom::drawing_frame::cap_for_room(cap, width, room, least);
        if next >= cap {
            break;
        }
        cap = next;
    }
    Ok(cap)
}

/// The frame's labels on `sheet` ([`SheetLayout::frame_labels`]: the zone letters and numbers, the
/// sheet's size and GOST's captions), and the values of its GOST fields from `cells`
/// ([`shown_frame`]), each as one line in the drawing's lettering (`fonts`), centred or aligned on
/// its place. A label no font can set is left off and goes unnoted: the frame's text is never a
/// reason to refuse a sheet.
pub fn lay_frame(sheet: &SheetLayout, fonts: &PaperFonts, cells: &[CellText], language: &str) -> Laid {
    let mut out = Laid::default();
    for label in sheet.frame_labels() {
        let align = match label.align {
            LabelAlign::Centre => TextAlign::Center,
            LabelAlign::Left => TextAlign::Left,
            LabelAlign::Right => TextAlign::Right,
        };
        let style = TextStyle { align, ..TextStyle::default() };
        let caption = match label.message {
            Some("drawing.paper.frame.format") => {
                let size = label.text.strip_prefix("Формат ").unwrap_or(&label.text);
                format!("{} {size}", crate::paper_words::word(language, "drawing.paper.frame.format"))
            }
            Some(id) => crate::paper_words::word(language, id).to_string(),
            None => label.text.clone(),
        };
        let cap = match frame_caption_cap(fonts, &caption, label.cap_mm, label.room_mm, &style) {
            Ok(cap) => cap,
            Err(SketchError::FontPending) => {
                out.pending = true;
                continue;
            }
            Err(_) => continue,
        };
        // The anchor is on the first baseline: solidcore moves from the capitals' centre backwards
        // along the text's own up direction, so a turned label is centred across its column too.
        let at = cad_geom::label_place::label_baseline(label.at, label.angle, cap);
        match Outcome::from(fonts.lines(&caption, cap, None, &style).map(|lines| (lines, at, label.angle))) {
            Outcome::Set(text) => out.texts.push(text),
            Outcome::Pending => out.pending = true,
            Outcome::Refused(_) => {}
        }
    }
    for field in sheet.frame_fields() {
        let Some(text) = cells.iter().rev().find(|cell| cell.name == field.name).map(|cell| cell.text.as_str()).filter(|text| !text.is_empty())
        else {
            continue;
        };
        match frame_text(&field, text, fonts) {
            Ok((lines, at, notes)) => {
                out.notes.extend(notes.into_iter().map(|note| (field.name.to_string(), note)));
                out.texts.push((lines, at, field.angle));
            }
            Err(SketchError::FontPending) => out.pending = true,
            Err(_) => {}
        }
    }
    out
}

impl Laid {
    /// The measured text set on paper, upright. Measuring admitted the font and found every glyph,
    /// so what was measured is set.
    pub fn set(&self) -> Set {
        let mut out = Set::default();
        for (lines, at, angle) in &self.texts {
            if let Ok(Some((runs, fonts))) = lines.set(*at, *angle) {
                out.runs.extend(runs);
                out.fonts.extend(fonts);
            }
        }
        for (lines, at) in &self.hints {
            if let Ok(Some((runs, fonts))) = lines.set(*at, 0.0) {
                out.runs.extend(runs);
                out.fonts.extend(fonts);
            }
        }
        out
    }
}

#[cfg(test)]
#[path = "title_block_text_tests.rs"]
mod tests;
