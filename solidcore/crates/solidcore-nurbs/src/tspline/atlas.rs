//! T-spline atlases: a cage of several rectangular charts glued side to side.
//! [`TSpline::from_charts`] checks one as data and builds its
//! surface. A cage of one chart and no joins is the plain T-spline of [`TSpline::new`], bit for bit,
//! and keeps no atlas.
//!
//! # Charts and joins
//!
//! A chart is a rectangle of index lines, a T-mesh of its own ([`ChartDef`]). A [`Join`] glues one
//! chart's whole side to another's, or to the opposite side of the same chart (a ring of one
//! chart), by the turn by a multiple of 90° that makes the two sides face each other and a shift:
//! the map is isometric and orientation-preserving, so a side walked anticlockwise round its chart
//! is the other side walked clockwise round its own. The data names sides only, so every join is
//! orientation-preserving by construction. A joined side has no frame lines; a side that is not
//! joined is a side of the sheet and has its `(p − 1)/2`. Joins are conforming: the lines across one
//! joined side are the lines across the other, in order, each meeting the side at a cage point of
//! both charts.
//!
//! # Knot classes
//!
//! The lines across a join are one line of the sheet in two charts: a *class*, by union over every
//! join (through several charts, and round a ring back onto itself). A value is saved once, on the
//! class's lowest chart, and the other members are `None` and derived by the join maps
//! ([`TSpline::chart_defs`] writes them so). Each chart saves its first line each way, its origin,
//! which fixes the shift of every join map into it: a member of chart `B` carried from line `a` of
//! chart `A` is `o_B ± (v_A(a) − v_A(a₀))`, `o_B` the origin and `a₀` the line of `A` that meets it,
//! `−` where the two sides run opposite ways. Values are carried until nothing more can be (a
//! fixpoint over the joins); then every pair of lines across every join is compared: a value
//! derived through one path and saved, or derived through another (round a ring, the closing
//! join), must agree to the rounding of the two derivations. Each value carries a bound `e` of its
//! distance from the exact value the saved ones give (Higham, *Accuracy and Stability of Numerical
//! Algorithms*, §2.2: `|fl(x ∘ y) − x ∘ y| ≤ u |x ∘ y|`): with `x̂ = fl(â − â₀)` and `v̂ = fl(ô ±
//! x̂)`, `|v̂ − v| ≤ e_o + e_a + e_a₀ + γ₂ (|ô| + |â| + |â₀|)`, and a factor `1 + γ₄` covers that sum's
//! own roundings. Two values of one line agree when `|v̂₁ − v̂₂| ≤ (e₁ + e₂)(1 + γ₄)`; a saved value is
//! exact (`e = 0`). So a saved value where the convention would derive one is taken and checked the
//! same way. A derived value out of order in its chart is refused. A line that meets a join at a
//! star point (an end of the join) is not the line across there, but another spoke: it keeps its
//! own key, though the two values, the join's position there, are one class.
//!
//! # Points
//!
//! The charts' vertices are identified through the joins by union–find; the sheet's points are the
//! classes, numbered in the order they first appear when chart 0's vertices are scanned in
//! [`TMesh::vertices`] order, then chart 1's, and so on. The order is derived, never stored.
//!
//! # Corners and rings
//!
//! The charts round each chart corner make one fan: a closed cycle of four inside the sheet, or an
//! open fan of one or two on its side. A closed fan of 3, or of 5 to [`MAX_VALENCE`], is a star
//! point (the `star_atlas` module), which needs degree 3 or 1 both ways; an open fan of three or
//! more is a slit or a reflex corner, refused as not yet built, naming its point. A star
//! point's sectors are read round it anticlockwise: a chart corner's first side is its spoke `k`
//! and the side the walk crosses its spoke `k + 1` (`corner_sides`). A *ring* is a cycle of joins
//! round a hole. A blending function
//! of degree `p` has `p + 2` knots, `(p + 1)/2` crossings each side of its own line. When every ray
//! round a ring crosses at least `p + 2` lines, they are distinct lines and its support (`p + 1`
//! spans) never meets itself; with fewer, its knot vector would name one line at two places and the
//! function would wrap onto itself. That is the ring rule, checked on the functions themselves: no
//! blending function that meets a chart has knots along one direction naming one sheet line at
//! two places of the chart's extended chart (below). T-junction extensions span `⌈p/2⌉ + ⌊p/2⌋ = p`
//! crossings, so they cannot wrap either. A ring whose charts turn round it (a line class that comes
//! back as another line of the same chart) is a cone round the hole, refused as not yet built.
//!
//! # Rays and the extended chart
//!
//! Each chart's surface is evaluated on its *extended chart*, a planar T-spline made once with the
//! atlas and never saved: the chart, its neighbours unfolded across each joined side (turned into
//! its frame: a turn negates and reverses an axis, which keeps every knot interval exactly), the
//! diagonal chart at each regular 4-chart corner, and so on outward, grown side by side until every
//! function whose support meets the chart reads its whole knot vector inside the copy (no ray of it
//! leaves the copy through a cut side, `Grid::ray_exits`). A side of the copy that is not the
//! sheet's is cut there with no frame lines; only functions that do not meet the chart read past
//! it. The charts round a chart lie in rows and columns (every fan is of 1, 2 or 4), so the copy is
//! a grid of blocks. Its lines keep the chart's own values; a neighbour's lines are the running sums
//! of their own intervals from the line they share with the chart, and a line of a block that
//! crosses no join is placed by its interval from the shared line before it (two blocks' lines of
//! one value are one line of the copy). So a ray through a join reads knot intervals, each in the
//! chart that holds it, summed in the anchor's chart; through a 4-chart corner it goes straight on
//! into the diagonal chart; through a sheet side it repeats the frame line, as on one chart. Along a
//! join the two charts' intervals are one class, so the surface is C² across joins to the rounding
//! of the sums. A ring's unfolding holds copies of a chart, which is fine in a working copy.
//!
//! # Star points in the extended chart
//!
//! Round a star point the charts do not lie in rows and columns. The copy's blocks are still a
//! grid, placed as before (the centre's row, then each column up and down from it), but a block
//! whose corner nearest the centre is a star point is a *stand-in*, and so is every block placed
//! beyond a stand-in: it fills the quadrant that does not exist round the star point (or round a
//! star point at a neighbour's far corner). A stand-in has no chart: its columns are the lines
//! across the side it shares with the block below or above it nearer the centre's row, and its rows
//! those across the side it shares with the block beside it nearer the centre's column, each a whole
//! line of the stand-in; its points are the star point's own point with weight 1 where no chart has
//! a point, so the copy is deterministic. By rule (Z) those lines are even at the star point's
//! spacing `d` next to it, so a ray along a spoke through the star point reads even steps, as the
//! design's atlas rays do. Stand-ins never shape a core rectangle: a stand-in anchored in the missing
//! quadrant has its support within `3 d` of the star point and meets the chart's domain only in its
//! star square, whose face is FP's, and every other stand-in's support meets the domain in no area.
//! Each copy line carries the bound of its value's distance from the exact one: a chart's own
//! line its saved bound, a running sum `fl(b + (a − z))` the bound `(e_b + e_a + e_z + γ₂ (|b| + |a| +
//! |z|))(1 + γ₄)`; rule (Z) compares the copy's knot intervals with them.
//! Analysis-suitability is read on the copies: a copy is a local unfolding of the atlas, so an
//! extension that meets another there meets it on the atlas (one cut short at a cut side only
//! meets less). The closure ([`TSpline::closed_to_suitable`]) reads the same scan of every copy
//! and closes the T-junction it finds in its own chart, mapped back through the block that holds
//! it, so the two never disagree.
//!
//! # Faces
//!
//! [`TSpline::sheet_faces`] gives one tensor face per chart, cut from its extended chart's
//! one-tensor form ([`TSpline::as_one_tensor`]: today's rule and work limit) to the chart's domain.
//! Its corners are cage points, keyed by their sheet-wide classes, and each side by its sheet line's
//! class (the lines across joins and the joined sides' own lines identified), so an edge is `(key,
//! key, line)`. A chart whose copy cannot be made one tensor is refused as
//! not yet built: its Bézier elements would meet a join at points that are not cage points, which
//! have no sheet-wide key yet.
//!
//! # Work limits
//!
//! An extended chart is a planar T-spline and takes its limits: its grid within
//! `MAX_GRID_POINTS` and `MAX_INDEX_LINES`, and its one-tensor form within refinement's step
//! accounting, made on the whole copy (the copy is a few charts round one, so that is the chart's
//! own work times a small factor). Like refinement's, these count operations, so a given atlas
//! builds or is too large on every run and every machine; an atlas whose copies pass them is
//! refused as too large, by name, never cut short.
//!
//! Not built here (named refusals): slits and reflex corners, closed sheets and Bézier
//! elements of an atlas. Sides of an atlas attach along their runs (the `attach` module's `run`
//! notes), and an atlas refines across its joins (the `cage` module's `refine_atlas` notes,
//! `extended_with` and `line_maps` here).

use std::collections::btree_map::Entry;
use std::collections::BTreeMap;

use super::attach::restrict;
use super::mesh::{Grid, TMesh, MAX_GRID_POINTS};
use super::sheet::{edge_floors, from_surface, SheetFace, SideCut, SidePoint};
use super::star_atlas::{self, StarData};
use super::{
    check_chart, check_degree, grid_domain, invalid, sheet_frames, sides_in, Blend, Cut, Dir,
    Segment, Side, SplineError, SplineResult, TSpline,
};
use crate::spline::NurbsSurface;
use crate::MAX_SPLINE_DEGREE;
use cad_geom::bezier::HPoint;
use cad_geom::interval::gamma;
use cad_geom::prelude::*;
use cad_values::Vec3;

/// Most charts in an atlas.
pub const MAX_CHARTS: usize = 64;
/// Most charts round one point: a star point's largest valence (a format limit).
pub const MAX_VALENCE: usize = 16;
/// Most control points of a cage: the saved format's limit, which the n-gon start and the ring
/// splits an edit needs are held to.
pub const MAX_POINTS: usize = 1 << 14;
/// The sheet-wide point of a stand-in vertex of an extended chart (module notes): none.
pub(super) const STAND_IN: usize = usize::MAX;

/// One chart of an atlas as saved: its index lines' values, `None` where the value is carried from
/// a lower chart through a join (module notes), and its runs of edges, as
/// [`TMesh::from_segments`] takes them.
#[derive(Clone, Debug, PartialEq)]
pub struct ChartDef {
    /// The values of its columns.
    pub s: Vec<Option<f64>>,
    /// The values of its rows.
    pub t: Vec<Option<f64>>,
    /// Its runs of edges.
    pub segments: Vec<Segment>,
}

/// A join: chart `a.0`'s side `a.1` glued to chart `b.0`'s side `b.1` (module notes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Join {
    /// One chart and its side.
    pub a: (usize, Side),
    /// The other chart and its side.
    pub b: (usize, Side),
}

/// A line the closure to analysis-suitability added ([`TSpline::closed_to_suitable`]): in chart
/// `chart`, running along `along` at the value `at` of the other parameter, over `range` along it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AddedLine {
    /// The chart it is in.
    pub chart: usize,
    /// The parameter it runs along: [`Dir::S`] for a row.
    pub along: Dir,
    /// The value of the other parameter on it.
    pub at: f64,
    /// Where it runs, along it.
    pub range: [f64; 2],
}

/// A side's outward direction in quarter turns anticlockwise from `+s`.
fn quarter(side: Side) -> u8 {
    match side {
        Side::S1 => 0,
        Side::T1 => 1,
        Side::S0 => 2,
        Side::T0 => 3,
    }
}

/// The side facing `q` quarter turns anticlockwise from `+s`.
fn facing(q: u8) -> Side {
    match q % 4 {
        0 => Side::S1,
        1 => Side::T1,
        2 => Side::S0,
        _ => Side::T0,
    }
}

/// The quarter turns anticlockwise that carry side `b`'s chart into side `a`'s chart's frame with
/// `b` facing `a`.
pub(super) fn turn(a: Side, b: Side) -> u8 {
    (quarter(a) + 6 - quarter(b)) % 4
}

/// Whether side `b`, its chart turned by `r` quarter turns, runs along the same way as side `a`.
/// The relation is symmetric: `turn(b, a)` undoes `turn(a, b)`.
pub(super) fn same_way(a: Side, b: Side, r: u8) -> bool {
    let along = |x: Side| match x.along() {
        Dir::S => 0u8,
        Dir::T => 1u8,
    };
    (along(b) + r) % 4 == along(a)
}

/// A chart's sides' partners, in [`Side::ALL`] order: the chart and side joined to each.
type Sides = [Option<(usize, Side)>; 4];

fn partner(partners: &[Sides], chart: usize, side: Side) -> Option<(usize, Side)> {
    partners.get(chart)?.get(side.index()).copied().flatten()
}

/// `0` for [`Dir::S`] (columns, the values `s`), `1` for [`Dir::T`].
fn way(d: Dir) -> usize {
    match d {
        Dir::S => 0,
        Dir::T => 1,
    }
}

/// The point of `side` at `along` along it, as `(column, row)`.
fn on_side(g: &Grid, side: Side, along: usize) -> (usize, usize) {
    match side {
        Side::S0 => (0, along),
        Side::S1 => (g.ns().saturating_sub(1), along),
        Side::T0 => (along, 0),
        Side::T1 => (along, g.nt().saturating_sub(1)),
    }
}

/// The lines across `side` of `mesh` (those with a vertex on it), by their index along it. They
/// are lines of the direction `side.along()`.
fn crossings(mesh: &TMesh, side: Side) -> Vec<usize> {
    let g = &mesh.grid;
    let n = side.along().pick(g.ns(), g.nt());
    (0..n)
        .filter(|&a| {
            let (i, j) = on_side(g, side, a);
            mesh.vertex_at(i, j).is_some()
        })
        .collect()
}

/// The side's own line: its direction (a column is [`Dir::S`]) and index.
fn side_line(g: &Grid, side: Side) -> (Dir, usize) {
    match side {
        Side::S0 => (Dir::S, 0),
        Side::S1 => (Dir::S, g.ns().saturating_sub(1)),
        Side::T0 => (Dir::T, 0),
        Side::T1 => (Dir::T, g.nt().saturating_sub(1)),
    }
}

/// A refusal in chart `k`'s words.
fn in_chart(k: usize, e: SplineError) -> SplineError {
    match e {
        SplineError::Invalid(m) => SplineError::Invalid(format!("chart {k}: {m}")),
        SplineError::Unsupported(m) => SplineError::Unsupported(format!("chart {k}: {m}")),
        SplineError::TooLarge(m) => SplineError::TooLarge(format!("chart {k}: {m}")),
    }
}

/// The partners of every side, after checking the joins: indices in range, each side
/// joined once, a chart joined to itself only across opposite sides (which needs no turn), and a
/// quarter turn only with one degree both ways.
fn check_joins(degree: [usize; 2], count: usize, joins: &[Join]) -> SplineResult<Vec<Sides>> {
    if joins.len() > 2 * count {
        return invalid(format!(
            "{} joins for the {} sides of {count} charts",
            joins.len(),
            4 * count
        ));
    }
    let [p, q] = degree;
    let mut partners: Vec<Sides> = vec![[None; 4]; count];
    for (n, j) in joins.iter().enumerate() {
        let ((a, sa), (b, sb)) = (j.a, j.b);
        if a >= count || b >= count {
            return invalid(format!("join {n} names chart {} of {count}", a.max(b)));
        }
        if a == b && sb != sa.opposite() {
            return invalid(format!(
                "join {n} glues chart {a}'s side {sa:?} to its side {sb:?}: a chart joins itself only across opposite sides"
            ));
        }
        if turn(sa, sb) % 2 == 1 && p != q {
            return invalid(format!(
                "join {n} turns chart {b} by a quarter turn, which needs one degree both ways, not {degree:?}"
            ));
        }
        for (c, s) in [(a, sa), (b, sb)] {
            if partner(&partners, c, s).is_some() {
                return invalid(format!("chart {c}'s side {s:?} is joined more than once"));
            }
        }
        for ((c, s), other) in [((a, sa), (b, sb)), ((b, sb), (a, sa))] {
            if let Some(slot) = partners.get_mut(c).and_then(|x| x.get_mut(s.index())) {
                *slot = Some(other);
            }
        }
    }
    Ok(partners)
}

/// A side's frame counts in an atlas: a sheet side's where it is not joined, 0 where it is.
fn frames_of(degree: [usize; 2], partners: &[Sides], chart: usize) -> [usize; 4] {
    let mut out = [0; 4];
    for (side, (slot, f)) in Side::ALL
        .into_iter()
        .zip(out.iter_mut().zip(sheet_frames(degree)))
    {
        if partner(partners, chart, side).is_none() {
            *slot = f;
        }
    }
    out
}

/// A join's lines across, paired in order along the two sides (`(a's, b's)`, by their index along
/// each side), and whether the sides run the same way.
#[derive(Clone, Debug)]
struct Pairs {
    a: (usize, Side),
    b: (usize, Side),
    same: bool,
    lines: Vec<(usize, usize)>,
}

fn join_pairs(meshes: &[TMesh], joins: &[Join]) -> SplineResult<Vec<Pairs>> {
    let mut out = Vec::new();
    for (n, j) in joins.iter().enumerate() {
        let (Some(ma), Some(mb)) = (meshes.get(j.a.0), meshes.get(j.b.0)) else {
            return invalid(format!("join {n} names a chart that is not there"));
        };
        let (la, lb) = (crossings(ma, j.a.1), crossings(mb, j.b.1));
        if la.len() != lb.len() {
            return invalid(format!(
                "join {n}: chart {}'s side {:?} has {} lines across it and chart {}'s side {:?} has {}",
                j.a.0,
                j.a.1,
                la.len(),
                j.b.0,
                j.b.1,
                lb.len()
            ));
        }
        let same = same_way(j.a.1, j.b.1, turn(j.a.1, j.b.1));
        let lines = if same {
            la.into_iter().zip(lb).collect()
        } else {
            la.into_iter().zip(lb.into_iter().rev()).collect()
        };
        out.push(Pairs {
            a: j.a,
            b: j.b,
            same,
            lines,
        });
    }
    Ok(out)
}

/// A knot value and the bound of its distance from the exact value the saved values give (module
/// notes).
#[derive(Clone, Copy, Debug)]
struct Known {
    v: f64,
    e: f64,
}

/// A chart's lines' values each way, as far as they are known.
type ChartValues = [Vec<Option<Known>>; 2];

/// A join seen from one of its sides: values are carried from `src` into `dst`, the lines paired
/// `(src's, dst's)`.
struct Link {
    join: usize,
    src: (usize, Side),
    dst: (usize, Side),
    same: bool,
    lines: Vec<(usize, usize)>,
}

fn known_at(values: &[ChartValues], (chart, side): (usize, Side), along: usize) -> Option<Known> {
    values
        .get(chart)?
        .get(way(side.along()))?
        .get(along)
        .copied()
        .flatten()
}

/// The value of `link.dst`'s line carried from `link.src`'s line `from` (module notes).
fn carried(values: &[ChartValues], link: &Link, from: usize) -> Option<Known> {
    let &(reference, _) = link.lines.iter().find(|p| p.1 == 0)?;
    let o = known_at(values, link.dst, 0)?;
    let a = known_at(values, link.src, from)?;
    let a0 = known_at(values, link.src, reference)?;
    let diff = a.v - a0.v;
    let v = if link.same { o.v + diff } else { o.v - diff };
    let e = (o.e + a.e + a0.e + gamma(2) * (o.v.abs() + a.v.abs() + a0.v.abs())) * (1.0 + gamma(4));
    Some(Known { v, e })
}

/// Each chart's lines' values each way, with the bound of each one's distance from the exact
/// value its saved values give (module notes).
type Derived = Vec<([Vec<f64>; 2], [Vec<f64>; 2])>;

/// Every chart's line values, each way: saved or carried through joins, checked to agree across
/// every join and to be in order (module notes), with their rounding bounds.
fn derive_values(defs: &[ChartDef], pairs: &[Pairs]) -> SplineResult<Derived> {
    for (k, d) in defs.iter().enumerate() {
        if d.s.iter().chain(&d.t).flatten().any(|v| !v.is_finite()) {
            return invalid(format!(
                "chart {k} has a knot value that is not a finite number"
            ));
        }
    }
    let mut values: Vec<ChartValues> = defs
        .iter()
        .map(|d| {
            let known = |list: &[Option<f64>]| -> Vec<Option<Known>> {
                list.iter()
                    .map(|x| x.map(|v| Known { v, e: 0.0 }))
                    .collect()
            };
            [known(&d.s), known(&d.t)]
        })
        .collect();
    let links: Vec<Link> = pairs
        .iter()
        .enumerate()
        .flat_map(|(n, p)| {
            let back = p.lines.iter().map(|&(x, y)| (y, x)).collect();
            [
                Link {
                    join: n,
                    src: p.a,
                    dst: p.b,
                    same: p.same,
                    lines: p.lines.clone(),
                },
                Link {
                    join: n,
                    src: p.b,
                    dst: p.a,
                    same: p.same,
                    lines: back,
                },
            ]
        })
        .collect();
    // Each pass carries every value whose inputs are known; a chain of derivations through the
    // charts needs at most one pass per join it crosses.
    for _ in 0..4 * (defs.len() + pairs.len()) + 2 {
        let mut changed = false;
        for l in &links {
            for &(x, y) in &l.lines {
                if known_at(&values, l.dst, y).is_some() {
                    continue;
                }
                let Some(v) = carried(&values, l, x) else {
                    continue;
                };
                let slot = values
                    .get_mut(l.dst.0)
                    .and_then(|c| c.get_mut(way(l.dst.1.along())))
                    .and_then(|w| w.get_mut(y));
                if let Some(slot) = slot {
                    *slot = Some(v);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    for l in &links {
        for &(x, y) in &l.lines {
            let (Some(have), Some(d)) = (known_at(&values, l.dst, y), carried(&values, l, x))
            else {
                continue;
            };
            if !((have.v - d.v).abs() <= (have.e + d.e) * (1.0 + gamma(4))) {
                return invalid(format!(
                    "the knot values on the two sides of join {} (chart {}'s side {:?} and chart {}'s side {:?}) disagree beyond their rounding",
                    l.join, l.src.0, l.src.1, l.dst.0, l.dst.1
                ));
            }
        }
    }
    let mut out = Vec::with_capacity(values.len());
    for (k, [s, t]) in values.into_iter().enumerate() {
        let ((sv, se), (tv, te)) = (complete(k, s, "column")?, complete(k, t, "row")?);
        out.push(([sv, tv], [se, te]));
    }
    Ok(out)
}

/// A chart's values one way, each known, and their bounds. A value below the one before it is
/// refused unless the two agree within their bounds (`|v̂₁ − v̂₂| ≤ (e₁ + e₂)(1 + γ₄)`, module
/// notes): then they are one value in exact arithmetic (a repeated knot, one of them carried), and
/// it takes the one before it, which keeps the knots in order.
fn complete(
    chart: usize,
    list: Vec<Option<Known>>,
    what: &str,
) -> SplineResult<(Vec<f64>, Vec<f64>)> {
    let mut out: Vec<Known> = Vec::with_capacity(list.len());
    for (x, k) in list.into_iter().enumerate() {
        let Some(mut k) = k else {
            return invalid(format!(
                "chart {chart}'s {what} {x} has no value: none is saved and none is carried through a join"
            ));
        };
        if let Some(last) = out.last().copied().filter(|last| k.v < last.v) {
            if !(last.v - k.v <= (last.e + k.e) * (1.0 + gamma(4))) {
                return invalid(format!(
                    "chart {chart}'s {what} {x} has a value below the one before it (a value carried through a join falls out of order)"
                ));
            }
            k = Known {
                v: last.v,
                e: k.e.max(last.e),
            };
        }
        out.push(k);
    }
    Ok(out.into_iter().map(|k| (k.v, k.e)).unzip())
}

/// The corners of a chart, each by its two sides.
const CORNERS: [(Side, Side); 4] = [
    (Side::S0, Side::T0),
    (Side::S1, Side::T0),
    (Side::S1, Side::T1),
    (Side::S0, Side::T1),
];

/// A chart corner's first side and the side its fan is walked across, anticlockwise round the
/// corner (module notes, Star points): corner 0 has `T0` then `S0`, corner 1 `S1` then
/// `T0`, corner 2 `T1` then `S1`, corner 3 `S0` then `T1`. The first side is the corner's spoke `k`
/// and the side crossed its spoke `k + 1`, so a star square's corner `c` is its chart's corner `c`.
pub(super) fn corner_sides(corner: usize) -> (Side, Side) {
    match corner & 3 {
        0 => (Side::T0, Side::S0),
        1 => (Side::S1, Side::T0),
        2 => (Side::T1, Side::S1),
        _ => (Side::S0, Side::T1),
    }
}

/// The corner (an index into [`CORNERS`]) between two sides, one of each direction.
fn corner_of(a: Side, b: Side) -> Option<usize> {
    CORNERS
        .iter()
        .position(|&(x, y)| (x == a && y == b) || (x == b && y == a))
}

/// A chart's grid point at its corner `corner` (an index into [`CORNERS`]).
pub(super) fn corner_at(g: &Grid, corner: usize) -> (usize, usize) {
    let (i1, j1) = (g.ns().saturating_sub(1), g.nt().saturating_sub(1));
    match corner & 3 {
        0 => (0, 0),
        1 => (i1, 0),
        2 => (i1, j1),
        _ => (0, j1),
    }
}

/// A star point's fan (module notes): its sectors anticlockwise, each a chart and the corner of it
/// at the point (an index into [`CORNERS`]), from the first chart corner found at it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Fan {
    pub(super) sectors: Vec<(usize, usize)>,
}

/// The star points' fans, and the slits and reflex corners as one of their corners each with the
/// number of charts at it.
type Fans = (Vec<Fan>, Vec<(usize, usize, usize)>);

/// The fans round the chart corners (module notes): each closed fan of 3, or of 5 to
/// [`MAX_VALENCE`], charts is a star point, listed once; each open fan of three or more is a slit or
/// a reflex corner, refused once its point is known. A closed fan of fewer than three charts, or of
/// more than [`MAX_VALENCE`], is malformed.
fn check_fans(partners: &[Sides]) -> SplineResult<Fans> {
    let mut stars: Vec<Fan> = Vec::new();
    let mut slits = Vec::new();
    for c in 0..partners.len() {
        for (corner, (a, b)) in CORNERS.into_iter().enumerate() {
            let name = || format!("the corner of chart {c} between its sides {a:?} and {b:?}");
            let (n, closed) = fan(partners, c, a, b)?;
            if closed && n != 4 {
                if n < 3 {
                    return invalid(format!("only {n} charts close round {}", name()));
                }
                if n > MAX_VALENCE {
                    return invalid(format!(
                        "{n} charts meet at {} (at most {MAX_VALENCE})",
                        name()
                    ));
                }
                if !stars.iter().any(|f| f.sectors.contains(&(c, corner))) {
                    stars.push(Fan {
                        sectors: sectors_round(partners, c, corner)?,
                    });
                }
            }
            if !closed && n > 2 {
                slits.push((c, corner, n));
            }
        }
    }
    Ok((stars, slits))
}

/// The sectors round chart `c`'s corner `corner` of a closed fan, anticlockwise from it (module
/// notes): [`walk`]'s steps from the corner's first side across the other, each step's chart and
/// corner kept.
fn sectors_round(partners: &[Sides], c: usize, corner: usize) -> SplineResult<Vec<(usize, usize)>> {
    let (first, across) = corner_sides(corner);
    let start = (c, first, across);
    let (mut k, mut keep, mut cross) = start;
    let mut out = vec![(c, corner)];
    for _ in 0..=MAX_VALENCE {
        let Some((next, entered)) = partner(partners, k, cross) else {
            break;
        };
        let low =
            matches!(keep, Side::S0 | Side::T0) == same_way(cross, entered, turn(cross, entered));
        let other = match (entered.along(), low) {
            (Dir::T, true) => Side::T0,
            (Dir::T, false) => Side::T1,
            (Dir::S, true) => Side::S0,
            (Dir::S, false) => Side::S1,
        };
        (k, keep, cross) = (next, entered, other);
        if (k, keep, cross) == start {
            return Ok(out);
        }
        // The side entered is the next sector's first spoke: joins keep the orientation.
        match corner_of(keep, cross) {
            Some(at) if corner_sides(at) == (keep, cross) => out.push((k, at)),
            _ => {
                return invalid(format!(
                    "the charts round the corner of chart {c} turn the wrong way round it"
                ))
            }
        }
    }
    invalid(format!(
        "the charts round the corner of chart {c} neither close nor end"
    ))
}

/// The charts round the corner of chart `c` between sides `a` and `b`, and whether they close round
/// it: walked across `b`, and, when that ends on the sheet's side, across `a` too.
fn fan(partners: &[Sides], c: usize, a: Side, b: Side) -> SplineResult<(usize, bool)> {
    let (forward, closed) = walk(partners, (c, a, b))?;
    if closed {
        return Ok((forward, true));
    }
    let (back, _) = walk(partners, (c, b, a))?;
    Ok((1 + forward + back, false))
}

/// From a chart at its corner between `keep` and `cross`, across `cross` and on round the corner:
/// the steps taken, and whether they came back to the start.
fn walk(partners: &[Sides], start: (usize, Side, Side)) -> SplineResult<(usize, bool)> {
    let (mut k, mut keep, mut cross) = start;
    for steps in 1..=4 * partners.len() + 4 {
        let Some((next, entered)) = partner(partners, k, cross) else {
            return Ok((steps - 1, false));
        };
        // The corner is at the end of `cross` next to `keep`; in the next chart, at the same end of
        // `entered` when the two run the same way.
        let low =
            matches!(keep, Side::S0 | Side::T0) == same_way(cross, entered, turn(cross, entered));
        let other = match (entered.along(), low) {
            (Dir::T, true) => Side::T0,
            (Dir::T, false) => Side::T1,
            (Dir::S, true) => Side::S0,
            (Dir::S, false) => Side::S1,
        };
        (k, keep, cross) = (next, entered, other);
        if (k, keep, cross) == start {
            return Ok((steps, true));
        }
    }
    invalid("the charts round a corner neither close nor end")
}

/// Every chart is joined to chart 0 through the others, and some side is the sheet's.
fn check_connected(partners: &[Sides]) -> SplineResult<()> {
    let mut seen = vec![false; partners.len()];
    if let Some(first) = seen.first_mut() {
        *first = true;
    }
    let mut stack = vec![0usize];
    while let Some(k) = stack.pop() {
        for &(c, _) in partners.get(k).into_iter().flatten().flatten() {
            if let Some(s) = seen.get_mut(c) {
                if !*s {
                    *s = true;
                    stack.push(c);
                }
            }
        }
    }
    if let Some(k) = seen.iter().position(|s| !s) {
        return invalid(format!(
            "chart {k} is not joined to chart 0 through the others"
        ));
    }
    if partners.iter().all(|p| p.iter().all(Option::is_some)) {
        return Err(SplineError::Unsupported(
            "a closed sheet, every side of every chart joined, is not yet built".into(),
        ));
    }
    Ok(())
}

/// Union–find over dense indices.
struct Dsu(Vec<usize>);

impl Dsu {
    fn new(n: usize) -> Dsu {
        Dsu((0..n).collect())
    }

    fn find(&mut self, x: usize) -> usize {
        let mut x = x;
        for _ in 0..self.0.len() {
            let up = self.0.get(x).copied().unwrap_or(x);
            if up == x {
                break;
            }
            let above = self.0.get(up).copied().unwrap_or(up);
            if let Some(slot) = self.0.get_mut(x) {
                *slot = above;
            }
            x = above;
        }
        x
    }

    fn union(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.find(a), self.find(b));
        if let Some(slot) = self.0.get_mut(ra.max(rb)) {
            *slot = ra.min(rb);
        }
    }
}

/// The sheet-wide point of every chart vertex, and their number (module notes).
fn point_classes(charts: &[TMesh], pairs: &[Pairs]) -> SplineResult<(Vec<Vec<usize>>, usize)> {
    let mut offset = Vec::with_capacity(charts.len());
    let mut total = 0usize;
    for m in charts {
        offset.push(total);
        total += m.vertices().len();
    }
    let mut dsu = Dsu::new(total);
    for p in pairs {
        let (Some(ma), Some(mb), Some(&oa), Some(&ob)) = (
            charts.get(p.a.0),
            charts.get(p.b.0),
            offset.get(p.a.0),
            offset.get(p.b.0),
        ) else {
            return invalid("a join names a chart that is not there");
        };
        for &(x, y) in &p.lines {
            let (ia, ja) = on_side(&ma.grid, p.a.1, x);
            let (ib, jb) = on_side(&mb.grid, p.b.1, y);
            let (Some(va), Some(vb)) = (ma.vertex_at(ia, ja), mb.vertex_at(ib, jb)) else {
                return invalid("a line across a join has no point on it");
            };
            dsu.union(oa + va, ob + vb);
        }
    }
    let mut class: Vec<Option<usize>> = vec![None; total];
    let mut count = 0usize;
    let mut points = Vec::with_capacity(charts.len());
    for (m, &o) in charts.iter().zip(&offset) {
        let mut list = Vec::with_capacity(m.vertices().len());
        for v in 0..m.vertices().len() {
            let root = dsu.find(o + v);
            let slot = class
                .get_mut(root)
                .ok_or_else(|| SplineError::Invalid("a point class out of range".into()))?;
            let g = if let Some(g) = *slot {
                g
            } else {
                *slot = Some(count);
                count += 1;
                count - 1
            };
            list.push(g);
        }
        points.push(list);
    }
    Ok((points, count))
}

/// Per chart, each line's key class and whether its value is saved.
type LineClasses = (Vec<[Vec<u32>; 2]>, Vec<[Vec<bool>; 2]>);

/// Per chart, the key class of each column and row (the lines across joins and the joined sides'
/// own lines identified, numbered as they first appear), and whether each line's value is saved:
/// it is its chart's first line that way, or no lower chart has a line of its class across joins.
/// A line that meets a join at its end goes straight on into the line across only where that end
/// is no star point: at a star point (`stars`, per chart and corner) the two are different spokes,
/// so they keep their own keys (their values, the join's positions, are still one class).
fn line_classes(
    charts: &[TMesh],
    pairs: &[Pairs],
    stars: &[[bool; 4]],
) -> SplineResult<LineClasses> {
    let mut offset = Vec::with_capacity(charts.len());
    let mut total = 0usize;
    for m in charts {
        offset.push(total);
        total += m.grid.ns() + m.grid.nt();
    }
    let slot = |k: usize, d: Dir, x: usize| -> Option<usize> {
        let (m, &o) = (charts.get(k)?, offset.get(k)?);
        Some(match d {
            Dir::S => o + x,
            Dir::T => o + m.grid.ns() + x,
        })
    };
    // Whether the point `x` along chart `k`'s side `side` is a star point (a chart corner there).
    let at_star = |k: usize, side: Side, x: usize| -> bool {
        let Some(m) = charts.get(k) else {
            return false;
        };
        let here = on_side(&m.grid, side, x);
        (0..4).any(|corner| {
            corner_at(&m.grid, corner) == here
                && stars
                    .get(k)
                    .and_then(|s| s.get(corner))
                    .copied()
                    .unwrap_or(false)
        })
    };
    let (mut keys, mut values) = (Dsu::new(total), Dsu::new(total));
    for p in pairs {
        let (da, db) = (p.a.1.along(), p.b.1.along());
        for &(x, y) in &p.lines {
            if let (Some(u), Some(w)) = (slot(p.a.0, da, x), slot(p.b.0, db, y)) {
                if !at_star(p.a.0, p.a.1, x) {
                    keys.union(u, w);
                }
                values.union(u, w);
            }
        }
        let (Some(ma), Some(mb)) = (charts.get(p.a.0), charts.get(p.b.0)) else {
            continue;
        };
        let ((dsa, xa), (dsb, xb)) = (side_line(&ma.grid, p.a.1), side_line(&mb.grid, p.b.1));
        if let (Some(u), Some(w)) = (slot(p.a.0, dsa, xa), slot(p.b.0, dsb, xb)) {
            keys.union(u, w);
        }
    }
    let mut key_id: Vec<Option<u32>> = vec![None; total];
    let mut next = 0u32;
    // Per value class: its lowest chart, and the one line it has in each chart it crosses.
    let mut lowest: Vec<Option<usize>> = vec![None; total];
    let mut member: BTreeMap<(usize, usize), usize> = BTreeMap::new();
    let mut lines = Vec::with_capacity(charts.len());
    let mut saved = Vec::with_capacity(charts.len());
    for (k, m) in charts.iter().enumerate() {
        let mut ids: [Vec<u32>; 2] = [Vec::new(), Vec::new()];
        let mut own: [Vec<bool>; 2] = [Vec::new(), Vec::new()];
        for (d, (ids, own)) in [Dir::S, Dir::T]
            .into_iter()
            .zip(ids.iter_mut().zip(own.iter_mut()))
        {
            for x in 0..d.pick(m.grid.ns(), m.grid.nt()) {
                let u = slot(k, d, x)
                    .ok_or_else(|| SplineError::Invalid("a line class out of range".into()))?;
                let r = keys.find(u);
                let id = if let Some(id) = key_id.get(r).copied().flatten() {
                    id
                } else {
                    let id = next;
                    next = next.checked_add(1).ok_or_else(|| {
                        SplineError::TooLarge("more sheet lines than keys".into())
                    })?;
                    if let Some(s) = key_id.get_mut(r) {
                        *s = Some(id);
                    }
                    id
                };
                let vr = values.find(u);
                match member.entry((vr, k)) {
                    Entry::Vacant(e) => {
                        e.insert(u);
                    }
                    Entry::Occupied(e) => {
                        if *e.get() != u {
                            return Err(SplineError::Unsupported(format!(
                                "a ring whose charts turn round its hole (chart {k}'s line {x} comes back as another of its lines) is not yet built"
                            )));
                        }
                    }
                }
                let low = lowest.get_mut(vr).map_or(k, |l| *l.get_or_insert(k));
                ids.push(id);
                own.push(x == 0 || low == k);
            }
        }
        lines.push(ids);
        saved.push(own);
    }
    Ok((lines, saved))
}

/// An atlas checked as data (module notes): its charts with their values derived and frames set,
/// its joins, and the classes of its points and lines.
struct Layout {
    degree: [usize; 2],
    charts: Vec<TMesh>,
    joins: Vec<Join>,
    partners: Vec<Sides>,
    points: Vec<Vec<usize>>,
    count: usize,
    lines: Vec<[Vec<u32>; 2]>,
    saved: Vec<[Vec<bool>; 2]>,
    errors: Vec<[Vec<f64>; 2]>,
    /// The star points' fans.
    stars: Vec<Fan>,
    /// Per chart and corner, whether a star point is there.
    star_at: Vec<[bool; 4]>,
    /// The slits and reflex corners: one corner of each, with the number of charts at it.
    slits: Vec<(usize, usize, usize)>,
}

impl Layout {
    /// Every structural check but the star rule, which needs the extended charts
    /// (checked in [`assemble`]); slits and reflex corners are refused there too, by their point.
    fn new(degree: [usize; 2], defs: &[ChartDef], joins: &[Join]) -> SplineResult<Layout> {
        check_degree(degree)?;
        if defs.is_empty() {
            return invalid("an atlas needs a chart");
        }
        if defs.len() > MAX_CHARTS {
            return Err(SplineError::TooLarge(format!(
                "{} charts (at most {MAX_CHARTS})",
                defs.len()
            )));
        }
        let mut total = 0usize;
        for d in defs {
            total =
                d.s.len()
                    .checked_mul(d.t.len())
                    .and_then(|n| total.checked_add(n))
                    .unwrap_or(usize::MAX);
        }
        if total > MAX_GRID_POINTS {
            return Err(SplineError::TooLarge(format!(
                "{total} grid points over the charts (at most {MAX_GRID_POINTS})"
            )));
        }
        let partners = check_joins(degree, defs.len(), joins)?;
        let (stars, slits) = check_fans(&partners)?;
        check_connected(&partners)?;
        let mut star_at = vec![[false; 4]; defs.len()];
        for &(c, corner) in stars.iter().flat_map(|f| &f.sectors) {
            if let Some(slot) = star_at.get_mut(c).and_then(|x| x.get_mut(corner)) {
                *slot = true;
            }
        }
        // The structure first, on stand-in values: which lines cross each joined side.
        let mut shapes = Vec::with_capacity(defs.len());
        for (k, d) in defs.iter().enumerate() {
            let stand_in = |n: usize| (0..n).map(|x| x as f64).collect::<Vec<f64>>();
            let shape = TMesh::from_segments(stand_in(d.s.len()), stand_in(d.t.len()), &d.segments)
                .map_err(|e| in_chart(k, e))?;
            shapes.push(shape);
        }
        let pairs = join_pairs(&shapes, joins)?;
        // A value saved where the convention carries it is checked against its derivation, then
        // dropped: the atlas is built from its saved form, as an edit's result is, so the same
        // cage gives the same values and bounds whatever redundant values its file holds, and
        // every atlas equals its own reload (module notes).
        derive_values(defs, &pairs)?;
        let mut canonical = defs.to_vec();
        saved_form(&mut canonical, joins)?;
        let derived = derive_values(&canonical, &pairs)?;
        let mut charts = Vec::with_capacity(defs.len());
        let mut errors = Vec::with_capacity(defs.len());
        for (k, (d, ([s, t], e))) in defs.iter().zip(derived).enumerate() {
            errors.push(e);
            let mut mesh = TMesh::from_segments(s, t, &d.segments).map_err(|e| in_chart(k, e))?;
            check_chart(&mut mesh, degree, frames_of(degree, &partners, k))
                .map_err(|e| in_chart(k, e))?;
            charts.push(mesh);
        }
        let (points, count) = point_classes(&charts, &pairs)?;
        let (lines, saved) = line_classes(&charts, &pairs, &star_at)?;
        Ok(Layout {
            degree,
            charts,
            joins: joins.to_vec(),
            partners,
            points,
            count,
            lines,
            saved,
            errors,
            stars,
            star_at,
            slits,
        })
    }

    /// The sheet-wide point at chart `c`'s corner `corner`.
    fn corner_point(&self, c: usize, corner: usize) -> Option<usize> {
        let mesh = self.charts.get(c)?;
        let (i, j) = corner_at(&mesh.grid, corner);
        let v = mesh.vertex_at(i, j)?;
        self.points.get(c)?.get(v).copied()
    }

    /// The sheet-wide points from each chart's points (in [`TMesh::vertices`] order): a point
    /// shared through a join must be given the same in every chart.
    fn global_points(&self, points: &[Vec<HPoint>]) -> SplineResult<Vec<HPoint>> {
        if points.len() != self.charts.len() {
            return invalid(format!(
                "points for {} charts of {}",
                points.len(),
                self.charts.len()
            ));
        }
        let mut out: Vec<Option<HPoint>> = vec![None; self.count];
        for (k, (list, ids)) in points.iter().zip(&self.points).enumerate() {
            if list.len() != ids.len() {
                return invalid(format!(
                    "chart {k} has {} points for {} vertices",
                    list.len(),
                    ids.len()
                ));
            }
            for (p, &g) in list.iter().zip(ids) {
                let Some(slot) = out.get_mut(g) else {
                    return invalid("a point class out of range");
                };
                match *slot {
                    None => *slot = Some(*p),
                    Some(q) if q == *p => {}
                    Some(_) => {
                        return invalid(format!(
                            "chart {k} gives point {g}, which a join shares with a chart before it, another place or weight"
                        ))
                    }
                }
            }
        }
        out.into_iter()
            .map(|p| p.ok_or_else(|| SplineError::Invalid("an atlas point has no position".into())))
            .collect()
    }
}

/// The atlas a T-spline of several charts (or of one chart joined to itself) keeps, with what is
/// derived from it (module notes).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Atlas {
    /// Each chart's T-mesh, its values and frames set.
    pub(super) charts: Vec<TMesh>,
    /// The joins as given.
    pub(super) joins: Vec<Join>,
    /// Per chart, per vertex ([`TMesh::vertices`] order): the sheet-wide point.
    pub(super) points: Vec<Vec<usize>>,
    /// Per chart, the key class of each column and each row.
    pub(super) lines: Vec<[Vec<u32>; 2]>,
    /// Per chart, whether each column's and row's value is saved, not carried from a lower chart.
    pub(super) saved: Vec<[Vec<bool>; 2]>,
    /// Per chart, the bound of each column's and row's value's distance from the exact value its
    /// saved values give (module notes): 0 where saved.
    pub(super) errors: Vec<[Vec<f64>; 2]>,
    /// Each chart's extended chart.
    pub(super) ext: Vec<Extended>,
    /// The star points, their squares and faces (the `star_atlas` module).
    pub(super) star: StarData,
}

/// A chart's extended chart (module notes).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Extended {
    /// The planar T-spline.
    pub(super) spline: TSpline,
    /// The copy's column of each of the chart's columns.
    pub(super) cols: Vec<usize>,
    /// The copy's row of each of the chart's rows.
    pub(super) rows: Vec<usize>,
    /// Per copy vertex: the sheet-wide point, [`STAND_IN`] for a stand-in (module notes).
    pub(super) global: Vec<usize>,
    /// Each block of the copy that is a chart (not a stand-in): the chart it is, how it is turned,
    /// and the copy's index of each of its placed columns and rows.
    pub(super) blocks: Vec<BlockAt>,
    /// The bound of each of the copy's columns' and rows' values' distance from the exact values
    /// the saved ones give (module notes): the charts' own bounds carried through the running sums.
    pub(super) errors: [Vec<f64>; 2],
    /// How many charts its blocks reach each way (S1, T1, S0, T0, as `Unfolded::new` takes it).
    pub(super) reach: [usize; 4],
}

/// A block of an extended chart as the copy keeps it ([`Extended::own`]).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct BlockAt {
    chart: usize,
    turn: u8,
    size: (usize, usize),
    cols: Vec<usize>,
    rows: Vec<usize>,
}

impl Extended {
    /// The chart and its own grid point of the copy's grid point `(x, y)`: through the block that
    /// holds it, its turn undone. A point on a border between blocks is one of either's.
    pub(super) fn own(&self, (x, y): (usize, usize)) -> Option<(usize, (usize, usize))> {
        self.blocks.iter().find_map(|b| {
            let px = b.cols.iter().position(|&c| c == x)?;
            let py = b.rows.iter().position(|&r| r == y)?;
            Some((b.chart, unturned(b.turn, b.size.0, b.size.1, (px, py))))
        })
    }
}

impl Atlas {
    /// Chart `chart`'s mesh and extended chart.
    pub(super) fn chart(&self, chart: usize) -> SplineResult<(&TMesh, &Extended)> {
        match (self.charts.get(chart), self.ext.get(chart)) {
            (Some(m), Some(e)) => Ok((m, e)),
            _ => invalid(format!("no chart {chart}")),
        }
    }

    /// The blending function of chart `chart`'s vertex `v`, as that chart reads it.
    pub(super) fn blend_in(&self, chart: usize, v: usize) -> Option<&Blend> {
        let &(i, j) = self.charts.get(chart)?.vertices().get(v)?;
        let e = self.ext.get(chart)?;
        let k = e.spline.mesh.vertex_at(*e.cols.get(i)?, *e.rows.get(j)?)?;
        e.spline.blends.get(k)
    }

    /// No extension along s meets one along t on any chart's copy (module notes).
    pub(super) fn suitable(&self) -> bool {
        self.ext.iter().all(|e| e.spline.is_analysis_suitable())
    }

    /// Point `k`'s blending function at `(s, t)` of chart `chart`.
    pub(super) fn blending(
        &self,
        chart: usize,
        k: usize,
        count: usize,
        s: f64,
        t: f64,
    ) -> SplineResult<f64> {
        if k >= count {
            return invalid(format!("no vertex {k}"));
        }
        let (mesh, ext) = self.chart(chart)?;
        let sides = sides_in(grid_domain(&mesh.grid), s, t)?;
        Ok(ext
            .spline
            .blends
            .iter()
            .zip(&ext.global)
            .filter(|(_, g)| **g == k)
            .map(|(b, _)| TSpline::blend_at(b, s, t, sides, 0)[0])
            .sum())
    }
}

/// The charts as saved after an edit: each value `None` where the lowest chart its class crosses
/// is another (a chart's first line apart), as [`TSpline::chart_defs`] writes them, so an edit's
/// result is the atlas its saved form builds (module notes). Only the structure is read.
pub(super) fn saved_form(defs: &mut [ChartDef], joins: &[Join]) -> SplineResult<()> {
    let mut shapes = Vec::with_capacity(defs.len());
    for (k, d) in defs.iter().enumerate() {
        let stand_in = |n: usize| (0..n).map(|x| x as f64).collect::<Vec<f64>>();
        let shape = TMesh::from_segments(stand_in(d.s.len()), stand_in(d.t.len()), &d.segments)
            .map_err(|e| in_chart(k, e))?;
        shapes.push(shape);
    }
    let pairs = join_pairs(&shapes, joins)?;
    // Only the saved values are read, which the star points do not change.
    let (_, saved) = line_classes(&shapes, &pairs, &[])?;
    for (d, [own_s, own_t]) in defs.iter_mut().zip(saved) {
        for (v, keep) in d.s.iter_mut().zip(own_s).chain(d.t.iter_mut().zip(own_t)) {
            if !keep {
                *v = None;
            }
        }
    }
    Ok(())
}

/// The T-spline of a checked atlas and its sheet-wide control points.
fn assemble(layout: Layout, ctrl: Vec<HPoint>) -> SplineResult<TSpline> {
    if ctrl.len() != layout.count {
        return invalid(format!(
            "{} control points for the atlas's {} points",
            ctrl.len(),
            layout.count
        ));
    }
    if ctrl
        .iter()
        .any(|h| !h.is_finite() || !(h.w > 0.0) || h.project().is_none())
    {
        return invalid("control points must be finite with positive weights");
    }
    let name = |c: usize, corner: usize| -> String {
        let Some(g) = layout.corner_point(c, corner) else {
            return format!("the corner {corner} of chart {c}");
        };
        match ctrl.get(g).and_then(|h| h.project()) {
            Some(x) => format!("the point {g} at ({}, {}, {})", x.x, x.y, x.z),
            None => format!("the point {g}"),
        }
    };
    if let Some(&(c, corner, n)) = layout.slits.first() {
        return Err(SplineError::Unsupported(format!(
            "{n} charts meet at {} on the sheet's side: a slit or a reflex corner, which is not yet built",
            name(c, corner)
        )));
    }
    if let Some(&(c, corner)) = layout.stars.first().and_then(|f| f.sectors.first()) {
        if layout.degree != [3, 3] && layout.degree != [1, 1] {
            return Err(SplineError::Unsupported(format!(
                "{} is a star point, which needs degree 3 or 1 both ways, not {:?}",
                name(c, corner),
                layout.degree
            )));
        }
    }
    if layout.charts.len() == 1 && layout.joins.is_empty() {
        let Some(mesh) = layout.charts.into_iter().next() else {
            return invalid("an atlas needs a chart");
        };
        return TSpline::from_homogeneous(mesh, layout.degree, ctrl);
    }
    let mut ext = Vec::with_capacity(layout.charts.len());
    for c in 0..layout.charts.len() {
        ext.push(extended(&layout, &ctrl, c)?);
    }
    let star = star_atlas::build(
        layout.degree,
        &layout.charts,
        &layout.points,
        &layout.errors,
        &layout.stars,
        &ext,
        &ctrl,
    )?;
    // Each point's blending function as its first chart reads it.
    let mut home: Vec<Option<Blend>> = vec![None; layout.count];
    for ((m, ids), e) in layout.charts.iter().zip(&layout.points).zip(&ext) {
        for (&(i, j), &g) in m.vertices().iter().zip(ids) {
            let Some(slot) = home.get_mut(g) else {
                continue;
            };
            if slot.is_some() {
                continue;
            }
            let k = e
                .cols
                .get(i)
                .zip(e.rows.get(j))
                .and_then(|(&x, &y)| e.spline.mesh.vertex_at(x, y));
            *slot = k.and_then(|k| e.spline.blends.get(k)).cloned();
        }
    }
    let blends = home
        .into_iter()
        .map(|b| {
            b.ok_or_else(|| {
                SplineError::Invalid("a point of the atlas has no blending function".into())
            })
        })
        .collect::<SplineResult<Vec<Blend>>>()?;
    let Layout {
        degree,
        charts,
        joins,
        points,
        lines,
        saved,
        errors,
        ..
    } = layout;
    let mesh = charts
        .first()
        .cloned()
        .ok_or_else(|| SplineError::Invalid("an atlas needs a chart".into()))?;
    Ok(TSpline {
        mesh,
        degree,
        ctrl,
        blends,
        atlas: Some(Box::new(Atlas {
            charts,
            joins,
            points,
            lines,
            saved,
            errors,
            ext,
            star,
        })),
    })
}

/// Chart `c`'s extended chart (module notes), grown until every function that meets the chart
/// reads its knots inside it, then checked for the ring rule.
fn extended(layout: &Layout, ctrl: &[HPoint], c: usize) -> SplineResult<Extended> {
    // A function meeting the chart reads at most `p + 1` crossings past its side, and every block
    // adds at least one, so a reach of `p + 2` blocks always suffices.
    let cap = MAX_SPLINE_DEGREE + 2;
    let mut reach = [1usize; 4];
    loop {
        let copy = Unfolded::new(layout, ctrl, c, reach)?;
        let short = copy.short(layout.degree);
        if !short.contains(&true) {
            copy.check_ring(layout, c)?;
            return Ok(copy.extended);
        }
        for (r, s) in reach.iter_mut().zip(short) {
            if s {
                *r += 1;
            }
        }
        if reach.iter().any(|&r| r > cap) {
            return invalid(format!(
                "the knots round chart {c} reach beyond the charts round it"
            ));
        }
    }
}

/// A chart placed in an extended chart: which chart, turned by how many quarter turns into the
/// frame of the chart the copy is made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Place {
    chart: usize,
    turn: u8,
}

/// The neighbour of a placed chart in the direction `q` quarter turns from `+s` of the copy.
fn step(partners: &[Sides], place: Place, q: u8) -> Option<Place> {
    let side = facing((q % 4 + 4 - place.turn % 4) % 4);
    let (chart, entered) = partner(partners, place.chart, side)?;
    Some(Place {
        chart,
        turn: (place.turn + turn(side, entered)) % 4,
    })
}

/// A chart's grid point `(i, j)` turned by `turn` quarter turns (its grid `ns × nt`).
fn turned(turn: u8, ns: usize, nt: usize, (i, j): (usize, usize)) -> (usize, usize) {
    match turn % 4 {
        0 => (i, j),
        1 => (nt.saturating_sub(1 + j), i),
        2 => (ns.saturating_sub(1 + i), nt.saturating_sub(1 + j)),
        _ => (j, ns.saturating_sub(1 + i)),
    }
}

/// The chart's own grid point of the turned point `(i, j)`: [`turned`] undone.
fn unturned(turn: u8, ns: usize, nt: usize, (i, j): (usize, usize)) -> (usize, usize) {
    match turn % 4 {
        0 => (i, j),
        1 => (j, nt.saturating_sub(1 + i)),
        2 => (ns.saturating_sub(1 + i), nt.saturating_sub(1 + j)),
        _ => (ns.saturating_sub(1 + j), i),
    }
}

/// A block of an extended chart: its place, each placed column's and row's own line (direction and
/// index), value turned into the frame (a turn negates an axis it reverses) and rounding bound,
/// and, once the copy's lines are in order, each one's index in the copy. A stand-in block (module
/// notes, Star points) is no chart: `dead` names the star point it stands in for, and its lines are
/// the lines across the sides it shares with the blocks nearer the copy's middle.
struct Block {
    place: Place,
    dead: Option<usize>,
    cols: Vec<(Dir, usize, f64)>,
    rows: Vec<(Dir, usize, f64)>,
    errs: [Vec<f64>; 2],
    at_col: Vec<usize>,
    at_row: Vec<usize>,
}

impl Block {
    fn new(mesh: &TMesh, place: Place, errors: Option<&[Vec<f64>; 2]>) -> Block {
        let g = &mesh.grid;
        let (ns, nt) = (g.ns(), g.nt());
        let even = place.turn % 2 == 0;
        let (pc, pr) = if even { (ns, nt) } else { (nt, ns) };
        let value = |d: Dir, x: usize| d.pick(g.s.get(x), g.t.get(x)).copied().unwrap_or(f64::NAN);
        let col_sign = if matches!(place.turn % 4, 1 | 2) {
            -1.0
        } else {
            1.0
        };
        let row_sign = if matches!(place.turn % 4, 2 | 3) {
            -1.0
        } else {
            1.0
        };
        let cols: Vec<(Dir, usize, f64)> = (0..pc)
            .map(|x| {
                let (i, j) = unturned(place.turn, ns, nt, (x, 0));
                let (d, own) = if even { (Dir::S, i) } else { (Dir::T, j) };
                (d, own, col_sign * value(d, own))
            })
            .collect();
        let rows: Vec<(Dir, usize, f64)> = (0..pr)
            .map(|y| {
                let (i, j) = unturned(place.turn, ns, nt, (0, y));
                let (d, own) = if even { (Dir::T, j) } else { (Dir::S, i) };
                (d, own, row_sign * value(d, own))
            })
            .collect();
        let err = |&(d, x, _): &(Dir, usize, f64)| {
            errors
                .and_then(|e| e.get(way(d)))
                .and_then(|l| l.get(x))
                .copied()
                .unwrap_or(0.0)
        };
        let errs = [
            cols.iter().map(err).collect(),
            rows.iter().map(err).collect(),
        ];
        Block {
            place,
            dead: None,
            cols,
            rows,
            errs,
            at_col: Vec::new(),
            at_row: Vec::new(),
        }
    }

    /// A stand-in block for the star point `star`, of `cols` columns and `rows` rows, every one of
    /// them a line of a neighbour (module notes): their values and bounds are those lines'.
    fn stand_in(star: usize, cols: usize, rows: usize) -> Block {
        let lines =
            |n: usize| -> Vec<(Dir, usize, f64)> { (0..n).map(|x| (Dir::S, x, 0.0)).collect() };
        Block {
            place: Place {
                chart: usize::MAX,
                turn: 0,
            },
            dead: Some(star),
            cols: lines(cols),
            rows: lines(rows),
            errs: [vec![0.0; cols], vec![0.0; rows]],
            at_col: Vec::new(),
            at_row: Vec::new(),
        }
    }

    /// The vertex of the chart at the placed point `p`.
    fn vertex(&self, mesh: &TMesh, p: (usize, usize)) -> Option<usize> {
        let g = &mesh.grid;
        let (i, j) = unturned(self.place.turn, g.ns(), g.nt(), p);
        mesh.vertex_at(i, j)
    }

    /// The placed lines across one placed side: its columns across its bottom side (`high` its
    /// top), or its rows across its left side (`high` its right).
    fn across(&self, mesh: &TMesh, columns: bool, high: bool) -> Vec<usize> {
        let (pc, pr) = (self.cols.len(), self.rows.len());
        if columns {
            let y = if high { pr.saturating_sub(1) } else { 0 };
            (0..pc)
                .filter(|&x| self.vertex(mesh, (x, y)).is_some())
                .collect()
        } else {
            let x = if high { pc.saturating_sub(1) } else { 0 };
            (0..pr)
                .filter(|&y| self.vertex(mesh, (x, y)).is_some())
                .collect()
        }
    }

    /// [`Block::across`] read on the block's chart; every line of a stand-in block crosses each
    /// of its sides.
    fn across_in(&self, meshes: &[TMesh], columns: bool, high: bool) -> Option<Vec<usize>> {
        if self.dead.is_some() {
            return Some((0..self.lines(columns).len()).collect());
        }
        Some(self.across(meshes.get(self.place.chart)?, columns, high))
    }

    /// Its placed lines one way: columns or rows.
    fn lines(&self, columns: bool) -> &[(Dir, usize, f64)] {
        if columns {
            &self.cols
        } else {
            &self.rows
        }
    }

    /// Their rounding bounds.
    fn errors(&self, columns: bool) -> &[f64] {
        let [c, r] = &self.errs;
        if columns {
            c
        } else {
            r
        }
    }
}

/// The bound of `fl(base + (a − b))` from the values and bounds of its terms (module notes): two
/// roundings, `(e_base + e_a + e_b + γ₂ (|base| + |a| + |b|))(1 + γ₄)`, the factor covering the
/// bound's own sum.
fn sum_bound(base: (f64, f64), a: (f64, f64), b: (f64, f64)) -> f64 {
    (base.1 + a.1 + b.1 + gamma(2) * (base.0.abs() + a.0.abs() + b.0.abs())) * (1.0 + gamma(4))
}

/// The copy's lines one way, in order: per entry its value, its rounding bound and the blocks that
/// have a line there.
#[derive(Default)]
struct Order {
    value: Vec<f64>,
    err: Vec<f64>,
    blocks: Vec<Vec<usize>>,
    ids: Vec<usize>,
}

impl Order {
    fn add(&mut self, value: f64, err: f64, block: usize) -> usize {
        let id = self.value.len();
        self.value.push(value);
        self.err.push(err);
        self.blocks.push(vec![block]);
        id
    }

    fn push_back(&mut self, value: f64, err: f64, block: usize) -> usize {
        let id = self.add(value, err, block);
        self.ids.push(id);
        id
    }

    fn push_front(&mut self, value: f64, err: f64, block: usize) -> usize {
        let id = self.add(value, err, block);
        self.ids.insert(0, id);
        id
    }

    fn value_of(&self, id: usize) -> f64 {
        self.value.get(id).copied().unwrap_or(f64::NAN)
    }

    fn err_of(&self, id: usize) -> f64 {
        self.err.get(id).copied().unwrap_or(f64::INFINITY)
    }

    fn holds(&self, id: usize, block: usize) -> bool {
        self.blocks.get(id).is_some_and(|b| b.contains(&block))
    }

    fn share(&mut self, id: usize, block: usize) {
        if let Some(b) = self.blocks.get_mut(id) {
            if !b.contains(&block) {
                b.push(block);
            }
        }
    }

    fn position(&self, id: usize) -> Option<usize> {
        self.ids.iter().position(|&x| x == id)
    }

    /// A line of `block` at `value` (bound `err`), after the entry `after` and before `before`: an
    /// entry of that value no line of the block holds yet, or a new one in order.
    fn insert(
        &mut self,
        after: usize,
        before: usize,
        (value, err): (f64, f64),
        block: usize,
    ) -> SplineResult<usize> {
        let (Some(from), Some(to)) = (self.position(after), self.position(before)) else {
            return invalid("an extended chart's lines lost their order");
        };
        let mut at = from + 1;
        while at < to {
            let Some(id) = self.ids.get(at).copied() else {
                break;
            };
            let v = self.value_of(id);
            if v == value && !self.holds(id, block) {
                self.share(id, block);
                return Ok(id);
            }
            if v >= value {
                break;
            }
            at += 1;
        }
        if at > self.ids.len() {
            return invalid("an extended chart's lines lost their order");
        }
        let id = self.add(value, err, block);
        self.ids.insert(at, id);
        Ok(id)
    }

    /// Each entry's index in the order.
    fn positions(&self) -> Vec<usize> {
        let mut out = vec![0; self.value.len()];
        for (x, &id) in self.ids.iter().enumerate() {
            if let Some(slot) = out.get_mut(id) {
                *slot = x;
            }
        }
        out
    }

    fn values(&self) -> Vec<f64> {
        self.ids.iter().map(|&id| self.value_of(id)).collect()
    }

    fn errors(&self) -> Vec<f64> {
        self.ids.iter().map(|&id| self.err_of(id)).collect()
    }
}

/// Per block, the entry of each of its placed lines one way.
type Entries = Vec<Vec<Option<usize>>>;

fn entry_at(entry: &[Vec<Option<usize>>], b: usize, k: usize) -> Option<usize> {
    entry.get(b)?.get(k).copied().flatten()
}

fn set_entry(entry: &mut [Vec<Option<usize>>], b: usize, k: usize, id: usize) {
    if let Some(slot) = entry.get_mut(b).and_then(|e| e.get_mut(k)) {
        *slot = Some(id);
    }
}

fn lost() -> SplineError {
    SplineError::Invalid("an extended chart's lines do not meet across a join".into())
}

/// The copy's lines one way (columns when `columns`), in order, and each block's entries (module
/// notes): the centre's row of blocks (or column) by running sums from the chart's own values, then
/// each other block from the one before it across their join. The blocks lie `w` wide, the centre
/// at `centre`. Each value carries its rounding bound through the sums ([`sum_bound`]).
fn lines_of(
    blocks: &[Block],
    meshes: &[TMesh],
    w: usize,
    h: usize,
    centre: (usize, usize),
    columns: bool,
) -> SplineResult<(Order, Entries)> {
    // `u` runs along the centre's chain, `v` across it.
    let (nu, nv, cu, cv) = if columns {
        (w, h, centre.0, centre.1)
    } else {
        (h, w, centre.1, centre.0)
    };
    let index = |u: usize, v: usize| if columns { u + w * v } else { v + w * u };
    let line = |b: usize, k: usize| -> (f64, f64) {
        let Some(x) = blocks.get(b) else {
            return (f64::NAN, f64::INFINITY);
        };
        (
            x.lines(columns).get(k).map_or(f64::NAN, |l| l.2),
            x.errors(columns).get(k).copied().unwrap_or(f64::INFINITY),
        )
    };
    let count = |b: usize| blocks.get(b).map_or(0, |x| x.lines(columns).len());
    let mut order = Order::default();
    let mut entry: Entries = blocks
        .iter()
        .map(|b| vec![None; b.lines(columns).len()])
        .collect();
    let middle = index(cu, cv);
    for k in 0..count(middle) {
        let (v, e) = line(middle, k);
        let id = order.push_back(v, e, middle);
        set_entry(&mut entry, middle, k, id);
    }
    for u in cu + 1..nu {
        let (b, prev) = (index(u, cv), index(u - 1, cv));
        let shared = entry_at(&entry, prev, count(prev).saturating_sub(1)).ok_or_else(lost)?;
        set_entry(&mut entry, b, 0, shared);
        order.share(shared, b);
        let mut at = (order.value_of(shared), order.err_of(shared));
        for k in 1..count(b) {
            let (a, z) = (line(b, k), line(b, k - 1));
            at = (at.0 + (a.0 - z.0), sum_bound(at, a, z));
            let id = order.push_back(at.0, at.1, b);
            set_entry(&mut entry, b, k, id);
        }
    }
    for u in (0..cu).rev() {
        let (b, next) = (index(u, cv), index(u + 1, cv));
        let shared = entry_at(&entry, next, 0).ok_or_else(lost)?;
        let last = count(b).saturating_sub(1);
        set_entry(&mut entry, b, last, shared);
        order.share(shared, b);
        let mut at = (order.value_of(shared), order.err_of(shared));
        for k in (0..last).rev() {
            let (a, z) = (line(b, k + 1), line(b, k));
            at = (at.0 - (a.0 - z.0), sum_bound(at, a, z));
            let id = order.push_front(at.0, at.1, b);
            set_entry(&mut entry, b, k, id);
        }
    }
    for u in 0..nu {
        for v in cv + 1..nv {
            merge(
                &mut order,
                &mut entry,
                blocks,
                meshes,
                (index(u, v), index(u, v - 1)),
                columns,
                false,
            )?;
        }
        for v in (0..cv).rev() {
            merge(
                &mut order,
                &mut entry,
                blocks,
                meshes,
                (index(u, v), index(u, v + 1)),
                columns,
                true,
            )?;
        }
    }
    Ok((order, entry))
}

/// Block `b`'s lines one way put in the order from the block `prev` beside it: the lines across
/// their join are `prev`'s, each other line is placed by its interval from the shared line before
/// it (within the shared lines on either side). `high`: `b`'s side facing `prev` is its top (or
/// right) side. A stand-in block's lines are all across.
fn merge(
    order: &mut Order,
    entry: &mut [Vec<Option<usize>>],
    blocks: &[Block],
    meshes: &[TMesh],
    (b, prev): (usize, usize),
    columns: bool,
    high: bool,
) -> SplineResult<()> {
    let (Some(bb), Some(pb)) = (blocks.get(b), blocks.get(prev)) else {
        return Err(lost());
    };
    let (Some(lb), Some(lp)) = (
        bb.across_in(meshes, columns, high),
        pb.across_in(meshes, columns, !high),
    ) else {
        return Err(lost());
    };
    if lb.len() != lp.len() {
        return Err(lost());
    }
    for (&kb, &kp) in lb.iter().zip(&lp) {
        let id = entry_at(entry, prev, kp).ok_or_else(lost)?;
        set_entry(entry, b, kb, id);
        order.share(id, b);
    }
    let own = bb.lines(columns);
    let own_err = bb.errors(columns);
    let line = |k: usize| {
        (
            own.get(k).map_or(f64::NAN, |l| l.2),
            own_err.get(k).copied().unwrap_or(f64::INFINITY),
        )
    };
    let mut left: Option<(usize, usize)> = None;
    let mut cursor = 0;
    for k in 0..own.len() {
        if let Some(id) = entry_at(entry, b, k) {
            left = Some((k, id));
            cursor = id;
            continue;
        }
        let Some((lk, lid)) = left else {
            return Err(lost());
        };
        let Some(rid) = (k + 1..own.len()).find_map(|r| entry_at(entry, b, r)) else {
            return Err(lost());
        };
        let (lo, hi) = (order.value_of(lid), order.value_of(rid));
        let (a, z) = (line(k), line(lk));
        let at = (lo + (a.0 - z.0)).max(lo).min(hi);
        let bound = sum_bound((lo, order.err_of(lid)), a, z);
        let id = order.insert(cursor, rid, (at, bound), b)?;
        set_entry(entry, b, k, id);
        cursor = id;
    }
    Ok(())
}

/// Join the copy's points `a` and `b`, on one line, by its unit edges.
fn connect(
    grid: &mut Grid,
    a: Option<(usize, usize)>,
    b: Option<(usize, usize)>,
) -> SplineResult<()> {
    let (Some((xa, ya)), Some((xb, yb))) = (a, b) else {
        return invalid("an edge of an extended chart has no place");
    };
    if ya == yb {
        for x in xa.min(xb)..xa.max(xb) {
            grid.set_h(x, ya);
        }
    } else if xa == xb {
        for y in ya.min(yb)..ya.max(yb) {
            grid.set_v(xa, y);
        }
    } else {
        return invalid("an edge of an extended chart is not on one line");
    }
    Ok(())
}

/// Whether the support `a` meets the rectangle `b` in an area.
fn meets(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> bool {
    let [[s0, s1], [t0, t1]] = a;
    let [[a0, a1], [b0, b1]] = b;
    s1 > a0 && s0 < a1 && t1 > b0 && t0 < b1
}

/// A chart's extended chart as it is built (module notes): the copy, which of its sides are cut
/// (in quarter turns from `+s`: S1, T1, S0, T0), the chart's domain, and its blocks.
struct Unfolded {
    extended: Extended,
    cut: [bool; 4],
    domain: [[f64; 2]; 2],
    blocks: Vec<Block>,
}

impl Unfolded {
    /// Chart `c`'s copy with blocks reaching `reach` charts each way where the
    /// charts go on.
    fn new(
        layout: &Layout,
        ctrl: &[HPoint],
        c: usize,
        reach: [usize; 4],
    ) -> SplineResult<Unfolded> {
        let partners = &layout.partners;
        let centre = Place { chart: c, turn: 0 };
        let mut extent = [0usize; 4];
        let mut cut = [false; 4];
        for (q, ((e, k), r)) in (0u8..4).zip(extent.iter_mut().zip(cut.iter_mut()).zip(reach)) {
            let mut at = centre;
            while *e < r {
                let Some(next) = step(partners, at, q) else {
                    break;
                };
                at = next;
                *e += 1;
            }
            *k = step(partners, at, q).is_some();
        }
        let [right, up, left, down] = extent;
        let (w, h) = (left + right + 1, down + up + 1);
        let idx = |x: usize, y: usize| x + w * y;
        // The centre's row of blocks first, then each column up and down from it, the columns
        // nearer the centre's first, so every block comes after the two beside it nearer the
        // centre. A block whose corner nearest the centre is a star point is a stand-in, and so is
        // every block beyond a stand-in (module notes, Star points).
        let mut places: Vec<Option<Place>> = vec![None; w * h];
        let mut dead: Vec<Option<usize>> = vec![None; w * h];
        let put =
            |places: &mut [Option<Place>], x: usize, y: usize, from: (usize, usize), q: u8| {
                let p = places
                    .get(idx(from.0, from.1))
                    .copied()
                    .flatten()
                    .and_then(|p| step(partners, p, q));
                if let Some(slot) = places.get_mut(idx(x, y)) {
                    *slot = p;
                }
            };
        if let Some(slot) = places.get_mut(idx(left, down)) {
            *slot = Some(centre);
        }
        for x in (0..left).rev() {
            put(&mut places, x, down, (x + 1, down), 2);
        }
        for x in left + 1..w {
            put(&mut places, x, down, (x - 1, down), 0);
        }
        let mut order_x: Vec<usize> = (0..w).collect();
        order_x.sort_by_key(|&x| x.abs_diff(left));
        let order_y: Vec<(usize, usize, u8)> = (0..down)
            .rev()
            .map(|y| (y, y + 1, 3u8))
            .chain((down + 1..h).map(|y| (y, y - 1, 1u8)))
            .collect();
        // The star point at the corner that block `(x, from)` shares with `(x, y)` and the block
        // `near` beside them, nearer the centre.
        let star_between =
            |places: &[Option<Place>], x: usize, from: usize, y: usize, near: usize| {
                let p = places.get(idx(x, from)).copied().flatten()?;
                let mesh = layout.charts.get(p.chart)?;
                let copy_corner = match (near < x, y > from) {
                    (true, false) => 0,
                    (false, false) => 1,
                    (false, true) => 2,
                    (true, true) => 3,
                };
                let corner = (copy_corner + 4 - usize::from(p.turn % 4)) & 3;
                if !layout
                    .star_at
                    .get(p.chart)
                    .and_then(|s| s.get(corner))
                    .copied()
                    .unwrap_or(false)
                {
                    return None;
                }
                let (i, j) = corner_at(&mesh.grid, corner);
                let v = mesh.vertex_at(i, j)?;
                layout.points.get(p.chart)?.get(v).copied()
            };
        for &x in &order_x {
            for &(y, from, q) in &order_y {
                if x != left {
                    let near = if x > left { x - 1 } else { x + 1 };
                    let beyond = dead
                        .get(idx(near, y))
                        .copied()
                        .flatten()
                        .or_else(|| dead.get(idx(x, from)).copied().flatten())
                        .or_else(|| star_between(&places, x, from, y, near));
                    if let Some(star) = beyond {
                        if let Some(slot) = dead.get_mut(idx(x, y)) {
                            *slot = Some(star);
                        }
                        continue;
                    }
                }
                put(&mut places, x, y, (x, from), q);
            }
        }
        let mut slots: Vec<Option<Block>> = Vec::new();
        for (p, d) in places.iter().zip(&dead) {
            slots.push(match (p, d) {
                (_, Some(_)) => None,
                (Some(p), None) => {
                    let mesh = layout.charts.get(p.chart).ok_or_else(lost)?;
                    Some(Block::new(mesh, *p, layout.errors.get(p.chart)))
                }
                (None, None) => {
                    return invalid(format!(
                        "the charts round chart {c} do not lie in rows and columns"
                    ))
                }
            });
        }
        // Each stand-in's lines: the lines across the side it shares with the block below or above
        // it nearer the centre's row (its columns) and with the block beside it nearer the
        // centre's column (its rows).
        for &x in &order_x {
            for &(y, from, _) in &order_y {
                let Some(star) = dead.get(idx(x, y)).copied().flatten() else {
                    continue;
                };
                let near = if x > left { x - 1 } else { x + 1 };
                let count =
                    |at: (usize, usize), along_s: bool, high: bool| -> SplineResult<usize> {
                        slots
                            .get(idx(at.0, at.1))
                            .and_then(Option::as_ref)
                            .and_then(|b| b.across_in(&layout.charts, along_s, high))
                            .as_ref()
                            .map(Vec::len)
                            .ok_or_else(lost)
                    };
                let ncols = count((x, from), true, from < y)?;
                let nrows = count((near, y), false, near < x)?;
                if let Some(slot) = slots.get_mut(idx(x, y)) {
                    *slot = Some(Block::stand_in(star, ncols, nrows));
                }
            }
        }
        let mut blocks = Vec::new();
        for b in slots {
            blocks.push(b.ok_or_else(lost)?);
        }
        let (cols, col_entry) = lines_of(&blocks, &layout.charts, w, h, (left, down), true)?;
        let (rows, row_entry) = lines_of(&blocks, &layout.charts, w, h, (left, down), false)?;
        let (cpos, rpos) = (cols.positions(), rows.positions());
        let place = |entries: &[Option<usize>], pos: &[usize]| -> SplineResult<Vec<usize>> {
            entries
                .iter()
                .map(|e| e.and_then(|id| pos.get(id).copied()).ok_or_else(lost))
                .collect()
        };
        for (b, (ce, re)) in blocks.iter_mut().zip(col_entry.iter().zip(&row_entry)) {
            b.at_col = place(ce, &cpos)?;
            b.at_row = place(re, &rpos)?;
        }
        let mut grid = Grid::empty(cols.values(), rows.values())?;
        // Per copy point: the sheet-wide point there, or the star point a stand-in stands for.
        let mut owner: BTreeMap<(usize, usize), (usize, bool)> = BTreeMap::new();
        for b in blocks.iter().filter(|b| b.dead.is_none()) {
            let (Some(mesh), Some(ids)) = (
                layout.charts.get(b.place.chart),
                layout.points.get(b.place.chart),
            ) else {
                return Err(lost());
            };
            let g = &mesh.grid;
            let (ns, nt) = (g.ns(), g.nt());
            let copy = |p: (usize, usize)| -> Option<(usize, usize)> {
                let (x, y) = turned(b.place.turn, ns, nt, p);
                Some((*b.at_col.get(x)?, *b.at_row.get(y)?))
            };
            for j in 0..nt {
                for i in 0..ns.saturating_sub(1) {
                    if g.h(i, j) {
                        connect(&mut grid, copy((i, j)), copy((i + 1, j)))?;
                    }
                }
            }
            for i in 0..ns {
                for j in 0..nt.saturating_sub(1) {
                    if g.v(i, j) {
                        connect(&mut grid, copy((i, j)), copy((i, j + 1)))?;
                    }
                }
            }
            for (&(i, j), &point) in mesh.vertices().iter().zip(ids) {
                let at = copy((i, j)).ok_or_else(lost)?;
                match owner.entry(at) {
                    Entry::Vacant(e) => {
                        e.insert((point, false));
                    }
                    Entry::Occupied(e) => {
                        if *e.get() != (point, false) {
                            return invalid(format!(
                                "two points land on one place of chart {c}'s extended chart"
                            ));
                        }
                    }
                }
            }
        }
        // The stand-ins: whole grids of their lines, their points the star point's own where no
        // chart has a point.
        for b in &blocks {
            let Some(star) = b.dead else {
                continue;
            };
            let (Some(&c0), Some(&c1), Some(&r0), Some(&r1)) = (
                b.at_col.first(),
                b.at_col.last(),
                b.at_row.first(),
                b.at_row.last(),
            ) else {
                return Err(lost());
            };
            for &x in &b.at_col {
                connect(&mut grid, Some((x, r0)), Some((x, r1)))?;
            }
            for &y in &b.at_row {
                connect(&mut grid, Some((c0, y)), Some((c1, y)))?;
            }
            for &x in &b.at_col {
                for &y in &b.at_row {
                    owner.entry((x, y)).or_insert((star, true));
                }
            }
        }
        let mesh = TMesh::from_grid(grid)?;
        let mut global = Vec::new();
        let mut points = Vec::new();
        for xy in mesh.vertices() {
            let (g, stand_in) = owner.get(xy).copied().ok_or_else(|| {
                SplineError::Invalid(format!(
                    "a vertex of chart {c}'s extended chart is no chart's point"
                ))
            })?;
            let point = ctrl.get(g).copied().ok_or_else(lost)?;
            if stand_in {
                // A stand-in is the star point's own point with weight 1 (module notes).
                global.push(STAND_IN);
                points.push(HPoint::weighted(point.project().ok_or_else(lost)?, 1.0));
            } else {
                global.push(g);
                points.push(point);
            }
        }
        let [s0, s1, t0, t1] = sheet_frames(layout.degree);
        let [cut_s1, cut_t1, cut_s0, cut_t0] = cut;
        let frame = |cutting: bool, f: usize| if cutting { 0 } else { f };
        let frames = [
            frame(cut_s0, s0),
            frame(cut_s1, s1),
            frame(cut_t0, t0),
            frame(cut_t1, t1),
        ];
        let spline = TSpline::with_frames(mesh, layout.degree, frames, points)?;
        let middle = blocks.get(idx(left, down)).ok_or_else(lost)?;
        let (own_cols, own_rows) = (middle.at_col.clone(), middle.at_row.clone());
        let mut maps = Vec::new();
        for b in blocks.iter().filter(|b| b.dead.is_none()) {
            let g = &layout.charts.get(b.place.chart).ok_or_else(lost)?.grid;
            maps.push(BlockAt {
                chart: b.place.chart,
                turn: b.place.turn,
                size: (g.ns(), g.nt()),
                cols: b.at_col.clone(),
                rows: b.at_row.clone(),
            });
        }
        let domain = layout
            .charts
            .get(c)
            .map(|m| grid_domain(&m.grid))
            .ok_or_else(lost)?;
        Ok(Unfolded {
            extended: Extended {
                spline,
                cols: own_cols,
                rows: own_rows,
                global,
                blocks: maps,
                errors: [cols.errors(), rows.errors()],
                reach,
            },
            cut,
            domain,
            blocks,
        })
    }

    /// The cut sides (in quarter turns from `+s`) through which a function that meets the chart
    /// reads past the copy.
    fn short(&self, degree: [usize; 2]) -> [bool; 4] {
        let s = &self.extended.spline;
        let g = &s.mesh.grid;
        let [hs, ht] = degree.map(|p| p.div_ceil(2));
        let mut out = [false; 4];
        for (b, &(i, j)) in s.blends.iter().zip(s.mesh.vertices()) {
            if !meets(b.support(), self.domain) {
                continue;
            }
            for (q, (slot, cut)) in out.iter_mut().zip(self.cut).enumerate() {
                let (dir, forward, h) = match q {
                    0 => (Dir::S, true, hs),
                    1 => (Dir::T, true, ht),
                    2 => (Dir::S, false, hs),
                    _ => (Dir::T, false, ht),
                };
                if cut && !*slot && g.ray_exits(i, j, dir, forward, h) {
                    *slot = true;
                }
            }
        }
        out
    }

    /// The ring rule (module notes): no function that meets the chart names one sheet line at two
    /// places among its knots along one direction.
    fn check_ring(&self, layout: &Layout, c: usize) -> SplineResult<()> {
        let s = &self.extended.spline;
        let [ps, pt] = layout.degree;
        for (b, &(i, j)) in s.blends.iter().zip(s.mesh.vertices()) {
            if !meets(b.support(), self.domain) {
                continue;
            }
            for (columns, knots, at, p) in [(true, &b.s, j, ps), (false, &b.t, i, pt)] {
                let mut seen: Vec<(usize, u32)> = Vec::new();
                for &x in knots {
                    if seen.iter().any(|&(y, _)| y == x) {
                        continue;
                    }
                    let Some(class) = self.class_at(layout, columns, x, at) else {
                        continue;
                    };
                    if seen.iter().any(|&(_, k)| k == class) {
                        return invalid(format!(
                            "a ring of charts needs at least {} squares round it; the one through chart {c} along {} has fewer",
                            p + 2,
                            if columns { "s" } else { "t" }
                        ));
                    }
                    seen.push((x, class));
                }
            }
        }
        Ok(())
    }

    /// The key class of the copy's line `x` (a column when `columns`, else a row) where the copy's
    /// line `at` across it meets it.
    fn class_at(&self, layout: &Layout, columns: bool, x: usize, at: usize) -> Option<u32> {
        for b in self.blocks.iter().filter(|b| b.dead.is_none()) {
            let (along, across) = if columns {
                (&b.at_col, &b.at_row)
            } else {
                (&b.at_row, &b.at_col)
            };
            let (Some(&lo), Some(&hi)) = (across.first(), across.last()) else {
                continue;
            };
            if !(lo..=hi).contains(&at) {
                continue;
            }
            let Some(k) = along.iter().position(|&y| y == x) else {
                continue;
            };
            let &(d, own, _) = b.lines(columns).get(k)?;
            return layout
                .lines
                .get(b.place.chart)?
                .get(way(d))?
                .get(own)
                .copied();
        }
        None
    }
}

/// A chart's maximal runs of edges, columns then rows.
fn runs(mesh: &TMesh) -> Vec<Segment> {
    let g = &mesh.grid;
    let (ns, nt) = (g.ns(), g.nt());
    let mut out = Vec::new();
    for i in 0..ns {
        let mut from = None;
        for j in 0..nt {
            match (g.v(i, j), from) {
                (true, None) => from = Some(j),
                (false, Some(f)) => {
                    out.push(Segment::Column { i, j0: f, j1: j });
                    from = None;
                }
                _ => {}
            }
        }
    }
    for j in 0..nt {
        let mut from = None;
        for i in 0..ns {
            match (g.h(i, j), from) {
                (true, None) => from = Some(i),
                (false, Some(f)) => {
                    out.push(Segment::Row { j, i0: f, i1: i });
                    from = None;
                }
                _ => {}
            }
        }
    }
    out
}

/// A chart as saved: every value, or only those `saved` says (module notes).
fn chart_def(mesh: &TMesh, saved: Option<&[Vec<bool>; 2]>) -> ChartDef {
    let g = &mesh.grid;
    let keep = |w: usize, x: usize, v: f64| -> Option<f64> {
        let own = saved.is_none_or(|s| s.get(w).and_then(|l| l.get(x)).copied().unwrap_or(true));
        own.then_some(v)
    };
    ChartDef {
        s: g.s
            .iter()
            .enumerate()
            .map(|(x, &v)| keep(0, x, v))
            .collect(),
        t: g.t
            .iter()
            .enumerate()
            .map(|(x, &v)| keep(1, x, v))
            .collect(),
        segments: runs(mesh),
    }
}

impl TSpline {
    /// A T-spline atlas (module notes) from its charts, its joins, a bi-degree and the sheet-wide
    /// control points (homogeneous, in the order the points first appear). Refused, naming the
    /// cause, unless every structural check (module notes) holds; star points, slits, rings
    /// that turn and closed sheets are refused as not yet built. One chart without joins is
    /// [`TSpline::from_homogeneous`]'s T-spline, bit for bit.
    pub fn from_charts(
        degree: [usize; 2],
        charts: &[ChartDef],
        joins: &[Join],
        ctrl: Vec<HPoint>,
    ) -> SplineResult<TSpline> {
        assemble(Layout::new(degree, charts, joins)?, ctrl)
    }

    /// The number of sheet-wide points of the atlas `charts` and `joins` make, after
    /// [`TSpline::from_charts`]'s structural checks.
    pub(super) fn point_count(
        degree: [usize; 2],
        charts: &[ChartDef],
        joins: &[Join],
    ) -> SplineResult<usize> {
        Ok(Layout::new(degree, charts, joins)?.count)
    }

    /// [`TSpline::from_charts`] with each chart's control points given in its own
    /// [`TMesh::vertices`] order; a point shared through a join must be the same in every chart.
    pub fn from_chart_points(
        degree: [usize; 2],
        charts: &[ChartDef],
        joins: &[Join],
        points: &[Vec<HPoint>],
    ) -> SplineResult<TSpline> {
        let layout = Layout::new(degree, charts, joins)?;
        let ctrl = layout.global_points(points)?;
        assemble(layout, ctrl)
    }

    /// The number of charts: 1 for a plain T-spline.
    pub fn chart_count(&self) -> usize {
        self.atlas.as_deref().map_or(1, |a| a.charts.len())
    }

    /// The joins: none for a plain T-spline.
    pub fn joins(&self) -> &[Join] {
        self.atlas
            .as_deref()
            .map_or(&[][..], |a| a.joins.as_slice())
    }

    /// Chart `chart`'s T-mesh: [`TSpline::mesh`] for chart 0.
    pub fn chart_mesh(&self, chart: usize) -> Option<&TMesh> {
        match self.atlas.as_deref() {
            None => (chart == 0).then_some(&self.mesh),
            Some(a) => a.charts.get(chart),
        }
    }

    /// Chart `chart`'s frame counts: 0 on a joined side.
    pub fn chart_frames(&self, chart: usize) -> Option<[usize; 4]> {
        self.chart_mesh(chart).map(|m| m.grid.frames)
    }

    /// Chart `chart`'s domain `[[s₀, s₁], [t₀, t₁]]` in its own parameters.
    pub fn chart_domain(&self, chart: usize) -> Option<[[f64; 2]; 2]> {
        self.chart_mesh(chart).map(|m| grid_domain(&m.grid))
    }

    /// The sheet-wide point of each of chart `chart`'s vertices, in [`TMesh::vertices`] order.
    pub fn chart_points(&self, chart: usize) -> Option<Vec<usize>> {
        match self.atlas.as_deref() {
            None => (chart == 0).then(|| (0..self.mesh.vertices().len()).collect()),
            Some(a) => a.points.get(chart).cloned(),
        }
    }

    /// The sheet-wide point of each of chart `chart`'s vertices; `None` for a plain T-spline,
    /// whose points are its vertices.
    pub(super) fn chart_ids(&self, chart: usize) -> Option<&[usize]> {
        self.atlas
            .as_deref()
            .and_then(|a| a.points.get(chart))
            .map(Vec::as_slice)
    }

    /// The charts as [`TSpline::from_charts`] takes them, a value `None` where it is carried from a
    /// lower chart through a join (module notes).
    pub fn chart_defs(&self) -> Vec<ChartDef> {
        match self.atlas.as_deref() {
            None => vec![chart_def(&self.mesh, None)],
            Some(a) => a
                .charts
                .iter()
                .zip(&a.saved)
                .map(|(m, saved)| chart_def(m, Some(saved)))
                .collect(),
        }
    }

    /// The point at `(s, t)` of chart `chart`, in its own parameters (on its extended chart).
    pub fn eval_in(&self, chart: usize, s: f64, t: f64) -> SplineResult<Vec3> {
        let [a, _, _] = self.sums_in(chart, s, t, 0)?;
        a.project().ok_or_else(|| {
            SplineError::Invalid(format!("the blending functions vanish at ({s}, {t})"))
        })
    }

    /// The point and the first partial derivatives at `(s, t)` of chart `chart`.
    pub fn derivs_in(&self, chart: usize, s: f64, t: f64) -> SplineResult<[Vec3; 3]> {
        let [a, a_s, a_t] = self.sums_in(chart, s, t, 1)?;
        let p = a.project().ok_or_else(|| {
            SplineError::Invalid(format!("the blending functions vanish at ({s}, {t})"))
        })?;
        let d = |h: HPoint| (h.xyz() - p * h.w) / a.w;
        Ok([p, d(a_s), d(a_t)])
    }

    /// The unit normal at `(s, t)` of chart `chart`, if the surface is regular there.
    pub fn normal_in(&self, chart: usize, s: f64, t: f64) -> SplineResult<Option<Vec3>> {
        let [_, ds, dt] = self.derivs_in(chart, s, t)?;
        Ok(ds.cross(dt).normalized())
    }

    /// The homogeneous sums at `(s, t)` of chart `chart`, each side of the knots read from the
    /// chart's own domain.
    pub(super) fn sums_in(
        &self,
        chart: usize,
        s: f64,
        t: f64,
        n: usize,
    ) -> SplineResult<[HPoint; 3]> {
        let Some(atlas) = self.atlas.as_deref() else {
            if chart != 0 {
                return invalid(format!("no chart {chart}"));
            }
            let sides = self.sides(s, t)?;
            return Ok(self.sums_with(s, t, sides, n));
        };
        let (mesh, ext) = atlas.chart(chart)?;
        let domain = grid_domain(&mesh.grid);
        let sides = sides_in(domain, s, t)?;
        // A star square is its star face: evaluation and faces agree.
        if let Some(sums) = atlas.star.sums(chart, domain, s, t, n) {
            return Ok(sums);
        }
        Ok(ext.spline.sums_with(s, t, sides, n))
    }
}

/// The faces of an atlas's sheet (module notes): one tensor face per chart, keyed sheet-wide; with
/// star points, the star faces and each chart's core rectangles (the `star_atlas` module).
pub(super) fn sheet_faces(atlas: &Atlas, count: usize) -> SplineResult<Vec<SheetFace>> {
    if !atlas.star.squares.is_empty() {
        return star_atlas::sheet_faces(atlas, count);
    }
    let mut out = Vec::with_capacity(atlas.charts.len());
    for (c, ((mesh, e), ids)) in atlas
        .charts
        .iter()
        .zip(&atlas.ext)
        .zip(&atlas.points)
        .enumerate()
    {
        let one = e.spline.as_one_tensor();
        if !one.mesh.is_regular() {
            return Err(SplineError::Unsupported(format!(
                "chart {c} cannot be carried across to one tensor face, and the Bézier elements of a sheet of several charts are not yet built"
            )));
        }
        let rect = grid_domain(&mesh.grid);
        // Declared, not yet counted: the face's net is cut from the copy's one-tensor form, whose
        // rounding has no counted bound yet (as for the attachment's strips), so its `rounding` is
        // `None`
        // and an edge it shares takes the body's tolerance, not a γ_K floor of its own.
        let piece = restrict(&one.tensor_form()?.clamped()?, rect)?;
        let surface = NurbsSurface::from_homogeneous(piece.degree, piece.knots, piece.ctrl)
            .map_err(from_surface)?;
        let g = &mesh.grid;
        let [f0, f1, f2, f3] = g.frames;
        let (i0, i1) = (f0, g.ns().saturating_sub(1 + f1));
        let (j0, j1) = (f2, g.nt().saturating_sub(1 + f3));
        let key = |i: usize, j: usize| -> SplineResult<u32> {
            let k = mesh
                .vertex_at(i, j)
                .and_then(|v| ids.get(v).copied())
                .ok_or_else(|| {
                    SplineError::Invalid(format!("chart {c}'s domain corner is no cage point"))
                })?;
            u32::try_from(k)
                .map_err(|_| SplineError::TooLarge("more sheet points than keys".into()))
        };
        let line = |d: Dir, x: usize| -> u32 {
            atlas
                .lines
                .get(c)
                .and_then(|l| l.get(way(d)))
                .and_then(|l| l.get(x))
                .copied()
                .unwrap_or(u32::MAX)
        };
        let (k00, k10, k11, k01) = (key(i0, j0)?, key(i1, j0)?, key(i1, j1)?, key(i0, j1)?);
        let [[u0, u1], [v0, v1]] = rect;
        let at = |key: u32, at: f64| SidePoint { key, at };
        out.push(SheetFace {
            surface,
            rect,
            sides: [
                vec![at(k00, u0), at(k10, u1)],
                vec![at(k10, v0), at(k11, v1)],
                vec![at(k01, u0), at(k11, u1)],
                vec![at(k00, v0), at(k01, v1)],
            ],
            lines: [
                line(Dir::T, j0),
                line(Dir::S, i1),
                line(Dir::T, j1),
                line(Dir::S, i0),
            ],
            tolerance: [vec![None], vec![None], vec![None], vec![None]],
            cut: SideCut::Boundary,
        });
    }
    let rounding = vec![None; out.len()];
    edge_floors(&mut out, &rounding);
    Ok(out)
}

/// The extended charts of the atlas `charts` and `joins` make, with its points `ctrl`, each grown
/// to the reach given (one per chart, as [`Extended::reach`]) rather than to its own needs: a
/// refinement reads a chart's copy before and after on one layout of blocks (the `cage` module's
/// `refine_atlas` notes). Refining only adds lines, so a copy after needs no more reach than before.
pub(super) fn extended_with(
    degree: [usize; 2],
    charts: &[ChartDef],
    joins: &[Join],
    ctrl: &[HPoint],
    reach: &[[usize; 4]],
) -> SplineResult<Vec<Extended>> {
    let layout = Layout::new(degree, charts, joins)?;
    if ctrl.len() != layout.count || reach.len() != layout.charts.len() {
        return invalid("extended charts of an atlas with another number of points or charts");
    }
    let mut out = Vec::with_capacity(reach.len());
    for (c, &r) in reach.iter().enumerate() {
        out.push(Unfolded::new(&layout, ctrl, c, r)?.extended);
    }
    Ok(out)
}

/// The lines of the extended chart `new` (of the atlas `after`) that are the lines of `old` (of
/// `before`), one way each (`[columns, rows]`): `after` a refinement of `before`, so each chart's
/// lines before are among its lines after, at the same values bit for bit (saved values are kept
/// and carried ones derived again from them by the same sums), and the two copies have one layout
/// of blocks ([`extended_with`]). A line of `old` is found through a block that holds it: its
/// chart's own line, that line after, and the block's place for it in `new`.
pub(super) fn line_maps(
    before: &Atlas,
    after: &Atlas,
    old: &Extended,
    new: &Extended,
) -> SplineResult<[Vec<usize>; 2]> {
    let moved = || SplineError::Invalid("a line lost its place in a refinement".into());
    if old.blocks.len() != new.blocks.len() {
        return Err(moved());
    }
    let grid = &old.spline.mesh.grid;
    let mut maps: [Vec<Option<usize>>; 2] = [vec![None; grid.ns()], vec![None; grid.nt()]];
    for (bo, bn) in old.blocks.iter().zip(&new.blocks) {
        if (bo.chart, bo.turn) != (bn.chart, bn.turn) {
            return Err(moved());
        }
        let (mo, mn) = (
            before.charts.get(bo.chart).ok_or_else(moved)?,
            after.charts.get(bn.chart).ok_or_else(moved)?,
        );
        let even = bo.turn % 2 == 0;
        for (columns, placed, there) in [(true, &bo.cols, &bn.cols), (false, &bo.rows, &bn.rows)] {
            for (p, &copy) in placed.iter().enumerate() {
                let probe = if columns { (p, 0) } else { (0, p) };
                let (i, j) = unturned(bo.turn, bo.size.0, bo.size.1, probe);
                // The own line: a column of the copy is the chart's column on an even turn.
                let own_s = columns == even;
                let (values, x) = if own_s {
                    (&mo.grid.s, i)
                } else {
                    (&mo.grid.t, j)
                };
                let v = values.get(x).copied().ok_or_else(moved)?;
                let after_values = if own_s { &mn.grid.s } else { &mn.grid.t };
                let y = after_values
                    .iter()
                    .position(|&w| w == v)
                    .ok_or_else(moved)?;
                let point = if own_s { (y, 0) } else { (0, y) };
                let (px, py) = turned(bn.turn, bn.size.0, bn.size.1, point);
                let q = if columns { px } else { py };
                let target = *there.get(q).ok_or_else(moved)?;
                let slot = maps
                    .get_mut(usize::from(!columns))
                    .and_then(|m| m.get_mut(copy))
                    .ok_or_else(moved)?;
                let current = *slot;
                match current {
                    None => *slot = Some(target),
                    Some(t) if t == target => {}
                    Some(_) => return Err(moved()),
                }
            }
        }
    }
    let [cols, rows] = maps;
    // One to one: with a repeated knot two lines of one value could both find the first of them.
    let done = |m: Vec<Option<usize>>| -> SplineResult<Vec<usize>> {
        let out: Vec<usize> = m
            .into_iter()
            .map(|x| x.ok_or_else(moved))
            .collect::<SplineResult<_>>()?;
        let mut seen = out.clone();
        seen.sort_unstable();
        seen.dedup();
        if seen.len() != out.len() {
            return Err(SplineError::Unsupported(
                "refining an atlas whose charts repeat a knot: two lines of one value cannot be told apart"
                    .into(),
            ));
        }
        Ok(out)
    };
    Ok([done(cols)?, done(rows)?])
}

/// The unit edges of `grown` that `ext`'s grid lacks (a refinement of the copy grew it, the `refine`
/// module's `records_onto`), each as a cut of the chart that holds it, in that chart's own values
/// (`charts` the atlas's meshes, `ext` one of its extended charts). An edge is mapped through the
/// block of the copy whose index ranges hold both its ends, an end on a line that block's chart lacks
/// (a line of another block, merged into the copy) at the value the block's placement gives it
/// (`block_value`), so the chart gains that line there. Refused, naming it, where no chart's block
/// holds the edge: inside a stand-in, which only the stand-ins' own functions reach, and those are
/// no records (the `cage` module's `refine_atlas` notes).
pub(super) fn grown_cuts(
    ext: &Extended,
    charts: &[TMesh],
    grown: &Grid,
) -> SplineResult<Vec<(usize, Cut)>> {
    let g = &ext.spline.mesh.grid;
    let (ns, nt) = (grown.ns(), grown.nt());
    let mut edges: Vec<((usize, usize), (usize, usize))> = Vec::new();
    for j in 0..nt {
        for i in 0..ns.saturating_sub(1) {
            if grown.h(i, j) && !g.h(i, j) {
                edges.push(((i, j), (i + 1, j)));
            }
        }
    }
    for i in 0..ns {
        for j in 0..nt.saturating_sub(1) {
            if grown.v(i, j) && !g.v(i, j) {
                edges.push(((i, j), (i, j + 1)));
            }
        }
    }
    let mut out = Vec::with_capacity(edges.len());
    for (a, b) in edges {
        // The block whose index ranges hold both ends; an end on a line the block's chart lacks
        // (a line of another block merged into the copy) gets its chart's value by the block's
        // placement (a block's copy values are its own, turned by `±1` and shifted).
        let inside = |bl: &BlockAt, (x, y): (usize, usize)| {
            matches!((bl.cols.first(), bl.cols.last(), bl.rows.first(), bl.rows.last()),
                (Some(&x0), Some(&x1), Some(&y0), Some(&y1)) if x0 <= x && x <= x1 && y0 <= y && y <= y1)
        };
        let Some(bl) = ext.blocks.iter().find(|bl| inside(bl, a) && inside(bl, b)) else {
            return Err(SplineError::Unsupported(format!(
                "refining across charts needs an edge of the extended chart at {a:?} to {b:?} that lies in no chart's block (in a stand-in for a star point's missing quadrant)"
            )));
        };
        let mesh = charts.get(bl.chart).ok_or_else(lost)?;
        let own = |p: (usize, usize)| -> SplineResult<(f64, f64)> {
            let (x, y) = p;
            let (s_from_cols, cv) = block_value(bl, mesh, grown, true, x)?;
            let (_, rv) = block_value(bl, mesh, grown, false, y)?;
            Ok(if s_from_cols { (cv, rv) } else { (rv, cv) })
        };
        let ((sa, ta), (sb, tb)) = (own(a)?, own(b)?);
        let cut = if sa == sb {
            Cut::S {
                s: sa,
                t0: ta.min(tb),
                t1: ta.max(tb),
            }
        } else {
            Cut::T {
                t: ta,
                s0: sa.min(sb),
                s1: sa.max(sb),
            }
        };
        out.push((bl.chart, cut));
    }
    Ok(out)
}

/// The chart's own value of the copy's line `x` (a column when `columns`) in the block `bl`, and
/// whether that line is one of the chart's columns (`s`): the chart's own line's value where the
/// block places one there, else carried by the block's placement from its first line, `w = w₀ ±
/// (x̂ − x̂₀)` with the sign of the block's turn on that axis (as `Block::new` turns its values), so
/// a line merged into the copy from another block becomes a line of this chart at that place.
fn block_value(
    bl: &BlockAt,
    mesh: &TMesh,
    copy: &Grid,
    columns: bool,
    x: usize,
) -> SplineResult<(bool, f64)> {
    let even = bl.turn % 2 == 0;
    let own_s = columns == even;
    let placed = if columns { &bl.cols } else { &bl.rows };
    let own_values = if own_s { &mesh.grid.s } else { &mesh.grid.t };
    let own_index = |p: usize| -> usize {
        let probe = if columns { (p, 0) } else { (0, p) };
        let (i, j) = unturned(bl.turn, bl.size.0, bl.size.1, probe);
        if own_s {
            i
        } else {
            j
        }
    };
    if let Some(p) = placed.iter().position(|&c| c == x) {
        let w = own_values.get(own_index(p)).copied().ok_or_else(lost)?;
        return Ok((own_s, w));
    }
    let copy_values = if columns { &copy.s } else { &copy.t };
    let first = placed.first().copied().ok_or_else(lost)?;
    let w0 = own_values.get(own_index(0)).copied().ok_or_else(lost)?;
    let (v, v0) = (
        copy_values.get(x).copied().ok_or_else(lost)?,
        copy_values.get(first).copied().ok_or_else(lost)?,
    );
    let negative = if columns {
        matches!(bl.turn % 4, 1 | 2)
    } else {
        matches!(bl.turn % 4, 2 | 3)
    };
    Ok((
        own_s,
        if negative {
            w0 - (v - v0)
        } else {
            w0 + (v - v0)
        },
    ))
}
