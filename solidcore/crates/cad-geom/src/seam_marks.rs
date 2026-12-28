//! A seam as a drawing shows it on paper: a row of marks along the strip it covers, or its section
//! where the view looks along it. Lengths are millimetres on paper; the view has already turned and
//! scaled what is given here.
//!
//! Deviations: none (no upstream counterpart). No recursion.

use crate::det;
use crate::prelude::*;
use cad_values::{Loop2, Seg2, Vec2, Vec3};
use std::f64::consts::SQRT_2;

/// What a row of marks along a seam is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeamLook {
    /// Short arcs across the seam, each bowed along it, as the ripples of its surface.
    Arcs,
    /// Parallel lines at 45 degrees across it: hatching.
    Slanted,
}

/// How far an arc bows along the seam, as a part of the seam's width: how it looks, no rule's.
const RISE: f64 = 0.4;

/// The most marks one stretch takes: one longer than any sheet is refused, not drawn for ever.
const MAX_MARKS: f64 = 10_000.0;

/// A run or a width no longer than this on paper (mm) is seen as a point or a line.
pub const SEEN_MM: f64 = 1e-6;

/// The unit way along a flat face, of unit `normal`, that lies nearest `air`: `air` less its part
/// out of the face. `None` where `air` stands square on the face.
pub fn along_face(air: Vec3, normal: Vec3) -> Option<Vec3> {
    (air - normal * air.dot(normal)).normalized()
}

/// The marks along the straight `run` of a seam, `spacing` apart. `across` is how far the seam's
/// two toes lie off the run: the strip it covers goes from the one farthest to one side to the one
/// farthest to the other, or to the run itself. Every mark lies inside the strip and between the
/// run's ends. `None` where the run or the strip is seen end on, or the marks would be too many.
pub fn marks_along(
    run: [Vec2; 2],
    across: [Vec2; 2],
    spacing: f64,
    look: SeamLook,
) -> Option<Vec<Seg2>> {
    let along = run[1] - run[0];
    let (length, way) = (along.len(), along.normalized()?);
    let [mut low, mut high] = [Vec2::ZERO; 2];
    for toe in across {
        if way.cross(toe) < way.cross(low) {
            low = toe;
        }
        if way.cross(toe) > way.cross(high) {
            high = toe;
        }
    }
    let over = high - low;
    let width = over.len();
    let seen = length > SEEN_MM && way.cross(over) > SEEN_MM;
    let few = spacing > 0.0 && (length + width) / spacing <= MAX_MARKS;
    if !(seen && few) {
        return None;
    }
    let foot = run[0] + low;
    let mut marks = Vec::new();
    match look {
        SeamLook::Arcs => {
            // (a stretch shorter than the arcs bow takes one, bowed as far as it is long)
            let rise = (RISE * width).min(length);
            let last = ((length - rise) / spacing).floor() as usize;
            for k in 0..=last {
                let a = foot + way * (k as f64 * spacing);
                marks.push(arc_over(a, a + over, rise));
            }
        }
        SeamLook::Slanted => {
            // lines `spacing` apart, square to themselves, are √2 as far apart along the run
            let (out, step) = (over * (1.0 / width), spacing * SQRT_2);
            let first = -(width / step).floor() as i64;
            let last = (length / step).floor() as i64;
            for k in first..=last {
                // each goes as far along the run as it goes across the strip, cut at the run's ends
                let from = k as f64 * step;
                let (v0, v1) = ((-from).max(0.0), (length - from).min(width));
                if v1 - v0 > SEEN_MM {
                    let at = |v: f64| foot + way * (from + v) + out * v;
                    marks.push(Seg2::Line {
                        a: at(v0),
                        b: at(v1),
                    });
                }
            }
        }
    }
    Some(marks)
}

/// The section of a seam in a corner, counter-clockwise: from the `corner` to its two `toes`, and
/// its face between them, whose middle lies `rise` out from the straight line there, in towards the
/// corner where that is under 0. `None` where the corner is seen edge on, or the face would pass
/// the corner or bow out past a half circle.
pub fn corner_section(corner: Vec2, toes: [Vec2; 2], rise: f64) -> Option<Loop2> {
    let turn = (toes[0] - corner).cross(toes[1] - corner);
    let [a, b] = if turn > 0.0 {
        toes
    } else {
        [toes[1], toes[0]]
    };
    let face = a.dist(b);
    let deep = turn.abs() / face;
    let open = deep.is_finite() && deep > SEEN_MM;
    if !(open && rise > -deep && rise <= face * 0.5) {
        return None;
    }
    Some(Loop2 {
        segs: vec![
            Seg2::Line { a: corner, b: a },
            arc_over(a, b, rise),
            Seg2::Line { a: b, b: corner },
        ],
    })
}

/// [`marks_along`] for a seam that turns: `edges` are the two edges of the strip it covers, at places
/// close together from one end of the seam to the other (a ring's last place is its first). The marks
/// are `spacing` apart along the strip's middle. `None` as there.
pub fn marks_along_curve(edges: &[[Vec2; 2]], spacing: f64, look: SeamLook) -> Option<Vec<Seg2>> {
    let middle = |e: &[Vec2; 2]| (e[0] + e[1]) * 0.5;
    // how far along the middle each place is, and which edge lies to the left of the way there
    let (mut ways, mut left) = (vec![0.0], 0.0);
    for pair in edges.windows(2) {
        let [here, there] = pair else { continue };
        let step = middle(there) - middle(here);
        ways.push(ways.last()? + step.len());
        left += step.cross(here[1] - here[0]) + step.cross(there[1] - there[0]);
    }
    let length = *ways.last()?;
    let width = edges.iter().map(|e| e[0].dist(e[1])).fold(0.0, f64::max);
    let seen = length > SEEN_MM && left.abs() > SEEN_MM * length;
    let few = spacing > 0.0 && (length + width) / spacing <= MAX_MARKS;
    if !(seen && few) {
        return None;
    }
    // the strip's point `s` along it and the part `across` of its width over, from its right edge
    let on = |s: f64, across: f64| {
        let next = ways.partition_point(|way| *way < s).clamp(1, ways.len() - 1);
        let (from, to) = (*ways.get(next - 1)?, *ways.get(next)?);
        let part = if to > from {
            (s - from) / (to - from)
        } else {
            0.0
        };
        let (before, after) = (edges.get(next - 1)?, edges.get(next)?);
        let first = before[0] + (after[0] - before[0]) * part;
        let second = before[1] + (after[1] - before[1]) * part;
        let (right, left) = if left > 0.0 {
            (first, second)
        } else {
            (second, first)
        };
        Some(right + (left - right) * across)
    };
    let mut marks = Vec::new();
    match look {
        SeamLook::Arcs => {
            let last = ((length - (RISE * width).min(length)) / spacing).floor() as usize;
            for k in 0..=last {
                let s = k as f64 * spacing;
                let (a, b) = (on(s, 0.0)?, on(s, 1.0)?);
                if a.dist(b) > SEEN_MM {
                    marks.push(arc_over(a, b, (RISE * a.dist(b)).min(length)));
                }
            }
        }
        SeamLook::Slanted => {
            let step = spacing * SQRT_2;
            let first = -(width / step).floor() as i64;
            let last = (length / step).floor() as i64;
            for k in first..=last {
                let from = k as f64 * step;
                let (v0, v1) = ((-from).max(0.0), (length - from).min(width));
                if v1 - v0 > SEEN_MM {
                    let [a, b] = [v0, v1].map(|v| on(from + v, v / width));
                    marks.push(Seg2::Line { a: a?, b: b? });
                }
            }
        }
    }
    Some(marks)
}

/// The arc from `a` to `b` whose middle lies `rise` to the right of the line between them, to the
/// left where that is under 0; the line itself where it is nothing.
fn arc_over(a: Vec2, b: Vec2, rise: f64) -> Seg2 {
    let chord = b - a;
    let c = chord.len();
    if rise.abs() <= 1e-9 * c {
        return Seg2::Line { a, b };
    }
    // half the arc's turn: the rise over half the chord is the tangent of a quarter of it
    let half = 2.0 * det::atan(2.0 * rise / c);
    let radius = c / (2.0 * det::sin(half));
    let right = Vec2::new(chord.y, -chord.x) * (1.0 / c);
    let center = (a + b) * 0.5 - right * (radius * det::cos(half));
    let from = a - center;
    Seg2::Arc {
        center,
        radius: radius.abs(),
        start: det::atan2(from.y, from.x),
        sweep: 2.0 * half,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RUN: [Vec2; 2] = [Vec2::ZERO, Vec2::new(10.0, 0.0)];
    const TOES: [Vec2; 2] = [Vec2::new(0.0, 4.0), Vec2::ZERO];

    /// A strip 10 long and 4 wide: arcs bowed 1.6 (0.4 of 4) stand at 0, 1 .. 8, as one at 9 would
    /// reach 10.6. Each starts on the run, ends on the toe's line, and its middle is 1.6 on.
    #[test]
    fn arcs_stand_along_the_strip_between_the_runs_ends() {
        let marks = marks_along(RUN, TOES, 1.0, SeamLook::Arcs).unwrap();
        assert_eq!(marks.len(), 9);
        for (k, arc) in marks.iter().enumerate() {
            let x = k as f64;
            assert!(arc.start().dist(Vec2::new(x, 0.0)) < 1e-9, "{arc:?}");
            assert!(arc.end().dist(Vec2::new(x, 4.0)) < 1e-9, "{arc:?}");
            assert!(arc.mid().dist(Vec2::new(x + 1.6, 2.0)) < 1e-9, "{arc:?}");
        }
        // a stretch 1 long: one arc, bowed no further than its end
        let short = [Vec2::ZERO, Vec2::new(1.0, 0.0)];
        let marks = marks_along(short, TOES, 1.0, SeamLook::Arcs).unwrap();
        assert_eq!(marks.len(), 1);
        assert!(marks[0].mid().dist(Vec2::new(1.0, 2.0)) < 1e-9);
    }

    /// Lines √2 apart square to themselves meet the run every 2: from -2 (its half in the strip) to
    /// 8 (cut at the end), 6 of them, at 45 degrees and inside the strip.
    #[test]
    fn slanted_lines_fill_the_strip_and_are_cut_at_its_ends() {
        let marks = marks_along(RUN, TOES, SQRT_2, SeamLook::Slanted).unwrap();
        assert_eq!(marks.len(), 6);
        for line in &marks {
            let (a, b) = (line.start(), line.end());
            let d = b - a;
            assert!((d.x - d.y).abs() < 1e-9 && d.x > 0.0, "{line:?}");
            for p in [a, b] {
                assert!(p.x > -1e-9 && p.x < 10.0 + 1e-9, "{line:?}");
                assert!(p.y > -1e-9 && p.y < 4.0 + 1e-9, "{line:?}");
            }
        }
        assert!(marks[0].end().dist(Vec2::new(2.0, 4.0)) < 1e-9);
        assert!(marks[5].end().dist(Vec2::new(10.0, 2.0)) < 1e-9);
    }

    /// Both toes off the run, one to each side: the strip goes from one to the other. A run seen
    /// end on, a strip seen edge on and a run past any sheet have no marks.
    #[test]
    fn a_strip_goes_from_toe_to_toe_and_one_not_seen_has_no_marks() {
        let both = [Vec2::new(0.0, -1.0), Vec2::new(0.0, 3.0)];
        let marks = marks_along(RUN, both, 1.0, SeamLook::Arcs).unwrap();
        assert!(marks[0].start().dist(Vec2::new(0.0, -1.0)) < 1e-9);
        assert!(marks[0].end().dist(Vec2::new(0.0, 3.0)) < 1e-9);
        for (run, toes) in [
            ([Vec2::ZERO; 2], TOES),
            (RUN, [Vec2::ZERO, Vec2::new(3.0, 0.0)]),
            ([Vec2::ZERO, Vec2::new(1e9, 0.0)], TOES),
        ] {
            for look in [SeamLook::Arcs, SeamLook::Slanted] {
                assert_eq!(marks_along(run, toes, 1.0, look), None);
            }
        }
    }

    /// A corner with legs of 4 is 8 mm². A face 1 out over the 5.657 between its toes is an arc of
    /// radius (1 + 8) / 2 = 4.5, its segment 3.864 mm² more, or less where it goes in; the toes in
    /// either order. A face as deep as the corner (2.828) and a corner seen edge on have none.
    #[test]
    fn a_corners_section_has_the_area_of_its_legs_and_its_face() {
        let toes = [Vec2::new(4.0, 0.0), Vec2::new(0.0, 4.0)];
        for toes in [toes, [toes[1], toes[0]]] {
            for (rise, area) in [(0.0, 8.0), (1.0, 11.863_900), (-1.0, 4.136_100)] {
                let outline = corner_section(Vec2::ZERO, toes, rise).unwrap();
                let got: f64 = outline
                    .segs
                    .iter()
                    .map(crate::profile::Seg2Geom::area_term)
                    .sum();
                assert!((got - area).abs() < 1e-5, "{rise}: {got}");
            }
        }
        assert_eq!(corner_section(Vec2::ZERO, toes, -2.9), None);
        assert_eq!(corner_section(Vec2::ZERO, [toes[0]; 2], 0.0), None);
        let flat = [toes[0], Vec2::new(-4.0, 0.0)];
        assert_eq!(corner_section(Vec2::ZERO, flat, 0.0), None);
    }

    /// A straight strip 10 long and 4 wide in three pieces, either edge first, has the marks of the
    /// straight run. A quarter ring between radii 10 and 14 is 12 x π / 2 = 18.85 long: arcs bow 1.6,
    /// so they stand at 0 to 17, 18 of them, each from one radius to the other. Lines √2 apart run
    /// from -2 to 13 of them, 16. Seen edge on there are none.
    #[test]
    fn a_seam_that_turns_is_marked_along_its_middle() {
        for look in [SeamLook::Arcs, SeamLook::Slanted] {
            let straight = marks_along(RUN, TOES, 1.0, look).unwrap();
            for flip in [false, true] {
                let edges = [0.0, 3.0, 4.5, 10.0].map(|x| {
                    let [low, high] = [Vec2::new(x, 0.0), Vec2::new(x, 4.0)];
                    if flip {
                        [high, low]
                    } else {
                        [low, high]
                    }
                });
                let marks = marks_along_curve(&edges, 1.0, look).unwrap();
                assert_eq!(marks.len(), straight.len(), "{look:?} {flip}");
                for (a, b) in marks.iter().zip(&straight) {
                    let off = a.start().dist(b.start()).max(a.end().dist(b.end()));
                    assert!(off < 1e-9, "{look:?} {flip}: {a:?} {b:?}");
                }
            }
        }
        let ring: Vec<[Vec2; 2]> = (0..=90)
            .map(|k| f64::from(k).to_radians())
            .map(|t| [10.0, 14.0].map(|r| Vec2::new(r * det::cos(t), r * det::sin(t))))
            .collect();
        let arcs = marks_along_curve(&ring, 1.0, SeamLook::Arcs).unwrap();
        assert_eq!(arcs.len(), 18);
        for arc in &arcs {
            let mut ends = [arc.start().len(), arc.end().len()];
            ends.sort_by(f64::total_cmp);
            let off = (ends[0] - 10.0).abs().max((ends[1] - 14.0).abs());
            assert!(off < 1e-3, "{ends:?}");
        }
        let lines = marks_along_curve(&ring, 1.0, SeamLook::Slanted).unwrap();
        assert_eq!(lines.len(), 16);
        let edge_on = [0.0, 5.0, 10.0].map(|x| [Vec2::new(x, 0.0); 2]);
        assert_eq!(marks_along_curve(&edge_on, 1.0, SeamLook::Arcs), None);
        assert_eq!(marks_along_curve(&[], 1.0, SeamLook::Arcs), None);
    }

    /// The way along each face of a T from its corner, between a floor and a wall.
    #[test]
    fn a_faces_way_is_the_part_of_the_air_that_lies_in_it() {
        let air = Vec3::new(0.0, 0.6, 0.8);
        let up = Vec3::new(0.0, 0.0, 1.0);
        assert_eq!(along_face(air, up), Some(Vec3::new(0.0, 1.0, 0.0)));
        assert_eq!(along_face(up, up), None);
    }
}
