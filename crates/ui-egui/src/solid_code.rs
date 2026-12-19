//! One working copy per session. The committed copy lives on the native Document.
use crate::{SolveApp, timeline, ui_kit};
use serde_json::json;
use solidcraft_engine::doc::Document;
use solidcraft_engine::solid_code::{self, Form, hinge};
use std::sync::{Arc, Weak};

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
    pub fn dirty(&self) -> bool {
        self.base != self.draft
    }

    fn load(&mut self, app: &SolveApp, force: bool) {
        let doc = &app.session.doc;
        let key = Arc::downgrade(doc);
        if !force && self.observed.ptr_eq(&key) {
            return;
        }
        self.observed = key;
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
            self.form = Form::parse(&self.base);
            self.joint = hinge::Index::parse(&self.base);
            self.generation = self.generation.wrapping_add(1);
        }
    }

    fn selection(&self, app: &SolveApp) -> Option<(&str, std::ops::Range<usize>)> {
        let selected = timeline::selected_feature_ids(app);
        let feature = match selected.as_slice() {
            [only] => *only,
            [] if app.session.selection.len() == 1 => timeline::picked_feature(app)?,
            _ => return None,
        };
        let i = app.session.doc.features.iter().position(|f| f.id == feature)?;
        let form = self.form.as_ref().filter(|f| f.source == self.draft)?;
        let (id, span) = form.plate.as_ref()?.tags.get(i)?;
        Some((id, span.clone()))
    }

    fn apply(&mut self, app: &mut SolveApp) -> Result<(), String> {
        if solid_code::verified(&app.session.doc)? != self.base {
            return Err(tr!("tsx.conflict").to_owned());
        }
        let (command, data) = solid_code::command(&app.session.doc, &self.draft)?;
        if command == hinge::PROMOTE {
            hinge::promote(&mut app.session, &data)?;
        } else {
            app.run(command, data)?;
        }
        self.load(app, false);
        Ok(())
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
        let ready = self.conflict.is_none() && !app.session.provisional && !app.session.read_only;
        let id = egui::Id::unique(("solid-code-buffer", app.session.uid, self.generation));
        let selected = self.selection(app).map(|(_, span)| span);
        if selected != self.selected {
            if let Some(span) = selected.clone()
                && !ui.ctx().egui_wants_keyboard_input()
            {
                self.reveal(ui.ctx(), id, span);
            }
            self.selected = selected;
        }
        if let Some(reason) = self.conflict.as_ref().or(self.message.as_ref()) {
            ui_kit::text(ui, reason, ui_kit::Text::Error("error"));
        }
        if let Some((name, why)) = app.session.model.results.iter().find_map(|r| r.error.as_ref().or(r.warning.as_ref()).map(|v| (&r.name, v))) {
            ui_kit::text(ui, &format!("{name} · {why}"), ui_kit::Text::Error("error"));
        }
        let dirty = self.dirty();
        let mut menu = vec![
            ui_kit::Item::action("apply", tr!("tsx.apply"), "").key(&ui_kit::chord_label("Ctrl+Enter")).on_if(ready && dirty),
            ui_kit::Item::action("undo", tr!("tsx.undo"), "").on_if(!dirty && !app.session.undo.is_empty()),
            ui_kit::Item::action("redo", tr!("tsx.redo"), "").on_if(!dirty && !app.session.redo.is_empty()),
        ];
        if let Some((tag, _)) = self.selection(app) {
            menu.push(ui_kit::Item::action("select", &format!("{}  {tag}", tr!("tsx.select")), ""));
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
        }
        match action.as_deref() {
            Some("select") => {
                if let Some(span) = self.selected.clone() {
                    self.reveal(ui.ctx(), id, span);
                }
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
                }
            }
            _ => {}
        }
        if (apply || action.as_deref() == Some("apply")) && self.dirty() {
            self.message = if ready { self.apply(app).err() } else { Some(tr!("tsx.readonly").to_owned()) };
        }
        if self.dirty()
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
        let (response, action) = ui_kit::source_field(ui, id, source, &menu);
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
    #[test]
    fn search_wraps_in_both_directions_on_unicode_boundaries() {
        let source = "π.ø β.ø";
        assert_eq!(super::find(source, "ø", 0, false), Some(3..5));
        assert_eq!(super::find(source, "ø", 3, false), Some(9..11));
        assert_eq!(super::find(source, "ø", 0, true), Some(9..11));
        assert_eq!(super::find(source, "ø", 7, false), Some(3..5));
    }
}
