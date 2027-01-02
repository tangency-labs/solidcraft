//! SMLib's check of an import's parts, run after the parts are read: on worker threads beside
//! whatever the caller does next (the design opens at the speed of the read), later on the
//! reading thread between a window's frames when that thread asks for it (the browser's page:
//! [`ImportChecks::defer_on_this_thread`]), or as further steps of a read with no threads
//! ([`super::StepReading::step`]).
//!
//! Each part is checked once per class of the placements of its instances
//! ([`super::check_class`]): a part placed many times rigidly is checked once, and its warning
//! counts every instance of it. What the checks found ([`ImportChecks::issues`]) is in the order
//! the parts were read, whichever thread finished first, so a window shows the same warnings in
//! the same order every time.
//!
//! A part whose check fails is then healed of its tolerance-scale defects
//! ([`super::parallel::heal`]), in the same run: decided by the part's own check, as the file
//! defines it, so it is the part every instance shares that is healed or not, whichever instance
//! was read first. Each of its instances is the healed part placed ([`ImportHeals`]), and each
//! class of its placements is checked again on it, so the warnings are the healed parts'. The
//! heals, like the warnings, are in read order whatever the threads, and are dropped with a run
//! a token stops.
//!
//! A window shows a run as one row per stage, with how far it is ([`ImportCheckProgress`]) and a
//! Cancel ([`ImportChecks::cancel`]); a stopped run keeps nothing it found.

use std::sync::{
    Arc, Condvar, Mutex, PoisonError,
    atomic::{AtomicU64, Ordering},
};

use std::collections::HashMap;

use super::{IDENTITY, ImportCheckProgress, ImportCheckStage, ImportCheckWait, ImportIssue, IssueKind, M4, parallel};
use crate::body::Body;
use crate::validation::CheckFailure;

/// One body to check: the first instance of a part under one class of its placements.
pub(super) struct Job {
    pub item: u64,
    /// The part's own name in the file.
    pub part: String,
    /// How the warning names it (`solid 'x'`, or with its placement that scales it).
    pub what: String,
    /// The body placed, as an operation on it takes it.
    pub body: Body,
    /// Instances of the part under this class of placement.
    pub times: usize,
    /// How the import's notes name the part (`solid 'x'`, or `item #n`).
    pub label: String,
    /// The placement `body` is the part at: the class's first instance's.
    pub m: M4,
    /// The part as the file defines it, which every instance places.
    pub source: Arc<parallel::Part>,
}

/// What the heal of an import's parts needs besides the check jobs: where each body of the
/// import is the part of which item, and how the reader dresses a part's body.
#[derive(Default)]
pub(super) struct Heals {
    /// Heal nothing: the preference is off ([`crate::heals_tolerance_defects`]), and the parts
    /// stay as read, with what their checks found.
    pub as_read: bool,
    /// Each body of the import, by its index: its item and placement.
    pub instances: Vec<(u64, M4)>,
    /// The file's colours, for the healed parts' faces.
    pub paints: Paints,
    /// How many bodies place each item (one placed more than once shares its display).
    pub uses: HashMap<u64, usize>,
}

/// The file's colours of items and faces, and their names and opacities
/// ([`super::dress`]).
#[derive(Default)]
pub(super) struct Paints {
    pub colors: HashMap<u64, [f32; 3]>,
    pub color_names: HashMap<u64, String>,
    pub opacity: HashMap<u64, f32>,
}

/// One body of an import replaced by its part healed ([`ImportHeals`]; kernel-api's, over this
/// adapter's body).
pub type HealedBody = solidcraft_kernel_api::import::HealedBody<Body>;

/// The bodies of an import whose parts the checks healed, in the order of the import's bodies
/// ([`ImportChecks::heals`]; kernel-api's, over this adapter's body).
pub type ImportHeals = solidcraft_kernel_api::import::ImportHeals<Body>;

/// The heals of `bodies`, with their digest.
fn heals_of(bodies: Vec<HealedBody>) -> ImportHeals {
    ImportHeals::new(bodies, Body::face_count)
}

/// What one check found.
#[derive(Clone, Debug)]
pub(super) enum Outcome {
    /// It ran and passes.
    Passes,
    /// It fails, and what SMLib's check found ([`Outcome::why`] words it for the warning): kept
    /// whole so the heal of the part reuses it rather than check the part again.
    NeedsRepair(CheckFailure),
    /// It cannot run: why, worded for the warning.
    CouldNotRun(String),
    /// The token over the checks stopped it.
    Stopped,
}

/// What the warning adds for a part refused for its edges' tolerances: no repair here puts faces
/// that do not meet right.
const REBUILD_FACES: &str =
    "; its edges lie too far off their faces: in the program that made the file, rebuild the faces there so that they meet, then export it again";

impl Outcome {
    /// A check that ended in a panic.
    fn failed_in_the_kernel() -> Outcome {
        Outcome::CouldNotRun("SMLib's check could not run: it failed in the kernel".into())
    }

    /// Why the part needs repair, worded for the warning; `None` when it passes or was stopped.
    /// The advice on edges too far off their faces comes from the check's own verdict, never from
    /// the gaps the reader notes (#37379).
    fn why(&self) -> Option<String> {
        match self {
            Outcome::NeedsRepair(failure) => {
                let advice = if crate::validation::fails_edge_tolerance(failure) { REBUILD_FACES } else { "" };
                Some(format!("SMLib's check fails it: {failure}{advice}"))
            }
            Outcome::CouldNotRun(why) => Some(why.clone()),
            Outcome::Passes | Outcome::Stopped => None,
        }
    }
}

/// Check `job`'s body under the token and validation mode of this thread.
pub(super) fn check(job: &Job) -> Outcome {
    // On a worker thread: the span says which part it checks (#22473).
    let _span = solidcraft_profile::span("import", "step.check").arg("part", &job.label);
    check_body(&job.body)
}

/// SMLib's check of `body`, as [`check`] says it.
fn check_body(body: &Body) -> Outcome {
    match crate::validation::failing_check(body) {
        Ok(crate::validation::Checked::Passed) => Outcome::Passes,
        Ok(crate::validation::Checked::Failed(failure)) => Outcome::NeedsRepair(failure),
        // Not a pass: the warning says so, and a healed placement whose check does not run
        // keeps the part as read ([`heal_item`]). The read never sends a mesh, or a body SMLib
        // refuses as read, to be checked (it says that itself).
        Ok(crate::validation::Checked::NotChecked(why)) => Outcome::CouldNotRun(format!("SMLib's check did not run: {why}")),
        Err(_) if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) => Outcome::Stopped,
        Err(e) => Outcome::CouldNotRun(format!("SMLib's check could not run: {e}")),
    }
}

/// What healing one item's part did.
#[derive(Default)]
struct ItemHeal {
    /// Its bodies, the healed part placed.
    bodies: Vec<HealedBody>,
    /// Its check jobs checked again on the healed part: job index and outcome.
    rechecked: Vec<(usize, Outcome)>,
    /// What the import says of it: healed, or a heal that failed in the kernel.
    note: Option<(IssueKind, String)>,
    stopped: bool,
}

/// The items to heal: each item one of whose checks fails or cannot run, with its jobs, in
/// read order.
fn to_heal(jobs: &[Job], outcomes: &[Outcome]) -> Vec<(u64, Vec<usize>)> {
    // A file whose checks all pass (most) costs one pass over the outcomes.
    let failing: std::collections::HashSet<u64> =
        jobs.iter().zip(outcomes).filter(|(_, o)| matches!(o, Outcome::NeedsRepair(_) | Outcome::CouldNotRun(_))).map(|(j, _)| j.item).collect();
    let mut items: Vec<(u64, Vec<usize>)> = Vec::new();
    let mut at: HashMap<u64, usize> = HashMap::new();
    for (k, job) in jobs.iter().enumerate().filter(|(_, j)| failing.contains(&j.item)) {
        match at.get(&job.item).and_then(|i| items.get_mut(*i)) {
            Some((_, of)) => of.push(k),
            None => {
                at.insert(job.item, items.len());
                items.push((job.item, vec![k]));
            }
        }
    }
    items
}

/// Heal the part of `item` (whose jobs are `of`) when its own check fails: decided on the part
/// as the file defines it (the check of a job at the identity is that check), whatever its
/// instances' placements. Kept, every instance of it is the healed part placed and dressed,
/// and each of its jobs is checked again on the healed part (at the identity, the heal's own
/// check of the body it kept).
///
/// The part's own check is handed to the heal, which would otherwise run it again: it is the
/// check of `part.body` itself. A job at the identity checks `part.body` placed there, which is
/// that very body ([`parallel::placed`] gives a clone, which shares its SMLib form), dressed
/// for display (the file's colours and names, a shared mesh: nothing the check reads); with no
/// such job it is checked here, on `part.body`.
fn heal_item(jobs: &[Job], outcomes: &[Outcome], item: u64, of: &[usize], heals: &Heals, ahead: &Ahead) -> ItemHeal {
    // On a worker thread: the span says which item and part it heals (#22473).
    let span = solidcraft_profile::span("import", "step.heal").arg("item", format_args!("#{item}"));
    let _span = match of.first().and_then(|k| jobs.get(*k)) {
        Some(first) => span.arg("part", &first.label),
        None => span,
    };
    let Some(first) = of.first().and_then(|k| jobs.get(*k)) else { return ItemHeal::default() };
    let part = &first.source;
    let own = match of.iter().find(|k| jobs.get(**k).is_some_and(|j| j.m == IDENTITY)) {
        Some(k) => outcomes.get(*k).cloned().unwrap_or(Outcome::Passes),
        None => check_body(&part.body),
    };
    let own = match own {
        Outcome::NeedsRepair(failure) => failure,
        Outcome::Stopped => return ItemHeal { stopped: true, ..ItemHeal::default() },
        Outcome::Passes | Outcome::CouldNotRun(_) => return ItemHeal::default(),
    };
    let ahead = ahead.lock().unwrap_or_else(PoisonError::into_inner).take().filter(|(of, _)| *of == item).map(|(_, h)| h);
    let (healed, note, kept, face_source) = match parallel::heal(part, item, Some(&own), ahead) {
        parallel::Healed::Kept(healed, note, kept, face_source) => (healed, note, kept, face_source),
        parallel::Healed::NotKept => return ItemHeal::default(),
        parallel::Healed::Stopped => return ItemHeal { stopped: true, ..ItemHeal::default() },
        parallel::Healed::CouldNotRun(e) => {
            // A panic in the heal is the kernel's internal error: reported, as a check that
            // cannot run is. Any other failure leaves the check's verdict.
            if let crate::KernelError::Internal(why) = &e {
                log::warn!(target: "step", "the heal of item #{item} failed: {e}");
                let detail = format!("{}: the tolerance heal failed: kernel internal error: {why}", first.label);
                return ItemHeal { note: Some((IssueKind::NeedsRepair, detail)), ..ItemHeal::default() };
            }
            log::debug!(target: "step", "the heal of item #{item} could not run: {e}");
            return ItemHeal::default();
        }
    };
    let place = |m: &M4| solidcraft_smlib::stop::unstoppable(|| parallel::placed(&healed.body, m));
    let mut bodies = Vec::new();
    // A part placed more than once shows its first instance's mesh, placed.
    let mut shown: Option<(Arc<crate::body::SharedDisplay>, M4)> = None;
    for (index, (_, m)) in heals.instances.iter().enumerate().filter(|(_, (i, _))| *i == item) {
        // each placement runs unstoppable: a stop met between them ends the item, nothing kept
        if solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) {
            return ItemHeal { stopped: true, ..ItemHeal::default() };
        }
        let Ok(body) = place(m) else {
            log::debug!(target: "step", "the healed part of item #{item} could not be placed");
            return ItemHeal::default();
        };
        let body = super::dress(&heals.paints, body, item, &healed.face_origin);
        let body = match &shown {
            Some((shared, at)) => body.with_display_of(shared.clone(), super::mat_mul(m, &super::placement_inverse(at))),
            None if heals.uses.get(&item).is_some_and(|n| *n > 1) => {
                let shared = Arc::new(crate::body::SharedDisplay::new(body.clone()));
                shown = Some((shared.clone(), *m));
                body.with_display_of(shared, IDENTITY)
            }
            None => body,
        };
        bodies.push(HealedBody { index, body, face_origin: healed.face_origin.clone(), face_source: face_source.clone() });
    }
    let mut rechecked = Vec::new();
    for &k in of {
        let Some(job) = jobs.get(k) else { continue };
        let outcome = if job.m == IDENTITY {
            match &kept {
                None => Outcome::Passes,
                Some(failure) => Outcome::NeedsRepair(failure.clone()),
            }
        } else {
            match place(&job.m) {
                Ok(body) => check_body(&body),
                Err(e) => Outcome::CouldNotRun(format!("SMLib's check could not run: {e}")),
            }
        };
        if matches!(outcome, Outcome::Stopped) {
            return ItemHeal { stopped: true, ..ItemHeal::default() };
        }
        // The heal is the part every instance shares: a placement whose check passed on the
        // part as read and fails on the healed part keeps the part as read, for all of them.
        if matches!(outcomes.get(k), Some(Outcome::Passes)) && !matches!(outcome, Outcome::Passes) {
            log::debug!(target: "step", "the heal of item #{item} not kept: a placement that passed fails healed");
            return ItemHeal::default();
        }
        rechecked.push((k, outcome));
    }
    ItemHeal { bodies, rechecked, note: Some((IssueKind::Repaired, format!("{}: {note}", first.label))), stopped: false }
}

/// Heal the parts `outcomes` fail on ([`heal_item`]), on up to `workers` threads: the outcomes
/// checked again on the healed parts, the notes to say before each item's issues, the heals,
/// and whether a token stopped it.
fn heal_parts(
    jobs: &[Job],
    outcomes: &mut [Outcome],
    heals: &Heals,
    workers: usize,
    progress: Option<&Shared>,
    ahead: &Ahead,
) -> (HashMap<u64, (IssueKind, String)>, Option<Arc<ImportHeals>>, bool) {
    let items = if heals.as_read { Vec::new() } else { to_heal(jobs, outcomes) };
    if items.is_empty() {
        return (HashMap::new(), None, false);
    }
    if let Some(progress) = progress {
        progress.begin(ImportCheckStage::Healing, items.len());
    }
    let done: Vec<Option<ItemHeal>> = {
        let outcomes: &[Outcome] = outcomes;
        crate::par::map_on_threads(&items, workers.max(1), |(item, of)| {
            let done = heal_item(jobs, outcomes, *item, of, heals, ahead);
            if let Some(progress) = progress {
                progress.item_finished();
            }
            done
        })
    };
    healed_parts(jobs, outcomes, &items, done)
}

/// What healing `items` did ([`heal_item`] on each, `None` where the heal panicked), taken into
/// the outcomes, the notes, the heals and whether a token stopped it, as [`heal_parts`] returns
/// them.
fn healed_parts(
    jobs: &[Job],
    outcomes: &mut [Outcome],
    items: &[(u64, Vec<usize>)],
    done: Vec<Option<ItemHeal>>,
) -> (HashMap<u64, (IssueKind, String)>, Option<Arc<ImportHeals>>, bool) {
    let done = done.into_iter().zip(items).map(|(done, (item, _))| {
        done.unwrap_or_else(|| {
            let label = jobs.iter().find(|j| j.item == *item).map(|j| j.label.clone()).unwrap_or_default();
            ItemHeal {
                note: Some((IssueKind::NeedsRepair, format!("{label}: the tolerance heal failed: it failed in the kernel"))),
                ..ItemHeal::default()
            }
        })
    });
    let mut notes = HashMap::new();
    let mut bodies = Vec::new();
    // A heal the token stopped may have ended as no heal: the run is stopped, whatever finished.
    let mut stopped = solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped());
    for (done, (item, _)) in done.zip(items) {
        stopped |= done.stopped;
        for (k, outcome) in done.rechecked {
            if let Some(slot) = outcomes.get_mut(k) {
                *slot = outcome;
            }
        }
        if let Some(note) = done.note {
            notes.insert(*item, note);
        }
        bodies.extend(done.bodies);
    }
    let heals = (!stopped && !bodies.is_empty()).then(|| Arc::new(heals_of(bodies)));
    (notes, heals, stopped)
}

/// What the checks of an import found, once all have run.
#[derive(Clone, Debug)]
struct Settled {
    /// A `NeedsRepair` issue for each part a check fails or could not run on, in read order.
    issues: Arc<Vec<ImportIssue>>,
    /// A token stopped a check: the list is not complete.
    stopped: bool,
    /// The bodies whose parts were healed (none when stopped).
    heals: Option<Arc<ImportHeals>>,
    /// The run failed in the kernel outside any one check ([`gave_up`]): it is told of, and kept
    /// neither in the import store ([`Ended::of`]) nor in a design's saved model
    /// ([`ImportChecks::gave_up`]), so the parts are checked when the file is read next.
    gave_up: bool,
}

/// Heal what the checks of `jobs` fail ([`heal_parts`]) and say what they found: the issues of
/// `jobs` given their outcomes (in the same order), each healed item's note before its first.
fn settle(jobs: &[Job], mut outcomes: Vec<Outcome>, heals: &Heals, workers: usize, progress: Option<&Shared>, ahead: &Ahead) -> Settled {
    let (notes, healed, stopped) = if outcomes.iter().any(|o| matches!(o, Outcome::Stopped)) {
        (HashMap::new(), None, true)
    } else {
        heal_parts(jobs, &mut outcomes, heals, workers, progress, ahead)
    };
    settled_as(jobs, &outcomes, notes, healed, stopped)
}

/// The issues of `jobs` given their outcomes, after the heal ([`settle`]): each healed item's
/// note (`notes`) before its first.
fn settled_as(
    jobs: &[Job],
    outcomes: &[Outcome],
    mut notes: HashMap<u64, (IssueKind, String)>,
    healed: Option<Arc<ImportHeals>>,
    mut stopped: bool,
) -> Settled {
    let mut issues = Vec::new();
    for (job, outcome) in jobs.iter().zip(outcomes) {
        if let Some((kind, detail)) = notes.remove(&job.item) {
            issues.push(ImportIssue { kind, item: Some(job.item), part: job.part.clone(), paths: Vec::new(), faces: 0, times: 1, detail });
        }
        if matches!(outcome, Outcome::Stopped) {
            stopped = true;
        }
        if let Some(why) = outcome.why() {
            let msg = format!("{}: needs repair before it can be modelled: {why}", job.what);
            let detail = if job.times > 1 { format!("{msg} (×{})", job.times) } else { msg };
            issues.push(ImportIssue {
                kind: IssueKind::NeedsRepair,
                item: Some(job.item),
                part: job.part.clone(),
                paths: Vec::new(),
                faces: 0,
                times: job.times,
                detail,
            });
        }
    }
    let heals = if stopped { None } else { healed };
    Settled { issues: Arc::new(issues), stopped, heals, gave_up: false }
}

/// What a run of `jobs` that failed in the kernel outside any one check found: what the checks that
/// had ended say (`found`, in job order), and of every other part that its check could not run, as
/// it is not known to be sound (#46277). Nothing is healed.
fn gave_up(jobs: &[Job], found: &[Outcome]) -> Settled {
    let outcomes: Vec<Outcome> = (0..jobs.len()).map(|k| found.get(k).cloned().unwrap_or_else(Outcome::failed_in_the_kernel)).collect();
    Settled { gave_up: true, ..settled_as(jobs, &outcomes, HashMap::new(), None, false) }
}

/// Check `jobs` on up to `workers` threads, under the validation mode `scope`, under `over` too
/// when given, and under the run's own token; then say what they found.
fn run(
    shared: &Shared,
    jobs: &[Job],
    heals: &Heals,
    workers: usize,
    scope: Option<Arc<crate::validation::Scope>>,
    over: Option<solidcraft_smlib::stop::Stop>,
) {
    let own = shared.stop.clone();
    // A test that holds the runs open ([`ImportChecks::hold_open_for_tests`]) lets this one end.
    drop(HOLD_OPEN.read().unwrap_or_else(PoisonError::into_inner));
    shared.begin(ImportCheckStage::Checking, jobs.len());
    // What the checks found, for a run that fails after them, in the heal.
    let found: Mutex<Vec<Outcome>> = Mutex::default();
    // Whatever happens here, a waiter is woken: a panic outside the per-check guard ends the run
    // saying so of the parts ([`gave_up`]) instead of leaving `wait` blocked.
    let settled = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        solidcraft_smlib::stop::scoped(over, || {
            own.within(|| {
                crate::validation::within(scope, || {
                    let checked = || {
                        crate::par::map_on_threads(jobs, workers.max(1), |job| {
                            let outcome = check(job);
                            shared.item_finished();
                            outcome
                        })
                        .into_iter()
                        .map(|o| o.unwrap_or_else(Outcome::failed_in_the_kernel))
                        .collect::<Vec<_>>()
                    };
                    let ahead = Ahead::default();
                    let outcomes = match heal_beside(jobs, heals, workers) {
                        Some(part) => {
                            let mut outcomes = Vec::new();
                            // (stopped, and dropped, as soon as the checks show the part is not
                            // to be healed: a part they pass waits for no heal)
                            let unneeded = solidcore_ops::cancel::CancelToken::new();
                            crate::par::join_beside(
                                || {
                                    outcomes = checked();
                                    if !to_heal(jobs, &outcomes).iter().any(|(item, _)| *item == part_item(jobs)) {
                                        unneeded.cancel();
                                    }
                                },
                                || {
                                    let made = crate::tolerance_heal::heal_ahead_unless(&part.body, Some(&unneeded)).map(|h| (part_item(jobs), h));
                                    *ahead.lock().unwrap_or_else(PoisonError::into_inner) = made;
                                },
                            );
                            if unneeded.is_cancelled() {
                                *ahead.lock().unwrap_or_else(PoisonError::into_inner) = None;
                            }
                            outcomes
                        }
                        None => checked(),
                    };
                    found.lock().unwrap_or_else(PoisonError::into_inner).clone_from(&outcomes);
                    settle(jobs, outcomes, heals, workers, Some(shared), &ahead)
                })
            })
        })
    }));
    let mut settled = settled.unwrap_or_else(|_| gave_up(jobs, &found.lock().unwrap_or_else(PoisonError::into_inner)));
    // A Cancel can arrive after the last check returned but before this settlement: the run is
    // stopped, and nothing it found is kept.
    if shared.stop.is_stopped() {
        settled.stopped = true;
        settled.heals = None;
    }
    shared.finish(settled);
}

/// solidcore-ops' tolerance heal of an item's part, run beside the checks ([`heal_beside`]).
type Ahead = Mutex<Option<(u64, crate::tolerance_heal::OpsHeal)>>;

/// The part whose tolerance heal runs beside the checks: the import's one part, where its parts
/// are healed, a core is free for it (more than one worker), and the stop does not count its
/// polls. The heal is taken only where the check then fails the part ([`heal_item`]); else it
/// is let go, and nothing of it is said: it says nothing itself, and the heal of a part is a
/// function of the part's form, which the check (on its own copy of SMLib's form) never reads.
fn heal_beside(jobs: &[Job], heals: &Heals, workers: usize) -> Option<Arc<parallel::Part>> {
    let first = jobs.first()?;
    if heals.as_read || workers < 2 || jobs.iter().any(|j| j.item != first.item) {
        return None;
    }
    if solidcraft_smlib::stop::token().is_some_and(|t| t.counts_polls()) {
        return None;
    }
    Some(first.source.clone())
}

/// The item of the jobs [`heal_beside`] took.
fn part_item(jobs: &[Job]) -> u64 {
    jobs.first().map_or(0, |j| j.item)
}

/// Held for writing by a test that keeps the check runs open ([`ImportChecks::hold_open_for_tests`]).
static HOLD_OPEN: std::sync::RwLock<()> = std::sync::RwLock::new(());

/// A run whose checks wait to run on the thread that started it, a part at a time, between the
/// frames of a window with no other thread to run them on ([`ImportChecks::defer_on_this_thread`]):
/// the work [`run`] does, in the same order and under the same tokens and validation mode (and
/// the rigor the read ran under), with what is done so far.
struct Deferred {
    jobs: Vec<Job>,
    heals: Heals,
    scope: Option<Arc<crate::validation::Scope>>,
    /// The rigor the read ran under (its design's "Certify geometry"): the frames that run the
    /// checks are outside the evaluation, and a heal run at another rigor can make other faces
    /// than the read's own thread would have.
    rigor: crate::rigor::Rigor,
    over: Option<solidcraft_smlib::stop::Stop>,
    /// The outcomes of the jobs checked so far, in job order.
    outcomes: Vec<Outcome>,
    /// Once every job is checked and some fail: the items to heal and what healing each did.
    healing: Option<(Vec<(u64, Vec<usize>)>, Vec<Option<ItemHeal>>)>,
    /// The kernel forms the jobs' bodies and their parts' bodies had when the read ended (an
    /// import's part keeps the form SMLib made of the file), held so the checks and heals run
    /// on them, as they would have in the read: the model that shows the import may let them
    /// go before the checks run ([`Body::release_kernel_form`]), and a form made again from the
    /// record is not always the same form. By item; once the checks end, only those of the items
    /// to heal are held on.
    forms: Vec<(u64, Body, crate::body::HeldKernelForms)>,
}

/// The kernel forms of `jobs`' bodies and of their parts' bodies, each body once, by item.
fn held_forms(jobs: &[Job]) -> Vec<(u64, Body, crate::body::HeldKernelForms)> {
    let mut seen = std::collections::HashSet::new();
    jobs.iter()
        .flat_map(|job| [(job.item, &job.body), (job.item, &job.source.body)])
        .filter(|(_, body)| seen.insert(Arc::as_ptr(&body.smlib) as usize))
        .map(|(item, body)| (item, body.clone(), body.held_kernel_forms()))
        .collect()
}

impl Deferred {
    /// Check or heal one part, then the next while `more` says so; what the run found once the
    /// last is done. Under the run's tokens, validation mode and rigor ([`Shared::run_deferred`]).
    fn advance(&mut self, shared: &Shared, more: &mut dyn FnMut() -> bool) -> Option<Settled> {
        loop {
            // Stopped (a Cancel, or the caller's token): a stopped run keeps nothing it found, so
            // the parts left are not run one by one to say so.
            if shared.stop.is_stopped() || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) {
                return Some(settled_as(&self.jobs, &self.outcomes, HashMap::new(), None, true));
            }
            match &mut self.healing {
                None => match self.jobs.get(self.outcomes.len()) {
                    // As `run`'s `map_on_threads` checks it: guarded, under the caller's scopes.
                    Some(job) => {
                        let outcome = crate::par::map_on_threads(std::slice::from_ref(job), 1, check).pop().flatten();
                        self.outcomes.push(outcome.unwrap_or_else(Outcome::failed_in_the_kernel));
                        shared.item_finished();
                    }
                    // Every job checked: what `settle` does next, a part at a time.
                    None => {
                        if self.outcomes.iter().any(|o| matches!(o, Outcome::Stopped)) {
                            return Some(settled_as(&self.jobs, &self.outcomes, HashMap::new(), None, true));
                        }
                        let items = if self.heals.as_read { Vec::new() } else { to_heal(&self.jobs, &self.outcomes) };
                        if items.is_empty() {
                            return Some(settled_as(&self.jobs, &self.outcomes, HashMap::new(), None, false));
                        }
                        shared.begin(ImportCheckStage::Healing, items.len());
                        self.forms.retain(|(item, _, _)| items.iter().any(|(to_heal, _)| to_heal == item));
                        self.healing = Some((items, Vec::new()));
                        continue;
                    }
                },
                Some((items, done)) => match items.get(done.len()) {
                    Some(next) => {
                        let (jobs, outcomes, heals) = (&self.jobs, &self.outcomes, &self.heals);
                        let one = crate::par::map_on_threads(std::slice::from_ref(next), 1, |(item, of)| {
                            heal_item(jobs, outcomes, *item, of, heals, &Ahead::default())
                        });
                        done.push(one.into_iter().next().flatten());
                        // As `heal_parts`'s map: a panic in one heal is that item's failure note.
                        shared.item_finished();
                    }
                    None => {
                        // A copy: a part passes once healed, which a run that fails here has not done.
                        let mut outcomes = self.outcomes.clone();
                        let (notes, healed, stopped) = healed_parts(&self.jobs, &mut outcomes, items, std::mem::take(done));
                        return Some(settled_as(&self.jobs, &outcomes, notes, healed, stopped));
                    }
                },
            }
            if !more() {
                return None;
            }
        }
    }
}

thread_local! {
    /// This thread's import checks wait to be run ([`ImportChecks::defer_on_this_thread`]).
    static DEFERS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// The runs this thread deferred, oldest first, with the [`TICKS`] at which each was deferred.
    static DEFERRED: std::cell::RefCell<Vec<(u64, std::sync::Weak<Shared>)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// How many times this thread has called [`ImportChecks::run_deferred`].
    static TICKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// This thread's import checks wait to be run ([`ImportChecks::defer_on_this_thread`]).
pub(super) fn defers() -> bool {
    DEFERS.with(std::cell::Cell::get)
}

/// Count one more call of [`ImportChecks::run_deferred`] or [`ImportChecks::hold_deferred`]: a frame.
fn next_tick() -> u64 {
    TICKS.with(|t| {
        t.set(t.get().saturating_add(1));
        t.get()
    })
}

/// Drop the deferred runs nobody holds any more (their checks stopped with them) and those that
/// ended (a waiter ran them).
fn keep_deferred(runs: &mut Vec<(u64, std::sync::Weak<Shared>)>) {
    runs.retain(|(_, run)| run.upgrade().is_some_and(|run| run.is_deferred()));
}

/// How a run of the checks ended, for what is kept of its import ([`ImportChecks::after_end`]).
#[derive(Clone, Debug)]
pub(super) enum Ended {
    /// It ran to the end: what it found, and the parts it healed.
    Found { issues: Arc<Vec<ImportIssue>>, heals: Option<Arc<ImportHeals>> },
    /// A token stopped it, or it failed in the kernel: what it found is not complete.
    Stopped,
}

impl Ended {
    fn of(settled: &Settled) -> Ended {
        if settled.stopped || settled.gave_up {
            Ended::Stopped
        } else {
            Ended::Found { issues: settled.issues.clone(), heals: settled.heals.clone() }
        }
    }
}

/// What runs when the checks end ([`ImportChecks::after_end`]).
pub(super) type AfterEnd = Box<dyn FnOnce(Ended) + Send>;

/// A new run's number, which names its row in the operations panel.
static NEXT_RUN: AtomicU64 = AtomicU64::new(1);

/// How often [`Shared::wait_until`] wakes to poll its caller's stop condition.
const WAIT_POLL: std::time::Duration = std::time::Duration::from_millis(20);

struct Shared {
    /// The run's number: names its row in the operations panel while it runs, so a later check
    /// of the same import is not taken for this one.
    serial: u64,
    /// Stops the checks when nobody holds the import any more.
    stop: solidcraft_smlib::stop::Stop,
    settled: Mutex<Option<Settled>>,
    done: Condvar,
    /// Called once when the run ends ([`Shared::finish`]): a window's request for the frame its
    /// result needs, instead of polling [`ImportChecks::is_running`] while it runs.
    wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Run once when the run ends, apart from the window's `wake`, with its [`Ended`] outcome:
    /// keeping the checked import in the import store ([`super::store`]).
    after: Mutex<Vec<AfterEnd>>,
    /// The stage under way and how far it is ([`ImportChecks::progress`]).
    progress: Mutex<Progress>,
    /// The checks still to run, when they wait for the thread that started them
    /// ([`ImportChecks::defer_on_this_thread`]); `None` once they run, or when a thread runs them.
    deferred: Mutex<Option<Box<Deferred>>>,
}

/// What [`Shared::progress`] reports, kept together so a window never sees a stage's new
/// total beside the last stage's count.
#[derive(Clone, Copy, Debug)]
struct Progress {
    stage: ImportCheckStage,
    done: usize,
    total: usize,
}

impl Shared {
    /// Start stage `stage` of `total` items, none finished yet.
    fn begin(&self, stage: ImportCheckStage, total: usize) {
        if let Ok(mut progress) = self.progress.lock() {
            *progress = Progress { stage, done: 0, total };
        }
    }

    /// One item of the stage under way is done.
    fn item_finished(&self) {
        if let Ok(mut progress) = self.progress.lock() {
            progress.done = progress.done.saturating_add(1).min(progress.total);
        }
    }

    /// How far the run is, `None` once it ended (its result is [`Shared::settled`]).
    fn progress(&self) -> Option<ImportCheckProgress> {
        if self.settled.lock().unwrap_or_else(PoisonError::into_inner).is_some() {
            return None;
        }
        let progress = *self.progress.lock().unwrap_or_else(PoisonError::into_inner);
        Some(ImportCheckProgress { stage: progress.stage, done: progress.done, total: progress.total, cancelled: self.stop.is_stopped() })
    }

    fn finish(&self, settled: Settled) {
        let ended = Ended::of(&settled);
        // The lock is released before `wake` is taken: `set_wake` locks them in the other order.
        *self.settled.lock().unwrap_or_else(PoisonError::into_inner) = Some(settled);
        let wake = self.wake.lock().unwrap_or_else(PoisonError::into_inner).take();
        let after = std::mem::take(&mut *self.after.lock().unwrap_or_else(PoisonError::into_inner));
        self.done.notify_all();
        if let Some(wake) = wake {
            wake();
        }
        for f in after {
            f(ended.clone());
        }
    }

    /// Keep `f` for [`Shared::finish`], unless the run ended already: given back then, for the
    /// caller to run.
    fn set_after(&self, f: AfterEnd) -> Option<AfterEnd> {
        let mut after = self.after.lock().unwrap_or_else(PoisonError::into_inner);
        if self.settled.lock().unwrap_or_else(PoisonError::into_inner).is_some() {
            return Some(f);
        }
        after.push(f);
        None
    }

    /// Keep `wake` for [`Shared::finish`], unless the run ended already: `false` then, and the
    /// caller wakes itself.
    fn set_wake(&self, wake: Arc<dyn Fn() + Send + Sync>) -> bool {
        let mut slot = self.wake.lock().unwrap_or_else(PoisonError::into_inner);
        if self.settled.lock().unwrap_or_else(PoisonError::into_inner).is_some() {
            return false;
        }
        if slot.is_none() {
            *slot = Some(wake);
        }
        true
    }

    fn settled(&self) -> Option<Settled> {
        self.settled.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// The checks wait to be run on this thread ([`Self::run_deferred`]).
    fn is_deferred(&self) -> bool {
        self.deferred.lock().unwrap_or_else(PoisonError::into_inner).is_some()
    }

    /// Run the deferred checks a part at a time while `more` says so (one part at least), as
    /// [`run`] runs them: under the caller's token given when they started, the run's own, and the
    /// validation mode and rigor they started under, a panic ending the run as one that gave up
    /// ([`gave_up`]). Whether they have ended (also when none were deferred).
    fn run_deferred(&self, more: &mut dyn FnMut() -> bool) -> bool {
        let taken = self.deferred.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(mut deferred) = taken else { return true };
        for (_, body, forms) in &deferred.forms {
            body.restore_kernel_forms(forms);
        }
        let own = self.stop.clone();
        let (over, scope, rigor) = (deferred.over.clone(), deferred.scope.clone(), deferred.rigor);
        let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            solidcraft_smlib::stop::scoped(over, || {
                own.within(|| crate::validation::within(scope, || crate::rigor::with_rigor(rigor, || deferred.advance(self, more))))
            })
        }));
        let mut settled = match ran {
            Ok(Some(settled)) => settled,
            Ok(None) => {
                *self.deferred.lock().unwrap_or_else(PoisonError::into_inner) = Some(deferred);
                return false;
            }
            Err(_) => gave_up(&deferred.jobs, &deferred.outcomes),
        };
        // As in `run`: a Cancel after the last part is a stopped run, nothing it found kept.
        if self.stop.is_stopped() {
            settled.stopped = true;
            settled.heals = None;
        }
        self.finish(settled);
        true
    }

    fn wait(&self) -> Settled {
        // Deferred checks have no thread to wait for: the waiter runs them.
        self.run_deferred(&mut || true);
        let mut g = self.settled.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(s) = g.as_ref() {
                return s.clone();
            }
            g = self.done.wait(g).unwrap_or_else(PoisonError::into_inner);
        }
    }

    /// Wait for the run to settle, polling `stop` every [`WAIT_POLL`] so a caller that cancels
    /// returns `None` without stopping a run other sessions share.
    fn wait_until(&self, mut stop: impl FnMut() -> bool) -> Option<Settled> {
        // Deferred checks have no thread to wait for: the waiter runs them, a part at a time,
        // until they end or it stops (leaving the rest deferred). They run under the run's own
        // tokens, which replace the waiter's, so the waiter's token is read here first.
        let waiter = solidcraft_smlib::stop::current();
        let waiter_stopped = || waiter.as_ref().is_some_and(|s| s.is_stopped());
        if self.is_deferred() && (stop() || !self.run_deferred(&mut || !stop() && !waiter_stopped())) {
            return None;
        }
        let mut g = self.settled.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(s) = g.as_ref() {
                return Some(s.clone());
            }
            if stop() {
                return None;
            }
            let (next, _) = self.done.wait_timeout(g, WAIT_POLL).unwrap_or_else(PoisonError::into_inner);
            g = next;
        }
    }
}

/// Held by every copy of the import's report: the checks stop when the last copy goes.
struct Handle(Arc<Shared>);

impl Drop for Handle {
    fn drop(&mut self) {
        self.0.stop.stop();
    }
}

/// SMLib's check of an import's parts (`ImportReport::checks`), running or done. Copies
/// share the one run; the run stops when no copy is left.
#[derive(Clone, Default)]
pub struct ImportChecks(Option<Arc<Handle>>);

impl std::fmt::Debug for ImportChecks {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.issues() {
            None => f.write_str("ImportChecks(running)"),
            Some(issues) => write!(f, "ImportChecks({} issues)", issues.len()),
        }
    }
}

/// Two reports' checks are the same when they are one run (or neither has any).
impl PartialEq for ImportChecks {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (None, None) => true,
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// The report's view of the run: what it has found, waiting for it, and whether it runs.
impl solidcraft_kernel_api::import::ImportCheckRun for ImportChecks {
    fn issues(&self) -> Option<Arc<Vec<ImportIssue>>> {
        ImportChecks::issues(self)
    }

    fn wait(&self) -> Option<Arc<Vec<ImportIssue>>> {
        ImportChecks::wait(self)
    }

    fn is_running(&self) -> bool {
        ImportChecks::is_running(self)
    }
}

impl ImportChecks {
    fn shared(settled: Option<Settled>) -> (ImportChecks, Arc<Shared>) {
        let shared = Arc::new(Shared {
            serial: NEXT_RUN.fetch_add(1, Ordering::Relaxed),
            stop: solidcraft_smlib::stop::Stop::new(),
            settled: Mutex::new(settled),
            done: Condvar::new(),
            wake: Mutex::new(None),
            after: Mutex::new(Vec::new()),
            progress: Mutex::new(Progress { stage: ImportCheckStage::Checking, done: 0, total: 0 }),
            deferred: Mutex::new(None),
        });
        (ImportChecks(Some(Arc::new(Handle(shared.clone())))), shared)
    }

    /// Checks that have ended, finding `issues` and healing `bodies`: for callers' tests, which
    /// cannot make a file whose part SMLib's check fails.
    #[doc(hidden)]
    pub fn ended_for_tests(issues: Vec<ImportIssue>, bodies: Vec<HealedBody>) -> ImportChecks {
        Self::ended(issues, bodies)
    }

    /// Checks that ended, finding `issues` and healing `bodies`, as a run that ended so does:
    /// an import kept with what its check found ([`super::store`]).
    pub(super) fn ended(issues: Vec<ImportIssue>, bodies: Vec<HealedBody>) -> ImportChecks {
        let heals = (!bodies.is_empty()).then(|| Arc::new(heals_of(bodies)));
        ImportChecks::shared(Some(Settled { issues: Arc::new(issues), stopped: false, heals, gave_up: false })).0
    }

    /// Checks still running until the returned function ends them, finding `issues`: for
    /// callers' tests of what happens while an import's check runs.
    #[doc(hidden)]
    pub fn running_for_tests() -> (ImportChecks, impl FnOnce(Vec<ImportIssue>) + Send) {
        let (checks, shared) = ImportChecks::shared(None);
        (checks, move |issues: Vec<ImportIssue>| {
            // Cancelled is cancelled, as a real run's token leaves it: its findings are not kept.
            let stopped = shared.stop.is_stopped();
            shared.finish(Settled { issues: Arc::new(issues), stopped, heals: None, gave_up: false })
        })
    }

    /// Keep every check run started from now on from ending until the returned guard is
    /// dropped: for callers' tests of what happens while an import's check still runs after the
    /// import has shown (a check of a few boxes otherwise ends at once).
    #[doc(hidden)]
    pub fn hold_open_for_tests() -> impl Drop {
        HOLD_OPEN.write().unwrap_or_else(PoisonError::into_inner)
    }

    /// Checks that have already run, with these outcomes (a read with no threads ran them in its
    /// steps).
    /// The heal of the parts they fail runs here, on this thread.
    pub(super) fn ran(jobs: &[Job], outcomes: Vec<Outcome>, heals: &Heals) -> ImportChecks {
        if jobs.is_empty() {
            return ImportChecks::default();
        }
        ImportChecks::shared(Some(settle(jobs, outcomes, heals, 1, None, &Ahead::default()))).0
    }

    /// Start checking `jobs` on up to `workers` threads, then healing the parts they fail
    /// ([`Heals`]), under the calling thread's validation mode, and under `over` too when given
    /// (a token that stops them with the caller's work). On a thread whose checks wait
    /// ([`Self::defer_on_this_thread`]: the browser's page) they are kept for it to run later,
    /// between frames ([`Self::run_deferred`]); with no threads otherwise (a browser worker, or
    /// none can start), they run here before this returns.
    pub(super) fn start(jobs: Vec<Job>, heals: Heals, workers: usize, over: Option<solidcraft_smlib::stop::Stop>) -> ImportChecks {
        if jobs.is_empty() {
            return ImportChecks::default();
        }
        let (checks, shared) = ImportChecks::shared(None);
        // Before the worker starts: the operations panel shows the check from the first frame.
        shared.begin(ImportCheckStage::Checking, jobs.len());
        let scope = crate::validation::current();
        if defers() {
            let forms = held_forms(&jobs);
            *shared.deferred.lock().unwrap_or_else(PoisonError::into_inner) =
                Some(Box::new(Deferred { jobs, heals, scope, rigor: crate::rigor::rigor(), over, outcomes: Vec::new(), healing: None, forms }));
            let tick = TICKS.with(std::cell::Cell::get);
            DEFERRED.with(|d| d.borrow_mut().push((tick, Arc::downgrade(&shared))));
            return checks;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let input = Arc::new((jobs, heals));
            let (input_t, shared_t, scope_t, over_t) = (input.clone(), shared.clone(), scope.clone(), over.clone());
            if crate::par::kernel_thread("step-checks").spawn(move || run(&shared_t, &input_t.0, &input_t.1, workers, scope_t, over_t)).is_err() {
                run(&shared, &input.0, &input.1, workers, scope, over);
            }
        }
        #[cfg(target_arch = "wasm32")]
        run(&shared, &jobs, &heals, workers, scope, over);
        checks
    }

    /// From now on (`true`), the import checks this thread starts wait for it to run them: a
    /// window with no other thread to run them on (the browser's page) shows an import as soon as
    /// its parts are read, as the desktop does, and runs SMLib's check of them and their heal
    /// between its frames ([`Self::run_deferred`]). Anything that waits for them
    /// ([`Self::wait`], [`Self::wait_until`], [`Self::wait_heals`]) runs what is left there and
    /// then. Returns whether they waited before. A thread that never asks (the desktop's, the
    /// CLI's, a browser worker's) keeps running them as it did.
    pub fn defer_on_this_thread(defer: bool) -> bool {
        DEFERS.with(|d| d.replace(defer))
    }

    /// Run the import checks this thread deferred ([`Self::defer_on_this_thread`]), oldest first, a
    /// part at a time while `more` says so (one part at least): a window calls it once a frame.
    /// A run deferred since the last call is left for the next, so the frame in between draws the
    /// import before its checks begin. Whether any deferred run is left: the window asks for
    /// another frame then.
    pub fn run_deferred(mut more: impl FnMut() -> bool) -> bool {
        let tick = next_tick();
        loop {
            let next = DEFERRED.with(|d| {
                let mut d = d.borrow_mut();
                keep_deferred(&mut d);
                d.first().map(|(since, run)| (*since, run.upgrade()))
            });
            let Some((since, run)) = next else { return false };
            if since.saturating_add(1) >= tick {
                return true;
            }
            let Some(run) = run else { continue };
            if !run.run_deferred(&mut more) || !more() {
                return DEFERRED.with(|d| d.borrow().iter().any(|(_, run)| run.upgrade().is_some_and(|run| run.is_deferred())));
            }
        }
    }

    /// Keep the import checks this thread deferred waiting, in place of [`Self::run_deferred`] for a
    /// frame that has other work first: a window still opening a file a frame at a time, whose
    /// imports show only once the whole file is read. They begin from the second frame after the
    /// last such call, so the frame in between draws what the file opened. Whether any are left.
    pub fn hold_deferred() -> bool {
        let tick = next_tick();
        DEFERRED.with(|d| {
            let mut d = d.borrow_mut();
            keep_deferred(&mut d);
            for (since, _) in d.iter_mut() {
                *since = tick;
            }
            !d.is_empty()
        })
    }

    /// The checks ended stopped by a token: their list is not complete.
    pub fn stopped(&self) -> bool {
        self.0.as_ref().and_then(|h| h.0.settled()).is_some_and(|s| s.stopped)
    }

    /// The run failed in the kernel part way, outside any one check: what it found says so of the
    /// parts it had not checked, none was healed, and a later run may find more.
    pub fn gave_up(&self) -> bool {
        self.0.as_ref().and_then(|h| h.0.settled()).is_some_and(|s| s.gave_up)
    }

    /// No part was checked (none to check, or the report was read from a saved design).
    pub fn is_empty(&self) -> bool {
        self.0.is_none()
    }

    /// The checks are still running.
    pub fn is_running(&self) -> bool {
        self.issues().is_none()
    }

    /// The run's number, for the operations panel's row key; `None` when there is no run.
    pub fn run_id(&self) -> Option<u64> {
        self.0.as_ref().map(|handle| handle.0.serial)
    }

    /// How far the checks are and which stage they are at, for a window's operations panel;
    /// `None` once they have ended (or when there is no run).
    pub fn progress(&self) -> Option<ImportCheckProgress> {
        self.0.as_ref()?.0.progress()
    }

    /// Ask the run to stop at its next check (the operations panel's Cancel): what it has not
    /// checked is left, no part is healed, and nothing it found is kept.
    pub fn cancel(&self) {
        if let Some(handle) = &self.0 {
            handle.0.stop.stop();
        }
    }

    /// The run was asked to stop and is finishing its current step.
    pub fn cancelling(&self) -> bool {
        self.0.as_ref().is_some_and(|handle| handle.0.stop.is_stopped())
    }

    /// Call `wake` once when the checks end, or at once if they have ended: a window asks for the
    /// one frame the result needs, instead of asking [`Self::is_running`] every frame while they
    /// run. A report with no run (nothing to check, or read from a saved design) wakes nothing.
    pub fn on_end(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        let Some(handle) = &self.0 else { return };
        if !handle.0.set_wake(wake.clone()) {
            wake();
        }
    }

    /// Run `f` once when the checks end, or at once if they have ended or there is no run, with
    /// how they ended. Unlike [`Self::on_end`] it takes no window's place (every `f` given runs),
    /// and `f` holds no copy of the run, so the run still stops when nobody holds the import.
    pub(super) fn after_end(&self, f: AfterEnd) {
        match &self.0 {
            Some(handle) => {
                if let Some(f) = handle.0.set_after(f) {
                    f(handle.0.settled().as_ref().map_or(Ended::Stopped, Ended::of));
                }
            }
            None => f(Ended::Found { issues: Arc::default(), heals: None }),
        }
    }

    /// What the checks found, `None` while they run: a `NeedsRepair` issue for each part a check
    /// fails or cannot run on, in the order the parts were read.
    pub fn issues(&self) -> Option<Arc<Vec<ImportIssue>>> {
        match &self.0 {
            None => Some(Arc::default()),
            // A stopped run keeps nothing it found, but it has ended: `Some` with no issues, not
            // `None`, which would still say it is running.
            Some(h) => h.0.settled().map(|s| if s.stopped { Arc::default() } else { s.issues }),
        }
    }

    /// The bodies whose parts the checks healed, once they have ended (`None` while they run,
    /// when a token stopped them, or when no part was healed).
    pub fn heals(&self) -> Option<Arc<ImportHeals>> {
        self.0.as_ref().and_then(|h| h.0.settled()).and_then(|s| s.heals)
    }

    /// [`Self::heals`], waiting for the checks to end.
    pub fn wait_heals(&self) -> Option<Arc<ImportHeals>> {
        self.0.as_ref().and_then(|h| h.0.wait().heals)
    }

    /// [`Self::issues`], waiting for the checks to end; `None` when a token stopped them.
    pub fn wait(&self) -> Option<Arc<Vec<ImportIssue>>> {
        match &self.0 {
            None => Some(Arc::default()),
            Some(h) => {
                let s = h.0.wait();
                (!s.stopped).then_some(s.issues)
            }
        }
    }

    /// Wait for the checks to end, polling `stop` (as well as this thread's stop token and watch)
    /// on a timed wait so a caller that cancels returns [`ImportCheckWait::Stopped`] without
    /// cancelling a run other sessions share.
    pub fn wait_until(&self, mut stop: impl FnMut() -> bool) -> ImportCheckWait {
        match &self.0 {
            None => ImportCheckWait::Finished(Arc::default()),
            Some(h) => {
                match h.0.wait_until(|| stop() || solidcraft_smlib::stop::current().is_some_and(|s| s.is_stopped()) || crate::watch::cancelled()) {
                    Some(s) if s.stopped => ImportCheckWait::Cancelled,
                    Some(s) => ImportCheckWait::Finished(s.issues),
                    None => ImportCheckWait::Stopped,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An import's check of a part says "not checked" when SMLib's check does not run on it,
    /// never that it passes.
    #[test]
    fn a_part_the_check_does_not_run_on_is_not_reported_as_passing() {
        use solidcore_record::Vec3;
        let part = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        assert!(matches!(check_body(&part), Outcome::Passes));
        let outcome = crate::validation::with_check_refused(|| check_body(&part));
        assert!(!matches!(outcome, Outcome::Passes), "{outcome:?}");
        let why = outcome.why().expect("the import says why");
        assert_eq!(why, "SMLib's check did not run: not checked: SMLib refuses the body (refused for a test)");
    }

    /// The operations panel reads the stage and how far it is without waiting on the workers,
    /// and its Cancel stops the run: the progress stays until the run ends.
    #[test]
    fn progress_names_the_stage_and_cancel_stops_the_run() {
        let (checks, shared) = ImportChecks::shared(None);
        assert_eq!(checks.progress(), Some(ImportCheckProgress { stage: ImportCheckStage::Checking, done: 0, total: 0, cancelled: false }));
        shared.begin(ImportCheckStage::Checking, 3);
        shared.item_finished();
        assert_eq!(checks.progress(), Some(ImportCheckProgress { stage: ImportCheckStage::Checking, done: 1, total: 3, cancelled: false }));
        // The heal starts with its own total, not the check's.
        shared.begin(ImportCheckStage::Healing, 2);
        shared.item_finished();
        assert_eq!(checks.progress(), Some(ImportCheckProgress { stage: ImportCheckStage::Healing, done: 1, total: 2, cancelled: false }));
        assert!(!checks.cancelling());
        checks.cancel();
        assert!(checks.cancelling());
        assert_eq!(checks.progress().map(|p| p.cancelled), Some(true));
        assert!(checks.is_running(), "the worker finishes its step first");
        shared.finish(Settled { issues: Arc::default(), stopped: true, heals: None, gave_up: false });
        assert!(!checks.is_running());
        assert_eq!(checks.progress(), None, "an ended run has no progress");
    }

    /// A caller's stop interrupts `wait_until` without cancelling a shared check run: the run
    /// keeps going and still finishes with its issues once settled, while a run cancelled itself
    /// reports `Cancelled`.
    #[test]
    fn wait_until_returns_stopped_on_caller_token_without_cancelling_shared_run() {
        let (checks, end) = ImportChecks::running_for_tests();
        let peer = checks.clone();
        // Stopping through the closure returns Stopped while leaving the shared run untouched.
        assert_eq!(checks.wait_until(|| true), ImportCheckWait::Stopped);
        assert!(peer.is_running());
        assert!(!peer.cancelling());
        // Stopping through the thread's stop token wakes a blocked wait on the timed poll.
        let stop = solidcraft_smlib::stop::Stop::new();
        let stop_later = stop.clone();
        let waiter = std::thread::spawn(move || stop.within(|| checks.wait_until(|| false)));
        std::thread::sleep(std::time::Duration::from_millis(30));
        stop_later.stop();
        assert_eq!(waiter.join().ok(), Some(ImportCheckWait::Stopped));
        assert!(peer.is_running());
        assert!(!peer.cancelling());
        // The shared run finishes cleanly with its findings intact.
        let issue = ImportIssue {
            kind: IssueKind::NeedsRepair,
            item: None,
            part: "part".into(),
            paths: Vec::new(),
            faces: 0,
            times: 1,
            detail: "needs repair".into(),
        };
        end(vec![issue.clone()]);
        assert_eq!(peer.wait_until(|| false), ImportCheckWait::Finished(Arc::new(vec![issue])));
        // A run that was itself cancelled reports Cancelled.
        let (cancelled_run, end_cancelled) = ImportChecks::running_for_tests();
        cancelled_run.cancel();
        end_cancelled(Vec::new());
        assert_eq!(cancelled_run.wait_until(|| false), ImportCheckWait::Cancelled);
    }
}
