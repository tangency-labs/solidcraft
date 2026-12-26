//! What the view draws Compare Bodies' colours on: the first body's mesh with the distance
//! measured at each of its points (for two curves, the points measured themselves,
//! [`ShownCurves`]), kept while the two stand as they were measured, and the worker that measures
//! beside the desktop app's window. The triangles carry colours alone: the numbers are measured
//! without them ([`super::measure`]).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

use solidcraft_doc::progress::{self, Progress};
use solidcraft_doc::{Document, ModelBody, ModelState};
use solidcraft_geom::Mesh;
use solidcraft_kernel::api::record::brep::Curve;
use solidcraft_kernel::{MeshTolerance, query::Query};
use solidcraft_viewport::NOT_COMPARED;

use super::curves::{CurvePick, ShownCurves};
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

/// What a map measures: a body's distances to another body, or a curve's to another curve.
#[derive(Clone, Debug, PartialEq)]
pub enum Asked {
    Bodies(Arc<MapAsked>),
    Curves(Arc<MapAsked<CurvePick>>),
}

impl Asked {
    /// Whether `other` measures alike, whichever bodies it names.
    fn measures_like(&self, other: &Asked) -> bool {
        match (self, other) {
            (Asked::Bodies(m), Asked::Bodies(o)) => m.measures_like(o),
            (Asked::Curves(m), Asked::Curves(o)) => m.measures_like(o) && m.a.is_like(&o.a) && m.b.is_like(&o.b),
            _ => false,
        }
    }

    /// The names of the bodies it is of, `a` first; a sketch curve is of none.
    fn bodies(&self) -> [Option<&String>; 2] {
        match self {
            Asked::Bodies(m) => [Some(&m.a), Some(&m.b)],
            Asked::Curves(m) => [m.a.body(), m.b.body()],
        }
    }

    /// Its bodies are now called `names`.
    fn rename(&mut self, names: [Option<String>; 2]) {
        if self.bodies() == names.each_ref().map(Option::as_ref) {
            return;
        }
        let bodies = match self {
            Asked::Bodies(m) => {
                let m = Arc::make_mut(m);
                [Some(&mut m.a), Some(&mut m.b)]
            }
            Asked::Curves(m) => {
                let m = Arc::make_mut(m);
                [m.a.body_mut(), m.b.body_mut()]
            }
        };
        for (body, name) in bodies.into_iter().zip(names) {
            if let (Some(body), Some(name)) = (body, name) {
                *body = name;
            }
        }
    }
}

/// A measurement of either, as the view shows it.
#[derive(Clone)]
enum Measured {
    Bodies(Arc<ShownDistances>),
    Curves(Arc<ShownCurves>),
}

/// The exact geometry of a body or a curve where it stands.
#[derive(Clone)]
pub(super) enum Stands {
    /// [`ModelBody::geometry_key`].
    Keyed(u64),
    /// A body without a key: its display mesh, another one once it changes or moves.
    Meshed(Weak<Mesh>),
    /// A sketch curve, by the exact pieces it is made of.
    Drawn(Vec<(Curve, [f64; 2])>),
}

impl Stands {
    pub(super) fn of(body: &ModelBody) -> Stands {
        body.geometry_key().map_or_else(|| Stands::Meshed(Arc::downgrade(&body.mesh())), Stands::Keyed)
    }

    fn same(&self, other: &Stands) -> bool {
        match (self, other) {
            (Stands::Keyed(a), Stands::Keyed(b)) => a == b,
            (Stands::Meshed(a), Stands::Meshed(b)) => a.ptr_eq(b),
            (Stands::Drawn(a), Stands::Drawn(b)) => a == b,
            _ => false,
        }
    }

    /// Whether anything may still stand so.
    fn lives(&self) -> bool {
        match self {
            Stands::Keyed(_) | Stands::Drawn(_) => true,
            Stands::Meshed(mesh) => mesh.strong_count() > 0,
        }
    }
}

/// What a measurement is of: the settings, and the two bodies or curves as they stood, whatever
/// the bodies are called: a renamed body keeps its colours.
#[derive(Clone)]
struct Key {
    asked: Asked,
    stands: [Stands; 2],
}

impl Key {
    /// The key of `asked` in the model `st`; `None` where either of the two is not in it, or is a
    /// mesh body.
    fn of(asked: Asked, st: &ModelState) -> Option<Key> {
        let body = |name: &str| st.body(name).filter(|b| !b.body.is_mesh()).map(Stands::of);
        let stands = match &asked {
            Asked::Bodies(m) => [body(&m.a)?, body(&m.b)?],
            Asked::Curves(m) => [m.a.stands(st)?, m.b.stands(st)?],
        };
        Some(Key { asked, stands })
    }

    fn same(&self, other: &Key) -> bool {
        self.asked.measures_like(&other.asked) && self.stands.iter().zip(&other.stands).all(|(a, b)| a.same(b))
    }

    /// Measure it in the model `st` it was taken from.
    fn measure(&self, st: &ModelState) -> Result<Measured> {
        match &self.asked {
            Asked::Bodies(m) => match (st.body(&m.a), st.body(&m.b)) {
                (Some(a), Some(b)) => measure_shown(a, b, m.clone()).map(|m| Measured::Bodies(Arc::new(m))),
                _ => Err(gone()),
            },
            Asked::Curves(m) => ShownCurves::measure(st, m.clone()).map(|m| Measured::Curves(Arc::new(m))),
        }
    }
}

fn gone() -> EngineError {
    bad(COMMAND, "no such body or curve")
}

/// How a measurement stands.
#[derive(Clone)]
enum State {
    /// Someone is on it.
    Measuring,
    Done(Measured),
    /// The kernel refused it with this message: not tried again until asked for.
    Failed(String),
}

/// A map as a view asked for it. Another view of the design keeps its own.
#[derive(Clone, Debug)]
pub(crate) struct DistanceAsk {
    what: Asked,
    /// The bodies of `a` and `b` by the names of their definitions and the placements they are in,
    /// which find them again when they are renamed while another view is shown. A sketch curve has
    /// none.
    placed: [Option<(String, Vec<u64>)>; 2],
    /// Stopped by hand (Esc): nothing measures it until it is asked for again, whatever changes
    /// meanwhile. The copies of it share the stop.
    stopped: Arc<AtomicBool>,
}

impl DistanceAsk {
    fn stopped(&self) -> bool {
        self.stopped.load(Ordering::Acquire)
    }

    fn definitions_renamed(&mut self, renames: &BTreeMap<String, String>) {
        for (definition, _) in self.placed.iter_mut().flatten() {
            if let Some(new) = renames.get(definition) {
                definition.clone_from(new);
            }
        }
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
    /// When a call last turned the map off ([`Session::next_analysis_choice`]); 0 before any did.
    off: u64,
    kept: Arc<Mutex<Vec<(Key, State)>>>,
    /// How many times a measurement was kept.
    generation: Arc<AtomicU64>,
}

impl DistanceView {
    /// Show `ask`, or no map.
    pub(crate) fn show(&mut self, ask: Option<DistanceAsk>) {
        self.ask = ask;
    }

    /// A call chose `choice` to show no map.
    pub(super) fn turned_off(&mut self, choice: u64) {
        self.off = choice;
    }

    /// When a call last turned the map off.
    pub(super) fn off(&self) -> u64 {
        self.off
    }

    /// The map shown, or shown last.
    pub(crate) fn ask(&self) -> Option<&DistanceAsk> {
        self.ask.as_ref()
    }

    /// The names of the bodies compared, or whose edges are.
    pub(crate) fn bodies(&self) -> impl Iterator<Item = &String> {
        self.ask.iter().flat_map(|ask| ask.what.bodies()).flatten()
    }

    /// The bodies follow the renames of their definitions, and are now called what `names` says
    /// of those placed.
    pub(crate) fn rename(&mut self, definitions: &BTreeMap<String, String>, names: &BTreeMap<String, String>) {
        let Some(ask) = &mut self.ask else { return };
        ask.definitions_renamed(definitions);
        ask.what.rename(ask.what.bodies().map(|body| body.map(|name| names.get(name).unwrap_or(name).clone())));
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(Key, State)>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Put `state` in place of what is kept for `key`, unless `stays` says that this stays: looked
    /// at and changed under one lock, as another thread may be on the same measurement.
    fn put_unless(&self, key: &Key, state: State, stays: impl Fn(&State) -> bool) -> bool {
        let mut kept = self.lock();
        if kept.iter().any(|(k, now)| k.same(key) && stays(now)) {
            return false;
        }
        kept.retain(|(k, _)| !k.same(key) && k.stands.iter().all(Stands::lives));
        if kept.len() >= KEPT {
            kept.remove(0);
        }
        kept.push((key.clone(), state));
        drop(kept);
        self.generation.fetch_add(1, Ordering::Release);
        true
    }

    fn put(&self, key: &Key, state: State) {
        self.put_unless(key, state, |_| false);
    }

    /// How the measurement of `key` stands, if there is one.
    fn state(&self, key: &Key) -> Option<State> {
        self.lock().iter().find(|(k, _)| k.same(key)).map(|(_, state)| state.clone())
    }

    /// What was measured for `key`, if it is kept.
    fn done(&self, key: &Key) -> Option<Measured> {
        match self.state(key)? {
            State::Done(shown) => Some(shown),
            State::Measuring | State::Failed(_) => None,
        }
    }

    /// Take the measuring of `key` on: `false` when it is measured, being measured or refused.
    fn take_on(&self, key: &Key) -> bool {
        self.put_unless(key, State::Measuring, |_| true)
    }

    /// Forget that someone is on `key`. What another thread kept of it meanwhile stays.
    fn let_go(&self, key: &Key) {
        self.lock().retain(|(k, state)| !(k.same(key) && matches!(state, State::Measuring)));
        self.generation.fetch_add(1, Ordering::Release);
    }

    /// Measure `key`, taken on before, in the model `st` it was taken from, and keep it.
    fn measure(&self, key: &Key, st: &ModelState) -> Result<Measured> {
        self.keep(key, solidcraft_kernel::guard(COMMAND, || Ok(key.measure(st))).map_err(EngineError::from).flatten())
    }

    /// Keep what came of measuring `key`. A stop is forgotten, so that whoever still shows it
    /// measures it, also one that came after the kernel's last check.
    fn keep(&self, key: &Key, made: Result<Measured>) -> Result<Measured> {
        let made = made.and_then(|shown| if progress::cancelled() { Err(EngineError::Cancelled(COMMAND.into())) } else { Ok(shown) });
        match &made {
            Ok(shown) => self.put(key, State::Done(shown.clone())),
            Err(EngineError::Cancelled(_)) => self.let_go(key),
            Err(e) => self.put(key, State::Failed(e.to_string())),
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
    pub fn compare_map_asked(&self) -> Option<&Asked> {
        self.distances_ask().map(|ask| &ask.what)
    }

    /// The bodies the map on now measures; `None` while none is on, or one of two curves.
    #[must_use]
    pub fn distances_asked(&self) -> Option<&MapAsked> {
        match self.compare_map_asked()? {
            Asked::Bodies(m) => Some(m),
            Asked::Curves(_) => None,
        }
    }

    /// The curves the map on now measures; `None` while none is on, or one of two bodies.
    #[must_use]
    pub fn curves_asked(&self) -> Option<&MapAsked<CurvePick>> {
        match self.compare_map_asked()? {
            Asked::Bodies(_) => None,
            Asked::Curves(m) => Some(m),
        }
    }

    /// The map on now.
    pub(crate) fn distances_ask(&self) -> Option<&DistanceAsk> {
        matches!(self.analysis, Some(SurfaceAnalysis::Distance { .. })).then_some(self.distances.ask()).flatten()
    }

    /// Ask for the map of `asked`, whose bodies or curves are there: one the kernel refused is
    /// tried again.
    pub(super) fn ask_distances(&self, asked: Asked) -> DistanceAsk {
        self.distances.lock().retain(|(k, state)| !(matches!(state, State::Failed(_)) && k.asked.measures_like(&asked)));
        let names = self.placed_body_names();
        let placed = asked.bodies().map(|body| {
            // A name that is no placement's is the definition's own.
            body.map(|body| names.iter().find(|(_, name)| *name == body).map_or_else(|| (body.clone(), Vec::new()), |(at, _)| at.clone()))
        });
        DistanceAsk { what: asked, placed, stopped: Arc::default() }
    }

    /// `ask`, made when the design was `then`, of the same bodies under their names now.
    pub(crate) fn distances_since(&self, mut ask: DistanceAsk, then: &Arc<Document>) -> DistanceAsk {
        if Arc::ptr_eq(then, &self.doc) {
            return ask;
        }
        ask.definitions_renamed(&then.body_renames_to(&self.doc));
        let names = self.placed_body_names();
        let now = |placed: &Option<(String, Vec<u64>)>, name: Option<&String>| {
            let ((definition, path), name) = placed.as_ref().zip(name)?;
            let placed = crate::occurrences::name_in_placement(&names, definition, path);
            Some(placed.unwrap_or(if path.is_empty() { definition } else { name }).clone())
        };
        let ([a, b], [named_a, named_b]) = (&ask.placed, ask.what.bodies());
        ask.what.rename([now(a, named_a), now(b, named_b)]);
        ask
    }

    /// The key of the map `asked` as it stands now, with the model it is taken from, for `then`.
    fn with_distance_key<R>(&self, asked: &Asked, then: impl FnOnce(Key, &ModelState) -> R) -> Option<R> {
        let st = self.world_state().ok()?;
        Key::of(asked.clone(), &st).map(|key| then(key, &st))
    }

    /// The map on now, if it is measured: never measures, so the window's thread can ask each
    /// frame.
    fn map_kept(&self) -> Option<Measured> {
        self.with_distance_key(self.compare_map_asked()?, |key, _| self.distances.done(&key)).flatten()
    }

    /// The map of two bodies on now, if it is measured ([`Self::curves_kept`] for two curves).
    #[must_use]
    pub fn distances_kept(&self) -> Option<Arc<ShownDistances>> {
        self.distances_asked()?;
        match self.map_kept()? {
            Measured::Bodies(m) => Some(m),
            Measured::Curves(_) => None,
        }
    }

    /// The map of two curves on now, if it is measured.
    #[must_use]
    pub fn curves_kept(&self) -> Option<Arc<ShownCurves>> {
        self.curves_asked()?;
        match self.map_kept()? {
            Measured::Bodies(_) => None,
            Measured::Curves(m) => Some(m),
        }
    }

    /// The map `ask`, measured here unless it is kept. One that was stopped by hand or refused
    /// ends so here too, until it is asked for again.
    fn measure_map(&self, ask: &DistanceAsk) -> Result<Measured> {
        self.with_distance_key(&ask.what, |key, st| {
            match self.distances.state(&key) {
                Some(State::Done(shown)) => return Ok(shown),
                Some(State::Failed(why)) => return Err(EngineError::Other(why)),
                // Whoever else is on it: this caller cannot wait for a worker that may be stopped.
                Some(State::Measuring) | None => {}
            }
            if ask.stopped() {
                return Err(EngineError::Cancelled(COMMAND.into()));
            }
            self.distances.put_unless(&key, State::Measuring, |now| matches!(now, State::Done(_)));
            self.distances.measure(&key, st)
        })
        .unwrap_or_else(|| Err(gone()))
    }

    /// The map `ask` of two bodies, measured here unless it is kept.
    pub(super) fn measure_distances(&self, ask: &DistanceAsk) -> Result<Arc<ShownDistances>> {
        match self.measure_map(ask)? {
            Measured::Bodies(m) => Ok(m),
            Measured::Curves(_) => Err(gone()),
        }
    }

    /// The map `ask` of two curves, measured here unless it is kept.
    pub(super) fn measure_curves(&self, ask: &DistanceAsk) -> Result<Arc<ShownCurves>> {
        match self.measure_map(ask)? {
            Measured::Bodies(_) => Err(gone()),
            Measured::Curves(m) => Ok(m),
        }
    }

    /// The colours body `name` is drawn in, while a map of it is on: on the window's thread only
    /// what is kept is answered (the app measures beside it, [`Session::start_distance_job`]).
    #[must_use]
    pub fn distances_on(&self, name: &str) -> Option<Arc<ShownDistances>> {
        let ask = self.distances_ask().filter(|ask| matches!(&ask.what, Asked::Bodies(m) if m.a == name))?;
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

    /// Why the map on now has no colours, when a body or a curve of it is gone or has no exact
    /// form, or the kernel refused to measure it. One stopped by hand has not failed
    /// ([`Session::distances_stopped`]).
    #[must_use]
    pub fn distances_failed(&self) -> Option<String> {
        let ask = self.distances_ask()?;
        let st = self.world_state().ok()?;
        let missing = match &ask.what {
            Asked::Bodies(m) => [&m.a, &m.b].into_iter().find_map(|name| match st.body(name) {
                None => Some(format!("no body `{name}`")),
                Some(body) => body.body.is_mesh().then(|| super::no_exact_faces(name)),
            }),
            Asked::Curves(m) => [&m.a, &m.b].into_iter().find_map(|curve| curve.check(&st).err()).map(|e| e.to_string()),
        };
        if missing.is_some() {
            return missing;
        }
        match self.with_distance_key(&ask.what, |key, _| self.distances.state(&key))?? {
            State::Failed(why) => Some(why),
            State::Measuring | State::Done(_) => None,
        }
    }

    /// Whether the map on now has no colours because its measuring was stopped by hand
    /// ([`Session::stop_distances`]).
    #[must_use]
    pub fn distances_stopped(&self) -> bool {
        self.distances_ask().is_some_and(DistanceAsk::stopped) && self.map_kept().is_none()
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
        let key = self.with_distance_key(&ask.what, |key, _| self.distances.take_on(&key).then_some(key)).flatten()?;
        DistanceJob::start(self, key)
    }
}

/// A map measuring on a worker thread ([`Session::start_distance_job`]).
#[derive(Debug)]
pub struct DistanceJob {
    /// What it measures.
    pub asked: Asked,
    /// Watches the work: its cancel stops it at the next check.
    pub progress: Arc<Progress>,
    ended: Arc<OnceLock<DistanceEnd>>,
}

/// How a map's measuring on a worker ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DistanceEnd {
    /// It is kept, and shows wherever the map is on.
    Measured,
    /// Stopped before it was kept.
    Stopped,
    /// The kernel refused it, with this message.
    Refused(String),
}

impl DistanceJob {
    fn start(s: &Session, key: Key) -> Option<DistanceJob> {
        let view = s.distances.clone();
        let st = s.world_state().ok()?;
        let job = DistanceJob { asked: key.asked.clone(), progress: Arc::new(Progress::default()), ended: Arc::default() };
        let (progress, ended) = (job.progress.clone(), job.ended.clone());
        let (store, taken) = (view.clone(), key.clone());
        let spawned = std::thread::Builder::new().name("compare map".into()).spawn(move || {
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                progress::watch_nested(Some(progress), || match view.measure(&key, &st) {
                    Ok(_) => DistanceEnd::Measured,
                    Err(EngineError::Cancelled(_)) => DistanceEnd::Stopped,
                    Err(e) => DistanceEnd::Refused(e.to_string()),
                })
            }));
            let _ = ended.set(made.unwrap_or(DistanceEnd::Stopped));
        });
        if spawned.is_err() {
            store.let_go(&taken);
        }
        spawned.ok().map(|_| job)
    }

    /// Whether the worker is done: measured, stopped or refused.
    #[must_use]
    pub fn finished(&self) -> bool {
        self.ended().is_some()
    }

    /// How it ended; `None` while the worker is on it.
    #[must_use]
    pub fn ended(&self) -> Option<&DistanceEnd> {
        self.ended.get()
    }

    /// Stop at the kernel's next check. Whoever still shows the map measures it again, unless it
    /// was stopped by hand ([`Session::stop_distances`]).
    pub fn cancel(&self) {
        self.progress.cancel();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Barrier;

    use serde_json::json;

    use super::*;

    /// The map of a block on another 0.3 mm lower, and what measuring it gives.
    fn measured() -> (Key, Measured) {
        let mut s = Session::default();
        for (name, height) in [("New", 10.3), ("Old", 10.0)] {
            let p = json!({"length": 40, "width": 30, "height": height, "operation": "new", "body_name": name});
            s.execute("solid.box", &p).unwrap();
        }
        let asked = MapAsked { a: "New".into(), b: "Old".into(), within: None, tolerance: 0.01, spacing: 5.0 };
        let st = s.world_state().unwrap();
        let key = Key::of(Asked::Bodies(asked.into()), &st).unwrap();
        let made = key.measure(&st).unwrap();
        (key, made)
    }

    /// Esc after the kernel's last check stops the measuring like any other: nothing is kept, and
    /// it can be measured again.
    #[test]
    fn a_stop_after_the_last_check_is_a_stop() {
        let (key, made) = measured();
        let view = DistanceView::default();
        assert!(view.take_on(&key));
        let stop = Arc::new(Progress::default());
        stop.cancel();
        let kept = progress::watch(stop, || view.keep(&key, Ok(made.clone())));
        assert!(matches!(kept, Err(EngineError::Cancelled(_))) && view.state(&key).is_none());
        assert!(view.take_on(&key) && view.keep(&key, Ok(made)).is_ok() && view.done(&key).is_some());
    }

    /// Of several threads on one measurement one takes it on, and one that is stopped leaves what
    /// another keeps of it at that moment.
    #[test]
    fn threads_on_one_measurement_leave_each_others_result() {
        let (key, made) = measured();
        for round in 0..2000 {
            let view = DistanceView::default();
            let start = Barrier::new(3);
            let take = || {
                start.wait();
                usize::from(view.take_on(&key))
            };
            let took: usize = std::thread::scope(|scope| [(); 3].map(|()| scope.spawn(take)).into_iter().map(|t| t.join().unwrap()).sum());
            assert_eq!(took, 1, "round {round}");
            let start = Barrier::new(2);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    start.wait();
                    view.keep(&key, Ok(made.clone())).unwrap();
                });
                start.wait();
                assert!(view.keep(&key, Err(EngineError::Cancelled(COMMAND.into()))).is_err());
            });
            assert!(view.done(&key).is_some(), "round {round}");
        }
    }
}
