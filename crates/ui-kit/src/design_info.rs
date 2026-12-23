//! Design Info: a button at the end of a toolbar row that opens into a search field, with a
//! grouped tree of what a text can show (design properties, drawing and sheet values, parameters)
//! dropping from it. A pick gives the caller its token to insert. The title block's window uses it.
//!
//! The caller supplies the items ([`InfoItem`]: group, token, value), so the kit never reads a
//! design. Groups show in the order their first item comes.
//!
//! Closed, it is a button ("Design Info") as wide as [`CLOSED_WIDTH`]. A click eases it open
//! leftward from its right edge into the room the row leaves it, at most [`OPEN_WIDTH`], so it never
//! covers the tool before it: place it at the end of a right-to-left row, after the row's tools.
//! Nothing it draws open takes layout room, so the row and the window round it never grow.
//!
//! Open, the field has the keyboard: typing filters the tree by token or value, and the count says
//! how many of all are shown. Up and Down move a highlight through the rows shown, Enter picks it,
//! or the first row shown when none is highlighted. A pick, Escape, or a click outside the field and
//! the tree closes it. Open, it takes Escape, so Escape closes Design Info and not the window round
//! it; its open state is also an egui popup, so a window's Escape check sees it, and opening another
//! popup (a dropdown) closes it. The tree stays above a floor, the window body's bottom edge unless
//! the caller gives one, and scrolls past it.
//!
//! [`DesignInfo::icon`] is for a row with no room for a field: closed it is a search icon as wide as the
//! row's other buttons, and open its field drops under it, the tree under the field.
//!
//! Handles, for tests and scenarios: `<name>` (the closed button's slot), and while open
//! `<name>:search`, `<name>:tree`, `<name>:row:<i>` (`i`: the item's index in the caller's list) and
//! the row Up and Down have reached, `<name>:highlight`. Counts: `<name>:shown`, `<name>:total`.

use crate::BackingTooltipExt as _;
use egui::{Ui, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_registry as registry;

/// The closed button's width.
pub const CLOSED_WIDTH: f32 = 118.0;
/// The most the field opens to.
pub const OPEN_WIDTH: f32 = 300.0;
/// The tree's least width: on a narrow row it is wider than the field, its right edge on the field's.
const TREE_MIN_WIDTH: f32 = 260.0;
/// A row's height in the tree: every row is one line, cut to the tree's width and whole in its tooltip.
const ROW_HEIGHT: f32 = 24.0;
/// The least height the tree's list keeps, however near its floor.
const MIN_LIST_HEIGHT: f32 = 80.0;
/// How long the field takes to open, in seconds.
const OPEN_TIME: f32 = 0.18;

/// One thing Design Info offers: its `group` (a heading in the tree), the `token` a pick inserts,
/// and its current `value`, shown beside the token. The caller's words, already translated.
#[derive(Clone, Copy, Debug)]
pub struct InfoItem<'a> {
    pub group: &'a str,
    pub token: &'a str,
    pub value: &'a str,
}

/// What Design Info keeps between frames.
#[derive(Clone, Default)]
struct State {
    open: bool,
    query: String,
    /// The field takes the keyboard on its first open frame.
    focus: bool,
    /// The highlighted row, as an index into the items.
    cursor: Option<usize>,
    /// The rows the tree showed last frame, in order: what Up, Down and Enter move through.
    shown: Vec<usize>,
}

/// A Design Info button (the module's notes).
pub struct DesignInfo<'a> {
    name: &'a str,
    items: &'a [InfoItem<'a>],
    floor: Option<f32>,
    icon: bool,
}

impl<'a> DesignInfo<'a> {
    /// Design Info named `name` (its id and its handles' prefix) offering `items`.
    pub fn new(name: &'a str, items: &'a [InfoItem<'a>]) -> Self {
        Self { name, items, floor: None, icon: false }
    }

    /// The line the tree stays above (screen). Without one, the bottom of the ui's clip rect.
    pub fn floor(mut self, floor: f32) -> Self {
        self.floor = Some(floor);
        self
    }

    /// A search icon that drops its field under itself (the module's notes).
    pub fn icon(mut self) -> Self {
        self.icon = true;
        self
    }

    /// Draw it. Gives the token picked this frame, if any.
    pub fn show(self, ui: &mut Ui) -> Option<String> {
        let items = self.items;
        self.pick(ui).and_then(|at| items.get(at)).map(|item| item.token.to_owned())
    }

    /// [`Self::show`] giving the picked item's index, for a caller whose items may share a token.
    pub fn pick(self, ui: &mut Ui) -> Option<usize> {
        let t = Tokens::get();
        let name = self.name;
        let id = ui.make_persistent_id(("design_info", name));
        let popup_id = id.with("popup");
        let mut state: State = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        // Another popup opened since last frame (egui keeps one at a time): Design Info closes.
        if state.open && !egui::Popup::is_id_open(ui.ctx(), popup_id) {
            state = State::default();
        }
        let floor = self.floor.unwrap_or(ui.clip_rect().bottom()).min(ui.clip_rect().bottom());
        // The room the row leaves it, its own slot included, read before the slot takes it.
        let height = t.control_height;
        let closed_width = if self.icon { height } else { CLOSED_WIDTH };
        let open_width = if self.icon { OPEN_WIDTH.min(ui.clip_rect().width()) } else { ui.available_width().clamp(CLOSED_WIDTH, OPEN_WIDTH) };
        let (slot, button) = ui.allocate_exact_size(vec2(closed_width, height), egui::Sense::click());
        registry::publish_target(name, slot);
        if self.icon {
            let lit = state.open || button.hovered();
            if lit {
                ui.painter().rect(slot, t.space_4, t.accent.gamma_multiply(0.12), egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
            }
            crate::icons::paint_icon(ui.painter(), egui::Rect::from_center_size(slot.center(), vec2(t.space_16, t.space_16)), "zoom", 1.0);
        }

        if !state.open {
            // Closing is at once; only opening eases.
            ui.ctx().animate_bool_with_time(id.with("open"), false, 0.0);
            let label = solidcraft_ui_text::tr_by_id("design_info.button");
            button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
            if !self.icon {
                let radius = crate::CommandSearch::field_radius(0.0, false);
                let (fill, ring) = if button.hovered() { (t.accent.gamma_multiply(0.12), t.accent) } else { (t.input_fill(), t.control_border) };
                ui.painter().rect(slot, radius, fill, egui::Stroke::new(1.0, ring), egui::StrokeKind::Inside);
                let icon = egui::Rect::from_center_size(slot.left_center() + vec2(t.space_8 + t.space_16 / 2.0, 0.0), vec2(t.space_16, t.space_16));
                crate::icons::paint_icon(ui.painter(), icon, "zoom", 1.0);
                let text = egui::Rect::from_min_max(egui::pos2(icon.right() + t.space_4, slot.top()), slot.max);
                ui.painter().with_clip_rect(text).text(
                    text.left_center(),
                    egui::Align2::LEFT_CENTER,
                    label,
                    egui::FontId::proportional(t.font_button),
                    ui.visuals().text_color(),
                );
            }
            if button.backing_on_hover_text(solidcraft_ui_text::tr_by_id("design_info.hover")).clicked() {
                state = State { open: true, focus: true, ..State::default() };
                egui::Popup::open_id(ui.ctx(), popup_id);
            }
            ui.data_mut(|d| d.insert_temp(id, state));
            return None;
        }

        // Open: the keys the tree answers are taken before the field sees them.
        let (escape, up, down, enter) = ui.input_mut(|input| {
            let mut take = |key| input.consume_key(egui::Modifiers::NONE, key);
            (take(egui::Key::Escape), take(egui::Key::ArrowUp), take(egui::Key::ArrowDown), take(egui::Key::Enter))
        });
        let mut close = escape;
        let mut picked = None;
        if let Some(last) = state.shown.len().checked_sub(1) {
            let at = state.cursor.and_then(|item| state.shown.iter().position(|&s| s == item));
            let moved_to = match (up, down) {
                (false, true) => Some(at.map_or(0, |at| (at + 1).min(last))),
                (true, false) => Some(at.map_or(last, |at| at.saturating_sub(1))),
                _ => at,
            };
            state.cursor = moved_to.map(|at| state.shown[at]);
            if enter {
                picked = state.cursor.or(state.shown.first().copied());
            }
        }
        let moved = up || down;

        let progress = ui.ctx().animate_bool_with_time(id.with("open"), true, OPEN_TIME);
        let width = egui::lerp(closed_width..=open_width, progress);
        // Over the row, or under the icon; its right edge on the slot's.
        let under = if self.icon { height + t.space_4 } else { 0.0 };
        let field = egui::Rect::from_min_size(egui::pos2(slot.right() - width, slot.top() + under), vec2(width, height));
        let query_id = id.with("query");
        let before = state.query.clone();
        let field = crate::Container::new(ui.ctx(), crate::Surface::Popup)
            .area(id.with("field"))
            .order(egui::Order::Foreground)
            .fixed_pos(field.min)
            .show(ui.ctx(), |ui| {
                ui.set_width(field.width());
                ui.set_max_width(field.width());
                let search = crate::search_field(ui, query_id, &mut state.query, solidcraft_ui_text::tr_by_id("design_info.search"));
                if state.focus {
                    search.request_focus();
                    state.focus = false;
                }
                search.rect
            })
            .inner;
        registry::publish_target(&format!("{name}:search"), field);
        if state.query != before {
            state.cursor = None;
        }

        let mut tree = egui::Rect::NOTHING;
        if progress >= 1.0 {
            let query = state.query.to_lowercase();
            let matches =
                |item: &InfoItem<'_>| query.is_empty() || item.token.to_lowercase().contains(&query) || item.value.to_lowercase().contains(&query);
            let mut groups: Vec<(&str, Vec<usize>)> = Vec::new();
            for (at, item) in self.items.iter().enumerate() {
                let slot = match groups.iter().position(|(group, _)| *group == item.group) {
                    Some(slot) => slot,
                    None => {
                        groups.push((item.group, Vec::new()));
                        groups.len() - 1
                    }
                };
                if matches(item) {
                    groups[slot].1.push(at);
                }
            }
            let shown_count: usize = groups.iter().map(|(_, rows)| rows.len()).sum();
            registry::publish_count(&format!("{name}:shown"), shown_count as f64);
            registry::publish_count(&format!("{name}:total"), self.items.len() as f64);
            let frame = crate::Menu::frame();
            let tree_width = open_width.max(TREE_MIN_WIDTH);
            let inner_width = (tree_width - frame.total_margin().sum().x).max(0.0);
            let (items, cursor, searching) = (self.items, state.cursor, !query.is_empty());
            let mut drawn = Vec::new();
            let shown = crate::Container::new(ui.ctx(), crate::Surface::Popup)
                .area(id.with("tree"))
                .order(egui::Order::Foreground)
                .pivot(egui::Align2::RIGHT_TOP)
                .fixed_pos(field.right_bottom() + vec2(0.0, t.space_4))
                .show(ui.ctx(), |ui| {
                    frame
                        .show(ui, |ui| {
                            ui.set_min_width(inner_width);
                            ui.set_max_width(inner_width);
                            let count = solidcraft_ui_text::format(
                                "design_info.count",
                                &[("shown", shown_count.to_string().as_str()), ("total", items.len().to_string().as_str())],
                            );
                            ui.label(egui::RichText::new(count).small().weak());
                            let room = (floor - ui.cursor().top() - frame.total_margin().bottom).max(MIN_LIST_HEIGHT);
                            let mut chose = None;
                            egui::ScrollArea::vertical().id_salt(id.with("scroll")).max_height(room).show(ui, |ui| {
                                // While searching, only the groups with matches show, opened.
                                for (group, rows) in groups.iter().filter(|(_, rows)| !searching || !rows.is_empty()) {
                                    crate::section_count(ui, (id, *group, searching), group, !rows.is_empty(), Some(rows.len()), |ui| {
                                        for &at in rows {
                                            drawn.push(at);
                                            // A row scrolled out of sight takes its place and is not laid out, so a
                                            // design's thousands of parameters cost no more than a few. The one the
                                            // keys have reached is, to scroll to it.
                                            let place = egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), ROW_HEIGHT));
                                            if cursor != Some(at) && !ui.is_rect_visible(place) {
                                                let (_, place) = ui.allocate_space(place.size());
                                                registry::publish_target(&format!("{name}:row:{at}"), place);
                                                continue;
                                            }
                                            let item = &items[at];
                                            let label = if item.value.is_empty() {
                                                item.token.to_owned()
                                            } else {
                                                format!("{}  ·  {}", item.token, item.value)
                                            };
                                            let button = egui::Button::selectable(false, label.as_str()).truncate();
                                            let mut row =
                                                ui.add(button.min_size(vec2(ui.available_width(), ROW_HEIGHT))).backing_on_hover_text(label);
                                            registry::publish_target(&format!("{name}:row:{at}"), row.rect);
                                            if cursor == Some(at) {
                                                registry::publish_target(&format!("{name}:highlight"), row.rect);
                                                row = row.highlight();
                                                if moved {
                                                    row.scroll_to_me(None);
                                                }
                                            }
                                            if row.clicked() {
                                                chose = Some(at);
                                            }
                                        }
                                    });
                                }
                            });
                            chose
                        })
                        .inner
                });
            tree = shown.response.rect;
            registry::publish_target(&format!("{name}:tree"), tree);
            state.shown = drawn;
            picked = picked.or(shown.inner);
        }

        let pressed_outside = ui.input(|i| i.pointer.any_pressed())
            && ui.input(|i| i.pointer.interact_pos()).is_some_and(|p| !field.contains(p) && !tree.contains(p) && !slot.contains(p));
        close |= pressed_outside || picked.is_some();
        if close {
            ui.memory_mut(|m| m.surrender_focus(query_id));
            egui::Popup::close_id(ui.ctx(), popup_id);
            state = State::default();
        } else {
            egui::Popup::open_id(ui.ctx(), popup_id);
        }
        ui.data_mut(|d| d.insert_temp(id, state));
        picked
    }
}

#[cfg(test)]
#[path = "design_info_tests.rs"]
mod tests;
