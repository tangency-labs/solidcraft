//! Compare Bodies as colours (#40207): the first body coloured by its distance to the second, with
//! the largest on each side marked. The distances are the kernel's, from points of one body's
//! exact faces to the other's exact faces, with their sides
//! ([`solidcraft_kernel::Body::side_distances`]); nothing here reads a mesh. What the view draws
//! them on is in [`shown`]. View state only: no geometry changes and no undo step.

use std::collections::BTreeSet;

use serde_json::Value;
use solidcraft_doc::ModelBody;
use solidcraft_kernel::KernelError;
use solidcraft_kernel::api::SideDistance;
use solidcraft_kernel::api::record::Vec3;

use crate::params::bad;
use crate::schema::compare_map::{DistanceMap, LargestDistance, MapReply, MapSettings, MeasuredMap, NotCompared};
use crate::{EngineError, InspectState, Result, Session, SurfaceAnalysis};

mod shown;

pub(crate) use shown::DistanceAsk;
pub use shown::{DistanceJob, DistanceView, ShownDistances};

pub(super) const COMMAND: &str = "inspect.compare";

/// About the most points of `a` one map measures: each is a closest-point solve against the
/// other body's faces, so this is what bounds its time.
const MAX_POINTS: usize = 20_000;
/// A distance under this (mm) is on neither side: the rounding of a point on the surface.
const ON_SURFACE: f64 = 1e-6;

/// What a map measures: everything but the colours it is shown in.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MapAsked {
    /// The body coloured, by name.
    pub a: String,
    /// The body measured to.
    pub b: String,
    /// The farthest `b` counts as opposite (mm), if it has a limit.
    pub within: Option<f64>,
    /// How far past a free edge of `b` a point still counts as opposite it (mm).
    pub tolerance: f64,
    /// How far apart the points are (mm).
    pub spacing: f64,
}

impl MapAsked {
    /// Whether `other` measures alike, whichever bodies it names.
    fn measures_like(&self, other: &MapAsked) -> bool {
        (self.within, self.tolerance, self.spacing) == (other.within, other.tolerance, other.spacing)
    }
}

/// `map` as the command's parameters give it.
pub(super) fn settings(p: &Value) -> Result<Option<MapSettings>> {
    MapSettings::read(p.get("map")).map_err(|message| bad(COMMAND, message))
}

/// Whether the parameters ask to turn the map off.
fn clears(p: &Value) -> Result<bool> {
    match p.get("clear") {
        None | Some(Value::Null) => Ok(false),
        Some(v) => v.as_bool().ok_or_else(|| bad(COMMAND, crate::schema::compare::CLEAR_MESSAGE)),
    }
}

/// The reply of a call that looks for no regions: `clear` turns the map off, and `map.only` shows
/// it alone. `None` for every other call.
pub(super) fn alone(s: &mut Session, p: &Value) -> Result<Option<Value>> {
    let map = if clears(p)? {
        turn_off(s);
        None
    } else if settings(p)?.is_some_and(|m| m.only) {
        let st = s.world_state()?;
        let (a, b) = super::compare::pair(s, &st, p, COMMAND)?;
        show(s, p, &a, &b)?
    } else {
        return Ok(None);
    };
    serde_json::to_value(MapReply { map, param_warnings: Vec::new() }).map(Some).map_err(|e| bad(COMMAND, e.to_string()))
}

/// Show the map the parameters `p` ask for, of body `a` against `b`, and say what it shows; `None`
/// when they ask for none. On the window's thread nothing is measured: the app measures beside it
/// ([`Session::start_distance_job`]). Elsewhere it shows once it is measured, so that a call that
/// is refused or stopped leaves the view as it was.
pub(super) fn show(s: &mut Session, p: &Value, a: &str, b: &str) -> Result<Option<DistanceMap>> {
    let Some(map) = settings(p)? else { return Ok(None) };
    let ask = ask(s, p, map, a, b)?;
    let measured = if crate::on_window_thread() { None } else { Some(s.measure_distances(&ask)?) };
    turn_on(s, ask, map.range_mm);
    let shown = measured.or_else(|| s.distances_kept());
    Ok(Some(DistanceMap {
        body: a.to_string(),
        to: b.to_string(),
        range_mm: s.distance_range(),
        within_mm: map.within_mm,
        measuring: shown.is_none(),
        measured: shown.map(|m| m.measured.clone()),
    }))
}

/// Ask for the map of `a` against `b`: nothing is measured or shown yet.
fn ask(s: &Session, p: &Value, map: MapSettings, a: &str, b: &str) -> Result<DistanceAsk> {
    let tolerance = super::compare::number(COMMAND, p, "tolerance", 0.01, 0.001..=10.0)?;
    let spacing = super::compare::number(COMMAND, p, "spacing", 0.5, 0.01..=1000.0)?;
    let st = s.world_state()?;
    for name in [a, b] {
        let body = st.body(name).ok_or_else(|| bad(COMMAND, format!("no body `{name}`")))?;
        if body.body.is_mesh() {
            return Err(bad(COMMAND, no_exact_faces(name)));
        }
    }
    Ok(s.ask_distances(MapAsked { a: a.to_string(), b: b.to_string(), within: map.within_mm, tolerance, spacing }))
}

/// Why a mesh body `name` has no map.
fn no_exact_faces(name: &str) -> String {
    format!("`map` measures between exact faces, and `{name}` is a mesh body, which has none")
}

/// Turn the colours of `ask` on, between the distances `range`.
fn turn_on(s: &mut Session, ask: DistanceAsk, range: Option<[f64; 2]>) {
    s.distances.show(Some(ask));
    let analysis = SurfaceAnalysis::Distance { range };
    s.analysis = Some(analysis);
    s.analyses_off(Some(analysis.command()));
    s.status_analysis_changed(Some(crate::status_items::StatusId::SurfaceAnalysis));
    s.refresh_display();
}

/// Turn the colours off, if they are on: another analysis stays as it is.
fn turn_off(s: &mut Session) {
    if matches!(s.analysis, Some(SurfaceAnalysis::Distance { .. })) {
        s.analysis = None;
        s.status_analysis_changed(None);
        s.refresh_display();
    }
}

impl Session {
    /// Turn on the map an `inspect.compare` answered on a copy of this session asks for, or off
    /// the one it clears, so that the view of this one follows: a copy shares what is measured.
    /// For an answer taken while the design is still as the copy read it;
    /// [`Session::show_compared`] takes a later one.
    pub fn show_compare_map(&mut self, params: &Value) {
        if clears(params).is_ok_and(|clear| clear) {
            return turn_off(self);
        }
        let Ok(Some(map)) = settings(params) else { return };
        let Ok(st) = self.world_state() else { return };
        let Ok((a, b)) = super::compare::pair(self, &st, params, COMMAND) else { return };
        if let Ok(ask) = ask(self, params, map, &a, &b) {
            turn_on(self, ask, map.range_mm);
        }
    }

    /// Show what an `inspect.compare` with `params` showed on a copy of this session, which showed
    /// `copy` once it had answered: its map, of the same bodies under their names now, or none
    /// where it cleared the map. `choice` is when it was asked
    /// ([`Session::next_analysis_choice`]): what was chosen in the view since stays.
    pub fn show_compared(&mut self, params: &Value, copy: &InspectState, choice: u64) {
        if self.analysis_choice > choice {
            return;
        }
        if clears(params).is_ok_and(|clear| clear) {
            turn_off(self);
        } else if settings(params).is_ok_and(|map| map.is_some())
            && let Some(SurfaceAnalysis::Distance { range }) = copy.analysis
            && let Some(ask) = copy.distances.clone()
        {
            let ask = self.distances_since(ask, &copy.source);
            turn_on(self, ask, range);
        } else {
            return;
        }
        self.analysis_choice = choice;
    }

    /// The distances the colours run between (mm): those asked for, else as far as the largest
    /// distance measured, the same both ways. `None` while no map is on, or a fitted one is still
    /// being measured.
    #[must_use]
    pub fn distance_range(&self) -> Option<[f64; 2]> {
        let Some(SurfaceAnalysis::Distance { range }) = self.analysis else { return None };
        range.or_else(|| self.distances_kept().map(|m| fitted(&m)))
    }
}

/// The range that holds every distance of `m`, the same both ways, so that zero has the middle
/// colour; never narrower than the tolerance, so that two like surfaces are not shown as noise.
fn fitted(m: &ShownDistances) -> [f64; 2] {
    let far = |d: &Option<LargestDistance>| d.as_ref().map_or(0.0, |d| d.distance_mm.abs());
    let most = far(&m.measured.largest_positive).max(far(&m.measured.largest_negative)).max(m.asked.tolerance);
    [-most, most]
}

/// The kernel's error `e` measuring body `name`, as this command's.
pub(super) fn failed(name: &str, e: KernelError) -> EngineError {
    match e {
        KernelError::Stopped(_) => EngineError::Cancelled(COMMAND.into()),
        e => bad(COMMAND, format!("`{name}`: {e}")),
    }
}

/// The distance `d` where it compares: a point past a free edge of the other body, further than
/// `within` or not measured at all has nothing opposite it.
fn compared(d: Option<SideDistance>, asked: &MapAsked) -> Option<SideDistance> {
    d.filter(|d| !d.beside && asked.within.is_none_or(|w| d.signed.abs() <= w))
}

/// Measure `a` against `b`: the numbers, from points of `a`'s exact faces, and with them the
/// distance at each of `more` (points of `a` too, those the view colours by), `None` where nothing
/// is opposite.
fn measure(a: &ModelBody, b: &ModelBody, asked: &MapAsked, more: &[Vec3]) -> Result<(MeasuredMap, Vec<Option<f64>>)> {
    let samples = a.body.area_samples(asked.spacing, MAX_POINTS).map_err(|e| failed(&asked.a, e))?;
    let points: Vec<Vec3> = samples.points.iter().map(|s| Vec3::from(s.point)).chain(more.iter().copied()).collect();
    let distances = b.body.side_distances(&points, asked.tolerance).map_err(|e| failed(&asked.b, e))?;
    if super::caller_cancelled() {
        return Err(EngineError::Cancelled(COMMAND.into()));
    }
    let mut distances = distances.into_iter().map(|d| compared(d, asked));
    let mut out =
        MeasuredMap { unsampled_faces: samples.unsampled, points: samples.points.len(), spacing_mm: samples.spacing, ..MeasuredMap::default() };
    let mut sum = 0.0;
    let mut not = NotCompared::default();
    let mut grey = BTreeSet::new();
    for (s, d) in samples.points.iter().zip(distances.by_ref()) {
        let Some(d) = d else {
            // A point of the trims stands for no area: it alone does not list its face.
            if s.area > 0.0 {
                not.area_mm2 += s.area;
                grey.insert(s.face);
            }
            continue;
        };
        out.compared_area_mm2 += s.area;
        sum += s.area * d.signed;
        let largest = if d.signed > 0.0 { &mut out.largest_positive } else { &mut out.largest_negative };
        // The first of those as large but for their rounding, so that the place does not jump.
        if d.signed.abs() > largest.as_ref().map_or(0.0, |l| l.distance_mm.abs()) + ON_SURFACE {
            *largest = Some(LargestDistance { distance_mm: d.signed, at: s.point, closest: d.foot.into(), face: s.face });
        }
    }
    not.faces = grey.into_iter().collect();
    out.not_compared = not;
    out.mean_mm = (out.compared_area_mm2 > 0.0).then(|| sum / out.compared_area_mm2);
    Ok((out, distances.map(|d| d.map(|d| d.signed)).collect()))
}
