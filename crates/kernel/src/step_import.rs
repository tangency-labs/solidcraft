//! Reading STEP text, as `solidcraft_kernel::step_import` and its variants: by the kernel the work runs
//! on where the program has a reader for it ([`solidcraft_kernel_api::StepImporter`]), else by solidcore's. In
//! a design that runs on a kernel with no reader the import is refused, naming that kernel: solidcore's
//! bodies would be bodies of the wrong kernel.

use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use solidcraft_kernel_api::asked::{active_for, held_to, noted, noting};
use solidcraft_kernel_api::import::nodes;
use solidcraft_kernel_api::{HeldKernel, StepNode, StepRead, StepReadMode, step_importer_of};
use solidcraft_kernel_solidcore as adapter;

use crate::{Result, StepImport};

/// What the counts and messages call the operation.
const WHAT: &str = "STEP import";

/// Files up to this size stay read after their last user let go.
const KEEP_SMALL_BYTES: usize = 1 << 20;

/// An import a kernel's own reader made, found by [`key_of`] while somebody uses it.
struct Recent {
    key: (&'static str, u64, usize),
    import: Weak<StepImport>,
    /// Keeps a small one.
    _small: Option<Arc<StepImport>>,
}

/// So a file read for a command and then for the timeline is read once.
static RECENT: Mutex<Vec<Recent>> = Mutex::new(Vec::new());

/// The kernel, a hash of everything that decides what it reads, and the text's length.
fn key_of(kernel: &dyn HeldKernel, text: &str, how: &StepRead<'_>) -> (&'static str, u64, usize) {
    let StepRead { body_index, mode, kept, heal, workers: _ } = *how;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (kernel.version(), text, body_index, mode, heal, solidcraft_kernel_api::rigor::rigor()).hash(&mut h);
    kept.map(|kept| nodes(kept).iter().map(|node| node.items.clone()).collect::<Vec<_>>()).hash(&mut h);
    (kernel.backend().0, h.finish(), text.len())
}

fn remember(key: (&'static str, u64, usize), import: &Arc<StepImport>, small: bool) {
    let mut recent = RECENT.lock().unwrap_or_else(PoisonError::into_inner);
    recent.retain(|r| r.key != key);
    recent.push(Recent { key, import: Arc::downgrade(import), _small: small.then(|| import.clone()) });
    for older in recent.iter_mut().rev().filter(|r| r._small.is_some()).skip(4) {
        older._small = None;
    }
    recent.retain(|r| r.import.strong_count() > 0);
}

/// What the kernels say of the bodies of `import`, said to the work under way: a reading that is kept, or
/// was made ahead of the work, says it to that work too.
pub fn noted_again(import: &StepImport) {
    adapter::adopt::noted_again(import);
}

/// The import by the reader of the kernel the work runs on; `None` where solidcore's reads it.
fn by_its_kernel(text: &str, how: &StepRead<'_>) -> Option<Result<Arc<StepImport>>> {
    let kernel = active_for(WHAT)?;
    // A kernel that is only asked for single operations need not read files.
    if step_importer_of(kernel.backend()).is_none() && held_to().is_none() {
        return None;
    }
    let key = key_of(&*kernel, text, how);
    let kept = RECENT.lock().unwrap_or_else(PoisonError::into_inner).iter().find(|r| r.key == key).and_then(|r| r.import.upgrade());
    if let Some(import) = kept {
        noted_again(&import);
        return Some(Ok(import));
    }
    let made = crate::held_kernel::ask(WHAT, |k| step_importer_of(k.backend()).map(|reader| reader.read(&text, how)))?;
    Some(made.and_then(adapter::adopt::imported).map(|import| {
        let import = Arc::new(import);
        remember(key, &import, text.len() <= KEEP_SMALL_BYTES);
        import
    }))
}

fn how(body_index: Option<usize>, mode: StepReadMode, kept: Option<&[StepNode]>, workers: Option<usize>) -> StepRead<'_> {
    let workers = workers.unwrap_or_else(|| std::thread::available_parallelism().map_or(1, std::num::NonZero::get)).max(1);
    StepRead { body_index, mode, kept, heal: crate::heals_tolerance_defects(), workers }
}

/// [`adapter::step_import`], by the kernel the work runs on.
///
/// # Errors
/// The text does not read, or that kernel has no reader.
pub fn step_import(text: &str) -> Result<StepImport> {
    match by_its_kernel(text, &how(None, StepReadMode::default(), None, None)) {
        Some(import) => import.map(Arc::unwrap_or_clone),
        None => adapter::step_import(text),
    }
}

/// [`adapter::step_import_unchecked`]; a kernel's own reader checks while it reads.
///
/// # Errors
/// As [`step_import`].
pub fn step_import_unchecked(text: &str) -> Result<StepImport> {
    match by_its_kernel(text, &how(None, StepReadMode::default(), None, None)) {
        Some(import) => import.map(Arc::unwrap_or_clone),
        None => adapter::step_import_unchecked(text),
    }
}

/// [`adapter::step_import_shared`], by the kernel the work runs on.
///
/// # Errors
/// As [`step_import`].
pub fn step_import_shared(text: &str) -> Result<Arc<StepImport>> {
    step_import_selection_shared(text, None)
}

/// [`adapter::step_import_selection_shared`], by the kernel the work runs on.
///
/// # Errors
/// As [`step_import`].
pub fn step_import_selection_shared(text: &str, body_index: Option<usize>) -> Result<Arc<StepImport>> {
    step_import_selection_shared_mode(text, body_index, StepReadMode::default())
}

/// [`adapter::step_import_selection_shared_mode`], by the kernel the work runs on.
///
/// # Errors
/// As [`step_import`].
pub fn step_import_selection_shared_mode(text: &str, body_index: Option<usize>, mode: StepReadMode) -> Result<Arc<StepImport>> {
    by_its_kernel(text, &how(body_index, mode, None, None)).unwrap_or_else(|| adapter::step_import_selection_shared_mode(text, body_index, mode))
}

/// [`adapter::step_import_of_design`], by the kernel the work runs on.
///
/// # Errors
/// As [`step_import`].
pub fn step_import_of_design(
    text: &str,
    workers: Option<usize>,
    body_index: Option<usize>,
    read: StepReadMode,
    saved: &[StepNode],
) -> Result<Arc<StepImport>> {
    // As a new import first: the command that read the file reads it so, and that reading is taken here.
    // Where another reading takes its place, what its kernel said of it goes too.
    let (first, notes) = noting(|| by_its_kernel(text, &how(body_index, read, None, workers)));
    if let Some(Ok(import)) = &first
        && body_index.is_none()
        && import.chose_other_shapes_than(saved)
        && let Some(as_saved) = by_its_kernel(text, &how(None, read, Some(saved), workers))
    {
        return as_saved;
    }
    noted(notes);
    first.unwrap_or_else(|| adapter::step_import_of_design(text, workers, body_index, read, saved))
}

/// [`adapter::step_import_shared_with_workers`], by the kernel the work runs on.
///
/// # Errors
/// As [`step_import`].
pub fn step_import_shared_with_workers(text: &str, workers: usize) -> Result<Arc<StepImport>> {
    step_import_shared_with_workers_mode(text, workers, StepReadMode::default())
}

/// [`adapter::step_import_shared_with_workers_mode`], by the kernel the work runs on.
///
/// # Errors
/// As [`step_import`].
pub fn step_import_shared_with_workers_mode(text: &str, workers: usize, mode: StepReadMode) -> Result<Arc<StepImport>> {
    by_its_kernel(text, &how(None, mode, None, Some(workers))).unwrap_or_else(|| adapter::step_import_shared_with_workers_mode(text, workers, mode))
}

/// [`adapter::forget_recent_step_imports`], those other kernels read too.
pub fn forget_recent_step_imports() {
    RECENT.lock().unwrap_or_else(PoisonError::into_inner).clear();
    adapter::forget_recent_step_imports();
}

/// [`adapter::StepReading`], a file read a piece at a time. A kernel's own reader reads it whole in
/// [`StepReading::new_selection`].
pub struct StepReading(Reading);

enum Reading {
    Solidcore(adapter::StepReading),
    Read(Arc<StepImport>),
}

impl StepReading {
    /// [`adapter::StepReading::new`].
    ///
    /// # Errors
    /// As [`step_import`].
    pub fn new(text: &str) -> Result<StepReading> {
        Self::new_selection(text, None)
    }

    /// [`adapter::StepReading::new_selection`].
    ///
    /// # Errors
    /// As [`step_import`].
    pub fn new_selection(text: &str, body_index: Option<usize>) -> Result<StepReading> {
        Ok(StepReading(match by_its_kernel(text, &how(body_index, StepReadMode::default(), None, None)) {
            Some(import) => Reading::Read(import?),
            None => Reading::Solidcore(adapter::StepReading::new_selection(text, body_index)?),
        }))
    }

    /// [`adapter::StepReading::step`].
    pub fn step(&mut self) -> bool {
        match &mut self.0 {
            Reading::Solidcore(reading) => reading.step(),
            Reading::Read(_) => false,
        }
    }

    /// [`adapter::StepReading::progress`].
    pub fn progress(&self) -> (usize, usize) {
        match &self.0 {
            Reading::Solidcore(reading) => reading.progress(),
            Reading::Read(import) => {
                let all = import.bodies.len().max(1);
                (all, all)
            }
        }
    }

    /// [`adapter::StepReading::finish`].
    ///
    /// # Errors
    /// As [`step_import`].
    pub fn finish(self) -> Result<StepImport> {
        match self.0 {
            Reading::Solidcore(reading) => reading.finish(),
            Reading::Read(import) => Ok(Arc::unwrap_or_clone(import)),
        }
    }

    /// [`adapter::StepReading::finish_shared`].
    ///
    /// # Errors
    /// As [`step_import`].
    pub fn finish_shared(self) -> Result<Arc<StepImport>> {
        match self.0 {
            Reading::Solidcore(reading) => reading.finish_shared(),
            Reading::Read(import) => Ok(import),
        }
    }
}

#[cfg(test)]
mod tests {
    use solidcraft_kernel_api::{
        BackendError, BackendId, CheckedInRead, Exported, HeldBody, HeldImport, Note, PartShape, ReadBody, ReadForm, StepImporter, StepSource, Vec3,
        register_step_importer,
    };
    use solidcraft_kernel_probe::{NAME, ProbeBox, ProbeKernel};

    use super::*;
    use crate::held_kernel::{WorkKernel, with};
    use crate::{Body, FacePaint, KernelError, Paint, box_solid, sphere, step_export};

    /// The probe with something to say of each body it reads, without the topology of its bodies, with
    /// colours, or with a part of triangles.
    #[derive(Clone, Copy, Debug)]
    enum Reads {
        Noting,
        NoTopology,
        OtherShapes,
        Painted,
        Triangles,
    }

    impl Reads {
        /// Work on this kernel, in a program that has its reader.
        fn work(self) -> WorkKernel {
            register_step_importer(self.backend(), Arc::new(self));
            WorkKernel::only(Arc::new(self))
        }
    }

    impl HeldKernel for Reads {
        fn backend(&self) -> BackendId {
            BackendId(match self {
                Reads::Noting => "noting",
                Reads::NoTopology => "no topology",
                Reads::OtherShapes => "other shapes",
                Reads::Painted => "painted",
                Reads::Triangles => "triangles",
            })
        }
    }

    impl StepImporter for Reads {
        fn read(&self, source: &dyn StepSource, how: &StepRead<'_>) -> std::result::Result<HeldImport, BackendError> {
            let mut import = ProbeKernel.read(source, how)?.with_bodies(CheckedInRead, |body| {
                let ReadForm::Held(body) = body.form else { return Ok(body) };
                let [min, max] = body.bounds().unwrap();
                let text = how.kept.map_or("a note", |_| "a note on the design's shapes").into();
                let read = ProbeBox::new(min, max).unwrap().noting(vec![Note { text, at: vec![] }]);
                let form = match self {
                    Reads::NoTopology => ReadForm::Held(Arc::new(Bare(read))),
                    Reads::Triangles => ReadForm::Mesh {
                        points: [min, [max[0], min[1], min[2]], [min[0], max[1], min[2]], [min[0], min[1], max[2]]]
                            .map(|[x, y, z]| Vec3::new(x, y, z))
                            .to_vec(),
                        triangles: vec![[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]],
                    },
                    _ => ReadForm::Held(Arc::new(read)),
                };
                let first = FacePaint { face: 0, color: [0.0, 0.0, 1.0], opacity: 0.5, name: None };
                Ok::<_, BackendError>(ReadBody {
                    form,
                    paint: Some(Paint { opacity: 0.25, faces: vec![first], name: Some("Red".into()), layer: None }),
                })
            })?;
            match self {
                Reads::Painted => import.bodies[0].color = Some([1.0, 0.0, 0.0]),
                Reads::Triangles => (import.bodies[0].face_origin, import.bodies[0].body.paint) = (vec![], None),
                _ => {}
            }
            if matches!(self, Reads::OtherShapes) {
                // The file names two shapes of the part. A new import takes this one.
                let items = import.tree[0].items.clone();
                import.representations =
                    vec![PartShape { definition: 1, part: "part".into(), name: String::new(), tessellated: false, used: true, items }];
            }
            Ok(import)
        }
    }

    /// A body that gives no more than it must.
    #[derive(Debug)]
    struct Bare(ProbeBox);

    impl HeldBody for Bare {
        fn backend(&self) -> BackendId {
            BackendId(NAME)
        }

        fn export(&self) -> std::result::Result<Exported, BackendError> {
            self.0.export()
        }

        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
    }

    #[derive(Debug)]
    struct NoReader;

    impl HeldKernel for NoReader {
        fn backend(&self) -> BackendId {
            BackendId("no reader")
        }
    }

    fn exported(bodies: &[&Body]) -> String {
        step_export(bodies, "test").unwrap()
    }

    fn a_box(width: f64) -> Body {
        box_solid(Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0 + width, 22.0, 33.0)).unwrap()
    }

    /// The file's face each face of a body came from, with the point of its plane nearest the origin.
    fn faces(body: &crate::ImportedBody) -> Vec<(u64, Option<[i64; 3]>)> {
        let place = |face: usize| match crate::face_surface(&body.body, face)? {
            crate::FaceSurface::Plane { normal, point } => {
                let n = normal.vec();
                let off = n.x * point.x + n.y * point.y + n.z * point.z;
                Some([n.x * off, n.y * off, n.z * off].map(|v| (v * 1e6).round() as i64))
            }
            _ => None,
        };
        let mut faces: Vec<_> = body.face_origin.iter().enumerate().map(|(face, from)| (*from, place(face))).collect();
        faces.sort_unstable();
        faces
    }

    /// The kernel the work runs on reads the file: its bodies are its own, and each face is told by the
    /// file's face it came from, though the kernel lists its faces in another order. The same text is
    /// read once, and the other kernel's reading of it is never taken.
    #[test]
    fn a_file_is_read_by_the_kernel_the_work_runs_on() {
        let text = exported(&[&a_box(10.25)]);
        let probe = WorkKernel::only(ProbeKernel::that_reads_step());
        let here = step_import_shared(&text).unwrap();
        let there = probe.run(|| step_import_shared(&text)).unwrap();
        assert!(here.bodies[0].body.held_body().is_none_or(|b| b.backend().0 != NAME));
        assert_eq!(there.bodies[0].body.held_body().map(|b| b.backend().0), Some(NAME));
        let read = faces(&there.bodies[0]);
        assert!(read.len() == 6 && read.iter().all(|(_, place)| place.is_some()), "{read:?}");
        assert_eq!(read, faces(&here.bodies[0]));
        assert!(Arc::ptr_eq(&there, &probe.run(|| step_import_shared(&text)).unwrap()));
        assert!(Arc::ptr_eq(&here, &step_import_shared(&text).unwrap()));
        let mut reading = probe.run(|| StepReading::new(&text)).unwrap();
        assert_eq!((reading.step(), reading.progress()), (false, (1, 1)));
        assert!(Arc::ptr_eq(&there, &reading.finish_shared().unwrap()));
    }

    /// A command reads a file and the timeline then reads the text its design keeps: that is one reading.
    /// Only a design that holds other shapes of the file's parts has it read again, by its own tree, and
    /// is told what the kernel notes about those shapes alone.
    #[test]
    fn the_timeline_takes_the_reading_of_the_command() {
        let text = exported(&[&a_box(13.5)]);
        let of_design = |saved: &[StepNode]| {
            let (import, notes) = noting(|| step_import_of_design(&text, None, None, StepReadMode::default(), saved).unwrap());
            (import, notes.into_iter().map(|note| note.text).collect::<Vec<_>>())
        };
        let read = |kernel: Reads| {
            kernel.work().run(|| {
                let command = step_import_shared(&text).unwrap();
                [of_design(&command.tree), of_design(&[])].map(|(import, notes)| (Arc::ptr_eq(&command, &import), notes))
            })
        };
        let (same, own) = ((true, vec!["a note".to_owned()]), (false, vec!["a note on the design's shapes".to_owned()]));
        assert_eq!(read(Reads::Noting), [same.clone(), same.clone()], "one shape of each part");
        assert_eq!(read(Reads::OtherShapes), [same, own], "the second design is from before the tree was kept");
    }

    /// What the kernel says of a body it read reaches the import step also where the reading is a kept one.
    #[test]
    fn a_kept_reading_says_again_what_its_kernel_notes() {
        let text = exported(&[&a_box(14.5)]);
        let said = Reads::Noting.work().run(|| {
            let (first, notes) = noting(|| step_import_shared(&text).unwrap());
            let (again, notes_again) = noting(|| step_import_shared(&text).unwrap());
            assert!(Arc::ptr_eq(&first, &again));
            [notes, notes_again].map(|notes| notes.into_iter().map(|note| note.text).collect::<Vec<_>>())
        });
        assert_eq!(said, [["a note"], ["a note"]]);
    }

    /// A body whose faces nobody can tell apart does not come in with places in the file by chance.
    #[test]
    fn a_body_without_a_topology_is_refused() {
        let text = exported(&[&a_box(15.5)]);
        let refused = Reads::NoTopology.work().run(|| step_import(&text)).unwrap_err();
        assert!(refused.to_string().contains("probe doesn't say of each face of Body1"), "{refused}");
    }

    #[test]
    fn a_body_the_kernel_cant_read_is_left_out_by_name() {
        let text = exported(&[&a_box(11.5), &sphere(Vec3::new(90.0, 0.0, 0.0), 4.0).unwrap()]);
        let read = WorkKernel::only(ProbeKernel::that_reads_step()).run(|| step_import(&text)).unwrap();
        assert_eq!((read.bodies.len(), read.report.parts, read.report.issues.len()), (1, 2, 1), "{:?}", read.warnings);
        assert_eq!(step_import(&text).unwrap().bodies.len(), 2);
    }

    /// The file's colours are on the body, those of a single face on that face though the kernel lists its
    /// faces in another order, and each face says which of the file's it is.
    #[test]
    fn a_body_comes_in_with_the_files_colours_and_faces() {
        let text = exported(&[&a_box(16.5)]);
        let first = ProbeKernel.read(&text.as_str(), &how(None, StepReadMode::default(), None, None)).unwrap().bodies[0].face_origin[0];
        let import = Reads::Painted.work().run(|| step_import(&text)).unwrap();
        let read = &import.bodies[0];
        let paint = read.body.paint().unwrap();
        assert_eq!((read.body.color(), paint.opacity, paint.name.as_deref()), (Some([1.0, 0.0, 0.0]), 0.25, Some("Red")));
        let painted: Vec<_> = paint.faces.iter().map(|f| (read.face_origin[f.face], f.color, f.opacity)).collect();
        assert_eq!(painted, [(first, [0.0, 0.0, 1.0], 0.5)]);
        assert_eq!(
            read.body.face_sources(),
            step_import(&text).unwrap().bodies[0]
                .body
                .face_sources()
                .map(|of_file| {
                    // The same faces of the file, in the order this body has them.
                    let at = |face: u64| {
                        of_file.iter().find(|s| matches!(s, Some(crate::FaceSource::Imported { face: f, .. }) if *f == face)).cloned().flatten()
                    };
                    read.face_origin.iter().map(|&face| at(face)).collect::<Vec<_>>()
                })
                .as_deref()
        );
    }

    /// A part the file gives as triangles comes in as a mesh body.
    #[test]
    fn a_part_of_triangles_comes_in_as_a_mesh_body() {
        let text = exported(&[&a_box(17.5)]);
        let import = Reads::Triangles.work().run(|| step_import(&text)).unwrap();
        let body = &import.bodies[0].body;
        assert_eq!((body.is_mesh(), body.is_closed_mesh(), body.triangle_mesh().map(|(_, t)| t.len())), (true, true, Some(4)));
    }

    /// Work on a kernel with no reader refuses the file. One that is only asked for single operations
    /// leaves it to solidcore.
    #[test]
    fn a_kernel_with_no_reader_takes_no_file_from_solidcore() {
        let text = exported(&[&a_box(12.75)]);
        let refused = WorkKernel::only(Arc::new(NoReader)).run(|| step_import(&text)).unwrap_err();
        assert!(matches!(&refused, KernelError::Refused { kernel, .. } if kernel == "no reader"), "{refused:?}");
        assert_eq!(with(Arc::new(NoReader), || step_import(&text)).unwrap().bodies.len(), 1);
    }

    /// The loopback reads what solidcore reads, held as another kernel's: the same bodies, by name, with
    /// each face told by the same face of the file, the same colours, and the same report once solidcore's
    /// checks ended.
    #[cfg(feature = "backend-loopback")]
    #[test]
    fn a_kernels_own_reader_loses_nothing_of_the_file() {
        use solidcraft_kernel_solidcore::loopback::{LoopbackKernel, NAME};
        register_step_importer(BackendId(NAME), Arc::new(LoopbackKernel));
        let loopback = WorkKernel::only(Arc::new(LoopbackKernel));
        let blue = FacePaint { face: 2, color: [0.0, 0.0, 1.0], opacity: 0.5, name: None };
        let paint = Paint { opacity: 0.25, faces: vec![blue], name: None, layer: None };
        let coloured = exported(&[&a_box(18.5).with_color(Some([1.0, 0.0, 0.0])).with_paint(Some(paint))]);
        let files =
            [crate::STEP_PLATE_100_HOLES_PATH, crate::STEP_BLOCK_EDGE_OFF_ITS_FACE_PATH].map(|path| (path, std::fs::read_to_string(path).unwrap()));
        for (path, text) in files.into_iter().chain([("coloured", coloured)]) {
            let here = step_import(&text).unwrap();
            let there = loopback.run(|| step_import(&text)).unwrap();
            let said = |import: &StepImport| {
                let look = |b: &Body| (b.color(), b.paint().cloned(), b.face_sources().map(<[_]>::to_vec));
                let of = |b: &crate::ImportedBody| (b.name.clone(), b.source_item, b.closed, b.file_faces, faces(b), look(&b.body));
                (import.bodies.iter().map(of).collect::<Vec<_>>(), import.tree.clone(), import.warnings.clone(), import.report.issues.clone())
            };
            assert_eq!(said(&there), said(&here), "{path}");
            assert!(!there.bodies.is_empty() && there.bodies.iter().all(|b| b.body.held_body().is_some()), "{path}");
            assert_eq!(there.bodies[0].body.paint().is_some_and(|p| p.faces.len() == 1), path == "coloured", "{path}");
        }
    }
}
