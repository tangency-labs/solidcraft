//! The ribbon as components: its tab row ([`tabs`]) and its panel row. Overflow menus use the
//! shared [`crate::Item`] definition and [`crate::Menu`] renderer. Groups have command labels under
//! them, fitted to the room there is ([`fit`]): buttons narrow, groups hand buttons to their menu
//! and collapse, and the last groups go into a » menu. The app describes the groups as plain data
//! ([`Row`]); [`show`] draws them and returns what was chosen ([`Action`]) with what the app
//! adds of its own to each button (hover text, drags, a split button's menu: [`Out`]). It reads
//! nothing of the app, and publishes its parts in the widget registry under the names the app
//! gives ([`Handles`]).

use crate::BackingTooltipExt as _;
use crate::type_face::RichTextExt as _;
use egui::{Color32, FontId, Pos2, Rect, Sense, Stroke, pos2, vec2};
use solidcraft_theme::{TabAccent, Tokens};

/// How a panel is drawn on a toolbar that may be too narrow for every button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// Its first buttons (all of them, or the ones that fit); the panel's drop-down lists every
    /// command.
    Buttons,
    /// One button that opens the panel's drop-down (which lists every command, pinned or not).
    Collapsed,
    /// In the » menu at the end of the toolbar.
    More,
}

/// A ribbon button's preferred and minimum widths. The constraint gallery is a fixed-width
/// block; ordinary buttons narrow as their labels wrap and truncate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ButtonSize {
    pub width: f32,
    pub min_width: f32,
}

/// One panel as [`fit`] sees it, in button order (the gallery, if present, is last).
#[derive(Clone, Debug, PartialEq)]
pub struct PanelSize {
    pub buttons: Vec<ButtonSize>,
    /// The last button is the small-icon ribbon's gallery, which stays while the large buttons go
    /// to the drop-down. Off: any gallery is an ordinary last button, the first to go.
    pub gallery: bool,
}

/// Where [`fit`] put a panel: how many of its buttons show and their individual fitted widths.
/// A panel with a gallery keeps it while it hands its large buttons to the drop-down, so `shown`
/// then counts the first `shown - 1` large buttons and the gallery.
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub fit: Fit,
    pub shown: usize,
    pub widths: Vec<f32>,
    pub gallery: bool,
}

impl Plan {
    /// Every button at its full width.
    pub fn full(panel: &PanelSize) -> Self {
        Self { fit: Fit::Buttons, shown: panel.buttons.len(), widths: panel.buttons.iter().map(|b| b.width).collect(), gallery: panel.gallery }
    }

    fn more() -> Self {
        Self { fit: Fit::More, shown: 0, widths: Vec::new(), gallery: false }
    }

    /// The gallery is on the toolbar: with at least one large button, or on its own (`shown` 1).
    pub fn gallery_shown(&self) -> bool {
        self.gallery && self.fit == Fit::Buttons && self.shown >= 1
    }

    /// The widths of the buttons on the toolbar, in order (the gallery last).
    pub fn visible(&self) -> Vec<f32> {
        if self.fit != Fit::Buttons {
            return Vec::new();
        }
        let mut out: Vec<f32> = self.widths.iter().copied().take(self.shown).collect();
        if self.gallery_shown()
            && self.shown < self.widths.len()
            && let (Some(slot), Some(gallery)) = (out.last_mut(), self.widths.last())
        {
            *slot = *gallery;
        }
        out
    }

    /// The panel's width on the toolbar (0 in the » menu).
    pub fn width(&self) -> f32 {
        match self.fit {
            Fit::More => 0.0,
            Fit::Collapsed => COLLAPSED_WIDTH,
            Fit::Buttons => panel_width(&self.visible()),
        }
    }
}

/// A panel's width with these individual button widths.
pub fn panel_width(buttons: &[f32]) -> f32 {
    (buttons.iter().sum::<f32>() + buttons.len().saturating_sub(1) as f32 * BUTTON_GAP + 8.0).max(COLLAPSED_WIDTH)
}

/// A collapsed panel's width: one button's panel.
pub const COLLAPSED_WIDTH: f32 = 72.0;

/// The gap after each panel (its separator).
pub const PANEL_GAP: f32 = 1.0;
pub const GROUP_HEIGHT: f32 = 86.0;
pub const BUTTON_HEIGHT: f32 = 60.0;
pub const ICON_BUTTON_HEIGHT: f32 = 36.0;
pub const ICON_GROUP_HEIGHT: f32 = 62.0;

pub const BUTTON_GAP: f32 = 3.0;
pub const BUTTON_MIN_WIDTH: f32 = 54.0;
pub const BUTTON_MAX_WIDTH: f32 = 76.0;
/// How wide a button may grow for a one-word label wider than [`BUTTON_MAX_WIDTH`]
/// ("Interference", "Perpendicular", German "Schnittansicht"), so the word shows whole instead of
/// cut with an ellipsis (#9083). A label that can wrap still wraps at [`BUTTON_MAX_WIDTH`].
pub const BUTTON_WORD_MAX_WIDTH: f32 = 100.0;
pub const BUTTON_LABEL_PADDING: f32 = 10.0;
/// Where a button's label starts below the button's top edge, under its icon.
pub const BUTTON_LABEL_TOP: f32 = 32.0;
/// Room kept below a button's label, inside its highlight.
pub const BUTTON_LABEL_BOTTOM: f32 = 2.0;
pub const SECTION_HEIGHT: f32 = 20.0;

/// The » button's room at the end of the panels, kept only while some panel is in it.
pub const MORE_ROOM: f32 = 40.0;

/// Fit panels into `room`, giving up as little as it takes, one small step at a time:
/// 1. buttons narrow from their measured label widths to their minimum, wrapping and truncating;
/// 2. panels hand their last large buttons to their drop-down one at a time, the panel showing
///    the most buttons first (the rightmost of equals), keeping their galleries and one large
///    button beside them; then the galleries go, then panels collapse to one button;
/// 3. the last panels go into the » menu, and any room that frees goes back to buttons.
///
/// Each removal frees at most one button (or the fixed-width constraint gallery), so the toolbar
/// never leaves a larger gap while something is hidden. The result depends only on `room`
/// (no state from earlier frames), so it never flickers. Nothing is dropped.
pub fn fit(panels: &[PanelSize], room: f32) -> Vec<Plan> {
    let room = if room.is_finite() { room } else { 0.0 };
    if let Some(plans) = shrink(panels, room) {
        return plans;
    }
    // 3. The last panels into the » menu (which takes its own room), as few as it takes; the
    // ones left keep as many buttons as fit.
    for kept in (0..panels.len()).rev() {
        if let Some(mut plans) = shrink(panels.get(..kept).unwrap_or_default(), room - MORE_ROOM) {
            plans.extend(panels.iter().skip(kept).map(|_| Plan::more()));
            return plans;
        }
    }
    panels.iter().map(|_| Plan::more()).collect()
}

/// The room plans take on the toolbar (each panel and its separator).
fn used(plans: &[Plan]) -> f32 {
    plans.iter().filter(|p| p.fit != Fit::More).map(|p| p.width() + PANEL_GAP).sum()
}

/// Steps 1 and 2 of [`fit`]: every panel on the toolbar, or None when even one button each
/// doesn't fit.
fn shrink(panels: &[PanelSize], room: f32) -> Option<Vec<Plan>> {
    let mut plans: Vec<Plan> = panels.iter().map(Plan::full).collect();
    if used(&plans) <= room {
        return Some(plans);
    }
    // 1. Narrow together in one-pixel steps, keeping each button's measured width until it
    // reaches its minimum. The gallery's minimum equals its full width.
    for reduction in 1..=((BUTTON_WORD_MAX_WIDTH - BUTTON_MIN_WIDTH) as usize) {
        for (plan, panel) in plans.iter_mut().zip(panels) {
            for (width, button) in plan.widths.iter_mut().zip(&panel.buttons) {
                *width = (button.width - reduction as f32).max(button.min_width);
            }
        }
        if used(&plans) <= room {
            return Some(plans);
        }
    }
    // 2. One button at a time into the drop-downs: from the panel showing the most (the
    // rightmost of equals), down to one button each. Galleries stay while any large button can go.
    while used(&plans) > room {
        let candidates = || plans.iter().enumerate().filter(|(_, p)| p.fit == Fit::Buttons && (p.shown > 1 || p.width() > COLLAPSED_WIDTH));
        let most = |(i, a): &(usize, &Plan), (j, b): &(usize, &Plan)| a.shown.cmp(&b.shown).then(i.cmp(j));
        let pick = candidates().filter(|(_, p)| !p.gallery_shown() || p.shown > 2).max_by(most).or_else(|| candidates().max_by(most));
        let (i, _) = pick?;
        if let Some(p) = plans.get_mut(i) {
            // The last large button goes before the gallery does: the gallery alone, then collapsed.
            let gallery_alone = p.gallery && p.shown == 2 && p.widths.len() > 1;
            p.shown = p.shown.saturating_sub(1).max(1);
            if p.shown == 1 && !gallery_alone {
                p.fit = Fit::Collapsed;
            }
        }
    }
    Some(plans)
}

/// The width of a group's gallery of small cells, with labels.
pub const GALLERY_WIDTH: f32 = 82.0;

/// Columns of a gallery of small cells: two rows of at least three with labels, one row of at
/// least six without.
pub fn gallery_columns(labels: bool, cells: usize) -> usize {
    if labels { cells.div_ceil(2).max(3) } else { cells.max(6) }
}

/// Rows of the small-icon ribbon's galleries under labelled buttons, filled column by column.
pub const SMALL_ICON_ROWS: usize = 3;

/// How far (points) the pointer must move from where a ribbon button was pressed before the press
/// drags the button. A press released on its button nearer than this runs it however long it was
/// held: egui takes a press held a moment, or moved a few points, for a drag and reports no click,
/// which lost slow or slightly moving clicks.
pub const REORDER_START: f32 = 10.0;

/// Whether the press on `resp` ran it: egui's click, or a press egui took for a drag that was
/// released on it before it moved [`REORDER_START`]. Call it every frame the button is drawn: it
/// keeps how far each press has moved.
pub fn pressed(resp: &egui::Response) -> bool {
    let key = resp.id.with("ribbon_press_travel");
    if resp.dragged() {
        let travel = resp.total_drag_delta().map_or(0.0, egui::Vec2::length);
        let far = resp.ctx.data(|d| d.get_temp::<f32>(key)).unwrap_or(0.0).max(travel);
        resp.ctx.data_mut(|d| d.insert_temp(key, far));
    }
    if resp.clicked() {
        return true;
    }
    if resp.drag_stopped() {
        let far = resp.ctx.data_mut(|d| d.remove_temp::<f32>(key)).unwrap_or(f32::INFINITY);
        let over = resp.ctx.input(|i| i.pointer.latest_pos()).is_some_and(|p| resp.interact_rect.contains(p));
        return far < REORDER_START && over;
    }
    false
}

/// The width of a gallery of `cells` cells. The standard ribbon's has two rows of at least three
/// with labels (one row of at least six without); `small_icons` galleries are three rows high
/// (one without labels) and only as wide as their cells.
pub fn gallery_width(cells: usize, labels: bool, small_icons: bool) -> f32 {
    if small_icons {
        let rows = if labels { SMALL_ICON_ROWS } else { 1 };
        cells.div_ceil(rows).max(1) as f32 * 26.0 - 2.0
    } else if labels {
        GALLERY_WIDTH + gallery_columns(true, cells).saturating_sub(3) as f32 * 27.0
    } else {
        gallery_columns(false, cells) as f32 * 27.0
    }
}

/// Cell `index` of a gallery whose top left corner is `at` (the group's top).
pub fn gallery_cell(at: Pos2, index: usize, labels: bool, small_icons: bool) -> Rect {
    let (column, line, offset, step) = if small_icons {
        let rows = if labels { SMALL_ICON_ROWS } else { 1 };
        (index / rows, index % rows, if labels { 3.0 } else { 10.0 }, vec2(26.0, 21.0))
    } else if !labels {
        (index, 0, 6.0, vec2(27.0, 23.0))
    } else if index < 6 {
        // The default six keep their 3 x 2 places; pinned ones fill further columns top to bottom.
        (index % 3, index / 3, 6.0, vec2(27.0, 23.0))
    } else {
        (3 + (index - 6) / 2, (index - 6) % 2, 6.0, vec2(27.0, 23.0))
    };
    Rect::from_min_size(at + vec2(column as f32 * step.x, offset + line as f32 * step.y), vec2(24.0, 20.0))
}

/// The label row under a group's buttons; the small-icon ribbon's is lower, leaving room for
/// three rows of cells.
pub fn section_height(small_icons: bool) -> f32 {
    if small_icons { 16.0 } else { SECTION_HEIGHT }
}

/// Choose at most two lines at spaces or after `/`, then truncate each line at
/// Unicode character boundaries. An oversized word stays on one line with an ellipsis.
pub fn button_lines(painter: &egui::Painter, label: &str, width: f32) -> Vec<String> {
    let mut lines = label_lines(painter, label, width);
    // Right-to-left labels come in display order (see `bidi`): a line reads from its right end,
    // so a shortened line loses characters on the left, where the ellipsis then goes.
    let rtl = solidcraft_ui_text::bidi::has_rtl(label);
    for line in &mut lines {
        *line = shortened(line, width, rtl, |text| label_width(painter, text));
    }
    lines
}

/// `line` as it fits in `width` by `measure`: whole, or cut at Unicode character boundaries with
/// an ellipsis where the cut is (on the left of a right-to-left line, which comes in display
/// order).
fn shortened(line: &str, width: f32, rtl: bool, measure: impl Fn(&str) -> f32) -> String {
    if measure(line) <= width {
        return line.to_owned();
    }
    let mut line = line.to_owned();
    let cut = |line: &str| if rtl { format!("…{}", line.trim_start()) } else { format!("{}…", line.trim_end()) };
    while !line.is_empty() {
        if rtl {
            line.remove(0);
        } else {
            line.pop();
        }
        if measure(&cut(&line)) <= width {
            break;
        }
    }
    cut(&line)
}

/// The room a group's name keeps beside it for its drop-down arrow.
const SECTION_ARROW_ROOM: f32 = 12.0;

/// A group's name as it is drawn in a label row `room` wide: whole when it fits beside its arrow
/// (the exit group has none), otherwise shortened with an ellipsis, so it never runs past the
/// group's edges (#31460). Measured in the semibold face the name takes when hovered or open, so
/// hovering never changes where it is cut.
pub fn section_label(painter: &egui::Painter, label: &str, room: f32, arrow: bool) -> String {
    let font = crate::type_face::semibold(solidcraft_theme::Tokens::get().font_caption);
    let room = (room - if arrow { SECTION_ARROW_ROOM } else { 0.0 }).max(0.0);
    let measure = |text: &str| painter.layout_no_wrap(text.to_owned(), font.clone(), Color32::PLACEHOLDER).size().x;
    shortened(label, room, solidcraft_ui_text::bidi::has_rtl(label), measure)
}

pub fn label_width(painter: &egui::Painter, text: &str) -> f32 {
    let mut job = egui::text::LayoutJob::simple(
        text.to_owned(),
        FontId::proportional(solidcraft_theme::Tokens::get().font_body),
        // Measured only: the colour plays no part in the width.
        solidcraft_theme::Tokens::get().text,
        f32::INFINITY,
    );
    job.halign = egui::Align::Center;
    painter.layout_job(job).size().x
}

/// A button's width for `label`: its lines wrapped at [`BUTTON_MAX_WIDTH`], or up to
/// [`BUTTON_WORD_MAX_WIDTH`] for a single word that has nowhere to wrap.
pub fn button_width(painter: &egui::Painter, label: &str) -> f32 {
    let widest =
        label_lines(painter, label, BUTTON_MAX_WIDTH - BUTTON_LABEL_PADDING).iter().map(|line| label_width(painter, line)).fold(0.0_f32, f32::max);
    (widest + BUTTON_LABEL_PADDING).clamp(BUTTON_MIN_WIDTH, button_max_width(label))
}

/// The widest a button for `label` may be: [`BUTTON_WORD_MAX_WIDTH`] for one word (no space,
/// slash or line break to wrap at), otherwise [`BUTTON_MAX_WIDTH`].
pub fn button_max_width(label: &str) -> f32 {
    if label.trim().chars().any(|c| c.is_whitespace() || c == '/') { BUTTON_MAX_WIDTH } else { BUTTON_WORD_MAX_WIDTH }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CjkScript {
    Han,
    Hiragana,
    Katakana,
    Other,
}

fn cjk_script(c: char) -> CjkScript {
    match c {
        '\u{3040}'..='\u{309F}' => CjkScript::Hiragana,
        '\u{30A0}'..='\u{30FF}' | '\u{31F0}'..='\u{31FF}' | '\u{FF65}'..='\u{FF9F}' => CjkScript::Katakana,
        '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' | '\u{F900}'..='\u{FAFF}' => CjkScript::Han,
        _ => CjkScript::Other,
    }
}

/// Whether byte offset `end` sits at a word boundary in a spaceless Japanese ribbon label.
pub fn cjk_word_break(label: &str, end: usize) -> bool {
    let (Some(prev), Some(next)) = (label.get(..end).and_then(|s| s.chars().next_back()), label.get(end..).and_then(|s| s.chars().next())) else {
        return false;
    };
    let (a, b) = (cjk_script(prev), cjk_script(next));
    if a == CjkScript::Katakana && b == CjkScript::Katakana {
        let before = label.get(..end).unwrap_or_default();
        return before.ends_with("サーフェス") || before.ends_with("フラット");
    }
    match (a, b) {
        (CjkScript::Han, CjkScript::Katakana)
        | (CjkScript::Katakana, CjkScript::Han | CjkScript::Hiragana)
        | (CjkScript::Hiragana, CjkScript::Han | CjkScript::Katakana) => true,
        (CjkScript::Han, CjkScript::Hiragana) => next == 'を',
        (CjkScript::Other, CjkScript::Katakana | CjkScript::Hiragana) => prev.is_ascii_alphabetic(),
        (CjkScript::Katakana | CjkScript::Hiragana, CjkScript::Other) => next.is_ascii_alphabetic(),
        _ => false,
    }
}

pub fn label_lines(painter: &egui::Painter, label: &str, width: f32) -> Vec<String> {
    if let Some((first, second)) = label.split_once('\n') {
        let first = first.trim();
        let second = second.trim();
        if !first.is_empty() && !second.is_empty() {
            return vec![first.to_owned(), second.to_owned()];
        }
    }
    let measure = |text: &str| label_width(painter, text);
    let normalized = label.split_whitespace().collect::<Vec<_>>().join(" ");
    let label = normalized.as_str();
    if solidcraft_ui_text::bidi::has_rtl(label) {
        // Display-order right-to-left text reads from its end: the first line takes the words
        // at the end of the string, the second line the words before them.
        let breaks = label.char_indices().filter(|(_, c)| c.is_whitespace() || *c == '/').map(|(at, c)| at + c.len_utf8());
        let mut start = label.len();
        for cut in std::iter::once(0).chain(breaks).collect::<Vec<_>>().into_iter().rev() {
            if cut >= start {
                continue;
            }
            if start < label.len() && measure(label.get(cut..).unwrap_or_default().trim()) > width {
                break;
            }
            start = cut;
        }
        let (rest, first) = label.split_at(start);
        let mut lines = vec![first.trim().to_owned()];
        if !rest.trim().is_empty() {
            lines.push(rest.trim().to_owned());
        }
        return lines;
    }
    let has_delimiters = label.chars().any(|c| c.is_whitespace() || c == '/');
    let mut end = 0;
    for (at, ch) in label.char_indices() {
        let next = at + ch.len_utf8();
        let is_break = next == label.len() || ch.is_whitespace() || ch == '/' || (!has_delimiters && cjk_word_break(label, next));
        if !is_break {
            continue;
        }
        if end > 0 && measure(label.get(..next).unwrap_or_default().trim()) > width {
            break;
        }
        end = next;
    }
    let (first, rest) = label.split_at(end);
    let mut lines = vec![first.trim().to_owned()];
    if !rest.trim().is_empty() {
        lines.push(rest.trim().to_owned());
    }
    lines
}

pub fn button_galley(painter: &egui::Painter, label: &str, width: f32, color: Color32) -> std::sync::Arc<egui::Galley> {
    button_galley_weight(painter, label, width, color, false)
}

pub fn button_galley_weight(painter: &egui::Painter, label: &str, width: f32, color: Color32, selected: bool) -> std::sync::Arc<egui::Galley> {
    let lines = button_lines(painter, label, width);
    // Explicit newlines only: egui must never split an oversized word.
    let size = solidcraft_theme::Tokens::get().font_body;
    let mut job = egui::text::LayoutJob::simple(
        lines.join("\n"),
        if selected { crate::type_face::semibold(size) } else { FontId::proportional(size) },
        color,
        f32::INFINITY,
    );
    job.halign = egui::Align::Center;
    // Two lines sit closer than the font's own spacing, so they fit in the button under its
    // icon (#8391).
    if lines.len() > 1
        && let Some(section) = job.sections.first_mut()
    {
        section.format.line_height = Some(size + 2.0);
    }
    painter.layout_job(job)
}

/// The top of a button's label, `height` tall, in the button `whole`: below the icon, raised
/// when it would otherwise run past the button's bottom edge (#8391).
pub fn label_top(whole: Rect, height: f32) -> f32 {
    (whole.top() + BUTTON_LABEL_TOP).min(whole.bottom() - BUTTON_LABEL_BOTTOM - height)
}

/// A group label's inset from the group's edges: the ribbon card's own inset, so their corners
/// are concentric.
pub const CARD_INSET: f32 = 4.0;

/// Where the row publishes its parts in the widget registry: each name is a prefix, followed by
/// a command id or a group's key.
#[derive(Clone, Copy, Debug)]
pub struct Handles<'a> {
    /// A button's centre, under each of these prefixes.
    pub button: &'a [&'a str],
    /// A button's whole rect, and the centre of the command a click on it runs when that is
    /// another (a split button's chosen variant).
    pub button_rect: &'a str,
    /// A split button's menu half, by its split key.
    pub split: &'a str,
    /// A gallery cell, under each of these prefixes.
    pub cell: &'a [&'a str],
    /// A collapsed group's one button.
    pub collapsed: &'a str,
    /// A group's label: its centre, and its rect.
    pub section: &'a str,
    pub section_target: &'a str,
    /// A group's whole rect.
    pub group: &'a str,
    /// A group's label lit for its running command that is in its menu only.
    pub running: &'a str,
    /// What the search points out (one name for every place).
    pub reveal: &'a str,
    /// The » button, and each of its rows by command id.
    pub more: &'a str,
    pub more_row: &'a str,
    /// The counts of groups collapsed, in the » menu, and showing fewer buttons than they have.
    pub collapsed_count: &'a str,
    pub more_count: &'a str,
    pub trimmed_count: &'a str,
    /// A dragged command's ghost under the pointer, and the same when releasing removes it.
    pub drag: &'a str,
    pub drag_remove: &'a str,
}

/// The row as the app describes it this frame.
pub struct Row<'a> {
    /// In order; with `exit`, the last one is the exit group.
    pub groups: Vec<Group<'a>>,
    /// Buttons carry their labels (taller buttons, wider cells).
    pub labels: bool,
    /// Galleries are three rows of small icons, filled column by column, over a lower label row.
    pub small_icons: bool,
    /// The active tab's accent: pressed buttons, open and running labels.
    pub accent: TabAccent,
    /// The last group leaves the mode (Finish): room is always kept for it, it never collapses,
    /// and it moves to the far right when groups go into the » menu.
    pub exit: bool,
    /// The command the search points out.
    pub reveal: Option<Reveal<'a>>,
    /// The » button's hover text.
    pub more_tip: &'a str,
    pub handles: Handles<'a>,
}

/// The command the search points out: a preview while a result is hovered, or a pulse after it
/// started; `strength` is the pulse's, now.
#[derive(Clone, Copy, Debug)]
pub struct Reveal<'a> {
    pub id: &'a str,
    pub preview: bool,
    pub strength: f32,
}

/// One group of buttons, with its label under them.
pub struct Group<'a> {
    /// Its name in handles and ids.
    pub key: &'a str,
    /// Its entry in the » menu.
    pub name: &'a str,
    /// The label under the buttons (the exit group's too).
    pub label: &'a str,
    /// A collapsed group's hover text.
    pub tip: &'a str,
    /// The buttons it may show, in order.
    pub buttons: Vec<Button<'a>>,
    /// Its gallery of small cells after the buttons, shown or handed to its menu together.
    pub cells: Vec<Button<'a>>,
    /// Every command of the group, in its menu or not.
    pub commands: Vec<&'a str>,
    /// A collapsed group's icon (a kit icon name).
    pub icon: Option<&'a str>,
    /// Its label and collapsed button open its menu.
    pub enabled: bool,
    /// Its menu is open.
    pub open: bool,
    /// The command running now, lit on the label while it is in the menu only.
    pub running: Option<&'a str>,
    /// The rows it lists in the » menu.
    pub more: Vec<crate::Item>,
}

/// A command button (or a gallery cell).
pub struct Button<'a> {
    /// The command it stands for (its handles).
    pub id: &'a str,
    /// What a click runs: `id`, or a split button's chosen variant.
    pub run: &'a str,
    /// Its label, already translated (not drawn without labels).
    pub label: &'a str,
    /// Its accessible name.
    pub name: &'a str,
    /// A kit icon name.
    pub icon: &'a str,
    pub size: ButtonSize,
    pub enabled: bool,
    /// A planned tool may open an options panel while keeping its ribbon artwork faded.
    pub planned: bool,
    pub pressed: bool,
    /// It leaves the mode: never shown pressed.
    pub exit: bool,
    /// A menu half under the button (its variants), with its key, title and accessible name.
    pub split: Option<Split<'a>>,
    /// The app paints its background and label itself, after the row (`Drawn::background`).
    pub app_paints: bool,
    /// The other commands it stands for (a split button's variants), in the search's eyes.
    pub covers: &'a [&'a str],
}

#[derive(Clone, Copy, Debug)]
pub struct Split<'a> {
    pub key: &'a str,
    pub title: &'a str,
    pub name: &'a str,
}

/// Where a command was started from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Button,
    Cell,
    More,
}

/// What the user chose on the row this frame, in the order it happened.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Run command `id`, from `rect`.
    Run { id: String, rect: Rect, place: Place },
    /// A button's or cell's menu, at `at`.
    Menu { id: String, at: Pos2 },
    /// Group `group`'s label was clicked: open its menu, or close it when open.
    Section { group: usize },
    /// Group `group`'s collapsed button was clicked: open its menu.
    Open { group: usize },
    /// Command `id` was dropped in group `group`, before button `before` (None: at its end).
    Drop { id: String, group: usize, before: Option<String> },
}

/// A button the row drew, for the app's own part of it (hover text, drags, its menu half's menu).
pub struct Drawn {
    pub group: usize,
    /// Its place in the group's buttons (or cells).
    pub index: usize,
    pub cell: bool,
    /// The whole button, and the part that runs it (less a split button's menu half).
    pub whole: Rect,
    pub rect: Rect,
    pub response: egui::Response,
    /// A split button's menu half.
    pub split: Option<egui::Response>,
    /// An `app_paints` button's paint, for [`paint_deferred`].
    pub deferred: Option<Deferred>,
}

/// A group drawn on the row.
pub struct GroupOut {
    pub group: usize,
    /// The whole group, and its label.
    pub rect: Rect,
    pub label: Rect,
    pub label_response: egui::Response,
    /// Drawn as its one collapsed button.
    pub collapsed: bool,
    /// Shows fewer buttons than it has.
    pub trimmed: bool,
    /// How many of its buttons show, and whether its cells do.
    pub buttons: usize,
    pub cells: bool,
    /// The place of each button shown, and of the gallery when it shows.
    pub slots: Vec<Rect>,
    /// Its label or collapsed button is hovered, and it has a menu.
    pub hot: bool,
    /// The search previews a command that is in its menu only.
    pub previewed: bool,
}

/// The row drawn.
pub struct Out {
    pub actions: Vec<Action>,
    pub groups: Vec<GroupOut>,
    pub buttons: Vec<Drawn>,
    /// Picks from the shared overflow menu, including secondary and context actions.
    pub menu_picked: Vec<crate::Item>,
    /// Shared overflow responses retained for host drag payloads and action anchors.
    pub menu_rows: Vec<(crate::Item, egui::Response)>,
}

/// The dropdown chevron every ribbon menu shares.
pub fn dropdown_arrow(painter: &egui::Painter, at: Pos2, ink: Color32) {
    crate::dropdown_indicator(painter, Rect::from_center_size(at, vec2(10.0, 10.0)), ink);
}

/// The search's mark on `rect`: an outline in the accent, `strength` of the pulse, filled with
/// its soft colour when `fill`.
pub fn paint_reveal(painter: &egui::Painter, rect: Rect, accent: &TabAccent, strength: f32, fill: bool) {
    if strength <= 0.0 {
        return;
    }
    let t = Tokens::get();
    painter.rect(
        rect,
        t.radius_sm,
        if fill { accent.soft.gamma_multiply(strength) } else { Color32::TRANSPARENT },
        Stroke::new(2.0, accent.color.gamma_multiply(strength)),
        egui::StrokeKind::Inside,
    );
}

/// A centred single line of ribbon text at `at`, on whole pixels.
pub fn text(ui: &egui::Ui, at: Pos2, text: &str, size: f32, color: Color32, bold: bool) {
    let text = egui::RichText::new(text).size(size).color(color);
    let text = if bold { text.semibold() } else { text };
    let galley = egui::WidgetText::from(text).into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button);
    galley_at(ui, at, galley, color);
}

/// `galley` centred at `at`, on whole pixels.
pub fn galley_at(ui: &egui::Ui, at: Pos2, galley: std::sync::Arc<egui::Galley>, color: Color32) {
    let origin = at - galley.size() / 2.0;
    let ppp = ui.ctx().pixels_per_point().max(0.5);
    let origin = pos2((origin.x * ppp).round() / ppp, (origin.y * ppp).round() / ppp);
    ui.painter().galley(origin, galley, color);
}

/// The colour a command's icon means, for a pressed gallery cell on the default accent.
fn icon_accent(icon: &str) -> Color32 {
    crate::icons::primary(icon, solidcraft_theme::is_dark(), solidcraft_theme::vision())
}

fn handle(prefix: &str, key: &str) -> String {
    format!("{prefix}{key}")
}

/// The side of a button's icon: the room around it, so the icon reads at a glance (#22061). 28
/// points above a label, where the icon, centred 16 points down, ends where a two-line label
/// (raised to fit the button, [`label_top`]) starts, and 32 points in an icon-only button, which
/// fits its 36 points of height. The exit button takes the same room as the others.
pub fn button_icon_side(labels: bool) -> f32 {
    if labels { 28.0 } else { 32.0 }
}

/// Draws the groups in `rect`, fitting them to its width. Overflow groups are shared menu
/// definitions; `more_items` may provide entries in place of each group's default commands.
pub fn show(ui: &mut egui::Ui, row: &Row, rect: Rect, more_items: &mut dyn FnMut(usize) -> Option<Vec<crate::Item>>) -> Out {
    let t = Tokens::get();
    let painter = ui.painter().clone();
    let labels = row.labels;
    let h = &row.handles;
    let button_height = if labels { BUTTON_HEIGHT } else { ICON_BUTTON_HEIGHT };
    let group_height = if labels { GROUP_HEIGHT } else { ICON_GROUP_HEIGHT };
    let (top, right) = (rect.top(), rect.right());
    let mut px = rect.left();
    let sizes: Vec<PanelSize> = row
        .groups
        .iter()
        .map(|g| {
            let mut buttons: Vec<ButtonSize> = g.buttons.iter().map(|b| b.size).collect();
            if !g.cells.is_empty() {
                // Pinned constraints join the gallery, which widens a column at a time.
                let width = gallery_width(g.cells.len(), labels, row.small_icons);
                buttons.push(ButtonSize { width, min_width: width });
            }
            PanelSize { buttons, gallery: row.small_icons && !g.cells.is_empty() }
        })
        .collect();
    // The exit group follows the last group and always keeps its room, so it stays reachable at
    // every width; when groups go into the » menu it moves to the far right, with a gap of its
    // own before it so the groups on its left collapse before they would touch it.
    let exit_plan = sizes.last().filter(|_| row.exit).map(Plan::full);
    let exit_width = exit_plan.as_ref().map_or(0.0, |p| p.width().max(80.0));
    let exit_gap = if exit_plan.is_some() { 4.0 } else { 0.0 };
    let normal = sizes.len().saturating_sub(usize::from(exit_plan.is_some()));
    let mut plans = fit(sizes.get(..normal).unwrap_or_default(), right - 4.0 - px - exit_width - exit_gap);
    let exit_right = plans.iter().any(|p| p.fit == Fit::More);
    plans.extend(exit_plan);
    solidcraft_ui_registry::publish_count(h.collapsed_count, plans.iter().filter(|p| p.fit == Fit::Collapsed).count() as f64);
    solidcraft_ui_registry::publish_count(h.more_count, plans.iter().filter(|p| p.fit == Fit::More).count() as f64);
    solidcraft_ui_registry::publish_count(
        h.trimmed_count,
        plans.iter().zip(&sizes).filter(|(p, s)| p.fit == Fit::Buttons && p.shown < s.buttons.len()).count() as f64,
    );
    let mut out = Out { actions: Vec::new(), groups: Vec::new(), buttons: Vec::new(), menu_picked: Vec::new(), menu_rows: Vec::new() };
    let mut overflow = Vec::new();
    let accent = row.accent;
    for (gi, (group, plan)) in row.groups.iter().zip(plans).enumerate() {
        if plan.fit == Fit::More {
            overflow.push(gi);
            continue;
        }
        // A group left with no buttons (all moved away) is drawn collapsed too: one button that
        // opens its menu, so its commands never vanish from the row (#7166).
        let collapsed = plan.fit == Fit::Collapsed || (group.buttons.is_empty() && group.cells.is_empty() && !group.commands.is_empty());
        let trimmed = plan.shown < plan.widths.len();
        let exit = row.exit && gi + 1 == row.groups.len();
        let width = if exit { exit_width } else { plan.width() };
        if exit && exit_right {
            px = right - exit_width;
            painter.line_segment([pos2(px, top), pos2(px, rect.bottom() - 1.0)], t.tertiary_border(t.border));
        }
        let button_widths = plan.visible();
        let drawn = if collapsed { 0 } else { button_widths.len() };
        // The gallery keeps its place while large buttons go to the drop-down.
        let cells = !collapsed && (plan.gallery_shown() || (!group.cells.is_empty() && drawn == plan.widths.len()));
        let large_drawn = drawn.saturating_sub(usize::from(cells));
        // Buttons narrower than the group's minimum width (a one-button group) are centred.
        let buttons_width = button_widths.iter().take(drawn).sum::<f32>() + drawn.saturating_sub(1) as f32 * BUTTON_GAP;
        let inset = if drawn == 0 { 0.0 } else { ((width - 8.0 - buttons_width) / 2.0).max(0.0).floor() };
        let bx = px + 4.0 + inset;
        let free_x = bx + buttons_width + BUTTON_GAP;
        let free = Rect::from_min_size(pos2(free_x, top + 2.0), vec2((px + width - 4.0 - free_x).max(0.0), button_height));
        let fresp = ui.interact(free, ui.scope_id().with(("panel_free", group.key)), if collapsed { Sense::click() } else { Sense::hover() });
        let collapsed_hovered = collapsed && fresp.hovered();
        let mut slot_x = bx;
        let slots: Vec<Rect> = button_widths
            .iter()
            .take(drawn)
            .map(|w| {
                let slot = Rect::from_min_size(pos2(slot_x, top + 2.0), vec2(*w, button_height));
                slot_x += w + BUTTON_GAP;
                slot
            })
            .collect();
        if collapsed {
            // One button: the group's icon over a caret; it opens the group's menu.
            let br = Rect::from_center_size(free.center(), vec2((width - 8.0).max(0.0), button_height));
            solidcraft_ui_registry::publish_handle(&handle(h.collapsed, group.key), br.center());
            if fresp.hovered() && group.enabled {
                painter.rect_filled(br, t.radius_sm, t.hover);
            }
            if let Some(icon) = group.icon {
                let icon_rect = Rect::from_center_size(br.center() - vec2(0.0, 3.0), vec2(26.0, 26.0));
                crate::tint::button(&painter, br, t.radius_sm, t.toolbar, group.enabled);
                crate::tint::icon(&painter, icon_rect, icon, f32::from(t.icon.a()) / 255.0);
            }
            dropdown_arrow(&painter, pos2(br.center().x, br.bottom() - 3.0), t.text_dim);
            if fresp.backing_on_hover_text(group.tip).clicked() && group.enabled {
                out.actions.push(Action::Open { group: gi });
            }
        }
        let mut button_x = bx;
        for (bi, (b, button_width)) in group.buttons.iter().zip(button_widths.iter().copied()).take(large_drawn).enumerate() {
            let whole = Rect::from_min_size(pos2(button_x, top + 2.0), vec2(button_width, button_height));
            button_x += button_width + BUTTON_GAP;
            let mut br = whole;
            if b.split.is_some() {
                if labels {
                    br.max.y = whole.top() + 32.0;
                } else {
                    br.max.x -= 14.0;
                }
            }
            let (br_radius, ar_radius) = if b.split.is_some() {
                let r = t.radius_sm;
                if labels {
                    (egui::CornerRadius { nw: r, ne: r, sw: 0, se: 0 }, egui::CornerRadius { nw: 0, ne: 0, sw: r, se: r })
                } else {
                    (egui::CornerRadius { nw: r, ne: 0, sw: r, se: 0 }, egui::CornerRadius { nw: 0, ne: r, sw: 0, se: r })
                }
            } else {
                (egui::CornerRadius::same(t.radius_sm), egui::CornerRadius::same(t.radius_sm))
            };
            let resp = ui.interact(br, ui.scope_id().with(("cmd", b.id)), Sense::click_and_drag());
            for prefix in h.button {
                solidcraft_ui_registry::publish_handle(&handle(prefix, b.id), br.center());
            }
            solidcraft_ui_registry::publish_rect(&handle(h.button_rect, b.id), whole);
            if b.run != b.id {
                solidcraft_ui_registry::publish_handle(&handle(h.button_rect, b.run), br.center());
            }
            if resp.secondary_clicked() {
                out.actions.push(Action::Menu { id: b.id.to_string(), at: resp.interact_pointer_pos().unwrap_or(br.left_bottom()) });
            }
            let background = painter.add(egui::Shape::Noop);
            let split_id = b.split.map(|s| ui.scope_id().with(("family", s.key)));
            let split_open = split_id.is_some_and(|id| crate::Menu::is_open(ui.ctx(), id.with("shared_menu")));
            let br_active = !b.exit && (resp.is_pointer_button_down_on() || b.pressed);
            let neutral = if br_active {
                egui::Shape::Rect(egui::epaint::RectShape::new(br, br_radius, accent.soft, Stroke::new(1.0, accent.color), egui::StrokeKind::Inside))
            } else if resp.hovered() && b.enabled {
                egui::Shape::rect_filled(br, br_radius, t.hover)
            } else {
                egui::Shape::Noop
            };
            if !b.app_paints {
                painter.set(background, neutral.clone());
            }
            if let Some(r) = row.reveal.filter(|r| r.id == b.id || r.id == b.run || (b.split.is_some() && b.covers.contains(&r.id))) {
                paint_reveal(&painter, whole, &accent, r.strength, true);
                solidcraft_ui_registry::publish_rect(h.reveal, whole);
            }
            let side = button_icon_side(labels);
            let icon_rect =
                Rect::from_center_size(pos2(br.center().x, whole.top() + if labels { 16.0 } else { button_height / 2.0 }), vec2(side, side));
            crate::tint::button(&painter, whole, t.radius_sm, t.toolbar, b.enabled);
            crate::tint::icon(&painter, icon_rect, b.icon, if b.enabled && !b.planned { 1.0 } else { 0.35 });
            if !b.app_paints {
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled() && b.enabled, b.name));
            }
            if pressed(&resp) && b.enabled {
                out.actions.push(Action::Run { id: b.run.to_string(), rect: whole, place: Place::Button });
            }
            let mut drawn_button = Drawn { group: gi, index: bi, cell: false, whole, rect: br, response: resp, split: None, deferred: None };
            if b.app_paints {
                let label_slot = painter.add(egui::Shape::Noop);
                drawn_button.deferred = Some(Deferred {
                    response: drawn_button.response.clone(),
                    painter: painter.clone(),
                    rect: whole,
                    background,
                    label_slot,
                    neutral,
                });
            } else if let (Some(s), Some(split_id)) = (b.split, split_id) {
                let ar = if labels {
                    Rect::from_min_max(pos2(whole.left(), br.bottom() + 1.0), pos2(whole.right(), whole.top() + 49.0))
                } else {
                    Rect::from_min_max(pos2(br.right() + 1.0, whole.top()), whole.right_bottom())
                };
                let arrow = ui.interact(ar, split_id, Sense::click());
                solidcraft_ui_registry::publish_handle(&handle(h.split, s.key), ar.center());
                let ar_active = arrow.is_pointer_button_down_on() || split_open;
                if ar_active {
                    painter.rect(ar, ar_radius, accent.soft, Stroke::new(1.0, accent.color), egui::StrokeKind::Inside);
                } else if arrow.hovered() {
                    painter.rect_filled(ar, ar_radius, t.hover);
                }
                if (drawn_button.response.hovered() && b.enabled) || arrow.hovered() {
                    if !br_active && !ar_active {
                        painter.rect_stroke(br.union(ar), t.radius_sm, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
                        let divider = if labels {
                            [pos2(whole.left() + 1.0, br.bottom() + 0.5), pos2(whole.right() - 1.0, br.bottom() + 0.5)]
                        } else {
                            [pos2(br.right() + 0.5, whole.top() + 1.0), pos2(br.right() + 0.5, whole.bottom() - 1.0)]
                        };
                        painter.line_segment(divider, Stroke::new(1.0, t.border));
                    } else if br_active && !ar_active {
                        painter.rect_stroke(ar, ar_radius, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
                    } else if ar_active && !br_active {
                        painter.rect_stroke(br, br_radius, Stroke::new(1.0, t.border), egui::StrokeKind::Inside);
                    }
                }
                if labels {
                    let galley = button_galley(&painter, s.title, ar.width() - 16.0, t.text);
                    painter.galley(pos2(ar.center().x - 4.0, label_top(whole, galley.size().y)), galley, t.text);
                    dropdown_arrow(&painter, pos2(ar.right() - 6.0, ar.center().y), t.text_dim);
                } else {
                    dropdown_arrow(&painter, ar.center(), t.text_dim);
                }
                arrow.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, s.name));
                drawn_button.split = Some(arrow);
            } else if labels {
                let color = if b.enabled && !b.planned { t.text } else { t.text_dim };
                let galley = button_galley(&painter, b.label, whole.width() - BUTTON_LABEL_PADDING, color);
                painter.galley(pos2(whole.center().x, label_top(whole, galley.size().y)), galley, t.text);
            }
            drag_onto(&painter, &drawn_button.response, b.id, Some(br), gi, &mut out.actions);
            out.buttons.push(drawn_button);
        }
        if cells {
            // A quiet rule sets the gallery apart from the large button before it.
            t.secondary_line(
                &painter,
                [pos2(button_x - 1.5, top + 8.0), pos2(button_x - 1.5, top + button_height.min(46.0))],
                t.toolbar.lerp_to_gamma(t.border, 0.5),
            );
            for (index, c) in group.cells.iter().enumerate() {
                let cell = gallery_cell(pos2(button_x, top), index, labels, row.small_icons);
                let resp = ui.interact(cell, ui.scope_id().with(("cmd", c.id)), Sense::click_and_drag());
                let (fill, stroke) = if c.pressed {
                    if accent.color == t.accent {
                        (t.panel.lerp_to_gamma(icon_accent(c.icon), 0.18), icon_accent(c.icon))
                    } else {
                        (accent.soft, accent.color)
                    }
                } else if resp.hovered() && c.enabled {
                    (t.hover, t.border)
                } else {
                    (t.panel, t.border)
                };
                painter.rect(cell, t.radius_sm, fill, Stroke::new(1.0, stroke), egui::StrokeKind::Inside);
                if let Some(r) = row.reveal.filter(|r| r.id == c.id) {
                    paint_reveal(&painter, cell, &accent, r.strength, true);
                    solidcraft_ui_registry::publish_rect(h.reveal, cell);
                }
                crate::tint::button(&painter, cell, t.radius_sm, fill, c.enabled);
                crate::tint::icon(&painter, Rect::from_center_size(cell.center(), vec2(15.0, 15.0)), c.icon, if c.enabled { 1.0 } else { 0.35 });
                for prefix in h.cell {
                    solidcraft_ui_registry::publish_target(&handle(prefix, c.id), cell);
                }
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, c.enabled, c.name));
                if resp.secondary_clicked() {
                    out.actions.push(Action::Menu { id: c.id.to_string(), at: resp.interact_pointer_pos().unwrap_or(cell.left_bottom()) });
                }
                if pressed(&resp) && c.enabled {
                    out.actions.push(Action::Run { id: c.id.to_string(), rect: cell, place: Place::Cell });
                }
                drag_onto(&painter, &resp, c.id, None, gi, &mut out.actions);
                out.buttons.push(Drawn { group: gi, index, cell: true, whole: cell, rect: cell, response: resp, split: None, deferred: None });
            }
        }
        // The label row is also the group's menu button. The group area ends 1 px above the
        // card's bottom edge, so the highlight is CARD_INSET from the card's bottom edge (and
        // from its left edge in the first group): its corner is concentric with the card's.
        let lr = Rect::from_min_size(
            pos2(px + CARD_INSET, top + group_height - section_height(row.small_icons) - (CARD_INSET - 1.0)),
            vec2((width - 2.0 * CARD_INSET).max(0.0), section_height(row.small_icons)),
        );
        let lresp = ui.interact(lr, ui.scope_id().with(("panel", group.key)), Sense::click());
        solidcraft_ui_registry::publish_handle(&handle(h.section, group.key), lr.center());
        solidcraft_ui_registry::publish_target(&handle(h.section_target, group.key), lr);
        // The commands this group has only in its menu (not drawn as a button or cell).
        let drawn_ids: Vec<&str> = group
            .buttons
            .iter()
            .take(large_drawn)
            .flat_map(|b| if b.covers.is_empty() { vec![b.id] } else { b.covers.to_vec() })
            .chain(group.cells.iter().filter(|_| cells).map(|c| c.id))
            .collect();
        let hidden = |id: &str| group.commands.contains(&id) && !drawn_ids.contains(&id);
        let hidden_running = group.running.is_some_and(hidden);
        let hidden_reveal = row.reveal.filter(|r| hidden(r.id));
        let hot = lresp.hovered() && group.enabled;
        if hidden_running && !group.open {
            // Its command runs from the menu: the label shows it like a pressed button.
            painter.rect(lr, t.radius_sm, accent.soft, Stroke::new(1.0, accent.color), egui::StrokeKind::Inside);
            solidcraft_ui_registry::publish_rect(&handle(h.running, group.key), lr);
        } else if group.open || hot {
            painter.rect_filled(lr, t.radius_sm, if group.open { accent.soft } else { t.hover });
        }
        if let Some(r) = hidden_reveal.filter(|r| !r.preview) {
            paint_reveal(&painter, lr, &accent, r.strength, true);
            solidcraft_ui_registry::publish_rect(h.reveal, lr);
        }
        let open = group.open || hidden_running;
        let font = if open || hot { crate::type_face::semibold(t.font_caption) } else { FontId::proportional(t.font_caption) };
        let label = section_label(&painter, group.label, lr.width(), !exit);
        let label_width = painter.layout_no_wrap(label.clone(), font, t.text_dim).size().x;
        let ink = if open { accent.ink } else { t.text_dim };
        text(ui, lr.center() - vec2(if exit { 0.0 } else { 6.0 }, 0.0), &label, t.font_caption, ink, open || hot);
        if !exit {
            dropdown_arrow(&painter, pos2(lr.center().x + label_width / 2.0 + 1.0, lr.center().y + 0.5), ink);
        }
        if lresp.clicked() && group.enabled {
            out.actions.push(Action::Section { group: gi });
        }
        let group_rect = Rect::from_min_max(pos2(px, top + 2.0), pos2(px + width, rect.bottom()));
        solidcraft_ui_registry::publish_rect(&handle(h.group, group.key), group_rect);
        // Dropped on the group's free space (all of a collapsed group): the command goes to its
        // end. Labels, gaps and margins append; buttons keep their insert-before target. The
        // current layer counts, so a menu covering the group is no drop target.
        let over_button = ui.input(|input| input.pointer.hover_pos()).is_some_and(|p| slots.iter().any(|slot| slot.contains(p)));
        if !over_button && ui.rect_contains_pointer(group_rect) && egui::DragAndDrop::payload::<DragPayload>(ui.ctx()).is_some() {
            crate::insertion_marker(&painter, group_rect.right() - 4.0, top + 4.0, top + 38.0);
            if ui.input(|input| input.pointer.any_released())
                && let Some(d) = egui::DragAndDrop::take_payload::<DragPayload>(ui.ctx())
            {
                out.actions.push(Action::Drop { id: d.id.clone(), group: gi, before: None });
            }
        }
        out.groups.push(GroupOut {
            group: gi,
            rect: group_rect,
            label: lr,
            label_response: lresp,
            collapsed,
            trimmed,
            buttons: large_drawn,
            cells,
            slots,
            hot: group.enabled && !exit && (hot || collapsed_hovered),
            previewed: hidden_reveal.is_some_and(|r| r.preview),
        });
        px += width;
        painter.line_segment([pos2(px, top + 4.0), pos2(px, top + group_height - 3.0)], t.tertiary_border(t.border));
        px += PANEL_GAP;
    }
    if !overflow.is_empty() {
        let at = Rect::from_min_size(pos2(px.min(right - exit_width - 40.0), top + 4.0), vec2(38.0, button_height));
        ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
            let response = crate::text_button(ui, "\u{bb}", true);
            solidcraft_ui_registry::publish_target(h.more, response.rect);
            if response.clicked() || crate::Menu::response_is_open(&response) {
                let entries = overflow
                    .iter()
                    .filter_map(|&gi| {
                        let group = row.groups.get(gi)?;
                        let items = more_items(gi).unwrap_or_else(|| {
                            group
                                .more
                                .iter()
                                .map(|r| {
                                    let mut item = r.clone();
                                    item.aliases.push(handle(h.more_row, &r.id));
                                    item.params = Some(serde_json::json!({"ribbon_fallback":true}));
                                    item
                                })
                                .collect()
                        });
                        Some(crate::Item::submenu(&format!("ribbon:overflow:{gi}"), group.name, "", items))
                    })
                    .collect::<Vec<_>>();
                let output = crate::Menu::button_items_output(&response, &entries);
                if let Some(picked) = output.picked {
                    if picked.params.as_ref().and_then(|p| p.get("ribbon_fallback")).and_then(serde_json::Value::as_bool) == Some(true) {
                        let rect = output.rows.iter().find(|(item, _)| item == &picked).map_or(response.rect, |(_, row)| row.rect);
                        out.actions.push(Action::Run { id: picked.id.clone(), rect, place: Place::More });
                    } else {
                        out.menu_picked.push(picked);
                    }
                }
                out.menu_rows.extend(output.rows);
            }
            response.backing_on_hover_text(row.more_tip);
        });
    }
    out
}

/// The tab row's height.
pub const TAB_ROW_HEIGHT: f32 = 30.0;

/// Where the tab row publishes its parts: each prefix is followed by a tab's id (or alias) or an
/// action's id.
#[derive(Clone, Copy, Debug)]
pub struct TabHandles<'a> {
    /// A tab's rect as a target, and the centre of each of its aliases.
    pub tab: &'a str,
    /// A tab's rect.
    pub tab_rect: &'a str,
    /// The + button.
    pub add: &'a str,
    /// Each action button after the search field.
    pub action: &'a str,
}

/// One tab.
#[derive(Clone, Copy, Debug)]
pub struct Tab<'a> {
    /// Its name in handles and ids.
    pub id: &'a str,
    /// Its label, already translated.
    pub label: &'a str,
    pub accent: TabAccent,
    /// It stands for what is being edited (a sketch): set apart and drawn loudest when selected.
    pub contextual: bool,
    /// Other names it is published under (tabs it took over).
    pub aliases: &'a [&'a str],
}

/// A button after the search field, with its label; `ready` says why it can't run now.
#[derive(Clone, Copy, Debug)]
pub struct TabButton<'a> {
    pub id: &'a str,
    pub label: &'a str,
    pub ready: Result<(), &'a str>,
}

/// The tab row as the app describes it this frame.
pub struct Tabs<'a> {
    pub tabs: Vec<Tab<'a>>,
    /// The selected tab's id.
    pub active: &'a str,
    /// The + button after the last tab, with its hover text (None: no + button).
    pub add: Option<&'a str>,
    /// Whether the app's menu is open from this rect now: the + button then shows held.
    pub menu_open_from: &'a dyn Fn(Rect) -> bool,
    /// Room kept at the right for the search field (0: the field is elsewhere).
    pub search_width: f32,
    /// Buttons after the search field.
    pub buttons: Vec<TabButton<'a>>,
    /// The ribbon is a floating card: rounder tabs, concentric with its corners.
    pub floating: bool,
    /// The row's bottom edge as a 2 px line in this colour (a contextual tab is selected), or
    /// the quiet separator.
    pub underline: Option<Color32>,
    pub handles: TabHandles<'a>,
}

/// What the user chose on the tab row this frame.
#[derive(Clone, Debug, PartialEq)]
pub enum TabAction {
    /// Tab `index` was clicked; `already`: it was the selected one.
    Select { index: usize, already: bool },
    /// A tab's menu, at `at`.
    Menu { at: Pos2 },
    /// The + button, at `rect`: open (or close) the app's menu from it.
    Add { rect: Rect },
    /// A button after the search field.
    Run { id: String },
}

/// The tab row drawn: what was chosen, and where the search field goes.
pub struct TabsOut {
    pub actions: Vec<TabAction>,
    pub search: Rect,
}

/// How one tab is painted: its fill, its label colour and an outline (`Color32::TRANSPARENT` for
/// none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabStyle {
    pub fill: Color32,
    pub ink: Color32,
    pub outline: Color32,
}

/// A contextual tab is the loudest tab when it is selected: the solid accent pill. Unselected,
/// it looks like any unselected tab with its accent as an outline, so it still marks the context
/// without outshining the selected tab. Ordinary tabs use the soft accent when selected and the
/// hover colour when hovered.
pub fn tab_style(t: &Tokens, accent: TabAccent, contextual: bool, active: bool, hovered: bool) -> TabStyle {
    let idle = if hovered { t.hover } else { Color32::TRANSPARENT };
    let (fill, ink, outline) = match (contextual, active) {
        (true, true) => (accent.color, accent.on_fill(t), Color32::TRANSPARENT),
        (true, false) => (idle, t.text, accent.color),
        (false, true) => (accent.soft, accent.ink, Color32::TRANSPARENT),
        (false, false) => (idle, t.text, Color32::TRANSPARENT),
    };
    TabStyle { fill, ink, outline }
}

/// The width of a tab or tab-row button labelled `label`.
fn tab_width(ui: &egui::Ui, label: &str) -> f32 {
    let t = Tokens::get();
    ui.painter().layout_no_wrap(label.to_string(), crate::type_face::semibold(t.font_button), t.text).size().x + 24.0
}

/// Draws the tab row in `row`: the tabs (scrolled sideways when they don't fit), the + button,
/// room for the search field and the buttons after it.
pub fn tabs(ui: &mut egui::Ui, row_data: &Tabs, row: Rect) -> TabsOut {
    let t = Tokens::get();
    let h = &row_data.handles;
    let widths: Vec<f32> = row_data.tabs.iter().map(|tab| tab_width(ui, tab.label)).collect();
    let inset = CARD_INSET;
    let add_size = TAB_ROW_HEIGHT - 2.0 * inset;
    let tabs_width: f32 = widths.iter().sum::<f32>()
        + row_data.tabs.len().saturating_sub(1) as f32 * 2.0
        + row_data.tabs.iter().filter(|tab| tab.contextual).count() as f32 * 6.0
        + if row_data.add.is_some() { 2.0 + add_size } else { 0.0 };
    // The first tab and the search field sit the same distance from the card's top, left and right
    // edges, so their outer corners are concentric with the card's corners.
    let corner = if row_data.floating { t.radius_lg.saturating_sub(inset as u8).max(t.radius_sm / 2) } else { t.control_radius.saturating_sub(1) };
    let button_widths: Vec<f32> = row_data.buttons.iter().map(|b| tab_width(ui, b.label)).collect();
    let buttons_width = if row_data.buttons.is_empty() { 0.0 } else { button_widths.iter().sum::<f32>() + 2.0 * t.space_2 };
    let search = Rect::from_min_size(
        pos2(row.right() - row_data.search_width - inset - buttons_width, row.top() + inset),
        vec2(row_data.search_width, TAB_ROW_HEIGHT - 2.0 * inset),
    );
    let mut actions = Vec::new();
    let mut x = search.right() + t.space_2;
    for (b, width) in row_data.buttons.iter().zip(button_widths) {
        let rect = Rect::from_min_size(pos2(x, row.top() + inset), vec2(width, search.height()));
        let response = crate::button_at(ui, b.id, rect, b.label, crate::Button::Enabled(b.ready.is_ok()));
        solidcraft_ui_registry::publish_target(&handle(h.action, b.id), response.rect);
        if response.clicked() {
            actions.push(TabAction::Run { id: b.id.to_string() });
        }
        if let Err(reason) = b.ready {
            response.backing_on_disabled_hover_text(reason);
        }
        x += width + t.space_2;
    }
    // The selected tab is scrolled into view when it or the row's width changes.
    let changed = ui.ctx().data_mut(|d| {
        let id = ui.scope_id().with("visible_tab");
        let state = (row_data.active.to_string(), row.width());
        let changed = d.get_temp::<(String, f32)>(id) != Some(state.clone());
        d.insert_temp(id, state);
        changed
    });
    let end = if row_data.search_width > 0.0 { search.left() - 6.0 } else { row.right() - inset };
    let span = Rect::from_min_max(row.left_top() + vec2(inset, 0.0), pos2(end.max(row.left() + inset), row.bottom()));
    ui.scope_builder(egui::UiBuilder::new().max_rect(span), |ui| {
        ui.set_clip_rect(span);
        // A plain mouse wheel scrolls the tabs sideways, as it does the History bar's strip (#3356).
        ui.style_mut().always_scroll_the_only_direction = true;
        egui::ScrollArea::horizontal()
            .id_salt("ribbon_tabs")
            .animated(false)
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                let (all, _) = ui.allocate_exact_size(vec2(tabs_width, TAB_ROW_HEIGHT), Sense::hover());
                let mut x = all.left();
                for (index, (tab, width)) in row_data.tabs.iter().zip(widths).enumerate() {
                    if tab.contextual {
                        x += 6.0;
                    }
                    let tr = Rect::from_min_size(pos2(x, all.top() + inset), vec2(width, TAB_ROW_HEIGHT - 2.0 * inset));
                    let active = row_data.active == tab.id;
                    if active && changed {
                        ui.scroll_to_rect(tr, Some(egui::Align::Center));
                    }
                    let response = ui.interact(tr, ui.scope_id().with(("tab", tab.id)), Sense::click());
                    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tab.label));
                    let style = tab_style(&t, tab.accent, tab.contextual, active, response.hovered());
                    ui.painter().rect(tr, corner, style.fill, Stroke::new(1.0, style.outline), egui::StrokeKind::Inside);
                    text(ui, tr.center(), tab.label, t.font_button, style.ink, active || tab.contextual);
                    if ui.clip_rect().contains(tr.center()) {
                        // The rectangle published for picking is the strip the clip actually shows:
                        // the last partial tab stops at the clip's edge rather than reaching under
                        // the reserved search field (#22642). Clicks still land on the whole tab.
                        let visible = tr.intersect(ui.clip_rect());
                        solidcraft_ui_registry::publish_target(&handle(h.tab, tab.id), tr);
                        solidcraft_ui_registry::publish_rect(&handle(h.tab_rect, tab.id), visible);
                        for alias in tab.aliases {
                            solidcraft_ui_registry::publish_handle(&handle(h.tab, alias), tr.center());
                        }
                    }
                    if response.clicked() {
                        actions.push(TabAction::Select { index, already: active });
                    }
                    if response.secondary_clicked() {
                        actions.push(TabAction::Menu { at: response.interact_pointer_pos().unwrap_or(tr.left_bottom()) });
                    }
                    x += width + 2.0;
                }
                if let Some(tip) = row_data.add {
                    let pr = Rect::from_min_size(pos2(x, all.top() + inset), vec2(add_size, add_size));
                    if (row_data.menu_open_from)(pr) && !ui.rect_contains_pointer(pr) {
                        ui.painter().rect_filled(pr, t.control_radius, t.hover);
                    }
                    let response = crate::quiet_icon_button_at(ui, pr, "plus", tip);
                    if ui.clip_rect().contains(pr.center()) {
                        solidcraft_ui_registry::publish_target(h.add, pr);
                    }
                    if response.clicked() {
                        // A click leaves no keyboard focus here, as on the tabs, so single-key
                        // shortcuts still work afterwards.
                        response.surrender_focus();
                        actions.push(TabAction::Add { rect: pr });
                    }
                }
            });
    });
    if let Some(color) = row_data.underline {
        ui.painter().line_segment([row.left_bottom() - vec2(0.0, 1.0), row.right_bottom() - vec2(0.0, 1.0)], Stroke::new(2.0, color));
    } else {
        t.secondary_line(
            ui.painter(),
            [row.left_bottom() - vec2(0.0, 0.5), row.right_bottom() - vec2(0.0, 0.5)],
            t.toolbar.lerp_to_gamma(t.border, 0.5),
        );
    }
    TabsOut { actions, search }
}

/// True once the pointer has rested on this row long enough for its tip. egui's shared tooltip
/// grace time lets every row after the first show its tip the moment the pointer reaches it;
/// timing each row's own hover restarts the delay for each newly hovered row instead (#10481).
fn tip_ready(ui: &egui::Ui, resp: &egui::Response) -> bool {
    let ctx = ui.ctx();
    let key = resp.id.with("sc_dropdown_tip");
    if !resp.hovered() {
        ctx.data_mut(|d| d.remove::<(f64, u64)>(key));
        return false;
    }
    let pass = ctx.cumulative_pass_nr();
    let now = ctx.input(|i| i.time);
    let (mut began, seen) = ctx.data(|d| d.get_temp::<(f64, u64)>(key)).unwrap_or((now, 0));
    // A menu that closed and opened again under the pointer starts the delay afresh.
    if seen + 1 < pass {
        began = now;
    }
    ctx.data_mut(|d| d.insert_temp(key, (began, pass)));
    let delay = f64::from(ui.style().interaction.tooltip_delay);
    if now - began < delay {
        ctx.request_repaint_after_secs((delay - (now - began)) as f32);
        return false;
    }
    true
}

/// Fit the illustration beside the menu, or show a compact text hint above or below it.
pub fn illustrated_menu_tip(ui: &egui::Ui, menu: Rect, resp: &egui::Response, compact_text: &str, add: impl FnOnce(&mut egui::Ui)) -> Option<Rect> {
    use crate::{Container, Surface};
    if !tip_ready(ui, resp) {
        return None;
    }
    let ctx = ui.ctx();
    let tip_id = resp.id.with("sc_dropdown_tip_area");
    // Keep the outer edge anchored beside the menu even before the first size is known.
    let size = ctx.read_response(tip_id).map(|r| r.rect.size()).unwrap_or(egui::Vec2::ZERO);
    let screen = ctx.content_rect();
    let gap = Tokens::get().space_6;
    let frame = Container::menu_frame();
    let padding = frame.total_margin().sum();
    let right_room = (screen.right() - menu.right() - gap).max(0.0);
    let left_room = (menu.left() - screen.left() - gap).max(0.0);
    let minimum = padding.x + 96.0;
    let on_right = right_room >= minimum && ((size.x > 0.0 && right_room >= size.x) || right_room >= left_room);
    let room = if on_right { right_room } else { left_room };
    if room < minimum {
        let below = screen.bottom() - menu.bottom() - gap;
        let above = menu.top() - screen.top() - gap;
        let height = ui.text_style_height(&egui::TextStyle::Body) + padding.y;
        let width = (screen.width() - padding.x).min(300.0);
        if below.max(above) < height || width <= 0.0 {
            return None;
        }
        let (y, pivot) =
            if below >= above { (menu.bottom() + gap, egui::Align2::CENTER_TOP) } else { (menu.top() - gap, egui::Align2::CENTER_BOTTOM) };
        let area = Container::new(ctx, Surface::Popup)
            .area(tip_id.with("compact"))
            .order(egui::Order::Tooltip)
            .interactable(false)
            .pivot(pivot)
            .fixed_pos(pos2(screen.center().x, y))
            .default_size(vec2(width + padding.x, height))
            .show(ctx, |ui| {
                Container::new(ctx, Surface::Popup).show_frame(ui, frame, ui.max_rect(), |ui| {
                    ui.set_max_width(width);
                    ui.add(egui::Label::new(compact_text).truncate());
                })
            });
        return Some(area.inner.response.rect);
    }
    let x = if on_right { menu.right() + gap } else { menu.left() - gap };
    let y = resp.rect.top().min((screen.bottom() - size.y).max(screen.top()));
    let area = Container::new(ctx, Surface::Popup)
        .area(tip_id)
        .order(egui::Order::Tooltip)
        .interactable(false)
        .pivot(if on_right { egui::Align2::LEFT_TOP } else { egui::Align2::RIGHT_TOP })
        .fixed_pos(pos2(x, y))
        .show(ctx, |ui| {
            Container::new(ctx, Surface::Popup).show_frame(ui, frame, ui.max_rect(), |ui| {
                ui.set_max_width(room - padding.x);
                add(ui);
            })
        });
    Some(area.inner.response.rect)
}

/// A command being dragged: off a button or cell of the row, or out of a menu.
type DragPayload = crate::ReorderPayload<String>;

/// A command is being dragged along the ribbon or out of a menu.
pub fn dragging(ctx: &egui::Context) -> bool {
    egui::DragAndDrop::has_payload_of_type::<DragPayload>(ctx)
}

/// A row button's or cell's part in dragging: once its press has moved [`REORDER_START`] it starts
/// a drag, shows where a command dragged over a button (`marker`: its rect) goes, and takes one
/// dropped on it.
fn drag_onto(painter: &egui::Painter, resp: &egui::Response, id: &str, marker: Option<Rect>, group: usize, actions: &mut Vec<Action>) {
    if resp.dragged() && !dragging(&resp.ctx) && resp.total_drag_delta().is_some_and(|d| d.length() >= REORDER_START) {
        // Not `dnd_set_drag_payload`, which only takes it on the frame egui starts the drag: this
        // one starts later, once the press has moved far enough.
        egui::DragAndDrop::set_payload(&resp.ctx, DragPayload { id: id.to_string(), from_menu: false });
    }
    if let Some(at) = marker
        && let Some(dragged) = resp.dnd_hover_payload::<DragPayload>()
        && dragged.id != id
    {
        crate::insertion_marker(painter, at.left() - 1.0, at.top() + 2.0, at.bottom() - 2.0);
    }
    if let Some(dragged) = resp.dnd_release_payload::<DragPayload>()
        && dragged.id != id
    {
        actions.push(Action::Drop { id: dragged.id.clone(), group, before: Some(id.to_string()) });
    }
}

/// The end of a ribbon pass while a command is dragged: its icon (`icon_of` its id) follows the
/// pointer, crossed out when releasing it here removes it from the row: a row button dragged off
/// `ribbon` or onto the open `menu`. On release (with nothing `dropped` this pass) the drag ends;
/// returns the command removed.
pub fn drag_end(
    ui: &egui::Ui,
    ribbon: Rect,
    menu: Option<Rect>,
    dropped: bool,
    icon_of: &dyn Fn(&str) -> Option<String>,
    handles: &Handles,
) -> Option<String> {
    let pointer = ui.input(|i| i.pointer.latest_pos());
    let (Some(d), Some(p)) = (egui::DragAndDrop::payload::<DragPayload>(ui.ctx()), pointer) else { return None };
    let leaves = !ribbon.contains(p) || menu.is_some_and(|menu| menu.contains(p));
    let removing = !d.from_menu && leaves;
    if let Some(icon) = icon_of(&d.id) {
        drag_ghost(ui, &icon, p, removing, handles);
    }
    if ui.input(|i| i.pointer.any_released()) && !dropped {
        egui::DragAndDrop::clear_payload(ui.ctx());
        if removing {
            return Some(d.id.clone());
        }
    }
    None
}

/// The dragged command's icon under the pointer, crossed out when releasing removes it.
fn drag_ghost(ui: &egui::Ui, icon: &str, at: Pos2, removing: bool, handles: &Handles) {
    let t = Tokens::get();
    let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, ui.scope_id().with("ribbon_drag_ghost")));
    let r = Rect::from_center_size(at + vec2(14.0, 16.0), vec2(30.0, 30.0));
    p.rect(r, t.radius_sm, t.toolbar.gamma_multiply(0.92), Stroke::new(1.0, if removing { t.error } else { t.accent }), egui::StrokeKind::Inside);
    crate::icons::paint_icon(&p, r.shrink(5.0), icon, f32::from(t.icon.a()) / 255.0);
    if removing {
        let s = Stroke::new(2.0, t.error);
        let x = Rect::from_center_size(r.right_top(), vec2(9.0, 9.0));
        p.circle_filled(x.center(), 7.0, t.toolbar);
        crate::icons::glyphs::cross(&p, x, s);
    }
    solidcraft_ui_registry::publish_handle(if removing { handles.drag_remove } else { handles.drag }, at);
}

/// A button or grid icon the app paints itself after every command of the pass has run, so a
/// state its click changed shows in the same frame: its response, the painter it was drawn
/// with (its layer, clip and opacity), its rect, its shape slots for background and label, and
/// its background as the row would have drawn it.
pub struct Deferred {
    pub response: egui::Response,
    pub painter: egui::Painter,
    pub rect: Rect,
    pub background: egui::layers::ShapeIdx,
    pub label_slot: egui::layers::ShapeIdx,
    pub neutral: egui::Shape,
}

/// How a deferred button looks now, as the app resolves it after its commands ran.
#[derive(Clone, Debug)]
pub struct DeferredLook {
    /// Its command id, in handles.
    pub id: String,
    /// Its effect is on: drawn pressed, its label semibold.
    pub selected: bool,
    /// With `selected`: the effect stays on after its tool closed, so it is underlined without the
    /// pressed fill, which would read as the tool still running (#20663).
    pub kept: bool,
    /// Its tool runs (outlined in the accent) and it keeps a focus ring while focused: the
    /// pressed presentation is on.
    pub running: bool,
    pub focus_ring: bool,
    pub label: Option<String>,
    pub enabled: bool,
    /// Its accessible name, and whether it announces itself on or off.
    pub name: String,
    pub checkable: bool,
    pub accent: TabAccent,
}

/// Paints the deferred buttons as they look now. `namespace` prefixes what is published: each
/// pressed button (`<namespace>:pressed:<id>`), the focused one (`<namespace>:focus:<id>`) and
/// how many are pressed (`<namespace>:pressed`).
pub fn paint_deferred(ui: &egui::Ui, items: Vec<(Deferred, DeferredLook)>, namespace: &str) {
    let t = Tokens::get();
    let mut count = 0;
    for (paint, look) in items {
        let ink = if !look.enabled {
            t.text_dim
        } else if look.selected {
            t.selected_ink
        } else {
            t.text
        };
        let neutral = if look.running {
            egui::Shape::Rect(egui::epaint::RectShape::new(
                paint.rect,
                t.radius_sm,
                look.accent.soft,
                Stroke::new(1.0, look.accent.color),
                egui::StrokeKind::Inside,
            ))
        } else {
            paint.neutral
        };
        let background = if look.selected {
            count += 1;
            solidcraft_ui_registry::publish_target(&format!("{namespace}:pressed:{}", look.id), paint.rect);
            if look.kept {
                egui::Shape::Vec(vec![neutral, crate::persistent_kept_shape(ui, &paint.response, paint.rect)])
            } else {
                crate::persistent_button_shape(ui, &paint.response, paint.rect)
            }
        } else if paint.response.has_focus() && look.focus_ring {
            egui::Shape::Vec(vec![neutral, crate::native_button_focus(ui, &paint.response, paint.rect)])
        } else {
            neutral
        };
        paint.painter.set(paint.background, background);
        if paint.response.has_focus() {
            solidcraft_ui_registry::publish_target(&format!("{namespace}:focus:{}", look.id), paint.rect);
        }
        if let Some(label) = &look.label {
            let galley = button_galley_weight(&paint.painter, label, paint.rect.width() - BUTTON_LABEL_PADDING, ink, look.selected);
            let at = pos2(paint.rect.center().x, label_top(paint.rect, galley.size().y));
            paint.painter.set(paint.label_slot, egui::Shape::galley(at, galley, ink));
        }
        paint.response.widget_info(|| {
            if look.checkable {
                egui::WidgetInfo::selected(egui::Role::Button, look.enabled, look.selected, &look.name)
            } else {
                egui::WidgetInfo::labeled(egui::Role::Button, look.enabled, &look.name)
            }
        });
    }
    solidcraft_ui_registry::publish_count(&format!("{namespace}:pressed"), count as f64);
}

#[cfg(test)]
#[path = "ribbon_tests.rs"]
mod tests;
