//! `assembly.stability` (#24559): the support polygon of an assembly's contacts, its centre of
//! mass over it, and the margin — now, or at every sample of a motion study. The statics beside
//! `assembly.mass_properties`, using its masses and centres of mass; the study plays as
//! `motion.play` plays it, so closed loops follow on their branch.
//!
//! The support polygon is the convex hull of the contacts, and the margin is the shortest
//! distance from the centre of mass to an edge of it (negative outside): the classic static
//! answer, which a rigid chassis makes exact. The tilt that tips the assembly is the angle
//! from vertical about the nearest edge, `atan(margin / height)`.

use cad_geom::det::DetMath;
use serde_json::Value;

use super::CommandSpec;
use super::joints::occurrence_id;
use super::mass_properties::assembly;
use super::motion::analysis::{play, samples};
use super::motion::{resolve_study, study_index};
use crate::params::bad;
use crate::schema::assembly_stability::{StabilityParams, StabilityResult, StabilitySample, TipInfo};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CMD: &str = "assembly.stability";
const CONTRACT: TypedContract<StabilityParams> = TypedContract::new();
/// Contacts one check takes at most.
const MAX_CONTACTS: usize = 16;

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new(CMD, "Stability", crate::checked!("assembly.stability", run))
    .at("SOLID", "INSPECT")
    .icon("measure")
    .read_only()
    .noundo()
    .contract(&CONTRACT)
    .output(output_schema_for::<StabilityResult>)
    .params(
        "contacts: [{occurrence: id|name, point: [x,y,z]} (a point of that occurrence's own frame, moving with it — a wheel's contact is its own [0, 0, −r]) \
         or {point: [x,y,z]} (world, mm)], 2 to 16 of them; study?: id|name (a motion study: the margin at every sample of it, default the pose now); \
         samples?: 3…1000 along the study (default the study's steps + 1); payload?: {mass_kg (> 0), occurrence?: id|name, point: [x,y,z]} (a mass that \
         joins the answer, its point in that occurrence's own frame with `occurrence`, else world, mm) → mass_kg (payload included), com [x,y,z] (world mm), \
         polygon [[x,y]…] (the contacts' convex hull, counter-clockwise, ground mm), margin_mm (the shortest distance from the centre of mass to an edge \
         of the polygon, negative outside), stable (the centre of mass lies inside), tip? (the tilt from vertical about the nearest edge that tips it, \
         degrees: omitted when already outside or the centre of mass is not above the contacts), samples (with a study: {step, com, margin_mm, stable} at every \
         sample), warnings. Read-only: the design does not move",
    )];

/// A point that belongs to an occurrence (its own frame) or to the world.
struct Anchored {
    occurrence: Option<u64>,
    local: [f64; 3],
}

fn run(s: &mut Session, p: &Value) -> Result<Value> {
    let report = evaluate(s, p, None)?;
    serde_json::to_value(report).map_err(|e| EngineError::Other(e.to_string()))
}

/// Display data from the same calculation as the command. A study frame is a scratch
/// copy at the actual sample, including the preceding solves and any model keys.
#[derive(Default)]
pub struct Inspection {
    pub report: StabilityResult,
    pub contacts: Vec<[f64; 3]>,
    pub ground: f64,
    pub edge: Option<[[f64; 2]; 2]>,
    pub foot: Option<[f64; 2]>,
    pub incomplete: bool,
    pub frame: Option<Session>,
}

/// World placement with the same unit axes as the contact and payload coordinates in
/// the mass report, even for an occurrence with a scale factor.
pub fn contact_frame(doc: &crate::doc::Document, id: u64) -> crate::doc::Mat {
    let mut m = crate::doc::joints::occurrence_world(doc, id);
    let frame = super::mass_properties::frame_of(&m);
    for (column, axis) in m.iter_mut().zip([frame.x, frame.y, frame.z]) {
        column[..3].copy_from_slice(&axis);
    }
    m
}

/// Inspect the current pose or one recorded sample without moving the design.
///
/// # Errors
/// As for `assembly.stability`, or if the requested sample was never reached.
pub fn inspect(s: &Session, p: &Value, sample: Option<usize>) -> Result<Inspection> {
    if s.provisional || s.live_drag_open() || s.pending_poses.is_some() || !s.pending_moves.is_empty() || s.drag_preview.is_some() {
        return Err(bad(CMD, "finish the pending move or rebuild before checking stability"));
    }
    let mut view = Inspection::default();
    let mut report = evaluate(s, p, Some((&mut view, sample)))?;
    if sample.is_some() {
        let frame = view.frame.take().ok_or_else(|| bad(CMD, "the study did not reach this sample"))?;
        let mut pose = p.clone();
        if let Some(fields) = pose.as_object_mut() {
            fields.remove("study");
            fields.remove("samples");
        }
        let mut shown = evaluate(&frame, &pose, Some((&mut view, None)))?;
        shown.samples = report.samples;
        for warning in report.warnings {
            if !shown.warnings.contains(&warning) {
                shown.warnings.push(warning);
            }
        }
        report = shown;
        view.frame = Some(frame);
    }
    view.report = report;
    Ok(view)
}

fn stale_model(s: &Session) -> bool {
    s.model.results.iter().any(|r| !r.skipped && (r.stale || r.error.is_some()))
}

fn evaluate(s: &Session, p: &Value, mut display: Option<(&mut Inspection, Option<usize>)>) -> Result<StabilityResult> {
    let params: StabilityParams = serde_json::from_value(p.clone()).map_err(|e| bad(CMD, e.to_string()))?;
    if params.contacts.len() < 2 || params.contacts.len() > MAX_CONTACTS {
        return Err(bad(CMD, format!("`contacts` must list 2 to {MAX_CONTACTS} of them")));
    }
    let raw_contacts = p.get("contacts").and_then(Value::as_array).ok_or_else(|| bad(CMD, "`contacts` must list 2 to 16 of them"))?;
    let contacts: Vec<Anchored> = params
        .contacts
        .iter()
        .zip(raw_contacts)
        .map(|(c, raw)| {
            let point = c.point;
            let occurrence = match (&c.occurrence, raw.get("occurrence")) {
                (Some(_), Some(v)) => Some(occurrence_id(s, Some(v), CMD)?),
                _ => None,
            };
            Ok(Anchored { occurrence, local: point })
        })
        .collect::<Result<_>>()?;
    let mut payload = None;
    if let (Some(pl), Some(raw)) = (params.payload.as_ref(), p.get("payload")) {
        let mass = pl.mass_kg;
        if !(mass.is_finite() && mass > 0.0 && mass < 1e12) {
            return Err(bad(
                CMD,
                if mass.is_finite() && mass > 0.0 {
                    "`payload.mass_kg` must be a number of kg above 0 and below 1e12"
                } else {
                    "`payload.mass_kg` must be a positive number of kg"
                },
            ));
        }
        let occurrence = match (&pl.occurrence, raw.get("occurrence")) {
            (Some(_), Some(v)) => Some(occurrence_id(s, Some(v), CMD)?),
            _ => None,
        };
        let local = pl.point.unwrap_or([0.0, 0.0, 0.0]);
        if occurrence.is_none() && pl.point.is_none() {
            return Err(bad(CMD, "a payload without an occurrence needs its `point` in the world"));
        }
        payload = Some((mass, Anchored { occurrence, local }));
    }

    // The answer at the pose now.
    let (com, mass_kg, contact_points, mut warnings) = at_pose(s, &contacts, payload.as_ref())?;
    let mut flat: Vec<[f64; 2]> = contact_points.iter().map(|p| [p[0], p[1]]).collect();
    flat.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    flat.dedup();
    if flat.len() < 2 {
        return Err(bad(CMD, "the contacts must be two different points on the ground"));
    }
    let (polygon, margin, stable, nearest) = polygon_and_margin(&contact_points, com);
    append_contact_warnings(&contact_points, &polygon, &mut warnings);
    if let Some((view, _)) = &mut display {
        view.incomplete |= stale_model(s) || !warnings.is_empty() || polygon.len() < 3 || payload.as_ref().is_some_and(|(kg, _)| mass_kg <= *kg);
        view.edge = None;
        view.foot = None;
        view.contacts.clone_from(&contact_points);
        view.ground = ground_height(&contact_points);
        if let Some(i) = nearest {
            let a = polygon[i];
            let b = polygon[(i + 1) % polygon.len()];
            view.edge = Some([a, b]);
            view.foot = Some(distance_to_segment([com[0], com[1]], a, b).1);
        }
    }
    let tip = tip_about(com, &contact_points, &polygon, margin, stable, nearest, &mut warnings);
    let mut out = StabilityResult { mass_kg, com, polygon, margin_mm: margin, stable, tip, ..StabilityResult::default() };
    out.warnings = warnings;

    // With a study: the margin at every sample.
    if params.samples.is_some() && params.study.is_none() {
        return Err(bad(CMD, "`samples` needs a `study`"));
    }
    if params.study.is_some() {
        let raw = s.doc.assembly.studies.get(study_index(s, p, CMD)?).cloned().ok_or_else(|| bad(CMD, "study"))?;
        if display.is_some() && !raw.has_model_keys() && raw.keys.iter().all(|key| key.points.is_empty()) {
            return Err(bad(CMD, "the study has no motion keys"));
        }
        let m = if raw.has_model_keys() { raw } else { resolve_study(s, &raw, CMD)? };
        let n = samples(p, &m, 3, CMD)?;
        let mut sample_rows: Vec<StabilitySample> = Vec::with_capacity(n);
        let stopped = play(s, &m, n, false, CMD, |t, k, rebuilt| {
            if display.is_some() && t.stop_token().is_stopped() {
                return Err(bad(CMD, "stability check cancelled"));
            }
            let (com, mass, points, mut notes) = at_pose(t, &contacts, payload.as_ref())?;
            let (polygon, margin, stable, _) = polygon_and_margin(&points, com);
            if let Some((view, selected)) = &mut display {
                append_contact_warnings(&points, &polygon, &mut notes);
                let missing_mass = payload.as_ref().is_some_and(|(kg, _)| mass <= *kg);
                view.incomplete |= polygon.len() < 3 || !notes.is_empty() || missing_mass || (rebuilt && stale_model(t));
                if !notes.is_empty() && out.warnings.is_empty() {
                    out.warnings.push(format!("sample {k}: {}", notes.join(", ")));
                }
                if *selected == Some(k) {
                    view.frame = Some(t.scratch());
                }
            }
            sample_rows.push(StabilitySample {
                step: f64::from(m.steps) * k as f64 / n.saturating_sub(1).max(1) as f64,
                com,
                margin_mm: margin,
                stable,
            });
            Ok(true)
        })?;
        if let Some((view, _)) = &mut display {
            if !stopped.unmoved.is_empty() {
                out.warnings.push("one or more keyed joints could not move".into());
            }
            view.incomplete |= stopped.stop.stopped_at.is_some() || !stopped.unmoved.is_empty() || sample_rows.len() != n;
        }
        if let Some(at) = stopped.stop.stopped_at {
            out.warnings.push(format!("the study stopped at sample {at}: a loop could not close"));
        }
        out.samples = sample_rows;
    }

    Ok(out)
}

/// The assembly's centre of mass and mass (payload included) and the contacts in the world, at
/// the pose `s` is in, with the mass-properties walk's warnings.
fn at_pose(s: &Session, contacts: &[Anchored], payload: Option<&(f64, Anchored)>) -> Result<([f64; 3], f64, Vec<[f64; 3]>, Vec<String>)> {
    let doc = s.doc.active_assembly();
    let state = s.model.state();
    let mass = assembly(&doc, &state, false)?;
    let by_id = |id: u64| mass.occurrences.iter().find(|o| o.occurrence == id);
    let world = |a: &Anchored| -> Result<[f64; 3]> {
        let Some(id) = a.occurrence else {
            return Ok(a.local);
        };
        let Some(o) = by_id(id) else {
            return Err(bad(CMD, "an occurrence the contacts name is not in the assembly"));
        };
        let f = &o.frame;
        Ok([
            f.origin[0] + f.x[0] * a.local[0] + f.y[0] * a.local[1] + f.z[0] * a.local[2],
            f.origin[1] + f.x[1] * a.local[0] + f.y[1] * a.local[1] + f.z[1] * a.local[2],
            f.origin[2] + f.x[2] * a.local[0] + f.y[2] * a.local[1] + f.z[2] * a.local[2],
        ])
    };

    let mut total = 0.0;
    let mut com = [0.0_f64; 3];
    for g in &mass.groups {
        if let Some(m) = &g.mass {
            total += m.mass_kg;
            for (c, v) in com.iter_mut().zip(m.center_of_mass_mm) {
                *c += v * m.mass_kg;
            }
        }
    }
    if let Some((kg, a)) = payload {
        let kg = *kg;
        let p = world(a)?;
        total += kg;
        for (c, v) in com.iter_mut().zip(p) {
            *c += v * kg;
        }
    }
    if !(total > 0.0) {
        return Err(bad(CMD, "nothing has mass: give a body a closed solid"));
    }
    for c in &mut com {
        *c /= total;
    }

    let mut points = Vec::with_capacity(contacts.len());
    for a in contacts {
        points.push(world(a)?);
    }
    let mut warnings = mass.warnings.clone();
    warnings.extend(mass.param_warnings.iter().cloned());
    Ok((com, total, points, warnings))
}

/// The contacts' convex hull, the signed margin of the centre of mass against it, whether it
/// lies inside, and the nearest edge's index (None for the empty and one-point degenerate).
fn polygon_and_margin(points: &[[f64; 3]], com: [f64; 3]) -> (Vec<[f64; 2]>, f64, bool, Option<usize>) {
    let mut flat: Vec<[f64; 2]> = points.iter().map(|p| [p[0], p[1]]).collect();
    flat.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    flat.dedup();
    let polygon = hull(&flat);
    let c = [com[0], com[1]];
    match polygon.len() {
        0 => (polygon, 0.0, false, None),
        1 => (polygon, 0.0, false, None),
        2 => {
            // Two contacts stand on a line: the centre of mass is held only where it lies on
            // the segment itself (at zero margin), and is outside the support anywhere else.
            let (d, _) = distance_to_segment(c, polygon[0], polygon[1]);
            let on = d <= solidcraft_geom::EPS;
            (polygon, if on { 0.0 } else { -d }, on, Some(0))
        }
        _ => {
            let inside = (0..polygon.len()).all(|i| cross(polygon[i], polygon[(i + 1) % polygon.len()], c) >= 0.0);
            let (d, nearest) = nearest_edge(c, &polygon);
            (polygon, if inside { d } else { -d }, inside, Some(nearest))
        }
    }
}

/// The convex hull of points already sorted and deduplicated: counter-clockwise, its vertices
/// only; collinear points reduce to their two ends, fewer than two points as they are.
fn hull(points: &[[f64; 2]]) -> Vec<[f64; 2]> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut lower = chain(points.iter());
    let mut upper = chain(points.iter().rev());
    lower.pop();
    upper.pop();
    let mut out = lower;
    out.extend(upper);
    out
}

/// One half of the hull: the chain the points make, turning left, collinear points dropped.
fn chain<'a>(source: impl Iterator<Item = &'a [f64; 2]>) -> Vec<[f64; 2]> {
    let mut out: Vec<[f64; 2]> = Vec::new();
    for &p in source {
        while out.len() >= 2 && cross(out[out.len() - 2], out[out.len() - 1], p) <= 0.0 {
            out.pop();
        }
        out.push(p);
    }
    out
}

/// `z` of (b − a) × (c − a): positive when c is left of a→b.
fn cross(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}

/// The distance from `p` to the segment `ab` and the nearest point on it.
fn distance_to_segment(p: [f64; 2], a: [f64; 2], b: [f64; 2]) -> (f64, [f64; 2]) {
    let (ab, ap) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let len2 = ab[0] * ab[0] + ab[1] * ab[1];
    if len2 <= 0.0 {
        let d = (ap[0] * ap[0] + ap[1] * ap[1]).sqrt();
        return (d, a);
    }
    let t = (ap[0] * ab[0] + ap[1] * ab[1]) / len2;
    let clamped = t.clamp(0.0, 1.0);
    let q = [a[0] + ab[0] * clamped, a[1] + ab[1] * clamped];
    let d = ((p[0] - q[0]).det_powi(2) + (p[1] - q[1]).det_powi(2)).sqrt();
    (d, q)
}

/// The distance from `p` to the hull's boundary and the nearest edge's index.
fn nearest_edge(p: [f64; 2], polygon: &[[f64; 2]]) -> (f64, usize) {
    let mut best = (f64::INFINITY, 0);
    for i in 0..polygon.len() {
        let (d, _) = distance_to_segment(p, polygon[i], polygon[(i + 1) % polygon.len()]);
        if d < best.0 {
            best = (d, i);
        }
    }
    best
}

fn ground_height(points: &[[f64; 3]]) -> f64 {
    points.iter().map(|p| p[2]).sum::<f64>() / points.len() as f64
}

/// The tilt from vertical about the nearest edge that tips the assembly, with the warnings it
/// earns; None when it is already outside or its centre of mass is not above the contacts.
fn tip_about(
    com: [f64; 3],
    points: &[[f64; 3]],
    polygon: &[[f64; 2]],
    margin: f64,
    stable: bool,
    nearest: Option<usize>,
    warnings: &mut Vec<String>,
) -> Option<TipInfo> {
    if !stable || margin <= 0.0 {
        return None;
    }
    let i = nearest?;
    let ground = ground_height(points);
    let height = com[2] - ground;
    if height <= 0.0 {
        warnings.push("the centre of mass is not above the contacts: no tilt tips it".into());
        return None;
    }
    let about = [polygon[i], polygon[(i + 1) % polygon.len()]];
    Some(TipInfo { about, angle_deg: (margin / height).det_atan().to_degrees() })
}

/// Warnings about the contacts' own shape: standing on a line, or not level.
fn append_contact_warnings(points: &[[f64; 3]], polygon: &[[f64; 2]], warnings: &mut Vec<String>) {
    if polygon.len() == 2 {
        warnings.push("the contacts stand on a line: the assembly tips sideways without limit".into());
    }
    if let Some((min, max)) = points.iter().map(|p| p[2]).fold(None::<(f64, f64)>, |acc, z| {
        Some(match acc {
            None => (z, z),
            Some((lo, hi)) => (lo.min(z), hi.max(z)),
        })
    }) {
        let extent =
            |k: usize| points.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max) - points.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min);
        let span = extent(0).max(extent(1)).max(1.0);
        if max - min > 1e-6 * span {
            warnings.push(format!("the contacts are not level (a spread of {:.3} mm): the answer takes the ground as level", max - min));
        }
    }
}
