//! The dimension value window (Preferences › Sketch › Dimension values: In a window, #7246).
//! Placing a dimension with the Dimension tool, or double-clicking one, opens a small window at
//! its text, kept inside the view, instead of the box on the dimension. So does double-clicking
//! a dimension whose value names a user parameter, even with the preference on In the view
//! (#26735): there the box would replace the parameter with the typed number and cut the link,
//! while the window's rows change the parameter everywhere. The window holds:
//! - the value field, which takes what the box takes (numbers, units, expressions, parameter
//!   names, `w = 20`; a click on another dimension inserts its name);
//! - arrows that step a plain number by the step preferences: a length by `dimension_step_mm`,
//!   written in the unit the value is written in (none: the design's), an angle by
//!   `dimension_step_deg`. Up/Down and the mouse wheel over the field step it too (Shift: ten
//!   steps, Alt: a tenth, as in the other value fields). An expression is left as typed;
//! - a row for each user parameter the value names (`corner_r = 6 mm`, #16319), in the same
//!   expression field, with a note that a change there applies everywhere the parameter is used.
//!   OK sets the changed parameters through `parameters.change` together with the value, in one
//!   undo step; Cancel drops them with the value. A dimension's or feature's own parameter
//!   (`d1`) gets no row;
//! - a check (OK, also Enter) and a cross (Cancel, also Esc).
//!
//! While it is open the sketch shows the value: what it moves is drawn in the preview colour, and
//! why OK would refuse it shows under the field. Nothing reaches the design until OK, which
//! applies through the box's own path (`edit_box`), so undo, driven dimensions and refusals are
//! the same as there. Cancel drops this edit only: a new dimension is not added, and the
//! Dimension tool stays on for the next one. A click elsewhere drops it as well, as it does the
//! box.
//!
//! With the window the Dimension tool places a new dimension's text first (`begin_live` keeps the
//! place-first flow), and the window opens on the placed text: a window following the pointer
//! could never be reached.

use super::*;
use crate::prefs::{DIMENSION_STEP_DEG, DIMENSION_STEP_MM, DimensionInput};
use cad_geom::det::DetMath;
use solidcraft_engine::doc::expr::{Kind, unit_info};

/// The window's area.
const AREA: &str = "sc_dim_window";

/// The window is on (Preferences › Sketch).
pub(super) fn on(app: &SolveApp) -> bool {
    app.preferences.dimension_input == DimensionInput::Window
}

/// Whether the open edit `e` edits in the window rather than the box: the preference says so
/// (#7246), or the value names a user parameter (#26735). In the box a typed number replaces
/// `corner_r` and cuts the dimension's link to the parameter and to every other dimension using
/// it, with nothing said; the window's rows change the parameter everywhere, in one undo step,
/// and its value field still takes anything the box takes, so breaking a link on purpose stays
/// possible. A new dimension's value names no parameter yet (`draft`), and a drawing's text is
/// no expression (`sheet`); both keep the preference's choice.
pub(super) fn shows_window(app: &SolveApp, e: &Edit) -> bool {
    on(app) || (e.draft.is_none() && e.sheet.is_none() && !parameter_rows(&app.session.doc, &e.param, &e.expr).is_empty())
}

/// What a step adds to a length (millimetres) and to an angle (degrees). A saved value outside
/// what Preferences accepts (a hand edit) steps by the default.
fn steps(app: &SolveApp) -> (f64, f64) {
    let or_default = |value: f64, accepted: std::ops::RangeInclusive<f64>| if accepted.contains(&value) { value } else { 1.0 };
    (or_default(app.preferences.dimension_step_mm, DIMENSION_STEP_MM), or_default(app.preferences.dimension_step_deg, DIMENSION_STEP_DEG))
}

/// Whether a dimension's value is a length or an angle, from its parameter's unit.
fn kind(doc: &solidcraft_engine::doc::Document, param: &str) -> Kind {
    doc.param(param).and_then(|p| unit_info(&p.unit)).map_or(Kind::Length, |(kind, _)| kind)
}

/// `text` moved by `steps` steps (negative: down) of `step_mm` (a length) or `step_deg` (an
/// angle). A plain number keeps the unit it is written in (none: `design_unit` for a length,
/// degrees for an angle) and its decimal mark, gaining the decimal places the step needs in that
/// unit. `None` for anything else: an expression is left as typed.
pub(crate) fn stepped(text: &str, steps: f64, kind: Kind, design_unit: &str, step_mm: f64, step_deg: f64) -> Option<String> {
    crate::value_step::shifted(text, |written| {
        let unit = match written {
            "" if kind == Kind::Angle => "deg",
            "" => design_unit,
            "\"" | "″" => "in",
            "'" | "′" => "ft",
            unit => unit,
        };
        let (unit_kind, per_unit) = unit_info(unit)?;
        let step = match (kind, unit_kind) {
            (Kind::Length, Kind::Length) => step_mm,
            (Kind::Angle, Kind::Angle) => step_deg.to_radians(),
            _ => return None,
        };
        let amount = step / per_unit * steps;
        (amount.is_finite() && per_unit > 0.0).then(|| (amount, places(amount)))
    })
}

/// The fewest decimal places, at most six, that write `amount` as it is.
fn places(amount: f64) -> usize {
    let a = amount.abs();
    (0..6)
        .find(|p| {
            let scale = 10f64.det_powi(*p);
            ((a * scale).round() / scale - a).abs() <= a * 1e-9
        })
        .map_or(6, |p| p as usize)
}

/// What OK would make of an existing dimension's typed value, worked out once per text: the
/// sketch it gives, or the refusal OK would show. It runs OK's own command on a scratch copy of
/// the session, so nothing reaches the design.
struct Existing {
    doc: Arc<solidcraft_engine::doc::Document>,
    sketch_id: Option<u64>,
    param: String,
    driven: Option<String>,
    expr: String,
    /// The parameter rows' changes it was worked out with (see [`parameter_changes`]).
    changes: Changes,
    allow_flip: bool,
    sketch: Option<Arc<solidcraft_engine::doc::SolvedSketch>>,
    error: Option<String>,
    /// Why `parameters.change` refuses the rows' changes.
    row_error: Option<String>,
}

/// What the parameter rows change: parameter name to expression, as `parameters.change` takes it.
pub(crate) type Changes = serde_json::Map<String, serde_json::Value>;

/// The user parameters a dimension's value `expr` names, each once in the order they first appear
/// (#16319): what the window offers rows for. Not the dimension's own parameter `own`, the name a
/// definition (`w = 20`) gives, nor a dimension's or feature's parameter (`d1`).
pub(super) fn parameter_rows(doc: &solidcraft_engine::doc::Document, own: &str, expr: &str) -> Vec<String> {
    let text = expr.trim();
    let (defined, value) = match solidcraft_engine::doc::expr::definition(text) {
        Some((name, value)) => (Some(name), value),
        None => (None, text),
    };
    solidcraft_engine::doc::expr::references(value)
        .into_iter()
        .filter(|name| name != own && Some(name.as_str()) != defined && doc.param(name).is_some_and(|p| !p.model))
        .collect()
}

/// A row's typed value as its parameter keeps it: a bare number (`8`) in the parameter's own unit
/// (`8 mm`, `30 deg`), since `parameters.change` stores a user parameter's expression as given;
/// a unitless parameter's number, an explicit unit and an expression as typed.
pub(crate) fn in_unit(text: &str, unit: &str) -> String {
    let unit = unit.trim();
    if solidcraft_engine::doc::expr::is_bare_number(text) && unit_info(unit).is_some_and(|(kind, _)| kind != Kind::Unitless) {
        format!("{text} {unit}")
    } else {
        text.to_string()
    }
}

/// The rows' typed values (`typed`) that differ from their parameter's expression, for the rows
/// `expr` still shows, each as its parameter keeps it ([`in_unit`]). None: nothing to change.
pub(crate) fn parameter_changes(
    doc: &solidcraft_engine::doc::Document,
    own: &str,
    expr: &str,
    typed: &std::collections::BTreeMap<String, String>,
) -> Option<Changes> {
    let changes: Changes = parameter_rows(doc, own, expr)
        .into_iter()
        .filter_map(|name| {
            let param = doc.param(&name)?;
            let text = typed.get(&name)?.trim();
            (text != param.expr.trim()).then(|| (name, serde_json::Value::String(in_unit(text, &param.unit))))
        })
        .collect();
    (!changes.is_empty()).then_some(changes)
}

thread_local! {
    static EXISTING: RefCell<Option<Existing>> = const { RefCell::new(None) };
    /// Where the open window sits, for which opening of it ([`super::Edit`]'s `opened`), and the
    /// frame it was last drawn in. It stays where it opened while it is open, so its arrows stay
    /// under the pointer while the stepped value moves the dimension's text.
    static ANCHOR: RefCell<Option<(u64, u64, Pos2)>> = const { RefCell::new(None) };
}

/// The window normally owns the wheel. In Focused only, the field registers its own
/// rectangle with `value_step`, leaving the rest of the window to camera navigation.
pub(crate) fn covers(ctx: &egui::Context, p: Pos2) -> bool {
    super::editing() && !crate::value_step::focused_only(ctx) && ctx.memory(|m| m.area_rect(egui::Id::unique(AREA))).is_some_and(|r| r.contains(p))
}

/// Forget the worked-out value (the edit closed).
pub(super) fn forget() {
    EXISTING.with(|e| *e.borrow_mut() = None);
}

/// What OK would make of the typed value `expr` with the rows' `changes`: the sketch it gives, why
/// the value is refused, and why the rows' changes are. When `driven` names a driven constraint
/// being converted to driving, the scratch session converts it first just like [`super::make_driving`].
fn existing(
    app: &SolveApp,
    sketch_id: Option<u64>,
    param: &str,
    driven: Option<&str>,
    expr: &str,
    changes: &Changes,
    allow_flip: bool,
) -> (Option<Arc<solidcraft_engine::doc::SolvedSketch>>, Option<String>, Option<String>) {
    EXISTING.with(|cell| {
        let mut cell = cell.borrow_mut();
        let current = cell.as_ref().is_some_and(|x| {
            Arc::ptr_eq(&x.doc, &app.session.doc)
                && x.sketch_id == sketch_id
                && x.param == param
                && x.driven.as_deref() == driven
                && x.expr == expr
                && &x.changes == changes
                && x.allow_flip == allow_flip
        });
        if !current {
            let mut scratch = app.session.scratch();
            let rows = if changes.is_empty() {
                Ok(())
            } else {
                let mut batch = json!({"changes": changes});
                if allow_flip {
                    batch["allow_flip"] = json!(true);
                }
                scratch.execute("parameters.change", &batch).map(|_| ()).map_err(|e| shown_error("parameters.change", &e.to_string()))
            };
            let (sketch, error, row_error) = match rows {
                Err(row_error) => (None, None, Some(row_error)),
                Ok(()) => {
                    let target_param = if let Some(constraint) = driven {
                        scratch
                            .execute("sketch.toggle_driven", &json!({"constraint": constraint, "driven": false}))
                            .map_err(|e| shown_error("sketch.toggle_driven", &e.to_string()))
                            .and_then(|_| {
                                scratch
                                    .active_sketch
                                    .or(sketch_id)
                                    .and_then(|sk| scratch.doc.sketch(sk).ok()?.constraints.iter().find(|c| c.id == constraint)?.param.clone())
                                    .ok_or_else(|| "The dimension value is unavailable".to_string())
                            })
                    } else {
                        Ok(param.to_string())
                    };
                    match target_param {
                        Err(e) => (None, Some(e), None),
                        Ok(target_param) => {
                            let expression = crate::length_input::expression(&scratch.doc, expr, kind(&scratch.doc, &target_param));
                            let mut params = json!({"name": target_param, "expression": expression});
                            if allow_flip {
                                params["allow_flip"] = json!(true);
                            }
                            match scratch.execute("parameters.change", &params) {
                                Ok(_) => (
                                    sketch_id.and_then(|id| scratch.world_state().ok()?.sketches.iter().find(|s| s.feature == id).cloned()),
                                    None,
                                    None,
                                ),
                                Err(e) => (None, Some(shown_error("parameters.change", &e.to_string())), None),
                            }
                        }
                    }
                }
            };
            *cell = Some(Existing {
                doc: app.session.doc.clone(),
                sketch_id,
                param: param.to_string(),
                driven: driven.map(str::to_string),
                expr: expr.to_string(),
                changes: changes.clone(),
                allow_flip,
                sketch,
                error,
                row_error,
            });
        }
        cell.as_ref().map(|x| (x.sketch.clone(), x.error.clone(), x.row_error.clone())).unwrap_or_default()
    })
}

/// Evaluation error from the scratch preview of an existing dimension when the inline box has
/// opted into flipping constraints, so a secondary conflict is shown instead of "Flipped constraints".
pub(super) fn existing_preview_error(app: &SolveApp, e: &Edit) -> Option<String> {
    if e.draft.is_some() || e.sheet.is_some() || !e.allow_flip() {
        return None;
    }
    let changes = parameter_changes(&app.session.doc, &e.param, &e.expr, &e.params).unwrap_or_default();
    let (_, error, row_error) = existing(app, e.sketch.or(app.session.active_sketch), &e.param, e.driven.as_deref(), &e.expr, &changes, true);
    error.or(row_error)
}

/// Draw what the open window's value moves in the sketch, in the preview colour, over the sketch
/// as it is. A value OK would refuse shows nothing. Also paints the flipped preview when the
/// inline box has opted into flipping constraints for an existing dimension (including finished
/// sketches edited from the model view).
pub(super) fn paint(app: &SolveApp, painter: &egui::Painter, proj: &Proj) {
    let Some((sketch, param, driven, (expr, changes), allow_flip, draft)) = EDIT.with(|edit| {
        let edit = edit.borrow();
        let e = edit.as_ref()?;
        let allow_flip = e.allow_flip();
        if !shows_window(app, e) && !(e.draft.is_none() && allow_flip) {
            return None;
        }
        let sketch = e.sketch.or(app.session.active_sketch)?;
        let draft = e.draft.as_ref().map(|d| (d.sketch, d.preview.clone(), d.error.is_some()));
        let changes = parameter_changes(&app.session.doc, &e.param, &e.expr, &e.params).unwrap_or_default();
        Some((sketch, e.param.clone(), e.driven.clone(), (e.expr.clone(), changes), allow_flip, draft))
    }) else {
        return;
    };
    let after = match draft {
        Some((id, preview, false)) => preview.sketches.iter().find(|s| s.feature == id).cloned(),
        Some((_, _, true)) => None,
        None => existing(app, Some(sketch), &param, driven.as_deref(), &expr, &changes, allow_flip).0,
    };
    let state = app.session.world_state().ok();
    let changes = after.and_then(|after| crate::preview::sketch_changes(state.as_ref().and_then(|state| state.sketch(sketch)), &after));
    let mut budget = solidcraft_engine::render::SamplingBudget::new(32_768, 65_536);
    let curves = changes.map_or(0, |changes| crate::preview::paint_sketch(&changes, painter, proj, &mut budget, None));
    crate::scenario::publish_count("dimwin:preview_curves", curves as f64);
}

/// Where the window goes: where it already is while it stays open, else under the dimension's
/// text `at` (over it where the view has no room below); always inside the view's free area.
/// `size` is the window's as drawn last frame.
fn place(app: &SolveApp, ctx: &egui::Context, opened: u64, at: Pos2, size: egui::Vec2) -> Pos2 {
    let frame = ctx.cumulative_frame_nr();
    let view = app.viewport.layout.as_ref().map(|layout| layout.drawable).filter(|r| r.is_finite() && r.is_positive());
    ANCHOR.with(|anchor| {
        let mut anchor = anchor.borrow_mut();
        let open = anchor.as_ref().filter(|(open, drawn, _)| *open == opened && drawn.saturating_add(1) >= frame).map(|x| x.2);
        let mut pos = open.unwrap_or_else(|| {
            let gap = Tokens::get().space_12;
            let below = Pos2::new(at.x - size.x * 0.5, at.y + gap);
            if view.is_some_and(|rect| below.y + size.y > rect.bottom()) { Pos2::new(below.x, at.y - gap - size.y) } else { below }
        });
        if let Some(rect) = view {
            pos.x = pos.x.clamp(rect.left(), (rect.right() - size.x).max(rect.left()));
            pos.y = pos.y.clamp(rect.top(), (rect.bottom() - size.y).max(rect.top()));
        }
        *anchor = Some((opened, frame, pos));
        pos
    })
}

/// The check or the cross in `rect`, its icon in colour as the view's own OK and Cancel draw it
/// (`view_confirm`): hover, the pointing hand, its tooltip, and its handle `key` for scenarios and
/// the control channel. True when clicked.
fn button(ui: &mut egui::Ui, rect: Rect, key: &str, tip: &str, icon: &str) -> bool {
    let t = Tokens::get();
    let response = ui.interact(rect, ui.scope_id().with(key), egui::Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, t.control_radius, t.hover);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    crate::icons::paint_icon(ui.painter(), rect.shrink(t.space_4), icon, 1.0);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    crate::scenario::publish_target(key, rect);
    response.backing_on_hover_text(tip).clicked()
}

/// Draw the window for the open edit `e` at its dimension's text `at` (screen) and answer it:
/// `Some(true)` applies it (the check, Enter), `Some(false)` drops it; the second value says
/// whether a new dimension's picks go too (the cross, Esc), as Esc in the box does.
pub(super) fn show(app: &mut SolveApp, ctx: &egui::Context, e: &mut Edit, at: Pos2) -> (Option<bool>, bool) {
    let t = Tokens::get();
    let id = egui::Id::unique("sc_dim_edit");
    let area = egui::Id::unique(AREA);
    let (kind, error, row_error) = match &e.draft {
        Some(draft) => (kind(&draft.preview_doc, &e.param), draft.error.clone(), None),
        None => {
            let changes = parameter_changes(&app.session.doc, &e.param, &e.expr, &e.params).unwrap_or_default();
            let (_, error, row_error) =
                existing(app, e.sketch.or(app.session.active_sketch), &e.param, e.driven.as_deref(), &e.expr, &changes, e.allow_flip());
            (kind(&app.session.doc, &e.param), error, row_error)
        }
    };
    if e.draft.is_some() {
        super::sync_draft_flip(e);
    } else if !e.allow_flip() {
        e.flip = error.as_deref().or(row_error.as_deref()).and_then(super::flip_offer);
    }
    // A new dimension's value has no parameter rows: its parameter does not exist yet. Nor has a
    // drawing's text: it is not an expression.
    let rows = if e.draft.is_none() && e.sheet.is_none() { parameter_rows(&app.session.doc, &e.param, &e.expr) } else { Vec::new() };
    let (step_mm, step_deg) = steps(app);
    let unit = crate::length_input::unit(&app.session.doc).to_string();
    let step = |text: &str, steps: f64| stepped(text, steps, kind, &unit, step_mm, step_deg);
    let step_text = if kind == Kind::Angle {
        format!("{:.*}°", usize::from(app.preferences.angle_decimals), step_deg)
    } else {
        crate::prefs::format_length(step_mm, &app.session.doc.units, app.preferences.length_decimals)
    };
    let prefix = super::radial_prefix(app, e);
    let last = ctx.memory(|m| m.area_rect(area));
    let arrows = 2.0 * (t.form_close_size - t.space_4) + t.space_2;
    let width = window_width(ctx, &e.expr, !rows.is_empty(), arrows, prefix.is_some());
    let guess = egui::vec2(width + t.space_6 * 2.0, t.control_height * 2.0 + t.space_6 * 3.0);
    let anchor = place(app, ctx, e.opened, at, last.map_or(guess, |r| r.size()));
    super::own_moved(ctx, e.opened);
    super::note_shown(ctx);
    // A click on the window (an arrow) takes the keyboard from its field, as any click away does;
    // the field takes it back instead of closing.
    let on_window = ctx.input(|i| {
        (i.pointer.any_pressed() || i.pointer.any_click()) && i.pointer.interact_pos().is_some_and(|p| last.is_some_and(|r| r.contains(p)))
    });
    let mut answer: Option<bool> = None;
    let mut escaped = false;
    let mut by = 0.0;
    let mut grabbed = false;
    Container::new(ctx, Surface::Canvas).area(area).fixed_pos(anchor).order(egui::Order::Foreground).show(ctx, |ui| {
        Container::popup_frame(ui.style()).fill(t.dialog_body).inner_margin(t.space_6).show(ui, |ui| {
            crate::ui_kit::scope(ui, |ui| {
                ui.set_width(width);
                // The parameter's name, then the check and the cross.
                let (title, _) = ui.allocate_exact_size(egui::vec2(width, t.control_height), egui::Sense::hover());
                let name = tr!("dialog.dimension_name", name = &e.param);
                ui.scope_builder(egui::UiBuilder::new().max_rect(title).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                    crate::ui_kit::text(ui, &name, crate::ui_kit::Text::Inline).backing_on_hover_text(tr!("dialog.dimension_insert_hint"));
                });
                let side = t.control_height;
                let cancel = Rect::from_min_size(egui::pos2(title.right() - side, title.top()), egui::vec2(side, side));
                let ok = cancel.translate(egui::vec2(-(side + t.space_2), 0.0));
                // Short of the check and the cross, which keep their clicks.
                let (dragged, held) = super::grip(ui, title.with_max_x(ok.left() - t.space_2));
                if dragged != egui::Vec2::ZERO {
                    ANCHOR.with(|a| {
                        if let Some(open) = a.borrow_mut().as_mut() {
                            open.2 += dragged;
                        }
                    });
                }
                grabbed = held;
                if button(ui, ok, "dimwin:ok", tr!("ui.heading_ok"), "finish") {
                    answer = Some(true);
                }
                if button(ui, cancel, "dimwin:cancel", tr!("ui.cancel"), "close") {
                    answer = Some(false);
                    escaped = true;
                }
                // The whole value is selected before the field reads its state, every frame until the
                // person takes it over, so the first key replaces it (#25905, as in the in-viewport
                // box, #11204): only on the first frame was not enough, since a frame without the
                // keyboard collapses the field's selection to its caret.
                if !e.owned {
                    select_all(ctx, id, e);
                    e.owned = ui.memory(|m| m.has_focus(id))
                        && ui.input(|i| i.events.iter().any(|ev| matches!(ev, egui::Event::Key { pressed: true, .. })));
                }
                // The value, with its arrows at its right (the kit's own up and down arrows).
                let (row, _) = ui.allocate_exact_size(egui::vec2(width, t.control_height), egui::Sense::hover());
                let (r, up, down) = ui
                    .scope_builder(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                        ui.spacing_mut().item_spacing.x = t.space_2;
                        let prefix_w = if let Some(prefix) = prefix {
                            let mark = crate::ui_kit::text(ui, prefix, crate::ui_kit::Text::Inline);
                            crate::scenario::publish_target("dimwin:radial_prefix", mark.rect);
                            mark.rect.width() + t.space_2
                        } else {
                            0.0
                        };
                        let field = egui::vec2((row.width() - prefix_w - arrows - t.space_2).max(t.space_24), t.control_height);
                        let r = ui.allocate_ui(field, |ui| crate::ui_kit::cell_editor(ui, id, &mut e.expr, "", false)).inner;
                        crate::scenario::publish_target("dimwin:value", r.rect);
                        if r.has_focus() {
                            e.selection = egui::TextEdit::load_state(ctx, id).and_then(|s| s.cursor.char_range());
                        }
                        let completed = crate::expression_complete::complete(ui, &r, &mut e.expr);
                        if completed {
                            e.selection = egui::TextEdit::load_state(ctx, id).and_then(|s| s.cursor.char_range());
                        }
                        if r.changed() || completed {
                            e.create_variable = None;
                            super::clear_flip(e);
                        }
                        // What is typed or completed is the person's own caret from here on.
                        e.owned |= r.changed() || completed;
                        let can_step = step(&e.expr, 1.0).is_some();
                        let tip = |id: &str| {
                            if can_step {
                                solidcraft_ui_text::format(id, &[("step", &step_text)])
                            } else {
                                tr!("dialog.dimension_step_expression").to_string()
                            }
                        };
                        let up = crate::ui_kit::compact_button(ui, crate::ui_kit::MOVE_UP, &tip("dialog.dimension_step_up"), can_step, false);
                        crate::scenario::publish_target("dimwin:up", up.rect);
                        let down = crate::ui_kit::compact_button(ui, crate::ui_kit::MOVE_DOWN, &tip("dialog.dimension_step_down"), can_step, false);
                        crate::scenario::publish_target("dimwin:down", down.rect);
                        crate::value_step::note_step_button(ctx, up.rect);
                        crate::value_step::note_step_button(ctx, down.rect);
                        (r, up.clicked(), down.clicked())
                    })
                    .inner;
                // A press into the field puts the caret where it landed, so typing goes there.
                e.owned |= r.hovered() && ui.input(|i| i.pointer.any_pressed());
                // A click steps as Up or Down with the same keys held does.
                let click = crate::value_step::click_tenths(ui.ctx()).unwrap_or(0) as f64 / 10.0;
                if up {
                    by += click;
                }
                if down {
                    by -= click;
                }
                // Up/Down in the field and the wheel over it or its arrows step too.
                if r.has_focus() {
                    let fine = crate::value_step::fine_key(ctx);
                    by += ui.input(|i| crate::value_step::key_tenths(i, fine)) as f64 / 10.0;
                }
                let wheel = id.with("dimwin_wheel");
                // The dimension window also steps while the wheel setting is off.
                let wheel_over = if crate::value_step::focused_only(ctx) {
                    crate::value_step::note_wheel_target(ctx, r.id, r.rect);
                    r.has_focus() && r.hovered()
                } else {
                    ui.rect_contains_pointer(row)
                };
                if wheel_over {
                    by += crate::value_step::wheel_tenths(ui, wheel) as f64 / 10.0;
                    crate::navigation::claim_wheel(ui.ctx());
                } else {
                    ui.data_mut(|d| d.remove::<f32>(wheel));
                }
                super::taper_hint(ui, app, e);
                let flip_msg = e.flip.as_ref().map(super::flip_warning_text);
                if let Some(error) = e.create_variable.as_ref().map(|offer| offer.error.as_str()).or(error.as_deref()).or(flip_msg.as_deref()) {
                    crate::ui_kit::text(ui, error, crate::ui_kit::Text::Report("dimension_error", true));
                }
                let create = super::create_variable_button(ui, e.create_variable.as_ref());
                let (flip_clicked, on_flip_button) = super::flip_constraints_button(ui, e.flip.as_ref());
                if flip_clicked {
                    super::toggle_flip(app, e);
                }
                // The user parameters the value names, each in its own field (#16319).
                let params_before = e.params.clone();
                let row_state = parameter_fields(app, ui, id, width, e, &rows, row_error.is_some());
                if e.params != params_before {
                    super::clear_flip(e);
                }
                if !rows.is_empty() {
                    crate::ui_kit::text(ui, tr!("dialog.dimension_parameters_note"), crate::ui_kit::Text::Note("dimension_parameters_note"));
                }
                if let Some(error) = &row_error {
                    crate::ui_kit::text(ui, error, crate::ui_kit::Text::Report("dimension_parameter_error", true));
                }
                // A click on a row's field gives it the keyboard; the value field does not take it back.
                let on_row =
                    ctx.input(|i| i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|p| row_state.rects.iter().any(|r| r.contains(p))));
                let in_row = row_state.focused || on_row;
                let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                let left = r.lost_focus() || row_state.lost;
                let pointer_pos = ui.input(|i| i.pointer.interact_pos());
                let in_viewport = pointer_pos.is_some_and(|p| {
                    app.viewport.rect.is_none_or(|view| view.contains(p)) && !crate::shell::covered(app, p) && !super::over_orientation_control(p)
                });
                let left_click_outside = !on_window && in_viewport && ui.input(|i| i.pointer.primary_pressed() || i.pointer.primary_clicked());
                let press_on_reference = ui.input(|i| i.pointer.primary_pressed())
                    && pointer_pos.is_some_and(|p| super::hit_while_editing_active(p, &e.param, e.sketch.is_some()).is_some());
                let lost_or_outside_press =
                    left || (e.live.is_none() && (r.has_focus() || row_state.focused) && in_viewport && ui.input(|i| i.pointer.primary_pressed()));
                let field = if left && enter {
                    Some(true)
                } else if super::MENU_OVER_PLACEMENT.get() || (in_row && !left_click_outside) {
                    None
                } else if crate::ui_kit::typed_left(ui.ctx()) {
                    // A save takes what was typed, as a click outside does.
                    if e.live.is_none() && (e.owned || !e.params.is_empty()) {
                        Some(true)
                    } else {
                        r.request_focus();
                        None
                    }
                } else if e.fresh > 0
                    || on_window
                    || on_flip_button
                    || flip_clicked
                    || grabbed
                    || by != 0.0
                    || (lost_or_outside_press && press_on_reference)
                    || (left && pointer_pos.is_some_and(super::over_orientation_control))
                {
                    if !r.has_focus() {
                        r.request_focus();
                    }
                    None
                } else if e.live.is_none() && lost_or_outside_press && left_click_outside {
                    if !ui.input(|i| i.pointer.primary_clicked()) {
                        super::CONSUMED_OUTSIDE_PRESS.set(Some(ui.ctx().viewport_id()));
                    }
                    Some(true)
                } else if left && !r.has_focus() {
                    Some(false)
                } else {
                    None
                };
                answer = answer.or(field);
                if create && let Some(offer) = e.create_variable.take() {
                    e.expr = offer.definition;
                    e.owned = true;
                    e.typed = true;
                    answer = Some(true);
                }
                // Esc with the view's menu open over the placement closes only the menu.
                if !super::MENU_OVER_PLACEMENT.get() && ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    answer = Some(false);
                    escaped = true;
                }
            });
        });
    });
    if let Some(rect) = ctx.memory(|m| m.area_rect(area)) {
        crate::scenario::publish_rect("dimwin", rect);
    }
    if by != 0.0
        && answer.is_none()
        && let Some(stepped) = step(&e.expr, by)
    {
        e.expr = stepped;
        e.create_variable = None;
        super::clear_flip(e);
        // The whole new value is selected, so typing replaces it.
        select_all(ctx, id, e);
        ctx.request_repaint();
    }
    if answer.is_some() {
        forget();
    }
    (answer, escaped)
}

/// The window's inner width. With parameter rows under the value it widens, up to twice its
/// usual width, so the value's whole expression shows instead of scrolling; without rows it
/// keeps its usual width.
fn window_width(ctx: &egui::Context, expr: &str, rows: bool, arrows: f32, has_prefix: bool) -> f32 {
    let t = Tokens::get();
    let usual = t.space_24 * 8.0 + if has_prefix { t.space_12 } else { 0.0 };
    if !rows {
        return usual;
    }
    let font = egui::FontId::monospace(t.font_label);
    let text = ctx.layer_painter(egui::LayerId::background()).layout_no_wrap(expr.to_owned(), font, egui::Color32::PLACEHOLDER).size().x;
    let extra = if has_prefix { t.space_12 } else { 0.0 };
    let needed = text + 2.0 * t.form_inset + t.space_4 + arrows + t.space_2 + extra;
    if needed.is_finite() { needed.ceil().clamp(usual, usual * 2.0) } else { usual }
}

/// How the parameter rows' fields stand this frame.
struct RowState {
    /// One of them has the keyboard.
    focused: bool,
    /// One of them gave it up this frame (Enter, a click elsewhere).
    lost: bool,
    /// Where they are.
    rects: Vec<Rect>,
}

/// One row per user parameter in `rows`, `name = [expression]`, in the expression field the value
/// uses (units, expressions and completion as there). What is typed waits in `e.params` for OK.
fn parameter_fields(app: &SolveApp, ui: &mut egui::Ui, id: egui::Id, width: f32, e: &mut Edit, rows: &[String], invalid: bool) -> RowState {
    let t = Tokens::get();
    let mut state = RowState { focused: false, lost: false, rects: Vec::new() };
    for name in rows {
        let current = app.session.doc.param(name).map(|p| p.expr.clone()).unwrap_or_default();
        let mut text = e.params.get(name).cloned().unwrap_or_else(|| current.clone());
        let field_id = id.with(("param", name.as_str()));
        let (row, _) = ui.allocate_exact_size(egui::vec2(width, t.control_height), egui::Sense::hover());
        let changed = text.trim() != current.trim();
        let r = ui
            .scope_builder(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::left_to_right(egui::Align::Center)), |ui| {
                ui.spacing_mut().item_spacing.x = t.space_4;
                crate::ui_kit::text(ui, &tr!("dialog.dimension_parameter", name = name), crate::ui_kit::Text::Inline);
                let field = egui::vec2(ui.available_width().max(t.space_24), t.control_height);
                let r = ui.allocate_ui(field, |ui| crate::ui_kit::cell_editor(ui, field_id, &mut text, "", invalid && changed)).inner;
                crate::expression_complete::complete(ui, &r, &mut text);
                r
            })
            .inner;
        crate::scenario::publish_target(&format!("dimwin:param:{name}"), r.rect);
        state.focused |= ui.memory(|m| m.has_focus(field_id));
        state.lost |= r.lost_focus();
        state.rects.push(r.rect);
        if text.trim() == current.trim() {
            e.params.remove(name);
        } else {
            e.params.insert(name.clone(), text);
        }
    }
    state
}

/// Select the whole value in the field, so typing replaces it.
fn select_all(ctx: &egui::Context, id: egui::Id, e: &mut Edit) {
    let n = e.expr.chars().count();
    let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
    e.selection = state.cursor.char_range();
    state.store(ctx, id);
}
