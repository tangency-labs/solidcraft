//! The ways out of a refused value (#44694). When another dimension already sets the size, the
//! box and the window offer them under the refusal: Link the dimensions, or Make the other
//! dimension a reference. Choosing one works it out on a copy (`solidcraft_engine::cmd`): the
//! view shows the sketch it gives, as the window shows a typed value, and the lines under it say
//! what becomes of both expressions and what else uses them. The two dimensions and the
//! constraints that tie them are lit up meanwhile. Nothing reaches the design until it is
//! applied, by one `parameters.change` with its `repair`, so one undo step.

use super::*;
use solidcraft_engine::cmd::{HeldDimension, RepairKind, RepairPreview, RepairRefusal, held_dimension, preview_repair};
use solidcraft_engine::doc::{Document, SolvedSketch};

/// The most users of a value the preview lists by name.
const LISTED: usize = 4;

/// The `parameters.change` a box's value stands for: the parameter and its expression.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Request {
    name: String,
    expression: String,
}

type Tried = Result<RepairPreview, RepairRefusal>;

/// The ways out offered for one refused value.
#[derive(Clone, Debug)]
pub(super) struct Offer {
    /// The design it was refused in.
    doc: Arc<Document>,
    request: Request,
    held: HeldDimension,
    chosen: Option<RepairKind>,
    /// The chosen one, worked out.
    tried: Option<Tried>,
    /// Apply, Enter or the window's check was pressed for the chosen one: a click elsewhere,
    /// which also sends the value, does not make it.
    confirmed: bool,
}

/// What the person pressed under the refusal.
#[derive(Default)]
pub(super) struct Answer {
    pub apply: bool,
    pub cancel: bool,
}

thread_local! {
    /// Where the offer was drawn last and for which opening of the box: a press there keeps the box.
    static AT: std::cell::Cell<Option<(u64, Rect)>> = const { std::cell::Cell::new(None) };
    /// The last value refused for another reason: nothing to offer, so it is not tried each frame.
    static NONE: RefCell<Option<(Arc<Document>, Request)>> = const { RefCell::new(None) };
}

/// The one change the edit `e` stands for. None for a dimension being made, a sheet's text, a
/// driven dimension, or several values at once.
fn request(app: &SolveApp, e: &Edit) -> Option<Request> {
    if e.draft.is_some() || e.sheet.is_some() || e.driven.is_some() {
        return None;
    }
    let doc = &app.session.doc;
    if let Some(changes) = window::parameter_changes(doc, &e.param, &e.expr, &e.params) {
        // A parameter row alone (`width = 65` for a value that reads `width`).
        let same_value = doc.param(&e.param).is_some_and(|p| p.expr.trim() == e.expr.trim());
        let mut rows = changes.into_iter();
        return match (same_value, rows.next(), rows.next()) {
            (true, Some((name, value)), None) => Some(Request { name, expression: value.as_str()?.to_string() }),
            _ => None,
        };
    }
    let change = value_change(app, &e.param, &e.expr);
    Some(Request { name: e.param.clone(), expression: change["expression"].as_str()?.to_string() })
}

/// Offer the ways out of the refusal of `e`'s value, when one other dimension is in the way. The
/// ones already offered stay while the value and the design are the same; otherwise the value is
/// tried again, so a sketch that changed meanwhile is never repaired by what was shown before.
pub(super) fn offer(app: &SolveApp, e: &mut Edit) {
    let Some(request) = request(app, e) else {
        e.repair = None;
        return;
    };
    if let Some(o) = e.repair.as_mut().filter(|o| Arc::ptr_eq(&o.doc, &app.session.doc) && o.request == request) {
        o.confirmed = false;
        return;
    }
    e.repair = None;
    let known = |none: &Option<(Arc<Document>, Request)>| none.as_ref().is_some_and(|(doc, r)| Arc::ptr_eq(doc, &app.session.doc) && *r == request);
    if NONE.with(|none| known(&none.borrow())) {
        return;
    }
    let held = held_dimension(&app.session, &request.name, &request.expression);
    if held.is_none() {
        NONE.with(|none| *none.borrow_mut() = Some((app.session.doc.clone(), request.clone())));
    }
    e.repair = held.map(|held| Offer { doc: app.session.doc.clone(), request, held, chosen: None, tried: None, confirmed: false });
}

/// Drop an offer the value or the design has moved on from. One the design has moved on from is
/// worked out again.
pub(super) fn refresh(app: &SolveApp, e: &mut Edit) {
    let Some(o) = &e.repair else { return };
    if request(app, e).as_ref() != Some(&o.request) {
        e.repair = None;
    } else if !Arc::ptr_eq(&o.doc, &app.session.doc) {
        offer(app, e);
    }
}

/// Take the chosen way out, if it can be made. True: it goes with the value.
pub(super) fn confirm(e: &mut Edit) -> bool {
    let Some(o) = e.repair.as_mut() else { return false };
    o.confirmed = matches!(o.tried, Some(Ok(_)));
    o.confirmed
}

/// The `parameters.change` of a confirmed way out. The command checks it against the design as it
/// is when it runs.
pub(super) fn change(e: &Edit) -> Option<serde_json::Value> {
    let o = e.repair.as_ref().filter(|o| o.confirmed)?;
    let repair = json!({"dimension": o.held.by.param, "how": o.chosen?});
    Some(json!({"name": o.request.name, "expression": o.request.expression, "repair": repair}))
}

/// The sketch the chosen way out gives, by its feature id, to draw over the sketch as it is.
pub(super) fn previewed() -> Option<(u64, Arc<SolvedSketch>)> {
    EDIT.with(|e| {
        let e = e.try_borrow().ok()?;
        let o = e.as_ref()?.repair.as_ref()?;
        let shown = o.tried.as_ref()?.as_ref().ok()?;
        Some((o.held.sketch, shown.sketch.clone()?))
    })
}

/// The dimensions and constraints of the open offer (ids), which the view lights up.
pub(crate) fn involved() -> Vec<String> {
    EDIT.with(|e| {
        let Ok(e) = e.try_borrow() else { return Vec::new() };
        let Some(o) = e.as_ref().and_then(|e| e.repair.as_ref()) else { return Vec::new() };
        o.held.changed.iter().chain([&o.held.by]).map(|d| d.constraint.clone()).chain(o.held.through.iter().cloned()).collect()
    })
}

/// A press at the pointer is on the open offer, so the box keeps the keyboard.
pub(super) fn pressed(ui: &egui::Ui, opened: u64) -> bool {
    AT.get().is_some_and(|(at, rect)| {
        at == opened
            && ui.input(|i| {
                (i.pointer.any_down() || i.pointer.any_released())
                    && [i.pointer.press_origin(), i.pointer.interact_pos()].iter().flatten().any(|p| rect.contains(*p))
            })
    })
}

/// The width the offer needs for its choices to read whole. 0 without one.
pub(super) fn width(ctx: &egui::Context, e: &Edit) -> f32 {
    if e.repair.is_none() {
        return 0.0;
    }
    let t = Tokens::get();
    let painter = ctx.layer_painter(egui::LayerId::background());
    let text = |label: &str| painter.layout_no_wrap(label.to_owned(), FontId::proportional(t.font_body), egui::Color32::PLACEHOLDER).size().x;
    let widest = text(tr!("dialog.dimension_repair_link")).max(text(tr!("dialog.dimension_repair_reference")));
    (widest + 2.0 * t.space_12).ceil().min(t.space_24 * 16.0)
}

fn why(refusal: &RepairRefusal) -> String {
    match refusal {
        RepairRefusal::Changed { param } => tr!("dialog.dimension_repair_changed", param = param),
        RepairRefusal::Formula { param, formula } => tr!("dialog.dimension_repair_formula", param = param, formula = formula),
        RepairRefusal::Configured { param } => tr!("dialog.dimension_repair_configured", param = param),
        RepairRefusal::Circular { param } => tr!("dialog.dimension_repair_circular", param = param),
        RepairRefusal::Unequal { param } => tr!("dialog.dimension_repair_unequal", param = param),
        RepairRefusal::StillHeld { param } => tr!("dialog.dimension_repair_still_held", param = param),
        RepairRefusal::Other(text) => shown_error("parameters.change", text),
    }
}

/// `names`, the first few and how many more there are.
fn listed(names: &[String]) -> String {
    let mut text = names.iter().take(LISTED).cloned().collect::<Vec<_>>().join(", ");
    if names.len() > LISTED {
        text = tr!("dialog.dimension_repair_more", names = &text, count = &(names.len() - LISTED).to_string());
    }
    text
}

/// What the chosen way out does, a line for each expression and for what else uses the values.
fn lines(o: &Offer, shown: &RepairPreview) -> Vec<String> {
    let mut lines: Vec<String> = shown
        .expressions
        .iter()
        .map(|c| match &c.after {
            Some(after) => tr!("dialog.dimension_repair_expression", name = &c.name, before = &c.before, after = after),
            None => tr!("dialog.dimension_repair_measures", name = &c.name, before = &c.before),
        })
        .collect();
    if !shown.readers.is_empty() {
        lines.push(tr!("dialog.dimension_repair_readers", name = &o.held.by.param, users = &listed(&shown.readers)));
    }
    if !shown.features.is_empty() {
        lines.push(tr!("dialog.dimension_repair_features", features = &listed(&shown.features)));
    }
    lines
}

/// Draw the offer under the refused value. `buttons`: with Apply and Cancel, for the box, which
/// has none of its own as the window has.
pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, e: &mut Edit, buttons: bool) -> Answer {
    let mut answer = Answer::default();
    let opened = e.opened;
    let Some(o) = e.repair.as_mut() else {
        AT.set(None);
        return answer;
    };
    let area = ui.scope(|ui| {
        let other = &o.held.by.param;
        crate::ui_kit::text(ui, &tr!("dialog.dimension_held", other = other), crate::ui_kit::Text::Report("dimension_held", true));
        for (kind, key, label) in [
            (RepairKind::Link, "dim:repair:link", tr!("dialog.dimension_repair_link")),
            (RepairKind::Reference, "dim:repair:reference", tr!("dialog.dimension_repair_reference")),
        ] {
            let style = if o.chosen == Some(kind) { crate::ui_kit::Button::SmallSelected } else { crate::ui_kit::Button::Small };
            let response = crate::ui_kit::button(ui, label, style);
            crate::scenario::publish_target(key, response.rect);
            if response.clicked() && o.chosen != Some(kind) {
                o.chosen = Some(kind);
                o.tried = Some(preview_repair(&app.session, &o.request.name, &o.request.expression, &o.held, kind));
                ui.ctx().request_repaint();
            }
        }
        match &o.tried {
            Some(Ok(shown)) => {
                crate::ui_kit::text(ui, &lines(o, shown).join("\n"), crate::ui_kit::Text::Note("dimension_repair"));
            }
            Some(Err(refusal)) => {
                crate::ui_kit::text(ui, &why(refusal), crate::ui_kit::Text::Report("dimension_repair_refused", true));
            }
            None => {}
        }
        if buttons {
            ui.horizontal(|ui| {
                let ready = matches!(o.tried, Some(Ok(_)));
                let apply = crate::ui_kit::button(ui, tr!("ui.apply"), crate::ui_kit::Button::Enabled(ready));
                crate::scenario::publish_target("dim:repair:apply", apply.rect);
                answer.apply = ready && apply.clicked();
                let cancel = crate::ui_kit::button(ui, tr!("ui.cancel"), crate::ui_kit::Button::Enabled(true));
                crate::scenario::publish_target("dim:repair:cancel", cancel.rect);
                answer.cancel = cancel.clicked();
            });
        }
    });
    AT.set(Some((opened, area.response.rect)));
    answer
}
