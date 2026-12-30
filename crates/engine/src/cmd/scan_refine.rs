//! `scan.align` with `refine` (#14355): a scan that already lies near its place is fitted closer
//! to a mesh body or a point cloud that stays, by iterated closest points
//! ([`cad_geom::rigid_refine`], which holds all the maths).
//!
//! The search takes from a moment to some seconds. A command does it on its own thread; the window
//! starts a [`ScanRefineJob`] beside itself, hands what it found back to the session, and both the
//! preview and OK then find it there ([`Session::keep_scan_refinement`]). It is kept together with
//! everything it was worked out from, down to the points and where they lay: when any of that has
//! changed, it no longer answers and the search is done again.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use cad_geom::affine;
use cad_geom::pair_fit::turn_error;
use cad_geom::rigid::Rigid3;
use cad_geom::rigid_refine::{self, Apart, Reference, RefineOptions, Refined, Region, Stopped};
use cad_geom::values::Aabb3;
use cad_values::Vec3;
use serde_json::Value;
use solidcraft_doc::point_cloud::PointCloud;
use solidcraft_doc::progress::Progress;

use super::scan_align::{check_movable, given_beside, moved_by};
use crate::params::{bad, vec3};
use crate::schema::scan_align::{ScanAlignResult, ScanRefineApart, ScanRefineInfo, ScanRefineStop};
use crate::{EngineError, Result, Session};

const CMD: &str = "scan.align";

/// The default share of the samples' bounding diagonal that a pair may be apart.
const REACH_SHARE: f64 = 0.05;
const LEAVE_OUT: f64 = 0.1;
const SAMPLES: f64 = 5_000.0;
const MAX_STEPS: f64 = 100.0;
/// The most places `near` and `not_near` take each. Someone picks them by hand.
const MAX_PLACES: usize = 1_000;
/// Of a larger cloud as the reference only every n-th point is used, to keep the search tree small.
const MAX_REFERENCE_POINTS: usize = 2_000_000;
/// The most points spread over a mesh to find enough of them in a small region.
const MAX_SPREAD: usize = 2_000_000;

/// A part's points where they lie: a cloud, or the meshes of bodies.
#[derive(Debug)]
enum Shape {
    Cloud(Box<PointCloud>),
    Meshes(Vec<solidcraft_kernel::Body>),
}

impl PartialEq for Shape {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Cloud(a), Self::Cloud(b)) => {
                let same = |a: &Arc<[f32]>, b: &Arc<[f32]>| Arc::ptr_eq(a, b) || a == b;
                (a.id, a.origin, a.transform, a.up) == (b.id, b.origin, b.transform, b.up) && same(a.points.values(), b.points.values())
            }
            (Self::Meshes(a), Self::Meshes(b)) => {
                // The arrays are shared while nothing has touched the body.
                let same =
                    |(p, t): (&[Vec3], &[[u32; 3]]), (q, u): (&[Vec3], &[[u32; 3]])| (std::ptr::eq(p, q) || p == q) && (std::ptr::eq(t, u) || t == u);
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.triangle_mesh().zip(b.triangle_mesh()).is_some_and(|(a, b)| same(a, b)))
            }
            _ => false,
        }
    }
}

/// Everything the search needs, apart from the session.
#[derive(Debug, PartialEq)]
struct Input {
    scan: Shape,
    reference: Shape,
    reference_name: String,
    max_distance: Option<f64>,
    leave_out: f64,
    samples: usize,
    max_steps: usize,
    region: Region,
}

/// What a search found.
#[derive(Clone, Debug)]
struct Found {
    refined: Refined,
    max_distance: f64,
    reference_step: usize,
}

/// What a search found, and what from.
#[derive(Debug)]
pub(crate) struct Kept {
    input: Arc<Input>,
    found: Found,
}

fn number(p: &Value, key: &str, range: std::ops::RangeInclusive<f64>) -> Result<Option<f64>> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(None) };
    let x = v.as_f64().filter(|x| range.contains(x));
    x.map(Some).ok_or_else(|| bad(CMD, format!("`refine.{key}` must be a number from {} to {}", range.start(), range.end())))
}

fn places(p: &Value, key: &str) -> Result<Vec<Vec3>> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(Vec::new()) };
    let list = v.as_array().filter(|a| a.len() <= MAX_PLACES);
    list.and_then(|a| a.iter().map(|q| vec3(q).filter(|q| q.is_finite())).collect::<Option<Vec<_>>>())
        .ok_or_else(|| bad(CMD, format!("`refine.{key}` must be a list of at most {MAX_PLACES} [x, y, z]")))
}

impl Input {
    fn read(s: &Session, p: &Value) -> Result<Input> {
        if let Some(key) = given_beside(p, &["pairs", "tolerance"]) {
            return Err(bad(CMD, format!("give `refine` or `{key}`, not both")));
        }
        let r = p.get("refine").filter(|r| r.is_object()).ok_or_else(|| bad(CMD, "`refine` must be {mesh} or {cloud}, with how to fit"))?;
        let st = s.world_state()?;
        // The placed bodies, and the occurrences each one hangs on.
        let bodies: Vec<(String, Vec<u64>)> =
            s.placed_document().body_frames_with_source(&s.model.state()).into_iter().map(|(name, _, _, path, _)| (name, path)).collect();
        let moving = if p.get("cloud").is_some_and(|v| !v.is_null()) { Vec::new() } else { super::component::align::resolve_paths(s, p, CMD)? };
        let scan = if moving.is_empty() {
            Shape::Cloud(Box::new(cloud(s, p)?))
        } else {
            let meshes: Vec<_> = bodies
                .iter()
                .filter(|(_, path)| moving.iter().any(|m| path.starts_with(m)))
                .filter_map(|(name, _)| st.body(name).filter(|b| b.body.is_mesh()).map(|b| b.body.clone()))
                .collect();
            if meshes.is_empty() {
                return Err(bad(CMD, "`refine` moves a scan: a point cloud, or parts with a mesh body in them"));
            }
            Shape::Meshes(meshes)
        };
        let given = |key: &str| r.get(key).filter(|v| !v.is_null());
        let (reference, reference_name) = match (given("mesh"), given("cloud")) {
            (Some(name), None) => {
                let name = name.as_str().ok_or_else(|| bad(CMD, "`refine.mesh` must be a mesh body name"))?;
                let body = st.body(name).ok_or_else(|| bad(CMD, format!("no body `{name}`")))?;
                if !body.body.is_mesh() {
                    return Err(bad(
                        CMD,
                        format!("`{name}` is a solid: `refine` fits to a mesh body or a point cloud. Align to a solid with `pairs` or a plane."),
                    ));
                }
                // Moving one occurrence moves it wherever its parent stands.
                let moves = |path: &Vec<u64>| moving.iter().filter_map(|m| m.last()).any(|id| path.contains(id));
                if bodies.iter().any(|(b, path)| b == name && moves(path)) {
                    return Err(bad(CMD, format!("`{name}` is part of what moves: fit to something that stays")));
                }
                (Shape::Meshes(vec![body.body.clone()]), name.to_owned())
            }
            (None, Some(_)) => {
                let to = cloud(s, r)?;
                if matches!(&scan, Shape::Cloud(c) if c.id == to.id) {
                    return Err(bad(CMD, format!("`{}` is the scan that moves: fit to something that stays", to.name)));
                }
                let name = to.name.clone();
                (Shape::Cloud(Box::new(to)), name)
            }
            _ => return Err(bad(CMD, "`refine` needs `mesh` or `cloud`: what to fit to")),
        };
        let region = Region { near: places(r, "near")?, not_near: places(r, "not_near")?, radius: number(r, "radius", 1e-6..=1e9)?.unwrap_or(0.0) };
        if !region.is_everything() && region.radius <= 0.0 {
            return Err(bad(CMD, "`refine.radius` is needed: how far `near` and `not_near` reach, in mm"));
        }
        Ok(Input {
            scan,
            reference,
            reference_name,
            max_distance: number(r, "max_distance", 1e-6..=1e9)?,
            leave_out: number(r, "leave_out", 0.0..=0.9)?.unwrap_or(LEAVE_OUT),
            samples: number(r, "samples", 100.0..=200_000.0)?.unwrap_or(SAMPLES) as usize,
            max_steps: number(r, "max_steps", 1.0..=1_000.0)?.unwrap_or(MAX_STEPS) as usize,
            region,
        })
    }

    /// The search. `Err` says why there was nothing to search with; `cancelled` is asked often.
    fn search(&self, cancelled: &dyn Fn() -> bool) -> std::result::Result<Found, &'static str> {
        let samples = self.scan.samples(self.samples, &self.region);
        if samples.len() < 3 {
            return Err(if self.region.is_everything() {
                "the scan has no surface or points to fit"
            } else {
                "the scan has no points in the chosen places: pick other ones or a larger radius"
            });
        }
        let (reference, reference_step) = self.reference.as_reference();
        let max_distance = self.max_distance.unwrap_or_else(|| {
            let mut bounds = Aabb3::EMPTY;
            for p in &samples {
                bounds.add(*p);
            }
            REACH_SHARE * bounds.diagonal()
        });
        let options = RefineOptions { max_distance, leave_out: self.leave_out, max_steps: self.max_steps };
        let samples: Vec<[f64; 3]> = samples.into_iter().map(Into::into).collect();
        Ok(Found { refined: rigid_refine::refine(&samples, &reference, options, cancelled), max_distance, reference_step })
    }
}

fn cloud(s: &Session, p: &Value) -> Result<PointCloud> {
    s.doc.point_clouds.get(super::point_cloud::find(s, p, CMD)?).cloned().ok_or_else(|| bad(CMD, "no point cloud"))
}

impl Shape {
    /// About `most` points of it within `region`, spread over all of it.
    fn samples(&self, most: usize, region: &Region) -> Vec<Vec3> {
        match self {
            Self::Cloud(cloud) => {
                let points = || (0..cloud.len()).filter_map(|i| cloud.world_point(i)).filter(|p| p.is_finite() && region.holds(*p));
                let count = if region.is_everything() { cloud.len() } else { points().count() };
                points().step_by(count.div_ceil(most).max(1)).collect()
            }
            Self::Meshes(_) => {
                let (points, triangles) = self.triangles();
                let spread = |count: usize| -> Vec<Vec3> {
                    rigid_refine::spread_over(&points, &triangles, count).into_iter().filter(|p| region.holds(*p)).collect()
                };
                let first = spread(most);
                if region.is_everything() || first.len() == most {
                    return first;
                }
                // Denser, so that a small region gets as many.
                let found = spread(most.saturating_mul(most / first.len().max(1)).min(MAX_SPREAD));
                let step = found.len().div_ceil(most).max(1);
                found.into_iter().step_by(step).collect()
            }
        }
    }

    /// All the meshes as one.
    fn triangles(&self) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let (mut points, mut triangles) = (Vec::new(), Vec::new());
        if let Self::Meshes(bodies) = self {
            for (p, t) in bodies.iter().filter_map(|b| b.triangle_mesh()) {
                let first = u32::try_from(points.len()).unwrap_or(u32::MAX);
                points.extend_from_slice(p);
                triangles.extend(t.iter().map(|t| t.map(|i| i.saturating_add(first))));
            }
        }
        (points, triangles)
    }

    /// To fit to, and every how many-th point of it that is.
    fn as_reference(&self) -> (Reference, usize) {
        match self {
            Self::Cloud(cloud) => {
                let step = cloud.len().div_ceil(MAX_REFERENCE_POINTS).max(1);
                (Reference::cloud((0..cloud.len()).step_by(step).filter_map(|i| cloud.world_point(i)).collect()), step)
            }
            Self::Meshes(_) => {
                let (points, triangles) = self.triangles();
                (Reference::mesh(points, triangles), 1)
            }
        }
    }
}

/// The move `p` asks for: as found beside the window, or searched for now. What fixes no place
/// is an answer to a preview and refuses everything else.
pub(super) fn solve(s: &Session, p: &Value, preview: bool) -> Result<ScanAlignResult> {
    let input = Input::read(s, p)?;
    let found = match s.scan_refined.as_ref().filter(|k| *k.input == input) {
        Some(kept) => kept.found.clone(),
        None => {
            let watch = solidcraft_kernel::watch::current();
            input.search(&|| watch.as_ref().is_some_and(|w| w.cancelled())).map_err(|why| bad(CMD, why))?
        }
    };
    let refined = &found.refined;
    let stopped = match refined.stopped {
        Stopped::Settled => ScanRefineStop::Settled,
        Stopped::StepLimit => ScanRefineStop::StepLimit,
        Stopped::LittleOverlap => ScanRefineStop::LittleOverlap,
        Stopped::Undetermined => ScanRefineStop::Undetermined,
        Stopped::Cancelled => return Err(EngineError::Cancelled(CMD.into())),
    };
    let note = words(stopped, refined, &input.reference_name);
    let moves = refined.stopped.has_place();
    if !moves && !preview {
        return Err(bad(CMD, note));
    }
    let matrix = if moves { refined.matrix } else { affine::IDENTITY };
    let [x, y, _, _] = matrix.map(|[x, y, z, _]| Vec3::new(x, y, z));
    let turn = Rigid3::frame(Vec3::ZERO, x, y).map_or(0.0, |r| r.angle_to(&Rigid3::IDENTITY));
    let apart = |a: Apart| ScanRefineApart { matched: a.matched, rms_mm: a.rms, median_mm: a.median };
    Ok(ScanAlignResult {
        turn_deg: Some(turn.to_degrees()),
        refine: Some(ScanRefineInfo {
            reference: input.reference_name,
            stopped,
            steps: refined.steps,
            samples: refined.samples,
            used: refined.used,
            before: apart(refined.before),
            after: apart(refined.after),
            max_distance_mm: found.max_distance,
            leave_out: input.leave_out,
            max_steps: input.max_steps,
            reference_step: (found.reference_step > 1).then_some(found.reference_step),
        }),
        note: Some(note),
        ..moved_by(matrix, affine::linear_determinant(&matrix), turn_error(&matrix))
    })
}

fn words(stopped: ScanRefineStop, refined: &Refined, reference: &str) -> String {
    match stopped {
        ScanRefineStop::Settled => {
            "This is the best fit near where the scan was, not proof that it is the right place. It can move datums or points \
             that were aligned before."
                .into()
        }
        ScanRefineStop::StepLimit => {
            format!("The scan was still moving after {} steps, so a better fit is near. Fit again from there, or allow more steps.", refined.steps)
        }
        ScanRefineStop::LittleOverlap => format!(
            "Only {} of {} samples of the scan have `{reference}` near enough, too few to go by. Bring the scan closer first, or allow a larger distance.",
            refined.after.matched, refined.samples
        ),
        ScanRefineStop::Undetermined => format!(
            "The scan can slide or turn along `{reference}` and fit as well, so no single place is best. Take in parts of the scan that face other ways, or align it by pairs of points."
        ),
    }
}

/// A search running beside the window ([`Session::start_scan_refinement`]).
#[derive(Debug)]
pub struct ScanRefineJob {
    /// Watches the work: its cancel stops the search within a moment.
    pub progress: Arc<Progress>,
    input: Arc<Input>,
    done: Arc<AtomicBool>,
    found: Arc<Mutex<Option<std::result::Result<Found, &'static str>>>>,
}

impl ScanRefineJob {
    /// Whether the search has ended, one way or another.
    #[must_use]
    pub fn finished(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }

    /// Call the search off.
    pub fn cancel(&self) {
        self.progress.cancel();
    }

    /// Whether what it finds still answers `p` in the design as it is now.
    #[must_use]
    pub fn answers(&self, s: &Session, p: &Value) -> bool {
        Input::read(s, p).is_ok_and(|now| now == *self.input)
    }
}

impl Session {
    /// Start working out the `refine` of a `scan.align` call on a thread of its own. In a browser,
    /// which has none to give, it is done before this returns.
    ///
    /// # Errors
    /// What the command itself refuses about the parameters.
    pub fn start_scan_refinement(&self, p: &Value) -> Result<ScanRefineJob> {
        check_movable(self, p)?;
        let input = Arc::new(Input::read(self, p)?);
        let job = ScanRefineJob {
            progress: Arc::new(Progress::default()),
            input: input.clone(),
            done: Arc::new(AtomicBool::new(false)),
            found: Arc::new(Mutex::new(None)),
        };
        let (progress, done, slot) = (job.progress.clone(), job.done.clone(), job.found.clone());
        let work = move || {
            let search = || input.search(&|| progress.is_cancelled());
            let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(search)).unwrap_or(Err("the search failed"));
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(found);
            done.store(true, Ordering::Release);
        };
        #[cfg(target_arch = "wasm32")]
        work();
        #[cfg(not(target_arch = "wasm32"))]
        std::thread::Builder::new().name("scan-refine".into()).spawn(work).map_err(|e| EngineError::Other(e.to_string()))?;
        Ok(job)
    }

    /// Keep what `job` found for the next preview and call that ask for the same. `false` when it
    /// was called off or never ended.
    ///
    /// # Errors
    /// Why there was nothing to search with.
    pub fn keep_scan_refinement(&mut self, job: &ScanRefineJob) -> Result<bool> {
        let found = job.found.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(found) = found else { return Ok(false) };
        let found = found.map_err(|why| bad(CMD, why))?;
        if found.refined.stopped == Stopped::Cancelled {
            return Ok(false);
        }
        self.scan_refined = Some(Arc::new(Kept { input: job.input.clone(), found }));
        Ok(true)
    }

    /// Whether a search for `p` in the design as it is now has been kept.
    #[must_use]
    pub fn has_scan_refinement(&self, p: &Value) -> bool {
        self.scan_refined.as_ref().is_some_and(|k| Input::read(self, p).is_ok_and(|now| now == *k.input))
    }
}

#[cfg(test)]
mod tests {
    use cad_geom::affine;
    use cad_values::Vec3;
    use serde_json::{Value, json};
    use solidcraft_doc::point_cloud::{ColorBy, Colors, Complex, PointCloud, Points};
    use solidcraft_geom::prelude::*;

    use crate::Session;

    fn run(s: &mut Session, cmd: &str, p: Value) -> Value {
        s.execute(cmd, &p).unwrap_or_else(|e| panic!("{cmd} {p}: {e}"))
    }

    fn refusal(s: &mut Session, p: Value) -> String {
        let before = s.doc.clone();
        let why = s.execute("scan.align", &p).map(|r| panic!("{p}: {r}")).unwrap_or_else(|e| e.to_string());
        assert_eq!(s.doc, before, "a refusal changes nothing");
        why
    }

    /// Two boxes on each other, without a symmetry: 60 × 40 × 12 with 20 × 30 × 8 on one corner.
    const BOXES: [[[f64; 3]; 2]; 2] = [[[0.0, 0.0, 0.0], [60.0, 40.0, 12.0]], [[0.0, 0.0, 12.0], [20.0, 30.0, 20.0]]];

    /// The six sides of a box: a corner and the two edges from it.
    fn sides([lo, hi]: [[f64; 3]; 2]) -> Vec<[Vec3; 3]> {
        let (a, b) = (Vec3::from(lo), Vec3::from(hi));
        let [x, y, z] = [Vec3::new(b.x - a.x, 0.0, 0.0), Vec3::new(0.0, b.y - a.y, 0.0), Vec3::new(0.0, 0.0, b.z - a.z)];
        vec![[a, x, y], [a, y, z], [a, z, x], [b, -x, -y], [b, -y, -z], [b, -z, -x]]
    }

    /// Insert the boxes as one mesh body; its name and occurrence.
    fn insert_mesh(s: &mut Session, boxes: &[[[f64; 3]; 2]], name: &str) -> (String, u64) {
        let mut stl = String::from("solid p\n");
        for [at, u, v] in boxes.iter().flat_map(|b| sides(*b)) {
            for t in [[at, at + u, at + u + v], [at, at + u + v, at + v]] {
                stl += "facet normal 0 0 0\nouter loop\n";
                for p in t {
                    stl += &format!("vertex {} {} {}\n", p.x, p.y, p.z);
                }
                stl += "endloop\nendfacet\n";
            }
        }
        stl += "endsolid p\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(format!("{name}.stl"));
        std::fs::write(&path, stl).unwrap();
        let made = run(s, "file.insert_mesh", json!({"path": path.to_string_lossy(), "units": "mm"}));
        let occurrence = made["occurrence"].as_u64().unwrap();
        (s.occurrence_bodies(&[occurrence], true).unwrap()[0].clone(), occurrence)
    }

    /// Points every 2 mm over the boxes, off the edges and off a mesh's corners.
    fn grid(boxes: &[[[f64; 3]; 2]]) -> Vec<Vec3> {
        let mut out = Vec::new();
        for [at, u, v] in boxes.iter().flat_map(|b| sides(*b)) {
            let (n, m) = ((u.len() / 2.0) as usize, (v.len() / 2.0) as usize);
            for i in 0..n {
                for j in 0..m {
                    out.push(at + u * ((i as f64 + 0.45) / n as f64) + v * ((j as f64 + 0.55) / m as f64));
                }
            }
        }
        out
    }

    fn add_cloud(s: &mut Session, name: &str, points: &[Vec3], transform: solidcraft_doc::Mat) -> solidcraft_doc::ids::ObjectId {
        let flat: Vec<f32> = points.iter().flat_map(|p| [p.x as f32, p.y as f32, p.z as f32]).collect();
        let id = s.doc_mut().new_object_id().unwrap();
        s.doc_mut().point_clouds.push(PointCloud {
            id,
            name: name.into(),
            file: "scan.ply".into(),
            origin: Vec3::ZERO,
            points: Points::new(flat.into()),
            colors: Colors::default(),
            source_points: points.len() as u64,
            units: "mm".into(),
            up: Default::default(),
            transform,
            point_size: 2.0,
            color_by: ColorBy::File,
            color: None,
            height_range: None,
            visible: true,
            complex: Complex::default(),
            color_property: None,
            filters: Vec::new(),
            source: String::new(),
            max_points: None,
        });
        id
    }

    /// About where the scan belongs: 1.5 degrees and about 1.5 mm off.
    fn off() -> solidcraft_doc::Mat {
        let mut m = affine::rotation([30.0, 20.0, 8.0], [1.0, -2.0, 3.0], 1.5_f64.to_radians()).unwrap();
        for (x, by) in m[3].iter_mut().zip([0.9, -0.8, 0.7]) {
            *x += by;
        }
        m
    }

    /// The farthest a point of cloud `k` is from where it was put before it was moved off.
    fn miss(s: &Session, k: usize, home: &[Vec3]) -> f64 {
        home.iter().enumerate().map(|(i, p)| s.doc.point_clouds[k].world_point(i).unwrap().dist(*p)).fold(0.0, f64::max)
    }

    #[test]
    fn a_scan_near_its_place_is_fitted_to_a_mesh_in_one_step_that_undoes() {
        let mut s = Session::default();
        let (part, _) = insert_mesh(&mut s, &BOXES, "part");
        let home = grid(&BOXES);
        let scan = add_cloud(&mut s, "Scan", &home, off());
        let ask = |preview: bool| json!({"cloud": scan, "refine": {"mesh": part}, "preview": preview});

        let before = s.doc.clone();
        let shown = run(&mut s, "scan.align", ask(true));
        assert_eq!(s.doc, before, "a preview changes nothing");
        let info = &shown["refine"];
        assert_eq!((&info["stopped"], &info["reference"]), (&json!("settled"), &json!(part)), "{shown}");
        assert_eq!(info["samples"], home.len(), "all of a small cloud");
        assert!(info["before"]["rms_mm"].as_f64().unwrap() > 0.5 && info["after"]["rms_mm"].as_f64().unwrap() < 1e-3, "{shown}");
        assert!(shown["note"].as_str().unwrap().contains("not proof"), "{shown}");

        let points = s.doc.point_clouds[0].points.clone();
        let done = run(&mut s, "scan.align", ask(false));
        assert_eq!((&done["refine"], &done["world_matrix"]), (info, &shown["world_matrix"]), "the same answer each time");
        assert!((done["determinant"].as_f64().unwrap() - 1.0).abs() < 1e-12 && done["orthogonality_error"].as_f64().unwrap() < 1e-12);
        assert!(miss(&s, 0, &home) < 2e-3, "{} mm off", miss(&s, 0, &home));
        assert_eq!(s.doc.point_clouds[0].points, points, "the scan's own points stay as they were read");
        let applied = s.doc.point_clouds[0].transform;

        run(&mut s, "edit.undo", json!({}));
        assert_eq!(s.doc.point_clouds[0].transform, off());
        run(&mut s, "edit.redo", json!({}));
        assert_eq!(s.doc.point_clouds[0].transform, applied);
        let again = solidcraft_io::read_design(&solidcraft_io::write_design_container(&s.doc).unwrap()).unwrap();
        assert_eq!(again.point_clouds[0].transform, applied);
    }

    #[test]
    fn a_mesh_part_is_fitted_to_a_cloud_and_only_the_part_moves() {
        let mut s = Session::default();
        // The reference is scanned finer than the part's samples lie apart.
        let to = add_cloud(&mut s, "Fine", &grid(&BOXES), solidcraft_doc::IDENTITY);
        let (part, occurrence) = insert_mesh(&mut s, &BOXES, "part");
        s.doc_mut().occurrences.iter_mut().find(|o| o.id == occurrence).unwrap().transform = off();
        run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": false}));
        let corner = |s: &Session| s.world_state().unwrap().body(&part).unwrap().body.triangle_mesh().unwrap().0[0];
        assert!(corner(&s).dist(Vec3::ZERO) > 1.0);
        let done = run(&mut s, "scan.align", json!({"occurrence": occurrence, "refine": {"cloud": to}}));
        assert_eq!(done["refine"]["stopped"], "settled", "{done}");
        // Between points 2 mm apart the place is known to a part of that.
        assert!(corner(&s).dist(Vec3::ZERO) < 0.5, "{:?}", corner(&s));
        assert_eq!(s.doc.point_clouds[0].transform, solidcraft_doc::IDENTITY);
        run(&mut s, "edit.undo", json!({}));
        assert!(corner(&s).dist(Vec3::ZERO) > 1.0);
    }

    #[test]
    fn a_fixture_left_out_does_not_pull() {
        let mut s = Session::default();
        let (part, _) = insert_mesh(&mut s, &BOXES, "part");
        // A clamp stands 2 mm off one end.
        let mut home = grid(&BOXES);
        let clamp = [[62.0, 5.0, 0.0], [70.0, 35.0, 14.0]];
        home.extend(grid(&[clamp]));
        let scan = add_cloud(&mut s, "Scan", &home, off());
        let at = solidcraft_doc::apply_point(&off(), Vec3::new(66.0, 20.0, 7.0));
        let ask = |more: Value| {
            let mut refine = json!({"mesh": part, "leave_out": 0.0});
            for (k, v) in more.as_object().unwrap() {
                refine[k] = v.clone();
            }
            json!({"cloud": scan, "refine": refine})
        };
        run(&mut s, "scan.align", ask(json!({})));
        let pulled = miss(&s, 0, &home);
        assert!(pulled > 0.05, "{pulled}");
        run(&mut s, "edit.undo", json!({}));
        // Within 19 mm of its middle: the clamp and some of the part's end.
        let left_out = json!({"not_near": [[at.x, at.y, at.z]], "radius": 19.0});
        let done = run(&mut s, "scan.align", ask(left_out));
        assert!(done["refine"]["samples"].as_u64().unwrap() < home.len() as u64, "{done}");
        assert!(miss(&s, 0, &home) < 2e-3, "{} mm off", miss(&s, 0, &home));
        run(&mut s, "edit.undo", json!({}));
        // Only the other end.
        let kept = solidcraft_doc::apply_point(&off(), Vec3::new(10.0, 15.0, 10.0));
        run(&mut s, "scan.align", ask(json!({"near": [[kept.x, kept.y, kept.z]], "radius": 40.0})));
        assert!(miss(&s, 0, &home) < 5e-3, "{} mm off", miss(&s, 0, &home));
    }

    #[test]
    fn what_can_not_be_fitted_says_why_and_moves_nothing() {
        let mut s = Session::default();
        let (part, occurrence) = insert_mesh(&mut s, &BOXES, "part");
        let far = affine::translation([400.0, 0.0, 0.0]).unwrap();
        let scan = add_cloud(&mut s, "Scan", &grid(&BOXES), far);
        let ask = |refine: Value| json!({"cloud": scan, "refine": refine});
        // Too far away: a preview tells how it went, and does not move the scan either.
        let shown = run(&mut s, "scan.align", json!({"cloud": scan, "refine": {"mesh": part}, "preview": true}));
        assert_eq!((&shown["refine"]["stopped"], &shown["refine"]["after"]["matched"]), (&json!("little_overlap"), &json!(0)), "{shown}");
        assert_eq!(shown["world_transform"], json!(solidcraft_doc::IDENTITY));
        assert!(refusal(&mut s, ask(json!({"mesh": part}))).contains("too few to go by"));
        // A flat side alone slides along the flat side it lies on.
        s.doc_mut().point_clouds[0].transform = solidcraft_doc::IDENTITY;
        let top: Vec<Vec3> = grid(&BOXES).into_iter().filter(|p| p.z == 12.0 && p.x > 24.0 && p.x < 56.0).collect();
        let flat = add_cloud(&mut s, "Flat", &top, affine::translation([0.0, 0.0, 0.3]).unwrap());
        assert!(refusal(&mut s, json!({"cloud": flat, "refine": {"mesh": part}})).contains("slide or turn"));

        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
        for (refine, says) in [
            (json!({"mesh": "Block"}), "is a solid"),
            (json!({"mesh": "Nothing"}), "no body `Nothing`"),
            (json!({"cloud": scan}), "is the scan that moves"),
            (json!({}), "needs `mesh` or `cloud`"),
            (json!({"mesh": part, "near": [[0, 0, 0]]}), "`refine.radius` is needed"),
            (json!({"mesh": part, "near": [[900, 0, 0]], "radius": 1}), "no points in the chosen places"),
            (json!({"mesh": part, "leave_out": 0.95}), "leave_out"),
            (json!({"mesh": part, "max_steps": 0}), "max_steps"),
        ] {
            let why = refusal(&mut s, ask(refine.clone()));
            assert!(why.contains(says), "{refine}: {why}");
        }
        let why = refusal(&mut s, json!({"occurrence": occurrence, "move_grounded": true, "refine": {"mesh": part}}));
        assert!(why.contains("part of what moves"), "{why}");
        let why = refusal(&mut s, json!({"cloud": scan, "refine": {"mesh": part}, "pairs": []}));
        assert!(why.contains("not both"), "{why}");
    }

    #[test]
    fn a_search_cut_short_is_applied_but_not_called_settled() {
        let mut s = Session::default();
        let (part, _) = insert_mesh(&mut s, &BOXES, "part");
        let home = grid(&BOXES);
        let scan = add_cloud(&mut s, "Scan", &home, off());
        let before = miss(&s, 0, &home);
        let done = run(&mut s, "scan.align", json!({"cloud": scan, "refine": {"mesh": part, "max_steps": 1}}));
        assert_eq!((&done["refine"]["stopped"], &done["refine"]["steps"]), (&json!("step_limit"), &json!(1)), "{done}");
        assert!(done["note"].as_str().unwrap().contains("still moving"), "{done}");
        assert!(miss(&s, 0, &home) < before && miss(&s, 0, &home) > 0.01);
    }

    #[test]
    fn a_search_beside_the_window_answers_only_what_it_was_asked() {
        let mut s = Session::default();
        let (part, occurrence) = insert_mesh(&mut s, &BOXES, "part");
        let home = grid(&BOXES);
        let scan = add_cloud(&mut s, "Scan", &home, off());
        let ask = json!({"cloud": scan, "refine": {"mesh": part}});
        let ended = |job: &super::ScanRefineJob| {
            while !job.finished() {
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        let job = s.start_scan_refinement(&ask).unwrap();
        assert!(job.answers(&s, &ask) && !s.has_scan_refinement(&ask));
        ended(&job);
        assert!(s.keep_scan_refinement(&job).unwrap() && s.has_scan_refinement(&ask));
        assert!(!s.keep_scan_refinement(&job).unwrap(), "taken once");
        // Other parameters, another place of either part, or another scan: not what was asked.
        assert!(!s.has_scan_refinement(&json!({"cloud": scan, "refine": {"mesh": part, "leave_out": 0.2}})));
        // An edit elsewhere doesn't matter.
        run(&mut s, "solid.box", json!({"length": 10, "width": 10, "height": 10, "body_name": "Block"}));
        assert!(s.has_scan_refinement(&ask));
        run(&mut s, "scan.align", ask.clone());
        assert!(miss(&s, 0, &home) < 2e-3);
        assert!(!s.has_scan_refinement(&ask), "the scan has moved since");
        run(&mut s, "edit.undo", json!({}));
        assert!(s.has_scan_refinement(&ask));
        s.doc_mut().occurrences.iter_mut().find(|o| o.id == occurrence).unwrap().transform = off();
        run(&mut s, "occurrence.ground", json!({"occurrence": occurrence, "grounded": true}));
        assert!(!s.has_scan_refinement(&ask), "the reference has moved since");

        // Called off: nothing is kept.
        let job = s.start_scan_refinement(&json!({"cloud": scan, "refine": {"mesh": part, "samples": 200_000}})).unwrap();
        job.cancel();
        ended(&job);
        let kept = s.keep_scan_refinement(&job).unwrap();
        assert!(!kept || job.progress.is_cancelled());
        // What the command refuses never starts.
        assert!(s.start_scan_refinement(&json!({"cloud": scan, "refine": {}})).is_err());
    }
}
