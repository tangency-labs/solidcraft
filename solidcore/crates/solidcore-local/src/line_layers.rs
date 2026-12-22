//! How many layers of material a line runs in at once, from where it meets a body's faces.
//!
//! Not upstream. A line from outside a body goes into the material where it meets a face against
//! the face's outward normal and out of it where it meets one along the normal. A body whose
//! faces do not run through each other holds a line in no layer or one. After an edit that ran a
//! face through another (a pocket sunk past a bore), the line is in fewer than none or in two.

use crate::eval::vec::VecExt as _;
use crate::math::Vec3;

/// The least cosine between a line and a face's normal for the line to cross the face.
const CROSSES: f64 = 1e-3;

/// A line outside a body, from which [`layers`] counts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    /// Where the line starts.
    pub start: Vec3,
    /// Its unit direction.
    pub direction: Vec3,
}

/// The line through `through` along `direction`, from `reach` before `through`. `None` for a
/// direction of no length or a number that is not finite.
#[must_use]
pub fn line(through: Vec3, direction: Vec3, reach: f64) -> Option<Line> {
    let direction = direction.normalized()?;
    let start = through - direction * reach;
    (start.is_finite() && direction.is_finite()).then_some(Line { start, direction })
}

/// The least and the most layers of material a line along the unit `direction` runs in, from the
/// distance along it and the outward normal at each place it meets a face, in any order. `None`
/// where the line does not tell: it touches a face without crossing it, meets two within `tol`
/// of each other (an edge), or is not outside again at its end.
#[must_use]
pub fn layers(direction: Vec3, met: &[(f64, Vec3)], tol: f64) -> Option<[i32; 2]> {
    let mut met = met.to_vec();
    met.sort_by(|a, b| a.0.total_cmp(&b.0));
    let apart = |w: &[(f64, Vec3)]| matches!(w, [a, b] if b.0 - a.0 > tol);
    if !met.windows(2).all(apart) {
        return None;
    }
    let (mut now, mut least, mut most) = (0, 0, 0);
    for (_, normal) in met {
        let across = normal.normalized()?.dot(direction);
        if across.abs() <= CROSSES {
            return None;
        }
        now += if across < 0.0 { 1 } else { -1 };
        least = least.min(now);
        most = most.max(now);
    }
    (now == 0).then_some([least, most])
}

#[cfg(test)]
mod tests {
    use super::{layers, line};
    use crate::math::Vec3;

    const UP: Vec3 = Vec3::new(0.0, 0.0, 1.0);
    const DOWN: Vec3 = Vec3::new(0.0, 0.0, -1.0);

    /// A line up through a plate 5 thick with a bore from 1.5 to 3.5 in it, then with a pocket
    /// whose floor (facing up) is at 0.5 but whose bore stayed whole.
    #[test]
    fn a_bore_left_whole_in_a_pocket_is_a_layer_too_few() {
        let bored = [(10.0, DOWN), (15.0, UP), (11.5, UP), (13.5, DOWN)];
        assert_eq!(layers(UP, &bored, 1e-6), Some([0, 1]));
        let sunk = [(10.0, DOWN), (10.5, UP), (11.5, UP), (13.5, DOWN)];
        assert_eq!(layers(UP, &sunk, 1e-6), Some([-1, 1]));
        // a boss raised through a plate from 13 to 14 fills it twice
        let raised = [(10.0, DOWN), (16.0, UP), (13.0, DOWN), (14.0, UP)];
        assert_eq!(layers(UP, &raised, 1e-6), Some([0, 2]));
    }

    #[test]
    fn a_line_that_does_not_tell_has_no_answer() {
        let side = Vec3::new(1.0, 0.0, 0.0);
        assert_eq!(
            layers(UP, &[(1.0, DOWN), (2.0, side), (3.0, UP)], 1e-6),
            None
        );
        assert_eq!(layers(UP, &[(1.0, DOWN), (1.0, UP)], 1e-6), None);
        assert_eq!(layers(UP, &[(1.0, DOWN)], 1e-6), None);
        assert_eq!(layers(UP, &[(f64::NAN, DOWN), (1.0, UP)], 1e-6), None);
        assert_eq!(layers(UP, &[(1.0, Vec3::ZERO), (2.0, UP)], 1e-6), None);
        assert_eq!(layers(UP, &[], 1e-6), Some([0, 0]));
        assert_eq!(line(Vec3::ZERO, Vec3::ZERO, 1.0), None);
        assert_eq!(line(Vec3::ZERO, UP * 2.0, f64::NAN), None);
        assert_eq!(
            line(Vec3::ZERO, UP * 2.0, 3.0).map(|l| l.start),
            Some(DOWN * 3.0)
        );
    }
}
