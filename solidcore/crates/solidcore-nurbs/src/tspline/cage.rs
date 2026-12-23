//! The cage of a T-spline as an editor shows and changes it: a flat starting grid of even squares,
//! which of its points are the hidden frame, its lines and squares, the share of a move that the
//! frame points take so the edge follows the cage's edge points, a square split in four, squares
//! that make a rectangle merged into one, and the grid carried across to one tensor surface.
//! SolidCraft's T-spline Surface feature (#446) uses these; it keeps the saved form and the
//! choices.

use std::collections::{BTreeSet, HashMap};

use super::{frame, invalid, Cut, Segment, SplineError, SplineResult, TMesh, TSpline};
use crate::basis::{local_basis, Side};
use cad_values::Vec3;

/// A square of the cage ([`TSpline::cage_squares`]).
#[derive(Clone, Debug, PartialEq)]
pub struct CageSquare {
    /// The parameter point at its middle: what [`TSpline::split_squares`] and
    /// [`TSpline::merge_squares`] take.
    pub at: [f64; 2],
    /// The surface's point there.
    pub point: Vec3,
    /// Its outline as vertex indices, in order round it (its corners and any T-junction points on
    /// its sides).
    pub outline: Vec<usize>,
}

impl TSpline {
    /// A flat cage over `size` (along x and y, its corner at the origin): `spans` squares each
    /// way, degree `degree` (odd) both ways. Grid line `k` has knot value `k`; the cage shows
    /// `spans + 1` evenly spaced points each way, one square of it a span of the surface. Beyond it
    /// lie the `(degree − 1)/2` frame lines at each side, ended clamped, whose points are hidden
    /// ([`TSpline::frame_vertices`]). Each point sits at its Greville point, the mean of its
    /// blending function's inner knots: the surface is exactly the rectangle, evenly parametrised
    /// (linear precision), and its edge passes through the cage's corners.
    pub fn flat_cage(size: [f64; 2], spans: [usize; 2], degree: usize) -> SplineResult<TSpline> {
        if size.iter().any(|w| !(w.is_finite() && *w > 0.0)) {
            return invalid("a cage's size must be finite and more than 0 each way");
        }
        if spans.contains(&0) || degree % 2 == 0 {
            return invalid("a cage needs at least one span each way and an odd degree");
        }
        let h = (degree - 1) / 2;
        let lines =
            |n: usize| -> Vec<f64> { (0..=n + 2 * h).map(|k| k as f64 - h as f64).collect() };
        let mesh = TMesh::tensor(lines(spans[0]), lines(spans[1]))?;
        let count = mesh.vertices().len();
        let ones = vec![1.0; count];
        let first = TSpline::new(mesh.clone(), [degree; 2], &vec![Vec3::ZERO; count], &ones)?;
        let greville = |k: &[f64]| -> f64 {
            k.get(1..=degree)
                .map_or(0.0, |w| w.iter().sum::<f64>() / degree as f64)
        };
        let points: Vec<Vec3> = (0..count)
            .map(|k| {
                let (gs, gt) = first
                    .local_knots(k)
                    .map_or((0.0, 0.0), |(ks, kt)| (greville(ks), greville(kt)));
                Vec3::new(
                    size[0] * gs / spans[0] as f64,
                    size[1] * gt / spans[1] as f64,
                    0.0,
                )
            })
            .collect();
        TSpline::new(mesh, [degree; 2], &points, &ones)
    }

    /// Whether each vertex is a frame point: on one of the `(p − 1)/2` lines at a side, which the
    /// maths needs and the cage the user sees ends inside.
    pub fn frame_vertices(&self) -> Vec<bool> {
        let [hs, ht] = frame(self.degree);
        let (ns, nt) = (self.mesh.grid.ns(), self.mesh.grid.nt());
        self.mesh
            .vertices()
            .iter()
            .map(|&(i, j)| i < hs || i + hs >= ns || j < ht || j + ht >= nt)
            .collect()
    }

    /// The cage's lines, as pairs of vertex indices: each cage vertex joined to the next cage
    /// vertex along a run of grid edges to its right and above it. Frame vertices are left out.
    pub fn cage_lines(&self) -> Vec<[usize; 2]> {
        let mesh = &self.mesh;
        let hidden = self.frame_vertices();
        let shown = |k: usize| !hidden.get(k).copied().unwrap_or(true);
        let (ns, nt) = (mesh.grid.ns(), mesh.grid.nt());
        let mut out = Vec::new();
        for (k, &(i, j)) in mesh.vertices().iter().enumerate() {
            if !shown(k) {
                continue;
            }
            let mut x = i;
            while x + 1 < ns && mesh.row_edge(x, j) {
                x += 1;
                if let Some(v) = mesh.vertex_at(x, j) {
                    if shown(v) {
                        out.push([k, v]);
                    }
                    break;
                }
            }
            let mut y = j;
            while y + 1 < nt && mesh.column_edge(i, y) {
                y += 1;
                if let Some(v) = mesh.vertex_at(i, y) {
                    if shown(v) {
                        out.push([k, v]);
                    }
                    break;
                }
            }
        }
        out
    }

    /// The squares of the cage: each grid face inside the domain with a parameter area.
    pub fn cage_squares(&self) -> SplineResult<Vec<CageSquare>> {
        let mesh = &self.mesh;
        let (ks, kt) = (mesh.s_knots(), mesh.t_knots());
        let [ds, dt] = self.domain();
        let mut out = Vec::new();
        for f in mesh.faces() {
            let (Some(&s0), Some(&s1), Some(&t0), Some(&t1)) =
                (ks.get(f.i0), ks.get(f.i1), kt.get(f.j0), kt.get(f.j1))
            else {
                continue;
            };
            let (s, t) = ((s0 + s1) / 2.0, (t0 + t1) / 2.0);
            if !(s0 < s1 && t0 < t1 && ds[0] < s && s < ds[1] && dt[0] < t && t < dt[1]) {
                continue;
            }
            // Round the face: along its bottom, up its right side, back along its top, down its
            // left side.
            let walk = (f.i0..f.i1)
                .map(|i| (i, f.j0))
                .chain((f.j0..f.j1).map(|j| (f.i1, j)))
                .chain((f.i0 + 1..=f.i1).rev().map(|i| (i, f.j1)))
                .chain((f.j0 + 1..=f.j1).rev().map(|j| (f.i0, j)));
            let outline: Vec<usize> = walk.filter_map(|(i, j)| mesh.vertex_at(i, j)).collect();
            out.push(CageSquare {
                at: [s, t],
                point: self.eval(s, t)?,
                outline,
            });
        }
        Ok(out)
    }

    /// The frame points' share of a move of the cage, added to `delta` (one move per vertex, the
    /// frame's own zero). Along a line, the edge of the surface there is `N_f·P_f + N_e·P_e +
    /// N_i·P_i`: the frame point, the edge point and the one inside it, weighted by their blending
    /// functions at the edge. The frame point moves by `a·Δe + b·Δi` with `a = (1 − N_e)/N_f` and
    /// `b = −N_i/N_f`, so the edge moves with its edge point and not with the point inside. A
    /// move, not a new position: frame points stay where nothing near them moved. Rows first (the
    /// side frames), then every column (the bottom and top frames, and the corners through the side
    /// frames' points). One frame line each side (a cubic); a linear cage has none.
    ///
    /// The rule holds on lines that reach the frame, which includes the lines of a split square on
    /// the cage's edge ([`TSpline::split_squares`] carries them across the frame band). A split one
    /// square in from the edge has lines that stop at its sides, with no frame point: the points of
    /// its side nearer the edge still reach the edge, so moving them moves the edge a little.
    pub fn edge_shares(&self, delta: &mut [Vec3]) {
        let mesh = &self.mesh;
        let [hs, ht] = frame(self.degree);
        let (ks, kt) = (mesh.s_knots(), mesh.t_knots());
        let (ns, nt) = (ks.len(), kt.len());
        let along_s = |v: usize| {
            self.local_knots(v)
                .map(|(s, _)| s.to_vec())
                .unwrap_or_default()
        };
        let along_t = |v: usize| {
            self.local_knots(v)
                .map(|(_, t)| t.to_vec())
                .unwrap_or_default()
        };
        for j in ht..nt.saturating_sub(ht) {
            let row: Vec<(usize, usize)> = (0..ns)
                .filter_map(|i| mesh.vertex_at(i, j).map(|v| (i, v)))
                .collect();
            edge_share_line(&row, hs, ks, &along_s, delta);
        }
        for i in 0..ns {
            let column: Vec<(usize, usize)> = (0..nt)
                .filter_map(|j| mesh.vertex_at(i, j).map(|v| (j, v)))
                .collect();
            edge_share_line(&column, ht, kt, &along_t, delta);
        }
    }

    /// This T-spline with the squares that hold the parameter points `squares` split in four
    /// through their middles: a cross in each square, ending at its sides, and nowhere else. The
    /// other points stay where they are; the five new ones go on the cage, halfway along each side
    /// of the square (between the points on that side) and at its middle. The surface changes near
    /// the split: the points round it keep their places while their blending functions change.
    ///
    /// A square on the cage's edge has its new line carried on out across the hidden frame band to
    /// the frame line, with a hidden point there (between the frame points beside it): the line
    /// then has a frame point, so the edge keeps following the cage's edge points
    /// ([`TSpline::edge_shares`]), and the frame line has the same knots as the edge line again. No
    /// point the user sees is added.
    pub fn split_squares(&self, squares: &[[f64; 2]]) -> SplineResult<TSpline> {
        let mut out = self.clone();
        for &[s, t] in squares {
            out = out.split_square(s, t)?;
        }
        Ok(out)
    }

    fn split_square(&self, s: f64, t: f64) -> SplineResult<TSpline> {
        let mut g = Edges::of(self);
        let [[s0, s1], [t0, t1]] = square_values(&self.mesh, s, t)?;
        let (sm, tm) = ((s0 + s1) / 2.0, (t0 + t1) / 2.0);
        // The new points, from the cage before the cuts.
        let (bottom, top) = (g.along_row(t0, sm)?, g.along_row(t1, sm)?);
        let (left, right) = (g.along_column(s0, tm)?, g.along_column(s1, tm)?);
        let middle = lerp(bottom, top, (tm - t0) / (t1 - t0));
        let x = g.insert_s(sm)?;
        let y = g.insert_t(tm)?;
        let (i0, i1, j0, j1) = (
            g.s_index(s0)?,
            g.s_index(s1)?,
            g.t_index(t0)?,
            g.t_index(t1)?,
        );
        g.v.extend((j0..j1).map(|j| (x, j)));
        g.h.extend((i0..i1).map(|i| (i, y)));
        for ((a, b), point) in [
            ((sm, t0), bottom),
            ((sm, t1), top),
            ((s0, tm), left),
            ((s1, tm), right),
            ((sm, tm), middle),
        ] {
            g.at.entry(key(a, b)).or_insert(point);
        }
        // On the cage's edge, the new line goes on across the frame band.
        let [hs, ht] = frame(self.degree);
        let (ns, nt) = (g.s.len(), g.t.len());
        let mut band = Vec::new();
        if ht > 0 && j0 == ht {
            band.extend((0..j0).map(|j| (Some(x), j)));
        }
        if ht > 0 && j1 + 1 + ht == nt {
            band.extend((j1..nt - 1).map(|j| (Some(x), j)));
        }
        if hs > 0 && i0 == hs {
            band.extend((0..i0).map(|i| (None, i)));
        }
        if hs > 0 && i1 + 1 + hs == ns {
            band.extend((i1..ns - 1).map(|i| (None, i)));
        }
        for (column, k) in band {
            // A column edge from row k to k + 1, or a row edge from column k to k + 1; the point at
            // its far end from the cage, on the frame line.
            let (far, point) = if column.is_some() {
                let far = if k < j0 { k } else { k + 1 };
                let tf = g.t.get(far).copied().ok_or_else(missing_line)?;
                g.v.insert((x, k));
                ((sm, tf), g.along_row(tf, sm)?)
            } else {
                let far = if k < i0 { k } else { k + 1 };
                let sf = g.s.get(far).copied().ok_or_else(missing_line)?;
                g.h.insert((k, y));
                ((sf, tm), g.along_column(sf, tm)?)
            };
            g.at.entry(key(far.0, far.1)).or_insert(point);
        }
        g.into_spline(self.degree)
    }

    /// This T-spline with the squares that hold the parameter points `squares` made one. They must
    /// be two or more and together make a rectangle; the grid edges inside it go, with the points
    /// on them. Every other point stays where it is, so merging the four quarters of a split
    /// square gives back the grid before the split.
    pub fn merge_squares(&self, squares: &[[f64; 2]]) -> SplineResult<TSpline> {
        let mut g = Edges::of(self);
        let mut rects: Vec<[[f64; 2]; 2]> = Vec::with_capacity(squares.len());
        for &[s, t] in squares {
            let r = square_values(&self.mesh, s, t)?;
            if !rects.contains(&r) {
                rects.push(r);
            }
        }
        let lo = |f: fn(&[[f64; 2]; 2]) -> f64| rects.iter().map(f).fold(f64::INFINITY, f64::min);
        let hi =
            |f: fn(&[[f64; 2]; 2]) -> f64| rects.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
        let (s0, s1) = (lo(|r| r[0][0]), hi(|r| r[0][1]));
        let (t0, t1) = (lo(|r| r[1][0]), hi(|r| r[1][1]));
        let area: f64 = rects
            .iter()
            .map(|r| (r[0][1] - r[0][0]) * (r[1][1] - r[1][0]))
            .sum();
        let whole = (s1 - s0) * (t1 - t0);
        if rects.len() < 2 || (area - whole).abs() > 1e-9 * whole {
            return invalid("the squares to merge must be two or more that make one rectangle");
        }
        let (ks, kt) = (g.s.clone(), g.t.clone());
        let at = |k: &[f64], i: usize| k.get(i).copied().unwrap_or(f64::NAN);
        g.h.retain(|&(i, j)| {
            !(t0 < at(&kt, j) && at(&kt, j) < t1 && s0 <= at(&ks, i) && at(&ks, i + 1) <= s1)
        });
        g.v.retain(|&(i, j)| {
            !(s0 < at(&ks, i) && at(&ks, i) < s1 && t0 <= at(&kt, j) && at(&kt, j + 1) <= t1)
        });
        // A split's line carried across the frame band goes with the line it carried on.
        let [hs, ht] = frame(self.degree);
        let (ns, nt) = (ks.len(), kt.len());
        let only_band = |edges: &BTreeSet<(usize, usize)>, column: bool| -> BTreeSet<usize> {
            // An edge's line, and its place along that line.
            let split = |e: &(usize, usize)| if column { (e.0, e.1) } else { (e.1, e.0) };
            let (n, h) = if column { (nt, ht) } else { (ns, hs) };
            let lines: BTreeSet<usize> = edges.iter().map(|e| split(e).0).collect();
            lines
                .into_iter()
                .filter(|&l| {
                    edges
                        .iter()
                        .map(split)
                        .filter(|e| e.0 == l)
                        .all(|(_, along)| along < h || along + 1 + h >= n)
                })
                .collect()
        };
        let (columns, rows) = (only_band(&g.v, true), only_band(&g.h, false));
        g.v.retain(|e| !columns.contains(&e.0));
        g.h.retain(|e| !rows.contains(&e.1));
        g.into_spline(self.degree)
    }

    /// The same surface exactly with every grid line carried across the whole grid (knot
    /// insertion keeps a spline): a regular mesh, one tensor surface. If the lines cannot be
    /// carried across, this T-spline as it is.
    #[must_use]
    pub fn as_one_tensor(&self) -> TSpline {
        if self.mesh.is_regular() {
            return self.clone();
        }
        let [ds, dt] = self.domain();
        let (ks, kt) = (self.mesh.s_knots(), self.mesh.t_knots());
        let (Some(&sa), Some(&sb), Some(&ta), Some(&tb)) =
            (ks.first(), ks.last(), kt.first(), kt.last())
        else {
            return self.clone();
        };
        let inside = |k: &[f64], d: [f64; 2]| -> Vec<f64> {
            let mut v: Vec<f64> = k
                .iter()
                .copied()
                .filter(|x| d[0] < *x && *x < d[1])
                .collect();
            v.dedup();
            v
        };
        let cuts: Vec<Cut> = inside(ks, ds)
            .into_iter()
            .map(|s| Cut::S { s, t0: ta, t1: tb })
            .chain(
                inside(kt, dt)
                    .into_iter()
                    .map(|t| Cut::T { t, s0: sa, s1: sb }),
            )
            .collect();
        self.refine(&cuts)
            .ok()
            .filter(|r| r.mesh.is_regular())
            .unwrap_or_else(|| self.clone())
    }
}

/// The frame points at both ends of one line, given as its vertices `(line index, vertex)` in
/// order, with `h` frame lines at each end of the lines `knots`; `local` gives a vertex's local
/// knots along the line. One frame line (a cubic): its point takes the share
/// [`TSpline::edge_shares`] says.
fn edge_share_line(
    line: &[(usize, usize)],
    h: usize,
    knots: &[f64],
    local: &dyn Fn(usize) -> Vec<f64>,
    delta: &mut [Vec3],
) {
    let n = knots.len();
    if h != 1 || n < 3 {
        return;
    }
    for (edge_line, high) in [(h, false), (n - 1 - h, true)] {
        let Some(e) = line.iter().position(|&(x, _)| x == edge_line) else {
            continue;
        };
        let frame_line = if high { edge_line + 1 } else { edge_line - 1 };
        let frame = line
            .iter()
            .find(|&&(x, _)| x == frame_line)
            .map(|&(_, v)| v);
        let inner = if high {
            e.checked_sub(1).and_then(|i| line.get(i))
        } else {
            line.get(e + 1)
        };
        let (Some(frame), Some(&(_, inner)), Some(&(_, edge)), Some(&u)) =
            (frame, inner, line.get(e), knots.get(edge_line))
        else {
            continue;
        };
        let side = if high { Side::Left } else { Side::Right };
        let value = |v: usize| {
            local_basis(&local(v), u, side, 0)
                .first()
                .copied()
                .unwrap_or(0.0)
        };
        let (nf, ne, ni) = (value(frame), value(edge), value(inner));
        if !(nf > 0.0) {
            continue;
        }
        let at = |v: usize| delta.get(v).copied().unwrap_or(Vec3::ZERO);
        let share = at(edge) * ((1.0 - ne) / nf) - at(inner) * (ni / nf);
        if let Some(d) = delta.get_mut(frame) {
            *d += share;
        }
    }
}

/// The parameter rectangle `[[s0, s1], [t0, t1]]` of the grid face that holds `(s, t)` strictly
/// inside.
fn square_values(mesh: &TMesh, s: f64, t: f64) -> SplineResult<[[f64; 2]; 2]> {
    let (ks, kt) = (mesh.s_knots(), mesh.t_knots());
    mesh.faces()
        .into_iter()
        .find_map(|f| {
            let (Some(&s0), Some(&s1), Some(&t0), Some(&t1)) =
                (ks.get(f.i0), ks.get(f.i1), kt.get(f.j0), kt.get(f.j1))
            else {
                return None;
            };
            (s0 < s && s < s1 && t0 < t && t < t1).then_some([[s0, s1], [t0, t1]])
        })
        .ok_or_else(|| {
            SplineError::Invalid(format!(
                "no grid square holds the parameter point ({s}, {t}) inside it"
            ))
        })
}

fn missing_line() -> SplineError {
    SplineError::Invalid("a grid line is missing".into())
}

/// A point and weight in proportion `f` of the way from `a` to `b`.
fn lerp(a: (Vec3, f64), b: (Vec3, f64), f: f64) -> (Vec3, f64) {
    (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f)
}

/// A parameter point as a key (knot values are shared, so equal points have equal bits).
fn key(s: f64, t: f64) -> (u64, u64) {
    ((s + 0.0).to_bits(), (t + 0.0).to_bits())
}

/// The point at `x` between the nearest of `on` (positions along a line, with their points)
/// below and above it.
fn between(on: &[(f64, (Vec3, f64))], x: f64) -> SplineResult<(Vec3, f64)> {
    let below = on
        .iter()
        .filter(|(a, _)| *a <= x)
        .max_by(|a, b| a.0.total_cmp(&b.0));
    let above = on
        .iter()
        .filter(|(a, _)| *a >= x)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    match (below, above) {
        (Some(&(a, pa)), Some(&(b, pb))) if b > a => Ok(lerp(pa, pb, (x - a) / (b - a))),
        (Some(&(_, pa)), Some(_)) => Ok(pa),
        _ => invalid("a split's side has no points on both ends"),
    }
}

/// The grid as a split or a merge changes it: the knot values of its lines, the unit edges present
/// (row edge `(i, j)` from line `i` to `i + 1` on row `j`, column edge `(i, j)` from row `j` to
/// `j + 1` on column `i`), and each vertex's point and weight by its parameters.
struct Edges {
    s: Vec<f64>,
    t: Vec<f64>,
    h: BTreeSet<(usize, usize)>,
    v: BTreeSet<(usize, usize)>,
    at: HashMap<(u64, u64), (Vec3, f64)>,
}

impl Edges {
    fn of(ts: &TSpline) -> Edges {
        let mesh = &ts.mesh;
        let (s, t) = (mesh.s_knots().to_vec(), mesh.t_knots().to_vec());
        let (ns, nt) = (s.len(), t.len());
        let h = (0..nt)
            .flat_map(|j| (0..ns.saturating_sub(1)).map(move |i| (i, j)))
            .filter(|&(i, j)| mesh.row_edge(i, j))
            .collect();
        let v = (0..ns)
            .flat_map(|i| (0..nt.saturating_sub(1)).map(move |j| (i, j)))
            .filter(|&(i, j)| mesh.column_edge(i, j))
            .collect();
        let mut at = HashMap::new();
        for (k, &(i, j)) in mesh.vertices().iter().enumerate() {
            let point = ts.ctrl.get(k).and_then(|c| c.project().map(|p| (p, c.w)));
            if let (Some(&a), Some(&b), Some(point)) = (s.get(i), t.get(j), point) {
                at.insert(key(a, b), point);
            }
        }
        Edges { s, t, h, v, at }
    }

    fn s_index(&self, x: f64) -> SplineResult<usize> {
        self.s.iter().position(|&k| k == x).ok_or_else(missing_line)
    }
    fn t_index(&self, y: f64) -> SplineResult<usize> {
        self.t.iter().position(|&k| k == y).ok_or_else(missing_line)
    }

    /// The point on row `t` at `s`, between the vertices of that row on either side of it.
    fn along_row(&self, t: f64, s: f64) -> SplineResult<(Vec3, f64)> {
        let row = (t + 0.0).to_bits();
        let on: Vec<(f64, (Vec3, f64))> = self
            .at
            .iter()
            .filter(|(k, _)| k.1 == row)
            .map(|(k, p)| (f64::from_bits(k.0), *p))
            .collect();
        between(&on, s)
    }
    /// The point on column `s` at `t`, between the vertices of that column on either side of it.
    fn along_column(&self, s: f64, t: f64) -> SplineResult<(Vec3, f64)> {
        let column = (s + 0.0).to_bits();
        let on: Vec<(f64, (Vec3, f64))> = self
            .at
            .iter()
            .filter(|(k, _)| k.0 == column)
            .map(|(k, p)| (f64::from_bits(k.1), *p))
            .collect();
        between(&on, t)
    }

    /// Add the column line `x` (or find it): row edges across it are split in two.
    fn insert_s(&mut self, x: f64) -> SplineResult<usize> {
        if let Some(i) = self.s.iter().position(|&k| k == x) {
            return Ok(i);
        }
        let Some(at) = self.s.iter().position(|&k| k > x).filter(|&i| i > 0) else {
            return invalid("a split lies outside the grid");
        };
        self.s.insert(at, x);
        self.h = std::mem::take(&mut self.h)
            .into_iter()
            .flat_map(|(i, j)| {
                if i + 1 == at {
                    vec![(i, j), (i + 1, j)]
                } else if i >= at {
                    vec![(i + 1, j)]
                } else {
                    vec![(i, j)]
                }
            })
            .collect();
        self.v = std::mem::take(&mut self.v)
            .into_iter()
            .map(|(i, j)| if i >= at { (i + 1, j) } else { (i, j) })
            .collect();
        Ok(at)
    }

    /// Add the row line `y` (or find it): column edges across it are split in two.
    fn insert_t(&mut self, y: f64) -> SplineResult<usize> {
        if let Some(j) = self.t.iter().position(|&k| k == y) {
            return Ok(j);
        }
        let Some(at) = self.t.iter().position(|&k| k > y).filter(|&j| j > 0) else {
            return invalid("a split lies outside the grid");
        };
        self.t.insert(at, y);
        self.v = std::mem::take(&mut self.v)
            .into_iter()
            .flat_map(|(i, j)| {
                if j + 1 == at {
                    vec![(i, j), (i, j + 1)]
                } else if j >= at {
                    vec![(i, j + 1)]
                } else {
                    vec![(i, j)]
                }
            })
            .collect();
        self.h = std::mem::take(&mut self.h)
            .into_iter()
            .map(|(i, j)| if j >= at { (i, j + 1) } else { (i, j) })
            .collect();
        Ok(at)
    }

    /// The grid as a T-spline of `degree`: lines left with no edge of their own go (the edges
    /// across them join), each vertex takes its point, and the result is checked.
    fn into_spline(mut self, degree: [usize; 2]) -> SplineResult<TSpline> {
        while let Some(i) = (0..self.s.len()).find(|&i| !self.v.iter().any(|&(a, _)| a == i)) {
            self.s.remove(i);
            self.h = std::mem::take(&mut self.h)
                .into_iter()
                .filter(|&(a, _)| a != i)
                .map(|(a, j)| if a > i { (a - 1, j) } else { (a, j) })
                .collect();
            self.v = std::mem::take(&mut self.v)
                .into_iter()
                .map(|(a, j)| if a > i { (a - 1, j) } else { (a, j) })
                .collect();
        }
        while let Some(j) = (0..self.t.len()).find(|&j| !self.h.iter().any(|&(_, b)| b == j)) {
            self.t.remove(j);
            self.v = std::mem::take(&mut self.v)
                .into_iter()
                .filter(|&(_, b)| b != j)
                .map(|(i, b)| if b > j { (i, b - 1) } else { (i, b) })
                .collect();
            self.h = std::mem::take(&mut self.h)
                .into_iter()
                .map(|(i, b)| if b > j { (i, b - 1) } else { (i, b) })
                .collect();
        }
        let segments: Vec<Segment> = self
            .v
            .iter()
            .map(|&(i, j)| Segment::Column {
                i,
                j0: j,
                j1: j + 1,
            })
            .chain(self.h.iter().map(|&(i, j)| Segment::Row {
                j,
                i0: i,
                i1: i + 1,
            }))
            .collect();
        let mesh = TMesh::from_segments(self.s.clone(), self.t.clone(), &segments)?;
        let mut points = Vec::with_capacity(mesh.vertices().len());
        let mut weights = Vec::with_capacity(mesh.vertices().len());
        for &(i, j) in mesh.vertices() {
            let (Some(&a), Some(&b)) = (self.s.get(i), self.t.get(j)) else {
                return invalid("a grid line is missing");
            };
            let Some(&(p, w)) = self.at.get(&key(a, b)) else {
                return invalid("this change leaves a grid point without a control point");
            };
            points.push(p);
            weights.push(w);
        }
        TSpline::new(mesh, degree, &points, &weights)
    }
}
