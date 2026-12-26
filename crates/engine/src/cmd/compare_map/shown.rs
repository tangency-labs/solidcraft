//! What the view draws Compare Bodies' colours on: the first body's mesh with the distance
//! measured at each of its points, kept while the two bodies stand as they were measured, and the
//! worker that measures beside the desktop app's window. The triangles carry colours alone: the
//! numbers are measured without them ([`super::measure`]).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use solidcraft_doc::progress::Progress;
use solidcraft_doc::{Document, ModelBody};
use solidcraft_geom::Mesh;
use solidcraft_kernel::{MeshTolerance, query::Query};
use solidcraft_viewport::NOT_COMPARED;

use super::{COMMAND, MapAsked};
use crate::params::bad;
use crate::schema::compare_map::MeasuredMap;
use crate::{EngineError, Result, Session, SurfaceAnalysis};

/// The most points the colours are drawn from: a mesh finer than this is drawn from the display
/// mesh, and a display mesh with more is left uncoloured.
const MAX_SHOWN: usize = 60_000;
/// How closely the mesh follows the body, and how long an edge of a flat triangle may be, as
/// shares of the body's size: about fifty steps of colour across a face, however few triangles its
/// shape needs.
const CHORD: f64 = 1.0 / 20_000.0;
const FLAT_EDGE: f64 = 1.0 / 64.0;
/// The most measurements kept: those of the last few settings a person goes back to.
const KEPT: usize = 4;

/// A map as it was measured and is drawn.
#[derive(Debug)]
pub struct ShownDistances {
    /// What was measured.
    pub asked: Arc<MapAsked>,
    /// The numbers.
    pub measured: MeasuredMap,
    /// The first body's mesh the colours are drawn on; `None` for a body with too many points to
    /// colour.
    pub mesh: Option<Arc<Mesh>>,
    /// The distance at each of the mesh's positions, in order, as the viewport colours by;
    /// [`NOT_COMPARED`] where nothing is opposite.
    pub values: Arc<Vec<f32>>,
}

/// A body's exact geometry where it stands.
#[derive(Clone)]
enum Stands {
    /// [`ModelBody::geometry_key`].
    Keyed(u64),
    /// A body without a key: its display mesh, another one once it changes or moves.
    Meshed(Weak<Mesh>),
}

impl Stands {
    fn of(body: &ModelBody) -> Stands {
        body.geometry_key().map_or_else(|| Stands::Meshed(Arc::downgrade(&body.mesh())), Stands::Keyed)
    }

    fn same(&self, other: &Stands) -> bool {
        match (self, other) {
            (Stands::Keyed(a), Stands::Keyed(b)) => a == b,
            (Stands::Meshed(a), Stands::Meshed(b)) => a.ptr_eq(b),
            _ => false,
        }
    }

    /// Whether a body may still stand so.
    fn lives(&self) -> bool {
        match self {
            Stands::Keyed(_) => true,
            Stands::Meshed(mesh) => mesh.strong_count() > 0,
        }
    }
}

/// What a measurement is of: the settings, and the two bodies as they stood, whatever they are
/// called: a renamed body keeps its colours.
#[derive(Clone)]
struct Key {
    asked: Arc<MapAsked>,
    bodies: [Stands; 2],
}

impl Key {
    fn of(asked: Arc<MapAsked>, a: &ModelBody, b: &ModelBody) -> Key {
        Key { asked, bodies: [a, b].map(Stands::of) }
    }

    fn same(&self, other: &Key) -> bool {
        self.asked.measures_like(&other.asked) && self.bodies.iter().zip(&other.bodies).all(|(a, b)| a.same(b))
    }
}

/// How a measurement stands.
#[derive(Clone)]
enum State {
    /// Someone is on it.
    Measuring,
    Done(Arc<ShownDistances>),
    /// The kernel refused it with this message: not tried again until asked for.
    Failed(String),
}

/// A map as a view asked for it. Another view of the design keeps its own.
#[derive(Clone, Debug)]
pub(crate) struct DistanceAsk {
    what: Arc<MapAsked>,
    /// The bodies `a` and `b` by the names of their definitions and the placements they are in,
    /// which find them again when they are renamed while another view is shown.
    placed: [(String, Vec<u64>); 2],
    /// Stopped by hand (Esc): nothing measures it until it is asked for again, whatever changes
    /// meanwhile. The copies of it share the stop.
    stopped: Arc<AtomicBool>,
}

impl DistanceAsk {
    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    /// The same map of the bodies named `a` and `b`.
    fn named(&self, [a, b]: [String; 2]) -> DistanceAsk {
        if self.what.a == a && self.what.b == b {
            return self.clone();
        }
        DistanceAsk { what: Arc::new(MapAsked { a, b, ..(*self.what).clone() }), ..self.clone() }
    }

    /// The bodies' names, `a` first.
    fn bodies(&self) -> [&String; 2] {
        [&self.what.a, &self.what.b]
    }
}

impl PartialEq for DistanceAsk {
    fn eq(&self, other: &DistanceAsk) -> bool {
        self.what == other.what && self.placed == other.placed && self.stopped() == other.stopped()
    }
}

/// The map a session shows and the measurements it kept. A copy shares the measurements.
#[derive(Clone, Default)]
pub struct DistanceView {
    ask: Option<DistanceAsk>,
    kept: Arc<Mutex<Vec<(Key, State)>>>,
    /// How many times a measurement was kept.
    generation: Arc<AtomicU64>,
}

impl DistanceView {
    /// Show `ask`, or no map.
    pub(crate) fn show(&mut self, ask: Option<DistanceAsk>) {
        self.ask = ask;
    }

    /// The map shown, or shown last.
    pub(crate) fn ask(&self) -> Option<&DistanceAsk> {
        self.ask.as_ref()
    }

    /// The names of the bodies compared.
    pub(crate) fn bodies(&self) -> impl Iterator<Item = &String> {
        self.ask.iter().flat_map(DistanceAsk::bodies)
    }

    /// The bodies follow the renames of their definitions, and are now called what `names` says
    /// of those placed.
    pub(crate) fn rename(&mut self, definitions: &BTreeMap<String, String>, names: &BTreeMap<String, String>) {
        let Some(ask) = &mut self.ask else { return };
        for (definition, _) in &mut ask.placed {
            if let Some(new) = definitions.get(definition) {
                definition.clone_from(new);
            }
        }
        *ask = ask.named(ask.bodies().map(|name| names.get(name).unwrap_or(name).clone()));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(Key, State)>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Put `state` in place of what is kept for `key`; `None` forgets it.
    fn put(&self, key: &Key, state: Option<State>) {
        let mut kept = self.lock();
        kept.retain(|(k, _)| !k.same(key) && k.bodies.iter().all(Stands::lives));
        if let Some(state) = state {
            if kept.len() >= KEPT {
                kept.remove(0);
            }
            kept.push((key.clone(), state));
        }
        drop(kept);
        self.generation.fetch_add(1, Ordering::Release);
    }

    /// How the measurement of `key` stands, if there is one.
    fn state(&self, key: &Key) -> Option<State> {
        self.lock().iter().find(|(k, _)| k.same(key)).map(|(_, state)| state.clone())
    }

    /// What was measured for `key`, if it is kept.
    fn done(&self, key: &Key) -> Option<Arc<ShownDistances>> {
        match self.state(key)? {
            State::Done(shown) => Some(shown),
            State::Measuring | State::Failed(_) => None,
        }
    }

    /// Take the measuring of `key` on: `false` when it is measured, being measured or refused.
    fn take_on(&self, key: &Key) -> bool {
        if self.state(key).is_some() {
            return false;
        }
        self.put(key, Some(State::Measuring));
        true
    }

    /// Measure `a` against `b` for `key`, taken on before, and keep it. A stop is forgotten, so
    /// that whoever still shows it measures it.
    fn measure(&self, key: &Key, a: &ModelBody, b: &ModelBody) -> Result<Arc<ShownDistances>> {
        let work = || Ok(measure_shown(a, b, key.asked.clone()));
        let made = solidcraft_kernel::guard(COMMAND, work).map_err(EngineError::from).flatten().map(Arc::new);
        match &made {
            Ok(shown) => self.put(key, Some(State::Done(shown.clone()))),
            // Another thread may have measured it meanwhile: that stays.
            Err(EngineError::Cancelled(_)) if self.done(key).is_some() => {}
            Err(EngineError::Cancelled(_)) => self.put(key, None),
            Err(e) => self.put(key, Some(State::Failed(e.to_string()))),
        }
        made
    }
}

/// The mesh of `a` the colours are drawn on: about even in how far its points are apart, on flat
/// faces too, so that a face of two triangles shows what lies between its corners. `None` when
/// even the display mesh has too many points.
fn colour_mesh(a: &ModelBody) -> Option<Arc<Mesh>> {
    let size = a.body.size();
    let fine = a.body.mesh(&MeshTolerance::chord(size * CHORD)).ok().filter(|m| !m.positions.is_empty() && m.positions.len() <= MAX_SHOWN);
    let mesh = fine.map_or_else(|| a.mesh(), Arc::new);
    if mesh.positions.len() > MAX_SHOWN {
        return None;
    }
    Some(Query::of(&a.body).subdivide_flat_edges(&mesh, size * FLAT_EDGE, MAX_SHOWN).map_or(mesh, Arc::new))
}

fn measure_shown(a: &ModelBody, b: &ModelBody, asked: Arc<MapAsked>) -> Result<ShownDistances> {
    let mesh = colour_mesh(a);
    let points = mesh.as_ref().map_or(&[][..], |m| m.positions.as_slice());
    let (measured, at) = super::measure(a, b, &asked, points)?;
    let values = at.into_iter().map(|d| d.map_or(NOT_COMPARED, |d| d as f32)).collect();
    Ok(ShownDistances { asked, measured, mesh, values: Arc::new(values) })
}

impl Session {
    /// What the map on now measures; `None` while none is on.
    #[must_use]
    pub fn distances_asked(&self) -> Option<&MapAsked> {
        self.distances_ask().map(|ask| &*ask.what)
    }

    /// The map on now.
    pub(crate) fn distances_ask(&self) -> Option<&DistanceAsk> {
        matches!(self.analysis, Some(SurfaceAnalysis::Distance { .. })).then_some(self.distances.ask()).flatten()
    }

    /// Ask for the map of `asked`, whose bodies are there: one the kernel refused is tried again.
    pub(super) fn ask_distances(&self, asked: MapAsked) -> DistanceAsk {
        self.distances.lock().retain(|(k, state)| !(matches!(state, State::Failed(_)) && k.asked.measures_like(&asked)));
        let names = self.placed_body_names();
        let placed = [&asked.a, &asked.b].map(|body| {
            // A name that is no placement's is the definition's own.
            names.iter().find(|(_, name)| *name == body).map_or_else(|| (body.clone(), Vec::new()), |(at, _)| at.clone())
        });
        DistanceAsk { what: Arc::new(asked), placed, stopped: Arc::default() }
    }

    /// `ask`, made when the design was `then`, of the same bodies under their names now.
    pub(crate) fn distances_since(&self, mut ask: DistanceAsk, then: &Arc<Document>) -> DistanceAsk {
        if Arc::ptr_eq(then, &self.doc) {
            return ask;
        }
        let renames = then.body_renames_to(&self.doc);
        let names = self.placed_body_names();
        for (definition, _) in &mut ask.placed {
            if let Some(new) = renames.get(definition) {
                definition.clone_from(new);
            }
        }
        let [a, b] = &ask.placed;
        let now = |(definition, path): &(String, Vec<u64>), name: &String| {
            crate::occurrences::name_in_placement(&names, definition, path).unwrap_or(if path.is_empty() { definition } else { name }).clone()
        };
        ask.named([now(a, &ask.what.a), now(b, &ask.what.b)])
    }

    /// The key of the map `asked` with its bodies as they stand, for `then`.
    fn with_distance_key<R>(&self, asked: &Arc<MapAsked>, then: impl FnOnce(Key, &ModelBody, &ModelBody) -> R) -> Option<R> {
        let st = self.world_state().ok()?;
        let (a, b) = (st.body(&asked.a)?, st.body(&asked.b)?);
        if a.body.is_mesh() || b.body.is_mesh() {
            return None;
        }
        Some(then(Key::of(asked.clone(), a, b), a, b))
    }

    /// The map on now, if it is measured: never measures, so the window's thread can ask each
    /// frame.
    #[must_use]
    pub fn distances_kept(&self) -> Option<Arc<ShownDistances>> {
        self.with_distance_key(&self.distances_ask()?.what, |key, _, _| self.distances.done(&key)).flatten()
    }

    /// The map `ask`, measured here unless it is kept. One that was stopped by hand or refused
    /// ends so here too, until it is asked for again.
    pub(super) fn measure_distances(&self, ask: &DistanceAsk) -> Result<Arc<ShownDistances>> {
        self.with_distance_key(&ask.what, |key, a, b| {
            match self.distances.state(&key) {
                Some(State::Done(shown)) => return Ok(shown),
                Some(State::Failed(why)) => return Err(EngineError::Other(why)),
                // Whoever else is on it: this caller cannot wait for a worker that may be stopped.
                Some(State::Measuring) | None => {}
            }
            if ask.stopped() {
                return Err(EngineError::Cancelled(COMMAND.into()));
            }
            self.distances.put(&key, Some(State::Measuring));
            self.distances.measure(&key, a, b)
        })
        .unwrap_or_else(|| Err(bad(COMMAND, "no such body")))
    }

    /// The colours body `name` is drawn in, while a map of it is on: on the window's thread only
    /// what is kept is answered (the app measures beside it, [`Session::start_distance_job`]).
    #[must_use]
    pub fn distances_on(&self, name: &str) -> Option<Arc<ShownDistances>> {
        let ask = self.distances_ask().filter(|ask| ask.what.a == name)?;
        let shown = if crate::on_window_thread() { self.distances_kept() } else { self.measure_distances(ask).ok() };
        shown.filter(|m| m.mesh.is_some())
    }

    /// The body whose colours `name` lies on: the first of a map that measures to `name`, once it
    /// has its colours.
    #[must_use]
    pub fn distances_under(&self, name: &str) -> Option<&str> {
        let asked = self.distances_asked().filter(|asked| asked.b == name)?;
        self.distances_on(&asked.a).is_some().then_some(asked.a.as_str())
    }

    /// Whether a picture leaves body `name` out because it lies on the colours shown: the body a
    /// map measures to, while the other is drawn in them. It stays visible for everything else.
    #[must_use]
    pub fn under_distances(&self, name: &str) -> bool {
        self.distances_under(name).is_some_and(|a| self.body_visible(a) && self.display_opacity(a) > 0.0)
    }

    /// Changes whenever a map's measurement is kept, here or on a worker: a view that colours by
    /// it draws its scene again when it changes.
    #[must_use]
    pub fn distances_generation(&self) -> u64 {
        self.distances.generation.load(Ordering::Acquire)
    }

    /// Why the map on now has no colours, when a body of it is gone or has no exact faces, or the
    /// kernel refused to measure it. One stopped by hand has not failed
    /// ([`Session::distances_stopped`]).
    #[must_use]
    pub fn distances_failed(&self) -> Option<String> {
        let ask = self.distances_ask()?;
        let st = self.world_state().ok()?;
        for name in ask.bodies() {
            match st.body(name) {
                None => return Some(format!("no body `{name}`")),
                Some(body) if body.body.is_mesh() => return Some(super::no_exact_faces(name)),
                Some(_) => {}
            }
        }
        match self.with_distance_key(&ask.what, |key, _, _| self.distances.state(&key))?? {
            State::Failed(why) => Some(why),
            State::Measuring | State::Done(_) => None,
        }
    }

    /// Whether the map on now has no colours because its measuring was stopped by hand
    /// ([`Session::stop_distances`]).
    #[must_use]
    pub fn distances_stopped(&self) -> bool {
        self.distances_ask().is_some_and(DistanceAsk::stopped) && self.distances_kept().is_none()
    }

    /// Stop the map on now by hand: nothing measures it until it is asked for again.
    pub fn stop_distances(&self) {
        if let Some(ask) = self.distances_ask() {
            ask.stopped.store(true, Ordering::Release);
        }
    }

    /// Measure the map on now on a worker thread, so the window keeps drawing. `None` when it is
    /// measured, being measured or was stopped, or there is no thread to measure on (the browser,
    /// which measures as it draws).
    #[must_use]
    pub fn start_distance_job(&self) -> Option<DistanceJob> {
        if cfg!(target_arch = "wasm32") {
            return None;
        }
        let ask = self.distances_ask().filter(|ask| !ask.stopped())?;
        let key = self.with_distance_key(&ask.what, |key, _, _| self.distances.take_on(&key).then_some(key)).flatten()?;
        DistanceJob::start(self, key)
    }
}

/// A map measuring on a worker thread ([`Session::start_distance_job`]).
#[derive(Debug)]
pub struct DistanceJob {
    /// What it measures.
    pub asked: Arc<MapAsked>,
    /// Watches the work: its cancel stops it at the next check.
    pub progress: Arc<Progress>,
    finished: Arc<AtomicBool>,
}

impl DistanceJob {
    fn start(s: &Session, key: Key) -> Option<DistanceJob> {
        let view = s.distances.clone();
        let st = s.world_state().ok()?;
        let job = DistanceJob { asked: key.asked.clone(), progress: Arc::new(Progress::default()), finished: Arc::new(AtomicBool::new(false)) };
        let (progress, finished) = (job.progress.clone(), job.finished.clone());
        let (store, taken) = (view.clone(), key.clone());
        let spawned = std::thread::Builder::new().name("compare map".into()).spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                solidcraft_doc::progress::watch_nested(Some(progress), || match (st.body(&key.asked.a), st.body(&key.asked.b)) {
                    (Some(a), Some(b)) => {
                        let _ = view.measure(&key, a, b);
                    }
                    _ => view.put(&key, None),
                });
            }));
            finished.store(true, Ordering::Release);
        });
        if spawned.is_err() {
            store.put(&taken, None);
        }
        spawned.ok().map(|_| job)
    }

    /// Whether the worker is done: measured, stopped or refused.
    #[must_use]
    pub fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    /// Stop at the kernel's next check. Whoever still shows the map measures it again, unless it
    /// was stopped by hand ([`Session::stop_distances`]).
    pub fn cancel(&self) {
        self.progress.cancel();
    }
}
