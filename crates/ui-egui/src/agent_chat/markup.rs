//! Marks drawn over the 3D view: a pen, lines, arrows, rectangles, ellipses and words, to point at
//! what is meant. In-View Annotation (`view.annotate`, Annotate tab) copies the picture or puts it on
//! the Assistant's next message; Draw on view beside the message (`ui.assistant_markup`, #16585) opens
//! the same tool. `view_annotate` has the still picture, the panel and where the result goes.
//!
//! The marks belong to the screen, not to the design: nothing enters the timeline or the file, and
//! they are gone with Cancel. While they are drawn the pointer draws and does not move the camera.
//! They are kept as fractions of the picture, so the window's size does not matter.

use std::sync::Arc;

use cad_geom::det::DetMath;
use egui::{Color32, Galley, Pos2, Rect, Sense, Shape as Drawn, Stroke, Vec2, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::schema::edit::{MAX_MARK_TEXT, MAX_MARK_WIDTH, MAX_MARKS, MarkKind, MarkupMark, MarkupResult};
use solidcraft_theme::Tokens;

use super::attach;
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};
use crate::view_annotate::{Frame, To};

pub(crate) const COMMAND: &str = "ui.assistant_markup";

/// Width of a mark's line, and of the edge that keeps it readable on any colour, in points.
const WIDTH: f64 = 3.0;
const EDGE: f32 = 1.5;
/// The pointer moves at least this far between two points of a pen line.
const SPACING: f32 = 2.0;
/// The eraser takes a mark this far beyond its line.
const REACH: f32 = 5.0;
/// Points of one pen line; a longer one stops there.
const MAX_POINTS: usize = solidcraft_engine::schema::edit::MAX_MARK_POINTS;
/// How many pixels near their lines a program's marks may go over, in all: about a second's work, at
/// 5 to 7 ns for each.
const MAX_WORK: f64 = 1.5e8;
/// A pixel of a mark's box that is only looked at, as a share of one near its line.
const LOOK: f64 = 0.125;
/// How many steps Undo goes back.
const MAX_UNDO: usize = 200;

/// The tools: what each draws (the eraser nothing), its key, its label and its icon.
const TOOLS: [(Option<MarkKind>, &str, &str, &str); 7] = [
    (Some(MarkKind::Pen), "annotate:pen", "ui.markup.pen", "edit"),
    (Some(MarkKind::Line), "annotate:line", "ui.markup.line", "line"),
    (Some(MarkKind::Arrow), "annotate:arrow", "ui.markup.arrow", "drawing_leader"),
    (Some(MarkKind::Text), "annotate:text", "ui.markup.text", "text"),
    (Some(MarkKind::Rectangle), "annotate:rectangle", "ui.markup.rectangle", "rect"),
    (Some(MarkKind::Ellipse), "annotate:ellipse", "ui.markup.ellipse", "ellipse"),
    (None, "annotate:eraser", "ui.markup.eraser", "eraser"),
];

/// What the next mark is drawn with; the window keeps it from one picture to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Style {
    /// Place in [`TOOLS`].
    tool: usize,
    color: [u8; 3],
    width: f64,
}

impl Default for Style {
    fn default() -> Self {
        Self { tool: 0, color: crate::brush_3d::INK_RED, width: WIDTH }
    }
}

impl Style {
    fn draws(&self) -> Option<MarkKind> {
        TOOLS.get(self.tool).and_then(|(kind, ..)| *kind)
    }

    fn mark(&self, kind: MarkKind, points: Vec<[f64; 2]>) -> MarkupMark {
        let [r, g, b] = self.color;
        MarkupMark { color: Some(format!("#{r:02x}{g:02x}{b:02x}")), width: Some(self.width), ..MarkupMark::new(kind, points) }
    }
}

type Marks = Vec<Arc<MarkupMark>>;

/// The open tool: the picture it draws on, what it draws next, and the marks so far.
#[derive(Clone, Debug, Default)]
pub struct Markup {
    pub(crate) frame: Frame,
    pub(crate) style: Style,
    /// Where its first button puts the picture: the tool it was started as.
    pub(crate) to: To,
    /// The Assistant's button: none while the Assistant is off, else whether it takes a picture.
    pub(crate) assistant: Option<Result<(), &'static str>>,
    /// The button that was pressed.
    pub(crate) send: Option<To>,
    marks: Marks,
    /// The marks before each change, for Undo, and those taken back, for Redo.
    undo: Vec<Marks>,
    redo: Vec<Marks>,
    /// The mark under the pointer until the button comes up.
    drawing: Option<MarkupMark>,
    /// The words being typed in place.
    typing: Option<MarkupMark>,
    /// The eraser took a mark since the button went down.
    erasing: bool,
}

impl Markup {
    pub(crate) fn new(to: To, style: Style) -> Self {
        Self { to, style, frame: Frame::Wanted, ..Self::default() }
    }

    /// `other`: the button for the place the first button doesn't send to.
    pub(crate) fn fields(&mut self, host: &mut impl crate::dialogs::tool_body::ToolBody, other: bool) {
        use crate::tool_form::{Accessory, Control, Field, Swatch};
        let tr = solidcraft_ui_text::tr_by_id;
        let items = TOOLS.iter().map(|(_, key, label, icon)| crate::tool_form::PaletteItem {
            key,
            label: tr(label),
            icon,
            group: "",
            badge: None,
            featured: true,
        });
        let (mut open, mut tool) = (false, None);
        let current = TOOLS.get(self.style.tool).map_or("", |(_, key, ..)| *key);
        let swatches = crate::brush_3d::INK_SWATCHES
            .iter()
            .map(|(key, [r, g, b])| Swatch {
                key: (*key).into(),
                rgba: [*r, *g, *b, 255],
                tip: tr(key).into(),
                enabled: true,
                selected: [*r, *g, *b] == self.style.color,
                target: Some(format!("annotate:{key}")),
            })
            .collect();
        let (mut color, mut dragged, mut width_changed) = (None, None, false);
        let (mut undo, mut redo, mut clear) = (false, false, false);
        let steps = vec![
            ("annotate:undo", tr!("ui.undo"), self.can_step(true), &mut undo),
            ("annotate:redo", tr!("ui.redo"), self.can_step(false), &mut redo),
            ("annotate:clear", tr!("ui.clear"), !self.marks.is_empty(), &mut clear),
        ];
        host.show([
            Field::accessory("tools", Accessory::Palette { items: items.collect(), current, more: "", hint: "", open: &mut open, chosen: &mut tool }),
            Field::accessory("mark_colour", Accessory::Swatches { items: swatches, chosen: &mut color, dragged: &mut dragged }),
            Field::control(
                "mark_width",
                Control::Slider {
                    label: "ui.width",
                    value: &mut self.style.width,
                    range: 1.0..=24.0,
                    logarithmic: false,
                    format: |width| format!("{width:.0} px"),
                    changed: &mut width_changed,
                },
            ),
            Field::control("mark_steps", Control::Actions { buttons: steps }),
            Field::hint("hint", tr!("ui.annotate.hint")),
        ]);
        if width_changed {
            self.style.width = self.style.width.round().clamp(1.0, 24.0);
        }
        if let Some(n) = tool.and_then(|key| TOOLS.iter().position(|(_, k, ..)| *k == key)) {
            self.finish_text();
            self.style.tool = n;
        }
        if let Some((_, swatch)) = crate::brush_3d::INK_SWATCHES.iter().find(|(key, _)| color.as_deref() == Some(*key)) {
            self.style.color = *swatch;
        }
        if undo || redo {
            self.step(undo);
        }
        if clear {
            self.change(Marks::new());
        }
        let to = self.to.other();
        if let Some(enabled) = self.offers(to).filter(|_| other) {
            let mut pressed = false;
            host.show([Field::action("mark_send", to.label(), enabled, &mut pressed)]);
            if pressed {
                self.send = Some(to);
            }
        }
    }

    /// Whether the picture can go `to` a place now; none: the button for it isn't shown.
    pub(crate) fn offers(&self, to: To) -> Option<bool> {
        let takes = if to == To::Assistant { self.assistant?.is_ok() } else { true };
        Some(takes && self.ready())
    }

    /// The marks and what follows from now on. What they were is one step back.
    fn change(&mut self, marks: Marks) {
        let before = std::mem::replace(&mut self.marks, marks);
        if self.undo.len() >= MAX_UNDO {
            self.undo.remove(0);
        }
        self.undo.push(before);
        self.redo.clear();
    }

    /// Whether [`Self::step`] has a change to take back, or to make again.
    pub(crate) fn can_step(&self, back: bool) -> bool {
        !if back { &self.undo } else { &self.redo }.is_empty()
    }

    /// Take back the last change, or make the last one taken back again.
    pub(crate) fn step(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if let Some(marks) = from.pop() {
            to.push(std::mem::replace(&mut self.marks, marks));
        }
    }

    /// There is a picture to draw on and to send. One without marks is a picture of the view.
    pub(crate) fn ready(&self) -> bool {
        self.frame.ready()
    }

    pub(crate) fn marks(&self) -> &[Arc<MarkupMark>] {
        &self.marks
    }

    fn add(&mut self, mark: MarkupMark) {
        if self.marks.len() < MAX_MARKS {
            let marks = self.marks.iter().cloned().chain([Arc::new(mark)]).collect();
            self.change(marks);
        }
    }

    /// The words typed so far become a mark, if there are any.
    pub(crate) fn finish_text(&mut self) {
        let Some(mut mark) = self.typing.take() else { return };
        let text: String = mark.text.as_deref().unwrap_or_default().trim().chars().take(MAX_MARK_TEXT).collect();
        if !text.is_empty() {
            mark.text = Some(text);
            self.add(mark);
        }
    }

    /// Esc: the words being typed go first; false when there are none, and the tool closes.
    pub(crate) fn drop_text(&mut self) -> bool {
        self.typing.take().is_some()
    }
}

/// How the command's inputs are given in the tool, for the registry of tools.
fn registration_of(command: &'static str, boundary: &str) -> Result<solidcraft_ui_intent::form::registration::Registration, String> {
    use solidcraft_ui_intent::NodeId;
    use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};
    let id = |text: &str| NodeId::new(text).map_err(|e| e.to_string());
    let options = TOOLS.map(|(_, _, label, _)| label);
    let mut tool = 0;
    let fields = [crate::tool_form::Field::choice("tools", "ui.markup.shape", &mut tool, &options)];
    let drawn = "where the pointer draws in the view";
    let inputs = [
        Input { parameter: Some("marks[].kind"), route: Route::Panel(id(&format!("{boundary}/tools"))?) },
        Input { parameter: Some("marks[].points[][]"), route: Route::System { reason: drawn } },
        Input { parameter: Some("marks[].color"), route: Route::System { reason: "the swatch chosen in the panel" } },
        Input { parameter: Some("marks[].width"), route: Route::System { reason: "the width set in the panel" } },
        Input { parameter: Some("marks[].text"), route: Route::System { reason: "typed in the view where the text stands" } },
    ];
    let mode = Mode::bind(id("draw")?, &id(boundary)?, &fields, &inputs, None)?;
    Ok(Registration::Interactive { command, boundary: id(boundary)?, modes: vec![mode], inventory: None })
}

pub(crate) fn registration() -> Result<solidcraft_ui_intent::form::registration::Registration, String> {
    registration_of(COMMAND, "assistant_markup")
}

pub(crate) fn annotate_registration() -> Result<solidcraft_ui_intent::form::registration::Registration, String> {
    registration_of(crate::view_annotate::COMMAND, "view_annotate")
}

/// The open tool.
pub(crate) fn open(app: &SolveApp) -> Option<&Markup> {
    match crate::view_annotate::window(app).map(|d| &d.kind) {
        Some(Kind::Markup(markup)) => Some(markup),
        _ => None,
    }
}

pub(crate) fn open_mut(app: &mut SolveApp) -> Option<&mut Markup> {
    match crate::view_annotate::window_mut(app).map(|d| &mut d.kind) {
        Some(Kind::Markup(markup)) => Some(markup),
        _ => None,
    }
}

/// The marks are being drawn: the view leaves the pointer to them.
pub(crate) fn drawing(app: &SolveApp) -> bool {
    open(app).is_some()
}

pub(crate) fn dialog(to: To, style: Style) -> Dialog {
    Dialog::new(Kind::Markup(Markup::new(to, style)), Vec::new())
}

/// `ui.assistant_markup` called by a program: the same picture, with the marks as they are given and
/// no tool opened.
pub(crate) fn run(app: &mut SolveApp, params: &Value) -> Result<Value, String> {
    // The engine's own check of the parameters, so both say the same.
    let given = solidcraft_engine::schema::edit::markup_params(params).map_err(|e| format!("{COMMAND}: {e}"))?;
    if !super::shown(app) {
        return Err(tr!("ui.markup.off").to_string());
    }
    let (width, height, rgba) = picture(app, &given.marks)?;
    let picture = super::attach_picture_of(app, "marked view", width as usize, height as usize, &rgba)?;
    Ok(json!(MarkupResult { picture, marks: given.marks.len() }))
}

/// The whole view as it is now with a program's marks on it: its size and its pixels.
pub(crate) fn picture(app: &SolveApp, marks: &[MarkupMark]) -> Result<(u32, u32, Vec<u8>), String> {
    let view = app.viewport.rect.filter(|r| r.is_positive() && r.is_finite() && super::model_changes_view_visible(app));
    let view = view.ok_or_else(|| tr!("ui.markup.needs_view").to_string())?;
    let (width, height, scale) = picture_size(view, app.viewport.pixels_per_point());
    // Before anything is drawn: a call can ask for more than the window's thread should do.
    let work: f64 = marks.iter().map(|mark| work(mark, vec2(width as f32, height as f32), scale)).sum();
    if work > MAX_WORK {
        return Err("marks: too much to draw on one picture; give fewer marks, or shorter and thinner ones".into());
    }
    let mut rgba = crate::control::view_rgba_from(app, &crate::viewport::drawn_camera(app), width, height)?;
    // The window's letters live in its frame; a call comes between frames and sets up its own.
    let ctx = egui::Context::default();
    if marks.iter().any(|mark| mark.kind == MarkKind::Text) {
        crate::fonts::setup_fonts_for(&ctx, solidcraft_ui_text::effective_language(&app.preferences.language), &app.preferences.ui_font);
    }
    let marks: Marks = marks.iter().cloned().map(Arc::new).collect();
    paint(&mut rgba, width, height, scale, &marks, &ctx);
    Ok((width, height, rgba))
}

/// None while the Assistant is off, else whether its next message takes a picture, or the locale key
/// of why not.
pub(crate) fn assistant(app: &SolveApp) -> Option<Result<(), &'static str>> {
    let ready = matches!(app.agent_chat.state(), super::State::Ready | super::State::Busy);
    let why = if ready { "ui.agent_chat_no_images" } else { "ui.annotate.not_connected" };
    super::shown(app).then_some(app.agent_chat.images.then_some(()).ok_or(why))
}

#[cfg(test)]
pub(crate) fn files(app: &SolveApp) -> usize {
    app.agent_chat.files()
}

#[cfg(test)]
pub(crate) fn takes_pictures(app: &mut SolveApp, takes: bool) {
    app.agent_chat.images = takes;
}

/// The view shows the model, not a drawing, a render or the start page.
pub(crate) fn view_shown(app: &SolveApp) -> bool {
    super::model_changes_view_visible(app)
}

/// Put a marked picture on the next message, and show the message.
pub(crate) fn attach_to_message(app: &mut SolveApp, width: usize, height: usize, rgba: &[u8]) -> Result<(), String> {
    super::attach_picture_of(app, "marked view", width, height, rgba)?;
    super::reveal(app);
    Ok(())
}

/// The picture's size, as the view is on the screen but no larger than the agents get, and how
/// many of its pixels a point of the window is.
pub(crate) fn picture_size(view: Rect, pixels_per_point: f32) -> (u32, u32, f32) {
    let longest = view.width().max(view.height()).max(1.0);
    let scale = pixels_per_point.max(0.1).min(attach::MAX_SIDE as f32 / longest);
    let side = |length: f32| (length * scale).round().clamp(1.0, attach::MAX_SIDE as f32) as u32;
    (side(view.width()), side(view.height()), scale)
}

/// The lines of a mark in `view`, each a run of points; `scale` is how many of its units a point
/// of the window is.
fn lines(mark: &MarkupMark, view: Rect, scale: f32) -> Vec<Vec<Pos2>> {
    let at = |[u, v]: [f64; 2]| view.lerp_inside(vec2(u as f32, v as f32));
    let points: Vec<Pos2> = mark.points.iter().copied().map(at).collect();
    let (Some(&from), Some(&to)) = (points.first(), points.last()) else { return Vec::new() };
    let frame = Rect::from_two_pos(from, to);
    match mark.kind {
        MarkKind::Pen | MarkKind::Line => vec![points],
        MarkKind::Text => Vec::new(),
        MarkKind::Arrow => {
            let plain = |p: Pos2| cad_values::Vec2::new(f64::from(p.x), f64::from(p.y));
            let width = f64::from(line_width(mark) * scale).max(1.5);
            let sides = cad_geom::label_place::arrowhead_sides(plain(to), plain(from), 6.0 * width, 3.0 * width);
            let sides = sides.map(|side| side.map(|p| pos2(p.x as f32, p.y as f32)).to_vec());
            std::iter::once(points).chain(sides).collect()
        }
        MarkKind::Rectangle => vec![vec![frame.left_top(), frame.right_top(), frame.right_bottom(), frame.left_bottom(), frame.left_top()]],
        MarkKind::Ellipse => vec![ellipse(frame)],
    }
}

/// The ellipse that fills `frame`, as four curves.
fn ellipse(frame: Rect) -> Vec<Pos2> {
    /// How far a quarter circle's control points lie from its ends, for a radius of 1.
    const K: f32 = 0.552_284_8;
    let at = |u: f32, v: f32| frame.lerp_inside(vec2(0.5 + 0.5 * u, 0.5 + 0.5 * v));
    let quarters = [
        [at(1.0, 0.0), at(1.0, K), at(K, 1.0), at(0.0, 1.0)],
        [at(0.0, 1.0), at(-K, 1.0), at(-1.0, K), at(-1.0, 0.0)],
        [at(-1.0, 0.0), at(-1.0, -K), at(-K, -1.0), at(0.0, -1.0)],
        [at(0.0, -1.0), at(K, -1.0), at(1.0, -K), at(1.0, 0.0)],
    ];
    let curve = |points| egui::epaint::CubicBezierShape::from_points_stroke(points, false, Color32::TRANSPARENT, Stroke::NONE);
    quarters.into_iter().map(curve).flat_map(|quarter| (0..=16).map(move |n| quarter.sample(n as f32 / 16.0))).collect()
}

/// The width of a mark's line, in points.
fn line_width(mark: &MarkupMark) -> f32 {
    mark.width.unwrap_or(WIDTH).clamp(0.1, MAX_MARK_WIDTH) as f32
}

/// The size of a text's letters, in points: they grow with the width as a line does.
fn text_size(mark: &MarkupMark) -> f32 {
    (10.0 + 3.0 * line_width(mark)).min(96.0)
}

/// A mark's own colour, and that of the edge around it: light, or dark around a light mark.
fn inks(mark: &MarkupMark) -> [Color32; 2] {
    let ink = mark.rgb().map_or(Tokens::view().error, |[r, g, b]| Color32::from_rgb(r, g, b));
    let light = 0.299 * f32::from(ink.r()) + 0.587 * f32::from(ink.g()) + 0.114 * f32::from(ink.b()) > 180.0;
    [if light { Color32::BLACK } else { Color32::WHITE }, ink]
}

/// A text's letters at `size` points of `ctx`, and where they start in `view`.
fn words(ctx: &egui::Context, mark: &MarkupMark, view: Rect, size: f32) -> Option<(Pos2, Arc<Galley>)> {
    let (text, [u, v]) = (mark.text.as_ref()?, *mark.points.first()?);
    let font = crate::ui_kit::type_face::semibold(size);
    let galley = ctx.fonts_mut(|fonts| fonts.layout_no_wrap(text.clone(), font, Color32::WHITE));
    Some((view.lerp_inside(vec2(u as f32, v as f32)), galley))
}

/// The places of a text's edge around its letters.
fn around(edge: f32) -> [Vec2; 8] {
    let d = edge * std::f32::consts::FRAC_1_SQRT_2;
    [(edge, 0.0), (d, d), (0.0, edge), (-d, d), (-edge, 0.0), (-d, -d), (0.0, -edge), (d, -d)].map(|(x, y)| vec2(x, y))
}

/// A line cut into equal pieces a few times as long as `near`, so that their boxes hold little
/// besides the line: how many, and the way from one to the next.
fn pieces(a: Pos2, b: Pos2, near: f32) -> (usize, Vec2) {
    let count = ((b - a).length() / (4.0 * near)).ceil().max(1.0);
    (count as usize, (b - a) / count)
}

/// How much of each pixel in a part of a picture a mark covers.
struct Cover {
    /// Left, top, right and bottom, in pixels.
    part: [usize; 4],
    share: Vec<u8>,
}

impl Cover {
    fn new(part: Rect, picture: Rect) -> Option<Self> {
        let part = part.intersect(picture);
        if !part.is_positive() {
            return None;
        }
        let part = [part.left().floor(), part.top().floor(), part.right().ceil(), part.bottom().ceil()].map(|side| side as usize);
        let [left, top, right, bottom] = part;
        Some(Self { part, share: vec![0; (right - left).saturating_mul(bottom - top)] })
    }

    fn raise(&mut self, x: usize, y: usize, cover: u8) {
        let [left, top, right, bottom] = self.part;
        if (left..right).contains(&x)
            && (top..bottom).contains(&y)
            && let Some(c) = self.share.get_mut((y - top) * (right - left) + x - left)
        {
            *c = cover.max(*c);
        }
    }

    /// A line from `a` to `b` with round ends, `half` its width.
    fn line(&mut self, a: Pos2, b: Pos2, half: f32) {
        let [left, top, right, bottom] = self.part;
        let (count, step) = pieces(a, b, half + 1.0);
        // Only the pixels near one of its pieces.
        for start in (0..count).map(|n| a + step * n as f32) {
            let reach = Rect::from_two_pos(start, start + step).expand(half + 1.0);
            for y in (reach.top().max(0.0) as usize).max(top)..(reach.bottom().ceil().max(0.0) as usize).min(bottom) {
                for x in (reach.left().max(0.0) as usize).max(left)..(reach.right().ceil().max(0.0) as usize).min(right) {
                    let away = crate::canvas::to_segment(pos2(x as f32 + 0.5, y as f32 + 0.5), a, b);
                    self.raise(x, y, ((half + 0.5 - away).clamp(0.0, 1.0) * 255.0) as u8);
                }
            }
        }
    }

    fn blend(&self, rgba: &mut [u8], width: usize, ink: Color32) {
        let [left, top, right, _] = self.part;
        for (n, cover) in self.share.iter().enumerate().filter(|(_, cover)| **cover > 0) {
            let at = (top + n / (right - left)) * width + left + n % (right - left);
            let Some(pixel) = rgba.get_mut(at * 4..at * 4 + 4) else { continue };
            let share = f32::from(*cover) / 255.0;
            for (channel, ink) in pixel.iter_mut().zip([ink.r(), ink.g(), ink.b(), 255]) {
                *channel = egui::lerp(f32::from(*channel)..=f32::from(ink), share).round() as u8;
            }
        }
    }
}

/// How many pixels [`paint`] goes over for a mark on a picture of `size`, at most, in [`MAX_WORK`]'s
/// measure.
fn work(mark: &MarkupMark, size: Vec2, scale: f32) -> f64 {
    let picture = Rect::from_min_size(Pos2::ZERO, size);
    if mark.kind == MarkKind::Text {
        // Its letters, and eight times around them for the edge.
        let letters = mark.text.as_ref().map_or(0, |text| text.chars().count()) as f64;
        return 2.0 * LOOK * f64::from(picture.area()) + 9.0 * letters * f64::from(text_size(mark) * scale).det_powi(2);
    }
    let near = (line_width(mark) * 0.5 + EDGE) * scale + 1.0;
    let lines = lines(mark, picture, scale);
    let part = Rect::from_points(&lines.concat()).expand(near).intersect(picture);
    let looks = LOOK * f64::from(part.width().max(0.0) * part.height().max(0.0));
    let boxes = |pair: &[Pos2]| match pair {
        [a, b] => {
            let (count, step) = pieces(*a, *b, near);
            count as f64 * f64::from(Rect::from_two_pos(Pos2::ZERO, step.to_pos2()).expand(near).area())
        }
        _ => 0.0,
    };
    2.0 * (looks + lines.iter().flat_map(|line| line.windows(2)).map(boxes).sum::<f64>())
}

/// Draw the marks onto a picture of the view, `scale` pixels to a point: their edges first, so
/// no mark's edge covers another mark. `ctx` has the letters.
pub(crate) fn paint(rgba: &mut [u8], width: u32, height: u32, scale: f32, marks: &[Arc<MarkupMark>], ctx: &egui::Context) {
    let view = Rect::from_min_size(Pos2::ZERO, vec2(width as f32, height as f32));
    let ppp = ctx.pixels_per_point();
    let texts: Vec<_> = marks.iter().map(|mark| words(ctx, mark, view, text_size(mark) * scale / ppp)).collect();
    // Laid out first: the letters are in the atlas once they were.
    let atlas = texts.iter().any(Option::is_some).then(|| ctx.fonts(|fonts| fonts.image()));
    for pass in [0, 1] {
        let edge = if pass == 0 { EDGE * scale } else { 0.0 };
        for (mark, text) in marks.iter().zip(&texts) {
            let [_, ink] = inks(mark);
            let color = if pass == 0 { inks(mark)[0] } else { ink };
            if let (Some((at, galley)), Some(atlas)) = (text, &atlas) {
                let part = Rect::from_min_size(*at, galley.size() * ppp).expand(edge + text_size(mark) * scale);
                let Some(mut cover) = Cover::new(part, view) else { continue };
                let offsets = if pass == 0 { around(edge).to_vec() } else { vec![Vec2::ZERO] };
                for (row, glyph) in galley.rows.iter().flat_map(|row| row.glyphs.iter().map(move |glyph| (row, glyph))) {
                    let from = *at + (row.pos.to_vec2() + glyph.pos.to_vec2() + glyph.uv_rect.offset) * ppp;
                    let ([left, top], [right, bottom]) = (glyph.uv_rect.min.map(usize::from), glyph.uv_rect.max.map(usize::from));
                    for by in &offsets {
                        let to = from + *by;
                        for (y, x) in (top..bottom).flat_map(|y| (left..right).map(move |x| (y, x))) {
                            let share = atlas.pixels().get(y * atlas.width() + x).map_or(0, |pixel| pixel.a());
                            let place = to.round() + vec2((x - left) as f32, (y - top) as f32);
                            if share > 0 && place.x >= 0.0 && place.y >= 0.0 {
                                cover.raise(place.x as usize, place.y as usize, share);
                            }
                        }
                    }
                }
                cover.blend(rgba, width as usize, color);
                continue;
            }
            let half = line_width(mark) * scale * 0.5 + edge;
            let lines = lines(mark, view, scale);
            let part = Rect::from_points(&lines.concat()).expand(half + 1.0);
            let Some(mut cover) = Cover::new(part, view) else { continue };
            for pair in lines.iter().flat_map(|line| line.windows(2)) {
                if let [a, b] = pair {
                    cover.line(*a, *b, half);
                }
            }
            cover.blend(rgba, width as usize, color);
        }
    }
}

/// The same marks on the screen.
fn paint_screen(painter: &egui::Painter, marks: &[&MarkupMark], view: Rect) {
    for pass in [0, 1] {
        let edge = if pass == 0 { EDGE } else { 0.0 };
        for mark in marks {
            let [around_it, ink] = inks(mark);
            let color = if pass == 0 { around_it } else { ink };
            if let Some((at, galley)) = words(painter.ctx(), mark, view, text_size(mark)) {
                let offsets = if pass == 0 { around(edge).to_vec() } else { vec![Vec2::ZERO] };
                for by in offsets {
                    painter.galley_with_override_text_color(at + by, galley.clone(), color);
                }
                continue;
            }
            let half = line_width(mark) * 0.5 + edge;
            for line in lines(mark, view, 1.0) {
                // Round ends and corners, as the picture has them.
                let corners = if line.len() <= 5 { line.as_slice() } else { &[] };
                for at in corners.iter().chain(line.first()).chain(line.last()) {
                    painter.circle_filled(*at, half, color);
                }
                painter.add(Drawn::line(line, Stroke::new(2.0 * half, color)));
            }
        }
    }
}

/// The eraser at `p` touches the mark.
fn touches(ctx: &egui::Context, mark: &MarkupMark, view: Rect, p: Pos2) -> bool {
    if let Some((at, galley)) = words(ctx, mark, view, text_size(mark)) {
        return Rect::from_min_size(at, galley.size()).expand(REACH).contains(p);
    }
    let near = line_width(mark) * 0.5 + REACH;
    lines(mark, view, 1.0).iter().flat_map(|line| line.windows(2)).any(|pair| matches!(pair, [a, b] if crate::canvas::to_segment(p, *a, *b) <= near))
}

/// With Shift, a line keeps to the nearest eighth of a turn and a box is a square.
fn squared(kind: MarkKind, from: Pos2, to: Pos2) -> Pos2 {
    let by = to - from;
    match kind {
        MarkKind::Rectangle | MarkKind::Ellipse => {
            let side = by.x.abs().min(by.y.abs());
            from + vec2(side.copysign(by.x), side.copysign(by.y))
        }
        _ => {
            let eighth = std::f32::consts::FRAC_PI_4;
            from + Vec2::angled((by.angle() / eighth).round() * eighth) * by.length()
        }
    }
}

/// `to`, or where the line to it from `from`, which is in `view`, leaves `view`.
fn within(view: Rect, from: Pos2, to: Pos2) -> Pos2 {
    let by = to - from;
    let share = |from: f32, by: f32, low: f32, high: f32| {
        if by > 0.0 {
            (high - from) / by
        } else if by < 0.0 {
            (low - from) / by
        } else {
            1.0
        }
    };
    let x = share(from.x, by.x, view.left(), view.right());
    let y = share(from.y, by.y, view.top(), view.bottom());
    from + by * x.min(y).clamp(0.0, 1.0)
}

/// The marks over the still picture in `view`, and the pointer that draws them.
pub(crate) fn show(app: &mut SolveApp, ui: &mut egui::Ui, view: Rect) {
    let Some(markup) = open_mut(app) else { return };
    let tool = markup.style.draws();
    let cursor = if tool == Some(MarkKind::Text) { egui::CursorIcon::Text } else { egui::CursorIcon::Crosshair };
    let pointer = ui.interact(view, ui.scope_id().with("assistant_markup"), Sense::click_and_drag()).on_hover_cursor(cursor);
    let (origin, shift) = ui.input(|i| (i.pointer.press_origin(), i.modifiers.shift));
    let fraction = |p: Pos2| {
        let p = view.clamp(p) - view.min;
        [f64::from(p.x / view.width()), f64::from(p.y / view.height())]
    };
    let place = |[u, v]: [f64; 2]| view.lerp_inside(vec2(u as f32, v as f32));
    let primary = egui::PointerButton::Primary;
    let at = pointer.interact_pointer_pos().map(|p| view.clamp(p));
    match tool {
        Some(MarkKind::Text) => {
            if let Some(p) = at.filter(|_| pointer.clicked_by(primary)) {
                // A click elsewhere ends the words before it; the next click starts new ones.
                if markup.typing.is_some() {
                    markup.finish_text();
                } else {
                    markup.typing = Some(MarkupMark { text: Some(String::new()), ..markup.style.mark(MarkKind::Text, vec![fraction(p)]) });
                }
            }
        }
        Some(kind) => {
            if pointer.drag_started_by(primary)
                && let Some(origin) = origin
            {
                markup.drawing = Some(markup.style.mark(kind, vec![fraction(origin)]));
            }
            if let (Some(mark), Some(p)) = (&mut markup.drawing, at) {
                let last = mark.points.last().copied().map(place);
                if kind != MarkKind::Pen {
                    mark.points.truncate(1);
                    let from = mark.points.first().copied().map(place);
                    mark.points.push(fraction(from.filter(|_| shift).map_or(p, |from| within(view, from, squared(kind, from, p)))));
                } else if mark.points.len() < MAX_POINTS && last.is_none_or(|last| (p - last).length_sq() >= SPACING * SPACING) {
                    mark.points.push(fraction(p));
                }
            }
            // Let go, or lost (the window lost the keyboard while the button was down).
            if !pointer.dragged_by(primary)
                && let Some(mark) = markup.drawing.take()
                && mark.points.len() > 1
            {
                markup.add(mark);
            }
            // A click of the pen is a dot.
            if kind == MarkKind::Pen
                && let Some(p) = at.filter(|_| pointer.clicked_by(primary))
            {
                markup.add(markup.style.mark(kind, vec![fraction(p); 2]));
            }
        }
        None => {
            let down = pointer.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
            if let Some(p) = at.filter(|_| down || pointer.clicked_by(primary)) {
                let left: Marks = markup.marks.iter().filter(|mark| !touches(ui.ctx(), mark, view, p)).cloned().collect();
                if left.len() < markup.marks.len() {
                    // One sweep is one step back.
                    if markup.erasing {
                        markup.marks = left;
                    } else {
                        markup.change(left);
                    }
                    markup.erasing = down;
                }
            }
            markup.erasing &= down;
        }
    }
    let shown: Vec<&MarkupMark> = markup.marks.iter().map(Arc::as_ref).chain(&markup.drawing).collect();
    paint_screen(&ui.painter_at(view), &shown, view);
    if pointer.dragged() {
        ui.ctx().request_repaint();
    }
    editor(app, ui, view);
}

/// The box the words are typed in, where they will stand: Enter ends them, Shift+Enter starts a new
/// line and Esc takes them back.
fn editor(app: &mut SolveApp, ui: &mut egui::Ui, view: Rect) {
    use crate::ui_kit::{Container, Surface};
    let Some(mark) = open_mut(app).and_then(|markup| markup.typing.as_mut()) else { return };
    let (Some(text), Some([u, v])) = (mark.text.as_mut(), mark.points.first().copied()) else { return };
    let t = Tokens::get();
    let ctx = ui.ctx().clone();
    let area = egui::Id::unique("sc_annotate_editor");
    let size = ctx.memory(|m| m.area_rect(area)).map(|r| r.size()).filter(|s| s.is_finite()).unwrap_or(vec2(crate::viewport::NOTE_WRAP_WIDTH, 32.0));
    let pos = crate::dim_view::kept_in(view.lerp_inside(vec2(u as f32, v as f32)), size, Some(view));
    let mut enter = false;
    Container::new(&ctx, Surface::Canvas).area(area).fixed_pos(pos).order(egui::Order::Background).show(&ctx, |ui| {
        let frame = Container::popup_frame(ui.style()).fill(t.dialog_body).inner_margin(t.space_4);
        Container::show_backing(ui, frame, |ui| {
            let field = egui::Id::unique("sc_annotate_text");
            let (response, pressed) =
                crate::ui_kit::note_field(ui, field, text, "ui.note_text_hint", None, crate::viewport::NOTE_WRAP_WIDTH, view.height() * 0.4);
            // What doesn't fit in a mark is not taken, rather than lost when the words are drawn.
            if let Some((end, _)) = text.char_indices().nth(MAX_MARK_TEXT) {
                text.truncate(end);
            }
            if !response.has_focus() && ui.memory(|m| m.focused().is_none()) {
                response.request_focus();
            }
            enter = pressed;
            crate::scenario::publish_rect("viewport:annotate_text", response.rect);
        });
    });
    if enter && let Some(markup) = open_mut(app) {
        markup.finish_text();
    }
}

#[cfg(test)]
#[path = "markup_tests.rs"]
mod tests;
