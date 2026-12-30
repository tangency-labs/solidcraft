//! Replace a saved face or edge from its feature menu. The window leaves the view available
//! for picking. A preview is valid only for the choices and document it was computed from.

use std::collections::BTreeSet;
use std::sync::{Arc, mpsc};

use serde_json::{Value, json};
use solidcraft_engine::doc::Document;
use solidcraft_engine::schema::edit::ReferencePick;
use solidcraft_engine::{Sel, Session};

use crate::{SolveApp, ui_kit};

const COMMAND: &str = "timeline.replace_reference";

struct Row {
    feature: u64,
    label: String,
    pick: ReferencePick,
    lost: bool,
    target: Option<Value>,
    users: Vec<(u64, String, bool)>,
    uses: Vec<(u64, &'static str, usize)>,
}

enum Report {
    Inputs(Vec<Row>),
    Preview(Value),
}

pub(crate) struct Editor {
    doc: Arc<Document>,
    session: u64,
    component: u64,
    rows: Vec<Row>,
    active: usize,
    waiting: Option<mpsc::Receiver<Result<Report, String>>>,
    preview: Option<Value>,
    error: Option<String>,
}

fn occurrence_active(s: &Session) -> bool {
    s.active_occurrence_path.as_ref().is_some_and(|path| !path.is_empty())
}

/// Replace Reference, in the submenu Modify that a face's menu has too. `one` is the menu's
/// one-feature rule: with several selected the submenu and its row are off.
pub(crate) fn menu(app: &SolveApp, id: u64, one: impl Fn(ui_kit::Item) -> ui_kit::Item) -> Option<ui_kit::Item> {
    app.session.has_reference_inputs(id).then(|| {
        let replace = ui_kit::Item::action("ui.replaceReference", tr!("cmd.timeline.replace_reference"), "edit")
            .with(json!({ "feature": id }))
            .off_because(occurrence_active(&app.session).then(|| tr!("ui.reference.definition").to_string()));
        one(ui_kit::Item::submenu("ui.menu.modify", tr!("ui.menu.modify"), "edit", vec![one(replace)]))
    })
}

fn inputs(s: &mut Session, id: u64) -> Result<Report, String> {
    let mut rows = Vec::new();
    let mut ids = vec![id];
    ids.extend(s.doc.features.iter().filter_map(|f| {
        (f.id != id && f.component == s.active_component && !f.suppressed && s.model.result(f.id).is_some_and(|r| r.error.is_some())).then_some(f.id)
    }));
    for feature in ids {
        let picks = s.reference_inputs(feature);
        if picks.is_empty() {
            continue;
        }
        let info = s.execute("timeline.inspect", &json!({ "feature": feature })).map_err(|why| why.to_string())?;
        let label = info["name"].as_str().unwrap_or_default();
        for pick in picks {
            let lost = info["lost_references"]
                .as_array()
                .is_some_and(|list| list.iter().any(|r| r["input"] == pick.input && r["index"].as_u64() == Some(pick.index as u64)));
            if feature == id || lost {
                rows.push(Row { feature, label: label.to_owned(), pick, lost, target: None, users: Vec::new(), uses: Vec::new() });
            }
        }
    }
    Ok(Report::Inputs(rows))
}

// Do both the initial lost-pick search and the trial rebuild outside the native window loop.
impl Editor {
    fn check(&mut self, app: &SolveApp, work: impl FnOnce(&mut Session) -> Result<Report, String> + Send + 'static) {
        self.preview = None;
        self.error = None;
        let mut copy = app.session.scratch();
        #[cfg(not(target_arch = "wasm32"))]
        if app.apply_off_thread.is_some() {
            let (send, receive) = mpsc::channel();
            match crate::worker::spawn("reference check", move || {
                let stop = copy.stop_token();
                let _ = send.send(stop.within(|| work(&mut copy)));
            }) {
                Ok(()) => self.waiting = Some(receive),
                Err(why) => self.error = Some(why.to_string()),
            }
            return;
        }
        self.accept(app, work(&mut copy));
    }

    fn accept(&mut self, app: &SolveApp, report: Result<Report, String>) {
        match report {
            Ok(Report::Inputs(rows)) => {
                let active = rows.iter().position(|r| r.lost).unwrap_or_default();
                self.rows = rows;
                self.select(app, active);
            }
            Ok(Report::Preview(reply)) => self.preview = Some(reply),
            Err(why) => self.error = Some(why),
        }
    }

    fn select(&mut self, app: &SolveApp, index: usize) {
        let Some(row) = self.rows.get_mut(index) else { return };
        self.active = index;
        self.error = None;
        if row.users.is_empty() {
            match app.session.reference_uses(row.feature, &row.pick) {
                Ok(uses) => {
                    for (id, name, input, index) in uses {
                        row.uses.push((id, input, index));
                        if row.users.last().is_none_or(|user| user.0 != id) {
                            row.users.push((id, name.to_owned(), true));
                        }
                    }
                }
                Err(why) => self.error = Some(why.to_string()),
            }
        }
    }

    fn request(&self, dry_run: bool) -> Option<Value> {
        // A shared loss is visible under each failed feature. Combine only identical
        // repairs. The engine still rejects different targets for an overlapping use.
        let mut groups: Vec<(&Row, &Value, BTreeSet<u64>)> = Vec::new();
        for row in &self.rows {
            let Some(to) = &row.target else { continue };
            let selected = row.users.iter().filter_map(|(id, _, checked)| checked.then_some(*id));
            if let Some((_, _, features)) = groups.iter_mut().find(|(r, target, _)| !row.uses.is_empty() && r.uses == row.uses && *target == to) {
                features.extend(selected);
            } else {
                groups.push((row, to, selected.collect()));
            }
        }
        let mut changes = groups.into_iter().map(|(r, to, features)| {
            let from = json!({"feature": r.feature, "input": r.pick.input, "index": r.pick.index, "name": r.pick.name});
            json!({"from": from, "to": to, "features": features})
        });
        let mut params = changes.next()?;
        params["also"] = Value::Array(changes.collect());
        params["dry_run"] = json!(dry_run);
        Some(params)
    }

    fn fields(&mut self, app: &SolveApp, ui: &mut egui::Ui) {
        ui_kit::text(ui, tr!("ui.reference.help"), ui_kit::Text::Note("reference_help"));
        let mut next = None;
        for (i, row) in self.rows.iter().enumerate() {
            let p = &row.pick;
            let lost = if row.lost { tr!("browser.link_lost") } else { "" };
            let kind = if p.kind == "edge" { tr!("Edge") } else { tr!("Face") };
            let label = format!("{} · {kind} {} · {} {lost}", row.label, p.index + 1, p.origin);
            let key = format!("reference_{i}");
            if ui_kit::choice_chip(ui, &key, &label, i == self.active).clicked() {
                next = Some(i);
            }
            if let Some(to) = &row.target {
                let body = to["body"].as_str().unwrap_or_default();
                let point = &to[p.kind.as_str()];
                ui_kit::text(ui, &format!("→ {body} {point} mm"), ui_kit::Text::Note(&key));
            }
        }
        if let Some(index) = next {
            self.select(app, index);
        }
        let Some(row) = self.rows.get_mut(self.active) else { return };
        let point = row.pick.point;
        ui_kit::text(ui, &format!("{point:?} mm"), ui_kit::Text::MonoInline);
        for (id, name, selected) in &mut row.users {
            let response = ui.push_id(*id, |ui| ui_kit::checkbox(ui, name.as_str(), selected)).inner;
            if response.changed() {
                self.preview = None;
                self.error = None;
            }
        }
        let use_pick = ui_kit::button(ui, tr!("ui.reference.use"), ui_kit::Button::Normal);
        crate::scenario::publish_target("reference:use_selection", use_pick.rect);
        if use_pick.clicked() {
            self.preview = None;
            if let Some(to) = picked(&app.session, &row.pick.kind) {
                row.target = Some(to);
                self.error = None;
            } else {
                self.error = Some(tr!("ui.reference.pick").to_string());
            }
        }
        if row.target.is_some() && ui_kit::button(ui, tr!("ui.reference.clear"), ui_kit::Button::Small).clicked() {
            row.target = None;
            self.preview = None;
            self.error = None;
        }
        if let Some(uses) = self.preview.as_ref().and_then(|v| v["uses"].as_array()) {
            for (index, change) in uses.iter().enumerate().filter(|(_, row)| row["selected"] == true) {
                let feature = change["name"].as_str().unwrap_or_default();
                let from = change["from"]["origin"].as_str().unwrap_or_default();
                let to = change["to"]["origin"].as_str().unwrap_or_default();
                ui_kit::text(ui, &format!("{feature} · {from} → {to}"), ui_kit::Text::Note(&format!("reference_preview_{index}")));
            }
        }
    }
}

fn picked(s: &Session, kind: &str) -> Option<Value> {
    let state = s.model.state();
    let (body, point, name) = match s.selection.as_slice() {
        [Sel::Edge { body, index, point }] if kind == "edge" => (body, point, state.body(body)?.picked_edge_name(*index, *point)?),
        [Sel::Face { body, index, point }] if kind == "face" => (body, point, state.body(body)?.picked_face_name(*index, *point)?),
        _ => return None,
    };
    Some(json!({"body": body, (kind): [point.x, point.y, point.z], "name": name}))
}

pub(crate) fn open(app: &mut SolveApp, feature: u64) {
    if occurrence_active(&app.session) || !app.session.has_reference_inputs(feature) || app.dialog.is_some() || app.deferred.is_some() {
        return;
    }
    let mut editor = Editor {
        doc: app.session.doc.clone(),
        session: app.session.uid,
        component: app.session.active_component,
        rows: Vec::new(),
        active: 0,
        waiting: None,
        preview: None,
        error: None,
    };
    editor.check(app, move |s| inputs(s, feature));
    app.timeline_repair = Some(editor);
}

pub(crate) fn show(app: &mut SolveApp, ctx: &egui::Context) {
    let Some(mut editor) = app.timeline_repair.take() else { return };
    if !Arc::ptr_eq(&app.session.doc, &editor.doc)
        || app.session.uid != editor.session
        || app.session.active_component != editor.component
        || app.dialog.is_some()
        || app.deferred.is_some()
        || occurrence_active(&app.session)
    {
        return;
    }
    if let Some(rx) = editor.waiting.take() {
        match rx.try_recv() {
            Ok(reply) => editor.accept(app, reply),
            Err(mpsc::TryRecvError::Disconnected) => editor.error = Some(tr!("ui.reference.interrupted").to_string()),
            Err(mpsc::TryRecvError::Empty) => {
                editor.waiting = Some(rx);
                ctx.request_repaint_after(std::time::Duration::from_millis(80));
            }
        }
    }
    let (pivot, at) = crate::shell::floating_editor_anchor(app, ctx);
    let can_check = editor.waiting.is_none() && editor.rows.iter().any(|row| row.target.is_some());
    // A secondary Apply action would be disabled along with OK until the preview is ready.
    let checked = editor.preview.is_some();
    let primary = if checked { "OK" } else { "Preview" };
    let window = ui_kit::Window::new(egui::Id::unique("sc_reference"), "edit", tr!("cmd.timeline.replace_reference"))
        .placed(pivot, at)
        .fields()
        .actions(primary, "Cancel", None)
        .wrap_actions();
    let (closed, action) = window.show(ctx, can_check, |ui| {
        if editor.waiting.is_some() {
            ui_kit::text(ui, tr!("ui.reference.checking"), ui_kit::Text::Note("reference_checking"));
        } else {
            editor.fields(app, ui);
        }
        if let Some(why) = &editor.error {
            ui_kit::text(ui, &crate::i18n::tr_diagnostic(why), ui_kit::Text::Note("reference_error"));
        }
    });
    if closed || action == ui_kit::Action::Cancel {
        return;
    }
    if action == ui_kit::Action::Ok
        && !checked
        && can_check
        && let Some(params) = editor.request(true)
    {
        editor.check(app, move |s| s.execute(COMMAND, &params).map(Report::Preview).map_err(|why| why.to_string()));
    }
    if action == ui_kit::Action::Ok
        && checked
        && editor.preview.is_some()
        && let Some(params) = editor.request(false)
    {
        match app.run_heavy(COMMAND, params) {
            Ok(_) => return,
            Err(why) => editor.error = Some(why),
        }
    }
    app.timeline_repair = Some(editor);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scenario::Harness;

    #[test]
    fn two_drafts_with_the_same_lost_face_send_one_repair_for_the_union_of_users() {
        let mut h = Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"length":40,"width":30,"height":10,"body_name":"Block"})).unwrap();
        let ids = [0, 30].map(|y| {
            let params = json!({"faces":[[20,y,5]],"neutral":"XY","angle":"2 deg","body":"Block"});
            h.app.run("solid.draft", params).unwrap()["feature"].as_u64().unwrap()
        });
        // Both drafts in the saved design refer to the same face of a missing maker.
        for id in ids {
            h.app.session.doc_mut().feature_mut(id).unwrap().face_names = vec!["F99:-y".into()];
        }
        h.app.session.refresh();
        open(&mut h.app, ids[0]);
        let mut editor = h.app.timeline_repair.take().unwrap();
        assert_eq!(editor.rows.len(), 2);
        for i in 0..2 {
            editor.select(&h.app, i);
            let row = &mut editor.rows[i];
            assert!(row.lost);
            assert_eq!(row.users.len(), 2);
            row.target = Some(json!({"body":"Block","face":[20,0,5],"name":"F1:-y"}));
        }
        let preview = editor.request(true).unwrap();
        assert_eq!(preview["features"], json!(ids));
        assert_eq!(preview["also"], json!([]));
        editor.rows[0].users[1].2 = false;
        editor.rows[1].users[0].2 = false;
        assert_eq!(editor.request(true).unwrap(), preview);
        let apply = editor.request(false).unwrap();
        assert_eq!(apply["features"], json!(ids));
        assert_eq!(apply["also"], json!([]));

        editor.rows[1].users[0].2 = true;
        editor.rows[1].target = Some(json!({"body":"Block","face":[20,30,5],"name":"F1:+y"}));
        let conflict = editor.request(true).unwrap();
        assert_eq!(conflict["also"].as_array().unwrap().len(), 1);
        let error = h.app.session.execute(COMMAND, &conflict).unwrap_err();
        assert!(error.to_string().contains("same use was selected twice"), "{error}");
    }
}
