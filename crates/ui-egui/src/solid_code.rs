//! One working copy per session. The committed copy lives on the native Document.
use crate::{SolveApp, timeline, ui_kit};
use serde_json::json;
use solidcraft_engine::doc::Document;
use solidcraft_engine::solid_code::{self, Form, hinge};
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Arc, Weak};

pub(super) mod completion;
mod geometry;
mod picking;
mod suggestions;
mod validation;

pub(crate) fn can_enable(app: &SolveApp) -> bool {
    !app.home.open
        && !crate::drawing_workspace::active(app)
        && app.session.doc.container_generator.is_none()
        && app.tsx.as_ref().is_some_and(|panel| !panel.pending(app.session.uid))
        && editable(app)
}

fn editable(app: &SolveApp) -> bool {
    !app.session.provisional
        && !app.session.read_only
        && app.session.active_sketch.is_none()
        && app.session.forms_prototype.is_none()
        && app.dialog.is_none()
        && !app.file_picker_busy()
}

pub(crate) fn enable(app: &mut SolveApp) {
    if !can_enable(app) {
        return;
    }
    if let Err(error) = app.run("code.enable", json!({})) {
        app.set_status(error, true);
        return;
    }
    if let Some(panel) = &mut app.tsx {
        panel.files = false;
        panel.visible = true;
    }
    crate::browser::reveal_shared_panel(app, "code");
}

/// Select by the same native ID as the History row. A name is neither required nor unique.
fn show_in_history(app: &mut SolveApp, feature: u64) {
    if app.session.doc.feature(feature).is_none() {
        return;
    }
    timeline::select_one(app, feature);
    if app.preferences.history_in_browser {
        crate::browser::reveal_in_history(app, feature);
    } else {
        app.ui.show_timeline = true;
        crate::timeline_left::reveal_feature(app, feature);
        crate::browser::request_timeline_reveal(app, feature);
        crate::browser::reveal_shared_panel(app, "history");
    }
}

// A fixed, trusted starter. Construct the native model in an isolated session
// before opening a tab. No reader, script evaluation or file writes are needed.
const STARTER: &str = r#"import { defineParams, model } from "solidcraft";

export const params = defineParams({
  thickness: { type: "number", default: 8, unit: "mm" },
  pitch: { type: "number", default: 24, unit: "mm" },
  cols: { type: "int", default: 3 },
});

export default model(params, ({ thickness, pitch, cols }) => (
  <part id="plate" name="Plate">
    <box id="blank" name="Base" keepCorner
      size={[80, 50, thickness]} />
    <hole id="drill" name="Bore"
      at={[10, 10, thickness]} d={5.5} />
    <linearPattern id="grid" name="Grid" seed="drill"
      count={cols} dx={pitch}
      count2={2} step2={[0, pitch, 0]} />
  </part>
));
"#;

fn starter() -> Result<solidcraft_engine::Session, String> {
    let mut session = solidcraft_engine::Session::default();
    for (op, args) in [
        ("parameters.add", json!({"name":"thickness","expression":"8 mm","unit":"mm"})),
        ("parameters.add", json!({"name":"pitch","expression":"24 mm","unit":"mm"})),
        ("parameters.add", json!({"name":"cols","expression":"3","unit":""})),
        ("solid.box", json!({"name":"Base","body_name":"Plate","operation":"new","corner":[0,0,0],"length":80,"width":50,"height":"thickness"})),
        ("solid.hole", json!({"name":"Bore","targets":["Plate"],"position":[10,10,"thickness"],"direction":[0,0,-1],"diameter":5.5})),
        (
            "solid.pattern.rectangular",
            json!({"name":"Grid","features":["Bore"],"count1":"cols","spacing1":"pitch","dir1":[1,0,0],"count2":2,"spacing2":"pitch","dir2":[0,1,0]}),
        ),
    ] {
        session.execute(op, &args).map_err(|e| e.to_string())?;
    }
    if let Some(error) = session.model.results.iter().find_map(|r| r.error.as_ref()) {
        return Err(error.clone());
    }
    let metadata = solid_code::initial(&session.doc, STARTER)?;
    session.doc_mut().container_generator = Some(metadata);
    session.undo.clear();
    session.redo.clear();
    session.mark_unsaved();
    Ok(session)
}

pub(crate) fn new_design(app: &mut SolveApp) -> Result<(), String> {
    if app.file_picker_busy() {
        return Ok(());
    }
    crate::documents::open_tab(app, starter()?)?;
    app.home.open = false;
    if let Some(panel) = app.tsx.as_mut() {
        panel.visible = true;
        panel.files = false;
    }
    Ok(())
}

#[derive(Default)]
pub(crate) struct Editor {
    observed: Weak<Document>,
    base: String,
    draft: String,
    features: BTreeMap<u64, Range<usize>>,
    inspection: geometry::Inspection,
    checks: validation::Checks,
    form: Option<Form>,
    joint: Option<hinge::Index>,
    conflict: Option<String>,
    message: Option<String>,
    export: String,
    show_export: bool,
    selected: Option<std::ops::Range<usize>>,
    search: Search,
    generation: u64,
    recovery: crate::tsx_source::Recovery,
}

impl Editor {
    pub(super) fn suspend(&mut self) {
        self.checks.suspend();
        self.inspection.cancel();
    }

    pub fn dirty(&self) -> bool {
        self.base != self.draft
    }

    #[cfg(test)]
    pub(crate) fn draft_for_test(app: &SolveApp) -> Self {
        let mut editor = Self::default();
        editor.load(app, false);
        editor.draft.push(' ');
        editor
    }

    fn load(&mut self, app: &SolveApp, force: bool) {
        let doc = &app.session.doc;
        let key = Arc::downgrade(doc);
        if !force && self.observed.ptr_eq(&key) {
            return;
        }
        self.observed = key;
        self.inspection.cancel();
        self.checks.reset();
        self.message = None;
        if solid_code::source(doc).is_none() {
            // Undo can detach Code while the editor still owns a draft. Keep it
            // available for export until explicitly discarded, even without {}.
            if force {
                *self = Self::default();
            } else {
                self.conflict = Some(tr!("tsx.conflict").to_owned());
            }
            return;
        }
        let source = match solid_code::verified(doc) {
            Ok(source) => source,
            Err(e) => {
                if self.base.is_empty() && self.draft.is_empty() {
                    self.draft = solid_code::source(doc).unwrap_or_default().to_owned();
                }
                self.conflict = Some(e);
                return;
            }
        };
        if !force && self.dirty() && self.draft != source && self.base != source {
            self.conflict = Some(tr!("tsx.conflict").to_owned());
            return;
        }
        self.conflict = None;
        if force || self.base != source {
            self.base = source.to_owned();
            self.draft.clone_from(&self.base);
            self.features.clear();
            self.form = None;
            self.joint = None;
            if solid_code::is_history(source) {
                self.checks.index();
            } else {
                self.form = Form::parse(source);
                self.joint = hinge::Index::parse(source);
            }
            self.selected = None;
            self.generation = self.generation.wrapping_add(1);
        } else if self.dirty() {
            self.checks.schedule();
        } else if self.features.is_empty() && solid_code::is_history(source) {
            self.checks.index();
        }
    }

    fn selection<'a>(&'a self, app: &'a SolveApp) -> Option<(&'a str, Range<usize>)> {
        if self.dirty() || self.conflict.is_some() {
            return None;
        }
        let feature = picking::picked(app)?;
        if let Some(span) = self.features.get(&feature) {
            return Some((&app.session.doc.feature(feature)?.name, span.clone()));
        }
        let i = app.session.doc.features.iter().position(|f| f.id == feature)?;
        let form = self.form.as_ref().filter(|f| f.source == self.draft)?;
        let (id, span) = form.plate.as_ref()?.tags.get(i)?;
        Some((id, span.clone()))
    }

    fn feature_at(&self, app: &SolveApp, caret: usize) -> Option<u64> {
        let byte = self.draft.char_indices().nth(caret)?.0;
        if !self.features.is_empty() {
            return self.features.iter().find_map(|(id, span)| span.contains(&byte).then_some(*id));
        }
        let index = self.form.as_ref()?.plate.as_ref()?.tags.iter().position(|(_, span)| span.contains(&byte))?;
        Some(app.session.doc.features.get(index)?.id)
    }

    fn reveal(&self, ctx: &egui::Context, id: egui::Id, span: std::ops::Range<usize>) {
        if let (Some(prefix), Some(text)) = (self.draft.get(..span.start), self.draft.get(span)) {
            let start = prefix.chars().count();
            let mut state = egui::TextEdit::load_state(ctx, id).unwrap_or_default();
            state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                egui::text::CCursor::new(start),
                egui::text::CCursor::new(start + text.chars().count()),
            )));
            egui::TextEdit::store_state(ctx, id, state);
            ctx.memory_mut(|m| m.request_focus(id));
        }
    }

    pub fn body(&mut self, app: &mut SolveApp, ui: &mut egui::Ui) -> bool {
        self.load(app, false);
        let ready = self.conflict.is_none() && editable(app);
        let id = egui::Id::unique(("solid-code-buffer", app.session.uid, self.generation));
        let selection = self.selection(app);
        let selected = selection.as_ref().map(|(_, span)| span.clone());
        let tag = selection.map(|(tag, _)| tag.to_owned());
        if selected != self.selected {
            if let Some(span) = selected.clone()
                && !ui.ctx().egui_wants_keyboard_input()
            {
                self.reveal(ui.ctx(), id, span);
            }
            self.selected = selected;
        }
        let dirty = self.dirty();
        if let Some(reason) = self.conflict.as_deref().or(self.message.as_deref()).or_else(|| self.checks.problem()) {
            ui_kit::text(ui, reason, ui_kit::Text::Error("error"));
        } else if !dirty
            && let Some((name, why)) = app.session.model.results.iter().find_map(|r| r.error.as_ref().or(r.warning.as_ref()).map(|v| (&r.name, v)))
        {
            ui_kit::text(ui, &format!("{name} · {why}"), ui_kit::Text::Error("error"));
        }
        let mut menu = vec![
            ui_kit::Item::action("apply", tr!("tsx.apply"), "").key(&ui_kit::chord_label("Ctrl+Enter")).on_if(ready && dirty),
            ui_kit::Item::action("undo", tr!("tsx.undo"), "").on_if(!dirty && !app.session.undo.is_empty()),
            ui_kit::Item::action("redo", tr!("tsx.redo"), "").on_if(!dirty && !app.session.redo.is_empty()),
        ];
        let inspect = !dirty && ready && app.session.model.results.iter().all(|step| step.error.is_none());
        if let Some(feature) = self.inspection.show(app, ui, &mut menu, inspect) {
            show_in_history(app, feature);
            if let Some(span) = self.selection(app).map(|(_, span)| span) {
                self.reveal(ui.ctx(), id, span);
            }
        }
        if let Some(tag) = tag {
            menu.push(ui_kit::Item::action("select", &format!("{}  {tag}", tr!("tsx.select")), ""));
        }
        if !dirty && self.conflict.is_none() && (!self.features.is_empty() || self.form.is_some()) {
            menu.push(ui_kit::Item::action("history", tr!("tsx.history_jump"), ""));
        }
        if self.checks.problem_span().is_some() {
            menu.push(ui_kit::Item::action("problem", tr!("tsx.problem"), ""));
        }
        let mut frames = Vec::new();
        if let Some(index) = &self.joint
            && ready
            && !dirty
        {
            for (side, end) in index.ends.iter().enumerate() {
                let role = if side == 0 { tr!("tsx.parent") } else { tr!("tsx.child") };
                for key in end.descriptor.frames.keys().filter(|key| **key != end.port) {
                    let label = format!("{} · {role} · {key}", tr!("tsx.endpoint"));
                    menu.push(ui_kit::Item::action(&format!("frame{}", frames.len()), &label, ""));
                    frames.push((side, key.clone(), false));
                }
                if !end.typed {
                    menu.push(ui_kit::Item::action(&format!("frame{}", frames.len()), &format!("{} · {role}", tr!("tsx.promote")), ""));
                    frames.push((side, end.port.clone(), true));
                }
            }
        }
        menu.push(ui_kit::Item::sep());
        menu.push(ui_kit::Item::action("open", tr!("tsx.open"), ""));
        menu.push(ui_kit::Item::action("export", tr!("tsx.export"), ""));
        if ready && !dirty && !solid_code::is_history(&self.base) {
            menu.push(ui_kit::Item::action("convert", tr!("tsx.history_replace"), ""));
        }
        if dirty || self.conflict.is_some() {
            menu.push(ui_kit::Item::action("reload", tr!("tsx.reset"), ""));
        }
        if self.show_export {
            self.export_copy(ui);
        }
        let apply = ui.ctx().memory(|m| m.has_focus(id)) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::Enter));
        let (changed, action) = self.search.draw(ui, id, &mut self.draft, menu);
        if changed {
            self.message = None;
            self.inspection.cancel();
            self.checks.reset();
            if self.dirty() {
                self.checks.schedule();
            } else if self.features.is_empty() && solid_code::is_history(&self.base) {
                self.checks.index();
            }
        }
        match action.as_deref() {
            Some("geometry") if inspect && !self.dirty() => self.inspection.start(app, ui.ctx()),
            Some("select") => {
                if let Some(span) = self.selected.clone() {
                    self.reveal(ui.ctx(), id, span);
                }
            }
            Some("history") if !self.dirty() && self.conflict.is_none() => {
                let feature = egui::TextEdit::load_state(ui.ctx(), id)
                    .and_then(|s| s.cursor.char_range())
                    .and_then(|r| self.feature_at(app, r.as_sorted_char_range().start.0));
                if let Some(feature) = feature {
                    show_in_history(app, feature);
                } else {
                    app.set_status(tr!("tsx.history_caret").to_owned(), false);
                }
            }
            Some("problem") => {
                if let Some(span) = self.checks.problem_span() {
                    self.reveal(ui.ctx(), id, span);
                }
            }
            Some("convert") if ready && !self.dirty() && !solid_code::is_history(&self.base) => {
                self.message = app.run("code.enable", json!({"replace":true})).err();
            }
            Some("undo") => self.message = app.run("edit.undo", json!({})).err(),
            Some("redo") => self.message = app.run("edit.redo", json!({})).err(),
            Some("reload") => {
                self.load(app, true);
                self.message = None;
            }
            Some("export") => self.show_export = !self.show_export,
            Some("open") => return true,
            Some(key) if key.starts_with("frame") => {
                self.message = Some(tr!("tsx.bad_frame").to_owned());
                if let Some((side, key, promote)) = key[5..].parse::<usize>().ok().and_then(|i| frames.get(i))
                    && let Some(text) = self.joint.as_ref().and_then(|index| index.edit(&self.base, *side, key, *promote))
                {
                    self.draft = text;
                    self.message = None;
                    self.generation = self.generation.wrapping_add(1);
                    self.checks.schedule();
                }
            }
            _ => {}
        }
        let apply = (apply || action.as_deref() == Some("apply")) && self.dirty();
        if apply && !ready {
            self.message = Some(tr!("tsx.readonly").to_owned());
        }
        if self.observed.ptr_eq(&Arc::downgrade(&app.session.doc)) && self.conflict.is_none() {
            self.checks.poll(app, ui.ctx(), &self.draft, &mut self.features, ready, apply && ready);
        }
        self.load(app, false);
        if self.dirty()
            && (changed || action.is_some())
            && let Err(e) = self.recovery.record(&self.draft)
        {
            self.message = Some(e.to_string());
        }
        false
    }

    fn export_copy(&mut self, ui: &mut egui::Ui) {
        if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.show_export = false;
            return;
        }
        ui_kit::text(ui, tr!("tsx.export_hint"), ui_kit::Text::Cell);
        ui_kit::field(ui, &mut self.export);
        if ui_kit::text_button(ui, tr!("tsx.save"), !self.export.is_empty()).clicked() {
            let path = std::path::Path::new(&self.export);
            self.message = if !path.is_absolute() || path.extension().is_none_or(|s| !s.eq_ignore_ascii_case("tsx")) {
                Some(tr!("tsx.invalid_path").to_owned())
            } else {
                match solidcraft_engine::io::safe_write::create_atomic(path, self.draft.as_bytes()) {
                    Ok(()) => {
                        self.export.clear();
                        self.show_export = false;
                        None
                    }
                    Err(e) => Some(e.to_string()),
                }
            };
        }
    }
}

#[derive(Default)]
pub(crate) struct Search {
    completion: completion::List,
    query: String,
    replacement: String,
    visible: bool,
    replace: bool,
    focus: bool,
}

fn find(text: &str, query: &str, from: usize, backwards: bool) -> Option<std::ops::Range<usize>> {
    if query.is_empty() {
        return None;
    }
    let byte = text.char_indices().nth(from).map_or(text.len(), |(i, _)| i);
    let at = if backwards {
        text[..byte].rfind(query).or_else(|| text.rfind(query))
    } else {
        text[byte..].find(query).map(|i| byte + i).or_else(|| text.find(query))
    }?;
    Some(at..at + query.len())
}

impl Search {
    pub fn draw(&mut self, ui: &mut egui::Ui, id: egui::Id, source: &mut String, mut menu: Vec<ui_kit::Item>) -> (bool, Option<String>) {
        let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
        let range = state.cursor.char_range();
        let caret = range.map_or(0, |r| r.primary.index.0);
        let active = ui.ctx().memory(|m| m.has_focus(id));
        let shortcut = |ui: &egui::Ui, key| active && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, key));
        if shortcut(ui, egui::Key::F) {
            self.open(false);
        }
        if shortcut(ui, egui::Key::H) {
            self.open(true);
        }
        if self.visible && ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.visible = false;
            ui.ctx().memory_mut(|m| m.request_focus(id));
        }
        let focus = std::mem::take(&mut self.focus);
        let mut changed = false;
        if self.visible {
            let (_, input) = ui_kit::text_field_reserving(ui, &mut self.query, tr!("tsx.find"), 0.);
            if focus {
                input.request_focus();
            }
            if self.replace {
                ui_kit::hint_field(ui, &mut self.replacement, tr!("Replace"));
            }
            let mut backward = false;
            let mut advance = input.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            let mut replace = false;
            let found = !self.query.is_empty() && source.contains(&self.query);
            ui.horizontal_wrapped(|ui| {
                backward = ui_kit::text_button(ui, tr!("prefs.carousel_previous"), found).clicked();
                advance |= ui_kit::text_button(ui, tr!("prefs.carousel_next"), found).clicked();
                if self.replace {
                    replace = ui_kit::text_button(ui, tr!("Replace"), found).clicked();
                }
                if ui_kit::button(ui, tr!("ui.close"), ui_kit::Button::Small).clicked() {
                    self.visible = false;
                }
            });
            if (advance || backward || replace) && found {
                let selection = range.map(|range| range.as_sorted_char_range());
                let start = selection.as_ref().map_or(caret, |r| if backward || replace { r.start.0 } else { r.end.0 });
                if let Some(span) = find(source, &self.query, start, backward) {
                    let at = source[..span.start].chars().count();
                    let mut end = at + self.query.chars().count();
                    if replace && selection.is_some_and(|r| r.start.0 == at && r.end.0 == end) {
                        source.replace_range(span, &self.replacement);
                        changed = true;
                        end = at + self.replacement.chars().count();
                    }
                    state.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(at), egui::text::CCursor::new(end))));
                    egui::TextEdit::store_state(ui.ctx(), id, state);
                    ui.ctx().memory_mut(|m| m.request_focus(id));
                }
            }
        }
        menu.push(ui_kit::Item::sep());
        menu.push(ui_kit::Item::action("find", tr!("tsx.find"), "").key(&ui_kit::chord_label("Ctrl+F")));
        menu.push(ui_kit::Item::action("replace", tr!("Replace"), "").key(&ui_kit::chord_label("Ctrl+H")));
        let (response, action, anchor) = ui_kit::source_field(ui, id, source, &menu);
        changed |= self.completion.show(&response, anchor, source, self.visible || action.is_some());
        crate::panel_runtime::register_content_focus(ui.ctx(), &response);
        match action.as_deref() {
            Some("find") => self.open(false),
            Some("replace") => self.open(true),
            _ => {}
        }
        (response.changed() || changed, action)
    }
    fn open(&mut self, replace: bool) {
        self.visible = true;
        self.focus = true;
        self.replace = replace;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enabling_code_uses_the_file_menu_and_navigates_by_native_id() {
        let mut h = crate::scenario::Harness::new();
        h.app.home.open = false;
        h.app.run("solid.box", json!({"name":"Ø Base","length":36,"width":30,"height":10})).unwrap();
        h.app.run("solid.sphere", json!({"name":"Ball","radius":2,"center":[50,0,0]})).unwrap();
        assert!(solid_code::source(&h.app.session.doc).is_none());
        assert!(crate::toolbar::file_rows(&h.app).iter().any(|item| item.id == "code.enable" && item.enabled));
        crate::toolbar::run_file_row(&mut h.app, "code.enable");
        assert!(h.app.tsx.as_ref().is_some_and(|panel| panel.visible && !panel.files));
        assert!(!crate::toolbar::file_rows(&h.app).iter().any(|item| item.id == "code.enable"));
        let mut editor = Editor::default();
        editor.load(&h.app, false);
        editor.features = solid_code::parse_history(&editor.base).unwrap().features;
        let id = h.app.session.doc.features[1].id;
        let caret = editor.base[..editor.features[&id].start].chars().count() + 1;
        assert_eq!(editor.feature_at(&h.app, caret), Some(id));
        show_in_history(&mut h.app, id);
        assert_eq!(timeline::selected_feature_ids(&h.app), [id]);
        assert_eq!(editor.selection(&h.app).unwrap().1, editor.features[&id]);
        editor.draft.push('\n');
        assert!(editor.selection(&h.app).is_none());
        h.app.run("edit.undo", json!({})).unwrap();
        editor.load(&h.app, false);
        assert!(editor.conflict.is_some() && editor.dirty());
        editor.load(&h.app, true);
        assert!(!editor.dirty());
        assert!(solid_code::source(&h.app.session.doc).is_none());
    }

    #[test]
    fn search_wraps_in_both_directions_on_unicode_boundaries() {
        let source = "π.ø β.ø";
        assert_eq!(super::find(source, "ø", 0, false), Some(3..5));
        assert_eq!(super::find(source, "ø", 3, false), Some(9..11));
        assert_eq!(super::find(source, "ø", 0, true), Some(9..11));
        assert_eq!(super::find(source, "ø", 7, false), Some(3..5));
    }
}
