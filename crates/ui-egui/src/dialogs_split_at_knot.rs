//! The window of Split at Knot (`surface.split_at_knot`): one spline face split along the line where
//! its U or its V has a value.
//!
//! Nobody knows a face's U and V by heart, so the value is read from the click: an empty Position is
//! where the face was clicked, shown greyed in the box, and a typed number takes its place. A click
//! close to one of the face's knots means that knot. The face's knots show as lines on it in the
//! view, and so does the line it will be split along, highlighted.
//!
//! [`crate::face_knots`] reads the face's knots and where the click is on them, and draws them. A
//! field changes its own value and nothing else.

use solidcraft_engine::Session;
use solidcraft_engine::kernel::nets::NetRefused;

use crate::SolveApp;
use crate::dialogs::Kind;
use crate::dialogs::tool_body::{ToolBody, render};
use crate::dialogs_surface::Surf;
use crate::face_knots::{DIRECTIONS, FaceKnots, NO_FORM, NO_KNOTS, NO_POSITION, clicked, knots_line, read, shown};
use crate::selection::{SelInput, items};
use crate::tool_form::Field;

/// How close to a knot a click means the knot, as a part of the face's whole length that way.
const NEAR: f64 = 0.02;

/// Where the face was clicked along `direction`: the nearest knot when the click is close to one,
/// else the click itself as a short number.
fn at(knots: &FaceKnots, direction: usize) -> Option<f64> {
    let [first, last] = knots.ends(direction)?;
    let click = *knots.at?.get(direction)?;
    let away = |value: f64| (value - click).abs();
    let nearest = knots.inside.get(direction)?.iter().map(|(value, _)| *value).min_by(|a, b| away(*a).total_cmp(&away(*b)));
    nearest.filter(|value| away(*value) <= NEAR * (last - first)).or_else(|| clicked(knots, direction))
}

/// Why the picked face has no line to split along, as what to do about it; `None` for a spline face,
/// and while no face is picked. The command says the rest in its own words.
pub(crate) fn refused(s: &Session, inputs: &[SelInput]) -> Option<&'static str> {
    match read(s, items(inputs, 0).first())? {
        Err(NetRefused::NotSpline { kind: "blend" | "sweep" }) => Some(NO_FORM),
        Err(NetRefused::NotSpline { .. }) => Some(NO_KNOTS),
        _ => None,
    }
}

/// The value to split at: the number typed in Position, or where the face was clicked while it is
/// empty.
pub(crate) fn position(s: &Session, inputs: &[SelInput], direction: usize, typed: &str) -> Result<f64, String> {
    if let Some(number) = crate::face_knots::typed(typed) {
        return number;
    }
    if let Some(why) = refused(s, inputs) {
        return Err(why.into());
    }
    let knots = read(s, items(inputs, 0).first()).and_then(Result::ok);
    knots.and_then(|knots| at(&knots, direction)).ok_or_else(|| NO_POSITION.into())
}

/// The window's rows under the Face box. Whether Enter was pressed in one.
pub(crate) fn rows(app: &SolveApp, host: &mut impl ToolBody, k: &mut Surf, inputs: &[SelInput]) -> bool {
    let Surf::SplitAtKnot { direction, position } = k else { return false };
    let face = read(&app.session, items(inputs, 0).first());
    let picked = face.is_some();
    let knots = face.and_then(Result::ok);
    let clicked = knots.as_deref().and_then(|f| at(f, *direction)).map(shown).unwrap_or_default();
    let line = knots.as_deref().and_then(|f| knots_line(f, *direction));
    let labels = DIRECTIONS.map(|(label, _)| label);
    // Of a face that can't be split so only a number already typed stays in view.
    let positioned = !picked || knots.is_some() || !position.is_empty();
    let mut fields = vec![
        Field::segments("split_direction", "Direction", direction, &labels, &[])
            .with_help(solidcraft_ui_text::tr_by_id("ui.split_at_knot_direction_tip")),
    ];
    if positioned {
        fields.push(
            Field::text("split_position", "Position", position, &clicked).with_help(solidcraft_ui_text::tr_by_id("ui.split_at_knot_position_tip")),
        );
    }
    if let Some(line) = &line {
        fields.push(Field::hint("split_knots", line));
    }
    render(host, fields)
}

/// While the window is open, the picked face's knots as lines on it, and the line it will be split
/// along highlighted.
pub(crate) fn draw_lines(app: &SolveApp, painter: &egui::Painter, proj: &crate::viewport::Proj) {
    let Some(d) = app.dialog.as_ref() else { return };
    let Kind::Surface(Surf::SplitAtKnot { direction, position: typed }) = &d.kind else { return };
    let s = &app.session;
    let Some(sel) = items(&d.inputs, 0).first() else { return };
    let Some(Ok(knots)) = read(s, Some(sel)) else { return };
    crate::face_knots::draw_all(s, (painter, proj), sel, &knots);
    if let Ok(value) = position(s, &d.inputs, *direction, typed) {
        let stroke = egui::Stroke::new(2.5, solidcraft_theme::Tokens::get().sel_edge);
        crate::face_knots::draw(s, (painter, proj), (sel, &*knots), (*direction, value), stroke);
    }
}

#[cfg(test)]
mod tests {
    use solidcraft_engine::kernel::nets::FaceNet;

    use super::*;

    /// A click close to a knot is the knot itself, to its last digit; one farther from every knot is
    /// the place clicked, as a short number, and so is any click along a way with no knots.
    #[test]
    fn a_click_close_to_a_knot_means_the_knot() {
        let knot = 2.000_000_123;
        let face = |u: f64, v: f64| FaceKnots {
            inside: [vec![(1.0, 1), (knot, 3)], Vec::new()],
            at: Some([u, v]),
            net: FaceNet {
                rational: false,
                trimmed: false,
                same_sense: Some(true),
                degree: [3, 1],
                count: [8, 2],
                knots: [vec![0.0, 0.0, 0.0, 0.0, 1.0, knot, knot, knot, 3.0, 3.0, 3.0, 3.0], vec![0.0, 0.0, 40.0, 40.0]],
                clamped: [true, true],
                periodic: [false, false],
                domain: [[0.0, 3.0], [0.0, 40.0]],
                points: Vec::new(),
                weights: None,
                ties: Vec::new(),
                editable: Ok(()),
            },
        };
        for (u, expected) in [(1.96, knot), (2.05, knot), (1.0, 1.0), (1.9, 1.9), (1.543_21, 1.543)] {
            assert_eq!(at(&face(u, 20.0), 0), Some(expected), "{u}");
        }
        assert_eq!(at(&face(2.0, 12.345_678), 1), Some(12.35));
        assert_eq!(at(&FaceKnots { at: None, ..face(2.0, 20.0) }, 0), None);
    }
}
