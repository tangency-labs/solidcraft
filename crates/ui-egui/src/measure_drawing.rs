//! Draws a measured value on the model (#44972): a line across it, a dimension line beside an edge,
//! the arc of an angle, edges or a face lit up. One function for every kind, so a value looks the
//! same wherever it is shown. Where it stands comes from the engine ([`MeasureDrawing`]), from the
//! exact shape; this only projects it and finds room for the label.

use cad_geom::reading_marks;
use cad_values::{Vec2 as Flat, Vec3};
use egui::{Color32, Pos2, Rect, Shape, Stroke, Vec2, pos2, vec2};
use serde_json::Value;
use solidcraft_engine::doc::tolerance::DIAMETER_SIGN;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::{MeasureDrawing, Reading};
use solidcraft_theme::Tokens;

use crate::SolveApp;
use crate::viewport::Proj;

/// How far (points) a dimension line stands off its edge.
const OFF_EDGE: f64 = 22.0;
/// How far (points) an angle's arc stands from where its two sides meet, at most.
const ARC: f64 = 36.0;
/// How much of a measured arc's radius the arc of its own sweep may take.
const INSIDE_ARC: f64 = 0.6;
/// How much longer than an angle's arc its two sides are drawn.
const SIDES: f64 = 1.35;
/// How far (points) a label stands clear of what it is of.
const CLEAR: f64 = 6.0;
/// Where a label stands from the point its leader goes to.
const LEADER: Vec2 = vec2(24.0, -40.0);
/// The most triangles painted for a face. The view lights a picked face itself.
const FILL_MOST: usize = 20_000;
const ARC_STEPS: u32 = 48;

/// Where the label of a drawn value goes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Place {
    /// What the label is of: a leader starts here.
    pub at: Pos2,
    /// The label's own place beside it.
    pub beside: Rect,
    /// The label has a leader in its own place too.
    pub leads: bool,
}

/// The dot at an end of a measured line, and on the edge under a fillet's or chamfer's arrow.
pub(crate) fn end_dot(painter: &egui::Painter, at: Pos2) {
    painter.circle(at, 3.5, Tokens::get().manipulator, Stroke::new(1.0, Color32::WHITE));
}

/// A centre of mass or another point worked out from the model: a cross in a ring, painted over the
/// view, since such a point is often inside a body.
pub(crate) fn centre_mark(painter: &egui::Painter, at: Pos2, t: &Tokens) {
    painter.circle(at, 6.0, t.panel.gamma_multiply(0.8), Stroke::new(1.6, t.accent));
    for arm in [vec2(10.0, 0.0), vec2(0.0, 10.0)] {
        painter.line_segment([at - arm, at + arm], Stroke::new(1.2, t.accent));
    }
}

fn flat(p: impl Into<[f32; 2]>) -> Flat {
    let [x, y] = p.into();
    Flat::new(f64::from(x), f64::from(y))
}

fn screen(p: Flat) -> Pos2 {
    pos2(p.x as f32, p.y as f32)
}

/// Draw `drawing` in the view and say where its label, `size` large, goes. `None` for one behind
/// the eye.
pub(crate) fn paint(painter: &egui::Painter, proj: &Proj, drawing: &MeasureDrawing, size: Vec2) -> Option<Place> {
    let colour = Tokens::get().manipulator;
    let (line, thin) = (Stroke::new(2.0, colour), Stroke::new(1.0, colour));
    let on = |p: Vec3| proj.to_screen(p).filter(|p| p.is_finite());
    let half = flat(size * 0.5);
    let label = |centre: Flat| Rect::from_center_size(screen(centre), size);
    let span = |a: Pos2, b: Pos2| {
        painter.line_segment([a, b], line);
        end_dot(painter, a);
        end_dot(painter, b);
    };
    let led = |at: Pos2| Place { at, beside: Rect::from_min_size(at + LEADER - vec2(0.0, size.y * 0.5), size), leads: true };
    let dotted = |at: Pos2| {
        end_dot(painter, at);
        led(at)
    };
    Some(match drawing {
        MeasureDrawing::Span { from, to } => {
            let (a, b) = (on(*from)?, on(*to)?);
            span(a, b);
            let at = a + (b - a) * 0.5;
            Place { at, beside: Rect::from_min_size(at + vec2(10.0, -14.0), size), leads: false }
        }
        MeasureDrawing::Across { from, to } => {
            let (a, b) = (on(*from)?, on(*to)?);
            span(a, b);
            // Past the rim, which stays clear.
            Place { at: b, beside: label(reading_marks::label_past(flat(a), flat(b), half, CLEAR)), leads: false }
        }
        MeasureDrawing::Beside { from, to, out } => {
            let (a, b) = (on(*from)?, on(*to)?);
            let middle = from.lerp(*to, 0.5);
            let out = out.and_then(|out| {
                let step = crate::gizmo::mm_per_px(proj, middle)? * OFF_EDGE;
                Some(on(middle + out * step)? - on(middle)?)
            });
            let [c, d] = reading_marks::beside_line(flat(a), flat(b), flat(out.unwrap_or(Vec2::ZERO)), OFF_EDGE).map(screen);
            painter.line_segment([a, c], thin);
            painter.line_segment([b, d], thin);
            span(c, d);
            let at = c + (d - c) * 0.5;
            Place { at, beside: label(reading_marks::label_off(flat(at), flat(c - a), half, CLEAR)), leads: false }
        }
        MeasureDrawing::Edges { lines, at } => {
            for edge in lines {
                // An edge that runs behind the eye is drawn as far as it is in front.
                for run in edge.iter().map(|p| on(*p)).collect::<Vec<_>>().split(Option::is_none) {
                    painter.add(Shape::line(run.iter().flatten().copied().collect(), Stroke::new(3.0, colour)));
                }
            }
            dotted(on(*at)?)
        }
        MeasureDrawing::Arc { mark, radius, .. } => {
            let centre = on(mark.centre)?;
            let near = crate::gizmo::mm_per_px(proj, mark.centre)? * ARC;
            let arc = radius.map_or(near, |own| near.min(own * INSIDE_ARC));
            let reach = radius.unwrap_or(arc * SIDES);
            for along in [0.0, 1.0] {
                painter.line_segment([centre, on(mark.at(along, reach))?], thin);
            }
            let points = mark.points(arc, ARC_STEPS).into_iter().map(on).collect::<Option<Vec<_>>>()?;
            for end in [points.first(), points.last()].into_iter().flatten() {
                end_dot(painter, *end);
            }
            painter.add(Shape::line(points, line));
            let at = on(mark.at(0.5, arc))?;
            Place { at, beside: label(reading_marks::label_off(flat(at), flat(at - centre), half, CLEAR)), leads: false }
        }
        MeasureDrawing::Face { fill, at } => {
            if fill.len() <= FILL_MOST {
                let mut mesh = egui::Mesh::default();
                for corners in fill {
                    let [Some(a), Some(b), Some(c)] = corners.map(on) else { continue };
                    let Ok(first) = u32::try_from(mesh.vertices.len()) else { break };
                    for p in [a, b, c] {
                        mesh.colored_vertex(p, colour.gamma_multiply(0.3));
                    }
                    mesh.add_triangle(first, first + 1, first + 2);
                }
                painter.add(Shape::mesh(mesh));
            }
            dotted(on(*at)?)
        }
        MeasureDrawing::Point { at } => {
            let at = on(*at)?;
            centre_mark(painter, at, &Tokens::view());
            led(at)
        }
    })
}

/// The value of `reading` in a measured item, as the engine gives it.
pub(crate) fn value(item: &Value, reading: Reading) -> Option<f64> {
    let slot = |key: &str| item.get("slot")?.get(key)?.as_f64();
    let own = |key: &str| item.get(key)?.as_f64();
    match reading {
        Reading::Diameter => own("diameter"),
        Reading::Radius => own("radius"),
        // A round edge's length is its circumference or its arc length.
        Reading::Length => own("circumference").or_else(|| own("arc_length")).or_else(|| own("length_mm")),
        Reading::Angle => own("angle_deg"),
        Reading::Area => own("area_mm2"),
        Reading::Perimeter => own("perimeter_mm"),
        Reading::OuterPerimeter => own("outer_perimeter_mm"),
        Reading::InnerPerimeter => own("inner_perimeter_mm"),
        Reading::SlotWidth => slot("width"),
        Reading::SlotCentres => slot("center_distance"),
        Reading::SlotLength => slot("overall_length"),
    }
}

/// The value drawn for `reading`: in the design's units, with the second unit when `dual`.
pub(crate) fn text(app: &SolveApp, reading: Reading, value: f64, dual: bool) -> String {
    let sign = match reading {
        Reading::Diameter => DIAMETER_SIGN,
        Reading::Radius => "R",
        _ => "",
    };
    match reading {
        Reading::Angle => format!("{value:.2}°"),
        Reading::Area => crate::prefs::show_measure(app, value, 2, dual),
        _ => format!("{sign}{}", crate::prefs::show_measure(app, value, 1, dual)),
    }
}
