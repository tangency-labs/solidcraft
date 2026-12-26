use super::intent::*;
use super::present::semantics;
use super::text::{reason, resolve};
use super::{Presenter, widget_id};
use crate::BackingTooltipExt as _;
use egui::{Ui, accesskit::Role};

impl Presenter<'_> {
    pub(super) fn collection(&mut self, ui: &mut Ui, node: &Node, list: &Collection) {
        let start = list.window.start.min(list.total_rows);
        let end = start.saturating_add(list.window.rows.len() as u32).min(list.total_rows);
        let offset = self.state.scroll.get(&node.id).copied().unwrap_or_default();
        // A short, complete collection scrolls with the enclosing form. A nested vertical
        // viewport would clip its rows to the few points left below the preceding controls.
        let fits_parent = start == 0
            && end == list.total_rows
            && (end as f32 + 1.0) * crate::row_height() <= ui.clip_rect().height()
            && ui.stack().iter().any(|entry| entry.kind() == Some(egui::UiKind::ScrollArea));
        let scroll = egui::ScrollArea::new([false, !fits_parent])
            .id_salt(widget_id(self.instance, &node.id))
            .vertical_scroll_offset(if fits_parent { 0.0 } else { offset })
            .auto_shrink([false, true])
            .show_viewport(ui, |ui, viewport| {
                let clip = viewport.translate(ui.min_rect().min.to_vec2()).intersect(ui.clip_rect());
                ui.spacing_mut().item_spacing.y = 0.0;
                let (top, height) = match list.shape {
                    CollectionShape::Table => self.table(ui, node, list, start, list.total_rows - end),
                    CollectionShape::List | CollectionShape::Tree => {
                        let top = ui.next_widget_position().y;
                        ui.add_space(start as f32 * crate::TREE_ROW_HEIGHT);
                        for row in &list.window.rows {
                            if row.availability != Availability::Hidden {
                                self.tree_row(ui, list.shape, row);
                            }
                        }
                        ui.add_space((list.total_rows - end) as f32 * crate::TREE_ROW_HEIGHT);
                        (top, crate::TREE_ROW_HEIGHT)
                    }
                };

                let mut first = ((clip.top() - top) / height).floor() as u32;
                let mut last = ((clip.bottom() - top) / height).ceil() as u32;
                // Hidden supplied rows occupy an index but no height.
                for (i, row) in list.window.rows.iter().enumerate() {
                    let index = start.saturating_add(i as u32);
                    if row.availability == Availability::Hidden {
                        if index <= first {
                            first = first.saturating_add(1);
                        }
                        if index < last {
                            last = last.saturating_add(1);
                        }
                    }
                }
                let first = first.min(list.total_rows);
                let last = if clip.is_positive() { last.clamp(first, list.total_rows) } else { first };
                self.state.visible_rows.insert(node.id.clone(), first..last);
            });
        self.state.scroll.insert(node.id.clone(), scroll.state.clamped_offset().y);
        let role = match list.shape {
            CollectionShape::List => Role::List,
            CollectionShape::Tree => Role::Tree,
            CollectionShape::Table => Role::Table,
        };
        ui.ctx().accesskit_node_builder(ui.unique_id(), |n| n.set_role(role));
        self.action_row(ui, node, &list.selection_actions);
    }

    fn select(&self, ui: &Ui, row: &NodeId) {
        let mode = ui.input(|i| {
            if i.modifiers.shift {
                SelectMode::Range
            } else if i.modifiers.command || i.modifiers.ctrl {
                SelectMode::Toggle
            } else {
                SelectMode::Replace
            }
        });
        self.post(row, Act::Select { ids: vec![row.clone()], mode }, Phase::Commit);
    }

    fn tree_row(&mut self, ui: &mut Ui, shape: CollectionShape, row: &Row) {
        let actions: Vec<_> = row
            .actions
            .iter()
            .filter_map(|n| {
                if let NodeKind::Action(a) = &n.kind
                    && a.availability != Availability::Hidden
                {
                    Some((n, a, resolve(&a.label), reason(&a.availability), format!("intent:{}", n.id)))
                } else {
                    None
                }
            })
            .collect();
        let buttons: Vec<_> = actions
            .iter()
            .map(|(_, a, label, reason, target)| crate::TreeAction {
                icon: a.icon.as_ref().map_or("inspect", |i| &i.0),
                hover_only: false,
                label,
                reason: reason.as_deref(),
                target,
            })
            .collect();
        let title = resolve(&row.label);
        let tree = shape == CollectionShape::Tree;
        let view = crate::Row {
            depth: if tree { row.depth.into() } else { 0 },
            fold: if tree { row.expanded } else { None },
            label: &title,
            name: matches!(row.label, Text::User(_)),
            handle: Some(row.id.as_str()),
            selected: row.selected,
            icon: row.icon.as_ref().map_or("", |i| &i.0),
            actions: &buttons,
            ..Default::default()
        };
        let instance = self.instance;
        let out = ui
            .scope_builder(egui::UiBuilder::new().scope_id(widget_id(self.instance, &row.id).with("row")), |ui| {
                if row.availability != Availability::Enabled {
                    ui.disable();
                }
                crate::tree::tree_row_with_badges(
                    ui,
                    widget_id(self.instance, &row.id),
                    &view,
                    |i| actions.get(i).map(|(node, ..)| widget_id(instance, &node.id)),
                    |ui, rect| {
                        if row.badges.is_empty() {
                            return 0.0;
                        }
                        let mut badges = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::right_to_left(egui::Align::Center)));
                        badges.shrink_clip_rect(rect);
                        for badge in row.badges.iter().rev() {
                            self.node(&mut badges, badge);
                        }
                        badges.min_rect().width()
                    },
                )
            })
            .inner;
        if let Some(rect) = out.rect {
            self.state.measured.insert(row.id.clone(), rect);
        }
        let mut keyboard_expansion = None;
        if let Some(r) = &out.resp {
            self.control(&row.id, r);
            semantics(r, if tree { Role::TreeItem } else { Role::ListItem }, &title);
            ui.ctx().accesskit_node_builder(r.id, |n| {
                n.set_selected(row.selected);
                if tree && let Some(open) = row.expanded {
                    n.set_expanded(open);
                }
            });
            if let Some(why) = reason(&row.availability) {
                r.clone().backing_on_disabled_hover_text(why);
            }
            if tree && r.enabled() && r.has_focus() {
                ui.memory_mut(|m| m.set_focus_lock_filter(r.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
                let requested = ui.input_mut(|input| {
                    if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowRight) {
                        Some(true)
                    } else if input.consume_key(egui::Modifiers::NONE, egui::Key::ArrowLeft) {
                        Some(false)
                    } else {
                        None
                    }
                });
                keyboard_expansion = requested.filter(|wanted| row.expanded.is_some_and(|open| open != *wanted));
            }
        }
        let expansion = if out.fold { row.expanded.map(|open| !open) } else { keyboard_expansion };
        if let Some(open) = expansion {
            self.post(&row.id, Act::Expand(open), Phase::Commit);
        } else if out.clicked {
            self.select(ui, &row.id);
        }
        for ((n, ..), r) in actions.iter().zip(&out.actions) {
            self.control(&n.id, r);
            if r.clicked() {
                self.post(&n.id, Act::Activate, Phase::Commit);
            }
        }
    }

    fn table(&mut self, ui: &mut Ui, node: &Node, list: &Collection, leading: u32, trailing: u32) -> (f32, f32) {
        let mut labels: Vec<_> = list.columns.iter().map(|c| resolve(&c.label)).collect();
        if labels.is_empty() {
            labels.push(String::new());
        }
        let columns: Vec<_> = labels.iter().map(|label| crate::Column::new(label, solidcraft_theme::Tokens::get().form_label_width).flex()).collect();
        crate::table_fitted(ui, node.id.as_str(), &columns, "", |ui, table| {
            table.headers(ui, |_ui, _| false);
            let top = ui.next_widget_position().y;
            table.skip_rows(ui, leading as usize);
            for row in &list.window.rows {
                if row.availability == Availability::Hidden {
                    continue;
                }
                let title = resolve(&row.label);
                let r = ui
                    .scope_builder(egui::UiBuilder::new().scope_id(widget_id(self.instance, &row.id).with("row")), |ui| {
                        if row.availability != Availability::Enabled {
                            ui.disable();
                        }
                        table.row(ui, row.id.as_str(), row.selected, |line| {
                            for i in 0..columns.len() {
                                line.cell(|ui| {
                                    let value = row.cells.get(i).map(resolve).unwrap_or_else(|| if i == 0 { title.clone() } else { String::new() });
                                    if i + 1 == columns.len() && (!row.actions.is_empty() || !row.badges.is_empty()) {
                                        crate::label_actions(ui, &value, |ui| {
                                            self.children(ui, &row.badges);
                                            self.children(ui, &row.actions);
                                        });
                                    } else {
                                        crate::text(ui, &value, crate::Text::Cell);
                                    }
                                });
                            }
                        })
                    })
                    .inner;
                self.control(&row.id, &r);
                self.state.measured.insert(row.id.clone(), r.rect);
                semantics(&r, Role::Row, &title);
                if r.clicked() {
                    self.select(ui, &row.id);
                }
                if let Some(why) = reason(&row.availability) {
                    r.backing_on_disabled_hover_text(why);
                }
            }
            table.skip_rows(ui, trailing as usize);
            (top, table.row_height())
        })
    }
}
