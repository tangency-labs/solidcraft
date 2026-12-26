//! Replace's correspondence and fit: ψ, a T-spline over
//! the filled sheet's atlas mapping it into the old face's (u, v), and the fit of the free cage
//! points to the old face at stations.
//!
//! # ψ
//!
//! The same atlas, its cage in (u, v) (each point `(u, v, 0)`). The caller builds it with the
//! start's own steps (`start` module, pass 1): the layout's cage placed on the loops' points in
//! (u, v) (`FillPlan::cage`, affine in its places), each run's edge row fitted at G0 to the loops'
//! pcurves at the run's stations (`fit_sides_on`), and at each kink the first inner point
//! `c_ψ + λ_v b_ψ`, `b_ψ = J⁺ b` (the kernel's `face_chart::tangent_preimage`, `J` the old face's
//! Jacobian there, `b` the 3D start's bisector, in the face's tangent plane) and `λ_v` copied from
//! the 3D start, not recomputed; then [`TSpline::start_solve`], which keeps `z = 0` exactly (every
//! fixed value has it, and the solve is coordinate by coordinate).
//!
//! **Planar exactness [D].** On a plane `S_old = o + A (u, v)`, `A` linear and injective: ψ's fixed
//! rows and kink points are `A⁻¹(start's − o)` (the G0 fit is linear in its data, the pcurves are
//! `A⁻¹(E − o)`, `A b_ψ = b`), and the free points solve the same coordinate-separable system,
//! whose solution operator commutes with `A⁻¹` and with translations (the Laplacian's weights sum
//! to 1). So `S_old ∘ ψ = start` to rounding, for any affine (u, v), and the fit
//! below has nothing to move.
//!
//! # The fit
//!
//! [`TSpline::fit_solve`]: minimise `(1/N) Σ_i |S(σ_i) − T_i|² + (μ/N) |L(P − P_start)|²` over the
//! free points, that is `Σ_i |S(σ_i) − T_i|² + μ |L(P − P_start)|²` (μ per station: the energy
//! weighs μ times one station; [`FIT_MU`] = 10⁻³, its argument there),
//! `T_i = S_old(ψ(σ_i))` evaluated by the kernel and
//! given as numbers, at the stations the caller keeps. The energy is the start's (`start` module),
//! on the displacement from the start, so where the start already fits nothing pulls it away; the
//! locked and following points take the same roles as in the start's solve. `S(σ)` is linear in
//! the points, weights 1: each station's row is the surface's basis there ([`Rows`]): a chart's
//! blending functions read on its extended chart, each copy vertex counted to its sheet-wide point,
//! over their sum; in a star square, the star face's tensor basis times each coefficient's share of
//! every cage point (the star module's `weight_values` of the point alone: every stage of Fan and
//! Peters' construction is linear and applied componentwise), over the face's weights. One
//! symmetric positive definite solve (`Normal::blocks`, one factorisation, three right-hand sides):
//! `μ > 0` and the energy term alone is positive definite (the `start` module's certificate),
//! whatever stations are left out.
//!
//! # Stations
//!
//! [`TSpline::fit_stations`]: each cage square's middle, and each square corner strictly inside its
//! chart's domain (an anchor's place, its Greville point on the layout's uniform knots).
//! [`TSpline::check_stations`]: each square's middle. The caller leaves out a station whose ψ folds
//! ([`TSpline::psi_at`]: ψ's Jacobian determinant not shown positive above the rounding of its two
//! products) or whose ψ(σ) the kernel's exact point-in-face test does not hold.
//!
//! # Report
//!
//! [`FitMeasure::of`]: the worst and mean of the distances the caller measured from the sheet to
//! the old face (the kernel's foot of each check station's point on the face's surface). Not the
//! fit's own residual `|S(σ) − T|`: the attachment refits the sheet's corners after the fit, which
//! slides points within the surface (a plane stays the plane), so the residual would report a
//! reparametrisation as a distance.
//!
//! # Refusals
//!
//! None for valid input. A cage with weights other than 1 (`Unsupported`), a station off its chart
//! or the cage (`Invalid`), more shared points than `MAX_SHARED_UNKNOWNS` (`TooLarge`, naming it).
//!
//! # Work
//!
//! The rows: per station one pass over its chart's extended blending functions, or a star face's
//! 64 coefficients times the points round the star squares; Fan and Peters' construction run once
//! per such point. The fit: one factorisation, three right-hand sides.
//!
//! Not upstream. Deviations: an anchor's station is its own knot point, its Greville point only on
//! uniform knots (a split square's anchors are near theirs); ψ's Jacobian is read from the
//! T-spline's evaluated derivatives, whose own rounding is not counted, only the determinant's.

use std::collections::{BTreeMap, BTreeSet};

use super::atlas::{Atlas, STAND_IN};
use super::star::weight_values;
use super::start::Role;
use super::{grid_domain, sides_in, SplineError, SplineResult, TSpline};
use crate::basis::{local_basis, Side as Limit};
use crate::ordered_solve::{LinearSolveFailure, Normal};
use cad_geom::bezier::HPoint;
use cad_values::Vec3;

/// The fit's energy weight μ (module notes, The fit): dimensionless, against one station's weight
/// [G]. The objective is `Σ_i |S(σ_i) − T_i|² + μ Σ_p |(L D)_p|²`, `D` the displacement from the
/// start.
///
/// **What it trades.** The energy settles the displacement where no station constrains it (points
/// whose squares hold no station kept: off the face, or where ψ folds), and there its minimiser
/// does not depend on μ's size; μ > 0 keeps the solve positive definite (the `start` module's
/// certificate). Everywhere else it biases the fit. A displacement mode `d` is damped by about
/// `μ |L d|² / Σ_i |S_d(σ_i)|²`: with `|L| ≤ 2` (mean weights) the numerator is at most `4 μ |d|²`,
/// and a cubic point's basis summed over the stations of its own squares (four middles and the
/// corners between) is about 0.2 of `|d|²` and more; so the roughest mode, a point against its
/// neighbours, is damped by at most `20 μ`, and the smooth displacements a fit needs (`|L d| ≪
/// |d|`) by far less.
///
/// **At 10× either way.** At 10⁻² the roughest modes lose up to 20% of what the stations ask:
/// visible as a fit that stays short of a bump the face has over one cage square. At 10⁻⁴ the
/// bias is 0.2%, but the matrix's condition grows like `1/(μ λ_min(LᵀL))`, `λ_min` about `(π/n)⁴`
/// on `n` spans (1.5 · 10⁻³ at 16): about 7 · 10⁶, which still leaves 10⁻⁹ of relative accuracy,
/// so 10⁻⁴ is the safe lower end, and 10⁻³ keeps a factor 10 from it at a bias of at most 2%.
pub const FIT_MU: f64 = 1e-3;

/// A place on the sheet: a chart and its own parameters `(s, t)` there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Station {
    /// The chart.
    pub chart: usize,
    /// Its parameters in the chart.
    pub at: [f64; 2],
}

/// What the fit's report measures (module notes, Report), in the model's units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FitMeasure {
    /// The largest distance at a station.
    pub worst: f64,
    /// The mean distance over the stations.
    pub mean: f64,
    /// The stations measured.
    pub stations: usize,
}

impl FitMeasure {
    /// The worst and mean of `distances` (module notes, Report); zeros for none.
    #[must_use]
    pub fn of(distances: &[f64]) -> FitMeasure {
        let worst = distances.iter().fold(0.0f64, |w, &d| w.max(d));
        let sum: f64 = distances.iter().sum();
        let mean = if distances.is_empty() {
            0.0
        } else {
            sum / distances.len() as f64
        };
        FitMeasure {
            worst,
            mean,
            stations: distances.len(),
        }
    }
}

fn invalid<T>(msg: impl Into<String>) -> SplineResult<T> {
    Err(SplineError::Invalid(msg.into()))
}

fn lost() -> SplineError {
    SplineError::Invalid("a star square without its face or corners: a defect".into())
}

fn fit_err(e: LinearSolveFailure) -> SplineError {
    match e {
        LinearSolveFailure::SharedLimit { given } => SplineError::TooLarge(format!(
            "the fit couples {given} points across the sheet's charts; the most is 4000: use fewer spans"
        )),
        other => SplineError::Invalid(format!(
            "the fit's normal equations failed ({other}), which their positive definiteness rules out: a defect"
        )),
    }
}

/// The star square of `atlas` holding `(s, t)` of chart `chart` (its domain `domain`), by the
/// rule its evaluation reads it with: a square holds its low sides, and its high ones where they
/// are the domain's.
fn star_square(
    atlas: &Atlas,
    chart: usize,
    domain: [[f64; 2]; 2],
    s: f64,
    t: f64,
) -> Option<usize> {
    let inside = |x: f64, lo: f64, hi: f64, top: f64| lo <= x && (x < hi || (x == hi && hi == top));
    let [[_, ds1], [_, dt1]] = domain;
    atlas.star.squares.iter().position(|q| {
        let [[s0, s1], [t0, t1]] = q.rect;
        q.chart == chart && inside(s, s0, s1, ds1) && inside(t, t0, t1, dt1)
    })
}

/// Each point's share of a homogeneous sum, with its derivatives along s and t.
type Shares = BTreeMap<usize, [f64; 3]>;

/// The surface's rows at stations (module notes, The fit): `S(σ) = Σ_k R_k(σ) P_k` for a cage of
/// weights 1.
pub(super) struct Rows<'a> {
    cage: &'a TSpline,
    /// Each cage point round the star squares, with its share of every star face's coefficients
    /// (face by face, `a · 8 + b` for coefficient `(a, b)`, `a` along u).
    star: Vec<(usize, Vec<f64>)>,
}

impl<'a> Rows<'a> {
    pub(super) fn new(cage: &'a TSpline) -> SplineResult<Rows<'a>> {
        cage.weights_one()?;
        let mut star = Vec::new();
        if let Some(net) = cage.fp_net()? {
            let mut probed: BTreeSet<usize> = BTreeSet::new();
            for v in &net.vertices {
                probed.insert(v.centre);
                probed.extend(v.spokes.iter().copied());
                probed.extend(v.faces.iter().copied());
            }
            for p in probed {
                let mut w = vec![0.0; net.points.len()];
                let Some(slot) = w.get_mut(p) else {
                    return invalid("a star ring names no cage point: a defect");
                };
                *slot = 1.0;
                star.push((p, weight_values(&net, &w)?));
            }
        }
        Ok(Rows { cage, star })
    }

    /// The row at `st`: each point with a share, in point order.
    fn row(&self, st: Station) -> SplineResult<Vec<(usize, f64)>> {
        let (num, [den, ..]) = self.shares(st, 0)?;
        Ok(num.into_iter().map(|(k, [v, ..])| (k, v / den)).collect())
    }

    /// The rows of `S_s` and `S_t` at `st`: each point's part in both, in point order.
    pub(super) fn partials(&self, st: Station) -> SplineResult<Vec<(usize, [f64; 2])>> {
        let (num, [den, ds, dt]) = self.shares(st, 1)?;
        let part = |v: f64, d: f64, dden: f64| (d - v * (dden / den)) / den;
        Ok(num
            .into_iter()
            .map(|(k, [v, vs, vt])| (k, [part(v, vs, ds), part(v, vt, dt)]))
            .collect())
    }

    /// Each point's share of the homogeneous sums at `st` and the shares' sums, each with its
    /// derivatives along s and t (zero at `n = 0`).
    fn shares(&self, st: Station, n: usize) -> SplineResult<(Shares, [f64; 3])> {
        let [s, t] = st.at;
        let cage = self.cage;
        let mut num = Shares::new();
        let mut den = [0.0; 3];
        match cage.atlas.as_deref() {
            None => {
                if st.chart != 0 {
                    return invalid(format!("no chart {}", st.chart));
                }
                let sides = cage.sides(s, t)?;
                for (k, (b, c)) in cage.blends.iter().zip(&cage.ctrl).enumerate() {
                    let v = TSpline::blend_at(b, s, t, sides, n).map(|x| x * c.w);
                    if v != [0.0; 3] {
                        add(num.entry(k).or_default(), v);
                        add(&mut den, v);
                    }
                }
            }
            Some(atlas) => {
                let (mesh, ext) = atlas.chart(st.chart)?;
                let domain = grid_domain(&mesh.grid);
                let sides = sides_in(domain, s, t)?;
                if let Some(q) = star_square(atlas, st.chart, domain, s, t) {
                    self.star_row(atlas, q, [s, t], n, &mut num, &mut den)?;
                } else {
                    for ((b, &g), c) in ext
                        .spline
                        .blends
                        .iter()
                        .zip(&ext.global)
                        .zip(&ext.spline.ctrl)
                    {
                        let v = TSpline::blend_at(b, s, t, sides, n).map(|x| x * c.w);
                        if v == [0.0; 3] {
                            continue;
                        }
                        if g == STAND_IN {
                            return invalid(format!(
                                "a stand-in shapes chart {}'s surface at ({s}, {t}), outside its star squares: a defect",
                                st.chart
                            ));
                        }
                        add(num.entry(g).or_default(), v);
                        add(&mut den, v);
                    }
                }
            }
        }
        if den[0].is_nan() || den[0] <= 0.0 {
            return invalid(format!(
                "the blending functions vanish at ({s}, {t}) of chart {}",
                st.chart
            ));
        }
        Ok((num, den))
    }

    /// Star square `q`'s share of each point at `(s, t)`, added to `num`, and its weight to `den`
    /// (module notes, The fit): the face read at `u = 9 ((s − s₀)/d_s)`, `v = 9 ((t − t₀)/d_t)`, as
    /// its evaluation reads it; its derivatives with them for `n = 1`.
    fn star_row(
        &self,
        atlas: &Atlas,
        q: usize,
        [s, t]: [f64; 2],
        n: usize,
        num: &mut Shares,
        den: &mut [f64; 3],
    ) -> SplineResult<()> {
        let square = atlas.star.squares.get(q).ok_or_else(lost)?;
        let face = atlas.star.faces.get(q).ok_or_else(lost)?;
        let [[s0, s1], [t0, t1]] = square.rect;
        // the fraction first, and the side read off the face's own place, as its evaluation does
        let (u, v) = (9.0 * ((s - s0) / (s1 - s0)), 9.0 * ((t - t0) / (t1 - t0)));
        let side = |x: f64| if x >= 9.0 { Limit::Left } else { Limit::Right };
        let (su, sv) = (side(u), side(v));
        let [pu, pv] = face.degree;
        let [ku, kv] = &face.knots;
        let nu = ku.len().saturating_sub(pu + 1);
        let basis = |knots: &[f64], x: f64, side: Limit, per: f64| {
            let b = local_basis(knots, x, side, n);
            let at = |k: usize| b.get(k).copied().unwrap_or(0.0);
            (at(0), at(1) * per)
        };
        for (k, c) in face.ctrl.iter().enumerate() {
            let (Some(i), Some(j)) = (k.checked_rem(nu), k.checked_div(nu)) else {
                continue;
            };
            let (Some(a), Some(b)) = (ku.get(i..i + pu + 2), kv.get(j..j + pv + 2)) else {
                continue;
            };
            let (a0, a1) = basis(a, u, su, 9.0 / (s1 - s0));
            let (b0, b1) = basis(b, v, sv, 9.0 / (t1 - t0));
            let r = [a0 * b0, a1 * b0, a0 * b1];
            if r == [0.0; 3] {
                continue;
            }
            add(den, r.map(|x| x * c.w));
            if atlas.star.cubic {
                let at = q * 64 + i * 8 + j;
                for (p, shares) in &self.star {
                    let x = *shares.get(at).ok_or_else(lost)?;
                    if x != 0.0 {
                        add(num.entry(*p).or_default(), r.map(|y| y * x));
                    }
                }
            } else {
                // a linear face's coefficients are its square's corners 0–3 at (0, 0), (9, 0),
                // (9, 9), (0, 9)
                let corner = match (i, j) {
                    (0, 0) => 0,
                    (1, 0) => 1,
                    (1, 1) => 2,
                    _ => 3,
                };
                let p = *square.corners.get(corner).ok_or_else(lost)?;
                add(num.entry(p).or_default(), r.map(|x| x * c.w));
            }
        }
        Ok(())
    }
}

/// `b` added to `a`, term by term.
fn add(a: &mut [f64; 3], b: [f64; 3]) {
    for (x, y) in a.iter_mut().zip(b) {
        *x += y;
    }
}

/// Whether a face's loop winds round a period of its surface: `ends` each of its uses' pcurve
/// points in loop order, `[start, end]` along the loop, and `domain` the face's
/// `[[u₀, u₁], [v₀, v₁]]`. The steps along the pcurves sum to minus the gaps between them at the
/// loop's vertices: rounding for a loop closed in (u, v), the period for a loop round it, which the
/// face's domain spans whole. So the loop winds when the sum exceeds half the domain's width in u
/// or in v: the threshold half-way between the two cases. Replace refuses such a face (its ψ would
/// need the period's shift across the ring's closing join, not built).
#[must_use]
pub fn loop_winds(ends: &[[[f64; 2]; 2]], domain: [[f64; 2]; 2]) -> bool {
    let (mut du, mut dv) = (0.0f64, 0.0f64);
    for [a, b] in ends {
        du += b[0] - a[0];
        dv += b[1] - a[1];
    }
    let [[u0, u1], [v0, v1]] = domain;
    du.abs() > 0.5 * (u1 - u0) || dv.abs() > 0.5 * (v1 - v0)
}

impl TSpline {
    /// The fit's stations (module notes, Stations): each cage square's middle, and each square
    /// corner strictly inside its chart's domain, once, chart by chart.
    ///
    /// # Errors
    /// `Invalid` for a chart the cage lacks (a defect).
    pub fn fit_stations(&self) -> SplineResult<Vec<Station>> {
        self.stations(true)
    }

    /// The report's stations (module notes, Stations): each cage square's middle.
    ///
    /// # Errors
    /// As [`TSpline::fit_stations`].
    pub fn check_stations(&self) -> SplineResult<Vec<Station>> {
        self.stations(false)
    }

    fn stations(&self, corners: bool) -> SplineResult<Vec<Station>> {
        let mut out = Vec::new();
        let mut seen: BTreeSet<(usize, u64, u64)> = BTreeSet::new();
        for chart in 0..self.chart_count() {
            let mesh = self
                .chart_mesh(chart)
                .ok_or_else(|| SplineError::Invalid(format!("no chart {chart}")))?;
            let (ks, kt) = (mesh.s_knots(), mesh.t_knots());
            let [ds, dt] = grid_domain(&mesh.grid);
            let within = |s: f64, t: f64| ds[0] < s && s < ds[1] && dt[0] < t && t < dt[1];
            for f in mesh.faces() {
                let (Some(&s0), Some(&s1), Some(&t0), Some(&t1)) =
                    (ks.get(f.i0), ks.get(f.i1), kt.get(f.j0), kt.get(f.j1))
                else {
                    continue;
                };
                let (s, t) = ((s0 + s1) / 2.0, (t0 + t1) / 2.0);
                if s0 < s1 && t0 < t1 && within(s, t) {
                    out.push(Station { chart, at: [s, t] });
                }
                if !corners {
                    continue;
                }
                for (a, b) in [(s0, t0), (s1, t0), (s1, t1), (s0, t1)] {
                    if within(a, b) && seen.insert((chart, a.to_bits(), b.to_bits())) {
                        out.push(Station { chart, at: [a, b] });
                    }
                }
            }
        }
        Ok(out)
    }

    /// ψ on a plane, this cage being the start (module notes, Planar exactness): each point read in
    /// the plane's (u, v), `at` a point of the plane with its `uv` and `preimage` the step in (u, v)
    /// of a step in the plane (the kernel's `tangent_preimage` with the plane's partials).
    ///
    /// # Errors
    /// `Invalid` where `preimage` has none; the cage's own checks.
    pub fn psi_on_plane(
        &self,
        (at, [u, v]): (Vec3, [f64; 2]),
        preimage: &dyn Fn(Vec3) -> Option<[f64; 2]>,
    ) -> SplineResult<TSpline> {
        let mut ctrl = Vec::new();
        for p in self.points() {
            let Some([du, dv]) = preimage(p - at) else {
                return invalid("a plane whose parameters do not chart it");
            };
            ctrl.push(HPoint::weighted(Vec3::new(u + du, v + dv, 0.0), 1.0));
        }
        TSpline::from_charts(self.degree, &self.chart_defs(), self.joins(), ctrl)
    }

    /// ψ at `st` (module notes, ψ), this cage being ψ's: its `(u, v)`, or `None` where ψ folds
    /// there (its Jacobian determinant `ψ_s × ψ_t` not above the rounding of its two products,
    /// `γ₂ (|a| + |b|)`) or its point is not finite.
    ///
    /// # Errors
    /// The evaluation's, for a station off the cage.
    pub fn psi_at(&self, st: Station) -> SplineResult<Option<[f64; 2]>> {
        let [p, ds, dt] = self.derivs_in(st.chart, st.at[0], st.at[1])?;
        let (a, b) = (ds.x * dt.y, ds.y * dt.x);
        let u = f64::EPSILON / 2.0;
        let gamma = 2.0 * u / (1.0 - 2.0 * u);
        let bound = gamma * (a.abs() + b.abs());
        let det = a - b;
        Ok(
            (det.is_finite() && det > bound && p.x.is_finite() && p.y.is_finite())
                .then_some([p.x, p.y]),
        )
    }

    /// The fit (module notes, The fit) from this cage, the start solved under `roles`: its free
    /// points moved to minimise `Σ |S(σ_i) − T_i|² + μ |L(P − P_start)|²` over `targets`
    /// (each a station and its target `T_i`), the fixed points held and the following points set
    /// from theirs. With no target the start itself (to rounding).
    ///
    /// # Errors
    /// `Unsupported` for weights other than 1; `Invalid` for roles of the wrong count, a station
    /// off the cage, or a defect of the solve; `TooLarge` past the solver's sizes.
    pub fn fit_solve(&self, roles: &[Role], targets: &[(Station, Vec3)]) -> SplineResult<TSpline> {
        self.weights_one()?;
        let unknowns = self.unknowns(roles)?;
        let index = &unknowns.index;
        let mut normal = Normal::blocks(self.owners(&unknowns.free)).map_err(fit_err)?;
        let m = unknowns.free.len();
        let mut rhs = [vec![0.0; m], vec![0.0; m], vec![0.0; m]];
        // the energy on the displacement: its constants vanish
        for (a, _) in self.energy_rows(roles, index) {
            for (&k, &ak) in &a {
                for (&l, &al) in &a {
                    normal.add(k, l, FIT_MU * (ak * al));
                }
            }
        }
        let points = self.points();
        if !targets.is_empty() {
            let rows = Rows::new(self)?;
            for &(st, target) in targets {
                let mut g: BTreeMap<usize, f64> = BTreeMap::new();
                // the residual at the start, S_start(σ) − T, in the rows' own sum
                let mut r0 = Vec3::ZERO - target;
                for (k, r) in rows.row(st)? {
                    let p = points
                        .get(k)
                        .copied()
                        .ok_or_else(|| SplineError::Invalid(format!("no point {k}")))?;
                    r0 += p * r;
                    match roles.get(k) {
                        Some(Role::Free) => {
                            if let Some(x) = index.get(k).copied().flatten() {
                                *g.entry(x).or_insert(0.0) += r;
                            }
                        }
                        Some(Role::Follows { coef, of, .. }) => {
                            if let Some(x) = index.get(*of).copied().flatten() {
                                *g.entry(x).or_insert(0.0) += r * coef;
                            }
                        }
                        Some(Role::Fixed(_)) | None => {}
                    }
                }
                for (&k, &gk) in &g {
                    for (&l, &gl) in &g {
                        normal.add(k, l, gk * gl);
                    }
                    if let Some(x) = rhs[0].get_mut(k) {
                        *x -= gk * r0.x;
                    }
                    if let Some(x) = rhs[1].get_mut(k) {
                        *x -= gk * r0.y;
                    }
                    if let Some(x) = rhs[2].get_mut(k) {
                        *x -= gk * r0.z;
                    }
                }
            }
        }
        let solved = normal.solve_columns(&rhs).map_err(fit_err)?;
        let (Some(dx), Some(dy), Some(dz)) = (solved.first(), solved.get(1), solved.get(2)) else {
            return invalid("the fit's solve gave no coordinates: a defect");
        };
        // each free point at its start plus its displacement
        let mut moved = [Vec::new(), Vec::new(), Vec::new()];
        for (k, &p) in unknowns.free.iter().enumerate() {
            let (Some(x), Some(&ex), Some(&ey), Some(&ez)) =
                (points.get(p), dx.get(k), dy.get(k), dz.get(k))
            else {
                return invalid("the fit's solve gave too few coordinates: a defect");
            };
            moved[0].push(x.x + ex);
            moved[1].push(x.y + ey);
            moved[2].push(x.z + ez);
        }
        let [mx, my, mz] = &moved;
        self.placed(roles, index, [mx.as_slice(), my.as_slice(), mz.as_slice()])
    }
}
