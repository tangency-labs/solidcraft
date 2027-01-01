//! Scan Deviation (#36509): a partial scan, a mesh body, coloured by how far each of its vertices
//! lies from the exact faces of a body, as `pointcloud.deviation` measures it
//! ([`super::point_cloud_deviation`]), and on request how far the body lies from the scan. View
//! state only: no geometry changes and no undo step.
//!
//! A measurement belongs to the two bodies as they stood: once either changes or moves, it is not
//! shown any more and the map is measured again.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use cad_geom::across::Across;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::ModelBody;
use solidcraft_doc::progress::Progress;
use solidcraft_geom::Mesh;
use solidcraft_geom::compare::TriangleTree;
use solidcraft_kernel::api::{AreaPart, AreaPlace};
use solidcraft_kernel::{Body, Members};

use super::CommandSpec;
use super::point_cloud_deviation::{self as measuring, Found, Outcome, Sampled, Tally, Target};
use super::surface_analysis::length_mm;
use crate::params::bad;
use crate::schema::point_cloud_deviation::{DeviationSource, PointCloudDeviationResult, ReverseDeviation, ReversePoint};
use crate::schema::scan_deviation::{ScanDeviationParams, ScanDeviationResult};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session, SurfaceAnalysis};

pub(crate) const COMMAND: &str = "inspect.scan_deviation";
const CONTRACT: TypedContract<ScanDeviationParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(COMMAND, "Scan Deviation", crate::checked!("inspect.scan_deviation", scan_deviation))
    .contract(&CONTRACT)
    .output(output_schema_for::<ScanDeviationResult>)
    .at("SKETCH", "INSPECT")
    .icon("compare")
    .noundo()
    .params(
        "mesh: placed mesh body name (the scan); body: CAD body name; faces?: [face index] (default every face; a face set is unsigned); \
         tolerance?: a length (0.0001 to 1000 mm, default 0.1 mm): distances within it have the one middle colour; end?: a length above \
         tolerance: where the colours end (default the largest distance measured); max_samples? (1 to 2000000, default 2000000: a larger scan is measured at every \
         n-th vertex); reverse?: bool also measure from the body to the scan; clear?: true turns the map off. Colours the scan by the distance \
         of its vertices to the body's exact faces, in even steps to either side of the tolerance band, and draws the body see-through; \
         vertices skipped or not measured are hatched, and a part of the body without scan has no colour. In the desktop app it measures \
         beside the window, and Esc stops it. → analysis, mesh, body, faces, tolerance_mm, end_mm, measuring (true: not measured yet), \
         measured: as pointcloud.deviation replies",
    )];

/// The most points of the body's faces measured to the scan.
const REVERSE_POINTS: usize = 20_000;
/// The most points read off the whole body to give a face set its share of [`REVERSE_POINTS`].
const REVERSE_READ: usize = 200_000;
/// How much farther than the scan lies from the body a point of the body may lie from the scan and
/// still have it opposite, as a factor: a scan that leans up to about 25° from the surface.
const LEAN: f64 = 1.1;
/// The most threads the reverse distances run on, and the points between two looks for a stop.
const THREADS: usize = 16;
const CHUNK: usize = 1024;
/// How opaque the body is drawn while the scan is coloured, so that a scan under its surface shows.
const BODY_OPACITY: f64 = 0.25;
/// The most measurements kept: the one shown, and the one before a change, for an undo of it.
const KEPT: usize = 2;

/// A point of the body measured to the scan.
struct BodyPoint {
    face: usize,
    point: Vec3,
    area: f64,
    /// `None` where it could not be measured.
    to_scan: Option<ToScan>,
}

struct ToScan {
    distance: f64,
    /// The scan's nearest point.
    closest: Vec3,
    /// Whether that was scanned off this part of the body ([`measure_reverse`]).
    opposite: bool,
}

/// The distances from a body to a scan, before the tolerance says which count.
pub(super) struct Reverse {
    spacing: f64,
    points: Vec<BodyPoint>,
    unsampled: Vec<usize>,
}

/// Measure from the faces `faces` of `body` (all without a list) to the triangles of the scan; `done`
/// is told how many of [`REVERSE_POINTS`] are. Stops with the work over this thread.
///
/// A point counts as scanned only where the scan's nearest point faces it ([`Across::opposite`]) and
/// no face of the body lies between the two: over a thin plate the scan of its top is about as near
/// to its bottom, which nothing was scanned of.
pub(super) fn measure_reverse(cmd: &str, scan: &ModelBody, body: &Body, faces: Option<&[usize]>, done: &dyn Fn(usize)) -> Result<Reverse> {
    let count = body.face_count();
    let wanted: Vec<bool> = faces.map_or_else(|| vec![true; count], |list| (0..count).map(|f| list.contains(&f)).collect());
    let mut area = 0.0;
    for f in (0..count).filter(|f| wanted.get(*f).copied().unwrap_or(false)) {
        area += body.face_area(f)?.unwrap_or(0.0);
    }
    if !(area.is_finite() && area > 0.0) {
        return Err(bad(cmd, "the area of the body's faces could not be measured"));
    }
    let spacing = (area / REVERSE_POINTS as f64).sqrt();
    let mut out = Reverse { spacing, points: Vec::new(), unsampled: Vec::new() };
    // What rounding alone may put between a point and a scan that lies on it.
    let slack = body.tolerance().max(1e-6);
    let mut next = Some(AreaPlace::default());
    while let Some(from) = next {
        let made = body.area_samples(spacing, REVERSE_READ, AreaPart { from, about: REVERSE_READ }).map_err(|e| stopped_or(cmd, e))?;
        out.spacing = made.spacing;
        let kept = |f: &usize| wanted.get(*f).copied().unwrap_or(false);
        out.unsampled.extend(made.unsampled.into_iter().filter(|f| kept(f)));
        out.points.extend(made.points.into_iter().filter(|p| kept(&p.face)).map(|p| BodyPoint {
            face: p.face,
            point: p.point.into(),
            area: p.area,
            to_scan: None,
        }));
        next = made.next;
    }
    let scan = scan.mesh();
    let tree = TriangleTree::new(&scan);
    // Its way back is to the whole body: a scan of another part of it is not opposite.
    let every: Vec<usize> = (0..count).collect();
    let measure = |p: Vec3, normal: Option<Vec3>| {
        let (distance, triangle) = tree.nearest(p)?;
        let closest = cad_geom::simplify::closest_on_indexed(p, &scan.positions, scan.triangle_indices(), triangle as usize)?;
        let back = solidcraft_kernel::point_closest(closest, body, Members::Faces(&every)).ok()??;
        if !(distance.is_finite() && back.distance.is_finite()) {
            return None;
        }
        let across = Across { point: p, normal, other: closest, back: back.to };
        let mut opposite = across.opposite(LEAN, slack);
        // No face lies nearer to the scan's point than `back`, so none is between without a rest.
        if opposite && distance > back.distance + slack {
            let (from, along) = across.sight()?;
            opposite = body.face_hits_by_ray(from.into(), along.into()).ok()?.iter().all(|hit| hit.distance >= distance - slack);
        }
        Some(ToScan { distance, closest, opposite })
    };
    // About as many points as asked for: the share of them, not their number.
    let (total, mut solved) = (out.points.len().max(1), 0);
    for chunk in out.points.chunks_mut(CHUNK) {
        if super::caller_cancelled() {
            return Err(EngineError::Cancelled(cmd.into()));
        }
        let at: Vec<(usize, Vec3)> = chunk.iter().map(|p| (p.face, p.point)).collect();
        let normals = body.face_normals_at(&at).map_err(|e| stopped_or(cmd, e))?;
        let at: Vec<(Vec3, Option<Vec3>)> = at.into_iter().map(|(_, p)| p).zip(normals).collect();
        let found = solidcraft_kernel::map_on_threads(&at, THREADS, |(p, normal)| measure(*p, *normal));
        chunk.iter_mut().zip(found).for_each(|(p, found)| p.to_scan = found.flatten());
        solved += chunk.len();
        done(solved.saturating_mul(REVERSE_POINTS) / total);
    }
    if super::caller_cancelled() {
        return Err(EngineError::Cancelled(cmd.into()));
    }
    Ok(out)
}

/// The kernel's error `e`, as a stop of command `cmd` where the work over this thread was stopped.
fn stopped_or(cmd: &str, e: solidcraft_kernel::KernelError) -> EngineError {
    if super::caller_cancelled() { EngineError::Cancelled(cmd.into()) } else { e.into() }
}

impl Reverse {
    /// What the reply says of it at `tolerance`.
    pub(super) fn report(&self, tolerance: f64) -> ReverseDeviation {
        let mut tally = Tally::default();
        let (mut failed, mut area, mut scanned, mut bare, mut not_scanned) = (0, 0.0, 0.0, 0.0, 0);
        let mut farthest: Option<ReversePoint> = None;
        for p in &self.points {
            area += p.area;
            let Some(found) = &p.to_scan else {
                failed += 1;
                continue;
            };
            // The scan's nearest point belongs to another part of the body, or this one is past the
            // scan's rim: nothing was scanned here. The tolerance has no say in it, or a wide one
            // would count what was not scanned as within it.
            if !found.opposite {
                not_scanned += 1;
                bare += p.area;
                continue;
            }
            scanned += p.area;
            tally.add(found.distance, p.area, tolerance);
            if farthest.as_ref().is_none_or(|f| found.distance > f.distance_mm) {
                farthest = Some(ReversePoint { face: p.face, point: p.point.into(), closest: found.closest.into(), distance_mm: found.distance });
            }
        }
        ReverseDeviation {
            spacing_mm: self.spacing,
            points: self.points.len(),
            measured: tally.measured,
            failed,
            not_scanned,
            area_mm2: area,
            scanned_area_mm2: scanned,
            not_scanned_area_mm2: bare,
            unsampled_faces: self.unsampled.clone(),
            mean_abs_mm: tally.mean_abs(),
            rms_mm: tally.rms(),
            max_abs_mm: tally.max_abs,
            within_tolerance: tally.within,
            within_tolerance_fraction: tally.within_fraction(),
            farthest,
        }
    }
}

/// A body's exact geometry where it stands.
#[derive(Clone, Debug)]
struct Stand {
    /// [`ModelBody::geometry_key`], for a body that has one.
    key: Option<u64>,
    body: Body,
}

impl Stand {
    fn of(b: &ModelBody) -> Stand {
        Stand { key: b.geometry_key(), body: b.body.clone() }
    }

    fn same(&self, other: &Stand) -> bool {
        (self.key.is_some() && self.key == other.key) || self.body.same(&other.body)
    }
}

/// Whether two bodies still stand as they did.
fn stand(then: &[Stand; 2], now: &[Stand; 2]) -> bool {
    then.iter().zip(now).all(|(then, now)| then.same(now))
}

/// What a map measures.
#[derive(Clone, Debug, PartialEq)]
pub struct ScanAsked {
    /// The scan coloured, a mesh body, by name.
    pub mesh: String,
    /// The body measured to.
    pub body: String,
    /// The faces measured to; every face without a list.
    pub faces: Option<Vec<usize>>,
    /// The most vertices measured.
    pub max_samples: usize,
    /// Whether the body is measured to the scan too.
    pub reverse: bool,
}

/// A map asked for, once.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ScanAsk {
    what: Arc<ScanAsked>,
    /// Tells this asking from another of the same map: a map stopped or refused is measured again
    /// when it is asked for again.
    serial: u64,
}

/// What a vertex of the scan shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScanVertex {
    /// Its distance (mm) and the body's closest point.
    Measured { distance: f64, closest: Vec3 },
    /// The kernel could not measure it.
    Failed,
    /// More vertices than were asked for: it was left out.
    Skipped,
}

/// A map as it was measured and is drawn.
pub struct ScanMap {
    asked: Arc<ScanAsked>,
    /// The scan and the body as they stood.
    stood: [Stand; 2],
    vertices: Vec<ScanVertex>,
    /// The vertex of the scan at each position of [`ScanMap::mesh`].
    vertex_at: Vec<u32>,
    /// The scan's display mesh, which the colours are drawn on.
    pub mesh: Arc<Mesh>,
    /// The distance at each of the mesh's positions, as the viewport colours by:
    /// [`solidcraft_viewport::NOT_SAMPLED`] for a vertex left out,
    /// [`solidcraft_viewport::NOT_MEASURED`] for one that failed.
    pub values: Arc<Vec<f32>>,
    /// Where a ray meets [`ScanMap::mesh`].
    index: solidcraft_geom::MeshIndex,
    result: PointCloudDeviationResult,
    reverse: Option<Reverse>,
    /// The reply last worked out, and its tolerance.
    shown: Mutex<Option<Arc<PointCloudDeviationResult>>>,
}

impl std::fmt::Debug for ScanMap {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ScanMap").field("asked", &self.asked).field("vertices", &self.vertices.len()).finish_non_exhaustive()
    }
}

impl ScanMap {
    /// What was measured, counted at `tolerance`.
    #[must_use]
    pub fn measured(&self, tolerance: f64) -> Arc<PointCloudDeviationResult> {
        let mut shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(kept) = shown.as_ref().filter(|r| r.tolerance_mm.to_bits() == tolerance.to_bits()) {
            return kept.clone();
        }
        let mut tally = Tally::default();
        for v in &self.vertices {
            if let ScanVertex::Measured { distance, .. } = v {
                tally.add(*distance, 1.0, tolerance);
            }
        }
        let made = Arc::new(PointCloudDeviationResult {
            tolerance_mm: tolerance,
            within_tolerance: tally.within,
            within_tolerance_fraction: tally.within_fraction(),
            reverse: self.reverse.as_ref().map(|r| r.report(tolerance)),
            ..self.result.clone()
        });
        *shown = Some(made.clone());
        made
    }

    /// How many vertices the scan has.
    #[must_use]
    pub fn vertex_count(&self) -> usize {
        self.vertices.len()
    }

    /// Whether its distances say which side of the body they lie on.
    #[must_use]
    pub fn signed(&self) -> bool {
        self.result.signed
    }

    /// Whether some vertices were left out, and whether some could not be measured.
    #[must_use]
    pub fn gaps(&self) -> [bool; 2] {
        [self.result.sample_step > 1, self.result.failed > 0]
    }

    /// The vertex nearest where the ray from `origin` along `dir` meets the scan: a corner of the
    /// triangle it meets, with its place on the scan. A measured corner is preferred.
    #[must_use]
    pub fn probe(&self, origin: Vec3, dir: Vec3) -> Option<(Vec3, ScanVertex)> {
        let vertex = |corner: u32| self.vertices.get(*self.vertex_at.get(corner as usize)? as usize).copied();
        let measured = |corner: u32| matches!(vertex(corner), Some(ScanVertex::Measured { .. }));
        let corner = self.index.corner_hit(&self.mesh, origin, dir, measured)?;
        Some((*self.mesh.positions.get(corner as usize)?, vertex(corner)?))
    }

    /// Whether it is the map `asked` of two bodies that stand as in `now`.
    fn is_of(&self, asked: &ScanAsked, now: &[Stand; 2]) -> bool {
        *self.asked == *asked && stand(&self.stood, now)
    }
}

/// How the map on stands.
#[derive(Clone, Debug)]
pub enum ScanStanding {
    Measuring,
    Measured(Arc<ScanMap>),
    /// Stopped by hand, until it is asked for again.
    Stopped,
    /// Why it has no colours.
    Failed(String),
}

/// How the asking of a map ended without one.
#[derive(Clone, Debug)]
enum Ended {
    Stopped,
    Failed(String),
}

#[derive(Default)]
struct Kept {
    maps: Vec<Arc<ScanMap>>,
    /// The asking that ended without a map, by its serial, with the bodies it was for.
    ended: Option<(u64, [Stand; 2], Ended)>,
}

/// The map a session shows and the measurements it kept. A copy shares the measurements.
#[derive(Clone, Default)]
pub struct ScanMapView {
    ask: Option<ScanAsk>,
    kept: Arc<Mutex<Kept>>,
    generation: Arc<AtomicU64>,
}

impl ScanMapView {
    fn lock(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn keep(&self, map: Arc<ScanMap>) {
        let mut kept = self.lock();
        kept.maps.retain(|m| !m.is_of(&map.asked, &map.stood));
        if kept.maps.len() >= KEPT {
            kept.maps.remove(0);
        }
        kept.maps.push(map);
        drop(kept);
        self.generation.fetch_add(1, Ordering::Release);
    }

    fn end(&self, serial: u64, bodies: [Stand; 2], how: Ended) {
        self.lock().ended = Some((serial, bodies, how));
        self.generation.fetch_add(1, Ordering::Release);
    }

    pub(crate) fn ask(&self) -> Option<&ScanAsk> {
        self.ask.as_ref()
    }

    pub(crate) fn show(&mut self, ask: Option<ScanAsk>) {
        self.ask = ask;
    }

    /// Show what `from`, the view of another session of this design, shows, with its measurement.
    pub(crate) fn adopt(&mut self, from: &ScanMapView) {
        self.ask = from.ask.clone();
        let Some(ask) = &self.ask else { return };
        let made = from.lock().maps.iter().rev().find(|m| *m.asked == *ask.what).cloned();
        if let Some(map) = made {
            self.keep(map);
        }
    }
}

fn scan_deviation(s: &mut Session, p: &Value) -> Result<Value> {
    let off = measuring::flag(COMMAND, p, "clear")?.unwrap_or(false);
    let reply = if off { turn_off(s) } else { turn_on(s, p)? };
    serde_json::to_value(reply).map_err(|e| bad(COMMAND, e.to_string()))
}

fn turn_off(s: &mut Session) -> ScanDeviationResult {
    if s.scan_deviation_asked().is_some() {
        s.scan_map.show(None);
        s.analysis = None;
        s.status_analysis_changed(None);
        s.refresh_display();
    }
    ScanDeviationResult::default()
}

/// Show the map `p` asks for. On the window's thread it is measured beside it
/// ([`Session::start_scan_deviation_job`]); elsewhere here, and shown once it is measured, so that a
/// call that is refused or stopped leaves the view as it was.
fn turn_on(s: &mut Session, p: &Value) -> Result<ScanDeviationResult> {
    let name = |key: &str| match p.get(key) {
        Some(Value::String(n)) => Ok(n.clone()),
        _ => Err(bad(COMMAND, format!("`{key}` must be a body name"))),
    };
    let (mesh, body) = (name("mesh")?, name("body")?);
    let length = |key: &str| match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(_) => length_mm(s, p, key, COMMAND).map(Some),
    };
    let (tolerance, end) = (length("tolerance")?.unwrap_or(measuring::TOLERANCE), length("end")?);
    if !(0.0001..=1000.0).contains(&tolerance) {
        return Err(bad(COMMAND, "`tolerance` must be 0.0001 to 1000 mm"));
    }
    if end.is_some_and(|end| !(end > tolerance && end <= 1.0e6)) {
        return Err(bad(COMMAND, "`end` must be more than `tolerance`, and at most 1000000 mm"));
    }
    let limit = measuring::MAX_SAMPLES_LIMIT as f64;
    let max_samples = measuring::number(COMMAND, p, "max_samples", limit, 1.0..=limit)? as usize;
    let reverse = measuring::flag(COMMAND, p, "reverse")?.unwrap_or(false);
    let st = s.world_state()?;
    scan(&st, &mesh)?;
    let faces = measuring::face_list(COMMAND, p, measuring::nominal(COMMAND, &st, &body)?.face_count())?;
    let asked = Arc::new(ScanAsked { mesh, body, faces, max_samples, reverse });
    static ASKED: AtomicU64 = AtomicU64::new(1);
    // Asked again while it is measured, as by a script waiting for it or with another tolerance, it is
    // the same asking: another would start the measuring over.
    let going = s.scan_ask().filter(|ask| ask.what == asked && s.scan_ended(ask).is_none()).cloned();
    let ask = going.unwrap_or_else(|| ScanAsk { what: asked.clone(), serial: ASKED.fetch_add(1, Ordering::Relaxed) });
    let map = s
        .scan_map_of(&asked)
        .map_or_else(|| if crate::on_window_thread() { Ok(None) } else { s.measure_scan(&ask, &|_| {}).map(Some) }, |m| Ok(Some(m)))?;
    s.scan_map.show(Some(ask));
    let analysis = SurfaceAnalysis::Deviation { tolerance, end };
    s.analysis = Some(analysis);
    s.analyses_off(Some(analysis.command()));
    s.status_analysis_changed(Some(crate::status_items::StatusId::SurfaceAnalysis));
    s.refresh_display();
    Ok(ScanDeviationResult {
        analysis: Some(crate::schema::surface_analysis::Analysis::Deviation { tolerance, end }),
        mesh: Some(asked.mesh.clone()),
        body: Some(asked.body.clone()),
        faces: asked.faces.clone(),
        tolerance_mm: Some(tolerance),
        end_mm: s.scan_deviation_end(),
        measuring: map.is_none(),
        measured: map.map(|m| (*m.measured(tolerance)).clone()),
        param_warnings: Vec::new(),
    })
}

/// The mesh body `name` of `st`, with its own vertices and triangles.
fn scan<'a>(st: &'a solidcraft_doc::ModelState, name: &str) -> Result<(&'a ModelBody, &'a [Vec3], &'a [[u32; 3]])> {
    let scan = st.body(name).ok_or_else(|| bad(COMMAND, format!("no body `{name}`")))?;
    let (vertices, triangles) = scan.body.triangle_mesh().ok_or_else(|| bad(COMMAND, format!("`{name}` is not a mesh body")))?;
    Ok((scan, vertices, triangles))
}

/// How many points the map `asked` measures: the vertices sampled, and the body's on the way back.
fn points_of(st: &solidcraft_doc::ModelState, asked: &ScanAsked) -> usize {
    let vertices = st.body(&asked.mesh).and_then(|b| b.body.triangle_mesh()).map_or(0, |(v, _)| v.len());
    let sampled = vertices.div_ceil(measuring::sample_step(vertices, asked.max_samples));
    sampled + if asked.reverse { REVERSE_POINTS } else { 0 }
}

/// Measure the map `asked` of the bodies of `st`; `done` is told how many of [`points_of`] are.
fn measure(st: &solidcraft_doc::ModelState, asked: &Arc<ScanAsked>, done: &dyn Fn(usize)) -> Result<ScanMap> {
    let (scan, vertices, triangles) = scan(st, &asked.mesh)?;
    let nominal = st.body(&asked.body).ok_or_else(|| bad(COMMAND, format!("no body `{}`", asked.body)))?;
    let body = measuring::nominal(COMMAND, st, &asked.body)?;
    let count = body.face_count();
    if asked.faces.iter().flatten().any(|f| *f >= count) {
        return Err(bad(COMMAND, format!("`{}` has not all the faces chosen any more", asked.body)));
    }
    let members = asked.faces.clone().unwrap_or_else(|| (0..count).collect());
    let signed = asked.faces.is_none() && super::inspect::encloses_volume(body);
    let target = Target { name: &asked.body, body, members: &members, signed };
    let step = measuring::sample_step(vertices.len(), asked.max_samples);
    let indices: Vec<usize> = (0..vertices.len()).step_by(step).collect();
    let outcomes = target.measure(COMMAND, &indices, &|i| vertices.get(i).copied(), done)?;
    let mesh = scan.mesh();
    let vertex_at = vertex_at(vertices.len(), triangles, &mesh)?;
    let reverse = |n: usize| done(indices.len() + n);
    let reverse = asked.reverse.then(|| measure_reverse(COMMAND, scan, body, asked.faces.as_deref(), &reverse)).transpose()?;
    let sampled = Sampled {
        source: DeviationSource::Mesh { mesh: asked.mesh.clone(), mesh_vertices: vertices.len() },
        body: asked.body.clone(),
        faces: asked.faces.clone(),
        tolerance: measuring::TOLERANCE,
        step,
        worst: measuring::WORST,
        warnings: Vec::new(),
    };
    let result = sampled.report(&target, &indices, &outcomes);
    let mut shown = vec![ScanVertex::Skipped; vertices.len()];
    for (i, outcome) in indices.iter().zip(outcomes) {
        if let Some(v) = shown.get_mut(*i) {
            *v = match outcome {
                Outcome::Measured(Found { value, closest, .. }) => ScanVertex::Measured { distance: value, closest },
                Outcome::Failed(_) => ScanVertex::Failed,
            };
        }
    }
    let value = |i: &u32| match shown.get(*i as usize) {
        Some(ScanVertex::Measured { distance, .. }) => *distance as f32,
        Some(ScanVertex::Failed) => solidcraft_viewport::NOT_MEASURED,
        Some(ScanVertex::Skipped) | None => solidcraft_viewport::NOT_SAMPLED,
    };
    let values = Arc::new(vertex_at.iter().map(value).collect());
    Ok(ScanMap {
        asked: asked.clone(),
        stood: [Stand::of(scan), Stand::of(nominal)],
        vertices: shown,
        vertex_at,
        index: solidcraft_geom::MeshIndex::new(&mesh),
        mesh,
        values,
        result,
        reverse,
        shown: Mutex::new(None),
    })
}

/// The vertex, of `count`, at each position of the display mesh `mesh` of a mesh body with
/// `triangles`: the display mesh has three positions of its own for each triangle, in order, and
/// leaves out a triangle that names a vertex there is none of.
fn vertex_at(count: usize, triangles: &[[u32; 3]], mesh: &Mesh) -> Result<Vec<u32>> {
    let at: Vec<u32> = triangles.iter().filter(|t| t.iter().all(|i| (*i as usize) < count)).flatten().copied().collect();
    if at.len() == mesh.positions.len() {
        Ok(at)
    } else {
        Err(EngineError::Other(format!("{COMMAND}: the scan's display mesh does not follow its triangles")))
    }
}

impl Session {
    /// What the map on now measures; `None` while none is on.
    #[must_use]
    pub fn scan_deviation_asked(&self) -> Option<&ScanAsked> {
        self.scan_ask().map(|ask| &*ask.what)
    }

    pub(crate) fn scan_ask(&self) -> Option<&ScanAsk> {
        matches!(self.analysis, Some(SurfaceAnalysis::Deviation { .. })).then_some(self.scan_map.ask()).flatten()
    }

    /// The two bodies of `asked` as they stand; the error names the one missing.
    fn scan_stands(&self, asked: &ScanAsked) -> std::result::Result<[Stand; 2], String> {
        let st = self.world_state().map_err(|e| e.to_string())?;
        let of = |name: &str| st.body(name).map(Stand::of).ok_or_else(|| format!("no body `{name}`"));
        Ok([of(&asked.mesh)?, of(&asked.body)?])
    }

    /// The map `asked`, if it was measured on the bodies as they stand: never measures.
    fn scan_map_of(&self, asked: &ScanAsked) -> Option<Arc<ScanMap>> {
        let now = self.scan_stands(asked).ok()?;
        self.scan_map.lock().maps.iter().find(|m| m.is_of(asked, &now)).cloned()
    }

    /// The map `ask`, measured here and kept.
    fn measure_scan(&self, ask: &ScanAsk, done: &dyn Fn(usize)) -> Result<Arc<ScanMap>> {
        let st = self.world_state()?;
        let map = Arc::new(measure(&st, &ask.what, done)?);
        self.scan_map.keep(map.clone());
        Ok(map)
    }

    /// The map on now, if it is measured: never measures, so the window's thread can ask each frame.
    #[must_use]
    pub fn scan_deviation_kept(&self) -> Option<Arc<ScanMap>> {
        self.scan_map_of(self.scan_deviation_asked()?)
    }

    /// The colours body `name` is drawn in, while a map of it is on: on the window's thread only
    /// what is kept is answered, elsewhere it is measured here.
    #[must_use]
    pub fn scan_deviation_on(&self, name: &str) -> Option<Arc<ScanMap>> {
        let ask = self.scan_ask().filter(|ask| ask.what.mesh == name)?;
        let kept = self.scan_map_of(&ask.what);
        if kept.is_some() || crate::on_window_thread() || self.scan_ended(ask).is_some() { kept } else { self.measure_scan(ask, &|_| {}).ok() }
    }

    /// How opaque body `name` is drawn for the map on: the body measured to is see-through.
    #[inline]
    pub(crate) fn scan_deviation_opacity(&self, name: &str) -> f64 {
        if self.scan_deviation_asked().is_some_and(|asked| asked.body == name) { BODY_OPACITY } else { 1.0 }
    }

    /// Whether the map on draws body `name` see-through.
    #[must_use]
    pub fn scan_deviation_behind(&self, name: &str) -> bool {
        self.scan_deviation_opacity(name) < 1.0
    }

    /// Where the map's colours end (mm): as asked, else at the largest distance measured, and never
    /// closer to the tolerance than twice it. `None` while no map is on, or until it is measured.
    #[must_use]
    pub fn scan_deviation_end(&self) -> Option<f64> {
        let Some(SurfaceAnalysis::Deviation { tolerance, end }) = self.analysis else { return None };
        end.or_else(|| Some(self.scan_deviation_kept()?.result.max_abs_mm.unwrap_or(0.0).max(2.0 * tolerance)))
    }

    /// Changes whenever a measurement is kept, stopped or refused, here or on a worker.
    #[must_use]
    pub fn scan_deviation_generation(&self) -> u64 {
        self.scan_map.generation.load(Ordering::Acquire)
    }

    /// How the asking `ask` ended without a map, for the bodies as they stand.
    fn scan_ended(&self, ask: &ScanAsk) -> Option<Ended> {
        let now = self.scan_stands(&ask.what).ok()?;
        let kept = self.scan_map.lock();
        let (_, _, how) = kept.ended.as_ref().filter(|(serial, stood, how)| {
            // Stopped by hand it stays, whatever changes: the changed bodies may be as slow.
            *serial == ask.serial && (matches!(how, Ended::Stopped) || stand(stood, &now))
        })?;
        Some(how.clone())
    }

    /// How the map on stands; `None` while none is on.
    #[must_use]
    pub fn scan_deviation_standing(&self) -> Option<ScanStanding> {
        let ask = self.scan_ask()?;
        if let Err(why) = self.scan_stands(&ask.what) {
            return Some(ScanStanding::Failed(why));
        }
        if let Some(map) = self.scan_map_of(&ask.what) {
            return Some(ScanStanding::Measured(map));
        }
        Some(match self.scan_ended(ask) {
            Some(Ended::Stopped) => ScanStanding::Stopped,
            Some(Ended::Failed(why)) => ScanStanding::Failed(why),
            None => ScanStanding::Measuring,
        })
    }

    /// Measure the map on now on a worker thread, so the window keeps drawing. `None` when there is
    /// nothing to measure or no thread to measure on (the browser, which measures here).
    #[must_use]
    pub fn start_scan_deviation_job(&self) -> Option<ScanDeviationJob> {
        self.start_scan_deviation_job_after(|| {})
    }

    /// [`Session::start_scan_deviation_job`], the worker calling `ready` before it measures: what a
    /// test holds it with.
    #[doc(hidden)]
    #[must_use]
    pub fn start_scan_deviation_job_after(&self, ready: impl FnOnce() + Send + 'static) -> Option<ScanDeviationJob> {
        let ask = self.scan_ask()?;
        if !matches!(self.scan_deviation_standing(), Some(ScanStanding::Measuring)) {
            return None;
        }
        let st = self.world_state().ok()?;
        let of = self.scan_stands(&ask.what).ok()?;
        let total = points_of(&st, &ask.what);
        let what = ask.what.clone();
        ScanDeviationJob::start(ask.clone(), of, total, self.scan_map.clone(), move |done| {
            ready();
            measure(&st, &what, done)
        })
    }
}

/// A map measuring on a worker thread ([`Session::start_scan_deviation_job`]).
#[derive(Debug)]
pub struct ScanDeviationJob {
    /// Watches the work: its cancel stops it at the next check.
    pub progress: Arc<Progress>,
    ask: ScanAsk,
    /// The bodies it measures.
    of: [Stand; 2],
    done: Arc<AtomicUsize>,
    total: usize,
    finished: Arc<AtomicBool>,
    end: Arc<Mutex<End>>,
}

/// How a job ends: stopped or with its outcome kept, whichever comes first.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum End {
    #[default]
    Open,
    /// Stopped, by hand or because nothing wants it any more.
    Stopped {
        by_hand: bool,
    },
    Kept,
}

impl ScanDeviationJob {
    /// Run `measuring`, which is told where to count the points it has done.
    fn start(
        ask: ScanAsk,
        of: [Stand; 2],
        total: usize,
        view: ScanMapView,
        measuring: impl FnOnce(&dyn Fn(usize)) -> Result<ScanMap> + Send + 'static,
    ) -> Option<ScanDeviationJob> {
        let job = ScanDeviationJob {
            progress: Arc::new(Progress::default()),
            ask: ask.clone(),
            of: of.clone(),
            done: Arc::default(),
            total,
            finished: Arc::default(),
            end: Arc::default(),
        };
        let (progress, done, finished, end) = (job.progress.clone(), job.done.clone(), job.finished.clone(), job.end.clone());
        let work = move || {
            let made = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                solidcraft_doc::progress::watch_nested(Some(progress), || measuring(&|n| done.store(n, Ordering::Relaxed)))
            }));
            // Held while the outcome is kept: a stop comes before it, and nothing is kept, or after.
            let mut end = end.lock().unwrap_or_else(PoisonError::into_inner);
            match (*end, made) {
                (End::Stopped { by_hand: true }, _) => view.end(ask.serial, of, Ended::Stopped),
                (End::Stopped { .. }, _) | (_, Ok(Err(EngineError::Cancelled(_)))) => {}
                (_, Ok(Ok(map))) => view.keep(Arc::new(map)),
                (_, Ok(Err(e))) => view.end(ask.serial, of, Ended::Failed(e.to_string())),
                (_, Err(_)) => view.end(ask.serial, of, Ended::Failed(format!("{COMMAND}: the measuring failed"))),
            }
            if *end == End::Open {
                *end = End::Kept;
            }
            drop(end);
            finished.store(true, Ordering::Release);
        };
        if cfg!(target_arch = "wasm32") {
            work();
            return None;
        }
        let spawned = std::thread::Builder::new().name("scan deviation".into()).spawn(solidcraft_kernel::held_kernel::carrying(work));
        spawned.ok().map(|_| job)
    }

    /// Whether `s` still shows the map this measures, of the bodies as they stood.
    #[must_use]
    pub fn wanted(&self, s: &Session) -> bool {
        s.scan_ask() == Some(&self.ask) && s.scan_stands(&self.ask.what).is_ok_and(|now| stand(&self.of, &now))
    }

    /// Points measured of how many.
    #[must_use]
    pub fn steps(&self) -> (usize, usize) {
        (self.done.load(Ordering::Relaxed).min(self.total), self.total)
    }

    /// Whether the worker is done: measured, stopped or refused.
    #[must_use]
    pub fn finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }

    /// Stop at the kernel's next check; `false` when it is too late, the outcome being kept already.
    /// Stopped `by_hand`, the map is not measured until it is asked for again.
    pub fn cancel(&self, by_hand: bool) -> bool {
        let mut end = self.end.lock().unwrap_or_else(PoisonError::into_inner);
        *end = match *end {
            End::Kept => return false,
            End::Open => End::Stopped { by_hand },
            End::Stopped { by_hand: before } => End::Stopped { by_hand: before || by_hand },
        };
        self.progress.cancel();
        true
    }
}

#[cfg(test)]
#[path = "scan_deviation_tests.rs"]
mod tests;
