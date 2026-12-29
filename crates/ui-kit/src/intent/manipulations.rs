//! Screen-only controls for the spatial presentation of existing Value nodes.
//! Hosts own input routing, capture and the outer viewport surface.
mod coverage;
mod layout;
mod reading;
pub use layout::{LabelBox, LabelLayout, Priority};

use super::{present::semantics, text::resolve, values, widget_id};
use egui::{Color32, Painter, Pos2, Rect, Response, Shape, Stroke, Ui, Vec2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::{Act, InstanceEpoch, Intent, Node, NodeId, NodeKind, Phase, PointerPrecision, ValueData, ValueNode, ValueType};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub enum Mark {
    Surface {
        pivot: Pos2,
        style: HandleStyle,
    },
    Span {
        pivot: Pos2,
        end: Pos2,
        axis: Vec2,
        ink: HandleInk,
        style: HandleStyle,
    },
    Turn {
        pivot: Pos2,
        arc: Vec<Pos2>,
        guide: Vec<Pos2>,
        tangent: Option<Vec2>,
        clearance: Option<Rect>,
        rolling: bool,
        ink: HandleInk,
        style: HandleStyle,
    },
    Plane {
        pivot: Pos2,
        axes: [Vec2; 2],
        inks: [HandleInk; 2],
        style: HandleStyle,
    },
}

#[derive(Clone, Copy, Debug)]
pub enum HandleInk {
    Neutral,
    WorldX,
    WorldY,
    WorldZ,
}

impl HandleInk {
    fn colors(self, t: &Tokens) -> [Color32; 3] {
        match self {
            Self::Neutral => t.handle_neutral,
            Self::WorldX => t.handle_axes[0],
            Self::WorldY => t.handle_axes[1],
            Self::WorldZ => t.handle_axes[2],
        }
    }
}

#[derive(Clone, Copy)]
enum HandleState {
    Idle,
    Hover,
    Drag,
}

#[derive(Clone, Copy, Debug)]
pub enum ArrowHead {
    Chevron,
    Triangle,
}

/// View-local styling. The presenter snapshots it when a gesture begins.
#[derive(Clone, Copy, Debug)]
pub struct HandleStyle {
    pub scale: f32,
    pub head: ArrowHead,
    /// Multiplier for the recipe's nominal head length.
    pub head_length_scale: f32,
    /// Half the width of the head divided by its length.
    pub head_half_width_ratio: f32,
    /// Casing thickness on one side at unit scale.
    pub border_width: f32,
    pub border_opacity: f32,
    pub border_color: Color32,
    /// Optional ink for idle, hover and drag.
    pub arrow_colors: Option<[Color32; 3]>,
}

impl HandleStyle {
    pub fn themed(t: &Tokens) -> Self {
        Self {
            scale: 1.0,
            head: ArrowHead::Chevron,
            head_length_scale: 1.0,
            head_half_width_ratio: 0.56,
            border_width: t.space_10 * 0.145,
            border_opacity: 1.0,
            border_color: t.handle_outline,
            arrow_colors: None,
        }
    }

    /// Paint a host-owned fallback without relocating its existing grip.
    pub fn paint_span_at(self, p: &Painter, pivot: Pos2, grip: Pos2, hover: bool, dragging: bool) {
        if separation(pivot, grip) < Tokens::get().space_8 * self.scale() {
            self.paint_fixed_base(p, pivot);
            return;
        }
        let Some(dir) = direction(grip - pivot) else { return };
        let t = Tokens::get();
        let state = if dragging {
            HandleState::Drag
        } else if hover {
            HandleState::Hover
        } else {
            HandleState::Idle
        };
        let short = Mark::short_span(pivot, grip, self, &t);
        let arrow = self.arrow(grip, dir, ArrowRecipe::span(short, &t), state, HandleInk::Neutral, &t);
        let color = self.color(HandleInk::Neutral, state, &t);
        arrow.paint_fixed(p, &[pivot, grip], None, pivot, color, self);
    }

    fn base_radius(self, t: &Tokens) -> f32 {
        t.space_4 * 1.125 * self.scale()
    }

    fn paint_base_core(self, p: &Painter, pivot: Pos2, t: &Tokens) {
        p.circle_filled(pivot, self.base_radius(t) * 0.54, t.handle_outline);
    }

    /// End-on lengths retain a stationary base without a directional tip.
    fn paint_fixed_base(self, p: &Painter, pivot: Pos2) {
        let t = Tokens::get();
        let casing = self.casing(&t);
        let radius = self.base_radius(&t);
        p.circle_filled(pivot, radius + visible_width(casing), casing.color);
        p.circle_filled(pivot, radius, self.color(HandleInk::Neutral, HandleState::Idle, &t));
        self.paint_base_core(p, pivot, &t);
    }

    /// A dashed visual connection to the unchanged model anchor.
    pub fn paint_span_leader(self, p: &Painter, ends: [Pos2; 2]) {
        let t = Tokens::get();
        let ink = self.span_leader_ink(&t);
        round_guide(p, &ends, ink, self.casing(&t), t.space_3 * self.scale(), t.space_3 * self.scale());
    }

    pub fn span_leader_bounds(self, ends: [Pos2; 2]) -> Rect {
        let t = Tokens::get();
        Rect::from_points(&ends).expand(self.span_leader_ink(&t).width * 0.5 + visible_width(self.casing(&t)))
    }

    /// Move records the starting pivot while its directional grips follow the part.
    pub fn paint_translation_trace(self, p: &Painter, start: Pos2, current: Pos2) {
        if start == current {
            return;
        }
        let t = Tokens::get();
        let scale = self.scale();
        let ink = self.color(HandleInk::Neutral, HandleState::Drag, &t);
        let width = t.space_10 * 0.14 * scale;
        round_guide(p, &[start, current], Stroke::new(width, ink), Stroke::NONE, t.space_4 * scale, t.space_4 * scale);
        let casing = self.casing(&t);
        let cross = |width, color| {
            let mut coverage = coverage::Coverage::default();
            for axis in [Vec2::X, Vec2::Y] {
                let arm = axis * (t.space_10 * 0.9 * scale);
                coverage.stroke(&[start - arm, start + arm], width, true);
            }
            coverage.paint(p, color);
        };
        if visible_width(casing) > 0.0 {
            cross(width + 2.0 * casing.width, casing.color);
        }
        cross(width, ink);
    }

    fn span_leader_ink(self, t: &Tokens) -> Stroke {
        Stroke::new(t.space_10 * 0.13 * self.scale(), self.color(HandleInk::Neutral, HandleState::Idle, t))
    }
    fn bounded(value: f32, min: f32, max: f32, fallback: f32) -> f32 {
        if value.is_finite() { value.clamp(min, max) } else { fallback }
    }

    fn scale(self) -> f32 {
        Self::bounded(self.scale, 0.5, 3.0, 1.0)
    }

    fn color(self, ink: HandleInk, state: HandleState, t: &Tokens) -> Color32 {
        self.arrow_colors.unwrap_or_else(|| ink.colors(t))[state as usize]
    }

    fn casing(self, t: &Tokens) -> Stroke {
        let opacity = Self::bounded(self.border_opacity, 0.0, 1.0, 1.0);
        let width = Self::bounded(self.border_width, 0.0, t.space_8, t.space_10 * 0.145) * self.scale();
        Stroke::new(width, self.border_color.gamma_multiply(opacity))
    }

    fn halo(self, color: Color32, state: HandleState, t: &Tokens) -> Stroke {
        match state {
            HandleState::Idle => Stroke::NONE,
            HandleState::Hover => Stroke::new(t.space_2 * self.scale(), color.gamma_multiply(0.27)),
            HandleState::Drag => Stroke::new(t.space_10 * 0.25 * self.scale(), Color32::WHITE.gamma_multiply(0.75)),
        }
    }
    fn head_length(self, nominal: f32) -> f32 {
        nominal * self.scale() * Self::bounded(self.head_length_scale, 0.5, 2.0, 1.0)
    }

    fn arrow(self, tip: Pos2, dir: Vec2, recipe: ArrowRecipe, state: HandleState, ink: HandleInk, t: &Tokens) -> Arrow {
        let length = self.head_length(recipe.length) * (1.0 + [0.0, 0.06, 0.12][state as usize]);
        let back = tip - dir * length;
        let wing = dir.rot90() * (length * Self::bounded(self.head_half_width_ratio, 0.2, 1.0, 0.56));
        let width = (recipe.width + t.space_10 * [0.0, 0.065, 0.115][state as usize]) * self.scale();
        let halo = self.halo(self.color(ink, state, t), state, t);
        Arrow { points: [back + wing, tip, back - wing], width, casing: self.casing(t), head: self.head, halo, start_cap: recipe.start_cap }
    }
}

#[derive(Clone, Copy)]
struct ArrowRecipe {
    length: f32,
    width: f32,
    start_cap: bool,
}

impl ArrowRecipe {
    fn span(short: bool, t: &Tokens) -> Self {
        Self { length: if short { t.space_8 } else { t.space_10 }, width: t.space_10 * 0.23, start_cap: true }
    }

    fn turn(short: bool, t: &Tokens) -> Self {
        Self { length: if short { t.space_8 } else { t.space_10 }, width: t.space_10 * 0.24, start_cap: true }
    }
}

#[derive(Clone, Copy)]
struct Arrow {
    points: [Pos2; 3],
    width: f32,
    casing: Stroke,
    head: ArrowHead,
    halo: Stroke,
    start_cap: bool,
}

impl Arrow {
    fn bounds(self) -> Rect {
        // Round caps and joins extend by the outer stroke radius.
        Rect::from_points(&self.points).expand(self.stroke_extent())
    }

    fn stroke_extent(self) -> f32 {
        self.width * 0.5 + visible_width(self.casing)
    }

    fn paint(self, p: &Painter, path: &[Pos2], measured: Option<[Pos2; 2]>, ink: Color32) {
        self.paint_halo(p, path, measured);
        self.paint_casing(p, path, measured);
        self.paint_ink(p, path, measured, ink);
    }

    fn paint_fixed(self, p: &Painter, path: &[Pos2], measured: Option<[Pos2; 2]>, pivot: Pos2, ink: Color32, style: HandleStyle) {
        let t = Tokens::get();
        let border = visible_width(self.casing);
        let radius = style.base_radius(&t);
        let layer = |color: Color32, rim| {
            let mut coverage = coverage::Coverage::default();
            coverage.circle(pivot, radius + rim);
            self.add_layer(&mut coverage, path, measured, rim);
            coverage.paint(p, color);
        };
        if self.halo.width > 0.0 {
            layer(self.halo.color, border + self.halo.width);
        }
        if border > 0.0 {
            layer(self.casing.color, border);
        }
        layer(ink, 0.0);
        style.paint_base_core(p, pivot, &t);
    }

    fn paint_halo(self, p: &Painter, path: &[Pos2], measured: Option<[Pos2; 2]>) {
        if self.halo.width > 0.0 {
            self.paint_layer(p, path, measured, self.halo.color, visible_width(self.casing) + self.halo.width);
        }
    }
    fn paint_casing(self, p: &Painter, path: &[Pos2], measured: Option<[Pos2; 2]>) {
        let border = visible_width(self.casing);
        if border > 0.0 {
            self.paint_layer(p, path, measured, self.casing.color, border);
        }
    }

    fn paint_ink(self, p: &Painter, path: &[Pos2], measured: Option<[Pos2; 2]>, ink: Color32) {
        self.paint_layer(p, path, measured, ink, 0.0);
    }

    fn paint_layer(self, p: &Painter, path: &[Pos2], measured: Option<[Pos2; 2]>, color: Color32, border: f32) {
        let mut coverage = coverage::Coverage::default();
        self.add_layer(&mut coverage, path, measured, border);
        coverage.paint(p, color);
    }

    fn add_layer(self, coverage: &mut coverage::Coverage, path: &[Pos2], measured: Option<[Pos2; 2]>, border: f32) {
        let width = self.width + 2.0 * border;
        if let Some(points) = measured {
            coverage.stroke(&points, width, true);
        }
        match self.head {
            ArrowHead::Chevron => {
                let [left, tip, right] = self.points;
                let before = tip.lerp(left, 0.2);
                let after = tip.lerp(right, 0.2);
                let apex = before.lerp(tip, 0.5).lerp(tip.lerp(after, 0.5), 0.5);
                let mut shaft = path.to_vec();
                if let Some(last) = shaft.last_mut() {
                    *last = apex;
                }
                coverage.stroke(&shaft, width, self.start_cap);
                let bend = |t| before.lerp(tip, t).lerp(tip.lerp(after, t), t);
                coverage.stroke(&[left, before, bend(0.25), apex, bend(0.75), after, right], width, true);
            }
            ArrowHead::Triangle => {
                let mut shaft = path.to_vec();
                if let Some(end) = shaft.last_mut() {
                    *end = self.points[0].lerp(self.points[2], 0.5);
                }
                coverage.stroke(&shaft, width, self.start_cap);
                coverage.triangle(self.points);
                if border > 0.0 {
                    let [a, b, c] = self.points;
                    coverage.stroke(&[a, b, c, a], 2.0 * border, true);
                }
            }
        }
    }
}

fn visible_width(stroke: Stroke) -> f32 {
    if stroke.color.a() > 0 { stroke.width } else { 0.0 }
}

fn round_path(p: &Painter, points: &[Pos2], stroke: Stroke) {
    stroke_path(p, points, stroke, [true, true]);
}

fn stroke_path(p: &Painter, points: &[Pos2], stroke: Stroke, caps: [bool; 2]) {
    if stroke.width <= 0.0 || stroke.color.a() == 0 || points.len() < 2 {
        return;
    }
    let mut points = points.to_vec();
    points.dedup();
    let [first, .., last] = points.as_slice() else { return };
    let ends = [*first, *last];
    if first == last {
        points.pop();
        p.add(Shape::closed_line(points, stroke));
        return;
    }
    if let [a, b] = points.as_slice() {
        p.line_segment([*a, *b], stroke);
    } else {
        p.add(Shape::line(points, stroke));
    }
    for (point, cap) in ends.into_iter().zip(caps) {
        if cap {
            p.circle_filled(point, stroke.width * 0.5, stroke.color);
        }
    }
}
fn round_guide(p: &Painter, points: &[Pos2], ink: Stroke, casing: Stroke, dash: f32, gap: f32) {
    let border = visible_width(casing);
    let outer = Stroke::new(ink.width + 2.0 * border, casing.color);
    // Reserve room for the caps so guides still read as separate dashes.
    let dashes = crate::dashed_line(points, p.clip_rect(), ink, dash, gap + outer.width);
    let draw = |stroke| {
        for dash in &dashes {
            match dash {
                Shape::LineSegment { points, .. } => round_path(p, points, stroke),
                Shape::Path(path) => round_path(p, &path.points, stroke),
                _ => {}
            }
        }
    };
    if border > 0.0 {
        draw(outer);
    }
    draw(ink);
}
fn components(v: Vec2) -> [f64; 3] {
    [v.x.into(), v.y.into(), 0.0]
}

fn separation(a: Pos2, b: Pos2) -> f32 {
    cad_geom::vector::length(components(a - b)) as f32
}

fn direction(v: Vec2) -> Option<Vec2> {
    let [x, y, _] = cad_geom::vector::unit(components(v))?;
    Some(vec2(x as f32, y as f32))
}

fn hit_radius(precision: PointerPrecision) -> f32 {
    let t = Tokens::get();
    match precision {
        PointerPrecision::Fine => t.space_10,
        PointerPrecision::Coarse => t.space_24,
    }
}

impl Mark {
    pub fn pivot(&self) -> Pos2 {
        match self {
            Self::Surface { pivot, .. } | Self::Span { pivot, .. } | Self::Turn { pivot, .. } | Self::Plane { pivot, .. } => *pivot,
        }
    }

    fn style(&self) -> HandleStyle {
        match self {
            Self::Surface { style, .. } | Self::Span { style, .. } | Self::Turn { style, .. } | Self::Plane { style, .. } => *style,
        }
    }

    /// Keep a short or zero span discoverable without changing its measured length.
    pub fn grip(&self) -> Option<Pos2> {
        let t = Tokens::get();
        let grip = match self {
            Self::Surface { pivot, .. } => *pivot,
            Self::Span { pivot, end, axis, style, .. } => {
                *pivot + direction(*axis)? * separation(*pivot, *end).max(t.space_24 * style.scale().max(1.0))
            }
            Self::Turn { arc, .. } => *arc.last()?,
            Self::Plane { pivot, axes: [u, v], style, .. } => *pivot + (*u + *v) * ((t.space_14 + t.space_8) * style.scale()),
        };
        grip.is_finite().then_some(grip)
    }

    /// Screen length for resolving overlapping stems in one pane.
    pub fn stem_length(&self) -> Option<f32> {
        Some(separation(self.pivot(), self.grip()?))
    }

    pub fn hit_grip(&self, point: Pos2, precision: PointerPrecision) -> bool {
        !self.turn_clearance().is_some_and(|bounds| bounds.contains(point))
            && self.grip().is_some_and(|p| separation(p, point) <= self.grip_radius(precision))
    }

    pub fn hit(&self, point: Pos2, precision: PointerPrecision) -> bool {
        !self.turn_clearance().is_some_and(|bounds| bounds.contains(point))
            && (self.hit_grip(point, precision) || self.head_bounds().any(|bounds| bounds.contains(point)))
    }

    /// Test the drawn Turn shaft independently of its primary grip and head.
    pub fn hit_turn_arc(&self, point: Pos2, precision: PointerPrecision) -> bool {
        let Self::Turn { arc, style, rolling, .. } = self else { return false };
        if self.turn_clearance().is_some_and(|bounds| bounds.contains(point)) {
            return false;
        }
        let Some(grip) = self.grip() else { return false };
        let t = Tokens::get();
        let Some(arrow) = self.arrows(grip, HandleState::Idle, &t)[0] else { return false };
        let reach = match precision {
            PointerPrecision::Fine => t.space_8,
            PointerPrecision::Coarse => t.space_12,
        } * style.scale().max(1.0);
        Self::turn_shaft(arc, grip, arrow, *style, &t, *rolling).windows(2).any(|pair| {
            let [from, to] = [pair[0], pair[1]];
            let Some((length, unit)) = cad_geom::vector::length_and_unit(components(to - from)) else { return false };
            let along = cad_geom::vector::dot(components(point - from), unit).clamp(0.0, length);
            let projected = from + vec2(unit[0] as f32, unit[1] as f32) * along as f32;
            separation(projected, point) <= reach
        })
    }

    /// Mask the overlapping part of a Turn, retaining its projected path and tip.
    pub fn clear_turn_shaft(&mut self, obstruction: Rect) {
        if let Self::Turn { clearance, .. } = self {
            *clearance = Some(obstruction.expand(Tokens::get().space_2));
        }
    }

    fn turn_clearance(&self) -> Option<Rect> {
        if let Self::Turn { clearance, .. } = self { *clearance } else { None }
    }

    fn turn_overlap_opacity(&self, grip: Pos2, clearance: Rect, t: &Tokens) -> f32 {
        let reach = t.space_10 * self.style().scale();
        (1.0 - clearance.distance_to_pos(grip) / reach).clamp(0.0, 1.0)
    }

    fn outside_turn_clearance(&self, outer: Rect) -> impl Iterator<Item = Rect> {
        let Some(cut) = self.turn_clearance().map(|bounds| outer.intersect(bounds)).filter(Rect::is_positive) else {
            return [outer, Rect::NOTHING, Rect::NOTHING, Rect::NOTHING].into_iter().filter(Rect::is_positive);
        };
        [
            Rect::from_min_max(outer.min, egui::pos2(outer.right(), cut.top())),
            Rect::from_min_max(egui::pos2(outer.left(), cut.bottom()), outer.max),
            Rect::from_min_max(egui::pos2(outer.left(), cut.top()), egui::pos2(cut.left(), cut.bottom())),
            Rect::from_min_max(egui::pos2(cut.right(), cut.top()), egui::pos2(outer.right(), cut.bottom())),
        ]
        .into_iter()
        .filter(Rect::is_positive)
    }

    pub fn grip_radius(&self, precision: PointerPrecision) -> f32 {
        let radius = hit_radius(precision) * self.style().scale().max(1.0);
        if let Self::Surface { style, .. } = self { radius.max(Self::surface_radius(*style, &Tokens::get())) } else { radius }
    }

    /// Reserve both the primary grip and visible arrowheads for value placement.
    pub fn grip_bounds(&self, precision: PointerPrecision) -> Option<Rect> {
        let grip = Rect::from_center_size(self.grip()?, Vec2::splat(self.grip_radius(precision) * 2.0));
        Some(self.head_bounds().fold(grip, Rect::union))
    }

    /// Reserve local painted geometry and the precision hit area. Split a turn into
    /// segment bounds so an editor can still use the open space inside the arc.
    pub fn obstacle_bounds(&self, precision: PointerPrecision, moving: Option<Pos2>) -> Vec<Rect> {
        let Some(start) = self.grip() else { return Vec::new() };
        let grip = moving.unwrap_or(start);
        if !grip.is_finite() {
            return Vec::new();
        }
        let t = Tokens::get();
        let mut bounds = vec![Rect::from_center_size(grip, Vec2::splat(self.grip_radius(precision) * 2.0))];
        let arrows = self.arrows(grip, HandleState::Drag, &t);
        bounds.extend(self.details(grip, arrows, &t));
        let [a, b, _, _] = arrows;
        match self {
            Self::Span { pivot, end, .. } => {
                let base = self.style().base_radius(&t) + visible_width(self.style().casing(&t));
                bounds.push(Rect::from_center_size(*pivot, Vec2::splat(2.0 * base)));
                if let Some(arrow) = a
                    && let Some(neck) = Self::span_neck(*pivot, *end, grip, self.style(), &t)
                {
                    bounds.push(Rect::from_points(&[*pivot, *end, neck, grip]).expand(arrow.stroke_extent()));
                }
            }
            Self::Turn { arc, rolling, .. } => {
                if let Some(arrow) = a {
                    let shaft = Self::turn_shaft(arc, grip, arrow, self.style(), &t, *rolling);
                    bounds.extend(shaft.windows(2).map(|pair| Rect::from_two_pos(pair[0], pair[1]).expand(arrow.stroke_extent())));
                }
            }
            Self::Plane { axes, style, .. } => {
                for (arrow, axis) in [a, b].into_iter().zip(axes) {
                    if let Some(arrow) = arrow {
                        let tip = arrow.points[1];
                        bounds.push(Rect::from_two_pos(Self::plane_tail(tip, *axis, *style, &t), tip).expand(arrow.stroke_extent()));
                    }
                }
            }
            Self::Surface { .. } => {}
        }
        if self.turn_clearance().is_some_and(|clearance| moving.is_none() || self.turn_overlap_opacity(grip, clearance, &t) == 0.0) {
            bounds.into_iter().flat_map(|bounds| self.outside_turn_clearance(bounds)).collect()
        } else {
            bounds
        }
    }

    fn surface_radius(style: HandleStyle, t: &Tokens) -> f32 {
        (t.space_14 + t.space_2 * 0.5) * style.scale() + visible_width(style.casing(t))
    }

    fn plane_tail(tip: Pos2, axis: Vec2, style: HandleStyle, t: &Tokens) -> Pos2 {
        tip - axis * ((t.space_24 + t.space_8) * style.scale())
    }

    fn short_span(pivot: Pos2, end: Pos2, style: HandleStyle, t: &Tokens) -> bool {
        separation(pivot, end) < (t.space_10 + t.space_3) * style.scale()
    }

    fn span_neck(pivot: Pos2, end: Pos2, grip: Pos2, style: HandleStyle, t: &Tokens) -> Option<Pos2> {
        if Self::short_span(pivot, end, style, t) { Some(grip - direction(grip - pivot)? * (t.space_10 * 0.5 * style.scale())) } else { Some(pivot) }
    }

    fn arrows(&self, grip: Pos2, state: HandleState, t: &Tokens) -> [Option<Arrow>; 4] {
        let style = self.style();
        let arrow = |tip, dir, recipe, ink| Some(style.arrow(tip, direction(dir)?, recipe, state, ink, t));
        match self {
            Self::Surface { .. } => {
                let recipe = ArrowRecipe { length: t.space_4, width: t.space_2, start_cap: false };
                [Vec2::X, Vec2::Y, -Vec2::X, -Vec2::Y].map(|dir| arrow(grip + dir * (t.space_10 * style.scale()), dir, recipe, HandleInk::Neutral))
            }
            Self::Span { pivot, end, ink, .. } => {
                let recipe = ArrowRecipe::span(Self::short_span(*pivot, *end, style, t), t);
                [arrow(grip, grip - *pivot, recipe, *ink), None, None, None]
            }
            Self::Turn { arc, tangent, ink, .. } => {
                let approach = Self::turn_approach(arc, style, t);
                let recipe = ArrowRecipe::turn(approach.is_none(), t);
                let dir = approach.map(|(_, dir)| dir).or_else(|| tangent.and_then(direction));
                [dir.and_then(|dir| arrow(grip, dir, recipe, *ink)), None, None, None]
            }
            Self::Plane { pivot, axes, inks, .. } => {
                let center = *pivot + (grip - self.grip().unwrap_or(grip));
                let reach = (t.space_24 + t.space_14 + t.space_8) * style.scale();
                let [u, v] = *axes;
                let [a, b] = [
                    arrow(center + u * reach, u, ArrowRecipe::span(false, t), inks[0]),
                    arrow(center + v * reach, v, ArrowRecipe::span(false, t), inks[1]),
                ];
                [a, b, None, None]
            }
        }
    }

    fn head_bounds(&self) -> impl Iterator<Item = Rect> {
        let t = Tokens::get();
        // Reserve the largest state so hovering does not change hit ownership.
        self.grip().into_iter().flat_map(move |grip| {
            let arrows = self.arrows(grip, HandleState::Drag, &t);
            self.details(grip, arrows, &t)
        })
    }

    fn details(&self, grip: Pos2, arrows: [Option<Arrow>; 4], t: &Tokens) -> impl Iterator<Item = Rect> + use<> {
        let body = match self {
            Self::Plane { axes, style, .. } => {
                let radius = t.space_2 * style.scale() * 0.5 + visible_width(style.casing(t));
                Some(Rect::from_points(&Self::patch(grip, *axes, *style, t)).expand(radius))
            }
            Self::Turn { style, .. } if arrows[0].is_none() => {
                let radius = t.space_4 * style.scale() + visible_width(style.casing(t));
                Some(Rect::from_center_size(grip, Vec2::splat(2.0 * radius)))
            }
            _ => None,
        };
        arrows.into_iter().flatten().map(Arrow::bounds).chain(body)
    }

    fn patch(grip: Pos2, axes: [Vec2; 2], style: HandleStyle, t: &Tokens) -> [Pos2; 4] {
        let [u, v] = axes.map(|axis| axis * (t.space_6 * style.scale()));
        [grip - u - v, grip + u - v, grip + u + v, grip - u + v]
    }

    /// Look back over a visible distance, beyond a nearly collapsed final sample.
    fn turn_approach(arc: &[Pos2], style: HandleStyle, t: &Tokens) -> Option<(usize, Vec2)> {
        let (&tip, before) = arc.split_last()?;
        let (index, point) = before.iter().enumerate().rev().find(|(_, point)| separation(tip, **point) >= style.head_length(t.space_10))?;
        Some((index, direction(tip - *point)?))
    }

    fn turn_shaft(arc: &[Pos2], grip: Pos2, arrow: Arrow, style: HandleStyle, t: &Tokens, rolling: bool) -> Vec<Pos2> {
        let Some(tip) = arc.last() else { return Vec::new() };
        let offset = grip - *tip;
        if let Some((join, along)) = Self::turn_approach(arc, style, t) {
            // Replace the final approach with the short head-aligned leg. Earlier
            // bends can foreshorten without dropping the preceding shaft.
            let first = if rolling {
                0
            } else {
                let pre = arc[..join].iter().rev().find(|&&point| separation(arc[join], point) >= t.space_3 * style.scale());
                if pre
                    .and_then(|before| direction(arc[join] - *before))
                    .is_some_and(|incoming| cad_geom::vector::dot(components(incoming), components(along)) < 0.0)
                {
                    join
                } else {
                    0
                }
            };
            arc[first..=join].iter().map(|point| *point + offset).chain(std::iter::once(grip)).collect()
        } else if rolling && arc.iter().any(|point| *point != *tip) {
            arc.iter().map(|point| *point + offset).collect()
        } else {
            let back = arrow.points[0].lerp(arrow.points[2], 0.5);
            vec![back.lerp(grip, 0.375), grip]
        }
    }
    /// Paint the projected mark using its idle, hover or capture style.
    pub fn paint(&self, p: &Painter, hover: bool, moving: Option<Pos2>) {
        let Some(start) = self.grip() else { return };
        let grip = moving.unwrap_or(start);
        if !grip.is_finite() {
            return;
        }
        let t = Tokens::get();
        let style = self.style();
        let scale = style.scale();
        let state = if moving.is_some() {
            HandleState::Drag
        } else if hover {
            HandleState::Hover
        } else {
            HandleState::Idle
        };
        let arrows = self.arrows(grip, state, &t);
        let [a, b, _, _] = arrows;
        match self {
            Self::Surface { .. } => {
                let color = style.color(HandleInk::Neutral, state, &t);
                let casing = style.casing(&t);
                let width = t.space_2 * scale;
                let radius = t.space_14 * scale;
                let border = visible_width(casing);
                let outline = if border > 0.0 { Stroke::new(width + 2.0 * border, casing.color) } else { Stroke::NONE };
                let halo = style.halo(color, state, &t);
                if halo.width > 0.0 {
                    let mut coverage = coverage::Coverage::default();
                    coverage.circle(grip, radius + width * 0.5 + border + halo.width);
                    for arrow in arrows.into_iter().flatten() {
                        arrow.add_layer(&mut coverage, &[grip, arrow.points[1]], None, border + halo.width);
                    }
                    coverage.paint(p, halo.color);
                }
                p.circle(grip, radius, t.input_fill(), outline);
                // All four casings belong behind the cross so no branch can
                // draw a dark seam through the ink at its shared centre.
                for arrow in arrows.into_iter().flatten() {
                    arrow.paint_casing(p, &[grip, arrow.points[1]], None);
                }
                p.circle_stroke(grip, radius, Stroke::new(width, color));
                for arrow in arrows.into_iter().flatten() {
                    arrow.paint_ink(p, &[grip, arrow.points[1]], None, color);
                }
            }
            Self::Span { pivot, end, axis, ink, .. } => {
                let color = style.color(*ink, state, &t);
                if hover && moving.is_none() {
                    let Some(dir) = direction(*axis) else { return };
                    let range = dir * (t.space_24 * 4.5 * scale);
                    let gap = dir * (t.space_8 * scale);
                    let guide = Stroke::new(t.space_2, color);
                    for ends in [[*pivot - range, *pivot - gap], [grip + gap, grip + range]] {
                        round_guide(p, &ends, guide, Stroke::NONE, t.space_2, t.space_4);
                    }
                }
                if let Some(arrow) = a {
                    let short = Self::short_span(*pivot, *end, style, &t);
                    let Some(neck) = Self::span_neck(*pivot, *end, grip, style, &t) else { return };
                    if short {
                        let Some(dir) = direction(grip - *pivot) else { return };
                        let guide = Stroke::new(t.space_10 * 0.13 * scale, color);
                        let back = arrow.points[0].lerp(arrow.points[2], 0.5);
                        let clearance = dir * ((arrow.width + guide.width) * 0.5 + 2.0 * visible_width(arrow.casing));
                        let from = *end + clearance;
                        let to = back - clearance;
                        if cad_geom::vector::dot(components(to - from), components(dir)) > 0.0 {
                            round_guide(p, &[from, to], guide, arrow.casing, t.space_2 * scale, t.space_3 * scale);
                        }
                    }
                    arrow.paint_fixed(p, &[neck, grip], (short && *end != *pivot).then_some([*pivot, *end]), *pivot, color, style);
                }
            }
            Self::Turn { arc, guide, rolling, ink, .. } => {
                let color = style.color(*ink, state, &t);
                let shaft = a.map(|arrow| Self::turn_shaft(arc, grip, arrow, style, &t, *rolling));
                let paint_arrow = |p: &Painter| {
                    if let Some((arrow, shaft)) = a.zip(shaft.as_deref()) {
                        arrow.paint(p, shaft, None, color);
                    } else {
                        let casing = style.casing(&t);
                        let radius = t.space_4 * scale;
                        if visible_width(casing) > 0.0 {
                            p.circle_filled(grip, radius + casing.width, casing.color);
                        }
                        p.circle_filled(grip, radius, color);
                    }
                };
                for clip in self.outside_turn_clearance(p.clip_rect()) {
                    let p = p.with_clip_rect(clip);
                    if (hover || moving.is_some()) && guide.len() >= 12 {
                        let active = moving.is_some();
                        let guide_color = if active { t.handle_neutral[0] } else { color };
                        let guide_ink = Stroke::new(t.space_10 * 0.13 * scale, guide_color.gamma_multiply(0.74));
                        // Orientation guides start at the tip. Their last quarter
                        // coincides with the same painted arc in every state.
                        let end = guide.len() * 3 / 4 - 2;
                        let gap = if active { t.space_4 * 1.25 } else { t.space_4 };
                        round_guide(&p, &guide[3..end], guide_ink, Stroke::NONE, t.space_4 * scale, gap * scale);
                    }
                    paint_arrow(&p);
                }
                if moving.is_some()
                    && let Some(clearance) = self.turn_clearance()
                {
                    // Give the captured arrow priority as it enters the mask.
                    // Fade the covered part in before the tip crosses its edge.
                    let opacity = self.turn_overlap_opacity(grip, clearance, &t);
                    if opacity > 0.0 {
                        let mut inside = p.with_clip_rect(p.clip_rect().intersect(clearance));
                        inside.multiply_opacity(opacity);
                        paint_arrow(&inside);
                    }
                }
            }
            Self::Plane { axes, inks, .. } => {
                for ((arrow, axis), ink) in [a, b].into_iter().zip(axes).zip(inks) {
                    if let Some(arrow) = arrow {
                        let tip = arrow.points[1];
                        let tail = Self::plane_tail(tip, *axis, style, &t);
                        arrow.paint(p, &[tail, tip], None, style.color(*ink, state, &t));
                    }
                }
                let corners = Self::patch(grip, *axes, style, &t);
                let casing = style.casing(&t);
                let width = t.space_2 * scale;
                let [a, b, c, d] = corners;
                let rim = [a, b, c, d, a];
                if visible_width(casing) > 0.0 {
                    round_path(p, &rim, Stroke::new(width + 2.0 * casing.width, casing.color));
                }
                p.add(Shape::convex_polygon(corners.to_vec(), t.handle_patch[state as usize], Stroke::NONE));
                round_path(p, &rim, Stroke::new(width, HandleInk::Neutral.colors(&t)[state as usize]));
            }
        }
    }
}

/// Reserve the focused field first. Add each accepted rectangle to blockers
/// before placing the next. None leaves the ordinary field in the panel.
#[derive(Default)]
pub struct Placement {
    quadrant: usize,
    side: Option<usize>,
}

impl Placement {
    pub fn place(&mut self, view: Rect, pivot: Pos2, cursor: Pos2, size: Vec2, blockers: &[Rect]) -> Option<Rect> {
        let t = Tokens::get();
        if !view.is_finite()
            || !pivot.is_finite()
            || !cursor.is_finite()
            || !view.contains(cursor)
            || !size.is_finite()
            || size.x <= 0.0
            || size.y <= 0.0
            || size.x > view.width()
            || size.y > view.height()
        {
            return None;
        }
        let pivot_area = Rect::from_center_size(pivot, Vec2::splat(t.space_10 * 2.0));
        let gap = Vec2::splat(if blockers.iter().any(|b| b.contains(cursor)) { t.space_24 + t.space_4 } else { t.space_12 });
        // Prefer a complete quadrant. If neither side has room, slide along
        // the pane edge while preserving the full gap on the other axis.
        for clamp in [false, true] {
            for offset in 0..4 {
                let q = (self.quadrant + offset) % 4;
                let sign = vec2(if q & 1 == 0 { 1.0 } else { -1.0 }, if q < 2 { -1.0 } else { 1.0 });
                let mut rect = Rect::from_center_size(cursor + sign * (size * 0.5 + gap), size);
                if clamp {
                    let min = rect.min.min(view.max - size).max(view.min);
                    rect = Rect::from_min_size(min, size);
                }
                let avoid = Rect::from_center_size(cursor, gap * 2.0);
                if view.contains_rect(rect)
                    && (!clamp || !rect.intersect(avoid).is_positive())
                    && !pivot_area.intersects(rect)
                    && !blockers.iter().any(|b| b.expand(t.space_2).intersects(rect))
                {
                    self.quadrant = q;
                    return Some(rect);
                }
            }
        }
        None
    }
}

/// Short-lived text buffer. The host routes its ordinary finish/cancel actions
/// here. A new module epoch or different field must open a new buffer.
pub struct Editor {
    instance: InstanceEpoch,
    field: NodeId,
    original: ValueNode,
    focus_on_open: bool,
    pub text: String,
}

impl Editor {
    pub fn field(&self) -> &NodeId {
        &self.field
    }

    pub fn open(instance: &InstanceEpoch, field: &Node) -> Option<Self> {
        let NodeKind::Value(v) = &field.kind else { return None };
        if !editable(v) {
            return None;
        }
        Some(Self { instance: instance.clone(), field: field.id.clone(), original: v.clone(), focus_on_open: true, text: values::display(&v.value) })
    }

    pub fn show(&mut self, ui: &mut Ui) -> Response {
        let id = widget_id(&self.instance, &self.field).with(("viewport", ui.scope_id()));
        if std::mem::take(&mut self.focus_on_open) {
            ui.memory_mut(|m| m.request_focus(id));
            crate::select_all_text(ui.ctx(), id, &self.text);
        }
        let response = crate::canvas_value_field(ui, id, &mut self.text, false, "");
        if let Some(label) = &self.original.label {
            semantics(&response, egui::accesskit::Role::TextInput, &resolve(label));
        }
        response
    }

    /// The original must still describe the draft the user opened.
    pub fn matches(&self, instance: &InstanceEpoch, field: &Node) -> bool {
        self.instance == *instance
            && self.field == field.id
            && matches!(&field.kind, NodeKind::Value(v) if editable(v) && v.revision == self.original.revision && v.ty == self.original.ty)
    }

    pub fn intent(&self, ctx: &egui::Context, phase: Phase) -> Option<Intent> {
        let value = if phase == Phase::Cancel { self.original.value.clone() } else { values::parse(ctx, &self.original, &self.text)? };
        Some(Intent { instance: self.instance.clone(), node: self.field.clone(), act: Act::SetAt { revision: self.original.revision, value }, phase })
    }
}

impl Placement {
    /// Paint a passive value hint. Text and units come from the host's normal
    /// value formatter. Reserve its occupied rectangle for subsequent labels.
    pub fn hint(&mut self, p: &Painter, pivot: Pos2, cursor: Pos2, text: String, occupied: &mut Vec<Rect>) -> Option<Rect> {
        let t = Tokens::get();
        let label = p.layout_no_wrap(text, egui::FontId::proportional(t.font_body), t.text);
        let pad = vec2(t.space_6, t.space_3);
        let rect = self.place(p.clip_rect(), pivot, cursor, label.size() + pad * 2.0, occupied)?;
        leader(p, rect, cursor, occupied);
        p.rect_filled(rect, t.radius_sm, t.input_fill());
        p.galley(rect.min + pad, label, t.text);
        occupied.push(rect);
        Some(rect)
    }
}

fn editable(v: &ValueNode) -> bool {
    matches!(v.availability, solidcraft_ui_intent::Availability::Enabled)
        && matches!((&v.ty, &v.value), (ValueType::Length, ValueData::Length(x)) | (ValueType::Angle, ValueData::Angle(x)) if x.is_finite())
}

fn leader(p: &Painter, rect: Rect, cursor: Pos2, occupied: &[Rect]) {
    let t = Tokens::get();
    let end = rect.clamp(cursor);
    let Some(dir) = direction(end - cursor) else { return };
    let start = cursor + dir * t.space_6;
    if !occupied.iter().any(|b| b.intersects(Rect::from_two_pos(start, end))) {
        p.line_segment([start, end], Stroke::new(t.space_2 * 0.5, t.text_dim));
    }
}

/// One value or dimension in the host's semantic order. The anchor is
/// normally its grip, or the cursor during a captured edit.
pub struct Label<'a> {
    pub field: &'a Node,
    pub pivot: Pos2,
    pub anchor: Pos2,
    pub text: &'a str,
}

#[derive(Default)]
pub struct OverlayResponse {
    pub editor: Option<Response>,
    pub values: Vec<(NodeId, Response)>,
    /// Leave these values available through the canonical panel. No
    /// invisible interaction rectangles are allocated for them.
    pub panel: Vec<NodeId>,
}

/// Keep one per viewport and instance. Pass a Ui clipped to that pane.
/// The host retains input arbitration and finish/cancel routing.
#[derive(Default)]
pub struct Overlay {
    inline: Option<egui::Id>,
    placements: BTreeMap<NodeId, Placement>,
}

impl Overlay {
    /// Inline labels reserve only their compact footprint. The
    /// primary length field keeps the host's keyboard identity.
    pub fn inline(primary: egui::Id) -> Self {
        Self { inline: Some(primary), ..Self::default() }
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        instance: &InstanceEpoch,
        active: Option<(Pos2, PointerPrecision)>,
        labels: &[Label<'_>],
        editor: Option<&mut Editor>,
    ) -> OverlayResponse {
        let bounds = active
            .filter(|(grip, _)| grip.is_finite())
            .map(|(grip, precision)| Rect::from_center_size(grip, Vec2::splat(hit_radius(precision) * 2.0)));
        self.show_with_grip_bounds(ui, instance, bounds, labels, editor)
    }

    /// Use the captured mark's bounds when its style changes the grip footprint.
    pub fn show_with_grip_bounds(
        &mut self,
        ui: &mut Ui,
        instance: &InstanceEpoch,
        active: Option<Rect>,
        labels: &[Label<'_>],
        editor: Option<&mut Editor>,
    ) -> OverlayResponse {
        let mut layout = LabelLayout::new(ui.clip_rect(), Tokens::get().space_2);
        self.show_with_bounds_and_layout(ui, instance, active, labels, editor, &mut layout)
    }

    /// Place the captured grip and exact editor before passive dimensions.
    /// Use the same pane's layout for subsequent annotation batches.
    pub fn show_with_layout(
        &mut self,
        ui: &mut Ui,
        instance: &InstanceEpoch,
        active: Option<(Pos2, PointerPrecision)>,
        labels: &[Label<'_>],
        editor: Option<&mut Editor>,
        layout: &mut LabelLayout,
    ) -> OverlayResponse {
        let bounds = active.map(|(grip, precision)| Rect::from_center_size(grip, Vec2::splat(hit_radius(precision) * 2.0)));
        self.show_with_bounds_and_layout(ui, instance, bounds, labels, editor, layout)
    }

    fn show_with_bounds_and_layout(
        &mut self,
        ui: &mut Ui,
        instance: &InstanceEpoch,
        active: Option<Rect>,
        labels: &[Label<'_>],
        editor: Option<&mut Editor>,
        layout: &mut LabelLayout,
    ) -> OverlayResponse {
        if let Some(bounds) = active {
            layout.reserve(bounds);
        }
        let occupied = &mut layout.occupied;
        let mut result = OverlayResponse::default();
        let mut previous = std::mem::take(&mut self.placements);
        let mut editor = editor;
        if self.inline.is_none()
            && let Some(edit) = editor.take()
        {
            let mut placement = previous.remove(&edit.field).unwrap_or_default();
            if let Some(label) = labels.iter().find(|label| edit.matches(instance, label.field)) {
                result.editor = edit.show_at(ui, label, &mut placement, occupied);
            }
            self.placements.insert(edit.field.clone(), placement);
            if result.editor.is_none() {
                result.panel.push(edit.field.clone());
            }
        }
        let t = Tokens::get();
        let pad = vec2(t.space_6, t.space_3);
        let mut rows = Vec::new();
        for label in labels {
            let field = label.field;
            let std::collections::btree_map::Entry::Vacant(slot) = self.placements.entry(field.id.clone()) else { continue };
            let placement = slot.insert(previous.remove(&field.id).unwrap_or_default());
            let text = ui.painter().layout_no_wrap(label.text.into(), egui::FontId::proportional(t.font_body), t.text);
            let inline = self.inline.and_then(|id| reading::Reading::new(ui, instance, label, id));
            let size = inline.as_ref().map_or_else(|| text.size() + pad * 2.0, |reading| reading.compact_size);
            let options = layout::readings(ui.clip_rect(), label, size, occupied, placement.side);
            rows.push((label, text, options, inline, None));
        }
        // Give constrained readings first choice. Keep the semantic order for
        // interaction and accessibility, independent of the order of placement.
        let mut order: Vec<_> = (0..rows.len()).collect();
        order.sort_by_key(|&i| rows[i].2.len());
        let fixed = occupied.len();
        for i in order {
            let (label, _, options, _, placed) = &mut rows[i];
            if let Some(&(rect, side)) = options.iter().find(|(rect, _)| !occupied[fixed..].iter().any(|b| b.expand(t.space_2).intersects(*rect))) {
                if let Some(placement) = self.placements.get_mut(&label.field.id) {
                    placement.side = Some(side);
                }
                occupied.push(rect);
                *placed = Some(rect);
            }
        }
        // The layout reserves only compact values. Paint transient captions
        // over their neighbours and give the focused input the last word.
        if self.inline.is_some() {
            rows.sort_by_key(|(label, _, _, reading, _)| {
                (editor.as_ref().is_some_and(|e| e.matches(instance, label.field)), reading.as_ref().is_some_and(|r| r.last_reveal > 0.))
            });
        }
        for (label, text, _, inline, rect) in rows {
            let field = label.field;
            let Some(rect) = rect else {
                result.panel.push(field.id.clone());
                continue;
            };
            if let Some(reading) = inline {
                let edit = editor.as_deref_mut().filter(|e| e.matches(instance, field));
                let editing = edit.is_some();
                let response = reading.show(ui, rect, edit, &layout.panels);
                if editing {
                    result.editor = Some(response);
                } else {
                    result.values.push((field.id.clone(), response));
                }
                continue;
            }
            let painter = ui.painter();
            leader(painter, rect, label.anchor, &occupied[..fixed]);
            painter.rect_filled(rect, t.radius_sm, t.input_fill());
            painter.galley(rect.min + pad, text, t.text);
            if let NodeKind::Value(v) = &field.kind
                && editable(v)
            {
                let id = widget_id(instance, &field.id).with(("viewport-value", ui.scope_id()));
                let response = ui.interact(rect, id, egui::Sense::click());
                let name = v.label.as_ref().map_or_else(|| label.text.to_owned(), |title| format!("{} {}", resolve(title), label.text));
                semantics(&response, egui::accesskit::Role::Button, &name);
                result.values.push((field.id.clone(), response));
            }
        }
        if self.inline.is_some() {
            result.values.sort_by_key(|(id, _)| labels.iter().position(|label| label.field.id == *id));
        }
        result
    }
}

impl Editor {
    fn show_at(&mut self, ui: &mut Ui, label: &Label<'_>, placement: &mut Placement, occupied: &mut Vec<Rect>) -> Option<Response> {
        let t = Tokens::get();
        // Reserve the footprint of canvas_value_field, including the text
        // margins and its cap on growth for long expressions.
        let width = crate::fields::canvas_value_width(ui, &self.text);
        let height = (ui.text_style_height(&egui::TextStyle::Body) + t.space_12).max(ui.spacing().interact_size.y);
        let size = vec2(width, height);
        let rect = placement
            .place(ui.clip_rect(), label.pivot, label.anchor, size, occupied)
            .or_else(|| layout::readings(ui.clip_rect(), label, size, occupied, placement.side).first().map(|(rect, _)| *rect))?;
        leader(ui.painter(), rect, label.anchor, occupied);
        let mut child =
            ui.new_child(egui::UiBuilder::new().id_salt(&self.field).max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
        child.set_clip_rect(rect);
        occupied.push(rect);
        Some(self.show(&mut child))
    }
}
