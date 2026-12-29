//! Conversation history dialog for opening or deleting archived Assistant chats.

use egui::{Id, RichText};
use solidcraft_theme::Tokens;

use super::AgentChat;
use super::panel::PanelAction;
use crate::ui_kit;

pub(super) fn history_dialog(chat: &mut AgentChat, ctx: &egui::Context) {
    if !chat.history_open {
        return;
    }
    let t = Tokens::get();
    let entries = chat.history_entries.clone();
    let now = crate::now_ms();
    let mut open_id: Option<String> = None;
    let mut delete_id: Option<String> = None;
    let mut ask_confirm_id: Option<String> = None;
    let mut cancel_confirm = false;
    let needs_discard_confirm = chat.has_unarchived_unsent_work();
    let confirming = chat.history_confirm_open.clone();
    let (closed, action) = ui_kit::Confirm::new(Id::unique("sc_assistant_history"), "restore", tr!("ui.agent_chat_history_title"))
        .actions(tr!("ui.close"), "", None)
        .show(ctx, true, |ui| {
            if entries.is_empty() {
                ui_kit::text(ui, tr!("ui.agent_chat_history_empty"), ui_kit::Text::Report("assistant_history_empty", false));
                return;
            }
            if let Some(pending_id) = confirming.as_deref() {
                ui_kit::assistant_tool_detail(ui, |ui| {
                    ui.set_min_width(ui.available_width().max(260.0));
                    ui.add(egui::Label::new(RichText::new(tr!("ui.agent_chat_history_confirm_discard")).color(t.text).size(t.font_body)).wrap());
                    ui.horizontal(|ui| {
                        if ui_kit::button(ui, tr!("ui.agent_chat_history_open_anyway"), ui_kit::Button::Primary).clicked() {
                            open_id = Some(pending_id.to_string());
                        }
                        if ui_kit::button(ui, tr!("ui.cancel"), ui_kit::Button::Ghost).clicked() {
                            cancel_confirm = true;
                        }
                    });
                });
                ui.add_space(t.space_8);
            }
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = t.space_8;
                for entry in &entries {
                    ui_kit::assistant_tool_detail(ui, |ui| {
                        ui.set_min_width(ui.available_width().max(260.0));
                        let title = if entry.title.is_empty() { tr!("ui.agent_chat_history_untitled") } else { entry.title.as_str() };
                        ui.add(egui::Label::new(RichText::new(title).color(t.text).strong().size(t.font_body)).truncate());
                        let msgs = if entry.message_count == 1 {
                            tr!("ui.agent_chat_history_messages_one").to_string()
                        } else {
                            solidcraft_ui_text::format("ui.agent_chat_history_messages", &[("n", &entry.message_count.to_string())])
                        };
                        let stamp = super::times::Stamp { at: entry.updated_at as f64, took: None };
                        let mut meta_parts = vec![msgs];
                        if !entry.model.is_empty() {
                            meta_parts.push(entry.model.clone());
                        } else if let Some(agent) = &entry.agent_id {
                            meta_parts.push(agent.clone());
                        }
                        if let Some(ago) = super::times::ago(&stamp, now) {
                            meta_parts.push(ago);
                        }
                        ui.label(RichText::new(meta_parts.join(" · ")).color(t.text_dim).size(t.font_small));
                        ui.horizontal(|ui| {
                            if ui_kit::button(ui, tr!("ui.agent_chat_history_open"), ui_kit::Button::Primary).clicked() {
                                if needs_discard_confirm {
                                    ask_confirm_id = Some(entry.id.clone());
                                } else {
                                    open_id = Some(entry.id.clone());
                                }
                            }
                            if ui_kit::button(ui, tr!("ui.agent_chat_history_delete"), ui_kit::Button::Ghost).clicked() {
                                delete_id = Some(entry.id.clone());
                            }
                        });
                    });
                }
            });
        });
    if let Some(id) = open_id {
        chat.history_confirm_open = None;
        chat.actions.push(PanelAction::RestoreArchive(id));
    } else if let Some(id) = delete_id {
        if chat.history_confirm_open.as_deref() == Some(id.as_str()) {
            chat.history_confirm_open = None;
        }
        chat.actions.push(PanelAction::DeleteArchive(id));
    } else if let Some(id) = ask_confirm_id {
        chat.history_confirm_open = Some(id);
    } else if cancel_confirm {
        chat.history_confirm_open = None;
    }
    if closed || action != ui_kit::Action::None {
        chat.history_open = false;
        chat.history_confirm_open = None;
    }
}
