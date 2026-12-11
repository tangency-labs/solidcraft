//! Joint DOF track operations for the standalone Animation workspace.

use crate::{SolveApp, ui_kit};
use serde_json::json;
use solidcraft_engine::doc::{Document, motion::MotionStudy};
use std::sync::{Arc, Weak};

pub(super) enum Action {
    Edit,
    Delete(PendingDelete),
}

pub(super) struct PendingDelete {
    doc: Weak<Document>,
    rev: u64,
    study: u64,
    joint: u64,
    dof: usize,
    name: String,
}

pub(super) fn show(app: &SolveApp, ui: &mut egui::Ui, doc: &Arc<Document>, study: &MotionStudy) -> Option<Action> {
    let mut requested = None;
    ui.horizontal_wrapped(|ui| {
        ui.strong(tr!(app, "Motion"));
        let add = ui_kit::text_button(ui, tr!(app, "animation.tracks.add"), true);
        crate::scenario::publish_target("animation:tracks:add", add.rect);
        if add.clicked() {
            requested = Some(Action::Edit);
        }
        let edit = ui_kit::text_button(ui, tr!(app, "animation.tracks.edit"), !study.keys.is_empty());
        crate::scenario::publish_target("animation:tracks:edit", edit.rect);
        if edit.clicked() {
            requested = Some(Action::Edit);
        }

        ui.add_enabled_ui(!study.keys.is_empty(), |ui| {
            let delete = ui_kit::compact_dropdown_menu(ui, ("standalone_track_delete", study.id), tr!(app, "animation.tracks.delete"), |ui| {
                let row_height = solidcraft_theme::Tokens::get().control_height + ui.spacing().item_spacing.y;
                egui::ScrollArea::vertical().max_height(row_height * 8.0).show_rows(ui, row_height, study.keys.len(), |ui, range| {
                    for i in range {
                        let Some(track) = study.keys.get(i) else { continue };
                        let joint = doc.joint(track.joint).map_or_else(|| format!("#{}", track.joint), |joint| joint.name.clone());
                        let label = format!("{joint} · {}", track.index + 1);
                        let item = ui_kit::list_picker(ui, &format!("joint:{}:{}", track.joint, track.index), &label, false);
                        crate::scenario::publish_target(&format!("animation:tracks:delete:{i}"), item.rect);
                        if item.clicked() {
                            requested = Some(Action::Delete(PendingDelete {
                                doc: Arc::downgrade(doc),
                                rev: app.session.revision,
                                study: study.id,
                                joint: track.joint,
                                dof: track.index,
                                name: label,
                            }));
                            ui.close();
                        }
                    }
                });
            });
            crate::scenario::publish_target("animation:tracks:delete", delete.rect);
        });
    });
    requested
}

pub(super) fn confirm(app: &mut SolveApp, ctx: &egui::Context, selected: Option<u64>, pending: &mut Option<PendingDelete>) {
    let Some(delete) = pending.as_ref() else { return };
    if selected != Some(delete.study) || delete.rev != app.session.revision || !Weak::ptr_eq(&delete.doc, &Arc::downgrade(&app.session.doc)) {
        *pending = None;
        app.set_status(tr!(app, "render.review_stale").to_owned(), true);
        return;
    }
    let title = tr!(app, "animation.tracks.delete").to_owned();
    let confirm = tr!(app, "ui.delete").to_owned();
    let cancel = tr!(app, "ui.cancel").to_owned();
    let note = tr!(app, "animation.tracks.delete_help").to_owned();
    let (closed, answer) = ui_kit::Confirm::new(egui::Id::unique("animation_track_delete"), "delete", &title)
        .tone(ui_kit::Tone::Danger)
        .actions(&confirm, &cancel, None)
        .selected(ui_kit::Action::Cancel)
        .show(ctx, true, |ui| {
            ui.label(&delete.name);
            ui_kit::text(ui, &note, ui_kit::Text::Inline);
        });
    if closed || answer == ui_kit::Action::Cancel {
        *pending = None;
    } else if answer == ui_kit::Action::Ok
        && let Some(delete) = pending.take()
        && let Err(error) = app.run("motion.study", json!({"study":delete.study,"remove_joint_track":{"joint":delete.joint,"index":delete.dof}}))
    {
        app.set_status(error, true);
    }
}
