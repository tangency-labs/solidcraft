//! Analytical shaft and hub section from the command preview, including its millimetre scale.
use egui::{Color32, Pos2, Rect, Sense, Shape, Stroke, pos2, vec2};
use solidcraft_engine::cmd::{SplineCircle, SplinePart, SplinePreview};
use solidcraft_math::det::DetMath;
use solidcraft_theme::Tokens;
use solidcraft_ui_text::tr_by_id;
use std::f64::consts::FRAC_PI_2;

/// The host owns the diagram aspect ratio, clipping and position.
pub(crate) fn show(ui: &mut egui::Ui, target: &str, preview: Option<&SplinePreview>, view: View, look: &Look<'_>) {
    let width = ui.available_width().max(1.0);
    let (rect, _) = ui.allocate_exact_size(vec2(width, (width * 0.75).round()), Sense::hover());
    crate::scenario::publish_rect(target, rect);
    match preview {
        Some(preview) => paint(ui.painter(), rect, preview, view, look),
        None => frame(ui.painter(), rect),
    }
}
/// What the drawing shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum View {
    /// The whole spline about its axis, +X to the right.
    Whole,
    /// Two or three ordinary teeth close up, the middle one pointing up.
    Teeth,
    /// The master spline close up, pointing up.
    Master,
}

impl View {
    pub(crate) fn from_index(i: usize) -> View {
        match i {
            1 => View::Teeth,
            2 => View::Master,
            _ => View::Whole,
        }
    }
}

/// How the drawing is painted: dimmed (the values make no spline; this is the last that did) and
/// the design's length unit with its size in mm, for the scale bar.
pub struct Look<'a> {
    pub dim: bool,
    pub unit: (&'a str, f64),
}

/// The empty frame of the drawing.
fn frame(p: &egui::Painter, rect: Rect) {
    let t = Tokens::get();
    p.rect_filled(rect, t.control_radius, t.control_fill);
    p.rect_stroke(rect, t.control_radius, Stroke::new(1.0, t.control_border), egui::StrokeKind::Inside);
}

/// Where the drawing's millimetres go on the screen: the point at the middle of the rectangle, the
/// direction that points up (radians from +X) and the pixels per millimetre.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    centre: [f64; 2],
    up: f64,
    scale: f64,
    middle: Pos2,
}

impl Place {
    fn at(&self, p: [f64; 2]) -> Pos2 {
        let (dx, dy) = (p[0] - self.centre[0], p[1] - self.centre[1]);
        let (s, c) = (FRAC_PI_2 - self.up).det_sin_cos();
        let (x, y) = (dx * c - dy * s, dx * s + dy * c);
        pos2(self.middle.x + (x * self.scale) as f32, self.middle.y - (y * self.scale) as f32)
    }
}

fn polar(r: f64, a: f64) -> [f64; 2] {
    [r * a.det_cos(), r * a.det_sin()]
}

/// The radius of a circle of the preview.
fn radius(p: &SplinePreview, which: SplineCircle) -> Option<f64> {
    p.circles.iter().find(|(c, _)| *c == which).map(|(_, r)| *r)
}

/// Where the view puts the spline.
pub(crate) fn place(rect: Rect, p: &SplinePreview, view: View) -> Place {
    let (w, h) = (f64::from(rect.width()).max(1.0), f64::from(rect.height()).max(1.0));
    let middle = rect.center();
    let outer = p.circles.iter().map(|(_, r)| *r).fold(0.0_f64, f64::max).max(1e-6);
    let close = |at: f64, pitches: f64| {
        let low = radius(p, SplineCircle::ShaftMinor).unwrap_or(0.0);
        let high = radius(p, SplineCircle::HubMajor).or_else(|| radius(p, SplineCircle::ShaftMajor)).unwrap_or(outer);
        let depth = (high - low).max(outer * 1e-3);
        let mid = (low + high) / 2.0;
        let across = (pitches * mid * p.pitch).max(depth * 1.2);
        let tall = depth * 2.0;
        let scale = (w / across).min(h / tall);
        Place { centre: polar(mid, at), up: at, scale, middle }
    };
    match (view, &p.master) {
        (View::Teeth, _) => close(p.tooth_at, 2.6),
        (View::Master, Some(m)) => close(m.angle.to_radians(), 3.4),
        _ => Place { centre: [0.0, 0.0], up: FRAC_PI_2, scale: 0.46 * w.min(h) / outer, middle },
    }
}

/// Points of a circle about the axis within the view, as screen points: the whole circle in the whole view
/// (centred on the axis), the arc that can be seen in a close-up.
pub(crate) fn circle_points(place: &Place, r: f64, rect: Rect) -> Vec<Pos2> {
    let whole = place.centre == [0.0, 0.0];
    // Across the view from its centre: the arc that can be seen, with some to spare.
    let seen = (f64::from(rect.width().max(rect.height())) / place.scale).max(0.0);
    let half = if r > 0.0 && !whole { (seen / r).min(std::f64::consts::PI) } else { std::f64::consts::PI };
    // A close-up is centred on the direction that points up in it.
    let at = if whole { 0.0 } else { place.up };
    let steps = 160;
    (0..=steps).map(|k| place.at(polar(r, at - half + 2.0 * half * f64::from(k) / f64::from(steps)))).collect()
}

/// Draws the preview into `rect`: the shaft lightly filled with a strong outline, the hub in a
/// quieter stroke, the named circles dashed and thin, the master spline's arcs thick with a mark
/// for its angle from +X, and a scale bar. Every colour is a theme token; nothing is drawn outside
/// `rect`.
pub fn paint(painter: &egui::Painter, rect: Rect, p: &SplinePreview, view: View, look: &Look<'_>) {
    let t = Tokens::get();
    frame(painter, rect);
    let painter = painter.with_clip_rect(rect.shrink(1.0).intersect(painter.clip_rect()));
    let place = place(rect, p, view);
    let fade = |c: Color32| if look.dim { c.gamma_multiply(0.35) } else { c };
    let ink = fade(t.form_ink);
    let quiet = fade(t.form_dim);
    let accent = fade(t.form_primary);
    // The shaft's fill: a fan from the axis, which every ray from it crosses once.
    for o in p.outlines.iter().filter(|o| o.part == SplinePart::Shaft) {
        let fill = if o.made { fade(t.form_dim.gamma_multiply(0.22)) } else { fade(t.form_dim.gamma_multiply(0.1)) };
        let mut mesh = egui::Mesh::default();
        mesh.colored_vertex(place.at([0.0, 0.0]), fill);
        for q in &o.points {
            mesh.colored_vertex(place.at(*q), fill);
        }
        let n = u32::try_from(o.points.len()).unwrap_or(0);
        for i in 1..=n {
            let next = if i == n { 1 } else { i + 1 };
            mesh.add_triangle(0, i, next);
        }
        painter.add(Shape::mesh(mesh));
    }
    // The named circles, dashed and thin.
    let dash = Stroke::new(0.8, quiet.gamma_multiply(0.8));
    let mut labelled: Vec<f32> = Vec::new();
    for (which, r) in &p.circles {
        let points = circle_points(&place, *r, rect);
        if *which == SplineCircle::HubOutside {
            painter.add(Shape::line(points, Stroke::new(1.2, quiet)));
            continue;
        }
        painter.extend(crate::ui_kit::dashed_line(&points, rect, dash, 4.0, 3.0));
        if view != View::Whole
            && let Some(end) = points.iter().filter(|q| rect.shrink(2.0).contains(**q)).max_by(|a, b| a.x.total_cmp(&b.x))
        {
            let font = egui::FontId::proportional(t.font_small);
            if labelled.iter().all(|y| (y - end.y).abs() > t.font_small) {
                labelled.push(end.y);
                painter.text(pos2(end.x - 2.0, end.y - 1.0), egui::Align2::RIGHT_BOTTOM, tr_by_id(circle_name(*which)), font, quiet);
            }
        }
    }
    // The outlines: the hub quieter, the shaft strong.
    for o in p.outlines.iter().filter(|o| o.part == SplinePart::Hub) {
        let stroke = if o.made { Stroke::new(1.2, quiet) } else { Stroke::new(0.8, quiet.gamma_multiply(0.6)) };
        painter.add(Shape::closed_line(o.points.iter().map(|q| place.at(*q)).collect(), stroke));
    }
    for o in p.outlines.iter().filter(|o| o.part == SplinePart::Shaft) {
        let stroke = if o.made { Stroke::new(1.6, ink) } else { Stroke::new(1.0, ink.gamma_multiply(0.6)) };
        painter.add(Shape::closed_line(o.points.iter().map(|q| place.at(*q)).collect(), stroke));
    }
    // The master spline: its arcs thick, and in the whole view its angle from +X.
    if let Some(m) = &p.master {
        for arc in [m.shaft_arc, m.hub_arc] {
            let steps = 48;
            let points: Vec<Pos2> =
                (0..=steps).map(|k| place.at(polar(arc.radius, arc.start + (arc.end - arc.start) * f64::from(k) / f64::from(steps)))).collect();
            painter.add(Shape::line(points, Stroke::new(3.0, accent)));
        }
        if view == View::Whole {
            let reach = radius(p, SplineCircle::ShaftMinor).unwrap_or(0.0) * 0.6;
            let angle = m.angle.to_radians();
            let mark = Stroke::new(1.0, accent);
            let origin = place.at([0.0, 0.0]);
            painter.line_segment([origin, place.at([reach * 1.25, 0.0])], Stroke::new(0.8, quiet));
            painter.line_segment([origin, place.at(polar(reach * 1.25, angle))], mark);
            let steps = 32;
            let points: Vec<Pos2> = (0..=steps).map(|k| place.at(polar(reach, angle * f64::from(k) / f64::from(steps)))).collect();
            painter.add(Shape::line(points, mark));
            painter.circle_filled(place.at(polar(reach * 1.25, angle)), 2.0, accent);
        }
    }
    scale_bar(&painter, rect, &place, look, quiet);
}

/// The word for a circle in the drawing.
fn circle_name(which: SplineCircle) -> &'static str {
    match which {
        SplineCircle::ShaftMajor => "shaft_spline.circle_major",
        SplineCircle::ShaftMinor => "shaft_spline.circle_minor",
        SplineCircle::Pitch => "shaft_spline.circle_pitch",
        SplineCircle::HubMajor => "shaft_spline.circle_hub_major",
        SplineCircle::HubMinor => "shaft_spline.circle_hub_minor",
        SplineCircle::HubOutside => "shaft_spline.circle_hub_outside",
    }
}

/// A bar of a round length in the design's unit, about a quarter of the drawing wide, at its
/// lower left, with its length.
fn scale_bar(painter: &egui::Painter, rect: Rect, place: &Place, look: &Look<'_>, color: Color32) {
    let t = Tokens::get();
    let (unit, mm_per_unit) = look.unit;
    let want = f64::from(rect.width()) * 0.25 / place.scale / mm_per_unit.max(1e-12);
    if !(want.is_finite() && want > 0.0) {
        return;
    }
    let power = 10f64.det_powf(want.det_log10().floor());
    let step = [1.0, 2.0, 5.0].into_iter().rev().find(|m| m * power <= want).unwrap_or(1.0) * power;
    let pixels = (step * mm_per_unit * place.scale) as f32;
    let left = pos2(rect.left() + t.space_8, rect.bottom() - t.space_8);
    let right = left + vec2(pixels, 0.0);
    let stroke = Stroke::new(1.0, color);
    painter.line_segment([left, right], stroke);
    for x in [left, right] {
        painter.line_segment([x - vec2(0.0, 3.0), x + vec2(0.0, 3.0)], stroke);
    }
    painter.text(
        right + vec2(t.space_4, 0.0),
        egui::Align2::LEFT_CENTER,
        format!("{} {unit}", crate::dialogs_shaft_spline::plain(step, 6)),
        egui::FontId::proportional(t.font_small),
        color,
    );
}
