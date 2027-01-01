//! Star points in an atlas: which squares are star squares, rule (Z) checked on the extended
//! charts, the star faces built by [`super::star`] from the cage points the atlas holds, the sheet's
//! faces with them, the rings and clusters that edits keep whole, and the n-gon start.
//!
//! # Star squares
//!
//! A star point is an interior chart corner where `n ≠ 4` charts meet (the `atlas` module notes).
//! In each sector it has a *star square*: the chart's face at that corner, which must be one unsplit
//! square (its four corners cage points and no other cage point on its sides). A square whose
//! corners hold two or more star points is one star square, built once. Its face is in its own
//! parameters `[0, 9]²`, the chart's not turned: `u = 9 (s − s₀)/d_s`, `v = 9 (t − t₀)/d_t`, the
//! face's corner `c` the chart's corner `c`. That is [`super::star`]'s numbering: a chart corner's
//! first side is its spoke `k` (the `atlas` module's `corner_sides`), so the square is the star
//! point's sector `k`, its spoke `k` running to the square's corner `c + 1`.
//!
//! # The rings FP reads
//!
//! A star point's ring is read round its fan: spoke `k` is sector `k`'s star square's corner after
//! the star point, face point `k` the corner across from it. A valence-4 corner's ring is its 3 × 3
//! block, read on the extended chart of the chart whose square names it first: the next cage point
//! along each of the four lines through it, and the four points across. Each square's corner then
//! names its ring's sector by the square itself: the sector whose spoke runs to the next corner,
//! whose next spoke runs to the corner before and whose face point is the corner across. So rings
//! read in different charts agree, whatever the turns between them, and [`super::star::build`]
//! checks that every two rings agree on the squares beside their edge.
//!
//! # Rule (Z)
//!
//! Checked on the functions: on every chart's extended chart, every
//! blending function whose support meets a star square `Q` in an area must there be the uniform
//! cubic B-spline of the star point's one spacing `d`. A cubic's piece on its knot interval
//! `[k_m, k_(m+1)]` depends on the knots `k_(m−2) … k_(m+3)` that the function has, so `Q` must be
//! one knot interval of each such function each way, and each interval among those knots must be
//! `d`. Intervals are compared to the rounding of their values: each copy line carries its bound
//! (the `atlas` module notes), and two differences agree when `|(a₁ − a₀) − (b₁ − b₀)| ≤ (Σ e + γ₃
//! Σ |v|)(1 + γ₄)` (three subtractions; the factor covers the bound's own sum). A breach is refused,
//! naming the star point, its place and the part of the rule: its rings (a T-junction or an uneven
//! square among the 3 × 3 squares of a sector) or the sheet's side (a function there reads a frame
//! line: the star point stands fewer than 2 squares from the side, or 2 squares with its frame line
//! not at the spacing `d`).
//!
//! # Linear cages
//!
//! A linear cage has star points but no star squares, (Z), rings or clusters. On its
//! extended chart a stand-in anchored in the missing quadrant has the knots `(−2, −1, 0) d` each way,
//! so its support `[−2d, 0]²` meets the chart in no area, and every other stand-in's lies farther
//! off: the chart's own surface there is the T-spline's, bilinear on each unsplit square (the face
//! `star::build_linear` makes) and right on split ones too. So its charts are whole tensor faces, as
//! charts without star points are, and a split next to a star point is a plain split.
//!
//! # Faces
//!
//! A chart's domain less its star squares is cut into core rectangles: columns between the star
//! squares' sides along `s`, each from the star squares under it to those above it, neighbours with
//! the same rows made one (at most three for star squares of one spacing). Each is cut from the
//! chart's extended chart's one-tensor form, as a chart without star points is whole (today's rule
//! and work limit, the `atlas` module notes). A face's side is broken at every corner of the chart's
//! faces on it and, on a joined side, at every face corner of the chart across: a cage point there is
//! found by its class on the other side, any other corner carried through the join's map (`o ± (w −
//! a₀)`, the `atlas` module notes). So the two faces along a join break at the same points and every
//! inner edge is shared by two faces. A corner that is a cage point is keyed by its class, any other
//! by a new key shared through the join; two charts' own such corners that the map brings within
//! their rounding of each other (`|v̂₁ − v̂₂| ≤ (Σ e + γ₄ Σ |v|)(1 + γ₄)`, the values' bounds and the
//! map's roundings) are one point with one key. Each side that is one piece takes its curve as the
//! net's boundary row, a broken side its iso-curve segments, side by side ([`SideCut::Boundary`]):
//! two star faces across a spoke then share their curve bit for bit.
//! Rounding floors are `None`, declared, as for the atlas's tensor faces: the
//! star faces' coefficients carry their counted sizes ([`super::star::StarFace::bound`]), the core
//! rectangles none yet. That no stand-in of an extended chart shapes a core rectangle (the `atlas`
//! module notes) is checked on their supports before the rectangles are cut.
//!
//! # Rings and clusters
//!
//! A cage square is in a star point's rings when its middle lies within `3 d` of a place the star
//! point has on its chart's extended chart, along both parameters. By (Z) the squares there are the
//! 3 × 3 squares of spacing `d` in each sector, whose middles lie within `2.5 d`, and every other
//! square's middle lies `3.5 d` or more away, so the test needs no tolerance. A cluster is the
//! connected union of overlapping rings; a ring split splits every square within two rings (middles
//! within `2 d`) of every star point of its cluster. The count of ring splits: a forced line at the
//! distance `x` from the star point clears the rings after the least `k ≥ 1` with `x ≥ 3d/2^k` or
//! `x ∈ (d/2^k) ℤ` (to the rounding of `x`), each test with its own floor. The line is followed along
//! its whole carried path: every chart the carry enters is read. A ring split adds at most
//! [`RING_SPLIT_POINTS`] cage points per sector: the early refusal past [`MAX_POINTS`] before
//! anything changes. It leaves out carries and closure lines, so every edit that adds points
//! checks the cage's real count after it, and that check is the one that decides.
//!
//! # The n-gon start
//!
//! A regular `n`-gon inscribed in the `w × h` ellipse round the origin, vertex 0 on `+y`. Chart `k`
//! is the kite (centre, middle of side `k`, vertex `k + 1`, middle of side `k + 1`), `s` along the
//! centre's first spoke and `t` along its second, each of `spans` unit squares and its two sheet
//! sides' frame lines; chart `k`'s side `S0` is joined to chart `k + 1`'s `T0`. Every cage point sits
//! at the bilinear kite map of its Greville point (its knots read on its first chart), `z = 0.0`:
//! the star faces and the core rectangles are affine combinations of the points, so every
//! coefficient's `z` is `0.0`, and each kite's far corner, at the map's `(1, 1)`, is the polygon's
//! vertex bit for bit.
//!
//! Not upstream (SMLib has no star points). Deviations: none. No recursion.

use std::collections::BTreeMap;

use super::atlas::{
    corner_at, same_way, turn, Atlas, Extended, Fan, MAX_POINTS, MAX_VALENCE, STAND_IN,
};
use super::attach::restrict;
use super::mesh::{Grid, IndexRect, TMesh};
use super::sheet::{edge_floors, from_surface, SheetFace, SideCut, SidePoint, Unkeyed};
use super::star::{self, Corner, StarNet, StarSquare, StarSurface, StarVertex};
use super::{
    grid_domain, invalid, AddedLine, ChartDef, Dir, Join, Segment, Side, SplineError, SplineResult,
    TSpline, Tensor,
};
use crate::basis::{local_basis, Side as Limit};
use crate::spline::NurbsSurface;
use cad_geom::bezier::HPoint;
use cad_geom::det;
use cad_geom::interval::gamma;
use cad_values::Vec3;

/// Most ring splits one forced line may ask for: past `2⁻¹⁰⁷⁴` a spacing is no number.
const MAX_RING_SPLITS: usize = 1100;

/// Most cage points one ring split adds per sector of a star point (module notes, Rings and
/// clusters): the sector's 2 × 2 squares become 4 × 4, `5² − 3² = 16` points, and where they meet
/// the sheet's side their 2 new lines along each of its two sides there go on across the frame band,
/// 2 points more per side: 20. (Spoke points are shared by two sectors, so this bounds them twice.)
/// The carries and the closure's lines are not in it: the count is an early refusal, and every
/// edit that adds points checks the cage's real count against [`MAX_POINTS`] after it.
pub(super) const RING_SPLIT_POINTS: usize = 20;

/// A star point of a cage ([`TSpline::star_points`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StarPoint {
    /// Its sheet-wide point.
    pub point: usize,
    /// The number of charts round it.
    pub valence: usize,
    /// The side `d` of its squares, in its first chart's parameters.
    pub spacing: f64,
    /// Whether its tangent plane is certified. `false` where the ring round it is
    /// degenerate: the surface is then G1 there only in its parameters.
    pub tangent_plane: bool,
}

/// A side of the sheet ([`TSpline::sheet_sides`]): a chart side that is not joined, with the cage
/// points on its edge row (the line where the domain ends) in order along it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SheetSide {
    /// The chart.
    pub chart: usize,
    /// Its side.
    pub side: Side,
    /// The sheet-wide points along the side, rising along it.
    pub points: Vec<usize>,
}

/// What an edit did besides its own lines ([`TSpline::split_squares_report`],
/// [`TSpline::closed_to_suitable_report`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SplitReport {
    /// The star points whose rings were split, once per ring split, numbered as in the result.
    pub round_star: Vec<usize>,
    /// The lines the closure to analysis-suitability added, in the order it added them.
    pub closed: Vec<AddedLine>,
}

/// A star point as the atlas keeps it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct StarInfo {
    /// Its sheet-wide point.
    pub(super) point: usize,
    /// Its sectors anticlockwise: chart and corner.
    pub(super) sectors: Vec<(usize, usize)>,
    /// Each sector's star square (an index into [`StarData::squares`]).
    pub(super) squares: Vec<usize>,
    /// Its spacing as its first square's two sides along `s`: values and rounding bounds.
    pub(super) step: [(f64, f64); 2],
    /// Whether its tangent plane is certified.
    pub(super) tangent: bool,
}

impl StarInfo {
    /// The spacing `d`.
    pub(super) fn d(&self) -> f64 {
        let [(a, _), (b, _)] = self.step;
        b - a
    }

    /// The bound of `d`'s distance from its exact value.
    fn d_err(&self) -> f64 {
        let [(a, ea), (b, eb)] = self.step;
        (ea + eb + gamma(1) * (a.abs() + b.abs())) * (1.0 + gamma(2))
    }
}

/// A star square: a chart's face at a star point.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct StarSq {
    /// The chart.
    pub(super) chart: usize,
    /// Its rectangle in the chart's parameters.
    pub(super) rect: [[f64; 2]; 2],
    /// Its index rectangle in the chart's grid.
    pub(super) index: IndexRect,
    /// Its corners' sheet-wide points, in the chart's corner order.
    pub(super) corners: [usize; 4],
}

/// A star point's place on an extended chart: per direction, its parameter and that
/// parameter's rounding bound.
pub(super) type Place = [(f64, f64); 2];

/// An atlas's star points, star squares and their faces (module notes).
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct StarData {
    /// Whether the cage is cubic: a linear cage has star points but no star squares, rings or
    /// clusters (module notes, Linear cages).
    pub(super) cubic: bool,
    pub(super) stars: Vec<StarInfo>,
    pub(super) squares: Vec<StarSq>,
    /// One per square on `[0, 9]²`: FP's face.
    pub(super) faces: Vec<Tensor>,
    /// Per chart and star point: the star point's places on the chart's extended chart, its
    /// parameters there and their rounding bounds.
    pub(super) places: Vec<Vec<Vec<Place>>>,
    /// FP's construction, for a cubic cage.
    pub(super) surface: Option<StarSurface>,
}

fn lost() -> SplineError {
    SplineError::Invalid("a star point's square left its chart".into())
}

/// A usize as an f64 (the counts here are small).
fn small(x: usize) -> f64 {
    f64::from(u32::try_from(x).unwrap_or(u32::MAX))
}

/// A parameter value's key bits (`-0` taken as `0`).
fn bits(x: f64) -> u64 {
    (x + 0.0).to_bits()
}

/// The star point `p` named by its index and place.
pub(super) fn named(p: usize, ctrl: &[HPoint]) -> String {
    match ctrl.get(p).and_then(|h| h.project()) {
        Some(x) => format!("the star point {p} at ({}, {}, {})", x.x, x.y, x.z),
        None => format!("the star point {p}"),
    }
}

/// A breach of rule (Z) at the star point `p` in chart `chart`: of its rings, or near the sheet's
/// side.
fn z_breach(p: usize, ctrl: &[HPoint], chart: usize, side: bool) -> SplineError {
    let why = if side {
        "it must stand at least 2 squares from the sheet's side, and at 2 squares its frame line must be at the same spacing"
    } else {
        "the 3 × 3 squares next to it in each sector must be unsplit squares of one spacing, with no T-junction among them"
    };
    SplineError::Invalid(format!(
        "{} breaks rule (Z) in chart {chart}: {why}",
        named(p, ctrl)
    ))
}

/// The grid point of an index rectangle's corner `c` (the chart's corner order).
fn index_corner(f: IndexRect, c: usize) -> (usize, usize) {
    match c & 3 {
        0 => (f.i0, f.j0),
        1 => (f.i1, f.j0),
        2 => (f.i1, f.j1),
        _ => (f.i0, f.j1),
    }
}

/// The face of `mesh` at its corner `corner`, when it is one unsplit square: its four corners
/// cage points and no other cage point on its sides.
fn corner_face(mesh: &TMesh, corner: usize) -> Option<IndexRect> {
    let f = corner_cell(mesh, corner)?;
    let corner_of = |x: usize, y: usize| (x == f.i0 || x == f.i1) && (y == f.j0 || y == f.j1);
    let along = (f.i0..=f.i1).flat_map(|x| [(x, f.j0), (x, f.j1)]);
    let up = (f.j0..=f.j1).flat_map(|y| [(f.i0, y), (f.i1, y)]);
    if along
        .chain(up)
        .any(|(x, y)| mesh.vertex_at(x, y).is_some() != corner_of(x, y))
    {
        return None;
    }
    Some(f)
}

/// The sheet-wide points at an index rectangle's four corners.
fn face_points(mesh: &TMesh, ids: &[usize], f: IndexRect) -> Option<[usize; 4]> {
    let at = |c: usize| {
        let (i, j) = index_corner(f, c);
        mesh.vertex_at(i, j).and_then(|v| ids.get(v).copied())
    };
    Some([at(0)?, at(1)?, at(2)?, at(3)?])
}

/// Whether two differences of line values agree within the rounding of their four values and the
/// three subtractions (module notes, Rule (Z)).
fn same_step(a: [(f64, f64); 2], b: [(f64, f64); 2]) -> bool {
    let [(a0, ea0), (a1, ea1)] = a;
    let [(b0, eb0), (b1, eb1)] = b;
    let diff = (a1 - a0) - (b1 - b0);
    let bound = (ea0 + ea1 + eb0 + eb1 + gamma(3) * (a0.abs() + a1.abs() + b0.abs() + b1.abs()))
        * (1.0 + gamma(4));
    diff.abs() <= bound
}

/// How a function's knots one way lie on a star square's interval (module notes, Rule (Z)).
enum Fit {
    /// The uniform spline's of the spacing.
    Even,
    /// A knot lies inside the square.
    Split,
    /// An interval among the knots that shape the square is not the spacing: the knots from the
    /// first to the second index.
    Uneven(usize, usize),
}

/// The knots `vals` (their bounds by `err(i)`) on the square's interval `q`, against the spacing
/// `step`.
fn fit(vals: &[f64], err: &dyn Fn(usize) -> f64, q: [f64; 2], step: [(f64, f64); 2]) -> Fit {
    let n = vals.len();
    let at = |i: usize| vals.get(i).copied().unwrap_or(f64::NAN);
    let Some(m) = (0..n.saturating_sub(1)).find(|&m| at(m) <= q[0] && at(m + 1) >= q[1]) else {
        return Fit::Split;
    };
    let lo = m.saturating_sub(2);
    let hi = (m + 2).min(n.saturating_sub(2));
    for i in lo..=hi {
        if !same_step([(at(i), err(i)), (at(i + 1), err(i + 1))], step) {
            return Fit::Uneven(lo, hi + 1);
        }
    }
    Fit::Even
}

/// Whether the support `a` meets the rectangle `b` in an area.
fn overlaps(a: [[f64; 2]; 2], b: [[f64; 2]; 2]) -> bool {
    let [[s0, s1], [t0, t1]] = a;
    let [[a0, a1], [b0, b1]] = b;
    s1 > a0 && s0 < a1 && t1 > b0 && t0 < b1
}

/// The star points of a checked atlas (module notes): their squares, rule (Z) on every chart's
/// extended chart, and their faces; a linear cage's star points only (module notes, Linear cages).
/// Refused, naming the star point: a star square that is no unsplit square, a breach of (Z), and
/// FP's own refusals (the weights).
pub(super) fn build(
    degree: [usize; 2],
    charts: &[TMesh],
    points: &[Vec<usize>],
    errors: &[[Vec<f64>; 2]],
    fans: &[Fan],
    ext: &[Extended],
    ctrl: &[HPoint],
) -> SplineResult<StarData> {
    let mut out = StarData::default();
    if fans.is_empty() {
        return Ok(out);
    }
    let cubic = degree == [3, 3];
    out.cubic = cubic;
    for fan in fans {
        let mut info: Option<StarInfo> = None;
        for &(c, corner) in &fan.sectors {
            let mesh = charts.get(c).ok_or_else(lost)?;
            let ids = points.get(c).ok_or_else(lost)?;
            let (i, j) = corner_at(&mesh.grid, corner);
            let p = mesh
                .vertex_at(i, j)
                .and_then(|v| ids.get(v).copied())
                .ok_or_else(lost)?;
            let g = &mesh.grid;
            let line = |w: usize, x: usize| -> (f64, f64) {
                let v = if w == 0 { g.s.get(x) } else { g.t.get(x) };
                let e = errors
                    .get(c)
                    .and_then(|e| e.get(w))
                    .and_then(|l| l.get(x))
                    .copied()
                    .unwrap_or(0.0);
                (v.copied().unwrap_or(f64::NAN), e)
            };
            let face = if cubic {
                corner_face(mesh, corner).ok_or_else(|| z_breach(p, ctrl, c, false))?
            } else {
                // A linear cage's spacing is its first square's side, split or not.
                let f = corner_cell(mesh, corner).ok_or_else(lost)?;
                if info.is_none() {
                    info = Some(StarInfo {
                        point: p,
                        sectors: fan.sectors.clone(),
                        squares: Vec::new(),
                        step: [line(0, f.i0), line(0, f.i1)],
                        tangent: true,
                    });
                }
                continue;
            };
            let along = [line(0, face.i0), line(0, face.i1)];
            let across = [line(1, face.j0), line(1, face.j1)];
            let star = info.get_or_insert_with(|| StarInfo {
                point: p,
                sectors: fan.sectors.clone(),
                squares: Vec::new(),
                step: along,
                tangent: true,
            });
            if !(same_step(along, star.step) && same_step(across, star.step)) {
                return Err(z_breach(p, ctrl, c, false));
            }
            let corners = face_points(mesh, ids, face).ok_or_else(lost)?;
            let k = if let Some(k) = out
                .squares
                .iter()
                .position(|q| q.chart == c && q.index == face)
            {
                k
            } else {
                out.squares.push(StarSq {
                    chart: c,
                    rect: [[along[0].0, along[1].0], [across[0].0, across[1].0]],
                    index: face,
                    corners,
                });
                out.squares.len() - 1
            };
            star.squares.push(k);
        }
        out.stars.push(info.ok_or_else(lost)?);
    }
    // Each star point's places on each chart's extended chart, once (module notes, Rings and
    // clusters): every later query reads these.
    out.places = ext
        .iter()
        .map(|e| {
            out.stars
                .iter()
                .map(|star| places_on(e, star.point))
                .collect()
        })
        .collect();
    if cubic {
        check_z(&out, ext, ctrl)?;
        let net = star_net(&out, ext, ctrl)?;
        let surface = star::build(&net)?;
        out.faces = surface.faces.iter().map(star::StarFace::tensor).collect();
        for s in &mut out.stars {
            s.tangent = surface
                .vertices
                .iter()
                .find(|v| v.centre == s.point)
                .is_none_or(|v| v.star.is_none_or(|f| f.normal.is_some()));
        }
        out.surface = Some(surface);
    }
    Ok(out)
}

/// Every place the point `p` has on an extended chart: its parameters there and their bounds.
fn places_on(e: &Extended, p: usize) -> Vec<[(f64, f64); 2]> {
    let m = &e.spline.mesh;
    let g = &m.grid;
    let [es, et] = &e.errors;
    let line = |v: &[f64], bound: &[f64], x: usize| -> Option<(f64, f64)> {
        Some((*v.get(x)?, bound.get(x).copied().unwrap_or(0.0)))
    };
    m.vertices()
        .iter()
        .zip(&e.global)
        .filter(|(_, q)| **q == p)
        .filter_map(|(&(x, y), _)| Some([line(&g.s, es, x)?, line(&g.t, et, y)?]))
        .collect()
}

/// The face of `mesh` at its corner `corner`, split or not.
fn corner_cell(mesh: &TMesh, corner: usize) -> Option<IndexRect> {
    let g = &mesh.grid;
    let (i, j) = corner_at(g, corner);
    let ci = if matches!(corner & 3, 1 | 2) {
        i.checked_sub(1)?
    } else {
        i
    };
    let cj = if corner & 3 >= 2 {
        j.checked_sub(1)?
    } else {
        j
    };
    (ci + 1 < g.ns() && cj + 1 < g.nt()).then(|| g.face_of_cell(ci, cj))
}

/// Rule (Z) on every star square's chart's extended chart (module notes).
fn check_z(data: &StarData, ext: &[Extended], ctrl: &[HPoint]) -> SplineResult<()> {
    for star in &data.stars {
        for (&(c, _), &k) in star.sectors.iter().zip(&star.squares) {
            let (Some(e), Some(q)) = (ext.get(c), data.squares.get(k)) else {
                return Err(lost());
            };
            let spline = &e.spline;
            let g = &spline.mesh.grid;
            let [fs0, fs1, ft0, ft1] = g.frames;
            let frame = |w: usize, x: usize| {
                if w == 0 {
                    x < fs0 || x + fs1 >= g.ns()
                } else {
                    x < ft0 || x + ft1 >= g.nt()
                }
            };
            let [es, et] = &e.errors;
            for b in &spline.blends {
                if !overlaps(b.support(), q.rect) {
                    continue;
                }
                for (w, (idx, (vals, (errs, interval)))) in [
                    (0, (&b.s, (&b.sv, (es, q.rect[0])))),
                    (1, (&b.t, (&b.tv, (et, q.rect[1])))),
                ] {
                    let err = |i: usize| {
                        idx.get(i)
                            .and_then(|&x| errs.get(x))
                            .copied()
                            .unwrap_or(f64::INFINITY)
                    };
                    match fit(vals, &err, interval, star.step) {
                        Fit::Even => {}
                        Fit::Split => return Err(z_breach(star.point, ctrl, c, false)),
                        Fit::Uneven(lo, hi) => {
                            let side = idx
                                .get(lo..=hi)
                                .is_some_and(|l| l.iter().any(|&x| frame(w, x)));
                            return Err(z_breach(star.point, ctrl, c, side));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// The next cage point from the copy's grid point `(x, y)` along the line through it: right, up,
/// left or down for `dir` 0 to 3.
fn next_point(m: &TMesh, (x, y): (usize, usize), dir: u8) -> Option<(usize, usize)> {
    let g = &m.grid;
    let (mut a, mut b) = (x, y);
    for _ in 0..g.ns() + g.nt() {
        let (na, nb, edge) = match dir {
            0 => (a + 1, b, g.h(a, b)),
            1 => (a, b + 1, g.v(a, b)),
            2 => {
                let na = a.checked_sub(1)?;
                (na, b, g.h(na, b))
            }
            _ => {
                let nb = b.checked_sub(1)?;
                (a, nb, g.v(a, nb))
            }
        };
        if !edge {
            return None;
        }
        (a, b) = (na, nb);
        if m.vertex_at(a, b).is_some() {
            return Some((a, b));
        }
    }
    None
}

/// A valence-4 cage point's ring on an extended chart (module notes): its spokes right, up, left
/// and down, and the face points between them.
fn copy_ring(e: &Extended, at: (usize, usize)) -> Option<(Vec<usize>, Vec<usize>)> {
    let m = &e.spline.mesh;
    let [r, u, l, d] = [0u8, 1, 2, 3].map(|k| next_point(m, at, k));
    let (r, u, l, d) = (r?, u?, l?, d?);
    let id = |(a, b): (usize, usize)| {
        m.vertex_at(a, b)
            .and_then(|v| e.global.get(v).copied())
            .filter(|&g| g != STAND_IN)
    };
    let spokes = vec![id(r)?, id(u)?, id(l)?, id(d)?];
    let faces = vec![
        id((r.0, u.1))?,
        id((l.0, u.1))?,
        id((l.0, d.1))?,
        id((r.0, d.1))?,
    ];
    Some((spokes, faces))
}

/// The cage round the star squares as FP reads it (module notes, The rings FP reads).
fn star_net(data: &StarData, ext: &[Extended], ctrl: &[HPoint]) -> SplineResult<StarNet> {
    let mut net = StarNet {
        points: ctrl.to_vec(),
        vertices: Vec::new(),
        squares: Vec::new(),
    };
    let mut vertex_of: BTreeMap<usize, usize> = BTreeMap::new();
    for star in &data.stars {
        let mut spokes = Vec::new();
        let mut faces = Vec::new();
        for (&(_, corner), &k) in star.sectors.iter().zip(&star.squares) {
            let q = data.squares.get(k).ok_or_else(lost)?;
            spokes.push(*q.corners.get((corner + 1) & 3).ok_or_else(lost)?);
            faces.push(*q.corners.get((corner + 2) & 3).ok_or_else(lost)?);
        }
        vertex_of.insert(star.point, net.vertices.len());
        net.vertices.push(StarVertex {
            centre: star.point,
            spokes,
            faces,
        });
    }
    for q in &data.squares {
        let e = ext.get(q.chart).ok_or_else(lost)?;
        for (c, &g) in q.corners.iter().enumerate() {
            if vertex_of.contains_key(&g) {
                continue;
            }
            let (i, j) = index_corner(q.index, c);
            let at = (
                *e.cols.get(i).ok_or_else(lost)?,
                *e.rows.get(j).ok_or_else(lost)?,
            );
            let (spokes, faces) = copy_ring(e, at).ok_or_else(|| {
                SplineError::Invalid(format!(
                    "the cage point {g} at a star square's corner has no whole ring of squares round it"
                ))
            })?;
            vertex_of.insert(g, net.vertices.len());
            net.vertices.push(StarVertex {
                centre: g,
                spokes,
                faces,
            });
        }
    }
    for q in &data.squares {
        let mut corners = [Corner::default(); 4];
        for (c, slot) in corners.iter_mut().enumerate() {
            let at = |k: usize| q.corners.get((c + k) & 3).copied();
            let g = at(0).ok_or_else(lost)?;
            let vertex = *vertex_of.get(&g).ok_or_else(lost)?;
            let ring = net.vertices.get(vertex).ok_or_else(lost)?;
            let n = ring.spokes.len();
            let sector = (0..n)
                .find(|&l| {
                    let next = if l + 1 == n { 0 } else { l + 1 };
                    ring.spokes.get(l).copied() == at(1)
                        && ring.spokes.get(next).copied() == at(3)
                        && ring.faces.get(l).copied() == at(2)
                })
                .ok_or_else(|| {
                    SplineError::Invalid(format!(
                        "the ring round the cage point {g} does not hold a star square at it"
                    ))
                })?;
            *slot = Corner { vertex, sector };
        }
        net.squares.push(StarSquare { corners });
    }
    Ok(net)
}

/// A tensor's homogeneous sums `[A, ∂A/∂u, ∂A/∂v]` at `(u, v)`, read on the given sides of the
/// knots (as a T-spline's are): each control point's function from its own knots.
fn tensor_sums(t: &Tensor, u: f64, v: f64, sides: [Limit; 2], n: usize) -> [HPoint; 3] {
    let [pu, pv] = t.degree;
    let [ku, kv] = &t.knots;
    let nu = ku.len().saturating_sub(pu + 1);
    let mut acc = [HPoint::ZERO; 3];
    for (k, c) in t.ctrl.iter().enumerate() {
        let (Some(i), Some(j)) = (k.checked_rem(nu), k.checked_div(nu)) else {
            continue;
        };
        let (Some(a), Some(b)) = (ku.get(i..i + pu + 2), kv.get(j..j + pv + 2)) else {
            continue;
        };
        let bu = local_basis(a, u, sides[0], n);
        let bv = local_basis(b, v, sides[1], n);
        let (n0, n1) = (
            bu.first().copied().unwrap_or(0.0),
            bu.get(1).copied().unwrap_or(0.0),
        );
        let (m0, m1) = (
            bv.first().copied().unwrap_or(0.0),
            bv.get(1).copied().unwrap_or(0.0),
        );
        for (x, w) in acc.iter_mut().zip([n0 * m0, n1 * m0, n0 * m1]) {
            if w != 0.0 {
                *x += *c * w;
            }
        }
    }
    acc
}

impl StarData {
    /// The homogeneous sums at `(s, t)` of chart `chart` (its domain `domain`) where that point is
    /// in a star square: the square's face at `u = 9 (s − s₀)/d_s`, `v = 9 (t − t₀)/d_t`, its
    /// derivatives taken back to `(s, t)`. A square holds its low sides and, where they are the
    /// domain's, its high ones: the sides of the knots the T-spline reads there.
    pub(super) fn sums(
        &self,
        chart: usize,
        domain: [[f64; 2]; 2],
        s: f64,
        t: f64,
        n: usize,
    ) -> Option<[HPoint; 3]> {
        let inside =
            |x: f64, lo: f64, hi: f64, top: f64| lo <= x && (x < hi || (x == hi && hi == top));
        for (q, f) in self.squares.iter().zip(&self.faces) {
            let [[s0, s1], [t0, t1]] = q.rect;
            if q.chart != chart
                || !inside(s, s0, s1, domain[0][1])
                || !inside(t, t0, t1, domain[1][1])
            {
                continue;
            }
            let (ws, wt) = (s1 - s0, t1 - t0);
            // the fraction first: 1 at a high side, where 9 w / w can round past the last knot
            let (u, v) = (9.0 * ((s - s0) / ws), 9.0 * ((t - t0) / wt));
            // read off the face's own place: just before a high side can round to 9 too
            let side = |x: f64| if x >= 9.0 { Limit::Left } else { Limit::Right };
            let [a, au, av] = tensor_sums(f, u, v, [side(u), side(v)], n);
            return Some([a, au * (9.0 / ws), av * (9.0 / wt)]);
        }
        None
    }

    /// Each place star `k`'s point has on chart `c`'s extended chart: its parameters there (the
    /// chart's own) and their rounding bounds.
    pub(super) fn places(&self, c: usize, k: usize) -> &[[(f64, f64); 2]] {
        self.places
            .get(c)
            .and_then(|p| p.get(k))
            .map_or(&[][..], Vec::as_slice)
    }

    /// The star points (indices into `stars`) within `rings` rings of whose places on chart `c`'s
    /// extended chart the square `rect` of chart `c` lies (module notes, Rings and clusters).
    pub(super) fn ring_stars(&self, c: usize, rect: [[f64; 2]; 2], rings: f64) -> Vec<usize> {
        if !self.cubic {
            return Vec::new();
        }
        let (ms, mt) = (
            (rect[0][0] + rect[0][1]) / 2.0,
            (rect[1][0] + rect[1][1]) / 2.0,
        );
        (0..self.stars.len())
            .filter(|&k| {
                let reach = rings * self.stars.get(k).map_or(0.0, StarInfo::d);
                self.places(c, k)
                    .iter()
                    .any(|&[(s, _), (t, _)]| (ms - s).abs() < reach && (mt - t).abs() < reach)
            })
            .collect()
    }
}

impl Atlas {
    /// Every cage square: its chart and its rectangle in the chart's parameters.
    fn squares(&self) -> Vec<(usize, [[f64; 2]; 2])> {
        let mut out = Vec::new();
        for (c, mesh) in self.charts.iter().enumerate() {
            let (ks, kt) = (mesh.s_knots(), mesh.t_knots());
            let [ds, dt] = grid_domain(&mesh.grid);
            for f in mesh.faces() {
                let (Some(&s0), Some(&s1), Some(&t0), Some(&t1)) =
                    (ks.get(f.i0), ks.get(f.i1), kt.get(f.j0), kt.get(f.j1))
                else {
                    continue;
                };
                let (s, t) = ((s0 + s1) / 2.0, (t0 + t1) / 2.0);
                if s0 < s1 && t0 < t1 && ds[0] < s && s < ds[1] && dt[0] < t && t < dt[1] {
                    out.push((c, [[s0, s1], [t0, t1]]));
                }
            }
        }
        out
    }

    /// The cluster of the star points `seed` (indices into the star list, ascending): every star
    /// point whose rings share a square with theirs, transitively.
    pub(super) fn cluster(&self, seed: &[usize]) -> Vec<usize> {
        let groups: Vec<Vec<usize>> = self
            .squares()
            .into_iter()
            .map(|(c, r)| self.star.ring_stars(c, r, 3.0))
            .filter(|g| g.len() > 1)
            .collect();
        let mut out: Vec<usize> = seed.to_vec();
        for _ in 0..=self.star.stars.len() {
            let mut grew = false;
            for g in &groups {
                if g.iter().any(|k| out.contains(k)) {
                    for &k in g {
                        if !out.contains(&k) {
                            out.push(k);
                            grew = true;
                        }
                    }
                }
            }
            if !grew {
                break;
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The squares of chart `c` in some star point's rings.
    pub(super) fn ring_squares(&self, c: usize) -> Vec<[[f64; 2]; 2]> {
        self.squares()
            .into_iter()
            .filter(|&(k, r)| k == c && !self.star.ring_stars(k, r, 3.0).is_empty())
            .map(|(_, r)| r)
            .collect()
    }

    /// The squares a ring split of the star points `stars` splits (module notes): every square
    /// within two rings of one of them, by its chart and middle.
    pub(super) fn ring_split_squares(&self, stars: &[usize]) -> Vec<(usize, [f64; 2])> {
        self.squares()
            .into_iter()
            .filter(|&(c, r)| {
                self.star
                    .ring_stars(c, r, 2.0)
                    .iter()
                    .any(|k| stars.contains(k))
            })
            .map(|(c, r)| (c, [(r[0][0] + r[0][1]) / 2.0, (r[1][0] + r[1][1]) / 2.0]))
            .collect()
    }

    /// Ring splits (module notes): the closure would carry a line of chart `chart` across
    /// squares in a cluster, a row at `t = w` over `s ∈ range` (or a column, `row` false). `None`
    /// when it enters no star point's rings; else the cluster and the number of ring splits that
    /// clear the line, counted before anything changes. Refused when those splits would take the
    /// cage past [`MAX_POINTS`], or past [`MAX_RING_SPLITS`], naming the star point.
    pub(super) fn ring_splits_for(
        &self,
        ctrl: &[HPoint],
        chart: usize,
        row: bool,
        (w, ew): (f64, f64),
        range: [f64; 2],
    ) -> SplineResult<Option<(Vec<usize>, usize)>> {
        let entered = self
            .squares()
            .into_iter()
            .filter(|&(c, r)| {
                let [[s0, s1], [t0, t1]] = r;
                c == chart
                    && if row {
                        t0 < w && w < t1 && s0 < range[1] && range[0] < s1
                    } else {
                        s0 < w && w < s1 && t0 < range[1] && range[0] < t1
                    }
            })
            .find_map(|(c, r)| {
                let near = self.star.ring_stars(c, r, 3.0);
                near.first().map(|&k| (k, r))
            });
        let Some((k, r)) = entered else {
            return Ok(None);
        };
        let star = self.star.stars.get(k).ok_or_else(lost)?;
        let d = star.d();
        let (ms, mt) = ((r[0][0] + r[0][1]) / 2.0, (r[1][0] + r[1][1]) / 2.0);
        let place = self
            .star
            .places(chart, k)
            .iter()
            .copied()
            .find(|&[(s, _), (t, _)]| (ms - s).abs() < 3.0 * d && (mt - t).abs() < 3.0 * d)
            .ok_or_else(lost)?;
        let [(ps, es), (pt, et)] = place;
        let (at, ea) = if row { (pt, et) } else { (ps, es) };
        // `x` is within `e_w + e_p + γ₁ x` of its exact value; `r · d/2^k` within `|r| 2^−k` of `d`'s
        // bound (halving is exact), and `3 d/2^k` within three of them. Each test takes its own
        // floor: a line off the star point's own line (`r = 0`) is told from it by `x`'s rounding
        // alone, however small `x` is next to `d`.
        let x = (w - at).abs();
        let base = ew + ea + gamma(1) * x;
        let mut step = d;
        let mut scale = 1.0;
        let mut needed = None;
        for n in 1..=MAX_RING_SPLITS {
            step *= 0.5;
            scale *= 0.5;
            if !(step > 0.0) {
                break;
            }
            let r = (x / step).round();
            let floor = |m: f64| (base + m * star.d_err() * scale) * (1.0 + gamma(4));
            if x + floor(3.0) >= 3.0 * step || (x - r * step).abs() <= floor(r.abs()) {
                needed = Some(n);
                break;
            }
        }
        let Some(needed) = needed else {
            return Err(SplineError::TooLarge(format!(
                "the line at {w} in chart {chart} comes too near {} for ring splits to clear it",
                named(star.point, ctrl)
            )));
        };
        let cluster = self.cluster(&[k]);
        let per: usize = cluster
            .iter()
            .filter_map(|&j| self.star.stars.get(j))
            .map(|s| RING_SPLIT_POINTS * s.sectors.len())
            .sum();
        let total = per
            .checked_mul(needed)
            .and_then(|x| x.checked_add(ctrl.len()));
        if total.is_none_or(|x| x > MAX_POINTS) {
            return Err(SplineError::TooLarge(format!(
                "the squares round {} would need {} points to clear the line at {w} in chart {chart} by {needed} ring splits; the most is {MAX_POINTS}",
                named(star.point, ctrl),
                per.saturating_mul(needed).saturating_add(ctrl.len())
            )));
        }
        Ok(Some((cluster, needed)))
    }
}

/// A chart's core rectangles (module notes, Faces): its domain less its star squares `stars`.
pub(super) fn core_pieces(domain: [[f64; 2]; 2], stars: &[[[f64; 2]; 2]]) -> Vec<[[f64; 2]; 2]> {
    let [[s0, s1], [t0, t1]] = domain;
    let mut cuts = vec![s0, s1];
    for r in stars {
        cuts.extend(r[0]);
    }
    cuts.retain(|x| (s0..=s1).contains(x));
    cuts.sort_by(f64::total_cmp);
    cuts.dedup();
    let mut out: Vec<[[f64; 2]; 2]> = Vec::new();
    for w in cuts.windows(2) {
        let &[a, b] = w else { continue };
        if !(a < b) {
            continue;
        }
        let (mut lo, mut hi) = (t0, t1);
        for r in stars {
            let [[x0, x1], [y0, y1]] = *r;
            if !(x0 <= a && x1 >= b) {
                continue;
            }
            if (y0..y1).contains(&lo) {
                lo = y1;
            }
            if y1 >= hi && y0 < hi {
                hi = y0;
            }
        }
        if !(lo < hi) {
            continue;
        }
        let grown = match out.last_mut() {
            Some(last) if last[1] == [lo, hi] && last[0][1] == a => {
                last[0][1] = b;
                true
            }
            _ => false,
        };
        if !grown {
            out.push([[a, b], [lo, hi]]);
        }
    }
    out
}

/// The sheet-wide key of the cage point of chart `c` at `(s, t)`, if one is there.
fn point_key(atlas: &Atlas, c: usize, s: f64, t: f64) -> Option<u32> {
    let mesh = atlas.charts.get(c)?;
    let ids = atlas.points.get(c)?;
    let g = &mesh.grid;
    for (i, &a) in g.s.iter().enumerate() {
        if bits(a) != bits(s) {
            continue;
        }
        for (j, &b) in g.t.iter().enumerate() {
            if bits(b) != bits(t) {
                continue;
            }
            if let Some(v) = mesh.vertex_at(i, j) {
                return u32::try_from(*ids.get(v)?).ok();
            }
        }
    }
    None
}

/// The values along a side's lines: `t` for [`Side::S0`] and [`Side::S1`].
fn along(g: &Grid, side: Side) -> &[f64] {
    match side.along() {
        Dir::S => &g.s,
        Dir::T => &g.t,
    }
}

/// The chart and side joined to chart `c`'s side `side`.
fn partner_of(atlas: &Atlas, c: usize, side: Side) -> Option<(usize, Side)> {
    atlas.joins.iter().find_map(|j| {
        if j.a == (c, side) {
            Some(j.b)
        } else if j.b == (c, side) {
            Some(j.a)
        } else {
            None
        }
    })
}

/// The rounding bound of chart `c`'s line along `dir` at the value `v` (the `atlas` module notes):
/// 0 where saved or not a line.
fn line_err(atlas: &Atlas, c: usize, dir: Dir, v: f64) -> f64 {
    let Some(m) = atlas.charts.get(c) else {
        return 0.0;
    };
    let (values, w) = match dir {
        Dir::S => (&m.grid.s, 0),
        Dir::T => (&m.grid.t, 1),
    };
    values
        .iter()
        .position(|&x| bits(x) == bits(v))
        .and_then(|i| atlas.errors.get(c)?.get(w)?.get(i).copied())
        .unwrap_or(0.0)
}

/// A point of a joined side seen in the chart across: that chart, its side, the point's
/// parameters there, and the bound of its value along the side from the exact one.
struct Across {
    chart: usize,
    side: Side,
    at: (f64, f64),
    bound: f64,
}

/// The point at `w` along chart `c`'s side `side`, in the chart across its join, by the join's
/// map (the `atlas` module notes): `o ± (w − a₀)`, within `(e_o + e_w + e_a₀ + γ₂ (|o| + |w| +
/// |a₀|))(1 + γ₄)` of the exact value.
fn across_join(atlas: &Atlas, c: usize, side: Side, w: f64) -> Option<Across> {
    let (c2, side2) = partner_of(atlas, c, side)?;
    let (g1, g2) = (&atlas.charts.get(c)?.grid, &atlas.charts.get(c2)?.grid);
    let (a1, a2) = (along(g1, side), along(g2, side2));
    let same = same_way(side, side2, turn(side, side2));
    let reference = if same { a1.first() } else { a1.last() }.copied()?;
    let origin = a2.first().copied()?;
    let v = if same {
        origin + (w - reference)
    } else {
        origin - (w - reference)
    };
    let (d1, d2) = (side.along(), side2.along());
    let bound = (line_err(atlas, c2, d2, origin)
        + line_err(atlas, c, d1, w)
        + line_err(atlas, c, d1, reference)
        + gamma(2) * (origin.abs() + w.abs() + reference.abs()))
        * (1.0 + gamma(4));
    let fixed = match side2 {
        Side::S0 => g2.s.first(),
        Side::S1 => g2.s.last(),
        Side::T0 => g2.t.first(),
        Side::T1 => g2.t.last(),
    }
    .copied()?;
    Some(Across {
        chart: c2,
        side: side2,
        at: match d2 {
            Dir::S => (v, fixed),
            Dir::T => (fixed, v),
        },
        bound,
    })
}

/// The parameters in chart `c` of its cage point on `side` whose sheet-wide point is `g`.
fn point_on_side(atlas: &Atlas, c: usize, side: Side, g: usize) -> Option<(f64, f64)> {
    let mesh = atlas.charts.get(c)?;
    let ids = atlas.points.get(c)?;
    let grid = &mesh.grid;
    let (last_i, last_j) = (grid.ns().saturating_sub(1), grid.nt().saturating_sub(1));
    mesh.vertices()
        .iter()
        .zip(ids)
        .find(|&(&(i, j), &id)| {
            id == g
                && match side {
                    Side::S0 => i == 0,
                    Side::S1 => i == last_i,
                    Side::T0 => j == 0,
                    Side::T1 => j == last_j,
                }
        })
        .and_then(|(&(i, j), _)| Some((*grid.s.get(i)?, *grid.t.get(j)?)))
}

/// The sides of a chart's grid that `(s, t)` lies on, each with the point's value along it.
fn sides_at(g: &Grid, s: f64, t: f64) -> Vec<(Side, f64)> {
    let mut out = Vec::new();
    let is = |v: Option<&f64>, x: f64| v.is_some_and(|&v| bits(v) == bits(x));
    if is(g.s.first(), s) {
        out.push((Side::S0, t));
    }
    if is(g.s.last(), s) {
        out.push((Side::S1, t));
    }
    if is(g.t.first(), t) {
        out.push((Side::T0, s));
    }
    if is(g.t.last(), t) {
        out.push((Side::T1, s));
    }
    out
}

/// The four corners of a rectangle.
fn corners_of(r: [[f64; 2]; 2]) -> [(f64, f64); 4] {
    let [[s0, s1], [t0, t1]] = r;
    [(s0, t0), (s1, t0), (s1, t1), (s0, t1)]
}

fn too_many() -> SplineError {
    SplineError::TooLarge("a sheet with more than 2^32 points".into())
}

/// The points that break faces' sides, per chart, and the keys of those that are no cage points.
type Breaks = (Vec<Vec<(f64, f64)>>, BTreeMap<(usize, u64, u64), u32>);

/// The faces of an atlas's sheet with star points (module notes, Faces): each chart's core
/// rectangles, then every star square's face in the order of the star squares; `count` the sheet's
/// number of points, from which the keys of corners that are no cage points go on.
pub(super) fn sheet_faces(atlas: &Atlas, count: usize) -> SplineResult<Vec<SheetFace>> {
    let star = &atlas.star;
    let mut cores: Vec<Vec<[[f64; 2]; 2]>> = Vec::new();
    for (c, mesh) in atlas.charts.iter().enumerate() {
        let own: Vec<[[f64; 2]; 2]> = star
            .squares
            .iter()
            .filter(|q| q.chart == c)
            .map(|q| q.rect)
            .collect();
        cores.push(core_pieces(grid_domain(&mesh.grid), &own));
    }
    let (breaks, extra) = breaks_of(atlas, &cores, count)?;
    let none = Vec::new();
    let mut out = Vec::new();
    for (c, pieces) in cores.iter().enumerate() {
        if pieces.is_empty() {
            continue;
        }
        let (_, e) = atlas.chart(c)?;
        // Stand-ins never shape a core rectangle (the `atlas` module notes): checked on their
        // supports, so a copy that broke the argument would be refused, not cut.
        let spline = &e.spline;
        if spline
            .blends
            .iter()
            .zip(&e.global)
            .filter(|(_, g)| **g == STAND_IN)
            .any(|(b, _)| pieces.iter().any(|&r| overlaps(b.support(), r)))
        {
            return invalid(format!(
                "chart {c}: a stand-in at a star point would shape a face of the sheet"
            ));
        }
        let one = spline.as_one_tensor();
        if !one.mesh.is_regular() {
            return Err(SplineError::Unsupported(format!(
                "chart {c} cannot be carried across to one tensor face, and the Bézier elements of a sheet of several charts are not yet built"
            )));
        }
        let tensor = one.tensor_form()?.clamped()?;
        for &rect in pieces {
            let piece = restrict(&tensor, rect)?;
            let surface = NurbsSurface::from_homogeneous(piece.degree, piece.knots, piece.ctrl)
                .map_err(from_surface)?;
            let on = breaks.get(c).unwrap_or(&none);
            out.push(keyed_face(atlas, c, rect, surface, on, &extra, false)?);
        }
    }
    for (q, t) in star.squares.iter().zip(&star.faces) {
        let surface = NurbsSurface::from_homogeneous(t.degree, t.knots.clone(), t.ctrl.clone())
            .map_err(from_surface)?;
        let on = breaks.get(q.chart).unwrap_or(&none);
        out.push(keyed_face(
            atlas, q.chart, q.rect, surface, on, &extra, true,
        )?);
    }
    let rounding = vec![None; out.len()];
    edge_floors(&mut out, &rounding);
    Ok(out)
}

/// Faces of chart rectangles (`(chart, face)`, each face's `sheet` its rectangle in its chart's own
/// parameters) keyed as the sheet's own faces are (module notes, Faces), the star faces added after
/// them: an attached sheet's strips, corner faces and core rectangles (the `attach` module's `run`
/// notes). A face side on no cage line (a strip's cut at a chain vertex) lies on a line of its own,
/// `(chart, direction, value)`, keyed after the sheet's line classes. Each
/// face keeps its own cut and rounding; Bézier elements are not built on an atlas.
pub(super) fn keyed_chart_faces(
    atlas: &Atlas,
    count: usize,
    faces: Vec<(usize, Unkeyed)>,
) -> SplineResult<Vec<SheetFace>> {
    let mut rects: Vec<Vec<[[f64; 2]; 2]>> = vec![Vec::new(); atlas.charts.len()];
    for (c, f) in &faces {
        if f.cut == SideCut::Bezier {
            return Err(SplineError::Unsupported(
                "the Bézier elements of a sheet of several charts are not yet built".into(),
            ));
        }
        rects.get_mut(*c).ok_or_else(lost)?.push(f.sheet);
    }
    let (breaks, extra) = breaks_of(atlas, &rects, count)?;
    let none = Vec::new();
    let mut next = atlas
        .lines
        .iter()
        .flat_map(|l| l.iter().flatten())
        .copied()
        .max()
        .map_or(0, |m| m.saturating_add(1));
    let mut own_lines: BTreeMap<(usize, bool, u64), u32> = BTreeMap::new();
    let mut out = Vec::with_capacity(faces.len());
    let mut rounding = Vec::with_capacity(faces.len());
    for (c, f) in faces {
        let on = breaks.get(c).unwrap_or(&none);
        let mut face = keyed_face(atlas, c, f.sheet, f.surface, on, &extra, false)?;
        face.cut = f.cut;
        let [[s0, s1], [t0, t1]] = f.sheet;
        for (side, line) in face.lines.iter_mut().enumerate() {
            if *line != u32::MAX {
                continue;
            }
            let (along_s, fixed) = match side {
                0 => (true, t0),
                1 => (false, s1),
                2 => (true, t1),
                _ => (false, s0),
            };
            let key = *own_lines.entry((c, along_s, bits(fixed))).or_insert(next);
            if key == next {
                next = next.checked_add(1).ok_or_else(too_many)?;
            }
            *line = key;
        }
        out.push(face);
        rounding.push(f.rounding);
    }
    for (q, t) in atlas.star.squares.iter().zip(&atlas.star.faces) {
        let surface = NurbsSurface::from_homogeneous(t.degree, t.knots.clone(), t.ctrl.clone())
            .map_err(from_surface)?;
        let on = breaks.get(q.chart).unwrap_or(&none);
        out.push(keyed_face(
            atlas, q.chart, q.rect, surface, on, &extra, true,
        )?);
        rounding.push(None);
    }
    edge_floors(&mut out, &rounding);
    Ok(out)
}

/// Every face corner per chart, with every face corner of the charts across its joins, and the
/// keys of the corners that are no cage points (module notes, Faces).
fn breaks_of(atlas: &Atlas, cores: &[Vec<[[f64; 2]; 2]>], count: usize) -> SplineResult<Breaks> {
    let n = atlas.charts.len();
    let mut breaks: Vec<Vec<(f64, f64)>> = vec![Vec::new(); n];
    let push = |list: &mut Vec<Vec<(f64, f64)>>, c: usize, p: (f64, f64)| {
        if let Some(l) = list.get_mut(c) {
            if !l
                .iter()
                .any(|q| bits(q.0) == bits(p.0) && bits(q.1) == bits(p.1))
            {
                l.push(p);
            }
        }
    };
    // Each chart's own face corners, and those that are no cage points.
    let mut extras: Vec<(usize, f64, f64)> = Vec::new();
    for c in 0..n {
        let rects = cores.get(c).into_iter().flatten().copied().chain(
            atlas
                .star
                .squares
                .iter()
                .filter(|q| q.chart == c)
                .map(|q| q.rect),
        );
        for r in rects {
            for (s, t) in corners_of(r) {
                push(&mut breaks, c, (s, t));
                if point_key(atlas, c, s, t).is_none()
                    && !extras
                        .iter()
                        .any(|&(c2, s2, t2)| c2 == c && bits(s2) == bits(s) && bits(t2) == bits(t))
                {
                    extras.push((c, s, t));
                }
            }
        }
    }
    let own = breaks.clone();
    // A corner that is a cage point breaks the chart across at that same point, found by its class.
    for (c, list) in own.iter().enumerate() {
        let Some(mesh) = atlas.charts.get(c) else {
            continue;
        };
        for &(s, t) in list {
            let Some(g) = point_key(atlas, c, s, t).and_then(|k| usize::try_from(k).ok()) else {
                continue;
            };
            for (side, _) in sides_at(&mesh.grid, s, t) {
                let across = partner_of(atlas, c, side)
                    .and_then(|(c2, side2)| Some((c2, point_on_side(atlas, c2, side2, g)?)));
                if let Some((c2, p)) = across {
                    push(&mut breaks, c2, p);
                }
            }
        }
    }
    // Any other corner is one point with a corner of the chart across within their rounding, or
    // breaks it where the join's map carries it.
    let mut root: Vec<usize> = (0..extras.len()).collect();
    let find = |root: &[usize], mut k: usize| {
        for _ in 0..root.len() {
            match root.get(k) {
                Some(&up) if up != k => k = up,
                _ => break,
            }
        }
        k
    };
    let mut ghosts: BTreeMap<(usize, u64, u64), usize> = BTreeMap::new();
    let mut placed: Vec<(usize, (f64, f64), usize)> = Vec::new();
    for (k, &(c, s, t)) in extras.iter().enumerate() {
        let Some(mesh) = atlas.charts.get(c) else {
            continue;
        };
        for (side, w) in sides_at(&mesh.grid, s, t) {
            let Some(x) = across_join(atlas, c, side, w) else {
                continue;
            };
            let along = |p: (f64, f64)| match x.side.along() {
                Dir::S => p.0,
                Dir::T => p.1,
            };
            let fixed = |p: (f64, f64)| match x.side.along() {
                Dir::S => p.1,
                Dir::T => p.0,
            };
            let v = along(x.at);
            let near = extras.iter().position(|&(c3, s3, t3)| {
                let v3 = along((s3, t3));
                let e3 = line_err(atlas, c3, x.side.along(), v3);
                c3 == x.chart
                    && bits(fixed((s3, t3))) == bits(fixed(x.at))
                    && (v - v3).abs()
                        <= (x.bound + e3 + gamma(1) * (v.abs() + v3.abs())) * (1.0 + gamma(4))
            });
            let other =
                near.or_else(|| ghosts.get(&(x.chart, bits(x.at.0), bits(x.at.1))).copied());
            if let Some(k2) = other {
                let (a, b) = (find(&root, k), find(&root, k2));
                if let Some(slot) = root.get_mut(a.max(b)) {
                    *slot = a.min(b);
                }
            } else {
                ghosts.insert((x.chart, bits(x.at.0), bits(x.at.1)), k);
                placed.push((x.chart, x.at, k));
            }
        }
    }
    let mut keys: BTreeMap<usize, u32> = BTreeMap::new();
    let mut next = u32::try_from(count).map_err(|_| too_many())?;
    let mut extra: BTreeMap<(usize, u64, u64), u32> = BTreeMap::new();
    let points = extras
        .iter()
        .enumerate()
        .map(|(k, &(c, s, t))| (c, (s, t), k))
        .chain(placed);
    for (c, (s, t), k) in points {
        let r = find(&root, k);
        let key = if let Some(&key) = keys.get(&r) {
            key
        } else {
            let key = next;
            next = next.checked_add(1).ok_or_else(too_many)?;
            keys.insert(r, key);
            key
        };
        extra.entry((c, bits(s), bits(t))).or_insert(key);
        push(&mut breaks, c, (s, t));
    }
    Ok((breaks, extra))
}

/// One face of chart `c` over `rect`, its sides broken at the points `breaks` on them (module
/// notes, Faces); a star face (`star`) in its own parameters `[0, 9]²`.
fn keyed_face(
    atlas: &Atlas,
    c: usize,
    rect: [[f64; 2]; 2],
    surface: NurbsSurface,
    breaks: &[(f64, f64)],
    extra: &BTreeMap<(usize, u64, u64), u32>,
    star: bool,
) -> SplineResult<SheetFace> {
    let [[s0, s1], [t0, t1]] = rect;
    let mesh = atlas.charts.get(c).ok_or_else(lost)?;
    let key = |s: f64, t: f64| -> SplineResult<u32> {
        point_key(atlas, c, s, t)
            .or_else(|| extra.get(&(c, bits(s), bits(t))).copied())
            .ok_or_else(|| SplineError::Invalid(format!("a face corner of chart {c} has no key")))
    };
    let line = |rows: bool, x: f64| -> u32 {
        let (values, w) = if rows {
            (&mesh.grid.t, 1)
        } else {
            (&mesh.grid.s, 0)
        };
        values
            .iter()
            .position(|&v| bits(v) == bits(x))
            .and_then(|i| atlas.lines.get(c)?.get(w)?.get(i).copied())
            .unwrap_or(u32::MAX)
    };
    let map = |x: f64, lo: f64, hi: f64| {
        if star {
            if x == lo {
                0.0
            } else if x == hi {
                9.0
            } else {
                9.0 * (x - lo) / (hi - lo)
            }
        } else {
            x
        }
    };
    let mut sides: [Vec<SidePoint>; 4] = Default::default();
    let mut lines = [0u32; 4];
    for (side, (slot, ln)) in sides.iter_mut().zip(lines.iter_mut()).enumerate() {
        let (along_s, fixed, lo, hi) = match side {
            0 => (true, t0, s0, s1),
            1 => (false, s1, t0, t1),
            2 => (true, t1, s0, s1),
            _ => (false, s0, t0, t1),
        };
        let mut inner: Vec<f64> = breaks
            .iter()
            .filter_map(|&(s, t)| {
                let (a, f) = if along_s { (s, t) } else { (t, s) };
                (bits(f) == bits(fixed) && a > lo && a < hi).then_some(a)
            })
            .collect();
        inner.sort_by(f64::total_cmp);
        inner.dedup();
        *ln = line(along_s, fixed);
        for x in std::iter::once(lo).chain(inner).chain(std::iter::once(hi)) {
            let (s, t) = if along_s { (x, fixed) } else { (fixed, x) };
            slot.push(SidePoint {
                key: key(s, t)?,
                at: map(x, lo, hi),
            });
        }
    }
    let pieces = |s: &[SidePoint]| vec![None; s.len().saturating_sub(1)];
    let [a, b, d, e] = &sides;
    let tolerance = [pieces(a), pieces(b), pieces(d), pieces(e)];
    Ok(SheetFace {
        surface,
        rect: if star { [[0.0, 9.0], [0.0, 9.0]] } else { rect },
        sides,
        lines,
        tolerance,
        cut: SideCut::Boundary,
    })
}

impl TSpline {
    /// The star points: each interior chart corner where `n ≠ 4` charts meet, with
    /// its valence, its spacing and whether its tangent plane is certified. None on a plain
    /// T-spline.
    pub fn star_points(&self) -> Vec<StarPoint> {
        self.atlas.as_deref().map_or_else(Vec::new, |a| {
            a.star
                .stars
                .iter()
                .map(|s| StarPoint {
                    point: s.point,
                    valence: s.sectors.len(),
                    spacing: s.d(),
                    tangent_plane: s.tangent,
                })
                .collect()
        })
    }

    /// What a result should say about its star points: one note per star point whose
    /// ring is degenerate, so it has no certified tangent plane.
    pub fn star_notes(&self) -> Vec<String> {
        self.star_points()
            .iter()
            .filter(|s| !s.tangent_plane)
            .map(|s| {
                format!(
                    "no tangent plane at {}: the ring round it is degenerate, so the surface there is smooth in its parameters only",
                    named(s.point, &self.ctrl)
                )
            })
            .collect()
    }

    /// The cage round the star squares as Fan and Peters' construction reads it, for a cubic atlas
    /// with star points (the weight range reads its weight coefficients again, `weight` module);
    /// `None` on any other cage.
    pub(super) fn fp_net(&self) -> SplineResult<Option<StarNet>> {
        let Some(a) = self.atlas.as_deref() else {
            return Ok(None);
        };
        if !a.star.cubic || a.star.stars.is_empty() {
            return Ok(None);
        }
        star_net(&a.star, &a.ext, &self.ctrl).map(Some)
    }

    /// The Fan–Peters construction of a cubic cage's star faces ([`super::star::build`]), for its
    /// checks: one face per star square in the order the star points' sectors name them.
    pub fn star_surface(&self) -> Option<&StarSurface> {
        self.atlas.as_deref().and_then(|a| a.star.surface.as_ref())
    }

    /// The sides of the sheet (`net.sides` in the reply): every chart side not joined, chart by
    /// chart in the order S0, S1, T0, T1, each with the cage points on its edge row inside the
    /// domain, rising along it. A plain T-spline's four sides.
    pub fn sheet_sides(&self) -> Vec<SheetSide> {
        let mut out = Vec::new();
        for c in 0..self.chart_count() {
            let (Some(mesh), Some(ids)) = (self.chart_mesh(c), self.chart_points(c)) else {
                continue;
            };
            let g = &mesh.grid;
            let [f0, f1, f2, f3] = g.frames;
            let (i0, i1) = (f0, g.ns().saturating_sub(1 + f1));
            let (j0, j1) = (f2, g.nt().saturating_sub(1 + f3));
            for side in Side::ALL {
                if self
                    .joins()
                    .iter()
                    .any(|j| j.a == (c, side) || j.b == (c, side))
                {
                    continue;
                }
                let at: Vec<(usize, usize)> = match side {
                    Side::S0 => (j0..=j1).map(|j| (i0, j)).collect(),
                    Side::S1 => (j0..=j1).map(|j| (i1, j)).collect(),
                    Side::T0 => (i0..=i1).map(|i| (i, j0)).collect(),
                    Side::T1 => (i0..=i1).map(|i| (i, j1)).collect(),
                };
                let points = at
                    .into_iter()
                    .filter_map(|(i, j)| mesh.vertex_at(i, j))
                    .filter_map(|v| ids.get(v).copied())
                    .collect();
                out.push(SheetSide {
                    chart: c,
                    side,
                    points,
                });
            }
        }
        out
    }

    /// The star point whose rings hold the square `rect` of chart `chart`, the lowest when several
    /// do ([`super::CageSquare::star`]).
    pub(super) fn square_star(&self, chart: usize, rect: [[f64; 2]; 2]) -> Option<usize> {
        let a = self.atlas.as_deref()?;
        a.star
            .ring_stars(chart, rect, 3.0)
            .into_iter()
            .filter_map(|k| a.star.stars.get(k).map(|s| s.point))
            .min()
    }

    /// The cluster of the star points whose rings hold the square of chart `chart` at `at` (indices
    /// into the star list): empty when no star point's rings hold it.
    pub(super) fn cluster_at(&self, chart: usize, at: [f64; 2]) -> SplineResult<Vec<usize>> {
        let Some(a) = self.atlas.as_deref() else {
            return Ok(Vec::new());
        };
        if a.star.stars.is_empty() {
            return Ok(Vec::new());
        }
        let [s, t] = at;
        let Some(rect) = a
            .squares()
            .into_iter()
            .filter(|&(c, _)| c == chart)
            .map(|(_, r)| r)
            .find(|r| r[0][0] < s && s < r[0][1] && r[1][0] < t && t < r[1][1])
        else {
            return invalid(format!(
                "no grid square of chart {chart} holds the parameter point ({s}, {t}) inside it"
            ));
        };
        let near = a.star.ring_stars(chart, rect, 3.0);
        if near.is_empty() {
            return Ok(near);
        }
        Ok(a.cluster(&near))
    }

    /// Star `k`'s first sector, which names it across edits: a chart and its corner.
    pub(super) fn star_ref(&self, k: usize) -> Option<(usize, usize)> {
        self.atlas
            .as_deref()?
            .star
            .stars
            .get(k)?
            .sectors
            .first()
            .copied()
    }

    /// The star points (indices into the star list) at the chart corners `refs`.
    pub(super) fn stars_by_refs(&self, refs: &[(usize, usize)]) -> SplineResult<Vec<usize>> {
        let a = self
            .atlas
            .as_deref()
            .ok_or_else(|| SplineError::Invalid("a cage of one chart has no star point".into()))?;
        refs.iter()
            .map(|r| {
                a.star
                    .stars
                    .iter()
                    .position(|s| s.sectors.contains(r))
                    .ok_or_else(|| {
                        SplineError::Invalid(format!(
                            "no star point is at the corner {} of chart {} any more",
                            r.1, r.0
                        ))
                    })
            })
            .collect()
    }

    /// The sheet-wide point at chart `c`'s corner `corner`.
    pub(super) fn point_at_corner(&self, c: usize, corner: usize) -> Option<usize> {
        let mesh = self.chart_mesh(c)?;
        let (i, j) = corner_at(&mesh.grid, corner);
        let v = mesh.vertex_at(i, j)?;
        self.chart_points(c)?.get(v).copied()
    }

    /// The n-gon start (module notes): `n` charts round one star point of valence
    /// `n`, each a kite of `spans × spans` unit squares, degree `degree` (3 or 1) both ways, inside
    /// the `size[0] × size[1]` ellipse round the origin with a vertex on `+y`, flat at `z = 0`.
    /// `n` from 3 to [`MAX_VALENCE`]: 4 is the regular corner of four kites, no star point. Refused:
    /// fewer than 2 spans for a cubic (rule (Z): the star point stands 2 squares from the sheet's
    /// side, its frame line at the spacing) or 1 for a linear cage, and more than [`MAX_POINTS`]
    /// points, `n (spans + 3)²` counted.
    pub fn polygon_cage(
        n: usize,
        size: [f64; 2],
        spans: usize,
        degree: usize,
    ) -> SplineResult<TSpline> {
        if !(3..=MAX_VALENCE).contains(&n) {
            return invalid(format!(
                "a polygon start has 3 to {MAX_VALENCE} sides, not {n}"
            ));
        }
        if size.iter().any(|w| !(w.is_finite() && *w > 0.0)) {
            return invalid("a cage's size must be finite and more than 0 each way");
        }
        if degree != 1 && degree != 3 {
            return Err(SplineError::Unsupported(format!(
                "a polygon start is cubic or linear, not of degree {degree}"
            )));
        }
        let least = if degree == 3 { 2 } else { 1 };
        if spans < least {
            return invalid(format!(
                "a polygon start of degree {degree} needs at least {least} spans per sector: rule (Z) keeps its star point 2 squares from the sheet's side"
            ));
        }
        let need = spans
            .checked_add(3)
            .and_then(|x| x.checked_mul(x))
            .and_then(|x| x.checked_mul(n));
        if need.is_none_or(|x| x > MAX_POINTS) {
            return Err(SplineError::TooLarge(format!(
                "a polygon start of {n} sides and {spans} spans needs {} points; the most is {MAX_POINTS}",
                need.map_or_else(|| "too many".to_string(), |x| format!("{x}"))
            )));
        }
        let h = (degree - 1) / 2;
        let values: Vec<f64> = (0..=spans + h).map(small).collect();
        let last = values.len() - 1;
        let mut segments: Vec<Segment> = (0..=last)
            .map(|i| Segment::Column { i, j0: 0, j1: last })
            .collect();
        segments.extend((0..=last).map(|j| Segment::Row { j, i0: 0, i1: last }));
        let def = ChartDef {
            s: values.iter().map(|&v| Some(v)).collect(),
            t: values.iter().map(|&v| Some(v)).collect(),
            segments,
        };
        let defs = vec![def; n];
        let joins: Vec<Join> = (0..n)
            .map(|k| Join {
                a: (k, Side::S0),
                b: (if k + 1 == n { 0 } else { k + 1 }, Side::T0),
            })
            .collect();
        let deg = [degree; 2];
        // The structure first, on stand-in points: each point's knots, read on its first chart.
        let count = TSpline::point_count(deg, &defs, &joins)?;
        let first = TSpline::from_charts(
            deg,
            &defs,
            &joins,
            vec![HPoint::weighted(Vec3::ZERO, 1.0); count],
        )?;
        let (rx, ry) = (size[0] / 2.0, size[1] / 2.0);
        let vertex = |k: usize| -> Vec3 {
            let k = if k >= n { k - n } else { k };
            let a = std::f64::consts::TAU * small(k) / small(n);
            let (c, s) = (det::cos(a), det::sin(a));
            // `+ 0.0` keeps vertex 0's `x` a positive zero.
            Vec3::new(rx * -s + 0.0, ry * c, 0.0)
        };
        let middle = |k: usize| (vertex(k) + vertex(k + 1)) * 0.5;
        let kite = |k: usize, u: f64, v: f64| -> Vec3 {
            middle(k) * (u * (1.0 - v)) + vertex(k + 1) * (u * v) + middle(k + 1) * ((1.0 - u) * v)
        };
        let mut home: Vec<Option<usize>> = vec![None; count];
        for c in 0..n {
            for g in first.chart_points(c).unwrap_or_default() {
                if let Some(slot) = home.get_mut(g) {
                    slot.get_or_insert(c);
                }
            }
        }
        let greville = |k: &[f64]| {
            k.get(1..=degree)
                .map_or(0.0, |w| w.iter().sum::<f64>() / small(degree))
        };
        let mut ctrl = Vec::new();
        for (g, c) in home.iter().enumerate() {
            let (Some(c), Some((ks, kt))) = (*c, first.local_knots(g)) else {
                return invalid("a polygon start's point lies in no chart");
            };
            let p = kite(c, greville(ks) / small(spans), greville(kt) / small(spans));
            ctrl.push(HPoint::weighted(p, 1.0));
        }
        TSpline::from_charts(deg, &defs, &joins, ctrl)
    }
}
