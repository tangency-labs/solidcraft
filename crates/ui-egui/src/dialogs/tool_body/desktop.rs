//! The native host for semantic tool definitions.

use super::{FieldsSink, PickLayout, Picks, ToolBody};
use crate::dialogs::{Dialog, PickSlots, input_rows_range, surrender_keyboard_focus};
use crate::prefs::OriginPlaneNames;
use crate::tool_form::{Field, adapter::placeholder, render};
use std::sync::Arc;
use std::time::Duration;

pub(crate) struct DesktopToolBody<'a> {
    ui: &'a mut egui::Ui,
    names: OriginPlaneNames,
    allow_focus: bool,
    pub(crate) enter: bool,
    /// The pick boxes controls show, presented under the fields that reveal them.
    picks: Option<PickSlots>,
}

impl<'a> DesktopToolBody<'a> {
    pub(crate) fn new(ui: &'a mut egui::Ui, names: OriginPlaneNames, allow_focus: bool) -> Self {
        Self { ui, names, allow_focus, enter: false, picks: None }
    }
}

impl ToolBody for DesktopToolBody<'_> {
    fn picks(&mut self, picks: Picks<'_>) {
        let range = picks.roles();
        // input_rows_range renders each visible pick as a GeometryPick field,
        // which already supplies the adapter's node and stable draft ID.
        let show = |ui: &mut egui::Ui| input_rows_range(picks.dialog, ui, picks.session, self.names, range);
        match picks.layout {
            PickLayout::Inline => show(self.ui),
            PickLayout::Highlighted(label) => paint_highlight(self.ui, label, show),
            PickLayout::Group => {
                self.ui.scope(show);
            }
            PickLayout::Scroll { visible_rows } => {
                egui::ScrollArea::vertical()
                    .id_salt("tool_picks_scroll")
                    .max_height(solidcraft_theme::Tokens::get().control_height * visible_rows)
                    .show(self.ui, show);
            }
        }
    }

    fn fields(&mut self, fields: Vec<Field<'_>>) {
        let enter = self.show(fields);
        self.enter |= enter;
    }

    fn show<'a>(&mut self, fields: impl IntoIterator<Item = Field<'a>>) -> bool {
        match &mut self.picks {
            Some(picks) => picks.present(fields, |fields| render(self.ui, fields)),
            None => render(self.ui, fields),
        }
    }

    fn scrub_source(&mut self, key: &str, source: &mut String, draw: impl FnOnce(&mut Self) -> Option<String>) {
        use crate::tool_form::adapter;
        let ctx = self.ui.ctx().clone();
        let phase = adapter::active_phase(&ctx);
        adapter::prepare_expression(&ctx, key, source);
        if let Some(replacement) = draw(self) {
            adapter::scrub_expression(&ctx, key, phase, source, replacement);
        }
    }

    fn note<'a>(&mut self, fields: impl IntoIterator<Item = Field<'a>>) {
        let rect = crate::tool_form::render_region(self.ui, fields);
        reveal_new_note(self.ui, rect);
    }

    fn show_in_view<'a>(&mut self, fields: impl IntoIterator<Item = Field<'a>>, first_frame: &mut Option<u64>) -> bool {
        let shown = self.ui.scope(|ui| render(ui, fields));
        let frame = self.ui.ctx().cumulative_frame_nr();
        // Like a new note, allow for discarded passes and the next frame's panel height.
        if frame <= first_frame.get_or_insert(frame).saturating_add(1) {
            let rect = shown.response.rect;
            self.ui.scroll_to_rect(rect.with_max_y(rect.max.y + crate::ui_kit::Panel::body_fade()), None);
        }
        shown.inner
    }

    fn scrolled(&mut self, id: &str, least_rows: usize, body: impl FnOnce(&mut Self)) {
        let t = solidcraft_theme::Tokens::get();
        // The form's own viewport ends where its footer starts; the room below the fields above is this
        // part's, less the margin the form keeps there. In whole points: a fraction over and the form
        // would scroll too.
        let end = (self.ui.clip_rect().bottom() - t.space_12).floor();
        let room = (end - self.ui.cursor().top()).max(crate::ui_kit::row_height() * least_rows as f32);
        // `body` presents on this host, so the host holds the scrolled part's ui meanwhile.
        let mut form = self.ui.new_child(egui::UiBuilder::new().id_salt((id, "form")));
        std::mem::swap(self.ui, &mut form);
        let shown = egui::ScrollArea::vertical().id_salt(id).max_height(room).auto_shrink([false, true]).show(&mut form, |ui| {
            std::mem::swap(self.ui, ui);
            body(self);
            std::mem::swap(self.ui, ui);
        });
        std::mem::swap(self.ui, &mut form);
        crate::ui_kit::fade_cut_ends(self.ui, &shown, t.dialog_body, true);
        crate::scenario::publish_rect(&format!("dialog:scroll:{id}"), shown.inner_rect);
    }

    fn hold_picks(&mut self, picks: PickSlots) -> Option<PickSlots> {
        self.picks = Some(picks);
        None
    }

    fn release_picks(&mut self) -> Option<PickSlots> {
        self.picks.take()
    }

    fn hide_picks(&mut self, labels: &[&'static str]) {
        if let Some(picks) = &mut self.picks {
            picks.hide(labels);
        }
    }

    fn advance_focus(&mut self, dialog: &Dialog) {
        advance_form_focus(dialog, self.ui, self.allow_focus);
    }

    fn keyboard_elsewhere(&self) -> bool {
        crate::dialogs::keyboard_elsewhere(self.ui)
    }

    fn clear_focus(&mut self) {
        surrender_keyboard_focus(self.ui);
    }

    fn request_frame_after(&self, delay: Duration) {
        self.ui.ctx().request_repaint_after(delay);
    }

    fn time_seconds(&self) -> f64 {
        self.ui.input(|i| i.time)
    }

    fn frame_delta_seconds(&self) -> f64 {
        self.ui.input(|i| f64::from(i.stable_dt))
    }

    fn font_families(&self) -> Option<Arc<Vec<String>>> {
        crate::sketch_text::families(self.ui.ctx())
    }

    fn value_has_focus(&self) -> bool {
        let ctx = self.ui.ctx();
        crate::ui_kit::last_value_field(ctx).is_some_and(|id| ctx.memory(|m| m.has_focus(id)))
    }

    fn editing_value(&self, id: &str) -> bool {
        crate::tool_form::editing_value(self.ui.ctx(), id)
    }

    fn focus_last_value_if_no_canvas_boxes(&mut self, dialog: &mut Dialog) -> bool {
        if crate::canvas::boxes_shown(self.ui.ctx()) {
            return false;
        }
        if let Some(id) = crate::ui_kit::last_value_field(self.ui.ctx()) {
            dialog.give_keyboard(id);
        }
        true
    }

    fn fillet_setback_limit(
        &self,
        session: &crate::dialogs::Session,
        items: &[crate::dialogs::Sel],
        corners: &[crate::dialogs::Vec3],
        radius: f64,
    ) -> Option<f64> {
        crate::dialogs::fillet_least_setback(self.ui.ctx(), session, items, corners, radius)
    }

    fn separator(&mut self) {
        self.ui.separator();
    }

    fn highlighted<'a>(&mut self, name: &str, lit: bool, fields: impl IntoIterator<Item = Field<'a>>) -> bool {
        if lit { paint_highlight(self.ui, name, |ui| render(ui, fields)) } else { self.show(fields) }
    }

    fn shaft_figure(
        &mut self,
        target: &str,
        preview: Option<&solidcraft_engine::cmd::SplinePreview>,
        view: crate::tool_form::shaft_figure::View,
        look: &crate::tool_form::shaft_figure::Look<'_>,
    ) {
        placeholder(self.ui.ctx(), target, target);
        crate::tool_form::shaft_figure::show(self.ui, target, preview, view, look);
    }

    fn end_plate_ends(&mut self, labels: [&str; 2], enabled: [bool; 2]) -> [bool; 2] {
        for (i, label) in labels.iter().enumerate() {
            placeholder(self.ui.ctx(), &format!("end:{i}"), label);
        }
        crate::end_plate_canvas::ends_buttons(self.ui, labels, enabled)
    }

    fn end_plate_plates(&mut self, label: &str, names: &[String], open: &mut bool) {
        placeholder(self.ui.ctx(), "plates", label);
        crate::end_plate_canvas::plates_row(self.ui, label, names, open);
    }

    fn end_plate_preview(&mut self, app: &mut crate::SolveApp, k: &mut crate::dialogs_end_plate::EndPlate) {
        placeholder(self.ui.ctx(), "end_plate_preview", "end_plate_preview");
        crate::end_plate_canvas::show(app, self.ui, k);
    }

    fn gdt_fields(
        &mut self,
        draft: &mut crate::drawing_workspace::gdt::Draft,
        given: &crate::drawing_workspace::gdt::Given<'_>,
    ) -> Option<&'static str> {
        crate::drawing_workspace::gdt::fields(self.ui, draft, given)
    }

    fn popup_visible(&mut self, id: &'static str) {
        let ctx = self.ui.ctx();
        // Read the frame before locking the data: the context's lock is not re-entrant (#26708).
        let frame = ctx.cumulative_frame_nr();
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique(id), frame));
    }

    fn start_drag<T: Send + Sync + 'static>(&mut self, value: T) {
        egui::DragAndDrop::set_payload(self.ui.ctx(), value);
    }

    fn take_drop<T: Send + Sync + 'static>(&mut self) -> Option<Arc<T>> {
        self.ui.input(|i| i.pointer.any_released()).then(|| egui::DragAndDrop::take_payload(self.ui.ctx())).flatten()
    }

    fn block(&mut self, key: &str, title: &str, first: bool, body: impl FnOnce(&mut FieldsSink<'_>)) {
        let rect = crate::tool_form::groups::block(self.ui, key, title, first, |ui| {
            body(&mut |fields| render(ui, fields));
        });
        solidcraft_ui_registry::publish_rect(&format!("dialog:group:{key}"), rect);
    }
}

fn paint_highlight<R>(ui: &mut egui::Ui, label: &str, show: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let background = ui.painter().add(egui::Shape::Noop);
    let top = ui.cursor().top();
    let result = show(ui);
    let t = solidcraft_theme::Tokens::get();
    let rect = egui::Rect::from_x_y_ranges(ui.max_rect().x_range(), top..=ui.cursor().top());
    ui.painter().set(background, egui::Shape::rect_filled(rect, t.radius_sm, t.hover));
    solidcraft_ui_registry::publish_rect(&format!("dialog:lit:{label}"), rect);
    result
}

/// Where the frames a form first and last drew its note ([`ToolBody::note`]) are kept.
const NOTE_SHOWN: &str = "sc_dialog_note_shown";

/// A note at `rect` that was not drawn on the frame before is new: the form scrolls it into view
/// as it does a refusal or a pick field's note (#10428), clear of the fade the form lays over the
/// bottom of its view while more rows follow ([`crate::ui_kit::Panel::body_fade`]): inside the
/// view but under the fade, its last line could not be read (#34433). It scrolls on every pass of
/// the frame it appears and of the next, as a pass thrown away drops its scroll and a card that
/// grows with it is placed for its new height a frame later. After that the note stays where the
/// user scrolls it.
fn reveal_new_note(ui: &mut egui::Ui, rect: egui::Rect) {
    let id = egui::Id::unique(NOTE_SHOWN);
    let frame = ui.ctx().cumulative_frame_nr();
    let first = match ui.data(|m| m.get_temp::<(u64, u64)>(id)) {
        Some((first, last)) if last.saturating_add(1) >= frame => first,
        _ => frame,
    };
    if frame <= first.saturating_add(1) {
        ui.scroll_to_rect(rect.with_max_y(rect.max.y + crate::ui_kit::Panel::body_fade()), None);
    }
    ui.data_mut(|m| m.insert_temp(id, (first, frame)));
}

pub(crate) fn desktop_fields<R>(ui: &mut egui::Ui, show: impl FnOnce(&mut DesktopToolBody<'_>) -> R) -> R {
    show(&mut DesktopToolBody::new(ui, OriginPlaneNames::default(), true))
}

pub(in crate::dialogs) fn advance_form_focus(d: &Dialog, ui: &mut egui::Ui, allow_focus: bool) {
    let ctx = ui.ctx();
    // When a pick field is active (no widget holds keyboard focus), Tab enters the first
    // control after the pick inputs (e.g. Direction in Extrude) instead of jumping to the app bar.
    let prior_focus = d.had_keyboard_focus || ctx.memory(|m| m.focused().is_some_and(|id| m.had_focus_last_frame(id)));
    if !prior_focus
        && !ui.is_sizing_pass()
        && allow_focus
        && ui.memory(|m| m.allows_interaction(ui.layer_id()))
        && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Tab))
    {
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
            m.move_focus(egui::FocusDirection::Next);
        });
        // Pick fields drawn after this point are inputs too; Shift+Tab goes back to them.
        crate::ui_kit::tab_past_pick_fields(ctx);
        ctx.request_repaint();
    }
}

#[cfg(test)]
impl ToolBody for egui::Ui {
    fn picks(&mut self, picks: Picks<'_>) {
        desktop_fields(self, |host| host.picks(picks));
    }

    fn fields(&mut self, fields: Vec<Field<'_>>) {
        render(self, fields);
    }

    fn show<'a>(&mut self, fields: impl IntoIterator<Item = Field<'a>>) -> bool {
        render(self, fields)
    }

    fn editing_value(&self, id: &str) -> bool {
        crate::tool_form::editing_value(self.ctx(), id)
    }

    fn shaft_figure(
        &mut self,
        target: &str,
        preview: Option<&solidcraft_engine::cmd::SplinePreview>,
        view: crate::tool_form::shaft_figure::View,
        look: &crate::tool_form::shaft_figure::Look<'_>,
    ) {
        crate::tool_form::shaft_figure::show(self, target, preview, view, look);
    }

    fn font_families(&self) -> Option<Arc<Vec<String>>> {
        crate::sketch_text::families(self.ctx())
    }
}

#[cfg(test)]
mod tests {
    use super::{ToolBody as _, desktop_fields};
    use std::time::Duration;

    /// #26708: a freeze fails the test instead of hanging it.
    #[test]
    fn noting_a_visible_popup_does_not_freeze_the_frame() {
        let (done, wait) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let ctx = egui::Context::default();
            let mut first = ctx.run_ui(egui::RawInput::default(), |_| {});
            first.textures_delta.clear();
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                desktop_fields(ui, |host| host.popup_visible("sc_test_popup"));
            });
            out.textures_delta.clear();
            let noted = ctx.data(|data| data.get_temp::<u64>(egui::Id::unique("sc_test_popup")));
            let _ = done.send(noted);
        });
        let noted = wait.recv_timeout(Duration::from_secs(30)).expect("popup_visible froze: it locked the egui context inside its own write lock");
        assert_eq!(noted, Some(1));
    }
}
