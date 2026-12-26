//! The annotations STEP imports draw, shown on the model (#36564): which are shown, their lines,
//! and where the parts they are on stand now.
//!
//! What is shown is view state: it starts empty, is not part of the design and not an undo step.
//! A file's drawings are read from the STEP text its import keeps, when they are first asked for
//! and once for every copy of the session. The window has a worker read them
//! ([`Session::start_drawn_job`]).
//!
//! A drawing is a picture. It never counts as a tolerance or a datum, and is not exported.

use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use cad_geom::retained_triangle::triangle_unit_normal;
use cad_values::Vec3;
use solidcraft_doc::{Document, Feature, FeatureKind, IDENTITY, Mat, ModelBody, ModelState, apply_point, mat_mul};
use solidcraft_geom::{Aabb3, Mesh};
use solidcraft_kernel::api::record::step::drawing::DrawnPart;
pub use solidcraft_kernel::api::record::step::drawing::{Drawing, Drawings, DrawnLines};
use solidcraft_kernel::{FaceSource, StepNode};

use crate::Session;

/// Most straight pieces and triangles shown at once, over every place of every part.
pub const MAX_SHOWN: usize = 2_000_000;
/// What one drawing at one place counts at least towards [`MAX_SHOWN`].
const LEAST: usize = 16;
/// Deepest nesting of an import's product tree that is followed.
const MAX_DEPTH: usize = 64;

/// The drawings of one import that are shown.
#[derive(Clone, Debug)]
pub struct DrawnShown {
    /// The STEP text they are of: a file read in its place starts with nothing shown.
    of: Weak<str>,
    /// Whether those that `except` does not name are shown.
    all: bool,
    /// Entity numbers.
    except: BTreeSet<u64>,
}

impl DrawnShown {
    /// Whether drawing `item` is shown.
    #[must_use]
    pub fn has(&self, item: u64) -> bool {
        self.all != self.except.contains(&item)
    }
}

/// Whether `kept` is held for `text`, by which one it is, not by what it says.
fn same_text(kept: &Weak<str>, text: &Arc<str>) -> bool {
    std::ptr::addr_eq(kept.as_ptr(), Arc::as_ptr(text))
}

/// What a read of one STEP text gave so far.
#[derive(Clone, Default)]
struct Read {
    /// Whether the text has records that draw annotations at all.
    draws: Option<bool>,
    /// Its drawings, or why the text does not read.
    list: Option<Result<Arc<Drawings>, Arc<str>>>,
    /// The lines of each drawing in `list`.
    lines: Option<Arc<Vec<DrawnLines>>>,
    /// A command asked for `list` where it may not be read: a worker is to.
    asked: bool,
}

/// The drawings read so far, by STEP text, shared by the copies of a session and its worker.
#[derive(Default)]
pub(crate) struct Kept {
    files: Mutex<Vec<(Weak<str>, Read)>>,
    /// How many reads were kept.
    count: AtomicU64,
}

impl Kept {
    fn of(&self, text: &Arc<str>) -> Read {
        let files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        files.iter().find(|(of, _)| same_text(of, text)).map(|(_, read)| read.clone()).unwrap_or_default()
    }

    /// Keeps what `change` writes for `text`, and lets go of texts no design holds any more.
    fn keep(&self, text: &Arc<str>, change: impl FnOnce(&mut Read)) {
        let mut files = self.files.lock().unwrap_or_else(PoisonError::into_inner);
        files.retain(|(of, _)| of.strong_count() > 0);
        match files.iter_mut().find(|(of, _)| same_text(of, text)) {
            Some((_, read)) => change(read),
            None => {
                let mut read = Read::default();
                change(&mut read);
                files.push((Arc::downgrade(text), read));
            }
        }
        self.count.fetch_add(1, Ordering::Release);
    }

    /// Whether `text` draws annotations, by the names of its records.
    fn draws(&self, text: &Arc<str>) -> bool {
        self.of(text).draws.unwrap_or_else(|| {
            let draws = solidcraft_kernel::step_may_draw(text);
            self.keep(text, |read| read.draws = Some(draws));
            draws
        })
    }

    fn list(&self, text: &Arc<str>) -> Result<Arc<Drawings>, Arc<str>> {
        self.of(text).list.unwrap_or_else(|| {
            let list = match solidcraft_kernel::step_read_drawings(text) {
                Ok(list) => Ok(Arc::new(list)),
                Err(e) => Err(e.to_string().into()),
            };
            self.keep(text, |read| read.list = Some(list.clone()));
            list
        })
    }

    fn lines(&self, text: &Arc<str>) -> Arc<Vec<DrawnLines>> {
        self.of(text).lines.unwrap_or_else(|| {
            let (list, lines) = match solidcraft_kernel::step_read_drawn_lines(text) {
                Ok((list, lines)) => (Ok(Arc::new(list)), Arc::new(lines)),
                Err(e) => (Err(e.to_string().into()), Arc::default()),
            };
            self.keep(text, |read| {
                read.list = Some(list);
                read.lines = Some(lines.clone());
            });
            lines
        })
    }
}

/// What is known of the drawings of an import.
#[derive(Clone, Debug)]
pub enum DrawnList {
    /// Not read yet.
    Unread,
    Read(Arc<Drawings>),
    /// The STEP text does not read, and why.
    Failed(Arc<str>),
}

/// One shown drawing at one place.
pub struct DrawnPiece {
    /// The Import feature that keeps the file, and the drawing's entity number in it.
    pub feature: u64,
    pub item: u64,
    lines: Arc<Vec<DrawnLines>>,
    at: usize,
    /// From the coordinates of `lines` to the design's.
    place: Mat,
    /// The box around it in the design.
    bounds: Aabb3,
}

impl DrawnPiece {
    /// Point `p` of its lines where it is shown.
    fn placed(&self, p: [f64; 3]) -> Vec3 {
        apply_point(&self.place, Vec3::from(p))
    }

    /// Its straight pieces of line.
    pub fn segments(&self) -> impl Iterator<Item = [Vec3; 2]> + '_ {
        self.lines.get(self.at).into_iter().flat_map(DrawnLines::segments).map(|ends| ends.map(|p| self.placed(p)))
    }

    /// Its filled triangles.
    pub fn triangles(&self) -> impl Iterator<Item = [Vec3; 3]> + '_ {
        self.lines.get(self.at).into_iter().flat_map(DrawnLines::corners).map(|corners| corners.map(|p| self.placed(p)))
    }

    /// Adds its filled triangles to `mesh`.
    pub(crate) fn add_triangles(&self, mesh: &mut Mesh) {
        for corners in self.triangles() {
            let Ok(at) = u32::try_from(mesh.positions.len()) else { return };
            let Some(normal) = triangle_unit_normal(corners) else { continue };
            mesh.positions.extend(corners);
            mesh.normals.extend([normal; 3]);
            mesh.push_triangle([at, at + 1, at + 2], 0);
        }
    }
}

/// The drawings to show now.
#[derive(Default)]
pub struct DrawnView {
    pub pieces: Vec<DrawnPiece>,
    /// Some more are left out: they would pass [`MAX_SHOWN`].
    pub cut: bool,
}

impl DrawnView {
    /// The box around all of them.
    #[must_use]
    pub fn bounds(&self) -> Aabb3 {
        self.pieces.iter().fold(Aabb3::EMPTY, |all, piece| all.union(&piece.bounds))
    }
}

/// What a worker reads next ([`Session::drawn_wanted`]).
#[derive(Clone)]
enum Wanted {
    Draws(Arc<str>),
    List(Arc<str>),
    Lines(Arc<str>),
}

/// A worker reading drawings ([`Session::start_drawn_job`]).
#[derive(Debug)]
pub struct DrawnJob {
    finished: Arc<AtomicBool>,
    stopped: Arc<AtomicBool>,
}

/// Reads `wanted` one after the other, until `stopped`.
fn read(wanted: Vec<Wanted>, kept: &Kept, stopped: &AtomicBool) {
    for text in wanted {
        if stopped.load(Ordering::Acquire) {
            return;
        }
        let read = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match &text {
            Wanted::Draws(text) => {
                kept.draws(text);
            }
            Wanted::List(text) => drop(kept.list(text)),
            Wanted::Lines(text) => drop(kept.lines(text)),
        }));
        if read.is_err() {
            // Kept as unreadable, so that it is not read again and again.
            let (Wanted::Draws(text) | Wanted::List(text) | Wanted::Lines(text)) = &text;
            kept.keep(text, |read| {
                let failed = Some(Err("STEP drawings: internal error".into()));
                *read = Read { draws: Some(false), list: failed, lines: Some(Arc::default()), asked: false };
            });
        }
    }
}

impl DrawnJob {
    #[cfg(not(target_arch = "wasm32"))]
    fn start(wanted: Vec<Wanted>, kept: Arc<Kept>) -> Option<DrawnJob> {
        let job = DrawnJob { finished: Arc::default(), stopped: Arc::default() };
        let (finished, stopped) = (job.finished.clone(), job.stopped.clone());
        let work = move || {
            read(wanted, &kept, &stopped);
            finished.store(true, Ordering::Release);
        };
        std::thread::Builder::new().name("step-drawings".into()).spawn(work).ok().map(|_| job)
    }

    /// The browser has no thread to read on.
    #[cfg(target_arch = "wasm32")]
    fn start(wanted: Vec<Wanted>, kept: Arc<Kept>) -> Option<DrawnJob> {
        read(wanted, &kept, &AtomicBool::new(false));
        None
    }

    /// Starts on no further file. The one being read cannot be cut short; what it gives is kept.
    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
    }

    #[must_use]
    pub fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }
}

/// The STEP text an import keeps; `None` for any other feature, and for an import of another
/// format.
pub(crate) fn step_text(feature: &Feature) -> Option<&Arc<str>> {
    match &feature.kind {
        FeatureKind::Import { step, .. } if !step.is_empty() => Some(step),
        _ => None,
    }
}

impl Session {
    fn step_of(&self, feature: u64) -> Option<&Arc<str>> {
        self.doc.feature(feature).and_then(step_text)
    }

    /// Whether work may be done here: the window leaves it to a worker.
    fn reads_drawings_here(&self) -> bool {
        cfg!(target_arch = "wasm32") || !crate::on_window_thread()
    }

    /// The Import features whose STEP files draw annotations, as far as is known yet, each with
    /// its component.
    #[must_use]
    pub fn drawn_imports(&self) -> Vec<(u64, u64)> {
        let imports = self.doc.features.iter().filter(|f| !f.suppressed);
        let draws = |text: &Arc<str>| if self.reads_drawings_here() { self.drawn.draws(text) } else { self.drawn.of(text).draws == Some(true) };
        imports.filter(|f| step_text(f).is_some_and(draws)).map(|f| (f.component, f.id)).collect()
    }

    /// The drawings of import `feature`; read here when they are not yet, but not on the window's
    /// thread.
    #[must_use]
    pub fn drawn_list(&self, feature: u64) -> DrawnList {
        if let Some(text) = self.step_of(feature).filter(|_| self.reads_drawings_here()) {
            let _ = self.drawn.list(text);
        }
        self.drawn_known(feature)
    }

    /// Has the window's worker read the drawings of import `feature`.
    pub(crate) fn ask_for_drawn_list(&self, feature: u64) {
        if let Some(text) = self.step_of(feature) {
            self.ask_for(text, true);
        }
    }

    fn ask_for(&self, text: &Arc<str>, asked: bool) {
        let read = self.drawn.of(text);
        if read.list.is_none() && read.asked != asked {
            self.drawn.keep(text, |read| read.asked = asked);
        }
    }

    /// What is known of the drawings of import `feature`; never read here.
    #[must_use]
    pub fn drawn_known(&self, feature: u64) -> DrawnList {
        let Some(text) = self.step_of(feature) else { return DrawnList::Failed("not a STEP import".into()) };
        match self.drawn.of(text).list {
            None => DrawnList::Unread,
            Some(Ok(list)) => DrawnList::Read(list),
            Some(Err(why)) => DrawnList::Failed(why),
        }
    }

    fn shown_of(&self, feature: u64, text: &Arc<str>) -> Option<&DrawnShown> {
        self.drawn_shown.get(&feature).filter(|shown| same_text(&shown.of, text))
    }

    /// Which drawings of import `feature` are shown; `None`: none.
    #[must_use]
    pub fn drawn_state(&self, feature: u64) -> Option<&DrawnShown> {
        self.shown_of(feature, self.step_of(feature)?)
    }

    /// Whether drawing `item` of import `feature` is shown.
    #[must_use]
    pub fn drawn_shown(&self, feature: u64, item: u64) -> bool {
        self.drawn_state(feature).is_some_and(|shown| shown.has(item))
    }

    /// Whether the view shows any drawing of an import: none while a sketch is edited, when they
    /// are out of the way as the design's own annotations are.
    #[must_use]
    pub fn drawings_shown(&self) -> bool {
        !self.drawn_shown.is_empty() && self.active_sketch.is_none()
    }

    /// Waits for no drawings any more: those shown and not read yet ([`Session::drawn_waiting`])
    /// are hidden, and no list a command asked for is read.
    pub fn stop_waiting_for_drawings(&mut self) {
        for feature in self.drawn_waiting() {
            self.drawn_shown.remove(&feature);
        }
        self.doc.features.iter().filter_map(step_text).for_each(|text| self.ask_for(text, false));
    }

    /// Shows or hides the drawings `items` of import `feature`; `None`: all of them.
    pub(crate) fn show_drawn(&mut self, feature: u64, items: Option<&[u64]>, visible: bool) {
        let Some(text) = self.step_of(feature) else { return };
        let mut shown = match self.shown_of(feature, text) {
            Some(shown) if items.is_some() => shown.clone(),
            _ => DrawnShown { of: Arc::downgrade(text), all: items.is_none() && visible, except: BTreeSet::new() },
        };
        for item in items.unwrap_or_default() {
            if visible == shown.all {
                shown.except.remove(item)
            } else {
                shown.except.insert(*item)
            };
        }
        if shown.all || !shown.except.is_empty() {
            self.drawn_shown.insert(feature, shown);
        } else {
            self.drawn_shown.remove(&feature);
        }
    }

    /// How much has been read so far: it changes with every STEP text looked at.
    #[must_use]
    pub fn drawn_reads(&self) -> u64 {
        self.drawn.count.load(Ordering::Acquire)
    }

    /// What decides which drawings the view shows, besides the design and its placements. 0: none.
    #[must_use]
    pub fn drawn_key(&self) -> u64 {
        if self.drawn_shown.is_empty() {
            return 0;
        }
        let mut h = DefaultHasher::new();
        self.drawn_reads().hash(&mut h);
        for (feature, shown) in &self.drawn_shown {
            (feature, shown.all, &shown.except).hash(&mut h);
        }
        h.finish() | 1
    }

    /// What is to be read: whether a new import draws anything, the drawings of the imports
    /// `listed` and of those a command asked for, and the lines of those that are shown.
    fn drawn_wanted(&self, listed: &BTreeSet<u64>) -> Vec<Wanted> {
        let mut wanted = Vec::new();
        for feature in &self.doc.features {
            let Some(text) = step_text(feature) else { continue };
            let read = self.drawn.of(text);
            if read.draws.is_none() {
                wanted.push(Wanted::Draws(text.clone()));
            }
            if read.lines.is_none() && self.shown_of(feature.id, text).is_some() {
                wanted.push(Wanted::Lines(text.clone()));
            } else if read.list.is_none() && (read.asked || listed.contains(&feature.id)) {
                wanted.push(Wanted::List(text.clone()));
            }
        }
        wanted
    }

    /// The imports with shown drawings whose lines are not read yet.
    #[must_use]
    pub fn drawn_waiting(&self) -> Vec<u64> {
        let unread = |id: &u64| self.step_of(*id).is_some_and(|text| self.shown_of(*id, text).is_some() && self.drawn.of(text).lines.is_none());
        self.drawn_shown.keys().copied().filter(unread).collect()
    }

    /// Starts a worker on the drawings that are wanted and not read yet: those of the imports
    /// `listed`, and those shown. `None` when there are none, and in the browser, which has no
    /// thread to read on: they are read here.
    #[must_use]
    pub fn start_drawn_job(&self, listed: &BTreeSet<u64>) -> Option<DrawnJob> {
        let wanted = self.drawn_wanted(listed);
        if wanted.is_empty() { None } else { DrawnJob::start(wanted, self.drawn.clone()) }
    }

    /// The shown drawings, each at every shown place of its part. None of a file whose lines are
    /// not read yet, on the window's thread; elsewhere they are read here.
    #[must_use]
    pub fn drawn_view(&self) -> DrawnView {
        if self.drawn_shown.is_empty() {
            return DrawnView::default();
        }
        self.world_state().map_or_else(|_| DrawnView::default(), |world| self.drawn_view_in(&world))
    }

    /// [`Session::drawn_view`] with the bodies where `world` has them.
    #[must_use]
    pub fn drawn_view_in(&self, world: &ModelState) -> DrawnView {
        let mut view = DrawnView::default();
        if self.drawn_shown.is_empty() {
            return view;
        }
        let state = self.model.state();
        let mut left = MAX_SHOWN;
        for &id in self.drawn_shown.keys() {
            let feature = self.doc.feature(id).filter(|f| !f.suppressed && !self.folder_hidden(&format!("c{}/annotations", f.component)));
            let Some((feature, text)) = feature.and_then(|f| Some((f, step_text(f)?))) else { continue };
            let Some(shown) = self.shown_of(id, text) else { continue };
            let lines = if self.reads_drawings_here() { Some(self.drawn.lines(text)) } else { self.drawn.of(text).lines };
            let (Some(lines), Some(Ok(list))) = (lines, self.drawn.of(text).list) else { continue };
            let places = Places::new(self, feature, &list, &state, world);
            for (at, drawing) in list.drawings.iter().enumerate().filter(|(_, d)| shown.has(d.item)) {
                let size = lines.get(at).map_or(0, DrawnLines::pieces);
                let Some(drawn) = drawing.drawn.as_ref().filter(|_| size > 0) else { continue };
                let own = Aabb3 { min: Vec3::from(drawn.min), max: Vec3::from(drawn.max) };
                for place in places.of(drawing) {
                    let Some(rest) = left.checked_sub(size.max(LEAST)) else {
                        view.cut = true;
                        return view;
                    };
                    left = rest;
                    let bounds = own.image_bounds(|p| apply_point(&place, p));
                    view.pieces.push(DrawnPiece { feature: id, item: drawing.item, lines: lines.clone(), at, place, bounds });
                }
            }
        }
        view
    }

    /// The faces drawing `item` of import `feature` points to, on every shown place of their
    /// bodies: the body's name in the view and the face's number.
    #[must_use]
    pub fn drawn_faces(&self, feature: u64, item: u64) -> Vec<(String, usize)> {
        self.world_state().map_or_else(|_| Vec::new(), |world| self.drawn_faces_in(feature, item, &world))
    }

    /// [`Session::drawn_faces`] with the bodies of `world`.
    #[must_use]
    pub fn drawn_faces_in(&self, feature: u64, item: u64, world: &ModelState) -> Vec<(String, usize)> {
        let Some(Ok(list)) = self.step_of(feature).and_then(|text| self.drawn.of(text).list) else { return Vec::new() };
        let Some(drawing) = list.drawings.iter().find(|d| d.item == item && !d.faces.is_empty()) else { return Vec::new() };
        let own: HashMap<String, Vec<usize>> = self
            .model
            .state()
            .bodies
            .iter()
            .filter_map(|body| {
                let faces: Vec<usize> = imported_faces(body, feature).filter(|(_, face)| drawing.faces.contains(face)).map(|(at, _)| at).collect();
                (!faces.is_empty()).then(|| (body.name.clone(), faces))
            })
            .collect();
        let shown = world.bodies.iter().filter(|body| self.body_visible(&body.name));
        shown.flat_map(|body| own.get(body.definition_name()).into_iter().flatten().map(|at| (body.name.clone(), *at))).collect()
    }
}

/// The faces of `body` that import `feature` brought in: their number, and in the file.
fn imported_faces(body: &ModelBody, feature: u64) -> impl Iterator<Item = (usize, u64)> + '_ {
    body.body.face_sources().unwrap_or(&[]).iter().enumerate().filter_map(move |(at, source)| match source {
        Some(FaceSource::Imported { face, producer: Some(producer), .. }) if *producer == feature => Some((at, *face)),
        _ => None,
    })
}

/// A product of the file's tree, and where the file places it.
struct Product<'a> {
    node: &'a StepNode,
    /// From its axes to the file's.
    world: Mat,
}

/// Every product of `tree` with its place, the first parts first.
fn products(tree: &[StepNode]) -> Vec<Product<'_>> {
    let mut out = Vec::new();
    let mut queue: Vec<(&StepNode, Mat, usize)> = tree.iter().rev().map(|n| (n, IDENTITY, 0)).collect();
    while let Some((node, parent, depth)) = queue.pop() {
        let world = mat_mul(&parent, &node.transform);
        if depth < MAX_DEPTH {
            queue.extend(node.children.iter().rev().map(|n| (n, world, depth + 1)));
        }
        out.push(Product { node, world });
    }
    out
}

/// Bodies the import built from one solid of the file, by name; several where a later feature
/// split it, none where nothing of it is left.
struct Built<'a> {
    /// The product of the file it is in, by its place in [`products`].
    product: usize,
    /// The solid's entity number, when it is known.
    item: Option<u64>,
    bodies: Vec<&'a str>,
}

/// The solid of the file `body` was made from by import `feature`, where its faces say it.
fn solid_of(body: &ModelBody, feature: u64) -> Option<u64> {
    body.body.face_sources()?.iter().find_map(|source| match source {
        Some(FaceSource::Imported { item, producer: Some(producer), .. }) if *producer == feature => Some(*item),
        _ => None,
    })
}

/// The pieces Split Body cut off the bodies of import `feature`, each with the body it was cut off.
/// That body stays the import's; a piece is the split's.
fn pieces<'a>(doc: &'a Document, state: &'a ModelState, feature: u64) -> Vec<(&'a str, &'a ModelBody)> {
    let splits: HashMap<u64, &str> = doc
        .features
        .iter()
        .filter_map(|f| match &f.kind {
            FeatureKind::Split { body, .. } => Some((f.id, &**body)),
            _ => None,
        })
        .collect();
    if splits.is_empty() {
        return Vec::new();
    }
    let cut = state.bodies.iter().filter_map(|b| Some((*splits.get(&b.feature)?, b)));
    cut.filter(|(_, b)| solid_of(b, feature).is_some()).collect()
}

/// What `feature`, an import with the product tree `products`, built, as `own`, its bodies, and
/// `pieces`, those cut off them, are now.
fn built<'a>(feature: &Feature, products: &[Product<'_>], own: &[&'a ModelBody], pieces: &[(&str, &'a ModelBody)]) -> Vec<Built<'a>> {
    let mut built = built_from(feature, products, own, pieces);
    for (cut_off, piece) in pieces {
        let solid = solid_of(piece, feature.id);
        // The body it was cut off may be gone: then by the solid, where one place alone has it.
        let mut same = built.iter().enumerate().filter(|(_, b)| b.item == solid).map(|(at, _)| at);
        let alone = same.next().filter(|_| same.next().is_none());
        let at = built.iter().position(|b| b.bodies.contains(cut_off)).or(alone);
        if let Some(b) = at.and_then(|at| built.get_mut(at)) {
            b.bodies.push(piece.name.as_str());
        }
    }
    built
}

/// [`built`], without the pieces.
fn built_from<'a>(feature: &Feature, products: &[Product<'_>], own: &[&'a ModelBody], pieces: &[(&str, &'a ModelBody)]) -> Vec<Built<'a>> {
    let FeatureKind::Import { skip, body_index, .. } = &feature.kind else { return Vec::new() };
    // (the body's place in the file, product, solid), without the later places of a repeated part.
    let mut from: Vec<(usize, usize, Option<u64>)> = Vec::new();
    for (at, product) in products.iter().enumerate() {
        // An import of one body keeps that one in its tree, under a number of its own, and the
        // solids of all.
        let left = |index: &usize| body_index.is_some() || skip.binary_search(&(*index as u64)).is_err();
        let items = Some(&product.node.items).filter(|items| items.len() == product.node.bodies.len());
        let item = |n: usize| items.and_then(|items| items.get(n)).copied();
        from.extend(product.node.bodies.iter().enumerate().filter(|(_, k)| left(k)).map(|(n, k)| (*k, at, item(n))));
    }
    from.sort_unstable();
    // Whatever is left of the only body says which solid it was.
    if let [(_, _, item @ None)] = from.as_mut_slice() {
        *item = own.iter().chain(pieces.iter().map(|(_, b)| b)).find_map(|b| solid_of(b, feature.id));
    }
    let solids: Vec<Option<u64>> = own.iter().map(|b| solid_of(b, feature.id)).collect();
    // Bodies are built in the file's order. That holds as long as each one that says its solid
    // agrees.
    let agrees = |(a, b): (&Option<u64>, &(usize, usize, Option<u64>))| a.is_none() || b.2.is_none() || *a == b.2;
    if own.len() == from.len() && solids.iter().zip(&from).all(agrees) {
        let each = own.iter().zip(solids).zip(from);
        return each.map(|((body, solid), (_, product, item))| Built { product, item: item.or(solid), bodies: vec![body.name.as_str()] }).collect();
    }
    // Later features took some away or split them: by the solid alone, where the import built it
    // once.
    let times = |item: Option<u64>| from.iter().filter(|(_, _, i)| *i == item).count();
    let once = from.iter().filter(|(_, _, item)| item.is_some() && times(*item) == 1);
    once.map(|(_, product, item)| {
        let bodies = own.iter().zip(&solids).filter(|(_, solid)| *solid == item).map(|(b, _)| b.name.as_str()).collect();
        Built { product: *product, item: *item, bodies }
    })
    .collect()
}

/// One place of the file that has a part's bodies.
struct Place<'a> {
    /// From the part's axes to those the import built its bodies in.
    world: Mat,
    bodies: Vec<&'a str>,
}

/// Where the drawings on one of [`Drawings::parts`] stand.
enum Stand<'a> {
    /// With the bodies of the part, where the file has it: each place once, however often the
    /// design places what was built there.
    Bodies(Vec<Place<'a>>),
    /// In the axes of the file, on no part by itself: beside the body a drawing points to, else
    /// where the design places the import.
    File,
}

/// Where the drawings of one import stand.
struct Places<'a> {
    parts: Vec<Stand<'a>>,
    /// Every place that has bodies.
    all: Vec<Place<'a>>,
    /// From the axes of the file to each place of the import's component, and whether it is shown.
    file: Vec<(Mat, bool)>,
    /// Face of the file → the body that has it.
    faces: HashMap<u64, &'a str>,
    /// Body → its places in the design, and whether each is shown.
    placed: HashMap<&'a str, Vec<(&'a ModelBody, bool)>>,
}

impl<'a> Places<'a> {
    fn new(s: &'a Session, feature: &'a Feature, list: &Drawings, state: &'a ModelState, world: &'a ModelState) -> Places<'a> {
        let own: Vec<&ModelBody> = state.bodies.iter().filter(|b| b.feature == feature.id).collect();
        let pieces = pieces(&s.doc, state, feature.id);
        let tree = match &feature.kind {
            FeatureKind::Import { components, .. } => products(components),
            _ => Vec::new(),
        };
        let built = built(feature, &tree, &own, &pieces);
        let gather = |wanted: &dyn Fn(&Built<'a>) -> bool| -> Vec<Place<'a>> {
            let mut by_product: BTreeMap<usize, Vec<&'a str>> = BTreeMap::new();
            for b in built.iter().filter(|b| wanted(b)) {
                by_product.entry(b.product).or_default().extend(&b.bodies);
            }
            by_product.into_iter().filter_map(|(at, bodies)| tree.get(at).map(|p| Place { world: p.world, bodies })).collect()
        };
        let stand = |part: &DrawnPart| {
            let solids: HashSet<u64> = part.solids.iter().copied().collect();
            let places = gather(&|b| b.item.is_some_and(|item| solids.contains(&item)));
            if places.is_empty() && part.is_root { Stand::File } else { Stand::Bodies(places) }
        };
        let parts: Vec<Stand<'_>> = list.parts.iter().map(stand).collect();
        let (mut all, mut file) = (Vec::new(), Vec::new());
        if parts.iter().any(|p| matches!(p, Stand::File)) {
            all = gather(&|b| !b.bodies.is_empty());
            let mut moves = s.pending_moves.clone();
            moves.extend(s.drag_moves());
            let placed = s.placed_document().placements_moved(&moves).into_iter().filter(|(c, _, _)| *c == feature.component);
            file.extend(placed.map(|(_, path, place)| (place, s.occurrence_visible(&path))));
        }
        let wanted: HashSet<u64> = list.drawings.iter().flat_map(|d| d.faces.iter().copied()).collect();
        let bodies = || own.iter().copied().chain(pieces.iter().map(|(_, piece)| *piece));
        let mut faces: HashMap<u64, &str> = HashMap::new();
        for body in bodies() {
            for (_, face) in imported_faces(body, feature.id).filter(|(_, face)| wanted.contains(face)) {
                faces.entry(face).or_insert(body.name.as_str());
            }
        }
        let names: HashSet<&str> = bodies().map(|b| b.name.as_str()).collect();
        let mut placed: HashMap<&str, Vec<(&ModelBody, bool)>> = HashMap::new();
        for body in &world.bodies {
            if let Some(name) = names.get(body.definition_name()) {
                placed.entry(*name).or_default().push((body, s.body_visible(&body.name)));
            }
        }
        Places { parts, all, file, faces, placed }
    }

    /// From the axes of the part `drawing` is on to each of its shown places. On a part of several
    /// bodies it goes with the one it points to.
    fn of(&self, drawing: &Drawing) -> Vec<Mat> {
        let linked = drawing.faces.iter().find_map(|face| self.faces.get(face).copied());
        match drawing.part.and_then(|at| self.parts.get(at)) {
            None => Vec::new(),
            Some(Stand::Bodies(places)) => places.iter().flat_map(|place| self.at(place, linked)).collect(),
            Some(Stand::File) => {
                let place = match (linked, self.all.as_slice()) {
                    (_, [only]) => Some(only),
                    (linked, all) => all.iter().find(|p| linked.is_some_and(|name| p.bodies.contains(&name))),
                };
                match place {
                    Some(place) => self.beside(place, linked),
                    None => self.file.iter().filter(|(_, shown)| *shown).map(|(at, _)| *at).collect(),
                }
            }
        }
    }

    /// The places of body `linked` of `place`, or of its first shown body where that one is not
    /// there or not shown.
    fn body(&self, place: &Place<'_>, linked: Option<&str>) -> &[(&'a ModelBody, bool)] {
        let linked = linked.filter(|name| place.bodies.contains(name));
        let mut bodies = linked.into_iter().chain(place.bodies.iter().copied()).filter_map(|name| self.placed.get(name));
        bodies.find(|places| places.iter().any(|(_, shown)| *shown)).map_or(&[], Vec::as_slice)
    }

    /// From the part's axes at `place` to each shown place of its body `linked`.
    fn at(&self, place: &Place<'_>, linked: Option<&str>) -> Vec<Mat> {
        let shown = self.body(place, linked).iter().filter(|(_, shown)| *shown);
        shown.map(|(body, _)| mat_mul(&body.support_frame(), &place.world)).collect()
    }

    /// From the axes of the file to where its drawing stands beside body `linked` of `place`: once
    /// for each place of the import. Of a part the file has several times that is where the import
    /// built it, unless it is hidden there.
    fn beside(&self, place: &Place<'_>, linked: Option<&str>) -> Vec<Mat> {
        let places = self.body(place, linked);
        if places.len() <= self.file.len() {
            return places.iter().filter(|(_, shown)| *shown).map(|(body, _)| body.support_frame()).collect();
        }
        let shown = |(at, shown): &&(Mat, bool)| {
            let here = places.iter().find(|(body, _)| crate::cmd::same_place(&body.support_frame(), at));
            here.map_or(*shown, |(_, shown)| *shown)
        };
        self.file.iter().filter(shown).map(|(at, _)| *at).collect()
    }
}

/// Why the view cannot show a drawing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotShown {
    /// The file gives a place for it and no drawing.
    PlaceOnly,
    /// The file has several parts it could be on and does not say which.
    NoPart,
}

/// Why the view cannot show `drawing` of `list`; `None` when it can.
#[must_use]
pub fn not_shown(list: &Drawings, drawing: &Drawing) -> Option<NotShown> {
    if drawing.drawn.is_none() {
        return Some(NotShown::PlaceOnly);
    }
    // A placed part without solids is a sub-assembly: nothing in the design says where it is.
    let part = drawing.part.and_then(|at| list.parts.get(at)).filter(|p| p.is_root || !p.solids.is_empty());
    if part.is_none() { Some(NotShown::NoPart) } else { None }
}
