use super::{Manager, matches, rows::Column};
use crate::ui_kit::{self, BackingTooltipExt as _, Button};
use egui::{Rect, Ui, vec2};
use solidcraft_theme::Tokens;

pub(super) enum Action {
    Refresh,
    Pick(Option<usize>),
    Apply,
}

fn state_text(state: &str) -> &'static str {
    match state {
        "missing" => tr!("link_manager.missing"),
        "unreadable" => tr!("link_manager.unreadable"),
        "not_allowed" => tr!("link_manager.blocked"),
        "up_to_date" => tr!("link_manager.ok"),
        "out_of_date" => tr!("link_manager.changed"),
        _ => tr!("link_manager.unknown"),
    }
}

fn cell(ui: &mut Ui, rect: Rect, text: &str, colour: egui::Color32) -> egui::Response {
    ui.put(rect, egui::Label::new(egui::RichText::new(text).color(colour)).truncate().sense(egui::Sense::click())).backing_on_hover_text(text)
}

/// Adjacent folders are what distinguish two moved files. Keep that end visible when the
/// checked absolute paths share a long prefix. The tooltip always carries the exact path.
fn path_cell(ui: &mut Ui, rect: Rect, path: &str, colour: egui::Color32) -> egui::Response {
    let display = if path.chars().count() > 26 {
        let mut separators = path.match_indices(['/', '\\']).rev();
        let _ = separators.next();
        separators.next().map(|(at, _)| format!("…{}", &path[at..]))
    } else {
        None
    };
    let label = display.as_deref().unwrap_or(path);
    ui.put(rect, egui::Label::new(egui::RichText::new(label).color(colour)).truncate().sense(egui::Sense::click())).backing_on_hover_text(path)
}

impl Manager {
    pub(super) fn window_body(&mut self, ui: &mut Ui, stale: bool, blocked: bool) -> Option<Action> {
        use ui_kit::{Container, Surface};
        let t = Tokens::get();
        let frame = Container::new(ui.ctx(), Surface::Panel).edge_frame(t.dialog_body).inner_margin(t.space_16);
        let panel = Container::new(ui.ctx(), Surface::Viewport).central();
        let mut action = None;
        Container::show_central(ui, panel, frame, |ui| {
            ui_kit::scope(ui, |ui| {
                self.area = Some(ui.ctx().content_rect());
                egui::ScrollArea::vertical().id_salt("manage_links_window").auto_shrink([false, false]).show(ui, |ui| {
                    action = self.contents(ui, stale, blocked);
                });
            })
        });
        action
    }

    fn controls(&mut self, ui: &mut Ui, action: &mut Option<Action>) {
        let t = Tokens::get();
        ui.horizontal_wrapped(|ui| {
            let w = (ui.available_width() * 0.39).max(t.control_height * 5.);
            ui.allocate_ui(vec2(w, t.control_height), |ui| {
                ui_kit::search_field(ui, ui.scope_id().with("find_links"), &mut self.list.query, tr!("link_manager.search"));
            });
            let mut ext = self.list.extensions().iter().position(|s| s == &self.list.extension).map_or(0, |i| i + 1);
            let mut choices = vec![tr!("link_manager.all")];
            choices.extend(self.list.extensions().iter().map(|e| if e == "." { tr!("link_manager.none") } else { e.as_str() }));
            ui.allocate_ui(vec2(t.control_height * 6., t.control_height), |ui| {
                ui_kit::dropdown(ui, "link_extensions", &mut ext, &choices);
            });
            self.list.extension = ext.checked_sub(1).and_then(|i| self.list.extensions().get(i)).cloned().unwrap_or_default();
            ui_kit::checkbox(ui, tr!("link_manager.problems"), &mut self.list.problems_only);
            if ui_kit::button(ui, tr!("link_manager.refresh"), Button::Ghost).clicked() {
                *action = Some(Action::Refresh);
            }
        });
        self.list.refresh();
        ui.horizontal_wrapped(|ui| {
            let found = !self.list.visible().is_empty();
            let selected = self.list.selected_count() > 0;
            let all = found && self.list.selected_count() == self.list.visible().len();
            if ui_kit::button(ui, if all { tr!("link_manager.clear") } else { tr!("link_manager.select") }, Button::Enabled(found)).clicked() {
                self.list.select_all(!all);
            }
            if ui_kit::button(ui, tr!("link_manager.hide_results"), Button::Enabled(found)).clicked() {
                self.list.select_all(true);
                self.list.hide_selected();
            }
            if selected && ui_kit::button(ui, tr!("link_manager.hide"), Button::Ghost).clicked() {
                self.list.hide_selected();
            }
            if self.list.hidden_count() != 0 && ui_kit::button(ui, tr!("link_manager.show"), Button::Ghost).clicked() {
                self.list.show_all();
            }
            ui.colored_label(
                t.text_dim,
                tr!(
                    "link_manager.count",
                    visible = &self.list.visible().len().to_string(),
                    selected = &self.list.selected_count().to_string(),
                    hidden = &self.list.hidden_count().to_string(),
                    total = &self.list.rows.len().to_string()
                ),
            );
        });
    }

    fn table(&mut self, ui: &mut Ui, action: &mut Option<Action>) {
        let t = Tokens::get();
        let height = t.control_height + t.space_6;
        let available = (ui.ctx().content_rect().height() * 0.37).clamp(height * 2., height * 14.);
        let view_height = if self.independent {
            (ui.available_height() - height * 4.).max(height * 2.)
        } else {
            available.min((height + ui.spacing().item_spacing.y) * self.list.rows.len().clamp(3, 14) as f32)
        };
        let width = (ui.available_width() - t.space_16).max(height * 25.);
        let cells = |r: Rect| {
            let w = width - height * 4.5;
            let mut x = r.left() + height;
            [0.16, 0.17, 0.12, 0.27, 0.28].map(|share| {
                let area = Rect::from_min_size(egui::pos2(x, r.top()), vec2(share * w - t.space_4, height));
                x += share * w;
                area
            })
        };
        self.row_rects.clear();
        egui::ScrollArea::horizontal().id_salt("link_columns").auto_shrink([false, true]).show(ui, |ui| {
            ui.set_min_width(width);
            let (head, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
            let mut all = self.list.selected_count() == self.list.visible().len() && !self.list.visible().is_empty();
            let check = Rect::from_min_size(head.min, vec2(height, height)).shrink(t.space_8);
            if ui_kit::checkbox_at(ui, check, tr!("link_manager.select"), &mut all).changed() {
                self.list.select_all(all);
            }
            let columns = [
                (Column::File, tr!("link_manager.file")),
                (Column::Name, tr!("link_manager.name")),
                (Column::State, tr!("link_manager.state")),
                (Column::Path, tr!("link_manager.path")),
                (Column::Target, tr!("link_manager.target")),
            ];
            for ((column, label), rect) in columns.into_iter().zip(cells(head)) {
                let suffix = if self.list.sort != column {
                    ""
                } else if self.list.ascending {
                    " ↑"
                } else {
                    " ↓"
                };
                if ui_kit::button_at(ui, label, rect, format!("{label}{suffix}"), Button::Ghost).clicked() {
                    self.list.sort_by(column);
                }
            }
            let count = self.list.visible().len();
            if count == 0 {
                ui.allocate_ui(vec2(width, view_height), |ui| {
                    if self.job.is_none() {
                        ui.label(tr!("link_manager.empty"));
                    }
                });
                return;
            }
            egui::ScrollArea::vertical()
                .id_salt("link_rows")
                .max_height(view_height)
                .min_scrolled_height(height)
                .auto_shrink([false, false])
                .show_rows(ui, height, count, |ui, range| {
                    for pos in range {
                        let i = self.list.visible()[pos];
                        let row = &self.list.rows[i];
                        let (r, _) = ui.allocate_exact_size(vec2(width, height), egui::Sense::hover());
                        self.row_rects.push((r.intersect(ui.clip_rect()), i));
                        let drop_here =
                            ui.input(|input| input.raw.hovered_files.len() == 1 && input.pointer.latest_pos().is_some_and(|p| r.contains(p)));
                        if row.selected || drop_here {
                            ui.painter().rect_filled(r, t.radius_sm, t.selected_bg);
                        }
                        if drop_here {
                            ui.painter().rect_stroke(r, t.radius_sm, egui::Stroke::new(2., t.accent), egui::StrokeKind::Inside);
                        }
                        let [file, name, state, old, new] = cells(r);
                        let mut checked = row.selected;
                        let mut toggle = false;
                        ui.push_id(row.component, |ui| {
                            let check = Rect::from_min_size(r.min, vec2(height, height)).shrink(t.space_8);
                            let clicked = ui_kit::checkbox_at(ui, check, &row.name, &mut checked).changed();
                            let status = match self.checks.get(&i) {
                                Some(Ok(())) => (tr!("link_manager.ready"), t.selected_ink),
                                Some(Err(_)) => (tr!("link_manager.mismatch"), t.error),
                                None if self.unresolved.contains_key(&i) => {
                                    (if self.unresolved[&i] { tr!("link_manager.ambiguous") } else { tr!("link_manager.not_found") }, t.warning)
                                }
                                None if row.target.is_some() => (tr!("link_manager.proposed"), t.accent),
                                None => (
                                    state_text(&row.state),
                                    match row.state.as_str() {
                                        "missing" | "not_allowed" | "unreadable" => t.error,
                                        "out_of_date" => t.warning,
                                        _ => t.text_dim,
                                    },
                                ),
                            };
                            let now = if row.file.is_empty() { &row.path } else { &row.file };
                            let a = cell(ui, file, matches::leaf(now).unwrap_or(now), t.text);
                            let b = cell(ui, name, &row.name, t.text);
                            let c = path_cell(ui, old, now, t.text_dim);
                            let d = path_cell(ui, new, row.target.as_deref().unwrap_or("—"), t.text);
                            let reason = self.checks.get(&i).and_then(|c| c.as_ref().err()).unwrap_or(&row.reason);
                            ui.put(state, egui::Label::new(egui::RichText::new(status.0).color(status.1)).truncate()).backing_on_hover_text(reason);
                            let browse = Rect::from_min_max(egui::pos2(new.right() + t.space_4, r.top()), r.max);
                            if ui_kit::button_at(ui, "browse", browse, tr!("link_manager.browse"), Button::Small).clicked()
                                || a.double_clicked()
                                || b.double_clicked()
                                || c.double_clicked()
                                || d.double_clicked()
                            {
                                *action = Some(Action::Pick(Some(i)));
                            } else {
                                toggle = clicked || a.clicked() || b.clicked() || c.clicked() || d.clicked();
                            }
                        });
                        if toggle {
                            self.list.select(i, !row.selected, ui.input(|input| input.modifiers.shift));
                        }
                    }
                });
        });
    }

    pub(super) fn contents(&mut self, ui: &mut Ui, stale: bool, blocked: bool) -> Option<Action> {
        let t = Tokens::get();
        let mut action = None;
        let enabled = !blocked && self.job.is_none();
        if stale {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(t.error, tr!("link_manager.stale"));
                if ui_kit::button(ui, tr!("link_manager.refresh"), Button::Enabled(enabled)).clicked() {
                    action = Some(Action::Refresh);
                }
            });
            return action;
        }
        ui.add_enabled_ui(enabled, |ui| {
            self.controls(ui, &mut action);
            let over =
                ui.input(|i| !i.raw.hovered_files.is_empty() && i.pointer.latest_pos().is_none_or(|p| self.area.is_some_and(|r| r.contains(p))));
            let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), t.control_height + t.space_6), egui::Sense::hover());
            let ink = if over { t.selected_ink } else { t.accent };
            ui.painter().rect_filled(strip, t.radius_sm, if over { t.selected_bg } else { t.accent.gamma_multiply(0.08) });
            if over {
                ui.painter().rect_stroke(strip, t.radius_sm, egui::Stroke::new(2., t.accent), egui::StrokeKind::Inside);
            }
            let icon = Rect::from_center_size(egui::pos2(strip.left() + t.space_16, strip.center().y), vec2(t.space_16, t.space_16));
            crate::icons::paint_ink(ui.painter(), icon, "link", ink);
            let body = Rect::from_min_max(egui::pos2(icon.right() + t.space_8, strip.top()), strip.max);
            let text = if over { tr!("link_manager.drop_now") } else { tr!("link_manager.drop_title") };
            ui.put(body, egui::Label::new(egui::RichText::new(text).color(ink).strong()).truncate()).backing_on_hover_text(tr!("link_manager.drop"));
            self.table(ui, &mut action);
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let any = self.list.selected_count() > 0;
                if ui_kit::button(ui, tr!("link_manager.folder"), Button::Enabled(any)).backing_on_hover_text(tr!("link_manager.hint")).clicked() {
                    action = Some(Action::Pick(None));
                }
                if !cfg!(target_arch = "wasm32") {
                    ui_kit::checkbox(ui, tr!("link_manager.recursive"), &mut self.recursive);
                }
                if any && !self.checks.is_empty() && ui_kit::button(ui, tr!("link_manager.undo"), Button::Ghost).clicked() {
                    self.discard();
                }
                ui.add_enabled_ui(any && !self.checks.is_empty(), |ui| {
                    if ui_kit::button(ui, tr!("link_manager.apply"), Button::Primary).backing_on_hover_text(tr!("link_manager.moved")).clicked() {
                        action = Some(Action::Apply);
                    }
                });
            });
        });
        if self.job.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(if self.applying {
                    tr!("link_manager.working")
                } else if self.search_token.is_some() {
                    tr!("link_manager.searching")
                } else {
                    tr!("link_manager.busy")
                });
            });
        } else if !self.notice.is_empty() {
            ui.add(egui::Label::new(egui::RichText::new(&self.notice).color(if self.error { t.error } else { t.accent })).truncate())
                .backing_on_hover_text(&self.notice);
        }
        action
    }
}
