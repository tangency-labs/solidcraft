//! One working copy per session. The committed copy lives on the native Document.
use crate::{SolveApp, timeline, ui_kit};
use serde_json::json;
use solidcraft_engine::doc::Document;
use solidcraft_engine::solid_code::{self, Form, hinge};
use std::sync::{Arc, Weak};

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

    fn endpoints(&mut self, ui: &mut egui::Ui, ready: bool) {
        let Some(index) = &self.joint else { return };
        if self.dirty() {
            ui_kit::text(ui, tr!("tsx.stage"), ui_kit::Text::Cell);
            return;
        }
        let mut edit = None;
        let mut angle = index.default;
        ui.add_enabled_ui(ready, |ui| {
            let response = ui_kit::row(ui, &format!("{} · {} °", index.joint, index.angle), |ui| ui_kit::scalar_field(ui, &mut angle, 0.0..=360.0));
            if response.changed() && angle != index.default {
                edit = Some(index.angle_edit(&self.base, angle));
            }
            for (side, end) in index.ends.iter().enumerate() {
                let role = if side == 0 { tr!("tsx.parent") } else { tr!("tsx.child") };
                ui_kit::text(ui, &format!("{role} · {}.{} · {}", end.occurrence, end.port, end.descriptor.name), ui_kit::Text::Cell);
                if end.descriptor.frames.len() > 1 || !end.typed {
                    ui.horizontal_wrapped(|ui| {
                        for key in end.descriptor.frames.keys().filter(|key| **key != end.port) {
                            if ui_kit::text_button(ui, &format!("{} · {key}", tr!("tsx.endpoint")), ready).clicked() {
                                edit = Some(index.edit(&self.base, side, key, false));
                            }
                        }
                        if !end.typed && ui_kit::text_button(ui, &format!("{} · {role}", tr!("tsx.promote")), ready).clicked() {
                            edit = Some(index.edit(&self.base, side, &end.port, true));
                        }
                    });
                }
            }
        });
        if let Some(result) = edit {
            if let Some(text) = result {
                self.draft = text;
                self.message = None;
                self.generation = self.generation.wrapping_add(1);
            } else {
                self.message = Some(tr!("tsx.bad_frame").to_owned());
            }
        }
    }

    pub fn body(&mut self, app: &mut SolveApp, ui: &mut egui::Ui) {
        self.load(app, false);
        let ready = self.conflict.is_none() && !app.session.provisional && !app.session.read_only;
        self.endpoints(ui, ready);
        let uid = app.session.uid;
        let id = egui::Id::unique(("solid-code-buffer", uid, self.generation));
        if let Some(message) = &self.conflict {
            ui_kit::text(ui, message, ui_kit::Text::Error("error"));
        }
        if let Some(form) = self.form.as_mut().filter(|f| f.source == self.draft) {
            let mut changed = None;
            for field in &form.fields {
                let mut value = field.value;
                let response = ui_kit::row(ui, &field.name, |ui| ui_kit::scalar_field(ui, &mut value, 0.0..=1e9));
                if response.changed() && value != field.value {
                    changed = Some((field.id.clone(), value))
                }
            }
            if let Some((key, value)) = changed {
                self.message = (!form.set(&mut self.draft, &key, value)).then(|| tr!("tsx.number").to_owned());
            }
        }
        if let Some((tag, span)) = self.selection(app)
            && let (Some(prefix), Some(text)) = (self.draft.get(..span.start), self.draft.get(span))
        {
            let line = prefix.bytes().filter(|b| *b == b'\n').count() + 1;
            if ui_kit::text_button(ui, &format!("{}  {tag} · L{line}", tr!("tsx.select")), true).clicked() {
                let start = prefix.chars().count();
                let mut state = egui::TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
                state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                    egui::text::CCursor::new(start),
                    egui::text::CCursor::new(start + text.chars().count()),
                )));
                egui::TextEdit::store_state(ui.ctx(), id, state);
                ui.ctx().memory_mut(|m| m.request_focus(id));
            }
        }
        if ui_kit::source_field(ui, id, &mut self.draft).changed() {
            self.message = None
        }
        let dirty = self.dirty();
        if dirty && let Err(e) = self.recovery.record(&self.draft) {
            self.message = Some(e.to_string());
        }
        if dirty && let Some(path) = &self.recovery.path {
            ui_kit::text(ui, &path.to_string_lossy(), ui_kit::Text::Cell);
        }
        let status = if app.session.read_only {
            tr!("tsx.readonly")
        } else if self.conflict.is_some() {
            tr!("tsx.unverified")
        } else if dirty {
            tr!("tsx.pending")
        } else if app.session.is_dirty() {
            tr!("tsx.unsaved")
        } else {
            tr!("tsx.linked")
        };
        ui_kit::text(ui, status, ui_kit::Text::Cell);
        ui.horizontal_wrapped(|ui| {
            if ui_kit::text_button(ui, tr!("tsx.apply"), ready && dirty).clicked() {
                self.message = self.apply(app).err()
            }
            if ui_kit::text_button(ui, tr!("tsx.undo"), !dirty && !app.session.undo.is_empty()).clicked() {
                self.message = app.run("edit.undo", json!({})).err()
            }
            if ui_kit::text_button(ui, tr!("tsx.redo"), !dirty && !app.session.redo.is_empty()).clicked() {
                self.message = app.run("edit.redo", json!({})).err()
            }
            if ui_kit::text_button(ui, tr!("tsx.reset"), dirty || self.conflict.is_some()).clicked() {
                self.load(app, true);
                self.message = None
            }
        });
        for result in app.session.model.results.iter().take(8) {
            if let Some(why) = result.error.as_ref().or(result.warning.as_ref()) {
                ui_kit::text(ui, &format!("{} · {why}", result.name), ui_kit::Text::Error("error"));
            }
        }
        if let Some(error) = &self.message {
            ui_kit::text(ui, error, ui_kit::Text::Error("error"));
        }
        ui_kit::text(ui, tr!("tsx.export_hint"), ui_kit::Text::Cell);
        ui_kit::field(ui, &mut self.export);
        if ui_kit::text_button(ui, tr!("tsx.export"), !self.export.is_empty()).clicked() {
            let path = std::path::Path::new(&self.export);
            self.message = if !path.is_absolute() || path.extension().is_none_or(|s| !s.eq_ignore_ascii_case("tsx")) {
                Some(tr!("tsx.invalid_path").to_owned())
            } else {
                match solidcraft_engine::io::safe_write::create_atomic(path, self.draft.as_bytes()) {
                    Ok(()) => {
                        self.export.clear();
                        None
                    }
                    Err(e) => Some(e.to_string()),
                }
            };
        }
    }
}
