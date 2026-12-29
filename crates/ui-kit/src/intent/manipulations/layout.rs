//! Pane-local placement for projected annotation footprints. Measurement,
//! witness geometry, orientation, edit routing and saved placement stay with
//! their owners. Only the painted and hit-tested rectangles move here.
use crate::{Item, Menu, MenuAnchor};
use egui::{Id, Rect, Ui, Vec2, vec2};
use solidcraft_theme::Tokens;

/// In descending precedence. A grip is fixed, even under a focused value.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Priority {
    Grip,
    Focused,
    Placed,
    Normal,
    /// Follows the pointer. Never move a target out from under a press.
    Preview,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LabelBox {
    /// Stable mark identity in the owning pane, independent of display text.
    pub id: Id,
    /// Projected axis-aligned footprint, including any rotation and padding.
    pub rect: Rect,
    pub priority: Priority,
}

impl LabelBox {
    pub fn new(id: Id, rect: Rect, priority: Priority) -> Self {
        Self { id, rect, priority }
    }
}

/// One per layout pass. Reserve interactive obstacles first, then submit
/// the dimensions and values together in any order.
pub struct LabelLayout {
    view: Rect,
    gap: f32,
    pub(super) occupied: Vec<Rect>,
    pub(super) panels: Vec<Rect>,
    overflow: Option<Rect>,
}

impl LabelLayout {
    pub fn new(view: Rect, gap: f32) -> Self {
        Self { view, gap: if gap.is_finite() { gap.max(0.) } else { 0. }, occupied: Vec::new(), panels: Vec::new(), overflow: None }
    }

    /// Foreground panels occlude even temporary captions, unlike canvas marks.
    pub fn reserve_panel(&mut self, rect: Rect) {
        if rect.is_finite() && rect.is_positive() && self.view.intersects(rect) {
            self.panels.push(rect);
            self.occupied.push(rect);
        }
    }

    pub fn reserve(&mut self, rect: Rect) {
        if rect.is_finite() && rect.is_positive() && self.view.intersects(rect) {
            self.occupied.push(rect);
        }
    }

    /// Keep input order. Return indices that could not be placed in local
    /// lanes, in stable menu order. Skip painting and hit-testing these
    /// original footprints and offer their IDs through overflow_ui.
    pub fn arrange(&mut self, labels: &mut [LabelBox]) -> Vec<usize> {
        let mut order: Vec<_> = (0..labels.len()).collect();
        order.sort_unstable_by_key(|&i| (labels[i].priority, labels[i].id.value(), i));
        self.overflow = None;
        if !self.view.is_finite() || !self.view.is_positive() || !self.view.size().is_finite() {
            return order;
        }
        let mut pass = Pass::new(self.view, self.gap, &self.occupied);
        let mut hidden = Vec::new();
        let lower = order.partition_point(|&i| labels[i].priority <= Priority::Focused);
        for &i in &order[..lower] {
            let item = &mut labels[i];
            if item.priority == Priority::Grip {
                if usable(item.rect) && self.view.intersects(item.rect) {
                    pass.reserve(item.rect);
                } else {
                    hidden.push(i);
                }
            } else if let Some(rect) = pass.place(item.rect) {
                item.rect = rect;
            } else {
                hidden.push(i);
            }
        }
        // Only displace a label for the menu if there really is overflow.
        // On a crowded pane reserve it after the editor, before lower ranks.
        let protected = pass.occupied.len();
        let mut placed = Vec::new();
        let unresolved = hidden.len();
        for retry in [false, true] {
            for &i in &order[lower..] {
                if let Some(rect) = pass.place(labels[i].rect) {
                    placed.push((i, rect));
                } else {
                    hidden.push(i);
                }
            }
            if retry || hidden.is_empty() {
                break;
            }
            self.overflow = pass.badge();
            if self.overflow.is_some() {
                break;
            }
            let mut next = Pass::new(self.view, self.gap, &pass.occupied[..protected]);
            self.overflow = next.badge();
            if self.overflow.is_none() {
                break;
            }
            pass = next;
            hidden.truncate(unresolved);
            placed.clear();
        }
        for (i, rect) in placed {
            labels[i].rect = rect;
        }
        self.occupied = pass.occupied;
        hidden
    }

    /// Both pointer ownership and the menu use the same pane-local button.
    pub fn overflow_rect(&self) -> Option<Rect> {
        self.overflow
    }

    /// The caller supplies meaningful accessible names and resolves the
    /// returned ID against the current owner. No row index becomes a target.
    pub fn overflow_ui(&self, ui: &Ui, rows: &[(Id, String)]) -> Option<Id> {
        let rect = self.overflow?;
        if rows.is_empty() || !ui.clip_rect().contains_rect(rect) {
            return None;
        }
        let id = ui.make_persistent_id("dimension-overflow");
        let response = ui.interact(rect, id, egui::Sense::click());
        let title = format!("{} (+{})", solidcraft_ui_text::tr_by_id("ui.show_dimensions"), rows.len());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &title));
        super::semantics(&response, egui::accesskit::Role::Button, &title);
        let t = Tokens::get();
        let (fill, ink, stroke) = crate::actions::normal_button_look(ui, &response);
        let stroke = if response.has_focus() { egui::Stroke::new(t.space_2, t.accent) } else { stroke };
        ui.painter().rect(rect, t.radius_sm, fill, stroke, egui::StrokeKind::Inside);
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, "…", egui::FontId::proportional(t.font_body), ink);
        let ctx = ui.ctx();
        let popup = id.with("list");
        let frame = ctx.cumulative_frame_nr();
        let open = ctx.data(|d| d.get_temp::<u64>(popup)).is_some_and(|seen| seen.saturating_add(1) >= frame);
        let pressed = response.clicked();
        if !pressed && !open {
            return None;
        }
        let items = menu_rows(rows, 0);
        let out = Menu::popup_with_bounds(ctx, popup, MenuAnchor::Rect(rect), &items, pressed && !open, self.view);
        if out.close || out.picked.is_some() {
            ctx.data_mut(|d| d.remove::<u64>(popup));
        } else {
            ctx.data_mut(|d| d.insert_temp(popup, frame));
        }
        let key = out.picked?.id.parse::<u64>().ok()?;
        rows.iter().find(|(id, _)| id.value() == key).map(|(id, _)| *id)
    }
}

// Stay below the menu's per-level row limit even for very dense sketches.
// Range headings only navigate. The leaves always resolve to stable IDs.
fn menu_rows(rows: &[(Id, String)], offset: usize) -> Vec<Item> {
    const PAGE: usize = 256;
    if rows.len() <= PAGE {
        return rows.iter().map(|(key, label)| Item::action(&key.value().to_string(), label, "")).collect();
    }
    let stride = rows.len().div_ceil(PAGE).max(PAGE);
    rows.chunks(stride)
        .enumerate()
        .map(|(i, group)| {
            let start = offset + i * stride;
            let range = format!("{}–{}", start + 1, start + group.len());
            Item::submenu(&range, &range, "", menu_rows(group, start))
        })
        .collect()
}

fn usable(rect: Rect) -> bool {
    rect.is_finite() && rect.is_positive() && rect.size().is_finite()
}

// Index occupied footprints by horizontal bands to bound the number of
// nearby rows examined per candidate on tall, densely dimensioned views.
const BANDS: usize = 32;

struct Pass {
    view: Rect,
    gap: f32,
    occupied: Vec<Rect>,
    bands: [Vec<usize>; BANDS],
}

impl Pass {
    fn new(view: Rect, gap: f32, blocked: &[Rect]) -> Self {
        let mut pass = Self { view, gap, occupied: Vec::new(), bands: std::array::from_fn(|_| Vec::new()) };
        for &rect in blocked {
            pass.reserve(rect);
        }
        pass
    }

    fn rows(&self, rect: Rect) -> std::ops::RangeInclusive<usize> {
        let band = |y: f32| (((y - self.view.top()) / self.view.height() * BANDS as f32) as usize).min(BANDS - 1);
        band(rect.top())..=band(rect.bottom())
    }

    fn reserve(&mut self, rect: Rect) {
        for row in self.rows(rect.expand(self.gap)) {
            self.bands[row].push(self.occupied.len());
        }
        self.occupied.push(rect);
    }

    fn fits(&self, rect: Rect) -> bool {
        self.view.contains_rect(rect)
            && !self.rows(rect).any(|row| self.bands[row].iter().any(|&i| self.occupied[i].expand(self.gap).intersect(rect).is_positive()))
    }

    fn place(&mut self, preferred: Rect) -> Option<Rect> {
        if !usable(preferred) || preferred.width() > self.view.width() || preferred.height() > self.view.height() {
            return None;
        }
        let size = preferred.size();
        let start = preferred.min.min(self.view.max - size).max(self.view.min);
        let step = size + Vec2::splat(self.gap + 0.5);
        // Keep leaders short. Try the original, the two nearest vertical
        // lanes, then both sides and their adjacent lanes, with stable ties.
        for (x, y) in
            [(0., 0.), (0., -1.), (0., 1.), (-1., 0.), (1., 0.), (0., -2.), (0., 2.), (-1., -1.), (1., -1.), (-1., 1.), (1., 1.), (0., -3.), (0., 3.)]
        {
            let rect = Rect::from_min_size(start + step * vec2(x, y), size);
            if self.fits(rect) {
                self.reserve(rect);
                return Some(rect);
            }
        }
        None
    }

    fn badge(&mut self) -> Option<Rect> {
        let size = Vec2::splat(Tokens::get().space_24).min(self.view.size());
        for corner in [self.view.right_top(), self.view.left_top(), self.view.right_bottom(), self.view.left_bottom()] {
            if let Some(rect) = self.place(Rect::from_center_size(corner, size)) {
                return Some(rect);
            }
        }
        None
    }
}

/// Prefer nearby outward readings. Keep several rings available so two
/// values sharing a tip can take different directions even at a pane edge.
pub(super) fn readings(view: Rect, label: &super::Label<'_>, size: Vec2, blocked: &[Rect], previous: Option<usize>) -> Vec<(Rect, usize)> {
    let t = Tokens::get();
    let mut options = Vec::new();
    if !view.is_finite() || !size.is_finite() || !view.contains(label.anchor) || size.x > view.width() || size.y > view.height() {
        return options;
    }
    let away = super::direction(label.anchor - label.pivot).unwrap_or(Vec2::UP);
    let half = size * 0.5;
    let mut ranked = Vec::with_capacity(16);
    let pivot = Rect::from_center_size(label.pivot, Vec2::splat(t.space_10 * 2.0));
    // Screen-space compass directions at 22.5 degree intervals.
    let octants = [vec2(1., 0.), vec2(0.92388, 0.382683), Vec2::splat(std::f32::consts::FRAC_1_SQRT_2), vec2(0.382683, 0.92388)];
    for ring in 0..12 {
        let gap = t.space_12 + ring as f32 * t.font_body * 0.72;
        for side in 0..16 {
            let v = octants[side % 4];
            let dir = match side / 4 {
                0 => v,
                1 => vec2(-v.y, v.x),
                2 => -v,
                _ => vec2(v.y, -v.x),
            };
            let offset = dir.round() * half + dir * gap;
            let min = (label.anchor + offset - half).min(view.max - size).max(view.min);
            let rect = Rect::from_min_size(min, size);
            if rect.distance_to_pos(label.anchor) < t.space_10
                || rect.intersects(pivot)
                || blocked.iter().any(|b| b.expand(t.space_2).intersects(rect))
            {
                continue;
            }
            let delta = rect.center() - label.anchor;
            let retention = if previous == Some(side) { 0.65 } else { 0.0 };
            let Some((distance, unit)) = cad_geom::vector::length_and_unit(super::components(delta)) else { continue };
            let alignment = cad_geom::vector::dot(super::components(away), unit);
            let cost = distance as f32 / t.font_body - 0.75 * alignment as f32 - retention;
            ranked.push((cost, rect, side));
        }
        ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
        options.extend(ranked.drain(..).map(|(_, rect, side)| (rect, side)));
        if options.len() >= 32 {
            break;
        }
    }
    options
}
