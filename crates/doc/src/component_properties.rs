//! The physical properties of bodies together: their volume, area, mass, centres and moments of
//! inertia, each body once at each placement measured. This is the one calculation of them: the
//! engine's `component.properties` answers with it, and a design that keeps a mass, a centre or an
//! inertia (#44982, [`crate::measured_mass`]) measures it with this wherever it is worked out.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use cad_geom::mass;
use cad_values::Vec3;
use solidcraft_geom::inertia::{self, Tensor3};
use solidcraft_geom::prelude::*;
use solidcraft_geom::{Aabb3, MassProperties};
use solidcraft_kernel::Body;

use crate::{BomType, DocError, Document, IDENTITY, Mat, ModelBody, ModelState, apply_point, mat_mul};

/// Principal moments this close (a share of the largest) count as equal: a round mesh body's
/// triangles tell its two equal moments apart by about 1e-4, which turns their axes at random.
const EQUAL_MOMENTS: f64 = 1e-3;

/// The 3 × 3 linear part of a placement, row by row: its turn, and any scale or mirror.
fn linear(m: &Mat) -> Tensor3 {
    [0, 1, 2].map(|i| [0, 1, 2].map(|j| m[j][i]))
}

/// The linear part of `m` is a rotation (no scale, shear or mirror), to rounding.
fn proper_rotation(m: &Mat) -> bool {
    let column = |i: usize| m.get(i).map_or(Vec3::ZERO, |c| Vec3::new(c[0], c[1], c[2]));
    let (x, y, z) = (column(0), column(1), column(2));
    m.iter().flatten().all(|v| v.is_finite())
        && [x, y, z].iter().all(|a| (a.dot(*a) - 1.0).abs() < 1e-9)
        && x.dot(y).abs() < 1e-9
        && x.dot(z).abs() < 1e-9
        && y.dot(z).abs() < 1e-9
        && x.cross(y).dot(z) > 0.0
}

/// Every axis of `m` goes to an axis (a quarter turn, or none): a box turned so stays a box.
fn square_to_axes(m: &Mat) -> bool {
    m.iter().take(3).all(|c| c.iter().take(3).filter(|v| v.abs() > 1e-12).count() == 1)
}

/// The box around the corners of `b` placed by `m`.
pub fn placed_box(m: &Mat, b: &Aabb3) -> Aabb3 {
    let mut out = Aabb3::EMPTY;
    if b.is_empty() {
        return out;
    }
    for i in 0..8 {
        let pick = |bit: usize, lo: f64, hi: f64| if i & bit == 0 { lo } else { hi };
        out.add(apply_point(m, Vec3::new(pick(1, b.min.x, b.max.x), pick(2, b.min.y, b.max.y), pick(4, b.min.z, b.max.z))));
    }
    out
}

/// A body's measurements where a placement puts it.
pub struct Placed {
    pub volume: f64,
    pub area: f64,
    pub centroid: Vec3,
    pub bbox: Aabb3,
    pub closed: bool,
    pub faces: usize,
    pub edges: usize,
    pub vertices: usize,
}

/// `body` measured where `transform` places it. A rigid placement moves nothing but the centre
/// and the box: the body's own measurement (worked out once and shared by every placement of it,
/// [`ModelBody::measure`]) is reused, where measuring each placed copy again took
/// three fine tessellations per copy and made Properties of a large assembly take minutes
/// (#8706). A placement that turns the body off the axes takes its box from the body's exact
/// bounds placed there. Any other placement (scaled or mirrored) is measured as placed, as before.
pub fn measure_placed(body: &ModelBody, transform: Mat) -> solidcraft_kernel::Result<Placed> {
    if !proper_rotation(&transform) {
        #[cfg(any(test, feature = "test-support"))]
        work::count(|w| w.placed_measures += 1);
    }
    measure_placed_body(body, transform)
}

fn measure_placed_body(body: &ModelBody, transform: Mat) -> solidcraft_kernel::Result<Placed> {
    if proper_rotation(&transform) {
        let m = body.measure()?;
        let bbox = if square_to_axes(&transform) {
            placed_box(&transform, &m.bbox)
        } else if let Ok(placed) = solidcraft_kernel::transform_matrix(&body.body, transform)
            && let Ok(b) = placed.exact_bounds()
        {
            b
        } else {
            placed_box(&transform, &m.bbox)
        };
        return Ok(Placed {
            volume: m.volume,
            area: m.area,
            centroid: apply_point(&transform, m.centroid),
            bbox,
            closed: body.is_closed(),
            faces: m.merged.faces,
            edges: m.merged.edges,
            vertices: m.merged.vertices,
        });
    }
    let placed = solidcraft_kernel::transform_matrix(&body.body, transform)?;
    let m = solidcraft_kernel::measure(&placed)?;
    Ok(Placed {
        volume: m.volume,
        area: m.area,
        centroid: m.centroid,
        bbox: m.bbox,
        closed: encloses_volume(&placed) && !body.is_closed_sheet(),
        faces: m.merged.faces,
        edges: m.merged.edges,
        vertices: m.merged.vertices,
    })
}

/// One placed body's base measurement. `pre` is the measurement already made on a worker thread,
/// if any. An error is the body's own (it could not be measured); the caller leaves the body out.
/// (A perforation refusal is not measured here: it still fails the command.)
fn measure_base(body: &ModelBody, transform: Mat, pre: Option<solidcraft_kernel::Result<Placed>>) -> solidcraft_kernel::Result<Placed> {
    match pre {
        Some(res) => {
            if !proper_rotation(&transform) {
                #[cfg(any(test, feature = "test-support"))]
                work::count(|w| w.placed_measures += 1);
            }
            res
        }
        None => measure_placed(body, transform),
    }
}

/// A placement whose own bodies are measured.
pub struct Placement {
    pub component: u64,
    pub path: Vec<u64>,
    /// The component's own coordinates to the ones measured in.
    pub world: Mat,
    /// How long the path of the placement it was asked under is.
    pub asked: usize,
    /// Only these of its bodies, by their own names.
    pub only: Option<Vec<String>>,
}

/// `root` (a component, its placement and the coordinates that gives it) and, with `descendants`,
/// every placement under it.
pub fn under(doc: &Document, root: (u64, Vec<u64>, Mat), descendants: bool) -> crate::Result<Vec<Placement>> {
    let asked = root.1.len();
    let all = if descendants { doc.placements_below(root.0, &root.1, root.2)? } else { vec![root] };
    Ok(all.into_iter().map(|(component, path, world)| Placement { component, path, world, asked, only: None }).collect())
}

/// What [`measure_bodies`] measured, in the coordinates the placements give.
#[derive(Debug)]
pub struct Measured {
    pub placement_count: usize,
    pub bodies: Vec<BodyFigures>,
    pub warnings: Vec<String>,
    /// The bodies the kernel could not measure, which are in none of the figures.
    pub unmeasured: Vec<String>,
    pub total: TotalFigures,
}

/// One body at one placement. What it has only as a closed body is `None` for an open one.
#[derive(Debug)]
pub struct BodyFigures {
    pub name: String,
    pub component: u64,
    pub path: Vec<u64>,
    pub material: String,
    pub closed: bool,
    pub density_g_cm3: Option<f64>,
    pub mass_g: Option<f64>,
    pub volume_mm3: Option<f64>,
    pub area_mm2: f64,
    pub center_of_mass: Option<Vec3>,
    /// About its centre of mass.
    pub inertia_g_mm2: Option<Tensor3>,
    pub bbox: Aabb3,
}

/// The bodies together: over the closed ones, but for the area, the box and the counts.
#[derive(Debug)]
pub struct TotalFigures {
    pub open_bodies_skipped: usize,
    pub volume_mm3: f64,
    pub area_mm2: f64,
    pub mass_g: f64,
    /// `None` without a mass.
    pub center_of_mass: Option<Vec3>,
    /// Where the centre of mass would be with one density for all. `None` without a volume.
    pub center_of_volume: Option<Vec3>,
    /// Mass times centre of mass.
    pub first_moment_g_mm: Vec3,
    /// About the centre of mass; `None` when the inertia of a closed body is not known.
    pub inertia_g_mm2: Option<Tensor3>,
    /// Then that of the others, about the same point.
    pub partial_inertia_g_mm2: Option<Tensor3>,
    /// The closed bodies whose inertia is not known.
    pub inertia_omitted_bodies: Vec<String>,
    /// Smallest first, with their axes (right-handed unit vectors) and the radius of gyration about
    /// each.
    pub principal_moments_g_mm2: Option<[f64; 3]>,
    pub principal_axes: Option<[Vec3; 3]>,
    pub radii_of_gyration_mm: Option<[f64; 3]>,
    pub bbox: Option<Aabb3>,
    pub faces: usize,
    pub edges: usize,
    pub vertices: usize,
}

/// A point, or the line through `origin` along the unit vector `direction`, that an inertia is
/// about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum About {
    Point(Vec3),
    Axis { origin: Vec3, direction: Vec3 },
}

/// The inertia about an [`About`]: the tensor about a point, or the moment about a line and the
/// radius of gyration (`None`: not known).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AboutFigures {
    Point { point: Vec3, inertia_g_mm2: Option<Tensor3> },
    Axis { origin: Vec3, direction: Vec3, moment_g_mm2: Option<f64>, radius_of_gyration_mm: Option<f64> },
}

impl TotalFigures {
    /// The inertia about `about`, which is not known where the one about the centre of mass is not.
    pub fn about(&self, about: About) -> AboutFigures {
        let own = self.center_of_mass.zip(self.inertia_g_mm2);
        match about {
            About::Point(point) => {
                let there = own.map(|(centre, own)| inertia::shifted(&own, self.mass_g, point - centre));
                AboutFigures::Point { point, inertia_g_mm2: there.filter(|i| i.iter().flatten().all(|x| x.is_finite())) }
            }
            About::Axis { origin, direction } => {
                let moment = own.and_then(|(centre, own)| mass::moment_about_line(&own, self.mass_g, centre, origin, direction));
                let radius = moment.and_then(|moment| mass::radius_of_gyration(moment, self.mass_g));
                AboutFigures::Axis { origin, direction, moment_g_mm2: moment, radius_of_gyration_mm: radius }
            }
        }
    }
}

/// Why the bodies could not be measured together.
#[derive(Debug)]
pub enum NotMeasured {
    Cancelled,
    /// A figure out of range.
    OutOfRange(&'static str),
    /// What the holes of a perforated sheet take off it can't be worked out.
    Holes(DocError),
}

impl From<DocError> for NotMeasured {
    fn from(e: DocError) -> NotMeasured {
        NotMeasured::Holes(e)
    }
}

impl From<solidcraft_kernel::KernelError> for NotMeasured {
    fn from(e: solidcraft_kernel::KernelError) -> NotMeasured {
        NotMeasured::Holes(e.into())
    }
}

/// The mass properties of `body` at unit density, about its centre of mass, from its exact shape:
/// the kernel's integral, or of a mesh body the one over its own triangles. `None`: a body held by
/// a kernel without that integral, or a mesh that does not close.
pub fn unit_mass(body: &Body) -> solidcraft_kernel::Result<Option<MassProperties>> {
    if let Some(inertia) = solidcraft_kernel::measure_inertia(body)? {
        // The same integration cached the volume and centroid.
        let m = solidcraft_kernel::measure_mass(body)?;
        return Ok(Some(MassProperties { volume: m.volume, centroid: m.centroid, inertia }));
    }
    let found = body.triangle_mesh().and_then(|(points, triangles)| mass::closed_mesh_mass_properties(points, triangles));
    Ok(found.map(|m| MassProperties { volume: m.volume, centroid: m.centroid.into(), inertia: m.inertia }))
}

/// Does `body` enclose a volume? A B-rep body does when every shell is closed and consistently
/// oriented (not a surface body), a mesh body when every triangle side is shared by exactly two
/// triangles. Only that is asked: other findings of a full validity check (faces that don't
/// mesh, tolerance gaps of an imported solid) don't take a closed body's volume away, and the
/// check stays cheap for designs with many bodies.
pub fn encloses_volume(body: &Body) -> bool {
    if body.is_mesh() { body.is_closed_mesh() } else { !body.is_surface() }
}

/// The bodies of `placements` in the model `state` of `doc`, each and together: the one calculation
/// behind the properties commands and the kept measurements of a mass, a centre or an inertia.
/// Without `moments` no inertia is worked out, which takes an integration of its own. `unit` gives a
/// body's mass properties at unit density: [`unit_mass`], or that and what a caller has beside it.
pub fn measure_bodies(
    doc: &Document,
    state: &ModelState,
    placements: Vec<Placement>,
    moments: bool,
    unit: &(dyn Fn(&Body) -> Option<MassProperties> + Sync),
) -> std::result::Result<Measured, NotMeasured> {
    let mut bodies = Vec::new();
    let (mut volume, mut area, mut mass) = (0.0, 0.0, 0.0);
    let mut moment = Vec3::ZERO;
    // Each closed body's volume times its centre.
    let mut volume_moment = Vec3::ZERO;
    let mut bounds = Aabb3::EMPTY;
    let (mut faces, mut edges, mut vertices) = (0, 0, 0);
    let mut placement_count = 0;
    let mut skipped = 0;
    let mut warnings: Vec<String> = Vec::new();
    // Bodies the kernel could not measure: left out, named here and in `warnings`.
    let mut unmeasured: Vec<String> = Vec::new();
    // Closed bodies whose inertia is unknown (a mesh body whose mesh does not close, or a failed
    // exact integration): they leave the total's null.
    let mut inertia_omitted: Vec<String> = Vec::new();
    // As in the bill of materials, a placement that counts as a reference adds nothing, nor does
    // anything inside it; the one measured counts whatever its type.
    let reference: HashSet<u64> =
        doc.occurrences.iter().zip(doc.occurrence_bom_types()).filter(|(_, t)| *t == BomType::Reference).map(|(o, _)| o.id).collect();
    // Each component's bodies (with their index in the model), the timeline looked up once rather
    // than for every body at every placement.
    let mut by_component: HashMap<u64, Vec<(usize, &ModelBody)>> = HashMap::new();
    // A body left out of the mass (`body.mass`) is left out here, as a reference placement is.
    for (index, (body, component)) in state.bodies.iter().zip(doc.model_body_components(state)).enumerate() {
        if doc.adds_mass(&body.name) {
            by_component.entry(component).or_default().push((index, body));
        }
    }
    // A window waiting for the result (the Properties window) sees how far it is and can stop it.
    let watch = solidcraft_kernel::watch::current();
    if watch.as_ref().is_some_and(|w| w.cancelled()) {
        return Err(NotMeasured::Cancelled);
    }
    // How each closed body's volume spreads about its centre of mass (#8095): measured once
    // however often it is placed, which each placement then turns; on the exact surfaces, or the
    // mesh of a body the kernel does not integrate (#27197).
    let asked_for = |p: &Placement, b: &ModelBody| p.only.as_ref().is_none_or(|names| names.contains(&b.name));
    let mut spread_bodies: BTreeSet<usize> = BTreeSet::new();
    for p in placements.iter().filter(|_| moments) {
        let own = by_component.get(&p.component).into_iter().flatten();
        spread_bodies.extend(own.filter(|(_, b)| asked_for(p, b) && b.is_closed()).map(|(i, _)| *i));
    }
    let spread_bodies: Vec<usize> = spread_bodies.into_iter().collect();
    #[cfg(any(test, feature = "test-support"))]
    work::count(|w| w.spreads += spread_bodies.len());
    let spreads = solidcraft_kernel::map_on_threads(&spread_bodies, 16, |&i| {
        if watch.as_ref().is_some_and(|w| w.cancelled()) {
            return None;
        }
        let body = state.bodies.get(i)?;
        let mut measured = unit(&body.body)?;
        if let Some(sheet) = state.surface_sheets.iter().find(|sheet| sheet.body == body.definition_name()) {
            sheet.correct_perforation_mass_properties(&mut measured, &IDENTITY).ok()?;
        }
        measured.gyration()
    });
    if watch.as_ref().is_some_and(|w| w.cancelled()) {
        return Err(NotMeasured::Cancelled);
    }
    let spread: BTreeMap<usize, Tensor3> = spread_bodies.into_iter().zip(spreads).filter_map(|(i, g)| Some((i, g.flatten()?))).collect();
    // Collect active (non-reference) placements and per-body tasks in exact traversal order.
    struct BodyTask<'a> {
        component: u64,
        path_index: usize,
        body_index: usize,
        body: &'a ModelBody,
        transform: Mat,
    }
    let mut active_paths: Vec<Vec<u64>> = Vec::new();
    let mut tasks: Vec<BodyTask<'_>> = Vec::new();
    for p in placements {
        if p.path.iter().skip(p.asked).any(|id| reference.contains(id)) {
            continue;
        }
        placement_count += 1;
        let path_index = active_paths.len();
        active_paths.push(p.path.clone());
        for &(index, body) in by_component.get(&p.component).into_iter().flatten().filter(|(_, b)| asked_for(&p, b)) {
            let transform: Mat = doc.model_body_offset(body).map(|offset| mat_mul(&p.world, offset)).unwrap_or(p.world);
            tasks.push(BodyTask { component: p.component, path_index, body_index: index, body, transform });
        }
    }
    let total_bodies = tasks.len();
    if let Some(w) = &watch {
        w.progress("measuring", 0, total_bodies);
    }
    // Phase 1: warm exact measurements of distinct uncached bodies used by rigid placements in
    // parallel, so every placement reuses one parallelized measurement.
    let mut seen_measure = HashSet::new();
    let cold_bodies: Vec<&ModelBody> = tasks
        .iter()
        .filter(|t| proper_rotation(&t.transform) && !t.body.has_cached_measure() && seen_measure.insert(t.body_index))
        .map(|t| t.body)
        .collect();
    let parallel_done = std::sync::atomic::AtomicUsize::new(0);
    if cold_bodies.len() > 1 {
        let cold_total = cold_bodies.len();
        solidcraft_kernel::for_each_on_threads(&cold_bodies, 16, |body| {
            if !watch.as_ref().is_some_and(|w| w.cancelled()) {
                let _ = body.measure();
                let _ = body.is_closed();
                if let Some(w) = &watch {
                    let n = parallel_done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                    w.progress("measuring", n, cold_total);
                }
            }
        });
    }
    if watch.as_ref().is_some_and(|w| w.cancelled()) {
        return Err(NotMeasured::Cancelled);
    }
    // Phase 2: measure off-axis rigid placements (needing per-placement exact bounds) and
    // non-rigid placements (needing full transformed measurement) in parallel.
    let expensive: Vec<usize> =
        tasks.iter().enumerate().filter(|(_, t)| !proper_rotation(&t.transform) || !square_to_axes(&t.transform)).map(|(i, _)| i).collect();
    let mut precomputed: Vec<Option<solidcraft_kernel::Result<Placed>>> = std::iter::repeat_with(|| None).take(tasks.len()).collect();
    if expensive.len() > 1 {
        let exp_total = expensive.len();
        parallel_done.store(0, std::sync::atomic::Ordering::Relaxed);
        let computed = solidcraft_kernel::map_on_threads(&expensive, 16, |&ti| {
            if watch.as_ref().is_some_and(|w| w.cancelled()) {
                return Err(solidcraft_kernel::KernelError::Failed("cancelled".into()));
            }
            let Some(task) = tasks.get(ti) else {
                return Err(solidcraft_kernel::KernelError::Internal("missing body task".into()));
            };
            let res = measure_placed_body(task.body, task.transform);
            if let Some(w) = &watch {
                let n = parallel_done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
                w.progress("measuring", n, exp_total);
            }
            res
        });
        for (ti, res) in expensive.into_iter().zip(computed) {
            if let Some(slot) = precomputed.get_mut(ti) {
                *slot = Some(res.unwrap_or_else(|| Err(solidcraft_kernel::KernelError::Internal("measuring this body failed".into()))));
            }
        }
    }
    if watch.as_ref().is_some_and(|w| w.cancelled()) {
        return Err(NotMeasured::Cancelled);
    }
    // Phase 3: accumulate totals and per-body entries in exact deterministic traversal order.
    let mut done = 0;
    // Closed bodies' (mass, centre of mass, inertia about it), all in world axes.
    let mut parts: Vec<(f64, Vec3, Option<Tensor3>)> = Vec::new();
    for (task, pre) in tasks.into_iter().zip(precomputed) {
        if let Some(w) = &watch {
            if w.cancelled() {
                return Err(NotMeasured::Cancelled);
            }
            w.progress("measuring", done, total_bodies);
        }
        done += 1;
        let BodyTask { component, path_index, body_index: index, body, transform } = task;
        // A body that cannot be measured (a degenerate or zero-volume import: "nonpositive mass
        // or volume") is left out, as `assembly.mass_properties` leaves it out: it adds nothing
        // to the totals and does not fail the others' measurement.
        let mut measured = match measure_base(body, transform, pre) {
            Ok(measured) => measured,
            Err(err) => {
                if watch.as_ref().is_some_and(|w| w.cancelled()) {
                    return Err(NotMeasured::Cancelled);
                }
                unmeasured.push(body.name.to_string());
                warnings.push(format!("body `{}` could not be measured ({err}): it adds no mass", body.name));
                continue;
            }
        };
        // The volume the bill of materials weighs too, measured once for the model; the area,
        // the centre, the box and the counts are the placed body's.
        let mut body_volume = body.volume().map_or(measured.volume, |v| v * crate::mat_volume_scale(&transform));
        // A sheet's perforation fields (#732): their holes, which the body does not have,
        // come off what it measures.
        if let Some(sheet) = state.surface_sheets.iter().find(|sheet| sheet.body == body.definition_name() && !sheet.perforations.is_empty()) {
            let mut corrected = body.measure()?;
            corrected.volume = measured.volume;
            corrected.area = measured.area;
            corrected.centroid = measured.centroid;
            sheet.correct_perforation_properties(&mut corrected, &transform)?;
            measured.volume = corrected.volume;
            measured.area = corrected.area;
            measured.centroid = corrected.centroid;
            // A perforated sheet's holes are not in the model's volume.
            body_volume = measured.volume;
        }
        let density = doc.density(&body.name);
        // A body given a mass (`body.mass`) weighs that (kg, here in g); its inertia scales with it.
        let body_mass = doc.body_mass(&body.name).map_or(body_volume * density / 1000.0, |kg| kg * 1000.0);
        let closed = measured.closed;
        // The body's spread with the exact mass, so the tensor agrees with the mass shown.
        let body_inertia = spread
            .get(&index)
            .filter(|_| closed)
            .map(|g| inertia::from_gyration(&inertia::transformed(g, &linear(&transform)), body_mass))
            .filter(|i| i.iter().flatten().all(|x| x.is_finite()));
        if closed {
            volume += body_volume;
            mass += body_mass;
            moment += measured.centroid * body_mass;
            volume_moment += measured.centroid * body_volume;
            parts.push((body_mass, measured.centroid, body_inertia));
            if body_inertia.is_none() {
                inertia_omitted.push(body.name.to_string());
            }
        } else {
            skipped += 1;
        }
        area += measured.area;
        bounds = bounds.union(&measured.bbox);
        faces += measured.faces;
        edges += measured.edges;
        vertices += measured.vertices;
        let path = active_paths.get(path_index).cloned().unwrap_or_default();
        bodies.push(BodyFigures {
            name: body.name.to_string(),
            component,
            path,
            material: doc.body_material(&body.name),
            closed,
            density_g_cm3: closed.then_some(density),
            mass_g: closed.then_some(body_mass),
            volume_mm3: closed.then_some(body_volume),
            area_mm2: measured.area,
            center_of_mass: closed.then_some(measured.centroid),
            inertia_g_mm2: body_inertia,
            bbox: measured.bbox,
        });
    }
    if let Some(w) = &watch {
        w.progress("measuring", done, total_bodies);
    }
    if !(volume.is_finite() && area.is_finite() && mass.is_finite() && moment.is_finite() && volume_moment.is_finite()) {
        return Err(NotMeasured::OutOfRange("physical properties exceed supported numeric range"));
    }
    let centroid = if mass > 0.0 { Some(moment / mass) } else { None };
    if centroid.is_some_and(|point| !point.is_finite()) {
        return Err(NotMeasured::OutOfRange("center of mass exceeds supported numeric range"));
    }
    // About the centre of mass: each body's own tensor, plus its mass at its distance from that
    // centre (parallel axes). Unknown when any closed body's inertia is.
    let at_centre = centroid.and_then(|c| {
        parts.iter().try_fold([[0.0f64; 3]; 3], |sum, (m, at, i)| {
            let i = inertia::shifted(&(*i)?, *m, *at - c);
            Some([0, 1, 2].map(|r| [0, 1, 2].map(|k| sum[r][k] + i[r][k])))
        })
    });
    let at_centre = at_centre.filter(|i| i.iter().flatten().all(|x| x.is_finite()));
    // With some closed body's inertia unknown: the tensor of the others about the same centre of
    // mass (that of all the closed bodies), each moved there by the parallel-axis theorem.
    let partial_inertia = centroid.filter(|_| !inertia_omitted.is_empty()).and_then(|c| {
        let mut sum = [[0.0f64; 3]; 3];
        let mut any = false;
        for (m, at, i) in &parts {
            let Some(own) = i else { continue };
            let moved = inertia::shifted(own, *m, *at - c);
            sum = [0, 1, 2].map(|r| [0, 1, 2].map(|k| sum[r][k] + moved[r][k]));
            any = true;
        }
        (any && sum.iter().flatten().all(|x| x.is_finite())).then_some(sum)
    });
    let principal = at_centre.and_then(|i| inertia::principal(&i, EQUAL_MOMENTS));
    let bbox = (!bodies.is_empty()).then_some(bounds);
    let gyration = principal.and_then(|(moments, _)| {
        let [a, b, c] = moments.map(|moment| mass::radius_of_gyration(moment, mass));
        Some([a?, b?, c?])
    });
    Ok(Measured {
        placement_count,
        bodies,
        warnings,
        unmeasured,
        total: TotalFigures {
            open_bodies_skipped: skipped,
            volume_mm3: volume,
            area_mm2: area,
            mass_g: mass,
            center_of_mass: centroid,
            center_of_volume: (volume > 0.0).then(|| volume_moment / volume).filter(|c| c.is_finite()),
            first_moment_g_mm: moment,
            inertia_g_mm2: at_centre,
            partial_inertia_g_mm2: partial_inertia,
            inertia_omitted_bodies: inertia_omitted,
            principal_moments_g_mm2: principal.map(|(moments, _)| moments),
            principal_axes: principal.map(|(_, axes)| axes),
            radii_of_gyration_mm: gyration,
            bbox,
            faces,
            edges,
            vertices,
        },
    })
}

/// The tessellating work a properties command did on this thread, for tests: placed copies
/// measured afresh (transformed, then tessellated) and bodies whose inertia spread was
/// tessellated. Counted where the work is asked for, on the command's own thread.
#[cfg(any(test, feature = "test-support"))]
pub mod work {
    use std::cell::Cell;

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub struct Work {
        pub placed_measures: usize,
        pub spreads: usize,
    }

    thread_local! {
        static WORK: Cell<Work> = const { Cell::new(Work { placed_measures: 0, spreads: 0 }) };
    }

    pub(super) fn count(f: impl FnOnce(&mut Work)) {
        WORK.with(|w| {
            let mut work = w.get();
            f(&mut work);
            w.set(work);
        });
    }

    /// `f`'s result and the work it did.
    pub fn capture<T>(f: impl FnOnce() -> T) -> (T, Work) {
        let before = WORK.with(Cell::get);
        let out = f();
        let after = WORK.with(Cell::get);
        (
            out,
            Work {
                placed_measures: after.placed_measures.saturating_sub(before.placed_measures),
                spreads: after.spreads.saturating_sub(before.spreads),
            },
        )
    }
}
