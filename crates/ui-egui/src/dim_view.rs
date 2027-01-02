//! Sketch dimensions drawn as dimensions: extension lines from the measured geometry, a
//! dimension line (or arc) with arrowheads, and the value centred on it; radius and diameter
//! leaders with R / ⌀, angles as an arc between the two lines, arc lengths with the arc mark,
//! driven (reference) dimensions in parentheses in a muted colour. The geometry comes from
//! `solidcraft_sketch::dim_layout`.
//!
//! A click selects a dimension (Delete removes it), a drag moves its text (and so the offset of
//! its dimension line), a double-click (or one click with the Dimension tool) edits its value
//! in place with parameter completion. A finished sketch's shown dimensions (Show Dimensions,
//! drawn by `crate::browser::dims_overlay`) take the same double-click from the model view: the
//! value is edited without editing the sketch. A driven dimension that nothing else fixes any
//! more opens at its measured value too, and the value makes it driving.
//! Everything acts through commands: `sketch.dimension_text`, `sketch.delete`,
//! `sketch.toggle_driven`, `parameters.change`.

use crate::ui_kit::BackingTooltipExt as _;
use crate::ui_kit::{Container, Surface};
use cad_geom::det::DetMath;
use solidcraft_engine::geom::prelude::*;
use std::cell::{LazyCell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Weak};

use cad_values::Vec2;
use egui::{FontId, Pos2, Rect, Shape, Stroke, vec2};
use serde_json::json;
use solidcraft_engine::Sel;
use solidcraft_engine::doc::expr::{diametral_taper_ratio, without_formula_marker};
use solidcraft_engine::doc::tolerance::DIAMETER_SIGN;
use solidcraft_engine::sketch::{
    ConstraintKind, DimFrame, LinearAxis, chain_centres, default_text, default_text_offset, dim_frame_at, dim_layout_reaching, dim_reach,
};

use crate::SolveApp;
use crate::viewport::Proj;
use solidcraft_theme::Tokens;

/// How much of a dimension value's box shows over the model (a finished sketch's shown
/// dimensions, the ones a click shows, a feature's values, #6642): a tenth, so the model reads
/// through them. A sketch being edited keeps its nearly opaque boxes.
pub(crate) const MODEL_VALUE_BACK: f32 = 0.1;
/// How far a value's box reaches round its words, over the model.
pub(crate) const MODEL_VALUE_PAD: egui::Vec2 = vec2(3.0, 1.0);
/// A dimension's lines over the model (screen points).
pub(crate) const MODEL_LINE_PX: f32 = 1.0;

/// The font a dimension's value is written in over the model: a finished sketch's shown
/// dimensions (`browser::sketch_dims`) and a feature's values (`feature_dims`) alike.
pub(crate) fn model_value_font(app: &SolveApp) -> FontId {
    FontId::proportional(Tokens::get().font_caption * crate::prefs::dimension_text_scale(&app.preferences))
}

/// The size of a value's box over the model, its words `galley` inside.
pub(crate) fn model_value_size(galley: &egui::Galley) -> egui::Vec2 {
    galley.size() + MODEL_VALUE_PAD * 2.0
}

/// A value over the model in its box `r`: the view's colour at [`MODEL_VALUE_BACK`] (faded by
/// `fade`) behind its words `galley` in `col`.
pub(crate) fn paint_model_value(painter: &egui::Painter, r: Rect, galley: Arc<egui::Galley>, col: egui::Color32, fade: f32) {
    let tk = Tokens::get();
    painter.rect_filled(r, tk.radius_sm / 2, tk.viewport_top.gamma_multiply(MODEL_VALUE_BACK * fade));
    painter.galley(r.min + MODEL_VALUE_PAD, galley, col);
}

mod auto_place;
mod gap;
mod name_prompt;
pub(crate) mod tap_size;
pub(crate) mod window;

/// Orientation mode chosen for the Sketch Dimension tool before placing (#26398).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DimensionOrientation {
    /// Straight-line length or point-to-point distance regardless of text placement.
    Aligned,
    /// Horizontal (X) distance regardless of text placement.
    Horizontal,
    /// Vertical (Y) distance regardless of text placement.
    Vertical,
    /// Follow where the dimension text is placed (the default, as before).
    #[default]
    Auto,
}

impl DimensionOrientation {
    pub const ALL: [Self; 4] = [Self::Auto, Self::Aligned, Self::Horizontal, Self::Vertical];

    /// Cycle `Auto` → `Aligned` → `Horizontal` → `Vertical` → `Auto`.
    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::Aligned,
            Self::Aligned => Self::Horizontal,
            Self::Horizontal => Self::Vertical,
            Self::Vertical => Self::Auto,
        }
    }

    /// The axis a linear dimension measures along under this choice: Auto's is `auto`'s, which reads
    /// where the text is; the others are the one chosen. The sketch's and the drawing's Dimension
    /// tools share it, so a choice means the same in both (#32740).
    pub fn axis(self, auto: impl FnOnce() -> LinearAxis) -> LinearAxis {
        match self {
            Self::Auto => auto(),
            Self::Aligned => LinearAxis::Aligned,
            Self::Horizontal => LinearAxis::Horizontal,
            Self::Vertical => LinearAxis::Vertical,
        }
    }

    /// The message id of the choice's label.
    pub fn label_id(self) -> &'static str {
        match self {
            Self::Auto => "sketch.dimension_orientation_auto",
            Self::Aligned => "sketch.dimension_orientation_aligned",
            Self::Horizontal => "sketch.dimension_orientation_horizontal",
            Self::Vertical => "sketch.dimension_orientation_vertical",
        }
    }

    /// The `orientation` value passed to `sketch.dimension`, or `None` for `Auto`.
    pub fn api_value(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Aligned => Some("aligned"),
            Self::Horizontal => Some("horizontal"),
            Self::Vertical => Some("vertical"),
        }
    }
}

/// A dimension as drawn this frame (screen space), for hit testing.
#[derive(Clone, Debug)]
struct Drawn {
    id: String,
    param: Option<String>,
    /// A driven dimension's read-only name, when it has one: what a click inserts (#9913).
    driven: Option<String>,
    text: Rect,
    segs: Vec<[Pos2; 2]>,
    /// The arrowheads' sides: Automatic placement keeps a value clear of them, but a press on
    /// them is not a press on the dimension (its target stays the text and the lines, #29997
    /// review).
    marks: Vec<[Pos2; 2]>,
    /// How many of `segs`, from the first, belong to extension lines (Automatic placement lets
    /// extension lines cross each other, nothing else, #29994).
    extension_segs: usize,
    /// Text centre in sketch coordinates.
    at: Vec2,
}

/// The inline value editor: parameter, expression, where it sits, first frame.
#[derive(Clone, Debug)]
pub(super) struct Edit {
    param: String,
    expr: String,
    /// Where it sits (None until the dimension has been drawn).
    at: Option<Pos2>,
    /// Frames left in which the box (re)takes the keyboard: the rest of the double-click
    /// that opened it must not close it.
    fresh: u8,
    /// Frames left to wait for the dimension to be drawn.
    wait: u8,
    draft: Option<DimensionDraft>,
    /// Type-first creation: the value took the keyboard as soon as the picks determined the
    /// dimension, and its text follows the pointer until a click pins it or Enter places it.
    live: Option<Live>,
    selection: Option<egui::text::CCursorRange>,
    /// The person took the value over: typed into it, pressed a key in it, inserted a completion
    /// or a reference, or pressed into the field. Until then every frame starts with the whole
    /// value selected, so the first key replaces it whatever else moved the caret (#11204).
    owned: bool,
    /// A value was typed, completed or given a reference: until then the draft is the design as
    /// it is, and the view is not put in its preview (see [`preview_world`]).
    typed: bool,
    /// Where the box sat last frame: a press only takes the value over once the box stayed put
    /// under it, so the click that placed or pinned the value does not.
    shown: Option<Pos2>,
    /// A click on another dimension waiting out egui's double-click window: its name goes in
    /// once no second click came, at the caret the click found. A second click opens that
    /// dimension for editing instead.
    pending: Option<Pending>,
    /// The caret and selection as they were before the pointer went down: a press on a dimension
    /// takes the keyboard from the field, and the field takes it back with everything selected.
    caret: Option<egui::text::CCursorRange>,
    /// A shown dimension of a finished sketch, edited from the model view without editing the
    /// sketch (its id). None: a dimension of the sketch being edited.
    sketch: Option<u64>,
    /// A driven dimension that nothing else fixes any more, which the value makes driving (its
    /// constraint id; `param` names the parameter it gets).
    driven: Option<String>,
    /// The window's parameter rows (#16319): what was typed for each user parameter the value
    /// names, by name. OK sets those the value still names with it, in one undo step; Cancel
    /// drops them.
    params: std::collections::BTreeMap<String, String>,
    /// A drawing's dimension or note, edited on its sheet with the same box: `expr` is its text
    /// and `param` what the box is headed. None: a sketch dimension's value.
    sheet: Option<SheetText>,
    /// An explicit variable definition offered after an unknown name is refused.
    create_variable: Option<VariableOffer>,
    /// Only after a constraint-orientation flip refusal: a non-committing toggle between
    /// "Flip constraints" and "Revert flip".
    flip: Option<FlipOffer>,
    /// Which opening of the box or window this is, new each time one opens (a refused value
    /// keeps it): where it was dragged belongs to this opening only (#22388).
    opened: u64,
    /// An unnamed driven dimension was clicked: the prompt that names it is open, and the value
    /// waits under it for the name ([`name_prompt`]).
    naming: Option<name_prompt::Naming>,
    /// A selection value was explicitly requested, even with persistent dimensions hidden.
    show_when_hidden: bool,
}

/// A new [`Edit::opened`].
fn next_opened() -> u64 {
    static OPENED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    OPENED.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone, Debug)]
struct VariableOffer {
    name: String,
    definition: String,
    error: String,
}

/// After a constraint-orientation flip refusal: lets the user opt into flipping constraints
/// to preview the result, or revert the flip, without completing the dimension input.
#[derive(Clone, Debug, PartialEq, Eq)]
struct FlipOffer {
    warning: String,
    constraints: String,
    allowed: bool,
}

impl Edit {
    /// Whether the user has opted into flipping constraint orientations for this edit.
    pub(super) fn allow_flip(&self) -> bool {
        self.flip.as_ref().is_some_and(|offer| offer.allowed)
    }
}

/// What on a drawing's sheet the inline editor's text belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SheetText {
    /// A text cell of a sheet's title block, by the sheet and the cell's name:
    /// `drawing.sheet.set`'s `title_block_overrides` (nothing, or the cell's own value typed back,
    /// shows that value again).
    TitleCell { sheet: u64, cell: String },
    /// A dimension's text: `drawing.dimension.edit`'s `override_text` (nothing, or its measured
    /// number typed back, shows the number again).
    Dimension(u64),
    /// A note's text: `drawing.note.edit`'s `content`.
    Note(u64),
}

/// A reference click not yet acted on (see [`Edit::pending`]).
#[derive(Clone, Debug)]
struct Pending {
    /// What is inserted.
    reference: Reference,
    /// When the click came (egui time), and where the caret and selection were then.
    at: f64,
    /// Where the click was, on the screen.
    pos: Pos2,
    selection: Option<egui::text::CCursorRange>,
}

/// The name a reference click inserts.
#[derive(Clone, Debug)]
enum Reference {
    /// A parameter, or a driven dimension's read-only name.
    Named(String),
    /// A driven dimension of the sketch being edited that has no name yet (its constraint id):
    /// a prompt asks for one, the dimension gets it (`sketch.toggle_driven`), then it goes in.
    /// With the Dimension tool's Auto-name driven dimensions on, it gets one unasked.
    Unnamed(String),
}

#[derive(Clone, Copy, Debug)]
struct Live {
    /// The pointer (screen) at the pick: until it moves away, the text keeps its default place.
    origin: Option<Pos2>,
    moved: bool,
    /// Something was typed into the value.
    typed: bool,
}

/// Creation stays in a scratch session until the user accepts the value. Retaining the
/// document also makes the editor's identity check safe across document replacements.
#[derive(Clone, Debug)]
struct DimensionDraft {
    baseline: Arc<solidcraft_engine::doc::Document>,
    sketch: u64,
    component: u64,
    path: Option<Vec<u64>>,
    pending: std::collections::BTreeMap<u64, solidcraft_engine::doc::Mat>,
    entities: Vec<String>,
    /// A quick-size label measures the whole item, independent of text placement.
    dimension_type: Option<&'static str>,
    /// Where the text goes (None: the dimension's default place).
    at: Option<Vec2>,
    checked_expr: String,
    preview_doc: Arc<solidcraft_engine::doc::Document>,
    preview: Arc<solidcraft_engine::doc::ModelState>,
    /// Which solve `preview` is (see [`next_solve`]).
    solve: u64,
    error: Option<String>,
    /// A dimension that would over-constrain the sketch, placed as a driven (reference) one:
    /// it has no parameter and no value to edit (#320).
    driven: bool,
    /// Draw ellipses with their axes, when the draft was made (see [`ellipse_as_before`]).
    half_axes: bool,
    /// The first dimension of a sketch scales it rather than distorting it (#1365), unless the
    /// Sketch preference is off (#4109).
    scale_sketch: bool,
    /// It scales about the sketch origin even for a drawing nothing ties there (the Sketch
    /// preference, off by default: a free drawing scales about its own middle, #11043).
    scale_about_origin: bool,
    /// Explicit diameter (`Some(true)`) or radius (`Some(false)`) override while placing on a
    /// circle or arc; `None` keeps the command's default (`Circle` -> diameter, `Arc` -> radius).
    radial_diameter: Option<bool>,
    /// Orientation forced before placing (`Auto` follows `text_at`, #26398).
    orientation: DimensionOrientation,
    /// The orientation the command is given: `orientation`, or for a point and a circle in
    /// `Auto`, the one the text chose, for which `far` names the clicked edge.
    measures: DimensionOrientation,
    /// The picked circles or arcs measured to their far edge (`sketch.dimension`'s `far`).
    far: Vec<String>,
    /// True after the user clicks "Flip constraints" to preview and accept flipped orientations.
    allow_flip: bool,
    /// Snapshot of `(preview, preview_doc)` taken before enabling `allow_flip`, restored when
    /// clicking "Revert flip" or editing the expression so the flipped preview never lingers.
    unflipped_preview: Option<(Arc<solidcraft_engine::doc::ModelState>, Arc<solidcraft_engine::doc::Document>)>,
}

impl DimensionDraft {
    /// The kind of the dimension this draft adds, as its preview holds it: found by its
    /// parameter `key`, or for a driven one (which has none) by its id.
    fn kind(&self, key: &str) -> Option<ConstraintKind> {
        let solved = self.preview.sketch(self.sketch)?;
        let ours = |c: &&solidcraft_engine::sketch::Constraint| c.param.as_deref() == Some(key) || (c.driven && c.id == key);
        solved.sketch.constraints.iter().find(ours).map(|c| c.kind.clone())
    }

    fn valid(&self, app: &SolveApp) -> bool {
        Arc::ptr_eq(&self.baseline, &app.session.doc)
            && app.session.active_sketch == Some(self.sketch)
            && app.session.active_component == self.component
            && app.session.active_occurrence_path == self.path
            && app.session.pending_moves == self.pending
    }
    fn params(&self, expr: &str) -> serde_json::Value {
        // The first dimension of a sketch scales it rather than distorting it (#1365), unless the
        // Sketch preference is off (#4109).
        let mut params = json!({
            "entities": entities_value(&self.entities),
            "value": expr,
            "scale_sketch": self.scale_sketch,
            "scale_about_origin": self.scale_about_origin,
        });
        if let Some(kind) = self.dimension_type {
            params["type"] = json!(kind);
        }
        if let Some(at) = self.at {
            params["text_at"] = json!([at.x, at.y]);
        }
        if let Some(diameter) = self.radial_diameter {
            params["type"] = json!(if diameter { "diameter" } else { "radius" });
        }
        if let Some(orientation) = self.measures.api_value() {
            params["orientation"] = json!(orientation);
        }
        previous_axis(self.sketch, &self.entities, &mut params);
        ellipse_as_before(self.half_axes, &mut params);
        with_far(&self.far, &mut params);
        if self.allow_flip {
            params["allow_flip"] = json!(true);
        }
        params
    }
    fn evaluate(&self, app: &SolveApp, expr: &str) -> Result<solidcraft_engine::Session, String> {
        let mut scratch = app.session.scratch();
        let params = self.params(expr);
        let result = scratch.execute("sketch.dimension", &params).map_err(|e| shown_error("sketch.dimension", &e.to_string()))?;
        remember_axis(self.sketch, &self.entities, &params, &result);
        let param = result.get("param").and_then(serde_json::Value::as_str).ok_or("The dimension value is unavailable")?;
        let state = crate::open_meshing::session_world(&scratch);
        let solved = state.sketch(self.sketch).ok_or("The dimension sketch is unavailable")?;
        if !solved.report.ok() {
            return Err("That value conflicts with the sketch constraints".into());
        }
        if let Some(kind) = solved.sketch.constraints.iter().find(|c| c.param.as_deref() == Some(param)).map(|c| &c.kind)
            && !kind.is_angle()
            && let Some(value) = kind.value()
        {
            let allows_zero = matches!(
                kind,
                ConstraintKind::Distance { .. }
                    | ConstraintKind::DistanceX { .. }
                    | ConstraintKind::DistanceY { .. }
                    | ConstraintKind::PointLineDistance { .. }
            );
            if !value.is_finite() || value < 0.0 || (!allows_zero && value <= 0.0) {
                return Err(if allows_zero { "Enter a non-negative dimension" } else { "Enter a dimension greater than zero" }.into());
            }
        }
        Ok(scratch)
    }
}

/// A command's error as the value box and the status line show it: the command's label instead
/// of its id, and without the `value:` field tag, since the box is the value
/// ("Sketch Dimension: `mm` is a unit name, so it cannot be a parameter name").
fn shown_error(id: &str, e: &str) -> String {
    let label = solidcraft_ui_text::tr_command(id, crate::command_label(id));
    crate::friendly_error(id, e).replacen(&format!("{label}: value: "), &format!("{label}: "), 1)
}

/// The Dimension tool ends, or drops what it was dimensioning: where its picks were clicked goes
/// too, so that a later dimension of the same curves does not take their side from here.
pub fn cancel() {
    close_live();
    PICKED_AT.with(|picked| picked.borrow_mut().clear());
}

/// Close the value box of a dimension being made; the tool keeps its picks.
pub(crate) fn close_live() {
    EDIT.with(|edit| *edit.borrow_mut() = None);
    name_prompt::close_alone();
    PLACEMENT.with(|preview| *preview.borrow_mut() = None);
    RADIAL_MODE.with(|mode| mode.set(None));
    CONSUMED_OUTSIDE_PRESS.set(None);
    MENU_OVER_PLACEMENT.set(false);
    PAD_AT.set(None);
    PALETTE_ORIENTATION_RECTS.with(|r| r.borrow_mut().clear());
    PALETTE_ORIENTATION_ROW.with(|r| r.set(None));
    window::forget();
    AXIS.with(|axis| *axis.borrow_mut() = None);
    // A value drag under way ends with the tool: the press must not go on moving the value
    // once Escape or another tool has taken it (#29994 review).
    drag_end();
}

std::thread_local! {
    /// The window whose press accepted the open value editor (`accept_outside_click`): that
    /// press is the editor's until Primary is up in that window. Another window's idle frame
    /// does not retire it (#29997 review).
    static CONSUMED_OUTSIDE_PRESS: std::cell::Cell<Option<egui::ViewportId>> = const { std::cell::Cell::new(None) };
    /// The view's right-click menu is open over the value box of a dimension being placed on a
    /// circle or arc (decided as the box is drawn, before it takes its edit out of `EDIT`): the
    /// box stays open under the menu, and the menu has the pointer and Esc (#26649).
    static MENU_OVER_PLACEMENT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Whether the press held in window `viewport` is the one that accepted the value editor there.
/// A press of another window is not (#29997 review).
pub(crate) fn consumed_outside_press(viewport: egui::ViewportId) -> bool {
    CONSUMED_OUTSIDE_PRESS.get() == Some(viewport)
}

/// Primary is up in `viewport` with no new press: the accepting press made there has ended.
pub(crate) fn clear_consumed_outside_press(viewport: egui::ViewportId) {
    if CONSUMED_OUTSIDE_PRESS.get() == Some(viewport) {
        CONSUMED_OUTSIDE_PRESS.set(None);
    }
}

/// Accept the open dimension editor on a left-click outside in the viewport (`e.live.is_none()`).
/// Returns true if the click was consumed by accepting (or releasing a press that accepted).
/// The release that ends the accepting press is consumed only in the window of that press: a
/// click in another window is a click of its own (#29997 review).
pub fn accept_outside_click(app: &mut SolveApp, viewport: egui::ViewportId) -> bool {
    if consumed_outside_press(viewport) {
        CONSUMED_OUTSIDE_PRESS.set(None);
        return true;
    }
    // The name prompt answers with its own buttons and keys: a click in the view does nothing.
    if naming() {
        return true;
    }
    let ready = EDIT.with(|edit| edit.borrow().as_ref().is_some_and(|e| e.live.is_none()));
    if !ready {
        return false;
    }
    let Some(mut edit) = EDIT.with(|edit| edit.borrow_mut().take()) else {
        return false;
    };
    edit.pending = None;
    edit.fresh = FRESH;
    settle(app, edit, Some(true), false);
    true
}

/// With Draw ellipses with their axes off, D on an ellipse gives its minor radius wherever
/// the text is, as before half-axes (`sketch.dimension`'s `half_axes`).
pub(crate) fn ellipse_as_before(half_axes: bool, params: &mut serde_json::Value) {
    if !half_axes {
        params["half_axes"] = json!(false);
    }
}

/// Only an explicitly marked dimension reads as a ratio. An existing angle can have
/// exactly the same formula, and an inline definition can refer to a named angle.
pub(crate) fn taper_ratio(
    doc: &solidcraft_engine::doc::Document,
    sk: &solidcraft_engine::sketch::Sketch,
    id: &str,
    expr: Option<&str>,
) -> Option<String> {
    if !sk.diametral_tapers.contains(id) {
        return None;
    }
    let expr = without_formula_marker(expr?).trim();
    diametral_taper_ratio(expr).or_else(|| diametral_taper_ratio(&doc.param(expr)?.expr))
}

/// A reversed taper turns clockwise. Draw its small arc counterclockwise from the
/// other line, keeping the extension lines in the same order as the arc's ends.
pub(crate) fn reversed_taper(k: &ConstraintKind, ratio: Option<&str>) -> Option<ConstraintKind> {
    if let ConstraintKind::Angle { a, b, value, flip } = *k
        && value < 0.0
        && ratio.is_some()
    {
        return Some(ConstraintKind::Angle { a: b, b: a, value: -value, flip });
    }
    None
}

/// How a dimension is drawn: with Draw ellipses with their axes off, a radius on an ellipse
/// is drawn as a radius, as before, instead of to its minor axis end. `text` is the stored text
/// position: an angle's arc goes in the sector of its value that the text sits in.
pub(crate) fn shown_frame(half_axes: bool, sk: &solidcraft_engine::sketch::Sketch, k: &ConstraintKind, text: Option<Vec2>) -> Option<DimFrame> {
    dim_frame_at(sk, k, text).map(|frame| frame_as_drawn(half_axes, frame))
}

/// `frame` as [`shown_frame`] draws it.
fn frame_as_drawn(half_axes: bool, frame: DimFrame) -> DimFrame {
    match frame {
        DimFrame::HalfAxis { center, len, .. } if !half_axes => DimFrame::Radial { center, radius: len, diameter: false, arc: None },
        frame => frame,
    }
}

/// Near the boundary between an ellipse's two half-axes, a dimension being placed keeps the
/// one it had (`sketch.dimension`'s `previous_axis`), so the preview does not flip.
fn previous_axis(sketch: u64, entities: &[String], params: &mut serde_json::Value) {
    AXIS.with(|axis| {
        if let Some((in_sketch, picked, axis)) = axis.borrow().as_ref()
            && *in_sketch == sketch
            && picked.as_slice() == entities
        {
            params["previous_axis"] = json!(axis);
        }
    });
}

/// Only a draft whose text was placed chose its half-axis; one without text is the minor one
/// by default and would bias the first placement.
fn remember_axis(sketch: u64, entities: &[String], params: &serde_json::Value, result: &serde_json::Value) {
    if params.get("text_at").is_some()
        && let Some(chosen) = result.get("axis").and_then(serde_json::Value::as_str)
    {
        AXIS.with(|axis| *axis.borrow_mut() = Some((sketch, entities.to_vec(), chosen.to_string())));
    }
}

/// Infer the measured value through the same command as scripts, without creating a real
/// parameter or an undo entry. Only accepting the editor executes the command on the design.
/// A driven dimension has no value to accept, so it is added at once.
pub fn begin_dimension(app: &mut SolveApp, entities: Vec<String>, at: Vec2, orientation: DimensionOrientation) -> Result<(), String> {
    let radial = RADIAL_MODE.with(std::cell::Cell::get);
    let (param, expr, draft) = dimension_draft(app, entities, Some(at), orientation, radial)?;
    if draft.driven {
        PLACEMENT.with(|preview| *preview.borrow_mut() = None);
        RADIAL_MODE.with(|mode| mode.set(None));
        let mut params = json!({"entities": entities_value(&draft.entities), "text_at": [at.x, at.y], "driven": true});
        // Added at once, so where Automatic placement showed it is where it goes (#29994), but
        // only a spot chosen for this very dimension, and for an angle in the sector clicked: a
        // click in another sector, handled before the preview is laid out again, has the same
        // key, and the opposite sector of two lines can have the same kind (two right angles),
        // so the previous sector's spot would make the command measure that sector (#29997
        // review). A length clicked on the other side of its line from where the pointer was
        // when the spot was chosen, before the preview caught up, takes the click's side too; a
        // click where the pointer stood keeps the spot, even one across the line from it. One
        // with no frame yet in the sketch (between midpoints the command adds) keeps the spot the
        // preview showed.
        let in_clicked_sector = |kind: &ConstraintKind, stored: Vec2, pointer: Vec2| {
            let angle = matches!(kind, ConstraintKind::Angle { .. });
            let Some(frame) = unsolved_frame(app, kind) else { return !angle };
            let clicked = solidcraft_engine::sketch::encode_text(&frame, at);
            if angle {
                keeps_sector(kind, unsolved_sector(app, kind, clicked), stored)
            } else {
                clicked_on_the_previewed_side(&frame, clicked, pointer)
            }
        };
        if let Some(kind) = draft.kind(&param) {
            middle_spot_follows_click(app, &param, &draft, &kind, at);
        }
        if draft.kind(&param).is_some_and(|kind| auto_spot_is_for(&param, &kind, |stored, pointer| in_clicked_sector(&kind, stored, pointer))) {
            apply_auto_spot(&param, &mut params, |k| unsolved_frame(app, k));
        }
        if let Some(diameter) = draft.radial_diameter {
            params["type"] = json!(if diameter { "diameter" } else { "radius" });
        }
        if let Some(orientation) = draft.measures.api_value() {
            params["orientation"] = json!(orientation);
        }
        previous_axis(draft.sketch, &draft.entities, &mut params);
        ellipse_as_before(draft.half_axes, &mut params);
        with_far(&draft.far, &mut params);
        if let Some(name) = name_prompt::automatic(app, draft.kind(&param).as_ref()) {
            params["name"] = json!(name);
        }
        AXIS.with(|axis| *axis.borrow_mut() = None);
        PICKED_AT.with(|picked| picked.borrow_mut().clear());
        let on_text = draft.entities.iter().any(|entity| is_text_entity(app, draft.sketch, entity));
        let added = app.run("sketch.dimension", params)?;
        if on_text {
            app.set_status(tr!("sketch.dimension_added_driven_text"), false);
        } else {
            app.set_status(tr!("sketch.dimension_added_driven"), false);
            if let Some(id) = added["created"]["dimensions"].get(0).and_then(|id| id.as_str()) {
                app.notice_frame.driving = DrivingOffer::for_placement(app, id.to_owned());
            }
        }
        return Ok(());
    }
    open_draft(param, expr, draft);
    Ok(())
}

/// The new reference can take over from one dimension, while this placement notice
/// and the sketch that produced it are still current.
pub(crate) struct DrivingOffer {
    status: u64,
    session: u64,
    revision: u64,
    sketch: u64,
    new: String,
    old: String,
    pub(crate) name: String,
}

impl DrivingOffer {
    fn for_placement(app: &SolveApp, new: String) -> Option<Self> {
        use solidcraft_engine::{
            doc::{ParamUser, expr},
            sketch::{CONSISTENT, determined_by},
        };

        let session = &app.session;
        let sketch = crate::sketch_view::active_sketch(app)?;
        let state = crate::open_meshing::session_world(session);
        let mut sk = state.sketch(sketch)?.sketch.clone();
        // The solver omits reference dimensions. Include just this one to ask which
        // equations already hold it, without changing the design.
        let index = sk.constraints.iter().position(|c| c.id == new && c.driven)?;
        let placed = sk.constraints.get_mut(index)?;
        placed.driven = false;
        let measure = placed.kind.name();
        let value = placed.kind.value()?;
        let mut drivers = determined_by(&sk, index).into_iter().filter_map(|i| sk.constraints.get(i)).filter(|c| !c.driven && c.kind.is_dimension());
        let old = drivers.next()?;
        let difference = (old.kind.value()? - value).abs();
        if drivers.next().is_some() || old.kind.name() != measure || !difference.is_finite() || difference > CONSISTENT {
            return None;
        }
        // Turning a value into a measurement must not discard a formula or break
        // another use of its parameter, including a configuration that sets it.
        let name = old.param.as_ref()?;
        let param = session.doc.param(name)?;
        if !param.model
            || !param.comment.is_empty()
            || !expr::is_literal(&param.expr)
            || session
                .doc
                .param_users(name)
                .iter()
                .any(|user| !matches!(user, ParamUser::Dimension { feature, constraint, .. } if *feature == sketch && constraint == &old.id))
        {
            return None;
        }
        let offer = Self {
            status: app.notice_frame.status_revision,
            session: session.uid,
            revision: session.revision,
            sketch,
            new,
            old: old.id.clone(),
            name: name.clone(),
        };
        // Another constraint or a closed group may still hold the dimension.
        let mut scratch = session.scratch();
        for params in offer.toggles() {
            scratch.execute("sketch.toggle_driven", &params).ok()?;
        }
        Some(offer)
    }

    fn toggles(&self) -> [serde_json::Value; 2] {
        [json!({"constraint": self.old, "driven": true, "name": self.name}), json!({"constraint": self.new, "driven": false})]
    }

    pub(crate) fn current(app: &SolveApp) -> Option<&Self> {
        app.notice_frame.driving.as_ref().filter(|o| {
            app.status.is_some()
                && app.notice_frame.status_revision == o.status
                && app.session.uid == o.session
                && app.session.revision == o.revision
                && crate::sketch_view::active_sketch(app) == Some(o.sketch)
                && app.session.history_part().is_none()
                && app.tool.as_ref().map_or_else(|| !editing(), |tool| tool_reaches_existing(app, tool))
        })
    }

    pub(crate) fn accept(app: &mut SolveApp) -> Result<(), String> {
        let Some(offer) = Self::current(app) else { return Ok(()) };
        let toggles = offer.toggles();
        let new = offer.new.clone();
        let sketch = offer.sketch;
        app.status = None;
        let start = crate::undo_merge::GestureStart::of(&app.session.undo);
        let checkpoint = app.run("edit.checkpoint", json!({"internal":true}))?["checkpoint"].clone();
        for params in toggles {
            if let Err(error) = app.run("sketch.toggle_driven", params) {
                app.run("edit.restore_checkpoint", json!({"checkpoint":checkpoint}))?;
                return Err(error);
            }
        }
        app.run("edit.restore_checkpoint", json!({"checkpoint":checkpoint, "forget":true}))?;
        start.fold(&mut app.session.undo);
        if let Some(param) = app.session.doc.sketch(sketch).ok().and_then(|sk| sk.constraints.iter().find(|c| c.id == new)?.param.as_deref()) {
            edit_param(app, param);
        }
        Ok(())
    }
}

fn open_draft(param: String, expr: String, draft: DimensionDraft) {
    EDIT.with(|edit| {
        *edit.borrow_mut() = Some(Edit {
            param,
            expr,
            at: None,
            fresh: FRESH,
            wait: 10,
            draft: Some(draft),
            live: None,
            selection: None,
            owned: false,
            typed: false,
            shown: None,
            pending: None,
            caret: None,
            sketch: None,
            driven: None,
            params: Default::default(),
            sheet: None,
            create_variable: None,
            flip: None,
            opened: next_opened(),
            naming: None,
            show_when_hidden: false,
        })
    });
    PLACEMENT.with(|preview| *preview.borrow_mut() = None);
}

/// Type-first creation: the picks determine a dimension, so its value takes the keyboard at
/// once (D, click a line, type). The text follows the pointer; a click pins it, Enter places
/// it. Midpoint pairs and dimensions that would only be driven keep the place-first flow:
/// the pointer chooses the orientation, and a click places the text before entering a value.
pub fn begin_live(app: &mut SolveApp, entities: Vec<String>, pointer: Option<Pos2>, orientation: DimensionOrientation) -> Result<bool, String> {
    // The value window opens on placed text (`window`): a window following the pointer could
    // not be reached.
    if window::on(app) {
        return Ok(false);
    }
    // A midpoint pair chooses its orientation and text position before entering a value.
    // This also permits switching freely between driving and reference spans.
    let midpoint_pair = entities.len() == 2 && entities.iter().all(|id| id.starts_with("mid:"));
    RADIAL_MODE.with(|mode| mode.set(None));
    let (param, expr, draft) = dimension_draft(app, entities, None, orientation, None)?;
    if draft.driven || midpoint_pair {
        return Ok(false);
    }
    let live = Some(Live { origin: pointer, moved: false, typed: false });
    EDIT.with(|edit| {
        *edit.borrow_mut() = Some(Edit {
            param,
            expr,
            at: None,
            fresh: FRESH,
            wait: 10,
            draft: Some(draft),
            live,
            selection: None,
            owned: false,
            typed: false,
            shown: None,
            pending: None,
            caret: None,
            sketch: None,
            driven: None,
            params: Default::default(),
            sheet: None,
            create_variable: None,
            flip: None,
            opened: next_opened(),
            naming: None,
            show_when_hidden: false,
        })
    });
    PLACEMENT.with(|preview| *preview.borrow_mut() = None);
    Ok(true)
}

/// The type-first value is open: Some(whether anything was typed into it yet).
pub fn live() -> Option<bool> {
    EDIT.with(|edit| edit.borrow().as_ref().and_then(|e| e.live.map(|l| l.typed)))
}

/// A click while the type-first value is open places its text there; the value keeps the
/// keyboard (and what was typed).
pub fn pin(app: &SolveApp, at: Vec2) {
    EDIT.with(|edit| {
        let mut edit = edit.borrow_mut();
        // A click while the name prompt is open is for the prompt, not to place the text.
        let Some(e) = edit.as_mut().filter(|e| e.naming.is_none()) else { return };
        let Some(live) = e.live else { return };
        move_text(app, e, at);
        e.live = None;
        // An untouched value stays selected, so typing still replaces it.
        e.fresh = if live.typed { FRESH - 1 } else { FRESH };
    });
}

/// Move a draft's text to `at`. Where the text goes can change what the dimension measures
/// (two points or a slanted line: across from them the distance between them, pulled past an
/// end up or down the horizontal one, sideways the vertical one), so a value nothing was typed into yet
/// becomes what the new dimension measures; carrying the old one over would preview, and on
/// Enter apply, the aligned length as a horizontal or vertical span, moving the picked points.
fn move_text(app: &SolveApp, e: &mut Edit, at: Vec2) {
    let typed = e.live.is_none_or(|l| l.typed);
    let Some(draft) = e.draft.as_mut() else { return };
    let orientation = draft.orientation;
    if !typed
        && let Ok((param, expr, redone)) = dimension_draft(app, draft.entities.clone(), Some(at), orientation, draft.radial_diameter)
        && !redone.driven
    {
        if expr != e.expr {
            // Keep the new value selected, so typing still replaces it.
            e.fresh = FRESH;
            e.owned = false;
        }
        (e.param, e.expr, *draft) = (param, expr, redone);
        return;
    }
    draft.at = Some(at);
    choose_again(app, draft);
    let expr = e.expr.clone();
    reevaluate(app, draft, &expr);
}

/// Where a draft's text or orientation changed under a typed value: which edge of a circle the
/// clicks pick, and along which axis, is chosen again. The value stays.
fn choose_again(app: &SolveApp, draft: &mut DimensionDraft) {
    draft.measures = draft.orientation;
    if let Ok((_, _, again)) = dimension_draft(app, draft.entities.clone(), draft.at, draft.orientation, draft.radial_diameter) {
        (draft.measures, draft.far) = (again.measures, again.far);
    }
}

fn reevaluate(app: &SolveApp, draft: &mut DimensionDraft, expr: &str) {
    draft.checked_expr = expr.to_string();
    match draft.evaluate(app, expr) {
        Ok(scratch) => {
            draft.preview = crate::open_meshing::session_world(&scratch);
            draft.solve = next_solve();
            draft.preview_doc = scratch.doc.clone();
            draft.error = None;
        }
        Err(error) => draft.error = Some(error),
    }
}

/// Whether `entity` is a point or a curve of a text in sketch `sketch`. A text's letters are
/// fixed: the text is placed by its start point in Edit Text, so a dimension on them can only
/// measure them (#22117).
fn is_text_entity(app: &SolveApp, sketch: u64, entity: &str) -> bool {
    let Ok(sk) = app.session.doc.sketch(sketch) else { return false };
    let link = match sk.curve_index(entity) {
        Some(c) => sk.curves.get(c).and_then(|c| c.link.as_deref()),
        None => sk.resolve_point(entity).and_then(|q| sk.points.get(q)).and_then(|p| p.link.as_deref()),
    };
    link.and_then(|l| sk.link(l)).is_some_and(|l| l.kind == solidcraft_engine::sketch::LinkKind::Text)
}

/// The entities a dimension measures, as the command takes them: a sketch entity by its id, a
/// model edge or vertex by its reference (#7912), read back from the pick's text as the
/// constraint tools do (#6348).
fn entities_value(entities: &[String]) -> serde_json::Value {
    serde_json::Value::Array(
        entities
            .iter()
            .map(|entity| serde_json::from_str(entity).ok().filter(serde_json::Value::is_object).unwrap_or_else(|| json!(entity)))
            .collect(),
    )
}

fn dimension_draft(
    app: &SolveApp,
    entities: Vec<String>,
    at: Option<Vec2>,
    orientation: DimensionOrientation,
    radial_diameter: Option<bool>,
) -> Result<(String, String, DimensionDraft), String> {
    let sketch = app.session.active_sketch.ok_or("Edit a sketch to add a dimension")?;
    if entities.is_empty() || entities.len() > 2 || at.is_some_and(|at| !at.x.is_finite() || !at.y.is_finite()) {
        return Err("Pick one edge or two endpoints, then place the dimension".into());
    }
    let radial_diameter = radial_curve_default(app, &entities).and(radial_diameter);
    // A dimension the sketch can't take (it would over-constrain it) becomes a driven one,
    // which only measures; when that fails too, the first refusal is the one to report.
    draft_of(app, sketch, &entities, at, orientation, false, radial_diameter)
        .or_else(|error| draft_of(app, sketch, &entities, at, orientation, true, radial_diameter).map_err(|_| error))
}

/// Default radial representation when `entities` is a single circle (`Some(true)` = diameter)
/// or arc (`Some(false)` = radius), or a point or parallel line dimensioned to a reference line
/// ([`about_axis_default`]); `None` for any other selection.
fn radial_curve_default(app: &SolveApp, entities: &[String]) -> Option<bool> {
    if let [a, b] = entities {
        return about_axis_default(app, a, b);
    }
    let [id] = entities else { return None };
    let sid = app.session.active_sketch?;
    let state = crate::open_meshing::session_world(&app.session);
    let ss = state.sketch(sid)?;
    let ci = ss.sketch.curve_index(id)?;
    match ss.sketch.curves.get(ci)?.kind {
        solidcraft_engine::sketch::CurveKind::Circle { .. } => Some(true),
        solidcraft_engine::sketch::CurveKind::Arc { .. } => Some(false),
        _ => None,
    }
}

/// A point, or a line parallel to it, dimensioned to a centerline, a construction line or an
/// origin or sketch axis: the distance a revolve turns into a diameter (#29334). `Some(true)` when
/// it is placed as a diameter by default (to a centerline, as `sketch.dimension` does), else
/// `Some(false)`; `None` for any other pair. The references are those Toggle Radius / Diameter
/// takes (#20660).
fn about_axis_default(app: &SolveApp, a: &str, b: &str) -> Option<bool> {
    use solidcraft_engine::sketch::{CurveKind, LinkSource};
    let sid = app.session.active_sketch?;
    let state = crate::open_meshing::session_world(&app.session);
    let sk = &state.sketch(sid)?.sketch;
    let line = |id: &str| sk.curve_index(id).and_then(|i| sk.curves.get(i)).filter(|c| matches!(c.kind, CurveKind::Line { .. }));
    let reference = |id: &str| {
        line(id).filter(|c| {
            c.construction
                || c.centerline
                || c.link
                    .as_deref()
                    .and_then(|k| sk.link(k))
                    .is_some_and(|k| matches!(k.source, LinkSource::Axis { .. } | LinkSource::SketchAxis { .. }))
        })
    };
    let parallel = |r: &str, o: &str| {
        let mut input = crate::selection::SelInput::new("", crate::selection::CURVES, true);
        input.items = [r, o].iter().map(|id| solidcraft_engine::Sel::SketchCurve { id: (*id).to_owned(), sketch: None }).collect();
        crate::sketch_modify_ui::picks_two_parallel_lines(app, &[input])
    };
    [(a, b), (b, a)].into_iter().find_map(|(r, o)| {
        let c = reference(r)?;
        (sk.resolve_point(o).is_some() || line(o).is_some() && parallel(r, o)).then_some(c.centerline)
    })
}

/// If `curve_id` is a circle, arc or curvature-continuous round of `sk` with **exactly one** `Radius` or `Diameter`
/// constraint, return that constraint's id. Zero or multiple radial dimensions return `None`.
pub(crate) fn single_radial_dimension(sk: &solidcraft_engine::sketch::Sketch, curve_id: &str) -> Option<String> {
    let curve_idx = sk.curve_index(curve_id)?;
    if !sk.curves.get(curve_idx)?.kind.is_round() {
        return None;
    }
    let mut matches = sk.constraints.iter().filter_map(|k| match k.kind {
        ConstraintKind::Radius { c, .. } | ConstraintKind::Diameter { c, .. } if c == curve_idx => Some(k.id.as_str()),
        _ => None,
    });
    let only = matches.next()?;
    matches.next().is_none().then(|| only.to_string())
}

/// While placing a dimension on a single circle or arc, return `Some(is_diameter)` for its
/// current radius/diameter mode; `None` when not placing a radial dimension.
pub(crate) fn placing_radial(app: &SolveApp) -> Option<bool> {
    let edit_radial = EDIT.with(|edit| {
        let edit = edit.borrow();
        let e = edit.as_ref()?;
        let draft = e.draft.as_ref()?;
        let default = radial_curve_default(app, &draft.entities)?;
        Some(draft.radial_diameter.unwrap_or(default))
    });
    if edit_radial.is_some() {
        return edit_radial;
    }
    let tool = app.tool.as_ref().filter(|t| t.kind == crate::tools::Kind::Dimension)?;
    let default = radial_curve_default(app, &tool.picks)?;
    Some(RADIAL_MODE.with(std::cell::Cell::get).unwrap_or(default))
}

pub(super) fn toggle_radial_in_edit(app: &SolveApp, e: &mut Edit) -> bool {
    let Some(draft) = e.draft.as_ref() else { return false };
    let Some(default) = radial_curve_default(app, &draft.entities) else { return false };
    let next = !draft.radial_diameter.unwrap_or(default);
    RADIAL_MODE.with(|mode| mode.set(Some(next)));
    let entities = draft.entities.clone();
    let at = draft.at;
    let orientation = draft.orientation;
    let Ok((param, expr, mut redone)) = dimension_draft(app, entities, at, orientation, Some(next)) else {
        return false;
    };
    e.param = param;
    if e.typed {
        let typed = e.expr.clone();
        reevaluate(app, &mut redone, &typed);
    } else {
        e.expr = expr;
        e.owned = false;
    }
    e.fresh = FRESH;
    e.draft = Some(redone);
    PLACEMENT.with(|preview| *preview.borrow_mut() = None);
    true
}

/// Toggle between radius and diameter while placing a radial dimension (`sketch.dimension`).
pub(crate) fn toggle_radial_placement(app: &mut SolveApp) -> bool {
    let toggled = EDIT.with(|edit| {
        let mut edit = edit.borrow_mut();
        let Some(e) = edit.as_mut() else { return false };
        toggle_radial_in_edit(app, e)
    });
    if toggled {
        return true;
    }
    let Some(tool) = app.tool.as_ref().filter(|t| t.kind == crate::tools::Kind::Dimension) else {
        return false;
    };
    let Some(default) = radial_curve_default(app, &tool.picks) else {
        return false;
    };
    let next = !RADIAL_MODE.with(std::cell::Cell::get).unwrap_or(default);
    RADIAL_MODE.with(|mode| mode.set(Some(next)));
    PLACEMENT.with(|preview| *preview.borrow_mut() = None);
    true
}

fn two_line_angle(doc: &solidcraft_engine::doc::Document, sketch: Option<u64>, param: &str) -> bool {
    sketch
        .and_then(|id| doc.sketch(id).ok())
        .is_some_and(|sk| sk.constraints.iter().any(|c| c.param.as_deref() == Some(param) && matches!(c.kind, ConstraintKind::Angle { .. })))
}

/// Keep the ratio editable in the sketch, including when its dimensions are shown over the model.
fn editor_expression(app: &SolveApp, sketch: Option<u64>, param: &str) -> Option<String> {
    let doc = &app.session.doc;
    let expr = &doc.param(param)?.expr;
    if let Some(sk) = sketch.and_then(|id| doc.sketch(id).ok())
        && let Some(c) = sk.constraints.iter().find(|c| c.param.as_deref() == Some(param))
        && let Some(ratio) = taper_ratio(doc, sk, &c.id, Some(expr))
    {
        let expr = without_formula_marker(expr).trim();
        return Some(if doc.param(expr).is_some() { format!("{expr} = {ratio}") } else { ratio });
    }
    Some(saved_reading(doc, param, expr))
}

/// A length saved with no unit is in its parameter's unit, but Enter reads the box in the design's
/// unit: where that could change the value, the box says which unit it is.
fn saved_reading(doc: &solidcraft_engine::doc::Document, param: &str, expr: &str) -> String {
    use solidcraft_engine::doc::expr::{Kind, is_bare_number, unit_info};
    let saved = doc.param(param).map(|p| p.unit.trim()).filter(|u| unit_info(u).is_some_and(|(k, _)| k == Kind::Length));
    // A leading `=` is saved with the value, and can't go into the brackets.
    let value = without_formula_marker(expr).trim();
    match saved {
        Some(unit) if crate::length_input::expression(doc, value, Kind::Length) != value => {
            if is_bare_number(value) {
                format!("{value} {unit}")
            } else {
                format!("({value}) * 1 {unit}")
            }
        }
        _ => expr.to_string(),
    }
}

fn taper_hint(ui: &mut egui::Ui, app: &SolveApp, e: &Edit) {
    let available = match &e.draft {
        Some(d) => two_line_angle(&d.preview_doc, Some(d.sketch), &e.param),
        None => e.sheet.is_none() && two_line_angle(&app.session.doc, e.sketch.or(app.session.active_sketch), &e.param),
    };
    if available {
        crate::ui_kit::text(ui, tr!("dialog.taper_hint"), crate::ui_kit::Text::Note("taper_hint"));
    }
}

/// Unmistakable `"R"` or `"⌀"` indicator for the editor when editing or placing a radial or
/// linear-diameter dimension; `None` for lengths, angles, or ellipse half-axes.
pub(super) fn radial_prefix(app: &SolveApp, e: &Edit) -> Option<&'static str> {
    if e.sheet.is_some() {
        return None;
    }
    let kind_for = |sk: &solidcraft_engine::sketch::Sketch, half_axes: bool| {
        let c = sk.constraints.iter().find(|c| {
            e.driven.as_deref().is_some_and(|id| c.id == id) || c.param.as_deref() == Some(e.param.as_str()) || (c.driven && c.id == e.param)
        })?;
        match c.kind {
            ConstraintKind::Radius { .. } if !matches!(shown_frame(half_axes, sk, &c.kind, None), Some(DimFrame::HalfAxis { .. })) => Some("R"),
            ConstraintKind::Diameter { .. } | ConstraintKind::LinearDiameter { .. } => Some(DIAMETER_SIGN),
            _ => None,
        }
    };
    if let Some(draft) = &e.draft {
        let ss = draft.preview.sketch(draft.sketch)?;
        return kind_for(&ss.sketch, draft.half_axes);
    }
    let sid = e.sketch.or(app.session.active_sketch)?;
    let st = crate::open_meshing::session_world(&app.session);
    let ss = st.sketch(sid)?;
    kind_for(&ss.sketch, app.preferences.ellipse_axes)
}

#[cfg(test)]
pub(crate) fn current_radial_prefix(app: &SolveApp) -> Option<&'static str> {
    EDIT.with(|edit| edit.borrow().as_ref().and_then(|e| radial_prefix(app, e)))
}

/// The draft of one dimension: its parameter (for a driven one, its constraint id, since it
/// has no parameter), the parameter's expression, and the scratch session it was added in.
fn draft_of(
    app: &SolveApp,
    sketch: u64,
    entities: &[String],
    at: Option<Vec2>,
    orientation: DimensionOrientation,
    driven: bool,
    radial_diameter: Option<bool>,
) -> Result<(String, String, DimensionDraft), String> {
    draft_of_kind(app, sketch, entities, at, orientation, driven, radial_diameter, None)
}

#[allow(clippy::too_many_arguments)]
fn draft_of_kind(
    app: &SolveApp,
    sketch: u64,
    entities: &[String],
    at: Option<Vec2>,
    orientation: DimensionOrientation,
    driven: bool,
    radial_diameter: Option<bool>,
    dimension_type: Option<&'static str>,
) -> Result<(String, String, DimensionDraft), String> {
    let mut scratch = app.session.scratch();
    let mut params = json!({"entities": entities_value(entities), "driven": driven});
    if let Some(kind) = dimension_type {
        params["type"] = json!(kind);
    }
    if let Some(at) = at {
        params["text_at"] = json!([at.x, at.y]);
    }
    if let Some(diameter) = radial_diameter {
        params["type"] = json!(if diameter { "diameter" } else { "radius" });
    }
    if let Some(orientation) = orientation.api_value() {
        params["orientation"] = json!(orientation);
    }
    previous_axis(sketch, entities, &mut params);
    ellipse_as_before(app.preferences.ellipse_axes, &mut params);
    let picks = Picks::of(app, sketch, entities);
    let mut far = picks.far(LinearAxis::Aligned);
    with_far(&far, &mut params);
    let mut result = match scratch.execute("sketch.dimension", &params) {
        Ok(result) => result,
        // The sketch may already determine the near edge of a circle and not the far one that
        // was clicked (a point on the circle: 0 and the diameter). A reference dimension tells
        // which point and circle the picks are, and the clicked edge is tried below.
        Err(refused) => {
            let mut reference = app.session.scratch();
            let mut measured = params.clone();
            measured["driven"] = json!(true);
            match reference.execute("sketch.dimension", &measured) {
                Ok(result) if !driven && point_circle_choice(app, &reference, sketch, &picks, at, orientation).is_some() => {
                    scratch = reference;
                    result
                }
                _ => return Err(refused.to_string()),
            }
        }
    };
    // Along x or y, a circle's edge is the one on the side of its centre the click was on (its
    // leftmost or rightmost, lowest or highest point), not the half that faces the other circle.
    // Where that picks other edges, the dimension is made again with them, kept when it still
    // measures along that axis.
    if let Some(axis) = circles_axis_of(app, &scratch, sketch, at, orientation) {
        let along = picks.far(axis);
        if along != far {
            let mut again = app.session.scratch();
            let mut redone = params.clone();
            if let Some(p) = redone.as_object_mut() {
                p.remove("far");
            }
            with_far(&along, &mut redone);
            if let Ok(r) = again.execute("sketch.dimension", &redone)
                && new_circles_kind(app, &again, sketch)
                    .is_some_and(|k| matches!(k, ConstraintKind::CircleCircleDistance { axis: a, .. } if a == axis))
            {
                (scratch, result, params, far) = (again, r, redone, along);
            }
        }
    }
    let mut measures = orientation;
    // From a point, the first try tells which point and circle the picks are. The clicked edge
    // and the axis follow from them; where the try took another, the dimension is made again.
    if let Some((edge, axis)) = point_circle_choice(app, &scratch, sketch, &picks, at, orientation) {
        let chosen = match axis {
            LinearAxis::Aligned => DimensionOrientation::Aligned,
            LinearAxis::Horizontal => DimensionOrientation::Horizontal,
            LinearAxis::Vertical => DimensionOrientation::Vertical,
        };
        let mut again = app.session.scratch();
        params["orientation"] = json!(chosen.api_value());
        with_far(&edge, &mut params);
        result = again.execute("sketch.dimension", &params).map_err(|e| e.to_string())?;
        (scratch, far, measures) = (again, edge, chosen);
    }
    remember_axis(sketch, entities, &params, &result);
    let (param, expr) = if driven {
        let before =
            app.session.doc.sketch(sketch).ok().map(|sk| sk.constraints.iter().map(|c| c.id.clone()).collect::<Vec<_>>()).unwrap_or_default();
        let added =
            scratch.doc.sketch(sketch).ok().and_then(|sk| sk.constraints.iter().find(|c| c.driven && !before.contains(&c.id)).map(|c| c.id.clone()));
        (added.ok_or("The driven dimension is unavailable")?, String::new())
    } else {
        let param = result.get("param").and_then(serde_json::Value::as_str).ok_or("This dimension has no editable value")?.to_string();
        let expr = scratch.doc.param(&param).ok_or("The dimension value is unavailable")?.expr.clone();
        (param, expr)
    };
    let draft = DimensionDraft {
        baseline: app.session.doc.clone(),
        sketch,
        component: app.session.active_component,
        path: app.session.active_occurrence_path.clone(),
        pending: app.session.pending_moves.clone(),
        entities: entities.to_vec(),
        dimension_type,
        at,
        checked_expr: expr.clone(),
        preview: crate::open_meshing::session_world(&scratch),
        solve: next_solve(),
        preview_doc: scratch.doc.clone(),
        error: None,
        driven,
        half_axes: app.preferences.ellipse_axes,
        scale_sketch: app.preferences.first_dimension_scales,
        scale_about_origin: app.preferences.first_dimension_scales_about_origin,
        radial_diameter,
        orientation,
        measures,
        far,
        allow_flip: false,
        unflipped_preview: None,
    };
    if !draft.preview.sketch(sketch).is_some_and(|solved| solved.report.ok()) {
        return Err("That dimension conflicts with the sketch constraints".into());
    }
    Ok((param, expr, draft))
}

/// Cache inference at a stationary pointer, including incomplete/unsupported picks.
#[derive(Clone)]
struct Placement {
    baseline: Arc<solidcraft_engine::doc::Document>,
    sketch: Option<u64>,
    component: u64,
    path: Option<Vec<u64>>,
    pending: std::collections::BTreeMap<u64, solidcraft_engine::doc::Mat>,
    entities: Vec<String>,
    at: Vec2,
    radial_diameter: Option<bool>,
    orientation: DimensionOrientation,
    draft: Option<(String, DimensionDraft)>,
}

fn placement_preview(app: &SolveApp) -> Option<(String, DimensionDraft)> {
    let tool = app.tool.as_ref().filter(|t| t.kind == crate::tools::Kind::Dimension && !t.picks.is_empty())?;
    let at = tool.hover.as_ref()?.0;
    let radial_diameter = radial_curve_default(app, &tool.picks).and(RADIAL_MODE.with(std::cell::Cell::get));
    let orientation = tool.dimension_orientation;
    PLACEMENT.with(|preview| {
        let mut preview = preview.borrow_mut();
        let current = preview.as_ref().is_some_and(|p| {
            Arc::ptr_eq(&p.baseline, &app.session.doc)
                && p.sketch == app.session.active_sketch
                && p.component == app.session.active_component
                && p.path == app.session.active_occurrence_path
                && p.pending == app.session.pending_moves
                && p.entities == tool.picks
                && p.at == at
                && p.radial_diameter == radial_diameter
                && p.orientation == orientation
        });
        if !current {
            let draft = dimension_draft(app, tool.picks.clone(), Some(at), orientation, radial_diameter).ok().map(|(param, _, draft)| (param, draft));
            *preview = Some(Placement {
                baseline: app.session.doc.clone(),
                sketch: app.session.active_sketch,
                component: app.session.active_component,
                path: app.session.active_occurrence_path.clone(),
                pending: app.session.pending_moves.clone(),
                entities: tool.picks.clone(),
                at,
                radial_diameter,
                orientation,
                draft,
            });
        }
        preview.as_ref().and_then(|p| p.draft.clone())
    })
}

thread_local! {
    static DRAWN: RefCell<Vec<Drawn>> = const { RefCell::new(Vec::new()) };
    /// `DRAWN` of the other views ([`crate::per_view`]).
    static DRAWN_KEPT: RefCell<crate::per_view::Kept<Drawn>> = const { RefCell::new(crate::per_view::Kept::new()) };
    /// What each view (`View`: its window and canvas, and its tile) drew the last time it
    /// painted: with Model tiles side by side, or two windows, another view paints between a
    /// view's press and its own paint, so `DRAWN` then holds that view's values, not the pressed
    /// one's (#29994).
    static DRAWN_IN: RefCell<Vec<(View, Option<u64>, Vec<Drawn>)>> = const { RefCell::new(Vec::new()) };
    /// What a drag moves: each item and where it was, the undo depth at the start and where the
    /// pointer pressed (sketch, or paper for a drawing's).
    static DRAG: RefCell<Option<Drag>> = const { RefCell::new(None) };
    static EDIT: RefCell<Option<Edit>> = const { RefCell::new(None) };
    /// Solves made for drafts so far: each preview's number, which the sketch scene is keyed on.
    static SOLVES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static PLACEMENT: RefCell<Option<Placement>> = const { RefCell::new(None) };
    /// The half-axis of an ellipse the last placed draft for these picks in this sketch
    /// measured (see `previous_axis`).
    static AXIS: RefCell<Option<(u64, Vec<String>, String)>> = const { RefCell::new(None) };
    /// Where the Dimension tool's curve picks were clicked, in sketch coordinates: on a circle
    /// or arc, the side clicked chooses its near or far edge (#26202).
    static PICKED_AT: RefCell<Vec<(String, Vec2)>> = const { RefCell::new(Vec::new()) };
    /// Value texts of finished sketches' shown dimensions (Show Dimensions), as the model view
    /// drew them last frame: sketch, constraint id, parameter (None: driven), text box.
    static MODEL: RefCell<Vec<ModelDim>> = const { RefCell::new(Vec::new()) };
    /// The same by view (its window and its tile), as `DRAWN_IN` keeps the edited sketch's: a view
    /// reads its pointer before it paints, when `MODEL` holds what the view painted last drew.
    static MODEL_IN: RefCell<Vec<(egui::ViewportId, Option<u64>, Vec<ModelDim>)>> = const { RefCell::new(Vec::new()) };
    /// The view whose values a click, a drag or a menu is about: the one being drawn, or the one drawn
    /// last between frames. None on a sheet or a render, which show no model dimensions.
    static MODEL_VIEW: std::cell::Cell<Option<(egui::ViewportId, Option<u64>)>> = const { std::cell::Cell::new(None) };
    /// The value box of the dimension being placed or typed, as drawn this frame.
    static DRAFT_TEXT: std::cell::Cell<Option<Rect>> = const { std::cell::Cell::new(None) };
    /// The same box when Automatic placement chose it (the Dimension tool's draft, the option
    /// on): only then do the constraint glyphs keep off it (#29997 review). The pointer ring reads
    /// `DRAFT_TEXT` in both modes, as on main.
    static DRAFT_OBSTACLE: std::cell::Cell<Option<Rect>> = const { std::cell::Cell::new(None) };
    /// The Dimension tool panel's Automatic placement checkbox (#29994): a mode of the tool, off
    /// until clicked, and kept for the next time the tool runs, as Project to Surface keeps its
    /// direction.
    static AUTO_PLACE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The spot Automatic placement chose for the dimension being placed, as drawn this frame:
    /// its parameter (or constraint id, when driven), the spot in stored (frame-relative) form,
    /// what the dimension measures, and the orientation it showed.
    static AUTO_SPOT: RefCell<Option<AutoSpot>> = const { RefCell::new(None) };
    /// The curves the open sketch's dimensions kept clear of last ([`curve_lines`]).
    static CURVE_LINES: RefCell<Option<Rc<CurveLines>>> = const { RefCell::new(None) };
    /// How many curves [`curve_lines`] has collected (tests).
    #[cfg(test)]
    static CURVES_COLLECTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The hovered sketch dimension's tooltip text, as drawn this frame (#25276).
    static HOVER_TIP: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Explicit radius (`Some(false)`) or diameter (`Some(true)`) choice while placing a radial
    /// dimension in the Dimension tool (`None` keeps circle=diameter / arc=radius default).
    static RADIAL_MODE: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
    /// Bounds of the Dimension orientation row in the Sketch Palette, with its list while open (#26398).
    static PALETTE_ORIENTATION_RECTS: std::cell::RefCell<Vec<Rect>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The first of `PALETTE_ORIENTATION_RECTS`, the orientation row itself (#26398), apart from
    /// the More header and the Automatic placement row this PR adds.
    static PALETTE_ORIENTATION_ROW: std::cell::Cell<Option<Rect>> = const { std::cell::Cell::new(None) };
}

/// Record the Sketch Palette's orientation row (and its open list) so clicking it does not close an open
/// dimension value box before the click is handled (#26398).
pub(crate) fn set_palette_orientation_rects(row: Option<Rect>, options: Vec<Rect>) {
    PALETTE_ORIENTATION_ROW.with(|r| r.set(row));
    PALETTE_ORIENTATION_RECTS.with(|r| *r.borrow_mut() = row.into_iter().chain(options).collect());
}

/// Whether `pos` lies on the orientation row itself (#26398): a value being typed stays open when
/// the focus leaves it with the pointer resting there, as on main.
fn over_orientation_row(pos: Pos2) -> bool {
    PALETTE_ORIENTATION_ROW.with(|r| r.get().is_some_and(|rect| rect.expand(2.0).contains(pos)))
}

/// Whether `pos` lies on the Sketch Palette's Dimension orientation row or its open list (#26398),
/// or on its Automatic placement row (#29994): a click there leaves a value being typed open.
pub(crate) fn over_orientation_control(pos: Pos2) -> bool {
    PALETTE_ORIENTATION_RECTS.with(|r| r.borrow().iter().any(|rect| rect.expand(2.0).contains(pos)))
}

/// Whether `tool` (the Dimension tool) is choosing or measuring a linear distance whose
/// orientation (`Auto`, `Aligned`, `Horizontal`, `Vertical`) can be picked before placing
/// (#26398). Returns `false` once a non-linear target (a circle or arc alone, an ellipse, a
/// spline, or two lines) is picked. A circle or arc picked with a point or another circle or arc
/// is a linear target: the dimension goes to its edge.
pub(crate) fn supports_orientation(app: &SolveApp, tool: &crate::tools::Tool) -> bool {
    if tool.kind != crate::tools::Kind::Dimension {
        return false;
    }
    if tool.picks.is_empty() {
        return true;
    }
    if tool.picks.len() > 2 {
        return false;
    }
    let Some(sid) = app.session.active_sketch else {
        return false;
    };
    let state = crate::open_meshing::session_world(&app.session);
    let Some(ss) = state.sketch(sid) else {
        return false;
    };
    let sk = &ss.sketch;
    let is_point = |pick: &str| {
        pick.starts_with("mid:")
            || sk.resolve_point(pick).is_some()
            || serde_json::from_str::<serde_json::Value>(pick).ok().is_some_and(|v| v.get("vertex").is_some() || v.get("point").is_some())
    };
    let is_line = |pick: &str| {
        sk.curve_index(pick).is_some_and(|ci| {
            !sk.is_ellipse_axis(ci) && matches!(sk.curves.get(ci).map(|c| &c.kind), Some(solidcraft_engine::sketch::CurveKind::Line { .. }))
        })
    };
    let is_round = |pick: &str| {
        use solidcraft_engine::sketch::CurveKind;
        sk.curve_index(pick).is_some_and(|ci| matches!(sk.curves.get(ci).map(|c| &c.kind), Some(CurveKind::Circle { .. } | CurveKind::Arc { .. })))
    };
    let is_axis_or_model_edge = |pick: &str| {
        matches!(pick, "x" | "y")
            || serde_json::from_str::<serde_json::Value>(pick).ok().is_some_and(|v| ["axis", "edge", "plane"].iter().any(|key| v.get(*key).is_some()))
    };
    match tool.picks.as_slice() {
        [one] => is_point(one) || is_line(one) || is_axis_or_model_edge(one),
        [a, b] => {
            // A circle's own centre, or an arc's own end, gives no distance to its edge.
            let own = |point: &str, curve: &str| {
                let (Some(p), Some(c)) = (sk.resolve_point(point), sk.curve_index(curve)) else { return false };
                sk.curves.get(c).is_some_and(|c| c.kind.point_ids().contains(&p))
            };
            match (is_point(a), is_point(b)) {
                (true, true) => true,
                (true, false) => is_round(b) && !own(a, b),
                (false, true) => is_round(a) && !own(b, a),
                (false, false) => is_round(a) && is_round(b),
            }
        }
        _ => false,
    }
}

/// Active Dimension tool orientation, or `Auto` when no Dimension tool is running.
pub(crate) fn active_orientation(app: &SolveApp) -> DimensionOrientation {
    app.tool.as_ref().filter(|t| t.kind == crate::tools::Kind::Dimension).map_or(DimensionOrientation::Auto, |t| t.dimension_orientation)
}

/// Cycle the active Dimension tool orientation: `Auto` → `Aligned` → `Horizontal` → `Vertical` → `Auto`.
pub(crate) fn cycle_dimension_orientation(app: &mut SolveApp) {
    let next = active_orientation(app).next();
    set_dimension_orientation(app, next);
}

/// Set the Dimension tool orientation before placing, updating any live draft immediately (#26398).
pub(crate) fn set_dimension_orientation(app: &mut SolveApp, orientation: DimensionOrientation) {
    if let Some(tool) = app.tool.as_mut().filter(|t| t.kind == crate::tools::Kind::Dimension) {
        tool.dimension_orientation = orientation;
    }
    PLACEMENT.with(|preview| *preview.borrow_mut() = None);
    EDIT.with(|edit| {
        let mut edit = edit.borrow_mut();
        let Some(e) = edit.as_mut() else { return };
        let Some(draft) = e.draft.as_mut() else { return };
        if draft.orientation == orientation {
            return;
        }
        if e.typed {
            draft.orientation = orientation;
            choose_again(app, draft);
            let expr = e.expr.clone();
            reevaluate(app, draft, &expr);
        } else if let Ok((param, expr, redone)) = dimension_draft(app, draft.entities.clone(), draft.at, orientation, draft.radial_diameter)
            && !redone.driven
        {
            if expr != e.expr {
                e.owned = false;
            }
            (e.param, e.expr, *draft) = (param, expr, redone);
        } else {
            draft.orientation = orientation;
            choose_again(app, draft);
            let expr = e.expr.clone();
            reevaluate(app, draft, &expr);
        }
        e.fresh = FRESH;
    });
}

/// Keep the inline dimension editor focused after changing orientation in the Sketch Palette.
pub(crate) fn restore_edit_focus(ctx: &egui::Context) {
    if editing() {
        ctx.memory_mut(|m| m.request_focus(egui::Id::unique("sc_dim_edit")));
    }
}

/// The tooltip of the sketch dimension under the pointer this frame: its parameter's name and
/// expression (#25276).
#[cfg(test)]
pub(crate) fn hover_tip() -> Option<String> {
    HOVER_TIP.with(|t| t.borrow().clone())
}

/// Where the value of the dimension being placed or typed was drawn this frame.
pub(crate) fn draft_text() -> Option<Rect> {
    DRAFT_TEXT.with(std::cell::Cell::get)
}

/// Where Automatic placement put the value being placed this frame, for the constraint glyphs to
/// keep off; `None` when the option is off or the draft is not the Dimension tool's.
pub(crate) fn draft_obstacle() -> Option<Rect> {
    DRAFT_OBSTACLE.with(std::cell::Cell::get)
}

/// A shown dimension of a finished sketch, as drawn in the model view (screen space).
#[derive(Clone, Debug)]
pub(crate) struct ModelDim {
    pub sketch: u64,
    pub id: String,
    pub param: Option<String>,
    /// A driven dimension's read-only name, when it has one: what a click inserts (#9913).
    pub driven: Option<String>,
    pub text: Rect,
    /// An annotation plane's dimension (RFC 0025): its plane, and where its text's centre is on
    /// it. A drag moves that text.
    pub on_plane: Option<Box<(solidcraft_kernel::api::record::Plane, Vec2)>>,
}

/// Remember the finished sketches' dimensions the model view drew this frame; none where a sheet or a
/// render is shown instead of a model view.
pub(crate) fn set_model_drawn(dims: Vec<ModelDim>) {
    MODEL.with(|m| *m.borrow_mut() = dims);
    MODEL_VIEW.with(|v| v.set(None));
}

/// From here on the pointer is read for window `window`, painted as `tile` of it (`None` untiled):
/// what lies under it is looked for among the values that view drew (#41118).
pub(crate) fn read_model_view(window: egui::ViewportId, tile: Option<u64>) {
    MODEL_VIEW.with(|v| v.set(Some((window, tile))));
}

/// Remember the finished sketches' dimensions that window `window`, painted as `tile` of it (`None`
/// untiled), drew this frame.
pub(crate) fn set_model_drawn_in(window: egui::ViewportId, tile: Option<u64>, dims: Vec<ModelDim>) {
    MODEL_IN.with(|m| {
        let mut m = m.borrow_mut();
        m.retain(|(w, t, _)| *w != window || *t != tile);
        if !dims.is_empty() {
            // As many as can be shown; past that one no longer shown drops out first.
            if m.len() >= solidcraft_views::MAX_VIEWS {
                m.remove(0);
            }
            m.push((window, tile, dims.clone()));
        }
    });
    set_model_drawn(dims);
    read_model_view(window, tile);
}

/// The finished sketch's shown dimension whose value text is under a screen position of the view being
/// read ([`read_model_view`]).
fn model_hit(pos: Pos2) -> Option<ModelDim> {
    let (window, tile) = MODEL_VIEW.with(std::cell::Cell::get)?;
    model_hit_in(window, tile, pos)
}

/// The one under a position of window `window`, painted as `tile` of it.
fn model_hit_in(window: egui::ViewportId, tile: Option<u64>, pos: Pos2) -> Option<ModelDim> {
    MODEL_IN.with(|m| {
        let m = m.borrow();
        let (_, _, dims) = m.iter().find(|(w, t, _)| *w == window && *t == tile)?;
        dims.iter().rev().find(|d| d.text.expand(2.0).contains(pos)).cloned()
    })
}

/// The annotation plane's dimension whose value text is under a screen position: (plane, id).
pub(crate) fn plane_dimension_at(pos: Pos2) -> Option<(u64, String)> {
    model_hit(pos).filter(|d| d.on_plane.is_some()).map(|d| (d.sketch, d.id))
}

/// The annotation plane's dimension whose value text is under a position of window `window`, painted
/// as `tile` of it: (plane, id), and where the text was drawn.
pub(crate) fn plane_dimension_in(window: egui::ViewportId, tile: Option<u64>, pos: Pos2) -> Option<(u64, String, Rect)> {
    model_hit_in(window, tile, pos).filter(|d| d.on_plane.is_some()).map(|d| (d.sketch, d.id, d.text))
}

/// Where each Model tile shown drew the value of dimension `id` of finished sketch or annotation
/// plane `sketch` last (the tile, the screen centre), for tests in a tiled window.
#[cfg(test)]
pub(crate) fn model_text_in_tiles(sketch: u64, id: &str) -> Vec<(u64, Pos2)> {
    let at = |dims: &[ModelDim]| dims.iter().find(|d| d.sketch == sketch && d.id == id).map(|d| d.text.center());
    MODEL_IN.with(|m| m.borrow().iter().filter_map(|(_, tile, dims)| Some(((*tile)?, at(dims)?))).collect())
}

/// Is a finished sketch's shown dimension value under a screen position?
pub(crate) fn model_text_at(pos: Pos2) -> bool {
    model_hit(pos).is_some()
}

/// Shown dimensions of finished sketches drawn last frame: (sketch, id, text centre), for tests
/// and the control channel.
pub fn model_drawn() -> Vec<(u64, String, Pos2)> {
    MODEL.with(|m| m.borrow().iter().map(|x| (x.sketch, x.id.clone(), x.text.center())).collect())
}

/// A double-click on a finished sketch's shown dimension (outside sketch editing) opens its value
/// in the same inline editor, without editing the sketch or moving the view (true: it was on one).
/// Enter changes the dimension's own expression through `parameters.change`, one undo step.
pub fn model_double_click(app: &mut SolveApp, pos: Pos2) -> bool {
    if app.session.active_sketch.is_some() {
        return false;
    }
    let Some(d) = model_hit(pos) else { return false };
    open_model(app, d)
}

/// Open a finished sketch's shown dimension in the inline editor (true: always).
fn open_model(app: &mut SolveApp, d: ModelDim) -> bool {
    let Some(param) = d.param else {
        app.set_status(tr!("ui.dim_view.driven_no_value"), false);
        return true;
    };
    let expr = editor_expression(app, Some(d.sketch), &param).unwrap_or_default();
    EDIT.with(|e| {
        *e.borrow_mut() = Some(Edit {
            param,
            expr,
            at: Some(d.text.center()),
            fresh: FRESH,
            wait: 0,
            draft: None,
            live: None,
            selection: None,
            owned: false,
            typed: false,
            shown: None,
            pending: None,
            caret: None,
            sketch: Some(d.sketch),
            driven: None,
            params: Default::default(),
            sheet: None,
            create_variable: None,
            flip: None,
            opened: next_opened(),
            naming: None,
            show_when_hidden: false,
        })
    });
    true
}

/// Frames the inline editor holds on to the keyboard after opening.
const FRESH: u8 = 3;

/// Pixels from a dimension line or the text box that still count as on it.
const HIT_PX: f32 = 4.0;

fn seg_dist(p: Pos2, a: Pos2, b: Pos2) -> f32 {
    let ab = b - a;
    let t = if ab.length_sq() > 0.0 { ((p - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
    p.distance(a + ab * t)
}

/// A view: the window it is in and its canvas. Two windows can have canvases at the same place
/// in their own coordinates, so the canvas alone does not tell them apart.
pub(crate) type View = (egui::ViewportId, Rect);

/// The sketch's dimensions are those view `to` drew ([`crate::per_view`]).
pub(crate) fn turn_view(from: crate::per_view::View, to: crate::per_view::View) {
    crate::per_view::turn(&DRAWN, &DRAWN_KEPT, from, to);
}

/// Remember what `view` drew this frame, for picking (see `DRAWN_IN`).
#[cfg(test)]
fn set_drawn(view: View, drawn: Vec<Drawn>) {
    set_drawn_in(view, None, drawn);
}

/// Remember what `view`, painted as `tile` of its window (`None` untiled), drew this frame. It
/// replaces what that tile drew before, at its old canvas too: the window and the tile name the
/// view, as for a drag ([`value_drag_in`]).
fn set_drawn_in(view: View, tile: Option<u64>, drawn: Vec<Drawn>) {
    DRAWN_IN.with(|d| {
        let mut d = d.borrow_mut();
        d.retain(|(r, t, _)| r.0 != view.0 || *t != tile);
        // A handful of views at most; one no longer shown drops out first.
        if d.len() >= 8 {
            d.remove(0);
        }
        d.push((view, tile, drawn.clone()));
    });
    DRAWN.with(|d| *d.borrow_mut() = drawn);
}

/// The dimension whose value text is under a screen position (its id).
pub fn hit_text(pos: Pos2) -> Option<String> {
    DRAWN.with(|d| d.borrow().iter().find(|x| x.text.expand(2.0).contains(pos)).map(|x| x.id.clone()))
}

/// The dimension under a screen position (its id).
pub fn hit(pos: Pos2) -> Option<String> {
    DRAWN.with(|d| {
        let d = d.borrow();
        // Text boxes first (they sit on top of the lines), then the lines.
        d.iter()
            .find(|x| x.text.expand(2.0).contains(pos))
            .or_else(|| d.iter().find(|x| x.segs.iter().any(|s| seg_dist(pos, s[0], s[1]) <= HIT_PX)))
            .map(|x| x.id.clone())
    })
}

/// The selected dimensions (constraint ids; they are in the session's selection).
pub fn selected(app: &SolveApp) -> Vec<String> {
    let dims: Vec<String> = DRAWN.with(|d| d.borrow().iter().map(|x| x.id.clone()).collect());
    app.session
        .selection
        .iter()
        .filter_map(|s| if let Sel::SketchConstraint { id } = s { Some(id.clone()) } else { None })
        .filter(|id| dims.contains(id))
        .collect()
}

/// Where the dimension driven by parameter `param` (or with constraint id `param`) shows its
/// value (screen), as drawn last frame.
pub fn text_at(param: &str) -> Option<Pos2> {
    DRAWN.with(|d| d.borrow().iter().find(|x| x.param.as_deref() == Some(param) || x.id == param).map(|x| x.text.center()))
}

/// Where the value of the dimension driven by `param` (or with id `param`) was drawn last in
/// each Model tile shown (the tile, the screen centre), for tests of drags in a tiled window.
#[cfg(test)]
pub(crate) fn text_in_tiles(param: &str) -> Vec<(u64, Pos2)> {
    DRAWN_IN.with(|d| {
        d.borrow()
            .iter()
            .filter_map(|(_, tile, drawn)| {
                let at = drawn.iter().find(|x| x.param.as_deref() == Some(param) || x.id == param)?;
                Some(((*tile)?, at.text.center()))
            })
            .collect()
    })
}

/// Dimension text boxes drawn last frame (for box selection).
pub fn text_rects() -> Vec<(String, Rect)> {
    DRAWN.with(|d| d.borrow().iter().map(|x| (x.id.clone(), x.text)).collect())
}

/// A double-click on a dimension opens its value for editing (true: it was on one).
pub fn double_click(app: &mut SolveApp, pos: Pos2) -> bool {
    open_editor(app, hit(pos))
}

/// A click of the Dimension tool on an existing dimension opens its value for editing, as a
/// double-click does without a tool (true: it was on one). Its text wins; its lines only off
/// sketch geometry (`on_geometry`), which the click picks for a new dimension instead.
pub fn tool_click(app: &mut SolveApp, pos: Pos2, on_geometry: bool) -> bool {
    open_editor(app, hit_text(pos).or_else(|| if on_geometry { None } else { hit(pos) }))
}

/// Open the inline editor on the drawn dimension `id` (true: there was one to act on).
fn open_editor(app: &mut SolveApp, id: Option<String>) -> bool {
    let Some(d) = id.and_then(|id| DRAWN.with(|d| d.borrow().iter().find(|x| x.id == id).cloned())) else {
        return false;
    };
    open_drawn_editor(app, d, false)
}

/// The label of the closed group of the active sketch that holds the dimension `id`, if any.
fn holding_group(app: &SolveApp, id: &str) -> Option<String> {
    app.session.active_sketch.and_then(|s| app.session.doc.sketch(s).ok()).and_then(|sk| sk.holding_group(id).map(crate::sketch_group_tree::label))
}

/// Whether a closed group holds the dimension `id`: it changes only with Edit Group Contents.
fn held_by_closed_group(app: &SolveApp, id: &str) -> bool {
    holding_group(app, id).is_some()
}

fn open_drawn_editor(app: &mut SolveApp, d: Drawn, show_when_hidden: bool) -> bool {
    // A dimension a closed group holds changes only with Edit Group Contents.
    if let Some(name) = holding_group(app, &d.id) {
        app.set_status(solidcraft_ui_text::format("ui.group_held_dimension", &[("name", &name)]), false);
        return true;
    }
    let (param, expr, driven) = match d.param {
        Some(param) => {
            let expr = editor_expression(app, app.session.active_sketch, &param).unwrap_or_default();
            (param, expr, None)
        }
        None => match freed(app, &d.id) {
            Some((param, expr)) => (param, expr, Some(d.id.clone())),
            None => {
                app.set_status(tr!("ui.dim_view.driven_no_value"), false);
                return true;
            }
        },
    };
    EDIT.with(|e| {
        *e.borrow_mut() = Some(Edit {
            param,
            expr,
            at: Some(d.text.center()),
            fresh: FRESH,
            wait: 0,
            draft: None,
            live: None,
            selection: None,
            owned: false,
            typed: false,
            shown: None,
            pending: None,
            caret: None,
            sketch: None,
            driven,
            params: Default::default(),
            sheet: None,
            create_variable: None,
            flip: None,
            opened: next_opened(),
            naming: None,
            show_when_hidden,
        })
    });
    true
}

/// Open the inline editor on a drawing's dimension or note, as a double-click opens it on a
/// sketch dimension: the same box, at `at` on screen, headed `title`, holding `text`. Enter
/// changes the text in one undo step, Esc and a click elsewhere leave it as it was.
pub(crate) fn edit_sheet_text(target: SheetText, title: &str, text: String, at: Pos2) {
    EDIT.with(|e| {
        *e.borrow_mut() = Some(Edit {
            param: title.to_owned(),
            expr: text,
            at: Some(at),
            fresh: FRESH,
            wait: 0,
            draft: None,
            live: None,
            selection: None,
            owned: false,
            typed: false,
            shown: None,
            pending: None,
            caret: None,
            sketch: None,
            driven: None,
            params: Default::default(),
            sheet: Some(target),
            create_variable: None,
            flip: None,
            opened: next_opened(),
            naming: None,
            show_when_hidden: false,
        })
    });
}

/// What on a drawing's sheet the inline editor is open on, if anything.
pub(crate) fn sheet_editing() -> Option<SheetText> {
    EDIT.with(|e| e.borrow().as_ref().and_then(|e| e.sheet.clone()))
}

/// The inline editor's box on a drawing's sheet (a sketch's is drawn by [`show`]).
pub(crate) fn show_sheet_editor(app: &mut SolveApp, ctx: &egui::Context) {
    if sheet_editing().is_some() {
        edit_box(app, ctx);
    }
}

/// Enter in the box on a sheet: the typed text becomes the dimension's or the note's.
fn change_sheet_text(app: &mut SolveApp, target: SheetText, typed: &str) -> Result<serde_json::Value, String> {
    let encode = solidcraft_engine::doc::ids::encode;
    let typed = typed.trim();
    match target {
        SheetText::Dimension(id) => {
            // The box holds the dimension's text as a template, `{value}` its measured number.
            let read = app.run("drawing.dimension.inspect", json!({"dimension": encode(id)}))?;
            let now = read["record"]["override_text"].as_str();
            let plain = solidcraft_engine::doc::drawing::dimension::VALUE_TOKEN;
            // Nothing typed, `{value}` alone, or the measured number typed back: the number, measured.
            let measured = typed.is_empty() || typed == plain || read["measured_text"].as_str() == Some(typed);
            let wanted = (!measured).then_some(typed);
            if wanted == now {
                return Ok(read);
            }
            app.run("drawing.dimension.edit", json!({"dimension": encode(id), "set": {"override_text": wanted}}))
                .map_err(|err| shown_error("drawing.dimension.edit", &err))
        }
        SheetText::TitleCell { sheet, cell } => {
            // As the sheet shows the cell now, and the value a typed text hides.
            let read = app.run("drawing.inspect", json!({}))?;
            let shown = read["sheets"]
                .as_array()
                .and_then(|sheets| sheets.iter().find(|s| s["id"].as_str() == Some(encode(sheet).as_str())))
                .and_then(|s| s["title_block_cells"].as_array()?.iter().find(|c| c["name"].as_str() == Some(cell.as_str())))
                .cloned()
                .unwrap_or_default();
            if shown["text"].as_str() == Some(typed) || (typed.is_empty() && shown["value"].is_null()) {
                return Ok(read);
            }
            let own = typed.is_empty() || shown["value"].as_str() == Some(typed);
            let mut texts = serde_json::Map::new();
            texts.insert(cell, if own { serde_json::Value::Null } else { json!(typed) });
            app.run("drawing.sheet.set", json!({"sheet": encode(sheet), "title_block_overrides": texts}))
                .map_err(|err| shown_error("drawing.sheet.set", &err))
        }
        SheetText::Note(id) => {
            app.run("drawing.note.edit", json!({"note": encode(id), "set": {"content": typed}})).map_err(|err| shown_error("drawing.note.edit", &err))
        }
    }
}

/// A driven dimension that nothing else fixes any more, such as one placed while a Tangent
/// held its circle and left driven when the Tangent was deleted (#10018): the parameter it gets
/// as a driving one and its measured value, from making it driving on a scratch copy. None
/// while something still fixes what it measures (it can only measure).
fn freed(app: &SolveApp, constraint: &str) -> Option<(String, String)> {
    let sketch = app.session.active_sketch?;
    let mut scratch = app.session.scratch();
    scratch.execute("sketch.toggle_driven", &json!({"constraint": constraint, "driven": false})).ok()?;
    let param = scratch.doc.sketch(sketch).ok()?.constraints.iter().find(|c| c.id == constraint)?.param.clone()?;
    let expr = scratch.doc.param(&param)?.expr.clone();
    Some((param, expr))
}

/// The value typed for a driven dimension (`freed`): it becomes driving at its measured value
/// (`sketch.toggle_driven`), then takes the value (`parameters.change`), in one undo step. When
/// the value is refused the design goes back to the checkpoint taken first, so it stays driven.
fn make_driving(app: &mut SolveApp, constraint: &str, typed: &str, allow_flip: bool) -> Result<serde_json::Value, String> {
    let start = crate::undo_merge::GestureStart::of(&app.session.undo);
    let checkpoint = app.run("edit.checkpoint", json!({}))?["checkpoint"].clone();
    let result = app
        .run("sketch.toggle_driven", json!({"constraint": constraint, "driven": false}))
        .map_err(|err| shown_error("sketch.toggle_driven", &err))
        .and_then(|_| {
            let param = app
                .session
                .active_sketch
                .and_then(|sketch| app.session.doc.sketch(sketch).ok()?.constraints.iter().find(|c| c.id == constraint)?.param.clone())
                .ok_or("The dimension value is unavailable")?;
            change_value(app, &param, typed, allow_flip)
        });
    let forget = result.is_ok();
    let _ = app.run("edit.restore_checkpoint", json!({"checkpoint": checkpoint, "forget": forget}));
    if forget {
        start.fold(&mut app.session.undo);
    }
    result
}

/// An unused bare name may be offered as an explicit Create variable fix (#18721).
/// The first Enter keeps the original unknown-parameter error for mistyped names. The
/// `name = expression` path then creates the named dimension in a single undo step.
fn dimension_value_or_definition(
    doc: &solidcraft_engine::doc::Document,
    source: &solidcraft_engine::doc::Document,
    param: &str,
    typed: &str,
    measured: Option<&str>,
) -> String {
    let name = typed.trim();
    let definition = format!("{name} = 1");
    if solidcraft_engine::doc::expr::definition(&definition).is_none_or(|(n, _)| n != name)
        || doc.user_parameter_namespace(name).is_err()
        || doc.free_param_name(name) != name
        || source.param(name).is_some()
    {
        return typed.to_string();
    }
    if let Some(p) = source.param(param) {
        let length = solidcraft_engine::doc::expr::unit_info(&p.unit).is_some_and(|(k, _)| k == solidcraft_engine::doc::expr::Kind::Length);
        let expr = if length {
            // A bare value is read in the dimension's own unit here, but in the design's unit in
            // the new variable: write the unit out.
            let value = without_formula_marker(&p.expr).trim();
            let unit = p.unit.trim();
            if solidcraft_engine::doc::expr::is_bare_number(value) {
                format!("{value} {unit}")
            } else if unit != crate::length_input::unit(source) && source.eval(value, solidcraft_engine::doc::expr::Kind::Unitless).is_ok() {
                format!("({value}) * 1 {unit}")
            } else {
                value.to_string()
            }
        } else if let Some(ratio) = diametral_taper_ratio(&p.expr)
            && solidcraft_engine::cmd::is_taper_dimension(source, param)
        {
            ratio
        } else {
            p.expr.clone()
        };
        format!("{name} = {expr}")
    } else {
        measured.map_or_else(|| typed.to_string(), |expr| format!("{name} = {expr}"))
    }
}

/// The window's value with its changed parameter rows (#16319): the parameters first, in one
/// `parameters.change` (the command Change Parameters uses), then the value as OK applies it
/// alone, unless it is the expression the dimension already has. One undo step takes both back;
/// when either is refused the design goes back to the checkpoint taken first.
fn with_parameters(app: &mut SolveApp, e: &Edit, changes: serde_json::Map<String, serde_json::Value>) -> Result<serde_json::Value, String> {
    let start = crate::undo_merge::GestureStart::of(&app.session.undo);
    let checkpoint = app.run("edit.checkpoint", json!({}))?["checkpoint"].clone();
    let unchanged = e.driven.is_none() && app.session.doc.param(&e.param).is_some_and(|p| p.expr.trim() == e.expr.trim());
    let allow_flip = e.allow_flip();
    let mut batch = json!({"changes": changes});
    if allow_flip {
        batch["allow_flip"] = json!(true);
    }
    let result = app.run("parameters.change", batch).map_err(|err| shown_error("parameters.change", &err)).and_then(|first| {
        let next = if unchanged {
            Ok(json!({}))
        } else if let Some(constraint) = &e.driven {
            make_driving(app, constraint, &e.expr, allow_flip)
        } else {
            change_value(app, &e.param, &e.expr, allow_flip)
        };
        next.map(|mut reply| {
            if let Some(notes) = first.get("sketch_notes").filter(|n| n.as_array().is_some_and(|a| !a.is_empty()))
                && reply.get("sketch_notes").and_then(serde_json::Value::as_array).is_none_or(Vec::is_empty)
                && let Some(obj) = reply.as_object_mut()
            {
                obj.insert("sketch_notes".into(), notes.clone());
            }
            reply
        })
    });
    let forget = result.is_ok();
    let _ = app.run("edit.restore_checkpoint", json!({"checkpoint": checkpoint, "forget": forget}));
    if forget {
        start.fold(&mut app.session.undo);
    }
    result
}

/// Offer an explicit definition only after a free, bare name was refused by the
/// original unknown-parameter check. A single Enter never creates a variable from a typo.
fn variable_offer(app: &SolveApp, e: &Edit, error: &str) -> Option<VariableOffer> {
    if e.sheet.is_some() || !error.contains("unknown parameter") {
        return None;
    }
    let name = e.expr.trim();
    let quoted = format!("{}{}{}", char::from(96u8), name, char::from(96u8));
    if !error.contains(&quoted) {
        return None;
    }
    let source = e.draft.as_ref().map_or(app.session.doc.as_ref(), |draft| draft.preview_doc.as_ref());
    let definition = dimension_value_or_definition(&app.session.doc, source, &e.param, &e.expr, e.driven.as_ref().map(|_| e.expr.as_str()));
    if definition == e.expr {
        return None;
    }
    Some(VariableOffer { name: name.to_string(), definition, error: error.to_string() })
}

/// Same explicit action for the inline and floating window editors.
fn create_variable_button(ui: &mut egui::Ui, offer: Option<&VariableOffer>) -> bool {
    let Some(offer) = offer else { return false };
    let label = tr!("dialog.dimension_create_variable", name = &offer.name);
    let response = crate::ui_kit::button(ui, label, crate::ui_kit::Button::Normal);
    crate::scenario::publish_target("dim:create_variable", response.rect);
    response.clicked()
}

/// Build a [`FlipOffer`] when `error` is a constraint-orientation flip refusal.
fn flip_offer(error: &str) -> Option<FlipOffer> {
    let constraints = solidcraft_engine::sketch::flipped_constraints_in_refusal(error)?;
    Some(FlipOffer { warning: error.to_string(), constraints: constraints.to_string(), allowed: false })
}

/// Keep `e.flip` synchronized with a draft's latest evaluation outcome.
fn sync_draft_flip(e: &mut Edit) {
    let Some(draft) = e.draft.as_ref() else { return };
    if draft.allow_flip {
        return;
    }
    e.flip = draft.error.as_deref().and_then(flip_offer);
}

/// Clear any active flip opt-in and restore the pre-flip draft preview if one was saved.
/// Invalidates `checked_expr` so replacing an expression with identical text still re-evaluates
/// and restores the flip warning/offer on the next frame.
fn clear_flip(e: &mut Edit) {
    e.flip = None;
    if let Some(draft) = e.draft.as_mut() {
        let was_allowed = draft.allow_flip;
        draft.allow_flip = false;
        if let Some((preview, preview_doc)) = draft.unflipped_preview.take() {
            draft.preview = preview;
            draft.preview_doc = preview_doc;
            draft.solve = next_solve();
            draft.checked_expr.clear();
        } else if was_allowed {
            draft.checked_expr.clear();
        }
    }
}

/// Toggle between "Flip constraints" and "Revert flip" without completing the dimension input.
/// When enabling, saves the pre-flip preview and re-evaluates with `allow_flip: true`.
/// When reverting, clears the flag and restores the pre-flip preview immediately.
fn toggle_flip(app: &SolveApp, e: &mut Edit) {
    let Some(offer) = e.flip.as_mut() else { return };
    offer.allowed = !offer.allowed;
    let allowed = offer.allowed;
    if let Some(draft) = e.draft.as_mut() {
        if allowed {
            draft.unflipped_preview = Some((draft.preview.clone(), draft.preview_doc.clone()));
            draft.allow_flip = true;
            let expr = e.expr.clone();
            reevaluate(app, draft, &expr);
        } else {
            draft.allow_flip = false;
            if let Some((preview, preview_doc)) = draft.unflipped_preview.take() {
                draft.preview = preview;
                draft.preview_doc = preview_doc;
                draft.solve = next_solve();
            }
            let expr = e.expr.clone();
            reevaluate(app, draft, &expr);
            sync_draft_flip(e);
        }
    }
}

/// Warning text for a flip offer: the refusal message before opting in, or the list of
/// flipped constraints once "Flip constraints" has been clicked.
fn flip_warning_text(offer: &FlipOffer) -> String {
    if offer.allowed { tr!("dialog.dimension_constraints_flipped", constraints = &offer.constraints) } else { offer.warning.clone() }
}

/// Same non-committing flip toggle for the inline and floating window editors.
/// Returns `(clicked, pointer_on_button)` so focus loss from pressing or clicking the button
/// never closes or commits the dimension editor.
fn flip_constraints_button(ui: &mut egui::Ui, offer: Option<&FlipOffer>) -> (bool, bool) {
    let Some(offer) = offer else { return (false, false) };
    let label = if offer.allowed { tr!("dialog.dimension_revert_flip") } else { tr!("dialog.dimension_flip_constraints") };
    let response = crate::ui_kit::button(ui, label, crate::ui_kit::Button::Normal);
    crate::scenario::publish_target("dim:flip_constraints", response.rect);
    let on_button = response.hovered()
        || ui.input(|i| {
            (i.pointer.any_down() || i.pointer.any_released())
                && [i.pointer.press_origin(), i.pointer.interact_pos()].iter().flatten().any(|p| response.rect.contains(*p))
        });
    (response.clicked(), on_button)
}

/// Set dimension parameter `param` to the expression typed for it, in the parameter's unit.
fn change_value(app: &mut SolveApp, param: &str, typed: &str, allow_flip: bool) -> Result<serde_json::Value, String> {
    let change = value_change(app, param, typed, allow_flip);
    app.run("parameters.change", change).map_err(|err| shown_error("parameters.change", &err))
}

/// The `parameters.change` that sets dimension parameter `param` to the expression typed for it,
/// in the parameter's unit.
fn value_change(app: &SolveApp, param: &str, typed: &str, allow_flip: bool) -> serde_json::Value {
    let kind = app
        .session
        .doc
        .param(param)
        .and_then(|p| solidcraft_engine::doc::expr::unit_info(&p.unit))
        .map(|(k, _)| k)
        .unwrap_or(solidcraft_engine::doc::expr::Kind::Unitless);
    let expression = crate::length_input::expression(&app.session.doc, typed, kind);
    let mut change = json!({"name": param, "expression": expression});
    if allow_flip {
        change["allow_flip"] = json!(true);
    }
    change
}

/// A value whose `parameters.change` computes off the window thread (#29138): its box waits,
/// closed, for the outcome of the operation `serial` ([`heavy_finished`]).
pub(crate) struct Waiting {
    serial: u64,
    edit: Edit,
}

/// The outcome of the operation `serial`, run once its evaluation came in: a value waiting for
/// it answers as it did when it ran at once ([`answered`]). Refused while another box opened
/// meanwhile, that box keeps the keyboard and the refusal shows in the status line.
pub(crate) fn heavy_finished(app: &mut SolveApp, serial: u64, result: &Result<serde_json::Value, String>) {
    let Some(at) = app.dim_waiting.iter().position(|w| w.serial == serial) else { return };
    let edit = app.dim_waiting.remove(at).edit;
    match result.clone().map_err(|err| shown_error("parameters.change", &err)) {
        Err(err) if editing() => app.set_status(err, true),
        result => answered(app, edit, result),
    }
}

/// Values whose computation was dropped (Cancel on the Computing toast or in the operations
/// panel, a sketch left): their boxes go with it, the design as it was.
pub(crate) fn forget_dropped(app: &mut SolveApp) {
    if app.dim_waiting.is_empty() {
        return;
    }
    let mut waiting = std::mem::take(&mut app.dim_waiting);
    waiting.retain(|w| app.heavy_waiting(w.serial));
    app.dim_waiting = waiting;
}

/// What a drag moves: one drag for a sketch's dimension text and for anything on a drawing's sheet,
/// one undo step for the whole drag.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Dragged {
    /// A sketch dimension, by its constraint id: `sketch.dimension_text`.
    Sketch(String),
    /// Anything placed on a drawing's sheet, by its id: a view, a dimension's text, a note, a balloon,
    /// a GD&T frame or datum feature, a weld symbol, a table, a revision tag, an image. Each moves its
    /// own place by the pointer's way, all by one `drawing.object.move`.
    Drawing(u64),
    /// A drawing view's label, by its view's id: `drawing.object.move` with `labels`.
    Label(u64),
    /// A drawing balloon's arrow tip, by its id: `drawing.balloon.edit` with `set.tip` in mm from
    /// the balloon's view centre.
    BalloonTip(u64),
    /// An annotation plane's dimension (RFC 0025), dragged in the model view on its plane:
    /// `sketch.dimension_text` with the plane's id as the sketch.
    Plane { sketch: u64, id: String, plane: solidcraft_kernel::api::record::Plane },
    /// A feature control frame or datum feature on an annotation plane (RFC 0025), by its id,
    /// dragged in the model view on its plane: `annotation.frame.edit` or `annotation.datum.edit`
    /// with its new place, `at`.
    Annotation { id: u64, frame: bool, plane: solidcraft_kernel::api::record::Plane },
    /// A weld's symbol on the model (RFC 0025 §4.6), by the weld's id, dragged on the plane of two
    /// of its joint's axes: `weld.symbol.place` with the elbow's new offset in the joint's frame.
    /// `axes` are the frame's axes along the plane's x, its y and across it; `across` the offset
    /// along the last, which the drag keeps.
    Weld { id: u64, plane: solidcraft_kernel::api::record::Plane, axes: [usize; 3], across: f64 },
    /// A weld symbol's arrowhead, slid along its joint on a plane holding the run (the plane's x):
    /// `weld.symbol.place` with `along`, the arrow's place over the run's `length`, and with the symbol's
    /// `offset` from the arrow where the one saved is not from it. On a joint that turns, `course`: where along it
    /// (0 to 1) the arrow was pressed, and places along it as the view shows them on the plane, several times
    /// round where it closes.
    WeldArrow {
        id: u64,
        plane: solidcraft_kernel::api::record::Plane,
        length: f64,
        offset: Option<[f64; 3]>,
        course: Option<(f64, Arc<[(f64, Option<Pos2>)]>)>,
    },
}

/// A drag in progress: everything it moves, each from where it was (a sketch dimension's text; a
/// sheet's things move by the way alone), by how far the pointer has gone since `press`, of which
/// `moved` is how far the sheet's things have gone so far. One item, or a whole selection, as a
/// sketch drags its selected geometry.
#[derive(Clone, Debug)]
struct Drag {
    items: Vec<(Dragged, Vec2)>,
    /// The undo history before the drag, whose steps fold into one.
    start: crate::undo_merge::GestureStart,
    press: Vec2,
    /// How far a drawing's objects have moved, snapped (`drawing.object.move` goes by steps): what the
    /// sheet shows and the release moves. In a preview drag, the whole way.
    moved: Vec2,
    /// The pointer's own way so far, unsnapped: [`Drag::still`] counts by it, since a snap can hold
    /// a table on a line while the pointer goes on moving.
    pointer: Vec2,
    snap: Option<TableSnap>,
    /// Shown where it goes ([`begin_preview_drag`]): of `moved`, `applied` has moved so far, while
    /// the pointer rested ([`PAUSE`]). The rest moves on release.
    preview: bool,
    /// Whether a drag shown where it goes moves there while the pointer rests: one that shows a
    /// dimension laid out where it goes doesn't, and moves only on release.
    rests: bool,
    /// How far the pointer has moved what is dragged, all kinds (a preview drag: what moved while
    /// the pointer rested): where a rebase carries on from.
    applied: Vec2,
    /// Frames the pointer has stayed where it is.
    still: u8,
    /// The undo depth and top undo step after the preview drag's own last step (before the drag: at
    /// its start): while both hold, the drag's step is the top one and no other step was added since.
    owned: (usize, usize),
    /// The preview drag has an undo step of its own.
    stepped: bool,
    /// The view the drag started in and its camera at the drag's last step: a camera that
    /// differs at the next step moved the view, not the value.
    view: Option<(View, solidcraft_viewport::Camera)>,
    /// The tile of its window the drag started in (`None` in an untiled window, which shows one
    /// view): what tells the drag's view from the others when a layout change gives it a canvas
    /// elsewhere (see [`value_drag_in`]).
    tile: Option<u64>,
    /// The drag's view got a new canvas since its last step (see [`value_drag_in`]): the same
    /// pointer then stands over another sketch point, so the next step rebases, as after a pan.
    relaid: bool,
    /// Where the pointer stood on screen at the drag's last step in its view: a lift whose place
    /// the pointer's way does not tell, after the view moved, carries on from this point seen in
    /// the new view, so a value the pointer did not move stays where it is on screen (#29997
    /// review).
    screen: Option<Pos2>,
}

/// Whether the Dimension tool `tool` lets a press on an existing dimension edit or move it: only
/// before a new dimension is under way (nothing picked, no value being typed or placed, no value
/// open in the editor) and while the selection filter shows dimensions. A click then edits the
/// value and a drag moves it (#29994); the tool stays on either way.
pub(crate) fn tool_reaches_existing(app: &SolveApp, tool: &crate::tools::Tool) -> bool {
    tool.kind == crate::tools::Kind::Dimension
        && tool.picks.is_empty()
        && tool.point_picks.is_empty()
        && live().is_none()
        && !editing()
        && !app.ui.pick_off.iter().any(|k| k == "dimensions")
}

/// Whether Automatic placement is on for the dimensions placed from now on (#29994): the
/// Dimension tool's checkbox in the Sketch palette, off until clicked.
pub(crate) fn auto_place() -> bool {
    AUTO_PLACE.with(std::cell::Cell::get)
}

/// The Sketch palette's Automatic placement checkbox was clicked: `on` holds for this session,
/// also the next time the Dimension tool runs.
pub(crate) fn set_auto_place(on: bool) {
    AUTO_PLACE.with(|a| a.set(on));
    // Switched off, the spot chosen before is no longer shown, so Enter must not add it
    // (#29997 review).
    if !on {
        AUTO_SPOT.with(|s| *s.borrow_mut() = None);
    }
}

/// Whether the Dimension tool chooses where the value being placed goes, rather than the pointer
/// alone: Automatic placement (#29994), or the option that keeps new values in the middle (#26661).
fn places_value(app: &SolveApp) -> bool {
    (auto_place() || app.preferences.dimension_values_centred) && app.tool.as_ref().is_some_and(|t| t.kind == crate::tools::Kind::Dimension)
}

/// Moves the spot kept for `key` to where a click at `at` puts it when only the middle is chosen
/// for the dimension (#26661): at the click's distance, which the preview may not have caught up
/// with. The middle is that of the dimension as `draft`'s preview draws it: an ellipse's radius
/// has none with Draw ellipses with their axes off. One between midpoints, which the design does
/// not hold yet, is read from the preview.
fn middle_spot_follows_click(app: &SolveApp, key: &str, draft: &DimensionDraft, kind: &ConstraintKind, at: Vec2) {
    if auto_place() || !app.preferences.dimension_values_centred {
        return;
    }
    let previewed = || solidcraft_engine::sketch::dim_frame(&draft.preview.sketch(draft.sketch)?.sketch, kind);
    let Some(frame) = unsolved_frame(app, kind).or_else(previewed) else { return };
    let frame = frame_as_drawn(draft.half_axes, frame);
    let clicked = solidcraft_engine::sketch::encode_text(&frame, at);
    let frame = unsolved_sector(app, kind, clicked).unwrap_or(frame);
    let spot = auto_place::in_the_middle(&frame, clicked);
    AUTO_SPOT.with(|s| {
        if let Some(kept) = s.borrow_mut().as_mut().filter(|(k, _, shown, ..)| k == key && shown == kind) {
            kept.1 = spot;
            kept.4 = solidcraft_engine::sketch::decode_text(&frame, spot);
            kept.5 = clicked;
        }
    });
}

/// The sector an angle between two lines measures for the pointer's text spot `pointer`
/// (stored form), in the sketch as the design holds it before the dimension is solved: the one
/// `sketch.dimension` reads `text_at` against. None for any other dimension.
fn unsolved_sector(app: &SolveApp, kind: &ConstraintKind, pointer: Vec2) -> Option<DimFrame> {
    if !matches!(kind, ConstraintKind::Angle { .. }) {
        return None;
    }
    let sk = app.session.doc.sketch(app.session.active_sketch?).ok()?;
    dim_frame_at(sk, kind, Some(pointer))
}

/// Whether Automatic placement may put an angle's value at `spot` (stored form, from the
/// vertex): where the value is chooses which of the four sectors at the vertex the command
/// measures (review of #29997), so the spot must lie well inside `sector`, the one the pointer
/// chose before the solve, and not within a tenth of its sweep of either line. True for every
/// dimension but an angle between two lines; false for one whose sector is unknown.
fn keeps_sector(kind: &ConstraintKind, sector: Option<DimFrame>, spot: Vec2) -> bool {
    if !matches!(kind, ConstraintKind::Angle { .. }) {
        return true;
    }
    let Some(DimFrame::Angular { d0, sweep, .. }) = sector else { return false };
    cad_geom::label_place::in_sector_middle(d0, sweep, spot)
}

/// See `AUTO_SPOT`: the parameter, the spot in its stored form, the dimension, the measurement
/// it showed, the spot as a sketch point in the preview's frame, and the pointer the spot was
/// chosen from, in stored form.
type AutoSpot = (String, Vec2, ConstraintKind, Option<&'static str>, Vec2, Vec2);

/// Whether a click at `clicked` (stored form against `frame`) is on the side of a linear
/// dimension's line that the pointer was on when Automatic placement chose its spot,
/// `pointer`. The spot can lie across the line from the pointer, so it is the pointer's side,
/// not the spot's, that a click where the pointer stood confirms; only a click across the line
/// from the pointer is newer than the preview (#29997 review). True for a frame other than a
/// line's.
fn clicked_on_the_previewed_side(frame: &DimFrame, clicked: Vec2, pointer: Vec2) -> bool {
    !matches!(frame, DimFrame::Linear { .. }) || cad_geom::label_place::same_side_of_line(clicked, pointer)
}

/// The frame `kind` has in the active sketch as the design holds it now, before the dimension
/// being added is solved: the one `sketch.dimension` reads `text_at` against.
fn unsolved_frame(app: &SolveApp, kind: &ConstraintKind) -> Option<DimFrame> {
    let sk = app.session.doc.sketch(app.session.active_sketch?).ok()?;
    solidcraft_engine::sketch::dim_frame(sk, kind)
}

/// Puts the spot Automatic placement chose this frame for the dimension being placed (by its
/// parameter, `key`) into `params`, the command that adds it; nothing when it is off or kept the
/// pointer's spot. A linear dimension in Auto orientation also takes the measurement it showed:
/// the command reads Auto's axis from where the value is, and the chosen spot must not turn a
/// horizontal distance aligned or the other way round.
///
/// The spot goes as the command stores it, relative to the dimension (`text_offset`), so the
/// value lands where the solved preview showed it whatever the command does to the sketch first:
/// a solve that moves the geometry (a typed length) or a first dimension that scales the sketch.
/// `text_at`, what the command chooses the measurement from, is that spot as a sketch point
/// against `frame_now`, the frame before the solve, or as the preview showed it for a dimension
/// whose frame the design does not hold yet (one to a midpoint, whose point the command adds).
fn apply_auto_spot(key: &str, params: &mut serde_json::Value, frame_now: impl Fn(&ConstraintKind) -> Option<DimFrame>) {
    AUTO_SPOT.with(|s| {
        if let Some((_, stored, kind, measured, shown, _)) = s.borrow().as_ref().filter(|(k, ..)| k == key) {
            let at = frame_now(kind).map_or(*shown, |frame| solidcraft_engine::sketch::decode_text(&frame, *stored));
            params["text_at"] = json!([at.x, at.y]);
            params["text_offset"] = json!([stored.x, stored.y]);
            if let Some(measured) = measured.filter(|_| params.get("orientation").is_none() && params.get("type").is_none()) {
                // An ellipse's half-axis is named by its type, a line's measurement by its
                // orientation.
                let key = if matches!(measured, "major" | "minor") { "type" } else { "orientation" };
                params[key] = json!(measured);
            }
        }
    });
}

/// Whether the spot Automatic placement keeps for `key` was chosen for a dimension of `kind`,
/// and its stored form and the pointer it was chosen from pass `fits`.
fn auto_spot_is_for(key: &str, kind: &ConstraintKind, fits: impl Fn(Vec2, Vec2) -> bool) -> bool {
    AUTO_SPOT.with(|s| s.borrow().as_ref().is_some_and(|(k, stored, cached, _, _, pointer)| k == key && cached == kind && fits(*stored, *pointer)))
}

/// `major` or `minor` when `kind` is the distance from an ellipse's centre to the end of that
/// half-axis (its major end, or an end of one of its axis lines), for [`apply_auto_spot`].
fn ellipse_half_axis(sk: &solidcraft_engine::sketch::Sketch, kind: &ConstraintKind) -> Option<&'static str> {
    let ConstraintKind::Distance { p, q, .. } = *kind else { return None };
    sk.curves.iter().enumerate().find_map(|(e, cv)| {
        let solidcraft_engine::sketch::CurveKind::Ellipse { c: centre, m, .. } = cv.kind else { return None };
        if centre != p {
            return None;
        }
        let (major, minor) = sk.ellipse_axis_lines(e).unwrap_or((None, None));
        if q == m || major.is_some_and(|(_, end)| end == q) {
            Some("major")
        } else if minor.is_some_and(|(_, a, b)| a == q || b == q) {
            Some("minor")
        } else {
            None
        }
    })
}

/// Whether text at `at` (sketch coordinates) keeps the axis end an ellipse half-axis dimension
/// `kind` goes to: `sketch.dimension` takes the end on the text's side of the centre, so text
/// across the centre from it would set the opposite end and draw the value mirrored. True for
/// every other dimension.
fn keeps_half_axis_end(sk: &solidcraft_engine::sketch::Sketch, kind: &ConstraintKind, at: Vec2) -> bool {
    let ConstraintKind::Distance { p, q, .. } = *kind else { return true };
    if ellipse_half_axis(sk, kind).is_none() {
        return true;
    }
    let (Some(centre), Some(end)) = (sk.point(p), sk.point(q)) else { return true };
    cad_geom::label_place::on_end_side(centre, end, at)
}

/// The orientation that keeps a linear dimension measuring as `kind` does, for
/// [`apply_auto_spot`].
fn linear_orientation(kind: &ConstraintKind) -> Option<&'static str> {
    match kind {
        ConstraintKind::DistanceX { .. } => Some("horizontal"),
        ConstraintKind::DistanceY { .. } => Some("vertical"),
        ConstraintKind::Distance { .. } | ConstraintKind::Length { .. } => Some("aligned"),
        // A gap to a circle (from a point or another circle) measures along the axis it was
        // drafted with; with no orientation the command would read the axis again from the new
        // spot, and could measure aligned instead (#29997 review).
        ConstraintKind::CircleCircleDistance { axis, .. } | ConstraintKind::PointCircleDistance { axis, .. } => Some(match axis {
            LinearAxis::Aligned => "aligned",
            LinearAxis::Horizontal => "horizontal",
            LinearAxis::Vertical => "vertical",
        }),
        // A slot's overall length is measured along the slot; with no orientation the command
        // would read an axis from the new spot and commit the outer caps' projected gap
        // instead (#29997 review).
        ConstraintKind::SlotOverallLength { .. } => Some("aligned"),
        _ => None,
    }
}

impl Drag {
    /// No undo step was added since the drag's own last step (or its start).
    fn on_top(&self, app: &SolveApp) -> bool {
        self.owned == undo_top(app)
    }

    /// Where the steps this drag adds next fold to ([`fold_above`]): into its own step while that is
    /// still on top, else into the first new step, above whatever ran since.
    fn fold_point(&self, app: &SolveApp) -> (usize, usize) {
        if self.stepped && self.on_top(app) { (self.owned.1, 0) } else { (undo_top(app).1, 1) }
    }
}

/// A dragged table's snap: the lines it snaps to and its box when the drag began, both worked out
/// once ([`snap_drag`]), so each step is a few comparisons and nothing on the sheet is rebuilt.
#[derive(Clone, Debug)]
struct TableSnap {
    lines: cad_geom::EdgeSnap,
    moving: cad_geom::Aabb2,
    reach: f64,
    /// The suppress-snap keys are held ([`hold_snap`]).
    off: bool,
}

/// The undo depth, and which step is on top (by the design it keeps).
fn undo_top(app: &SolveApp) -> (usize, usize) {
    let undo = &app.session.undo;
    (undo.len(), undo.last().map_or(0, |step| Arc::as_ptr(&step.doc) as usize))
}

/// Drops the undo steps above the one that keeps `design` (an [`undo_top`]'s second; 0: the
/// history was empty), all but the first `keep` of them. Steps are found by the design they keep,
/// not by depth: a command run in between stays below them, and a full history, which drops its
/// oldest step for each new one, folds as well. A design no longer in the history leaves it alone.
fn fold_above(app: &mut SolveApp, design: usize, keep: usize) {
    let undo = &mut app.session.undo;
    let from = if design == 0 { Some(0) } else { undo.iter().rposition(|step| Arc::as_ptr(&step.doc) as usize == design).map(|at| at + 1) };
    if let Some(from) = from {
        crate::undo_merge::fold_into(undo, from + keep);
    }
}

/// Frames a sheet drag's pointer rests before what the drag shows moves there, when the drag rests
/// ([`begin_preview_drag`]): while it rests the sheet shows the real result, and while it moves the
/// drag runs nothing.
const PAUSE: u8 = 2;

/// Start dragging the text of the dimension under `press` (true: a dimension took the drag). One
/// that is selected takes the other selected dimensions with it, as on a drawing's sheet.
/// Its lines take it only off sketch geometry (`on_geometry`: a point or curve is under `press`).
pub fn drag_start(app: &SolveApp, view: View, press: Pos2, press_sketch: Vec2, on_geometry: bool) -> bool {
    // The values of the view pressed in (`view`, painted as this tile of its window), not of
    // whichever view painted last: a view resized and not drawn since drags what it last showed,
    // never another window's or tile's (#29997 review).
    let pick = |d: &[Drawn]| {
        d.iter()
            .find(|x| x.text.expand(2.0).contains(press))
            .or_else(|| if on_geometry { None } else { d.iter().find(|x| x.segs.iter().any(|s| seg_dist(press, s[0], s[1]) <= HIT_PX)) })
            .cloned()
    };
    // In the Dimension tool a dimension a closed group holds moves only with Edit Group Contents,
    // as a click on it there refuses to edit it. With no tool active its value is dragged to a
    // clearer spot, as on `main`: moving the text leaves the sketch as it is (#29997 review).
    let in_dimension_tool = app.tool.as_ref().is_some_and(|t| t.kind == crate::tools::Kind::Dimension);
    let stays = |id: &str| in_dimension_tool && held_by_closed_group(app, id);
    let selected = |id: &str| app.session.selection.iter().any(|s| matches!(s, Sel::SketchConstraint { id: picked } if picked == id));
    let tile = app.viewport.tile;
    let grabbed = DRAWN_IN.with(|d| {
        let d = d.borrow();
        let (_, _, list) = d.iter().find(|(r, t, _)| r.0 == view.0 && *t == tile)?;
        let pressed = pick(list).filter(|x| !stays(&x.id))?;
        let group = selected(&pressed.id);
        let rest = list.iter().filter(|x| group && x.id != pressed.id && selected(&x.id) && !stays(&x.id));
        Some(std::iter::once(&pressed).chain(rest).map(|x| (Dragged::Sketch(x.id.clone()), x.at)).collect::<Vec<_>>())
    });
    let Some(items) = grabbed else { return false };
    // Only the window pressed in moves or ends the drag: each window has its own button state.
    own_value_drag(view.0);
    begin_group_drag(app, items, press_sketch);
    DRAG.with(|g| {
        if let Some(drag) = g.borrow_mut().as_mut() {
            drag.view = Some((view, app.cam));
            drag.tile = app.viewport.tile;
            drag.screen = Some(press);
        }
    });
    true
}

/// Whether the value drag under way is `view`'s, painted as `tile` of its window (`None` when the
/// window is not tiled): another tile or window, painted with its own camera, must not move it or
/// take its camera for the drag's. The window and the tile name the view, not its canvas: a layout
/// change mid-drag (a panel opened, the window resized) gives the drag's view a new canvas,
/// anywhere and of any size, and the drag takes it.
pub(crate) fn value_drag_in(view: View, tile: Option<u64>) -> bool {
    DRAG.with(|g| {
        g.borrow_mut().as_mut().is_some_and(|d| match d.view.as_mut() {
            None => true,
            Some(((owner, canvas), _)) if *owner == view.0 && d.tile == tile => {
                if *canvas != view.1 {
                    *canvas = view.1;
                    d.relaid = true;
                }
                true
            }
            Some(_) => false,
        })
    })
}

/// Whether the drag's view has a camera other than `cam`'s since its last step (a pan, an
/// orbit or a zoom moved it) or a new canvas (a layout change), and from now on `cam` is the
/// camera of its last step. Called only at a step of the drag, so a navigation or a layout change
/// between steps shows at the first step after it.
pub(crate) fn drag_view_moved(cam: solidcraft_viewport::Camera) -> bool {
    DRAG.with(|g| {
        g.borrow_mut().as_mut().is_some_and(|d| {
            let relaid = std::mem::take(&mut d.relaid);
            match d.view.as_mut() {
                Some((_, before)) => std::mem::replace(before, cam) != cam || relaid,
                None => false,
            }
        })
    })
}

/// Start dragging `dragged`'s text, which is at `text` now, from the pointer at `press` (both in
/// the sketch's coordinates, or on paper for a drawing's).
pub(crate) fn begin_drag(app: &SolveApp, dragged: Dragged, text: Vec2, press: Vec2) {
    begin_group_drag(app, vec![(dragged, text)], press);
}

/// Start dragging several things at once, each from where it is now (`items`), by the pointer's
/// way from `press`: a drawing's selection moves together, one undo step for the whole drag.
pub(crate) fn begin_group_drag(app: &SolveApp, items: Vec<(Dragged, Vec2)>, press: Vec2) {
    begin(app, items, press, false, false);
}

/// Start dragging things on a drawing's sheet as a view drags: the sheet shows them where they go
/// ([`preview`]) and nothing changes until the pointer lets go ([`drag_finish`]), so a drag costs
/// one command however long it is. With `rests`, what the sheet shows also moves there while the
/// pointer rests ([`PAUSE`]), in the drag's one undo step.
pub(crate) fn begin_preview_drag(app: &SolveApp, items: Vec<(Dragged, Vec2)>, press: Vec2, rests: bool) {
    begin(app, items, press, true, rests);
}

fn begin(app: &SolveApp, items: Vec<(Dragged, Vec2)>, press: Vec2, preview: bool, rests: bool) {
    if items.is_empty() {
        return;
    }
    let start = crate::undo_merge::GestureStart::of(&app.session.undo);
    let owned = undo_top(app);
    DRAG.with(|g| {
        *g.borrow_mut() = Some(Drag {
            items,
            start,
            press,
            moved: Vec2::ZERO,
            pointer: Vec2::ZERO,
            snap: None,
            preview,
            rests,
            applied: Vec2::ZERO,
            still: 0,
            owned,
            stepped: false,
            view: None,
            tile: None,
            relaid: false,
            screen: None,
        })
    });
}

/// Snap the drag just begun, of a table whose box is `moving`, onto `lines` (the drawing border's
/// inside, the title block, the other tables), within `reach` millimetres.
pub(crate) fn snap_drag(lines: cad_geom::EdgeSnap, moving: cad_geom::Aabb2, reach: f64) {
    DRAG.with(|g| {
        if let Some(drag) = g.borrow_mut().as_mut() {
            drag.snap = Some(TableSnap { lines, moving, reach, off: false });
        }
    });
}

/// Whether the table being dragged leaves its lines alone for now: the suppress-snap keys are held.
pub(crate) fn hold_snap(off: bool) {
    DRAG.with(|g| {
        if let Some(snap) = g.borrow_mut().as_mut().and_then(|drag| drag.snap.as_mut()) {
            snap.off = off;
        }
    });
}

/// The view moved under a value drag (a trackpad pan or zoom, which leaves the pointer and the
/// button as they were): the pointer's new sketch point `at` becomes where the drag carries on
/// from, so the value stays put now and later follows only the pointer's own motion.
pub(crate) fn rebase_drag(at: Vec2) {
    DRAG.with(|g| {
        if let Some(d) = g.borrow_mut().as_mut() {
            d.press = at - d.applied;
        }
    });
}

/// Record where on screen the pointer stood at the value drag's step just taken (see
/// [`Drag::screen`]).
pub(crate) fn note_drag_screen(at: Pos2) {
    DRAG.with(|g| {
        if let Some(d) = g.borrow_mut().as_mut() {
            d.screen = Some(at);
        }
    });
}

/// Where on screen the pointer stood at the value drag's last step (see [`Drag::screen`]).
pub(crate) fn drag_screen() -> Option<Pos2> {
    DRAG.with(|g| g.borrow().as_ref().and_then(|d| d.screen))
}

/// Is a dimension text being dragged?
pub fn dragging() -> bool {
    DRAG.with(|g| g.borrow().is_some())
}

/// The dimension being dragged, if any.
pub(crate) fn dragged() -> Option<Dragged> {
    DRAG.with(|g| g.borrow().as_ref().and_then(|d| d.items.first().map(|(item, _)| item.clone())))
}

/// Move what is dragged so it follows the pointer (at `to`, sketch coordinates, or paper for a
/// drawing's sheet); one undo step for the whole drag.
pub fn drag_to(app: &mut SolveApp, to: Vec2) {
    let Some(drag) = DRAG.with(|g| g.borrow().clone()) else { return };
    let way = to - drag.press;
    // Back where it was pressed, nothing has moved, however near a line the table lay.
    let snap = drag.snap.as_ref().filter(|s| !s.off && way != Vec2::ZERO);
    let by = snap.map_or(way, |s| s.lines.snap(s.moving, way, s.reach).by);
    if drag.preview {
        // While the pointer moves, only the way: the sheet shows it. Once it rests, the way so far
        // moves, in the drag's one undo step, unless the drag doesn't rest.
        let still = if way == drag.pointer { drag.still.saturating_add(1) } else { 0 };
        let mut drag = drag;
        // A provisional design (its tab still rebuilding) queues commands to run after the
        // rebuild, where Esc can't take them back: only the release moves it, once.
        if drag.rests && still == PAUSE && by != drag.applied && !app.session.provisional && move_sheet_items(app, &mut drag, by, false) {
            drag.applied = by;
        }
        DRAG.with(|g| {
            if let Some(going) = g.borrow_mut().as_mut() {
                (going.moved, going.pointer, going.still, going.applied, going.owned, going.stepped) =
                    (by, way, still, drag.applied, drag.owned, drag.stepped);
            }
        });
        return;
    }
    let encode = solidcraft_engine::doc::ids::encode;
    let (mut objects, mut labels) = (Vec::new(), Vec::new());
    for (item, from) in &drag.items {
        match item {
            Dragged::Sketch(id) => {
                let at = *from + by;
                // One that can't go there stays where it is; the rest still move.
                let _ = app.session.execute("sketch.dimension_text", &json!({"dimension": id, "at": [at.x, at.y]}));
                // Folded one by one: a full history drops its oldest step for each step added.
                drag.start.fold(&mut app.session.undo);
            }
            Dragged::Plane { sketch, id, .. } => {
                let at = *from + by;
                let _ = app.session.execute("sketch.dimension_text", &json!({"sketch": sketch, "dimension": id, "at": [at.x, at.y]}));
            }
            Dragged::Annotation { id, frame, .. } => {
                let at = *from + by;
                let (command, key) = if *frame { ("annotation.frame.edit", "frame") } else { ("annotation.datum.edit", "datum") };
                let _ = app.session.execute(command, &json!({key: id, "set": {"at": [at.x, at.y]}}));
            }
            Dragged::Weld { id, axes, across, .. } => {
                let at = *from + by;
                let mut offset = [0.0; 3];
                offset[axes[0]] = at.x;
                offset[axes[1]] = at.y;
                offset[axes[2]] = *across;
                let _ = app.session.execute("weld.symbol.place", &json!({"id": id, "offset": offset}));
            }
            Dragged::WeldArrow { id, length, offset, course, .. } => {
                let at = *from + by;
                let along = match course {
                    None => (at.x / length).clamp(0.0, 1.0),
                    // to the place nearest the pointer, of those near where the arrow is by now
                    Some((pressed, places)) => {
                        let now = app.session.doc.welds.iter().find(|w| w.id == *id).and_then(|w| w.symbol_place?.along);
                        let pointer = Pos2::new(at.x as f32, at.y as f32);
                        let Some(to) = crate::canvas::path_drag_to(places, now.unwrap_or(*pressed), 0.25, pointer) else { continue };
                        // (on over the start of a closed one)
                        if (0.0..=1.0).contains(&to) { to } else { to.rem_euclid(1.0) }
                    }
                };
                let mut place = json!({"id": id, "along": along});
                if let Some(offset) = offset {
                    place["offset"] = json!(offset);
                }
                let _ = app.session.execute("weld.symbol.place", &place);
            }
            Dragged::Drawing(id) => objects.push(encode(*id)),
            Dragged::Label(view) => labels.push(encode(*view)),
            Dragged::BalloonTip(id) => {
                let at = *from + by;
                let _ = app.session.execute("drawing.balloon.edit", &json!({"balloon": encode(*id), "set": {"tip": [at.x, at.y]}}));
            }
        }
    }
    // The sheet's things all move by one command, by the way the pointer has gone since the last step:
    // each moves its own place, and what can't go stays where it is.
    let step = by - drag.moved;
    if (!objects.is_empty() || !labels.is_empty())
        && (step.x != 0.0 || step.y != 0.0)
        && app.session.execute("drawing.object.move", &json!({"objects": objects, "labels": labels, "by_mm": [step.x, step.y]})).is_ok()
    {
        DRAG.with(|g| {
            if let Some(going) = g.borrow_mut().as_mut() {
                going.moved = by;
            }
        });
    }
    DRAG.with(|g| {
        if let Some(going) = g.borrow_mut().as_mut() {
            going.applied = by;
        }
    });
    // Each step keeps the design as it was before it: the first, from before the drag, undoes it all.
    drag.start.fold(&mut app.session.undo);
}

/// Start dragging the text of the annotation plane dimension under `press` in the model view, or
/// the feature control frame or datum feature drawn there (true: one took the drag). The pointer's
/// place on the plane is where it meets the plane.
pub(crate) fn plane_drag_start(app: &SolveApp, proj: &Proj, press: Pos2) -> bool {
    if let Some(d) = model_hit(press)
        && let Some((plane, text)) = d.on_plane.map(|b| *b)
        && let Some(at) = on_plane(proj, &plane, press)
    {
        begin_drag(app, Dragged::Plane { sketch: d.sketch, id: d.id, plane }, text, at);
        return true;
    }
    // (on a joint that turns, along all of it: its straight run is but a piece of it, or a point)
    if let Some((arrow, from)) = crate::model_weld_symbols::course_drag(app, proj, press)
        && let Dragged::WeldArrow { plane, .. } = &arrow
        && let Some(at) = on_plane(proj, plane, press)
    {
        begin_drag(app, arrow, from, at);
        return true;
    }
    // A weld symbol's arrowhead before the symbol: it sits under the leader's end, off the ink.
    if let Some((id, plane, from, length, offset)) = crate::model_weld_symbols::arrow_drag(proj, press)
        && let Some(at) = on_plane(proj, &plane, press)
    {
        begin_drag(app, Dragged::WeldArrow { id, plane, length, offset, course: None }, from, at);
        return true;
    }
    if let Some((id, plane, axes, from, across)) = crate::model_weld_symbols::symbol_drag(proj, press)
        && let Some(at) = on_plane(proj, &plane, press)
    {
        begin_drag(app, Dragged::Weld { id, plane, axes, across }, from, at);
        return true;
    }
    let Some((id, kind)) = crate::model_annotations::hit(app, proj, press) else { return false };
    let Some((plane, [x, y])) = crate::model_annotations::place_of(app, id) else { return false };
    let Some(at) = on_plane(proj, &plane, press) else { return false };
    let frame = kind == crate::model_annotations::Kind::Frame;
    begin_drag(app, Dragged::Annotation { id, frame, plane }, Vec2::new(x, y), at);
    true
}

/// The plane of the annotation plane dimension being dragged, if one is.
pub(crate) fn dragged_plane() -> Option<solidcraft_kernel::api::record::Plane> {
    match dragged()? {
        Dragged::Plane { plane, .. } | Dragged::Annotation { plane, .. } | Dragged::Weld { plane, .. } | Dragged::WeldArrow { plane, .. } => {
            Some(plane)
        }
        _ => None,
    }
}

/// Where the pointer at `p` meets `plane`, in the plane's coordinates.
pub(crate) fn on_plane(proj: &Proj, plane: &solidcraft_kernel::api::record::Plane, p: Pos2) -> Option<Vec2> {
    let (o, d) = proj.ray(p);
    plane.intersect_ray(o, d).map(|w| plane.to_local(w))
}

thread_local! {
    /// The window whose press under way was found off every value (see [`decline_value_drag`]).
    static VALUE_DRAG_DECLINED: std::cell::Cell<Option<egui::ViewportId>> = const { std::cell::Cell::new(None) };
}

/// The Dimension tool's press under way in the window `viewport` did not start on a value: it
/// stays the tool's until that window's button is let go, rather than being tested again on every
/// frame of its drag. Each window has its own button, so another window's paint, its Primary up,
/// does not end it.
pub(crate) fn decline_value_drag(viewport: egui::ViewportId) {
    VALUE_DRAG_DECLINED.set(Some(viewport));
}

/// Whether [`decline_value_drag`] was called for the press under way in the window `viewport`.
pub(crate) fn value_drag_declined(viewport: egui::ViewportId) -> bool {
    VALUE_DRAG_DECLINED.get() == Some(viewport)
}

thread_local! {
    /// The window whose pointer holds the Dimension tool's value drag (see [`own_value_drag`]).
    static VALUE_DRAG_OWNER: std::cell::Cell<Option<egui::ViewportId>> = const { std::cell::Cell::new(None) };
}

/// A value drag just started in the window `viewport` (with the Dimension tool or none): only
/// that window's pointer moves or ends it, since each window has its own button state.
fn own_value_drag(viewport: egui::ViewportId) {
    VALUE_DRAG_OWNER.set(Some(viewport));
}

/// Whether the window `viewport` may move or end the value drag under way: the one it started
/// in, or any window for a drag that has no window (a scripted one).
pub(crate) fn value_drag_owned_by(viewport: egui::ViewportId) -> bool {
    VALUE_DRAG_OWNER.get().is_none_or(|owner| owner == viewport)
}

/// The window `viewport`'s press was let go: its next one may start a value drag again.
pub(crate) fn forget_declined_value_drag(viewport: egui::ViewportId) {
    if VALUE_DRAG_DECLINED.get() == Some(viewport) {
        VALUE_DRAG_DECLINED.set(None);
    }
}

/// Stop dragging, with no more commands: a drag shown as a preview leaves everything where it was
/// (Esc, or navigation taking the pointer).
pub fn drag_end() {
    VALUE_DRAG_OWNER.set(None);
    DRAG.with(|g| *g.borrow_mut() = None);
}

/// Stop dragging as [`drag_finish`] does, then run `command` as the drag's last step, inside its one
/// undo step: a preview's move lands first, so the command sees the dimension where it was let go.
pub(crate) fn finish_drag_with(app: &mut SolveApp, command: &str, params: &serde_json::Value) -> Result<(), String> {
    let Some(mut drag) = DRAG.with(|g| g.borrow_mut().take()) else { return Ok(()) };
    // Taken before the move lands: the move and the command fold together, above what ran meanwhile.
    let fold = drag.preview.then(|| drag.fold_point(app));
    if drag.preview && drag.moved != drag.applied {
        let to = drag.moved;
        move_sheet_items(app, &mut drag, to, true);
    }
    let done = app.session.execute(command, params).map(|_| ()).map_err(|e| e.to_string());
    match fold {
        Some((design, keep)) => fold_above(app, design, keep),
        None => drag.start.fold(&mut app.session.undo),
    }
    done
}

/// What a sheet drag shown as a preview moves, each from where it was when the drag began, how much
/// further than the sheet now draws it the pointer has gone, and the pointer's whole way.
pub(crate) fn preview() -> Option<(Vec<(Dragged, Vec2)>, Vec2, Vec2)> {
    DRAG.with(|g| g.borrow().as_ref().filter(|drag| drag.preview).map(|drag| (drag.items.clone(), drag.moved - drag.applied, drag.moved)))
}

/// Stop a sheet drag shown as a preview where it began (Esc): what moved while the pointer rested
/// goes back, by undoing the drag's one step.
pub(crate) fn drag_cancel(app: &mut SolveApp) {
    let Some(drag) = DRAG.with(|g| g.borrow_mut().take()) else { return };
    // Only the drag's own step: a command run while the button was held (a Delete, say) stays.
    if drag.preview
        && drag.stepped
        && drag.on_top(app)
        && let Err(error) = app.run("edit.undo", json!({}))
    {
        app.set_status(error, true);
    }
}

/// Stop dragging where the pointer let go. A sheet drag shown as a preview moves the rest of its way
/// now, in its one undo step: `drawing.object.move`, or `drawing.balloon.edit` for an arrow tip.
pub(crate) fn drag_finish(app: &mut SolveApp) {
    let Some(mut drag) = DRAG.with(|g| g.borrow_mut().take()) else { return };
    if drag.preview && drag.moved != drag.applied {
        let to = drag.moved;
        move_sheet_items(app, &mut drag, to, true);
    }
}

/// Moves what a sheet drag shown as a preview drags to the pointer's way `to`, from the way already
/// moved, in the drag's one undo step (true: it moved). `report` puts a refusal in the status bar:
/// on release, not while the pointer rests. When another command ran since the drag's own last
/// step, that step is no longer on top: this move is a step of its own, and the other command's
/// stays.
fn move_sheet_items(app: &mut SolveApp, drag: &mut Drag, to: Vec2, report: bool) -> bool {
    // Where this move's steps fold to, keeping one step for the drag.
    let before = undo_top(app);
    let (design, keep) = drag.fold_point(app);
    let encode = solidcraft_engine::doc::ids::encode;
    let run = |app: &mut SolveApp, id: &str, params: serde_json::Value| match app.run(id, params) {
        Ok(_) => true,
        Err(error) => {
            if report {
                app.set_status(error, true);
            }
            false
        }
    };
    let (mut objects, mut labels, mut moved) = (Vec::new(), Vec::new(), true);
    for (item, from) in &drag.items {
        match item {
            Dragged::Drawing(id) => objects.push(encode(*id)),
            Dragged::Label(view) => labels.push(encode(*view)),
            Dragged::BalloonTip(id) => {
                let at = *from + to;
                moved &= run(app, "drawing.balloon.edit", json!({"balloon": encode(*id), "set": {"tip": [at.x, at.y]}}));
            }
            // Never shown as a preview: they move as the pointer goes ([`drag_to`]).
            Dragged::Sketch(_) | Dragged::Plane { .. } | Dragged::Annotation { .. } | Dragged::Weld { .. } | Dragged::WeldArrow { .. } => {}
        }
    }
    let step = to - drag.applied;
    if !objects.is_empty() || !labels.is_empty() {
        moved &= run(app, "drawing.object.move", json!({"objects": objects, "labels": labels, "by_mm": [step.x, step.y]}));
    }
    // Each move keeps the design as it was before the drag: one undo step for the whole drag.
    fold_above(app, design, keep);
    drag.stepped |= undo_top(app) != before;
    drag.owned = undo_top(app);
    moved
}

/// [`label`] for a dimension drawn as `frame`: an ellipse's minor half-axis is a length, as
/// it is measured to its axis end, so it has no R.
pub fn frame_label(frame: &DimFrame, k: &ConstraintKind, expr: Option<&str>, driven: bool, units: &str, decimals: u8, angle_decimals: u8) -> String {
    label_marked(k, !matches!(frame, DimFrame::HalfAxis { .. }), expr, driven, units, decimals, angle_decimals)
}

/// The text shown for a dimension: the value (R / ⌀ for radius and diameter, degrees for
/// angles), "fx: value" when an expression drives it, in parentheses when driven.
pub fn label(k: &ConstraintKind, expr: Option<&str>, driven: bool, units: &str, decimals: u8, angle_decimals: u8) -> String {
    label_marked(k, true, expr, driven, units, decimals, angle_decimals)
}

fn label_marked(k: &ConstraintKind, radius_mark: bool, expr: Option<&str>, driven: bool, units: &str, decimals: u8, angle_decimals: u8) -> String {
    if matches!(k, ConstraintKind::Angle { .. })
        && let Some(ratio) = expr.filter(|e| e.contains(':'))
    {
        let text = tr!("sketch.taper_label", diameter = DIAMETER_SIGN, ratio = ratio);
        return if driven { format!("({text})") } else { text };
    }
    let v = k.value().unwrap_or(0.0);
    // Retain deliberately authored trailing zeros in a four-place inch literal too.
    let authored_four = units == "in"
        && expr.is_some_and(|e| {
            e.trim().strip_suffix("in").map(str::trim).is_some_and(|number| {
                number.parse::<f64>().is_ok()
                    && number.split_once('.').is_some_and(|(_, fraction)| fraction.len() >= 4 && fraction.bytes().all(|b| b.is_ascii_digit()))
            })
        });
    let decimals = if authored_four { decimals.max(4) } else { decimals };
    // A length says its unit, as the value inputs and the pointer's coordinates do (#1155).
    let num = if k.is_angle() {
        format!("{:.*}°", usize::from(angle_decimals.min(6)), v.to_degrees())
    } else {
        format!("{} {units}", crate::prefs::length_number(v, units, decimals))
    };
    let num = match k {
        ConstraintKind::Radius { .. } if radius_mark => format!("R{num}"),
        ConstraintKind::Diameter { .. } | ConstraintKind::LinearDiameter { .. } => format!("{DIAMETER_SIGN}{num}"),
        _ => num,
    };
    let plain = expr.is_none_or(|e| {
        let e = e.trim();
        let e = ["mm", "cm", "in", "ft", "m", "deg", "rad", "°"].iter().find_map(|unit| e.strip_suffix(unit)).unwrap_or(e);
        crate::ui_kit::parse_number(e).is_some()
    });
    let text = if plain { num } else { format!("fx: {num}") };
    if driven { format!("({text})") } else { text }
}

/// Remove only the current design unit from a displayed length dimension. The editor
/// retains its units; angle labels keep their degree symbol. Driven labels end in a
/// closing parenthesis, so the unit is removed from just before that mark (#16315).
/// How many like features a dimension measures, before its text: `4X ` under ASME Y14.5, `4× `
/// under ISO, nothing for one.
pub(crate) fn count_prefix(count: Option<u32>, asme: bool) -> String {
    count.filter(|n| *n > 1).map(|n| format!("{n}{} ", if asme { 'X' } else { '×' })).unwrap_or_default()
}

pub(crate) fn canvas_label(label: String, design_unit: &str, hide_design_unit: bool) -> String {
    if !hide_design_unit {
        return label;
    }
    let unit = format!(" {design_unit}");
    if let Some(number) = label.strip_suffix(&unit) {
        return number.to_string();
    }
    if let Some(number) = label.strip_suffix(')').and_then(|text| text.strip_suffix(&unit)) {
        return format!("{number})");
    }
    label
}

/// Draw the active sketch's dimensions and remember where they are for picking.
pub fn show(app: &mut SolveApp, ui: &egui::Ui, painter: &egui::Painter, proj: &Proj) {
    DRAFT_TEXT.with(|d| d.set(None));
    DRAFT_OBSTACLE.with(|d| d.set(None));
    HOVER_TIP.with(|t| *t.borrow_mut() = None);
    let mut drawn = Vec::new();
    let editor_draft = EDIT.with(|edit| {
        let mut edit = edit.borrow_mut();
        if edit.as_ref().and_then(|e| e.draft.as_ref()).is_some_and(|d| !d.valid(app)) {
            *edit = None;
        }
        let e = edit.as_mut()?;
        let current = e.draft.as_ref()?.at;
        let on_pad =
            PAD_AT.get().is_some_and(|(at, rect)| at == e.opened && ui.input(|i| i.pointer.interact_pos().is_some_and(|p| rect.contains(p))));
        // While the name prompt is open the text stays put: the pointer is on its way to the prompt.
        if e.naming.is_none()
            && let Some(live) = e.live.as_mut()
        {
            // The text follows the pointer once it leaves the pick on the open canvas. Hovering
            // a covering panel (such as the Sketch Palette's orientation row) keeps the
            // text where it is rather than snapping it to the stale pick hover (#26398).
            let pointer = ui
                .input(|i| i.pointer.hover_pos())
                .filter(|p| proj.rect.contains(*p) && !over_orientation_control(*p) && !crate::shell::covered(app, *p));
            if !live.moved && pointer.is_some_and(|p| live.origin.is_none_or(|o| o.distance(p) > 4.0)) {
                live.moved = true;
            }
            let hover = app.tool.as_ref().and_then(|t| t.hover.as_ref()).map(|h| h.0);
            // Pad taps edit the value; hovering a pen outside it still places the text.
            if live.moved
                && !on_pad
                && pointer.is_some()
                && let Some(at) = hover
                && current != Some(at)
            {
                move_text(app, e, at);
            }
        }
        let draft = e.draft.as_mut()?;
        if e.expr != draft.checked_expr {
            let expr = e.expr.clone();
            reevaluate(app, draft, &expr);
        }
        Some((e.param.clone(), draft.clone()))
    });
    let placing = !editing();
    // While a value is typed the whole sketch, its other dimensions included, is drawn as the
    // value would leave it (#11584); placing one only measures, so nothing moves.
    let typed = preview_world(app);
    let draft = editor_draft.or_else(|| placing.then(|| placement_preview(app)).flatten());
    let st = typed.clone().unwrap_or_else(|| crate::open_meshing::shown_world(app));
    let Some(ss) = app.session.active_sketch.and_then(|s| st.sketch(s)) else {
        set_drawn_in((ui.ctx().viewport_id(), proj.rect), app.viewport.tile, Vec::new());
        CURVE_LINES.set(None);
        // Only a finished sketch's dimension edited from the model view stays open, at its text.
        let model = EDIT.with(|e| {
            let mut e = e.borrow_mut();
            let keep = e.as_ref().and_then(|x| x.sketch).is_some_and(|s| app.session.active_sketch.is_none() && st.sketch(s).is_some());
            // A box open on a drawing's sheet belongs to the sheet page, which paints beside a Model
            // card in the same frame: this view neither closes it nor paints it.
            let on_sheet = e.as_ref().is_some_and(|x| x.sheet.is_some());
            if !keep && !on_sheet {
                *e = None;
            } else if let Some(x) = e.as_mut()
                && let Some(d) = MODEL.with(|m| m.borrow().iter().find(|d| d.param.as_deref() == Some(x.param.as_str())).cloned())
            {
                x.at = Some(d.text.center());
            }
            keep
        });
        if model {
            window::paint(app, painter, proj);
            edit_box(app, ui.ctx());
        }
        return;
    };
    // The spot Automatic placement chose is the view's the pointer is in, where the click will
    // land: another view drawing the same sketch (a second Model view, a passive tile) painted
    // between the preview and the click neither clears it nor replaces it with a spot chosen at
    // its own scale (#29997 review).
    let pointer_here = ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| proj.rect.contains(p) && !crate::shell::covered(app, p));
    if pointer_here {
        AUTO_SPOT.with(|s| *s.borrow_mut() = None);
    }
    // Editing a sketch closes a value opened from the model view.
    EDIT.with(|e| {
        let mut e = e.borrow_mut();
        if e.as_ref().is_some_and(|x| x.sketch.is_some()) {
            *e = None;
        }
    });
    let sk = &ss.sketch;
    if sk.view.hide_dimensions {
        set_drawn_in((ui.ctx().viewport_id(), proj.rect), app.viewport.tile, Vec::new());
        // The dimension a name was being asked for is no longer shown: its prompt goes with it,
        // or it would wait unseen and keep clicks from the view.
        name_prompt::close_alone();
        if draft.is_none() {
            if EDIT.with(|edit| edit.borrow().as_ref().is_some_and(|edit| edit.show_when_hidden)) {
                window::paint(app, painter, proj);
                edit_box(app, ui.ctx());
            }
            return;
        }
    }
    let tk = Tokens::get();
    // Collected for the first dimension drawn: a large sketch without one does not pay for them.
    let curves = LazyCell::new(|| curve_lines(app, typed.as_ref(), ss, proj));
    let is_sel = |id: &str| app.session.selection.iter().any(|s| matches!(s, Sel::SketchConstraint { id: x } if x == id));
    let hover =
        ui.input(|i| i.pointer.hover_pos()).filter(|_| !crate::viewport::sketch_dragging(app) && ui.rect_contains_pointer(proj.rect)).and_then(hit);
    let font = FontId::monospace(tk.font_body * crate::prefs::dimension_text_scale(&app.preferences));
    let centres = chain_centres(sk);
    let draft_sketch = draft.as_ref().and_then(|(_, d)| d.preview.sketch(d.sketch));
    let draft_centres = draft_sketch.map(|solved| chain_centres(&solved.sketch));
    // A driven draft is keyed by its constraint id (it has no parameter).
    let ours = |c: &solidcraft_engine::sketch::Constraint| {
        draft.as_ref().is_some_and(|(param, _)| c.param.as_deref() == Some(param.as_str()) || (c.driven && c.id == *param))
    };
    // Drawn from the typed value's solve, the sketch already holds the draft: it is told apart
    // by its parameter, as below.
    let mut constraints = sk.constraints.iter().filter(|c| typed.is_none() || !ours(c)).map(|c| (ss, c, false)).collect::<Vec<_>>();
    if let Some(source) = draft_sketch {
        constraints.extend(source.sketch.constraints.iter().filter(|c| ours(c)).map(|c| (source, c, true)));
    }
    // Text boxes already drawn this frame, in draw order: a later dimension that would land
    // on one of them steps clear of it (#44).
    let mut placed: Vec<Rect> = Vec::new();
    let held = crate::sketch_group_canvas::held_set(&ss.sketch);
    let hidden = crate::sketch_group_canvas::hidden_set(&ss.sketch);
    for (source, c, is_draft) in constraints {
        if !is_draft && (ss.sketch.view.hide_dimensions || hidden.contains(c.id.as_str())) {
            continue;
        }
        let sk = &source.sketch;
        let centres = if is_draft { draft_centres.as_ref().unwrap_or(&centres) } else { &centres };
        let to = |p: Vec2| proj.to_screen(source.plane.to_world(p));
        // A draft is drawn as it will be added: with the preference it was made with.
        let half_axes =
            if is_draft { draft.as_ref().map_or(app.preferences.ellipse_axes, |(_, d)| d.half_axes) } else { app.preferences.ellipse_axes };
        let display_doc =
            if is_draft { draft.as_ref().map(|(_, d)| d.preview_doc.as_ref()).unwrap_or(app.session.doc.as_ref()) } else { app.session.doc.as_ref() };
        let expr = c.param.as_ref().and_then(|p| display_doc.param(p)).map(|p| p.expr.as_str());
        let ratio = taper_ratio(display_doc, sk, &c.id, expr);
        let reversed = reversed_taper(&c.kind, ratio.as_deref());
        let expr = ratio.as_deref().or(expr);
        let shown = reversed.as_ref().unwrap_or(&c.kind);
        let Some(frame) = shown_frame(half_axes, sk, shown, c.text) else { continue };
        let anchor = match frame {
            DimFrame::Linear { p0, p1, .. } => (p0 + p1) * 0.5,
            DimFrame::Radial { center, .. } | DimFrame::ArcLength { center, .. } | DimFrame::HalfAxis { center, .. } => center,
            DimFrame::Angular { vertex, .. } => vertex,
        };
        let Some(px) = mm_per_pixel(to, anchor) else { continue };
        let failing = source.report.failing.contains(&c.id);
        let col = if failing {
            crate::viewport::Conflict::glyph_colour(app, &tk)
        } else if is_sel(&c.id) || hover.as_deref() == Some(c.id.as_str()) {
            tk.accent
        } else if !is_draft && held.contains(c.id.as_str()) {
            // A group holds it: kept, not solved, until the group is ungrouped.
            crate::prefs::dimension_colour(&app.preferences, c.driven).gamma_multiply(crate::sketch_group_canvas::HELD_FADE)
        } else {
            crate::prefs::dimension_colour(&app.preferences, c.driven)
        };
        let galley = painter.layout_no_wrap(
            canvas_label(
                frame_label(&frame, &c.kind, expr, c.driven, &app.session.doc.units, app.preferences.length_decimals, app.preferences.angle_decimals),
                &app.session.doc.units,
                app.ui.dimension_hide_design_unit,
            ),
            font.clone(),
            col,
        );
        let size = galley.size() + vec2(6.0, 2.0);
        let half = Vec2::new(f64::from(size.x) * 0.5 * px, f64::from(size.y) * 0.5 * px);
        // Unplaced linear dimensions sit outside the shape they measure.
        let away = first_point(sk, &c.kind).and_then(|p| centres.get(p).copied()).unwrap_or(anchor);
        let reach = dim_reach(sk, shown);
        let mut text = c.text.or_else(|| default_text(&frame, away, px, half));
        // Automatic placement (#29994): the dimension being placed takes the most readable spot
        // on the pointer's side, against everything drawn before it (it is drawn last), and
        // that spot is what Enter or the check adds.
        // Only the Dimension tool's draft: a quick-size tap's draft keeps its usual spot.
        if is_draft && pointer_here && places_value(app) {
            let centred = app.preferences.dimension_values_centred;
            let others: Vec<([Pos2; 2], bool)> = drawn
                .iter()
                .flat_map(|d: &Drawn| d.segs.iter().enumerate().map(|(i, s)| (*s, i < d.extension_segs)).chain(d.marks.iter().map(|s| (*s, false))))
                .collect();
            // Panels over the view, and the constraint glyphs already drawn: a value is never
            // put over a glyph.
            let mut covering = crate::shell::covered_rects(app);
            // this view's own glyphs: another Model window's lie at its own camera (#29997 review)
            covering.extend(crate::sketch_tools::glyph_rects_in((ui.ctx().viewport_id(), proj.rect), crate::sketch_tools::glyph_px_now()));
            let scene = auto_place::Scene { texts: &placed, lines: &others, curves: &curves.screen, canvas: proj.rect, covered: &covering };
            let pointer = text.unwrap_or_else(|| default_text_offset(&frame, px, half));
            // A spot keeps the frame, and for an ellipse's half-axis the end the command will take
            // from it: the end on the text's side (#29994 review).
            // An angle's spot also stays inside the sector it measures in the sketch the command
            // reads it against (before the solve), so the command measures the same sector.
            let sector = unsolved_sector(app, &c.kind, pointer);
            let same = |s: Vec2| {
                shown_frame(half_axes, sk, shown, Some(s)) == Some(frame)
                    && keeps_half_axis_end(sk, &c.kind, solidcraft_engine::sketch::decode_text(&frame, s))
                    && keeps_sector(&c.kind, sector, s)
            };
            let automatic = if auto_place() {
                let same = |s: Vec2| (!centred || auto_place::is_in_the_middle(&frame, s)) && same(s);
                auto_place::choose(&frame, pointer, px, half, reach, size, &to, &same, &scene)
            } else {
                None
            };
            // The middle at the pointer's distance (#26661), also when no automatic spot is clear.
            let spot = automatic.or_else(|| centred.then(|| auto_place::in_the_middle(&frame, pointer)).filter(|s| same(*s)));
            if let Some(spot) = spot {
                text = Some(spot);
            }
            let key = draft.as_ref().map(|(param, _)| param.clone());
            // An ellipse's half-axis is drawn as a distance from its centre to an axis end; the
            // command reads which half-axis from where the value is, so a spot elsewhere could
            // set the other one, and `aligned` would make it the minor radius. Its type is
            // named instead (#29994 review).
            let measured = ellipse_half_axis(sk, &c.kind).or_else(|| linear_orientation(&c.kind));
            AUTO_SPOT.with(|s| {
                *s.borrow_mut() =
                    key.zip(spot).map(|(k, spot)| (k, spot, c.kind.clone(), measured, solidcraft_engine::sketch::decode_text(&frame, spot), pointer))
            });
        } else if is_draft && places_value(app) {
            // The pointer is over a panel or in another view: the spot chosen in the view the
            // pointer left is still what Enter adds, so it is what this draft shows (#29997
            // review).
            let key = draft.as_ref().map(|(param, _)| param.as_str());
            let kept = AUTO_SPOT
                .with(|s| s.borrow().as_ref().filter(|(k, _, kind, ..)| Some(k.as_str()) == key && *kind == c.kind).map(|(_, stored, ..)| *stored));
            // A panel that grew over the kept spot since (More on the Sketch Palette) would hide
            // the value, and Enter would commit it there: the spot is dropped, and the draft and
            // Enter take the usual placement (#29997 review).
            let covering = crate::shell::covered_rects(app);
            let clear = |s: Vec2| {
                to(dim_layout_reaching(&frame, Some(s), px, half, reach).text)
                    .is_none_or(|t| !covering.iter().any(|r| r.intersects(Rect::from_center_size(t, size))))
            };
            match kept {
                Some(s) if clear(s) => text = Some(s),
                Some(_) => AUTO_SPOT.with(|s| *s.borrow_mut() = None),
                None => {}
            }
        }
        let mut lay = dim_layout_reaching(&frame, text, px, half, reach);
        // #44: a text that would land on an already-drawn dimension's text steps to the next
        // row — across the dimension line for a linear one, out from the centre for the rest —
        // so stacked dimensions read as rows instead of one overwriting the next.
        for _ in 0..6 {
            let Some(t) = to(lay.text) else { break };
            if !placed.iter().any(|q| q.expand(-0.5).intersects(Rect::from_center_size(t, size).expand(-0.5))) {
                break;
            }
            let row = (f64::from(size.y) + 2.0) * px;
            let base = text.unwrap_or_else(|| default_text_offset(&frame, px, half));
            text = Some(match frame {
                DimFrame::Linear { .. } => base + Vec2::new(0.0, row * if base.y < 0.0 { -1.0 } else { 1.0 }),
                _ => base + base.normalized().unwrap_or(Vec2::X) * row,
            });
            lay = dim_layout_reaching(&frame, text, px, half, reach);
        }
        let stroke = Stroke::new(1.0, col);
        let rim = app.preferences.dimension_rim.then_some(tk.sketch_halo);
        let mut segs = Vec::new();
        let mut marks = Vec::new();
        let mut extension_segs = 0;
        for (index, line) in lay.lines.iter().enumerate() {
            let pts: Vec<Pos2> = line.iter().filter_map(|q| to(*q)).collect();
            for w in pts.windows(2) {
                segs.push([w[0], w[1]]);
            }
            if index < lay.extensions {
                extension_segs = segs.len();
            }
            // The lines stop short of the sketch's curves, so no edge looks broken (#25124).
            for run in curves.gaps.clear_runs(&pts) {
                if let Some(rim) = rim {
                    crate::icons::markers::rounded_rim_line(painter, &run, 3.0, rim);
                }
                painter.add(Shape::line(run, stroke));
            }
        }
        for (tip, dir) in &lay.arrows {
            if let (Some(t), Some(back)) = (to(*tip), to(*tip - *dir * px)) {
                // The arrowhead's two sides, so a value placed later keeps clear of it too.
                let at = |p: Pos2| Vec2::new(f64::from(p.x), f64::from(p.y));
                let screen = |v: Vec2| egui::pos2(v.x as f32, v.y as f32);
                let sides = cad_geom::label_place::arrowhead_sides(at(t), at(back), 9.0, 3.0);
                marks.extend(sides.map(|[a, b]| [screen(a), screen(b)]));
                match rim {
                    Some(rim) => crate::icons::markers::dimension_arrow_rimmed(painter, t, back, col, rim),
                    None => crate::icons::markers::dimension_arrow(painter, t, back, col),
                }
            }
        }
        let Some(tc) = to(lay.text) else { continue };
        let r = Rect::from_center_size(tc, size);
        if is_draft {
            DRAFT_TEXT.with(|d| d.set(Some(r)));
            // Only a value Automatic placement placed makes the glyphs keep off it: with the
            // option off, or for a quick-size draft (which skips the chooser), the glyphs stay
            // where they are until the value is committed, as on main (#29997 review).
            if auto_place() && app.tool.as_ref().is_some_and(|t| t.kind == crate::tools::Kind::Dimension) {
                DRAFT_OBSTACLE.with(|d| d.set(Some(r)));
            }
        }
        placed.push(r);
        painter.rect_filled(r, tk.radius_sm / 2, tk.viewport_top.gamma_multiply(0.85));
        painter.galley(r.min + vec2(3.0, 1.0), galley, col);
        if matches!(frame, DimFrame::ArcLength { .. }) {
            // The arc-length mark over the value.
            let c0 = pos2_mid_top(r);
            let pts: Vec<Pos2> = (0..=12)
                .map(|i| {
                    c0 + vec2(5.0 * (std::f32::consts::PI * i as f32 / 12.0).det_cos(), -3.0 * (std::f32::consts::PI * i as f32 / 12.0).det_sin())
                })
                .collect();
            painter.add(Shape::line(pts, stroke));
        }
        if is_draft && !placing {
            EDIT.with(|edit| {
                if let Some(e) = edit.borrow_mut().as_mut() {
                    e.at = Some(tc);
                }
            });
        } else if !is_draft {
            let driven = c.driven.then(|| c.driven_param.clone()).flatten();
            drawn.push(Drawn { id: c.id.clone(), param: c.param.clone(), driven, text: r, segs, marks, extension_segs, at: lay.text });
        }
    }
    // #25276: the hovered dimension names its parameter and expression, so it can be reused
    // without opening the value box. It sits like a constraint glyph's label, clear of the cursor.
    // A named driven dimension (#29314) names its read-only parameter and what it measures.
    let tip = hover.as_deref().and_then(|id| {
        let d = drawn.iter().find(|d| d.id == id)?;
        if let Some(param) = d.param.as_deref() {
            let expr = editor_expression(app, app.session.active_sketch, param)?;
            return Some((d.text, tr!("ui.sketch_dimension_parameter_tip", name = param, expr = &expr)));
        }
        let name = d.driven.as_deref()?;
        let c = sk.constraints.iter().find(|c| c.id == id)?;
        let (_, expr) = crate::params_dialog::driven_expression(&app.session.doc, &c.kind)?;
        Some((d.text, tr!("ui.sketch_dimension_parameter_tip", name = name, expr = &expr)))
    });
    HOVER_TIP.with(|t| *t.borrow_mut() = tip.as_ref().map(|(_, text)| text.clone()));
    if let (Some((rect, text)), Some(at)) = (tip, ui.input(|i| i.pointer.hover_pos())) {
        let g = painter.layout(text, FontId::proportional(tk.font_small), tk.text, crate::sketch_tools::glyph_label_wrap_width(proj.rect));
        let chip = crate::sketch_tools::glyph_label_rect(at, rect, g.size() + vec2(6.0, 6.0), proj.rect);
        crate::scenario::publish_rect("sketch:dimension_tip", chip);
        painter.rect_filled(chip, tk.radius_sm.saturating_sub(1), tk.panel);
        painter.with_clip_rect(chip.intersect(painter.clip_rect())).galley(chip.min + vec2(3.0, 3.0), g, tk.text);
    }
    set_drawn_in((ui.ctx().viewport_id(), proj.rect), app.viewport.tile, drawn);
    window::paint(app, painter, proj);
    edit_box(app, ui.ctx());
}

/// The open sketch's curves on screen, which its dimensions keep clear of, and what they were
/// collected for. The model is held weakly: its address is not used again while this remembers it.
struct CurveLines {
    model: Weak<solidcraft_engine::doc::ModelState>,
    typed: bool,
    sketch: u64,
    curves: usize,
    plane: cad_values::Plane,
    view: u64,
    screen: Vec<Vec<Pos2>>,
    gaps: gap::Curves,
}

/// The open sketch's curves on screen, as the viewport draws them: from the display cache, or
/// sampled from `ss` while a typed value redraws the sketch (`typed`, the model solved with it).
/// Kept until the view, the model or the sketch changes.
fn curve_lines(
    app: &SolveApp,
    typed: Option<&Arc<solidcraft_engine::doc::ModelState>>,
    ss: &solidcraft_engine::doc::SolvedSketch,
    proj: &Proj,
) -> Rc<CurveLines> {
    let model = typed.cloned().unwrap_or_else(|| crate::open_meshing::session_world(&app.session));
    let ppp = app.viewport.pixels_per_point();
    let view = crate::sketch_display::projection_key(proj, ppp);
    // Taken out: lines no longer right are freed before the new ones take their room.
    let kept = CURVE_LINES.with_borrow_mut(Option::take).filter(|kept| {
        std::ptr::eq(kept.model.as_ptr(), Arc::as_ptr(&model))
            && (kept.typed, kept.sketch, kept.curves) == (typed.is_some(), ss.feature, ss.sketch.curves.len())
            && kept.plane == ss.plane
            && kept.view == view
    });
    if let Some(kept) = kept {
        CURVE_LINES.set(Some(kept.clone()));
        return kept;
    }
    let mut budget = solidcraft_engine::render::SamplingBudget::new(4096, 65_536);
    let mut screen = Vec::new();
    for index in 0..ss.sketch.curves.len() {
        #[cfg(test)]
        CURVES_COLLECTED.with(|n| n.set(n.get() + 1));
        let sampled = if typed.is_some() {
            Arc::new(crate::sketch_display::curve_with_budget(&ss.sketch, index, &ss.plane, proj, ppp, &mut budget))
        } else {
            crate::sketch_display::curve_sample(app, ss.feature, index, &ss.plane, proj)
        };
        for part in &sampled.parts {
            let mut run = Vec::new();
            for p in part {
                match proj.to_screen(*p) {
                    Some(q) => run.push(q),
                    None => screen.push(std::mem::take(&mut run)),
                }
            }
            screen.push(run);
        }
    }
    let gaps = gap::Curves::new(&screen);
    let lines = Rc::new(CurveLines {
        model: Arc::downgrade(&model),
        typed: typed.is_some(),
        sketch: ss.feature,
        curves: ss.sketch.curves.len(),
        plane: ss.plane,
        view,
        screen,
        gaps,
    });
    CURVE_LINES.set(Some(lines.clone()));
    lines
}

/// Millimetres per pixel at the sketch point `at`, along whichever of the sketch's x and y
/// directions looks longer on screen (`to`: sketch to screen). Seen nearly edge-on, one of them
/// points at the eye and looks a pixel long or less: sized from it alone, a dimension's text and
/// gaps grew so large that its lines ran across the window (#14826). Face-on both are the same.
/// A direction that does not project leaves the other to size it; with neither, there is no size.
pub(crate) fn mm_per_pixel(to: impl Fn(Vec2) -> Option<Pos2>, at: Vec2) -> Option<f64> {
    let a = to(at)?;
    let longest = [Vec2::X, Vec2::Y].into_iter().filter_map(|d| to(at + d)).map(|p| a.distance(p)).reduce(f32::max)?;
    let px = 1.0 / f64::from(longest).max(1e-9);
    px.is_finite().then_some(px)
}

/// A point a dimension measures (for the shape it belongs to).
fn first_point(sk: &solidcraft_engine::sketch::Sketch, k: &ConstraintKind) -> Option<usize> {
    use ConstraintKind::*;
    match *k {
        Length { l, .. } => sk.curves.get(l).and_then(|c| c.kind.point_ids().first().copied()),
        Distance { p, .. }
        | DistanceX { p, .. }
        | DistanceY { p, .. }
        | PointLineDistance { p, .. }
        | PointCircleDistance { p, .. }
        | LinearDiameter { p, .. } => Some(p),
        _ => None,
    }
}

fn pos2_mid_top(r: Rect) -> Pos2 {
    Pos2::new(r.center().x, r.top() - 1.0)
}

/// The inline value editor: Enter applies, Esc (or a click elsewhere) cancels.
/// Edit a dimension's value in place by its parameter (a new dimension from the Dimension tool:
/// its value is selected, so typing replaces it).
pub fn edit_param(app: &SolveApp, param: &str) {
    let expr = editor_expression(app, app.session.active_sketch, param).unwrap_or_default();
    EDIT.with(|e| {
        *e.borrow_mut() = Some(Edit {
            param: param.to_string(),
            expr,
            at: None,
            fresh: FRESH,
            wait: 10,
            draft: None,
            live: None,
            selection: None,
            owned: false,
            typed: false,
            shown: None,
            pending: None,
            caret: None,
            sketch: None,
            driven: None,
            params: Default::default(),
            sheet: None,
            create_variable: None,
            flip: None,
            opened: next_opened(),
            naming: None,
            show_when_hidden: false,
        })
    });
}

/// A lone value such as `10`, `-3`, `12.5`, `2,5`, `10 mm` or `45 deg`: a number, optionally
/// followed by a unit, with no operator or name.
fn is_plain_value(text: &str) -> bool {
    let t = text.trim();
    let t = t.strip_prefix(['-', '+']).unwrap_or(t);
    let digits = t.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(t.len());
    let (number, unit) = t.split_at(digits);
    number.chars().any(|c| c.is_ascii_digit()) && unit.trim().chars().all(|c| c.is_alphabetic() || matches!(c, '°' | '"' | '\''))
}

/// Insert a reference into the expression, using character offsets (not bytes). The rule:
/// - the field holds a lone value (a number, optionally with a unit: `10`, `10 mm`): the name
///   replaces the whole text, so `10` becomes `d10`;
/// - otherwise (an expression in progress such as `10 + ` or `2 * (`): the name goes in at the
///   cursor, replacing selected text, so `10 + ` becomes `10 + d10`; with no cursor it is
///   appended. Nothing else (spaces, operators) is added.
///
/// The cursor ends just after the name and the field keeps the keyboard.
fn insert_reference(ctx: &egui::Context, edit: &mut Edit, name: &str, selection: Option<egui::text::CCursorRange>) {
    edit.typed = true;
    let id = egui::Id::unique("sc_dim_edit");
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    let len = edit.expr.chars().count();
    let (start, end) = if is_plain_value(&edit.expr) {
        (0, len)
    } else {
        selection
            .or(edit.selection)
            .or_else(|| state.cursor.char_range())
            .map(|r| {
                let a = r.primary.index.0.min(len);
                let b = r.secondary.index.0.min(len);
                (a.min(b), a.max(b))
            })
            .unwrap_or((len, len))
    };
    let before: String = edit.expr.chars().take(start).collect();
    let after: String = edit.expr.chars().skip(end).collect();
    edit.expr = format!("{before}{name}{after}");
    edit.create_variable = None;
    clear_flip(edit);
    state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(start + name.chars().count()))));
    edit.selection = state.cursor.char_range();
    state.store(ctx, id);
    crate::ui_kit::keep_caret(ctx, id);
    ctx.memory_mut(|m| m.request_focus(id));
    edit.fresh = FRESH - 1;
    edit.owned = true;
    if let Some(live) = edit.live.as_mut() {
        live.typed = true;
    }
}

/// What a click while editing is on: another dimension (to insert, or to open), or the one being
/// edited, or neither.
pub(super) enum Hit {
    Other { param: Option<String>, model: Option<ModelDim>, id: Option<String> },
    Own,
}

pub(super) fn hit_while_editing_active(pos: Pos2, active_param: &str, sketch: bool) -> Option<Hit> {
    let (param, model, id) = if sketch {
        let d = model_hit(pos)?;
        (d.param.clone().or_else(|| d.driven.clone()), Some(d), None)
    } else {
        let id = hit(pos)?;
        let param = DRAWN.with(|d| d.borrow().iter().find(|d| d.id == id).and_then(|d| d.param.clone().or_else(|| d.driven.clone())));
        (param, None, Some(id))
    };
    if param.as_deref() == Some(active_param) { Some(Hit::Own) } else { Some(Hit::Other { param, model, id }) }
}

pub(super) fn hit_while_editing(pos: Pos2) -> Option<Hit> {
    EDIT.with(|editor| {
        let editor = editor.borrow();
        let edit = editor.as_ref()?;
        hit_while_editing_active(pos, &edit.param, edit.sketch.is_some())
    })
}

/// Consume dimension clicks while editing (true: the click was on a dimension). A single click
/// on another driving dimension inserts its name at the caret (replacing selected text) once
/// egui's double-click window has passed without a second click ([`flush_pending`]); the second
/// click of a double-click instead applies the current value, as Enter does, and opens the
/// clicked dimension for editing with its value selected. A value that does not apply keeps its
/// box open with its error, and nothing switches.
pub fn pick_reference(app: &mut SolveApp, ctx: &egui::Context, pos: Pos2, double: bool) -> bool {
    if naming() {
        return true;
    }
    let Some(target) = hit_while_editing(pos) else { return false };
    let Hit::Other { param, model, id } = target else {
        EDIT.with(|e| e.borrow_mut().as_mut().map(|e| e.fresh = FRESH - 1));
        return true;
    };
    if double {
        let Some(mut edit) = EDIT.with(|e| e.borrow_mut().take()) else { return false };
        edit.pending = None;
        edit.fresh = FRESH;
        settle(app, edit, Some(true), false);
        if EDIT.with(|e| e.borrow().is_none()) {
            match (model, id) {
                (Some(d), _) => {
                    open_model(app, d);
                }
                (_, id) => {
                    open_editor(app, id);
                }
            }
        }
        return true;
    }
    let unnamed = if param.is_none() { id.filter(|id| unnamed_driven(app, id)) } else { None };
    EDIT.with(|editor| {
        let mut editor = editor.borrow_mut();
        let Some(edit) = editor.as_mut() else { return };
        // A driven dimension gives its read-only name when it has one (#9913). One of the sketch
        // being edited without a name gets one when its name goes in; not the one being made
        // driving in this box, and not from the model view, where the sketch isn't being edited.
        let reference = match (param, unnamed) {
            (Some(name), _) => Some(Reference::Named(name)),
            (None, Some(id)) if edit.sketch.is_none() && edit.driven.as_ref() != Some(&id) => Some(Reference::Unnamed(id)),
            _ => None,
        };
        if let Some(reference) = reference {
            let selection = edit
                .caret
                .or(edit.selection)
                .or_else(|| egui::TextEdit::load_state(ctx, egui::Id::unique("sc_dim_edit")).and_then(|s| s.cursor.char_range()));
            edit.pending = Some(Pending { reference, at: ctx.input(|i| i.time), pos, selection });
        }
        edit.fresh = FRESH - 1;
    });
    true
}

/// The prompt naming a clicked driven dimension is open.
fn naming() -> bool {
    name_prompt::alone() || EDIT.with(|e| e.try_borrow().ok().is_some_and(|e| e.as_ref().is_some_and(|e| e.naming.is_some())))
}

/// Ask for a name for the driven dimension `constraint` of the sketch being edited, from its
/// right-click menu (#28554): the prompt a click shows while a value is typed, with the same
/// suggested name. The dimension gets the name and nothing else changes.
pub fn name_driven(app: &SolveApp, constraint: &str) {
    if unnamed_driven(app, constraint) {
        name_prompt::open_alone(app, constraint);
    }
}

/// `id` is a driven dimension of the sketch being edited that has no read-only name.
pub(crate) fn unnamed_driven(app: &SolveApp, id: &str) -> bool {
    let Some(sketch) = app.session.active_sketch else { return false };
    app.session.doc.sketch(sketch).ok().is_some_and(|sk| sk.constraints.iter().any(|c| c.id == id && c.driven && c.driven_param.is_none()))
}

/// Insert the name of a clicked dimension once the double-click window has passed. Called every
/// frame the editor is open; asks for a frame when the window ends.
fn flush_pending(app: &mut SolveApp, ctx: &egui::Context, edit: &mut Edit) {
    let Some(pending) = edit.pending.as_ref() else { return };
    let delay = ctx.options(|o| o.input_options.max_double_click_delay);
    let waited = ctx.input(|i| i.time) - pending.at;
    if waited <= delay {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64((delay - waited).max(0.0) + 0.01));
        return;
    }
    let Some(Pending { reference, selection, pos, .. }) = edit.pending.take() else { return };
    let name = match reference {
        Reference::Named(name) => name,
        Reference::Unnamed(constraint) => {
            if name_prompt::name_at_once(app, ctx, edit, &constraint, selection) {
                return;
            }
            edit.naming = Some(name_prompt::Naming::new(app, constraint, selection, pos));
            return;
        }
    };
    insert_reference(ctx, edit, &name, selection);
    // Solved now, as a typed value is: the overlays read the preview before the editor runs.
    if let Some(draft) = edit.draft.as_mut() {
        let expr = edit.expr.clone();
        reevaluate(app, draft, &expr);
    }
}

/// The gap the value box keeps from the point it belongs to (#11057): a click at the pointer
/// reaches the sketch (to place the text or pick a second entity) instead of the box.
const EDIT_GAP: f32 = 30.0;
/// The box's least height as its placement works it out: a name line, the value and a possible
/// error. A box drawn taller (a wrapped error) is placed by the height it was drawn at.
const EDIT_HEIGHT: f32 = 80.0;
/// The room the box leaves at the view's right and bottom edges.
const EDIT_MARGIN: f32 = 6.0;

/// Where the value box opens: beside `at`, its text or, while a value is typed first, the
/// pointer. `size` is the box's (at least as wide as its field and [`EDIT_HEIGHT`] tall).
///
/// Beside the pointer the box keeps [`EDIT_GAP`] from it on at least one axis, so it never
/// covers the square around the pointer a click picks in (#11057). It opens below and right of
/// the pointer; where the view has no room there it tries left, then above, then above and left.
/// Where no corner fits it keeps the gap on one axis and slides along the other, and it only
/// gives up the gap when the view is too small for the box on either side.
fn edit_anchor(at: Pos2, drawable: Option<egui::Rect>, size: egui::Vec2) -> Pos2 {
    let (w, h) = (size.x, size.y);
    let Some(rect) = drawable else {
        return at + vec2(EDIT_GAP, EDIT_GAP);
    };
    let clamp_x = |x: f32| x.clamp(rect.left(), (rect.right() - w - EDIT_MARGIN).max(rect.left()));
    let clamp_y = |y: f32| y.clamp(rect.top(), (rect.bottom() - h - EDIT_MARGIN).max(rect.top()));
    let fits_x = |x: f32| x >= rect.left() && x + w <= rect.right() - EDIT_MARGIN;
    let fits_y = |y: f32| y >= rect.top() && y + h <= rect.bottom() - EDIT_MARGIN;
    let (right, left) = (at.x + EDIT_GAP, at.x - EDIT_GAP - w);
    let (below, above) = (at.y + EDIT_GAP, at.y - EDIT_GAP - h);
    let corners = [(right, below), (left, below), (right, above), (left, above)];
    if let Some(&(x, y)) = corners.iter().find(|(x, y)| fits_x(*x) && fits_y(*y)) {
        return Pos2::new(x, y);
    }
    // No corner fits: clear of the pointer below or above it, slid sideways into the view, or
    // else clear of it to one side, slid up or down.
    if let Some(y) = [below, above].into_iter().find(|y| fits_y(*y)) {
        return Pos2::new(clamp_x(right), y);
    }
    if let Some(x) = [right, left].into_iter().find(|x| fits_x(*x)) {
        return Pos2::new(x, clamp_y(below));
    }
    Pos2::new(clamp_x(right), clamp_y(below))
}

fn fits_usable(free: &crate::panel_runtime::HostUsableRegion, pos: Pos2, size: egui::Vec2) -> bool {
    let rect = Rect::from_min_size(pos, size + vec2(EDIT_MARGIN, EDIT_MARGIN));
    rect.is_finite() && rect.is_positive() && free.contains_rect(crate::panel_runtime::logical_rect(rect))
}

/// Like [`edit_anchor`], using the panel layout's whole free region when available: the largest
/// single sweep slab (`drawable`) can stop at a docked panel's bottom edge, causing the box to
/// flip above the pointer onto adjacent geometry even when the open canvas below is clear
/// (#17992, #26398).
fn edit_anchor_in(at: Pos2, drawable: Option<egui::Rect>, usable: Option<&crate::panel_runtime::HostUsableRegion>, size: egui::Vec2) -> Pos2 {
    if let Some(free) = usable {
        let (w, h) = (size.x, size.y);
        let (right, left) = (at.x + EDIT_GAP, at.x - EDIT_GAP - w);
        let (below, above) = (at.y + EDIT_GAP, at.y - EDIT_GAP - h);
        for (x, y) in [(right, below), (left, below), (right, above), (left, above)] {
            let pos = Pos2::new(x, y);
            if fits_usable(free, pos, size) {
                return pos;
            }
        }
    }
    edit_anchor(at, drawable, size)
}

/// Where a box of `size` opens for a pointer at `at`: clear of the pointer and, where there is room,
/// of every panel, as the dimension value box is. It stays in `within`, whose free part is `usable`.
pub(crate) fn beside_pointer(at: Pos2, size: egui::Vec2, within: Rect, usable: Option<&crate::panel_runtime::HostUsableRegion>) -> Rect {
    let opens = edit_anchor_in(at, Some(within), usable, size);
    Rect::from_min_size(kept_in_usable(opens, size, Some(within), usable), size)
}

/// How far the dimension value box or window was dragged. Kept only while it stays open, so the
/// next opens beside its own dimension.
fn moved_id() -> egui::Id {
    egui::Id::unique("sc_dim_box_moved")
}

pub(crate) fn moved(ctx: &egui::Context) -> egui::Vec2 {
    let frame = ctx.cumulative_frame_nr();
    let open = ctx.data(|d| d.get_temp::<u64>(moved_id().with("shown"))).is_some_and(|f| f.saturating_add(1) >= frame);
    if !open {
        ctx.data_mut(|d| d.insert_temp(moved_id(), egui::Vec2::ZERO));
        return egui::Vec2::ZERO;
    }
    ctx.data(|d| d.get_temp::<egui::Vec2>(moved_id())).filter(|v| v.is_finite()).unwrap_or(egui::Vec2::ZERO)
}

/// The box or window open now is opening `opened` ([`Edit::opened`]): where another opening was
/// dragged is forgotten, even when it closed only the frame before (#22388).
pub(crate) fn own_moved(ctx: &egui::Context, opened: u64) {
    let owner = moved_id().with("opened");
    if ctx.data(|d| d.get_temp::<u64>(owner)) != Some(opened) {
        ctx.data_mut(|d| {
            d.insert_temp(owner, opened);
            d.insert_temp(moved_id(), egui::Vec2::ZERO);
        });
    }
}

fn set_moved(ctx: &egui::Context, by: egui::Vec2) {
    if by.is_finite() {
        ctx.data_mut(|d| d.insert_temp(moved_id(), by));
    }
}

pub(crate) fn note_shown(ctx: &egui::Context) {
    let frame = ctx.cumulative_frame_nr();
    ctx.data_mut(|d| d.insert_temp(moved_id().with("shown"), frame));
}

pub(crate) fn kept_in(pos: Pos2, size: egui::Vec2, drawable: Option<egui::Rect>) -> Pos2 {
    let Some(rect) = drawable else { return pos };
    let x = pos.x.clamp(rect.left(), (rect.right() - size.x - EDIT_MARGIN).max(rect.left()));
    let y = pos.y.clamp(rect.top(), (rect.bottom() - size.y - EDIT_MARGIN).max(rect.top()));
    if x.is_finite() && y.is_finite() { Pos2::new(x, y) } else { rect.min }
}

fn kept_in_usable(pos: Pos2, size: egui::Vec2, drawable: Option<egui::Rect>, usable: Option<&crate::panel_runtime::HostUsableRegion>) -> Pos2 {
    if let Some(free) = usable {
        if fits_usable(free, pos, size) {
            return pos;
        }
        let need = solidcraft_engine::panels::Size { width: size.x + EDIT_MARGIN, height: size.y + EDIT_MARGIN };
        let centre = solidcraft_engine::panels::Point { x: pos.x + need.width * 0.5, y: pos.y + need.height * 0.5 };
        if let Some(placed) = free.place_footprint(need, centre, 0.0) {
            return Pos2::new(placed.origin.x, placed.origin.y);
        }
    }
    kept_in(pos, size, drawable)
}

/// Lets `band`, a dimension's name line, drag its box or window. Registered over the name, so a
/// press there drags rather than selects it. Returns this frame's move and whether the pointer
/// is on it (the value field then keeps the keyboard).
pub(crate) fn grip(ui: &egui::Ui, band: Rect) -> (egui::Vec2, bool) {
    let response = crate::motion::handle(ui, band, ui.scope_id().with("sc_dim_grip"), egui::Sense::click_and_drag());
    let held = response.is_pointer_button_down_on() || response.clicked() || response.drag_stopped();
    if response.dragged() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
        let by = response.drag_delta();
        set_moved(ui.ctx(), moved(ui.ctx()) + by);
        return (by, true);
    }
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
    }
    (egui::Vec2::ZERO, held)
}

fn edit_box(app: &mut SolveApp, ctx: &egui::Context) {
    if !ctx.input(|i| i.pointer.any_down() || i.pointer.primary_clicked() || i.pointer.primary_released()) {
        // only this window's press: another window's idle frame leaves it (#29997 review)
        clear_consumed_outside_press(ctx.viewport_id());
    }
    let menu_was_over = MENU_OVER_PLACEMENT.replace(crate::context_menu::open_while_placing_radial(app));
    name_prompt::show_alone(app, ctx);
    let Some(mut e) = EDIT.with(|x| x.borrow_mut().take()) else { return };
    if menu_was_over && !MENU_OVER_PLACEMENT.get() {
        // The menu closed (Esc, a click outside it, or a row that leaves the placement on): the
        // value box takes the keyboard back, so typing a value goes on working.
        e.fresh = FRESH;
    }
    if !ctx.input(|i| i.pointer.any_down()) {
        e.caret = egui::TextEdit::load_state(ctx, egui::Id::unique("sc_dim_edit")).and_then(|s| s.cursor.char_range()).or(e.selection);
    }
    if e.sheet.is_some() && !crate::drawing_workspace::active(app) {
        // The Drawing workspace was left with its box open: the text stays as it was.
        return;
    }
    if e.sheet.is_none() {
        flush_pending(app, ctx, &mut e);
    }
    if e.at.is_none() {
        e.at = DRAWN.with(|d| d.borrow().iter().find(|x| x.param.as_deref() == Some(e.param.as_str())).map(|x| x.text.center()));
    }
    let Some(at) = e.at else {
        // Not drawn yet (this frame's solve): try again next frame, for a few frames.
        if e.wait > 0 {
            e.wait -= 1;
            EDIT.with(|x| *x.borrow_mut() = Some(e));
        }
        return;
    };
    if e.naming.is_some() {
        name_prompt::show(app, ctx, &mut e);
        EDIT.with(|x| *x.borrow_mut() = Some(e));
        return;
    }
    if e.sheet.is_none() && window::shows_window(app, &e) {
        let (done, escaped) = window::show(app, ctx, &mut e, at);
        return settle(app, e, done, escaped);
    }
    let id = egui::Id::unique("sc_dim_edit");
    let mut done: Option<bool> = None;
    let mut escaped = false;
    // A type-first value sits beside its text, clear of the pointer and of the target a click
    // picks next, and it opens on the pointer's other side at the viewport's edge (#11057).
    let layout = app.viewport.layout.as_ref();
    let drawable = layout.map(|l| l.drawable).filter(|r| r.is_finite() && r.is_positive());
    let usable = layout.and_then(|l| l.usable.as_ref());
    let popup_width = drawable.map_or(220.0, |rect| (rect.width() - 8.0).clamp(24.0, 220.0));
    // Placed by the size it was drawn at last frame (its frame's margins included), so a
    // taller box flipped above the pointer still ends short of it.
    let drawn = ctx.memory(|m| m.area_rect(egui::Id::unique("sc_dim_edit_area"))).map(|r| r.size()).filter(|s| s.is_finite());
    let size = drawn.map_or(vec2(popup_width, EDIT_HEIGHT), |s| s.max(vec2(popup_width, EDIT_HEIGHT)));
    let opens = edit_anchor_in(at, drawable, usable, size);
    own_moved(ctx, e.opened);
    let anchor = if e.live.is_some() {
        set_moved(ctx, egui::Vec2::ZERO);
        opens
    } else {
        kept_in_usable(opens + moved(ctx), size, drawable, usable)
    };
    note_shown(ctx);
    // Background: under Preferences and Report a bug (#9016), like canvas value boxes.
    Container::new(ctx, Surface::Canvas).area(egui::Id::unique("sc_dim_edit_area")).fixed_pos(anchor).order(egui::Order::Background).show(
        ctx,
        |ui| {
            let frame = Container::popup_frame(ui.style()).fill(Tokens::get().dialog_body).inner_margin(Tokens::get().space_4);
            Container::show_backing(ui, frame, |ui| {
                crate::ui_kit::scope(ui, |ui| {
                    ui.set_max_width(popup_width);
                    let name_line = |ui: &mut egui::Ui| {
                        if e.sheet.is_some() {
                            crate::ui_kit::text(ui, &e.param, crate::ui_kit::Text::Inline)
                        } else {
                            crate::ui_kit::text(ui, &tr!("dialog.dimension_name", name = &e.param), crate::ui_kit::Text::Inline)
                                .backing_on_hover_text(tr!("dialog.dimension_insert_hint"))
                        }
                    };
                    let held = if e.live.is_none() {
                        let band = ui.horizontal(|ui| name_line(ui).rect).inner;
                        grip(ui, band.with_max_x(band.left().max(ui.max_rect().right()))).1
                    } else {
                        name_line(ui);
                        false
                    };
                    if !e.owned {
                        // The whole value is selected before the field reads its state, every frame
                        // until the person takes it over, so typing replaces it (#11204). Only on the
                        // first frame was not enough: a frame without the keyboard collapses the
                        // field's selection to its caret, and the first digit went in beside the value.
                        let n = e.expr.chars().count();
                        let mut s = egui::text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
                        s.cursor
                            .set_char_range(Some(egui::text_selection::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
                        e.selection = s.cursor.char_range();
                        s.store(ui.ctx(), id);
                        // A key this frame acts on the whole value (a digit replaces it, Home puts the
                        // caret before it); from then on the caret is the person's.
                        let focused = ui.memory(|m| m.has_focus(id));
                        e.owned = focused && ui.input(|i| i.events.iter().any(|ev| matches!(ev, egui::Event::Key { pressed: true, .. })));
                    }
                    if e.owned {
                        // The caret is the person's: the keyboard coming back (after a name
                        // prompt, say) leaves it where it was.
                        crate::ui_kit::keep_caret(ui.ctx(), id);
                    }
                    let prefix = radial_prefix(app, &e);
                    let r = if let Some(prefix) = prefix {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = Tokens::get().space_4;
                            let mark = crate::ui_kit::text(ui, prefix, crate::ui_kit::Text::Inline);
                            crate::scenario::publish_target("dim:radial_prefix", mark.rect);
                            crate::ui_kit::cell_editor(ui, id, &mut e.expr, "", false)
                        })
                        .inner
                    } else {
                        crate::ui_kit::cell_editor(ui, id, &mut e.expr, "", false)
                    };
                    if held {
                        r.request_focus();
                    }
                    // A press into the field puts the caret where it landed; not the press that placed
                    // or pinned the value, which began before the box sat there.
                    let settled = e.shown == Some(anchor);
                    e.owned |= settled && r.hovered() && ui.input(|i| i.pointer.any_pressed());
                    solidcraft_theme::TabAccent::number_focus(ui, &r);
                    if r.has_focus() {
                        e.selection = egui::TextEdit::load_state(ctx, id).and_then(|s| s.cursor.char_range());
                    }
                    // A sheet's text is words, not an expression: no parameter names are offered.
                    let completed = e.sheet.is_none() && crate::params_dialog::complete(ui, &r, &mut e.expr);
                    if completed {
                        e.selection = egui::TextEdit::load_state(ctx, id).and_then(|s| s.cursor.char_range());
                    }
                    if let Some(live) = e.live.as_mut() {
                        live.typed |= r.changed() || completed;
                    }
                    e.owned |= r.changed() || completed;
                    e.typed |= r.changed() || completed;
                    if r.changed() || completed {
                        e.create_variable = None;
                        clear_flip(&mut e);
                    }
                    // Solved now, so the next frame draws the sketch at the new value from its start.
                    if (r.changed() || completed)
                        && let Some(draft) = e.draft.as_mut()
                    {
                        let expr = e.expr.clone();
                        reevaluate(app, draft, &expr);
                    }
                    sync_draft_flip(&mut e);
                    let existing_err = window::existing_preview_error(app, &e);
                    let flip_msg = e.flip.as_ref().map(flip_warning_text);
                    if let Some(error) = e
                        .create_variable
                        .as_ref()
                        .map(|offer| offer.error.as_str())
                        .or_else(|| e.draft.as_ref().and_then(|d| d.error.as_deref()))
                        .or(existing_err.as_deref())
                        .or(flip_msg.as_deref())
                    {
                        crate::ui_kit::text(ui, error, crate::ui_kit::Text::Report("dimension_error", true));
                    }
                    taper_hint(ui, app, &e);
                    let mut create = create_variable_button(ui, e.create_variable.as_ref());
                    let (flip_clicked, on_flip_button) = flip_constraints_button(ui, e.flip.as_ref());
                    if flip_clicked {
                        toggle_flip(app, &mut e);
                    }
                    let (pad_key, on_pad) = number_pad(app, ui, &mut e, id);
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter)) || pad_key == Some(crate::ui_kit::PadKey::Enter);
                    let pointer_pos = ui.input(|i| i.pointer.interact_pos());
                    let on_popup = r.hovered() || pointer_pos.is_some_and(|p| ui.min_rect().expand(4.0).contains(p));
                    let in_viewport = pointer_pos.is_some_and(|p| {
                        app.viewport.rect.is_none_or(|view| view.contains(p)) && !crate::shell::covered(app, p) && !over_orientation_control(p)
                    });
                    let left_click_outside = !on_popup && in_viewport && ui.input(|i| i.pointer.primary_pressed() || i.pointer.primary_clicked());
                    let press_on_reference = ui.input(|i| i.pointer.primary_pressed())
                        && pointer_pos.is_some_and(|p| hit_while_editing_active(p, &e.param, e.sketch.is_some()).is_some());
                    let lost_or_outside_press =
                        r.lost_focus() || (e.live.is_none() && r.has_focus() && in_viewport && ui.input(|i| i.pointer.primary_pressed()));
                    if (r.lost_focus() || pad_key.is_some()) && enter {
                        done = Some(true);
                        // Only a fresh press can confirm the offer. Holding Enter must not accept a typo.
                        create |= pad_key == Some(crate::ui_kit::PadKey::Enter)
                            || ui.input(|i| {
                                i.events.iter().any(|ev| matches!(ev, egui::Event::Key { key: egui::Key::Enter, pressed: true, repeat: false, .. }))
                            });
                    } else if MENU_OVER_PLACEMENT.get() {
                        // The view's menu is open over the placement: the box stays as it is and
                        // leaves the keyboard focus to the menu.
                    } else if crate::ui_kit::typed_left(ui.ctx()) {
                        // A save takes a typed value, as a click outside does; a dimension still
                        // being placed stays with its tool.
                        if e.typed && e.live.is_none() {
                            done = Some(true);
                        } else {
                            r.request_focus();
                        }
                    } else if e.fresh > 0
                        || on_pad
                        // The click that places a value being typed lands where the value is to
                        // go, which with Automatic placement is not under its box (#29994): it
                        // places the value, it does not close it. Only a click: Tab also takes
                        // the focus away, and hands the dimension back to placing as before.
                        || (e.live.is_some()
                            && r.lost_focus()
                            && in_viewport
                            && ui.input(|i| i.pointer.primary_pressed() || i.pointer.primary_released()))
                        || on_flip_button
                        || flip_clicked
                        || (lost_or_outside_press && press_on_reference)
                        || (r.lost_focus() && pointer_pos.is_some_and(over_orientation_row))
                        // More and Automatic placement keep it open only for a click on them: a
                        // pointer resting there while Tab takes the focus hands the value back to
                        // placing (#29997 review).
                        || (r.lost_focus()
                            && pointer_pos.is_some_and(over_orientation_control)
                            && ui.input(|i| i.pointer.primary_pressed() || i.pointer.primary_released()))
                    {
                        if !r.has_focus() {
                            r.request_focus();
                        }
                    } else if e.live.is_none() && lost_or_outside_press && left_click_outside {
                        done = Some(true);
                        if !ui.input(|i| i.pointer.primary_clicked()) {
                            CONSUMED_OUTSIDE_PRESS.set(Some(ui.ctx().viewport_id()));
                        }
                    } else if r.lost_focus() {
                        done = Some(false);
                    }
                    // Esc with the view's menu open closes only the menu.
                    if (!MENU_OVER_PLACEMENT.get() && ui.input(|i| i.key_pressed(egui::Key::Escape)))
                        || pad_key == Some(crate::ui_kit::PadKey::Cancel)
                    {
                        done = Some(false);
                        // Esc cancels the whole dimension, picks included.
                        escaped = true;
                    }
                    if create
                        && !escaped
                        && let Some(offer) = e.create_variable.take()
                    {
                        e.expr = offer.definition;
                        e.owned = true;
                        e.typed = true;
                        done = Some(true);
                    }
                });
            });
        },
    );
    e.shown = Some(anchor);
    settle(app, e, done, escaped);
}

thread_local! {
    /// The opening (`Edit::opened`) whose number pad gave way to the system keyboard.
    static PAD_OFF: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Where the number pad was drawn last while it shows, and for which opening of the box.
    static PAD_AT: std::cell::Cell<Option<(u64, Rect)>> = const { std::cell::Cell::new(None) };
}

/// A tap at `pos` is on the number pad: it types, so the Dimension tool doesn't take it.
pub(crate) fn on_pad(pos: Pos2) -> bool {
    pad_shown() && PAD_AT.get().is_some_and(|(_, r)| r.contains(pos))
}

/// The pad was drawn for the box open now (not one an earlier edit left behind).
fn pad_shown() -> bool {
    let opened = EDIT.with(|e| e.borrow().as_ref().map(|e| e.opened));
    opened.is_some() && PAD_AT.get().map(|(at, _)| at) == opened
}

/// The number pad under the value while the box was last reached by a finger or a pen (#24022):
/// its keys edit the value as typing does, and while it shows the frame asks for no system
/// keyboard. The key tapped, and whether a press landed on the pad (the field keeps the keyboard).
fn number_pad(app: &mut SolveApp, ui: &mut egui::Ui, e: &mut Edit, id: egui::Id) -> (Option<crate::ui_kit::PadKey>, bool) {
    use crate::input_sources::Source;
    let by_hand = app.preferences.number_pad && matches!(app.pointers.latest(), Some((Source::Touch | Source::Pen, _)));
    // A sheet's text is words, not a value.
    if e.sheet.is_some() || !by_hand || PAD_OFF.get() == e.opened {
        PAD_AT.set(None);
        return (None, false);
    }
    ui.ctx().output_mut(|o| o.ime = None);
    let (key, rect) = crate::ui_kit::number_pad(ui);
    PAD_AT.set(Some((e.opened, rect)));
    // From the press to its release: the field gives up the keyboard when the press lands.
    let on_pad = ui.input(|i| {
        (i.pointer.any_down() || i.pointer.any_released())
            && [i.pointer.press_origin(), i.pointer.interact_pos()].iter().flatten().any(|p| rect.contains(*p))
    });
    if key == Some(crate::ui_kit::PadKey::Keyboard) {
        PAD_OFF.set(e.opened);
        crate::touch_keyboard::allow(ui.ctx(), id);
    }
    let len = e.expr.chars().count();
    let selection = e.selection.map_or((len, len), |r| (r.primary.index.0, r.secondary.index.0));
    if let Some((expr, caret)) = key.and_then(|k| crate::ui_kit::apply_pad_key(&e.expr, selection, k)) {
        e.expr = expr;
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        state.cursor.set_char_range(Some(egui::text::CCursorRange::one(egui::text::CCursor::new(caret))));
        e.selection = state.cursor.char_range();
        state.store(ui.ctx(), id);
        e.owned = true;
        e.typed = true;
        e.create_variable = None;
        clear_flip(e);
        if let Some(live) = e.live.as_mut() {
            live.typed = true;
        }
        if let Some(draft) = e.draft.as_mut() {
            let expr = e.expr.clone();
            reevaluate(app, draft, &expr);
        }
        sync_draft_flip(e);
    }
    (key, on_pad)
}

/// Apply or drop the edit as the box or the window answered (`done`: Some(true) applies, Some(false)
/// drops it, and `escaped` the Dimension tool's picks with it), or keep it open.
fn settle(app: &mut SolveApp, mut e: Edit, done: Option<bool>, escaped: bool) {
    e.fresh = e.fresh.saturating_sub(1);
    if done.is_some() {
        PAD_AT.set(None);
    }
    match done {
        // An existing dimension's box emptied means "not typed", as an emptied field does in the
        // draw tools and the Parameters window (#28157): the value stays as it was (#31535).
        Some(true) if e.sheet.is_none() && e.draft.is_none() && e.expr.trim().is_empty() => {}
        Some(true) => {
            // Only confirming Create variable after a refusal substitutes a definition.
            let submitted = e.expr.clone();
            let result = if let Some(target) = e.sheet.clone() {
                change_sheet_text(app, target, &e.expr)
            } else if let Some(draft) = &e.draft {
                if draft.valid(app) {
                    let mut params = draft.params(&submitted);
                    // Only a spot kept for the dimension as the preview now holds it, the same
                    // test the preview uses to draw it: a value typed since (the pointer over a
                    // panel) changes it, and the preview then shows the manual spot (#29997 review).
                    // Only while Automatic placement is on for the Dimension tool, as when it
                    // was drawn: a preference turned off since shows the manual spot.
                    if places_value(app) && draft.kind(&e.param).is_some_and(|kind| auto_spot_is_for(&e.param, &kind, |_, _| true)) {
                        apply_auto_spot(&e.param, &mut params, |k| unsolved_frame(app, k));
                    }
                    draft
                        .evaluate(app, &submitted)
                        .and_then(|_| app.run("sketch.dimension", params).map_err(|err| shown_error("sketch.dimension", &err)))
                } else {
                    Err("The sketch changed; place the dimension again".into())
                }
            } else if let Some(changes) = window::parameter_changes(&app.session.doc, &e.param, &e.expr, &e.params) {
                with_parameters(app, &e, changes)
            } else if let Some(constraint) = &e.driven {
                make_driving(app, constraint, &submitted, e.allow_flip())
            } else {
                // The rebuild computes off the window thread when it takes a while, as the
                // parameter table's change does (#29138): the box waits, closed, for the outcome.
                let serial = crate::operations::serial();
                let change = value_change(app, &e.param, &submitted, e.allow_flip());
                let result = app.run_heavy_as("parameters.change", change, serial);
                if app.heavy_waiting(serial) {
                    app.dim_waiting.push(Waiting { serial, edit: e });
                    return;
                }
                result.map_err(|err| shown_error("parameters.change", &err))
            };
            answered(app, e, result);
        }
        Some(false) if escaped => clear_picks(app),
        Some(false) => {}
        None => EDIT.with(|x| *x.borrow_mut() = Some(e)),
    }
}

/// The Dimension tool picked curve `id`, or a body's edge by its reference, at `at` (sketch
/// coordinates). A later click on the same curve replaces the place.
pub(crate) fn note_pick(id: &str, at: Vec2) {
    PICKED_AT.with(|picked| {
        let mut picked = picked.borrow_mut();
        picked.retain(|(was, _)| was != id);
        picked.push((id.to_string(), at));
    });
}

/// Where the Dimension tool's pick `id` was clicked ([`note_pick`]).
pub(crate) fn picked_at(id: &str) -> Option<Vec2> {
    PICKED_AT.with(|picked| picked.borrow().iter().find(|(was, _)| was == id).map(|(_, at)| *at))
}

/// One of the two entities of a dimension.
struct Pick {
    /// The entity as the tool picked it: an id, or a body's edge or vertex by its reference.
    entity: String,
    /// Its id in the sketch; for a body's edge or vertex, the one its projection gets.
    id: String,
    /// Where it was clicked. `None` for a preselection.
    at: Option<Vec2>,
}

/// The two entities of a dimension and the sketch they lie in, with a clicked body edge projected
/// into it as the dimension will project it: which side of a circle was clicked is told there.
/// Empty for a single entity and when nothing was clicked.
struct Picks(Option<(solidcraft_engine::sketch::Sketch, [Pick; 2])>);

impl Picks {
    fn of(app: &SolveApp, sketch: u64, entities: &[String]) -> Picks {
        let [a, b] = entities else { return Picks(None) };
        let [at_a, at_b] = [a, b].map(|id| picked_at(id));
        if at_a.is_none() && at_b.is_none() {
            return Picks(None);
        }
        let refs = entities_value(entities);
        let found = solidcraft_engine::dimension_operands(&app.session, sketch, refs.as_array().map_or(&[], Vec::as_slice));
        Picks(found.and_then(|(sk, ids)| {
            let [id_a, id_b] = <[String; 2]>::try_from(ids).ok()?;
            Some((sk, [Pick { entity: a.clone(), id: id_a, at: at_a }, Pick { entity: b.clone(), id: id_b, at: at_b }]))
        }))
    }

    /// The circles or arcs that were clicked on their far side from the other entity
    /// (`sketch.dimension`'s `far`, #26202), for a dimension that measures along `axis`
    /// ([`solidcraft_engine::sketch::picked_far_side_along`]). A pick with no click is on its near
    /// side.
    fn far(&self, axis: LinearAxis) -> Vec<String> {
        let Some((sk, [a, b])) = &self.0 else { return Vec::new() };
        [(a, b), (b, a)]
            .into_iter()
            .filter(|(this, other)| {
                let (Some(c), Some(o), Some(at)) = (sk.curve_index(&this.id), sk.curve_index(&other.id), this.at) else { return false };
                solidcraft_engine::sketch::picked_far_side_along(sk, c, o, at, axis)
            })
            .map(|(this, _)| this.entity.clone())
            .collect()
    }

    /// The pick that is curve `c` of `sk`, the sketch the dimension was tried in.
    fn curve(&self, sk: &solidcraft_engine::sketch::Sketch, c: usize) -> Option<&Pick> {
        self.0.as_ref()?.1.iter().find(|pick| sk.curve_index(&pick.id) == Some(c))
    }
}

/// The dimension to a circle `scratch` added to `sketch`, the last of its constraints.
fn new_circles_kind(app: &SolveApp, scratch: &solidcraft_engine::Session, sketch: u64) -> Option<ConstraintKind> {
    let before = app.session.doc.sketch(sketch).ok()?.constraints.len();
    let sk = scratch.doc.sketch(sketch).ok()?;
    sk.constraints.get(before..)?.last().map(|c| c.kind.clone())
}

/// The axis along x or y that the dimension between two circles or arcs `scratch` added to
/// `sketch` measures along, or with its text at `at` in Auto would: the one it took, or for one
/// left aligned, the one its text chooses ([`solidcraft_engine::sketch::circles_axis`]). `None`
/// for an aligned one that stays so, and for any other dimension.
fn circles_axis_of(
    app: &SolveApp,
    scratch: &solidcraft_engine::Session,
    sketch: u64,
    at: Option<Vec2>,
    orientation: DimensionOrientation,
) -> Option<LinearAxis> {
    let kind = new_circles_kind(app, scratch, sketch)?;
    let ConstraintKind::CircleCircleDistance { axis, .. } = kind else { return None };
    let axis = match (axis, at) {
        (LinearAxis::Aligned, Some(at)) if orientation == DimensionOrientation::Auto => {
            solidcraft_engine::sketch::circles_axis(scratch.doc.sketch(sketch).ok()?, &kind, at)
        }
        (axis, _) => axis,
    };
    (!axis.is_aligned()).then_some(axis)
}

/// For the dimension from a point to a circle or arc `scratch` added to `sketch`, what the
/// click on the circle and the text at `at` choose: the circle, when the click is on its far
/// edge, and the axis. `None` when that is what it already measures, and for any other
/// dimension. The axis is `orientation`'s, or in Auto the one the text chooses for the edge the
/// click is on along the line from the point ([`solidcraft_engine::sketch::circles_axis`]); the
/// edge is then the clicked one along that axis. A circle with no click (a preselection) is
/// measured to its near edge.
fn point_circle_choice(
    app: &SolveApp,
    scratch: &solidcraft_engine::Session,
    sketch: u64,
    picks: &Picks,
    at: Option<Vec2>,
    orientation: DimensionOrientation,
) -> Option<(Vec<String>, LinearAxis)> {
    let ConstraintKind::PointCircleDistance { p, c, axis: tried, .. } = new_circles_kind(app, scratch, sketch)? else { return None };
    let sk = scratch.doc.sketch(sketch).ok()?;
    let circle = picks.curve(sk, c);
    let click = circle.and_then(|pick| pick.at);
    let far_along = |axis| click.is_some_and(|click| solidcraft_engine::sketch::picked_far_edge_from_point(sk, c, p, click, axis));
    let axis = orientation.axis(|| {
        at.map_or(LinearAxis::Aligned, |at| {
            let far = far_along(LinearAxis::Aligned);
            let aligned = ConstraintKind::PointCircleDistance { p, c, value: 0.0, inside: false, far, axis: LinearAxis::Aligned };
            solidcraft_engine::sketch::circles_axis(sk, &aligned, at)
        })
    });
    let far = far_along(axis);
    (far || axis != tried).then(|| (circle.filter(|_| far).map(|pick| pick.entity.clone()).into_iter().collect(), axis))
}

/// `far` for a dimension's parameters, when any pick is on its far side.
fn with_far(far: &[String], params: &mut serde_json::Value) {
    if !far.is_empty() {
        params["far"] = entities_value(far);
    }
}

/// What the box does with the outcome of its value: refused, it opens again with the value and
/// the error; applied, it says so (the Dimension tool asks for its next picks).
fn answered(app: &mut SolveApp, mut e: Edit, result: Result<serde_json::Value, String>) {
    match result {
        Err(err) => {
            e.create_variable = variable_offer(app, &e, &err);
            e.flip = flip_offer(&err);
            if let Some(draft) = e.draft.as_mut() {
                draft.allow_flip = false;
            }
            app.set_status(err, true);
            // Keep the refused expression until the person corrects or opts in.
            EDIT.with(|x| *x.borrow_mut() = Some(Edit { fresh: FRESH, owned: false, ..e }));
        }
        Ok(_) if e.sheet.is_some() => {}
        Ok(reply) => {
            finish_dimension(app);
            // `parameters.change` has put its `sketch_notes` in the status line: they stay there instead
            // of the confirmation.
            if reply.get("sketch_notes").and_then(serde_json::Value::as_array).is_some_and(|notes| !notes.is_empty()) {
                return;
            }
            // A new dimension defines its parameter; an edited one renames its own (#4071).
            // The sentence comes from the catalog, so it reads in the interface language (#8863).
            let named = reply.get("renamed").and_then(|r| r.get("to")).and_then(serde_json::Value::as_str);
            let status = match (reply.get("defined").and_then(serde_json::Value::as_str), named) {
                (Some(name), _) => tr!("sketch.dimension_applied_defined", name = name),
                (None, Some(name)) => tr!("sketch.dimension_applied_renamed", name = name),
                (None, None) => tr!("sketch.dimension_applied").to_string(),
            };
            // A tool that stays on asks for its next picks again, as the other sketch tools
            // do once they finish; the confirmation alone read as the tool having ended,
            // so its own shortcut (which closes a running tool) seemed to do nothing (#22915).
            // With tool hints turned off only the confirmation is shown (#27902).
            if app.preferences.sketch_tool_hints && app.tool.as_ref().is_some_and(|t| t.kind == crate::tools::Kind::Dimension) {
                app.set_tool_hint(solidcraft_ui_text::format("sketch.dimension_applied_next", &[("applied", &status)]));
            } else {
                app.set_status(status, false);
            }
        }
    }
}

/// The Dimension tool starts over (its picks became a dimension, or were cancelled).
fn clear_picks(app: &mut SolveApp) {
    AXIS.with(|axis| *axis.borrow_mut() = None);
    PICKED_AT.with(|picked| picked.borrow_mut().clear());
    RADIAL_MODE.with(|mode| mode.set(None));
    if let Some(tool) = app.tool.as_mut().filter(|t| t.kind == crate::tools::Kind::Dimension) {
        tool.picks.clear();
        tool.point_picks.clear();
        tool.preselected = false;
    }
}

/// Complete a dimension edit: clear pending picks and drop the tool if it started from preselection.
fn finish_dimension(app: &mut SolveApp) {
    let drop_tool = app.tool.as_ref().is_some_and(|t| t.kind == crate::tools::Kind::Dimension && t.preselected);
    clear_picks(app);
    if drop_tool {
        app.tool = None;
    }
}

/// While a new dimension's value is typed: the design solved with that value (the last value
/// that solved), so the open sketch is drawn as Enter would leave it. None otherwise.
pub fn preview_world(app: &SolveApp) -> Option<Arc<solidcraft_engine::doc::ModelState>> {
    EDIT.with(|e| e.try_borrow().ok()?.as_ref().filter(|e| e.typed)?.draft.as_ref().filter(|d| !d.driven && d.valid(app)).map(|d| d.preview.clone()))
}

/// A number for a new solve, never one an earlier solve had: a preview's address can be an earlier
/// one's once that is freed, so the sketch scene is keyed on this instead.
fn next_solve() -> u64 {
    SOLVES.with(|n| {
        n.set(n.get() + 1);
        n.get()
    })
}

/// Which solve [`preview_world`] is, while there is one.
pub fn preview_solve(app: &SolveApp) -> Option<u64> {
    EDIT.with(|e| e.try_borrow().ok()?.as_ref().filter(|e| e.typed)?.draft.as_ref().filter(|d| !d.driven && d.valid(app)).map(|d| d.solve))
}

/// The sketch drawn at a typed value (the open one), while there is one: its design curves are
/// not where they are drawn, the other sketches' are.
pub fn previewed_sketch(app: &SolveApp) -> Option<u64> {
    preview_solve(app).and(app.session.active_sketch)
}

/// Is the inline editor open (it has the keyboard)?
pub fn editing() -> bool {
    EDIT.with(|e| e.borrow().is_some())
}

/// The open draft's typed text and the text its preview was solved for (tests).
#[cfg(test)]
pub fn solved_for() -> Option<(String, String)> {
    EDIT.with(|edit| {
        let edit = edit.borrow();
        let e = edit.as_ref()?;
        Some((e.expr.clone(), e.draft.as_ref()?.checked_expr.clone()))
    })
}

/// Solve the open draft again for `expr`, as a typed value or a moved text does (tests).
#[cfg(test)]
pub fn resolve(app: &SolveApp, expr: &str) {
    EDIT.with(|edit| {
        if let Some(draft) = edit.borrow_mut().as_mut().and_then(|e| e.draft.as_mut()) {
            reevaluate(app, draft, expr);
        }
    });
}

/// The open draft: its expression, the dimension it adds and the sketch it previews (tests).
#[cfg(test)]
pub fn draft_preview() -> Option<(String, solidcraft_engine::sketch::Constraint, solidcraft_engine::sketch::Sketch)> {
    EDIT.with(|edit| {
        let edit = edit.borrow();
        let e = edit.as_ref()?;
        let draft = e.draft.as_ref()?;
        let sk = draft.preview.sketch(draft.sketch)?.sketch.clone();
        let c = sk.constraints.iter().find(|c| c.param.as_deref() == Some(e.param.as_str()))?.clone();
        Some((e.expr.clone(), c, sk))
    })
}

/// A place-first draft, including a driven dimension, for creation tests.
#[cfg(test)]
pub fn placement_dimension_preview(app: &SolveApp) -> Option<solidcraft_engine::sketch::Constraint> {
    let (id, draft) = placement_preview(app)?;
    draft
        .preview
        .sketch(draft.sketch)?
        .sketch
        .constraints
        .iter()
        .find(|c| c.param.as_deref() == Some(id.as_str()) || (c.driven && c.id == id))
        .cloned()
}

/// Dimensions drawn last frame: (id, text centre on screen), for tests and the control channel.
pub fn drawn() -> Vec<(String, Pos2)> {
    DRAWN.with(|d| d.borrow().iter().map(|x| (x.id.clone(), x.text.center())).collect())
}

#[cfg(test)]
mod tests {
    /// #41118: with as many views as a design can show, each picks the values it drew, also the one
    /// that painted first, and a view that draws none takes no other's away.
    #[test]
    fn every_view_picks_the_values_it_drew() {
        let views = u64::try_from(solidcraft_views::MAX_VIEWS).unwrap();
        let text = Rect::from_center_size(Pos2::new(50.0, 50.0), vec2(20.0, 10.0));
        let value = |n: u64| ModelDim { sketch: n, id: "d1".into(), param: None, driven: None, text, on_plane: None };
        let (window, picked) = (egui::ViewportId::ROOT, |n: u64| model_hit_in(egui::ViewportId::ROOT, Some(n), text.center()).map(|d| d.sketch));
        for n in 0..views {
            set_model_drawn_in(window, Some(n), vec![value(n)]);
        }
        set_model_drawn_in(window, Some(views), Vec::new());
        assert!((0..views).all(|n| picked(n) == Some(n)), "{:?}", (0..views).map(picked).collect::<Vec<_>>());
        set_model_drawn_in(window, Some(0), Vec::new());
        assert_eq!((picked(0), picked(1)), (None, Some(1)), "a view that draws none any more has none");
    }

    /// #29997 review: switching Automatic placement off forgets the spot it chose, so Enter adds
    /// the value where the manual preview now shows it. On the old code the spot stayed and
    /// `apply_auto_spot` still sent it.
    #[test]
    fn switching_automatic_placement_off_forgets_its_spot() {
        let kind = ConstraintKind::Length { l: 0, value: 40.0 };
        AUTO_SPOT.with(|s| {
            *s.borrow_mut() = Some(("d1".into(), Vec2::new(0.0, 25.0), kind, Some("aligned"), Vec2::new(20.0, 25.0), Vec2::new(0.0, 25.0)))
        });
        set_auto_place(false);
        let mut p = json!({"entities": ["l1"]});
        apply_auto_spot("d1", &mut p, |_| None);
        AUTO_PLACE.with(|a| a.set(false));
        assert!(p.get("text_offset").is_none() && p.get("text_at").is_none(), "{p}");
    }

    /// #29997 review: a driven length added while Automatic placement shows its value across the
    /// line from the pointer takes that preview when the click is where the pointer stood, and the
    /// click's own side when it is across the line from the pointer. A line along x, the pointer
    /// 6 below it and the spot chosen 8 above: on the old code the click was compared with the
    /// spot's side, so a click where the pointer stood dropped the preview.
    #[test]
    fn a_driven_length_keeps_a_spot_across_the_line_from_the_pointer() {
        let frame = DimFrame::Linear { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(20.0, 0.0), dir: Vec2::new(1.0, 0.0) };
        let pointer = Vec2::new(10.0, -6.0);
        assert!(clicked_on_the_previewed_side(&frame, Vec2::new(10.0, -6.0), pointer), "a click where the pointer stood keeps the preview");
        assert!(clicked_on_the_previewed_side(&frame, Vec2::new(4.0, -1.0), pointer), "a click on the pointer's side keeps it");
        assert!(!clicked_on_the_previewed_side(&frame, Vec2::new(10.0, 8.0), pointer), "a click across the line from the pointer does not");
        let radial = DimFrame::Radial { center: Vec2::ZERO, radius: 5.0, diameter: false, arc: None };
        assert!(clicked_on_the_previewed_side(&radial, Vec2::new(0.0, 8.0), pointer), "only a line has sides");
    }

    /// #29997 review: two circles' gap is sent with the axis it was drafted with, so the command
    /// does not read the axis again from the spot Automatic placement chose. Circles at (0, 0)
    /// and (100, 100), radius 5, drafted horizontal (a gap of 90): with its spot moved to
    /// (50, 75) and no orientation sent, the command chose Aligned there and measured about
    /// 131.42. On the old code no orientation was carried for this kind.
    /// #29997 review: a slot's overall length is sent as `aligned`, so the command keeps it a
    /// slot's overall length; with no orientation (the old code) it read the axis from the
    /// spot and could commit the outer caps' horizontal or vertical gap.
    #[test]
    fn an_automatic_spot_keeps_a_slots_overall_length_along_the_slot() {
        let kind = ConstraintKind::SlotOverallLength { a: 0, b: 1, value: 40.0 };
        assert_eq!(linear_orientation(&kind), Some("aligned"));
    }

    #[test]
    fn an_automatic_spot_keeps_the_axis_of_two_circles() {
        for (axis, want) in [(LinearAxis::Horizontal, "horizontal"), (LinearAxis::Vertical, "vertical"), (LinearAxis::Aligned, "aligned")] {
            let kind = ConstraintKind::CircleCircleDistance { a: 0, b: 1, value: 90.0, circles: Default::default(), axis };
            assert_eq!(linear_orientation(&kind), Some(want), "{axis:?}");
            AUTO_SPOT.with(|s| {
                *s.borrow_mut() =
                    Some(("d1".into(), Vec2::new(0.0, 25.0), kind.clone(), linear_orientation(&kind), Vec2::new(50.0, 75.0), Vec2::new(0.0, 25.0)))
            });
            let mut p = json!({"entities": ["c1", "c2"]});
            apply_auto_spot("d1", &mut p, |_| None);
            assert_eq!(p["orientation"], json!(want), "{p}");
            let mut chosen = json!({"entities": ["c1", "c2"], "orientation": "vertical"});
            apply_auto_spot("d1", &mut chosen, |_| None);
            assert_eq!(chosen["orientation"], json!("vertical"), "the user's choice stays: {chosen}");
        }
        AUTO_SPOT.with(|s| *s.borrow_mut() = None);
    }

    /// #29997 review: a point-to-circle gap is sent with the axis it was drafted with, as two
    /// circles' is, so the command does not read an aligned axis from the spot Automatic
    /// placement chose. On the old code no orientation was carried for this kind.
    #[test]
    fn an_automatic_spot_keeps_the_axis_of_a_point_to_circle_gap() {
        for (axis, want) in [(LinearAxis::Horizontal, "horizontal"), (LinearAxis::Vertical, "vertical"), (LinearAxis::Aligned, "aligned")] {
            let kind = ConstraintKind::PointCircleDistance { p: 0, c: 1, value: 40.0, inside: false, far: false, axis };
            assert_eq!(linear_orientation(&kind), Some(want), "{axis:?}");
            AUTO_SPOT.with(|s| {
                *s.borrow_mut() =
                    Some(("d1".into(), Vec2::new(0.0, 25.0), kind.clone(), linear_orientation(&kind), Vec2::new(50.0, 75.0), Vec2::new(0.0, 25.0)))
            });
            let mut p = json!({"entities": ["p1", "c1"]});
            apply_auto_spot("d1", &mut p, |_| None);
            assert_eq!(p["orientation"], json!(want), "{p}");
        }
        AUTO_SPOT.with(|s| *s.borrow_mut() = None);
    }

    /// #29994 review: a spot Automatic placement chose goes into the command with the
    /// measurement the draft showed, for the driven dimension added at once as for a typed one;
    /// an orientation or type the user chose stays, and another dimension's spot is not used.
    /// The spot is turned into a point against the frame before the solve: a line from (0, 0)
    /// to (20, 0) typed to 40 shows its value over the solved midpoint (20, 0); the command
    /// reads `text_at` against the unsolved midpoint (10, 0), so it must get (10, 25) for the
    /// value to land at (20, 25) after the solve, not (20, 25), which would land at (30, 25).
    #[test]
    fn an_automatic_spot_carries_the_shown_measurement() {
        let kind = ConstraintKind::Length { l: 0, value: 40.0 };
        AUTO_SPOT.with(|s| {
            *s.borrow_mut() = Some(("d1".into(), Vec2::new(0.0, 25.0), kind, Some("horizontal"), Vec2::new(20.0, 25.0), Vec2::new(0.0, 25.0)))
        });
        let unsolved = |_: &ConstraintKind| Some(DimFrame::Linear { p0: Vec2::new(0.0, 0.0), p1: Vec2::new(20.0, 0.0), dir: Vec2::new(1.0, 0.0) });
        let mut p = json!({"entities": ["l1"], "driven": true});
        apply_auto_spot("d1", &mut p, unsolved);
        assert_eq!(p["text_at"], json!([10.0, 25.0]), "against the frame before the solve");
        assert_eq!(p["text_offset"], json!([0.0, 25.0]), "the stored form, as the preview has it");
        assert_eq!(p["orientation"], json!("horizontal"));
        let mut chosen = json!({"orientation": "aligned"});
        apply_auto_spot("d1", &mut chosen, unsolved);
        assert_eq!(chosen["orientation"], json!("aligned"), "an explicit choice stays");
        let mut other = json!({});
        apply_auto_spot("d2", &mut other, unsolved);
        assert!(other.get("text_at").is_none() && other.get("text_offset").is_none(), "another dimension's spot is not used");
        AUTO_SPOT.with(|s| *s.borrow_mut() = None);
    }

    /// A dimension to a midpoint has no frame in the design before the command adds its point:
    /// the value still goes where the preview showed it, not to the default spot.
    #[test]
    fn an_automatic_spot_without_a_frame_yet_keeps_the_preview_spot() {
        let kind = ConstraintKind::Length { l: 0, value: 40.0 };
        AUTO_SPOT.with(|s| {
            *s.borrow_mut() = Some(("d1".into(), Vec2::new(0.0, 25.0), kind, Some("horizontal"), Vec2::new(20.0, 25.0), Vec2::new(0.0, 25.0)))
        });
        let mut p = json!({"entities": ["l1"]});
        apply_auto_spot("d1", &mut p, |_| None);
        assert_eq!(p["text_at"], json!([20.0, 25.0]));
        assert_eq!(p["orientation"], json!("horizontal"));
        AUTO_SPOT.with(|s| *s.borrow_mut() = None);
    }

    /// Two windows can have a canvas at the same place in their own coordinates: a press in one
    /// picks that window's values, not those of the window that painted last.
    #[test]
    fn a_value_press_picks_from_its_own_window() {
        let h = crate::scenario::Harness::new();
        let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let (first, second) = (egui::ViewportId::ROOT, egui::ViewportId::from_hash_of("second window"));
        let value = |id: &str| Drawn {
            id: id.into(),
            param: None,
            driven: None,
            text: Rect::from_center_size(Pos2::new(100.0, 100.0), egui::vec2(40.0, 16.0)),
            segs: Vec::new(),
            marks: Vec::new(),
            extension_segs: 0,
            at: Vec2::ZERO,
        };
        set_drawn((first, canvas), vec![value("c1")]);
        set_drawn((second, canvas), vec![value("c2")]);
        assert!(drag_start(&h.app, (first, canvas), Pos2::new(100.0, 100.0), Vec2::ZERO, false));
        assert_eq!(dragged(), Some(Dragged::Sketch("c1".into())), "the pressed window's value");
        drag_end();
    }

    /// #29997 review: the press that accepted the value editor in one window is that window's
    /// until its own button is up: an idle frame of another window leaves it, and one of its own
    /// window clears it. Before, any window's idle frame cleared it, so the press went on to the
    /// view underneath.
    #[test]
    fn an_accepting_press_is_cleared_only_by_its_own_windows_idle_frame() {
        let (first, second) = (egui::ViewportId::ROOT, egui::ViewportId::from_hash_of("second window"));
        CONSUMED_OUTSIDE_PRESS.set(Some(first));
        clear_consumed_outside_press(second);
        assert!(consumed_outside_press(first), "another window's idle frame leaves it");
        clear_consumed_outside_press(first);
        assert!(!consumed_outside_press(first), "its own window's idle frame clears it");
    }

    /// #29997 review: the press that accepted the value editor in one window is that window's
    /// alone. Another window does not see it as consumed, and a click there is a click of its
    /// own (`accept_outside_click` leaves the first window's press in place); the release in its
    /// own window is consumed. Before, the flag was global: a click in the second window took it
    /// and was swallowed, and the first window's release then went on to the view.
    #[test]
    fn an_accepting_press_is_consumed_only_in_its_own_window() {
        let mut h = crate::scenario::Harness::new();
        let (first, second) = (egui::ViewportId::ROOT, egui::ViewportId::from_hash_of("second window"));
        CONSUMED_OUTSIDE_PRESS.set(Some(first));
        assert!(!consumed_outside_press(second), "another window's press is not the editor's");
        accept_outside_click(&mut h.app, second);
        assert!(consumed_outside_press(first), "a click in another window leaves it");
        assert!(accept_outside_click(&mut h.app, first), "its own release is consumed");
        assert!(!consumed_outside_press(first));
    }

    /// #29997 review: a press in a view whose canvas just moved, before the new canvas is drawn,
    /// drags what that view last showed, never a value another window drew last; and a drag
    /// started with no tool on belongs to its window, as one started with the Dimension tool does,
    /// so another window's released button does not end it. Before, the first press dragged
    /// `c2`, the last window's value, and the second drag had no owner.
    #[test]
    fn a_value_drag_needs_its_own_views_values_and_belongs_to_its_window() {
        let h = crate::scenario::Harness::new();
        let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let moved = Rect::from_min_size(Pos2::new(0.0, 40.0), egui::vec2(800.0, 560.0));
        let (first, second) = (egui::ViewportId::ROOT, egui::ViewportId::from_hash_of("second window"));
        let value = |id: &str| Drawn {
            id: id.into(),
            param: None,
            driven: None,
            text: Rect::from_center_size(Pos2::new(100.0, 100.0), egui::vec2(40.0, 16.0)),
            segs: Vec::new(),
            marks: Vec::new(),
            extension_segs: 0,
            at: Vec2::ZERO,
        };
        set_drawn((first, canvas), vec![value("c1")]);
        set_drawn((second, canvas), vec![value("c2")]);
        assert!(drag_start(&h.app, (first, moved), Pos2::new(100.0, 100.0), Vec2::ZERO, false), "a view not drawn since it moved");
        assert_eq!(dragged(), Some(Dragged::Sketch("c1".into())), "what that view last showed, not the other window's");
        drag_end();
        assert!(drag_start(&h.app, (second, canvas), Pos2::new(100.0, 100.0), Vec2::ZERO, false));
        assert!(value_drag_owned_by(second) && !value_drag_owned_by(first), "the drag is the second window's");
        drag_end();
        assert!(value_drag_owned_by(first), "ended: no owner left");
    }

    /// #29997 review: two tiles of one window keep their own values: a press in a tile, before
    /// its resized canvas is drawn, drags what that tile showed, never the other tile's value at
    /// the same place on screen.
    #[test]
    fn a_value_press_picks_from_its_own_tile() {
        let mut h = crate::scenario::Harness::new();
        let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let moved = Rect::from_min_size(Pos2::new(0.0, 40.0), egui::vec2(800.0, 560.0));
        let window = egui::ViewportId::ROOT;
        let value = |id: &str| Drawn {
            id: id.into(),
            param: None,
            driven: None,
            text: Rect::from_center_size(Pos2::new(100.0, 100.0), egui::vec2(40.0, 16.0)),
            segs: Vec::new(),
            marks: Vec::new(),
            extension_segs: 0,
            at: Vec2::ZERO,
        };
        set_drawn_in((window, canvas), Some(7), vec![value("c7")]);
        set_drawn_in((window, canvas), Some(8), vec![value("c8")]);
        for (tile, want) in [(Some(8), "c8"), (Some(7), "c7")] {
            h.app.viewport.tile = tile;
            assert!(drag_start(&h.app, (window, moved), Pos2::new(100.0, 100.0), Vec2::ZERO, false), "tile {tile:?}");
            assert_eq!(dragged(), Some(Dragged::Sketch(want.into())), "tile {tile:?} drags its own value");
            drag_end();
        }
        h.app.viewport.tile = None;
    }

    /// #29997 review: a layout change mid-drag (the canvas moved or resized) keeps the drag in its
    /// view: the same tile of the same window takes it, and its new canvas is the drag's; another
    /// tile of that window and another window do not. Before, the
    /// new canvas no longer matched and the drag stopped following the pointer.
    #[test]
    fn a_value_drag_follows_its_view_through_a_layout_change() {
        let h = crate::scenario::Harness::new();
        let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let resized = Rect::from_min_size(Pos2::new(0.0, 40.0), egui::vec2(700.0, 560.0));
        let beside = Rect::from_min_size(Pos2::new(800.0, 0.0), egui::vec2(400.0, 600.0));
        let window = egui::ViewportId::ROOT;
        begin_drag(&h.app, Dragged::Sketch("c3".into()), Vec2::ZERO, Vec2::ZERO);
        DRAG.with(|g| {
            let mut g = g.borrow_mut();
            let d = g.as_mut().unwrap();
            d.view = Some(((window, canvas), h.app.cam));
            d.tile = Some(7);
        });
        assert!(!value_drag_in((window, beside), Some(8)), "another tile");
        assert!(!value_drag_in((egui::ViewportId::from_hash_of("second window"), canvas), Some(7)), "another window");
        assert!(value_drag_in((window, resized), Some(7)), "the same view, resized");
        assert_eq!(DRAG.with(|g| g.borrow().as_ref().unwrap().view.map(|(v, _)| v)), Some((window, resized)), "it now holds the new canvas");
        drag_end();
    }

    /// #29997 review: the window and the tile name the drag's view, not its canvas: a layout change
    /// that shrinks the canvas past its old middle (800 px wide to 300) keeps the drag in that
    /// view, and so does an untiled window's canvas moved anywhere. On the old code the view was
    /// the one covering the old canvas's middle, so such a canvas lost the drag.
    #[test]
    fn a_value_drag_keeps_its_view_through_a_canvas_shrunk_past_its_middle() {
        let h = crate::scenario::Harness::new();
        let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let shrunk = Rect::from_min_size(Pos2::ZERO, egui::vec2(300.0, 600.0));
        let window = egui::ViewportId::ROOT;
        for tile in [Some(7), None] {
            begin_drag(&h.app, Dragged::Sketch("c3".into()), Vec2::ZERO, Vec2::ZERO);
            DRAG.with(|g| {
                let mut g = g.borrow_mut();
                let d = g.as_mut().unwrap();
                d.view = Some(((window, canvas), h.app.cam));
                d.tile = tile;
            });
            assert!(value_drag_in((window, shrunk), tile), "{tile:?}: the same view, shrunk");
            assert_eq!(DRAG.with(|g| g.borrow().as_ref().unwrap().view.map(|(v, _)| v)), Some((window, shrunk)), "{tile:?}");
            drag_end();
        }
    }

    /// #29997 review: a layout change with the camera unchanged still rebases the drag's next
    /// step, as a pan does: the same pointer now stands over another sketch point, which the
    /// drag must not take for value movement. Only once: the step after it moves the value again.
    #[test]
    fn a_layout_change_mid_drag_rebases_its_next_step() {
        let h = crate::scenario::Harness::new();
        let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let lower = Rect::from_min_size(Pos2::new(0.0, 40.0), egui::vec2(800.0, 560.0));
        let window = egui::ViewportId::ROOT;
        begin_drag(&h.app, Dragged::Sketch("c3".into()), Vec2::ZERO, Vec2::ZERO);
        DRAG.with(|g| g.borrow_mut().as_mut().unwrap().view = Some(((window, canvas), h.app.cam)));
        assert!(!drag_view_moved(h.app.cam), "nothing changed");
        assert!(value_drag_in((window, lower), None));
        assert!(drag_view_moved(h.app.cam), "the new canvas rebases the next step");
        assert!(!drag_view_moved(h.app.cam), "and only that one");
        drag_end();
    }

    /// #29997 review: a press declined in one window stays declined while another window paints
    /// with its own button up, and only its own window's release forgets it.
    #[test]
    fn a_declined_press_belongs_to_its_window() {
        let (one, two) = (egui::ViewportId::ROOT, egui::ViewportId::from_hash_of("second window"));
        decline_value_drag(one);
        forget_declined_value_drag(two);
        assert!(value_drag_declined(one), "another window's paint keeps it");
        assert!(!value_drag_declined(two), "the other window's own presses are not declined");
        forget_declined_value_drag(one);
        assert!(!value_drag_declined(one), "its own release forgets it");
    }

    /// Automatic placement moves an angle's value only within the sector the pointer chose: its
    /// spot chooses the sector the command measures (review of #29997). For a 90° sector from
    /// +x, the bisector and spots a quarter of the sweep off it are allowed; the opposite
    /// sector, the neighbouring ones and spots within a tenth of the sweep of a line are not,
    /// nor any spot when the sector is unknown. Other dimensions are not limited.
    #[test]
    fn automatic_placement_keeps_an_angle_in_its_sector() {
        let angle = ConstraintKind::Angle { a: 0, b: 1, value: std::f64::consts::FRAC_PI_2, flip: false };
        let sector = Some(DimFrame::Angular { vertex: Vec2::new(5.0, 5.0), d0: Vec2::new(1.0, 0.0), sweep: std::f64::consts::FRAC_PI_2 });
        let at = |deg: f64| Vec2::from_angle(deg.to_radians()) * 10.0;
        for deg in [45.0, 22.5, 67.5] {
            assert!(keeps_sector(&angle, sector, at(deg)), "{deg} degrees is inside");
        }
        for deg in [225.0, 135.0, -45.0, 3.0, 87.0] {
            assert!(!keeps_sector(&angle, sector, at(deg)), "{deg} degrees is outside or on a line");
        }
        assert!(!keeps_sector(&angle, None, at(45.0)), "no sector known: not moved");
        let length = ConstraintKind::Distance { p: 0, q: 1, value: 10.0 };
        assert!(keeps_sector(&length, None, at(225.0)), "a length is not limited");
    }

    /// #29997 review: in the Dimension tool a dimension a closed group holds is not dragged, as a
    /// click on it there does not edit it: it changes only with Edit Group Contents. With no tool
    /// active its value is dragged to a clearer spot, as on `main`, since moving the text leaves
    /// the sketch as it is. Before, the tool's press moved the value; and then a held value could
    /// not be dragged with no tool either.
    #[test]
    fn a_value_held_by_a_closed_group_is_dragged_only_outside_the_dimension_tool() {
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "S"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [40, 0], [40, 20], [0, 20]], "closed": true})).unwrap();
        h.app.run("sketch.dimension", json!({"entities": ["l1"], "value": 40})).unwrap();
        h.app.run("sketch.group.make", json!({"curves": ["l1", "l2", "l3", "l4"], "name": "Plate"})).unwrap();
        let sketch = h.app.session.active_sketch.expect("the sketch is open");
        let held = h.app.session.doc.sketch(sketch).unwrap().groups[0].held.clone();
        let id = held.first().cloned().unwrap_or_else(|| panic!("the group holds the dimension: {held:?}"));
        let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let view = (egui::ViewportId::ROOT, canvas);
        let drawn = Drawn {
            id: id.clone(),
            param: None,
            driven: None,
            text: Rect::from_center_size(Pos2::new(100.0, 100.0), egui::vec2(40.0, 16.0)),
            segs: Vec::new(),
            marks: Vec::new(),
            extension_segs: 0,
            at: Vec2::ZERO,
        };
        set_drawn(view, vec![drawn]);
        h.app.tool = crate::tools::Tool::for_command("sketch.dimension");
        assert!(h.app.tool.is_some(), "the Dimension tool is on");
        assert!(!drag_start(&h.app, view, Pos2::new(100.0, 100.0), Vec2::ZERO, false), "{id} is held by Plate");
        assert_eq!(dragged(), None);
        h.app.tool = None;
        assert!(drag_start(&h.app, view, Pos2::new(100.0, 100.0), Vec2::ZERO, false), "with no tool active {id} is dragged");
        assert_eq!(dragged(), Some(Dragged::Sketch(id.clone())));
        drag_end();
    }

    /// A view change mid-drag rebases from where the pointer has already moved a sketch value
    /// (`applied`), so the value neither jumps back nor by the navigation; and only the drag's
    /// own view counts, with its camera noted only at the drag's steps.
    #[test]
    fn a_rebased_value_drag_keeps_the_distance_already_moved() {
        let h = crate::scenario::Harness::new();
        let canvas = Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 600.0));
        let view = (egui::ViewportId::ROOT, canvas);
        begin_drag(&h.app, Dragged::Sketch("c7".into()), Vec2::ZERO, Vec2::ZERO);
        DRAG.with(|g| {
            let mut g = g.borrow_mut();
            let d = g.as_mut().unwrap();
            d.view = Some((view, h.app.cam));
            d.applied = Vec2::new(10.0, 0.0);
        });
        rebase_drag(Vec2::new(50.0, 5.0));
        assert_eq!(DRAG.with(|g| g.borrow().as_ref().unwrap().press), Vec2::new(40.0, 5.0), "the next step goes on from +10, not from 0");
        assert!(value_drag_in(view, None));
        assert!(!value_drag_in((egui::ViewportId::ROOT, canvas.translate(egui::vec2(900.0, 0.0))), Some(8)), "another tile is not the drag's");
        assert!(!value_drag_in((egui::ViewportId::from_hash_of("second window"), canvas), None), "nor a canvas at the same place in another window");
        assert!(!drag_view_moved(h.app.cam));
        let mut panned = h.app.cam;
        panned.target.x += 5.0;
        assert!(drag_view_moved(panned), "a navigation between steps shows at the next step");
        assert!(!drag_view_moved(panned), "and once only");
        drag_end();
        assert!(!drag_view_moved(h.app.cam), "a new drag does not compare with an ended one");
    }

    use super::*;

    #[test]
    fn namespace_quick_create_checks_the_destination_in_both_editors() {
        let mut doc = solidcraft_engine::doc::Document::new("test");
        doc.create_parameter_group("servo", None, true).unwrap();
        for (name, valid) in [("servo.depth", true), ("missing.depth", false), ("servo", false)] {
            let error = format!("unknown parameter `{name}`");
            assert_eq!(crate::tool_form::unknown_variable(&doc, Some(&error)).is_some(), valid);
            assert_eq!(dimension_value_or_definition(&doc, &doc, "d1", name, Some("5 mm")), if valid { "servo.depth = 5 mm" } else { name });
        }
    }

    #[test]
    fn variable_creation_only_uses_free_parameter_names() {
        let mut doc = solidcraft_engine::doc::Document::new("Test");
        doc.add_user_param("width", "20 mm", Some("mm"), None).unwrap();
        let name = |typed: &str| dimension_value_or_definition(&doc, &doc, "width", typed, None);
        assert_eq!(name("breite"), "breite = 20 mm");
        assert_eq!(name("width"), "width", "existing names remain references");
        assert_eq!(name("sin"), "sin", "reserved functions are not new variables");
        assert_eq!(name("12width"), "12width", "invalid names keep normal validation");
        assert_eq!(name("breite = 50 mm"), "breite = 50 mm", "explicit definitions are unchanged");
        let mut inch = solidcraft_engine::doc::Document::new("Inch");
        inch.units = "in".into();
        let length = inch.new_model_param("30", "mm").unwrap();
        assert_eq!(
            dimension_value_or_definition(&inch, &inch, &length, "height", None),
            "height = 30 mm",
            "a legacy bare model length remains millimetres in an inch design"
        );
        let angle = inch.new_model_param("45", "deg").unwrap();
        assert_eq!(dimension_value_or_definition(&inch, &inch, &angle, "sweep", None), "sweep = 45", "non-length expressions are unchanged");
        assert_eq!(
            dimension_value_or_definition(&inch, &inch, "missing", "driven", Some("20 mm")),
            "driven = 20 mm",
            "driven dimensions use the measured expression when the source has no parameter"
        );
        assert_eq!(
            dimension_value_or_definition(&inch, &inch, "missing", "driven = 25 mm", Some("20 mm")),
            "driven = 25 mm",
            "an explicit definition is never replaced"
        );
    }

    fn refused_variable() -> (crate::scenario::Harness, usize) {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,0],[30,0]]})).unwrap();
        h.app.run("sketch.dimension", json!({"entities":["l1"],"value":"30 mm"})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.settle();
        let before = h.app.session.undo.len();
        edit_param(&h.app, "d1");
        h.settle();
        h.step(&json!({"text":"plateWidth"})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        h.settle();
        assert!(editing());
        assert!(h.app.status.as_ref().is_some_and(|s| s.2 && s.0.contains("unknown parameter")), "{:?}", h.app.status);
        assert!(crate::scenario::rect_of("dim:create_variable").is_some());
        assert!(h.app.session.doc.param("plateWidth").is_none());
        assert_eq!(h.app.session.undo.len(), before);
        (h, before)
    }

    #[test]
    fn second_enter_confirms_create_variable_with_the_original_value() {
        let (mut h, before) = refused_variable();
        h.step(&json!({"key":"Enter"})).unwrap();
        h.settle();
        assert!(!editing(), "{:?}", h.app.status);
        assert!(h.app.session.doc.param("d1").is_none());
        assert_eq!(h.app.session.doc.param("plateWidth").unwrap().expr, "30 mm");
        assert_eq!(h.app.session.undo.len(), before + 1);
    }

    #[test]
    fn editing_clears_create_variable_and_escape_cancels_the_new_offer() {
        let (mut h, before) = refused_variable();
        h.step(&json!({"key":"A","cmd":true})).unwrap();
        h.step(&json!({"text":"plateHeight"})).unwrap();
        h.frames(2);
        assert!(crate::scenario::rect_of("dim:create_variable").is_none());
        h.step(&json!({"key":"Enter"})).unwrap();
        h.settle();
        assert!(crate::scenario::rect_of("dim:create_variable").is_some());
        h.step(&json!({"key":"Escape"})).unwrap();
        h.settle();
        assert!(!editing());
        assert!(h.app.session.doc.param("plateWidth").is_none());
        assert!(h.app.session.doc.param("plateHeight").is_none());
        assert_eq!(h.app.session.doc.param("d1").unwrap().expr, "30 mm");
        assert_eq!(h.app.session.undo.len(), before);
    }

    /// #11057: a value typed before its target keeps a 30 px gap from the pointer, and near the
    /// viewport's edge it opens on the pointer's other side instead of sliding back over it.
    #[test]
    fn the_value_box_keeps_its_gap_from_the_pointer() {
        use egui::pos2;
        let view = egui::Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0));
        let size = vec2(220.0, 80.0);
        let a = edit_anchor(pos2(300.0, 200.0), Some(view), size);
        assert_eq!(a, pos2(330.0, 230.0), "30 px below and right of the pointer");
        // Its right and bottom edges stop 30 px short of the pointer.
        let a = edit_anchor(pos2(960.0, 560.0), Some(view), size);
        assert_eq!((a.x + 220.0, a.y + 80.0), (930.0, 530.0), "left of and above the pointer");
    }

    /// #11057: wherever the pointer is and whatever the box's size, the box stays inside the view
    /// and out of the square of `EDIT_GAP` around the pointer: a box drawn taller than its
    /// estimate, flipped above the pointer, ends short of it, and in a small view the box slides
    /// along one axis but keeps its gap on the other.
    #[test]
    fn the_value_box_never_covers_the_pointer_and_stays_in_the_view() {
        use egui::pos2;
        let clear = |a: Pos2, size: egui::Vec2, p: Pos2| {
            let r = Rect::from_min_size(a, size);
            r.left() >= p.x + EDIT_GAP - 1e-3
                || r.right() <= p.x - EDIT_GAP + 1e-3
                || r.top() >= p.y + EDIT_GAP - 1e-3
                || r.bottom() <= p.y - EDIT_GAP + 1e-3
        };
        // A tall box (a wrapped error line) near the bottom: above the pointer by its real height.
        let view = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 600.0));
        let tall = vec2(228.0, 130.0);
        let a = edit_anchor(pos2(300.0, 560.0), Some(view), tall);
        assert_eq!(a.y + tall.y, 530.0, "the bottom edge stops 30 px above the pointer");
        // A view too short for the box above or below the pointer but wide enough beside it.
        let short = Rect::from_min_size(pos2(0.0, 0.0), vec2(1000.0, 120.0));
        let a = edit_anchor(pos2(500.0, 60.0), Some(short), vec2(220.0, 80.0));
        assert_eq!(a.x, 530.0, "beside the pointer, right of it");
        assert!(clear(a, vec2(220.0, 80.0), pos2(500.0, 60.0)));
        // A view too narrow for the box beside the pointer but tall enough below it.
        let narrow = Rect::from_min_size(pos2(0.0, 0.0), vec2(260.0, 600.0));
        let a = edit_anchor(pos2(130.0, 100.0), Some(narrow), vec2(220.0, 80.0));
        assert_eq!(a.y, 130.0, "below the pointer, slid sideways into the view");
        assert!(clear(a, vec2(220.0, 80.0), pos2(130.0, 100.0)));
        // A sweep of pointers over views of several sizes and offsets, and boxes of several sizes.
        let views = [
            view,
            Rect::from_min_size(pos2(240.0, 60.0), vec2(700.0, 420.0)),
            Rect::from_min_size(pos2(40.0, 30.0), vec2(300.0, 260.0)),
            short,
            narrow,
        ];
        for view in views {
            for size in [vec2(220.0, 80.0), vec2(236.0, 96.0), vec2(228.0, 140.0), vec2(120.0, 80.0)] {
                for i in 0..=20 {
                    for j in 0..=20 {
                        let p = pos2(view.left() + view.width() * i as f32 / 20.0, view.top() + view.height() * j as f32 / 20.0);
                        let a = edit_anchor(p, Some(view), size);
                        let r = Rect::from_min_size(a, size);
                        let room = view.width() >= size.x + EDIT_MARGIN && view.height() >= size.y + EDIT_MARGIN;
                        if room {
                            assert!(r.left() >= view.left() && r.top() >= view.top(), "{view:?} {size:?} {p:?}: {r:?}");
                            assert!(
                                r.right() <= view.right() - EDIT_MARGIN + 1e-3 && r.bottom() <= view.bottom() - EDIT_MARGIN + 1e-3,
                                "{view:?} {size:?} {p:?}: {r:?}"
                            );
                        }
                        // Clear of the pointer whenever the view has room for the box on one of its
                        // sides: above or below it, or left or right of it.
                        let vertical = p.y + EDIT_GAP + size.y <= view.bottom() - EDIT_MARGIN || p.y - EDIT_GAP - size.y >= view.top();
                        let horizontal = p.x + EDIT_GAP + size.x <= view.right() - EDIT_MARGIN || p.x - EDIT_GAP - size.x >= view.left();
                        if room && (vertical || horizontal) {
                            assert!(clear(a, size, p), "{view:?} {size:?} {p:?}: {r:?}");
                        }
                    }
                }
            }
        }
        // A view or pointer that is not a number does not panic.
        let _ = edit_anchor(pos2(f32::NAN, f32::INFINITY), Some(view), vec2(220.0, 80.0));
    }

    #[test]
    fn edit_anchor_in_crosses_panel_strip_seams_into_open_canvas() {
        use crate::panel_runtime::{egui_rect, logical_rect, resolve_usable_region};
        use egui::pos2;
        let domain = Rect::from_min_max(pos2(0.0, 100.0), pos2(1600.0, 900.0));
        let browser = Rect::from_min_max(pos2(7.0, 107.0), pos2(257.0, 370.0));
        let palette = Rect::from_min_max(pos2(1343.0, 107.0), pos2(1593.0, 670.0));
        let usable = resolve_usable_region(logical_rect(domain), &[logical_rect(browser), logical_rect(palette)]).unwrap();
        let drawable = usable
            .free
            .iter()
            .max_by(|a, b| (a.size.width * a.size.height).total_cmp(&(b.size.width * b.size.height)))
            .copied()
            .map(egui_rect)
            .unwrap();
        // The single largest sweep slab ends at the right palette's bottom (y = 670), even though
        // the middle of the canvas below y = 670 is completely clear down to y = 900.
        assert!(drawable.bottom() <= 671.0, "largest sweep slab stops at palette bottom: {drawable:?}");
        let size = vec2(220.0, EDIT_HEIGHT);
        let at = pos2(760.0, 672.0);
        let opens = edit_anchor_in(at, Some(drawable), Some(&usable), size);
        assert_eq!(opens, pos2(790.0, 702.0), "opens below and right in the open canvas instead of flipping above");
        assert_eq!(kept_in_usable(opens, size, Some(drawable), Some(&usable)), opens, "pinning keeps the open-canvas placement");
    }

    #[test]
    fn plain_values_are_numbers_with_an_optional_unit() {
        for t in ["10", " 10 mm ", "12.5", "2,5", "-3", "+4", "45 deg", "45°", "1in"] {
            assert!(is_plain_value(t), "{t:?}");
        }
        for t in ["", "10 + ", "2 * (", "Width - ", "width", "d1", "10 mm + d2", "(10)", "mm", "-"] {
            assert!(!is_plain_value(t), "{t:?}");
        }
    }

    /// A sketch's dimensions draw their lines and arrows in the theme's dimension colours,
    /// driving and driven, never in the colour of the curves they measure (#7861).
    #[test]
    fn dimensions_are_drawn_in_the_dimension_colours() {
        fn strokes(s: &Shape, out: &mut std::collections::BTreeSet<[u8; 4]>) {
            match s {
                Shape::LineSegment { stroke, .. } => {
                    out.insert(stroke.color.to_array());
                }
                Shape::Path(p) => {
                    if let egui::epaint::ColorMode::Solid(c) = p.stroke.color {
                        out.insert(c.to_array());
                    }
                }
                Shape::Vec(v) => v.iter().for_each(|s| strokes(s, out)),
                _ => {}
            }
        }
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let mut line = |y: f64| {
            h.app.run("sketch.line", json!({"points":[[0,y],[30,y]],"connect":false,"infer":false})).unwrap()["curves"][0]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let (driving, driven) = (line(0.0), line(20.0));
        h.app.run("sketch.dimension", json!({"entities":[driving],"value":30})).unwrap();
        h.app.run("sketch.dimension", json!({"entities":[driven],"driven":true})).unwrap();
        h.app.session.selection.clear();
        h.call("ui.view", json!({"view":"top"}));
        h.settle();
        h.frames(2);
        assert_eq!(drawn().len(), 2, "both dimensions are drawn");
        let tk = Tokens::get();
        let mut seen = std::collections::BTreeSet::new();
        h.shapes.iter().for_each(|s| strokes(&s.shape, &mut seen));
        for (name, c) in [("dimension", tk.dimension), ("dimension_driven", tk.dimension_driven)] {
            assert!(seen.contains(&c.to_array()), "no line drawn in {name} {c:?}: {seen:?}");
            assert_ne!(c, tk.sketch, "{name}");
            assert_ne!(c, tk.sketch_fixed, "{name}");
        }
        cancel();
    }

    /// #17575: a dimension's lines draw over a rim in the theme's halo colour, so they read on a
    /// lit face in the Dark theme; the `dimension_rim` preference turns the rim off.
    #[test]
    fn dimension_lines_carry_a_rim_unless_the_preference_is_off() {
        fn rims(s: &Shape, rim: egui::Color32, out: &mut usize) {
            match s {
                Shape::Path(p) if matches!(p.stroke.color, egui::epaint::ColorMode::Solid(c) if c == rim) => *out += 1,
                Shape::Vec(v) => v.iter().for_each(|s| rims(s, rim, out)),
                _ => {}
            }
        }
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let l = h.app.run("sketch.line", json!({"points":[[0,0],[30,0]],"connect":false,"infer":false})).unwrap()["curves"][0]
            .as_str()
            .unwrap()
            .to_owned();
        h.app.run("sketch.dimension", json!({"entities":[l],"value":30})).unwrap();
        h.app.session.selection.clear();
        h.call("ui.view", json!({"view":"top"}));
        let rim = Tokens::get().sketch_halo;
        for (on, expect) in [(true, true), (false, false)] {
            h.call("ui.prefs", json!({"dimension_rim": on}));
            h.settle();
            h.frames(2);
            let mut n = 0;
            h.shapes.iter().for_each(|s| rims(&s.shape, rim, &mut n));
            assert_eq!(n > 0, expect, "dimension_rim {on}: {n} rim strokes");
        }
        assert!(crate::prefs::Prefs::default().dimension_rim, "the rim is on by default");
        cancel();
    }

    /// #14121: the size preference scales a sketch dimension's text, and a custom colour paints
    /// its lines, arrows and value; the theme's dimension colour is replaced.
    #[test]
    fn dimension_text_size_and_colour_follow_the_preferences() {
        fn strokes(s: &Shape, out: &mut std::collections::BTreeSet<[u8; 4]>) {
            match s {
                Shape::LineSegment { stroke, .. } => {
                    out.insert(stroke.color.to_array());
                }
                Shape::Path(p) => {
                    if let egui::epaint::ColorMode::Solid(c) = p.stroke.color {
                        out.insert(c.to_array());
                    }
                }
                Shape::Vec(v) => v.iter().for_each(|s| strokes(s, out)),
                _ => {}
            }
        }
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,0],[30,0]],"connect":false,"infer":false})).unwrap();
        h.app.run("sketch.dimension", json!({"entities":["l1"],"value":30})).unwrap();
        h.app.session.selection.clear();
        h.call("ui.view", json!({"view":"top"}));
        h.settle();
        h.frames(2);
        let (_, centre) = drawn().into_iter().next().expect("the dimension is drawn");
        fn text_near(s: &Shape, centre: Pos2) -> Option<egui::epaint::TextShape> {
            match s {
                // The painted galley's box differs a little from the dimension's text box around it.
                Shape::Text(t) if (t.visual_bounding_rect().center() - centre).length() < 8.0 => Some(t.clone()),
                Shape::Vec(v) => v.iter().find_map(|s| text_near(s, centre)),
                _ => None,
            }
        }
        let text_at = |h: &crate::scenario::Harness| h.shapes.iter().find_map(|s| text_near(&s.shape, centre)).expect("the dimension value is drawn");
        let before = text_at(&h);
        let custom = egui::Color32::from_rgb(0x12, 0x34, 0x56);
        h.call("ui.prefs", json!({"dimension_text_scale":2.0,"dimension_colour":[0x12,0x34,0x56]}));
        h.frames(2);
        let after = text_at(&h);
        assert!(
            (after.galley.size().y - before.galley.size().y * 2.0).abs() <= 2.0,
            "the text height {} doubles to {}",
            before.galley.size().y,
            after.galley.size().y
        );
        assert_eq!(after.fallback_color, custom, "the value takes the custom colour");
        let mut seen = std::collections::BTreeSet::new();
        h.shapes.iter().for_each(|s| strokes(&s.shape, &mut seen));
        assert!(seen.contains(&custom.to_array()), "the dimension lines and arrows take the custom colour: {seen:?}");
        assert!(!seen.contains(&Tokens::get().dimension.to_array()), "the theme's dimension colour is replaced");
        cancel();
    }

    /// Typing `rad` into a new dimension's value lists `radius` although `rad` is itself the
    /// radians unit; the popup is unarmed, so Down then Enter completes the name and the
    /// dimension takes it (#3663).
    #[test]
    fn a_name_that_extends_a_unit_is_offered_and_completes() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("parameters.add", json!({"name":"radius","expression":"10 mm"})).unwrap();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,10],[40,10]],"infer":false})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        h.step(&json!({"click":{"sketch":[25,10]}})).unwrap();
        assert!(editing(), "{:?}", h.app.status);
        h.step(&json!({"text":"rad"})).unwrap();
        h.frames(2);
        assert!(crate::params_dialog::suggestions(&h.ctx, "rad").iter().any(|s| s.text == "radius"));
        assert_eq!(crate::expression_complete::popup_state(&h.ctx), Some((1, true)), "a unit with no number before it is a prefix: armed");
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(editing(), "Enter completed the name, the editor stays open: {:?}", h.app.status);
        assert_eq!(EDIT.with(|e| e.borrow().as_ref().map(|e| e.expr.clone())), Some("radius".to_string()));
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(!editing(), "{:?}", h.app.status);
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let dim = sk.constraints.iter().find_map(|c| c.param.as_deref()).expect("the dimension was added");
        assert_eq!(h.app.session.doc.param(dim).map(|p| p.expr.as_str()), Some("radius"));
        h.step(&json!({"key":"Escape"})).unwrap();
        cancel();
    }

    /// A dimension box reached by a finger shows the number pad: its keys type the value, the
    /// frame asks for no system keyboard, and its Enter applies. With a mouse the box asks for
    /// the keyboard as before (#24022).
    #[test]
    fn a_finger_types_a_dimension_on_the_number_pad_without_the_system_keyboard() {
        use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,10],[40,10]],"infer":false})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        h.step(&json!({"click":{"sketch":[25,10]}})).unwrap();
        assert!(editing(), "{:?}", h.app.status);
        h.frames(2);
        let key = |label: &str| {
            let suffix = format!(":{label}");
            solidcraft_ui_registry::handles("dialog:button:").into_iter().find(|(k, _)| k.ends_with(&suffix)).map(|(_, at)| [at.x, at.y])
        };
        assert!(key("8").is_none(), "no pad for a mouse");
        assert!(h.output.ime.is_some(), "the box asks for the keyboard");
        let mut finger = PointerFrame::default();
        for phase in [Phase::Down, Phase::Up] {
            finger.push(PointerEvent::new(Source::Touch, 1, phase, egui::pos2(4.0, 4.0), 0.0));
        }
        h.frame_with_input(vec![], finger);
        h.frames(2);
        assert!(editing() && h.output.ime.is_none(), "the pad keeps the system keyboard closed");
        let text_at = || EDIT.with(|edit| edit.borrow().as_ref().and_then(|e| e.draft.as_ref()).and_then(|d| d.at));
        let before = text_at();
        for label in ["4", "2"] {
            let at = key(label).unwrap_or_else(|| panic!("the pad's {label} key"));
            h.step(&json!({"click": at})).unwrap();
            assert_eq!(text_at(), before, "a finger tapping {label} types without moving the dimension text");
        }
        let at = h.at(&json!({"sketch":[25,25]})).unwrap();
        let p = egui::pos2(at[0] as f32, at[1] as f32);
        assert!(!PAD_AT.get().unwrap().1.contains(p), "the pen hovers outside the pad");
        let mut pen = PointerFrame::default();
        pen.push(PointerEvent::new(Source::Pen, 1, Phase::Move, p, 0.0));
        h.frame_with_input(vec![egui::Event::PointerMoved(p)], pen);
        h.frames(2);
        assert!(pad_shown(), "pen hover keeps the pad open");
        assert_ne!(text_at(), before, "pen hover outside the pad still places the dimension text");
        let at = key("Enter").expect("the pad's Enter key");
        h.step(&json!({"click":at})).unwrap();
        assert!(!editing(), "{:?}", h.app.status);
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let dim = sk.constraints.iter().find_map(|c| c.param.as_deref()).expect("the dimension was added");
        assert_eq!(h.app.session.doc.param(dim).map(|p| p.expr.as_str()), Some("42"));
        h.step(&json!({"key":"Escape"})).unwrap();
        cancel();
    }

    /// With the number pad turned off in Preferences, a device the system takes for a pen brings
    /// no pad up under the dimension box, and a typed value applies as with a mouse (#33837).
    #[test]
    fn with_the_pad_turned_off_a_pen_brings_none_up_under_a_dimension() {
        use crate::input_sources::{Phase, PointerEvent, PointerFrame, Source};
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.call("ui.prefs", json!({"number_pad": false}));
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,10],[40,10]],"infer":false})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        h.step(&json!({"click":{"sketch":[25,10]}})).unwrap();
        assert!(editing(), "{:?}", h.app.status);
        let mut pen = PointerFrame::default();
        pen.push(PointerEvent::new(Source::Pen, 1, Phase::Move, egui::pos2(4.0, 4.0), 0.0));
        h.frame_with_input(vec![], pen);
        h.frames(2);
        assert!(editing() && !pad_shown(), "off: no pad");
        h.call("ui.prefs", json!({"number_pad": true}));
        h.frames(2);
        assert!(pad_shown(), "on again: the pad");
        h.call("ui.prefs", json!({"number_pad": false}));
        h.frames(2);
        assert!(editing() && !pad_shown());
        h.step(&json!({"text":"42"})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        assert!(!editing(), "{:?}", h.app.status);
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let dim = sk.constraints.iter().find_map(|c| c.param.as_deref()).expect("the dimension was added");
        assert_eq!(h.app.session.doc.param(dim).map(|p| p.expr.as_str()), Some("42"));
        cancel();
    }

    #[test]
    fn placement_previews_radial_and_angular_dimensions_and_invalidates_on_document_change() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.circle.center", json!({"center":[30,30],"radius":5})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,10],[20,10]],"infer":false,"connect":false})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,10],[10,20]],"infer":false,"connect":false})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        for (picks, at, angular) in [(vec![[35, 30]], [40, 40], false), (vec![[13, 10], [10, 13]], [18, 18], true)] {
            h.step(&json!({"start":"sketch.dimension"})).unwrap();
            for pick in picks {
                h.step(&json!({"click":{"sketch":pick}})).unwrap();
            }
            // The picks determine the dimension, so its value took the keyboard; Tab hands
            // them back to placing first.
            assert_eq!(live(), Some(false));
            h.frames(4);
            h.step(&json!({"key":"Tab"})).unwrap();
            h.step(&json!({"move":{"sketch":at}})).unwrap();
            let (param, draft) = placement_preview(&h.app).unwrap();
            let constraint =
                draft.preview.sketch(draft.sketch).unwrap().sketch.constraints.iter().find(|c| c.param.as_deref() == Some(&param)).unwrap();
            assert_eq!(constraint.kind.is_angle(), angular);
            assert!(!editing());
            let (_, cached) = placement_preview(&h.app).unwrap();
            assert!(Arc::ptr_eq(&draft.preview_doc, &cached.preview_doc), "stationary pointer reuses inference");
            h.app.run("sketch.point", json!({"point":[50,50]})).unwrap();
            let (_, refreshed) = placement_preview(&h.app).unwrap();
            assert!(!Arc::ptr_eq(&draft.preview_doc, &refreshed.preview_doc));
            h.step(&json!({"key":"Escape"})).unwrap();
        }
        cancel();
    }

    /// Typing `w = 20` into a new dimension's value defines the user parameter `w` and
    /// dimensions with it, in one undo step, and the status line says so (#2916). A taken name
    /// is refused and the editor stays open with the text to correct.
    #[test]
    fn typing_a_definition_adds_the_parameter_and_dimensions_with_it() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,10],[40,10]],"infer":false})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        let undo = h.app.session.undo.len();
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        h.step(&json!({"click":{"sketch":[25,10]}})).unwrap();
        assert!(editing());
        h.step(&json!({"text":"w = 20"})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(!editing(), "{:?}", h.app.status);
        let w = h.app.session.doc.param("w").expect("the user parameter was added");
        assert!(!w.model && w.expr.as_str() == "20" && w.unit == "mm", "{w:?}");
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let dim = sk.constraints.iter().find_map(|c| c.param.as_deref()).expect("the dimension was added");
        assert_eq!(h.app.session.doc.param(dim).map(|p| p.expr.as_str()), Some("w"));
        assert_eq!(h.app.session.undo.len(), undo + 1, "one undo step");
        assert!(h.app.status.as_ref().is_some_and(|s| !s.2 && s.0.contains("`w`")), "{:?}", h.app.status);
        // The same name again is refused; the editor keeps the text.
        h.app.run("sketch.line", json!({"points":[[10,30],[40,30]],"infer":false})).unwrap();
        let undo = h.app.session.undo.len();
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        h.step(&json!({"click":{"sketch":[25,30]}})).unwrap();
        h.step(&json!({"text":"w = 25"})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(editing(), "{:?}", h.app.status);
        // The refusal reads as the command's own words, in the status line and in the box.
        let taken = "Sketch Dimension: there is already a parameter `w`: type `w` to use it, or change it in Parameters";
        assert_eq!(h.app.status.as_ref().map(|s| (s.0.as_str(), s.2)), Some((taken, true)));
        assert_eq!(box_error(), Some(taken.to_string()));
        assert_eq!(EDIT.with(|e| e.borrow().as_ref().map(|e| e.expr.clone())), Some("w = 25".to_string()));
        assert_eq!(h.app.session.undo.len(), undo, "a refused definition changed nothing");
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        // A reserved name says what kind of word it is. The line goes below the first one: the
        // ribbon floats over the top of the canvas, and a click at sketch y = 50 would land on it.
        h.app.run("sketch.line", json!({"points":[[10,-10],[40,-10]],"infer":false})).unwrap();
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        h.step(&json!({"click":{"sketch":[25,-10]}})).unwrap();
        h.step(&json!({"text":"mm = 5"})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        assert!(editing(), "{:?}", h.app.status);
        let reserved = "Sketch Dimension: `mm` is a unit name, so it cannot be a parameter name";
        assert_eq!(h.app.status.as_ref().map(|s| (s.0.as_str(), s.2)), Some((reserved, true)));
        assert_eq!(box_error(), Some(reserved.to_string()));
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        cancel();
    }

    /// The error shown inside the open value box.
    fn box_error() -> Option<String> {
        EDIT.with(|e| e.borrow().as_ref().and_then(|e| e.draft.as_ref()).and_then(|d| d.error.clone()))
    }

    /// Placing a dimension the sketch can't take previews it as driven: in the draft it is a
    /// driven constraint with no parameter, labelled in parentheses (#320).
    #[test]
    fn an_over_constraining_placement_previews_a_driven_dimension() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,10],[30,10]],"infer":false})).unwrap();
        h.app.run("sketch.dimension", json!({"entities":["l1"],"value":"20 mm"})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        let baseline = h.app.session.doc.to_json();
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        h.step(&json!({"click":{"sketch":[20,10]}})).unwrap();
        h.step(&json!({"move":{"sketch":[20,20]}})).unwrap();
        h.settle();
        let (id, draft) = placement_preview(&h.app).expect("an over-constraining dimension still previews");
        assert!(draft.driven);
        let sk = &draft.preview.sketch(draft.sketch).unwrap().sketch;
        let c = sk.constraints.iter().find(|c| c.id == id).unwrap();
        assert!(c.driven && c.param.is_none(), "{c:?}");
        assert!(matches!(c.kind, ConstraintKind::Length {value,..} if (value-20.).abs()<1e-6));
        assert_eq!(label(&c.kind, None, c.driven, "mm", 2, 1), "(20.00 mm)");
        assert!(!editing());
        assert_eq!(h.app.session.doc.to_json(), baseline);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        cancel();
    }

    #[test]
    fn placement_follows_real_pointer_without_editing_or_mutating_design() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[10,10],[30,10]],"infer":false})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        let baseline = h.app.session.doc.to_json();
        let undo = h.app.session.undo.len();
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        h.step(&json!({"click":{"sketch":[20,10]}})).unwrap();
        assert_eq!(live(), Some(false));
        h.frames(4);
        h.step(&json!({"key":"Tab"})).unwrap();
        for at in [[20., 20.], [20., -5.]] {
            h.step(&json!({"move":{"sketch":at}})).unwrap();
            h.settle();
            let (param, draft) = placement_preview(&h.app).expect("a line has a dimension preview");
            assert!((draft.at.unwrap() - Vec2::new(at[0], at[1])).len() < 1e-5);
            let sk = &draft.preview.sketch(draft.sketch).unwrap().sketch;
            let c = sk.constraints.iter().find(|c| c.param.as_deref() == Some(&param)).unwrap();
            assert!(matches!(c.kind, ConstraintKind::Length {value,..} if (value-20.).abs()<1e-6));
            assert!(!editing());
            assert!(drawn().is_empty(), "preview must not become a selectable committed dimension");
            assert_eq!(h.app.session.doc.to_json(), baseline);
            assert_eq!(h.app.session.undo.len(), undo);
        }
        h.step(&json!({"click":{"sketch":[20,-5]}})).unwrap();
        assert!(editing());
        assert_eq!(h.app.session.doc.to_json(), baseline);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        assert!(placement_preview(&h.app).is_none());
        assert_eq!(h.app.session.doc.to_json(), baseline);
        assert_eq!(h.app.session.undo.len(), undo);
        cancel();
    }

    /// Placing an ellipse's half-axis: near the boundary between the major and the minor
    /// half-axis the preview keeps the one it had, from either side, so it does not flip.
    #[test]
    fn an_ellipse_half_axis_preview_keeps_its_axis_near_the_boundary() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.ellipse", json!({"center":[0,0],"major":[20,0],"minor_radius":8})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        h.step(&json!({"click":{"sketch":[14.142,-5.657]}})).unwrap();
        h.frames(4);
        h.step(&json!({"key":"Tab"})).unwrap();
        // Across the major axis, then on the boundary: the major half-axis; past its end, then
        // on the boundary again: the minor one.
        for (at, half) in [([3., 16.], 20.), ([10., 3.6], 20.), ([16., 4.], 8.), ([10., 4.4], 8.)] {
            h.step(&json!({"move":{"sketch":at}})).unwrap();
            h.settle();
            let (param, draft) = placement_preview(&h.app).expect("an ellipse has a dimension preview");
            let sk = &draft.preview.sketch(draft.sketch).unwrap().sketch;
            let c = sk.constraints.iter().find(|c| c.param.as_deref() == Some(&param)).unwrap();
            assert!(matches!(c.kind, ConstraintKind::Distance {value,..} if (value-half).abs()<1e-6), "text at {at:?}: {:?}", c.kind);
        }
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        cancel();
    }

    /// With the minor axis line deleted, D past the major end gives the minor half-axis, and
    /// the view paints it as a length, without R.
    #[test]
    fn an_ellipse_s_minor_half_axis_without_its_axis_is_painted_without_r() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let r = h.app.run("sketch.ellipse", json!({"center":[0,0],"major":[20,0],"minor_radius":8})).unwrap();
        let minor = r["created"]["curves"][2].as_str().unwrap().to_string();
        h.app.run("sketch.delete", json!({"entities":[minor]})).unwrap();
        h.app.run("sketch.dimension", json!({"entities":["e1"],"text_at":[30,3]})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.frames(4);
        let mut texts = Vec::new();
        for clipped in &h.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                if let Shape::Text(t) = shape {
                    texts.push(t.galley.text().to_string());
                }
            });
        }
        assert!(texts.iter().any(|t| t == "8.00 mm"), "{texts:?}");
        assert!(!texts.iter().any(|t| t.starts_with("R8")), "{texts:?}");
        cancel();
    }

    /// With Draw ellipses with their axes off, D on an ellipse gives its minor radius wherever
    /// the text is pulled, as before half-axes, drawn and labelled as a radius (R); on an
    /// ellipse drawn with its axes too.
    #[test]
    fn an_ellipse_gives_its_minor_radius_with_the_axes_preference_off() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.preferences.ellipse_axes = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.ellipse", json!({"center":[0,0],"major":[20,0],"minor_radius":8,"axes":true})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        h.step(&json!({"click":{"sketch":[14.142,-5.657]}})).unwrap();
        h.frames(4);
        h.step(&json!({"key":"Tab"})).unwrap();
        // Across the major axis, where the half-axes give the major one.
        for at in [[3., 16.], [30., 3.]] {
            h.step(&json!({"move":{"sketch":at}})).unwrap();
            h.settle();
            let (param, draft) = placement_preview(&h.app).expect("an ellipse has a dimension preview");
            let sk = &draft.preview.sketch(draft.sketch).unwrap().sketch;
            let c = sk.constraints.iter().find(|c| c.param.as_deref() == Some(&param)).unwrap();
            assert!(matches!(c.kind, ConstraintKind::Radius { value, .. } if (value - 8.).abs() < 1e-6), "text at {at:?}: {:?}", c.kind);
        }
        h.step(&json!({"click":{"sketch":[30,3]}})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        h.settle();
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        assert!(sk.constraints.iter().any(|c| matches!(c.kind, ConstraintKind::Radius { .. })), "{:?}", sk.constraints);
        h.frames(4);
        let mut texts = Vec::new();
        for clipped in &h.shapes {
            crate::test_support::each_shape(&clipped.shape, &mut |shape| {
                if let Shape::Text(t) = shape {
                    texts.push(t.galley.text().to_string());
                }
            });
        }
        assert!(texts.iter().any(|t| t == "R8.00 mm"), "{texts:?}");
        cancel();
    }

    /// The preview's half-axis of an ellipse at a pointer position.
    fn previewed_half_axis(h: &mut crate::scenario::Harness, at: [f64; 2]) -> f64 {
        h.step(&json!({"move":{"sketch":at}})).unwrap();
        h.settle();
        let (id, draft) = placement_preview(&h.app).expect("an ellipse has a dimension preview");
        let sk = &draft.preview.sketch(draft.sketch).unwrap().sketch;
        let c = sk.constraints.iter().find(|c| c.param.as_deref() == Some(&id) || c.id == id).unwrap();
        let ConstraintKind::Distance { value, .. } = c.kind else { panic!("text at {at:?}: {:?}", c.kind) };
        value
    }

    /// An ellipse's half-axis placement starts from where its text is: neither the draft made
    /// before the text was placed (the minor half-axis by default) nor the dimension placed
    /// before it biases which half-axis it takes near the boundary. (That dimension is undone
    /// first: while it holds the major half-axis, D gives the minor one wherever the text is.)
    #[test]
    fn an_ellipse_half_axis_placement_starts_from_where_its_text_is() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.ellipse", json!({"center":[0,0],"major":[20,0],"minor_radius":8})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        // Picked near the boundary on the major side, the text first where it was picked, then
        // near the boundary again: the major.
        h.step(&json!({"click":{"sketch":[13.383,-5.945]}})).unwrap();
        h.frames(4);
        h.step(&json!({"key":"Tab"})).unwrap();
        assert!((previewed_half_axis(&mut h, [10., 4.4]) - 20.).abs() < 1e-6);
        h.step(&json!({"click":{"sketch":[10,4.4]}})).unwrap();
        assert!(editing());
        h.step(&json!({"text":"20"})).unwrap();
        h.step(&json!({"key":"Enter"})).unwrap();
        h.settle();
        assert!(!editing());
        h.app.run("edit.undo", json!({})).unwrap();
        h.settle();
        // The next one on the same ellipse, picked near the boundary on the minor side, the
        // text where it was picked: the minor.
        h.step(&json!({"click":{"sketch":[14.863,-5.353]}})).unwrap();
        h.frames(4);
        h.step(&json!({"key":"Tab"})).unwrap();
        assert!((previewed_half_axis(&mut h, [14.863, -5.353]) - 8.).abs() < 1e-6);
        h.step(&json!({"key":"Escape"})).unwrap();
        h.step(&json!({"key":"Escape"})).unwrap();
        cancel();
    }

    /// #29994 review: an automatic spot for an ellipse's half-axis must keep the axis end the
    /// command takes from the text's side. For the major half-axis to (20, 0) of an ellipse
    /// centred at the origin, text at (24, 25) keeps that end and text at (-24, 25), across the
    /// centre, would make the command measure to (-20, 0): it is refused. A minor half-axis
    /// keeps its end the same way, and any other dimension is never refused.
    #[test]
    fn an_automatic_spot_keeps_the_half_axis_end_on_its_side() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.ellipse", json!({"center":[0,0],"major":[20,0],"minor_radius":8,"axes":true})).unwrap();
        h.settle();
        let state = crate::open_meshing::session_world(&h.app.session);
        let sk = &state.sketch(h.app.session.active_sketch.unwrap()).unwrap().sketch;
        // The ellipse's own centre and axis ends (the sketch origin is another point at (0, 0)).
        let (e, centre, major) = sk
            .curves
            .iter()
            .enumerate()
            .find_map(|(e, cv)| match cv.kind {
                solidcraft_engine::sketch::CurveKind::Ellipse { c, m, .. } => Some((e, c, m)),
                _ => None,
            })
            .unwrap();
        let (_, minor_axis) = sk.ellipse_axis_lines(e).unwrap();
        let (_, a, b) = minor_axis.unwrap();
        let minor = if sk.point(a).unwrap().y > 0.0 { a } else { b };
        let half = |q| ConstraintKind::Distance { p: centre, q, value: 0.0 };
        assert_eq!(ellipse_half_axis(sk, &half(major)), Some("major"));
        assert!(keeps_half_axis_end(sk, &half(major), Vec2::new(24., 25.)));
        assert!(!keeps_half_axis_end(sk, &half(major), Vec2::new(-24., 25.)));
        assert!(keeps_half_axis_end(sk, &half(minor), Vec2::new(-24., 25.)));
        assert!(!keeps_half_axis_end(sk, &half(minor), Vec2::new(24., -25.)));
        let line = ConstraintKind::Distance { p: major, q: minor, value: 0.0 };
        assert!(keeps_half_axis_end(sk, &line, Vec2::new(-24., -25.)));
        cancel();
    }

    /// On an ellipse already sized, a half-axis is placed as a driven dimension at once on
    /// the click: it is the half-axis the preview showed, near the boundary too.
    #[test]
    fn a_driven_ellipse_half_axis_is_the_one_its_preview_showed() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        let out = h.app.run("sketch.ellipse", json!({"center":[0,0],"major":[20,0],"minor_radius":8})).unwrap();
        let e = out["curves"][0].as_str().unwrap().to_string();
        for ty in ["major", "minor"] {
            h.app.run("sketch.dimension", json!({"entities":[e],"type":ty})).unwrap();
        }
        h.call("ui.view", json!({"view":"top"}));
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        h.step(&json!({"click":{"sketch":[13.383,-5.945]}})).unwrap();
        assert!((previewed_half_axis(&mut h, [3., 16.]) - 20.).abs() < 1e-6);
        assert!((previewed_half_axis(&mut h, [10., 3.6]) - 20.).abs() < 1e-6);
        h.step(&json!({"click":{"sketch":[10,3.6]}})).unwrap();
        h.settle();
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let driven: Vec<_> = sk.constraints.iter().filter(|c| c.driven).map(|c| c.kind.clone()).collect();
        assert!(matches!(driven.as_slice(), [ConstraintKind::Distance { value, .. }] if (value - 20.).abs() < 1e-6), "{driven:?}");
        h.step(&json!({"key":"Escape"})).unwrap();
        cancel();
    }

    /// Two dimensions whose texts were placed on the same spot: the later one steps to the
    /// next row instead of sitting on the first (#44).
    #[test]
    fn dimension_texts_placed_on_each_other_step_clear() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,10],[20,10]],"infer":false})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,0],[20,0]],"infer":false})).unwrap();
        // Both texts are placed at the same sketch point: unnudged, they would coincide.
        h.app.run("sketch.dimension", json!({"entities":["l1"],"text_at":[10,20]})).unwrap();
        h.app.run("sketch.dimension", json!({"entities":["l2"],"text_at":[10,20]})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 90.;
        h.app.cam.target = cad_values::Vec3::new(10., 10., 0.);
        h.settle();
        let rects = crate::dim_view::text_rects();
        assert_eq!(rects.len(), 2, "{rects:?}");
        let want = h.at(&json!({"world":[10., 20., 0.]})).unwrap();
        let first = rects[0].1.center();
        assert!((first.x as f64 - want[0]).abs() < 1.5 && (first.y as f64 - want[1]).abs() < 1.5, "the first text stays where it was clicked");
        assert!(!rects[0].1.expand(-0.5).intersects(rects[1].1.expand(-0.5)), "the second text stepped clear: {:?} {:?}", rects[0].1, rects[1].1);
    }

    /// A sketch open for editing, seen from above: lines, two of them at an angle and two that run
    /// through where the dimensions of the others are drawn, a circle and an arc.
    fn crossed_sketch() -> crate::scenario::Harness {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        for points in [[[0, 0], [40, 0]], [[-5, 6], [30, 9]], [[60, 0], [90, 0]], [[60, 0], [80, 20]], [[70, 2], [88, 14]]] {
            h.app.run("sketch.line", json!({"points":points,"connect":false,"infer":false})).unwrap();
        }
        h.app.run("sketch.circle.center", json!({"center":[20,40],"radius":8})).unwrap();
        h.app.run("sketch.arc.three_point", json!({"start":[-30,0],"end":[-10,0],"through":[-20,9]})).unwrap();
        h.call("ui.view", json!({"view":"top"}));
        h.app.fit_view();
        h.app.session.selection.clear();
        h.settle();
        h
    }

    fn collected(h: &mut crate::scenario::Harness) -> usize {
        let before = CURVES_COLLECTED.with(std::cell::Cell::get);
        h.frame();
        CURVES_COLLECTED.with(std::cell::Cell::get) - before
    }

    /// #46129: an open sketch's curves are collected for its dimensions only: never without one,
    /// and with one once for each view and each state of the sketch, not in every frame.
    #[test]
    fn an_open_sketchs_curves_are_collected_once_and_only_for_a_dimension() {
        let mut h = crossed_sketch();
        let all = crate::open_meshing::session_world(&h.app.session).sketches[0].sketch.curves.len();
        assert!(all >= 7, "{all} curves");
        let before = CURVES_COLLECTED.with(std::cell::Cell::get);
        for _ in 0..3 {
            h.app.cam.yaw += 0.1;
            h.frames(2);
        }
        assert_eq!(CURVES_COLLECTED.with(std::cell::Cell::get), before, "no dimension, nothing collected");

        h.app.run("sketch.dimension", json!({"entities":["l1"],"text_at":[20,14]})).unwrap();
        h.app.run("sketch.dimension", json!({"entities":["l3"],"text_at":[75,-9]})).unwrap();
        assert_eq!(collected(&mut h), all, "once for both dimensions");
        h.settle();
        assert_eq!(drawn().len(), 2);
        assert_eq!(collected(&mut h), 0, "a still view keeps them");
        h.app.cam.yaw += 0.1;
        assert_eq!(collected(&mut h), all, "a turned view");
        assert_eq!(collected(&mut h), 0);
        h.app.run("sketch.line", json!({"points":[[0,20],[40,24]],"connect":false,"infer":false})).unwrap();
        assert_eq!(collected(&mut h), all + 1, "a changed sketch");
        h.app.run("sketch.finish", json!({})).unwrap();
        h.settle();
        assert!(CURVE_LINES.with_borrow(Option::is_none), "nothing is kept of a finished sketch");
        cancel();
    }

    /// The dimensions as the last frame painted them: where they are picked, and every shape
    /// of the 3D view.
    fn painted(h: &crate::scenario::Harness) -> (String, Vec<egui::epaint::ClippedShape>) {
        let picked = DRAWN.with(|d| d.borrow().iter().map(|d| format!("{} {:?} {:?} {:?}\n", d.id, d.text, d.segs, d.marks)).collect());
        let view = h.app.viewport.rect.expect("the view is shown");
        (picked, h.shapes.iter().filter(|s| s.clip_rect == view).cloned().collect())
    }

    /// The next frame, painted with the curves kept from the frames before, is the one painted
    /// with the curves collected again. Returns how many dimensions it has.
    fn same_as_collected_again(h: &mut crate::scenario::Harness, step: &str) -> usize {
        h.settle();
        h.frame();
        let (picked, shapes) = painted(h);
        CURVE_LINES.set(None);
        h.frame();
        let (picked_again, shapes_again) = painted(h);
        assert_eq!(picked, picked_again, "{step}");
        let values = shapes.iter().filter(|s| matches!(s.shape, Shape::Text(_))).count();
        assert!(values >= drawn().len(), "{step}: {values} texts in the view");
        assert_eq!(shapes.len(), shapes_again.len(), "{step}");
        for (shape, again) in shapes.iter().zip(&shapes_again) {
            assert_eq!(shape, again, "{step}");
        }
        drawn().len()
    }

    /// #46129: a dimension's value and lines, with their gaps at the curves, are painted in the
    /// same places as with the curves collected in every frame, after everything that moves them.
    #[test]
    fn dimensions_keep_clear_of_the_curves_where_they_are_now() {
        let mut h = crossed_sketch();
        assert_eq!(same_as_collected_again(&mut h, "no dimension"), 0);
        let length = h.app.run("sketch.dimension", json!({"entities":["l1"],"text_at":[20,14]})).unwrap()["param"].as_str().unwrap().to_owned();
        assert_eq!(same_as_collected_again(&mut h, "first dimension"), 1);
        h.app.run("sketch.dimension", json!({"entities":["l3","l4"],"text_at":[78,8]})).unwrap();
        h.app.run("sketch.dimension", json!({"entities":["c1"],"text_at":[45,52]})).unwrap();
        assert_eq!(same_as_collected_again(&mut h, "length, angle and diameter"), 3);
        h.app.cam.yaw += 0.6;
        h.app.cam.pitch -= 0.5;
        assert_eq!(same_as_collected_again(&mut h, "turned"), 3);
        h.app.cam.distance *= 0.6;
        assert_eq!(same_as_collected_again(&mut h, "zoomed"), 3);
        h.app.cam.target.x += 9.0;
        assert_eq!(same_as_collected_again(&mut h, "panned"), 3);
        h.call("ui.resize", json!({"width":1200,"height":900}));
        assert_eq!(same_as_collected_again(&mut h, "resized"), 3);
        // Only a curve moves, not what the dimensions measure.
        h.app.run("sketch.move", json!({"entities":["l2"],"translate":[3,4]})).unwrap();
        assert_eq!(same_as_collected_again(&mut h, "a crossing line moved"), 3);
        h.app.run("edit.undo", json!({})).unwrap();
        assert_eq!(same_as_collected_again(&mut h, "undone"), 3);
        h.app.run("parameters.change", json!({"name":length,"expression":"25"})).unwrap();
        assert_eq!(same_as_collected_again(&mut h, "value changed"), 3);
        h.app.run("sketch.delete", json!({"entities":["l2"]})).unwrap();
        assert_eq!(same_as_collected_again(&mut h, "a crossing line deleted"), 3);
        // A value being typed draws the sketch as it would leave it.
        h.call("ui.view", json!({"view":"top"}));
        h.app.fit_view();
        h.settle();
        h.step(&json!({"start":"sketch.dimension"})).unwrap();
        h.step(&json!({"click":{"sketch":[85,12]}})).unwrap();
        for typed in ["2", "28"] {
            EDIT.with(|edit| {
                let mut edit = edit.borrow_mut();
                let edit = edit.as_mut().expect("the value is open");
                (edit.expr, edit.typed) = (typed.to_owned(), true);
            });
            same_as_collected_again(&mut h, typed);
            assert!(preview_world(&h.app).is_some(), "{typed} is previewed");
            assert!(CURVE_LINES.with_borrow(|kept| kept.as_ref().is_some_and(|kept| kept.typed)), "{typed}");
        }
        cancel();
    }

    /// Editing a dimension's value moves the geometry it measures; its placed text keeps its
    /// offset from that geometry rather than jumping to the default place (#44).
    #[test]
    fn a_dimension_text_keeps_its_offset_from_the_geometry_when_edited() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane":"XY"})).unwrap();
        h.app.run("sketch.line", json!({"points":[[0,10],[20,10]],"infer":false})).unwrap();
        let param = h.app.run("sketch.dimension", json!({"entities":["l1"],"text_at":[10,25]})).unwrap()["param"].as_str().unwrap().to_string();
        h.call("ui.view", json!({"view":"top"}));
        h.app.cam.distance = 120.;
        h.app.cam.target = cad_values::Vec3::new(10., 12., 0.);
        h.settle();
        h.app.run("parameters.change", json!({"name":param,"expression":"30"})).unwrap();
        h.settle();
        let state = crate::open_meshing::session_world(&h.app.session);
        let solved = state.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        let c = solved.sketch.constraints.iter().find(|c| c.param.as_deref() == Some(param.as_str())).unwrap();
        // The placed offset (15 above the measured line) is kept with the dimension.
        assert_eq!(c.text, Some(Vec2::new(0.0, 15.0)), "{c:?}");
        // And the text draws at that offset from the edited geometry, not at the default place.
        let DimFrame::Linear { p0, p1, dir } = solidcraft_engine::sketch::dim_frame(&solved.sketch, &c.kind).unwrap() else {
            panic!("a length dimension is linear")
        };
        let t = c.text.unwrap();
        let want = h
            .at(&json!({"world":[(p0 + p1).x * 0.5 + dir.x * t.x + dir.perp().x * t.y, (p0 + p1).y * 0.5 + dir.y * t.y + dir.perp().y * t.y, 0.]}))
            .unwrap();
        let shown = crate::dim_view::text_at(&param).unwrap();
        assert!((shown.x as f64 - want[0]).abs() < 1.5 && (shown.y as f64 - want[1]).abs() < 1.5, "the text stayed put relative to the geometry");
    }

    #[test]
    fn inch_labels_convert_all_lengths_preserve_four_digits_and_leave_angles_alone() {
        let length = ConstraintKind::Length { l: 0, value: 25.4 };
        assert_eq!(label(&length, Some("25.4 mm"), false, "in", 2, 1), "1.000 in");
        assert_eq!(label(&length, Some("1 in"), false, "in", 2, 1), "1.000 in");
        assert_eq!(label(&length, Some("1.0000 in"), false, "in", 2, 1), "1.0000 in");
        let radius = ConstraintKind::Radius { c: 0, value: 1.2345 * 25.4 };
        assert_eq!(label(&radius, Some("1.2345 in"), false, "in", 2, 1), "R1.2345 in");
        assert_eq!(label(&radius, Some("width / 2"), true, "in", 2, 1), "(fx: R1.2345 in)");
        // An ellipse's minor half-axis is a length to its axis end: no R.
        let half_axis = DimFrame::HalfAxis { center: Vec2::ZERO, dir: Vec2::Y, len: 8.0 };
        let minor = ConstraintKind::Radius { c: 0, value: 8.0 };
        assert_eq!(frame_label(&half_axis, &minor, None, false, "mm", 2, 1), "8.00 mm");
        assert_eq!(frame_label(&half_axis, &minor, Some("width / 2"), true, "mm", 2, 1), "(fx: 8.00 mm)");
        let diameter = ConstraintKind::Diameter { c: 0, value: 0.001 * 25.4 };
        assert_eq!(label(&diameter, None, false, "in", 2, 1), "⌀0.001 in");
        assert_eq!(crate::prefs::length_number(25.4 * (1.0 + 1e-12), "in", 2), "1.000");
        assert_eq!(crate::prefs::length_number(25.4, "in", 5), "1.00000");
        assert_eq!(crate::prefs::length_number(25.4, "cm", 2), "2.54");
        let angle = ConstraintKind::Angle { a: 0, b: 1, value: std::f64::consts::FRAC_PI_4, flip: false };
        assert_eq!(label(&angle, Some("45 deg"), false, "in", 2, 1), "45.0°");
        // #18231: the label follows the Angle decimals preference.
        assert_eq!(label(&angle, Some("45 deg"), false, "in", 2, 3), "45.000°");
        assert_eq!(label(&angle, Some("45 deg"), false, "in", 2, 0), "45°");
    }

    /// Display labels can omit just the design's length unit. Inputs and the existing
    /// unmodified label helper still retain their unit; angular dimensions keep degrees.
    #[test]
    fn a_count_reads_4x_under_asme_and_4_times_under_iso_and_nothing_for_one() {
        assert_eq!(count_prefix(Some(4), true), "4X ");
        assert_eq!(count_prefix(Some(4), false), "4× ");
        assert_eq!(count_prefix(Some(1), true), "");
        assert_eq!(count_prefix(None, false), "");
    }

    #[test]
    fn canvas_labels_hide_only_the_design_length_unit_when_requested() {
        let length = ConstraintKind::Length { l: 0, value: 25.4 };
        let text = label(&length, Some("25.4 mm"), false, "mm", 2, 1);
        assert_eq!(canvas_label(text.clone(), "mm", false), "25.40 mm");
        assert_eq!(canvas_label(text, "mm", true), "25.40");
        assert_eq!(canvas_label(label(&length, None, true, "in", 2, 1), "in", true), "(1.000)");
        let radius = ConstraintKind::Radius { c: 0, value: 5.0 };
        assert_eq!(canvas_label(label(&radius, Some("width / 2"), true, "mm", 2, 1), "mm", true), "(fx: R5.00)");
        let angle = ConstraintKind::Angle { a: 0, b: 1, value: std::f64::consts::FRAC_PI_4, flip: false };
        assert_eq!(canvas_label(label(&angle, None, false, "mm", 2, 1), "mm", true), "45.0°");
        assert_eq!(canvas_label("1.00 mm".into(), "in", true), "1.00 mm", "different units stay explicit");
    }

    #[test]
    fn labels_show_the_value_or_fx() {
        let k = ConstraintKind::Length { l: 0, value: 25.0 };
        assert_eq!(label(&k, Some("25 mm"), false, "mm", 2, 1), "25.00 mm");
        assert_eq!(label(&k, Some("width * 2"), false, "mm", 2, 1), "fx: 25.00 mm");
        // A value typed with a decimal comma is a plain value too (#1347).
        assert_eq!(label(&ConstraintKind::Length { l: 0, value: 25.5 }, Some("25,5 mm"), false, "mm", 2, 1), "25.50 mm");
        assert_eq!(label(&k, None, true, "mm", 2, 1), "(25.00 mm)");
        assert_eq!(label(&ConstraintKind::Radius { c: 0, value: 5.0 }, Some("5 mm"), false, "mm", 2, 1), "R5.00 mm");
        assert_eq!(label(&ConstraintKind::Diameter { c: 0, value: 10.0 }, Some("10"), false, "mm", 2, 1), "⌀10.00 mm");
        let a = ConstraintKind::Angle { a: 0, b: 1, value: std::f64::consts::FRAC_PI_4, flip: false };
        assert_eq!(label(&a, Some("45 deg"), false, "mm", 2, 1), "45.0°");
        // The angle label follows Angle decimals, as the Preferences sample does (#18231).
        let sixty = ConstraintKind::Angle { a: 0, b: 1, value: std::f64::consts::FRAC_PI_3, flip: false };
        assert_eq!(label(&sixty, None, false, "mm", 2, 0), "60°");
        assert_eq!(label(&sixty, None, false, "mm", 2, 3), "60.000°");
    }

    #[test]
    fn negative_and_zero_distance_dimensions_are_accepted_in_editor() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        h.app.run("sketch.point", json!({"point": [15, 0]})).unwrap();
        h.call("ui.view", json!({"view": "top"}));
        h.step(&json!({"start": "sketch.dimension"})).unwrap();
        h.step(&json!({"click": {"sketch": [0, 0]}})).unwrap();
        h.step(&json!({"click": {"sketch": [15, 0]}})).unwrap();
        assert!(editing(), "{:?}", h.app.status);
        h.step(&json!({"text": "-10"})).unwrap();
        h.frames(2);
        assert_eq!(EDIT.with(|e| e.borrow().as_ref().and_then(|e| e.draft.as_ref()?.error.clone())), None);
        h.step(&json!({"key": "Enter"})).unwrap();
        assert!(!editing(), "{:?}", h.app.status);
        let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
        assert!((sk.points[1].pos.x + 10.0).abs() < 1e-6, "p1 should flip to -10: {:?}", sk.points[1].pos);

        // Zero distance is also allowed for point-to-point / offset dimensions.
        h.app.run("sketch.point", json!({"point": [0, 12]})).unwrap();
        h.step(&json!({"click": {"sketch": [0, 0]}})).unwrap();
        h.step(&json!({"click": {"sketch": [0, 12]}})).unwrap();
        assert!(editing(), "{:?}", h.app.status);
        h.step(&json!({"text": "0"})).unwrap();
        h.frames(2);
        assert_eq!(EDIT.with(|e| e.borrow().as_ref().and_then(|e| e.draft.as_ref()?.error.clone())), None);
        h.step(&json!({"key": "Enter"})).unwrap();
        assert!(!editing(), "{:?}", h.app.status);
        cancel();
    }

    /// Flipping constraints from the dimension warning modal (both inline box and floating window):
    /// - Shows the flip refusal warning and a "Flip constraints" button.
    /// - Clicking "Flip constraints" updates the warning to list the flipped constraints, switches
    ///   the button to "Revert flip", previews the flipped sketch, and does NOT complete input.
    /// - Clicking "Revert flip" clears the flag, restores the unflipped preview and warning,
    ///   switches back to "Flip constraints", and does NOT complete input.
    /// - Re-clicking "Flip constraints" and pressing Enter commits the flipped dimension cleanly.
    /// Build the 2-triangle linkage sketch with 8 of its 9 dimensions set to `FLIPPING[0..8]` so
    /// placing or editing the 9th dimension (`c-f`) to `FLIPPING[8]` flips the top triangle (d-e-f).
    fn setup_linkage_flip(h: &mut crate::scenario::Harness, place_ninth: bool) -> Option<String> {
        const LAYOUT: [[f64; 2]; 6] = [[0.0, 0.0], [40.0, 0.0], [18.0, 30.0], [8.0, 55.0], [52.0, 48.0], [30.0, 80.0]];
        const PAIRS: [(usize, usize); 9] = [(0, 1), (1, 2), (2, 0), (3, 4), (4, 5), (5, 3), (0, 3), (1, 4), (2, 5)];
        const FLIPPING: [f64; 9] = [
            26.483003374917082,
            90.0253808040292,
            84.67215428223084,
            54.580784880976275,
            68.12871394439186,
            30.98508537669166,
            116.94895853350752,
            103.75535113133466,
            32.83103173640168,
        ];
        let ids = ["a", "b", "c", "d", "e", "f"];
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        for (id, at) in ids.iter().zip(LAYOUT) {
            h.app.run("sketch.point", json!({"point": at, "id": id})).unwrap();
        }
        h.app.run("sketch.constraint.horizontal_vertical", json!({"points": ["a", "b"], "mode": "horizontal"})).unwrap();
        let mut prep = serde_json::Map::new();
        for (&(i, j), &val) in PAIRS[..8].iter().zip(&FLIPPING[..8]) {
            let p = h.app.run("sketch.dimension", json!({"entities": [ids[i], ids[j]]})).unwrap()["param"].as_str().unwrap().to_string();
            prep.insert(p, json!(format!("{val} mm")));
        }
        h.app.run("parameters.change", json!({"changes": prep})).unwrap();
        place_ninth.then(|| h.app.run("sketch.dimension", json!({"entities": ["c", "f"]})).unwrap()["param"].as_str().unwrap().to_string())
    }

    /// Whether `sk` has flipped any constraint orientation relative to the unflipped baseline `before`,
    /// delegated to the sketch solver's own orientation check (no geometric math in the UI crate).
    fn sketch_flipped(sk: &solidcraft_engine::sketch::Sketch, before: &solidcraft_engine::sketch::Sketch) -> bool {
        let mut probe = before.clone();
        for p in &mut probe.points {
            if let Some(i) = sk.resolve_point(&p.id) {
                p.pos = sk.points[i].pos;
            }
        }
        !solidcraft_engine::sketch::flips_from_stored(&probe, before).is_empty()
    }

    #[test]
    fn flip_constraints_button_toggles_preview_without_completing_input() {
        const FLIP_CF: &str = "32.83103173640168";
        for use_window in [false, true] {
            cancel();
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.dimension_input = if use_window { crate::prefs::DimensionInput::Window } else { crate::prefs::DimensionInput::View };
            setup_linkage_flip(&mut h, false);
            let before = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().clone();
            assert!(!sketch_flipped(&before, &before), "top triangle starts unflipped");
            h.call("ui.view", json!({"view": "top"}));

            // Place the 9th aligned dimension between c and f with FLIP_CF (flips top triangle d-e-f).
            begin_dimension(&mut h.app, vec!["c".into(), "f".into()], Vec2::new(15.0, 50.0), DimensionOrientation::Aligned).unwrap();
            h.frames(2);
            assert!(editing(), "use_window={use_window}: {:?}", h.app.status);
            h.step(&json!({"text": FLIP_CF})).unwrap();
            h.frames(3);

            // Refusal warning and Flip constraints button are shown; not yet allowed.
            let offer = EDIT.with(|e| e.borrow().as_ref().and_then(|e| e.flip.clone()));
            let offer = offer.expect("flip refusal must populate FlipOffer");
            assert!(!offer.allowed, "starts unflipped");
            assert!(!offer.constraints.is_empty(), "names flipped constraints");
            assert!(crate::scenario::rect_of("dim:flip_constraints").is_some(), "Flip constraints button must be published");

            // Clicking "Flip constraints" previews the flip, updates warning text, and keeps editor open.
            h.step(&json!({"click": {"handle": "dim:flip_constraints"}})).unwrap();
            h.frames(2);
            assert!(editing(), "clicking Flip constraints must NOT complete dimension input (use_window={use_window})");
            let flipped_offer = EDIT.with(|e| e.borrow().as_ref().and_then(|e| e.flip.clone())).expect("offer stays visible");
            assert!(flipped_offer.allowed, "flag is set after clicking Flip constraints");
            assert!(flip_warning_text(&flipped_offer).contains(&flipped_offer.constraints));
            let preview_flipped = EDIT
                .with(|e| {
                    let e = e.borrow();
                    let d = e.as_ref()?.draft.as_ref()?;
                    Some(sketch_flipped(&d.preview.sketch(d.sketch)?.sketch, &before))
                })
                .expect("flipped draft preview");
            assert!(preview_flipped, "preview should show flipped top triangle");

            // Clicking "Revert flip" clears the flag, reverts preview, and keeps editor open.
            h.step(&json!({"click": {"handle": "dim:flip_constraints"}})).unwrap();
            h.frames(2);
            assert!(editing(), "clicking Revert flip must NOT complete dimension input (use_window={use_window})");
            let reverted = EDIT.with(|e| e.borrow().as_ref().and_then(|e| e.flip.clone())).expect("offer stays visible after revert");
            assert!(!reverted.allowed, "Revert flip must clear the flag");
            let reverted_flipped = EDIT
                .with(|e| {
                    let e = e.borrow();
                    let d = e.as_ref()?.draft.as_ref()?;
                    Some(sketch_flipped(&d.preview.sketch(d.sketch)?.sketch, &before))
                })
                .expect("reverted draft preview");
            assert!(!reverted_flipped, "reverted preview should restore unflipped top triangle");

            // Pressing Enter while reverted is still refused and keeps the editor open.
            h.step(&json!({"key": "Enter"})).unwrap();
            h.frames(2);
            assert!(editing(), "Enter while reverted must still refuse the flip");

            // Re-selecting "Flip constraints" and pressing Enter commits the flipped dimension.
            h.step(&json!({"click": {"handle": "dim:flip_constraints"}})).unwrap();
            h.frames(2);
            assert!(editing(), "re-clicking Flip constraints must NOT complete input");
            h.step(&json!({"key": "Enter"})).unwrap();
            h.settle();
            assert!(!editing(), "Enter after Flip constraints must complete input: {:?}", h.app.status);
            let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
            assert!(sketch_flipped(sk, &before), "committed top triangle should be flipped");
            cancel();
        }
    }

    /// Editing an existing dimension that flips constraints (both inline box and floating window):
    /// toggling "Flip constraints" / "Revert flip" never completes input, and confirming after
    /// opting in adopts the flipped sketch cleanly.
    #[test]
    fn existing_dimension_flip_constraints_button_toggles_without_completing_input() {
        const FLIP_CF: &str = "32.83103173640168";
        for use_window in [false, true] {
            cancel();
            let mut h = crate::scenario::Harness::new();
            h.app.preferences.dimension_input = if use_window { crate::prefs::DimensionInput::Window } else { crate::prefs::DimensionInput::View };
            let param = setup_linkage_flip(&mut h, true).unwrap();
            let before = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap().clone();
            h.call("ui.view", json!({"view": "top"}));

            // Open the existing c-f dimension for editing and type FLIP_CF (flips top triangle d-e-f).
            edit_param(&h.app, &param);
            h.frames(2);
            assert!(editing(), "use_window={use_window}");
            h.step(&json!({"text": FLIP_CF})).unwrap();
            h.frames(3);
            if !use_window {
                // Inline existing dimension refuses on Enter and re-opens with the Flip constraints button.
                h.step(&json!({"key": "Enter"})).unwrap();
                h.frames(3);
                assert!(editing(), "inline flip refusal must keep editor open");
            }

            let offer = EDIT.with(|e| e.borrow().as_ref().and_then(|e| e.flip.clone())).expect("flip offer must appear");
            assert!(!offer.allowed);
            assert!(crate::scenario::rect_of("dim:flip_constraints").is_some(), "Flip constraints button must be shown");

            // Click "Flip constraints" -> allowed, warning names flipped constraints, editor stays open.
            h.step(&json!({"click": {"handle": "dim:flip_constraints"}})).unwrap();
            h.frames(2);
            assert!(editing(), "Flip constraints must not complete edit (use_window={use_window})");
            let flipped = EDIT.with(|e| e.borrow().as_ref().and_then(|e| e.flip.clone())).unwrap();
            assert!(flipped.allowed);
            assert!(flip_warning_text(&flipped).contains(&flipped.constraints));

            // Click "Revert flip" -> cleared, editor stays open.
            h.step(&json!({"click": {"handle": "dim:flip_constraints"}})).unwrap();
            h.frames(2);
            assert!(editing(), "Revert flip must not complete edit (use_window={use_window})");
            assert!(!EDIT.with(|e| e.borrow().as_ref().and_then(|e| e.flip.clone())).unwrap().allowed);

            // Re-select "Flip constraints" and press Enter -> commits cleanly.
            h.step(&json!({"click": {"handle": "dim:flip_constraints"}})).unwrap();
            h.frames(2);
            assert!(editing());
            h.step(&json!({"key": "Enter"})).unwrap();
            h.settle();
            assert!(!editing(), "Enter after Flip constraints must commit: {:?}", h.app.status);
            let sk = h.app.session.doc.sketch(h.app.session.active_sketch.unwrap()).unwrap();
            assert!(sketch_flipped(sk, &before), "committed top triangle should be flipped");
            cancel();
        }
    }

    #[test]
    fn a_value_edit_that_turns_a_corner_shows_sketch_notes_in_status_line() {
        cancel();
        let mut h = crate::scenario::Harness::new();
        h.app.run("parameters.add", json!({"name": "D", "expression": "20 mm"})).unwrap();
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Profile"})).unwrap();
        h.app.run("sketch.line", json!({"points": [[0, 0], [40, 0], [40, 30], [20, 30], [20, 10], [0, 10]], "closed": true, "infer": true})).unwrap();
        for (line, value) in [("l1", "40 mm"), ("l2", "30 mm"), ("l3", "20 mm"), ("l4", "D")] {
            h.app.run("sketch.dimension", json!({"entities": [line], "value": value})).unwrap();
        }
        h.app.run("sketch.finish", json!({})).unwrap();
        h.app.run("solid.extrude", json!({"distance": 10, "name": "Block"})).unwrap();

        h.app.status = None;
        h.app.run("parameters.change", json!({"name": "D", "expression": "35 mm"})).unwrap();
        let status = h.app.status.clone().expect("turned-corner note should show on status line");
        assert!(!status.2, "{status:?}");
        assert!(
            status.0.contains("`Profile`") && status.0.contains("turned 2 corner(s)") && status.0.contains("check that this is intended"),
            "{status:?}"
        );

        h.app.status = None;
        h.app.run("parameters.change", json!({"name": "D", "expression": "40 mm"})).unwrap();
        assert!(h.app.status.is_none(), "no corner turned on 35 -> 40: {:?}", h.app.status);

        // Editing a sketch's own dimension in the viewport keeps the note on the status line
        // rather than replacing it with "Dimension applied".
        let mut h = crate::scenario::Harness::new();
        let (r, l, c) = (12.5, 100.0, 0.5);
        h.app.run("sketch.create", json!({"plane": "XY", "name": "Profile"})).unwrap();
        let drawn = h.app.run("sketch.line", json!({"points": [[0, 0], [0, r], [l, r], [l + c, r - c], [l + c, 0]], "closed": true})).unwrap();
        let lines: Vec<String> =
            drawn["created"]["curves"].as_array().into_iter().flatten().filter_map(|id| id.as_str().map(str::to_string)).collect();
        h.app.run("sketch.constraint.coincident", json!({"a": format!("{}.start", lines[0]), "b": "origin"})).unwrap();
        for (line, mode) in [(0, "vertical"), (1, "horizontal"), (3, "vertical"), (4, "horizontal")] {
            h.app.run("sketch.constraint.horizontal_vertical", json!({"line": lines[line].as_str(), "mode": mode})).unwrap();
        }
        h.app.run("sketch.dimension", json!({"entities": [lines[0].as_str()], "value": r})).unwrap();
        h.app.run("sketch.dimension", json!({"entities": [lines[1].as_str()], "value": l})).unwrap();
        h.app.run("sketch.dimension", json!({"entities": [lines[2].as_str()], "value": c * 2f64.sqrt()})).unwrap();
        let face =
            h.app.run("sketch.dimension", json!({"entities": [lines[3].as_str()], "value": r - c})).unwrap()["param"].as_str().unwrap().to_string();
        h.call("ui.view", json!({"view": "top"}));
        h.app.cam.distance = 200.;
        h.app.cam.target = cad_values::Vec3::new(50., 6., 0.);
        h.settle();

        h.app.status = None;
        edit_param(&h.app, &face);
        h.settle();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": "13"})).unwrap();
        h.step(&json!({"key": "Enter"})).unwrap();
        let status = h.app.status.clone().expect("dimension edit turned-corner note on status line");
        assert!(!status.2, "{status:?}");
        assert!(
            status.0.contains("`Profile`")
                && status.0.contains(&format!("`{face}`"))
                && status.0.contains("turned")
                && status.0.contains("check that this is intended"),
            "{status:?}"
        );
        cancel();
    }
}
