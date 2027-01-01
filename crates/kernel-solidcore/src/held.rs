//! Bodies another kernel holds in its own form ([`solidcraft_kernel_api::HeldBody`]), and the
//! count of every read of their record.
//!
//! A held body has no record until something reads it ([`crate::Body::record`], or the kernel's
//! own code reading the body's faces and edges): the first read exports the body
//! ([`solidcraft_kernel_api::HeldBody::export`]) and the record is kept. Every read is counted
//! by the line that asked ([`record_reads`]), the first one of each body as a conversion, so a
//! measurement shows which callers still need the record of a body another kernel holds. A
//! solidcore body is never held: it is its record, and reading it counts nothing.

use std::collections::BTreeMap;
use std::panic::Location;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use solidcore_record::brep::Brep;
use solidcraft_kernel_api::HeldBody;

/// A held body and its record once made ([`crate::body::RecordCell::Held`]).
pub(crate) struct HeldCell {
    pub(crate) body: Arc<dyn HeldBody>,
    /// The record once made ([`HeldCell::record`]).
    made: OnceLock<Made>,
    reads: AtomicU64,
    /// The topology the kernel gave, numbered into canonical order, once asked for; `None` when
    /// it gives none or gives one that does not hold together (the record answers then).
    topology: OnceLock<Walked>,
}

/// What came of asking a held body for its record.
struct Made {
    record: Arc<Brep>,
    /// Why the body did not give one, when it did not.
    failure: Option<String>,
    /// What the record does not hold of the body, by its own indices, where solidcore read it from
    /// the neutral model.
    not_kept: Vec<solidcraft_kernel_api::NotKept>,
}

/// A kernel's topology of a body, numbered: `None` when it gives none that holds together, an
/// error when it said it was stopped ([`HeldCell::topology`]).
type Walked = Result<Option<(crate::topology::Topology, crate::topology::Numbering)>, String>;

impl std::fmt::Debug for HeldCell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HeldCell").field("body", &self.body).field("made", &self.made.get().is_some()).finish_non_exhaustive()
    }
}

/// What `ask` gives of a held body, for a cell every later user of the body reads: run so that no
/// stop reaches it: not the work's own, not the one over its direct calls of solidcore-ops
/// ([`crate::watch::under_stop`]), and not its watch. A kernel that says it was stopped all the
/// same is asked once more, since that says nothing of the body. The answer is final then, and not
/// left open for the next work: what this work reads of the body meanwhile (its bounds, its edges) is
/// kept with it, and would be of an empty record.
fn unstopped<T>(what: &str, ask: impl Fn() -> crate::Result<T>) -> crate::Result<T> {
    let run = || solidcraft_smlib::stop::unstoppable(|| solidcore_ops::cancel::without(|| crate::watch::scoped(None, &ask)));
    match run() {
        Err(crate::KernelError::Stopped(why)) => {
            log::warn!("{what}: the kernel says it was stopped ({why}), and nothing stops it here; it is asked again");
            run()
        }
        given => given,
    }
}

impl HeldCell {
    pub(crate) fn new(body: Arc<dyn HeldBody>) -> HeldCell {
        HeldCell { body, made: OnceLock::new(), reads: AtomicU64::new(0), topology: OnceLock::new() }
    }

    /// The body's topology in canonical indices, walked once from what its kernel gives
    /// ([`HeldBody::topology`]) and kept; `None` when the kernel gives none, or gives one that does
    /// not hold together or panics giving it (logged): the caller reads the record then.
    pub(crate) fn topology(&self) -> Option<&crate::topology::Topology> {
        self.walked().as_ref().ok()?.as_ref().map(|(t, _)| t)
    }

    /// The canonical index of each of the kernel's ids, from the same walk as
    /// [`HeldCell::topology`]; `None` when that gives none.
    pub(crate) fn numbering(&self) -> Option<&crate::topology::Numbering> {
        self.walked().as_ref().ok()?.as_ref().map(|(_, n)| n)
    }

    /// [`HeldCell::numbering`], for work that has no other way to number the body.
    ///
    /// # Errors
    /// The kernel said it was stopped each time it was asked for the topology. That is the answer
    /// for good, so it is no stop of the work that asks here.
    pub(crate) fn numbering_or_why(&self) -> crate::Result<Option<&crate::topology::Numbering>> {
        match self.walked() {
            Ok(walked) => Ok(walked.as_ref().map(|(_, n)| n)),
            Err(why) => Err(crate::KernelError::Invalid(format!("the kernel gives no topology of the body: it says it was stopped ({why})"))),
        }
    }

    /// What [`HeldCell::topology`] keeps. The kernel is asked under no stop ([`unstopped`]): a
    /// body numbered by its record for the work that was stopped, and by its kernel for the next,
    /// could be numbered two ways, since nothing checks that the two list a body alike. The error is
    /// a kernel that says it was stopped each time; the body has no topology then, for good.
    fn walked(&self) -> &Walked {
        self.topology.get_or_init(|| {
            let ask = || match self.body.topology() {
                None => Ok(None),
                Some(t) => crate::topology::canonical(&t.map_err(crate::crossing::failed)?).map(Some).map_err(crate::KernelError::from),
            };
            let given = crate::guard("held body topology", || unstopped("the topology of a held body", ask));
            given.or_else(|e| {
                log::warn!("the body {} holds gives a topology the router cannot number ({e}); its record answers", self.body.backend());
                match e {
                    crate::KernelError::Stopped(why) => Err(why),
                    _ => Ok(None),
                }
            })
        })
    }

    /// The record, exported the first time it is read; every read counted at `at`. Where the
    /// kernel gives no records ([`solidcraft_kernel_api::BackendError::Unsupported`]), solidcore
    /// reads the body from the neutral model ([`crate::crossing::record_of`]), and what that did
    /// not keep is named ([`HeldCell::not_kept`]). A body that does not export (or panics
    /// exporting), or exports a record that fails the record check, reads as an empty record, and
    /// every operation on it is refused with why ([`HeldCell::failure`],
    /// [`crate::Body::require_brep`]): never taken as a body with nothing in it.
    pub(crate) fn record(&self, at: &'static Location<'static>) -> &Arc<Brep> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        note(at, false);
        &self
            .made
            .get_or_init(|| {
                note(at, true);
                let backend = self.body.backend();
                log::trace!("the record of a body {backend} holds is made, read at {}:{}", at.file(), at.line());
                let made = crate::guard("held body export", || {
                    // Under no stop token and no watch: the answer is kept for every later read,
                    // so a stop must not be what the body answers with (#44178).
                    let ask = || crate::watch::scoped(None, || self.body.export());
                    let (record, not_kept) = match solidcraft_smlib::stop::unstoppable(ask) {
                        Ok(out) => (out.record, Vec::new()),
                        // Read once for all who ask, so not under the token of the one asking first.
                        Err(none) if matches!(none.kind(), solidcraft_kernel_api::BackendError::Unsupported(_)) => {
                            unstopped("the record of a held body", || solidcraft_kernel_api::asked::bypassed(|| crate::crossing::record_of(self)))?
                                .ok_or_else(|| crate::KernelError::from(none))?
                        }
                        Err(e) => return Err(e.into()),
                    };
                    Ok((crate::body::solid_record(record)?, not_kept))
                });
                match made {
                    Ok((record, not_kept)) => {
                        for lost in &not_kept {
                            log::info!("a body {backend} holds did not cross whole to solidcore: {lost}");
                        }
                        Made { record: Arc::new(record), failure: None, not_kept }
                    }
                    Err(e) => {
                        let why = format!("the body {backend} holds gives no record ({e})");
                        log::error!("{why}");
                        Made { record: Arc::new(crate::body::empty_record()), failure: Some(why), not_kept: Vec::new() }
                    }
                }
            })
            .record
    }

    /// What the record, once made, does not hold of the body.
    pub(crate) fn not_kept(&self) -> &[solidcraft_kernel_api::NotKept] {
        self.made.get().map_or(&[], |made| &made.not_kept)
    }

    /// Why the body gave no record, once its record was read and it did not.
    pub(crate) fn failure(&self) -> Option<&str> {
        self.made.get().and_then(|made| made.failure.as_deref())
    }

    /// Whether the record was made.
    pub(crate) fn made(&self) -> bool {
        self.made.get().is_some()
    }

    /// How many times the record was read.
    pub(crate) fn reads(&self) -> u64 {
        self.reads.load(Ordering::Relaxed)
    }
}

/// A body brought into a kernel the route asks for an operation on it, a kernel that did not make
/// it ([`solidcraft_kernel_api::HeldKernel::import`], or [`crate::crossing`]): the body as that
/// kernel holds it, and the operand's own index (its record's, as the router numbers it) of each of
/// that kernel's face and edge ids, so an operation's history renumbers over the operand exactly.
#[derive(Debug)]
pub(crate) struct Exchanged {
    pub(crate) cell: HeldCell,
    pub(crate) numbering: crate::topology::Numbering,
    /// What did not cross whole, by the operand's own indices. Nothing for a record: it is all
    /// there is of the body.
    pub(crate) not_kept: Vec<solidcraft_kernel_api::NotKept>,
}

impl Exchanged {
    /// `imported` (what the kernel gave for `record`), checked: one id per face and edge of the
    /// record, none twice, each one the imported body's topology has. An error says what does
    /// not hold; a face is never matched by guessing.
    pub(crate) fn of(imported: solidcraft_kernel_api::Imported, record: &Brep) -> crate::Result<Exchanged> {
        Exchanged::numbered(imported, record.faces.len(), record.edges.len())
    }

    /// [`Exchanged::of`] a body of so many `faces` and `edges`.
    pub(crate) fn numbered(imported: solidcraft_kernel_api::Imported, faces: usize, edges: usize) -> crate::Result<Exchanged> {
        let bad = |why: String| crate::KernelError::Invalid(format!("the kernel {} imported a body {why}", imported.body.backend()));
        let cell = HeldCell::new(imported.body.clone());
        // A stop says nothing of the body, and the cell is this import's alone: the next asks anew.
        if let Err(why) = cell.walked() {
            return Err(crate::KernelError::Stopped(why.clone()));
        }
        let Some(own) = cell.numbering() else { return Err(bad("whose topology it does not give".into())) };
        let index = |ids: &[u64], count: usize, has: &std::collections::HashMap<u64, u32>, what: &str| {
            if ids.len() != count {
                return Err(bad(format!("with {} {what} ids for the original's {count}", ids.len())));
            }
            let mut map = std::collections::HashMap::with_capacity(ids.len());
            for (i, &id) in ids.iter().enumerate() {
                if !has.contains_key(&id) {
                    return Err(bad(format!("giving {what} {i} the id {id}, which its topology does not have")));
                }
                let i = u32::try_from(i).map_err(|_| bad(format!("with more {what}s than 32 bits number")))?;
                if map.insert(id, i).is_some() {
                    return Err(bad(format!("giving two {what}s the id {id}")));
                }
            }
            Ok(map)
        };
        let faces = index(&imported.faces, faces, &own.faces, "face")?;
        let edges = index(&imported.edges, edges, &own.edges, "edge")?;
        let numbering = crate::topology::Numbering { faces, edges, face_ids: imported.faces, edge_ids: imported.edges, ..Default::default() };
        Ok(Exchanged { cell, numbering, not_kept: Vec::new() })
    }
}

/// The bodies records were imported as ([`Exchanged`]), by record and kernel: solidcore's
/// records, and the held cells of bodies another kernel holds. A body (with every clone of it,
/// which shares its record) is imported into a kernel once, whatever number of operations then
/// ask that kernel for it. Kept by the record's identity, never its contents, and only while the
/// record lives: a body whose record was replaced imports its own. Builds that register no
/// kernel never come here.
pub(crate) mod imports {
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

    use super::Exchanged;
    use crate::body::{LazyMove, RecordCell};

    /// What one kernel made of one record: `None` where it imports nothing; an error where it
    /// failed, kept too so it is not asked again.
    pub(crate) type Imported = Result<Option<Arc<Exchanged>>, String>;

    /// A record, held weakly so the store keeps nothing alive.
    enum Record {
        Ready(Weak<solidcore_record::brep::Brep>),
        Moved(Weak<LazyMove>),
        Held(Weak<super::HeldCell>),
    }

    impl Record {
        fn of(record: &RecordCell) -> (usize, Record) {
            match record {
                RecordCell::Ready(r) => (Arc::as_ptr(r) as usize, Record::Ready(Arc::downgrade(r))),
                RecordCell::Moved(m) => (Arc::as_ptr(m) as usize, Record::Moved(Arc::downgrade(m))),
                RecordCell::Held(h) => (Arc::as_ptr(h) as usize, Record::Held(Arc::downgrade(h))),
            }
        }

        /// Whether this is `record` (alive, and the very same one).
        fn is(&self, record: &RecordCell) -> bool {
            match (self, record) {
                (Record::Ready(w), RecordCell::Ready(r)) => w.upgrade().is_some_and(|w| Arc::ptr_eq(&w, r)),
                (Record::Moved(w), RecordCell::Moved(m)) => w.upgrade().is_some_and(|w| Arc::ptr_eq(&w, m)),
                (Record::Held(w), RecordCell::Held(h)) => w.upgrade().is_some_and(|w| Arc::ptr_eq(&w, h)),
                _ => false,
            }
        }

        fn alive(&self) -> bool {
            match self {
                Record::Ready(w) => w.strong_count() > 0,
                Record::Moved(w) => w.strong_count() > 0,
                Record::Held(w) => w.strong_count() > 0,
            }
        }
    }

    /// Per record (by address), each kernel's import of it, made once ([`imported`]).
    type Store = HashMap<usize, Vec<(Record, &'static str, Arc<OnceLock<Imported>>)>>;

    static KEPT: Mutex<Option<Store>> = Mutex::new(None);

    /// What `kernel` made of `record`, made by `import` the first time it is asked (once, even
    /// when two threads ask at once: the second waits for the first's), and whether this call
    /// made it.
    pub(crate) fn imported(kernel: &'static str, record: &RecordCell, import: impl FnOnce() -> Imported) -> (Imported, bool) {
        let (at, weak) = Record::of(record);
        let cell = {
            let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
            let store = kept.get_or_insert_with(HashMap::new);
            // Each time the store doubles, forget the records that are gone.
            if store.len().is_power_of_two() {
                store.retain(|_, v| {
                    v.retain(|(r, _, _)| r.alive());
                    !v.is_empty()
                });
            }
            let here = store.entry(at).or_default();
            here.retain(|(r, _, _)| r.alive());
            match here.iter().find(|(r, k, _)| *k == kernel && r.is(record)) {
                Some((_, _, cell)) => cell.clone(),
                None => {
                    let cell = Arc::new(OnceLock::new());
                    here.push((weak, kernel, cell.clone()));
                    cell
                }
            }
        };
        let mut made = false;
        let got = cell
            .get_or_init(|| {
                made = true;
                import()
            })
            .clone();
        (got, made)
    }

    /// Forgets what `kernel` made of `record`, so that the next operation asks it again: for an
    /// import that was stopped, which says nothing of the body.
    pub(crate) fn forget(kernel: &str, record: &RecordCell) {
        let (at, _) = Record::of(record);
        let mut kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(here) = kept.as_mut().and_then(|store| store.get_mut(&at)) {
            here.retain(|(r, k, _)| *k != kernel || !r.is(record));
        }
    }

    /// What `kernel` made of `record` before, if it was asked.
    pub(crate) fn get(kernel: &str, record: &RecordCell) -> Option<Imported> {
        let (at, _) = Record::of(record);
        let kept = KEPT.lock().unwrap_or_else(PoisonError::into_inner);
        kept.as_ref()?.get(&at)?.iter().find(|(r, k, _)| *k == kernel && r.is(record)).and_then(|(_, _, got)| got.get().cloned())
    }

    /// The body `kernel` imported `record` as, when it did.
    pub(crate) fn of(kernel: &str, record: &RecordCell) -> Option<Arc<Exchanged>> {
        get(kernel, record)?.ok().flatten()
    }
}

/// A held body's triangles as the mesh a viewport draws: positions and edges as points, the
/// seams, tangent joins and kept creases it names (none, where it names none), its faces and
/// edges numbered into the record's order through `numbering` (the kernel's ids, when it gives
/// its topology; as given, else).
/// Checked as a mesh from outside is: every index in range, one face per triangle, one normal
/// per position, the faces of every edge, finite points, every face number below `faces` when
/// the kernel gives its face count, and every id one its topology has, each edge given once;
/// an error naming what does not hold.
pub(crate) fn mesh_of(
    m: solidcraft_kernel_api::HeldMesh,
    faces: Option<usize>,
    numbering: Option<&crate::topology::Numbering>,
) -> crate::Result<solidcraft_geom::Mesh> {
    let bad = |what: &str| Err(crate::KernelError::Invalid(format!("a held body's mesh: {what}")));
    // Checked and copied as the kernel gave it: no geometry is worked out here.
    let solidcraft_kernel_api::HeldMesh { positions, normals, triangles: corners, tri_face, edges, edge_faces, edge_ids, seams, smooth, sharp } = m;
    let n = positions.len();
    if normals.len() != n {
        return bad("not one normal per position");
    }
    if tri_face.len() != corners.len() {
        return bad("not one face per triangle");
    }
    let per_edge = |flags: &[bool]| flags.is_empty() || flags.len() == edges.len();
    if edge_faces.len() != edges.len() || !per_edge(&seams) || !per_edge(&smooth) || !per_edge(&sharp) {
        return bad("not one entry per edge");
    }
    if corners.iter().flatten().any(|&i| i as usize >= n) {
        return bad("a triangle's corner past its positions");
    }
    let finite = |p: &[f64; 3]| p.iter().all(|v| v.is_finite());
    if !positions.iter().chain(&normals).chain(edges.iter().flatten()).all(finite) {
        return bad("a point that is not finite");
    }
    // Each face named as the record numbers it.
    let face = |id: u64| -> Option<u32> {
        match numbering {
            Some(numbering) => numbering.faces.get(&id).copied(),
            None => u32::try_from(id).ok(),
        }
    };
    let Some(tri_face) = tri_face.into_iter().map(face).collect::<Option<Vec<u32>>>() else { return bad("a face it does not have") };
    let Some(edge_faces) = edge_faces.into_iter().map(|fs| fs.into_iter().map(face).collect::<Option<Vec<u32>>>()).collect::<Option<Vec<_>>>() else {
        return bad("a face it does not have");
    };
    if let Some(faces) = faces
        && tri_face.iter().chain(edge_faces.iter().flatten()).any(|&f| f as usize >= faces)
    {
        return bad("a face number past its faces");
    }
    let point = |p: [f64; 3]| solidcore_record::Vec3::new(p[0], p[1], p[2]);
    let count = edges.len();
    let flags = |mut f: Vec<bool>| {
        f.resize(count, false);
        f
    };
    let (seams, smooth, sharp) = (flags(seams), flags(smooth), flags(sharp));
    let edges: Vec<Vec<solidcore_record::Vec3>> = edges.into_iter().map(|e| e.into_iter().map(point).collect()).collect();
    // Edges given by the kernel's ids go where the record lists them.
    let (edges, edge_faces, seams, smooth, sharp) = match numbering {
        Some(numbering) if edge_ids.len() == count => {
            let total = numbering.edge_ids.len();
            let mut at: Vec<Option<usize>> = vec![None; total];
            for (k, id) in edge_ids.iter().enumerate() {
                let Some(slot) = numbering.edges.get(id).and_then(|&i| at.get_mut(i as usize)) else { return bad("an edge it does not have") };
                if slot.replace(k).is_some() {
                    return bad("an edge given twice");
                }
            }
            let pick = |k: Option<usize>| k.filter(|&k| k < count);
            let take = |v: &[bool]| at.iter().map(|&k| pick(k).and_then(|k| v.get(k).copied()).unwrap_or(false)).collect::<Vec<bool>>();
            (
                at.iter().map(|&k| pick(k).and_then(|k| edges.get(k).cloned()).unwrap_or_default()).collect(),
                at.iter().map(|&k| pick(k).and_then(|k| edge_faces.get(k).cloned()).unwrap_or_default()).collect(),
                take(&seams),
                take(&smooth),
                take(&sharp),
            )
        }
        Some(_) => return bad("not one edge id per edge"),
        None => (edges, edge_faces, seams, smooth, sharp),
    };
    Ok(solidcraft_geom::Mesh {
        positions: positions.into_iter().map(point).collect(),
        normals: normals.into_iter().map(point).collect(),
        triangles: corners,
        tri_face,
        edges,
        display_only_edges: false,
        seams,
        smooth_edges: smooth,
        // A held kernel supplies no separate tangent classification.
        tangent_edges: Vec::new(),
        sharp_edges: sharp,
        edge_faces,
    })
}

/// Where the record of held bodies was read, and how often ([`record_reads`]): kernel-api's values,
/// so a build with no kernel names them too.
pub use solidcraft_kernel_api::held::{RecordReadSite, RecordReads};

static SITES: Mutex<BTreeMap<(&'static str, u32), (u64, u64)>> = Mutex::new(BTreeMap::new());

/// Counts a read at `at`, or the conversion it made (`converts`).
fn note(at: &'static Location<'static>, converts: bool) {
    let mut sites = SITES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let site = sites.entry((at.file(), at.line())).or_default();
    if converts {
        site.1 += 1;
    } else {
        site.0 += 1;
    }
}

/// Every read of a held body's record so far in this process, by the line that read it: what
/// the record still stands in for when another kernel holds the body. Empty when every body is
/// solidcore's.
pub fn record_reads() -> RecordReads {
    let sites = SITES.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let sites: Vec<RecordReadSite> =
        sites.iter().map(|(&(file, line), &(reads, conversions))| RecordReadSite { file, line, reads, conversions }).collect();
    RecordReads { conversions: sites.iter().map(|s| s.conversions).sum(), reads: sites.iter().map(|s| s.reads).sum(), sites }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`Loopback`], of a kernel that stops its export when the work it is asked in is stopped.
    #[derive(Debug)]
    struct StoppingExport(Loopback);

    impl HeldBody for StoppingExport {
        fn backend(&self) -> BackendId {
            self.0.backend()
        }
        fn export(&self) -> Result<Exported, BackendError> {
            if crate::watch::stopped() {
                return Err(BackendError::Cancelled("export".into()));
            }
            self.0.export()
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    /// Stopped work may be the first to read a held body's record. The record is kept for every
    /// later read, so the stop is not what it holds: the next work measures the block (#44178).
    #[test]
    fn a_record_first_read_by_stopped_work_is_not_a_stop_kept_for_good() {
        let solid = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let held = Body::held(Arc::new(StoppingExport(Loopback(solid.record().clone()))));
        let stop = crate::Stop::new();
        stop.stop();
        let _ = stop.within(|| crate::measure_mass(&held));
        let after = crate::measure_mass(&held).unwrap();
        assert!((after.volume - 6000.0).abs() < 1e-6, "{}", after.volume);
    }
    use crate::Body;
    use solidcore_record::Vec3;
    use solidcraft_geom::prelude::*;
    use solidcraft_kernel_api::{BackendError, BackendId, Exported};

    /// A kernel that holds a solidcore record as its own form and gives it back when asked: the
    /// least a held body can be, so every read of its record is one the router counted.
    #[derive(Debug)]
    struct Loopback(Brep);

    impl HeldBody for Loopback {
        fn backend(&self) -> BackendId {
            BackendId("loopback")
        }
        fn export(&self) -> Result<Exported, BackendError> {
            Ok(Exported { record: self.0.clone(), history: None })
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    /// A kernel's box held in its own form, answering what a viewport asks (its box, its
    /// triangles, rays and points) from its six planes with no record, and giving solidcore's box
    /// record only when its record is read. Its faces and edges are numbered as that record's, so
    /// a pick names the face the record has.
    #[derive(Debug)]
    struct StubBox {
        lo: [f64; 3],
        hi: [f64; 3],
        record: Brep,
        /// Per record face: the axis it is square to, and whether it is the high one.
        faces: Vec<(usize, bool)>,
        /// Per record edge: its two faces.
        edges: Vec<[u32; 2]>,
    }

    /// A body [`StubBox`] holds, from `lo` to `hi`.
    fn held_stub_box(lo: solidcore_record::Vec3, hi: solidcore_record::Vec3) -> crate::Result<crate::Body> {
        let solid = crate::box_solid(lo, hi)?;
        let invalid = |what: &str| crate::KernelError::Invalid(format!("stub box: {what}"));
        let mut faces = Vec::new();
        for i in 0..solid.record().faces.len() {
            let plane = solid.planar_face(i).ok_or_else(|| invalid("a face is not flat"))?;
            let n = plane.x.cross(plane.y);
            let n = [n.x, n.y, n.z];
            let axis = (0..3).max_by(|&a, &b| n[a].abs().total_cmp(&n[b].abs())).unwrap_or(0);
            faces.push((axis, n[axis] > 0.0));
        }
        let mut edges = Vec::new();
        for e in &solid.record().edges {
            let f = crate::history::faces_of(e);
            let (Some(&a), Some(&b)) = (f.first(), f.get(1)) else { return Err(invalid("an edge has one face")) };
            edges.push([u32::try_from(a).map_err(|_| invalid("face"))?, u32::try_from(b).map_err(|_| invalid("face"))?]);
        }
        let held = StubBox { lo: [lo.x, lo.y, lo.z], hi: [hi.x, hi.y, hi.z], record: solid.record().clone(), faces, edges };
        Ok(crate::Body::held(Arc::new(held)))
    }

    impl StubBox {
        /// Face `f`'s plane: its axis, where it crosses it, and its outward normal.
        fn plane(&self, f: usize) -> Option<(usize, f64, [f64; 3])> {
            let &(axis, high) = self.faces.get(f)?;
            let mut n = [0.0; 3];
            n[axis] = if high { 1.0 } else { -1.0 };
            Some((axis, if high { self.hi[axis] } else { self.lo[axis] }, n))
        }
    }

    impl HeldBody for StubBox {
        fn backend(&self) -> solidcraft_kernel_api::BackendId {
            solidcraft_kernel_api::BackendId("stub")
        }
        fn export(&self) -> Result<solidcraft_kernel_api::Exported, solidcraft_kernel_api::BackendError> {
            Ok(solidcraft_kernel_api::Exported { record: self.record.clone(), history: None })
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn bounds(&self) -> Option<[[f64; 3]; 2]> {
            Some([self.lo, self.hi])
        }
        fn is_sheet(&self) -> Option<bool> {
            Some(false)
        }
        fn counts(&self) -> Option<(usize, usize)> {
            Some((self.faces.len(), self.edges.len()))
        }
        fn tessellate(
            &self,
            _chord: f64,
            _angle: Option<f64>,
        ) -> Option<Result<solidcraft_kernel_api::HeldMesh, solidcraft_kernel_api::BackendError>> {
            let mut m = solidcraft_kernel_api::HeldMesh::default();
            for f in 0..self.faces.len() {
                let Some((axis, at, n)) = self.plane(f) else { continue };
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                let corner = |a: bool, b: bool| {
                    let mut p = [0.0; 3];
                    p[axis] = at;
                    p[u] = if a { self.hi[u] } else { self.lo[u] };
                    p[v] = if b { self.hi[v] } else { self.lo[v] };
                    p
                };
                let base = u32::try_from(m.positions.len()).unwrap_or(u32::MAX);
                m.positions.extend([corner(false, false), corner(true, false), corner(true, true), corner(false, true)]);
                m.normals.extend([n; 4]);
                // u x v is +axis: counter-clockwise seen from +axis, so turned for the low face.
                let (t0, t1) = if n[axis] > 0.0 { ([0, 1, 2], [0, 2, 3]) } else { ([0, 2, 1], [0, 3, 2]) };
                m.triangles.push(t0.map(|i| base + i));
                m.triangles.push(t1.map(|i| base + i));
                let face = u64::try_from(f).unwrap_or(u64::MAX);
                m.tri_face.extend([face, face]);
            }
            for pair in &self.edges {
                let (Some((a, at_a, _)), Some((b, at_b, _))) = (self.plane(pair[0] as usize), self.plane(pair[1] as usize)) else { continue };
                let c = 3 - a - b;
                let mut p = [0.0; 3];
                p[a] = at_a;
                p[b] = at_b;
                let (mut q, mut r) = (p, p);
                q[c] = self.lo[c];
                r[c] = self.hi[c];
                m.edges.push(vec![q, r]);
                m.edge_faces.push(pair.iter().map(|&f| u64::from(f)).collect());
            }
            Some(Ok(m))
        }
        fn ray(
            &self,
            origin: [f64; 3],
            direction: [f64; 3],
        ) -> Option<Result<Vec<solidcraft_kernel_api::FaceHit>, solidcraft_kernel_api::BackendError>> {
            let len = direction.iter().map(|d| d * d).sum::<f64>().sqrt();
            let mut hits = Vec::new();
            for f in 0..self.faces.len() {
                let Some((axis, at, _)) = self.plane(f) else { continue };
                if direction[axis] == 0.0 {
                    continue;
                }
                let t = (at - origin[axis]) / direction[axis];
                let p: [f64; 3] = std::array::from_fn(|i| origin[i] + t * direction[i]);
                let inside = (0..3).filter(|&i| i != axis).all(|i| p[i] >= self.lo[i] - 1e-9 && p[i] <= self.hi[i] + 1e-9);
                if t >= 0.0 && inside {
                    hits.push(solidcraft_kernel_api::FaceHit { face: f, point: p, distance: t * len, enters: None });
                }
            }
            hits.sort_by(|a, b| a.distance.total_cmp(&b.distance));
            Some(Ok(hits))
        }
        fn classify(&self, point: [f64; 3]) -> Option<Result<solidcraft_kernel_api::ClassifiedPoint, solidcraft_kernel_api::BackendError>> {
            const TOL: f64 = 1e-6;
            let within = (0..3).all(|i| point[i] >= self.lo[i] - TOL && point[i] <= self.hi[i] + TOL);
            if !within {
                return Some(Ok(solidcraft_kernel_api::ClassifiedPoint::Outside));
            }
            for f in 0..self.faces.len() {
                if let Some((axis, at, n)) = self.plane(f)
                    && (point[axis] - at).abs() <= TOL
                {
                    let normal = solidcraft_kernel_api::UnitNormal { value: n, bound: 0.0 };
                    return Some(Ok(solidcraft_kernel_api::ClassifiedPoint::On { face: f, normal }));
                }
            }
            Some(Ok(solidcraft_kernel_api::ClassifiedPoint::Inside))
        }
    }

    /// A held body's probe is its kernel's: a kernel that gives no probe session refuses it as
    /// not supported, naming itself, without reading the body back as a record (no solidcore
    /// form is made to answer for it) and without running the caller's session.
    #[test]
    fn a_probe_of_a_held_body_its_kernel_gives_no_session_for_is_refused_naming_it() {
        use solidcraft_kernel_api::Probes;
        let (_, held) = held_box();
        let mut ran = false;
        let e = crate::backend::Solidcore
            .probe(&held, "wall scan", |p| {
                ran = true;
                p.zone_tolerance()
            })
            .unwrap_err()
            .to_string();
        assert!(e.contains("not supported") && e.contains("wall scan") && e.contains("loopback"), "{e}");
        assert!(!ran, "the session ran on another kernel's form");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "the probe read the record: {:?}", record_reads().sites);
        assert!(!held.holds_kernel_form(), "the probe made a solidcore form of the body");
    }

    /// A kernel that gives a probe session answers the caller's session with its own answers,
    /// and its body is still never read back as a record.
    #[test]
    fn a_probe_of_a_held_body_is_answered_by_its_kernels_session() {
        use solidcraft_kernel_api::{BodyProbe, PointMaterial, ProbeHit, Probes, WallQuery, WallScan};
        struct Session;
        struct Solid;
        impl PointMaterial for Solid {
            fn material_at(&mut self, _p: [f64; 3], _tolerance: f64) -> Option<bool> {
                Some(true)
            }
        }
        impl BodyProbe for Session {
            fn zone_tolerance(&mut self) -> f64 {
                0.125
            }
            fn ray_hits(&mut self, _origin: [f64; 3], _direction: [f64; 3]) -> Option<Vec<ProbeHit>> {
                Some(vec![ProbeHit { face: Some(3), point: [1.0, 2.0, 3.0], distance: 4.0 }])
            }
            fn outward_normal(&mut self, _face: usize, _p: [f64; 3]) -> Option<[f64; 3]> {
                None
            }
            fn lies_on_face(&mut self, _face: usize, _p: [f64; 3], _tolerance: f64) -> bool {
                false
            }
            fn classifier(&mut self) -> Box<dyn PointMaterial + '_> {
                Box::new(Solid)
            }
            fn wall_scan(&mut self, _q: &WallQuery) -> Option<WallScan> {
                None
            }
        }
        #[derive(Debug)]
        struct Prober(Brep);
        impl HeldBody for Prober {
            fn backend(&self) -> BackendId {
                BackendId("prober")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Ok(Exported { record: self.0.clone(), history: None })
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn probe(&self, _call: &'static str, f: &mut dyn FnMut(&mut dyn BodyProbe)) -> Option<Result<(), BackendError>> {
                f(&mut Session);
                Some(Ok(()))
            }
        }
        let solid = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let held = Body::held(Arc::new(Prober(solid.record().clone())));
        let (tolerance, hits, inside) = crate::backend::Solidcore
            .probe(&held, "wall scan", |p| (p.zone_tolerance(), p.ray_hits([0.0; 3], [0.0, 0.0, 1.0]), p.classifier().material_at([0.0; 3], 0.0)))
            .unwrap();
        assert_eq!(tolerance, 0.125);
        assert_eq!(hits, Some(vec![ProbeHit { face: Some(3), point: [1.0, 2.0, 3.0], distance: 4.0 }]));
        assert_eq!(inside, Some(true));
        assert_eq!(held.held_record_reads(), Some((false, 0)), "the probe read the record: {:?}", record_reads().sites);
    }

    fn held_box() -> (Body, Body) {
        let solid = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let held = Body::held(Arc::new(Loopback(solid.record().clone())));
        (solid, held)
    }

    #[test]
    fn a_held_body_has_no_record_until_one_is_read() {
        let (_, held) = held_box();
        assert_eq!(held.held_record_reads(), Some((false, 0)));
        assert!(held.held_body().is_some_and(|b| b.backend() == BackendId("loopback")));
        let clone = held.clone();
        assert!(clone.same(&held), "a clone is the same body");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "cloning and comparing read nothing");
    }

    /// A held body's solid id names its record cell: making its record when it is first read,
    /// making its SMLib form and letting it go keep the id, as for a lazily moved copy (#27041).
    #[test]
    fn a_held_body_keeps_its_solid_id_when_its_record_is_made_and_through_its_kernel_forms() {
        let (_, held) = held_box();
        let id = held.solid_id();
        assert!(!held.record().faces.is_empty());
        assert_eq!(held.held_record_reads(), Some((true, 1)));
        assert_eq!(held.solid_id(), id, "making the record when it is read keeps the id");
        held.smlib().unwrap();
        assert!(held.holds_kernel_form());
        held.release_kernel_form();
        assert!(!held.holds_kernel_form());
        assert_eq!(held.solid_id(), id, "letting the forms go keeps the id");
        assert_eq!(held.clone().solid_id(), id, "a clone shares the id");
    }

    #[test]
    fn a_held_body_reads_as_the_record_it_exports_made_once() {
        let (solid, held) = held_box();
        let before = record_reads();
        assert_eq!(held.record(), solid.record());
        let line = line!() - 1;
        assert_eq!(held.record().faces.len(), 6);
        assert_eq!(held.held_record_reads(), Some((true, 2)), "made at the first read and kept");
        let after = record_reads();
        assert!(after.conversions > before.conversions);
        let here = after.sites.iter().find(|s| s.file == file!() && s.line == line);
        assert!(here.is_some_and(|s| s.conversions == 1 && s.reads == 1), "the read is counted where it was asked: {:?}", after.sites);
    }

    #[test]
    fn a_held_body_measures_as_its_record() {
        let (solid, held) = held_box();
        let (a, b) = (crate::measure_mass(&solid).unwrap(), crate::measure_mass(&held).unwrap());
        assert_eq!(a.volume.to_bits(), b.volume.to_bits());
        assert!(held.held_record_reads().is_some_and(|(made, _)| made));
        let expected = solid.faces(0.01).unwrap();
        let received = held.faces(0.01).unwrap();
        assert_eq!((received.len(), held.edge_count(), held.vertex_count()), (6, 12, 8));
        for (index, (got, want)) in received.iter().zip(&expected).enumerate() {
            assert_eq!(got.index, index);
            assert!((got.area - want.area).abs() < 1e-8, "{got:?} vs {want:?}");
            assert!(got.centroid.dist(want.centroid) < 1e-8, "{got:?} vs {want:?}");
            assert_eq!(got.plane_normal, want.plane_normal, "face {index}");
        }
    }

    #[test]
    fn a_solidcore_body_is_not_held_and_counts_nothing() {
        let (solid, _) = held_box();
        assert!(solid.held_body().is_none());
        assert_eq!(solid.held_record_reads(), None);
    }

    #[test]
    fn a_held_body_that_does_not_export_reads_as_empty() {
        #[derive(Debug)]
        struct Refuses;
        impl HeldBody for Refuses {
            fn backend(&self) -> BackendId {
                BackendId("refuses")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Err(BackendError::Exchange("no record".into()))
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn meets(&self, _other: &dyn HeldBody, _tol: f64) -> Option<Result<bool, BackendError>> {
                Some(Ok(true))
            }
        }
        let held = Body::held(Arc::new(Refuses));
        let faces = held.faces(0.01);
        assert!(faces.as_ref().is_err_and(|e| e.to_string().contains("gives no record")), "{faces:?}");
        // Deriving the contact reach needs a size. An unavailable record must
        // be reported on the first attempt as well as on later calls.
        for _ in 0..2 {
            let contact = held.meets(&held);
            assert!(contact.as_ref().is_err_and(|e| e.to_string().contains("gives no record")), "{contact:?}");
        }
        assert!(held.record().faces.is_empty());
        assert!(crate::measure_mass(&held).is_err());
        let refused = crate::boolean(&held, &held_box().0, crate::BoolOp::Union);
        assert!(refused.as_ref().is_err_and(|e| e.to_string().contains("gives no record")), "{refused:?}");
    }

    /// A body whose kernel gives neither its triangles nor a record.
    #[derive(Debug)]
    struct Neither;
    impl HeldBody for Neither {
        fn backend(&self) -> BackendId {
            BackendId("neither")
        }
        fn export(&self) -> Result<Exported, BackendError> {
            Err(BackendError::Exchange("no record".into()))
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    /// A kernel need not give its triangles ([`HeldBody::tessellate`]): the body's record is meshed
    /// then, and a body that has neither is refused with why it has no record.
    #[test]
    fn a_held_body_whose_kernel_gives_no_triangles_is_meshed_from_its_record() {
        let t = crate::MeshTolerance::chord(0.1);
        let (_, held) = held_box();
        let mesh = held.mesh(&t).unwrap();
        // The block of 10 by 20 by 30: two triangles on each of its six sides, and its twelve edges.
        assert_eq!((mesh.triangles.len(), mesh.edges.len()), (12, 12));
        assert!((mesh.measure().volume - 6000.0).abs() < 1e-9, "{}", mesh.measure().volume);
        assert_eq!(held.unmeshed_faces(), 0);
        let refused = Body::held(Arc::new(Neither)).mesh(&t);
        assert!(refused.as_ref().is_err_and(|e| e.to_string().contains("gives no record")), "{refused:?}");
    }

    /// A file takes the triangles of the kernel that holds the body, and no record is made for them: here
    /// there is none to make. A face with no triangles is an error, not a hole in the file.
    #[test]
    fn a_file_takes_the_triangles_of_the_kernel_that_holds_the_body() {
        /// The corner of a block cut off at 1, 2 and 3 mm: four faces, the last `left_out` of them not meshed.
        #[derive(Debug)]
        struct Corner {
            left_out: usize,
            counted: bool,
        }
        impl HeldBody for Corner {
            fn backend(&self) -> BackendId {
                BackendId("corner")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Err(BackendError::Exchange("no record".into()))
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn counts(&self) -> Option<(usize, usize)> {
                self.counted.then_some((4, 6))
            }
            fn tessellate(&self, _: f64, _: Option<f64>) -> Option<Result<solidcraft_kernel_api::HeldMesh, BackendError>> {
                let corners = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
                let meshed = 4 - self.left_out;
                Some(Ok(solidcraft_kernel_api::HeldMesh {
                    positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0], [0.0, 0.0, 3.0]],
                    normals: vec![[0.0, 0.0, 1.0]; 4],
                    triangles: corners[..meshed].to_vec(),
                    tri_face: (0..4).take(meshed).collect(),
                    ..Default::default()
                }))
            }
        }
        let of = |left_out, counted| Body::held(Arc::new(Corner { left_out, counted })).export_mesh(&crate::MeshSpec::chord(0.1));
        let (mesh, _) = of(0, true).unwrap();
        assert_eq!(mesh.tri_face, [0, 1, 2, 3]);
        // A sixth of 1 by 2 by 3.
        assert!((mesh.measure().volume - 1.0).abs() < 1e-12, "{}", mesh.measure().volume);
        // The origins that older versions saved aren't looked for on them: those lie on the record's.
        let refused = Body::held(Arc::new(Corner { left_out: 0, counted: true })).saved_joint_face_centres(0.1).unwrap_err().to_string();
        assert!(refused.contains("gives no record"), "{refused}");
        // Nor does a kernel that says nothing of its faces get a file with nothing in it.
        for (left_out, counted) in [(1, true), (4, true), (4, false)] {
            let refused = of(left_out, counted).map(|_| ()).unwrap_err().to_string();
            assert!(refused.contains("gives no triangles"), "{left_out} left out: {refused}");
        }
    }

    /// A body whose record can't be made is refused with why by what reads the whole record. It is not
    /// taken for a body with no faces, which an export would write and a drawing would show as nothing.
    #[test]
    fn a_held_body_with_no_record_is_not_taken_for_an_empty_one() {
        let held = Body::held(Arc::new(Neither));
        let t = crate::MeshTolerance::chord(0.1);
        for (what, refused) in [
            ("mesh for a file", held.export_mesh(&crate::MeshSpec::chord(0.1)).err().map(|e| e.to_string())),
            ("mesh with guides", held.mesh_with_guides(&t, &[]).err().map(|e| e.to_string())),
            ("exact body", crate::exact::exact_body(&held).err().map(|e| e.to_string())),
            ("hidden lines", crate::hlr::prepare_body_unless_freeform(&held, &Default::default(), &|| false).err().map(|e| e.to_string())),
        ] {
            assert!(refused.as_ref().is_some_and(|e| e.contains("gives no record")), "{what}: {refused:?}");
        }
    }

    /// What a held body's validity reads comes from its kernel, with no record made: the shells
    /// that are not closed from the regions its topology gives (the record's shape, its ids the
    /// record's indices or, as a kernel's own, moved up by 1000), the volume from its kernel's
    /// measure.
    #[test]
    fn a_held_bodys_open_shells_and_volume_read_its_kernel_with_no_record() {
        use solidcraft_kernel_api::{HeldLoop, HeldShell};
        #[derive(Debug)]
        struct Shaped {
            record: Brep,
            mass: solidcraft_kernel_api::HeldMass,
            bounds: [[f64; 3]; 2],
            /// Added to every face, edge and vertex id the topology gives.
            shift: u64,
        }
        impl HeldBody for Shaped {
            fn backend(&self) -> BackendId {
                BackendId("shaped")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Ok(Exported { record: self.record.clone(), history: None })
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn bounds(&self) -> Option<[[f64; 3]; 2]> {
                Some(self.bounds)
            }
            fn topology(&self) -> Option<Result<solidcraft_kernel_api::HeldTopology, BackendError>> {
                let mut t = solidcraft_kernel_api::topology::of_record(&self.record);
                let up = |i: &mut u64| *i += self.shift;
                for shell in t.regions.iter_mut().flat_map(|r| &mut r.shells) {
                    match shell {
                        HeldShell::Faces { faces, wires } => {
                            faces.iter_mut().for_each(|(f, _)| up(f));
                            wires.iter_mut().for_each(up);
                        }
                        HeldShell::Wire { edges } => edges.iter_mut().for_each(up),
                        HeldShell::Vertex { vertex } => up(vertex),
                    }
                }
                for f in &mut t.faces {
                    up(&mut f.id);
                    for l in &mut f.loops {
                        match l {
                            HeldLoop::Edges(edges) => edges.iter_mut().for_each(|(e, _)| up(e)),
                            HeldLoop::Vertex(v) => up(v),
                        }
                    }
                }
                for e in &mut t.edges {
                    up(&mut e.id);
                    e.vertices.iter_mut().for_each(up);
                }
                Some(Ok(t))
            }
            fn mass(&self) -> Option<Result<solidcraft_kernel_api::HeldMass, BackendError>> {
                Some(Ok(self.mass))
            }
        }
        let shaped = |solid: &Body, shift: u64| {
            let m = crate::measure_mass(solid).unwrap();
            let b = solid.exact_bounds().unwrap();
            let mass = solidcraft_kernel_api::HeldMass { volume: m.volume, area: m.area, centroid: [m.centroid.x, m.centroid.y, m.centroid.z] };
            Body::held(Arc::new(Shaped {
                record: solid.record().clone(),
                mass,
                bounds: [[b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]],
                shift,
            }))
        };
        let solid = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let (pieces, rest) = crate::surfaces::unstitch(&solid, &[Vec3::new(5.0, 10.0, 30.0)]).unwrap();
        let rest = rest.expect("the faces left");
        for (what, body, shift) in [0, 1000].into_iter().flat_map(|k| [("box", &solid, k), ("one face", &pieces[0], k), ("five faces", &rest, k)]) {
            let what = format!("{what}, ids moved up by {shift}");
            let what = what.as_str();
            let held = shaped(body, shift);
            let want = body.topology().open_face_shells();
            assert_eq!(held.topology().open_face_shells(), want, "{what}");
            assert_eq!(want.is_empty(), what.starts_with("box"), "{what}: only the box closes");
            assert_eq!(held.validated_volume().unwrap().to_bits(), crate::measure_mass(body).unwrap().volume.to_bits(), "{what}");
            assert_eq!(held.held_record_reads(), Some((false, 0)), "{what}: {:?}", record_reads().sites);
        }
    }

    /// The edges a blend picks on a held body are grouped where they meet from its kernel's
    /// topology, triangles and edge curves (no solidcore form behind it, unlike the loopback),
    /// whose ids are its own: every face, edge and vertex id the record's index moved up by
    /// 1000, in its topology, its triangles and its edge curves. Solidcore's groups on the same
    /// shape, with no record made; an id the router leaves unmapped reaches no curve.
    #[test]
    fn a_held_bodys_blend_edge_groups_read_its_kernel_with_no_record() {
        use solidcraft_kernel_api::{HeldLoop, HeldShell};
        /// The kernel's ids: the record's indices moved up by this much.
        const K: u64 = 1000;
        #[derive(Debug)]
        struct Grouped(Body);
        impl HeldBody for Grouped {
            fn backend(&self) -> BackendId {
                BackendId("grouped")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Ok(Exported { record: self.0.record().clone(), history: None })
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn bounds(&self) -> Option<[[f64; 3]; 2]> {
                let b = self.0.exact_bounds().ok()?;
                Some([[b.min.x, b.min.y, b.min.z], [b.max.x, b.max.y, b.max.z]])
            }
            fn counts(&self) -> Option<(usize, usize)> {
                Some((self.0.face_count(), self.0.edge_count()))
            }
            fn topology(&self) -> Option<Result<solidcraft_kernel_api::HeldTopology, BackendError>> {
                let mut t = solidcraft_kernel_api::topology::of_record(self.0.record());
                let up = |i: &mut u64| *i += K;
                for shell in t.regions.iter_mut().flat_map(|r| &mut r.shells) {
                    match shell {
                        HeldShell::Faces { faces, wires } => {
                            faces.iter_mut().for_each(|(f, _)| up(f));
                            wires.iter_mut().for_each(up);
                        }
                        HeldShell::Wire { edges } => edges.iter_mut().for_each(up),
                        HeldShell::Vertex { vertex } => up(vertex),
                    }
                }
                for f in &mut t.faces {
                    up(&mut f.id);
                    for l in &mut f.loops {
                        match l {
                            HeldLoop::Edges(edges) => edges.iter_mut().for_each(|(e, _)| up(e)),
                            HeldLoop::Vertex(v) => up(v),
                        }
                    }
                }
                for e in &mut t.edges {
                    up(&mut e.id);
                    e.vertices.iter_mut().for_each(up);
                }
                Some(Ok(t))
            }
            fn tessellate(&self, chord: f64, angle: Option<f64>) -> Option<Result<solidcraft_kernel_api::HeldMesh, BackendError>> {
                // Solidcore's triangles of the same shape, in the kernel's ids.
                let m = match self.0.mesh(&crate::MeshTolerance { chord, angle }) {
                    Ok(m) => m,
                    Err(e) => return Some(Err(BackendError::from(e))),
                };
                let p = |v: Vec3| [v.x, v.y, v.z];
                Some(Ok(solidcraft_kernel_api::HeldMesh {
                    positions: m.positions.iter().copied().map(p).collect(),
                    normals: m.normals.iter().copied().map(p).collect(),
                    triangles: m.triangles.clone(),
                    tri_face: m.tri_face.iter().map(|&f| u64::from(f) + K).collect(),
                    edges: m.edges.iter().map(|e| e.iter().copied().map(p).collect()).collect(),
                    edge_faces: m.edge_faces.iter().map(|fs| fs.iter().map(|&f| u64::from(f) + K).collect()).collect(),
                    edge_ids: (K..).take(m.edges.len()).collect(),
                    seams: m.seams.clone(),
                    smooth: m.smooth_edges.clone(),
                    sharp: m.sharp_edges.clone(),
                }))
            }
            fn edge_curve(&self, edge: u64) -> Option<Result<Box<dyn solidcraft_kernel_api::HeldCurve>, BackendError>> {
                // An id below K is a record index the router did not map: refused, so the test
                // fails rather than falling back to the mesh's polyline.
                let curve = edge.checked_sub(K).and_then(|e| usize::try_from(e).ok()).and_then(|e| self.0.edge_curve(e));
                Some(
                    curve
                        .map(|c| Box::new(Curve(c)) as Box<dyn solidcraft_kernel_api::HeldCurve>)
                        .ok_or_else(|| BackendError::Invalid(format!("no edge {edge}"))),
                )
            }
        }
        /// Solidcore's curve of the same edge, in its own parameter.
        #[derive(Debug)]
        struct Curve(crate::EdgeCurve);
        impl solidcraft_kernel_api::HeldCurve for Curve {
            fn interval(&self) -> [f64; 2] {
                self.0.interval()
            }
            fn point(&self, t: f64) -> Option<[f64; 3]> {
                self.0.point(t).map(|p| [p.x, p.y, p.z])
            }
            fn tangent(&self, t: f64) -> Option<[f64; 3]> {
                self.0.tangent(t).map(|p| [p.x, p.y, p.z])
            }
            fn kind(&self) -> solidcraft_kernel_api::HeldCurveKind {
                self.0.kind().to_held()
            }
            fn exact(&self) -> Option<solidcraft_kernel_api::EdgeExact> {
                self.0.exact()
            }
        }
        let solid = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        // Two edges of the top face (one group through it), and one far edge of the bottom
        // face that meets neither.
        let picks = [Vec3::new(5.0, 0.0, 30.0), Vec3::new(10.0, 10.0, 30.0), Vec3::new(0.0, 10.0, 0.0)];
        let want = crate::blend_edge_groups(&solid, &picks).unwrap();
        assert_eq!(want, [vec![0, 1], vec![2]], "two groups on solidcore's box");
        let held = Body::held(Arc::new(Grouped(solid.clone())));
        assert_eq!(crate::blend_edge_groups(&held, &picks).unwrap(), want);
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", record_reads().sites);
    }

    /// How a held body's lumps meet comes from its kernel (no solidcore form behind it), with no
    /// record made; a kernel naming a lump the body does not have is not taken, and the record
    /// answers.
    #[test]
    fn a_held_bodys_region_contacts_are_its_kernels_and_a_bad_pair_reads_the_record() {
        use solidcore_record::brep::part::RegionContact;
        #[derive(Debug)]
        struct Lumped {
            record: Brep,
            contacts: Vec<RegionContact>,
        }
        impl HeldBody for Lumped {
            fn backend(&self) -> BackendId {
                BackendId("lumped")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Ok(Exported { record: self.record.clone(), history: None })
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn topology(&self) -> Option<Result<solidcraft_kernel_api::HeldTopology, BackendError>> {
                Some(Ok(solidcraft_kernel_api::topology::of_record(&self.record)))
            }
            fn region_contacts(&self) -> Option<Result<Vec<RegionContact>, BackendError>> {
                Some(Ok(self.contacts.clone()))
            }
        }
        // Two cubes touching along an edge: two lumps that meet there.
        let a = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let b = crate::box_solid(Vec3::new(10.0, 10.0, 0.0), Vec3::new(20.0, 20.0, 10.0)).unwrap();
        let body = crate::boolean(&a, &b, crate::BoolOp::Union).unwrap().unwrap();
        assert_eq!(body.material_region_count(), 2);
        let want = body.region_contacts().unwrap();
        assert!(!want.is_empty(), "the cubes meet");
        let held = Body::held(Arc::new(Lumped { record: body.record().clone(), contacts: want.clone() }));
        assert_eq!(held.region_contacts().unwrap(), want);
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", record_reads().sites);
        let past = vec![RegionContact { regions: [0, 2], contact: want[0].contact }];
        let bad = Body::held(Arc::new(Lumped { record: body.record().clone(), contacts: past }));
        assert_eq!(bad.region_contacts().unwrap(), want, "a pair past the lumps: the record answers");
        assert!(bad.held_record_reads().is_some_and(|(made, _)| made));
    }

    /// A held body's face normals and the sides of a plane that enter its material come from its
    /// kernel (no solidcore form behind it, unlike the loopback), whose ids are not the record's
    /// indices: solidcore's answers on the same shape, face for face, with no record made.
    #[test]
    fn a_held_bodys_face_normals_and_material_sides_are_its_kernels_with_no_record() {
        /// The kernel's ids: the record's indices moved up by this much.
        const K: u64 = 1000;
        #[derive(Debug)]
        struct Sided(Body);
        impl HeldBody for Sided {
            fn backend(&self) -> BackendId {
                BackendId("sided")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Ok(Exported { record: self.0.record().clone(), history: None })
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn topology(&self) -> Option<Result<solidcraft_kernel_api::HeldTopology, BackendError>> {
                // Its ids are not the record's indices: every face, edge and vertex moved up by K.
                use solidcraft_kernel_api::{HeldLoop, HeldShell};
                let mut t = solidcraft_kernel_api::topology::of_record(self.0.record());
                let up = |i: &mut u64| *i += K;
                for region in &mut t.regions {
                    for shell in &mut region.shells {
                        match shell {
                            HeldShell::Faces { faces, wires } => {
                                faces.iter_mut().for_each(|(f, _)| up(f));
                                wires.iter_mut().for_each(up);
                            }
                            HeldShell::Wire { edges } => edges.iter_mut().for_each(up),
                            HeldShell::Vertex { vertex } => up(vertex),
                        }
                    }
                }
                for f in &mut t.faces {
                    up(&mut f.id);
                    for l in &mut f.loops {
                        match l {
                            HeldLoop::Edges(edges) => edges.iter_mut().for_each(|(e, _)| up(e)),
                            HeldLoop::Vertex(v) => up(v),
                        }
                    }
                }
                for e in &mut t.edges {
                    up(&mut e.id);
                    e.vertices.iter_mut().for_each(up);
                }
                Some(Ok(t))
            }
            fn face_normal_at(&self, face: u64, point: [f64; 3]) -> Option<Result<Option<[f64; 3]>, BackendError>> {
                let Some(face) = face.checked_sub(K).and_then(|f| usize::try_from(f).ok()) else {
                    return Some(Err(BackendError::Invalid(format!("no face {face}"))));
                };
                Some(self.0.face_normal_at(face, Vec3::from(point)).map(|n| n.map(|n| [n.x, n.y, n.z])).map_err(BackendError::from))
            }
            fn material_sides_at(&self, point: [f64; 3], normal: [f64; 3]) -> Option<Result<crate::MaterialSides, BackendError>> {
                Some(self.0.material_sides_at(Vec3::from(point), Vec3::from(normal)).map_err(BackendError::from))
            }
        }
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let block = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let drilled = crate::boolean(&block, &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = Body::held(Arc::new(Sided(drilled.clone())));
        let points = [Vec3::new(0.0, 15.0, 15.0), Vec3::new(8.0, 5.0, 15.0), Vec3::new(5.0, 15.0, 30.0), Vec3::new(50.0, 50.0, 50.0)];
        let mut normals = 0;
        for f in 0..drilled.face_count() + 1 {
            for p in points {
                let want = drilled.face_normal_at(f, p).map_err(|e| e.to_string());
                normals += usize::from(want.as_ref().is_ok_and(Option::is_some));
                assert_eq!(held.face_normal_at(f, p).map_err(|e| e.to_string()), want, "face {f} at {p:?}");
            }
        }
        assert!(normals >= 3, "normals found on the faces ({normals})");
        let mut sides = Vec::new();
        for p in points {
            for n in [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 1.0)] {
                let want = drilled.material_sides_at(p, n).unwrap();
                sides.push((want.negative, want.positive));
                assert_eq!(held.material_sides_at(p, n).unwrap(), want, "{p:?} along {n:?}");
            }
        }
        assert!(sides.iter().any(|s| s.0 != s.1), "a face has material on one side: {sides:?}");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", record_reads().sites);
    }

    /// A held body's kernel that answers a batch of points with one class too few is not
    /// trusted: callers pair classes with points by position, so the record answers instead.
    #[test]
    fn a_short_batch_of_point_classes_falls_back_to_the_record() {
        #[derive(Debug)]
        struct Short(Brep);
        impl HeldBody for Short {
            fn backend(&self) -> BackendId {
                BackendId("short")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Ok(Exported { record: self.0.clone(), history: None })
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn point_classes(&self, points: &[[f64; 3]]) -> Option<Result<Vec<crate::PointClass>, BackendError>> {
                Some(Ok(vec![crate::PointClass::Inside; points.len().saturating_sub(1)]))
            }
        }
        let solid = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let held = Body::held(Arc::new(Short(solid.record().clone())));
        let points = [Vec3::new(5.0, 5.0, 5.0), Vec3::new(50.0, 5.0, 5.0), Vec3::new(5.0, 5.0, 30.0)];
        let classes = held.classify_points(&points).unwrap();
        assert_eq!(classes.len(), points.len(), "one class per point, never the short answer");
        assert_eq!(classes, solid.classify_points(&points).unwrap());
    }

    /// A body another kernel holds (no solidcore form behind it) is picked from its kernel's own
    /// answers: the face nearest a point from its face distances and rays from its rays, each
    /// solidcore's on the same shape, with no record made. A kernel that refuses the distances
    /// has the record answer, the same face.
    #[test]
    fn a_held_bodys_face_at_and_rays_are_its_kernels_and_a_refusal_reads_the_record() {
        #[derive(Debug)]
        struct Picked {
            solid: Body,
            refuses: bool,
        }
        impl HeldBody for Picked {
            fn backend(&self) -> BackendId {
                BackendId("picked")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Ok(Exported { record: self.solid.record().clone(), history: None })
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn topology(&self) -> Option<Result<solidcraft_kernel_api::HeldTopology, BackendError>> {
                Some(Ok(solidcraft_kernel_api::topology::of_record(self.solid.record())))
            }
            fn face_distances(&self, point: [f64; 3], reach: f64) -> Option<Result<Vec<(u64, f64)>, BackendError>> {
                if self.refuses {
                    return Some(Err(BackendError::Failed("no distances here".into())));
                }
                let near = self.solid.face_distances_near(Vec3::from(point), reach);
                Some(near.map(|all| all.into_iter().map(|(f, d)| (f as u64, d)).collect()).map_err(BackendError::from))
            }
            fn fire_rays(&self, rays: &[([f64; 3], [f64; 3])]) -> Option<Vec<Result<Option<solidcraft_kernel_api::HeldRayPick>, BackendError>>> {
                let rays: Vec<(Vec3, Vec3)> = rays.iter().map(|&(o, d)| (Vec3::from(o), Vec3::from(d))).collect();
                let id = |i: usize| i as u64;
                Some(
                    self.solid
                        .fire_rays(&rays)
                        .into_iter()
                        .map(|hit| {
                            hit.map(|hit| {
                                hit.map(|h| solidcraft_kernel_api::HeldRayPick {
                                    face: id(h.face),
                                    edge: h.edge.map(id),
                                    vertex: h.vertex.map(id),
                                    point: [h.point.x, h.point.y, h.point.z],
                                    normal: [h.normal.x, h.normal.y, h.normal.z],
                                    depth: h.depth,
                                })
                            })
                            .map_err(BackendError::from)
                        })
                        .collect(),
                )
            }
        }
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let block = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let drilled = crate::boolean(&block, &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let held = Body::held(Arc::new(Picked { solid: drilled.clone(), refuses: false }));
        let refusing = Body::held(Arc::new(Picked { solid: drilled.clone(), refuses: true }));
        let points = [
            Vec3::new(0.0, 15.0, 15.0),
            Vec3::new(8.0, 5.0, 15.0),
            Vec3::new(10.0, 20.0, 30.0),
            Vec3::new(5.0, 15.0, 30.01),
            Vec3::new(50.0, 50.0, 50.0),
        ];
        let mut found = 0;
        for p in points {
            for tol in [1e-3, 0.05] {
                let want = drilled.face_and_dist_at(p, tol).map(|(d, f)| (d.to_bits(), f));
                found += usize::from(want.is_some());
                assert_eq!(held.face_and_dist_at(p, tol).map(|(d, f)| (d.to_bits(), f)), want, "{p:?} within {tol}");
            }
        }
        assert!(found > 0, "some faces found");
        let down = Vec3::new(0.0, 0.0, -1.0);
        let rays = [
            (Vec3::new(1.0, 15.0, 40.0), down),
            (Vec3::new(5.0, 5.0, 40.0), down),
            (Vec3::new(10.0, 20.0, 40.0), down),
            (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.0, 0.0, 0.0)),
        ];
        for (i, (got, want)) in held.fire_rays(&rays).iter().zip(&drilled.fire_rays(&rays)).enumerate() {
            match (got, want) {
                (Ok(got), Ok(want)) => assert_eq!(got, want, "ray {i}"),
                (Err(got), Err(want)) => assert_eq!(got.to_string(), want.to_string(), "ray {i}"),
                _ => panic!("ray {i}: held {got:?}, solidcore {want:?}"),
            }
        }
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", record_reads().sites);
        for p in points {
            let want = drilled.face_and_dist_at(p, 0.05).map(|(d, f)| (d.to_bits(), f));
            assert_eq!(refusing.face_and_dist_at(p, 0.05).map(|(d, f)| (d.to_bits(), f)), want, "{p:?}: the record answers");
            assert_eq!(refusing.nearest_face(p), drilled.nearest_face(p), "{p:?}: the record's nearest face");
        }
        assert_eq!(refusing.nearest_distances(&points), drilled.nearest_distances(&points), "the record's distances");
        assert!(refusing.held_record_reads().is_some_and(|(made, _)| made), "the refusal had the record answer");
    }

    /// Many points measured together on a body another kernel holds are its kernel's answers,
    /// asked once a point as [`Body::face_distances_near`] asks it (#28832 review): the same faces
    /// and distances as each point's own call, and the same face a point lies on or lies within
    /// reach of, with no record made. A point the kernel gives no answer for is measured on the
    /// record with the others, in its place.
    #[test]
    fn a_held_bodys_faces_at_many_points_are_its_kernels_point_by_point() {
        use cad_geom::det::DetMath;
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        #[derive(Debug)]
        struct Counted {
            solid: Body,
            asked: AtomicUsize,
            /// The kernel answers no point further along x than this one: the record does.
            answers_to: f64,
        }
        impl HeldBody for Counted {
            fn backend(&self) -> BackendId {
                BackendId("counted")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Ok(Exported { record: self.solid.record().clone(), history: None })
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn tolerance(&self) -> Option<f64> {
                Some(self.solid.tolerance())
            }
            fn topology(&self) -> Option<Result<solidcraft_kernel_api::HeldTopology, BackendError>> {
                Some(Ok(solidcraft_kernel_api::topology::of_record(self.solid.record())))
            }
            fn face_distances(&self, point: [f64; 3], reach: f64) -> Option<Result<Vec<(u64, f64)>, BackendError>> {
                self.asked.fetch_add(1, Relaxed);
                if point[0] > self.answers_to {
                    return None;
                }
                let near = self.solid.face_distances_near(Vec3::from(point), reach);
                Some(near.map(|all| all.into_iter().map(|(f, d)| (f as u64, d)).collect()).map_err(BackendError::from))
            }
        }
        let rod = crate::cylinder(Vec3::new(5.0, 5.0, -1.0), Vec3::new(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let block = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let drilled = crate::boolean(&block, &rod, crate::BoolOp::Cut).unwrap().unwrap();
        // On, near and off the hole's wall and its rims, then the block's corners, a side, just
        // over its top and away from it.
        let mut pts: Vec<Vec3> = (0..80)
            .map(|k: i32| {
                let (t, d) = (f64::from(k) / 80.0 * std::f64::consts::TAU, [0.0, 1e-9, 1e-4, 0.03, 0.5][k as usize % 5]);
                Vec3::new(5.0 + (3.0 + d) * t.det_cos(), 5.0 + (3.0 + d) * t.det_sin(), 30.0 * f64::from(k % 7) / 6.0)
            })
            .collect();
        pts.extend([Vec3::ZERO, Vec3::new(10.0, 20.0, 30.0), Vec3::new(0.0, 15.0, 15.0), Vec3::new(5.0, 15.0, 30.01), Vec3::new(50.0, 50.0, 50.0)]);
        let tol = 0.05;
        // Every point answered by the kernel, then those past x = 5 by the record.
        for answers_to in [f64::INFINITY, 5.0] {
            let kernel = Arc::new(Counted { solid: drilled.clone(), asked: AtomicUsize::new(0), answers_to });
            let held = Body::held(kernel.clone());
            let one: Vec<Vec<(usize, f64)>> = pts.iter().map(|p| held.face_distances_near(*p, tol).unwrap()).collect();
            assert_eq!(kernel.asked.load(Relaxed), pts.len(), "answers_to {answers_to}");
            let all = held.face_distances_near_each(&pts, tol, |near| near).unwrap();
            assert_eq!(kernel.asked.load(Relaxed), 2 * pts.len(), "answers_to {answers_to}: the kernel asked once a point");
            assert_eq!(all, one, "answers_to {answers_to}");
            let at: Vec<Option<usize>> = pts.iter().map(|p| held.face_at_point(*p).unwrap()).collect();
            let near: Vec<Option<(f64, usize)>> = pts.iter().map(|p| held.face_and_dist_at(*p, tol)).collect();
            assert_eq!(held.faces_at_points(&pts).unwrap(), at, "answers_to {answers_to}");
            assert_eq!(held.faces_and_dists_at(&pts, tol).unwrap(), near, "answers_to {answers_to}");
            // Solidcore's own answers on the same shape.
            assert_eq!(near, drilled.faces_and_dists_at(&pts, tol).unwrap(), "answers_to {answers_to}");
            let (on, within) = (at.iter().flatten().count(), near.iter().flatten().count());
            assert!(on > 20 && within > on && within < pts.len(), "answers_to {answers_to}: {on} on a face, {within} within reach");
            let made = held.held_record_reads().is_some_and(|(made, _)| made);
            assert_eq!(made, answers_to.is_finite(), "answers_to {answers_to}: {:?}", record_reads().sites);
        }
    }

    /// A body another kernel holds is shown and picked from that kernel's own answers: its
    /// triangles, its box and size, a ray's faces and a point's side. Its record is
    /// never made, so nothing of solidcore runs on it.
    #[test]
    fn a_held_body_is_drawn_and_picked_with_no_record() {
        let held = held_stub_box(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let tol = crate::display_tolerance(held.size());
        let mesh = held.mesh(&tol).unwrap();
        assert_eq!((mesh.triangles.len(), mesh.edges.len(), mesh.tri_face.len()), (12, 12, 12));
        assert!(held.mesh_plan(&tol).is_err(), "no solidcore plan: drawn from its triangles");
        assert!((held.size() - (10f64 * 10.0 + 400.0 + 900.0).sqrt()).abs() < 1e-12);
        assert_eq!(held.outline_bounds().max, Vec3::new(10.0, 20.0, 30.0));
        assert_eq!(held.exact_bounds().unwrap().min, Vec3::new(0.0, 0.0, 0.0));
        let top = held.raycast_face(Vec3::new(5.0, 5.0, 100.0), Vec3::new(0.0, 0.0, -1.0)).unwrap();
        assert_eq!(top.0, 70.0);
        let hits = held.face_hits_by_ray([5.0, 5.0, 100.0], [0.0, 0.0, -1.0]).unwrap();
        assert_eq!(hits.len(), 2);
        assert!(hits[0].distance < hits[1].distance, "nearest first");
        assert_eq!(held.classify_point(Vec3::new(5.0, 5.0, 5.0)).unwrap(), crate::PointClass::Inside);
        assert_eq!(held.classify_point(Vec3::new(5.0, 5.0, 30.0)).unwrap(), crate::PointClass::OnBoundary);
        assert!(!held.contains(Vec3::new(50.0, 5.0, 5.0)));
        assert!(!held.is_surface());
        let _ = held.keeping_plans().keeping_meshes().mesh(&tol).unwrap();
        assert_eq!((held.face_count(), held.edge_count()), (6, 12));
        assert_eq!((held.unmeshed_faces(), held.unmeshed_display_faces()), (0, 0));
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", record_reads().sites);
        // The face a pick names is the record's, once the record is made (to store the pick).
        let record_face = held.raycast_face(Vec3::new(5.0, 5.0, 100.0), Vec3::new(0.0, 0.0, -1.0)).unwrap().1;
        let plane = held.planar_face(record_face).unwrap();
        assert_eq!(plane.x.cross(plane.y).z.signum(), 1.0, "the top face");
        assert!(held.held_record_reads().is_some_and(|(made, _)| made));
    }

    /// A held body's mesh that does not hold together is refused with why, never drawn.
    #[test]
    fn a_held_mesh_that_does_not_hold_together_is_refused() {
        let tri = solidcraft_kernel_api::HeldMesh {
            positions: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            normals: vec![[0.0, 0.0, 1.0]; 3],
            triangles: vec![[0, 1, 2]],
            tri_face: vec![0],
            ..Default::default()
        };
        assert!(mesh_of(tri.clone(), Some(1), None).is_ok());
        let past = solidcraft_kernel_api::HeldMesh { triangles: vec![[0, 1, 3]], ..tri.clone() };
        assert!(mesh_of(past, None, None).is_err_and(|e| e.to_string().contains("past its positions")));
        let faces = solidcraft_kernel_api::HeldMesh { tri_face: vec![], ..tri.clone() };
        assert!(mesh_of(faces, None, None).is_err());
        let edge = solidcraft_kernel_api::HeldMesh { edges: vec![vec![[0.0; 3], [1.0, 0.0, 0.0]]], edge_faces: vec![vec![0, 4]], ..tri.clone() };
        assert!(mesh_of(edge.clone(), None, None).is_ok());
        assert!(mesh_of(edge, Some(1), None).is_err_and(|e| e.to_string().contains("past its faces")));
        let nan = solidcraft_kernel_api::HeldMesh { positions: vec![[f64::NAN; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], ..tri };
        assert!(mesh_of(nan, None, None).is_err());
    }

    /// A body a kernel outside this tree holds (the probe kernel, built against the kernel
    /// interface alone) is counted, framed, edged and named by the router from what that kernel
    /// gives in its own ids, and the router never asks it for a record: the probe refuses to give
    /// one and counts the ask. Its answers match solidcore's box of the same corners.
    #[test]
    fn a_body_an_outside_kernel_holds_is_read_with_no_record() {
        use solidcraft_kernel_probe::ProbeBox;
        let (lo, hi) = ([1.0, 2.0, 3.0], [11.0, 22.0, 33.0]);
        let body = Body::held(std::sync::Arc::new(ProbeBox::new(lo, hi).unwrap()));
        let probe = || body.held_body().and_then(|b| b.as_any().downcast_ref::<ProbeBox>()).unwrap();
        let solid = crate::box_solid(Vec3::from(lo), Vec3::from(hi)).unwrap();
        assert_eq!((body.face_count(), body.edge_count(), body.vertex_count()), (6, 12, 8));
        assert_eq!(body.outline_bounds(), solid.exact_bounds().unwrap());
        assert_eq!(crate::merged_topology(&body).unwrap(), crate::merged_topology(&solid).unwrap());
        assert!(crate::seam_flags(&body, &solidcraft_geom::Mesh::default()).iter().all(|s| !s), "a box has no seams");
        for e in 0..12 {
            assert_eq!(crate::whole_edge(&body, e), vec![e], "edge {e} is a whole edge");
        }
        let lengths = |b: &Body| {
            let mut l: Vec<u64> = b.edges(1e-3).unwrap().iter().map(|e| (e.length * 1e6).round() as u64).collect();
            l.sort_unstable();
            l
        };
        assert_eq!(lengths(&body), lengths(&solid));
        let corners = |b: &Body| {
            let mut c: Vec<[i64; 3]> =
                (0..8).map(|v| b.vertex_point(v).unwrap()).map(|p| [p.x, p.y, p.z].map(|x| (x * 1e6).round() as i64)).collect();
            c.sort_unstable();
            c
        };
        assert_eq!(corners(&body), corners(&solid));
        let near = body.edge_lines().nearest(Vec3::new(6.0, 2.0, 3.0)).unwrap();
        let exact = body.edge_exact(near).unwrap();
        assert!(matches!(exact.curve, solidcore_record::brep::Curve::Line { .. }), "the edge nearest a point on an edge is that line");
        assert_eq!(body.ray_tolerance(), 1e-7);
        assert_eq!(crate::offset::with_same_surface(&body, &[0]), vec![0], "no other face lies on its plane");
        assert_eq!(probe().exports(), 0, "the router asked the probe for a record: {:?}", record_reads().sites);
    }

    /// A box the probe kernel makes, adopted as the router adopts a registered kernel's
    /// primitive ([`crate::adopt::primitive`]).
    fn probe_box(a: Vec3, b: Vec3) -> crate::Result<Body> {
        use solidcraft_kernel_api::HeldKernel;
        let p = solidcraft_kernel_api::Primitive::Box { a, b };
        let made = solidcraft_kernel_probe::ProbeKernel.primitive(&p).expect("the probe takes boxes").map_err(crate::KernelError::from)?;
        crate::adopt::primitive(&p, made)
    }

    /// The probe's box, adopted, carries the construction sources solidcore's box gives the face
    /// on the same plane, found by the planes the probe gives, and no record is asked for.
    #[test]
    fn an_adopted_probe_box_carries_solidcores_construction_sources() {
        use solidcraft_kernel_probe::ProbeBox;
        let boxed = probe_box(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let probe = boxed.held_body().and_then(|b| b.as_any().downcast_ref::<ProbeBox>()).expect("the probe kernel holds the box");
        assert_eq!((boxed.face_count(), boxed.edge_count()), (6, 12));
        let want = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 20.0, 30.0)).unwrap();
        let (got, want) = (boxed.face_sources().expect("a held box's sources"), want.face_sources().unwrap());
        assert_eq!(got.len(), 6);
        assert!(got.iter().all(|s| s.is_some() && want.contains(s)), "{got:?}");
        assert_eq!(probe.exports(), 0, "{:?}", record_reads().sites);
    }

    /// A kernel outside the tree names the faces its rays meet by its own ids; the router
    /// numbers them, so a pick names the face that lies there, and asks no record.
    #[test]
    fn a_ray_at_a_probe_box_names_the_face_it_meets() {
        use solidcraft_kernel_probe::ProbeBox;
        let body = Body::held(std::sync::Arc::new(ProbeBox::new([0.0, 0.0, 0.0], [10.0, 20.0, 30.0]).unwrap()));
        let (distance, face) = body.raycast_face(Vec3::new(5.0, 5.0, 50.0), Vec3::new(0.0, 0.0, -1.0)).unwrap();
        assert!((distance - 20.0).abs() < 1e-9, "{distance}");
        let plane = body.planar_face(face).expect("the face met is a plane");
        let normal = plane.x.cross(plane.y);
        assert!((Vec3::new(5.0, 5.0, 30.0) - plane.origin).dot(normal).abs() < 1e-9, "face {face} lies at the top");
        assert!(normal.z > 0.5, "face {face} faces up, out of the box");
        let hits = body.face_hits_by_ray([5.0, 5.0, 50.0], [0.0, 0.0, -1.0]).unwrap();
        assert_eq!(hits.iter().map(|h| h.face).collect::<Vec<_>>().first(), Some(&face));
        assert!(hits.iter().all(|h| h.face < 6), "every face numbered: {hits:?}");
        assert!(body.contains(Vec3::new(1.0, 1.0, 1.0)) && !body.contains(Vec3::new(-1.0, 1.0, 1.0)));
        let probe = body.held_body().and_then(|b| b.as_any().downcast_ref::<ProbeBox>()).unwrap();
        assert_eq!(probe.exports(), 0, "{:?}", record_reads().sites);
    }

    /// A kernel outside the tree gives its triangles with faces and edges named by its own ids
    /// and its edges in its own order; the router numbers them and puts each edge where the
    /// record lists it, so the drawn edge at an index is the body's edge of that index.
    #[test]
    fn a_probe_box_is_drawn_with_its_faces_and_edges_numbered() {
        use solidcraft_kernel_probe::ProbeBox;
        let body = Body::held(std::sync::Arc::new(ProbeBox::new([0.0, 0.0, 0.0], [10.0, 20.0, 30.0]).unwrap()));
        let mesh = body.mesh(&crate::MeshTolerance::chord(0.1)).unwrap();
        assert_eq!((mesh.triangles.len(), mesh.edges.len()), (12, 12));
        assert!(mesh.tri_face.iter().all(|&f| f < 6), "{:?}", mesh.tri_face);
        let topology = body.topology();
        for (e, line) in mesh.edges.iter().enumerate() {
            let [a, b] = topology.edge_vertices(e).unwrap();
            let (pa, pb) = (body.vertex_point(a as usize).unwrap(), body.vertex_point(b as usize).unwrap());
            let ends = [line[0], line[line.len() - 1]];
            assert!(ends == [pa, pb] || ends == [pb, pa], "edge {e}: {ends:?} is not {pa:?}-{pb:?}");
            let mut faces = topology.edge_faces(e);
            faces.sort_unstable();
            let mut drawn: Vec<usize> = mesh.edge_faces[e].iter().map(|&f| f as usize).collect();
            drawn.sort_unstable();
            assert_eq!(drawn, faces, "edge {e}");
        }
        let probe = body.held_body().and_then(|b| b.as_any().downcast_ref::<ProbeBox>()).unwrap();
        assert_eq!(probe.exports(), 0, "{:?}", record_reads().sites);
    }

    /// A body a kernel outside the tree holds is measured by that kernel: its volume, area and
    /// centre, with no record asked for and no fallback.
    #[test]
    fn a_probe_box_is_measured_by_its_kernel() {
        use solidcraft_kernel_probe::ProbeBox;
        let body = Body::held(std::sync::Arc::new(ProbeBox::new([0.0, 0.0, 0.0], [10.0, 20.0, 30.0]).unwrap()));
        let m = crate::measure_mass(&body).unwrap();
        assert_eq!((m.volume, m.area, m.measured_by), (6000.0, 2200.0, "probe"));
        assert_eq!(m.centroid, Vec3::new(5.0, 10.0, 15.0));
        let probe = body.held_body().and_then(|b| b.as_any().downcast_ref::<ProbeBox>()).unwrap();
        assert_eq!(probe.exports(), 0, "{:?}", record_reads().sites);
    }
    /// A body a kernel outside the tree holds gives the straight line of each of its edges
    /// ([`Body::edge_line`], what Select Parallel Edges reads) from the exact curves that kernel
    /// gives: the same ends and directions as solidcore's box of the same corners, and the probe
    /// is never asked for a record.
    #[test]
    fn a_probe_box_gives_its_edge_lines_with_no_record() {
        use solidcraft_kernel_probe::ProbeBox;
        let (lo, hi) = ([1.0, 2.0, 3.0], [11.0, 22.0, 33.0]);
        let body = Body::held(std::sync::Arc::new(ProbeBox::new(lo, hi).unwrap()));
        let solid = crate::box_solid(Vec3::from(lo), Vec3::from(hi)).unwrap();
        let lines = |b: &Body| {
            let mut all: Vec<[[i64; 3]; 3]> = (0..12)
                .map(|e| {
                    let line = b.edge_line(e).unwrap_or_else(|| panic!("edge {e} is a straight line"));
                    let r = |v: Vec3| [v.x, v.y, v.z].map(|x| (x * 1e6).round() as i64);
                    let (mut ends, axis) = ([r(line.start), r(line.end)], r(line.direction).map(i64::abs));
                    ends.sort_unstable();
                    [ends[0], ends[1], axis]
                })
                .collect();
            all.sort_unstable();
            all
        };
        assert_eq!(lines(&body), lines(&solid));
        assert!(body.edge_line(12).is_none(), "no edge past the body's");
        let probe = body.held_body().and_then(|b| b.as_any().downcast_ref::<ProbeBox>()).unwrap();
        assert_eq!(probe.exports(), 0, "{:?}", record_reads().sites);
    }

    /// A held body of several lumps is cut into its lumps and parts by its kernel (no solidcore
    /// form behind it, unlike the loopback), whose ids are not the record's indices: every face,
    /// edge and vertex id offset, in its topology and in the history it gives each part. The
    /// parts are solidcore's cut of the same body, in record, history over the body, construction
    /// sources and protection, with no record of the body made; a position that is not a lump is
    /// refused as solidcore refuses it.
    #[test]
    fn a_held_bodys_parts_are_its_kernels_in_ids_of_its_own() {
        use solidcore_record::brep::history::{EdgeOrigin, FaceOrigin};
        use solidcraft_kernel_api::{HeldHistory, HeldLoop, HeldShell, HeldTopology};
        /// The kernel's ids: the record's indices moved up by this much.
        const K: u64 = 1000;
        #[derive(Debug)]
        struct Parted(Body);
        impl HeldBody for Parted {
            fn backend(&self) -> BackendId {
                BackendId("parted")
            }
            fn export(&self) -> Result<Exported, BackendError> {
                Ok(Exported { record: self.0.record().clone(), history: None })
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn topology(&self) -> Option<Result<HeldTopology, BackendError>> {
                let mut t = solidcraft_kernel_api::topology::of_record(self.0.record());
                let up = |i: &mut u64| *i += K;
                for region in &mut t.regions {
                    for shell in &mut region.shells {
                        match shell {
                            HeldShell::Faces { faces, wires } => {
                                faces.iter_mut().for_each(|(f, _)| up(f));
                                wires.iter_mut().for_each(up);
                            }
                            HeldShell::Wire { edges } => edges.iter_mut().for_each(up),
                            HeldShell::Vertex { vertex } => up(vertex),
                        }
                    }
                }
                for f in &mut t.faces {
                    up(&mut f.id);
                    for l in &mut f.loops {
                        match l {
                            HeldLoop::Edges(edges) => edges.iter_mut().for_each(|(e, _)| up(e)),
                            HeldLoop::Vertex(v) => up(v),
                        }
                    }
                }
                for e in &mut t.edges {
                    up(&mut e.id);
                    e.vertices.iter_mut().for_each(up);
                }
                Some(Ok(t))
            }
            fn history(&self) -> Option<Result<HeldHistory, BackendError>> {
                // Solidcore's history of the same part, in the kernel's ids: the part's own faces
                // and edges and the operand's they came from.
                let h = self.0.history()?;
                let (id, face) = (
                    |i: usize| i as u64 + K,
                    |o: FaceOrigin| match o {
                        FaceOrigin::Face { operand, face } => FaceOrigin::Face { operand, face: face + K as usize },
                        FaceOrigin::Edge { operand, edge } => FaceOrigin::Edge { operand, edge: edge + K as usize },
                        FaceOrigin::Offset { operand, face } => FaceOrigin::Offset { operand, face: face + K as usize },
                        other => other,
                    },
                );
                let edge = |o: &EdgeOrigin| match o {
                    EdgeOrigin::Edge { operand, edge } => EdgeOrigin::Edge { operand: *operand, edge: edge + K as usize },
                    EdgeOrigin::Meet { a, b } => EdgeOrigin::Meet {
                        a: a.try_map(|o| Ok::<_, ()>(face(o))).unwrap_or_else(|()| a.clone()),
                        b: b.try_map(|o| Ok::<_, ()>(face(o))).unwrap_or_else(|()| b.clone()),
                    },
                };
                Some(Ok(HeldHistory {
                    operands: h.operands,
                    faces: h
                        .faces
                        .iter()
                        .enumerate()
                        .map(|(i, f)| {
                            let mut f = f.clone();
                            f.origins = f.origins.into_iter().map(face).collect();
                            (id(i), f)
                        })
                        .collect(),
                    edges: h.edges.iter().enumerate().map(|(i, e)| (id(i), e.origins.iter().map(edge).collect())).collect(),
                }))
            }
            fn parts(&self, groups: &[Vec<usize>]) -> Option<Result<Vec<Arc<dyn HeldBody>>, BackendError>> {
                Some(
                    self.0
                        .parts(groups)
                        .map(|parts| parts.into_iter().map(|p| Arc::new(Parted(p)) as Arc<dyn HeldBody>).collect())
                        .map_err(BackendError::from),
                )
            }
        }
        let v = Vec3::new;
        let rod = crate::cylinder(v(5.0, 5.0, -1.0), v(0.0, 0.0, 1.0), 3.0, 40.0).unwrap();
        let block = crate::box_solid(v(0.0, 0.0, 0.0), v(10.0, 20.0, 30.0)).unwrap();
        let drilled = crate::boolean(&block, &rod, crate::BoolOp::Cut).unwrap().unwrap();
        let a = crate::box_solid(v(50.0, 0.0, 0.0), v(60.0, 10.0, 10.0)).unwrap().with_box_certificate(3).unwrap();
        let b = crate::box_solid(v(100.0, 0.0, 0.0), v(104.0, 4.0, 4.0)).unwrap().with_box_certificate(4).unwrap();
        let body = crate::ops::join_pieces(vec![drilled, a, b]).unwrap().unwrap();
        assert_eq!(body.material_region_count(), 3);
        assert!(body.face_sources().is_some_and(|s| s.iter().any(Option::is_some)), "the boxes' roles");
        // Held as the loopback holds a body: its face sources and protection kept beside it.
        let held = Body {
            record: crate::body::RecordCell::Held(Arc::new(HeldCell::new(Arc::new(Parted(body.clone()))))),
            smlib: Arc::default(),
            ops: Arc::default(),
            outline: Arc::default(),
            meshes: None,
            display_of: None,
            history: None,
            ..body.clone()
        };
        let groups = [vec![2, 0], vec![1]];
        let (got_lumps, got_parts) = (held.lumps().unwrap(), held.parts(&groups).unwrap());
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", record_reads().sites);
        let refused = held.parts(&[vec![3]]).expect_err("no lump 3");
        assert_eq!(refused.to_string(), body.parts(&[vec![3]]).expect_err("no lump 3").to_string());
        let (want_lumps, want_parts) = (body.lumps().unwrap(), body.parts(&groups).unwrap());
        assert_eq!((got_lumps.len(), got_parts.len()), (3, 2));
        for (i, (got, want)) in got_lumps.iter().chain(&got_parts).zip(want_lumps.iter().chain(&want_parts)).enumerate() {
            assert!(got.held_body().is_some_and(|b| b.backend() == BackendId("parted")), "piece {i}: the kernel holds it");
            assert_eq!(got.record(), want.record(), "piece {i}");
            assert_eq!(got.history(), want.history(), "piece {i}: the history over the body, renumbered from the kernel's ids");
            assert_eq!(got.face_sources(), want.face_sources(), "piece {i}");
            assert_eq!(got.regularization_protected, want.regularization_protected, "piece {i}");
        }
    }

    /// A held box that names its faces, edges and vertices by ids offset from the record's
    /// (faces from 100, edges from 1000, vertices from 5000) and measures its faces itself: a
    /// held kernel whose ids are its own, so a canonical index taken for a kernel id finds no
    /// face. Its record is made only when read.
    #[derive(Debug)]
    struct OffsetBox(StubBox);

    const FACE_ID: u64 = 100;
    const EDGE_ID: u64 = 1000;
    const VERTEX_ID: u64 = 5000;

    impl HeldBody for OffsetBox {
        fn backend(&self) -> BackendId {
            BackendId("offset")
        }
        fn export(&self) -> Result<Exported, BackendError> {
            self.0.export()
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn counts(&self) -> Option<(usize, usize)> {
            self.0.counts()
        }
        fn topology(&self) -> Option<Result<solidcraft_kernel_api::HeldTopology, BackendError>> {
            use solidcraft_kernel_api::{HeldLoop, HeldShell};
            let mut t = solidcraft_kernel_api::topology::of_record(&self.0.record);
            for r in &mut t.regions {
                for s in &mut r.shells {
                    match s {
                        HeldShell::Faces { faces, wires } => {
                            faces.iter_mut().for_each(|f| f.0 += FACE_ID);
                            wires.iter_mut().for_each(|e| *e += EDGE_ID);
                        }
                        HeldShell::Wire { edges } => edges.iter_mut().for_each(|e| *e += EDGE_ID),
                        HeldShell::Vertex { vertex } => *vertex += VERTEX_ID,
                    }
                }
            }
            for f in &mut t.faces {
                f.id += FACE_ID;
                for l in &mut f.loops {
                    match l {
                        HeldLoop::Edges(uses) => uses.iter_mut().for_each(|u| u.0 += EDGE_ID),
                        HeldLoop::Vertex(v) => *v += VERTEX_ID,
                    }
                }
            }
            for e in &mut t.edges {
                e.id += EDGE_ID;
                e.vertices = e.vertices.map(|v| v + VERTEX_ID);
            }
            Some(Ok(t))
        }
        fn face_area(&self, face: u64, _accuracy: f64) -> Option<Result<Option<f64>, BackendError>> {
            // Its own face `face - FACE_ID`: the box's extent along the two axes in its plane.
            let area = face.checked_sub(FACE_ID).and_then(|f| usize::try_from(f).ok()).and_then(|f| self.0.plane(f)).map(|(axis, _, _)| {
                let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
                (self.0.hi[u] - self.0.lo[u]) * (self.0.hi[v] - self.0.lo[v])
            });
            Some(Ok(area))
        }
    }

    /// What List Faces reads ([`Body::face_area`]) of a body another kernel holds is that kernel's
    /// area, the face found by the kernel's own id (offset from the record's here), with no record
    /// made: every face of a 1 x 2 x 3 box, whose faces' areas are 6, 3 and 2 in pairs.
    #[test]
    fn list_faces_areas_of_a_held_body_come_from_its_kernel_by_its_own_ids() {
        let solid = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0)).unwrap();
        let Ok(stub) = held_stub_box(Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0)) else { panic!("stub box") };
        let inner = stub.held_body().and_then(|h| h.as_any().downcast_ref::<StubBox>()).unwrap();
        let held = Body::held(Arc::new(OffsetBox(StubBox {
            record: inner.record.clone(),
            faces: inner.faces.clone(),
            edges: inner.edges.clone(),
            ..*inner
        })));
        let mut seen = Vec::new();
        for f in 0..solid.face_count() {
            let want = solid.face_area(f).unwrap().unwrap();
            let got = held.face_area(f).unwrap().unwrap();
            assert!((got - want).abs() <= 1e-9 * want, "face {f}: {got} for solidcore's {want}");
            seen.push(got.round() as i64);
        }
        seen.sort_unstable();
        assert_eq!(seen, [2, 2, 3, 3, 6, 6]);
        assert_eq!(held.face_area(solid.face_count()).unwrap(), None, "past the faces");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }

    /// [`OffsetBox`], of a kernel that stops when the work it is asked in is stopped, and that meets
    /// rays itself.
    #[derive(Debug)]
    struct ObeyingBox(OffsetBox);

    impl HeldBody for ObeyingBox {
        fn backend(&self) -> BackendId {
            self.0.backend()
        }
        fn export(&self) -> Result<Exported, BackendError> {
            self.0.export()
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn counts(&self) -> Option<(usize, usize)> {
            self.0.counts()
        }
        fn topology(&self) -> Option<Result<solidcraft_kernel_api::HeldTopology, BackendError>> {
            if crate::watch::stopped() {
                return Some(Err(BackendError::Cancelled("topology".into())));
            }
            self.0.topology()
        }
        fn ray(&self, origin: [f64; 3], direction: [f64; 3]) -> Option<Result<Vec<solidcraft_kernel_api::FaceHit>, BackendError>> {
            let mut hits = self.0.0.ray(origin, direction)?;
            for hit in hits.iter_mut().flatten() {
                hit.face += usize::try_from(FACE_ID).unwrap();
            }
            Some(hits)
        }
    }

    /// Work that is stopped may be the first to ask how a body's faces connect. The body is
    /// numbered by its kernel all the same: for that work and for the next, a pick names the face
    /// that is hit.
    #[test]
    fn a_body_first_numbered_by_stopped_work_keeps_its_numbers() {
        let (lo, hi) = (Vec3::new(0.0, 0.0, 0.0), Vec3::new(1.0, 2.0, 3.0));
        let solid = crate::box_solid(lo, hi).unwrap();
        let Ok(stub) = held_stub_box(lo, hi) else { panic!("stub box") };
        let inner = stub.held_body().and_then(|h| h.as_any().downcast_ref::<StubBox>()).unwrap();
        let inner = StubBox { record: inner.record.clone(), faces: inner.faces.clone(), edges: inner.edges.clone(), ..*inner };
        let held = Body::held(Arc::new(ObeyingBox(OffsetBox(inner))));
        let picks_name_the_face_hit = |when: &str| {
            for dir in [Vec3::X, Vec3::Y, Vec3::Z, -Vec3::X, -Vec3::Y, -Vec3::Z] {
                // From the middle, out through one face.
                let (_, face) = held.raycast_face(Vec3::new(0.5, 1.0, 1.5), dir).unwrap();
                let plane = solid.planar_face(face).unwrap_or_else(|| panic!("{when}: {dir:?} names face {face}"));
                assert!(plane.x.cross(plane.y).dot(dir) > 0.999, "{when}: {dir:?} names face {face}, which looks another way");
            }
        };
        let stop = crate::Stop::new();
        stop.stop();
        stop.within(|| picks_name_the_face_hit("in the stopped work"));
        picks_name_the_face_hit("after it");
        assert_eq!(held.held_record_reads(), Some((false, 0)), "{:?}", crate::record_reads().sites);
    }
}
