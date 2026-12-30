//! Read-only work instructions from STEP command replies. The same file can be
//! inserted twice and two parts of one assembly can both have an entity #42.
use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::Value;
use solidcraft_engine::schema::insert_step::StepTask;

use crate::{SolveApp, ui_kit};

pub(crate) struct Import {
    path: String,
    sources: BTreeMap<Option<String>, Source>,
}

#[derive(Default)]
struct Source {
    records: BTreeMap<u64, StepTask>,
    // A task does not itself point to its assignments, conditions or relationships.
    incoming: BTreeMap<u64, Vec<(u64, String)>>,
    selected: Option<u64>,
}

impl Import {
    pub(crate) fn read(reply: &Value) -> Option<Self> {
        let tasks = reply.get("step_tasks")?.as_array().filter(|tasks| !tasks.is_empty())?;
        let path = crate::display_user_path(reply.get("path")?.as_str()?).to_owned();
        let mut sources = BTreeMap::<_, Source>::new();
        for value in tasks {
            let mut task = StepTask::deserialize(value).ok()?;
            let source = sources.entry(task.source_file.take()).or_default();
            for (field, ids) in &task.references {
                for id in ids {
                    source.incoming.entry(*id).or_default().push((task.id, field.clone()));
                }
            }
            if task.kind == "TASK_STEP" {
                source.selected.get_or_insert(task.id);
            }
            source.records.insert(task.id, task);
        }
        Some(Self { path, sources })
    }
}

/// Keep the ordinary import status and its warnings on the chip. Clicking it opens Messages.
pub(crate) fn announce(app: &mut SolveApp, reply: &Value, joins: bool) {
    if reply.get("step_tasks").and_then(Value::as_array).is_none_or(Vec::is_empty) {
        return;
    }
    let notice = tr!(app, "step_instructions.notice");
    if let Some((text, ..)) = app.status.as_mut().filter(|_| joins) {
        text.push_str(" · ");
        text.push_str(notice);
        app.messages.push(notice, false, crate::now_ms());
    } else {
        app.set_localized_status(notice.to_string(), false);
    }
}

pub(crate) fn show(ui: &mut egui::Ui, session: u64, imports: &mut [Import]) {
    for (index, import) in imports.iter_mut().enumerate().rev() {
        for (part, source) in &mut import.sources {
            let path = part.as_ref().map_or_else(|| import.path.clone(), |part| format!("{} · {part}", import.path));
            let file = part.as_deref().unwrap_or_else(|| import.path.rsplit(['/', '\\']).next().unwrap_or(&import.path));
            let title = tr!("step_instructions.title", number = &(index + 1).to_string(), file = file);
            ui.push_id(("step_instructions", session, index, part), |ui| {
                ui_kit::section(ui, "records", &title, false, |ui| {
                    ui_kit::text(ui, &path, ui_kit::Text::Note("source"));
                    ui_kit::text(ui, tr!("step_instructions.lifetime"), ui_kit::Text::Hint("lifetime"));
                    source.show(ui);
                });
            });
        }
    }
}

fn name(record: &StepTask) -> &str {
    record.text.get("name").filter(|s| !s.is_empty()).or_else(|| record.text.get("id")).map_or("", String::as_str)
}

fn caption(record: &StepTask, name: &str) -> String {
    if name.is_empty() { format!("#{} · {}", record.id, record.kind) } else { format!("#{} · {name} · {}", record.id, record.kind) }
}

// Do not multiply a long name by every link to it. The selected record shows it in full.
fn short_name(record: &StepTask) -> String {
    let name = name(record);
    match name.char_indices().nth(48) {
        Some((end, _)) => format!("{}…", &name[..end]),
        None => name.to_owned(),
    }
}

impl Source {
    /// Only a declared serial relationship gives this direction. Neither record order
    /// nor a set of assignment targets is a sequence.
    fn serial(&self, record: &StepTask) -> Option<String> {
        if record.kind != "SERIAL_ACTION_METHOD" {
            return None;
        }
        let end = |field: &str| {
            let [id] = record.references.get(field)?.as_slice() else { return None };
            let target = self.records.get(id)?;
            Some(format!("#{id} {}", short_name(target)))
        };
        Some(format!("{} → {}", end("relating_method")?, end("related_method")?))
    }

    fn show(&mut self, ui: &mut egui::Ui) {
        let mut selected = self.selected.or_else(|| self.records.keys().next().copied());
        let columns = [
            ui_kit::Column::new("#", 1.0).flex(),
            ui_kit::Column::new(solidcraft_ui_text::tr_by_id("Name"), 2.0).flex(),
            ui_kit::Column::new(tr!("report.type"), 3.0).flex(),
        ];
        ui_kit::report_list_in_form(ui, "step_tasks", ui_kit::table_row_height() * 5.0, &columns, "", |ui, table| {
            for (&id, record) in &self.records {
                let key = format!("#{id}");
                let mut hit = false;
                let response = table.row_visible(ui, &key, selected == Some(id), false, |row| {
                    let serial = self.serial(record);
                    for value in [key.as_str(), serial.as_deref().unwrap_or_else(|| name(record)), record.kind.as_str()] {
                        hit |= row.cell(|ui| ui_kit::text(ui, value, ui_kit::Text::Cell)).clicked();
                    }
                });
                if hit || response.clicked() {
                    selected = Some(id);
                }
            }
        });
        let Some(record) = selected.and_then(|id| self.records.get(&id)) else { return };
        let heading = caption(record, name(record));
        ui_kit::text(ui, &heading, ui_kit::Text::Report("step_record", false));
        if let Some(serial) = self.serial(record) {
            ui_kit::text(ui, &serial, ui_kit::Text::Report("serial", false));
        }
        if let Some(cycle) = record.cycle.as_deref() {
            let label = match cycle {
                "loop_return" => tr!("step_instructions.return"),
                "unmarked" => tr!("step_instructions.unmarked"),
                other => other,
            };
            ui_kit::text(ui, label, ui_kit::Text::Report("cycle", cycle == "unmarked"));
        }
        for issue in &record.issues {
            ui_kit::text(ui, &crate::i18n::tr_diagnostic(issue), ui_kit::Text::Report("step_issue", true));
        }
        for (key, value) in &record.text {
            if key != "name" && !value.is_empty() {
                ui_kit::text(ui, &format!("{key} · {value}"), ui_kit::Text::Report(key, false));
            }
        }
        // Follow one edge per click. A loop return is a link like any other, never a subtree.
        for (field, ids) in &record.references {
            for &id in ids {
                if self.link(ui, field, id) {
                    selected = Some(id);
                }
            }
        }
        if let Some(incoming) = self.incoming.get(&record.id) {
            ui_kit::section_heading(ui, tr!("step_instructions.incoming"));
            for (id, field) in incoming {
                if self.link(ui, field, *id) {
                    selected = Some(*id);
                }
            }
        }
        self.selected = selected;
    }

    fn link(&self, ui: &mut egui::Ui, field: &str, id: u64) -> bool {
        let Some(target) = self.records.get(&id) else {
            let missing = tr!("step_instructions.unresolved", field = field, id = &id.to_string());
            ui_kit::text(ui, &missing, ui_kit::Text::Report("missing", true));
            return false;
        };
        let label = format!("{field} · {}", caption(target, &short_name(target)));
        ui_kit::button(ui, label, ui_kit::Button::Normal).clicked()
    }
}
