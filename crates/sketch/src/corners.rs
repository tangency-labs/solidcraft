//! Corners of lines that an edit of a dimension's value turned over, for the note that tells it.

use std::collections::BTreeMap;

use cad_values::Vec2;
use solidcraft_geom::Ring;
use solidcraft_geom::prelude::*;

use crate::model::{CurveKind, Sketch};

/// A corner is clear when its lines are at least this far from straight (the sine of the angle
/// between them): nearer, the turn is noise, and a sketch that straightens a corner has not
/// turned it over.
const CLEAR: f64 = 1e-3;

/// A point where more lines meet than this has too many pairs to read.
const MOST_LINES_AT_A_POINT: usize = 8;

/// The sketches hold the same points and constraints, so that they can be compared.
fn aligned(a: &Sketch, b: &Sketch) -> bool {
    a.points.len() == b.points.len()
        && a.curves.len() == b.curves.len()
        && a.constraints.len() == b.constraints.len()
        && a.points.iter().zip(&b.points).all(|(p, q)| p.id == q.id)
        && a.constraints.iter().zip(&b.constraints).all(|(c, d)| c.id == d.id)
}

/// The turn of the two lines `lines` that meet at point `at`: the way round the triangle of their
/// far ends and the corner runs (the sign of its area), when the lines are clearly not straight.
fn turn(sk: &Sketch, at: usize, lines: [usize; 2]) -> Option<f64> {
    let origin = sk.point(at)?;
    let far = |l: usize| -> Option<Vec2> {
        let CurveKind::Line { a, b } = sk.curves.get(l)?.kind else { return None };
        sk.point(if a == at { b } else { a })
    };
    let (f, g) = (far(lines[0])?, far(lines[1])?);
    let size = (f - origin).len() * (g - origin).len();
    if !(size > 1e-12) {
        return None;
    }
    // Twice the area over the lengths of the two sides: the sine of the angle between them.
    let sine = 2.0 * Ring::new(vec![f, origin, g]).signed_area() / size;
    (sine.abs() > CLEAR).then(|| sine.signum())
}

/// The point of each corner of two lines (a line drawn as construction is none) whose turn `solved` has the
/// other way from `stored`, both clear. Empty when the sketches are not the same entities.
fn corner_flips(solved: &Sketch, stored: &Sketch) -> Vec<usize> {
    if !aligned(solved, stored) {
        return Vec::new();
    }
    let mut at: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for (l, c) in solved.curves.iter().enumerate() {
        if let CurveKind::Line { a, b } = c.kind
            && a != b
            && !c.construction
        {
            at.entry(a).or_default().push(l);
            at.entry(b).or_default().push(l);
        }
    }
    let mut out = Vec::new();
    for (&p, lines) in &at {
        if lines.len() > MOST_LINES_AT_A_POINT {
            continue;
        }
        for (i, &l) in lines.iter().enumerate() {
            for &m in lines.iter().skip(i + 1) {
                if let (Some(was), Some(now)) = (turn(stored, p, [l, m]), turn(solved, p, [l, m]))
                    && was != now
                {
                    out.push(p);
                }
            }
        }
    }
    out
}

/// The driving dimensions whose value `solved` has other than `stored`, each as its parameter's
/// name (its id when it has none).
fn changed_dimensions(solved: &Sketch, stored: &Sketch) -> Vec<String> {
    solved
        .constraints
        .iter()
        .zip(&stored.constraints)
        .filter(|(c, d)| !c.driven && c.id == d.id)
        .filter_map(|(c, d)| {
            let (new, old) = (c.kind.value()?, d.kind.value()?);
            (new.is_finite() && old.is_finite() && new != old).then(|| c.param.clone().unwrap_or_else(|| c.id.clone()))
        })
        .collect()
}

/// What a value edit turned over, for a note on the sketch: the dimensions it changed and a point
/// at each corner that turned. `None` when no dimension changed or no corner turned.
pub fn turned_corners(solved: &Sketch, stored: &Sketch) -> Option<(Vec<String>, Vec<Vec2>)> {
    let dimensions = changed_dimensions(solved, stored);
    if dimensions.is_empty() {
        return None;
    }
    let at: Vec<Vec2> = corner_flips(solved, stored).into_iter().filter_map(|at| solved.point(at)).collect();
    (!at.is_empty()).then_some((dimensions, at))
}
