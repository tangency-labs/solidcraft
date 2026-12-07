//! Interference (`inspect.interference`): the pairs of bodies that share volume, and how much.
//!
//! Pairs are pruned before anything exact runs. Their exact boxes first (sort and sweep), then
//! their exact contact: bodies whose boundaries stay apart and neither encloses the other are
//! clear without a boolean. The pairs left are intersected exactly and measured, in parallel on
//! desktop (one after another in the browser), the slowest first, under a time budget: pairs not
//! finished when it runs out are listed as not checked rather than holding the call. The shared
//! part is measured as `solidcraft_kernel::measure` measures it (its mass properties alone).

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use serde_json::Value;
use solidcraft_geom::Aabb3;
use solidcraft_kernel::Body;
use solidcraft_kernel::profile::KernelTimes;

use crate::params::{bad, num, string_list};
use crate::schema::clearance::{Overlap, OverlapBounds, Unchecked};
use crate::schema::interference::{InterferenceResult, PairTime, PlacedOverlap, PlacedUnchecked};
use crate::{Result, Session};

/// Most pairs with overlapping bounding boxes one call intersects.
pub(crate) const MAX_INTERFERENCE_PAIRS: usize = 20_000;
/// The time budget when the call gives none (s): under the 300 s an MCP client waits for a tool.
pub(crate) const DEFAULT_BUDGET_S: f64 = 240.0;
/// The longest time budget a call may ask for (s).
const MAX_BUDGET_S: f64 = 86_400.0;
/// Why a mesh body is listed under `unchecked` (here and in `inspect.clearance`).
pub(super) const MESH_NOT_CHECKED: &str = "mesh body: not checked";
/// Why a pair with an open body (surface body, open shell) is listed under `unchecked` (here and
/// in `inspect.clearance`): no volume is enclosed, so no overlap volume can be measured.
pub(super) const OPEN_BODY_NOT_CHECKED: &str =
    "open body: not checked (a surface or open shell encloses no volume, so an overlap cannot be measured)";
/// Most pairs listed under `slowest`.
const SLOWEST: usize = 8;

/// Per-body cached `(volume, bbox)` from [`solidcraft_kernel::measure_mass`], indexed by body
/// index so bodies participating in multiple overlapping pairs are measured at most once.
pub(crate) type MassSlot = OnceLock<Option<(f64, Aabb3)>>;

/// One pair to intersect exactly: the bodies (cheap clones sharing the solids) and their names.
struct Job {
    pair: usize,
    a_idx: usize,
    b_idx: usize,
    a: Body,
    b: Body,
    names: (String, String),
    /// Faces of one times faces of the other: the slowest pairs start first.
    cost: usize,
    /// The size a shared volume is measured against: the first body's, or the smaller one's
    /// when one is an envelope, so a large envelope does not pass a small overlap as clear.
    size: f64,
    /// One of the pair is an envelope: a shared volume too small to count is listed as not
    /// checked rather than cleared, as the parts inside may be smaller than the size it allows.
    envelope: bool,
}

/// What an exact check of one pair came to.
enum Outcome {
    Hit(Overlap),
    Clear,
    Unchecked(String),
}

/// One pair's answer and where its time went.
struct Done {
    outcome: Outcome,
    ms: f64,
    kernel: KernelTimes,
}

pub(super) fn interference(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.interference";
    let started = web_time::Instant::now();
    let budget_s = match p.get("budget_s") {
        None | Some(Value::Null) => DEFAULT_BUDGET_S,
        Some(_) => match num(p, "budget_s") {
            Some(v) if v > 0.0 && v <= MAX_BUDGET_S => v,
            _ => return Err(bad(cmd, format!("`budget_s` must be a number of seconds above 0, at most {MAX_BUDGET_S}"))),
        },
    };
    let budget = std::time::Duration::from_secs_f64(budget_s);
    let want = string_list(cmd, p, "bodies")?;
    // `against`, as in inspect.clearance: only pairs with one body in `bodies` and the other
    // here. Absent or `null`: every pair of `bodies`. An empty list pairs nothing.
    let against = if p.get("against").is_none_or(Value::is_null) { None } else { Some(string_list(cmd, p, "against")?) };
    let skip = super::clearance::read_skip_within(p, cmd)?;
    let use_envelopes = super::envelopes::use_envelopes(p, cmd)?;
    let ignore_engaged = super::thread_engagement::ignore_requested(p, cmd)?;
    let st = s.world_state()?;
    // A name that is no body is refused, as inspect.clearance refuses it. Dropped, a misspelled
    // body was never checked and the answer read as no interference (#9740).
    if let Some(n) = want.iter().chain(against.iter().flatten()).find(|n| st.body(n).is_none()) {
        return Err(bad(cmd, super::no_body(n, st.bodies.iter().map(|b| b.name.as_str()))));
    }
    // Component envelopes are left out unless named; with `envelopes`, each stands in for the
    // bodies inside it, a body named inside one meaning it.
    let envelopes = super::envelopes::Envelopes::of(s, &st);
    let stand = |names: Vec<String>| -> Vec<String> {
        if use_envelopes { names.iter().map(|n| envelopes.standing_in(n).to_string()).collect() } else { names }
    };
    let want: Vec<String> = stand(want);
    let against: Option<Vec<String>> = against.map(stand);
    let in_against = |name: &String| against.as_ref().is_some_and(|a| a.contains(name));
    // Without `bodies`, every body but those in `against`; a body named in both is in both.
    let is_subject = |name: &String| {
        if want.is_empty() { envelopes.by_default(name, use_envelopes) && !in_against(name) } else { want.contains(name) }
    };
    let taken = |name: &String| is_subject(name) || in_against(name);
    let (meshes_left, bodies): (Vec<&solidcraft_doc::ModelBody>, Vec<&solidcraft_doc::ModelBody>) =
        st.bodies.iter().filter(|b| taken(&b.name)).partition(|b| b.body.is_mesh());
    // Each body's roles, for `against`.
    let roles: Vec<(bool, bool)> = bodies.iter().map(|b| (is_subject(&b.name), in_against(&b.name))).collect();

    // Prune by bounding boxes first (sort and sweep), so the cost follows the pairs that can
    // touch rather than the square of the body count.
    let body_box = |b: &&solidcraft_doc::ModelBody| b.body.exact_bounds().map(|bb| bb.inflated(2.0 * b.body.tolerance())).unwrap_or(Aabb3::EMPTY);
    let boxes: Vec<Aabb3> = if bodies.len() > 1 {
        solidcraft_kernel::map_on_threads(&bodies, 16, body_box).into_iter().map(|r| r.unwrap_or(Aabb3::EMPTY)).collect()
    } else {
        bodies.iter().map(body_box).collect()
    };
    // Where each body sits (#5963): its occurrence path, for `exclude_pairs` and the reply.
    let paths: HashMap<String, Vec<u64>> = s.doc.body_frames(&s.model.state()).into_iter().map(|(name, _, path, _)| (name, path)).collect();
    let path_of = |name: &str| paths.get(name).map_or(&[][..], Vec::as_slice);
    // `against` and `skip_within` as inspect.clearance applies them: with `against`, a pair has
    // one body in `bodies` and the other in `against` (a body in both pairs with either); each
    // unordered pair is listed once, never a body with itself. `skip_within` drops the pairs
    // inside one occurrence or one placed component. Neither given: every pair stays.
    let in_scope = |&(i, j): &(usize, usize)| {
        let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else { return true };
        let paired = against.is_none() || {
            let (ri, rj) = (roles.get(i).copied().unwrap_or_default(), roles.get(j).copied().unwrap_or_default());
            (ri.0 && rj.1) || (rj.0 && ri.1)
        };
        paired && super::clearance::skip_keeps_pair(skip, path_of(&a.name), path_of(&b.name))
    };
    // The cap counts only the pairs in scope.
    let (pairs, skipped) = super::joints::overlapping_pairs_where(&boxes, MAX_INTERFERENCE_PAIRS, |i, j| in_scope(&(i, j)));
    let excluded = excluded_pairs(s, p, &st, cmd)?;
    // With `envelopes`, a body named in a pair means the envelope standing in for it.
    let matches = |side: &Side, name: &str| match side {
        Side::Body(n) => n == name || (use_envelopes && envelopes.standing_in(n) == name),
        Side::Occurrence(o) => path_of(name).contains(o),
    };
    let left_out = |i: usize, j: usize| {
        let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else { return false };
        // An envelope around the other body is no finding.
        envelopes.encloses(&a.name, &b.name)
            || excluded.iter().any(|(x, y)| (matches(x, &a.name) && matches(y, &b.name)) || (matches(x, &b.name) && matches(y, &a.name)))
    };
    let before = pairs.len();
    let pairs: Vec<(usize, usize)> = pairs.into_iter().filter(|&(i, j)| !left_out(i, j)).collect();
    let pairs_excluded = before - pairs.len();
    let place = |name: &str| super::motion::part_place(&s.doc, path_of(name));
    let placed = |u: Unchecked| PlacedUnchecked { a_part: place(&u.a), b_part: u.b.as_deref().map(place), unchecked: u };

    // Then prune by contact: pairs whose boundaries stay apart and neither encloses the other
    // are clear without a boolean.
    let need_exact = solidcraft_kernel::map_with_local_pools(&pairs, usize::MAX, |&(i, j)| {
        let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else {
            return Ok(true);
        };
        if solidcraft_kernel::apart(&a.body, &b.body).unwrap_or(false) {
            return Ok(false);
        }
        a.body.meets(&b.body)
    });
    let mut jobs = Vec::new();
    let mut cleared = 0usize;
    // Pairs with an open body (a surface body, an open shell): the intersection of solids
    // measures a volume, which such a body does not enclose, so an empty result proves nothing.
    let mut open_pairs: Vec<(String, String)> = Vec::new();
    for (k, (&(i, j), exact)) in pairs.iter().zip(need_exact).enumerate() {
        let (Some(a), Some(b)) = (bodies.get(i), bodies.get(j)) else { continue };
        if a.is_surface() || b.is_surface() {
            // Only a pair the exact contact test says does not meet (no triangle contact, no
            // containment either way) is clear.
            if matches!(exact, Ok(false)) {
                cleared += 1;
            } else {
                open_pairs.push((a.name.clone(), b.name.clone()));
            }
            continue;
        }
        if !exact.unwrap_or(true) {
            cleared += 1;
            continue;
        }
        let envelope = envelopes.is_envelope(&a.name) || envelopes.is_envelope(&b.name);
        jobs.push(Job {
            pair: k,
            a_idx: i,
            b_idx: j,
            a: a.body.clone(),
            b: b.body.clone(),
            names: (a.name.clone(), b.name.clone()),
            cost: a.body.face_count().saturating_mul(b.body.face_count()),
            size: if envelope { a.body.size().min(b.body.size()) } else { a.body.size() },
            envelope,
        });
    }
    let intersected = jobs.len();
    jobs.sort_by(|x, y| y.cost.cmp(&x.cost).then(x.pair.cmp(&y.pair)));

    let masses: Arc<[MassSlot]> = (0..bodies.len()).map(|_| OnceLock::new()).collect();
    let left = budget.saturating_sub(started.elapsed());
    let waited = web_time::Instant::now();
    let (done, threads) = run_jobs(jobs, masses, left);
    let waited_ms = waited.elapsed().as_secs_f64() * 1000.0;

    // Mesh bodies are not intersected: say so, rather than let `count: 0` read as "no overlap".
    let mut unchecked: Vec<PlacedUnchecked> = meshes_left
        .iter()
        .map(|b| placed(Unchecked { a: b.name.clone(), b: None, reason: MESH_NOT_CHECKED.to_string(), distance_mm: None, exact: None }))
        .collect();
    for (a, b) in open_pairs {
        unchecked.push(placed(Unchecked { a, b: Some(b), reason: OPEN_BODY_NOT_CHECKED.to_string(), distance_mm: None, exact: None }));
    }
    let (mut hits, mut timed) = (Vec::new(), Vec::new());
    let (mut not_checked, mut boolean_ms, mut tessellate_ms) = (0usize, 0.0, 0.0);
    for ((a, b), d) in done {
        let Some(d) = d else {
            not_checked += 1;
            unchecked.push(placed(Unchecked {
                a,
                b: Some(b),
                reason: format!("not checked: the time budget of {budget_s} s ran out (budget_s)"),
                distance_mm: None,
                exact: None,
            }));
            continue;
        };
        boolean_ms += d.kernel.boolean_ms;
        tessellate_ms += d.kernel.tessellate_ms;
        let time = PairTime {
            a: a.clone(),
            b: b.clone(),
            ms: round_ms(d.ms),
            boolean_ms: round_ms(d.kernel.boolean_ms),
            tessellate_ms: round_ms(d.kernel.tessellate_ms),
        };
        timed.push((d.ms, time));
        match d.outcome {
            Outcome::Hit(overlap) => hits.push(PlacedOverlap { a_part: place(&overlap.a), b_part: place(&overlap.b), overlap }),
            Outcome::Clear => {}
            Outcome::Unchecked(reason) => unchecked.push(placed(Unchecked { a, b: Some(b), reason, distance_mm: None, exact: None })),
        }
    }
    // A timing profile of the command (`--profile`) counts the kernel time the workers spent,
    // shared out over the time this thread waited for them (on the calling thread it is counted
    // already).
    if threads > 0 && boolean_ms + tessellate_ms > 0.0 {
        let share = (waited_ms / (boolean_ms + tessellate_ms)).min(1.0);
        solidcraft_kernel::profile::credit(KernelTimes { boolean_ms: boolean_ms * share, tessellate_ms: tessellate_ms * share });
    }
    timed.sort_by(|x, y| y.0.total_cmp(&x.0));
    let slowest: Vec<PairTime> = timed.into_iter().take(SLOWEST).map(|t| t.1).collect();
    // A threaded part in a tapped hole of its own thread is told apart (and left out when asked).
    let mut thread_engagements = Vec::new();
    let hits = super::thread_engagement::ThreadIndex::new(&st.threads).sift(
        hits,
        |h| (h.overlap.a.as_str(), h.overlap.b.as_str()),
        ignore_engaged,
        &mut thread_engagements,
    );
    let reply = InterferenceResult {
        count: hits.len(),
        thread_engagements,
        interferences: hits,
        // With `against`, the bodies of `bodies` that were solid, as inspect.clearance counts.
        checked: if against.is_some() { roles.iter().filter(|r| r.0).count() } else { bodies.len() },
        unchecked,
        truncated: skipped > 0,
        skipped_pairs: skipped,
        pairs_candidate: pairs.len(),
        pairs_cleared: cleared,
        pairs_intersected: intersected,
        pairs_not_checked: not_checked,
        pairs_excluded,
        budget_s,
        budget_exceeded: not_checked > 0,
        threads,
        boolean_ms: round_ms(boolean_ms),
        tessellate_ms: round_ms(tessellate_ms),
        slowest,
        ms: round_ms(started.elapsed().as_secs_f64() * 1000.0),
        param_warnings: Vec::new(),
    };
    serde_json::to_value(reply).map_err(|e| crate::EngineError::Other(e.to_string()))
}

fn round_ms(ms: f64) -> f64 {
    (ms * 1000.0).round() / 1000.0
}

/// The exact check of one pair: the bodies' intersection, measured.
fn check(job: &Job, masses: &[MassSlot], should_stop: impl Fn() -> bool) -> Done {
    let started = web_time::Instant::now();
    let (outcome, kernel) = solidcraft_kernel::profile::capture(|| {
        check_pair((job.a_idx, &job.a), (job.b_idx, &job.b), &job.names, job.size, job.envelope, masses, should_stop)
    });
    Done { outcome, ms: started.elapsed().as_secs_f64() * 1000.0, kernel }
}

fn check_pair(
    (a_idx, a): (usize, &Body),
    (b_idx, b): (usize, &Body),
    (na, nb): &(String, String),
    size: f64,
    envelope: bool,
    masses: &[MassSlot],
    should_stop: impl Fn() -> bool,
) -> Outcome {
    let threshold = 1e-9 * size.max(1.0).powi(3);
    // Each shared part measured, with whether it is a phantom ([`phantom`]): the overlap that
    // comes back is told by its volume. A part measured without its body (the reframed retry) is
    // kept as found.
    let phantoms = std::cell::RefCell::new(Vec::<(f64, bool)>::new());
    let measure = |shared: &Body| -> solidcraft_kernel::Result<solidcraft_kernel::MassMeasure> {
        let m = solidcraft_kernel::measure_mass(shared)?;
        if m.volume > threshold {
            phantoms.borrow_mut().push((m.volume, phantom(a, b, shared, &m.bbox)));
        }
        Ok(m)
    };
    let m = match measure_overlap(
        a,
        b,
        measure,
        |m| (m.volume > threshold).then(|| impossible_overlap_cached(m, (a_idx, a), (b_idx, b), masses)).flatten(),
        |v| v > threshold,
        true,
        should_stop,
    ) {
        OverlapOutcome::Empty => return Outcome::Clear,
        OverlapOutcome::Unchecked { reason, .. } => return Outcome::Unchecked(reason),
        OverlapOutcome::Measured(m) => m,
    };
    if m.volume > threshold && !phantoms.borrow().iter().any(|&(v, p)| p && v == m.volume) {
        return Outcome::Hit(Overlap {
            a: na.clone(),
            b: nb.clone(),
            volume_mm3: m.volume,
            area_mm2: m.area,
            bbox: OverlapBounds { min: m.bbox.min.into(), max: m.bbox.max.into() },
            center: m.centroid.into(),
        });
    }
    // Under the size's noise floor, but an envelope's parts may be far smaller than the envelope:
    // their overlap could count where the envelopes' does not.
    if envelope && m.volume > 0.0 {
        return Outcome::Unchecked(format!(
            "not checked: the envelopes share {:.3e} mm³, too little to tell from a contact at their size; check the parts inside (envelopes: false)",
            m.volume
        ));
    }
    Outcome::Clear
}

/// Result of measuring the intersection of two bodies for `inspect.clearance` and
/// `inspect.interference`.
#[derive(Debug)]
pub(crate) enum OverlapOutcome {
    /// Checked intersection was empty, or the two bodies' interiors were certified disjoint.
    Empty,
    /// Measured overlap, either from a checked intersection or from a sanity-verified unchecked
    /// measurement-only fallback when SMLib's `CheckLevel::All` alone refused the temporary
    /// intersection solid while both operands passed SMLib's check.
    Measured(solidcraft_kernel::MassMeasure),
    /// Overlap could not be determined safely; caller reports this pair in `unchecked`.
    /// `measure_distance` is `true` when the caller may still compute a non-boolean fallback
    /// distance for the `unchecked` entry.
    Unchecked {
        reason: String,
        #[cfg_attr(not(test), allow(dead_code))]
        measure_distance: bool,
    },
}

/// Operations used by [`resolve_overlap_with`], factored out so the fallback and sanity-bound
/// state machine can be unit-tested directly.
struct OverlapOps<FChecked, FUnchecked, FMeasure, FCheckedBounds, FUncheckedBounds, FAcceptVol, FDisjoint, FCancelled> {
    run_checked: FChecked,
    run_unchecked: FUnchecked,
    measure: FMeasure,
    check_checked_bounds: FCheckedBounds,
    check_unchecked_bounds: FUncheckedBounds,
    accept_unchecked_volume: FAcceptVol,
    is_disjoint: FDisjoint,
    is_cancelled: FCancelled,
}

/// Intersects `a` and `b` for overlap measurement (`inspect.clearance` and `inspect.interference`).
///
/// 1. Runs the checked intersection (`Validation::EachStep`) on `(a, b)`, retrying `(b, a)` if the
///    first order fails. A checked result is measured with `measure` and checked against
///    `check_checked_bounds`.
/// 2. When both checked orders fail and `check_disjoint` is `true`, certifies whether the bodies'
///    interiors are disjoint (`solidcraft_kernel::interiors_disjoint`), returning
///    [`OverlapOutcome::Empty`] when certified.
/// 3. When both checked orders still fail, retries the checked intersection in recentered and
///    rigidly rotated local frames ([`super::clearance::retry_reframed_intersect`]) to resolve
///    pose-dependent radial-sector or seam failures.
/// 4. When a checked order failed solely because SMLib's `CheckLevel::All` rejected the temporary
///    overlap solid while both operands passed SMLib's check
///    ([`solidcraft_kernel::is_result_only_check_refusal`]), retries that order under
///    `Validation::Off` and accepts the temporary measurement only when `accept_unchecked_volume`
///    holds and [`unchecked_overlap_invalid`] certifies its volume, area, bounding box, and
///    centroid against both operands. Otherwise returns [`OverlapOutcome::Unchecked`] with the
///    primary checked error.
///
/// Stops before starting another overlap attempt or measurement when `should_stop` or the active
/// kernel watch reports cancellation.
pub(crate) fn measure_overlap(
    a: &Body,
    b: &Body,
    measure: impl Fn(&Body) -> solidcraft_kernel::Result<solidcraft_kernel::MassMeasure>,
    check_checked_bounds: impl Fn(&solidcraft_kernel::MassMeasure) -> Option<String>,
    accept_unchecked_volume: impl Fn(f64) -> bool,
    check_disjoint: bool,
    should_stop: impl Fn() -> bool,
) -> OverlapOutcome {
    let intersect = |mode, swapped: bool| {
        let (first, second) = if swapped { (b, a) } else { (a, b) };
        solidcraft_kernel::validating(mode, || shared_part(first, second)).0
    };
    let at = match (a.exact_bounds(), b.exact_bounds()) {
        (Ok(ea), Ok(eb)) => {
            let exact = ea.intersection(&eb);
            if exact.is_empty() { solidcore_record::Vec3::ZERO } else { exact.center() }
        }
        _ => solidcore_record::Vec3::ZERO,
    };
    let is_cancelled = || should_stop() || solidcraft_kernel::watch::current().is_some_and(|w| w.cancelled());
    resolve_overlap_with_reframed(
        OverlapOps {
            run_checked: |swapped| intersect(solidcraft_kernel::Validation::EachStep, swapped),
            run_unchecked: |swapped| intersect(solidcraft_kernel::Validation::Off, swapped),
            measure,
            check_checked_bounds,
            check_unchecked_bounds: |m: &solidcraft_kernel::MassMeasure| unchecked_overlap_invalid(m, a, b),
            accept_unchecked_volume,
            is_disjoint: || check_disjoint && solidcraft_kernel::interiors_disjoint(a, b) == Some(true),
            is_cancelled: &is_cancelled,
        },
        || super::clearance::retry_reframed_intersect(a, b, at, &is_cancelled),
    )
}

#[cfg_attr(not(test), allow(dead_code))]
fn resolve_overlap_with<T, FChecked, FUnchecked, FMeasure, FCheckedBounds, FUncheckedBounds, FAcceptVol, FDisjoint, FCancelled>(
    ops: OverlapOps<FChecked, FUnchecked, FMeasure, FCheckedBounds, FUncheckedBounds, FAcceptVol, FDisjoint, FCancelled>,
) -> OverlapOutcome
where
    FChecked: Fn(bool) -> solidcraft_kernel::Result<Option<T>>,
    FUnchecked: Fn(bool) -> solidcraft_kernel::Result<Option<T>>,
    FMeasure: Fn(&T) -> solidcraft_kernel::Result<solidcraft_kernel::MassMeasure>,
    FCheckedBounds: Fn(&solidcraft_kernel::MassMeasure) -> Option<String>,
    FUncheckedBounds: Fn(&solidcraft_kernel::MassMeasure) -> Option<String>,
    FAcceptVol: Fn(f64) -> bool,
    FDisjoint: Fn() -> bool,
    FCancelled: Fn() -> bool,
{
    resolve_overlap_with_reframed(ops, || super::clearance::ReframedIntersect::Failed)
}

fn resolve_overlap_with_reframed<T, FChecked, FUnchecked, FMeasure, FCheckedBounds, FUncheckedBounds, FAcceptVol, FDisjoint, FCancelled, FReframed>(
    ops: OverlapOps<FChecked, FUnchecked, FMeasure, FCheckedBounds, FUncheckedBounds, FAcceptVol, FDisjoint, FCancelled>,
    retry_reframed: FReframed,
) -> OverlapOutcome
where
    FChecked: Fn(bool) -> solidcraft_kernel::Result<Option<T>>,
    FUnchecked: Fn(bool) -> solidcraft_kernel::Result<Option<T>>,
    FMeasure: Fn(&T) -> solidcraft_kernel::Result<solidcraft_kernel::MassMeasure>,
    FCheckedBounds: Fn(&solidcraft_kernel::MassMeasure) -> Option<String>,
    FUncheckedBounds: Fn(&solidcraft_kernel::MassMeasure) -> Option<String>,
    FAcceptVol: Fn(f64) -> bool,
    FDisjoint: Fn() -> bool,
    FCancelled: Fn() -> bool,
    FReframed: FnOnce() -> super::clearance::ReframedIntersect,
{
    if (ops.is_cancelled)() {
        return OverlapOutcome::Unchecked { reason: "cancelled".into(), measure_distance: false };
    }
    let finish_checked = |body: &T| match (ops.measure)(body) {
        Ok(m) => {
            if let Some(why) = (ops.check_checked_bounds)(&m) {
                OverlapOutcome::Unchecked { reason: why, measure_distance: false }
            } else {
                OverlapOutcome::Measured(m)
            }
        }
        Err(e) => OverlapOutcome::Unchecked { reason: e.to_string(), measure_distance: true },
    };
    let first_err = match (ops.run_checked)(false) {
        Ok(None) => return OverlapOutcome::Empty,
        Ok(Some(body)) => return finish_checked(&body),
        Err(e) => e,
    };
    if (ops.is_cancelled)() {
        return OverlapOutcome::Unchecked { reason: first_err.to_string(), measure_distance: false };
    }
    let second_err = match (ops.run_checked)(true) {
        Ok(None) => return OverlapOutcome::Empty,
        Ok(Some(body)) => return finish_checked(&body),
        Err(e) => e,
    };
    if (ops.is_cancelled)() {
        return OverlapOutcome::Unchecked { reason: first_err.to_string(), measure_distance: false };
    }
    if (ops.is_disjoint)() {
        return OverlapOutcome::Empty;
    }
    match retry_reframed() {
        super::clearance::ReframedIntersect::Empty => return OverlapOutcome::Empty,
        super::clearance::ReframedIntersect::Overlap(m) => {
            return if let Some(why) = (ops.check_checked_bounds)(&m) {
                OverlapOutcome::Unchecked { reason: why, measure_distance: false }
            } else {
                OverlapOutcome::Measured(m)
            };
        }
        super::clearance::ReframedIntersect::Cancelled => {
            return OverlapOutcome::Unchecked { reason: first_err.to_string(), measure_distance: false };
        }
        super::clearance::ReframedIntersect::Failed => {}
    }
    match try_unchecked_fallback(
        (&first_err, &second_err),
        ops.run_unchecked,
        ops.measure,
        ops.accept_unchecked_volume,
        ops.check_unchecked_bounds,
        &ops.is_cancelled,
    ) {
        UncheckedFallback::Measured(m) => OverlapOutcome::Measured(m),
        UncheckedFallback::Cancelled => OverlapOutcome::Unchecked { reason: first_err.to_string(), measure_distance: false },
        UncheckedFallback::NotRecovered => OverlapOutcome::Unchecked { reason: first_err.to_string(), measure_distance: !(ops.is_cancelled)() },
    }
}

/// Outcome of [`fallback_unchecked_overlap`].
pub(crate) enum UncheckedFallback {
    /// Sanity-verified overlap measured under `Validation::Off`.
    Measured(solidcraft_kernel::MassMeasure),
    /// Neither order recovered a valid fallback overlap.
    NotRecovered,
    /// Cancelled before or during the fallback attempt.
    Cancelled,
}

/// Retries whichever operand order(s) failed solely because SMLib's `CheckLevel::All` refused the
/// temporary overlap solid (while both operands passed SMLib's check) under `Validation::Off`,
/// accepting the measurement only when `accept_unchecked_volume` holds and
/// [`unchecked_overlap_invalid`] certifies its volume, area, bounding box, and centroid.
pub(crate) fn fallback_unchecked_overlap(
    a: &Body,
    b: &Body,
    errs: (&solidcraft_kernel::KernelError, &solidcraft_kernel::KernelError),
    measure: impl Fn(&Body) -> solidcraft_kernel::Result<solidcraft_kernel::MassMeasure>,
    accept_unchecked_volume: impl Fn(f64) -> bool,
    is_cancelled: impl Fn() -> bool,
) -> UncheckedFallback {
    try_unchecked_fallback(
        errs,
        |swapped| {
            let (first, second) = if swapped { (b, a) } else { (a, b) };
            solidcraft_kernel::validating(solidcraft_kernel::Validation::Off, || {
                solidcraft_kernel::boolean(first, second, solidcraft_kernel::BoolOp::Intersect)
            })
            .0
        },
        measure,
        accept_unchecked_volume,
        |m| unchecked_overlap_invalid(m, a, b),
        is_cancelled,
    )
}

/// Shared implementation of the sanity-checked unchecked-overlap fallback used by both
/// [`resolve_overlap_with`] and [`fallback_unchecked_overlap`].
fn try_unchecked_fallback<T>(
    (first_err, second_err): (&solidcraft_kernel::KernelError, &solidcraft_kernel::KernelError),
    run_unchecked: impl Fn(bool) -> solidcraft_kernel::Result<Option<T>>,
    measure: impl Fn(&T) -> solidcraft_kernel::Result<solidcraft_kernel::MassMeasure>,
    accept_unchecked_volume: impl Fn(f64) -> bool,
    check_unchecked_bounds: impl Fn(&solidcraft_kernel::MassMeasure) -> Option<String>,
    is_cancelled: impl Fn() -> bool,
) -> UncheckedFallback {
    let orders =
        [(false, solidcraft_kernel::is_result_only_check_refusal(first_err)), (true, solidcraft_kernel::is_result_only_check_refusal(second_err))];
    for (swapped, recoverable) in orders {
        if !recoverable {
            continue;
        }
        if is_cancelled() {
            return UncheckedFallback::Cancelled;
        }
        let unchecked = run_unchecked(swapped);
        if is_cancelled() {
            return UncheckedFallback::Cancelled;
        }
        if let Ok(Some(body)) = unchecked
            && let Ok(m) = measure(&body)
            && accept_unchecked_volume(m.volume)
            && check_unchecked_bounds(&m).is_none()
        {
            return UncheckedFallback::Measured(m);
        }
    }
    UncheckedFallback::NotRecovered
}

fn cached_mass(cache: &[MassSlot], idx: usize, body: &Body) -> Option<(f64, Aabb3)> {
    match cache.get(idx) {
        Some(slot) => *slot.get_or_init(|| solidcraft_kernel::measure_mass(body).ok().map(|m| (m.volume, m.bbox))),
        None => solidcraft_kernel::measure_mass(body).ok().map(|m| (m.volume, m.bbox)),
    }
}

/// [`impossible_overlap`] reusing per-body [`solidcraft_kernel::measure_mass`] results in `masses`.
pub(crate) fn impossible_overlap_cached(
    m: &solidcraft_kernel::MassMeasure,
    (a_idx, a): (usize, &Body),
    (b_idx, b): (usize, &Body),
    masses: &[MassSlot],
) -> Option<String> {
    let (va, ba) = cached_mass(masses, a_idx, a)?;
    let (vb, bb) = cached_mass(masses, b_idx, b)?;
    overlap_out_of_bounds(m.volume, &m.bbox, (va, &ba), (vb, &bb))
        .or_else(|| whole_body_overlap_contradicted(m.volume, &m.bbox, m.centroid, (va, vb), a, b))
}

/// Why a shared part of `a` and `b` measured as `m` can't be theirs: a part shared by two bodies
/// is no bigger than the smaller one, lies inside both of their boxes, and — when it claims to
/// equal the entire smaller body — cannot have every sampled interior point of that body classify
/// strictly outside the other body. A boolean that misreads a pin seated in its bore or a disk
/// seated in a pocket can hand back a whole body (#21553); that is reported as not checked, never
/// as an overlap. `None`: the part fits (or a body can't be measured, and the overlap stands as
/// measured).
#[allow(dead_code)]
pub(crate) fn impossible_overlap(m: &solidcraft_kernel::MassMeasure, a: &Body, b: &Body) -> Option<String> {
    let (ma, mb) = (solidcraft_kernel::measure_mass(a).ok()?, solidcraft_kernel::measure_mass(b).ok()?);
    overlap_out_of_bounds(m.volume, &m.bbox, (ma.volume, &ma.bbox), (mb.volume, &mb.bbox))
        .or_else(|| whole_body_overlap_contradicted(m.volume, &m.bbox, m.centroid, (ma.volume, mb.volume), a, b))
}

/// Strict sanity check for a temporary overlap measured without SMLib's `CheckLevel::All` gate.
/// Unlike [`impossible_overlap`], both operands must measure cleanly with finite positive volumes;
/// any failure or geometric bound violation returns `Some(reason)` so the caller rejects the
/// unchecked fallback and keeps the pair in `unchecked`.
fn unchecked_overlap_invalid(m: &solidcraft_kernel::MassMeasure, a: &Body, b: &Body) -> Option<String> {
    let (Ok(ma), Ok(mb)) = (solidcraft_kernel::measure_mass(a), solidcraft_kernel::measure_mass(b)) else {
        return Some("could not measure operands to verify unchecked overlap".into());
    };
    unchecked_overlap_out_of_bounds(m, (ma.volume, &ma.bbox), (mb.volume, &mb.bbox))
        .or_else(|| whole_body_overlap_contradicted(m.volume, &m.bbox, m.centroid, (ma.volume, mb.volume), a, b))
}

/// Verifies a claimed whole-body overlap (`volume >= 0.999 * min(va, vb)`) via exact point
/// classification: if the boolean claims that essentially all of the smaller body sits inside the
/// other body, at least one sampled interior point of the smaller body must not classify strictly
/// [`solidcraft_kernel::PointClass::Outside`] the enclosing body.
///
/// Catches false whole-body containment when a body sits inside a pocket or hole of another body
/// while leaving genuine whole-body embeddings (including 99.9%+ partial embeddings and non-convex
/// bodies whose centroid lies outside themselves) untouched.
fn whole_body_overlap_contradicted(
    volume: f64,
    bbox: &Aabb3,
    centroid: solidcore_record::Vec3,
    (va, vb): (f64, f64),
    a: &Body,
    b: &Body,
) -> Option<String> {
    let smaller_vol = va.abs().min(vb.abs());
    if !smaller_vol.is_finite() || smaller_vol <= 0.0 || volume < smaller_vol * (1.0 - 1e-3) {
        return None;
    }
    let (inner, outer) = if va.abs() <= vb.abs() { (a, b) } else { (b, a) };
    if inner.is_mesh() || outer.is_mesh() || inner.is_surface() || outer.is_surface() {
        return None;
    }
    let candidates = whole_body_sample_points(bbox, centroid);
    if candidates.is_empty() {
        return None;
    }
    let inner_classes = inner.classify_points(&candidates).ok()?;
    let interior: Vec<solidcore_record::Vec3> =
        candidates.into_iter().zip(inner_classes).filter_map(|(p, c)| (c == solidcraft_kernel::PointClass::Inside).then_some(p)).collect();
    if interior.is_empty() {
        return None;
    }
    let outer_classes = outer.classify_points(&interior).ok()?;
    let all_outside = outer_classes.iter().all(|&c| c == solidcraft_kernel::PointClass::Outside);
    let exact_whole_with_outside_interior = volume >= smaller_vol * (1.0 - 1e-4) && outer_classes.contains(&solidcraft_kernel::PointClass::Outside);
    if all_outside || exact_whole_with_outside_interior {
        return Some(
            "not checked: the shared part equals the whole smaller body, yet its interior points classify outside the other body; the boolean misread this pair"
                .into(),
        );
    }
    None
}

/// Candidate interior probe points for [`whole_body_overlap_contradicted`]: the overlap centroid,
/// the bounding-box center, and axial/diagonal quarter-offsets inside `bbox`.
fn whole_body_sample_points(bbox: &Aabb3, centroid: solidcore_record::Vec3) -> Vec<solidcore_record::Vec3> {
    let mut out = Vec::with_capacity(16);
    let push = |out: &mut Vec<solidcore_record::Vec3>, p: solidcore_record::Vec3| {
        if p.is_finite()
            && !out.iter().any(|q| {
                let d = *q - p;
                d.x * d.x + d.y * d.y + d.z * d.z <= 1e-18
            })
        {
            out.push(p);
        }
    };
    if centroid.is_finite() {
        push(&mut out, centroid);
    }
    if !bbox.is_empty() && bbox.min.is_finite() && bbox.max.is_finite() {
        let center = bbox.center();
        let q = bbox.size() * 0.25;
        push(&mut out, center);
        for d in [
            solidcore_record::Vec3::new(q.x, 0.0, 0.0),
            solidcore_record::Vec3::new(-q.x, 0.0, 0.0),
            solidcore_record::Vec3::new(0.0, q.y, 0.0),
            solidcore_record::Vec3::new(0.0, -q.y, 0.0),
            solidcore_record::Vec3::new(0.0, 0.0, q.z),
            solidcore_record::Vec3::new(0.0, 0.0, -q.z),
        ] {
            push(&mut out, center + d);
        }
        for sx in [-1.0, 1.0] {
            for sy in [-1.0, 1.0] {
                for sz in [-1.0, 1.0] {
                    push(&mut out, solidcore_record::Vec3::new(center.x + sx * q.x, center.y + sy * q.y, center.z + sz * q.z));
                }
            }
        }
    }
    out
}

/// [`unchecked_overlap_invalid`] on the measured numbers.
fn unchecked_overlap_out_of_bounds(m: &solidcraft_kernel::MassMeasure, (va, ba): (f64, &Aabb3), (vb, bb): (f64, &Aabb3)) -> Option<String> {
    if !m.volume.is_finite() || m.volume <= 0.0 {
        return Some("unchecked overlap has non-positive or non-finite volume".into());
    }
    if !m.area.is_finite() || m.area <= 0.0 {
        return Some("unchecked overlap has non-positive or non-finite area".into());
    }
    if m.bbox.is_empty() || !m.bbox.min.is_finite() || !m.bbox.max.is_finite() {
        return Some("unchecked overlap has an empty or non-finite bounding box".into());
    }
    if !m.centroid.is_finite() {
        return Some("unchecked overlap has a non-finite centroid".into());
    }
    if !va.is_finite() || va <= 0.0 || !vb.is_finite() || vb <= 0.0 {
        return Some("operand volume is non-positive or non-finite".into());
    }
    if ba.is_empty() || !ba.min.is_finite() || !ba.max.is_finite() || bb.is_empty() || !bb.min.is_finite() || !bb.max.is_finite() {
        return Some("operand bounding box is empty or non-finite".into());
    }
    // Each bound scales its slack to the measurement it compares rather than the larger operand's
    // diagonal, so a small body paired with a large one cannot pass a corrupted volume or box.
    let volume = m.volume;
    let min_vol = va.min(vb);
    if volume > min_vol * (1.0 + 1e-6) + 1e-12 {
        return Some(format!(
            "not checked: the shared part measured {volume:.3} mm³, more than the smaller body's {min_vol:.3} mm³; the boolean misread this pair"
        ));
    }
    let inter_box = ba.intersection(bb);
    let inter_tol = inter_box.diagonal() * 1e-6 + 1e-9;
    let allowed_box = inter_box.inflated(inter_tol);
    if inter_box.is_empty() || !allowed_box.contains(m.bbox.min) || !allowed_box.contains(m.bbox.max) {
        return Some("not checked: the shared part reaches outside where the two bodies' boxes overlap; the boolean misread this pair".into());
    }
    // A positive-density solid's volume cannot exceed its own bounding box's volume.
    let d = m.bbox.size();
    let box_vol = d.x * d.y * d.z;
    if !box_vol.is_finite() || volume > box_vol * (1.0 + 1e-6) + 1e-12 {
        return Some(format!("not checked: the shared part measured {volume:.3} mm³, more than its own bounding box's {box_vol:.3} mm³"));
    }
    // A positive-density solid's centroid always lies inside its own bounding box.
    let bbox_tol = m.bbox.diagonal() * 1e-6 + 1e-9;
    if !m.bbox.inflated(bbox_tol).contains(m.centroid) {
        return Some("not checked: the shared part's centroid lies outside its own bounding box".into());
    }
    None
}

/// [`impossible_overlap`] on the measured numbers.
fn overlap_out_of_bounds(volume: f64, bbox: &Aabb3, (va, ba): (f64, &Aabb3), (vb, bb): (f64, &Aabb3)) -> Option<String> {
    let smaller = va.abs().min(vb.abs());
    let size = ba.diagonal().max(bb.diagonal()).max(1.0);
    if volume > smaller * (1.0 + 1e-6) + 1e-9 * size.powi(3) {
        return Some(format!(
            "not checked: the shared part measured {volume:.3} mm³, more than the smaller body's {smaller:.3} mm³; the boolean misread this pair"
        ));
    }
    let tol = 1e-6 * size;
    let axes = [
        (bbox.min.x, bbox.max.x, ba.min.x.max(bb.min.x), ba.max.x.min(bb.max.x)),
        (bbox.min.y, bbox.max.y, ba.min.y.max(bb.min.y), ba.max.y.min(bb.max.y)),
        (bbox.min.z, bbox.max.z, ba.min.z.max(bb.min.z), ba.max.z.min(bb.max.z)),
    ];
    if !axes.iter().all(|&(min, max, low, high)| min >= low - tol && max <= high + tol) {
        return Some("not checked: the shared part reaches outside where the two bodies' boxes overlap; the boolean misread this pair".into());
    }
    None
}

/// Points on a grid through a shared part's box, per side.
const PROBE_GRID: usize = 7;

/// Whether the part a boolean found `a` and `b` to share is a phantom: none of its inside is in
/// both. Where faces of the two touch along a line or lie on each other (two gears' flanks
/// tangent at one angle of their turn), the boolean can classify a whole region wrongly and give
/// back a piece of one body (a tooth) as shared. Points on a grid through the part's box that
/// lie inside the part are checked against both bodies themselves: a real overlap has its inside
/// in both. A part too thin for the grid to find a point inside, or one whose points can't be
/// classified, is kept as found.
fn phantom(a: &Body, b: &Body, shared: &Body, bbox: &Aabb3) -> bool {
    let (lo, size) = (bbox.min, bbox.size());
    let at = |i: usize| (i as f64 + 0.5) / PROBE_GRID as f64;
    let grid: Vec<solidcore_record::Vec3> = (0..PROBE_GRID.pow(3))
        .map(|k| {
            let (i, j, l) = (k % PROBE_GRID, (k / PROBE_GRID) % PROBE_GRID, k / (PROBE_GRID * PROBE_GRID));
            solidcore_record::Vec3::new(lo.x + size.x * at(i), lo.y + size.y * at(j), lo.z + size.z * at(l))
        })
        .collect();
    use solidcraft_kernel::PointClass::{Inside, Outside};
    let Ok(in_part) = shared.classify_points(&grid) else { return false };
    let inside: Vec<solidcore_record::Vec3> = grid.iter().zip(in_part).filter(|(_, c)| *c == Inside).map(|(p, _)| *p).collect();
    if inside.is_empty() {
        return false;
    }
    let (Ok(in_a), Ok(in_b)) = (a.classify_points(&inside), b.classify_points(&inside)) else { return false };
    !in_a.iter().zip(&in_b).any(|(x, y)| *x != Outside && *y != Outside)
}

/// The part `a` and `b` share, exactly (`None`: nothing). Two copies of one solid in one place
/// (a design built twice over) share all of it: the copy itself, with no boolean, which on
/// coincident faces takes minutes. Otherwise each body is first cut down to the box where their
/// boxes overlap, so the boolean of two meshed gears works on the few teeth near the mesh rather
/// than on every tooth (the shared part lies in that box, so it is the same part); where a cut
/// can't be made, the whole bodies are intersected.
fn shared_part(a: &Body, b: &Body) -> solidcraft_kernel::Result<Option<Body>> {
    use solidcraft_kernel::BoolOp::Intersect;
    if !a.is_mesh() && (std::ptr::eq(a.record(), b.record()) || a.record() == b.record()) {
        return Ok(Some(a.clone()));
    }
    match clipped_to_overlap(a, b) {
        Some(None) => return Ok(None),
        Some(Some((ca, cb))) => {
            if let Ok(shared) = solidcraft_kernel::boolean(&ca, &cb, Intersect) {
                return Ok(shared);
            }
        }
        None => {}
    }
    solidcraft_kernel::boolean(a, b, Intersect)
}

/// `a` and `b` each cut to the box where their exact boxes overlap, grown a little so its faces
/// stay clear of theirs: `Some(None)` when a cut leaves nothing (they share nothing), `None` when
/// the box keeps most of both (cutting saves nothing) or a cut fails.
fn clipped_to_overlap(a: &Body, b: &Body) -> Option<Option<(Body, Body)>> {
    let (ba, bb) = (a.exact_bounds().ok()?, b.exact_bounds().ok()?);
    if ba.is_empty() || bb.is_empty() {
        return None;
    }
    let margin = (1e-3 * a.size().max(b.size())).max(1e-3) + 4.0 * a.record().tolerance.max(b.record().tolerance);
    let o = ba.intersection(&bb).inflated(margin);
    if o.is_empty() {
        return None;
    }
    let volume = |x: &Aabb3| {
        let s = x.size();
        s.x.max(0.0) * s.y.max(0.0) * s.z.max(0.0)
    };
    // The share of a body's own box the cut keeps, at most.
    let kept = |bx: &Aabb3| volume(&o.intersection(bx)) / volume(bx).max(f64::MIN_POSITIVE);
    if kept(&ba).min(kept(&bb)) > 0.5 {
        return None;
    }
    let tool = solidcraft_kernel::box_solid(o.min, o.max).ok()?;
    let cut = |x: &Body, bx: &Aabb3| -> Option<Option<Body>> {
        if o.contains(bx.min) && o.contains(bx.max) {
            return Some(Some(x.clone()));
        }
        // A piece is only intersected with the other, never kept or measured: SMLib's full check of
        // it (on a gear cluster of a thousand faces, minutes) is left out. The intersection of the
        // pieces is checked as any boolean is.
        let (piece, _) = solidcraft_kernel::validating(solidcraft_kernel::Validation::Off, || {
            solidcraft_kernel::boolean(x, &tool, solidcraft_kernel::BoolOp::Intersect)
        });
        piece.ok()
    };
    let ca = cut(a, &ba)?;
    let cb = cut(b, &bb)?;
    Some(ca.zip(cb))
}

/// Each job's answer (in pair order, with the pair's names; `None`: not finished within
/// `budget`) and how many worker threads ran them (0: this thread did).
fn run_jobs(jobs: Vec<Job>, masses: Arc<[MassSlot]>, budget: std::time::Duration) -> (Vec<((String, String), Option<Done>)>, usize) {
    let mut order: Vec<(usize, usize, (String, String))> = jobs.iter().enumerate().map(|(k, j)| (j.pair, k, j.names.clone())).collect();
    order.sort_unstable_by_key(|o| o.0);
    let (mut results, threads) = run_ordered(jobs, masses, budget);
    let out = order.into_iter().map(|(_, k, names)| (names, results.get_mut(k).and_then(Option::take))).collect();
    (out, threads)
}

/// Each job's answer in job order, and the threads used. On desktop the jobs run on worker
/// threads of their own, which the call does not wait for once `budget` is spent: a pair still
/// running then finishes in the background and is dropped (a kernel boolean can't be stopped
/// part way).
#[cfg(not(target_arch = "wasm32"))]
fn run_ordered(jobs: Vec<Job>, masses: Arc<[MassSlot]>, budget: std::time::Duration) -> (Vec<Option<Done>>, usize) {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::mpsc;

    let n = jobs.len();
    let mut out: Vec<Option<Done>> = std::iter::repeat_with(|| None).take(n).collect();
    if n == 0 || budget.is_zero() {
        return (out, 0);
    }
    let deadline = web_time::Instant::now() + budget;
    // The workers outlive the call when the budget runs out, so they own what they work on.
    let jobs = Arc::new(jobs);
    let next = Arc::new(AtomicUsize::new(0));
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel::<(usize, Done)>();
    let want = std::thread::available_parallelism().map(usize::from).unwrap_or(1).min(n).max(1);
    let mut threads = 0;
    for _ in 0..want {
        let (jobs, masses, next, stop, tx) = (jobs.clone(), masses.clone(), next.clone(), stop.clone(), tx.clone());
        let spawned = solidcraft_kernel::kernel_thread("solidcraft-interference").spawn(move || {
            let should_stop = || stop.load(Ordering::Relaxed) || web_time::Instant::now() >= deadline;
            while !should_stop() {
                let k = next.fetch_add(1, Ordering::Relaxed);
                let Some(job) = jobs.get(k) else { break };
                let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| check(job, &masses, should_stop))).unwrap_or_else(|_| Done {
                    outcome: Outcome::Unchecked("internal error while checking this pair".into()),
                    ms: 0.0,
                    kernel: KernelTimes::default(),
                });
                if tx.send((k, done)).is_err() {
                    break;
                }
            }
        });
        if spawned.is_ok() {
            threads += 1;
        }
    }
    drop(tx);
    if threads == 0 {
        // No thread could be started: one pair after another here.
        return (run_here(&jobs, &masses, deadline), 0);
    }
    let mut received = 0;
    while received < n {
        let left = deadline.saturating_duration_since(web_time::Instant::now());
        match rx.recv_timeout(left) {
            Ok((k, done)) => {
                if let Some(slot) = out.get_mut(k) {
                    *slot = Some(done);
                }
                received += 1;
            }
            // Out of time, or every worker gone (none is left with work then).
            Err(_) => break,
        }
    }
    stop.store(true, Ordering::Relaxed);
    (out, threads)
}

/// The browser has no threads: one pair after another, none started once the budget is spent.
#[cfg(target_arch = "wasm32")]
fn run_ordered(jobs: Vec<Job>, masses: Arc<[MassSlot]>, budget: std::time::Duration) -> (Vec<Option<Done>>, usize) {
    (run_here(&jobs, &masses, web_time::Instant::now() + budget), 0)
}

/// The jobs one after another on this thread, none started past `deadline`.
fn run_here(jobs: &[Job], masses: &[MassSlot], deadline: web_time::Instant) -> Vec<Option<Done>> {
    let expired = || web_time::Instant::now() >= deadline;
    jobs.iter().map(|job| (!expired()).then(|| check(job, masses, expired))).collect()
}

#[cfg(test)]
#[path = "interference_tests.rs"]
mod tests;

/// One side of an `exclude_pairs` pair: a body by its world name, or every body under an
/// occurrence.
enum Side {
    Body(String),
    Occurrence(u64),
}

/// Most pairs `exclude_pairs` may list.
const MAX_EXCLUDED: usize = 10_000;

/// `exclude_pairs`: `[[a, b]…]`, each a body's world name or an occurrence's id or name (#5963).
fn excluded_pairs(s: &Session, p: &Value, st: &solidcraft_doc::ModelState, cmd: &str) -> Result<Vec<(Side, Side)>> {
    let list = match p.get("exclude_pairs") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(list)) if list.len() <= MAX_EXCLUDED => list,
        Some(Value::Array(_)) => return Err(bad(cmd, format!("`exclude_pairs` lists more than {MAX_EXCLUDED} pairs"))),
        Some(_) => return Err(bad(cmd, "`exclude_pairs` must list pairs: [[a, b]…]")),
    };
    let side = |v: &Value| -> Result<Side> {
        if let Some(n) = v.as_str()
            && st.body(n).is_some()
        {
            return Ok(Side::Body(n.to_string()));
        }
        match super::joints::occurrence_id(s, Some(v), cmd) {
            Ok(0) => Err(bad(cmd, "the root is not an occurrence")),
            Ok(id) => Ok(Side::Occurrence(id)),
            Err(_) => Err(bad(cmd, format!("`exclude_pairs`: {v} is neither a body nor an occurrence"))),
        }
    };
    list.iter()
        .map(|pair| match pair.as_array().map(Vec::as_slice) {
            Some([a, b]) => Ok((side(a)?, side(b)?)),
            _ => Err(bad(cmd, "each of `exclude_pairs` is a pair: [a, b]")),
        })
        .collect()
}
