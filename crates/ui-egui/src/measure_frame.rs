//! Measure's **Offsets along** (#44921): the frame picked for the offsets, their rows in the panel
//! and their path in the view. The engine works the numbers out (`inspect.measure` with `frame`);
//! here they get their names, places and colours.

use cad_geom::about_line::legs_between;
use cad_values::Vec3;
use egui::{Color32, Painter};
use serde_json::Value;
use solidcraft_engine::geom::prelude::*;
use solidcraft_engine::{MeasureFrame, Sel, Session};
use solidcraft_theme::Tokens;

use crate::dialogs::{Dialog, Kind, Shown, vec3_of};
use crate::selection::{self, SelInput};
use crate::viewport::Proj;

/// The place of the frame among Measure's inputs, after its items.
pub(crate) const INPUT: usize = 1;

/// How long the arrows that show the frame in the view are, in points.
const ARROW: f32 = 36.0;

/// The frame picked in Measure, and what it was in the design measured last.
#[derive(Clone, Debug, PartialEq)]
pub struct Picked {
    pub(crate) frame: MeasureFrame,
    /// The engine's `frame`, or why there is none.
    pub(crate) found: Result<Value, String>,
}

pub(crate) fn input() -> SelInput {
    SelInput::new(
        "measure.offsets_along",
        selection::FACES
            | selection::EDGES
            | selection::PLANES
            | selection::AXES
            | selection::SKETCH_LINES
            | selection::CONSTRUCTION_POINTS
            | selection::ORIGIN,
        false,
    )
    .tip("measure.offsets_along_help")
}

/// Whether the next pick is Measure's frame: a component or a joint origin in the Browser too.
pub(crate) fn picking(d: &Dialog) -> bool {
    matches!(d.kind, Kind::Measure { .. }) && d.active == INPUT
}

/// Measure `items`, along `frame` when there is one, whose place in the design now it keeps.
pub(crate) fn measure(s: &Session, items: &[Sel], frame: Option<&mut Picked>) -> Value {
    let Some(picked) = frame else { return s.measure_items(items) };
    let measured = s.measure_items_along(items, &picked.frame);
    picked.found = match (measured.get("frame"), measured.get("frame_error").or_else(|| measured.get("error"))) {
        (Some(frame), _) => Ok(frame.clone()),
        (None, why) => Err(why.and_then(Value::as_str).unwrap_or_default().to_owned()),
    };
    measured
}

/// One offset: a leg of the path in the view, and a row of the panel.
pub(crate) struct Leg {
    /// The end of its handles (`measure:label:<key>`).
    pub key: &'static str,
    /// What it is called beside its value in the view.
    pub name: String,
    pub value: f64,
    pub ends: [Vec3; 2],
    pub color: Color32,
}

/// The legs from `a` to `b`, the ends of the distance shown, along the frame of the result `r`: the
/// world's axes when none was picked, and none when the picked one can't be found.
pub(crate) fn legs(r: &Value, which: Shown, a: Vec3, b: Vec3) -> Vec<Leg> {
    let t = Tokens::get();
    let colors = [t.axis_x, t.axis_y, t.axis_z];
    let leg = |key, name: &str, value, ends, color| Leg { key, name: name.to_owned(), value, ends, color };
    if r.get("frame_error").is_some() {
        return Vec::new();
    }
    let Some(frame) = r.get("frame") else {
        let (x, y) = (Vec3::new(b.x, a.y, a.z), Vec3::new(b.x, b.y, a.z));
        return [("x", "X", [a, x]), ("y", "Y", [x, y]), ("z", "Z", [y, b])]
            .into_iter()
            .zip(colors)
            .map(|((key, name, ends), color)| leg(key, name, ends[0].dist(ends[1]), ends, color))
            .collect();
    };
    let offset = match which {
        Shown::Centre => &frame["center_delta"],
        Shown::Min => &frame["delta"],
        Shown::Max => &frame["max_delta"],
    };
    let ways: Vec<Vec3> = frame["directions"].as_array().into_iter().flatten().filter_map(vec3_of).collect();
    if let (Some(values), [x, y, _]) = (vec3_of(offset), ways.as_slice()) {
        return [("x", "X", values.x), ("y", "Y", values.y), ("z", "Z", values.z)]
            .into_iter()
            .zip(legs_between(a, b, &[(*x, values.x), (*y, values.y)]))
            .zip(colors)
            .map(|(((key, name, value), ends), color)| leg(key, name, value, ends, color))
            .collect();
    }
    let ([way], Some(along)) = (ways.as_slice(), offset["along"].as_f64()) else { return Vec::new() };
    let (along_name, [_, other, way_color]) = (tr!("measure.leg_along"), colors);
    // First along the plane's normal or the axis, then the rest.
    let rows = if let Some(square) = offset["square_to"].as_f64() {
        [("square", tr!("measure.leg_square"), square), ("along", along_name, along)]
    } else if let Some(across) = offset["across"].as_f64() {
        [("along", along_name, along), ("across", tr!("measure.leg_across"), across)]
    } else {
        return Vec::new();
    };
    let ends = legs_between(a, b, &[(*way, rows[0].2)]);
    rows.into_iter().zip(ends).zip([way_color, other]).map(|(((key, name, value), ends), color)| leg(key, name, value, ends, color)).collect()
}

/// The name of the panel's row of the leg `key` along the frame called `name`.
pub(crate) fn row_name(key: &str, name: &str) -> String {
    match key {
        "x" => format!("{name} ΔX"),
        "y" => format!("{name} ΔY"),
        "z" => format!("{name} ΔZ"),
        "square" => tr!("measure.square_to", name = name),
        "along" => tr!("measure.along", name = name),
        _ => tr!("measure.across", name = name),
    }
}

/// Where the one point measured is, seen from the frame called `name`: rows of key, name and value.
pub(crate) fn point_rows(r: &Value, name: &str) -> Vec<(&'static str, String, f64)> {
    let point = &r["frame"]["point"];
    if let Some(p) = vec3_of(point) {
        return vec![("point_x", format!("{name} X"), p.x), ("point_y", format!("{name} Y"), p.y), ("point_z", format!("{name} Z"), p.z)];
    }
    [("square_to", "square"), ("across", "across")]
        .into_iter()
        .filter_map(|(field, key)| Some((key, row_name(key, name), point.get(field)?.as_f64()?)))
        .collect()
}

/// The frame in the view: its three axes in their colours, or the arrow a plane's normal or an axis
/// runs along, as long on screen at every zoom.
pub(crate) fn show(d: &Dialog, painter: &Painter, proj: &Proj, half_height: f64) {
    let Kind::Measure { frame: Some(Picked { found: Ok(frame), .. }), .. } = &d.kind else { return };
    let Some(origin) = vec3_of(&frame["origin"]) else { return };
    let t = Tokens::get();
    let ways: Vec<Vec3> = frame["directions"].as_array().into_iter().flatten().filter_map(vec3_of).collect();
    let colors = if ways.len() == 3 { [t.axis_x, t.axis_y, t.axis_z] } else { [t.construction_geom; 3] };
    for (way, color) in ways.into_iter().zip(colors) {
        let (Some(from), Some(to)) = (proj.to_screen(origin), proj.to_screen(origin + way * (half_height * 0.01))) else { continue };
        let pixels = (to - from).length();
        if from.is_finite() && pixels.is_finite() && pixels > 1e-3 {
            crate::canvas::arrow_wide(painter, from, from + (to - from) * (ARROW / pixels), color, 2.0);
        }
    }
    if let Some(at) = proj.to_screen(origin).filter(|at| at.is_finite()) {
        crate::scenario::publish_target("measure:frame", egui::Rect::from_center_size(at, egui::Vec2::splat(8.0)));
    }
}
