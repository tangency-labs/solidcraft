//! Draw on the view for the Assistant (`assistant.markup`, #16585): a pen, arrows, rectangles and
//! ellipses drawn over the 3D view to point at what a message is about. OK puts a picture of the
//! view with the marks on it on the next message, as a chip like any other picture.
//!
//! The marks belong to the screen, not to the design: nothing enters the timeline or the file, and
//! they are gone with Cancel. While they are drawn the pointer draws and does not move the camera.
//! They are kept as fractions of the view, so the window's size and the picture's do not matter.

use egui::{Color32, Pos2, Rect, Sense, Shape as Drawn, Stroke, pos2, vec2};
use serde_json::{Value, json};
use solidcraft_engine::schema::edit::{MAX_MARKS, MarkKind, MarkupMark, MarkupResult};
use solidcraft_theme::Tokens;

use super::attach;
use crate::SolveApp;
use crate::dialogs::{Dialog, Kind};

pub(crate) const COMMAND: &str = "assistant.markup";

/// Width of a mark's line, and of the light edge that keeps it readable on any colour, in points.
const WIDTH: f32 = 3.0;
const EDGE: f32 = 1.5;
/// The pointer moves at least this far between two points of a pen line.
const SPACING: f32 = 2.0;
/// Points of one pen line; a longer one stops there.
const MAX_POINTS: usize = solidcraft_engine::schema::edit::MAX_MARK_POINTS;

const SHAPES: [(MarkKind, &str); 4] = [
    (MarkKind::Pen, "ui.markup.pen"),
    (MarkKind::Arrow, "ui.markup.arrow"),
    (MarkKind::Rectangle, "ui.markup.rectangle"),
    (MarkKind::Ellipse, "ui.markup.ellipse"),
];

/// The open tool: what it draws next, and the marks so far.
#[derive(Clone, Debug, Default)]
pub struct Markup {
    /// Place in [`SHAPES`].
    shape: usize,
    marks: Vec<MarkupMark>,
    /// Marks taken back with Undo, for Redo.
    undone: Vec<MarkupMark>,
    /// The mark under the pointer until the button comes up.
    drawing: Option<MarkupMark>,
}

impl Markup {
    pub(crate) fn fields(&mut self, host: &mut impl crate::dialogs::tool_body::ToolBody) {
        let options = SHAPES.map(|(_, label)| label);
        let (mut undo, mut clear) = (false, false);
        let some = !self.marks.is_empty();
        host.show([
            crate::tool_form::Field::segments("shape", "ui.markup.shape", &mut self.shape, &options, &options),
            crate::tool_form::Field::hint("hint", solidcraft_ui_text::tr_by_id("ui.markup.hint")),
            crate::tool_form::Field::action("undo_mark", "ui.undo", some, &mut undo),
            crate::tool_form::Field::action("clear_marks", "ui.clear", some, &mut clear),
        ]);
        if undo {
            self.step(true);
        }
        if clear {
            self.marks.clear();
            self.undone.clear();
        }
    }

    /// Take back the last mark, or draw the last one taken back again.
    pub(crate) fn step(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.marks, &mut self.undone) } else { (&mut self.undone, &mut self.marks) };
        to.extend(from.pop());
    }

    pub(crate) fn ready(&self) -> bool {
        !self.marks.is_empty()
    }

    fn add(&mut self, mark: MarkupMark) {
        if self.marks.len() < MAX_MARKS {
            self.marks.push(mark);
            self.undone.clear();
        }
    }
}

/// How the command's inputs are given in the tool, for the registry of tools.
pub(crate) fn registration() -> Result<solidcraft_ui_intent::form::registration::Registration, String> {
    use solidcraft_ui_intent::NodeId;
    use solidcraft_ui_intent::form::registration::{Input, Mode, Registration, Route};
    let id = |text: &str| NodeId::new(text).map_err(|e| e.to_string());
    let options = SHAPES.map(|(_, label)| label);
    let mut shape = 0;
    let fields = [crate::tool_form::Field::segments("shape", "ui.markup.shape", &mut shape, &options, &options)];
    let drawn = "where the pointer draws in the view";
    let inputs = [
        Input { parameter: Some("marks[].kind"), route: Route::Panel(id("assistant_markup/shape")?) },
        Input { parameter: Some("marks[].points[][]"), route: Route::System { reason: drawn } },
    ];
    let mode = Mode::bind(id("draw")?, &id("assistant_markup")?, &fields, &inputs, None)?;
    Ok(Registration::Interactive { command: COMMAND, boundary: id("assistant_markup")?, modes: vec![mode], inventory: None })
}

/// The marks are being drawn: the view leaves the pointer to them.
pub(crate) fn drawing(app: &SolveApp) -> bool {
    app.dialog.as_ref().is_some_and(|d| matches!(d.kind, Kind::Markup(_)))
}

/// Start drawing on the view. Another tool's open dialog stays, and so does a view that shows no
/// model: the status line says why nothing starts.
pub(crate) fn start(app: &mut SolveApp) {
    if let Err(why) = can_start(app) {
        app.set_status(why, true);
        return;
    }
    app.dialog = Some(dialog());
}

pub(crate) fn dialog() -> Dialog {
    Dialog::new(Kind::Markup(Markup::default()), Vec::new())
}

fn can_start(app: &SolveApp) -> Result<(), String> {
    if !super::shown(app) {
        Err(tr!("ui.markup.off").to_string())
    } else if !super::model_changes_view_visible(app) {
        Err(tr!("ui.markup.needs_view").to_string())
    } else if app.dialog.is_some() {
        Err(tr!("ui.markup.dialog_open").to_string())
    } else {
        Ok(())
    }
}

/// OK: the view with the marks goes on the next message, and the Assistant shows it there.
pub(crate) fn done(app: &mut SolveApp, d: &Dialog) -> Result<(), String> {
    let Kind::Markup(markup) = &d.kind else { return Ok(()) };
    attach_marks(app, &markup.marks)?;
    super::reveal(app);
    Ok(())
}

/// `assistant.markup` called by a program: the same picture, with the marks as they are given and
/// no tool opened.
pub(crate) fn run(app: &mut SolveApp, params: &Value) -> Result<Value, String> {
    // The engine's own check of the parameters, so both say the same.
    let given = solidcraft_engine::schema::edit::markup_params(params).map_err(|e| format!("{COMMAND}: {e}"))?;
    if !super::shown(app) {
        return Err(tr!("ui.markup.off").to_string());
    }
    if !super::model_changes_view_visible(app) {
        return Err(tr!("ui.markup.needs_view").to_string());
    }
    let picture = attach_marks(app, &given.marks)?;
    Ok(json!(MarkupResult { picture, marks: given.marks.len() }))
}

fn attach_marks(app: &mut SolveApp, marks: &[MarkupMark]) -> Result<String, String> {
    let view = app.viewport.rect.filter(|r| r.is_positive() && r.is_finite()).ok_or_else(|| tr!("ui.markup.needs_view").to_string())?;
    let (width, height, scale) = picture_size(view, app.viewport.pixels_per_point());
    let mut rgba = crate::control::view_rgba(app, width, height)?;
    paint(&mut rgba, width, height, scale, marks, Tokens::view().error);
    super::attach_picture_of(app, "marked view", width as usize, height as usize, &rgba)
}

/// The picture's size, as the view is on the screen but no larger than the agents get, and how
/// many of its pixels a point of the window is.
fn picture_size(view: Rect, pixels_per_point: f32) -> (u32, u32, f32) {
    let longest = view.width().max(view.height()).max(1.0);
    let scale = pixels_per_point.max(0.1).min(attach::MAX_SIDE as f32 / longest);
    let side = |length: f32| (length * scale).round().clamp(1.0, attach::MAX_SIDE as f32) as u32;
    (side(view.width()), side(view.height()), scale)
}

/// The lines of a mark in `view`, each a run of points.
fn lines(mark: &MarkupMark, view: Rect, width: f32) -> Vec<Vec<Pos2>> {
    let at = |[u, v]: [f64; 2]| view.lerp_inside(vec2(u as f32, v as f32));
    let points: Vec<Pos2> = mark.points.iter().copied().map(at).collect();
    let (Some(&from), Some(&to)) = (points.first(), points.last()) else { return Vec::new() };
    let frame = Rect::from_two_pos(from, to);
    match mark.kind {
        MarkKind::Pen => vec![points],
        MarkKind::Arrow => {
            let plain = |p: Pos2| cad_values::Vec2::new(f64::from(p.x), f64::from(p.y));
            let width = f64::from(width);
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

/// Draw the marks onto a picture of the view, `scale` pixels to a point: the light edge first, so
/// no mark's edge covers another mark.
fn paint(rgba: &mut [u8], width: u32, height: u32, scale: f32, marks: &[MarkupMark], color: Color32) {
    let view = Rect::from_min_size(Pos2::ZERO, vec2(width as f32, height as f32));
    let lines: Vec<Vec<Pos2>> = marks.iter().flat_map(|mark| lines(mark, view, WIDTH * scale)).collect();
    for (half, ink) in [(WIDTH * 0.5 + EDGE, Color32::WHITE), (WIDTH * 0.5, color)] {
        let half = half * scale;
        let mut covered = vec![0u8; (width as usize).saturating_mul(height as usize)];
        for pair in lines.iter().flat_map(|line| line.windows(2)) {
            let [a, b] = pair else { continue };
            let reach = Rect::from_two_pos(*a, *b).expand(half + 1.0).intersect(view);
            if !reach.is_positive() {
                continue;
            }
            for y in reach.top() as u32..(reach.bottom().ceil() as u32).min(height) {
                for x in reach.left() as u32..(reach.right().ceil() as u32).min(width) {
                    let away = crate::canvas::to_segment(pos2(x as f32 + 0.5, y as f32 + 0.5), *a, *b);
                    let cover = ((half + 0.5 - away).clamp(0.0, 1.0) * 255.0) as u8;
                    if let Some(c) = covered.get_mut(y as usize * width as usize + x as usize) {
                        *c = cover.max(*c);
                    }
                }
            }
        }
        for (pixel, cover) in rgba.as_chunks_mut::<4>().0.iter_mut().zip(covered).filter(|(_, cover)| *cover > 0) {
            let share = f32::from(cover) / 255.0;
            for (channel, ink) in pixel.iter_mut().zip([ink.r(), ink.g(), ink.b(), 255]) {
                *channel = egui::lerp(f32::from(*channel)..=f32::from(ink), share).round() as u8;
            }
        }
    }
}

/// The marks over the view, and the pointer that draws them. Called after the view has drawn.
pub(crate) fn show(app: &mut SolveApp, ui: &mut egui::Ui) {
    if !drawing(app) {
        return;
    }
    let Some(view) = app.viewport.rect.filter(|r| r.is_positive()) else { return };
    let pointer = ui.interact(view, ui.scope_id().with("assistant_markup"), Sense::drag()).on_hover_cursor(egui::CursorIcon::Crosshair);
    let origin = ui.input(|i| i.pointer.press_origin());
    let Some(Kind::Markup(markup)) = app.dialog.as_mut().map(|d| &mut d.kind) else { return };
    let fraction = |p: Pos2| {
        let p = view.clamp(p) - view.min;
        [f64::from(p.x / view.width()), f64::from(p.y / view.height())]
    };
    if pointer.drag_started_by(egui::PointerButton::Primary)
        && let (Some(origin), Some(&(kind, _))) = (origin, SHAPES.get(markup.shape))
    {
        markup.drawing = Some(MarkupMark { kind, points: vec![fraction(origin)] });
    }
    if let (Some(mark), Some(p)) = (&mut markup.drawing, pointer.interact_pointer_pos()) {
        match mark.kind {
            MarkKind::Pen => {
                let last = mark.points.last().map(|[u, v]| view.lerp_inside(vec2(*u as f32, *v as f32)));
                if mark.points.len() < MAX_POINTS && last.is_none_or(|last| (view.clamp(p) - last).length_sq() >= SPACING * SPACING) {
                    mark.points.push(fraction(p));
                }
            }
            _ => {
                mark.points.truncate(1);
                mark.points.push(fraction(p));
            }
        }
    }
    // Let go, or lost (the window lost the keyboard while the button was down).
    if !pointer.dragged_by(egui::PointerButton::Primary)
        && let Some(mark) = markup.drawing.take()
        && mark.points.len() > 1
    {
        markup.add(mark);
    }
    let color = Tokens::view().error;
    let painter = ui.painter_at(view);
    let shown: Vec<Vec<Pos2>> = markup.marks.iter().chain(&markup.drawing).flat_map(|mark| lines(mark, view, WIDTH)).collect();
    for (width, ink) in [(WIDTH + 2.0 * EDGE, Color32::WHITE), (WIDTH, color)] {
        painter.extend(shown.iter().map(|line| Drawn::line(line.clone(), Stroke::new(width, ink))));
    }
    if pointer.dragged() {
        ui.ctx().request_repaint();
    }
}

#[cfg(test)]
#[path = "markup_tests.rs"]
mod tests;
