use solidcore_record::Vec3;
use solidcraft_geom::Aabb3;
use solidcraft_geom::prelude::*;

use crate::Result;
use crate::body::Body;
use crate::topo::merged_topology;
pub use solidcraft_kernel_api::measure::{BodyMeasure, MassMeasure, TopoCounts};

/// The relative accuracy SMLib integrates at: the finest the C API takes
/// ([`solidcraft_smlib::MEASURE_ACCURACY`], 1e-8). `smlib_brep_mass_properties` calls the
/// kernel's integration directly because SmApiBrepComputeMassProperties clamps to [1e-4, 1e-1],
/// which leaves curved faces off by 1e-5 to 1e-3; asking 1e-4 here threw that away.
const ACCURACY: f64 = solidcraft_smlib::MEASURE_ACCURACY;

/// Measure a body. A B-rep body's volume, area and centre are SMLib's, integrated on its exact
/// surfaces over its material regions (a sheet's: its faces' area and their centre, volume 0),
/// and its box is SMLib's exact box; a body SMLib cannot measure is an error. A mesh body is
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
        notes: b.import_note.iter().map(|n| n.to_string()).chain(m.notes).collect(),
    })
}

/// Maximum worker threads used by [`measure_many`] and [`measure_mass_many`].
const MEASURE_THREADS: usize = 16;

/// [`measure`]'s volume, area, centre and box alone (for callers that need no topology counts,
/// such as an interference check). SMLib's `(volume, area, centroid)` integration is cached per
/// record so repeated measurements (such as `assembly.bom` followed by `component.properties`)
/// reuse it without re-integrating.
pub fn measure_mass(b: &Body) -> Result<MassMeasure> {
    let _span = solidcraft_profile::span("kernel", "measure_mass");
    if let Some(mb) = &b.mesh {
        let (mm, bbox) = mb.measure();
        return Ok(MassMeasure { volume: mm.volume, area: mm.area, centroid: mm.centroid, bbox, measured_by: "mesh", notes: Vec::new() });
    }
    // A body another kernel holds (not solidcore's own form behind the loopback): its kernel's
    // integration, when it gives one.
    if b.own().is_none()
        && let Some(held) = b.held_body()
        && let Some(m) = held.mass()
    {
        let m = m.map_err(crate::KernelError::from)?;
        let measured_by = held.backend().0;
        return Ok(MassMeasure {
            volume: m.volume,
            area: m.area,
            centroid: Vec3::from(m.centroid),
            bbox: b.exact_bounds()?,
            measured_by,
            notes: Vec::new(),
        });
    }
    let mut form = None;
    let (volume, area, centroid) = {
        // Held while integrating so callers on other threads wait for this measurement instead of
        // duplicating SMLib work on clones of the same body.
        let mut slot = b.mass.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(cached) = slot.values {
            cached
        } else {
            let (kept, read) = integrate(b)?;
            form = Some(read);
            *slot = kept;
            slot.values.ok_or_else(|| crate::KernelError::Failed("SMLib mass properties gave no values".into()))?
        }
    };
    if let Some(cell) = &b.volume
        && let Ok(mut vslot) = cell.lock()
        && !matches!(*vslot, Some((0, _)))
    {
        *vslot = Some((0, volume));
    }
    Ok(MassMeasure { volume, area, centroid, bbox: b.exact_bounds_on(form.as_deref())?, measured_by: "smlib", notes: Vec::new() })
}

/// SMLib's integration of `b`: its `(volume, area, centroid)`, and its inertia about the centroid
/// for [`measure_inertia`] when the volume is positive and the tensor finite. The caller holds
/// `b.mass`'s lock while this runs and stores the result there, so another thread asking for
/// either waits for this one instead of integrating again. With it the form it read, for the box.
fn integrate(b: &Body) -> Result<(crate::body::MassKept, std::sync::Arc<solidcraft_smlib::Brep>)> {
    let (m, form) = crate::guard("SMLib mass properties", || {
        let form = b.measured_form()?;
        let m = form.mass_properties(ACCURACY).map_err(|e| crate::smlib_error("SMLib mass properties", e))?;
        Ok((m, form))
    })?;
    let tensor = m.inertia_tensor();
    let inertia = (m.volume > 0.0 && tensor.iter().flatten().all(|x| x.is_finite())).then_some(tensor);
    let [x, y, z] = m.centroid;
    Ok((crate::body::MassKept { values: Some((m.volume, m.area, Vec3::new(x, y, z))), inertia }, form))
}

/// The inertia tensor of `b` about its centre of mass at unit density (mm⁵; world axes, row by
/// row; the off-diagonal terms are the negated products of inertia), integrated by SMLib on the
/// exact surfaces in the same pass as [`measure_mass`]'s volume and centre, so a round body's
/// moments are as accurate as its volume. The integration is about the middle of the body's exact
/// box, so a body far from the origin keeps its digits. Kept per record with [`measure_mass`]'s
/// values; a rigid move clears it, as it turns the tensor.
///
/// `None` by the body's kind alone: where [`measure_mass`] does not integrate with SMLib (a mesh
/// body, a body another kernel holds) there is no exact inertia here. A body SMLib integrates
/// that has no material (a sheet), or whose tensor is not finite, is an error.
pub fn measure_inertia(b: &Body) -> Result<Option<[[f64; 3]; 3]>> {
    let _span = solidcraft_profile::span("kernel", "measure_inertia");
    if !b.caches_smlib_mass() {
        return Ok(None);
    }
    let mut slot = b.mass.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if slot.inertia.is_some() {
        return Ok(slot.inertia);
    }
    // Not integrated yet, or its values seeded from a saved cache that keeps no inertia.
    *slot = integrate(b)?.0;
    slot.inertia
        .map(Some)
        .ok_or_else(|| crate::KernelError::Failed("the body has no inertia: it has no material, or its integration is not finite".into()))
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
/// level of its points, `[low, high]`, as solidcore-ops measures it
/// ([`solidcore_ops::Body::levels_along`]: the body moved rigidly into the plane's own frame and
/// its exact box read there), so the span is the body's own, not the shadow of its world box.
/// A mesh body has no solidcore form and is refused.
pub fn levels_along(b: &Body, plane: &solidcore_record::Plane) -> Result<[f64; 2]> {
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
            let pick = |v: solidcore_record::Vec3| [v.x, v.y, v.z].get(axis).copied().unwrap_or(f64::NAN);
            let at = pick(plane.origin);
            let (lo, hi) = ((pick(bb.min) - at) * sign, (pick(bb.max) - at) * sign);
            let span = if sign > 0.0 { [lo, hi] } else { [hi, lo] };
            if span.iter().all(|v| v.is_finite()) {
                return Ok(span);
            }
        }
    }
    let form = b.ops_body_result("the body's reach along the plane's normal", || {
        crate::KernelError::Failed("the body's reach along the plane's normal: the body has no solidcore form".into())
    })?;
    let (ops, _) = &*form;
    let (o, x, y) = (plane.origin, plane.x, plane.y);
    ops.levels_along([o.x, o.y, o.z], [x.x, x.y, x.z], [y.x, y.y, y.z])
        .map_err(|e| crate::KernelError::Invalid(format!("the body's reach along the plane's normal can't be measured: {e}")))
}

/// [`levels_along`] the plane through `at` square to `dir`: how far `b` reaches along `dir`, measured
/// from `at`. Refused when `dir` is not a direction.
pub fn levels_along_direction(b: &Body, at: Vec3, dir: Vec3) -> Result<[f64; 2]> {
    use solidcraft_geom::PlaneGeom;
    let plane = solidcore_record::Plane::from_normal(at, dir)
        .ok_or_else(|| crate::KernelError::Invalid("the reach along a direction needs a direction that is not zero".into()))?;
    levels_along(b, &plane)
}

/// How far `b`'s exact box reaches along `plane`'s normal from it, `[low, high]`: never less than the body's own
/// reach ([`levels_along`]), and only the box's corners to read.
pub fn box_levels(b: &Body, plane: &solidcore_record::Plane) -> Result<[f64; 2]> {
    Ok(corner_levels(b, plane)?.iter().fold([f64::INFINITY, f64::NEG_INFINITY], |[low, high], &level| [low.min(level), high.max(level)]))
}

/// The heights of the eight corners of `b`'s exact box over `plane`, along its normal.
pub(crate) fn corner_levels(b: &Body, plane: &solidcore_record::Plane) -> Result<[f64; 8]> {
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
pub fn past_plane_by_box_or_vertex(b: &Body, plane: &solidcore_record::Plane, tol: f64) -> Result<Option<bool>> {
    if b.is_mesh() {
        return Ok(None);
    }
    if box_levels(b, plane)?[1] <= tol {
        return Ok(Some(false));
    }
    let past = b.record().vertices.iter().any(|v| plane.height(Vec3::new(v.point[0], v.point[1], v.point[2])) > tol);
    Ok(past.then_some(true))
}

/// Whether some of `b` lies more than `tol` past `plane` (along its normal): its box or its vertices tell
/// ([`past_plane_by_box_or_vertex`]), and only else is its reach measured ([`levels_along`], which turns a copy).
pub fn reaches_past_plane(b: &Body, plane: &solidcore_record::Plane, tol: f64) -> Result<bool> {
    let _span = solidcraft_profile::span("kernel", "reaches_past_plane");
    match past_plane_by_box_or_vertex(b, plane, tol)? {
        Some(past) => Ok(past),
        None => Ok(levels_along(b, plane)?[1] > tol),
    }
}

/// Whether the endless line through `o` along `d` meets the box `b`, its sides included (never an
/// empty box, never a zero direction or a coordinate that is not finite). Each side counts a
/// millionth of the box's size beyond it, so a line read back from a body's own face still meets
/// its box (solidcore-ops' `measure::line_meets_box`).
pub fn line_meets_box(b: &Aabb3, o: Vec3, d: Vec3) -> bool {
    let k = |v: Vec3| [v.x, v.y, v.z];
    !b.is_empty() && solidcore_ops::measure::line_meets_box(k(b.min), k(b.max), k(o), k(d), 1e-6).unwrap_or(false)
}

/// How far `b` runs past `end` along `toward` (mm), its greatest level above the plane through
/// `end` square to `toward`, as solidcore-ops measures it
/// ([`solidcore_ops::section_corners::reach_past`]); 0 when none of it lies past. A mesh body has
/// no solidcore form and is refused.
pub fn reach_past(b: &Body, end: solidcore_record::Vec3, toward: solidcore_record::Vec3) -> Result<f64> {
    let _span = solidcraft_profile::span("kernel", "reach_past");
    let Some(form) = b.ops_body() else {
        return Err(crate::KernelError::Failed("how far the body runs past its end: the body has no solidcore form".into()));
    };
    let (ops, _) = &*form;
    solidcore_ops::section_corners::reach_past(ops, end, toward)
        .map_err(|e| crate::KernelError::Invalid(format!("how far the body runs past its end can't be measured: {e}")))
}

/// The turn (radians, in (-PI/2, PI/2]) about `axis` that makes a direction square to `axis`
/// (with normal `face_normal`) parallel to `line`: solidcore's, its refusal as kernel-api's
/// [`solidcraft_kernel_api::measure::ParallelTurnError`], case for case.
///
/// # Errors
/// [`solidcraft_kernel_api::measure::ParallelTurnError`], see its variants.
pub fn turn_to_parallel(
    axis: [f64; 3],
    face_normal: [f64; 3],
    line: [f64; 3],
) -> std::result::Result<f64, solidcraft_kernel_api::measure::ParallelTurnError> {
    use solidcore_ops::measure::ParallelTurnError as Ops;
    use solidcraft_kernel_api::measure::ParallelTurnError as Api;
    solidcore_ops::measure::turn_to_parallel(axis, face_normal, line).map_err(|e| match e {
        Ops::NotASide => Api::NotASide,
        Ops::NotALine => Api::NotALine,
        Ops::AlongAxis => Api::AlongAxis,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BoolOp, boolean, cylinder, torus};
    use cad_geom::det::DetMath;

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

    /// A rough volume is kept for the next rough question only: the exact one is still measured, is
    /// what every later question gets, its copies' too.
    #[test]
    fn a_rough_volume_never_stands_in_for_the_exact_one() {
        let exact = torus(Vec3::ZERO, 10.0, 3.0).unwrap().measured_volume().unwrap();
        let ring = torus(Vec3::ZERO, 10.0, 3.0).unwrap();
        let kept = |b: &Body| b.volume.as_ref().and_then(|c| *c.lock().unwrap());
        let rough = ring.rough_volume().unwrap();
        assert!((rough - exact).abs() <= 10.0 * crate::body::ROUGH * exact, "{rough} vs {exact}");
        assert_eq!(kept(&ring), Some((crate::body::ROUGH.to_bits(), rough)));
        let copy = ring.clone();
        assert_eq!(copy.measured_volume().unwrap().to_bits(), exact.to_bits());
        assert_eq!(kept(&ring), Some((0, exact)));
        assert_eq!(ring.rough_volume(), Some(exact));
    }

    #[test]
    fn selected_faces_skip_exact_conversion_for_either_mesh_operand() {
        let mesh = crate::mesh_body(&[Vec3::ZERO, Vec3::X, Vec3::Y], &[[0, 1, 2]]).unwrap();
        let exact = crate::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        let mut unavailable = exact.clone();
        // A cached refusal is how ops_body represents a B-rep it could not convert.
        unavailable.ops =
            std::sync::Arc::new(crate::form_cell::FormCell::refused_for(crate::body::OpsRefusal { why: "test refusal".into(), internal: false }));
        assert!(mesh.is_mesh() && !unavailable.is_mesh());
        for (a, b) in [(&mesh, &unavailable), (&unavailable, &mesh)] {
            assert_eq!(crate::faces_closest(a, &[0], b, &[0]).unwrap(), None);
        }
        for (a, b) in [(&exact, &unavailable), (&unavailable, &exact)] {
            assert!(
                matches!(crate::faces_closest(a, &[0], b, &[0]), Err(crate::KernelError::Failed(message)) if message.contains("exact measurement is unavailable"))
            );
        }
    }

    /// The selected sides of nested cylinders are their radii apart; whole-body distance
    /// would instead see coincident caps. Both witnesses belong to the selected surfaces.
    #[test]
    fn selected_cylinder_faces_measure_their_exact_gap() {
        let a = cylinder(Vec3::ZERO, Vec3::Z, 20.0, 5.0).unwrap();
        let b = cylinder(Vec3::ZERO, Vec3::Z, 35.0, 5.0).unwrap();
        let side = |b: &Body| {
            (0..b.record().faces.len())
                .filter(|&f| matches!(crate::face_surface(b, f), Some(crate::FaceSurface::Cylinder { .. })))
                .collect::<Vec<_>>()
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
        let raised = solidcore_record::Plane { origin: Vec3::new(3.0, 4.0, 5.0), ..solidcore_record::Plane::XY };
        let [lo, hi] = levels_along(&block, &raised).unwrap();
        assert!((lo + 5.0).abs() < 1e-9 && (hi - 5.0).abs() < 1e-9, "{lo} {hi}");
        // A plane through the origin whose normal is (1, 1, 0)/sqrt 2: the box's corners reach
        // from 0 to 20/sqrt 2 along it.
        let s = std::f64::consts::FRAC_1_SQRT_2;
        let tilted = solidcore_record::Plane { origin: Vec3::ZERO, x: Vec3::new(0.0, 0.0, 1.0), y: Vec3::new(s, -s, 0.0) };
        assert!((tilted.normal() - Vec3::new(s, s, 0.0)).len() < 1e-12, "{:?}", tilted.normal());
        let [lo, hi] = levels_along(&block, &tilted).unwrap();
        assert!(lo.abs() < 1e-9 && (hi - 20.0 * s).abs() < 1e-9, "{lo} {hi}");
    }

    /// The pull-side facts through the adapter: a 10 mm cube with a Ø4 hole along y through
    /// its middle, pulled up from its bottom (z = 0). The four sides lie along the pull, the top
    /// and bottom across it, and the hole across the pull off the plane, a hole; one plane face
    /// lies in the plane. A pull with no direction is refused.
    #[test]
    fn pull_side_facts_read_each_face_against_the_pull() {
        use solidcraft_kernel_api::pull_side::{Catch, Lie, Pull, Shape};
        let block = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let hole = cylinder(Vec3::new(5.0, -1.0, 5.0), Vec3::Y, 2.0, 12.0).unwrap();
        let holed = boolean(&block, &hole, BoolOp::Cut).unwrap().unwrap();
        let pull = Pull { origin: Vec3::ZERO, direction: Vec3::Z, on_plane: 1e-9 };
        let facts = crate::pull_side::pull_side_facts(&holed, &pull).unwrap();
        let lies = |lie: Lie| facts.iter().filter(|f| f.lie == lie && f.shape == Shape::Plane).count();
        assert_eq!((lies(Lie::Along), lies(Lie::Across)), (4, 2), "{facts:?}");
        let holes: Vec<_> = facts.iter().filter(|f| f.shape == Shape::Cylinder).collect();
        assert!(!holes.is_empty() && holes.iter().all(|f| f.lie == Lie::RoundAcross && f.catch == Catch::Hole), "{holes:?}");
        assert_eq!(crate::pull_side::faces_on_pull_plane(&holed, &pull).unwrap().count, 1);
        let none = Pull { direction: Vec3::ZERO, ..pull };
        assert!(crate::pull_side::pull_side_facts(&holed, &none).is_err());
        assert!(crate::pull_side::faces_on_pull_plane(&holed, &none).is_err());
    }

    /// The faces a face meets along a crease: a 10 mm cube with one top edge rounded (R2), and
    /// with one corner's three edges rounded (a ball corner, R2). The
    /// round meets the top and the side it rounds tangentially, and the two ends along creases;
    /// each face it meets tangentially meets it so too, and its three other neighbours along
    /// creases.
    #[test]
    fn crease_neighbours_leave_out_faces_met_tangentially() {
        use solidcraft_kernel_api::pull_side::{Pull, Shape};
        let block = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 10.0, 10.0)).unwrap();
        let rounded = crate::fillet(&block, &[Vec3::new(10.0, 5.0, 10.0)], 2.0).unwrap();
        let pull = Pull { origin: Vec3::ZERO, direction: Vec3::Z, on_plane: 1e-9 };
        let facts = crate::pull_side::pull_side_facts(&rounded, &pull).unwrap();
        let round = facts.iter().position(|f| f.shape == Shape::Cylinder).expect("the round");
        let beside = crate::surface_kind::face_neighbours(&rounded, round);
        let creases = crate::pull_side::crease_neighbours(&rounded, round).unwrap();
        assert_eq!((beside.len(), creases.len()), (4, 2), "{beside:?} {creases:?}");
        let tangent: Vec<usize> = beside.iter().copied().filter(|g| !creases.contains(g)).collect();
        assert_eq!(tangent.len(), 2, "{tangent:?}");
        for &g in &tangent {
            let back = crate::pull_side::crease_neighbours(&rounded, g).unwrap();
            assert!(!back.contains(&round) && back.len() == 3, "face {g}: {back:?}");
        }
        assert!(creases.iter().all(|&g| crate::pull_side::crease_neighbours(&rounded, g).unwrap().contains(&round)));
        // a ball corner: a corner's three edges rounded meet in a sphere, whose edges with the
        // rounds solidcore's exact test leaves undecided on the horizontal ones; decided as a
        // blend decides them, it meets all three tangentially
        let picks = [Vec3::new(5.0, 10.0, 10.0), Vec3::new(10.0, 5.0, 10.0), Vec3::new(10.0, 10.0, 5.0)];
        let ball = crate::fillet(&block, &picks, 2.0).unwrap();
        let facts = crate::pull_side::pull_side_facts(&ball, &pull).unwrap();
        let corner = facts.iter().position(|f| f.shape == Shape::Sphere).expect("the ball corner");
        assert_eq!(crate::surface_kind::face_neighbours(&ball, corner).len(), 3);
        assert_eq!(crate::pull_side::crease_neighbours(&ball, corner).unwrap(), Vec::<usize>::new());
    }

    /// A sphere faces back at the plane where its point with the normal against the pull lies on
    /// the face: a whole ball (R3, centre 10 mm up) pulled up from z = 0 does, its upper half
    /// (cut at its centre) doesn't, and the same half pulled down does.
    #[test]
    fn a_ball_faces_back_only_where_its_underside_is_on_the_face() {
        use solidcraft_kernel_api::pull_side::{Catch, Pull, Shape};
        let ball = crate::sphere(Vec3::new(0.0, 0.0, 10.0), 3.0).unwrap();
        let below = crate::box_solid(Vec3::new(-5.0, -5.0, 5.0), Vec3::new(5.0, 5.0, 10.0)).unwrap();
        let half = boolean(&ball, &below, BoolOp::Cut).unwrap().unwrap();
        let catch = |body: &Body, direction: Vec3| {
            let pull = Pull { origin: Vec3::ZERO, direction, on_plane: 1e-9 };
            let facts = crate::pull_side::pull_side_facts(body, &pull).unwrap();
            facts.iter().find(|f| f.shape == Shape::Sphere).map(|f| f.catch).expect("the sphere")
        };
        assert_eq!(catch(&ball, Vec3::Z), Catch::FacesBack);
        assert_eq!(catch(&half, Vec3::Z), Catch::Free);
        assert_eq!(catch(&half, -Vec3::Z), Catch::FacesBack);
    }

    /// A spherical pocket (R3, cut up into a block from its bottom face) faces back at the plane
    /// where its point with the normal against the pull, its top, lies on the face: pulled up, it
    /// does; pulled down, its point facing back is below the block, off the face, so it doesn't.
    /// The same far from the origin.
    #[test]
    fn a_spherical_pocket_faces_back_where_its_top_is_on_the_face() {
        use solidcraft_kernel_api::pull_side::{Catch, Pull, Shape};
        for at in [Vec3::ZERO, Vec3::new(1000.0, -500.0, 250.0)] {
            let block = crate::box_solid(Vec3::new(at.x - 10.0, at.y - 10.0, at.z), Vec3::new(at.x + 10.0, at.y + 10.0, at.z + 10.0)).unwrap();
            let ball = crate::sphere(at, 3.0).unwrap();
            let pocket = boolean(&block, &ball, BoolOp::Cut).unwrap().unwrap();
            let catch = |direction: Vec3| {
                let pull = Pull { origin: Vec3::new(at.x, at.y, at.z - 5.0), direction, on_plane: 1e-9 };
                let facts = crate::pull_side::pull_side_facts(&pocket, &pull).unwrap();
                facts.iter().find(|f| f.shape == Shape::Sphere).map(|f| f.catch).expect("the pocket")
            };
            assert_eq!(catch(Vec3::Z), Catch::FacesBack, "at {at:?}");
            assert_eq!(catch(-Vec3::Z), Catch::Free, "at {at:?}");
        }
    }

    /// A box with every edge rounded (R2), pulled up from its bottom: its 4 bottom ball corners
    /// face back at the plane (each one's point facing straight down is its vertex on the bottom
    /// face) and its 4 top ones don't, all four of each alike however each sphere was made;
    /// pulled down from its top, the other way round.
    #[test]
    fn every_bottom_ball_corner_faces_back_alike() {
        use solidcraft_kernel_api::pull_side::{Catch, Pull, Shape};
        let block = crate::box_solid(Vec3::new(0.0, 0.0, 0.0), Vec3::new(40.0, 30.0, 20.0)).unwrap();
        let mut picks = Vec::new();
        for z in [0.0, 20.0] {
            picks.extend([Vec3::new(20.0, 0.0, z), Vec3::new(20.0, 30.0, z), Vec3::new(0.0, 15.0, z), Vec3::new(40.0, 15.0, z)]);
        }
        picks.extend([Vec3::new(0.0, 0.0, 10.0), Vec3::new(40.0, 0.0, 10.0), Vec3::new(0.0, 30.0, 10.0), Vec3::new(40.0, 30.0, 10.0)]);
        let rounded = crate::fillet(&block, &picks, 2.0).unwrap();
        for (origin, direction) in [(Vec3::ZERO, Vec3::Z), (Vec3::new(0.0, 0.0, 20.0), -Vec3::Z)] {
            let pull = Pull { origin, direction, on_plane: 1e-9 };
            let facts = crate::pull_side::pull_side_facts(&rounded, &pull).unwrap();
            let balls: Vec<Catch> = facts.iter().filter(|f| f.shape == Shape::Sphere).map(|f| f.catch).collect();
            let back = balls.iter().filter(|c| **c == Catch::FacesBack).count();
            assert_eq!((balls.len(), back), (8, 4), "pulled {direction:?}: {balls:?}");
            assert!(balls.iter().all(|c| matches!(c, Catch::FacesBack | Catch::Free)), "{balls:?}");
        }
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
        use solidcore_record::{Loop2, Plane, Seg2, Vec2};
        use solidcraft_kernel_api::pull_side::{NormalsPast, Pull, Shape};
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
        let facts = crate::pull_side::pull_side_facts(&body, &pull).unwrap();
        let faces: Vec<usize> = (0..facts.len()).collect();
        let hundredth = 0.01 * std::f64::consts::PI / 180.0;
        let past = crate::pull_side::normals_past(&body, &faces, &pull, std::f64::consts::FRAC_PI_2 + hundredth).unwrap();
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
        assert!(crate::pull_side::normals_past(&body, &[facts.len()], &pull, 1.0).is_err());
        assert!(crate::pull_side::normals_past(&body, &faces, &pull, 4.0).is_err());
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

    /// Overlapping cylinders with seams rotated to the worst-case angle (`pi/8`) between 8 uniform
    /// circle samples are still rejected by `apart` and `union_apart` via exact full-circle
    /// extrema without materializing lazy moves or measuring any exact box.
    #[test]
    fn overlapping_rotated_seam_cylinders_rejected_without_measuring() {
        let base = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
        let angle = std::f64::consts::FRAC_PI_8;
        let a = transform(&base, Vec3::ZERO, Vec3::ZERO, Vec3::Z, angle).unwrap();
        let b = transform(&base, Vec3::new(9.6, 0.0, 0.0), Vec3::ZERO, Vec3::Z, angle).unwrap();
        assert!(!crate::apart(&a, &b).unwrap());
        assert!(crate::union_apart(&[a.clone(), b.clone()]).unwrap().is_none());
        assert_eq!(*base.bounds.lock().unwrap(), None);
        assert_eq!(*a.bounds.lock().unwrap(), None);
        assert_eq!(*b.bounds.lock().unwrap(), None);
        assert!(a.has_pending_lazy_record());
        assert!(b.has_pending_lazy_record());
    }

    /// Translated and 90°-rotated lazy copies of a template reuse the template's exact tight box
    /// once without materializing lazy records or building SMLib forms on each copy.
    #[test]
    fn translated_and_axis_rotated_copies_reuse_template_bounds_without_smlib() {
        let template = cylinder(Vec3::ZERO, Vec3::Z, 2.5, 10.0).unwrap();
        let mut copies: Vec<Body> =
            (0..6).map(|i| transform(&template, Vec3::new(15.0 * i as f64, 0.0, 0.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap()).collect();
        let turned = transform(&template, Vec3::new(0.0, 30.0, 0.0), Vec3::ZERO, Vec3::X, std::f64::consts::FRAC_PI_2).unwrap();
        copies.push(turned);
        for (i, copy) in copies.iter().take(6).enumerate() {
            let bb = copy.exact_bounds().unwrap();
            let dx = 15.0 * i as f64;
            assert!((bb.min.x - (dx - 2.5)).abs() < 1e-9 && (bb.max.x - (dx + 2.5)).abs() < 1e-9, "{bb:?}");
            assert!((bb.min.y + 2.5).abs() < 1e-9 && (bb.max.y - 2.5).abs() < 1e-9, "{bb:?}");
            assert!((bb.min.z - 0.0).abs() < 1e-9 && (bb.max.z - 10.0).abs() < 1e-9, "{bb:?}");
            assert!(copy.has_pending_lazy_record(), "copy {i} should stay lazy");
            assert!(!copy.holds_kernel_form(), "copy {i} must not build an SMLib form");
        }
        let turned_bb = copies[6].exact_bounds().unwrap();
        // Rotating +Z (height 10) by +90° about X sends (0, 0, 10) -> (0, -10, 0), then +30 in Y -> y in [20, 30].
        assert!((turned_bb.min.x + 2.5).abs() < 1e-9 && (turned_bb.max.x - 2.5).abs() < 1e-9, "{turned_bb:?}");
        assert!((turned_bb.min.y - 20.0).abs() < 1e-9 && (turned_bb.max.y - 30.0).abs() < 1e-9, "{turned_bb:?}");
        assert!((turned_bb.min.z + 2.5).abs() < 1e-9 && (turned_bb.max.z - 2.5).abs() < 1e-9, "{turned_bb:?}");
        assert!(copies[6].has_pending_lazy_record());
        assert!(!copies[6].holds_kernel_form());
        assert!(template.bounds.lock().unwrap().is_some(), "template bounds cached once for all copies");
        let joined = crate::union_apart(&copies).unwrap().expect("all copies apart");
        assert_eq!(joined.lumps().map_or(0, |l| l.len()), copies.len());
    }

    /// Arbitrarily rotated lazy copies prove disjointness from the conservative rotated template
    /// AABB without building SMLib forms per copy, while pairs whose rotated AABBs overlap refine
    /// cleanly to exact tight bounds.
    #[test]
    fn rotated_copies_apart_reuse_conservative_template_bounds_and_refine_close_pairs() {
        let template = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
        let angle = std::f64::consts::FRAC_PI_4;
        // Conservative rotated AABB has half-width 5 * sqrt(2) ≈ 7.071; exact half-width is 5.0.
        let a = transform(&template, Vec3::ZERO, Vec3::ZERO, Vec3::Z, angle).unwrap();
        let far = transform(&template, Vec3::new(20.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, angle).unwrap();
        let close = transform(&template, Vec3::new(11.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, angle).unwrap();
        // Well-separated rotated copies: conservative boxes do not meet, so no per-copy SMLib bounds.
        assert!(crate::apart(&a, &far).unwrap());
        assert!(a.has_pending_lazy_record() && !a.holds_kernel_form());
        assert!(far.has_pending_lazy_record() && !far.holds_kernel_form());
        assert_eq!(*a.bounds.lock().unwrap(), None);
        assert_eq!(*far.bounds.lock().unwrap(), None);
        assert!(template.bounds.lock().unwrap().is_some());
        // `union_apart` on well-separated rotated copies also avoids per-copy SMLib forms.
        let joined_far = crate::union_apart(&[a.clone(), far.clone()]).unwrap().expect("far rotated copies apart");
        assert_eq!(joined_far.lumps().map_or(0, |l| l.len()), 2);
        assert!(!a.holds_kernel_form() && !far.holds_kernel_form());
        // Close rotated copies: conservative rotated boxes overlap (7.071 + 7.071 > 11.0) while
        // exact boxes are 1.0 mm apart (5.0 + 5.0 < 11.0), so refinement still proves them apart.
        assert!(crate::apart(&a, &close).unwrap());
        let joined_close = crate::union_apart(&[a.clone(), close.clone()]).unwrap().expect("close rotated copies apart");
        assert_eq!(joined_close.lumps().map_or(0, |l| l.len()), 2);
    }

    /// A body's solid id names its record cell, not the record read from it: moving a lazy copy
    /// when it is first read, making its SMLib form and letting it go keep the id. An evaluation
    /// counts the solids a state holds by these ids once per state (#27041).
    #[test]
    fn a_lazy_copy_keeps_its_solid_id_when_moved_and_through_its_kernel_forms() {
        let template = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap();
        let copy = crate::transform(&template, Vec3::new(20.0, 0.0, 0.0), Vec3::ZERO, Vec3::Z, std::f64::consts::FRAC_PI_8).unwrap();
        assert!(copy.has_pending_lazy_record());
        let id = copy.solid_id();
        assert!(!copy.record.arc().faces.is_empty());
        assert!(!copy.has_pending_lazy_record());
        assert_eq!(copy.solid_id(), id, "moving the record when it is read keeps the id");
        copy.smlib().unwrap();
        assert!(copy.holds_kernel_form());
        copy.release_kernel_form();
        assert!(!copy.holds_kernel_form());
        assert_eq!(copy.solid_id(), id, "letting the forms go keeps the id");
        assert_eq!(copy.clone().solid_id(), id, "a clone shares the id");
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
    use solidcore_record::{Loop2, Plane, Region2, Vec2};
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
        let mut broken = crate::box_solid(Vec3::ZERO, Vec3::new(1.0, 1.0, 1.0)).unwrap();
        broken.smlib = std::sync::Arc::new(crate::form_cell::FormCell::refused_for(crate::Refusal {
            face: None,
            surface: None,
            why: "simulated refusal".into(),
            internal: false,
        }));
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
        assert!(post.mass.lock().unwrap().values.is_none());
        let first = measure_mass(&post).unwrap();
        assert!(clone.mass.lock().unwrap().values.is_some());
        let second = measure_mass(&clone).unwrap();
        assert_eq!(first.volume.to_bits(), second.volume.to_bits());
        assert_eq!(first.area.to_bits(), second.area.to_bits());
        assert_eq!(first.centroid, second.centroid);
        let moved = transform(&post, Vec3::new(12.0, -4.0, 3.0), Vec3::ZERO, Vec3::Z, 0.0).unwrap();
        assert!(moved.mass.lock().unwrap().values.is_none(), "moved body must compute its own centroid");
        let m = measure_mass(&moved).unwrap();
        assert!((m.centroid - (first.centroid + Vec3::new(12.0, -4.0, 3.0))).len() < 1e-9);
    }

    /// The exact inertia comes from the integration that measures the volume: asking for it
    /// fills the mass cache too, clones share it, and a rigid move clears it, as the turn turns
    /// the tensor. A cylinder of radius 2 and height 10 has its closed-form moments about its
    /// centre, V (3r² + h²)/12 across its axis and V r²/2 along it, to 1e-7, and a quarter turn
    /// about X swaps its Y and Z moments. A mesh body has none here (#27197).
    #[test]
    fn exact_inertia_is_kept_with_the_mass_and_turned_by_a_move() {
        let (r, h) = (2.0f64, 10.0f64);
        let v = std::f64::consts::PI * r * r * h;
        let (side, axial) = (v * (3.0 * r * r + h * h) / 12.0, v * r * r / 2.0);
        let near = |t: [[f64; 3]; 3], want: [f64; 3]| {
            for i in 0..3 {
                for j in 0..3 {
                    let w = if i == j { want[i] } else { 0.0 };
                    assert!((t[i][j] - w).abs() <= 1e-7 * side, "[{i}][{j}] {} vs {w} in {t:?}", t[i][j]);
                }
            }
        };
        let post = cylinder(Vec3::ZERO, Vec3::Z, r, h).unwrap();
        let clone = post.clone();
        let inertia = measure_inertia(&post).unwrap().unwrap();
        assert!(clone.mass.lock().unwrap().values.is_some(), "one integration fills the mass too");
        assert_eq!(measure_inertia(&clone).unwrap(), Some(inertia));
        near(inertia, [side, side, axial]);
        let moved = transform(&post, Vec3::new(1e5, -2e5, 5e4), Vec3::ZERO, Vec3::X, std::f64::consts::FRAC_PI_2).unwrap();
        assert!(moved.mass.lock().unwrap().inertia.is_none(), "a moved body integrates its own");
        near(measure_inertia(&moved).unwrap().unwrap(), [side, axial, side]);
        let positions = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
        let mesh = crate::mesh_body(&positions, &[[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]]).unwrap();
        assert_eq!(measure_inertia(&mesh).unwrap(), None);
    }

    /// A map that is not a rigid move makes a body of its own record, with its own empty mass and
    /// inertia, so the source's kept tensor never rides along. The cylinder of radius 2 and
    /// height 10, measured first, then scaled by 2 about the origin: every moment grows by
    /// 2⁵ = 32 (the volume by 2³, every squared distance by 2²). Mirrored in the plane x = z, its
    /// axis lies along X: V r²/2 about X and V (3r² + h²)/12 about Y and Z, where the source kept
    /// the axial moment about Z (#27197).
    #[test]
    fn a_scaled_or_mirrored_body_integrates_its_own_inertia() {
        let (r, h) = (2.0f64, 10.0f64);
        let v = std::f64::consts::PI * r * r * h;
        let (side, axial) = (v * (3.0 * r * r + h * h) / 12.0, v * r * r / 2.0);
        let near = |t: [[f64; 3]; 3], want: [f64; 3]| {
            let scale = want.iter().fold(0.0f64, |a, b| a.max(*b));
            for i in 0..3 {
                for j in 0..3 {
                    let w = if i == j { want[i] } else { 0.0 };
                    assert!((t[i][j] - w).abs() <= 1e-7 * scale, "[{i}][{j}] {} vs {w} in {t:?}", t[i][j]);
                }
            }
        };
        let post = cylinder(Vec3::ZERO, Vec3::Z, r, h).unwrap();
        near(measure_inertia(&post).unwrap().unwrap(), [side, side, axial]);
        let scaled =
            crate::transform_matrix(&post, [[2.0, 0.0, 0.0, 0.0], [0.0, 2.0, 0.0, 0.0], [0.0, 0.0, 2.0, 0.0], [0.0, 0.0, 0.0, 1.0]]).unwrap();
        near(measure_inertia(&scaled).unwrap().unwrap(), [32.0 * side, 32.0 * side, 32.0 * axial]);
        let mirrored =
            crate::transform_matrix(&post, [[0.0, 0.0, 1.0, 0.0], [0.0, 1.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]]).unwrap();
        near(measure_inertia(&mirrored).unwrap().unwrap(), [axial, side, side]);
    }

    /// #28853: rows of `copies` copies of `templates` cylinders, each template before its copies
    /// (translated, turned a quarter about X, or turned by a seeded angle about its axis), and a
    /// clone of the first template last. Built afresh on each call, so no box is measured yet.
    fn rows_of_copies(templates: usize, copies: usize) -> Vec<Body> {
        let mut seed = 28853u64;
        let mut next = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut bodies = Vec::new();
        for t in 0..templates {
            let base = Vec3::new(0.0, 60.0 * t as f64, 0.0);
            bodies.push(cylinder(base, Vec3::Z, 2.0 + 0.5 * t as f64, 10.0).unwrap());
            for c in 1..=copies {
                let along = Vec3::new(30.0 * c as f64, 0.0, 0.0);
                let (axis, angle) = match c % 3 {
                    0 => (Vec3::Z, 0.0),
                    1 => (Vec3::X, std::f64::consts::FRAC_PI_2),
                    _ => (Vec3::Z, 0.1 + next()),
                };
                bodies.push(transform(&bodies[bodies.len() - c], along, base, axis, angle).unwrap());
            }
        }
        bodies.push(bodies[0].clone());
        bodies
    }

    /// The threads pull one body per template first, so the templates are measured side by side:
    /// in body order the first 16 pulls reach one bounds cell, now every template's.
    #[test]
    fn copies_of_several_templates_measure_each_template_first() {
        let bodies = rows_of_copies(4, 20);
        let (order, cells) = crate::ops::cold_cells_first(&bodies);
        assert_eq!(cells, 4);
        assert_eq!(order[..4], [0, 21, 42, 63]);
        let mut sorted = order.clone();
        sorted.sort_unstable();
        assert_eq!(sorted, (0..bodies.len()).collect::<Vec<_>>(), "a permutation");
        assert!(order[4..].windows(2).all(|w| w[0] < w[1]), "the rest in body order");
        let reached =
            |order: &[usize]| order.iter().take(16).filter_map(|&i| bodies[i].cold_bounds_key()).collect::<std::collections::BTreeSet<_>>().len();
        let (before, after) = (reached(&(0..bodies.len()).collect::<Vec<_>>()), reached(&order));
        println!("bounds cells reached by the first 16 pulls: body order {before}, cells first {after}");
        assert_eq!((before, after), (1, 4));
        // A template measured is no longer a cell to measure, nor are its copies.
        bodies[0].exact_bounds().unwrap();
        assert_eq!(crate::ops::cold_cells_first(&bodies).1, 3);
    }

    /// The boxes `union_apart` compares are, bit for bit and in body order, those measured one
    /// body after another as before #28853, on threads or not.
    #[test]
    fn grown_bounds_match_measuring_in_body_order() {
        let bits = |b: Aabb3| [b.min.x, b.min.y, b.min.z, b.max.x, b.max.y, b.max.z].map(f64::to_bits);
        let before = |bodies: &[Body]| -> Vec<([u64; 6], bool)> {
            bodies.iter().map(|b| b.conservative_bounds().map(|(bb, exact)| (bits(bb.inflated(2.0 * b.tolerance())), exact)).unwrap()).collect()
        };
        for (templates, copies) in [(4, 20), (1, 6), (3, 2)] {
            let want = before(&rows_of_copies(templates, copies));
            let bodies = rows_of_copies(templates, copies);
            // One template measured beforehand: it and its copies are read, not measured.
            bodies[0].exact_bounds().unwrap();
            let got: Vec<([u64; 6], bool)> = crate::ops::grown_bounds(&bodies).unwrap().into_iter().map(|(b, exact)| (bits(b), exact)).collect();
            assert_eq!(got, want, "{templates} templates of {copies} copies");
            assert!(got.iter().any(|(_, exact)| !exact) && got.iter().any(|(_, exact)| *exact));
        }
        let rows = rows_of_copies(3, 4);
        let joined = crate::union_apart(&rows[..15]).unwrap().expect("rows apart");
        assert_eq!(joined.lumps().map_or(0, |l| l.len()), 15);
    }

    /// #35280: `merged_topology` (which feeds `inspect.measure` top-level counts and `face_types`)
    /// must not drop small real features or weld their distinct vertices because the rest of the
    /// body is large. Repro 1: a 0.05 mm cube boss on a 60000 x 40000 x 25000 mm block must count
    /// 11 faces (plane: 11), 24 edges, 16 vertices. Repro 2: a 30 mm square lofted to a 0.00004 mm
    /// square 20 mm above it must count 6 faces (plane: 6), 12 edges, 8 vertices.
    #[test]
    fn small_features_on_large_parts_keep_their_merged_topology_counts() {
        use solidcore_record::{Loop2, Plane, Vec2};

        // Repro 1: 0.05 mm boss on a 60 m block vs on a 60 mm block.
        for (len, wid, ht, bx, by) in [(60_000.0, 40_000.0, 25_000.0, 30_000.0, 20_000.0), (60.0, 40.0, 25.0, 30.0, 20.0)] {
            let base = crate::box_solid(Vec3::ZERO, Vec3::new(len, wid, ht)).unwrap();
            let boss = crate::box_solid(Vec3::new(bx, by, ht), Vec3::new(bx + 0.05, by + 0.05, ht + 0.05)).unwrap();
            let joined = crate::boolean(&base, &boss, crate::BoolOp::Union).unwrap().unwrap();
            let m = measure(&joined).unwrap();
            assert_eq!((m.faces, m.edges, m.vertices), (11, 24, 16), "raw counts at scale {len}");
            assert_eq!((m.merged.faces, m.merged.edges, m.merged.vertices), (11, 24, 16), "merged counts at scale {len}: {:?}", m.merged);
            assert_eq!(m.merged.face_types.get("plane").copied(), Some(11), "plane count at scale {len}: {:?}", m.merged.face_types);
        }

        // Repro 2: 30 mm square lofted to a 0.00004 mm square 20 mm above it.
        let square =
            |x0: f64, y0: f64, x1: f64, y1: f64| Loop2::polygon(&[Vec2::new(x0, y0), Vec2::new(x1, y0), Vec2::new(x1, y1), Vec2::new(x0, y1)]);
        let xy = Plane::named("XY").unwrap();
        let bot = (xy, square(0.0, 0.0, 30.0, 30.0));
        let top = (Plane { origin: Vec3::new(0.0, 0.0, 20.0), ..xy }, square(14.99998, 14.99998, 15.00002, 15.00002));
        let frustum = crate::loft(&[bot, top]).unwrap();
        let m = measure(&frustum).unwrap();
        assert_eq!((m.faces, m.edges, m.vertices), (6, 12, 8), "raw loft counts");
        assert_eq!((m.merged.faces, m.merged.edges, m.merged.vertices), (6, 12, 8), "merged loft counts: {:?}", m.merged);
        assert_eq!(m.merged.face_types.get("plane").copied(), Some(6), "loft plane count: {:?}", m.merged.face_types);
    }
}
