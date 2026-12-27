//! The dark area of a Gerber image layer (copper, solder mask, silkscreen) as exact closed
//! contours of lines and arcs.
//!
//! The reader (`gerber.rs`) turns the file into ordered objects: flashed apertures, drawn
//! strokes and regions, each dark or clear. Each object becomes closed polylines with arc
//! segments (the `cavalier_contours` crate, MIT OR Apache-2.0), which are added to or cut from
//! the image in file order. The result is a set of islands, each an outer contour with holes; an
//! island can sit inside another island's hole, so the contours nest and alternate between
//! material and hole.

use cad_geom::det::DetMath;
use solidcraft_geom::SliceSort as _;
use std::collections::HashMap;

use cad_values::Vec2;
use cavalier_contours::core::math::Vector2;
use cavalier_contours::polyline::{BooleanOp, BooleanResultInfo, PlineSource, PlineSourceMut, Polyline};
use solidcraft_geom::prelude::*;

use crate::Geom2;

pub(crate) type Pline = Polyline<f64>;

const TAU: f64 = std::f64::consts::TAU;
/// Most primitives one aperture macro may have.
const MAX_MACRO_PRIMITIVES: usize = 4096;
/// Most outline points one macro primitive may have.
const MAX_OUTLINE_POINTS: usize = 10_000;
/// Deepest nesting of parentheses in a macro expression.
const MAX_DEPTH: usize = 32;
/// Most contours one region may split into.
const MAX_REGION_LOOPS: usize = 4096;
/// Contours smaller than this (mm²) are left out: they are numerical dust.
const MIN_AREA: f64 = 1e-10;

/// One segment of a drawn path, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Seg {
    Line(Vec2, Vec2),
    /// An arc around `c`; `from == to` is a full circle.
    Arc {
        from: Vec2,
        to: Vec2,
        c: Vec2,
        ccw: bool,
    },
}

impl Seg {
    fn from(&self) -> Vec2 {
        match *self {
            Seg::Line(a, _) | Seg::Arc { from: a, .. } => a,
        }
    }

    fn to(&self) -> Vec2 {
        match *self {
            Seg::Line(_, b) | Seg::Arc { to: b, .. } => b,
        }
    }
}

/// What one Gerber object is.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Shape {
    /// The aperture flashed at a point.
    Flash(Vec2, i32),
    /// A line or arc drawn with an aperture.
    Stroke(Seg, i32),
    /// A filled region's contour (G36/G37).
    Region(Vec<Seg>),
}

/// An object of the image, in file order.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Item {
    /// Loaded with clear polarity (`%LPC%`): it erases what is under it.
    pub clear: bool,
    pub shape: Shape,
}

/// A defined aperture, in file units around its flash point.
#[derive(Clone, Debug, Default)]
pub(crate) struct Aperture {
    islands: Vec<Island>,
    /// A round aperture's radius, which strokes use.
    round: Option<f64>,
    /// A rectangle's width and height, which strokes may use (deprecated but allowed).
    rect: Option<(f64, f64)>,
}

/// Material bounded by an outer contour, less its holes.
#[derive(Clone, Debug)]
pub(crate) struct Island {
    outer: Pline,
    holes: Vec<Pline>,
    lo: Vec2,
    hi: Vec2,
}

impl Island {
    fn new(outer: Pline, holes: Vec<Pline>) -> Option<Island> {
        let e = outer.extents()?;
        Some(Island { outer, holes, lo: Vec2::new(e.min_x, e.min_y), hi: Vec2::new(e.max_x, e.max_y) })
    }

    #[cfg(test)]
    fn overlaps(&self, other: &Island) -> bool {
        boxes_overlap((self.lo, self.hi), (other.lo, other.hi))
    }

    fn moved(&self, scale: f64, at: Vec2) -> Option<Island> {
        let mv = |p: &Pline| {
            let mut p = p.clone();
            p.scale_mut(scale);
            p.translate_mut(at.x, at.y);
            p
        };
        Island::new(mv(&self.outer), self.holes.iter().map(mv).collect())
    }
}

impl Aperture {
    /// A round aperture's diameter in file units, when the aperture is a circle.
    pub(crate) fn round_diameter(&self) -> Option<f64> {
        self.round.map(|r| r * 2.0)
    }

    /// Vertices kept for its shape: outer contours and holes.
    pub(crate) fn vertex_count(&self) -> usize {
        self.islands
            .iter()
            .fold(0usize, |n, i| i.holes.iter().fold(n.saturating_add(i.outer.vertex_count()), |n, h| n.saturating_add(h.vertex_count())))
    }
}

/// Counts for the tests: how much work the scans do, per thread.
#[cfg(test)]
pub(crate) mod probe {
    use std::cell::Cell;

    pub(crate) const EXAMINED: usize = 0;
    pub(crate) const OVERLAPS: usize = 1;
    pub(crate) const WINDING: usize = 2;
    pub(crate) const GRID_PROBES: usize = 3;

    thread_local! {
        static COUNTS: [Cell<u64>; 4] = const { [Cell::new(0), Cell::new(0), Cell::new(0), Cell::new(0)] };
    }

    pub(crate) fn add(which: usize, n: usize) {
        COUNTS.with(|c| {
            if let Some(cell) = c.get(which) {
                cell.set(cell.get().saturating_add(n as u64));
            }
        });
    }

    /// `[islands examined, overlap tests, winding-number calls, grid entries read]`, and reset.
    pub(crate) fn take() -> [u64; 4] {
        COUNTS.with(|c| std::array::from_fn(|k| c.get(k).map_or(0, |cell| cell.replace(0))))
    }
}

/// Islands from this many are indexed by a grid; fewer are scanned.
const GRID_MIN_ISLANDS: usize = 32;
/// An island or query box covering more cells than this goes in the grid's overflow list (islands)
/// or scans every island (queries).
const GRID_MAX_CELLS: i128 = 16;

/// A uniform 2D grid over the islands' boxes, so an island is found by the cells its box covers.
/// It holds island indices only and never changes what is found: a lookup returns a superset of
/// the islands whose box overlaps the query, and the caller applies the exact box test.
#[derive(Default)]
struct Grid {
    /// Cell side; `0.0` while there is no grid (few islands, or sizes that are not finite).
    cell: f64,
    cells: HashMap<(i64, i64), Vec<usize>>,
    /// Islands covering more than `GRID_MAX_CELLS` cells, or with a box that is not finite.
    big: Vec<usize>,
    /// The island count that triggers the next rebuild (it re-estimates the cell side).
    rebuild_at: usize,
}

type Bounds = (Vec2, Vec2);

impl Grid {
    fn on(&self) -> bool {
        self.cell > 0.0
    }

    /// The cell range `(x0, x1, y0, y1)` a box covers, or `None` when it is not finite or covers
    /// more than `max_cells`.
    fn span(&self, b: Bounds, max_cells: i128) -> Option<(i64, i64, i64, i64)> {
        let cell_of = |v: f64| (v / self.cell).floor() as i64;
        if !(b.0.x.is_finite() && b.0.y.is_finite() && b.1.x.is_finite() && b.1.y.is_finite()) {
            return None;
        }
        let (x0, x1, y0, y1) = (cell_of(b.0.x), cell_of(b.1.x), cell_of(b.0.y), cell_of(b.1.y));
        let count = (i128::from(x1) - i128::from(x0) + 1).saturating_mul(i128::from(y1) - i128::from(y0) + 1);
        (count <= max_cells).then_some((x0, x1, y0, y1))
    }

    fn insert(&mut self, idx: usize, b: Bounds) {
        if !self.on() {
            return;
        }
        match self.span(b, GRID_MAX_CELLS) {
            Some((x0, x1, y0, y1)) => {
                for cx in x0..=x1 {
                    for cy in y0..=y1 {
                        self.cells.entry((cx, cy)).or_default().push(idx);
                    }
                }
            }
            None => self.big.push(idx),
        }
    }

    fn remove(&mut self, idx: usize, b: Bounds) {
        if !self.on() {
            return;
        }
        match self.span(b, GRID_MAX_CELLS) {
            Some((x0, x1, y0, y1)) => {
                for cx in x0..=x1 {
                    for cy in y0..=y1 {
                        if let Some(v) = self.cells.get_mut(&(cx, cy)) {
                            if let Some(k) = v.iter().position(|i| *i == idx) {
                                v.swap_remove(k);
                            }
                            if v.is_empty() {
                                self.cells.remove(&(cx, cy));
                            }
                        }
                    }
                }
            }
            None => {
                if let Some(k) = self.big.iter().position(|i| *i == idx) {
                    self.big.swap_remove(k);
                }
            }
        }
    }

    /// Index every island again, with a cell side of about twice the median island size.
    fn rebuild(&mut self, islands: &[Island]) {
        self.cells.clear();
        self.big.clear();
        self.cell = 0.0;
        self.rebuild_at = islands.len().saturating_mul(2).max(GRID_MIN_ISLANDS);
        if islands.len() < GRID_MIN_ISLANDS {
            return;
        }
        let mut sizes: Vec<f64> = islands.iter().map(|i| (i.hi.x - i.lo.x).max(i.hi.y - i.lo.y)).filter(|s| s.is_finite() && *s > 0.0).collect();
        solidcraft_geom::sort_f64(&mut sizes);
        let Some(median) = sizes.get(sizes.len() / 2) else { return };
        let cell = median * 2.0;
        if !(cell.is_finite() && cell > 0.0) {
            return;
        }
        self.cell = cell;
        for (k, island) in islands.iter().enumerate() {
            self.insert(k, (island.lo, island.hi));
        }
    }

    /// Indices that may overlap `b`, ascending and without repeats; `None` when the query is
    /// too wide for the grid and every island has to be looked at.
    fn candidates(&self, b: Bounds, islands: usize) -> Option<Vec<usize>> {
        if !self.on() {
            return None;
        }
        let max_cells = i128::try_from(islands / 4 + 16).unwrap_or(i128::MAX);
        let (x0, x1, y0, y1) = self.span(b, max_cells)?;
        let mut found: Vec<usize> = self.big.clone();
        for cx in x0..=x1 {
            for cy in y0..=y1 {
                if let Some(v) = self.cells.get(&(cx, cy)) {
                    found.extend_from_slice(v);
                }
            }
        }
        #[cfg(test)]
        probe::add(probe::GRID_PROBES, found.len());
        found.sort_erased();
        found.dedup();
        Some(found)
    }
}

/// A dark area being built: islands that never overlap.
#[derive(Default)]
pub(crate) struct Area {
    islands: Vec<Island>,
    /// Where the islands are, by box; only an index over `islands`.
    grid: Grid,
    /// Boolean steps the library could not do; the shapes were kept apart.
    pub failed: usize,
}

impl Area {
    /// The indices of the islands whose box overlaps `bounds`, ascending.
    fn overlapping(&self, bounds: Bounds) -> Vec<usize> {
        let test = |i: usize| {
            #[cfg(test)]
            {
                probe::add(probe::EXAMINED, 1);
                probe::add(probe::OVERLAPS, 1);
            }
            self.islands.get(i).is_some_and(|isl| boxes_overlap((isl.lo, isl.hi), bounds))
        };
        match self.grid.candidates(bounds, self.islands.len()) {
            Some(found) => found.into_iter().filter(|i| test(*i)).collect(),
            None => (0..self.islands.len()).filter(|i| test(*i)).collect(),
        }
    }

    /// Append an island, indexing it.
    fn push(&mut self, island: Island) {
        let b = (island.lo, island.hi);
        let k = self.islands.len();
        self.islands.push(island);
        if self.grid.on() {
            self.grid.insert(k, b);
        }
        if self.islands.len() >= self.grid.rebuild_at.max(GRID_MIN_ISLANDS) {
            self.grid.rebuild(&self.islands);
        }
    }

    /// Remove island `i` the way `Vec::swap_remove` does: the last island takes its index.
    fn swap_remove(&mut self, i: usize) {
        let last = self.islands.len().saturating_sub(1);
        if self.grid.on() {
            if let Some(isl) = self.islands.get(i) {
                self.grid.remove(i, (isl.lo, isl.hi));
            }
            if i != last
                && let Some(isl) = self.islands.get(last)
            {
                self.grid.remove(last, (isl.lo, isl.hi));
            }
        }
        if i < self.islands.len() {
            self.islands.swap_remove(i);
        }
        if self.grid.on()
            && i != last
            && let Some(isl) = self.islands.get(i)
        {
            self.grid.insert(i, (isl.lo, isl.hi));
        }
    }

    /// Add material.
    pub fn add(&mut self, new: Island) {
        let mut cur = new;
        // The first island, by index, whose box overlaps and which joins; then again, since the
        // grown island may now reach islands already passed.
        'again: loop {
            for i in self.overlapping((cur.lo, cur.hi)) {
                if let Some(island) = self.islands.get(i)
                    && let Some(merged) = merge(island, &cur, &mut self.failed)
                {
                    cur = merged;
                    self.swap_remove(i);
                    continue 'again;
                }
            }
            break;
        }
        self.push(cur);
    }

    /// Erase material (clear polarity).
    pub fn cut(&mut self, p: &Pline) {
        let Some(e) = p.extents() else { return };
        let bounds = (Vec2::new(e.min_x, e.min_y), Vec2::new(e.max_x, e.max_y));
        // Only islands whose box the cut reaches change; the others keep their place.
        let hits = self.overlapping(bounds);
        if hits.is_empty() {
            return;
        }
        let mut changes: Vec<(usize, Bounds, Vec<Island>)> = Vec::new();
        for k in hits {
            let Some(slot) = self.islands.get_mut(k) else { continue };
            let placeholder = Island { outer: Pline::new(), holes: Vec::new(), lo: Vec2::new(0.0, 0.0), hi: Vec2::new(0.0, 0.0) };
            let island = std::mem::replace(slot, placeholder);
            let was = (island.lo, island.hi);
            let mut out = Vec::new();
            cut_island(island, p, &mut self.failed, &mut out);
            changes.push((k, was, out));
        }
        if changes.iter().all(|(_, _, out)| out.len() == 1) {
            // One island for each: nothing moves, only the boxes may change.
            for (k, was, out) in changes {
                for island in out {
                    let now = (island.lo, island.hi);
                    if !same_box(was, now) {
                        self.grid.remove(k, was);
                        self.grid.insert(k, now);
                    }
                    if let Some(slot) = self.islands.get_mut(k) {
                        *slot = island;
                    }
                }
            }
        } else {
            let mut fresh = Vec::new();
            let mut changes = changes.into_iter().peekable();
            for (k, island) in std::mem::take(&mut self.islands).into_iter().enumerate() {
                if changes.peek().is_some_and(|(c, _, _)| *c == k) {
                    fresh.extend(changes.next().into_iter().flat_map(|(_, _, out)| out));
                } else {
                    fresh.push(island);
                }
            }
            self.islands = fresh;
            self.grid.rebuild(&self.islands);
        }
    }

    /// Erase a clear shape: what lies under its material goes, and what lies under its holes
    /// stays, since a hole shows whatever is beneath it.
    pub fn erase(&mut self, clear: &Island) {
        let kept: Vec<Island> = clear.holes.iter().flat_map(|h| self.within(h)).collect();
        self.cut(&clear.outer);
        // (`add` joins them where a broken file's holes overlap)
        for island in kept {
            self.add(island);
        }
    }

    /// The material inside a contour, less the islands' own holes.
    fn within(&mut self, p: &Pline) -> Vec<Island> {
        let Some(e) = p.extents() else { return Vec::new() };
        let bounds = (Vec2::new(e.min_x, e.min_y), Vec2::new(e.max_x, e.max_y));
        let mut out = Vec::new();
        for k in self.overlapping(bounds) {
            let Some(island) = self.islands.get(k) else { continue };
            let both = island.outer.boolean(p, BooleanOp::And).pos_plines;
            let mut pieces: Vec<Island> =
                both.into_iter().map(|q| q.pline).filter(|q| q.area().abs() > MIN_AREA).filter_map(|q| Island::new(q, Vec::new())).collect();
            for h in &island.holes {
                let mut left = Vec::new();
                for piece in pieces {
                    cut_island(piece, h, &mut self.failed, &mut left);
                }
                pieces = left;
            }
            out.extend(pieces);
        }
        out
    }

    /// The islands as closed contours: each outer contour, then its holes.
    pub fn loops(&self) -> Vec<Vec<Geom2>> {
        let mut out = Vec::new();
        for island in &self.islands {
            out.push(pline_geom(&island.outer));
            out.extend(island.holes.iter().map(pline_geom));
        }
        out.retain(|l| !l.is_empty());
        out
    }

    pub fn islands(self) -> Vec<Island> {
        self.islands
    }
}

/// An island less a cut contour (one the cut's box reaches): what is left, in order.
fn cut_island(island: Island, p: &Pline, failed: &mut usize, out: &mut Vec<Island>) {
    let r = island.outer.boolean(p, BooleanOp::Not);
    match r.result_info {
        BooleanResultInfo::Disjoint => out.push(island),
        BooleanResultInfo::InvalidInput => {
            *failed += 1;
            out.push(island);
        }
        BooleanResultInfo::Pline1InsidePline2 | BooleanResultInfo::Overlapping => {}
        BooleanResultInfo::Pline2InsidePline1 => {
            if in_a_hole(&island, p) {
                out.push(island);
                return;
            }
            // A new hole, joined with the holes it reaches.
            let mut hole = p.clone();
            let mut holes = Vec::new();
            for h in island.holes {
                let u = h.boolean(&hole, BooleanOp::Or);
                match u.result_info {
                    BooleanResultInfo::Disjoint | BooleanResultInfo::InvalidInput => holes.push(h),
                    _ => {
                        if let Some(joined) = u.pos_plines.into_iter().map(|q| q.pline).max_by(|x, y| x.area().abs().total_cmp(&y.area().abs())) {
                            hole = joined;
                        }
                    }
                }
            }
            holes.push(hole);
            out.extend(Island::new(island.outer, holes));
        }
        BooleanResultInfo::Intersected => {
            let mut pieces: Vec<Island> = r.pos_plines.into_iter().filter_map(|q| Island::new(q.pline, Vec::new())).collect();
            // Holes the cut reaches open onto the outside; the others stay holes of the piece
            // they are in.
            let (open, closed): (Vec<Pline>, Vec<Pline>) = island.holes.into_iter().partition(|h| touches(h, p));
            for h in &open {
                pieces = pieces.into_iter().flat_map(|piece| less(piece, h, failed)).collect();
            }
            for h in closed {
                let at = h.at(0).pos();
                if let Some(piece) = pieces.iter_mut().find(|q| q.outer.winding_number(at) != 0) {
                    piece.holes.push(h);
                }
            }
            out.extend(pieces);
        }
    }
}

/// An island with no holes less a contour.
fn less(piece: Island, h: &Pline, failed: &mut usize) -> Vec<Island> {
    let r = piece.outer.boolean(h, BooleanOp::Not);
    match r.result_info {
        BooleanResultInfo::Disjoint => vec![piece],
        BooleanResultInfo::InvalidInput => {
            *failed += 1;
            vec![piece]
        }
        BooleanResultInfo::Pline1InsidePline2 | BooleanResultInfo::Overlapping => Vec::new(),
        BooleanResultInfo::Pline2InsidePline1 => {
            let mut piece = piece;
            piece.holes.push(h.clone());
            vec![piece]
        }
        BooleanResultInfo::Intersected => r.pos_plines.into_iter().filter_map(|q| Island::new(q.pline, Vec::new())).collect(),
    }
}

/// The union of two islands, or `None` when they stay apart.
fn merge(a: &Island, b: &Island, failed: &mut usize) -> Option<Island> {
    let r = a.outer.boolean(&b.outer, BooleanOp::Or);
    let (outer, mut holes) = match r.result_info {
        BooleanResultInfo::Disjoint => return None,
        BooleanResultInfo::InvalidInput => {
            *failed += 1;
            return None;
        }
        // One island inside the other's outer contour: inside one of its holes, it stays
        // its own island.
        BooleanResultInfo::Pline2InsidePline1 if in_a_hole(a, &b.outer) => return None,
        BooleanResultInfo::Pline1InsidePline2 if in_a_hole(b, &a.outer) => return None,
        BooleanResultInfo::Pline2InsidePline1 | BooleanResultInfo::Overlapping => (a.outer.clone(), Vec::new()),
        BooleanResultInfo::Pline1InsidePline2 => (b.outer.clone(), Vec::new()),
        BooleanResultInfo::Intersected => {
            let mut pos = r.pos_plines.into_iter().map(|p| p.pline);
            let outer = pos.next()?;
            if pos.next().is_some() {
                *failed += 1;
                return None;
            }
            (outer, r.neg_plines.into_iter().map(|p| p.pline).collect())
        }
    };
    // What stays empty: a hole of one less the other's material, and where both have holes.
    for (x, y) in [(a, b), (b, a)] {
        for h in &x.holes {
            holes.extend(minus(h, &y.outer));
        }
    }
    for ha in &a.holes {
        for hb in &b.holes {
            if plines_overlap(ha, hb) {
                holes.extend(ha.boolean(hb, BooleanOp::And).pos_plines.into_iter().map(|p| p.pline));
            }
        }
    }
    holes.retain(|h| h.area().abs() > MIN_AREA);
    Island::new(outer, holes)
}

/// Whether `p` lies inside one of the island's holes.
fn in_a_hole(island: &Island, p: &Pline) -> bool {
    island
        .holes
        .iter()
        .any(|h| matches!(h.boolean(p, BooleanOp::Or).result_info, BooleanResultInfo::Pline2InsidePline1 | BooleanResultInfo::Overlapping))
}

/// Whether `b` reaches into `a` (crosses it or covers it).
fn touches(a: &Pline, b: &Pline) -> bool {
    plines_overlap(a, b)
        && matches!(
            a.boolean(b, BooleanOp::Not).result_info,
            BooleanResultInfo::Intersected | BooleanResultInfo::Pline1InsidePline2 | BooleanResultInfo::Overlapping
        )
}

/// What is left of `a` outside `b`.
fn minus(a: &Pline, b: &Pline) -> Vec<Pline> {
    if !plines_overlap(a, b) {
        return vec![a.clone()];
    }
    let r = a.boolean(b, BooleanOp::Not);
    match r.result_info {
        BooleanResultInfo::Disjoint | BooleanResultInfo::InvalidInput => vec![a.clone()],
        BooleanResultInfo::Pline1InsidePline2 | BooleanResultInfo::Overlapping => Vec::new(),
        // `b` inside `a`: `a` with a hole, which holes cannot have; keep `a` whole (the
        // material inside is its own island already).
        BooleanResultInfo::Pline2InsidePline1 => vec![a.clone()],
        BooleanResultInfo::Intersected => r.pos_plines.into_iter().map(|q| q.pline).collect(),
    }
}

fn plines_overlap(a: &Pline, b: &Pline) -> bool {
    match (a.extents(), b.extents()) {
        (Some(x), Some(y)) => x.min_x <= y.max_x && y.min_x <= x.max_x && x.min_y <= y.max_y && y.min_y <= x.max_y,
        _ => false,
    }
}

fn same_box(a: Bounds, b: Bounds) -> bool {
    [a.0.x, a.0.y, a.1.x, a.1.y].iter().zip([b.0.x, b.0.y, b.1.x, b.1.y]).all(|(p, q)| p.to_bits() == q.to_bits())
}

fn boxes_overlap(a: (Vec2, Vec2), b: (Vec2, Vec2)) -> bool {
    a.0.x <= b.1.x && b.0.x <= a.1.x && a.0.y <= b.1.y && b.0.y <= a.1.y
}

// ---- building the image ----

/// The image's dark area from its objects, in file order. `unit` is millimetres per file unit
/// (aperture sizes are in file units). Returns the contours and what could not be drawn.
pub(crate) fn build(items: &[Item], apertures: &HashMap<i32, Aperture>, unit: f64, warnings: &mut Vec<String>) -> Vec<Vec<Geom2>> {
    let mut area = Area::default();
    let (mut missing, mut unstrokable, mut bad) = (0usize, 0usize, 0usize);
    for item in items {
        let islands: Vec<Island> = match &item.shape {
            Shape::Flash(at, code) => match apertures.get(code) {
                Some(ap) => ap.islands.iter().filter_map(|i| i.moved(unit, *at)).collect(),
                None => {
                    missing += 1;
                    continue;
                }
            },
            Shape::Stroke(seg, code) => match apertures.get(code) {
                Some(Aperture { round: Some(r), .. }) => stroke_round(seg, r * unit),
                Some(Aperture { rect: Some((w, h)), .. }) => match *seg {
                    Seg::Line(a, b) => Island::new(stroke_rect(a, b, w * unit, h * unit), Vec::new()).into_iter().collect(),
                    Seg::Arc { .. } => {
                        unstrokable += 1;
                        continue;
                    }
                },
                Some(_) => {
                    unstrokable += 1;
                    continue;
                }
                None => {
                    missing += 1;
                    continue;
                }
            },
            Shape::Region(segs) => {
                let r = region(segs);
                if r.is_empty() {
                    bad += 1;
                }
                r
            }
        };
        for island in islands {
            if item.clear {
                area.erase(&island);
            } else {
                area.add(island);
            }
        }
    }
    if missing > 0 {
        warnings.push(format!("{missing} objects use an aperture the file never defines and were skipped."));
    }
    if unstrokable > 0 {
        warnings.push(format!("{unstrokable} lines or arcs drawn with an aperture that cannot draw (only round apertures can) were skipped."));
    }
    if bad > 0 {
        warnings.push(format!("{bad} regions enclose no area and were skipped."));
    }
    if area.failed > 0 {
        warnings.push(format!("{} overlapping shapes could not be joined exactly and were kept apart.", area.failed));
    }
    area.loops()
}

/// A closed polyline through the points, counter-clockwise.
fn closed(points: impl IntoIterator<Item = (Vec2, f64)>) -> Option<Pline> {
    let mut p = Pline::new_closed();
    for (q, bulge) in points {
        if !(q.x.is_finite() && q.y.is_finite() && bulge.is_finite()) {
            return None;
        }
        p.add(q.x, q.y, bulge);
    }
    let mut p = p.remove_repeat_pos(1e-9).unwrap_or(p);
    if p.vertex_count() < 2 || p.area().abs() <= MIN_AREA {
        return None;
    }
    if p.area() < 0.0 {
        p.invert_direction_mut();
    }
    Some(p)
}

fn circle(c: Vec2, r: f64) -> Option<Pline> {
    if !r.is_finite() || r <= 0.0 {
        return None;
    }
    closed([(Vec2::new(c.x - r, c.y), 1.0), (Vec2::new(c.x + r, c.y), 1.0)])
}

fn polygon(points: &[Vec2]) -> Option<Pline> {
    closed(points.iter().map(|p| (*p, 0.0)))
}

/// A line drawn with a round aperture: a stadium.
fn stadium(a: Vec2, b: Vec2, r: f64) -> Option<Pline> {
    let len = (b.x - a.x).det_hypot(b.y - a.y);
    if len <= 1e-12 {
        return circle(a, r);
    }
    let (nx, ny) = (-(b.y - a.y) / len * r, (b.x - a.x) / len * r);
    let at = |p: Vec2, s: f64| Vec2::new(p.x + s * nx, p.y + s * ny);
    closed([(at(a, -1.0), 0.0), (at(b, -1.0), 1.0), (at(b, 1.0), 0.0), (at(a, 1.0), 1.0)])
}

/// A segment drawn with a round aperture of radius `r`.
fn stroke_round(seg: &Seg, r: f64) -> Vec<Island> {
    let one = |p: Option<Pline>| p.and_then(|p| Island::new(p, Vec::new())).into_iter().collect::<Vec<_>>();
    if !r.is_finite() || r <= 0.0 {
        return Vec::new();
    }
    match *seg {
        Seg::Line(a, b) => one(stadium(a, b, r)),
        Seg::Arc { from, to, c, ccw } => {
            let radius = from.dist(c);
            if from == to {
                // A full ring: the outer circle less the inner one.
                let outer = circle(c, radius + r);
                let hole = if radius > r { circle(c, radius - r) } else { None };
                return outer.and_then(|o| Island::new(o, hole.into_iter().collect())).into_iter().collect();
            }
            let sweep = if ccw { ccw_sweep(c, from, to) } else { ccw_sweep(c, to, from) };
            // Counter-clockwise from `s` to `e`.
            let (s, e) = if ccw { (from, to) } else { (to, from) };
            if radius <= r {
                // The inside closes up; joined stadia along short chords are within a hair.
                return chords(c, s, sweep, radius, r);
            }
            let unit = |p: Vec2| Vec2::new((p.x - c.x) / radius, (p.y - c.y) / radius);
            let (us, ue) = (unit(s), unit(e));
            let on = |u: Vec2, rad: f64| Vec2::new(c.x + u.x * rad, c.y + u.y * rad);
            // Arcs of at most half a turn each.
            let half = sweep > std::f64::consts::PI;
            let k = if half { 2.0 } else { 1.0 };
            let bulge = (sweep / (4.0 * k)).det_tan();
            let t = us.y.det_atan2(us.x) + sweep / 2.0;
            let um = Vec2::new(t.det_cos(), t.det_sin());
            let mut pts = vec![(on(us, radius + r), bulge)];
            if half {
                pts.push((on(um, radius + r), bulge));
            }
            pts.push((on(ue, radius + r), 1.0));
            pts.push((on(ue, radius - r), -bulge));
            if half {
                pts.push((on(um, radius - r), -bulge));
            }
            pts.push((on(us, radius - r), 1.0));
            one(closed(pts))
        }
    }
}

/// An arc too tight for a band, as the union of stadia along chords.
fn chords(c: Vec2, s: Vec2, sweep: f64, radius: f64, r: f64) -> Vec<Island> {
    let steps = ((sweep / TAU) * 64.0).ceil().clamp(4.0, 64.0) as usize;
    let t0 = (s.y - c.y).det_atan2(s.x - c.x);
    let at = |k: usize| {
        let t = t0 + sweep * k as f64 / steps as f64;
        Vec2::new(c.x + t.det_cos() * radius, c.y + t.det_sin() * radius)
    };
    let mut area = Area::default();
    for k in 0..steps {
        if let Some(p) = stadium(at(k), at(k + 1), r).and_then(|p| Island::new(p, Vec::new())) {
            area.add(p);
        }
    }
    area.islands()
}

/// A line drawn with a rectangular aperture: the convex hull of the rectangle at both ends.
fn stroke_rect(a: Vec2, b: Vec2, w: f64, h: f64) -> Pline {
    let (x, y) = (w / 2.0, h / 2.0);
    let mut pts = Vec::with_capacity(8);
    for p in [a, b] {
        for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            pts.push(Vec2::new(p.x + sx * x, p.y + sy * y));
        }
    }
    polygon(&hull(pts)).unwrap_or_default()
}

/// Convex hull, counter-clockwise (monotone chain).
fn hull(mut pts: Vec<Vec2>) -> Vec<Vec2> {
    pts.sort_by_erased(|p, q| p.x.total_cmp(&q.x).then(p.y.total_cmp(&q.y)));
    pts.dedup();
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: Vec2, a: Vec2, b: Vec2| (a.x - o.x) * (b.y - o.y) - (a.y - o.y) * (b.x - o.x);
    let mut out: Vec<Vec2> = Vec::with_capacity(pts.len() * 2);
    for pass in 0..2 {
        let start = out.len();
        let iter: Box<dyn Iterator<Item = &Vec2>> = if pass == 0 { Box::new(pts.iter()) } else { Box::new(pts.iter().rev()) };
        for &p in iter {
            while out.len() >= start + 2 && out.get(out.len() - 2).zip(out.last()).is_some_and(|(o, a)| cross(*o, *a, p) <= 0.0) {
                out.pop();
            }
            out.push(p);
        }
        out.pop();
    }
    out
}

/// A region's contour as islands. A contour may visit its holes through cut-in lines (drawn
/// there and back): those pairs are dropped and the rest split into separate contours, which
/// nest into outer contours and holes.
fn region(segs: &[Seg]) -> Vec<Island> {
    // Cut-ins: a line and the same line backwards.
    let mut back: HashMap<[u64; 4], usize> = HashMap::new();
    let key = |a: Vec2, b: Vec2| [a.x.to_bits(), a.y.to_bits(), b.x.to_bits(), b.y.to_bits()];
    let mut keep = vec![true; segs.len()];
    for (i, s) in segs.iter().enumerate() {
        if let Seg::Line(a, b) = *s {
            if let Some(j) = back.remove(&key(b, a)) {
                keep[i] = false;
                if let Some(k) = keep.get_mut(j) {
                    *k = false;
                }
            } else {
                back.insert(key(a, b), i);
            }
        }
    }
    let rest: Vec<Seg> = segs.iter().zip(&keep).filter(|(_, k)| **k).map(|(s, _)| *s).collect();
    // Chain what is left into closed contours.
    let mut starts: HashMap<[u64; 2], Vec<usize>> = HashMap::new();
    for (i, s) in rest.iter().enumerate() {
        let p = s.from();
        starts.entry([p.x.to_bits(), p.y.to_bits()]).or_default().push(i);
    }
    let mut used = vec![false; rest.len()];
    let mut loops: Vec<Pline> = Vec::new();
    for first in 0..rest.len() {
        if used.get(first).copied().unwrap_or(true) {
            continue;
        }
        let mut path = Vec::new();
        let mut i = first;
        while let Some(s) = rest.get(i) {
            if let Some(u) = used.get_mut(i) {
                *u = true;
            }
            path.push(*s);
            let end = s.to();
            if end == rest.get(first).map_or(end, Seg::from) {
                break;
            }
            let next =
                starts.get(&[end.x.to_bits(), end.y.to_bits()]).and_then(|c| c.iter().copied().find(|k| !used.get(*k).copied().unwrap_or(true)));
            match next {
                Some(k) => i = k,
                None => break,
            }
        }
        if let Some(p) = contour(&path) {
            loops.push(p);
        }
        if loops.len() > MAX_REGION_LOOPS {
            break;
        }
    }
    nest(loops)
}

/// Whether `at` is certainly outside a contour whose box is `b` (`[min_x, min_y, max_x, max_y]`,
/// widened a little): its winding number there is zero.
fn outside_box(b: &[f64; 4], at: Vector2<f64>) -> bool {
    at.x < b[0] || at.x > b[2] || at.y < b[1] || at.y > b[3]
}

/// For each contour, how many larger contours enclose its first point and the last of them (the
/// loops are sorted by area, so the enclosing ones come first).
fn enclosing(loops: &[Pline]) -> Vec<(usize, Option<usize>)> {
    let ats: Vec<Vector2<f64>> = loops.iter().map(|p| p.at(0).pos()).collect();
    let winds = |j: usize, at: Vector2<f64>| {
        #[cfg(test)]
        probe::add(probe::WINDING, 1);
        loops.get(j).is_some_and(|q| q.winding_number(at) != 0)
    };
    // Boxes, widened so rounding at the border can never prune a contour that encloses the point.
    let boxes: Option<Vec<[f64; 4]>> = loops
        .iter()
        .map(|p| {
            let e = p.extents()?;
            let pad = |lo: f64, hi: f64| 1e-9 * lo.abs().max(hi.abs()).max(hi - lo).max(1.0);
            let (px, py) = (pad(e.min_x, e.max_x), pad(e.min_y, e.max_y));
            let b = [e.min_x - px, e.min_y - py, e.max_x + px, e.max_y + py];
            b.iter().all(|v| v.is_finite()).then_some(b)
        })
        .collect();
    let finite = ats.iter().all(|a| a.x.is_finite() && a.y.is_finite());
    let Some(boxes) = boxes.filter(|_| finite) else {
        // Boxes that cannot be compared: test every larger contour.
        return (0..loops.len())
            .map(|i| {
                let at = ats.get(i).copied().unwrap_or(Vector2::new(0.0, 0.0));
                let around: Vec<usize> = (0..i).filter(|j| winds(*j, at)).collect();
                (around.len(), around.last().copied())
            })
            .collect();
    };
    // Sweep along X: the contours whose X range holds the point's X are the only ones to test,
    // then those whose Y range holds its Y.
    let mut by_min: Vec<usize> = (0..loops.len()).collect();
    by_min.sort_by_erased(|a, b| boxes.get(*a).map(|v| v[0]).unwrap_or(0.0).total_cmp(&boxes.get(*b).map(|v| v[0]).unwrap_or(0.0)));
    let mut queries: Vec<usize> = (0..loops.len()).collect();
    queries.sort_by_erased(|a, b| ats.get(*a).map(|v| v.x).unwrap_or(0.0).total_cmp(&ats.get(*b).map(|v| v.x).unwrap_or(0.0)));
    let mut result = vec![(0usize, None); loops.len()];
    let mut active: Vec<usize> = Vec::new();
    let mut next = 0;
    for i in queries {
        let (Some(&at), Some(slot)) = (ats.get(i), result.get_mut(i)) else { continue };
        while let Some(&j) = by_min.get(next) {
            if boxes.get(j).is_none_or(|b| b[0] > at.x) {
                break;
            }
            active.push(j);
            next += 1;
        }
        // Queries only move right: a contour that ends left of this one ends left of the rest.
        active.retain(|j| boxes.get(*j).is_some_and(|b| b[2] >= at.x));
        let mut around: Vec<usize> =
            active.iter().copied().filter(|j| *j < i && boxes.get(*j).is_some_and(|b| !outside_box(b, at)) && winds(*j, at)).collect();
        around.sort_erased();
        *slot = (around.len(), around.last().copied());
    }
    result
}

/// The islands of contours sorted by area, largest first: an even depth is material, an odd one
/// a hole of the contour around it.
fn nest(loops: Vec<Pline>) -> Vec<Island> {
    // Each area once, not at every comparison; equal areas keep their order (the sort is stable).
    let mut keyed: Vec<(f64, Pline)> = loops.into_iter().map(|p| (p.area().abs(), p)).collect();
    keyed.sort_by_erased(|a, b| b.0.total_cmp(&a.0));
    let loops: Vec<Pline> = keyed.into_iter().map(|(_, p)| p).collect();
    let depth_parent = enclosing(&loops);
    let mut islands: Vec<Island> = Vec::new();
    // The island each contour became, if any.
    let mut island_of: Vec<Option<usize>> = vec![None; loops.len()];
    for (i, p) in loops.iter().enumerate() {
        let Some(&(depth, parent)) = depth_parent.get(i) else { continue };
        if depth % 2 == 0 {
            if let Some(isl) = Island::new(p.clone(), Vec::new()) {
                if let Some(slot) = island_of.get_mut(i) {
                    *slot = Some(islands.len());
                }
                islands.push(isl);
            }
        } else if let Some(parent) = parent
            && let Some(k) = island_of.get(parent).copied().flatten()
            && let Some(isl) = islands.get_mut(k)
        {
            isl.holes.push(p.clone());
        }
    }
    islands
}

/// A closed polyline along a chain of segments.
fn contour(path: &[Seg]) -> Option<Pline> {
    let mut pts = Vec::with_capacity(path.len() + 4);
    for s in path {
        match *s {
            Seg::Line(a, _) => pts.push((a, 0.0)),
            Seg::Arc { from, to, c, ccw } => {
                let sweep = if from == to {
                    TAU
                } else if ccw {
                    ccw_sweep(c, from, to)
                } else {
                    ccw_sweep(c, to, from)
                };
                let sign = if ccw { 1.0 } else { -1.0 };
                // Pieces of at most a half turn (a bulge of at most 1).
                let n = if sweep > std::f64::consts::PI + 1e-9 { 2 } else { 1 };
                let piece = sweep / n as f64;
                let radius = from.dist(c);
                let t0 = (from.y - c.y).det_atan2(from.x - c.x);
                for k in 0..n {
                    let t = t0 + sign * piece * k as f64;
                    let p = if k == 0 { from } else { Vec2::new(c.x + t.det_cos() * radius, c.y + t.det_sin() * radius) };
                    pts.push((p, sign * (piece / 4.0).det_tan()));
                }
            }
        }
    }
    closed(pts)
}

/// A closed polyline as sketch geometry: lines, arcs, and a circle when it is one.
fn pline_geom(p: &Pline) -> Vec<Geom2> {
    let n = p.vertex_count();
    if n == 2 {
        let (a, b) = (p.at(0), p.at(1));
        if (a.bulge - b.bulge).abs() < 1e-9 && (a.bulge.abs() - 1.0).abs() < 1e-9 {
            let (pa, pb) = (a.pos(), b.pos());
            let c = Vec2::new((pa.x + pb.x) / 2.0, (pa.y + pb.y) / 2.0);
            return vec![Geom2::Circle(c, (pa.x - c.x).det_hypot(pa.y - c.y))];
        }
    }
    let mut out = Vec::with_capacity(n);
    for i in 0..n {
        let v = p.at(i);
        let w = p.at(p.next_wrapping_index(i));
        let (a, b) = (Vec2::new(v.x, v.y), Vec2::new(w.x, w.y));
        if a == b {
            continue;
        }
        if v.bulge.abs() < 1e-12 {
            out.push(Geom2::Line(a, b));
        } else {
            let c = bulge_centre(a, b, v.bulge);
            out.push(if v.bulge > 0.0 { Geom2::Arc { c, a, b } } else { Geom2::Arc { c, a: b, b: a } });
        }
    }
    out
}

/// The centre of the arc from `a` to `b` with this bulge (the tangent of a quarter of its sweep,
/// positive counter-clockwise).
fn bulge_centre(a: Vec2, b: Vec2, bulge: f64) -> Vec2 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    // From the chord's midpoint to the centre, along the chord's left normal.
    let s = (1.0 - bulge * bulge) / (4.0 * bulge);
    Vec2::new((a.x + b.x) / 2.0 - dy * s, (a.y + b.y) / 2.0 + dx * s)
}

/// Counter-clockwise angle from `a` to `b` around `c`, in `[0, 2π)`.
fn ccw_sweep(c: Vec2, a: Vec2, b: Vec2) -> f64 {
    let ta = (a.y - c.y).det_atan2(a.x - c.x);
    let tb = (b.y - c.y).det_atan2(b.x - c.x);
    (tb - ta).rem_euclid(TAU)
}

// ---- apertures ----

/// An aperture definition's body (`D10C,0.5`, `D11RoundRect,0.1X...`), in file units; macros by
/// name with their bodies.
pub(crate) fn aperture(def: &str, macros: &HashMap<String, String>) -> Result<(i32, Aperture), String> {
    let rest = def.strip_prefix('D').ok_or("an aperture definition must start with D")?;
    let digits = rest.len() - rest.trim_start_matches(|c: char| c.is_ascii_digit()).len();
    let code: i32 = rest.get(..digits).and_then(|d| d.parse().ok()).filter(|c| *c >= 10).ok_or("an aperture's number must be 10 or more")?;
    let rest = rest.get(digits..).unwrap_or("");
    let (name, args) = match rest.split_once(',') {
        Some((n, a)) => (n.trim(), a.trim()),
        None => (rest.trim(), ""),
    };
    let nums = |sep: char| -> Result<Vec<f64>, String> {
        if args.is_empty() {
            return Ok(Vec::new());
        }
        args.split(sep)
            .map(|v| {
                v.trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|f| f.is_finite() && f.abs() < 1e6)
                    .ok_or_else(|| format!("aperture D{code} has a size that is not a number"))
            })
            .collect()
    };
    let with_hole = |outer: Option<Pline>, hole: Option<&f64>| -> Vec<Island> {
        let mut area = Area::default();
        if let Some(i) = outer.and_then(|o| Island::new(o, Vec::new())) {
            area.add(i);
        }
        if let Some(h) = hole.and_then(|d| circle(Vec2::ZERO, d / 2.0)) {
            area.cut(&h);
        }
        area.islands()
    };
    let ap = match name {
        "C" => {
            let v = nums('X')?;
            let d = v.first().copied().unwrap_or(0.0).abs();
            Aperture { islands: with_hole(circle(Vec2::ZERO, d / 2.0), v.get(1)), round: Some(d / 2.0), rect: None }
        }
        "R" | "O" => {
            let v = nums('X')?;
            let (w, h) = (v.first().copied().unwrap_or(0.0).abs(), v.get(1).copied().unwrap_or(0.0).abs());
            let outer = if name == "R" { rect(Vec2::ZERO, w, h, 0.0) } else { obround(w, h) };
            Aperture { islands: with_hole(outer, v.get(2)), round: None, rect: (name == "R").then_some((w, h)) }
        }
        "P" => {
            let v = nums('X')?;
            let d = v.first().copied().unwrap_or(0.0).abs();
            let n = v.get(1).copied().unwrap_or(0.0).round();
            if !(3.0..=12.0).contains(&n) {
                return Err(format!("aperture D{code} is a polygon with {n} corners; 3 to 12 are allowed"));
            }
            let outer = regular(Vec2::ZERO, d / 2.0, n as usize, v.get(2).copied().unwrap_or(0.0));
            Aperture { islands: with_hole(outer, v.get(3)), round: None, rect: None }
        }
        _ => {
            let body = macros.get(name).ok_or_else(|| format!("aperture D{code} uses the macro `{name}`, which the file does not define"))?;
            let params: Vec<f64> = if args.is_empty() {
                Vec::new()
            } else {
                args.split('X').map(|a| a.trim().parse::<f64>().ok().filter(|f| f.is_finite()).unwrap_or(0.0)).collect()
            };
            Aperture { islands: run_macro(body, params)?, round: None, rect: None }
        }
    };
    Ok((code, ap))
}

/// A rectangle centred at `c`, turned `deg` degrees about the origin.
fn rect(c: Vec2, w: f64, h: f64, deg: f64) -> Option<Pline> {
    let (x, y) = (w / 2.0, h / 2.0);
    let pts: Vec<Vec2> = [(-x, -y), (x, -y), (x, y), (-x, y)].iter().map(|(dx, dy)| turn(Vec2::new(c.x + dx, c.y + dy), deg)).collect();
    polygon(&pts)
}

fn obround(w: f64, h: f64) -> Option<Pline> {
    if (w - h).abs() < 1e-12 {
        return circle(Vec2::ZERO, w / 2.0);
    }
    if w > h {
        let x = (w - h) / 2.0;
        stadium(Vec2::new(-x, 0.0), Vec2::new(x, 0.0), h / 2.0)
    } else {
        let y = (h - w) / 2.0;
        stadium(Vec2::new(0.0, -y), Vec2::new(0.0, y), w / 2.0)
    }
}

/// A regular polygon around `c` with its first corner at `deg` degrees.
fn regular(c: Vec2, r: f64, n: usize, deg: f64) -> Option<Pline> {
    let pts: Vec<Vec2> = (0..n)
        .map(|k| {
            let t = deg.to_radians() + TAU * k as f64 / n as f64;
            Vec2::new(c.x + r * t.det_cos(), c.y + r * t.det_sin())
        })
        .collect();
    polygon(&pts)
}

/// A point turned `deg` degrees counter-clockwise about the origin.
fn turn(p: Vec2, deg: f64) -> Vec2 {
    if deg == 0.0 {
        return p;
    }
    let (s, c) = deg.to_radians().det_sin_cos();
    Vec2::new(p.x * c - p.y * s, p.x * s + p.y * c)
}

/// An aperture macro's shape for these parameters: its primitives in order, each adding (exposure
/// on) or erasing (off) area.
fn run_macro(body: &str, params: Vec<f64>) -> Result<Vec<Island>, String> {
    let mut vars: HashMap<u32, f64> = params.into_iter().enumerate().map(|(i, v)| (i as u32 + 1, v)).collect();
    let mut area = Area::default();
    let mut skipped = false;
    for (n, prim) in body.split('*').map(str::trim).filter(|p| !p.is_empty()).enumerate() {
        if n >= MAX_MACRO_PRIMITIVES {
            return Err(format!("an aperture macro has more than {MAX_MACRO_PRIMITIVES} primitives"));
        }
        // A comment (code 0; no primitive code starts with a 0).
        if prim.starts_with('0') {
            continue;
        }
        if let Some(def) = prim.strip_prefix('$')
            && let Some((var, expr)) = def.split_once('=')
        {
            let var: u32 = var.trim().parse().map_err(|_| "an aperture macro sets a variable with no number".to_string())?;
            let v = eval(expr, &vars)?;
            vars.insert(var, v);
            continue;
        }
        let words: Vec<f64> = prim.split(',').map(|w| eval(w, &vars)).collect::<Result<_, _>>()?;
        let code = words.first().copied().unwrap_or(-1.0);
        let arg = |k: usize| words.get(k).copied().unwrap_or(0.0);
        let dark = arg(1) != 0.0;
        let shape: Option<Pline> = match code as i64 {
            1 => circle(turn(Vec2::new(arg(3), arg(4)), arg(5)), arg(2).abs() / 2.0),
            20 => {
                let (a, b, w) = (Vec2::new(arg(3), arg(4)), Vec2::new(arg(5), arg(6)), arg(2).abs());
                let len = (b.x - a.x).det_hypot(b.y - a.y);
                if len <= 1e-12 {
                    None
                } else {
                    let (nx, ny) = (-(b.y - a.y) / len * w / 2.0, (b.x - a.x) / len * w / 2.0);
                    let at = |p: Vec2, s: f64| turn(Vec2::new(p.x + s * nx, p.y + s * ny), arg(7));
                    polygon(&[at(a, -1.0), at(b, -1.0), at(b, 1.0), at(a, 1.0)])
                }
            }
            21 => rect(Vec2::new(arg(4), arg(5)), arg(2).abs(), arg(3).abs(), arg(6)),
            4 => {
                let count = arg(2).max(0.0) as usize;
                if count > MAX_OUTLINE_POINTS {
                    return Err(format!("an aperture macro outline has more than {MAX_OUTLINE_POINTS} points"));
                }
                // An outline lists the point it starts at and then `count` more. One that lists
                // fewer is broken, and building the points it leaves out would cost as much as
                // the ones it claims.
                let given = words.len().saturating_sub(3) / 2;
                if given < count + 1 {
                    return Err(format!("an aperture macro outline needs {} points and lists {given}", count + 1));
                }
                let deg = arg(5 + 2 * count);
                let pts: Vec<Vec2> = (0..=count).map(|k| turn(Vec2::new(arg(3 + 2 * k), arg(4 + 2 * k)), deg)).collect();
                polygon(&pts)
            }
            5 => {
                let n = arg(2).round();
                if (3.0..=12.0).contains(&n) {
                    let c = turn(Vec2::new(arg(3), arg(4)), arg(6));
                    regular(c, arg(5).abs() / 2.0, n as usize, arg(6))
                } else {
                    None
                }
            }
            7 => {
                // A thermal: a ring with two crossing gaps; its words have no exposure.
                let (c, outer, inner, gap, deg) = (Vec2::new(arg(1), arg(2)), arg(3).abs(), arg(4).abs(), arg(5).abs(), arg(6));
                let centre = turn(c, deg);
                if let Some(o) = circle(centre, outer / 2.0).and_then(|o| Island::new(o, Vec::new())) {
                    let mut ring = Area::default();
                    ring.add(o);
                    for cut in [circle(centre, inner / 2.0), rect(c, outer * 1.01, gap, deg), rect(c, gap, outer * 1.01, deg)].into_iter().flatten() {
                        ring.cut(&cut);
                    }
                    for i in ring.islands() {
                        area.add(i);
                    }
                }
                continue;
            }
            _ => {
                skipped = true;
                None
            }
        };
        let Some(shape) = shape else { continue };
        if dark {
            area.add(Island::new(shape, Vec::new()).ok_or("an aperture macro shape has no size")?);
        } else {
            area.cut(&shape);
        }
    }
    let islands = area.islands();
    if islands.is_empty() && skipped {
        return Err("an aperture macro uses only primitives this reader does not draw (moiré)".into());
    }
    Ok(islands)
}

/// A macro expression: numbers, `$n` variables, `+ - x /` with the usual precedence (`x` and
/// `X` multiply) and parentheses.
fn eval(expr: &str, vars: &HashMap<u32, f64>) -> Result<f64, String> {
    let chars: Vec<char> = expr.chars().filter(|c| !c.is_whitespace()).collect();
    let mut p = Expr { s: &chars, k: 0, vars, depth: 0 };
    let v = p.sum()?;
    if p.k != chars.len() || !v.is_finite() {
        return Err(format!("an aperture macro has an expression that cannot be read: `{}`", expr.chars().take(40).collect::<String>()));
    }
    Ok(v)
}

struct Expr<'a> {
    s: &'a [char],
    k: usize,
    vars: &'a HashMap<u32, f64>,
    depth: usize,
}

impl Expr<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.k).copied()
    }

    fn sum(&mut self) -> Result<f64, String> {
        let mut v = self.product()?;
        while let Some(op @ ('+' | '-')) = self.peek() {
            self.k += 1;
            let r = self.product()?;
            v = if op == '+' { v + r } else { v - r };
        }
        Ok(v)
    }

    fn product(&mut self) -> Result<f64, String> {
        let mut v = self.unary()?;
        while let Some(op @ ('x' | 'X' | '/')) = self.peek() {
            self.k += 1;
            let r = self.unary()?;
            v = if op == '/' { if r == 0.0 { 0.0 } else { v / r } } else { v * r };
        }
        Ok(v)
    }

    fn unary(&mut self) -> Result<f64, String> {
        // Unary signs need no recursion: only the parity of the minus signs
        // affects the result. Parenthesized expressions retain their depth limit.
        let mut negative = false;
        while let Some(sign @ ('+' | '-')) = self.peek() {
            negative ^= sign == '-';
            self.k += 1;
        }
        let value = self.atom()?;
        Ok(if negative { -value } else { value })
    }

    fn atom(&mut self) -> Result<f64, String> {
        let bad = || "an aperture macro has an expression that cannot be read".to_string();
        match self.peek() {
            Some('(') => {
                self.depth += 1;
                if self.depth > MAX_DEPTH {
                    return Err(bad());
                }
                self.k += 1;
                let v = self.sum()?;
                if self.peek() != Some(')') {
                    return Err(bad());
                }
                self.k += 1;
                self.depth -= 1;
                Ok(v)
            }
            Some('$') => {
                self.k += 1;
                let start = self.k;
                while self.peek().is_some_and(|c| c.is_ascii_digit()) {
                    self.k += 1;
                }
                let n: String = self.s.get(start..self.k).unwrap_or(&[]).iter().collect();
                let n: u32 = n.parse().map_err(|_| bad())?;
                // An unset variable is 0, as the specification says.
                Ok(self.vars.get(&n).copied().unwrap_or(0.0))
            }
            Some(c) if c.is_ascii_digit() || c == '.' => {
                let start = self.k;
                while self.peek().is_some_and(|c| c.is_ascii_digit() || c == '.') {
                    self.k += 1;
                }
                let n: String = self.s.get(start..self.k).unwrap_or(&[]).iter().collect();
                n.parse().map_err(|_| bad())
            }
            _ => Err(bad()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unary_signs_preserve_expression_semantics() {
        let vars = HashMap::from([(1, 3.0)]);
        for (expression, expected) in [("-+-2", 2.0), ("--$1", 3.0), ("2x-+-3", 6.0), ("1-(-2)", 3.0), ("-+(2+3x4)", -14.0)] {
            assert_eq!(eval(expression, &vars).unwrap(), expected, "{expression}");
        }
        assert!(eval("-0", &vars).unwrap().is_sign_negative());
        assert!(eval("--0", &vars).unwrap().is_sign_positive());
        assert!(eval("+-", &vars).is_err());
        assert!(eval("-(", &vars).is_err());
        let too_deep = format!("{}1{}", "(".repeat(MAX_DEPTH + 1), ")".repeat(MAX_DEPTH + 1));
        assert!(eval(&too_deep, &vars).is_err());
    }

    #[test]
    fn long_unary_sign_sequence_is_iterative() {
        let vars = HashMap::new();
        let expression = format!("{}-2", "+-".repeat(100_000));
        assert_eq!(eval(&expression, &vars).unwrap(), -2.0);
    }
}

/// Parity and work-count tests for the spatial index in `Area` and the nesting in `region`: the
/// previous implementations are kept here as the reference, and the new ones must give the same
/// islands, bit for bit, in the same order.
#[cfg(test)]
mod scan_tests {
    use super::*;

    // ---- the reference: the scans as they were before the index ----

    #[derive(Default)]
    struct RefArea {
        islands: Vec<Island>,
        failed: usize,
    }

    impl RefArea {
        fn add(&mut self, new: Island) {
            let mut cur = new;
            let mut i = 0;
            while let Some(island) = self.islands.get(i) {
                probe::add(probe::EXAMINED, 1);
                probe::add(probe::OVERLAPS, 1);
                if island.overlaps(&cur)
                    && let Some(merged) = merge(island, &cur, &mut self.failed)
                {
                    cur = merged;
                    self.islands.swap_remove(i);
                    i = 0;
                    continue;
                }
                i += 1;
            }
            self.islands.push(cur);
        }

        fn cut(&mut self, p: &Pline) {
            let Some(e) = p.extents() else { return };
            let bounds = (Vec2::new(e.min_x, e.min_y), Vec2::new(e.max_x, e.max_y));
            let mut out = Vec::with_capacity(self.islands.len());
            for island in std::mem::take(&mut self.islands) {
                probe::add(probe::EXAMINED, 1);
                probe::add(probe::OVERLAPS, 1);
                if !boxes_overlap((island.lo, island.hi), bounds) {
                    out.push(island);
                    continue;
                }
                let r = island.outer.boolean(p, BooleanOp::Not);
                match r.result_info {
                    BooleanResultInfo::Disjoint => out.push(island),
                    BooleanResultInfo::InvalidInput => {
                        self.failed += 1;
                        out.push(island);
                    }
                    BooleanResultInfo::Pline1InsidePline2 | BooleanResultInfo::Overlapping => {}
                    BooleanResultInfo::Pline2InsidePline1 => {
                        if in_a_hole(&island, p) {
                            out.push(island);
                            continue;
                        }
                        let mut hole = p.clone();
                        let mut holes = Vec::new();
                        for h in island.holes {
                            let u = h.boolean(&hole, BooleanOp::Or);
                            match u.result_info {
                                BooleanResultInfo::Disjoint | BooleanResultInfo::InvalidInput => holes.push(h),
                                _ => {
                                    if let Some(joined) =
                                        u.pos_plines.into_iter().map(|q| q.pline).max_by(|x, y| x.area().abs().total_cmp(&y.area().abs()))
                                    {
                                        hole = joined;
                                    }
                                }
                            }
                        }
                        holes.push(hole);
                        out.extend(Island::new(island.outer, holes));
                    }
                    BooleanResultInfo::Intersected => {
                        let mut pieces: Vec<Island> = r.pos_plines.into_iter().filter_map(|q| Island::new(q.pline, Vec::new())).collect();
                        let (open, closed): (Vec<Pline>, Vec<Pline>) = island.holes.into_iter().partition(|h| touches(h, p));
                        for h in &open {
                            pieces = pieces.into_iter().flat_map(|piece| self.less(piece, h)).collect();
                        }
                        for h in closed {
                            let at = h.at(0).pos();
                            if let Some(piece) = pieces.iter_mut().find(|q| q.outer.winding_number(at) != 0) {
                                piece.holes.push(h);
                            }
                        }
                        out.extend(pieces);
                    }
                }
            }
            self.islands = out;
        }

        fn less(&mut self, piece: Island, h: &Pline) -> Vec<Island> {
            let r = piece.outer.boolean(h, BooleanOp::Not);
            match r.result_info {
                BooleanResultInfo::Disjoint => vec![piece],
                BooleanResultInfo::InvalidInput => {
                    self.failed += 1;
                    vec![piece]
                }
                BooleanResultInfo::Pline1InsidePline2 | BooleanResultInfo::Overlapping => Vec::new(),
                BooleanResultInfo::Pline2InsidePline1 => {
                    let mut piece = piece;
                    piece.holes.push(h.clone());
                    vec![piece]
                }
                BooleanResultInfo::Intersected => r.pos_plines.into_iter().filter_map(|q| Island::new(q.pline, Vec::new())).collect(),
            }
        }
    }

    /// The nesting of `region` as it was: the area recomputed in the sort, every larger contour
    /// tested, and the parent looked up by a scan.
    fn ref_nest(mut loops: Vec<Pline>) -> Vec<Island> {
        loops.sort_by(|a, b| b.area().abs().total_cmp(&a.area().abs()));
        let depth_parent: Vec<(usize, Option<usize>)> = (0..loops.len())
            .map(|i| {
                let Some(p) = loops.get(i) else { return (0, None) };
                let at = p.at(0).pos();
                let around: Vec<usize> = (0..i)
                    .filter(|j| {
                        probe::add(probe::WINDING, 1);
                        loops.get(*j).is_some_and(|q| q.winding_number(at) != 0)
                    })
                    .collect();
                (around.len(), around.last().copied())
            })
            .collect();
        let mut islands: Vec<(usize, Island)> = Vec::new();
        for (i, p) in loops.iter().enumerate() {
            let Some(&(depth, parent)) = depth_parent.get(i) else { continue };
            if depth % 2 == 0 {
                islands.extend(Island::new(p.clone(), Vec::new()).map(|isl| (i, isl)));
            } else if let Some(parent) = parent
                && let Some((_, isl)) = islands.iter_mut().find(|(k, _)| *k == parent)
            {
                isl.holes.push(p.clone());
            }
        }
        islands.into_iter().map(|(_, i)| i).collect()
    }

    // ---- fixtures ----

    struct Rng(u64);

    impl Rng {
        fn step(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn unit(&mut self) -> f64 {
            (self.step() >> 11) as f64 / (1u64 << 53) as f64
        }

        fn between(&mut self, lo: f64, hi: f64) -> f64 {
            lo + (hi - lo) * self.unit()
        }

        fn below(&mut self, n: usize) -> usize {
            (self.step() % n.max(1) as u64) as usize
        }
    }

    fn v(x: f64, y: f64) -> Vec2 {
        Vec2::new(x, y)
    }

    fn island(p: Option<Pline>) -> Island {
        Island::new(p.expect("a contour"), Vec::new()).expect("an island")
    }

    /// A rectangle about `c`, turned about its own centre.
    fn rect_at(c: Vec2, w: f64, h: f64, deg: f64) -> Option<Pline> {
        let mut p = rect(Vec2::new(0.0, 0.0), w, h, deg)?;
        p.translate_mut(c.x, c.y);
        Some(p)
    }

    /// A random pad at `c` of about `r`: a circle, a rectangle, a rotated polygon, an obround, or a
    /// ring (a circle with a hole). `None` when the numbers are too extreme to make one.
    fn try_pad(rng: &mut Rng, c: Vec2, r: f64) -> Option<Island> {
        match rng.below(5) {
            0 => Island::new(circle(c, r)?, Vec::new()),
            1 => {
                let h = r * rng.between(0.8, 2.0);
                Island::new(rect_at(c, r * 2.0, h, rng.between(0.0, 90.0))?, Vec::new())
            }
            2 => {
                let n = 3 + rng.below(6);
                Island::new(regular(c, r, n, rng.between(0.0, 90.0))?, Vec::new())
            }
            3 => Island::new(stadium(v(c.x - r, c.y), v(c.x + r, c.y), r * 0.5)?, Vec::new()),
            _ => Island::new(circle(c, r)?, circle(c, r * 0.5).into_iter().collect()),
        }
    }

    fn pad(rng: &mut Rng, c: Vec2, r: f64) -> Island {
        try_pad(rng, c, r).expect("a pad")
    }

    #[derive(Clone)]
    enum Op {
        Add(Island),
        Cut(Pline),
    }

    fn bits(p: &Pline, out: &mut Vec<u64>) {
        out.push(p.vertex_count() as u64);
        for k in 0..p.vertex_count() {
            let q = p.at(k);
            out.extend([q.x.to_bits(), q.y.to_bits(), q.bulge.to_bits()]);
        }
    }

    fn island_bits(islands: &[Island]) -> Vec<Vec<u64>> {
        islands
            .iter()
            .map(|i| {
                let mut out = vec![i.lo.x.to_bits(), i.lo.y.to_bits(), i.hi.x.to_bits(), i.hi.y.to_bits(), i.holes.len() as u64];
                bits(&i.outer, &mut out);
                i.holes.iter().for_each(|h| bits(h, &mut out));
                out
            })
            .collect()
    }

    /// Run the operations on both; the islands (order, vertices, holes) and the failure count must
    /// agree bit for bit. Returns `(reference counts, new counts, island count)`.
    fn parity(ops: &[Op], what: &str) -> ([u64; 4], [u64; 4], usize) {
        probe::take();
        let mut old = RefArea::default();
        for op in ops {
            match op {
                Op::Add(i) => old.add(i.clone()),
                Op::Cut(p) => old.cut(p),
            }
        }
        let before = probe::take();
        let mut new = Area::default();
        for op in ops {
            match op {
                Op::Add(i) => new.add(i.clone()),
                Op::Cut(p) => new.cut(p),
            }
        }
        let after = probe::take();
        assert_eq!(old.failed, new.failed, "{what}: failed steps");
        assert_eq!(island_bits(&old.islands), island_bits(&new.islands), "{what}: islands");
        (before, after, new.islands.len())
    }

    fn scatter(rng: &mut Rng, n: usize, board: f64, r: (f64, f64)) -> Vec<Op> {
        (0..n)
            .map(|_| {
                let c = v(rng.between(0.0, board), rng.between(0.0, board));
                {
                    let radius = rng.between(r.0, r.1);
                    Op::Add(pad(rng, c, radius))
                }
            })
            .collect()
    }

    fn cuts(rng: &mut Rng, n: usize, board: f64, r: (f64, f64)) -> Vec<Op> {
        (0..n)
            .map(|_| {
                let c = v(rng.between(0.0, board), rng.between(0.0, board));
                let r = rng.between(r.0, r.1);
                Op::Cut(match rng.below(3) {
                    0 => circle(c, r).expect("circle"),
                    1 => rect_at(c, r * 2.0, r * 1.3, rng.between(0.0, 90.0)).expect("rect"),
                    _ => regular(c, r, 5, rng.between(0.0, 90.0)).expect("polygon"),
                })
            })
            .collect()
    }

    // ---- parity ----

    #[test]
    fn add_matches_the_reference_on_random_pads() {
        for (seed, board, r) in [(1, 200.0, (0.4, 1.2)), (2, 60.0, (0.4, 1.5)), (3, 25.0, (0.3, 1.0)), (4, 12.0, (0.3, 1.2))] {
            let mut rng = Rng(seed);
            let ops = scatter(&mut rng, 250, board, r);
            parity(&ops, &format!("seed {seed}"));
        }
    }

    #[test]
    fn add_matches_the_reference_on_chains_that_overlap() {
        for order in 0..3 {
            let mut rng = Rng(10 + order);
            let mut pads: Vec<Island> = (0..120).map(|k| pad(&mut rng, v(k as f64 * 0.9, (k % 7) as f64 * 0.2), 1.0)).collect();
            match order {
                1 => pads.reverse(),
                2 => {
                    for k in (1..pads.len()).rev() {
                        let j = rng.below(k + 1);
                        pads.swap(k, j);
                    }
                }
                _ => {}
            }
            let ops: Vec<Op> = pads.into_iter().map(Op::Add).collect();
            let (_, _, n) = parity(&ops, &format!("chain order {order}"));
            assert!(n < 120, "the chain joined: {n} islands");
        }
    }

    #[test]
    fn add_matches_the_reference_when_one_pad_bridges_many() {
        let mut rng = Rng(21);
        // A grid of small pads, apart, then long bars across them: each bar joins a row.
        let mut ops: Vec<Op> = Vec::new();
        for gx in 0..10 {
            for gy in 0..10 {
                ops.push(Op::Add(island(circle(v(gx as f64 * 3.0, gy as f64 * 3.0), 0.8))));
            }
        }
        for gy in 0..10 {
            ops.push(Op::Add(island(rect(v(13.5, gy as f64 * 3.0), 30.0, 0.5, 0.0))));
        }
        ops.extend(scatter(&mut rng, 60, 30.0, (0.3, 0.9)));
        let (_, _, n) = parity(&ops, "bridges");
        assert!(n < 160);
    }

    #[test]
    fn cut_matches_the_reference() {
        for (seed, board) in [(31, 80.0), (32, 30.0), (33, 12.0)] {
            let mut rng = Rng(seed);
            let mut ops = scatter(&mut rng, 200, board, (0.5, 1.5));
            ops.extend(cuts(&mut rng, 150, board, (0.2, 1.6)));
            // A few cuts that reach many islands, and one that takes everything.
            ops.extend(cuts(&mut rng, 3, board, (board * 0.2, board * 0.4)));
            parity(&ops, &format!("cut seed {seed}"));
        }
    }

    #[test]
    fn interleaved_add_and_cut_match_the_reference() {
        for seed in 40..46 {
            let mut rng = Rng(seed);
            let mut ops = Vec::new();
            for _ in 0..40 {
                ops.extend(scatter(&mut rng, 8, 30.0, (0.4, 1.4)));
                ops.extend(cuts(&mut rng, 3, 30.0, (0.2, 1.2)));
            }
            parity(&ops, &format!("mixed seed {seed}"));
        }
    }

    #[test]
    fn extreme_coordinates_match_the_reference() {
        let mut rng = Rng(51);
        let mut ops = Vec::new();
        for (scale, offset) in [(1.0, 0.0), (1e-3, 0.0), (1.0, 1e4), (1e3, -1e7), (1e30, 1e34), (1e110, -5e114)] {
            for k in 0..30 {
                // Past 1e30 the library's own tolerances cannot join shapes (its debug checks
                // refuse), so those pads sit apart on a grid.
                let c = if scale >= 1e30 {
                    v(offset + (k % 6) as f64 * 8.0 * scale, offset + (k / 6) as f64 * 8.0 * scale)
                } else {
                    v(offset + rng.between(0.0, 40.0) * scale, offset + rng.between(0.0, 40.0) * scale)
                };
                let radius = rng.between(0.4, 1.4) * scale;
                ops.extend(try_pad(&mut rng, c, radius).map(Op::Add));
            }
        }
        // One island whose box is not finite, and one that covers the lot.
        let mut wild = pad(&mut rng, v(5.0, 5.0), 1.0);
        wild.lo = v(f64::NEG_INFINITY, f64::NEG_INFINITY);
        wild.hi = v(f64::INFINITY, 20.0);
        ops.push(Op::Add(wild));
        ops.push(Op::Add(island(rect(v(0.0, 0.0), 1e6, 1e6, 0.0))));
        ops.push(Op::Add(island(circle(v(1e4, 1e4), 3.0))));
        for _ in 0..20 {
            ops.extend(cuts(&mut rng, 1, 40.0, (0.2, 3.0)));
        }
        ops.push(Op::Cut(rect(v(0.0, 0.0), 1e6, 1e6, 0.0).expect("rect")));
        parity(&ops, "extreme coordinates");
    }

    /// A contour of the given kind around `c`, with an area that depends on `r` alone.
    fn ring(kind: usize, c: Vec2, r: f64) -> Pline {
        if kind == 0 { circle(c, r).expect("circle") } else { rect(c, r * 2.0, r * 2.0, 0.0).expect("rect") }
    }

    /// Cells of nested contours (up to `depth` deep), the radii the same in every cell, so the
    /// areas tie across cells; shuffled.
    fn nested_cells(rng: &mut Rng, cells: usize, depth: usize, pitch: f64, offset: f64) -> Vec<Pline> {
        let mut loops = Vec::new();
        for k in 0..cells {
            let c = v(offset + (k % 24) as f64 * pitch, offset + (k / 24) as f64 * pitch);
            for d in 0..1 + rng.below(depth) {
                loops.push(ring((d + 1) % 2, c, pitch * [0.45, 0.31, 0.2, 0.14, 0.09, 0.06].get(d).copied().unwrap_or(0.04)));
            }
        }
        for k in (1..loops.len()).rev() {
            let j = rng.below(k + 1);
            loops.swap(k, j);
        }
        loops
    }

    fn assert_nest_parity(loops: Vec<Pline>, what: &str) -> ([u64; 4], [u64; 4]) {
        probe::take();
        let old = ref_nest(loops.clone());
        let before = probe::take();
        let new = nest(loops);
        let after = probe::take();
        assert_eq!(island_bits(&old), island_bits(&new), "{what}");
        (before, after)
    }

    #[test]
    fn nesting_matches_the_reference() {
        for (seed, depth, offset) in [(61, 5, 0.0), (62, 3, 1e4), (63, 6, -1e5), (64, 1, 0.0), (65, 4, 3e5)] {
            let mut rng = Rng(seed);
            let loops = nested_cells(&mut rng, 120, depth, 10.0, offset);
            assert_nest_parity(loops, &format!("nesting seed {seed}"));
        }
    }

    #[test]
    fn nesting_matches_the_reference_when_areas_tie_and_contours_touch() {
        let mut loops = Vec::new();
        // Equal squares side by side, sharing edges, and the same square twice.
        for k in 0..30 {
            loops.push(rect(v(k as f64 * 2.0, 0.0), 2.0, 2.0, 0.0).expect("rect"));
        }
        loops.push(rect(v(0.0, 0.0), 2.0, 2.0, 0.0).expect("rect"));
        // A contour whose first point lies on another's border, and ones around it.
        loops.push(rect(v(100.0, 0.0), 8.0, 8.0, 0.0).expect("rect"));
        loops.push(rect(v(102.0, 0.0), 4.0, 4.0, 0.0).expect("rect"));
        loops.push(rect(v(104.0, 0.0), 4.0, 4.0, 0.0).expect("rect"));
        loops.push(circle(v(100.0, 0.0), 4.0).expect("circle"));
        loops.push(circle(v(100.0, 0.0), 4.0).expect("circle"));
        let mut rng = Rng(71);
        for k in (1..loops.len()).rev() {
            let j = rng.below(k + 1);
            loops.swap(k, j);
        }
        assert_nest_parity(loops, "ties and contacts");
    }

    #[test]
    fn region_with_a_cut_in_still_makes_one_island_with_a_hole() {
        let sq = |x: f64, y: f64, s: f64| [v(x, y), v(x + s, y), v(x + s, y + s), v(x, y + s)];
        let (outer, inner) = (sq(0.0, 0.0, 10.0), sq(3.0, 3.0, 4.0));
        let mut segs: Vec<Seg> = Vec::new();
        for k in 0..4 {
            segs.push(Seg::Line(outer[k], outer[(k + 1) % 4]));
        }
        // A cut-in line there and back, around the inner square.
        segs.push(Seg::Line(outer[0], inner[0]));
        for k in 0..4 {
            segs.push(Seg::Line(inner[k], inner[(k + 1) % 4]));
        }
        segs.push(Seg::Line(inner[0], outer[0]));
        let islands = region(&segs);
        assert_eq!(islands.len(), 1);
        assert_eq!(islands[0].holes.len(), 1);
    }

    #[test]
    fn copper_under_two_overlapping_holes_comes_back_once() {
        let mut area = Area::default();
        area.add(island(rect_at(v(5.0, 5.0), 10.0, 10.0, 0.0)));
        // Two holes of 4 by 4 that share 2 by 3.5.
        let mut clear = island(rect_at(v(5.0, 5.0), 8.0, 8.0, 0.0));
        clear.holes = [v(4.0, 5.0), v(6.0, 5.5)].into_iter().filter_map(|c| rect_at(c, 4.0, 4.0, 0.0)).collect();
        area.erase(&clear);
        let islands = area.islands();
        assert_eq!(islands.len(), 2);
        assert_eq!(islands[0].holes.len(), 1);
        assert!((islands[0].holes[0].area().abs() - 64.0).abs() < 1e-9);
        assert!((islands[1].outer.area().abs() - 25.0).abs() < 1e-9 && islands[1].holes.is_empty());
    }

    // ---- the work the scans do ----

    #[test]
    fn add_looks_at_few_islands_when_pads_are_apart() {
        let mut rng = Rng(81);
        let n = 1024;
        let ops: Vec<Op> = (0..n)
            .map(|k| {
                let radius = rng.between(0.6, 1.2);
                Op::Add(pad(&mut rng, v((k % 32) as f64 * 8.0, (k / 32) as f64 * 8.0), radius))
            })
            .collect();
        let (old, new, islands) = parity(&ops, "disjoint pads");
        assert_eq!(islands, n);
        println!("add, {n} disjoint pads: reference {old:?}, indexed {new:?}");
        assert_eq!(old[probe::EXAMINED], (n * (n - 1) / 2) as u64);
        assert!(new[probe::EXAMINED] * 50 < old[probe::EXAMINED], "indexed {} vs reference {}", new[probe::EXAMINED], old[probe::EXAMINED]);
        assert_eq!(new[probe::OVERLAPS], new[probe::EXAMINED]);
    }

    #[test]
    fn cut_looks_at_few_islands() {
        let mut rng = Rng(82);
        let n = 1024;
        let mut ops: Vec<Op> = (0..n)
            .map(|k| {
                let radius = rng.between(0.6, 1.2);
                Op::Add(pad(&mut rng, v((k % 32) as f64 * 8.0, (k / 32) as f64 * 8.0), radius))
            })
            .collect();
        let adds = ops.len();
        ops.extend((0..n).map(|k| {
            let c = v((k * 7 % 32) as f64 * 8.0 + 0.3, (k * 11 % 32) as f64 * 8.0);
            Op::Cut(circle(c, 0.4).expect("circle"))
        }));
        let (old, new, _) = parity(&ops, "cuts");
        println!("{adds} pads then {n} cuts: reference {old:?}, indexed {new:?}");
        assert!(new[probe::EXAMINED] * 20 < old[probe::EXAMINED], "indexed {} vs reference {}", new[probe::EXAMINED], old[probe::EXAMINED]);
    }

    #[test]
    fn nesting_tests_few_contours() {
        let mut rng = Rng(83);
        let loops = nested_cells(&mut rng, 200, 3, 10.0, 0.0);
        let n = loops.len();
        let (old, new) = assert_nest_parity(loops, "many nested cells");
        println!("nesting {n} contours: reference {old:?}, swept {new:?}");
        assert_eq!(old[probe::WINDING], (n * (n - 1) / 2) as u64);
        assert!(new[probe::WINDING] * 20 < old[probe::WINDING], "swept {} vs reference {}", new[probe::WINDING], old[probe::WINDING]);
    }

    /// Counts and times before and after, at the sizes of the issue. Run with
    /// `cargo test --profile profiling -p solidcraft-io --lib gerber_area::scan_tests::bench -- --ignored --nocapture`.
    #[test]
    #[ignore = "benchmark: prints counts and times"]
    fn bench() {
        use std::time::Instant;
        for n in [1024usize, 2048, 4096] {
            let side = (n as f64).sqrt().ceil() as usize;
            let mut rng = Rng(90);
            let pads: Vec<Op> = (0..n)
                .map(|k| {
                    let radius = rng.between(0.6, 1.2);
                    Op::Add(pad(&mut rng, v((k % side) as f64 * 8.0, (k / side) as f64 * 8.0), radius))
                })
                .collect();
            let mut with_cuts = pads.clone();
            with_cuts.extend((0..n).map(|k| {
                let c = v((k * 7 % side) as f64 * 8.0 + 0.3, (k * 11 % side) as f64 * 8.0);
                Op::Cut(circle(c, 0.4).expect("circle"))
            }));
            for (name, ops, count) in [("add", &pads, n), ("cut", &with_cuts, n)] {
                probe::take();
                let t = Instant::now();
                let mut old = RefArea::default();
                for op in ops.iter() {
                    match op {
                        Op::Add(i) => old.add(i.clone()),
                        Op::Cut(p) => old.cut(p),
                    }
                }
                let t_old = t.elapsed();
                let c_old = probe::take();
                let t = Instant::now();
                let mut new = Area::default();
                for op in ops.iter() {
                    match op {
                        Op::Add(i) => new.add(i.clone()),
                        Op::Cut(p) => new.cut(p),
                    }
                }
                let t_new = t.elapsed();
                let c_new = probe::take();
                assert_eq!(island_bits(&old.islands), island_bits(&new.islands));
                assert_eq!(old.failed, new.failed);
                println!(
                    "BENCH {name} N={count}: reference examined={} overlaps={} time={t_old:?} | indexed examined={} overlaps={} grid_probes={} time={t_new:?}",
                    c_old[0], c_old[1], c_new[0], c_new[1], c_new[3]
                );
            }
        }
        for l in [512usize, 1024, 2048] {
            let mut rng = Rng(91);
            let loops = nested_cells(&mut rng, l / 2, 3, 10.0, 0.0);
            let n = loops.len();
            probe::take();
            let t = Instant::now();
            let old = ref_nest(loops.clone());
            let t_old = t.elapsed();
            let c_old = probe::take();
            let t = Instant::now();
            let new = nest(loops);
            let t_new = t.elapsed();
            let c_new = probe::take();
            assert_eq!(island_bits(&old), island_bits(&new));
            println!("BENCH region L={n}: reference winding={} time={t_old:?} | swept winding={} time={t_new:?}", c_old[2], c_new[2]);
        }
    }
}
