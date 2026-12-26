//! What differs between two sets of lines drawn on paper, such as one view on two states of a
//! drawing's sheet.
//!
//! - A line is where it was when every point of it lies within a tolerance of the other set. So an
//!   edge drawn in two pieces matches the same edge drawn in one: what counts is the ink, not how it
//!   was cut up. Lines and arcs are measured in closed form; other curves through chords that keep
//!   within a tenth of the tolerance of them ([`Seg2Geom::polyline`]).
//! - Lines are counted whole ([`LineChanges`]): pieces that go on from each other in the same style,
//!   along one straight line, round one circle or smoothly along one curve, are one line, however
//!   either set cuts it.
//! - A line of another style in the same place (a visible edge that turned hidden) is told apart
//!   from one that came or went.
//! - A set that moved as a whole is compared after the move is taken out ([`best_aligned`]).
//!
//! The lines are sorted into a grid, so each one only meets its neighbours. What a hostile set may
//! cost is bounded by [`Work`]: past it the answer is [`TooDetailed`], never a long wait.

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cad_values::{Seg2, Vec2};

use crate::aabb2::Aabb2;
use crate::det;
use crate::profile::{ArcMap, Seg2Geom};
use crate::vec_geom::{EPS, Vec2Geom};

/// One piece of a drawn line, and what it looks like: two pieces with the same number are drawn
/// alike (width, dashes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DrawnLine {
    /// Where it runs.
    pub seg: Seg2,
    /// The number of its style.
    pub style: u32,
}

/// The two sets hold more than the work allowed can compare.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooDetailed;

/// The steps a comparison may still take. One step is about a box looked at; measuring a pair of
/// lines takes [`PAIR_STEPS`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Work(u64);

const PAIR_STEPS: u64 = 30;
/// The shortest stretch of a line that counts as away from the other set, in millimetres: below it
/// lies what rounding leaves between two covered stretches.
const SPECK_MM: f64 = 1e-6;
/// The least side of a grid cell, in millimetres.
const LEAST_CELL_MM: f64 = 0.5;
/// The most lines of one shape one line is paired with when a move is looked for.
const MOST_ALIKE: usize = 8;
/// The most moves tried.
const MOST_MOVES: usize = 3;
/// How far from straight on two curves may meet and still be one line: 1 degree.
const STRAIGHT_ON: f64 = PI / 180.0;

impl Work {
    /// `steps` of it.
    pub const fn new(steps: u64) -> Work {
        Work(steps)
    }

    /// The steps left.
    pub const fn left(&self) -> u64 {
        self.0
    }

    /// Takes `steps`, and everything left when they are more than that.
    pub fn spend(&mut self, steps: u64) -> Result<(), TooDetailed> {
        let left = self.0.checked_sub(steps);
        self.0 = left.unwrap_or(0);
        left.map(|_| ()).ok_or(TooDetailed)
    }
}

/// What differs between two sets of lines, counted in whole lines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LineChanges {
    /// Lines of the old set, whole or in part where the new one has none.
    pub removed: usize,
    /// Lines of the new set, whole or in part where the old one has none.
    pub added: usize,
    /// Lines in the same place that are drawn in another style.
    pub restyled: usize,
    /// The box round what only the old set has.
    pub removed_box: Aabb2,
    /// The box round what only the new set has, and what it draws in another style.
    pub added_box: Aabb2,
    /// The length of what only one of the two has.
    pub apart_mm: f64,
}

impl LineChanges {
    /// Whether nothing differs.
    pub fn is_none(&self) -> bool {
        self.removed == 0 && self.added == 0 && self.restyled == 0
    }
}

/// `line` moved by `by`.
pub fn shifted(line: &DrawnLine, by: Vec2) -> DrawnLine {
    DrawnLine {
        seg: line.seg.mapped(|p| p + by, ArcMap::turn(0.0, false)),
        style: line.style,
    }
}

/// The two sets compared where they lie: what `old` and `new` each have further than `tol` from the
/// other.
pub fn line_changes(
    old: &[DrawnLine],
    new: &[DrawnLine],
    tol: f64,
    work: &mut Work,
) -> Result<LineChanges, TooDetailed> {
    let (old_pieces, new_pieces) = (Pieces::of(old, tol, work)?, Pieces::of(new, tol, work)?);
    let count = (old_pieces.list.len() + new_pieces.list.len()).max(1);
    let cell = ((old_pieces.length + new_pieces.length) / count as f64).max(LEAST_CELL_MM);
    let gone = Side::against(old, &old_pieces, &new_pieces, cell, tol, work)?;
    let come = Side::against(new, &new_pieces, &old_pieces, cell, tol, work)?;
    Ok(LineChanges {
        removed: gone.away,
        added: come.away,
        restyled: gone.restyled.max(come.restyled),
        removed_box: gone.away_box,
        added_box: come.away_box.union(&come.restyled_box),
        apart_mm: gone.away_mm + come.away_mm,
    })
}

/// The two sets compared with the move that `old` made as a whole taken out: the move (nothing when
/// it stayed), and what differs once `old` has made it. A move counts only when at least half of the
/// smaller set lies in the other after it, and more than without it.
pub fn best_aligned(
    old: &[DrawnLine],
    new: &[DrawnLine],
    tol: f64,
    work: &mut Work,
) -> Result<(Vec2, LineChanges), TooDetailed> {
    let still = line_changes(old, new, tol, work)?;
    if still.apart_mm <= 0.0 {
        return Ok((Vec2::ZERO, still));
    }
    let length = |lines: &[DrawnLine]| lines.iter().map(|l| l.seg.length()).sum::<f64>();
    let (all, least) = (
        length(old) + length(new),
        length(old).min(length(new)).max(0.0),
    );
    let mut best = (Vec2::ZERO, still);
    for by in likely_moves(old, new, tol, work)? {
        let moved: Vec<DrawnLine> = old.iter().map(|line| shifted(line, by)).collect();
        let changes = line_changes(&moved, new, tol, work)?;
        let shared = (all - changes.apart_mm) / 2.0;
        if shared >= least / 2.0 && changes.apart_mm < best.1.apart_mm - tol {
            best = (by, changes);
        }
    }
    Ok(best)
}

/// Where a run of text stands: its baseline, from its start to its end.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Baseline {
    /// Where the text starts.
    pub start: Vec2,
    /// Where it ends.
    pub end: Vec2,
}

impl Baseline {
    /// The baseline that reaches `reach` from `origin` at `angle`.
    pub fn new(origin: Vec2, angle: f64, reach: f64) -> Baseline {
        Baseline {
            start: origin,
            end: origin + Vec2::from_angle(angle) * reach,
        }
    }

    /// Its middle.
    pub fn middle(&self) -> Vec2 {
        self.start.lerp(self.end, 0.5)
    }

    /// Moved by `by`.
    #[must_use]
    pub fn shifted(&self, by: Vec2) -> Baseline {
        Baseline {
            start: self.start + by,
            end: self.end + by,
        }
    }

    /// How the text moved to `new`: the least of its start's, its middle's and its end's moves, as a
    /// text that grew keeps the one it is aligned by.
    pub fn move_to(&self, new: &Baseline) -> Vec2 {
        [
            new.start - self.start,
            new.middle() - self.middle(),
            new.end - self.end,
        ]
        .into_iter()
        .min_by(|a, b| a.len2().total_cmp(&b.len2()))
        .unwrap_or(Vec2::ZERO)
    }

    /// Whether `new` starts and ends within `tol` of it.
    pub fn is_at(&self, new: &Baseline, tol: f64) -> bool {
        self.start.dist(new.start) <= tol && self.end.dist(new.end) <= tol
    }

    /// How far on from its end `next` starts, when `next` runs on along the same line: at most `most`
    /// from it, either way.
    pub fn gap_to(&self, next: &Baseline, most: f64) -> Option<f64> {
        let along = (self.end - self.start).normalized()?;
        let to = next.start - self.end;
        let gap = to.dot(along);
        let level = |p: Vec2| along.cross(p).abs() <= EPS.max(most * 1e-3);
        (gap.abs() <= most && level(to) && level(next.end - next.start)).then_some(gap)
    }
}

/// Pairs of a point of `old` and one of `new` at most `reach` apart, by place in each: each point in
/// one pair at most, the closest pairs first.
pub fn nearest_pairs(
    old: &[Vec2],
    new: &[Vec2],
    reach: f64,
    work: &mut Work,
) -> Result<Vec<(usize, usize)>, TooDetailed> {
    let cell = reach.max(LEAST_CELL_MM);
    let mut there: HashMap<Cell, Vec<(usize, Vec2)>> = HashMap::new();
    for (at, p) in new.iter().enumerate() {
        there.entry(cell_of(*p, cell)).or_default().push((at, *p));
    }
    let mut close = Vec::new();
    for (at, p) in old.iter().enumerate() {
        for c in around(cell_of(*p, cell)) {
            work.spend(1)?;
            for (other, q) in there.get(&c).into_iter().flatten() {
                work.spend(1)?;
                let apart = p.dist(*q);
                if apart <= reach {
                    close.push((apart, at, *other));
                }
            }
        }
    }
    close.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
    let (mut used, mut taken) = (vec![false; old.len()], vec![false; new.len()]);
    let mut pairs = Vec::new();
    for (_, a, b) in close {
        if let (Some(used), Some(taken)) = (used.get_mut(a), taken.get_mut(b))
            && !*used
            && !*taken
        {
            (*used, *taken) = (true, true);
            pairs.push((a, b));
        }
    }
    Ok(pairs)
}

/// `lines` with the gaps cut into them closed, as a centre line runs on behind the text it is cut
/// for: the straight pieces along one line as one, from the first end to the last, and the arcs of
/// one circle as one arc round all but the widest gap, or as the whole circle when that gap is less
/// than a quarter of it.
pub fn without_gaps(
    lines: &[DrawnLine],
    tol: f64,
    work: &mut Work,
) -> Result<Vec<DrawnLine>, TooDetailed> {
    let mut out: Vec<DrawnLine> = Vec::new();
    for line in lines {
        let mut whole = *line;
        // Each line it goes on from is taken in, and what they make together looked for again.
        let mut at = 0;
        while let Some(other) = out.get(at) {
            work.spend(PAIR_STEPS)?;
            match one_line(other, &whole, tol) {
                Some(both) => {
                    whole.seg = both;
                    out.swap_remove(at);
                    at = 0;
                }
                None => at += 1,
            }
        }
        out.push(whole);
    }
    for line in &mut out {
        if let Seg2::Arc { sweep, .. } = &mut line.seg
            && TAU - sweep.abs() < FRAC_PI_2
        {
            *sweep = TAU;
        }
    }
    Ok(out)
}

/// The one line or arc that `a` and `b`, drawn alike, are pieces of, with what is between them.
fn one_line(a: &DrawnLine, b: &DrawnLine, tol: f64) -> Option<Seg2> {
    if a.style != b.style {
        return None;
    }
    match (a.seg, b.seg) {
        (Seg2::Line { a: p, b: q }, Seg2::Line { a: r, b: s }) => {
            let ends = [p, q, r, s];
            let (long, from) = if p.dist(q) >= r.dist(s) {
                (q - p, p)
            } else {
                (s - r, r)
            };
            let along = long.normalized()?;
            if ends.iter().any(|end| along.cross(*end - from).abs() > tol) {
                return None;
            }
            let by = |p: &&Vec2, q: &&Vec2| along.dot(**p).total_cmp(&along.dot(**q));
            Some(Seg2::Line {
                a: *ends.iter().min_by(by)?,
                b: *ends.iter().max_by(by)?,
            })
        }
        (
            Seg2::Arc {
                center,
                radius,
                start,
                sweep,
            },
            Seg2::Arc {
                center: other,
                radius: other_radius,
                start: from,
                sweep: turn,
            },
        ) if center.dist(other) <= tol && (radius - other_radius).abs() <= tol => {
            // Both turning anticlockwise, the second one's start and end counted from the first's.
            let (start, sweep) = (start + sweep.min(0.0), sweep.abs());
            let (from, turn) = (from + turn.min(0.0), turn.abs());
            let ahead = (from - start).rem_euclid(TAU);
            // Round from the first on to the second's end, or from the second on to the first's.
            let on = sweep.max(ahead + turn);
            let back = turn.max(TAU - ahead + sweep);
            let (start, sweep) = if on <= back {
                (start, on)
            } else {
                (from, back)
            };
            Some(Seg2::Arc {
                center,
                radius,
                start,
                sweep: sweep.min(TAU),
            })
        }
        _ => None,
    }
}

/// A straight piece or an arc of a set: a line of it, or one chord of a line that is another curve.
struct Piece {
    seg: Seg2,
    /// The box round it, grown by the tolerance: what is outside isn't within that of it.
    near: Aabb2,
    /// The place of its line in the set.
    line: usize,
    style: u32,
}

/// The pieces of one set.
struct Pieces {
    list: Vec<Piece>,
    length: f64,
}

impl Pieces {
    fn of(lines: &[DrawnLine], tol: f64, work: &mut Work) -> Result<Pieces, TooDetailed> {
        let mut list = Vec::with_capacity(lines.len());
        for (line, DrawnLine { seg, style }) in lines.iter().enumerate() {
            let piece = |seg: Seg2| Piece {
                near: seg.bounds().inflated(tol + EPS),
                seg,
                line,
                style: *style,
            };
            work.spend(1)?;
            if matches!(seg, Seg2::Line { .. } | Seg2::Arc { .. }) {
                list.push(piece(*seg));
                continue;
            }
            let points = seg.polyline(tol / 10.0);
            work.spend(points.len() as u64)?;
            let chords = points.iter().zip(points.iter().skip(1));
            list.extend(chords.map(|(a, b)| piece(Seg2::Line { a: *a, b: *b })));
        }
        let length = list.iter().map(|piece| piece.seg.length()).sum();
        Ok(Pieces { list, length })
    }
}

/// The boxes round `seg` cut into parts of at most `cell`.
fn boxes(seg: &Seg2, cell: f64) -> impl Iterator<Item = Aabb2> + use<> {
    let (seg, length) = (*seg, seg.length());
    let n = (length / cell).ceil().clamp(1.0, 1e7) as usize;
    let step = length / n as f64;
    // An arc's part bulges past its chord by at most the square of its length over 8 radii.
    let bulge = match seg {
        Seg2::Arc { radius, .. } if radius > 0.0 => step * step / (8.0 * radius),
        _ => 0.0,
    };
    (0..n).map(move |k| {
        let mut b = Aabb2::EMPTY;
        b.add(seg.point_at(k as f64 / n as f64));
        b.add(seg.point_at((k + 1) as f64 / n as f64));
        b.inflated(bulge)
    })
}

/// The cells of side `cell` that `b` touches.
fn cells(b: &Aabb2, cell: f64) -> impl Iterator<Item = Cell> + use<> {
    let (low, high) = (cell_of(b.min, cell), cell_of(b.max, cell));
    (low.0..=high.0).flat_map(move |i| (low.1..=high.1).map(move |j| (i, j)))
}

type Cell = (i64, i64);

/// The cell of side `cell` that holds `p`.
fn cell_of(p: Vec2, cell: f64) -> Cell {
    ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64)
}

/// The cells round `c`, itself among them: what is within a cell's side of a point in it.
fn around(c: Cell) -> impl Iterator<Item = Cell> {
    (-1..=1)
        .flat_map(move |i| (-1..=1).map(move |j| (c.0.saturating_add(i), c.1.saturating_add(j))))
}

/// The pieces of one set, by place in it, under the cells they pass through, in order of cell.
struct Grid(Vec<(Cell, usize)>);

impl Grid {
    fn of(pieces: &Pieces, cell: f64, work: &mut Work) -> Result<Grid, TooDetailed> {
        let mut entries = Vec::with_capacity(pieces.list.len().saturating_mul(2));
        for (at, piece) in pieces.list.iter().enumerate() {
            for c in boxes(&piece.seg, cell).flat_map(|b| cells(&b, cell)) {
                work.spend(1)?;
                entries.push((c, at));
            }
        }
        entries.sort_unstable();
        entries.dedup();
        Ok(Grid(entries))
    }

    fn in_cell(&self, cell: Cell) -> impl Iterator<Item = usize> + '_ {
        let from = self.0.partition_point(|(c, _)| *c < cell);
        let rest = self.0.get(from..).unwrap_or_default();
        rest.iter()
            .take_while(move |(c, _)| *c == cell)
            .map(|(_, at)| *at)
    }
}

/// What a line of one set came to, against the other set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Found {
    Same,
    Restyled,
    Away,
}

/// One set measured against the other: its lines away from the other's, those only drawn in another
/// style there, the boxes round both, and the length of what is away.
struct Side {
    away: usize,
    restyled: usize,
    away_box: Aabb2,
    restyled_box: Aabb2,
    away_mm: f64,
}

impl Side {
    fn against(
        lines: &[DrawnLine],
        pieces: &Pieces,
        others: &Pieces,
        cell: f64,
        tol: f64,
        work: &mut Work,
    ) -> Result<Side, TooDetailed> {
        let grid = Grid::of(others, cell, work)?;
        let mut side = Side {
            away: 0,
            restyled: 0,
            away_box: Aabb2::EMPTY,
            restyled_box: Aabb2::EMPTY,
            away_mm: 0.0,
        };
        let mut found = vec![Found::Same; lines.len()];
        // Which piece last met each piece of the other set, so it is met once.
        let mut met = vec![usize::MAX; others.list.len()];
        for (at, piece) in pieces.list.iter().enumerate() {
            let (mut near, bounds) = (Vec::new(), piece.seg.bounds());
            for c in boxes(&piece.seg, cell).flat_map(|b| cells(&b.inflated(tol), cell)) {
                work.spend(1)?;
                for other in grid.in_cell(c) {
                    work.spend(1)?;
                    if let (Some(last), Some(there)) = (met.get_mut(other), others.list.get(other))
                        && *last != at
                    {
                        *last = at;
                        if there.near.meets(&bounds) {
                            near.push(there);
                        }
                    }
                }
            }
            let alike = near.iter().filter(|other| other.style == piece.style);
            let unlike = bare(&piece.seg, alike.map(|other| &other.seg), tol, work)?;
            if unlike.is_empty() {
                continue;
            }
            let away = bare(&piece.seg, near.iter().map(|other| &other.seg), tol, work)?;
            let (is, stretches, all) = if away.is_empty() {
                (Found::Restyled, &unlike, &mut side.restyled_box)
            } else {
                (Found::Away, &away, &mut side.away_box)
            };
            for (from, to) in stretches {
                *all = all.union(&stretch(&piece.seg, *from, *to).bounds());
            }
            side.away_mm +=
                away.iter().map(|(from, to)| to - from).sum::<f64>() * piece.seg.length();
            if let Some(slot) = found.get_mut(piece.line) {
                *slot = is.max(*slot);
            }
        }
        for whole in whole_lines(lines, tol, work)? {
            match whole.iter().filter_map(|line| found.get(*line)).max() {
                Some(Found::Away) => side.away += 1,
                Some(Found::Restyled) => side.restyled += 1,
                _ => {}
            }
        }
        Ok(side)
    }
}

/// The part of `seg` from parameter `from` to `to`.
fn stretch(seg: &Seg2, from: f64, to: f64) -> Seg2 {
    if from <= 0.0 && to >= 1.0 {
        *seg
    } else {
        seg.part(from, to)
    }
}

/// The stretches of `seg`, by parameter, that lie further than `tol` from every one of `others`:
/// none when all of it is within `tol` of them. `seg` and `others` are straight or arcs.
fn bare<'a>(
    seg: &Seg2,
    others: impl Iterator<Item = &'a Seg2>,
    tol: f64,
    work: &mut Work,
) -> Result<Vec<(f64, f64)>, TooDetailed> {
    let mut covered: Vec<(f64, f64)> = Vec::new();
    for other in others {
        work.spend(PAIR_STEPS)?;
        if other == seg {
            return Ok(Vec::new());
        }
        covered.extend(spans_along(seg, other, tol));
        if covered.last() == Some(&(0.0, 1.0)) {
            return Ok(Vec::new());
        }
    }
    covered.sort_by(|a, b| a.0.total_cmp(&b.0));
    let length = seg.length();
    let mut open = Vec::new();
    let mut at = 0.0_f64;
    for (from, to) in covered.into_iter().chain([(1.0, 1.0)]) {
        // A dot, with no length, is one stretch when nothing lies on it.
        if (from - at) * length > SPECK_MM || (from - at) >= 1.0 {
            open.push((at, from));
        }
        at = at.max(to);
    }
    Ok(open)
}

/// The stretches of `seg` within `tol` of `other`, by parameter, in order: `seg` can only come into
/// or leave that band where it crosses the band's outline, so it is cut there and each piece is
/// asked by its middle.
fn spans_along(seg: &Seg2, other: &Seg2, tol: f64) -> Vec<(f64, f64)> {
    let mut cuts = vec![0.0, 1.0];
    let mut round = |centre: Vec2, radius: f64| cuts.extend(meets_circle(seg, centre, radius));
    round(other.start(), tol);
    round(other.end(), tol);
    match *other {
        Seg2::Arc { center, radius, .. } => {
            round(center, radius + tol);
            round(center, radius - tol);
        }
        _ => {
            if let Some(across) = (other.end() - other.start())
                .normalized()
                .map(Vec2Geom::perp)
            {
                let level = across.dot(other.start());
                cuts.extend(meets_line(seg, across, level + tol));
                cuts.extend(meets_line(seg, across, level - tol));
            }
        }
    }
    cuts.retain(|t| (0.0..=1.0).contains(t));
    cuts.sort_by(f64::total_cmp);
    let mut spans: Vec<(f64, f64)> = Vec::new();
    for (from, to) in cuts.iter().zip(cuts.iter().skip(1)) {
        if to <= from || other.distance_to(seg.point_at((from + to) / 2.0)) > tol + EPS {
            continue;
        }
        match spans.last_mut() {
            Some(last) if last.1 >= *from => last.1 = *to,
            _ => spans.push((*from, *to)),
        }
    }
    spans
}

/// Where `seg`, straight or an arc, crosses the circle of `radius` round `centre`, by parameter,
/// parameters past its ends among them.
fn meets_circle(seg: &Seg2, centre: Vec2, radius: f64) -> Vec<f64> {
    if radius <= 0.0 {
        return Vec::new();
    }
    if let Seg2::Arc {
        center,
        radius: own,
        ..
    } = *seg
    {
        let to = centre - center;
        let apart = to.len();
        if apart <= 0.0 {
            return Vec::new();
        }
        let cos = (apart * apart + own * own - radius * radius) / (2.0 * apart * own);
        return at_angles(seg, to.angle(), cos);
    }
    let (from, along) = (seg.start() - centre, seg.end() - seg.start());
    let (a, b) = (along.len2(), from.dot(along));
    let root = b * b - a * (from.len2() - radius * radius);
    if a <= 0.0 || root < 0.0 {
        return Vec::new();
    }
    vec![(-b - root.sqrt()) / a, (-b + root.sqrt()) / a]
}

/// Where `seg`, straight or an arc, crosses the line of the points `level` along the unit `across`,
/// by parameter, parameters past its ends among them.
fn meets_line(seg: &Seg2, across: Vec2, level: f64) -> Vec<f64> {
    if let Seg2::Arc { center, radius, .. } = *seg {
        return at_angles(seg, across.angle(), (level - across.dot(center)) / radius);
    }
    let (from, to) = (across.dot(seg.start()), across.dot(seg.end()));
    if from == to {
        return Vec::new();
    }
    vec![(level - from) / (to - from)]
}

/// The parameters of the arc `seg` at the two angles whose cosine from `angle` is `cos`, those it
/// passes.
fn at_angles(seg: &Seg2, angle: f64, cos: f64) -> Vec<f64> {
    let Seg2::Arc { start, sweep, .. } = *seg else {
        return Vec::new();
    };
    if !(-1.0..=1.0).contains(&cos) || sweep == 0.0 {
        return Vec::new();
    }
    let half = det::acos(cos);
    let turned = |at: f64| (at - start) * sweep.signum();
    [angle - half, angle + half]
        .map(|at| turned(at).rem_euclid(TAU) / sweep.abs())
        .to_vec()
}

/// Which kind of curve a line is, as far as going on from another matters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Family {
    Straight,
    Round,
    Free,
}

fn family(seg: &Seg2) -> Family {
    match seg {
        Seg2::Line { .. } => Family::Straight,
        Seg2::Arc { .. } => Family::Round,
        _ => Family::Free,
    }
}

/// Whether `b` goes on from `a` where they meet, as one line, `a_out` and `b_out` their directions
/// away from there.
fn goes_on(a: &DrawnLine, b: &DrawnLine, a_out: Vec2, b_out: Vec2, tol: f64) -> bool {
    if a.style != b.style || a_out.dot(b_out) >= 0.0 {
        return false;
    }
    match (a.seg, b.seg) {
        (Seg2::Line { a: p, b: q }, Seg2::Line { a: r, b: s }) => {
            // The far ends of both, and the meeting point, on one line.
            let (longer, ends) = if p.dist(q) >= r.dist(s) {
                ((p, q), [r, s])
            } else {
                ((r, s), [p, q])
            };
            let Some(across) = (longer.1 - longer.0).normalized().map(Vec2Geom::perp) else {
                return false;
            };
            ends.iter()
                .all(|end| across.dot(*end - longer.0).abs() <= tol)
        }
        (
            Seg2::Arc { center, radius, .. },
            Seg2::Arc {
                center: other,
                radius: other_radius,
                ..
            },
        ) => center.dist(other) <= tol && (radius - other_radius).abs() <= tol,
        (a, b) => {
            family(&a) == Family::Free
                && family(&b) == Family::Free
                && a_out.angle_between(-b_out) <= STRAIGHT_ON
        }
    }
}

/// The first line of the group `at` is in, by `of`, each line's one nearer to it: the way there is
/// shortened as it is read.
fn first(of: &mut [usize], mut at: usize) -> usize {
    while let Some(up) = of.get(at).copied().filter(|up| *up != at) {
        let above = of.get(up).copied().unwrap_or(up);
        if let Some(slot) = of.get_mut(at) {
            *slot = above;
        }
        at = above;
    }
    at
}

/// `lines` by the whole lines they are pieces of, by place in `lines`.
fn whole_lines(
    lines: &[DrawnLine],
    tol: f64,
    work: &mut Work,
) -> Result<Vec<Vec<usize>>, TooDetailed> {
    // Each line's group, by the first of it: joined as in a union-find.
    let mut of: Vec<usize> = (0..lines.len()).collect();
    // Both ends of every line: where, the line, and its direction away from there.
    let cell = (2.0 * tol).max(1e-3);
    let mut ends: HashMap<Cell, Vec<(usize, Vec2, Vec2)>> = HashMap::new();
    for (at, line) in lines.iter().enumerate() {
        for (p, out) in [
            (line.seg.start(), line.seg.start_tangent()),
            (line.seg.end(), -line.seg.end_tangent()),
        ] {
            for c in around(cell_of(p, cell)) {
                for (other, q, other_out) in ends.get(&c).into_iter().flatten() {
                    work.spend(PAIR_STEPS)?;
                    let Some(there) = lines.get(*other).filter(|_| *other != at) else {
                        continue;
                    };
                    if p.dist(*q) <= tol && goes_on(line, there, out, *other_out, tol) {
                        let (a, b) = (first(&mut of, at), first(&mut of, *other));
                        if let Some(slot) = of.get_mut(a.max(b)) {
                            *slot = a.min(b);
                        }
                    }
                }
            }
            ends.entry(cell_of(p, cell)).or_default().push((at, p, out));
        }
    }
    let mut groups: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for at in 0..lines.len() {
        groups.entry(first(&mut of, at)).or_default().push(at);
    }
    Ok(groups.into_values().collect())
}

/// What a line is found again by where its set moved.
struct Shape {
    style: u32,
    family: Family,
    /// Its size as a point, the same whichever way it runs and however it is cut up.
    size: Vec2,
    /// Where it is.
    at: Vec2,
    length: f64,
}

impl Shape {
    /// The shape of the one line `pieces` make up; none without a piece.
    fn of<'a>(pieces: impl Iterator<Item = &'a DrawnLine> + Clone, tol: f64) -> Option<Shape> {
        let longest = pieces
            .clone()
            .max_by(|a, b| a.seg.length().total_cmp(&b.seg.length()))?;
        let length = pieces.clone().map(|piece| piece.seg.length()).sum::<f64>();
        let (size, at) = match longest.seg {
            Seg2::Line { a, b } => {
                // From the first end to the last along it.
                let along = (b - a).normalized().unwrap_or(Vec2::ZERO);
                let ends = pieces.flat_map(|piece| [piece.seg.start(), piece.seg.end()]);
                let by = |p: &Vec2, q: &Vec2| along.dot(*p).total_cmp(&along.dot(*q));
                let (from, to) = (ends.clone().min_by(by)?, ends.max_by(by)?);
                let d = to - from;
                let back = d.x < -tol || (d.x <= tol && d.y < 0.0);
                (if back { -d } else { d }, from.lerp(to, 0.5))
            }
            Seg2::Arc { center, radius, .. } => {
                (Vec2::new(radius, length.min(TAU * radius)), center)
            }
            _ => {
                let all = pieces.fold(Aabb2::EMPTY, |all, piece| all.union(&piece.seg.bounds()));
                (all.size(), all.center())
            }
        };
        Some(Shape {
            style: longest.style,
            family: family(&longest.seg),
            size,
            at,
            length,
        })
    }

    /// The shape of each of `lines`, and of each whole line that is cut into several of them.
    fn all(lines: &[DrawnLine], tol: f64, work: &mut Work) -> Result<Vec<Shape>, TooDetailed> {
        let mut out = Vec::with_capacity(lines.len());
        for whole in whole_lines(lines, tol, work)? {
            let pieces = whole.iter().filter_map(|at| lines.get(*at));
            let single = |piece| Shape::of(std::iter::once(piece), tol);
            out.extend(pieces.clone().filter_map(single));
            if whole.len() > 1 {
                out.extend(Shape::of(pieces, tol));
            }
        }
        Ok(out)
    }
}

/// The moves that would bring lines of `old` onto lines of `new` of the same shape, the one that
/// moves the greatest length first, at most [`MOST_MOVES`]. Every pair of lines alike in style, kind
/// and size says how far one is from the other: a set that moved as a whole says one move for all.
/// Whole lines are paired as well as their pieces, as the two sets can be cut up differently.
fn likely_moves(
    old: &[DrawnLine],
    new: &[DrawnLine],
    tol: f64,
    work: &mut Work,
) -> Result<Vec<Vec2>, TooDetailed> {
    let cell = 4.0 * tol;
    let mut alike: HashMap<(u32, Family, Cell), Vec<(Vec2, Vec2)>> = HashMap::new();
    for line in Shape::all(old, tol, work)? {
        let key = (line.style, line.family, cell_of(line.size, cell));
        alike.entry(key).or_default().push((line.size, line.at));
    }
    let mut votes: BTreeMap<Cell, (f64, Vec2)> = BTreeMap::new();
    for line in Shape::all(new, tol, work)? {
        let Shape {
            size, at, length, ..
        } = line;
        let mut pairs = 0;
        for c in around(cell_of(size, cell)) {
            work.spend(1)?;
            let there = alike.get(&(line.style, line.family, c));
            for (other, from) in there.into_iter().flatten() {
                if pairs >= MOST_ALIKE {
                    break;
                }
                work.spend(1)?;
                if other.dist(size) <= 2.0 * tol && at.dist(*from) > tol {
                    pairs += 1;
                    let vote = votes
                        .entry(cell_of(at - *from, cell))
                        .or_insert((0.0, Vec2::ZERO));
                    vote.0 += length;
                    vote.1 += (at - *from) * length;
                }
            }
        }
    }
    let mut moves: Vec<(f64, Vec2)> = votes
        .into_values()
        .filter(|(weight, _)| *weight > 0.0)
        .collect();
    // Of two as heavy, the shorter move.
    let to = |(weight, sum): &(f64, Vec2)| *sum * (1.0 / weight);
    moves.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then(to(a).len2().total_cmp(&to(b).len2()))
    });
    Ok(moves.iter().take(MOST_MOVES).map(to).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOL: f64 = 0.02;

    fn work() -> Work {
        Work::new(10_000_000)
    }

    fn line(a: (f64, f64), b: (f64, f64)) -> DrawnLine {
        let seg = Seg2::Line {
            a: Vec2::new(a.0, a.1),
            b: Vec2::new(b.0, b.1),
        };
        DrawnLine { seg, style: 0 }
    }

    fn arc(centre: (f64, f64), radius: f64, start: f64, sweep: f64) -> DrawnLine {
        let center = Vec2::new(centre.0, centre.1);
        let seg = Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        };
        DrawnLine { seg, style: 0 }
    }

    /// A rectangle from the origin with a circle in it, in four quarters.
    fn plate(width: f64, height: f64, hole: f64) -> Vec<DrawnLine> {
        let (w, h) = (width, height);
        let mut out = vec![
            line((0.0, 0.0), (w, 0.0)),
            line((w, 0.0), (w, h)),
            line((w, h), (0.0, h)),
            line((0.0, h), (0.0, 0.0)),
        ];
        out.extend((0..4).map(|k| arc((10.0, 10.0), hole, f64::from(k) * PI / 2.0, PI / 2.0)));
        out
    }

    fn counts(old: &[DrawnLine], new: &[DrawnLine]) -> (usize, usize, usize) {
        let c = line_changes(old, new, TOL, &mut work()).unwrap();
        // The other way round, what was removed was added.
        let back = line_changes(new, old, TOL, &mut work()).unwrap();
        assert_eq!(
            (back.removed, back.added, back.restyled),
            (c.added, c.removed, c.restyled)
        );
        assert!((back.apart_mm - c.apart_mm).abs() < 1e-9);
        (c.removed, c.added, c.restyled)
    }

    #[test]
    fn a_line_cut_up_another_way_is_where_it_was() {
        let one = [line((0.0, 0.0), (60.0, 0.0))];
        let two = [
            line((60.0, 0.0), (25.0, 0.0)),
            line((0.0, 0.0), (25.0, 0.0)),
        ];
        assert_eq!(counts(&one, &two), (0, 0, 0));
        // A whole circle from another start, its other half in two overlapping arcs the other way.
        let whole = [arc((5.0, 5.0), 3.0, 0.4, TAU)];
        let parts = [
            arc((5.0, 5.0), 3.0, 0.0, PI),
            arc((5.0, 5.0), 3.0, TAU, -2.0),
            arc((5.0, 5.0), 3.0, PI, 2.0),
        ];
        assert_eq!(counts(&whole, &parts), (0, 0, 0));
        // A cubic and its two parts, one of them backwards.
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let seg = Seg2::Cubic {
            p0: p(0.0, 0.0),
            p1: p(10.0, 20.0),
            p2: p(30.0, -20.0),
            p3: p(40.0, 5.0),
        };
        let (a, b) = seg.split_at(0.3);
        let free = |seg| DrawnLine { seg, style: 0 };
        assert_eq!(
            counts(&[free(seg)], &[free(b.reversed()), free(a)]),
            (0, 0, 0)
        );
        let moved = Seg2::Cubic {
            p0: p(0.0, 0.0),
            p1: p(10.0, 21.0),
            p2: p(30.0, -20.0),
            p3: p(40.0, 5.0),
        };
        assert_eq!(counts(&[free(a), free(b)], &[free(moved)]), (1, 1, 0));
    }

    #[test]
    fn a_line_counts_as_moved_past_the_tolerance_only() {
        let base = [line((0.0, 0.0), (60.0, 0.0))];
        assert_eq!(
            counts(&base, &[line((0.0, 0.019), (60.0, 0.019))]),
            (0, 0, 0)
        );
        assert_eq!(
            counts(&base, &[line((0.0, 0.021), (60.0, 0.021))]),
            (1, 1, 0)
        );
        // Longer by 0.01 is within it, by 1 is not: only the longer one has something of its own.
        assert_eq!(counts(&base, &[line((0.0, 0.0), (60.01, 0.0))]), (0, 0, 0));
        assert_eq!(counts(&base, &[line((0.0, 0.0), (61.0, 0.0))]), (0, 1, 0));
        // Crossed by others, which hide 0.04 mm of it each, it is still one line.
        let crossed: Vec<DrawnLine> = (1..6)
            .map(|k| line((f64::from(k) * 10.0, -5.0), (f64::from(k) * 10.0, 5.0)))
            .collect();
        assert_eq!(counts(&base, &crossed), (1, 5, 0));
    }

    /// 60 mm wide, then 70: the right edge went and came, the top and the bottom each have 10 mm
    /// more. A line that meets another square to it lies on it for its last 0.02 mm. So 39.96 mm of
    /// the old right edge are gone, and 40 + 2 x 9.98 mm are new.
    #[test]
    fn a_wider_plate_has_a_new_side_and_two_longer_ones() {
        let c = line_changes(
            &plate(60.0, 40.0, 3.0),
            &plate(70.0, 40.0, 3.0),
            TOL,
            &mut work(),
        )
        .unwrap();
        assert_eq!((c.removed, c.added, c.restyled), (1, 3, 0));
        assert!(
            (c.apart_mm - (39.96 + 40.0 + 2.0 * 9.98)).abs() < 1e-6,
            "{}",
            c.apart_mm
        );
        assert!(
            (c.removed_box.min.x - 60.0).abs() < 1e-9 && (c.added_box.max.x - 70.0).abs() < 1e-9
        );
    }

    #[test]
    fn a_circle_in_quarters_is_one_line() {
        assert_eq!(
            counts(&plate(60.0, 40.0, 3.0), &plate(60.0, 40.0, 4.0)),
            (1, 1, 0)
        );
        let c = line_changes(
            &plate(60.0, 40.0, 3.0),
            &plate(60.0, 40.0, 4.0),
            TOL,
            &mut work(),
        )
        .unwrap();
        assert!(
            (c.apart_mm - (3.0 + 4.0) * TAU).abs() < 1e-6,
            "{}",
            c.apart_mm
        );
        assert!(
            (c.added_box.min.x - 6.0).abs() < 1e-9 && (c.removed_box.max.y - 13.0).abs() < 1e-9
        );
    }

    #[test]
    fn a_line_that_turned_hidden_is_told_apart_from_one_that_went() {
        let old = plate(60.0, 40.0, 3.0);
        let hidden: Vec<DrawnLine> = old
            .iter()
            .map(|l| DrawnLine {
                style: u32::from(matches!(l.seg, Seg2::Arc { .. })),
                ..*l
            })
            .collect();
        assert_eq!(counts(&old, &hidden), (0, 0, 1));
        let c = line_changes(&old, &hidden, TOL, &mut work()).unwrap();
        assert!(
            c.apart_mm == 0.0
                && c.removed_box.is_empty()
                && (c.added_box.size().x - 6.0).abs() < 1e-9
        );
    }

    #[test]
    fn a_set_that_moved_is_compared_after_its_move() {
        let by = Vec2::new(20.0, -5.0);
        let moved =
            |lines: Vec<DrawnLine>| lines.iter().map(|l| shifted(l, by)).collect::<Vec<_>>();
        let old = plate(60.0, 40.0, 3.0);
        let (at, c) = best_aligned(&old, &moved(plate(60.0, 40.0, 3.0)), TOL, &mut work()).unwrap();
        assert!(at.dist(by) < 1e-9 && c.is_none(), "{at:?} {c:?}");
        let (at, c) = best_aligned(&old, &moved(plate(60.0, 40.0, 4.0)), TOL, &mut work()).unwrap();
        assert!(at.dist(by) < 1e-9, "{at:?}");
        assert_eq!((c.removed, c.added, c.restyled), (1, 1, 0));
        // What stayed isn't moved by a line of it that went elsewhere.
        let (at, c) = best_aligned(&old, &plate(60.0, 40.0, 4.0), TOL, &mut work()).unwrap();
        assert_eq!((at, c.removed, c.added), (Vec2::ZERO, 1, 1));
        // Hatching that lost its first line has not moved on by one.
        let hatch: Vec<DrawnLine> = (0..40)
            .map(|k| line((f64::from(k) * 2.0, 0.0), (f64::from(k) * 2.0 + 10.0, 10.0)))
            .collect();
        let (at, c) = best_aligned(&hatch, &hatch[1..], TOL, &mut work()).unwrap();
        assert_eq!((at, c.removed, c.added), (Vec2::ZERO, 1, 0));
    }

    /// A rectangle 60 x 40 with a hole and a free curve in it, moved, its lines cut up on one side
    /// only: one edge, and then every line, so that no piece is as long as what it was.
    #[test]
    fn a_set_that_moved_is_found_however_its_lines_are_cut() {
        let by = Vec2::new(20.0, -5.0);
        let p = |x: f64, y: f64| Vec2::new(x, y);
        let free = Seg2::Cubic {
            p0: p(20.0, 20.0),
            p1: p(30.0, 40.0),
            p2: p(40.0, 0.0),
            p3: p(50.0, 25.0),
        };
        let rectangle = &plate(60.0, 40.0, 3.0)[..4];
        let whole = [
            rectangle,
            &[
                arc((10.0, 10.0), 3.0, 0.0, TAU),
                DrawnLine {
                    seg: free,
                    style: 0,
                },
            ],
        ]
        .concat();
        // Each line in two, one of them backwards.
        let cut = |lines: &[DrawnLine]| -> Vec<DrawnLine> {
            let halves = |line: &DrawnLine| {
                let (a, b) = line.seg.split_at(0.4);
                [b.reversed(), a].map(|seg| DrawnLine { seg, ..*line })
            };
            lines.iter().flat_map(halves).collect()
        };
        let one_edge = [cut(&rectangle[..1]), rectangle[1..].to_vec()].concat();
        for (old, new) in [
            (rectangle.to_vec(), one_edge),
            (rectangle.to_vec(), cut(rectangle)),
            (whole.clone(), cut(&whole)),
            (whole[4..5].to_vec(), cut(&whole[4..5])),
            (whole[5..].to_vec(), cut(&whole[5..])),
        ] {
            for (old, new, by) in [(&old, &new, by), (&new, &old, -by)] {
                let moved: Vec<DrawnLine> = new.iter().map(|line| shifted(line, by)).collect();
                let (at, c) = best_aligned(old, &moved, TOL, &mut work()).unwrap();
                assert!(at.dist(by) < 1e-9 && c.is_none(), "{at:?} {c:?} {old:?}");
            }
        }
    }

    /// The closed forms against 2,000 points along each of 4,000 random pairs of lines and arcs.
    #[test]
    fn a_stretch_is_covered_where_every_point_of_it_is_near() {
        let mut state = 11_u64;
        let mut random = |low: f64, high: f64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            low + (high - low) * ((state >> 11) as f64 / (1_u64 << 53) as f64)
        };
        let mut both = 0;
        for n in 0..4000 {
            let mut seg = |round: bool| {
                if round {
                    arc(
                        (random(-1.0, 1.0), random(-1.0, 1.0)),
                        random(0.2, 3.0),
                        random(-4.0, 4.0),
                        random(-TAU, TAU),
                    )
                    .seg
                } else {
                    line(
                        (random(-3.0, 3.0), random(-3.0, 3.0)),
                        (random(-3.0, 3.0), random(-3.0, 3.0)),
                    )
                    .seg
                }
            };
            let (a, b) = (seg(n % 2 == 0), seg(n % 4 < 2));
            let tol = 0.3;
            let spans = spans_along(&a, &b, tol);
            for k in 0..=2000 {
                let t = f64::from(k) / 2000.0;
                let d = b.distance_to(a.point_at(t));
                let inside = spans.iter().any(|(from, to)| (*from..=*to).contains(&t));
                assert!(
                    inside == (d <= tol) || (d - tol).abs() < 1e-7,
                    "{a:?} {b:?} at {t}: {d}, {spans:?}"
                );
            }
            both += usize::from(!spans.is_empty() && spans != [(0.0, 1.0)]);
        }
        assert!(both > 1000, "{both}");
    }

    #[test]
    fn more_than_the_work_allows_is_refused_and_never_waited_for() {
        // Every line lies along every other, none on another: each would have to be measured
        // against all.
        let close = |by: f64| {
            (0..20_000)
                .map(|k| line((0.0, f64::from(k) * 1e-7 + by), (60.0, by)))
                .collect::<Vec<_>>()
        };
        let mut work = Work::new(1_000_000);
        assert_eq!(
            line_changes(&close(0.0), &close(1.0), TOL, &mut work),
            Err(TooDetailed)
        );
        assert_eq!(work.left(), 0);
        assert_eq!(
            best_aligned(&close(0.0), &close(1.0), TOL, &mut work),
            Err(TooDetailed)
        );
    }

    /// Hatching: 249 lines closer together than they are long, one of them longer than it was. Those
    /// whose boxes don't meet cost a step, so a sheet full of it stays within a command's work.
    #[test]
    fn dense_hatching_costs_a_step_a_pair() {
        let hatch = |by: f64| -> Vec<DrawnLine> {
            let long = |k: usize| if k == 7 { 15.0 + by } else { 15.0 };
            (0..249)
                .map(|k| (long(k), 0.08 * k as f64))
                .map(|(x, y)| line((0.0, y), (x, y)))
                .collect()
        };
        let mut work = work();
        let (by, found) = best_aligned(&hatch(0.0), &hatch(0.5), TOL, &mut work).unwrap();
        assert_eq!((by, found.removed, found.added), (Vec2::ZERO, 0, 1));
        assert!(work.left() > 9_000_000, "{work:?}");
    }

    #[test]
    fn nothing_against_something_is_all_of_it() {
        assert_eq!(counts(&[], &[]), (0, 0, 0));
        assert_eq!(counts(&[], &plate(60.0, 40.0, 3.0)), (0, 5, 0));
        // A dot is a mark too.
        let dot = [line((1.0, 1.0), (1.0, 1.0))];
        assert_eq!(counts(&dot, &dot), (0, 0, 0));
        assert_eq!(counts(&dot, &[line((5.0, 1.0), (5.0, 1.0))]), (1, 1, 0));
    }

    #[test]
    fn a_text_that_grew_keeps_the_end_it_is_aligned_by() {
        let old = Baseline::new(Vec2::new(10.0, 5.0), 0.0, 8.0);
        for origin in [10.0, 4.0, -2.0] {
            // From its start, about its middle and up to its end.
            let new = Baseline::new(Vec2::new(origin, 5.0), 0.0, 20.0);
            assert_eq!(old.move_to(&new), Vec2::ZERO);
            assert!(!old.is_at(&new, TOL));
        }
        let up = Baseline::new(Vec2::new(10.0, 10.0), 0.0, 20.0);
        assert_eq!(old.move_to(&up), Vec2::new(0.0, 5.0));
        // Upwards, its end is above its start.
        let up = Baseline::new(Vec2::ZERO, FRAC_PI_2, 3.0);
        assert!(up.end.dist(Vec2::new(0.0, 3.0)) < 1e-12);
    }

    #[test]
    fn a_run_goes_on_along_the_line_of_the_one_before() {
        let first = Baseline::new(Vec2::new(10.0, 5.0), 0.3, 8.0);
        let next = Baseline::new(first.start + Vec2::from_angle(0.3) * 8.5, 0.3, 4.0);
        assert!((first.gap_to(&next, 1.0).unwrap() - 0.5).abs() < 1e-12);
        assert_eq!(first.gap_to(&next, 0.4), None);
        assert_eq!(first.gap_to(&next.shifted(Vec2::new(0.0, 1.0)), 2.0), None);
        assert_eq!(
            first.gap_to(&Baseline::new(next.start, 0.4, 4.0), 1.0),
            None
        );
    }

    #[test]
    fn points_pair_with_the_nearest_within_reach() {
        let p = |x: f64| Vec2::new(x, 1.0);
        // 10 is nearest to 11, so 8 takes what is left within reach of it, and 40 nothing.
        let pairs = |reach| {
            nearest_pairs(
                &[p(8.0), p(10.0), p(40.0)],
                &[p(11.0), p(4.5), p(50.0)],
                reach,
                &mut work(),
            )
            .unwrap()
        };
        assert_eq!(pairs(4.0), [(1, 0), (0, 1)]);
        assert_eq!(pairs(2.0), [(1, 0)]);
        assert_eq!(pairs(20.0), [(1, 0), (0, 1), (2, 2)]);
    }

    #[test]
    fn a_centre_line_runs_on_behind_what_it_is_cut_for() {
        let whole = |lines: &[DrawnLine]| without_gaps(lines, TOL, &mut work()).unwrap();
        // A cross cut twice along one arm: its two lines again.
        let cross = [
            line((0.0, -5.0), (0.0, 5.0)),
            line((-5.0, 0.0), (-2.0, 0.0)),
            line((3.0, 0.0), (5.0, 0.0)),
            line((2.5, 0.0), (-1.0, 0.0)),
        ];
        assert_eq!(whole(&cross), [cross[0], line((-5.0, 0.0), (5.0, 0.0))]);
        // Beside each other, or of another style, they stay two.
        let two = [
            cross[1],
            line((3.0, 0.1), (5.0, 0.1)),
            DrawnLine {
                style: 1,
                ..cross[2]
            },
        ];
        assert_eq!(whole(&two), two);
        // A pitch circle cut in three places is the circle, a half of one cut once is the half.
        let round = |start, sweep| arc((1.0, 2.0), 20.0, start, sweep);
        let sweep = |lines: &[DrawnLine]| match whole(lines).as_slice() {
            [
                DrawnLine {
                    seg: Seg2::Arc { start, sweep, .. },
                    ..
                },
            ] => (*start, *sweep),
            other => panic!("{other:?}"),
        };
        assert_eq!(
            sweep(&[round(0.1, 1.9), round(6.2, -2.0), round(2.1, 2.0)]).1,
            TAU
        );
        let (start, turn) = sweep(&[round(PI, -1.5), round(0.0, 1.5)]);
        assert!(
            start.abs() < 1e-12 && (turn - PI).abs() < 1e-12,
            "{start} {turn}"
        );
    }
}
