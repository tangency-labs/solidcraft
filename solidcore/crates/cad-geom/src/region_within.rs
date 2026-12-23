//! How much of a region lies outside another whose outline runs along its own, where a boolean of
//! the two can't tell their edges apart (SolidCraft #37189).

use cad_values::{Region2, Vec2};

use crate::profile::{Region2Geom, Seg2Geom};
use crate::vec_geom::Vec2Geom;

/// The points each edge of the outline is read at.
const PIECES: u32 = 32;

/// How deep a point lies to be plainly inside: twice as far as the chords
/// [`Region2Geom::prepared`] reads an outline by may lie off it.
const DEEP: f64 = 2e-3;

/// The area of `part` outside `whole`, no less than it is: along the outline of `part`, how far
/// each point lies from that of `whole`, wherever it is not plainly inside it. Two outlines a
/// millionth apart give a millionth of their length. `None` where a hole of `whole` starts inside
/// `part` or either has a point that is not finite, which this can't decide.
pub fn area_outside(part: &Region2, whole: &Region2) -> Option<f64> {
    let (part_holds, whole_holds) = (part.prepared(), whole.prepared());
    let holed = |h: &cad_values::Loop2| {
        h.segs
            .first()
            .is_none_or(|s| part_holds.contains(s.start()))
    };
    if whole.holes.iter().any(holed) {
        return None;
    }
    let outline = || {
        std::iter::once(&whole.outer)
            .chain(&whole.holes)
            .flat_map(|l| &l.segs)
    };
    let off = |p: Vec2| {
        let gap = outline()
            .map(|s| s.point_at(s.closest_param(p).clamp(0.0, 1.0)).dist(p))
            .fold(f64::INFINITY, f64::min);
        if gap > DEEP && whole_holds.contains(p) {
            0.0
        } else {
            gap
        }
    };
    let mut area = 0.0;
    for seg in &part.outer.segs {
        let mut before: Option<(Vec2, f64)> = None;
        for k in 0..=PIECES {
            let p = seg.point_at(f64::from(k) / f64::from(PIECES));
            let gap = off(p);
            if let Some((q, last)) = before {
                area += q.dist(p) * last.max(gap);
            }
            before = Some((p, gap));
        }
    }
    area.is_finite().then_some(area)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::{Loop2, Seg2};

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Loop2 {
        let p = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)].map(|(x, y)| Vec2::new(x, y));
        let segs = (0..4)
            .map(|i| Seg2::Line {
                a: p[i],
                b: p[(i + 1) % 4],
            })
            .collect();
        Loop2 { segs }
    }

    fn region(outer: Loop2) -> Region2 {
        Region2 {
            outer,
            holes: Vec::new(),
        }
    }

    /// A 2 x 1 rectangle in the corner of a 10 x 10 one, out of it by 1e-6 along its bottom (2
    /// long) and 1e-6 at each end of its left side: 2e-6 and no more than the two sides' 3e-6.
    /// Deep inside, nothing. Beside it 5 to 7 off, its 6 of outline each at least 5 off.
    #[test]
    fn a_sliver_outside_is_as_long_as_it_is_wide() {
        let whole = region(rect(0.0, 0.0, 10.0, 10.0));
        let out = |r: Loop2| area_outside(&region(r), &whole);
        let sliver = out(rect(0.0, -1e-6, 2.0, 1.0)).unwrap_or(f64::NAN);
        assert!((2e-6..3e-6).contains(&sliver), "{sliver}");
        assert_eq!(out(rect(4.0, 4.0, 6.0, 5.0)), Some(0.0));
        let beside = out(rect(15.0, 4.0, 17.0, 5.0)).unwrap_or(f64::NAN);
        assert!((30.0..42.0).contains(&beside), "{beside}");
    }

    /// A hole of the whole inside the part is material the part has outside it: not decided. One
    /// beside the part changes nothing.
    #[test]
    fn a_hole_inside_the_part_is_not_decided() {
        let holed = |h: Loop2| Region2 {
            outer: rect(0.0, 0.0, 10.0, 10.0),
            holes: vec![h],
        };
        let part = region(rect(2.0, 2.0, 5.0, 5.0));
        assert_eq!(area_outside(&part, &holed(rect(3.0, 3.0, 4.0, 4.0))), None);
        assert_eq!(
            area_outside(&part, &holed(rect(7.0, 7.0, 8.0, 8.0))),
            Some(0.0)
        );
    }
}
