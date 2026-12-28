use super::Presenter;
use super::intent::*;
use super::text::{availability, help, label, resolve};
use crate::BackingTooltipExt as _;
use egui::Ui;

impl Presenter<'_> {
    pub(super) fn action(&mut self, ui: &mut Ui, node: &Node, action: &Action, title: &str) {
        let pressed = action.pressed || action.checked == Some(true);
        let style = if pressed {
            crate::Button::SmallSelected
        } else {
            match node.hints.emphasis {
                Some(Emphasis::Accent) => crate::Button::Primary,
                Some(Emphasis::Danger) => crate::Button::DangerOutlined,
                _ => crate::Button::Normal,
            }
        };
        let r = if let Some(icon) = &action.icon {
            crate::actions::named_icon_button(ui, title, &icon.0, style)
        } else {
            crate::button(ui, title, style)
        };
        self.control(&node.id, &r);
        if r.clicked() {
            self.post(&node.id, Act::Activate, Phase::Commit);
        }
        r.ctx.accesskit_node_builder(r.id, |n| {
            n.set_role(egui::accesskit::Role::Button);
            n.set_label(title);
            if let Some(checked) = action.checked {
                n.set_toggled(checked.into());
            }
            if action.busy {
                n.set_busy();
            }
            if let Some(shortcut) = &action.shortcut {
                n.set_keyboard_shortcut(shortcut.as_str());
            }
            if let Some(help) = help(node) {
                n.set_description(resolve(help));
            }
        });
        if let Availability::Disabled(text) = availability(node) {
            r.backing_on_disabled_hover_text(resolve(text));
        } else {
            let tip = help(node).into_iter().map(resolve).chain(action.shortcut.iter().cloned()).collect::<Vec<_>>().join("\n");
            if !tip.is_empty() {
                r.backing_on_hover_text(tip);
            }
        }
    }

    pub(super) fn action_row(&mut self, ui: &mut Ui, owner: &Node, children: &[Node]) {
        let (overflow, visible): (Vec<_>, Vec<_>) =
            children.iter().filter(|n| *availability(n) != Availability::Hidden).partition(|n| n.hints.priority == Some(Priority::Overflow));
        let more = solidcraft_ui_text::tr_by_id("ui.app_bar_more");
        let mut items: Vec<_> = visible.into_iter().map(|n| (Some(n), row_item_width(ui, n))).collect();
        if !overflow.is_empty() {
            items.push((None, crate::icon_label_width(ui, more, Some("chevron"), false)));
        }
        let trailing = matches!(owner.kind, NodeKind::ActionSet { purpose: ActionSetPurpose::Exit, .. });
        let width = ui.available_width();
        let gap = ui.spacing().item_spacing.x;
        // Break lines in description order, including More as the last button. Only then
        // pack each exit line from the right, so a wrap preserves the reading order.
        let mut rest = items.as_slice();
        while !rest.is_empty() {
            let mut used = 0.0;
            let count = rest
                .iter()
                .take_while(|(_, w)| {
                    let fits = used + w <= width;
                    used += w + gap;
                    fits
                })
                .count()
                .max(1);
            let (line, next) = rest.split_at(count);
            let layout = if trailing { egui::Layout::right_to_left(egui::Align::Center) } else { egui::Layout::left_to_right(egui::Align::Center) };
            ui.allocate_ui_with_layout(egui::vec2(width, crate::row_height()), layout, |ui| {
                let draw = |(item, _): &(Option<&Node>, f32)| match item {
                    Some(node) => self.node(ui, node),
                    None => self.menu(ui, owner, overflow.iter().copied(), more, None, false),
                };
                if trailing {
                    line.iter().rev().for_each(draw);
                } else {
                    line.iter().for_each(draw);
                }
            });
            rest = next;
        }
    }

    pub(super) fn action_set(&mut self, ui: &mut Ui, node: &Node, purpose: &ActionSetPurpose, title: &str, children: &[Node]) {
        match purpose {
            ActionSetPurpose::Plain | ActionSetPurpose::Exit => self.action_row(ui, node, children),
            ActionSetPurpose::Gallery => self.menu(ui, node, children.iter(), title, None, true),
            ActionSetPurpose::Split { default } => {
                ui.horizontal(|ui| {
                    if let Some(child) = children.iter().find(|c| &c.id == default) {
                        self.node(ui, child);
                    }
                    self.menu(ui, node, children.iter().filter(|c| &c.id != default), title, None, false);
                });
            }
        }
    }
}

fn row_item_width(ui: &Ui, node: &Node) -> f32 {
    match &node.kind {
        NodeKind::Action(a) => {
            let title = resolve(&a.label);
            if a.icon.is_some() {
                ui.painter().layout_job(crate::fields::leading_icon_text(&title)).size().x.ceil() + 2.0 * ui.spacing().button_padding.x
            } else {
                crate::ContentWidth::button(ui, &title)
            }
        }
        NodeKind::Menu { icon, .. } => crate::icon_label_width(ui, &label(node), Some(icon.as_ref().map_or("chevron", |i| i.0.as_str())), false),
        _ => ui.available_width(),
    }
}
