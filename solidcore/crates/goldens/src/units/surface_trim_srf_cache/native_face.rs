//! Real `.smb` face topology with live native trim-cache operations.
//!
//! The runner reads the file with the Rust reader (`crate::own_builder::read_as`,
//! renumbered into upstream's traversal order) and builds/classifies. Planes stay
//! planes; faces are selected by surface type, loop count and occurrence. The existing synthetic lane and all of its cases are unchanged.

use serde::Deserialize;
use serde_json::Value;

use solidcore::error::EntityRef;
use solidcore::geom::attribute::ObjectKey;
use solidcore::geom::object::ObjectRef;
use solidcore::geom::vector2d::Point2;
use solidcore::kernel::Kernel;
use solidcore::query::face::p2::BrepCacheFace;
use solidcore::surface::plane::Plane;
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::surface::surface_cache::face_context::PreparedFaceQueries;
use solidcore::surface::surface_cache::{SurfaceCache, SurfaceCacheOptions};
use solidcore::surface::trim_srf_cache::TrimSrfCache;
use solidcore::topology::face::p4 as face_p4;
use solidcore::topology::{Brep, FaceId};
use solidcore::{Result as SolidResult, SolidError};

use crate::{HarnessError, Output};

const SUCCESS: f64 = 1000.0;
const HEADER: usize = 22;
const PROBE: usize = 21;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)] // independent flags in the native probe protocol
struct Inputs {
    path: String,
    surface_type: u32,
    loops: u32,
    #[serde(default)]
    occurrence: u32,
    build: bool,
    /// `GetTree` after the build step: 0 none, 1 with the editing flag as is, 2 with
    /// editing disabled first.
    #[serde(default)]
    get_tree: u8,
    #[serde(default)]
    editing: bool,
    #[serde(default)]
    modified: bool,
    #[serde(default)]
    test_tol: bool,
    #[serde(default)]
    boundary_probes: bool,
    samples: Vec<[f64; 3]>,
}

fn harness(message: impl Into<String>) -> HarnessError {
    HarnessError::new(message)
}

fn flag(value: bool) -> f64 {
    f64::from(u8::from(value))
}

fn parse(value: &Value) -> Result<Inputs, HarnessError> {
    let input: Inputs = serde_json::from_value(value.clone())
        .map_err(|e| harness(format!("native_face input: {e}")))?;
    if input.get_tree > 2 {
        return Err(harness("native_face get_tree must be 0, 1 or 2"));
    }
    Ok(input)
}

/// Separates all discrete fields from floating values so identities/statuses/counts
/// compare exactly, not using the relative floating-point tolerance.
fn output(flat: &[f64]) -> Result<Output, HarnessError> {
    if flat.first().copied() != Some(SUCCESS) {
        return Err(harness(format!(
            "native_face fixture read failed: {flat:?}"
        )));
    }
    let head = flat
        .get(..HEADER)
        .ok_or_else(|| harness("native_face truncated header"))?;
    let build_status = head
        .get(9)
        .copied()
        .ok_or_else(|| harness("missing build status"))?;
    if build_status != -1.0 && build_status != SUCCESS {
        // A failed native operation is NOT a rejected fixture or a successful
        // status-only parity case. The fixture must exercise a successful build.
        return Err(harness(format!(
            "native_face BuildTree failed: status={build_status}; state={head:?}"
        )));
    }
    let count = head
        .get(21)
        .copied()
        .ok_or_else(|| harness("missing probe count"))?;
    if !count.is_finite() || count.fract() != 0.0 || !(0.0..=128.0).contains(&count) {
        return Err(harness("native_face bad probe count"));
    }
    if flat.len() != HEADER + count as usize * PROBE {
        return Err(harness("native_face probe count/layout mismatch"));
    }
    let mut discrete = Vec::new();
    let mut values = Vec::new();
    for (index, &v) in head.iter().enumerate() {
        if (5..9).contains(&index) || (16..20).contains(&index) {
            values.push(v);
        } else {
            discrete.push(integer(v)?);
        }
    }
    for probe in flat
        .get(HEADER..)
        .ok_or_else(|| harness("missing probes"))?
        .as_chunks::<PROBE>()
        .0
    {
        for (index, &v) in probe.iter().enumerate() {
            if (2..5).contains(&index) {
                values.push(v);
            } else {
                discrete.push(integer(v)?);
            }
        }
    }
    Ok(Output::new()
        .ints("native_face", discrete)
        .values("native_face", values))
}

fn integer(value: f64) -> Result<i64, HarnessError> {
    if !value.is_finite() || value.fract() != 0.0 || value.abs() > (1u64 << 53) as f64 {
        return Err(harness(format!(
            "native_face non-integral discrete result {value}"
        )));
    }
    Ok(value as i64)
}

fn identity(entity: EntityRef) -> (i64, u32) {
    match entity {
        EntityRef::Face(id) => (16002, id.index()),
        EntityRef::Loop(id) => (16003, id.index()),
        EntityRef::Loopuse(id) => (16004, id.index()),
        EntityRef::Edgeuse(id) => (16005, id.index()),
        EntityRef::Vertexuse(id) => (16006, id.index()),
        EntityRef::Brep(id) => (16011, id.index()),
        EntityRef::Region(id) => (16012, id.index()),
        EntityRef::Shell(id) => (16013, id.index()),
        EntityRef::Edge(id) => (16016, id.index()),
        EntityRef::Vertex(id) => (16021, id.index()),
        EntityRef::Faceuse(id) => (16022, id.index()),
    }
}

// The renumbered read (`Conventions::TOPOLOGY_FIXTURE`) owns each face's surface
// under key 1 + traversal-order face index.
// This mapping is explicit; kernel cache code never decodes an ObjectKey as an id.
fn key_of(entity: EntityRef) -> ObjectRef {
    let (type_code, index) = identity(entity);
    ObjectRef {
        type_code,
        key: ObjectKey(1 + u64::from(index)),
    }
}

fn object(out: &mut Vec<f64>, value: Option<EntityRef>) {
    match value {
        Some(value) => {
            let (kind, index) = identity(value);
            out.extend([kind as f64, f64::from(index)]);
        }
        None => out.extend([-1.0, -1.0]),
    }
}

/// An exact snapshot of the INPUT surface, retaining its real face owner/tolerance.
/// Planes are rebuilt from precisely these analytic members (without a NURB); do not invoke `Surface::clone`, which fixes B-spline knots again.
fn snapshot(surface: &Surface) -> SolidResult<Surface> {
    let mut copy = match surface.kind() {
        SurfaceKind::BSpline(s) => Surface::from(s.clone_exact()),
        SurfaceKind::Plane(s) => {
            let p = s.position();
            Surface::from(Plane::new(
                p.origin(),
                p.x_axis(),
                p.y_axis(),
                s.uv_scale(),
                &s.step_uv_domain(),
            ))
        }
        _ => {
            return Err(SolidError::invalid_input(
                "difftest::native_face",
                "inexact surface input",
            ))
        }
    };
    copy.set_owner(surface.owner());
    copy.set_owner_zone_tol_3d(surface.owner_zone_tol_3d());
    Ok(copy)
}

#[derive(Clone, Copy)]
struct Probe {
    mode: u8,
    edgeuse: i64,
    uv: Point2,
    tolerance: f64,
}

fn probes(k: &Kernel, brep: &Brep, face: FaceId, input: &Inputs) -> SolidResult<Vec<Probe>> {
    let domain = brep.face(face)?.uv_domain;
    let mut probes: Vec<_> = input
        .samples
        .iter()
        .map(|&[u, v, tolerance]| Probe {
            mode: 0,
            edgeuse: -1,
            uv: Point2::new(
                domain.min().x + u * (domain.max().x - domain.min().x),
                domain.min().y + v * (domain.max().y - domain.min().y),
            ),
            tolerance,
        })
        .collect();
    if input.boundary_probes {
        let loops = face_p4::upward_loopuses(brep, face, false, None)?;
        if loops.len() > 32 {
            return Err(SolidError::invalid_input(
                "difftest::native_face",
                "more than 32 boundary loops",
            ));
        }
        for lu in loops {
            let edges = solidcore::topology::loopuse::edgeuses(brep, lu, None, None)?;
            let eu = edges
                .first()
                .copied()
                .ok_or_else(|| SolidError::null_pointer("difftest::native_face::edgeuse"))?;
            let curve = solidcore::topology::edgeuse::p1::uv_trim_curve(brep, eu)?
                .0
                .ok_or_else(|| SolidError::null_pointer("difftest::native_face::uv_trim_curve"))?;
            let interval = curve.natural_interval();
            for mode in [1, 2] {
                let t = if mode == 1 {
                    (interval.min() + interval.max()) / 2.0
                } else {
                    interval.min()
                };
                let p = curve.evaluate_point(k, t)?;
                probes.push(Probe {
                    mode,
                    edgeuse: i64::from(eu.index()),
                    uv: Point2::new(p.x, p.y),
                    tolerance: 1e-5,
                });
            }
        }
    }
    Ok(probes)
}

fn status(error: SolidError) -> SolidResult<f64> {
    match error {
        e if solidcore::error::upstream_status(&e).is_some() => Ok(f64::from(
            solidcore::error::upstream_status(&e).unwrap_or(-1),
        )),
        SolidError::InvalidInput { .. } | SolidError::PortInvariant { .. } => Ok(1007.0),
        other => Err(other),
    }
}

fn test(out: &mut Vec<f64>, result: SolidResult<(bool, Option<EntityRef>)>) -> SolidResult<()> {
    match result {
        Ok((ok, value)) => {
            out.extend([SUCCESS, flag(ok)]);
            object(out, value);
        }
        Err(error) => {
            out.extend([status(error)?, 1.0]);
            object(out, None);
        }
    }
    Ok(())
}

fn classify(out: &mut Vec<f64>, result: SolidResult<(i32, Option<EntityRef>)>) -> SolidResult<()> {
    match result {
        Ok((class, value)) => {
            out.extend([SUCCESS, f64::from(class)]);
            object(out, value);
        }
        Err(error) => {
            out.extend([status(error)?, 100.0]);
            object(out, None);
        }
    }
    Ok(())
}

fn state(out: &mut Vec<f64>, cache: &SurfaceCache<EntityRef>, editing: bool) {
    out.extend([
        flag(editing),
        flag(cache.face_was_modified),
        flag(cache.process_boundary_curves),
        flag(cache.point_test_enabled),
        flag(cache.have_t_surface_cache),
        super::containment_code(cache.face_containment_done),
    ]);
    super::push_dom(out, &cache.uv_domain());
    out.push(cache.tree().map_or(0, |tree| tree.nodes().len()) as f64);
}

fn rust_record(input: &Inputs, brep: &mut Brep, face: FaceId) -> SolidResult<Vec<f64>> {
    let k = Kernel::default();
    let record = brep.face(face)?;
    let source = record
        .surface
        .as_ref()
        .ok_or_else(|| SolidError::null_pointer("difftest::native_face"))?;
    let mut out = vec![
        SUCCESS,
        f64::from(face.index()),
        source.type_code() as f64,
        f64::from(input.loops),
        flag(source.owner() == Some(key_of(EntityRef::Face(face)))),
    ];
    super::push_dom(&mut out, &record.uv_domain);
    let surface = snapshot(source)?;
    let mut cache: TrimSrfCache<EntityRef> =
        TrimSrfCache::new(surface, SurfaceCacheOptions::default());
    let tolerance = record.tolerance;
    cache.base_mut().set_owner_zone_tol_3d(tolerance);
    brep.set_editing_enabled(input.editing);
    let handle_of = |entity| Ok(entity);
    cache.bind_face(
        key_of(EntityRef::Face(face)),
        EntityRef::Face(face),
        tolerance,
    )?;
    if input.build || input.get_tree != 0 {
        let mut built = if input.build {
            cache.build_tree_with_face(&k, &mut BrepCacheFace { b: brep, f: face })
        } else {
            Ok(())
        };
        if built.is_ok() && input.get_tree != 0 {
            if input.get_tree == 2 {
                brep.set_editing_enabled(false);
            }
            built = cache
                .get_tree_with_face(&k, &mut BrepCacheFace { b: brep, f: face })
                .map(|_| ());
        }
        let build_status = match built {
            Ok(()) => SUCCESS,
            Err(error) => status(error)?,
        };
        out.push(build_status);
        cache.base_mut().face_was_modified = input.modified;
        state(&mut out, cache.base(), brep.editing_enabled());
        if build_status != SUCCESS {
            out.push(0.0);
            return Ok(out);
        }
    } else {
        out.push(-1.0);
        cache.base_mut().face_was_modified = input.modified;
        state(&mut out, cache.base(), brep.editing_enabled());
    }
    let probes = probes(&k, brep, face, input)?;
    let queries = PreparedFaceQueries::new(brep, face, &handle_of)?;
    out.push(probes.len() as f64);
    for probe in &probes {
        out.extend([
            f64::from(probe.mode),
            probe.edgeuse as f64,
            probe.uv.x,
            probe.uv.y,
            probe.tolerance,
        ]);
        let tolerance = input.test_tol.then_some(probe.tolerance);
        test(
            &mut out,
            cache.point_test_with(&k, probe.uv, tolerance, Some(&queries)),
        )?;
        classify(
            &mut out,
            cache.point_classify_with(
                &k,
                probe.uv,
                probe.tolerance,
                EntityRef::Face(face),
                &queries,
            ),
        )?;
    }
    // Consume into the base, exactly the shape retained by numerical surface solvers.
    // Do not rebuild or reconstruct a plain SurfaceCache and lose trimmed dispatch.
    let retained = cache.into_base();
    let mut at = HEADER;
    for probe in probes {
        let mut record = Vec::new();
        let tolerance = input.test_tol.then_some(probe.tolerance);
        test(
            &mut record,
            retained.point_test_with(&k, probe.uv, tolerance, Some(&queries)),
        )?;
        classify(
            &mut record,
            retained.point_classify_with(&k, probe.uv, probe.tolerance, &queries),
        )?;
        // The direct loop emitted 13 fields per probe; append each base record in
        // place to obtain the same 21-field native layout without reclassification.
        at += 13;
        out.splice(at..at, record);
        at += 8;
    }
    Ok(out)
}

pub(super) fn run_rust(value: &Value) -> Result<Output, HarnessError> {
    let input = parse(value)?;
    // The input B-rep is the Rust reader's own read of the file (no C++ state),
    // renumbered into the shim's `sc_topology_fixture.h` traversal order, its faces'
    // surfaces owned under the `(SmFace_TYPE, 1 + index)` identities `key_of` uses.
    let mut k = Kernel::default();
    let built = crate::own_builder::read_as(
        &mut k,
        &input.path,
        false,
        false,
        false,
        &crate::own_builder::Conventions::TOPOLOGY_FIXTURE,
    )?;
    let mut brep = match built {
        crate::own_builder::Built::Brep(b) => *b,
        crate::own_builder::Built::Failed(e) => {
            return Output::unported(&e).map_or_else(
                || Err(harness(format!("native_face Rust read failed: {e}"))),
                Ok,
            )
        }
    };
    let mut occurrence = input.occurrence;
    let mut selected = None;
    for (face, record) in brep.faces().iter() {
        let Some(surface) = record.surface.as_ref() else {
            continue;
        };
        if surface.type_code() != i64::from(input.surface_type) {
            continue;
        }
        let loops = face_p4::upward_loopuses(&brep, face, false, None)
            .map_err(|e| harness(e.to_string()))?;
        if loops.len() != input.loops as usize {
            continue;
        }
        if occurrence == 0 {
            selected = Some(face);
            break;
        }
        occurrence -= 1;
    }
    let face = selected.ok_or_else(|| harness("native_face selector did not match a face"))?;
    match rust_record(&input, &mut brep, face) {
        Ok(flat) => output(&flat),
        Err(error) => Output::unported(&error).map_or_else(
            || {
                Err(harness(format!(
                    "native_face Rust operation failed: {error}"
                )))
            },
            Ok,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_status_only_and_failed_build_records() {
        assert!(output(&[SUCCESS]).is_err());
        let mut failed = vec![0.0; HEADER];
        failed[0] = SUCCESS;
        failed[9] = 1001.0;
        assert!(output(&failed).is_err());
    }

    #[test]
    fn discrete_identity_changes_are_not_float_tolerated() {
        let mut record = vec![0.0; HEADER + PROBE];
        record[0] = SUCCESS;
        record[9] = SUCCESS;
        record[21] = 1.0;
        let original = output(&record).unwrap();
        record[HEADER + 8] = 1.0;
        let changed = output(&record).unwrap();
        assert_ne!(original.ints, changed.ints);
        assert_eq!(original.values, changed.values);
    }

    /// #20179: the fast-drop point test asks the face, not the cache build, whether to
    /// test. On every `native_face` case whose face has loop uses, the record reports point
    /// testing on, and every recorded point test (both probe slots) is the face's own
    /// classification at the effective tolerance (the input's, or the face's zone
    /// tolerance): inside or on (102 to 104) keeps the point, with the classifier's object.
    /// Each expectation is derived here from the face; none is a recorded row.
    #[test]
    fn point_tests_on_faces_with_loops_are_the_face_classification() {
        // the seven rows #20179 moved: each must be judged (a setup failure must not hide
        // one) and have a probe the face culls
        const MOVED: [&str; 7] = [
            "native_face_bspline_editing_does_not_implant_trims",
            "native_face_bspline_get_tree_after_editing_implants_trims",
            "native_face_bspline_get_tree_editing_rebuilds_standalone",
            "native_face_holed_plane_editing_keeps_standalone_flags",
            "native_face_holed_plane_get_tree_after_editing_implants_trims",
            "native_face_holed_plane_get_tree_editing_rebuilds_standalone",
            "native_face_holed_plane_get_tree_unbuilt_editing",
        ];
        use solidcore::surface::surface_cache::face_context::FaceQueries;
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let fx: Value = serde_json::from_str(
            &std::fs::read_to_string(
                root.join("fixtures/surface.trim_srf_cache/native_faces.json"),
            )
            .unwrap(),
        )
        .unwrap();
        let mut culled_in: std::collections::BTreeMap<String, usize> =
            std::collections::BTreeMap::new();
        let (mut faces, mut culled) = (0usize, 0usize);
        for case in fx["cases"].as_array().unwrap() {
            // every step fails the test by the case's name: a case that cannot run is not
            // a case that passed
            let name = case["name"].as_str().expect("a case name");
            let spec = case["inputs"]
                .get("native_face")
                .unwrap_or_else(|| panic!("{name}: no native_face inputs"));
            let raw = crate::fixtures::expand_inputs(&root, spec.clone())
                .unwrap_or_else(|e| panic!("{name}: inputs: {e:?}"));
            let input = parse(&raw).unwrap_or_else(|e| panic!("{name}: parse: {e:?}"));
            let mut k = Kernel::default();
            let built = crate::own_builder::read_as(
                &mut k,
                &input.path,
                false,
                false,
                false,
                &crate::own_builder::Conventions::TOPOLOGY_FIXTURE,
            )
            .unwrap_or_else(|e| panic!("{name}: read: {e:?}"));
            let crate::own_builder::Built::Brep(b) = built else {
                panic!("{name}: the read built no B-rep");
            };
            let mut brep = *b;
            let mut occ = input.occurrence;
            let mut sel = None;
            for (face, rec) in brep.faces().iter() {
                let Some(sf) = rec.surface.as_ref() else {
                    continue;
                };
                if sf.type_code() != i64::from(input.surface_type) {
                    continue;
                }
                if face_p4::upward_loopuses(&brep, face, false, None)
                    .unwrap()
                    .len()
                    != input.loops as usize
                {
                    continue;
                }
                if occ == 0 {
                    sel = Some(face);
                    break;
                }
                occ -= 1;
            }
            let face = sel.unwrap_or_else(|| panic!("{name}: no face matches the selector"));
            let flat = rust_record(&input, &mut brep, face)
                .unwrap_or_else(|e| panic!("{name}: the record failed: {e:?}"));
            if input.modified || !face_p4::has_loopuses(&brep, face).unwrap() {
                continue;
            }
            faces += 1;
            let mine = culled_in.entry(name.to_string()).or_insert(0);
            assert_eq!(flat[13], 1.0, "{name}: point testing is on");
            let handle_of = |e| Ok(e);
            let q = PreparedFaceQueries::new(&brep, face, &handle_of).unwrap();
            for (pi, p) in flat[HEADER..].chunks(PROBE).enumerate() {
                let uv = Point2::new(p[2], p[3]);
                let tol = if input.test_tol {
                    p[4]
                } else {
                    q.face_zone_tol_3d(EntityRef::Face(face)).unwrap()
                };
                let (class, obj) = q
                    .face_point_classify(&k, EntityRef::Face(face), uv, tol)
                    .unwrap();
                let mut want = vec![SUCCESS, flag(matches!(class, 102..=104))];
                object(&mut want, obj);
                for off in [5usize, 13] {
                    assert_eq!(&p[off..off + 4], &want[..], "{name} probe {pi} off {off}");
                    if p[off + 1] == 0.0 {
                        culled += 1;
                        *mine += 1;
                    }
                }
            }
        }
        for name in MOVED {
            let n = culled_in
                .get(name)
                .unwrap_or_else(|| panic!("{name}: not judged (setup failed or skipped)"));
            assert!(*n > 0, "{name}: no probe is culled");
        }
        assert!(faces >= MOVED.len(), "{faces} faces with loop uses");
        assert!(culled > 0, "no probe is culled");
    }
}
