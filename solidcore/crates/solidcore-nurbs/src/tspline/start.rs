//! The start of a filled cage: the free points that minimise
//! the squared discrete Laplacian of the cage, in two fixed passes, and the offsets the feature
//! saves from them.
//!
//! # The energy
//!
//! `E(P) = Σ_{p ∈ I} |L p|²`, `L p = (1/n_p) Σ_{q ~ p} q − p` over cage edges (star points
//! included; [`TSpline::cage_neighbours`]: every grid edge of every chart, frame lines too, a line
//! two charts share once), `I` the points that are not frame points ([`TSpline::frame_vertices`]),
//! whose cage neighbours all exist (an edge row's point has its frame neighbour). The squared
//! Laplacian (biharmonic) energy; the thin plate only up to boundary terms. Affine-invariant: `L`
//! commutes with affine maps, its weights summing to 1.
//!
//! # Roles
//!
//! Each point is free, fixed, or follows one free point affinely ([`Role`]). The roles come from
//! the attachment's fit of the cage's locked rows:
//! - **Pass 1** ([`TSpline::start_roles`]), on a cage just fitted at G0 along every run by
//!   `fit_sides_on`, weights 1, on the layout's own uniform charts (`atlas_layout`: unit spacing,
//!   frames at the spacing, which the attach rule leaves as they are: the caller checks). Per
//!   column of a run (at `t = 0` on uniform knots the frame's, edge's and first inner
//!   row's functions are `1/4, 7/12, 1/6`, their first derivatives `−3/4, 1/4, 1/2`):
//!   - **G0**: the edge row is the side curve's coefficient, `e = C₀` (the fit's), fixed; the frame
//!     keeps `C₀` whatever the first inner point `i` does: `f = 4 (C₀ − 7/12 e − 1/6 i) =
//!     5/3 e − 2/3 i`, so it follows `i`.
//!   - **Kinks** (split points, a closed run's anchor, passed reflex vertices): `S_t(v) = λ_v b`
//!     across the column into the sheet. The column's first derivative is `−3/4 f + 1/4 e + 1/2 i`
//!     into the sheet at either side (the functions mirror at a high side), which with `f` above is
//!     `i − e`; so `i = e + λ_v b`, fixed. `λ_v` is fixed before the solve (`atlas_layout`:
//!     positive by construction; a free `λ` would couple x, y and z through `b`).
//!   - A point two columns claim (a sheet corner's frame and edge rows, where two runs' columns
//!     cross, or a run meeting itself) is held where the fit put it, and a frame whose inner point
//!     is held is held too: the corner columns are not eliminated twice.
//!
//!   Every other point is free. On a linear cage (no frame) the edge row is fixed and a kink's
//!   inner point is `e + λ_v b` (the linear functions' derivatives `−1, 1`).
//! - **Pass 2** ([`TSpline::locked_roles`]): after the attachment at the asked orders, every point
//!   it locked is held at its fitted value (G1 and G2 rows from the attachment's targets, built
//!   from pass
//!   1's free rows) and the rest are free.
//!
//! # The solve (design B.6)
//!
//! The normal equations of `E` in the free points: each `L p` is `c_p + Σ_k a_pk x_k` once the
//! roles are put in, and the matrix `Σ_p a_p a_pᵀ`, the same for x, y and z (λ fixed), is solved by
//! `ordered_solve::Normal::blocks`, each chart the owner of the free points it alone holds, so a
//! chart's interior is a banded block eliminated onto the shared points (joins, star points, and
//! any point a row couples across charts, which the solver finds itself), and by
//! `Normal::solve_columns`: one factorisation, three right-hand sides. Free points are numbered in
//! the cage's point order, which is chart by chart, row by row (`atlas`: points numbered as they
//! first appear), so each block is banded.
//!
//! # Certificate: positive definite [D]
//!
//! The matrix is the Gram matrix of `x ↦ (a_p · x)_{p ∈ I}`, so positive definite iff that map is
//! injective. With every constant zero and `E = 0`, `L p = 0` on `I`. At a G0 column `e = 0` and
//! `f = −2/3 i`, so `L(e) = ¼ (f + i + e_l + e_r) − e = i / 12` on the edge row (its left and right
//! neighbours on the fixed edge row are 0): `i = 0`. Then the remaining free points satisfy
//! `L p = 0` with zero values round them on a connected graph (mean weights): zero by the discrete
//! maximum principle. In pass 2 every locked point is fixed and the same argument runs from the
//! fixed rows. So a pivot failure is a defect, never a refusal.
//!
//! # Offsets
//!
//! `offsets[k] = absolute − start` per free point in point order ([`offsets`]); a rebuild takes
//! `start + offset` ([`rebuilt`]); a topology edit rebases (the start solved on the new cage,
//! offsets set from the kept absolute points), so the shape does not move at the edit.
//!
//! # Refusals
//!
//! A cage with a weight other than 1 (`Unsupported`: Fill makes weights 1); roles of the wrong
//! count, or a point following one that is not free (`Invalid`); a saved offset count other than
//! the free points' (`Invalid`, naming it); more free points than `MAX_COORDINATES`, shared ones
//! than `MAX_SHARED_UNKNOWNS` (`TooLarge`, checked by `atlas_layout` first).
//!
//! # Work
//!
//! One factorisation per pass, three right-hand sides; linear in the points otherwise.
//! Deterministic: entries summed in ordered maps, points in their order.
//!
//! Not upstream. Deviations: pass 2 holds every locked point at its fitted value rather than
//! letting a G1 column's frame and edge follow its inner point (the G1 relation on a cage the
//! attach rule may have refined needs the fit's cross functions, private to `attach`); the
//! attachment refits those rows after, so the faces meet their targets either way.

use std::collections::{BTreeMap, BTreeSet};

use super::{Side, SplineError, SplineResult, TSpline};
use crate::ordered_solve::{Normal, MAX_COORDINATES};
use cad_geom::bezier::HPoint;
use cad_geom::prelude::*;
use cad_values::Vec3;

/// How a cage point enters the start (module notes, Roles).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    /// Solved.
    Free,
    /// Held at a value.
    Fixed(Vec3),
    /// `base + coef · P_of`, `of` a free point: a G0 column's frame row.
    Follows {
        /// The constant part.
        base: Vec3,
        /// The factor on the free point.
        coef: f64,
        /// The free point, by its index.
        of: usize,
    },
}

/// A kink's column for pass 1 (module notes): the chart side on the loop it crosses, its value
/// along that side, `λ` and the unit bisector `b`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct KinkColumn {
    /// The chart.
    pub chart: usize,
    /// Its side on the loop.
    pub side: Side,
    /// The column's value along the side.
    pub along: f64,
    /// The cross speed.
    pub lambda: f64,
    /// The unit bisector, into the sheet.
    pub bisector: Vec3,
}

/// The unknowns of a solve ([`TSpline::unknowns`]): each point's place among the free points, and
/// the free points in point order.
pub(super) struct Unknowns {
    /// Per point, its place among the free points.
    pub(super) index: Vec<Option<usize>>,
    /// The free points.
    pub(super) free: Vec<usize>,
}

/// A column of a chart side: its value along the side and its points by depth.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    /// Its value along the side, in the chart's parameter.
    pub along: f64,
    /// The frame row's point (none on a linear cage).
    pub frame: Option<usize>,
    /// The edge row's point.
    pub edge: usize,
    /// The first inner row's point.
    pub inner: usize,
}

fn invalid<T>(msg: impl Into<String>) -> SplineResult<T> {
    Err(SplineError::Invalid(msg.into()))
}

/// What a run's column claims of a point (module notes, Roles).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Claim {
    Edge,
    Frame { edge: usize, inner: usize },
    Kink(Vec3),
}

impl TSpline {
    /// The columns of chart `chart`'s side `side`, a sheet side (module notes): every line across
    /// it, frame lines at its ends included, each with its frame, edge and first inner points.
    ///
    /// # Errors
    /// `Invalid` for a chart the cage lacks or a side that is not a sheet side.
    pub fn side_columns(&self, chart: usize, side: Side) -> SplineResult<Vec<Column>> {
        let mesh = self
            .chart_mesh(chart)
            .ok_or_else(|| SplineError::Invalid(format!("no chart {chart}")))?;
        let ids = self.chart_points(chart).unwrap_or_default();
        let g = &mesh.grid;
        let p = match side.across() {
            super::Dir::S => self.degree[0],
            super::Dir::T => self.degree[1],
        };
        let h = p.saturating_sub(1) / 2;
        if g.frames.get(side.index()).copied() != Some(h) {
            return invalid(format!(
                "chart {chart}'s side {side:?} is not a side of the sheet"
            ));
        }
        let (ns, nt) = (g.ns(), g.nt());
        let point = |i: usize, j: usize| -> Option<usize> {
            mesh.vertex_at(i, j).and_then(|v| ids.get(v).copied())
        };
        // the grid line at depth `d` from the side
        let line = |d: usize| -> Option<usize> {
            match side {
                Side::T0 | Side::S0 => Some(d),
                Side::T1 => nt.checked_sub(1 + d),
                Side::S1 => ns.checked_sub(1 + d),
            }
        };
        let (Some(edge_line), Some(inner_line)) = (line(h), line(h + 1)) else {
            return invalid(format!("chart {chart}'s side {side:?} has no inner row"));
        };
        let frame_line = if h > 0 { line(0) } else { None };
        let along_count = match side {
            Side::T0 | Side::T1 => ns,
            Side::S0 | Side::S1 => nt,
        };
        let mut out = Vec::new();
        for a in 0..along_count {
            let at = |l: usize| match side {
                Side::T0 | Side::T1 => point(a, l),
                Side::S0 | Side::S1 => point(l, a),
            };
            let along = match side {
                Side::T0 | Side::T1 => mesh.s_knots().get(a).copied(),
                Side::S0 | Side::S1 => mesh.t_knots().get(a).copied(),
            };
            let (Some(along), Some(edge), Some(inner)) = (along, at(edge_line), at(inner_line))
            else {
                continue;
            };
            let frame = frame_line.and_then(at);
            out.push(Column {
                along,
                frame,
                edge,
                inner,
            });
        }
        Ok(out)
    }

    /// Each cage point's neighbours along the cage's lines (module notes): every grid edge of
    /// every chart, frame lines included, through joins (a line two charts share once).
    #[must_use]
    pub fn cage_neighbours(&self) -> Vec<Vec<usize>> {
        let mut out: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); self.ctrl.len()];
        let mut link = |a: usize, b: usize| {
            if a == b {
                return;
            }
            if let Some(x) = out.get_mut(a) {
                x.insert(b);
            }
            if let Some(x) = out.get_mut(b) {
                x.insert(a);
            }
        };
        for chart in 0..self.chart_count() {
            let (Some(mesh), Some(ids)) = (self.chart_mesh(chart), self.chart_points(chart)) else {
                continue;
            };
            let g = &mesh.grid;
            let (ns, nt) = (g.ns(), g.nt());
            let id = |i: usize, j: usize| mesh.vertex_at(i, j).and_then(|v| ids.get(v).copied());
            for &(i, j) in mesh.vertices() {
                let Some(a) = id(i, j) else {
                    continue;
                };
                // along the row to the right, and along the column up, to the next vertex
                let mut k = i;
                while k + 1 < ns && mesh.row_edge(k, j) {
                    k += 1;
                    if let Some(b) = id(k, j) {
                        link(a, b);
                        break;
                    }
                }
                let mut l = j;
                while l + 1 < nt && mesh.column_edge(i, l) {
                    l += 1;
                    if let Some(b) = id(i, l) {
                        link(a, b);
                        break;
                    }
                }
            }
        }
        out.into_iter().map(|s| s.into_iter().collect()).collect()
    }

    /// Pass 1's roles (module notes, Roles) on a cage just fitted at G0 along `runs` (each named
    /// by a chart and its side), with `kinks`.
    ///
    /// # Errors
    /// `Unsupported` for a weight other than 1; `Invalid` for a run or a kink's column the cage
    /// lacks.
    pub fn start_roles(
        &self,
        runs: &[(usize, Side)],
        kinks: &[KinkColumn],
    ) -> SplineResult<Vec<Role>> {
        self.weights_one()?;
        let points = self.points();
        let mut claims: Vec<Vec<Claim>> = vec![Vec::new(); points.len()];
        let claim = |claims: &mut Vec<Vec<Claim>>, p: usize, c: Claim| {
            if let Some(x) = claims.get_mut(p) {
                x.push(c);
            }
        };
        for &(chart, side) in runs {
            let run = self.sheet_run(chart, side)?;
            let mut seen = BTreeSet::new();
            for part in &run.parts {
                for col in self.side_columns(part.chart, part.side)? {
                    if !seen.insert(col.edge) {
                        continue;
                    }
                    claim(&mut claims, col.edge, Claim::Edge);
                    if let Some(f) = col.frame {
                        claim(
                            &mut claims,
                            f,
                            Claim::Frame {
                                edge: col.edge,
                                inner: col.inner,
                            },
                        );
                    }
                }
            }
        }
        for k in kinks {
            let col = self
                .side_columns(k.chart, k.side)?
                .into_iter()
                .find(|c| c.along == k.along)
                .ok_or_else(|| {
                    SplineError::Invalid(format!(
                        "chart {}'s side {:?} has no column at {}",
                        k.chart, k.side, k.along
                    ))
                })?;
            let e = points.get(col.edge).copied().unwrap_or(Vec3::ZERO);
            claim(
                &mut claims,
                col.inner,
                Claim::Kink(e + k.bisector * k.lambda),
            );
        }
        let frame = self.frame_vertices();
        let at = |p: usize| points.get(p).copied().unwrap_or(Vec3::ZERO);
        let mut roles = Vec::new();
        for (p, list) in claims.iter().enumerate() {
            let role = match list.as_slice() {
                [] if frame.get(p).copied().unwrap_or(false) => Role::Fixed(at(p)),
                [] => Role::Free,
                [Claim::Kink(t)] => Role::Fixed(*t),
                [Claim::Frame { edge, inner }] => {
                    let edge_alone =
                        matches!(claims.get(*edge).map(Vec::as_slice), Some([Claim::Edge]));
                    let inner_free = !frame.get(*inner).copied().unwrap_or(true);
                    match claims.get(*inner).map(Vec::as_slice) {
                        Some([]) if edge_alone && inner_free => Role::Follows {
                            base: at(*edge) * (5.0 / 3.0),
                            coef: -2.0 / 3.0,
                            of: *inner,
                        },
                        Some([Claim::Kink(t)]) if edge_alone => {
                            Role::Fixed(at(*edge) * (5.0 / 3.0) + *t * (-2.0 / 3.0))
                        }
                        _ => Role::Fixed(at(p)),
                    }
                }
                _ => Role::Fixed(at(p)),
            };
            roles.push(role);
        }
        Ok(roles)
    }

    /// Pass 2's roles (module notes, Roles): each point `locked` held where it is, each frame
    /// point too, the rest free.
    ///
    /// # Errors
    /// `Invalid` for a flag count other than the points'.
    pub fn locked_roles(&self, locked: &[bool]) -> SplineResult<Vec<Role>> {
        let points = self.points();
        if locked.len() != points.len() {
            return invalid(format!(
                "{} locked flags for {} points",
                locked.len(),
                points.len()
            ));
        }
        let frame = self.frame_vertices();
        Ok(points
            .iter()
            .zip(locked)
            .zip(&frame)
            .map(|((&p, &l), &f)| if l || f { Role::Fixed(p) } else { Role::Free })
            .collect())
    }

    /// The start (module notes): the cage with its free points minimising `E` under `roles`, the
    /// fixed ones held and the following ones set from theirs, weights 1.
    ///
    /// # Errors
    /// The module notes' refusals; `Invalid` naming a defect where the solve fails.
    pub fn start_solve(&self, roles: &[Role]) -> SplineResult<TSpline> {
        self.weights_one()?;
        let unknowns = self.unknowns(roles)?;
        let mut normal = Normal::blocks(self.owners(&unknowns.free)).map_err(defect)?;
        let m = unknowns.free.len();
        let mut rhs = [vec![0.0; m], vec![0.0; m], vec![0.0; m]];
        for (a, c) in self.energy_rows(roles, &unknowns.index) {
            for (&k, &ak) in &a {
                for (&l, &al) in &a {
                    normal.add(k, l, ak * al);
                }
                if let Some(x) = rhs[0].get_mut(k) {
                    *x -= ak * c.x;
                }
                if let Some(x) = rhs[1].get_mut(k) {
                    *x -= ak * c.y;
                }
                if let Some(x) = rhs[2].get_mut(k) {
                    *x -= ak * c.z;
                }
            }
        }
        let solved = normal.solve_columns(&rhs).map_err(defect)?;
        let (Some(xs), Some(ys), Some(zs)) = (solved.first(), solved.get(1), solved.get(2)) else {
            return invalid("the start's solve gave no coordinates: a defect");
        };
        self.placed(
            roles,
            &unknowns.index,
            [xs.as_slice(), ys.as_slice(), zs.as_slice()],
        )
    }

    /// The unknowns of a solve under `roles` (module notes, The solve): the free points in point
    /// order, and each point's place among them.
    ///
    /// # Errors
    /// `Invalid` for roles of the wrong count or a point following one that is not free;
    /// `TooLarge` for more free points than `MAX_COORDINATES`.
    pub(super) fn unknowns(&self, roles: &[Role]) -> SplineResult<Unknowns> {
        let n = self.ctrl.len();
        if roles.len() != n {
            return invalid(format!("{} roles for {} points", roles.len(), n));
        }
        let mut index: Vec<Option<usize>> = vec![None; n];
        let mut free = Vec::new();
        for (p, r) in roles.iter().enumerate() {
            if *r == Role::Free {
                if let Some(slot) = index.get_mut(p) {
                    *slot = Some(free.len());
                }
                free.push(p);
            }
        }
        for r in roles {
            if let Role::Follows { of, .. } = r {
                if index.get(*of).copied().flatten().is_none() {
                    return invalid(format!("a point follows point {of}, which is not free"));
                }
            }
        }
        if free.len() > MAX_COORDINATES {
            return Err(SplineError::TooLarge(format!(
                "the start has {} free points; the most is {MAX_COORDINATES}: use fewer spans",
                free.len()
            )));
        }
        Ok(Unknowns { index, free })
    }

    /// Each free point's chart where one chart alone holds it, for `Normal::blocks` (module notes,
    /// The solve).
    pub(super) fn owners(&self, free: &[usize]) -> Vec<Option<usize>> {
        let n = self.ctrl.len();
        let mut holders: Vec<(usize, usize)> = vec![(usize::MAX, 0); n];
        for chart in 0..self.chart_count() {
            let mut here: BTreeSet<usize> = BTreeSet::new();
            here.extend(self.chart_points(chart).unwrap_or_default());
            for p in here {
                if let Some(h) = holders.get_mut(p) {
                    if h.1 == 0 {
                        h.0 = chart;
                    }
                    h.1 += 1;
                }
            }
        }
        free.iter()
            .map(|&p| holders.get(p).and_then(|&(c, k)| (k == 1).then_some(c)))
            .collect()
    }

    /// The energy's rows under `roles` (module notes, The energy): each `L p` as its coefficients
    /// on the unknowns (`index`, [`TSpline::unknowns`]) and its constant, in point order.
    pub(super) fn energy_rows(
        &self,
        roles: &[Role],
        index: &[Option<usize>],
    ) -> Vec<(BTreeMap<usize, f64>, Vec3)> {
        let neighbours = self.cage_neighbours();
        let frame = self.frame_vertices();
        let mut rows = Vec::new();
        for (p, around) in neighbours.iter().enumerate() {
            if frame.get(p).copied().unwrap_or(true) || around.is_empty() {
                continue;
            }
            let mut a: BTreeMap<usize, f64> = BTreeMap::new();
            let mut c = Vec3::ZERO;
            let mut term = |q: usize, w: f64| match roles.get(q) {
                Some(Role::Free) => {
                    if let Some(k) = index.get(q).copied().flatten() {
                        *a.entry(k).or_insert(0.0) += w;
                    }
                }
                Some(Role::Fixed(v)) => c += *v * w,
                Some(Role::Follows { base, coef, of }) => {
                    c += *base * w;
                    if let Some(k) = index.get(*of).copied().flatten() {
                        *a.entry(k).or_insert(0.0) += coef * w;
                    }
                }
                None => {}
            };
            let mean = 1.0 / around.len() as f64;
            for &q in around {
                term(q, mean);
            }
            term(p, -1.0);
            rows.push((a, c));
        }
        rows
    }

    /// The cage with its free points at `solved` (one column per coordinate, in the unknowns'
    /// order), its fixed points held and its following points set from theirs, weights 1.
    ///
    /// # Errors
    /// `Invalid` naming a point left without a finite place (a defect); the cage's own checks.
    pub(super) fn placed(
        &self,
        roles: &[Role],
        index: &[Option<usize>],
        solved: [&[f64]; 3],
    ) -> SplineResult<TSpline> {
        let [xs, ys, zs] = solved;
        let value =
            |k: usize| -> Option<Vec3> { Some(Vec3::new(*xs.get(k)?, *ys.get(k)?, *zs.get(k)?)) };
        let mut ctrl = Vec::new();
        for (p, r) in roles.iter().enumerate() {
            let x = match r {
                Role::Free => index.get(p).copied().flatten().and_then(value),
                Role::Fixed(v) => Some(*v),
                Role::Follows { base, coef, of } => index
                    .get(*of)
                    .copied()
                    .flatten()
                    .and_then(value)
                    .map(|x| *base + x * *coef),
            };
            let Some(x) = x.filter(|x| x.is_finite()) else {
                return invalid(format!(
                    "the start left point {p} without a finite place: a defect"
                ));
            };
            ctrl.push(HPoint::weighted(x, 1.0));
        }
        if self.atlas.is_none() {
            return TSpline::with_frames(self.mesh.clone(), self.degree, self.frames(), ctrl);
        }
        TSpline::from_charts(self.degree, &self.chart_defs(), self.joins(), ctrl)
    }

    /// The cage's energy `E` (module notes) at its points as they are.
    #[must_use]
    pub fn start_energy(&self) -> f64 {
        let points = self.points();
        let frame = self.frame_vertices();
        let mut sum = 0.0;
        for (p, around) in self.cage_neighbours().iter().enumerate() {
            if frame.get(p).copied().unwrap_or(true) || around.is_empty() {
                continue;
            }
            let mean = around.iter().fold(Vec3::ZERO, |s, &q| {
                s + points.get(q).copied().unwrap_or(Vec3::ZERO)
            }) * (1.0 / around.len() as f64);
            let l = mean - points.get(p).copied().unwrap_or(Vec3::ZERO);
            sum += l.len2();
        }
        sum
    }

    /// Refused unless every weight is 1 (module notes, Refusals).
    pub(super) fn weights_one(&self) -> SplineResult<()> {
        if self.ctrl.iter().any(|h| h.w != 1.0) {
            return Err(SplineError::Unsupported(
                "a fill's start for a cage with weights other than 1".into(),
            ));
        }
        Ok(())
    }
}

fn defect(e: crate::ordered_solve::LinearSolveFailure) -> SplineError {
    SplineError::Invalid(format!(
        "the start's normal equations failed ({e}), which their positive definiteness rules out: a defect"
    ))
}

/// The offsets the feature saves: `absolute − start` for each free point in point
/// order.
///
/// # Errors
/// `Invalid` for counts that differ.
pub fn offsets(start: &[Vec3], absolute: &[Vec3], roles: &[Role]) -> SplineResult<Vec<Vec3>> {
    if start.len() != roles.len() || absolute.len() != roles.len() {
        return invalid("a start, a cage and roles of different counts");
    }
    Ok(roles
        .iter()
        .zip(start.iter().zip(absolute))
        .filter(|(r, _)| **r == Role::Free)
        .map(|(_, (&s, &a))| a - s)
        .collect())
}

/// The cage rebuilt from its start and saved offsets: each free point `start +
/// offset`, the others the start's.
///
/// # Errors
/// `Invalid` naming the counts where the offsets are not one per free point.
pub fn rebuilt(start: &[Vec3], offsets: &[Vec3], roles: &[Role]) -> SplineResult<Vec<Vec3>> {
    let free = roles.iter().filter(|r| **r == Role::Free).count();
    if start.len() != roles.len() || offsets.len() != free {
        return invalid(format!(
            "{} saved offsets for {free} free points of the start",
            offsets.len()
        ));
    }
    let mut next = offsets.iter();
    Ok(roles
        .iter()
        .zip(start)
        .map(|(r, &s)| match r {
            Role::Free => s + next.next().copied().unwrap_or(Vec3::ZERO),
            _ => s,
        })
        .collect())
}
