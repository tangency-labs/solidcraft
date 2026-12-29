//! Shared Browser tree rows; feature modules supply content and dispatch commands.
use crate::BackingTooltipExt as _;
use crate::IconScale;
use crate::icons;
use crate::icons::glyphs::badge;
use egui::{Color32, FontId, Pos2, Rect, Sense, Stroke, pos2, vec2};
use solidcraft_theme::Tokens;
const ROW_H: f32 = super::TREE_ROW_HEIGHT;
const INDENT: f32 = 14.0;
/// Horizontal offset from a row's indent start to its fold chevron centre.
const FOLD_CENTER_OFFSET: f32 = 6.0;
/// Opacity of the faint vertical indentation guide lines under each ancestor's fold chevron (#27671).
const INDENT_GUIDE_ALPHA: f32 = 0.24;
/// Dimensions and fallback opacity for the colour-coded vertical tab beside each Browser item (#27671).
const COLOR_TAB_W: f32 = 2.5;
const COLOR_TAB_W_EYE_LEFT: f32 = 2.0;
const COLOR_TAB_H: f32 = 16.0;
const COLOR_TAB_FALLBACK_ALPHA: f32 = 0.45;
const DIM_ICON_OPACITY: f32 = 0.4;
/// A row's own colour bar: its width, and how far from the row's left edge it starts, past the
/// 3-point branch bar a lit row draws there.
const COLOUR_BAR_W: f32 = 3.0;
const COLOUR_BAR_LEFT: f32 = 4.0;
/// A badge on a row's icon: how far past the icon's right and bottom edges its 13-point circle
/// reaches, the ring that keeps it clear of the icon, and the glyph centred in it.
const BADGE: f32 = 13.0;
const BADGE_PAST_RIGHT: f32 = 5.0;
const BADGE_PAST_BOTTOM: f32 = 4.0;
const BADGE_RING: f32 = 1.5;
/// A state nobody checked has no fill to keep clear of the icon, so its ring is thinner.
const BADGE_DASH_RING: f32 = 1.2;
const BADGE_GLYPH: f32 = 10.0;
/// Sides of the polygon a dashed badge ring is drawn as.
const BADGE_RING_SIDES: usize = 16;
/// A drag over the eyes scrolls the rows when the pointer is this near their top or bottom edge,
/// by this many points a frame (#9680).
const DRAG_EDGE: f32 = 24.0;
const DRAG_SCROLL: f32 = 6.0;

/// Trailing tree action; disabled actions retain their reason and a scenario rectangle.
pub struct TreeAction<'a> {
    pub icon: &'a str,
    pub hover_only: bool,
    pub label: &'a str,
    pub reason: Option<&'a str>,
    pub target: &'a str,
}

/// A small badge on the corner of a row's icon, for a state of the thing the row names (which
/// design file a component is linked to, and whether it is still there). The host picks every
/// colour from its theme tokens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconBadge<'a> {
    /// The icon to draw in the badge.
    pub glyph: &'a str,
    /// The disc the glyph sits on, in one of the theme's state colours.
    pub fill: Color32,
    /// The glyph's colour; for an outlined badge, also the colour of its dashed ring.
    pub ink: Color32,
    /// A state nobody has checked: a plain disc with a dashed ring instead of a solid fill.
    pub outlined: bool,
}

#[derive(Default)]
pub struct Row<'a> {
    pub depth: usize,
    /// Compact single-line scene rows, with inset content and a trailing eye.
    pub compact: bool,
    /// Some(open) for rows that fold.
    pub fold: Option<bool>,
    /// Some(visible) for rows with an eye.
    pub eye: Option<bool>,
    /// The eye between the fold arrow and the radio, as before #8718, instead of at the row's end.
    pub eye_left: bool,
    /// Why what the row names isn't drawn although its own eye is on (its folder is hidden): a
    /// second line of the eye's tooltip and of the row's.
    pub eye_note: Option<&'a str>,
    pub icon: &'a str,
    pub label: &'a str,
    /// A name at the start of the label and its important ending (e.g. size and instance
    /// number). Shorten the prefix first when the name itself would be cut off.
    pub keep_name_end: Option<(&'a str, &'a str)>,
    /// A stable automation identity when several rows have the same visible label.
    pub handle: Option<&'a str>,
    /// The label is a name someone gave (a body, sketch, component, …): it is shown as typed,
    /// not translated when it happens to match a UI label.
    pub name: bool,
    /// What the row shows for `label`, when neither of the two ways `name` picks is right: a
    /// design's own name, which may be a feature's default name too.
    pub shown: Option<&'a str>,
    /// A slower second click on the label renames the row (the caller handles
    /// [`RowResp::slow_rename`]); the click is held back for the double-click delay.
    pub rename: bool,
    pub selected: bool,
    pub dim: bool,
    /// What Cut has marked, until Paste moves it: the row has a dashed outline.
    pub cut: bool,
    pub color: Option<Color32>,
    /// Draw the icon in this one colour instead of its artwork (a sketch's solve state, #7245).
    pub icon_ink: Option<Color32>,
    /// A badge on the icon's lower right corner, for a state of what the row names (a component
    /// linked to another design file, #14024).
    pub icon_badge: Option<IconBadge<'a>>,
    /// The row's tooltip (a sketch's solve state), after its full name when that is cut short.
    pub tip: Option<&'a str>,
    /// Component rows: is it the active one?
    pub radio: Option<bool>,
    /// Trailing badges: "lock", "pin", "free".
    pub badges: &'a [&'a str],
    /// A button right after the name: (icon, tooltip label), e.g. a feature's profile sketch.
    pub action: Option<(&'a str, &'a str)>,
    /// A message id the row's tooltip names it by (a body row: mesh, surface or solid body).
    pub kind_tip: Option<&'a str>,
    /// Lit by the selection or the 3D view's pointer: the item's own row, or a row leading to it.
    pub mark: Mark,
    /// A feature that failed or built with a warning, or a folded row holding one: its mark at
    /// the row's end, the message in [`Row::status_tip`].
    pub status: Option<Status>,
    /// What [`Row::status`] says: the row's tooltip, in place of [`Row::tip`] (#8834).
    pub status_tip: Option<&'a crate::StatusTip>,
    /// A colour the row is marked with down its left edge, clear of the row's own controls: a
    /// component's identification colour (#16677).
    pub colour_bar: Option<Color32>,
    /// Draw faint vertical indentation guide lines under each ancestor's fold chevron (#27671).
    pub indent_guides: bool,
    /// Draw a colour-coded vertical tab beside this row's controls and icon (#27671).
    pub color_tabs: bool,
    /// The size of the row's icons: the row, its eye, its radio and its buttons grow with them.
    pub icon_scale: IconScale,
    /// Optional accent colour for this row's vertical colour tab (#27671).
    pub tab_color: Option<Color32>,
    /// Optional document appearance and shared trailing text slots.
    pub swatch: Option<Color32>,
    pub secondary: &'a str,
    pub count: &'a str,
    pub modified: bool,
    pub subtitle: &'a str,
    pub actions: &'a [TreeAction<'a>],
    pub radio_hint: &'a str,
    /// Bytes of the label to draw strong: the part a search matched. Kept only while the label is
    /// shown exactly as given (a name not reordered for right-to-left text).
    pub emphasis: Option<std::ops::Range<usize>>,
}

/// How a row relates to what the selection and the 3D view's pointer light.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mark {
    #[default]
    None,
    /// A row a lit item is inside (its component, placement, folder or group): a faint bar.
    Branch,
    /// A lit item's own row: a solid bar, and the hover colour unless it is selected.
    Here,
}

/// A feature's build state as its row marks it; the worse one sorts last.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Warning,
    Error,
}

impl Status {
    /// The icon and the scenario handle's word.
    pub fn icon(self) -> &'static str {
        match self {
            Status::Warning => "warning",
            Status::Error => "error",
        }
    }
}

/// What happened on a row.
#[derive(Default)]
pub struct RowResp {
    pub rect: Option<Rect>,
    /// Where the name is drawn, for editing it in place.
    pub label_rect: Option<Rect>,
    pub row_id: Option<egui::Id>,
    pub clicked: bool,
    pub double: bool,
    /// A slower second click on the row's name: rename it.
    pub slow_rename: bool,
    pub secondary: Option<Pos2>,
    pub fold: bool,
    /// The eye was clicked, or a drag over the eyes sets it (#9680, see [`eye_drag_id`]).
    pub eye: bool,
    pub eye_rect: Option<Rect>,
    pub radio: bool,
    /// The row's [`Row::action`] button was clicked.
    pub action: bool,
    pub hovered: bool,
    /// The row's response (drag and drop).
    pub resp: Option<egui::Response>,
    /// The press began on the fold arrow, eye or radio (not a drag of the row).
    pub on_control: bool,
    /// Centres of the fold arrow, eye and radio, for rows that publish them under other handles.
    pub fold_at: Option<Pos2>,
    pub eye_at: Option<Pos2>,
    pub radio_at: Option<Pos2>,
    /// Where the label starts.
    pub label_left: Option<f32>,
    pub actions: Vec<egui::Response>,
}

/// How a host shows a row's label: `name` when the label is a name someone gave (shown as typed,
/// with the host's own default names translated), otherwise a label the host may translate.
pub type RowNames = fn(label: &str, name: bool) -> String;

static ROW_NAMES: std::sync::OnceLock<RowNames> = std::sync::OnceLock::new();

/// Install the host's row-label translator, once per process, before the first frame. Calling
/// it again does nothing. Without one, a given name is shown as typed (in display order) and any
/// other label through the installed catalogs.
pub fn install_row_names(names: RowNames) {
    if ROW_NAMES.set(names).is_err() {
        log::debug!("a row-label translator is already installed");
    }
}

/// The text a row shows for `label`.
fn row_text(label: &str, name: bool) -> String {
    match ROW_NAMES.get() {
        Some(names) => names(label, name),
        None if name => solidcraft_ui_text::bidi::visual(label).into_owned(),
        None => solidcraft_ui_text::tr_label(label).to_string(),
    }
}

/// The state a drag over the eyes sets them to: the first eye's new state, while the button is
/// down (egui temporary data). Absent when no eye drag is under way.
pub fn eye_drag_id() -> egui::Id {
    egui::Id::unique("sc_tree_eye_drag")
}

/// The badge on a row icon's lower right corner: a small circle standing past the icon's edge, kept
/// clear of the icon by a ring in the panel colour, with the glyph centred in it. A faded row fades
/// its badge with its label.
fn paint_icon_badge(p: &egui::Painter, icon: Rect, badge: IconBadge<'_>, opacity: f32, size: IconScale) {
    let t = Tokens::get();
    let radius = size.of(BADGE) / 2.0;
    let centre = pos2(icon.right() + BADGE_PAST_RIGHT - radius, icon.bottom() + BADGE_PAST_BOTTOM - radius);
    let ink = badge.ink.gamma_multiply(opacity);
    if badge.outlined {
        p.circle_filled(centre, radius, badge.fill.gamma_multiply(opacity));
        p.add(egui::Shape::dashed_line(&badge_ring(centre, radius - BADGE_DASH_RING / 2.0), Stroke::new(BADGE_DASH_RING, ink), 2.0, 2.0));
    } else {
        p.circle_filled(centre, radius, badge.fill.gamma_multiply(opacity));
        p.circle_stroke(centre, radius - BADGE_RING / 2.0, Stroke::new(BADGE_RING, t.panel.gamma_multiply(opacity)));
    }
    icons::paint_ink(p, Rect::from_center_size(centre, egui::Vec2::splat(size.of(BADGE_GLYPH))), badge.glyph, ink);
}

/// A closed polygon around a circle: what a dashed badge ring is drawn as.
fn badge_ring(centre: Pos2, radius: f32) -> Vec<Pos2> {
    (0..=BADGE_RING_SIDES)
        .map(|side| {
            let angle = std::f32::consts::TAU * side as f32 / BADGE_RING_SIDES as f32;
            centre + vec2(angle.cos() * radius, angle.sin() * radius)
        })
        .collect()
}

/// Horizontal start of a row's controls for `depth`.
fn row_indent_x(left: f32, compact: bool, depth: usize, t: &Tokens) -> f32 {
    left + if compact { t.space_8 + depth as f32 * t.space_14 } else { 2.0 + depth as f32 * INDENT }
}

/// Horizontal centre of the indentation guide for ancestor `level`, directly under that ancestor's
/// fold chevron.
fn indent_guide_x(left: f32, compact: bool, level: usize, t: &Tokens) -> f32 {
    row_indent_x(left, compact, level, t) + FOLD_CENTER_OFFSET
}

/// Vertical colour tab rect sitting beside a row's own controls/icon, to the right of its fold
/// chevron slot and clear of all ancestor indentation guide lines (#27671).
fn row_color_tab_rect(rect: Rect, cy: f32, compact: bool, eye_left: bool, depth: usize, t: &Tokens) -> Option<Rect> {
    if compact {
        return None;
    }
    let start = row_indent_x(rect.left(), compact, depth, t);
    let (left, width) = if eye_left { (start + 11.0, COLOR_TAB_W_EYE_LEFT) } else { (start + 16.5, COLOR_TAB_W) };
    let right = left + width;
    let half_h = (COLOR_TAB_H / 2.0).min((rect.height() - 4.0).max(0.0) / 2.0);
    let top = (cy - half_h).max(rect.top() + 2.0);
    let bottom = (cy + half_h).min(rect.bottom() - 2.0);
    (right < rect.right() - 1.0 && bottom > top + 2.0).then(|| Rect::from_min_max(pos2(left, top), pos2(right, bottom)))
}

/// Faint vertical nesting guide lines for each ancestor level of a nested row (#27671).
fn paint_indent_guides(painter: &egui::Painter, rect: Rect, compact: bool, depth: usize, t: &Tokens) {
    if depth == 0 {
        return;
    }
    let guide_painter = painter.with_clip_rect(painter.clip_rect().intersect(rect));
    let stroke = Stroke::new(1.0, t.text_dim.gamma_multiply(INDENT_GUIDE_ALPHA));
    for level in 0..depth {
        let gx = indent_guide_x(rect.left(), compact, level, t);
        if gx >= rect.right() {
            break;
        }
        guide_painter.vline(gx, rect.y_range(), stroke);
    }
}

/// The height of a row's line: its icons at their usual size, and what they are larger by.
fn line_height(row: &Row<'_>, t: &Tokens) -> f32 {
    if row.compact { t.control_height } else { ROW_H + row.icon_scale.more(t.space_16) }
}

/// Geometry used by Browser culling and the shared row painter.
pub fn tree_row_rect(ui: &egui::Ui, row: &Row<'_>) -> Rect {
    let t = Tokens::get();
    let row_height = line_height(row, &t);
    let height = row_height + if row.compact || row.subtitle.is_empty() { 0.0 } else { t.font_small + t.space_4 };
    Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), height))
}

pub fn tree_row(ui: &mut egui::Ui, id: egui::Id, row: &Row) -> RowResp {
    tree_row_with_badges(ui, id, row, |_| None, |_, _| 0.0)
}

/// Render host-supplied badge controls in the trailing space before allocating the name.
pub(crate) fn tree_row_with_badges(
    ui: &mut egui::Ui,
    id: egui::Id,
    row: &Row,
    action_id: impl Fn(usize) -> Option<egui::Id>,
    badges: impl FnOnce(&mut egui::Ui, Rect) -> f32,
) -> RowResp {
    let handle = row.handle.unwrap_or(row.label);
    let t = Tokens::get();
    // Rows scrolled out of view only take their space: no widgets, no painting.
    let r = tree_row_rect(ui, row);
    let height = r.height();
    let row_height = line_height(row, &t);
    if !ui.is_rect_visible(r) {
        ui.allocate_space(r.size());
        return RowResp { rect: Some(r), ..Default::default() };
    }
    // A stable id per row (not the layout position), so a press and its release stay on the
    // same row while rows above open or close.
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let resp = ui.interact(r, id, Sense::click_and_drag());
    // While something is dragged (an appearance swatch, drawn under the pointer) `hovered` is
    // off; the row under the pointer still counts, so a drop lands on it.
    let dragged_over = egui::DragAndDrop::has_any_payload(ui.ctx()) && ui.input(|i| i.pointer.hover_pos()).is_some_and(|p| r.contains(p));
    let mut out = RowResp { rect: Some(r), row_id: Some(id), hovered: resp.hovered() || dragged_over, ..Default::default() };
    let cy = r.top() + row_height / 2.0;
    if row.selected {
        ui.painter().rect_filled(r, if row.compact { 0 } else { t.radius_sm.saturating_sub(1) }, solidcraft_theme::TabAccent::current(ui.ctx()).soft);
    } else if resp.hovered() || row.mark == Mark::Here {
        ui.painter().rect_filled(r, t.radius_sm.saturating_sub(1), t.hover);
    }
    // A lit item (selected, or under the pointer in the 3D view): a bar down the left of its row,
    // and a fainter, thinner one on each row leading to it, so the bars trace its branch.
    let bar = match if row.compact { Mark::None } else { row.mark } {
        Mark::None => None,
        Mark::Branch => Some((2.0, t.accent.gamma_multiply(0.4))),
        Mark::Here => Some((3.0, t.accent)),
    };
    if let Some((w, colour)) = bar {
        ui.painter().rect_filled(Rect::from_min_size(r.left_top() + vec2(0.0, t.space_2), vec2(w, r.height() - 4.0)), t.radius_sm / 4, colour);
    }
    if row.indent_guides {
        paint_indent_guides(ui.painter(), r, row.compact, row.depth, &t);
    }
    let tab_rect = row.color_tabs.then(|| row_color_tab_rect(r, cy, row.compact, row.eye_left, row.depth, &t)).flatten();
    if let Some(tab) = tab_rect {
        let colour = row.colour_bar.or(row.tab_color).unwrap_or_else(|| t.text_dim.gamma_multiply(COLOR_TAB_FALLBACK_ALPHA));
        ui.painter().rect_filled(tab, egui::CornerRadius::same(1), colour);
    }
    // A row's own colour (a component's identification colour): a bar beside the branch bars,
    // left of every control the row has, so it marks the row without crowding the fold arrow,
    // the eye, the radio, the icon or the name (#16677). When colour tabs are enabled, the tab
    // beside the item carries that colour instead.
    if tab_rect.is_none()
        && let Some(colour) = row.colour_bar
    {
        let left = r.left() + COLOUR_BAR_LEFT;
        ui.painter().rect_filled(Rect::from_min_size(pos2(left, r.top() + t.space_2), vec2(COLOUR_BAR_W, r.height() - 4.0)), t.radius_sm / 4, colour);
    }
    let mut x = row_indent_x(r.left(), row.compact, row.depth, &t);
    // Where the row's depth puts it, whatever controls it has.
    solidcraft_ui_registry::publish_handle(&format!("indent:{handle}"), pos2(x, cy));
    // Compact rows keep their size: they are the scene rows of a render, not the Browser's.
    let icons_at = if row.compact { IconScale::default() } else { row.icon_scale };
    let action_width = icons_at.of(if row.compact { t.space_16 } else { t.form_close_size });
    let action_left = (r.right() - if row.compact { t.space_8 } else { t.space_4 } - action_width * row.actions.len() as f32).max(r.left());
    for (index, action) in row.actions.iter().enumerate() {
        let rect = Rect::from_center_size(pos2(action_left + (index as f32 + 0.5) * action_width, cy), vec2(action_width, t.space_24));
        // Hover actions keep a stable hit target and disabled tooltip without boxed letters.
        let show = !action.hover_only || r.contains(ui.input(|i| i.pointer.hover_pos()).unwrap_or_default()) || row.selected;
        let response = ui
            .push_id(action.target, |ui| {
                ui.add_enabled_ui(action.reason.is_none(), |ui| {
                    if show && let Some(id) = action_id(index) {
                        super::actions::quiet_icon_button_with_id(ui, id, rect, action.icon, action.label)
                    } else if show {
                        super::quiet_icon_button_at(ui, rect, action.icon, action.label)
                    } else {
                        ui.interact(rect, ui.scope_id().with(action.target), Sense::hover())
                    }
                })
                .inner
            })
            .inner;
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, response.enabled(), action.label));
        let response = match action.reason {
            Some(reason) => response.backing_on_disabled_hover_text(format!("{}\n{reason}", action.label)),
            None => response.backing_on_hover_text(action.label),
        };
        solidcraft_ui_registry::publish_rect(action.target, rect);
        if action.reason.is_none() {
            solidcraft_ui_registry::publish_target(action.target, rect);
        }
        out.actions.push(response);
    }
    // The row is one widget: where a click lands decides what it does (the fold arrow with
    // padding, the eye, the radio, or the row itself), so a click on the arrow never also
    // selects the row or starts a drag.
    let fold_r = Rect::from_min_max(pos2(x - 4.0, r.top()), pos2(x + 15.0, r.bottom()));
    // At the row's end the eyes form one column, clear of a floating scroll bar laid over the rows.
    let eye_end = !row.compact && !row.eye_left;
    let scroll = &ui.spacing().scroll;
    let bar = if scroll.floating { (scroll.bar_width + scroll.bar_outer_margin - scroll.floating_allocated_width).max(0.0) } else { 0.0 };
    let eye_width = icons_at.of(t.space_16 + t.space_3);
    let eye_x = if row.compact {
        action_left - t.space_6
    } else if eye_end {
        action_left.min(r.right() - bar) - eye_width / 2.0
    } else {
        x + 14.0 + icons_at.of(8.0)
    };
    let eye_r = Rect::from_center_size(pos2(eye_x, cy), vec2(eye_width, r.height()));
    // After the fold arrow: the eye's slot, or a gap that keeps the arrow and the radio apart.
    let slot = if eye_end { t.space_10 } else { icons_at.of(18.0) };
    let radio_x = x + 14.0 + slot + icons_at.of(6.0);
    let radio_r = Rect::from_center_size(pos2(radio_x, cy), vec2(icons_at.of(t.space_12 + t.space_3), r.height()));
    // The button right after the name takes room from the label; it is placed once the label is laid out.
    let (name_action_gap, name_action_size) = (t.space_8, icons_at.of(t.space_16 + t.space_4));
    let name_action_width = if row.action.is_some() { name_action_gap + name_action_size } else { 0.0 };
    let at = |p: Pos2| -> u8 {
        if !row.actions.is_empty() && p.x >= action_left {
            4
        } else if row.fold.is_some() && fold_r.contains(p) {
            1
        } else if row.eye.is_some() && eye_r.contains(p) {
            2
        } else if row.radio.is_some() && radio_r.contains(p) {
            3
        } else {
            0
        }
    };
    let press_on = ui.input(|i| i.pointer.press_origin()).map_or(0, at);
    let click_on = resp.interact_pointer_pos().map_or(0, at);
    let hover_on = resp.hover_pos().map_or(0, at);
    // Fold arrow.
    if let Some(open) = row.fold {
        crate::disclosure(ui.painter(), pos2(x + FOLD_CENTER_OFFSET, cy), open, if hover_on == 1 { t.text } else { t.text_dim });
        out.fold = resp.clicked() && click_on == 1;
        out.fold_at = Some(fold_r.center());
        solidcraft_ui_registry::publish_handle(&format!("fold:{handle}"), fold_r.center());
    }
    x += if row.compact { t.space_16 } else { 14.0 };
    // Eye.
    if let Some(vis) = row.eye {
        let eye_size = icons_at.of(if row.compact { t.space_14 } else { t.space_12 + t.space_3 });
        let er = Rect::from_center_size(eye_r.center(), vec2(eye_size, eye_size));
        // Under the pointer the whole area that takes the click shows, as a rounded button.
        if hover_on == 2 {
            let area = eye_r.shrink2(vec2(0.0, 1.0));
            ui.painter().rect(area, area.width() / 2.0, t.panel, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
            solidcraft_ui_registry::publish_rect(&format!("eye_area:{handle}"), area);
        }
        // Hidden or faded rows keep main's dimming, with the rounded suppression asset.
        icons::paint_icon(ui.painter(), er, if vis { "eye" } else { "suppress" }, if vis && !row.dim { 0.85 } else { DIM_ICON_OPACITY });
        out.eye = resp.clicked() && click_on == 2;
        // A press on an eye that turns into a drag takes the opposite state, and each eye the
        // pointer then passes over takes that same state (#9680).
        if resp.drag_started() && press_on == 2 {
            ui.data_mut(|d| d.insert_temp(eye_drag_id(), !vis));
            out.eye = true;
        } else if let Some(p) = ui.input(|i| i.pointer.primary_down().then(|| i.pointer.hover_pos()).flatten())
            && at(p) == 2
            && ui.rect_contains_pointer(eye_r)
            && let Some(target) = ui.data(|d| d.get_temp::<bool>(eye_drag_id()))
        {
            out.eye |= target != vis;
            // Within a few points of the rows' top or bottom edge, the drag scrolls them.
            let clip = ui.clip_rect();
            if p.y < clip.top() + DRAG_EDGE {
                ui.scroll_to_rect(Rect::from_min_size(pos2(r.left(), clip.top() - DRAG_SCROLL), vec2(1.0, 1.0)), None);
            } else if p.y > clip.bottom() - DRAG_EDGE {
                ui.scroll_to_rect(Rect::from_min_size(pos2(r.left(), clip.bottom() + DRAG_SCROLL), vec2(1.0, 1.0)), None);
            }
            ui.ctx().request_repaint();
        }
        out.eye_rect = Some(eye_r.intersect(ui.clip_rect()));
        out.eye_at = Some(er.center());
        solidcraft_ui_registry::publish_handle(&format!("eye:{handle}"), er.center());
    }
    if !row.compact {
        x += slot;
    }
    // Activation radio (components).
    if let Some(active) = row.radio {
        let rc = pos2(x + icons_at.of(6.0), cy);
        ui.painter().circle_stroke(rc, icons_at.of(5.0), Stroke::new(1.2, if active { t.accent } else { t.text_dim }));
        if active {
            ui.painter().circle_filled(rc, icons_at.of(2.8), t.accent);
        }
        out.radio = resp.clicked() && click_on == 3;
        out.radio_at = Some(radio_r.center());
        solidcraft_ui_registry::publish_handle(&format!("radio:{handle}"), radio_r.center());
        x += icons_at.of(15.0);
    }
    if !row.icon.is_empty() && !(row.compact && row.swatch.is_some()) {
        let ir = Rect::from_min_size(pos2(x, cy - icons_at.of(8.0)), egui::Vec2::splat(icons_at.of(t.space_16)));
        // Icons are full-colour images (a tint colour only sets their opacity): a hidden or
        // faded row draws its icon faint, like its label.
        let opacity = if row.dim { DIM_ICON_OPACITY } else { 1.0 };
        match row.icon_ink {
            Some(ink) => icons::paint_ink(ui.painter(), ir, row.icon, ink.gamma_multiply(opacity)),
            None => icons::paint_icon(ui.painter(), ir, row.icon, opacity),
        }
        if let Some(badge) = row.icon_badge {
            paint_icon_badge(ui.painter(), ir, badge, opacity, icons_at);
        }
        x += icons_at.of(t.space_16) + 5.0;
    }
    if let Some(color) = row.swatch {
        if row.compact {
            x += t.space_3;
        }
        let size = if row.compact { t.space_14 } else { t.space_12 };
        let swatch = Rect::from_center_size(pos2(x + size / 2.0, cy), vec2(size, size));
        let radius = if row.compact { (size / 2.0) as u8 } else { t.radius_sm };
        ui.painter().rect_filled(swatch, radius, color);
        ui.painter().rect_stroke(swatch, radius, t.control_border_stroke(t.control_border), egui::StrokeKind::Inside);
        x += if row.compact { t.space_14 + t.space_6 } else { t.space_16 };
    }
    let col = if row.selected {
        solidcraft_theme::TabAccent::current(ui.ctx()).ink
    } else {
        row.color.unwrap_or(if row.dim { t.text_dim } else { t.text })
    };
    let label_display = row.shown.map_or_else(|| row_text(row.label, row.name), str::to_owned);
    let font = if row.selected { crate::type_face::semibold(t.font_label) } else { FontId::proportional(t.font_label) };
    // The label stops before the badges, which follow it, and the count, status and card edge
    // after them; a longer name ends in an ellipsis and its full text is in the tooltip (#22361).
    let badges_width = row.badges.len() as f32 * icons_at.of(15.0);
    let end = if (row.compact || eye_end) && row.eye.is_some() { eye_r.left() - t.space_4 } else { action_left };
    let mut right = end;
    if let Some(status) = row.status {
        right -= icons_at.of(t.space_16);
        let sr = Rect::from_center_size(pos2(right + icons_at.of(t.space_8), cy), egui::Vec2::splat(icons_at.of(t.space_14)));
        icons::paint_icon(ui.painter(), sr, status.icon(), 1.0);
        solidcraft_ui_registry::publish_handle(&format!("status:{}:{handle}", status.icon()), sr.center());
        right -= t.space_4;
    }
    // The secondary text may take what the whole name leaves free, so a short name beside a
    // longer detail ("Mount   Base:1 – Arm:1") shows both; it never takes less than its share.
    let name_width = if row.secondary.is_empty() { 0.0 } else { ui.painter().layout_no_wrap(label_display.clone(), font.clone(), col).size().x };
    for (i, text) in [row.count, row.secondary, if row.compact { row.subtitle } else { "" }].into_iter().enumerate() {
        if text.is_empty() {
            continue;
        }
        let share = (right - x).max(0.0) * if row.compact { 0.65 } else { 0.45 };
        let free = right - x - name_width - badges_width - name_action_width - t.space_8;
        let max_width = if i == 1 { share.max(free) } else { share };
        let mut job = egui::text::LayoutJob::simple(text.to_string(), FontId::proportional(t.font_small), t.text_dim, max_width);
        job.wrap.max_rows = 1;
        job.wrap.overflow_character = Some('\u{2026}');
        let galley = ui.painter().layout_job(job);
        right -= galley.size().x;
        ui.painter().with_clip_rect(ui.clip_rect().intersect(r)).galley(pos2(right, cy - galley.size().y / 2.0), galley, t.text_dim);
        right -= t.space_6;
    }
    if row.modified {
        right -= t.space_8;
        ui.painter().circle_filled(pos2(right, cy), t.space_2, t.accent);
    }
    if !row.compact && !row.subtitle.is_empty() {
        let mut job = egui::text::LayoutJob::simple(row.subtitle.to_string(), FontId::proportional(t.font_small), t.text_dim, (right - x).max(0.0));
        job.wrap.max_rows = 1;
        job.wrap.overflow_character = Some('\u{2026}');
        let galley = ui.painter().layout_job(job);
        ui.painter().with_clip_rect(ui.clip_rect().intersect(r)).galley(pos2(x, r.top() + row_height), galley, t.text_dim);
    }
    let available = Rect::from_min_max(pos2(x.min(right), r.top()), pos2(right, r.bottom()));
    right -= badges(ui, available).clamp(0.0, available.width());
    let room = (right - badges_width - name_action_width - x).max(0.0);
    out.label_rect = Some(Rect::from_min_max(pos2(x, r.top() + 1.0), pos2(x + room, cy + row_height / 2.0 - 1.0)));
    let emphasis = row.emphasis.clone().filter(|span| label_display == row.label && label_display.get(span.clone()).is_some());
    let mut job = match emphasis {
        Some(span) => {
            let plain = egui::TextFormat::simple(font.clone(), col);
            let strong = egui::TextFormat::simple(crate::type_face::semibold(t.font_label), col);
            let mut job = egui::text::LayoutJob::default();
            job.append(label_display.get(..span.start).unwrap_or_default(), 0.0, plain.clone());
            job.append(label_display.get(span.clone()).unwrap_or_default(), 0.0, strong);
            job.append(label_display.get(span.end..).unwrap_or_default(), 0.0, plain);
            job.wrap.max_width = room;
            job
        }
        None => egui::text::LayoutJob::simple(label_display.to_string(), font.clone(), col, room),
    };
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('\u{2026}');
    let mut galley = ui.painter().layout_job(job);
    let elided = galley.elided;
    // The last glyph of a shortened row is the ellipsis. If only the extra detail was
    // shortened, the whole name is still visible and we can keep the original layout.
    if elided
        && let Some((name, end)) = row.keep_name_end
        && label_display == row.label
        && row.emphasis.is_none()
        && !name.contains('\n')
        && galley.rows.first().is_some_and(|line| line.glyphs.len() <= name.chars().count())
    {
        let remaining = room - ui.painter().layout_no_wrap(end.to_owned(), font.clone(), col).size().x;
        let short = if let Some(prefix) = name.strip_suffix(end)
            && remaining >= ui.fonts_mut(|fonts| fonts.glyph_width(&font, '…'))
        {
            let mut head = egui::text::LayoutJob::simple(prefix.to_owned(), font.clone(), col, remaining);
            head.wrap.max_rows = 1;
            head.wrap.break_anywhere = true;
            let prefix = ui.painter().layout_job(head).rows.first().map(|r| r.text()).unwrap_or_default();
            format!("{prefix}{end}")
        } else {
            crate::text::ellipsize_middle(ui, name, font.clone(), room)
        };
        galley = ui.painter().layout_no_wrap(short, font, col);
    }
    let lw = galley.size().x;
    solidcraft_ui_registry::publish_rect(&format!("row_label:{handle}"), Rect::from_min_size(pos2(x, cy - galley.size().y / 2.0), galley.size()));
    ui.painter().with_clip_rect(ui.painter().clip_rect().intersect(r)).galley(pos2(x, cy - galley.size().y / 2.0), galley, col);
    if row.cut {
        let inside = r.shrink2(vec2(t.space_2, t.space_2));
        let corners = [inside.left_top(), inside.right_top(), inside.right_bottom(), inside.left_bottom(), inside.left_top()];
        ui.painter().add(egui::Shape::dashed_line(&corners, Stroke::new(1.2, t.text_dim), 4.0, 3.0));
    }
    out.label_left = Some(x);
    let mut bx = (x + lw + 6.0 + name_action_width).min(if eye_end && row.eye.is_some() { end } else { r.right() } - icons_at.of(15.0) - 1.0);
    for b in row.badges {
        let br = Rect::from_center_size(pos2(bx + icons_at.of(6.0), cy), egui::Vec2::splat(icons_at.of(t.space_12)));
        badge(ui.painter(), br, b, t.text_dim);
        solidcraft_ui_registry::publish_rect(&format!("row_badge:{b}:{handle}"), br);
        bx += icons_at.of(15.0);
    }
    // The name's action button sits right after the label; a press on it is not a press on the row.
    // The gap before it belongs to the row: a click that lands just past the end of the name, or
    // a press on the name that slips a few points before its release, selects the row instead of
    // opening the feature's sketch (#10079). The gap is wider than egui's click slop (6 points).
    let action_r = Rect::from_min_size(pos2(x + lw + name_action_gap, r.top()), vec2(name_action_size, r.height()));
    let over_action = |p: Option<Pos2>| row.action.is_some() && p.is_some_and(|p| action_r.contains(p));
    let action_hover = over_action(resp.hover_pos());
    let action_click = over_action(resp.interact_pointer_pos());
    if let Some((icon, _)) = row.action {
        if action_hover {
            ui.painter().rect_filled(action_r.shrink2(vec2(1.0, t.space_3)), t.radius_sm.saturating_sub(1), t.hover);
        }
        let ir = Rect::from_center_size(action_r.center(), egui::Vec2::splat(icons_at.of(t.space_14)));
        icons::paint_icon(ui.painter(), ir, icon, if action_hover { 1.0 } else { 0.6 });
        out.action = resp.clicked() && action_click;
        solidcraft_ui_registry::publish_handle(&format!("action:{handle}"), action_r.center());
    }
    solidcraft_ui_registry::publish_handle(&format!("row:{handle}"), r.center());
    let tip = match hover_on {
        0 if action_hover => row.action.map(|(_, tip)| solidcraft_ui_text::tr_label(tip)),
        1 => Some(if row.fold == Some(true) { solidcraft_ui_text::tr_by_id("ui.collapse") } else { solidcraft_ui_text::tr_by_id("ui.expand") }),
        2 => Some(if row.eye == Some(true) { solidcraft_ui_text::tr_by_id("ui.hide") } else { solidcraft_ui_text::tr_by_id("ui.show") }),
        3 if !row.radio_hint.is_empty() => Some(row.radio_hint),
        3 => Some(if row.radio == Some(true) {
            solidcraft_ui_text::tr_by_id("ui.active_component")
        } else {
            solidcraft_ui_text::tr_by_id("ui.activate")
        }),
        _ => None,
    };
    let state = row.kind_tip.map(solidcraft_ui_text::tr_by_id).or(row.tip);
    let with_note = |text: Option<&str>| row.eye_note.map(|note| text.map_or_else(|| note.to_string(), |text| format!("{text}\n{note}")));
    let (eye_tip, state_tip) = (with_note(tip.filter(|_| hover_on == 2)), with_note(state));
    let tip = if hover_on == 2 { eye_tip.as_deref().or(tip) } else { tip };
    let state = state_tip.as_deref().or(state);
    let resp = match (tip, state) {
        // The eye at the row's end shows its tip there, not under the name.
        (Some(t), _) if hover_on == 2 && eye_end => {
            let mut at_eye = resp.clone();
            (at_eye.rect, at_eye.interact_rect) = (eye_r, eye_r);
            at_eye.backing_on_hover_text(t);
            resp
        }
        (Some(t), _) => resp.backing_on_hover_text(t),
        // It names the feature itself, so a name cut short is said there.
        (None, _) if let Some(status) = row.status_tip => match row.eye_note {
            Some(note) => {
                let mut status = status.clone();
                if !status.tail.is_empty() {
                    status.tail.push('\n');
                }
                status.tail.push_str(note);
                resp.backing_on_hover_status(&status)
            }
            None => resp.backing_on_hover_status(status),
        },
        (None, Some(state)) if elided => resp.backing_on_hover_text(format!("{label_display}\n{state}")),
        (None, Some(state)) => resp.backing_on_hover_text(state),
        (None, None) if !row.secondary.is_empty() || !row.count.is_empty() => {
            let mut tip = label_display.to_string();
            for part in [row.secondary, row.count] {
                if !part.is_empty() {
                    tip.push('\n');
                    tip.push_str(part);
                }
            }
            resp.backing_on_hover_text(tip)
        }
        (None, None) if elided => resp.backing_on_hover_text(label_display.to_string()),
        (None, None) => resp,
    };
    out.on_control = press_on != 0 || over_action(ui.input(|i| i.pointer.press_origin()));
    out.clicked = resp.clicked() && click_on == 0 && !action_click;
    out.double = resp.double_clicked() && click_on == 0 && !action_click;
    out.resp = Some(resp.clone());
    if resp.secondary_clicked() {
        out.secondary = resp.interact_pointer_pos().or(Some(r.left_bottom()));
    }
    out
}

/// Tree-card title band with compact lens controls and a quiet search action.
pub fn tree_header(ui: &mut egui::Ui, title: &str, lens: &mut usize, labels: &[&str], search_label: &str) -> bool {
    let t = Tokens::get();
    let (band, _) = ui.allocate_exact_size(vec2(ui.available_width(), t.form_header_height), Sense::hover());
    let search = Rect::from_center_size(pos2(band.right() - t.space_8 - t.space_12, band.center().y), vec2(t.space_24, t.space_24));
    let response = super::quiet_icon_button_at(ui, search, "zoom", search_label);
    solidcraft_ui_registry::publish_target("render:tree:search", search);
    let lens_width = labels
        .iter()
        .map(|label| ui.painter().layout_no_wrap((*label).into(), crate::type_face::semibold(t.font_small), t.text).size().x + t.space_16 + t.space_4)
        .sum::<f32>();
    let lens_rect = Rect::from_min_max(
        pos2((search.left() - t.space_8 - lens_width).max(band.left() + t.space_24 * 2.0), band.center().y - (t.control_height - t.space_4) / 2.0),
        pos2(search.left() - t.space_8, band.bottom()),
    );
    // The header band already owns this space. A scoped layout would advance the
    // parent's cursor to the shorter lens control and pull the first row into the header.
    let mut lens_ui = ui.new_child(egui::UiBuilder::new().max_rect(lens_rect).id_salt("tree_header_lens"));
    super::segmented(
        &mut lens_ui,
        lens,
        labels,
        super::Segments {
            small: true,
            compact: true,
            workspace_accent: true,
            proportional: true,
            targets: &["render:tree:by-object", "render:tree:by-look"],
            ..Default::default()
        },
    );
    let title_rect =
        Rect::from_min_max(band.min + vec2(t.space_12, 0.0), pos2((lens_rect.left() - t.space_8).max(band.left() + t.space_12), band.bottom()));
    super::text::paint_text(ui, title_rect, title, crate::type_face::semibold(t.font_heading), t.text, false);
    t.secondary_hline(ui.painter(), band.x_range(), band.bottom(), t.dialog_rule);
    response.clicked()
}
