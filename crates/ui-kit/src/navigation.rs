//! Navigation chrome and measurements shared by the viewport and Preferences editor.
use crate::icons;
use egui::{Rect, Response, Sense, Ui, pos2, vec2};
use serde::{Deserialize, Serialize};
use solidcraft_theme::Tokens;

pub const NAV_BORDER: f32 = 1.0;
pub const NAV_PADDING: f32 = 3.0;
pub const NAV_GAP: f32 = 2.0;
pub const NAV_BOTTOM: f32 = 7.0;
pub const NAV_EDGE: f32 = 12.0;
pub const NAV_SEPARATOR: f32 = 9.0;
pub const NAV_SEPARATOR_HEIGHT: f32 = 18.0;
pub const NAV_MENU_LEFT: f32 = 7.0;
pub const NAV_MENU_RIGHT: f32 = 6.0;
pub const NAV_MENU_GAP: f32 = 5.0;
pub const NAV_CHEVRON: f32 = 12.0;
pub const NAV_TEXT: f32 = 12.5;
pub const NAV_LABEL_GAP: f32 = 6.0;
pub const NAV_LABEL_PADDING: f32 = 7.0;
pub const NAV_POPUP_WIDTH: f32 = 244.0;
pub const NAV_CONTEXT_WIDTH: f32 = 232.0;
pub const NAV_MORE_WIDTH: f32 = 200.0;
pub const NAV_POPUP_GAP: f32 = 6.0;
pub const NAV_POPUP_PADDING: i8 = 5;
pub const NAV_MENU_ROW: f32 = 30.0;
pub const NAV_MENU_RADIUS: u8 = 6;
pub const NAV_MENU_HEADING: f32 = 22.0;
pub const NAV_HEADING_TEXT: f32 = 11.0;
pub const NAV_HEADING_TRACKING: f32 = 0.07;
pub const NAV_MENU_ICON: f32 = 17.0;
pub const NAV_MENU_INSET: f32 = 8.0;
pub const NAV_ROW_GAP: f32 = 9.0;
pub const NAV_FOCUS_WIDTH: f32 = 2.0;
pub const NAV_FOCUS_OFFSET: f32 = 1.0;
pub const NAV_IDLE_OPACITY: f32 = 0.45;
pub const NAV_HIDDEN_OPACITY: f32 = 0.4;
pub const NAV_FADE_SECONDS: f32 = 0.12;
pub const NAV_TOOLTIP_DELAY: f64 = 0.8;
pub const NAV_TOOLTIP_KEY_LINE_HEIGHT: f32 = 15.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationKind {
    Action,
    Tool,
    Toggle,
    Menu,
    Separator,
}

/// The edge of the 3D view the bar sits on (#8183): the bottom, or the top, under the ribbon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavigationEdge {
    #[default]
    Bottom,
    Top,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavigationSize {
    Compact,
    #[default]
    Regular,
}

impl NavigationSize {
    // Logical points: egui's UI zoom applies the preference's scale to these dimensions.
    pub fn points(self) -> f32 {
        NavigationMetrics::for_size(self).button
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NavigationIdle {
    Always,
    #[default]
    Fade,
    Hide,
}

#[derive(Clone, Copy, Debug)]
pub struct NavigationMetrics {
    pub button: f32,
    pub icon: f32,
    pub radius: u8,
    pub button_radius: u8,
}
impl NavigationMetrics {
    pub fn for_size(size: NavigationSize) -> Self {
        match size {
            NavigationSize::Regular => Self { button: 32.0, icon: 18.0, radius: 10, button_radius: 7 },
            NavigationSize::Compact => Self { button: 26.0, icon: 16.0, radius: 9, button_radius: 6 },
        }
    }
    pub fn height(self) -> f32 {
        self.button + 2.0 * (NAV_BORDER + NAV_PADDING)
    }
}

pub struct NavigationButton<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub icon: &'a str,
    pub selected: bool,
    pub kind: NavigationKind,
    pub labels: bool,
    pub menu: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationFill {
    None,
    Hover,
    Press,
    Active,
    /// An active slot whose state must stand out ([`crate::navigation_bar::Catalogue::strong`]):
    /// the primary action's fill.
    Strong,
}

/// Actions never latch, and keyboard focus has its own outline rather than a fill.
pub fn navigation_visual(kind: NavigationKind, active: bool, hovered: bool, pressed: bool, keyboard_focus: bool) -> (NavigationFill, bool) {
    let fill = if pressed || (active && kind == NavigationKind::Menu) {
        NavigationFill::Press
    } else if active && matches!(kind, NavigationKind::Tool | NavigationKind::Toggle) {
        NavigationFill::Active
    } else if hovered {
        NavigationFill::Hover
    } else {
        NavigationFill::None
    };
    (fill, keyboard_focus)
}

pub fn navigation_fill(t: &Tokens, fill: NavigationFill) -> Option<egui::Color32> {
    match fill {
        NavigationFill::None => None,
        NavigationFill::Hover => Some(t.nav_hover),
        NavigationFill::Press => Some(t.nav_press),
        NavigationFill::Active => Some(t.selected_bg),
        NavigationFill::Strong => Some(t.form_primary_fill),
    }
}

/// The label and icon colour of a slot. An active slot keeps the accent ink on its selected fill
/// where that reads; a theme whose selected fill is as dark as its accent (SolidCraft 95's navy)
/// gets the theme's selected-text ink instead, so an active toggle never turns into a blank block.
pub fn navigation_ink(t: &Tokens, fill: NavigationFill) -> egui::Color32 {
    if fill == NavigationFill::Strong {
        return t.on_accent;
    }
    if fill != NavigationFill::Active {
        return t.form_ink;
    }
    if solidcraft_theme::contrast_ratio(t.form_primary, t.selected_bg) >= NAV_ACTIVE_MIN_CONTRAST { t.form_primary } else { t.selected_ink }
}

/// WCAG small-text contrast for an active slot's label on its selected fill.
pub const NAV_ACTIVE_MIN_CONTRAST: f64 = 4.5;

/// WCAG contrast for an idle bar's icons on the bar, faded as they are over what lies behind it.
pub const NAV_IDLE_MIN_CONTRAST: f64 = 3.0;

/// What lies behind a navigation bar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavigationBackdrop {
    /// The theme's view background.
    #[default]
    View,
    /// A picture, of any brightness.
    Picture,
}

pub fn navigation_opacity(t: &Tokens, idle: NavigationIdle, backdrop: NavigationBackdrop, active: bool) -> f32 {
    match idle {
        _ if active => 1.0,
        NavigationIdle::Always => 1.0,
        NavigationIdle::Fade => navigation_idle_opacity(t, backdrop),
        NavigationIdle::Hide => 0.0,
    }
}

/// The strength an idle bar fades to: [`NAV_IDLE_OPACITY`], or as much more as its icons need to
/// read at [`NAV_IDLE_MIN_CONTRAST`].
fn navigation_idle_opacity(t: &Tokens, backdrop: NavigationBackdrop) -> f32 {
    let behind = match backdrop {
        NavigationBackdrop::View => [t.viewport_top, t.viewport_middle.unwrap_or(t.viewport_top), t.viewport_bottom],
        NavigationBackdrop::Picture => [egui::Color32::BLACK, egui::Color32::GRAY, egui::Color32::WHITE],
    };
    let reads = |opacity: f32| behind.iter().all(|b| navigation_idle_contrast(t, opacity, *b) >= NAV_IDLE_MIN_CONTRAST);
    let start = (NAV_IDLE_OPACITY * 100.0).round() as u8;
    (start..100).map(|percent| f32::from(percent) / 100.0).find(|opacity| reads(*opacity)).unwrap_or(1.0)
}

/// How a slot's icon contrasts with the bar when the whole bar is painted at `opacity` over
/// `behind`: the bar's fill shows what is behind it, and the icon the bar.
pub fn navigation_idle_contrast(t: &Tokens, opacity: f32, behind: egui::Color32) -> f64 {
    let bar = solidcraft_theme::composite(navigation_surface_fill(t).gamma_multiply(opacity), behind.to_opaque());
    let icon = solidcraft_theme::composite(navigation_ink(t, NavigationFill::None).gamma_multiply(opacity), bar);
    solidcraft_theme::contrast_ratio(icon, bar)
}

fn navigation_surface_fill(t: &Tokens) -> egui::Color32 {
    t.dialog_body.gamma_multiply(0.97)
}

pub fn navigation_button(ui: &mut Ui, rect: Rect, button: NavigationButton<'_>) -> Response {
    navigation_button_editable(ui, rect, button, false)
}

pub fn navigation_button_editable(ui: &mut Ui, rect: Rect, button: NavigationButton<'_>, editing: bool) -> Response {
    let t = Tokens::get();
    let metrics = NavigationMetrics::for_size(if rect.height() < NavigationMetrics::for_size(NavigationSize::Regular).button {
        NavigationSize::Compact
    } else {
        NavigationSize::Regular
    });
    let response = ui.interact(rect, ui.make_persistent_id(("nav_slot", button.id)), if editing { Sense::click_and_drag() } else { Sense::click() });
    let pressed = response.is_pointer_button_down_on();
    if pressed || response.clicked_by(egui::PointerButton::Primary) {
        response.surrender_focus();
    }
    let other_drag = ui.ctx().dragged_id().is_some_and(|id| id != response.id) || ui.ctx().drag_stopped_id().is_some_and(|id| id != response.id);
    let hovered = response.hovered() && !other_drag;
    let (mut fill, focus) = navigation_visual(button.kind, button.selected, hovered, pressed, response.has_focus());
    if fill == NavigationFill::Active && !editing && crate::navigation_bar::strong(button.id) {
        fill = NavigationFill::Strong;
    }
    if let Some(fill) = navigation_fill(&t, fill) {
        ui.painter().rect_filled(rect, metrics.button_radius, fill);
    }
    if focus {
        ui.painter().rect_stroke(
            rect.expand(NAV_FOCUS_OFFSET + NAV_FOCUS_WIDTH),
            metrics.button_radius.saturating_add((NAV_FOCUS_OFFSET + NAV_FOCUS_WIDTH) as u8),
            egui::Stroke::new(NAV_FOCUS_WIDTH, t.form_primary),
            egui::StrokeKind::Inside,
        );
    }
    let ink = navigation_ink(&t, fill);
    let text = button.labels.then(|| ui.painter().layout_no_wrap(button.label.to_owned(), crate::type_face::medium(NAV_TEXT), ink));
    let mut x = if button.menu {
        rect.left() + NAV_MENU_LEFT + if editing { NAV_BORDER } else { 0.0 }
    } else {
        rect.center().x - (metrics.icon + text.as_ref().map_or(0.0, |g| NAV_LABEL_GAP + g.size().x)) / 2.0
    };
    icons::paint_ink(
        ui.painter(),
        Rect::from_center_size(pos2(x + metrics.icon / 2.0, rect.center().y), vec2(metrics.icon, metrics.icon)),
        button.icon,
        ink,
    );
    x += metrics.icon;
    if let Some(text) = text {
        x += if button.menu { NAV_MENU_GAP } else { NAV_LABEL_GAP };
        ui.painter().galley(pos2(x, rect.center().y - text.size().y / 2.0), text, ink);
    }
    if button.menu {
        let chevron = Rect::from_center_size(
            pos2(rect.right() - NAV_MENU_RIGHT - if editing { NAV_BORDER } else { 0.0 } - NAV_CHEVRON / 2.0, rect.center().y),
            vec2(NAV_CHEVRON, NAV_CHEVRON),
        );
        icons::paint_ink_flipped(ui.painter(), chevron, "chevron", t.form_dim);
    }
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), button.selected, button.label));
    response
}

pub fn navigation_separator(ui: &Ui, rect: Rect) {
    let t = Tokens::get();
    ui.painter().vline(
        rect.center().x,
        rect.center().y - NAV_SEPARATOR_HEIGHT / 2.0..=rect.center().y + NAV_SEPARATOR_HEIGHT / 2.0,
        egui::Stroke::new(NAV_BORDER, t.control_border),
    );
}

pub fn navigation_edit_outline(ui: &Ui, rect: Rect, hidden: bool, selected: bool) {
    let t = Tokens::get();
    let metrics = NavigationMetrics::for_size(if rect.height() < NavigationMetrics::for_size(NavigationSize::Regular).button {
        NavigationSize::Compact
    } else {
        NavigationSize::Regular
    });
    let mut painter = ui.painter().clone();
    if hidden {
        painter.multiply_opacity(NAV_HIDDEN_OPACITY);
        let mut points = Vec::new();
        egui::epaint::tessellator::path::rounded_rectangle(
            &mut points,
            egui::epaint::RoundedRect::new(
                rect.shrink(NAV_BORDER / 2.0),
                egui::epaint::CornerRadiusF32::same(f32::from(metrics.button_radius) - NAV_BORDER / 2.0),
            ),
        );
        if let Some(first) = points.first().copied() {
            points.push(first);
        }
        painter.extend(egui::Shape::dashed_line(&points, egui::Stroke::new(NAV_BORDER, t.control_border), t.space_4, t.space_3));
    }
    if selected {
        painter.rect_stroke(
            rect.expand(NAV_FOCUS_WIDTH),
            metrics.button_radius.saturating_add(NAV_FOCUS_WIDTH as u8),
            egui::Stroke::new(NAV_FOCUS_WIDTH, t.form_primary),
            egui::StrokeKind::Inside,
        );
    }
}

pub fn navigation_surface(ui: &Ui, rect: Rect, size: NavigationSize, editing: bool) {
    let t = Tokens::get();
    let frame = super::Container::new(ui.ctx(), super::Surface::Navigation)
        .frame(ui.ctx(), t.dialog_body, crate::frame::Side::Left)
        .fill(if editing { t.dialog_body } else { navigation_surface_fill(&t) })
        .stroke(egui::Stroke::new(NAV_BORDER, t.dialog_border))
        .corner_radius(NavigationMetrics::for_size(size).radius);
    super::Container::paint_frame(ui.painter(), frame, rect.shrink(NAV_BORDER));
}
