//! Shared controls for editable lists and parameter validation.
use super::{Accessory, render};
use crate::ui_kit as kit;
use kit::BackingTooltipExt as _;

/// Supply the transparent model picture and footprint to the kit's standard animated object view.
pub(crate) fn register_model_preview(ctx: &egui::Context, resource: &str, image: Option<kit::PreviewImage>) {
    let textures = image.map(|image| std::sync::Arc::new(kit::PreviewTextures::load(ctx, resource, image)));
    let key = egui::Id::unique(resource);
    ctx.data_mut(|data| match textures {
        Some(textures) => {
            data.insert_temp(key, textures);
        }
        None => data.remove::<std::sync::Arc<kit::PreviewTextures>>(key),
    });
}

/// Register a decoded package picture or swatch used by an illustrated choice.
pub(crate) fn register_choice_image(ctx: &egui::Context, key: &str, image: egui::load::SizedTexture) {
    ctx.data_mut(|d| d.insert_temp(egui::Id::unique(("tool_choice_image", key)), image));
}

pub(super) fn show(ui: &mut egui::Ui, id: &str, control: Accessory<'_>, control_rect: &mut Option<egui::Rect>) -> bool {
    match control {
        Accessory::TextAction { label, value, hint, action, target, clicked } => {
            // The box takes the whole row: a form is only as wide as its labels need, and the
            // button beside it left a path a few letters wide (#43673).
            let response = kit::row(ui, label, |ui| {
                let response = kit::text_field_reserving(ui, value, hint, 0.0).1;
                if value.is_empty() { response } else { response.backing_on_hover_text(value.as_str()) }
            });
            *control_rect = Some(response.rect);
            kit::row(ui, "", |ui| {
                let button = kit::button(ui, action, kit::Button::Normal);
                super::visible_target(ui, target, button.rect);
                *clicked = button.clicked();
            });
        }
        Accessory::IconChoice { label, options, selected } => {
            *control_rect = Some(kit::row(ui, label, |ui| kit::dropdown_icons(ui, id, selected, &options)).rect);
        }
        Accessory::ImageChoice { label, titles, images, selected, placeholder, search_hint, preview } => {
            let textures: Vec<_> = ui
                .ctx()
                .data(|data| images.iter().map(|key| key.as_ref().and_then(|k| data.get_temp(egui::Id::unique(("tool_choice_image", k))))).collect());
            *control_rect = Some(
                kit::row(ui, label, |ui| {
                    kit::swatch_picker(
                        ui,
                        id,
                        selected,
                        kit::SwatchPicker { titles: &titles, textures: &textures, choose: placeholder, search_hint, preview },
                    )
                })
                .rect,
            );
        }
        Accessory::FilteredChoice { label, value, placeholder, options, pending, font_preview, highlighted } => {
            fn shown(name: &str, font: bool) -> &str {
                if font { crate::sketch_text::shown_family(name) } else { name }
            }
            let fonts = font_preview.is_some();
            let options: Vec<_> = options
                .into_iter()
                .map(|(name, target)| kit::SearchOption { label: shown(name, fonts), value: name, handle: Some(target) })
                .collect();
            let response = kit::row(ui, label, |ui| {
                let state = ui.make_persistent_id(egui::IdSalt::new(id)).with("filter");
                let mut filter = ui.data(|data| data.get_temp::<String>(state)).unwrap_or_default();
                let current = if value.is_empty() { placeholder } else { shown(value.as_str(), fonts) };
                let chosen = match font_preview {
                    Some(kind) => {
                        let builtin = match kind {
                            solidcraft_ui_intent::form::FontPreview::Sketch => crate::font_preview::BuiltinFont::Sketch,
                            solidcraft_ui_intent::form::FontPreview::Weld => crate::font_preview::BuiltinFont::Weld,
                        };
                        let mut preview = crate::font_preview::FontDropdownPreview::new(ui.ctx(), builtin, value.as_str());
                        kit::searchable_dropdown_fitting_with_painter(ui, id, current, &mut filter, &options, pending, true, &mut preview)
                    }
                    None => kit::searchable_dropdown_fitting(ui, id, current, &mut filter, &options, pending, true),
                };
                if let Some(chosen) = chosen {
                    *value = chosen;
                    filter.clear();
                } else if ui.is_enabled() {
                    *highlighted = kit::searchable_dropdown_highlight(ui, id);
                }
                ui.data_mut(|data| data.insert_temp(state, filter));
                ui.response()
            });
            *control_rect = Some(response.rect);
        }
        Accessory::Scroll { visible_rows, children, from_top } => {
            if from_top {
                // the offset egui's ScrollArea keeps under `id_salt(id)`
                egui::scroll_area::State::default().store(ui.ctx(), ui.make_persistent_id(egui::IdSalt::new(id)));
            }
            // The handle stays faintly drawn while the pointer is away, as the History strip's does
            // (`history_bar.rs` in the kit), so a list with more below its last row in view says so.
            let style = ui.spacing().scroll;
            let scroll = &mut ui.spacing_mut().scroll;
            scroll.dormant_handle_opacity = style.dormant_handle_opacity.max(0.35);
            // Beside the rows, not over them: a handle takes the clicks on a button at a row's end.
            scroll.floating_allocated_width = style.bar_width;
            let list = egui::ScrollArea::vertical()
                .id_salt(id)
                .max_height(kit::row_height() * visible_rows as f32)
                .show(ui, |ui| super::render_fields(ui, children, None));
            ui.spacing_mut().scroll = style;
            crate::scenario::publish_rect(&format!("scroll:{id}"), list.inner_rect);
            crate::scenario::publish_count(&format!("scroll:{id}:offset"), f64::from(list.state.clamped_offset().y));
            crate::scenario::publish_count(&format!("scroll:{id}:content_height"), f64::from(list.content_size.y));
            return list.inner;
        }

        Accessory::CheckRow { label, items } => {
            kit::row(ui, label, |ui| {
                for (caption, value) in items {
                    let response = kit::checkbox(ui, caption, value);
                    if caption.is_empty() {
                        response.widget_info(|| {
                            egui::WidgetInfo::selected(egui::Role::CheckBox, ui.is_enabled(), *value, solidcraft_ui_text::tr_label(label))
                        });
                    }
                }
            });
        }

        Accessory::InitialFocus { label, text, expression } => {
            return kit::row(ui, label, |ui| if expression { kit::focused_field(ui, text) } else { kit::focused_text_field(ui, text, "") });
        }
        Accessory::GeometryPick(pick, outcome) => super::geometry_pick::show(ui, id, pick, outcome),
        Accessory::Readouts { namespace, secondary_label, wrapped, rows, chosen, hovered, acted } => {
            let mut events = super::readouts::Events { chosen, hovered, acted };
            super::readouts::show(ui, id, namespace, secondary_label, wrapped, &rows, &mut events)
        }
        Accessory::ValidatedExpression { label, value, placeholder, warning, focused } => {
            let (entered, response) = kit::checked_row(ui, label, value, placeholder, warning);
            *focused = response.has_focus();
            return entered;
        }
        Accessory::HoleChoices { label, selected, options, preview } => {
            kit::row(ui, label, |ui| {
                kit::dropdown_previews(ui, id, selected, options, |ui, index| {
                    if let Some(section) = preview(index) {
                        kit::hole_figure::preview(ui, &section);
                    }
                })
            });
        }
        Accessory::HoleFigure { section, dimensions } => return kit::hole_figure::figure(ui, section, dimensions),
        Accessory::Dimension { label, value, placeholder, unit, focus } => {
            let mut paint = |ui: &mut egui::Ui| {
                let t = solidcraft_theme::Tokens::get();
                let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), t.control_height), egui::Sense::hover());
                let suffix = ui.painter().layout_no_wrap(unit.into(), egui::FontId::proportional(t.font_body), t.form_dim);
                let right = if unit.is_empty() { rect.right() } else { (rect.right() - suffix.size().x - t.space_6).max(rect.left()) };
                let field = egui::Rect::from_min_max(rect.min, egui::pos2(right, rect.bottom()));
                let mut editor = ui.new_child(egui::UiBuilder::new().id_salt(id).max_rect(field).layout(egui::Layout::top_down(egui::Align::Min)));
                editor.set_clip_rect(ui.clip_rect().intersect(field));
                let (entered, response) = kit::checked_field(&mut editor, value, placeholder, false);
                if focus {
                    response.request_focus();
                    response.scroll_to_me(Some(egui::Align::Center));
                }
                ui.painter().galley(egui::pos2(rect.right() - suffix.size().x, rect.center().y - suffix.size().y / 2.0), suffix, t.form_dim);
                entered
            };
            return match label {
                Some(label) => kit::row(ui, label, paint),
                None => paint(ui),
            };
        }
        Accessory::Palette { items, current, more, hint, open, chosen } => super::palette::show(ui, id, &items, current, more, hint, open, chosen),
        Accessory::Notice { message, icon, severity, inspected, actions, chosen } => {
            use solidcraft_ui_intent::form::ResultSeverity;
            let t = solidcraft_theme::Tokens::get();
            let tone = match severity {
                ResultSeverity::Normal => t.form_ink,
                ResultSeverity::Warning => t.warning,
                ResultSeverity::Error => t.form_error,
            };
            ui.horizontal_wrapped(|ui| {
                let (glyph, _) = ui.allocate_exact_size(egui::Vec2::splat(t.space_16), egui::Sense::hover());
                kit::icons::paint_icon(ui.painter(), glyph, icon, 1.0);
                let response = ui.add(egui::Label::new(egui::RichText::new(message).color(tone)).sense(egui::Sense::click()).wrap());
                *inspected = response.clicked();
                for (index, (target, caption)) in actions.into_iter().enumerate() {
                    let response = kit::button(ui, caption, kit::Button::Normal);
                    crate::scenario::publish_target(&target, response.rect);
                    if response.clicked() {
                        *chosen = Some(index);
                    }
                }
            });
        }
        Accessory::List { items, selected, chosen, activated, visible_rows } => {
            super::catalog::list(ui, id, &items, selected, (chosen, activated), visible_rows)
        }
        Accessory::SavedChoice { label, display, count, with_caption, active, selected, save } => {
            *control_rect = Some(kit::row(ui, label, |ui| {
                let mut menu = |ui: &mut egui::Ui| {
                    let response = kit::dropdown_menu(ui, id, display, |ui| {
                        for index in 0..count {
                            with_caption(index, &mut |name| {
                                let item = kit::list_picker(ui, &index.to_string(), name, Some(index) == active);
                                crate::scenario::publish_target(&format!("dialog:{label}:{name}"), item.rect);
                                if item.clicked() {
                                    *selected = Some(index);
                                }
                            });
                        }
                    });
                    response.widget_info(|| {
                        let mut info = egui::WidgetInfo::labeled(egui::Role::ComboBox, ui.is_enabled(), solidcraft_ui_text::tr_by_id(label));
                        info.current_text_value = Some(display.to_owned());
                        info
                    });
                    response.rect
                };
                let choice = if let Some((save_label, save_target, modified, clicked)) = save {
                    let height = kit::row_height();
                    let width = (ui.available_width() - height - ui.spacing().item_spacing.x).max(1.0);
                    let choice = ui.allocate_ui_with_layout(egui::vec2(width, height), egui::Layout::left_to_right(egui::Align::Center), menu).inner;
                    ui.add_enabled_ui(modified, |ui| {
                        let (rect, _) = ui.allocate_exact_size(egui::Vec2::splat(height), egui::Sense::hover());
                        let action = kit::icon_button_at(ui, rect, "save", save_label);
                        super::visible_target(ui, save_target, action.rect);
                        *clicked = action.clicked();
                    });
                    choice
                } else {
                    menu(ui)
                };
                super::visible_target(ui, &format!("dialog:widget:{label}"), choice);
                choice
            }));
        }
        Accessory::Catalog { label, current, placeholder, items, selected, removed, open } => {
            *control_rect = Some(super::catalog::show(ui, id, label, current, placeholder, &items, (selected, removed, open)));
        }
        Accessory::PickList { label, selected, choices } => {
            kit::text(ui, solidcraft_ui_text::tr_label(label), kit::Text::Note(id));
            for (index, (name, target)) in choices.iter().enumerate() {
                let response = kit::list_picker(ui, target, solidcraft_ui_text::tr_label(name), *selected == index);
                crate::scenario::publish_target(target, response.rect);
                if response.clicked() {
                    *selected = index;
                }
            }
        }
        Accessory::Managed { locked, children } => {
            return kit::settings_locked_below(ui, locked, |ui| super::render_fields(ui, children, None));
        }
        Accessory::ColorWheel { label, rgb, activated } => {
            let size = egui::Vec2::splat(solidcraft_theme::Tokens::get().control_height);
            let response = kit::color_wheel_field(ui, size, rgb, solidcraft_ui_text::tr_by_id(label));
            crate::panel_runtime::register_content_focus(ui.ctx(), &response);
            *activated = response.clicked();
            *control_rect = Some(response.rect);
        }
        Accessory::ColorWheelToggle { label, caption, rgb, automatic, activated } => {
            let size = egui::Vec2::splat(solidcraft_theme::Tokens::get().control_height);

            kit::row(ui, label, |ui| {
                ui.add_enabled_ui(!*automatic, |ui| {
                    let response = kit::color_wheel_field(ui, size, rgb, solidcraft_ui_text::tr_by_id("sketch.brush_3d.custom_color"));
                    crate::panel_runtime::register_content_focus(ui.ctx(), &response);
                    *activated = response.clicked();
                });

                kit::checkbox(ui, caption, automatic);
            });
        }
        Accessory::Paint { rgb, alpha, label, caption } => {
            kit::row(ui, label, |ui| {
                if let Some(alpha) = alpha {
                    kit::color_field_with_opacity(ui, rgb, alpha);
                } else {
                    kit::color_field(ui, rgb);
                }
                kit::text(ui, caption, kit::Text::MonoCell);
            });
        }
        Accessory::Swatches { items, chosen, dragged } => {
            use kit::BackingTooltipExt as _;
            kit::swatch_grid(ui, &items, |ui, item| {
                ui.add_enabled_ui(item.enabled, |ui| {
                    let response =
                        kit::color_swatch(ui, ui.make_persistent_id(&item.key), swatch_colour(item.rgba), item.selected, &item.tip, item.key.clone());
                    if let Some(target) = &item.target {
                        crate::scenario::publish_target(target, response.rect);
                    }
                    if response.clicked() {
                        *chosen = Some(item.key.clone());
                    }
                    if response.drag_started() {
                        *dragged = Some(item.key.clone());
                    }
                })
                .response
                .backing_on_hover_text(&item.tip);
            });
        }
        Accessory::ColourGrid { items, chosen, own, own_selected, own_tip } => {
            kit::centred_swatch_grid(ui, items.len() + 1, |ui, place| {
                let Some(item) = items.get(place) else {
                    kit::color_field_swatch(ui, own, own_selected, own_tip);
                    return;
                };
                let response =
                    kit::color_swatch(ui, ui.make_persistent_id(&item.key), swatch_colour(item.rgba), item.selected, &item.tip, item.key.clone());
                if let Some(target) = &item.target {
                    crate::scenario::publish_target(target, response.rect);
                }
                if response.clicked() {
                    *chosen = Some(item.key.clone());
                }
            });
        }
        Accessory::Checked { label, value, hint, flagged } => return kit::checked_expr_row(ui, label, value, hint, flagged),
        Accessory::WeldSize(section) => super::weld::size(ui, section),
        Accessory::Drawing(drawing) => super::drawing::show(ui, drawing),
        Accessory::Tiles { tiles, chosen } => super::tiles::show(ui, id, &tiles, chosen),
        Accessory::Buttons { buttons, selected, chosen } => {
            ui.horizontal_wrapped(|ui| {
                let t = solidcraft_theme::Tokens::get();
                ui.spacing_mut().item_spacing = egui::vec2(t.space_4, t.space_4);
                for (index, (key, caption)) in buttons.iter().enumerate() {
                    let on = selected == Some(index);
                    let response = kit::button(ui, caption.as_str(), if on { kit::Button::SmallSelected } else { kit::Button::Normal });
                    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, caption));
                    super::visible_target(ui, &format!("dialog:{id}:{key}"), response.rect);
                    if response.clicked() {
                        *chosen = Some(index);
                    }
                }
            });
        }
        Accessory::WeldTexture { label, pattern, note } => super::weld::texture_row(ui, label, pattern, note),
        Accessory::SpotLooks { labels, selected, off } => super::weld::spot_looks(ui, labels, selected, off),
        Accessory::WeldReferenceLine { dashed_below, half_arrow, tail } => super::weld::reference_line(ui, dashed_below, half_arrow, tail),
        Accessory::GroupHeading(label) => {
            kit::section_heading(ui, label);
        }
        Accessory::InactiveGroup(text) => {
            let t = solidcraft_theme::Tokens::get();
            let top = ui.cursor().top();
            t.secondary_hline(ui.painter(), ui.max_rect().x_range(), top, t.dialog_rule);
            let height = t.form_inset * 2.0 + t.space_16 + t.space_2 / 2.0;
            let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), height), egui::Sense::hover());
            let radius = (t.space_6 + t.space_2 / 2.0) / 2.0;
            let dot = egui::pos2(rect.left() + t.space_14 + radius, rect.center().y);
            ui.painter().circle_filled(dot, radius, t.control_border);
            ui.painter().text(
                egui::pos2(dot.x + t.space_12, rect.center().y),
                egui::Align2::LEFT_CENTER,
                text,
                egui::FontId::proportional(t.font_body),
                t.form_dim,
            );
            *control_rect = Some(rect);
        }
        Accessory::Disclosure { label, expanded } => {
            let t = solidcraft_theme::Tokens::get();
            let (rect, response) = ui.allocate_exact_size(egui::vec2(ui.available_width(), t.control_height + t.space_8), egui::Sense::click());
            let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            let centre = egui::pos2(rect.left() + t.space_6, rect.center().y);
            kit::disclosure(ui.painter(), centre, *expanded, t.form_dim);
            let left = centre.x + t.space_14 / 2.0 + t.space_6;
            let look = egui::TextFormat::simple(kit::type_face::semibold(t.font_label), t.form_ink);
            let mut job = egui::text::LayoutJob::single_section(label.to_owned(), look);
            job.wrap = egui::text::TextWrapping::truncate_at_width((rect.right() - left).max(0.0));
            let galley = ui.painter().layout_job(job);
            let response = if galley.elided { kit::BackingTooltipExt::backing_on_hover_text(response, label) } else { response };
            let at = egui::Align2::LEFT_CENTER.align_size_within_rect(galley.size(), rect.with_min_x(left)).min;
            ui.painter().galley(at, galley, t.form_ink);
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::DisclosureTriangle, ui.is_enabled(), *expanded, label));
            ui.ctx().accesskit_node_builder(response.id, |node| node.set_expanded(*expanded));
            if response.clicked() {
                response.request_focus();
                *expanded = !*expanded;
            }
            *control_rect = Some(rect);
        }
        Accessory::ModelPreview { resource, fallback } => {
            if let Some(textures) = ui.data(|data| data.get_temp::<std::sync::Arc<kit::PreviewTextures>>(egui::Id::unique(resource))) {
                let width = ui.available_width().min(180.0);
                let (rect, response) = ui.allocate_exact_size(egui::vec2(width, width * 0.75), egui::Sense::hover());
                kit::file_preview(ui, response.id.with("preview"), rect, Some(textures.art()), response.hovered(), 1.0);
            } else {
                render(ui, [super::Field::hint("picture_unavailable", fallback)]);
            }
        }
        Accessory::LabeledToggle { label, caption, value } => {
            *control_rect = Some(kit::row(ui, label, |ui| kit::checkbox(ui, caption, value)).rect);
        }
        Accessory::BelowNote { label, text } => {
            *control_rect = Some(kit::below_row_control(ui, label, ui.available_width(), |ui| kit::text(ui, text, kit::Text::Note(id))).rect);
        }

        // A grouped pick has a single full-width caption and its trailing Remove action.
        Accessory::Removable { label: "", summary, remove, .. } => {
            let row = kit::list_row(ui, id, summary);
            *remove = row.clicked();
            solidcraft_ui_registry::publish_count(&format!("dialog:list:{id}:hovered"), f64::from(row.hovered()));
        }
        Accessory::Removable { label, summary, tip, remove } => {
            kit::row(ui, label, |ui| {
                *remove = kit::bin_button(ui, tip).clicked();
                ui.label(summary);
            });
        }
        Accessory::CountedSection { label, expanded, count, children } => {
            return kit::section_count(ui, id, label, expanded, Some(count), |ui| super::render_fields(ui, children, None)).unwrap_or(false);
        }
    }
    false
}

/// A swatch's colour: the design's or the library's own RGBA, drawn as it is.
fn swatch_colour([r, g, b, a]: [u8; 4]) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(r, g, b, a)
}
