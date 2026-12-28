//! The face of a weld that fills a folded sheet's corner and runs on up the open seam between its two walls: one
//! section, from the one wall's end to the other's, carried up the seam, and round the bends drawn in evenly to the
//! point where the sheets' outsides meet. For two bends alike whose walls stand square to the base and to each other.
//!
//! In a section the two walls run along the axes: a point is how far it lies along the one bend's axis and along
//! the other's from where they cross, so the walls' outsides lie at `skin` on each, and the face is its own mirror
//! image. Round the bends the section `down` from the axes is the seam's own, times
//! √(1 - (down / skin)²): there the sheets' outsides are, and the bends' ends.

use std::f64::consts::{FRAC_PI_4, PI, SQRT_2};

use crate::bezier::HPoint;
use crate::det::DetMath;

type P2 = [f64; 2];
type P3 = [f64; 3];

/// Two lengths nearer than this are one.
const SAME: f64 = 1.0e-6;

/// A quarter circle of radius 1 as a quartic (within 4e-6 of it): its second point lies so far along the wall, and its
/// middle one so far on both axes; one unit there moves the curve's middle by 6/16.
const ALONG: f64 = 0.402_598_943_728;
const MIDDLE: f64 = 0.783_885_454_012;

/// Nearer than this to the inside corner of the sheets, on either axis, a sheet's inner edge is as good as in it: no flat is
/// left between the two edges, only a sliver.
const MEET: f64 = 0.05;

/// How far round the bends the flat inside is drawn in as the face over it is; from there on it runs straight, so that it
/// leaves the bends before their bottom, where all the insides are level and would touch.
const DRAWN_IN: f64 = 5.0 * PI / 12.0;

/// The bead's foot is cut off level so far up from the point where the sheets' outsides meet, or a little less (mm): drawn in
/// to that point the face would have no direction there, and the kernel no edge to follow. Not to be seen or felt.
const FOOT: f64 = 0.002;

/// How far a face's spline runs on past its toes and over the axes, a share of the curve and an angle.
const PAST: f64 = 0.1;

/// A section's shape between its two toes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SeamFace {
    /// The open edge rounded off as a bend rounds it, level with both walls, and so much higher in its middle.
    Bend(f64),
    /// The same between walls askew ([`Plan::rounded`]): a conic level with both, its apex of this weight.
    Round(f64),
    /// One arc, so far under the straight line between the toes; at 0 that line.
    Hollow(f64),
    /// One arc, so far over that line.
    Crown(f64),
    /// As a dressed weld's: from each toe an arc of the radius `hollow`, level with the wall there, that turns by `turn`
    /// away from it, and one round top over the middle, all tangent. All of it lies `sunk` nearer to the crossing: a face
    /// that only touches the sheet along its toe has no clean edge there, so its thinnest metal is left off.
    Toed {
        /// The radius of the arc at each toe.
        hollow: f64,
        /// How far that arc turns away from the wall.
        turn: f64,
        /// How much nearer to the crossing all of it lies. Under 0 farther out: it stays clear of the sheet at its toe.
        sunk: f64,
    },
}

/// A piece of the face's curve across the seam.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SeamCurve {
    /// Straight between two points.
    Line([P2; 2]),
    /// About `centre`, from the angle `start` on by `sweep`.
    Arc {
        /// The middle of its circle.
        centre: P2,
        /// The circle's radius.
        radius: f64,
        /// The angle it begins at.
        start: f64,
        /// The angle it turns by.
        sweep: f64,
    },
    /// By five control points.
    Quartic([P2; 5]),
    /// A conic from the first point to the last, level there with the lines to the one between them.
    Conic {
        /// Its start, its apex, its end.
        points: [P2; 3],
        /// The apex' weight.
        weight: f64,
    },
}

/// A bead's section over the seam.
#[derive(Clone, Copy, Debug)]
pub struct SeamBead {
    /// The bends' outside radius.
    pub skin: f64,
    /// How far from the axes' crossing the face starts on both walls, 0 or more and under `skin`.
    pub toe: f64,
    /// Its shape.
    pub face: SeamFace,
}

/// The face round the bends as one rational spline, true to the last digit: a grid of control points over the way across the
/// seam and the way down.
#[derive(Clone, Debug)]
pub struct SeamSurface {
    /// Across, and down.
    pub degree: [usize; 2],
    /// Across, and down.
    pub knots: [Vec<f64>; 2],
    /// Across first: along the first axis from the crossing, along the second, down.
    pub net: Vec<HPoint>,
}

/// How far from the crossing the curve `on`, from the toe at 0 over the middle at 0.5, is met in the direction whose sine and
/// cosine from that middle are given.
fn crossed(on: impl Fn(f64) -> P2, [sin, cos]: [f64; 2]) -> f64 {
    // (from the toe to the middle it turns one way about the crossing)
    let [mut low, mut high] = [0.0, 0.5];
    for _ in 0..60 {
        let t = f64::midpoint(low, high);
        let [a, b] = on(t);
        if (a - b) * cos > (a + b) * sin {
            low = t;
        } else {
            high = t;
        }
    }
    let [a, b] = on(low);
    (a * a + b * b).sqrt()
}

/// The control points of the curve by `points` from its start to `t`, past its end too.
fn up_to(points: &[P3], t: f64) -> Vec<P3> {
    let mut row = points.to_vec();
    let mut out = Vec::with_capacity(row.len());
    while let Some(&first) = row.first() {
        out.push(first);
        let next = row.iter().skip(1);
        row = row
            .iter()
            .zip(next)
            .map(|(&[x, y, w], &[u, v, z])| [x + (u - x) * t, y + (v - y) * t, w + (z - w) * t])
            .collect();
    }
    out
}

/// How wide a face from `toe` on is, straight across the seam.
#[must_use]
pub fn width(skin: f64, toe: f64) -> f64 {
    SQRT_2 * (skin - toe)
}

/// The toe of a face `wide` across ([`width`]).
#[must_use]
pub fn toe_of(skin: f64, wide: f64) -> f64 {
    skin - wide / SQRT_2
}

/// How far a round level at its toes may rise in its middle: half as much as it is long from a toe to there.
#[must_use]
pub fn highest_rise(skin: f64, toe: f64) -> f64 {
    width(skin, toe) / 4.0
}

/// How far an arc between toes at the walls' ends may stand over the straight line between them: it leaves those ends at 2 degrees
/// there, for the kernel to find the line.
#[must_use]
pub fn highest_crown(skin: f64, toe: f64) -> f64 {
    width(skin, toe) / 2.0 * (43.0 * PI / 360.0).det_tan()
}

/// How deep an arc may dip under the straight line: up to where it leaves the walls' ends along them, and no nearer
/// than `cover` to the inside corner of the sheets, `inner` on both axes.
#[must_use]
pub fn deepest(skin: f64, toe: f64, inner: f64, cover: f64) -> f64 {
    let along_the_ends = (skin - toe) * (1.0 - 1.0 / SQRT_2);
    let over_the_inside = (skin + toe) / SQRT_2 - SQRT_2 * inner - cover;
    along_the_ends.min(over_the_inside).max(0.0)
}

impl SeamBead {
    /// A dressed weld's face ([`SeamFace::Toed`]) from `toe` on over walls that end `stands` from the crossing: its toes turn
    /// by `turn`, or as much farther as it takes to lie on or over the walls up to their ends and to stand `rise` over the
    /// bend's round between those ends in its middle, where a rise is asked.
    #[must_use]
    pub fn toed(
        [skin, toe]: [f64; 2],
        stands: f64,
        [hollow, turn, sunk]: [f64; 3],
        rise: Option<f64>,
    ) -> Self {
        // (a hollow so wide that no top were left between the two is as wide as leaves half of the way)
        let hollow = hollow.min((skin - toe) / 2.0 / (turn.det_sin() + turn.det_cos() - 1.0));
        let turned = |turn: f64| Self {
            skin,
            toe,
            face: SeamFace::Toed { hollow, turn, sunk },
        };
        let own = SeamBead {
            skin,
            toe: stands,
            face: SeamFace::Bend(0.0),
        };
        let asked = rise.map(|rise| own.reach(0.0) + rise);
        let enough = |bead: &Self| {
            bead.covers(stands) && asked.is_none_or(|out| bead.reach(0.0) >= out - SAME)
        };
        if enough(&turned(turn)) {
            return turned(turn);
        }
        // (up to where the top would be half a circle)
        let [mut low, mut high] = [turn, FRAC_PI_4];
        for _ in 0..50 {
            let middle = f64::midpoint(low, high);
            if enough(&turned(middle)) {
                high = middle;
            } else {
                low = middle;
            }
        }
        turned(high)
    }

    /// How far to either side of the middle the toes lie, seen from the crossing.
    #[must_use]
    pub fn aside(&self) -> f64 {
        FRAC_PI_4 - self.toe.det_atan2(self.skin - self.sunk())
    }

    fn sunk(&self) -> f64 {
        match self.face {
            SeamFace::Toed { sunk, .. } => sunk,
            _ => 0.0,
        }
    }

    /// Where the face leaves the walls' outsides: at its toe, a sunk one farther in.
    #[must_use]
    pub fn edge(&self) -> f64 {
        match self.face {
            SeamFace::Toed { hollow, sunk, .. } => {
                self.toe + (sunk * (2.0 * hollow - sunk)).max(0.0).sqrt()
            }
            _ => self.toe,
        }
    }

    /// The centre's distance from the crossing and the radius of a face that is an arc of a circle.
    fn circle(&self) -> Option<[f64; 2]> {
        match self.face {
            SeamFace::Bend(rise) if rise <= SAME => Some([SQRT_2 * self.toe, self.skin - self.toe]),
            SeamFace::Hollow(deep) if deep > SAME => {
                let half = width(self.skin, self.toe) / 2.0;
                let radius = (half * half + deep * deep) / (2.0 * deep);
                Some([(self.skin + self.toe) / SQRT_2 - deep + radius, radius])
            }
            SeamFace::Crown(high) if high > SAME => {
                let half = width(self.skin, self.toe) / 2.0;
                let radius = (half * half + high * high) / (2.0 * high);
                Some([(self.skin + self.toe) / SQRT_2 + high - radius, radius])
            }
            _ => None,
        }
    }

    /// The round top of a dressed face: how far its centre lies along both axes, its radius, and where it meets the
    /// arc from the second axis' toe, along the first axis and the second.
    fn top(&self, hollow: f64, turn: f64) -> ([f64; 2], P2) {
        let (sin, cos) = (turn.det_sin(), turn.det_cos());
        let skin = self.skin - self.sunk();
        let radius = (skin - self.toe + hollow * (1.0 - cos - sin)) / (sin + cos);
        let meets = [self.toe + hollow * sin, skin + hollow * (1.0 - cos)];
        ([meets[0] + radius * sin, radius], meets)
    }

    fn quartic(&self, rise: f64) -> [P2; 5] {
        let [skin, toe] = [self.skin, self.toe];
        let on = |along: f64| toe + (skin - toe) * along;
        let middle = on(MIDDLE) + rise / SQRT_2 * 16.0 / 6.0;
        [
            [skin, toe],
            [skin, on(ALONG)],
            [middle, middle],
            [on(ALONG), skin],
            [toe, skin],
        ]
    }

    fn hollow(&self) -> bool {
        matches!(self.face, SeamFace::Hollow(_))
    }

    /// The curve across the seam, from its toe on the second axis' side to that on the first's.
    #[must_use]
    pub fn curve(&self) -> Vec<SeamCurve> {
        let [from, to] = [[self.skin, self.toe], [self.toe, self.skin]];
        if let Some([far, radius]) = self.circle() {
            let centre = [far / SQRT_2; 2];
            let start = (from[1] - centre[1]).det_atan2(from[0] - centre[0]);
            // (its middle lies out from the centre, a hollow one's in towards the crossing)
            let middle = if self.hollow() {
                -3.0 * FRAC_PI_4
            } else {
                FRAC_PI_4
            };
            let half = middle - start;
            let half = if half > PI { half - 2.0 * PI } else { half };
            return vec![SeamCurve::Arc {
                centre,
                radius,
                start,
                sweep: 2.0 * half,
            }];
        }
        match self.face {
            SeamFace::Bend(rise) => vec![SeamCurve::Quartic(self.quartic(rise))],
            SeamFace::Round(weight) => vec![SeamCurve::Conic {
                points: [from, [self.skin; 2], to],
                weight,
            }],
            SeamFace::Hollow(_) | SeamFace::Crown(_) => vec![SeamCurve::Line([from, to])],
            SeamFace::Toed { hollow, turn, sunk } => {
                let ([centre, radius], _) = self.top(hollow, turn);
                // (up to where it leaves the sheet)
                let out = self.skin - sunk + hollow;
                let own = turn - (1.0 - sunk / hollow).min(1.0).det_acos();
                let arc = |centre: P2, radius: f64, start: f64, sweep: f64| SeamCurve::Arc {
                    centre,
                    radius,
                    start,
                    sweep,
                };
                vec![
                    arc([out, self.toe], hollow, PI - turn + own, -own),
                    arc([centre; 2], radius, -turn, PI / 2.0 + 2.0 * turn),
                    arc([self.toe, out], hollow, turn - PI / 2.0, -own),
                ]
            }
        }
    }

    /// How far from the crossing the face lies, `aside` from the middle, up to its toes.
    pub(crate) fn reach(&self, aside: f64) -> f64 {
        let (sin, cos) = (aside.det_sin(), aside.det_cos());
        if let Some([centre, radius]) = self.circle() {
            let along = centre * cos;
            let square = along * along - centre * centre + radius * radius;
            let half = square.max(0.0).sqrt();
            return if self.hollow() {
                along - half
            } else {
                along + half
            };
        }
        let rise = match self.face {
            SeamFace::Bend(rise) => rise,
            SeamFace::Round(weight) => {
                let (skin, toe) = (self.skin, self.toe);
                let on = |t: f64| {
                    let s = 1.0 - t;
                    let [a, apex, b] = [s * s, 2.0 * s * t * weight, t * t];
                    let sum = a + apex + b;
                    [
                        ((a + apex) * skin + b * toe) / sum,
                        (a * toe + (apex + b) * skin) / sum,
                    ]
                };
                return crossed(on, [sin, cos]);
            }
            SeamFace::Hollow(_) | SeamFace::Crown(_) => {
                return (self.skin + self.toe) / SQRT_2 / cos;
            }
            SeamFace::Toed { hollow, turn, sunk } => {
                let ([centre, radius], [a, b]) = self.top(hollow, turn);
                // (how far out along this way a centre lies, and how far off it)
                let on_top = aside <= FRAC_PI_4 - a.det_atan2(b);
                let (along, off, radius) = if on_top {
                    (SQRT_2 * centre * cos, SQRT_2 * centre * sin, radius)
                } else {
                    let (x, y) = (self.toe, self.skin - sunk + hollow);
                    let (out, across) = ((x + y) / SQRT_2, (y - x) / SQRT_2);
                    (out * cos + across * sin, across * cos - out * sin, hollow)
                };
                let half = (radius * radius - off * off).max(0.0).sqrt();
                return if on_top { along + half } else { along - half };
            }
        };
        let points = self.quartic(rise);
        let on = |t: f64| {
            let s = 1.0 - t;
            let share = [
                s * s * s * s,
                4.0 * t * s * s * s,
                6.0 * t * t * s * s,
                4.0 * t * t * t * s,
                t * t * t * t,
            ];
            points
                .iter()
                .zip(share)
                .fold([0.0, 0.0], |[a, b], ([x, y], k)| [a + x * k, b + y * k])
        };
        crossed(on, [sin, cos])
    }

    /// The curve across the seam and [`PAST`] both toes: its degree, its knots, and its control points with their weights (each
    /// already times it).
    pub(crate) fn section(&self) -> (usize, Vec<f64>, Vec<P3>) {
        let whole = |points: &[P3]| {
            let mut on = up_to(points, 1.0 + PAST);
            on.reverse();
            let mut on = up_to(&on, (1.0 + 2.0 * PAST) / (1.0 + PAST));
            on.reverse();
            let ends = [0.0, 1.0].map(|knot| vec![knot; on.len()]);
            (on.len() - 1, ends.concat(), on)
        };
        let level = |[x, y]: &P2| [*x, *y, 1.0];
        let pieces = self.curve();
        let last = pieces.len().saturating_sub(1);
        let (mut knots, mut net, mut at) = (vec![0.0; 3], Vec::new(), 0.0);
        for (i, piece) in pieces.iter().enumerate() {
            let (centre, radius, start, sweep) = match *piece {
                SeamCurve::Line(points) => {
                    return whole(&points.iter().map(level).collect::<Vec<_>>());
                }
                SeamCurve::Quartic(points) => {
                    return whole(&points.iter().map(level).collect::<Vec<_>>());
                }
                SeamCurve::Conic {
                    points: [a, [x, y], b],
                    weight,
                } => return whole(&[level(&a), [x * weight, y * weight, weight], level(&b)]),
                SeamCurve::Arc {
                    centre,
                    radius,
                    start,
                    sweep,
                } => (centre, radius, start, sweep),
            };
            // (a dressed one starts where it leaves the sheet, farther in than its toe)
            let past = match self.face {
                SeamFace::Toed { hollow, turn, sunk } => {
                    // (and ends out of the sheet again, behind that toe)
                    let leaves = (1.0 - sunk / hollow).min(1.0).det_acos();
                    leaves + (turn / 2.0).max(1.5 * leaves)
                }
                _ => PAST * sweep.abs(),
            };
            let past = past.copysign(sweep);
            let before = if i == 0 { past } else { 0.0 };
            let after = if i == last { past } else { 0.0 };
            let (start, sweep) = (start - before, sweep + before + after);
            // (a quadratic takes less than half a turn)
            let parts: u32 = if sweep.abs() > 2.0 { 2 } else { 1 };
            let half = sweep / f64::from(parts) / 2.0;
            let on = |angle: f64, far: f64, weight: f64| {
                let [x, y] = [
                    centre[0] + far * angle.det_cos(),
                    centre[1] + far * angle.det_sin(),
                ];
                [x * weight, y * weight, weight]
            };
            if net.is_empty() {
                net.push(on(start, radius, 1.0));
            }
            for part in 0..parts {
                let from = start + 2.0 * half * f64::from(part);
                let weight = half.det_cos();
                net.push(on(from + half, radius / weight, weight));
                net.push(on(from + 2.0 * half, radius, 1.0));
                // (knots so far apart that one arc runs into the next at one speed)
                at += radius * half.det_sin().abs();
                knots.extend([at; 2]);
            }
        }
        knots.push(at);
        (2, knots, net)
    }

    /// The face round the bends: `down` from the axes the seam's own section times √(1 - (down / skin)²), so its toes lie on
    /// the bends' outsides. A little past the toes and over the axes, and down past [`Self::foot`], short of the point.
    #[must_use]
    pub fn surface(&self) -> SeamSurface {
        let (degree, knots, section) = self.section();
        let foot = self.foot() / self.skin;
        let [from, to] = [-PAST, ((1.0 - foot * foot).max(0.0).sqrt() / 2.0).det_acos()];
        let (middle, half) = (f64::midpoint(from, to), (to - from) / 2.0);
        // (a quarter turn is one rational quadratic: how far out, how far down, the weight)
        let round = [
            [from.det_cos(), from.det_sin(), 1.0],
            [middle.det_cos(), middle.det_sin(), half.det_cos()],
            [to.det_cos(), to.det_sin(), 1.0],
        ];
        let mut net = Vec::with_capacity(3 * section.len());
        for [out, down, weight] in round {
            net.extend(section.iter().map(|[x, y, own]| HPoint {
                x: x * out,
                y: y * out,
                z: self.skin * down * own,
                w: weight * own,
            }));
        }
        SeamSurface {
            degree: [degree, 2],
            knots: [knots, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]],
            net,
        }
    }

    /// How far down from the axes the bead goes: all but [`FOOT`] of the bends' own radius.
    #[must_use]
    pub fn foot(&self) -> f64 {
        self.skin - FOOT.min(self.skin * 8.0e-4)
    }

    /// The way down the middle of the face, from `top` over the axes to its foot, where the bends lie as `plan` says: how far
    /// along it each point is, how far out from the axes' crossing and how far down from it.
    #[must_use]
    pub fn course(&self, plan: &Plan, top: f64) -> Vec<(f64, P2)> {
        const STEPS: u32 = 48;
        let out = self.reach(0.0) * plan.stretch()[0];
        let deep = self.skin * plan.sin;
        let mut course = vec![(0.0, [out, -top])];
        let mut last = (0.0, [out, -top]);
        for step in 0..=STEPS {
            let round = PI / 2.0 * f64::from(step) / f64::from(STEPS);
            let at = [out * round.det_cos(), deep * round.det_sin()];
            let (x, y) = (at[0] - last.1[0], at[1] - last.1[1]);
            last = (last.0 + (x * x + y * y).sqrt(), at);
            course.push(last);
        }
        course
    }

    /// Whether walls that end `stands` from the crossing lie under it.
    #[must_use]
    pub fn covers(&self, stands: f64) -> bool {
        let aside = FRAC_PI_4 - stands.det_atan2(self.skin);
        let far = (stands * stands + self.skin * self.skin).sqrt();
        stands <= self.toe + SAME || far <= self.reach(aside.clamp(0.0, self.aside())) + SAME
    }
}

/// Where along the two axes the flat inside starts on the sheets' insides, `inner` from the crossing: at the walls' ends,
/// `stands` from it, or no farther off than the face over it from `toe` on reaches round the bends. `None` where an inner
/// edge lies in the inside corner or past it: flush, the inside is straight there by itself.
fn flat_from([skin, inner]: [f64; 2], toe: f64, stands: [f64; 2]) -> Option<[f64; 2]> {
    let from = stands.map(|stands| stands.max(inner * toe / skin));
    from.iter().all(|at| inner - at > MEET).then_some(from)
}

/// The flat inside of a weld round the bends: one curve, carried on along the level line between the sheets' inner edges.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatInside {
    /// The level way out of the corner square to the flat, along the first axis and the second, of length 1.
    pub across: P2,
    /// The curve, (how far out along that way, how far down from the axes): a conic's start at the seam, its apex and its
    /// end, and where the straight line on from there stops, under the bends.
    pub round: [P2; 4],
    /// The conic's weight at its apex.
    pub weight: f64,
}

/// How the two bends' axes cross in plan. A section is worked out as if they were square to each other, `a` along the one and `b` along
/// the other, with the skins as far along the axes as they lie there: it is the same section, only pushed askew, for toes that
/// touch the sheets still do, and straight lines stay straight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plan {
    /// The cosine of the angle between the two ways into the corner.
    pub cos: f64,
    /// Its sine.
    pub sin: f64,
}

impl Plan {
    /// Square to each other.
    pub const SQUARE: Self = Self { cos: 0.0, sin: 1.0 };

    /// Between the ways `one` and `other` into the corner, each of length 1.
    #[must_use]
    pub fn between(one: P3, other: P3) -> Self {
        let cos: f64 = one.iter().zip(other).map(|(a, b)| a * b).sum();
        if cos.abs() < SAME {
            return Self::SQUARE;
        }
        Self {
            cos,
            sin: (1.0 - cos * cos).max(0.0).sqrt(),
        }
    }

    /// Whether they are.
    #[must_use]
    pub fn square(&self) -> bool {
        self.cos.abs() < SAME
    }

    /// Where the point `a` along the first axis and `b` along the second lies: along the first, and out square to it.
    #[must_use]
    pub fn on(&self, [a, b]: P2) -> P2 {
        [a + b * self.cos, b * self.sin]
    }

    /// How long a millimetre of the square section is here: out along its middle, and straight across the seam.
    #[must_use]
    pub fn stretch(&self) -> [f64; 2] {
        [(1.0 + self.cos).sqrt(), (1.0 - self.cos).sqrt()]
    }

    /// How thick a layer of both sheets, on their insides, a weld lies in that is filled `deep` up from the line between the
    /// walls' inner edges, square to that: its flat face runs from the one layer's outer edge to the other's.
    #[must_use]
    pub fn from_root(&self, deep: f64) -> f64 {
        SQRT_2 * deep / self.stretch()[1]
    }

    /// Where the inner edges of walls stand that end `stands` from the crossing on their outsides, cut square.
    #[must_use]
    pub fn inner_ends(&self, [skin, inner]: [f64; 2], stands: [f64; 2]) -> [f64; 2] {
        stands.map(|stands| stands + self.cos * (skin - inner))
    }

    /// The open edge rounded off as a bend rounds it between walls that end `toe` from the crossing, an arc of a circle level with both
    /// also where they are not square to each other, `rise` higher in its middle.
    #[must_use]
    pub fn rounded(&self, skin: f64, toe: f64, rise: f64) -> SeamFace {
        if self.square() {
            return SeamFace::Bend(rise);
        }
        // (half the angle between the walls is what the arc does not turn)
        let weight = ((1.0 - self.cos) / 2.0).sqrt();
        if rise <= SAME {
            return SeamFace::Round(weight);
        }
        // raised over that arc's middle, which lies off the one of a square corner
        let middle = |weight: f64| (f64::midpoint(skin, toe) + weight * skin) / (1.0 + weight);
        let on = rise / self.stretch()[0] + SQRT_2 * (middle(weight) - middle(1.0 / SQRT_2));
        SeamFace::Bend(on.max(2.0 * SAME))
    }

    /// The face's curve across the seam as it lies here ([`SeamBead::curve`]), its points as [`Self::on`] gives them.
    #[must_use]
    pub fn curve(&self, bead: &SeamBead) -> Vec<SeamCurve> {
        if self.square() {
            return bead.curve();
        }
        let mut pieces = Vec::new();
        for piece in bead.curve() {
            match piece {
                SeamCurve::Line(points) => {
                    pieces.push(SeamCurve::Line(points.map(|p| self.on(p))));
                }
                SeamCurve::Quartic(points) => {
                    pieces.push(SeamCurve::Quartic(points.map(|p| self.on(p))));
                }
                SeamCurve::Conic { points, weight } => pieces.push(SeamCurve::Conic {
                    points: points.map(|p| self.on(p)),
                    weight,
                }),
                // (an arc pushed askew is a piece of an ellipse, by a conic that takes less than half a turn)
                SeamCurve::Arc {
                    centre,
                    radius,
                    start,
                    sweep,
                } => {
                    let parts: u32 = if sweep.abs() > 2.0 { 2 } else { 1 };
                    let half = sweep / f64::from(parts) / 2.0;
                    let at = |angle: f64, far: f64| {
                        self.on([
                            centre[0] + far * angle.det_cos(),
                            centre[1] + far * angle.det_sin(),
                        ])
                    };
                    for part in 0..parts {
                        let from = start + 2.0 * half * f64::from(part);
                        let weight = half.det_cos();
                        let points = [
                            at(from, radius),
                            at(from + half, radius / weight),
                            at(from + 2.0 * half, radius),
                        ];
                        pieces.push(SeamCurve::Conic { points, weight });
                    }
                }
            }
        }
        pieces
    }

    /// The flat inside round the bends under [`Self::under`]'s, drawn in as the face over it is: at the height where the
    /// sheets' insides lie `share` as far out as at the seam it is the seam's own times `share`. `None` where the inner edges
    /// meet in the inside corner.
    #[must_use]
    pub fn flat_inside(
        &self,
        [skin, inner]: [f64; 2],
        toe: f64,
        stands: [f64; 2],
    ) -> Option<FlatInside> {
        let ends = self.inner_ends([skin, inner], stands);
        let [p, q] = flat_from([skin, inner], toe, ends)?;
        let [a, b] = [[p, inner], [inner, q]].map(|on| self.on(on));
        let way = [a[1] - b[1], b[0] - a[0]];
        let long = (way[0] * way[0] + way[1] * way[1]).sqrt();
        let out = (a[0] * way[0] + a[1] * way[1]) / long;
        let deep = inner * self.sin;
        let on = |x: f64, y: f64| [out * x, deep * y];
        let (sin, cos) = (DRAWN_IN.det_sin(), DRAWN_IN.det_cos());
        Some(FlatInside {
            across: way.map(|x| x / long),
            round: [
                on(1.0, 0.0),
                on(1.0, (1.0 - cos) / sin),
                on(cos, sin),
                on(cos - sin, sin + cos),
            ],
            weight: (DRAWN_IN / 2.0).det_cos(),
        })
    }

    /// What lies under a face from `toe` on in the seam, from its toe on the first axis' side to that on the second's: along
    /// the walls' outsides to their ends, `stands` from the crossing each, and straight from the one sheet's inner edge to the
    /// other's, their insides `inner` from the crossing. In the square section's points.
    #[must_use]
    pub fn under(&self, [skin, inner]: [f64; 2], toe: f64, stands: [f64; 2]) -> Vec<P2> {
        let ([p, q], ends) = (stands, self.inner_ends([skin, inner], stands));
        // (two points in one place where the edges meet in the inside corner)
        let [from, to] = flat_from([skin, inner], toe, ends).unwrap_or([inner; 2]);
        let all = [
            [toe, skin],
            [p, skin],
            [ends[0], inner],
            [from, inner],
            [inner, to],
            [inner, ends[1]],
            [skin, q],
            [skin, toe],
        ];
        let mut points: Vec<P2> = Vec::with_capacity(all.len());
        for [x, y] in all {
            let same = |[a, b]: &P2| (a - x).abs() <= SAME && (b - y).abs() <= SAME;
            if !points.last().is_some_and(same) {
                points.push([x, y]);
            }
        }
        points
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bezier::bezier_point;

    impl SeamBead {
        /// The face's point in the direction `aside` from the plane midway between the walls (towards the first axis) and
        /// `round` from the axes' plane down to the base: how far out along that middle, how far aside, how far down.
        fn at(&self, aside: f64, round: f64) -> P3 {
            let out = aside.det_cos() * round.det_cos();
            let across = aside.det_sin();
            let down = aside.det_cos() * round.det_sin();
            let level = (out * out + across * across).sqrt();
            let near = level * self.skin / self.reach(across.abs().det_atan2(out.abs()));
            let far = self.skin / (down * down + near * near).sqrt();
            [far * out, far * across, far * down]
        }
    }

    fn bead(face: SeamFace) -> SeamBead {
        SeamBead {
            skin: 9.0,
            toe: 5.0,
            face,
        }
    }

    /// Down the middle of the flat face between walls 9 out that end 5 from the crossing, 14 / √2 = 9.8995 out: 31 straight down, then a
    /// quarter of an ellipse of 9.8995 and 9, π (3 (a + b) - √((3 a + b) (a + 3 b))) / 4 = 14.852 (Ramanujan).
    #[test]
    fn a_seam_s_course_runs_down_and_round_to_the_foot() {
        let course = bead(SeamFace::Hollow(0.0)).course(&Plan::SQUARE, 31.0);
        let (a, b) = (14.0 / SQRT_2, 9.0_f64);
        let round = PI * (3.0 * (a + b) - ((3.0 * a + b) * (a + 3.0 * b)).sqrt()) / 4.0;
        let (long, end) = course[course.len() - 1];
        assert!((long - 31.0 - round).abs() < 5.0e-3, "{long}");
        assert!(end[0].abs() < 1.0e-9 && (end[1] - 9.0).abs() < 1.0e-9);
        assert!(course.windows(2).all(|two| two[1].0 > two[0].0));
    }

    /// Walls 60 degrees to each other in plan, outsides 9 from the bends' axes, so 9 / sin 60 = 10.392 along them, that end 7.0682 from
    /// the sharp corner: the face is the circle's arc of 7.0682 tan 30 = 4.0808 level with both, all of it, and round the bends the
    /// spline is its own section still. Walls 4 thick cut square end 4 / tan 60 = 2.3094 nearer on their insides.
    #[test]
    fn a_round_between_walls_askew_is_an_arc_of_a_circle() {
        let half = 3.0_f64.sqrt() / 2.0;
        let plan = Plan::between([1.0, 0.0, 0.0], [0.5, half, 0.0]);
        assert!((plan.cos - 0.5).abs() < 1.0e-12 && (plan.sin - half).abs() < 1.0e-12);
        let (skin, inner) = (9.0 / half, 5.0 / half);
        let toe = skin - 7.0682;
        let round = SeamBead {
            skin,
            toe,
            face: plan.rounded(skin, toe, 0.0),
        };
        let radius = 7.0682 / 3.0_f64.sqrt();
        // its centre lies on the way in from the sharp corner, square off both walls
        let corner = plan.on([skin; 2]);
        let far = (corner[0] * corner[0] + corner[1] * corner[1]).sqrt();
        let centre = corner.map(|x| x * (far - 2.0 * radius) / far);
        let [SeamCurve::Conic { points, weight }] = plan.curve(&round)[..] else {
            panic!("one conic")
        };
        for step in 0..=10 {
            let t = f64::from(step) / 10.0;
            let share = [(1.0 - t) * (1.0 - t), 2.0 * t * (1.0 - t) * weight, t * t];
            let on = |k: usize| {
                let sum: f64 = share.iter().zip(points).map(|(w, p)| w * p[k]).sum();
                sum / share.iter().sum::<f64>()
            };
            let (x, y) = (on(0) - centre[0], on(1) - centre[1]);
            let off = (x * x + y * y).sqrt() - radius;
            assert!(off.abs() < 1.0e-9, "{step}: {off}");
        }
        // raised, it stands that much higher in its middle
        let raised = SeamBead {
            face: plan.rounded(skin, toe, 0.5),
            ..round
        };
        let more = (raised.reach(0.0) - round.reach(0.0)) * plan.stretch()[0];
        assert!((more - 0.5).abs() < 1.0e-5, "{more}");
        let ends = plan.inner_ends([skin, inner], [toe; 2]);
        assert!((ends[0] - toe - 4.0 / 3.0_f64.sqrt()).abs() < 1.0e-9);
        // the flat inside runs from the one inner edge to the other: both lie as far out along its way
        let flat = plan.flat_inside([skin, inner], toe, [toe; 2]).unwrap();
        for edge in [[ends[0], inner], [inner, ends[1]]] {
            let [x, y] = plan.on(edge);
            let out = x * flat.across[0] + y * flat.across[1];
            assert!((out - flat.round[0][0]).abs() < 1.0e-9);
        }
    }

    /// Walls 9 out that end 5 from the crossing, 4 from the sharp corner. The round is a quarter circle of 4 about (5, 5):
    /// its middle 5 √2 + 4 out, raised by 1 one more; the line between the toes 14 / √2 out, 1 hollow one less.
    #[test]
    fn a_seam_s_section_is_as_far_out_as_its_face_says() {
        let line = 14.0 / SQRT_2;
        for (face, out) in [
            (SeamFace::Bend(0.0), 5.0 * SQRT_2 + 4.0),
            (SeamFace::Bend(1.0), 5.0 * SQRT_2 + 5.0),
            (SeamFace::Hollow(0.0), line),
            (SeamFace::Hollow(1.0), line - 1.0),
            (SeamFace::Crown(0.8), line + 0.8),
        ] {
            let bead = bead(face);
            let [middle, across, down] = bead.at(0.0, 0.0);
            assert!((middle - out).abs() < 1.0e-9, "{face:?}: {middle}");
            assert!(across.abs() < 1.0e-12 && down.abs() < 1.0e-12);
            // both toes at the walls' ends, (9, 5) from the crossing
            let [out, across, _] = bead.at(bead.aside(), 0.0);
            let off = (out - line).abs() + (across - 4.0 / SQRT_2).abs();
            assert!(off < 1.0e-9, "{face:?}: {out}, {across}");
        }
    }

    /// Round the bends: 60 degrees round, the bends' skins lie 4.5 from the axes and 9 sin 60 = 7.7942 down, and the section
    /// is half the seam's. It closes at the bottom, 9 down, where the sheets' outsides meet.
    #[test]
    fn a_seam_s_section_is_drawn_in_evenly_round_the_bends() {
        for face in [
            SeamFace::Bend(0.0),
            SeamFace::Bend(1.0),
            SeamFace::Hollow(0.0),
            SeamFace::Hollow(1.0),
            SeamFace::Toed {
                hollow: 6.5,
                turn: 0.2,
                sunk: 0.0,
            },
        ] {
            let bead = bead(face);
            for share in [0.0, 0.5, 1.0] {
                let up = bead.at(share * bead.aside(), 0.0);
                let want = [up[0] / 2.0, up[1] / 2.0, 9.0 * (PI / 3.0).det_sin()];
                let far = want.iter().map(|x| x * x).sum::<f64>().sqrt();
                let got = bead.at((want[1] / far).det_asin(), want[2].det_atan2(want[0]));
                let off: f64 = got.iter().zip(want).map(|(a, b)| (a - b).abs()).sum();
                assert!(off < 1.0e-8, "{face:?}, {share}: {got:?} for {want:?}");
            }
            let [out, _, down] = bead.at(0.0, PI / 2.0);
            assert!((down - 9.0).abs() < 1.0e-9 && out.abs() < 1.0e-9);
        }
    }

    /// The spline round the bends lies on the seam's section, drawn in by √(1 - (down / 9)²), everywhere, to 1e-9: as laid through
    /// points it was up to 4e-4 off along the toes, and the kernel did not find it and the bends' ends to be one line (W962). It
    /// runs on past both toes and past the foot, 0.002 short of the point 9 down.
    #[test]
    fn a_face_s_spline_is_true_to_the_section_and_to_the_bends() {
        let toed = SeamBead::toed([9.0, 0.06], 4.86, [16.0, PI / 20.0, 0.01], None);
        let steep = SeamFace::Toed {
            hollow: 6.5,
            turn: 0.6,
            sunk: 0.01,
        };
        let all = [
            bead(SeamFace::Bend(0.0)),
            bead(SeamFace::Bend(0.5)),
            bead(SeamFace::Hollow(0.0)),
            bead(SeamFace::Hollow(0.5)),
            toed,
            bead(steep),
        ];
        for bead in all {
            let SeamSurface { degree, knots, net } = bead.surface();
            let [across, down] = [&knots[0], &knots[1]].map(Vec::len);
            assert_eq!(net.len(), (across - degree[0] - 1) * (down - degree[1] - 1));
            assert!(net.iter().all(|h| h.w > 0.0));
            let rows: Vec<&[HPoint]> = net.chunks(net.len() / 3).collect();
            let (mut past, mut low) = ([false; 2], 0.0_f64);
            for v in 0..=10 {
                for start in (0..rows[0].len() - 1).step_by(degree[0]) {
                    for u in 0..=10 {
                        let row = |k: usize| {
                            bezier_point(&rows[k][start..=start + degree[0]], f64::from(u) / 10.0)
                        };
                        let on = bezier_point(&[row(0), row(1), row(2)], f64::from(v) / 10.0);
                        let at = on.project().unwrap();
                        low = low.max(at.z);
                        let share = (1.0 - (at.z / 9.0) * (at.z / 9.0)).sqrt();
                        let (x, y) = (at.x / share, at.y / share);
                        let aside = FRAC_PI_4 - y.det_atan2(x);
                        if aside.abs() > bead.aside() {
                            past[usize::from(aside > 0.0)] = true;
                            continue;
                        }
                        let off = (x * x + y * y).sqrt() - bead.reach(aside.abs());
                        assert!(off.abs() < 1.0e-9, "{:?}: {off} at {at:?}", bead.face);
                    }
                }
            }
            assert_eq!(past, [true; 2], "{:?}: past both toes", bead.face);
            assert!((bead.foot() - 8.998).abs() < 1.0e-12 && low > bead.foot());
        }
    }

    /// The spline of a face that leaves the sheets at 4 degrees ends over them behind both toes, 0.003 under them there or 0.012 over: one that
    /// ends inside a sheet does not cut it.
    #[test]
    fn a_low_face_s_spline_ends_over_the_sheets_w962i() {
        for sunk in [0.003, -0.012] {
            let face = SeamFace::Toed {
                hollow: 2.0,
                turn: PI / 45.0,
                sunk,
            };
            let (_, _, net) = bead(face).section();
            let (first, last) = (net[0], net[net.len() - 1]);
            assert!(
                first[0] > 9.002 && last[1] > 9.002,
                "{sunk}: {first:?}, {last:?}"
            );
        }
    }

    /// 2 deep from the root between walls whose inner edges stand at (4.86, 5) and (5, 4.86) from the crossing: layers of 2 √2, so the face runs
    /// from (4.86, 7.8284) to (7.8284, 4.86), 2 √2 farther out along both axes together, 2 square to it. At 60 degrees in plan, 1 deep: the
    /// ends stand at 120 degrees to each other, so 1 up is 1 / sin 30 = 2 along them, which are cut square to the sheet. A crown of half the
    /// width c may stand c tan 21.5 high.
    #[test]
    fn a_weld_from_its_root_lies_in_a_layer_of_the_sheets_w962h() {
        let thick = Plan::SQUARE.from_root(2.0);
        assert!((thick - 2.0 * SQRT_2).abs() < 1.0e-12, "{thick}");
        let up = ((5.0 + thick + 4.86) - (5.0 + 4.86)) / SQRT_2;
        assert!((up - 2.0).abs() < 1.0e-12, "{up}");
        let askew = Plan::between([1.0, 0.0, 0.0], [0.5, 3.0_f64.sqrt() / 2.0, 0.0]).from_root(1.0);
        assert!((askew - 2.0).abs() < 1.0e-12, "{askew}");
        let most = highest_crown(9.0, 5.0);
        assert!((most - 2.0 * SQRT_2 * 0.393_910).abs() < 1.0e-5, "{most}");
        // it stands on both toes, and nowhere past the wall's end beside it
        let [piece] = bead(SeamFace::Crown(most)).curve()[..] else {
            panic!("one piece")
        };
        let SeamCurve::Arc {
            centre,
            radius,
            start,
            sweep,
        } = piece
        else {
            panic!("an arc")
        };
        for step in 0..=20 {
            let angle = start + sweep * f64::from(step) / 20.0;
            let at = [
                centre[0] + radius * angle.det_cos(),
                centre[1] + radius * angle.det_sin(),
            ];
            assert!(at.iter().all(|x| *x > 5.0 - 1.0e-9), "{at:?}");
        }
    }

    /// The curve across the seam: a quarter turn about (5, 5) from (9, 5); 1 hollow, half the line 2 √2 long, a radius of
    /// (8 + 1) / 2 = 4.5, turning by 4 atan(1 / (2 √2)) the other way, and ending on the other toe.
    #[test]
    fn a_seam_s_curve_is_one_arc() {
        let arc = |face: SeamFace| match bead(face).curve()[..] {
            [
                SeamCurve::Arc {
                    centre,
                    radius,
                    start,
                    sweep,
                },
            ] => (centre, radius, start, sweep),
            ref other => panic!("no arc: {other:?}"),
        };
        let (centre, radius, start, sweep) = arc(SeamFace::Bend(0.0));
        assert!((centre[0] - 5.0).abs() < 1.0e-12 && (radius - 4.0).abs() < 1.0e-12);
        assert!(start.abs() < 1.0e-12 && (sweep - PI / 2.0).abs() < 1.0e-12);
        let (centre, radius, start, sweep) = arc(SeamFace::Hollow(1.0));
        let turn = 4.0 * (1.0 / (2.0 * SQRT_2)).det_atan();
        assert!((radius - 4.5).abs() < 1.0e-12 && (sweep + turn).abs() < 1.0e-9);
        let end = start + sweep;
        let to = [
            centre[0] + radius * end.det_cos(),
            centre[1] + radius * end.det_sin(),
        ];
        assert!((to[0] - 5.0).abs() + (to[1] - 9.0).abs() < 1.0e-9, "{to:?}");
        let flat = bead(SeamFace::Hollow(0.0)).curve();
        assert_eq!(flat, [SeamCurve::Line([[9.0, 5.0], [5.0, 9.0]])]);
    }

    /// SM01 as drawn: outsides 4 from the axes, the walls end 1.86 from them, toes 2.4 onto the sheets, hollow 8 turning by 9
    /// degrees, 0.005 sunk. The top's radius (4.535 + 8 (1 - cos 9 - sin 9)) / (sin 9 + cos 9) = 2.9560, about
    /// (8 + 2.9560) sin 9 - 0.54 = 1.1739 on both axes: its middle 4.6161 out, 0.15 under the bend's round. It leaves the
    /// sheets √(0.005 x 15.995) = 0.2828 in from its toes, 2 degrees steep; from there the arcs run into each other.
    #[test]
    fn a_dressed_face_is_three_arcs_that_run_into_each_other() {
        let nine = PI / 20.0;
        let bead = SeamBead::toed([4.0, -0.54], 1.86, [8.0, nine, 0.005], None);
        assert_eq!(
            bead.face,
            SeamFace::Toed {
                hollow: 8.0,
                turn: nine,
                sunk: 0.005
            }
        );
        assert!((bead.at(0.0, 0.0)[0] - 4.6161).abs() < 1.0e-4);
        let edge = bead.edge();
        assert!((edge + 0.2572).abs() < 1.0e-4, "{edge}");
        let mut at = [4.0, edge];
        let mut way = PI / 2.0 - (1.0 - 0.005 / 8.0_f64).det_acos();
        let pieces = bead.curve();
        assert_eq!(pieces.len(), 3);
        for piece in pieces {
            let SeamCurve::Arc {
                centre,
                radius,
                start,
                sweep,
            } = piece
            else {
                panic!("an arc")
            };
            let on = |angle: f64| {
                [
                    centre[0] + radius * angle.det_cos(),
                    centre[1] + radius * angle.det_sin(),
                ]
            };
            let from = on(start);
            assert!((from[0] - at[0]).abs() + (from[1] - at[1]).abs() < 1.0e-9);
            let ahead = start + sweep.signum() * PI / 2.0;
            assert!(((ahead - way).det_cos() - 1.0).abs() < 1.0e-12, "no kink");
            (at, way) = (on(start + sweep), ahead + sweep);
        }
        assert!(
            (at[0] - edge).abs() + (at[1] - 4.0).abs() < 1.0e-9,
            "{at:?}"
        );
        assert!(way.det_cos() < -0.999, "all but level with the wall");
        // on the walls or over them all the way, and as high as asked over the round between the ends: 1.86 √2 + 2.14 + 0.5
        assert!(bead.covers(1.86));
        let high = SeamBead::toed([4.0, -0.54], 1.86, [8.0, nine, 0.005], Some(0.5));
        assert!((high.at(0.0, 0.0)[0] - (1.86 * SQRT_2 + 2.64)).abs() < 1.0e-5);
    }

    /// Insides 5 from the crossing, walls that end 4.8 and 4.6 from it: straight between their inner edges. Where these lie in
    /// the inside corner, or all but (0.02), nothing is cut off it; a wall that ends 1 off is flush up to where the face starts
    /// round the bends, 5 x 4.5 / 9.
    #[test]
    fn a_seam_s_inside_is_straight_from_edge_to_edge() {
        let under_seam = |radii, toe, stands| Plan::SQUARE.under(radii, toe, stands);
        let short = under_seam([9.0, 5.0], 4.8, [4.8, 4.6]);
        let want = [
            [4.8, 9.0],
            [4.8, 5.0],
            [5.0, 4.6],
            [9.0, 4.6],
            [9.0, 4.8],
        ];
        assert_eq!(short, want);
        let level = under_seam([9.0, 5.0], 5.0, [5.0, 5.0]);
        assert_eq!(level, [[5.0, 9.0], [5.0, 5.0], [9.0, 5.0]]);
        assert!(under_seam([9.0, 5.0], 4.98, [4.98; 2]).contains(&[5.0, 5.0]));
        assert!(Plan::SQUARE
            .flat_inside([9.0, 5.0], 4.98, [4.98; 2])
            .is_none());
        let far = under_seam([9.0, 5.0], 4.5, [1.0, 4.5]);
        assert_eq!(far[1..5], [[1.0, 9.0], [1.0, 5.0], [2.5, 5.0], [5.0, 4.5]]);
    }

    /// Under a face from 3.6 on, that reaches 5 x 3.6 / 9 = 2 round the bends, no farther than the wall's end at 2:
    /// round the bends the flat between the edges (2, 5) and (5, 4) lies across (1, 3) / √10, 17 / √10 out at the seam. 60 degrees
    /// round, 5 sin 60 = 4.3301 down, it is half as far out, between (1, 2.5) and (2.5, 2). It leaves the bends before their
    /// bottom: 5 down it is nearer to the middle than both, and it goes on past that.
    #[test]
    fn a_flat_inside_is_drawn_in_round_the_bends() {
        let flat = Plan::SQUARE
            .flat_inside([9.0, 5.0], 3.6, [2.0, 4.0])
            .unwrap();
        let ten = 10.0_f64.sqrt();
        let off = (flat.across[0] - 1.0 / ten).abs() + (flat.across[1] - 3.0 / ten).abs();
        assert!(off < 1.0e-12, "{:?}", flat.across);
        // the conic at 60 of its 75 degrees, by the angle's own share of its two halves
        let [a, apex, b, past] = flat.round;
        let (s, t) = ((PI / 24.0).det_sin(), (PI / 6.0).det_sin());
        let (wa, wm, wb) = (s * s, 2.0 * s * t * flat.weight, t * t);
        let on = |k: usize| (wa * a[k] + wm * apex[k] + wb * b[k]) / (wa + wm + wb);
        assert!((on(0) - 17.0 / ten / 2.0).abs() < 1.0e-9, "{}", on(0));
        assert!((on(1) - 5.0 * (PI / 3.0).det_sin()).abs() < 1.0e-9);
        assert!((a[0] - 17.0 / ten).abs() < 1.0e-12 && a[1].abs() < 1.0e-12);
        assert!(past[1] > 6.0 && past[0] < 0.0 && b[1] < 5.0 && b[0] > 0.0);
        // on the line, straight on from the conic
        let turn = (b[0] - apex[0]) * (past[1] - b[1]) - (b[1] - apex[1]) * (past[0] - b[0]);
        assert!(turn.abs() < 1.0e-9, "no kink: {turn}");
    }
}
