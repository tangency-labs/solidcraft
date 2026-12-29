//! Exact entry for Extrude quantities without a docked expression box.
//! Keep edits local until acceptance. The dialog owns the authored value.
use super::{Controls, Key, Kind, Slot, SolveApp, session};
use crate::canvas;
use crate::ui_kit::BackingTooltipExt as _;
use solidcraft_ui_intent::{Node, NodeKind, PointerPrecision};
use solidcraft_ui_kit::manipulations::{Editor, Label};

pub(super) struct Entry {
    slot: Slot,
    original: String,
    editor: Option<Editor>,
    suspended: bool,
    rejection: Option<String>,
}

impl Entry {
    pub(super) fn dirty(&self, d: &super::Dialog) -> bool {
        self.slot.source(d) == Some(self.original.as_str()) && self.editor.as_ref().is_some_and(|editor| editor.text != self.original)
    }
}

fn field(canvas: &Node, slot: Slot, surface: bool) -> Option<&Node> {
    let NodeKind::Canvas { fallback, .. } = &canvas.kind else { return None };
    let NodeKind::Group { children, .. } = &fallback.kind else { return None };
    let id = slot.field(surface).ok()?;
    children.iter().find(|f| f.id == id)
}

fn docked(slot: Slot, kind: &Kind) -> bool {
    matches!(slot, Slot::Distance | Slot::Distance2 | Slot::ToOffset)
        || (slot == Slot::Taper && matches!(kind, Kind::Extrude { direction: 0 | 1, .. }))
}

pub(super) fn focus(controls: &mut Controls, app: &mut SolveApp, ctx: &egui::Context, slot: Slot, released: bool) {
    if !controls.settle_exact(app) {
        ctx.request_repaint();
        return;
    }
    let Some(d) = app.dialog.as_mut() else { return };
    let dock = docked(slot, &d.kind);
    ctx.data_mut(|m| m.insert_temp(canvas::taper_box_id(d.opened), dock && slot == Slot::Taper));
    if dock && slot != Slot::Distance2 {
        d.focus = released;
        canvas::box_takes_keyboard(ctx, d, !released, released);
        return;
    }
    if !released || !canvas::boxes_shown(ctx) || d.awaits_required_pick() {
        return;
    }
    if slot == Slot::Distance2 {
        d.give_keyboard(egui::Id::unique("sc_canvas_value2"));
        return;
    }
    let Some(original) = slot.source(d).map(str::to_owned) else { return };
    d.focus = false;
    d.restore_value_focus = false;
    controls.exact = Some(Entry { slot, original, editor: None, suspended: false, rejection: None });
    ctx.request_repaint();
}

pub(super) fn show(app: &mut SolveApp, ui: &mut egui::Ui, controls: &mut Controls, hovered: Option<Key>) {
    let Some(d) = app.dialog.as_ref() else { return };
    if !canvas::boxes_shown(ui.ctx()) || d.awaits_required_pick() {
        controls.exact = None;
        return;
    }
    let display = &controls.display;
    let surface = matches!(d.kind, Kind::Surface(_));
    let drag = controls.router.drag();
    let active = drag.and_then(|drag| drag.active_key()).or(hovered.as_ref());
    // A just-released drag publishes its new revision before paint. Open
    // against that fresh field, never against the frozen capture.
    let mut entry = controls.exact.take().filter(|e| drag.is_none() && e.slot.source(d) == Some(e.original.as_str()));
    if let Some(edit) = &mut entry {
        let Some(node) = field(&display.node, edit.slot, surface) else { return };
        if let Some(editor) = &edit.editor {
            if !editor.matches(&controls.instance, node) {
                return;
            }
        } else {
            let Some(mut editor) = Editor::open(&controls.instance, node) else { return };
            editor.text.clone_from(&edit.original);
            edit.editor = Some(editor);
        }
    }
    let mut items = Vec::new();
    let mut protected = None;
    for (key, mark) in display.index.marks() {
        let Some(slot) = display.slot(key) else { continue };
        let mark = if active == Some(key) { drag.map_or(mark, |drag| drag.mark()) } else { mark };
        let Some(anchor) = mark.grip() else { continue };
        if active == Some(key) || (active.is_none() && entry.as_ref().is_some_and(|edit| edit.slot == slot)) {
            protected = mark.grip_bounds(PointerPrecision::Fine);
        }
        // The dock already edits the primary taper once selected. While
        // the distance owns that box, keep a signed cue at the draft arc.
        if docked(slot, &d.kind)
            && (slot != Slot::Taper || active != Some(key) || ui.ctx().data(|m| m.get_temp::<bool>(canvas::taper_box_id(d.opened))).unwrap_or(false))
        {
            continue;
        }
        let Some(node) = field(&display.node, slot, surface) else { continue };
        let Ok(value) = slot.value(d, app) else { continue };
        let text = if matches!(slot, Slot::Taper | Slot::Taper2) {
            format!("{:+.1}°", value.to_degrees())
        } else {
            canvas::format_len(&app.session.doc, value)
        };
        items.push((slot, node, mark.pivot(), anchor, text));
    }
    let labels: Vec<_> = items.iter().map(|(_, node, pivot, anchor, text)| Label { field: node, pivot: *pivot, anchor: *anchor, text }).collect();
    let result = controls.overlay.show_with_grip_bounds(ui, &controls.instance, protected, &labels, entry.as_mut().and_then(|e| e.editor.as_mut()));
    let clicked = if drag.is_none() && !controls.pending {
        result.values.iter().find(|(_, response)| response.clicked()).and_then(|(id, _)| Slot::from_field(id))
    } else {
        None
    };
    if let Some(mut edit) = entry {
        let Some(response) = result.editor else {
            // No room in the pane. Keep the unsubmitted buffer and let the
            // usual source and revision checks decide if it can resume.
            edit.suspended = true;
            controls.exact = Some(edit);
            return;
        };
        let Some(editor) = &mut edit.editor else { return };
        let resumed = std::mem::take(&mut edit.suspended);
        if resumed {
            response.request_focus();
        }
        let completed = solidcraft_ui_kit::expressions(ui.ctx()).is_some_and(|adapter| adapter.complete(ui, &response, &mut editor.text));
        let dirty = editor.text != edit.original;
        if response.changed() || completed {
            edit.rejection = None;
        }
        if (response.lost_focus() || clicked.is_some()) && !completed && !resumed {
            if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                // The canvas paints before dialogs::show. Leave the draft for
                // cancel_gesture so the same Escape revokes any queued OK
                // without closing the feature editor.
                controls.exact = Some(edit);
                return;
            }
            let change = dirty.then_some((edit.slot, editor.text.as_str()));
            let Err(reason) = controls.finish_exact(app, ui.ctx(), change, clicked) else { return };
            edit.rejection = Some(reason);
            response.request_focus();
        }
        if edit.rejection.is_some() || (dirty && edit.slot.evaluate(app, &editor.text).is_err()) {
            let t = solidcraft_theme::Tokens::get();
            ui.painter().rect_stroke(response.rect, t.radius_sm, egui::Stroke::new(t.space_2, t.error), egui::StrokeKind::Inside);
        }
        if let Some(message) = &edit.rejection {
            response.backing_show_tooltip_text(message.as_str());
        }
        controls.exact = Some(edit);
        return;
    }
    if let Some(slot) = clicked {
        focus(controls, app, ui.ctx(), slot, true);
    }
}

impl Controls {
    // Grip selection and Select Other can transfer focus before the
    // old editor receives lost_focus, including when it is clipped.
    pub(super) fn settle_exact(&mut self, app: &mut SolveApp) -> bool {
        let Some(mut entry) = self.exact.take() else { return true };
        let Some(d) = app.dialog.as_ref() else { return false };
        if !entry.dirty(d) {
            return true;
        }
        let Some(editor) = &entry.editor else { return true };
        if !field(&self.display.node, entry.slot, matches!(d.kind, Kind::Surface(_))).is_some_and(|node| editor.matches(&self.instance, node)) {
            return false;
        }
        match session::commit_expression(app, &self.display.node, entry.slot, &editor.text) {
            Ok(()) => true,
            Err(reason) => {
                entry.rejection = Some(reason);
                entry.suspended = true;
                self.exact = Some(entry);
                false
            }
        }
    }

    // Defer opening the next editor until show has a fresh declaration.
    // A rejected change leaves keyboard ownership with the original field.
    pub(crate) fn finish_exact(
        &mut self,
        app: &mut SolveApp,
        ctx: &egui::Context,
        change: Option<(Slot, &str)>,
        next: Option<Slot>,
    ) -> Result<(), String> {
        if let Some((slot, text)) = change {
            session::commit_expression(app, &self.display.node, slot, text)?;
        }
        if let Some(slot) = next {
            focus(self, app, ctx, slot, true);
        }
        Ok(())
    }
}

#[cfg(test)]
impl Controls {
    pub(crate) fn exact_slot(&self) -> Option<Slot> {
        Some(self.exact.as_ref()?.slot)
    }

    pub(crate) fn exact_rejection(&self) -> Option<&str> {
        self.exact.as_ref()?.rejection.as_deref()
    }

    pub(crate) fn exact_in_test_pane(&mut self, app: &mut SolveApp, ui: &mut egui::Ui, open: Option<Slot>) {
        if let Some(slot) = open {
            focus(self, app, ui.ctx(), slot, true);
        }
        show(app, ui, self, None);
    }
}
