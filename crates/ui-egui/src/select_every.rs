//! Select Every Nth Item (#18111): a small window that thins out the selection. Step, start and
//! direction show at once in the view, as the selection they would leave; OK keeps it, Cancel and
//! Esc bring back what was selected. Picking something else closes the window and keeps the pick.

use serde_json::json;
use solidcraft_engine::Sel;

use crate::{SolveApp, ui_kit};

const CMD: &str = "select.every_nth";

/// The open window.
#[derive(Clone)]
pub struct EveryNth {
    /// What was selected when it opened.
    picked: Vec<Sel>,
    /// What it left selected: another selection means the user picked something.
    shown: Vec<Sel>,
    step: String,
    start: String,
    reverse: bool,
    /// Why the values typed select nothing.
    error: Option<String>,
}

/// Open it on the selection, or say that two items are needed.
pub fn open(app: &mut SolveApp) {
    let picked = app.session.selected_items().unwrap_or_default();
    if picked.len() < 2 {
        app.set_status(tr!(app, "ui.every_nth.needs_items").to_string(), true);
        return;
    }
    let mut window = EveryNth { shown: Vec::new(), picked, step: "2".into(), start: "1".into(), reverse: false, error: None };
    apply(app, &mut window);
    app.every_nth = Some(window);
}

/// A field's whole number, parameters and expressions included.
fn number(app: &SolveApp, text: &str) -> Option<f64> {
    app.session.doc.eval(text.trim(), solidcraft_engine::doc::expr::Kind::Unitless).ok()
}

/// Select `items`; the ones a change of the design took away can't be.
fn select(app: &mut SolveApp, items: &[Sel]) {
    if app.session.execute("select.set", &json!({ "items": items })).is_err() {
        app.session.clear_selection();
    }
}

/// Select what the window's values leave of the picks; all of them while a value is refused.
fn apply(app: &mut SolveApp, window: &mut EveryNth) {
    let whole = |text: &str| number(app, text).filter(|x| x.fract() == 0.0 && (1.0..=1e6).contains(x)).map(|x| x as u64);
    let values = whole(&window.step).zip(whole(&window.start));
    select(app, &window.picked);
    window.error = match values {
        Some((step, start)) => app.session.execute(CMD, &json!({"step": step, "start": start, "reverse": window.reverse})).is_err(),
        None => true,
    }
    .then(|| tr!("ui.every_nth.invalid", count = &window.picked.len().to_string()).to_string());
    window.shown = app.session.selection.clone();
}

pub fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut window) = app.every_nth.take() else { return };
    if app.session.selection != window.shown {
        return;
    }
    let count = window.picked.len() as i64;
    let before = (window.step.clone(), window.start.clone(), window.reverse);
    let kept = tr!("ui.every_nth.kept", kept = &window.shown.len().to_string(), count = &count.to_string()).to_string();
    let title = solidcraft_ui_text::tr_command(CMD, "Select Every Nth Item").to_string();
    let (closed, action) = ui_kit::Window::new(egui::Id::unique("sc_every_nth"), "select", &title).show(ctx, window.error.is_none(), |ui| {
        let eval = |text: &str| number(app, text);
        ui_kit::row(ui, tr!(app, "ui.every_nth.step"), |ui| {
            ui_kit::count_field(ui, &mut window.step, &ui_kit::Count { min: 2, max: count, eval: &eval });
        });
        ui_kit::row(ui, tr!(app, "ui.every_nth.start"), |ui| {
            ui_kit::count_field(ui, &mut window.start, &ui_kit::Count { min: 1, max: count, eval: &eval });
        });
        ui_kit::checkbox(ui, tr!(app, "ui.every_nth.reverse"), &mut window.reverse);
        match &window.error {
            Some(error) => ui_kit::text(ui, error, ui_kit::Text::Error("every_nth_invalid")),
            None => ui_kit::text(ui, &kept, ui_kit::Text::Note("every_nth_kept")),
        };
    });
    if action == ui_kit::Action::Ok && window.error.is_none() {
        return;
    }
    if closed || action == ui_kit::Action::Cancel {
        select(app, &window.picked);
        return;
    }
    if before != (window.step.clone(), window.start.clone(), window.reverse) {
        apply(app, &mut window);
        ctx.request_repaint();
    }
    app.every_nth = Some(window);
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};
    use solidcraft_engine::Sel;

    use crate::scenario::Harness;

    /// The block's side faces, picked left, right, front, back: a ring of four.
    fn sides(h: &mut Harness) -> Vec<Sel> {
        let sides = [[0.0, 5.0, 2.5], [20.0, 5.0, 2.5], [10.0, 0.0, 2.5], [10.0, 10.0, 2.5]];
        let items: Vec<Value> = sides.iter().map(|at| json!({"type": "face", "body": "Block", "point": at})).collect();
        h.app.run("select.set", json!({ "items": items })).unwrap();
        h.app.session.selection.clone()
    }

    fn type_into(h: &mut Harness, field: &str, text: &str) {
        h.step(&json!({"click": {"handle": format!("dialog:{field}")}})).unwrap();
        h.step(&json!({"key": "A", "cmd": true})).unwrap();
        h.step(&json!({"text": text})).unwrap();
        h.frames(3);
    }

    /// #18111: what is typed shows at once as the selection, OK keeps it, Cancel brings back what
    /// was selected, and another pick closes the window.
    #[test]
    fn the_window_thins_out_the_selection_as_it_is_typed() {
        let mut h = Harness::new();
        h.app.run("solid.box", json!({"corner": [0, 0, 0], "length": 20, "width": 10, "height": 5, "body_name": "Block"})).unwrap();
        let undo = h.app.session.undo.len();
        let picked = sides(&mut h);
        h.app.start("select.every_nth");
        h.frames(3);
        assert_eq!(h.app.session.selection, [picked[0].clone(), picked[1].clone()], "every other side, from the first one picked");
        assert!(h.widget("2 of 4 stay selected.").is_some());
        type_into(&mut h, "Every", "3");
        assert_eq!(h.app.session.selection, [picked[0].clone(), picked[3].clone()]);
        h.step(&json!({"widget": "Other direction"})).unwrap();
        h.frames(3);
        assert_eq!(h.app.session.selection, [picked[0].clone(), picked[2].clone()]);
        // A start that isn't there: everything stays selected, and OK can't be pressed.
        type_into(&mut h, "Start at", "5");
        assert_eq!(h.app.session.selection, picked);
        h.step(&json!({"click": {"handle": "dialog:cancel"}})).unwrap();
        h.frames(2);
        assert!(h.app.every_nth.is_none());
        assert_eq!(h.app.session.selection, picked);

        h.app.start("select.every_nth");
        h.frames(3);
        type_into(&mut h, "Start at", "2");
        h.step(&json!({"click": {"handle": "dialog:ok"}})).unwrap();
        h.frames(2);
        assert!(h.app.every_nth.is_none());
        assert_eq!(h.app.session.selection, [picked[2].clone(), picked[3].clone()]);

        h.app.start("select.every_nth");
        h.frames(2);
        let one = json!({"items": [{"type": "body", "name": "Block"}]});
        h.app.run("select.set", one).unwrap();
        h.frames(2);
        assert!(h.app.every_nth.is_none());
        assert_eq!(h.app.session.selection, [Sel::Body { name: "Block".into() }]);
        // One item is nothing to thin out.
        h.app.start("select.every_nth");
        assert!(h.app.every_nth.is_none());
        assert_eq!(h.app.session.undo.len(), undo, "selecting is no undo step");
    }
}
