//! The prompt that names a driven dimension clicked while a value is typed (#5582). A driven
//! dimension can be used in a value only by its name, so the click asks for one, prefilled with a
//! readable suggestion; the dimension gets the name and the name goes in at the value's caret.
//! The value waits under the prompt, as typed.

use super::{Edit, FRESH, insert_reference, reevaluate, shown_error};
use crate::SolveApp;
use crate::ui_kit::{Container, Surface};
use egui::{Pos2, vec2};
use serde_json::json;
use solidcraft_engine::doc::FeatureKind;
use solidcraft_engine::sketch::ConstraintKind;
use solidcraft_theme::Tokens;
use std::cell::RefCell;

const FIELD: &str = "sc_dim_name";

/// An open name prompt.
#[derive(Clone, Debug)]
pub(super) struct Naming {
    /// The driven dimension's constraint id.
    constraint: String,
    /// The name as typed, prefilled with [`suggestion`].
    name: String,
    /// Why the last name was refused.
    error: Option<String>,
    /// The value's caret and selection when the dimension was clicked: where the name goes.
    selection: Option<egui::text::CCursorRange>,
    /// Frames left in which the field takes the keyboard with the whole name selected, so
    /// typing replaces the suggestion.
    fresh: u8,
    /// Where the dimension was clicked, on the screen: the prompt opens beside it and stays there.
    at: Pos2,
}

impl Naming {
    pub(super) fn new(app: &SolveApp, constraint: String, selection: Option<egui::text::CCursorRange>, at: Pos2) -> Self {
        Self { name: suggestion(app, &constraint), constraint, error: None, selection, fresh: FRESH, at }
    }
}

thread_local! {
    /// The prompt opened from a driven dimension's right-click menu (#28554), with the design tab
    /// and the sketch it was opened in. No value is being typed, so the name goes in nowhere.
    static ALONE: RefCell<Option<((usize, u64), Naming)>> = const { RefCell::new(None) };
}

/// The prompt opened from a driven dimension's menu is open.
pub(super) fn alone() -> bool {
    ALONE.with(|a| a.try_borrow().ok().is_some_and(|a| a.is_some()))
}

/// Close the prompt opened from a driven dimension's menu, naming nothing.
pub(super) fn close_alone() {
    ALONE.with(|a| *a.borrow_mut() = None);
}

/// Ask for the name of the driven dimension `constraint` of the sketch being edited, beside the
/// dimension's text. Nothing opens while a value is being typed: that box has its own prompt.
pub(super) fn open_alone(app: &SolveApp, constraint: &str) {
    let Some(sketch) = app.session.active_sketch else { return };
    if super::editing() {
        return;
    }
    let drawable = app.viewport.layout.as_ref().map(|l| l.drawable).filter(|r| r.is_finite() && r.is_positive());
    let at = super::text_at(constraint).or(drawable.map(|r| r.center())).unwrap_or(Pos2::ZERO);
    let naming = Naming::new(app, constraint.to_string(), None, at);
    ALONE.with(|a| *a.borrow_mut() = Some(((app.docs.active, sketch), naming)));
}

/// Show the prompt opened from a driven dimension's menu. Leaving the sketch closes it.
pub(super) fn show_alone(app: &mut SolveApp, ctx: &egui::Context) {
    // Another design painting (its own window) leaves the prompt as it is: it belongs to the
    // design it was opened in, and goes only when that design leaves the sketch.
    let Some(tab) = ALONE.with(|a| a.borrow().as_ref().map(|(owner, _)| owner.0)) else { return };
    if tab != app.docs.active {
        return;
    }
    let Some((owner, mut naming)) = ALONE.with(|a| a.borrow_mut().take()) else { return };
    if app.session.active_sketch != Some(owner.1) {
        return;
    }
    match draw(app, ctx, &mut naming, None) {
        Some(true) => {
            let name = naming.name.trim().to_string();
            if let Some(why) = not_a_name(&name) {
                naming.error = Some(why);
            } else {
                match app.run("sketch.toggle_driven", json!({"constraint": naming.constraint, "driven": true, "name": name})) {
                    Ok(_) => return,
                    Err(err) => naming.error = Some(shown_error("sketch.toggle_driven", &err)),
                }
            }
        }
        Some(false) => return,
        None => {}
    }
    ALONE.with(|a| *a.borrow_mut() = Some((owner, naming)));
}

/// A readable name for the driven dimension `constraint` of the sketch being edited: the sketch's
/// name and what the dimension measures (`sketch1_length`), numbered when that is taken.
pub(super) fn suggestion(app: &SolveApp, constraint: &str) -> String {
    app.session.doc.free_param_name(&readable(app, kind_of(app, constraint).as_ref()))
}

/// The kind of the constraint `id` of the sketch being edited.
fn kind_of(app: &SolveApp, id: &str) -> Option<ConstraintKind> {
    let sk = app.session.doc.sketch(app.session.active_sketch?).ok()?;
    sk.constraints.iter().find(|c| c.id == id).map(|c| c.kind.clone())
}

/// The sketch's name and what a dimension of `kind` measures, not numbered. With the Dimension
/// tool's Start names with sketch_ on, that comes first where the name has no `sketch` of its own.
fn readable(app: &SolveApp, kind: Option<&ConstraintKind>) -> String {
    let sketch = app.session.active_sketch.and_then(|id| app.session.doc.feature(id)).filter(|f| matches!(f.kind, FeatureKind::Sketch { .. }));
    let measures = kind.map_or("dimension", measures);
    let name = match sketch.map(|f| identifier(&f.name)).filter(|s| !s.is_empty()) {
        Some(sketch) => format!("{sketch}_{measures}"),
        None => measures.to_string(),
    };
    let prefs = &app.preferences;
    if prefs.driven_dimension_auto_names && prefs.driven_dimension_name_prefix && !name.starts_with("sketch") {
        return format!("sketch_{name}");
    }
    name
}

/// Most numbers tried for a name nobody is asked about.
const NAMES_TRIED: usize = 10_000;

/// The name a driven dimension of `kind` in the sketch being edited gets without a prompt, while
/// the Dimension tool's Auto-name driven dimensions is on: the one the prompt suggests.
/// Nobody sees it first, so it is not one an expression still uses though its dimension is
/// deleted: that would silently take the new dimension's value. `None` when the option is off,
/// where a dimension defines no parameter (a sheet's sketch, an annotation plane), and when the
/// sketch's name makes no parameter name.
pub(super) fn automatic(app: &SolveApp, kind: Option<&ConstraintKind>) -> Option<String> {
    let doc = &app.session.doc;
    let sketch = app.session.active_sketch.and_then(|id| doc.feature(id));
    if !app.preferences.driven_dimension_auto_names || app.session.sheet_sketching() || sketch.is_none() {
        return None;
    }
    let base = readable(app, kind);
    if doc.flat_parameter_name_problem(&base).is_some() {
        return None;
    }
    (1..=NAMES_TRIED)
        .map(|n| if n == 1 { base.clone() } else { format!("{base}{n}") })
        .find(|name| doc.free_param_name(name) == *name && doc.param_users(name).is_empty())
}

/// Name the clicked driven dimension `constraint` without asking and insert the name. `false` when
/// the prompt has to ask: the option is off, or there is no name to give it.
pub(super) fn name_at_once(
    app: &mut SolveApp,
    ctx: &egui::Context,
    e: &mut Edit,
    constraint: &str,
    selection: Option<egui::text::CCursorRange>,
) -> bool {
    let Some(name) = automatic(app, kind_of(app, constraint).as_ref()) else { return false };
    match app.run("sketch.toggle_driven", json!({"constraint": constraint, "driven": true, "name": name})) {
        Ok(_) => insert_name(app, ctx, e, &name, selection),
        Err(err) => app.set_status(shown_error("sketch.toggle_driven", &err), true),
    }
    true
}

/// What a dimension measures, as a word for a name.
fn measures(kind: &ConstraintKind) -> &'static str {
    use ConstraintKind::*;
    match kind {
        DistanceX { .. } => "width",
        DistanceY { .. } => "height",
        Length { .. } => "length",
        SlotOverallLength { .. } => "slot_length",
        ArcLength { .. } => "arc_length",
        Radius { .. } => "radius",
        Diameter { .. } | LinearDiameter { .. } => "diameter",
        Angle { .. } | LineAngle { .. } => "angle",
        ArcSweep { .. } => "sweep",
        OffsetDistance { .. } => "offset",
        _ => "distance",
    }
}

/// `text` as a parameter name: lower-case ASCII letters, digits and single underscores, starting
/// with a letter; empty when nothing of it is left.
fn identifier(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if c.is_ascii_alphanumeric() {
            if out.is_empty() && c.is_ascii_digit() {
                continue;
            }
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_end_matches('_').to_string()
}

/// Draw the prompt beside the clicked dimension. Enter or OK names the dimension and inserts the
/// name; Esc or Cancel goes back to the value without it. A refused name keeps the prompt, with why.
pub(super) fn show(app: &mut SolveApp, ctx: &egui::Context, e: &mut Edit) {
    let param = e.param.clone();
    let Some(naming) = e.naming.as_mut() else { return };
    match draw(app, ctx, naming, Some(&param)) {
        Some(true) => accept(app, ctx, e),
        Some(false) => back(e),
        None => {}
    }
}

/// Draw the prompt and give its answer: `true` for OK or Enter, `false` for Cancel or Esc.
/// `param` is the value the name goes into, named in the note; `None` when it goes in nowhere.
fn draw(app: &SolveApp, ctx: &egui::Context, naming: &mut Naming, param: Option<&str>) -> Option<bool> {
    let t = Tokens::get();
    let id = egui::Id::unique(FIELD);
    let area = egui::Id::unique("sc_dim_name_area");
    let drawable = app.viewport.layout.as_ref().map(|l| l.drawable).filter(|r| r.is_finite() && r.is_positive());
    let width = drawable.map_or(240.0, |rect| (rect.width() - 8.0).clamp(24.0, 240.0));
    let drawn = ctx.memory(|m| m.area_rect(area)).map(|r| r.size()).filter(|s| s.is_finite());
    let size = drawn.map_or(vec2(width, super::EDIT_HEIGHT), |s| s.max(vec2(width, super::EDIT_HEIGHT)));
    let anchor = super::edit_anchor(naming.at, drawable, size);
    let mut answer: Option<bool> = None;
    Container::new(ctx, Surface::Canvas).area(area).fixed_pos(anchor).order(egui::Order::Foreground).show(ctx, |ui| {
        let frame = Container::popup_frame(ui.style()).fill(t.dialog_body).inner_margin(t.space_4);
        Container::show_backing(ui, frame, |ui| {
            crate::ui_kit::scope(ui, |ui| {
                ui.set_max_width(width);
                crate::ui_kit::text(ui, tr!("dialog.dimension_name_driven"), crate::ui_kit::Text::Inline);
                if naming.fresh > 0 {
                    let n = naming.name.chars().count();
                    let mut s = egui::text_edit::TextEditState::load(ctx, id).unwrap_or_default();
                    s.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
                    s.store(ctx, id);
                }
                let r = crate::ui_kit::cell_editor(ui, id, &mut naming.name, "", naming.error.is_some());
                crate::scenario::publish_target("dimname:field", r.rect);
                if naming.fresh > 0 {
                    naming.fresh -= 1;
                    r.request_focus();
                }
                if r.changed() {
                    naming.error = None;
                }
                if let Some(error) = &naming.error {
                    crate::ui_kit::text(ui, error, crate::ui_kit::Text::Report("dimension_name_error", true));
                }
                if let Some(param) = param {
                    crate::ui_kit::text(
                        ui,
                        &tr!("dialog.dimension_name_driven_note", param = param),
                        crate::ui_kit::Text::Note("dimension_name_driven_note"),
                    );
                }
                ui.horizontal(|ui| {
                    let ok = crate::ui_kit::button(ui, tr!("ui.heading_ok"), crate::ui_kit::Button::Primary);
                    crate::scenario::publish_target("dimname:ok", ok.rect);
                    let cancel = crate::ui_kit::button(ui, tr!("ui.cancel"), crate::ui_kit::Button::Normal);
                    crate::scenario::publish_target("dimname:cancel", cancel.rect);
                    if ok.clicked() {
                        answer = Some(true);
                    } else if cancel.clicked() {
                        answer = Some(false);
                    }
                });
                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    answer = Some(true);
                } else if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    answer = Some(false);
                } else if answer.is_none() && naming.fresh == 0 && !r.has_focus() {
                    // A click elsewhere in the prompt takes the keyboard; the field takes it back.
                    r.request_focus();
                }
            });
        });
    });
    answer
}

/// Why `typed` cannot be a name at all: nothing is typed, or it is a value such as `38` or `38 mm`,
/// typed to set the dimension's size (#35213). The second says how the dimension takes a value.
fn not_a_name(typed: &str) -> Option<String> {
    if typed.is_empty() {
        return Some(tr!("dialog.dimension_name_driven_empty").to_string());
    }
    let toggle = "sketch.toggle_driven";
    solidcraft_engine::doc::expr::is_literal(typed).then(|| {
        let command = solidcraft_ui_text::tr_command(toggle, crate::command_label(toggle));
        tr!("dialog.dimension_name_driven_value", value = typed, command = command).to_string()
    })
}

/// Name the dimension as typed and insert the name; a refused name stays in the prompt with why.
fn accept(app: &mut SolveApp, ctx: &egui::Context, e: &mut Edit) {
    let Some(naming) = e.naming.as_mut() else { return };
    let name = naming.name.trim().to_string();
    if let Some(why) = not_a_name(&name) {
        naming.error = Some(why);
        return;
    }
    // The new dimension in the box takes its own name when it is made: not that one.
    if e.draft.is_some() && name == e.param {
        naming.error = Some(tr!("dialog.dimension_name_driven_taken", name = &name).to_string());
        return;
    }
    let result = app.run("sketch.toggle_driven", json!({"constraint": naming.constraint, "driven": true, "name": name}));
    let name = match result {
        Ok(result) => result.get("param").and_then(serde_json::Value::as_str).map_or(name, str::to_string),
        Err(err) => {
            naming.error = Some(shown_error("sketch.toggle_driven", &err));
            return;
        }
    };
    let selection = naming.selection;
    e.naming = None;
    insert_name(app, ctx, e, &name, selection);
}

/// Insert the name a driven dimension just got at the value's caret.
fn insert_name(app: &SolveApp, ctx: &egui::Context, e: &mut Edit, name: &str, selection: Option<egui::text::CCursorRange>) {
    // The new dimension's draft was made on the design before the name: it carries on from the
    // named design, or it would be dropped as made on an older one.
    if let Some(draft) = e.draft.as_mut() {
        draft.baseline = app.session.doc.clone();
    }
    insert_reference(ctx, e, name, selection);
    if let Some(draft) = e.draft.as_mut() {
        let expr = e.expr.clone();
        reevaluate(app, draft, &expr);
    }
    e.fresh = FRESH;
}

/// Close the prompt and give the value its keyboard back, nothing inserted.
fn back(e: &mut Edit) {
    e.naming = None;
    e.fresh = FRESH;
}

#[cfg(test)]
mod tests {
    use super::{automatic, identifier};
    use crate::scenario::Harness;
    use serde_json::json;

    /// A dimension in a sheet's sketch or on an annotation plane defines no parameter: naming one
    /// would refuse the dimension, so the Dimension tool's option gives it no name there.
    #[test]
    fn only_a_model_sketchs_dimension_is_named_automatically() {
        let mut h = Harness::new();
        h.app.run("sketch.create", json!({"plane": "XY"})).unwrap();
        assert_eq!(automatic(&h.app, None), None, "off by default");
        h.app.preferences.driven_dimension_auto_names = true;
        assert_eq!(automatic(&h.app, None).as_deref(), Some("sketch1_dimension"));
        h.app.run("sketch.line", json!({"points": [[0, 0], [9, 0]]})).unwrap();
        h.app.run("sketch.finish", json!({})).unwrap();
        assert_eq!(automatic(&h.app, None), None, "no sketch is being edited");

        h.app.run("solid.box", json!({"length": 80, "width": 40, "height": 30, "body_name": "Box"})).unwrap();
        let plane = h.app.run("annotation.plane.add", json!({"on": {"view": "top"}})).unwrap()["plane"].as_u64().unwrap();
        h.app.run("annotation.begin", json!({"plane": plane})).unwrap();
        assert_eq!(h.app.session.annotation_plane_active(), Some(plane));
        assert_eq!(automatic(&h.app, None), None, "an annotation plane");
        // The same where the plane stands as the sketch being edited.
        h.app.session.active_sketch = Some(plane);
        assert_eq!(automatic(&h.app, None), None, "an annotation plane");
    }

    #[test]
    fn a_sketch_name_becomes_a_parameter_name() {
        assert_eq!(identifier("Sketch1"), "sketch1");
        assert_eq!(identifier("Base plate (top)"), "base_plate_top");
        assert_eq!(identifier("2nd sketch"), "nd_sketch");
        assert_eq!(identifier("Größe"), "gr_e");
        assert_eq!(identifier("—"), "");
    }
}
