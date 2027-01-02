//! A section carried all the way round the foot of a post that stands on a floor, its walls upright
//! or leaning, its corners sharp or round: the maths of the closed ring it makes, on plain numbers.
//!
//! The section lies between the wall and the floor. In its own plane, square to the foot's edge, a
//! point is `[out, up]`: how far out over the floor from the foot and how far up from the floor
//! ([`Section`]). Its skin is a row of nodes from the toe on the floor to the toe on the wall, as
//! many in every section of one ring, so that the ring is a set of rails through them: straight
//! along a side, and round a corner curves that leave each side along it.
//!
//! - Round a rounded corner ([`Bend`]) the wall turns from one side's lean to the next, and the
//!   section is taken afresh at each angle.
//! - Round a sharp corner ([`Corner`]) the straight lines from toe to toe make a cone: from the
//!   conic on the floor that both sides' toe lines touch, to the tip where the two sides' skins
//!   meet on the higher side's toe line. The nodes keep their places by those lines, their heights
//!   over them carried from the one side's to the other's.
//!
//! Round a foot whose walls all stand upright one section runs all the way: [`outline`] is that
//! section itself, no nodes of it, and a [`Piece`] how it goes along each side and turns round each
//! corner about the corner's own upright edge, a surface of revolution whatever angle the two sides
//! make. A leaning wall has no such axis (its toe on the floor turns about no line its toe on the
//! wall turns about).
//!
//! Round such a foot the section is carried from one [`Place`] to the next ([`skin_between`]): each
//! place where two of its curves' tangents meet runs on a rail, straight along a side and a conic
//! round a corner, that leaves every section square to it. The faces are the rational patches those
//! rails span, tangent to the parts, to each other and to the next piece's. Between two sections a
//! corner's skin can come nearer to the foot than either: its rails out over the floor then reach
//! further, up to the point their two ways meet at, until the throat and the leg on the floor are the
//! smaller of the two sections'.

use cad_values::{Loop2, Region2, Seg2, Vec2, Vec3};

use crate::bezier::{HPoint, SpaceBezier, bezier_point};
use crate::det::DetMath;
use crate::profile::{Seg2Geom as _, binom};
use crate::vector::{add, cross, dot, length, scaled, sub, unit};

type P2 = [f64; 2];
type P3 = [f64; 3];

/// Strips an arched skin is laid in, from toe to toe.
const STRIPS: usize = 6;
/// Pieces a toe's run-out is laid in.
const RUN_OUT: usize = 3;
/// The least angle (radians, 4 degrees) the skin makes with the wall and with the floor.
const LEAST: f64 = 0.069_813_170_079_773_18;
/// Where the last node before a sharp corner's tip lies on a flat skin, from toe to toe.
const NEAR_TIP: f64 = 0.9;
/// The most of the skin's width one toe's run-out takes.
const MOST_RUN_OUT: f64 = 0.4;
/// How far (a sine) a wall that is upright leans, by rounding alone.
const UPRIGHT: f64 = 1e-9;

fn add2(a: P2, b: P2) -> P2 {
    [a[0] + b[0], a[1] + b[1]]
}

fn sub2(a: P2, b: P2) -> P2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn scaled2(a: P2, k: f64) -> P2 {
    [a[0] * k, a[1] * k]
}

fn dot2(a: P2, b: P2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn cross2(a: P2, b: P2) -> f64 {
    a[0] * b[1] - a[1] * b[0]
}

fn length2(a: P2) -> f64 {
    dot2(a, a).sqrt()
}

fn unit2(a: P2) -> Option<P2> {
    let len = length2(a);
    (len > 1e-12).then(|| scaled2(a, 1.0 / len))
}

/// The point `t` of the way from `a` to `b`.
#[must_use]
pub fn between(a: P3, b: P3, t: f64) -> P3 {
    add(a, scaled(sub(b, a), t))
}

/// `v` turned by `angle` about the unit `axis` (right hand).
#[must_use]
pub fn turned(v: P3, axis: P3, angle: f64) -> P3 {
    let (sin, cos) = (angle.det_sin(), angle.det_cos());
    add(
        add(scaled(v, cos), scaled(cross(axis, v), sin)),
        scaled(axis, dot(axis, v) * (1.0 - cos)),
    )
}

/// `v` less what of it runs along the unit `up`.
fn level(v: P3, up: P3) -> P3 {
    sub(v, scaled(up, dot(v, up)))
}

/// What the skin of a ring's sections is like.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    /// How high the skin arches over the line from toe to toe (negative: dips under it).
    pub bow: f64,
    /// How far each toe runs out over its part, tangent to it.
    pub run_out: Option<f64>,
    /// Whether the ring goes round a sharp corner.
    pub tip: bool,
}

impl Shape {
    /// Whether the skin is one straight line in every section.
    #[must_use]
    pub fn is_straight(&self) -> bool {
        self.bow == 0.0 && self.run_out.is_none()
    }
}

/// A section of the ring: see the module's notes.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// How far out the toe on the floor lies, on the floor.
    pub foot: f64,
    /// The toe on the wall.
    pub top: P2,
    /// The skin from the floor (or from under it) to the wall.
    pub nodes: Vec<P2>,
}

/// The arc of less than half a turn about `centre` from `from` to `to`.
fn arc(centre: P2, from: P2, to: P2) -> Seg2 {
    let (a, b) = (sub2(from, centre), sub2(to, centre));
    Seg2::Arc {
        center: Vec2::new(centre[0], centre[1]),
        radius: length2(a),
        start: a[1].det_atan2(a[0]),
        sweep: cross2(a, b).det_atan2(dot2(a, b)),
    }
}

/// A toe's run-out: a conic from its own end on the part to where it leaves the skin, its two
/// tangents meeting at `corner`.
struct RunOut {
    end: P2,
    corner: P2,
    leaves: P2,
    weight: f64,
    /// How far along the skin it leaves it.
    place: f64,
}

impl RunOut {
    /// None: the skin ends at its `toe`, `place` along it.
    fn none(toe: P2, place: f64) -> Self {
        Self {
            end: toe,
            corner: toe,
            leaves: toe,
            weight: 1.0,
            place,
        }
    }

    /// Points along it, [`RUN_OUT`] pieces of it.
    fn points(&self) -> Vec<P2> {
        (0..=RUN_OUT)
            .map(|i| {
                let x = i as f64 / RUN_OUT as f64;
                let (a, b, c) = (
                    (1.0 - x) * (1.0 - x),
                    2.0 * self.weight * x * (1.0 - x),
                    x * x,
                );
                let sum = add2(
                    add2(scaled2(self.end, a), scaled2(self.corner, b)),
                    scaled2(self.leaves, c),
                );
                scaled2(sum, 1.0 / (a + b + c))
            })
            .collect()
    }

    /// The run-out itself: a circle's arc where its two tangents are as long as each other.
    fn curve(&self) -> Seg2 {
        let (came, goes) = (sub2(self.corner, self.end), sub2(self.leaves, self.corner));
        let (one, other) = (length2(came), length2(goes));
        if (one - other).abs() > 1e-9 * one {
            let at = |p: P2| Vec2::new(p[0], p[1]);
            return Seg2::Conic {
                a: at(self.end),
                apex: at(self.corner),
                b: at(self.leaves),
                w: self.weight,
            };
        }
        // the centre lies square to the part over the run-out's end, on the side it turns to
        let turn = cross2(came, goes).det_atan2(dot2(came, goes));
        let off = 1.0 / (0.5 * turn).det_tan();
        let centre = add2(self.end, scaled2([-came[1], came[0]], off));
        arc(centre, self.end, self.leaves)
    }
}

/// The skin between two toes: straight, or an arc.
struct Skin {
    from: P2,
    to: P2,
    width: f64,
    along: P2,
    out: P2,
    bow: f64,
}

impl Skin {
    fn new(from: P2, to: P2, bow: f64) -> Option<Self> {
        let across = sub2(to, from);
        let width = length2(across);
        let along = unit2(across)?;
        (bow.abs() < 0.499 * width).then_some(Self {
            from,
            to,
            width,
            along,
            out: [along[1], -along[0]],
            bow,
        })
    }

    fn radius(&self) -> f64 {
        (self.width * self.width / 4.0 + self.bow * self.bow) / (2.0 * self.bow.abs())
    }

    fn at(&self, t: f64) -> P2 {
        let on = add2(self.from, scaled2(sub2(self.to, self.from), t));
        if self.bow == 0.0 {
            return on;
        }
        let (r, x) = (self.radius(), self.width * (t - 0.5));
        let high = (r * r - x * x).max(0.0).sqrt() - (r - self.bow.abs());
        add2(on, scaled2(self.out, high * self.bow.signum()))
    }

    fn tangent(&self, t: f64) -> P2 {
        if self.bow == 0.0 {
            return self.along;
        }
        let (r, x) = (self.radius(), self.width * (t - 0.5));
        let slope = -x / (r * r - x * x).max(1e-18).sqrt() * self.bow.signum();
        let v = add2(self.along, scaled2(self.out, slope));
        unit2(v).unwrap_or(self.along)
    }

    /// The angle the skin turns through from the line between the toes to a toe.
    fn swell(&self) -> f64 {
        2.0 * (2.0 * self.bow).det_atan2(self.width)
    }

    /// The run-outs past the toe on the floor and the one on the wall that rises along the unit `up`,
    /// each `by`. `None` where they leave no face between them.
    fn run_outs(&self, up: P2, by: f64) -> Option<[RunOut; 2]> {
        let (floor, wall) = (
            self.run_out(0.0, [1.0, 0.0], by)?,
            self.run_out(1.0, up, by)?,
        );
        (floor.place <= wall.place - 0.05).then_some([floor, wall])
    }

    /// The run-out past the toe at `end` (0 or 1), `by` along the unit `way`. A circle where one
    /// fits, its two tangents as long as each other, else a conic that takes no more of the skin.
    fn run_out(&self, end: f64, way: P2, by: f64) -> Option<RunOut> {
        let toe = if end == 0.0 { self.from } else { self.to };
        let last = add2(toe, scaled2(way, by));
        let place = |share: f64| if end == 0.0 { share } else { 1.0 - share };
        // where the skin's tangent at a share of it meets the part's line
        let corner = |share: f64| -> Option<(P2, P2)> {
            let (p, g) = (self.at(place(share)), self.tangent(place(share)));
            let sine = cross2(way, g);
            if sine.abs() < 1e-6 {
                return None;
            }
            let k = cross2(sub2(p, toe), g) / sine;
            Some((p, add2(toe, scaled2(way, k))))
        };
        let longer = |share: f64| {
            corner(share).is_some_and(|(p, k)| length2(sub2(p, k)) >= length2(sub2(last, k)))
        };
        let mut share = MOST_RUN_OUT;
        if longer(share) {
            let mut low = 0.0;
            for _ in 0..60 {
                let middle = 0.5 * (low + share);
                if longer(middle) {
                    share = middle;
                } else {
                    low = middle;
                }
            }
        }
        let (p, k) = corner(share)?;
        // the skin's tangent leads past the run-out's own end: it cannot come down on the part
        if dot2(sub2(k, toe), way) > 0.9 * by {
            return None;
        }
        let bend = dot2(unit2(sub2(k, last))?, unit2(sub2(p, k))?).clamp(-1.0, 1.0);
        Some(RunOut {
            end: last,
            corner: k,
            leaves: p,
            weight: ((1.0 + bend) / 2.0).sqrt(),
            place: place(share),
        })
    }
}

/// The section between the floor and a wall that rises along the unit `up`, with `legs` up the wall
/// and out on the floor. `hit`: where the line from toe to toe, that far from the floor's toe (0) to
/// the wall's (1), meets the real floor, which falls away under it (0 on a flat one); the skin then
/// starts there, and runs straight on to `depth` under the floor. `None` where the skin would run
/// into the wall or the floor, or is no arc.
#[must_use]
pub fn section(up: P2, legs: P2, shape: &Shape, hit: f64, depth: f64) -> Option<Section> {
    let [high, wide] = legs;
    let (foot, top) = ([wide, 0.0], scaled2(up, high));
    let toe = add2(foot, scaled2(sub2(top, foot), hit));
    let skin = Skin::new(toe, top, shape.bow)?;
    // the angle inside the section at each toe
    let angle = |at: P2, other: P2| -> Option<f64> {
        let (a, b) = (unit2(sub2(other, at))?, unit2(scaled2(at, -1.0))?);
        Some(dot2(a, b).clamp(-1.0, 1.0).det_acos() + skin.swell())
    };
    let clear = |a: f64| a > LEAST && a < std::f64::consts::PI - LEAST;
    if !clear(angle(toe, top)?) || !clear(angle(top, toe)?) {
        return None;
    }
    if let Some(by) = shape.run_out {
        if hit != 0.0 || depth != 0.0 {
            return None;
        }
        let [floor, wall] = skin.run_outs(up, by)?;
        let (from, to, mut nodes) = (floor.place, wall.place, floor.points());
        let pieces = if shape.bow == 0.0 { 1 } else { STRIPS };
        nodes.extend((1..pieces).map(|k| skin.at(from + (to - from) * k as f64 / pieces as f64)));
        nodes.extend(wall.points().into_iter().rev());
        return Some(Section {
            foot: wide + by,
            top: scaled2(up, high + by),
            nodes,
        });
    }
    let places: Vec<f64> = if shape.bow == 0.0 {
        if shape.tip {
            vec![0.0, NEAR_TIP, 1.0]
        } else {
            vec![0.0, 1.0]
        }
    } else if depth == 0.0 {
        (0..=STRIPS).map(|k| k as f64 / STRIPS as f64).collect()
    } else {
        // no node on the floor itself, where the ring is cut
        let inner = (0..STRIPS).map(|k| (k as f64 + 0.5) / STRIPS as f64);
        std::iter::once(0.0).chain(inner).chain([1.0]).collect()
    };
    let mut nodes: Vec<P2> = places.into_iter().map(|t| skin.at(t)).collect();
    if depth > 0.0 {
        let next = *nodes.get(1)?;
        let down = sub2(toe, next);
        if down[1] > -1e-9 || toe[1] <= -depth {
            return None;
        }
        let under = add2(toe, scaled2(down, (depth + toe[1]) / -down[1]));
        *nodes.first_mut()? = [under[0], -depth];
    }
    Some(Section {
        foot: foot[0],
        top,
        nodes,
    })
}

/// The section between the floor and an upright wall, `legs` up the wall and out on the floor and both
/// toes sharp or run out as `shape` asks, as it is: the lines and arcs [`section`] has nodes on. Its
/// plane as a [`Piece`]'s, the wall `off` out in it. `None` for toes that do not fit.
#[must_use]
pub fn outline(legs: P2, shape: &Shape, off: f64) -> Option<Region2> {
    let [high, wide] = legs;
    let skin = Skin::new([off + wide, 0.0], [off, high], shape.bow)?;
    let toes = match shape.run_out {
        Some(by) => Some(skin.run_outs([0.0, 1.0], by)?),
        None => None,
    };
    let [from, to] = match &toes {
        Some([floor, wall]) => [floor.leaves, wall.leaves],
        None => [skin.from, skin.to],
    };
    let line = |a: P2, b: P2| Seg2::Line {
        a: Vec2::new(a[0], a[1]),
        b: Vec2::new(b[0], b[1]),
    };
    let face = if shape.bow == 0.0 {
        line(from, to)
    } else {
        let back = shape.bow - skin.radius() * shape.bow.signum();
        let middle = scaled2(add2(skin.from, skin.to), 0.5);
        arc(add2(middle, scaled2(skin.out, back)), from, to)
    };
    let root = [off, 0.0];
    let segs = match &toes {
        Some([floor, wall]) => vec![
            line(root, floor.end),
            floor.curve(),
            face,
            wall.curve().reversed(),
            line(wall.end, root),
        ],
        None => vec![line(root, from), face, line(to, root)],
    };
    Some(Region2 {
        outer: Loop2 { segs },
        holes: Vec::new(),
    })
}

/// How the section of a [`Piece`] goes on from its first plane.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Course {
    /// Straight on, so far.
    Straight(f64),
    /// Turned by this angle about the upright line through the plane's origin; positive starts the
    /// way out × up points.
    Round(f64),
}

/// A piece of a ring round upright walls, one section ([`outline`]) all along it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    /// The origin of its first section's plane, on the floor.
    pub at: P3,
    /// The unit way out over the floor in that plane; its other axis is up.
    pub out: P3,
    /// How far out from the origin the wall stands.
    pub off: f64,
    /// How the section goes on from there.
    pub course: Course,
    /// The planes it is cut at past its ends, where it meets the next side in a mitre: a point and the
    /// unit normal towards the piece.
    pub cuts: [Option<[P3; 2]>; 2],
    caps: [P3; 2],
}

impl Piece {
    /// Along the straight foot edge between `ends`, the wall over it of unit normal `normal`. `None`
    /// for a wall that is not upright. `mitres`: at which end it meets the next side in a mitre, and
    /// that side's unit normal; it then runs on past the end, far enough for a section `reach` wide,
    /// to be cut there ([`Piece::cuts`]).
    #[must_use]
    pub fn straight(
        ends: [P3; 2],
        normal: P3,
        up: P3,
        mitres: [Option<P3>; 2],
        reach: f64,
    ) -> Option<Self> {
        if dot(normal, up).abs() > UPRIGHT {
            return None;
        }
        let way = unit(cross(normal, up))?;
        let long = dot(sub(ends[1], ends[0]), way);
        if long.abs() < 1e-6 {
            return None;
        }
        let along = scaled(way, long.signum());
        let (mut from_to, mut cuts, mut caps) = (ends, [None; 2], [way; 2]);
        for (((end, cut), cap), (mitre, on)) in from_to
            .iter_mut()
            .zip(&mut cuts)
            .zip(&mut caps)
            .zip(mitres.into_iter().zip([-1.0, 1.0]))
        {
            let Some(next) = mitre else { continue };
            // the mitre's plane holds the corner's edge and lies midway between the two ways out
            let (apart, between) = (sub(normal, next), add(normal, next));
            let square = unit(apart)?;
            let half = (dot(apart, apart) / dot(between, between)).sqrt();
            (*cut, *cap) = (Some([*end, square]), square);
            *end = add(*end, scaled(along, on * reach * (half + 1.0)));
        }
        let [start, finish] = from_to;
        Some(Self {
            at: if long > 0.0 { start } else { finish },
            out: normal,
            off: 0.0,
            course: Course::Straight(dot(sub(finish, start), along)),
            cuts,
            caps,
        })
    }

    /// Round the sharp corner `at` from the wall of the first of `normals` to the wall of the second.
    #[must_use]
    pub fn round(at: P3, normals: [P3; 2], up: P3) -> Option<Self> {
        let [first, last] = normals;
        if dot(last, up).abs() > UPRIGHT {
            return None;
        }
        let turn = dot(cross(first, last), up).det_atan2(dot(first, last));
        Self::about(at, first, 0.0, turn, up)
    }

    /// Round the rounded corner `bend`, on the side its wall looks to. `None` for one that leans.
    #[must_use]
    pub fn round_bend(bend: &Bend) -> Option<Self> {
        let lean = level(bend.axis, bend.up);
        if dot(lean, lean) > UPRIGHT * UPRIGHT {
            return None;
        }
        let rise = bend.floor - dot(bend.origin, bend.up);
        let turn = bend.turn * dot(bend.axis, bend.up).signum();
        let mut piece = Self::about(
            add(bend.origin, scaled(bend.up, rise)),
            bend.first,
            bend.radius,
            turn,
            bend.up,
        )?;
        if bend.inside {
            // the way out leads to the axis, and the wall stands behind it; out × up points the other way too
            (piece.out, piece.off) = (scaled(piece.out, -1.0), -piece.off);
            piece.course = Course::Round(turn);
        }
        Some(piece)
    }

    /// Turned by `turn` about `up` through `at`, from the way out `first`.
    fn about(at: P3, first: P3, off: f64, turn: f64, up: P3) -> Option<Self> {
        if dot(first, up).abs() > UPRIGHT || turn.abs() < 1e-6 {
            return None;
        }
        // (out × up points against a turn that is right-handed about up)
        let way = unit(cross(first, up))?;
        Some(Self {
            at,
            out: first,
            off,
            course: Course::Round(-turn),
            cuts: [None; 2],
            caps: [way, turned(way, up, turn)],
        })
    }

    /// Whether a flat face of the unit normal `normal` is one of the two sections it ends at: its
    /// other flat faces lie on the floor, on the wall or along it.
    #[must_use]
    pub fn ends_at(&self, normal: P3) -> bool {
        self.caps
            .iter()
            .any(|cap| dot(*cap, normal).abs() > 1.0 - 1e-9)
    }
}

/// A section between the floor and a wall, by its curves: the run-out on the floor, the face and the run-out
/// up the wall. Without run-outs the face alone, from toe to toe.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Toes {
    /// The floor toe's end, where its two tangents meet, and where it goes over into the face.
    floor: [P2; 3],
    /// Where the face goes over into the wall toe, where that one's tangents meet, and its end.
    wall: [P2; 3],
    /// Where an arched face's tangents meet.
    crown: Option<P2>,
    /// The three conics' weights where their tangents meet (1 for a flat face).
    weights: [f64; 3],
    /// Where the face starts and ends, on the lines between the places the tangents meet at.
    shares: [f64; 2],
    /// The throat: from the root to the line from toe to toe, or to a face that dips under it.
    throat: f64,
    /// Whether the toes do not run out.
    sharp: bool,
}

/// The least weight of an arched face's middle where the toes do not run out: an arc of 160 degrees. As an arc comes
/// to a half circle the place where its two tangents meet runs off without end, and past that one the weight is
/// negative. The kernel's check takes the patch up to 170 degrees and refuses it from 174 on.
const LEAST_WEIGHT: f64 = 0.17;

impl Toes {
    /// The section on a wall that rises along the unit `up`, `legs` up it and out on the floor, that
    /// [`section`] has nodes on. `None` for toes that do not fit, and where they do not run out for an arc near a half
    /// circle (a high face over the short line between the toes in a narrow corner).
    #[must_use]
    pub fn new(up: P2, legs: P2, shape: &Shape) -> Option<Self> {
        let [high, wide] = legs;
        let skin = Skin::new([wide, 0.0], scaled2(up, high), shape.bow)?;
        let sharp = shape.run_out.is_none();
        let [floor, wall] = match shape.run_out {
            Some(by) => skin.run_outs(up, by)?,
            None => [RunOut::none(skin.from, 0.0), RunOut::none(skin.to, 1.0)],
        };
        let (low, top) = (floor.corner, wall.corner);
        let (crown, middle) = if shape.bow == 0.0 {
            (None, 1.0)
        } else {
            let [goes, comes] = if sharp {
                [skin.tangent(0.0), skin.tangent(1.0)]
            } else {
                [
                    unit2(sub2(floor.leaves, low))?,
                    unit2(sub2(top, wall.leaves))?,
                ]
            };
            let half = 0.5 * cross2(goes, comes).det_atan2(dot2(goes, comes));
            if sharp && half.det_cos() < LEAST_WEIGHT {
                return None;
            }
            let arm = 0.5 * length2(sub2(wall.leaves, floor.leaves)) / half.det_cos();
            (Some(add2(floor.leaves, scaled2(goes, arm))), half.det_cos())
        };
        let share = |a: P2, b: P2, p: P2| {
            let line = sub2(b, a);
            dot2(sub2(p, a), line) / dot2(line, line)
        };
        let throat = if shape.bow < 0.0 {
            let middle = scaled2(add2(skin.from, skin.to), 0.5);
            let centre = add2(middle, scaled2(skin.out, shape.bow + skin.radius()));
            length2(centre) - skin.radius()
        } else {
            cross2(skin.from, skin.to).abs() / skin.width
        };
        Some(Self {
            floor: [floor.end, low, floor.leaves],
            wall: [wall.leaves, top, wall.end],
            crown,
            weights: [floor.weight, middle, wall.weight],
            shares: [
                share(low, crown.unwrap_or(top), floor.leaves),
                share(crown.unwrap_or(low), top, wall.leaves),
            ],
            throat,
            sharp,
        })
    }

    /// That section with its toe on the wall `top` over the floor, higher than its own. A hollow face meets the wall
    /// there at the angle the section's own does, and is less deep for it: as deep over the longer leg it can run
    /// into a wall that leans over it.
    #[must_use]
    pub fn raised(up: P2, legs: P2, top: f64, shape: &Shape) -> Option<Self> {
        let high = top / up[1];
        // the line between the toes: how long it is, and the angle it makes with the wall
        let line = |high: f64| {
            let chord = sub2([legs[1], 0.0], scaled2(up, high));
            let angle = cross2(up, chord).abs().det_atan2(-dot2(up, chord));
            (length2(chord), angle)
        };
        let ((own, flat), (long, steep)) = (line(legs[0]), line(high));
        // (the arc turns from that line, at its end, by twice the angle whose tangent is its height over half the line)
        let turn = 2.0 * (-2.0 * shape.bow / own).det_atan();
        let least = 1e-3;
        let deep = 0.5 * long * (0.5 * (steep - flat + turn).max(least)).det_tan();
        let bow = if shape.bow < 0.0 {
            shape.bow.max(-deep)
        } else {
            shape.bow
        };
        Self::new(up, [high, legs[1]], &Shape { bow, ..*shape })
    }

    /// The same with a flat face as an arc of no height, to go over into an arched one.
    fn arched(&self) -> Self {
        let middle = scaled2(add2(self.floor[2], self.wall[0]), 0.5);
        Self {
            crown: self.crown.or(Some(middle)),
            ..*self
        }
    }

    /// The face in `pieces` chords, from its floor toe up.
    fn face_points(&self, pieces: usize) -> Vec<P2> {
        let (from, to, w) = (self.floor[2], self.wall[0], self.weights[1]);
        let at = |k: usize| {
            let t = k as f64 / pieces as f64;
            let Some(crown) = self.crown else {
                return add2(scaled2(from, 1.0 - t), scaled2(to, t));
            };
            let [a, b, c] = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t) * w, t * t];
            let sum = add2(add2(scaled2(from, a), scaled2(crown, b)), scaled2(to, c));
            scaled2(sum, 1.0 / (a + b + c))
        };
        (0..=pieces).map(at).collect()
    }

    /// How high the wall toe ends over the floor.
    #[must_use]
    pub fn top(&self) -> f64 {
        self.wall[2][1]
    }

    /// How high the wall toe's two tangents meet: a flat face's leg up the wall.
    #[must_use]
    pub fn knee(&self) -> f64 {
        self.wall[1][1]
    }

    /// The section's throat.
    #[must_use]
    pub fn throat(&self) -> f64 {
        self.throat
    }
}

/// A place on the foot of a ring, with its section there ([`Toes`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// The place itself, on the floor.
    pub root: P3,
    /// Where the wall toe ends.
    pub tip: P3,
    /// The line up the wall there, for each step up.
    edge: P3,
    toes: Toes,
    floor: [P3; 3],
    wall: [P3; 3],
    crown: Option<P3>,
    /// How high the wall toe's tangents meet, and how high it ends.
    heights: [f64; 2],
}

impl Place {
    /// Its section's knee ([`Toes::knee`]).
    #[must_use]
    pub fn knee(&self) -> f64 {
        self.heights[0]
    }

    /// Its section's throat ([`Toes::throat`]).
    #[must_use]
    pub fn throat(&self) -> f64 {
        self.toes.throat
    }

    /// At `root`, the way out over the floor `out` and the line up the wall `edge` (see [`placed`]).
    /// The wall toe runs on to `top` over the floor: its own end ([`Toes::top`]), or, where toes run out at a
    /// sharp corner, the higher of the two sides', where both come to one point of the corner's edge.
    #[must_use]
    pub fn new(root: P3, out: P3, edge: P3, toes: &Toes, top: f64) -> Self {
        let at = |p: P2| placed(root, out, edge, p);
        let [leaves, knee, _] = toes.wall.map(at);
        let tip = add(root, scaled(edge, top));
        Self {
            root,
            tip,
            edge,
            toes: *toes,
            floor: toes.floor.map(at),
            wall: [leaves, knee, tip],
            crown: toes.crown.map(at),
            heights: [toes.wall[1][1], top],
        }
    }

    /// The places a side goes through from `self` on along the unit `way` to `to`, `out` over the floor, with its own
    /// section `toes`. At either end, a corner's, its wall toe can end higher, for the other side does: from there it
    /// comes down to its own height over as much of its length as the bead is high at the corner. On a short side it
    /// is two fifths of the room there is, so that a piece of the side as it is stays between them. `None` where there
    /// is no room: the corner's edge can lean along the side, and a point higher up it then lies further on, or back.
    #[must_use]
    pub fn along_side(&self, to: &Self, way: P3, out: P3, toes: &Toes) -> Option<Vec<Self>> {
        let ends = [(self, way), (to, scaled(way, -1.0))];
        // (how far further on a higher toe lies at each end, than the side's own on the same line up the wall)
        let slips = ends.map(|(end, way)| (end.heights[1] - toes.top()) * dot(end.edge, way));
        let long = |p: P3, q: P3| dot(sub(q, p), way);
        let on_floor =
            long(self.root, to.root) - slips.iter().map(|slip| slip.max(0.0)).sum::<f64>();
        let on_wall = long(self.tip, to.tip) + slips.iter().map(|slip| slip.min(0.0)).sum::<f64>();
        let room = on_floor.min(on_wall);
        let eased = |(end, way): (&Self, P3), slip: f64| {
            (end.heights[1] > toes.top() + 1e-9).then(|| {
                let over = end.heights[1].min(0.4 * room) + slip.max(0.0);
                let root = add(end.root, scaled(way, over));
                Self::new(root, out, end.edge, toes, toes.top())
            })
        };
        let ([start, end], [first, last]) = (ends, slips);
        let places = [
            Some(*self),
            eased(start, first),
            eased(end, last),
            Some(*to),
        ];
        (room > 0.0).then(|| places.into_iter().flatten().collect())
    }

    /// At the sharp corner `root` between two sides that lean alike and go `outs` over the floor of unit
    /// normal `up`: where their skins cross. `None` for sides that turn back on each other.
    #[must_use]
    pub fn mitred(root: P3, outs: [P3; 2], up: P3, toes: &Toes) -> Option<Self> {
        let bulge = 1.0 + dot(outs[0], outs[1]);
        (bulge > 1e-9).then(|| {
            let out = scaled(add(outs[0], outs[1]), 1.0 / bulge);
            let mut place = Self::new(root, out, up, toes, toes.top());
            // (up the corner's own edge, which leans)
            place.wall[2] = placed(root, out, up, toes.wall[2]);
            place.tip = place.wall[2];
            place
        })
    }

    /// The section's three curves here: the floor toe, the face and the wall toe.
    fn curves(&self) -> Option<[SpaceBezier; 3]> {
        let [first, middle, last] = self.toes.weights;
        let conic = |[a, b, c]: [P3; 3], w: f64| {
            SpaceBezier::new(&[weighted(a, 1.0), weighted(b, w), weighted(c, 1.0)])
        };
        let (leaves, comes) = (self.floor[2], self.wall[0]);
        let face = match self.crown {
            Some(crown) => conic([leaves, crown, comes], middle)?,
            None => line_of(leaves, comes)?,
        };
        Some([conic(self.floor, first)?, face, conic(self.wall, last)?])
    }
}

/// How a ring goes from one [`Place`] to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    /// Along a flat side, this unit way.
    Side(P3),
    /// Round a sharp corner of the foot, from the one side's unit way on to the other's.
    Corner([P3; 2]),
    /// Round a rounded corner or a piece of it, less than half a turn: the unit ways on at its two ends,
    /// and the angle the wall turns through about its axis.
    Bend([P3; 2], f64),
}

/// A face of a ring ([`skin_between`]).
#[derive(Clone, Debug, PartialEq)]
pub struct RingFace {
    /// Its outline, edge after edge. Two faces that share an edge have the very same curve.
    pub edges: Vec<SpaceBezier>,
    /// The control rows of the patch it is, `edges` its sides (one that is a point left out). `None`
    /// for a flat face.
    pub rows: Option<Vec<SpaceBezier>>,
}

fn weighted(p: P3, w: f64) -> HPoint {
    HPoint::weighted(Vec3::from(p), w)
}

fn line_of(a: P3, b: P3) -> Option<SpaceBezier> {
    SpaceBezier::new(&[weighted(a, 1.0), weighted(b, 1.0)])
}

/// The product of a polynomial and a rail, both by their Bernstein coefficients.
fn product(f: &[f64], rail: &[HPoint]) -> Vec<HPoint> {
    let (m, n) = (f.len().saturating_sub(1), rail.len().saturating_sub(1));
    let mut out = vec![HPoint::ZERO; m + n + 1];
    for (i, a) in f.iter().enumerate() {
        for (j, q) in rail.iter().enumerate() {
            if let Some(sum) = out.get_mut(i + j) {
                *sum += *q * (a * (binom(m, i) * binom(n, j) / binom(m + n, i + j)));
            }
        }
    }
    out
}

/// The rail round a corner from `from` to `to`: over the floor the conic of weight `weight` that leaves
/// along the first of `ways` and comes in along the second, as a cubic, whose height eases from the one
/// end's to the other's. `arms`: how much of the rest of the way to where the two ways meet its arms
/// reach on (0: the conic; 1: all of it). `None` where those ways do not meet ahead.
fn turning(
    [from, to]: [P3; 2],
    ways: [P3; 2],
    weight: f64,
    up: P3,
    arms: f64,
) -> Option<Vec<HPoint>> {
    let [leaves, comes] = ways;
    let (across, sine) = (sub(to, from), dot(cross(leaves, comes), up));
    let on = dot(cross(across, comes), up) / sine;
    let back = dot(cross(leaves, across), up) / sine;
    (on > 0.0 && back > 0.0).then(|| {
        let conic = 2.0 * weight / (1.0 + 2.0 * weight);
        let (share, inner) = (conic + (1.0 - conic) * arms, (1.0 + 2.0 * weight) / 3.0);
        vec![
            weighted(from, 1.0),
            weighted(add(from, scaled(leaves, on * share)), inner),
            weighted(sub(to, scaled(comes, back * share)), inner),
            weighted(to, 1.0),
        ]
    })
}

/// How a ring's section goes round a sharp corner of an upright wall at its full size and comes down to a smaller one along
/// the side behind it ([`Self::faces`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundAndDown {
    /// The corner's foot, and the floor's unit normal.
    corner: P3,
    up: P3,
    /// The unit ways out of the two walls, the larger section's first, and the sections.
    outs: [P3; 2],
    toes: [Toes; 2],
    /// The unit way along the second wall's foot, off the corner.
    way: P3,
}

impl RoundAndDown {
    /// On the floor through `floor` of unit normal `up`, between two walls, each by a place on it and the unit way out of it, the one
    /// of the larger section first. `None` for a wall that is not upright, and for walls in line.
    #[must_use]
    pub fn new(floor: P3, up: P3, walls: [(P3, P3); 2], toes: [Toes; 2]) -> Option<Self> {
        let [(on_first, first), (on_second, second)] = walls;
        let (along, upright) = (cross(second, up), |out: P3| dot(out, up).abs() < 1e-9);
        let on = dot(along, first);
        if on.abs() < 1e-9 || !upright(first) || !upright(second) {
            return None;
        }
        // (the second wall's foot goes on behind the first one)
        let way = scaled(along, -on.signum());
        let foot = add(on_second, scaled(up, dot(sub(floor, on_second), up)));
        let off = dot(sub(on_first, foot), first) / dot(way, first);
        let corner = add(foot, scaled(way, off));
        let outs = [first, second];
        Some(Self {
            corner,
            up,
            outs,
            toes,
            way,
        })
    }

    /// How far from the corner a wall or a bead goes on along the second wall's foot, by the `points` of its edges, where it starts there; each to
    /// within `off`.
    #[must_use]
    pub fn goes_on(&self, points: &[P3], off: f64) -> Option<f64> {
        let on_foot = |p: &P3| {
            let p = sub(*p, self.corner);
            let beside = [self.outs[1], self.up]
                .iter()
                .any(|n| dot(p, *n).abs() > off);
            (!beside).then(|| dot(p, self.way))
        };
        let on: Vec<f64> = points.iter().filter_map(on_foot).collect();
        let starts = on.iter().any(|at| at.abs() <= off);
        on.into_iter()
            .reduce(f64::max)
            .filter(|long| starts && *long > 2.0 * off)
    }

    /// Whether the smaller section lies in the larger one, so that its face is behind the other's all along.
    #[must_use]
    pub fn holds(&self) -> bool {
        const PLACES: usize = 24;
        let [outer, inner] = self.toes.map(|toes| toes.face_points(PLACES));
        // (seen from the foot: each of the inner points is nearer than the outer line on its ray)
        let behind = |p: &P2| {
            outer.windows(2).any(|w| {
                let [a, b] = w else { return false };
                let chord = sub2(*b, *a);
                let (at, turn) = (cross2(*a, chord), cross2(*p, chord));
                let sides = [cross2(*a, *p), cross2(*p, *b)];
                sides.iter().all(|side| *side >= -1e-9 * at.abs().max(1.0))
                    && turn <= at * (1.0 + 1e-9)
            })
        };
        !inner.is_empty() && inner.iter().all(behind)
    }

    /// The faces of the piece, the one on the floor first: from the larger section at the corner round it, and on down to the smaller
    /// one `long` further on, with no crease at either end. Both of the section's legs ease from the one to the other. What the
    /// smaller section fills along the second wall is left out of it, so that a ring of that section fits in there, or not where the
    /// piece is asked `whole`. `None` for toes that run out.
    #[must_use]
    pub fn faces(&self, long: f64, whole: bool) -> Option<Vec<RingFace>> {
        let Self {
            corner, up, way, ..
        } = *self;
        let [(first, large), (second, small)] =
            [(self.outs[0], &self.toes[0]), (self.outs[1], &self.toes[1])];
        if !(large.sharp && small.sharp) {
            return None;
        }
        // (where one face is flat and the other one arched, the flat one is an arc too)
        let unlike = large.crown.is_some() != small.crown.is_some();
        let [large, small] = [large, small].map(|toes| if unlike { toes.arched() } else { *toes });
        let along = cross(first, up);
        let comes = scaled(along, dot(along, second).signum());
        let place = |at: P3, out: P3, toes: &Toes| Place::new(at, out, up, toes, toes.top());
        let start = place(corner, first, &large);
        let turned = place(corner, second, &large);
        let under = place(corner, second, &small);
        let end = place(add(corner, scaled(way, long)), second, &small);
        let (round, _) = skin_between(&start, &turned, Way::Corner([comes, way]), up)?;
        // (both on rails of one degree, so that an edge they have in common is one curve)
        let side = |from: &Place| {
            let rails = Rails::between(from, &end, Way::Side(way), up, 0.0, false)?;
            rails.faces(from, &end, Way::Side(way))
        };
        let ([sector, turn], [floor, falls, wall], [_, mut lies, _]) = (
            <[RingFace; 2]>::try_from(round).ok()?,
            <[RingFace; 3]>::try_from(side(&turned)?).ok()?,
            <[RingFace; 3]>::try_from(side(&under)?).ok()?,
        );
        if self.toes[1].crown.is_none() {
            lies.rows = None;
        }
        let flat = |edges: Vec<SpaceBezier>| RingFace { edges, rows: None };
        let across = |place: &Place| -> Option<Vec<SpaceBezier>> {
            let (out, down) = (
                line_of(place.root, place.floor[0])?,
                line_of(place.tip, place.root)?,
            );
            Some(vec![out, place.curves()?[1], down])
        };
        let (round, back) = (*sector.edges.get(1)?, line_of(start.floor[0], corner)?);
        if whole {
            let [out, comes, _, foot] = floor.edges[..] else {
                return None;
            };
            let on_floor = flat(vec![foot, out, comes, round, back]);
            let ends = [flat(across(&start)?), flat(across(&end)?)];
            let [starts, stops] = ends;
            return Some(vec![on_floor, turn, falls, wall, starts, stops]);
        }
        // (a leg that both have alike leaves no strip beside the smaller one)
        let apart = |p: P3, q: P3| dot(sub(p, q), sub(p, q)) > 1e-18;
        let (toe, tip) = (|place: &Place| place.floor[0], |place: &Place| place.tip);
        let mut on_floor = vec![line_of(corner, toe(&under))?];
        if apart(toe(&under), toe(&turned)) {
            on_floor.extend([*lies.edges.first()?, *floor.edges.get(1)?]);
        }
        on_floor.extend([round, back]);
        let mut starts = vec![line_of(corner, toe(&start))?, start.curves()?[1]];
        let under_tip = *lies.edges.get(2)?;
        let mut faces = vec![flat(on_floor), turn, falls, lies];
        if apart(tip(&under), tip(&turned)) {
            let up_to = line_of(tip(&under), tip(&turned))?;
            starts.push(up_to.reversed());
            faces.push(flat(vec![up_to, *wall.edges.first()?, under_tip]));
        }
        starts.push(line_of(tip(&under), corner)?);
        faces.extend([flat(starts), flat(across(&under)?)]);
        Some(faces)
    }
}

/// How far `p` lies off the nearest of the chords from each point of `line` to the next, squared.
fn off_chords(line: &[P3], p: P3) -> f64 {
    let off = |(a, b): (&P3, &P3)| {
        let (chord, from) = (sub(*b, *a), sub(p, *a));
        let long = dot(chord, chord);
        let on = if long > 0.0 {
            (dot(from, chord) / long).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let off = sub(from, scaled(chord, on));
        dot(off, off)
    };
    let chords = line.iter().zip(line.iter().skip(1));
    chords.map(off).fold(f64::INFINITY, f64::min)
}

/// The curves of the skin between two places: its rails, all of one degree, and where the face
/// starts and ends.
struct Rails {
    root: SpaceBezier,
    /// The floor toe's end, where its tangents meet, and where it goes over into the face.
    end: SpaceBezier,
    heel: SpaceBezier,
    leaves: SpaceBezier,
    crown: Option<SpaceBezier>,
    /// Where the face goes over into the wall toe, where that one's tangents meet, and its end.
    comes: SpaceBezier,
    knee: SpaceBezier,
    tip: SpaceBezier,
}

/// Places a corner's skin is read at for its throat: of the foot, of the face along it, and the chords
/// an arched face is read in.
const THROAT_FOOT: usize = 12;
const THROAT_FACE: usize = 48;
const THROAT_ARCH: usize = 16;
/// The most places the skin comes near the foot at that are read more finely (round an upright corner all
/// are as near).
const THROAT_LOWS: usize = 3;
/// Steps from the nearest of those places of the foot to its nearest point, each an eighth of the last.
const THROAT_STEPS: usize = 3;
/// The most pieces a quarter turn round a rounded corner is laid in.
const BEND_PIECES: usize = 4;
/// Halvings that find how far a corner's rails have to reach.
const REACH_HALVINGS: usize = 12;

/// The skin from the place `p` to the place `q` further round the foot, on a floor of unit normal `up`:
/// its face on the floor first, the floor toe, the face, the wall toe, and its face on the wall, which a
/// sharp corner has none of; and its throat, the least way from the foot to the face. Toes that do not run out
/// have no faces of their own. `None` where a rail would turn back.
///
/// A corner's throat is kept at the smaller of its two sections' ([`Toes::throat`]), and so is its leg on
/// the floor: where the skin comes nearer between them the toe on the floor is moved out until they
/// hold, as far as its rails can go. The caller tells what is left of the throat.
#[must_use]
pub fn skin_between(p: &Place, q: &Place, way: Way, up: P3) -> Option<(Vec<RingFace>, f64)> {
    let asked = p.toes.throat.min(q.toes.throat);
    let stays = |way: P3| {
        let climb = level(sub(q.tip, p.tip), way);
        dot(climb, climb) < 1e-18
    };
    let level = matches!(way, Way::Side(way) if stays(way));
    let mut rails = Rails::between(p, q, way, up, 0.0, level)?;
    if let Way::Side(_) = way {
        return Some((rails.faces(p, q, way)?, asked));
    }
    let leg = p.toes.floor[1][0].min(q.toes.floor[1][0]);
    // its throat, and whether that and its leg hold (but for rounding)
    let read = |rails: &Rails| -> Option<(f64, bool)> {
        let (throat, out) = rails.least()?;
        Some((throat, throat >= asked - 1e-6 && out >= leg - 1e-6))
    };
    let (mut throat, mut holds) = read(&rails)?;
    if !holds {
        rails = Rails::between(p, q, way, up, 1.0, level)?;
        (throat, holds) = read(&rails)?;
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..if holds { REACH_HALVINGS } else { 0 } {
            let middle = 0.5 * (low + high);
            let less = Rails::between(p, q, way, up, middle, level)?;
            if let (its, true) = read(&less)? {
                (rails, throat, high) = (less, its, middle);
            } else {
                low = middle;
            }
        }
    }
    Some((rails.faces(p, q, way)?, throat))
}

impl Rails {
    /// The rails from `p` to `q`, those out over the floor reaching on by `arms` ([`turning`]).
    ///
    /// They are cubics (along a side whose wall toe stays `level` straight ones of two points). The places the
    /// face starts and ends at, and the conics' weights, ease from the one section's to the other's by a
    /// factor of three degrees more, so that every section between is tangent to the parts as they are.
    fn between(p: &Place, q: &Place, way: Way, up: P3, arms: f64, level: bool) -> Option<Self> {
        let weight = match way {
            Way::Side(_) => 1.0,
            Way::Corner([a, b]) => ((1.0 + dot(a, b)) / 2.0).max(0.0).sqrt(),
            Way::Bend(_, turn) => (0.5 * turn).det_cos(),
        };
        let rail = |from: P3, to: P3| -> Option<Vec<HPoint>> {
            match way {
                Way::Side(way) => {
                    let on = dot(sub(to, from), way);
                    let third = scaled(way, on / 3.0);
                    let points = if level {
                        vec![from, to]
                    } else {
                        vec![from, add(from, third), sub(to, third), to]
                    };
                    (on > 0.0).then(|| points.into_iter().map(|p| weighted(p, 1.0)).collect())
                }
                Way::Corner(ways) | Way::Bend(ways, _) => {
                    turning([from, to], ways, weight, up, arms)
                }
            }
        };
        let root = if let Way::Corner(_) = way {
            let inner = (1.0 + 2.0 * weight) / 3.0;
            [1.0, inner, inner, 1.0]
                .map(|w| weighted(p.root, w))
                .to_vec()
        } else if let Way::Bend(ways, _) = way {
            // (the foot itself, whatever the toe does)
            turning([p.root, q.root], ways, weight, up, 0.0)?
        } else {
            rail(p.root, q.root)?
        };
        // up a corner's edge, and up a rounded corner's own lines from the foot: on the wall all the way
        let lifted = |[from, to]: [f64; 2]| -> Vec<HPoint> {
            let climbs = root.iter().zip([from, from, to, to]);
            climbs
                .map(|(r, high)| {
                    let climb = weighted(p.edge, high * r.w);
                    *r + HPoint { w: 0.0, ..climb }
                })
                .collect()
        };
        let (heel, end) = (rail(p.floor[1], q.floor[1])?, rail(p.floor[0], q.floor[0])?);
        let (knee, tip) = if let Way::Side(_) = way {
            (rail(p.wall[1], q.wall[1])?, rail(p.tip, q.tip)?)
        } else {
            let ([knee_p, tip_p], [knee_q, tip_q]) = (p.heights, q.heights);
            (lifted([knee_p, knee_q]), lifted([tip_p, tip_q]))
        };
        let crown = match p.crown.zip(q.crown) {
            Some((from, to)) => Some(rail(from, to)?),
            None => None,
        };

        let (a, b) = (&p.toes, &q.toes);
        let same = |(x, y): (&f64, &f64)| (x - y).abs() < 1e-12;
        let alike =
            a.weights.iter().zip(&b.weights).all(same) && a.shares.iter().zip(&b.shares).all(same);
        let times = |x: f64, y: f64, rail: &[HPoint]| {
            if alike {
                product(&[x], rail)
            } else {
                product(&[x, x, y, y], rail)
            }
        };
        let mixed = |from: &[HPoint], to: &[HPoint], x: f64, y: f64| -> Vec<HPoint> {
            let (one, other) = (times(1.0 - x, 1.0 - y, from), times(x, y, to));
            one.into_iter().zip(other).map(|(p, q)| p + q).collect()
        };
        let (last, first) = crown.as_ref().map_or((&knee, &heel), |c| (c, c));
        let made = |rail: Vec<HPoint>| SpaceBezier::new(&rail);
        let leaves = made(mixed(&heel, last, a.shares[0], b.shares[0]))?;
        let comes = made(mixed(first, &knee, a.shares[1], b.shares[1]))?;
        Some(Self {
            root: made(times(1.0, 1.0, &root))?,
            end: made(times(1.0, 1.0, &end))?,
            heel: made(times(a.weights[0], b.weights[0], &heel))?,
            leaves,
            crown: match &crown {
                Some(crown) => Some(made(times(a.weights[1], b.weights[1], crown))?),
                None => None,
            },
            comes,
            knee: made(times(a.weights[2], b.weights[2], &knee))?,
            tip: made(times(1.0, 1.0, &tip))?,
        })
    }

    /// The least way from the foot to the face, and to where the floor toe's tangents meet.
    fn least(&self) -> Option<(f64, f64)> {
        let face = |u: f64, [from, to]: [f64; 2]| -> Option<Vec<P3>> {
            let across = [Some(&self.leaves), self.crown.as_ref(), Some(&self.comes)];
            let across: Vec<HPoint> = across
                .into_iter()
                .flatten()
                .map(|rail| bezier_point(rail.ctrl(), u))
                .collect();
            let chords = if self.crown.is_some() { THROAT_ARCH } else { 1 };
            let at = |k: usize| {
                let share = from + (to - from) * k as f64 / chords as f64;
                bezier_point(&across, share).project()
            };
            (0..=chords).map(|k| at(k).map(<P3>::from)).collect()
        };
        // (one place: a chord of no length)
        let heel = |u: f64, _: [f64; 2]| self.heel.point(u).map(|p| vec![<P3>::from(p); 2]);
        Some((self.nearest(face)?, self.nearest(heel)?))
    }

    /// The least way from the foot to the chords `across` gives at a place along the skin, over a part of the
    /// section there (from its floor toe, 0, to its wall toe, 1): at each place from the foot's own nearest
    /// point, for on a large corner the foot's places stand further apart than the throat is wide. Then once
    /// more as finely beside the nearest places that lie lower than those next to them, and beside the skin's
    /// two ends: there it is a section's own, and hides one a little less close by.
    fn nearest(&self, across: impl Fn(f64, [f64; 2]) -> Option<Vec<P3>>) -> Option<f64> {
        let foot = |v: f64| self.root.point(v).map(<P3>::from);
        let apart = 1.0 / THROAT_FOOT as f64;
        let places = (0..=THROAT_FOOT).map(|k| {
            let v = k as f64 * apart;
            Some((v, foot(v)?))
        });
        let places = places.collect::<Option<Vec<(f64, P3)>>>()?;
        // (squared: near its least it goes with the square of the way along the foot)
        let own = |u: f64| -> Option<f64> {
            let line = across(u, [0.0, 1.0])?;
            let off = |v: f64| Some(off_chords(&line, foot(v)?));
            let read = places.iter().map(|(v, p)| (off_chords(&line, *p), *v));
            let (least, first) = read.min_by(|a, b| a.0.total_cmp(&b.0))?;
            let mut at = first;
            let mut reach = apart;
            for _ in 0..THROAT_STEPS {
                at = at.clamp(reach, 1.0 - reach);
                let (before, here, after) = (off(at - reach)?, off(at)?, off(at + reach)?);
                let bend = before - 2.0 * here + after;
                if bend > 0.0 {
                    at += reach * (0.5 * (before - after) / bend).clamp(-1.0, 1.0);
                }
                reach *= 0.125;
            }
            let found = off(at)?;
            let (least, at) = if found < least {
                (found, at)
            } else {
                (least, first)
            };
            let chords = line.len().saturating_sub(1);
            if chords < 2 {
                return Some(least);
            }
            // (the chords of a hollow face lie outside it, and would pass a throat a little too small: once more in chords as
            // many, beside the nearest of their ends)
            let p = foot(at)?;
            let apart = |q: P3| dot(sub(q, p), sub(q, p));
            let ends = line.iter().map(|q| apart(*q)).enumerate();
            let (near, _) = ends.min_by(|a, b| a.1.total_cmp(&b.1))?;
            let beside = [near.saturating_sub(1), (near + 1).min(chords)];
            Some(off_chords(
                &across(u, beside.map(|k| k as f64 / chords as f64))?,
                p,
            ))
        };
        // the least of the places up to `reach` to either side of `about`
        let read = |about: f64, reach: f64| -> Option<f64> {
            let mut near = f64::INFINITY;
            for k in 0..=THROAT_FACE {
                let u = about + reach * (2.0 * k as f64 / THROAT_FACE as f64 - 1.0);
                near = near.min(own(u.clamp(0.0, 1.0))?);
            }
            Some(near)
        };
        let next = 1.0 / THROAT_FACE as f64;
        let first = (0..=THROAT_FACE).map(|k| own(k as f64 * next));
        let first = first.collect::<Option<Vec<f64>>>()?;
        // (each place no further off than the two beside it: the skin can come near at more than one)
        let low = |k: &usize| {
            let here = first.get(*k);
            let beside = [k.checked_sub(1), Some(k + 1)]
                .into_iter()
                .flatten()
                .filter_map(|n| first.get(n));
            here.is_some_and(|here| beside.into_iter().all(|other| here <= other))
        };
        let mut lows: Vec<usize> = (0..=THROAT_FACE).filter(low).collect();
        lows.sort_by(|a, b| {
            let off = |k: &usize| first.get(*k).copied().unwrap_or(f64::INFINITY);
            off(a).total_cmp(&off(b))
        });
        let lows = lows.into_iter().take(THROAT_LOWS).map(|k| k as f64 * next);
        let half = 0.5 * next;
        let mut least = f64::INFINITY;
        for (about, reach) in lows
            .map(|at| (at, next))
            .chain([(half, half), (1.0 - half, half)])
        {
            least = least.min(read(about, reach)?);
        }
        least.is_finite().then(|| least.sqrt())
    }

    /// The faces those rails span from `p` to `q`.
    fn faces(&self, p: &Place, q: &Place, way: Way) -> Option<Vec<RingFace>> {
        let Self {
            root,
            end,
            heel,
            leaves,
            crown,
            comes,
            knee,
            tip,
        } = *self;
        let mut face = vec![leaves, comes];
        if let Some(crown) = crown {
            face.insert(1, crown);
        }

        let ([toe_p, face_p, top_p], [toe_q, face_q, top_q]) = (p.curves()?, q.curves()?);
        let patch = |edges: Vec<SpaceBezier>, rows: Vec<SpaceBezier>| RingFace {
            edges,
            rows: Some(rows),
        };
        let flat = |edges: Vec<SpaceBezier>| RingFace { edges, rows: None };
        let (out_q, in_p) = (line_of(q.root, q.floor[0])?, line_of(p.floor[0], p.root)?);
        let mut floor = vec![out_q, end.reversed(), in_p];
        let mut top = vec![comes, top_q, top_p.reversed()];
        if !matches!(way, Way::Corner(_)) {
            floor.push(root);
            top.insert(2, tip.reversed());
        }
        let long = |curve: &SpaceBezier| {
            let way = sub(<P3>::from(curve.end()), <P3>::from(curve.start()));
            dot(way, way) > 1e-18
        };
        // (toes that do not run out end at one point of a sharp corner's edge where both sides are as high)
        let outline = [leaves, face_q, comes.reversed(), face_p.reversed()];
        let outline: Vec<SpaceBezier> = outline.into_iter().filter(long).collect();
        // (a side whose wall toe comes down, or whose floor toe comes in, is no flat face)
        let same = |a: f64, b: f64| (a - b).abs() < 1e-12;
        let level = same(p.knee(), q.knee()) && same(p.toes.floor[1][0], q.toes.floor[1][0]);
        let skin = if crown.is_none() && level && matches!(way, Way::Side(_)) {
            flat(outline)
        } else {
            patch(outline, face)
        };
        let mut faces = if p.toes.sharp {
            vec![flat(floor), skin]
        } else {
            vec![
                flat(floor),
                patch(
                    vec![end, toe_q, leaves.reversed(), toe_p.reversed()],
                    vec![end, heel, leaves],
                ),
                skin,
                patch(top, vec![comes, knee, tip]),
            ]
        };
        let wall = |tip: SpaceBezier| -> Option<Vec<SpaceBezier>> {
            let (down, back) = (line_of(q.tip, q.root)?, line_of(p.root, p.tip)?);
            Some(vec![tip, down, root.reversed(), back])
        };
        match way {
            Way::Side(_) => faces.push(flat(wall(tip)?)),
            Way::Bend(..) => faces.push(patch(wall(tip)?, vec![tip, root])),
            Way::Corner(_) => {}
        }
        Some(faces)
    }
}

/// The point `p` of a section at `at` on the foot, `out` over the floor from there; what lies up the
/// wall is carried along the foot with `edge`, a line on the wall by how far it goes for each step up.
#[must_use]
pub fn placed(at: P3, out: P3, edge: P3, p: P2) -> P3 {
    let side = sub(edge, scaled(out, dot(edge, out)));
    add(add(at, scaled(out, p[0])), scaled(side, p[1]))
}

/// One side of a ring where it comes to a corner.
#[derive(Clone, Copy, Debug)]
pub struct Side<'s> {
    /// The way out over the floor.
    pub out: P3,
    /// The way on round the foot.
    pub along: P3,
    /// The wall's normal.
    pub normal: P3,
    /// Its section.
    pub section: &'s Section,
}

/// How the skin goes round a sharp corner.
#[derive(Clone, Debug)]
struct Round {
    /// Each side's toe on the floor, the point their lines meet at, and that conic's weight.
    feet: [P3; 2],
    meet: P3,
    weight: f64,
    outs: [P3; 2],
    cos: f64,
    /// Each side's nodes: how far from its toe to the tip, and how high over that line.
    nodes: [Vec<P2>; 2],
    /// The way each side's skin looks: out and up.
    looks: [P2; 2],
    up: P3,
    tip: P3,
    high: f64,
    depth: f64,
}

/// A sharp corner of the foot between two sides of a ring.
#[derive(Clone, Debug)]
pub struct Corner {
    /// The corner on the floor, or as deep under it as the ring runs.
    pub root: P3,
    /// Where the lower side's toe line meets the corner's edge.
    pub low: P3,
    /// The tip: where the two skins meet on the higher side's toe line. `low` where both are level.
    pub tip: P3,
    /// Whether both sides are as high.
    pub level: bool,
    /// Whether the first side is the higher one.
    pub first_high: bool,
    /// Each side's nodes there.
    pub seams: [Vec<P3>; 2],
    round: Option<Round>,
}

/// `s` with no slope at 0 and at 1.
fn eased(s: f64) -> f64 {
    s * s * (3.0 - 2.0 * s)
}

impl Corner {
    /// The corner at `at` of a foot on a floor of unit normal `up`, from the first of `sides` to the
    /// second, run on `depth` under the floor. `mitred`: the two skins run on to the ridge where
    /// they cross. So they are, whatever is asked, where the walls lean unlike each other and turn
    /// more than square: a rounded skin would cut into the lower wall there. `None` for a skin that
    /// is not `straight` at such a corner, and at an inside corner.
    #[must_use]
    pub fn new(
        at: P3,
        up: P3,
        sides: [Side; 2],
        depth: f64,
        mitred: bool,
        straight: bool,
    ) -> Option<Self> {
        let [p, q] = sides;
        if dot(q.along, p.out) > -1e-6 {
            return None;
        }
        let edge = cross(p.normal, q.normal);
        let climb = dot(edge, up);
        let cos = dot(p.out, q.out);
        let square = 1.0 - cos * cos;
        if climb.abs() < 1e-6 || square < 1e-9 {
            return None;
        }
        let edge = scaled(edge, 1.0 / climb);
        let first_high = p.section.top[1] >= q.section.top[1];
        let (tall, short) = if first_high { (p, q) } else { (q, p) };
        let (high, lower) = (tall.section.top[1], short.section.top[1]);
        let is_level = high - lower < 1e-9;
        let low = add(at, scaled(edge, lower));
        let tip = if is_level {
            low
        } else {
            let out =
                short.section.foot + (short.section.top[0] - short.section.foot) * high / lower;
            let over = add(
                at,
                add(scaled(tall.out, tall.section.top[0]), scaled(up, high)),
            );
            let on = (out - dot(sub(over, at), short.out)) / dot(tall.along, short.out);
            add(over, scaled(tall.along, on))
        };
        // where the lines `x` out from the first side and `y` from the second cross, `z` up
        let meet = |x: f64, y: f64, z: f64| {
            let (a, b) = ((x - cos * y) / square, (y - cos * x) / square);
            add(
                add(at, scaled(up, z)),
                add(scaled(p.out, a), scaled(q.out, b)),
            )
        };
        let wraps = is_level || cos > -1e-6;
        if !wraps && !straight {
            return None;
        }
        let root = sub(at, scaled(edge, depth));
        let corner = |seams: [Vec<P3>; 2], round: Option<Round>| {
            Some(Self {
                root,
                low,
                tip,
                level: is_level,
                first_high,
                seams,
                round,
            })
        };
        // (level toes alone are not enough: a leg over a rounded edge, or walls leaning unlike each
        // other, have their other nodes at other heights)
        let mut pairs = p.section.nodes.iter().zip(&q.section.nodes);
        let alike = is_level && pairs.all(|(a, b)| (a[1] - b[1]).abs() < 1e-9);
        if !wraps || (mitred && (alike || straight)) {
            if alike {
                let each = p.section.nodes.iter().zip(&q.section.nodes);
                let ridge: Vec<P3> = each.map(|(a, b)| meet(a[0], b[0], a[1])).collect();
                return corner([ridge.clone(), ridge], None);
            }
            let under = |s: &Section| s.foot + (s.top[0] - s.foot) * -depth / s.top[1];
            let ridge = vec![meet(under(p.section), under(q.section), -depth), tip];
            return corner([ridge.clone(), ridge], None);
        }
        // each side's nodes by the line from its toe to the tip
        let by_line = |s: &Section| -> Option<(Vec<P2>, P2)> {
            let line = sub2(s.top, [s.foot, 0.0]);
            let along = unit2(line)?;
            let look = [along[1], -along[0]];
            let far = length2(line) * high / s.top[1];
            let place = |n: &P2| {
                let v = sub2(*n, [s.foot, 0.0]);
                [dot2(v, along) / far, dot2(v, look)]
            };
            Some((s.nodes.iter().map(place).collect(), look))
        };
        let ((a, look_a), (b, look_b)) = (by_line(p.section)?, by_line(q.section)?);
        let round = Round {
            feet: [
                add(at, scaled(p.out, p.section.foot)),
                add(at, scaled(q.out, q.section.foot)),
            ],
            meet: meet(p.section.foot, q.section.foot, 0.0),
            weight: ((1.0 + cos) / 2.0).max(0.0).sqrt(),
            outs: [p.out, q.out],
            cos,
            nodes: [a, b],
            looks: [look_a, look_b],
            up,
            tip,
            high,
            depth,
        };
        let seams = [round.points(0.0)?, round.points(1.0)?];
        corner(seams, Some(round))
    }

    /// Whether its edge leans on the floor of unit normal `up`.
    #[must_use]
    pub fn leans(&self, up: P3) -> bool {
        let edge = sub(self.low, self.root);
        dot(edge, edge) > dot(edge, up) * dot(edge, up) * (1.0 + 1e-12)
    }

    /// Whether the skin goes round the corner, rather than up to a ridge.
    #[must_use]
    pub fn is_round(&self) -> bool {
        self.round.is_some()
    }

    /// The skin's nodes `s` of the way round the corner (0 to 1). `None` for a mitred one.
    #[must_use]
    pub fn points(&self, s: f64) -> Option<Vec<P3>> {
        self.round.as_ref()?.points(s)
    }

    /// The points the skin of side `side` (0 or 1) runs on through past its last node, up to the
    /// lower side's own wall: along the higher side's wall from the tip down the edge.
    #[must_use]
    pub fn over(&self, side: usize) -> Vec<P3> {
        let high = (side == 0) == self.first_high;
        let Some(last) = self.seams.get(side).and_then(|s| s.last()) else {
            return Vec::new();
        };
        let near = |a: P3, b: P3| dot(sub(a, b), sub(a, b)) < 1e-12;
        if self.level || high || near(*last, self.low) {
            Vec::new()
        } else if near(*last, self.tip) {
            vec![self.low]
        } else {
            vec![self.tip, self.low]
        }
    }
}

impl Round {
    fn points(&self, s: f64) -> Option<Vec<P3>> {
        let (a, b, c) = (
            (1.0 - s) * (1.0 - s),
            2.0 * self.weight * s * (1.0 - s),
            s * s,
        );
        let mixed = |p: P3, q: P3, r: P3| {
            scaled(
                add(add(scaled(p, a), scaled(q, b)), scaled(r, c)),
                1.0 / (a + b + c),
            )
        };
        let [first, last] = self.outs;
        let on = mixed(self.feet[0], self.meet, self.feet[1]);
        let out = mixed(
            first,
            scaled(add(first, last), 1.0 / (1.0 + self.cos)),
            last,
        );
        let g = eased(s);
        let mix = |p: P2, q: P2| add2(scaled2(p, 1.0 - g), scaled2(q, g));
        let look = unit2(mix(self.looks[0], self.looks[1]))?;
        let away = add(scaled(out, look[0]), scaled(self.up, look[1]));
        let [one, other] = &self.nodes;
        let points = one.iter().zip(other).enumerate().map(|(k, (p, q))| {
            let [mut t, over] = mix(*p, *q);
            if k == 0 {
                // on one level all the way round
                t = (-self.depth - over * look[1]) / self.high;
            }
            add(between(on, self.tip, t), scaled(away, over))
        });
        Some(points.collect())
    }
}

/// A rounded corner of a foot: a piece of a cylinder the floor cuts, upright or leaning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bend {
    /// A point of the cylinder's axis.
    pub origin: P3,
    /// The unit axis.
    pub axis: P3,
    /// The cylinder's radius.
    pub radius: f64,
    /// The way out from the axis where the foot's edge starts.
    pub first: P3,
    /// The angle the foot's edge turns through about the axis.
    pub turn: f64,
    /// The floor's unit normal.
    pub up: P3,
    /// How high along it the floor lies.
    pub floor: f64,
    /// The wall looks at the axis: a window's rounded corner, not a post's.
    pub inside: bool,
}

impl Bend {
    /// The bend whose foot runs through `points` (its start, a point between and its end) on a
    /// floor of unit normal `up`. `None` for a cylinder that does not go through the floor, and an
    /// edge that turns back.
    #[must_use]
    pub fn through(origin: P3, axis: P3, radius: f64, up: P3, points: [P3; 3]) -> Option<Self> {
        let axis = unit(axis)?;
        if dot(axis, up).abs() < 1e-3 || radius < 1e-6 {
            return None;
        }
        let [a, b, c] = points;
        let out = |p: P3| unit(level(sub(p, origin), axis));
        let (first, middle, last) = (out(a)?, out(b)?, out(c)?);
        let angle = |p: P3, q: P3| dot(cross(p, q), axis).det_atan2(dot(p, q));
        let (one, two) = (angle(first, middle), angle(middle, last));
        (one * two > 0.0).then_some(Self {
            origin,
            axis,
            radius,
            first,
            turn: one + two,
            up,
            floor: dot(a, up),
            inside: false,
        })
    }

    /// Along the cylinder, for each step up from the floor.
    #[must_use]
    pub fn edge(&self) -> P3 {
        scaled(self.axis, 1.0 / dot(self.axis, self.up))
    }

    /// How many pieces a skin round `turn` of it is laid in, its leg on the floor `leg` wide, where that
    /// one's rails reach on for its throat ([`skin_between`]): one, or more where its toe on the floor,
    /// about half way out from its round to where its two ends' ways meet, would stand out by more than
    /// that leg.
    #[must_use]
    pub fn pieces(&self, turn: f64, leg: f64) -> usize {
        let out = |pieces: usize| {
            let half = 0.5 * turn.abs() / pieces as f64;
            0.5 * (self.radius + leg) * (1.0 / half.det_cos() - 1.0)
        };
        let fits = (1..BEND_PIECES).find(|pieces| out(*pieces) <= leg);
        fits.unwrap_or(BEND_PIECES)
    }

    /// The unit way the foot's edge runs on, `angle` round from its start.
    #[must_use]
    pub fn way(&self, angle: f64) -> Option<P3> {
        let out = level(turned(self.first, self.axis, angle), self.up);
        let on = unit(cross(self.up, out))?;
        Some(scaled(on, (self.turn * dot(self.axis, self.up)).signum()))
    }

    /// The foot's point `angle` round from its start, and the wall's normal there.
    #[must_use]
    pub fn root(&self, angle: f64) -> (P3, P3) {
        let out = turned(self.first, self.axis, angle);
        let on = add(self.origin, scaled(out, self.radius));
        (
            add(on, scaled(self.edge(), self.floor - dot(on, self.up))),
            if self.inside { scaled(out, -1.0) } else { out },
        )
    }
}

/// The curves the points `f` gives trace from `from` to `to`, each as `pieces` cubic Bézier pieces
/// end to end along its rates (its control points, `3 * pieces + 1` of them). `None` where `f` gives
/// none, or not as many everywhere.
pub fn curves(
    f: impl Fn(f64) -> Option<Vec<P3>>,
    from: f64,
    to: f64,
    pieces: usize,
) -> Option<Vec<Vec<P3>>> {
    let h = (to - from) / pieces.max(1) as f64;
    let step = 1e-4 * (to - from);
    let mut rows: Vec<(Vec<P3>, Vec<P3>)> = Vec::new();
    for k in 0..=pieces {
        let at = if k == pieces { to } else { from + h * k as f64 };
        let (before, on, after) = (f(at - step)?, f(at)?, f(at + step)?);
        if before.len() != on.len() || after.len() != on.len() {
            return None;
        }
        let arm = |(p, q): (&P3, &P3)| scaled(sub(*q, *p), h / (6.0 * step));
        rows.push((on, before.iter().zip(&after).map(arm).collect()));
    }
    let count = rows.first()?.0.len();
    (0..count)
        .map(|i| {
            let mut out: Vec<P3> = Vec::new();
            let mut last: Option<(P3, P3)> = None;
            for (points, arms) in &rows {
                let (p, arm) = (*points.get(i)?, *arms.get(i)?);
                if let Some((q, before)) = last {
                    out.extend([add(q, before), sub(p, arm)]);
                }
                out.push(p);
                last = Some((p, arm));
            }
            Some(out)
        })
        .collect()
}

/// Whether the line through `line` keeps out of the strip `by` wide round the closed outline `round`,
/// a convex one whose last point joins on to its first, both on a flat face of unit normal `up`: all
/// of it that far out from the outline, or inside it.
#[must_use]
pub fn stays_clear(line: &[P3], round: &[P3], up: P3, by: f64) -> bool {
    let Some(&first) = round.first() else {
        return false;
    };
    let next = round.iter().cycle().skip(1);
    let sides: Vec<[P3; 2]> = round.iter().zip(next).map(|(a, b)| [*a, *b]).collect();
    // how far `p` lies to the left of the way from `a` to `b`, times that way's length
    let left = |[a, b]: [P3; 2], p: P3| dot(cross(sub(b, a), sub(p, a)), up);
    let way = sides
        .iter()
        .map(|side| left(*side, first))
        .sum::<f64>()
        .signum();
    let inside = |p: P3| sides.iter().all(|side| way * left(*side, p) >= 0.0);
    let near = |p: P3, [a, b]: [P3; 2]| {
        let on = sub(b, a);
        let share = dot(sub(p, a), on) / dot(on, on).max(f64::MIN_POSITIVE);
        let off = sub(p, between(a, b, share.clamp(0.0, 1.0)));
        dot(off, off) < by * by
    };
    line.windows(2).all(|w| {
        let &[p, q] = w else { return true };
        if inside(p) && inside(q) {
            return true;
        }
        // (a line lies between the two, or they cross)
        let past =
            |on: [P3; 2], points: &[P3], to: f64| points.iter().all(|x| to * left(on, *x) <= 0.0);
        let apart = sides.iter().any(|side| past(*side, &[p, q], way))
            || past([p, q], round, 1.0)
            || past([p, q], round, -1.0);
        apart
            && !sides
                .iter()
                .any(|side| near(p, *side) || near(q, *side) || near(side[0], [p, q]))
    })
}

/// The sides of the closed outline `round`, a convex one whose last point joins on to its first, on a
/// flat face of unit normal `up`: each with its inside to the left.
fn sides_left(round: &[P3], up: P3) -> Vec<[P3; 2]> {
    let Some(&first) = round.first() else {
        return Vec::new();
    };
    let next = round.iter().cycle().skip(1);
    let sides: Vec<[P3; 2]> = round.iter().zip(next).map(|(a, b)| [*a, *b]).collect();
    let area: f64 = sides
        .iter()
        .map(|[a, b]| dot(cross(sub(*a, first), sub(*b, first)), up))
        .sum();
    if area < 0.0 {
        sides.into_iter().map(|[a, b]| [b, a]).collect()
    } else {
        sides
    }
}

/// How far `p` lies to the left of the line from `a` to `b`, on a flat face of unit normal `up`.
fn left_of([a, b]: [P3; 2], p: P3, up: P3) -> Option<f64> {
    Some(dot(cross(unit(sub(b, a))?, sub(p, a)), up))
}

/// Whether the line through `line` stays out of the closed outline `round` (as [`stays_clear`] has the
/// two): it runs beside it at most.
#[must_use]
pub fn stays_out(line: &[P3], round: &[P3], up: P3) -> bool {
    const BESIDE: f64 = 1e-9;
    let sides = sides_left(round, up);
    line.windows(2).all(|w| {
        let &[p, q] = w else { return true };
        // (all of `points` on one side of a line: `to` 1 its right, -1 its left)
        let past = |on: [P3; 2], points: &[P3], to: f64| {
            points
                .iter()
                .all(|x| left_of(on, *x, up).is_some_and(|d| to * d <= BESIDE))
        };
        sides.iter().any(|side| past(*side, &[p, q], 1.0))
            || past([p, q], round, 1.0)
            || past([p, q], round, -1.0)
    })
}

/// Whether a strip `by` wide has room all along the inside of the closed outline `round` (as
/// [`stays_clear`] has it): nowhere does it reach the strip along another side.
#[must_use]
pub fn room_inside(round: &[P3], up: P3, by: f64) -> bool {
    // (round a rounded corner the points stand on an arc, a hair nearer to the side beside theirs)
    const ON_AN_ARC: f64 = 0.99;
    let sides = sides_left(round, up);
    sides.len() > 2
        && sides.iter().all(|&[a, b]| {
            let Some(way) = unit(sub(b, a)) else {
                return false;
            };
            let over = scaled(cross(up, way), by);
            [a, b].into_iter().all(|p| {
                let toe = add(p, over);
                sides
                    .iter()
                    .all(|side| left_of(*side, toe, up).is_some_and(|d| d >= ON_AN_ARC * by))
            })
        })
}

/// Which of the faces of one closed skin to turn over, so that all look to one side: `loops` are
/// their outlines, each edge its start, its middle and its end. The first face stays as it is.
/// `None` where an edge is not shared by just two faces, or the faces hang together in no such way.
#[must_use]
pub fn one_sided(loops: &[Vec<[P3; 3]>]) -> Option<Vec<bool>> {
    const SAME: f64 = 1e-5;
    let mut points: Vec<P3> = Vec::new();
    let mut place = |p: P3| {
        let near = |q: &P3| p.iter().zip(q).all(|(a, b)| (a - b).abs() < SAME);
        points.iter().position(near).unwrap_or_else(|| {
            points.push(p);
            points.len() - 1
        })
    };
    // each edge's two uses: the face, and whether it runs from the lower end
    let mut uses: std::collections::BTreeMap<[usize; 3], Vec<(usize, bool)>> =
        std::collections::BTreeMap::new();
    for (face, edges) in loops.iter().enumerate() {
        for [a, middle, b] in edges {
            let (i, m, j) = (place(*a), place(*middle), place(*b));
            uses.entry([i.min(j), m, i.max(j)])
                .or_default()
                .push((face, i < j));
        }
    }
    let mut beside: Vec<Vec<(usize, bool)>> = vec![Vec::new(); loops.len()];
    for pair in uses.values() {
        let &[(f, a), (g, b)] = pair.as_slice() else {
            return None;
        };
        beside.get_mut(f)?.push((g, a == b));
        beside.get_mut(g)?.push((f, a == b));
    }
    let mut over: Vec<Option<bool>> = vec![None; loops.len()];
    *over.first_mut()? = Some(false);
    let mut open = vec![0];
    while let Some(face) = open.pop() {
        let mine = (*over.get(face)?)?;
        for &(next, same_way) in beside.get(face)? {
            let wanted = mine != same_way;
            match over.get_mut(next)? {
                Some(had) if *had != wanted => return None,
                Some(_) => {}
                unset => {
                    *unset = Some(wanted);
                    open.push(next);
                }
            }
        }
    }
    over.into_iter().collect()
}

/// A free end of a bead with this section: where its corner ends, the unit way `out` of the bead there, the nodes of its skin from toe
/// to toe, and how much of the bead a shaped end may take.
pub struct FreeEnd<'a> {
    /// The end of the corner between the two parts.
    pub root: P3,
    /// The way on past it, unit.
    pub out: P3,
    /// The skin's nodes there.
    pub nodes: &'a [P3],
    /// The longest a shaped end may be.
    pub room: f64,
}

impl FreeEnd<'_> {
    /// The unit way the bead stands out of its corner, square to the line from toe to toe.
    fn raised(&self) -> Option<P3> {
        let (first, last) = (self.nodes.first()?, self.nodes.last()?);
        let way = unit(cross(self.out, sub(*last, *first)))?;
        Some(if dot(way, sub(*first, self.root)) < 0.0 {
            scaled(way, -1.0)
        } else {
            way
        })
    }

    /// The way into what is left of the bead where it falls to its corner over as much length as it stands high there: the plane through
    /// the corner's end and square to it is the fall. And whether it is steeper for want of room.
    #[must_use]
    pub fn fall(&self) -> Option<(P3, bool)> {
        let raised = self.raised()?;
        let stands = self.nodes.iter().map(|p| dot(sub(*p, self.root), raised));
        let high = stands.fold(0.0, f64::max);
        let long = high.min(self.room);
        let into = scaled(add(scaled(self.out, high), scaled(raised, long)), -1.0);
        (long > 0.0).then_some((into, high > self.room))
    }

    /// The half ellipsoid that ends the bead rounded, as long as its toes lie from the corner: its middle on the corner, and the placement
    /// of a ball of 1 as it. And whether it is shorter for want of room.
    #[must_use]
    pub fn round(&self) -> Option<(P3, [[f64; 4]; 4], bool)> {
        let raised = self.raised()?;
        let off = self.nodes.iter().map(|p| length(sub(*p, self.root)));
        let reach = off.fold(0.0, f64::max);
        let long = reach.min(self.room);
        let middle = add(self.root, scaled(self.out, -long));
        let axis = |v: P3, k: f64| [v[0] * k, v[1] * k, v[2] * k, 0.0];
        let place = [
            axis(self.out, long),
            axis(raised, reach),
            axis(cross(self.out, raised), reach),
            [middle[0], middle[1], middle[2], 1.0],
        ];
        (long > 0.0).then_some((middle, place, reach > self.room))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Legs of 3√2 along x and z, so 3 high, ending at y = 10: it falls 1 in 1, or from 3 high within 1.5; rounded it ends in a ball of
    /// 3√2, or in half an ellipsoid 1.5 long.
    #[test]
    fn a_free_end_falls_and_rounds_w979zt() {
        let leg = 18.0_f64.sqrt();
        let nodes = [[leg, 10.0, 0.0], [0.0, 10.0, leg]];
        let end = |room: f64| FreeEnd {
            root: [0.0, 10.0, 0.0],
            out: [0.0, 1.0, 0.0],
            nodes: &nodes,
            room,
        };
        let half = 0.5_f64.sqrt();
        let (into, steeper) = end(20.0).fall().unwrap();
        assert!(length(sub(into, [-3.0 * half, -3.0, -3.0 * half])) < 1e-12 && !steeper);
        let (into, steeper) = end(1.5).fall().unwrap();
        assert!(length(sub(into, [-1.5 * half, -3.0, -1.5 * half])) < 1e-12 && steeper);
        let (middle, place, shorter) = end(20.0).round().unwrap();
        assert!(length(sub(middle, [0.0, 10.0 - leg, 0.0])) < 1e-12 && !shorter);
        assert!((place[0][1] - leg).abs() < 1e-12 && (place[1][0] - 3.0).abs() < 1e-12);
        let (middle, place, shorter) = end(1.5).round().unwrap();
        assert!(length(sub(middle, [0.0, 8.5, 0.0])) < 1e-12 && shorter);
        assert!((place[0][1] - 1.5).abs() < 1e-12 && (place[1][0] - 3.0).abs() < 1e-12);
    }

    const FLAT: Shape = Shape {
        bow: 0.0,
        run_out: None,
        tip: true,
    };
    const UP: P3 = [0.0, 0.0, 1.0];

    fn far(a: P3, b: P3) -> f64 {
        dot(sub(a, b), sub(a, b)).sqrt()
    }

    /// The section of a throat of 3 on a wall whose angle over the floor has the cosine `cos`.
    fn throat(cos: f64, shape: &Shape) -> Section {
        let leg = 3.0 / ((1.0 + cos) / 2.0).sqrt();
        section([cos, (1.0 - cos * cos).sqrt()], [leg; 2], shape, 0.0, 0.0).unwrap()
    }

    /// The corner of a post leaning 45 degrees away from the first side's bead, the second side
    /// upright along the lean: the tip 1.30 in on the leaning wall, both seams on their sides.
    #[test]
    fn a_leaning_corner_s_tip_lies_on_the_higher_wall() {
        let s = 0.5_f64.sqrt();
        let (back, side) = (throat(-s, &FLAT), throat(0.0, &FLAT));
        let sides = [
            Side {
                out: [-1.0, 0.0, 0.0],
                along: [0.0, -1.0, 0.0],
                normal: [-s, 0.0, s],
                section: &back,
            },
            Side {
                out: [0.0, -1.0, 0.0],
                along: [1.0, 0.0, 0.0],
                normal: [0.0, -1.0, 0.0],
                section: &side,
            },
        ];
        let c = Corner::new([0.0; 3], UP, sides, 0.0, false, true).unwrap();
        assert!(c.is_round() && c.first_high && !c.level);
        assert!(far(c.tip, [5.5433, 1.3007, 5.5433]) < 1e-3, "{:?}", c.tip);
        assert!(far(c.low, [4.2426, 0.0, 4.2426]) < 1e-3, "{:?}", c.low);
        assert!(far(c.seams[0][0], [-7.8394, 0.0, 0.0]) < 1e-3);
        assert!(far(c.seams[1][0], [0.0, -4.2426, 0.0]) < 1e-3);
        assert!(far(c.seams[1][2], c.low) < 1e-9 && c.over(0).is_empty() && c.over(1).is_empty());
        // on the floor all the way round, outside the straight line between the toes
        let middle = c.points(0.5).unwrap();
        assert!(middle[0][2].abs() < 1e-12 && middle[0][0] / 7.8394 + middle[0][1] / 4.2426 < -1.3);
    }

    /// W244: toes that do not run out, round the corner of a wall that leans and one that does not, both as high there as the higher one:
    /// the skin is one patch from the floor to one point of the corner's edge, flat or arched, each section at its ends the side's own, and
    /// leaves and comes in along the sides at every height. The lower side comes down to its own height in one patch more, which goes along
    /// the side at both ends too, and its wall toe stays on the wall. From there on the side is as it was, and a flat one flat.
    #[test]
    fn a_skin_with_plain_toes_has_one_tip_at_a_corner_w244() {
        for (cos, bow) in [
            (-0.34, 0.0),
            (-0.34, 0.8),
            (-0.34, -0.5),
            (0.34, 0.0),
            (0.34, 0.8),
            (0.34, -0.5),
            (0.0, 0.8),
        ] {
            let shape = Shape {
                bow,
                run_out: None,
                tip: true,
            };
            let rise = |cos: f64| (1.0 - cos * cos).sqrt();
            let leg = |cos: f64| (3.0 - bow.min(0.0)) / ((1.0 + cos) / 2.0_f64).sqrt();
            let up = |cos: f64| [cos, rise(cos)];
            let own = [cos, 0.0].map(|cos| Toes::new(up(cos), [leg(cos); 2], &shape).unwrap());
            let top = own[0].top().max(own[1].top());
            let raised =
                [cos, 0.0].map(|cos| Toes::raised(up(cos), [leg(cos); 2], top, &shape).unwrap());
            // how high the face is over the line between its toes, and the angle it meets the wall at
            let arc = |toes: &Toes| -> (f64, f64) {
                let (a, b) = (toes.floor[0], toes.wall[2]);
                let Some(crown) = toes.crown else {
                    return (0.0, 0.0);
                };
                let (line, goes) = (unit2(sub2(a, b)).unwrap(), unit2(sub2(crown, b)).unwrap());
                let turn = cross2(line, goes).det_atan2(dot2(goes, line));
                let half = 0.5 * length2(sub2(b, a));
                let wall = scaled2(b, -1.0 / length2(b));
                (
                    half * (0.5 * turn).det_tan(),
                    cross2(goes, wall).abs().det_atan2(dot2(goes, wall)),
                )
            };
            for k in [0, 1] {
                let ((high, at), (own_high, own_at)) = (arc(&raised[k]), arc(&own[k]));
                assert!((own_high - bow).abs() < 1e-9);
                let same = raised[k].top() - own[k].top() < 1e-9;
                let as_own = if bow < 0.0 && !same {
                    (at - own_at).abs() < 1e-9 && high > bow
                } else {
                    (high - bow).abs() < 1e-9
                };
                assert!(as_own, "{cos}, {bow}, {k}: {high} high, {at} for {own_at}");
            }
            let edge = [-cos / rise(cos), 0.0, 1.0];
            let outs = [[-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]];
            let ways = [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0]];
            let places = [0, 1].map(|k| Place::new([0.0; 3], outs[k], edge, &raised[k], top));
            assert!(far(places[0].tip, places[1].tip) < 1e-12);
            // how the skin `rows` goes on at its end `t`: along `way` at every height
            let along = |rows: &[SpaceBezier], t: f64, way: P3| {
                let inwards = if t == 0.0 { 1e-6 } else { 1.0 - 1e-6 };
                for k in 0..=8 {
                    let u = f64::from(k) / 8.0;
                    let on = sub(on_patch(rows, u, inwards), on_patch(rows, u, t));
                    let off = far(on, scaled(way, dot(on, way)));
                    assert!(
                        off < 1e-4 * length(on).max(1e-9),
                        "{cos}, {bow}, {t}, {u}: {on:?}"
                    );
                }
            };
            let (faces, throat) =
                skin_between(&places[0], &places[1], Way::Corner(ways), UP).unwrap();
            assert!(throat > 3.0 - 2e-6, "{cos}, {bow}: {throat}");
            let [floor, skin] = &faces[..] else {
                panic!("{} faces", faces.len())
            };
            assert!(floor.edges.len() == 3 && skin.edges.len() == 3);
            let rows = skin.rows.as_ref().unwrap();
            for (k, t) in [(0, 0.0), (1, 1.0)] {
                along(rows, t, ways[k]);
                // the section there, from toe to toe; a flat one's points lie on the line between them
                let [a, b] = [raised[k].floor[0], raised[k].wall[2]];
                for n in 0..=8 {
                    let u = f64::from(n) / 8.0;
                    let p = on_patch(rows, u, t);
                    let side = sub(edge, scaled(outs[k], dot(edge, outs[k])));
                    // (up the edge, which leans, the section is carried along the side)
                    let back = [dot(p, outs[k]), p[2]];
                    let here = add(scaled(outs[k], back[0]), scaled(side, back[1]));
                    assert!(far(p, here) < 1e-9, "{cos}, {bow}, {k}, {u}");
                    let (chord, wide) = (sub2(b, a), length2(sub2(b, a)));
                    let over = cross2(chord, sub2(back, a)) / -wide;
                    let on = dot2(sub2(back, a), chord) / wide - 0.5 * wide;
                    let bow = arc(&raised[k]).0;
                    let want = if bow == 0.0 {
                        0.0
                    } else {
                        let radius = (wide * wide / 4.0 + bow * bow) / (2.0 * bow);
                        bow - radius + radius.signum() * (radius * radius - on * on).sqrt()
                    };
                    assert!(
                        (over - want).abs() < 1e-9,
                        "{cos}, {bow}, {k}, {u}: {over} for {want}"
                    );
                }
            }
            // each side from the corner to a place 20 along it, or from there: the lower one goes through one place more
            for k in [0, 1] {
                let way = ways[k];
                let lower = own[k].top() < top - 1e-9;
                let off = if k == 0 { -20.0 } else { 20.0 };
                let end = Place::new(scaled(way, off), outs[k], edge, &own[k], own[k].top());
                let (from, to) = if k == 0 {
                    (end, places[0])
                } else {
                    (places[1], end)
                };
                let side = from.along_side(&to, way, outs[k], &own[k]).unwrap();
                assert_eq!(side.len(), if lower { 3 } else { 2 }, "{cos}, {bow}, {k}");
                let place = side[1];
                if lower {
                    let on = |p: P3, q: P3| dot(sub(p, q), way).abs();
                    let (root, tip) = (on(place.root, [0.0; 3]), on(place.tip, places[k].tip));
                    assert!(
                        (root.min(tip) - top).abs() < 1e-12,
                        "{cos}, {bow}, {k}: {root} {tip}"
                    );
                    assert!((place.tip[2] - own[k].top()).abs() < 1e-12);
                }
                // (the piece at the corner)
                let (from, to) = if k == 0 {
                    (side[side.len() - 2], to)
                } else {
                    (from, place)
                };
                let (faces, throat) = skin_between(&from, &to, Way::Side(ways[k]), UP).unwrap();
                assert!((throat - 3.0).abs() < 1e-9, "{cos}, {bow}, {k}: {throat}");
                let [_, skin, wall] = &faces[..] else {
                    panic!("{} faces", faces.len())
                };
                assert_eq!(
                    skin.rows.is_some(),
                    lower || bow != 0.0,
                    "{cos}, {bow}, {k}"
                );
                if let (true, Some(rows)) = (lower, &skin.rows) {
                    along(rows, 0.0, ways[k]);
                    along(rows, 1.0, ways[k]);
                }
                let normal = unit(cross(ways[k], edge)).unwrap();
                let on_wall = |p: Vec3| dot(<P3>::from(p), normal).abs() < 1e-9;
                let curves = || wall.edges.iter();
                assert!(
                    wall.rows.is_none()
                        && curves().all(|c| {
                            (0..=8).all(|n| on_wall(c.point(f64::from(n) / 8.0).unwrap()))
                        })
                );
            }
        }
    }

    /// W246: round a square corner from a section with legs 7 down to one with legs 4 and with 7 and 4, flat and arched. Each edge of the piece is
    /// one of exactly two faces, also where the smaller section is left out of it. A section lies in another where its face does:
    /// not one whose face arches out past the larger one's, nor one with a leg longer than the other's.
    #[test]
    fn a_larger_section_goes_round_a_corner_and_comes_down_to_a_smaller_one_w246() {
        let toes = |legs: P2, bow: f64| {
            let shape = Shape {
                bow,
                run_out: None,
                tip: false,
            };
            Toes::new([0.0, 1.0], legs, &shape).unwrap()
        };
        let up = [0.0, 0.0, 1.0];
        let walls = [
            ([9.0, 2.0, 50.0], [0.0, -1.0, 0.0]),
            ([1.0, 40.0, 9.0], [1.0, 0.0, 0.0]),
        ];
        let ring = |large: Toes, small: Toes| {
            RoundAndDown::new([70.0, 80.0, 3.0], up, walls, [large, small]).unwrap()
        };
        let large = toes([7.0, 7.0], 0.0);
        for (small, whole, faces) in [
            (toes([4.0, 4.0], 0.0), false, 7),
            (toes([4.0, 4.0], 0.0), true, 6),
            (toes([7.0, 4.0], 0.0), false, 6),
            (toes([4.0, 7.0], 0.0), false, 7),
            (toes([4.0, 4.0], 0.5), false, 7),
            (toes([4.0, 4.0], -0.5), true, 6),
        ] {
            let ring = ring(large, small);
            assert_eq!((ring.corner, ring.way), ([1.0, 2.0, 3.0], [0.0, 1.0, 0.0]));
            assert!(ring.holds(), "{small:?}");
            let skin = ring.faces(7.0, whole).unwrap();
            assert_eq!(skin.len(), faces, "{small:?}, whole {whole}");
            let key = |p: Vec3| <P3>::from(p).map(|x| (x * 1e7).round() as i64);
            let mut edges: Vec<[[i64; 3]; 3]> = Vec::new();
            for edge in skin.iter().flat_map(|face| &face.edges) {
                let mut ends = [key(edge.start()), key(edge.end())];
                ends.sort_unstable();
                edges.push([ends[0], key(edge.point(0.5).unwrap()), ends[1]]);
            }
            for edge in &edges {
                let same = edges.iter().filter(|other| *other == edge).count();
                assert_eq!(same, 2, "{small:?}, whole {whole}: {edge:?}");
            }
        }
        // (the side's own foot, 30 long; one that starts off the corner, and a line higher up, do not count)
        let on = ring(large, large);
        assert_eq!(
            on.goes_on(&[[1.0, 2.0, 3.0], [1.0, 32.0, 3.0], [1.0, 99.0, 8.0]], 0.05),
            Some(30.0)
        );
        assert_eq!(on.goes_on(&[[1.0, 7.0, 3.0], [1.0, 32.0, 3.0]], 0.05), None);
        let leaning = [walls[0], (walls[1].0, [0.8, 0.0, 0.6])];
        let in_line = [walls[0], (walls[1].0, [0.0, 1.0, 0.0])];
        for walls in [leaning, in_line] {
            assert!(RoundAndDown::new([0.0; 3], up, walls, [large, large]).is_none());
        }
        for (one, other) in [
            (large, toes([6.5, 6.5], 1.0)),
            (large, toes([7.5, 4.0], 0.0)),
            (toes([7.0, 7.0], -2.0), toes([6.0, 6.0], 0.5)),
        ] {
            assert!(!ring(one, other).holds(), "{one:?} {other:?}");
        }
    }

    /// W244: a side 10 long between two corners whose edge leans 1 in 1 along it, its own toe 1 high, its ends 5.5 and 2.3 high. The one end's
    /// toe lies 4.5 further on, so on the floor 10 - 4.5 are left. On the wall it is 12.3 - 5.5 from tip to tip, less the 1.3 that the other
    /// end's own toe lies back: 5.5 too. Each comes down over two fifths of that, and no place lies behind the one before, on
    /// the floor or on the wall. On a side of 4 there is no room.
    #[test]
    fn a_short_side_comes_down_from_both_its_corners_w244() {
        let (up, way, out) = ([0.0, 1.0], [1.0, 0.0, 0.0], [0.0, -1.0, 0.0]);
        let shape = Shape {
            bow: 0.0,
            run_out: None,
            tip: true,
        };
        let own = Toes::new(up, [1.0, 2.0], &shape).unwrap();
        let end = |x: f64, top: f64| {
            let toes = Toes::raised(up, [1.0, 2.0], top, &shape).unwrap();
            Place::new([x, 0.0, 0.0], out, [1.0, 0.0, 1.0], &toes, top)
        };
        let side = |long: f64| end(0.0, 5.5).along_side(&end(long, 2.3), way, out, &own);
        let places = side(10.0).unwrap();
        let x = |k: usize| [places[k].root[0], places[k].tip[0]];
        assert_eq!(places.len(), 4);
        assert!((x(1)[0] - 4.5 - 0.4 * 5.5).abs() < 1e-12, "{:?}", x(1));
        assert!((x(2)[0] - 10.0 + 0.4 * 5.5).abs() < 1e-12, "{:?}", x(2));
        for k in 0..3 {
            let on = [0, 1].map(|n| x(k + 1)[n] - x(k)[n]);
            assert!(on[0].min(on[1]) > 1.0, "{k}: {on:?}");
            assert!(skin_between(&places[k], &places[k + 1], Way::Side(way), UP).is_some());
        }
        assert!(side(4.0).is_none());
    }

    /// W244: a face 1 high over the 1.608 between the toes of a throat of 3 in a corner of 30 degrees is more than half a circle, and one
    /// 0.7 high an arc of 164 degrees: neither is a section whose toes do not run out. One 0.65 high is, an arc of 156.
    #[test]
    fn a_face_near_a_half_circle_is_no_arc_of_one_piece_w244() {
        let (sin, cos) = 30.0_f64.to_radians().det_sin_cos();
        let toes = |bow: f64| {
            let shape = Shape {
                bow,
                run_out: None,
                tip: true,
            };
            Toes::new(
                [cos, sin],
                [3.0 / 15.0_f64.to_radians().det_cos(); 2],
                &shape,
            )
        };
        assert!(toes(1.0).is_none() && toes(0.7).is_none());
        assert!((toes(0.65).unwrap().weights[1] - 77.9_f64.to_radians().det_cos()).abs() < 2e-3);
    }

    /// One leg on the flat, the next over a rounded edge: the mitred ridge lies on both flat skins,
    /// on which out and up add up to the leg.
    #[test]
    fn a_ridge_beside_a_leg_over_a_round_lies_on_both_skins() {
        let z = 3.0 * std::f64::consts::SQRT_2;
        let cut = |hit: f64| section([0.0, 1.0], [z; 2], &FLAT, hit, 2.0).unwrap();
        let (flat, over) = (cut(0.0), cut(-0.1122));
        for [a, b] in [[&flat, &over], [&over, &flat]] {
            let sides = [
                Side {
                    out: [0.0, -1.0, 0.0],
                    along: [1.0, 0.0, 0.0],
                    normal: [0.0, -1.0, 0.0],
                    section: a,
                },
                Side {
                    out: [1.0, 0.0, 0.0],
                    along: [0.0, 1.0, 0.0],
                    normal: [1.0, 0.0, 0.0],
                    section: b,
                },
            ];
            let c = Corner::new([0.0; 3], UP, sides, 2.0, true, true).unwrap();
            for p in c.seams.iter().flatten() {
                assert!(
                    (p[2] - p[1] - z).abs() < 1e-9 && (p[2] + p[0] - z).abs() < 1e-9,
                    "{p:?}"
                );
            }
        }
    }

    /// Round an upright corner the arched skin is the section turned about the edge.
    #[test]
    fn an_upright_corner_turns_the_section_about_its_edge() {
        let shape = Shape {
            bow: 1.0,
            run_out: None,
            tip: true,
        };
        let one = throat(0.0, &shape);
        let sides = [
            Side {
                out: [0.0, -1.0, 0.0],
                along: [1.0, 0.0, 0.0],
                normal: [0.0, -1.0, 0.0],
                section: &one,
            },
            Side {
                out: [1.0, 0.0, 0.0],
                along: [0.0, 1.0, 0.0],
                normal: [1.0, 0.0, 0.0],
                section: &one,
            },
        ];
        let c = Corner::new([0.0; 3], UP, sides, 0.0, false, false).unwrap();
        for s in [0.0, 0.2, 0.5, 0.9, 1.0] {
            for (p, n) in c.points(s).unwrap().iter().zip(&one.nodes) {
                let out = (p[0] * p[0] + p[1] * p[1]).sqrt();
                assert!(
                    (out - n[0]).abs() < 1e-9 && (p[2] - n[1]).abs() < 1e-9,
                    "{p:?} {n:?}"
                );
            }
        }
    }

    /// Run-outs of 2 on legs of 5: tangent to the floor and the wall, a circle of radius
    /// 2 (1 + root 2), leaving the face 2 from the toe.
    #[test]
    fn a_run_out_is_the_circle_tangent_to_the_part_and_the_skin() {
        let shape = Shape {
            bow: 0.0,
            run_out: Some(2.0),
            tip: false,
        };
        let got = section([0.0, 1.0], [5.0; 2], &shape, 0.0, 0.0).unwrap();
        assert_eq!(got.nodes.len(), 2 * (RUN_OUT + 1));
        let centre = [7.0, 2.0 * (1.0 + 2.0_f64.sqrt())];
        for n in &got.nodes[..=RUN_OUT] {
            assert!(
                (length2(sub2(*n, centre)) - centre[1]).abs() < 1e-6,
                "{n:?}"
            );
        }
        let leaves = got.nodes[RUN_OUT];
        assert!(
            (length2(sub2(leaves, [5.0, 0.0])) - 2.0).abs() < 1e-6,
            "{leaves:?}"
        );
    }

    /// Throat 3, run-outs 2: the triangle's 9 and twice what a circle of radius r = 2 (1 + root 2)
    /// turning 45 degrees leaves under its two tangents of 2, 2 r - r^2 pi / 8. Turned about the wall's
    /// foot its moment is by hand 15.062: 9 x 4.2426 / 3, and 0.50158 at 4.3628 and at 0.2905 out.
    #[test]
    fn the_outline_of_a_section_with_run_outs_is_exact() {
        use crate::profile::{Loop2Geom as _, Region2Geom as _};
        let (z, r) = (18.0_f64.sqrt(), 2.0 * (1.0 + 2.0_f64.sqrt()));
        let shape = |bow: f64| Shape {
            bow,
            run_out: Some(2.0),
            tip: true,
        };
        let got = outline([z, z], &shape(0.0), 0.0).unwrap();
        let want = 9.0 + 2.0 * (2.0 * r - r * r * std::f64::consts::PI / 8.0);
        assert!((got.area() - want).abs() < 1e-9, "{}", got.area());
        assert!(got.outer.is_ccw() && got.outer.is_closed(1e-9));
        let moment = got.area() * got.centroid().x;
        assert!((moment - 15.062).abs() < 0.05, "{moment}");
        let circles =
            |s: &&Seg2| matches!(s, Seg2::Arc { radius, .. } if (radius - r).abs() < 1e-9);
        assert_eq!(got.outer.segs.iter().filter(circles).count(), 2);
        // the nodes of the section lie on it, arched too, and off the wall's foot
        for bow in [0.0, 0.5, -0.5] {
            let whole = outline([z, z], &shape(bow), 7.0).unwrap();
            assert!(whole.outer.is_closed(1e-9), "bow {bow}");
            let nodes = section([0.0, 1.0], [z, z], &shape(bow), 0.0, 0.0)
                .unwrap()
                .nodes;
            for n in nodes {
                let p = Vec2::new(n[0] + 7.0, n[1]);
                let off = |q: Vec2| length2([q.x - p.x, q.y - p.y]);
                let steps = (0..=4000).map(|k| f64::from(k) / 4000.0);
                let near = whole
                    .outer
                    .segs
                    .iter()
                    .flat_map(|s| steps.clone().map(move |t| off(s.point_at(t))));
                assert!(
                    near.fold(f64::INFINITY, f64::min) < 2e-3,
                    "bow {bow}: {n:?}"
                );
            }
        }
    }

    /// Sharp toes: legs 6 up and 3 out are 9 mm2 whose centroid lies 3 / 3 out; an arc 1 high over legs
    /// of 6 adds what is between it and the chord, root 72 long: R = (18 + 1) / 2 = 9.5, R2 asin(c / 2R)
    /// - c (R - h) / 2 = 5.7192.
    #[test]
    fn the_outline_of_a_section_with_sharp_toes_is_exact() {
        use crate::profile::{Loop2Geom as _, Region2Geom as _};
        let shape = |bow: f64| Shape {
            bow,
            run_out: None,
            tip: false,
        };
        let flat = outline([6.0, 3.0], &shape(0.0), 5.0).unwrap();
        assert!(flat.outer.is_ccw() && flat.outer.segs.len() == 3);
        assert!((flat.area() - 9.0).abs() < 1e-9 && (flat.centroid().x - 6.0).abs() < 1e-9);
        let chord = 72.0_f64.sqrt();
        let over = 9.5 * 9.5 * (chord / 19.0).det_asin() - chord * 8.5 / 2.0;
        assert!((over - 5.7192).abs() < 1e-3, "{over}");
        for (bow, want) in [(1.0, 18.0 + over), (-1.0, 18.0 - over)] {
            let got = outline([6.0, 6.0], &shape(bow), 0.0).unwrap();
            assert!(
                got.outer.is_closed(1e-9) && (got.area() - want).abs() < 1e-6,
                "{bow}: {}",
                got.area()
            );
        }
    }

    /// Round a square of 10: a line 3 off one side, one that turns and one that ends 2 root 2 off a
    /// corner, one through the square with both ends far off, one inside it, and one out of it.
    #[test]
    fn a_line_keeps_out_of_the_strip_round_an_outline() {
        let at = |x: f64, y: f64| [x, y, 4.0];
        let square = [at(0.0, 0.0), at(10.0, 0.0), at(10.0, 10.0), at(0.0, 10.0)];
        let mut other_way = square;
        other_way.reverse();
        for round in [square, other_way] {
            let clear = |line: &[P3], by: f64| stays_clear(line, &round, UP, by);
            let beside = [at(13.0, -20.0), at(13.0, 40.0)];
            assert!(clear(&beside, 2.9) && !clear(&beside, 3.1));
            let corner = [at(30.0, 12.0), at(12.0, 12.0), at(12.0, 30.0)];
            assert!(clear(&corner, 2.8) && !clear(&corner, 2.9));
            let past = [at(12.0, 12.0), at(20.0, 20.0)];
            assert!(clear(&past, 2.8) && !clear(&past, 2.9));
            assert!(!clear(&[at(-50.0, 5.0), at(60.0, 5.0)], 1.0));
            assert!(clear(&[at(2.0, 2.0), at(8.0, 8.0), at(2.0, 8.0)], 3.0));
            assert!(!clear(&[at(5.0, 5.0), at(40.0, 5.0)], 3.0));
        }
        assert!(!stays_clear(&square, &[], UP, 1.0));
    }

    /// In a window 10 x 6, its corners r 3 read at 32 steps a quarter as a foot's are: strips 2.9 wide leave
    /// 0.2 between them, 3.1 wide they cross. With sharp corners there is no room, the strips along two sides
    /// meet in each. A line past the window or along its side stays out, one through it, into it or inside it
    /// does not.
    #[test]
    fn a_window_has_room_for_a_strip_along_its_sides_and_lines_stay_out_of_it() {
        let at = |x: f64, y: f64| [x, y, 4.0];
        let window = [at(0.0, 0.0), at(10.0, 0.0), at(10.0, 6.0), at(0.0, 6.0)];
        let half = |x: f64, y: f64| {
            (0..=64).map(move |k| {
                let turn = std::f64::consts::PI * f64::from(k) / 64.0;
                add([x, 3.0, 4.0], turned([0.0, y, 0.0], UP, turn))
            })
        };
        let rounded: Vec<P3> = half(2.0, -3.0).chain(half(-2.0, 3.0)).collect();
        let back: Vec<P3> = rounded.iter().rev().copied().collect();
        for round in [rounded, back] {
            assert!(room_inside(&round, UP, 2.9) && !room_inside(&round, UP, 3.1));
        }
        let mut other_way = window;
        other_way.reverse();
        for round in [window, other_way] {
            assert!(!room_inside(&round, UP, 1.0));
            let out = |line: &[P3]| stays_out(line, &round, UP);
            assert!(out(&[at(-5.0, 0.0), at(15.0, 0.0)]));
            assert!(out(&[at(14.0, 0.0), at(10.0, 12.0), at(-9.0, 9.0)]));
            assert!(!out(&[at(-5.0, 3.0), at(15.0, 3.0)]));
            assert!(!out(&[at(12.0, 3.0), at(9.0, 3.0)]));
            assert!(!out(&[at(4.0, 2.0), at(6.0, 3.0)]));
        }
        assert!(!room_inside(&[], UP, 1.0));
    }

    /// A window's corner r 8 about the origin, from x to y: the wall looks at the axis, so the section's
    /// way out does, and the wall stands 8 behind it. It turns the way a post's corner there does, which
    /// is the other way against its own way out.
    #[test]
    fn a_window_s_rounded_corner_is_turned_with_its_wall_behind() {
        let half = std::f64::consts::FRAC_1_SQRT_2 * 8.0;
        let points = [[8.0, 0.0, 0.0], [half, half, 0.0], [0.0, 8.0, 0.0]];
        let post = Bend::through([0.0; 3], UP, 8.0, UP, points).unwrap();
        let window = Bend {
            inside: true,
            ..post
        };
        let (at, normal) = window.root(0.0);
        assert!(far(at, points[0]) < 1e-12 && far(normal, [-1.0, 0.0, 0.0]) < 1e-12);
        let [outside, piece] = [post, window].map(|bend| Piece::round_bend(&bend).unwrap());
        assert!(far(piece.out, normal) < 1e-12 && (piece.off + 8.0).abs() < 1e-12);
        assert_eq!(piece.at, outside.at);
        let quarter = std::f64::consts::FRAC_PI_2;
        assert!(matches!(outside.course, Course::Round(a) if (a + quarter).abs() < 1e-12));
        assert!(matches!(piece.course, Course::Round(a) if (a - quarter).abs() < 1e-12));
        assert!(piece.ends_at([0.0, 1.0, 0.0]) && piece.ends_at([1.0, 0.0, 0.0]));
    }

    /// Sides that turn 90 and 120 degrees, and a rounded corner whose axis points down: each piece
    /// turns the way the foot goes, and ends at the next side's own section.
    #[test]
    fn a_piece_turns_its_section_to_the_next_side() {
        let out = |degrees: f64| -> P3 {
            let a = degrees.to_radians();
            [a.det_cos(), a.det_sin(), 0.0]
        };
        for degrees in [90.0, 120.0, -90.0_f64] {
            let piece = Piece::round([1.0, 2.0, 0.0], [out(0.0), out(degrees)], UP).unwrap();
            // positive starts along out x up, here -y
            let turns = |a: f64| (a + degrees.to_radians()).abs() < 1e-12;
            assert!(
                matches!(piece.course, Course::Round(a) if turns(a)),
                "{piece:?}"
            );
            assert!(piece.ends_at(out(90.0)) && piece.ends_at(out(degrees + 90.0)));
            assert!(!piece.ends_at(UP));
        }
        let bend = Bend::through(
            [0.0, 0.0, 9.0],
            [0.0, 0.0, -1.0],
            6.0,
            UP,
            [[6.0, 0.0, 0.0], scaled(out(45.0), 6.0), [0.0, 6.0, 0.0]],
        )
        .unwrap();
        let piece = Piece::round_bend(&bend).unwrap();
        assert!(far(piece.at, [0.0; 3]) < 1e-12 && (piece.off - 6.0).abs() < 1e-12);
        assert!(
            matches!(piece.course, Course::Round(a) if (a + std::f64::consts::FRAC_PI_2).abs() < 1e-12)
        );
        let foot = [[0.0; 3], [0.0, 5.0, 0.0]];
        let side = Piece::straight(foot, out(0.0), UP, [None; 2], 3.0).unwrap();
        assert!(far(side.at, [0.0, 5.0, 0.0]) < 1e-12);
        assert!(matches!(side.course, Course::Straight(long) if (long - 5.0).abs() < 1e-12));
        assert!(Piece::straight(foot, [0.8, 0.0, 0.6], UP, [None; 2], 3.0).is_none());
    }

    /// A side of 5 along y looking along x, mitred at its far end with one looking along y: the plane
    /// x = y - 5 through the corner, the side kept. Its section 3 wide runs on by 3, and 3 to spare.
    #[test]
    fn a_mitred_piece_runs_on_past_the_plane_it_is_cut_at() {
        let foot = [[0.0; 3], [0.0, 5.0, 0.0]];
        let mitres = [None, Some([0.0, 1.0, 0.0])];
        let side = Piece::straight(foot, [1.0, 0.0, 0.0], UP, mitres, 3.0).unwrap();
        assert!(matches!(side.course, Course::Straight(long) if (long - 11.0).abs() < 1e-12));
        assert!(side.cuts[0].is_none());
        let [at, square] = side.cuts[1].unwrap();
        let kept = |p: P3| dot(sub(p, at), square);
        assert!(kept([3.0, 8.0, 1.0]).abs() < 1e-12);
        assert!(kept([1.0, 2.0, 0.0]) > 0.0 && kept([1.0, 7.0, 0.0]) < 0.0);
        assert!(side.ends_at(square) && side.ends_at([0.0, -1.0, 0.0]));
        assert!(!side.ends_at([1.0, 0.0, 0.0]) && !side.ends_at(UP));
    }

    /// The point of a patch `t` across its rows and `u` along them.
    fn on_patch(rows: &[SpaceBezier], t: f64, u: f64) -> P3 {
        let across: Vec<HPoint> = rows.iter().map(|r| bezier_point(r.ctrl(), u)).collect();
        let p = bezier_point(&across, t).project().unwrap();
        [p.x, p.y, p.z]
    }

    /// The section of a throat of 3 with run-outs of 2 on a wall whose angle over the floor has the
    /// cosine `cos`.
    fn run_out_toes(cos: f64, bow: f64) -> Toes {
        let leg = 3.0 / ((1.0 + cos) / 2.0).sqrt();
        let shape = Shape {
            bow,
            run_out: Some(2.0),
            tip: false,
        };
        Toes::new([cos, (1.0 - cos * cos).sqrt()], [leg; 2], &shape).unwrap()
    }

    /// Round an upright corner every point of the skin turns about the corner's edge, as the section
    /// revolved does; along a level side every face but the arched one's edges are lines.
    #[test]
    fn a_skin_round_an_upright_corner_is_its_section_turned() {
        for bow in [0.0, 1.0, -0.5] {
            let toes = run_out_toes(0.0, bow);
            let at = |out: P3, root: P3| Place::new(root, out, UP, &toes, toes.top());
            let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
            let (p, q) = (at(x, [0.0; 3]), at(y, [0.0; 3]));
            let round = Way::Corner([y, [-1.0, 0.0, 0.0]]);
            let (faces, throat) = skin_between(&p, &q, round, UP).unwrap();
            assert_eq!(faces.len(), 4);
            assert!(throat > toes.throat() - 1e-6, "{throat}");
            assert!((toes.throat() - 3.0 - bow.min(0.0)).abs() < 1e-9);
            for rows in faces.iter().filter_map(|f| f.rows.as_ref()) {
                for t in [0.0, 0.3, 0.7, 1.0] {
                    let [out, _, high] = on_patch(rows, t, 0.0);
                    for u in [0.2, 0.5, 0.9, 1.0] {
                        let [a, b, c] = on_patch(rows, t, u);
                        let far = (a * a + b * b).sqrt() - out;
                        assert!(far.abs() < 1e-9 && (c - high).abs() < 1e-9);
                    }
                }
            }
            let from = at(x, [0.0, -9.0, 0.0]);
            let (side, _) = skin_between(&from, &p, Way::Side(y), UP).unwrap();
            assert_eq!(side.len(), 5);
            assert_eq!(side[2].rows.is_none(), bow == 0.0);
            let round = side
                .iter()
                .flat_map(|f| &f.edges)
                .filter(|e| e.degree() > 1);
            assert_eq!(round.count(), if bow == 0.0 { 4 } else { 6 });
        }
    }

    /// A post leaning 45 degrees away from the first side's bead, the second side upright: the floor toe
    /// ends on the ellipse with the sides' legs and run-outs for its half axes, 7.8394 + 2 and 4.2426 + 2,
    /// or outside it (on it the throat was 2.86, and 3 is asked);
    /// both wall toes end in one point of the post's edge, as high as the leaning side's,
    /// 9.8394 x sin 45 = 6.9575; and at each seam the skin goes on the way that side runs.
    #[test]
    fn a_skin_round_a_leaning_corner_leaves_both_sides_along_them() {
        let s = 0.5_f64.sqrt();
        let (back, side) = (run_out_toes(-s, 0.0), run_out_toes(0.0, 0.0));
        let (edge, top) = ([1.0, 0.0, 1.0], back.top().max(side.top()));
        assert!((top - 6.9575).abs() < 1e-3, "{top}");
        let (outs, ways) = (
            [[-1.0, 0.0, 0.0], [0.0, -1.0, 0.0]],
            [[0.0, -1.0, 0.0], [1.0, 0.0, 0.0]],
        );
        let p = Place::new([0.0; 3], outs[0], edge, &back, top);
        let q = Place::new([0.0; 3], outs[1], edge, &side, top);
        let (faces, throat) = skin_between(&p, &q, Way::Corner(ways), UP).unwrap();
        assert!((throat - 3.0).abs() < 1e-3, "{throat}");
        let skins: Vec<_> = faces.iter().filter_map(|f| f.rows.as_ref()).collect();
        assert_eq!(skins.len(), 3);
        for k in 0..=10 {
            let u = f64::from(k) / 10.0;
            let [x, y, z] = on_patch(skins[0], 0.0, u);
            let (a, b) = (x / 9.8394, y / 6.2426);
            let ellipse = a * a + b * b;
            assert!(
                (0.9999..1.3).contains(&ellipse) && z.abs() < 1e-12,
                "{ellipse}"
            );
            assert!(far(on_patch(skins[2], 1.0, u), [top, 0.0, top]) < 1e-9);
            assert!(far(on_patch(skins[0], 1.0, u), on_patch(skins[1], 0.0, u)) < 1e-9);
            assert!(far(on_patch(skins[1], 1.0, u), on_patch(skins[2], 0.0, u)) < 1e-9);
        }
        for rows in skins {
            for (from, to, way) in [(0.0, 1e-6, ways[0]), (1.0, 1.0 - 1e-6, ways[1])] {
                for t in [0.1, 0.5, 0.9] {
                    let on = unit(sub(on_patch(rows, t, to), on_patch(rows, t, from))).unwrap();
                    let across = sub(on_patch(rows, t + 1e-6, from), on_patch(rows, t, from));
                    let square = cross(unit(across).unwrap(), way);
                    assert!(dot(square, on).abs() < 1e-4, "{t} {from}: {on:?}");
                }
            }
        }
    }

    /// Round a rounded corner of a post leaning 45 degrees both edges of the face on the wall lie on the
    /// post's cylinder, the lower one on the floor too. Beside the side that leans away its throat is
    /// 2.98805 of the 3 asked, by a search of the exact face (notes, w502b); read at places alone, 2.9901.
    #[test]
    fn a_skin_round_a_leaning_bend_stays_on_its_cylinder() {
        let s = 0.5_f64.sqrt();
        let axis = [s, 0.0, s];
        let points = [
            [0.0, -6.0, 0.0],
            [6.0, -18.0_f64.sqrt(), 0.0],
            [6.0 * 2.0_f64.sqrt(), 0.0, 0.0],
        ];
        let bend = Bend::through([0.0; 3], axis, 6.0, UP, points).unwrap();
        let at = |bend: &Bend, angle: f64, out: P3, toes: &Toes| {
            Place::new(bend.root(angle).0, out, bend.edge(), toes, toes.top())
        };
        let p = at(&bend, 0.0, [0.0, -1.0, 0.0], &run_out_toes(0.0, 0.0));
        let q = at(&bend, bend.turn, [1.0, 0.0, 0.0], &run_out_toes(s, 0.0));
        let ways = [0.0, bend.turn].map(|angle| bend.way(angle).unwrap());
        assert!(far(ways[0], [1.0, 0.0, 0.0]) < 1e-9 && far(ways[1], [0.0, 1.0, 0.0]) < 1e-9);
        let (faces, _) = skin_between(&p, &q, Way::Bend(ways, bend.turn), UP).unwrap();
        assert_eq!(faces.len(), 5);
        let wall = faces[4].rows.as_ref().unwrap();
        for k in 0..=10 {
            let u = f64::from(k) / 10.0;
            for t in [0.0, 1.0] {
                let off = level(on_patch(wall, t, u), axis);
                assert!((dot(off, off).sqrt() - 6.0).abs() < 1e-9, "{t} {u}");
            }
            assert!(on_patch(wall, 1.0, u)[2].abs() < 1e-9);
        }

        let away = points.map(|[x, y, z]| [-x, y, z]);
        let bend = Bend::through([0.0; 3], axis, 6.0, UP, away).unwrap();
        let p = at(&bend, 0.0, [0.0, -1.0, 0.0], &run_out_toes(0.0, 0.0));
        let q = at(&bend, bend.turn, [-1.0, 0.0, 0.0], &run_out_toes(-s, 0.0));
        let ways = [0.0, bend.turn].map(|angle| bend.way(angle).unwrap());
        let (_, throat) = skin_between(&p, &q, Way::Bend(ways, bend.turn), UP).unwrap();
        assert!((throat - 2.98805).abs() < 1e-4, "{throat}");
    }

    /// The same post with a corner of radius 30: 2.99282 of the 3 asked, by a dense search of the exact face
    /// (notes, w621); the foot's places, 2 mm apart, hid it, and it was read as 3.0000. The toe
    /// reaches half way out to where its two ways meet: at radius 6 with a leg of 4.24 by
    /// 0.5 x 10.24 x (√2 - 1) = 2.12, one piece; at 30 by 7.09, more than the leg, in two pieces by
    /// 0.5 x 34.24 x 0.0824 = 1.41; at 100 in two by 4.29, in three by 1.84. An eighth of a turn at 30
    /// is one such half: one piece.
    #[test]
    fn a_large_leaning_bend_s_throat_is_not_read_too_long_w621() {
        let s = 0.5_f64.sqrt();
        let points = |r: f64| {
            [
                [0.0, -r, 0.0],
                [-r, -r * s, 0.0],
                [-r * 2.0_f64.sqrt(), 0.0, 0.0],
            ]
        };
        let of = |r: f64| Bend::through([0.0; 3], [s, 0.0, s], r, UP, points(r)).unwrap();
        let bend = of(30.0);
        let at = |angle: f64, out: P3, toes: &Toes| {
            Place::new(bend.root(angle).0, out, bend.edge(), toes, toes.top())
        };
        let p = at(0.0, [0.0, -1.0, 0.0], &run_out_toes(0.0, 0.0));
        let q = at(bend.turn, [-1.0, 0.0, 0.0], &run_out_toes(-s, 0.0));
        let ways = [0.0, bend.turn].map(|angle| bend.way(angle).unwrap());
        let (_, throat) = skin_between(&p, &q, Way::Bend(ways, bend.turn), UP).unwrap();
        assert!((throat - 2.99282).abs() < 1e-4, "{throat}");

        let leg = 3.0 * 2.0_f64.sqrt();
        let pieces = |r: f64, share: f64| of(r).pieces(share * bend.turn, leg);
        let got = [(6.0, 1.0), (30.0, 1.0), (100.0, 1.0), (30.0, 0.5)].map(|(r, k)| pieces(r, k));
        assert_eq!(got, [1, 2, 3, 1]);
    }

    /// A cylinder leaning 45 degrees cut by the floor: its foot an ellipse, every line up its side
    /// on it.
    #[test]
    fn a_leaning_bend_s_foot_lies_on_the_floor_and_the_cylinder() {
        let axis = scaled([1.0, 0.0, 1.0], 0.5_f64.sqrt());
        let points = [
            [0.0, -6.0, 0.0],
            [6.0, -18.0_f64.sqrt(), 0.0],
            [6.0 * 2.0_f64.sqrt(), 0.0, 0.0],
        ];
        let bend = Bend::through([0.0; 3], axis, 6.0, UP, points).unwrap();
        assert!((bend.turn.abs() - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        for k in 0..=4 {
            let (p, _) = bend.root(bend.turn * f64::from(k) / 4.0);
            let up = add(p, scaled(bend.edge(), 5.0));
            for q in [p, up] {
                let off = level(q, axis);
                assert!((dot(off, off).sqrt() - 6.0).abs() < 1e-9);
            }
            assert!(p[2].abs() < 1e-12 && (up[2] - 5.0).abs() < 1e-12);
        }
    }

    #[test]
    fn faces_of_a_closed_skin_are_turned_to_look_one_way() {
        let p = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ];
        let face = |c: [usize; 3]| -> Vec<[P3; 3]> {
            (0..3)
                .map(|k| (p[c[k]], p[c[(k + 1) % 3]]))
                .map(|(a, b)| [a, between(a, b, 0.5), b])
                .collect()
        };
        let skin = [
            face([0, 1, 2]),
            face([0, 1, 3]),
            face([1, 2, 3]),
            face([0, 2, 3]),
        ];
        assert_eq!(one_sided(&skin), Some(vec![false, true, true, false]));
        assert_eq!(one_sided(&skin[..3]), None);
    }
}
