//! The face of one weld in a folded sheet's corner and up the open seam between its two walls, where the walls lean, the two bends
//! are not alike, or the gap between the walls grows wider: what [`crate::seam_bead`] draws for two like upright ones.
//!
//! Level slice by level slice: the two sheets' outsides meet in a crease. From there back along each wall the face lies as its
//! section says ([`SeamBead`]), as far as the walls' ends stand off the crease; round the higher bend the section is drawn in to
//! the point where both bends start, evenly, and level where that bend ends, so the face runs on up the seam without a kink.

use std::f64::consts::{PI, SQRT_2};

use crate::bezier::HPoint;
use crate::det::DetMath;
use crate::seam_bead::{Plan, SeamBead};
use crate::vector::{add, cross, dot, scaled, sub, unit};

type P3 = [f64; 3];

/// Two lengths nearer than this are one.
const SAME: f64 = 1.0e-6;

/// The face starts so far up from the point where both bends start (mm): under where the weld is cut off level.
const LOW: f64 = 0.001;

/// So much of the section is left at the foot, and evenly less up to where the higher bend ends. Drawn in to nothing, the toes on a square
/// bend's end would follow its edge all the way round, nearer to it at the foot than the kernel tells two lines apart.
const LEFT: f64 = 0.001;

/// Curves by which the face goes round a bend, each level with the next (within 1e-4 on a bend of 9).
const STEPS: u32 = 6;

/// A wall and the bend it stands on.
#[derive(Clone, Copy, Debug)]
pub struct LeanWall {
    /// The level way out of the box through it.
    pub out: P3,
    /// The level way along it into the corner.
    pub along: P3,
    /// Its bend's outside radius.
    pub radius: f64,
    /// How far that turns: a quarter turn is an upright wall.
    pub turn: f64,
}

impl LeanWall {
    /// How high over the base's outside its bend ends.
    #[must_use]
    pub fn joins(&self) -> f64 {
        self.radius * (1.0 - self.turn.det_cos())
    }

    /// How far out its outside lies `z` over the base's, and how much farther a millimetre higher.
    fn at(&self, z: f64) -> [f64; 2] {
        let lean = self.turn.det_cos() / self.turn.det_sin();
        if z < self.joins() {
            let out = (z * (2.0 * self.radius - z)).max(0.0).sqrt();
            [out, (self.radius - z) / out.max(SAME)]
        } else {
            let out = self.radius * self.turn.det_sin() + (z - self.joins()) * lean;
            [out, lean]
        }
    }
}

/// The two walls over one corner.
#[derive(Clone, Copy, Debug)]
pub struct LeanSeam {
    /// Where the lines cross that the bends start at, on the base's outside.
    foot: P3,
    up: P3,
    walls: [LeanWall; 2],
    /// Up along the seam.
    way: P3,
    /// In each wall square to the seam, into the corner, and how much of that is along the wall's level way.
    across: [P3; 2],
    share: [f64; 2],
}

/// The spline of a face: its degree, its knots and its points, across the seam and up it.
#[derive(Clone, Debug)]
pub struct LeanSurface {
    /// Across, and up.
    pub degree: [usize; 2],
    /// Across, and up.
    pub knots: [Vec<f64>; 2],
    /// Across first.
    pub net: Vec<HPoint>,
}

/// A solid along the seam by its faces.
#[derive(Clone, Debug)]
pub struct LeanRoom {
    /// Its sides, one from each point of its outline to the next.
    pub sides: Vec<LeanSurface>,
    /// The outlines of its two level ends.
    pub ends: [Vec<P3>; 2],
}

impl LeanSeam {
    /// Between `walls` over the corner whose bends start in lines that cross at `foot`; `None` where the two lie in one plane or run
    /// side by side.
    #[must_use]
    pub fn new(foot: P3, up: P3, walls: [LeanWall; 2]) -> Option<Self> {
        let faces = walls.map(|w| {
            let (sin, cos) = (w.turn.det_sin(), w.turn.det_cos());
            sub(scaled(w.out, sin), scaled(up, cos))
        });
        let way = unit(cross(faces[0], faces[1]))?;
        let way = if dot(way, up) < 0.0 {
            scaled(way, -1.0)
        } else {
            way
        };
        let square = |w: &LeanWall| unit(sub(w.along, scaled(way, dot(w.along, way))));
        let across = [square(&walls[0])?, square(&walls[1])?];
        let share = [
            dot(across[0], walls[0].along),
            dot(across[1], walls[1].along),
        ];
        let runs = [
            dot(walls[0].along, walls[1].out),
            dot(walls[1].along, walls[0].out),
        ];
        let sound = runs.iter().chain(&share).all(|x| *x > 1.0e-3) && dot(way, up) > 1.0e-3;
        sound.then_some(Self {
            foot,
            up,
            walls,
            way,
            across,
            share,
        })
    }

    /// How the walls stand to each other square to the seam.
    #[must_use]
    pub fn plan(&self) -> Plan {
        Plan::between(self.across[0], self.across[1])
    }

    /// How high the higher bend ends: from there on the face runs straight up the seam.
    #[must_use]
    pub fn joins(&self) -> f64 {
        self.walls[0].joins().max(self.walls[1].joins())
    }

    /// How far up the wall `k` from where its bend ends it is `top` high.
    #[must_use]
    pub fn up_the_wall(&self, k: usize, top: f64) -> f64 {
        self.walls
            .get(k)
            .map_or(0.0, |w| (top - w.joins()) / w.turn.det_sin())
    }

    /// Where the walls' outsides meet `z` over the base's, and the way on from there for each millimetre up.
    fn crease(&self, z: f64) -> [P3; 2] {
        let [p, q] = &self.walls;
        let ([out_p, on_p], [out_q, on_q]) = (p.at(z), q.at(z));
        // (along the one wall it goes as far as the other lies out)
        let (by_p, by_q) = (dot(p.along, q.out), dot(q.along, p.out));
        let level = |a: f64, b: f64| add(scaled(p.along, a / by_p), scaled(q.along, b / by_q));
        [
            add(self.foot, add(scaled(self.up, z), level(out_q, out_p))),
            add(self.up, level(on_q, on_p)),
        ]
    }

    /// How high the point `p` on the outside of the wall `k` lies, and how far off the seam, square to it.
    #[must_use]
    pub fn stands(&self, k: usize, p: P3) -> [f64; 2] {
        let [on, _] = self.crease(self.joins());
        let across = self.across.get(k).copied().unwrap_or_default();
        [dot(sub(p, self.foot), self.up), dot(sub(on, p), across)]
    }

    /// The wall whose bend ends higher, and the other one.
    fn higher(&self) -> [&LeanWall; 2] {
        let [p, q] = &self.walls;
        if p.joins() < q.joins() {
            [q, p]
        } else {
            [p, q]
        }
    }

    /// The way up along the seam, and the one square to it out of the box's inside between the walls, away from it into the corner.
    #[must_use]
    pub fn ways(&self) -> Option<[P3; 2]> {
        Some([self.way, unit(add(self.across[0], self.across[1]))?])
    }

    /// How long the seam is from where the higher bend ends to `top` high.
    #[must_use]
    pub fn up_the_seam(&self, top: f64) -> f64 {
        (top - self.joins()) / dot(self.way, self.up)
    }

    /// The point `z` high that lies `back` from the crease along both walls in a section drawn in as the face is ([`Self::surface`]).
    fn back(&self, z: f64, back: f64, wider: f64) -> P3 {
        let [high, _] = self.higher();
        let round = (1.0 - z / high.radius).clamp(-1.0, 1.0).det_acos() / high.turn;
        let drawn = (PI / 2.0 * round.min(1.0)).det_sin() * (1.0 + wider * (z - self.joins()));
        let ([on, _], [p, q], back) = (self.crease(z), &self.walls, back * drawn);
        let [by_p, by_q] = self.share;
        let ways = [(p, by_p), (q, by_q)].map(|(wall, share)| scaled(wall.along, back / share));
        sub(sub(on, ways[0]), ways[1])
    }

    /// A point `z` high close over the face under `bead` ([`Self::surface`]), a tenth of its width off it, but no farther than halfway to the
    /// crease, or to as far out as `out` over both walls' outsides.
    #[must_use]
    pub fn over(&self, bead: &SeamBead, corner: f64, wider: f64, [z, out]: [f64; 2]) -> P3 {
        let face = corner - bead.reach(0.0) / SQRT_2;
        let off = ((face + out) / 2.0).min(0.1 * (corner - bead.toe));
        self.back(z, face - off, wider)
    }

    /// The way down the middle of that face from `top` high to its foot: how far along it each point is, and the point.
    #[must_use]
    pub fn course(&self, bead: &SeamBead, corner: f64, wider: f64, top: f64) -> Vec<(f64, P3)> {
        const ROUND: u32 = 48;
        let [high, _] = self.higher();
        let face = corner - bead.reach(0.0) / SQRT_2;
        let mut last = (0.0, self.back(top, face, wider));
        let mut course = vec![last];
        for step in 0..=ROUND {
            let angle = high.turn * (1.0 - f64::from(step) / f64::from(ROUND));
            let at = self.back(high.radius * (1.0 - angle.det_cos()), face, wider);
            let on = sub(at, last.1);
            last = (last.0 + dot(on, on).sqrt(), at);
            course.push(last);
        }
        course
    }

    /// The way down the middle of that face from `top` high to where the higher bend ends, a straight line: as [`Self::course`] tells it.
    #[must_use]
    pub fn straight_course(
        &self,
        bead: &SeamBead,
        corner: f64,
        wider: f64,
        top: f64,
    ) -> Vec<(f64, P3)> {
        let face = corner - bead.reach(0.0) / SQRT_2;
        let [from, to] = [top, self.joins()].map(|z| self.back(z, face, wider));
        let way = sub(to, from);
        vec![(0.0, from), (dot(way, way).sqrt(), to)]
    }

    /// The face under `bead`, a section square to the seam whose sharp corner lies `corner` along both walls: from just over the foot
    /// to `top` high, the walls' ends as far off the seam as the section says where the higher bend ends and `wider` as much more a
    /// millimetre higher. It runs on a little past both toes.
    #[must_use]
    pub fn surface(&self, bead: &SeamBead, corner: f64, wider: f64, top: f64) -> LeanSurface {
        let (rows, up) = self.rows([LOW, 0.0], wider, top);
        let (degree, knots, section) = bead.section();
        let net = rows
            .iter()
            .flat_map(|row| {
                section
                    .iter()
                    .map(move |&point| self.placed(row, point, corner))
            })
            .collect();
        LeanSurface {
            degree: [degree, 3],
            knots: [knots, up],
            net,
        }
    }

    /// The solid whose section is `outline`, points as in a [`SeamBead`]'s section with its sharp corner at `corner`, carried and drawn in as
    /// the face is ([`Self::surface`]) from `low` to `top` high. Under the share `straight` of the higher bend's turn, where that is over
    /// 0, it runs on straight instead, as far as that bend's start.
    #[must_use]
    pub fn room(
        &self,
        outline: &[[f64; 2]],
        corner: f64,
        wider: f64,
        [low, straight]: [f64; 2],
        top: f64,
    ) -> LeanRoom {
        let (rows, up) = self.rows([low, straight], wider, top);
        let next = outline.iter().cycle().skip(1);
        let side = |(&[a, b], &[c, d]): (&[f64; 2], &[f64; 2])| LeanSurface {
            degree: [1, 3],
            knots: [vec![0.0, 0.0, 1.0, 1.0], up.clone()],
            net: rows
                .iter()
                .flat_map(|row| {
                    [[a, b, 1.0], [c, d, 1.0]].map(|point| self.placed(row, point, corner))
                })
                .collect(),
        };
        let end = |row: Option<&(P3, f64)>| {
            let on = |&[a, b]: &[f64; 2]| {
                let at = self.placed(row?, [a, b, 1.0], corner);
                Some([at.x, at.y, at.z])
            };
            outline.iter().filter_map(on).collect()
        };
        LeanRoom {
            sides: outline.iter().zip(next).map(side).collect(),
            ends: [end(rows.first()), end(rows.last())],
        }
    }

    /// The points of `outline`, a section `wide` times as large about its sharp corner, in the level slice `over` where the
    /// higher bend ends. Under it the seam is carried straight on.
    #[must_use]
    pub fn slice<const N: usize>(&self, outline: [[f64; 2]; N], over: f64, wide: f64) -> [P3; N] {
        let [on, way] = self.crease(self.joins());
        let row = (add(on, scaled(way, over)), wide);
        outline.map(|[a, b]| {
            let at = self.placed(&row, [a, b, 1.0], 0.0);
            [at.x, at.y, at.z]
        })
    }

    /// Where the section's point (along the one wall, along the other, its weight, both already times that) lies in the row of the crease's
    /// point and the share drawn.
    fn placed(&self, &(place, drawn): &(P3, f64), [a, b, w]: P3, corner: f64) -> HPoint {
        let [p, q] = &self.walls;
        let [by_p, by_q] = self.share;
        let [p, q] = [(p, by_p), (q, by_q)].map(|(wall, share)| scaled(wall.along, 1.0 / share));
        let back = add(scaled(p, a - corner * w), scaled(q, b - corner * w));
        let [x, y, z] = add(scaled(place, w), scaled(back, drawn));
        HPoint { x, y, z, w }
    }

    /// The control points up the crease from `from` to `top` high, each with how much of the section there is, and their knots.
    fn rows(&self, [from, straight]: [f64; 2], wider: f64, top: f64) -> (Vec<(P3, f64)>, Vec<f64>) {
        let [high, low] = self.higher();
        let (radius, turn, joins) = (high.radius, high.turn, high.joins());
        // round the higher bend by its angle, then straight on at the speed it ends with
        let angle = |z: f64| (1.0 - z / radius).clamp(-1.0, 1.0).det_acos();
        let speed = radius * turn.det_sin();
        let level = straight * turn;
        let left = if straight > 0.0 { 0.0 } else { LEFT };
        let mut stops = if straight > 0.0 {
            vec![0.0, level]
        } else {
            vec![angle(from)]
        };
        let other = low.joins();
        let between = other < joins - SAME && angle(other) > level + SAME;
        for to in [between.then(|| angle(other)), Some(turn)]
            .into_iter()
            .flatten()
        {
            let from = stops.last().copied().unwrap_or(0.0);
            stops.extend((1..=STEPS).map(|k| from + (to - from) * f64::from(k) / f64::from(STEPS)));
        }
        stops.push(turn + (top - joins).max(SAME) / speed);
        // at a stop: the crease and how much of the section there is, each with its speed
        let last = stops.len() - 1;
        let at = |i: usize, t: f64| {
            let round = i + 1 < last;
            let (z, up) = if round {
                (radius * (1.0 - t.det_cos()), radius * t.det_sin())
            } else {
                (joins + (t - turn) * speed, speed)
            };
            let quarter = PI / 2.0 * (t / turn).min(1.0);
            let (drawn, on) = if round {
                (
                    left + (1.0 - left) * quarter.det_sin(),
                    (1.0 - left) * PI / 2.0 / turn * quarter.det_cos(),
                )
            } else {
                (1.0, 0.0)
            };
            let more = 1.0 + wider * (z - joins);
            let [place, way] = self.crease(if round { z } else { z.max(joins) });
            (
                place,
                scaled(way, up),
                drawn * more,
                on * more + drawn * wider * up,
            )
        };
        // cubics from stop to stop, level with each other
        let mut rows: Vec<(P3, f64)> = Vec::new();
        for (i, &t) in stops.iter().enumerate() {
            let (place, way, drawn, on) = if i == 0 && straight > 0.0 {
                let (place, way, drawn, on) = at(1, level);
                (sub(place, scaled(way, level)), way, drawn - on * level, on)
            } else {
                at(i, t)
            };
            let mut row = |by: f64| rows.push((add(place, scaled(way, by)), drawn + on * by));
            // (none before the first, nor after the last)
            let third = |stop: Option<&f64>| stop.map_or(0.0, |stop| (stop - t) / 3.0);
            row(third(i.checked_sub(1).and_then(|before| stops.get(before))));
            row(third(stops.get(i + 1)));
        }
        let ends = |t: f64| std::iter::repeat_n(t, 4);
        let mut up = Vec::with_capacity(2 * stops.len() + 4);
        for (i, &t) in stops.iter().enumerate() {
            if i == 0 || i == last {
                up.extend(ends(t));
            } else {
                up.extend([t; 2]);
            }
        }
        (rows, up)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bezier::bezier_point;
    use crate::seam_bead::SeamFace;

    /// A seam over the corner of two walls square to each other in plan: out along -y and -x, their bends starting at y 0 and x 0.
    fn seam(bends: [(f64, f64); 2]) -> LeanSeam {
        let wall = |(radius, turn): (f64, f64), out: P3, along: P3| LeanWall {
            out,
            along,
            radius,
            turn: turn.to_radians(),
        };
        let walls = [
            wall(bends[0], [0.0, -1.0, 0.0], [-1.0, 0.0, 0.0]),
            wall(bends[1], [-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        ];
        LeanSeam::new([0.0; 3], [0.0, 0.0, 1.0], walls).unwrap()
    }

    /// Two like upright walls are what `seam_bead` draws: bends of 9, ends 4.14 from the sharp corner. The seam is upright, the walls
    /// square to each other, and at its top the flat face's middle lies at 9 - 2.07 = 6.93 on both axes. Walls 30
    /// degrees out: the angle between them square to the seam is 104.4775 degrees, its cosine -1/4, as SM11's; a bend of 9 ends 4.5 up,
    /// 7.7942 out.
    #[test]
    fn a_lean_seam_is_the_upright_one_where_nothing_leans_w962i() {
        let upright = seam([(9.0, 90.0); 2]);
        assert!(upright.plan().square() && (upright.joins() - 9.0).abs() < 1.0e-12);
        let bead = SeamBead {
            skin: 9.0,
            toe: 4.86,
            face: SeamFace::Hollow(0.0),
        };
        let face = upright.surface(&bead, 9.0, 0.0, 40.0);
        assert_eq!(face.net.len(), 2 * (face.knots[1].len() - 4));
        let top = curve_up(&face, 0.5).pop().unwrap();
        assert!(
            top[2] > 20.0 && (top[0] + 6.93).abs() < 1.0e-9 && (top[1] + 6.93).abs() < 1.0e-9,
            "{top:?}"
        );
        let out = seam([(9.0, 60.0); 2]);
        assert!(
            (out.plan().cos + 0.25).abs() < 1.0e-12,
            "{}",
            out.plan().cos
        );
        assert!((out.joins() - 4.5).abs() < 1.0e-12);
        let [on, _] = out.crease(4.5);
        assert!((on[0] + 7.794_229).abs() < 1.0e-6 && (on[0] - on[1]).abs() < 1.0e-12);
    }

    /// The toes lie on the walls' outsides all the way up, whatever leans and however unlike the bends are: bends of 9 and 13, and
    /// walls 30 degrees out over a gap that grows. Read where the face's own points lie, between two stops, to 0.002.
    #[test]
    fn a_lean_seam_s_toes_lie_on_both_walls_w962i() {
        for bends in [
            [(9.0, 60.0); 2],
            [(9.0, 90.0), (13.0, 90.0)],
            [(9.0, 60.0), (9.0, 90.0)],
        ] {
            let seam = seam(bends);
            let bead = SeamBead {
                skin: 20.0,
                toe: 16.0,
                face: SeamFace::Hollow(0.0),
            };
            let face = seam.surface(&bead, 20.0, 0.01, 35.0);
            // (the line runs on a tenth of its length past both toes)
            for (toe, k) in [(1.0 / 12.0, 1), (11.0 / 12.0, 0)] {
                for p in curve_up(&face, toe) {
                    let out = -[p[1], p[0]][k];
                    let want = seam.walls[k].at(p[2])[0];
                    let off = (out - want) * seam.walls[k].turn.det_sin().min(p[2] / 4.0);
                    assert!(
                        off.abs() < 2.0e-3,
                        "{bends:?}, wall {k}: {off} off at {p:?}"
                    );
                }
            }
        }
    }

    /// Over a flat face from 4.14 back on two like upright walls the seam's course is the upright one's: 31 up the seam and a quarter of an
    /// ellipse 9.8 out and 9 down, 14.77. A band from 1 under both outsides to 8 over them ends level, where the bends start and at its top, its
    /// sides on the toes; the flat's room runs on straight under a sixth of the turn, into the base: 5 (1 - cos 15 - 0.2618 sin 15) = -0.1684.
    #[test]
    fn a_lean_seam_s_course_and_rooms_w962j() {
        let upright = seam([(9.0, 90.0); 2]);
        let face = SeamFace::Hollow(0.0);
        let bead = SeamBead {
            skin: 9.0,
            toe: 4.86,
            face,
        };
        let course = upright.course(&bead, 9.0, 0.0, 40.0);
        let (long, foot) = course.last().copied().unwrap();
        assert!(
            (long - 45.77).abs() < 0.02 && dot(foot, foot) < 1.0e-12,
            "{long} to {foot:?}"
        );
        assert!((upright.up_the_seam(40.0) - 31.0).abs() < 1.0e-12);
        let band = [
            [4.86, 8.0],
            [4.86, 17.0],
            [17.0; 2],
            [17.0, 4.86],
            [8.0, 4.86],
            [8.0; 2],
        ];
        let room = upright.room(&band, 9.0, 0.0, [0.002, 0.0], 40.0);
        assert_eq!((room.sides.len(), room.ends[0].len()), (6, 6));
        let level = |end: &[P3], z: f64| end.iter().all(|p| (p[2] - z).abs() < 1.0e-9);
        assert!(
            level(&room.ends[0], 0.002) && level(&room.ends[1], 40.0),
            "{:?}",
            room.ends
        );
        // (the first wall looks out along -y and runs along -x)
        let [x, y, _] = room.ends[1][1];
        assert!(
            (x + 4.86).abs() < 1.0e-9 && (y + 17.0).abs() < 1.0e-9,
            "{x} {y}"
        );
        let inside = seam([(5.0, 90.0); 2]);
        let flat = inside.room(
            &[[0.0, 3.0], [3.0; 2], [3.0, 0.0]],
            3.0,
            0.0,
            [0.0, 1.0 / 6.0],
            40.0,
        );
        assert!(level(&flat.ends[0], -0.168_422_469), "{:?}", flat.ends[0]);
        // a slice twice as large, 31 over the bends' ends and 2 under them: 2 back from the sharp corner along the first wall
        for (over, z) in [(31.0, 40.0), (-2.0, 7.0)] {
            let [at] = upright.slice([[-1.0, 0.0]], over, 2.0);
            let off = sub(at, [-7.0, -9.0, z]);
            assert!(dot(off, off) < 1.0e-18, "{at:?}");
        }
    }

    /// Bends of 4, 90 and 60 degrees, the ends 4 off the seam: the side one's toe would lie on its end's edge, y 0, all the way round. A
    /// thousandth of the section left at the foot, it starts 4 x 0.001 x (1 - 0.02236) = 0.00391 past it, and is on it where the bend ends.
    #[test]
    fn a_lean_seam_s_toe_does_not_follow_a_bend_s_end_f112f() {
        let seam = seam([(4.0, 90.0), (4.0, 60.0)]);
        let bead = SeamBead {
            skin: 10.0,
            toe: 6.0,
            face: SeamFace::Hollow(0.0),
        };
        let net = seam.surface(&bead, 10.0, 0.0, 4.0 + 1.0e-3).net;
        // (the line runs on a tenth of its length past both toes)
        let toe = |row: &[HPoint]| {
            let on = |f: f64| row[0].y + (row[1].y - row[0].y) * f;
            on(1.0 / 12.0).max(on(11.0 / 12.0))
        };
        let (foot, top) = (toe(&net[..2]), toe(&net[net.len() - 2..]));
        assert!(
            (foot - 0.003_911).abs() < 1.0e-5 && top.abs() < 1.0e-9,
            "{foot} {top}"
        );
    }

    /// Over a round face 0.5 up on that corner the point lies close to the face, whose middle is 0.818 back from the crease: under the side
    /// wall's end, 2.309 up it, x / 2 - 0.866 (z - 4) over -2.309. Halfway to the far side of the metal laid on, 4.07 out, it was past that.
    #[test]
    fn a_point_over_a_lean_seam_s_face_lies_close_to_it_f112f() {
        let seam = seam([(4.0, 90.0), (4.0, 60.0)]);
        let turn = PI / 45.0;
        let bead = SeamBead::toed([10.0, 6.0 - turn], 6.0, [1.0, turn, 0.0015], Some(0.5));
        for z in [1.2, 3.6] {
            let [x, y, up] = seam.over(&bead, 10.0, 0.0, [z, 4.0 + turn]);
            let face = seam.back(z, 10.0 - bead.reach(0.0) / SQRT_2, 0.0);
            assert!(
                x < face[0] - 0.2 && y < face[1] - 0.2 && (up - z).abs() < 1.0e-12,
                "{x} {y} {up}, the face at {face:?}"
            );
            assert!(x / 2.0 - 0.866 * (z - 4.0) > -2.309 + 0.3, "{x} at {z}");
        }
    }

    /// The seam alone, 31 up: straight down the middle of its flat face. Its gap 1 % wider a millimetre, that middle, 2.07 back along both
    /// walls, goes 0.6417 farther back along each, 0.9075 in all: 31.0133 long.
    #[test]
    fn a_lean_seam_alone_has_a_straight_course_w962k() {
        let upright = seam([(9.0, 90.0); 2]);
        let bead = SeamBead {
            skin: 9.0,
            toe: 4.86,
            face: SeamFace::Hollow(0.0),
        };
        for (wider, want) in [(0.0, 31.0), (0.01, 31.013_28)] {
            let course = upright.straight_course(&bead, 9.0, wider, 40.0);
            let [(start, from), (long, to)] = course[..] else {
                panic!("{course:?}")
            };
            assert!(
                start.abs() < 1.0e-12 && (long - want).abs() < 1.0e-4,
                "{long} for {want}"
            );
            assert!(
                (from[2] - 40.0).abs() < 1.0e-9 && (to[2] - 9.0).abs() < 1.0e-9,
                "{from:?} to {to:?}"
            );
        }
    }

    /// Points up the face's curve at `u` across it, by its cubics from stop to stop.
    fn curve_up(face: &LeanSurface, u: f64) -> Vec<P3> {
        let wide = face.degree[0] + 1;
        let row: Vec<P3> = face
            .net
            .chunks(wide)
            .map(|row| bezier_point(row, u).project().unwrap().into())
            .collect();
        let stops: Vec<f64> = face.knots[1].chunks(2).skip(1).map(|two| two[0]).collect();
        let inner = &stops[..stops.len() - 1];
        // each stop's own point, between the two beside it by the lengths of its curves
        let mut points = vec![row[0]];
        for i in 1..inner.len() - 1 {
            let (a, b) = (row[2 * i], row[2 * i + 1]);
            let part = (inner[i] - inner[i - 1]) / (inner[i + 1] - inner[i - 1]);
            points.push(add(a, scaled(sub(b, a), part)));
        }
        points.push(row[row.len() - 1]);
        let mut all = Vec::new();
        for (i, two) in points.windows(2).enumerate() {
            let four = [two[0], row[2 * i + 1], row[2 * i + 2], two[1]];
            for step in 0..=4 {
                let t = f64::from(step) / 4.0;
                let s = 1.0 - t;
                let share = [s * s * s, 3.0 * s * s * t, 3.0 * s * t * t, t * t * t];
                let sum = four
                    .iter()
                    .zip(share)
                    .fold([0.0; 3], |sum, (p, k)| add(sum, scaled(*p, k)));
                all.push(sum);
            }
        }
        all
    }
}
