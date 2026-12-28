//! The corner a strip of triangular section turns round the end of a bent sheet that lies on a floor: from the
//! sheet's flat end face, which it runs along, to the outside of the bend, which it runs under. The two runs may
//! be of different sizes, so its section grows from the one's to the other's. Seen from the point the bend starts
//! at, at the sheet's end: `out` of the end face, `along` the floor square to the bend's axis, and up.
//! And the corner between two such runs where the sheet's own corner is cut out ([`ReliefCorner`]).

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

    /// The end of a run of section `outline` whose face goes from `toe` to `top`. `side`: 1 where the section's own x
    /// is the way out, -1 where that is the other way. `None` where its face is not one line or arc.
    #[must_use]
    pub fn of(outline: &[Seg2], [toe, top]: [Vec2; 2], side: f64) -> Option<Self> {
        let near = |p: Vec2, q: Vec2| p.dist(q) < 1.0e-3;
        let face = outline.iter().find(|seg| {
            let (a, b) = (seg.start(), seg.end());
            (near(a, toe) && near(b, top)) || (near(a, top) && near(b, toe))
        })?;
        let out = |p: Vec2| Vec2::new(side * p.x, p.y);
        let flat = EndSection {
            toe: out(toe),
            top: out(top),
            bow: 0.0,
        };
        let (over, back, wide) = flat.over()?;
        Some(EndSection {
            bow: wide - (out(face.mid()) - over).dot(back),
            ..flat
        })
    }

    /// [`EndSection::of`] of a face in equal parts, from the floor up: the one line or arc, or its two halves.
    #[must_use]
    pub fn parts(outline: &[Seg2], [toe, top]: [Vec2; 2], side: f64) -> Option<Vec<Self>> {
        if let Some(whole) = Self::of(outline, [toe, top], side) {
            return Some(vec![whole]);
        }
        let middle = toe.lerp(top, 0.5);
        let half = |ends| Self::of(outline, ends, side);
        Some(vec![half([toe, middle])?, half([middle, top])?])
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
        let (sin, cos) = quarter(turn);
        let back = self.round.top.x * sin;
        let along = self.round.toe.x - self.round.top.x;
        let reach = Vec2::new(self.flat.toe.x * cos, along * sin);
        let way = reach.normalized()?;
        let corner = Vec2::new(0.0, 0.0);
        let toe = Vec2::new(reach.length(), 0.0);
        let top = Vec2::new(0.0, self.up(back));
        let bow = self.flat.bow + (self.round.bow - self.flat.bow) * sin * sin;
        let face = bowed(toe, top, bow)?;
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

/// The sine and cosine of `turn` (0 to 1) of a quarter turn.
fn quarter(turn: f64) -> (f64, f64) {
    if turn >= 1.0 {
        return (1.0, 0.0);
    }
    let angle = turn.max(0.0) * std::f64::consts::FRAC_PI_2;
    (angle.det_sin(), angle.det_cos())
}

/// The face from `toe` to `top` that bows out by `bow`.
fn bowed(toe: Vec2, top: Vec2, bow: f64) -> Option<Seg2> {
    let middle = toe.lerp(top, 0.5);
    if bow > STRAIGHT {
        arc_round(toe, top, middle, bow)
    } else if bow < -STRAIGHT {
        Some(arc_round(top, toe, middle, -bow)?.reversed())
    } else {
        Some(Seg2::Line { a: toe, b: top })
    }
}

/// The corner between two runs under bends square to each other, whose sheet is cut out there. Seen from the point
/// the lines meet in that the bends start at.
#[derive(Clone, Debug, PartialEq)]
pub struct ReliefCorner {
    /// The runs' ends there, x out from the bend's line, each face in its parts ([`EndSection::parts`]).
    pub runs: [Vec<EndSection>; 2],
    /// How far out the corner starts on the floor at each run, less than the run itself does: its section has a
    /// straight back from there to the run's top, over the bend's round, and so covers the run's whole end.
    pub starts: [f64; 2],
}

impl ReliefCorner {
    /// The section `turn` (0 to 1) of the way round, from the first run's to the second's. The floor's edge is a
    /// quarter of an ellipse: square to both ends as the runs' own edges are, and nowhere farther out than either.
    /// `None` where a run has no reach there, and for faces of unlike parts.
    #[must_use]
    pub fn at(&self, turn: f64) -> Option<CornerSection> {
        let (sin, cos) = quarter(turn);
        let [first, second] = &self.runs;
        if first.len() != second.len() {
            return None;
        }
        let (toes, tops) = (
            [first.first()?.toe, second.first()?.toe],
            [first.last()?.top, second.last()?.top],
        );
        let over = |a: f64, b: f64| a + (b - a) * sin * sin;
        let reach = Vec2::new(toes[0].x * cos, toes[1].x * sin);
        let way = reach.normalized()?;
        let long = reach.length();
        let place = |[p, q]: [Vec2; 2]| {
            let out = long * over(p.x / toes[0].x, q.x / toes[1].x);
            Vec2::new(out, over(p.y, q.y))
        };
        let start = place(self.starts.map(|out| Vec2::new(out, 0.0)));
        let mut outline = vec![Seg2::Line {
            a: start,
            b: place(toes),
        }];
        for (p, q) in first.iter().zip(second) {
            let (toe, top) = (place([p.toe, q.toe]), place([p.top, q.top]));
            outline.push(bowed(toe, top, over(p.bow, q.bow))?);
        }
        outline.push(Seg2::Line {
            a: place(tops),
            b: start,
        });
        Some(CornerSection {
            back: 0.0,
            way,
            outline,
        })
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

    /// Bends of 4 with legs of 3 √2 = 4.2426 and of 3: toes 8.2426 and 7 out, tops at (4, 4.2426) up the wall and at
    /// (√(16 - 1), 3) on the round. Halfway the toe is at (8.2426, 7) cos 45° = (5.8284, 4.9497), 7.6466 off; the
    /// top is halfway up, 3.6213, and (4 / 8.2426 + 3.8730 / 7) / 2 = 0.51928 of 7.6466 = 3.9707 out; the start
    /// (0.2 / 8.2426 + 0.2 / 7) / 2 of it = 0.2020.
    #[test]
    fn a_relief_corner_grows_from_the_one_run_s_section_to_the_other_s() {
        let leg = 18.0_f64.sqrt();
        let run = |leg: f64, top: f64| EndSection {
            toe: Vec2::new(4.0 + leg, 0.0),
            top: Vec2::new(top, leg),
            bow: 0.0,
        };
        let corner = ReliefCorner {
            runs: [vec![run(leg, 4.0)], vec![run(3.0, 15.0_f64.sqrt())]],
            starts: [0.2; 2],
        };
        // (how far round, then the way out to each side, where the section starts and ends, and its top)
        let wanted = [
            [0.0, 1.0, 0.0, 0.2, 4.0 + leg, 4.0, leg],
            [0.5, 0.7622, 0.6473, 0.2020, 7.6466, 3.9707, 3.6213],
            [1.0, 0.0, 1.0, 0.2, 7.0, 15.0_f64.sqrt(), 3.0],
        ];
        for [turn, want @ ..] in wanted {
            let at = corner.at(turn).expect("a section");
            let (floor, top) = (&at.outline[0], at.outline[1].end());
            let got = [
                at.way.x,
                at.way.y,
                floor.start().x,
                floor.end().x,
                top.x,
                top.y,
            ];
            let near = got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1.0e-4);
            assert!(near, "{turn}: {got:?} for {want:?}");
        }
        // never past the narrower floor's edge
        for k in 0..=100 {
            let at = corner.at(0.01 * f64::from(k)).expect("a section");
            assert!(at.way.y * at.outline[0].end().x <= 7.0 + 1.0e-9, "{k}");
        }
    }

    /// A face from (7, 0) to (4, 3) that bows out by 0.5, on either side: read back so. In two halves it is two parts,
    /// and there is no corner from one part to two.
    #[test]
    fn a_run_s_end_is_read_off_its_section() {
        let (toe, top) = (Vec2::new(7.0, 0.0), Vec2::new(4.0, 3.0));
        let face = arc_round(toe, top, toe.lerp(top, 0.5), 0.5).expect("an arc");
        let end = EndSection::of(&[face], [toe, top], 1.0).expect("one face");
        assert!(
            (end.bow - 0.5).abs() < 1.0e-9 && end.toe == toe && end.top == top,
            "{end:?}"
        );
        let turned = |p: Vec2| Vec2::new(-p.x, p.y);
        let other =
            arc_round(turned(top), turned(toe), turned(toe.lerp(top, 0.5)), 0.5).expect("an arc");
        let end = EndSection::of(&[other], [turned(toe), turned(top)], -1.0).expect("one face");
        assert!(
            (end.bow - 0.5).abs() < 1.0e-9 && end.toe == toe && end.top == top,
            "{end:?}"
        );
        let half = toe.lerp(top, 0.5);
        let two = [
            Seg2::Line { a: toe, b: half },
            Seg2::Line { a: half, b: top },
        ];
        assert_eq!(EndSection::of(&two, [toe, top], 1.0), None);
        let one = EndSection::parts(&[face], [toe, top], 1.0).expect("one face");
        let halves = EndSection::parts(&two, [toe, top], 1.0).expect("two halves");
        assert_eq!((one.len(), halves.len(), halves[1].toe), (1, 2, half));
        let corner = |runs| ReliefCorner {
            runs,
            starts: [0.2; 2],
        };
        assert!(corner([one, halves.clone()]).at(0.5).is_none());
        let at = corner([halves.clone(), halves]).at(0.5).expect("a section");
        assert_eq!(at.outline.len(), 4);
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
