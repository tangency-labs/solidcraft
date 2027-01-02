//! Panel elements for dense cards; see `docs/ui-kit.md` for tokens and usage.
use super::{actions::icon_button_at, metrics::*, text::paint_text};
use crate::BackingTooltipExt as _;
use egui::{Ui, vec2};
use solidcraft_theme::Tokens;

const WINDOW_PAGES_NARROW_WIDTH: f32 = 150.0;
const WINDOW_PAGES_NARROW_AT: f32 = 700.0;

/// `v` kept within `lo..=hi`, or `lo` when that range is empty: `f32::clamp` panics on
/// `lo > hi`, which a rect squeezed to nothing between cards gives.
pub fn within(v: f32, lo: f32, hi: f32) -> f32 {
    if lo <= hi { v.clamp(lo, hi) } else { lo }
}

/// Shared active-tab hover tint for the browser and collapsible panel chrome.
pub fn panel_header_hover(painter: &egui::Painter, rect: egui::Rect) {
    let t = Tokens::get();
    painter.rect_filled(rect, t.radius_lg.saturating_sub(t.space_4 as u8), solidcraft_theme::TabAccent::current(painter.ctx()).soft);
}

/// Feature title/icon/close band. Tokens: `form_header_height, form_icon_size, form_close_size, form_inset, font_label, text, dialog_rule, space_8/10; icon_button_at tokens`.
pub fn header(ui: &mut Ui, icon: &str, title: &str, on_close: impl FnOnce()) {
    header_impl(ui, (icon, None), title, None, true, on_close);
}

/// Optional fold action for managers which historically hide their inputs without losing edits.
/// Tokens: header tokens and space_4; retains the dialog:collapse scenario handle.
pub fn collapsible_header(ui: &mut Ui, icon: &str, title: &str, collapsed: &mut bool, on_close: impl FnOnce()) {
    header_impl(ui, (icon, None), title, Some(collapsed), true, on_close);
}

#[inline]
fn header_impl(
    ui: &mut Ui,
    icon: (&str, Option<egui::Color32>),
    title: &str,
    collapsed: Option<&mut bool>,
    closeable: bool,
    on_close: impl FnOnce(),
) {
    if header_actions(ui, icon, title, collapsed, closeable, None, true) {
        on_close();
    }
}

#[inline(never)]
fn header_actions(
    ui: &mut Ui,
    icon: (&str, Option<egui::Color32>),
    title: &str,
    collapsed: Option<&mut bool>,
    closeable: bool,
    actions: Option<(f32, &mut dyn FnMut(&mut Ui))>,
    rule: bool,
) -> bool {
    let t = Tokens::get();
    let (rect, _) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), header_height()), egui::Sense::hover());
    // Shared card chrome: 12 pt left inset, 19 pt icon, 8 pt gap and 26 pt close target.
    let icon_rect = egui::Rect::from_center_size(
        egui::pos2(rect.left() + t.space_12 + t.form_icon_size / 2.0, rect.center().y),
        vec2(t.form_icon_size, t.form_icon_size),
    );
    if icon.0.is_empty() {
        ui.painter().circle_filled(icon_rect.center(), t.space_3, solidcraft_theme::TabAccent::current(ui.ctx()).ink);
    } else if let Some(ink) = icon.1 {
        crate::icons::paint_ink(ui.painter(), icon_rect, icon.0, ink);
    } else {
        crate::icons::paint_icon(ui.painter(), icon_rect, icon.0, 1.0);
    }
    let close_rect = egui::Rect::from_center_size(
        egui::pos2((rect.right() - t.space_8 - t.form_close_size / 2.0).max(rect.left()), rect.center().y),
        vec2(t.form_close_size, t.form_close_size),
    );
    let closed = if closeable {
        let close = icon_button_at(ui, close_rect, "close", "ui.close");
        solidcraft_ui_registry::publish_handle("dialog:close", close.rect.center());
        close.clicked()
    } else {
        false
    };
    // The fold sits just left of the close button (at the bar's right end without one); the
    // accessory starts left of the fold, so a page window can offer both (Preferences search).
    let mut right = if closeable { close_rect.left() } else { rect.right() - t.space_8 };
    if let Some(collapsed) = collapsed {
        let fold = egui::Rect::from_min_size(egui::pos2(right - t.form_close_size - t.space_4, close_rect.top()), close_rect.size());
        let response =
            super::disclosure_button_at(ui, fold, !*collapsed, solidcraft_ui_text::tr_label(if *collapsed { "Expand" } else { "Collapse" }));
        solidcraft_ui_registry::publish_handle("dialog:collapse", response.rect.center());
        if response.clicked() {
            *collapsed = !*collapsed;
        }
        right = fold.left();
    }
    let right = if let Some((width, actions)) = actions {
        let end = if closeable { right - t.space_8 } else { right };
        let width = if closeable { width.min((end - icon_rect.right() - t.space_24 * 4.0).max(0.0)) } else { width };
        let action_rect = egui::Rect::from_center_size(
            egui::pos2(end - width / 2.0, rect.center().y),
            vec2(width, if closeable { t.form_close_size } else { t.control_height }),
        );
        let builder = egui::UiBuilder::new().max_rect(action_rect);
        let builder = if closeable { builder.layout(egui::Layout::left_to_right(egui::Align::Center)) } else { builder };
        let mut action_ui = ui.new_child(builder);
        if closeable {
            action_ui.set_clip_rect(ui.clip_rect().intersect(action_rect));
        }
        actions(&mut action_ui);
        solidcraft_ui_registry::publish_rect("dialog:header:accessory", action_rect);
        action_rect.left() - t.space_8
    } else {
        right
    };
    let left = (icon_rect.right() + t.space_8).min(right);
    let title_rect = egui::Rect::from_min_max(egui::pos2(left, rect.top()), egui::pos2(right.max(left), rect.bottom()));
    paint_text(ui, title_rect, title, crate::type_face::semibold(if icon.0.is_empty() { t.font_label } else { t.font_heading }), t.form_ink, false);
    let title_response = ui.interact(title_rect, ui.make_persistent_id("title_text"), egui::Sense::hover());
    title_response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), title));
    solidcraft_ui_registry::publish_rect("dialog:header", rect);
    // The rule separates the band from what follows it. The folded window's bar has nothing
    // under it — the bar is the whole card — and a straight rule spanning the band would poke
    // past the card's rounded corners at both ends.
    if rule {
        t.secondary_hline(ui.painter(), rect.x_range(), rect.bottom(), t.dialog_rule);
    }
    closed
}

/// Where a feature panel's OK, Cancel and Apply sit (Preferences › Interface › Dialog buttons,
/// #6708). The app publishes the preference each frame, so every `Panel::feature` follows it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DialogButtons {
    /// In a footer row under the inputs (how it always was). Also what a value this version
    /// doesn't know reads as (`prefs::lenient`).
    #[default]
    Bottom,
    /// In the header row, right of the title, where they stay while sections open and close.
    Top,
}

impl DialogButtons {
    pub fn publish(self, ctx: &egui::Context) {
        ctx.data_mut(|data| data.insert_temp(egui::Id::unique("sc_dialog_buttons"), self));
    }

    pub fn current(ctx: &egui::Context) -> Self {
        ctx.data(|data| data.get_temp(egui::Id::unique("sc_dialog_buttons"))).unwrap_or_default()
    }
}

/// A dialog card's own-window button (#12266): its icon, its label's message id, and where a press
/// is reported. The host decides what the press does (move the card into a window, or dock it).
#[derive(Clone, Copy)]
pub struct WindowToggle<'a> {
    pub icon: &'a str,
    pub label: &'a str,
    pub pressed: &'a std::cell::Cell<bool>,
}

/// The own-window button inside `rect`, under the `dialog:window` handle.
fn window_button(ui: &mut Ui, rect: egui::Rect, toggle: WindowToggle<'_>) {
    let response = icon_button_at(ui, rect, toggle.icon, toggle.label);
    solidcraft_ui_registry::publish_handle("dialog:window", response.rect.center());
    if response.clicked() {
        toggle.pressed.set(true);
    }
}

/// The header row of a feature panel whose actions sit at the top. It is laid out before the
/// body, and its icon, title and buttons are drawn after it, once the compute status and whether
/// OK is enabled are known. Same tokens as `header`, plus `HeaderActions`'.
pub struct TopHeader<'a> {
    icon: egui::Rect,
    title: egui::Rect,
    actions: super::HeaderActions<'a>,
}

impl<'a> TopHeader<'a> {
    pub fn new(
        ui: &mut Ui,
        ok: &'a str,
        apply: Option<&'a str>,
        cancel: &'a str,
        collapsed: Option<&mut bool>,
        window: Option<WindowToggle<'_>>,
        close: &mut bool,
    ) -> Self {
        let t = Tokens::get();
        let (band, _) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), header_height()), egui::Sense::hover());
        let icon = egui::Rect::from_center_size(
            egui::pos2(band.left() + t.space_12 + t.form_icon_size / 2.0, band.center().y),
            vec2(t.form_icon_size, t.form_icon_size),
        );
        // The buttons end where the fields below do.
        let end = (band.right() - t.space_12).max(band.left());
        let actions = super::HeaderActions::new(ui, band, end, ok, apply, cancel);
        let buttons = actions.left(end);
        // Nothing placed yet beside the buttons: the next control keeps clear of them.
        let beside_buttons = |right: f32| buttons < end && right >= buttons;
        // An icon target to the left of what is already placed, `space_4` clear of the buttons.
        let target = |right: f32| {
            let right = if beside_buttons(right) { right - t.space_4 } else { right };
            egui::Rect::from_center_size(
                egui::pos2((right - t.form_close_size / 2.0).max(band.left()), band.center().y),
                vec2(t.form_close_size, t.form_close_size),
            )
        };
        let mut right = buttons;
        // The header's close does what Cancel does in every panel, so with Cancel up here it is
        // left out: one control for one action, and its width goes to the title. Its handle
        // moves to Cancel, so automation that closes a panel keeps working.
        if let Some(cancel_rect) = actions.rect(super::Action::Cancel) {
            solidcraft_ui_registry::publish_handle("dialog:close", cancel_rect.center());
        } else {
            let close_rect = target(right);
            let response = icon_button_at(ui, close_rect, "close", "ui.close");
            solidcraft_ui_registry::publish_handle("dialog:close", response.rect.center());
            if response.clicked() {
                *close = true;
            }
            right = close_rect.left();
        }
        if let Some(collapsed) = collapsed {
            let fold = target(right);
            let response =
                super::disclosure_button_at(ui, fold, !*collapsed, solidcraft_ui_text::tr_label(if *collapsed { "Expand" } else { "Collapse" }));
            solidcraft_ui_registry::publish_handle("dialog:collapse", response.rect.center());
            if response.clicked() {
                *collapsed = !*collapsed;
            }
            right = fold.left();
        }
        if let Some(toggle) = window {
            let target = target(right);
            window_button(ui, target, toggle);
            right = target.left();
        }
        // Text next to a text button keeps a gap; an icon target carries its own padding.
        if beside_buttons(right) {
            right = (right - t.space_6).max(band.left());
        }
        let left = (icon.right() + t.space_8).min(right);
        let title = egui::Rect::from_min_max(egui::pos2(left, band.top()), egui::pos2(right.max(left), band.bottom()));
        // Dragging the panel by its title must not start on a button.
        solidcraft_ui_registry::publish_handle("dialog:title", title.center());
        solidcraft_ui_registry::publish_rect("dialog:header", band);
        t.secondary_hline(ui.painter(), band.x_range(), band.bottom(), t.dialog_rule);
        Self { icon, title, actions }
    }

    /// The icon (the compute spinner while busy), the title (the compute status while there is
    /// one: the footer that showed it is gone) and the buttons. Returns the action asked for.
    pub fn finish(&self, ui: &mut Ui, icon: &str, title: &str, state: &ComputeStatus, ok_enabled: bool) -> super::Action {
        let t = Tokens::get();
        if state.busy {
            egui::Spinner::new().size(t.space_14).paint_at(ui, self.icon);
            let status = state.text.as_deref().unwrap_or_else(|| solidcraft_ui_text::tr_label("Updating the preview"));
            ui.interact(self.icon, ui.scope_id().with("compute_status"), egui::Sense::hover()).backing_on_hover_text(status);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
        } else {
            crate::icons::paint_icon(ui.painter(), self.icon, icon, 1.0);
        }
        let heading = crate::type_face::semibold(t.font_heading);
        match state.text.as_deref() {
            Some(status) => paint_text(ui, self.title, status, crate::type_face::medium(t.font_label), t.form_dim, false),
            None => paint_text(ui, self.title, title, heading.clone(), t.form_ink, false),
        }
        let title_response = ui.interact(self.title, ui.make_persistent_id("title_text"), egui::Sense::hover());
        title_response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), title));
        // The buttons take the row's width first; a title that no longer fits says itself on hover.
        if ui.painter().layout_no_wrap(title.to_owned(), heading, t.form_ink).size().x > self.title.width() {
            title_response.backing_on_hover_text(title);
        }
        self.actions.show(ui, ok_enabled)
    }
}

/// Selection editor chrome, shared by floating Inspectors. Returns an action for registry dispatch.
#[derive(Clone, Copy)]
pub enum InspectorAction {
    Close,
    Remove,
}

/// The host's names for an inspector header's controls: the handle its close button publishes,
/// and the id and label of the "…" menu's remove entry.
#[derive(Clone, Copy)]
pub struct InspectorNames<'a> {
    pub close: &'a str,
    pub remove: &'a str,
    pub remove_label: &'a str,
}

pub fn inspector_header(ui: &mut Ui, icon: &str, title: &str, kind: &str, names: InspectorNames<'_>) -> Option<InspectorAction> {
    let t = Tokens::get();
    let mut action = None;
    let (rect, _) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), header_height()), egui::Sense::hover());
    let icon_rect = egui::Rect::from_center_size(egui::pos2(rect.left() + (t.space_16 + t.space_4), rect.center().y), vec2(t.space_14, t.space_14));
    crate::icons::paint_ink(ui.painter(), icon_rect, icon, solidcraft_theme::TabAccent::current(ui.ctx()).ink);
    let close_rect = egui::Rect::from_center_size(
        egui::pos2(rect.right() - (t.space_16 + t.space_4), rect.center().y),
        vec2(t.form_close_size, t.form_close_size),
    );
    let close = super::icon_button_at(ui, close_rect, "close", solidcraft_ui_text::tr_label("ui.close"));
    solidcraft_ui_registry::publish_target(names.close, close.rect);
    if close.clicked() {
        action = Some(InspectorAction::Close);
    }
    let more_rect = close_rect.translate(vec2(-t.control_height - t.space_4, 0.0));
    {
        let mut more_ui = ui.new_child(egui::UiBuilder::new().id_salt("inspector_more").max_rect(more_rect));
        let ui = &mut more_ui;
        let more = super::text_button(ui, "\u{2026}", true);
        let items = [super::Item::action(names.remove, names.remove_label, "")];
        if super::Menu::button_items(&more, &items).is_some() {
            action = Some(InspectorAction::Remove);
        }
    }
    let badge_width = ui.painter().layout_no_wrap(kind.to_owned(), crate::type_face::semibold(t.font_small), t.form_ink).size().x + t.space_16;
    let badge = egui::Rect::from_center_size(
        egui::pos2(more_rect.left() - t.space_8 - badge_width / 2.0, rect.center().y),
        vec2(badge_width, t.space_16 + t.space_4),
    );
    {
        let mut badge_ui = ui.new_child(egui::UiBuilder::new().id_salt("inspector_kind").max_rect(badge));
        super::workspace_chip(&mut badge_ui, kind);
    }
    let name = egui::Rect::from_min_max(egui::pos2(icon_rect.right() + t.space_8, rect.top()), egui::pos2(badge.left() - t.space_8, rect.bottom()));
    paint_text(ui, name, title, crate::type_face::semibold(t.font_label), t.form_ink, false);
    ui.interact(name, ui.make_persistent_id("inspector_title"), egui::Sense::hover())
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), title));
    t.secondary_hline(ui.painter(), rect.x_range(), rect.bottom(), t.dialog_rule);
    solidcraft_ui_registry::publish_rect("dialog:header", rect);
    action
}

/// A bounded docked or floating card. Uses form_card_width and the caller's tokenised frame.
/// Window IDs and content scopes are retained so moving a card does not reset field focus.
pub struct Panel<'a> {
    pub title: &'a str,
    pub id: egui::Id,
    pub anchor: egui::Pos2,
    pub viewport: egui::Rect,
    pub height_bottom: Option<f32>,
    pub side: crate::frame::Side,
    pub frame: egui::Frame,
    pub width: f32,
    pub body_rows: Option<f32>,
    pub body_height: Option<f32>,
    pub ok: &'a str,
    pub cancel: &'a str,
    pub reset_scroll: bool,
    /// The body keeps its own bar at the top, so content isn't faded out there.
    pub pinned_top: bool,
    pub joined: Option<super::DockEdges>,
    pub grow_key: Option<(egui::Id, f32)>,
    /// The card's own-window button in its header, beside fold and close (#12266).
    pub window_toggle: Option<WindowToggle<'a>>,
}

pub struct WorkspaceOptions<'a> {
    pub id: &'static str,
    pub title: &'a str,
    pub icon: &'a str,
    pub bounds: egui::Rect,
    pub fill_height: bool,
    /// Use the minimum dock width without overwriting its remembered width.
    pub compact: bool,
    pub editor: bool,
    pub enabled: bool,
    pub header_actions: Option<&'a mut dyn FnMut(&mut Ui)>,
    /// The host's command id of the grip menu's entry that moves the dock to the other side.
    pub move_command: &'a str,
}

pub struct FeatureOptions<'a> {
    pub icon: &'a str,
    pub title: &'a str,
    /// The dock offset the title band drags; empty for a card that stays in its place.
    pub drag_key: &'a str,
    pub moved: egui::Vec2,
    pub docked: egui::Pos2,
    pub apply_label: Option<&'a str>,
}

/// State read after rendering the fields, just as in the original feature card.
pub struct ComputeStatus {
    pub text: Option<String>,
    pub busy: bool,
    pub applying: bool,
}

pub enum Part {
    Header,
    Body,
    Footer,
}

/// A card height that can be drawn: finite and never negative (an unmeasured card reports nothing).
fn sane(height: f32) -> f32 {
    if height.is_finite() { height.max(0.0) } else { 0.0 }
}

/// One card of a [`Panel::stack_bounds`] column: the height its content needs, and the least height
/// it can be given and still be usable (its header plus at least one row).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StackCard {
    pub content: f32,
    pub minimum: f32,
}

/// Where [`Panel::stack_bounds`] put one card of the column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StackSlot {
    pub rect: egui::Rect,
    /// The card got less than its content needs, so the host scrolls it.
    pub scrolls: bool,
    /// The column had no room even for every card's minimum, so this card folds to its header.
    pub folded: bool,
}

/// Scroll the form just enough to show the field in use, when a message under the form has taken
/// the room it was in: the message's remedy in the form, if the host names one
/// ([`crate::note_remedy`]), else the field being typed in, else the one the host names
/// ([`crate::note_field_in_use`]) if it shows in `room`, what the form had or would have without the
/// message. One the user scrolled away from stays away. `left`: the field the host named before, if
/// it now names another one. While that one shows in `room`, the form follows to the new one
/// wherever it is.
fn keep_field_in_view(ui: &Ui, room: egui::Rect, left: Option<egui::Id>) {
    let margin = Tokens::get().space_4;
    if let Some((remedy, align)) = crate::value_focus::remedy(ui.ctx()) {
        ui.scroll_to_rect(remedy.expand(margin), align);
        return;
    }
    let in_form = |id| ui.ctx().read_response(id).filter(|field| field.layer_id == ui.layer_id() && ui.min_rect().contains_rect(field.rect));
    let typed_in = ui.ctx().memory(|m| m.focused()).and_then(in_form);
    let follows = left.and_then(in_form).is_some_and(|left| room.intersects(left.rect));
    let named = crate::value_focus::field_in_use(ui.ctx()).and_then(in_form);
    let field = typed_in.or_else(|| named.filter(|field| follows || room.intersects(field.rect)));
    if let Some(field) = field {
        ui.scroll_to_rect(field.rect.expand(margin), None);
    }
}

fn notice_need_id() -> egui::Id {
    egui::Id::unique("sc_notice_need")
}

impl<'a> Panel<'a> {
    /// Places N cards down one column of `column`, with the standard gap between them.
    ///
    /// A host stacks several cards on one side of the viewport: a command form, the selected item's
    /// properties, a results panel, a command reply. Placing them one after the other with their
    /// content height runs off the column as soon as there are more than two, so the space is
    /// shared instead:
    /// - a card whose content fits is given exactly its content height, and the rest of the column
    ///   goes to the cards that would otherwise scroll, in proportion to what each one lacks;
    /// - every card keeps `minimum`, and cards are `space_8` apart;
    /// - when not even the minimums fit, the lowest cards fold to their header (`folded`), they
    ///   never overlap, and the rest keep their minimum.
    ///
    /// The result always fits inside `column` and never overlaps, so a host can paint each rect as
    /// it is. `scrolls` on a card means its content is taller than its rect: scroll it.
    pub fn stack_bounds(column: egui::Rect, cards: &[StackCard]) -> Vec<StackSlot> {
        let t = Tokens::get();
        let gap = sane(t.space_8);
        let header = sane(t.form_header_height);
        let n = cards.len();
        if n == 0 {
            return Vec::new();
        }
        // A degenerate column (inverted, or a measurement that is not a number) is treated as
        // empty rather than drawn outside itself.
        let column = egui::Rect::from_min_max(
            egui::pos2(sane(column.min.x), sane(column.min.y)),
            egui::pos2(column.max.x.max(column.min.x), column.max.y.max(column.min.y)),
        );
        let room = (sane(column.height()) - gap * (n - 1) as f32).max(0.0);
        let want: Vec<f32> = cards.iter().map(|c| sane(c.content).max(sane(c.minimum))).collect();
        let floor: Vec<f32> = cards.iter().map(|c| sane(c.minimum)).collect();
        let sum = |heights: &[f32]| heights.iter().sum::<f32>();
        let mut heights = want.clone();
        let mut folded = vec![false; n];
        if sum(&heights) > room {
            if sum(&floor) <= room {
                // Every card keeps its floor; what is left over is shared by what each one lacks.
                let spare = room - sum(&floor);
                let lacks: f32 = (0..n).map(|i| (want[i] - floor[i]).max(0.0)).sum();
                heights = (0..n).map(|i| if lacks > 0.0 { floor[i] + spare * (want[i] - floor[i]).max(0.0) / lacks } else { floor[i] }).collect();
            } else {
                // Not even the floors fit: fold the lowest cards to their header until they do.
                heights = floor.clone();
                let mut folded_sum = sum(&heights);
                for i in (0..n).rev() {
                    if folded_sum <= room {
                        break;
                    }
                    let to = header.min(heights[i]);
                    folded_sum -= heights[i] - to;
                    heights[i] = to;
                    folded[i] = true;
                }
                // A column too short even for every header: share what there is, still without
                // overlapping, so a host never gets a rect outside the column.
                if folded_sum > room && folded_sum > 0.0 {
                    let scale = room / folded_sum;
                    for height in &mut heights {
                        *height *= scale;
                    }
                }
            }
        }
        // A column too short even for the gaps and the headers gets everything scaled down, so the
        // rects still fit inside it and never overlap: a host paints what it is given.
        let mut gap = gap;
        let total: f32 = heights.iter().sum::<f32>() + gap * (n - 1) as f32;
        if total > sane(column.height()) && total > 0.0 {
            let scale = sane(column.height()) / total;
            for height in &mut heights {
                *height *= scale;
            }
            gap *= scale;
        }
        let mut y = column.top();
        (0..n)
            .map(|i| {
                let height = heights[i].max(0.0);
                let rect = egui::Rect::from_min_size(egui::pos2(column.left(), y), egui::vec2(column.width(), height));
                y += height + gap;
                StackSlot { rect, scrolls: sane(cards[i].content) > height + 0.5, folded: folded[i] }
            })
            .collect()
    }

    /// Shared vertical dock policy: reserve room for a second card, then place it
    /// below the measured first card with the standard container gap.
    pub fn stack_first_bounds(mut bounds: egui::Rect) -> egui::Rect {
        bounds.max.y = bounds.top()
            + bounds
                .height()
                .min(Tokens::get().form_header_height + Tokens::get().control_height * 10.0 + Tokens::get().space_8 * 2.0)
                .min((bounds.height() * 0.5).floor());
        bounds
    }

    pub fn stack_next_bounds(mut bounds: egui::Rect, previous: egui::Rect) -> egui::Rect {
        bounds.min.y = (previous.bottom() + Tokens::get().space_8).min(bounds.bottom());
        bounds
    }
    /// Pinned inline actions inside an existing feature/card surface. This is not
    /// a second window or painted card: the parent owns the chrome. Tokens:
    /// control_height, space_24/8; bounded row count preserves finite geometry.
    pub fn pinned_footer<R>(ui: &mut Ui, key: &'static str, rows: usize, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
        let t = Tokens::get();
        // This band is content inside the enclosing card, not a second adaptive card.
        let host = super::Container::new(ui.ctx(), super::Surface::Viewport);
        host.edge(key, super::Edge::Bottom)
            .exact_size(t.control_height * rows.clamp(1, 8) as f32 + t.space_24 + t.space_8)
            .resizable(false)
            .frame(host.edge_frame(egui::Color32::TRANSPARENT))
            .show(ui, add)
    }

    /// A contextual environment's card (Sketch, Assemble, Form): its body rows above, and
    /// Cancel and Finish as one wide pair pinned at the foot, or at the top where the person
    /// keeps dialog buttons there. `body` draws the rows; returns the Cancel and Finish buttons
    /// and the height the card's content takes.
    pub fn environment_card(
        ui: &mut Ui,
        key: &'static str,
        cancel: &str,
        finish: &str,
        body: impl FnOnce(&mut Ui),
    ) -> (egui::Response, egui::Response, f32) {
        let mut body = Some(body);
        Self::environment_card_dyn(ui, key, cancel, finish, &mut |ui| {
            if let Some(body) = body.take() {
                body(ui);
            }
        })
    }

    fn environment_card_dyn(
        ui: &mut Ui,
        key: &'static str,
        cancel: &str,
        finish: &str,
        body: &mut dyn FnMut(&mut Ui),
    ) -> (egui::Response, egui::Response, f32) {
        let at_top = DialogButtons::current(ui.ctx()) == DialogButtons::Top;
        let pair = |ui: &mut Ui| super::wide_secondary_and_primary(ui, cancel, finish);
        let ((cancel_button, finish_button), footer) = if at_top {
            (pair(ui), 0.0)
        } else {
            let footer = Self::pinned_footer(ui, key, 1, pair);
            (footer.inner, footer.response.rect.height())
        };
        let options = egui::ScrollArea::vertical()
            .id_salt((key, "options"))
            .min_scrolled_height(0.0)
            .auto_shrink([false, true])
            .show(ui, |ui| egui::Frame::NONE.inner_margin(Self::environment_inset()).show(ui, body));
        (cancel_button, finish_button, options.content_size.y + footer)
    }

    /// The inner margin of an environment card's body, between the card's edge and its rows.
    pub fn environment_inset() -> egui::Margin {
        let t = Tokens::get();
        egui::Margin::symmetric((t.space_12 - t.space_4) as i8, t.space_6 as i8)
    }

    /// One-row editor footer, pinned inside the shared workspace card.
    pub fn editor_footer<R>(ui: &mut Ui, key: &'static str, add: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
        let t = Tokens::get();
        let host = super::Container::new(ui.ctx(), super::Surface::Viewport);
        host.edge(key, super::Edge::Bottom)
            .exact_size(t.form_footer_height)
            .resizable(false)
            .frame(
                host.edge_frame(t.dialog_footer)
                    .outer_margin(egui::Margin::symmetric(-(t.space_12 as i8), 0))
                    .inner_margin(egui::Margin::symmetric(t.space_12 as i8, t.space_8 as i8)),
            )
            .show(ui, |ui| {
                let band = ui.max_rect().expand2(vec2(t.space_12, t.space_8));
                ui.painter().rect_filled(band, egui::CornerRadius { nw: 0, ne: 0, sw: t.radius_xl, se: t.radius_xl }, t.dialog_footer);
                t.secondary_hline(ui.painter(), band.x_range(), band.top(), t.dialog_rule);
                solidcraft_ui_registry::publish_rect("dialog:editor_footer", band);
                add(ui)
            })
    }

    /// Shared strip composition reserves actions at the right and scrolls choices at the left.
    pub fn strip_contents(ui: &mut egui::Ui, right: impl FnOnce(&mut egui::Ui), choices: impl FnOnce(&mut egui::Ui)) {
        let mut right = Some(right);
        let mut choices = Some(choices);
        Self::strip_contents_dyn(
            ui,
            &mut |ui| {
                if let Some(right) = right.take() {
                    right(ui);
                }
            },
            &mut |ui| {
                if let Some(choices) = choices.take() {
                    choices(ui);
                }
            },
        );
    }

    fn strip_contents_dyn(ui: &mut egui::Ui, right: &mut dyn FnMut(&mut egui::Ui), choices: &mut dyn FnMut(&mut egui::Ui)) {
        ui.spacing_mut().item_spacing.x = Tokens::get().space_8;
        ui.horizontal_centered(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                right(ui);
                egui::ScrollArea::horizontal()
                    .id_salt("strip_choices")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), choices);
                    });
            });
        });
    }

    /// Floating workspace strip using the same bottom rectangle and chrome as History.
    pub fn bottom_strip<R>(
        ui: &mut Ui,
        id: &'static str,
        available: egui::Rect,
        height: f32,
        add: impl FnOnce(&mut Ui) -> R,
    ) -> Option<egui::InnerResponse<R>> {
        let container = super::Container::floating_card(super::Surface::Panel);
        let rect = container.bottom_strip_rect(available, height);
        if !rect.is_finite() || rect.width() < Tokens::get().control_height || rect.height() < Tokens::get().control_height {
            return None;
        }
        let ctx = ui.ctx().clone();
        Some(container.area(egui::Id::unique(id)).fixed_pos(rect.min).movable(false).show(&ctx, |ui| {
            let frame = container.frame(&ctx, Tokens::get().panel, crate::frame::Side::Left).inner_margin(Tokens::get().space_4);
            container
                .show_frame(ui, frame, rect, |ui| {
                    ui.set_min_size((rect.size() - frame.total_margin().sum()).max(egui::Vec2::ZERO));
                    ui.set_max_size((rect.size() - frame.total_margin().sum()).max(egui::Vec2::ZERO));
                    super::scope(ui, add)
                })
                .inner
        }))
    }

    /// Bounded floating workspace card. The shared grip chooses a side; the inner resize
    /// rail changes its remembered width. The inner result pairs the body with a context-menu
    /// side request, which the caller dispatches through its command. Neither gesture edits the document.
    pub fn workspace<R>(
        ui: &mut Ui,
        mut options: WorkspaceOptions<'_>,
        side: &mut String,
        width: &mut f32,
        add: impl FnOnce(&mut Ui) -> R,
    ) -> Option<egui::InnerResponse<(R, Option<&'static str>)>> {
        let actions = options.header_actions.take();
        Self::workspace_with_header(
            ui,
            options,
            side,
            width,
            false,
            |ui, options| {
                let _ = header_actions(
                    ui,
                    (options.icon, None),
                    options.title,
                    None,
                    false,
                    actions.map(|actions| (Tokens::get().control_height * 2.0, actions)),
                    true,
                );
            },
            add,
        )
    }

    /// Shared tree cards can place navigation in the title band and let rows own their insets.
    pub fn workspace_with_header<R>(
        ui: &mut Ui,
        options: WorkspaceOptions<'_>,
        side: &mut String,
        width: &mut f32,
        tree: bool,
        header: impl FnOnce(&mut Ui, &WorkspaceOptions<'_>),
        add: impl FnOnce(&mut Ui) -> R,
    ) -> Option<egui::InnerResponse<(R, Option<&'static str>)>> {
        let container = super::Container::floating_card(super::Surface::Panel);
        // The ribbon has already reserved the top gap, as for the Design Browser.
        let gap = Tokens::get().space_8;
        let bounds = egui::Rect::from_min_max(options.bounds.min + vec2(gap, 0.0), options.bounds.max - vec2(gap, gap));
        let t = Tokens::get();
        if !bounds.is_finite() || bounds.width() < t.control_height || bounds.height() < t.form_header_height {
            return None;
        }
        let maximum = (t.form_card_width * 1.8).min((bounds.width() - gap).max(0.0) / 2.0);
        if maximum < t.control_height * 4.0 {
            return None;
        }
        let minimum = crate::frame::DIALOG_MIN_W.min(maximum);
        let display_width = if options.compact {
            minimum
        } else {
            *width = if width.is_finite() { width.clamp(minimum, maximum) } else { t.form_card_width.min(maximum) };
            *width
        };
        let left = side == "left";
        let rect = egui::Rect::from_min_size(
            egui::pos2(if left { bounds.left() } else { bounds.right() - display_width }, bounds.top()),
            vec2(display_width, bounds.height()),
        );
        let ctx = ui.ctx().clone();
        let mut move_side = None;
        let response = container.area(egui::Id::unique(options.id)).fixed_pos(rect.min).movable(false).show(&ctx, |ui| {
            let frame = container
                .frame(
                    &ctx,
                    if options.editor { t.dialog_body } else { t.panel },
                    if left { crate::frame::Side::Left } else { crate::frame::Side::Right },
                )
                .inner_margin(0.0);
            let content = container.show_frame(ui, frame, bounds, |ui| {
                let size = (rect.size() - frame.total_margin().sum()).max(egui::Vec2::ZERO);
                // Allocate the bounded host once; overflowing controls scroll/clip inside a child,
                // so a short window cannot grow a floating dock over the top bar or bottom strip.
                let (body, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body).id_salt("workspace_body"));
                let ui = &mut child;
                if !options.enabled {
                    ui.disable();
                }
                ui.set_clip_rect(ui.clip_rect().intersect(body));
                ui.set_width(size.x);
                ui.set_max_height(size.y);
                if options.fill_height {
                    ui.set_min_height(size.y);
                }
                // Use the same fixed-height header as Panel/Window. Workspace cards are
                // persistent; their navigation lives in the separately padded body.
                ui.spacing_mut().item_spacing.y = 0.0;
                let band = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), header_height()));
                let grip_rect = if tree { egui::Rect::from_min_size(band.min, vec2(t.space_24 * 2.0 + t.space_8, band.height())) } else { band };
                let grip = ui
                    .interact(grip_rect, ui.scope_id().with("workspace_grip"), egui::Sense::click_and_drag())
                    .on_hover_cursor(egui::CursorIcon::Grab);
                solidcraft_ui_registry::publish_target(&format!("{}:grip", options.id), grip.rect);
                let (target, label) = if left { ("right", "Move to right side") } else { ("left", "Move to left side") };
                let mut item = super::Item::action(options.move_command, label, "");
                item.aliases.push(format!("{}:move_side", options.id));
                if super::Menu::context_items(&grip, &[item]).is_some() {
                    move_side = Some(target);
                }
                header(ui, &options);
                solidcraft_ui_registry::publish_rect(&format!("{}:header", options.id), band);
                if grip.dragged() {
                    let frame_nr = ui.ctx().cumulative_frame_nr();
                    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::unique("sc_dock_drag_frame"), frame_nr));
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                }
                if grip.drag_stopped()
                    && let Some(at) = ui.ctx().pointer_latest_pos()
                {
                    *side = if at.x < options.bounds.center().x { "left" } else { "right" }.into();
                    ui.ctx().request_repaint();
                }
                egui::Frame::NONE
                    .inner_margin(if tree {
                        egui::Margin::symmetric(0, t.space_4 as i8)
                    } else if options.editor {
                        egui::Margin { left: t.space_12 as i8, right: t.space_12 as i8, top: t.space_10 as i8, bottom: 0 }
                    } else {
                        egui::Margin::same(if options.icon.is_empty() { t.space_10 } else { t.space_12 } as i8)
                    })
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = t.form_gap_y;
                        if tree {
                            ui.spacing_mut().item_spacing.y = 0.0;
                        }
                        super::scope(ui, |ui| {
                            if options.editor {
                                ui.spacing_mut().item_spacing.y = t.space_8;
                            }
                            add(ui)
                        })
                    })
                    .inner
            });
            let card = content.response.rect;
            let rail = egui::Rect::from_x_y_ranges(
                if left { card.right() - t.space_6..=card.right() } else { card.left()..=card.left() + t.space_6 },
                card.y_range(),
            );
            let resize =
                ui.interact(rail, ui.scope_id().with("workspace_resize"), egui::Sense::DRAG).on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
            solidcraft_ui_registry::publish_target(&format!("{}:resize", options.id), rail);
            if resize.dragged() && !options.compact {
                let delta = ui.input(|i| i.pointer.delta().x) * if left { 1.0 } else { -1.0 };
                if delta.is_finite() {
                    *width = (*width + delta).clamp(minimum, maximum);
                }
            }
            (content.inner, move_side)
        });
        Some(response)
    }

    /// Shared floating card surface for panels, windows and modal confirmations.
    pub(super) fn card_frame(ctx: &egui::Context) -> egui::Frame {
        let t = Tokens::get();
        super::Container::new(ctx, super::Surface::Window).frame(ctx, t.dialog_body, crate::frame::Side::Right).inner_margin(0.0)
    }

    /// Feature surface; shared container policy supplies the border and shadow.
    pub fn feature_frame(ctx: &egui::Context, layout: super::LayoutMode, side: crate::frame::Side) -> egui::Frame {
        super::Container::for_layout(layout, super::Surface::Feature).frame(ctx, Tokens::get().dialog_body, side).inner_margin(0.0)
    }

    /// Sketch palette uses the same layout policy as every other workspace panel.
    pub fn palette_frame(ctx: &egui::Context, layout: super::LayoutMode) -> egui::Frame {
        let t = Tokens::get();
        super::Container::for_layout(layout, super::Surface::Palette)
            .frame(ctx, t.panel.gamma_multiply(t.sketch_palette_alpha), crate::frame::Side::Right)
            .inner_margin(0.0)
    }

    pub fn new(title: &'a str, id: egui::Id, anchor: egui::Pos2, viewport: egui::Rect, side: crate::frame::Side, frame: egui::Frame) -> Self {
        Self {
            title,
            id,
            anchor,
            viewport,
            height_bottom: None,
            side,
            frame,
            width: Tokens::get().form_card_width,
            body_rows: None,
            body_height: None,
            ok: "OK",
            cancel: "Cancel",
            reset_scroll: false,
            pinned_top: false,
            joined: None,
            grow_key: None,
            window_toggle: None,
        }
    }

    /// The edges the card meets the window or a docked surface at (a dialog in the left column):
    /// in Compact, only its other corners round.
    pub fn joined(mut self, edges: super::DockEdges) -> Self {
        self.joined = Some(edges);
        self
    }

    /// Offers the own-window button in the card's header (#12266).
    pub fn window_toggle(mut self, toggle: WindowToggle<'a>) -> Self {
        self.window_toggle = Some(toggle);
        self
    }

    /// For a body that draws its own bar at the top: no fade over it while scrolled.
    pub fn pinned_top(mut self) -> Self {
        self.pinned_top = true;
        self
    }

    /// The card's height ends here, if that leaves room for its header and footer.
    pub fn height_bottom(mut self, bottom: Option<f32>) -> Self {
        self.height_bottom = bottom.filter(|b| b.is_finite());
        self
    }

    fn height_limit(&self, ctx: &egui::Context) -> f32 {
        let bottom = self.viewport.bottom();
        self.height_bottom.filter(|b| b - self.bounded_anchor(ctx).y >= self.chrome(ctx)).map_or(bottom, |b| b.min(bottom))
    }

    /// A newly opened window starts at its first row. Later frames retain user scrolling.
    pub fn reset_scroll(mut self, reset: bool) -> Self {
        self.reset_scroll = reset;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// The feature card's form measures its labels and publishes the width it needs under
    /// `key`, so the card can widen for the current language (#10620). `base_width` is the
    /// card's width before any growth so narrow and wide cards each keep their own label
    /// column baseline as they widen.
    pub fn grow_label(mut self, key: egui::Id, base_width: f32) -> Self {
        self.grow_key = Some((key, dimension(base_width)));
        self
    }

    /// Where a card with [`Self::grow_label`] publishes the card width its row of footer actions
    /// needs in the current language (0 when it has no such row), for the host to widen it to.
    pub fn actions_width_key(grow_key: egui::Id) -> egui::Id {
        grow_key.with("actions_width")
    }

    /// Where a card with [`Self::grow_label`] publishes the card width its dropdowns need to show
    /// their longest choice in full alongside the form's label column (0 when it has no dropdowns),
    /// derived from text metrics so the width settles without rounding feedback (#30979).
    pub fn choice_width_key(grow_key: egui::Id) -> egui::Id {
        grow_key.with("choice_width")
    }

    pub(super) fn label_needed_key(grow_key: egui::Id) -> egui::Id {
        grow_key.with("label_needed")
    }

    pub(super) fn choice_needed_key(grow_key: egui::Id) -> egui::Id {
        grow_key.with("choice_needed")
    }

    /// The footer's primary and closing actions when they are not OK and Cancel. An empty `ok`
    /// leaves the primary action out (a card that only closes, e.g. Measure).
    pub fn actions(mut self, ok: &'a str, cancel: &'a str) -> Self {
        (self.ok, self.cancel) = (ok, cancel);
        self
    }

    /// Table surface width derives from the same card-width token and remains viewport bounded.
    pub fn wide(self) -> Self {
        self.width(Tokens::get().form_card_width * 3.0)
    }

    /// Cap a manager's scrolling body independently of its position, in control rows.
    /// Short viewports still take precedence so the header and actions remain reachable.
    pub fn body_rows(mut self, rows: f32) -> Self {
        if rows.is_finite() {
            self.body_rows = Some(rows.clamp(1.0, 32.0));
        }
        self
    }

    /// Hold the scrolling body at a height the user chose by resizing the card, in points.
    /// It replaces `body_rows`; short viewports still take precedence.
    pub fn body_height(mut self, height: Option<f32>) -> Self {
        self.body_height = height.filter(|h| h.is_finite() && *h > 0.0);
        self
    }

    /// How much taller the card with this `id` wanted to be on the last frame than it was: the
    /// part of its body that scrolled out of sight. A card placed by its bottom edge is placed for
    /// its whole height.
    pub fn wanted_height(ctx: &egui::Context, id: egui::Id) -> f32 {
        ctx.data(|d| d.get_temp::<f32>(id.with("body_wants"))).filter(|h| h.is_finite()).unwrap_or(0.0)
    }

    /// How far up from the bottom of a feature card's scrolling body its fade reaches while more
    /// rows follow below (at most half the body). A row shown in full sits above it.
    pub fn body_fade() -> f32 {
        Tokens::get().space_24
    }

    /// The scrolling body's height on the last frame, for a card the user resizes.
    pub fn last_body_height(&self, ctx: &egui::Context) -> Option<f32> {
        ctx.data(|d| d.get_temp(self.id.with("body_height")))
    }

    /// The body's viewport on the last frame when its content overflowed it, i.e. when a
    /// vertical scrollbar is drawn along the viewport's right edge; `None` while nothing scrolls.
    /// A resize grip on that edge must stay out of this rectangle (#13422 review).
    pub fn last_body_scrollbar(&self, ctx: &egui::Context) -> Option<egui::Rect> {
        ctx.data(|d| d.get_temp(self.id.with("body_scrollbar")))
    }

    /// The outer height the card `id` takes with its whole body shown, from the last frame: the
    /// height egui kept for its window plus what its room cut off ([`Self::wanted_height`]).
    /// `None` before the card's first frame. A card that stands on a bottom edge puts its top
    /// this far above it.
    pub fn last_full_height(ctx: &egui::Context, id: egui::Id) -> Option<f32> {
        let outer = ctx.memory(|m| m.area_rect(id))?.height();
        Some(outer + Self::wanted_height(ctx, id)).filter(|h| h.is_finite())
    }

    /// The painted anchor also drives dragging, including the shell's edge clearance.
    pub fn bounded_anchor(&self, ctx: &egui::Context) -> egui::Pos2 {
        let viewport = self.viewport;
        let gap = super::Container::new(ctx, super::Surface::Feature).gap();
        let width = self.width.min(viewport.width().max(0.0));
        let x = match self.side {
            crate::frame::Side::Right => self.anchor.x.clamp(
                viewport.left() + width,
                (viewport.right() - if gap > 0.0 { Tokens::get().space_8 } else { 0.0 }).max(viewport.left() + width),
            ),
            crate::frame::Side::Left => within(self.anchor.x, viewport.left(), viewport.right() - width),
        };
        let chrome = self.chrome(ctx);
        egui::pos2(x, self.anchor.y.clamp(viewport.top(), (viewport.bottom() - chrome).max(viewport.top())))
    }

    fn chrome(&self, ctx: &egui::Context) -> f32 {
        let t = Tokens::get();
        let gap = super::Container::new(ctx, super::Surface::Feature).gap();
        t.form_header_height + t.form_footer_height + t.form_gap_y * 2.0 + self.frame.total_margin().sum().y + gap
    }

    /// One positioned frame supplies both the outer surface and its footer corners.
    pub fn positioned_frame(&self, ctx: &egui::Context) -> egui::Frame {
        let anchor = self.bounded_anchor(ctx);
        let right = match self.side {
            crate::frame::Side::Right => anchor.x,
            crate::frame::Side::Left => anchor.x + self.width.min(self.viewport.width().max(0.0)),
        };
        let container = super::Container::new(ctx, super::Surface::Feature);
        self.joined.map_or(container, |edges| container.joined(edges)).tool_frame(self.frame, right >= self.viewport.right() - 0.5)
    }

    pub fn window(&self, ctx: &egui::Context) -> super::container::FeatureWindow<'a> {
        self.window_placed(ctx, None)
    }

    /// The same window for contents the caller holds to `size` (egui's `fixed_size`); the card
    /// is that plus its frame.
    pub fn fixed_window(&self, ctx: &egui::Context, size: egui::Vec2) -> super::container::FeatureWindow<'a> {
        let outer = size.x + self.positioned_frame(ctx).total_margin().sum().x;
        self.window_placed(ctx, Some(outer)).fixed_size(size)
    }

    pub fn window_placed(&self, ctx: &egui::Context, outer_width: Option<f32>) -> super::container::FeatureWindow<'a> {
        let gap = super::Container::new(ctx, super::Surface::Feature).gap();
        let viewport = self.viewport;
        let anchor = self.bounded_anchor(ctx);
        let side = self.side;
        let frame = self.positioned_frame(ctx);
        let margin = frame.total_margin();
        let width = self.width.min(viewport.width().max(0.0));
        let inner_width = (width - margin.sum().x).max(0.0);
        let height = (self.height_limit(ctx) - anchor.y - gap).max(0.0);
        // Place the card by its left edge, worked out from the outer width the window is held to.
        // Pivoting on the right edge subtracts the size egui measured last frame, and at a
        // fractional display scale rounding the left edge to a physical pixel changes the next
        // measured width by one, so the card hopped a pixel back and forth on every repaint (#9457).
        let left_top = match side {
            crate::frame::Side::Right => egui::pos2(anchor.x - outer_width.unwrap_or(inner_width), anchor.y),
            crate::frame::Side::Left => anchor,
        };
        // Keep drawing safe when even the header/footer cannot fit. egui clips the contents to
        // the remaining viewport; the normal small-height case still keeps both actions visible.
        let window = super::Container::new(ctx, super::Surface::Feature)
            .window(self.title)
            .id(self.id)
            .title_bar(false)
            .pivot(egui::Align2::LEFT_TOP)
            .fixed_pos(left_top)
            .constrain(false)
            .collapsible(false)
            .resizable(false)
            .min_width(inner_width)
            .max_width(inner_width)
            .default_width(inner_width)
            .min_height(0.0)
            .max_height((height - margin.sum().y).max(0.0))
            .scroll(false)
            .frame(frame)
            .default_height(0.0)
            .fade_in(false)
            .fade_out(false)
            .order(egui::Order::Middle);
        super::container::FeatureWindow::new(window, self.id, frame)
    }

    /// Feature header, scrolling padded body, pinned actions, drag target and compute status.
    /// Tokens: form_header_height, form_footer_height, space_6/8/10/14/16, dialog_body.
    pub fn feature(
        &self,
        ui: &mut Ui,
        heading: FeatureOptions<'_>,
        disabled: bool,
        valid: bool,
        body: impl FnOnce(&mut Ui) -> ComputeStatus,
    ) -> (bool, super::Action) {
        self.feature_impl(ui, heading, disabled, valid, None, body)
    }

    /// Same card with a persistent fold state owned by its caller.
    pub fn feature_collapsible(
        &self,
        ui: &mut Ui,
        heading: FeatureOptions<'_>,
        disabled: bool,
        valid: bool,
        collapsed: &mut bool,
        body: impl FnOnce(&mut Ui) -> ComputeStatus,
    ) -> (bool, super::Action) {
        self.feature_impl(ui, heading, disabled, valid, Some(collapsed), body)
    }

    /// The feature card behind `feature` and `feature_collapsible`: title band (and drag target),
    /// a scrolling body held to the viewport, `body_rows` or `body_height`, then the footer or top
    /// actions; returns whether the card closed and the action taken.
    pub fn feature_impl(
        &self,
        ui: &mut Ui,
        heading: FeatureOptions<'_>,
        disabled: bool,
        valid: bool,
        collapsed: Option<&mut bool>,
        body: impl FnOnce(&mut Ui) -> ComputeStatus,
    ) -> (bool, super::Action) {
        let mut body = Some(body);
        self.feature_contents_dyn(
            ui,
            heading,
            disabled,
            valid,
            collapsed,
            &mut |ui| body.take().map_or(ComputeStatus { text: None, busy: disabled, applying: disabled }, |f| f(ui)),
            None,
            None,
            None,
        )
    }

    /// Feature card with an explicit left footer control. Keeps the bottom action row together
    /// even when the general dialog preference places actions at the top.
    pub fn feature_with_left(
        &self,
        ui: &mut Ui,
        heading: FeatureOptions<'_>,
        disabled: bool,
        valid: bool,
        body: impl FnOnce(&mut Ui) -> ComputeStatus,
        left: impl FnOnce(&mut Ui),
    ) -> (bool, super::Action) {
        let mut body = Some(body);
        let mut left = Some(left);
        self.feature_contents_dyn(
            ui,
            heading,
            disabled,
            valid,
            None,
            &mut |ui| body.take().map_or(ComputeStatus { text: None, busy: disabled, applying: disabled }, |f| f(ui)),
            None,
            Some(&mut |ui| {
                if let Some(left) = left.take() {
                    left(ui);
                }
            }),
            None,
        )
    }

    /// Standard feature chrome with a fixed-height diagram between the scrolling form and actions.
    pub fn feature_with_diagram(
        &self,
        ui: &mut Ui,
        heading: FeatureOptions<'_>,
        state: (bool, bool),
        body: impl FnOnce(&mut Ui) -> ComputeStatus,
        diagram: (f32, impl FnOnce(&mut Ui)),
    ) -> (bool, super::Action) {
        let mut body = Some(body);
        let (diagram_height, diagram_fn) = diagram;
        let mut diagram_fn = Some(diagram_fn);
        self.feature_contents_dyn(
            ui,
            heading,
            state.0,
            state.1,
            None,
            &mut |ui| body.take().map_or(ComputeStatus { text: None, busy: state.0, applying: state.0 }, |f| f(ui)),
            None,
            None,
            Some((diagram_height, &mut |ui| {
                if let Some(diagram_fn) = diagram_fn.take() {
                    diagram_fn(ui);
                }
            })),
        )
    }

    /// The field in use the host named before ([`crate::note_field_in_use`]), if it names another
    /// one in this pass.
    fn field_left(&self, ctx: &egui::Context) -> Option<egui::Id> {
        let named = crate::value_focus::field_in_use(ctx)?;
        let last = self.id.with("notice_field");
        ctx.data_mut(|data| {
            let left = data.get_temp::<egui::Id>(last).filter(|left| *left != named);
            data.insert_temp(last, named);
            left
        })
    }

    /// Standard feature chrome with a message between the scrolling form and the actions: what
    /// the notice draws stays in view however long the form is, and takes no room while it draws
    /// nothing. Key the notice by its message: another one starts at its top, and what draws it is
    /// told so, to start a scroll area of its own there too.
    /// An optional fixed-height diagram comes below it. `state`: (disabled, valid).
    pub fn feature_with_notice(
        &self,
        ui: &mut Ui,
        heading: FeatureOptions<'_>,
        state: (bool, bool),
        collapsed: Option<&mut bool>,
        body: impl FnOnce(&mut Ui) -> ComputeStatus,
        notice: (egui::IdSalt, impl FnOnce(&mut Ui, bool)),
        diagram: Option<(f32, impl FnOnce(&mut Ui))>,
    ) -> (bool, super::Action) {
        let mut body = Some(body);
        let (key, notice) = notice;
        let mut notice = Some(notice);
        let (diagram_height, mut diagram_fn) = match diagram {
            Some((height, diagram_fn)) => (Some(height), Some(diagram_fn)),
            None => (None, None),
        };
        let mut paint = |ui: &mut Ui| {
            if let Some(diagram_fn) = diagram_fn.take() {
                diagram_fn(ui);
            }
        };
        let diagram: Option<(f32, &mut dyn FnMut(&mut Ui))> = match diagram_height {
            Some(height) => Some((height, &mut paint)),
            None => None,
        };
        self.feature_contents_dyn(
            ui,
            heading,
            state.0,
            state.1,
            collapsed,
            &mut |ui| body.take().map_or(ComputeStatus { text: None, busy: state.0, applying: state.0 }, |f| f(ui)),
            Some((key, &mut |ui, new| {
                if let Some(notice) = notice.take() {
                    notice(ui, new);
                }
            })),
            None,
            diagram,
        )
    }

    /// Say, while a notice of [`Self::feature_with_notice`] is drawn, that what must stay in view
    /// needs `height` points. In a low card that can be more than the notice's share of the room,
    /// and the form gives up the rest.
    pub fn need_notice_height(ctx: &egui::Context, height: f32) {
        ctx.data_mut(|data| data.insert_temp(notice_need_id(), height));
    }

    /// Draw the message under the fields in at most three fifths of `room`, so the fields it is
    /// about stay in reach, or in what it needs ([`Self::need_notice_height`]) if that is more. It
    /// scrolls past that. Returns the height it takes: 0 when `notice` drew nothing.
    fn notice(&self, ui: &mut Ui, room: f32, disabled: bool, (key, notice): (egui::IdSalt, &mut dyn FnMut(&mut Ui, bool))) -> f32 {
        let t = Tokens::get();
        let min = ui.cursor().min;
        let share = (room * 0.6 - t.space_12).max(0.0);
        let most = (room - ui.spacing().item_spacing.y - t.space_12).max(0.0);
        // Known once it is drawn, so the last pass's counts here.
        let need_key = self.id.with("notice_need");
        let needed = ui.data(|data| data.get_temp::<f32>(need_key)).unwrap_or(0.0).min(most);
        let inner =
            egui::Rect::from_min_size(min + vec2(t.space_12, 0.0), vec2((ui.available_width() - t.space_12 * 2.0).max(0.0), share.max(needed)));
        // A refusal can return after another one. Start both scroll areas afresh even then.
        let last = self.id.with("last_notice");
        let new = ui.data_mut(|data| {
            let new = data.get_temp::<egui::IdSalt>(last) != Some(key);
            data.insert_temp(last, key);
            new
        });
        // A child of its own: an empty message must not leave the card's spacing behind.
        let mut child = ui.new_child(egui::UiBuilder::new().id_salt("feature_notice").max_rect(inner));
        if disabled {
            child.disable();
        }
        if new {
            // Cleared rather than given a new ID: egui saves scroll states with its memory, where
            // one for each message would pile up.
            egui::scroll_area::State::default().store(child.ctx(), child.make_persistent_id(egui::IdSalt::new("feature_notice_scroll")));
        }
        let shown = egui::ScrollArea::vertical()
            .id_salt("feature_notice_scroll")
            .min_scrolled_height(0.0)
            .max_height(inner.height())
            .show(&mut child, |ui| notice(ui, new));
        let need = ui.data_mut(|data| {
            let need = data.remove_temp::<f32>(notice_need_id()).unwrap_or(0.0);
            data.insert_temp(need_key, need);
            need.min(most)
        });
        let height = shown.content_size.y.min(shown.inner_rect.height());
        if height <= 0.0 {
            return 0.0;
        }
        // The height the next pass draws it in, now that its need is known: the form is laid out
        // for it in that pass already.
        let height = height.max(need).min(share.max(need)) + t.space_12;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), egui::Sense::hover());
        solidcraft_ui_registry::publish_rect("dialog:notice", rect);
        height
    }

    fn feature_contents_dyn(
        &self,
        ui: &mut Ui,
        heading: FeatureOptions<'_>,
        disabled: bool,
        valid: bool,
        mut collapsed: Option<&mut bool>,
        body: &mut dyn FnMut(&mut Ui) -> ComputeStatus,
        notice: Option<(egui::IdSalt, &mut dyn FnMut(&mut Ui, bool))>,
        left: Option<&mut dyn FnMut(&mut Ui)>,
        diagram: Option<(f32, &mut dyn FnMut(&mut Ui))>,
    ) -> (bool, super::Action) {
        let pinned = diagram.is_some();
        let card = |ui: &mut Ui| {
            let t = Tokens::get();
            let min = ui.cursor().min;
            let band = egui::Rect::from_min_size(min, vec2(ui.available_width(), super::header_height()));
            if heading.drag_key.is_empty() {
                solidcraft_ui_registry::publish_handle("dialog:title", band.center());
            } else {
                crate::frame::drag_dock(ui, band, heading.drag_key, heading.moved, self.bounded_anchor(ui.ctx()) - heading.docked);
            }
            let mut close = false;
            let top = if !pinned && left.is_none() && DialogButtons::current(ui.ctx()) == DialogButtons::Top {
                Some(TopHeader::new(ui, self.ok, heading.apply_label, self.cancel, collapsed.as_deref_mut(), self.window_toggle, &mut close))
            } else {
                // The own-window button sits in the header's accessory slot, left of fold and close.
                let toggle = self.window_toggle;
                let mut button = |ui: &mut Ui| {
                    if let Some(toggle) = toggle {
                        window_button(ui, ui.max_rect(), toggle);
                    }
                };
                let accessory = toggle.map(|_| (t.form_close_size, &mut button as &mut dyn FnMut(&mut Ui)));
                close = header_actions(ui, (heading.icon, None), heading.title, collapsed.as_deref_mut(), true, accessory, true);
                None
            };
            let bottom = self.height_limit(ui.ctx())
                - super::Container::new(ui.ctx(), super::Surface::Feature).gap()
                - self.frame.inner_margin.bottomf()
                - self.frame.stroke.width;
            if let Some((key, _)) = self.grow_key {
                // Translated Cancel, Apply and Done wider than the card (#29323): the card width
                // their one row needs is published beside the label growth, and the host widens
                // the card to it. A card with its own left control or a pinned Apply keeps its width.
                let needed = if top.is_none() && !pinned && left.is_none() {
                    let chrome = (self.width - ui.available_width()).max(0.0);
                    super::actions::footer_row_width(ui, self.ok, self.cancel, heading.apply_label) + chrome
                } else {
                    0.0
                };
                let key = Self::actions_width_key(key);
                let previous = ui.ctx().data(|d| d.get_temp::<f32>(key)).unwrap_or(0.0);
                // Only a change the host acts on draws the frame again: a row that fits the card
                // as it is asks for no second pass.
                if (needed.max(self.width) - previous.max(self.width)).abs() > 0.5 {
                    ui.ctx().request_discard("dialog actions width");
                }
                ui.ctx().data_mut(|d| d.insert_temp(key, needed));
            }
            let footer_height = if top.is_some() { 0.0 } else { t.form_footer_height };
            let diagram_height = diagram.as_ref().map_or(0.0, |(height, _)| *height);
            let gaps = if pinned { 2.0 } else { 1.0 };
            let room = (bottom - ui.cursor().top() - footer_height - diagram_height - gaps * ui.spacing().item_spacing.y).max(0.0);
            // The message's height is known once it is drawn, below the fields: the last pass's
            // counts here, and a changed one draws the frame again.
            let notice = notice.filter(|_| !collapsed.as_deref().copied().unwrap_or(false));
            let (notice_key, fitted_key) = (self.id.with("notice_height"), self.id.with("notice_fitted"));
            let (notice_height, fitted) = ui.ctx().data(|d| (d.get_temp(notice_key).unwrap_or(0.0_f32), d.get_temp(fitted_key).unwrap_or(0.0_f32)));
            let notice_height = if notice.is_some() { notice_height } else { 0.0 };
            let notice_grew = notice_height > fitted + 0.5;
            ui.ctx().data_mut(|d| d.insert_temp(fitted_key, notice_height));
            let notice_gap = if notice_height > 0.0 { ui.spacing().item_spacing.y } else { 0.0 };
            let held = |height: f32| match self.body_height {
                Some(limit) => height.min(limit),
                None => self.body_rows.map_or(height, |rows| height.min(rows * t.control_height + t.space_12 * 2.0)),
            };
            let fields_height = held((room - notice_height - notice_gap).max(0.0));
            let fields_rect = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), fields_height));
            let whole = egui::Rect::from_min_size(fields_rect.min, vec2(fields_rect.width(), held(room)));
            // What the form showed in the last pass. A lower window or a card moved down leaves it
            // less, and the message then covers a field that showed until now.
            let shown_key = self.id.with("notice_fields");
            let shown = ui.ctx().data(|d| d.get_temp(shown_key)).unwrap_or(fields_height);
            ui.ctx().data_mut(|d| d.insert_temp(shown_key, fields_height));
            let shown = egui::Rect::from_min_size(fields_rect.min, vec2(fields_rect.width(), shown));
            let shrank = shown.height() > fields_height + 0.5;
            let state = if collapsed.as_deref().copied().unwrap_or(false) {
                solidcraft_ui_registry::publish_count("dialog:body:content_height", 0.0);
                ui.ctx().data_mut(|d| d.insert_temp(self.id.with("body_wants"), 0.0_f32));
                ComputeStatus { text: None, busy: disabled, applying: disabled }
            } else {
                ui.scope_builder(egui::UiBuilder::new().max_rect(fields_rect), |ui| {
                    if self.reset_scroll {
                        // Clear persisted offset, animation and momentum once per opening.
                        egui::scroll_area::State::default().store(ui.ctx(), ui.make_persistent_id(egui::IdSalt::new("feature_fields")));
                    }
                    let scroll = egui::ScrollArea::vertical()
                        .id_salt("feature_fields")
                        .min_scrolled_height(0.0)
                        .max_height(fields_height)
                        .auto_shrink([true, self.body_height.is_none()])
                        .show(ui, |ui| {
                            if disabled {
                                ui.disable();
                            }
                            egui::Frame::NONE
                                .inner_margin(egui::Margin {
                                    left: t.space_12 as i8,
                                    right: t.space_12 as i8,
                                    top: t.space_12 as i8,
                                    bottom: t.space_12 as i8,
                                })
                                .show(ui, |ui| {
                                    let state = body(ui);
                                    // Tab in the box in the view goes on to a field that a standing
                                    // message can cover.
                                    let left = self.field_left(ui.ctx());
                                    if notice_grew || (notice_height > 0.0 && left.is_some()) {
                                        keep_field_in_view(ui, whole.union(shown), left);
                                    } else if notice_height > 0.0 && shrank {
                                        // At once: the edge of a window being dragged outruns an animation.
                                        ui.style_mut().scroll_animation = egui::style::ScrollAnimation::none();
                                        keep_field_in_view(ui, shown, None);
                                    }
                                    state
                                })
                                .inner
                        });
                    // egui's `inner_rect` is the room the body may take; a body that shrinks to
                    // short content is shown at its content's height (#23917).
                    let shown =
                        if self.body_height.is_none() { scroll.inner_rect.height().min(scroll.content_size.y) } else { scroll.inner_rect.height() };
                    ui.ctx().data_mut(|d| {
                        d.insert_temp(self.id.with("body_height"), shown);
                        // Only what the room cut off: a body held to a set height or row count
                        // hides the rest by design.
                        let cap = match self.body_height {
                            Some(height) => height,
                            None => self.body_rows.map_or(f32::INFINITY, |rows| rows * t.control_height + t.space_12 * 2.0),
                        };
                        d.insert_temp(self.id.with("body_wants"), (scroll.content_size.y.min(cap) - shown).max(0.0));
                        let scrolls = scroll.content_size.y > scroll.inner_rect.height() + 0.5;
                        d.insert_temp(self.id.with("body_scrollbar"), scrolls.then_some(scroll.inner_rect));
                    });
                    // Content running on past either end of the viewport fades out into the card, so a
                    // field cut by the header or the footer reads as "scroll for more" rather than as a
                    // clipped dialog.
                    let (view, offset) = (scroll.inner_rect, scroll.state.clamped_offset().y);
                    let band = Self::body_fade().min(view.height() / 2.0);
                    let edges = [
                        (offset > 0.5 && !self.pinned_top, view.top(), view.top() + band, self.frame.fill, egui::Color32::TRANSPARENT),
                        (
                            offset + view.height() < scroll.content_size.y - 0.5,
                            view.bottom() - band,
                            view.bottom(),
                            egui::Color32::TRANSPARENT,
                            self.frame.fill,
                        ),
                    ];
                    for (more, top, bottom, top_colour, bottom_colour) in edges {
                        if more {
                            let mut mesh = egui::Mesh::default();
                            mesh.colored_vertex(egui::pos2(view.left(), top), top_colour);
                            mesh.colored_vertex(egui::pos2(view.right(), top), top_colour);
                            mesh.colored_vertex(egui::pos2(view.right(), bottom), bottom_colour);
                            mesh.colored_vertex(egui::pos2(view.left(), bottom), bottom_colour);
                            mesh.add_triangle(0, 1, 2);
                            mesh.add_triangle(0, 2, 3);
                            ui.painter().add(mesh);
                        }
                    }
                    solidcraft_ui_registry::publish_count("dialog:body:content_height", f64::from(scroll.content_size.y));
                    solidcraft_ui_registry::publish_count("dialog:body:scroll_y", f64::from(scroll.state.clamped_offset().y));
                    solidcraft_ui_registry::publish_rect("dialog:body:viewport", scroll.inner_rect);
                    scroll.inner
                })
                .inner
            };
            if let Some((key, base_width)) = self.grow_key
                && !collapsed.as_deref().copied().unwrap_or(false)
            {
                let pass = ui.ctx().cumulative_pass_nr();
                let choice = ui
                    .ctx()
                    .data(|d| d.get_temp::<(u64, f32)>(Self::choice_needed_key(key)))
                    .filter(|(seen, _)| *seen == pass)
                    .map_or(0.0, |(_, width)| width);
                let needed = if choice > 0.0 {
                    let frame_margin = self.positioned_frame(ui.ctx()).total_margin().sum().x;
                    let chrome = frame_margin * 2.0 + f32::from(t.space_12 as i8) * 2.0 + ui.spacing().scroll.allocated_width();
                    let base_row_width = (base_width - chrome).max(0.0);
                    let label = ui
                        .ctx()
                        .data(|d| d.get_temp::<(u64, f32)>(Self::label_needed_key(key)))
                        .filter(|(seen, _)| *seen == pass)
                        .map_or_else(|| super::metrics::base_label_width(base_row_width), |(_, width)| width);
                    let gap = super::metrics::base_label_gap(base_row_width);
                    let scale = ui.ctx().pixels_per_point();
                    let pixel = if scale.is_finite() && scale > 0.0 { 1.0 / scale } else { 1.0 };
                    // One physical pixel absorbs sub-pixel rounding at fractional display scales.
                    chrome + label + gap + choice + pixel
                } else {
                    0.0
                };
                ui.ctx().data_mut(|d| d.insert_temp(Self::choice_width_key(key), needed));
            }
            let notice_now = notice.map_or(0.0, |notice| self.notice(ui, room, disabled, notice));
            if (notice_now - notice_height).abs() > 0.5 {
                ui.ctx().request_discard("dialog message height");
            }
            ui.ctx().data_mut(|d| d.insert_temp(notice_key, notice_now));
            if let Some((_, paint)) = diagram {
                paint(ui);
            }
            if let Some(top) = &top {
                let action = top.finish(ui, heading.icon, heading.title, &state, valid && !state.applying);
                super::Container::finish_content(ui, self.positioned_frame(ui.ctx()));
                return (close, action);
            }
            let corners = self.positioned_frame(ui.ctx()).corner_radius;
            // The spinner sits in the footer's own row, at its side inset and on the buttons' centre
            // line, in the slot the status text leaves for it.
            let action = super::actions::footer_with_left(
                ui,
                self.ok,
                self.cancel,
                valid && !state.applying,
                super::Footer {
                    apply: heading.apply_label,
                    status: state.text.as_deref(),
                    corners: Some(corners),
                    secondary_left: pinned,
                    nothing_to_apply: pinned && (!valid || state.applying),
                    ..Default::default()
                },
                |ui| {
                    if let Some(left) = left {
                        left(ui);
                    }
                    if state.busy {
                        let (rect, _) = ui.allocate_exact_size(vec2(t.space_16, ui.available_height()), egui::Sense::hover());
                        egui::Spinner::new().size(t.space_14).paint_at(ui, rect);
                        solidcraft_ui_registry::publish_rect("dialog:footer:spinner", rect);
                        let status = state.text.as_deref().unwrap_or_else(|| solidcraft_ui_text::tr_label("Updating the preview"));
                        ui.interact(rect, ui.scope_id().with("compute_status"), egui::Sense::hover()).backing_on_hover_text(status);
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    }
                },
            );
            super::Container::finish_content(ui, self.positioned_frame(ui.ctx()));
            (close, action)
        };
        match self.grow_key {
            Some((key, base_width)) => {
                let t = Tokens::get();
                let frame_margin = self.positioned_frame(ui.ctx()).total_margin().sum().x;
                let chrome = frame_margin * 2.0 + f32::from(t.space_12 as i8) * 2.0 + ui.spacing().scroll.allocated_width();
                let base_row_width = (base_width - chrome).max(0.0);
                super::scope_grow(ui, key, base_row_width, card)
            }
            None => super::scope(ui, card),
        }
    }

    /// Palette composition retains its compact padding and whole-card scrolling on short views.
    /// Tokens: space_24 and form_footer_height; header/body/footer own their historical padding.
    pub fn palette(&self, ui: &mut Ui, bottom: f32, top: f32, mut add: impl FnMut(&mut Ui, Part)) {
        self.palette_dyn(ui, bottom, top, &mut add);
    }

    fn palette_dyn(&self, ui: &mut Ui, bottom: f32, top: f32, add: &mut dyn FnMut(&mut Ui, Part)) {
        let t = Tokens::get();
        // Dialog buttons at top (#9860): the footer row moves under the header, above the options.
        let at_top = DialogButtons::current(ui.ctx()) == DialogButtons::Top;
        ui.set_max_height((bottom - ui.cursor().top()).max(0.0));
        super::scope(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let height = (bottom - top - self.frame.total_margin().sum().y).max(0.0);
            let short = height < t.space_24 * 6.0;
            let mut contents = |ui: &mut Ui| {
                add(ui, Part::Header);
                if at_top {
                    add(ui, Part::Footer);
                }
                let footer_height = if at_top { 0.0 } else { t.form_footer_height };
                let body_height = (bottom - ui.cursor().top() - footer_height).max(0.0);
                let mut body = |ui: &mut Ui| {
                    egui::Frame::NONE.inner_margin(egui::Margin::symmetric(t.space_10 as i8, t.space_4 as i8)).show(ui, |ui| add(ui, Part::Body));
                };
                if short {
                    body(ui);
                } else {
                    let body_rect = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), body_height));
                    let scroll = ui
                        .scope_builder(egui::UiBuilder::new().max_rect(body_rect), |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("sc_palette_options")
                                .max_height(body_height)
                                .min_scrolled_height(0.0)
                                .auto_shrink([false, true])
                                .show(ui, body)
                        })
                        .inner;
                    solidcraft_ui_registry::publish_rect("sketch_palette:options", scroll.inner_rect);
                }
                if !at_top {
                    add(ui, Part::Footer);
                }
            };
            if short {
                let scroll = egui::ScrollArea::vertical()
                    .id_salt("sc_palette_content")
                    .max_height(height)
                    .min_scrolled_height(0.0)
                    .auto_shrink([false, true])
                    .show(ui, contents);
                solidcraft_ui_registry::publish_rect("sketch_palette:options", scroll.inner_rect);
            } else {
                contents(ui);
            }
            super::Container::finish_content(ui, self.positioned_frame(ui.ctx()));
        });
    }
}

/// System window built on Panel's shared floating card: 40 pt header, bounded content,
/// optional page list, and a footer with a left slot. Existing IDs and editor policies
/// survive the migration. All geometry and colours derive from Tokens.
pub struct Window<'a> {
    id: egui::Id,
    icon: &'a str,
    title: &'a str,
    anchor: Option<(egui::Align2, egui::Vec2)>,
    placed: Option<(egui::Align2, egui::Pos2)>,
    ok: &'a str,
    cancel: &'a str,
    apply: Option<&'a str>,
    nothing_to_apply: bool,
    enter_submits: bool,
    escape_closes: bool,
    closeable: bool,
    width: f32,
    body_padding: bool,
    page_rows: f32,
    page_padding: egui::Margin,
    page_chrome: bool,
    left_slot: bool,
    wrap_actions: bool,
    page_header_in_titlebar: bool,
    takes_keyboard: bool,
}

impl<'a> Window<'a> {
    /// A card with OK and Cancel, centred and movable.
    pub fn new(id: egui::Id, icon: &'a str, title: &'a str) -> Self {
        Self {
            id,
            icon,
            title,
            anchor: None,
            placed: None,
            ok: "OK",
            cancel: "Cancel",
            apply: None,
            nothing_to_apply: false,
            enter_submits: true,
            escape_closes: true,
            closeable: true,
            width: Tokens::get().form_card_width * 1.5,
            body_padding: true,
            page_rows: 16.0,
            page_padding: egui::Margin::same(Tokens::get().space_16 as i8),
            page_chrome: false,
            left_slot: false,
            wrap_actions: false,
            page_header_in_titlebar: false,
            takes_keyboard: true,
        }
    }

    /// A window that appears on its own (an offer after a file opens, a status card) leaves the
    /// view its keys when it opens; a press on it still takes them (#33290).
    pub fn leave_keys_to_view(mut self) -> Self {
        self.takes_keyboard = false;
        self
    }

    /// Pin the card at `align` of the screen, `offset` away (it then no longer moves).
    pub fn anchor(mut self, align: egui::Align2, offset: egui::Vec2) -> Self {
        self.anchor = Some((align, offset));
        self
    }

    /// Start with `pivot` of the card at `pos`; the card can then be moved.
    pub fn placed(mut self, pivot: egui::Align2, pos: egui::Pos2) -> Self {
        self.placed = Some((pivot, pos));
        self
    }

    /// The primary and closing actions, and an optional third one between them. An empty `ok`
    /// leaves the primary action out.
    pub fn actions(mut self, ok: &'a str, cancel: &'a str, apply: Option<&'a str>) -> Self {
        (self.ok, self.cancel, self.apply) = (ok, cancel, apply);
        self
    }

    /// Stack the footer actions if their labels do not fit in a row. Windows with a separate
    /// pinned left slot retain the single-row footer.
    pub fn wrap_actions(mut self) -> Self {
        self.wrap_actions = true;
        self
    }

    /// Whether the third action has anything to do: for an Apply that keeps the window open,
    /// whether anything changed since it opened or since the last Apply (#8561). Without it
    /// the action is disabled for the pointer, the keyboard and accessibility.
    pub fn apply_enabled(mut self, enabled: bool) -> Self {
        self.nothing_to_apply = !enabled;
        self
    }

    /// A card of editable fields: Enter belongs to the fields and never submits (confirmations
    /// let Enter give the primary action when nothing has focus).
    pub fn fields(mut self) -> Self {
        self.enter_submits = false;
        self
    }

    /// Esc does not close the card (the header's close and the closing action still do): for a
    /// card holding a long text the user is editing, where Esc must not discard the work.
    pub fn keep_open_on_escape(mut self) -> Self {
        self.escape_closes = false;
        self
    }

    /// `cards` times the card width instead of one and a half, for wide footers.
    pub fn cards(mut self, cards: f32) -> Self {
        if cards.is_finite() && cards > 0.0 {
            self.width = Tokens::get().form_card_width * cards.min(16.0);
        }
        self
    }

    /// Maximum page-body height in control rows, still bounded by the viewport.
    pub fn page_rows(mut self, rows: f32) -> Self {
        if rows.is_finite() {
            self.page_rows = rows.clamp(1.0, 32.0);
        }
        self
    }

    /// Content inset for a page-based window, independent of its navigation rail.
    pub fn page_padding(mut self, padding: egui::Margin) -> Self {
        self.page_padding =
            egui::Margin { left: padding.left.max(0), right: padding.right.max(0), top: padding.top.max(0), bottom: padding.bottom.max(0) };
        self
    }

    /// Place the existing page-header callback beside the title; other windows retain their body header.
    pub fn page_header_in_titlebar(mut self) -> Self {
        self.page_header_in_titlebar = true;
        self
    }

    /// A required choice, such as web recovery, has no dismiss action. Existing data remains
    /// pending until the body explicitly handles a choice.
    pub fn required(mut self) -> Self {
        self.closeable = false;
        self.escape_closes = false;
        self
    }

    #[inline(never)]
    fn show_dyn(self, ctx: &egui::Context, valid: bool, body: &mut dyn FnMut(&mut Ui)) -> (bool, super::Action) {
        self.surface_dyn(ctx, false, &mut |ui| self.content_dyn(ui, valid, body, &mut |_| {}))
    }

    #[inline(never)]
    fn show_with_left_dyn(
        mut self,
        ctx: &egui::Context,
        valid: bool,
        body: &mut dyn FnMut(&mut Ui),
        left: &mut dyn FnMut(&mut Ui),
    ) -> (bool, super::Action) {
        self.left_slot = true;
        self.surface_dyn(ctx, false, &mut |ui| self.content_dyn(ui, valid, body, left))
    }

    #[inline(never)]
    fn prep_show_body(self) -> Self {
        self.fields().actions("", "", None)
    }

    #[inline(never)]
    fn prep_show_passive_body(mut self) -> Self {
        self.closeable = false;
        // No footer handles either key, so leave both in the shared input queue.
        self.enter_submits = true;
        self.escape_closes = true;
        self.leave_keys_to_view().actions("", "", None)
    }

    /// A standard closable window for platform content and reports. Uses the same header,
    /// bounded scrolling body and fixed outer chrome as every other system window.
    /// Returns whether the shared header's close action was clicked.
    #[inline]
    pub fn show_body(self, ctx: &egui::Context, body: impl FnOnce(&mut Ui)) -> bool {
        let mut body = Some(body);
        self.prep_show_body()
            .show_dyn(ctx, true, &mut |ui| {
                if let Some(body) = body.take() {
                    body(ui);
                }
            })
            .0
    }

    /// Show a temporary status window with no header dismissal or dialog shortcuts.
    #[inline]
    pub fn show_passive_body(self, ctx: &egui::Context, body: impl FnOnce(&mut Ui)) {
        let mut body = Some(body);
        self.prep_show_passive_body().show_dyn(ctx, true, &mut |ui| {
            if let Some(body) = body.take() {
                body(ui);
            }
        });
    }

    /// Draw shared header, content and optional footer, retaining the caller's IDs.
    #[inline]
    pub fn show(self, ctx: &egui::Context, valid: bool, body: impl FnOnce(&mut Ui)) -> (bool, super::Action) {
        let mut body = Some(body);
        self.show_dyn(ctx, valid, &mut |ui| {
            if let Some(body) = body.take() {
                body(ui);
            }
        })
    }

    /// A pinned left action slot, independent of the right-aligned footer buttons.
    #[inline]
    pub fn show_with_left(self, ctx: &egui::Context, valid: bool, body: impl FnOnce(&mut Ui), left: impl FnOnce(&mut Ui)) -> (bool, super::Action) {
        let mut body = Some(body);
        let mut left = Some(left);
        self.show_with_left_dyn(
            ctx,
            valid,
            &mut |ui| {
                if let Some(body) = body.take() {
                    body(ui);
                }
            },
            &mut |ui| {
                if let Some(left) = left.take() {
                    left(ui);
                }
            },
        )
    }

    #[inline]
    pub fn content(&self, ui: &mut Ui, valid: bool, body: impl FnOnce(&mut Ui), left: impl FnOnce(&mut Ui)) -> (bool, super::Action) {
        let mut body = Some(body);
        let mut left = Some(left);
        self.content_dyn(
            ui,
            valid,
            &mut |ui| {
                if let Some(body) = body.take() {
                    body(ui);
                }
            },
            &mut |ui| {
                if let Some(left) = left.take() {
                    left(ui);
                }
            },
        )
    }

    fn content_dyn(&self, ui: &mut Ui, valid: bool, body: &mut dyn FnMut(&mut Ui), left: &mut dyn FnMut(&mut Ui)) -> (bool, super::Action) {
        super::scope(ui, |ui| {
            let t = Tokens::get();
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut close = false;
            if !self.page_header_in_titlebar {
                header_impl(ui, (self.icon, self.page_chrome.then_some(t.form_primary)), self.title, None, self.closeable, || close = true);
            }
            let stacked_height = if self.wrap_actions && !self.left_slot {
                super::actions::stacked_footer_height(ui, self.ok, self.cancel, self.apply, valid)
            } else {
                None
            };
            let footer_height = stacked_height.unwrap_or(t.form_footer_height);
            egui::Frame::NONE.inner_margin(if self.body_padding { t.space_12 } else { 0.0 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = t.form_gap_y;
                if self.body_padding {
                    let height = (dimension(ui.ctx().content_rect().height()) - t.form_header_height - footer_height - t.space_24 * 2.0).max(0.0);
                    // Offer the body all the room the screen leaves, not just the height the card
                    // had last frame: a card first laid out on a tiny page (a browser canvas not
                    // sized yet) would otherwise keep a body of no height, its buttons hidden (#9472).
                    egui::ScrollArea::vertical()
                        .id_salt("window_body")
                        .max_height(height)
                        .min_scrolled_height(height)
                        .auto_shrink([false, true])
                        .show(ui, body);
                } else {
                    body(ui);
                }
            });
            if !self.enter_submits {
                ui.ctx().input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
            }
            if !self.escape_closes {
                ui.ctx().input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
            }
            let action = if self.ok.is_empty() && self.cancel.is_empty() && self.apply.is_none() && !self.left_slot {
                super::Action::None
            } else {
                super::actions::draw_footer(
                    ui,
                    self.ok,
                    self.cancel,
                    valid,
                    super::Footer { apply: self.apply, nothing_to_apply: self.nothing_to_apply, ..Default::default() },
                    stacked_height,
                    left,
                )
            };
            (close, action)
        })
    }

    /// Declarative page navigation: the kit owns geometry, selection and page scrolling.
    /// Preferences uses [`Self::show_pages_with_header`]; this entry is what the page-list tests call.
    #[cfg(any(test, feature = "test-support"))]
    pub fn show_pages<S>(
        self,
        ctx: &egui::Context,
        selected: &mut usize,
        pages: &[WindowPage<'_, S>],
        state: &mut S,
        left: impl FnOnce(&mut Ui),
    ) -> (bool, super::Action) {
        self.show_pages_inner(ctx, selected, pages, state, None, left)
    }

    /// Page navigation with a strip above the page body (Preferences search) and a hook for a
    /// page tab's click. The fold is the frame's: the title bar draws the fold button, and while
    /// the window is folded it is collapsed to its title bar (the search, the page list, the
    /// pages and the footer stay hidden) — see [`Self::unfold`]. The button needs
    /// [`Self::page_header_in_titlebar`], whose title bar the page header shares.
    pub fn show_pages_with_header<S>(
        self,
        ctx: &egui::Context,
        selected: &mut usize,
        pages: &[WindowPage<'_, S>],
        state: &mut S,
        hooks: &PageListHooks<'_, S>,
        left: impl FnOnce(&mut Ui),
    ) -> (bool, super::Action) {
        self.show_pages_inner(ctx, selected, pages, state, Some(hooks), left)
    }

    fn show_pages_inner<S>(
        mut self,
        ctx: &egui::Context,
        selected: &mut usize,
        pages: &[WindowPage<'_, S>],
        state: &mut S,
        hooks: Option<&PageListHooks<'_, S>>,
        left: impl FnOnce(&mut Ui),
    ) -> (bool, super::Action) {
        self.body_padding = false;
        self.page_chrome = true;
        let rows = self.page_rows;
        let padding = self.page_padding;
        let in_titlebar = self.page_header_in_titlebar;
        let (icon, title, closeable) = (self.icon, self.title, self.closeable);
        let header = hooks.map(|hooks| hooks.header);
        let header_closed = std::cell::Cell::new(false);
        // The fold is the frame's, not a caller's: the button lives in the shared title bar and
        // the flag is remembered per window in egui's memory, so every window drawn through this
        // frame folds the same way and the caller passes nothing. Without the shared title bar
        // there is no button to expand with, so the fold waits.
        let id = self.id;
        let mut folded = in_titlebar && ctx.data(|d| d.get_temp::<bool>(id.with("folded")).unwrap_or(false));
        let was_folded = folded;
        let fold = if in_titlebar { Some(&mut folded) } else { None };
        let result = if fold.as_deref().copied().unwrap_or(false) {
            // Collapsed to its title bar: the search, the page list, the pages and the footer
            // stay hidden until the fold expands the window again.
            self.actions("", "", None).show(ctx, true, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if header_actions(ui, (icon, Some(Tokens::get().form_primary)), title, fold, closeable, None, false) {
                    header_closed.set(true);
                }
            })
        } else {
            self.show_with_left(
                ctx,
                true,
                |ui| {
                    if in_titlebar {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let mut accessory = |ui: &mut Ui| {
                            if let Some(header) = header {
                                header(ui, state);
                            }
                        };
                        if header_actions(
                            ui,
                            (icon, Some(Tokens::get().form_primary)),
                            title,
                            fold,
                            closeable,
                            Some((Tokens::get().space_24 * 9.0 + Tokens::get().space_14, &mut accessory)),
                            true,
                        ) {
                            header_closed.set(true);
                        }
                    }
                    page_list_sized(ui, selected, pages, state, rows, padding, if in_titlebar { None } else { header }, hooks, header.is_some());
                },
                left,
            )
        };
        if folded != was_folded {
            ctx.data_mut(|d| d.insert_temp(id.with("folded"), folded));
        }
        (result.0 || header_closed.get(), result.1)
    }

    /// Unfold the window with this Id again: a page opened programmatically (the control
    /// channel, a search result) and a window opened again show their pages, not their bar. The
    /// fold is the frame's, so a host asks the frame instead of carrying a flag.
    pub fn unfold(ctx: &egui::Context, id: egui::Id) {
        ctx.data_mut(|d| d.insert_temp(id.with("folded"), false));
    }

    /// The same bounded card frame, either movable or an input-blocking modal.
    pub(super) fn surface(&self, ctx: &egui::Context, modal: bool, add: impl FnOnce(&mut Ui) -> (bool, super::Action)) -> (bool, super::Action) {
        let mut add = Some(add);
        self.surface_dyn(ctx, modal, &mut |ui| add.take().map_or((false, super::Action::None), |f| f(ui)))
    }

    fn surface_dyn(&self, ctx: &egui::Context, modal: bool, add: &mut dyn FnMut(&mut Ui) -> (bool, super::Action)) -> (bool, super::Action) {
        let frame = if self.page_chrome {
            // A system window covers what is behind it, like every other window (#9078).
            super::navigation_popup_frame().inner_margin(0).fill(Tokens::get().dialog_body)
        } else {
            Panel::card_frame(ctx)
        };
        let inner_width = (self.width.min(dimension(ctx.content_rect().width())) - frame.total_margin().sum().x).max(0.0);
        if modal {
            let shown = super::Container::new(ctx, super::Surface::Window)
                .modal(self.id)
                .backdrop_color(Tokens::get().tab_on_fill_dark.gamma_multiply(0.35))
                .frame(frame)
                .show(ctx, |ui| {
                    ui.set_width(inner_width);
                    let result = add(ui);
                    super::Container::finish_content(ui, frame);
                    result
                });
            solidcraft_ui_registry::publish_rect("dialog:window", shown.response.rect);
            return shown.inner;
        }
        let window = super::Container::new(ctx, super::Surface::Window)
            .window(self.title)
            .id(self.id)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .min_width(inner_width)
            .max_width(inner_width)
            .default_width(inner_width)
            .scroll(false)
            .frame(frame)
            .fade_in(false)
            .fade_out(false);
        let window = match (self.anchor, self.placed) {
            (Some((align, offset)), _) => window.anchor(align, offset),
            (None, Some((pivot, pos))) => window.pivot(pivot).default_pos(pos),
            (None, None) => window.pivot(egui::Align2::CENTER_CENTER).default_pos(ctx.content_rect().center() - vec2(0.0, row_height() * 2.5)),
        };
        // egui remembers a Window's position as its pivot point, and the opening placement
        // centres that pivot, so the frame after a size change — the title bar's fold — would
        // slide the card to keep the old centre: the folded bar jumps to the middle of where
        // the window was. The card lays out from the top-left it already had, so re-anchor the
        // remembered pivot to that corner, the way a LEFT_TOP-pivoted window behaves.
        let before = if self.anchor.is_none() { egui::containers::AreaState::load(ctx, self.id) } else { None };
        let shown = super::container::FeatureWindow::new(window, self.id, frame).show(ctx, |ui| {
            let result = add(ui);
            super::Container::finish_content(ui, frame);
            result
        });
        if let Some(shown) = &shown {
            solidcraft_ui_registry::publish_rect("dialog:window", shown.response.rect);
            self.track_keyboard(ctx, shown.response.layer_id);
            if let Some(before) = before.filter(|state| state.pivot_pos.is_some() && state.size.is_some())
                && let Some(mut state) = egui::containers::AreaState::load(ctx, self.id)
            {
                // Area::begin constrained the window and snapped its corner to a pixel.
                // Area::end kept that pivot but replaced the size. Recover the painted
                // corner with the previous size so a resize keeps the snap (#33158).
                let drawn = egui::containers::AreaState { size: before.size, ..state };
                state.set_left_top_pos(drawn.left_top_pos());
                let layer = shown.response.layer_id;
                ctx.memory_mut(|mem| mem.areas_mut().set_state(layer, state));
            }
        }
        shown.and_then(|r| r.inner).unwrap_or((false, super::Action::None))
    }

    /// Whether a system window has the keyboard of the OS window being drawn (#33290): one that just
    /// opened or was clicked last, shown this frame or the one before (the view's keys may run
    /// before it draws).
    pub fn holds_keyboard(ctx: &egui::Context) -> bool {
        let frame = ctx.cumulative_frame_nr();
        ctx.data(|d| d.get_temp::<KeyboardOwner>(keyboard_owner_key(ctx.viewport_id()))).is_some_and(|owner| owner.frame + 1 >= frame)
    }

    /// A window takes the keyboard when it opens or is pressed; a press on a panel or the view
    /// behind it (egui's background layers) gives the keys back.
    fn track_keyboard(&self, ctx: &egui::Context, layer: egui::LayerId) {
        let frame = ctx.cumulative_frame_nr();
        let seen = self.id.with("sc_keyboard_seen");
        let opened = ctx.data(|d| d.get_temp::<u64>(seen)).is_none_or(|last| last + 1 < frame);
        // egui forgets `press_origin` when the release comes in the same frame (a quick tap), so
        // the press event's own position is the one to read.
        let pressed = ctx.input(|i| {
            i.events.iter().find_map(|event| match event {
                egui::Event::PointerButton { pos, pressed: true, .. } => Some(*pos),
                _ => None,
            })
        });
        let pressed_layer = pressed.and_then(|at| ctx.layer_id_at(at));
        let key = keyboard_owner_key(ctx.viewport_id());
        ctx.data_mut(|d| {
            d.insert_temp(seen, frame);
            let mine = d.get_temp::<KeyboardOwner>(key).is_some_and(|owner| owner.id == self.id);
            if (opened && self.takes_keyboard) || pressed_layer == Some(layer) {
                d.insert_temp(key, KeyboardOwner { id: self.id, frame });
            } else if mine && pressed.is_some() && pressed_layer.is_none_or(|l| l.order == egui::Order::Background) {
                d.remove::<KeyboardOwner>(key);
            } else if mine {
                d.insert_temp(key, KeyboardOwner { id: self.id, frame });
            }
        });
    }
}

/// The system window that has the keyboard, and the last frame it was shown.
#[derive(Clone, Copy)]
struct KeyboardOwner {
    id: egui::Id,
    frame: u64,
}

/// Each OS window has its own keyboard owner: Preferences open in the main window leaves the keys
/// of a panel or view in a window of its own alone.
fn keyboard_owner_key(viewport: egui::ViewportId) -> egui::Id {
    egui::Id::unique(("sc_window_keyboard_owner", viewport))
}

/// A page's icon, translated label key, stable handle and draw callback.
pub struct WindowPage<'a, S> {
    pub icon: super::Icon<'a>,
    pub label: &'a str,
    pub group: Option<&'a str>,
    pub handle: &'a str,
    pub scroll: bool,
    pub draw: &'a dyn Fn(&mut Ui, &mut S),
}

/// What a page list draws besides its pages: a strip above the page body (Preferences search),
/// what runs when a page tab is clicked (with that page's index, before it is drawn), and a block
/// pinned under the list with its height.
pub struct PageListHooks<'a, S> {
    pub header: &'a dyn Fn(&mut Ui, &mut S),
    pub on_select: &'a dyn Fn(&mut S, usize),
    pub sidebar_footer: Option<(f32, &'a dyn Fn(&mut Ui, &mut S))>,
}

#[cfg(any(test, feature = "test-support"))]
pub fn page_list<S>(ui: &mut Ui, selected: &mut usize, pages: &[WindowPage<'_, S>], state: &mut S) {
    page_list_sized(ui, selected, pages, state, 16.0, egui::Margin::same(Tokens::get().space_16 as i8), None, None, false);
}

fn page_list_sized<S>(
    ui: &mut Ui,
    selected: &mut usize,
    pages: &[WindowPage<'_, S>],
    state: &mut S,
    rows: f32,
    padding: egui::Margin,
    header: Option<&dyn Fn(&mut Ui, &mut S)>,
    hooks: Option<&PageListHooks<'_, S>>,
    search_scroll: bool,
) {
    let on_select = hooks.map(|hooks| hooks.on_select);
    let sidebar_footer = hooks.and_then(|hooks| hooks.sidebar_footer);
    let t = Tokens::get();
    // The search strip, the gap under it, and the following item spacing sit above the page.
    // They must not eat the rows the page already had, or the graphics checkboxes fall out of view.
    let header_band = if header.is_some() { t.control_height + t.form_gap_y + t.space_8 } else { 0.0 };
    // The window grows to show its whole page list when the screen has room, so opening a page low
    // in the list never scrolls the ones at the top out of reach. Each row and group heading is as
    // the list below allocates it, with the item gap after it.
    let list_needs = pages
        .iter()
        .map(|page| t.control_height + t.space_4 + t.space_2 + if page.group.is_some() { t.space_8 + t.space_24 + t.space_2 } else { 0.0 })
        .sum::<f32>()
        + t.space_6
        + if sidebar_footer.is_some() { t.space_10 } else { t.space_6 }
        + sidebar_footer.map_or(0.0, |(height, _)| dimension(height));
    let height = (dimension(ui.ctx().content_rect().height()) - t.form_header_height - t.form_footer_height - t.space_24 * 3.0)
        .clamp(0.0, (t.control_height * rows + header_band).max(list_needs));
    let (body, _) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), height), egui::Sense::hover());
    let width = if body.width() + 2.0 * super::NAV_BORDER < WINDOW_PAGES_NARROW_AT {
        WINDOW_PAGES_NARROW_WIDTH
    } else {
        t.form_label_width * 2.0 + t.space_24 * 2.0
    }
    .min(body.width());
    let nav = egui::Rect::from_min_size(body.min, vec2(width, body.height()));
    ui.painter().rect_filled(nav, 0.0, t.dialog_footer);
    t.secondary_vline(ui.painter(), nav.right(), nav.y_range(), t.dialog_rule);
    solidcraft_ui_registry::publish_rect("dialog:pages", nav);
    *selected = (*selected).min(pages.len().saturating_sub(1));
    let nav_inner = if sidebar_footer.is_some() {
        egui::Rect::from_min_max(nav.min + vec2(t.space_8, t.space_6), nav.max - vec2(t.space_8, t.space_10))
    } else {
        nav.shrink2(vec2(t.space_8, t.space_6))
    };
    let footer_height = sidebar_footer.map_or(0.0, |(height, _)| dimension(height).min(nav_inner.height()));
    let list = egui::Rect::from_min_max(nav_inner.min, egui::pos2(nav_inner.right(), nav_inner.bottom() - footer_height));
    ui.scope_builder(egui::UiBuilder::new().max_rect(list), |ui| {
        ui.set_clip_rect(ui.clip_rect().intersect(nav));
        ui.spacing_mut().item_spacing.y = t.space_2;
        let selection_id = ui.scope_id().with("page_selection");
        let changed = ui.data_mut(|data| {
            let previous = data.get_temp::<usize>(selection_id);
            data.insert_temp(selection_id, *selected);
            previous != Some(*selected)
        });
        egui::ScrollArea::vertical().id_salt("window_pages").max_height(list.height()).show(ui, |ui| {
            for (index, page) in pages.iter().enumerate() {
                if let Some(group) = page.group {
                    ui.add_space(t.space_8);
                    let (rect, _) = ui.allocate_exact_size(vec2(dimension(ui.available_width()), t.space_24), egui::Sense::hover());
                    let rect = rect.shrink2(vec2(t.space_10, 0.0));
                    paint_text(
                        ui,
                        rect,
                        &solidcraft_ui_text::tr_by_id(group).to_uppercase(),
                        crate::type_face::semibold(t.font_small),
                        t.form_dim,
                        true,
                    );
                }
                let label = solidcraft_ui_text::tr_by_id(page.label);
                let (rect, response) =
                    ui.allocate_exact_size(vec2(dimension(ui.available_width()), t.control_height + t.space_4), egui::Sense::click());
                if response.clicked() {
                    *selected = index;
                    if let Some(on_select) = on_select {
                        on_select(state, index);
                    }
                }
                let on = *selected == index;
                if on && changed && sidebar_footer.is_some() && !list.contains_rect(rect) {
                    response.scroll_to_me(Some(egui::Align::Center));
                }
                if on || response.hovered() || response.has_focus() {
                    ui.painter().rect_filled(rect, t.control_radius, if on { t.selected_bg } else { t.hover });
                }
                // On SolidCraft 95 and CGA the primary colour is the selected fill: the selection ink reads instead.
                let ink = if on { super::layout::selection_ink(&t) } else { t.form_ink };
                let icon =
                    egui::Rect::from_center_size(egui::pos2(rect.left() + t.space_10 + t.space_8, rect.center().y), vec2(t.space_16, t.space_16));
                match page.icon {
                    super::Icon::Kit(name) => crate::icons::paint_ink(ui.painter(), icon, name, if on { ink } else { t.form_dim }),
                    host => host.paint(ui.painter(), icon, 1.0),
                }
                let text_rect = egui::Rect::from_min_max(egui::pos2(icon.right() + super::NAV_ROW_GAP, rect.top()), rect.right_bottom());
                paint_text(
                    ui,
                    text_rect,
                    label,
                    if on { crate::type_face::semibold(t.font_label) } else { egui::FontId::proportional(t.font_label) },
                    ink,
                    false,
                );
                response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), on, label));
                if response.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                solidcraft_ui_registry::publish_target(page.handle, rect);
                response.backing_on_hover_text(label);
            }
        });
    });
    if let Some((_, footer)) = sidebar_footer {
        let rect = egui::Rect::from_min_max(egui::pos2(nav_inner.left(), list.bottom()), nav_inner.max);
        ui.scope_builder(egui::UiBuilder::new().id_salt("pages_footer").max_rect(rect), |ui| {
            ui.set_clip_rect(ui.clip_rect().intersect(rect));
            footer(ui, state);
        });
        solidcraft_ui_registry::publish_rect("dialog:pages_footer", rect);
    }
    let content = egui::Rect::from_min_max(egui::pos2(nav.right(), body.top()), body.max);
    let padding = egui::epaint::MarginF32 {
        left: padding.leftf().min(content.width() / 2.0),
        right: padding.rightf().min(content.width() / 2.0),
        top: padding.topf().min(content.height() / 2.0),
        bottom: padding.bottomf().min(content.height() / 2.0),
    };
    let content = content - padding;
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(content)
            .ui_stack_info(egui::UiStackInfo::default().with_tag_value(super::preferences::PAGE_SCROLL_GUTTER, padding.right)),
        |ui| {
            let clip = egui::Rect::from_min_max(content.min, egui::pos2(body.right(), content.bottom()));
            ui.set_clip_rect(ui.clip_rect().intersect(clip));
            ui.spacing_mut().item_spacing.y = t.form_gap_y;
            if let Some(header) = header {
                header(ui, state);
            }
            let force_scroll = search_scroll && super::settings_search::force_scroll(ui.ctx());
            if let Some(page) = pages.get(*selected) {
                if page.scroll || force_scroll {
                    let scroll = super::settings_scroll(ui, ("sc_prefs_page", *selected), |ui| (page.draw)(ui, state));
                    solidcraft_ui_registry::publish_rect("dialog:page_body", scroll.inner_rect);
                } else {
                    (page.draw)(ui, state);
                    solidcraft_ui_registry::publish_rect("dialog:page_body", content);
                }
            }
        },
    );
}

#[cfg(test)]
#[path = "panel_tests.rs"]
mod tests;
