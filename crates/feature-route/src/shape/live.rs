//! Continuation of cable spans between anchors under distributed weight.

use super::{Grid, Problem, Rigid3, Shape, ShapeAnchor, ShapeError, State, moved_anchors, moved_shape, solve_route};
use cad_geom::det::DetMath;
use cad_geom::elastica;
use cad_values::Vec3;
use solidcraft_math::Vec3Geom;

/// Settings for [`solve_live`]. A seed supplies tangents and closure forces. No solved
/// pose or factorization is cached across changes of frame or load.
#[derive(Clone, Copy, Debug)]
pub struct LiveOptions {
    /// Requested segments per span, at least four. Near-taut clamps may need extra cells.
    pub segments_per_span: usize,
    /// Limit per tied solve (one per trial split for a sliding eye).
    pub max_iterations: usize,
    /// Optional local frame, as for [`super::ShapeOptions`].
    pub frame: Option<Rigid3>,
    /// (EI / μg)^(1/3) in mm. None switches off weight.
    pub elastogravity_length_mm: Option<f64>,
    /// World direction of gravity. Magnitude is ignored. Defaults to -Z.
    pub gravity_world: Option<[f64; 3]>,
    /// Distance from neutral axis to the outer fibre, in mm.
    pub effective_radius_mm: f64,
    /// Minimum permitted bend radius, in mm.
    pub min_radius_mm: Option<f64>,
}

impl Default for LiveOptions {
    fn default() -> Self {
        Self {
            segments_per_span: 24,
            max_iterations: 80,
            frame: None,
            elastogravity_length_mm: None,
            gravity_world: None,
            effective_radius_mm: 0.0,
            min_radius_mm: None,
        }
    }
}

/// Measurements for the whole coupled solve.
#[derive(Clone, Copy, Debug)]
pub struct SolverStats {
    pub iterations: usize,
    /// Monotonic elapsed time on native targets. Unavailable on wasm.
    pub elapsed_us: Option<f64>,
}

/// Geometric strain bounds. On failure only chord and length data are
/// available. Curvature and fibre strain then have no measured value.
#[derive(Clone, Copy, Debug)]
pub struct SpanDiagnostics {
    pub slack_mm: f64,
    pub deficit_mm: f64,
    /// Undefined for zero material length.
    pub min_axial_strain: Option<f64>,
    pub kappa_max_per_mm: Option<f64>,
    pub min_bend_radius_mm: Option<f64>,
    pub max_bend_strain: Option<f64>,
    pub overstretch: bool,
    pub taut: bool,
    pub below_min_radius: bool,
    pub branch_loss: bool,
}

/// A converged pose. Shape energy is bending only, as for [`super::shape`].
#[derive(Clone, Debug)]
pub struct LiveShape {
    pub shape: Shape,
    pub spans: Vec<SpanDiagnostics>,
    pub stats: SolverStats,
}

/// Cause of a refused pose.
#[derive(Clone, Debug, PartialEq)]
pub enum LiveError {
    Invalid(&'static str),
    TooShort {
        first: usize,
        last: usize,
        deficit_mm: f64,
    },
    /// A taut span cannot satisfy this clamp.
    InfeasibleClamp {
        span: usize,
        anchor: usize,
    },
    /// The step budget ran out before equilibrium was certified.
    IterationLimit {
        iterations: usize,
    },
    /// A projection, factorization or line search failed.
    NumericalFailure {
        iterations: usize,
    },
    /// A negative-curvature equilibrium could not be left downhill.
    BranchLoss {
        iterations: usize,
    },
}

impl LiveError {
    pub(super) fn iterations(&self) -> usize {
        match *self {
            Self::IterationLimit { iterations } | Self::NumericalFailure { iterations } | Self::BranchLoss { iterations } => iterations,
            _ => 0,
        }
    }
}

impl From<ShapeError> for LiveError {
    fn from(e: ShapeError) -> Self {
        match e {
            ShapeError::Invalid(reason) => Self::Invalid(reason),
            ShapeError::Straightened { span, anchor } => Self::InfeasibleClamp { span, anchor },
            ShapeError::TooShort { first, last, deficit_mm } => Self::TooShort { first, last, deficit_mm },
            ShapeError::Unsettled { iterations, .. } => Self::NumericalFailure { iterations },
        }
    }
}

/// Scratch storage reused between poses. Closure forces travel with the
/// seed shape, so unrelated cables can safely share a workspace.
#[derive(Default)]
pub struct LiveWorkspace {
    band: elastica::Workspace,
    candidate: State,
    gradients: Vec<Vec<Vec3>>,
    residuals: Vec<Option<Vec3>>,
    steps: Vec<Vec<f64>>,
}

/// A refused pose never supplies a replacement shape.
#[derive(Clone, Debug)]
pub struct LiveFailure {
    pub error: LiveError,
    pub spans: Vec<SpanDiagnostics>,
    pub stats: SolverStats,
}

/// Solve a moving cable, seeding from the last successful world-space shape.
/// Each tied Newton iteration takes O(N) time and storage. Sliding eyes use
/// the route's scalar search over length splits outside those iterations.
///
/// # Errors
/// Returns the cause and length diagnostics if the pose cannot be solved.
pub fn solve_live(anchors: &[ShapeAnchor], lengths: &[f64], seed: Option<&Shape>, options: LiveOptions) -> Result<LiveShape, LiveFailure> {
    solve_live_with(&mut LiveWorkspace::default(), anchors, lengths, seed, options)
}

/// As [`solve_live`], retaining Newton storage between calls.
pub fn solve_live_with(
    ws: &mut LiveWorkspace,
    anchors: &[ShapeAnchor],
    lengths: &[f64],
    seed: Option<&Shape>,
    options: LiveOptions,
) -> Result<LiveShape, LiveFailure> {
    #[cfg(not(target_arch = "wasm32"))]
    let start = std::time::Instant::now();
    let stats = |iterations| SolverStats {
        iterations,
        #[cfg(not(target_arch = "wasm32"))]
        elapsed_us: Some(start.elapsed().as_secs_f64() * 1e6),
        #[cfg(target_arch = "wasm32")]
        elapsed_us: None,
    };
    match evaluate(ws, anchors, lengths, seed, options) {
        Ok(shape) => {
            let spans = diagnostics(anchors, lengths, Some(&shape), false, options);
            Ok(LiveShape { stats: stats(shape.iterations), shape, spans })
        }
        Err(error) => {
            let iterations = error.iterations();
            let spans = if matches!(error, LiveError::Invalid(_)) {
                Vec::new()
            } else {
                diagnostics(anchors, lengths, None, matches!(error, LiveError::BranchLoss { .. }), options)
            };
            Err(LiveFailure { error, spans, stats: stats(iterations) })
        }
    }
}

fn diagnostics(anchors: &[ShapeAnchor], lengths: &[f64], shape: Option<&Shape>, branch_loss: bool, options: LiveOptions) -> Vec<SpanDiagnostics> {
    let mut radii = vec![None::<f64>; lengths.len()];
    if let Some(sh) = shape {
        sh.visit_bends(|bend| {
            if bend.node == 0 {
                return;
            }
            let r = &mut radii[bend.span];
            *r = Some(r.map_or(bend.radius_mm, |old| old.min(bend.radius_mm)));
        });
    }
    // With a sliding eye only the combined length is known on failure.
    // Assign a common extension ratio, independent of the initial split.
    let mut assigned = lengths.to_vec();
    if shape.is_none() {
        let mut first = 0;
        for end in 1..anchors.len() {
            if end + 1 == anchors.len() || anchors[end].hold == super::Hold::Tied {
                if end > first + 1 {
                    let cut = lengths[first..end].iter().sum::<f64>();
                    let reach = anchors[first..=end].windows(2).map(|p| (p[1].point - p[0].point).len()).sum::<f64>();
                    for i in first..end {
                        assigned[i] =
                            if reach > 0.0 { cut * ((anchors[i + 1].point - anchors[i].point).len() / reach) } else { cut / (end - first) as f64 };
                    }
                }
                first = end;
            }
        }
    }
    anchors
        .windows(2)
        .zip(&assigned)
        .enumerate()
        .map(|(s, (a, &cut))| {
            let length = shape.map_or(cut, |sh| sh.spans[s].length_mm);
            let reach = (a[1].point - a[0].point).len();
            let slack_mm = length - reach;
            let taut = slack_mm.abs() <= elastica::taut_tol(length.max(reach));
            let deficit_mm = if taut { 0.0 } else { (-slack_mm).max(0.0) };
            let radius = radii[s];
            let kappa = shape.map(|_| radius.map_or(0.0, f64::recip));
            SpanDiagnostics {
                slack_mm,
                deficit_mm,
                taut,
                branch_loss,
                overstretch: deficit_mm > 0.0,
                min_axial_strain: (length > 0.0).then(|| deficit_mm / length).filter(|x| x.is_finite()),
                min_bend_radius_mm: radius,
                kappa_max_per_mm: kappa,
                max_bend_strain: kappa.map(|k| k * options.effective_radius_mm),
                below_min_radius: radius.zip(options.min_radius_mm).is_some_and(|(r, limit)| r < limit),
            }
        })
        .collect()
}

fn evaluate(
    ws: &mut LiveWorkspace,
    anchors: &[ShapeAnchor],
    lengths: &[f64],
    seed: Option<&Shape>,
    options: LiveOptions,
) -> Result<Shape, LiveError> {
    let gravity = Vec3::from(options.gravity_world.unwrap_or([0.0, 0.0, -1.0]));
    if !gravity.is_finite()
        || options.segments_per_span < 4
        || lengths.len().saturating_mul(options.segments_per_span) > super::MAX_SEGMENTS
        || lengths.iter().any(|&l| l < 0.0 || !l.is_finite())
        || !lengths.iter().sum::<f64>().is_finite()
        || !options.effective_radius_mm.is_finite()
        || options.effective_radius_mm < 0.0
        || options.min_radius_mm.is_some_and(|r| !r.is_finite() || r < 0.0)
    {
        return Err(LiveError::Invalid("invalid live resolution, load, length or radius"));
    }
    if let Some(frame) = options.frame.filter(|f| *f != Rigid3::IDENTITY) {
        let back = frame.inverse();
        let seed = seed.map(|sh| moved_shape(sh, &back));
        let local = LiveOptions { frame: None, gravity_world: Some(back.vector(gravity).into()), ..options };
        let solved = evaluate(ws, &moved_anchors(anchors, &back), lengths, seed.as_ref(), local)?;
        return Ok(moved_shape(&solved, &frame));
    }
    let load = match options.elastogravity_length_mm {
        None => Vec3::ZERO,
        Some(l) if l.is_finite() && l > 0.0 => elastica::direction(gravity).ok_or(LiveError::Invalid("gravity needs a direction"))? / (l * l * l),
        _ => return Err(LiveError::Invalid("elastogravity length must be finite and positive")),
    };
    if !load.is_finite() {
        return Err(LiveError::Invalid("gravity load out of range"));
    }
    let held = |ls: &[f64], from: Option<&Shape>| {
        let p = Problem::new(anchors, ls, from, Grid::Live(options, std::mem::take(&mut ws.steps)), None)?;
        let mut state = p.start(from);
        if p.chords.len() == 1 && !p.frozen[0] {
            elastica::align_sag(&mut state.t[0], &p.steps[0], p.chords[0], load, [p.fixed_start[0], p.fixed_end[0]]);
        }
        let result = p.drive(&mut state, options.max_iterations, load, ws).map(|n| p.shape(&state, n));
        ws.steps = p.steps;
        result
    };
    let objective = |sh: &Shape| sh.energy + sh.spans.iter().map(|s| elastica::polyline_potential(&s.points, anchors[0].point, load)).sum::<f64>();
    solve_route(anchors, lengths, seed, held, objective)
}

impl Problem {
    fn system<'a>(
        &'a self,
        st: &'a State,
        gradients: &'a [Vec<Vec3>],
        residuals: &'a [Option<Vec3>],
        spin: Option<Vec3>,
    ) -> elastica::System<'a, impl Fn(usize) -> Option<elastica::Span<'a>> + Copy + 'a> {
        elastica::System {
            count: st.t.len(),
            pairs: &self.pairs,
            spin,
            span: move |s: usize| {
                let t = st.t.get(s)?;
                Some(elastica::Span { t, h: &self.steps[s], load: &gradients[s], columns: &self.tangent_col[s], force: st.mu[s], miss: residuals[s] })
            },
        }
    }

    fn project_free(&self, st: &mut State) -> Option<()> {
        for (s, t) in st.t.iter_mut().enumerate() {
            if !self.frozen[s] {
                elastica::project_span(t, &self.steps[s], &self.tangent_col[s], self.chords[s], 1e-12 * self.lengths[s])?;
            }
        }
        Some(())
    }

    fn trial(&self, st: &State, dx: &[f64], alpha: f64, out: &mut State) -> Option<()> {
        if self.wall.is_some() {
            *out = self.project(self.moved(st, dx, alpha)?)?;
            return Some(());
        }
        for ((to, from), cols) in out.t.iter_mut().zip(&st.t).zip(&self.tangent_col) {
            for ((v, &t), col) in to.iter_mut().zip(from).zip(cols) {
                *v = match col {
                    Some(i) => elastica::retract(t, dx, *i, alpha)?,
                    None => t,
                };
            }
        }
        self.project_free(out)
    }

    /// One projected Newton driver. A wall adds nonlocal normal constraints
    /// and uses the dense system. Free closures stay in the banded front.
    pub(super) fn drive(&self, st: &mut State, limit: usize, load: Vec3, ws: &mut LiveWorkspace) -> Result<usize, LiveError> {
        if self.unknowns == 0 {
            return Ok(0);
        }
        let wall = self.wall.is_some();
        let LiveWorkspace { band, candidate, gradients, residuals, .. } = ws;
        let stiffness = self.stiffness();
        let spin = elastica::spin_axis(&self.chords, self.fixed_start.iter().chain(&self.fixed_end).flatten().copied(), load);
        band.prepare(self.unknowns / 2, st.t.len());
        candidate.t.clone_from(&st.t);
        residuals.resize(st.t.len(), None);
        gradients.resize_with(st.t.len(), Vec::new);
        for (g, h) in gradients.iter_mut().zip(&self.steps) {
            elastica::fill_gradient(g, h, load);
        }
        let energy = |x: &State| self.energy(x) + x.t.iter().zip(gradients.iter()).map(|(t, g)| elastica::potential(g, t)).sum::<f64>();
        if wall {
            if let Some(on) = self.project(st.clone()) {
                *st = on;
            }
        } else {
            self.project_free(st).ok_or(LiveError::NumericalFailure { iterations: 0 })?;
        }
        let mut damping = 0.0_f64;
        let mut escapes = 0;
        for iterations in 1..=limit {
            let numerical = LiveError::NumericalFailure { iterations };
            let current = energy(st);
            if !current.is_finite() {
                return Err(numerical);
            }
            let mut wall_step = None;
            if wall {
                let Some(raw) = self.wall_step(st, damping) else {
                    damping = (damping * 10.0).max(1e-9 * stiffness);
                    continue;
                };
                let (dx, lambda) = raw.split_at(self.unknowns);
                band.step.turns.copy_from_slice(dx);
                band.step.largest = dx.as_chunks::<2>().0.iter().map(|v| v[0].det_hypot(v[1])).fold(0.0_f64, f64::max);
                for (mu, row) in band.step.forces.iter_mut().zip(&self.closure_row) {
                    if let Some(r) = *row {
                        *mu = Vec3::new(lambda[r], lambda[r + 1], lambda[r + 2]);
                    }
                }
                wall_step = Some(raw);
            } else {
                for (s, r) in residuals.iter_mut().enumerate() {
                    *r = self.closure_row[s].map(|_| elastica::closure(&st.t[s], &self.steps[s], self.chords[s]));
                }
                let system = self.system(st, gradients, residuals, spin);
                let mut unstable = false;
                let mut solved = false;
                for _ in 0..20 {
                    if system.factor(band, damping, false).is_some() {
                        if band.step.stable {
                            solved = true;
                            break;
                        }
                        unstable |= damping == 0.0;
                    }
                    damping = (8.0 * damping).max(1e-10 * stiffness);
                }
                if !solved {
                    return Err(numerical);
                }
                if unstable && damping > 1e-8 * stiffness && band.step.largest < 1e-3 {
                    system.downhill(band, damping).ok_or(numerical)?;
                    // Inverse iteration gives a direction, not a sign.
                    let mut advanced = false;
                    for angle in [0.1, -0.1, 0.01, -0.01, 0.001, -0.001] {
                        if self.trial(st, &band.step.turns, angle / band.step.largest, candidate).is_some() && energy(candidate) < current {
                            std::mem::swap(&mut st.t, &mut candidate.t);
                            advanced = true;
                            break;
                        }
                    }
                    if !advanced || escapes >= 6 {
                        return Err(LiveError::BranchLoss { iterations });
                    }
                    escapes += 1;
                    damping = 0.0;
                    continue;
                }
                if band.step.largest < 1e-9 && damping == 0.0 {
                    let settled = |old: &[Vec3], new: &[Vec3]| {
                        old.iter().zip(new).all(|(&a, &b)| (a - b).len() <= 1e-8 * (b.len() + 1.0 / (self.scale * self.scale)))
                    };
                    if iterations > 1 && settled(&st.mu, &band.step.forces) && band.step.imbalance <= 1e-9 * stiffness {
                        st.mu.copy_from_slice(&band.step.forces);
                        // Certify the actual returned multipliers, including
                        // the normal curvature term they add to the Hessian.
                        if self.system(st, gradients, residuals, spin).factor(band, 0.0, false).is_some()
                            && band.step.stable
                            && band.step.imbalance <= 1e-9 * stiffness
                            && settled(&st.mu, &band.step.forces)
                            && band.step.largest < 1e-9
                        {
                            return Ok(iterations);
                        }
                        continue;
                    }
                }
            }
            let step = &band.step;
            let lambda = wall_step.as_ref().map(|raw| &raw[self.unknowns..]);
            // Near full extension the work of the closure forces can exceed
            // roundoff in energy, even at the projection tolerance.
            let lagrangian = |x: &State| {
                energy(x)
                    + if let Some(l) = lambda {
                        self.residual(x).iter().zip(l).map(|(c, f)| c * f).sum::<f64>()
                    } else {
                        x.t.iter().enumerate().map(|(s, t)| elastica::work(t, &self.steps[s], self.chords[s], step.forces[s])).sum()
                    }
            };
            let at = (step.largest < 1e-3).then(|| lagrangian(st));
            let alpha = (0.5 / step.largest).min(1.0);
            let mut fraction = alpha;
            let mut accepted = false;
            for _ in 0..30 {
                if self.trial(st, &step.turns, fraction, candidate).is_some()
                    && (energy(candidate) <= current + 1e-13 * (current.abs() + 1.0)
                        || at.is_some_and(|a| lagrangian(candidate) <= a + 1e-13 * (a.abs() + 1.0)))
                {
                    accepted = true;
                    break;
                }
                fraction *= 0.5;
            }
            if !accepted {
                damping = (damping * 10.0).max(1e-6 * stiffness);
                if damping > 1e8 * stiffness {
                    return Err(numerical);
                }
                continue;
            }
            std::mem::swap(&mut st.t, &mut candidate.t);
            st.mu.copy_from_slice(&step.forces);
            if let Some(l) = lambda {
                st.reaction.copy_from_slice(&l[self.closure_count()..]);
                if fraction == 1.0
                    && step.largest < 1e-10
                    && self.residual(st).iter().all(|v| v.abs() < 1e-9 * self.scale)
                    && self.stationary(st, l, stiffness)
                {
                    if let Some(away) = self.downhill(st, stiffness) {
                        if escapes >= 6 {
                            return Err(LiveError::BranchLoss { iterations });
                        }
                        escapes += 1;
                        super::continue_from(self, st, &away);
                        damping = 0.0;
                        continue;
                    }
                    return Ok(iterations);
                }
            }
            damping = if fraction < 0.1 * alpha {
                (damping * 4.0).max(1e-4 * stiffness)
            } else if !wall && fraction == 1.0 {
                0.0
            } else {
                damping * 0.25
            };
            if damping < 1e-14 * stiffness {
                damping = 0.0;
            }
        }
        Err(LiveError::IterationLimit { iterations: limit })
    }
}
