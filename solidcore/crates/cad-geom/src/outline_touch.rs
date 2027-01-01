//! Outlines at the points where they touch themselves or one another ([`corners_fit`],
//! [`just_inside`]), and how two curves run beside a touch ([`turns_off_line`],
//! [`turns_off_circle`], [`turns_back`]).

use std::f64::consts::TAU;

use cad_values::{Region2, Seg2, Vec2};

use crate::prelude::*;

/// How near (radians) two directions at a corner have to be for [`corners_fit`] to take them for
/// one: a little less than the kernel's 1e-6.
pub const ONE_DIRECTION: f64 = 0.8e-6;

/// Whether the outlines of `region` can be told apart at every point they pass twice, by their
/// directions alone; corners within `near` of each other are one such point. The region lies to the
/// left of each outline, so at such a point it takes up a sector from the way out to the way back,
/// and no two sectors overlap. Two curves that share a point a little beside their touch have
/// directions that cross there. The kernel lets the bends decide only between directions 1e-6 rad
/// apart; past that it can run one outline backwards, and an extrusion of an ellipse less the
/// circle touching it inside took the circle in, without a message (tangency-labs/solidcraft#43948).
///
/// A region of lines and arcs only, or with none, is not looked at.
#[must_use]
pub fn corners_fit(region: &Region2, near: f64) -> bool {
    let plain = |s: &Seg2| matches!(s, Seg2::Line { .. } | Seg2::Arc { .. });
    let segs = || region.loops().flat_map(|l| &l.segs);
    if segs().all(plain) || !segs().any(plain) {
        return true;
    }
    // Where each corner is, the direction it is left in, and its sector.
    let mut corners: Vec<(Vec2, f64, f64)> = region
        .loops()
        .flat_map(|l| l.segs.iter().zip(l.segs.iter().cycle().skip(1)))
        .map(|(a, b)| {
            let out = b.start_tangent().angle();
            let back = a.reversed().start_tangent().angle();
            let sector = (back - out).rem_euclid(TAU);
            let full = sector > TAU - ONE_DIRECTION;
            (b.start(), out, if full { 0.0 } else { sector })
        })
        .collect();
    corners.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
    corners.iter().enumerate().all(|(i, (p, out, sector))| {
        corners
            .iter()
            .skip(i + 1)
            .take_while(|(q, ..)| q.x - p.x <= near)
            .filter(|(q, ..)| p.dist(*q) <= near)
            .all(|(_, other_out, other)| {
                let turn = (other_out - out).rem_euclid(TAU);
                [turn - TAU, turn, turn + TAU]
                    .iter()
                    .any(|t| *t >= sector - ONE_DIRECTION && t + other <= TAU + ONE_DIRECTION)
            })
    })
}

/// A point for each side of `region`, `by` off the side's middle to the side the region lies on:
/// the left of its outlines.
#[must_use]
pub fn just_inside(region: &Region2, by: f64) -> Vec<Vec2> {
    region
        .loops()
        .flat_map(|l| &l.segs)
        .map(|s| {
            let way = s.derivative(0.5).normalized().unwrap_or(Vec2::ZERO);
            s.point_at(0.5) + way.perp() * by
        })
        .collect()
}

/// How far `seg` turns off the line through `line` at `t`, times its speed there: of either sign
/// beside a touch. Two points nearer each other than `least` count as that far apart.
#[must_use]
pub fn turns_off_line(seg: &Seg2, t: f64, line: [Vec2; 2], least: f64) -> f64 {
    let [a, b] = line;
    seg.derivative(t).cross(b - a) / a.dist(b).max(least)
}

/// [`turns_off_line`] for the circles about `center`, nowhere nearer it than `least`.
#[must_use]
pub fn turns_off_circle(seg: &Seg2, t: f64, center: Vec2, least: f64) -> f64 {
    let p = seg.point_at(t);
    seg.derivative(t).dot(p - center) / p.dist(center).max(least)
}

/// Whether `after` starts back the way `before` came, by more than a right angle.
#[must_use]
pub fn turns_back(before: &Seg2, after: &Seg2) -> bool {
    before.end_tangent().dot(after.start_tangent()) < 0.0
}

#[cfg(test)]
mod tests {
    use cad_values::Loop2;

    use super::*;

    fn line(a: (f64, f64), b: (f64, f64)) -> Seg2 {
        Seg2::Line {
            a: Vec2::new(a.0, a.1),
            b: Vec2::new(b.0, b.1),
        }
    }

    /// A counter-clockwise square of side 2 about the origin: each point lies 0.5 in from the
    /// middle of its side. A side square to the one before doesn't turn back; one that leans back
    /// over it does.
    #[test]
    fn a_squares_sides_and_corners_by_hand() {
        let at = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
        let segs: Vec<Seg2> = (0..4).map(|i| line(at[i], at[(i + 1) % 4])).collect();
        let square = Region2 {
            outer: Loop2 { segs },
            holes: Vec::new(),
        };
        let inside: Vec<(f64, f64)> = just_inside(&square, 0.5)
            .iter()
            .map(|p| (p.x, p.y))
            .collect();
        assert_eq!(inside, [(0.0, -0.5), (0.5, 0.0), (0.0, 0.5), (-0.5, 0.0)]);
        assert!(corners_fit(&square, 1e-5));

        let along = line((0.0, 0.0), (2.0, 0.0));
        assert!(!turns_back(&along, &line((2.0, 0.0), (2.0, 1.0))));
        assert!(turns_back(&along, &line((2.0, 0.0), (1.0, 0.1))));
    }

    /// The line from (0, 0) to (2, 0), of speed 2: off a line that rises 3 on 4 it turns by the
    /// sine 0.6, and off the circles about (1, 1) not at all at its middle, where it touches one.
    #[test]
    fn a_line_turns_off_a_line_and_a_circle_by_hand() {
        let seg = line((0.0, 0.0), (2.0, 0.0));
        let rising = [Vec2::new(0.0, 0.0), Vec2::new(4.0, 3.0)];
        assert!((turns_off_line(&seg, 0.5, rising, 1e-6) - 1.2).abs() < 1e-12);
        let center = Vec2::new(1.0, 1.0);
        assert!(turns_off_circle(&seg, 0.5, center, 1e-6).abs() < 1e-12);
        let away = turns_off_circle(&seg, 1.0, center, 1e-6);
        assert!((away - 2.0_f64.sqrt()).abs() < 1e-12, "{away}");
    }
}
