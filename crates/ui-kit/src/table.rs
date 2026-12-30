//! Dense editable tables. Geometry and typography share the form label-column tokens.
use super::metrics::*;
use crate::BackingTooltipExt as _;
use crate::{Container, Surface};
use egui::{Response, Ui, vec2};
use solidcraft_theme::Tokens;

// Match the upstream capacity of persisted column widths, including wide configuration tables.
const MAX_COLUMNS: usize = 1024;

/// Plain cell labels yield clicks to the opt-in selection layer. Explicit controls keep them.
pub(super) const CELL_SELECTION: &str = "sc_table_cell_selection";

/// Tag placed on compact table cells so inline cell controls match the tighter row height and inset.
pub(super) const COMPACT_TABLE: &str = "sc_table_compact";

pub(super) fn is_compact_cell(ui: &Ui) -> bool {
    ui.stack().iter().any(|node| node.tags().contains(COMPACT_TABLE))
}

/// Control height inside a compact table row: `control_height - space_4`, leaving `space_2` above
/// and below so editors and dropdowns stay unclipped and clear of adjacent row rules.
pub(super) fn compact_cell_control_height() -> f32 {
    let t = Tokens::get();
    (t.control_height - t.space_4).max(t.font_label + t.space_8).min(t.control_height)
}

/// Control height inside a table cell: `row_height` in regular tables, [`compact_cell_control_height`] in compact ones.
pub(super) fn cell_control_height(ui: &Ui) -> f32 {
    if is_compact_cell(ui) { compact_cell_control_height() } else { row_height() }
}

/// Horizontal text inset inside a table cell: `form_inset` in regular tables, `space_6` in compact ones.
pub(super) fn cell_inset(ui: &Ui) -> f32 {
    let t = Tokens::get();
    if is_compact_cell(ui) { t.space_6.min(t.form_inset) } else { t.form_inset }
}

/// Caller-owned cell coordinates. Row indices count data rows, excluding section bands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CellSelection {
    pub anchor: Option<(usize, usize)>,
    pub focus: Option<(usize, usize)>,
}

impl CellSelection {
    pub fn clear(&mut self) {
        self.anchor = None;
        self.focus = None;
    }

    pub fn is_empty(&self) -> bool {
        self.range().is_none()
    }

    /// The selected coordinate when the selection contains exactly one cell.
    pub fn single(&self) -> Option<(usize, usize)> {
        self.anchor.filter(|anchor| Some(*anchor) == self.focus)
    }

    pub fn range(&self) -> Option<(std::ops::RangeInclusive<usize>, std::ops::RangeInclusive<usize>)> {
        let ((ar, ac), (fr, fc)) = (self.anchor?, self.focus?);
        Some((ar.min(fr)..=ar.max(fr), ac.min(fc)..=ac.max(fc)))
    }

    pub fn contains(&self, row: usize, col: usize) -> bool {
        self.range().is_some_and(|(rows, cols)| rows.contains(&row) && cols.contains(&col))
    }

    fn select(&mut self, cell: (usize, usize), extend: bool) {
        if !extend || self.is_empty() {
            self.anchor = Some(cell);
        }
        self.focus = Some(cell);
    }

    fn clamp(&mut self, rows: usize, columns: usize) {
        if rows == 0 || columns == 0 || self.is_empty() {
            self.clear();
            return;
        }
        for cell in [&mut self.anchor, &mut self.focus].into_iter().flatten() {
            cell.0 = cell.0.min(rows - 1);
            cell.1 = cell.1.min(columns - 1);
        }
    }
}

/// Cell selection is opt-in; existing tables retain their row interactions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionMode {
    Cell,
    Range,
}

struct CellRecord {
    row: usize,
    column: usize,
    rect: egui::Rect,
    response: Response,
}

struct CellSelectionState<'a> {
    selection: &'a mut CellSelection,
    mode: SelectionMode,
}

struct CellPaint {
    painter: egui::Painter,
    fill: egui::layers::ShapeIdx,
    outline: egui::layers::ShapeIdx,
}

struct CellBackground {
    painter: egui::Painter,
    slot: egui::layers::ShapeIdx,
    shapes: Vec<egui::Shape>,
}

/// A column's minimum width is a multiple of the measured form label column.
pub struct Column<'a> {
    label: &'a str,
    width: f32,
    min_content_width: f32,
    icon_only: bool,
    flexible: bool,
    /// A width the user dragged the column to; it replaces the automatic width and stops sharing.
    manual: Option<f32>,
    /// Held at the left edge while the table scrolls sideways.
    frozen: bool,
    /// Held at the right edge behind a vertical divider while the table scrolls sideways.
    frozen_right: bool,
}

impl<'a> Column<'a> {
    pub fn new(label: &'a str, width: f32) -> Self {
        Self { label, width, min_content_width: 0.0, icon_only: false, flexible: false, manual: None, frozen: false, frozen_right: false }
    }

    /// Hold the column at a width the user chose by dragging its header divider.
    pub fn manual_width(mut self, width: Option<f32>) -> Self {
        self.manual = width.filter(|w| w.is_finite() && *w > 0.0);
        self
    }

    /// Whether this column still takes a share of the remaining width: flexible and not dragged.
    fn shares(&self) -> bool {
        self.flexible && self.manual.is_none()
    }

    /// Share the remaining visible table width using this column's width as its weight.
    /// Explicit minimums keep editors usable and allow horizontal scrolling on small cards.
    pub fn flex(mut self) -> Self {
        self.flexible = true;
        self
    }

    /// Retain the column identity for automation without a visible action heading.
    pub fn icon_only(mut self) -> Self {
        self.icon_only = true;
        self
    }

    /// Hold the column at the table's left edge while the other columns scroll sideways beneath
    /// it, as a spreadsheet freezes its first column. Only leading columns freeze: a frozen
    /// column after an unfrozen one scrolls as usual.
    pub fn frozen(mut self) -> Self {
        self.frozen = true;
        self
    }

    /// Hold the column at the table's right edge behind a vertical hairline while the other
    /// columns scroll sideways beneath it. Only trailing columns freeze.
    pub fn frozen_right(mut self) -> Self {
        self.frozen_right = true;
        self
    }

    /// Keep enough room for the measured cell controls, even in a narrow scrolling card.
    pub fn min_content_width(mut self, width: f32) -> Self {
        self.min_content_width = dimension(width);
        self
    }
}

pub struct Table<'a> {
    columns: &'a [Column<'a>],
    widths: Vec<f32>,
    min_width: f32,
    id: String,
    rows: usize,
    empty: String,
    empty_shown: bool,
    reveal: Option<egui::Rect>,
    /// Room left above a revealed row, for whatever covers the top of the scroller.
    reveal_inset: f32,
    /// How far the table is scrolled sideways: frozen columns move right by this much.
    scroll_x: f32,
    /// How wide the table's visible part is.
    view_width: f32,
    selection: Option<SelectionPaint>,
    previous_row: Option<(egui::Rect, bool)>,
    has_groups: bool,
    group_has_rows: bool,
    cell_selection: Option<CellSelectionState<'a>>,
    cells: Vec<CellRecord>,
    cell_paint: Option<CellPaint>,
    cell_rules: Vec<(egui::Painter, egui::layers::ShapeIdx, egui::Rect)>,
    cell_background: CellBackground,
    density: TableDensity,
}

/// One reserved background slot for an entire contiguous selection, below all its cells.
/// Painting the union once avoids alpha overlap and antialiasing seams at row boundaries.
struct SelectionPaint {
    rect: egui::Rect,
    slot: egui::layers::ShapeIdx,
    bar_slot: egui::layers::ShapeIdx,
    painter: egui::Painter,
    hovered: bool,
}

/// Table grid with caller-supplied header actions through Table::headers.
/// Custom cells own their actions; all body rows share the same widths and metrics.
/// Headers are opt-in: omit Table::headers for a headerless card with the same row padding and rules.
pub fn table_custom<'a, R>(ui: &mut Ui, id: &str, columns: &'a [Column<'a>], empty: &str, add: impl FnOnce(&mut Ui, &mut Table<'a>) -> R) -> R {
    table_sized(ui, id, columns, empty, false, add)
}

/// A card whose columns fit its available width. It has no scrolling axes; column minimums
/// yield proportionally when the card cannot accommodate them, keeping the shared cell clips.
pub fn table_fitted<'a, R>(ui: &mut Ui, id: &str, columns: &'a [Column<'a>], empty: &str, add: impl FnOnce(&mut Ui, &mut Table<'a>) -> R) -> R {
    table_sized(ui, id, columns, empty, true, add)
}

fn table_sized<'a, R>(
    ui: &mut Ui,
    id: &str,
    columns: &'a [Column<'a>],
    empty: &str,
    fitted: bool,
    add: impl FnOnce(&mut Ui, &mut Table<'a>) -> R,
) -> R {
    let t = Tokens::get();
    let columns = columns.get(..columns.len().min(MAX_COLUMNS)).unwrap_or_default();
    let mut reveal = None;
    let output = super::CardSurface(t)
        .frame()
        .outer_margin(egui::Margin::same(t.space_12 as i8))
        .show(ui, |ui| {
            egui::ScrollArea::new([!fitted, false])
                .id_salt((if fitted { "table_fitted" } else { "table" }, id))
                .content_margin(egui::Margin::ZERO)
                .auto_shrink([false, true])
                .show_viewport(ui, |ui, viewport| {
                    // ScrollArea snaps its content rect. Measure here, after that rounding and any
                    // enclosing list margins, and never allocate more than the actual viewport.
                    let ppp = ui.ctx().pixels_per_point().max(0.5);
                    let available = (dimension(ui.available_width()).min(viewport.width()) * ppp).floor() / ppp;
                    let mut table = Table {
                        columns,
                        widths: column_widths(ui, columns, available, fitted),
                        min_width: available,
                        id: id.to_owned(),
                        rows: 0,
                        empty: empty.to_owned(),
                        empty_shown: false,
                        reveal: None,
                        reveal_inset: 0.0,
                        scroll_x: viewport.left().max(0.0),
                        view_width: viewport.width(),
                        selection: None,
                        previous_row: None,
                        has_groups: false,
                        group_has_rows: false,
                        cell_selection: None,
                        cells: Vec::new(),
                        cell_paint: None,
                        cell_rules: Vec::new(),
                        cell_background: CellBackground {
                            painter: ui.painter().clone(),
                            slot: ui.painter().add(egui::Shape::Noop),
                            shapes: Vec::new(),
                        },
                        density: TableDensity::Regular,
                    };
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if fitted {
                        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                    }
                    let result = add(ui, &mut table);
                    table.finish_selection();
                    table.finish_cells(ui);
                    if table.is_empty() && !table.empty_shown {
                        table.show_empty(ui);
                    }
                    reveal = table.reveal;
                    result
                })
        })
        .inner;
    solidcraft_ui_registry::publish_rect(&format!("dialog:table:{id}:viewport"), output.inner_rect);
    solidcraft_ui_registry::publish_count(&format!("dialog:table:{id}:content_width"), f64::from(output.content_size.x));
    // The nested horizontal ScrollArea consumes vertical scroll targets too. Request the
    // reveal here so it reaches the card's vertical scroller, only after an explicit action.
    if let Some(rect) = reveal {
        ui.scroll_to_rect(rect, None);
    }
    output.inner
}

/// The narrowest a user can drag a column.
const MANUAL_MIN_WIDTH: f32 = 24.0;

/// Minimum card width, before flexible columns share extra space. Callers can omit
/// low-priority columns until this fits, using the same sizing as the rendered table.
pub fn table_min_width(ui: &Ui, columns: &[Column<'_>]) -> f32 {
    let columns = columns.get(..columns.len().min(MAX_COLUMNS)).unwrap_or_default();
    let t = Tokens::get();
    let frame = egui::Frame::NONE.outer_margin(egui::Margin::same(t.space_12 as i8)).stroke(t.container_border(t.border));
    content_width(&column_widths(ui, columns, 0.0, false)) + frame.total_margin().sum().x
}

fn content_width(widths: &[f32]) -> f32 {
    let t = Tokens::get();
    widths.iter().sum::<f32>() + t.space_8 * (widths.len().saturating_sub(1) + 2) as f32 + t.space_4 * 2.0
}

/// Each column's width in points for a table `available` points wide: dragged columns keep their
/// width, fixed columns measure their heading and controls, and flexible columns share the rest by
/// weight, each frozen at its minimum before the others divide what remains.
fn column_widths(ui: &Ui, columns: &[Column<'_>], available: f32, fitted: bool) -> Vec<f32> {
    let t = Tokens::get();
    let mut widths: Vec<_> = columns
        .iter()
        .map(|c| {
            if let Some(manual) = c.manual {
                dimension(manual).max(MANUAL_MIN_WIDTH)
            } else if c.flexible || c.icon_only {
                c.min_content_width.max(t.control_height)
            } else {
                (header_column(ui, c.label) * dimension(c.width).min(64.0)).max(label_width(ui, c.label)).max(c.min_content_width)
            }
            .min(t.form_card_width * 64.0)
        })
        .collect();
    let fixed: f32 = columns.iter().zip(&widths).filter(|(c, _)| !c.shares()).map(|(_, w)| *w).sum();
    let gaps = t.space_8 * (columns.len().saturating_sub(1) + 2) as f32 + t.space_4 * 2.0;
    let mut remaining = (available - fixed - gaps).max(0.0);
    let mut sharing: Vec<_> = columns.iter().map(|c| c.shares() && dimension(c.width) > 0.0).collect();
    // Freeze columns at their control minimum before sharing the remaining width. The bounded
    // passes also keep a hostile design with many columns from creating an unbounded loop.
    for _ in 0..columns.len().min(64) {
        let weight: f32 = columns.iter().zip(&sharing).filter(|(_, share)| **share).map(|(c, _)| dimension(c.width).min(64.0)).sum();
        if weight <= 0.0 {
            break;
        }
        let available = remaining;
        let mut frozen = false;
        for ((column, width), share) in columns.iter().zip(&mut widths).zip(&mut sharing) {
            if *share && *width > available * dimension(column.width).min(64.0) / weight {
                *share = false;
                remaining = (remaining - *width).max(0.0);
                frozen = true;
            }
        }
        if !frozen {
            for ((column, width), share) in columns.iter().zip(&mut widths).zip(&sharing) {
                if *share {
                    *width = remaining * dimension(column.width).min(64.0) / weight;
                }
            }
            break;
        }
    }
    if fitted {
        let budget = (available - gaps).max(0.0);
        let total: f32 = widths.iter().sum();
        if total > budget {
            for width in &mut widths {
                *width *= budget / total;
            }
        }
    }
    // Round cumulative column edges, not each width independently: independent rounding
    // can add a pixel to an otherwise exactly fitting grid and create a scrollbar. The gaps need
    // not be whole pixels (8 points is 7.5 px at 0.9375), so a fitting grid's last edge could
    // round half a pixel past `available`; it then ends exactly where the gaps leave off (#22382).
    let ppp = ui.ctx().pixels_per_point().max(0.5);
    let last = widths.len().saturating_sub(1);
    let mut edge = 0.0;
    let mut rounded_edge = 0.0;
    for (index, width) in widths.iter_mut().enumerate() {
        edge += *width;
        let mut next = if fitted { (edge * ppp).floor() / ppp } else { (edge * ppp).round() / ppp };
        if index == last && next + gaps > available && edge + gaps <= available + 0.01 {
            next = available - gaps;
        }
        *width = next - rounded_edge;
        rounded_edge = next;
    }
    widths
}

/// Visual options for a hierarchical section band inside [`Table::tree_group`].
pub struct TreeBand<'a> {
    pub key: &'a str,
    pub label: &'a str,
    pub count: usize,
    /// Whether to display the rounded count pill beside the group label.
    pub show_count: bool,
    pub depth: usize,
    /// For each ancestor level `0..depth`, whether a sibling or descendant band continues below.
    pub continuing_levels: &'a [bool],
    pub icon: &'a str,
    pub colour_bar: Option<egui::Color32>,
    pub preserve_case: bool,
    pub trailing_width: f32,
    pub tip: Option<&'a str>,
}

/// Lifecycle state of a hierarchical tree row.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TreeRowState {
    /// A saved/persisted hierarchy item (defaults to [`TreeConnectorStyle::Solid`]).
    #[default]
    Committed,
    /// An uncommitted inline draft item (defaults to [`TreeConnectorStyle::Dotted`]).
    Draft,
}

/// Stroke style for a tree row's own vertical stem and horizontal connector arm.
/// Ancestor continuation lines (`0..depth`) always remain solid because ancestors are committed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeConnectorStyle {
    /// Standard committed connector (`1.25 pt`, `form_dim` at 58% alpha).
    Solid,
    /// Crisp DPI-snapped short dashes for draft rows (`1.25 pt`, `form_dim` at 52% alpha).
    Dotted,
    /// Lighter solid connector (`1.0 pt`, `form_dim` at 32% alpha) for subdued drafts or comparison.
    SubduedSolid,
}

/// Shared horizontal geometry tokens for hierarchical tree bands and tree rows.
///
/// Both [`Table::tree_group`] and [`paint_tree_connector`] / [`tree_row_layout`] derive their X
/// positions from this single source of truth so a group's disclosure chevron and its children's
/// vertical trunk align to `0.0 pt` at every depth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreeMetrics {
    /// Horizontal offset from `table_left` to the depth-0 disclosure chevron / trunk center (`18.0 pt`).
    pub origin_offset: f32,
    /// Horizontal indentation added per nesting level (`14.0 pt`).
    pub indent_step: f32,
    /// Length of the horizontal branch arm from `branch_x` to `connector_end_x` (`8.0 pt`).
    pub connector_arm: f32,
    /// Gap between `connector_end_x` and `content_left` when no leading control slot is present (`8.0 pt`).
    pub content_gap: f32,
    /// Gap before and after an optional leading control slot (`4.0 pt`).
    pub leading_gap: f32,
    /// Maximum visual indentation depth before flattening (`6`).
    pub max_visual_depth: usize,
}

impl TreeMetrics {
    /// Derive tree geometry metrics from the active theme [`Tokens`].
    pub fn from_tokens(t: &Tokens) -> Self {
        Self {
            origin_offset: t.space_16 + t.space_2,
            indent_step: t.space_14,
            connector_arm: t.space_8,
            content_gap: t.space_8,
            leading_gap: t.space_4,
            max_visual_depth: 6,
        }
    }

    /// Convenience helper using [`Tokens::get`].
    pub fn current() -> Self {
        Self::from_tokens(&Tokens::get())
    }

    /// Nesting depth clamped to `self.max_visual_depth`.
    pub fn visual_depth(&self, depth: usize) -> usize {
        depth.min(self.max_visual_depth)
    }

    /// X coordinate of the depth-0 tree trunk for a table starting at `table_left`.
    pub fn origin_x(&self, table_left: f32) -> f32 {
        table_left + self.origin_offset
    }

    /// X coordinate of the disclosure chevron (for a band at `depth`) and vertical branch trunk
    /// (for direct child rows of that band).
    pub fn branch_x(&self, table_left: f32, depth: usize) -> f32 {
        table_left + self.origin_offset + self.visual_depth(depth) as f32 * self.indent_step
    }

    /// X coordinate where the horizontal connector arm terminates for a row at `depth`.
    pub fn connector_end_x(&self, table_left: f32, depth: usize) -> f32 {
        self.branch_x(table_left, depth) + self.connector_arm
    }

    /// Compute the deterministic horizontal geometry of one tree row.
    pub fn layout_row(&self, table_left: f32, row_rect: egui::Rect, spec: &TreeRowSpec<'_>) -> TreeRowLayout {
        let origin_x = self.origin_x(table_left);
        let branch_x = self.branch_x(table_left, spec.depth);
        let connector_end_x = self.connector_end_x(table_left, spec.depth);
        let leading_slot = spec.leading_slot_width.map(dimension).filter(|w| *w > 0.0);
        let (leading_control_rect, content_left) = match leading_slot {
            Some(slot_w) => {
                let slot_left = connector_end_x + self.leading_gap;
                let slot_h = slot_w.min(row_rect.height().max(0.0));
                let rect = egui::Rect::from_center_size(egui::pos2(slot_left + slot_w * 0.5, row_rect.center().y), vec2(slot_w, slot_h));
                (Some(rect), rect.right() + self.leading_gap)
            }
            None => (None, connector_end_x + self.content_gap),
        };
        let available_content_width =
            if row_rect.right().is_finite() && content_left.is_finite() { (row_rect.right() - content_left).max(0.0) } else { 0.0 };
        TreeRowLayout {
            origin_x,
            branch_x,
            connector_end_x,
            leading_control_rect,
            content_left,
            available_content_width,
            draft_editor_left: content_left,
        }
    }
}

/// Computed horizontal geometry for one hierarchical tree row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreeRowLayout {
    /// X coordinate of the depth-0 tree trunk (`table_left + origin_offset`).
    pub origin_x: f32,
    /// X coordinate of this row's vertical stem (`origin_x + visual_depth * indent_step`).
    pub branch_x: f32,
    /// X coordinate where this row's horizontal connector arm ends (`branch_x + connector_arm`).
    pub connector_end_x: f32,
    /// Optional fixed slot for a leading control between the connector arm and row content.
    /// Position and width remain invariant across hover, selection, and active states.
    pub leading_control_rect: Option<egui::Rect>,
    /// X coordinate where primary row content (label or cell widget) starts.
    pub content_left: f32,
    /// Remaining width from `content_left` to `row_rect.right()`, clamped to `>= 0.0`.
    pub available_content_width: f32,
    /// X coordinate where an inline draft editor begins (aligned with `content_left`).
    pub draft_editor_left: f32,
}

/// Structural and visual specification for one hierarchical tree row.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TreeRowSpec<'a> {
    /// Nesting depth (`0` for direct children of a top-level band; clamped at `max_visual_depth`).
    pub depth: usize,
    /// For each ancestor level `0..depth`, whether a later sibling or descendant continues below.
    pub ancestor_continuing: &'a [bool],
    /// Whether this row is the last direct sibling under its parent branch (`└─` unless `has_child_below`).
    pub is_last_child: bool,
    /// Whether a nested child group or branch continues immediately below this row's trunk (`├─`).
    pub has_child_below: bool,
    /// Committed vs uncommitted inline draft lifecycle state.
    pub state: TreeRowState,
    /// Optional explicit override for this row's connector stroke style.
    /// Defaults to [`TreeConnectorStyle::Solid`] for committed rows and [`TreeConnectorStyle::Dotted`] for draft rows.
    pub connector_style: Option<TreeConnectorStyle>,
    /// Optional fixed width for a leading control (e.g., star toggle or status badge) between the
    /// connector arm and primary content. Omit (`None`) for the direct `8.0 pt` connector-to-content gap.
    pub leading_slot_width: Option<f32>,
}

impl Default for TreeRowSpec<'_> {
    fn default() -> Self {
        Self {
            depth: 0,
            ancestor_continuing: &[],
            is_last_child: false,
            has_child_below: false,
            state: TreeRowState::Committed,
            connector_style: None,
            leading_slot_width: None,
        }
    }
}

impl TreeRowSpec<'_> {
    /// Effective connector style for this row's own stem and horizontal arm.
    pub fn resolved_connector_style(&self) -> TreeConnectorStyle {
        self.connector_style.unwrap_or(match self.state {
            TreeRowState::Committed => TreeConnectorStyle::Solid,
            TreeRowState::Draft => TreeConnectorStyle::Dotted,
        })
    }
}

/// Compute horizontal tree geometry for a row using the active theme's [`TreeMetrics`].
pub fn tree_row_layout(table_left: f32, row_rect: egui::Rect, spec: &TreeRowSpec<'_>) -> TreeRowLayout {
    TreeMetrics::from_tokens(&Tokens::get()).layout_row(table_left, row_rect, spec)
}

const DRAFT_DASH: f32 = 2.0;
const DRAFT_GAP: f32 = 2.5;
const DRAFT_STEP: f32 = DRAFT_DASH + DRAFT_GAP;

fn paint_dotted_vline(painter: &egui::Painter, x: f32, y_start: f32, y_end: f32, stroke: egui::Stroke) {
    if !(x.is_finite() && y_start.is_finite() && y_end.is_finite() && y_end > y_start) {
        return;
    }
    let mut y = y_start;
    for _ in 0..256 {
        if y >= y_end {
            break;
        }
        let seg_end = (y + DRAFT_DASH).min(y_end);
        if seg_end > y + 0.25 {
            painter.line_segment([egui::pos2(x, y), egui::pos2(x, seg_end)], stroke);
        }
        y += DRAFT_STEP;
    }
}

fn paint_dotted_hline(painter: &egui::Painter, x_start: f32, x_end: f32, y: f32, stroke: egui::Stroke) {
    if !(y.is_finite() && x_start.is_finite() && x_end.is_finite() && x_end > x_start) {
        return;
    }
    let mut x = x_start;
    for _ in 0..128 {
        if x >= x_end {
            break;
        }
        let seg_end = (x + DRAFT_DASH).min(x_end);
        if seg_end > x + 0.25 {
            painter.line_segment([egui::pos2(x, y), egui::pos2(seg_end, y)], stroke);
        }
        x += DRAFT_STEP;
    }
}

/// Paint DPI-snapped tree connectors (`│`, `├─`, `└─`, or draft dotted/subdued variants) for one
/// tree row, strictly clipped to `row_rect`, and return its computed [`TreeRowLayout`].
///
/// Ancestor continuation lines (`0..depth`) always paint solid because ancestor branches are committed.
pub fn paint_tree_connector(ui: &Ui, table_left: f32, row_rect: egui::Rect, spec: &TreeRowSpec<'_>) -> TreeRowLayout {
    let t = Tokens::get();
    let metrics = TreeMetrics::from_tokens(&t);
    let layout = metrics.layout_row(table_left, row_rect, spec);
    if !(table_left.is_finite() && row_rect.is_finite() && row_rect.is_positive()) {
        return layout;
    }
    let clip = ui.clip_rect().intersect(row_rect);
    if !clip.is_positive() {
        return layout;
    }
    let painter = ui.painter().with_clip_rect(clip);
    let ppp = ui.ctx().pixels_per_point().max(0.5);
    let snap = |v: f32| ((v * ppp).floor() + 0.5) / ppp;
    let top = row_rect.top();
    let bottom = row_rect.bottom();
    let mid_y = snap(row_rect.center().y).clamp(top, bottom);
    let visual_depth = metrics.visual_depth(spec.depth);
    let solid_stroke = egui::Stroke::new(1.25, t.form_dim.gamma_multiply(0.58));

    // Ancestor continuation trunks (`0..visual_depth`) always stay solid.
    for level in 0..visual_depth {
        if spec.ancestor_continuing.get(level).copied().unwrap_or(false) {
            let gx = snap(metrics.branch_x(table_left, level));
            painter.vline(gx, top..=bottom, solid_stroke);
        }
    }

    let trunk_x = snap(layout.branch_x);
    let continues_down = !spec.is_last_child || spec.has_child_below;
    let stem_end_y = if continues_down { bottom } else { mid_y };
    match spec.resolved_connector_style() {
        TreeConnectorStyle::Solid => {
            painter.vline(trunk_x, top..=stem_end_y, solid_stroke);
            painter.hline(trunk_x..=layout.connector_end_x, mid_y, solid_stroke);
        }
        TreeConnectorStyle::Dotted => {
            let dotted_stroke = egui::Stroke::new(1.25, t.form_dim.gamma_multiply(0.52));
            paint_dotted_vline(&painter, trunk_x, top, stem_end_y, dotted_stroke);
            paint_dotted_hline(&painter, trunk_x, layout.connector_end_x, mid_y, dotted_stroke);
        }
        TreeConnectorStyle::SubduedSolid => {
            let subdued_stroke = egui::Stroke::new(1.0, t.form_dim.gamma_multiply(0.32));
            painter.vline(trunk_x, top..=stem_end_y, subdued_stroke);
            painter.hline(trunk_x..=layout.connector_end_x, mid_y, subdued_stroke);
        }
    }
    layout
}

impl<'a> Table<'a> {
    /// An embedded grid keeps its former header and divider targets as aliases of this
    /// table's one shared header. Aliases do not create additional widgets.
    pub(crate) fn header_aliases(&self, id: &str) {
        for (index, column) in self.columns.iter().enumerate() {
            if let Some(rect) = solidcraft_ui_registry::rect_of(&format!("dialog:column:{}:{}", self.id, column.label)) {
                solidcraft_ui_registry::publish_rect(&format!("dialog:column:{id}:{}", column.label), rect);
            }
            if let Some(rect) = solidcraft_ui_registry::rect_of(&format!("dialog:column_divider:{}:{index}", self.id)) {
                solidcraft_ui_registry::publish_target(&format!("dialog:column_divider:{id}:{index}"), rect);
            }
        }
    }

    /// Enable before adding rows for denser long lists: drops the extra `space_8` from row height
    /// and matches cell padding. Regular tables keep [`TableDensity::Regular`] unless opted in.
    pub fn compact(&mut self) {
        self.density = TableDensity::Compact;
    }

    /// Set the table's row density (`Regular` or `Compact`). Call before adding rows.
    pub fn density(&mut self, density: TableDensity) {
        self.density = density;
    }

    /// Height of one data row in this table ([`table_row_height`] or [`compact_table_row_height`]).
    pub fn row_height(&self) -> f32 {
        self.density.row_height()
    }

    /// Whether this table uses compact rows.
    pub fn is_compact(&self) -> bool {
        self.density == TableDensity::Compact
    }

    /// Enable before adding rows. Background cell targets are registered before their content,
    /// so buttons, editors and dropdowns win clicks. Opt in to editable tables only where this
    /// interaction is appropriate; selecting a cell does not start its editor. Plain cell text
    /// yields its pointer input to selection; explicit controls (including copy cells) keep it.
    pub fn cell_selection(&mut self, selection: &'a mut CellSelection, mode: SelectionMode) {
        self.cell_selection = Some(CellSelectionState { selection, mode });
    }

    /// Resolve input after all content has registered its targets, then fill the two slots
    /// reserved before the first row's content. Cell clips never affect this painter.
    fn finish_cells(&mut self, ui: &mut Ui) {
        let Some(state) = &mut self.cell_selection else { return };
        self.cell_background.painter.set(self.cell_background.slot, egui::Shape::Vec(std::mem::take(&mut self.cell_background.shapes)));
        let selection = &mut state.selection;
        selection.clamp(self.rows, self.columns.len());
        if state.mode == SelectionMode::Cell
            && let Some(focus) = selection.focus
        {
            selection.select(focus, false);
        }
        let modifiers = ui.input(|i| i.modifiers);
        for cell in &self.cells {
            let response = ui.ctx().read_response(cell.response.id).unwrap_or_else(|| cell.response.clone());
            if response.clicked() || response.drag_started() {
                selection.select((cell.row, cell.column), state.mode == SelectionMode::Range && modifiers.shift);
                response.request_focus();
            }
        }
        if state.mode == SelectionMode::Range
            && self.cells.iter().any(|c| c.response.dragged() || c.response.drag_stopped())
            && let Some(pointer) = ui.input(|i| i.pointer.interact_pos())
            && let Some(cell) = self.cells.iter().rev().find(|c| c.response.interact_rect.contains(pointer))
        {
            selection.select((cell.row, cell.column), true);
        }
        let focused = self.cells.iter().any(|c| c.response.has_focus());
        let bounds = self.cells.iter().fold(egui::Rect::NOTHING, |rect, cell| rect.union(cell.response.interact_rect));
        let pointer_inside = ui.rect_contains_pointer(bounds);
        if ui.is_enabled() && (focused || (pointer_inside && !ui.ctx().egui_wants_keyboard_input())) {
            ui.input_mut(|input| {
                if input.consume_key(modifiers, egui::Key::Escape) {
                    selection.clear();
                } else if self.rows > 0 && !self.columns.is_empty() {
                    let (row, column) = selection.focus.unwrap_or((0, 0));
                    if state.mode == SelectionMode::Range && (modifiers.ctrl || modifiers.command) && input.consume_key(modifiers, egui::Key::A) {
                        selection.anchor = Some((0, 0));
                        selection.focus = Some((self.rows - 1, self.columns.len() - 1));
                    } else {
                        let moves = [
                            (egui::Key::ArrowLeft, (row, column.saturating_sub(1))),
                            (egui::Key::ArrowRight, (row, column.saturating_add(1).min(self.columns.len() - 1))),
                            (egui::Key::ArrowUp, (row.saturating_sub(1), column)),
                            (egui::Key::ArrowDown, (row.saturating_add(1).min(self.rows - 1), column)),
                            (egui::Key::Home, (row, 0)),
                            (egui::Key::End, (row, self.columns.len() - 1)),
                        ];
                        if let Some((_, cell)) = moves.into_iter().find(|(key, _)| input.consume_key(modifiers, *key)) {
                            selection.select(cell, state.mode == SelectionMode::Range && modifiers.shift);
                        }
                    }
                }
            });
        }
        let mut block = egui::Rect::NOTHING;
        for cell in &self.cells {
            let selected = selection.contains(cell.row, cell.column);
            cell.response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Cell, ui.is_enabled(), selected, ""));
            ui.ctx().accesskit_node_builder(cell.response.id, |node| {
                node.clear_toggled();
                node.set_selected(selected);
            });
            if selected {
                block = block.union(cell.rect);
            }
        }
        let count =
            selection.range().map_or(0, |(rows, columns)| (rows.end() - rows.start() + 1).saturating_mul(columns.end() - columns.start() + 1));
        solidcraft_ui_registry::publish_count(&format!("dialog:table:{}:selection:cells", self.id), count as f64);
        let t = Tokens::get();
        if block.is_positive() {
            // The visual cell box includes padding around the content. The stroke stays
            // inside that box, leaving the text in place and clear of the focus ring.
            let pad = if self.is_compact() { vec2(t.space_4, t.space_2) } else { vec2(t.space_4, t.space_4) };
            block = block.expand2(pad);
            let ppp = ui.ctx().pixels_per_point().max(0.5);
            block.min = (block.min.to_vec2() * ppp).round().to_pos2() / ppp;
            block.max = (block.max.to_vec2() * ppp).round().to_pos2() / ppp;
            solidcraft_ui_registry::publish_rect(&format!("dialog:table:{}:selection", self.id), block);
            if let Some(paint) = &self.cell_paint {
                let card = super::CardSurface(t);
                paint.painter.set(paint.fill, card.cell_selection(block));
                paint.painter.set(paint.outline, card.focus(block, t.control_radius));
            }
        }
        // Split the ordinary row rules outside the selected columns. The single fill covers
        // every internal boundary; neither a hairline nor cell clipping can cut it in two.
        for (painter, slot, row) in &self.cell_rules {
            painter.set(*slot, super::CardSurface(t).rule(*row, block));
        }
    }

    /// How many leading columns are frozen. None while they would take more than half of the
    /// visible width: the other columns must keep room to be seen as the table scrolls.
    fn frozen_count(&self) -> usize {
        let frozen = self.columns.iter().take_while(|c| c.frozen).count();
        let width = self.widths.iter().take(frozen).sum::<f32>() + Tokens::get().space_8 * frozen as f32;
        if width > self.view_width * 0.5 { 0 } else { frozen }
    }

    /// How many trailing columns are frozen at the right edge. Only active while leading and
    /// trailing frozen columns still leave room for scrollable columns between them.
    fn frozen_right_count(&self) -> usize {
        let leading = self.frozen_count();
        let available = self.columns.len().saturating_sub(leading);
        let trailing = self.columns.iter().rev().take(available).take_while(|c| c.frozen_right).count();
        if trailing == 0 {
            return 0;
        }
        let t = Tokens::get();
        let leading_w = if leading > 0 { self.widths[..leading].iter().sum::<f32>() + t.space_8 * leading as f32 } else { 0.0 };
        let trailing_w = self.widths[self.columns.len() - trailing..].iter().sum::<f32>() + t.space_8 * (trailing + 1) as f32;
        if leading_w + trailing_w > self.view_width * 0.75 { 0 } else { trailing }
    }

    /// Shift and vertical divider X for trailing frozen columns, when active.
    /// Returns `(first_trailing_index, shift_x, divider_x)`.
    fn frozen_right_rail(&self, first_left: f32) -> Option<(usize, f32, f32)> {
        let trailing = self.frozen_right_count();
        if trailing == 0 {
            return None;
        }
        let t = Tokens::get();
        let n = self.columns.len();
        let first_trailing = n - trailing;
        let content_left = first_left - t.space_12;
        let content_right = content_left + self.width();
        let visible_right = (content_left + self.scroll_x + self.view_width).min(content_right);
        let trailing_w = self.widths[first_trailing..].iter().sum::<f32>() + t.space_8 * trailing.saturating_sub(1) as f32;
        let natural_left = first_left + self.widths[..first_trailing].iter().sum::<f32>() + t.space_8 * first_trailing as f32;
        let pinned_left = visible_right - t.space_8 - trailing_w;
        let shift_x = pinned_left - natural_left;
        let divider_x = pinned_left - t.space_8;
        Some((first_trailing, shift_x, divider_x))
    }

    /// The cell of column `index` that starts at `left` in the scrolled content: leading frozen
    /// columns stick to the left edge, trailing frozen columns stick to the right edge behind a
    /// vertical divider, and middle columns clip cleanly between them.
    fn place(&self, index: usize, cell: egui::Rect, first_left: f32) -> PlacedCell {
        let leading = self.frozen_count();
        let right_rail = self.frozen_right_rail(first_left);
        if let Some((first_trailing, shift_x, _)) = right_rail
            && index >= first_trailing
        {
            return PlacedCell { rect: cell.translate(vec2(shift_x, 0.0)), clip_left: None, clip_right: None };
        }
        let clip_right = right_rail.map(|(_, _, divider_x)| divider_x);
        if leading > 0 && self.scroll_x > 0.0 {
            if index < leading {
                return PlacedCell { rect: cell.translate(vec2(self.scroll_x, 0.0)), clip_left: None, clip_right };
            }
            let gap = Tokens::get().space_8;
            let frozen_right = first_left + self.widths.iter().take(leading).sum::<f32>() + gap * leading.saturating_sub(1) as f32 + self.scroll_x;
            return PlacedCell { rect: cell, clip_left: Some(frozen_right + gap * 0.5), clip_right };
        }
        PlacedCell { rect: cell, clip_left: None, clip_right }
    }

    fn paint_frozen_right_divider(&self, ui: &Ui, first_left: f32, y_range: egui::Rangef) {
        if let Some((_, _, divider_x)) = self.frozen_right_rail(first_left) {
            let t = Tokens::get();
            let ppp = ui.ctx().pixels_per_point().max(0.5);
            let x = (divider_x * ppp).round() / ppp;
            ui.painter().vline(x, y_range, super::CardSurface(t).rule_stroke());
            solidcraft_ui_registry::publish_rect(
                &format!("dialog:table:{}:frozen_right_divider", self.id),
                egui::Rect::from_x_y_ranges(x..=x, y_range),
            );
        }
    }

    /// Keep every revealed row at least `inset` below the top of the scroller.
    pub fn reveal_below(&mut self, inset: f32) {
        self.reveal_inset = inset;
    }

    /// Reveal a newly inserted row through the enclosing card's vertical scroller.
    pub fn reveal_row(&mut self, mut rect: egui::Rect) {
        rect.min.y -= self.reveal_inset;
        self.reveal = Some(rect);
    }

    pub fn headers(&self, ui: &mut Ui, mut header: impl FnMut(&mut Ui, usize) -> bool) {
        self.headers_impl(ui, None, &mut header);
    }

    /// Headers with a draggable divider after each column. A drag stores that column's width
    /// under `key` (egui persisted memory, shared by every table using the key so sections stay
    /// lined up); a double-click returns the column to its automatic width.
    pub fn headers_resizable(&self, ui: &mut Ui, key: egui::Id, mut header: impl FnMut(&mut Ui, usize) -> bool) {
        self.headers_impl(ui, Some(key), &mut header);
    }

    /// The heading row shared by `headers` and `headers_resizable`: one clipped cell per column,
    /// `header` drawing a custom heading or the label, and a divider between columns when `resize`
    /// names the key their dragged widths are stored under.
    #[inline(never)]
    fn headers_impl(&self, ui: &mut Ui, resize: Option<egui::Id>, header: &mut dyn FnMut(&mut Ui, usize) -> bool) {
        let t = Tokens::get();
        let width = self.width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, row_height() + t.space_6), egui::Sense::hover());
        ui.painter().add(super::CardSurface(t).band(rect, true));
        let mut left = rect.left() + t.space_12;
        let first_left = left;
        let trailing = self.frozen_right_count();
        let mut dividers = Vec::new();
        for (index, (column, width)) in self.columns.iter().zip(&self.widths).enumerate() {
            let at = egui::Rect::from_min_size(egui::pos2(left, rect.top()), vec2(*width, rect.height()));
            let placed = self.place(index, at, first_left);
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt((&self.id, "header", index))
                    .max_rect(placed.rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |ui| {
                    let clip = placed.clip(ui.clip_rect());
                    ui.set_clip_rect(clip);
                    if !header(ui, index) && !column.icon_only {
                        header_label(ui, column.label);
                    }
                },
            );
            solidcraft_ui_registry::publish_rect(&format!("dialog:column:{}:{}", self.id, column.label), placed.rect);
            let is_frozen_right = index >= self.columns.len().saturating_sub(trailing);
            if !is_frozen_right
                && index + 1 < self.columns.len()
                && placed.clip_left.is_none_or(|x| placed.rect.right() > x)
                && placed.clip_right.is_none_or(|x| placed.rect.right() <= x + 0.5)
            {
                let x = placed.rect.right() + t.space_8 * 0.5;
                dividers.push((index, placed.clip_right.map_or(x, |right| x.min(right))));
            }
            left = at.right() + t.space_8;
        }
        self.paint_frozen_right_divider(ui, first_left, rect.y_range());
        ui.painter().hline(rect.x_range(), rect.bottom(), super::CardSurface(t).rule_stroke());
        if let Some(key) = resize {
            for (index, x) in dividers {
                self.column_divider(ui, key, index, x, rect);
            }
        }
        ui.advance_cursor_after_rect(rect);
    }

    /// One header divider: drag to set the column's width, double-click for its automatic width.
    fn column_divider(&self, ui: &mut Ui, key: egui::Id, index: usize, x: f32, row: egui::Rect) {
        let t = Tokens::get();
        let grip = egui::Rect::from_x_y_ranges(x - t.space_4..=x + t.space_4, row.y_range());
        let response = ui
            .interact(grip, ui.make_persistent_id((&self.id, "column_divider", index)), egui::Sense::click_and_drag())
            .on_hover_cursor(egui::CursorIcon::ResizeColumn);
        solidcraft_ui_registry::publish_target(&format!("dialog:column_divider:{}:{index}", self.id), grip);
        if response.hovered() || response.dragged() {
            let inset = row.height() * 0.25;
            ui.painter().vline(x, row.top() + inset..=row.bottom() - inset, t.control_border_stroke(t.control_border));
        }
        let current = self.widths.get(index).copied().unwrap_or(0.0);
        let chosen = if response.double_clicked() {
            Some(None)
        } else if response.dragged() {
            let delta = response.drag_delta().x;
            (delta.is_finite() && delta != 0.0).then(|| Some((current + delta).max(MANUAL_MIN_WIDTH)))
        } else {
            None
        };
        if let Some(chosen) = chosen {
            // Bounded, with room for a configuration table's most columns.
            let count = self.columns.len().min(MAX_COLUMNS);
            ui.ctx().data_mut(|m| {
                let mut stored: Vec<Option<f32>> = m.get_persisted(key).unwrap_or_default();
                stored.resize(count, None);
                if let Some(slot) = stored.get_mut(index) {
                    *slot = chosen;
                }
                m.insert_persisted(key, stored);
            });
            ui.ctx().request_repaint();
        }
    }

    fn width(&self) -> f32 {
        content_width(&self.widths).max(self.min_width)
    }

    fn is_empty(&self) -> bool {
        self.rows == 0 && !self.group_has_rows
    }

    /// A section owns no rows: callers omit its rows when closed and supply the actual count.
    /// Pass a translated label. The stable response supports pointer, Space and Enter.
    pub fn group(&mut self, ui: &mut Ui, key: &str, label: &str, count: usize, open: &mut bool) -> Response {
        self.finish_selection();
        self.previous_row = None;
        self.group_has_rows |= count > 0;
        let t = Tokens::get();
        let group_height = if self.is_compact() { (row_height() - t.space_6).max(t.space_16 + t.space_4) } else { row_height() - t.space_2 };
        let (rect, _) = ui.allocate_exact_size(vec2(self.width(), group_height), egui::Sense::hover());
        let mut response = ui.interact(rect, ui.scope_id().with((&self.id, "group", key)), egui::Sense::click());
        if response.clicked() {
            *open = !*open;
            response.mark_changed();
        }
        self.background(ui.painter(), super::CardSurface(t).band(rect, false));
        if self.has_groups {
            self.rule(ui, rect);
        }
        self.rule(ui, rect.translate(vec2(0.0, rect.height())));
        self.has_groups = true;

        let icon = egui::Rect::from_center_size(rect.left_center() + vec2(t.space_12, 0.0), vec2(t.space_12, t.space_12));
        super::disclosure(ui.painter(), icon.center(), *open, t.form_dim);
        let mut format = egui::TextFormat::simple(crate::type_face::bold(t.font_small), t.form_dim);
        format.extra_letter_spacing = t.font_small * t.font_section_tracking;
        let text = label.to_uppercase();
        let mut job = egui::text::LayoutJob::single_section(text, format);
        let count = count.to_string();
        let count_galley = ui.painter().layout_no_wrap(count, egui::FontId::proportional(t.font_panel), t.form_dim);
        let count_width = count_galley.size().x + t.space_12;
        let left = icon.right() + t.space_6;
        job.wrap.max_width = (rect.right() - t.space_8 - count_width - t.space_8 - left).max(0.0);
        job.wrap.max_rows = 1;
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        let label_width = galley.size().x;
        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        painter.galley(egui::pos2(left, rect.center().y - galley.size().y * 0.5), galley, t.form_dim);
        let pill = egui::Rect::from_min_size(egui::pos2(left + label_width + t.space_8, rect.center().y - t.space_8), vec2(count_width, t.space_16));
        painter.rect_filled(pill, (t.space_16 * 0.5).round() as u8, t.selected_bg);
        painter.galley(crate::text::centred_in(&painter, &count_galley, pill.center()), count_galley, t.form_dim);
        if response.has_focus() {
            painter.add(super::CardSurface(t).focus(rect.shrink2(vec2(t.space_4, t.space_2 * 0.5)), t.radius_md));
        }
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::DisclosureTriangle, ui.is_enabled(), *open, label));
        ui.ctx().accesskit_node_builder(response.id, |node| node.set_expanded(*open));
        let id = format!("dialog:table:{}:group:{key}", self.id);
        solidcraft_ui_registry::publish_rect(&id, rect);
        solidcraft_ui_registry::publish_handle(&id, rect.center());
        response.on_hover_cursor(egui::CursorIcon::PointingHand)
    }

    /// Height of one standard group header band (also used by compact `tree_group`).
    fn group_height(&self) -> f32 {
        let t = Tokens::get();
        if self.is_compact() { (row_height() - t.space_6).max(t.space_16 + t.space_4) } else { row_height() - t.space_2 }
    }

    /// Hierarchical band header with indented disclosure chevron, subtle tree guide lines,
    /// optional folder/namespace icon and accent bar, and a right-pinned trailing action strip
    /// excluded from the collapse-toggle hit area so inline buttons never toggle the group.
    pub fn tree_group(&mut self, ui: &mut Ui, band: TreeBand<'_>, open: &mut bool, trailing: impl FnOnce(&mut Ui)) -> Response {
        self.finish_selection();
        self.previous_row = None;
        self.group_has_rows |= band.count > 0;
        let t = Tokens::get();
        let group_height = if self.is_compact() { self.group_height() } else { row_height() + t.space_4 };
        let (rect, _) = ui.allocate_exact_size(vec2(self.width(), group_height), egui::Sense::hover());
        let visible_right = (rect.left() + self.scroll_x + self.view_width).min(rect.right());
        let trail_w = band.trailing_width.max(0.0).min((visible_right - rect.left() - t.space_24).max(0.0));
        let trail_left = (visible_right - trail_w - t.space_4).max(rect.left());
        let toggle_rect = egui::Rect::from_min_max(rect.min, egui::pos2(trail_left, rect.bottom()));
        let mut response = ui.interact(toggle_rect, ui.scope_id().with((&self.id, "group", band.key)), egui::Sense::click_and_drag());
        if response.clicked() {
            *open = !*open;
            response.mark_changed();
        }
        self.background(ui.painter(), super::CardSurface(t).band(rect, false));
        if self.has_groups {
            self.rule(ui, rect);
        }
        self.rule(ui, rect.translate(vec2(0.0, rect.height())));
        self.has_groups = true;

        let painter = ui.painter().with_clip_rect(ui.clip_rect().intersect(rect));
        if let Some(colour) = band.colour_bar {
            let bar =
                egui::Rect::from_min_size(egui::pos2(rect.left() + 2.0, rect.top() + t.space_2), vec2(3.0, (rect.height() - t.space_4).max(4.0)));
            let bar_radius = if t.radius_sm == 0 { 0 } else { (t.radius_sm / 4).max(1) };
            painter.rect_filled(bar, bar_radius, colour);
        }
        let ppp = ui.ctx().pixels_per_point().max(0.5);
        let snap = |v: f32| ((v * ppp).floor() + 0.5) / ppp;
        let metrics = TreeMetrics::from_tokens(&t);
        let visual_depth = metrics.visual_depth(band.depth);
        let chevron_x = metrics.branch_x(rect.left(), band.depth);
        let guide_stroke = egui::Stroke::new(1.25, t.form_dim.gamma_multiply(0.58));
        for level in 0..visual_depth {
            let gx = snap(metrics.branch_x(rect.left(), level));
            let continues = band.continuing_levels.get(level).copied().unwrap_or(false);
            if level + 1 == visual_depth {
                let cy = snap(rect.center().y);
                let end_y = if continues { rect.bottom() } else { cy };
                let tick_end = (chevron_x - t.space_6 - 1.0).max(gx);
                painter.vline(gx, rect.top()..=end_y, guide_stroke);
                painter.hline(gx..=tick_end, cy, guide_stroke);
            } else if continues {
                painter.vline(gx, rect.y_range(), guide_stroke);
            }
        }
        let icon_rect = egui::Rect::from_center_size(egui::pos2(chevron_x, rect.center().y), vec2(t.space_12, t.space_12));
        super::disclosure(&painter, icon_rect.center(), *open, t.form_dim);
        let mut left = icon_rect.right() + t.space_4;
        if !band.icon.is_empty() {
            let folder = egui::Rect::from_center_size(egui::pos2(left + t.space_8, rect.center().y), vec2(t.space_14, t.space_14));
            crate::icons::paint_icon(&painter, folder, band.icon, f32::from(t.icon.a()) / 255.0);
            left = folder.right() + t.space_6;
        }
        let format = if band.preserve_case {
            egui::TextFormat::simple(crate::type_face::semibold(t.font_label), t.form_ink)
        } else {
            let mut f = egui::TextFormat::simple(crate::type_face::bold(t.font_small), t.form_dim);
            f.extra_letter_spacing = t.font_small * t.font_section_tracking;
            f
        };
        let text = if band.preserve_case { band.label.to_owned() } else { band.label.to_uppercase() };
        let mut job = egui::text::LayoutJob::single_section(text, format);
        let count_ink = crate::layout::ink_on(&t, t.selected_bg, t.form_dim, 4.5);
        let count_galley =
            band.show_count.then(|| painter.layout_no_wrap(band.count.to_string(), crate::type_face::semibold(t.font_small), count_ink));
        let count_reserve = count_galley.as_ref().map_or(0.0, |g| g.size().x + t.space_12 + t.space_8);
        job.wrap.max_width = (trail_left - t.space_8 - count_reserve - left).max(0.0);
        job.wrap.max_rows = 1;
        let galley = ui.fonts_mut(|fonts| fonts.layout_job(job));
        let label_width = galley.size().x;
        let label_top = crate::text::centred_in(&painter, &galley, egui::pos2(left, rect.center().y)).y;
        let label_y = (label_top * ppp).round() / ppp;
        painter.galley(egui::pos2(left, label_y), galley, t.form_ink);
        if let Some(count_galley) = count_galley {
            let count_width = count_galley.size().x + t.space_12;
            let pill_h = t.space_16 + t.space_2;
            let pill =
                egui::Rect::from_min_size(egui::pos2(left + label_width + t.space_8, rect.center().y - pill_h * 0.5), vec2(count_width, pill_h));
            if pill.right() <= trail_left {
                let pill_radius = if t.radius_xl == 0 { 0 } else { (pill_h * 0.5).round() as u8 };
                painter.rect_filled(pill, pill_radius, t.selected_bg);
                painter.galley(crate::text::centred_in(&painter, &count_galley, pill.center()), count_galley, count_ink);
            }
        }
        if response.has_focus() {
            painter.add(super::CardSurface(t).focus(rect.shrink2(vec2(t.space_4, t.space_2 * 0.5)), t.radius_md));
        }
        if trail_w > 0.0 {
            let trail_rect = egui::Rect::from_min_max(egui::pos2(trail_left, rect.top()), egui::pos2(visible_right - t.space_4, rect.bottom()));
            ui.scope_builder(
                egui::UiBuilder::new()
                    .id_salt((&self.id, "group_trail", band.key))
                    .max_rect(trail_rect)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
                |ui| {
                    ui.set_clip_rect(ui.clip_rect().intersect(trail_rect));
                    ui.spacing_mut().item_spacing.x = t.space_2;
                    trailing(ui);
                },
            );
        }
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::DisclosureTriangle, ui.is_enabled(), *open, band.label));
        ui.ctx().accesskit_node_builder(response.id, |node| node.set_expanded(*open));
        let id = format!("dialog:table:{}:group:{}", self.id, band.key);
        solidcraft_ui_registry::publish_rect(&id, rect);
        solidcraft_ui_registry::publish_handle(&id, toggle_rect.center());
        let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
        if let Some(tip) = band.tip { response.backing_on_hover_text(tip) } else { response }
    }

    fn background(&mut self, painter: &egui::Painter, shape: egui::Shape) {
        if self.cell_selection.is_some() {
            self.cell_background.shapes.push(shape);
        } else {
            painter.add(shape);
        }
    }

    fn rule(&mut self, ui: &Ui, row: egui::Rect) {
        if self.cell_selection.is_some() {
            self.cell_rules.push((ui.painter().clone(), ui.painter().add(egui::Shape::Noop), row));
        } else {
            ui.painter().add(super::CardSurface(Tokens::get()).rule(row, egui::Rect::NOTHING));
        }
    }

    fn finish_selection(&mut self) {
        if let Some(selection) = self.selection.take() {
            let t = Tokens::get();
            let rect = selection.rect;
            let shape = super::CardSurface(t).selection(rect, selection.hovered);
            if self.cell_selection.is_some() {
                self.cell_background.shapes.push(shape);
            } else {
                selection.painter.set(selection.slot, shape);
            }
            // The same silhouette clipped to a strip keeps the block's rounded outer edge.
            let bar = egui::Rect::from_min_max(rect.min, egui::pos2(rect.left() + t.space_3, rect.bottom()));
            selection.painter.with_clip_rect(bar).set(selection.bar_slot, egui::Shape::rect_filled(rect, t.radius_md, t.form_primary));
        }
    }

    /// How much wider the columns are than the table's visible part: 0 when they all fit. A host
    /// that can grow (a resizable panel) can grow by this much to show every column.
    pub fn overflow(&self) -> f32 {
        (self.width() - self.view_width).max(0.0)
    }

    /// Measured logical widths of each column in this table.
    pub fn column_widths(&self) -> &[f32] {
        &self.widths
    }

    /// A hierarchical tree item row using [`TreeMetrics`] for exact chevron-to-trunk alignment,
    /// connector painting (solid for committed rows, dotted/subdued for draft rows), unified
    /// selection block with accent bar, hover highlight, calm draft tint, optional leading-control
    /// slot reservation, and content positioned at [`TreeRowLayout::content_left`].
    pub fn tree_item_row(
        &mut self,
        ui: &mut Ui,
        id_salt: impl std::hash::Hash + std::fmt::Debug,
        spec: &TreeRowSpec<'_>,
        selected: bool,
        add_content: impl FnOnce(&mut Ui, &TreeRowLayout),
    ) -> Response {
        let t = Tokens::get();
        let (allocation, _) = ui.allocate_exact_size(vec2(self.width(), self.row_height()), egui::Sense::hover());
        let table_left = allocation.left();
        let rect = allocation.shrink2(vec2(t.space_4, 0.0));
        let row_id = ui.scope_id().with((&self.id, "tree_row", id_salt));
        let response = ui.interact(rect, row_id, egui::Sense::click());
        let hovered = ui.is_enabled() && ui.rect_contains_pointer(rect);
        let adjacent = self.previous_row.is_some_and(|(previous, _)| (previous.bottom() - rect.top()).abs() <= egui::emath::GUI_ROUNDING);
        if !selected || !adjacent {
            self.finish_selection();
        }
        if let Some((_, was_selected)) = self.previous_row
            && adjacent
            && !(selected && was_selected)
        {
            self.rule(ui, rect);
        }
        self.previous_row = Some((rect, selected));
        if selected {
            if let Some(selection) = &mut self.selection {
                selection.rect = selection.rect.union(rect);
                selection.hovered |= hovered;
            } else {
                self.selection = Some(SelectionPaint {
                    rect,
                    slot: ui.painter().add(egui::Shape::Noop),
                    bar_slot: ui.painter().add(egui::Shape::Noop),
                    painter: ui.painter().clone(),
                    hovered,
                });
            }
        } else if spec.state == TreeRowState::Draft {
            let draft_fill = if hovered { t.hover } else { t.selected_bg.gamma_multiply(0.35) };
            self.background(ui.painter(), egui::Shape::rect_filled(rect, t.radius_md, draft_fill));
        } else if hovered {
            self.background(ui.painter(), egui::Shape::rect_filled(rect, t.radius_md, t.hover));
        }
        let layout = paint_tree_connector(ui, table_left, rect, spec);
        let content_right = (rect.right() - t.space_8).max(layout.content_left);
        let content_rect = egui::Rect::from_min_max(egui::pos2(layout.content_left, rect.top()), egui::pos2(content_right, rect.bottom()));
        let mut stack = egui::UiStackInfo::default().with_tag(CELL_SELECTION);
        let compact = self.is_compact();
        if compact {
            stack = stack.with_tag(COMPACT_TABLE);
        }
        ui.scope_builder(
            egui::UiBuilder::new()
                .id_salt(("tree_row_content", row_id))
                .max_rect(content_rect)
                .layout(egui::Layout::left_to_right(egui::Align::Center))
                .ui_stack_info(stack),
            |ui| {
                // Keep the full row rect unclipped so callers may also render an optional leading
                // control inside `layout.leading_control_rect` to the left of `content_left`.
                ui.set_clip_rect(ui.clip_rect().intersect(rect));
                let focus = solidcraft_theme::TabAccent::number_focus_color(ui);
                let visuals = ui.visuals_mut();
                visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, t.control_border.lerp_to_gamma(t.form_dim, 0.35));
                visuals.widgets.active.bg_stroke = egui::Stroke::new(1.5, focus);
                visuals.widgets.open.bg_stroke = egui::Stroke::new(1.5, focus);
                for state in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active, &mut visuals.widgets.open] {
                    state.corner_radius = t.control_radius.into();
                    state.expansion = 0.0;
                }
                ui.spacing_mut().text_edit_width = content_rect.width();
                if compact {
                    ui.spacing_mut().interact_size.y = compact_cell_control_height();
                    ui.spacing_mut().button_padding = vec2(t.space_6, t.space_2);
                }
                add_content(ui, &layout);
            },
        );
        self.rows = self.rows.saturating_add(1);
        ui.advance_cursor_after_rect(allocation);
        if response.has_focus() {
            ui.painter().add(super::CardSurface(t).focus(rect, t.radius_md));
        }
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, ""));
        response
    }

    /// A selectable row with independently interactive cells and actions.
    pub fn row(&mut self, ui: &mut Ui, key: &str, selected: bool, add: impl FnOnce(&mut TableRow<'_>)) -> Response {
        self.row_visible(ui, key, selected, true, add)
    }

    /// Keep off-screen rows' space without building their cells. Force active drafts to stay live.
    pub fn row_visible(&mut self, ui: &mut Ui, key: &str, selected: bool, force: bool, add: impl FnOnce(&mut TableRow<'_>)) -> Response {
        let response = self.row_content(ui, key, selected, force, add);
        self.rows = self.rows.saturating_add(1);
        response
    }

    /// Keep the space of `count` rows that are not built (off screen in a virtualized grid), and
    /// count them as rows, so the table does not say it is empty.
    pub fn skip_rows(&mut self, ui: &mut Ui, count: usize) {
        if count > 0 {
            self.finish_selection();
            self.previous_row = None;
            ui.allocate_space(vec2(0.0, self.row_height() * count as f32));
            self.rows = self.rows.saturating_add(count);
        }
    }

    fn show_empty(&mut self, ui: &mut Ui) {
        let t = Tokens::get();
        egui::Frame::NONE
            .inner_margin(egui::Margin::symmetric(t.space_12 as i8, t.space_4 as i8))
            .show(ui, |ui| super::text(ui, &self.empty, super::Text::Note(&self.id)));
        self.empty_shown = true;
    }

    /// The last, slim button line. Clicking asks the owner to insert a regular draft row. It is
    /// drawn as a normal button (solid border, body ink, hover highlight), not a placeholder.
    pub fn add_prompt(&mut self, ui: &mut Ui, label: &str, tooltip: &str) -> Response {
        self.finish_selection();
        self.previous_row = None;
        let t = Tokens::get();
        if self.is_empty() && !self.empty_shown {
            self.show_empty(ui);
        }
        let prompt_height = if self.is_compact() { (row_height() - t.space_6).max(t.font_label + t.space_8) } else { row_height() - t.space_4 };
        let size = vec2(self.width(), prompt_height);
        let (rect, response) = if self.frozen_count() == 0 {
            ui.allocate_exact_size(size, egui::Sense::click())
        } else {
            // With frozen columns the button stays in view as the table scrolls sideways.
            let (full, _) = ui.allocate_exact_size(size, egui::Sense::hover());
            let shown =
                egui::Rect::from_min_size(full.min + vec2(self.scroll_x, 0.0), vec2(full.width().min(self.view_width).max(0.0), full.height()));
            (shown, ui.interact(shown, ui.make_persistent_id((&self.id, "add_prompt")), egui::Sense::click()))
        };
        paint_icon_button(ui, rect, &response, solidcraft_ui_text::tr_label(label), false);
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), solidcraft_ui_text::tr_label(label)));
        solidcraft_ui_registry::publish_handle(&format!("dialog:table:{}:add", self.id), rect.center());
        solidcraft_ui_registry::publish_rect(&format!("dialog:table:{}:add", self.id), rect);
        response.on_hover_cursor(egui::CursorIcon::PointingHand).backing_on_hover_text(solidcraft_ui_text::tr_label(tooltip))
    }

    fn row_content(&mut self, ui: &mut Ui, key: &str, selected: bool, force: bool, add: impl FnOnce(&mut TableRow<'_>)) -> Response {
        let mut add = Some(add);
        self.row_content_impl(ui, key, selected, force, &mut |row| {
            if let Some(f) = add.take() {
                f(row);
            }
        })
    }

    #[inline(never)]
    fn row_content_impl(&mut self, ui: &mut Ui, key: &str, selected: bool, force: bool, add: &mut dyn FnMut(&mut TableRow<'_>)) -> Response {
        let t = Tokens::get();
        let (allocation, _) = ui.allocate_exact_size(vec2(self.width(), self.row_height()), egui::Sense::hover());
        let rect = allocation.shrink2(vec2(t.space_4, 0.0));
        let response = ui.interact(rect, ui.scope_id().with((&self.id, key)), egui::Sense::click());
        let hovered = ui.is_enabled() && ui.rect_contains_pointer(rect);
        let adjacent = self.previous_row.is_some_and(|(previous, _)| (previous.bottom() - rect.top()).abs() <= egui::emath::GUI_ROUNDING);
        if !selected || !adjacent {
            self.finish_selection();
        }
        if let Some((_, was_selected)) = self.previous_row
            && adjacent
            && !(selected && was_selected)
        {
            self.rule(ui, rect);
        }
        self.previous_row = Some((rect, selected));
        if selected {
            if let Some(selection) = &mut self.selection {
                selection.rect = selection.rect.union(rect);
                selection.hovered |= hovered;
            } else {
                self.selection = Some(SelectionPaint {
                    rect,
                    slot: ui.painter().add(egui::Shape::Noop),
                    bar_slot: ui.painter().add(egui::Shape::Noop),
                    painter: ui.painter().clone(),
                    hovered,
                });
            }
        }
        if self.cell_selection.is_none() && !force && !ui.is_rect_visible(rect) {
            return response;
        }
        // Record every column even when virtualisation omits the content closure. Placement
        // uses exactly the same frozen-column geometry as the content, never inferred widths.
        let left = rect.left() + t.space_8;
        let mut cell_left = left;
        let placed: Vec<_> = self
            .widths
            .iter()
            .enumerate()
            .map(|(column, width)| {
                let at = egui::Rect::from_min_size(egui::pos2(cell_left, rect.top()), vec2(*width, rect.height()));
                cell_left += *width + t.space_8;
                self.place(column, at, left)
            })
            .collect();
        if self.cell_selection.is_some() {
            if self.cell_paint.is_none() {
                self.cell_paint = Some(CellPaint {
                    painter: ui.painter().clone(),
                    fill: ui.painter().add(egui::Shape::Noop),
                    outline: ui.painter().add(egui::Shape::Noop),
                });
            }
            for (column, placed) in placed.iter().enumerate() {
                let shown = placed.clip(placed.rect);
                let target = shown.intersect(ui.clip_rect());
                let response = ui.interact(target, ui.scope_id().with((&self.id, "cell", self.rows, column)), egui::Sense::click_and_drag());
                ui.memory_mut(|memory| {
                    memory.set_focus_lock_filter(
                        response.id,
                        egui::EventFilter { horizontal_arrows: true, vertical_arrows: true, escape: true, ..Default::default() },
                    )
                });
                self.cells.push(CellRecord { row: self.rows, column, rect: shown, response });
            }
        }
        if !force && !ui.is_rect_visible(rect) {
            return response;
        }
        if !selected && hovered {
            self.background(ui.painter(), egui::Shape::rect_filled(rect, t.radius_md, t.hover));
        }
        response.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, ui.is_enabled(), selected, key));
        solidcraft_ui_registry::publish_rect(&format!("dialog:table:{}:{key}", self.id), rect);
        let compact = self.is_compact();
        ui.push_id((&self.id, key), |ui| {
            add(&mut TableRow {
                ui,
                placed: &placed,
                widths: &self.widths,
                columns: self.columns,
                rect,
                column: 0,
                left,
                id: format!("dialog:table:{}:{key}", self.id),
                selectable: self.cell_selection.is_some(),
                compact,
            });
        });
        self.paint_frozen_right_divider(ui, left, allocation.y_range());
        ui.advance_cursor_after_rect(allocation);
        if response.has_focus() {
            ui.painter().add(super::CardSurface(t).focus(rect, t.radius_md));
        }
        response
    }
}

#[derive(Clone, Copy)]
struct PlacedCell {
    rect: egui::Rect,
    clip_left: Option<f32>,
    clip_right: Option<f32>,
}

impl PlacedCell {
    fn clip(&self, base: egui::Rect) -> egui::Rect {
        let mut clip = base.intersect(self.rect);
        if let Some(x) = self.clip_left {
            clip.min.x = clip.min.x.max(x);
        }
        if let Some(x) = self.clip_right {
            clip.max.x = clip.max.x.min(x);
        }
        clip
    }
}

pub struct TableRow<'a> {
    ui: &'a mut Ui,
    placed: &'a [PlacedCell],
    widths: &'a [f32],
    columns: &'a [Column<'a>],
    rect: egui::Rect,
    column: usize,
    left: f32,
    id: String,
    selectable: bool,
    compact: bool,
}

impl TableRow<'_> {
    /// Place an inline field, text, choice or row actions in the next clipped cell.
    #[inline]
    pub fn cell<R>(&mut self, add: impl FnOnce(&mut Ui) -> R) -> R {
        self.cell_with_info(egui::UiStackInfo::default(), add)
    }

    #[inline]
    pub(super) fn cell_with_info<R>(&mut self, info: egui::UiStackInfo, add: impl FnOnce(&mut Ui) -> R) -> R {
        let (builder, placed, width, compact) = self.prepare_cell(info);
        self.ui
            .scope_builder(builder, |child| {
                style_cell_ui(child, placed, width, compact);
                add(child)
            })
            .inner
    }

    #[inline(never)]
    fn prepare_cell(&mut self, info: egui::UiStackInfo) -> (egui::UiBuilder, PlacedCell, f32, bool) {
        let width = self.widths.get(self.column).copied().unwrap_or(0.0);
        let label = self.columns.get(self.column).map_or("", |c| c.label);
        let at = egui::Rect::from_min_size(egui::pos2(self.left, self.rect.top()), vec2(width, self.rect.height()));
        let placed = self.placed.get(self.column).copied().unwrap_or(PlacedCell { rect: at, clip_left: None, clip_right: None });
        solidcraft_ui_registry::publish_rect(&format!("{}:cell:{label}", self.id), placed.rect);
        self.column += 1;
        self.left += width + Tokens::get().space_8;
        let mut stack = info.with_tag_value(super::layout::LABEL, label.to_owned());
        if self.selectable {
            stack = stack.with_tag(CELL_SELECTION);
        }
        if self.compact {
            stack = stack.with_tag(COMPACT_TABLE);
        }
        let builder = egui::UiBuilder::new()
            .id_salt(self.column)
            .max_rect(placed.rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center))
            .ui_stack_info(stack);
        (builder, placed, width, self.compact)
    }
}

#[inline(never)]
fn style_cell_ui(ui: &mut Ui, placed: PlacedCell, width: f32, compact: bool) {
    ui.set_clip_rect(placed.clip(ui.clip_rect()));
    // Native dropdowns use the same inside focus border as cell editors.
    // Keep this local to table cells; regular forms retain their styling.
    let focus = solidcraft_theme::TabAccent::number_focus_color(ui);
    let t = Tokens::get();
    let visuals = ui.visuals_mut();
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, t.control_border.lerp_to_gamma(t.form_dim, 0.35));
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.5, focus);
    visuals.widgets.open.bg_stroke = egui::Stroke::new(1.5, focus);
    for state in [&mut visuals.widgets.inactive, &mut visuals.widgets.hovered, &mut visuals.widgets.active, &mut visuals.widgets.open] {
        state.corner_radius = t.control_radius.into();
        state.expansion = 0.0;
    }
    ui.spacing_mut().text_edit_width = width;
    if compact {
        ui.spacing_mut().interact_size.y = compact_cell_control_height();
        ui.spacing_mut().button_padding = vec2(t.space_6, t.space_2);
    }
}

/// Clipped row name beside compact actions. Tokens: control_height and scope font/spacing.
pub fn label_actions(ui: &mut Ui, text: &str, add: impl FnOnce(&mut Ui)) {
    let width = dimension(ui.available_width());
    ui.allocate_ui_with_layout(vec2(width * LABEL_ACTIONS_SHARE, cell_control_height(ui)), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        super::text(ui, text, super::Text::Cell);
    });
    add(ui);
}

/// Table heading text, for a custom heading that keeps the column's label beside its own
/// controls. Tokens: font_small, form_dim.
pub fn header_label(ui: &mut Ui, label: &str) {
    let t = Tokens::get();
    ui.add(
        egui::Label::new(egui::RichText::new(solidcraft_ui_text::tr_label(label)).font(crate::type_face::semibold(t.font_small)).color(t.form_dim))
            .truncate(),
    )
    .backing_on_hover_text(solidcraft_ui_text::tr_label(label));
}

/// How a table orders its rows by one column. `Listed` keeps the order the owner gave them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Sort {
    #[default]
    Listed,
    Ascending,
    Descending,
}

impl Sort {
    /// A click on the header steps ascending, descending, then back to the listed order.
    pub fn next(self) -> Self {
        match self {
            Sort::Listed => Sort::Ascending,
            Sort::Ascending => Sort::Descending,
            Sort::Descending => Sort::Listed,
        }
    }

    /// Order `items` by `key` in natural order (stable: equal names keep their listed order).
    pub fn apply<T>(self, items: &mut [T], key: impl Fn(&T) -> &str) {
        match self {
            Sort::Listed => {}
            Sort::Ascending => items.sort_by(|a, b| natural_cmp(key(a), key(b))),
            Sort::Descending => items.sort_by(|a, b| natural_cmp(key(b), key(a))),
        }
    }
}

/// Natural order for names: runs of digits compare by value ("d2" before "d10"), letters
/// ignore case ("Alpha" between "a" and "b"); exact ties fall back to the plain comparison.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    while let (Some(&p), Some(&q)) = (x.peek(), y.peek()) {
        let order = if p.is_ascii_digit() && q.is_ascii_digit() {
            let run = |it: &mut std::iter::Peekable<std::str::Chars<'_>>| {
                let mut digits = String::new();
                while let Some(c) = it.next_if(char::is_ascii_digit) {
                    digits.push(c);
                }
                digits
            };
            let (m, n) = (run(&mut x), run(&mut y));
            let (m_value, n_value) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
            // Compare the values by length then digits, so no run can overflow an integer;
            // "01" sorts after "1".
            m_value.len().cmp(&n_value.len()).then_with(|| m_value.cmp(n_value)).then_with(|| m.len().cmp(&n.len()))
        } else {
            x.next();
            y.next();
            p.to_lowercase().cmp(q.to_lowercase())
        };
        if order != Ordering::Equal {
            return order;
        }
    }
    x.next().is_some().cmp(&y.next().is_some()).then_with(|| a.cmp(b))
}

/// A header that sorts the table by its column. Clicking steps through [`Sort::next`]; the
/// chevron shows the current direction (up for ascending), and none when rows are as listed.
/// Tokens: control_radius, hover, space_4/14, font_small, form_dim/primary.
pub fn sort_header(ui: &mut Ui, label: &str, sort: &mut Sort) -> Response {
    let t = Tokens::get();
    let rect = ui.max_rect();
    let response = ui.allocate_rect(rect, egui::Sense::click());
    if response.hovered() {
        ui.painter().rect_filled(rect, t.control_radius, t.hover);
    }
    let text = solidcraft_ui_text::tr_label(label);
    let font = crate::type_face::semibold(t.font_small);
    let width = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), t.form_dim).size().x.ceil();
    let text_rect = egui::Rect::from_min_max(rect.min, egui::pos2((rect.left() + width).min(rect.right() - t.space_14 - t.space_4), rect.bottom()));
    super::text::paint_text(ui, text_rect, text, font, t.form_dim, false);
    let icon =
        egui::Rect::from_center_size(egui::pos2(text_rect.right() + t.space_4 + t.space_14 * 0.5, rect.center().y), vec2(t.space_14, t.space_14));
    if response.hovered() {
        match *sort {
            Sort::Ascending => crate::icons::paint_ink_flipped(ui.painter(), icon, "chevron", t.form_primary),
            Sort::Descending => crate::icons::paint_ink(ui.painter(), icon, "chevron", t.form_primary),
            Sort::Listed => crate::icons::paint_ink(ui.painter(), icon, "chevron", t.form_dim.gamma_multiply(0.5)),
        }
    }
    if response.clicked() {
        *sort = sort.next();
    }
    let tip = match *sort {
        Sort::Listed => "Sort A to Z",
        Sort::Ascending => "Sort Z to A",
        Sort::Descending => "Back to the original order",
    };
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), text));
    response.on_hover_cursor(egui::CursorIcon::PointingHand).backing_on_hover_text(solidcraft_ui_text::tr_label(tip))
}

/// Column removal appears inside the hovered header only. Keeps the former × button handle.
pub fn removable_header(ui: &mut Ui, label: &str) -> bool {
    let t = Tokens::get();
    let rect = ui.max_rect();
    let hovered = ui.rect_contains_pointer(rect);
    if hovered {
        ui.painter().rect_filled(rect, t.control_radius, t.hover);
    }
    let button = egui::Rect::from_center_size(egui::pos2(rect.right() - t.space_10, rect.center().y), vec2(t.space_10 * 2.0, t.space_10 * 2.0));
    let text_rect = egui::Rect::from_min_max(rect.min, egui::pos2(if hovered { button.left() } else { rect.right() }, rect.bottom()));
    ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| header_label(ui, label));
    if !hovered {
        return false;
    }
    let response = super::actions::icon_button_colored(ui, button, "close", "Remove the column", Some(t.form_error));
    solidcraft_ui_registry::publish_handle(&format!("dialog:button:{label}:×"), button.center());
    solidcraft_ui_registry::publish_rect(&format!("dialog:button:{label}:×"), button);
    response.clicked()
}

/// Icon-only row delete. The old Actions handles remain aliases for the bin target.
pub fn bin_button(ui: &mut Ui, tooltip: &str) -> Response {
    let t = Tokens::get();
    let size = cell_control_height(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    let response = super::actions::icon_button_colored(ui, rect, "delete", tooltip, Some(t.form_error));
    for (row, label) in
        [("Actions", "Delete"), ("Actions", "×"), (super::layout::label(ui), solidcraft_ui_text::tr_label("Delete")), (super::layout::label(ui), "×")]
    {
        let key = format!("dialog:button:{row}:{label}");
        solidcraft_ui_registry::publish_handle(&key, rect.center());
        solidcraft_ui_registry::publish_rect(&key, rect);
    }
    response
}

/// A button with a leading plus: the kit's normal fill, border, ink and hover highlight.
/// Tokens: control_radius, space_6/14/16, font_label, control_fill/border, form_ink, hover.
fn paint_icon_button(ui: &Ui, rect: egui::Rect, response: &Response, label: &str, centred: bool) {
    let t = Tokens::get();
    let (fill, ink, stroke) = super::actions::normal_button_look(ui, response);
    ui.painter().rect(rect, t.control_radius, fill, stroke, egui::StrokeKind::Inside);
    t.button_bevel(ui, response, false);
    let font = egui::FontId::proportional(t.font_label);
    let text_width = ui.painter().layout_no_wrap(label.to_owned(), font.clone(), ink).size().x.ceil();
    let content = t.space_14 + t.space_6 + text_width;
    let left = if centred { rect.center().x - content / 2.0 } else { rect.left() + t.space_16 };
    let icon = egui::Rect::from_center_size(egui::pos2(left + t.space_14 / 2.0, rect.center().y), vec2(t.space_14, t.space_14));
    crate::icons::paint_ink(ui.painter(), icon, "plus", ink);
    super::text::paint_text(ui, egui::Rect::from_min_max(egui::pos2(icon.right() + t.space_6, rect.top()), rect.max), label, font, ink, false);
}

/// Icon-only "+" button for a table header cell (for example adding a configuration column in the
/// frozen top-right corner of the swapped configuration table), matching [`bin_button`] below it.
pub fn plus_button(ui: &mut Ui, label: &str) -> Response {
    let size = cell_control_height(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
    let response = super::actions::icon_button_at(ui, rect, "plus", label);
    let key = format!("dialog:button:{}:{label}", super::layout::label(ui));
    solidcraft_ui_registry::publish_handle(&key, rect.center());
    solidcraft_ui_registry::publish_rect(&key, rect);
    response
}

fn add_menu_button<R>(ui: &mut Ui, label: &str, sibling_label: &str, tooltip: &str, handle: &str, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let t = Tokens::get();
    let shown = solidcraft_ui_text::tr_label(label);
    let sibling = solidcraft_ui_text::tr_label(sibling_label);
    let font = egui::FontId::proportional(t.font_label);
    let text_w = ui
        .painter()
        .layout_no_wrap(shown.to_owned(), font.clone(), t.form_ink)
        .size()
        .x
        .max(ui.painter().layout_no_wrap(sibling.to_owned(), font, t.form_ink).size().x)
        .ceil();
    let width = text_w + t.space_16 * 2.0 + t.space_14 + t.space_6;
    let (rect, response) = ui.allocate_exact_size(vec2(width, t.control_height), egui::Sense::click());
    paint_icon_button(ui, rect, &response, shown, true);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), shown));
    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand).backing_on_hover_text(solidcraft_ui_text::tr_label(tooltip));
    solidcraft_ui_registry::publish_handle(handle, rect.center());
    solidcraft_ui_registry::publish_rect(handle, rect);
    let popup = Container::new(ui.ctx(), Surface::Popup).menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let open = popup.is_open();
    let result = popup.show(|ui| super::scope(ui, add)).map(|r| r.inner);
    if open {
        ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
    }
    result
}

/// The Configuration Table's "+ Add column" button, above the table. It opens the column menu
/// (a filter field and the choices), which stays open for a click inside it; entries close it.
pub fn add_column_button<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    add_menu_button(ui, "Add column", "Add row", "Add Column", "dialog:menu:Add Column", add)
}

/// The Configuration Table's "+ Add row" button, shown in place of [`add_column_button`] while
/// configurations are displayed as columns so each added parameter, feature or look becomes a row.
pub fn add_row_button<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    add_menu_button(ui, "Add row", "Add column", "Add Row", "dialog:menu:Add Row", add)
}

/// Active configuration status, on the same line as the name and optional Apply action.
pub fn active_pill(ui: &mut Ui) {
    let t = Tokens::get();
    let label = solidcraft_ui_text::tr_label("Active");
    let width = label_width(ui, label) + t.space_16;
    let (rect, response) = ui.allocate_exact_size(vec2(width, t.font_small + t.space_6), egui::Sense::hover());
    ui.painter().rect(rect, t.radius_xl, t.control_fill, t.control_border_stroke(t.control_border), egui::StrokeKind::Inside);
    super::text::paint_text(ui, rect.shrink2(vec2(t.space_8, 0.0)), label, crate::type_face::semibold(t.font_small), t.form_primary, false);
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, ui.is_enabled(), label));
    solidcraft_ui_registry::publish_handle(&format!("dialog:inline:{label}"), rect.center());
    solidcraft_ui_registry::publish_rect(&format!("dialog:inline:{label}"), rect);
}

#[cfg(test)]
#[path = "table_tests.rs"]
mod tests;
