//! What a profile's outline becomes when every side of it moves by one distance: which drawn piece
//! each moved piece came from, and whether the moved loops still lie clear of each other.

use cad_values::{Loop2, Region2, Seg2, Vec2};

use crate::Aabb2;
use crate::prelude::*;
use crate::profile::regions_apart;

/// How far a moved free-form piece may lie from its exact offset (mm): the fits are far closer.
const FREE_FORM: f64 = 1e-3;

/// How far to the right of `piece`, as it runs, the piece `moved` lies along it: `None` when the
/// two are not one curve moved sideways. A line's and an arc's answer is exact to rounding and
/// holds for any part of the moved curve, run on past the piece's ends too; a free-form one is
/// read at the moved piece's middle.
fn right_of(piece: &Seg2, moved: &Seg2) -> Option<f64> {
    match (*piece, *moved) {
        (Seg2::Line { a, b }, Seg2::Line { a: c, b: d }) => {
            let along = (b - a).normalized()?;
            let (at_c, at_d) = ((c - a).cross(along), (d - a).cross(along));
            let scale = (b - a).len().max((d - c).len()).max(1.0);
            ((at_c - at_d).abs() <= 1e-9 * scale).then_some(0.5 * (at_c + at_d))
        }
        (
            Seg2::Arc {
                center,
                radius,
                sweep,
                ..
            },
            Seg2::Arc {
                center: c,
                radius: r,
                ..
            },
        ) => (center.dist(c) <= 1e-9 * radius.max(r).max(1.0)).then_some(if sweep > 0.0 {
            r - radius
        } else {
            radius - r
        }),
        (Seg2::Line { .. } | Seg2::Arc { .. }, _) | (_, Seg2::Line { .. } | Seg2::Arc { .. }) => {
            None
        }
        _ => {
            let middle = moved.mid();
            let at = piece.closest_param(middle);
            let away = middle - piece.point_at(at);
            let side = away.cross(piece.derivative(at));
            Some(away.len().copysign(side))
        }
    }
}

/// How far past its piece's end a side may run on to its corner, in multiples of the distance: a
/// mitre is cut off past four, and this leaves room beside it.
const PAST_END: f64 = 5.0;

/// The pieces of a drawn profile, every one moved `distance` to its right (to its left when
/// negative), ready to tell which of them each piece of the moved profile came from.
pub struct DrawnPieces<'a> {
    pieces: &'a [Seg2],
    /// Where the middle of what each piece became can lie.
    reach: Vec<Aabb2>,
    /// The lines that cut off a corner the move opens: from where one side was moved to, to where
    /// the next was.
    bevels: Vec<Seg2>,
    distance: f64,
}

impl<'a> DrawnPieces<'a> {
    /// `pieces` run loop after loop, each loop's in their order, with the material on their left.
    pub fn new(pieces: &'a [Seg2], distance: f64) -> DrawnPieces<'a> {
        let by = PAST_END * distance.abs() + FREE_FORM;
        let reach = pieces.iter().map(|s| s.bounds().inflated(by)).collect();
        DrawnPieces {
            pieces,
            reach,
            bevels: bevels(pieces, distance),
            distance,
        }
    }

    /// The pieces `moved` was moved from: those it is parallel to at the distance, on its side,
    /// and lies beside. That is one, or several drawn in one line that became one side; the
    /// nearest where it lies beside none, run on past its piece's end. Empty for a piece the move
    /// added: a line that cuts off a long corner has no source, also where it happens to lie in
    /// line with another side.
    pub fn sources(&self, moved: &Seg2) -> Vec<Seg2> {
        let away = self.distance.abs();
        let within = match moved {
            Seg2::Line { .. } | Seg2::Arc { .. } => 1e-7 * away.max(1.0),
            _ => FREE_FORM,
        };
        let (middle, bounds) = (moved.mid(), moved.bounds());
        let parallel: Vec<(&Seg2, f64)> = self
            .pieces
            .iter()
            .zip(&self.reach)
            .filter(|(_, reach)| reach.meets(&bounds))
            .filter(|(piece, _)| {
                right_of(piece, moved).is_some_and(|by| (by - self.distance).abs() <= within)
            })
            .map(|(piece, _)| (piece, piece.distance_to(middle)))
            .collect();
        let beside: Vec<Seg2> = parallel
            .iter()
            .filter(|(piece, off)| {
                *off <= away + within || moved.distance_to(piece.mid()) <= away + within
            })
            .map(|(piece, _)| **piece)
            .collect();
        if !beside.is_empty() || self.bevels.iter().any(|cut| lies_along(cut, moved)) {
            return beside;
        }
        let nearest = parallel.iter().min_by(|x, y| x.1.total_cmp(&y.1));
        nearest.map(|(piece, _)| **piece).into_iter().collect()
    }
}

/// Where a corner of the drawn loops opens as its two sides move `distance` to their right, the
/// line from the end of the one to the start of the next: what a corner too sharp for a mitre is
/// cut off by.
fn bevels(pieces: &[Seg2], distance: f64) -> Vec<Seg2> {
    let met = |a: &Seg2, b: &Seg2| a.end().dist(b.start()) <= 1e-9;
    let moved = |at: Vec2, along: Vec2| at - along.perp() * distance;
    let mut cuts = Vec::new();
    let mut first = pieces.first();
    for (i, piece) in pieces.iter().enumerate() {
        let next = pieces.get(i + 1).filter(|next| met(piece, next));
        let after = next.or_else(|| first.filter(|first| met(piece, first)));
        if next.is_none() {
            first = pieces.get(i + 1);
        }
        let Some(after) = after else { continue };
        let ways = (
            piece.derivative(1.0).normalized(),
            after.derivative(0.0).normalized(),
        );
        let (Some(u), Some(v)) = ways else { continue };
        if u.cross(v) * distance > 0.0 {
            let (a, b) = (moved(piece.end(), u), moved(after.start(), v));
            cuts.push(Seg2::Line { a, b });
        }
    }
    cuts
}

/// Whether the line `part` is `whole`, a line too, or a piece of it.
fn lies_along(whole: &Seg2, part: &Seg2) -> bool {
    let line = |s: &Seg2| matches!(s, Seg2::Line { .. });
    let on = |p: Vec2| whole.distance_to(p) <= 1e-7;
    line(part) && whole.start().dist(whole.end()) > 1e-6 && on(part.start()) && on(part.end())
}

/// Half the shorter side of the box round `region`. No point of it lies further than this from its
/// outline, so with every side moved further into the material nothing of it is left. 0 for a
/// region without an outline.
pub fn half_width(region: &Region2) -> f64 {
    let bounds = region.bounds();
    if bounds.is_empty() {
        return 0.0;
    }
    let size = bounds.max - bounds.min;
    0.5 * size.x.min(size.y)
}

/// Most halvings that find how far a region can shrink.
const FIT_STEPS: usize = 32;
/// The search for it ends within this (mm), half of the thousandth it is given to.
const FIT_WITHIN: f64 = 5e-4;

/// How far the sides of `region` can move into its material, up to `asked`, with something of it left
/// (mm, rounded down to a thousandth): `stays` tells whether something is once they moved so far.
///
/// No region outlasts [`half_width`], however much more was asked: searched for from there, the most
/// it can shrink is found to the same thousandth. Pinned by
/// `how_far_a_region_shrinks_does_not_depend_on_what_was_asked`.
pub fn most_shrink(region: &Region2, asked: f64, stays: impl Fn(f64) -> bool) -> f64 {
    let (mut most, mut too_much) = (0.0, asked.min(half_width(region) + FIT_WITHIN));
    for _ in 0..FIT_STEPS {
        if too_much - most <= FIT_WITHIN {
            break;
        }
        let by = 0.5 * (most + too_much);
        if stays(by) {
            most = by;
        } else {
            too_much = by;
        }
    }
    (most * 1e3).floor() / 1e3
}

/// Whether the loops `holes` all lie inside `outer`, more than `gap` from it and from each other,
/// so together they are the outline of one region as they stand. False when unsure.
pub fn apart_inside(outer: &Loop2, holes: &[Loop2], gap: f64) -> bool {
    let solid = |l: &Loop2| Region2 {
        outer: l.ccw(),
        holes: Vec::new(),
    };
    // A frame past every loop with `outer` as its hole: a loop apart from the frame is in that hole.
    let bounds = holes
        .iter()
        .fold(solid(outer).bounds(), |all, h| {
            all.union(&solid(h).bounds())
        })
        .inflated(1.0 + 10.0 * gap);
    let (lo, hi) = (bounds.min, bounds.max);
    let frame = Region2 {
        outer: Loop2::polygon(&[lo, Vec2::new(hi.x, lo.y), hi, Vec2::new(lo.x, hi.y)]),
        holes: vec![outer.ccw().reversed()],
    };
    let regions: Vec<Region2> = std::iter::once(frame)
        .chain(holes.iter().map(solid))
        .collect();
    regions_apart(&regions, gap)
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::*;

    fn line(a: [f64; 2], b: [f64; 2]) -> Seg2 {
        Seg2::Line {
            a: Vec2::new(a[0], a[1]),
            b: Vec2::new(b[0], b[1]),
        }
    }

    fn arc(radius: f64, sweep: f64) -> Seg2 {
        Seg2::Arc {
            center: Vec2::new(3.0, 1.0),
            radius,
            start: 0.5,
            sweep,
        }
    }

    /// How far a region can shrink is the same whatever was asked, and takes as many looks whether a
    /// tenth or a billion millimetres more was: a plate of 3000 by 40 mm, by what its width leaves
    /// and by less where something else is gone before. Less asked than it can take is all of it.
    #[test]
    fn how_far_a_region_shrinks_does_not_depend_on_what_was_asked() {
        let at = [[0.0, 0.0], [3000.0, 0.0], [3000.0, 40.0], [0.0, 40.0]];
        let plate = Region2 {
            outer: Loop2::polygon(&at.map(|[x, y]| Vec2::new(x, y))),
            holes: Vec::new(),
        };
        let looks = std::cell::Cell::new(0);
        for most in [20.0, 7.3] {
            for asked in [most + 0.1, 1e3, 9e8] {
                looks.set(0);
                let shrinks = most_shrink(&plate, asked, |by| {
                    looks.set(looks.get() + 1);
                    by < most
                });
                assert!(
                    (most - 2e-3..=most).contains(&shrinks),
                    "{asked} asked of {most}: {shrinks}"
                );
                assert!(looks.get() <= 16, "{asked} asked of {most}: {looks:?}");
            }
        }
        assert!((most_shrink(&plate, 3.0, |_| true) - 3.0).abs() < 2e-3);
    }

    /// Each moved piece finds the drawn one it lies beside, on the side the move goes: of two lines
    /// 4 mm apart, a line half way between them is the upper one's moved 2 mm to the right and the
    /// lower one's moved 2 mm to the left. Of two sides drawn in one line, the one it lies beside,
    /// and both when it runs along both. A side run on past its piece's end to a sharp corner is
    /// still that piece's. A cut-off corner and a line at another distance are nobody's.
    #[test]
    fn a_moved_piece_is_told_by_its_side_and_distance() {
        let drawn = [
            line([0.0, 0.0], [10.0, 0.0]),
            line([10.0, 0.0], [20.0, 0.0]),
            line([0.0, -4.0], [20.0, -4.0]),
            arc(5.0, 1.0),
            arc(5.0, -1.0),
        ];
        let of = |s: Seg2, d: f64| -> Vec<usize> {
            let found = DrawnPieces::new(&drawn, d).sources(&s);
            let at = |s: &Seg2| drawn.iter().position(|x| x == s);
            found.iter().filter_map(at).collect()
        };
        assert_eq!(of(line([1.0, -2.0], [9.0, -2.0]), 2.0), [0]);
        assert_eq!(of(line([12.0, -2.0], [19.0, -2.0]), 2.0), [1]);
        assert_eq!(of(line([0.0, -2.0], [20.0, -2.0]), 2.0), [0, 1]);
        assert_eq!(of(line([12.0, -2.0], [19.0, -2.0]), -2.0), [2]);
        assert_eq!(of(line([20.0, -6.0], [-7.0, -6.0]), 2.0), [2]);
        assert_eq!(of(line([-1.0, 2.0], [-7.0, 2.0]), -2.0), [0]);
        assert!(of(line([1.0, -2.0], [9.0, -2.1]), 2.0).is_empty());
        assert!(of(line([1.0, -2.5], [9.0, -2.5]), 2.0).is_empty());
        // Counter-clockwise, an arc's right is away from its centre; clockwise, towards it.
        assert_eq!(of(arc(5.5, 1.2), 0.5), [3]);
        assert_eq!(of(arc(4.5, 1.2), 0.5), [4]);
        assert!(of(arc(5.0, 1.2), 0.5).is_empty());
    }

    /// A needle 20 mm long and 2 mm wide at its foot, moved 2 mm out, has its point cut off by a line
    /// from (20.1, -2) to (20.1, 2). A side of another profile that moves onto the same line, 4 mm
    /// further up, does not lend it its curve; what that side itself runs on to keeps it.
    #[test]
    fn a_line_that_cuts_off_a_point_is_no_sides_even_in_line_with_one() {
        let (length, tilt) = (401.0_f64.sqrt(), 2.0 / 401.0_f64.sqrt());
        let (x, y) = (20.0 + tilt, 40.0 / length);
        let drawn = [
            line([0.0, -1.0], [20.0, 0.0]),
            line([20.0, 0.0], [0.0, 1.0]),
            line([0.0, 1.0], [0.0, -1.0]),
            line([x - 2.0, 6.0], [x - 2.0, 9.0]),
        ];
        let pieces = DrawnPieces::new(&drawn, 2.0);
        assert!(pieces.sources(&line([x, -y], [x, y])).is_empty());
        assert!(
            pieces.sources(&line([x, 0.5], [x, y])).is_empty(),
            "a piece of it"
        );
        assert_eq!(pieces.sources(&line([x, 4.0], [x, 5.0])), [drawn[3]]);
        assert_eq!(pieces.sources(&line([x, 6.0], [x, 9.0])), [drawn[3]]);
    }

    /// A free-form piece is told the same way, at its middle: a cubic whose controls all moved
    /// 0.3 mm down is an offset only where the curve runs level, as at the middle of this one.
    #[test]
    fn a_moved_free_form_piece_is_told_at_its_middle() {
        let cubic = |y: f64| Seg2::Cubic {
            p0: Vec2::new(0.0, y),
            p1: Vec2::new(2.0, y + 1.0),
            p2: Vec2::new(4.0, y + 1.0),
            p3: Vec2::new(6.0, y),
        };
        let drawn = [cubic(0.0), line([0.0, 0.0], [6.0, 0.0])];
        let of = |y: f64, d: f64| DrawnPieces::new(&drawn, d).sources(&cubic(y));
        assert_eq!(of(-0.3, 0.3), [drawn[0]]);
        assert_eq!(of(0.3, -0.3), [drawn[0]]);
        assert!(of(-0.3, -0.3).is_empty());
        assert!(of(-0.4, 0.3).is_empty());
    }

    /// The box is taken round the curves, not round their ends or controls, and its shorter side
    /// counts whichever way it runs: 3 for a 20 x 6 plate, lying or standing and far from the
    /// origin, with a hole or without; the radius for a circle; and half the height for a disc cut
    /// off by a chord, whose arc bulges past its ends.
    #[test]
    fn half_a_width_is_of_the_shorter_side_of_the_curves() {
        let of = |outer: Loop2, holes: Vec<Loop2>| half_width(&Region2 { outer, holes });
        let plate = |x: f64, y: f64, w: f64, h: f64| {
            let corners = [(x, y), (x + w, y), (x + w, y + h), (x, y + h)];
            Loop2::polygon(&corners.map(|(x, y)| Vec2::new(x, y)))
        };
        let near = |got: f64, want: f64| assert!((got - want).abs() < 1e-9, "{got} for {want}");
        near(of(plate(0.0, 0.0, 20.0, 6.0), Vec::new()), 3.0);
        near(of(plate(-900.0, 5000.0, 6.0, 20.0), Vec::new()), 3.0);
        let hole = Loop2::circle(Vec2::new(10.0, 3.0), 1.0).reversed();
        near(of(plate(0.0, 0.0, 20.0, 6.0), vec![hole]), 3.0);
        let round = Loop2::circle(Vec2::new(7.0, -2.0), 5.0);
        near(of(round, Vec::new()), 5.0);
        // The part of a circle of radius 5 above the line 3 below its centre: 10 wide, 8 high.
        let below = crate::det::asin(0.6);
        let (from, sweep) = (-below, PI + 2.0 * below);
        let cap = Seg2::Arc {
            center: Vec2::new(0.0, 0.0),
            radius: 5.0,
            start: from,
            sweep,
        };
        let chord = Seg2::Line {
            a: cap.end(),
            b: cap.start(),
        };
        let segs = vec![cap, chord];
        near(of(Loop2 { segs }, Vec::new()), 4.0);
        near(of(Loop2::default(), Vec::new()), 0.0);
    }

    /// Holes inside the outline and clear of each other pass; one that crosses the outline, lies
    /// outside it, holds another or comes within the gap does not.
    #[test]
    fn holes_are_clear_only_inside_and_apart() {
        let outer = Loop2::circle(Vec2::new(0.0, 0.0), 10.0);
        let hole = |x: f64, r: f64| Loop2::circle(Vec2::new(x, 0.0), r).reversed();
        let clear = |holes: &[Loop2]| apart_inside(&outer, holes, 1e-3);
        assert!(clear(&[]));
        assert!(clear(&[hole(-4.0, 3.0), hole(4.0, 3.0)]));
        assert!(!clear(&[hole(8.0, 3.0)]), "crosses the outline");
        assert!(!clear(&[hole(20.0, 3.0)]), "outside");
        assert!(
            !clear(&[hole(0.0, 5.0), hole(0.0, 2.0)]),
            "one in the other"
        );
        assert!(!clear(&[hole(-3.0, 3.0), hole(3.0005, 3.0)]), "touching");
    }
}
