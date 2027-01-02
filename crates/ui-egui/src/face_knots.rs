//! The knots of a picked face, for the windows that work on them: where they run from and to, those
//! in between, where the face was clicked, their lines on the face in the view, and whether a saved
//! face has its U and V swapped since.
//!
//! They are read from the face's control net (`kernel::nets::face_net`) and kept until the design or
//! the face changes.

use std::cell::RefCell;
use std::rc::Rc;

use cad_geom::det::DetMath as _;
use solidcraft_engine::doc::NetMadeOn;
use solidcraft_engine::kernel::nets::{FaceNet, MAX_NET_POINTS, NetRefused, face_net};
use solidcraft_engine::kernel::query::Query;
use solidcraft_engine::{Sel, Session};

use crate::dialogs_surface::Vec3;

/// The two directions of a face's net: as the windows show them, and the commands' words.
pub(crate) const DIRECTIONS: [(&str, &str); 2] = [("U", "u"), ("V", "v")];

/// What to do when the picked face has no knots at all. It and the next two
/// start as the other hints on what is left to pick do, so the window shows them as such.
pub(crate) const NO_KNOTS: &str = "select a spline face, or use Convert to NURBS on this one first: it has no knots yet";

/// What to do for a blend or a sweep, which Convert to NURBS does not take either.
pub(crate) const NO_FORM: &str = "select another face: this blend or sweep has no knots, and Convert to NURBS can't give it any";

/// What to do when Position holds no number.
pub(crate) const NO_POSITION: &str = "select a position first: type a number, such as 0.5";

/// How many of a face's knots the window's line of them names, and how many the view draws, each
/// way.
const NAMED: usize = 8;
const DRAWN: usize = 200;

/// How many straight pieces a knot's line is drawn with.
const PIECES: usize = 48;

/// The knots of a picked face.
#[derive(Debug)]
pub(crate) struct FaceKnots {
    /// The knots between the ends along U and V, each once: its value and how many times it is there.
    pub inside: [Vec<(f64, u32)>; 2],
    /// Where the pick is, along U and V.
    pub at: Option<[f64; 2]>,
    /// The net they are of.
    pub net: FaceNet,
}

impl FaceKnots {
    /// The first and last value along `direction` (0: U, 1: V).
    pub(crate) fn ends(&self, direction: usize) -> Option<[f64; 2]> {
        self.net.domain.get(direction).copied()
    }
}

/// The picked face the knots were last read for: the session and its revision, and the pick.
type Key = (u64, u64, Sel);

/// The knots of a picked face, or why it has none to read.
pub(crate) type Read = Result<Rc<FaceKnots>, NetRefused>;

/// The points of a face's knot lines, by direction and value.
type Lines = std::collections::HashMap<(usize, u64), Rc<Vec<Vec3>>>;

thread_local! {
    /// The knots last read, and the lines last drawn on that face by direction and value.
    static READ: RefCell<Option<(Key, Read)>> = const { RefCell::new(None) };
    static LINES: RefCell<Option<(Key, Lines)>> = const { RefCell::new(None) };
}

/// `value` as the window writes it: at most six decimals, none that are zero.
pub(crate) fn shown(value: f64) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0".into() } else { text.into() }
}

/// The knots of the face `sel` picks: `None` while no face of a body is picked.
pub(crate) fn read(s: &Session, sel: Option<&Sel>) -> Option<Read> {
    let sel = sel?;
    let Sel::Face { body, index, point } = sel else { return None };
    let key = (s.uid, s.revision, sel.clone());
    let kept = READ.with_borrow(|read| read.as_ref().filter(|(k, _)| *k == key).map(|(_, knots)| knots.clone()));
    if kept.is_some() {
        return kept;
    }
    let state = crate::open_meshing::session_world(s);
    let b = state.body(body)?;
    let knots = face_net(&b.body, *index, MAX_NET_POINTS).map(|net| {
        let along = |k: usize| net.knots.get(k).zip(net.domain.get(k)).map_or_else(Vec::new, |(knots, ends)| between(knots, *ends));
        let near = solidcraft_engine::doc::appearance::pick_tolerance(b);
        Rc::new(FaceKnots { inside: [along(0), along(1)], at: Query::of(&b.body).face_uv(*index, *point, near), net })
    });
    READ.set(Some((key, knots.clone())));
    Some(knots)
}

/// The knots of the vector `knots` between the ends of the face, each once with how many times it
/// is there. Knots closer than rounding are one.
fn between(knots: &[f64], [first, last]: [f64; 2]) -> Vec<(f64, u32)> {
    let slack = (last - first) * 1e-9;
    let mut out: Vec<(f64, u32)> = Vec::new();
    for &k in knots.iter().filter(|k| **k > first + slack && **k < last - slack) {
        match out.last_mut() {
            Some((value, times)) if k - *value <= slack => *times += 1,
            _ => out.push((k, 1)),
        }
    }
    out
}

/// `at` as a short number between `ends`: to about a thousandth of the way from one to the other,
/// so a click gives a value that can be read and typed.
pub(crate) fn rounded(at: f64, [first, last]: [f64; 2]) -> f64 {
    let span = last - first;
    if !(span > 0.0) || !span.is_finite() {
        return at;
    }
    let decimals = (3.0 - span.det_log10().floor()).clamp(0.0, 15.0) as usize;
    let near = |x: f64| format!("{x:.decimals$}").parse::<f64>().unwrap_or(x);
    let value = near(at);
    if value > first && value < last {
        return value;
    }
    // A click on the face's edge: a knot goes strictly inside.
    let step = span / 1000.0;
    if at - first < last - at { first + step } else { last - step }
}

/// Where the picked face was clicked along `direction` (0: U, 1: V), as a short number.
pub(crate) fn clicked(knots: &FaceKnots, direction: usize) -> Option<f64> {
    Some(rounded(*knots.at?.get(direction)?, knots.ends(direction)?))
}

/// The number `typed` in Position, with a point or a comma; `None` while the box is empty.
pub(crate) fn typed(text: &str) -> Option<Result<f64, String>> {
    let text = text.trim();
    (!text.is_empty()).then(|| text.replace(',', ".").parse::<f64>().ok().filter(|v| v.is_finite()).ok_or_else(|| NO_POSITION.into()))
}

/// Where the face's knots along `direction` run from and to, and those already on it.
pub(crate) fn knots_line(knots: &FaceKnots, direction: usize) -> Option<String> {
    let ([first, last], inside) = (knots.ends(direction)?, knots.inside.get(direction)?);
    let ends = [("first", shown(first)), ("last", shown(last))];
    let mut args: Vec<(&str, &str)> = ends.iter().map(|(k, v)| (*k, v.as_str())).collect();
    if inside.is_empty() {
        return Some(solidcraft_ui_text::format("ui.knot_none_yet", &args));
    }
    let mut named: Vec<String> = inside.iter().take(NAMED).map(|(value, _)| shown(*value)).collect();
    if inside.len() > NAMED {
        named.push("…".into());
    }
    let named = named.join("; ");
    args.push(("knots", &named));
    Some(solidcraft_ui_text::format("ui.knot_already", &args))
}

/// The line of the knot `value` along `direction` on the face `sel` picks.
fn line(s: &Session, sel: &Sel, knots: &FaceKnots, direction: usize, value: f64) -> Option<Rc<Vec<Vec3>>> {
    let Sel::Face { body, index, .. } = sel else { return None };
    let [first, last] = knots.ends(direction)?;
    let across = knots.ends(1 - direction.min(1))?;
    if !(value > first && value < last) {
        return None;
    }
    let (key, at) = ((s.uid, s.revision, sel.clone()), (direction, value.to_bits()));
    let kept = LINES.with_borrow(|lines| lines.as_ref().filter(|(k, _)| *k == key).and_then(|(_, lines)| lines.get(&at).cloned()));
    if kept.is_some() {
        return kept;
    }
    let state = crate::open_meshing::session_world(s);
    let query = Query::of(&state.body(body)?.body);
    let points: Vec<Vec3> = (0..=PIECES)
        .filter_map(|i| {
            let t = i as f64 / PIECES as f64;
            let other = across[0] * (1.0 - t) + across[1] * t;
            query.face_point(*index, if direction == 0 { [value, other] } else { [other, value] })
        })
        .collect();
    let points = Rc::new(points);
    LINES.with_borrow_mut(|lines| {
        // The new knot's line moves as its position is typed: the lines gone by are not kept for good.
        if !matches!(lines, Some((k, held)) if *k == key && held.len() < 4 * DRAWN) {
            *lines = Some((key, Lines::new()));
        }
        if let Some((_, held)) = lines {
            held.insert(at, points.clone());
        }
    });
    Some(points)
}

/// Draws the line of the knot `value` along `direction` on the face `sel` picks.
pub(crate) fn draw(
    s: &Session,
    (painter, proj): (&egui::Painter, &crate::viewport::Proj),
    (sel, knots): (&Sel, &FaceKnots),
    (direction, value): (usize, f64),
    stroke: egui::Stroke,
) {
    let Some(line) = line(s, sel, knots, direction, value) else { return };
    for w in line.windows(2) {
        if let [a, b] = w
            && let (Some(a), Some(b)) = (proj.to_screen(*a), proj.to_screen(*b))
        {
            painter.line_segment([a, b], stroke);
        }
    }
}

/// Draws every knot the face has between its ends.
pub(crate) fn draw_all(s: &Session, view: (&egui::Painter, &crate::viewport::Proj), sel: &Sel, knots: &FaceKnots) {
    let stroke = egui::Stroke::new(1.5, solidcraft_theme::Tokens::get().construction_geom);
    for (direction, inside) in knots.inside.iter().enumerate() {
        for (value, _) in inside.iter().take(DRAWN) {
            draw(s, view, (sel, knots), (direction, *value), stroke);
        }
    }
}

/// Whether the saved face `name` on `body`, picked at `at`, has its U and V swapped since a
/// feature saved a value along one of them: an edit before the feature can hand the face on so, and
/// the saved value goes with it, as the feature's evaluation takes it.
pub(crate) fn swapped(s: &Session, body: &str, name: Option<&String>, at: Vec3, made_on: &NetMadeOn) -> bool {
    use solidcraft_engine::doc::{appearance, naming};
    // The model's own body: the directions are saved in its frame, not where the part is placed.
    let st = s.model.state();
    let Some(b) = st.body(body) else { return false };
    let found = match name.filter(|n| !n.is_empty()) {
        Some(name) => naming::sole_face_pick_on_body(&st, body, name, at),
        None => appearance::one_face_at(b, at).ok().map(|face| (face, at)),
    };
    let Some((face, at)) = found else { return false };
    face_net(&b.body, face, usize::MAX).is_ok_and(|net| made_on.is_swapped_on(&NetMadeOn::of(b, face, at, &net)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A click gives a short number about a thousandth of the face apart, always strictly between
    /// the ends.
    #[test]
    fn a_clicked_position_is_short_and_inside() {
        for (at, ends, expected) in [
            (1.234_567, [0.0, 4.0], 1.235),
            (0.333_333_3, [0.0, 1.0], 0.333),
            (12.345_678, [0.0, 60.0], 12.35),
            (4321.9, [0.0, 9000.0], 4322.0),
            (-0.25, [-1.0, 1.0], -0.25),
        ] {
            assert_eq!(rounded(at, ends), expected, "{at} in {ends:?}");
        }
        for at in [0.0, 1e-9, 4.0, 4.0 - 1e-9] {
            let value = rounded(at, [0.0, 4.0]);
            assert!(value > 0.0 && value < 4.0, "{at}: {value}");
        }
    }

    /// The ends are not knots to work with, a repeated knot is one with its count, and rounding
    /// does not make two of one.
    #[test]
    fn the_knots_between_the_ends_are_listed_once() {
        let knots = [0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 2.0 + 1e-12, 3.0, 4.0, 4.0, 4.0, 4.0];
        assert_eq!(between(&knots, [0.0, 4.0]), vec![(1.0, 1), (2.0, 2), (3.0, 1)]);
        assert_eq!(between(&[0.0, 0.0, 1.0, 1.0], [0.0, 1.0]), vec![]);
    }

    #[test]
    fn a_value_is_written_without_trailing_zeros() {
        for (value, text) in [(0.5, "0.5"), (4.0, "4"), (1.0 / 3.0, "0.333333"), (-0.000_000_01, "0"), (100.0, "100")] {
            assert_eq!(shown(value), text);
        }
    }
}
