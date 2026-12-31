//! Converted STEP imports kept between runs, so a design, link or session that holds a STEP
//! file opens without reading, healing, converting or re-measuring it again when nothing it is
//! made from has changed.
//!
//! The application installs a store ([`set_import_store`]): the folder of its cached imports,
//! and who computes what is kept there (the model cache's key: its format, the kernel and the
//! source the model is evaluated from). An import is found by the SHA-256 of the STEP text
//! (header timestamps pinned by the import entry points, so a re-exported unchanged file hits), the
//! body it selects, the tolerance heal preference, the rigor it is read under, and that identity:
//! other bytes, settings, kernel or source are another entry, so the file is read again. An
//! import is kept once SMLib's check of its parts has ended, unless a token stopped it: the
//! import as read, with what the check found, the parts it healed, and each body's exact mass
//! properties and tight bounding box. It comes back as the read did with that check run ended,
//! so the design takes what the check found and healed as it does when a check ends after a read
//! ([`crate::ImportChecks`]), without running it again, and every subsequent bounds or mass
//! query hits the body's populated caches without rebuilding an SMLib handle. Bodies are kept in
//! the native B-rep encoding the model cache uses, which gives back each body number for number,
//! and the copies of a part placed more than once still share one display. An entry that cannot
//! be read back whole is a miss, and the file is read.

use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::checks::{Ended, HealedBody, ImportChecks};
use super::{FileMaterial, ImportIssue, ImportReport, ImportedBody, PartShape, ReadMode, StepImport, StepNode};
use crate::{KernelError, Result};

/// Where converted imports are kept, and who computed them: kernel-api's trait, so a build with
/// no kernel names it too.
pub use solidcraft_kernel_api::import::ImportStore;

static STORE: RwLock<Option<Arc<dyn ImportStore>>> = RwLock::new(None);

/// Keep this process's converted STEP imports in `store` (`None`: none are kept or found).
pub fn set_import_store(store: Option<Arc<dyn ImportStore>>) {
    *STORE.write().unwrap_or_else(PoisonError::into_inner) = store;
}

std::thread_local! {
    /// [`with_import_store`]'s store on this thread.
    static ON_THREAD: std::cell::RefCell<Option<Arc<dyn ImportStore>>> = const { std::cell::RefCell::new(None) };
}

/// Run `f` with `store` as the import store of the imports read on this thread, whatever
/// [`set_import_store`] installed: tests, which share one process, keep their entries apart.
#[doc(hidden)]
pub fn with_import_store<R>(store: Arc<dyn ImportStore>, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Arc<dyn ImportStore>>);
    impl Drop for Restore {
        fn drop(&mut self) {
            let previous = self.0.take();
            ON_THREAD.with(|s| *s.borrow_mut() = previous);
        }
    }
    let _restore = Restore(ON_THREAD.with(|s| s.replace(Some(store))));
    f()
}

/// The installed store, with the key of `text` read selecting `body_index`, healing or not
/// (`heal`), and reading it as `mode` says (a new import's way, or that of a saved design and in
/// the shapes it holds), under this thread's rigor.
pub(super) fn find(text: &str, body_index: Option<usize>, heal: bool, mode: ReadMode) -> Option<(Arc<dyn ImportStore>, String)> {
    let store = ON_THREAD.with(|s| s.borrow().clone()).or_else(|| STORE.read().unwrap_or_else(PoisonError::into_inner).clone())?;
    let key = key(store.identity(), text, body_index, heal, mode, &format!("{:?}", crate::rigor::rigor()));
    Some((store, key))
}

/// The bytes' format: a reader of another one finds nothing.
/// 3: bodies keep their exact mass properties and tight bounding box.
/// 4: bodies keep the material the file states, so an import kept before that is read again.
/// 5: the import keeps the shapes of the parts the file gives alternatives of.
/// 6: bodies keep the names the file gives their colours.
/// 7: flat faces written as B-splines are planes, so an import kept before that is read again.
/// 10: the import says which bodies are only templates, so an import kept before that is read again.
const MAGIC: &[u8; 8] = b"SCSTEP10";

fn key(identity: &str, text: &str, body_index: Option<usize>, heal: bool, mode: ReadMode, rigor: &str) -> String {
    let text = Sha256::digest(text.as_bytes());
    let saved = mode.saved.map(super::outline);
    // The optional metadata fits the existing format. Re-read imports cached before tasks were indexed.
    let what = serde_json::json!([
        MAGIC.as_slice(),
        "step_tasks",
        identity,
        format!("{text:x}"),
        body_index,
        heal,
        rigor,
        mode.read.closed_surface_models,
        mode.read.complex_unit_factors,
        saved
    ]);
    format!("{:x}", Sha256::digest(what.to_string().as_bytes()))
}

/// The import kept under `key`, `None` when there is none or it does not read back whole.
pub(super) fn load(store: &dyn ImportStore, key: &str) -> Option<StepImport> {
    let bytes = store.read(key)?;
    let _span = solidcraft_profile::span("import", "step.stored");
    decode(&bytes).map_err(|e| log::info!("a kept STEP import is not used: {e}")).ok()
}

/// Imports waiting to be kept: their check runs, or their entry is being written.
static PENDING: (std::sync::Mutex<usize>, std::sync::Condvar) = (std::sync::Mutex::new(0), std::sync::Condvar::new());

/// One import waiting to be kept ([`PENDING`]), until dropped.
struct Pending;

impl Pending {
    fn new() -> Self {
        *PENDING.0.lock().unwrap_or_else(PoisonError::into_inner) += 1;
        Pending
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        let mut n = PENDING.0.lock().unwrap_or_else(PoisonError::into_inner);
        *n = n.saturating_sub(1);
        PENDING.1.notify_all();
    }
}

/// Wait until every import read so far is kept or let go: its check has ended and its entry is
/// written (or not kept). For a program about to end, such as the CLI's `bench-open`, whose
/// imports would otherwise be read again by the next run.
pub fn wait_for_kept_imports() {
    let mut n = PENDING.0.lock().unwrap_or_else(PoisonError::into_inner);
    while *n > 0 {
        n = PENDING.1.wait(n).unwrap_or_else(PoisonError::into_inner);
    }
}

/// Whether the program is ending ([`finish_kept_imports`]).
static ENDING: AtomicBool = AtomicBool::new(false);

/// For a program about to end, such as a command-line run: wait until every import read so far is
/// kept or let go, as [`wait_for_kept_imports`] does, but without the mass properties and boxes of
/// its bodies not worked out yet ([`warm_measures`]): on a large import they take longer than the
/// read itself. An import kept without them comes back without them, and they are worked out when
/// asked for. From now on imports are kept that way.
pub fn finish_kept_imports() {
    ENDING.store(true, Ordering::Relaxed);
    wait_for_kept_imports();
}

/// Stops the work of [`warm_measures`] when the program ends.
struct UntilTheEnd;

impl crate::watch::Watch for UntilTheEnd {
    fn cancelled(&self) -> bool {
        ENDING.load(Ordering::Relaxed)
    }
    fn progress(&self, _: &'static str, _: usize, _: usize) {}
}

/// Keep `imp` under `key` once its SMLib check has ended, with what the check found and healed,
/// unless a token stopped it. Encoded and written on a thread of its own: neither the check nor
/// the caller waits. What is kept is a copy of the import as read, without its check, held until
/// the check ends: the design may let go of the read before then (it keeps the bodies, not the
/// import), and the check still stops when nobody holds the import any more.
pub(super) fn keep_when_checked(store: Arc<dyn ImportStore>, key: String, imp: &StepImport) {
    let checked = !imp.report.checks.is_empty();
    let mut read = imp.clone();
    read.report.checks = ImportChecks::default();
    let pending = Pending::new();
    imp.report.checks.after_end(Box::new(move |ended| {
        let Ended::Found { issues, heals } = ended else { return };
        let write = move || {
            let _pending = pending;
            let healed = heals.as_deref().map_or(&[][..], super::ImportHeals::bodies);
            match encode_with(&read, checked.then_some((&issues[..], healed)), Arc::new(UntilTheEnd)) {
                Ok(bytes) => store.write(&key, &bytes),
                Err(e) => log::info!("a STEP import was not kept: {e}"),
            }
        };
        #[cfg(not(target_arch = "wasm32"))]
        if let Err(e) = crate::par::kernel_thread("step-store").spawn(write) {
            log::info!("a STEP import was not kept: {e}");
        }
        #[cfg(target_arch = "wasm32")]
        write();
    }));
}

/// What is kept of an import besides its bodies' B-reps.
#[derive(Serialize, Deserialize)]
struct Kept {
    bodies: Vec<KeptBody>,
    /// The parts whose display placed copies share ([`crate::Body::display_share`]), each the
    /// length of its encoded B-rep, which follows the healed parts' in the bytes.
    shares: Vec<u64>,
    tree: Vec<StepNode>,
    template_bodies: Vec<usize>,
    /// The read's own warnings and report: what the check found is in `check`.
    warnings: Vec<String>,
    report: ImportReport,
    /// How the SMLib check of the parts ended, when the read ran one.
    check: Option<KeptCheck>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    representations: Vec<PartShape>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    step_tasks: Vec<solidcraft_kernel_api::import::StepTaskRecord>,
    schema: String,
    system: String,
    preprocessor: String,
    description: String,
    #[serde(default)]
    author: String,
    #[serde(default)]
    organization: String,
    #[serde(default)]
    authors: Vec<String>,
    #[serde(default)]
    organizations: Vec<String>,
    #[serde(default)]
    file_name: String,
    #[serde(default)]
    time_stamp: String,
    #[serde(default)]
    authorization: String,
}

/// What an import's check found, and the parts it healed (their B-reps follow the bodies').
#[derive(Serialize, Deserialize)]
struct KeptCheck {
    issues: Vec<ImportIssue>,
    healed: Vec<KeptHeal>,
}

/// Exact SMLib mass properties and tight bounding box of a kept B-rep body, stored as raw
/// IEEE-754 bit patterns so a warm cache hit reproduces [`crate::measure_mass`] and
/// [`crate::Body::exact_bounds`] bit-for-bit without rebuilding an SMLib handle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct KeptMeasure {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mass_bits: Option<[u64; 5]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bounds_bits: Option<[u64; 6]>,
}

impl KeptMeasure {
    fn of(body: &crate::Body) -> Self {
        let (mass_bits, bounds_bits) = body.cached_measure_bits();
        Self { mass_bits, bounds_bits }
    }

    fn is_empty(&self) -> bool {
        self.mass_bits.is_none() && self.bounds_bits.is_none()
    }

    fn seed(self, body: &crate::Body) -> Result<()> {
        if !body.seed_cached_measure_bits(self.mass_bits, self.bounds_bits) {
            return Err(invalid("body mass properties or bounds"));
        }
        Ok(())
    }
}

/// What the import found of a kept body's record ([`crate::validation::Known`]): SMLib's check of
/// it and the heals tried on it that kept nothing, so that Repair Part on a part the import
/// already checked and healed answers without running them again (solidcore#3653). A bad-gap
/// repair is the user's, at the gap they give: it is not kept.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct KeptKnown {
    /// The check's failed-test count and its text, when it ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    check: Option<(usize, String)>,
    /// How each heal tried ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tolerance: Option<KeptUntaken>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    cusps: Option<KeptUntaken>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    seams: Option<KeptUntaken>,
}

/// [`crate::validation::Untaken`], kept.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum KeptUntaken {
    NotKept,
    CouldNotRun(String),
}

impl KeptUntaken {
    /// `u` kept: an end it can say again from the file (an error other than a heal that could
    /// not run is not kept).
    fn of(u: crate::validation::Untaken) -> Option<Self> {
        match u {
            crate::validation::Untaken::NotKept => Some(KeptUntaken::NotKept),
            crate::validation::Untaken::Failed(crate::KernelError::Heal(crate::HealFailure::CouldNotRun(why))) => Some(KeptUntaken::CouldNotRun(why)),
            crate::validation::Untaken::Failed(_) => None,
        }
    }

    fn untaken(self) -> crate::validation::Untaken {
        match self {
            KeptUntaken::NotKept => crate::validation::Untaken::NotKept,
            KeptUntaken::CouldNotRun(why) => crate::validation::Untaken::Failed(crate::KernelError::Heal(crate::HealFailure::CouldNotRun(why))),
        }
    }
}

impl KeptKnown {
    /// What is known of `body`'s record, with the heals that decided on its own check.
    fn of(body: &crate::Body) -> Self {
        let check = crate::validation::known_check(body);
        let kept = |h: Option<crate::validation::Heal>| h.filter(|h| h.on.is_none()).and_then(|h| KeptUntaken::of(h.untaken));
        let tried = crate::validation::tried(body);
        Self { check: check.map(|c| (c.failures, c.text)), tolerance: kept(tried.tolerance), cusps: kept(tried.cusps), seams: kept(tried.seams) }
    }

    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    fn seed(self, body: &crate::Body) {
        if self.is_empty() {
            return;
        }
        let Some((failures, text)) = self.check else { return };
        let check = solidcraft_smlib::CheckReport { failures, text };
        let heal = |k: Option<KeptUntaken>| k.map(|k| crate::validation::Heal { untaken: k.untaken(), on: None });
        crate::validation::know(body, |k| {
            k.check = Some(check);
            k.tried.tolerance = k.tried.tolerance.take().or_else(|| heal(self.tolerance));
            k.tried.cusps = k.tried.cusps.take().or_else(|| heal(self.cusps));
            k.tried.seams = k.tried.seams.take().or_else(|| heal(self.seams));
        });
    }
}

/// The names the file gives a kept body's colours ([`crate::Paint`]), which the native B-rep
/// encoding leaves out: the body colour's, and each named face colour's with its face.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct KeptColourNames {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    body: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    faces: Vec<(usize, String)>,
}

impl KeptColourNames {
    fn of(body: &crate::Body) -> Self {
        let Some(paint) = body.paint() else { return Self::default() };
        Self { body: paint.name.clone(), faces: paint.faces.iter().filter_map(|f| Some((f.face, f.name.clone()?))).collect() }
    }

    fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// `body`, its paint named as it was; [`crate::Body::with_paint`] cleans the names, which
    /// come from a file. A name for a face without a colour of its own is left out.
    fn named(self, body: crate::Body) -> crate::Body {
        if self.is_empty() {
            return body;
        }
        let Some(mut paint) = body.paint().cloned() else { return body };
        paint.name = self.body;
        let mut faces: HashMap<usize, String> = self.faces.into_iter().collect();
        for f in &mut paint.faces {
            f.name = faces.remove(&f.face);
        }
        body.with_paint(Some(paint))
    }
}

/// A [`HealedBody`] but its B-rep.
#[derive(Serialize, Deserialize)]
struct KeptHeal {
    index: usize,
    face_origin: Vec<u64>,
    face_source: Vec<usize>,
    bytes: u64,
    share: Option<(usize, [[f64; 4]; 4])>,
    #[serde(default, skip_serializing_if = "KeptMeasure::is_empty")]
    measure: KeptMeasure,
    #[serde(default, skip_serializing_if = "KeptKnown::is_empty")]
    known: KeptKnown,
    #[serde(default, skip_serializing_if = "KeptColourNames::is_empty")]
    colour_names: KeptColourNames,
}

/// An [`ImportedBody`] but its B-rep, which follows the record in the bytes.
#[derive(Serialize, Deserialize)]
struct KeptBody {
    source_item: u64,
    face_origin: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    face_numbers: Option<Vec<usize>>,
    name: String,
    common_face_name: Option<String>,
    color: Option<[f32; 3]>,
    path: Vec<String>,
    instance: Option<String>,
    closed: bool,
    file_faces: usize,
    refused: Option<String>,
    /// What the body's notes say of how it was imported.
    #[serde(default)]
    import_note: Option<String>,
    hidden: bool,
    layer: Option<String>,
    #[serde(default)]
    material: Option<FileMaterial>,
    /// The length of its encoded B-rep.
    bytes: u64,
    /// The shared display it shows (an index into [`Kept::shares`]) and where it places it, when
    /// it is a placed copy of a part the import read once.
    share: Option<(usize, [[f64; 4]; 4])>,
    /// Precomputed exact mass properties and tight bounding box of this body.
    #[serde(default, skip_serializing_if = "KeptMeasure::is_empty")]
    measure: KeptMeasure,
    /// What the import found of this body's record.
    #[serde(default, skip_serializing_if = "KeptKnown::is_empty")]
    known: KeptKnown,
    #[serde(default, skip_serializing_if = "KeptColourNames::is_empty")]
    colour_names: KeptColourNames,
}

fn invalid(detail: impl std::fmt::Display) -> KernelError {
    KernelError::Invalid(format!("kept STEP import: {detail}"))
}

/// `imp` as it is, its check (if any) ended: for tests.
#[cfg(test)]
pub(super) fn encode(imp: &StepImport) -> Result<Vec<u8>> {
    encode_until(imp, Arc::new(UntilTheEnd))
}

/// [`encode`], its bodies measured until `until` is cancelled.
#[cfg(test)]
pub(super) fn encode_until(imp: &StepImport, until: Arc<dyn crate::watch::Watch>) -> Result<Vec<u8>> {
    let found = imp.report.checks.issues().ok_or_else(|| invalid("its check is still running"))?;
    let heals = imp.report.checks.heals();
    let healed = heals.as_deref().map_or(&[][..], super::ImportHeals::bodies);
    let mut read = imp.clone();
    read.report.checks = ImportChecks::default();
    encode_with(&read, (!imp.report.checks.is_empty()).then_some((&found[..], healed)), until)
}

/// Shared displays, numbered as first seen.
#[derive(Default)]
struct Shares(Vec<crate::DisplayShare>);

impl Shares {
    fn of(&mut self, body: &crate::Body) -> Option<(usize, [[f64; 4]; 4])> {
        let (share, t) = body.display_share()?;
        let index = self.0.iter().position(|s| s.id() == share.id()).unwrap_or_else(|| {
            self.0.push(share);
            self.0.len() - 1
        });
        Some((index, t))
    }
}

/// Precompute exact mass properties and tight bounding boxes for `bodies` not yet measured,
/// deduplicated by underlying record identity, in parallel via [`crate::measure_mass_many`].
/// Individual measurement failures are ignored so an unmeasurable body never blocks caching;
/// a body that fails mass integration still tries [`crate::Body::exact_bounds`]. Stopped when
/// `until` is cancelled: the bodies left stay unmeasured.
fn warm_measures(bodies: &[&crate::Body], until: Arc<dyn crate::watch::Watch>) {
    let mut seen = HashSet::with_capacity(bodies.len());
    let to_measure: Vec<&crate::Body> = bodies
        .iter()
        .copied()
        .filter(|b| !b.is_mesh() && b.caches_smlib_mass() && (b.cached_mass().is_none() || b.cached_bounds().is_none()) && seen.insert(b.solid_id()))
        .collect();
    if to_measure.is_empty() {
        return;
    }
    let results = crate::watch::watching(until.clone(), || crate::measure_mass_many(&to_measure));
    for (body, res) in to_measure.into_iter().zip(results) {
        if until.cancelled() {
            return;
        }
        if res.is_err() && body.cached_bounds().is_none() {
            let _ = body.exact_bounds();
        }
    }
}

/// `read` (the import as read, without its check) and how its check ended (`check`: what it
/// found and the parts it healed). The magic, the record's length and the record (JSON), then
/// the native encoding of each body, of each healed part, and of each shared display's part (the
/// model cache keeps placed copies the same way). The bodies are measured first, until `until` is
/// cancelled ([`warm_measures`]).
fn encode_with(read: &StepImport, check: Option<(&[ImportIssue], &[HealedBody])>, until: Arc<dyn crate::watch::Watch>) -> Result<Vec<u8>> {
    let _span = solidcraft_profile::span("import", "step.keep");
    let mut all_bodies: Vec<&crate::Body> = read.bodies.iter().map(|b| &b.body).collect();
    if let Some((_, healed)) = check {
        all_bodies.extend(healed.iter().map(|h| &h.body));
    }
    warm_measures(&all_bodies, until.clone());
    // Not asked of a body once `until` is cancelled: one being measured elsewhere is waited for.
    let measure = |body: &crate::Body| if until.cancelled() { KeptMeasure::default() } else { KeptMeasure::of(body) };
    let mut breps = Vec::new();
    let mut shares = Shares::default();
    let mut bodies = Vec::with_capacity(read.bodies.len());
    for b in &read.bodies {
        let brep = crate::encode_native_body(&b.body)?;
        bodies.push(KeptBody {
            source_item: b.source_item,
            face_origin: b.face_origin.clone(),
            face_numbers: b.face_numbers.clone(),
            name: b.name.clone(),
            common_face_name: b.common_face_name.clone(),
            color: b.color,
            path: b.path.clone(),
            instance: b.instance.clone(),
            closed: b.closed,
            file_faces: b.file_faces,
            refused: b.refused.clone(),
            import_note: b.body.import_note.as_deref().map(str::to_owned),
            hidden: b.hidden,
            layer: b.layer.clone(),
            material: b.material.clone(),
            bytes: brep.len() as u64,
            share: shares.of(&b.body),
            measure: measure(&b.body),
            known: KeptKnown::of(&b.body),
            colour_names: KeptColourNames::of(&b.body),
        });
        breps.push(brep);
    }
    let check = match check {
        Some((issues, healed)) => {
            let mut kept = Vec::with_capacity(healed.len());
            for h in healed {
                let brep = crate::encode_native_body(&h.body)?;
                kept.push(KeptHeal {
                    index: h.index,
                    face_origin: h.face_origin.clone(),
                    face_source: h.face_source.clone(),
                    bytes: brep.len() as u64,
                    share: shares.of(&h.body),
                    measure: measure(&h.body),
                    known: KeptKnown::of(&h.body),
                    colour_names: KeptColourNames::of(&h.body),
                });
                breps.push(brep);
            }
            Some(KeptCheck { issues: issues.to_vec(), healed: kept })
        }
        None => None,
    };
    let mut share_lengths = Vec::with_capacity(shares.0.len());
    for share in &shares.0 {
        let brep = crate::encode_native_body(share.original())?;
        share_lengths.push(brep.len() as u64);
        breps.push(brep);
    }
    let kept = Kept {
        bodies,
        shares: share_lengths,
        tree: read.tree.clone(),
        template_bodies: read.template_bodies.clone(),
        warnings: read.warnings.clone(),
        report: read.report.clone(),
        check,
        representations: read.representations.clone(),
        step_tasks: read.step_tasks.clone(),
        schema: read.schema.clone(),
        system: read.system.clone(),
        preprocessor: read.preprocessor.clone(),
        description: read.description.clone(),
        author: read.author.clone(),
        organization: read.organization.clone(),
        authors: read.authors.clone(),
        organizations: read.organizations.clone(),
        file_name: read.file_name.clone(),
        time_stamp: read.time_stamp.clone(),
        authorization: read.authorization.clone(),
    };
    let record = serde_json::to_vec(&kept).map_err(invalid)?;
    let mut out = Vec::with_capacity(16 + record.len() + breps.iter().map(Vec::len).sum::<usize>());
    out.write_all(MAGIC).map_err(invalid)?;
    out.write_all(&(record.len() as u64).to_le_bytes()).map_err(invalid)?;
    out.write_all(&record).map_err(invalid)?;
    for brep in breps {
        out.write_all(&brep).map_err(invalid)?;
    }
    Ok(out)
}

/// [`encode_with`]'s bytes as the import they keep, its check (when it ran one) ended as it did.
/// They come from a file: every length and index is checked against what there is, and each
/// B-rep is decoded as the model cache decodes its bodies.
pub(super) fn decode(bytes: &[u8]) -> Result<StepImport> {
    let mut rest = bytes;
    let mut magic = [0u8; 8];
    rest.read_exact(&mut magic).map_err(invalid)?;
    if &magic != MAGIC {
        return Err(invalid("another format"));
    }
    let mut len = [0u8; 8];
    rest.read_exact(&mut len).map_err(invalid)?;
    let kept: Kept = serde_json::from_slice(take(&mut rest, u64::from_le_bytes(len))?).map_err(invalid)?;
    let count = kept.bodies.len();
    let healed = kept.check.as_ref().map_or(0, |c| c.healed.len());
    if count > super::MAX_BODIES || healed > count || kept.shares.len() > count + healed {
        return Err(invalid("too many bodies"));
    }
    // The B-reps are read where they are in `bytes`, not copied: the bodies', then the healed
    // parts'.
    let mut breps = Vec::with_capacity(count + healed);
    for b in &kept.bodies {
        breps.push(take(&mut rest, b.bytes)?);
    }
    for h in kept.check.iter().flat_map(|c| &c.healed) {
        breps.push(take(&mut rest, h.bytes)?);
    }
    // The shares' B-reps up to the first one cut short: a share before it that does not decode
    // is still the error, as when each share was decoded as it was taken.
    let mut share_breps = Vec::new();
    let mut cut = None;
    for len in &kept.shares {
        match take(&mut rest, *len) {
            Ok(brep) => share_breps.push(brep),
            Err(e) => {
                cut = Some(e);
                break;
            }
        }
    }
    let shares = decode_breps(&share_breps).into_iter().map(|r| r.map(crate::DisplayShare::new)).collect::<Result<Vec<_>>>()?;
    if let Some(e) = cut {
        return Err(e);
    }
    if !rest.is_empty() {
        return Err(invalid("bytes after the last body"));
    }
    // The bodies' and healed parts' B-reps, each decoded on its own, taken below in order.
    let mut decoded = decode_breps(&breps).into_iter();
    let mut next_decoded = || decoded.next().unwrap_or_else(|| Err(invalid("missing body")));
    let shared = |body: crate::Body, share: Option<(usize, [[f64; 4]; 4])>| -> Result<crate::Body> {
        Ok(match share {
            Some((index, t)) => body.with_display_share(shares.get(index).ok_or_else(|| invalid("shared part index"))?, t),
            None => body,
        })
    };
    let mut bodies = Vec::with_capacity(count);
    for b in kept.bodies {
        let body = b.colour_names.named(shared(next_decoded()?, b.share)?);
        b.measure.seed(&body)?;
        let body = match b.import_note {
            Some(note) => body.with_import_note(note),
            None => body,
        };
        b.known.seed(&body);
        bodies.push(ImportedBody {
            source_item: b.source_item,
            face_origin: b.face_origin,
            face_numbers: b.face_numbers,
            name: b.name,
            common_face_name: b.common_face_name,
            body,
            color: b.color,
            path: b.path,
            instance: b.instance,
            closed: b.closed,
            file_faces: b.file_faces,
            refused: b.refused,
            hidden: b.hidden,
            layer: b.layer,
            material: b.material,
        });
    }
    let checks = match kept.check {
        Some(check) => {
            let mut healed = Vec::with_capacity(check.healed.len());
            for h in check.healed {
                if h.index >= count {
                    return Err(invalid("healed body index"));
                }
                let body = h.colour_names.named(shared(next_decoded()?, h.share)?);
                h.measure.seed(&body)?;
                h.known.seed(&body);
                healed.push(HealedBody { index: h.index, body, face_origin: h.face_origin, face_source: h.face_source });
            }
            ImportChecks::ended(check.issues, healed)
        }
        None => ImportChecks::default(),
    };
    Ok(StepImport {
        bodies,
        tree: kept.tree,
        template_bodies: kept.template_bodies,
        warnings: kept.warnings,
        report: ImportReport { checks, ..kept.report },
        representations: kept.representations,
        step_tasks: kept.step_tasks,
        schema: kept.schema,
        system: kept.system,
        preprocessor: kept.preprocessor,
        description: kept.description,
        author: kept.author,
        organization: kept.organization,
        authors: kept.authors,
        organizations: kept.organizations,
        file_name: kept.file_name,
        time_stamp: kept.time_stamp,
        authorization: kept.authorization,
    })
}

/// The next `len` bytes of `rest`, borrowed from the same bytes, and `rest` moved past them.
fn take<'a>(rest: &mut &'a [u8], len: u64) -> Result<&'a [u8]> {
    let whole: &'a [u8] = rest;
    let len = usize::try_from(len).ok().filter(|n| *n <= whole.len()).ok_or_else(|| invalid("cut short"))?;
    let (head, tail) = whole.split_at(len);
    *rest = tail;
    Ok(head)
}

/// Each B-rep decoded as the model cache decodes its bodies, on threads, in order: a decode
/// reads only its own bytes, so the bodies and the first error are those of a serial decode.
fn decode_breps(breps: &[&[u8]]) -> Vec<Result<crate::Body>> {
    crate::par::map_on_threads(breps, super::parallel::workers(), |brep| {
        #[cfg(test)]
        if std::thread::current().name() == Some("solidcraft-each") {
            DECODED_ON_HELPERS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        crate::decode_native_body(brep)
    })
    .into_iter()
    .map(|r| r.unwrap_or_else(|| Err(KernelError::Internal("kept STEP import: a B-rep decode failed".into()))))
    .collect()
}

/// B-reps [`decode_breps`] decoded on a helper thread, not the caller's.
#[cfg(test)]
pub(super) static DECODED_ON_HELPERS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// [`decode`] as it was before it decoded on threads, one B-rep after another: the reference of
/// the tests, kept beside the record types it reads, which are private here.
#[cfg(test)]
pub(super) fn decode_serial(bytes: &[u8]) -> Result<StepImport> {
    let mut rest = bytes;
    let mut magic = [0u8; 8];
    rest.read_exact(&mut magic).map_err(invalid)?;
    if &magic != MAGIC {
        return Err(invalid("another format"));
    }
    let take = |rest: &mut &[u8], len: u64| -> Result<Vec<u8>> {
        let len = usize::try_from(len).ok().filter(|n| *n <= rest.len()).ok_or_else(|| invalid("cut short"))?;
        let (head, tail) = rest.split_at(len);
        *rest = tail;
        Ok(head.to_vec())
    };
    let mut len = [0u8; 8];
    rest.read_exact(&mut len).map_err(invalid)?;
    let record = take(&mut rest, u64::from_le_bytes(len))?;
    let kept: Kept = serde_json::from_slice(&record).map_err(invalid)?;
    let (count, healed) = (kept.bodies.len(), kept.check.as_ref().map_or(0, |c| c.healed.len()));
    if count > super::MAX_BODIES || healed > count || kept.shares.len() > count + healed {
        return Err(invalid("too many bodies"));
    }
    let body_breps = kept.bodies.iter().map(|b| take(&mut rest, b.bytes)).collect::<Result<Vec<_>>>()?;
    let heal_breps = kept.check.iter().flat_map(|c| &c.healed).map(|h| take(&mut rest, h.bytes)).collect::<Result<Vec<_>>>()?;
    let shares = kept
        .shares
        .iter()
        .map(|len| Ok(crate::DisplayShare::new(crate::decode_native_body(&take(&mut rest, *len)?)?)))
        .collect::<Result<Vec<_>>>()?;
    if !rest.is_empty() {
        return Err(invalid("bytes after the last body"));
    }
    let shared = |brep: &[u8], share: Option<(usize, [[f64; 4]; 4])>| -> Result<crate::Body> {
        let body = crate::decode_native_body(brep)?;
        Ok(match share {
            Some((index, t)) => body.with_display_share(shares.get(index).ok_or_else(|| invalid("shared part index"))?, t),
            None => body,
        })
    };
    let mut bodies = Vec::new();
    for (b, brep) in kept.bodies.into_iter().zip(body_breps) {
        let body = b.colour_names.named(shared(&brep, b.share)?);
        b.measure.seed(&body)?;
        let body = match b.import_note {
            Some(note) => body.with_import_note(note),
            None => body,
        };
        bodies.push(ImportedBody {
            source_item: b.source_item,
            face_origin: b.face_origin,
            face_numbers: b.face_numbers,
            name: b.name,
            common_face_name: b.common_face_name,
            body,
            color: b.color,
            path: b.path,
            instance: b.instance,
            closed: b.closed,
            file_faces: b.file_faces,
            refused: b.refused,
            hidden: b.hidden,
            layer: b.layer,
            material: b.material,
        });
    }
    let checks = match kept.check {
        Some(check) => {
            let mut healed = Vec::new();
            for (h, brep) in check.healed.into_iter().zip(heal_breps) {
                if h.index >= count {
                    return Err(invalid("healed body index"));
                }
                let body = h.colour_names.named(shared(&brep, h.share)?);
                h.measure.seed(&body)?;
                healed.push(HealedBody { index: h.index, body, face_origin: h.face_origin, face_source: h.face_source });
            }
            ImportChecks::ended(check.issues, healed)
        }
        None => ImportChecks::default(),
    };
    Ok(StepImport {
        bodies,
        tree: kept.tree,
        template_bodies: kept.template_bodies,
        warnings: kept.warnings,
        report: ImportReport { checks, ..kept.report },
        representations: kept.representations,
        step_tasks: kept.step_tasks,
        schema: kept.schema,
        system: kept.system,
        preprocessor: kept.preprocessor,
        description: kept.description,
        author: kept.author,
        organization: kept.organization,
        authors: kept.authors,
        organizations: kept.organizations,
        file_name: kept.file_name,
        time_stamp: kept.time_stamp,
        authorization: kept.authorization,
    })
}
