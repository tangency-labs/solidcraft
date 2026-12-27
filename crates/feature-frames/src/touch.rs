//! Rotate Member's Line 1 and Line 2: the move that lays a turned section just touching them.
use cad_geom::lay_against::{LayRefusal, laid_against};
use cad_values::Vec2;
use solidcraft_kernel_api::Seg2;

/// Why a section can't be laid against its lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum TouchRefusal {
    #[error("A line to touch runs along the member: pick one that crosses it")]
    AlongMember,
    #[error("A line to touch passes through the member's centre: pick one beside the member")]
    ThroughCentre,
    #[error("Line 1 and Line 2 are parallel as seen along the member: pick two lines that cross")]
    Parallel,
    #[error("the section or a line to touch is not finite")]
    NotFinite,
}

/// The move of a section from where it is, in its own axes before the turn, that leaves its
/// `outline`, turned by `turn` (radians, x towards y) about `centre`, just touching each of `lines`
/// (one or two, each two points on it, measured from the section's centre) on the side of it the
/// centre is on now. One line moves the section square to it.
pub fn touch_move(outline: &[Seg2], centre: Vec2, turn: f64, lines: &[(Vec2, Vec2)]) -> Result<Vec2, TouchRefusal> {
    let reach = |e: Vec2| outline.iter().try_fold(f64::NEG_INFINITY, |far, g| Some(far.max(crate::gusset::seg_extent(g, e).ok()?.1)));
    laid_against(centre, turn, lines, reach).map_err(|e| match e {
        LayRefusal::NoDirection => TouchRefusal::AlongMember,
        LayRefusal::NotFinite => TouchRefusal::NotFinite,
        LayRefusal::Parallel => TouchRefusal::Parallel,
        LayRefusal::ThroughCentre => TouchRefusal::ThroughCentre,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcraft_math::Vec2Geom;
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    /// A 40 square about (5, 5) with corners of radius 8.
    fn rounded() -> Vec<Seg2> {
        let at = |x: f64, y: f64| v(5.0 + x, 5.0 + y);
        let arc = |x: f64, y: f64, start: f64| Seg2::Arc { center: at(x, y), radius: 8.0, start, sweep: FRAC_PI_2 };
        vec![
            Seg2::Line { a: at(-12.0, -20.0), b: at(12.0, -20.0) },
            arc(12.0, -12.0, -FRAC_PI_2),
            Seg2::Line { a: at(20.0, -12.0), b: at(20.0, 12.0) },
            arc(12.0, 12.0, 0.0),
            Seg2::Line { a: at(12.0, 20.0), b: at(-12.0, 20.0) },
            arc(-12.0, 12.0, FRAC_PI_2),
            Seg2::Line { a: at(-20.0, 12.0), b: at(-20.0, -12.0) },
            arc(-12.0, -12.0, 2.0 * FRAC_PI_2),
        ]
    }

    fn moved(turn: f64, lines: &[(Vec2, Vec2)]) -> Result<Vec2, TouchRefusal> {
        touch_move(&rounded(), v(5.0, 5.0), turn, lines)
    }

    const RIGHT: (Vec2, Vec2) = (Vec2 { x: 60.0, y: 0.0 }, Vec2 { x: 60.0, y: 1.0 });
    const BELOW: (Vec2, Vec2) = (Vec2 { x: 0.0, y: -30.0 }, Vec2 { x: 1.0, y: -30.0 });

    #[test]
    fn a_section_moves_until_it_touches_its_lines() {
        let near = |a: Vec2, b: Vec2| assert!((a - b).dot(a - b).sqrt() < 1e-9, "{a:?} {b:?}");
        near(moved(0.0, &[RIGHT, BELOW]).unwrap(), v(40.0, -10.0));
        near(moved(0.0, &[RIGHT]).unwrap(), v(40.0, 0.0));
        // Cornerwise the rounded corner reaches 12√2 + 8.
        let reach = 12.0 * 2f64.sqrt() + 8.0;
        near(moved(FRAC_PI_4, &[RIGHT, BELOW]).unwrap(), v(60.0 - reach, reach - 30.0));
        // The way a line is drawn doesn't matter, nor which comes first.
        near(moved(0.0, &[(BELOW.1, BELOW.0), RIGHT]).unwrap(), v(40.0, -10.0));
        near(moved(0.0, &[]).unwrap(), v(0.0, 0.0));
    }

    #[test]
    fn lines_that_cant_be_touched_are_refused() {
        assert_eq!(moved(0.0, &[(v(3.0, 3.0), v(3.0, 3.0))]), Err(TouchRefusal::AlongMember));
        assert_eq!(moved(0.0, &[(v(0.0, 0.0), v(1.0, 1.0))]), Err(TouchRefusal::ThroughCentre));
        assert_eq!(moved(0.0, &[RIGHT, (v(-60.0, 0.0), v(-60.0, 1.0))]), Err(TouchRefusal::Parallel));
        for bad in [f64::NAN, f64::INFINITY, 1e308] {
            assert!(moved(0.0, &[(v(bad, 0.0), v(-bad, 1.0))]).is_err(), "{bad}");
        }
        assert_eq!(moved(f64::NAN, &[RIGHT]), Err(TouchRefusal::NotFinite));
        assert_eq!(touch_move(&[], v(0.0, 0.0), 0.0, &[RIGHT]), Err(TouchRefusal::NotFinite));
    }
}
