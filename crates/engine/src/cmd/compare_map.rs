//! Compare Bodies as colours (#40207): the first body coloured by its distance to the second, with
//! the largest on each side marked. The distances are the kernel's, from points of one body's
//! exact faces to the other's exact faces, with their sides
//! ([`solidcraft_kernel::Body::side_distances`]); nothing here reads a mesh. What the view draws
//! them on is in [`shown`], and two edges or sketch curves in place of the bodies in [`curves`].
//! View state only: no geometry changes and no undo step.

use std::collections::BTreeSet;

use serde_json::Value;
use solidcraft_doc::ModelBody;
use solidcraft_kernel::KernelError;
use solidcraft_kernel::api::SideDistance;
use solidcraft_kernel::api::record::Vec3;

use crate::params::bad;
use crate::schema::compare_curves::{CurveDistances, CurvesReply};
use crate::schema::compare_map::{DistanceMap, LargestDistance, MapReply, MapSettings, MeasuredMap, NotCompared};
use crate::{EngineError, InspectState, Result, Session, SurfaceAnalysis};

mod curves;
mod shown;

pub use curves::{CurvePick, CurveShade, ShownCurves};
pub(crate) use shown::DistanceAsk;
pub use shown::{Asked, DistanceEnd, DistanceJob, DistanceView, ShownDistances};

pub(super) const COMMAND: &str = "inspect.compare";

/// About the most points of `a` one map measures: each is a closest-point solve against the
/// other body's faces, so this is what bounds its time.
const MAX_POINTS: usize = 20_000;
/// A distance under this (mm) is on neither side: the rounding of a point on the surface.
const ON_SURFACE: f64 = 1e-6;

/// What a map measures: everything but the colours it is shown in. Two bodies, by name, or two
/// curves.
#[derive(Clone, Debug, PartialEq)]
pub struct MapAsked<T = String> {
    /// The body or curve coloured.
    pub a: T,
    /// The one measured to.
    pub b: T,
    /// The farthest `b` counts as opposite (mm), if it has a limit.
    pub within: Option<f64>,
    /// How far past a free edge of `b`, or an end of a curve, a point still counts as opposite it
    /// (mm).
    pub tolerance: f64,
    /// How far apart the points are (mm).
    pub spacing: f64,
}

impl<T> MapAsked<T> {
    /// Whether `other` measures alike, whichever bodies or curves it names.
    fn measures_like(&self, other: &MapAsked<T>) -> bool {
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

/// The reply of a call that looks for no regions: `clear` turns the map off, `map.only` shows it
/// alone, and two curves have none. `None` for every other call.
pub(super) fn alone(s: &mut Session, p: &Value) -> Result<Option<Value>> {
    let reply = if clears(p)? {
        turn_off(s, Session::next_analysis_choice());
        serde_json::to_value(MapReply { map: None, param_warnings: Vec::new() })
    } else {
        let map = settings(p)?;
        let st = s.world_state()?;
        if let Some([a, b]) = curves::picked(s, &st, p, map.is_some())? {
            serde_json::to_value(CurvesReply { curves: show_curves(s, p, map, a, b)?, param_warnings: Vec::new() })
        } else if map.is_some_and(|m| m.only) {
            let (a, b) = super::compare::pair(s, &st, p, COMMAND)?;
            serde_json::to_value(MapReply { map: show(s, p, &a, &b)?, param_warnings: Vec::new() })
        } else {
            return Ok(None);
        }
    };
    reply.map(Some).map_err(|e| bad(COMMAND, e.to_string()))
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

/// Measure curve `a` against curve `b`, and with `map` show the distances in the view. As for
/// bodies, the map is not measured on the window's thread.
fn show_curves(s: &mut Session, p: &Value, map: Option<MapSettings>, a: CurvePick, b: CurvePick) -> Result<CurveDistances> {
    if p.get("color").is_some_and(|c| !matches!(c, Value::Null | Value::Bool(false))) {
        return Err(bad(COMMAND, "`color` colours the faces of bodies: for two curves, `map` shows the distance in the view"));
    }
    let named = [&a, &b].map(CurvePick::named);
    let shown = if let Some(map) = map {
        let ask = ask_curves(s, p, map, a, b)?;
        let measured = if crate::on_window_thread() { None } else { Some(s.measure_curves(&ask)?) };
        turn_on(s, ask, map.range_mm);
        measured.or_else(|| s.curves_kept())
    } else {
        let asked = asked(p, None, a, b)?;
        Some(std::sync::Arc::new(ShownCurves::measure(&*s.world_state()?, std::sync::Arc::new(asked))?))
    };
    let [a, b] = named;
    Ok(CurveDistances {
        a,
        b,
        range_mm: map.and_then(|_| s.distance_range()),
        within_mm: map.and_then(|m| m.within_mm),
        measuring: shown.is_none(),
        measured: shown.map(|m| m.measured.clone()),
    })
}

/// What to measure of `a` against `b`, with the settings in `p`.
fn asked<T>(p: &Value, within: Option<f64>, a: T, b: T) -> Result<MapAsked<T>> {
    let tolerance = super::compare::number(COMMAND, p, "tolerance", 0.01, 0.001..=10.0)?;
    let spacing = super::compare::number(COMMAND, p, "spacing", 0.5, 0.01..=1000.0)?;
    Ok(MapAsked { a, b, within, tolerance, spacing })
}

/// Ask for the map of curve `a` against curve `b`: nothing is measured or shown yet.
fn ask_curves(s: &Session, p: &Value, map: MapSettings, a: CurvePick, b: CurvePick) -> Result<DistanceAsk> {
    let asked = asked(p, map.within_mm, a, b)?;
    let st = s.world_state()?;
    asked.a.check(&st)?;
    asked.b.check(&st)?;
    Ok(s.ask_distances(Asked::Curves(asked.into())))
}

/// Ask for the map of body `a` against body `b`: nothing is measured or shown yet.
fn ask(s: &Session, p: &Value, map: MapSettings, a: &str, b: &str) -> Result<DistanceAsk> {
    let asked = asked(p, map.within_mm, a.to_string(), b.to_string())?;
    let st = s.world_state()?;
    for name in [a, b] {
        exact(st.body(name).ok_or_else(|| bad(COMMAND, format!("no body `{name}`")))?, name)?;
    }
    Ok(s.ask_distances(Asked::Bodies(asked.into())))
}

/// Refuse body `name` where a map is asked for and it has no exact faces to measure between.
fn exact(body: &solidcraft_doc::ModelBody, name: &str) -> Result<()> {
    if body.body.is_mesh() { Err(bad(COMMAND, no_exact_faces(name))) } else { Ok(()) }
}

/// Refuse what the map the parameters `p` ask for of `bodies` can't be measured of, before anything
/// is worked out for the rest of the reply.
pub(super) fn check(p: &Value, bodies: [(&str, &solidcraft_doc::ModelBody); 2]) -> Result<()> {
    if settings(p)?.is_some() {
        for (name, body) in bodies {
            exact(body, name)?;
        }
    }
    Ok(())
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

/// Turn the colours off, if they are on: another analysis stays as it is. `choice` is when that was
/// chosen ([`Session::next_analysis_choice`]), which counts though none was on: an answer to a
/// call before it turns none on.
fn turn_off(s: &mut Session, choice: u64) {
    if matches!(s.analysis, Some(SurfaceAnalysis::Distance { .. })) {
        s.analysis = None;
        s.status_analysis_changed(None);
        s.refresh_display();
    }
    s.analysis_choice = choice;
    s.distances.turned_off(choice);
}

impl Session {
    /// Turn on the map an `inspect.compare` answered on a copy of this session asks for, or off
    /// the one it clears, so that the view of this one follows: a copy shares what is measured.
    /// For an answer taken while the design is still as the copy read it;
    /// [`Session::show_compared`] takes a later one.
    pub fn show_compare_map(&mut self, params: &Value) {
        if clears(params).is_ok_and(|clear| clear) {
            return turn_off(self, Session::next_analysis_choice());
        }
        let Ok(Some(map)) = settings(params) else { return };
        let Ok(st) = self.world_state() else { return };
        let ask = match curves::picked(self, &st, params, true) {
            Ok(Some([a, b])) => ask_curves(self, params, map, a, b),
            Ok(None) => super::compare::pair(self, &st, params, COMMAND).and_then(|(a, b)| ask(self, params, map, &a, &b)),
            Err(e) => Err(e),
        };
        if let Ok(ask) = ask {
            turn_on(self, ask, map.range_mm);
        }
    }

    /// Show what an `inspect.compare` with `params` showed on a copy of this session, which showed
    /// `copy` once it had answered: its map, of the same bodies or curves under their names now, or none
    /// where it cleared the map. `choice` is when it was asked
    /// ([`Session::next_analysis_choice`]): what was chosen in the view since stays.
    pub fn show_compared(&mut self, params: &Value, copy: &InspectState, choice: u64) {
        if self.analysis_choice > choice {
            return;
        }
        if clears(params).is_ok_and(|clear| clear) {
            return turn_off(self, choice);
        }
        if settings(params).is_ok_and(|map| map.is_some())
            && let Some(SurfaceAnalysis::Distance { range }) = copy.analysis
            && let Some(ask) = copy.distances.clone()
        {
            let ask = self.distances_since(ask, &copy.source);
            turn_on(self, ask, range);
            self.analysis_choice = choice;
        }
    }

    /// When a call on this copy of `live` turned the map off, where nothing was chosen in `live`
    /// since. The copy starts without the map shown there, so only its call says so.
    pub(crate) fn map_cleared_for(&self, live: &Session) -> Option<u64> {
        Some(self.distances.off()).filter(|choice| *choice > live.analysis_choice.max(live.distances.off()))
    }

    /// Turn the map off, as a call on a copy of this session did at `choice`.
    pub(crate) fn clear_map(&mut self, choice: u64) {
        turn_off(self, choice);
    }

    /// The distances the colours run between (mm): those asked for, else as far as the largest
    /// distance measured, the same both ways for bodies and from zero for curves. `None` while no
    /// map is on, or a fitted one is still being measured.
    #[must_use]
    pub fn distance_range(&self) -> Option<[f64; 2]> {
        let Some(SurfaceAnalysis::Distance { range }) = self.analysis else { return None };
        range.or_else(|| self.distances_kept().map(|m| fitted(&m))).or_else(|| {
            let m = self.curves_kept()?;
            Some([0.0, m.measured.largest.as_ref().map_or(0.0, |l| l.distance_mm).max(m.asked.tolerance)])
        })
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
