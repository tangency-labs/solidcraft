//! File/start presentation; callers retain commands, caches and recovery ownership.
use super::{
    metrics::dimension,
    text::{paint_text, paint_text_aligned},
};
use crate::BackingTooltipExt as _;
use egui::{Color32, FontId, InnerResponse, Rect, Response, Sense, Stroke, TextureId, Ui, Vec2, pos2, vec2};
use solidcraft_theme::Tokens;

pub struct RecoveryMessage<'a> {
    pub title: &'a str,
    pub before_filename: &'a str,
    pub filename: &'a str,
    pub after_filename: &'a str,
}

pub struct RecentRow<'a> {
    pub title: &'a str,
    pub path: &'a str,
    pub when: &'a str,
    pub workspace: &'a str,
    pub thumbnail: Option<crate::PreviewArt>,
    /// The design's picture could not be made (empty or unreadable). Draws a dimmed placeholder,
    /// so it reads as "no preview" rather than as one still loading.
    pub thumbnail_failed: bool,
    /// What hovering the row says about the file's signing provenance, when it has any.
    pub security: Option<&'a str>,
}

/// A picture the host gives a kit surface: a name in the kit's icon set, a texture the host made
/// (its own app icon, say), or the host's own painter, called with the icon's rect and opacity.
#[derive(Clone, Copy)]
pub enum Icon<'a> {
    Kit(&'a str),
    Texture(TextureId),
    Paint(&'a dyn Fn(&egui::Painter, Rect, f32)),
}

impl<'a> From<&'a str> for Icon<'a> {
    fn from(name: &'a str) -> Self {
        Icon::Kit(name)
    }
}

impl<'a> From<&'a String> for Icon<'a> {
    fn from(name: &'a String) -> Self {
        Icon::Kit(name)
    }
}

impl Icon<'_> {
    /// No picture at all: an empty kit name.
    pub fn is_blank(&self) -> bool {
        matches!(self, Icon::Kit(""))
    }

    /// As [`Self::paint`], with a kit icon in its plain colours rather than accented.
    pub fn paint_plain(&self, painter: &egui::Painter, rect: Rect, opacity: f32) {
        match self {
            Icon::Kit(name) => crate::icons::paint_icon(painter, rect, name, opacity),
            host => host.paint(painter, rect, opacity),
        }
    }

    pub fn paint(&self, painter: &egui::Painter, rect: Rect, opacity: f32) {
        match self {
            Icon::Kit(name) => crate::icons::paint_accented(painter, rect, name, None, opacity),
            Icon::Texture(texture) => {
                painter.image(
                    *texture,
                    rect,
                    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
                    Tokens::get().file_image_tint.gamma_multiply(opacity),
                );
            }
            Icon::Paint(paint) => paint(painter, rect, opacity),
        }
    }
}

#[derive(Clone, Copy)]
pub struct SampleCard<'a> {
    pub title: &'a str,
    pub description: &'a str,
    pub icon: Icon<'a>,
    pub thumbnail: Option<crate::PreviewArt>,
}

/// Shared start-page surfaces. Every allocation is bounded by the caller's width.
pub struct FileView;

impl FileView {
    pub fn page<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        let host = super::Container::new(ui.ctx(), super::Surface::Viewport);
        let panel = host.central();
        let frame = host.edge_frame(Tokens::get().file_background);
        super::Container::show_central(ui, panel, frame, add)
    }

    pub fn content<R>(ui: &mut Ui, narrow: bool, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        let t = Tokens::get();
        let inset = if narrow { t.space_16 } else { t.file_content_inset_x };
        egui::Frame::NONE.inner_margin(egui::Margin::symmetric(inset as i8, t.file_content_inset_y as i8)).show(ui, add)
    }

    pub fn subtitle(ui: &mut Ui, text: &str) {
        let t = Tokens::get();
        let galley = ui.painter().layout(text.to_owned(), FontId::proportional(t.font_heading), t.file_dim, dimension(ui.available_width()));
        let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
        ui.painter().galley(rect.min, galley, t.file_dim);
    }

    pub fn detail(ui: &mut Ui, text: &str) {
        let t = Tokens::get();
        let galley = ui.painter().layout(text.to_owned(), FontId::proportional(t.font_label), t.file_dim, dimension(ui.available_width()));
        let (rect, _) = ui.allocate_exact_size(galley.size(), Sense::hover());
        ui.painter().galley(rect.min, galley, t.file_dim);
    }

    pub fn section<R>(ui: &mut Ui, title: &str, gap: f32, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            Self::section_title(ui, title);
            ui.add_space(dimension(gap));
            add(ui)
        })
    }

    pub fn grid(ui: &mut Ui, id: &str, min_width: f32, count: usize, mut cell: impl FnMut(&mut Ui, usize, f32)) {
        let t = Tokens::get();
        let gap = t.file_grid_gap;
        let (columns, width) = grid_geometry(ui.available_width(), min_width, count);
        ui.push_id(id, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for row in (0..count).step_by(columns) {
                if row > 0 {
                    ui.add_space(gap);
                }
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for index in row..(row + columns).min(count) {
                        ui.scope_builder(
                            egui::UiBuilder::new()
                                .max_rect(Rect::from_min_size(ui.next_widget_position(), vec2(width, 0.0)))
                                .layout(egui::Layout::top_down(egui::Align::Min)),
                            |ui| {
                                ui.set_width(width);
                                cell(ui, index, width);
                            },
                        );
                    }
                });
            }
        });
    }

    pub fn recent_list<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        let t = Tokens::get();
        crate::Container::show_backing(
            ui,
            egui::Frame::NONE.fill(t.file_surface).stroke(t.tertiary_border(t.file_border)).corner_radius(t.radius_xl),
            |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let key = ui.scope_id().with("file_recent_index");
                ui.ctx().data_mut(|data| data.insert_temp(key, 0_usize));
                let result = add(ui);
                ui.ctx().data_mut(|data| data.remove::<usize>(key));
                result
            },
        )
    }

    /// The start page's header: room for the host's mark beside the product's name, over a soft
    /// glow. Gives the header's area; [`Self::hero_art`] draws the mark and the name there, last,
    /// so that a page faded over the glow leaves them lit.
    pub fn hero(ui: &mut Ui, name: &str) -> Rect {
        let t = Tokens::get();
        let width = dimension(ui.available_width());
        let (rect, response) = ui.allocate_exact_size(vec2(width, t.file_tile_height * 1.5), Sense::hover());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, name));
        let glow = t.form_ink.gamma_multiply(GLOW_ALPHA);
        // The glow fades out before the top of the visible page instead of being cut off there.
        let reach = rect.expand2(vec2(0.0, t.space_24 * 1.5));
        let up = (reach.center().y - ui.clip_rect().top()).clamp(0.0, reach.height() / 2.0);
        paint_glow(ui.painter(), reach.center(), vec2(reach.width() * 0.36, reach.height() / 2.0), up, glow);
        rect
    }

    /// The mark and the name of [`Self::hero`], centred in its `rect`. `mark` draws the host's
    /// mark `height` high, centred, on a surface of the given colour.
    pub fn hero_art(ui: &mut Ui, rect: Rect, name: &str, mark: &dyn Fn(&egui::Painter, egui::Pos2, f32, Color32)) {
        let t = Tokens::get();
        let width = rect.width();
        let glow = t.form_ink.gamma_multiply(GLOW_ALPHA);
        let size = t.font_start_title * 2.25;
        let mut galley = ui.painter().layout_no_wrap(name.to_owned(), crate::type_face::semibold(size), t.form_ink);
        let mut height = t.file_tile_height + t.space_8;
        let gap = t.space_24 * 2.0;
        // A narrow page shrinks the mark and the name together.
        let scale = (width / (height + gap + galley.size().x).max(1.0)).min(1.0);
        if scale < 1.0 {
            height *= scale;
            galley = ui.painter().layout_no_wrap(name.to_owned(), crate::type_face::semibold(size * scale), t.form_ink);
        }
        // The mark is a little narrower than it is high.
        let mark_width = height * 0.86;
        let both = Rect::from_center_size(rect.center(), vec2(mark_width + gap * scale + galley.size().x, rect.height()));
        let (mark_area, _) = both.split_left_right_at_x(both.left() + mark_width);
        let name_area = egui::Align2::RIGHT_CENTER.align_size_within_rect(galley.size(), both);
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        mark(&painter, mark_area.center(), height, t.file_background.blend(glow));
        painter.galley(name_area.min, galley, t.form_ink);
    }

    pub fn title(ui: &mut Ui, title: &str) {
        let t = Tokens::get();
        let galley = ui.painter().layout_no_wrap(title.to_owned(), crate::type_face::semibold(t.font_start_title), t.form_ink);
        let (rect, _) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), galley.size().y), Sense::hover());
        ui.painter().with_clip_rect(ui.clip_rect().intersect(rect)).galley(rect.min, galley, t.form_ink);
    }

    pub fn section_title(ui: &mut Ui, title: &str) {
        let t = Tokens::get();
        let galley = ui.painter().layout_no_wrap(title.to_owned(), crate::type_face::semibold(t.font_intro), t.form_ink);
        let (rect, _) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), galley.size().y), Sense::hover());
        ui.painter().with_clip_rect(ui.clip_rect().intersect(rect)).galley(rect.min, galley, t.form_ink);
    }

    pub fn tile_min_width() -> f32 {
        Tokens::get().form_card_width - Tokens::get().space_24
    }
    pub fn sample_min_width() -> f32 {
        Tokens::get().file_nav_width - Tokens::get().file_tile_height
    }

    pub fn rail<R>(ui: &mut Ui, rect: Rect, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Min)), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(rect));
            ui.painter().rect_filled(rect, 0, Tokens::get().file_rail);
            Self::navigation(ui, add).inner
        })
    }

    pub fn navigation<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> InnerResponse<R> {
        let t = Tokens::get();
        crate::Container::show_backing(
            ui,
            egui::Frame::NONE.fill(t.file_rail).inner_margin(egui::Margin::symmetric(t.space_10 as i8, t.space_14 as i8)),
            |ui| {
                ui.spacing_mut().item_spacing.y = t.space_2;
                add(ui)
            },
        )
    }

    pub fn nav_row(ui: &mut Ui, id: &str, label: &str, shortcut: &str, selected: bool, enabled: bool) -> Response {
        let t = Tokens::get();
        ui.add_enabled_ui(enabled, |ui| {
            let (rect, response) = allocate(ui, id, ui.available_width(), t.file_nav_height, label);
            if selected || response.hovered() || response.has_focus() {
                ui.painter().rect_filled(rect, t.radius_lg, t.file_rail_hover);
            }
            let inner = rect.shrink2(vec2(t.space_12, 0.0));
            let key_width =
                ui.painter().layout_no_wrap(shortcut.to_owned(), FontId::monospace(t.font_small), t.file_rail_ink).size().x.min(inner.width());
            let label_rect = Rect::from_min_max(inner.min, pos2((inner.right() - key_width - t.space_8).max(inner.left()), inner.bottom()));
            let ink = if ui.is_enabled() { t.file_rail_ink } else { t.file_rail_ink.gamma_multiply(0.5) };
            paint_text(
                ui,
                label_rect,
                label,
                if selected { crate::type_face::semibold(t.font_heading) } else { FontId::proportional(t.font_heading) },
                ink,
                false,
            );
            paint_text(
                ui,
                Rect::from_min_max(pos2(inner.right() - key_width, inner.top()), inner.max),
                shortcut,
                FontId::monospace(t.font_small),
                ink,
                false,
            );
            response
        })
        .inner
    }

    pub fn back_to(ui: &mut Ui, id: &str, template: &str, document: &str, shortcut: &str) -> Response {
        let t = Tokens::get();
        let (rect, response) = allocate(ui, id, ui.available_width(), t.file_back_height, &template.replace("{name}", document));
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(rect, t.radius_lg, t.file_rail_hover);
        }
        let inner = rect.shrink2(vec2(t.space_12, 0.0));
        let icon = Rect::from_center_size(pos2(inner.left() + t.form_icon_size / 2.0, inner.center().y), Vec2::splat(t.form_icon_size));
        crate::icons::paint_ink_mirrored(ui.painter(), icon, "chevron_right", t.file_rail_ink);
        let key = ui.painter().layout_no_wrap(shortcut.to_owned(), FontId::monospace(t.font_small), t.file_rail_ink);
        let key_rect = Rect::from_center_size(
            pos2(inner.right() - (key.size().x + t.space_10) / 2.0, inner.center().y),
            key.size() + vec2(t.space_10, t.space_4),
        );
        ui.painter().rect_stroke(key_rect, t.radius_sm, Stroke::new(1.0, t.file_rail_ink.gamma_multiply(0.5)), egui::StrokeKind::Inside);
        paint_text(ui, key_rect.shrink2(vec2(t.space_4, 0.0)), shortcut, FontId::monospace(t.font_small), t.file_rail_ink, false);
        let (before, after) = template.split_once("{name}").unwrap_or((template, ""));
        let mut job = egui::text::LayoutJob::default();
        for (text, font) in [
            (before, FontId::proportional(t.font_button)),
            (document, crate::type_face::semibold(t.font_button)),
            (after, FontId::proportional(t.font_button)),
        ] {
            job.append(text, 0.0, egui::TextFormat::simple(font, t.file_rail_ink));
        }
        let text_rect = Rect::from_min_max(
            pos2(icon.right() + t.space_10, inner.top()),
            pos2((key_rect.left() - t.space_8).max(icon.right() + t.space_10), inner.bottom()),
        );
        job.wrap.max_width = text_rect.width();
        job.wrap.max_rows = 1;
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        ui.painter().with_clip_rect(ui.clip_rect().intersect(text_rect)).galley(
            pos2(text_rect.left(), text_rect.center().y - galley.size().y / 2.0),
            galley,
            t.file_rail_ink,
        );
        ui.add_space(t.space_10);
        response
    }

    pub fn separator(ui: &mut Ui) {
        let t = Tokens::get();
        ui.add_space(t.space_10);
        let (rect, _) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), 1.0), Sense::hover());
        t.secondary_hline(
            ui.painter(),
            (rect.left() + t.space_12)..=(rect.right() - t.space_12).max(rect.left() + t.space_12),
            rect.center().y,
            t.file_rail_ink.gamma_multiply(0.25),
        );
        ui.add_space(t.space_10);
    }

    pub fn action_tile<'a>(ui: &mut Ui, id: &str, width: f32, icon: impl Into<Icon<'a>>, label: &str, subtitle: &str, primary: bool) -> Response {
        let t = Tokens::get();
        let (rect, response) = allocate(ui, id, width, t.file_tile_height, label);
        card(ui, rect, &response, primary);
        let inner = rect.shrink(t.space_16);
        let icon_size = t.file_tile_icon.min(inner.height()).min(inner.width());
        let icon_rect = Rect::from_center_size(pos2(inner.left() + icon_size / 2.0, inner.center().y), Vec2::splat(icon_size));
        icon.into().paint(ui.painter(), icon_rect, if ui.is_enabled() { 1.0 } else { 0.45 });
        let text_rect = Rect::from_min_max(pos2((icon_rect.right() + t.space_14).min(inner.right()), inner.top()), inner.max);
        let ink = if primary { t.file_primary_ink } else { t.form_ink };
        let mut title_job = egui::text::LayoutJob::simple(label.to_owned(), crate::type_face::semibold(t.font_heading), ink, text_rect.width());
        title_job.wrap.max_rows = 1;
        let title = ui.fonts_mut(|fonts| fonts.layout_job(title_job));
        let mut caption_job = egui::text::LayoutJob::simple(subtitle.to_owned(), FontId::proportional(t.font_label), t.file_dim, text_rect.width());
        caption_job.wrap.max_rows = 2;
        let caption = ui.fonts_mut(|fonts| fonts.layout_job(caption_job));
        // A tile with no caption centres its title alone.
        let caption_height = if subtitle.is_empty() { 0.0 } else { t.space_2 + caption.size().y };
        let group_height = title.size().y + caption_height;
        let top = text_top(text_rect, group_height);
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(text_rect));
        painter.galley(pos2(text_rect.left(), top), title.clone(), ink);
        painter.galley(pos2(text_rect.left(), top + title.size().y + t.space_2), caption, t.file_dim);
        if subtitle.is_empty() {
            return response;
        }
        response.backing_on_hover_text(format!("{label}\n{subtitle}"))
    }

    pub fn recent_row(ui: &mut Ui, id: &str, row: RecentRow<'_>) -> Response {
        let t = Tokens::get();
        let (rect, response) = allocate(ui, id, ui.available_width(), t.file_recent_height, row.title);
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(rect, t.radius_lg, t.hover);
        }
        let list = ui.stack().iter().find_map(|node| {
            let key = node.unique_id.with("file_recent_index");
            ui.ctx().data(|data| data.get_temp::<usize>(key)).map(|index| (key, index))
        });
        if let Some((key, index)) = list {
            if index > 0 {
                ui.painter().hline(rect.x_range(), rect.top(), t.tertiary_border(t.file_border));
            }
            ui.ctx().data_mut(|data| data.insert_temp(key, index.saturating_add(1)));
        }
        let inner = rect.shrink2(vec2(t.space_14, t.space_8));
        let preview = Rect::from_min_size(inner.min, vec2(t.space_24 * 2.0, inner.height()).min(inner.size()));
        let lit = response.hovered() || response.has_focus();
        crate::file_preview(ui, response.id.with("preview"), preview, row.thumbnail, lit, 1.0);
        if row.thumbnail.is_none() {
            // A design whose picture could not be made shows a fainter box, so it reads as "no
            // preview" rather than as one still being drawn.
            let opacity = if row.thumbnail_failed { 0.4 } else { 1.0 };
            crate::icons::paint_accented(
                ui.painter(),
                Rect::from_center_size(preview.center(), Vec2::splat(t.space_24.min(preview.height()))),
                "box",
                None,
                opacity,
            );
        }
        let left = (preview.right() + t.space_14).min(inner.right());
        let content = Rect::from_min_max(pos2(left, inner.top()), inner.max);
        // At narrow widths the same row keeps title and path, leaving optional metadata out.
        if content.width() < t.form_card_width * 2.0 {
            let half = content.center().y;
            paint_text(
                ui,
                Rect::from_min_max(content.min, pos2(content.right(), half)),
                row.title,
                crate::type_face::medium(t.font_button),
                t.form_ink,
                false,
            );
            paint_text_aligned(
                ui,
                Rect::from_min_max(pos2(left, half), content.max),
                row.path,
                FontId::monospace(t.font_body),
                t.file_dim,
                false,
                true,
            );
        } else {
            let when_width = t.space_24 * 5.0;
            let workspace_width = t.form_label_width * 2.0;
            let remaining = (content.width() - when_width - workspace_width - t.space_14 * 3.0).max(0.0);
            let title_width = remaining * 0.4;
            let path_left = left + title_width + t.space_14;
            let when_left = content.right() - workspace_width - t.space_14 - when_width;
            let workspace_left = content.right() - workspace_width;
            paint_text(
                ui,
                Rect::from_min_max(content.min, pos2(left + title_width, content.bottom())),
                row.title,
                crate::type_face::medium(t.font_button),
                t.form_ink,
                false,
            );
            paint_text_aligned(
                ui,
                Rect::from_min_max(pos2(path_left, content.top()), pos2((when_left - t.space_14).max(path_left), content.bottom())),
                row.path,
                FontId::monospace(t.font_body),
                t.file_dim,
                false,
                true,
            );
            paint_text(
                ui,
                Rect::from_min_max(pos2(when_left, content.top()), pos2(when_left + when_width, content.bottom())),
                row.when,
                FontId::proportional(t.font_label),
                t.file_dim,
                false,
            );
            ui.painter().circle_filled(pos2(workspace_left + t.space_4, content.center().y), t.space_4, t.file_rail);
            paint_text(
                ui,
                Rect::from_min_max(pos2(workspace_left + t.space_8 + t.space_6, content.top()), content.max),
                row.workspace,
                FontId::proportional(t.font_label),
                t.file_dim,
                false,
            );
        }
        match row.security {
            Some(security) => response.backing_on_hover_text(format!("{}\n{security}", row.path)),
            None => response.backing_on_hover_text(row.path),
        }
    }

    pub fn sample_grid(ui: &mut Ui, id: &str, samples: &[SampleCard<'_>]) -> Vec<Response> {
        let (columns, width) = grid_geometry(ui.available_width(), Self::sample_min_width(), samples.len());
        let heights: Vec<f32> =
            samples.chunks(columns).map(|row| row.iter().map(|sample| sample_height(ui, width, sample)).fold(0.0, f32::max)).collect();
        let mut responses = Vec::with_capacity(samples.len());
        Self::grid(ui, id, Self::sample_min_width(), samples.len(), |ui, index, width| {
            if let Some(sample) = samples.get(index) {
                let height = heights.get(index / columns).copied().unwrap_or(0.0);
                responses.push(sample_card_with_height(ui, &format!("{id}:{index}"), width, sample, height));
            }
        });
        responses
    }

    pub fn recovery_banner(
        ui: &mut Ui,
        id: &str,
        message: RecoveryMessage<'_>,
        recover: &str,
        discard: Option<&str>,
    ) -> (Response, Option<Response>) {
        let (recover, discard, _) = recovery_panel(ui, id, message, recover, discard, None, true);
        (recover, discard)
    }

    /// The recovery banner with a close (×) after its buttons, named `close` for screen readers
    /// and hover: it hides the banner and leaves the designs to recover.
    pub fn recovery_banner_closable(
        ui: &mut Ui,
        id: &str,
        message: RecoveryMessage<'_>,
        recover: &str,
        discard: Option<&str>,
        close: &str,
    ) -> (Response, Option<Response>, Option<Response>) {
        recovery_panel(ui, id, message, recover, discard, Some(close), true)
    }

    pub fn recovery_review(ui: &mut Ui, id: &str, title: &str, detail: &str, recover: &str, discard: &str) -> (Response, Option<Response>) {
        let separated = format!("\n{}", detail.trim_start());
        let (recover, discard, _) = recovery_panel(
            ui,
            id,
            RecoveryMessage { title, before_filename: &separated, filename: "", after_filename: "" },
            recover,
            Some(discard),
            None,
            false,
        );
        (recover, discard)
    }
}

/// How strong the header's glow is at its centre.
const GLOW_ALPHA: f32 = 0.06;

/// A soft elliptical glow around `centre`: `colour` there, fading to nothing at `radius`, but at
/// `up` above the centre where the room above ends.
fn paint_glow(painter: &egui::Painter, centre: egui::Pos2, radius: Vec2, up: f32, colour: Color32) {
    const SPOKES: u32 = 48;
    const RINGS: u32 = 8;
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(centre, colour);
    for ring in 1..=RINGS {
        let out = ring as f32 / RINGS as f32;
        // Eased, so the glow has no visible rim.
        let ink = colour.gamma_multiply((1.0 - out * out).powi(2));
        for spoke in 0..SPOKES {
            let angle = spoke as f32 / SPOKES as f32 * std::f32::consts::TAU;
            // Upward is negative y, and may reach no further than the room there is.
            let reach_y = if angle.sin() < 0.0 { up } else { radius.y };
            mesh.colored_vertex(centre + vec2(angle.cos() * radius.x, angle.sin() * reach_y) * out, ink);
        }
    }
    let at = |ring: u32, spoke: u32| 1 + (ring - 1) * SPOKES + spoke % SPOKES;
    for spoke in 0..SPOKES {
        mesh.add_triangle(0, at(1, spoke), at(1, spoke + 1));
        for ring in 1..RINGS {
            mesh.add_triangle(at(ring, spoke), at(ring + 1, spoke), at(ring + 1, spoke + 1));
            mesh.add_triangle(at(ring, spoke), at(ring + 1, spoke + 1), at(ring, spoke + 1));
        }
    }
    painter.add(mesh);
}

/// Where a tile's title and caption start: centred in `area`, or at its top when they are taller
/// (a system font with tall lines, a wrapped translation, #7483), so the caption loses its end
/// rather than the title its top.
pub fn text_top(area: Rect, height: f32) -> f32 {
    (area.center().y - height / 2.0).max(area.top())
}

fn allocate(ui: &mut Ui, id: &str, width: f32, height: f32, label: &str) -> (Rect, Response) {
    let (rect, _) = ui.allocate_exact_size(vec2(dimension(width).min(dimension(ui.available_width())), height), Sense::hover());
    let response = ui.interact(rect, ui.make_persistent_id(id), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    if response.clicked() {
        response.request_focus();
    }
    // Request this while the containing scroll area is still open.
    if response.gained_focus() {
        response.scroll_to_me(None);
    }
    if response.enabled() && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    (rect, response)
}

fn card(ui: &Ui, rect: Rect, response: &Response, primary: bool) {
    let t = Tokens::get();
    let fill = if primary {
        t.file_primary
    } else if response.hovered() || response.has_focus() {
        t.hover
    } else {
        t.file_surface
    };
    let border = if primary || response.has_focus() { t.file_primary_border } else { t.file_border };
    ui.painter().rect(
        rect,
        t.radius_xl,
        fill,
        if primary || response.has_focus() { Stroke::new(if primary { 1.5 } else { 1.0 }, border) } else { t.tertiary_border(border) },
        egui::StrokeKind::Inside,
    );
}

fn recovery_panel(
    ui: &mut Ui,
    id: &str,
    message: RecoveryMessage<'_>,
    recover: &str,
    discard: Option<&str>,
    close: Option<&str>,
    banner: bool,
) -> (Response, Option<Response>, Option<Response>) {
    let t = Tokens::get();
    let fill = if banner { t.file_recovery } else { t.file_surface };
    let border = if banner { t.file_recovery_border } else { t.file_border };
    crate::Container::show_backing(
        ui,
        egui::Frame::NONE
            .fill(fill)
            .stroke(if banner { Stroke::new(1.0, border) } else { t.tertiary_border(border) })
            .corner_radius(t.radius_xl)
            .inner_margin(egui::Margin::symmetric(t.space_16 as i8, t.space_12 as i8)),
        |ui| {
            let width = dimension(ui.available_width());
            let button_width = |text: &str| {
                ui.painter().layout_no_wrap(text.to_owned(), crate::type_face::semibold(t.font_heading), t.form_ink).size().x + t.space_14 * 2.0
            };
            let recover_width = button_width(recover);
            let discard_width = discard.map_or(0.0, button_width);
            let close_width = if close.is_some() { t.space_8 + t.file_action_height } else { 0.0 };
            let buttons_width = recover_width + if discard.is_some() { t.space_8 + discard_width } else { 0.0 };
            let actions_width = buttons_width + close_width;
            let icon_width = if banner { t.file_recovery_icon + t.space_14 } else { 0.0 };
            let wrapped = width < icon_width + t.form_card_width + actions_width + t.space_14;
            // Wrapped, the buttons go under the text and the close (×) takes the top-right corner.
            let text_width = (width - icon_width - if wrapped { close_width } else { actions_width + t.space_14 }).max(0.0);
            let mut job = egui::text::LayoutJob::default();
            for (text, font) in [
                (message.title, crate::type_face::semibold(t.font_button)),
                (message.before_filename, FontId::proportional(t.font_button)),
                (message.filename, FontId::monospace(t.font_button)),
                (message.after_filename, FontId::proportional(t.font_button)),
            ] {
                job.append(text, 0.0, egui::TextFormat::simple(font, t.form_ink));
            }
            job.wrap.max_width = text_width;
            let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
            // The top row is as tall as a button whenever one sits in it (the row's buttons, or the ×).
            let button_row = if wrapped && close.is_none() { 0.0 } else { t.file_action_height };
            let top_height = galley.size().y.max(if banner { t.file_recovery_icon } else { 0.0 }).max(button_row);
            let height = top_height + if wrapped { t.space_12 + t.file_action_height } else { 0.0 };
            let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
            if banner {
                let well =
                    Rect::from_min_size(pos2(rect.left(), rect.top() + (top_height - t.file_recovery_icon) / 2.0), Vec2::splat(t.file_recovery_icon));
                ui.painter().rect_filled(well, t.radius_lg, t.file_recovery_well);
                crate::icons::paint_accented(ui.painter(), well.shrink(t.space_6), "status_recovery", Some("construction"), 1.0);
            }
            let text_at = pos2(rect.left() + icon_width, rect.top() + (top_height - galley.size().y) / 2.0);
            ui.painter().with_clip_rect(ui.clip_rect().intersect(rect)).galley(text_at, galley, t.form_ink);
            let action_top = if wrapped { rect.bottom() - t.file_action_height } else { rect.top() + (top_height - t.file_action_height) / 2.0 };
            let action_left = if wrapped { rect.left() } else { rect.right() - actions_width };
            let scale = if wrapped { (width / buttons_width).min(1.0) } else { 1.0 };
            let recover_rect = Rect::from_min_size(pos2(action_left, action_top), vec2(recover_width * scale, t.file_action_height));
            let discard_rect =
                Rect::from_min_size(pos2(recover_rect.right() + t.space_8 * scale, action_top), vec2(discard_width * scale, t.file_action_height));
            let a = super::actions::button_at(
                ui,
                &format!("{id}:recover"),
                recover_rect,
                egui::RichText::new(recover).font(crate::type_face::semibold(t.font_heading)),
                super::actions::Button::Primary,
            );
            let b = discard.map(|label| {
                super::actions::button_at(
                    ui,
                    &format!("{id}:discard"),
                    discard_rect,
                    egui::RichText::new(label).font(FontId::proportional(t.font_heading)),
                    super::actions::Button::Normal,
                )
            });
            // The close (×) is a square as tall as the buttons: at the end of their row, or in the
            // top-right corner when they wrap under the text.
            let close_min = if wrapped {
                pos2(rect.right() - t.file_action_height, rect.top())
            } else {
                let after = if discard.is_some() { discard_rect.right() } else { recover_rect.right() };
                pos2(after + t.space_8, action_top)
            };
            let close_rect = Rect::from_min_size(close_min, Vec2::splat(t.file_action_height));
            let c = close.map(|label| ui.push_id(format!("{id}:close"), |ui| super::actions::icon_button_at(ui, close_rect, "close", label)).inner);
            (a, b, c)
        },
    )
    .inner
}

fn grid_geometry(available: f32, min_width: f32, count: usize) -> (usize, f32) {
    let gap = Tokens::get().file_grid_gap;
    let available = dimension(available);
    let columns = (((available + gap) / (dimension(min_width).max(1.0) + gap)).floor() as usize).max(1).min(count.max(1));
    let width = ((available - gap * columns.saturating_sub(1) as f32) / columns as f32).max(0.0);
    (columns, width)
}

fn sample_height(ui: &Ui, width: f32, sample: &SampleCard<'_>) -> f32 {
    let t = Tokens::get();
    let inner_width = (dimension(width) - t.space_10 * 2.0).max(0.0);
    let title = ui.painter().layout(sample.title.to_owned(), crate::type_face::semibold(t.font_button), t.form_ink, inner_width);
    let description = ui.painter().layout(sample.description.to_owned(), FontId::proportional(t.font_body), t.file_dim, inner_width);
    t.file_sample_image_height + t.space_10 * 2.0 + t.space_8 * 2.0 + title.size().y + description.size().y
}

fn sample_card_with_height(ui: &mut Ui, id: &str, width: f32, sample: &SampleCard<'_>, min_height: f32) -> Response {
    let t = Tokens::get();
    let inner_width = (dimension(width).min(dimension(ui.available_width())) - t.space_10 * 2.0).max(0.0);
    let title = ui.painter().layout(sample.title.to_owned(), crate::type_face::semibold(t.font_button), t.form_ink, inner_width);
    let description = ui.painter().layout(sample.description.to_owned(), FontId::proportional(t.font_body), t.file_dim, inner_width);
    let height = sample_height(ui, width, sample).max(min_height);
    let (rect, response) = allocate(ui, id, width, height, sample.title);
    card(ui, rect, &response, false);
    let inner = rect.shrink(t.space_10);
    let image = Rect::from_min_size(inner.min, vec2(inner.width(), t.file_sample_image_height));
    let lit = response.hovered() || response.has_focus();
    crate::file_preview(ui, response.id.with("preview"), image, sample.thumbnail, lit, 1.0);
    if sample.thumbnail.is_none() {
        sample.icon.paint(ui.painter(), Rect::from_center_size(image.center(), Vec2::splat(t.file_tile_icon.min(image.width()))), 1.0);
    }
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(inner));
    let title_top = image.bottom() + t.space_8;
    let description_top = title_top + title.size().y + t.space_8;
    painter.galley(pos2(inner.left(), title_top), title, t.form_ink);
    painter.galley(pos2(inner.left(), description_top), description, t.file_dim);
    response.backing_on_hover_text(sample.description)
}
