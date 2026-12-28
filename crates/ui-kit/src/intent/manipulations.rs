//! Screen-only controls for the spatial presentation of existing Value nodes.
//! Hosts own input routing, capture and the outer viewport surface.
use super::{present::semantics, text::resolve, values, widget_id};
use egui::{Color32, Painter, Pos2, Rect, Response, Shape, Stroke, Ui, Vec2, vec2};
use solidcraft_theme::Tokens;
use solidcraft_ui_intent::{Act, InstanceEpoch, Intent, Node, NodeId, NodeKind, Phase, PointerPrecision, ValueData, ValueNode, ValueType};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub enum Mark {
    Span { pivot: Pos2, end: Pos2, axis: Vec2, ink: SpanInk, style: SpanStyle },
    Turn { pivot: Pos2, arc: Vec<Pos2>, color: Color32 },
    Plane { pivot: Pos2, axes: [Vec2; 2], colors: [Color32; 2] },
}

#[derive(Clone, Copy, Debug)]
pub enum SpanInk {
    Neutral,
    WorldX,
    WorldY,
    WorldZ,
}

impl SpanInk {
    fn colors(self, t: &Tokens) -> [Color32; 3] {
        match self {
            Self::Neutral => t.span_neutral,
            Self::WorldX => t.span_axes[0],
            Self::WorldY => t.span_axes[1],
            Self::WorldZ => t.span_axes[2],
        }
    }
}

#[derive(Clone, Copy)]
enum SpanState {
    Idle,
    Hover,
    Drag,
}

#[derive(Clone, Copy, Debug)]
pub enum SpanHead {
    Chevron,
    Triangle,
}

/// View-local styling. A mark copies it when a gesture begins.
#[derive(Clone, Copy, Debug)]
pub struct SpanStyle {
    pub scale: f32,
    pub head: SpanHead,
    pub border_width: f32,
    pub border_opacity: f32,
    pub border_color: Color32,
    /// Optional ink for idle, hover and drag.
    pub arrow_colors: Option<[Color32; 3]>,
}

impl SpanStyle {
    pub fn themed(t: &Tokens) -> Self {
        Self {
            scale: 1.0,
            head: SpanHead::Chevron,
            border_width: t.space_10 * 0.145,
            border_opacity: 1.0,
            border_color: t.span_outline,
            arrow_colors: None,
        }
    }

    fn scale(self) -> f32 {
        if self.scale.is_finite() && self.scale > 0.0 { self.scale } else { 1.0 }
    }

    fn border_width(self) -> f32 {
        if self.border_width.is_finite() { self.border_width.max(0.0) } else { 0.0 }
    }

    fn head_length(self, t: &Tokens, short: bool, state: SpanState) -> f32 {
        let length = if short { t.space_8 } else { t.space_10 };
        length * self.scale() * (1.0 + state as f32 * 0.06)
    }

    fn min_reach(self, t: &Tokens) -> f32 {
        t.space_24 * self.scale().max(1.0)
    }
}

fn span_arrow(p: &Painter, [pivot, end, tip]: [Pos2; 3], ink: SpanInk, style: SpanStyle, state: SpanState) {
    let t = Tokens::get();
    let Some(dir) = direction(tip - pivot) else { return };
    let scale = style.scale();
    let short = separation(pivot, end) < (t.space_10 + t.space_3) * scale;
    let head = style.head_length(&t, short, state).min(separation(pivot, tip));
    let back = tip - dir * head;
    let wing = dir.rot90() * (head * 0.56);
    let points = [back + wing, tip, back - wing];
    let color = style.arrow_colors.unwrap_or_else(|| ink.colors(&t))[state as usize];
    let width = t.space_10 * [0.23, 0.295, 0.345][state as usize] * scale;
    let opacity = if style.border_opacity.is_finite() { style.border_opacity.clamp(0.0, 1.0) } else { 1.0 };
    let border = style.border_width() * scale;
    let neck = if short { tip - dir * (t.space_10 * 0.5 * scale) } else { pivot };
    if short {
        // The extra reach is a guide. Keep the measured stroke at its true length.
        let guide = Stroke::new(t.space_10 * 0.13 * scale, color);
        p.extend(crate::dashed_line(&[end, neck], p.clip_rect(), guide, t.space_2 * scale, t.space_3 * scale));
    }
    let draw = |color, casing: f32| {
        // Paint the entire casing before the ink so the join has no seam.
        let stroke = Stroke::new(width + 2.0 * casing, color);
        if short && end != pivot {
            p.line_segment([pivot, end], stroke);
        }
        p.line_segment([neck, tip], stroke);
        match style.head {
            SpanHead::Chevron => p.add(Shape::line(points.to_vec(), Stroke::new(width + 2.0 * casing, color))),
            SpanHead::Triangle => p.add(Shape::convex_polygon(points.to_vec(), color, Stroke::new(2.0 * casing, color))),
        };
    };
    if border > 0.0 && opacity > 0.0 {
        draw(style.border_color.gamma_multiply(opacity), border);
    }
    draw(color, 0.0);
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

fn arrow(p: &Painter, from: Pos2, to: Pos2, color: Color32) {
    let t = Tokens::get();
    if from == to {
        p.circle_filled(to, t.space_4, color);
        return;
    }
    let Some(dir) = direction(to - from) else { return };
    let base = to - dir * t.space_10;
    let side = dir.rot90() * t.space_4;
    if separation(from, to) > t.space_10 {
        p.line_segment([from, base], Stroke::new(t.space_2, color));
    }
    p.add(Shape::convex_polygon(vec![to, base + side, base - side], color, Stroke::NONE));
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
            Self::Span { pivot, .. } | Self::Turn { pivot, .. } | Self::Plane { pivot, .. } => *pivot,
        }
    }

    /// Keep a short or zero span discoverable without changing its measured length.
    pub fn grip(&self) -> Option<Pos2> {
        let t = Tokens::get();
        let grip = match self {
            Self::Span { pivot, end, axis, style, .. } => *pivot + direction(*axis)? * separation(*pivot, *end).max(style.min_reach(&t)),
            Self::Turn { arc, .. } => *arc.last()?,
            Self::Plane { pivot, axes: [u, v], .. } => *pivot + (*u + *v) * t.space_14,
        };
        grip.is_finite().then_some(grip)
    }

    pub fn hit(&self, point: Pos2, precision: PointerPrecision) -> bool {
        self.grip().is_some_and(|p| separation(p, point) <= self.grip_radius(precision))
    }

    /// The same footprint can reserve room for values and exact-entry boxes.
    pub fn grip_radius(&self, precision: PointerPrecision) -> f32 {
        let radius = hit_radius(precision);
        match self {
            Self::Span { style, .. } => {
                let default = SpanStyle::themed(&Tokens::get());
                radius.max((radius + (style.border_width() - default.border_width).max(0.0)) * style.scale())
            }
            _ => radius,
        }
    }

    pub fn grip_bounds(&self, precision: PointerPrecision) -> Option<Rect> {
        Some(Rect::from_center_size(self.grip()?, Vec2::splat(self.grip_radius(precision) * 2.0)))
    }

    /// The captured mark stays in its original frame. Only the grip tracks travel.
    pub fn paint(&self, p: &Painter, hover: bool, moving: Option<Pos2>) {
        let Some(start) = self.grip() else { return };
        let grip = moving.unwrap_or(start);
        if !grip.is_finite() {
            return;
        }
        let t = Tokens::get();
        let highlight = |c| if hover || moving.is_some() { t.accent } else { c };
        let travel = Stroke::new(t.space_2, t.accent);
        if moving.is_some() {
            p.line_segment([start, grip], travel);
        }
        match self {
            Self::Span { pivot, end, axis, ink, style } => {
                if hover && moving.is_none() {
                    let Some(dir) = direction(*axis) else { return };
                    let range = dir * p.clip_rect().size().length();
                    p.extend(crate::dashed_line(&[*pivot - range, *pivot + range], p.clip_rect(), travel, t.space_2, t.space_4));
                }
                let state = if moving.is_some() {
                    SpanState::Drag
                } else if hover {
                    SpanState::Hover
                } else {
                    SpanState::Idle
                };
                span_arrow(p, [*pivot, *end, grip], *ink, *style, state);
            }
            Self::Turn { arc, color, .. } => {
                let color = highlight(*color);
                if let Some(i) = arc.iter().rposition(|p| separation(*p, start) >= t.space_10) {
                    if i > 0 {
                        p.add(Shape::line(arc[..=i].to_vec(), Stroke::new(t.space_2, color)));
                    }
                    arrow(p, arc[i], start, color);
                } else {
                    p.circle_filled(start, t.space_6, color);
                }
                if moving.is_some() {
                    p.circle_filled(grip, t.space_6, color);
                }
            }
            Self::Plane { axes, colors, .. } => {
                let [u, v] = axes.map(|a| a * t.space_6);
                let center = self.pivot() + (grip - start);
                for (dir, color) in axes.iter().zip(colors) {
                    arrow(p, center, center + *dir * (t.space_24 + t.space_12), highlight(*color));
                }
                p.add(Shape::convex_polygon(vec![grip - u - v, grip + u - v, grip + u + v, grip - u + v], highlight(t.manipulator), Stroke::NONE));
            }
        }
    }
}

/// Reserve the focused field first. Add each accepted rectangle to blockers
/// before placing the next. None leaves the ordinary field in the panel.
#[derive(Default)]
pub struct Placement {
    quadrant: usize,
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
        Some(Intent { instance: self.instance.clone(), node: self.field.clone(), act: Act::Set(value), phase })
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
    placements: BTreeMap<NodeId, Placement>,
}

impl Overlay {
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
        let mut occupied: Vec<_> = active.filter(|bounds| bounds.is_finite() && bounds.is_positive()).into_iter().collect();
        let mut result = OverlayResponse::default();
        let mut previous = std::mem::take(&mut self.placements);
        if let Some(edit) = editor {
            let mut placement = previous.remove(&edit.field).unwrap_or_default();
            if let Some(label) = labels.iter().find(|label| edit.matches(instance, label.field)) {
                result.editor = edit.show_at(ui, label, &mut placement, &mut occupied);
            }
            self.placements.insert(edit.field.clone(), placement);
            if result.editor.is_none() {
                result.panel.push(edit.field.clone());
            }
        }
        for label in labels {
            let field = label.field;
            let std::collections::btree_map::Entry::Vacant(slot) = self.placements.entry(field.id.clone()) else { continue };
            let placement = slot.insert(previous.remove(&field.id).unwrap_or_default());
            let Some(rect) = placement.hint(ui.painter(), label.pivot, label.anchor, label.text.into(), &mut occupied) else {
                result.panel.push(field.id.clone());
                continue;
            };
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
        let rect = placement.place(ui.clip_rect(), label.pivot, label.anchor, vec2(width, height), occupied)?;
        leader(ui.painter(), rect, label.anchor, occupied);
        let mut child =
            ui.new_child(egui::UiBuilder::new().id_salt(&self.field).max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center)));
        child.set_clip_rect(rect);
        occupied.push(rect);
        Some(self.show(&mut child))
    }
}
