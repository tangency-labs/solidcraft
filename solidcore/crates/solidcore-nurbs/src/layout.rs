//! Quad layouts of an opening: which regions a loop, or a loop
//! with holes, is cut into, where their corners and split points are, and which inner points they
//! meet at. Shared by Fill (`tspline::atlas_layout`) and Patch (`fill_iso`), so it computes
//! nothing from coordinates: its inputs are numbers the kernel measured.
//!
//! # Input
//!
//! The opening's loops ([`opening_layout`]; [`quad_layout`] for one loop), the rim first, then its
//! holes, each a cyclic list of vertices ([`LoopVertex`]), each with its class ([`Class`]), its
//! turn θ in degrees about the opening, and the arc length of the loop from it to the next (the
//! kernel's edge lengths). Each loop runs with the opening on its left, so a hole runs the other
//! way round from the rim. A loop may visit a vertex twice: it is then two entries.
//! The loops' vertices are numbered one after the other, the rim's first ([`Layout::loops`]), and
//! every vertex index here is that number. The caller's policy: which vertices are corners is
//! already in the classes (Fill: θ < 135°, a class the user forces included, and on a hole
//! also the corners of the hole's own outline; Patch: turn > `corner_turn`), and the largest fan
//! (Fill 8, Patch 16). With holes, the caller gives the seams' ends ([`Seam`], the kernel's
//! `opening_seams`): for one hole the ring's start pair, for more the seams O–H₁, …, `H_h`–O. And
//! a question the layout asks of the caller: where a cut at a place of a loop would fall
//! ([`Lands`], the kernel's `edge_cut_lands` for Fill), so a split point that would fall on a
//! vertex is that vertex.
//!
//! # Output
//!
//! A [`Layout`]: its regions, each a quad of four points named by kind ([`Point`]: loop corner,
//! split point, inner point) listed anticlockwise about the opening's vector area; the inner
//! points with their valences; the split points (seam ends among them) loop by loop in loop order,
//! each with its place; the loops' points loop by loop in loop order; the passed reflex vertices;
//! and the loops' runs (between corners, a run meeting itself, or closed), each its loop points in
//! order.
//!
//! # The layouts
//!
//! **One loop.** With `c` corners: 0 the O-grid (four ring regions `(S_k, S_k+1, C_k+1, C_k)`
//! and the centre `(C_0 … C_3)`, the four `C` of valence 3), 1 the corner ring
//! (`Q_A = (A, S_1, X, S_5)`, `Q_k = (S_k, S_k+1, ·, ·)` and the centre `(X, Y, Z, W)`: X of
//! valence 4, Y, Z, W of 3), 2 the lens (`(A, F_1a, C_1, F_2b)`, `(F_1a, F_1b, C_2, C_1)`,
//! `(F_1b, B, F_2a, C_2)`, `(F_2a, F_2b, C_1, C_2)`), 3 and 5 to the largest fan the fan (region
//! `k` the kite `(C, M_k, V_k+1, M_k+1)`, as `TSpline::polygon_cage` numbers its charts), 4 one
//! region, and above the largest fan a cut: a seam between the split points of two sides about `c/2` apart, both pieces laid out again, the
//! seam's middle an inner point of valence 4. A piece is cut at two sides of a loop, never at a
//! seam, so a seam's middle is the only point on it; the two sides are `⌊c/2⌋` apart where both
//! lie on a loop, else the nearest to that with both on a loop (a piece of the two-piece layout
//! has seams between its loop sides), each part keeping at least one side fewer.
//!
//! **One hole: the ring**. Every point of both loops has r = 2: `k` regions in
//! a ring, `(O_j, O_j+1, I_j+1, I_j)`, with no inner point, and each loop one closed run. The
//! seams start at the caller's start pair `(O_0, I_0)` (the kernel's nearest pair of vertices).
//! Each loop's fixed ends are its start and its corners, at their arc-length fractions from the
//! start (the rim's along it, the hole's against it, so both turn the same way): `k` is the most
//! fixed ends a loop has, at least 4. The slots are the fractions of the loop with `k` fixed ends
//! (the rim's on a tie), or quarters where both have fewer. Each loop's fixed ends go into the
//! slots in order, the start into slot 0, with the sum of the distances between each end's
//! fraction and its slot's the least (the first such on a tie): so a loop with fewer corners gets
//! its extra ends where the other loop's corners are (a hexagonal hole in a square rim, `k` = 6,
//! two extra rim ends). An extra end is a split point placed by count between the fixed ends
//! round it. Seam `j` joins the two loops' ends in slot `j`.
//!
//! **More holes: two pieces**. The caller's seams O–H₁, H₁–H₂, …, `H_h`–O cut the
//! opening into two discs. Piece A runs along the rim from `H_h`–O's end to O–H₁'s, along
//! O–H₁, along H₁ from that seam's end to H₁–H₂'s, and so on round; piece B takes the other arcs and the seams
//! the other way. A seam end is a split point of r = 2 (a corner of each piece), on its vertex or,
//! where the caller gives none, placed by count; a loop corner stays a corner of its piece (r = 1).
//! Each seam's middle is an inner point both pieces' fans split it at: regular, valence 4. Each
//! piece has `2(h + 1)` seam-end corners and its loop corners, laid out as a fan of that many
//! corners or cut above the largest fan. The pieces' kites are listed from their loop corner,
//! `(V_k+1, M_k+1, C, M_k)`, so every chart side on a loop starts at its piece corner in the
//! chart's own parameter: a closed run's anchor is the start of its lowest chart's side
//! (`attach::run`), and a seam end on a vertex is a stop (below). On a hole of the pieces, a
//! corner where the opening's turn is reflex (a corner of the island) is taken as straight: a
//! region corner there would be above 180°.
//!
//! **Closed runs and their anchors.** A loop with no corner of the layout (every loop of the ring;
//! a cornerless loop of the pieces; the O-grid's) is one closed run, from its anchor round to it:
//! a split point on a vertex (the ring's start, a seam end, the O-grid's vertex 0), a stop the
//! attachment turns its chain to start at. The regions are numbered so that the lowest region
//! with a side on a closed run starts that side at the run's anchor in its chart's parameter (a
//! region side `q_e q_e+1` starts at `q_e` on `T0` and `S1`, at `q_e+1` on `T1` and `S0`,
//! `atlas_layout`): the region the anchor starts goes first, the others keep their order.
//!
//! # Split points
//!
//! A side's split point, where it is the one split point of its interval (a fan's side, the
//! O-grid's halves and quarters, a cut's seam ends and their halves), goes at the reflex vertex
//! (θ > 180°) of largest θ inside the interval (the first along the run on a tie), else at the
//! interval's arc-length middle. The lens's and the corner ring's split points go at thirds and
//! sixths of their run, the ring's extra ends and a free seam end by count between the fixed points
//! round them. The O-grid's first split point is the loop's first marked turn, else its vertex 0,
//! the anchor of its closed run (a closed chain of several edges needs its anchor on
//! a vertex).
//!
//! **Marked turns** ([`Class::Turn`]; Fill: a corner the user marks where the rim runs on smoothly
//! or turns back, where a region corner would be flat or folded). A split point placed at the
//! middle of its interval goes, before any reflex vertex, on an unused marked turn inside its
//! interval: of those that leave no more marked turns on either side than split points are still to
//! come there, the nearest that middle by arc length (the first along the run on a tie). Such a one
//! exists whenever the interval's marked turns are no more than its split points, and then each
//! gets one (where the interval's ends are on vertices: a seam end left to the layout moves with
//! the points placed round it, and Fill leaves one only on a loop of one vertex, with no other to
//! mark); with more it is the nearest of all. A ring takes marked turns as fixed ends, as it takes
//! corners. So on a loop with no corner, the O-grid turns where the marks are: with four, its four
//! split points are on them in order, wherever they lie, with fewer the rest at the middles of the
//! stretches left. Every marked turn must hold a split point: one that none lands on (a fifth on
//! a loop with no corner, a second on a side with one split point, any on a lens's or a corner
//! ring's sides, which place theirs by count) is refused naming its vertex, with a tip
//! (`Unsupported`).
//!
//! **Positions are the attachment's.** A split point on a vertex is a stop of its run: the
//! attachment pins it there. Every other split point lies where the attachment's
//! own map puts the join between two charts: the run's arc length is proportional between stops,
//! so a split point that is not a stop is placed by chart sides counted between the stops round
//! it. A split point at the middle of its interval is that place whenever its interval's halves
//! hold as many chart sides, which every layout here keeps. Each split point that is not a stop is
//! then asked where a cut there falls ([`Lands`]); one that falls on a vertex is that vertex, a
//! stop, and the places of the others are taken again. The passes repeat while one moves (at most
//! one per split point).
//!
//! # Certificates
//!
//! Each layout is checked before it is returned, exactly, on integers:
//! - **the index sum** (Bommes et al. 2013): Σ over loop points of (2 − r) plus Σ over inner points
//!   of (4 − valence) equals 4(1 − h) for `h` holes, with r = 1 at corners and 2 at split points;
//! - **the chart-corner count**: Σ over points of the regions meeting there equals 4 × regions;
//! - **pairing**: every interior side lies in exactly two regions, traversed opposite ways, and
//!   every loop side in exactly one, along its loop. With the count above this excludes T-points:
//!   a point inside another region's side would leave that side unpaired;
//! - **(Z) room**: no inner point is a loop point, so with `n ≥ 2` spans per region side every
//!   star point stands at least two squares from the loop;
//! - **anchors**: each closed run's lowest region starts its side on the run at the run's anchor.
//!
//! A failed check is a defect, never a refusal: every family is derived to pass.
//!
//! # Refusals
//!
//! None for valid input. Malformed input: no loop, more than [`MAX_HOLES`] holes, a loop of no
//! vertex or more than [`MAX_LOOP_VERTICES`] vertices in all, a turn not finite or outside (0°,
//! 360°), an arc length not finite and positive, a largest fan outside 5 to 16 (a cut piece has
//! at least `⌊9/2⌋ + 2 = 6` corners, and a fan of 4 would not end the cuts), seams that are not
//! the ring's start pair or a chain O–H₁–…–`H_h`–O through every hole once, a seam end off its loop
//! or two at one vertex. A seam end left to the layout on a loop with a corner of its own (a hole
//! of one edge whose one vertex is a corner the seams do not take) is refused naming it, with a
//! tip (`Unsupported`). One case the caller's tolerance makes: a split point a cut would put on its side's own end corner, or on
//! another split point's vertex, which only an edge shorter than its tolerance gives: refused
//! naming the side (`Unsupported`, with a tip). A ring of more regions than an atlas takes
//! (`tspline::MAX_CHARTS`) is `TooLarge`, naming the count.
//!
//! # Work
//!
//! Linear in the vertices per placing pass, at most one pass per split point; at most
//! [`MAX_PIECES`] pieces; the ring's slots in `k²` per loop. No recursion: pieces wait on a work
//! list. No floating-point decision but the placing and the ring's slots: arc lengths are compared
//! only to place split points and fixed ends, ties by run order.
//!
//! Not upstream. Deviations: the classes are `Corner`, `Straight` and the caller's marked `Turn`
//! (a forced class is the caller's: it is already in the class given); the (Z) room certificate checks that no star point
//! is a loop point (the fan's centre is one region side from its side's split point, so "two region
//! sides" would refuse the fan); the lens's and the corner ring's split points stay at thirds and
//! sixths, a reflex vertex on them passed; the snap is asked at the layout's places, before
//! passed reflex vertices are pinned to knots (`atlas_layout`). With holes: the seam ends are the
//! caller's vertices, never points inside edges (design: the nearest points), and the ring's
//! extra ends lie where the attachment's map puts them, by count between fixed ends, so at the
//! other loop's fractions only where those are evenly spaced; the pieces' kites are listed from
//! their loop corner (a single loop's fans keep `polygon_cage`'s listing).

use std::collections::{BTreeMap, BTreeSet};

use crate::tspline::{SplineError, SplineResult, MAX_CHARTS};

/// Most vertices of an opening's loops, all together.
pub const MAX_LOOP_VERTICES: usize = 4096;
/// Most holes of one opening: two pieces of `2(h + 1)` corners each, cut into fans, stay within
/// the atlas's charts only for so few.
pub const MAX_HOLES: usize = 15;
/// Most pieces a cut layout makes.
pub const MAX_PIECES: usize = 64;
/// The largest fans a caller may ask for: 5 (a cut piece has at least 6 corners) to 16
/// (`tspline::MAX_VALENCE`).
pub const FANS: std::ops::RangeInclusive<usize> = 5..=16;

/// A loop vertex's class: the caller's corner rule's answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    /// A corner of one region, a sheet corner (r = 1); on a ring, a seam end.
    Corner,
    /// A split point or passed (r = 2 or none).
    Straight,
    /// A turn of the grid the caller marks (module notes, Marked turns): a split point goes on it
    /// (r = 2), never a region corner; on a ring, a seam end.
    Turn,
}

/// One vertex of a loop, with the loop from it to the next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoopVertex {
    /// Its class.
    pub class: Class,
    /// Its turn θ about the opening, degrees, in (0, 360): above 180 it is reflex.
    pub turn: f64,
    /// The arc length of the loop from it to the next vertex.
    pub length: f64,
}

/// A place on a loop: on edge `edge` (from vertex `edge` to the next of its loop), at the fraction
/// `at` of it, `0 ≤ at < 1`; `at = 0` is vertex `edge`. The fraction is of the edge's arc length,
/// which the attachment's map makes the fraction of the edge's parameter too (arc
/// length proportional between stops, each edge's map affine).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoopPos {
    /// The edge, by its first vertex's number (module notes, Input).
    pub edge: usize,
    /// The fraction along it.
    pub at: f64,
}

/// Where a cut at a place of the loop falls (the caller's answer, the kernel's `edge_cut_lands`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lands {
    /// Inside the edge.
    Inside,
    /// On the edge's start vertex.
    AtStart,
    /// On the edge's end vertex.
    AtEnd,
}

/// A point of a layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Point {
    /// A loop corner, by its loop vertex.
    Corner(usize),
    /// A split point, by its place in [`Layout::splits`].
    Split(usize),
    /// An inner point, by its place in [`Layout::inner`].
    Inner(usize),
}

/// The layout's family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    /// No corner.
    OGrid,
    /// One corner.
    CornerRing,
    /// Two corners.
    Lens,
    /// A fan of so many corners.
    Fan(usize),
    /// Four corners: one region.
    OneChart,
    /// Cut into so many pieces, each a fan.
    Cut(usize),
    /// One hole: a ring of regions round it.
    Ring,
    /// More holes: two pieces, laid out as so many fans (two, or more where a piece is cut).
    Pieces(usize),
}

impl Family {
    /// How many regions a smooth split point's column crosses from the loop to the opening's
    /// middle, in a layout of one loop (`atlas_layout`'s module notes, λ across the opening): a
    /// fan's star point is its middle (1); the O-grid's middle is the centre region's, half a
    /// region past its star points, and the lens's the middle of the side its two star points
    /// share, half a region past them (1.5). `None` where the rule does not apply: the corner ring
    /// (refused before its atlas is built), one chart (no kink), a cut (its pieces' middles are not
    /// the opening's) and the holes' layouts (their columns run to another loop).
    #[must_use]
    pub fn regions_to_middle(self) -> Option<f64> {
        match self {
            Family::Fan(_) => Some(1.0),
            Family::OGrid | Family::Lens => Some(1.5),
            Family::CornerRing
            | Family::OneChart
            | Family::Cut(_)
            | Family::Ring
            | Family::Pieces(_) => None,
        }
    }
}

/// A split point of a layout.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Split {
    /// Its place on its loop.
    pub at: LoopPos,
    /// The loop vertex it is on, where it is on one (then a stop of its run).
    pub vertex: Option<usize>,
    /// Its arc length along its loop from the loop's first vertex.
    pub arc: f64,
}

/// A passed reflex vertex: inside one region's side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Passed {
    /// The loop vertex.
    pub vertex: usize,
    /// The run it is on, by its place in [`Layout::runs`].
    pub run: usize,
    /// The region side of the run it is inside: between the run's points `side` and `side + 1`.
    pub side: usize,
    /// How far along that region side, by arc length, in (0, 1).
    pub fraction: f64,
}

/// A run of a loop: the loop's points from a corner to the next (or the anchor round to itself
/// on a closed run, the one corner round to itself on a run meeting itself), in loop order.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// Its points, its two ends included.
    pub points: Vec<Point>,
    /// Whether it goes round its loop with no corner (module notes, Closed runs).
    pub closed: bool,
}

/// Where a seam between two loops of an opening ends (the caller's choice, module notes, Input):
/// for one hole the ring's start pair, for more one of the seams O–H₁, …, `H_h`–O.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seam {
    /// Its two loops, by their places in the opening's list (0 the rim).
    pub loops: [usize; 2],
    /// The vertex of each loop it ends at, by its place in that loop's own list; `None` for the
    /// layout to place by count (the pieces only, on a loop with no corner).
    pub ends: [Option<usize>; 2],
}

/// A quad layout of an opening (module notes).
#[derive(Clone, Debug, PartialEq)]
pub struct Layout {
    /// Its family.
    pub family: Family,
    /// The loops' vertices as given, the rim's first, then each hole's.
    pub vertices: Vec<LoopVertex>,
    /// Each loop's vertices: `[first, end)` of [`Layout::vertices`], the rim's first.
    pub loops: Vec<[usize; 2]>,
    /// The corners, loop vertices in loop order.
    pub corners: Vec<usize>,
    /// The split points, loop by loop, each loop's in loop order from its first vertex.
    pub splits: Vec<Split>,
    /// The inner points' valences.
    pub inner: Vec<usize>,
    /// The regions, each anticlockwise.
    pub regions: Vec<[Point; 4]>,
    /// The loops' points (corners and split points), loop by loop, each loop's in loop order from
    /// its first vertex.
    pub boundary: Vec<Point>,
    /// The runs.
    pub runs: Vec<Run>,
    /// The passed reflex vertices, in loop order.
    pub passed: Vec<Passed>,
}

fn invalid<T>(msg: impl Into<String>) -> SplineResult<T> {
    Err(SplineError::Invalid(msg.into()))
}

fn defect(what: &str) -> SplineError {
    SplineError::Invalid(format!(
        "a fill layout fails its own check ({what}): a defect"
    ))
}

/// How a split point is placed (module notes, Split points).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rule {
    /// At the largest reflex θ inside its interval, else its middle.
    Middle,
    /// By count between the stops round it, no reflex search (lens, corner ring, ring, seam ends).
    Equal,
}

/// A split point made, before placing: its interval's ends and its rule.
#[derive(Clone, Copy, Debug)]
struct Made {
    left: Point,
    right: Point,
    rule: Rule,
}

/// A side of a piece being laid out: along the loop from one point to the next, or a seam through
/// its middle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PieceSide {
    Loop(Point, Point),
    Seam(Point, Point, Point),
}

impl PieceSide {
    fn from(self) -> Point {
        match self {
            PieceSide::Loop(a, _) | PieceSide::Seam(a, _, _) => a,
        }
    }
    fn to(self) -> Point {
        match self {
            PieceSide::Loop(_, b) | PieceSide::Seam(_, _, b) => b,
        }
    }
}

/// The opening's loops: each vertex's loop, its arc length from its loop's first vertex, and each
/// loop's length.
struct Loops<'a> {
    vertices: &'a [LoopVertex],
    bounds: &'a [[usize; 2]],
    pos: Vec<f64>,
    totals: Vec<f64>,
    of: Vec<usize>,
}

impl<'a> Loops<'a> {
    fn new(vertices: &'a [LoopVertex], bounds: &'a [[usize; 2]]) -> Self {
        let mut pos = Vec::new();
        let mut totals = Vec::new();
        let mut of = Vec::new();
        for (l, &[a, z]) in bounds.iter().enumerate() {
            let mut run = 0.0;
            for v in vertices.get(a..z).unwrap_or_default() {
                pos.push(run);
                of.push(l);
                run += v.length;
            }
            totals.push(run);
        }
        Loops {
            vertices,
            bounds,
            pos,
            totals,
            of,
        }
    }

    fn loop_of(&self, v: usize) -> usize {
        self.of.get(v).copied().unwrap_or(0)
    }

    fn bound(&self, l: usize) -> [usize; 2] {
        self.bounds.get(l).copied().unwrap_or([0, 0])
    }

    /// The vertex after `v` round its loop.
    fn next(&self, v: usize) -> usize {
        let [a, z] = self.bound(self.loop_of(v));
        if v + 1 >= z {
            a
        } else {
            v + 1
        }
    }

    fn pos(&self, v: usize) -> f64 {
        self.pos.get(v).copied().unwrap_or(0.0)
    }

    fn total(&self, l: usize) -> f64 {
        self.totals.get(l).copied().unwrap_or(0.0)
    }

    fn length(&self, v: usize) -> f64 {
        self.vertices.get(v).map_or(0.0, |x| x.length)
    }

    /// The place on loop `l` at the arc length `abs` from its first vertex
    /// (`0 ≤ abs <` its length).
    fn place(&self, l: usize, abs: f64) -> LoopPos {
        let [a, z] = self.bound(l);
        let k = (a..z).rev().find(|&v| self.pos(v) <= abs).unwrap_or(a);
        let start = self.pos(k);
        let len = self.vertices.get(k).map_or(1.0, |v| v.length);
        let at = (abs - start) / len;
        if at >= 1.0 {
            return LoopPos {
                edge: self.next(k),
                at: 0.0,
            };
        }
        LoopPos {
            edge: k,
            at: at.max(0.0),
        }
    }

    /// Where a run from `from` to `to` (one loop's vertices; `from == to` round the whole loop)
    /// lies: its start's arc, its length, and the run-relative arc of each loop vertex strictly
    /// inside it.
    fn span(&self, from: usize, to: usize) -> Span {
        let [a, z] = self.bound(self.loop_of(from));
        let start = self.pos(from);
        let mut inside = Vec::new();
        let mut r = self.length(from);
        let mut v = self.next(from);
        for _ in a..z {
            if v == to {
                break;
            }
            inside.push((v, r));
            r += self.length(v);
            v = self.next(v);
        }
        let length = if from == to {
            self.total(self.loop_of(from))
        } else {
            r
        };
        Span {
            start,
            length,
            inside,
        }
    }
}

/// Where a run lies on its loop ([`Loops::span`]).
struct Span {
    start: f64,
    length: f64,
    inside: Vec<(usize, f64)>,
}

/// The layout under construction.
struct Build {
    made: Vec<Made>,
    anchors: BTreeMap<usize, usize>,
    inner: usize,
    regions: Vec<[Point; 4]>,
    runs: Vec<Run>,
}

impl Build {
    fn inner_point(&mut self) -> Point {
        self.inner += 1;
        Point::Inner(self.inner - 1)
    }

    /// A new split point placed by count, on vertex `at` where one is given (a stop then): a
    /// ring's end or a seam's (module notes); its runs list it themselves.
    fn end(&mut self, at: Option<usize>) -> Point {
        let id = self.made.len();
        let p = Point::Split(id);
        self.made.push(Made {
            left: p,
            right: p,
            rule: Rule::Equal,
        });
        if let Some(v) = at {
            self.anchors.insert(id, v);
        }
        p
    }

    /// A new split point between the adjacent run points `left` and `right`, inserted there.
    fn split(&mut self, left: Point, right: Point, rule: Rule) -> SplineResult<Point> {
        let id = Point::Split(self.made.len());
        for run in &mut self.runs {
            let at = run
                .points
                .windows(2)
                .position(|w| matches!(w, [a, b] if *a == left && *b == right));
            if let Some(i) = at {
                let mut points: Vec<Point> = run.points.iter().take(i + 1).copied().collect();
                points.push(id);
                points.extend(run.points.iter().skip(i + 1).copied());
                run.points = points;
                self.made.push(Made { left, right, rule });
                return Ok(id);
            }
        }
        Err(defect("a split between points not adjacent on a run"))
    }

    /// A fan on `sides` (module notes): one split point on each loop side, the seam's middle on a
    /// seam, the regions `(C, M_k, V_k+1, M_k+1)`, or listed from the corner
    /// `(V_k+1, M_k+1, C, M_k)` where `from_corner` (the pieces').
    fn fan(&mut self, sides: &[PieceSide], from_corner: bool) -> SplineResult<()> {
        let mut mids = Vec::new();
        for s in sides {
            mids.push(match *s {
                PieceSide::Loop(a, b) => self.split(a, b, Rule::Middle)?,
                PieceSide::Seam(_, m, _) => m,
            });
        }
        let centre = self.inner_point();
        let k = sides.len();
        for (i, s) in sides.iter().enumerate() {
            let next = if i + 1 == k { 0 } else { i + 1 };
            let (Some(&m), Some(&m_next)) = (mids.get(i), mids.get(next)) else {
                return Err(defect("a fan side without its middle"));
            };
            self.regions.push(if from_corner {
                [s.to(), m_next, centre, m]
            } else {
                [centre, m, s.to(), m_next]
            });
        }
        Ok(())
    }

    /// A piece of more sides than the largest fan cut in two (module notes): at two loop sides
    /// `⌊k/2⌋` apart, the first such pair from side 0; where no two loop sides are so far apart,
    /// the nearest distance to it with both on a loop (one less first), each part keeping at
    /// least one side fewer than the piece.
    fn cut(&mut self, sides: &[PieceSide]) -> SplineResult<[Vec<PieceSide>; 2]> {
        let k = sides.len();
        let half = k / 2;
        let is_loop = |x: usize| {
            matches!(
                sides.get(x.checked_rem(k).unwrap_or(0)),
                Some(PieceSide::Loop(..))
            )
        };
        // the distances `half`, `half − 1`, `half + 1`, `half − 2`, … that leave both parts smaller
        let mut apart = Vec::new();
        for step in 0..k {
            let d = if step % 2 == 1 {
                half.checked_sub(step / 2 + 1)
            } else {
                Some(half + step / 2)
            };
            if let Some(d) = d.filter(|&d| d >= 3 && d + 3 <= k) {
                if !apart.contains(&d) {
                    apart.push(d);
                }
            }
        }
        let pick = apart.iter().find_map(|&d| {
            (0..k)
                .find(|&i| is_loop(i) && is_loop(i + d))
                .map(|i| (i, d))
        });
        let Some((i, d)) = pick else {
            return Err(defect("a piece to cut with no two loop sides apart"));
        };
        let j = (i + d).checked_rem(k).unwrap_or(0);
        let (Some(&si), Some(&sj)) = (sides.get(i), sides.get(j)) else {
            return Err(defect("a cut side out of range"));
        };
        let a = self.split(si.from(), si.to(), Rule::Middle)?;
        let b = self.split(sj.from(), sj.to(), Rule::Middle)?;
        let q = self.inner_point();
        let at = |x: usize| sides.get(x.checked_rem(k).unwrap_or(0)).copied();
        let mut one = vec![PieceSide::Loop(a, si.to())];
        for x in i + 1..i + d {
            one.extend(at(x));
        }
        one.push(PieceSide::Loop(sj.from(), b));
        one.push(PieceSide::Seam(b, q, a));
        let mut two = vec![PieceSide::Loop(b, sj.to())];
        for x in i + d + 1..i + k {
            two.extend(at(x));
        }
        two.push(PieceSide::Loop(si.from(), a));
        two.push(PieceSide::Seam(a, q, b));
        Ok([one, two])
    }

    /// A piece of `sides` laid out by its corner count (module notes): a fan up to the largest,
    /// else cut, its parts laid out again. The fans made.
    fn lay(
        &mut self,
        sides: Vec<PieceSide>,
        largest_fan: usize,
        from_corner: bool,
    ) -> SplineResult<usize> {
        let mut work = vec![sides];
        let mut pieces = 0usize;
        while let Some(piece) = work.pop() {
            if piece.len() <= largest_fan {
                self.fan(&piece, from_corner)?;
                pieces += 1;
                continue;
            }
            if pieces + work.len() + 2 > MAX_PIECES {
                return Err(SplineError::TooLarge(format!(
                    "a piece of {} corners needs more than {MAX_PIECES} pieces",
                    piece.len()
                )));
            }
            let [one, two] = self.cut(&piece)?;
            work.push(two);
            work.push(one);
        }
        Ok(pieces)
    }
}

/// A run's split points placed (module notes, Split points): each run point's run-relative arc,
/// and its vertex where it is on one.
fn place_run(
    loops: &Loops<'_>,
    run: &Run,
    from: usize,
    made: &[Made],
    anchors: &BTreeMap<usize, usize>,
    lands: &mut dyn FnMut(LoopPos) -> SplineResult<Lands>,
) -> SplineResult<Vec<(f64, Option<usize>)>> {
    let vertices = loops.vertices;
    let to = run_end(run, from, anchors);
    let span = loops.span(from, to);
    let total = loops.total(loops.loop_of(from));
    let m = run.points.len().saturating_sub(1);
    let mut fixed: Vec<Option<(f64, Option<usize>)>> = vec![None; m + 1];
    if let Some(f) = fixed.first_mut() {
        *f = Some((0.0, Some(from)));
    }
    if let Some(f) = fixed.last_mut() {
        *f = Some((span.length, Some(to)));
    }
    // split points on a vertex given (the O-grid's first, a ring's fixed ends, seam ends)
    for (i, p) in run.points.iter().enumerate().take(m).skip(1) {
        if let Point::Split(id) = p {
            if let Some(&v) = anchors.get(id) {
                let Some(rv) = span.inside.iter().find(|&&(w, _)| w == v).map(|&(_, x)| x) else {
                    return Err(defect("a split point's vertex off its run"));
                };
                if let Some(slot) = fixed.get_mut(i) {
                    *slot = Some((rv, Some(v)));
                }
            }
        }
    }
    let nominal = |fixed: &[Option<(f64, Option<usize>)>], i: usize| -> f64 {
        if let Some(Some((r, _))) = fixed.get(i) {
            return *r;
        }
        let a = (0..i)
            .rev()
            .find(|&j| matches!(fixed.get(j), Some(Some(_))));
        let b = (i + 1..fixed.len()).find(|&j| matches!(fixed.get(j), Some(Some(_))));
        match (a, b) {
            (Some(a), Some(b)) => {
                let ra = fixed.get(a).copied().flatten().map_or(0.0, |x| x.0);
                let rb = fixed.get(b).copied().flatten().map_or(0.0, |x| x.0);
                ra + (rb - ra) * ((i - a) as f64) / ((b - a) as f64)
            }
            _ => 0.0,
        }
    };
    let index_of = |p: Point, last: bool| -> Option<usize> {
        if last {
            run.points.iter().rposition(|&q| q == p)
        } else {
            run.points.iter().position(|&q| q == p)
        }
    };
    let used = |fixed: &[Option<(f64, Option<usize>)>], v: usize| {
        fixed.iter().flatten().any(|&(_, w)| w == Some(v))
    };
    // reflex vertices, in the order the split points were made
    let mut order: Vec<(usize, usize)> = run
        .points
        .iter()
        .enumerate()
        .filter_map(|(i, p)| match p {
            Point::Split(id) => Some((*id, i)),
            _ => None,
        })
        .collect();
    order.sort_unstable();
    for &(id, i) in &order {
        let Some(mk) = made.get(id) else {
            continue;
        };
        if mk.rule != Rule::Middle || matches!(fixed.get(i), Some(Some(_))) {
            continue;
        }
        let (Some(l), Some(r)) = (index_of(mk.left, false), index_of(mk.right, true)) else {
            continue;
        };
        let (lo, hi) = (nominal(&fixed, l), nominal(&fixed, r));
        // a marked turn first: the unused one nearest the interval's middle, of those that leave no
        // more on either side than split points are still to come there (module notes)
        let middle = lo + (hi - lo) / 2.0;
        let marks: Vec<(usize, f64)> = span
            .inside
            .iter()
            .filter(|&&(v, rv)| {
                vertices.get(v).is_some_and(|x| x.class == Class::Turn)
                    && lo < rv
                    && rv < hi
                    && !used(&fixed, v)
            })
            .copied()
            .collect();
        // every run point between the interval's ends was made after this one, in its halves
        let (before, after) = ((l + 1..i).len(), (i + 1..r).len());
        // (more marks than points: one is left over whichever is taken, and refused by the caller)
        let crowded = marks.len() > before + 1 + after;
        let mut turn: Option<(usize, f64, f64)> = None;
        for (k, &(v, rv)) in marks.iter().enumerate() {
            if !crowded && (k > before || marks.len() > k + 1 + after) {
                continue;
            }
            let off = (rv - middle).abs();
            if turn.is_none_or(|(_, o, _)| off < o) {
                turn = Some((v, off, rv));
            }
        }
        if let Some((v, _, rv)) = turn {
            if let Some(slot) = fixed.get_mut(i) {
                *slot = Some((rv, Some(v)));
            }
            continue;
        }
        let mut best: Option<(usize, f64, f64)> = None;
        for &(v, rv) in &span.inside {
            let Some(x) = vertices.get(v) else {
                continue;
            };
            if x.class != Class::Straight || !(x.turn > 180.0) || !(lo < rv && rv < hi) {
                continue;
            }
            if used(&fixed, v) {
                continue;
            }
            if best.is_none_or(|(_, t, _)| x.turn > t) {
                best = Some((v, x.turn, rv));
            }
        }
        if let (Some((v, _, rv)), Some(slot)) = (best, fixed.get_mut(i)) {
            *slot = Some((rv, Some(v)));
        }
    }
    // the snap, pass after pass while a split point moves
    let l = loops.loop_of(from);
    for _ in 0..=m {
        let mut moved = false;
        for i in 1..m {
            if matches!(fixed.get(i), Some(Some(_))) {
                continue;
            }
            let r = nominal(&fixed, i);
            let mut abs = span.start + r;
            if abs >= total {
                abs -= total;
            }
            let at = loops.place(l, abs);
            let on = if at.at == 0.0 {
                Some(at.edge)
            } else {
                match lands(at)? {
                    Lands::Inside => None,
                    Lands::AtStart => Some(at.edge),
                    Lands::AtEnd => Some(loops.next(at.edge)),
                }
            };
            let Some(v) = on else {
                continue;
            };
            let rv = span.inside.iter().find(|&&(w, _)| w == v).map(|&(_, x)| x);
            let before = (0..i)
                .rev()
                .find_map(|j| fixed.get(j).copied().flatten())
                .map_or(0.0, |x| x.0);
            let after = (i + 1..=m)
                .find_map(|j| fixed.get(j).copied().flatten())
                .map_or(span.length, |x| x.0);
            match rv {
                Some(rv) if before < rv && rv < after && !used(&fixed, v) => {
                    if let Some(slot) = fixed.get_mut(i) {
                        *slot = Some((rv, Some(v)));
                    }
                    moved = true;
                }
                _ => {
                    return Err(SplineError::Unsupported(format!(
                        "the rim's stretch from vertex {from} is too short for its regions: a split point on it falls on vertex {v}, which another point of the layout holds: use fewer spans, or make the short edge there longer or merge it with its neighbour"
                    )));
                }
            }
        }
        if !moved {
            break;
        }
    }
    let mut out = Vec::new();
    for i in 0..=m {
        let r = nominal(&fixed, i);
        let v = fixed.get(i).copied().flatten().and_then(|x| x.1);
        out.push((r, v));
    }
    Ok(out)
}

/// A run's first loop vertex: its corner, or its anchor's vertex (a closed run's).
fn run_start(run: &Run, anchors: &BTreeMap<usize, usize>) -> SplineResult<usize> {
    match run.points.first() {
        Some(Point::Corner(v)) => Ok(*v),
        Some(Point::Split(id)) => anchors
            .get(id)
            .copied()
            .ok_or_else(|| defect("a run starting off a vertex")),
        _ => Err(defect("a run starting off its loop")),
    }
}

/// A run's last loop vertex: its corner, or `from` (a closed run's or a run meeting itself).
fn run_end(run: &Run, from: usize, anchors: &BTreeMap<usize, usize>) -> usize {
    match run.points.last() {
        Some(Point::Corner(v)) => *v,
        Some(Point::Split(id)) => anchors.get(id).copied().unwrap_or(from),
        _ => from,
    }
}

/// The ring's fixed ends on loop `l` (module notes, One hole): its start and its corners, each with
/// its arc-length fraction from the start, along the loop or against it, in that order.
fn ring_fixed(loops: &Loops<'_>, l: usize, start: usize, along: bool) -> Vec<(f64, usize)> {
    let [a, z] = loops.bound(l);
    let total = loops.total(l);
    let mut out: Vec<(f64, usize)> = (a..z)
        .filter(|&v| {
            v == start
                || loops
                    .vertices
                    .get(v)
                    .is_some_and(|x| matches!(x.class, Class::Corner | Class::Turn))
        })
        .map(|v| {
            let d = if along {
                loops.pos(v) - loops.pos(start)
            } else {
                loops.pos(start) - loops.pos(v)
            };
            let d = if d < 0.0 { d + total } else { d };
            (d / total, v)
        })
        .collect();
    out.sort_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
    out
}

/// The fixed ends `fixed` (fractions from the start, the start first) put into `slots` (fractions,
/// slot 0 at 0) in order, the start into slot 0, the sum of `|fraction − slot|` the least (the
/// first such on a tie): each slot's vertex, or none for an extra end.
fn ring_slots(fixed: &[(f64, usize)], slots: &[f64]) -> SplineResult<Vec<Option<usize>>> {
    let (m, k) = (fixed.len(), slots.len());
    if m == 0 || m > k {
        return Err(defect("a ring's fixed ends outnumber its slots"));
    }
    let cost_at = |i: usize, j: usize| {
        let (Some(f), Some(s)) = (fixed.get(i), slots.get(j)) else {
            return f64::INFINITY;
        };
        (f.0 - s).abs()
    };
    // cost[i][j]: the least cost of ends 0..=i with end i in slot j; from[i][j]: end i − 1's slot
    let mut cost = vec![vec![f64::INFINITY; k]; m];
    let mut from = vec![vec![0usize; k]; m];
    if let Some(c) = cost.first_mut().and_then(|r| r.first_mut()) {
        *c = 0.0;
    }
    for i in 1..m {
        let mut best = f64::INFINITY;
        let mut arg = 0usize;
        for j in 1..k {
            let before = cost
                .get(i - 1)
                .and_then(|r| r.get(j - 1))
                .copied()
                .unwrap_or(f64::INFINITY);
            if before < best {
                best = before;
                arg = j - 1;
            }
            if best < f64::INFINITY {
                if let Some(c) = cost.get_mut(i).and_then(|r| r.get_mut(j)) {
                    *c = best + cost_at(i, j);
                }
                if let Some(f) = from.get_mut(i).and_then(|r| r.get_mut(j)) {
                    *f = arg;
                }
            }
        }
    }
    let last = cost.get(m - 1).cloned().unwrap_or_default();
    let mut j = 0usize;
    let mut least = f64::INFINITY;
    for (x, &c) in last.iter().enumerate() {
        if c < least {
            least = c;
            j = x;
        }
    }
    if !least.is_finite() {
        return Err(defect("a ring's fixed ends fit no slots"));
    }
    let mut out = vec![None; k];
    for i in (0..m).rev() {
        if let (Some(slot), Some(f)) = (out.get_mut(j), fixed.get(i)) {
            *slot = Some(f.1);
        }
        j = from.get(i).and_then(|r| r.get(j)).copied().unwrap_or(0);
    }
    Ok(out)
}

/// The ring (module notes, One hole): its regions and its two closed runs.
fn ring(b: &mut Build, loops: &Loops<'_>, seam: &Seam) -> SplineResult<()> {
    let ([o0, _], [h0, _]) = (loops.bound(0), loops.bound(1));
    let (Some(so), Some(sh)) = (seam.ends[0], seam.ends[1]) else {
        return invalid("a ring's start pair leaves an end to the layout");
    };
    let (so, sh) = (o0 + so, h0 + sh);
    let fo = ring_fixed(loops, 0, so, true);
    let fh = ring_fixed(loops, 1, sh, false);
    let k = fo.len().max(fh.len()).max(4);
    if k > MAX_CHARTS {
        return Err(SplineError::TooLarge(format!(
            "the opening needs a ring of {k} regions round its hole; the most is {MAX_CHARTS}: make fewer of its points corners"
        )));
    }
    let slots: Vec<f64> = if fo.len() == k {
        fo.iter().map(|x| x.0).collect()
    } else if fh.len() == k {
        fh.iter().map(|x| x.0).collect()
    } else {
        vec![0.0, 0.25, 0.5, 0.75]
    };
    let (ao, ah) = (ring_slots(&fo, &slots)?, ring_slots(&fh, &slots)?);
    let outer: Vec<Point> = ao.iter().map(|&v| b.end(v)).collect();
    let hole: Vec<Point> = ah.iter().map(|&v| b.end(v)).collect();
    let at = |list: &[Point], j: usize| list.get(j.checked_rem(k).unwrap_or(0)).copied();
    let mut run_o = Vec::new();
    let mut run_h = Vec::new();
    for j in 0..=k {
        run_o.extend(at(&outer, j));
        run_h.extend(at(&hole, k - j));
    }
    b.runs.push(Run {
        points: run_o,
        closed: true,
    });
    b.runs.push(Run {
        points: run_h,
        closed: true,
    });
    for j in 0..k {
        let (Some(oj), Some(on), Some(hn), Some(hj)) = (
            at(&outer, j),
            at(&outer, j + 1),
            at(&hole, j + 1),
            at(&hole, j),
        ) else {
            return Err(defect("a ring region's point"));
        };
        b.regions.push([oj, on, hn, hj]);
    }
    Ok(())
}

/// The pieces (module notes, More holes): their regions and the loops' runs. The fans made and the
/// corners left.
#[allow(clippy::too_many_lines)]
fn pieces(
    b: &mut Build,
    loops: &Loops<'_>,
    seams: &[Seam],
    largest_fan: usize,
) -> SplineResult<(usize, Vec<usize>)> {
    let count = loops.bounds.len();
    let h = count.saturating_sub(1);
    // the seams make one chain O, H, …, O through every hole once
    let mut visited = vec![false; count];
    let mut at = 0usize;
    for (i, s) in seams.iter().enumerate() {
        let [x, y] = s.loops;
        let last = i + 1 == seams.len();
        let fresh = y != 0 && !visited.get(y).copied().unwrap_or(true);
        if x != at || (last && y != 0) || (!last && !fresh) {
            return invalid("seams that are not one chain from the rim through every hole once");
        }
        if let Some(v) = visited.get_mut(y) {
            *v = true;
        }
        at = y;
    }
    if seams.len() != h + 1 {
        return invalid("seams that are not one chain from the rim through every hole once");
    }
    // the seam ends: a split point each, on its vertex (a stop) or placed by count
    let mut ends: Vec<[Point; 2]> = Vec::new();
    let mut taken = BTreeSet::new();
    let mut on_vertex: BTreeMap<Point, usize> = BTreeMap::new();
    for s in seams {
        let mut pair = [Point::Inner(0); 2];
        for ((slot, &l), &e) in pair.iter_mut().zip(&s.loops).zip(&s.ends) {
            let [a, z] = loops.bound(l);
            let v = match e {
                Some(v) if a + v < z => Some(a + v),
                Some(_) => return invalid("a seam end off its loop"),
                None => None,
            };
            if let Some(v) = v {
                if !taken.insert(v) {
                    return invalid("two seam ends at one vertex");
                }
            }
            *slot = b.end(v);
            if let Some(v) = v {
                on_vertex.insert(*slot, v);
            }
        }
        ends.push(pair);
    }
    // each loop's two seam ends: (incoming, outgoing) round piece A
    let end = |i: usize, side: usize| ends.get(i).and_then(|p| p.get(side).copied());
    let mut seam_ends: Vec<[Point; 2]> = vec![[Point::Inner(0); 2]; count];
    for (i, s) in seams.iter().enumerate() {
        let before = if i == 0 { h } else { i - 1 };
        let (Some(inc), Some(out)) = (end(before, 1), end(i, 0)) else {
            return Err(defect("a seam with no ends"));
        };
        if let Some(slot) = seam_ends.get_mut(s.loops[0]) {
            *slot = [inc, out];
        }
    }
    // each loop's runs and its points in loop order
    let mut rings: Vec<Vec<Point>> = Vec::new();
    let mut corners = Vec::new();
    for l in 0..count {
        let [a, z] = loops.bound(l);
        let pair = seam_ends.get(l).copied().unwrap_or([Point::Inner(0); 2]);
        let mine: Vec<usize> = (a..z)
            .filter(|&v| {
                loops
                    .vertices
                    .get(v)
                    .is_some_and(|x| x.class == Class::Corner)
                    && !taken.contains(&v)
            })
            .collect();
        if mine.is_empty() {
            // one closed run, from a seam end on a vertex round to it
            let (anchor, other) = match (on_vertex.get(&pair[0]), on_vertex.get(&pair[1])) {
                (Some(_), _) => (pair[0], pair[1]),
                (None, Some(_)) => (pair[1], pair[0]),
                (None, None) => {
                    return invalid(
                        "a loop with no corner whose seam ends are both left to the layout",
                    );
                }
            };
            b.runs.push(Run {
                points: vec![anchor, other, anchor],
                closed: true,
            });
            rings.push(vec![anchor, other]);
            continue;
        }
        if pair.iter().any(|p| !on_vertex.contains_key(p)) {
            return Err(SplineError::Unsupported(
                "a hole of one edge with a corner of its own cannot take two seams there: split the hole's edge in two, or make its corner straight".into(),
            ));
        }
        // runs between consecutive corners, each holding the seam ends inside it
        let mut ring_points = Vec::new();
        for (ci, &c) in mine.iter().enumerate() {
            let next = mine
                .get(ci + 1)
                .or_else(|| mine.first())
                .copied()
                .unwrap_or(c);
            let span = loops.span(c, next);
            let mut inside: Vec<(f64, Point)> = pair
                .iter()
                .filter_map(|p| {
                    let v = on_vertex.get(p)?;
                    span.inside.iter().find(|x| x.0 == *v).map(|x| (x.1, *p))
                })
                .collect();
            inside.sort_by(|x, y| x.0.total_cmp(&y.0));
            let mut points = vec![Point::Corner(c)];
            points.extend(inside.iter().map(|x| x.1));
            ring_points.extend(points.iter().copied());
            points.push(Point::Corner(next));
            b.runs.push(Run {
                points,
                closed: false,
            });
        }
        corners.extend(mine);
        rings.push(ring_points);
    }
    // the walk along loop `l` from `p` to `q`, as loop sides
    let walk = |l: usize, p: Point, q: Point| -> SplineResult<Vec<PieceSide>> {
        let ring = rings.get(l).map(Vec::as_slice).unwrap_or_default();
        let n = ring.len();
        let (Some(ip), Some(_)) = (
            ring.iter().position(|&x| x == p),
            ring.iter().position(|&x| x == q),
        ) else {
            return Err(defect("a seam end off its loop's points"));
        };
        let mut out = Vec::new();
        let mut t = ip;
        for _ in 0..n {
            let (Some(&x), Some(&y)) = (ring.get(t), ring.get((t + 1).checked_rem(n).unwrap_or(0)))
            else {
                return Err(defect("a loop's points"));
            };
            out.push(PieceSide::Loop(x, y));
            if y == q {
                return Ok(out);
            }
            t = (t + 1).checked_rem(n).unwrap_or(0);
        }
        Err(defect(
            "a walk round a loop that never reaches its seam end",
        ))
    };
    let mids: Vec<Point> = (0..=h).map(|_| b.inner_point()).collect();
    let mid = |i: usize| mids.get(i).copied().unwrap_or(Point::Inner(0));
    // piece A: each loop from its incoming seam's end to its outgoing one's, then that seam
    let mut piece_a = Vec::new();
    for (i, s) in seams.iter().enumerate() {
        let [inc, out] = seam_ends
            .get(s.loops[0])
            .copied()
            .ok_or_else(|| defect("a loop with no seam ends"))?;
        piece_a.extend(walk(s.loops[0], inc, out)?);
        let (Some(x), Some(y)) = (end(i, 0), end(i, 1)) else {
            return Err(defect("a seam with no ends"));
        };
        piece_a.push(PieceSide::Seam(x, mid(i), y));
    }
    // piece B: the other arcs and the seams the other way, from the rim
    let mut piece_b = Vec::new();
    for i in (0..=h).rev() {
        let next = if i == h { 0 } else { i + 1 };
        let l = seams.get(next).map_or(0, |s| s.loops[0]);
        let [inc, out] = seam_ends
            .get(l)
            .copied()
            .ok_or_else(|| defect("a loop with no seam ends"))?;
        piece_b.extend(walk(l, out, inc)?);
        let (Some(x), Some(y)) = (end(i, 1), end(i, 0)) else {
            return Err(defect("a seam with no ends"));
        };
        piece_b.push(PieceSide::Seam(x, mid(i), y));
    }
    let fans = b.lay(piece_a, largest_fan, true)? + b.lay(piece_b, largest_fan, true)?;
    Ok((fans, corners))
}

/// The regions numbered so each closed run's anchor starts its lowest region's side on it (module
/// notes, Closed runs): for each closed run in turn, the first region whose side on the run starts
/// at the anchor in its chart's parameter goes first; the others keep their order.
fn anchors_first(regions: &[[Point; 4]], runs: &[Run]) -> SplineResult<Vec<[Point; 4]>> {
    let mut front: Vec<usize> = Vec::new();
    for run in runs.iter().filter(|r| r.closed) {
        let Some(&a) = run.points.first() else {
            return Err(defect("a closed run with no point"));
        };
        let sides: BTreeSet<(Point, Point)> = run
            .points
            .windows(2)
            .filter_map(|w| match w {
                [x, y] => Some((*x, *y)),
                _ => None,
            })
            .collect();
        let found = regions.iter().position(|q| {
            (0..4).any(|e| {
                let (Some(&x), Some(&y)) = (q.get(e), q.get((e + 1) & 3)) else {
                    return false;
                };
                let start = if e < 2 { x } else { y };
                sides.contains(&(x, y)) && start == a
            })
        });
        let Some(r) = found else {
            return Err(defect("a closed run whose anchor starts no region's side"));
        };
        if !front.contains(&r) {
            front.push(r);
        }
    }
    let mut out: Vec<[Point; 4]> = front
        .iter()
        .filter_map(|&r| regions.get(r).copied())
        .collect();
    out.extend(
        regions
            .iter()
            .enumerate()
            .filter(|(r, _)| !front.contains(r))
            .map(|(_, q)| *q),
    );
    Ok(out)
}

/// The quad layout of one loop (module notes): [`opening_layout`] with no hole.
///
/// # Errors
/// [`opening_layout`]'s.
pub fn quad_layout(
    vertices: &[LoopVertex],
    largest_fan: usize,
    lands: &mut dyn FnMut(LoopPos) -> SplineResult<Lands>,
) -> SplineResult<Layout> {
    opening_layout(&[vertices.to_vec()], &[], largest_fan, lands)
}

/// The quad layout of an opening (module notes): `loops` the rim's vertices and then each hole's,
/// `seams` none for a rim alone, the ring's start pair for one hole, the seams O–H₁, …, `H_h`–O for
/// more; its family by the holes and the corner count, its split points placed, its certificates
/// checked.
///
/// # Errors
/// `Invalid` for malformed input; `Unsupported` for a split point a cut would put on another
/// point's vertex (module notes, Refusals), with a tip; `TooLarge` for a ring past the atlas's
/// charts; `Invalid` naming a defect for a failed certificate; the caller's `lands` errors.
#[allow(clippy::too_many_lines)]
pub fn opening_layout(
    loops: &[Vec<LoopVertex>],
    seams: &[Seam],
    largest_fan: usize,
    lands: &mut dyn FnMut(LoopPos) -> SplineResult<Lands>,
) -> SplineResult<Layout> {
    let count = loops.len();
    if count == 0 || count - 1 > MAX_HOLES {
        return invalid(format!(
            "an opening of {count} loops (a rim and at most {MAX_HOLES} holes)"
        ));
    }
    let n: usize = loops.iter().map(Vec::len).sum();
    if loops.iter().any(Vec::is_empty) || n > MAX_LOOP_VERTICES {
        return invalid(format!(
            "a loop of {n} vertices (1 to {MAX_LOOP_VERTICES}), or a loop of none"
        ));
    }
    if !FANS.contains(&largest_fan) {
        return invalid(format!("a largest fan of {largest_fan} (5 to 16)"));
    }
    let h = count - 1;
    let mut vertices: Vec<LoopVertex> = Vec::new();
    let mut bounds: Vec<[usize; 2]> = Vec::new();
    for l in loops {
        let a = vertices.len();
        vertices.extend(l.iter().copied());
        bounds.push([a, vertices.len()]);
    }
    for (k, v) in vertices.iter().enumerate() {
        if !(v.turn.is_finite() && v.turn > 0.0 && v.turn < 360.0) {
            return invalid(format!("vertex {k}'s turn {} is not in (0°, 360°)", v.turn));
        }
        if !(v.length.is_finite() && v.length > 0.0) {
            return invalid(format!(
                "the loop's arc length from vertex {k} is not finite and positive"
            ));
        }
    }
    // on the pieces, a corner where the opening turns reflex is straight (module notes)
    if h >= 2 {
        for v in &mut vertices {
            if v.class == Class::Corner && v.turn > 180.0 {
                v.class = Class::Straight;
            }
        }
    }
    let wanted = match h {
        0 => 0,
        1 => 1,
        _ => h + 1,
    };
    if seams.len() != wanted
        || seams.iter().any(|s| {
            s.loops.iter().any(|&l| l >= count)
                || s.ends
                    .iter()
                    .zip(s.loops)
                    .any(|(e, l)| e.is_some_and(|v| loops.get(l).is_none_or(|x| v >= x.len())))
        })
    {
        return invalid(format!(
            "{} seams for an opening of {h} holes, or a seam off its loops",
            seams.len()
        ));
    }
    let lp = Loops::new(&vertices, &bounds);
    if lp.totals.iter().any(|t| !(t.is_finite() && *t > 0.0)) {
        return invalid("the loop's length is not finite");
    }
    let mut b = Build {
        made: Vec::new(),
        anchors: BTreeMap::new(),
        inner: 0,
        regions: Vec::new(),
        runs: Vec::new(),
    };
    let (family, corners) = match h {
        0 => single(&mut b, &vertices, largest_fan)?,
        1 => {
            let Some(seam) = seams.first() else {
                return invalid("a ring with no start pair");
            };
            if seam.loops != [0, 1] {
                return invalid("a ring's start pair not on its rim and its hole");
            }
            ring(&mut b, &lp, seam)?;
            (Family::Ring, Vec::new())
        }
        _ => {
            let (fans, corners) = pieces(&mut b, &lp, seams, largest_fan)?;
            (Family::Pieces(fans), corners)
        }
    };
    // place each run's split points
    let mut arc_of: BTreeMap<usize, (usize, f64, Option<usize>)> = BTreeMap::new();
    let mut run_arcs: Vec<Vec<f64>> = Vec::new();
    let mut run_ends: Vec<(usize, usize)> = Vec::new();
    for run in &b.runs {
        let from = run_start(run, &b.anchors)?;
        let placed = place_run(&lp, run, from, &b.made, &b.anchors, lands)?;
        let l = lp.loop_of(from);
        let (start, total) = (lp.pos(from), lp.total(l));
        let mut ra = Vec::new();
        for (p, &(r, v)) in run.points.iter().zip(&placed) {
            ra.push(r);
            if let Point::Split(id) = p {
                let mut abs = start + r;
                if abs >= total {
                    abs -= total;
                }
                let abs = v.map_or(abs, |v| lp.pos(v));
                arc_of.entry(*id).or_insert((l, abs, v));
            }
        }
        run_arcs.push(ra);
        run_ends.push((from, run_end(run, from, &b.anchors)));
    }
    // renumber the split points loop by loop in loop order
    let mut ids: Vec<(usize, f64, usize)> =
        arc_of.iter().map(|(&id, &(l, a, _))| (l, a, id)).collect();
    ids.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)).then(x.2.cmp(&y.2)));
    let mut renumber: BTreeMap<usize, usize> = BTreeMap::new();
    let mut splits = Vec::new();
    for (k, &(l, a, id)) in ids.iter().enumerate() {
        renumber.insert(id, k);
        let vertex = arc_of.get(&id).and_then(|x| x.2);
        let at = match vertex {
            Some(v) => LoopPos { edge: v, at: 0.0 },
            None => lp.place(l, a),
        };
        splits.push(Split { at, vertex, arc: a });
    }
    if renumber.len() != b.made.len() {
        return Err(defect("a split point on no run"));
    }
    let map = |p: Point| -> Point {
        match p {
            Point::Split(id) => Point::Split(renumber.get(&id).copied().unwrap_or(id)),
            q => q,
        }
    };
    let runs: Vec<Run> = b
        .runs
        .iter()
        .map(|r| Run {
            points: r.points.iter().map(|&p| map(p)).collect(),
            closed: r.closed,
        })
        .collect();
    let regions: Vec<[Point; 4]> = b.regions.iter().map(|q| q.map(map)).collect();
    let regions = anchors_first(&regions, &runs)?;
    // the loops' points, loop by loop in loop order
    let mut boundary: Vec<(usize, f64, Point)> = corners
        .iter()
        .map(|&v| (lp.loop_of(v), lp.pos(v), Point::Corner(v)))
        .collect();
    boundary.extend(
        splits
            .iter()
            .enumerate()
            .map(|(k, s)| (lp.loop_of(s.at.edge), s.arc, Point::Split(k))),
    );
    boundary.sort_by(|x, y| x.0.cmp(&y.0).then(x.1.total_cmp(&y.1)));
    let boundary: Vec<Point> = boundary.into_iter().map(|(_, _, p)| p).collect();
    // every marked turn holds a split point (module notes, Marked turns)
    let on_split: BTreeSet<usize> = splits.iter().filter_map(|s| s.vertex).collect();
    if let Some(v) = (0..vertices.len()).find(|&v| {
        vertices.get(v).is_some_and(|x| x.class == Class::Turn) && !on_split.contains(&v)
    }) {
        return Err(SplineError::Unsupported(format!(
            "vertex {v} is marked as a turn of the grid, but the layout has no split point to put there: a rim with no corner turns at four places, a side between two corners at one, and a lens's or a single corner's sides where they fall by count: mark fewer places, or mark a corner where the rim turns"
        )));
    }
    // passed reflex vertices
    let mut passed = Vec::new();
    for (ri, (&(from, to), ra)) in run_ends.iter().zip(&run_arcs).enumerate() {
        for (v, rv) in lp.span(from, to).inside {
            let Some(x) = vertices.get(v) else {
                continue;
            };
            if x.class != Class::Straight || !(x.turn > 180.0) || on_split.contains(&v) {
                continue;
            }
            let side = ra
                .windows(2)
                .position(|w| matches!(w, [a, b] if *a < rv && rv < *b));
            let Some(side) = side else {
                return Err(defect("a passed reflex vertex on no region side"));
            };
            let (a, bb) = (
                ra.get(side).copied().unwrap_or(0.0),
                ra.get(side + 1).copied().unwrap_or(1.0),
            );
            passed.push(Passed {
                vertex: v,
                run: ri,
                side,
                fraction: (rv - a) / (bb - a),
            });
        }
    }
    passed.sort_by_key(|p| p.vertex);
    let inner = valences(&regions, b.inner);
    let layout = Layout {
        family,
        vertices,
        loops: bounds,
        corners,
        splits,
        inner,
        regions,
        boundary,
        runs,
        passed,
    };
    certify(&layout)?;
    Ok(layout)
}

/// The layouts of one loop (module notes, One loop): its family and its corners.
fn single(
    b: &mut Build,
    vertices: &[LoopVertex],
    largest_fan: usize,
) -> SplineResult<(Family, Vec<usize>)> {
    let corners: Vec<usize> = (0..vertices.len())
        .filter(|&k| vertices.get(k).is_some_and(|v| v.class == Class::Corner))
        .collect();
    let c = corners.len();
    let corner = |k: usize| {
        Point::Corner(
            corners
                .get(k.checked_rem(c).unwrap_or(0))
                .copied()
                .unwrap_or(0),
        )
    };
    let family = match c {
        0 => {
            let s0 = Point::Split(0);
            b.made.push(Made {
                left: s0,
                right: s0,
                rule: Rule::Middle,
            });
            let anchor = (0..vertices.len())
                .find(|&k| vertices.get(k).is_some_and(|v| v.class == Class::Turn))
                .unwrap_or(0);
            b.anchors.insert(0, anchor);
            b.runs.push(Run {
                points: vec![s0, s0],
                closed: true,
            });
            let s2 = b.split(s0, s0, Rule::Middle)?;
            let s1 = b.split(s0, s2, Rule::Middle)?;
            let s3 = b.split(s2, s0, Rule::Middle)?;
            let s = [s0, s1, s2, s3];
            let cs = [
                b.inner_point(),
                b.inner_point(),
                b.inner_point(),
                b.inner_point(),
            ];
            for k in 0..4 {
                let next = (k + 1) & 3;
                if let (Some(&a), Some(&bb), Some(&cn), Some(&ck)) =
                    (s.get(k), s.get(next), cs.get(next), cs.get(k))
                {
                    b.regions.push([a, bb, cn, ck]);
                }
            }
            b.regions.push(cs);
            Family::OGrid
        }
        1 => {
            let a = corner(0);
            b.runs.push(Run {
                points: vec![a, a],
                closed: false,
            });
            let mut s = Vec::new();
            let mut left = a;
            for _ in 0..5 {
                let x = b.split(left, a, Rule::Equal)?;
                s.push(x);
                left = x;
            }
            let [x, y, z, w] = [
                b.inner_point(),
                b.inner_point(),
                b.inner_point(),
                b.inner_point(),
            ];
            let at = |k: usize| s.get(k).copied().unwrap_or(a);
            let (s1, s2, s3, s4, s5) = (at(0), at(1), at(2), at(3), at(4));
            b.regions.push([a, s1, x, s5]);
            b.regions.push([s1, s2, y, x]);
            b.regions.push([s2, s3, z, y]);
            b.regions.push([s3, s4, w, z]);
            b.regions.push([s4, s5, x, w]);
            b.regions.push([x, y, z, w]);
            Family::CornerRing
        }
        2 => {
            let (a, bb) = (corner(0), corner(1));
            b.runs.push(Run {
                points: vec![a, bb],
                closed: false,
            });
            b.runs.push(Run {
                points: vec![bb, a],
                closed: false,
            });
            let f1a = b.split(a, bb, Rule::Equal)?;
            let f1b = b.split(f1a, bb, Rule::Equal)?;
            let f2a = b.split(bb, a, Rule::Equal)?;
            let f2b = b.split(f2a, a, Rule::Equal)?;
            let (c1, c2) = (b.inner_point(), b.inner_point());
            b.regions.push([a, f1a, c1, f2b]);
            b.regions.push([f1a, f1b, c2, c1]);
            b.regions.push([f1b, bb, f2a, c2]);
            b.regions.push([f2a, f2b, c1, c2]);
            Family::Lens
        }
        _ => {
            for k in 0..c {
                b.runs.push(Run {
                    points: vec![corner(k), corner(k + 1)],
                    closed: false,
                });
            }
            let whole: Vec<PieceSide> = (0..c)
                .map(|k| PieceSide::Loop(corner(k), corner(k + 1)))
                .collect();
            if c == 4 {
                b.regions.push([corner(0), corner(1), corner(2), corner(3)]);
                Family::OneChart
            } else if c <= largest_fan {
                b.fan(&whole, false)?;
                Family::Fan(c)
            } else {
                Family::Cut(b.lay(whole, largest_fan, false)?)
            }
        }
    };
    Ok((family, corners))
}

impl Layout {
    /// Each vertex's arc length from its loop's first vertex, and each loop's whole length.
    #[must_use]
    pub fn arcs(&self) -> (Vec<f64>, Vec<f64>) {
        let lp = Loops::new(&self.vertices, &self.loops);
        (lp.pos, lp.totals)
    }

    /// The loop vertex `v` is on, by its place in [`Layout::loops`].
    #[must_use]
    pub fn loop_of(&self, v: usize) -> usize {
        self.loops
            .iter()
            .position(|&[a, z]| a <= v && v < z)
            .unwrap_or(0)
    }

    /// The loop a point of the loops is on: a corner's, a split point's.
    #[must_use]
    pub fn loop_of_point(&self, p: Point) -> Option<usize> {
        match p {
            Point::Corner(v) => Some(self.loop_of(v)),
            Point::Split(k) => self.splits.get(k).map(|s| self.loop_of(s.at.edge)),
            Point::Inner(_) => None,
        }
    }

    /// The place on loop `l` at the arc length `abs` from its first vertex, `0 ≤ abs <` its length.
    #[must_use]
    pub fn place(&self, l: usize, abs: f64) -> LoopPos {
        Loops::new(&self.vertices, &self.loops).place(l, abs)
    }

    /// The loops' sides: each pair of consecutive points of a loop ([`Layout::boundary`]), along
    /// it, its last point to its first.
    #[must_use]
    pub fn loop_sides(&self) -> BTreeSet<(Point, Point)> {
        let mut sides = BTreeSet::new();
        let mut start = 0usize;
        while start < self.boundary.len() {
            let l = self
                .boundary
                .get(start)
                .and_then(|&p| self.loop_of_point(p));
            let end = (start..self.boundary.len())
                .find(|&i| self.boundary.get(i).and_then(|&p| self.loop_of_point(p)) != l)
                .unwrap_or(self.boundary.len());
            let group = self.boundary.get(start..end).unwrap_or_default();
            for (i, &a) in group.iter().enumerate() {
                if let Some(&b) = group.get(i + 1).or_else(|| group.first()) {
                    sides.insert((a, b));
                }
            }
            start = end;
        }
        sides
    }
}

/// Each inner point's valence: the regions meeting there.
fn valences(regions: &[[Point; 4]], count: usize) -> Vec<usize> {
    let mut out = vec![0usize; count];
    for q in regions {
        for p in q {
            if let Point::Inner(k) = p {
                if let Some(x) = out.get_mut(*k) {
                    *x += 1;
                }
            }
        }
    }
    out
}

/// The layout's certificates (module notes), on integers.
fn certify(l: &Layout) -> SplineResult<()> {
    let mut meet: BTreeMap<Point, i64> = BTreeMap::new();
    for q in &l.regions {
        for &p in q {
            *meet.entry(p).or_insert(0) += 1;
        }
    }
    // the chart-corner count
    let total: i64 = meet.values().sum();
    if usize::try_from(total).ok() != l.regions.len().checked_mul(4) {
        return Err(defect("the chart-corner count"));
    }
    // r at the loop points, and the index sum
    let mut sum = 0i64;
    for &p in &l.boundary {
        let r = meet.get(&p).copied().unwrap_or(0);
        let want = match p {
            Point::Corner(_) => 1,
            _ => 2,
        };
        if r != want {
            return Err(defect("a loop point's region count"));
        }
        sum += 2 - r;
    }
    for (k, &v) in l.inner.iter().enumerate() {
        let r = meet.get(&Point::Inner(k)).copied().unwrap_or(0);
        if usize::try_from(r).ok() != Some(v) || v < 3 {
            return Err(defect("an inner point's valence"));
        }
        sum += 4 - r;
    }
    let holes = i64::try_from(l.loops.len().saturating_sub(1)).unwrap_or(i64::MAX);
    if Some(sum) != holes.checked_mul(4).map(|x| 4 - x) {
        return Err(defect("the index sum"));
    }
    // (Z) room: no inner point on the loop, and every point of a region is the loop's or inner
    for q in &l.regions {
        for &p in q {
            let ok = match p {
                Point::Inner(k) => k < l.inner.len(),
                _ => l.boundary.contains(&p),
            };
            if !ok {
                return Err(defect("a region's point is neither the loop's nor inner"));
            }
        }
    }
    // pairing: loop sides once along the loop, interior sides twice, opposite ways
    let mut sides: BTreeMap<(Point, Point), usize> = BTreeMap::new();
    for q in &l.regions {
        for e in 0..4 {
            let (Some(&a), Some(&b)) = (q.get(e), q.get((e + 1) & 3)) else {
                return Err(defect("a region side"));
            };
            if a == b {
                return Err(defect("a region side of one point"));
            }
            *sides.entry((a, b)).or_insert(0) += 1;
        }
    }
    let loop_sides = l.loop_sides();
    for (&(a, b), &count) in &sides {
        let back = sides.get(&(b, a)).copied().unwrap_or(0);
        let fine = if loop_sides.contains(&(a, b)) {
            count == 1 && back == 0
        } else {
            count == 1 && back == 1
        };
        if !fine {
            return Err(defect("a region side not paired"));
        }
    }
    if loop_sides.iter().any(|e| !sides.contains_key(e)) {
        return Err(defect("a loop side in no region"));
    }
    // anchors: each closed run's lowest region starts its side on the run at the run's first point
    for run in l.runs.iter().filter(|r| r.closed) {
        let on_run: BTreeSet<(Point, Point)> = run
            .points
            .windows(2)
            .filter_map(|w| match w {
                [x, y] => Some((*x, *y)),
                _ => None,
            })
            .collect();
        let lowest = l.regions.iter().find_map(|q| {
            (0..4).find_map(|e| {
                let (Some(&x), Some(&y)) = (q.get(e), q.get((e + 1) & 3)) else {
                    return None;
                };
                on_run
                    .contains(&(x, y))
                    .then_some(if e < 2 { x } else { y })
            })
        });
        if lowest.is_none() || lowest != run.points.first().copied() {
            return Err(defect(
                "a closed run's anchor is not where its lowest region starts it",
            ));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
