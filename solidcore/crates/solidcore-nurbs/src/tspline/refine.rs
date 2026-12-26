//! Local refinement that keeps the surface exactly (Sederberg, Cardon, Finnigan, North,
//! Zheng, Lyche 2004, §3).
//!
//! The requested knot lines are cut into the T-mesh first. Then every blending function of
//! the original surface is carried as a record — its local knot vectors (as index lines) and
//! its homogeneous coefficient — and the records are made to agree with the refined mesh:
//!
//! * **Violation 1** — the mesh's ray from a record's anchor crosses a line inside the
//!   record's support that the record lacks: insert that knot into the record, which splits
//!   it into two records (knot insertion into one blending function, 2004 §3).
//! * **Violation 2** — the record has a knot where the ray crosses nothing: split the face
//!   there so the mesh dictates that knot.
//! * **Violation 3** — a record's anchor is not a vertex: split a face so it becomes one.
//!
//! Records with the same knot vectors merge. When nothing is violated, each record is exactly
//! the blending function of the vertex at its anchor, so summing the coefficients per vertex
//! gives control points of the refined T-spline, and the surface is unchanged. All knots are
//! handled as line references, so every comparison is exact; no new index line appears after
//! the cuts, so the work is bounded by the grid.
//!
//! A record's knots are keyed by `(chart, line)`: the
//! chart a line is in and its index there, so a record whose rays cross a join names lines of
//! two charts. A T-spline of one chart has chart 0 only, and records are ordered by chart first,
//! so they are visited, split and summed in the order of their line indices, as before the
//! charts. The step accounting (`MAX_CUTS`, `MAX_REFINE_STEPS` and the grid's size limits) is a
//! deterministic work limit: it counts operations, so a given cage refines or is too large on
//! every run and every machine. The result keeps the frame counts of each side.
//!
//! An atlas (the `atlas` module) refines each chart's surface on its extended chart, a plain
//! T-spline, where its one-tensor form is made. The atlas itself is refined chart by chart on those
//! copies ([`TSpline::refine_report`], the `cage` module's `refine_atlas` notes): its new grid is
//! made first, the cuts carried across the joins, and each chart's copy before is then refined onto
//! its copy after by [`records_onto`], the same records and violations as here on a grid that is
//! given, not grown. The closure to analysis-suitability ([`TSpline::closed_to_suitable`]) carries a
//! T-junction's line across its face as [`extend_t_junction`] does here, with its new point placed
//! by the split rule instead of by refinement.

use std::collections::BTreeMap;

use super::mesh::{Grid, TMesh};
use super::TSpline;
use super::{invalid, Dir, SplineError, SplineResult};
use crate::parameter_line::{split_basis, split_knots};
use cad_geom::bezier::HPoint;

/// Most cuts in one refinement.
const MAX_CUTS: usize = 1 << 12;
/// Most record checks and mesh changes in one refinement.
const MAX_REFINE_STEPS: usize = 1 << 22;

/// A knot line to cut into a T-spline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cut {
    /// The line `s = s` from `t = t0` to `t = t1`: every face it crosses there is split.
    S { s: f64, t0: f64, t1: f64 },
    /// The line `t = t` from `s = s0` to `s = s1`.
    T { t: f64, s0: f64, s1: f64 },
}

impl Cut {
    /// The direction the cut line is constant in: [`Dir::S`] for a line `s = …`.
    fn dir(&self) -> Dir {
        match self {
            Cut::S { .. } => Dir::S,
            Cut::T { .. } => Dir::T,
        }
    }
}

/// The chart of a T-spline of one chart.
const CHART: usize = 0;

/// A knot line a record names: the chart it is in and its index there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Line {
    chart: usize,
    index: usize,
}

/// Lines of the one chart by their indices.
fn lines(idx: &[usize]) -> Vec<Line> {
    idx.iter()
        .map(|&index| Line {
            chart: CHART,
            index,
        })
        .collect()
}

/// A record's knot vectors (s, t) as line references.
type Key = (Vec<Line>, Vec<Line>);

enum Fix {
    /// Violation 1: insert line `k` into the record along the direction.
    Split(Dir, Line),
    /// Violations 2 and 3: the point (column, row) must lie on a column edge.
    Column(usize, usize),
    /// … on a row edge.
    Row(usize, usize),
}

impl TSpline {
    /// The same surface on a refined T-mesh with the given knot lines cut in (2004 §3; see the
    /// module notes). The cut lines must lie strictly inside the domain; a cut at the value
    /// of an existing knot line extends that line. Further faces may be split to keep the
    /// surface exact and, when this T-spline is analysis-suitable, to keep the result
    /// analysis-suitable (T-junctions are carried across faces until no s-extension meets a
    /// t-extension; Scott et al. 2012).
    ///
    /// On an atlas the cuts are chart 0's ([`TSpline::refine_report`], which may split star points'
    /// rings first).
    pub fn refine(&self, cuts: &[Cut]) -> SplineResult<TSpline> {
        if self.atlas.is_some() {
            let on: Vec<(usize, Cut)> = cuts.iter().map(|&c| (0, c)).collect();
            return self.refine_report(&on).map(|(t, _)| t);
        }
        if cuts.len() > MAX_CUTS {
            return Err(SplineError::TooLarge(format!(
                "{} cuts (at most {MAX_CUTS})",
                cuts.len()
            )));
        }
        let mut g = self.mesh.grid.clone();
        let mut smap: Vec<usize> = (0..g.ns()).collect();
        let mut tmap: Vec<usize> = (0..g.nt()).collect();
        let [ds, dt] = self.domain();
        // Row cuts run as column cuts on the transposed grid; consecutive cuts along one
        // direction share a transposition.
        for run in cuts.chunk_by(|a, b| a.dir() == b.dir()) {
            let along_t = run.first().is_some_and(|c| c.dir() == Dir::T);
            if along_t {
                g = g.transposed();
            }
            for cut in run {
                match *cut {
                    Cut::S { s, t0, t1 } => cut_column(&mut g, &mut smap, s, [t0, t1], ds)?,
                    Cut::T { t, s0, s1 } => cut_column(&mut g, &mut tmap, t, [s0, s1], dt)?,
                }
            }
            if along_t {
                g = g.transposed();
            }
        }
        let remap = |idx: &[usize], map: &[usize]| -> Vec<Line> {
            idx.iter()
                .map(|&x| Line {
                    chart: CHART,
                    index: map.get(x).copied().unwrap_or(x),
                })
                .collect()
        };
        let mut rec: BTreeMap<Key, HPoint> = BTreeMap::new();
        for (b, c) in self.blends.iter().zip(&self.ctrl) {
            *rec.entry((remap(&b.s, &smap), remap(&b.t, &tmap)))
                .or_insert(HPoint::ZERO) += *c;
        }
        // Keep analysis-suitability (Scott et al. 2012): while an s-extension meets a
        // t-extension, carry the s-extension's T-junction across its face, then make the
        // records agree with the mesh again. Every round adds edges, so this ends.
        let keep_suitable = self.is_analysis_suitable();
        let mesh = loop {
            close(&mut g, &mut rec, self.degree)?;
            let mesh = TMesh::from_grid(g.clone())?;
            match mesh.conflict(self.degree).filter(|_| keep_suitable) {
                Some(e) => extend_t_junction(&mut g, e.from),
                None => break mesh,
            }
        };
        let mut ctrl = vec![HPoint::ZERO; mesh.vertices().len()];
        let mut seen = vec![false; ctrl.len()];
        for ((s, t), c) in &rec {
            let (ci, cj) = (centre(s), centre(t));
            let k = mesh.vertex_at(ci, cj).ok_or_else(|| {
                SplineError::Invalid("refinement left a blending function without a vertex".into())
            })?;
            if let (Some(slot), Some(f)) = (ctrl.get_mut(k), seen.get_mut(k)) {
                *slot += *c;
                *f = true;
            }
        }
        if let Some(k) = seen.iter().position(|&f| !f) {
            let (i, j) = mesh.vertices().get(k).copied().unwrap_or_default();
            return Err(SplineError::Unsupported(format!(
                "this refinement leaves the control point at ({i}, {j}) without a blending function (the refined T-mesh is not analysis-suitable)"
            )));
        }
        let out = TSpline::with_frames(mesh, self.degree, self.frames(), ctrl)?;
        // The records are the refined blending functions, one per vertex.
        for (s, t) in rec.keys() {
            let k = out.mesh.vertex_at(centre(s), centre(t));
            if k.and_then(|k| out.blends.get(k))
                .is_none_or(|b| lines(&b.s) != *s || lines(&b.t) != *t)
            {
                return Err(SplineError::Invalid(
                    "refinement did not converge to the refined mesh's blending functions".into(),
                ));
            }
        }
        Ok(out)
    }
}

/// Carry a T-junction's missing edge across the face beyond it.
pub(super) fn extend_t_junction(g: &mut Grid, (i, j): (usize, usize)) {
    let (l, r, d, u) = (
        i > 0 && g.h(i - 1, j),
        g.h(i, j),
        j > 0 && g.v(i, j - 1),
        g.v(i, j),
    );
    if !r {
        g.split_row_at(i, j);
    } else if !l {
        g.split_row_at(i.saturating_sub(1), j);
    } else if !u {
        g.split_column_at(i, j);
    } else if !d {
        g.split_column_at(i, j.saturating_sub(1));
    }
}

/// The anchor line of a local knot vector, as its index in its chart.
fn centre(k: &[Line]) -> usize {
    k.get(k.len() / 2).map_or(0, |l| l.index)
}

/// Cut the column line `value` into every face it crosses between `range[0]` and `range[1]`,
/// adding the column if needed.
fn cut_column(
    g: &mut Grid,
    map: &mut [usize],
    value: f64,
    range: [f64; 2],
    dom: [f64; 2],
) -> SplineResult<()> {
    let [a, b] = range;
    if !(value.is_finite() && a.is_finite() && b.is_finite()) {
        return invalid("a cut needs finite numbers");
    }
    if !(a < b) {
        return invalid("a cut needs a non-empty range");
    }
    if !(value > dom[0] && value < dom[1]) {
        return invalid(format!("the cut at {value} is not inside the domain"));
    }
    let same: Vec<usize> = (0..g.ns())
        .filter(|&x| g.s.get(x) == Some(&value))
        .collect();
    let (x, new) = match same.as_slice() {
        [] => {
            let at =
                g.s.iter()
                    .position(|&k| k > value)
                    .unwrap_or_else(|| g.ns() - 1);
            g.insert_column(at, value)?;
            map.iter_mut().filter(|m| **m >= at).for_each(|m| *m += 1);
            (at, true)
        }
        [x] => (*x, false),
        _ => {
            return Err(SplineError::Unsupported(format!(
                "cutting along the repeated knot {value}"
            )))
        }
    };
    let mut added = false;
    for y in 0..g.nt() - 1 {
        if g.v(x, y) {
            continue;
        }
        let f = g.face_of_cell(x, y);
        let (fa, fb) = (
            g.t.get(f.j0).copied().unwrap_or(0.0),
            g.t.get(f.j1).copied().unwrap_or(0.0),
        );
        // Faces overlapping the range, and faces of zero height inside it (so a cut from a
        // clamped domain end runs on through the zero-height frame to the boundary).
        if fb.min(b) - fa.max(a) > 0.0 || (fa == fb && fa >= a && fb <= b) {
            (f.j0..f.j1).for_each(|j| g.set_v(x, j));
            added = true;
        }
    }
    if new && !added {
        return invalid(format!("the cut at {value} crosses no face"));
    }
    Ok(())
}

/// Resolve the violations until every record is a blending function of the mesh.
fn close(g: &mut Grid, rec: &mut BTreeMap<Key, HPoint>, degree: [usize; 2]) -> SplineResult<()> {
    let mut steps = 0usize;
    let mut tick = |n: usize| -> SplineResult<()> {
        steps += n;
        if steps > MAX_REFINE_STEPS {
            Err(SplineError::TooLarge(
                "the refinement needs too much work".into(),
            ))
        } else {
            Ok(())
        }
    };
    loop {
        // Violation 1 first (knot insertion into records), until none is left.
        loop {
            let keys: Vec<Key> = rec.keys().cloned().collect();
            tick(keys.len())?;
            let mut changed = false;
            for key in keys {
                let Some(Fix::Split(dir, k)) = check(g, &key, degree) else {
                    continue;
                };
                let Some(c) = rec.remove(&key) else { continue };
                for (piece, f) in split(g, &key, dir, k)? {
                    if f != 0.0 {
                        *rec.entry(piece).or_insert(HPoint::ZERO) += c * f;
                    }
                }
                changed = true;
            }
            if !changed {
                break;
            }
        }
        // Then one mesh change for the first record that needs one.
        tick(rec.len())?;
        let fix = rec.keys().find_map(|k| match check(g, k, degree) {
            Some(Fix::Split(..)) | None => None,
            other => other,
        });
        match fix {
            Some(Fix::Column(x, y)) => g.split_column_at(x, y),
            Some(Fix::Row(x, y)) => g.split_row_at(x, y),
            _ => return Ok(()),
        }
    }
}

/// The first violation of a record against the mesh, if any.
fn check(g: &Grid, key: &Key, degree: [usize; 2]) -> Option<Fix> {
    let (s, t) = key;
    let (ci, cj) = (centre(s), centre(t));
    let ms = lines(&g.local_knots(ci, cj, Dir::S, degree[0]));
    match compare(s, &ms) {
        Some(Ok(k)) => return Some(Fix::Split(Dir::S, k)),
        Some(Err(x)) => return Some(Fix::Column(x.index, cj)),
        None => {}
    }
    let mt = lines(&g.local_knots(ci, cj, Dir::T, degree[1]));
    match compare(t, &mt) {
        Some(Ok(k)) => return Some(Fix::Split(Dir::T, k)),
        Some(Err(y)) => return Some(Fix::Row(ci, y.index)),
        None => {}
    }
    if !g.on_column(ci, cj) {
        return Some(Fix::Column(ci, cj));
    }
    if !g.on_row(ci, cj) {
        return Some(Fix::Row(ci, cj));
    }
    None
}

/// Compare a record's knots with the mesh's, outward from the anchor: `Ok(k)` the mesh
/// crosses line `k` first (insert it into the record), `Err(x)` the record has line `x` where
/// the mesh crosses nothing (the mesh must gain it). Lines of one chart compare by index.
fn compare(rec: &[Line], mesh: &[Line]) -> Option<Result<Line, Line>> {
    let mid = rec.len() / 2;
    for k in mid + 1..rec.len() {
        let (r, m) = (rec.get(k)?, mesh.get(k)?);
        if m < r {
            return Some(Ok(*m));
        }
        if m > r {
            return Some(Err(*r));
        }
    }
    for k in (0..mid).rev() {
        let (r, m) = (rec.get(k)?, mesh.get(k)?);
        if m > r {
            return Some(Ok(*m));
        }
        if m < r {
            return Some(Err(*r));
        }
    }
    None
}

/// Insert line `k` into a record along `dir`: the two pieces and their factors (2004 §3).
/// Pieces whose knots all have one value are the zero function and are dropped. A line's value
/// is its chart's; the one chart's are the grid's.
fn split(g: &Grid, key: &Key, dir: Dir, k: Line) -> SplineResult<Vec<(Key, f64)>> {
    let (idx, vals) = dir.pick((&key.0, &g.s), (&key.1, &g.t));
    let value = |x: Line| {
        if x.chart == CHART {
            vals.get(x.index).copied().unwrap_or(0.0)
        } else {
            0.0
        }
    };
    let values: Vec<f64> = idx.iter().map(|&x| value(x)).collect();
    let (c1, c2) = split_basis(&values, value(k)).ok_or_else(|| {
        SplineError::Invalid("refinement inserted a knot outside a support".into())
    })?;
    let mut out = Vec::with_capacity(2);
    for (piece, c) in split_knots(idx, k).into_iter().zip([c1, c2]) {
        let (Some(&lo), Some(&hi)) = (piece.first(), piece.last()) else {
            continue;
        };
        if value(lo) == value(hi) {
            continue;
        }
        let key = match dir {
            Dir::S => (piece, key.1.clone()),
            Dir::T => (key.0.clone(), piece),
        };
        out.push((key, c));
    }
    Ok(out)
}

/// What [`records_onto`] found.
pub(super) enum Onto {
    /// The control points of `old`'s surface on the target, one per vertex of its mesh (in
    /// [`TMesh::vertices`] order), `None` where no function of `old` reaches it.
    Points(Vec<Option<HPoint>>),
    /// The target's spaces do not nest `old`'s: the grid the records grew it to (the faces split
    /// as [`TSpline::refine`] splits them), whose new edges the target must gain first.
    Grown(Grid),
}

/// The planar T-spline `old`'s surface on `target`, a mesh whose grid refines `old`'s.
/// `map[0][x]` is `target`'s column that is `old`'s column `x`, `map[1]` the rows. `old`'s blending
/// functions become records on `target`'s lines and are made to agree with it as
/// [`TSpline::refine`] makes them (2004 §3). A refined mesh can need more than the cuts: inserting a
/// line shortens the extensions of the T-junctions it crosses (Li and Scott 2014: the spaces nest
/// when the extended T-mesh before lies in the one after), and a function anchored at such a
/// T-junction then splits into one anchored where the mesh has no vertex yet, so the face there is
/// split (violations 2 and 3). Where that happens the grid grown so is returned, for the caller to
/// carry its new edges into the atlas and try again; otherwise the points. Only the functions
/// `take` names (one flag per function of `old`) are records: the caller's choice of those that can
/// reach the vertices it reads (a function's pieces are anchored inside its support). As
/// [`TSpline::refine`]
/// checks, every record must end as the blending function of the vertex at its anchor. The work is
/// [`MAX_REFINE_STEPS`]'s, as refinement's.
pub(super) fn records_onto(
    old: &TSpline,
    map: [&[usize]; 2],
    target: &TMesh,
    take: &[bool],
) -> SplineResult<Onto> {
    let lost = || SplineError::Invalid("a refinement's record lost its line".into());
    let remap = |idx: &[usize], m: &[usize]| -> SplineResult<Vec<Line>> {
        idx.iter()
            .map(|&x| {
                m.get(x)
                    .map(|&index| Line {
                        chart: CHART,
                        index,
                    })
                    .ok_or_else(lost)
            })
            .collect()
    };
    let [ms, mt] = map;
    let mut rec: BTreeMap<Key, HPoint> = BTreeMap::new();
    for ((b, c), &keep) in old.blends.iter().zip(&old.ctrl).zip(take) {
        if !keep {
            continue;
        }
        *rec.entry((remap(&b.s, ms)?, remap(&b.t, mt)?))
            .or_insert(HPoint::ZERO) += *c;
    }
    let mut g = target.grid.clone();
    close(&mut g, &mut rec, old.degree)?;
    if g != target.grid {
        return Ok(Onto::Grown(g));
    }
    let mut out: Vec<Option<HPoint>> = vec![None; target.vertices().len()];
    for ((s, t), c) in &rec {
        let (ci, cj) = (centre(s), centre(t));
        let k = target.vertex_at(ci, cj).ok_or_else(|| {
            SplineError::Invalid("refinement left a blending function without a vertex".into())
        })?;
        // The record is the blending function of its vertex: its knots are the mesh's there.
        if lines(&g.local_knots(ci, cj, Dir::S, old.degree[0])) != *s
            || lines(&g.local_knots(ci, cj, Dir::T, old.degree[1])) != *t
        {
            return Err(SplineError::Invalid(
                "refinement did not converge to the refined mesh's blending functions".into(),
            ));
        }
        if let Some(slot) = out.get_mut(k) {
            *slot = Some(slot.unwrap_or(HPoint::ZERO) + *c);
        }
    }
    Ok(Onto::Points(out))
}
