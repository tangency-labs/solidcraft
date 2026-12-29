use super::{Manager, matches, rows::Column};
use crate::ui_kit::{self, BackingTooltipExt as _, Button};
use egui::{Rect, Ui, vec2};
use solidcraft_theme::Tokens;

pub(super) enum Action {
    Refresh,
    Pick(Option<usize>),
    Choose,
    Apply,
}

fn state_text(state: &str) -> &'static str {
    match state {
        "ready" => tr!("link_manager.ready"),
        "mismatch" => tr!("link_manager.mismatch"),
        "ambiguous" => tr!("link_manager.ambiguous"),
        "not_found" => tr!("link_manager.not_found"),
        "proposed" => tr!("link_manager.proposed"),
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

pub(super) struct Chooser {
    pub(super) row: usize,
    pub(super) selected: Option<usize>,
}

impl Manager {
    /// Keep the chooser in the existing viewport. Full paths can wrap, including two
    /// files with the same leaf and immediate parent on different project branches.
    fn choose_path(&mut self, ui: &mut Ui) -> Option<Action> {
        let t = Tokens::get();
        let chooser = self.choosing.as_mut()?;
        let row = &self.list.rows[chooser.row];
        let copies = row.matches.as_ref()?;
        let paths = &copies.paths;
        let old = if row.file.is_empty() { &row.path } else { &row.file };
        ui.strong(tr!("link_manager.choose_for", file = matches::leaf(old).unwrap_or(old)));
        ui.add(egui::Label::new(tr!("link_manager.original", path = old)).wrap());
        ui.separator();
        let limit = (ui.ctx().content_rect().height() * 0.42).max(t.control_height * 3.);
        egui::ScrollArea::vertical().id_salt(("link_matches", row.component)).max_height(limit).auto_shrink([false, true]).show(ui, |ui| {
            for (n, path) in paths.iter().enumerate() {
                ui.push_id(n, |ui| {
                    let selected = chooser.selected == Some(n);
                    let background = ui.painter().add(egui::Shape::Noop);
                    let line = ui.horizontal_top(|ui| {
                        let (rect, _) = ui.allocate_exact_size(vec2(t.control_height, t.control_height), egui::Sense::hover());
                        let mut tick = selected;
                        let mark = ui_kit::checkbox_at(ui, rect.shrink(t.space_4), path, &mut tick);
                        let label = ui.vertical(|ui| {
                            let ink = if selected { t.selected_ink } else { t.text };
                            let folder = ui.add(
                                egui::Label::new(egui::RichText::new(copies.folder(path)).strong().size(t.font_heading).color(ink))
                                    .wrap()
                                    .sense(egui::Sense::click()),
                            );
                            let file = ui.add(egui::Label::new(egui::RichText::new(path.as_ref()).color(ink)).wrap().sense(egui::Sense::click()));
                            folder.clicked() || file.clicked()
                        });
                        mark.changed() || label.inner
                    });
                    if line.inner {
                        chooser.selected = Some(n);
                    }
                    if selected {
                        let mut rect = line.response.rect;
                        rect.max.x = ui.max_rect().right();
                        ui.painter().set(background, egui::Shape::rect_filled(rect, t.radius_sm, t.selected_bg));
                    }
                    ui.separator();
                });
            }
        });
        let mut action = None;
        let mut cancel = false;
        ui.horizontal_wrapped(|ui| {
            ui.add_enabled_ui(chooser.selected.is_some(), |ui| {
                if ui_kit::button(ui, tr!("link_manager.use"), Button::Primary).clicked() {
                    action = Some(Action::Choose);
                }
            });
            cancel = ui_kit::button(ui, tr!("ui.cancel"), Button::Ghost).clicked();
        });
        if cancel {
            self.choosing = None;
        }
        action
    }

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
                            let status = row.status();
                            let ink = match status {
                                "ready" => t.selected_ink,
                                "mismatch" | "missing" | "not_allowed" | "unreadable" => t.error,
                                "ambiguous" | "not_found" | "out_of_date" => t.warning,
                                "proposed" => t.accent,
                                _ => t.text_dim,
                            };
                            let now = if row.file.is_empty() { &row.path } else { &row.file };
                            let a = cell(ui, file, matches::leaf(now).unwrap_or(now), t.text);
                            let b = cell(ui, name, &row.name, t.text);
                            let c = path_cell(ui, old, now, t.text_dim);
                            let paths = row.matches.as_ref().map(|c| c.paths.as_slice()).unwrap_or_default();
                            let choose = !paths.is_empty();
                            let d = if choose && row.target.is_none() {
                                ui_kit::button_at(ui, "choices", new, tr!("link_manager.copies", count = &paths.len().to_string()), Button::Small)
                            } else if let (Some(copies), Some(path)) = (&row.matches, &row.target) {
                                let label = format!("{}  ·  {}", copies.folder(path), matches::leaf(path).unwrap_or(path));
                                ui_kit::button_at(ui, "choices", new, label, Button::Small).backing_on_hover_text(path)
                            } else {
                                path_cell(ui, new, row.target.as_deref().unwrap_or("—"), t.text)
                            };
                            let reason = row.check.as_ref().and_then(|c| c.as_ref().err()).unwrap_or(&row.reason);
                            ui.put(state, egui::Label::new(egui::RichText::new(state_text(status)).color(ink)).truncate())
                                .backing_on_hover_text(reason);
                            let browse = Rect::from_min_max(egui::pos2(new.right() + t.space_4, r.top()), r.max);
                            let browse_clicked = ui_kit::button_at(ui, "browse", browse, tr!("link_manager.browse"), Button::Small).clicked();
                            if choose && d.clicked() {
                                let selected = paths.iter().position(|path| Some(path.as_ref()) == row.target.as_deref());
                                self.choosing = Some(Chooser { row: i, selected });
                            } else if browse_clicked || a.double_clicked() || b.double_clicked() || c.double_clicked() || d.double_clicked() {
                                *action = Some(Action::Pick(Some(i)));
                            } else {
                                toggle = clicked || a.clicked() || b.clicked() || c.clicked() || (!choose && d.clicked());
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
            if self.choosing.is_some() {
                self.row_rects.clear();
                action = self.choose_path(ui);
                return;
            }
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
            if let Some(i) = self.last_choice
                && let Some(row) = self.list.rows.get(i)
                && row.selected
                && let Some(copies) = &row.matches
                && let Some(path) = &row.target
            {
                ui.horizontal_wrapped(|ui| {
                    ui.strong(tr!("link_manager.chosen", folder = copies.folder(path)));
                    if ui_kit::button(ui, tr!("link_manager.change"), Button::Ghost).clicked() {
                        self.choosing = Some(Chooser { row: i, selected: copies.paths.iter().position(|p| p.as_ref() == path) });
                    }
                });
                ui.add(egui::Label::new(path.as_str()).wrap());
            }
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let any = self.list.selected_count() > 0;
                if ui_kit::button(ui, tr!("link_manager.folder"), Button::Enabled(any)).backing_on_hover_text(tr!("link_manager.hint")).clicked() {
                    action = Some(Action::Pick(None));
                }
                if !cfg!(target_arch = "wasm32") {
                    ui_kit::checkbox(ui, tr!("link_manager.recursive"), &mut self.recursive);
                }
                let mut picked = self.list.visible().iter().map(|&i| &self.list.rows[i]).filter(|row| row.selected);
                let staged = any && picked.clone().any(|row| row.target.is_some() || row.matches.is_some());
                let ready = any && picked.all(|row| matches!(row.check, Some(Ok(()))));
                if staged && ui_kit::button(ui, tr!("link_manager.undo"), Button::Ghost).clicked() {
                    self.discard();
                }
                ui.add_enabled_ui(ready, |ui| {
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
        } else if self.choosing.is_none() && !self.notice.is_empty() {
            ui.add(egui::Label::new(egui::RichText::new(&self.notice).color(if self.error { t.error } else { t.accent })).truncate())
                .backing_on_hover_text(&self.notice);
        }
        action
    }
}
