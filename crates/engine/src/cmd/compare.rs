//! Compare Bodies: two versions of one part laid over each other. Both are measured, each
//! surface's distance to the other is sampled, and the places where only one of them has
//! material are found, measured and, on request, coloured. The places are found from the
//! surfaces ([`solidcraft_geom::compare`]): points of a B-rep's exact faces, each one's exact
//! distance to the other body and, where it deviates, the kernel's classification of it against
//! the other body (a mesh body's own triangles stand for its surface). So bodies that share almost
//! every face compare as well as any; each place's volume, centre and box are then measured
//! exactly, on the pieces of the two cuts a − b and b − a that lie there, as `inspect.measure`
//! measures a body.

use std::time::Duration;

use serde_json::Value;
use solidcraft_geom::Aabb3;
use solidcraft_geom::compare::{self, CompareOptions, Side};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::Vec3;
use solidcraft_kernel::api::{AreaPart, AreaPlace, AreaSample, AreaSamples};

use super::CommandSpec;
use crate::params::bad;
use crate::schema::compare::{
    Bounds, CompareParams, CompareSide, Comparison, Deviation, Deviations, Difference, MEASURE_REGIONS_MESSAGE, MeasuredBy, Region, Resolution,
    Sampling, SideTotal,
};
use crate::schema::{TypedContract, output_schema_for};
use crate::{Result, Sel, Session};

const CONTRACT: TypedContract<CompareParams> = TypedContract::new();

pub static COMMANDS: &[CommandSpec] = &[CommandSpec::new("inspect.compare", "Compare Bodies", crate::checked!("inspect.compare", compare_bodies))
    .icon("compare")
    .contract(&CONTRACT)
    .output(output_schema_for::<Comparison>)
    .params(
    "a, b: body names (default: the two selected bodies, or the design's only two), in world placement; tolerance?: mm (0.001 to 10, default 0.01): \
     surfaces closer than this agree; spacing?: mm (0.01 to 1000, default 0.5): the largest piece of a face sampled as one point, coarser for a body that \
     would need more than max_points? (10 000 to 50 million, default 2 million, 8 million for a mesh body) samples; max_regions? (1 to 1000, default 50): the most regions listed \
     and measured, chosen by the volume their surfaces suggest; the rest are counted in unlisted_regions; color?: true | {only_in_a?, only_in_b?: \"#rrggbb\"} \
     (colours the faces that hold a region, red where only a has material and green where only b has: the faces mostly beyond the tolerance, else the \
     one with the largest share; an undo step); measure_regions?: (default true) false skips the exact cuts a − b and b − a, so the regions' \
     volumes and centres are not measured, for bodies whose cuts would be long (each cut is stopped after 30 s or at its work budget) → a, b: volume_mm3, area_mm2, center_of_mass, bbox; difference: b − a; \
     tolerance_mm: the tolerance used; deviation: a_to_b, b_to_a (max_mm, mean_mm, at, area_beyond_mm2, area_mm2 sampled, points: how many samples), max_mm: \
     the larger maximum; regions, largest first: index (from 1), side (only_in_a | only_in_b), material_of (the body that has the material), volume_mm3, \
     center and bbox (measured_by: \"boolean\": exact, the pieces of a − b or \
     b − a there, measured as inspect.measure does; \"sampled\": estimated along lines through the region, from where they cross the two surfaces, when the cut failed, timed out, or hit its work budget; \"not measured\": the cut was cancelled, was not asked for, a body encloses no volume, or no volume could be measured, so volume_mm3 and center are null and not_measured says why), area_mm2 (area_a_mm2 on a plus area_b_mm2 on b), max_deviation_mm, at, faces_a, faces_b \
     (face indices, as model.faces lists them), resolution (along, line_spacing_mm, lines, skipped_lines: the lines the volume was sampled along; no lines where the cut measured it); \
     only_in_a, only_in_b: regions (how many listed regions are on that side) and volume_mm3 (their volume together, null when one of them is not measured); \
     unlisted_regions: the regions past max_regions, counted but not measured; identical: true only with no region listed or unlisted, no deviating \
     point left out of them, and no face that could not be read nor point that could not be measured; verdict, which adds \"(and N more, not measured)\" for unlisted regions; warnings (faces that could not be read, points that \
     could not be measured or placed in a region, a body that encloses no volume, a cut that could not be made or was stopped); sampling: spacing_mm, points_a, points_b (how many points of each surface were read); colored_faces, with \
     color: how many faces were coloured. The regions are found from the two \
     surfaces, so near-identical bodies compare too",
)];

/// Default colours: red for material only `a` has, green for material only `b` has.
const ONLY_IN_A: [u8; 3] = [0xe0, 0x31, 0x31];
const ONLY_IN_B: [u8; 3] = [0x2f, 0x9e, 0x44];

fn side_of(s: Side) -> CompareSide {
    match s {
        Side::OnlyInA => CompareSide::OnlyInA,
        Side::OnlyInB => CompareSide::OnlyInB,
    }
}

/// A number parameter in `range`, `default` when absent.
fn number(cmd: &str, p: &Value, key: &str, default: f64, range: std::ops::RangeInclusive<f64>) -> Result<f64> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite() && range.contains(x))
            .ok_or_else(|| bad(cmd, format!("`{key}` must be a number from {} to {}", range.start(), range.end()))),
    }
}

/// The two bodies: `a` and `b`, else the two selected bodies, else the design's only two.
fn pair(s: &Session, st: &solidcraft_doc::ModelState, p: &Value, cmd: &str) -> Result<(String, String)> {
    let given = |k: &str| -> Result<Option<String>> {
        match p.get(k) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::String(n)) => Ok(Some(n.clone())),
            Some(_) => Err(bad(cmd, format!("`{k}` must be a body name"))),
        }
    };
    let (a, b) = match (given("a")?, given("b")?) {
        (Some(a), Some(b)) => (a, b),
        (None, None) => {
            let selected: Vec<String> =
                s.selected_items()?.into_iter().filter_map(|x| if let Sel::Body { name } = x { Some(name) } else { None }).collect();
            let all: Vec<String> = st.bodies.iter().map(|b| b.name.clone()).collect();
            match (selected.as_slice(), all.as_slice()) {
                ([a, b], _) | (_, [a, b]) => (a.clone(), b.clone()),
                _ => return Err(bad(cmd, "give `a` and `b` (or select two bodies)")),
            }
        }
        _ => return Err(bad(cmd, "give both `a` and `b`")),
    };
    for n in [&a, &b] {
        if st.body(n).is_none() {
            return Err(bad(cmd, format!("no body `{n}`")));
        }
    }
    if a == b {
        return Err(bad(cmd, "`a` and `b` must be two different bodies"));
    }
    Ok((a, b))
}

fn colours(cmd: &str, p: &Value) -> Result<Option<[[u8; 3]; 2]>> {
    match p.get("color") {
        None | Some(Value::Null) | Some(Value::Bool(false)) => Ok(None),
        Some(Value::Bool(true)) => Ok(Some([ONLY_IN_A, ONLY_IN_B])),
        Some(Value::Object(o)) => {
            let pick = |k: &str, d: [u8; 3]| match o.get(k) {
                None | Some(Value::Null) => Ok(d),
                Some(v) => {
                    super::inspect::color_param(v).ok_or_else(|| bad(cmd, format!("`color.{k}` must be \"#rrggbb\" or [r, g, b] with values 0–255")))
                }
            };
            Ok(Some([pick("only_in_a", ONLY_IN_A)?, pick("only_in_b", ONLY_IN_B)?]))
        }
        Some(_) => Err(bad(cmd, "`color` must be true or {only_in_a, only_in_b}")),
    }
}

fn v3(v: &Value) -> Option<Vec3> {
    crate::params::vec3(v)
}

/// b − a of the two bodies' measures.
fn difference(ma: &Value, mb: &Value) -> Difference {
    let f = |m: &Value, k: &str| m.get(k).and_then(Value::as_f64);
    let sub = |x: Option<f64>, y: Option<f64>| x.zip(y).map(|(x, y)| y - x);
    let (va, vb) = (f(ma, "volume_mm3"), f(mb, "volume_mm3"));
    let com = v3(&ma["center_of_mass"]).zip(v3(&mb["center_of_mass"])).map(|(a, b)| b - a);
    let corner = |k: &str| v3(&ma["bbox"][k]).zip(v3(&mb["bbox"][k])).map(|(a, b)| (b - a).into());
    Difference {
        volume_mm3: sub(va, vb),
        volume_percent: va.zip(vb).filter(|(a, _)| a.abs() > 0.0).map(|(a, b)| 100.0 * (b - a) / a),
        area_mm2: sub(f(ma, "area_mm2"), f(mb, "area_mm2")),
        center_of_mass: com.map(Into::into),
        center_of_mass_distance_mm: com.map(Vec3::len),
        bbox_min: corner("min"),
        bbox_max: corner("max"),
    }
}

/// What makes the comparison less certain, for each body: faces of it the comparison could not
/// read (the kernel could not open, cut or evaluate them), so it reads the body's surface without
/// them; points of it whose distance to the other body the kernel could not measure, left out too;
/// and, for the two together, deviating points in no region ([`unplaced_warning`]). Nothing else
/// about a body needs saying: its volume is integrated on its exact faces, and a body that is not
/// closed (read off its edges) measures no volume, its regions saying why theirs are not measured.
fn warnings(bodies: [(&str, Gaps); 2], unplaced: usize) -> Vec<String> {
    let of_body = |(name, gaps): &(&str, Gaps)| [unread_warning(name, gaps.faces), unmeasured_warning(name, gaps.points)];
    bodies.iter().flat_map(of_body).flatten().chain(unplaced_warning(unplaced)).collect()
}

/// What of one body's surface the comparison did without: faces that could not be read, and
/// points whose distance to the other body could not be measured.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Gaps {
    faces: usize,
    points: usize,
}

/// The warning for `points` points of body `name` the kernel could not measure, none for none.
fn unmeasured_warning(name: &str, points: usize) -> Option<String> {
    (points > 0)
        .then(|| format!("`{name}`: the distance to the other body could not be measured at {points} point(s) of its surface, which are left out"))
}

/// The warning for `points` deviating points in no region, none for none.
fn unplaced_warning(points: usize) -> Option<String> {
    (points > 0).then(|| {
        format!(
            "the surfaces lie further apart than the tolerance at {points} point(s) where the kernel could not tell which body has the \
             material (within a body's own tolerance of its surface): they are in no region"
        )
    })
}

/// The warning for body `name` with `unread` faces the comparison could not read, none for none.
fn unread_warning(name: &str, unread: usize) -> Option<String> {
    (unread > 0).then(|| {
        let faces = if unread == 1 { "one of its faces".to_string() } else { format!("{unread} of its faces") };
        format!("`{name}`: {faces} could not be read, so the comparison reads its surface without them and the regions near them are unreliable")
    })
}

/// One body's surface as the comparison reads it: the body with its name, whether it is closed
/// (read off its edges), and for a mesh body its own triangles, which are its surface
/// ([`super::mesh::own_triangles`]); a B-rep is read on its exact faces, through the kernel.
struct Surface<'a> {
    name: &'a str,
    body: &'a solidcraft_kernel::Body,
    closed: bool,
    mesh_body: Option<MeshBody>,
}

/// A mesh body's triangles, with their search tree, made when first asked for (the comparison of
/// two mesh bodies makes its own).
struct MeshBody {
    mesh: std::sync::Arc<solidcraft_geom::Mesh>,
    tree: std::sync::OnceLock<compare::TriangleTree>,
}

impl MeshBody {
    fn tree(&self) -> &compare::TriangleTree {
        self.tree.get_or_init(|| compare::TriangleTree::new(&self.mesh))
    }
}

/// What [`compare_surfaces`] found: the comparison, how many points each surface was read at,
/// and what each was read without.
type Compared = (compare::Comparison, [usize; 2], [Gaps; 2]);

/// The points a B-rep is read at, at most about, when `max_points` does not say: a 700 mm cube one
/// every 1.2 mm. A mesh body takes [`CompareOptions::default`]'s four times as many: its samples
/// are the corners and centres of triangles, several to a square of the spacing, where a face
/// gives one.
const MAX_POINTS: usize = 2_000_000;

/// Points of a surface held at once, about: each part of them is measured, and all but those that
/// deviate are dropped ([`compare::Taken`]) before the next is read, so the memory a comparison
/// takes does not grow with the points asked for. A million take about 100 MB, and are enough for
/// each of the kernel's threads to measure many on its copy of the other body.
const SAMPLES_AT_ONCE: usize = 1 << 20;

/// Lines a region's volume is sampled along when its cut fails, about (a grid of about 63 each
/// way across the region's box): each is a ray cast at each body's exact faces, where the
/// comparison of two mesh bodies crosses [`CompareOptions::max_lines`] lines with triangles.
const SAMPLED_LINES: usize = 4_000;

/// Points of a mesh body's distances measured between two looks for a cancel.
const DISTANCE_CHUNK: usize = 4096;

/// How much more than the least distance the kernel's closest-point solve measures (mm) a
/// B-rep's may be: far below the finest tolerance (0.001 mm), and it lets a point on the other
/// body's surface take one local solve.
const DISTANCE_SLACK: f64 = 1e-6;

impl Surface<'_> {
    fn of(b: &solidcraft_doc::ModelBody) -> Surface<'_> {
        let mesh_body = super::mesh::own_triangles(b).map(|mesh| MeshBody { mesh, tree: std::sync::OnceLock::new() });
        Surface { name: &b.name, body: &b.body, closed: b.is_closed(), mesh_body }
    }

    /// An error of the command about this body.
    fn bad(&self, what: impl std::fmt::Display) -> crate::EngineError {
        bad("inspect.compare", format!("`{}`: {what}", self.name))
    }

    /// The spacing its samples lie at: `spacing`, or coarser to keep to about `max` of them; `None`
    /// once cancelled.
    fn spacing(&self, spacing: f64, max: usize) -> Result<Option<f64>> {
        if let Some(m) = &self.mesh_body {
            return Ok(compare::mesh_spacing(&m.mesh, spacing, max, &caller_cancelled));
        }
        // (the kernel says it with the first points)
        Ok(self.area_samples(spacing, max, AreaPart { from: AreaPlace::default(), about: 1 })?.map(|made| made.spacing))
    }

    /// A part of the samples of a B-rep's faces; `None` once cancelled.
    fn area_samples(&self, spacing: f64, max: usize, part: AreaPart) -> Result<Option<AreaSamples>> {
        match self.body.area_samples(spacing, max, part) {
            // A query stopped by a cancel is the cancel, not a failure of the body.
            Err(_) if caller_cancelled() => Ok(None),
            made => made.map(Some).map_err(|e| self.bad(e)),
        }
    }

    /// Its samples `spacing` apart (at most about `max`: [`Surface::spacing`]), handed to `take`
    /// about [`SAMPLES_AT_ONCE`] at a time, with how many faces could not be read; `None` once
    /// cancelled or `take` gives none.
    fn samples(&self, spacing: f64, max: usize, take: &mut dyn FnMut(Vec<compare::Sample>) -> Result<Option<()>>) -> Result<Option<usize>> {
        if let Some(m) = &self.mesh_body {
            let mut failure = None;
            let all = compare::mesh_samples(&m.mesh, spacing, SAMPLES_AT_ONCE, &caller_cancelled, &mut |part| {
                take(part).unwrap_or_else(|e| {
                    failure = Some(e);
                    None
                })
            });
            return failure.map_or(Ok(all.map(|()| 0)), Err);
        }
        let mut unread = 0;
        let mut next = Some(AreaPlace::default());
        while let Some(from) = next {
            let Some(made) = self.area_samples(spacing, max, AreaPart { from, about: SAMPLES_AT_ONCE })? else { return Ok(None) };
            (next, unread) = (made.next, unread + made.unsampled.len());
            let sample = |p: AreaSample| compare::Sample {
                point: Vec3::new(p.point[0], p.point[1], p.point[2]),
                area: p.area,
                face: u32::try_from(p.face).unwrap_or(u32::MAX),
                distance: f64::NAN,
                inside: None,
            };
            if take(made.points.into_iter().map(sample).collect())?.is_none() {
                return Ok(None);
            }
        }
        Ok(Some(unread))
    }

    /// What its samples `spacing` apart show against the surface `to`: each part of them measured
    /// on it and taken, with how many points were read and what it was read without. `None` once
    /// cancelled.
    fn against(&self, to: &Surface<'_>, spacing: f64, max: usize, o: &CompareOptions) -> Result<Option<(compare::Taken, usize, Gaps)>> {
        let (mut taken, mut read) = (compare::Taken::new(o), 0);
        let unread = self.samples(spacing, max, &mut |mut part| {
            read += part.len();
            let at: Vec<Vec3> = part.iter().map(|s| s.point).collect();
            let Some(found) = to.distances(&at).map_err(|e| to.bad(format!("measuring distances to it failed: {e}")))? else { return Ok(None) };
            part.iter_mut().zip(found).for_each(|(s, (d, side))| (s.distance, s.inside) = (d, side));
            part.retain(|s| !s.distance.is_nan());
            taken.add(&part);
            Ok(Some(()))
        })?;
        let points = read - taken.points();
        Ok(unread.map(|faces| (taken, read, Gaps { faces, points })))
    }

    /// The distance from each of `points` to this surface (on a B-rep, the least to
    /// [`DISTANCE_SLACK`]), NaN where it cannot be measured, and whether it lies in the body, where
    /// a B-rep's nearest face tells that; `None` once cancelled.
    fn distances(&self, points: &[Vec3]) -> Result<Option<Vec<(f64, Option<bool>)>>> {
        if let Some(m) = &self.mesh_body {
            let tree = m.tree();
            let mut out = Vec::with_capacity(points.len());
            for chunk in points.chunks(DISTANCE_CHUNK) {
                if caller_cancelled() {
                    return Ok(None);
                }
                out.extend(chunk.iter().map(|p| (tree.nearest(*p).map_or(f64::NAN, |(d, _)| d), None)));
            }
            return Ok(Some(out));
        }
        match self.body.surface_distances(points, DISTANCE_SLACK) {
            // A query a cancel stopped is the cancel, not a failure of the body.
            _ if caller_cancelled() => Ok(None),
            // (a B-rep that is not closed encloses nothing, as [`Surface::inside`] says)
            Ok(found) => Ok(Some(found.into_iter().map(|d| d.map_or((f64::NAN, None), |(d, side)| (d, side.filter(|_| self.closed)))).collect())),
            Err(e) => Err(e.into()),
        }
    }

    /// Whether each of `points`, which lie `far` from the surface ([`Surface::distances`]), lies in
    /// the body, as the kernel classifies it (`None` for one it cannot tell, such as one within the
    /// body's own tolerance of its surface); a mesh body by its own triangles, closed or not, as
    /// the comparison of two meshes does. A B-rep that is not closed encloses nothing: every point
    /// is outside it. `None` once cancelled.
    fn inside(&self, points: &[Vec3], far: &[f64]) -> Result<Option<Vec<Option<bool>>>> {
        if let Some(m) = &self.mesh_body {
            let index = m.mesh.inside_index();
            return Ok(Some(points.iter().map(|p| Some(index.contains(*p))).collect()));
        }
        if !self.closed {
            return Ok(Some(vec![Some(false); points.len()]));
        }
        // The distances are at most the slack more than the least.
        let clear: Vec<f64> = far.iter().map(|d| (d - DISTANCE_SLACK).max(0.0)).collect();
        match self.body.material_at_points(points, &clear) {
            _ if caller_cancelled() => Ok(None),
            Ok(out) => Ok(Some(out)),
            // A body with no exact form to copy classifies the points in one call.
            Err(_) => Ok(Some(
                self.body
                    .classify_points(points)?
                    .into_iter()
                    .map(|c| match c {
                        solidcraft_kernel::PointClass::Inside => Some(true),
                        solidcraft_kernel::PointClass::Outside => Some(false),
                        solidcraft_kernel::PointClass::OnBoundary => None,
                    })
                    .collect(),
            )),
        }
    }

    /// Where the lines through `at` along `axis` cross the body, for a region's sampled volume: a
    /// mesh body's where they cross its triangles, a B-rep's from rays cast along +axis from
    /// `below` the body, all in one kernel session. A line is `None` where its ray cannot be cast
    /// or meets the body an odd number of times (a graze); the whole is `None` once stopped, or
    /// where the kernel gives no session.
    fn crossings(&self, at: &[Vec3], axis: usize, below: f64) -> Option<Vec<compare::Crossed>> {
        if let Some(m) = &self.mesh_body {
            let tree = m.tree();
            return Some(at.iter().map(|p| Some(tree.crossings(*p, axis))).collect());
        }
        // A ray through an edge meets both its faces there, within the body's ray tolerance
        // (the kernel's, from its edges' and vertices' own): one crossing.
        let one = self.body.ray_tolerance();
        let mut direction = [0.0; 3];
        *direction.get_mut(axis)? = 1.0;
        solidcraft_kernel::probe::probe(self.body, "compare bodies", |probe| {
            let mut out = Vec::with_capacity(at.len());
            for (i, p) in at.iter().enumerate() {
                if i.is_multiple_of(64) && caller_cancelled() {
                    return None;
                }
                let mut origin = [p.x, p.y, p.z];
                *origin.get_mut(axis)? = below;
                out.push(probe.ray_hits(origin, direction).and_then(|hits| {
                    let mut along: Vec<f64> = hits.iter().map(|h| below + h.distance).collect();
                    along.sort_by(f64::total_cmp);
                    along.dedup_by(|next, last| *next - *last <= one);
                    along
                        .len()
                        .is_multiple_of(2)
                        .then(|| along.into_iter().enumerate().map(|(i, t)| (t, if i.is_multiple_of(2) { 1 } else { -1 })).collect())
                }));
            }
            Some(out)
        })
        .ok()
        .flatten()
    }
}

/// A region's volume, centre and box, measured or sampled.
#[derive(Clone, Copy, Debug)]
struct Measured {
    volume: f64,
    center: Vec3,
    bbox: Aabb3,
    /// The lines it was measured along, when it was measured along lines here.
    lines: Option<compare::Lines>,
}

#[derive(Clone, Copy, Debug)]
enum MeasureKind {
    Boolean,
    Sampled,
}

#[derive(Clone, Copy, Debug)]
enum RegionMeasure {
    Measured { kind: MeasureKind, value: Measured },
    Unmeasured,
}

impl RegionMeasure {
    fn value(self) -> Option<Measured> {
        match self {
            RegionMeasure::Measured { value, .. } => Some(value),
            RegionMeasure::Unmeasured => None,
        }
    }
}

/// How long each exact cut may run before it is stopped, at the kernel's next check for a stop:
/// the practical bound on the time a comparison takes. Two surfaces lying almost on each other
/// (two sweeps of one path a tenth of a millimetre apart) make the boolean march along their whole
/// near-tangent intersection; the reproducer's cuts took 27 to 100 s, real cables more than 400 s,
/// and they often failed at the end (#24537). The cuts of a normal comparison take well under a
/// second to a few seconds. The regions and deviations, found on the surfaces, need no cut.
const CUT_TIME_LIMIT: Duration = Duration::from_secs(30);

/// The work each exact cut may do, in the kernel's checks for a stop
/// ([`solidcraft_kernel::within_polls`]: a count of work, never of time, so a cut stops at the same
/// point on every machine): [`CUT_BUDGET_BASE`] and [`CUT_BUDGET_PER_FACE`] for each face of the
/// two bodies. A deterministic upper bound, under [`CUT_TIME_LIMIT`], which is the practical one:
/// how many checks a boolean makes a second is not measured.
///
/// Generous: the most work a valid kernel call is recorded to have spent is 1,746,027 checks, a
/// `planar_regions_boolean` of a large STEP part (solidcore-ops' `fuel` notes, with no time
/// attached), ten times the kernel corpus's most (171,864). A cut of two versions of one part is
/// one boolean and the check of its result; the base allows more than twice that record.
const CUT_BUDGET_BASE: u64 = 4_000_000;
/// The budget a cut gains for each face of the two bodies: larger parts may need more work.
const CUT_BUDGET_PER_FACE: u64 = 2_000;

/// The work budget of the cut of `a` and `b`, either way round ([`CUT_BUDGET_BASE`]).
fn cut_budget(a: &solidcraft_kernel::Body, b: &solidcraft_kernel::Body) -> u64 {
    let faces = u64::try_from(a.face_count().saturating_add(b.face_count())).unwrap_or(u64::MAX);
    CUT_BUDGET_BASE.saturating_add(CUT_BUDGET_PER_FACE.saturating_mul(faces))
}

/// What one exact cut may spend: kernel checks ([`cut_budget`]) and time ([`CUT_TIME_LIMIT`]).
#[derive(Clone, Copy, Debug)]
struct CutLimits {
    checks: u64,
    time: Duration,
}

#[cfg(test)]
thread_local! {
    /// The limits of the cuts a − b and b − a made on this thread, in place of [`cut_budget`]'s and
    /// [`CUT_TIME_LIMIT`] (`None`: those), for tests.
    static TEST_BUDGETS: std::cell::Cell<Option<[Option<u64>; 2]>> = const { std::cell::Cell::new(None) };
    static TEST_TIME_LIMIT: std::cell::Cell<Option<Duration>> = const { std::cell::Cell::new(None) };
    static TEST_FAILURES: std::cell::Cell<Option<[Option<&'static str>; 2]>> = const { std::cell::Cell::new(None) };
}

/// Run `f` with the cuts a − b and b − a given these work budgets (`None`: [`cut_budget`]'s), for
/// tests.
#[cfg(test)]
fn with_cut_budgets<R>(budgets: [Option<u64>; 2], f: impl FnOnce() -> R) -> R {
    struct Restore(Option<[Option<u64>; 2]>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_BUDGETS.with(|b| b.set(self.0));
        }
    }
    let _restore = Restore(TEST_BUDGETS.with(|b| b.replace(Some(budgets))));
    f()
}

/// Run `f` with every cut given `limit` of time instead of [`CUT_TIME_LIMIT`], for tests (zero:
/// stopped before it starts, the same on every machine).
#[cfg(test)]
fn with_cut_time_limit<R>(limit: Duration, f: impl FnOnce() -> R) -> R {
    struct Restore(Option<Duration>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_TIME_LIMIT.with(|t| t.set(self.0));
        }
    }
    let _restore = Restore(TEST_TIME_LIMIT.with(|t| t.replace(Some(limit))));
    f()
}

/// Run `f` with the cuts a − b and b − a failing with these messages (`None`: run normally), for
/// tests.
#[cfg(test)]
fn with_cut_failures<R>(failures: [Option<&'static str>; 2], f: impl FnOnce() -> R) -> R {
    struct Restore(Option<[Option<&'static str>; 2]>);
    impl Drop for Restore {
        fn drop(&mut self) {
            TEST_FAILURES.with(|x| x.set(self.0));
        }
    }
    let _restore = Restore(TEST_FAILURES.with(|x| x.replace(Some(failures))));
    f()
}

/// Why a cut gave nothing to measure.
#[derive(Debug)]
enum CutFailure {
    /// The kernel could not make it: its words.
    Failed(String),
    /// It ran past its work budget (this many of the kernel's checks) and was stopped.
    OverBudget(u64),
    /// It ran past its time limit and was stopped.
    OverTime(Duration),
    /// The work it belongs to was cancelled (the design closed, its job or request cancelled).
    Cancelled,
}

/// Whether the work running on this thread was cancelled by whoever waits for it: the token over
/// it (a design closing, a job's Cancel) or the watch over it (an agent's request cancelled).
pub(crate) fn caller_cancelled() -> bool {
    solidcraft_kernel::stop_token().is_some_and(|t| t.is_cancelled()) || solidcraft_kernel::watch::cancelled()
}

/// Run `f` with its kernel work stopped once `limit` has passed, at the kernel's next check: a
/// timer thread stops a token over the work (linked to the one already over it), and ends as soon
/// as `f` does, joined before this returns. With `f`'s answer, whether the time ran out. A zero
/// `limit` stops the work before it starts; with no thread to time it, the work runs unlimited.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn within_time<R>(limit: Duration, f: impl FnOnce() -> R) -> (R, bool) {
    use std::sync::mpsc;
    let timer = solidcraft_kernel::Stop::new();
    if limit.is_zero() {
        timer.stop();
    }
    let (done, finished) = mpsc::channel::<()>();
    std::thread::scope(|scope| {
        let watch = (!limit.is_zero())
            .then(|| {
                let timer = timer.clone();
                std::thread::Builder::new()
                    .name("solidcraft-kernel-timer".into())
                    .stack_size(64 << 10)
                    .spawn_scoped(scope, move || {
                        // Woken when `f` ends (its sender dropped), else stops it at the limit.
                        if let Err(mpsc::RecvTimeoutError::Timeout) = finished.recv_timeout(limit) {
                            timer.stop();
                        }
                    })
                    .ok()
            })
            .flatten();
        let answer = timer.within(f);
        drop(done);
        if let Some(watch) = watch {
            let _ = watch.join();
        }
        (answer, timer.is_stopped())
    })
}

/// The browser has no threads to time the work with: only the work budget bounds it.
#[cfg(target_arch = "wasm32")]
pub(crate) fn within_time<R>(_: Duration, f: impl FnOnce() -> R) -> (R, bool) {
    (f(), false)
}

/// The pieces of `from` − `tool`, the material only `from` has, each measured as
/// `inspect.measure` measures a body (none when `tool` takes all of it), the cut and its measures
/// stopped at `limits`. A cut stopped builds on copies: the bodies are as they were, and the
/// kernel it ran on is replaced.
fn cut_pieces(from: &solidcraft_kernel::Body, tool: &solidcraft_kernel::Body, limits: CutLimits) -> std::result::Result<Vec<Measured>, CutFailure> {
    let ((made, spent), late) = within_time(limits.time, || {
        solidcraft_kernel::within_polls(limits.checks, || -> std::result::Result<Vec<Measured>, String> {
            // SMLib's check of the difference runs here: one it refuses is not measured.
            let rest = solidcraft_kernel::validating(solidcraft_kernel::Validation::EachStep, || {
                solidcraft_kernel::boolean(from, tool, solidcraft_kernel::BoolOp::Cut)
            })
            .0
            .map_err(|e| e.to_string())?;
            let Some(rest) = rest else { return Ok(Vec::new()) };
            rest.lumps()
                .map_err(|e| e.to_string())?
                .iter()
                .map(|piece| {
                    let m = solidcraft_kernel::measure_mass(piece).map_err(|e| e.to_string())?;
                    Ok(Measured { volume: m.volume, center: m.centroid, bbox: m.bbox, lines: None })
                })
                .collect()
        })
    });
    match made {
        Ok(pieces) => Ok(pieces),
        Err(_) if spent => Err(CutFailure::OverBudget(limits.checks)),
        Err(_) if late => Err(CutFailure::OverTime(limits.time)),
        Err(_) if caller_cancelled() => Err(CutFailure::Cancelled),
        Err(e) => Err(CutFailure::Failed(e)),
    }
}

/// How much of `piece` lies by `region`: the volume their boxes, each grown by `pad`, share
/// (0 when they do not meet). Grown, so a region found as a flat patch of surface still holds
/// the piece on it.
fn overlap(piece: &Aabb3, region: &Aabb3, pad: f64) -> f64 {
    let shared = piece.inflated(pad).intersection(&region.inflated(pad));
    if shared.is_empty() {
        return 0.0;
    }
    let d = shared.size();
    d.x * d.y * d.z
}

/// Each region's exact measure: the pieces of the cut on its side (a − b for material only `a`
/// has, b − a for material only `b` has), each given to the region of that side whose box holds
/// most of it, summed. When a side's cut fails (`Failed`, `OverBudget`, or `OverTime`), its
/// regions fall back to the volume `sampled` measures along lines (`MeasureKind::Sampled`) where
/// it gives one; cancelled cuts and regions without a cut piece stay `Unmeasured`. Each side's cut
/// runs on its own, so one failing leaves the other's exact measures intact.
fn exact_regions(
    a: &solidcraft_kernel::Body,
    b: &solidcraft_kernel::Body,
    c: &compare::Comparison,
    pad: f64,
    sampled: &dyn Fn(&compare::Region) -> Option<Measured>,
) -> (Vec<RegionMeasure>, Vec<String>) {
    let sides = [Side::OnlyInA, Side::OnlyInB];
    let wanted: Vec<Side> = sides.into_iter().filter(|side| c.regions.iter().any(|r| r.side == *side)).collect();
    // Each cut's limits, taken here: the cuts run on other threads.
    #[cfg(test)]
    let (given, time, forced_failure) = (
        |side: Side| TEST_BUDGETS.with(std::cell::Cell::get).and_then(|[ab, ba]| if side == Side::OnlyInA { ab } else { ba }),
        TEST_TIME_LIMIT.with(std::cell::Cell::get).unwrap_or(CUT_TIME_LIMIT),
        |side: Side| TEST_FAILURES.with(std::cell::Cell::get).and_then(|[ab, ba]| if side == Side::OnlyInA { ab } else { ba }),
    );
    #[cfg(not(test))]
    let (given, time, forced_failure) = (|_: Side| -> Option<u64> { None }, CUT_TIME_LIMIT, |_: Side| -> Option<&'static str> { None });
    let limits = |side: Side| CutLimits { checks: given(side).unwrap_or_else(|| cut_budget(a, b)), time };
    let jobs: Vec<(Side, CutLimits, Option<&'static str>)> = wanted.iter().map(|side| (*side, limits(*side), forced_failure(*side))).collect();
    let cuts = solidcraft_kernel::map_on_threads(&jobs, 2, |(side, limits, failure)| {
        if let Some(msg) = failure {
            return Err(CutFailure::Failed((*msg).to_string()));
        }
        match side {
            Side::OnlyInA => cut_pieces(a, b, *limits),
            Side::OnlyInB => cut_pieces(b, a, *limits),
        }
    });
    // (volume, volume × centre, box) of the pieces each region holds.
    let mut sums: Vec<Option<(f64, Vec3, Aabb3)>> = vec![None; c.regions.len()];
    let mut failed = Vec::new();
    for (side, cut) in wanted.iter().zip(cuts) {
        let pieces = match cut {
            Some(Ok(pieces)) => pieces,
            Some(Err(e)) => {
                failed.push((*side, e));
                continue;
            }
            None => {
                failed.push((*side, CutFailure::Failed("the cut failed".to_string())));
                continue;
            }
        };
        for p in pieces.iter().filter(|p| p.volume.is_finite() && p.center.is_finite() && p.volume > 0.0) {
            let best = c
                .regions
                .iter()
                .enumerate()
                .filter(|(_, r)| r.side == *side)
                .map(|(i, r)| (i, overlap(&p.bbox, &r.bbox, pad)))
                .filter(|(_, o)| *o > 0.0)
                .max_by(|x, y| x.1.total_cmp(&y.1));
            let Some((i, _)) = best else { continue };
            if let Some(slot) = sums.get_mut(i) {
                let (v, m, bb) = slot.get_or_insert((0.0, Vec3::ZERO, Aabb3::EMPTY));
                *v += p.volume;
                *m += p.center * p.volume;
                *bb = bb.union(&p.bbox);
            }
        }
    }
    let mut measures: Vec<RegionMeasure> = sums
        .into_iter()
        .map(|x| match x {
            Some((v, m, bbox)) => {
                RegionMeasure::Measured { kind: MeasureKind::Boolean, value: Measured { volume: v, center: m / v, bbox, lines: None } }
            }
            None => RegionMeasure::Unmeasured,
        })
        .collect();
    // Fallback to the volume sampled along lines on Failed / OverBudget / OverTime (never
    // Cancelled).
    for (side, err) in &failed {
        if matches!(err, CutFailure::Cancelled) {
            continue;
        }
        // Under a time limit of its own, as the cut was: the regions it does not reach stay
        // unmeasured, and the side's note says so.
        within_time(CUT_TIME_LIMIT, || {
            for (r, slot) in c.regions.iter().zip(measures.iter_mut()) {
                if r.side == *side
                    && matches!(slot, RegionMeasure::Unmeasured)
                    && let Some(value) = sampled(r)
                {
                    *slot = RegionMeasure::Measured { kind: MeasureKind::Sampled, value };
                }
            }
        });
    }
    let mut notes: Vec<String> = failed
        .iter()
        .map(|(side, e)| {
            let (from, tool) = if *side == Side::OnlyInA { ("a", "b") } else { ("b", "a") };
            let (sampled, missing) =
                c.regions.iter().zip(&measures).filter(|(r, _)| r.side == *side).fold((0usize, 0usize), |(s, m), (_, res)| match res {
                    RegionMeasure::Measured { kind: MeasureKind::Sampled, .. } => (s + 1, m),
                    RegionMeasure::Unmeasured => (s, m + 1),
                    _ => (s, m),
                });
            let outcome = if matches!(e, CutFailure::Cancelled) || sampled == 0 {
                "its regions' volumes are not measured"
            } else if missing == 0 {
                "its regions' volumes are estimated by sampling"
            } else {
                "its regions' volumes are estimated by sampling where possible; the rest are not measured"
            };
            match e {
                CutFailure::Failed(e) => format!("the cut {from} − {tool} could not be made ({e}): {outcome}"),
                CutFailure::OverBudget(budget) => format!(
                    "the cut {from} − {tool} was stopped at its work budget of {budget} kernel {} (surfaces lying almost on each other make it \
                     very long): {outcome}",
                    if *budget == 1 { "check" } else { "checks" }
                ),
                CutFailure::OverTime(limit) => format!(
                    "the cut {from} − {tool} was stopped after {} s (surfaces lying almost on each other make it very long): {outcome}",
                    limit.as_secs_f64()
                ),
                CutFailure::Cancelled => format!("the cut {from} − {tool} was cancelled: {outcome}"),
            }
        })
        .collect();
    let unmatched = c
        .regions
        .iter()
        .zip(&measures)
        .filter(|(r, m)| matches!(m, RegionMeasure::Unmeasured) && !failed.iter().any(|(side, _)| *side == r.side))
        .count();
    if unmatched > 0 {
        notes.push(format!("{unmatched} region(s) held no piece of the cut: their volumes are not measured"));
    }
    (measures, notes)
}

/// Compare two bodies, one of them at least a B-rep, from points of their surfaces
/// ([`compare::compare_samples`]): each surface read about `o.spacing` apart (both at the coarser
/// of the two bodies' spacings, which keep to about `max` points each), each point's distance to
/// the other surface measured, and the points further than the tolerance classified against the
/// other body, all on the exact faces of a B-rep. With how many points each surface was read at
/// and what it was read without ([`Gaps`]). `None` once cancelled.
fn compare_surfaces(cmd: &str, bodies: [&Surface<'_>; 2], max: [usize; 2], o: &CompareOptions, each: compare::Each) -> Result<Option<Compared>> {
    let [a, b] = bodies;
    let reads = [(a, b, max[0]), (b, a, max[1])];
    // One spacing for both, the coarser.
    let mut h = o.spacing;
    for (own, (from, _, _)) in solidcraft_kernel::map_on_threads(&reads, 2, |(from, _, max)| from.spacing(o.spacing, *max)).into_iter().zip(&reads) {
        let Some(own) = own.ok_or_else(|| from.bad("reading its surface failed"))?? else { return Ok(None) };
        h = h.max(own);
    }
    let mut found = Vec::new();
    for (r, (from, _, _)) in solidcraft_kernel::map_on_threads(&reads, 2, |(from, to, max)| from.against(to, h, *max, o)).into_iter().zip(&reads) {
        let Some(r) = r.ok_or_else(|| from.bad("measuring its surface failed"))?? else { return Ok(None) };
        found.push(r);
    }
    let Ok([(sa, read_a, gaps_a), (sb, read_b, gaps_b)]) = <[_; 2]>::try_from(found) else { return Err(bad(cmd, "no such body")) };
    if let Some(empty) = [(a, read_a), (b, read_b)].iter().find(|x| x.1 == 0) {
        return Err(bad(cmd, format!("`{}` has no surface", empty.0.name)));
    }
    if let Some((_, to)) = [(&sa, b), (&sb, a)].iter().find(|x| x.0.points() == 0) {
        return Err(to.bad("the kernel could not measure how far the other body's surface lies from it"));
    }
    let failure = std::sync::Mutex::new(None);
    let inside = |from_a: bool, at: &[Vec3], far: &[f64]| -> Option<Vec<Option<bool>>> {
        let other = if from_a { b } else { a };
        match other.inside(at, far) {
            Ok(within) => within,
            Err(_) if caller_cancelled() => None,
            Err(e) => {
                if let Ok(mut f) = failure.lock() {
                    *f = Some(other.bad(format!("classifying the points that deviate failed: {e}")));
                }
                None
            }
        }
    };
    let found = compare::compare_samples(sa, sb, h, o, each, &caller_cancelled, &inside);
    if let Some(e) = failure.into_inner().ok().flatten() {
        return Err(e);
    }
    Ok(found.map(|c| (c, [read_a, read_b], [gaps_a, gaps_b])))
}

/// Whether the comparison found no difference: no region, listed or not, no deviating point left
/// out of the regions because its side could not be told, and nothing either surface was read
/// without ([`Gaps`]): a point that could not be measured may deviate, and so may a face that
/// could not be read, which two versions of one part often share, neither with a point there.
fn is_identical(c: &compare::Comparison, gaps: [Gaps; 2]) -> bool {
    c.regions.is_empty() && c.unlisted == 0 && c.unplaced == 0 && gaps == [Gaps::default(); 2]
}

/// How near two bodies' surfaces lie, by [`agree`].
pub(super) struct Agreement {
    /// Whether they lie within the tolerance of each other everywhere.
    pub same: bool,
    /// How far apart they are at most, in mm, and where.
    pub max: f64,
    pub at: Vec3,
    /// How many points of the two were measured.
    pub points: usize,
}

/// Whether two bodies' surfaces lie within `tolerance` mm of each other everywhere, and how far
/// apart they are at most.
pub(super) fn agree(cmd: &str, a: &solidcraft_doc::ModelBody, b: &solidcraft_doc::ModelBody, tolerance: f64) -> Result<Agreement> {
    let own = CompareOptions::default();
    let surfaces = [Surface::of(a), Surface::of(b)];
    let max = surfaces.each_ref().map(|s| if s.mesh_body.is_some() { own.max_points } else { MAX_POINTS });
    let options = CompareOptions { tolerance, spacing: 0.5, ..own };
    let each = |n: usize, job: &(dyn Fn(usize) + Sync)| {
        let jobs: Vec<usize> = (0..n).collect();
        solidcraft_kernel::for_each_on_threads(&jobs, 16, |i| job(*i));
    };
    let Some((c, _, gaps)) = compare_surfaces(cmd, surfaces.each_ref(), max, &options, &each)? else {
        return Err(crate::EngineError::Cancelled(cmd.into()));
    };
    let most = if c.b_to_a.max > c.a_to_b.max { &c.b_to_a } else { &c.a_to_b };
    Ok(Agreement { same: is_identical(&c, gaps), max: most.max, at: most.at, points: c.a_to_b.points + c.b_to_a.points })
}

fn deviation(d: &compare::Deviation) -> Deviation {
    Deviation { max_mm: d.max, mean_mm: d.mean, at: d.at.into(), area_beyond_mm2: d.beyond_area, area_mm2: d.area, points: d.points }
}

fn compare_bodies(s: &mut Session, p: &Value) -> Result<Value> {
    let cmd = "inspect.compare";
    let tolerance = number(cmd, p, "tolerance", 0.01, 0.001..=10.0)?;
    let spacing = number(cmd, p, "spacing", 0.5, 0.01..=1000.0)?;
    let points = |default: usize| -> Result<usize> { Ok(number(cmd, p, "max_points", default as f64, 1e4..=5e7)? as usize) };
    let (of_faces, of_mesh) = (points(MAX_POINTS)?, points(CompareOptions::default().max_points)?);
    let max_regions = number(cmd, p, "max_regions", 50.0, 1.0..=1000.0)? as usize;
    let colors = colours(cmd, p)?;
    let measure_regions = match p.get("measure_regions") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad(cmd, MEASURE_REGIONS_MESSAGE)),
    };
    let st = s.world_state()?;
    let (na, nb) = pair(s, &st, p, cmd)?;
    let (Some(ba), Some(bb)) = (st.body(&na), st.body(&nb)) else { return Err(bad(cmd, "no such body")) };
    if caller_cancelled() {
        return Err(crate::EngineError::Cancelled(cmd.into()));
    }
    let options = CompareOptions { tolerance, spacing, max_points: of_mesh, max_regions, ..CompareOptions::default() };
    let each = |n: usize, job: &(dyn Fn(usize) + Sync)| {
        let jobs: Vec<usize> = (0..n).collect();
        solidcraft_kernel::for_each_on_threads(&jobs, 16, |i| job(*i));
    };
    let surfaces = [Surface::of(ba), Surface::of(bb)];
    let (c, read, gaps) = match (&surfaces[0].mesh_body, &surfaces[1].mesh_body) {
        // Two mesh bodies: their own triangles are their surfaces.
        (Some(a), Some(b)) => {
            let Some(c) = compare::compare_until(&a.mesh, &b.mesh, &options, &each, &caller_cancelled) else {
                return Err(crate::EngineError::Cancelled(cmd.into()));
            };
            let read = [c.a_to_b.points, c.b_to_a.points];
            if let Some(name) = [&na, &nb].into_iter().zip(read).find_map(|(name, n)| (n == 0).then_some(name)) {
                return Err(bad(cmd, format!("`{name}` has no surface")));
            }
            (c, read, [Gaps::default(); 2])
        }
        _ => {
            let max = surfaces.each_ref().map(|s| if s.mesh_body.is_some() { of_mesh } else { of_faces });
            let Some(found) = compare_surfaces(cmd, surfaces.each_ref(), max, &options, &each)? else {
                return Err(crate::EngineError::Cancelled(cmd.into()));
            };
            found
        }
    };
    let measures_ab = solidcraft_kernel::map_on_threads(&[ba, bb], 2, |b| super::inspect::measure_json(b));
    if caller_cancelled() {
        return Err(crate::EngineError::Cancelled(cmd.into()));
    }
    let mut measured_ab =
        measures_ab.into_iter().zip([&na, &nb]).map(|(m, name)| m.ok_or_else(|| bad(cmd, format!("`{name}`: measuring it failed"))));
    let (Some(measure_a), Some(measure_b)) = (measured_ab.next(), measured_ab.next()) else { return Err(bad(cmd, "no such body")) };
    let (measure_a, measure_b) = (measure_a?, measure_b?);
    // A region whose cut fails is measured along lines through it instead: on two mesh bodies as
    // the comparison found it, else from where the lines cross a B-rep's exact faces and a mesh
    // body's own triangles.
    let cell = c.spacing.max(3.0 * tolerance).max(1e-6);
    let lowest = c.regions.iter().fold(Aabb3::EMPTY, |bx, r| bx.union(&r.bbox));
    let sampled = |r: &compare::Region| -> Option<Measured> {
        if surfaces.iter().all(|s| s.mesh_body.is_some()) {
            return (r.volume.is_finite() && r.volume > 0.0 && r.center.is_finite() && r.bbox.min.is_finite() && r.bbox.max.is_finite())
                .then_some(Measured { volume: r.volume, center: r.center, bbox: r.bbox, lines: None });
        }
        let reach = [ba, bb].iter().filter_map(|b| b.body.exact_bounds().ok()).fold(lowest, |bx, b| bx.union(&b));
        let lines = compare::line_volume(&r.bbox.inflated(cell), r.side, SAMPLED_LINES, &caller_cancelled, &|at, axis| {
            let below = match axis {
                0 => reach.min.x,
                1 => reach.min.y,
                _ => reach.min.z,
            } - 1.0;
            let both = solidcraft_kernel::map_on_threads(&[&surfaces[0], &surfaces[1]], 2, |s| s.crossings(at, axis, below));
            let [a, b] = <[_; 2]>::try_from(both).ok()?;
            Some([a??, b??])
        })?;
        (lines.volume.is_finite() && lines.volume > 0.0 && lines.lines.skipped < lines.lines.count).then_some(Measured {
            volume: lines.volume,
            center: lines.center,
            bbox: lines.bbox,
            lines: Some(lines.lines),
        })
    };
    // The regions' exact volumes, from the cuts of two bodies that enclose volumes, with a
    // sampled fallback when a cut fails, hits its work budget, or times out.
    let (measures, exact_notes) = if c.regions.is_empty() {
        (Vec::new(), Vec::new())
    } else if !measure_regions {
        (
            vec![RegionMeasure::Unmeasured; c.regions.len()],
            vec!["not asked (measure_regions: false): the regions' volumes are not measured".to_string()],
        )
    } else if ba.is_closed() && bb.is_closed() {
        let out = exact_regions(&ba.body, &bb.body, &c, c.spacing.max(tolerance), &sampled);
        if caller_cancelled() {
            return Err(crate::EngineError::Cancelled(cmd.into()));
        }
        out
    } else {
        (vec![RegionMeasure::Unmeasured; c.regions.len()], vec!["a body encloses no volume, so the regions' volumes are not measured".to_string()])
    };
    let measured = |i: usize| measures.get(i).copied().and_then(RegionMeasure::value);
    // Largest first: by volume, then (unmeasured) by area.
    let mut order: Vec<usize> = (0..c.regions.len()).collect();
    let key = |i: usize| (measured(i).map(|m| m.volume), c.regions.get(i).map_or(0.0, |r| r.area_a + r.area_b));
    order.sort_by(|&x, &y| match (key(x).0, key(y).0) {
        (Some(vx), Some(vy)) => vy.total_cmp(&vx),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => key(y).1.total_cmp(&key(x).1),
    });
    let reason = |i: usize| -> String {
        let side = c.regions.get(i).map(|r| r.side);
        let mine = |n: &&String| side.is_some_and(|s| n.starts_with(if s == Side::OnlyInA { "the cut a" } else { "the cut b" }));
        exact_notes.iter().find(mine).or_else(|| exact_notes.last()).cloned().unwrap_or_else(|| "the exact cut gave no piece here".to_string())
    };
    let axis = |k: usize| ["X", "Y", "Z"].get(k).copied().unwrap_or("?");
    let regions: Vec<Region> = order
        .iter()
        .enumerate()
        .filter_map(|(i, &k)| c.regions.get(k).map(|r| (i, k, r)))
        .map(|(i, k, r)| {
            let (measured_by, m, not_measured) = match measures.get(k) {
                Some(RegionMeasure::Measured { kind: MeasureKind::Boolean, value }) => (MeasuredBy::Boolean, Some(*value), None),
                Some(RegionMeasure::Measured { kind: MeasureKind::Sampled, value }) => (MeasuredBy::Sampled, Some(*value), None),
                _ => (MeasuredBy::NotMeasured, None, Some(reason(k))),
            };
            let bbox = m.map_or(r.bbox, |m| m.bbox);
            Region {
                index: i + 1,
                side: side_of(r.side),
                material_of: if r.side == Side::OnlyInA { na.clone() } else { nb.clone() },
                volume_mm3: m.map(|m| m.volume),
                measured_by,
                not_measured,
                area_mm2: r.area_a + r.area_b,
                area_a_mm2: r.area_a,
                area_b_mm2: r.area_b,
                max_deviation_mm: r.max_deviation,
                at: r.at.into(),
                center: m.map(|m| m.center.into()),
                bbox: Bounds { min: bbox.min.into(), max: bbox.max.into() },
                faces_a: r.faces_a.iter().map(|x| x.0).collect(),
                faces_b: r.faces_b.iter().map(|x| x.0).collect(),
                resolution: {
                    let lines = m.and_then(|m| m.lines).unwrap_or(r.lines);
                    Resolution {
                        along: axis(lines.axis).to_string(),
                        line_spacing_mm: lines.spacing,
                        lines: lines.count,
                        skipped_lines: lines.skipped,
                    }
                },
            }
        })
        .collect();
    // A side's total, or none when one of its regions is not measured.
    let total = |side: Side| {
        let mut count = 0usize;
        let mut sum = Some(0.0f64);
        let mut any_sampled = false;
        for (i, r) in c.regions.iter().enumerate() {
            if r.side != side {
                continue;
            }
            count += 1;
            match measures.get(i) {
                Some(RegionMeasure::Measured { kind, value }) => {
                    if matches!(kind, MeasureKind::Sampled) {
                        any_sampled = true;
                    }
                    if let Some(acc) = sum.as_mut() {
                        *acc += value.volume;
                    }
                }
                _ => sum = None,
            }
        }
        // `+ 0.0`: an empty sum is -0.0.
        (count, sum.map(|v| v + 0.0), any_sampled)
    };
    let ((ca, va, sampled_a), (cb, vb, sampled_b)) = (total(Side::OnlyInA), total(Side::OnlyInB));
    let worst = c.a_to_b.max.max(c.b_to_a.max);
    let identical = is_identical(&c, gaps);
    let mut warnings = warnings([(na.as_str(), gaps[0]), (nb.as_str(), gaps[1])], c.unplaced);
    // Volumes left out on request make nothing less certain: said on the regions alone.
    if measure_regions {
        warnings.extend(exact_notes);
    }
    let format_side_vol = |v: Option<f64>, sampled: bool| match (v, sampled) {
        (Some(v), true) => format!("{v:.3} mm³ (sampled)"),
        (Some(v), false) => format!("{v:.3} mm³"),
        (None, _) => "volume not measured".to_string(),
    };
    let mut verdict = if identical {
        format!("identical within {tolerance} mm (largest deviation {worst:.4} mm)")
    } else if c.regions.is_empty() && c.unplaced == 0 {
        format!("no difference above {tolerance} mm found, but not all of the surfaces could be measured: see the warnings")
    } else if c.regions.is_empty() {
        format!("the surfaces lie up to {worst:.4} mm apart, more than {tolerance} mm, but in no region: see the warnings")
    } else {
        let more = if c.unlisted > 0 { format!(" (and {} more, not measured)", c.unlisted) } else { String::new() };
        format!(
            "{} {} by more than {tolerance} mm: {ca} with material only in `{na}` ({}), {cb} only in `{nb}` ({}){more}",
            c.regions.len(),
            if c.regions.len() == 1 { "region differs" } else { "regions differ" },
            format_side_vol(va, sampled_a),
            format_side_vol(vb, sampled_b),
        )
    };
    if !warnings.is_empty() {
        verdict += &format!(" ({} warning{})", warnings.len(), if warnings.len() == 1 { "" } else { "s" });
    }
    let colored_faces = match colors {
        Some(colors) => Some(color_regions(s, &c, [&na, &nb], colors)?),
        None => None,
    };
    let out = Comparison {
        difference: difference(&measure_a, &measure_b),
        a: measure_a.as_object().cloned().unwrap_or_default(),
        b: measure_b.as_object().cloned().unwrap_or_default(),
        tolerance_mm: tolerance,
        deviation: Deviations { a_to_b: deviation(&c.a_to_b), b_to_a: deviation(&c.b_to_a), max_mm: worst },
        identical,
        verdict,
        regions,
        only_in_a: SideTotal { regions: ca, volume_mm3: va },
        only_in_b: SideTotal { regions: cb, volume_mm3: vb },
        unlisted_regions: c.unlisted,
        warnings,
        sampling: Sampling { spacing_mm: c.spacing, points_a: read[0], points_b: read[1] },
        colored_faces,
        param_warnings: Vec::new(),
    };
    serde_json::to_value(out).map_err(|e| bad(cmd, e.to_string()))
}

/// A face is coloured for a region when at least this share of it deviates there.
const MOSTLY: f64 = 0.5;

/// The faces to colour for a region, as (body: 0 = a, 1 = b; face): those mostly beyond the
/// tolerance (a small difference on a large face would colour all of it), or, when it has none,
/// the one with the largest share.
fn faces_to_color(c: &compare::Comparison, r: &compare::Region) -> Vec<(usize, u32)> {
    let share = |m: usize, &(f, beyond): &(u32, f64)| {
        let all = c.face_area.get(m).and_then(|x| x.get(&f)).copied().unwrap_or(0.0);
        (m, f, if all > 0.0 { beyond / all } else { 0.0 })
    };
    let all: Vec<(usize, u32, f64)> = r.faces_a.iter().map(|x| share(0, x)).chain(r.faces_b.iter().map(|x| share(1, x))).collect();
    let mostly: Vec<(usize, u32)> = all.iter().filter(|x| x.2 >= MOSTLY).map(|x| (x.0, x.1)).collect();
    if !mostly.is_empty() {
        return mostly;
    }
    all.iter().max_by(|x, y| x.2.total_cmp(&y.2)).map(|x| vec![(x.0, x.1)]).unwrap_or_default()
}

/// Give the faces holding each region the colour of its side (a face holding several takes the
/// largest one's); returns how many face appearances were set.
fn color_regions(s: &mut Session, c: &compare::Comparison, names: [&String; 2], colors: [[u8; 3]; 2]) -> Result<usize> {
    use solidcraft_doc::appearance::{FaceLook, Look};
    let st = s.model.state();
    // Where each face of the two bodies is, as the design file names and finds it. A body placed
    // by an occurrence is coloured where it is defined, if at all.
    let found: Vec<_> =
        names.iter().map(|n| st.body(n).map(|b| (solidcraft_doc::naming::face_spots(b), solidcraft_doc::naming::face_names(b)))).collect();
    let mut picks: Vec<(String, Vec3, Option<String>, Look)> = Vec::new();
    // Smallest region first, so the largest one's colour is the one that stays.
    for r in c.regions.iter().rev() {
        let colour = if r.side == Side::OnlyInA { colors[0] } else { colors[1] };
        let mut look = Look::custom(colour, 1.0);
        look.name = if r.side == Side::OnlyInA { "Only in a".into() } else { "Only in b".into() };
        for (m, f) in faces_to_color(c, r) {
            let (Some(Some((spots, face_names))), Some(name)) = (found.get(m), names.get(m)) else { continue };
            let Some(spot) = spots.get(f as usize).copied().flatten() else { continue };
            picks.retain(|(b, pt, _, _)| !(b == *name && pt.dist(spot.point) < 1e-9));
            picks.push(((*name).clone(), spot.point, face_names.get(f as usize).cloned(), look.clone()));
        }
    }
    if picks.is_empty() {
        return Ok(0);
    }
    let a = &mut s.doc_mut().appearances;
    let mut n = 0;
    for (body, point, name, look) in picks {
        a.faces.retain(|f| !(f.body == body && f.point.dist(point) < 1e-9));
        if a.faces.len() >= 100_000 {
            return Err(bad("inspect.compare", "too many face appearances"));
        }
        a.faces.push(FaceLook { body, point, look, name, strict_name: false, certificate: None });
        n += 1;
    }
    Ok(n)
}

#[cfg(test)]
#[path = "compare_tests.rs"]
mod tests;
