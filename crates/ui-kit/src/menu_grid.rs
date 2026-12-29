//! The large-icon presentation of a shared menu (#4739, #25167): the same [`Item`]s as the rows,
//! each command an icon twice a row's size, its name and help in the tooltip, group headings over
//! their icons. It returns the same [`MenuOutput`] as [`Menu::popup`] (the item picked, a context
//! menu's pick, every icon's response in `rows`), so a host handles both presentations alike.
use super::popup::record_presentation;
use super::{Item, Menu, MenuAnchor, MenuOutput, place};
use crate::{BackingTooltipExt as _, Container, Surface};
use egui::{Context, Id, Pos2, Rect, Sense, Stroke, Vec2, pos2, vec2};
use solidcraft_theme::Tokens;

/// A grid cell: the icon twice the size of a list row's, with room around it.
pub const GRID_CELL: f32 = 48.0;
const GRID_ICON: f32 = 32.0;
/// The corner pin's square, its glyph's inset in it, a cell's highlight inset, and the gap above a
/// tooltip's help line.
const PIN_BOX: f32 = 15.0;
const PIN_INSET: f32 = 2.5;
const CELL_INSET: f32 = 2.0;
const TIP_GAP: f32 = 2.0;
/// The room a separator leaves between stacked groups, its rule in the middle.
const SEPARATOR_GAP: f32 = 9.0;
/// Columns a grid fills before a second row; a group with fewer commands is as wide as it needs.
pub const GRID_COLUMNS: usize = 5;
/// Rows at most: a bigger menu grows to the right instead (unless the window is too narrow).
pub const GRID_ROWS: usize = 3;
/// The height of a group's heading in a grid.
pub const GRID_HEADING: f32 = 24.0;
/// Icons side by side in a group's column, when groups stand side by side.
pub const GROUP_COLUMNS: usize = 2;
/// How long the pointer rests on an icon before its corner pin takes clicks (seconds).
pub const PIN_DELAY: f64 = 2.0;

/// Which of an item's context actions its corner pin stands for: `pin` when the command is not
/// pinned, `unpin` when it is (an item whose context holds `unpin` shows its pin at all times).
#[derive(Clone, Copy, Debug)]
pub struct GridPin<'a> {
    pub pin: &'a str,
    pub unpin: &'a str,
    /// The pin, published under this prefix followed by the item's id once it takes clicks.
    pub handle: &'a str,
}

/// One icon to draw: the item, the heading of the group it starts, and whether a separator
/// stands right before it (it then starts a group of its own, set apart from the one before).
struct Entry<'a> {
    item: &'a Item,
    heading: Option<String>,
    after_separator: bool,
}

/// The menu's commands in order. A heading names the group of the commands after it; a submenu
/// (a family of variants) becomes a group under its own name with every variant shown; a
/// separator sets the commands after it apart.
fn entries(items: &[Item]) -> Vec<Entry<'_>> {
    fn push<'a>(out: &mut Vec<Entry<'a>>, item: &'a Item, heading: &mut Option<String>, after_separator: &mut bool) {
        let after_separator = std::mem::take(after_separator) && heading.is_none();
        out.push(Entry { item, heading: heading.take(), after_separator });
    }
    let mut out = Vec::new();
    let mut heading = None;
    let mut after_separator = false;
    for item in items {
        if item.is_sep() {
            heading = None;
            after_separator = true;
        } else if item.is_heading() {
            heading = Some(item.label.clone());
            after_separator = false;
        } else if !item.children.is_empty() {
            let mut family = Some(item.label.clone());
            after_separator = false;
            for child in item.children.iter().filter(|child| !child.is_sep() && !child.is_heading() && child.children.is_empty()) {
                push(&mut out, child, &mut family, &mut after_separator);
            }
            heading = None;
        } else {
            push(&mut out, item, &mut heading, &mut after_separator);
        }
    }
    out
}

/// Where a grid puts things, relative to its top left: each entry's icon with its (row, column)
/// for the arrow keys, each group heading (where, its size, its text), the lines between groups
/// side by side (their x), the rules between stacked groups a separator sets apart (their y), and
/// the whole size.
#[derive(Debug)]
pub(crate) struct GridLayout<'a> {
    pub cells: Vec<(Rect, (usize, usize))>,
    pub headings: Vec<(Pos2, Vec2, &'a str)>,
    pub separators: Vec<f32>,
    pub rules: Vec<f32>,
    pub size: egui::Vec2,
}

/// Lay out a grid, at most [`GRID_ROWS`] high, growing to the right. `grouped` is each entry's
/// heading (on the entry that starts its group) and whether a separator stands right before it;
/// either starts a group. `heading_size` measures a heading as drawn, inset and padding included,
/// wrapped to a width (one line for [`f32::INFINITY`]). A menu of
/// two or more headed groups puts the groups side by side, each heading over a column of its
/// icons, [`GROUP_COLUMNS`] across (more for a group too big for three rows or under a wider
/// heading), when that fits in `room`. Any other menu, or one too wide for the window, fills rows:
/// [`GRID_COLUMNS`] across, more when that would take over three rows or a heading is wider, fewer
/// when the window is narrower; a heading starts a new row, and a separator a new row under a rule.
/// A heading wider than even the window allows wraps onto more lines, its row growing to fit.
/// A group heading as the rows write it, wrapped to `width` (one line when that is infinite).
fn heading_job_within(heading: &str, width: f32) -> egui::text::LayoutJob {
    let mut job = Menu::heading_job(heading);
    job.wrap.max_width = width.max(1.0);
    job
}

pub(crate) fn grid_layout<'a>(grouped: &[(Option<&'a str>, bool)], heading_size: impl Fn(&str, f32) -> Vec2, room: f32) -> GridLayout<'a> {
    let mut groups: Vec<(Option<&'a str>, Vec<usize>)> = Vec::new();
    for (i, (heading, after_separator)) in grouped.iter().enumerate() {
        if heading.is_some() || groups.is_empty() || *after_separator {
            groups.push((*heading, Vec::new()));
        }
        if let Some((_, items)) = groups.last_mut() {
            items.push(i);
        }
    }
    // The columns a heading needs to be read whole: at least two icons' width.
    let heading_columns = |heading: &str| ((heading_size(heading, f32::INFINITY).x / GRID_CELL).ceil() as usize).max(GROUP_COLUMNS);
    // Commands under no heading take only as many columns as they fill.
    let group_columns = |heading: Option<&str>, n: usize| n.div_ceil(GRID_ROWS).max(heading.map_or(1, heading_columns));
    let headed = groups.iter().filter(|(h, _)| h.is_some()).count();
    let side_columns: usize = groups.iter().map(|(h, items)| group_columns(*h, items.len())).sum();
    let side_by_side = headed >= 2 && side_columns as f32 * GRID_CELL <= room;
    let mut cells = vec![(Rect::NOTHING, (0, 0)); grouped.len()];
    let mut headings = Vec::new();
    let mut separators = Vec::new();
    let mut rules = Vec::new();
    let cell = |x: f32, y: f32| Rect::from_min_size(pos2(x, y), vec2(GRID_CELL, GRID_CELL));
    let size = if side_by_side {
        let (mut first_column, mut rows) = (0, 0);
        for (g, (heading, items)) in groups.iter().enumerate() {
            let columns = group_columns(*heading, items.len());
            let x = first_column as f32 * GRID_CELL;
            if g > 0 {
                separators.push(x);
            }
            if let Some(h) = heading {
                headings.push((pos2(x, 0.0), vec2(columns as f32 * GRID_CELL, GRID_HEADING), *h));
            }
            for (k, i) in items.iter().enumerate() {
                let (row, column) = (k / columns, k % columns);
                if let Some(slot) = cells.get_mut(*i) {
                    *slot = (cell(x + column as f32 * GRID_CELL, GRID_HEADING + row as f32 * GRID_CELL), (row, first_column + column));
                }
            }
            rows = rows.max(items.len().div_ceil(columns));
            first_column += columns;
        }
        vec2(first_column as f32 * GRID_CELL, GRID_HEADING + rows as f32 * GRID_CELL)
    } else {
        let n = grouped.len();
        let fit = ((room / GRID_CELL).floor() as usize).max(1);
        let widest_heading = groups.iter().filter_map(|(h, _)| h.map(heading_columns)).max().unwrap_or(1);
        let columns = n.div_ceil(GRID_ROWS).max(n.min(GRID_COLUMNS)).max(widest_heading).min(fit).max(1);
        let (mut y, mut first_row) = (0.0, 0);
        for (g, (heading, items)) in groups.iter().enumerate() {
            // A separator sets the commands after it apart: a new row under a rule.
            if heading.is_none() && g > 0 {
                rules.push(y + SEPARATOR_GAP / 2.0);
                y += SEPARATOR_GAP;
            }
            if let Some(h) = heading {
                let w = columns as f32 * GRID_CELL;
                let height = heading_size(h, w).y.max(GRID_HEADING);
                headings.push((pos2(0.0, y), vec2(w, height), *h));
                y += height;
            }
            for (k, i) in items.iter().enumerate() {
                let (row, column) = (k / columns, k % columns);
                if let Some(slot) = cells.get_mut(*i) {
                    *slot = (cell(column as f32 * GRID_CELL, y + row as f32 * GRID_CELL), (first_row + row, column));
                }
            }
            let rows = items.len().div_ceil(columns);
            y += rows as f32 * GRID_CELL;
            first_row += rows;
        }
        vec2(columns as f32 * GRID_CELL, y)
    };
    GridLayout { cells, headings, separators, rules, size }
}

/// An arrow key in a grid.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum GridKey {
    /// Home and End: the first and the last enabled icon, as in the rows.
    First,
    Last,
    Left,
    Right,
    Up,
    Down,
}

/// Where an arrow key moves the focus in a grid, as an index into `enabled` (the enabled entries,
/// as indices into `cells`): Left and Right step through them in order, Up and Down to the
/// nearest one in the row above or below, all wrapping. From none focused, Right and Down go to
/// the first, Left and Up to the last.
pub(crate) fn grid_step(cells: &[(usize, usize)], enabled: &[usize], at: Option<usize>, key: GridKey) -> Option<usize> {
    let n = enabled.len();
    if n == 0 {
        return None;
    }
    match key {
        GridKey::First => return Some(0),
        GridKey::Last => return Some(n - 1),
        _ => {}
    }
    let Some(at) = at.filter(|at| *at < n) else {
        return Some(if matches!(key, GridKey::Right | GridKey::Down) { 0 } else { n - 1 });
    };
    let cell = |k: usize| enabled.get(k).and_then(|i| cells.get(*i)).copied();
    match key {
        GridKey::First => Some(0),
        GridKey::Last => Some(n - 1),
        GridKey::Right => Some((at + 1) % n),
        GridKey::Left => Some((at + n - 1) % n),
        GridKey::Up | GridKey::Down => {
            let (row, column) = cell(at)?;
            let rows: Vec<usize> = (0..n).filter_map(|k| cell(k).map(|c| c.0)).collect();
            let target = if key == GridKey::Down {
                rows.iter().copied().filter(|r| *r > row).min().or_else(|| rows.iter().copied().min())
            } else {
                rows.iter().copied().filter(|r| *r < row).max().or_else(|| rows.iter().copied().max())
            }?;
            (0..n)
                .filter_map(|k| cell(k).filter(|c| c.0 == target).map(|c| (k, c.1.abs_diff(column))))
                .min_by_key(|(_, distance)| *distance)
                .map(|(k, _)| k)
        }
    }
}

/// Whether the corner pin of icon `item` takes clicks: the pointer (`on`) has rested on the icon
/// for [`PIN_DELAY`]. One icon is timed at a time; the window redraws when the pin is due.
fn pin_armed(ctx: &Context, key: Id, item: &str, on: bool) -> bool {
    let now = ctx.input(|i| i.time);
    let since = ctx.data_mut(|d| {
        let rest = d.get_temp::<(String, f64)>(key).filter(|(at, _)| at == item);
        match (on, rest) {
            (true, Some((_, since))) => Some(since),
            (true, None) => {
                d.insert_temp(key, (item.to_string(), now));
                Some(now)
            }
            (false, Some(_)) => {
                d.remove::<(String, f64)>(key);
                None
            }
            (false, None) => None,
        }
    });
    let Some(since) = since else { return false };
    let left = PIN_DELAY - (now - since);
    if left > 0.0 {
        ctx.request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
    left <= 0.0
}

impl Menu {
    /// A large icon's cell, the most rows a grid takes when the window is wide, the columns it
    /// fills first, and how long the pointer rests on an icon before its pin takes clicks.
    pub const GRID_CELL: f32 = GRID_CELL;
    pub const GRID_ROWS: usize = GRID_ROWS;
    pub const GRID_COLUMNS: usize = GRID_COLUMNS;
    pub const GRID_PIN_DELAY: f64 = PIN_DELAY;

    /// The menu `items` as a grid of large icons under `anchor`, in place of [`Menu::popup`]'s
    /// rows: the same items, the same output. A right-click opens an item's `context` items; its
    /// corner pin (`pin`) picks the matching context action once the pointer has rested on it.
    pub fn grid_popup(ctx: &Context, id: Id, anchor: MenuAnchor, items: &[Item], just_opened: bool, pin: &GridPin) -> MenuOutput {
        Self::grid_render(ctx, id, anchor, items, just_opened, pin, true)
    }

    /// The grid shown without input, under the search sheet, as [`Menu::preview`] shows the rows.
    pub fn grid_preview(ctx: &Context, id: Id, anchor: MenuAnchor, items: &[Item], pin: &GridPin) -> MenuOutput {
        Self::grid_render(ctx, id, anchor, items, false, pin, false)
    }

    fn grid_render(ctx: &Context, id: Id, anchor: MenuAnchor, items: &[Item], just_opened: bool, pin: &GridPin, interactive: bool) -> MenuOutput {
        let t = Tokens::get();
        let screen = ctx.content_rect();
        let entries = entries(items);
        let at = match anchor {
            MenuAnchor::Rect(rect) if rect.is_finite() => rect.left_bottom(),
            MenuAnchor::Point(point) if point.is_finite() => point,
            _ => screen.center(),
        };
        let margin = Self::frame().total_margin().sum();
        // Groups stand side by side when the window is wide enough: the grid then moves left of
        // its opener as far as it needs ([`place`]).
        let room = (screen.width() - margin.x - 24.0).max(GRID_CELL);
        let grouped: Vec<(Option<&str>, bool)> = entries.iter().map(|e| (e.heading.as_deref(), e.after_separator)).collect();
        let heading_inset = 2.0 * Tokens::get().space_8;
        let heading_size = |heading: &str, width: f32| {
            let galley = ctx.fonts_mut(|fonts| fonts.layout_job(heading_job_within(heading, width - heading_inset)));
            galley.size() + vec2(heading_inset, GRID_HEADING - galley.rows.first().map_or(0.0, |row| row.height()))
        };
        let layout = grid_layout(&grouped, heading_size, room);
        let width = layout.size.x.max(200.0);
        // Like the rows, the grid scrolls when it would run past the window's bottom (#874).
        let height = layout.size.y.min((screen.height() - margin.y - 16.0).max(GRID_CELL * 2.0));
        let position = place(at, vec2(0.0, 0.0), vec2(width, height) + margin, screen);
        let area_id = id.with("grid_popup");
        let pointer = ctx.pointer_latest_pos();
        let dragging = egui::DragAndDrop::has_any_payload(ctx);
        let mut output = MenuOutput::default();
        let mut keep_open = false;
        let area = Container::new(ctx, Surface::Popup)
            .area(area_id)
            .kind(egui::UiKind::Menu)
            .fixed_pos(position)
            .constrain(true)
            .order(if interactive { egui::Order::Foreground } else { egui::Order::Middle })
            .interactable(interactive)
            .show(ctx, |ui| {
                ui.set_width(width + margin.x);
                Self::show_frame(ui, Self::frame(), |ui| {
                    ui.set_width(width);
                    // A narrow grid sits in the middle of the menu's least width.
                    let inset = ((width - layout.size.x) / 2.0).max(0.0);
                    let focus_ids: Vec<Option<Id>> =
                        entries.iter().map(|e| e.item.enabled.then(|| e.item.widget_id.unwrap_or_else(|| area_id.with(&e.item.id)))).collect();
                    if interactive {
                        grid_keys(ui, &focus_ids, &layout);
                    }
                    let mut cells = |ui: &mut egui::Ui| {
                        let (all, _) = ui.allocate_exact_size(vec2(width, layout.size.y), Sense::hover());
                        let origin = all.left_top() + vec2(inset, 0.0);
                        // Headings as the rows write them, centred over their group's icons. One wider
                        // than even the window allows wraps onto more lines from its group's left, so
                        // the whole of it can be read.
                        for (at, size, heading) in &layout.headings {
                            let clip = ui.clip_rect().intersect(Rect::from_min_size(origin + at.to_vec2(), *size));
                            let galley = ui.painter().layout_job(heading_job_within(heading, size.x - heading_inset));
                            let y = origin.y + at.y + (size.y - galley.size().y) / 2.0;
                            let x = if galley.size().x + heading_inset > size.x {
                                origin.x + at.x + heading_inset / 2.0
                            } else {
                                origin.x + at.x + (size.x - galley.size().x) / 2.0
                            };
                            ui.painter().with_clip_rect(clip).galley(pos2(x, y), galley, t.form_dim);
                        }
                        // A rule where a separator sets stacked commands apart, as in the rows.
                        for y in &layout.rules {
                            let y = origin.y + y;
                            ui.painter().line_segment([pos2(origin.x, y), pos2(origin.x + layout.size.x, y)], Self::separator_stroke(&t));
                        }
                        // A line between groups side by side, as between the ribbon's groups.
                        for x in &layout.separators {
                            let x = origin.x + x;
                            ui.painter().line_segment([pos2(x, origin.y + 4.0), pos2(x, origin.y + layout.size.y - 4.0)], Self::separator_stroke(&t));
                        }
                        for ((entry, (rect, _)), focus) in entries.iter().zip(&layout.cells).zip(&focus_ids) {
                            let rect = rect.translate(origin.to_vec2());
                            let id = focus.unwrap_or_else(|| area_id.with(&entry.item.id));
                            if grid_cell(ui, entry.item, rect, id, pin, interactive, dragging, &mut output) {
                                keep_open = true;
                            }
                        }
                    };
                    // Like the rows, the grid scrolls only when it would run past the window's
                    // bottom (#874); a grid that fits is drawn whole.
                    if layout.size.y > height {
                        egui::ScrollArea::vertical()
                            .id_salt("panel_menu_grid")
                            .max_height(height)
                            .min_scrolled_height(height)
                            .show(ui, |ui| cells(ui));
                    } else {
                        cells(ui);
                    }
                })
            });
        let rect = area.response.rect;
        output.rect = Some(rect);
        // As for the rows, the opener counts as inside: its own click toggles the menu.
        let on_anchor = matches!(anchor, MenuAnchor::Rect(opener) if pointer.is_some_and(|p| opener.contains(p)));
        output.inside |= on_anchor || area.response.contains_pointer() || pointer.is_some_and(|p| rect.contains(p));
        if !interactive {
            output.picked = None;
            output.hovered = None;
            return output;
        }
        let outside = !just_opened && !dragging && ctx.input(|input| input.pointer.any_pressed()) && !output.inside;
        let escape = ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
        let unfocused = !just_opened && ctx.input(|input| input.events.iter().any(|event| matches!(event, egui::Event::WindowFocused(false))));
        if escape {
            output.picked = None;
        }
        output.close = outside || escape || unfocused || (!keep_open && output.picked.as_ref().is_some_and(|item| !item.keep_open));
        output.open = !output.close;
        record_presentation(ctx, id, output.open, Some(rect), Some(area.response.layer_id), output.active_row);
        if output.close {
            ctx.request_repaint();
        }
        output
    }
}

/// Arrow keys move the keyboard focus through the grid's enabled icons ([`grid_step`]).
fn grid_keys(ui: &egui::Ui, focus_ids: &[Option<Id>], layout: &GridLayout) {
    let key = ui.input(|i| {
        [
            (egui::Key::Home, GridKey::First),
            (egui::Key::End, GridKey::Last),
            (egui::Key::ArrowLeft, GridKey::Left),
            (egui::Key::ArrowRight, GridKey::Right),
            (egui::Key::ArrowUp, GridKey::Up),
            (egui::Key::ArrowDown, GridKey::Down),
        ]
        .into_iter()
        .find(|(k, _)| i.key_pressed(*k))
        .map(|(_, key)| key)
    });
    let Some(key) = key else { return };
    let enabled: Vec<usize> = focus_ids.iter().enumerate().filter(|(_, id)| id.is_some()).map(|(i, _)| i).collect();
    let cells: Vec<(usize, usize)> = layout.cells.iter().map(|(_, at)| *at).collect();
    let focused = ui.ctx().memory(|m| m.focused());
    let at = enabled.iter().position(|i| focus_ids.get(*i).copied().flatten() == focused && focused.is_some());
    if let Some(id) = grid_step(&cells, &enabled, at, key).and_then(|k| enabled.get(k)).and_then(|i| focus_ids.get(*i).copied().flatten()) {
        ui.ctx().memory_mut(|m| {
            m.request_focus(id);
            m.move_focus(egui::FocusDirection::None);
            m.set_focus_lock_filter(id, egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, escape: true, ..Default::default() });
        });
    }
}

/// One icon at `rect`: clicked, dragged or right-clicked like a row; a pin in its corner says it
/// is pinned, and once the pointer has rested on it, takes a click. Adds what happened to `out`;
/// returns true when the pin was clicked (the menu stays open).
#[allow(clippy::too_many_arguments)]
fn grid_cell(ui: &mut egui::Ui, item: &Item, rect: Rect, id: Id, pin: &GridPin, interactive: bool, dragging: bool, out: &mut MenuOutput) -> bool {
    let t = Tokens::get();
    let ctx = ui.ctx().clone();
    let sense = match (item.draggable, item.enabled) {
        (true, true) => Sense::click_and_drag(),
        (true, false) => Sense::drag(),
        (false, true) => Sense::click(),
        (false, false) => Sense::hover(),
    };
    let response = ui.interact(rect, id, if interactive { sense } else { Sense::hover() });
    if response.has_focus() && !ui.clip_rect().contains_rect(rect) {
        response.scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
    }
    response.widget_info(|| match item.checked {
        Some(on) => egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled() && item.enabled, on, &item.label),
        None => egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled() && item.enabled, &item.label),
    });
    let pin_action = item.context.iter().find(|c| c.id == pin.pin || c.id == pin.unpin);
    let pinned = pin_action.is_some_and(|c| c.id == pin.unpin);
    let pr = Rect::from_min_size(pos2(rect.right() - PIN_BOX, rect.top()), vec2(PIN_BOX, PIN_BOX));
    let armed = interactive
        && pin_action.is_some()
        && pin_armed(&ctx, Id::unique("sc_grid_pin_hover"), &item.id, ui.rect_contains_pointer(rect) && !dragging);
    let pin_response = armed.then(|| ui.interact(pr, id.with("grid_pin"), Sense::click()));
    let pin_hovered = pin_response.as_ref().is_some_and(egui::Response::hovered);
    let hot = item.enabled && ((response.hovered() || pin_hovered) && !dragging || response.has_focus());
    if hot && interactive {
        out.active_row = Some(response.id);
    }
    let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
    let cell = rect.shrink(CELL_INSET);
    if hot || item.selected || item.checked == Some(true) {
        painter.rect_filled(cell, t.control_radius, t.accent_soft);
    }
    if response.has_focus() || item.selected || item.checked == Some(true) {
        painter.rect_stroke(cell, t.control_radius, Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    }
    if item.selected && !ui.clip_rect().contains_rect(rect) {
        ui.scroll_to_rect(rect, None);
    }
    let icon = item.icon.as_icon();
    if !icon.is_blank() {
        icon.paint(&painter, Rect::from_center_size(rect.center(), vec2(GRID_ICON, GRID_ICON)), if item.enabled { 1.0 } else { 0.4 });
    }
    // A pinned entry always shows its pin, clear of the icon's own artwork; any other shows one
    // to pin it once it can be clicked.
    if pinned || armed {
        if pin_hovered {
            painter.rect_filled(pr, 3.0, t.border.gamma_multiply(0.6));
        }
        crate::icons::glyphs::pin_icon(&painter, pr.shrink(PIN_INSET), pinned, if pinned { t.accent } else { t.text_dim });
    }
    if ui.clip_rect().contains(rect.center()) {
        for handle in std::iter::once(format!("menu:{}", item.id)).chain(item.aliases.iter().cloned()) {
            solidcraft_ui_registry::publish_target(&handle, rect);
        }
    }
    out.rows.push((item.clone(), response.clone()));
    if !interactive {
        return false;
    }
    // The name and help in the tooltip, as a ribbon button shows them.
    let name = solidcraft_ui_text::tr_label(&item.label).to_string();
    let shortcut = item.shortcut.clone();
    let tip = item.tip.as_deref().and_then(|tip| tip_below(tip, &name)).map(str::to_owned);
    let response = response.backing_on_hover_ui(|ui| {
        ui.set_max_width(300.0);
        let key = if shortcut.is_empty() { String::new() } else { format!("  ({shortcut})") };
        ui.label(egui::RichText::new(format!("{name}{key}")).strong());
        if let Some(tip) = &tip {
            ui.add_space(TIP_GAP);
            ui.label(egui::RichText::new(tip).weak());
        }
    });
    if response.hovered() {
        out.hovered = Some(item.clone());
    }
    if ui.is_enabled() && !item.context.is_empty() {
        let context = Menu::context_items_output(&response, &item.context);
        out.inside |= context.inside;
        out.rows.extend(context.rows);
        if context.hovered.is_some() {
            out.hovered = context.hovered;
        }
        if context.picked.is_some() {
            out.picked = context.picked;
        }
    }
    if let (Some(pin_response), Some(action)) = (pin_response, pin_action) {
        solidcraft_ui_registry::publish_handle(&format!("{}{}", pin.handle, item.id), pr.center());
        if pin_response.backing_on_hover_text(solidcraft_ui_text::tr_label(&action.label)).clicked() {
            out.picked = Some(action.clone());
            return true;
        }
    }
    if response.clicked() && item.enabled {
        out.picked = Some(item.clone());
    }
    false
}

/// What a tooltip says under the command's name: `tip` without a first line that only repeats the name, with or
/// without its shortcut, as a list row's tip starts (#33801). None when nothing is left.
fn tip_below<'a>(tip: &'a str, name: &str) -> Option<&'a str> {
    let (first, rest) = tip.split_once('\n').unwrap_or((tip, ""));
    let repeats = first.strip_prefix(name).map(str::trim).is_some_and(|key| key.is_empty() || (key.starts_with('(') && key.ends_with(')')));
    let below = if repeats { rest.trim_start() } else { tip };
    (!below.is_empty()).then_some(below)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// #33801: a tip that starts with the command's name keeps its help; a reason that starts with it stays whole.
    #[test]
    fn a_tip_loses_only_a_first_line_that_repeats_the_name() {
        assert_eq!(tip_below("Dome\n\nCaps a round edge.", "Dome"), Some("Caps a round edge."));
        assert_eq!(tip_below("Dome  (Ctrl+D)\n\nCaps a round edge.", "Dome"), Some("Caps a round edge."));
        assert_eq!(tip_below("Dome needs a round edge.\n\nCaps it.", "Dome"), Some("Dome needs a round edge.\n\nCaps it."));
        assert_eq!(tip_below("Pick a body first.", "Dome"), Some("Pick a body first."));
        assert_eq!((tip_below("Dome", "Dome"), tip_below("Dome  (D)", "Dome"), tip_below("", "Dome")), (None, None, None));
    }

    /// A line of a test heading: as tall as the heading row's text.
    const LINE: f32 = 14.0;

    /// A heading as wide as eight points a letter, with its inset.
    fn heading_width(heading: &str) -> f32 {
        heading.len() as f32 * 8.0 + 16.0
    }

    /// A test heading wrapped to `width`, as many lines as its letters need, padded like one line.
    fn heading_size(heading: &str, width: f32) -> Vec2 {
        let per_line = (((width - 16.0) / 8.0).floor() as usize).max(1);
        let lines = heading.len().div_ceil(per_line).max(1);
        vec2(heading_width(heading).min(width), lines as f32 * LINE + GRID_HEADING - LINE)
    }

    fn layout(grouped: &[(Option<&'static str>, bool)], room: f32) -> GridLayout<'static> {
        grid_layout(grouped, heading_size, room)
    }

    fn rows(layout: &GridLayout) -> usize {
        layout.cells.iter().map(|(_, (row, _))| row + 1).max().unwrap_or(0)
    }

    /// Plain commands fill rows of five; a menu of headed groups puts them side by side when the
    /// window is wide, else each heading starts a row; a separator sets commands apart.
    #[test]
    fn grid_rows_break_at_headings_and_groups_stand_side_by_side() {
        let plain = vec![(None, false); 7];
        let at = |l: &GridLayout| l.cells.iter().map(|(_, at)| *at).collect::<Vec<_>>();
        assert_eq!(at(&layout(&plain, 1000.0)), [(0, 0), (0, 1), (0, 2), (0, 3), (0, 4), (1, 0), (1, 1)]);
        let grouped = [(Some("Edges"), false), (None, false), (None, false), (Some("Faces"), false), (None, false)];
        let side = layout(&grouped, 1000.0);
        assert_eq!(side.headings.len(), 2);
        assert_eq!(side.separators.len(), 1, "a line between the groups");
        assert_eq!(rows(&side), 2, "Edges: three icons two across");
        let narrow = layout(&grouped, 100.0);
        assert!(narrow.separators.is_empty(), "too narrow: the groups stack");
        assert!(narrow.headings.iter().all(|(at, _, _)| at.x == 0.0));
        let loose = [(Some("Edges"), false), (None, false), (Some("Faces"), false), (None, true)];
        let apart = layout(&loose, 1000.0);
        assert_eq!(apart.separators.len(), 2, "a loose command stands apart after the groups");
    }

    /// A separator between plain commands sets them apart (#25184 review): a new row under a rule
    /// when stacked, a line when side by side; commands with no separator between them stay together.
    #[test]
    fn a_separator_sets_the_commands_after_it_apart() {
        let plain = [(None, false), (None, false), (None, true), (None, false)];
        let stacked = layout(&plain, 1000.0);
        let at = |l: &GridLayout| l.cells.iter().map(|(_, at)| *at).collect::<Vec<_>>();
        assert_eq!(at(&stacked), [(0, 0), (0, 1), (1, 0), (1, 1)], "a new row after the separator");
        assert_eq!(stacked.rules.len(), 1);
        let rule = stacked.rules.first().copied().unwrap_or_default();
        let above = stacked.cells.get(1).map_or(0.0, |(r, _)| r.bottom());
        let below = stacked.cells.get(2).map_or(0.0, |(r, _)| r.top());
        assert!(above < rule && rule < below, "the rule sits between the rows: {above} {rule} {below}");
        let together = layout(&[(None, false); 4], 1000.0);
        assert!(together.rules.is_empty() && rows(&together) == 1, "no separator, no break");
        let groups = [(Some("Edges"), false), (None, false), (Some("Faces"), false), (None, false), (None, true)];
        let side = layout(&groups, 1000.0);
        assert_eq!(side.separators.len(), 2, "side by side: a line before the command set apart");
        let stacked_groups = layout(&groups, 100.0);
        assert_eq!(stacked_groups.rules.len(), 1, "stacked: a rule before it");
    }

    /// A translated heading wider than two icons widens its group, side by side and stacked; one
    /// wider than the window still gets the whole width the window allows.
    #[test]
    fn a_wide_heading_widens_its_group() {
        let long = "Konstruktionslinie";
        let grouped = [(Some(long), false), (None, false), (Some("Arc"), false), (None, false)];
        let side = layout(&grouped, 1000.0);
        let size = |l: &GridLayout, h: &str| l.headings.iter().find(|(_, _, t)| *t == h).map_or(Vec2::ZERO, |(_, s, _)| *s);
        let width = |l: &GridLayout, h: &str| size(l, h).x;
        assert!(width(&side, long) >= heading_width(long), "{} < {}", width(&side, long), heading_width(long));
        assert_eq!(width(&side, "Arc"), GROUP_COLUMNS as f32 * GRID_CELL, "a short heading keeps two icons' width");
        let stacked = layout(&grouped, 4.0 * GRID_CELL);
        assert!(stacked.separators.is_empty());
        assert!(width(&stacked, long) >= heading_width(long) && stacked.size.x <= 4.0 * GRID_CELL);
        assert_eq!(size(&stacked, long).y, GRID_HEADING, "a heading that fits keeps one line");
        let narrow = layout(&grouped, 2.0 * GRID_CELL);
        assert_eq!(narrow.size.x, 2.0 * GRID_CELL, "never wider than the window");
        // Too wide even for the window: the heading wraps, and its row grows to show every line.
        let wrapped = size(&narrow, long);
        assert!(wrapped.y > GRID_HEADING, "{wrapped:?}");
        let (at, _, _) = narrow.headings.iter().find(|(_, _, t)| *t == long).copied().unwrap_or((Pos2::ZERO, Vec2::ZERO, ""));
        let first_icon = narrow.cells.first().map_or(0.0, |(rect, _)| rect.top());
        assert!(first_icon >= at.y + wrapped.y, "the icons start below the wrapped heading");
    }

    /// A big menu grows to the right rather than past three rows, unless the window is too narrow.
    #[test]
    fn a_grid_is_at_most_three_rows_high_unless_the_window_is_narrow() {
        let many = vec![(None, false); 21];
        assert!(rows(&layout(&many, 4000.0)) <= GRID_ROWS);
        let narrow = layout(&many, 4.0 * GRID_CELL);
        assert!(narrow.size.x <= 4.0 * GRID_CELL && rows(&narrow) > GRID_ROWS);
    }

    /// Arrow keys move across and between rows, skipping disabled icons, wrapping.
    #[test]
    fn arrow_keys_step_through_enabled_icons() {
        let cells = [(0, 0), (0, 1), (0, 2), (1, 0), (1, 1)];
        let enabled = [0, 2, 3, 4];
        let step = |at, key| grid_step(&cells, &enabled, at, key).map(|k: usize| enabled[k]);
        assert_eq!(step(None, GridKey::Right), Some(0));
        assert_eq!(step(None, GridKey::Up), Some(4));
        assert_eq!(step(Some(0), GridKey::Right), Some(2), "the disabled icon is skipped");
        assert_eq!(step(Some(1), GridKey::Down), Some(4), "the nearest icon in the row below");
        assert_eq!(step(Some(3), GridKey::Right), Some(0), "wraps");
        assert_eq!(step(Some(2), GridKey::First), Some(0), "Home: the first");
        assert_eq!(step(None, GridKey::Last), Some(4), "End: the last");
        assert_eq!(grid_step(&cells, &[], None, GridKey::Down), None);
    }

    /// Headings, families and separators become the grid's groups; every variant is shown.
    #[test]
    fn families_and_headings_become_groups() {
        let action = |id: &str| Item::action(id, id, "box");
        let items = vec![
            Item::submenu("line", "Line", "box", vec![action("l.a"), action("l.b")]),
            Item::heading("Faces"),
            action("f.a"),
            action("f.b"),
            Item::sep(),
            action("x"),
        ];
        let got: Vec<(&str, Option<String>, bool)> =
            entries(&items).iter().map(|e| (e.item.id.as_str(), e.heading.clone(), e.after_separator)).collect();
        assert_eq!(
            got,
            [
                ("l.a", Some("Line".to_string()), false),
                ("l.b", None, false),
                ("f.a", Some("Faces".to_string()), false),
                ("f.b", None, false),
                ("x", None, true)
            ]
        );
        // Only the command right after a separator starts a group; the next one joins it.
        let items = vec![action("a"), Item::sep(), action("b"), action("c")];
        let after: Vec<bool> = entries(&items).iter().map(|e| e.after_separator).collect();
        assert_eq!(after, [false, true, false]);
    }
}
