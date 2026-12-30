use serde::Serialize;
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;
use solidcraft_values::Vec3;
use solidcraft_values::wire::Arr;

use solidcraft_kernel_api::pull_side::{Catch, FaceFacts, Lie, NormalsPast, PlaneFaces, Pull, Shape, Tangent};

use crate::Result;
use crate::body::Body;
use crate::topo::{TopoCounts, merged_topology};

/// Measured properties of a body.
#[serde_with::serde_as]
#[derive(Clone, Debug, Serialize)]
pub struct BodyMeasure {
    pub volume: f64,
    pub area: f64,
    #[serde_as(as = "Arr")]
    pub centroid: Vec3,
    pub bbox: Aabb3,
    /// Raw kernel topology counts (closed curves and surfaces may be split in pieces).
    pub faces: usize,
    pub edges: usize,
    pub vertices: usize,
    pub shells: usize,
    /// Counts after merging split pieces of the same analytic surface/curve (comparable with
    /// systems that use periodic faces and edges).
    pub merged: TopoCounts,
    /// What volume, area and centre come from: `scx` (exact, integrated on the surfaces),
    /// `mesh` (a mesh body's own triangles), or the name of the kernel holding the body.
    pub measured_by: &'static str,
    /// Anything the measurement says about itself.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// Volume, area, centre and box of a body, as [`measure`] works them out, without the topology
/// counts.
#[serde_with::serde_as]
#[derive(Clone, Debug, Serialize)]
pub struct MassMeasure {
    pub volume: f64,
    pub area: f64,
    #[serde_as(as = "Arr")]
    pub centroid: Vec3,
    pub bbox: Aabb3,
    /// The body's [`measure_inertia`], where the integration that gave the volume gave it too.
    /// `None` says nothing: ask that.
    #[serde(skip)]
    pub inertia: Option<Box<[[f64; 3]; 3]>>,
    /// As [`BodyMeasure::measured_by`].
    pub measured_by: &'static str,
    /// As [`BodyMeasure::notes`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

/// The relative accuracy scx integrates at (`scx_mass::mass`): a measured volume, area or centre
/// is held to this share of its own size, so a difference of two volumes to this share of their sum.
pub const MASS_ACCURACY: f64 = 1e-9;
const ACCURACY: f64 = MASS_ACCURACY;
/// The work one mass integration may do (scx's budget units).
pub(crate) const MASS_WORK: u64 = 1 << 32;

/// Measure a body. A B-rep body's volume, area and centre are scx's (`scx_mass::mass`),
/// integrated on its exact surfaces over its material regions (a sheet's: its faces' area and
/// their centre, volume 0), and its box is the body's exact box; a body scx cannot measure is
/// an error. A mesh body is
/// measured from its triangles, exactly.
pub fn measure(b: &Body) -> Result<BodyMeasure> {
    let _span = solidcraft_profile::span("kernel", "measure");
    if let Some(mb) = &b.mesh {
        // Exact for a mesh body; topology counts are facets, sides and vertices.
        let (mm, bbox) = mb.measure();
        let edges = mb.edge_count();
        let (nf, nv) = (mb.face_count(), mb.vertex_count());
        let merged = TopoCounts { faces: nf, edges, vertices: nv, face_types: [("mesh".to_string(), nf)].into_iter().collect() };
        return Ok(BodyMeasure {
            volume: mm.volume,
            area: mm.area,
            centroid: mm.centroid,
            bbox,
            faces: nf,
            edges,
            vertices: nv,
            shells: 1,
            merged,
            measured_by: "mesh",
            notes: Vec::new(),
        });
    }
    let m = measure_mass(b)?;
    Ok(BodyMeasure {
        volume: m.volume,
        area: m.area,
        centroid: m.centroid,
        bbox: m.bbox,
        faces: b.face_count(),
        edges: b.edge_count(),
        vertices: b.vertex_count(),
        shells: b.shell_count(),
        merged: merged_topology(b)?,
        measured_by: m.measured_by,
        notes: m.notes,
    })
}

/// Maximum worker threads used by [`measure_many`] and [`measure_mass_many`].
const MEASURE_THREADS: usize = 16;

/// The inertia tensor of `b` about its centre of mass at unit density (mm⁵; world axes, row by
/// row; the off-diagonal terms are the negated products of inertia), integrated on the exact
/// surfaces by `scx_mass::mass` about the middle of the body's box (`scx_mass::Mass::inertia`).
/// `None` for a mesh body. A body with no material (a sheet), or whose tensor is not finite, is an
/// error.
pub fn measure_inertia(b: &Body) -> Result<Option<[[f64; 3]; 3]>> {
    let _span = solidcraft_profile::span("kernel", "measure_inertia");
    if b.is_mesh() {
        return Ok(None);
    }
    let brep = b.scx()?;
    let failed = |e: &dyn std::fmt::Display| crate::KernelError::Failed(format!("inertia: {e}"));
    let spec = scx_mass::MassSpec::new(scx_mass::RelAccuracy::new(ACCURACY).map_err(|e| failed(&e))?);
    let stop = crate::scx::call_stop();
    let mut budget = scx_num::budget::Budget::new(MASS_WORK);
    let mut scratch = scx_brep::op::Scratch::new();
    let m = scx_mass::mass(brep, &spec, &mut scratch, &mut budget, &stop).map_err(|e| failed(&e))?;
    let i = m.inertia().filter(|_| m.volume > 0.0).ok_or_else(|| crate::KernelError::Failed("the body has no inertia: it has no material".into()))?;
    let tensor = tensor_of(&i);
    if !tensor.iter().flatten().all(|x| x.is_finite()) {
        return Err(crate::KernelError::Failed("the body's inertia is not finite".into()));
    }
    Ok(Some(tensor))
}

/// The relative accuracy a volume is measured to for a message ([`volume_to_say`]): ten times
/// finer than the 1e-6 two volumes have to differ by to be told apart there.
const SAID_ACCURACY: f64 = 1e-7;

/// The work a volume for a message may take (scx's budget units). Nine bodies in ten of the saved
/// designs need less; on the walls of a thickened loft it lasts for under a second, where their
/// whole volume took thirty.
const SAID_WORK: u64 = 1 << 17;

/// A volume measured to be said, and how far off it may be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SaidVolume {
    /// mm³.
    pub volume: f64,
    /// The integration's own estimate of its error (mm³).
    pub error: f64,
}

impl SaidVolume {
    /// The volume in mm³ with the decimals its error leaves certain, three at most. Where the error
    /// reaches the whole digits it is "about" the volume, rounded to the tens, hundreds and so on
    /// that are certain.
    pub fn text(&self) -> String {
        // The finest power of ten whose half the error stays within.
        let power = (-3..=15).find(|p| self.error <= 0.5 * solidcraft_math::det::powi(10.0, *p)).unwrap_or(15);
        match usize::try_from(-power) {
            Ok(decimals) => format!("{:.decimals$}", self.volume),
            Err(_) => {
                let unit = solidcraft_math::det::powi(10.0, power);
                format!("about {:.0}", (self.volume / unit).round() * unit)
            }
        }
    }
}

/// Why a body has no volume for a message.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unsaid {
    /// It takes more than [`SAID_WORK`] to measure.
    TooLong,
    /// It cannot be measured, or not to a use, or the measuring was called off.
    Unmeasured,
}

/// The volume of `b` for a message, measured with no more than [`SAID_WORK`]: a message is not worth
/// more. It takes far less than [`measure_mass`], which integrates the area and the moments too, to
/// 1e-9: that took most of the time a design with thick offset walls needed to open. What was
/// measured already is read back, and a body is integrated for this once, refused or not. A sheet
/// encloses nothing and costs nothing.
///
/// # Errors
/// [`Unsaid`].
pub fn volume_to_say(b: &Body) -> std::result::Result<SaidVolume, Unsaid> {
    let _span = solidcraft_profile::span("kernel", "volume_to_say");
    if let Some(mb) = &b.mesh {
        return Ok(SaidVolume { volume: mb.measure().0.volume, error: 0.0 });
    }
    let known = b.mass.lock().ok().and_then(|m| *m).map(|(v, _, _)| v).or_else(|| b.volume.lock().ok().and_then(|v| *v));
    if let Some(volume) = known {
        return Ok(SaidVolume { volume, error: volume.abs() * ACCURACY });
    }
    if let Some(said) = b.said_volume.get() {
        return *said;
    }
    let said = volume_within(b, SAID_WORK);
    // One that was called off says nothing of the body.
    if said.is_ok() || !crate::watch::cancelled() {
        let _ = b.said_volume.set(said);
    }
    said
}

/// [`volume_to_say`], measured with `work` at most.
fn volume_within(b: &Body, work: u64) -> std::result::Result<SaidVolume, Unsaid> {
    let accuracy = scx_mass::RelAccuracy::new(SAID_ACCURACY).map_err(|_| Unsaid::Unmeasured)?;
    let mut budget = scx_num::budget::Budget::new(work);
    let mut scratch = scx_brep::op::Scratch::new();
    let brep = b.scx().map_err(|_| Unsaid::Unmeasured)?;
    match scx_mass::volume(brep, accuracy, &mut scratch, &mut budget, &crate::scx::call_stop()) {
        // One whose error is a good part of it would be no volume to say.
        Ok(found) if found.error <= 1e-3 * found.value.abs() => Ok(SaidVolume { volume: found.value, error: found.error }),
        Err(scx_mass::MassError::Exhausted { .. }) => Err(Unsaid::TooLong),
        _ => Err(Unsaid::Unmeasured),
    }
}

/// scx's inertia as the tensor's rows.
fn tensor_of(i: &scx_mass::Sym3) -> [[f64; 3]; 3] {
    [[i.xx, i.xy, i.zx], [i.xy, i.yy, i.yz], [i.zx, i.yz, i.zz]]
}

/// [`measure`]'s volume, area, centre and box alone (for callers that need no topology counts,
/// such as an interference check). The kernel's `(volume, area, centroid)` integration is cached per
/// record so repeated measurements (such as `assembly.bom` followed by `component.properties`)
/// reuse it without re-integrating.
pub fn measure_mass(b: &Body) -> Result<MassMeasure> {
    let _span = solidcraft_profile::span("kernel", "measure_mass");
    if let Some(mb) = &b.mesh {
        let (mm, bbox) = mb.measure();
        return Ok(MassMeasure {
            volume: mm.volume,
            area: mm.area,
            centroid: mm.centroid,
            bbox,
            inertia: None,
            measured_by: "mesh",
            notes: Vec::new(),
        });
    }
    // Given only by the call that integrates; the cache keeps the volume, area and centre alone.
    let mut inertia = None;
    let (volume, area, centroid) = {
        // Held while integrating so callers on other threads wait for this measurement instead of
        // integrating clones of the same body again.
        let mut slot = b.mass.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(cached) = *slot {
            cached
        } else {
            let brep = b.scx()?;
            let failed = |e: &dyn std::fmt::Display| crate::KernelError::Failed(format!("mass properties: {e}"));
            let spec = scx_mass::MassSpec::new(scx_mass::RelAccuracy::new(ACCURACY).map_err(|e| failed(&e))?);
            let stop = crate::scx::call_stop();
            let mut budget = scx_num::budget::Budget::new(MASS_WORK);
            let mut scratch = scx_brep::op::Scratch::new();
            let m = scx_mass::mass(brep, &spec, &mut scratch, &mut budget, &stop).map_err(|e| mass_refusal(&e))?;
            let c = if m.volume.abs() > 0.0 { m.centroid() } else { m.area_centroid() }
                .ok_or_else(|| crate::KernelError::Failed("mass properties: a body with no volume or area".into()))?;
            let computed = (m.volume, m.area, Vec3::new(c.x, c.y, c.z));
            *slot = Some(computed);
            inertia =
                m.inertia().filter(|_| m.volume > 0.0).map(|i| tensor_of(&i)).filter(|t| t.iter().flatten().all(|x| x.is_finite())).map(Box::new);
            computed
        }
    };
    if let Ok(mut vslot) = b.volume.lock()
        && vslot.is_none()
    {
        *vslot = Some(volume);
    }
    Ok(MassMeasure { volume, area, centroid, bbox: b.exact_bounds()?, inertia, measured_by: "scx", notes: Vec::new() })
}

/// What a cut from `before` to `after` took (mm³): `before`'s volume less `after`'s, as
/// [`measure_mass`] measures them, without integrating the whole of a large body where that can
/// be avoided.
///
/// - **Only new voids.** When `after`'s history shows every face of `before` kept, each the same
///   surface bounded by the same edges, and its other faces making up whole shells of their own,
///   `after`'s boundary is `before`'s with those shells added: closed voids the cut left, nothing
///   else. What it took is then their volume, enclosed on their faces alone
///   (`scx_mass::enclose_shell`) to a width far below a hundredth of a mm³, or for a large void
///   to [`MASS_ACCURACY`] of its volume (see [`void_width`]), its middle taken.
/// - **Otherwise** both bodies' volumes, through one face memo (`scx_mass`'s, keyed by each face's
///   bits): `after`'s faces the cut kept are read from `before`'s, the same bits as integrating
///   them again, so the difference is [`measure_mass`]'s. A body's kept mass is used as it is,
///   and a mass measured here is kept as [`measure_mass`] keeps it.
///
/// # Errors
///
/// As [`measure_mass`], for a mesh body or one scx refuses.
pub fn cut_taken_volume(before: &Body, after: &Body) -> Result<f64> {
    let _span = solidcraft_profile::span("kernel", "cut_taken_volume");
    if let Some(v) = new_voids_volume(before, after) {
        return Ok(v);
    }
    if before.is_mesh() || after.is_mesh() {
        return Ok(measure_mass(before)?.volume - measure_mass(after)?.volume);
    }
    let failed = |e: &dyn std::fmt::Display| crate::KernelError::Failed(format!("mass properties: {e}"));
    let spec = scx_mass::MassSpec::new(scx_mass::RelAccuracy::new(ACCURACY).map_err(|e| failed(&e))?);
    let mut scratch = scx_brep::op::Scratch::new();
    let mut volume = |b: &Body| -> Result<f64> {
        let mut slot = b.mass.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let (v, ..) = match *slot {
            Some(kept) => kept,
            None => {
                let stop = crate::scx::call_stop();
                let mut budget = scx_num::budget::Budget::new(MASS_WORK);
                let m = scx_mass::mass(b.scx()?, &spec, &mut scratch, &mut budget, &stop).map_err(|e| mass_refusal(&e))?;
                let c = if m.volume.abs() > 0.0 { m.centroid() } else { m.area_centroid() }
                    .ok_or_else(|| crate::KernelError::Failed("mass properties: a body with no volume or area".into()))?;
                let computed = (m.volume, m.area, Vec3::new(c.x, c.y, c.z));
                *slot = Some(computed);
                computed
            }
        };
        drop(slot);
        if let Ok(mut vslot) = b.volume.lock()
            && vslot.is_none()
        {
            *vslot = Some(v);
        }
        Ok(v)
    };
    let was = volume(before)?;
    let now = volume(after)?;
    Ok(was - now)
}

/// Widest enclosure of a small new void's volume [`cut_taken_volume`] takes the middle of (mm³):
/// the warning shows hundredths.
const VOID_WIDTH: f64 = 1e-6;

/// The width a void's enclosure is refined to, from a first enclosure `e` of it: [`VOID_WIDTH`],
/// or [`MASS_ACCURACY`] of the most the void can hold where that is wider. A fixed width is below
/// what a double reaches on a void a few hundred mm across (about 1e-13 of its volume): the
/// enclosure then ran to its cell cap, about 5 s, gave up, and both bodies were measured anyway,
/// each to [`MASS_ACCURACY`] of its own volume, no finer than this.
fn void_width(e: &scx_mass::VolumeEnclosure) -> f64 {
    let most = e.lo.abs().max(e.hi.abs());
    if most.is_finite() { VOID_WIDTH.max(MASS_ACCURACY * most) } else { VOID_WIDTH }
}

/// [`cut_taken_volume`]'s volume of the voids `after` adds to `before`, when its history proves
/// that is all the cut changed; `None` when it does not, or an enclosure does not settle.
fn new_voids_volume(before: &Body, after: &Body) -> Option<f64> {
    use crate::history::{Change, FaceOrigin};
    if before.is_mesh() || after.is_mesh() {
        return None;
    }
    let history = after.history()?;
    let (b, a) = (before.scx().ok()?, after.scx().ok()?);
    let (b_ids, a_ids) = (before.ids()?, after.ids()?);
    if history.faces.len() != a_ids.faces.len() {
        return None;
    }
    // Which faces of `after` are faces of `before`, each the same surface bounded by edges of the
    // same shapes in the same order; every face of `before` exactly once.
    let mut kept = vec![false; a_ids.faces.len()];
    let mut seen = vec![false; b_ids.faces.len()];
    for (i, prov) in history.faces.iter().enumerate() {
        let [FaceOrigin::Face { operand: 0, face: k }] = prov.origins.as_slice() else { continue };
        if prov.change != Change::Kept {
            continue;
        }
        let (fa, fb) = (a.face(*a_ids.faces.get(i)?)?, b.face(*b_ids.faces.get(*k)?)?);
        let shapes = |f: scx_brep::Face<'_>| f.loops().map(|l| l.uses().map(|u| u.edge().shape().clone()).collect::<Vec<_>>()).collect::<Vec<_>>();
        let first = seen.get_mut(*k)?;
        if *first || fa.surface() != fb.surface() || shapes(fa) != shapes(fb) {
            return None;
        }
        *first = true;
        *kept.get_mut(i)? = true;
    }
    if seen.iter().any(|s| !s) {
        return None;
    }
    // The shells of `after`'s material made only of faces `before` lacks: each a void's wall.
    // A shell mixing kept and new faces is a change to `before`'s boundary.
    let mut new_face = vec![false; kept.len()];
    let mut total = 0.0;
    let mut voids = 0usize;
    for shell in a.shells().filter(|s| s.region().is_solid()) {
        let faces: Vec<usize> = shell.faces().map(|(f, _)| after.face_index(f.id())).collect::<Option<_>>()?;
        let new = faces.iter().filter(|&&i| kept.get(i) == Some(&false)).count();
        if new == 0 {
            continue;
        }
        if new != faces.len() {
            return None;
        }
        for i in faces {
            *new_face.get_mut(i)? = true;
        }
        let stop = crate::scx::call_stop();
        let mut budget = scx_num::budget::Budget::new(MASS_WORK);
        // A first coarse enclosure gives the void's size, then the width that size allows.
        let rough = scx_mass::enclose_shell(a, shell.id(), f64::MAX, &mut budget, &stop).ok()?;
        let width = void_width(&rough);
        let e = if rough.width() <= width { rough } else { scx_mass::enclose_shell(a, shell.id(), width, &mut budget, &stop).ok()? };
        if e.settle != scx_mass::Settle::Reached || !(e.lo.is_finite() && e.hi.is_finite()) || e.width() > width {
            return None;
        }
        total += (0.5 * (e.lo + e.hi)).abs();
        voids += 1;
    }
    // Every face `before` lacks is on such a shell.
    if voids == 0 || kept.iter().zip(&new_face).any(|(k, n)| !k && !n) {
        return None;
    }
    total.is_finite().then_some(total)
}

/// scx's reason for not measuring a body, in the user's words where it has one: faces that do not
/// face out of their region are a body turned inside out.
fn mass_refusal(e: &scx_mass::MassError) -> crate::KernelError {
    crate::KernelError::Failed(match e {
        scx_mass::MassError::Refused(scx_mass::MassRefusal::NotOutward { .. }) => {
            "the body is turned inside out (its faces face into it, not out of it), so it has no volume to measure".into()
        }
        e => format!("mass properties: {e}"),
    })
}

/// The volume, centre and inertia about the centre at unit density of `b`'s exact body,
/// integrated to the relative `accuracy` with `work` budget units, uncached and unstoppable (for
/// checking other measures against).
///
/// # Errors
/// A mesh body, a bad accuracy, scx's refusal, or a body with no volume.
pub fn exact_mass_properties(b: &Body, accuracy: f64, work: u64) -> Result<solidcraft_geom::MassProperties> {
    let failed = |e: &dyn std::fmt::Display| crate::KernelError::Failed(format!("mass properties: {e}"));
    let spec = scx_mass::MassSpec::new(scx_mass::RelAccuracy::new(accuracy).map_err(|e| failed(&e))?);
    let mut budget = scx_num::budget::Budget::new(work);
    let m = scx_mass::mass(b.scx()?, &spec, &mut scx_brep::op::Scratch::new(), &mut budget, &scx_num::budget::Stop::new())
        .map_err(|e| mass_refusal(&e))?;
    let no_volume = || crate::KernelError::Failed("mass properties: a body with no volume".into());
    let (c, i) = (m.centroid().ok_or_else(no_volume)?, m.inertia().ok_or_else(no_volume)?);
    let inertia = [[i.xx, i.xy, i.zx], [i.xy, i.yy, i.yz], [i.zx, i.yz, i.zz]];
    Ok(solidcraft_geom::MassProperties { volume: m.volume, centroid: Vec3::new(c.x, c.y, c.z), inertia })
}

/// Measure every body in `bodies` in parallel on desktop (serially in the browser build or for a
/// single body), returning results in the exact input order. Each body is measured identically to
/// [`measure`], so results are bit-for-bit identical to measuring sequentially.
///
/// Respects cooperative cancellation via [`crate::watch`]: if cancelled before starting a body,
/// that body returns a cancelled error without starting new kernel work.
pub fn measure_many(bodies: &[&Body]) -> Vec<Result<BodyMeasure>> {
    let _span = solidcraft_profile::span("kernel", "measure_many");
    if bodies.is_empty() {
        return Vec::new();
    }
    if let [body] = bodies {
        if crate::watch::cancelled() {
            return vec![Err(crate::watch::cancelled_error("measure"))];
        }
        return vec![measure(body)];
    }
    crate::par::map_on_threads(bodies, MEASURE_THREADS, |&b| {
        if crate::watch::cancelled() {
            return Err(crate::watch::cancelled_error("measure"));
        }
        measure(b)
    })
    .into_iter()
    .map(|r| r.unwrap_or_else(|| Err(crate::KernelError::Internal("parallel measure worker failed".into()))))
    .collect()
}

/// Mass properties (`volume`, `area`, `centroid`, `bbox`) of every body in `bodies` in parallel
/// on desktop (serially in the browser build or for a single body), returning results in the exact
/// input order. Each body is measured identically to [`measure_mass`], so results are bit-for-bit
/// identical to measuring sequentially.
///
/// Respects cooperative cancellation via [`crate::watch`].
pub fn measure_mass_many(bodies: &[&Body]) -> Vec<Result<MassMeasure>> {
    let _span = solidcraft_profile::span("kernel", "measure_mass_many");
    if bodies.is_empty() {
        return Vec::new();
    }
    if let [body] = bodies {
        if crate::watch::cancelled() {
            return vec![Err(crate::watch::cancelled_error("measure"))];
        }
        return vec![measure_mass(body)];
    }
    crate::par::map_on_threads(bodies, MEASURE_THREADS, |&b| {
        if crate::watch::cancelled() {
            return Err(crate::watch::cancelled_error("measure"));
        }
        measure_mass(b)
    })
    .into_iter()
    .map(|r| r.unwrap_or_else(|| Err(crate::KernelError::Internal("parallel measure worker failed".into()))))
    .collect()
}

/// How far `b` reaches along `plane`'s normal, measured from the plane: the least and greatest
/// level of its points, `[low, high]`, as scx measures it
/// ([`crate::body::reach_along`]: the body moved rigidly into the plane's own frame and
/// its exact box read there), so the span is the body's own, not the shadow of its world box.
/// A mesh body is refused.
pub fn levels_along(b: &Body, plane: &solidcraft_values::Plane) -> Result<[f64; 2]> {
    let _span = solidcraft_profile::span("kernel", "levels_along");
    // Along an axis the body's own exact box gives the span: no copy turned into the plane's frame.
    let n = plane.normal();
    let len = n.len();
    if len.is_finite() && len > 0.0 && !b.is_mesh() {
        let n = n / len;
        let axes = [n.x, n.y, n.z];
        // Only a normal along an axis: the others' components nil to 1e-12, so none of the box's far corners is missed.
        let axis = axes.iter().position(|c| (c.abs() - 1.0).abs() <= 1e-12);
        if let Some(axis) = axis.filter(|&k| axes.iter().enumerate().all(|(j, c)| j == k || c.abs() <= 1e-12)) {
            let sign = axes.get(axis).copied().unwrap_or(1.0).signum();
            let bb = b.exact_bounds()?;
            let pick = |v: solidcraft_values::Vec3| [v.x, v.y, v.z].get(axis).copied().unwrap_or(f64::NAN);
            let at = pick(plane.origin);
            let (lo, hi) = ((pick(bb.min) - at) * sign, (pick(bb.max) - at) * sign);
            let span = if sign > 0.0 { [lo, hi] } else { [hi, lo] };
            if span.iter().all(|v| v.is_finite()) {
                return Ok(span);
            }
        }
    }
    let brep = b.scx()?;
    let (o, x, y) = (plane.origin, plane.x, plane.y);
    crate::body::reach_along(brep, crate::scx::point([o.x, o.y, o.z]), crate::scx::vector([x.x, x.y, x.z]), crate::scx::vector([y.x, y.y, y.z]))
}

/// [`levels_along`] the plane through `at` square to `dir`: how far `b` reaches along `dir`, measured
/// from `at`. Refused when `dir` is not a direction.
pub fn levels_along_direction(b: &Body, at: Vec3, dir: Vec3) -> Result<[f64; 2]> {
    use solidcraft_geom::PlaneGeom;
    let plane = solidcraft_values::Plane::from_normal(at, dir)
        .ok_or_else(|| crate::KernelError::Invalid("the reach along a direction needs a direction that is not zero".into()))?;
    levels_along(b, &plane)
}

/// How far `b`'s exact box reaches along `plane`'s normal from it, `[low, high]`: never less than the body's own
/// reach ([`levels_along`]), and only the box's corners to read.
pub fn box_levels(b: &Body, plane: &solidcraft_values::Plane) -> Result<[f64; 2]> {
    Ok(corner_levels(b, plane)?.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], &level| [low.min(level), high.max(level)]))
}

/// The heights of the eight corners of `b`'s exact box over `plane`, along its normal: corner `k`
/// at the greatest x where bit 0 of `k` is set, y where bit 1 is and z where bit 2 is.
pub(crate) fn corner_levels(b: &Body, plane: &solidcraft_values::Plane) -> Result<[f64; 8]> {
    let bb = b.exact_bounds()?;
    Ok(std::array::from_fn(|k| {
        plane.height(Vec3::new(
            if k & 1 == 0 { bb.min.x } else { bb.max.x },
            if k & 2 == 0 { bb.min.y } else { bb.max.y },
            if k & 4 == 0 { bb.min.z } else { bb.max.z },
        ))
    }))
}

/// Whether some of `b` lies more than `tol` past `plane` (along its normal), when its box or its vertices tell:
/// `Some(false)` when its box lies within `tol` of the plane or behind it, `Some(true)` when a vertex lies past it,
/// `None` when neither does (a curve or a face may still bulge past). A mesh body is `None`.
pub fn past_plane_by_box_or_vertex(b: &Body, plane: &solidcraft_values::Plane, tol: f64) -> Result<Option<bool>> {
    if b.is_mesh() {
        return Ok(None);
    }
    if box_levels(b, plane)?[1] <= tol {
        return Ok(Some(false));
    }
    let past = b.scx()?.vertices().any(|v| {
        let p = v.point();
        plane.height(Vec3::new(p.x, p.y, p.z)) > tol
    });
    Ok(past.then_some(true))
}

/// Whether a solid's exact box is strictly behind the plane, clear of the half-space,
/// edge-fitting and model tolerances. A mesh or surface never authorizes skipping a cut.
///
/// # Errors
/// A body with no exact box.
pub fn box_clear_behind_plane(b: &Body, plane: &solidcraft_values::Plane) -> Result<bool> {
    if b.is_mesh() || b.is_surface() {
        return Ok(false);
    }
    let bounds = b.exact_bounds()?;
    let clearance = [b.planar_edges_tolerance(), b.tolerance()];
    Ok(bounds.half_space_side(box_levels(b, plane)?, Some(clearance)) == Some(false))
}

/// Whether some of `b` lies more than `tol` past `plane` (along its normal): its box or its vertices tell
/// ([`past_plane_by_box_or_vertex`]), and only else is its reach measured ([`levels_along`], which turns a copy).
pub fn reaches_past_plane(b: &Body, plane: &solidcraft_values::Plane, tol: f64) -> Result<bool> {
    let _span = solidcraft_profile::span("kernel", "reaches_past_plane");
    match past_plane_by_box_or_vertex(b, plane, tol)? {
        Some(past) => Ok(past),
        None => Ok(levels_along(b, plane)?[1] > tol),
    }
}

/// Whether the endless line through `o` along `d` meets the box `b`, its sides included (never an
/// empty box, never a zero direction or a coordinate that is not finite). Each side counts a
/// millionth of the box's size beyond it, so a line read back from a body's own face still meets
/// its box (`scx_num::extent3d::Extent3d::intersect_line`).
pub fn line_meets_box(b: &Aabb3, o: Vec3, d: Vec3) -> bool {
    if b.is_empty() {
        return false;
    }
    let p = |v: Vec3| scx_num::vector3d::Point3::new(v.x, v.y, v.z);
    let Some(e) = scx_num::extent3d::Extent3d::from_corners(p(b.min), p(b.max)).and_then(|e| e.expanded_relative(1e-6)) else { return false };
    e.intersect_line(p(o), scx_num::vector3d::Vec3::new(d.x, d.y, d.z)).is_ok_and(|hit| !matches!(hit, scx_num::extent3d::LineHit::Miss))
}

/// How far `b` runs past `end` along `toward` (mm), its greatest level above the plane through
/// `end` square to `toward` ([`levels_along_direction`]); 0 when none of it lies past. A mesh
/// body is refused.
pub fn reach_past(b: &Body, end: solidcraft_values::Vec3, toward: solidcraft_values::Vec3) -> Result<f64> {
    let _span = solidcraft_profile::span("kernel", "reach_past");
    let [_, hi] = levels_along_direction(b, end, toward)?;
    Ok(hi.max(0.0))
}

/// `pull` as scx takes it.
fn scx_pull(pull: &Pull) -> scx_bodyq::Pull {
    let (o, d) = (pull.origin, pull.direction);
    scx_bodyq::Pull { origin: crate::scx::point([o.x, o.y, o.z]), direction: crate::scx::vector([d.x, d.y, d.z]), on_plane: pull.on_plane }
}

/// The facts about each face of `b` against `pull`, in the body's face order: how it lies
/// against the pull, its normals' proved angles to it, what keeps it from pulling free and the
/// faces it is tangent to ([`FaceFacts`]).
///
/// A catch the kernel doesn't look for (a surface that is neither a plane square to the pull nor
/// a cylinder square to it) is [`Catch::Free`], "nothing found"; one it looked for and could not
/// settle is [`Catch::Undecided`].
///
/// # Errors
/// A mesh body; a pull with no direction or not finite; work stopped or past its bound.
pub fn pull_side_facts(b: &Body, pull: &Pull) -> Result<Vec<FaceFacts>> {
    let _span = solidcraft_profile::span("kernel", "pull_side_facts");
    let brep = b.scx()?;
    let (mut budget, stop) = crate::body::work();
    let found =
        scx_bodyq::pull_side_facts(brep, &scx_pull(pull), &mut budget, &stop).map_err(|e| crate::body::bodyq_error("the faces against a pull", e))?;
    let index = |f| b.face_index(f).ok_or_else(|| crate::KernelError::Internal("the faces against a pull: a face the body does not have".into()));
    let mut facts = Vec::with_capacity(found.len());
    for p in &found {
        let tangent = p.tangent.iter().map(|t| Ok(Tangent { face: index(t.face)?, shares_edge: t.shares_edge })).collect::<Result<Vec<_>>>()?;
        facts.push((
            index(p.face)?,
            FaceFacts {
                lie: lie_of(p.lie),
                shape: shape_of(brep, p.face),
                normals: p.normals,
                catch: catch_of(&p.catch),
                tangent,
                unresolved: Vec::new(),
                plane: p.plane.map(index).transpose()?,
                full_round: p.full_round,
            },
        ));
    }
    facts.sort_by_key(|(i, _)| *i);
    if facts.iter().map(|(i, _)| *i).ne(0..b.face_count()) {
        return Err(crate::KernelError::Internal("the faces against a pull: not one answer for each face".into()));
    }
    Ok(facts.into_iter().map(|(_, f)| f).collect())
}

/// scx's word for how a surface lies against a pull, as the interface's.
fn lie_of(lie: scx_bodyq::Lie) -> Lie {
    match lie {
        scx_bodyq::Lie::Along => Lie::Along,
        scx_bodyq::Lie::Across => Lie::Across,
        scx_bodyq::Lie::CutThroughAxis => Lie::CutThroughAxis,
        scx_bodyq::Lie::RoundAcross => Lie::RoundAcross,
        _ => Lie::Other,
    }
}

/// What keeps a face from pulling free, as the interface says it. A word a newer scx adds is one
/// nothing here can read, so it is not [`Catch::Free`].
fn catch_of(catch: &scx_bodyq::Catch) -> Catch {
    match catch {
        scx_bodyq::Catch::Free | scx_bodyq::Catch::NotRead => Catch::Free,
        scx_bodyq::Catch::Overhang { .. } => Catch::Overhang,
        scx_bodyq::Catch::Hole => Catch::Hole,
        scx_bodyq::Catch::FacesBack { .. } => Catch::FacesBack,
        _ => Catch::Undecided,
    }
}

/// The kind of surface face `f` of `brep` lies on, as the body holds it (a round held as a
/// spline is [`Shape::Other`]).
fn shape_of(brep: &scx_brep::Brep, f: scx_brep::FaceId) -> Shape {
    use scx_surface::SurfaceKind as K;
    match brep.face(f).map(|f| K::of(f.surface())) {
        Some(K::Plane) => Shape::Plane,
        Some(K::Cylinder) => Shape::Cylinder,
        Some(K::Cone) => Shape::Cone,
        Some(K::Sphere) => Shape::Sphere,
        Some(K::Torus) => Shape::Torus,
        _ => Shape::Other,
    }
}

/// Whether [`pull_side_facts`] reads from two faces' surfaces alone, both ways, if they are
/// tangent along an edge they share: a plane with a cylinder or a torus, and two faces of one
/// kind (two planes, two pieces of a split round), which it never calls tangent. Any other pair
/// (a spline or a blend, a cone, a sphere, a cylinder run into a tube's bend) has to be asked.
fn tangency_read(a: Shape, b: Shape) -> bool {
    (a != Shape::Other && a == b) || matches!((a, b), (Shape::Plane, Shape::Cylinder | Shape::Torus) | (Shape::Cylinder | Shape::Torus, Shape::Plane))
}

/// The angle (radians) below which two faces' normals along an edge are one direction: the angle
/// [`pull_side_facts`]'s own tangent faces are read to (a cosine within 1e-7 of 1).
const TANGENT_ALONG: f64 = 4.472136e-4;

/// Asks, for each face of `b` in `faces` and each of `beside` it shares an edge with, whether the
/// two are tangent along an edge, where `facts` ([`pull_side_facts`]'s) doesn't say: a pair
/// proved tangent along one whole edge is added to the face's [`FaceFacts::tangent`], and one
/// neither proved so nor proved to meet at an angle on every edge to its
/// [`FaceFacts::unresolved`].
///
/// # Errors
/// A mesh body; the work stopped.
pub fn settle_tangent(
    b: &Body,
    facts: &mut [FaceFacts],
    faces: &std::collections::BTreeSet<usize>,
    beside: &std::collections::BTreeSet<usize>,
) -> Result<()> {
    if faces.is_empty() || beside.is_empty() {
        return Ok(());
    }
    let brep = b.scx()?;
    let topology = b.topology();
    // What the edges asked of each pair said so far: `true` a proof that they are tangent, `false`
    // no answer. A pair whose every edge is proved to meet at an angle is not listed.
    let mut said: std::collections::BTreeMap<(usize, usize), bool> = std::collections::BTreeMap::new();
    for e in 0..topology.edge_count() {
        let &[f, g] = topology.edge_faces(e).as_slice() else { continue };
        for (face, other) in [(f, g), (g, f)] {
            if !faces.contains(&face) || !beside.contains(&other) || said.get(&(face, other)) == Some(&true) {
                continue;
            }
            let (Some(a), Some(c)) = (facts.get(face), facts.get(other)) else { continue };
            if tangency_read(a.shape, c.shape) || a.tangent.iter().any(|t| t.face == other && t.shares_edge) {
                continue;
            }
            let (mut budget, stop) = crate::body::work();
            match scx_bodyq::tangent_all_along(brep, b.edge_id(e)?, TANGENT_ALONG, &mut budget, &stop) {
                Ok(scx_bodyq::Tangency::Tangent { .. }) => {
                    said.insert((face, other), true);
                }
                Ok(scx_bodyq::Tangency::NotTangent { .. }) => {}
                Err(scx_bodyq::BodyqError::Cancelled) => {
                    return Err(crate::KernelError::Stopped("deciding whether two faces are tangent: stopped".into()));
                }
                // Undecided, a surface scx doesn't read across an edge, or its work bound.
                Ok(_) | Err(_) => {
                    said.entry((face, other)).or_insert(false);
                }
            }
        }
    }
    for ((face, other), tangent) in said {
        let Some(f) = facts.get_mut(face) else { continue };
        if tangent {
            f.tangent.push(Tangent { face: other, shares_edge: true });
        } else {
            f.unresolved.push(other);
        }
    }
    Ok(())
}

/// Whether each face of `b` in `faces` (its face order) has an outward normal that turns more
/// than `angle` (radians) from `pull`'s direction anywhere on it, in order ([`NormalsPast`]).
///
/// # Errors
/// A mesh body, a face the body does not have, a pull with no direction, an angle past a half
/// turn; work stopped or past its bound.
pub fn normals_past(b: &Body, faces: &[usize], pull: &Pull, angle: f64) -> Result<Vec<NormalsPast>> {
    let _span = solidcraft_profile::span("kernel", "normals_past");
    let brep = b.scx()?;
    let ids = faces.iter().map(|&f| b.face_id(f)).collect::<Result<Vec<_>>>()?;
    let (mut budget, stop) = crate::body::work();
    let found = scx_bodyq::normals_past(brep, &ids, scx_pull(pull).direction, angle, &mut budget, &stop)
        .map_err(|e| crate::body::bodyq_error("a face's normals against a pull", e))?;
    Ok(found
        .into_iter()
        .map(|n| match n {
            scx_bodyq::NormalsPast::Somewhere { point, .. } => NormalsPast::Somewhere { point: Vec3::new(point.x, point.y, point.z) },
            scx_bodyq::NormalsPast::Nowhere => NormalsPast::Nowhere,
            scx_bodyq::NormalsPast::Unknown => NormalsPast::Unknown,
        })
        .collect())
}

/// The faces of `b` in the plane `pull` starts from, by the way each faces.
///
/// # Errors
/// A mesh body; a pull with no direction or not finite.
pub fn faces_on_pull_plane(b: &Body, pull: &Pull) -> Result<PlaneFaces> {
    let found = scx_bodyq::faces_on_pull_plane(b.scx()?, &scx_pull(pull)).map_err(|e| crate::body::bodyq_error("the faces in a pull's plane", e))?;
    let looks = |along: bool| found.iter().filter(|f| f.along == Some(along)).count();
    Ok(PlaneFaces { count: found.len(), along: looks(true), against: looks(false) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BoolOp, boolean, cylinder, torus};
    use solidcraft_math::det::DetMath as _;

    /// A line meets a box when it passes through it or along a side, never when it passes by, and
    /// never an empty box or a zero direction.
    #[test]
    fn a_line_meets_a_box_it_passes_through() {
        let b = Aabb3 { min: Vec3::new(0.0, 0.0, 0.0), max: Vec3::new(20.0, 20.0, 20.0) };
        assert!(super::line_meets_box(&b, Vec3::new(10.0, 10.0, -50.0), Vec3::Z), "upright through the middle");
        assert!(super::line_meets_box(&b, Vec3::new(-5.0, 10.0, 10.0), Vec3::new(1.0, 1.0, 0.0)), "slanted through");
        assert!(super::line_meets_box(&b, Vec3::new(20.0, 10.0, 0.0), Vec3::Z), "along a side");
        assert!(!super::line_meets_box(&b, Vec3::new(30.0, 10.0, 0.0), Vec3::Z), "beside it");
        // A millionth of the box's size beyond a side still counts, a ten-thousandth does not.
        assert!(super::line_meets_box(&b, Vec3::new(20.00001, 10.0, 0.0), Vec3::Z), "just past a side");
        assert!(!super::line_meets_box(&b, Vec3::new(20.002, 10.0, 0.0), Vec3::Z), "clear of a side");
        assert!(!super::line_meets_box(&b, Vec3::new(10.0, 10.0, 0.0), Vec3::ZERO) && !super::line_meets_box(&Aabb3::EMPTY, Vec3::ZERO, Vec3::Z));
    }

    /// The selected sides of nested cylinders are their radii apart; whole-body distance
    /// would instead see coincident caps. Both witnesses belong to the selected surfaces.
    #[test]
    fn selected_cylinder_faces_measure_their_exact_gap() {
        let a = cylinder(Vec3::ZERO, Vec3::Z, 20.0, 5.0).unwrap();
        let b = cylinder(Vec3::ZERO, Vec3::Z, 35.0, 5.0).unwrap();
        let side = |b: &Body| {
            (0..b.face_count()).filter(|&f| matches!(crate::face_surface(b, f), Some(crate::FaceSurface::Cylinder { .. }))).collect::<Vec<_>>()
        };
        let (af, bf) = (side(&a), side(&b));
        assert!(!af.is_empty() && !bf.is_empty());
        let c = crate::faces_closest(&a, &af, &b, &bf).unwrap().unwrap();
        assert!(c.exact && (c.distance - 15.0).abs() < 1e-9, "{c:?}");
        assert!((c.from.x.det_hypot(c.from.y) - 20.0).abs() < 1e-9 && (c.to.x.det_hypot(c.to.y) - 35.0).abs() < 1e-9, "{c:?}");
    }

    /// The mass properties alone are [`measure`]'s, to the bit; and on a curved intersection
    /// they are the textbook ones.
    #[test]
    fn mass_alone_is_the_full_measure() {
        let ring = torus(Vec3::ZERO, 10.0, 2.0).unwrap();
        let post = cylinder(Vec3::new(10.0, 0.0, -5.0), Vec3::Z, 1.5, 10.0).unwrap();
        let shared = boolean(&ring, &post, BoolOp::Intersect).unwrap().unwrap();
        for b in [&ring, &shared] {
            let (full, mass) = (measure(b).unwrap(), measure_mass(b).unwrap());
            assert_eq!(full.volume.to_bits(), mass.volume.to_bits());
            assert_eq!(full.area.to_bits(), mass.area.to_bits());
            assert_eq!(full.centroid, mass.centroid);
            assert_eq!((full.bbox.min, full.bbox.max), (mass.bbox.min, mass.bbox.max));
        }
        let want = 2.0 * std::f64::consts::PI.det_powi(2) * 10.0 * 4.0;
        let got = measure_mass(&ring).unwrap().volume;
        assert!((got - want).abs() < 1e-3 * want, "{got} against {want}");
        assert!(measure(&ring).unwrap().merged.faces > 0);
    }

    /// A box's reach along a plane's normal, from the plane: away from the origin, and on a
    /// plane whose normal is not a world axis's direction (its world box would overstate it).
    #[test]
    fn levels_along_a_plane_are_the_bodys_own() {
        let block = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let raised = solidcraft_values::Plane { origin: Vec3::new(3.0, 4.0, 5.0), ..solidcraft_values::Plane::XY };
        let [lo, hi] = levels_along(&block, &raised).unwrap();
        assert!((lo + 5.0).abs() < 1e-9 && (hi - 5.0).abs() < 1e-9, "{lo} {hi}");
        // A plane through the origin whose normal is (1, 1, 0)/sqrt 2: the box's corners reach
        // from 0 to 20/sqrt 2 along it.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let tilted = solidcraft_values::Plane { origin: Vec3::ZERO, x: Vec3::new(0.0, 0.0, 1.0), y: Vec3::new(s, -s, 0.0) };
        assert!((tilted.normal() - Vec3::new(s, s, 0.0)).len() < 1e-12, "{:?}", tilted.normal());
        let [lo, hi] = levels_along(&block, &tilted).unwrap();
        assert!(lo.abs() < 1e-9 && (hi - 20.0 * s).abs() < 1e-9, "{lo} {hi}");
    }

    /// A body's exact box is measured once and its clones share it; a moved copy is a new body
    /// and measures its own.
    #[test]
    fn exact_box_is_kept_per_record() {
        let post = cylinder(Vec3::ZERO, Vec3::Z, 1.5, 10.0).unwrap();
        let clone = post.clone();
        let first = post.exact_bounds().unwrap();
        assert_eq!(*clone.bounds.lock().unwrap(), Some(first));
        assert_eq!(clone.exact_bounds().unwrap(), first);
        let moved = transform(&post, Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        let b = moved.exact_bounds().unwrap();
        assert!((b.min.x - first.min.x - 5.0).abs() < 1e-9 && (b.max.x - first.max.x - 5.0).abs() < 1e-9, "{b:?} against {first:?}");
    }

    /// A tool whose vertices' box meets the body's is not apart from it, and neither exact box is
    /// measured to show it (a pattern's every cut asked for its target's, ever more holes); tools
    /// whose vertices' boxes do not meet are judged by the exact boxes, as before.
    #[test]
    fn a_tool_among_the_bodys_vertices_is_not_apart_without_measuring() {
        let plate = crate::box_solid(Vec3::ZERO, Vec3::new(200.0, 100.0, 1.0)).unwrap();
        let pin = crate::box_solid(Vec3::new(4.0, 4.0, -2.0), Vec3::new(6.0, 6.0, 2.0)).unwrap();
        assert!(!crate::apart(&plate, &pin).unwrap());
        assert_eq!(*plate.bounds.lock().unwrap(), None);
        assert_eq!(*pin.bounds.lock().unwrap(), None);
        // Clear of the plate: the exact boxes show it, measured as before.
        let far = crate::box_solid(Vec3::new(300.0, 0.0, 0.0), Vec3::new(310.0, 10.0, 1.0)).unwrap();
        assert!(crate::apart(&plate, &far).unwrap());
        assert!(plate.bounds.lock().unwrap().is_some());
    }

    /// Bodies whose vertices' boxes meet are not joined apart, and no exact box is measured to
    /// show it (a Combine join onto a rounded spline body measured it for tens of seconds);
    /// bodies whose vertices' boxes do not meet are judged by the exact boxes, as before.
    #[test]
    fn bodies_among_each_others_vertices_are_not_joined_apart_without_measuring() {
        let plate = crate::box_solid(Vec3::ZERO, Vec3::new(200.0, 100.0, 1.0)).unwrap();
        let on_top = crate::box_solid(Vec3::new(10.0, 10.0, 1.0), Vec3::new(20.0, 20.0, 5.0)).unwrap();
        let far = crate::box_solid(Vec3::new(300.0, 0.0, 0.0), Vec3::new(310.0, 10.0, 1.0)).unwrap();
        assert!(crate::union_apart(&[plate.clone(), far.clone(), on_top.clone()]).unwrap().is_none());
        assert_eq!(*plate.bounds.lock().unwrap(), None);
        assert_eq!(*on_top.bounds.lock().unwrap(), None);
        assert_eq!(*far.bounds.lock().unwrap(), None);
        // Clear of each other: the exact boxes show it, measured as before, and they are joined.
        let joined = crate::union_apart(&[plate.clone(), far.clone()]).unwrap().expect("apart");
        assert_eq!(joined.lumps().map_or(0, |l| l.len()), 2);
        assert!(plate.bounds.lock().unwrap().is_some() && far.bounds.lock().unwrap().is_some());
    }

    /// Overlapping cylinders whose only vertices lie on distant seams are still rejected by
    /// `union_apart` using their analytic circle edges, without measuring any exact box.
    #[test]
    fn overlapping_cylinders_are_not_joined_apart_without_measuring() {
        let a = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
        let b = cylinder(Vec3::new(6.0, 0.0, 0.0), Vec3::Z, 5.0, 10.0).unwrap();
        assert!(crate::union_apart(&[a.clone(), b.clone()]).unwrap().is_none());
        assert_eq!(*a.bounds.lock().unwrap(), None);
        assert_eq!(*b.bounds.lock().unwrap(), None);
    }

    /// Contact tests mesh neither body: clearly apart bodies are told from their exact boxes, and
    /// a pair just past the contact gap from its exact faces.
    #[test]
    fn meets_rejects_apart_bodies_without_meshing() {
        let a = crate::box_solid(Vec3::ZERO, Vec3::new(10.0, 10.0, 10.0)).unwrap().keeping_meshes();
        let far = crate::box_solid(Vec3::new(50.0, 0.0, 0.0), Vec3::new(60.0, 10.0, 10.0)).unwrap().keeping_meshes();
        // Size is ~17.32, so `tol = size * 1e-4 ≈ 0.00173` and `gap = 2 * tol ≈ 0.00346`: boxes
        // 0.005 apart do not touch.
        let near_chord = crate::box_solid(Vec3::new(10.005, 0.0, 0.0), Vec3::new(20.005, 10.0, 10.0)).unwrap().keeping_meshes();
        let touching = crate::box_solid(Vec3::new(10.0, 0.0, 0.0), Vec3::new(20.0, 10.0, 10.0)).unwrap().keeping_meshes();
        assert!(!a.meets(&far).unwrap());
        assert_eq!(a.meets_each(std::slice::from_ref(&far)).unwrap(), vec![false]);
        assert_eq!(a.cached_mesh_count(), 0);
        assert_eq!(far.cached_mesh_count(), 0);
        assert!(!a.meets(&near_chord).unwrap());
        assert_eq!(a.cached_mesh_count(), 0, "a contact is decided on the exact faces");
        assert!(a.meets(&touching).unwrap());
        assert_eq!(a.cached_mesh_count(), 0);
        assert_eq!(near_chord.cached_mesh_count(), 0);
        assert_eq!(touching.cached_mesh_count(), 0);
        assert_eq!(a.meets_each(&[near_chord]).unwrap(), vec![false]);
        assert_eq!(a.cached_mesh_count(), 0, "the batch uses the same exact query as the pair");
        assert_eq!(a.meets_each(&[far, touching]).unwrap(), vec![false, true]);
    }

    /// A cube 1000 mm from the origin with one 0.5 mm² facet left out: about the box's centre
    /// the sums miss a cone of that facet to the centre (0.08 %), where about the origin they are
    /// 17 % over. Closed, it measures the same about either.
    // A body's measured volume does not depend on where it sits: the same revolved ring of cones
    // and cylinders, moved far from the origin, measures what it measures at the origin.
    use crate::{revolve, transform};
    use solidcraft_values::{Loop2, Plane, Region2, Vec2};
    use std::f64::consts::{PI, TAU};

    /// Ring cross-section in (radius, height): cones top and bottom, cylinders inside and out.
    const PROFILE: [(f64, f64); 6] = [(5.0, 0.0), (9.0, 0.0), (11.0, 2.0), (11.0, 6.0), (8.0, 8.0), (5.0, 8.0)];

    /// Pappus: 2π × the section's first moment about the axis.
    fn ring_volume() -> f64 {
        let mut moment6 = 0.0;
        for (i, &(x0, y0)) in PROFILE.iter().enumerate() {
            let (x1, y1) = PROFILE[(i + 1) % PROFILE.len()];
            moment6 += (x0 + x1) * (x0 * y1 - x1 * y0);
        }
        TAU * moment6 / 6.0
    }

    fn revolved(plane: &Plane, pts: &[Vec2]) -> Body {
        let region = Region2 { outer: Loop2::polygon(pts), holes: vec![] };
        revolve(plane, &[region], Vec2::ZERO, Vec2::Y, TAU).unwrap().pop().unwrap()
    }

    fn rel(a: f64, b: f64) -> f64 {
        (a - b).abs() / b.abs()
    }

    #[test]
    fn ring_volume_does_not_depend_on_placement() {
        let pts: Vec<Vec2> = PROFILE.iter().map(|&(r, z)| Vec2::new(r, z)).collect();
        let base = revolved(&Plane::XZ, &pts);
        let at_origin = measure(&base).unwrap();
        assert!(rel(at_origin.volume, ring_volume()) < 1e-4, "{} vs {}", at_origin.volume, ring_volume());
        for d in [100.0, 1000.0, 10000.0] {
            for axis in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::new(1.0, 1.0, 1.0)] {
                let m = measure(&transform(&base, axis * d, Vec3::ZERO, Vec3::Z, 0.0).unwrap()).unwrap();
                assert!(rel(m.volume, at_origin.volume) < 1e-6, "moved {d} along {axis:?}: {} vs {}", m.volume, at_origin.volume);
                let off = m.centroid - at_origin.centroid - axis * d;
                assert!(off.len() < 1e-6 * d, "centroid moved {d} along {axis:?}: off by {off:?}");
            }
        }
    }

    #[test]
    fn cylinder_and_cone_volumes_far_from_the_origin() {
        let (r, h) = (7.0, 12.0);
        // A frustum, radii 7 and 3, height 10: πh/3 (R² + Rr + r²).
        let frustum = [Vec2::new(0.0, 0.0), Vec2::new(7.0, 0.0), Vec2::new(3.0, 10.0), Vec2::new(0.0, 10.0)];
        let cone_volume = PI * 10.0 / 3.0 * (49.0 + 21.0 + 9.0);
        for at in [Vec3::ZERO, Vec3::new(5000.0, -3000.0, 8000.0)] {
            let cyl = measure(&cylinder(at, Vec3::Z, r, h).unwrap()).unwrap();
            assert!(rel(cyl.volume, PI * r * r * h) < 5e-4, "cylinder at {at:?}: {}", cyl.volume);
            let cone = measure(&revolved(&Plane { origin: at, ..Plane::XZ }, &frustum)).unwrap();
            assert!(rel(cone.volume, cone_volume) < 5e-4, "frustum at {at:?}: {} vs {cone_volume}", cone.volume);
        }
    }

    /// Adds a STEP entity and returns its id.
    fn ent(ents: &mut Vec<String>, e: String) -> usize {
        ents.push(e);
        ents.len()
    }

    fn placement(ents: &mut Vec<String>, origin: [f64; 3], axis: [f64; 3], reference: [f64; 3]) -> usize {
        let o = ent(ents, format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", origin[0], origin[1], origin[2]));
        let z = ent(ents, format!("DIRECTION('',({:?},{:?},{:?}))", axis[0], axis[1], axis[2]));
        let x = ent(ents, format!("DIRECTION('',({:?},{:?},{:?}))", reference[0], reference[1], reference[2]));
        ent(ents, format!("AXIS2_PLACEMENT_3D('',#{o},#{z},#{x})"))
    }

    /// A 3 x 10 x 3 block (x 0..3, y 0..10, z 0..3) whose top is a cylinder of radius 10⁶ about an
    /// axis along x, so the top bows up 12.5 nm; its top edges are arcs of full circles, as an
    /// exporter writes a large-radius face. The loose box of such an arc holds the circle's whole
    /// quarter spans, a million millimetres off. The centre of mass was z = 6.75, outside the block
    /// (#17361): it is the block's, to the bow.
    #[test]
    fn a_large_radius_face_s_centre_of_mass_is_inside_the_body() {
        let (l, w, h, r) = (3.0_f64, 10.0_f64, 3.0_f64, 1.0e6_f64);
        let zc = h - r;
        let zt = zc + (r * r - w * w / 4.0).sqrt();
        let mut e = Vec::new();
        let corners = [[0.0, 0.0, 0.0], [l, 0.0, 0.0], [l, w, 0.0], [0.0, w, 0.0], [0.0, 0.0, zt], [l, 0.0, zt], [l, w, zt], [0.0, w, zt]];
        let mut v = Vec::new();
        for c in corners {
            let p = ent(&mut e, format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", c[0], c[1], c[2]));
            v.push(ent(&mut e, format!("VERTEX_POINT('',#{p})")));
        }
        // edges by their vertices (1-based corners); the two arcs run from y = 10 to y = 0
        let edge = |e: &mut Vec<String>, a: usize, b: usize, arc_at: Option<f64>| {
            let curve = match arc_at {
                Some(x) => {
                    let ax = placement(e, [x, w / 2.0, zc], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
                    ent(e, format!("CIRCLE('',#{ax},{r:?})"))
                }
                None => {
                    let (pa, pb) = (corners[a - 1], corners[b - 1]);
                    let d = [pb[0] - pa[0], pb[1] - pa[1], pb[2] - pa[2]];
                    let n = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
                    let o = ent(e, format!("CARTESIAN_POINT('',({:?},{:?},{:?}))", pa[0], pa[1], pa[2]));
                    let dd = ent(e, format!("DIRECTION('',({:?},{:?},{:?}))", d[0] / n, d[1] / n, d[2] / n));
                    let vec = ent(e, format!("VECTOR('',#{dd},1.0)"));
                    ent(e, format!("LINE('',#{o},#{vec})"))
                }
            };
            ent(e, format!("EDGE_CURVE('',#{},#{},#{curve},.T.)", v[a - 1], v[b - 1]))
        };
        let ends = [
            (1, 2, None),
            (2, 3, None),
            (3, 4, None),
            (4, 1, None),
            (1, 5, None),
            (2, 6, None),
            (3, 7, None),
            (4, 8, None),
            (5, 6, None),
            (7, 8, None),
            (8, 5, Some(0.0)),
            (7, 6, Some(l)),
        ];
        let mut edges = Vec::new();
        for (a, b, arc) in ends {
            edges.push(edge(&mut e, a, b, arc));
        }
        // each face: its loop (edge number, same sense) counter-clockwise about its outward normal
        let face = |e: &mut Vec<String>, lp: &[(usize, bool)], surface: usize| {
            let mut uses = Vec::new();
            for &(i, same) in lp {
                uses.push(format!("#{}", ent(e, format!("ORIENTED_EDGE('',*,*,#{},.{}.)", edges[i - 1], if same { "T" } else { "F" }))));
            }
            let lo = ent(e, format!("EDGE_LOOP('',({}))", uses.join(",")));
            let bound = ent(e, format!("FACE_OUTER_BOUND('',#{lo},.T.)"));
            ent(e, format!("ADVANCED_FACE('',(#{bound}),#{surface},.T.)"))
        };
        let plane = |e: &mut Vec<String>, o: [f64; 3], n: [f64; 3], x: [f64; 3]| {
            let ax = placement(e, o, n, x);
            ent(e, format!("PLANE('',#{ax})"))
        };
        let mut faces = Vec::new();
        let s = plane(&mut e, [0.0; 3], [0.0, 0.0, -1.0], [1.0, 0.0, 0.0]);
        faces.push(face(&mut e, &[(4, false), (3, false), (2, false), (1, false)], s));
        let s = plane(&mut e, [0.0; 3], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]);
        faces.push(face(&mut e, &[(1, true), (6, true), (9, false), (5, false)], s));
        let s = plane(&mut e, [0.0, w, 0.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
        faces.push(face(&mut e, &[(3, true), (8, true), (10, false), (7, false)], s));
        let s = plane(&mut e, [0.0; 3], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        faces.push(face(&mut e, &[(5, true), (11, false), (8, false), (4, true)], s));
        let s = plane(&mut e, [l, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        faces.push(face(&mut e, &[(2, true), (7, true), (12, true), (6, false)], s));
        let ax = placement(&mut e, [0.0, w / 2.0, zc], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let s = ent(&mut e, format!("CYLINDRICAL_SURFACE('',#{ax},{r:?})"));
        faces.push(face(&mut e, &[(9, true), (12, false), (10, true), (11, true)], s));
        let list: Vec<String> = faces.iter().map(|f| format!("#{f}")).collect();
        let shell = ent(&mut e, format!("CLOSED_SHELL('',({}))", list.join(",")));
        let solid = ent(&mut e, format!("MANIFOLD_SOLID_BREP('Strip',#{shell})"));
        ent(&mut e, format!("SHAPE_REPRESENTATION('',(#{solid}),$)"));
        let mut text = String::from(
            "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION((''),'2;1');\nFILE_NAME('t','',(''),(''),'','hand','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }'));\nENDSEC;\nDATA;\n",
        );
        for (i, x) in e.iter().enumerate() {
            text.push_str(&format!("#{}={x};\n", i + 1));
        }
        text.push_str("ENDSEC;\nEND-ISO-10303-21;\n");

        let imp = crate::step_import(&text).unwrap();
        assert_eq!(imp.bodies.len(), 1, "{:?}", imp.warnings);
        assert!(imp.bodies[0].closed, "{:?}", imp.warnings);
        let m = measure(&imp.bodies[0].body).unwrap();
        // The block less a sliver under the bow: its centre is (1.5, 5, 1.5) to the bow's height.
        let bow = h - zt;
        assert!(rel(m.volume, l * w * h) < bow, "volume {}", m.volume);
        let off = m.centroid - Vec3::new(l / 2.0, w / 2.0, h / 2.0);
        assert!(off.len() < bow, "centre of mass {:?}, off by {off:?}", m.centroid);
    }

    /// Parallel [`measure_many`] matches sequential [`measure`] bit-for-bit on empty, single,
    /// and multi-body mixes of B-rep solids and mesh bodies, preserving exact input order.
    #[test]
    fn measure_many_matches_sequential_bit_for_bit() {
        assert!(measure_many(&[]).is_empty());

        let single = crate::box_solid(Vec3::ZERO, Vec3::new(3.0, 4.0, 5.0)).unwrap();
        let single_seq = measure(&single).unwrap();
        let single_par = measure_many(&[&single]).pop().unwrap().unwrap();
        assert_eq!(single_seq.volume.to_bits(), single_par.volume.to_bits());
        assert_eq!(single_seq.area.to_bits(), single_par.area.to_bits());

        // Build two independent sets of fresh (uncached) bodies so neither set warms the other.
        let build_set = || -> Vec<Body> {
            let mut out = Vec::new();
            for i in 0..6 {
                let d = f64::from(i + 1);
                out.push(crate::box_solid(Vec3::new(d * 10.0, d, 0.0), Vec3::new(d * 10.0 + d + 2.0, d + 3.0, d + 1.0)).unwrap());
            }
            for i in 0..5 {
                let d = f64::from(i + 1);
                out.push(cylinder(Vec3::new(0.0, d * 15.0, 0.0), Vec3::Z, 1.5 + 0.5 * d, 4.0 + d).unwrap());
            }
            out.push(torus(Vec3::new(50.0, -20.0, 5.0), 8.0, 2.0).unwrap());
            let mesh_pts = [
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(4.0, 0.0, 0.0),
                Vec3::new(4.0, 3.0, 0.0),
                Vec3::new(0.0, 3.0, 0.0),
                Vec3::new(0.0, 0.0, 2.0),
                Vec3::new(4.0, 0.0, 2.0),
                Vec3::new(4.0, 3.0, 2.0),
                Vec3::new(0.0, 3.0, 2.0),
            ];
            let mesh_tris =
                [[0, 2, 1], [0, 3, 2], [4, 5, 6], [4, 6, 7], [0, 1, 5], [0, 5, 4], [2, 3, 7], [2, 7, 6], [0, 4, 7], [0, 7, 3], [1, 2, 6], [1, 6, 5]];
            out.push(crate::mesh_body(&mesh_pts, &mesh_tris).unwrap());
            out
        };
        let seq_bodies = build_set();
        let par_bodies = build_set();
        let seq: Vec<BodyMeasure> = seq_bodies.iter().map(|b| measure(b).unwrap()).collect();
        let par_refs: Vec<&Body> = par_bodies.iter().collect();
        let par: Vec<BodyMeasure> = measure_many(&par_refs).into_iter().map(Result::unwrap).collect();
        assert_eq!(seq.len(), par.len());
        for (i, (a, b)) in seq.iter().zip(&par).enumerate() {
            assert_eq!(a.volume.to_bits(), b.volume.to_bits(), "volume mismatch at {i}");
            assert_eq!(a.area.to_bits(), b.area.to_bits(), "area mismatch at {i}");
            assert_eq!(
                (a.centroid.x.to_bits(), a.centroid.y.to_bits(), a.centroid.z.to_bits()),
                (b.centroid.x.to_bits(), b.centroid.y.to_bits(), b.centroid.z.to_bits()),
                "centroid mismatch at {i}"
            );
            assert_eq!(
                (a.bbox.min.x.to_bits(), a.bbox.min.y.to_bits(), a.bbox.min.z.to_bits()),
                (b.bbox.min.x.to_bits(), b.bbox.min.y.to_bits(), b.bbox.min.z.to_bits()),
                "bbox.min mismatch at {i}"
            );
            assert_eq!(
                (a.bbox.max.x.to_bits(), a.bbox.max.y.to_bits(), a.bbox.max.z.to_bits()),
                (b.bbox.max.x.to_bits(), b.bbox.max.y.to_bits(), b.bbox.max.z.to_bits()),
                "bbox.max mismatch at {i}"
            );
            assert_eq!((a.faces, a.edges, a.vertices, a.shells), (b.faces, b.edges, b.vertices, b.shells), "counts mismatch at {i}");
            assert_eq!(a.merged, b.merged, "merged counts mismatch at {i}");
            assert_eq!(a.measured_by, b.measured_by, "measured_by mismatch at {i}");
            assert_eq!(a.notes, b.notes, "notes mismatch at {i}");
        }
    }

    /// Parallel [`measure_mass_many`] matches sequential [`measure_mass`] bit-for-bit, propagates
    /// per-body errors at their exact indices without disrupting sibling bodies, and honours
    /// cooperative watch cancellation.
    #[test]
    fn measure_mass_many_matches_sequential_bit_for_bit_and_propagates_errors() {
        assert!(measure_mass_many(&[]).is_empty());

        let one = cylinder(Vec3::ZERO, Vec3::Z, 3.0, 8.0).unwrap();
        let one_seq = measure_mass(&one).unwrap();
        let one_par = measure_mass_many(&[&one]).pop().unwrap().unwrap();
        assert_eq!(one_seq.volume.to_bits(), one_par.volume.to_bits());
        assert_eq!(one_seq.area.to_bits(), one_par.area.to_bits());

        let mesh = crate::mesh_body(&[Vec3::ZERO, Vec3::new(2.0, 0.0, 0.0), Vec3::new(0.0, 2.0, 0.0)], &[[0, 1, 2]]).unwrap();
        // A body with no B-rep and no mesh: scx has nothing to measure.
        let broken = Body::bare(None, None);
        let ok_a = crate::box_solid(Vec3::ZERO, Vec3::new(5.0, 6.0, 7.0)).unwrap();
        let ok_b = cylinder(Vec3::new(10.0, 0.0, 0.0), Vec3::Z, 2.5, 9.0).unwrap();
        let refs = [&ok_a, &broken, &mesh, &ok_b];
        let seq: Vec<Result<MassMeasure>> = refs.iter().map(|b| measure_mass(b)).collect();
        // Fresh uncached clones for the parallel run.
        let ok_a2 = crate::box_solid(Vec3::ZERO, Vec3::new(5.0, 6.0, 7.0)).unwrap();
        let ok_b2 = cylinder(Vec3::new(10.0, 0.0, 0.0), Vec3::Z, 2.5, 9.0).unwrap();
        let par = measure_mass_many(&[&ok_a2, &broken, &mesh, &ok_b2]);
        assert_eq!(par.len(), 4);
        assert!(par[1].is_err(), "error body must stay an error at index 1");
        for i in [0, 2, 3] {
            let a = seq[i].as_ref().unwrap();
            let b = par[i].as_ref().unwrap();
            assert_eq!(a.volume.to_bits(), b.volume.to_bits(), "volume mismatch at {i}");
            assert_eq!(a.area.to_bits(), b.area.to_bits(), "area mismatch at {i}");
            assert_eq!(
                (a.centroid.x.to_bits(), a.centroid.y.to_bits(), a.centroid.z.to_bits()),
                (b.centroid.x.to_bits(), b.centroid.y.to_bits(), b.centroid.z.to_bits()),
                "centroid mismatch at {i}"
            );
            assert_eq!((a.bbox.min, a.bbox.max), (b.bbox.min, b.bbox.max), "bbox mismatch at {i}");
            assert_eq!(a.measured_by, b.measured_by);
        }

        // Watch cancellation stops measurement cleanly.
        struct Cancelled;
        impl crate::watch::Watch for Cancelled {
            fn cancelled(&self) -> bool {
                true
            }
            fn progress(&self, _stage: &'static str, _done: usize, _total: usize) {}
        }
        let cancelled = crate::watch::watching(std::sync::Arc::new(Cancelled), || measure_mass_many(&[&ok_a2, &ok_b2]));
        assert!(cancelled.iter().all(|r| matches!(r, Err(crate::KernelError::Failed(m)) if m.contains("cancelled"))));
    }

    /// Mass properties are cached per record and shared by clones, while a rigid transform clears
    /// the cached mass properties so the moved body reports its new centroid.
    #[test]
    fn mass_properties_are_cached_per_record_and_reset_on_move() {
        let post = cylinder(Vec3::ZERO, Vec3::Z, 2.0, 10.0).unwrap();
        let clone = post.clone();
        assert!(post.mass.lock().unwrap().is_none());
        let first = measure_mass(&post).unwrap();
        assert!(clone.mass.lock().unwrap().is_some());
        let second = measure_mass(&clone).unwrap();
        assert_eq!(first.volume.to_bits(), second.volume.to_bits());
        assert_eq!(first.area.to_bits(), second.area.to_bits());
        assert_eq!(first.centroid, second.centroid);
        let moved = transform(&post, Vec3::new(12.0, -4.0, 3.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        assert!(moved.mass.lock().unwrap().is_none(), "moved body must compute its own centroid");
        let m = measure_mass(&moved).unwrap();
        assert!((m.centroid - (first.centroid + Vec3::new(12.0, -4.0, 3.0))).len() < 1e-9);
    }

    /// A volume for a message is measured once for a body and its clones, within the error it
    /// states, and is said with the digits that error leaves certain.
    ///
    /// Test change (decision 251): an error of 3 mm³ was said as "48019", whose last digits are not
    /// certain: 48016 to 48022 is all that is known. It is "about 48020" now.
    #[test]
    fn a_volume_to_say_is_measured_once_and_said_as_far_as_it_is_certain() {
        let post = cylinder(Vec3::ZERO, Vec3::Z, 2.0, 10.0).unwrap();
        let said = volume_to_say(&post).unwrap();
        assert!((said.volume - 40.0 * PI).abs() <= said.error.max(1e-9) && said.error <= 1e-7 * 40.0 * PI, "{said:?}");
        assert_eq!(said.text(), "125.664");
        assert!(post.mass.lock().unwrap().is_none(), "the area and the moments are not integrated for it");
        assert_eq!(post.clone().said_volume.get(), Some(&Ok(said)), "shared by clones");

        // One that was measured already is read back.
        let other = cylinder(Vec3::ZERO, Vec3::Z, 2.0, 10.0).unwrap();
        let exact = measure_mass(&other).unwrap().volume;
        assert_eq!(volume_to_say(&other).unwrap().volume.to_bits(), exact.to_bits());
        assert!(other.said_volume.get().is_none(), "not measured again");

        // One that took too much work stays without, and is not tried again.
        let hard = cylinder(Vec3::ZERO, Vec3::Z, 2.0, 10.0).unwrap();
        assert_eq!(volume_within(&hard, 10), Err(Unsaid::TooLong));
        hard.said_volume.set(Err(Unsaid::TooLong)).unwrap();
        assert_eq!(volume_to_say(&hard.clone()), Err(Unsaid::TooLong));

        let text = |volume: f64, error: f64| SaidVolume { volume, error }.text();
        assert_eq!(text(48019.0584, 0.0004), "48019.058");
        assert_eq!(text(48019.0584, 0.004), "48019.06");
        assert_eq!(text(48019.0584, 0.04), "48019.1");
        assert_eq!(text(48019.0584, 0.5), "48019");
        assert_eq!(text(48019.0584, 3.0), "about 48020");
        assert_eq!(text(48019.0584, 30.0), "about 48000");
    }

    /// A cube of 200 mm, measured as roughly as a message allows (1e-7 of 8,000,000 mm³), has an error
    /// past half a cubic millimetre: its last digit is not said as if it were known.
    #[test]
    fn a_large_volume_is_said_to_be_about_what_it_is() {
        let cube = crate::box_solid(Vec3::ZERO, Vec3::new(200.0, 200.0, 200.0)).unwrap();
        let said = volume_to_say(&cube).unwrap();
        assert!((said.volume - 8e6).abs() <= 0.8, "{said:?}");
        assert_eq!(SaidVolume { error: SAID_ACCURACY * said.volume, ..said }.text(), "about 8000000");
        assert_eq!(SaidVolume { volume: 7_999_997.2, error: 0.8 }.text(), "about 8000000");
    }

    /// What a cut took: a block 20 mm on a side less a 4 × 6 × 8 mm box strictly inside it is a
    /// closed void of 192 mm³, measured on the void's own faces (neither body's whole mass is
    /// integrated); a cut that also opens the block (a second box through its top) changes the
    /// outer shell too, and is measured as both bodies' volumes, the same number to the bit as
    /// their masses give.
    #[test]
    fn a_cuts_taken_volume_is_its_new_voids_or_the_difference_of_the_masses() {
        let block = || crate::box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 20.0)).unwrap();
        let inside = crate::box_solid(Vec3::new(5.0, 5.0, 5.0), Vec3::new(9.0, 11.0, 13.0)).unwrap();
        let before = block();
        let after = boolean(&before, &inside, BoolOp::Cut).unwrap().unwrap();
        assert!(after.shell_count() > before.shell_count(), "the cut leaves a void");
        let taken = cut_taken_volume(&before, &after).unwrap();
        assert!((taken - 192.0).abs() < 1e-6, "{taken}");
        assert!(!before.has_cached_mass() && !after.has_cached_mass(), "measured on the void alone");

        // A void and an opening at once: the outer shell changed as well.
        let through = crate::box_solid(Vec3::new(14.0, 14.0, 10.0), Vec3::new(16.0, 16.0, 25.0)).unwrap();
        let tools = crate::union_apart(&[inside, through]).unwrap().unwrap();
        let (before, after) = (block(), boolean(&block(), &tools, BoolOp::Cut).unwrap().unwrap());
        let taken = cut_taken_volume(&before, &after).unwrap();
        assert!((taken - (192.0 + 2.0 * 2.0 * 10.0)).abs() < 1e-6, "{taken}");
        let (was, now) = (block(), boolean(&block(), &tools, BoolOp::Cut).unwrap().unwrap());
        assert_eq!(taken.to_bits(), (measure_mass(&was).unwrap().volume - measure_mass(&now).unwrap().volume).to_bits());
    }

    /// A large closed void is measured on its own faces too: a cube 4 m on a side less a ball of
    /// radius 1 m in its middle. Enclosed to a fixed 1e-6 mm³, finer than a double reaches on a
    /// void this size, the enclosure ran to its cell cap (about 5 s) and both bodies' masses were
    /// measured after all; to [`MASS_ACCURACY`] of the void's volume it settles at once.
    #[test]
    fn a_large_voids_taken_volume_is_measured_on_the_void() {
        let r = 1000.0;
        let before = crate::box_solid(Vec3::ZERO, Vec3::new(4.0 * r, 4.0 * r, 4.0 * r)).unwrap();
        let ball = crate::sphere(Vec3::new(2.0 * r, 2.0 * r, 2.0 * r), r).unwrap();
        let after = boolean(&before, &ball, BoolOp::Cut).unwrap().unwrap();
        assert!(after.shell_count() > before.shell_count(), "the cut leaves a void");
        let taken = cut_taken_volume(&before, &after).unwrap();
        let ball = 4.0 / 3.0 * std::f64::consts::PI * r * r * r;
        assert!((taken - ball).abs() <= 1e-8 * ball, "{taken} against {ball}");
        assert!(!before.has_cached_mass() && !after.has_cached_mass(), "measured on the void alone");
    }

    /// Whether a face's normals turn past an angle, through the adapter (#35612): the loft of
    /// #35612's issue, between ellipses 30 × 20 at x = 0 and 20 × 12 at x = 100 (each four
    /// quarter conics, as a sketch's ellipse goes to the loft), pulled along +y. Its side (one
    /// freeform face round the whole body) faces back against the pull on its −y half, so a
    /// point past a quarter turn and 0.01° is found there; its flat end caps, square to the pull,
    /// are read from their own (tight) range of normals: nowhere past it. A face the body doesn't
    /// have and an angle past a half turn are refused.
    #[test]
    fn normals_past_an_angle_reach_the_interface_with_a_point_of_the_face() {
        use solidcraft_kernel_api::pull_side::{NormalsPast, Pull, Shape};
        use solidcraft_values::{Loop2, Plane, Seg2, Vec2};
        let ellipse = |a: f64, b: f64| {
            let w = std::f64::consts::FRAC_1_SQRT_2;
            let at = |sx: f64, sy: f64| Vec2::new(sx * a, sy * b);
            let quarters = [
                ((1.0, 0.0), (1.0, 1.0), (0.0, 1.0)),
                ((0.0, 1.0), (-1.0, 1.0), (-1.0, 0.0)),
                ((-1.0, 0.0), (-1.0, -1.0), (0.0, -1.0)),
                ((0.0, -1.0), (1.0, -1.0), (1.0, 0.0)),
            ];
            Loop2 { segs: quarters.iter().map(|&(s, k, e)| Seg2::Conic { a: at(s.0, s.1), apex: at(k.0, k.1), b: at(e.0, e.1), w }).collect() }
        };
        let station = |x: f64| Plane { origin: Vec3::new(x, 0.0, 0.0), x: Vec3::Y, y: Vec3::Z };
        let body = crate::loft(&[(station(0.0), ellipse(30.0, 20.0)), (station(100.0), ellipse(20.0, 12.0))]).unwrap();
        let pull = Pull { origin: Vec3::ZERO, direction: Vec3::Y, on_plane: 1e-9 };
        let facts = crate::measure::pull_side_facts(&body, &pull).unwrap();
        let faces: Vec<usize> = (0..facts.len()).collect();
        let hundredth = 0.01 * std::f64::consts::PI / 180.0;
        let past = crate::measure::normals_past(&body, &faces, &pull, std::f64::consts::FRAC_PI_2 + hundredth).unwrap();
        assert_eq!(past.len(), facts.len());
        for (f, p) in facts.iter().zip(&past) {
            match f.shape {
                Shape::Other => {
                    let NormalsPast::Somewhere { point } = p else { panic!("the side: {p:?}") };
                    assert!(point.y < 0.0 && (0.0..=100.0).contains(&point.x), "{point:?}");
                }
                _ => assert_eq!(*p, NormalsPast::Nowhere, "{f:?}"),
            }
        }
        assert!(facts.iter().any(|f| f.shape == Shape::Other), "{facts:?}");
        assert!(crate::measure::normals_past(&body, &[facts.len()], &pull, 1.0).is_err());
        assert!(crate::measure::normals_past(&body, &faces, &pull, 4.0).is_err());
    }
}
