//! Deterministic multi-core pre-evaluation for cold multi-component and multi-import rebuilds.
//!
//! Two complementary waves run ahead of [`Model::evaluate`]'s sequential timeline loop when a
//! document has multiple cold independent items on desktop (`#[cfg(not(target_arch = "wasm32"))]`),
//! while the main timeline loop commits every feature in exact document order:
//!
//! 1. [`prefetch_imports`]: decodes independent cold [`FeatureKind::Import`] payloads (STEP text
//!    and [`kernel::ImportRecords`]) in parallel across worker threads, deduplicating identical
//!    payloads and bounding nested solid-conversion workers so total concurrency stays capped.
//! 2. [`prefetch_components`]: pre-evaluates independent per-component feature chains whose
//!    features produce valid [`Relative`] changes (verified by [`EvalKey::relative`],
//!    [`Feature::reads`], and [`ModelState::with_relative`]), including per-feature SMLib checks
//!    under [`kernel::Validation::EachFeature`]. Any feature that fails, depends on another
//!    component, lacks pinned names, or cannot form a [`Relative`] change stops that component's
//!    speculative chain and falls back to exact inline evaluation in the sequential loop.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use solidcraft_kernel as kernel;

use super::{
    BodyList, CachedEval, Change, ComponentDigests, Document, EvalCache, EvalKey, EvalValidationGuard, Feature, FeatureComponents, FeatureKind,
    FeatureResult, FrameBodies, IMPORT_HEALS, IMPORT_LAST, ImportDigests, ModelState, Primed, ReplayHistory, SourceStates, Start, Value,
    absorb_sheet_cuts, along, append_warning, check_kept, checked_contexts, copy_instances, depth_digest, eval_feature, fingerprint, naming_feature,
    note_cut_cavity, note_cut_removed, note_join_apart, now, overlap, own_copies, own_inputs, param_names, same_context_but_checks,
    track_altered_sheets, with_named_face_points,
};

#[cfg(test)]
use super::cost_tests;

/// Maximum outer worker threads spawned by cold evaluation prefetch waves.
const MAX_WORKERS: usize = 16;

/// Pre-decoded payload for a single [`FeatureKind::Import`] feature: its shared [`kernel::StepImport`]
/// and SHA-256 payload digest for face certificates.
pub(super) type PreparedImport = (Arc<kernel::StepImport>, String);

/// Pre-decoded [`FeatureKind::Import`] payloads held alive across a single [`Model::evaluate`] call.
#[derive(Default)]
pub(super) struct PreparedImports {
    by_feature: HashMap<u64, PreparedImport>,
}

impl PreparedImports {
    pub(super) fn get(&self, feature: u64) -> Option<&PreparedImport> {
        self.by_feature.get(&feature)
    }
}

/// Only the shape is prepared. Naming, placement, certificates, validation and cache
/// writes still use the real timeline state, even beyond the naming depth limit.
#[derive(Clone, Copy)]
pub(super) enum Prepared<'a> {
    Import(&'a PreparedImport),
    Solid(&'a PreparedSolid),
}

#[derive(Clone, Copy)]
pub(super) enum Primitive {
    Box(super::Vec3, super::Vec3),
    Cylinder(super::Vec3, super::Vec3, f64, f64),
}

impl Primitive {
    fn independent(f: &Feature, previous: Option<&Feature>, vals: &BTreeMap<String, Value>) -> Option<Self> {
        use super::{Kind, Operation, Vec3, box_low_corner, direction, point, val};
        if f.suppressed {
            return None;
        }
        let length_mm = |e: &str| val(vals, e, Kind::Length).ok();
        match &f.kind {
            FeatureKind::Box { corner, length, width, height, operation: Operation::NewBody | Operation::Cut, centred, turn: None } => {
                let size = Vec3::new(length_mm(length)?, length_mm(width)?, length_mm(height)?);
                let lo = box_low_corner(point(vals, corner).ok()?, size, *centred);
                Some(Self::Box(lo, lo + size))
            }
            FeatureKind::Cylinder { base, axis, radius, height, references, operation } if references.is_empty() => {
                // Leave adjacent cylinder bores to pair(), which prepares both the
                // tool and the cut. A second job here could overwrite that result.
                let paired = previous.is_some_and(|p| matches!(p.kind, FeatureKind::Cylinder { operation: Operation::NewBody, .. }));
                if *operation == Operation::Intersect || (*operation == Operation::Cut && paired) {
                    return None;
                }
                Some(Self::Cylinder(point(vals, base).ok()?, direction(vals, axis, "axis").ok()?, length_mm(radius)?, length_mm(height)?))
            }
            _ => None,
        }
    }

    fn build(self) -> kernel::Result<kernel::Body> {
        match self {
            Self::Box(lo, hi) => kernel::box_solid(lo, hi),
            Self::Cylinder(base, axis, radius, height) => kernel::cylinder(base, axis, radius, height),
        }
    }

    // The feature may have been resolved in a different frame. Require identical arguments
    // including signed zero, even for this one evaluation, before using an earlier build.
    fn matches(self, other: Self) -> bool {
        let bits = |v: super::Vec3| [v.x, v.y, v.z].map(f64::to_bits);
        match (self, other) {
            (Self::Box(a, b), Self::Box(c, d)) => bits(a) == bits(c) && bits(b) == bits(d),
            (Self::Cylinder(a, b, r, h), Self::Cylinder(c, d, s, k)) => {
                bits(a) == bits(c) && bits(b) == bits(d) && r.to_bits() == s.to_bits() && h.to_bits() == k.to_bits()
            }
            _ => false,
        }
    }

    /// A pair uses the very same certified target and plain cutting tool as the
    /// worker. An input changed by a frame or re-evaluation is built afresh.
    pub(super) fn cylinder<'a>(
        self,
        ready: Option<Prepared<'a>>,
        f: &Feature,
        op: super::Operation,
    ) -> kernel::Result<(kernel::Body, Option<&'a PreparedCut>)> {
        if let Some(Prepared::Solid(p)) = ready
            && let Some(pair) = &p.pair
            && matches!(&p.input, Input::Primitive(args) if self.matches(*args))
            && !cancelled()
        {
            match pair {
                Pair::Source(id) if *id == f.id && op == super::Operation::NewBody => {
                    if let Some(body) = p.take_body() {
                        return Ok((body, None));
                    }
                }
                Pair::Tool(cut) if op == super::Operation::Cut && cut.feature == f.id => {
                    if let Some(body) = p.take_body() {
                        return Ok((body, Some(cut)));
                    }
                }
                _ => {}
            }
        }
        let b = self.take_or_build(ready)?;
        let b = if matches!(op, super::Operation::NewBody | super::Operation::Join) { b.with_cylinder_certificate(f.id)? } else { b };
        Ok((b, None))
    }

    pub(super) fn take_or_build(self, ready: Option<Prepared<'_>>) -> kernel::Result<kernel::Body> {
        if let Some(Prepared::Solid(p)) = ready
            && p.pair.is_none()
            && matches!(&p.input, Input::Primitive(args) if self.matches(*args))
            && let Some(body) = p.take_body()
        {
            #[cfg(test)]
            SOLIDS_TAKEN.with(|c| c.set(c.get() + 1));
            return Ok(body);
        }
        self.build()
    }
}

#[cfg(test)]
thread_local! {
    static CUTS_TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static EXTRUSIONS_TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static SOLIDS_TAKEN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[derive(Clone, Copy)]
enum Job {
    Primitive(Primitive),
    Extrusion,
}

enum Input {
    Primitive(Primitive),
    Extrusion(Box<super::extrude_inputs::Input>),
}

impl Input {
    fn build(&self) -> kernel::Result<Option<kernel::Body>> {
        match self {
            Self::Primitive(p) => p.build().map(Some),
            Self::Extrusion(e) => e.build(),
        }
    }
}

enum Pair {
    Source(u64),
    Tool(Box<PreparedCut>),
}

/// A successful raw boolean result, never a feature result. The actual operands
/// supply the lineage, including its names, once the timeline has selected them.
pub(super) struct PreparedCut {
    source: u64,
    feature: u64,
    component: u64,
    name: String,
    target: kernel::Body,
    tool: kernel::Body,
    rigor: kernel::rigor::Rigor,
    result: Mutex<Option<kernel::Body>>,
    used: kernel::result_versions::Used,
    deferred: bool,
    ms: f64,
}

fn cancelled() -> bool {
    kernel::watch::cancelled() || crate::progress::cancelled() || kernel::stop_token().is_some_and(|s| s.is_cancelled())
}

impl PreparedCut {
    fn target_is(&self, b: &super::ModelBody) -> bool {
        b.feature == self.source && b.component == self.component && b.name == self.name && !b.transferred && !b.envelope && b.body.same(&self.target)
    }

    pub(super) fn take(&self, target: &super::ModelBody, tools: &[super::Traced], validation: kernel::Validation) -> Option<kernel::Body> {
        let [tool] = tools else { return None };
        if validation != kernel::Validation::EachFeature
            || kernel::rigor::rigor() != self.rigor
            || !self.target_is(target)
            || !tool.body.same(&self.tool)
            || cancelled()
        {
            return None;
        }
        let result = self.result.lock().ok()?.take()?;
        for family in self.used.families() {
            kernel::result_versions::mark_family(family);
        }
        solidcraft_profile::record("doc", "cylinder cut taken", std::time::Duration::ZERO);
        #[cfg(test)]
        CUTS_TAKEN.with(|c| c.set(c.get() + 1));
        Some(result)
    }
}

pub(super) struct PreparedSolid {
    pair: Option<Pair>,
    input: Input,
    body: Mutex<Option<kernel::Body>>,
    used: kernel::result_versions::Used,
    pub(super) deferred: bool,
    pub(super) ms: f64,
}

impl PreparedSolid {
    /// A list of one body may still be an implicit scope. Require one explicit
    /// participant both in the definition and in the resolved read set.
    pub(super) fn reads_match(&self, doc: &Document, state: &ModelState, f: &Feature, reads: Option<&super::Reads>) -> bool {
        let Some(pair) = &self.pair else { return true };
        let Some(read) = reads.filter(|r| !r.import && r.sketches.is_empty() && r.extra == 0) else { return false };
        match pair {
            Pair::Source(id) => *id == f.id && read.bodies.is_empty() && f.body_names.first().is_some_and(|n| state.body(n).is_none()),
            Pair::Tool(cut) => {
                let [slot] = read.bodies.as_slice() else { return false };
                let [name] = f.participants.as_slice() else { return false };
                !f.has_implicit_boolean_targets()
                    && f.participant_features.is_empty()
                    && name == &cut.name
                    && f.id == cut.feature
                    && f.component == cut.component
                    && state.bodies.get(*slot).is_some_and(|b| cut.target_is(b) && doc.model_body_component(b) == cut.component)
                    && state.bodies.iter().filter(|b| b.name == *name).count() == 1
            }
        }
    }

    pub(super) fn work(&self) -> (f64, bool) {
        if let Some(Pair::Tool(c)) = &self.pair
            && c.result.lock().is_ok_and(|r| r.is_none())
        {
            return (self.ms + c.ms, self.deferred || c.deferred);
        }
        (self.ms, self.deferred)
    }

    fn take_body(&self) -> Option<kernel::Body> {
        let body = self.body.lock().ok()?.take()?;
        for family in self.used.families() {
            kernel::result_versions::mark_family(family);
        }
        Some(body)
    }

    pub(super) fn take_extrusion(&self, region: &super::Region2, start: f64, end: f64) -> Option<kernel::Body> {
        let Input::Extrusion(input) = &self.input else { return None };
        if cancelled() || !input.matches(region, start, end) {
            return None;
        }
        let body = self.take_body()?;
        #[cfg(test)]
        EXTRUSIONS_TAKEN.with(|c| c.set(c.get() + 1));
        Some(body)
    }

    pub(super) fn taken(&self) -> bool {
        self.body.lock().is_ok_and(|slot| slot.is_none())
    }
}

/// Transfer timelines cannot run component chains. Give independent primitive builds
/// to the same worker helper in bounded batches, without holding the whole design ahead.
#[derive(Default)]
pub(super) struct PrimitiveWave {
    workers: usize,
    limit: usize,
    through: usize,
    ready: HashMap<usize, PreparedSolid>,
}

impl PrimitiveWave {
    pub(super) fn new(doc: &Document, limit: usize) -> Self {
        let workers = available_cores().min(MAX_WORKERS);
        if workers < 2
            || doc.has_capture_position_timeline()
            || !crate::kernel_stamp::KernelKey::here().is_solidcore()
            || kernel::api::asked::active().is_some()
            || !doc.features.iter().take(limit).any(|f| !f.suppressed && matches!(f.kind, FeatureKind::BodyTransfer { .. }))
        {
            return Self::default();
        }
        Self { workers, limit, ..Self::default() }
    }

    pub(super) fn take(&mut self, i: usize, doc: &Document, vals: &BTreeMap<String, Value>) -> Option<PreparedSolid> {
        if i >= self.limit || kernel::watch::cancelled() || crate::progress::cancelled() {
            return None;
        }
        if i >= self.through {
            self.ready.clear();
            // Four features per worker cap the lookahead even for untrusted timelines.
            self.through = self.limit.min(i.saturating_add(4 * self.workers));
            let jobs: Vec<_> = doc
                .features
                .get(i..self.through)?
                .iter()
                .enumerate()
                .filter_map(|(j, f)| {
                    // A tool can be built before its target exists. Its arguments
                    // are checked bit for bit and the boolean still runs in order.
                    let job = if super::extrude_inputs::candidate(doc, i + j) {
                        Job::Extrusion
                    } else {
                        let previous = (i + j).checked_sub(1).and_then(|k| doc.features.get(k));
                        Job::Primitive(Primitive::independent(f, previous, vals)?)
                    };
                    Some((i + j, job))
                })
                .collect();
            if jobs.len() < 2 {
                return None;
            }
            let _span = solidcraft_profile::span("doc", "primitive wave");
            let end = self.through;
            let scope = crate::worker_scope::capture();
            let progress = crate::progress::current();
            let built = kernel::map_on_threads(&jobs, self.workers.min(jobs.len()), |&(index, job)| {
                crate::worker_scope::within(&scope, || {
                    crate::progress::watch_nested(progress.clone(), || {
                        if kernel::watch::cancelled() || crate::progress::cancelled() {
                            return None;
                        }
                        let input = match job {
                            Job::Primitive(p) => Input::Primitive(p),
                            Job::Extrusion => {
                                if cancelled() {
                                    return None;
                                }
                                let input = super::extrude_inputs::prepare(doc, vals, index)?;
                                if cancelled() {
                                    return None;
                                }
                                Input::Extrusion(Box::new(input))
                            }
                        };
                        // Only the raw call belongs to the feature. The real sketch
                        // records its own results and warnings on the timeline.
                        kernel::failure::clear();
                        let _ = kernel::result_versions::take_used();
                        let started = now();
                        let fast = kernel::rigor::rigor() == kernel::rigor::Rigor::Fast;
                        let ((body, deferred), worded) = kernel::api::rigor::within_retry(fast, || {
                            kernel::rigor::second_try(false, || kernel::validating(kernel::Validation::EachFeature, || input.build()))
                        });
                        let used = kernel::result_versions::take_used();
                        if worded {
                            return None;
                        }

                        let mut body = body.ok()??;
                        let ms = super::ms_since(started);
                        let next =
                            if matches!(job, Job::Primitive(Primitive::Cylinder(..))) { Self::pair(doc, vals, index, end, &mut body) } else { None };
                        let pair = next.as_ref().map(|(id, _)| Pair::Source(*id));
                        let here = PreparedSolid { input, pair, body: Mutex::new(Some(body)), used, deferred, ms };
                        Some((index, here, next.map(|(_, solid)| solid)))
                    })
                })
                .flatten()
            });
            for (index, here, next) in built.into_iter().flatten().flatten() {
                self.ready.insert(index, here);
                if let Some(next) = next {
                    self.ready.insert(index + 1, next);
                }
            }
        }
        self.ready.remove(&i)
    }

    // Only the next feature, inside this wave. No reference placement, wildcard,
    // implicit component scope, participant features, joined copy or removed tool.
    fn pair(
        doc: &Document,
        vals: &BTreeMap<String, Value>,
        index: usize,
        end: usize,
        source_body: &mut kernel::Body,
    ) -> Option<(u64, PreparedSolid)> {
        use super::{Kind, Operation, direction, point, val};
        let j = index.checked_add(1)?;
        if j >= end || cancelled() {
            return None;
        }
        let source = doc.features.get(index)?;
        let cut = doc.features.get(j)?;
        let [name] = source.body_names.as_slice() else { return None };
        let [participant] = cut.participants.as_slice() else { return None };
        if !matches!(source.kind, FeatureKind::Cylinder { operation: Operation::NewBody, .. })
            || name.trim().is_empty()
            || name.trim() != name
            || participant != name
            || !source.participants.is_empty()
            || !source.participant_features.is_empty()
            || source.component != cut.component
            || cut.suppressed
            || cut.keep_removed
            || !cut.participant_features.is_empty()
            || cut.has_implicit_boolean_targets()
            || !cut.body_names.is_empty()
            || !cut.face_names.is_empty()
            || !cut.edge_names.is_empty()
            || !cut.edge_refs.is_empty()
        {
            return None;
        }
        let FeatureKind::Cylinder { base, axis, radius, height, operation: Operation::Cut, references } = &cut.kind else { return None };
        if !references.is_empty() {
            return None;
        }
        let tool = Primitive::Cylinder(
            point(vals, base).ok()?,
            direction(vals, axis, "axis").ok()?,
            val(vals, radius, Kind::Length).ok()?,
            val(vals, height, Kind::Length).ok()?,
        );
        let target = source_body.clone().with_cylinder_certificate(source.id).ok()?;
        let rigor = kernel::rigor::rigor();
        let fast = rigor == kernel::rigor::Rigor::Fast;
        kernel::failure::clear();
        let _ = kernel::result_versions::take_used();
        let started = now();
        let ((made, deferred), worded) = kernel::api::rigor::within_retry(fast, || {
            kernel::rigor::second_try(false, || kernel::validating(kernel::Validation::EachFeature, || tool.build()))
        });
        let used = kernel::result_versions::take_used();
        let body = made.ok()?;
        let ms = super::ms_since(started);
        if worded || cancelled() {
            return None;
        }
        let started = now();
        let ((result, cut_deferred), worded) = kernel::api::rigor::within_retry(fast, || {
            kernel::rigor::second_try(false, || kernel::validating(kernel::Validation::EachFeature, || kernel::cut_in_turn(&target, &[&body])))
        });
        let cut_used = kernel::result_versions::take_used();
        let mut steps = result.ok()?;
        if worded || steps.len() != 1 || cancelled() {
            return None;
        }
        let result = steps.pop()??;
        *source_body = target.clone();
        let prepared = PreparedCut {
            source: source.id,
            feature: cut.id,
            component: cut.component,
            name: name.clone(),
            target,
            tool: body.clone(),
            rigor,
            result: Mutex::new(Some(result)),
            used: cut_used,
            deferred: cut_deferred,
            ms: super::ms_since(started),
        };
        Some((
            source.id,
            PreparedSolid {
                pair: Some(Pair::Tool(Box::new(prepared))),
                input: Input::Primitive(tool),
                body: Mutex::new(Some(body)),
                used,
                deferred,
                ms,
            },
        ))
    }
}

/// A pre-evaluated feature change from an independent component chain, ready to be spliced into
/// the sequential timeline via [`ModelState::with_relative`].
pub(super) struct PrefetchedChange {
    pub(super) cached: CachedEval<Change>,
    #[cfg(test)]
    pub(super) counts: cost_tests::Counts,
}

/// Pre-evaluated independent component feature changes, keyed by `(feature_id, relative_key)`.
#[derive(Default)]
pub(super) struct PrefetchedComponents {
    by_key: HashMap<(u64, u64), PrefetchedChange>,
}

impl PrefetchedComponents {
    pub(super) fn get(&self, feature: u64, relative_key: u64) -> Option<&PrefetchedChange> {
        self.by_key.get(&(feature, relative_key))
    }
}

#[cfg(test)]
thread_local! {
    /// Forces [`available_cores`] to return this many cores on this thread: 1 so tests can compare
    /// parallel cold evaluation against an otherwise identical sequential run (with caching still
    /// enabled), or more so tests of the work done ahead of the timeline run it on any machine.
    static FORCED_CORES: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// Feature changes [`prefetch_components`] worked out ahead of the timeline for this thread.
    static PREFETCHED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Runs `f` with [`available_cores`] giving `cores` on this thread.
#[cfg(test)]
pub(super) fn with_cores<R>(cores: usize, f: impl FnOnce() -> R) -> R {
    let prev = FORCED_CORES.with(|forced| forced.replace(Some(cores)));
    struct Restore(Option<usize>);
    impl Drop for Restore {
        fn drop(&mut self) {
            FORCED_CORES.with(|forced| forced.set(self.0));
        }
    }
    let _restore = Restore(prev);
    f()
}

#[cfg(test)]
fn without_parallel<R>(f: impl FnOnce() -> R) -> R {
    with_cores(1, f)
}

pub(super) fn available_cores() -> usize {
    #[cfg(test)]
    if let Some(cores) = FORCED_CORES.with(std::cell::Cell::get) {
        return cores;
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        std::thread::available_parallelism().map(usize::from).unwrap_or(1)
    }
    #[cfg(target_arch = "wasm32")]
    {
        1
    }
}

/// Exact [`EvalKey::reads`] cache key for a non-empty [`FeatureKind::Import`] feature whose model
/// before it gives `depth` ([`depth_digest`]: not 0 past the naming depth limit).
pub(super) fn import_reads_key(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    f: &Feature,
    shared_ctx: u64,
    digests: &ImportDigests,
    depth: u64,
) -> u64 {
    let local = fingerprint(doc, 0, f, vals, false, digests) ^ depth;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    "import-reads".hash(&mut h);
    own_inputs(doc, vals, f, local, shared_ctx, digests, &mut h);
    h.finish()
}

enum ImportPayload<'a> {
    /// `saved`: the product tree the feature kept ([`kernel::step_import_of_design`]).
    Step {
        step: Arc<str>,
        digest: u64,
        mode: kernel::StepReadMode,
        saved: &'a [kernel::StepNode],
    },
    Records {
        records: kernel::SharedRecords,
        digest: u64,
    },
}

impl ImportPayload<'_> {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Step { step: a, digest: da, mode: ma, saved: sa }, Self::Step { step: b, digest: db, mode: mb, saved: sb }) => {
                da == db && ma == mb && a.len() == b.len() && (Arc::ptr_eq(a, b) || a.as_ref() == b.as_ref()) && sa == sb
            }
            (Self::Records { records: a, digest: da }, Self::Records { records: b, digest: db }) => da == db && a == b,
            _ => false,
        }
    }
}

struct ImportJob<'a> {
    payload: ImportPayload<'a>,
    features: Vec<u64>,
}

/// Pre-decode independent cold [`FeatureKind::Import`] features in parallel across worker threads.
///
/// Skips features that are suppressed, rolled back, at or past `limit`, already cached in `cache`,
/// present in `primed`/`rolled_results`, or unchanged in `prev_results`. Identical STEP or
/// [`kernel::ImportRecords`] payloads are decoded once and shared across all matching features.
/// Errors and cancelled items are omitted so the main sequential loop handles them identically.
#[allow(clippy::too_many_arguments)]
pub(super) fn prefetch_imports(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    prev_results: &[FeatureResult],
    subset_imports: &BTreeSet<u64>,
    prev_import_digests: &ImportDigests,
    import_digests: &ImportDigests,
    cache: &Mutex<EvalCache>,
    primed: &[Primed],
    rolled_results: &HashMap<u64, (u64, Option<u64>, FeatureResult)>,
    ctx: u64,
    previous_context: u64,
    shared_ctx: u64,
    validation: kernel::Validation,
    no_cache: bool,
    limit: usize,
    cancelled: bool,
) -> PreparedImports {
    if no_cache || cancelled || limit == 0 {
        return PreparedImports::default();
    }
    let cores = available_cores();
    if cores <= 1 {
        return PreparedImports::default();
    }
    let same_ctx = same_context_but_checks(previous_context, ctx, validation);
    // Whether the model before an import is past the naming depth limit is in the key it is
    // replayed by ([`depth_digest`]): read here from the model before it in the last evaluation,
    // where the timeline will most likely find it again. Past the limit (a model whose bodies were
    // named through some 400 features), a key without it never found the import's change, and
    // every edit that changed the design's components read every later import's file ahead for
    // nothing. A guess the evaluation proves wrong reads one file ahead for nothing, or leaves it
    // to the timeline: never a wrong result.
    let last = std::cell::OnceCell::new();
    let depth_before = |id: u64| {
        let last: &HashMap<u64, usize> = last.get_or_init(|| prev_results.iter().enumerate().map(|(j, r)| (r.id, j)).collect());
        let before = last.get(&id).and_then(|j| j.checked_sub(1)).and_then(|j| prev_results.get(j));
        before.map_or(0, |r| depth_digest(along::Along::of(&r.state, &doc.body_components).past_limit()))
    };
    let mut jobs: Vec<ImportJob> = Vec::new();
    let mut by_digest: HashMap<(Option<kernel::StepReadMode>, u64, usize), Vec<usize>> = HashMap::new();
    let cache_guard = cache.lock().ok();
    for (i, f) in doc.features.iter().enumerate().take(limit) {
        if f.suppressed || subset_imports.contains(&f.id) {
            continue;
        }
        let FeatureKind::Import { step, records, body_index, components, .. } = &f.kind else {
            continue;
        };
        // A selected read is made by the main loop, which knows the selection.
        if body_index.is_some() || (records.is_none() && step.is_empty()) {
            continue;
        }
        // Skip imports that are already reusable from the previous evaluation, primed results,
        // rolled-back results, or the change cache so warm edits do zero redundant decoding.
        let prev_reusable = same_ctx
            && prev_results.get(i).is_some_and(|old| old.id == f.id && !old.skipped && !old.stale && !old.unkept && old.error.is_none())
            && match records {
                Some(r) => prev_import_digests.records_digest(f.id, r).is_some(),
                None => prev_import_digests.get(f.id, step).is_some(),
            };
        if prev_reusable {
            continue;
        }
        if primed.iter().any(|p| p.results.get(f.id).is_some()) || rolled_results.get(&f.id).is_some_and(|(c, _, _)| *c == ctx) {
            continue;
        }
        // An import's change is held for its feature outside the other changes
        // ([`EvalCache::imports`]); the main loop finds it there, so look where it looks: a live
        // preview also takes the change of a mode that checks ([`checked_contexts`]), unless it is
        // kept with an error: the timeline refuses that one and reads the file.
        let depth = depth_before(f.id);
        let held = |shared: u64, checked: bool| {
            let reads_key = import_reads_key(doc, vals, f, shared, import_digests, depth);
            cache_guard.as_ref().and_then(|m| m.peek_change(reads_key)).is_some_and(|c| !checked || c.error.is_none())
        };
        if held(shared_ctx, false) || checked_contexts(validation).any(|mode| held(shared_ctx ^ mode, true)) {
            continue;
        }
        let (bucket_key, payload) = match records {
            Some(r) => {
                let d = import_digests.records_digest(f.id, r).unwrap_or(0);
                ((None, d, r.bodies.len()), ImportPayload::Records { records: r.clone(), digest: d })
            }
            None => {
                let d = import_digests.get(f.id, step).unwrap_or(0);
                let mode = f.step_read_mode();
                ((Some(mode), d, step.len()), ImportPayload::Step { step: step.clone(), digest: d, mode, saved: components })
            }
        };
        let existing = by_digest.get(&bucket_key).and_then(|indices| indices.iter().copied().find(|&idx| jobs[idx].payload.same(&payload)));
        if let Some(idx) = existing {
            jobs[idx].features.push(f.id);
        } else {
            let idx = jobs.len();
            jobs.push(ImportJob { payload, features: vec![f.id] });
            by_digest.entry(bucket_key).or_default().push(idx);
        }
    }
    drop(cache_guard);
    // Single unique import uses full inner parallelism directly in the main loop (unless shared by
    // multiple features, in which case decoding once avoids duplicate payload hashing).
    let total_features: usize = jobs.iter().map(|j| j.features.len()).sum();
    if jobs.is_empty() || (jobs.len() == 1 && total_features <= 1) {
        return PreparedImports::default();
    }
    #[cfg(test)]
    cost_tests::count(|c| c.imports_prefetched += jobs.len());
    let outer = cores.min(MAX_WORKERS).min(jobs.len());
    let inner = (cores / outer.max(1)).clamp(1, 8);
    let decoded = kernel::map_on_threads(&jobs, outer, |job| -> Option<PreparedImport> {
        if kernel::watch::cancelled() {
            return None;
        }
        match &job.payload {
            ImportPayload::Step { step, mode, saved, .. } => {
                let imp = kernel::step_import_of_design(step, Some(inner), None, *mode, saved).ok()?;
                if kernel::watch::cancelled() {
                    return None;
                }
                let digest = crate::config::payload_digest(step);
                Some((imp, digest))
            }
            ImportPayload::Records { records, .. } => {
                let imp = kernel::records_import_shared_with_workers(records, inner).ok()?;
                if kernel::watch::cancelled() {
                    return None;
                }
                let digest = solidcraft_kernel::records_digest(records).ok()?.sha256.clone();
                Some((imp, digest))
            }
        }
    });
    let mut by_feature = HashMap::with_capacity(total_features);
    for (job, res) in jobs.iter().zip(decoded) {
        let Some(Some(prepared)) = res else { continue };
        for &fid in &job.features {
            by_feature.insert(fid, prepared.clone());
        }
    }
    PreparedImports { by_feature }
}

/// Whether `kind` is one of the feature kinds that [`Feature::reads`] can isolate for relative
/// replay (or [`FeatureKind::Import`], which can seed a component's isolated chain).
fn relative_chain_candidate(kind: &FeatureKind) -> bool {
    // A through-all extrude with no targets reads every body of the design, which a chain of one
    // component's does not hold: the timeline would not take its change.
    if matches!(kind, FeatureKind::Extrude { extent, targets, .. } if targets.is_empty() && (extent.through_all || extent.through_all2)) {
        return false;
    }
    matches!(
        kind,
        FeatureKind::Import { .. }
            | FeatureKind::Box { .. }
            | FeatureKind::Cylinder { .. }
            | FeatureKind::Sphere { .. }
            | FeatureKind::Torus { .. }
            | FeatureKind::Cone { .. }
            | FeatureKind::Wedge { .. }
            | FeatureKind::Coil { sketch: None, axis_ref: None, .. }
            | FeatureKind::Sketch { .. }
            | FeatureKind::Extrude { .. }
            | FeatureKind::Revolve { .. }
            | FeatureKind::Fillet { .. }
            | FeatureKind::Chamfer { .. }
            | FeatureKind::Combine { .. }
            | FeatureKind::Move { rotate_about: None, .. }
            | FeatureKind::Pattern { .. }
            | FeatureKind::SurfaceBoundary { .. }
    )
}

struct ComponentStep<'a> {
    feature: &'a Feature,
    reserved: crate::ReservedBodyNames,
}

struct ComponentChain<'a> {
    steps: Vec<ComponentStep<'a>>,
}

/// Pre-evaluate independent per-component parametric feature chains in parallel during a cold
/// rebuild, emitting verified [`Relative`] changes keyed by `(feature_id, relative_key)`.
///
/// Only runs when at least two distinct components have eligible cold non-import features and no
/// body-transfer features are present, and only for the features before the naming depth limit
/// (`MAX_DEPTH - 1`); with sheet metal, only for the features before the first sheet metal
/// feature. Each chain runs on an isolated `ModelState` and stops at the first feature that
/// fails, fails SMLib validation, or cannot form a [`Relative`] change.
#[allow(clippy::too_many_arguments)]
pub(super) fn prefetch_components(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    param_errors: &BTreeMap<String, String>,
    prev_results: &[FeatureResult],
    subset_imports: &BTreeSet<u64>,
    empty: &Arc<ModelState>,
    frame_bodies: &Arc<Mutex<FrameBodies>>,
    cache: &Mutex<EvalCache>,
    import_digests: &ImportDigests,
    constructions: &[usize],
    component_digests: &ComponentDigests,
    envelopes: &HashSet<u64>,
    carried: Option<&overlap::Carried>,
    prepared_imports: &PreparedImports,
    validation: kernel::Validation,
    heal: bool,
    ctx: u64,
    previous_context: u64,
    shared_ctx: u64,
    no_cache: bool,
    limit: usize,
    cancelled: bool,
) -> PrefetchedComponents {
    if no_cache || cancelled || limit == 0 || doc.components.len() <= 1 {
        return PrefetchedComponents::default();
    }
    let cores = available_cores();
    if cores <= 1 {
        return PrefetchedComponents::default();
    }
    // Body transfers and capture-position timelines can alter cross-component ownership or
    // mid-timeline occurrence transforms; leave those timelines to sequential evaluation.
    if doc.has_capture_position_timeline()
        || doc.features.iter().take(limit).any(|f| !f.suppressed && matches!(f.kind, FeatureKind::BodyTransfer { .. }))
    {
        return PrefetchedComponents::default();
    }
    // A chain starts from an empty model and each feature names one level deeper at most, so the
    // features before `MAX_DEPTH - 1` stay below the naming depth limit (`depth_digest` 0) there;
    // the timeline takes a change only where its key, with its own depth, is the same (#29805).
    let limit = limit.min(crate::naming::MAX_DEPTH - 1);
    // A sheet metal feature makes the model's sheets, and with sheets in the model no feature
    // takes a relative change (`Feature::reads`): only the features before the first one can.
    let limit = doc.features.iter().take(limit).position(|f| !f.suppressed && f.kind.is_sheet()).unwrap_or(limit);
    // Find the earliest potentially cold feature index.
    // A live preview evaluates a copy of the design's model without the checks, so its context is
    // never the one the results were made in, though the timeline takes them as they are: a
    // preview must not take the whole design for cold. (Every chain was evaluated again beside
    // each preview, and one with an import in it read the import's file again, #42602.)
    let same_ctx = same_context_but_checks(previous_context, ctx, validation);
    let first_cold = if !same_ctx || prev_results.is_empty() {
        0
    } else {
        doc.features
            .iter()
            .enumerate()
            .take(limit)
            .position(|(i, f)| prev_results.get(i).is_none_or(|old| old.id != f.id || old.stale || old.unkept))
            .unwrap_or(limit)
    };
    if first_cold >= limit {
        return PrefetchedComponents::default();
    }
    let carried_component = carried.and_then(|c| component_digests.feature_component.get(&c.id).copied());
    let mut blocked_components: HashSet<u64> = HashSet::new();
    if let Some(c) = carried_component {
        blocked_components.insert(c);
    }
    let mut reserved = doc.reserved_body_names.clone();
    let mut by_comp: BTreeMap<u64, Vec<ComponentStep<'_>>> = BTreeMap::new();
    for (i, f) in doc.features.iter().enumerate().take(limit) {
        if f.suppressed {
            reserved.extend(f.body_names.iter().map(|n| n.trim()).filter(|n| !n.is_empty()).map(str::to_string));
            continue;
        }
        if subset_imports.contains(&f.id) {
            blocked_components.insert(f.component);
            continue;
        }
        if i < first_cold {
            // Components that already have prefix state before `first_cold` are excluded so every
            // worker chain starts cleanly from an empty component state.
            blocked_components.insert(f.component);
            continue;
        }
        if same_ctx && prev_results.get(i).is_some_and(|old| old.id == f.id && !old.skipped && !old.stale && !old.unkept && old.error.is_none()) {
            // Components whose results are already cached from the previous evaluation (such as
            // valid components after a failing feature in a partial model cache) are skipped.
            blocked_components.insert(f.component);
            continue;
        }
        if blocked_components.contains(&f.component) {
            continue;
        }
        if !relative_chain_candidate(&f.kind) {
            // Stop collecting this component once it hits an unsupported feature; earlier features
            // already collected in this component can still pre-evaluate.
            blocked_components.insert(f.component);
            continue;
        }
        by_comp.entry(f.component).or_default().push(ComponentStep { feature: f, reserved: reserved.clone() });
    }
    let chains: Vec<ComponentChain<'_>> = by_comp
        .into_values()
        .filter(|steps| steps.iter().any(|s| !matches!(s.feature.kind, FeatureKind::Import { .. })))
        .map(|steps| ComponentChain { steps })
        .collect();
    if chains.len() < 2 {
        return PrefetchedComponents::default();
    }
    let progress = crate::progress::current();
    let outer = cores.min(MAX_WORKERS).min(chains.len());
    // Workers start with no file scope: they run in the caller's, so the reads a chain makes
    // (a sketch text's font file) stay inside it.
    let carried = crate::worker_scope::capture();
    let run_chain = |chain: &ComponentChain<'_>| {
        crate::worker_scope::within(&carried, || {
            crate::progress::watch_nested(progress.clone(), || {
                eval_component_chain(
                    doc,
                    vals,
                    param_errors,
                    empty,
                    frame_bodies,
                    cache,
                    import_digests,
                    constructions,
                    component_digests,
                    envelopes,
                    prepared_imports,
                    validation,
                    heal,
                    ctx,
                    shared_ctx,
                    chain,
                )
            })
        })
    };
    #[cfg(not(test))]
    let results = kernel::map_on_threads(&chains, outer, run_chain);
    // The imports a chain read on its worker, counted on this thread.
    #[cfg(test)]
    let results: Vec<_> = kernel::map_on_threads(&chains, outer, |chain| {
        let (entries, work) = cost_tests::measure(|| run_chain(chain));
        (entries, work.imports_read)
    })
    .into_iter()
    .map(|r| {
        r.map(|(entries, read)| {
            cost_tests::count(|c| c.imports_prefetched += read);
            entries
        })
    })
    .collect();
    let mut by_key = HashMap::new();
    for entries in results.into_iter().flatten().flatten() {
        for (k, v) in entries {
            by_key.insert(k, v);
        }
    }
    #[cfg(test)]
    PREFETCHED.with(|n| n.set(n.get() + by_key.len()));
    PrefetchedComponents { by_key }
}

#[allow(clippy::too_many_arguments)]
fn eval_component_chain(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    param_errors: &BTreeMap<String, String>,
    empty: &Arc<ModelState>,
    frame_bodies: &Arc<Mutex<FrameBodies>>,
    cache: &Mutex<EvalCache>,
    import_digests: &ImportDigests,
    constructions: &[usize],
    component_digests: &ComponentDigests,
    envelopes: &HashSet<u64>,
    prepared_imports: &PreparedImports,
    validation: kernel::Validation,
    heal: bool,
    ctx: u64,
    shared_ctx: u64,
    chain: &ComponentChain<'_>,
) -> Vec<((u64, u64), PrefetchedChange)> {
    let mut emitted = Vec::new();
    let feature_component = &component_digests.feature_component;
    let mut state = Arc::new(ModelState { reserved_body_names: doc.reserved_body_names.clone(), ..(**empty).clone() });
    // The model as it was before each feature ran (by feature id), for the features a pattern
    // copies: a copy of a source whose own result changed the model it is built against is built
    // where the source was built (see `replay`).
    let mut before_states: SourceStates = SourceStates::new();
    // The rows of its bodies ([`along::Along`]), and the bodies whose owners are marked.
    let (mut along, mut marked) = (along::Along::default(), BodyList::new());
    let components = FeatureComponents::new(doc);
    for step in &chain.steps {
        if kernel::watch::cancelled() || crate::progress::cancelled() {
            break;
        }
        let f = step.feature;
        if param_names(f).iter().any(|n| param_errors.contains_key(n)) {
            break;
        }
        if state.reserved_body_names != step.reserved {
            Arc::make_mut(&mut state).reserved_body_names.clone_from(&step.reserved);
        }
        // The model as it was before this feature ran: a pattern that copies this feature builds
        // the copy where the feature was built, when the model it is built against no longer
        // holds what the feature was built from (see `replay`).
        before_states.insert(f.id, state.clone());
        let along = along.at(&state, &doc.body_components);
        let start = Start { state: &state, along, digest: state.digest_along(along) };
        let key = EvalKey::from_start(doc, vals, f, 0, ctx, shared_ctx, start, import_digests, constructions, component_digests, &components);
        let Some(reads) = key.reads.as_ref() else {
            break;
        };
        let read = &reads.read;
        if !read.import && key.relative.is_none() {
            break;
        }
        // If `cache` already holds a reusable change for this step, advance our isolated state
        // without recomputing or perturbing `EvalCache::hits` so later cold steps in the same
        // component can still run in parallel.
        let held = |key: &EvalKey| {
            let reads = key.reads.as_ref()?;
            let m = cache.lock().ok()?;
            if reads.read.import {
                // An import's change is held for its feature ([`EvalCache::imports`]).
                m.peek_change(reads.key(f, start)).cloned()
            } else {
                m.changes.map.get(&key.relative?).map(|s| s.value.clone())
            }
        };
        let cached_change = held(&key).or_else(|| {
            // A live preview takes an import's from a mode that checks too, as the timeline does.
            checked_contexts(validation).filter(|_| read.import).find_map(|mode| {
                let checked = EvalKey::from_start(
                    doc,
                    vals,
                    f,
                    0,
                    ctx ^ mode,
                    shared_ctx ^ mode,
                    start,
                    import_digests,
                    constructions,
                    component_digests,
                    &components,
                );
                held(&checked).filter(|c| c.error.is_none())
            })
        });
        if let Some(c) = cached_change {
            let replayed = if read.import { state.with_change(&c.state, f.id) } else { state.with_relative(along, &c.state, f.id) };
            let Some(mut next) = replayed else { break };
            let stamp_key = key.relative.filter(|_| !read.import).unwrap_or_else(|| reads.key(f, start));
            stamp_local(doc, vals, &state, along, &mut next, f, stamp_key, &mut marked, envelopes, feature_component);
            state = Arc::new(next);
            continue;
        }
        // The timeline drops a repair it knows by its digest alone before it reads the file again,
        // which changes this import's key and every one after it: nothing made here would be taken.
        if read.import && import_digests.has_digest_only_heal(f.id) {
            break;
        }
        let Ok(None) = with_named_face_points(doc, vals, &state, f) else {
            break;
        };
        let mut next = (*state).clone();
        next.reserved_body_names.clone_from(&step.reserved);
        next.frame_bodies = Arc::downgrade(frame_bodies);
        next.fingerprint_texts = Arc::downgrade(&import_digests.texts);
        next.bodies_as_before();
        let mut warning = None;
        let mut import_report = None;
        let mut repair = None;
        let _ = kernel::result_versions::take_used();
        let t0 = now();
        let run_step = || {
            let r = kernel::guard(&f.name, || {
                let _val_guard = EvalValidationGuard::new(validation);
                let (r, deferred) = kernel::validating(validation, || {
                    IMPORT_HEALS.with(|h| *h.borrow_mut() = import_digests.heals(f.id).cloned());
                    IMPORT_LAST.with(|l| *l.borrow_mut() = import_digests.last.get(&f.id).cloned());
                    // Only relative-key features reach this path. Replays that read an
                    // object-relative seed have no relative key and use the full timeline.
                    let history = ReplayHistory { doc, results: &[], empty, read_slots: &[] };
                    let r = eval_feature(
                        doc,
                        vals,
                        f,
                        &mut next,
                        &mut warning,
                        &mut import_report,
                        &mut repair,
                        heal,
                        None,
                        prepared_imports.get(f.id).map(Prepared::Import),
                        None,
                        &history,
                        Some(&before_states),
                    );
                    IMPORT_HEALS.with(|h| *h.borrow_mut() = None);
                    IMPORT_LAST.with(|l| *l.borrow_mut() = None);
                    r
                });
                r.map_err(|e| kernel::KernelError::Failed(e.in_feature(&f.name).to_string()))?;
                if deferred {
                    check_kept(&state, &next)?;
                }
                Ok(())
            });
            if r.is_ok() {
                let thin = matches!(&f.kind, FeatureKind::Extrude { thin: Some(_), .. });
                for (sketch, sel) in f.kind.profile_sels() {
                    if let (false, Some(ss)) = (thin, state.sketch(sketch)) {
                        for note in crate::profile_fallback_notes(ss, sel).into_iter().chain(crate::crossing_loop_notes(ss, sel, f)) {
                            append_warning(&mut warning, note);
                        }
                    }
                }
                track_altered_sheets(&state, &mut next, f, &mut warning);
                note_join_apart(doc, &state, &next, f, &mut warning);
                note_cut_cavity(doc, &state, &next, f, &mut warning);
            }
            r.and_then(|()| {
                absorb_sheet_cuts(doc, vals, &state, &mut next, f, validation, &mut warning).map_err(|e| kernel::KernelError::Failed(e.to_string()))
            })
            // Only once the cut is kept: a refused sheet cut leaves the bodies in the model.
            .map(|()| note_cut_removed(doc, &state, &next, f, &mut warning))
        };
        #[cfg(test)]
        let (r, counts) = cost_tests::measure(run_step);
        #[cfg(not(test))]
        let r = {
            let mut run_step = run_step;
            run_step()
        };
        if r.is_err() || kernel::watch::cancelled() || crate::progress::cancelled() {
            break;
        }
        let ms = super::ms_since(t0);
        let Some(change) = next.change_from(&state, f, read) else {
            break;
        };
        if read.import {
            // No change carries an import step's work to the main loop: count it with the chain.
            #[cfg(test)]
            cost_tests::add(counts);
            // Stage 1 already decoded the import payload; advance local state so subsequent
            // parametric features in this component can pre-evaluate, and let the main loop apply
            // the import itself in microseconds.
            stamp_local(doc, vals, &state, along, &mut next, f, reads.key(f, start), &mut marked, envelopes, feature_component);
            state = Arc::new(next);
            continue;
        }
        if change.relative().is_none() {
            break;
        }
        let Some(rel_key) = key.relative else {
            break;
        };
        let results = Some(kernel::result_versions::take_used());
        let cached = CachedEval {
            error: None,
            error_code: None,
            failed_itself: false,
            warning,
            import_report,
            repair,
            lost_projections: None,
            refused_faces: None,
            tries_cut: false,
            ms,
            state: change,
            unchecked: None,
            results,
        };
        emitted.push((
            (f.id, rel_key),
            PrefetchedChange {
                cached,
                #[cfg(test)]
                counts,
            },
        ));
        stamp_local(doc, vals, &state, along, &mut next, f, rel_key, &mut marked, envelopes, feature_component);
        state = Arc::new(next);
    }
    emitted
}

/// Stamp `next`, what `f` made of `before` (`along`: the rows of its bodies), as the timeline does.
/// `marked` holds the bodies of the last state of the chain stamped so.
#[allow(clippy::too_many_arguments)]
fn stamp_local(
    doc: &Document,
    vals: &BTreeMap<String, Value>,
    before: &Arc<ModelState>,
    along: &along::Along,
    next: &mut ModelState,
    f: &Feature,
    stamp_key: u64,
    marked: &mut BodyList,
    envelopes: &HashSet<u64>,
    feature_component: &HashMap<u64, u64>,
) {
    let mats = own_copies(doc, vals, before, f).unwrap_or_default();
    let mats = match &f.kind {
        FeatureKind::Pattern { features, bodies, components, .. }
            if bodies.is_empty() && components.is_empty() && !doc.is_component_pattern(f.id) =>
        {
            copy_instances(doc, vals, before, f, features, &mats).unwrap_or(mats)
        }
        FeatureKind::Mirror { features, bodies, .. } if bodies.is_empty() => copy_instances(doc, vals, before, f, features, &mats).unwrap_or(mats),
        _ => mats,
    };
    let named = naming_feature(vals, f);
    next.stamp(doc, before, along, &named, stamp_key, mats);
    next.mark_owners(marked, envelopes, &doc.body_components, feature_component);
    marked.clone_from(&next.bodies);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BodyName, Model, Operation, Position, ThreadInfo};
    use cad_values::Vec3;

    type BodySnap = (String, u64, u64, usize, u64, u64, Vec<String>);
    type ResultSnap = (u64, Option<String>, Option<String>, bool);

    fn eval_snapshot(model: &Model) -> (Vec<ResultSnap>, Vec<BodySnap>, Vec<ThreadInfo>, usize) {
        let results = model.results.iter().map(|r| (r.id, r.error.clone(), r.warning.clone(), r.skipped)).collect();
        let st = model.state();
        let bodies = st
            .bodies
            .iter()
            .map(|b| {
                let m = kernel::measure(&b.body).unwrap();
                (b.name.clone(), b.key, b.component, m.faces, m.volume.to_bits(), m.area.to_bits(), (*crate::naming::face_names(b)).clone())
            })
            .collect();
        (results, bodies, st.threads.clone(), model.last_recomputed)
    }

    fn step_box(origin: Vec3, size: Vec3, name: &str) -> Arc<str> {
        let solid = kernel::box_solid(origin, origin + size).unwrap();
        kernel::step_export(&[&solid], name).unwrap().into()
    }

    fn records_box(origin: Vec3, size: Vec3, name: &str) -> kernel::SharedRecords {
        let brep = kernel::box_solid(origin, origin + size).unwrap().try_record().unwrap().clone();
        let face_origin = (0..brep.faces.len() as u64).collect();
        kernel::SharedRecords::new(kernel::ImportRecords::new(
            vec![kernel::RecordBody {
                name: name.into(),
                path: Vec::new(),
                instance: None,
                color: None,
                paint: None,
                hidden: false,
                placement: None,
                brep: Some(brep),
                face_origin,
                sheet: false,
                copy_of: None,
                mesh: None,
                unchecked_faces: Vec::new(),
                own_form: None,
            }],
            vec![kernel::StepNode {
                name: name.into(),
                occurrence: None,
                transform: crate::IDENTITY,
                metadata: Default::default(),
                bodies: vec![0],
                items: Vec::new(),
                left_out: Vec::new(),
                children: Vec::new(),
            }],
            Vec::new(),
            "test".into(),
        ))
    }

    /// Cold multi-component assembly combining STEP imports (including duplicate payloads, name
    /// collisions, carried face names, cosmetic threads), ImportRecords, and independent
    /// parametric component chains (Box -> Cylinder Cut -> Chamfer / Fillet): parallel cold
    /// evaluation must match sequential (`no_cache`) bit-for-bit across validation modes, and
    /// `Model::saved` + `Model::adopt` must round-trip identically.
    #[test]
    fn parallel_cold_assembly_eval_is_bit_exact_with_sequential_and_roundtrips_saved() {
        let mut doc = Document::new("parallel assembly parity");
        let shared_step = step_box(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0), "SharedBlock");

        // 4 STEP-imported components (two sharing the exact same payload and colliding body name).
        for k in 0..4 {
            let comp = doc.add_component(Some(&format!("ImpComp{k}")), 0).unwrap();
            let step = if k < 2 {
                shared_step.clone()
            } else {
                step_box(Vec3::new(k as f64 * 25.0, 0.0, 0.0), Vec3::new(10.0 + k as f64, 12.0, 8.0), &format!("Imp{k}"))
            };
            let kind = FeatureKind::Import {
                file: format!("imp_{k}.step"),
                step,
                components: Vec::new(),
                skip: Vec::new(),
                records: None,
                body_index: None,
            };
            let fid = doc.add_feature(kind, Some(&format!("Import{k}"))).unwrap();
            let f = doc.feature_mut(fid).unwrap();
            f.component = comp;
            f.body_names = vec![if k < 2 { "SharedBlock".into() } else { format!("ImpBody{k}") }];
            if k == 2 {
                f.link_faces = vec![vec!["F1:top".into(), "F1:bottom".into()]].into();
                f.link_threads = vec![vec![ThreadInfo {
                    feature: 0,
                    body: String::new(),
                    designation: "M6".into(),
                    major_diameter: 6.0,
                    radius: 3.0,
                    pitch: 1.0,
                    internal: true,
                    axis_point: Vec3::new(55.0, 5.0, 0.0),
                    axis: solidcraft_geom::UnitVec3::new(Vec3::Z).unwrap(),
                    start: 0.0,
                    end: 8.0,
                    series: crate::thread_forms::default_series(),
                    class: None,
                    hand: crate::thread_forms::ThreadHand::default(),
                    starts: 1,
                }]];
            }
        }

        // 2 ImportRecords components.
        for k in 0..2 {
            let comp = doc.add_component(Some(&format!("RecComp{k}")), 0).unwrap();
            let rec = records_box(Vec3::new(120.0 + k as f64 * 25.0, 0.0, 0.0), Vec3::new(12.0, 8.0 + k as f64, 6.0), &format!("Rec{k}"));
            let kind = FeatureKind::Import {
                file: format!("rec_{k}.cadir"),
                step: Arc::from(""),
                components: Vec::new(),
                skip: Vec::new(),
                records: Some(rec),
                body_index: None,
            };
            let fid = doc.add_feature(kind, Some(&format!("RecImport{k}"))).unwrap();
            let f = doc.feature_mut(fid).unwrap();
            f.component = comp;
            f.body_names = vec![format!("RecBody{k}")];
        }

        // 4 independent parametric components: Box -> Cylinder Cut -> Chamfer (pinned body names).
        for k in 0..4 {
            let comp = doc.add_component(Some(&format!("ParamComp{k}")), 0).unwrap();
            let x0 = 200.0 + k as f64 * 40.0;
            let body_name = format!("ParamBody{k}");
            let b_id = doc
                .add_feature(
                    FeatureKind::Box {
                        corner: crate::point_expr(Vec3::new(x0, 0.0, 0.0)),
                        length: "20".into(),
                        width: "20".into(),
                        height: format!("{}", 10 + k * 2).into(),
                        operation: Operation::NewBody,
                        centred: false,
                        turn: None,
                    },
                    Some(&format!("Box{k}")),
                )
                .unwrap();
            let bf = doc.feature_mut(b_id).unwrap();
            bf.component = comp;
            bf.body_names = vec![body_name.clone()];

            let c_id = doc
                .add_feature(
                    FeatureKind::Cylinder {
                        base: crate::point_expr(Vec3::new(x0 + 10.0, 10.0, -1.0)),
                        axis: crate::point_expr(Vec3::Z),
                        radius: "3".into(),
                        height: "30".into(),
                        operation: Operation::Cut,
                        references: Vec::new(),
                    },
                    Some(&format!("HoleCut{k}")),
                )
                .unwrap();
            let cf = doc.feature_mut(c_id).unwrap();
            cf.component = comp;
            cf.participants = vec![body_name.clone()];

            let ch_id = doc
                .add_feature(
                    FeatureKind::Chamfer {
                        edges: vec![Position(Vec3::new(x0 + 10.0, 0.0, (10 + k * 2) as f64))],
                        distance: "1".into(),
                        distance2: None,
                        angle: None,
                        flip: false,
                        body: Some(BodyName(body_name)),
                        tangent_chain: false,
                        measure: crate::ChamferMeasure::NEW,
                        corner: crate::ChamferCorner::Mitre,
                        overflow: crate::FilletOverflow::NEW_CHAMFER,
                    },
                    Some(&format!("Chamfer{k}")),
                )
                .unwrap();
            doc.feature_mut(ch_id).unwrap().component = comp;
        }

        for validation in [kernel::Validation::EachStep, kernel::Validation::EachFeature] {
            // Sequential baseline with caching enabled (identical cache keys & Relative stamping).
            let mut sequential = Model::new();
            sequential.set_validation(validation);
            let seq_counts = cost_tests::counted(|| without_parallel(|| sequential.evaluate(&doc)));

            // Full from-scratch baseline (`no_cache = true`, skips cache & Relative stamping).
            let mut no_cache = Model::new();
            no_cache.set_validation(validation);
            no_cache.no_cache = true;
            no_cache.evaluate(&doc);

            let mut parallel = Model::new();
            parallel.set_validation(validation);
            let par_counts = cost_tests::counted(|| parallel.evaluate(&doc));

            assert!(parallel.results.iter().all(|r| r.error.is_none()), "{validation:?}: {:?}", parallel.results.iter().find(|r| r.error.is_some()));
            assert_eq!(eval_snapshot(&parallel), eval_snapshot(&sequential), "parallel vs sequential mismatch under {validation:?}");
            assert_eq!(par_counts.imports_read, seq_counts.imports_read, "{validation:?}");
            assert_eq!(par_counts.blends, seq_counts.blends, "{validation:?}");
            assert_eq!(par_counts.cut, seq_counts.cut, "{validation:?}");

            // Geometry, naming, threads, results, and recomputed count also match `no_cache` bit-for-bit.
            let strip_keys = |(r, b, t, n): (Vec<ResultSnap>, Vec<BodySnap>, Vec<ThreadInfo>, usize)| {
                let b: Vec<_> = b.into_iter().map(|(name, _key, comp, faces, vol, area, fnm)| (name, comp, faces, vol, area, fnm)).collect();
                (r, b, t, n)
            };
            assert_eq!(
                strip_keys(eval_snapshot(&parallel)),
                strip_keys(eval_snapshot(&no_cache)),
                "parallel vs no_cache mismatch under {validation:?}"
            );

            // Saved model round-trip matches sequential bit-for-bit.
            let saved = parallel.saved(&doc).unwrap();
            let adopted = Model::adopt(&doc, &saved).unwrap();
            let (par_res, par_bodies, par_threads, _) = eval_snapshot(&parallel);
            let (ad_res, ad_bodies, ad_threads, _) = eval_snapshot(&adopted);
            assert_eq!(ad_res, par_res, "adopted results mismatch under {validation:?}");
            assert_eq!(ad_bodies, par_bodies, "adopted bodies mismatch under {validation:?}");
            assert_eq!(ad_threads, par_threads, "adopted threads mismatch under {validation:?}");

            // Warm re-evaluation with no changes must recompute zero features and read zero imports.
            let warm = cost_tests::counted(|| parallel.evaluate(&doc));
            assert_eq!(parallel.last_recomputed, 0, "warm re-eval should recompute nothing");
            assert_eq!(warm.imports_read, 0, "warm re-eval should read no imports");
        }
    }

    /// Cooperative cancellation (`progress::watch` + `Progress::cancel`) stops parallel import and
    /// component prefetch without executing features or poisoning the shared evaluation cache.
    #[test]
    fn cancelled_watch_skips_parallel_prefetch_and_leaves_cache_clean() {
        let mut doc = Document::new("cancel parallel");
        for k in 0..4 {
            let comp = doc.add_component(Some(&format!("C{k}")), 0).unwrap();
            let step = step_box(Vec3::new(k as f64 * 20.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0), &format!("P{k}"));
            let fid = doc
                .add_feature(
                    FeatureKind::Import {
                        file: format!("p{k}.step"),
                        step,
                        components: Vec::new(),
                        skip: Vec::new(),
                        records: None,
                        body_index: None,
                    },
                    None,
                )
                .unwrap();
            let f = doc.feature_mut(fid).unwrap();
            f.component = comp;
            f.body_names = vec![format!("Body{k}")];
        }

        let mut model = Model::new();
        // A cancelled evaluation (e.g. a discarded preview sharing `model.cache`) skips all work
        // and leaves the shared cache clean.
        let mut cancelled_run = model.clone();
        let progress = Arc::new(crate::progress::Progress::default());
        progress.cancel();
        let work = cost_tests::counted(|| crate::progress::watch(progress, || cancelled_run.evaluate(&doc)));
        assert_eq!(work.imports_read, 0, "cancelled eval must not read imports");
        assert!(cancelled_run.results.iter().all(|r| r.skipped), "all features should be skipped when cancelled");
        assert!(model.cache.lock().unwrap().is_empty(), "cancelled eval must not poison shared cache");

        // Subsequent uncancelled evaluation on `model` (sharing that cache) completes cleanly.
        model.evaluate(&doc);
        assert_eq!(model.state().bodies.len(), 4);
        assert!(model.results.iter().all(|r| !r.skipped && r.error.is_none()));
    }

    #[test]
    fn new_solids_on_a_transfer_timeline_are_prepared_in_order_and_checked() {
        let mut doc = Document::new("Solids before and after a transfer");
        let target = doc.add_component(Some("Other"), 0).unwrap();
        drilled_block(&mut doc, 0, 0.0, 0);
        let first = doc.features[0].body_names[0].clone();
        doc.add_feature_in(
            FeatureKind::BodyTransfer { bodies: vec![BodyName(first)], from: 0, to: target, transform: crate::IDENTITY },
            None,
            target,
        )
        .unwrap();
        let cylinder = doc
            .add_feature(
                FeatureKind::Cylinder {
                    base: crate::point_expr(Vec3::new(40.0, 0.0, 0.0)),
                    axis: crate::point_expr(Vec3::Z),
                    radius: "2".into(),
                    height: "4".into(),
                    operation: Operation::NewBody,
                    references: Vec::new(),
                },
                None,
            )
            .unwrap();
        doc.feature_mut(cylinder).unwrap().body_names = vec!["Post".into()];
        let run = |cores| {
            let mut model = Model::new();
            model.set_validation(kernel::Validation::EachFeature);
            SOLIDS_TAKEN.with(|c| c.set(0));
            with_cores(cores, || model.evaluate(&doc));
            let count = SOLIDS_TAKEN.with(|c| c.get());
            (model, count)
        };
        let (serial, serial_count) = run(1);
        let (mut parallel, taken) = run(4);
        assert_eq!((serial_count, taken), (0, 3), "the block, its drill and the new cylinder");
        assert!(serial.results.iter().all(|r| r.error.is_none()));
        assert_eq!(eval_snapshot(&parallel), eval_snapshot(&serial));
        for (s, p) in serial.results.iter().zip(&parallel.results) {
            assert_eq!(s.result_tag(), p.result_tag());
            assert_eq!(s.state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>(), p.state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
        }
        SOLIDS_TAKEN.with(|c| c.set(0));
        with_cores(4, || parallel.evaluate(&doc));
        assert_eq!(SOLIDS_TAKEN.with(|c| c.get()), 0);
        assert_eq!(parallel.last_recomputed, 0);

        // A worker-built body still owes its feature check. Refuse that check in
        // line and compare the failure with a build on the evaluation thread.
        use kernel::rigor::Rigor;
        overlap::with_checks_refused(1, &[Rigor::Fast, Rigor::Certified], || {
            let (serial, _) = run(1);
            let (parallel, taken) = run(4);
            assert!(taken > 0);
            assert!(serial.results[0].error.is_some());
            assert_eq!(eval_snapshot(&parallel), eval_snapshot(&serial));
        });
    }

    #[test]
    fn tools_for_sequential_cuts_do_not_reorder_their_targets() {
        let mut doc = Document::new("Sequential drills and slots");
        let target = doc.add_component(Some("Other"), 0).unwrap();
        drilled_block(&mut doc, 0, 0.0, 0);
        let slot = FeatureKind::Box {
            corner: crate::point_expr(Vec3::new(1.0, 1.0, -1.0)),
            length: "2".into(),
            width: "2".into(),
            height: "12".into(),
            operation: Operation::Cut,
            centred: false,
            turn: None,
        };
        let id = doc.add_feature(slot, None).unwrap();
        doc.feature_mut(id).unwrap().participants = vec!["Block0".into()];
        drilled_block(&mut doc, 0, 40.0, 1);
        doc.add_feature_in(
            FeatureKind::BodyTransfer { bodies: vec![BodyName("Block0".into())], from: 0, to: target, transform: crate::IDENTITY },
            None,
            target,
        )
        .unwrap();
        let (serial, _) = evaluate_pairs(&doc, 1);
        SOLIDS_TAKEN.with(|c| c.set(0));
        let (parallel, pairs) = evaluate_pairs(&doc, 4);
        assert!(serial.results.iter().all(|r| r.error.is_none()));
        assert_eq!(pairs, 0);
        assert_eq!(SOLIDS_TAKEN.with(|c| c.get()), 5);
        assert_same_pair_results(&serial, &parallel);
    }

    fn cylinder_pairs() -> (Document, Vec<u64>) {
        let mut doc = Document::new("Cylinders and bores");
        let dest = doc.add_component(Some("Other"), 0).unwrap();
        let cylinder = |x: f64, z: f64, radius: &str, height: &str, operation| FeatureKind::Cylinder {
            base: crate::point_expr(Vec3::new(x, 0., z)),
            axis: crate::point_expr(Vec3::Z),
            radius: radius.into(),
            height: height.into(),
            operation,
            references: Vec::new(),
        };
        let mut cuts = Vec::new();
        for (x, name) in [(0.0, "First"), (20.0, "Other bore")] {
            let id = doc.add_feature(cylinder(x, 0., "4", "8", Operation::NewBody), None).unwrap();
            doc.feature_mut(id).unwrap().body_names = vec![name.into()];
            let cut = doc.add_feature(cylinder(x, -1., "2", "10", Operation::Cut), None).unwrap();
            doc.feature_mut(cut).unwrap().participants = vec![name.into()];
            cuts.push(cut);
        }
        doc.add_feature_in(
            FeatureKind::BodyTransfer { bodies: vec![BodyName("First".into())], from: 0, to: dest, transform: crate::IDENTITY },
            None,
            dest,
        )
        .unwrap();
        (doc, cuts)
    }

    fn evaluate_pairs(doc: &Document, cores: usize) -> (Model, usize) {
        let mut model = Model::new();
        model.set_validation(kernel::Validation::EachFeature);
        CUTS_TAKEN.with(|c| c.set(0));
        with_cores(cores, || model.evaluate(doc));
        (model, CUTS_TAKEN.with(|c| c.get()))
    }

    fn assert_same_pair_results(expected: &Model, actual: &Model) {
        // An edit can reuse an unchanged prefix, so ignore the recomputation count.
        let (results, bodies, threads, _) = eval_snapshot(expected);
        let (other, shapes, info, _) = eval_snapshot(actual);
        assert_eq!((results, bodies, threads), (other, shapes, info));
        for (s, p) in expected.results.iter().zip(&actual.results) {
            assert_eq!(s.result_tag(), p.result_tag());
            assert_eq!(s.state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>(), p.state.bodies.iter().map(|b| &b.name).collect::<Vec<_>>());
        }
    }

    #[test]
    fn prepared_cylinder_cut_is_not_reused_after_a_radius_edit() {
        let (mut doc, cuts) = cylinder_pairs();
        let (mut edited, taken) = evaluate_pairs(&doc, 4);
        assert_eq!(taken, 2);
        let volume = |model: &Model| kernel::measure(&model.results[1].state.bodies[0].body).unwrap().volume;
        let before = volume(&edited);
        let FeatureKind::Cylinder { radius, .. } = &mut doc.feature_mut(cuts[0]).unwrap().kind else { panic!("expected a cylinder") };
        *radius = "3".into();
        CUTS_TAKEN.with(|c| c.set(0));
        with_cores(4, || edited.evaluate(&doc));
        assert_eq!(CUTS_TAKEN.with(|c| c.get()), 0);
        assert!(edited.results.iter().all(|r| r.error.is_none()));
        assert!(volume(&edited) < before);
        let (fresh, _) = evaluate_pairs(&doc, 1);
        assert_same_pair_results(&fresh, &edited);
    }

    #[test]
    fn prepared_cylinder_cut_obeys_a_detached_refusal_of_the_first_bore() {
        kernel::rigor::following_designs(|| {
            let (mut doc, cuts) = cylinder_pairs();
            assert_eq!(doc.features[1].id, cuts[0]);
            for certified in [true, false] {
                doc.certify_geometry = certified;
                // Keep the overlap policy identical. Only the primitive wave changes.
                let run = |cores| overlap::with_detached_refusal(4, 1, || evaluate_pairs(&doc, cores));
                let (serial, inline) = run(1);
                let (parallel, taken) = run(4);
                assert_eq!(inline, 0);
                assert!(taken > 0);
                assert!(parallel.results[0].error.is_none());
                // Only a fast attempt gets another try, this time certified and inline.
                assert_eq!(parallel.results[1].error.is_some(), certified);
                assert_same_pair_results(&serial, &parallel);
            }
        });
    }

    #[test]
    fn prepared_cylinder_cuts_require_the_actual_single_named_target() {
        let (doc, cuts) = cylinder_pairs();
        let compare = |d: &Document, expected| {
            let (serial, count) = evaluate_pairs(d, 1);
            let (parallel, taken) = evaluate_pairs(d, 4);
            assert_eq!((count, taken), (0, expected));
            assert_eq!(serial.last_recomputed, parallel.last_recomputed);
            assert_same_pair_results(&serial, &parallel);
            parallel
        };
        let mut checked = compare(&doc, 2);
        assert!(checked.results.iter().all(|r| r.error.is_none()));
        CUTS_TAKEN.with(|c| c.set(0));
        with_cores(4, || checked.evaluate(&doc));
        assert_eq!(CUTS_TAKEN.with(|c| c.get()), 0);
        assert_eq!(checked.last_recomputed, 0);
        // No participants still selects only one body in the first step. Its
        // implicit scope must not be mistaken for an explicit single target.
        for scope in [Vec::new(), vec!["*".into()]] {
            let mut implicit = doc.clone();
            implicit.feature_mut(cuts[0]).unwrap().participants = scope;
            compare(&implicit, 1);
        }
        let mut elsewhere = doc.clone();
        elsewhere.feature_mut(cuts[1]).unwrap().participants = vec!["First".into()];
        compare(&elsewhere, 1);
        use kernel::rigor::Rigor;
        overlap::with_checks_refused(1, &[Rigor::Certified, Rigor::Fast], || {
            let rejected = compare(&doc, 0);
            assert!(rejected.results[0].error.is_some());
        });
    }

    #[test]
    fn prepared_extrusions_keep_placement_certificates_and_feature_checks() {
        use crate::PlaneRef;
        use cad_values::Vec2;
        use kernel::Validation::EachFeature;
        let mut doc = Document::new("Two washers");
        let dest = doc.add_component(Some("Other"), 0).unwrap();
        let xy = PlaneRef::Origin { name: "XY".into() };
        let mut ids = Vec::new();
        for (i, plane) in [xy.clone(), PlaneRef::Offset { base: Box::new(xy), distance: "20".into() }].into_iter().enumerate() {
            let mut sketch = solidcraft_sketch::Sketch::new();
            sketch.add_circle(Vec2::ZERO, 4.0, None, Some("outer")).unwrap();
            sketch.add_circle(Vec2::ZERO, 2.0, None, Some("inner")).unwrap();
            let source = doc.add_feature(FeatureKind::Sketch { plane, sketch }, None).unwrap();
            let step = serde_json::json!({"type": "extrude", "sketch": source, "profiles": {"type": "curves", "loops":[["outer"]]},
                "extent": {"distance": "3", "direction":"positive"}, "operation": "new_body"});
            let id = doc.add_feature(serde_json::from_value(step).unwrap(), None).unwrap();
            doc.feature_mut(id).unwrap().body_names = vec![format!("Ring {i}")];
            ids.push((id, source));
        }
        doc.add_feature_in(
            FeatureKind::BodyTransfer { bodies: vec![BodyName("Ring 0".into())], from: 0, to: dest, transform: crate::IDENTITY },
            None,
            dest,
        )
        .unwrap();
        let run = |doc: &Document, cores, validation| {
            let mut model = Model::new();
            model.set_validation(validation);
            EXTRUSIONS_TAKEN.with(|c| c.set(0));
            with_cores(cores, || model.evaluate(doc));
            (model, EXTRUSIONS_TAKEN.with(|c| c.get()))
        };
        let (serial, inline) = run(&doc, 1, EachFeature);
        let (mut parallel, taken) = run(&doc, 4, EachFeature);
        assert_eq!((inline, taken), (0, 2));
        assert!(serial.results.iter().all(|r| r.error.is_none()));
        assert_eq!(eval_snapshot(&serial), eval_snapshot(&parallel));
        for (s, p) in serial.results.iter().zip(&parallel.results) {
            assert_eq!(s.result_tag(), p.result_tag());
        }
        for (i, (id, source)) in ids.into_iter().enumerate() {
            let a = &serial.results[2 * i + 1].state.bodies[i].body;
            let b = &parallel.results[2 * i + 1].state.bodies[i].body;
            assert_eq!(a.face_sources(), b.face_sources());
            assert!(b.face_sources().unwrap().iter().any(|s| matches!(s,
                Some(kernel::FaceSource::CertifiedExtrudeCap { producer, sketch, .. }) if *producer == id && *sketch == source)));
        }
        assert_eq!(run(&doc, 4, kernel::Validation::EachStep).1, 0);
        EXTRUSIONS_TAKEN.with(|c| c.set(0));
        with_cores(4, || parallel.evaluate(&doc));
        assert_eq!(EXTRUSIONS_TAKEN.with(|c| c.get()), 0);
        assert_eq!(parallel.last_recomputed, 0);
        kernel::rigor::following_designs(|| {
            doc.certify_geometry = true;
            let reject = |cores| overlap::with_detached_refusal(4, 1, || run(&doc, cores, EachFeature));
            let (serial, _) = reject(1);
            let (parallel, taken) = reject(4);
            assert!(taken > 0);
            assert!(parallel.results[1].error.is_some());
            assert_eq!(eval_snapshot(&serial), eval_snapshot(&parallel));
        });
    }

    /// A part in component `comp`: a block at `x0` with a hole cut through it.
    fn drilled_block(doc: &mut Document, comp: u64, x0: f64, k: usize) {
        let body = format!("Block{k}");
        let block = FeatureKind::Box {
            corner: crate::point_expr(Vec3::new(x0, 0.0, 0.0)),
            length: "20".into(),
            width: "20".into(),
            height: "10".into(),
            operation: Operation::NewBody,
            centred: false,
            turn: None,
        };
        let id = doc.add_feature(block, Some(&format!("Box{k}"))).unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.component = comp;
        f.body_names = vec![body.clone()];
        let hole = FeatureKind::Cylinder {
            base: crate::point_expr(Vec3::new(x0 + 10.0, 10.0, -1.0)),
            axis: crate::point_expr(Vec3::Z),
            radius: "3".into(),
            height: "30".into(),
            operation: Operation::Cut,
            references: Vec::new(),
        };
        let id = doc.add_feature(hole, Some(&format!("Hole{k}"))).unwrap();
        let f = doc.feature_mut(id).unwrap();
        f.component = comp;
        f.participants = vec![body];
    }

    /// A sheet metal part in the timeline (#28846) no longer keeps every component from being
    /// worked out ahead: the features before its first sheet metal feature still are, none after
    /// it, and the model is the same bit for bit as the sequential evaluation's.
    #[test]
    fn components_before_the_first_sheet_metal_feature_are_prefetched() {
        let mut doc = Document::new("parts and a bracket");
        for k in 0..3 {
            let comp = doc.add_component(Some(&format!("Part{k}")), 0).unwrap();
            drilled_block(&mut doc, comp, k as f64 * 40.0, k);
        }
        let bracket = doc.add_component(Some("Bracket"), 0).unwrap();
        let mut sk = solidcraft_sketch::Sketch::new();
        let p = [(0.0, -60.0), (40.0, -60.0), (40.0, -30.0), (0.0, -30.0)].map(|(x, y)| sk.add_point(cad_values::Vec2::new(x, y), None).unwrap());
        for k in 0..4 {
            sk.add_line_pts(p[k], p[(k + 1) % 4], None).unwrap();
        }
        let sketch = doc.add_feature(FeatureKind::Sketch { plane: crate::PlaneRef::Origin { name: "XY".into() }, sketch: sk }, None).unwrap();
        doc.feature_mut(sketch).unwrap().component = bracket;
        let before_sheet = doc.clone();
        let base = FeatureKind::SheetBase { sketch: crate::SketchId(sketch), profiles: crate::ProfileSel::All, rule: None, flip: false };
        let base = doc.add_feature(base, None).unwrap();
        doc.feature_mut(base).unwrap().component = bracket;
        let after = doc.add_component(Some("Part3"), 0).unwrap();
        drilled_block(&mut doc, after, 160.0, 3);

        let prefetched = |doc: &Document| {
            let mut model = Model::new();
            let from = PREFETCHED.with(std::cell::Cell::get);
            with_cores(4, || model.evaluate(doc));
            (PREFETCHED.with(std::cell::Cell::get) - from, model)
        };
        let (ahead, _) = prefetched(&before_sheet);
        let (with_sheet, parallel) = prefetched(&doc);
        assert!(ahead >= 6, "each part's block and hole are worked out ahead: {ahead}");
        assert_eq!(with_sheet, ahead, "the same features as without the sheet metal and what follows it");

        let mut sequential = Model::new();
        without_parallel(|| sequential.evaluate(&doc));
        assert!(parallel.results.iter().all(|r| r.error.is_none()), "{:?}", parallel.results.iter().find(|r| r.error.is_some()));
        assert_eq!(parallel.state().surface_sheets.len(), 1, "the bracket is sheet metal");
        assert_eq!(eval_snapshot(&parallel), eval_snapshot(&sequential));
    }

    /// A design of more than [`crate::naming::MAX_DEPTH`] features (#29805) still has its
    /// components worked out ahead up to the naming depth limit: the same features as the design
    /// cut there, taken by the timeline as there, none past it, and the model is the same bit for
    /// bit as the sequential evaluation's.
    #[test]
    fn components_of_a_design_past_the_naming_depth_limit_are_prefetched_up_to_it() {
        let mut doc = Document::new("parts and spacers");
        for k in 0..3 {
            let comp = doc.add_component(Some(&format!("Part{k}")), 0).unwrap();
            drilled_block(&mut doc, comp, k as f64 * 40.0, k);
        }
        let spacers = doc.add_component(Some("Spacers"), 0).unwrap();
        let spacers_up_to = |doc: &mut Document, features: usize| {
            while doc.features.len() < features {
                let corner = crate::point_expr(Vec3::new(3.0 * doc.features.len() as f64, -20.0, 0.0));
                let kind = FeatureKind::Box {
                    corner,
                    length: "2".into(),
                    width: "2".into(),
                    height: "2".into(),
                    operation: Operation::NewBody,
                    centred: false,
                    turn: None,
                };
                let id = doc.add_feature(kind, None).unwrap();
                doc.feature_mut(id).unwrap().component = spacers;
            }
        };
        spacers_up_to(&mut doc, crate::naming::MAX_DEPTH - 1);
        let at_the_limit = doc.clone();
        spacers_up_to(&mut doc, crate::naming::MAX_DEPTH + 8);

        let prefetched = |doc: &Document| {
            let mut model = Model::new();
            let from = PREFETCHED.with(std::cell::Cell::get);
            let work = cost_tests::counted(|| with_cores(4, || model.evaluate(doc)));
            (PREFETCHED.with(std::cell::Cell::get) - from, work.prefetched_taken, model)
        };
        let (ahead, ahead_taken, _) = prefetched(&at_the_limit);
        let (past, past_taken, parallel) = prefetched(&doc);
        assert!(ahead >= 6 && ahead_taken >= 6, "each part's block and hole are worked out ahead: {ahead}, {ahead_taken} taken");
        assert_eq!((past, past_taken), (ahead, ahead_taken), "the same features as the design cut at the limit, none past it");
        let last = parallel.results.len() - 1;
        assert!(crate::naming::past_limit(&parallel.results[last - 1].state), "the design goes past the naming depth limit");

        let mut sequential = Model::new();
        without_parallel(|| sequential.evaluate(&doc));
        assert!(parallel.results.iter().all(|r| r.error.is_none()), "{:?}", parallel.results.iter().find(|r| r.error.is_some()));
        assert_eq!(eval_snapshot(&parallel), eval_snapshot(&sequential));
    }
}
