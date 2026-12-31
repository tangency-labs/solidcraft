//! Ordinate dimensions in a sketch: which dimensions can be shown so, how one keeps where its
//! number was put, and what the layout ([`cad_geom::ordinate`]) needs of the sketch.

use cad_geom::ordinate::{Drawing, Number, RowScale, RowSizes, lay_out_on_screen, measured_ends, upright};
use cad_values::Vec2;
use serde::{Deserialize, Serialize};
use solidcraft_geom::Aabb2;

use crate::model::{Constraint, ConstraintKind, Sketch};
use crate::{DimFrame, dim_frame};

/// Points this close along the measured direction are at one place (mm).
const SAME_PLACE: f64 = 1e-6;

/// A dimension shown as an ordinate number: its value at the end of one line, no arrows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Ordinate {
    /// Where the middle of its number was put by hand, from the point it measured to then; none
    /// for its place in the row.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<Vec2>,
    /// That point is the first of its two, not the second.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_first: bool,
}

/// `c` as an ordinate number, `half` being half its text's length and height, when it is a distance
/// straight across or straight up, whichever style it has; none for a slanted distance, a radius, a
/// diameter, an angle or an arc's length.
pub fn ordinate_number(sk: &Sketch, c: &Constraint, half: Vec2) -> Option<Number> {
    if matches!(c.kind, ConstraintKind::LinearDiameter { .. }) {
        return None;
    }
    let Some(DimFrame::Linear { p0, p1, dir }) = dim_frame(sk, &c.kind) else { return None };
    let kept = c.ordinate.unwrap_or_default();
    let from = if kept.from_first { p0 } else { p1 };
    Some(Number { ends: [p0, p1], upright: upright(dir)?, placed: kept.text.map(|t| from + t), half })
}

/// Where `numbers` of `sk` ([`ordinate_number`]) and their zeros are drawn. Their halves and `zero`,
/// half a zero's length and height, are in pixels; `scales` say how long one is.
pub fn ordinate_layout(sk: &Sketch, numbers: &[Number], zero: Vec2, scales: [RowScale; 2]) -> Drawing {
    let drawn = |i: &usize| sk.curves.get(*i).is_some_and(|c| !c.infinite);
    let outline: Vec<Aabb2> = (0..sk.curves.len()).filter(drawn).map(|i| sk.curve_box(i)).collect();
    let row = RowSizes { gap: Vec2::new(3.0, 3.0), jog: 8.0, same: 0.05, zero };
    lay_out_on_screen(numbers, &outline, SAME_PLACE, &row, scales)
}

/// Puts the middle of ordinate dimension `id`'s number at `at`, or back in its row for none. False
/// when `id` isn't shown as an ordinate number.
pub fn place_ordinate(sk: &mut Sketch, id: &str, at: Option<Vec2>) -> bool {
    let shown = sk.constraints.iter().enumerate().filter(|(_, c)| c.ordinate.is_some());
    let shown: Vec<(usize, Number)> = shown.filter_map(|(i, c)| Some((i, ordinate_number(sk, c, Vec2::ZERO)?))).collect();
    let numbers: Vec<Number> = shown.iter().map(|(_, n)| *n).collect();
    let ends = measured_ends(&numbers, SAME_PLACE);
    let own = shown.iter().zip(ends).find(|((i, _), _)| sk.constraints.get(*i).is_some_and(|c| c.id == id));
    let Some((&(i, Number { ends: [first, last], .. }), end)) = own else { return false };
    let Some(c) = sk.constraints.get_mut(i) else { return false };
    let from_first = end == 0;
    let from = if from_first { first } else { last };
    c.ordinate = Some(Ordinate { text: at.map(|at| at - from), from_first: at.is_some() && from_first });
    true
}
