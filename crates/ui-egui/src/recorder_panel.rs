//! The Script Recorder panel (RFC #40611 Phase 1): records committed modelling commands into
//! erasable TypeScript, shows captured steps as a toggleable list, validates scripts via
//! `recorder.preflight`, replays them in one Undo step via `recorder.replay`, and exports `.ts`
//! or `.json` command scripts. Manage › Design › Script Recorder (`ui.start` of `recorder.start`)
//! opens this panel docked on the right.

use egui::RichText;
use serde_json::{Value, json};
use solidcraft_engine::recorder::{MAX_SOURCE_BYTES, RecorderState, summarize_params};
use solidcraft_engine::schema::recorder::{CapabilityTier, PickMode};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::ui_kit;
use crate::ui_kit::BackingTooltipExt as _;

pub(crate) const TITLE_KEY: &str = "cmd.recorder_start";

/// Panel UI state; the recording itself lives in `Session::recorder`.
#[derive(Default)]
pub struct RecorderPanel {
    document: String,
    open: bool,
    focus_pending: bool,
    /// Editable TypeScript buffer shown in the code preview area.
    pub code_draft: String,
    /// True once the user edits `code_draft` by hand instead of mirroring the recorded steps.
    pub code_dirty: bool,
    /// Recording revision last mirrored into `code_draft`.
    synced_rev: u64,
    /// Last preflight diagnostics shown inline beneath the code box.
    pub preflight_issues: Vec<String>,
    /// Last status or error banner `(is_error, message)`.
    pub feedback: Option<(bool, String)>,
    /// True when the user clicked Record with unsaved steps present and must confirm overwriting.
    confirm_overwrite: bool,
}

impl RecorderPanel {
    fn sync_from_session(&mut self, app: &SolveApp) {
        let rec = &app.session.recorder;
        if rec.revision != self.synced_rev {
            self.synced_rev = rec.revision;
            if !self.code_dirty {
                self.code_draft = rec.emit_typescript();
                self.preflight_issues.clear();
                self.feedback = None;
            }
        }
    }
}

/// Open the Script Recorder panel for the current document, preserving any edited draft.
pub fn open(app: &mut SolveApp) {
    if let Some(panel) = &mut app.recorder_panel
        && panel.document == app.session.document_id
    {
        panel.open = true;
        panel.focus_pending = true;
        return;
    }
    let mut panel = RecorderPanel { document: app.session.document_id.clone(), open: true, focus_pending: true, ..RecorderPanel::default() };
    panel.code_draft = app.session.recorder.emit_typescript();
    panel.synced_rev = app.session.recorder.revision;
    app.recorder_panel = Some(panel);
}

/// Hide the Script Recorder panel without discarding an unsaved manual draft.
pub(crate) fn close(app: &mut SolveApp) {
    if let Some(panel) = &mut app.recorder_panel {
        panel.open = false;
        panel.focus_pending = false;
    }
}

pub(crate) fn available(app: &SolveApp) -> bool {
    app.recorder_panel.as_ref().is_some_and(|p| p.open && p.document == app.session.document_id)
}

pub(crate) fn focus_pending(app: &SolveApp) -> bool {
    app.recorder_panel.as_ref().is_some_and(|p| p.open && p.document == app.session.document_id && p.focus_pending)
}

pub(crate) fn set_focus_pending(app: &mut SolveApp, pending: bool) {
    if let Some(p) = &mut app.recorder_panel
        && p.document == app.session.document_id
    {
        p.focus_pending = pending;
    }
}

/// Draw the Script Recorder inside the shared panel host.
pub(crate) fn shared_content(app: &mut SolveApp, ui: &mut egui::Ui) {
    let Some(mut panel) = app.recorder_panel.take().filter(|p| p.open && p.document == app.session.document_id) else {
        return;
    };
    body(app, ui, &mut panel);
    app.recorder_panel = Some(panel);
}

const STEPS_MAX_HEIGHT: f32 = 140.0;
pub(crate) const DEFAULT_WIDTH: f32 = 470.0;
pub(crate) const DEFAULT_HEIGHT: f32 = 460.0;

enum FooterAction {
    Replay,
    Check,
    Copy,
    Load,
    ExportTs,
    ExportJson,
}

enum TransportAction {
    Record,
    ConfirmOverwriteStart,
    ConfirmOverwriteSaveAndStart,
    ConfirmOverwriteCancel,
    Pause,
    Resume,
    Stop,
    Clear,
    SetCollapseUndo(bool),
    SetIncludeReads(bool),
    ToggleStep(u64, bool),
    DeleteStep(u64),
    ResetCode,
}

fn body(app: &mut SolveApp, ui: &mut egui::Ui, p: &mut RecorderPanel) {
    p.sync_from_session(app);
    let top = ui.cursor().top();
    let has_code = (p.code_dirty && !p.code_draft.trim().is_empty()) || app.session.recorder.enabled_count() > 0;
    let footer_rows = if ui.available_width() < 430.0 { 2 } else { 1 };
    let footer = ui_kit::Panel::pinned_footer(ui, "recorder-actions", footer_rows, |ui| footer_actions(ui, has_code));

    let mut action: Option<TransportAction> = None;
    let t = Tokens::get();
    let total_avail = ui.available_height().max(120.0);

    // 1. Transport buttons at a fixed left position (never jump as the step count grows),
    // followed by the live state dot, label, and step count.
    let state = app.session.recorder.state;
    let total = app.session.recorder.steps.len();
    let enabled = app.session.recorder.enabled_count();
    ui.horizontal_wrapped(|ui| {
        match state {
            RecorderState::Idle => {
                let rec_btn = ui_kit::button(ui, tr!("recorder.record"), ui_kit::Button::Primary);
                solidcraft_ui_registry::publish_target("recorder:record", rec_btn.rect);
                crate::panel_runtime::register_content_focus(ui.ctx(), &rec_btn);
                if rec_btn.clicked() {
                    action = Some(TransportAction::Record);
                }
                if total > 0 {
                    let clear_btn = ui_kit::button(ui, tr!("recorder.clear"), ui_kit::Button::Normal);
                    solidcraft_ui_registry::publish_target("recorder:clear", clear_btn.rect);
                    crate::panel_runtime::register_content_focus(ui.ctx(), &clear_btn);
                    if clear_btn.clicked() {
                        action = Some(TransportAction::Clear);
                    }
                }
            }
            RecorderState::Recording => {
                let pause_btn = ui_kit::button(ui, tr!("recorder.pause"), ui_kit::Button::Normal);
                solidcraft_ui_registry::publish_target("recorder:pause", pause_btn.rect);
                crate::panel_runtime::register_content_focus(ui.ctx(), &pause_btn);
                if pause_btn.clicked() {
                    action = Some(TransportAction::Pause);
                }
                let stop_btn = ui_kit::button(ui, tr!("recorder.stop"), ui_kit::Button::DangerOutlined);
                solidcraft_ui_registry::publish_target("recorder:stop", stop_btn.rect);
                crate::panel_runtime::register_content_focus(ui.ctx(), &stop_btn);
                if stop_btn.clicked() {
                    action = Some(TransportAction::Stop);
                }
            }
            RecorderState::Paused => {
                let resume_btn = ui_kit::button(ui, tr!("recorder.resume"), ui_kit::Button::Primary);
                solidcraft_ui_registry::publish_target("recorder:resume", resume_btn.rect);
                crate::panel_runtime::register_content_focus(ui.ctx(), &resume_btn);
                if resume_btn.clicked() {
                    action = Some(TransportAction::Resume);
                }
                let stop_btn = ui_kit::button(ui, tr!("recorder.stop"), ui_kit::Button::DangerOutlined);
                solidcraft_ui_registry::publish_target("recorder:stop", stop_btn.rect);
                crate::panel_runtime::register_content_focus(ui.ctx(), &stop_btn);
                if stop_btn.clicked() {
                    action = Some(TransportAction::Stop);
                }
            }
        }
        ui.add_space(4.0);
        let (dot_color, state_label) = match state {
            RecorderState::Recording => (t.error, tr!("recorder.state_recording")),
            RecorderState::Paused => (t.warning, tr!("recorder.state_paused")),
            RecorderState::Idle => (t.text_dim, tr!("recorder.state_idle")),
        };
        let (dot_rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
        ui.painter().circle_filled(dot_rect.center(), 4.0, dot_color);
        ui.label(RichText::new(state_label).strong().color(dot_color));

        let count_text = if total == 1 && enabled == 1 {
            tr!("recorder.step_count_one").to_owned()
        } else {
            tr!("recorder.step_count", enabled = &enabled.to_string(), total = &total.to_string())
        };
        ui.label(RichText::new(count_text).color(t.text_dim));

        if total > 0 {
            let (cap_label, cap_color) = match app.session.recorder.capability_audit() {
                CapabilityTier::PureModelling => (tr!("recorder.cap_pure"), t.form_success),
                CapabilityTier::SessionScript => (tr!("recorder.cap_session"), t.accent),
                CapabilityTier::NeedsPlugin => (tr!("recorder.cap_needs_plugin"), t.warning),
            };
            ui.label(RichText::new(cap_label).size(t.font_small).color(cap_color));
        }
    });

    let mut collapse_undo = app.session.recorder.collapse_undo;
    let mut include_reads = app.session.recorder.include_reads;
    ui.horizontal_wrapped(|ui| {
        if ui_kit::checkbox(ui, tr!("recorder.collapse_undo"), &mut collapse_undo).changed() {
            action = Some(TransportAction::SetCollapseUndo(collapse_undo));
        }
        if ui_kit::checkbox(ui, tr!("recorder.include_reads"), &mut include_reads).changed() {
            action = Some(TransportAction::SetIncludeReads(include_reads));
        }
    });

    if app.session.recorder.truncated {
        ui_kit::text(ui, tr!("recorder.truncated"), ui_kit::Text::Note("recorder-truncated"));
    }

    if p.confirm_overwrite {
        ui.add_space(4.0);
        egui::Frame::new()
            .fill(t.input_fill())
            .stroke(egui::Stroke::new(1.0, t.warning))
            .corner_radius(t.radius_sm)
            .inner_margin(egui::Margin::same(t.form_inset as i8))
            .show(ui, |ui| {
                let count = total.to_string();
                ui.label(RichText::new(tr!("recorder.overwrite_warning", count = &count)).color(t.warning));
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    let save_btn = ui_kit::button(ui, tr!("recorder.overwrite_save"), ui_kit::Button::Primary);
                    solidcraft_ui_registry::publish_target("recorder:overwrite_save", save_btn.rect);
                    if save_btn.clicked() {
                        action = Some(TransportAction::ConfirmOverwriteSaveAndStart);
                    }
                    let erase_btn = ui_kit::button(ui, tr!("recorder.overwrite_discard"), ui_kit::Button::Normal);
                    solidcraft_ui_registry::publish_target("recorder:overwrite_discard", erase_btn.rect);
                    if erase_btn.clicked() {
                        action = Some(TransportAction::ConfirmOverwriteStart);
                    }
                    let cancel_btn = ui_kit::button(ui, tr!("recorder.overwrite_cancel"), ui_kit::Button::Ghost);
                    solidcraft_ui_registry::publish_target("recorder:overwrite_cancel", cancel_btn.rect);
                    if cancel_btn.clicked() {
                        action = Some(TransportAction::ConfirmOverwriteCancel);
                    }
                });
            });
    }

    ui.separator();

    // 2. Recorded steps list (auto-shrinks to content, capped so the code editor stays spacious).
    ui.label(RichText::new(tr!("recorder.steps_heading")).strong());
    let steps_cap = (total_avail * 0.34).clamp(48.0, STEPS_MAX_HEIGHT);
    egui::ScrollArea::vertical().id_salt("recorder-steps").min_scrolled_height(0.0).max_height(steps_cap).show(ui, |ui| {
        if app.session.recorder.steps.is_empty() {
            ui_kit::text(ui, tr!("recorder.empty"), ui_kit::Text::Note("recorder-empty"));
        } else {
            for (idx, step) in app.session.recorder.steps.iter().enumerate() {
                ui.push_id(step.id, |ui| {
                    ui.horizontal(|ui| {
                        let mut on = step.enabled;
                        if ui_kit::checkbox(ui, "", &mut on).changed() {
                            action = Some(TransportAction::ToggleStep(step.id, on));
                        }
                        let num = format!("{}.", idx + 1);
                        let label_color = if step.enabled { t.text } else { t.text_dim };
                        ui.label(RichText::new(num).color(t.text_dim));
                        ui.label(RichText::new(&step.label).strong().color(label_color));
                        if !step.pick_hints.is_empty() {
                            let has_exact = step.pick_hints.iter().any(|h| h.mode == PickMode::Exact);
                            let has_semantic = step.pick_hints.iter().any(|h| h.mode == PickMode::Semantic);
                            let has_input = step.pick_hints.iter().any(|h| h.mode == PickMode::Input);
                            let (badge, color) = if has_exact {
                                (tr!("recorder.pick_exact"), t.warning)
                            } else if has_input {
                                (tr!("recorder.pick_input"), t.accent)
                            } else if has_semantic {
                                (tr!("recorder.pick_semantic"), t.form_success)
                            } else {
                                (tr!("recorder.pick_exact"), t.text_dim)
                            };
                            let tip = step.pick_hints.iter().map(|h| h.reason.as_str()).collect::<Vec<_>>().join("\n");
                            ui.label(RichText::new(badge).size(t.font_small).color(color)).backing_on_hover_text(tip);
                        }
                        let summary = summarize_params(&step.params);
                        if !summary.is_empty() {
                            let avail = (ui.available_width() - 28.0).max(32.0);
                            ui.scope(|ui| {
                                ui.set_max_width(avail);
                                ui.add(egui::Label::new(RichText::new(summary).monospace().size(t.font_small).color(t.text_dim)).truncate());
                            });
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let del = ui_kit::button(ui, "×", ui_kit::Button::Ghost).backing_on_hover_text(tr!("recorder.delete_step"));
                            if del.clicked() {
                                action = Some(TransportAction::DeleteStep(step.id));
                            }
                        });
                    });
                });
            }
        }
    });

    ui.separator();

    // 3. Live editable TypeScript view filling all remaining height down to the pinned footer.
    ui.horizontal(|ui| {
        ui.label(RichText::new(tr!("recorder.code_heading")).strong());
        if p.code_dirty {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let reset = ui_kit::button(ui, tr!("recorder.reset_code"), ui_kit::Button::Ghost);
                if reset.clicked() {
                    action = Some(TransportAction::ResetCode);
                }
            });
        }
    });
    if let Some((is_err, msg)) = &p.feedback {
        let color = if *is_err { t.error } else { t.form_success };
        ui.label(RichText::new(msg).color(color));
    }
    if !p.preflight_issues.is_empty() {
        egui::ScrollArea::vertical().id_salt("recorder-issues").max_height(72.0).show(ui, |ui| {
            for issue in &p.preflight_issues {
                ui.label(RichText::new(issue).monospace().size(t.font_small).color(t.error));
            }
        });
    }
    let code_height = ui.available_height().max(72.0);
    let rows = (code_height / ui_kit::row_height()).floor().clamp(3.0, 16.0) as usize;
    let code_id = ui.make_persistent_id("recorder-ts-code");
    let code_resp = egui::ScrollArea::vertical()
        .id_salt("recorder-code-scroll")
        .min_scrolled_height(0.0)
        .max_height(code_height)
        .auto_shrink([false, false])
        .show(ui, |ui| ui_kit::text_area(ui, tr!("recorder.code_heading"), code_id, &mut p.code_draft, rows, MAX_SOURCE_BYTES))
        .inner;
    solidcraft_ui_registry::publish_target("recorder:code", code_resp.rect);
    if code_resp.changed() {
        p.code_dirty = true;
        p.preflight_issues.clear();
        p.feedback = None;
    }

    // Apply panel actions through the engine command surface.
    if let Some(act) = action {
        handle_transport(app, p, act);
    }
    if let Some(act) = footer.inner {
        handle_footer(app, ui, p, act);
    }

    let used_height = ui.cursor().top() - top;
    let footer_height = footer.response.rect.height();
    let natural = used_height + footer_height;
    crate::panel_runtime::report_content_extent(ui, top, natural.max(DEFAULT_HEIGHT), false);
}

fn footer_actions(ui: &mut egui::Ui, has_code: bool) -> Option<FooterAction> {
    ui.horizontal_wrapped(|ui| {
        let mut chosen = None;
        ui.add_enabled_ui(has_code, |ui| {
            let replay = ui_kit::button(ui, tr!("recorder.replay"), ui_kit::Button::Primary);
            solidcraft_ui_registry::publish_target("recorder:replay", replay.rect);
            crate::panel_runtime::register_content_focus(ui.ctx(), &replay);
            if replay.clicked() {
                chosen = Some(FooterAction::Replay);
            }
            let check = ui_kit::button(ui, tr!("recorder.check"), ui_kit::Button::Normal);
            solidcraft_ui_registry::publish_target("recorder:check", check.rect);
            crate::panel_runtime::register_content_focus(ui.ctx(), &check);
            if check.clicked() {
                chosen = Some(FooterAction::Check);
            }
            let copy = ui_kit::button(ui, tr!("recorder.copy"), ui_kit::Button::Normal);
            solidcraft_ui_registry::publish_target("recorder:copy", copy.rect);
            crate::panel_runtime::register_content_focus(ui.ctx(), &copy);
            if copy.clicked() {
                chosen = Some(FooterAction::Copy);
            }
        });
        let load = ui_kit::button(ui, tr!("recorder.load"), ui_kit::Button::Normal);
        solidcraft_ui_registry::publish_target("recorder:load", load.rect);
        crate::panel_runtime::register_content_focus(ui.ctx(), &load);
        if load.clicked() {
            chosen = Some(FooterAction::Load);
        }
        ui.add_enabled_ui(has_code, |ui| {
            let exp_ts = ui_kit::button(ui, tr!("recorder.export_ts"), ui_kit::Button::Normal);
            solidcraft_ui_registry::publish_target("recorder:export_ts", exp_ts.rect);
            crate::panel_runtime::register_content_focus(ui.ctx(), &exp_ts);
            if exp_ts.clicked() {
                chosen = Some(FooterAction::ExportTs);
            }
            let exp_json = ui_kit::button(ui, tr!("recorder.export_json"), ui_kit::Button::Normal);
            solidcraft_ui_registry::publish_target("recorder:export_json", exp_json.rect);
            crate::panel_runtime::register_content_focus(ui.ctx(), &exp_json);
            if exp_json.clicked() {
                chosen = Some(FooterAction::ExportJson);
            }
        });
        chosen
    })
    .inner
}

fn handle_transport(app: &mut SolveApp, p: &mut RecorderPanel, act: TransportAction) {
    p.feedback = None;
    p.preflight_issues.clear();
    match act {
        TransportAction::Record => {
            if !app.session.recorder.steps.is_empty() || p.code_dirty {
                p.confirm_overwrite = true;
            } else {
                start_fresh_recording(app, p);
            }
        }
        TransportAction::ConfirmOverwriteStart => {
            p.confirm_overwrite = false;
            start_fresh_recording(app, p);
        }
        TransportAction::ConfirmOverwriteSaveAndStart => {
            export_file(app, p, "ts_script", "recorded-script.ts", "ts", true);
        }
        TransportAction::ConfirmOverwriteCancel => {
            p.confirm_overwrite = false;
        }
        TransportAction::Pause => {
            p.confirm_overwrite = false;
            if let Err(e) = app.run("recorder.pause", json!({})) {
                p.feedback = Some((true, e));
            }
        }
        TransportAction::Resume => {
            p.confirm_overwrite = false;
            if let Err(e) = app.run("recorder.resume", json!({})) {
                p.feedback = Some((true, e));
            }
        }
        TransportAction::Stop => {
            p.confirm_overwrite = false;
            if let Err(e) = app.run("recorder.stop", json!({})) {
                p.feedback = Some((true, e));
            }
        }
        TransportAction::Clear => {
            p.confirm_overwrite = false;
            p.code_dirty = false;
            if let Err(e) = app.run("recorder.discard", json!({})) {
                p.feedback = Some((true, e));
            }
        }
        TransportAction::SetCollapseUndo(v) => {
            app.session.recorder.collapse_undo = v;
        }
        TransportAction::SetIncludeReads(v) => {
            app.session.recorder.include_reads = v;
        }
        TransportAction::ToggleStep(id, enabled) => {
            if let Err(e) = app.run("recorder.edit_step", json!({ "id": id, "enabled": enabled })) {
                p.feedback = Some((true, e));
            }
        }
        TransportAction::DeleteStep(id) => {
            if let Err(e) = app.run("recorder.edit_step", json!({ "id": id, "delete": true })) {
                p.feedback = Some((true, e));
            }
        }
        TransportAction::ResetCode => {
            p.code_dirty = false;
            p.code_draft = app.session.recorder.emit_typescript();
        }
    }
}

fn handle_footer(app: &mut SolveApp, ui: &mut egui::Ui, p: &mut RecorderPanel, act: FooterAction) {
    match act {
        FooterAction::Replay => {
            p.preflight_issues.clear();
            let params = if p.code_dirty { json!({ "source": p.code_draft }) } else { json!({}) };
            match app.run("recorder.replay", params) {
                Ok(reply) => {
                    let count = reply["commands_run"].as_u64().unwrap_or(0).to_string();
                    let changed = reply["changed"].as_bool().unwrap_or(false);
                    let msg = if changed { tr!("recorder.replayed", count = &count) } else { tr!("recorder.replayed_no_change", count = &count) };
                    p.feedback = Some((false, msg));
                }
                Err(e) => {
                    p.feedback = Some((true, e));
                }
            }
        }
        FooterAction::Check => {
            p.preflight_issues.clear();
            match app.run("recorder.preflight", json!({ "source": p.code_draft })) {
                Ok(reply) => {
                    if reply["ok"].as_bool() == Some(true) {
                        let count = reply["commands_checked"].as_u64().unwrap_or(0).to_string();
                        p.feedback = Some((false, tr!("recorder.check_ok", count = &count)));
                    } else {
                        p.feedback = None;
                        if let Some(issues) = reply["issues"].as_array() {
                            for issue in issues {
                                let line = issue["line"].as_u64().unwrap_or(1);
                                let col = issue["column"].as_u64().unwrap_or(1);
                                let msg = issue["message"].as_str().unwrap_or_default();
                                p.preflight_issues.push(format!("line {line}:{col}: {msg}"));
                            }
                        }
                    }
                }
                Err(e) => {
                    p.feedback = Some((true, e));
                }
            }
        }
        FooterAction::Copy => {
            ui.ctx().copy_text(p.code_draft.clone());
            p.feedback = Some((false, tr!("recorder.copied").to_owned()));
        }
        FooterAction::Load => load_file(app, p),
        FooterAction::ExportTs => export_file(app, p, "ts_script", "recorded-script.ts", "ts", false),
        FooterAction::ExportJson => export_file(app, p, "script_json", "recorded-script.json", "json", false),
    }
}

fn load_file(app: &mut SolveApp, p: &RecorderPanel) {
    let document = p.document.clone();
    app.pick_open_for(&["ts"], move |app, path| {
        let Some(path) = path else {
            return;
        };
        if app.session.document_id != document {
            return;
        }
        match solidcraft_engine::io::vfs::read_to_string(&path, MAX_SOURCE_BYTES) {
            Ok(source) => {
                let mut issues_out = Vec::new();
                let mut preflight_err = None;
                match app.run("recorder.preflight", json!({ "source": source })) {
                    Ok(reply) => {
                        if reply["ok"].as_bool() != Some(true)
                            && let Some(issues) = reply["issues"].as_array()
                        {
                            for issue in issues {
                                let line = issue["line"].as_u64().unwrap_or(1);
                                let col = issue["column"].as_u64().unwrap_or(1);
                                let msg = issue["message"].as_str().unwrap_or_default();
                                issues_out.push(format!("line {line}:{col}: {msg}"));
                            }
                        }
                    }
                    Err(e) => preflight_err = Some(e),
                }
                if let Some(panel) = &mut app.recorder_panel
                    && panel.document == document
                {
                    panel.code_draft = source;
                    panel.code_dirty = true;
                    panel.confirm_overwrite = false;
                    panel.preflight_issues = issues_out;
                    panel.feedback = if let Some(err) = preflight_err {
                        Some((true, err))
                    } else if panel.preflight_issues.is_empty() {
                        Some((false, tr!("recorder.loaded", path = &path)))
                    } else {
                        None
                    };
                }
            }
            Err(e) => {
                if let Some(panel) = &mut app.recorder_panel
                    && panel.document == document
                {
                    panel.feedback = Some((true, e.to_string()));
                }
            }
        }
    });
}

fn start_fresh_recording(app: &mut SolveApp, p: &mut RecorderPanel) {
    p.code_dirty = false;
    let params = json!({
        "include_reads": app.session.recorder.include_reads,
        "collapse_undo": app.session.recorder.collapse_undo,
    });
    if let Err(e) = app.run("recorder.start", params) {
        p.feedback = Some((true, e));
    }
}

fn export_file(app: &mut SolveApp, p: &RecorderPanel, format: &'static str, default_name: &str, ext: &'static str, start_after: bool) {
    let document = p.document.clone();
    let custom_source = (format == "ts_script" && p.code_dirty).then(|| p.code_draft.clone());
    app.pick_save(default_name, &[ext], move |app, path| {
        if let Some(path) = path
            && app.session.document_id == document
        {
            let mut params = json!({ "format": format, "path": path });
            if let Some(src) = custom_source {
                params["source"] = Value::String(src);
            }
            match app.run("recorder.export", params) {
                Ok(reply) => {
                    let saved = reply["path"].as_str().unwrap_or_default();
                    let msg = tr!("recorder.exported", path = saved);
                    if start_after {
                        let start_params = json!({
                            "include_reads": app.session.recorder.include_reads,
                            "collapse_undo": app.session.recorder.collapse_undo,
                        });
                        if let Some(panel) = &mut app.recorder_panel
                            && panel.document == document
                        {
                            panel.confirm_overwrite = false;
                            panel.code_dirty = false;
                        }
                        match app.run("recorder.start", start_params) {
                            Ok(_) => {
                                if let Some(panel) = &mut app.recorder_panel
                                    && panel.document == document
                                {
                                    panel.feedback = Some((false, msg));
                                }
                            }
                            Err(e) => {
                                if let Some(panel) = &mut app.recorder_panel
                                    && panel.document == document
                                {
                                    panel.feedback = Some((true, e));
                                }
                            }
                        }
                    } else if let Some(panel) = &mut app.recorder_panel
                        && panel.document == document
                    {
                        panel.feedback = Some((false, msg));
                    }
                }
                Err(e) => {
                    if let Some(panel) = &mut app.recorder_panel
                        && panel.document == document
                    {
                        panel.feedback = Some((true, e));
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::scenario::Harness;

    #[test]
    fn script_recorder_panel_records_checks_and_replays_in_one_undo_step() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({ "width": 1280, "height": 720 }));
        h.step(&json!({ "start": "recorder.start" })).unwrap();
        h.frames(4);
        assert!(super::available(&h.app), "Script Recorder panel opens via ui.start");

        // Start recording through the panel button.
        h.step(&json!({ "click": { "handle": "recorder:record" } })).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.recorder.state, solidcraft_engine::recorder::RecorderState::Recording);

        // Model two features while recording.
        h.app.run("solid.box", json!({ "length": 30, "width": 20, "height": 10, "body_name": "Block" })).unwrap();
        h.app.run("solid.cylinder", json!({ "diameter": 8, "height": 15, "base": [15, 10, 10], "operation": "join" })).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.recorder.steps.len(), 2);

        // Stop recording and run preflight check from the panel.
        h.step(&json!({ "click": { "handle": "recorder:stop" } })).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.recorder.state, solidcraft_engine::recorder::RecorderState::Idle);
        h.step(&json!({ "click": { "handle": "recorder:check" } })).unwrap();
        h.frames(2);
        let panel = h.app.recorder_panel.as_ref().unwrap();
        assert!(panel.preflight_issues.is_empty(), "{:?}", panel.preflight_issues);
        assert!(panel.feedback.as_ref().is_some_and(|(err, _)| !err), "{:?}", panel.feedback);

        // Undo the two manual steps, then replay from the panel button -> 1 Undo step.
        h.app.run("edit.undo", json!({})).unwrap();
        h.app.run("edit.undo", json!({})).unwrap();
        assert!(h.app.session.doc.features.is_empty());

        h.step(&json!({ "click": { "handle": "recorder:replay" } })).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.doc.features.len(), 2);
        assert_eq!(h.app.session.undo.len(), 1);
    }

    #[test]
    fn script_recorder_panel_fits_small_window_cleanly() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({ "width": 860, "height": 560 }));
        h.step(&json!({ "start": "recorder.start" })).unwrap();
        h.frames(4);
        assert!(super::available(&h.app));
        // Clicking record and stop still works in compact layout.
        h.step(&json!({ "click": { "handle": "recorder:record" } })).unwrap();
        h.frames(2);
        h.step(&json!({ "click": { "handle": "recorder:stop" } })).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.recorder.state, solidcraft_engine::recorder::RecorderState::Idle);
    }

    #[test]
    fn clicking_record_with_existing_steps_warns_before_erasing() {
        let mut h = Harness::new();
        h.call("ui.resize", json!({ "width": 1280, "height": 720 }));
        h.step(&json!({ "start": "recorder.start" })).unwrap();
        h.frames(2);
        h.step(&json!({ "click": { "handle": "recorder:record" } })).unwrap();
        h.app.run("solid.box", json!({ "length": 10, "width": 10, "height": 10 })).unwrap();
        h.step(&json!({ "click": { "handle": "recorder:stop" } })).unwrap();
        h.frames(2);
        assert_eq!(h.app.session.recorder.steps.len(), 1);

        // Clicking Record with existing steps shows the overwrite warning and keeps steps intact.
        h.step(&json!({ "click": { "handle": "recorder:record" } })).unwrap();
        h.frames(2);
        assert!(h.app.recorder_panel.as_ref().unwrap().confirm_overwrite);
        assert_eq!(h.app.session.recorder.state, solidcraft_engine::recorder::RecorderState::Idle);
        assert_eq!(h.app.session.recorder.steps.len(), 1);

        // Cancel dismisses the warning without erasing.
        h.step(&json!({ "click": { "handle": "recorder:overwrite_cancel" } })).unwrap();
        h.frames(2);
        assert!(!h.app.recorder_panel.as_ref().unwrap().confirm_overwrite);
        assert_eq!(h.app.session.recorder.steps.len(), 1);

        // Erase & Record starts a fresh empty recording.
        h.step(&json!({ "click": { "handle": "recorder:record" } })).unwrap();
        h.frames(2);
        h.step(&json!({ "click": { "handle": "recorder:overwrite_discard" } })).unwrap();
        h.frames(2);
        assert!(!h.app.recorder_panel.as_ref().unwrap().confirm_overwrite);
        assert_eq!(h.app.session.recorder.state, solidcraft_engine::recorder::RecorderState::Recording);
        assert!(h.app.session.recorder.steps.is_empty());
    }
}
