//! Pieces of a browser of shared files, for any panel that lists folders and files: the path from
//! the top to the folder shown, a file's state against the shared copy, a file's row with its
//! picture, and the band that carries a file to another folder. Tokens only; the host's accent
//! marks folders.
use egui::{Id, Pos2, Rect, Response, Sense, Stroke, Ui, UiBuilder, Vec2, pos2, vec2};

use solidcraft_theme::{TabAccent, Tokens};

/// Where a click on [`breadcrumbs`] goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Crumb {
    /// The top, above every level.
    Top,
    /// One of the levels, counted from the top.
    Level(usize),
}

/// The way from the top to the folder shown: a home button, then each level's name, the last one
/// (the folder shown) in a stronger weight. The nearest levels that fit are shown; an ellipsis
/// stands for the ones above them, and a click on it goes to the level just above the first one
/// shown. Handles `{key}:top`, `{key}:level:{index}` and, when no other level or `top` has it,
/// `{key}:{level name}`. Returns the level clicked.
/// Tokens: `control_height, control_radius, hover, font_label, text, text_dim, space_2/4/8`.
pub fn breadcrumbs(ui: &mut Ui, key: &str, top_tip: &str, levels: &[&str]) -> Option<Crumb> {
    let t = Tokens::get();
    ui.spacing_mut().item_spacing.x = t.space_2;
    let side = t.control_height - t.space_4;
    let strong = crate::type_face::semibold(t.font_label);
    let mut to = None;
    let (top, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    let ink = if levels.is_empty() { t.text } else { t.text_dim };
    if crate::icon_button_colored(ui, top, "home", top_tip, Some(ink)).clicked() {
        to = Some(Crumb::Top);
    }
    solidcraft_ui_registry::publish_target(&format!("{key}:top"), top);
    let natural = |ui: &Ui, name: &str| ui.painter().layout_no_wrap(name.to_owned(), strong.clone(), t.text).size().x + t.space_8;
    let chevron = t.space_10;
    let step = chevron + 2.0 * t.space_2;
    let mut first = levels.len();
    let mut room = ui.available_width() - step - natural(ui, "…");
    while let Some(name) = first.checked_sub(1).and_then(|i| levels.get(i)) {
        room -= natural(ui, name) + step;
        // The folder shown is always named, cut short if it must be.
        if room < 0.0 && first < levels.len() {
            break;
        }
        first -= 1;
    }
    let hidden = first.checked_sub(1).map(|i| (i, "…"));
    let shown = hidden.into_iter().chain(levels.iter().enumerate().skip(first).map(|(i, name)| (i, *name)));
    for (index, name) in shown {
        let current = index + 1 == levels.len() && name != "…";
        let (arrow, _) = ui.allocate_exact_size(vec2(chevron, side), Sense::hover());
        crate::icons::paint_ink(ui.painter(), Rect::from_center_size(arrow.center(), Vec2::splat(chevron)), "chevron_right", t.text_dim);
        let width = natural(ui, name).min(ui.available_width()).max(0.0);
        let (rect, response) = ui.allocate_exact_size(vec2(width, side), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
        solidcraft_ui_registry::publish_target(&format!("{key}:level:{index}"), rect);
        if name != "top" && levels.iter().filter(|level| **level == name).count() == 1 {
            solidcraft_ui_registry::publish_target(&format!("{key}:{name}"), rect);
        }
        if response.hovered() && !current {
            ui.painter().rect_filled(rect, t.control_radius, t.hover);
        }
        let font = if current { strong.clone() } else { egui::FontId::proportional(t.font_label) };
        crate::paint_text(ui, rect.shrink2(vec2(t.space_4, 0.0)), name, font, if current { t.text } else { t.text_dim }, false);
        if response.clicked() {
            to = Some(Crumb::Level(index));
        }
    }
    to
}

/// How a file stands with its shared copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncState {
    /// Both are the same.
    Synced,
    /// This copy has changes to send.
    ToSend,
    /// The shared copy is newer.
    ToReceive,
    /// The file is on its way.
    Busy,
}

/// A file's [`SyncState`] as a small mark centred on `centre`: a tick, an arrow up or down, or a
/// spinner while it is busy; `tip` says it in words on hover. `backed` sets it on a disc, for a
/// mark over a picture. Tokens: `form_success, accent, warning, panel, space_8/16`.
pub fn sync_mark(ui: &Ui, id: Id, centre: Pos2, state: SyncState, tip: &str, backed: bool) {
    let t = Tokens::get();
    let p = ui.painter();
    if backed {
        p.circle_filled(centre, t.space_8, t.panel);
    }
    let area = Rect::from_center_size(centre, Vec2::splat(t.space_16));
    let mark = ui.interact(area, id, Sense::hover());
    mark.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, tip));
    if state == SyncState::Busy {
        egui::Spinner::new().size(t.space_10).color(t.accent).paint_at(ui, Rect::from_center_size(centre, Vec2::splat(t.space_10)));
    } else {
        let ink = match state {
            SyncState::ToSend => t.accent,
            SyncState::ToReceive => t.warning,
            _ => t.form_success,
        };
        p.circle_filled(centre, 7.0, ink.gamma_multiply(0.18));
        let stroke = Stroke::new(1.4, ink);
        let at = |x: f32, y: f32| centre + vec2(x, y);
        if state == SyncState::Synced {
            p.add(egui::Shape::line(vec![at(-3.0, 0.2), at(-0.8, 2.4), at(3.2, -2.2)], stroke));
        } else {
            let up = if state == SyncState::ToSend { 1.0 } else { -1.0 };
            p.line_segment([at(0.0, 3.4 * up), at(0.0, -3.2 * up)], stroke);
            p.add(egui::Shape::line(vec![at(-2.6, -0.6 * up), at(0.0, -3.3 * up), at(2.6, -0.6 * up)], stroke));
        }
    }
    crate::BackingTooltipExt::backing_on_hover_text(mark, tip);
}

/// A row of [`file_row`].
pub struct FileRow<'a> {
    /// Empty while the caller shows a field that renames it.
    pub name: &'a str,
    /// The line under the name: what it holds, its version, who saved it.
    pub detail: &'a str,
    /// A folder: its icon in the host's accent instead of a picture.
    pub folder: bool,
    /// The file's picture, or `icon` when it has none.
    pub picture: Option<crate::PreviewArt>,
    pub icon: &'a str,
    pub selected: bool,
    /// A transfer's progress, along the bottom of the picture.
    pub progress: Option<f32>,
    /// Room kept free at the row's end for the caller's marks and buttons.
    pub trailing: f32,
    pub accent: TabAccent,
}

/// What [`file_row`] laid out: the row's response, and where its name is (for a field that
/// renames it).
pub struct FileRowResponse {
    pub response: Response,
    pub name: Rect,
}

/// A folder or file in `rect`, a tall row with its picture: the name, a line of detail, lit under
/// the pointer and in the accent when selected. A folder's icon lifts under the pointer.
/// Tokens: `card_fill, hover, border, radius_md, font_button, font_small, text_dim, form_ink, space_4/10/12`.
pub fn file_row(ui: &mut Ui, id: Id, rect: Rect, row: &FileRow<'_>) -> FileRowResponse {
    let t = Tokens::get();
    let response = ui.interact(rect, id, Sense::click_and_drag());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, row.name));
    let lit = ui.ctx().animate_bool_with_time(id.with("lit"), response.hovered() || response.has_focus(), 0.12);
    if row.selected {
        ui.painter().rect(rect, t.radius_md, row.accent.soft, t.control_border_stroke(row.accent.color), egui::StrokeKind::Inside);
    } else {
        ui.painter().rect(rect, t.radius_md, t.card_fill.lerp_to_gamma(t.hover, lit), t.control_border_stroke(t.border), egui::StrokeKind::Inside);
    }
    let side = rect.height();
    let picture = rect.with_max_x(rect.left() + side + t.space_12).shrink(t.space_4);
    if row.folder {
        ui.painter().rect_filled(picture, t.radius_md, row.accent.soft);
        let lift = ui.ctx().animate_bool_with_time(id.with("lift"), response.hovered(), 0.15);
        let icon = Rect::from_center_size(picture.center() - vec2(0.0, lift * 2.0), Vec2::splat(side * 0.42 + lift * 3.0));
        crate::icons::paint_ink(ui.painter(), icon, "folder", row.accent.color);
    } else {
        crate::file_preview(ui, id.with("picture"), picture, row.picture, response.hovered(), 1.0);
        if row.picture.is_none() {
            crate::icons::paint_icon(ui.painter(), Rect::from_center_size(picture.center(), Vec2::splat(side * 0.6)), row.icon, 1.0);
        }
    }
    if let Some(fraction) = row.progress {
        let bar = Rect::from_min_max(pos2(picture.left(), picture.bottom() - t.space_6), picture.max);
        let mut strip = ui.new_child(UiBuilder::new().id_salt(id.with("progress")).max_rect(bar));
        crate::progress(&mut strip, "file_row", fraction);
    }
    let left = picture.right() + t.space_10;
    let right = rect.right() - t.space_12 - row.trailing;
    let middle = rect.center().y;
    let name = Rect::from_min_max(pos2(left, middle - 20.0), pos2(right, middle));
    crate::paint_text(ui, name, row.name, crate::type_face::semibold(t.font_button), t.form_ink, false);
    if !row.name.is_empty() {
        let detail = Rect::from_min_max(pos2(left, middle + 1.0), pos2(right, middle + 19.0));
        crate::paint_text(ui, detail, row.detail, egui::FontId::proportional(t.font_small), t.text_dim, false);
    }
    FileRowResponse { response, name }
}

/// What a click on [`carry_band`] asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Carry {
    /// Put the file down in the folder shown.
    Put,
    /// Stop carrying it.
    Cancel,
}

/// The band above a list while a file is carried to another folder: its `icon` (copy or move) and
/// `name`, the button that puts it down (`action`, refused with the reason in `refused`) and a
/// close button. Handles `{key}:put` and `{key}:cancel`.
/// Tokens: `accent, accent_soft, radius_md, control_height, form_close_size, font_label, text, space_4/8/10/16`.
pub fn carry_band(ui: &mut Ui, key: &str, icon: &str, name: &str, action: &str, refused: Option<&str>, cancel: &str) -> Option<Carry> {
    let t = Tokens::get();
    let band = Rect::from_min_size(ui.max_rect().min, vec2(ui.max_rect().width(), t.control_height + t.space_10));
    ui.painter().rect(band, t.radius_md, t.accent_soft, t.control_border_stroke(t.accent), egui::StrokeKind::Inside);
    let glyph = Rect::from_center_size(pos2(band.left() + t.space_16, band.center().y), Vec2::splat(t.space_16));
    crate::icons::paint_icon(ui.painter(), glyph, icon, 1.0);
    let close = Rect::from_center_size(pos2(band.right() - t.space_16, band.center().y), Vec2::splat(t.form_close_size));
    let room = Rect::from_min_max(band.min, pos2(close.left() - t.space_4, band.bottom()));
    let mut row = ui.new_child(UiBuilder::new().id_salt((key, "put")).max_rect(room).layout(egui::Layout::right_to_left(egui::Align::Center)));
    let kind = if refused.is_some() { crate::Button::Enabled(false) } else { crate::Button::Primary };
    let put = crate::button(&mut row, action, kind);
    solidcraft_ui_registry::publish_target(&format!("{key}:put"), put.rect);
    let text = Rect::from_min_max(pos2(glyph.right() + t.space_8, band.top()), pos2(put.rect.left() - t.space_8, band.bottom()));
    crate::paint_text(ui, text, name, crate::type_face::semibold(t.font_label), t.text, false);
    let put = match refused {
        Some(why) => crate::BackingTooltipExt::backing_on_disabled_hover_text(put, why),
        None => put,
    };
    solidcraft_ui_registry::publish_target(&format!("{key}:cancel"), close);
    if crate::icon_button_at(ui, close, "close", cancel).clicked() {
        Some(Carry::Cancel)
    } else if put.clicked() && refused.is_none() {
        Some(Carry::Put)
    } else {
        None
    }
}
