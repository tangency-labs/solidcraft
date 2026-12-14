//! A right-click keeps selected label text, for a menu that copies it (#10882). Not a drawn
//! element, so it lives outside the element files the gallery guard checks.
//!
//! egui starts a new label selection on a press of any button, so a right-click on selected text
//! put the caret where it landed and the menu had nothing to copy. A text area whose menu acts on
//! the selection says so each pass ([`keep_selection_on_right_click`]). A right press there, while
//! label text is selected, waits for its release; both then reach egui in one pass, and the
//! selection that press collapsed is put back as that pass ends. The menu still opens on the
//! release as before. [`selected_label_text`] is the selected text, as the platform was last told
//! it, for the menu's Copy row. Stock egui, through its plugin hooks.
use egui::text_selection::LabelSelectionState;
use egui::{Context, Event, LayerId, OutputCommand, PointerButton, Rect, ViewportId};
use std::collections::HashMap;

type Areas = Vec<(u64, ViewportId, LayerId, Rect)>;

fn areas_id() -> egui::Id {
    egui::Id::unique("sc_keep_selection_areas")
}

/// The selectable text under `response` keeps its selection when right-clicked there: call it
/// each pass the area is shown, with the response its right-click menu hangs on.
pub fn keep_selection_on_right_click(response: &egui::Response) {
    let ctx = &response.ctx;
    if ctx.plugin_opt::<KeepSelection>().is_none() {
        ctx.add_plugin(KeepSelection::default());
    }
    let (pass, viewport) = (ctx.cumulative_pass_nr(), ctx.viewport_id());
    ctx.data_mut(|d| {
        let areas = d.get_temp_mut_or_default::<Areas>(areas_id());
        areas.retain(|(seen, ..)| seen.saturating_add(1) >= pass);
        areas.push((pass, viewport, response.layer_id, response.rect));
    });
}

/// The selected label text in this viewport, once its selection has settled; `None` without one
/// or while a press may be starting a new one.
pub fn selected_label_text(ctx: &Context) -> Option<String> {
    let keeper = ctx.plugin_opt::<KeepSelection>()?;
    keeper.lock().settled.get(&ctx.viewport_id()).cloned()
}

#[derive(Default)]
struct KeepSelection {
    /// A right press waiting for its release, per viewport.
    held: HashMap<ViewportId, Event>,
    /// The selection to put back once the pass that got the held press ends.
    restore: Option<(ViewportId, LabelSelectionState)>,
    settled: HashMap<ViewportId, String>,
}

impl egui::Plugin for KeepSelection {
    fn debug_name(&self) -> &'static str {
        "solidcraft_keep_selection"
    }

    fn input_hook(&mut self, ctx: &Context, input: &mut egui::RawInput) {
        let viewport = input.viewport_id;
        let areas = ctx.data(|d| d.get_temp::<Areas>(areas_id())).unwrap_or_default();
        let in_area =
            |pos: egui::Pos2| areas.iter().any(|(_, v, layer, rect)| *v == viewport && rect.contains(pos) && ctx.layer_id_at(pos) == Some(*layer));
        let mut events = Vec::with_capacity(input.events.len() + 1);
        for event in std::mem::take(&mut input.events) {
            match &event {
                Event::PointerButton { pos, button: PointerButton::Secondary, pressed: true, .. }
                    if !self.held.contains_key(&viewport) && in_area(*pos) && ctx.plugin::<LabelSelectionState>().lock().has_selection() =>
                {
                    self.held.insert(viewport, event);
                    continue;
                }
                Event::PointerButton { pos, button: PointerButton::Primary, pressed: true, modifiers } => {
                    self.settled.remove(&viewport);
                    // egui updates an existing selection inside `cursor_for` before reading
                    // `old_range`, so starting a new unshifted selection while another label is
                    // selected leaves `selection_is_dirty` false and skips `TextSelectionSettled`.
                    if !modifiers.shift && in_area(*pos) {
                        ctx.plugin::<LabelSelectionState>().lock().clear_selection();
                    }
                }
                Event::Key { key: egui::Key::Escape, pressed: true, .. } => {
                    self.settled.remove(&viewport);
                }
                _ => {}
            }
            let flush = matches!(event, Event::PointerButton { .. } | Event::PointerGone | Event::WindowFocused(false));
            if flush && let Some(press) = self.held.remove(&viewport) {
                self.restore = Some((viewport, ctx.plugin::<LabelSelectionState>().lock().clone()));
                events.push(press);
            }
            events.push(event);
        }
        input.events = events;
    }

    fn output_hook(&mut self, ctx: &Context, output: &mut egui::FullOutput) {
        let viewport = ctx.viewport_id();
        let labels = ctx.plugin::<LabelSelectionState>();
        let mut labels = labels.lock();
        if let Some((_, kept)) = self.restore.take_if(|(v, _)| *v == viewport) {
            *labels = kept;
            ctx.request_repaint();
        }
        for command in &output.platform_output.commands {
            if let OutputCommand::TextSelectionSettled(text) = command {
                self.settled.insert(viewport, text.clone());
            }
        }
        if !labels.has_selection() {
            self.settled.remove(&viewport);
        }
    }
}

#[cfg(test)]
#[path = "selection_menu_tests.rs"]
mod tests;
