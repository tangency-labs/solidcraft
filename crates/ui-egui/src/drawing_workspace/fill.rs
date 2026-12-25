//! The Hatch tool (#19046): the closed shape of a sketch under the pointer lights up, on the sheet's own
//! sketches and on its views', and a click fills it with the card's paint. A shape filled already takes
//! the paint instead of a second fill over the first. A selected fill shows the same card, to change
//! its paint, and its button takes the next click for another shape of the fill's sketch. Every click
//! and every OK is one `drawing.sketch.fill` or `drawing.fill.edit`.
use cad_values::Vec2;
use serde_json::{Value, json};
use solidcraft_engine::doc::drawing::hatch::Pattern;
use solidcraft_engine::doc::drawing::{Drawing, FillPaint};
use solidcraft_engine::doc::{WholeProfileBoundary, ids};
use solidcraft_engine::drawing_scene::{self, FillTarget, NO_FILL_REGION, SketchState, TOO_MANY_HOLES, UNCERTIFIED_FILL_REGION};
use solidcraft_engine::geom::paper::line::LineKind;
use solidcraft_engine::geom::paper::{Group, Item, ObjectKind, Scene};
use solidcraft_theme::Tokens;

use super::close_panel;
use crate::{
    SolveApp,
    drawing_sheet_page::{Marks, OnScreen},
    ui_kit::Action,
};

/// How finely the lit shape is flattened, on paper, as the other tools' previews are.
const PREVIEW_TOLERANCE_MM: f64 = 0.01;
/// How much of the accent colour the lit shape keeps, so the lines under it still show.
const LIT: f32 = 0.35;

/// What a fill can be painted with.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Choice {
    Solid,
    /// A built-in pattern, by the name `drawing.sketch.fill` takes.
    #[default]
    Lines45,
    CrossHatch,
    /// A pattern saved in the drawing, by its id.
    Saved(u64),
}

impl Choice {
    /// `paint` as the card shows it, with its pen: a snapshot of a built-in is that built-in.
    fn of(drawing: &Drawing, paint: &FillPaint) -> (Self, Option<f64>) {
        let FillPaint::Hatch { pattern, pen_width_mm } = paint else { return (Self::Solid, None) };
        let built_in = drawing.hatch_pattern(*pattern).and_then(|saved| Self::built_in(&saved.pattern));
        (built_in.unwrap_or(Self::Saved(*pattern)), Some(*pen_width_mm))
    }

    fn built_in(pattern: &Pattern) -> Option<Self> {
        if *pattern == Pattern::lines_45() {
            Some(Self::Lines45)
        } else if *pattern == Pattern::cross_hatch() {
            Some(Self::CrossHatch)
        } else {
            None
        }
    }

    /// The paint `drawing.sketch.fill` and `drawing.fill.edit` take.
    fn paint(self, pen_width_mm: f64) -> Value {
        match self {
            Self::Solid => json!({"kind": "solid"}),
            Self::Lines45 => json!({"kind": "builtin_hatch", "pattern": "lines_45", "pen_width_mm": pen_width_mm}),
            Self::CrossHatch => json!({"kind": "builtin_hatch", "pattern": "cross_hatch", "pen_width_mm": pen_width_mm}),
            Self::Saved(pattern) => json!({"kind": "hatch", "pattern": ids::encode(pattern), "pen_width_mm": pen_width_mm}),
        }
    }
}

/// The paints the card lists: the built-in ones, then the patterns the drawing has besides.
fn choices(drawing: &Drawing) -> Vec<(Choice, &str)> {
    let mut choices = vec![
        (Choice::Solid, tr!("ui.drawing_fill_tool.solid")),
        (Choice::Lines45, tr!("ui.drawing_fill_tool.lines")),
        (Choice::CrossHatch, tr!("ui.drawing_fill_tool.crossed")),
    ];
    let own = drawing.patterns.iter().filter(|saved| Choice::built_in(&saved.pattern).is_none());
    choices.extend(own.map(|saved| (Choice::Saved(saved.id), saved.pattern.name.as_str())));
    choices
}

/// The card's fields, for the fill they were filled from (none while filling).
#[derive(Default)]
pub(super) struct Draft {
    fill: Option<u64>,
    /// The fill's paint as it was filled from: an undo that changes it refills the fields.
    filled_from: Option<FillPaint>,
    choice: Choice,
    pen: String,
    /// The next click gives the fill another shape of its sketch.
    picking: bool,
    /// The shape under the pointer while filling or `picking`.
    under: Option<Under>,
    /// Whether the fill's shape is gone from its sketch, as read at a revision.
    lost: Option<(u64, bool)>,
}

/// The shape found at a paper point, and what lights it.
struct Under {
    point: Vec2,
    /// The design and the sheet as they were when it was found ([`drawing_scene::drawn_serial`]).
    at: (u64, u64),
    found: Result<(FillTarget, Marks), String>,
}

/// The width a new pattern's lines have: the drawing's thin line, as hatching is drawn (ISO 128).
fn thin_line_mm(app: &SolveApp, drawing: &Drawing) -> f64 {
    let sheet = crate::drawing_sheet_page::active_sheet(app).and_then(|id| drawing.sheets.iter().find(|sheet| sheet.id == id));
    LineKind::Thin.width_mm(sheet.and_then(|sheet| sheet.line_group).unwrap_or(drawing.line_group))
}

/// The width typed: `empty` for an empty field, else millimetres, refused with the card's words as the
/// parts list's card refuses them. The record checks the range.
fn typed_pen(typed: &str, empty: f64) -> Result<f64, String> {
    if typed.trim().is_empty() { Ok(empty) } else { super::parts_list::millimetres(typed) }
}

/// Why a shape can't be found or filled, in the app's language where the engine names the reason.
fn refusal(why: String) -> String {
    match why.as_str() {
        NO_FILL_REGION => tr!("ui.drawing_fill_tool.no_shape").to_string(),
        UNCERTIFIED_FILL_REGION => tr!("ui.drawing_fill_tool.not_whole").to_string(),
        // A command's refusal names the command and the fill before its reason.
        _ if why.ends_with(TOO_MANY_HOLES) => tr!("ui.drawing_fill_tool.too_many_holes").to_string(),
        _ => why,
    }
}

/// Whether the next click gives the selected fill another shape.
pub(super) fn picking(app: &SolveApp) -> bool {
    app.drawing_workspace.fill.as_ref().is_some_and(|draft| draft.picking)
}

/// Keeps the selected fill's shape after all, with its card open. Whether another was being picked.
pub(super) fn stop_picking(app: &mut SolveApp) -> bool {
    let Some(draft) = app.drawing_workspace.fill.as_mut().filter(|draft| draft.picking) else { return false };
    draft.picking = false;
    draft.under = None;
    true
}

pub(super) fn card(app: &mut SolveApp, ctx: &egui::Context, selected: Option<u64>) {
    let Ok(drawing) = app.session.drawing("drawing.inspect").cloned() else { return };
    let paint = selected.and_then(|id| drawing.sheet_fill(id)).map(|fill| fill.paint.clone());
    if selected.is_some() && paint.is_none() {
        close_panel(app);
        return;
    }
    let mut draft = app.drawing_workspace.fill.take().filter(|draft| draft.fill == selected && draft.filled_from == paint).unwrap_or_else(|| {
        let (choice, pen) = paint.as_ref().map_or_else(Default::default, |paint| Choice::of(&drawing, paint));
        let pen = pen.map(|width| format!("{width} mm")).unwrap_or_default();
        Draft { fill: selected, filled_from: paint.clone(), choice, pen, ..Draft::default() }
    });
    let thin = thin_line_mm(app, &drawing);
    let note = match selected {
        Some(_) if draft.picking => Some(tr!("ui.drawing_fill_tool.pick_shape").to_string()),
        Some(fill) => shape_lost(app, &mut draft, fill).then(|| tr!("ui.drawing_fill_tool.lost").to_string()),
        None if has_sketch(app, &drawing) => Some(tr!("ui.drawing_fill_tool.pick").to_string()),
        None => Some(tr!("ui.drawing_fill_tool.no_sketch", command = tr!("cmd.drawing.sheet_sketch"))),
    };
    let choices = choices(&drawing);
    let names: Vec<&str> = choices.iter().map(|(_, name)| *name).collect();
    // A pattern deleted since leaves the first choice.
    let mut row = choices.iter().position(|(choice, _)| *choice == draft.choice).unwrap_or_default();
    let refused = if row == 0 { None } else { typed_pen(&draft.pen, thin).err() };
    let width = format!("{thin} mm");
    let has_pen = choices.get(row).is_some_and(|(choice, _)| *choice != Choice::Solid);
    let mut change_shape = false;
    let rows = crate::drawing_fill_tool_panel::Rows {
        note: note.as_deref(),
        pattern: &mut row,
        patterns: &names,
        pen: has_pen.then_some((&mut draft.pen, width.as_str())),
        shape: selected.is_some().then_some(&mut change_shape),
        refused: refused.as_deref(),
    };
    let answer = crate::drawing_fill_tool_panel::card(app, ctx, selected.is_none(), rows);
    if let Some((choice, _)) = choices.get(row) {
        draft.choice = *choice;
    }
    if change_shape {
        draft.picking = !draft.picking;
        draft.under = None;
    }
    let (choice, pen) = (draft.choice, typed_pen(&draft.pen, thin));
    app.drawing_workspace.fill = Some(draft);
    match (answer, selected, paint) {
        // The first Esc only keeps the fill's shape; the next closes the card.
        (Some(Action::Cancel), ..) if app.esc_handled && stop_picking(app) => {}
        // While filling, Finish: each fill was made at its click.
        (Some(Action::Cancel), ..) | (Some(Action::Ok), None, _) => {
            close_panel(app);
        }
        (Some(Action::Ok), Some(fill), Some(paint)) => {
            // A solid fill has no pen to refuse; OK waits while another's is refused.
            let pen = pen.unwrap_or(thin);
            let (was, was_pen) = Choice::of(&drawing, &paint);
            if was == choice && was_pen.is_none_or(|was| was == pen) {
                close_panel(app);
                return;
            }
            match app.run("drawing.fill.edit", json!({"fill": ids::encode(fill), "paint": choice.paint(pen)})) {
                Ok(_) => {
                    close_panel(app);
                }
                Err(error) => app.set_status(refusal(error), true),
            }
        }
        _ => {}
    }
}

/// Whether the sheet shown has a sketch of the user's own, on it or on a view of it.
fn has_sketch(app: &SolveApp, drawing: &Drawing) -> bool {
    let sheet = crate::drawing_sheet_page::active_sheet(app);
    sheet.is_some() && drawing.sketches.iter().any(|sketch| !sketch.format && drawing.sketch_sheet(sketch) == sheet)
}

/// Whether the shape fill `fill` was given is gone from its sketch, read once for the design as it is.
fn shape_lost(app: &mut SolveApp, draft: &mut Draft, fill: u64) -> bool {
    let revision = app.session.revision;
    if let Some((_, lost)) = draft.lost.filter(|(read_at, _)| *read_at == revision) {
        return lost;
    }
    let reply = app.run("drawing.fill.inspect", json!({"fill": ids::encode(fill)}));
    let lost = reply.is_ok_and(|reply| reply["fills"][0]["status"] == "lost_boundary");
    draft.lost = Some((revision, lost));
    lost
}

/// The marks that light `target`'s shape on a sheet of `size_mm`.
fn lit(target: &FillTarget, size_mm: Vec2) -> Marks {
    let shape = Group { object: target.sketch, kind: ObjectKind::Fill, items: vec![Item::Fill { region: target.on_paper.clone() }] };
    Marks::of(&Scene::new(size_mm, vec![shape]), 0, PREVIEW_TOLERANCE_MM)
}

/// A fill's shape as `drawing.sketch.fill` and `drawing.fill.edit` take it.
fn boundary_param(boundary: &WholeProfileBoundary) -> Value {
    json!({"outer": boundary.outer, "holes": boundary.holes})
}

/// Gives fill `fill` the shape `boundary` of its sketch, unless another fill has it.
fn change_shape(app: &mut SolveApp, drawing: &Drawing, fill: u64, sketch: u64, boundary: &WholeProfileBoundary) -> Result<(), String> {
    if drawing.fills.iter().any(|other| other.id != fill && other.sketch == sketch && other.boundary == *boundary) {
        return Err(tr!("ui.drawing_fill_tool.taken").to_string());
    }
    app.run("drawing.fill.edit", json!({"fill": ids::encode(fill), "boundary": boundary_param(boundary)})).map_err(refusal)?;
    stop_picking(app);
    Ok(())
}

/// While filling: lights the closed shape at paper point `point` of a sheet of `size_mm`, among its drawn
/// `sketches`, and fills it on a click. While another shape is picked for the selected fill ([`picking`]),
/// only its own sketch's shapes, and a click gives it the shape.
pub(crate) fn on_sheet(
    app: &mut SolveApp,
    painter: &egui::Painter,
    at: OnScreen,
    sketches: &[SketchState],
    size_mm: Vec2,
    point: Vec2,
    clicked: bool,
) {
    let Ok(drawing) = app.session.drawing("drawing.inspect").cloned() else { return };
    let mut draft = app.drawing_workspace.fill.take().unwrap_or_default();
    let edited = draft.fill;
    let sketches = match edited.and_then(|id| drawing.sheet_fill(id)) {
        Some(fill) => sketches.iter().position(|state| state.sketch == fill.sketch).and_then(|at| sketches.get(at..=at)).unwrap_or_default(),
        None => sketches,
    };
    let now = (app.session.revision, drawing_scene::drawn_serial(&app.session));
    if draft.under.as_ref().is_none_or(|under| under.point != point || under.at != now) {
        let before = draft.under.take().and_then(|under| under.found.ok());
        let found = drawing_scene::fill_under(&mut app.session, sketches, point).map_err(|why| why.to_string());
        let found = found.map(|target| match before {
            // The pointer is still in the same shape: what lights it stays.
            Some((was, marks)) if was.sketch == target.sketch && was.on_paper == target.on_paper => (target, marks),
            _ => {
                let marks = lit(&target, size_mm);
                (target, marks)
            }
        });
        draft.under = Some(Under { point, at: now, found });
    }
    if let Some(Under { found: Ok((_, marks)), .. }) = &draft.under {
        at.paint_preview(painter, marks, Vec2::ZERO, Tokens::get().accent.gamma_multiply(LIT));
    }
    if clicked {
        let taken = match &draft.under {
            Some(Under { found: Ok((target, _)), .. }) => Ok((target.sketch, target.profile.boundary.clone())),
            Some(Under { found: Err(why), .. }) => Err(refusal(why.clone())),
            None => Err(refusal(NO_FILL_REGION.into())),
        };
        if let Some(fill) = edited {
            app.drawing_workspace.fill = Some(draft);
            if let Err(why) = taken.and_then(|(sketch, boundary)| change_shape(app, &drawing, fill, sketch, &boundary)) {
                app.set_status(why, true);
            }
            return;
        }
        let pen = if draft.choice == Choice::Solid { Ok(0.0) } else { typed_pen(&draft.pen, thin_line_mm(app, &drawing)) };
        let filled = match (taken, pen) {
            (Ok((sketch, boundary)), Ok(pen)) => {
                let paint = draft.choice.paint(pen);
                let there = drawing.fills.iter().find(|fill| fill.sketch == sketch && fill.boundary == boundary);
                let (command, params) = match there {
                    Some(fill) => ("drawing.fill.edit", json!({"fill": ids::encode(fill.id), "paint": paint})),
                    None => ("drawing.sketch.fill", json!({"sketch": ids::encode(sketch), "boundary": boundary_param(&boundary), "paint": paint})),
                };
                app.run(command, params).map(|_| ()).map_err(refusal)
            }
            (Err(why), _) | (_, Err(why)) => Err(why),
        };
        if let Err(why) = filled {
            app.set_status(why, true);
        }
    }
    app.drawing_workspace.fill = Some(draft);
}
