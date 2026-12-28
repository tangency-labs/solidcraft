//! The corner a strip of triangular section turns round the end of a bent sheet that lies on a floor: from the
//! sheet's flat end face, which it runs along, to the outside of the bend, which it runs under. The two runs may
//! be of different sizes, so its section grows from the one's to the other's. Seen from the point the bend starts
//! at, at the sheet's end: `out` of the end face, `along` the floor square to the bend's axis, and up.

use cad_values::{Seg2, Vec2};

use crate::circle_points::arc_round;
use crate::det::DetMath;
use crate::prelude::*;

/// A bow no higher or deeper than this (mm) is a straight face.
const STRAIGHT: f64 = 1.0e-6;

/// The section of a run where it ends: x the way out from the corner's point along the floor, y up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndSection {
    /// Where its face meets the floor.
    pub toe: Vec2,
    /// Where its face meets the sheet.
    pub top: Vec2,
    /// How far the face bows out over the line between the two; below 0 it is hollow.
    pub bow: f64,
}

impl EndSection {
    /// A place as far out over the face's middle as the face is wide, the unit way back from there, and that
    /// distance: the face itself lies the distance less its bow away. `None` where the face has no width.
    #[must_use]
    pub fn over(&self) -> Option<(Vec2, Vec2, f64)> {
        let back = (self.top - self.toe).normalized()?.perp();
        let wide = self.toe.dist(self.top);
        Some((self.toe.lerp(self.top, 0.5) - back * wide, back, wide))
    }
}

/// The corner itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BendEnd {
    /// The bend's outside radius, and its inside one.
    pub radii: [f64; 2],
    /// The end of the run along the sheet's end face, x out of that face: its top at x 0.
    pub flat: EndSection,
    /// The end of the run under the bend, x along the floor.
    pub round: EndSection,
}

/// One section of the corner, in an upright plane.
#[derive(Clone, Debug, PartialEq)]
pub struct CornerSection {
    /// How far along from the corner's point the section's own corner lies, on the sheet's end face.
    pub back: f64,
    /// The unit way its floor runs from there: x out of the end face, y along.
    pub way: Vec2,
    /// Its outline in that plane, from its corner: x that way, y up.
    pub outline: Vec<Seg2>,
}

impl BendEnd {
    /// The section `turn` (0 to 1) of the way round: the flat run's own at 0, at 1 the round run's face over the
    /// whole height under its top. The floor's edge is a quarter of an ellipse, square to both ends as the runs'
    /// own edges are. `None` where a run has no reach there.
    #[must_use]
    pub fn at(&self, turn: f64) -> Option<CornerSection> {
        let angle = turn.clamp(0.0, 1.0) * std::f64::consts::FRAC_PI_2;
        let (sin, cos) = if turn >= 1.0 {
            (1.0, 0.0)
        } else {
            (angle.det_sin(), angle.det_cos())
        };
        let back = self.round.top.x * sin;
        let along = self.round.toe.x - self.round.top.x;
        let reach = Vec2::new(self.flat.toe.x * cos, along * sin);
        let way = reach.normalized()?;
        let corner = Vec2::new(0.0, 0.0);
        let toe = Vec2::new(reach.length(), 0.0);
        let top = Vec2::new(0.0, self.up(back));
        let bow = self.flat.bow + (self.round.bow - self.flat.bow) * sin * sin;
        let middle = toe.lerp(top, 0.5);
        let face = if bow > STRAIGHT {
            arc_round(toe, top, middle, bow)?
        } else if bow < -STRAIGHT {
            arc_round(top, toe, middle, -bow)?.reversed()
        } else {
            Seg2::Line { a: toe, b: top }
        };
        Some(CornerSection {
            back,
            way,
            outline: vec![
                Seg2::Line { a: corner, b: toe },
                face,
                Seg2::Line { a: top, b: corner },
            ],
        })
    }

    /// How high the corner lies on the sheet's end face `along` from its point: a string pulled tight from the flat
    /// run's top to the round run's, round the bend's inside, over which that face has no metal.
    #[must_use]
    pub fn up(&self, along: f64) -> f64 {
        let [radius, inside] = self.radii;
        let centre = Vec2::new(0.0, radius);
        let (start, end) = (Vec2::new(0.0, self.flat.top.y), self.round.top);
        // the angle between the ways from the centre to `p` and to where a line from `p` touches the inside
        let touch = |p: Vec2| (inside / p.dist(centre)).clamp(-1.0, 1.0).det_acos();
        let first = touch(start);
        let last = end.x.det_atan2(radius - end.y) - touch(end);
        let on = |angle: f64| centre + Vec2::new(angle.det_sin(), -angle.det_cos()) * inside;
        let line = |p: Vec2, q: Vec2| p.y + (q.y - p.y) * (along - p.x) / (q.x - p.x);
        if first >= last {
            return line(start, end);
        }
        let (leaves, meets) = (on(first), on(last));
        if along < leaves.x {
            line(start, leaves)
        } else if along <= meets.x {
            radius - (inside * inside - along * along).max(0.0).sqrt()
        } else {
            line(meets, end)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corner(flat: [f64; 2], round: [Vec2; 2], bows: [f64; 2]) -> BendEnd {
        BendEnd {
            radii: [4.0, 2.0],
            flat: EndSection {
                toe: Vec2::new(flat[0], 0.0),
                top: Vec2::new(0.0, flat[1]),
                bow: bows[0],
            },
            round: EndSection {
                toe: round[0],
                top: round[1],
                bow: bows[1],
            },
        }
    }

    /// A sheet of 2 with a bend of 4 outside, 2 inside: 2 x 2 along its end, legs of 4.2426 from under the bend's
    /// side (4 along), so up its wall. The string from (0, 2) to (4, 4.2426) leaves the inside 33.4106° round, at
    /// (1.1013, 2.3305): the wall's end is 4.0073 from the centre at (0, 4), 93.4712° round, less
    /// acos(2 / 4.0073) = 60.0606°. Halfway, 4 sin 45° = 2.8284 along, it is 2.3305 + 1.7271 tan 33.4106° =
    /// 3.4698 up, and the floor runs 2 cos 45° out and 4.2426 sin 45° = 3 along from there.
    #[test]
    fn the_section_grows_from_the_one_run_s_to_the_other_s() {
        let leg = 18.0_f64.sqrt();
        let round = [Vec2::new(4.0 + leg, 0.0), Vec2::new(4.0, leg)];
        let corner = corner([2.0, 2.0], round, [0.0; 2]);
        // (how far round, then along, the way out and along, how long and how high)
        let wanted = [
            [0.0, 0.0, 1.0, 0.0, 2.0, 2.0],
            [0.5, 2.8284, 0.4264, 0.9045, 3.3166, 3.4698],
            [1.0, 4.0, 0.0, 1.0, leg, leg],
        ];
        for [turn, want @ ..] in wanted {
            let at = corner.at(turn).expect("a section");
            let (long, up) = (at.outline[0].end().x, at.outline[1].end().y);
            let got = [at.back, at.way.x, at.way.y, long, up];
            let near = got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1.0e-4);
            assert!(near, "{turn}: {got:?} for {want:?}");
        }
        // on the sheet's end face all the way: never nearer the centre than the inside
        for k in 0..=100 {
            let along = 0.04 * f64::from(k);
            let on = Vec2::new(along, corner.up(along));
            assert!(on.dist(Vec2::new(0.0, 4.0)) >= 2.0 - 1.0e-9, "{along}");
        }
    }

    /// Runs of one height, 1.5, whose tops the inside is clear of (2.5 under the centre): level all the way. The
    /// bow goes over too: 0.5 and 1 give 0.75 halfway, which is where a ray from over the face finds it.
    #[test]
    fn runs_of_one_height_stay_level_and_their_bows_go_over() {
        let top = Vec2::new(9.75_f64.sqrt(), 1.5);
        for sign in [1.0, -1.0] {
            let corner = corner([1.5, 1.5], [Vec2::new(5.5, 0.0), top], [0.5 * sign, sign]);
            for k in 0..=10 {
                assert!((corner.up(top.x * f64::from(k) / 10.0) - 1.5).abs() < 1.0e-9);
            }
            let at = corner.at(0.5).expect("a section");
            let Seg2::Arc { center, radius, .. } = at.outline[1] else {
                panic!("{:?}", at.outline)
            };
            let face = EndSection {
                toe: at.outline[0].end(),
                top: at.outline[2].start(),
                bow: 0.0,
            };
            let (over, back, wide) = face.over().expect("a face");
            let on = over + back * (wide - 0.75 * sign);
            assert!((on.dist(center) - radius).abs() < 1.0e-9, "{sign}: {on:?}");
        }
    }
}
