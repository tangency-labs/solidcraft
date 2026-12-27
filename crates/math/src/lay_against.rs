//! Laying a flat section against straight lines: the move, without turning it, that leaves it just
//! touching them.

use crate::det::DetMath;
use crate::vec_geom::Vec2Geom as _;
use solidcraft_values::Vec2;

/// How near zero a line's length, its distance from the section's centre, and the sine between two
/// lines may come before the section can't be laid against them.
const DEGENERATE: f64 = 1e-6;

/// Why a section can't be laid against its lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LayRefusal {
    /// A line's two points coincide.
    NoDirection,
    /// The section's reach or a line is not finite.
    NotFinite,
    /// The two lines are parallel.
    Parallel,
    /// A line passes through the section's centre, so there is no side to stay on.
    ThroughCentre,
}

/// The move that leaves a section, turned by `turn` (radians, x towards y) about `centre`, just
/// touching each of `lines` (one or two, each two points on it, measured from `centre`) on the
/// side of it the centre is on now. One line moves the section square to it, none not at all.
/// `reach` is the greatest `e · p` over the section's points as drawn, before the turn, `None`
/// where that can't be worked out.
pub fn laid_against(
    centre: Vec2,
    turn: f64,
    lines: &[(Vec2, Vec2)],
    mut reach: impl FnMut(Vec2) -> Option<f64>,
) -> Result<Vec2, LayRefusal> {
    let (c, s) = (turn.det_cos(), turn.det_sin());
    let mut sides = Vec::with_capacity(2);
    for (p, q) in lines {
        let d = *q - *p;
        let len = d.dot(d).sqrt();
        if !len.is_finite() {
            return Err(LayRefusal::NotFinite);
        }
        if len < DEGENERATE {
            return Err(LayRefusal::NoDirection);
        }
        // The normal from the centre towards the line.
        let n = Vec2::new(-d.y / len, d.x / len);
        let off = p.dot(n);
        if off.abs() < DEGENERATE {
            return Err(LayRefusal::ThroughCentre);
        }
        let (n, off) = if off < 0.0 { (-n, -off) } else { (n, off) };
        // The section as drawn, along the normal turned back.
        let back = Vec2::new(c * n.x + s * n.y, c * n.y - s * n.x);
        let far = reach(back).ok_or(LayRefusal::NotFinite)?;
        let by = off - (far - centre.dot(back));
        if !by.is_finite() {
            return Err(LayRefusal::NotFinite);
        }
        sides.push((n, by));
    }
    match sides.as_slice() {
        [] => Ok(Vec2::ZERO),
        [(n, by)] => Ok(*n * *by),
        [(n, a), (m, b), ..] => {
            let det = n.x * m.y - n.y * m.x;
            if det.abs() < DEGENERATE {
                return Err(LayRefusal::Parallel);
            }
            Ok(Vec2::new(
                (a * m.y - b * n.y) / det,
                (n.x * b - m.x * a) / det,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A disc of radius 5 about (3, 4): its reach along a unit direction needs no outline.
    fn disc(e: Vec2) -> f64 {
        Vec2::new(3.0, 4.0).dot(e) + 5.0
    }

    fn laid(turn: f64, lines: &[(Vec2, Vec2)]) -> Result<Vec2, LayRefusal> {
        laid_against(Vec2::new(3.0, 4.0), turn, lines, |e| Some(disc(e)))
    }

    const RIGHT: (Vec2, Vec2) = (Vec2 { x: 20.0, y: 0.0 }, Vec2 { x: 20.0, y: 1.0 });
    const SLOPE: (Vec2, Vec2) = (Vec2 { x: 0.0, y: -10.0 }, Vec2 { x: 1.0, y: -9.0 });

    #[test]
    fn a_disc_is_laid_against_one_and_two_lines_at_any_turn() {
        for turn in [0.0, 0.3, 2.5] {
            let one = laid(turn, &[RIGHT]).unwrap();
            assert!(
                (one - Vec2::new(15.0, 0.0)).dot(one - Vec2::new(15.0, 0.0)) < 1e-18,
                "{one:?}"
            );
            let two = laid(turn, &[RIGHT, SLOPE]).unwrap();
            // The slope is y = x - 10, whose distance from (x, y) is (y - x + 10) / √2.
            assert!(
                (two.x - 15.0).abs() < 1e-9
                    && ((two.y - two.x + 10.0) / 2f64.sqrt() - 5.0).abs() < 1e-9,
                "{two:?}"
            );
        }
    }

    #[test]
    fn lines_a_section_cannot_touch_are_refused() {
        let v = Vec2::new;
        assert_eq!(
            laid(0.0, &[(v(1.0, 1.0), v(1.0, 1.0))]),
            Err(LayRefusal::NoDirection)
        );
        assert_eq!(
            laid(0.0, &[(v(-1.0, 0.0), v(1.0, 0.0))]),
            Err(LayRefusal::ThroughCentre)
        );
        assert_eq!(
            laid(0.0, &[RIGHT, (v(-20.0, 0.0), v(-20.0, 1.0))]),
            Err(LayRefusal::Parallel)
        );
        assert_eq!(
            laid(0.0, &[(v(f64::NAN, 0.0), v(1.0, 0.0))]),
            Err(LayRefusal::NotFinite)
        );
        assert_eq!(
            laid_against(Vec2::ZERO, 0.0, &[RIGHT], |_| None),
            Err(LayRefusal::NotFinite)
        );
    }
}
