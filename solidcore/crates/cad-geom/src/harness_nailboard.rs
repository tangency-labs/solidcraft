//! A wire harness laid flat at full size: every segment at its true length on one board, its
//! branches fanned out so they stand clear of each other ([`lay_flat`]).
//!
//! Callers give a graph of nodes and segments by index, with lengths and diameters; names,
//! symbols and the drawing itself are theirs.

use std::collections::{BTreeSet, VecDeque};
use std::f64::consts::{FRAC_PI_2, PI};

use cad_values::{Vec2, Vec3};

use crate::Aabb2;
use crate::det;
use crate::harness_bundle::HarnessError;
use crate::harness_drc::segment_segment_nearest;
use crate::vec_geom::{Vec2Geom as _, Vec3Geom as _};

/// The most segments one board is laid out with.
pub const MAX_BOARD_SEGMENTS: usize = 2000;

/// The gap between parts of a harness that do not hang together, one under the other.
const COMPONENT_GAP: f64 = 55.0;

/// How much shorter a corner of `turn` radians rounded to `radius` is than its two legs to the
/// corner: what they have to be longer for the wire to keep its length.
#[must_use]
pub fn bend_compensation(radius: f64, turn: f64) -> f64 {
    let turn = turn.abs().min(PI - 1e-4);
    if radius > 0.0 && radius.is_finite() && turn > 1e-6 {
        (2.0 * radius * det::tan(0.5 * turn) - radius * turn).max(0.0)
    } else {
        0.0
    }
}

/// A piece of a centreline on the board.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FlatPiece {
    /// A straight run.
    Line {
        /// Where it starts.
        a: Vec2,
        /// Where it ends.
        b: Vec2,
    },
    /// A bend.
    Arc {
        /// Its centre.
        center: Vec2,
        /// Its radius.
        radius: f64,
        /// The direction from the centre to its start, radians from +X counterclockwise.
        start_angle: f64,
        /// How far it turns, counterclockwise where positive.
        sweep_angle: f64,
    },
}

impl FlatPiece {
    /// Its length.
    pub fn length(&self) -> f64 {
        match self {
            FlatPiece::Line { a, b } => a.dist(*b),
            FlatPiece::Arc {
                radius,
                sweep_angle,
                ..
            } => (radius * sweep_angle).abs(),
        }
    }

    /// The point `s` along it and the unit direction of travel there. A line of no length runs
    /// along +X.
    pub fn at(&self, s: f64) -> (Vec2, Vec2) {
        match *self {
            FlatPiece::Line { a, b } => {
                let way = (b - a).normalized().unwrap_or(Vec2::X);
                (a + way * s, way)
            }
            FlatPiece::Arc {
                center,
                radius,
                start_angle,
                sweep_angle,
            } => {
                let turn = if sweep_angle < 0.0 { -1.0 } else { 1.0 };
                let out = Vec2::from_angle(start_angle + turn * s / radius.max(1e-9));
                (center + out * radius, out.perp() * turn)
            }
        }
    }

    /// Chords along it from its start to its end, no farther than `tolerance` from it.
    pub fn points(&self, tolerance: f64) -> Vec<Vec2> {
        let length = self.length();
        let parts = match self {
            FlatPiece::Line { .. } => 1.0,
            FlatPiece::Arc {
                radius,
                sweep_angle,
                ..
            } => {
                let step = 2.0 * det::acos((1.0 - tolerance.max(1e-4) / radius).clamp(0.0, 1.0));
                (sweep_angle.abs() / step.max(1e-3))
                    .ceil()
                    .clamp(1.0, 4096.0)
            }
        };
        (0..=parts as usize)
            .map(|i| self.at(length * i as f64 / parts).0)
            .collect()
    }

    /// The piece beside it, `by` to its left (its right where negative). An arc closes to its
    /// centre at most.
    #[must_use]
    pub fn beside(&self, by: f64) -> FlatPiece {
        match *self {
            FlatPiece::Line { a, b } => {
                let over = self.at(0.0).1.perp() * by;
                FlatPiece::Line {
                    a: a + over,
                    b: b + over,
                }
            }
            FlatPiece::Arc {
                center,
                radius,
                start_angle,
                sweep_angle,
            } => FlatPiece::Arc {
                center,
                radius: (radius - by * sweep_angle.signum()).max(0.0),
                start_angle,
                sweep_angle,
            },
        }
    }
}

/// The point `s` along pieces laid end to end and the unit direction there; past an end, that
/// end's. `None` where there are none.
#[must_use]
pub fn place_along(pieces: &[FlatPiece], s: f64) -> Option<(Vec2, Vec2)> {
    let mut left = s.max(0.0);
    for piece in pieces {
        let length = piece.length();
        if left <= length {
            return Some(piece.at(left));
        }
        left -= length;
    }
    pieces.last().map(|piece| piece.at(piece.length()))
}

/// A node of the harness to lay flat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoardNode {
    /// Where it is in the machine.
    pub position: Vec3,
    /// The radius of the room its symbol takes on the board.
    pub room: f64,
    /// Whether a connector sits there; the layout starts from one where it can.
    pub port: bool,
}

/// A segment of the harness to lay flat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoardSegment {
    /// The node it starts at.
    pub from: usize,
    /// The node it ends at.
    pub to: usize,
    /// Its true length.
    pub length: f64,
    /// The bundle's outer diameter.
    pub od: f64,
    /// Its direction of travel in the machine at each end; `None` for the straight way between
    /// its nodes. They decide which side of the trunk a branch goes.
    pub tangents: Option<[Vec3; 2]>,
}

/// How a board is laid out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoardOptions {
    /// The width past which the trunk is bent down the board, or `None` to run straight on.
    pub fold_width: Option<f64>,
    /// The room to leave beside each branch.
    pub margin: f64,
}

impl Default for BoardOptions {
    fn default() -> Self {
        BoardOptions {
            fold_width: None,
            margin: 28.0,
        }
    }
}

/// A node laid on the board.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LaidNode {
    /// Its place.
    pub place: Vec2,
    /// The unit direction the harness arrives in, for turning its symbol.
    pub direction: Vec2,
}

/// A segment laid on the board.
#[derive(Clone, Debug, PartialEq)]
pub struct LaidSegment {
    /// Its centreline from its start to its end, as long as the segment.
    pub pieces: Vec<FlatPiece>,
    /// Whether it closes a loop, which a flat board cannot show: it starts at its first node and
    /// its far end, free on the board, belongs on its second.
    pub cut: bool,
}

/// Two segments drawn over each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoardClash {
    /// The first.
    pub first: usize,
    /// The second.
    pub second: usize,
}

/// A harness laid flat.
#[derive(Clone, Debug, PartialEq)]
pub struct BoardLayout {
    /// Every node, or `None` for one no segment reaches.
    pub nodes: Vec<Option<LaidNode>>,
    /// Every segment.
    pub segments: Vec<LaidSegment>,
    /// The box holding all of it, symbols included.
    pub bounds: Aabb2,
    /// How many branches were turned to stand clear.
    pub turned: usize,
    /// The segments still over each other: no angle was clear for one of them.
    pub clashes: Vec<BoardClash>,
    /// How many segments were bent to stay within the fold width.
    pub folded: usize,
}

/// A chord of what is on the board, with the segment it is of and half its width.
struct Placed {
    a: Vec2,
    b: Vec2,
    half: f64,
    segment: usize,
}

/// One way over a segment: the node it leads to (a place past the nodes for a cut one's free
/// end), and whether it is its own way.
#[derive(Clone, Copy)]
struct Way {
    segment: usize,
    to: usize,
    forward: bool,
}

struct Board<'a> {
    nodes: &'a [BoardNode],
    segments: &'a [BoardSegment],
    options: BoardOptions,
    /// The ways out of each node.
    ways: Vec<Vec<Way>>,
    placed: Vec<Placed>,
    rooms: Vec<(Vec2, f64)>,
    laid: Vec<Option<LaidNode>>,
    pieces: Vec<Option<Vec<FlatPiece>>>,
    cut: Vec<bool>,
    turned: usize,
    folded: usize,
}

/// Lays a harness flat at full size.
///
/// Its heaviest run (length times diameter) is the trunk, laid along +X; each branch leaves it on
/// the side it leaves it in the machine, at 45° or, where that is not clear, the nearest angle
/// that is. Segments that close loops are cut at their far end. Parts that do not hang together
/// go one under the other, the one with the most segments first.
///
/// # Errors
///
/// No segments or too many, a segment between nodes there are not, or a length that is not
/// positive and finite.
pub fn lay_flat(
    nodes: &[BoardNode],
    segments: &[BoardSegment],
    options: BoardOptions,
) -> Result<BoardLayout, HarnessError> {
    let refuse = |reason: String| HarnessError::new("lay a harness flat", reason);
    if segments.is_empty() || segments.len() > MAX_BOARD_SEGMENTS {
        return Err(refuse(format!("{} segments", segments.len())));
    }
    let usable = |v: f64| v.is_finite() && (0.0..1e7).contains(&v);
    if !usable(options.margin) || options.fold_width.is_some_and(|w| !usable(w) || w <= 0.0) {
        return Err(refuse("the margin or the fold width is not usable".into()));
    }
    if nodes
        .iter()
        .any(|n| !n.position.is_finite() || !usable(n.room))
    {
        return Err(refuse("a node's place or room is not usable".into()));
    }
    for (i, s) in segments.iter().enumerate() {
        if !usable(s.length) || s.length <= 0.0 || !usable(s.od) {
            return Err(refuse(format!("segment {i} has no usable length or width")));
        }
        if s.from >= nodes.len() || s.to >= nodes.len() {
            return Err(refuse(format!("segment {i} ends at a node there is not")));
        }
    }
    let mut board = Board::new(nodes, segments, options);
    let mut top: Option<f64> = None;
    let mut bounds = Aabb2::EMPTY;
    for start in board.components() {
        let root = board.trunk_end(start);
        let trunk = board.trunk(root);
        let own = board.lay_part(root, &trunk);
        if let Some(top) = top {
            let shift = Vec2::new(0.0, top - COMPONENT_GAP - own.bounds.max.y);
            board.shift(&own, shift);
            bounds = bounds.union(&Aabb2 {
                min: own.bounds.min + shift,
                max: own.bounds.max + shift,
            });
        } else {
            bounds = bounds.union(&own.bounds);
        }
        top = Some(bounds.min.y);
    }
    let clashes = board.clashes();
    Ok(BoardLayout {
        nodes: board.laid.iter().take(nodes.len()).copied().collect(),
        segments: board
            .pieces
            .into_iter()
            .zip(board.cut)
            .map(|(pieces, cut)| LaidSegment {
                pieces: pieces.unwrap_or_default(),
                cut,
            })
            .collect(),
        bounds,
        turned: board.turned,
        clashes,
        folded: board.folded,
    })
}

/// What one part of the harness took on the board.
struct Part {
    nodes: Vec<usize>,
    segments: Vec<usize>,
    bounds: Aabb2,
}

impl Board<'_> {
    fn new<'a>(
        nodes: &'a [BoardNode],
        segments: &'a [BoardSegment],
        options: BoardOptions,
    ) -> Board<'a> {
        let places = nodes.len() + segments.len();
        Board {
            nodes,
            segments,
            options,
            ways: vec![Vec::new(); places],
            placed: Vec::new(),
            rooms: Vec::new(),
            laid: vec![None; places],
            pieces: vec![None; segments.len()],
            cut: vec![false; segments.len()],
            turned: 0,
            folded: 0,
        }
    }

    /// A node of every part that hangs together, the parts with most segments first, and the ways
    /// of a tree over each: a segment that would close a loop leads to a free end of its own.
    fn components(&mut self) -> Vec<usize> {
        let mut around: Vec<Vec<(usize, usize)>> = vec![Vec::new(); self.nodes.len()];
        for (i, s) in self.segments.iter().enumerate() {
            for (at, to) in [(s.from, s.to), (s.to, s.from)] {
                if let Some(list) = around.get_mut(at) {
                    list.push((i, to));
                }
            }
        }
        // A connector at an end of the harness, then any end, then any node.
        let mut order: Vec<usize> = (0..self.nodes.len()).collect();
        order.sort_by_key(|n| {
            let end = around.get(*n).is_some_and(|a| a.len() == 1);
            let port = self.nodes.get(*n).is_some_and(|n| n.port);
            (!end, !port, *n)
        });
        let mut seen = vec![false; self.nodes.len()];
        let mut used = vec![false; self.segments.len()];
        let mut parts: Vec<(usize, usize)> = Vec::new();
        for start in order {
            if seen.get(start).is_none_or(|s| *s) {
                continue;
            }
            let mut count = 0;
            let mut queue = VecDeque::from([start]);
            if let Some(s) = seen.get_mut(start) {
                *s = true;
            }
            while let Some(at) = queue.pop_front() {
                for (segment, to) in around.get(at).cloned().unwrap_or_default() {
                    if used.get(segment).is_none_or(|u| *u) {
                        continue;
                    }
                    if let Some(u) = used.get_mut(segment) {
                        *u = true;
                    }
                    count += 1;
                    match seen.get_mut(to) {
                        Some(new) if !*new => {
                            *new = true;
                            queue.push_back(to);
                            self.join(segment, None);
                        }
                        _ => self.join(segment, Some(self.nodes.len() + segment)),
                    }
                }
            }
            if count > 0 {
                parts.push((count, start));
            }
        }
        parts.sort_by_key(|(count, start)| (std::cmp::Reverse(*count), *start));
        parts.into_iter().map(|(_, start)| start).collect()
    }

    /// Adds a segment's ways, its far end free at `free` where given.
    fn join(&mut self, segment: usize, free: Option<usize>) {
        let Some(s) = self.segments.get(segment).copied() else {
            return;
        };
        let to = free.unwrap_or(s.to);
        for (at, to, forward) in [(s.from, to, true), (to, s.from, false)] {
            if let Some(ways) = self.ways.get_mut(at) {
                ways.push(Way {
                    segment,
                    to,
                    forward,
                });
            }
        }
        if let Some(cut) = self.cut.get_mut(segment) {
            *cut = free.is_some();
        }
    }

    /// The node farthest from `start` by length times diameter, and the segments on the way.
    fn farthest(&self, start: usize) -> (usize, Vec<usize>) {
        let mut best = (0.0, start, Vec::new());
        // The parts are trees, so a way never comes back but over the segment it came by.
        let mut open = vec![(start, None, 0.0, Vec::new())];
        while let Some((at, by, weight, path)) = open.pop() {
            for way in self.ways.get(at).into_iter().flatten() {
                if by == Some(way.segment) {
                    continue;
                }
                let own = self
                    .segments
                    .get(way.segment)
                    .map_or(0.0, |s| s.length * s.od.max(1.0));
                let mut path = path.clone();
                path.push(way.segment);
                open.push((way.to, Some(way.segment), weight + own, path));
            }
            if weight > best.0 {
                best = (weight, at, path);
            }
        }
        (best.1, best.2)
    }

    /// The end of the trunk to lay first.
    fn trunk_end(&self, start: usize) -> usize {
        let (a, path) = self.farthest(start);
        let (b, _) = self.farthest(a);
        // A free end is no place to start from while there is another.
        if a >= self.nodes.len() && b < self.nodes.len() && !path.is_empty() {
            b
        } else {
            a
        }
    }

    fn trunk(&self, root: usize) -> BTreeSet<usize> {
        self.farthest(root).1.into_iter().collect()
    }

    fn room(&self, node: usize) -> f64 {
        self.nodes.get(node).map_or(8.0, |n| n.room)
    }

    /// The unit direction in the machine in which a way leaves its start.
    fn heading(&self, way: Way) -> Option<Vec3> {
        let s = self.segments.get(way.segment)?;
        let sign = if way.forward { 1.0 } else { -1.0 };
        s.tangents
            .and_then(|[start, end]| (if way.forward { start } else { end }).normalized())
            .or_else(|| {
                let (a, b) = (self.nodes.get(s.from)?, self.nodes.get(s.to)?);
                (b.position - a.position).normalized()
            })
            .map(|v| v * sign)
    }

    /// The unit direction in the machine in which a way comes to its end.
    fn arrival(&self, way: Way) -> Option<Vec3> {
        self.heading(Way {
            forward: !way.forward,
            ..way
        })
        .map(|v| v * -1.0)
    }

    fn lay_part(&mut self, root: usize, trunk: &BTreeSet<usize>) -> Part {
        self.placed.clear();
        self.rooms.clear();
        let mut part = Part {
            nodes: Vec::new(),
            segments: Vec::new(),
            bounds: Aabb2::EMPTY,
        };
        self.set_node(&mut part, root, Vec2::ZERO, Vec2::X * -1.0);
        // The node, the segment it was come to by, its place, the direction on the board, and in
        // the machine the direction of arrival and which way is up from the board.
        let mut queue =
            VecDeque::from([(root, None::<usize>, Vec2::ZERO, 0.0, None::<Vec3>, Vec3::Z)]);
        while let Some((at, by, place, angle, arrived, up)) = queue.pop_front() {
            let mut ways: Vec<Way> = self.ways.get(at).cloned().unwrap_or_default();
            ways.retain(|w| by != Some(w.segment));
            ways.sort_by_key(|w| (!trunk.contains(&w.segment), w.segment));
            let mut rank = 0;
            let mut side = 1.0;
            for way in ways {
                let Some(segment) = self.segments.get(way.segment).copied() else {
                    continue;
                };
                let on_trunk = trunk.contains(&way.segment);
                let heading = self.heading(way);
                let mut turn = angle;
                if !on_trunk {
                    rank += 1;
                    let across = arrived
                        .or(Some(Vec3::X))
                        .zip(heading)
                        .map_or(0.0, |(a, h)| a.cross(h).dot(up));
                    let hand = if across.abs() > 1e-4 {
                        across.signum()
                    } else {
                        side = -side;
                        -side
                    };
                    let degrees: f64 = match rank {
                        1 => 45.0,
                        2 => -45.0,
                        3 => 85.0,
                        4 => -85.0,
                        _ => 120.0,
                    };
                    turn = self.clear_angle(place, angle + hand * degrees.to_radians(), &segment);
                }
                let (pieces, end, turn) = self.run(place, turn, &segment);
                self.put(&mut part, way, &segment, pieces);
                self.set_node(&mut part, way.to, end, Vec2::from_angle(turn));
                let arrived = self.arrival(way).or(heading);
                let up = arrived
                    .and_then(|d| (up - d * up.dot(d)).normalized())
                    .unwrap_or(up);
                queue.push_back((way.to, Some(way.segment), end, turn, arrived, up));
            }
        }
        part
    }

    fn set_node(&mut self, part: &mut Part, node: usize, place: Vec2, direction: Vec2) {
        let room = self.room(node);
        self.rooms.push((place, room));
        part.nodes.push(node);
        part.bounds.add(place - Vec2::new(room, room));
        part.bounds.add(place + Vec2::new(room, room));
        if let Some(slot) = self.laid.get_mut(node) {
            *slot = Some(LaidNode { place, direction });
        }
    }

    /// The pieces a segment takes from `place` at `angle`, where they end and in what direction:
    /// straight on, or bent down the board where the fold width would be passed.
    fn run(
        &mut self,
        place: Vec2,
        angle: f64,
        segment: &BoardSegment,
    ) -> (Vec<FlatPiece>, Vec2, f64) {
        let way = Vec2::from_angle(angle);
        let end = place + way * segment.length;
        let straight = || (vec![FlatPiece::Line { a: place, b: end }], end, angle);
        let Some(width) = self.options.fold_width else {
            return straight();
        };
        let radius = (4.0 * segment.od).clamp(15.0, 40.0);
        let left = segment.length - radius * FRAC_PI_2;
        if end.x <= width || way.x < 0.9 || left <= 0.0 {
            return straight();
        }
        self.folded += 1;
        let first = ((width - place.x) / way.x - radius).clamp(0.0, left);
        let bend = place + way * first;
        let center = bend - way.perp() * radius;
        let from = center + way * radius;
        let down = angle - FRAC_PI_2;
        let last = from + Vec2::from_angle(down) * (left - first);
        let pieces = vec![
            FlatPiece::Line { a: place, b: bend },
            FlatPiece::Arc {
                center,
                radius,
                start_angle: angle + FRAC_PI_2,
                sweep_angle: -FRAC_PI_2,
            },
            FlatPiece::Line { a: from, b: last },
        ];
        (pieces, last, down)
    }

    /// Puts a way's pieces on the board, turned round to run the segment's own way.
    fn put(
        &mut self,
        part: &mut Part,
        way: Way,
        segment: &BoardSegment,
        mut pieces: Vec<FlatPiece>,
    ) {
        let half = 0.5 * segment.od;
        for piece in &pieces {
            let points = piece.points(1.0);
            for w in points.windows(2) {
                if let [a, b] = w {
                    self.placed.push(Placed {
                        a: *a,
                        b: *b,
                        half: half + self.options.margin,
                        segment: way.segment,
                    });
                }
            }
            for p in points {
                part.bounds.add(p - Vec2::new(half + 8.0, half + 8.0));
                part.bounds.add(p + Vec2::new(half + 8.0, half + 8.0));
            }
        }
        if !way.forward {
            pieces.reverse();
            for piece in &mut pieces {
                *piece = match *piece {
                    FlatPiece::Line { a, b } => FlatPiece::Line { a: b, b: a },
                    FlatPiece::Arc {
                        center,
                        radius,
                        start_angle,
                        sweep_angle,
                    } => FlatPiece::Arc {
                        center,
                        radius,
                        start_angle: start_angle + sweep_angle,
                        sweep_angle: -sweep_angle,
                    },
                };
            }
        }
        part.segments.push(way.segment);
        if let Some(slot) = self.pieces.get_mut(way.segment) {
            *slot = Some(pieces);
        }
    }

    /// The angle nearest `wish` at which a branch stands clear, or the clearest there is.
    fn clear_angle(&mut self, place: Vec2, wish: f64, segment: &BoardSegment) -> f64 {
        let first = self.clearance(place, wish, segment);
        if first >= 0.0 {
            return wish;
        }
        let mut best = (first, wish);
        for k in 1..=18 {
            for sign in [1.0, -1.0] {
                let angle = wish + sign * f64::from(k) * 10.0_f64.to_radians();
                let clear = self.clearance(place, angle, segment);
                if clear > best.0 {
                    best = (clear, angle);
                }
                if clear >= 0.0 {
                    self.turned += 1;
                    return angle;
                }
            }
        }
        if best.1 != wish {
            self.turned += 1;
        }
        best.1
    }

    /// How much room to spare a branch has from what is on the board; negative where too little.
    fn clearance(&self, place: Vec2, angle: f64, segment: &BoardSegment) -> f64 {
        let half = 0.5 * segment.od + self.options.margin;
        let way = Vec2::from_angle(angle);
        let start = place + way * (0.25 * segment.length).min(16.0);
        let end = place + way * segment.length;
        let chords = self
            .placed
            .iter()
            .map(|c| apart(start, end, c.a, c.b) - (half + c.half) * 0.85);
        let rooms = self
            .rooms
            .iter()
            .filter(|(p, _)| p.dist(place) > 1e-3)
            .map(|(p, room)| {
                let tip = end.dist(*p) - (room + 28.0);
                tip.min(apart(start, end, *p, *p) - (room + 0.65 * half))
            });
        chords.chain(rooms).fold(f64::INFINITY, f64::min)
    }

    fn shift(&mut self, part: &Part, by: Vec2) {
        for node in &part.nodes {
            if let Some(Some(laid)) = self.laid.get_mut(*node) {
                laid.place += by;
            }
        }
        for segment in &part.segments {
            for piece in self
                .pieces
                .get_mut(*segment)
                .into_iter()
                .flatten()
                .flatten()
            {
                match piece {
                    FlatPiece::Line { a, b } => {
                        *a += by;
                        *b += by;
                    }
                    FlatPiece::Arc { center, .. } => *center += by,
                }
            }
        }
    }

    /// The segments drawn over each other, but where they meet at a node.
    fn clashes(&self) -> Vec<BoardClash> {
        let mut chords: Vec<Placed> = Vec::new();
        let mut boxes: Vec<Aabb2> = Vec::new();
        for (segment, (pieces, s)) in self.pieces.iter().zip(self.segments).enumerate() {
            let mut bounds = Aabb2::EMPTY;
            // Those that share a node are over each other beside it; what counts is past that.
            let skip = (0.25 * s.length).min(16.0 + s.od);
            let mut s0 = 0.0;
            for piece in pieces.iter().flatten() {
                for w in piece.points(0.5).windows(2) {
                    let [a, b] = w else { continue };
                    let length = a.dist(*b);
                    let from = (skip - s0).clamp(0.0, length);
                    let to = (s.length - skip - s0).clamp(0.0, length);
                    s0 += length;
                    if to > from {
                        let way = (*b - *a) * (1.0 / length);
                        let (a, b) = (*a + way * from, *a + way * to);
                        bounds.add(a);
                        bounds.add(b);
                        chords.push(Placed {
                            a,
                            b,
                            half: 0.5 * s.od,
                            segment,
                        });
                    }
                }
            }
            boxes.push(bounds.inflated(0.5 * s.od));
        }
        let mut found = BTreeSet::new();
        for (i, p) in chords.iter().enumerate() {
            for q in chords.iter().skip(i + 1) {
                let pair = (p.segment, q.segment);
                let near = boxes
                    .get(pair.0)
                    .zip(boxes.get(pair.1))
                    .is_some_and(|(a, b)| a.meets(b));
                if pair.0 != pair.1
                    && near
                    && !found.contains(&pair)
                    && apart(p.a, p.b, q.a, q.b) < p.half + q.half
                {
                    found.insert(pair);
                }
            }
        }
        found
            .into_iter()
            .map(|(first, second)| BoardClash { first, second })
            .collect()
    }
}

/// The distance between two segments of the board.
fn apart(a: Vec2, b: Vec2, c: Vec2, d: Vec2) -> f64 {
    let up = |p: Vec2| p.extend(0.0);
    segment_segment_nearest(up(a), up(b), up(c), up(d)).distance
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(x: f64, y: f64) -> BoardNode {
        BoardNode {
            position: Vec3::new(x, y, 0.0),
            room: 22.0,
            port: true,
        }
    }

    fn segment(from: usize, to: usize, length: f64) -> BoardSegment {
        BoardSegment {
            from,
            to,
            length,
            od: 6.0,
            tangents: None,
        }
    }

    fn check_joined(layout: &BoardLayout, segments: &[BoardSegment]) {
        for (laid, s) in layout.segments.iter().zip(segments) {
            let length: f64 = laid.pieces.iter().map(FlatPiece::length).sum();
            assert!(
                (length - s.length).abs() < 1e-9,
                "{length} is not {}",
                s.length
            );
            let place = |n: usize| layout.nodes[n].unwrap().place;
            let (start, _) = place_along(&laid.pieces, 0.0).unwrap();
            let (end, _) = place_along(&laid.pieces, s.length).unwrap();
            assert!(start.dist(place(s.from)) < 1e-9);
            assert!(laid.cut || end.dist(place(s.to)) < 1e-9);
            for w in laid.pieces.windows(2) {
                let (at, way) = w[0].at(w[0].length());
                let (next, on) = w[1].at(0.0);
                assert!(at.dist(next) < 1e-9 && way.dot(on) > 1.0 - 1e-9);
            }
        }
    }

    #[test]
    fn a_square_bend_is_shorter_than_its_corner() {
        let want = 25.0 * (2.0 - FRAC_PI_2);
        assert!((bend_compensation(25.0, FRAC_PI_2) - want).abs() < 1e-12);
        assert_eq!(bend_compensation(f64::NAN, 1.0), 0.0);
        assert_eq!(bend_compensation(25.0, 0.0), 0.0);
    }

    #[test]
    fn a_branch_keeps_its_length_and_its_side() {
        let nodes = [
            node(0.0, 0.0),
            BoardNode {
                port: false,
                room: 8.0,
                ..node(200.0, 0.0)
            },
            node(500.0, 0.0),
            node(200.0, 90.0),
            node(200.0, -90.0),
        ];
        let segments = [
            segment(0, 1, 203.5),
            segment(1, 2, 311.0),
            segment(3, 1, 95.25),
            segment(1, 4, 97.0),
        ];
        let layout = lay_flat(&nodes, &segments, BoardOptions::default()).unwrap();
        check_joined(&layout, &segments);
        assert!(layout.clashes.is_empty());
        // Laid from either end, the branches are on opposite sides of the trunk.
        let trunk = (layout.nodes[2].unwrap().place - layout.nodes[0].unwrap().place)
            .normalized()
            .unwrap();
        let side =
            |n: usize| trunk.cross(layout.nodes[n].unwrap().place - layout.nodes[1].unwrap().place);
        assert!(side(3) > 20.0 && side(4) < -20.0);
    }

    #[test]
    fn a_fold_keeps_the_length_and_the_width() {
        let nodes = [node(0.0, 0.0), node(900.0, 0.0), node(1200.0, 0.0)];
        let segments = [segment(1, 0, 912.0), segment(1, 2, 300.0)];
        let options = BoardOptions {
            fold_width: Some(500.0),
            ..BoardOptions::default()
        };
        let layout = lay_flat(&nodes, &segments, options).unwrap();
        check_joined(&layout, &segments);
        assert_eq!(layout.folded, 1);
        assert!(layout.bounds.max.x <= 500.0 + 22.0 + 1e-9);
    }

    #[test]
    fn a_loop_is_cut_and_parts_go_under_each_other() {
        let nodes = [
            node(0.0, 0.0),
            node(100.0, 0.0),
            node(50.0, 80.0),
            node(0.0, 500.0),
            node(90.0, 500.0),
            node(9.0, 9.0),
        ];
        let segments = [
            segment(3, 4, 95.0),
            segment(0, 1, 100.0),
            segment(1, 2, 110.0),
            segment(2, 0, 120.0),
        ];
        let layout = lay_flat(&nodes, &segments, BoardOptions::default()).unwrap();
        check_joined(&layout, &segments);
        assert_eq!(layout.segments.iter().filter(|s| s.cut).count(), 1);
        assert!(layout.nodes[5].is_none());
        assert!(layout.nodes[3].unwrap().place.y < layout.nodes[0].unwrap().place.y - 50.0);
    }

    #[test]
    fn a_harness_that_is_not_one_is_refused() {
        let nodes = [node(0.0, 0.0), node(1.0, 0.0)];
        let options = BoardOptions::default();
        assert!(lay_flat(&nodes, &[], options).is_err());
        assert!(lay_flat(&nodes, &[segment(0, 2, 5.0)], options).is_err());
        assert!(lay_flat(&nodes, &[segment(0, 1, f64::NAN)], options).is_err());
        assert!(lay_flat(&nodes, &[segment(0, 1, 0.0)], options).is_err());
        // From a node back to itself: a loop, cut.
        let ring = lay_flat(&nodes, &[segment(1, 1, 40.0)], options).unwrap();
        assert!(ring.segments[0].cut);
    }

    #[test]
    fn a_wall_runs_beside_its_centreline() {
        let arc = FlatPiece::Arc {
            center: Vec2::ZERO,
            radius: 20.0,
            start_angle: FRAC_PI_2,
            sweep_angle: -FRAC_PI_2,
        };
        let left = arc.beside(3.0);
        assert!(left.at(0.0).0.dist(Vec2::new(0.0, 23.0)) < 1e-9);
        for p in arc.points(0.01) {
            assert!((p.len() - 20.0).abs() < 1e-9);
        }
        assert!(arc.at(arc.length()).0.dist(Vec2::new(20.0, 0.0)) < 1e-9);
    }
}
