//! Compact, always-open sections in a feature tool. The renderer owns their density and spacing.
use super::{Field, render};
use crate::ui_kit as kit;
use egui::{Align, Layout, Rect, Sense, Ui, UiBuilder, pos2, vec2};
use solidcraft_theme::Tokens;

pub(crate) fn stack(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let mut add = Some(add);
    stack_dyn(ui, &mut |ui| {
        if let Some(f) = add.take() {
            f(ui);
        }
    });
}

#[inline(never)]
fn stack_dyn(ui: &mut Ui, add: &mut dyn FnMut(&mut Ui)) {
    let t = Tokens::get();
    kit::scope(ui, |ui| {
        ui.spacing_mut().item_spacing = vec2(t.space_6, 0.0);
        ui.spacing_mut().interact_size.y = t.space_14;
        add(ui);
    });
}

pub(crate) fn region(ui: &mut Ui, rect: Rect, key: impl egui::AsIdSalt) -> Ui {
    let mut child = ui.new_child(UiBuilder::new().id_salt(key).max_rect(rect).layout(Layout::top_down(Align::Min)));
    child.spacing_mut().item_spacing = vec2(Tokens::get().space_6, Tokens::get().space_8);
    child.spacing_mut().interact_size.y = Tokens::get().space_14;
    child
}

pub(crate) fn block(ui: &mut Ui, key: &str, title_label: &str, first: bool, add: impl FnOnce(&mut Ui)) -> Rect {
    let mut add = Some(add);
    block_dyn(ui, key, title_label, first, &mut |ui| {
        if let Some(f) = add.take() {
            f(ui);
        }
    })
}

#[inline(never)]
fn block_dyn(ui: &mut Ui, key: &str, title_label: &str, first: bool, add: &mut dyn FnMut(&mut Ui)) -> Rect {
    let t = Tokens::get();
    let top = ui.cursor().top();
    t.secondary_hline(ui.painter(), ui.max_rect().x_range(), top, t.dialog_rule);
    let left = ui.max_rect().left() + t.space_14;
    let right = ui.max_rect().right() - t.space_14;
    let separator = if first { 0.0 } else { t.space_2 / 2.0 };
    let mut body = region(ui, Rect::from_min_max(pos2(left, top + separator + t.space_10), pos2(right, ui.max_rect().bottom())), key);
    let (heading, _) = body.allocate_exact_size(vec2(body.available_width(), t.space_24 - t.space_2), Sense::hover());
    let mut title = region(&mut body, heading.translate(vec2(0.0, t.space_3)), "heading");
    super::adapter::block(ui.ctx(), key, title_label, || {
        render(&mut title, [Field::accessory("heading", super::Accessory::GroupHeading(title_label))]);
        // Headings end 6 points before the body (the parent default gap is 8).
        body.add_space(-t.space_2);
        add(&mut body);
    });
    let bottom = body.min_rect().bottom() + t.space_12;
    let rect = Rect::from_min_max(pos2(ui.max_rect().left(), top), pos2(ui.max_rect().right(), bottom));
    ui.allocate_rect(rect, Sense::hover());
    rect
}
