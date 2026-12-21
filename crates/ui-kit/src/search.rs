//! Command-search composition: one expanding ribbon editor and a clipped results sheet.
//! Domain ranking and command dispatch stay with the caller.
use crate::BackingTooltipExt as _;
use crate::icons;
use egui::{FontId, Rect, Response, Sense, Stroke, Ui, pos2, vec2};
use solidcraft_theme::Tokens;

#[derive(Clone, Copy)]
pub enum SearchBadge {
    Kind,
    Valid,
    Invalid,
}

/// Geometry uses the same already-eased progress as the field bounds.
pub struct SearchFieldGeometry {
    pub height: f32,
    pub radius: f32,
    pub progress: f32,
}

struct FieldSpacing {
    left: f32,
    right: f32,
    icon_gap: f32,
    key_gap: f32,
    key_padding: f32,
    editor_margin: f32,
}

impl FieldSpacing {
    fn at(progress: f32) -> Self {
        let t = Tokens::get();
        Self {
            left: egui::lerp(t.space_4..=t.space_12, progress),
            right: egui::lerp(t.space_4..=t.space_10, progress),
            icon_gap: egui::lerp(t.space_4..=t.space_12, progress),
            key_gap: egui::lerp(t.space_4..=t.space_10, progress),
            // The same pill padding at every expansion: one shortcut-cap style in every
            // search field, the closed ribbon field's cap included (#22642).
            key_padding: t.space_10,
            editor_margin: egui::lerp(0.0..=t.form_inset, progress),
        }
    }
}

pub struct CommandSearch;

impl CommandSearch {
    pub fn width() -> f32 {
        let t = Tokens::get();
        t.form_card_width * 2.0 - t.space_8
    }

    /// Reserve the translated hint at the exact editor font, plus compact controls.
    /// The small text allowance covers pixel rounding and the editor's caret. `key` is command
    /// search's own key (#12190): its cap, or none when the user took it away.
    pub fn closed_width(ctx: &egui::Context, key: Option<&str>) -> f32 {
        let t = Tokens::get();
        let spacing = FieldSpacing::at(0.0);
        let (hint, cap) = ctx.fonts_mut(|fonts| {
            (
                fonts
                    .layout_no_wrap(solidcraft_ui_text::tr_label("Search commands").to_owned(), FontId::proportional(t.font_button), t.form_dim)
                    .size()
                    .x,
                key.map_or(0.0, |key| {
                    fonts.layout_no_wrap(key.to_owned(), FontId::monospace(t.font_small), t.form_dim).size().x + spacing.key_gap + spacing.key_padding
                }),
            )
        });
        (spacing.left + t.space_16 + spacing.icon_gap + hint + cap + spacing.right + t.space_2).ceil()
    }

    /// The closed field as just its magnifier, for a bar short of room: a square button.
    pub fn compact_width(height: f32) -> f32 {
        height + Tokens::get().space_4 * 2.0
    }

    pub fn field_radius(progress: f32, floating: bool) -> f32 {
        let t = Tokens::get();
        // Preserve the original ribbon inset and rounding in both layouts.
        let closed =
            if floating { t.radius_lg.saturating_sub(t.space_4 as u8).max(t.radius_sm / 2) } else { t.radius_md.saturating_sub(t.space_2 as u8 / 2) };
        egui::lerp(f32::from(closed)..=f32::from(t.radius_xl), progress)
    }

    fn inner_radius() -> u8 {
        let t = Tokens::get();
        t.radius_xl.saturating_sub(t.space_6 as u8)
    }

    pub fn field(
        ui: &mut Ui,
        value: &mut String,
        invalid: bool,
        focus: bool,
        open: bool,
        geometry: SearchFieldGeometry,
        key: Option<&str>,
        limit: usize,
    ) -> Response {
        if crate::touch::active(ui.ctx()) && open {
            let response = crate::touch::field_with_limit(
                ui,
                egui::Id::unique("sc_sbox_text"),
                value,
                solidcraft_ui_text::tr_label("Search commands"),
                true,
                limit,
            );
            if focus {
                response.request_focus();
            }
            if invalid {
                ui.painter().rect_stroke(response.rect, Tokens::get().space_12, Stroke::new(1.0, Tokens::get().form_error), egui::StrokeKind::Inside);
            }
            for handle in ["ribbon:search", "shortcut:search", "palette:search"] {
                solidcraft_ui_registry::publish_target(handle, response.rect);
            }
            return response;
        }
        let t = Tokens::get();
        let SearchFieldGeometry { height, radius, progress } = geometry;
        let spacing = FieldSpacing::at(progress);
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let focused = open && (focus || ui.memory(|m| m.has_focus(egui::Id::unique("sc_sbox_text"))));
        let ink = if invalid {
            t.form_error
        } else if focused {
            t.form_primary
        } else {
            t.control_border
        };
        if focused {
            ui.painter().rect_filled(
                r.expand(t.space_3),
                Tokens::outset_radius(radius, t.space_3),
                if invalid { t.form_error_fill } else { t.accent_soft },
            );
        }
        ui.painter().rect(
            r,
            radius,
            t.input_fill(),
            if focused || invalid { Stroke::new(1.0, ink) } else { t.control_border_stroke(ink) },
            egui::StrokeKind::Inside,
        );
        if let Some(bevel) = t.borders.bevel {
            bevel.paint(ui.painter(), r.shrink(if focused || invalid { 1.0 } else { 0.0 }), radius, true, ui.is_enabled());
        }
        // Closed with less room than its hint takes (a narrow bar): just the magnifier.
        if !open && progress == 0.0 && r.width() + 0.5 < Self::closed_width(ui.ctx(), key) {
            icons::paint_icon(ui.painter(), Rect::from_center_size(r.center(), vec2(t.space_16, t.space_16)), "zoom", 1.0);
            solidcraft_ui_registry::publish_target("ribbon:search", r);
            solidcraft_ui_registry::publish_target("shortcut:search", r);
            solidcraft_ui_registry::publish_target("palette:search", r);
            return ui
                .interact(r, egui::Id::unique("sc_sbox_compact"), Sense::click())
                .backing_on_hover_text(solidcraft_ui_text::tr_label("Search commands"));
        }
        icons::paint_icon(
            ui.painter(),
            Rect::from_center_size(r.left_center() + vec2((spacing.left + t.space_16 / 2.0).min(r.width() / 2.0), 0.0), vec2(t.space_16, t.space_16)),
            "zoom",
            1.0,
        );
        let cap = if open { Some("Esc") } else { key };
        let key_width = cap
            .map_or(0.0, |cap| Self::key_with_padding(ui, r.right_center() - vec2(spacing.right, 0.0), cap, spacing.key_padding) + spacing.key_gap);
        let editor_left = (r.left() + spacing.left + t.space_16 + spacing.icon_gap).min(r.right());
        let editor = Rect::from_min_max(pos2(editor_left, r.top()), pos2((r.right() - spacing.right - key_width).max(editor_left), r.bottom()));
        let mono = value.contains('{');
        let response = ui
            .scope_builder(egui::UiBuilder::new().max_rect(editor), |ui| {
                ui.set_clip_rect(ui.clip_rect().intersect(editor));
                // egui 0.37 floors a text edit's height at the theme's interact height, which centred
                // the text below the field's middle.
                ui.spacing_mut().interact_size.y = height;
                ui.add_sized(
                    editor.size(),
                    super::fields::text_input(egui::TextEdit::singleline(value))
                        .min_size(vec2(0.0, height))
                        .margin(vec2(spacing.editor_margin, 0.0))
                        .id(egui::Id::unique("sc_sbox_text"))
                        .char_limit(limit)
                        .interactive(open)
                        .frame(egui::Frame::NONE)
                        .hint_text(solidcraft_ui_text::tr_label("Search commands"))
                        .font(if mono { FontId::monospace(t.font_label) } else { FontId::proportional(t.font_button) }),
                )
            })
            .inner;
        super::text_menu::keep_clipped_mobile_ime(ui, &response, true, false);
        ui.ctx().accesskit_node_builder(response.id, |node| {
            node.set_label(solidcraft_ui_text::tr_label("Search commands"));
        });
        if focus {
            response.request_focus();
        }
        if ui.rect_contains_pointer(r) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
        }
        solidcraft_ui_registry::publish_target("ribbon:search", r);
        solidcraft_ui_registry::publish_target("shortcut:search", r);
        solidcraft_ui_registry::publish_target("palette:search", r);
        response
    }

    pub(super) fn key(ui: &Ui, right: egui::Pos2, label: &str) -> f32 {
        Self::key_with_padding(ui, right, label, Tokens::get().space_10)
    }

    fn key_with_padding(ui: &Ui, right: egui::Pos2, label: &str, padding: f32) -> f32 {
        let t = Tokens::get();
        let galley = ui.painter().layout_no_wrap(label.to_owned(), FontId::monospace(t.font_small), t.form_dim);
        // One point above and below the glyph: a chip, not a box, even inside the short
        // closed ribbon field (#22642).
        let size = galley.size() + vec2(padding, t.space_2);
        let r = Rect::from_min_size(pos2(right.x - size.x, right.y - size.y / 2.0), size);
        t.container_rect(ui.painter(), r, Self::inner_radius(), t.dialog_footer, t.dialog_rule);
        let at = super::text::centred_in(ui.painter(), &galley, r.center());
        ui.painter().galley(at, galley, t.form_dim);
        size.x
    }

    pub fn heading(ui: &mut Ui, label: &str, count: usize) {
        super::Menu::heading(ui, &format!("{}  {count}", solidcraft_ui_text::tr_by_id(label)));
    }

    pub fn detail(ui: &mut Ui, text: &str) {
        let t = Tokens::get();
        crate::Container::show_backing(
            ui,
            egui::Frame::NONE.fill(t.control_fill).stroke(t.container_border(t.dialog_rule)).corner_radius(t.control_radius).inner_margin(t.space_8),
            |ui| {
                super::text(ui, text, super::Text::MonoNote("command_parameters"));
            },
        );
    }

    /// Lay out the full sheet, but allocate and paint only its unfolding height. The
    /// remembered natural height is refreshed with a sizing pass when results change.
    pub fn sheet(ui: &mut Ui, width: f32, progress: f32, command: bool, add: impl FnOnce(&mut Ui)) -> Rect {
        let t = Tokens::get();
        let id = ui.scope_id().with("search_sheet_height");
        let known = ui.ctx().data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
        let origin = ui.cursor().min;
        let clip = Rect::from_min_size(origin, vec2(width, known * progress));
        let background = ui.painter().add(egui::Shape::Noop);
        let mut child =
            ui.new_child(egui::UiBuilder::new().id_salt("search_sheet").max_rect(Rect::from_min_size(origin, vec2(width, ui.available_height()))));
        child.set_clip_rect(ui.clip_rect().intersect(clip));
        child.spacing_mut().item_spacing.y = 0.0;
        egui::Frame::NONE.inner_margin(egui::Margin { left: t.space_6 as i8, right: t.space_6 as i8, top: t.space_4 as i8, bottom: 0 }).show(
            &mut child,
            |ui| {
                ui.set_width((width - t.space_12).max(0.0));
                add(ui);
            },
        );
        child.add_space(t.space_6);
        Self::footer(&mut child, command);
        let natural = child.min_rect().height();
        ui.ctx().data_mut(|d| d.insert_temp(id, natural));
        if (known - natural).abs() > 0.5 {
            ui.ctx().request_discard("command search sheet resized");
        }
        let sheet = Rect::from_min_size(origin, vec2(width, natural * progress));
        let frame = super::Menu::frame().inner_margin(0);
        super::Container::set_backing(ui.painter(), background, frame, sheet.shrink(frame.stroke.width));
        // The edge-to-edge footer shares the card silhouette; keep the outer rule
        // above its fill, as an overflow-clipped footer would in the board.
        ui.painter().rect_stroke(sheet, t.radius_xl, frame.stroke, egui::StrokeKind::Inside);
        super::Container::paint_inset(ui.painter(), sheet, frame);
        ui.allocate_rect(sheet, Sense::hover());
        solidcraft_ui_registry::publish_target("ribbon:search_popup", sheet);
        solidcraft_ui_registry::publish_target("palette:outer", sheet);
        sheet
    }

    fn footer(ui: &mut Ui, command: bool) {
        let t = Tokens::get();
        let start = ui.cursor().min;
        let width = ui.available_width();
        let background = ui.painter().add(egui::Shape::Noop);
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(t.space_14 as i8, t.space_3 as i8)).show(ui, |ui| {
            ui.set_width((width - t.space_14 * 2.0).max(0.0));
            super::text(
                ui,
                solidcraft_ui_text::tr_by_id(if command { "search.command_keys" } else { "search.keys" }),
                super::Text::Note("search_keys"),
            );
        });
        let r = Rect::from_min_max(start, pos2(start.x + width, ui.min_rect().bottom()));
        let frame = egui::Frame::NONE.fill(t.dialog_footer).corner_radius(egui::CornerRadius { nw: 0, ne: 0, sw: t.radius_xl, se: t.radius_xl });
        super::Container::set_backing(ui.painter(), background, frame, r);
        t.secondary_hline(ui.painter(), r.x_range(), r.top(), t.dialog_rule);
        solidcraft_ui_registry::publish_rect("ribbon:search_footer", r);
    }
}

impl super::MenuItem<'_> {
    /// Search row respecting the host's minimum target height (38 pt on desktop).
    /// Shared menu states, 26 pt tile, highlighted match, path and keycap.
    pub fn search_row(&self, ui: &mut Ui, query: &str, path: &str, badge: Option<SearchBadge>) -> Response {
        let t = Tokens::get();
        let (r, response) = ui.allocate_exact_size(
            vec2(ui.available_width(), (t.control_height + t.space_10).max(ui.spacing().interact_size.y)),
            if self.enabled { Sense::click() } else { Sense::hover() },
        );
        let hot = self.enabled && (self.highlighted || response.hovered());
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(r));
        if hot {
            painter.rect_filled(r, CommandSearch::inner_radius(), t.accent_soft);
        }
        let tile = Rect::from_center_size(
            pos2(r.left() + t.space_8 + (t.space_24 + t.space_2) / 2.0, r.center().y),
            vec2(t.space_24 + t.space_2, t.space_24 + t.space_2),
        );
        painter.rect_filled(tile, CommandSearch::inner_radius(), if hot { t.accent_soft } else { t.dialog_footer });
        self.icon.paint_plain(&painter, tile.shrink(t.space_6), if self.enabled { 1.0 } else { 0.4 });
        let right = r.right() - t.space_8;
        let key_width = if self.shortcut.is_empty() {
            0.0
        } else if let Some(badge) = badge {
            let ink = match badge {
                SearchBadge::Kind => t.form_dim,
                SearchBadge::Valid => t.form_success,
                SearchBadge::Invalid => t.form_error,
            };
            let galley = painter.layout_no_wrap(self.shortcut.to_owned(), crate::type_face::semibold(t.font_small), ink);
            let size = galley.size() + vec2(t.space_16, t.space_4);
            let rect = Rect::from_min_size(pos2(right - size.x, r.center().y - size.y / 2.0), size);
            painter.rect_filled(
                rect,
                CommandSearch::inner_radius(),
                match badge {
                    SearchBadge::Invalid => t.form_error_fill,
                    SearchBadge::Valid => t.form_success_fill,
                    SearchBadge::Kind => t.dialog_footer,
                },
            );
            painter.galley(rect.min + vec2(t.space_8, t.space_2), galley, ink);
            size.x + t.space_10
        } else {
            CommandSearch::key(ui, pos2(right, r.center().y), self.shortcut) + t.space_10
        };
        let left = tile.right() + t.space_10;
        let label = self.label;
        let normal = egui::TextFormat::simple(FontId::proportional(t.font_label), if self.enabled { t.form_ink } else { t.form_dim });
        let mut job = egui::text::LayoutJob::default();
        // Match by character boundaries, including case mappings that change UTF-8 byte lengths.
        let q = query.trim().to_lowercase();
        let hit = (!q.is_empty())
            .then(|| {
                label.char_indices().find_map(|(start, _)| {
                    let mut lowered = String::new();
                    for (offset, c) in label.get(start..)?.char_indices() {
                        lowered.extend(c.to_lowercase());
                        if lowered == q {
                            return Some((start, start + offset + c.len_utf8()));
                        }
                        if !q.starts_with(&lowered) {
                            break;
                        }
                    }
                    None
                })
            })
            .flatten();
        if let Some((start, end)) = hit {
            job.append(label.get(..start).unwrap_or_default(), 0.0, normal.clone());
            job.append(
                label.get(start..end).unwrap_or_default(),
                0.0,
                egui::TextFormat::simple(crate::type_face::bold(t.font_label), t.selected_ink),
            );
            job.append(label.get(end..).unwrap_or_default(), 0.0, normal);
        } else {
            job.append(label, 0.0, normal);
        }
        job.wrap.max_width = (right - key_width - left).max(0.0);
        job.wrap.max_rows = 1;
        let galley = painter.layout_job(job);
        painter.galley(pos2(left, r.top() + t.space_3), galley, t.form_ink);
        let path_rect = Rect::from_min_max(pos2(left, r.center().y), pos2((right - key_width).max(left), r.bottom() - t.space_2));
        if let Some((tab, group)) = path.split_once('›') {
            let tab = painter.layout_no_wrap(tab.trim().to_owned(), FontId::proportional(t.font_small), t.form_dim);
            let x = (left + tab.size().x + t.space_6).min(path_rect.right());
            painter.with_clip_rect(path_rect).galley(pos2(left, path_rect.center().y - tab.size().y / 2.0), tab, t.form_dim);
            crate::icons::glyphs::breadcrumb(&painter.with_clip_rect(path_rect), pos2(x, path_rect.center().y), t.form_dim);
            super::text::paint_text(
                ui,
                Rect::from_min_max(pos2((x + t.space_6).min(path_rect.right()), path_rect.top()), path_rect.max),
                group.trim(),
                FontId::proportional(t.font_small),
                t.form_dim,
                false,
            );
        } else {
            super::text::paint_text(ui, path_rect, path, FontId::proportional(t.font_small), t.form_dim, false);
        }
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, self.enabled, label));
        solidcraft_ui_registry::publish_target(&format!("menu:{}", self.id), r);
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_editor_publishes_its_name_separately_from_the_query() {
        for query in ["", "extrude"] {
            let ctx = crate::test_support::context();
            ctx.enable_accesskit();
            let mut value = query.to_owned();
            let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 100.0))), ..Default::default() };
            let output = crate::test_support::raw_frame(&ctx, input, |ui| {
                CommandSearch::field(
                    ui,
                    &mut value,
                    false,
                    true,
                    true,
                    SearchFieldGeometry { height: 40.0, radius: 10.0, progress: 1.0 },
                    Some("S"),
                    4096,
                );
            });
            let nodes = &output.platform_output.accesskit_update.as_ref().unwrap().nodes;
            let fields: Vec<_> = nodes.iter().filter(|(_, node)| node.role() == egui::accesskit::Role::TextInput).collect();
            assert_eq!(fields.len(), 1);
            let field = &fields[0].1;
            assert_eq!(field.label(), Some(solidcraft_ui_text::tr_label("Search commands")));
            if !query.is_empty() {
                assert_eq!(field.value(), Some(query), "the accessible name does not replace the editable query");
            }
        }
    }

    #[test]
    fn search_corners_interpolate_and_nested_arcs_are_concentric() {
        let t = Tokens::get();
        for floating in [true, false] {
            let closed = if floating { 4.0 } else { 5.0 };
            for progress in [0.0, 0.5, 1.0] {
                let radius = CommandSearch::field_radius(progress, floating);
                assert_eq!(radius, egui::lerp(closed..=10.0, progress));
                let rect = Rect::from_min_size(pos2(20.0, 20.0), vec2(188.0, 40.0));
                let ring = rect.expand(t.space_3);
                let ring_radius = radius + t.space_3;
                assert_eq!(ring_radius, radius + 3.0);
                assert_eq!(rect.min + vec2(radius, radius), ring.min + vec2(ring_radius, ring_radius));
                // Inspect the real paint shapes so a stale fill/ring radius cannot
                // pass by merely keeping the geometry calculation correct.
                let ctx = crate::test_support::context();
                let mut query = String::new();
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    CommandSearch::field(ui, &mut query, false, true, true, SearchFieldGeometry { height: 40.0, radius, progress }, Some("S"), 4096);
                });
                output.textures_delta.clear();
                let shapes: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Rect(r) => Some(r),
                        _ => None,
                    })
                    .collect();
                let fill = shapes.iter().find(|r| r.fill == t.control_fill).expect("field fill");
                let ring = shapes.iter().find(|r| r.fill == t.accent_soft).expect("focus ring");
                assert_eq!(fill.corner_radius, egui::CornerRadius::same(radius.round() as u8));
                assert_eq!(ring.corner_radius, egui::CornerRadius::same((radius + t.space_3).round() as u8));
                assert_eq!(ring.rect, fill.rect.expand(t.space_3));
            }
        }
        assert_eq!(t.radius_xl, 10);
        assert_eq!(CommandSearch::inner_radius(), 4);
        assert_eq!(f32::from(CommandSearch::inner_radius()), f32::from(t.radius_xl) - t.space_6);
    }

    #[test]
    fn closed_and_open_keycaps_are_drawn_with_one_pill_style() {
        // #22642: the cap at the end of the closed ribbon field was drawn unlike the
        // Preferences pill: the closed field padded the shared painter by `space_4`, and the
        // cap stood `space_4` over its glyph, filling the short field like a box.
        let t = Tokens::get();
        let ctx = crate::test_support::context();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 100.0))), ..Default::default() };
        for (progress, open, cap) in [(0.0, false, "S"), (1.0, true, "Esc")] {
            let radius = CommandSearch::field_radius(progress, false);
            let mut query = String::new();
            let output = crate::test_support::raw_frame(&ctx, input.clone(), |ui| {
                CommandSearch::field(ui, &mut query, false, false, open, SearchFieldGeometry { height: 40.0, radius, progress }, Some("S"), 4096);
            });
            let text = ctx.fonts_mut(|fonts| fonts.layout_no_wrap(cap.to_owned(), FontId::monospace(t.font_small), t.form_dim).size());
            let pill = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::Shape::Rect(rect) if rect.fill == t.dialog_footer => Some(rect),
                    _ => None,
                })
                .next()
                .expect("the shortcut cap is drawn");
            assert!(
                (pill.rect.width() - (text.x + t.space_10)).abs() < 0.5,
                "the cap at progress {progress} keeps the shared pill padding: {:?}",
                pill.rect
            );
            assert!(
                (pill.rect.height() - (text.y + t.space_2)).abs() < 0.5,
                "the cap at progress {progress} stays a chip, not a box: {:?}",
                pill.rect
            );
        }
    }

    #[test]
    fn keycap_glyphs_read_centred_in_their_pills() {
        // #23381: the glyph's row box was centred in the chip, but the font's capitals sit low
        // in their row box, so the glyph read low in the pill. Its ink must sit in the middle.
        let ctx = crate::test_support::context();
        let input = egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(600.0, 100.0))), ..Default::default() };
        let output = crate::test_support::raw_frame(&ctx, input, |ui| {
            CommandSearch::key(ui, pos2(120.0, 60.0), "S");
        });
        let ink = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.pos.y + text.galley.mesh_bounds.center().y),
                _ => None,
            })
            .expect("the cap's glyph");
        // The cap's box is centred on the given right-hand point; so must the glyph's ink be.
        assert!((ink - 60.0).abs() <= 0.5, "the cap's ink centre {ink} is {} pt off the pill centre", ink - 60.0);
    }

    #[test]
    fn square_theme_search_and_focus_ring_stay_square_through_expansion() {
        let tokens = Tokens { radius_sm: 0, radius_md: 0, radius_lg: 0, radius_xl: 0, control_radius: 0, sketch_mode_radius: 0, ..Tokens::dark() };
        let _theme = solidcraft_theme::scoped_tokens(tokens);
        let mut radii = Vec::new();
        for floating in [false, true] {
            for progress in [0.0, 0.5, 1.0] {
                let radius = CommandSearch::field_radius(progress, floating);
                let ctx = crate::test_support::context();
                let mut query = String::new();
                let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                    CommandSearch::field(ui, &mut query, false, true, true, SearchFieldGeometry { height: 40.0, radius, progress }, Some("S"), 4096);
                });
                output.textures_delta.clear();
                for shape in output.shapes {
                    if let egui::Shape::Rect(rect) = shape.shape
                        && (rect.fill == tokens.control_fill || rect.fill == tokens.accent_soft)
                    {
                        radii.push(rect.corner_radius);
                    }
                }
            }
        }
        assert_eq!(radii.len(), 12, "field and focus ring in both layouts at three expansion stages");
        assert!(radii.iter().all(|radius| *radius == egui::CornerRadius::ZERO));
    }
}
