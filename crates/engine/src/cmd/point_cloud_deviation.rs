//! Point cloud deviation (#14356, #36509): how far each cloud point or scan mesh vertex lies from a body,
//! measured on the body's exact faces as they are trimmed. The command reads the design and
//! changes nothing in it: no placement, no colour, no undo step.
//!
//! Each distance is the kernel's closest-point solve on the exact surfaces, edges and vertices
//! ([`solidcraft_kernel::point_closest`]), never a tessellation, so the result does not depend on
//! how finely the body is drawn. A sign comes from the kernel's exact point classification
//! ([`solidcraft_kernel::Body::classify_points`]), and only for a body that encloses a volume.

use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::point_cloud::{On, VIEW_FILTERS};
use solidcraft_kernel::{Body, Members, PointClass};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::point_cloud_deviation::{
    DeviationFailure, DeviationPoint, DeviationSource, MAX_FACES, PointCloudDeviationParams, PointCloudDeviationResult,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{EngineError, Result, Session};

const CONTRACT: TypedContract<PointCloudDeviationParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] =
    &[CommandSpec::new("pointcloud.deviation", "Point Cloud Deviation", crate::checked!("pointcloud.deviation", deviation))
        .icon("compare")
        .noundo()
        .read_only()
        .contract(&CONTRACT)
        .output(output_schema_for::<PointCloudDeviationResult>)
        .params(
            "cloud: id or name OR mesh: placed mesh body name (give exactly one); body: CAD body name; shown_only?: bool (cloud only, default false); faces?: [face index] (default every face; \
             a face set is always unsigned); tolerance?: mm (0.0001 to 1000, default 0.1); max_samples? (1 to 2000000, default 100000: a larger \
             scan is sampled at every n-th point); signed?: bool (positive outside the material, negative inside, zero on the boundary; default \
             true for a body that encloses a volume measured on all its faces, refused for any other); worst? (0 to 1000, default 10); \
             reverse?: bool (mesh only: also measure from the body to the scan, kept apart from the scan's own distances); per_point?: bool → cloud and cloud_points or mesh and mesh_vertices, body, faces, signed, sign_convention, tolerance_mm, \
             sample_step, sampled, measured, failed, left_out?, left_out_by?, sample_indices?, mean_abs_mm, mean_signed_mm, rms_mm, max_abs_mm, within_tolerance, within_tolerance_fraction, \
             outside, inside, on_boundary, worst: [{index, point, closest, distance_mm}], failures: [{index, reason}], distances (with per_point), \
             reverse (with reverse: spacing_mm, points, measured, failed, not_scanned, area_mm2, scanned_area_mm2, not_scanned_area_mm2, unsampled_faces, \
             mean_abs_mm, rms_mm, max_abs_mm, within_tolerance, within_tolerance_fraction, farthest: a part of the body with no scan near it counts in \
             not_scanned alone, never as a distance), \
             body_tolerance_mm, point_precision_mm (cloud only), warnings. Each sample measures one cloud point or shared mesh vertex in index \
             order against the exact faces, edges and vertices of the body. Both inputs keep their current placements. Statistics count each \
             measured point once and are null when no point was measured. The sampled maximum says nothing about unscanned areas",
        )];

/// The default tolerance (mm).
pub(super) const TOLERANCE: f64 = 0.1;
/// The default and largest number of points measured.
const MAX_SAMPLES: usize = 100_000;
pub(super) const MAX_SAMPLES_LIMIT: usize = 2_000_000;
/// The default number of farthest points listed.
pub(super) const WORST: usize = 10;
/// The most failures listed.
const MAX_FAILURES: usize = 100;
/// The most threads the closest-point solves run on.
const THREADS: usize = 16;

/// What the sign of a signed distance means.
const SIGN_CONVENTION: &str = "positive outside the body's material, negative inside it, zero on its boundary (within the body's tolerance)";

/// A number parameter in `range`, `default` when absent.
pub(super) fn number(cmd: &str, p: &Value, key: &str, default: f64, range: std::ops::RangeInclusive<f64>) -> Result<f64> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite() && range.contains(x))
            .ok_or_else(|| bad(cmd, format!("`{key}` must be a number from {} to {}", range.start(), range.end()))),
    }
}

/// A boolean parameter, `None` when absent.
pub(super) fn flag(cmd: &str, p: &Value, key: &str) -> Result<Option<bool>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err(bad(cmd, format!("`{key}` must be true or false"))),
    }
}

/// Borrow the mesh body's own vertices, so shared corners count once and the result's indices
/// address the placed mesh directly. No display tessellation or temporary cloud is involved.
enum Samples<'a> {
    Cloud(&'a solidcraft_doc::point_cloud::PointCloud),
    Mesh { scan: &'a solidcraft_doc::ModelBody, vertices: &'a [Vec3] },
}

impl Samples<'_> {
    fn point(&self, index: usize) -> Option<Vec3> {
        match self {
            Self::Cloud(cloud) => cloud.world_point(index),
            Self::Mesh { vertices, .. } => vertices.get(index).copied(),
        }
    }

    /// Whether the view draws the source's cloud now ([`crate::view::point_cloud_shown`]).
    fn cloud_shown(&self, s: &Session) -> bool {
        matches!(self, Self::Cloud(cloud) if crate::view::point_cloud_shown(s, cloud))
    }

    fn describe(&self, s: &Session, shown_only: bool, warnings: &mut Vec<String>) -> DeviationSource {
        match self {
            Self::Cloud(cloud) => {
                if !shown_only && (!cloud.filters.is_empty() || !self.cloud_shown(s)) {
                    warnings.push(
                        "the cloud's filters and visibility change only what the view shows: every point was a candidate to measure".to_string(),
                    );
                }
                // Coordinates are 32-bit offsets from the cloud's origin, before placement.
                let magnitude =
                    cloud.points.bounds().map(|(lo, hi)| lo.iter().chain(hi.iter()).fold(0.0_f64, |m, v| m.max(f64::from(*v).abs()))).unwrap_or(0.0);
                DeviationSource::Cloud { cloud: cloud.id, cloud_points: cloud.len(), point_precision_mm: f32_precision(magnitude) }
            }
            Self::Mesh { scan, vertices } => DeviationSource::Mesh { mesh: scan.name.clone(), mesh_vertices: vertices.len() },
        }
    }
}

/// `faces`: the face indices, each below `count`, without repeats, in the order given.
pub(super) fn face_list(cmd: &str, p: &Value, count: usize) -> Result<Option<Vec<usize>>> {
    let list = match p.get("faces") {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::Array(a)) if a.len() <= MAX_FACES => a,
        Some(_) => return Err(bad(cmd, format!("`faces` must be a list of face indices (whole numbers from 0), at most {MAX_FACES}"))),
    };
    let mut out: Vec<usize> = Vec::with_capacity(list.len());
    // Which faces are in `out` already: one flag per face of the body, so a repeat is found
    // without searching `out`.
    let mut taken = vec![false; count];
    for v in list {
        let i = v
            .as_u64()
            .and_then(|i| usize::try_from(i).ok())
            .ok_or_else(|| bad(cmd, format!("`faces` must be a list of face indices (whole numbers from 0), at most {MAX_FACES}")))?;
        if i >= count {
            return Err(bad(cmd, format!("`faces`: the body has {count} faces, so there is no face {i}")));
        }
        if let Some(seen) = taken.get_mut(i)
            && !*seen
        {
            *seen = true;
            out.push(i);
        }
    }
    if out.is_empty() {
        return Err(bad(cmd, "`faces` must name at least one face"));
    }
    Ok(Some(out))
}

/// The step that keeps `n` points within `max`: the smallest whole number `k` with
/// ceil(n / k) <= max.
pub(super) fn sample_step(n: usize, max: usize) -> usize {
    if n <= max || max == 0 { 1 } else { n.div_ceil(max) }
}

/// How far a point stored as three 32-bit float coordinates, each of magnitude at most `m`, may
/// lie from the point it stands for. Each coordinate is off by at most half a unit in the last
/// place, at most `m` × 2⁻²⁴, so the point is off by at most √3 × `m` × 2⁻²⁴.
fn f32_precision(m: f64) -> f64 {
    3.0_f64.sqrt() * m.abs() * (1.0 / 16_777_216.0)
}

/// One sampled point's outcome.
pub(super) enum Outcome {
    Measured(Found),
    Failed(String),
}

/// A measured point.
pub(super) struct Found {
    /// Its distance to the faces, with the side's sign when the sides were asked for.
    pub(super) value: f64,
    pub(super) point: Vec3,
    pub(super) closest: Vec3,
}

/// The exact faces points are measured against.
pub(super) struct Target<'a> {
    pub(super) name: &'a str,
    pub(super) body: &'a Body,
    pub(super) members: &'a [usize],
    pub(super) signed: bool,
}

/// Points solved between two looks at how far the work is.
const CHUNK: usize = 4096;

impl Target<'_> {
    /// Measure the points `indices` name, in order: `point` gives each one's place, and `done` is
    /// told how many are solved so far. Stops with the work over this thread.
    pub(super) fn measure(
        &self,
        cmd: &str,
        indices: &[usize],
        point: &(dyn Fn(usize) -> Option<Vec3> + Sync),
        done: &dyn Fn(usize),
    ) -> Result<Vec<Outcome>> {
        let stopped = || EngineError::Cancelled(cmd.into());
        let mut outcomes: Vec<Outcome> = Vec::with_capacity(indices.len());
        for chunk in indices.chunks(CHUNK) {
            if super::caller_cancelled() {
                return Err(stopped());
            }
            let solved = solidcraft_kernel::map_on_threads(chunk, THREADS, |&i| match point(i) {
                Some(point) => self.closest(point),
                None => Outcome::Failed("the point is missing from the scan".to_string()),
            });
            outcomes.extend(solved.into_iter().map(|o| o.unwrap_or_else(|| Outcome::Failed("the closest-point solve stopped".to_string()))));
            done(outcomes.len());
        }
        if super::caller_cancelled() {
            return Err(stopped());
        }
        self.sign(cmd, &mut outcomes)?;
        if super::caller_cancelled() {
            return Err(stopped());
        }
        Ok(outcomes)
    }

    /// The distance of `point` without its side.
    fn closest(&self, point: Vec3) -> Outcome {
        if !(point.x.is_finite() && point.y.is_finite() && point.z.is_finite()) {
            return Outcome::Failed("the point's coordinates are not finite".to_string());
        }
        match solidcraft_kernel::point_closest(point, self.body, Members::Faces(self.members)) {
            Ok(Some(d)) if d.distance.is_finite() && d.to.is_finite() => Outcome::Measured(Found { value: d.distance, point, closest: d.to }),
            Ok(Some(_)) => Outcome::Failed("the kernel gave a distance that is not finite".to_string()),
            Ok(None) => Outcome::Failed("the body has no exact faces to measure against".to_string()),
            Err(e) => Outcome::Failed(e.to_string()),
        }
    }

    /// Give each measured point its side, from one exact classification of the body: a point on
    /// the boundary is at zero.
    fn sign(&self, cmd: &str, outcomes: &mut [Outcome]) -> Result<()> {
        let mut measured: Vec<&mut Found> =
            outcomes.iter_mut().filter_map(|o| if let Outcome::Measured(found) = o { Some(found) } else { None }).collect();
        if !self.signed || measured.is_empty() {
            return Ok(());
        }
        let points: Vec<Vec3> = measured.iter().map(|found| found.point).collect();
        let classes = match self.body.classify_points(&points) {
            Ok(c) if c.len() == points.len() => c,
            Ok(_) => return Err(EngineError::Other(format!("{cmd}: the point classification gave the wrong number of answers"))),
            Err(_) if super::caller_cancelled() => return Err(EngineError::Cancelled(cmd.into())),
            Err(e) => {
                return Err(bad(
                    cmd,
                    format!("the points could not be classified inside or outside `{}` ({e}); measure with signed: false", self.name),
                ));
            }
        };
        for (found, class) in measured.iter_mut().zip(classes) {
            found.value = match class {
                PointClass::Outside => found.value,
                PointClass::Inside => -found.value,
                PointClass::OnBoundary => 0.0,
            };
        }
        Ok(())
    }
}

/// The statistics of measured distances, each counted with a weight.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Tally {
    /// How many distances were added, and how many of them lie within the tolerance.
    pub(super) measured: usize,
    pub(super) within: usize,
    /// How many are above zero, below it and at it.
    pub(super) outside: usize,
    pub(super) inside: usize,
    pub(super) on_boundary: usize,
    pub(super) max_abs: Option<f64>,
    weight: f64,
    within_weight: f64,
    sum_abs: f64,
    sum_signed: f64,
    sum_sq: f64,
}

impl Tally {
    /// Add the distance `value`, which counts `weight` times.
    pub(super) fn add(&mut self, value: f64, weight: f64, tolerance: f64) {
        let a = value.abs();
        self.measured += 1;
        self.weight += weight;
        self.sum_abs += weight * a;
        self.sum_signed += weight * value;
        self.sum_sq += weight * a * a;
        if a <= tolerance {
            self.within += 1;
            self.within_weight += weight;
        }
        match value.partial_cmp(&0.0) {
            Some(std::cmp::Ordering::Greater) => self.outside += 1,
            Some(std::cmp::Ordering::Less) => self.inside += 1,
            _ => self.on_boundary += 1,
        }
        self.max_abs = Some(self.max_abs.map_or(a, |m| m.max(a)));
    }

    fn mean(&self, sum: f64) -> Option<f64> {
        (self.weight > 0.0).then(|| sum / self.weight)
    }

    pub(super) fn mean_abs(&self) -> Option<f64> {
        self.mean(self.sum_abs)
    }

    pub(super) fn mean_signed(&self) -> Option<f64> {
        self.mean(self.sum_signed)
    }

    pub(super) fn rms(&self) -> Option<f64> {
        self.mean(self.sum_sq).map(f64::sqrt)
    }

    /// The share of the weight within the tolerance.
    pub(super) fn within_fraction(&self) -> Option<f64> {
        self.mean(self.within_weight)
    }
}

/// How many rows qualify, their bit mask if filtered, and what filters were applied.
fn shown_points(s: &Session, samples: &Samples<'_>, count: usize, shown_only: bool, cmd: &str) -> Result<(usize, Vec<u64>, Vec<String>)> {
    let mut left_out_by = Vec::new();
    let mut eligible = count;
    let mut selected = Vec::new();
    if shown_only {
        let Samples::Cloud(cloud) = samples else {
            return Err(bad(cmd, "`shown_only` needs a point cloud"));
        };
        // The view applies only the first filters. Never silently measure
        // a different subset or treat a face property as a point property.
        if cloud.filters.len() > VIEW_FILTERS {
            return Err(bad(cmd, "keep at most four filters to measure the points shown in the view"));
        }
        for f in &cloud.filters {
            if cloud.source(&f.property, On::Point).is_none() {
                return Err(bad(cmd, format!("{} does not filter individual points", f.property)));
            }
            if !left_out_by.contains(&f.property) {
                left_out_by.push(f.property.clone());
            }
        }
        if !samples.cloud_shown(s) {
            left_out_by = vec!["visibility".to_string()];
            eligible = 0;
        } else if !cloud.filters.is_empty() {
            // One bit per source row. Evaluate the filters once, then choose the stride
            // from the number of survivors, keeping the original point indices.
            let filter = cloud.view_filter();
            let watch = solidcraft_kernel::watch::current();
            eligible = 0;
            selected.reserve(count.div_ceil(64));
            for start in (0..count).step_by(64) {
                if watch.as_ref().is_some_and(|w| w.cancelled()) {
                    return Err(EngineError::Cancelled(cmd.into()));
                }
                let mut bits = 0_u64;
                for i in start..(start + 64).min(count) {
                    if cloud.world_point(i).is_some_and(|p| filter.keeps(i, p)) {
                        bits |= 1_u64 << (i - start);
                    }
                }
                eligible += bits.count_ones() as usize;
                selected.push(bits);
            }
        }
    }
    Ok((eligible, selected, left_out_by))
}

/// The body `name` of `st` as points are measured against it: one with exact faces.
pub(super) fn nominal<'a>(cmd: &str, st: &'a solidcraft_doc::ModelState, name: &str) -> Result<&'a Body> {
    let body = &st.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?.body;
    if body.is_mesh() {
        return Err(bad(cmd, format!("`{name}` is a mesh body: its triangles are not exact faces to measure against")));
    }
    if body.face_count() == 0 {
        return Err(bad(cmd, format!("`{name}` has no faces")));
    }
    Ok(body)
}

fn deviation(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "pointcloud.deviation";
    let tolerance = number(cmd, p, "tolerance", TOLERANCE, 0.0001..=1000.0)?;
    let max_samples = number(cmd, p, "max_samples", MAX_SAMPLES as f64, 1.0..=MAX_SAMPLES_LIMIT as f64)? as usize;
    let worst_count = number(cmd, p, "worst", WORST as f64, 0.0..=1000.0)? as usize;
    let want_signed = flag(cmd, p, "signed")?;
    let per_point = flag(cmd, p, "per_point")?.unwrap_or(false);
    let shown_only = flag(cmd, p, "shown_only")?.unwrap_or(false);
    let reverse = flag(cmd, p, "reverse")?.unwrap_or(false);
    let body_name = match p.get("body") {
        Some(Value::String(n)) => n.clone(),
        _ => return Err(bad(cmd, "`body` must be a body name")),
    };
    let st = s.world_state()?;
    let samples = match (p.get("cloud"), p.get("mesh")) {
        (Some(_), None) => Samples::Cloud(s.doc.point_clouds.get(super::point_cloud::find(s, p, cmd)?).ok_or_else(|| bad(cmd, "point cloud"))?),
        (None, Some(Value::String(name))) => {
            let scan = st.body(name).ok_or_else(|| bad(cmd, format!("no body `{name}`")))?;
            let (vertices, _) = scan.body.triangle_mesh().ok_or_else(|| bad(cmd, format!("`{name}` is not a mesh body")))?;
            Samples::Mesh { scan, vertices }
        }
        (None, Some(_)) => return Err(bad(cmd, "`mesh` must be a mesh body name")),
        _ => return Err(bad(cmd, "give exactly one of `cloud` and `mesh`")),
    };
    if reverse && !matches!(samples, Samples::Mesh { .. }) {
        return Err(bad(cmd, "`reverse` needs a scan `mesh`: a point cloud has no surface to measure to"));
    }
    let body = nominal(cmd, &st, &body_name)?;
    let face_count = body.face_count();
    let faces = face_list(cmd, p, face_count)?;
    let closed = super::inspect::encloses_volume(body) && faces.is_none();
    let signed = match want_signed {
        Some(true) if !closed => {
            return Err(bad(
                cmd,
                if faces.is_some() {
                    "`signed` needs every face of the body: a face set has no inside".to_string()
                } else {
                    format!("`signed` needs a body that encloses a volume, and `{body_name}` does not: it has no inside")
                },
            ));
        }
        Some(x) => x,
        None => closed,
    };
    let all_faces: Vec<usize>;
    let members: &[usize] = match &faces {
        Some(f) => f,
        None => {
            all_faces = (0..face_count).collect();
            &all_faces
        }
    };
    let (count, kind, unit) = match &samples {
        Samples::Cloud(cloud) => (cloud.len(), "cloud", "points"),
        Samples::Mesh { vertices, .. } => (vertices.len(), "mesh", "vertices"),
    };
    let (eligible, selected, left_out_by) = shown_points(s, &samples, count, shown_only, cmd)?;
    let step = sample_step(eligible, max_samples);
    let indices: Vec<usize> = if eligible == count || eligible == 0 {
        (0..eligible).step_by(step).collect()
    } else {
        selected
            .into_iter()
            .enumerate()
            .flat_map(|(block, mut bits)| {
                std::iter::from_fn(move || {
                    if bits == 0 {
                        return None;
                    }
                    let offset = bits.trailing_zeros() as usize;
                    bits &= bits - 1;
                    Some(block * 64 + offset)
                })
            })
            .step_by(step)
            .collect()
    };
    let mut warnings = Vec::new();
    if count == 0 {
        warnings.push(format!("the {kind} has no {unit}, so nothing was measured"));
    } else if eligible == 0 {
        warnings.push("no points are shown, so nothing was measured".to_string());
    }
    if step > 1 {
        let count = eligible;
        let qualifier = if shown_only { "shown " } else { "" };
        warnings.push(format!(
            "the {kind} has {count} {qualifier}{unit}, more than max_samples ({max_samples}): one point in every {step} was measured, {} in all",
            indices.len()
        ));
    }
    let source = samples.describe(s, shown_only, &mut warnings);

    let target = Target { name: &body_name, body, members, signed };
    let outcomes = target.measure(cmd, &indices, &|i| samples.point(i), &|_| {})?;
    let reverse = match (reverse, &samples) {
        (true, Samples::Mesh { scan, .. }) => {
            Some(super::scan_deviation::measure_reverse(cmd, scan, body, faces.as_deref(), &|_| {})?.report(tolerance))
        }
        _ => None,
    };
    let sampled = Sampled { source, body: body_name.clone(), faces: faces.clone(), tolerance, step, worst: worst_count, warnings };
    let mut out = sampled.report(&target, &indices, &outcomes);
    out.reverse = reverse;
    out.left_out = shown_only.then_some(count - eligible);
    out.left_out_by = shown_only.then_some(left_out_by);
    out.distances = per_point.then(|| outcomes.iter().map(|o| if let Outcome::Measured(found) = o { Some(found.value) } else { None }).collect());
    out.sample_indices = (shown_only && per_point).then_some(indices);
    serde_json::to_value(out).map_err(|e| EngineError::Other(e.to_string()))
}

/// What a reply says of a measurement besides its distances.
pub(super) struct Sampled {
    pub(super) source: DeviationSource,
    pub(super) body: String,
    pub(super) faces: Option<Vec<usize>>,
    pub(super) tolerance: f64,
    pub(super) step: usize,
    /// How many of the farthest points to list.
    pub(super) worst: usize,
    pub(super) warnings: Vec<String>,
}

impl Sampled {
    /// The reply on the `outcomes` of the points `indices` name, measured against `target`.
    pub(super) fn report(self, target: &Target<'_>, indices: &[usize], outcomes: &[Outcome]) -> PointCloudDeviationResult {
        let Sampled { source, body, faces, tolerance, step, worst, mut warnings } = self;
        let signed = target.signed;
        let mut listed: Vec<DeviationPoint> = Vec::new();
        let mut failures: Vec<DeviationFailure> = Vec::new();
        let (mut failed, mut tally) = (0usize, Tally::default());
        for (&index, outcome) in indices.iter().zip(outcomes) {
            match outcome {
                Outcome::Failed(reason) => {
                    failed += 1;
                    if failures.len() < MAX_FAILURES {
                        failures.push(DeviationFailure { index, reason: reason.clone() });
                    }
                }
                Outcome::Measured(Found { value, point, closest }) => {
                    tally.add(*value, 1.0, tolerance);
                    listed.push(DeviationPoint { index, point: (*point).into(), closest: (*closest).into(), distance_mm: *value });
                }
            }
        }
        // The farthest first; equal distances by index, so the list is the same each time.
        listed.sort_by(|x, y| y.distance_mm.abs().total_cmp(&x.distance_mm.abs()).then(x.index.cmp(&y.index)));
        listed.truncate(worst);
        if failed > 0 {
            warnings.push(format!("{failed} of {} sampled points could not be measured and are left out of the statistics", indices.len()));
        }
        if signed && tally.on_boundary > 0 {
            warnings.push(format!("{} points lie on the body's boundary within its tolerance: their distance counts as 0", tally.on_boundary));
        }
        PointCloudDeviationResult {
            source,
            body,
            faces: faces.map(|f| f.into_iter().map(|i| i as u64).collect()),
            signed,
            sign_convention: signed.then(|| SIGN_CONVENTION.to_string()),
            tolerance_mm: tolerance,
            sample_step: step,
            sampled: indices.len(),
            left_out: None,
            left_out_by: None,
            sample_indices: None,
            measured: tally.measured,
            failed,
            mean_abs_mm: tally.mean_abs(),
            mean_signed_mm: if signed { tally.mean_signed() } else { None },
            rms_mm: tally.rms(),
            max_abs_mm: tally.max_abs,
            within_tolerance: tally.within,
            within_tolerance_fraction: tally.within_fraction(),
            outside: signed.then_some(tally.outside),
            inside: signed.then_some(tally.inside),
            on_boundary: signed.then_some(tally.on_boundary),
            worst: listed,
            failures,
            distances: None,
            reverse: None,
            body_tolerance_mm: target.body.tolerance(),
            warnings,
            param_warnings: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;
    use serde_json::{Value, json};

    use super::sample_step;
    use crate::Session;

    /// A binary PLY of `points` in a fresh temporary folder; its path.
    fn ply(test: &str, points: &[[f32; 3]]) -> String {
        let dir = std::env::temp_dir().join(format!("solidcraft-pointcloud-deviation-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut b = format!(
            "ply\nformat binary_little_endian 1.0\nelement vertex {}\nproperty float x\nproperty float y\nproperty float z\nend_header\n",
            points.len()
        )
        .into_bytes();
        for p in points {
            for v in p {
                b.extend(v.to_le_bytes());
            }
        }
        let path = dir.join("scan.ply");
        std::fs::write(&path, b).unwrap();
        path.to_string_lossy().to_string()
    }

    /// A session with a 20 × 20 × 10 mm box from the origin, named `Box`, and the cloud `points`.
    fn box_and_cloud(test: &str, points: &[[f32; 3]]) -> Session {
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Box"})).unwrap();
        s.execute("pointcloud.insert", &json!({"path": ply(test, points), "name": "scan"})).unwrap();
        s
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() <= 1e-5
    }

    fn f(v: &Value, k: &str) -> f64 {
        v[k].as_f64().unwrap_or(f64::NAN)
    }

    #[test]
    fn a_partial_scan_measures_only_its_vertices_against_the_placed_body() {
        let dir = crate::tests::Folder::new("deviation-mesh");
        let path = dir.path("scan.obj");
        std::fs::write(&path, "v -2 -1 4.75\nv 0 1 5\nv 2 -1 5.25\nf 1 3 2\n").unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 20, "width": 10, "height": 5, "corner": [-10, -5, 0], "body_name": "Box"})).unwrap();
        let inserted = s.execute("file.insert_mesh", &json!({"path": path, "units": "mm"})).unwrap();
        let mesh = &inserted["bodies"][0];
        let before = (s.doc.to_json(), s.undo.len());
        s.param_check = crate::schema::ParamCheck::Strict;
        let params = json!({"mesh": mesh, "body": "Box", "per_point": true});
        let r = s.execute("pointcloud.deviation", &params).unwrap();
        assert_eq!((s.doc.to_json(), s.undo.len()), before);
        let schema = crate::schema::output_schema_for::<super::PointCloudDeviationResult>().to_value();
        assert!(crate::schema::tests::conforms(&schema, &schema, &r), "{r}");
        assert_eq!(&r["mesh"], mesh);
        assert!(["cloud", "cloud_points", "point_precision_mm"].iter().all(|&key| r.get(key).is_none()));
        assert_eq!(r["mesh_vertices"], 3);
        assert_eq!(r["measured"], 3);
        assert_eq!(r["failed"], 0);
        // #36509: the OBJ reader assigns mesh indices in first-use order (face 1 3 2).
        // The three samples project to z = 5, so their signed distances are z - 5.
        let distances = r["distances"].as_array().unwrap();
        assert_eq!(distances.len(), 3);
        for (d, expected) in distances.iter().zip([-0.25, 0.25, 0.0]) {
            assert!(close(d.as_f64().unwrap(), expected), "{r}");
        }
        assert_eq!(r["within_tolerance"], 1);
        assert!(close(f(&r, "within_tolerance_fraction"), 1.0 / 3.0));
        assert!(close(f(&r, "max_abs_mm"), 0.25));
        assert!(close(f(&r, "mean_abs_mm"), 0.5 / 3.0));
        assert!(close(f(&r, "rms_mm"), (0.125_f64 / 3.0).sqrt()));
        for row in r["worst"].as_array().unwrap() {
            let index = row["index"].as_u64().unwrap() as usize;
            assert_eq!(row["distance_mm"], distances[index]);
            assert!(close(row["closest"][2].as_f64().unwrap(), 5.0));
        }

        // Lifting the scan 1 mm moves indices 0 and 2 to z = 5.75 and 6.
        let occurrence = &inserted["occurrence"];
        s.execute("occurrence.ground", &json!({"occurrence": occurrence, "grounded": false})).unwrap();
        s.execute("occurrence.move", &json!({"occurrence": occurrence, "translate": [0, 0, 1]})).unwrap();
        let moved = s.execute("pointcloud.deviation", &json!({"mesh": mesh, "body": "Box", "max_samples": 2, "per_point": true})).unwrap();
        assert_eq!(moved["sample_step"], 2);
        assert_eq!(moved["sampled"], 2);
        assert!(close(moved["distances"][0].as_f64().unwrap(), 0.75));
        assert!(close(moved["distances"][1].as_f64().unwrap(), 1.0));
        assert_eq!(moved["worst"][0]["index"], 2);
        let unsigned = s.execute("pointcloud.deviation", &json!({"mesh": mesh, "body": "Box", "faces": [0]})).unwrap();
        assert_eq!(unsigned["signed"], false);
        assert!(s.execute("pointcloud.deviation", &json!({"mesh": mesh, "body": mesh})).is_err());
    }

    #[test]
    fn two_scan_triangles_count_their_shared_vertices_once() {
        let dir = crate::tests::Folder::new("deviation-shared");
        let path = dir.path("patch.obj");
        std::fs::write(&path, "v 1 1 5\nv 2 1 5\nv 2 2 5\nv 1 2 6\nf 1 2 3\nf 1 3 4\n").unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 10, "width": 10, "height": 5, "corner": [0, 0, 0], "body_name": "Box"})).unwrap();
        let inserted = s.execute("file.insert_mesh", &json!({"path": path})).unwrap();
        let r = s.execute("pointcloud.deviation", &json!({"mesh": inserted["bodies"][0], "body": "Box"})).unwrap();
        assert_eq!(r["mesh_vertices"], 4);
        assert_eq!(r["measured"], 4);
        assert_eq!(r["within_tolerance"], 3);
        assert!(close(f(&r, "mean_abs_mm"), 0.25));
    }

    #[test]
    fn the_schema_contract_and_handler_require_one_source() {
        use crate::schema::tests::conforms;
        let issues = |p: &Value| crate::schema::issues("pointcloud.deviation", p);
        let schema = crate::schema::input_schema_for::<super::PointCloudDeviationParams>().to_value();
        let mesh_only = json!({"mesh": "Scan", "body": "Box"});
        assert!(conforms(&schema, &schema, &mesh_only));
        assert!(issues(&mesh_only).is_empty());
        let mut s = box_and_cloud("one-source", &[[5.0, 5.0, 11.0]]);
        let params = json!({"cloud": "scan", "body": "Box"});
        assert!(conforms(&schema, &schema, &params));
        assert!(issues(&params).is_empty());
        let r = s.execute("pointcloud.deviation", &params).unwrap();
        let output = crate::schema::output_schema_for::<super::PointCloudDeviationResult>().to_value();
        assert!(conforms(&output, &output, &r), "{r}");
        assert!(r.get("mesh").is_none() && r.get("mesh_vertices").is_none());
        assert_eq!(r["cloud_points"], 1);
        assert!(r["point_precision_mm"].is_number());
        for p in [
            json!({"body": "Box"}),
            json!({"body": "Box", "cloud": "scan", "mesh": "Scan"}),
            json!({"body": "Box", "mesh": 1}),
            json!({"body": "Box", "mesh": null}),
            json!({"body": "Box", "cloud": "scan", "mesh": null}),
        ] {
            assert!(!conforms(&schema, &schema, &p), "{p}");
            assert_eq!(issues(&p).len(), 1, "{p}");
            assert!(s.execute("pointcloud.deviation", &p).is_err(), "{p}");
        }
        assert_eq!(issues(&json!({"body": "Box"}))[0].message, "give exactly one of `cloud` and `mesh`");
        // A field's own error keeps its place.
        assert_eq!(issues(&json!({"body": "Box", "cloud": "scan", "tolerance": 0}))[0].path, "tolerance");
        for mesh in ["Box", "missing"] {
            assert!(s.execute("pointcloud.deviation", &json!({"body": "Box", "mesh": mesh})).is_err());
        }
    }

    #[test]
    fn points_at_known_offsets_from_a_box_face_give_their_offsets() {
        // Above the top face (z = 10) by 0.05, 0.1 (on the tolerance) and 0.3; one inside by 0.2.
        let pts = [[5.0, 5.0, 10.05], [10.0, 10.0, 10.1], [15.0, 5.0, 10.3], [10.0, 15.0, 9.8]];
        let mut s = box_and_cloud("offsets", &pts);
        let r = s.execute("pointcloud.deviation", &json!({"cloud": "scan", "body": "Box", "per_point": true})).unwrap();
        assert_eq!(r["signed"], json!(true));
        assert_eq!((r["sampled"].as_u64(), r["measured"].as_u64(), r["failed"].as_u64()), (Some(4), Some(4), Some(0)));
        let d: Vec<f64> = r["distances"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
        for (got, want) in d.iter().zip([0.05, 0.1, 0.3, -0.2]) {
            assert!((got - want).abs() <= 1e-5, "distance {got}, expected {want}");
        }
        // Points stored as 32-bit floats: compare with the stored values' own error.
        assert!(close(f(&r, "mean_abs_mm"), (0.05 + 0.1 + 0.3 + 0.2) / 4.0));
        assert!(close(f(&r, "mean_signed_mm"), (0.05 + 0.1 + 0.3 - 0.2) / 4.0));
        assert!(close(f(&r, "rms_mm"), ((0.05f64.det_powi(2) + 0.01 + 0.09 + 0.04) / 4.0).sqrt()));
        assert!(close(f(&r, "max_abs_mm"), 0.3));
        assert_eq!((r["outside"].as_u64(), r["inside"].as_u64()), (Some(3), Some(1)));
        assert_eq!(r["worst"][0]["index"], json!(2));
        let c = &r["worst"][0]["closest"];
        assert!(close(c[0].as_f64().unwrap(), 15.0) && close(c[1].as_f64().unwrap(), 5.0) && close(c[2].as_f64().unwrap(), 10.0));
        // 0.05 is within 0.1; whether 10.1 stored as f32 is is decided by the stored value, so
        // ask with a tolerance clear of it on both sides.
        let r = s.execute("pointcloud.deviation", &json!({"cloud": "scan", "body": "Box", "tolerance": 0.1001})).unwrap();
        assert_eq!(r["within_tolerance"], json!(2));
        assert!(close(f(&r, "within_tolerance_fraction"), 0.5));
        let r = s.execute("pointcloud.deviation", &json!({"cloud": "scan", "body": "Box", "tolerance": 0.0999})).unwrap();
        assert_eq!(r["within_tolerance"], json!(1));
    }

    #[test]
    fn a_point_past_a_face_edge_is_measured_to_the_edge_not_the_plane() {
        // Beyond the box's edge x = 20, z = 10 by 3 in x and 4 in z: 5 mm from the edge, though
        // only 4 mm above the top face's unbounded plane.
        let mut s = box_and_cloud("edge", &[[23.0, 10.0, 14.0]]);
        let r = s.execute("pointcloud.deviation", &json!({"cloud": "scan", "body": "Box"})).unwrap();
        assert!(close(f(&r, "max_abs_mm"), 5.0), "{r}");
        let c = &r["worst"][0]["closest"];
        assert!(close(c[0].as_f64().unwrap(), 20.0) && close(c[2].as_f64().unwrap(), 10.0), "{r}");
        // Against the top face alone (as trimmed) it is still 5 mm, and unsigned.
        let faces = s.execute("model.faces", &json!({"body": "Box"})).unwrap();
        let top = faces["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["plane_normal"].as_array().is_some_and(|n| n.len() == 3 && close(n[2].as_f64().unwrap_or(0.0), 1.0)))
            .and_then(|x| x["index"].as_u64())
            .unwrap();
        let r = s.execute("pointcloud.deviation", &json!({"cloud": "scan", "body": "Box", "faces": [top]})).unwrap();
        assert_eq!(r["signed"], json!(false));
        assert!(r["sign_convention"].is_null() && r["inside"].is_null());
        assert!(close(f(&r, "max_abs_mm"), 5.0), "{r}");
    }

    #[test]
    fn a_sphere_gives_radial_offsets_with_their_sign() {
        let mut s = Session::default();
        s.execute("solid.sphere", &json!({"center": [0, 0, 0], "radius": 10, "body_name": "Ball"})).unwrap();
        let pts = [[10.5, 0.0, 0.0], [0.0, -9.0, 0.0], [0.0, 0.0, 12.0]];
        s.execute("pointcloud.insert", &json!({"path": ply("sphere", &pts), "name": "scan"})).unwrap();
        let r = s.execute("pointcloud.deviation", &json!({"cloud": "scan", "body": "Ball", "per_point": true})).unwrap();
        let d: Vec<f64> = r["distances"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
        for (got, want) in d.iter().zip([0.5, -1.0, 2.0]) {
            assert!((got - want).abs() <= 1e-5, "distance {got}, expected {want}");
        }
    }

    #[test]
    fn the_cloud_placement_is_used_and_left_unchanged() {
        let mut s = box_and_cloud("placed", &[[5.0, 5.0, 0.0]]);
        // Lift the cloud 12 mm: the point is then 2 mm above the top face.
        let m = json!([1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 12]);
        s.execute("pointcloud.edit", &json!({"cloud": "scan", "matrix": m})).unwrap();
        let before = s.doc.point_clouds.clone();
        let undo = s.undo.len();
        let r = s.execute("pointcloud.deviation", &json!({"cloud": "scan", "body": "Box"})).unwrap();
        assert!(close(f(&r, "max_abs_mm"), 2.0), "{r}");
        assert_eq!((&s.doc.point_clouds, s.undo.len()), (&before, undo));
        // Points stored in metres are measured in mm.
        s.execute("pointcloud.edit", &json!({"cloud": "scan", "matrix": [1, 0, 0, 0, 0, 1, 0, 0, 0, 0, 1, 0]})).unwrap();
        let mut s2 = box_and_cloud("metres", &[[0.005, 0.005, 0.012]]);
        s2.execute("pointcloud.edit", &json!({"cloud": "scan", "units": "m"})).unwrap();
        let r = s2.execute("pointcloud.deviation", &json!({"cloud": "scan", "body": "Box"})).unwrap();
        assert!((f(&r, "max_abs_mm") - 2.0).abs() <= 1e-3, "{r}");
    }

    #[test]
    fn only_a_cloud_supports_filtering_in_the_schema_contract_and_handler() {
        let schema = crate::schema::input_schema_for::<super::PointCloudDeviationParams>().to_value();
        let cmd = "pointcloud.deviation";
        for (shown, valid) in [(true, false), (false, true)] {
            let p = json!({"body":"Box", "mesh":"Scan", "shown_only":shown});
            assert_eq!(crate::schema::tests::conforms(&schema, &schema, &p), valid);
            assert_eq!(crate::schema::issues(cmd, &p).is_empty(), valid);
        }
        let pts: Vec<_> = (0..130).rev().map(|i| [i as f32, 4.0, 0.0]).collect();
        let mut s = box_and_cloud("stride-shown", &pts);
        s.execute("pointcloud.edit", &json!({"cloud": "scan", "filters": [{"property": "x", "range": [0, 66]}]})).unwrap();
        let r = s.execute(cmd, &json!({"body":"Box", "cloud":"scan", "shown_only":true, "max_samples":3, "per_point":true})).unwrap();
        assert_eq!(r["left_out"], 63);
        assert_eq!(r["sample_indices"], json!([63, 86, 109]));
        let output = crate::schema::output_schema_for::<super::PointCloudDeviationResult>().to_value();
        assert!(crate::schema::tests::conforms(&output, &output, &r), "{r}");
    }

    #[test]
    fn shown_points_omit_the_six_strays_around_a_plate() {
        let mut points = Vec::new();
        for x in 0..=40 {
            for y in 0..=24 {
                for z in 0..=10 {
                    if x == 0 || x == 40 || y == 0 || y == 24 || z == 0 || z == 10 {
                        points.push([x as f32, y as f32, z as f32]);
                    }
                }
            }
        }
        assert_eq!(points.len(), 3202);
        points.extend([[20., 12., 36.], [-15., 12., 5.], [55., 10., 8.], [20., -12., 4.], [30., 40., 12.], [10., 5., -9.]]);
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length":40,"width":24,"height":10,"corner":[0,0,0],"body_name":"Box"})).unwrap();
        s.execute("pointcloud.insert", &json!({"path":ply("plate-strays", &points), "name":"scan"})).unwrap();
        s.execute(
            "pointcloud.edit",
            &json!({"cloud":"scan","filters":[
                {"property":"x","range":[0,40]}, {"property":"y","range":[0,24]}, {"property":"z","range":[0,10]}
            ]}),
        )
        .unwrap();
        let cmd = "pointcloud.deviation";
        let all = s.execute(cmd, &json!({"cloud":"scan","body":"Box"})).unwrap();
        // Five axial offsets and a corner offset of sqrt(16² + 2²) give 1611 mm² in all.
        assert!(close(f(&all, "rms_mm"), (1611.0_f64 / 3208.0).sqrt()));
        assert!(close(f(&all, "max_abs_mm"), 26.0));
        let shown = s.execute(cmd, &json!({"cloud":"scan","body":"Box","shown_only":true})).unwrap();
        assert_eq!(shown["left_out"], 6);
        assert_eq!(shown["measured"], 3202);
        assert!(close(f(&shown, "rms_mm"), 0.0));
    }

    #[test]
    fn shown_points_are_filtered_before_sampling_and_keep_their_indices() {
        let points: Vec<_> = (0..8).map(|i| [i as f32, 5.0, 11.0]).collect();
        let mut s = box_and_cloud("shown", &points);
        s.execute("pointcloud.edit", &json!({"cloud": "scan", "filters": [{"property": "x", "range": [1, 5]}]})).unwrap();
        let cmd = "pointcloud.deviation";
        let all = s.execute(cmd, &json!({"cloud": "scan", "body": "Box"})).unwrap();
        assert_eq!(all["sampled"], 8);
        assert!(all.get("left_out").is_none());
        let params = json!({"cloud": "scan", "body": "Box", "shown_only": true, "per_point": true, "max_samples": 3});
        let shown = s.execute(cmd, &params).unwrap();
        assert_eq!(shown["cloud_points"], 8);
        assert_eq!(shown["left_out"], 3);
        assert_eq!(shown["left_out_by"], json!(["x"]));
        assert_eq!(shown["sample_step"], 2);
        assert_eq!(shown["sample_indices"], json!([1, 3, 5]));
        assert_eq!(shown["distances"].as_array().map(Vec::len), Some(3));
        s.execute("pointcloud.edit", &json!({"cloud": "scan", "visible": false})).unwrap();
        let hidden = s.execute(cmd, &params).unwrap();
        assert_eq!(hidden["sampled"], 0);
        assert_eq!(hidden["left_out"], 8);
        assert_eq!(hidden["left_out_by"], json!(["visibility"]));
        assert!(hidden["rms_mm"].is_null());
    }

    #[test]
    fn a_cloud_in_a_hidden_folder_has_no_shown_points() {
        let mut s = box_and_cloud("folder", &[[1.0, 5.0, 11.0], [2.0, 5.0, 11.0]]);
        let params = json!({"cloud": "scan", "body": "Box", "shown_only": true});
        for visible in [true, false] {
            s.execute("browser.visibility", &json!({"tree_folders": [crate::view::POINT_CLOUDS_FOLDER], "visible": visible})).unwrap();
            let drawn = crate::view::shown_point_clouds(&s).count();
            let r = s.execute("pointcloud.deviation", &params).unwrap();
            assert_eq!((drawn, r["measured"].as_u64()), if visible { (1, Some(2)) } else { (0, Some(0)) }, "{r}");
            assert_eq!(r["left_out_by"], if visible { json!([]) } else { json!(["visibility"]) });
            // Without `shown_only` every point counts, in a hidden folder too.
            let all = s.execute("pointcloud.deviation", &json!({"cloud": "scan", "body": "Box"})).unwrap();
            assert_eq!(all["measured"], 2, "{all}");
        }
    }

    #[test]
    fn a_limit_counts_as_shown_in_the_single_precision_the_view_draws_with() {
        // 0.1 as a 32-bit float lies a little above 0.1, and 0.3 a little above 0.3: the view rounds
        // the limits the same way, so points on a limit are drawn.
        let mut s = box_and_cloud("limits", &[[0.0, 5.0, 11.0], [0.1, 5.0, 11.0], [0.2, 5.0, 11.0], [0.3, 5.0, 11.0], [0.4, 5.0, 11.0]]);
        let cmd = "pointcloud.deviation";
        let params = json!({"cloud": "scan", "body": "Box", "shown_only": true, "per_point": true});
        for (range, shown) in [([0.0, 0.1], json!([0, 1])), ([0.1, 0.3], json!([1, 2, 3])), ([0.31, 0.39], json!([]))] {
            s.execute("pointcloud.edit", &json!({"cloud": "scan", "filters": [{"property": "x", "range": range}]})).unwrap();
            assert_eq!(s.execute(cmd, &params).unwrap()["sample_indices"], shown, "{range:?}");
        }
    }

    #[test]
    fn a_named_value_past_the_views_32_is_not_shown() {
        // The view holds a set of values as 32 bits from the smallest named one, here -1: 30 is
        // the last it can show, 31 and 40 are named but never drawn.
        let labels = [-1, 0, 30, 31, 40];
        let names: Vec<String> = labels.iter().map(|v| format!("{v} n{v}")).collect();
        let rows: String = labels.iter().enumerate().map(|(i, v)| format!("{} 5 11 {v}\n", i + 1)).collect();
        let text = format!(
            "ply\nformat ascii 1.0\ncomment role: {}\nelement vertex {}\nproperty float x\nproperty float y\nproperty float z\nproperty int role\nend_header\n{rows}",
            names.join(", "),
            labels.len()
        );
        let dir = crate::tests::Folder::new("deviation-labels");
        let path = dir.path("scan.ply");
        std::fs::write(&path, text).unwrap();
        let mut s = Session::default();
        s.execute("solid.box", &json!({"length": 20, "width": 20, "height": 10, "corner": [0, 0, 0], "body_name": "Box"})).unwrap();
        s.execute("pointcloud.insert", &json!({"path": path, "name": "scan"})).unwrap();
        let params = json!({"cloud": "scan", "body": "Box", "shown_only": true, "per_point": true});
        for (values, shown) in [(json!([-1, 0, 30, 31, 40]), json!([0, 1, 2])), (json!([30, 40]), json!([2])), (json!([31, 40]), json!([]))] {
            s.execute("pointcloud.edit", &json!({"cloud": "scan", "filters": [{"property": "role", "values": values}]})).unwrap();
            assert_eq!(s.execute("pointcloud.deviation", &params).unwrap()["sample_indices"], shown, "{values}");
        }
    }

    #[test]
    fn sampling_is_every_nth_point_and_counted() {
        let pts: Vec<[f32; 3]> = (0..10).map(|i| [1.0 + i as f32, 5.0, 11.0]).collect();
        let mut s = box_and_cloud("sampled", &pts);
        let r = s.execute("pointcloud.deviation", &json!({"cloud": "scan", "body": "Box", "max_samples": 4, "per_point": true})).unwrap();
        assert_eq!((r["cloud_points"].as_u64(), r["sample_step"].as_u64(), r["sampled"].as_u64()), (Some(10), Some(3), Some(4)));
        assert_eq!(r["distances"].as_array().map(Vec::len), Some(4));
        assert!(r["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap_or("").contains("one point in every 3")));
        assert_eq!((sample_step(10, 4), sample_step(10, 10), sample_step(10, 5), sample_step(0, 5)), (3, 1, 2, 1));
    }

    #[test]
    fn an_empty_cloud_has_no_statistics_not_zero() {
        let mut s = box_and_cloud("empty", &[[5.0, 5.0, 11.0]]);
        s.doc_mut().point_clouds[0].points = solidcraft_doc::point_cloud::Points::new(std::sync::Arc::from(Vec::<f32>::new()));
        let r = s.execute("pointcloud.deviation", &json!({"cloud": "scan", "body": "Box"})).unwrap();
        assert_eq!((r["sampled"].as_u64(), r["measured"].as_u64()), (Some(0), Some(0)));
        for k in ["mean_abs_mm", "rms_mm", "max_abs_mm", "within_tolerance_fraction", "mean_signed_mm"] {
            assert!(r[k].is_null(), "{k} must be null: {r}");
        }
    }

    #[test]
    fn a_number_picks_the_cloud_with_that_id_before_a_cloud_with_that_name() {
        // The first cloud, 1 mm above the box, is named after the second cloud's id; the
        // second cloud lies 3 mm above it.
        let mut s = box_and_cloud("id-first", &[[5.0, 5.0, 11.0]]);
        s.execute("pointcloud.insert", &json!({"path": ply("id-first-2", &[[5.0, 5.0, 13.0]]), "name": "second"})).unwrap();
        let second = s.doc.point_clouds[1].id;
        s.execute("pointcloud.edit", &json!({"cloud": "scan", "name": second.to_string()})).unwrap();
        let r = s.execute("pointcloud.deviation", &json!({"cloud": second, "body": "Box"})).unwrap();
        assert_eq!(r["cloud"], json!(second));
        assert!(close(f(&r, "max_abs_mm"), 3.0), "{r}");
        // A string is a name first: the first cloud.
        let r = s.execute("pointcloud.deviation", &json!({"cloud": second.to_string(), "body": "Box"})).unwrap();
        assert!(close(f(&r, "max_abs_mm"), 1.0), "{r}");
        // A face listed twice is measured once, and the list keeps its first order.
        let r = s.execute("pointcloud.deviation", &json!({"cloud": "second", "body": "Box", "faces": [3, 1, 3]})).unwrap();
        assert_eq!(r["faces"], json!([3, 1]));
        // A name two clouds share is refused, naming both.
        let third = s.execute("pointcloud.insert", &json!({"path": ply("id-first-3", &[[5.0, 5.0, 15.0]]), "name": "second"})).unwrap();
        let e = s.execute("pointcloud.deviation", &json!({"cloud": "second", "body": "Box"})).unwrap_err().to_string();
        assert!(e.contains(&format!("matching IDs: {second}, {};", third["cloud"])), "{e}");
    }

    #[test]
    fn bad_requests_are_refused() {
        let mut s = box_and_cloud("refused", &[[5.0, 5.0, 11.0]]);
        for p in [
            json!({"cloud": "scan", "body": "Nope"}),
            json!({"cloud": "nope", "body": "Box"}),
            json!({"cloud": "scan", "body": "Box", "faces": [99]}),
            json!({"cloud": "scan", "body": "Box", "faces": []}),
            json!({"cloud": "scan", "body": "Box", "faces": [0], "signed": true}),
            json!({"cloud": "scan", "body": "Box", "tolerance": 0}),
            json!({"cloud": "scan", "body": "Box", "max_samples": 0}),
        ] {
            assert!(s.execute("pointcloud.deviation", &p).is_err(), "{p} should be refused");
        }
    }
}
