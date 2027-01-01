//! The channel under the flat end of a round bar or tube that stands over a round of another part: the rounded
//! edge of a box as wide as the tube, or a round post. The bar's end touches the round along one line, and
//! beside it the round falls away. This is the solid filling the channel out to the plane touching both, from
//! where the gap at the bar's rim is `limit` on one side, over the widest gap, to where it is again on the other.
//!
//! In its own axes `x` runs out across the round from the line of touch, `y` along the round and `z` out of it,
//! so the bar's end lies on `z = 0`, its axis at `x = -offset`. Square to the round's axis every section is the
//! straight line from the bar's rim to the round it touches (or a bow over it), the round's arc back to the
//! root, the root, and the bar's end. The root is the bore's edge of a tube, closed straight down from it, and
//! never nearer the line of touch than where the gap is [`ROOT`].
//!
//! A tube may be wider than the box it stands on: the box's corner ends a quarter turn on, in the box's side, and
//! over the stretch where the tube's rim stands out past that side the line runs from the rim to the corner's end.
//! Under a solid bar as wide the solid ends there flush with the box's side, and the rim stays bare.
//!
//! A bead laid round the bar as far as `limit` ends in a plane square to its root, which leans over the channel.
//! So past that root the channel's two ends follow that plane, as far as such a bead reaches (`beside`).
//!
//! | Rust            | What it is                                              |
//! |-----------------|---------------------------------------------------------|
//! | [`FootChannel`] | The channel, and how it is filled                       |
//! | [`Patch`]       | One face of the solid: its skin, its edges, its way out |
//! | [`Skin`]        | The surface a patch lies on                             |
//!
//! A round post goes on round past that quarter turn, and a bar wider than it is filled to there all the same. Off the middle
//! of a post the bar's axis may lie on the channel's side of the line of touch (a negative `offset`), by no more than the ends
//! lie out from it. A bar leaning along the round, its end cut to lie on it, is one standing straight, drawn out along the
//! round ([`Place::axes`]).
//!
//! A bar may stand off the round by a `gap` less than the limit: the channel is then filled in to the line where the two are
//! nearest, or to a tube's bore, and closed straight across the gap there.
//!
//! Not covered: a tube whose bore comes out past the round ([`bore_open`]), a bar leaning across it. With a depth, and where the bar's rim runs nearly straight across at an end, the ends are flat, square to the round's
//! axis.

use std::f64::consts::FRAC_PI_2;

use crate::det::DetMath;
use crate::vector::{add, cross, dot, scaled, sub};

type P2 = [f64; 2];
type P3 = [f64; 3];

/// The least gap at the root (mm): nearer the line of touch the solid would close to nothing.
const ROOT: f64 = 0.02;
/// How far under the line touching the round the solid meets it (mm), so that the two do not run out into each
/// other at no angle.
const UNDER: f64 = 1e-3;
/// A stretch of the bar's rim shorter than this along the round (mm) is not laid by itself.
const SHORT: f64 = 0.05;
/// How far a curve may leave the round (mm).
const OFF: f64 = 2e-6;
/// The pieces a curve along the channel, and one across its end, is first laid in; doubled till it lies on the
/// round, up to [`MOST_PIECES`].
const PIECES: usize = 24;
const END_PIECES: usize = 4;
const MOST_PIECES: usize = 384;
/// Strips a bowed face is laid in, from the bar to the round.
const STRIPS: f64 = 8.0;
/// The least angle on the round (radians) between two corners of an end.
const SLIM: f64 = 0.02;
/// The cosine of the angle about the bar's axis past which an end stands square: 80 degrees on, the plane of the bead beside
/// runs along the channel, not over it.
const STEEP: f64 = 0.17;
/// Two lengths that are the same (mm): a bar may reach this much farther out than the round and still be no wider.
pub const SAME: f64 = 1e-6;
/// Where the root is looked for a change of what bounds it, over half the channel's length.
const LOOKS: usize = 256;

/// The channel and how it is filled: see the module's notes. Lengths in mm.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootChannel {
    /// The round's radius.
    pub round: f64,
    /// The bar's radius.
    pub bar: f64,
    /// A tube's inner radius.
    pub bore: Option<f64>,
    /// How far the line of touch lies from the bar's axis; negative where the axis lies on the channel's side of it.
    pub offset: f64,
    /// How far the bar's end stands off the round where they are nearest.
    pub gap: f64,
    /// The gap at the bar's rim where the solid ends.
    pub limit: f64,
    /// How deep the channel is filled from the line touching both; whole without.
    pub depth: Option<f64>,
    /// How high the face bows over that line.
    pub height: f64,
    /// How far a bead round the bar, past the ends, reaches along the round.
    pub beside: f64,
}

/// The surface a patch lies on.
#[derive(Clone, Debug, PartialEq)]
pub enum Skin {
    /// The plane of its edges.
    Flat,
    /// The round: the line from `from` to `to`, along its axis, turned by `turn` (radians) about `axis` at `centre`.
    Round {
        /// The line's start, before the patch's first edge.
        from: P3,
        /// Its end.
        to: P3,
        /// A point of the axis.
        centre: P3,
        /// The axis.
        axis: P3,
        /// How far it turns.
        turn: f64,
    },
    /// The straight lines between two curves of as many pieces.
    Ruled([Vec<P3>; 2]),
}

/// One face of the solid.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    /// The surface it lies on.
    pub skin: Skin,
    /// Its edges, each beginning where the one before ends, counter-clockwise seen from outside: two points a
    /// line, else the control points of a chain of cubic pieces.
    pub edges: Vec<Vec<P3>>,
    /// A point of it.
    pub at: P3,
    /// The way out of the solid there.
    pub out: P3,
}

/// Where the channel lies: a point on the line of touch beside the bar's axis, and its three directions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// That point.
    pub at: P3,
    /// `x`, `y` and `z` as the module's notes have them, right-handed. Of length 1, but `y` as much longer as the end of a bar
    /// that leans along the round is than one of a bar standing straight.
    pub axes: [P3; 3],
}

impl Place {
    fn way(&self, p: P3) -> P3 {
        let [x, y, z] = self.axes;
        add(add(scaled(x, p[0]), scaled(y, p[1])), scaled(z, p[2]))
    }

    fn point(&self, p: P3) -> P3 {
        add(self.at, self.way(p))
    }
}

/// Whether the bore of a tube (its inner radius `bore`, its axis `offset` from the line of touch) comes out past
/// the end of the round, so that nothing of the tube's wall stands over the round there.
#[must_use]
pub fn bore_open(round: f64, bore: f64, offset: f64) -> bool {
    bore - offset >= round * (FRAC_PI_2 - short(round) - SLIM).det_sin()
}

/// How far short of where the face would touch the round it meets it (radians), [`UNDER`] that line.
fn short(round: f64) -> f64 {
    (2.0 * UNDER / round).sqrt()
}

impl FootChannel {
    /// How far the solid reaches along the round, either way from the bar's axis. `None` where the gap at the
    /// bar's rim never passes the limit, or for a joint not covered.
    #[must_use]
    pub fn reach(&self) -> Option<f64> {
        Ends::new(self).map(|e| e.far + e.most)
    }

    /// Half the length along the round of the bar's rim that lies over the channel.
    #[must_use]
    pub fn half(&self) -> Option<f64> {
        Ends::new(self).map(|e| e.far)
    }

    /// How deep the channel is filled halfway along, in from the line between its toes.
    #[must_use]
    pub fn deep(&self) -> Option<f64> {
        let ends = Ends::new(self)?;
        let out = ends.out(0.0);
        let root = self.bore.map_or(0.0, |b| (b - self.offset).max(0.0));
        let whole = (ends.rim(0.0, out) - root) * ends.touch(0.0, out).det_sin();
        Some(self.depth.map_or(whole, |depth| depth.min(whole)))
    }

    /// Where a tube's bore bounds the root: how far the root stands open halfway along, and over how much of the round
    /// the solid is held there. `None` where the channel closes at its root, or its depth bounds it.
    #[must_use]
    pub fn open_root(&self) -> Option<[f64; 2]> {
        let ends = Ends::new(self)?;
        let out = ends.out(0.0);
        let [_, angles] = ends.starts(0.0, out);
        let root = pick(angles, 1);
        let held = ends.toe(0.0, out) - root;
        (greatest(angles) == 1).then(|| {
            [
                self.gap + self.round * (1.0 - root.det_cos()),
                self.round * held,
            ]
        })
    }

    /// The highest bow that is no more than half a circle over the narrowest section.
    #[must_use]
    pub fn highest(&self) -> Option<f64> {
        Ends::new(self).map(|e| 0.499 * e.edge)
    }

    /// The solid's faces, at `place`. `None` as for [`FootChannel::reach`].
    #[must_use]
    pub fn patches(&self, place: &Place) -> Option<Vec<Patch>> {
        let mut patches = Ends::new(self)?.patches()?;
        for patch in &mut patches {
            let place_all = |points: &mut Vec<P3>| {
                for p in points {
                    *p = place.point(*p);
                }
            };
            patch.edges.iter_mut().for_each(place_all);
            match &mut patch.skin {
                Skin::Flat => {}
                Skin::Ruled(rails) => rails.iter_mut().for_each(place_all),
                Skin::Round {
                    from,
                    to,
                    centre,
                    axis,
                    ..
                } => {
                    for p in [from, to, centre] {
                        *p = place.point(*p);
                    }
                    *axis = unit(place.way(*axis));
                }
            }
            patch.at = place.point(patch.at);
            patch.out = unit(place.way(patch.out));
        }
        Some(patches)
    }
}

/// `way` of length 1.
fn unit(way: P3) -> P3 {
    scaled(way, 1.0 / dot(way, way).sqrt().max(f64::MIN_POSITIVE))
}

/// The channel with its two ends worked out.
struct Ends<'a> {
    on: &'a FootChannel,
    /// The angle about the bar's axis, and the way along the round, of the rim's point at an end.
    turn: f64,
    far: f64,
    /// How far out that point lies from the line of touch.
    edge: f64,
    /// Up to which angle about the bar's axis its rim stands out past the round's end.
    hang: Option<f64>,
    /// The angle on the round of the point under it: the root of the bead beside, there.
    lean: f64,
    /// Whether the ends stand square to the round's axis all over.
    square: bool,
    /// The angle on the round that the bead beside reaches to, where that is short of the toe.
    past: Option<f64>,
    /// How far the ends run out past `far` there.
    most: f64,
}

impl<'a> Ends<'a> {
    fn new(on: &'a FootChannel) -> Option<Self> {
        let sizes = [on.round, on.bar, on.limit, on.beside];
        let sound = sizes.iter().all(|v| v.is_finite() && *v > 0.0)
            && on.height.is_finite()
            && on.offset.is_finite()
            && on.gap.is_finite()
            && (0.0..on.limit).contains(&on.gap)
            && on.bore.is_none_or(|b| b > 0.0 && b < on.bar)
            && on.depth.is_none_or(|d| d > 0.0);
        // (so far the round has fallen away where the solid ends)
        let fall = on.limit - on.gap;
        let edge = (fall * (2.0 * on.round - fall)).max(0.0).sqrt();
        if !sound || on.bar - on.offset <= edge || edge + on.offset < 0.0 {
            return None;
        }
        let turn = ((edge + on.offset) / on.bar).det_acos();
        let hang = (on.bar - on.offset > on.round + UNDER)
            .then(|| ((on.round + on.offset) / on.bar).det_acos());
        let hardly = |hang: f64| (turn.det_sin() - hang.det_sin()) * on.bar < SHORT;
        let (edge, turn) = match hang {
            // (the round itself falls away no further than the limit, or hardly: only past its end is there more)
            Some(hang) if fall >= on.round || hardly(hang) => (on.round, hang),
            _ if fall >= on.round => return None,
            _ => (edge, turn),
        };
        if turn < SLIM {
            return None;
        }
        let mut ends = Self {
            on,
            turn,
            far: on.bar * turn.det_sin(),
            edge,
            hang,
            lean: (edge / on.round).min(1.0).det_asin(),
            square: true,
            past: None,
            most: 0.0,
        };
        let root = |along: f64, out: bool| {
            let [_, angles] = ends.starts(along, out);
            pick(angles, greatest(angles))
        };
        // (a bore open past the round, or a depth of next to nothing under a leaning face)
        if hang.is_some() && root(0.0, true) >= ends.toe(0.0, true) - SLIM {
            return None;
        }
        let out = ends.out(turn);
        let (toe, root) = (ends.toe(turn, out), root(ends.far, out));
        let steep = turn.det_cos() < STEEP;
        if on.depth.is_some() || steep || ends.lean < root + SLIM || ends.lean > toe - SLIM {
            return Some(ends);
        }
        // the bead beside leaves its root along the round, square to the root there: how much of that way goes
        // round, the rest running along
        let (sin, cos) = turn.det_sin_cos();
        let round = cos * ends.lean.det_cos();
        let half = 0.5 * on.beside * round / (sin * sin + round * round).sqrt() / on.round;
        let past = ends.lean + (2.0 * half.min(1.0).det_asin()).max(SLIM);
        ends.square = false;
        ends.past = Some(past).filter(|past| *past < toe - SLIM);
        ends.most = ends.over(ends.on_round(ends.past.unwrap_or(toe)));
        Some(ends)
    }

    /// How far out the face begins on the bar's end at `turn` about its axis: at the rim or, where that stands `out`
    /// past the round's end on a solid bar, in line with that end.
    fn rim(&self, turn: f64, out: bool) -> f64 {
        if out && self.on.bore.is_none() {
            return self.on.round;
        }
        self.on.bar * turn.det_cos() - self.on.offset
    }

    /// Whether the bar's rim at `turn` stands out past the round's end.
    fn out(&self, turn: f64) -> bool {
        self.hang.is_some_and(|hang| turn.abs() <= hang)
    }

    /// The angle of the way straight out of the section's face at `turn`: where the line from the rim touches the
    /// round or, with the rim `out` past the round's end, square to the line from the rim to that end.
    fn touch(&self, turn: f64, out: bool) -> f64 {
        let rim = self.rim(turn, out);
        let (round, deep) = (self.on.round, self.on.round + self.on.gap);
        if out {
            FRAC_PI_2 + ((rim - round) / deep).det_atan()
        } else {
            rim.det_atan2(deep)
                + (round / (rim * rim + deep * deep).sqrt())
                    .min(1.0)
                    .det_acos()
        }
    }

    /// The angle on the round where the solid's face meets it.
    fn toe(&self, turn: f64, out: bool) -> f64 {
        let touch = if out {
            FRAC_PI_2
        } else {
            self.touch(turn, false)
        };
        touch - short(self.on.round)
    }

    /// The section's point on the round at `angle`.
    fn on_round(&self, angle: f64) -> P2 {
        let (sin, cos) = angle.det_sin_cos();
        [
            self.on.round * sin,
            self.on.round * (cos - 1.0) - self.on.gap,
        ]
    }

    /// The face's point `share` of the way from the rim at `turn` to the round.
    fn face(&self, turn: f64, share: f64, out: bool) -> P2 {
        let (rim, toe) = (self.rim(turn, out), self.on_round(self.toe(turn, out)));
        let (sin, cos) = self.touch(turn, out).det_sin_cos();
        let bow = 4.0 * self.on.height * share * (1.0 - share);
        [
            rim + (toe[0] - rim) * share + bow * sin,
            toe[1] * share + bow * cos,
        ]
    }

    /// How far along the round, past an end's rim, the end plane of the bead beside lies at a section's point.
    fn over(&self, p: P2) -> f64 {
        let way = self.turn.det_tan();
        way * (p[0] - self.edge) - way * self.lean.det_tan() * (p[1] + self.on.limit)
    }

    /// The section's point `p` at `along` the round, moved on by its share of an end's `shift`.
    fn lift(&self, along: f64, p: P2, shift: f64) -> P3 {
        [p[0], along + along / self.far * shift, p[1]]
    }

    /// What may bound the solid at its root, `along` the round: how far out on the bar's end, and the angles on
    /// the round. The greatest of each does: the least gap, the bore, the depth. `out`: the bar's rim there stands
    /// out past the round's end.
    fn starts(&self, along: f64, out: bool) -> [[f64; 3]; 2] {
        let round = self.on.round;
        let least = (2.0 * round * (ROOT - self.on.gap).max(0.0)).sqrt();
        let mut starts = [[least, f64::NEG_INFINITY, f64::NEG_INFINITY]; 2];
        let angle = |out: f64| (out / round).clamp(-1.0, 1.0).det_asin();
        starts[1][0] = angle(least);
        if let Some(bore) = self.on.bore.filter(|b| *b > along.abs()) {
            let out = (bore * bore - along * along).sqrt() - self.on.offset;
            (starts[0][1], starts[1][1]) = (out, angle(out));
        }
        if let Some(depth) = self.on.depth.filter(|d| *d < round) {
            let turn = (along / self.on.bar).clamp(-1.0, 1.0).det_asin();
            let touch = self.touch(turn, out);
            // (how far from the round's axis the face lies, in its radii)
            let face = if out { touch.det_sin() } else { 1.0 };
            starts[0][2] = self.rim(turn, out) - depth / touch.det_sin();
            starts[1][2] = touch - (face - depth / round).det_acos();
        }
        starts
    }

    /// Which of [`Ends::starts`] bounds the solid.
    fn bounds(&self, along: f64) -> [usize; 2] {
        let turn = (along / self.on.bar).clamp(-1.0, 1.0).det_asin();
        self.starts(along, self.out(turn)).map(greatest)
    }

    /// The curve `f` in as many pieces, from `pieces` on, as keep it on the round.
    fn fitted(&self, f: &dyn Fn(f64) -> P3, from: f64, to: f64, mut pieces: usize) -> Vec<P3> {
        loop {
            let curve = chain(f, from, to, pieces);
            if self.off(&curve) <= OFF || 2 * pieces > MOST_PIECES {
                return curve;
            }
            pieces *= 2;
        }
    }

    /// How far a curve leaves the round between its pieces' ends.
    fn off(&self, curve: &[P3]) -> f64 {
        let mut worst = 0.0_f64;
        for piece in curve.windows(4).step_by(3) {
            for t in [0.25, 0.5, 0.75] {
                let u: f64 = 1.0 - t;
                let weights = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                let p = piece
                    .iter()
                    .zip(weights)
                    .fold([0.0; 3], |sum, (q, w)| add(sum, scaled(*q, w)));
                let high = p[2] + self.on.round + self.on.gap;
                worst = worst.max(((p[0] * p[0] + high * high).sqrt() - self.on.round).abs());
            }
        }
        worst
    }

    /// The shares of the face's width it is laid in strips between, and the places among them where the ends'
    /// flat parts meet.
    fn shares(&self) -> (Vec<f64>, Vec<usize>) {
        let out = self.out(self.turn);
        let past = |share: f64, over: f64| self.over(self.face(self.turn, share, out)) > over;
        let mut stops = vec![0.0];
        if !self.square {
            let first = halved(&|v| past(v, 0.0), 0.0, 1.0);
            stops.push(first);
            if self.past.is_some() {
                stops.push(halved(&|v| past(v, self.most), first, 1.0));
            }
        }
        stops.push(1.0);
        let (mut shares, mut marks) = (vec![0.0], vec![0]);
        for (a, b) in stops.iter().zip(stops.iter().skip(1)) {
            let strips = if self.on.height == 0.0 {
                1
            } else {
                (STRIPS * (b - a)).ceil().max(1.0) as usize
            };
            shares.extend((1..=strips).map(|k| a + (b - a) * k as f64 / strips as f64));
            marks.push(shares.len() - 1);
        }
        (shares, marks)
    }

    /// Where along the round what bounds the root changes, from end to end.
    fn stops(&self) -> Vec<f64> {
        let (at, least) = (
            |k: usize| self.far * k as f64 / LOOKS as f64,
            1e-3 * self.far,
        );
        let mut half: Vec<f64> = Vec::new();
        for k in 0..LOOKS {
            let was = self.bounds(at(k));
            if was != self.bounds(at(k + 1)) {
                let stop = halved(&|y| self.bounds(y) != was, at(k), at(k + 1));
                if stop > half.last().copied().unwrap_or(0.0) + least && stop < self.far - least {
                    half.push(stop);
                }
            }
        }
        // (a depth goes by the face, which turns where the rim passes the round's end)
        if let Some(turn) = self.hang {
            let along = self.on.bar * turn.det_sin();
            let apart = half.iter().all(|y| (*y - along).abs() > least);
            if apart && along < self.far - least && self.bounds(along).contains(&2) {
                half.push(along);
                half.sort_by(f64::total_cmp);
            }
        }
        let back = half.iter().rev().map(|y| -y);
        let ends = |y: f64| std::iter::once(y);
        ends(-self.far)
            .chain(back)
            .chain(half.iter().copied())
            .chain(ends(self.far))
            .collect()
    }

    /// The root between two of its stops: its edge on the bar's end, and the one on the round.
    fn root(&self, from: f64, to: f64) -> [Vec<P3>; 2] {
        let middle = if from * to >= 0.0 {
            0.5 * (from + to)
        } else {
            0.0
        };
        let [on_bar, on_round] = self.bounds(middle);
        let hangs = self.out((middle / self.on.bar).det_asin());
        // (along a bore's edge by the angle about its own axis: it turns in sharply at its sides)
        let radius = match self.on.bore {
            Some(bore) if on_bar == 1 || on_round == 1 => bore,
            _ => self.on.bar,
        };
        let above = |t: f64| {
            let along = radius * t.det_sin();
            let [out, _] = self.starts(along, hangs);
            [pick(out, on_bar), along, 0.0]
        };
        let below = |t: f64| {
            let along = radius * t.det_sin();
            let [_, angles] = self.starts(along, hangs);
            let p = self.on_round(pick(angles, on_round));
            [p[0], along, p[1]]
        };
        let [a, b] = [from, to].map(|y| (y / radius).clamp(-1.0, 1.0).det_asin());
        let share = (to - from) / (2.0 * self.far);
        let pieces = (PIECES as f64 * share).ceil().max(4.0) as usize;
        let round = self.fitted(&below, a, b, pieces);
        [chain(&above, a, b, pieces_of(&round)), round]
    }

    /// The stretches the face is laid in, from angle to angle about the bar's axis, and whether the rim stands out
    /// past the round's end there: the face turns where it begins to.
    fn spans(&self) -> Vec<(f64, f64, bool)> {
        let turn = self.turn;
        match self.hang {
            None => vec![(-turn, turn, false)],
            Some(hang) if hang < turn => {
                vec![
                    (-turn, -hang, false),
                    (-hang, hang, true),
                    (hang, turn, false),
                ]
            }
            Some(_) => vec![(-turn, turn, true)],
        }
    }

    fn patches(&self) -> Option<Vec<Patch>> {
        let (shares, marks) = self.shares();
        let last = shares.len() - 1;
        let shift = |k: usize| {
            if k == last {
                self.most
            } else if self.square || marks.get(1) == Some(&k) {
                0.0
            } else {
                let out = self.out(self.turn);
                let own = shares
                    .get(k)
                    .map_or(0.0, |v| self.over(self.face(self.turn, *v, out)));
                own.max(0.0).min(self.most)
            }
        };
        let rail = |k: usize, v: f64, out: bool| {
            let shift = shift(k);
            move |t: f64| self.lift(self.on.bar * t.det_sin(), self.face(t, v, out), shift)
        };
        // in each stretch the curves along the face, from the bar's rim to the round
        let mut laid: Vec<Vec<Vec<P3>>> = Vec::new();
        for (from, to, out) in self.spans() {
            let share = (to - from) / (2.0 * self.turn);
            let pieces = (PIECES as f64 * share).ceil().max(4.0) as usize;
            let toe = self.fitted(&rail(last, 1.0, out), from, to, pieces);
            let pieces = pieces_of(&toe);
            let mut rails: Vec<Vec<P3>> = shares
                .iter()
                .enumerate()
                .take(last)
                .map(|(k, v)| chain(&rail(k, *v, out), from, to, pieces))
                .collect();
            rails.push(toe);
            if let Some(before) = laid.last() {
                for (now, before) in rails.iter_mut().zip(before) {
                    // (one point where two of them meet)
                    *now.first_mut()? = *before.last()?;
                }
            }
            laid.push(rails);
        }

        // the face, its strips looking out from the round's axis
        let (sin, cos) = self.touch(0.0, self.out(0.0)).det_sin_cos();
        let mut patches = Vec::new();
        for rails in &laid {
            for (a, b) in rails.iter().zip(rails.iter().skip(1)) {
                patches.push(ruled(a, b, [sin, 0.0, cos])?);
            }
        }
        // the root, looking in
        let stops = self.stops();
        let mut roots: Vec<[Vec<P3>; 2]> = Vec::new();
        for (from, to) in stops.iter().zip(stops.iter().skip(1)) {
            let mut root = self.root(*from, *to);
            if let Some(before) = roots.last() {
                for (now, before) in root.iter_mut().zip(before) {
                    // (one point where two of them meet)
                    *now.first_mut()? = *before.last()?;
                }
            }
            patches.push(ruled(&root[0], &root[1], [-1.0, 0.0, 0.0])?);
            roots.push(root);
        }
        // on the bar's end
        let [first, end] = [roots.first()?, roots.last()?];
        let rims = laid.iter().map(|rails| rails.first().cloned());
        let mut edges = rims.collect::<Option<Vec<Vec<P3>>>>()?;
        let [from, to] = [*edges.first()?.first()?, *edges.last()?.last()?];
        edges.push(vec![to, *end[0].last()?]);
        edges.extend(roots.iter().rev().map(|r| back(&r[0])));
        edges.push(vec![*first[0].first()?, from]);
        patches.push(patch(Skin::Flat, edges, [0.0; 3], [0.0, 0.0, 1.0])?);
        // the two ends
        let mut arcs = Vec::new();
        for (way, root) in [(-1.0, first), (1.0, end)] {
            let at = |curve: &Vec<P3>| {
                let point = if way < 0.0 {
                    curve.first()
                } else {
                    curve.last()
                };
                point.copied()
            };
            let rails = if way < 0.0 {
                laid.first()?
            } else {
                laid.last()?
            };
            let across: Vec<P3> = rails.iter().map(at).collect::<Option<_>>()?;
            let parts = self.end(way, at(&root[1])?, *across.last()?)?;
            for (k, arc) in parts.iter().enumerate() {
                let (from, to) = (*marks.get(k)?, *marks.get(k + 1)?);
                let line = across.get(from..=to)?;
                let mut edges: Vec<Vec<P3>> = line.windows(2).map(<[P3]>::to_vec).collect();
                if k + 1 < parts.len() {
                    edges.push(vec![*line.last()?, *arc.last()?]);
                }
                edges.push(back(arc));
                if k == 0 {
                    let above = at(&root[0])?;
                    edges.extend([vec![*arc.first()?, above], vec![above, *line.first()?]]);
                } else {
                    edges.push(vec![*arc.first()?, *line.first()?]);
                }
                patches.push(patch(Skin::Flat, edges, [0.0; 3], [0.0, way, 0.0])?);
            }
            arcs.push(parts);
        }
        // on the round, looking into it
        let [before, after] = [arcs.first()?, arcs.last()?];
        let toes = laid.iter().map(|rails| rails.last().cloned());
        let mut edges = toes.collect::<Option<Vec<Vec<P3>>>>()?;
        edges.extend(after.iter().rev().map(|arc| back(arc)));
        edges.extend(roots.iter().rev().map(|r| back(&r[1])));
        edges.extend(before.iter().cloned());
        patches.push(self.on_the_round(edges)?);
        Some(patches)
    }

    /// The edges of the end on the side `way` (±1) along the round, from the root's point `root` to the toe's.
    fn end(&self, way: f64, root: P3, toe: P3) -> Option<Vec<Vec<P3>>> {
        let from = root[0].det_atan2(root[2] + self.on.round + self.on.gap);
        let mut stops = vec![from];
        if !self.square {
            stops.push(self.lean);
            stops.extend(self.past);
        }
        stops.push(self.toe(self.turn, self.out(self.turn)));
        let mut arcs: Vec<Vec<P3>> = Vec::new();
        for (k, (a, b)) in stops.iter().zip(stops.iter().skip(1)).enumerate() {
            let at = |angle: f64| {
                let p = self.on_round(angle);
                let over = match k {
                    0 => 0.0,
                    1 => self.over(p),
                    _ => self.most,
                };
                [p[0], way * (self.far + over), p[1]]
            };
            let mut arc = self.fitted(&at, *a, *b, END_PIECES);
            *arc.first_mut()? = match arcs.last() {
                Some(before) => *before.last()?,
                None => root,
            };
            arcs.push(arc);
        }
        *arcs.last_mut()?.last_mut()? = toe;
        Some(arcs)
    }

    /// The patch on the round within `edges`.
    fn on_the_round(&self, edges: Vec<Vec<P3>>) -> Option<Patch> {
        // (its surface begins a little before the root, and ends as far past a quarter turn)
        const MARGIN: f64 = 0.05;
        let round = self.on.round;
        let at = |angle: f64| {
            let p = self.on_round(angle);
            [p[0], 0.0, p[1]]
        };
        let from = at(-MARGIN);
        let skin = Skin::Round {
            from,
            to: add(from, [0.0, round.max(10.0), 0.0]),
            centre: [0.0, 0.0, -round - self.on.gap],
            axis: [0.0, 1.0, 0.0],
            turn: FRAC_PI_2 + 2.0 * MARGIN,
        };
        let out = self.out(0.0);
        let [_, angles] = self.starts(0.0, out);
        let middle = 0.5 * (pick(angles, greatest(angles)) + self.toe(0.0, out));
        let (sin, cos) = middle.det_sin_cos();
        patch(skin, edges, at(middle), [-sin, 0.0, -cos])
    }
}

/// The place of the greatest.
fn greatest(of: [f64; 3]) -> usize {
    let first = usize::from(of[1] > of[0]);
    if of[2] > pick(of, first) { 2 } else { first }
}

/// The one at the place `k`, 0 to 2.
fn pick([a, b, c]: [f64; 3], k: usize) -> f64 {
    match k {
        0 => a,
        1 => b,
        _ => c,
    }
}

/// Where between `from`, where it does not hold, and `to`, where it does, `holds` begins to.
fn halved(holds: &dyn Fn(f64) -> bool, mut from: f64, mut to: f64) -> f64 {
    for _ in 0..60 {
        let middle = 0.5 * (from + to);
        if holds(middle) {
            to = middle;
        } else {
            from = middle;
        }
    }
    0.5 * (from + to)
}

/// The curve `f` in `pieces` cubic pieces that keep its points and its rates there.
fn chain(f: &dyn Fn(f64) -> P3, from: f64, to: f64, pieces: usize) -> Vec<P3> {
    let step = (to - from) / pieces as f64;
    let nudge = 1e-4 * (to - from);
    let at = |k: usize| {
        if k == pieces {
            to
        } else {
            from + step * k as f64
        }
    };
    let arm = |t: f64| scaled(sub(f(t + nudge), f(t - nudge)), step / (6.0 * nudge));
    let mut points = vec![f(from)];
    for k in 0..pieces {
        let (a, b) = (at(k), at(k + 1));
        let end = f(b);
        points.extend([add(f(a), arm(a)), sub(end, arm(b)), end]);
    }
    points
}

fn pieces_of(curve: &[P3]) -> usize {
    curve.len().saturating_sub(1) / 3
}

/// The curve run the other way.
fn back(curve: &[P3]) -> Vec<P3> {
    curve.iter().rev().copied().collect()
}

/// The strip of straight lines from the curve `a` to `b`, looking `out` at its middle.
fn ruled(a: &[P3], b: &[P3], out: P3) -> Option<Patch> {
    let edges = vec![
        a.to_vec(),
        vec![*a.last()?, *b.last()?],
        back(b),
        vec![*b.first()?, *a.first()?],
    ];
    let middle = 3 * (pieces_of(a) / 2);
    let at = scaled(add(*a.get(middle)?, *b.get(middle)?), 0.5);
    patch(Skin::Ruled([a.to_vec(), b.to_vec()]), edges, at, out)
}

/// The patch within `edges`, turned to run counter-clockwise about `out`. `None` where they span no area.
fn patch(skin: Skin, edges: Vec<Vec<P3>>, at: P3, out: P3) -> Option<Patch> {
    let count = edges.iter().map(Vec::len).sum::<usize>().max(1);
    let sum = edges.iter().flatten().fold([0.0; 3], |sum, p| add(sum, *p));
    let mean = scaled(sum, 1.0 / count as f64);
    let area = edges
        .iter()
        .flat_map(|e| e.windows(2))
        .fold([0.0; 3], |area, w| match w {
            [a, b] => add(area, cross(sub(*a, mean), sub(*b, mean))),
            _ => area,
        });
    let turned = dot(area, out);
    if turned.is_nan() || turned == 0.0 {
        return None;
    }
    let edges = if turned > 0.0 {
        edges
    } else {
        edges.iter().rev().map(|e| back(e)).collect()
    };
    Some(Patch {
        skin,
        edges,
        at,
        out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 60 mm tube, 5 mm thick, on a 60 mm box with 8 mm corners, ending where the gap is 1.9 mm.
    const TUBE: FootChannel = FootChannel {
        round: 8.0,
        bar: 30.0,
        bore: Some(25.0),
        offset: 22.0,
        gap: 0.0,
        limit: 1.9,
        depth: None,
        height: 0.0,
        beside: 4.243,
    };
    /// A 20 mm bar against a 20 mm post.
    const BAR: FootChannel = FootChannel {
        round: 10.0,
        bar: 10.0,
        bore: None,
        offset: 0.0,
        ..TUBE
    };
    const HERE: Place = Place {
        at: [0.0; 3],
        axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
    };

    /// Points along an edge: a line's ends, a chain's at sixteenths of its pieces.
    fn points(edge: &[P3]) -> Vec<P3> {
        if edge.len() == 2 {
            return edge.to_vec();
        }
        let mut out = vec![edge[0]];
        for p in edge.windows(4).step_by(3) {
            for k in 1..=16 {
                let t = f64::from(k) / 16.0;
                let u = 1.0 - t;
                let weights = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                out.push((0..4).fold([0.0; 3], |sum, i| add(sum, scaled(p[i], weights[i]))));
            }
        }
        out
    }

    /// The volume the patches enclose, by the flux of a third of the place vector through each.
    fn volume(on: &FootChannel, patches: &[Patch]) -> f64 {
        let six = |a: P3, b: P3, c: P3| dot(a, cross(b, c)) / 6.0;
        let mut sum = 0.0;
        for patch in patches {
            let round: Vec<P3> = patch.edges.iter().flat_map(|e| points(e)).collect();
            match &patch.skin {
                Skin::Flat => {
                    for w in round.windows(2) {
                        sum += six(round[0], w[0], w[1]);
                    }
                }
                Skin::Ruled([a, b]) => {
                    let way = if patch.edges.contains(a) { 1.0 } else { -1.0 };
                    let (a, b) = (points(a), points(b));
                    for k in 1..a.len() {
                        let at = |i: usize, n: i32| {
                            let t = f64::from(n) / 8.0;
                            add(scaled(a[i], 1.0 - t), scaled(b[i], t))
                        };
                        for n in 0..8 {
                            let (p, q) = (at(k - 1, n), at(k, n));
                            let (r, s) = (at(k, n + 1), at(k - 1, n + 1));
                            sum += way * (six(p, q, r) + six(p, r, s));
                        }
                    }
                }
                // (about the round's own axis, `deep` under the bar's end: the flux to one angle is radius angle - deep sin
                // angle, the rest by the edges)
                Skin::Round { .. } => {
                    let deep = on.round + on.gap;
                    let turned = |p: &P3| (p[0].det_atan2(p[2] + deep), p[1]);
                    for w in round.windows(2) {
                        let ((a, y), (b, z)) = (turned(&w[0]), turned(&w[1]));
                        let angle = 0.5 * (a + b);
                        sum +=
                            on.round * (on.round * angle - deep * angle.det_sin()) * (z - y) / 3.0;
                    }
                }
            }
        }
        sum
    }

    /// Each edge is shared by two patches that run it opposite ways, and each patch's edges join up.
    fn closes(patches: &[Patch]) {
        let key = |p: P3| p.map(|v| (v * 1e6).round() as i64);
        let mut runs = std::collections::BTreeMap::new();
        for patch in patches {
            let n = patch.edges.len();
            for (k, edge) in patch.edges.iter().enumerate() {
                let (from, to) = (key(edge[0]), key(edge[edge.len() - 1]));
                assert_eq!(to, key(patch.edges[(k + 1) % n][0]), "a loop is open");
                assert_ne!(from, to, "an edge of no length");
                // (two edges with the same ends differ in their middle)
                let middle = key(scaled(
                    add(edge[edge.len() / 2], edge[(edge.len() - 1) / 2]),
                    0.5,
                ));
                *runs
                    .entry((from.min(to), from.max(to), middle))
                    .or_insert(0) += if from < to { 1 } else { 10 };
            }
        }
        assert!(runs.values().all(|n| *n == 11), "{runs:?}");
    }

    /// The faces close, those on the round lie on it, and the solid is as large as its sections add up to
    /// (worked out a second way: how far along the round the solid reaches at each point of the section, summed
    /// over the section). With ends square to the round, a section at `y` is the two touching lines'
    /// quadrilateral less the round's sector and less what lies inside the root.
    #[test]
    fn the_channel_closes_and_is_as_large_as_its_sections() {
        let bored = FootChannel {
            bore: Some(27.0),
            limit: 0.8,
            ..TUBE
        };
        for (what, on, want) in [
            ("tube 5 thick", TUBE, 264.915),
            ("tube 3 thick", bored, 252.431),
            ("bar", BAR, 292.364),
            (
                "tube, 3 deep",
                FootChannel {
                    depth: Some(3.0),
                    ..TUBE
                },
                222.924,
            ),
            (
                "bar, 1 deep",
                FootChannel {
                    depth: Some(1.0),
                    ..BAR
                },
                95.450,
            ),
        ] {
            let patches = on.patches(&HERE).unwrap();
            closes(&patches);
            let got = volume(&on, &patches);
            assert!(
                (got - want).abs() < 5e-4 * want,
                "{what}: {got}, not {want}"
            );
            for edge in patches.last().unwrap().edges.iter().flat_map(|e| points(e)) {
                let high = edge[2] + on.round;
                let off = (edge[0] * edge[0] + high * high).sqrt() - on.round;
                assert!(off.abs() < 3e-6, "{what}: {off} off the round");
            }
        }
    }

    /// A 24 mm bar on a 20 mm post, flush with the post where it is widest; a 16 mm bar 1 off the middle of the post, its near
    /// side and its far one; and the tube leaning 30 degrees along its box, 1 / cos 30 as long. Each closes, on the round.
    #[test]
    fn a_wide_bar_one_off_the_middle_and_a_leaning_tube_are_filled() {
        let bored = FootChannel {
            bore: Some(27.0),
            limit: 0.8,
            ..TUBE
        };
        let off = |offset: f64| FootChannel {
            bar: 8.0,
            offset,
            ..BAR
        };
        let longer = 1.0 / 30.0_f64.to_radians().det_cos();
        for (what, on, longer, want) in [
            ("24 on 20", FootChannel { bar: 12.0, ..BAR }, 1.0, 438.06),
            ("1 off, near", off(1.0), 1.0, 69.15),
            ("1 off, far", off(-1.0), 1.0, 188.06),
            ("leaning", bored, longer, 252.431 * longer),
        ] {
            let [x, y, z] = HERE.axes;
            let place = Place {
                axes: [x, scaled(y, longer), z],
                ..HERE
            };
            let patches = on.patches(&place).unwrap();
            closes(&patches);
            let got = volume(&on, &patches);
            assert!(
                (got - want).abs() < 5e-4 * want,
                "{what}: {got}, not {want}"
            );
            for patch in &patches {
                assert!((dot(patch.out, patch.out) - 1.0).abs() < 1e-9, "{what}");
            }
        }
        // (so far off that the gap is past the limit before the bar's middle)
        assert!(off(-6.0).reach().is_none());
    }

    /// Bars 0.8 off a 20 mm post and tubes off the box: each ends where the round has fallen away by the limit less that gap (the
    /// 20 mm bar at sqrt(100 - 1.1 x 18.9) = 8.9 along), and is filled in to the line where the two are nearest, or to the bore.
    /// Between square ends their sections (the polygon out from the root to the rim, on to where the line from it touches the
    /// round, and back round that) come to 396.1, 565.5, 285.2 and 451.5; out to the leaning ones, worked out a second way, to these.
    #[test]
    fn a_bar_off_the_round_is_filled_across_the_gap() {
        let bored = FootChannel {
            bore: Some(27.0),
            limit: 0.8,
            ..TUBE
        };
        for (what, on, want) in [
            ("20 on 20", FootChannel { gap: 0.8, ..BAR }, 456.598),
            (
                "24 on 20",
                FootChannel {
                    gap: 0.8,
                    bar: 12.0,
                    ..BAR
                },
                645.881,
            ),
            ("tube 3 thick", FootChannel { gap: 0.3, ..bored }, 296.058),
            ("tube 5 thick", FootChannel { gap: 1.0, ..TUBE }, 464.683),
            (
                "2 deep",
                FootChannel {
                    gap: 0.8,
                    depth: Some(2.0),
                    ..BAR
                },
                195.359,
            ),
            ("a hair off", FootChannel { gap: 0.01, ..BAR }, 294.196),
        ] {
            let patches = on.patches(&HERE).unwrap();
            closes(&patches);
            let got = volume(&on, &patches);
            assert!(
                (got - want).abs() < 5e-4 * want,
                "{what}: {got}, not {want}"
            );
            for edge in patches.last().unwrap().edges.iter().flat_map(|e| points(e)) {
                let high = edge[2] + on.round + on.gap;
                let off = (edge[0] * edge[0] + high * high).sqrt() - on.round;
                assert!(off.abs() < 3e-6, "{what}: {off} off the round");
            }
        }
        let half = FootChannel { gap: 0.8, ..BAR }.half().unwrap();
        assert!((half - 8.9).abs() < 1e-9, "{half}");
        // (as far off as the limit all along)
        assert!(FootChannel { gap: 1.9, ..BAR }.reach().is_none());
    }

    /// The tube's ends: the gap is 1.9 where the box's corner has fallen away so far, sqrt(1.9 (16 - 1.9)) =
    /// 5.176 out from the flat, 27.176 from the tube's axis, so sqrt(900 - 27.176²) = 12.707 along. The bar's:
    /// sqrt(1.9 x 18.1) = 5.864 and sqrt(100 - 5.864²) = 8.100. The bore's edge crosses the flat's end at
    /// sqrt(625 - 22.566²) = 10.761, where the gap is 0.02.
    #[test]
    fn the_channel_ends_where_the_gap_is_the_limit() {
        let near = |got: f64, want: f64| assert!((got - want).abs() < 1e-3, "{got}, not {want}");
        near(TUBE.half().unwrap(), 12.707);
        near(BAR.half().unwrap(), 8.100);
        let stops = Ends::new(&TUBE).unwrap().stops();
        assert_eq!(stops.len(), 4);
        near(stops[2], 10.761);
        // no further out than the bead beside reaches along the round
        assert!(BAR.reach().unwrap() - 8.1 < BAR.beside);
        // a gap that stays inside the limit (a 54 mm tube), a tube so wide that its bore is open past the box's side
        // (31 - 22 = 9 out, over a corner of 8), a limit past the round
        for on in [
            FootChannel { bar: 27.0, ..TUBE },
            FootChannel {
                bar: 36.0,
                bore: Some(31.0),
                ..TUBE
            },
            FootChannel { limit: 8.0, ..TUBE },
        ] {
            assert!(
                on.reach().is_none() && on.patches(&HERE).is_none(),
                "{on:?}"
            );
        }
    }

    /// A 60.3 mm tube, 3 thick, on a 60 mm box: its rim stands 0.15 out past the box's side over
    /// sqrt(30.15² - 30²) = 3.004 either way, and the gap is 0.8 at sqrt(30.15² - 25.487²) = 16.107. A section
    /// at `y`, the rim `x` out, is up to `x` = 8 the two touching lines' less the round's sector,
    /// 8 x - 64 atan(x / 8), and past it the corner's square less its quarter round and the sliver out to the rim,
    /// 64 - 16 pi + 4 (x - 8); each less what lies inside the root. Summed that is 256.34 between square ends, and
    /// 265.03 out to the leaning ones, worked out a second way as above. A 48.3 tube on a 50 mm box stays inside
    /// the box's sides all along: its face runs on out to where it touches the round, 2 atan(`x` / 8) round.
    #[test]
    fn a_tube_wider_than_its_box_is_filled_out_to_its_rim() {
        let wide = FootChannel {
            bar: 30.15,
            bore: Some(27.15),
            limit: 0.8,
            ..TUBE
        };
        let narrow = FootChannel {
            bar: 24.15,
            bore: Some(21.15),
            offset: 17.0,
            ..wide
        };
        let deep = FootChannel {
            depth: Some(2.0),
            ..wide
        };
        let aws = FootChannel { limit: 5.0, ..wide };
        // a corner of 4 falls away less than those 5 mm: only the stretch out past the side is left
        let small = FootChannel {
            round: 4.0,
            offset: 26.0,
            ..aws
        };
        for (what, on, half, want) in [
            ("60.3 on 60", wide, 16.107, 265.033),
            ("2 deep", deep, 16.107, 208.592),
            ("5 mm bridged", aws, 6.611, 142.826),
            ("a corner of 4", small, 3.004, 21.457),
            ("48.3 on 50", narrow, 12.787, 169.146),
        ] {
            let patches = on.patches(&HERE).unwrap();
            closes(&patches);
            let got = volume(&on, &patches);
            assert!(
                (got - want).abs() < 5e-4 * want,
                "{what}: {got}, not {want}"
            );
            assert!((on.half().unwrap() - half).abs() < 1e-3, "{what}");
            // out to the rim, and down to the end of the corner
            let edges = patches.iter().flat_map(|p| &p.edges);
            let all: Vec<P3> = edges.flat_map(|e| points(e)).collect();
            let far = all.iter().map(|p| p[0]).fold(0.0, f64::max);
            let rim = on.bar - on.offset;
            let toe = 2.0 * (rim / on.round).det_atan() - short(on.round);
            let out = if rim < on.round {
                on.round * toe.det_sin()
            } else {
                rim
            };
            assert!((far - out).abs() < 1e-6, "{what}: {far}");
            assert!(all.iter().all(|p| p[2] > -on.round), "{what}");
        }
        assert!(!bore_open(8.0, 27.15, 22.0) && bore_open(8.0, 34.85, 22.0));
        let bowed = FootChannel {
            height: 1.0,
            ..wide
        };
        closes(&bowed.patches(&HERE).unwrap());
    }

    /// Solid bars on a 60 mm box: past the box's side the face stays flush with it, 8 out. For the 64 that is over
    /// sqrt(32² - 30²) = 11.136 either way, the corner's square less its quarter round, 64 - 16 pi = 13.735 mm2;
    /// on to the 1.9 gap at sqrt(32² - 27.176²) = 16.896 its rim lies over the corner, 8 x - 64 atan(x / 8). That is
    /// 305.8 and 105.9 mm3, and 8.9 out to the leaning ends: 420.6. The 100: 40 and 41.970 either way. The 400 runs so
    /// nearly straight across at its ends that they stand square: 5431.7 and 7.2, less 1.5 at the root. From 60 to a
    /// hair wider nothing jumps.
    #[test]
    fn a_solid_bar_wider_than_its_box_is_filled_flush_with_its_side() {
        let bar = |wide: f64| FootChannel {
            bar: 0.5 * wide,
            bore: None,
            ..TUBE
        };
        let aws = FootChannel {
            limit: 5.0,
            ..bar(64.0)
        };
        let deep = FootChannel {
            depth: Some(3.0),
            ..bar(64.0)
        };
        for (what, on, half, want) in [
            ("60", bar(60.0), 12.707, 271.179),
            ("60.02", bar(60.02), 12.731, 272.299),
            ("64", bar(64.0), 16.896, 420.605),
            ("100", bar(100.0), 41.970, 1156.713),
            ("400", bar(400.0), 198.145, 5437.4),
            ("64, 5 mm bridged", aws, 12.597, 343.497),
            ("64, 3 deep", deep, 16.896, 334.930),
        ] {
            let patches = on.patches(&HERE).unwrap();
            closes(&patches);
            let got = volume(&on, &patches);
            assert!(
                (got - want).abs() < 5e-4 * want,
                "{what}: {got}, not {want}"
            );
            assert!((on.half().unwrap() - half).abs() < 1e-3, "{what}");
            // out to the box's side and no further, and a depth is measured in from there
            let edges = patches.iter().flat_map(|p| &p.edges);
            let all: Vec<P3> = edges.flat_map(|e| points(e)).collect();
            let far = all.iter().map(|p| p[0]).fold(0.0, f64::max);
            assert!((far - 8.0).abs() < 1e-6, "{what}: {far}");
            if on.depth.is_some() {
                let middle = all.iter().filter(|p| p[1].abs() < 11.0 && p[2] == 0.0);
                let near = middle.map(|p| p[0]).fold(8.0, f64::min);
                assert!((near - 5.0).abs() < 1e-6, "{what}: {near}");
            }
        }
        let bowed = FootChannel {
            height: 1.0,
            ..bar(100.0)
        };
        closes(&bowed.patches(&HERE).unwrap());
    }

    /// Tubes 3 thick on the 60 mm box, from a hair narrower than it to where the bore comes out past the corner's 8:
    /// 65.8 / 2 - 3 - 22 = 7.9 builds and 66.2 / 2 - 3 - 22 = 8.1 does not. Around 60 nothing jumps, and off the
    /// middle each side goes by its own overhang, 0.3 and 0. In the middle the root stands open where the bore ends,
    /// 8 - sqrt(64 - out²), and the solid is held on the round from there: 8 (89.09° - asin(out / 8)). It is as deep
    /// as the wall is thick, a little less where the face leans.
    #[test]
    fn a_tube_builds_until_its_bore_is_open_past_the_corner() {
        let tube = |wide: f64, offset: f64| FootChannel {
            bar: 0.5 * wide,
            bore: Some(0.5 * wide - 3.0),
            offset,
            limit: 0.8,
            ..TUBE
        };
        for (on, want, deep, [open, held]) in [
            (tube(59.99, 22.0), 252.013, 3.0, [1.751, 7.040]),
            (tube(60.0, 22.0), 252.431, 3.0, [1.755, 7.039]),
            (tube(60.01, 22.0), 252.850, 3.0, [1.759, 7.032]),
            (tube(60.3, 21.85), 277.064, 2.998, [2.008, 6.647]),
            (tube(60.3, 22.15), 253.033, 3.0, [1.755, 7.039]),
            (tube(65.8, 22.0), 466.815, 2.820, [6.739, 1.140]),
        ] {
            let patches = on.patches(&HERE).unwrap();
            closes(&patches);
            let got = volume(&on, &patches);
            assert!((got - want).abs() < 5e-4 * want, "{got}, not {want}");
            let [gap, length] = on.open_root().unwrap();
            for (got, want) in [(on.deep().unwrap(), deep), (gap, open), (length, held)] {
                assert!((got - want).abs() < 5e-3, "{on:?}: {got}, not {want}");
            }
        }
        assert!(tube(66.2, 22.0).patches(&HERE).is_none() && bore_open(8.0, 30.1, 22.0));
        // under a bar the root closes, and the channel is as deep as the round, or as asked
        assert!(BAR.open_root().is_none() && (BAR.deep().unwrap() - 10.0).abs() < 1e-9);
        let shallow = FootChannel {
            depth: Some(4.0),
            ..BAR
        };
        assert!((shallow.deep().unwrap() - 4.0).abs() < 1e-9);
    }

    /// Bowed 1 mm, and laid somewhere else, it still closes, and holds more.
    #[test]
    fn a_bowed_face_closes_at_any_place() {
        let away = Place {
            at: [100.0, -20.0, 7.0],
            axes: [[0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 0.0, 0.0]],
        };
        for on in [TUBE, BAR] {
            let bowed = FootChannel { height: 1.0, ..on };
            let (flat, high) = (on.patches(&HERE).unwrap(), bowed.patches(&HERE).unwrap());
            assert!(volume(&bowed, &high) > volume(&on, &flat) + 50.0);
            closes(&high);
            closes(&bowed.patches(&away).unwrap());
            assert!(bowed.highest().unwrap() > 1.0);
        }
    }
}
