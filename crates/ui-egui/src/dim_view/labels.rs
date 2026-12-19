//! Model annotations and feature values compete for one set of screen
//! rectangles. Geometry stays in the source plane until projection.
use super::{MODEL_LINE_PX, MODEL_VALUE_BACK, MODEL_VALUE_PAD, ModelDim, SolveApp};
use cad_geom::dimension::{ArcWitness, projected_baseline};
use cad_values::Vec2;
use egui::{Color32, Galley, Id, Painter, Pos2, Rect, Shape, Stroke, vec2};

use solidcraft_engine::sketch::{DimFrame, DimLayout, dim_layout_reaching, encode_text};
use solidcraft_theme::Tokens;
use solidcraft_ui_kit::manipulations::{LabelBox, LabelLayout, Priority};
use std::sync::Arc;

/// The view processes presses before the overlays paint. Only a button
/// from this pane and this or the immediately preceding frame can own it.
fn badge_id(ui: &egui::Ui, view: Rect, sketch: bool) -> Id {
    ui.make_persistent_id(("dimension_badge", view.min.x.to_bits(), view.min.y.to_bits(), sketch))
}

pub(crate) fn remember_badge(ui: &egui::Ui, view: Rect, sketch: bool, rect: Option<Rect>) {
    let key = badge_id(ui, view, sketch);
    let frame = ui.ctx().cumulative_frame_nr();
    ui.ctx().data_mut(|d| {
        if let Some(rect) = rect {
            d.insert_temp(key, (frame, rect));
        } else {
            d.remove::<(u64, Rect)>(key);
        }
    });
}

pub(crate) fn over_badge(ui: &egui::Ui, view: Rect, p: Pos2) -> bool {
    let frame = ui.ctx().cumulative_frame_nr();
    [false, true].into_iter().any(|sketch| {
        let key = badge_id(ui, view, sketch);
        ui.ctx().data(|d| d.get_temp::<(u64, Rect)>(key)).is_some_and(|(f, r)| f.saturating_add(1) >= frame && r.contains(p))
    })
}

/// Adjust leaders only. The caller has already formatted the true
/// dimension from its constraint, independent of placement and camera.
pub(crate) fn witnesses(frame: DimFrame, lay: &mut DimLayout, px: f64, half: Vec2, reach: [Option<(Vec2, Vec2)>; 2]) -> Option<[Vec2; 2]> {
    match frame {
        DimFrame::Radial { center, radius, arc, diameter } => {
            let (start, sweep) = arc.unwrap_or((0.0, std::f64::consts::TAU));
            let leader = ArcWitness { centre: center, radius, start, sweep }.radial(lay.text)?;
            // The leader follows the label. The tip remains on the
            // available rim and points toward the centre, even for a bore.
            if diameter && arc.is_none() {
                // A full bore has two real rim witnesses. Preserve the
                // diameter stroke and its gap, with both arrows pointing in.
                for (_, direction) in &mut lay.arrows {
                    *direction = -*direction;
                }
            } else {
                lay.lines = vec![vec![leader.contact, leader.label]];
                lay.arrows = vec![(leader.contact, -leader.tangent)];
                lay.extensions = 0;
            }
            lay.text_dir = leader.tangent;
        }
        DimFrame::Angular { vertex, d0, sweep } => {
            let leader = ArcWitness::angular_label(vertex, d0, sweep, lay.text, px)?;
            if leader.extension || leader.contact != lay.text {
                *lay = dim_layout_reaching(&frame, Some(encode_text(&frame, leader.contact)), px, half, reach);
                if leader.extension {
                    lay.lines.truncate(lay.extensions + 1);
                }
            }
            lay.text = leader.label;
            lay.text_dir = leader.tangent;
            return leader.extension.then_some([leader.contact, leader.label]);
        }
        DimFrame::Linear { dir, .. } | DimFrame::HalfAxis { dir, .. } => lay.text_dir = dir,
        DimFrame::ArcLength { center, .. } => lay.text_dir = cad_geom::dimension::arc_baseline(center, lay.text).unwrap_or(Vec2::X),
    }
    None
}

/// Form projected linear witnesses in screen points. This alternate
/// frame is for stroke placement only. The measured constraint and text
/// were evaluated before projection.
pub(crate) fn screen_linear(
    frame: DimFrame,
    text: Vec2,
    px: f64,
    size: egui::Vec2,
    offset: egui::Vec2,
    to: impl Fn(Vec2) -> Option<Pos2>,
) -> Option<DimLayout> {
    let DimFrame::Linear { p0, p1, dir } = frame else { return None };
    let screen = |p: Pos2| Vec2::new(f64::from(p.x), f64::from(p.y));
    let label = screen(to(text)? + offset);
    let run = to(p0 + dir * (20.0 * px))? - to(p0)?;
    let [x, y] = cad_geom::dimension::screen_unit([f64::from(run.x), f64::from(run.y)])?;
    let direction = Vec2::new(x, y);
    let projected = DimFrame::Linear { p0: screen(to(p0)?), p1: screen(to(p1)?), dir: direction };
    let half = Vec2::new(f64::from(size.x) * 0.5, f64::from(size.y) * 0.5);
    Some(dim_layout_reaching(&projected, Some(encode_text(&projected, label)), 1.0, half, [None; 2]))
}

pub(crate) fn screen_point(p: Vec2) -> Option<Pos2> {
    let pos = egui::pos2(p.x as f32, p.y as f32);
    pos.is_finite().then_some(pos)
}

pub(crate) fn angle(lay: &DimLayout, px: f64, direction: Option<Vec2>, to: impl Fn(Vec2) -> Option<Pos2>) -> f32 {
    let Some(direction) = direction else { return 0. };
    projected_baseline(lay.text, direction, px * 20.0, |p| to(p).map(|p| [f64::from(p.x), f64::from(p.y)])).unwrap_or_default() as f32
}

pub(crate) fn dots(painter: &Painter, pts: &[Pos2], stroke: Stroke) {
    painter.extend(crate::ui_kit::dashed_line(pts, painter.clip_rect(), stroke, 1.0, 3.0));
}

pub(crate) enum Owner {
    Model(ModelDim),
    Feature(usize, String),
}

pub(crate) struct Label {
    pub owner: Owner,
    pub galley: Arc<Galley>,
    pub angle: f32,
    pub colour: Color32,
    pub fade: f32,
    pub basic: bool,
    pub leader: Option<Pos2>,
}

fn corners(at: Pos2, size: egui::Vec2, angle: f32) -> [Pos2; 4] {
    let h = size * 0.5;
    let turn = egui::emath::Rot2::from_angle(angle);
    [vec2(-h.x, -h.y), vec2(h.x, -h.y), vec2(h.x, h.y), vec2(-h.x, h.y)].map(|v| at + turn * v)
}

pub(crate) fn bounds(at: Pos2, size: egui::Vec2, angle: f32) -> Rect {
    Rect::from_points(&corners(at, size, angle))
}

pub(crate) fn paint(painter: &Painter, at: Pos2, angle: f32, galley: Arc<Galley>, col: Color32, alpha: f32, basic: bool) {
    let size = super::model_value_size(&galley);
    let tk = Tokens::get();
    let back = tk.viewport_top.gamma_multiply(alpha);
    let edge = if basic { Stroke::new(1.0, col) } else { Stroke::NONE };
    if angle == 0.0 {
        let r = Rect::from_center_size(at, size);
        painter.rect_filled(r, tk.radius_sm / 2, back);
        if basic {
            painter.rect_stroke(r, 0, edge, egui::StrokeKind::Inside);
        }
        painter.galley(r.min + MODEL_VALUE_PAD, galley, col);
    } else {
        let turn = egui::emath::Rot2::from_angle(angle);
        painter.add(Shape::convex_polygon(corners(at, size, angle).to_vec(), back, edge));
        let mut text = egui::epaint::TextShape::new(at + turn * (MODEL_VALUE_PAD - size * 0.5), galley, col);
        text.angle = angle;
        painter.add(text);
    }
}

/// A label displaced by layout starts a drag at its visible centre.
pub(super) fn arrange_model(m: &mut ModelDim, proj: &crate::viewport::Proj, r: Rect, displaced: bool) {
    if displaced
        && let Some((plane, origin)) = m.on_plane.as_deref_mut()
        && let Some(point) = super::on_plane(proj, plane, r.center()).filter(|p| p.is_finite())
    {
        *origin = point;
    }
    m.text = r;
}

pub(crate) struct Batch {
    layout: LabelLayout,
    boxes: Vec<LabelBox>,
    labels: Vec<Label>,
}

impl Batch {
    pub(crate) fn new(view: Rect) -> Self {
        Self { layout: LabelLayout::new(view, Tokens::get().space_2), boxes: Vec::new(), labels: Vec::new() }
    }

    pub(crate) fn reserve(&mut self, r: Rect) {
        self.layout.reserve(r);
    }

    pub(crate) fn add(&mut self, id: Id, at: Pos2, priority: Priority, label: Label) {
        let r = bounds(at, super::model_value_size(&label.galley), label.angle);
        self.boxes.push(LabelBox::new(id, r, priority));
        self.labels.push(label);
    }

    /// The callback updates exactly the feature hit boxes used on the
    /// next frame. Rows that cannot fit remain accessible from the list.
    pub(crate) fn finish(
        mut self,
        app: &mut SolveApp,
        ui: &egui::Ui,
        painter: &Painter,
        proj: &crate::viewport::Proj,
        mut feature: impl FnMut(usize, Rect, bool),
    ) {
        let original: Vec<_> = self.boxes.iter().map(|b| b.rect.center()).collect();
        let hidden = self.layout.arrange(&mut self.boxes);
        let mut overflow = vec![false; self.labels.len()];
        let rows: Vec<_> = hidden
            .iter()
            .map(|&i| {
                overflow[i] = true;
                let label = &self.labels[i];
                let name = match &label.owner {
                    Owner::Feature(_, name) => name.as_str(),
                    Owner::Model(model) => model.param.as_deref().or(model.driven.as_deref()).unwrap_or(&model.id),
                };
                (self.boxes[i].id, format!("{} · {}", name, label.galley.text()))
            })
            .collect();
        remember_badge(ui, painter.clip_rect(), false, self.layout.overflow_rect());
        let clicked = self.layout.overflow_ui(ui, &rows);
        let mut drawn = Vec::new();
        for (i, (b, label)) in self.boxes.into_iter().zip(self.labels).enumerate() {
            let open = clicked == Some(b.id);
            let r = b.rect;
            if !overflow[i] {
                let from = label.leader.unwrap_or(original[i]);
                if !r.contains(from) {
                    painter.line_segment([from, r.clamp(from)], Stroke::new(MODEL_LINE_PX, label.colour));
                }
                paint(painter, r.center(), label.angle, label.galley, label.colour, MODEL_VALUE_BACK * label.fade, label.basic);
            }
            match label.owner {
                Owner::Feature(index, _) => feature(index, if overflow[i] { Rect::NOTHING } else { r }, open),
                Owner::Model(mut m) => {
                    arrange_model(&mut m, proj, r, !overflow[i] && r.center() != original[i]);
                    if open {
                        super::open_model(app, m.clone());
                    }
                    if !overflow[i] {
                        drawn.push(m);
                    }
                }
            }
        }
        super::set_model_drawn(drawn);
    }
}
