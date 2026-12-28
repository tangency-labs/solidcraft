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

use cad_values::{Loop2, Region2, Seg2, Vec2};

use crate::det::DetMath;
use crate::profile::Seg2Geom as _;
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
/// toes run out as `shape` asks, as it is: the lines and arcs [`section`] has nodes on. Its plane as a
/// [`Piece`]'s, the wall `off` out in it. `None` for toes that do not run out, or do not fit.
#[must_use]
pub fn outline(legs: P2, shape: &Shape, off: f64) -> Option<Region2> {
    let ([high, wide], by) = (legs, shape.run_out?);
    let skin = Skin::new([off + wide, 0.0], [off, high], shape.bow)?;
    let [floor, wall] = skin.run_outs([0.0, 1.0], by)?;
    let line = |a: P2, b: P2| Seg2::Line {
        a: Vec2::new(a[0], a[1]),
        b: Vec2::new(b[0], b[1]),
    };
    let face = if shape.bow == 0.0 {
        line(floor.leaves, wall.leaves)
    } else {
        let back = shape.bow - skin.radius() * shape.bow.signum();
        let middle = scaled2(add2(skin.from, skin.to), 0.5);
        arc(
            add2(middle, scaled2(skin.out, back)),
            floor.leaves,
            wall.leaves,
        )
    };
    let root = [off, 0.0];
    let segs = vec![
        line(root, floor.end),
        floor.curve(),
        face,
        wall.curve().reversed(),
        line(wall.end, root),
    ];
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

    /// Round the rounded corner `bend`. `None` for one that leans.
    #[must_use]
    pub fn round_bend(bend: &Bend) -> Option<Self> {
        let lean = level(bend.axis, bend.up);
        if dot(lean, lean) > UPRIGHT * UPRIGHT {
            return None;
        }
        let rise = bend.floor - dot(bend.origin, bend.up);
        let turn = bend.turn * dot(bend.axis, bend.up).signum();
        Self::about(
            add(bend.origin, scaled(bend.up, rise)),
            bend.first,
            bend.radius,
            turn,
            bend.up,
        )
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

/// The most pieces a quarter turn round a rounded corner is laid in.
const BEND_PIECES: usize = 4;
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

    /// The foot's point `angle` round from its start, and the wall's normal there.
    #[must_use]
    pub fn root(&self, angle: f64) -> (P3, P3) {
        let normal = turned(self.first, self.axis, angle);
        let on = add(self.origin, scaled(normal, self.radius));
        (
            add(on, scaled(self.edge(), self.floor - dot(on, self.up))),
            normal,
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
