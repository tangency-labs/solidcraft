//! What the view draws Compare Bodies' colours on: the first body's mesh with the distance
//! measured at each of its points (for two curves, the points measured themselves,
//! [`ShownCurves`]), kept while the two stand as they were measured, and the worker that measures
//! beside the desktop app's window. The triangles carry colours alone: the numbers are measured
//! without them ([`super::measure`]).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use solidcraft_doc::progress::Progress;
use solidcraft_doc::{ModelBody, ModelState};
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

/// What a measurement is of: the settings, and the two bodies or curves as they stood.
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
        self.asked == other.asked && self.stands.iter().zip(&other.stands).all(|(a, b)| a.same(b))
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
enum State {
    /// Someone is on it.
    Measuring,
    Done(Measured),
    /// Stopped (Esc, no message), or failed with this message: not tried again until asked for.
    Ended(Option<String>),
}

/// The map a session shows and the measurements it kept. A copy shares the measurements.
#[derive(Clone, Default)]
pub struct DistanceView {
    asked: Option<Asked>,
    kept: Arc<Mutex<Vec<(Key, State)>>>,
    /// How many times a measurement was kept.
    generation: Arc<AtomicU64>,
    /// How many times a map was asked for: a stop holds until the next one.
    asks: Arc<AtomicU64>,
}

impl DistanceView {
    /// Show `asked`. One that was stopped or failed is tried again.
    pub(super) fn ask(&mut self, asked: Asked) {
        self.asks.fetch_add(1, Ordering::AcqRel);
        self.lock().retain(|(_, state)| !matches!(state, State::Ended(_)));
        self.asked = Some(asked);
    }

    /// The bodies follow their renames.
    pub(crate) fn rename(&mut self, renames: &std::collections::BTreeMap<String, String>) {
        let now = |name: &mut String| {
            if let Some(new) = renames.get(name) {
                name.clone_from(new);
            }
        };
        match &mut self.asked {
            Some(Asked::Bodies(m)) if renames.contains_key(&m.a) || renames.contains_key(&m.b) => {
                let m = Arc::make_mut(m);
                [&mut m.a, &mut m.b].into_iter().for_each(now);
            }
            Some(Asked::Curves(m)) if [&m.a, &m.b].iter().any(|c| c.body().is_some_and(|b| renames.contains_key(b))) => {
                let m = Arc::make_mut(m);
                [&mut m.a, &mut m.b].into_iter().filter_map(CurvePick::body_mut).for_each(now);
            }
            _ => {}
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<(Key, State)>> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Put `state` in place of what is kept for `key`; `None` forgets it.
    fn put(&self, key: &Key, state: Option<State>) {
        let mut kept = self.lock();
        kept.retain(|(k, _)| !k.same(key) && k.stands.iter().all(Stands::lives));
        if let Some(state) = state {
            if kept.len() >= KEPT {
                kept.remove(0);
            }
            kept.push((key.clone(), state));
        }
        drop(kept);
        self.generation.fetch_add(1, Ordering::Release);
    }

    /// What was measured for `key`, if it is kept.
    fn done(&self, key: &Key) -> Option<Measured> {
        self.lock().iter().find(|(k, _)| k.same(key)).and_then(|(_, state)| match state {
            State::Done(shown) => Some(shown.clone()),
            State::Measuring | State::Ended(_) => None,
        })
    }

    /// Take the measuring of `key` on: `false` when it is measured, being measured or ended.
    fn take_on(&self, key: &Key) -> bool {
        if self.lock().iter().any(|(k, _)| k.same(key)) {
            return false;
        }
        self.put(key, Some(State::Measuring));
        true
    }

    /// Measure `key`, taken on before, in the model `st` it was taken from, and keep it. A stop is
    /// kept as an end where `ends` says so once it has stopped, and else forgotten, so that
    /// whoever still shows it measures it.
    fn measure(&self, key: &Key, st: &ModelState, ends: impl FnOnce() -> bool) -> Result<Measured> {
        let made = solidcraft_kernel::guard(COMMAND, || Ok(key.measure(st))).map_err(EngineError::from).flatten();
        match &made {
            Ok(shown) => self.put(key, Some(State::Done(shown.clone()))),
            // Another thread may have measured it meanwhile: that stays.
            Err(EngineError::Cancelled(_)) if self.done(key).is_some() => {}
            Err(EngineError::Cancelled(_)) => self.put(key, ends().then_some(State::Ended(None))),
            Err(e) => self.put(key, Some(State::Ended(Some(e.to_string())))),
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
        matches!(self.analysis, Some(SurfaceAnalysis::Distance { .. })).then_some(self.distances.asked.as_ref()).flatten()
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

    /// Take up the map `computed`, a copy of this session, turned on.
    pub(crate) fn adopt_distances(&mut self, computed: &Session) {
        self.distances = computed.distances.clone();
    }

    /// The key of the map on now, with the model it is taken from, for `then`.
    fn with_distance_key<R>(&self, then: impl FnOnce(Key, &ModelState) -> R) -> Option<R> {
        let asked = self.compare_map_asked()?.clone();
        let st = self.world_state().ok()?;
        Key::of(asked, &st).map(|key| then(key, &st))
    }

    /// The map on now, if it is measured: never measures, so the window's thread can ask each
    /// frame.
    fn map_kept(&self) -> Option<Measured> {
        self.with_distance_key(|key, _| self.distances.done(&key)).flatten()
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

    /// Measure the map on now here, unless it is kept. One that ended without a result ends so
    /// here too, until it is asked for again.
    fn measure_map(&self) -> Result<Measured> {
        self.with_distance_key(|key, st| {
            match self.distances.lock().iter().find(|(k, _)| k.same(&key)) {
                Some((_, State::Done(shown))) => return Ok(shown.clone()),
                Some((_, State::Ended(Some(why)))) => return Err(EngineError::Other(why.clone())),
                Some((_, State::Ended(None))) => return Err(EngineError::Cancelled(COMMAND.into())),
                // Whoever else is on it: this caller cannot wait for a worker that may be stopped.
                Some((_, State::Measuring)) | None => {}
            }
            self.distances.put(&key, Some(State::Measuring));
            self.distances.measure(&key, st, || false)
        })
        .unwrap_or_else(|| Err(gone()))
    }

    /// The map of two bodies on now, measured here unless it is kept.
    pub(super) fn measure_distances(&self) -> Result<Arc<ShownDistances>> {
        match self.measure_map()? {
            Measured::Bodies(m) => Ok(m),
            Measured::Curves(_) => Err(gone()),
        }
    }

    /// The map of two curves on now, measured here unless it is kept.
    pub(super) fn measure_curves(&self) -> Result<Arc<ShownCurves>> {
        match self.measure_map()? {
            Measured::Bodies(_) => Err(gone()),
            Measured::Curves(m) => Ok(m),
        }
    }

    /// The colours body `name` is drawn in, while a map of it is on: on the window's thread only
    /// what is kept is answered (the app measures beside it, [`Session::start_distance_job`]).
    #[must_use]
    pub fn distances_on(&self, name: &str) -> Option<Arc<ShownDistances>> {
        if self.distances_asked()?.a != name {
            return None;
        }
        let shown = if crate::on_window_thread() { self.distances_kept() } else { self.measure_distances().ok() };
        shown.filter(|m| m.mesh.is_some())
    }

    /// Whether the view leaves body `name` out because it lies on the colours shown: the body a
    /// map measures to, once the other is drawn in them. It stays visible for everything else.
    #[must_use]
    pub fn under_distances(&self, name: &str) -> bool {
        self.distances_asked().is_some_and(|asked| asked.b == name && self.body_visible(&asked.a) && self.distances_on(&asked.a).is_some())
    }

    /// Changes whenever a map's measurement is kept, here or on a worker: a view that colours by
    /// it draws its scene again when it changes.
    #[must_use]
    pub fn distances_generation(&self) -> u64 {
        self.distances.generation.load(Ordering::Acquire)
    }

    /// Why the map on now has no colours, when a body or a curve of it is gone or the kernel
    /// refused to measure it.
    #[must_use]
    pub fn distances_failed(&self) -> Option<String> {
        let st = self.world_state().ok()?;
        let missing = match self.compare_map_asked()? {
            Asked::Bodies(m) => [&m.a, &m.b].into_iter().find(|name| st.body(name).is_none()).map(|name| format!("no body `{name}`")),
            Asked::Curves(m) => [&m.a, &m.b].into_iter().find_map(|curve| curve.check(&st).err()).map(|e| e.to_string()),
        };
        if missing.is_some() {
            return missing;
        }
        self.with_distance_key(|key, _| {
            self.distances.lock().iter().find(|(k, _)| k.same(&key)).and_then(|(_, state)| match state {
                State::Ended(why) => why.clone(),
                State::Measuring | State::Done(_) => None,
            })
        })
        .flatten()
    }

    /// Measure the map on now on a worker thread, so the window keeps drawing. `None` when it is
    /// measured, being measured or was stopped, or there is no thread to measure on (the browser,
    /// which measures as it draws).
    #[must_use]
    pub fn start_distance_job(&self) -> Option<DistanceJob> {
        if cfg!(target_arch = "wasm32") {
            return None;
        }
        self.with_distance_key(|key, _| self.distances.take_on(&key).then_some(key)).flatten().and_then(|key| DistanceJob::start(self, key))
    }
}

/// [`DistanceJob::stopped`] of one not stopped by hand: no count of asks gets there.
const NOT_STOPPED: u64 = u64::MAX;

/// A map measuring on a worker thread ([`Session::start_distance_job`]).
#[derive(Debug)]
pub struct DistanceJob {
    /// What it measures.
    pub asked: Asked,
    /// Watches the work: its cancel stops it at the next check.
    pub progress: Arc<Progress>,
    finished: Arc<AtomicBool>,
    /// The asks there had been ([`DistanceView::asks`]) when it was stopped by hand.
    stopped: Arc<AtomicU64>,
    asks: Arc<AtomicU64>,
}

impl DistanceJob {
    fn start(s: &Session, key: Key) -> Option<DistanceJob> {
        let view = s.distances.clone();
        let st = s.world_state().ok()?;
        let job = DistanceJob {
            asked: key.asked.clone(),
            progress: Arc::new(Progress::default()),
            finished: Arc::new(AtomicBool::new(false)),
            stopped: Arc::new(AtomicU64::new(NOT_STOPPED)),
            asks: view.asks.clone(),
        };
        let (progress, finished, stopped) = (job.progress.clone(), job.finished.clone(), job.stopped.clone());
        let (store, taken) = (view.clone(), key.clone());
        let spawned = std::thread::Builder::new().name("compare map".into()).spawn(move || {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                solidcraft_doc::progress::watch_nested(Some(progress), || {
                    let _ = view.measure(&key, &st, || stopped.load(Ordering::Acquire) == view.asks.load(Ordering::Acquire));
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

    /// Stop at the kernel's next check: nothing is coloured until the map is asked for again.
    pub fn cancel(&self) {
        self.stopped.store(self.asks.load(Ordering::Acquire), Ordering::Release);
        self.progress.cancel();
    }

    /// Stop at the kernel's next check, as nobody looks at it now: whoever shows the map again
    /// measures it.
    pub fn leave(&self) {
        self.progress.cancel();
    }
}
