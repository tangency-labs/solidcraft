//! Edit Text: the shared feature dialog (OK/Cancel, expression fields) for the source of a
//! sketch text's outlines; OK runs `sketch.edit_text`. The canvas follows the fields as they
//! change (live `sketch.edit_text`); the whole edit is one undo step and Cancel puts the text
//! back. The Text tool places a text and opens this dialog on it, so a new text is typed here too.
use solidcraft_engine::geom::prelude::*;
use std::sync::{Arc, OnceLock};

use serde_json::{Value, json};
use solidcraft_engine::{
    Sel, StepId,
    doc::{Document, expr::Kind as ValueKind},
    find_command,
    sketch::{LinkKind, LinkSource, MissingCharacters, TextAlign, TextStyle, TextVerticalAlign},
};

use crate::SolveApp;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs::{Dialog, Kind};
use crate::selection::SelInput;
use crate::tool_form::{Accessory, Control, Field};

/// Field rows after the text: position, height (lengths), angle, letter spacing (a length),
/// line spacing (a factor) and the width of its box (a length).
const LABELS: [&str; FIELDS] = ["X", "Y", "Height", "Angle", "Letter Spacing", "Line Spacing", "Width"];
const KINDS: [ValueKind; FIELDS] =
    [ValueKind::Length, ValueKind::Length, ValueKind::Length, ValueKind::Angle, ValueKind::Length, ValueKind::Unitless, ValueKind::Length];
const FIELDS: usize = 7;
/// The first field after the position: these carry over to the next text.
const HEIGHT: usize = 2;
/// The field shown in degrees, and the one without a unit.
const ANGLE: usize = 3;
const LINE_SPACING: usize = 5;
/// The field for the width of the text's box (0: none).
const WIDTH: usize = 6;

/// Starts the words' expression in the Text field (`='W' + number(Width)`, #9281).
const FORMULA: char = '=';

/// No input is active: a click on the canvas picks no path until the Path chip is clicked.
const NO_INPUT: usize = usize::MAX;

/// The Edit Text dialog's state: the text being edited and its values as expressions.
#[derive(Clone, Debug)]
pub struct Tx {
    sketch: u64,
    pub(crate) link: String,
    /// The words as typed, or `=` and the expression they follow.
    pub(crate) text: String,
    initial_text: String,
    /// The saved words follow an expression: an untouched Text field keeps it.
    initial_formula: bool,
    /// A family, a file path or `=Name` for a text parameter. Empty selects the built-in font.
    pub(crate) font: String,
    initial_font: String,
    /// The text's custom RGB colour; None uses the theme colour.
    pub(crate) color: Option<[u8; 3]>,
    initial_color: Option<[u8; 3]>,
    values: [String; FIELDS],
    /// The fields as first shown; an untouched field keeps its exact saved value.
    initial: [String; FIELDS],
    /// The saved source: x, y, height (mm), angle (rad), letter spacing (mm), line spacing and width (mm).
    original: [f64; FIELDS],
    /// The expressions saved behind x, y, height and angle (a field shows its expression, and
    /// keeps it while untouched).
    exprs: [Option<String>; FIELDS],
    /// Bold, italic, alignment, the path (the Path input's curve) and its direction as chosen.
    pub(crate) style: TextStyle,
    initial_style: TextStyle,
    /// The Path chip was clicked: the next curve clicked on the canvas is the path.
    picking: bool,
    pub(crate) unit: &'static str,
    /// Focus the text with all of it selected (typing replaces it).
    focus: bool,
    /// Filters the font list.
    font_filter: String,
    /// The checkpoint from before the dialog changed the design (its first live change, or the
    /// Text tool placing the text): Cancel goes back to it.
    start: Option<u64>,
    /// The newest undo step when `start` was made.
    before: Option<StepId>,
    /// The dialog's own undo step, from before its first change: while the history holds it,
    /// later changes fold into it.
    folded: Option<StepId>,
    /// The last parameters the canvas was given (tried once, whether they worked or not).
    tried: Option<Value>,
    /// The source the live preview made: a design that shows it was changed by the dialog itself.
    shown: Option<Source>,
    /// The Text tool put this text down: Apply is offered, and the next text starts like it.
    placed: bool,
    /// Apply kept the last text: no text is edited until a click places the next one.
    waiting: bool,
}

impl Tx {
    /// The Text tool placed this dialog's text (not Edit Text on a text already there).
    pub(crate) fn placed(&self) -> bool {
        self.placed
    }

    /// Apply kept the last text and the dialog waits for the click that places the next one.
    pub(crate) fn waiting(&self) -> bool {
        self.waiting
    }

    /// Start a text just placed with what the dialog showed: everything but where it stands
    /// (its position, and the curve the last text followed). A font that was just `refused` stays
    /// out: the text keeps the one it was placed in. An expression kept by Apply that no longer
    /// works (its parameter was undone since) carries over as the number it gave.
    fn carry(&mut self, last: &Tx, refused: Option<&str>, doc: &Document) {
        self.text.clone_from(&last.text);
        if refused != Some(last.font.as_str()) {
            self.font.clone_from(&last.font);
        }
        self.color = last.color;
        self.style.bold = last.style.bold;
        self.style.italic = last.style.italic;
        self.style.align = last.style.align;
        self.style.vertical_align = last.style.vertical_align;
        let numbers = fields(&last.original, &Default::default(), self.unit, crate::prefs::unit_scale(&doc.units).0);
        for (i, (value, number)) in self.values.iter_mut().zip(numbers).enumerate().skip(HEIGHT) {
            let (Some(shown), Some(kept), Some(kind)) = (last.values.get(i), last.initial.get(i), KINDS.get(i)) else { continue };
            // What was typed since Apply stays as typed, with its own error.
            *value = if shown == kept && !works(doc, i, shown, *kind) { number } else { shown.clone() };
        }
    }
}

/// Whether the text commands take `text` in field `i`: read as they read it (a bare number beside a
/// parameter is in the design's unit), and within their limits.
fn works(doc: &Document, i: usize, text: &str, kind: ValueKind) -> bool {
    let text = doc.with_design_unit(text.trim(), kind);
    Document::eval_as_features(&doc.evaluation_values(), &text, kind).is_ok_and(|v| match i {
        HEIGHT => v > 1e-6 && v < 1e5,
        LINE_SPACING => (0.05..=100.0).contains(&v),
        WIDTH => (0.0..=1e6).contains(&v),
        _ => v.abs() <= 1e5,
    })
}

/// The font and height of the text placed last (this session): the next one starts with them.
#[derive(Clone, Debug)]
pub(crate) struct LastText {
    /// Empty: the built-in font.
    font: String,
    /// In mm.
    height: f64,
    /// The expression the height followed.
    height_expr: Option<String>,
}

impl LastText {
    /// The text Apply kept, for the next one its waiting dialog places: a text placed in another
    /// tab meanwhile doesn't count.
    fn applied(k: &Tx) -> Self {
        let ([_, _, height, ..], [_, _, height_expr, ..]) = (&k.original, &k.exprs);
        LastText { font: k.font.clone(), height: *height, height_expr: height_expr.clone() }
    }

    /// The fonts and heights to try in turn. The height's expression is left out where the design
    /// can't use it (its parameter was undone, or is another design's): the size in mm takes its
    /// place with nothing to report. The font can be gone (uninstalled, its file moved). The last
    /// one, the built-in font at the size in mm, always works.
    fn choices(&self, doc: &Document) -> Vec<(&str, Value)> {
        let mut fonts = vec![self.font.as_str()];
        if !self.font.is_empty() {
            fonts.push("");
        }
        let heights: Vec<Value> =
            self.height_expr.iter().filter(|e| works(doc, HEIGHT, e, ValueKind::Length)).map(|e| json!(e)).chain([json!(self.height)]).collect();
        fonts.into_iter().flat_map(|font| heights.iter().map(move |height| (font, height.clone()))).collect()
    }
}

/// A text source as the dialog sees it: text (`=` and its expression when the words follow one),
/// font (empty: built-in), its values, its style and the expressions behind its values.
type Source = (String, String, Option<[u8; 3]>, [f64; FIELDS], TextStyle, [Option<String>; FIELDS]);

/// The Text tool's command.
const TOOL: &str = "sketch.text";

/// What the Text tool puts down, ready to be typed over.
const PLACEHOLDER: &str = "Text";

/// Resolve an outline or filled letter only when all its boundaries belong to one text.
pub(crate) fn entity_for_selection(app: &SolveApp, selection: &Sel) -> Option<String> {
    let sid = app.session.active_sketch?;
    let state = crate::open_meshing::session_world(&app.session);
    let ss = state.sketch(sid)?;
    let ids = match selection {
        Sel::SketchCurve { id, .. } => vec![id.clone()],
        Sel::Profile { sketch, index } if *sketch == sid => ss.profiles.get(*index)?.curve_ids(),
        // A point of a letter's outline stands for its text (a double-click often lands on one).
        Sel::SketchPoint { id } => {
            let point = ss.sketch.resolve_point(id).and_then(|i| ss.sketch.points.get(i))?;
            let link = point.link.as_deref()?;
            vec![ss.sketch.curves.iter().find(|curve| curve.link.as_deref() == Some(link))?.id.clone()]
        }
        _ => return None,
    };
    let mut link = None;
    for id in &ids {
        let curve = ss.sketch.curves.iter().find(|curve| &curve.id == id)?;
        let source = ss.sketch.link(curve.link.as_deref()?)?;
        if source.kind != LinkKind::Text || link.is_some_and(|old| old != source.id.as_str()) {
            return None;
        }
        link = Some(source.id.as_str());
    }
    ids.into_iter().next()
}

thread_local! {
    /// Shift is held in the viewport: a click picks one letter of a text, not the whole text.
    static ONE_LETTER: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The viewport's modifiers each frame: Shift picks letters one by one.
pub(crate) fn set_one_letter(on: bool) {
    ONE_LETTER.with(|c| c.set(on));
}

pub(crate) fn one_letter() -> bool {
    ONE_LETTER.with(std::cell::Cell::get)
}

/// The profiles a pointer on profile `index` of `sketch` stands for as one text: [`text_profiles`],
/// unless Shift is held (it picks one letter). A click picks them and the hover lights them, so
/// the two cannot drift apart.
pub(crate) fn whole_text(s: &solidcraft_engine::Session, sketch: u64, index: usize) -> Option<Vec<usize>> {
    if one_letter() { None } else { text_profiles(s, sketch, index) }
}

/// A text is picked whole: the profiles of its letters when profile `index` of `sketch` is a
/// letter of one text (none when it is bounded by other geometry alone, or by two texts). A
/// letter that other geometry crosses (a face's projected edge the text runs over) is cut into
/// pieces bounded by both: each piece inside the letter is picked, so the letter is picked
/// whole. The letters' counters (the inside of an O) are left out, and a click inside one picks
/// that counter alone (#4753); inside one, a letter is a letter again. The picked profile comes
/// first.
pub(crate) fn text_profiles(s: &solidcraft_engine::Session, sketch: u64, index: usize) -> Option<Vec<usize>> {
    match classify(s, sketch, index, true)? {
        Part::Letters(letters) => Some(letters),
        Part::Counter | Part::Other => None,
    }
}

/// Whether profile `index` of `sketch` is a counter of a text, or a piece of one: inside an even
/// number of the text's outlines, but not none (the inside of an O, also where a line crosses it).
/// A marquee leaves it out, as a click on a letter does (#32588).
pub(crate) fn is_counter(s: &solidcraft_engine::Session, sketch: u64, index: usize) -> bool {
    matches!(classify(s, sketch, index, false), Some(Part::Counter))
}

/// Whether a profile lies inside a letter, including pieces split by other curves.
pub(crate) fn is_letter(s: &solidcraft_engine::Session, sketch: u64, index: usize) -> bool {
    matches!(classify(s, sketch, index, false), Some(Part::Letters(_)))
}

/// What a profile of a sketch is to the text that bounds it.
enum Part {
    /// A letter: the profiles of all the text's letters, the picked one first.
    Letters(Vec<usize>),
    /// A counter, or a piece of one.
    Counter,
    /// Outside every letter though the text bounds it (a region round the letters).
    Other,
}

/// `list_letters` false leaves a letter's list empty, for a caller that only asks what it is.
fn classify(s: &solidcraft_engine::Session, sketch: u64, index: usize, list_letters: bool) -> Option<Part> {
    let state = crate::open_meshing::session_world(s);
    let ss = state.sketch(sketch)?;
    // The one text bounding a profile, with or without other curves.
    let text_of = |profile: &solidcraft_engine::sketch::Profile| -> Option<String> {
        let mut link: Option<&str> = None;
        for id in profile.curve_ids() {
            let curve = ss.sketch.curves.iter().find(|curve| curve.id == id)?;
            match curve.link.as_deref().and_then(|l| ss.sketch.link(l)).filter(|source| source.kind == LinkKind::Text) {
                Some(source) if link.is_some_and(|old| old != source.id.as_str()) => return None,
                Some(source) => link = Some(source.id.as_str()),
                None => {}
            }
        }
        link.map(str::to_owned)
    };
    let link = text_of(ss.profiles.get(index)?)?;
    // The text's own outlines, the other curves left out: a point is in a letter when an odd
    // number of them surround it (an O's ring is in one, its counter in two).
    let mut own = ss.sketch.clone();
    for curve in &mut own.curves {
        if curve.link.as_deref() != Some(link.as_str()) {
            curve.construction = true;
        }
    }
    let outlines = solidcraft_engine::sketch::find_profiles(&own);
    let around = |i: usize| {
        ss.profiles.get(i).map_or(0, |p| {
            let at = p.region.interior_point();
            outlines.iter().filter(|o| o.region.outer.contains(at)).count()
        })
    };
    let in_letter = |i: usize| around(i) % 2 == 1;
    // Only a piece inside a letter picks the text: the region round the letters (a face's,
    // bounded by its edges and the letters crossing them) does not, and neither does a counter
    // (the inside of an e or the circles of a %), which is picked alone (#4753, #12196).
    if !in_letter(index) {
        return Some(if around(index) > 0 { Part::Counter } else { Part::Other });
    }
    if !list_letters {
        return Some(Part::Letters(Vec::new()));
    }
    let mut letters: Vec<usize> =
        (0..ss.profiles.len()).filter(|&i| ss.profiles.get(i).and_then(text_of).is_some_and(|l| l == link) && in_letter(i)).collect();
    letters.sort_by_key(|&i| i != index);
    (!letters.is_empty()).then_some(Part::Letters(letters))
}

/// Text outside the group being edited is read-only. Newly drawn text is inside.
pub(crate) fn in_edit_scope(sk: &solidcraft_engine::sketch::Sketch, entity: &str) -> bool {
    sk.open_group_now().and_then(|b| b.open.as_ref()).is_none_or(|open| !open.outside.iter().chain(&open.points).any(|id| id == entity))
}

/// Only a complete selection belonging to one text source can seed the editor.
pub(crate) fn selected_entity(app: &SolveApp) -> Option<String> {
    let sk = app.session.doc.sketch(app.session.active_sketch?).ok()?;
    let mut selected = None;
    let mut link = None;
    for selection in &app.session.selection {
        let id = entity_for_selection(app, selection)?;
        let curve = sk.curves.iter().find(|curve| curve.id == id)?;
        let source = sk.link(curve.link.as_deref()?)?;
        if source.kind != LinkKind::Text || link.is_some_and(|old| old != source.id.as_str()) {
            return None;
        }
        link = Some(source.id.as_str());
        selected = Some(id.clone());
    }
    selected.filter(|id| in_edit_scope(sk, id))
}

/// The link of the one text the selection belongs to (see [`selected_entity`]).
pub(crate) fn selected_link(app: &SolveApp) -> Option<String> {
    let entity = selected_entity(app)?;
    let sk = app.session.doc.sketch(app.session.active_sketch?).ok()?;
    sk.curves.iter().find(|curve| curve.id == entity)?.link.clone()
}

/// The curve of a sketch text that `selection`, the item under the pointer, picks, if it picks
/// one. A double-click edits the text it lands on, whatever else the selection holds: in Add
/// mode (#24826) the selection keeps earlier picks, such as a line, beside the text.
pub(crate) fn text_entity(app: &SolveApp, selection: &Sel) -> Option<String> {
    let id = entity_for_selection(app, selection)?;
    let sk = app.session.doc.sketch(app.session.active_sketch?).ok()?;
    let curve = sk.curves.iter().find(|curve| curve.id == id)?;
    (sk.link(curve.link.as_deref()?)?.kind == LinkKind::Text).then_some(id)
}

/// Show every outline affected by the open editor without changing feature selections.
pub(crate) fn highlighted(app: &SolveApp) -> Vec<Sel> {
    let Some(Kind::Text(tx)) = app.dialog.as_ref().map(|dialog| &dialog.kind) else { return Vec::new() };
    let Ok(sk) = app.session.doc.sketch(tx.sketch) else { return Vec::new() };
    sk.curves
        .iter()
        .filter(|curve| curve.link.as_deref() == Some(tx.link.as_str()))
        .map(|curve| Sel::SketchCurve { id: curve.id.clone(), sketch: None })
        .collect()
}

/// A value shown in a field: rounded so binary noise does not show, with its unit.
fn shown(value: f64, unit: &str) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    let text = if text == "-0" { "0" } else { text };
    if unit.is_empty() { text.to_string() } else { format!("{text} {unit}") }
}

/// The saved text source behind `link` in the active sketch: its text, its font (empty: the built-in
/// font), and x, y, height and angle.
fn source(app: &SolveApp, sketch: u64, link: &str) -> Option<Source> {
    if app.session.active_sketch != Some(sketch) {
        return None;
    }
    let sk = app.session.doc.sketch(sketch).ok()?;
    let source = sk.link(link).filter(|source| source.kind == LinkKind::Text)?;
    let LinkSource::Text { text, at, height, angle, font, color, style, exprs } = &source.source else { return None };
    let values = [at.x, at.y, *height, *angle, style.letter_spacing, style.line_spacing, style.width];
    let text = exprs.text.as_ref().map_or_else(|| text.clone(), |e| format!("{FORMULA}{e}"));
    let font = exprs.font.as_ref().map_or_else(|| font.clone().unwrap_or_default(), |name| format!("{FORMULA}{name}"));
    let exprs = [&exprs.x, &exprs.y, &exprs.height, &exprs.angle, &exprs.letter_spacing, &exprs.line_spacing, &exprs.width].map(Option::clone);
    Some((text, font, *color, values, style.clone(), exprs))
}

/// Whether the saved words of `link` follow an expression.
fn formula_saved(app: &SolveApp, sketch: u64, link: &str) -> bool {
    let source = app.session.doc.sketch(sketch).ok().and_then(|sk| sk.link(link).map(|l| l.source.clone()));
    matches!(source, Some(LinkSource::Text { exprs, .. }) if exprs.text.is_some())
}

/// The fields as shown: a value, or the expression behind it.
fn fields(original: &[f64; FIELDS], exprs: &[Option<String>; FIELDS], unit: &'static str, scale: f64) -> [String; FIELDS] {
    std::array::from_fn(|i| {
        if let Some(Some(e)) = exprs.get(i) {
            return e.clone();
        }
        let value = original.get(i).copied().unwrap_or_default();
        match i {
            ANGLE => shown(value.to_degrees(), "deg"),
            LINE_SPACING => shown(value, ""),
            _ => shown(value * scale, unit),
        }
    })
}

/// The dialog for a text: its Path input holds the curve the text follows; no input is active
/// until the Path chip is clicked.
fn dialog(tx: Box<Tx>) -> Dialog {
    let inputs = inputs_for(&tx);
    let mut d = Dialog::new(Kind::Text(tx), inputs);
    d.active = NO_INPUT;
    d
}

fn inputs_for(tx: &Tx) -> Vec<SelInput> {
    let mut path = SelInput::new("Path", crate::selection::CURVES, false);
    path.items.extend(tx.style.path.iter().map(|id| Sel::SketchCurve { id: id.clone(), sketch: None }));
    vec![path]
}

/// Each frame, before the rows: the path is the Path input's curve; a new pick ends picking.
pub(crate) fn sync_path(d: &mut Dialog) {
    let Kind::Text(k) = &mut d.kind else { return };
    let picked = d.inputs.first().and_then(|i| i.items.first()).and_then(|sel| match sel {
        Sel::SketchCurve { id, .. } => Some(id.clone()),
        _ => None,
    });
    if picked != k.style.path {
        k.style.path = picked;
        k.picking = false;
    }
    // The next click places the next text; it picks no path.
    k.picking &= !k.waiting;
    if !k.picking {
        d.active = NO_INPUT;
    }
}

/// The dialog's kind for the text that `entity` (an outline curve) belongs to.
fn kind_for(app: &SolveApp, entity: &str) -> Option<Kind> {
    let sketch = app.session.active_sketch?;
    let sk = app.session.doc.sketch(sketch).ok()?;
    let link = sk.curves.iter().find(|curve| curve.id == entity).and_then(|curve| curve.link.clone())?;
    if sk.is_closed_group_text_link(&link) || !in_edit_scope(sk, entity) {
        return None;
    }
    let (text, font, color, original, style, exprs) = source(app, sketch, &link)?;
    let (scale, unit) = crate::prefs::unit_scale(&app.session.doc.units);
    let values = fields(&original, &exprs, unit, scale);
    let mut tx = Tx {
        initial_formula: formula_saved(app, sketch, &link),
        sketch,
        link,
        initial_text: text.clone(),
        text,
        initial_font: font.clone(),
        font,
        initial_color: color,
        color,
        initial: values.clone(),
        values,
        original,
        exprs,
        unit,
        initial_style: style.clone(),
        style,
        picking: false,
        focus: true,
        font_filter: String::new(),
        start: None,
        before: None,
        folded: None,
        tried: None,
        shown: None,
        placed: false,
        waiting: false,
    };
    // The canvas already shows the fields as they open.
    tx.tried = edit_params(app, &tx).ok();
    Some(Kind::Text(Box::new(tx)))
}

/// `Dialog::for_command`: Edit Text with one text's outlines selected.
pub(crate) fn start(app: &SolveApp, id: &str) -> Option<(Kind, Vec<SelInput>)> {
    if id != "sketch.edit_text" {
        return None;
    }
    let Kind::Text(tx) = kind_for(app, &selected_entity(app)?)? else { return None };
    let inputs = inputs_for(&tx);
    Some((Kind::Text(tx), inputs))
}

/// Open the dialog for the text an outline (picked with the Edit Text tool) belongs to.
pub(crate) fn open(app: &mut SolveApp, entity: &str) {
    match kind_for(app, entity) {
        Some(Kind::Text(tx)) => {
            app.dialog = Some(dialog(tx));
            app.tool = None;
        }
        _ => app.set_status(tr!(app, "sketch.text_choose_outline"), true),
    }
}

/// The Text tool's click: put a placeholder text down at `at` (sketch coordinates) and open
/// Edit Text on it, its text selected so that typing replaces it. Cancel takes it away again;
/// OK keeps it as one undo step. It starts with the font and height of the text placed last;
/// the first one is `height` high in the built-in font. After Apply the open dialog goes on with
/// the new text and keeps all its settings.
pub(crate) fn place(app: &mut SolveApp, at: cad_values::Vec2, height: f64) {
    place_in(app, at, None, height);
}

/// The Text tool dragged a box out, from one corner to the opposite one: [`place`] with the text
/// in it, its first line at the top and its lines breaking at the box's width. The box's height
/// is not kept: the text takes the lines it needs. False: the drag has no width, so no box.
pub(crate) fn place_box(app: &mut SolveApp, a: cad_values::Vec2, b: cad_values::Vec2, height: f64) -> bool {
    let dragged: solidcraft_engine::geom::Aabb2 = [a, b].into_iter().collect();
    let width = dragged.size().x;
    // NaN is no box either.
    if width.is_nan() || width <= 1e-6 {
        return false;
    }
    place_in(app, cad_values::Vec2::new(dragged.min.x, dragged.max.y), Some(width), height);
    true
}

fn place_in(app: &mut SolveApp, at: cad_values::Vec2, width: Option<f64>, height: f64) {
    let before = newest_step(app);
    let Some(checkpoint) = app.session.execute("edit.checkpoint", &json!({})).ok().and_then(|r| r["checkpoint"].as_u64()) else { return };
    let open = if waiting(app) { app.dialog.take() } else { None };
    let last = match open.as_ref().map(|d| &d.kind) {
        Some(Kind::Text(k)) => Some(LastText::applied(k)),
        _ => app.last_text.clone(),
    };
    let choices = last.as_ref().map_or_else(|| vec![("", json!(height))], |last| last.choices(&app.session.doc));
    let mut placed = Err(String::new());
    let mut font = "";
    // A refusal on the way stays in the status line: it says why the font is another.
    for (name, height) in choices {
        font = name;
        let mut params = json!({"text": PLACEHOLDER, "at": [at.x, at.y], "height": height, "font": name});
        if let Some(width) = width {
            params["width"] = json!(width);
            params["vertical_align"] = json!("top");
        }
        placed = app.run("sketch.text", params);
        if placed.is_ok() {
            break;
        }
    }
    let refused = last.as_ref().map(|last| last.font.as_str()).filter(|name| *name != font);
    let curve = placed.as_ref().ok().and_then(|v| v["curves"].get(0)?.as_str().map(str::to_owned));
    match curve.and_then(|curve| kind_for(app, &curve)) {
        Some(Kind::Text(mut tx)) => {
            tx.start = Some(checkpoint);
            tx.before = before;
            tx.folded = newest_step(app);
            tx.placed = true;
            app.dialog = Some(match open {
                Some(mut d) => {
                    if let Kind::Text(last) = &d.kind {
                        let own = width.and(tx.values.last().cloned());
                        tx.carry(last, refused, &app.session.doc);
                        // The box just dragged out, not the last text's.
                        if let (Some(own), Some(value)) = (own, tx.values.last_mut()) {
                            *value = own;
                            tx.style.vertical_align = TextVerticalAlign::Top;
                        }
                    }
                    d.inputs = inputs_for(&tx);
                    d.kind = Kind::Text(tx);
                    d.active = NO_INPUT;
                    d
                }
                None => dialog(tx),
            });
            app.tool = None;
        }
        _ => {
            let forget = placed.is_err();
            let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": checkpoint, "forget": forget}));
            app.set_status(placed.err().unwrap_or_else(|| tr!(app, "sketch.text_not_placed").into()), true);
            // Still waiting for a click that places it.
            app.dialog = open;
        }
    }
}

/// Apply kept the text: the dialog stays open with its settings, and the Text tool takes the
/// click that places the next one. The text kept is an undo step of its own.
pub(crate) fn place_next(app: &mut SolveApp, k: &mut Tx) {
    closed(app, k, true);
    // As saved: a value typed as `name = value` made its parameter, and the next text follows it.
    if let Some((text, font, color, original, _, exprs)) = source(app, k.sketch, &k.link) {
        let (scale, unit) = crate::prefs::unit_scale(&app.session.doc.units);
        k.values = fields(&original, &exprs, unit, scale);
        k.initial.clone_from(&k.values);
        (k.original, k.exprs) = (original, exprs);
        (k.text, k.font, k.color) = (text, font, color);
    }
    k.link.clear();
    k.style.path = None;
    k.style.reverse = false;
    k.waiting = true;
    crate::sketch_tools::clear_snap();
    app.tool = crate::tools::Tool::for_command(TOOL);
    app.set_tool_hint(crate::tools::hint(TOOL));
}

/// Run one of the dialog's changes: the undo history keeps one step for the whole dialog (the
/// first change's, which goes back to the design from before it). Once Undo has taken that one
/// back, the next change makes a new one.
fn folded<T>(app: &mut SolveApp, k: &mut Tx, run: impl FnOnce(&mut SolveApp) -> T) -> T {
    let mut undo = std::mem::take(&mut app.session.undo);
    let out = run(app);
    let pushed = std::mem::take(&mut app.session.undo);
    let held = k.folded.is_some_and(|own| undo.iter().any(|step| step.id == own));
    if !held && !pushed.is_empty() {
        k.folded = pushed.iter().map(|step| step.id).next();
        undo.extend(pushed);
    }
    app.session.undo = undo;
    out
}

/// Each frame: show the fields on the canvas (a live edit) when they changed. Fields that make
/// no text (an empty one, a half-typed value) leave the last good preview.
/// A changed preview returns its result for the dialog's error row; unchanged fields keep it.
pub(crate) fn preview(app: &mut SolveApp, k: &mut Tx) -> Option<Result<(), String>> {
    if k.waiting {
        return None;
    }
    let Ok(params) = edit_params(app, k) else { return None };
    if k.tried.as_ref() == Some(&params) {
        return None;
    }
    k.tried = Some(params.clone());
    if k.start.is_none() {
        let checkpoint = match app.session.execute("edit.checkpoint", &json!({})) {
            Ok(result) => match result.get("checkpoint").and_then(Value::as_u64) {
                Some(checkpoint) => checkpoint,
                None => return Some(Err("the text preview could not create a checkpoint".into())),
            },
            Err(error) => return Some(Err(error.to_string())),
        };
        k.start = Some(checkpoint);
        k.before = newest_step(app);
    }
    let mut live = params;
    live["live"] = json!(true);
    // The live edit runs on the design itself: a typed definition is made once, by OK, and the
    // preview shows its value (#4071).
    let at = live.get_mut("at").and_then(Value::as_array_mut).map(|a| a.iter_mut().collect::<Vec<_>>()).unwrap_or_default();
    for v in at {
        value_of_definition(v);
    }
    for key in ["height", "angle", "width"] {
        if let Some(v) = live.get_mut(key) {
            value_of_definition(v);
        }
    }
    Some(
        folded(app, k, |app| app.session.execute("sketch.edit_text", &live))
            .map(|_| {
                k.shown = source(app, k.sketch, &k.link);
            })
            .map_err(|error| error.to_string()),
    )
}

/// A field typed as `name = value`, as just its value.
fn value_of_definition(v: &mut Value) {
    if let Some((_, rhs)) = v.as_str().and_then(solidcraft_engine::doc::expr::definition) {
        *v = json!(rhs);
    }
}

/// OK: the fields' final edit (which also brings the features after the sketch up to date), in
/// the dialog's one undo step. With no text placed since Apply there is nothing left to do.
pub(crate) fn apply(app: &mut SolveApp, k: &mut Tx) -> Result<(), String> {
    if k.waiting {
        return Ok(());
    }
    let params = edit_params(app, k)?;
    folded(app, k, |app| app.run("sketch.edit_text", params))?;
    k.shown = source(app, k.sketch, &k.link);
    if k.placed
        && let Some((_, font, _, [_, _, height, ..], _, [_, _, height_expr, ..])) = &k.shown
    {
        app.last_text = Some(LastText { font: font.clone(), height: *height, height_expr: height_expr.clone() });
    }
    Ok(())
}

/// The dialog closed: applied, its changes stay; otherwise the design goes back to how it was
/// before them (a placed text goes away). Texts kept with Apply stay either way, and the tool
/// waiting to place the next one ends with the dialog.
pub(crate) fn closed(app: &mut SolveApp, k: &mut Tx, applied: bool) {
    if k.waiting && placing(app) {
        app.tool = None;
    }
    if let Some(checkpoint) = k.start.take() {
        // The checkpoint holds the whole design and its history: restoring it would also
        // discard whatever else was done since.
        let others = !applied && edited_since(app, k.before);
        let _ = app.session.execute("edit.restore_checkpoint", &json!({"checkpoint": checkpoint, "forget": applied || others}));
        if others {
            app.set_status(tr!(app, "sketch.text_kept").to_owned(), false);
        }
    }
}

fn newest_step(app: &SolveApp) -> Option<StepId> {
    app.session.undo.iter().map(|step| step.id).max()
}

/// Is there an undo step after `before` that is not one of the dialog's own, the text's?
fn edited_since(app: &SolveApp, before: Option<StepId>) -> bool {
    let own = |label: &str| ["sketch.text", "sketch.edit_text"].iter().any(|id| find_command(id).is_some_and(|c| c.label == label));
    app.session.undo.iter().any(|step| Some(step.id) > before && !own(&step.label))
}

/// Is the Edit Text dialog open?
pub(crate) fn editing(app: &SolveApp) -> bool {
    matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Text(_)))
}

/// The text Edit Text is open on.
pub(crate) fn open_link(app: &SolveApp) -> Option<String> {
    match app.dialog.as_ref().map(|d| &d.kind) {
        Some(Kind::Text(k)) if !k.waiting => Some(k.link.clone()),
        _ => None,
    }
}

/// Is it open after Apply, waiting for the click that places the next text?
pub(crate) fn waiting(app: &SolveApp) -> bool {
    matches!(app.dialog.as_ref().map(|d| &d.kind), Some(Kind::Text(k)) if k.waiting)
}

/// Is the Text tool running?
fn placing(app: &SolveApp) -> bool {
    app.tool.as_ref().is_some_and(|tool| tool.cmd == TOOL)
}

/// Keep the dialog in step with the design: false once its text is gone (sketch finished, the
/// text deleted or undone). Other design changes leave it open; when the saved source itself
/// changed (undo, a script), fields the user has not touched follow it. While it waits for the
/// next text it lasts as long as the Text tool does: Esc ends both.
pub(crate) fn refresh(app: &SolveApp, k: &mut Tx) -> bool {
    if k.waiting {
        return app.session.active_sketch == Some(k.sketch) && placing(app);
    }
    let Some(current) = source(app, k.sketch, &k.link) else { return false };
    // What the live preview made is the dialog's own doing.
    if k.shown.as_ref() == Some(&current) {
        return true;
    }
    let (text, font, color, original, style, exprs) = current;
    if style != k.initial_style {
        if k.style == k.initial_style {
            k.style = style.clone();
        }
        k.initial_style = style;
    }
    if color != k.initial_color {
        if k.color == k.initial_color {
            k.color = color;
        }
        k.initial_color = color;
    }
    if original != k.original || exprs != k.exprs {
        let (scale, unit) = crate::prefs::unit_scale(&app.session.doc.units);
        let fresh = fields(&original, &exprs, unit, scale);
        for ((value, initial), new) in k.values.iter_mut().zip(k.initial.iter_mut()).zip(fresh) {
            if value == initial {
                *value = new.clone();
            }
            *initial = new;
        }
        k.original = original;
        k.exprs = exprs;
        k.unit = unit;
    }
    if text != k.initial_text {
        if k.text == k.initial_text {
            k.text = text.clone();
        }
        k.initial_text = text;
        k.initial_formula = formula_saved(app, k.sketch, &k.link);
    }
    if font != k.initial_font {
        if k.font == k.initial_font {
            k.font = font.clone();
        }
        k.initial_font = font;
    }
    true
}

/// What the rows under the font say of the characters it lacks: those that installed fonts have, with the fonts, then
/// those that none has. A font that has only some of them is named with those.
fn missing_characters_rows(missing: &MissingCharacters) -> Vec<String> {
    // A space shows as its code: by itself it would read as nothing.
    let shown = |ch: &char| if ch.is_whitespace() { format!("U+{:04X}", u32::from(*ch)) } else { ch.to_string() };
    let spaced = |characters: &[char]| characters.iter().map(shown).collect::<Vec<_>>().join(" ");
    let listed = |characters: &[char], more: bool| spaced(characters) + if more { " …" } else { "" };
    let Some(fonts) = &missing.fonts else {
        let characters = listed(&missing.characters, missing.more);
        return vec![tr!("sketch_text.missing_characters", characters = characters.as_str())];
    };
    let (found, nowhere): (Vec<char>, Vec<char>) = missing.characters.iter().copied().partition(|ch| fonts.iter().any(|(_, has)| has.contains(ch)));
    let mut rows = Vec::new();
    if !found.is_empty() {
        let named = |(name, has): &(String, Vec<char>)| if has.len() == found.len() { name.clone() } else { format!("{name} ({})", spaced(has)) };
        let (characters, fonts) = (listed(&found, missing.more), fonts.iter().map(named).collect::<Vec<_>>().join(", "));
        rows.push(tr!("sketch_text.missing_characters_fonts", characters = characters.as_str(), fonts = fonts.as_str()));
    }
    if !nowhere.is_empty() {
        let characters = listed(&nowhere, missing.more && found.is_empty());
        rows.push(tr!("sketch_text.missing_characters_no_font", characters = characters.as_str()));
    }
    rows
}

/// The expression that builds the words, when the text is one: `=` starts it. An untouched text keeps what it was, so
/// a typed text that happens to start with `=` stays typed.
fn words_expression(k: &Tx) -> Option<&str> {
    let untouched = k.text == k.initial_text;
    k.text.trim_start().strip_prefix(FORMULA).filter(|_| !untouched || k.initial_formula)
}

/// The dialog's rows; true when Enter was pressed in a value field or in the text (Shift+Enter
/// starts a new line there). `inputs` and `active`: the dialog's Path input.
pub(crate) fn rows(host: &mut impl ToolBody, k: &mut Tx, doc: &Document, inputs: &mut [SelInput], active: &mut usize) -> bool {
    const VERTICAL: [TextVerticalAlign; 4] =
        [TextVerticalAlign::Baseline, TextVerticalAlign::Top, TextVerticalAlign::Middle, TextVerticalAlign::Bottom];
    const HORIZONTAL: [TextAlign; 3] = [TextAlign::Left, TextAlign::Center, TextAlign::Right];
    let mut horizontal = HORIZONTAL.iter().position(|v| *v == k.style.align).unwrap_or(0);
    let mut vertical = VERTICAL.iter().position(|v| *v == k.style.vertical_align).unwrap_or(0);
    let horizontal_names = ["sketch_text.align_left", "sketch_text.align_center", "sketch_text.align_right"].map(solidcraft_ui_text::tr_by_id);
    let vertical_names = ["sketch_text.valign_baseline", "sketch_text.valign_top", "sketch_text.valign_middle", "sketch_text.valign_bottom"]
        .map(solidcraft_ui_text::tr_by_id);

    let builtin = tr!("sketch_text.builtin_font", family = solidcraft_engine::sketch::DEFAULT_FONT_FAMILY);
    let current = if k.font.trim().is_empty() { &builtin } else { &k.font };
    let families = host.font_families();
    let mut fonts = vec![("", builtin.as_str(), Some("dialog:Font built-in"))];
    // Keep the parameter distinct from an installed family of the same name.
    let parameters: Vec<_> = doc.text_params.iter().map(|p| format!("{FORMULA}{}", p.name)).collect();
    fonts.extend(parameters.iter().map(|name| (name.as_str(), name.as_str(), Some(name.as_str()))));
    if let Some(list) = &families {
        fonts.extend(list.iter().map(|name| (name.as_str(), name.as_str(), None)));
    }
    let custom = (is_font_file(&k.font_filter) && Document::font_parameter(&k.font_filter).is_none())
        .then(|| tr!("sketch_text.use_font_file", path = k.font_filter.trim()));
    let mut chosen_font = None;
    let parameter = Document::font_parameter(&k.font);
    let resolved = parameter.and_then(|name| doc.text_font(name, &doc.param_values().0).ok());
    let family = if parameter.is_some() { resolved.as_deref() } else { Some(k.font.trim()) };
    let mut automatic = k.color.is_none();
    let mut rgb = k.color.unwrap_or_else(|| {
        let ink = crate::brush_3d::ink_color(None);
        [ink.r(), ink.g(), ink.b()]
    });
    let mut color_activated = false;

    // The font the words are drawn in. A parameter whose font can't be read has none to ask about.
    let font = family.filter(|_| words_expression(k).is_none()).map(|name| (!name.is_empty()).then_some(name));
    let missing = font.and_then(|font| solidcraft_engine::sketch::sketch_text_missing_characters(font, &k.text, k.style.bold, k.style.italic));
    if missing.as_ref().is_some_and(|missing| missing.fonts.is_none()) {
        host.request_frame_after(std::time::Duration::from_millis(100));
    }
    let missing_rows = missing.as_ref().map(missing_characters_rows).unwrap_or_default();
    let font_note = font.and_then(|font| solidcraft_engine::sketch::sketch_text_font_note(font, &k.text, k.style.bold, k.style.italic));
    let font_status = font_note.as_ref().and_then(|note| {
        if !note.missing_scripts.is_empty() {
            let scripts = note.missing_scripts.join(", ");
            Some(("font_missing_script", tr!("sketch_text.missing_script_font", scripts = scripts.as_str())))
        } else if !note.fallback_families.is_empty() {
            let families = note.fallback_families.join(", ");
            Some(("font_fallback", tr!("sketch_text.fallback_font", families = families.as_str())))
        } else {
            None
        }
    });

    let mut fields = vec![
        Field::control(
            "content",
            Control::Multiline {
                label: "Text",
                value: &mut k.text,
                focus_all: &mut k.focus,
                help: tr!("sketch_text.formula"),
                keyboard_hint: tr!("sketch_text.new_line_hint"),
                handle: "dialog:Text",
            },
        ),
        Field::control(
            "font",
            Control::Search {
                id: "sketch_text_font",
                label: "Font",
                current,
                filter: &mut k.font_filter,
                options: fonts,
                custom: custom.as_deref(),
                pending: families.is_none().then(|| tr!("sketch_text.loading_fonts")),
                font_preview: Some(solidcraft_ui_intent::form::FontPreview::Sketch),
                chosen: &mut chosen_font,
            },
        ),
    ];
    if let Some(name) = &resolved {
        fields.push(Field::status("font_family", name));
    }
    if let Some((id, text)) = &font_status {
        fields.push(Field::status(id, text));
    }
    for (id, text) in ["font_missing_characters", "font_missing_characters_more"].into_iter().zip(&missing_rows) {
        fields.push(Field::status(id, text));
    }
    fields.extend([
        Field::control(
            "style",
            Control::Emphasis {
                label: "Style",
                bold: &mut k.style.bold,
                italic: &mut k.style.italic,
                names: [tr!("sketch_text.bold"), tr!("sketch_text.italic")],
            },
        ),
        Field::control(
            "horizontal",
            Control::TextAlignment {
                label: "Alignment",
                vertical: false,
                selected: &mut horizontal,
                names: &horizontal_names,
                targets: &["dialog:Align left", "dialog:Align center", "dialog:Align right"],
            },
        ),
        Field::control(
            "vertical",
            Control::TextAlignment {
                label: "Vertical",
                vertical: true,
                selected: &mut vertical,
                names: &vertical_names,
                targets: &["dialog:Vertical baseline", "dialog:Vertical top", "dialog:Vertical middle", "dialog:Vertical bottom"],
            },
        ),
    ]);
    fields.push(Field::accessory(
        "color",
        Accessory::ColorWheelToggle {
            label: "Color",
            caption: "Automatic",
            rgb: &mut rgb,
            automatic: &mut automatic,
            activated: &mut color_activated,
        },
    ));

    let on_path = k.style.path.is_some();
    let (xy, rest) = k.values.split_at_mut(2);
    if let [x, y] = xy {
        let field = Field::control("position", Control::Pair { label: "Position", values: [x, y], axes: ["X", "Y"], names: None });
        fields.push(if on_path { field.enabled(false).with_help(tr!("sketch_text.on_path")) } else { field });
    }
    for (index, ((id, label), value)) in
        ["height", "angle", "letter_spacing", "line_spacing", "width"].into_iter().zip(&LABELS[2..]).zip(rest).enumerate()
    {
        let field = Field::expr(id, label, value, "");
        fields.push(match index + 2 {
            ANGLE | WIDTH if on_path => field.enabled(false).with_help(tr!("sketch_text.on_path")),
            WIDTH => field.with_help(tr!("sketch_text.width_hint")),
            _ => field,
        });
    }
    let picked_text = if on_path { tr!("dialog.selected_count", count = "1") } else { tr!("dialog.select").into() };
    let (mut pick, mut clear) = (false, false);
    fields.push(Field::control(
        "path",
        Control::Pick {
            label: "Path",
            text: &picked_text,
            active: k.picking,
            filled: on_path,
            tip: tr!("sketch_text.path_hint"),
            clear_tip: "sketch_text.path_clear",
            handles: ["dialog:Path", "dialog:Path clear"],
            pick: &mut pick,
            clear: &mut clear,
        },
    ));
    if on_path {
        fields.push(Field::section("path_options", "Options", true, vec![Field::toggle("reverse", "Reverse", &mut k.style.reverse)]));
    }
    let enter = render(host, fields);
    k.color = if automatic { None } else { Some(rgb) };
    if let Some(font) = chosen_font {
        k.font = font;
        k.font_filter.clear();
    }
    k.style.align = HORIZONTAL.get(horizontal).copied().unwrap_or(TextAlign::Left);
    k.style.vertical_align = VERTICAL.get(vertical).copied().unwrap_or_default();
    if clear {
        for input in inputs {
            input.items.clear();
        }
        k.style.path = None;
        k.picking = false;
    } else if pick {
        k.picking = true;
        *active = 0;
    }
    enter
}

/// Installed font families and each family's preferred upright regular face on disk.
struct InstalledFontIndex {
    names: Arc<Vec<String>>,
    #[cfg(not(target_arch = "wasm32"))]
    faces: std::collections::HashMap<String, solidcraft_engine::sketch::InstalledFamily>,
}

static INSTALLED_FONT_INDEX: OnceLock<InstalledFontIndex> = OnceLock::new();

fn start_family_scan(ctx: &egui::Context) {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if INSTALLED_FONT_INDEX.get().is_some() {
        return;
    }
    if !STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            let ctx = ctx.clone();
            let spawned = std::thread::Builder::new().name("font list".into()).spawn(move || {
                let entries = solidcraft_engine::sketch::installed_family_faces();
                let names = entries.iter().map(|entry| entry.name.clone()).collect();
                let faces = entries.into_iter().map(|entry| (entry.name.clone(), entry)).collect();
                let _ = INSTALLED_FONT_INDEX.set(InstalledFontIndex { names: Arc::new(names), faces });
                ctx.request_repaint();
            });
            if spawned.is_err() {
                let _ = INSTALLED_FONT_INDEX.set(InstalledFontIndex { names: Arc::new(Vec::new()), faces: std::collections::HashMap::new() });
            }
        }
        #[cfg(target_arch = "wasm32")]
        let _ = INSTALLED_FONT_INDEX.set(InstalledFontIndex { names: Arc::new(Vec::new()) });
    }
}

/// The installed font families, listed once in the background (none on the web).
pub(crate) fn families(ctx: &egui::Context) -> Option<Arc<Vec<String>>> {
    if let Some(index) = INSTALLED_FONT_INDEX.get() {
        return Some(index.names.clone());
    }
    start_family_scan(ctx);
    ctx.request_repaint_after(std::time::Duration::from_millis(100));
    INSTALLED_FONT_INDEX.get().map(|index| index.names.clone())
}

/// O(1) lookup of an installed family and its preferred upright regular face, captured during
/// [`families`]'s single background scan.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn installed_family(name: &str) -> Option<&'static solidcraft_engine::sketch::InstalledFamily> {
    INSTALLED_FONT_INDEX.get()?.faces.get(name)
}

/// How the font lists show `family`: by the font's own name in the app's language when it has one
/// (`SimSun` is 宋体 in Chinese). Anything that isn't an installed family is shown as it is, and
/// designs and settings always keep the name given here, so they read the same everywhere.
pub(crate) fn shown_family(family: &str) -> &str {
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(installed) = installed_family(family) {
        return installed.name_in(solidcraft_ui_text::language());
    }
    family
}

/// Does the font search name a font file rather than filter the list?
fn is_font_file(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    lower.contains(['/', '\\']) || [".ttf", ".otf", ".ttc", ".otc"].iter().any(|e| lower.ends_with(e))
}

/// The command OK runs. Fields take expressions with units and parameters; a bare number is
/// in the design's units (lengths) or degrees (angle).
pub(crate) fn commands(app: &SolveApp, k: &Tx) -> Result<Vec<(String, Value)>, String> {
    Ok(vec![("sketch.edit_text".into(), edit_params(app, k)?)])
}

/// `sketch.edit_text`'s parameters for the fields as they are. Each field goes as a number, or as
/// its expression when this names parameters (the text then follows them): an untouched field
/// that holds one keeps it.
fn edit_params(app: &SolveApp, k: &Tx) -> Result<Value, String> {
    let doc = &app.session.doc;
    let mut sent: [Value; FIELDS] = std::array::from_fn(|_| Value::Null);
    for (i, out) in sent.iter_mut().enumerate() {
        let (Some(value), Some(initial), Some(original), Some(kind), Some(label)) =
            (k.values.get(i), k.initial.get(i), k.original.get(i), KINDS.get(i), LABELS.get(i))
        else {
            return Err("missing value".into());
        };
        let given = k.exprs.get(i).and_then(Option::as_ref).filter(|_| value == initial);
        let number = if value == initial {
            *original
        } else {
            let typed = crate::length_input::expression(doc, value, *kind);
            let v = doc.eval(&typed, *kind).map_err(|e| format!("{label}: {e}"))?;
            if !v.is_finite() {
                return Err(format!("{label}: not a finite number"));
            }
            v
        };
        // A field that names parameters, or names its value (`h = 10`, #4071), goes as typed.
        let names_parameters =
            !solidcraft_engine::doc::expr::references(value).is_empty() || solidcraft_engine::doc::expr::definition(value).is_some();
        *out = match given {
            Some(e) => json!(e),
            None if value != initial && names_parameters => json!(value.trim()),
            None => json!(if i == ANGLE { number.to_degrees() } else { number }),
        };
    }
    let [sent_x, sent_y, sent_height, sent_angle, letter_spacing, line_spacing, width] = sent;
    let align = match k.style.align {
        TextAlign::Left => "left",
        TextAlign::Center => "center",
        TextAlign::Right => "right",
    };
    let vertical_align = match k.style.vertical_align {
        TextVerticalAlign::Baseline => "baseline",
        TextVerticalAlign::Top => "top",
        TextVerticalAlign::Middle => "middle",
        TextVerticalAlign::Bottom => "bottom",
    };
    let mut params = json!({
        "link": k.link, "at": [sent_x, sent_y], "height": sent_height,
        "bold": k.style.bold, "italic": k.style.italic, "align": align,
        "vertical_align": vertical_align,
        "letter_spacing": letter_spacing, "line_spacing": line_spacing, "width": width,
        "path": k.style.path.clone().unwrap_or_default(), "reverse": k.style.reverse,
    });
    match words_expression(k) {
        Some(e) => params["text_expression"] = json!(e.trim()),
        None => params["text"] = json!(k.text),
    }
    // Omitting an unchanged angle keeps its exact saved radians (or its expression).
    if k.values.get(ANGLE) != k.initial.get(ANGLE) {
        params["angle"] = sent_angle;
    }
    // Each live edit replaces the previous one, even when returning to the original selection.
    params["font"] = json!(k.font.trim());

    // Compare with the current design colour, which may have changed during live preview.
    let current_color = source(app, k.sketch, &k.link).map(|current| current.2).ok_or_else(|| "text source no longer exists".to_string())?;

    if k.color != current_color {
        params["color"] = match k.color {
            Some(rgb) => json!(rgb),
            None => Value::Null,
        };
    }
    Ok(params)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    fn setup() -> (Harness, String, String) {
        let (mut h, link, curve) = crate::test_support::selected_text("I", [0, 0]);
        h.frames(3);
        (h, link, curve)
    }

    fn tx(app: &SolveApp) -> &Tx {
        match app.dialog.as_ref().map(|d| &d.kind) {
            Some(Kind::Text(k)) => k,
            _ => panic!("Edit Text is not open"),
        }
    }

    fn set_text_color(app: &mut SolveApp, color: Option<[u8; 3]>) {
        match app.dialog.as_mut().map(|d| &mut d.kind) {
            Some(Kind::Text(k)) => k.color = color,
            _ => panic!("Edit Text is not open"),
        }
    }

    #[test]
    fn text_color_can_return_to_automatic_after_preview() {
        let (mut h, link, _) = setup();
        h.app.start("sketch.edit_text");
        h.frames(3);

        // Select red and generate the edit parameters.
        set_text_color(&mut h.app, Some([255, 0, 0]));
        let params = edit_params(&h.app, tx(&h.app)).unwrap();
        assert_eq!(params["color"], json!([255, 0, 0]));

        // Apply the change to the document, simulating a live preview.
        h.app.run("sketch.edit_text", params).unwrap();

        // Select Automatic again.
        set_text_color(&mut h.app, None);
        let params = edit_params(&h.app, tx(&h.app)).unwrap();

        // The command must explicitly clear the custom colour.
        assert_eq!(params["color"], Value::Null);

        // Apply the change and verify the document.
        h.app.run("sketch.edit_text", params).unwrap();

        let sid = h.app.session.active_sketch.unwrap();
        assert_eq!(source(&h.app, sid, &link).unwrap().2, None);
    }

    #[test]
    fn text_color_can_return_to_previous_custom_color_after_preview() {
        let (mut h, link, _) = setup();

        // Start with red as the document's initial color.
        h.app.session.execute("sketch.edit_text", &json!({"link": link, "color": [255, 0, 0]})).unwrap();

        h.app.start("sketch.edit_text");
        h.frames(3);

        // Select blue.
        set_text_color(&mut h.app, Some([0, 0, 255]));
        let params = edit_params(&h.app, tx(&h.app)).unwrap();
        assert_eq!(params["color"], json!([0, 0, 255]));

        // Apply blue to the document, simulating a live preview.
        h.app.session.execute("sketch.edit_text", &params).unwrap();

        // Select the original red again.
        set_text_color(&mut h.app, Some([255, 0, 0]));
        let params = edit_params(&h.app, tx(&h.app)).unwrap();

        // Red must be sent explicitly, not omitted.
        assert_eq!(params["color"], json!([255, 0, 0]));
    }

    #[test]
    fn letter_interior_context_menu_opens_and_highlights_the_whole_text() {
        let (mut h, link, _) = setup();
        h.app.run("sketch.edit_text", json!({"link":link,"text":"II"})).unwrap();
        h.app.session.selection.clear();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 25.0;
        h.frames(3);
        let sid = h.app.session.active_sketch.unwrap();
        let at = h.app.session.world_state().unwrap().sketch(sid).unwrap().profiles[0].centroid;
        let [x, y] = h.at(&json!({"sketch":[at.x,at.y]})).unwrap();
        h.call("ui.menu", json!({"x":x,"y":y}));
        h.frames(3);
        assert!(matches!(h.app.session.selection.as_slice(), [Sel::Profile { .. }]));
        let item = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport)
            .into_iter()
            .find(|item| item.id == "sketch.edit_text")
            .unwrap();
        crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
        h.frames(3);
        assert_eq!(tx(&h.app).link, link);
        let sk = h.app.session.doc.sketch(sid).unwrap();
        for curve in sk.curves.iter().filter(|curve| curve.link.as_deref() == Some(&link)) {
            assert!(h.app.highlighted().contains(&Sel::SketchCurve { id: curve.id.clone(), sketch: None }));
        }
        h.step(&json!({"widget":"Cancel"})).unwrap();
        assert!(highlighted(&h.app).is_empty());
    }

    /// Explode Text (#1842): the text's outlines stay where they are as ordinary sketch curves,
    /// the text itself goes, and one undo brings it back.
    #[test]
    fn explode_text_leaves_its_outlines_as_normal_curves() {
        let (mut h, link, _) = setup();
        h.app.run("sketch.edit_text", json!({"link":link,"text":"TO"})).unwrap();
        let sid = h.app.session.active_sketch.unwrap();
        let outline = |h: &Harness| {
            let sk = h.app.session.doc.sketch(sid).unwrap();
            let mut ids: Vec<(String, Option<String>)> = sk.curves.iter().map(|c| (c.id.clone(), c.link.clone())).collect();
            ids.sort();
            ids
        };
        let before = outline(&h);
        assert!(before.len() > 4 && before.iter().all(|(_, l)| l.as_deref() == Some(link.as_str())));
        let profiles = h.app.session.world_state().unwrap().sketch(sid).unwrap().profiles.len();
        h.app.session.selection = vec![Sel::SketchCurve { id: before[0].0.clone(), sketch: None }];
        let undo = h.app.session.undo.len();
        let item = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport)
            .into_iter()
            .find(|item| item.label == "Explode Text")
            .expect("Explode Text is offered for a selected text");
        assert!(item.enabled);
        crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
        h.frames(2);
        let after = outline(&h);
        assert_eq!(after.iter().map(|c| &c.0).collect::<Vec<_>>(), before.iter().map(|c| &c.0).collect::<Vec<_>>(), "every outline stays");
        assert!(after.iter().all(|(_, l)| l.is_none()), "no outline belongs to the text");
        let sk = h.app.session.doc.sketch(sid).unwrap();
        assert!(sk.link(&link).is_none(), "the text is gone");
        assert_eq!(h.app.session.world_state().unwrap().sketch(sid).unwrap().profiles.len(), profiles, "the letters still make the same profiles");
        assert_eq!(h.app.session.undo.len(), undo + 1);
        // No longer text: nothing to edit or explode.
        assert!(selected_entity(&h.app).is_none());
        assert!(!crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport).iter().any(|item| item.label == "Explode Text"));
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(outline(&h), before, "undo brings the text back");
    }

    #[test]
    fn edit_text_tool_accepts_a_letter_interior_without_preselection() {
        let (mut h, link, _) = setup();
        h.app.session.selection.clear();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 25.0;
        h.frames(3);
        let sid = h.app.session.active_sketch.unwrap();
        let at = h.app.session.world_state().unwrap().sketch(sid).unwrap().profiles[0].centroid;
        h.step(&json!({"start":"sketch.edit_text"})).unwrap();
        h.step(&json!({"click":{"sketch":[at.x,at.y]}})).unwrap();
        assert_eq!(tx(&h.app).link, link);
    }

    #[test]
    fn text_profile_resolution_checks_holes_and_rejects_mixed_sources() {
        let (mut h, link, _) = setup();
        h.app.run("sketch.edit_text", json!({"link":link,"text":"O"})).unwrap();
        let sid = h.app.session.active_sketch.unwrap();
        let state = h.app.session.world_state().unwrap();
        let profile = state.sketch(sid).unwrap().profiles.iter().position(|p| !p.hole_curves.is_empty()).unwrap();
        let selection = Sel::Profile { sketch: sid, index: profile };
        assert!(entity_for_selection(&h.app, &selection).is_some());
        h.app.run("sketch.text", json!({"text":"I","at":[20,0],"height":10})).unwrap();
        let profiles = h.app.session.world_state().unwrap().sketch(sid).unwrap().profiles.len();
        h.app.session.selection = (0..profiles).map(|index| Sel::Profile { sketch: sid, index }).collect();
        assert!(selected_entity(&h.app).is_none());
        assert!(entity_for_selection(&h.app, &Sel::Profile { sketch: sid + 1, index: 0 }).is_none());
    }

    #[test]
    fn profile_cut_by_ordinary_geometry_does_not_identify_text() {
        let (mut h, _, _) = setup();
        h.app.run("sketch.line", json!({"points":[[-10,3],[10,3]]})).unwrap();
        let sid = h.app.session.active_sketch.unwrap();
        let count = h.app.session.world_state().unwrap().sketch(sid).unwrap().profiles.len();
        assert!(count >= 2);
        for index in 0..count {
            assert!(entity_for_selection(&h.app, &Sel::Profile { sketch: sid, index }).is_none());
        }
    }

    fn ok(h: &mut Harness) {
        h.step(&json!({"click":{"handle":"dialog:OK"}})).unwrap();
        h.frames(2);
    }

    fn replace(h: &mut Harness, handle: &str, value: &str) {
        h.step(&json!({"click":{"handle":handle}})).unwrap();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":value})).unwrap();
    }

    #[test]
    fn selected_text_menu_edits_source_position_and_size_with_one_undo_and_reopen() {
        let (mut h, link, _) = setup();
        let before = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        let item = crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport)
            .into_iter()
            .find(|item| item.id == "sketch.edit_text")
            .unwrap();
        crate::context_menu::run_item(&mut h.app, &item, egui::Pos2::ZERO);
        h.frames(3);
        assert!(editing(&h.app));
        for (field, value) in [("dialog:Text", "O"), ("dialog:X", "25"), ("dialog:Y", "12"), ("dialog:Height", "20"), ("dialog:Angle", "90")] {
            replace(&mut h, field, value);
        }
        // The canvas already shows the edit, as one undo step.
        let sid = h.app.session.active_sketch.unwrap();
        let shown = |h: &Harness| h.app.session.doc.sketch(sid).unwrap().link(&link).unwrap().source.clone();
        assert!(matches!(shown(&h), LinkSource::Text { text, height, .. } if text == "O" && (height - 20.0).abs() < 1e-12));
        assert_eq!(h.app.session.undo.len(), undo + 1);
        ok(&mut h);
        assert!(!editing(&h.app));
        assert_eq!(h.app.session.undo.len(), undo + 1);
        let sid = h.app.session.active_sketch.unwrap();
        let sk = h.app.session.doc.sketch(sid).unwrap();
        let expected = LinkSource::Text {
            text: "O".into(),
            at: cad_values::Vec2::new(25.0, 12.0),
            height: 20.0,
            angle: std::f64::consts::FRAC_PI_2,
            font: None,
            color: None,
            style: TextStyle::default(),
            exprs: Default::default(),
        };
        assert_eq!(sk.link(&link).unwrap().source, expected);
        assert!(!h.app.session.world_state().unwrap().sketch(sid).unwrap().profiles.is_empty());
        let changed = h.app.session.doc.to_json();
        let reopened = solidcraft_engine::Session::new(solidcraft_engine::doc::Document::from_json(&changed).unwrap());
        assert_eq!(reopened.doc.sketch(sid).unwrap().link(&link).unwrap().source, expected);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), before);
        h.app.run("edit.redo", json!({})).unwrap();
        assert_eq!(h.app.session.doc.to_json(), changed);
    }

    #[test]
    fn text_editor_converts_document_units_and_preserves_untouched_source_values() {
        let (mut h, link, _) = setup();
        h.app.run("document.units", json!({"units":"in"})).unwrap();
        h.app.run("sketch.edit_text", json!({"link":link,"at":[3.123456789,7.987654321],"height":9.123456789,"angle":17.123456789})).unwrap();
        let sid = h.app.session.active_sketch.unwrap();
        let original = h.app.session.doc.sketch(sid).unwrap().link(&link).unwrap().source.clone();
        h.app.start("sketch.edit_text");
        h.frames(3);
        assert_eq!(tx(&h.app).unit, "in");
        replace(&mut h, "dialog:Text", "O");
        ok(&mut h);
        let LinkSource::Text { at, height, angle, .. } = original else { panic!("text source") };
        assert_eq!(
            h.app.session.doc.sketch(sid).unwrap().link(&link).unwrap().source,
            LinkSource::Text { text: "O".into(), at, height, angle, font: None, color: None, style: TextStyle::default(), exprs: Default::default() }
        );
        h.app.session.selection = vec![Sel::SketchCurve { id: h.app.session.doc.sketch(sid).unwrap().curves[0].id.clone(), sketch: None }];
        h.app.start("sketch.edit_text");
        h.frames(3);
        let undo = h.app.session.undo.len();
        replace(&mut h, "dialog:X", "1.2345");
        replace(&mut h, "dialog:Height", "0.25");
        ok(&mut h);
        let LinkSource::Text { at: updated, height: size, angle: rotation, .. } = h.app.session.doc.sketch(sid).unwrap().link(&link).unwrap().source
        else {
            panic!("text source")
        };
        assert!((updated.x - 31.3563).abs() < 1e-12);
        assert_eq!(updated.y, at.y);
        assert!((size - 6.35).abs() < 1e-12);
        assert_eq!(rotation, angle);
        assert_eq!(h.app.session.undo.len(), undo + 1);
    }

    #[test]
    fn the_font_row_sets_keeps_and_clears_the_font_of_a_text() {
        // The repository's second font, BIZ UDPGothic: its "I" is 17.6385 mm² at a capital height of 10 mm, the built-in
        // font's 13.5557 mm².
        let font = concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/biz-udp-gothic/BIZUDPGothic-Regular.ttf");
        let (mut h, link, _) = setup();
        // The dialog closes with the selection; the text's first outline is selected again to open it.
        let reopen = |h: &mut Harness| {
            let sid = h.app.session.active_sketch.unwrap();
            let id = h.app.session.doc.sketch(sid).unwrap().curves[0].id.clone();
            h.app.session.selection = vec![Sel::SketchCurve { id, sketch: None }];
            h.app.start("sketch.edit_text");
            h.frames(3);
        };
        let area = |h: &Harness| -> f64 {
            let sid = h.app.session.active_sketch.unwrap();
            h.app.session.world_state().unwrap().sketch(sid).unwrap().profiles.iter().map(|p| p.area).sum()
        };
        assert!((area(&h) - 13.5557).abs() < 2e-3);
        h.app.start("sketch.edit_text");
        h.frames(3);
        assert_eq!(tx(&h.app).font, "");
        // A font file is typed in the list's search box and chosen from it.
        let choose_file = |h: &mut Harness, path: &str| {
            h.step(&json!({"click":{"handle":"dialog:Font"}})).unwrap();
            h.frames(2);
            h.step(&json!({"click":{"handle":"dialog:Font search"}})).unwrap();
            h.step(&json!({"text":path})).unwrap();
            h.frames(2);
            h.step(&json!({"click":{"handle":"dialog:Font file"}})).unwrap();
            h.frames(3);
        };
        // A font that is not there shows nothing new, reports the reason before OK, and keeps the design
        // as it was.
        let before = (h.app.session.doc.to_json(), h.app.session.undo.len());
        let missing = concat!(env!("CARGO_MANIFEST_DIR"), "/no-such-font-12345.ttf");
        choose_file(&mut h, missing);
        assert_eq!(tx(&h.app).font, missing);
        assert!(h.app.dialog.as_ref().unwrap().error.as_ref().is_some_and(|error| error.contains("font file")));
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), before);
        ok(&mut h);
        assert!(editing(&h.app));
        assert!(h.app.dialog.as_ref().unwrap().error.as_ref().is_some_and(|e| e.contains("font file")), "{:?}", h.app.dialog.as_ref().unwrap().error);
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), before);
        // A font file: other outlines on the canvas at once, one undo step, and the dialog shows the font when it is
        // opened again.
        choose_file(&mut h, font);
        assert!(h.app.dialog.as_ref().unwrap().error.is_none(), "a valid font clears the preview error");
        assert!((area(&h) - 17.6385).abs() < 2e-3, "the canvas follows the font");
        ok(&mut h);
        assert!(!editing(&h.app));
        assert_eq!(h.app.session.undo.len(), before.1 + 1);
        let sid = h.app.session.active_sketch.unwrap();
        let font_of = |h: &Harness| match &h.app.session.doc.sketch(sid).unwrap().link(&link).unwrap().source {
            LinkSource::Text { font, .. } => font.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(font_of(&h).as_deref(), Some(font));
        assert!((area(&h) - 17.6385).abs() < 2e-3);
        reopen(&mut h);
        assert_eq!(tx(&h.app).font, font);
        // Changing only the text keeps the font: two I's of it.
        replace(&mut h, "dialog:Text", "II");
        ok(&mut h);
        assert_eq!(font_of(&h).as_deref(), Some(font));
        assert!((area(&h) - 2.0 * 17.6385).abs() < 2e-3);
        // The built-in font, first in the list: two I's of it.
        reopen(&mut h);
        h.step(&json!({"click":{"handle":"dialog:Font"}})).unwrap();
        h.frames(2);
        h.step(&json!({"click":{"handle":"dialog:Font built-in"}})).unwrap();
        h.frames(2);
        assert_eq!(tx(&h.app).font, "");
        ok(&mut h);
        assert_eq!(font_of(&h), None);
        assert!((area(&h) - 2.0 * 13.5557).abs() < 2e-3);
    }

    #[test]
    fn invalid_text_values_and_cancel_leave_document_and_history_unchanged() {
        let (mut h, _, _) = setup();
        let before = (h.app.session.doc.to_json(), h.app.session.undo.len());
        h.app.start("sketch.edit_text");
        h.frames(3);
        for value in ["NaN", "inf", "-5", "0"] {
            replace(&mut h, "dialog:Height", value);
            ok(&mut h);
            assert!(h.app.dialog.as_ref().unwrap().error.is_some());
            assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), before);
        }
        h.step(&json!({"widget":"Cancel"})).unwrap();
        assert!(!editing(&h.app));
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), before);
    }

    #[test]
    fn text_editor_rejects_mixed_sources_and_leaves_with_document_or_command() {
        let (mut h, _, curve) = setup();
        let other = h.app.run("sketch.text", json!({"text":"O","at":[30,0],"height":10})).unwrap();
        h.app.session.selection.push(Sel::SketchCurve { id: other["curves"][0].as_str().unwrap().into(), sketch: None });
        assert!(selected_entity(&h.app).is_none());
        assert!(!crate::context_menu::items(&h.app, &crate::context_menu::Target::Viewport).iter().any(|item| item.id == "sketch.edit_text"));
        h.app.session.selection = vec![Sel::SketchCurve { id: curve.clone(), sketch: None }];
        h.app.start("sketch.edit_text");
        assert!(editing(&h.app));
        h.app.start("sketch.line");
        assert!(!editing(&h.app));
        h.app.session.selection = vec![Sel::SketchCurve { id: curve, sketch: None }];
        h.app.start("sketch.edit_text");
        assert!(editing(&h.app));
        crate::documents::open_tab(&mut h.app, solidcraft_engine::Session::default()).unwrap();
        assert!(!editing(&h.app));
    }

    #[test]
    fn edit_text_without_preselection_picks_a_real_outline() {
        let (mut h, link, _) = setup();
        h.app.session.selection.clear();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 40.0;
        h.frames(3);
        let sid = h.app.session.active_sketch.unwrap();
        let polyline = h.app.session.doc.sketch(sid).unwrap().polyline(0);
        let midpoint = (polyline[0] + polyline[1]) * 0.5;
        h.step(&json!({"start":"sketch.edit_text"})).unwrap();
        assert!(h.app.tool.is_some());
        h.step(&json!({"click":{"sketch":[midpoint.x,midpoint.y]}})).unwrap();
        assert_eq!(tx(&h.app).link, link);
        assert!(h.app.tool.is_none());
        h.step(&json!({"widget":"Cancel"})).unwrap();
    }

    #[test]
    fn issue_report_preserves_text_edit_and_owns_keyboard_input() {
        let (mut h, _, _) = setup();
        h.app.start("sketch.edit_text");
        h.frames(3);
        replace(&mut h, "dialog:Text", "Pending text");
        let before = (h.app.session.doc.to_json(), h.app.session.undo.len());
        h.app.help.menu = true;
        h.frames(2);
        h.step(&json!({"click":{"handle":"menu:report"}})).unwrap();
        h.frames(3);
        let token = h.app.shots.token;
        crate::issue_report::receive(&mut h.app, token, std::sync::Arc::new(egui::ColorImage::new([2, 2], vec![egui::Color32::GREEN; 4])));
        h.frames(3);
        let focus = egui::Id::unique("issue_report_title");
        h.ctx.memory_mut(|memory| memory.request_focus(focus));
        h.frames(2);
        assert_eq!(h.ctx.memory(|memory| memory.focused()), Some(focus));
        h.step(&json!({"text":"report-only-marker"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        assert_eq!(tx(&h.app).text, "Pending text");
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len()), before);
        h.step(&json!({"widget":"Close draft"})).unwrap();
        ok(&mut h);
        assert!(!editing(&h.app));
        // The pending text was already on the canvas, in the dialog's one undo step.
        assert_eq!(h.app.session.undo.len(), before.1);
        let sid = h.app.session.active_sketch.unwrap();
        let sk = h.app.session.doc.sketch(sid).unwrap();
        assert!(sk.links.iter().any(|l| matches!(&l.source, LinkSource::Text { text, .. } if text == "Pending text")));
    }

    /// Selects the text `link` again (an edit makes its outlines anew).
    fn select_text(h: &mut Harness, link: &str) {
        let sid = h.app.session.active_sketch.unwrap();
        let sk = h.app.session.doc.sketch(sid).unwrap();
        let id = sk.curves[sk.link_curves(link)[0]].id.clone();
        h.app.session.selection = vec![Sel::SketchCurve { id, sketch: None }];
        h.frames(3);
    }

    fn exprs_of(h: &Harness, link: &str) -> solidcraft_engine::sketch::TextExprs {
        let sid = h.app.session.active_sketch.unwrap();
        let LinkSource::Text { exprs, .. } = h.app.session.doc.sketch(sid).unwrap().link(link).unwrap().source.clone() else { panic!("text source") };
        *exprs
    }

    #[test]
    fn a_field_that_names_parameters_stays_an_expression_and_is_shown_as_typed() {
        let (mut h, link, _) = setup();
        h.app.run("parameters.add", json!({"name":"tall","expression":"20 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name":"turn","expression":"90 deg"})).unwrap();
        h.app.start("sketch.edit_text");
        h.frames(3);
        replace(&mut h, "dialog:X", "tall + 5 mm");
        replace(&mut h, "dialog:Height", "tall / 2");
        replace(&mut h, "dialog:Angle", "turn");
        ok(&mut h);
        assert!(!editing(&h.app), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let sid = h.app.session.active_sketch.unwrap();
        let LinkSource::Text { at, height, angle, exprs, .. } = h.app.session.doc.sketch(sid).unwrap().link(&link).unwrap().source.clone() else {
            panic!("text source")
        };
        assert_eq!(
            (exprs.x.as_deref(), exprs.y.as_deref(), exprs.height.as_deref(), exprs.angle.as_deref()),
            (Some("tall + 5 mm"), None, Some("tall / 2"), Some("turn"))
        );
        assert!((at.x - 25.0).abs() < 1e-9 && (height - 10.0).abs() < 1e-9 && (angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);

        // Opened again, the fields show the expressions; a number typed in one of the others
        // leaves them alone.
        select_text(&mut h, &link);
        h.app.start("sketch.edit_text");
        h.frames(3);
        assert_eq!(tx(&h.app).values[0], "tall + 5 mm");
        assert_eq!((tx(&h.app).values[2].as_str(), tx(&h.app).values[3].as_str()), ("tall / 2", "turn"));
        replace(&mut h, "dialog:Y", "7");
        ok(&mut h);
        let exprs = exprs_of(&h, &link);
        assert_eq!(
            (exprs.x.as_deref(), exprs.y.as_deref(), exprs.height.as_deref(), exprs.angle.as_deref()),
            (Some("tall + 5 mm"), None, Some("tall / 2"), Some("turn"))
        );

        // A parameter changes while the saved numbers are not yet worked out again: OK on an
        // untouched dialog keeps the expressions, and the numbers follow the parameter.
        h.app.run("parameters.change", json!({"name":"tall","expression":"40 mm"})).unwrap();
        select_text(&mut h, &link);
        h.app.start("sketch.edit_text");
        h.frames(3);
        ok(&mut h);
        let LinkSource::Text { at, height, exprs, .. } = h.app.session.doc.sketch(sid).unwrap().link(&link).unwrap().source.clone() else {
            panic!("text source")
        };
        assert_eq!((exprs.x.as_deref(), exprs.height.as_deref()), (Some("tall + 5 mm"), Some("tall / 2")));
        assert!((at.x - 45.0).abs() < 1e-9 && (at.y - 7.0).abs() < 1e-9 && (height - 20.0).abs() < 1e-9, "{at:?} {height}");

        // A number typed over an expression replaces it.
        select_text(&mut h, &link);
        h.app.start("sketch.edit_text");
        h.frames(3);
        replace(&mut h, "dialog:Height", "6");
        ok(&mut h);
        let exprs = exprs_of(&h, &link);
        assert_eq!((exprs.height, exprs.x.as_deref()), (None, Some("tall + 5 mm")));
        // A name that is no parameter is an error in the dialog; nothing changes.
        select_text(&mut h, &link);
        h.app.start("sketch.edit_text");
        h.frames(3);
        replace(&mut h, "dialog:Height", "nope * 2");
        h.frames(2);
        ok(&mut h);
        assert!(editing(&h.app), "the dialog stays open on a field that cannot be used");
    }

    /// #21814: Letter Spacing and Line Spacing take parameters like Height: OK keeps the
    /// expressions, reopened the fields show them, and the spacing follows the parameters.
    #[test]
    fn spacing_fields_that_name_parameters_stay_expressions() {
        let (mut h, link, _) = setup();
        h.app.run("parameters.add", json!({"name":"gap","expression":"1 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name":"lines","expression":"1.5","unit":""})).unwrap();
        h.app.start("sketch.edit_text");
        h.frames(3);
        replace(&mut h, "dialog:Letter Spacing", "gap * 2");
        replace(&mut h, "dialog:Line Spacing", "lines");
        ok(&mut h);
        assert!(!editing(&h.app), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let exprs = exprs_of(&h, &link);
        assert_eq!((exprs.letter_spacing.as_deref(), exprs.line_spacing.as_deref()), (Some("gap * 2"), Some("lines")));
        let style = style_of(&h, &link);
        assert_eq!((style.letter_spacing, style.line_spacing), (2.0, 1.5));

        // Reopened, the fields show the expressions; an untouched OK keeps them, and the numbers
        // follow a changed parameter.
        h.app.run("parameters.change", json!({"name":"lines","expression":"2"})).unwrap();
        select_text(&mut h, &link);
        h.app.start("sketch.edit_text");
        h.frames(3);
        assert_eq!((tx(&h.app).values[4].as_str(), tx(&h.app).values[5].as_str()), ("gap * 2", "lines"));
        ok(&mut h);
        let exprs = exprs_of(&h, &link);
        assert_eq!((exprs.letter_spacing.as_deref(), exprs.line_spacing.as_deref()), (Some("gap * 2"), Some("lines")));
        assert_eq!(style_of(&h, &link).line_spacing, 2.0);

        // A number typed over an expression replaces it.
        select_text(&mut h, &link);
        h.app.start("sketch.edit_text");
        h.frames(3);
        replace(&mut h, "dialog:Line Spacing", "1.2");
        ok(&mut h);
        let exprs = exprs_of(&h, &link);
        assert_eq!((exprs.letter_spacing.as_deref(), exprs.line_spacing), (Some("gap * 2"), None));
        assert_eq!(style_of(&h, &link).line_spacing, 1.2);
    }

    fn words_of(h: &Harness, link: &str) -> String {
        let sid = h.app.session.active_sketch.unwrap();
        let LinkSource::Text { text, .. } = h.app.session.doc.sketch(sid).unwrap().link(link).unwrap().source.clone() else { panic!("text source") };
        text
    }

    /// #9281: a Text starting with `=` is the words' expression: OK keeps it; reopened, the field
    /// shows it with its `=` and an untouched OK keeps it; typed words replace it; a typed text
    /// that happens to start with `=` stays typed; the rebuilt design's words follow the parameter.
    #[test]
    fn a_text_starting_with_equals_builds_its_words_from_parameters() {
        let (mut h, link, _) = setup();
        let formula = |h: &mut Harness| {
            h.app.start("sketch.edit_text");
            h.frames(3);
            replace(h, "dialog:Text", "='W' + number(Width)");
            ok(h);
            assert!(!editing(&h.app), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
            assert_eq!(exprs_of(h, &link).text.as_deref(), Some("'W' + number(Width)"));
        };
        let reopen = |h: &mut Harness| {
            select_text(h, &link);
            h.app.start("sketch.edit_text");
            h.frames(3);
        };
        h.app.run("parameters.add", json!({"name":"Width","expression":"85 mm"})).unwrap();
        formula(&mut h);
        assert_eq!(words_of(&h, &link), "W85");

        reopen(&mut h);
        assert_eq!(tx(&h.app).text, "='W' + number(Width)");
        ok(&mut h);
        assert_eq!(exprs_of(&h, &link).text.as_deref(), Some("'W' + number(Width)"));

        reopen(&mut h);
        replace(&mut h, "dialog:Text", "Plain");
        ok(&mut h);
        assert_eq!((exprs_of(&h, &link).text, words_of(&h, &link).as_str()), (None, "Plain"));

        h.app.run("sketch.edit_text", json!({"link": link, "text": "=5"})).unwrap();
        reopen(&mut h);
        ok(&mut h);
        assert_eq!((exprs_of(&h, &link).text, words_of(&h, &link).as_str()), (None, "=5"));

        select_text(&mut h, &link);
        formula(&mut h);
        let sid = h.app.session.active_sketch.unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("parameters.change", json!({"name":"Width","expression":"90 mm"})).unwrap();
        let state = h.app.session.model.state();
        let LinkSource::Text { text, .. } = &state.sketch(sid).unwrap().sketch.link(&link).unwrap().source else { panic!("text source") };
        assert_eq!(text, "W90");
    }

    #[test]
    fn fields_take_expressions_with_units_and_parameters() {
        let (mut h, link, _) = setup();
        h.app.run("parameters.add", json!({"name":"gap","expression":"4 mm","unit":"mm"})).unwrap();
        h.app.run("document.units", json!({"units":"in"})).unwrap();
        h.app.start("sketch.edit_text");
        h.frames(3);
        replace(&mut h, "dialog:X", "10 mm * 2 + 0.5 in");
        replace(&mut h, "dialog:Y", "gap * 3");
        replace(&mut h, "dialog:Height", "0.5");
        replace(&mut h, "dialog:Angle", "45 + 45");
        ok(&mut h);
        assert!(!editing(&h.app), "{:?}", h.app.dialog.as_ref().and_then(|d| d.error.clone()));
        let sid = h.app.session.active_sketch.unwrap();
        let LinkSource::Text { at, height, angle, .. } = h.app.session.doc.sketch(sid).unwrap().link(&link).unwrap().source.clone() else {
            panic!("text source")
        };
        assert!((at.x - 32.7).abs() < 1e-9);
        assert!((at.y - 12.0).abs() < 1e-9);
        assert!((height - 12.7).abs() < 1e-9);
        assert!((angle - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    }

    #[test]
    fn unrelated_design_changes_keep_the_dialog_open() {
        let (mut h, _, _) = setup();
        h.app.start("sketch.edit_text");
        h.frames(3);
        replace(&mut h, "dialog:Text", "Kept");
        h.app.run("sketch.line", json!({"points":[[50,0],[60,0]]})).unwrap();
        h.frames(3);
        assert!(editing(&h.app));
        assert_eq!(tx(&h.app).text, "Kept");
        // Undone: the line, the dialog's change so far, then the text itself.
        for _ in 0..3 {
            h.app.run("edit.undo", json!({})).unwrap();
        }
        h.frames(3);
        assert!(!editing(&h.app), "the text it edits is gone");
    }
    /// The text sources of the active sketch.
    fn texts(h: &Harness) -> Vec<LinkSource> {
        let sid = h.app.session.active_sketch.unwrap();
        h.app.session.doc.sketch(sid).unwrap().links.iter().filter(|l| l.kind == LinkKind::Text).map(|l| l.source.clone()).collect()
    }

    /// A sketch on XY seen from the top, with the Text tool started.
    fn text_tool() -> (Harness, usize) {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 60.0;
        h.frames(3);
        let undo = h.app.session.undo.len();
        h.step(&json!({"start":"sketch.text"})).unwrap();
        (h, undo)
    }

    #[test]
    fn the_text_tool_places_a_text_and_types_it_in_edit_text_live() {
        let (mut h, undo) = text_tool();
        h.step(&json!({"click":{"sketch":[5,5]}})).unwrap();
        h.frames(2);
        // A placeholder is down at once, Edit Text is open on it with the text selected, and the tool has ended.
        assert!(editing(&h.app));
        assert!(h.app.tool.is_none());
        let at = cad_values::Vec2::new(5.0, 5.0);
        assert!(matches!(texts(&h).as_slice(), [LinkSource::Text { text, at: a, .. }] if text == PLACEHOLDER && a.dist(at) < 1e-9));
        // Typing replaces it, and the canvas follows every key.
        h.step(&json!({"text":"Hi"})).unwrap();
        h.frames(2);
        assert!(matches!(texts(&h).as_slice(), [LinkSource::Text { text, .. }] if text == "Hi"));
        h.step(&json!({"text":"!"})).unwrap();
        h.frames(2);
        assert!(matches!(texts(&h).as_slice(), [LinkSource::Text { text, .. }] if text == "Hi!"));
        // Enter in the text is OK: one undo step for placing and typing, and the model is up to date.
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(2);
        assert!(!editing(&h.app));
        assert!(matches!(texts(&h).as_slice(), [LinkSource::Text { text, .. }] if text == "Hi!"));
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert!(!h.app.session.model.is_stale());
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(texts(&h).is_empty());
    }

    /// The repository's second font, as a file path.
    const SECOND_FONT: &str = concat!(env!("OUT_DIR"), "/package-inputs/assets/fonts/biz-udp-gothic/BIZUDPGothic-Regular.ttf");

    fn set_font(h: &mut Harness, font: &str) {
        match h.app.dialog.as_mut().map(|d| &mut d.kind) {
            Some(Kind::Text(k)) => k.font = font.into(),
            _ => panic!("Edit Text is not open"),
        }
        h.frames(2);
    }

    /// The words, font and height of the active sketch's texts, in the order they were placed.
    fn looks(h: &Harness) -> Vec<(String, Option<String>, f64)> {
        let look = |source: &LinkSource| match source {
            LinkSource::Text { text, font, height, .. } => (text.clone(), font.clone(), *height),
            other => panic!("{other:?}"),
        };
        texts(h).iter().map(look).collect()
    }

    /// #36875: a new text starts with the font and height of the one placed before it, whatever
    /// the zoom; Cancel and an edit of a text already there leave what is remembered alone.
    #[test]
    fn the_next_text_starts_with_the_font_and_height_used_last() {
        let (mut h, _) = text_tool();
        h.step(&json!({"click":{"sketch":[5,5]}})).unwrap();
        h.frames(2);
        let first = looks(&h);
        assert_eq!(first[0].1, None, "the first text of a session is in the built-in font");
        assert!((first[0].2 - 3.5).abs() > 0.1, "3.5 mm is not the height the view gives: {}", first[0].2);
        replace(&mut h, "dialog:Height", "3.5");
        set_font(&mut h, SECOND_FONT);
        ok(&mut h);
        assert!(!editing(&h.app));
        // Another zoom would give another height.
        h.app.cam.distance = 200.0;
        h.frames(2);
        let font = Some(SECOND_FONT.to_string());
        h.step(&json!({"start":"sketch.text"})).unwrap();
        h.step(&json!({"click":{"sketch":[-5,-5]}})).unwrap();
        h.frames(2);
        assert_eq!(looks(&h)[1], (PLACEHOLDER.to_string(), font.clone(), 3.5));
        assert_eq!(tx(&h.app).font, SECOND_FONT, "the dialog shows it");
        // A text that was cancelled was not used.
        replace(&mut h, "dialog:Height", "9");
        h.frames(2);
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.frames(2);
        assert_eq!(looks(&h).len(), 1);
        // Neither is an edit of a text already there.
        let sid = h.app.session.active_sketch.unwrap();
        let id = h.app.session.doc.sketch(sid).unwrap().curves[0].id.clone();
        h.app.session.selection = vec![Sel::SketchCurve { id, sketch: None }];
        h.app.start("sketch.edit_text");
        h.frames(3);
        replace(&mut h, "dialog:Height", "8");
        ok(&mut h);
        assert_eq!(looks(&h)[0].2, 8.0);
        h.step(&json!({"start":"sketch.text"})).unwrap();
        h.step(&json!({"click":{"sketch":[-5,-5]}})).unwrap();
        h.frames(2);
        assert_eq!(looks(&h)[1], (PLACEHOLDER.to_string(), font, 3.5));
    }

    /// #36875: a height that followed a parameter follows it in the next text too; where the
    /// parameter or the font is missing (another design, a font uninstalled) the text is still
    /// placed, with the size it had and the built-in font.
    #[test]
    fn a_remembered_font_or_parameter_that_is_gone_does_not_stop_the_next_text() {
        let (mut h, _) = text_tool();
        h.app.run("parameters.add", json!({"name":"LabelHeight","expression":"4 mm"})).unwrap();
        h.step(&json!({"click":{"sketch":[5,5]}})).unwrap();
        h.frames(2);
        replace(&mut h, "dialog:Height", "LabelHeight");
        ok(&mut h);
        h.step(&json!({"start":"sketch.text"})).unwrap();
        h.step(&json!({"click":{"sketch":[-5,-5]}})).unwrap();
        h.frames(2);
        assert!(matches!(&texts(&h)[1], LinkSource::Text { height, exprs, .. } if *height == 4.0 && exprs.height.as_deref() == Some("LabelHeight")));
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.frames(2);

        h.app.last_text = Some(LastText { font: "No Such Font 36875".into(), height: 2.5, height_expr: Some("NoSuchParameter".into()) });
        let undo = h.app.session.undo.len();
        h.step(&json!({"start":"sketch.text"})).unwrap();
        h.step(&json!({"click":{"sketch":[-5,-5]}})).unwrap();
        h.frames(2);
        assert!(editing(&h.app));
        assert_eq!(looks(&h)[1], (PLACEHOLDER.to_string(), None, 2.5));
        ok(&mut h);
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");

        // `Width - 1` is 11.7 mm in the design it came from and nothing in one drawn in inches:
        // the size stays, and so does the font.
        h.app.run("parameters.add", json!({"name":"Width","expression":"12.7 mm"})).unwrap();
        h.app.run("document.units", json!({"units":"in"})).unwrap();
        h.app.last_text = Some(LastText { font: SECOND_FONT.into(), height: 11.7, height_expr: Some("Width - 1".into()) });
        h.app.status = None;
        h.step(&json!({"start":"sketch.text"})).unwrap();
        h.step(&json!({"click":{"sketch":[-5,5]}})).unwrap();
        h.frames(2);
        assert_eq!(looks(&h)[2], (PLACEHOLDER.to_string(), Some(SECOND_FONT.to_string()), 11.7));
        assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "the size is as it was, so no error is shown: {:?}", h.app.status);

        // A font that goes away after Apply does not come back with the dialog's other settings.
        h.step(&json!({"text":"B"})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
        h.frames(2);
        let gone = "No Such Font 36875";
        h.app.last_text = Some(LastText { font: gone.into(), height: 2.5, height_expr: None });
        set_font(&mut h, gone);
        h.step(&json!({"click":{"sketch":[-5,-8]}})).unwrap();
        h.frames(2);
        assert_eq!(tx(&h.app).font, "");
        assert!(h.app.dialog.as_ref().unwrap().error.is_none());
        assert_eq!((looks(&h)[3].0.as_str(), &looks(&h)[3].1), ("B", &None));
    }

    /// #36875: Apply keeps the text and the dialog, and the next click places another text with
    /// the same settings, its words selected. Each text is an undo step of its own.
    #[test]
    fn apply_keeps_the_text_and_the_next_click_places_another() {
        let (mut h, undo) = text_tool();
        h.step(&json!({"click":{"sketch":[5,5]}})).unwrap();
        h.step(&json!({"text":"12"})).unwrap();
        replace(&mut h, "dialog:Height", "3");
        replace(&mut h, "dialog:Angle", "30");
        set_font(&mut h, SECOND_FONT);
        assert!(h.widget("Done").is_some(), "a window with Apply ends the run with Done");
        h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
        h.frames(2);
        assert!(waiting(&h.app) && placing(&h.app), "the dialog stays open and the next click places a text");
        assert_eq!(texts(&h).len(), 1);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        assert!(!h.app.session.model.is_stale());

        h.step(&json!({"click":{"sketch":[-5,-5]}})).unwrap();
        h.frames(2);
        assert!(editing(&h.app) && !waiting(&h.app) && h.app.tool.is_none());
        let font = Some(SECOND_FONT.to_string());
        assert_eq!(looks(&h)[1], ("12".to_string(), font.clone(), 3.0));
        let place = |source: &LinkSource| match source {
            LinkSource::Text { at, angle, .. } => (*at, angle.to_degrees()),
            other => panic!("{other:?}"),
        };
        let (at, angle) = place(&texts(&h)[1]);
        assert!(at.dist(cad_values::Vec2::new(-5.0, -5.0)) < 1e-9 && (angle - 30.0).abs() < 1e-9, "{at:?} {angle}");
        // Typing replaces the words; Done keeps this one and closes.
        h.step(&json!({"text":"1"})).unwrap();
        h.frames(2);
        ok(&mut h);
        assert!(!editing(&h.app) && h.app.tool.is_none());
        assert_eq!(looks(&h), [("12".to_string(), font.clone(), 3.0), ("1".to_string(), font.clone(), 3.0)]);
        assert_eq!(h.app.session.undo.len(), undo + 2);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(looks(&h), [("12".to_string(), font, 3.0)]);
    }

    /// Parameters undone after Apply: the next text is placed with the numbers they gave, shown in
    /// its fields, so it follows the typing and Done keeps it. A name typed since Apply stays.
    #[test]
    fn a_parameter_undone_after_apply_leaves_its_number_to_the_next_text() {
        let (mut h, _) = text_tool();
        h.app.run("parameters.add", json!({"name":"Gap","expression":"1 mm"})).unwrap();
        h.app.run("parameters.add", json!({"name":"Lines","expression":"1.5","unit":""})).unwrap();
        h.step(&json!({"click":{"sketch":[5,5]}})).unwrap();
        h.step(&json!({"text":"12"})).unwrap();
        replace(&mut h, "dialog:Height", "H = 4 mm");
        replace(&mut h, "dialog:Angle", "Turn = 30");
        replace(&mut h, "dialog:Letter Spacing", "Gap");
        replace(&mut h, "dialog:Line Spacing", "Lines");
        h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
        h.frames(2);
        assert!(waiting(&h.app));
        assert_eq!(tx(&h.app).values[HEIGHT..=LINE_SPACING], ["H", "Turn", "Gap", "Lines"]);
        // The text with `H` and `Turn`, then `Lines`, then `Gap`.
        for _ in 0..3 {
            h.app.run("edit.undo", json!({})).unwrap();
        }
        h.frames(2);
        assert!(texts(&h).is_empty() && h.app.session.doc.params.is_empty() && waiting(&h.app));

        h.step(&json!({"click":{"sketch":[-5,-5]}})).unwrap();
        h.frames(2);
        assert_eq!(tx(&h.app).values[HEIGHT..=LINE_SPACING], ["4 mm", "30 deg", "1 mm", "1.5"]);
        assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "no error is shown: {:?}", h.app.status);
        h.step(&json!({"text":"3"})).unwrap();
        h.frames(2);
        let check = |h: &Harness| match texts(h).as_slice() {
            [LinkSource::Text { text, height, angle, style, exprs, .. }] => {
                assert_eq!((text.as_str(), *height, style.letter_spacing, style.line_spacing), ("3", 4.0, 1.0, 1.5));
                assert!((angle.to_degrees() - 30.0).abs() < 1e-9, "{angle}");
                assert_eq!(**exprs, solidcraft_engine::sketch::TextExprs::default());
            }
            other => panic!("{other:?}"),
        };
        check(&h);
        assert_eq!(h.app.dialog.as_ref().unwrap().error, None);

        // Applied and placed again, now with a name typed while the dialog waits: it is not replaced.
        h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
        h.frames(2);
        check(&h);
        replace(&mut h, "dialog:Height", "Nope");
        h.step(&json!({"click":{"sketch":[-5,5]}})).unwrap();
        h.frames(2);
        assert_eq!(tx(&h.app).values[HEIGHT], "Nope");
        replace(&mut h, "dialog:Height", "5");
        h.frames(2);
        ok(&mut h);
        assert!(!editing(&h.app), "Done keeps it");
        assert_eq!(looks(&h), [("3".to_string(), None, 4.0), ("3".to_string(), None, 5.0)]);
    }

    /// With nothing undone the next text's height follows the parameter too, read as the text
    /// commands read it: `1 - W` in an inch design is in inches. A text placed in another tab while
    /// the dialog waits changes nothing.
    #[test]
    fn a_height_that_still_works_after_apply_is_kept_in_an_inch_design() {
        let (mut h, _) = text_tool();
        h.app.run("document.units", json!({"units":"in"})).unwrap();
        h.app.run("parameters.add", json!({"name":"W","expression":"0.9 in"})).unwrap();
        h.step(&json!({"click":{"sketch":[5,5]}})).unwrap();
        h.step(&json!({"text":"12"})).unwrap();
        replace(&mut h, "dialog:Height", "1 - W");
        h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
        h.frames(2);
        assert!(waiting(&h.app));
        h.app.last_text = Some(LastText { font: "No Such Font 36875".into(), height: 9.0, height_expr: None });
        h.step(&json!({"click":{"sketch":[-5,-5]}})).unwrap();
        h.frames(2);
        assert_eq!(tx(&h.app).values[HEIGHT], "1 - W");
        assert!(!h.app.status.as_ref().is_some_and(|s| s.2), "no error is shown: {:?}", h.app.status);
        h.step(&json!({"text":"3"})).unwrap();
        h.frames(2);
        ok(&mut h);
        assert!(!editing(&h.app));
        let made = texts(&h);
        assert!(
            matches!(&made[1], LinkSource::Text { text, height, exprs, .. }
                if text == "3" && (height - 2.54).abs() < 1e-9 && exprs.height.as_deref() == Some("1 - W")),
            "{made:?}"
        );
    }

    /// #36875: after Apply, Esc, Cancel or another tool ends the run: the dialog and the Text tool
    /// go together and the texts applied stay. Cancel on the next text takes only that one away.
    #[test]
    fn ending_after_apply_keeps_the_applied_text() {
        for end in ["Escape", "Enter", "Cancel", "tool", "place"] {
            let (mut h, undo) = text_tool();
            h.step(&json!({"click":{"sketch":[5,5]}})).unwrap();
            h.step(&json!({"text":"A"})).unwrap();
            h.frames(2);
            h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
            h.frames(2);
            assert!(waiting(&h.app), "{end}");
            match end {
                "Escape" | "Enter" => h.step(&json!({"key":end})).unwrap(),
                "Cancel" => h.step(&json!({"widget":"Cancel"})).unwrap(),
                "tool" => h.app.start("sketch.line"),
                _ => {
                    h.step(&json!({"click":{"sketch":[-5,-5]}})).unwrap();
                    h.frames(2);
                    assert_eq!(texts(&h).len(), 2);
                    h.step(&json!({"widget":"Cancel"})).unwrap();
                }
            }
            h.frames(3);
            assert!(!editing(&h.app), "{end}: the dialog is closed");
            assert_eq!(h.app.tool.as_ref().map(|t| t.cmd), (end == "tool").then_some("sketch.line"), "{end}");
            assert!(matches!(texts(&h).as_slice(), [LinkSource::Text { text, .. }] if text == "A"), "{end}");
            assert_eq!(h.app.session.undo.len(), undo + 1, "{end}");
            assert!(h.app.session.active_sketch.is_some(), "{end}: the sketch stays open");
        }
    }

    #[test]
    fn cancelling_a_placed_text_takes_it_away_with_its_history() {
        let (mut h, undo) = text_tool();
        let before = h.app.session.doc.to_json();
        h.step(&json!({"click":{"sketch":[0,0]}})).unwrap();
        h.step(&json!({"text":"Gone"})).unwrap();
        h.frames(2);
        assert_eq!(texts(&h).len(), 1);
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.frames(2);
        assert!(!editing(&h.app));
        assert_eq!(h.app.session.doc.to_json(), before);
        assert_eq!(h.app.session.undo.len(), undo);
    }

    #[test]
    fn edit_text_shows_changes_live_and_cancel_puts_the_text_back() {
        let (mut h, link, _) = setup();
        let before = (h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.redo.len());
        h.app.start("sketch.edit_text");
        h.frames(3);
        // Opening changes nothing.
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.redo.len()), before);
        replace(&mut h, "dialog:Text", "OK");
        replace(&mut h, "dialog:Height", "20");
        h.frames(2);
        let sid = h.app.session.active_sketch.unwrap();
        let source = |h: &Harness| h.app.session.doc.sketch(sid).unwrap().link(&link).unwrap().source.clone();
        assert!(matches!(source(&h), LinkSource::Text { text, height, .. } if text == "OK" && height == 20.0));
        assert_eq!(h.app.session.undo.len(), before.1 + 1, "every change folds into one step");
        // The fields stay as typed while the canvas follows them.
        assert_eq!(tx(&h.app).text, "OK");
        // A value that is not one yet keeps the last good preview.
        replace(&mut h, "dialog:Height", "2 +");
        h.frames(2);
        assert!(matches!(source(&h), LinkSource::Text { height, .. } if height == 20.0));
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.frames(2);
        assert!(!editing(&h.app));
        assert_eq!((h.app.session.doc.to_json(), h.app.session.undo.len(), h.app.session.redo.len()), before);
    }

    /// Cancel goes back to a checkpoint of the whole design; once something else was done while
    /// the window was open, that would lose it for good, so everything stays.
    #[test]
    fn cancel_never_discards_an_edit_made_while_the_dialog_was_open() {
        let (mut h, link, _) = setup();
        h.app.start("sketch.edit_text");
        h.frames(3);
        replace(&mut h, "dialog:Text", "OK");
        h.frames(2);
        h.app.run("parameters.add", json!({"name":"w","expression":"5 mm"})).unwrap();
        h.frames(2);
        let steps = h.app.session.undo.len();
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.frames(2);
        assert!(!editing(&h.app));
        assert_eq!(h.app.session.doc.params.len(), 1, "the parameter stays");
        assert_eq!(h.app.session.undo.len(), steps, "and so does its history");
        h.app.run("edit.undo", json!({})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();
        let sid = h.app.session.active_sketch.unwrap();
        let source = &h.app.session.doc.sketch(sid).unwrap().link(&link).unwrap().source;
        assert!(matches!(source, LinkSource::Text { text, .. } if text == "I"), "Undo takes the text back: {source:?}");
    }

    #[test]
    fn a_change_after_the_dialogs_step_was_undone_has_a_step_of_its_own() {
        let (mut h, link, _) = setup();
        h.app.start("sketch.edit_text");
        h.frames(3);
        replace(&mut h, "dialog:Text", "OK");
        h.frames(2);
        h.app.run("edit.undo", json!({})).unwrap();
        h.frames(2);
        replace(&mut h, "dialog:Text", "No");
        h.frames(2);
        h.app.run("parameters.add", json!({"name":"w","expression":"5 mm"})).unwrap();
        h.frames(2);
        h.step(&json!({"widget":"Cancel"})).unwrap();
        h.frames(2);
        let text = |h: &Harness| {
            let sid = h.app.session.active_sketch.unwrap();
            h.app.session.doc.sketch(sid).unwrap().link(&link).map(|l| l.source.clone())
        };
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(matches!(text(&h), Some(LinkSource::Text { text, .. }) if text == "No"), "the parameter went back");
        h.app.run("edit.undo", json!({})).unwrap();
        let source = text(&h);
        assert!(matches!(&source, Some(LinkSource::Text { text, .. }) if text == "I"), "Undo takes only the change back: {source:?}");
    }

    #[test]
    fn shift_enter_starts_a_new_line_in_the_text() {
        let (mut h, link, _) = setup();
        h.app.start("sketch.edit_text");
        h.frames(3);
        // The dialog says how (#16738).
        assert!(h.widget(tr!("sketch_text.new_line_hint")).is_some(), "the new-line hint under the Text box");
        h.step(&json!({"text":"A"})).unwrap();
        h.step(&json!({"key":"Enter","shift":true})).unwrap();
        h.step(&json!({"text":"B"})).unwrap();
        h.frames(2);
        assert!(editing(&h.app));
        assert_eq!(tx(&h.app).text, "A\nB");
        h.step(&json!({"key":"Enter"})).unwrap();
        h.frames(2);
        assert!(!editing(&h.app));
        let sid = h.app.session.active_sketch.unwrap();
        assert!(matches!(&h.app.session.doc.sketch(sid).unwrap().link(&link).unwrap().source, LinkSource::Text { text, .. } if text == "A\nB"));
    }

    /// #29737: words that start with `=` are built from parameters, and the Text box lists their
    /// names as a value field does: `=p_S` offers the text parameter `p_SerialNo`, Tab takes it, and
    /// OK gives the text its words, `x038-007`, kept as the expression. Plain words list nothing.
    #[test]
    fn the_text_box_lists_parameters_once_its_words_start_with_equals() {
        let (mut h, link, _) = setup();
        h.app.run("parameters.add", json!({"name": "p_SerialNo", "unit": "text", "expression": "x038-007"})).unwrap();
        h.app.start("sketch.edit_text");
        h.frames(3);
        h.step(&json!({"text": "p_S"})).unwrap();
        h.frames(2);
        assert!(crate::expression_complete::popup_state(&h.ctx).is_none(), "plain words list no names");
        for _ in 0..3 {
            h.step(&json!({"key": "Backspace"})).unwrap();
        }
        // Words in quotes are text, not a name (#29737 review).
        h.step(&json!({"text": "='p_S"})).unwrap();
        h.frames(2);
        assert!(crate::expression_complete::popup_state(&h.ctx).is_none(), "`='p_S` lists no names");
        for _ in 0..5 {
            h.step(&json!({"key": "Backspace"})).unwrap();
        }
        h.step(&json!({"text": "=p_S"})).unwrap();
        h.frames(2);
        assert_eq!(tx(&h.app).text, "=p_S");
        assert!(crate::expression_complete::popup_state(&h.ctx).is_some(), "`=p_S` lists p_SerialNo");
        h.step(&json!({"key": "Tab"})).unwrap();
        h.frames(2);
        assert_eq!(tx(&h.app).text, "=p_SerialNo");
        assert!(editing(&h.app), "taking the name leaves the dialog open");
        h.step(&json!({"key": "Enter"})).unwrap();
        h.frames(2);
        assert!(!editing(&h.app), "{:?}", h.app.session.log);
        let sid = h.app.session.active_sketch.unwrap();
        let source = &h.app.session.doc.sketch(sid).unwrap().link(&link).unwrap().source;
        assert!(matches!(source, LinkSource::Text { text, .. } if text == "x038-007"), "{source:?}");
    }

    /// The hint is there while the Text box is being typed in, and gone once the focus is elsewhere
    /// (#17121 review). The rest of the dialog stays where it is when it goes.
    #[test]
    fn the_new_line_hint_shows_only_while_the_text_box_has_focus() {
        let (mut h, _, _) = setup();
        h.app.start("sketch.edit_text");
        h.frames(3);
        let hint = tr!("sketch_text.new_line_hint");
        assert!(h.widget(hint).is_some(), "the new-line hint under the Text box");
        let footer = h.widget("OK").expect("the dialog's OK button");
        let focused = h.ctx.memory(|memory| memory.focused());
        h.ctx.memory_mut(|memory| focused.into_iter().for_each(|id| memory.surrender_focus(id)));
        h.frames(2);
        assert!(h.widget(hint).is_none(), "no new-line hint while the Text box is not focused");
        assert_eq!(h.widget("OK"), Some(footer), "the fields under the hint do not move when it goes away");
    }

    /// "IO" (10 mm) seen from the top: the profile of the I, and those of the O's ring and its counter.
    fn letters() -> (Harness, u64, usize, usize, usize) {
        let (mut h, link, _) = setup();
        h.app.run("sketch.edit_text", json!({"link":link,"text":"IO"})).unwrap();
        h.app.session.selection.clear();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 60.0;
        h.frames(3);
        let sid = h.app.session.active_sketch.unwrap();
        let state = h.app.session.world_state().unwrap();
        let profiles = &state.sketch(sid).unwrap().profiles;
        assert_eq!(profiles.len(), 3);
        let sorted = |v: &[String]| {
            let mut v = v.to_vec();
            v.sort();
            v
        };
        let ring = profiles.iter().position(|p| !p.hole_curves.is_empty()).unwrap();
        let counter = profiles.iter().position(|p| sorted(&p.outer_curves) == sorted(&profiles[ring].hole_curves[0])).unwrap();
        let i = (0..3).find(|&i| i != ring && i != counter).unwrap();
        (h, sid, i, ring, counter)
    }

    #[test]
    fn a_text_is_picked_whole_without_its_counters() {
        let (h, sid, i, ring, counter) = letters();
        let mut whole = text_profiles(&h.app.session, sid, i).unwrap();
        assert_eq!(whole[0], i, "the picked letter comes first");
        whole.sort();
        let mut want = vec![i, ring];
        want.sort();
        assert_eq!(whole, want);
        // Inside the O's counter, no text is picked: the counter is picked alone (#4753).
        assert!(text_profiles(&h.app.session, sid, counter).is_none());
        assert!(text_profiles(&h.app.session, sid, 99).is_none());
    }

    /// The text runs over the edge of what it is drawn on (a face's projected edge, here a drawn
    /// rectangle whose top crosses both letters): each letter is cut into pieces bounded by the
    /// text and the edge. A click on a piece still picks the whole text, every piece of both
    /// letters and nothing else; a click round the letters picks no text.
    #[test]
    fn a_text_crossed_by_an_edge_is_picked_whole() {
        let (mut h, sid, i, _, _) = letters();
        let area = |h: &Harness, picked: &[usize]| {
            let state = h.app.session.world_state().unwrap();
            let profiles = &state.sketch(sid).unwrap().profiles;
            picked.iter().map(|&k| profiles[k].region.area()).sum::<f64>()
        };
        let whole = area(&h, &text_profiles(&h.app.session, sid, i).unwrap());
        // The I's stem, below where the rectangle's top will cross it.
        let stem = cad_values::Vec2::new(h.app.session.world_state().unwrap().sketch(sid).unwrap().profiles[i].centroid.x, 2.0);
        h.app.run("sketch.rectangle.two_point", json!({"p0":[-5,-5],"p1":[40,8]})).unwrap();
        let state = h.app.session.world_state().unwrap();
        let profiles = &state.sketch(sid).unwrap().profiles;
        let below = solidcraft_engine::sketch::profile_at_point(profiles, stem).unwrap();
        let picked = text_profiles(&h.app.session, sid, below).unwrap();
        assert_eq!(picked[0], below);
        assert!(picked.len() > 2, "the letters are cut in pieces: {picked:?}");
        assert!((area(&h, &picked) - whole).abs() < 1e-5 * whole, "{} {whole}", area(&h, &picked));
        let round = solidcraft_engine::sketch::profile_at_point(profiles, cad_values::Vec2::new(-3.0, -3.0)).unwrap();
        assert!(text_profiles(&h.app.session, sid, round).is_none());
    }

    #[test]
    fn clicking_a_letter_selects_the_whole_text_for_an_extrude() {
        let (mut h, sid, i, ring, _) = letters();
        let at = h.app.session.world_state().unwrap().sketch(sid).unwrap().profiles[i].centroid;
        h.step(&json!({"click":{"sketch":[at.x,at.y]}})).unwrap();
        h.frames(2);
        let has = |sel: &[Sel], index: usize| sel.iter().any(|s| matches!(s, Sel::Profile { sketch, index: x } if *sketch == sid && *x == index));
        assert_eq!(h.app.session.selection.len(), 2, "{:?}", h.app.session.selection);
        assert!(has(&h.app.session.selection, i) && has(&h.app.session.selection, ring));
        // Extrude picks it whole as well.
        h.app.session.selection.clear();
        h.app.finish_sketch();
        h.frames(3);
        h.step(&json!({"start":"solid.extrude"})).unwrap();
        h.frames(2);
        h.step(&json!({"click":{"world":[at.x,at.y,0.0]}})).unwrap();
        h.frames(2);
        let picked = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
        assert_eq!(picked.len(), 2, "{picked:?}");
        assert!(has(&picked, i) && has(&picked, ring));
        // Shift takes one letter out again (and would put it back alone).
        h.step(&json!({"click":{"world":[at.x,at.y,0.0]},"shift":true})).unwrap();
        h.frames(2);
        let picked = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
        assert_eq!(picked.len(), 1, "{picked:?}");
        assert!(has(&picked, ring));
    }

    /// #4753, #12196: a click inside a letter's counter (the O's here), in the sketch and in the
    /// Extrude dialog, picks that counter alone, not the letters round it.
    #[test]
    fn clicking_inside_a_counter_selects_the_counter_alone() {
        let (mut h, sid, _, _, counter) = letters();
        let at = h.app.session.world_state().unwrap().sketch(sid).unwrap().profiles[counter].centroid;
        h.step(&json!({"click":{"sketch":[at.x,at.y]}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.selection, vec![Sel::Profile { sketch: sid, index: counter }]);
        h.app.session.selection.clear();
        h.app.finish_sketch();
        h.frames(3);
        h.step(&json!({"start":"solid.extrude"})).unwrap();
        h.frames(2);
        h.step(&json!({"click":{"world":[at.x,at.y,0.0]}})).unwrap();
        h.frames(2);
        let picked = h.app.dialog.as_ref().unwrap().inputs[0].items.clone();
        assert_eq!(picked, vec![Sel::Profile { sketch: sid, index: counter }]);
    }

    #[test]
    fn shift_clicking_a_letter_selects_that_letter_alone() {
        let (mut h, sid, i, ring, _) = letters();
        let at = h.app.session.world_state().unwrap().sketch(sid).unwrap().profiles[i].centroid;
        h.step(&json!({"click":{"sketch":[at.x,at.y]},"shift":true})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.selection, vec![Sel::Profile { sketch: sid, index: i }]);
        // It is shown alone too: the rest of the text is not drawn as selected.
        let shown = h.app.session.selection.iter().flat_map(|sel| crate::viewport::grouped_selection(&h.app.session, sel)).collect::<Vec<_>>();
        assert!(!shown.contains(&Sel::Profile { sketch: sid, index: ring }));
        // A plain click picks the whole text again.
        h.step(&json!({"click":{"sketch":[at.x,at.y]}})).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.selection.len(), 2);
    }

    /// The start of every line the hover highlight draws in the profile-outline colour.
    fn hover_points(h: &Harness) -> Vec<(f64, f64)> {
        let scene = crate::viewport::build_highlight(&h.app).merged();
        let hover = crate::viewport::c4(solidcraft_theme::Tokens::get().hover_profile_edge);
        let float = |line: &[u8], at: usize| line.get(at..at + 4).and_then(|b| b.try_into().ok()).map_or(0.0, |b| f64::from(f32::from_le_bytes(b)));
        [&scene.overlay, &scene.lines]
            .into_iter()
            .flat_map(|bytes| bytes.as_chunks::<{ crate::gpu::LINE_SIZE }>().0.iter())
            .filter(|line| {
                let index = line.get(24..28).and_then(|b| b.try_into().ok()).map_or(0, u32::from_le_bytes);
                scene.palette.get(crate::gpu::PaletteIndex(index)) == Some(hover)
            })
            .map(|line| (float(line, 0), float(line, 4)))
            .collect()
    }

    /// Hovering a letter of a sketch text lights the whole text, as a click picks it, and no other
    /// text: the second "IO", 20 mm above, lights alone when it is hovered.
    #[test]
    fn hovering_a_letter_lights_the_whole_text_and_no_other() {
        let (mut h, sid, i, ring, _) = letters();
        // The first text's I and O ring, read before the second text changes the profile list.
        let state = h.app.session.world_state().unwrap();
        let profiles = &state.sketch(sid).unwrap().profiles;
        let (ring_at, i_at) = (profiles[ring].centroid, profiles[i].centroid);
        h.app.run("sketch.text", json!({"text":"IO","at":[0,20],"height":10})).unwrap();
        h.app.session.selection.clear();
        h.app.cam.distance = 90.0;
        h.frames(3);
        // A point of the lit outlines near `x`, in the first text (y under 15) or the second.
        let lit = |points: &[(f64, f64)], x: f64, second: bool| points.iter().any(|&(px, py)| (px - x).abs() < 3.0 && (py > 15.0) == second);
        // Hover the I of the first text: its O's ring lights too, the second text stays dark.
        let [px, py] = h.at(&json!({"sketch":[i_at.x, i_at.y]})).unwrap();
        h.step(&json!({"move":[px, py]})).unwrap();
        h.frames(2);
        let points = hover_points(&h);
        assert!(lit(&points, i_at.x, false), "the hovered letter is lit: {points:?}");
        assert!(lit(&points, ring_at.x, false), "the other letter of the hovered text is lit: {points:?}");
        assert!(!points.iter().any(|&(_, y)| y > 15.0), "the other text stays dark: {points:?}");
        // Hover the second text's I: only that text lights.
        let [px, py] = h.at(&json!({"sketch":[i_at.x, i_at.y + 20.0]})).unwrap();
        h.step(&json!({"move":[px, py]})).unwrap();
        h.frames(2);
        let points = hover_points(&h);
        assert!(lit(&points, i_at.x, true) && lit(&points, ring_at.x, true), "the second text lights whole: {points:?}");
        assert!(!points.iter().any(|&(_, y)| y < 15.0), "the first text stays dark: {points:?}");
    }

    /// Extrude's Profiles list holds the letter I alone (picked with Shift), then Shift is released
    /// and the pointer is on the I in the view. Returns the harness, the sketch, the I's profile, and
    /// the x of the I and of the other letter, read before the dialog opens.
    fn extrude_with_one_letter() -> (Harness, u64, usize, f64, f64) {
        let (mut h, sid, i, ring, _) = letters();
        let profiles = h.app.session.world_state().unwrap().sketch(sid).unwrap().profiles.clone();
        let (i_at, ring_at) = (profiles[i].centroid, profiles[ring].centroid);
        h.app.session.selection.clear();
        h.app.finish_sketch();
        h.frames(3);
        h.step(&json!({"start":"solid.extrude"})).unwrap();
        h.frames(2);
        h.step(&json!({"click":{"world":[i_at.x, i_at.y, 0.0]},"shift":true})).unwrap();
        h.frames(2);
        assert_eq!(h.app.dialog.as_ref().unwrap().inputs[0].items, vec![Sel::Profile { sketch: sid, index: i }]);
        h.step(&json!({"move":{"world":[i_at.x, i_at.y, 0.0]}})).unwrap();
        h.frames(2);
        (h, sid, i, i_at.x, ring_at.x)
    }

    /// A dialog row under the pointer lights exactly its item: the row of the one letter picked
    /// does not light the other letter of its text.
    #[test]
    fn hovering_a_list_row_lights_only_that_letter() {
        let (mut h, sketch, i, i_x, ring_x) = extrude_with_one_letter();
        h.app.dialog.as_mut().unwrap().list_hover = Some((0, Sel::Profile { sketch, index: i }));
        let points = hover_points(&h);
        let near = |x: f64| points.iter().any(|&(px, _)| (px - x).abs() < 3.0);
        assert!(near(i_x), "the row's letter is lit: {points:?}");
        assert!(!near(ring_x), "the other letter of its text stays dark: {points:?}");
    }

    /// The pointer on a letter in the view, with the dialog open and nothing in its list, still
    /// lights the whole text.
    #[test]
    fn hovering_a_letter_in_the_view_still_lights_the_whole_text_with_a_dialog_open() {
        let (mut h, _, _, i_x, ring_x) = extrude_with_one_letter();
        // The list is empty: a letter in it would be drawn as picked, not hovered.
        h.app.dialog.as_mut().unwrap().inputs[0].items.clear();
        let points = hover_points(&h);
        let near = |x: f64| points.iter().any(|&(px, _)| (px - x).abs() < 3.0);
        assert!(near(i_x) && near(ring_x), "the whole text is lit: {points:?}");
    }

    /// The style of text `link` in the active sketch.
    fn style_of(h: &Harness, link: &str) -> TextStyle {
        let sid = h.app.session.active_sketch.unwrap();
        match &h.app.session.doc.sketch(sid).unwrap().link(link).unwrap().source {
            LinkSource::Text { style, .. } => style.clone(),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn style_alignment_and_spacing_show_live_and_apply_in_one_step() {
        let (mut h, link, _) = setup();
        let undo = h.app.session.undo.len();
        h.app.start("sketch.edit_text");
        h.frames(3);
        h.step(&json!({"click":{"handle":"dialog:Italic"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Align center"}})).unwrap();
        h.step(&json!({"click":{"handle":"dialog:Vertical middle"}})).unwrap();
        replace(&mut h, "dialog:Letter Spacing", "1.5");
        replace(&mut h, "dialog:Line Spacing", "1.25");
        h.frames(2);
        // On the canvas before OK.
        let live = style_of(&h, &link);
        assert!(live.italic && !live.bold && live.align == TextAlign::Center, "{live:?}");
        assert_eq!(live.vertical_align, TextVerticalAlign::Middle, "{live:?}");
        assert_eq!((live.letter_spacing, live.line_spacing), (1.5, 1.25));
        ok(&mut h);
        assert!(!editing(&h.app));
        assert_eq!(style_of(&h, &link), live);
        assert_eq!(h.app.session.undo.len(), undo + 1);
        // Reopened, the dialog shows them.
        let sid = h.app.session.active_sketch.unwrap();
        h.app.session.selection = vec![Sel::SketchCurve { id: h.app.session.doc.sketch(sid).unwrap().curves[0].id.clone(), sketch: None }];
        h.app.start("sketch.edit_text");
        h.frames(3);
        assert_eq!(tx(&h.app).style, live);
        assert_eq!(tx(&h.app).values[4], "1.5 mm");
        assert_eq!(tx(&h.app).values[5], "1.25");
    }

    /// #16738: a press and drag with the Text tool draws the box the text goes in; the text breaks
    /// its lines at the box's width while it is typed, and 0 in Width takes the box away.
    #[test]
    fn dragging_with_the_text_tool_lays_the_text_out_in_a_box() {
        let (mut h, undo) = text_tool();
        h.step(&json!({"drag": [{"sketch": [-20, -8]}, {"sketch": [20, 12]}], "steps": 8})).unwrap();
        h.frames(2);
        assert!(editing(&h.app));
        let source = |h: &Harness| match texts(h).as_slice() {
            [LinkSource::Text { text, at, style, .. }] => (text.clone(), *at, style.clone()),
            other => panic!("{other:?}"),
        };
        let (text, at, style) = source(&h);
        assert_eq!(text, PLACEHOLDER);
        // Whatever corner the drag starts at, the text starts at the box's top left one.
        assert!(at.dist(cad_values::Vec2::new(-20.0, 12.0)) < 0.5, "{at:?}");
        assert!((style.width - 40.0).abs() < 0.5 && style.vertical_align == TextVerticalAlign::Top, "{style:?}");
        let extent = |h: &Harness| {
            let sk = &h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
            let points = (0..sk.curves.len()).flat_map(|c| sk.polyline(c));
            points.fold((f64::MAX, f64::MIN, f64::MAX), |(l, r, b), p| (l.min(p.x), r.max(p.x), b.min(p.y)))
        };
        replace(&mut h, "dialog:Height", "5");
        h.step(&json!({"click":{"handle":"dialog:Align right"}})).unwrap();
        match h.app.dialog.as_mut().map(|d| &mut d.kind) {
            Some(Kind::Text(k)) => k.text = "HHH HHH HHH".into(),
            _ => panic!("Edit Text is not open"),
        }
        h.frames(3);
        let (left, right, bottom) = extent(&h);
        assert!(left >= at.x && right <= at.x + style.width && at.x + style.width - right < 1.0, "{left} {right}");
        assert!(bottom < at.y - 10.0, "two lines: {bottom}");
        replace(&mut h, "dialog:Width", "0");
        h.frames(2);
        assert!((extent(&h).2 - (at.y - 5.0)).abs() < 0.1, "one line: {:?}", extent(&h));
        ok(&mut h);
        assert_eq!(source(&h).2.width, 0.0);
        assert_eq!(h.app.session.undo.len(), undo + 1);
    }

    /// The box of a text placed after Apply is the one dragged out for it; a click takes the last
    /// one's width along with the other settings.
    #[test]
    fn after_apply_a_dragged_box_is_the_new_one() {
        let (mut h, _) = text_tool();
        h.step(&json!({"drag": [{"sketch": [-20, -8]}, {"sketch": [20, 12]}], "steps": 8})).unwrap();
        h.frames(2);
        h.step(&json!({"click":{"handle":"dialog:apply"}})).unwrap();
        h.frames(2);
        assert!(waiting(&h.app));
        h.step(&json!({"drag": [{"sketch": [0, -2]}, {"sketch": [-20, -14]}], "steps": 8})).unwrap();
        h.frames(2);
        let widths = |h: &Harness| {
            let width = |s: &LinkSource| if let LinkSource::Text { style, .. } = s { style.width } else { 0.0 };
            texts(h).iter().map(width).collect::<Vec<_>>()
        };
        let made = widths(&h);
        assert!(matches!(made.as_slice(), [a, b] if (a - 40.0).abs() < 0.5 && (b - 20.0).abs() < 0.5), "{made:?}");
    }

    /// #5004: the built-in font has no bold face, and Bold makes its letters heavier.
    #[test]
    fn bold_in_a_font_without_a_bold_face_is_drawn_heavier() {
        let (mut h, link, _) = setup();
        let before = (h.app.session.doc.to_json(), h.app.session.undo.len());
        h.app.start("sketch.edit_text");
        h.frames(3);
        assert!(!tx(&h.app).style.bold);
        h.step(&json!({"click":{"handle":"dialog:Bold"}})).unwrap();
        h.frames(2);
        assert!(tx(&h.app).style.bold);
        assert!(style_of(&h, &link).bold, "the preview is bold");
        assert!(h.app.dialog.as_ref().unwrap().error.is_none());
        // Changing alignment succeeds without error.
        h.step(&json!({"click":{"handle":"dialog:Align center"}})).unwrap();
        h.frames(2);
        assert_eq!(tx(&h.app).style.align, TextAlign::Center);
        ok(&mut h);
        assert!(!editing(&h.app));
        let style = style_of(&h, &link);
        assert!(style.bold && style.align == TextAlign::Center, "{style:?}");
        assert_eq!(h.app.session.undo.len(), before.1 + 1);
    }

    #[test]
    fn the_path_chip_takes_the_next_curve_clicked_and_the_text_follows_it() {
        let (mut h, link, curve) = setup();
        let line = h.app.run("sketch.line", json!({"points":[[-20,-30],[40,-30]]})).unwrap()["curves"][0].as_str().unwrap().to_string();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 120.0;
        h.frames(3);
        let sid = h.app.session.active_sketch.unwrap();
        h.app.session.selection = vec![Sel::SketchCurve { id: curve, sketch: None }];
        h.app.start("sketch.edit_text");
        h.frames(3);
        assert_eq!(style_of(&h, &link).path, None, "the selected text is not its own path");
        // A click on the canvas before the chip picks nothing.
        h.step(&json!({"click":{"sketch":[10,-30]}})).unwrap();
        h.frames(2);
        assert_eq!(tx(&h.app).style.path, None);
        // The chip, then the line: the text stands on it at once.
        h.step(&json!({"click":{"handle":"dialog:Path"}})).unwrap();
        h.step(&json!({"click":{"sketch":[10,-30]}})).unwrap();
        h.frames(3);
        assert_eq!(tx(&h.app).style.path.as_deref(), Some(line.as_str()));
        assert_eq!(style_of(&h, &link).path.as_deref(), Some(line.as_str()));
        let state = h.app.session.world_state().unwrap();
        let sk = &state.sketch(sid).unwrap().sketch;
        let low = sk.link_curves(&link).into_iter().flat_map(|ci| sk.polyline(ci)).map(|p| p.y).fold(f64::MAX, f64::min);
        assert!((low + 30.0).abs() < 1e-6, "on the line: {low}");
        // Reverse, then OK: one undo step.
        h.step(&json!({"click":{"handle":"dialog:Reverse"}})).unwrap();
        h.frames(2);
        assert!(style_of(&h, &link).reverse);
        // × takes it off again.
        h.step(&json!({"click":{"handle":"dialog:Path clear"}})).unwrap();
        h.frames(2);
        assert_eq!(style_of(&h, &link).path, None);
        h.step(&json!({"widget":"Cancel"})).unwrap();
        assert_eq!(style_of(&h, &link), TextStyle::default());
    }

    #[test]
    fn indic_text_uses_fallback_without_error_in_edit_text() {
        let (mut h, link, _) = setup();
        h.app.start("sketch.edit_text");
        h.frames(3);
        replace(&mut h, "dialog:Text", "नमस्ते");
        h.frames(3);
        assert!(h.app.dialog.as_ref().unwrap().error.is_none());
        ok(&mut h);
        assert!(!editing(&h.app));
        let sid = h.app.session.active_sketch.unwrap();
        let sk = h.app.session.doc.sketch(sid).unwrap();
        assert!(matches!(&sk.link(&link).unwrap().source, LinkSource::Text { text, font: None, .. } if text == "नमस्ते"));
        assert!(!h.app.session.world_state().unwrap().sketch(sid).unwrap().profiles.is_empty());
    }

    /// #33849: Edit Text names a character the font lacks while it is typed, not only the command's warning.
    #[test]
    fn edit_text_names_the_characters_the_font_lacks() {
        let (mut h, link, _) = setup();
        h.app.start("sketch.edit_text");
        h.frames(3);
        // Which installed fonts have it is this computer's: any of the three messages names the character.
        let shown = |h: &Harness| {
            let missing = solidcraft_engine::sketch::sketch_text_missing_characters(None, "A\u{2161}", false, false)?;
            h.widget(missing_characters_rows(&missing).first()?)
        };
        let named = |h: &mut Harness| {
            (0..200).any(|_| {
                h.frames(1);
                shown(h).is_some() || {
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    false
                }
            })
        };
        assert!(shown(&h).is_none(), "nothing is missing from the text yet");
        replace(&mut h, "dialog:Text", "A\u{2161}");
        assert!(named(&mut h), "the row under the font names the character");
        replace(&mut h, "dialog:Text", "AB");
        h.frames(3);
        assert!(shown(&h).is_none(), "the row goes away with the character");
        ok(&mut h);
        assert_eq!(words_of(&h, &link), "AB");

        // Saved words that start with `=` are words, not an expression, until they are edited.
        h.app.run("sketch.edit_text", json!({"link": link, "text": "=\u{2161}"})).unwrap();
        select_text(&mut h, &link);
        h.app.start("sketch.edit_text");
        assert!(named(&mut h), "the row names a character of saved words that start with =");
        replace(&mut h, "dialog:Text", "='\u{2161}'");
        h.frames(3);
        assert!(shown(&h).is_none(), "an expression isn't the words it makes");
    }

    #[test]
    fn the_missing_characters_row_names_each_font_with_what_it_has() {
        crate::i18n::install();
        let note = |fonts| missing_characters_rows(&MissingCharacters { characters: vec!['▶', 'Ⅱ'], more: false, fonts });
        assert_eq!(note(None), ["This font lacks ▶ Ⅱ"]);
        assert_eq!(note(Some(Vec::new())), ["This font lacks ▶ Ⅱ. No installed font was found with it; choose a font file"]);
        assert_eq!(note(Some(vec![("Arrows".into(), vec!['▶', 'Ⅱ'])])), ["This font lacks ▶ Ⅱ. Found in: Arrows"]);
        let two = note(Some(vec![("Arrows".into(), vec!['▶']), ("Numerals".into(), vec!['Ⅱ'])]));
        assert_eq!(two, ["This font lacks ▶ Ⅱ. Found in: Arrows (▶), Numerals (Ⅱ)"]);
        // What no font has is said apart from what one has.
        assert_eq!(
            note(Some(vec![("Arrows".into(), vec!['▶'])])),
            ["This font lacks ▶. Found in: Arrows", "This font lacks Ⅱ. No installed font was found with it; choose a font file"]
        );
        let space = MissingCharacters { characters: vec![' ', '▶'], more: true, fonts: None };
        assert_eq!(missing_characters_rows(&space), ["This font lacks U+0020 ▶ …"]);
    }
}
