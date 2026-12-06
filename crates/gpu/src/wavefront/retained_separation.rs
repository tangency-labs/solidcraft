//! Conservative clearance and containment for the opt-in optical-array host.
//! The caller has already certified each dielectric shell and supplies the
//! exact camera-relative f32 coordinates that the GPU will traverse.
use super::optical_components::{Triangle, component_membership};
use super::{OpticalVolume, Triangle as PackedTriangle, scene_error};
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    job::{CancelToken, ErrorCode, JobError, Result},
    optical_boundary::{ContactIndex, forbidden_contact},
};

pub(super) const MAX_QUERY_STEPS: usize = 8_000_000;
const MIN_CLEARANCE: f64 = 0.001;

fn v(p: [f64; 3]) -> Vec3 {
    Vec3::new(p[0], p[1], p[2])
}

fn proven_gap(a: [Vec3; 3], b: [Vec3; 3], clearance: f64) -> bool {
    let origin = a[0];
    let a = a.map(|p| p - origin);
    let b = b.map(|p| p - origin);
    let edges = |t: [Vec3; 3]| [t[1] - t[0], t[2] - t[1], t[0] - t[2]];
    let ae = edges(a);
    let be = edges(b);
    let an = ae[0].cross(ae[1]);
    let bn = be[0].cross(be[1]);
    let separated = |axis: Vec3| {
        let norm2 = axis.dot(axis);
        if norm2 == 0.0 || !norm2.is_finite() {
            return false;
        }
        let interval = |t: [Vec3; 3]| {
            t.map(|p| axis.dot(p))
                .into_iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), d| {
                    (lo.min(d), hi.max(d))
                })
        };
        let (alo, ahi) = interval(a);
        let (blo, bhi) = interval(b);
        // Any stable separating axis is sufficient; a missed axis only causes
        // a refusal. Account for f64 projection error before using the gap.
        let error = 128.0
            * f64::EPSILON
            * a.iter()
                .chain(&b)
                .map(|p| {
                    axis.x.abs() * p.x.abs() + axis.y.abs() * p.y.abs() + axis.z.abs() * p.z.abs()
                })
                .fold(0.0_f64, f64::max);
        (blo - ahi).max(alo - bhi) > clearance * norm2.sqrt() + error
    };
    [
        Vec3::new(1.0, 0.0, 0.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(0.0, 0.0, 1.0),
        an,
        bn,
    ]
    .into_iter()
    .any(separated)
        || ae.iter().any(|e| be.iter().any(|f| separated(e.cross(*f))))
        || ae.iter().any(|e| separated(an.cross(*e)))
        || be.iter().any(|e| separated(bn.cross(*e)))
}

/// Geometric evidence only. None of the rejected relations authorizes a
/// material closure, or permits bypassing the retained separation guard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PairEvidence {
    Separated,
    SurfaceConflict,
    ClearanceUnproved,
    InteriorComponent,
    ContainmentUnproved,
}

fn membership_evidence(
    shell: &[Triangle],
    subject: &[Triangle],
    cancel: &CancelToken,
) -> Result<PairEvidence> {
    let membership = component_membership(shell, subject, cancel)?;
    Ok(if membership.unresolved != 0 {
        PairEvidence::ContainmentUnproved
    } else if membership.inside != 0 {
        PairEvidence::InteriorComponent
    } else if membership.outside == 0 {
        PairEvidence::ContainmentUnproved
    } else {
        PairEvidence::Separated
    })
}

fn classify_pair(
    a: &[Triangle],
    b: &[Triangle],
    both_shells: bool,
    clearance: f64,
    steps: &mut usize,
    cancel: &CancelToken,
) -> Result<PairEvidence> {
    cancel.check()?;
    let load = |i: usize| b.get(i).map(|t| t.map(v));
    let mut index = ContactIndex::new(b.len())?;
    while !index.step(load, cancel)? {}
    let mut clearance_unproved = false;
    for tri in a {
        let gap_bounds = |axis: usize| {
            (
                tri.iter().map(|p| p[axis]).fold(f64::INFINITY, f64::min) - 2.0 * clearance,
                tri.iter()
                    .map(|p| p[axis])
                    .fold(f64::NEG_INFINITY, f64::max)
                    + 2.0 * clearance,
            )
        };
        let [(lx, hx), (ly, hy), (lz, hz)] = [0, 1, 2].map(gap_bounds);
        let mut query = index.query([
            Vec3::new(lx, ly, lz),
            Vec3::new(hx, hy, hz),
            Vec3::new(lx, hy, lz),
        ])?;
        let source = tri.map(v);
        while let Some(entry) = index.query_step(&mut query, cancel)? {
            if *steps == 0 {
                return Err(JobError::new(
                    ErrorCode::LimitExceeded,
                    "Penumbra retained optical contact query budget exceeded",
                ));
            }
            *steps -= 1;
            if let Some(i) = entry {
                let target =
                    load(i).ok_or_else(|| scene_error("invalid retained contact index"))?;
                if forbidden_contact(source, target, false) {
                    return Ok(PairEvidence::SurfaceConflict);
                }
                if !proven_gap(source, target, clearance) {
                    clearance_unproved = true;
                }
            }
        }
    }
    // A merely unproved gap must not hide a definite surface conflict in
    // the same pair. Cancellation or an incomplete budget still wins.
    if clearance_unproved {
        return Ok(PairEvidence::ClearanceUnproved);
    }
    let evidence = membership_evidence(a, b, cancel)?;
    if both_shells && evidence == PairEvidence::Separated {
        membership_evidence(b, a, cancel)
    } else {
        Ok(evidence)
    }
}

pub(super) fn certify_pair(
    a: &[Triangle],
    b: &[Triangle],
    both_shells: bool,
    clearance: f64,
    steps: &mut usize,
    cancel: &CancelToken,
) -> Result<()> {
    check_evidence(classify_pair(a, b, both_shells, clearance, steps, cancel)?)
}

fn check_evidence(evidence: PairEvidence) -> Result<()> {
    match evidence {
        PairEvidence::Separated => Ok(()),
        PairEvidence::SurfaceConflict => Err(scene_error(
            "Penumbra rejects touching or overlapping surfaces",
        )),
        PairEvidence::ClearanceUnproved => Err(scene_error(
            "Penumbra cannot certify sufficient optical clearance",
        )),
        PairEvidence::InteriorComponent => Err(scene_error(
            "Penumbra optical separation cannot certify exterior-only components (interior component)",
        )),
        PairEvidence::ContainmentUnproved => Err(scene_error(
            "Penumbra optical separation cannot certify exterior-only components (membership unresolved)",
        )),
    }
}

pub(super) fn clearance_if_close(
    (alo, ahi): ([f64; 3], [f64; 3]),
    (blo, bhi): ([f64; 3], [f64; 3]),
) -> Option<f64> {
    let scale = [alo, ahi, blo, bhi]
        .into_iter()
        .flatten()
        .map(f64::abs)
        .fold(1.0_f64, f64::max);
    let clearance = MIN_CLEARANCE.max(32.0 * f64::from(f32::EPSILON) * scale);
    (!(0..3).any(|axis| blo[axis] - ahi[axis] > clearance || alo[axis] - bhi[axis] > clearance))
        .then_some(clearance)
}

/// Proof over the retained packed facets, independent of the lighting and
/// material model. Reporting this evidence does not authorize the pair.
pub(super) fn transverse_box_evidence(
    shell: impl IntoIterator<Item = [[f32; 3]; 3]>,
    support: &[[[f32; 3]; 3]],
    eye: [f32; 3],
    lo: [f32; 3],
    hi: [f32; 3],
    cancel: &CancelToken,
) -> Result<usize> {
    cancel.check()?;
    super::certify_glass_box(
        support,
        eye,
        lo,
        hi,
        super::closed_mesh::TILED_PLACEMENT_EXTENT_MM,
    )?;
    // A convex triangle with both a strictly interior and a strictly
    // exterior vertex crosses the box boundary. A flat common support is
    // not this class; the axis bounds test conservatively refuses any
    // possibly overlapping coplanar footprint.
    // The box certificate supplies nondegenerate outward face triangles.
    // These are the exact packed coordinates; widening is lossless.
    let support_planes: Vec<_> = support
        .iter()
        .map(|&face| {
            let axis = (0..3)
                .find(|&k| face[0][k] == face[1][k] && face[0][k] == face[2][k])
                .expect("certified box face");
            (axis, face[0][axis], face.map(|p| v(p.map(f64::from))))
        })
        .collect();
    let mut crossing = 0;
    for vertices in shell {
        cancel.check()?;
        if (0..3).any(|axis| {
            [lo[axis], hi[axis]].into_iter().any(|plane| {
                vertices.iter().all(|p| p[axis] == plane)
                    && (0..3).filter(|k| *k != axis).all(|k| {
                        vertices.iter().any(|p| p[k] >= lo[k])
                            && vertices.iter().any(|p| p[k] <= hi[k])
                    })
            })
        }) {
            return Err(scene_error(
                "Penumbra curved contact refuses a shared support plane",
            ));
        }
        // An independent one-sided vertex/edge contact still has ambiguous
        // ownership even if another facet proves a transverse crossing.
        // On an axis-aligned plane the side comparisons are exact. Use the
        // adaptive predicates only for the face-footprint test (Shewchuk,
        // 1997), so a coplanar extension of the plane is not a contact.
        for &(axis, plane, support_face) in &support_planes {
            let signs = vertices.map(|p| (p[axis] < plane, p[axis] > plane));
            if signs.contains(&(false, false))
                && !(signs.contains(&(true, false)) && signs.contains(&(false, true)))
                && forbidden_contact(vertices.map(|p| v(p.map(f64::from))), support_face, false)
            {
                return Err(scene_error(
                    "Penumbra curved contact refuses a tangent point or edge on the support",
                ));
            }
        }
        let inside = |p: [f32; 3]| (0..3).all(|k| p[k] > lo[k] + 0.001 && p[k] < hi[k] - 0.001);
        let outside = |p: [f32; 3]| (0..3).any(|k| p[k] < lo[k] - 0.001 || p[k] > hi[k] + 0.001);
        crossing +=
            usize::from(vertices.into_iter().any(inside) && vertices.into_iter().any(outside));
    }
    if crossing == 0 {
        return Err(scene_error(
            "Penumbra curved contact needs a distinct transverse box crossing",
        ));
    }
    Ok(crossing)
}

// Last-resort explanation after the production gate has already refused.
fn add_convex_diagnosis(
    error: JobError,
    shell: &[Triangle],
    opaque: &[Triangle],
    cancel: &CancelToken,
) -> JobError {
    match super::convex_contact::inspect(shell, opaque, cancel) {
        Ok(Some(w)) if w.straddling_facets != 0 || w.coplanar_touch_facets != 0 => JobError {
            message: format!(
                "{}; certified convex support in packed geometry ({} inside-to-outside facets, {} coplanar touching facets); single-interface transport not qualified",
                error.message, w.straddling_facets, w.coplanar_touch_facets
            ),
            code: error.code,
        },
        Err(refusal) if refusal.code == ErrorCode::Cancelled => refusal,
        // Missing evidence never proves separation or changes the original gate.
        _ => error,
    }
}

fn add_transverse_diagnosis(
    error: JobError,
    shell: &[Triangle],
    opaque: &[Triangle],
    eye: [f32; 3],
    bounds: ([f64; 3], [f64; 3]),
    cancel: &CancelToken,
) -> JobError {
    if error.code != ErrorCode::InvalidScene {
        return error;
    }
    if opaque.len() != 12 {
        return add_convex_diagnosis(error, shell, opaque, cancel);
    }
    let to_packed = |t: &Triangle| t.map(|p| p.map(|x| x as f32));
    let support: Vec<_> = opaque.iter().map(to_packed).collect();
    match transverse_box_evidence(
        shell.iter().map(to_packed),
        &support,
        eye,
        bounds.0.map(|x| x as f32),
        bounds.1.map(|x| x as f32),
        cancel,
    ) {
        Ok(n) => JobError {
            message: format!(
                "{}; transverse crossing in packed traversal geometry ({n} crossing facets); the normal profile has no qualified optical interface for this pair",
                error.message
            ),
            code: error.code,
        },
        Err(refusal) if refusal.code != ErrorCode::InvalidScene => refusal,
        Err(_) => add_convex_diagnosis(error, shell, opaque, cancel),
    }
}

// Diagnose the first rejected glass/opaque pair only. A shared support in
// packed traversal geometry does not distinguish an authored bond from a
// smaller-than-resolution gap or penetration. Never replace the refusal.
fn describe_rejected_pair(
    error: JobError,
    shell: &[Triangle],
    opaque: &[Triangle],
    cancel: &CancelToken,
) -> JobError {
    if error.code != ErrorCode::InvalidScene || opaque.len() != 12 {
        return error;
    }
    match super::bonded_support::certify_bonded_support(shell, opaque, cancel) {
        Ok(bond) => JobError {
            message: format!(
                concat!(
                    "{}; shared support in packed traversal geometry ({} glass primitives); ",
                    "authored contact is not certified and single-interface transport is not enabled",
                ),
                error.message,
                bond.bonded_glass_primitive_count()
            ),
            code: error.code,
        },
        Err(refusal) if refusal.code != ErrorCode::InvalidScene => refusal,
        // A failed certificate is not proof of overlap or of disjointness.
        Err(_) => error,
    }
}

type Bounds = ([f64; 3], [f64; 3]);

struct BodyRange {
    bounds: Bounds,
    facets: usize,
}

fn body_index(occurrence: u32, count: usize) -> Result<usize> {
    occurrence
        .checked_sub(1)
        .map(|i| i as usize)
        .filter(|&i| i < count)
        .ok_or_else(|| scene_error("invalid retained optical occurrence"))
}

fn inventory(
    packed: &[PackedTriangle],
    count: usize,
    cancel: &CancelToken,
) -> Result<Vec<BodyRange>> {
    let mut inventory: Vec<_> = (0..count)
        .map(|_| BodyRange {
            bounds: ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]),
            facets: 0,
        })
        .collect();
    for tri in packed {
        cancel.check()?;
        let body = &mut inventory[body_index(tri.occurrence, count)?];
        body.facets += 1;
        for p in tri.vertices {
            for (axis, x) in p.into_iter().enumerate() {
                if !x.is_finite() {
                    return Err(scene_error("nonfinite retained optical coordinate"));
                }
                body.bounds.0[axis] = body.bounds.0[axis].min(f64::from(x));
                body.bounds.1[axis] = body.bounds.1[axis].max(f64::from(x));
            }
        }
    }
    Ok(inventory)
}

/// This single candidate predicate governs both materialization and the exact
/// pass. It preserves the captured shell/body order and the limited waiver.
fn candidate_clearance(
    bodies: &[BodyRange],
    shell: usize,
    other: usize,
    other_mesh: bool,
    certified: Option<(usize, usize)>,
) -> Option<f64> {
    if shell == other
        || bodies[other].facets == 0
        || (other_mesh && other < shell)
        || certified == Some((shell, other))
    {
        return None;
    }
    clearance_if_close(bodies[shell].bounds, bodies[other].bounds)
}

fn materialize_candidates(
    packed: &[PackedTriangle],
    inventory: &[BodyRange],
    selected: &[bool],
    cancel: &CancelToken,
) -> Result<Vec<Vec<Triangle>>> {
    let mut bodies = Vec::with_capacity(inventory.len());
    for (body, selected) in inventory.iter().zip(selected) {
        cancel.check()?;
        let mut triangles = Vec::new();
        if *selected {
            triangles.try_reserve_exact(body.facets).map_err(|_| {
                JobError::new(
                    ErrorCode::AllocationFailed,
                    "Penumbra retained optical candidates exceeded the allocation budget",
                )
            })?;
        }
        bodies.push(triangles);
    }
    for tri in packed {
        cancel.check()?;
        let i = body_index(tri.occurrence, inventory.len())?;
        if selected[i] {
            bodies[i].push(tri.vertices.map(|p| p.map(f64::from)));
        }
    }
    Ok(bodies)
}

pub(super) fn validate(
    packed: &[PackedTriangle],
    glass: &[OpticalVolume],
    count: usize,
    certified_curved_pair: Option<(usize, usize)>,
    cancel: &CancelToken,
) -> Result<()> {
    separation(packed, glass, count, certified_curved_pair, false, cancel).map(drop)
}

pub(super) fn surface_fallbacks(
    packed: &[PackedTriangle],
    glass: &[OpticalVolume],
    count: usize,
    cancel: &CancelToken,
) -> Result<Vec<bool>> {
    separation(packed, glass, count, None, true, cancel)
}

fn separation(
    packed: &[PackedTriangle],
    glass: &[OpticalVolume],
    count: usize,
    certified_curved_pair: Option<(usize, usize)>,
    surface_fallback: bool,
    cancel: &CancelToken,
) -> Result<Vec<bool>> {
    let inventory = inventory(packed, count, cancel)?;
    let mut fallback = vec![false; count];
    let mut optics = vec![None; count];
    for shell in glass {
        let slot = optics
            .get_mut(shell.body)
            .ok_or_else(|| scene_error("invalid retained optical body"))?;
        if slot.replace(shell).is_some() || inventory[shell.body].facets == 0 {
            return Err(scene_error("missing or duplicate retained optical body"));
        }
    }
    let shells = || glass.iter().filter(|s| s.mesh);
    let mut selected = vec![false; count];
    for shell in shells() {
        for (i, other) in optics.iter().enumerate() {
            cancel.check()?;
            if !other.is_some_and(|g| !g.mesh)
                && candidate_clearance(
                    &inventory,
                    shell.body,
                    i,
                    other.is_some_and(|g| g.mesh),
                    certified_curved_pair,
                )
                .is_some()
            {
                selected[shell.body] = true;
                selected[i] = true;
            }
        }
    }
    // Stage exact f64 facets only where the unchanged broad phase needs them.
    // Analytic pairs still refuse on bounds and do not need widened geometry.
    let bodies = materialize_candidates(packed, &inventory, &selected, cancel)?;
    let mut steps = MAX_QUERY_STEPS;
    for shell in shells() {
        for (i, other) in optics.iter().copied().enumerate() {
            cancel.check()?;
            let Some(clearance) = candidate_clearance(
                &inventory,
                shell.body,
                i,
                other.is_some_and(|g| g.mesh),
                certified_curved_pair,
            ) else {
                continue;
            };
            let body = &bodies[i];
            if surface_fallback {
                // A failed optical proof affects the implicated shells,
                // never unrelated geometry. Real resource/cancel errors
                // still propagate; only the proof quota permits a fallback.
                let doubtful = if other.is_some_and(|g| !g.mesh) || steps == 0 {
                    true
                } else {
                    match classify_pair(&bodies[shell.body], body, other.is_some(), clearance, &mut steps, cancel) {
                        Ok(evidence) => evidence != PairEvidence::Separated,
                        Err(e) if steps == 0 && e.code == ErrorCode::LimitExceeded => true,
                        Err(e) => return Err(e),
                    }
                };
                if doubtful {
                    fallback[shell.body] = true;
                    if other.is_some_and(|g| g.mesh) { fallback[i] = true; }
                }
                continue;
            }
            let checked = if other.is_some_and(|g| !g.mesh) {
                Err(scene_error(
                    "Penumbra retains the bounds guard for analytic optical volumes",
                ))
            } else {
                certify_pair(
                    &bodies[shell.body],
                    body,
                    other.is_some(),
                    clearance,
                    &mut steps,
                    cancel,
                )
            };
            checked.map_err(|error| {
                let mut error = if other.is_none() {
                    let evidence = describe_rejected_pair(error, &bodies[shell.body], body, cancel);
                    add_transverse_diagnosis(
                        evidence,
                        &bodies[shell.body],
                        body,
                        shell.eye,
                        inventory[i].bounds,
                        cancel,
                    )
                } else {
                    error
                };
                // Both are the captured zero-based body order used by render.scene.
                // Keep cancellation/resource semantics, and do not weaken the test.
                if error.code == ErrorCode::InvalidScene {
                    error.message = format!(
                        "{} (render.scene indices: optical body {}, other body {i})",
                        error.message, shell.body
                    );
                }
                error
            })?;
        }
    }
    Ok(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tetra(offset: f64, scale: f64) -> [Triangle; 4] {
        let vertices = [[0., 0., 0.], [8., 0., 0.], [0., 8., 0.], [0., 0., 8.]]
            .map(|p| p.map(|x| x * scale + offset));
        [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]].map(|f| f.map(|i| vertices[i]))
    }
    fn packed(occurrence: u32, vertices: [[f32; 3]; 3]) -> PackedTriangle {
        PackedTriangle {
            occurrence,
            vertices,
            capture_index: 0,
            receiver: crate::wavefront::core::ReceiverTag::None,
            ggx_alpha: 0.,
            dielectric_f0: 0.,
            passive_stage: false,
            multiple_scattering: false,
            brush: [0.; 4],
            color: [0.; 4],
            normals: [[0.; 3]; 3],
            optics_or_coat: [0.; 4],
        }
    }

    #[test]
    fn retained_staging_omits_distant_geometry_without_changing_candidate_facets() {
        let near = [[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]];
        let far = near.map(|p| p.map(|x| x + 20.));
        let input = [
            packed(3, far),
            packed(1, near),
            packed(2, near),
            packed(3, far),
        ];
        let c = CancelToken::default();
        let mut reverse = input.clone();
        reverse.reverse();
        for input in [input, reverse] {
            let facts = inventory(&input, 4, &c).unwrap();
            assert!(candidate_clearance(&facts, 0, 1, false, None).is_some());
            assert!(candidate_clearance(&facts, 0, 2, false, None).is_none());
            assert!(candidate_clearance(&facts, 0, 3, false, None).is_none());
            assert!(candidate_clearance(&facts, 1, 0, true, None).is_none());
            assert!(candidate_clearance(&facts, 0, 1, false, Some((0, 1))).is_none());
            let exact =
                materialize_candidates(&input, &facts, &[true, true, false, false], &c).unwrap();
            assert_eq!(exact[0], vec![near.map(|p| p.map(f64::from))]);
            assert_eq!(exact[0], exact[1]);
            assert!(exact[2].is_empty() && exact[3].is_empty());
        }
    }

    #[test]
    fn retained_inventory_refuses_bad_occurrence_nonfinite_and_cancellation() {
        let c = CancelToken::default();
        for occurrence in [0, 2] {
            let e = inventory(&[packed(occurrence, [[0.; 3]; 3])], 1, &c)
                .err()
                .unwrap();
            assert_eq!(e.code, ErrorCode::InvalidScene);
        }
        let e = inventory(&[packed(1, [[f32::NAN; 3]; 3])], 1, &c)
            .err()
            .unwrap();
        assert_eq!(e.code, ErrorCode::InvalidScene);
        c.cancel();
        let e = inventory(&[packed(1, [[0.; 3]; 3])], 1, &c).err().unwrap();
        assert_eq!(e.code, ErrorCode::Cancelled);
    }

    #[test]
    fn transverse_geometry_is_evidence_without_contact_admission() {
        let v = [
            [0., 0., 0.],
            [2., 0., 0.],
            [2., 2., 0.],
            [0., 2., 0.],
            [0., 0., 2.],
            [2., 0., 2.],
            [2., 2., 2.],
            [0., 2., 2.],
        ];
        let box_faces = [
            [0, 2, 1],
            [0, 3, 2],
            [4, 5, 6],
            [4, 6, 7],
            [0, 1, 5],
            [0, 5, 4],
            [1, 2, 6],
            [1, 6, 5],
            [2, 3, 7],
            [2, 7, 6],
            [3, 0, 4],
            [3, 4, 7],
        ]
        .map(|tri| tri.map(|i| v[i]));
        let eye = [0., 0., -4.];
        let lo = [0.; 3];
        let hi = [2.; 3];
        let c = CancelToken::default();
        let crossing = [[[1., 1., 1.], [-1., 1., 1.], [1., 3., 1.]]];
        assert_eq!(
            transverse_box_evidence(crossing, &box_faces, eye, lo, hi, &c).unwrap(),
            1
        );
        let shared = [[[0., 0., 0.], [1., 0., 0.], [0., 1., 0.]]];
        assert!(
            transverse_box_evidence(shared, &box_faces, eye, lo, hi, &c)
                .unwrap_err()
                .message
                .contains("shared support plane")
        );
        let grazing = [[0., 1., 1.], [-1., 1., 1.], [0., 3., 1.]];
        let tangent = [[0., 1., 1.], [-1., 1., 1.], [-1., 1.5, 1.]];
        let tangent_inside = [[0., 1., 1.], [1., 1., 1.], [1., 1.5, 1.]];
        for one_sided in [grazing, tangent, tangent_inside] {
            for facets in [[one_sided, crossing[0]], [crossing[0], one_sided]] {
                assert!(
                    transverse_box_evidence(facets, &box_faces, eye, lo, hi, &c)
                        .unwrap_err()
                        .message
                        .contains("tangent point or edge"),
                );
            }
        }
        let outside_footprint = [[0., 3., 1.], [-1., 1., 1.], [-1., 1.5, 1.]];
        let mut reversed_support = box_faces;
        reversed_support.reverse();
        assert_eq!(
            transverse_box_evidence(
                [crossing[0], outside_footprint],
                &reversed_support,
                eye,
                lo,
                hi,
                &c,
            )
            .unwrap(),
            1,
        );
        assert!(transverse_box_evidence(crossing, &box_faces[..11], eye, lo, hi, &c).is_err());

        let to_f64 = |t: [[f32; 3]; 3]| t.map(|p| p.map(f64::from));
        let base = scene_error("original refusal");
        let diagnosis = add_transverse_diagnosis(
            base.clone(),
            &crossing.map(to_f64),
            &box_faces.map(to_f64),
            eye,
            (lo.map(f64::from), hi.map(f64::from)),
            &c,
        );
        assert_eq!(diagnosis.code, base.code);
        assert!(
            diagnosis
                .message
                .starts_with("original refusal; transverse crossing")
        );
        assert!(diagnosis.message.contains("no qualified optical interface"));
        c.cancel();
        assert_eq!(
            transverse_box_evidence(crossing, &box_faces, eye, lo, hi, &c)
                .unwrap_err()
                .code,
            ErrorCode::Cancelled
        );
    }

    #[test]
    fn convex_evidence_extends_diagnostics_without_extending_admission() {
        let c = CancelToken::default();
        let support = tetra(0.0, 1.0);
        let transform = |[x, y, z]: [f64; 3]| [x - y + 32., x + y - 16., z + 4.];
        let support = support.map(|t| t.map(transform));
        let facet = [[[1., 1., 1.], [-1., 1., 1.], [1., 2., 1.]]].map(|t| t.map(transform));
        let error = scene_error("unchanged production gate");
        let witnessed = add_transverse_diagnosis(
            error.clone(),
            &facet,
            &support,
            [0.; 3],
            ([0.; 3], [0.; 3]),
            &c,
        );
        assert_eq!(witnessed.code, error.code);
        assert!(witnessed.message.starts_with(&error.message));
        assert!(witnessed.message.contains("1 inside-to-outside facets"));
        assert!(witnessed.message.contains("transport not qualified"));
    }

    #[test]
    fn exact_face_changes_refusal_but_a_float32_crossing_does_not() {
        let cap = [[0., 0.], [4., 0.], [4., 4.], [0., 4.]];
        let prism = |points: [[f64; 2]; 4], lo, hi| {
            let at = |i: usize| {
                let [x, y] = points[i % 4];
                [x, y, if i < 4 { lo } else { hi }]
            };
            [
                [0, 3, 1],
                [1, 3, 2],
                [4, 5, 7],
                [5, 6, 7],
                [0, 1, 4],
                [1, 5, 4],
                [1, 2, 5],
                [2, 6, 5],
                [2, 3, 6],
                [3, 7, 6],
                [3, 0, 7],
                [0, 4, 7],
            ]
            .map(|t| t.map(at))
        };
        let shell: Vec<_> = prism(cap, 2., 4.)
            .into_iter()
            .flat_map(|[a, b, c]| {
                let mid = |a: [f64; 3], b: [f64; 3]| std::array::from_fn(|i| (a[i] + b[i]) * 0.5);
                let (m, n, r) = (mid(a, b), mid(b, c), mid(c, a));
                [[a, m, r], [m, b, n], [r, n, c], [m, n, r]]
            })
            .collect();
        let support = [[1., 1.], [3., 1.], [3., 3.], [1., 3.]];
        let c = CancelToken::default();
        for (z, witnesses) in [
            (4., true),
            (f64::from(f32::from_bits(4_f32.to_bits() - 1)), false),
            (f64::from(f32::from_bits(4_f32.to_bits() + 1)), false),
        ] {
            let block = prism(support, z, 6.);
            let unchanged = scene_error("original refusal");
            let actual = describe_rejected_pair(unchanged.clone(), &shell, &block, &c);
            assert_eq!(actual.code, ErrorCode::InvalidScene);
            if witnesses {
                assert!(actual.message.starts_with("original refusal;"));
                assert!(
                    actual
                        .message
                        .contains("shared support in packed traversal geometry")
                );
                assert!(actual.message.contains("authored contact is not certified"));
            } else {
                assert_eq!(actual, unchanged);
            }
        }
        let block = prism(support, 4., 6.);
        c.cancel();
        assert_eq!(
            describe_rejected_pair(scene_error("original refusal"), &shell, &block, &c).code,
            ErrorCode::Cancelled
        );
    }

    #[test]
    fn disjoint_overlapping_bounds_and_nested_are_distinct() {
        let a = tetra(0.0, 1.0);
        let c = CancelToken::default();
        for both in [false, true] {
            certify_pair(
                &a,
                &tetra(3.0, 0.1),
                both,
                MIN_CLEARANCE,
                &mut MAX_QUERY_STEPS.clone(),
                &c,
            )
            .unwrap();
            assert!(
                certify_pair(
                    &a,
                    &tetra(1.0, 0.01),
                    both,
                    MIN_CLEARANCE,
                    &mut MAX_QUERY_STEPS.clone(),
                    &c
                )
                .is_err()
            );
        }
        assert!(
            certify_pair(
                &tetra(1.0, 0.01),
                &a,
                true,
                MIN_CLEARANCE,
                &mut MAX_QUERY_STEPS.clone(),
                &c
            )
            .is_err()
        );
        // An open or closed opaque skin can surround a shell without its
        // surface ever entering the glass. It is not treated as a medium.
        certify_pair(
            &tetra(1.0, 0.01),
            &a,
            false,
            MIN_CLEARANCE,
            &mut MAX_QUERY_STEPS.clone(),
            &c,
        )
        .unwrap();
    }
    #[test]
    fn geometric_classification_does_not_conflate_intersection_clearance_and_membership() {
        let a = tetra(0.0, 1.0);
        let c = CancelToken::default();
        for (offset, scale, expected) in [
            (3.0, 0.1, PairEvidence::Separated),
            (1.0, 0.01, PairEvidence::InteriorComponent),
            (2.4, 0.1, PairEvidence::SurfaceConflict),
            (8.0 / 3.0 + 0.0001, 0.1, PairEvidence::ClearanceUnproved),
        ] {
            let b = tetra(offset, scale);
            let actual = classify_pair(
                &a,
                &b,
                true,
                MIN_CLEARANCE,
                &mut MAX_QUERY_STEPS.clone(),
                &c,
            );
            assert_eq!(actual.unwrap(), expected);
            let reversed = classify_pair(
                &b,
                &a,
                true,
                MIN_CLEARANCE,
                &mut MAX_QUERY_STEPS.clone(),
                &c,
            );
            assert_eq!(reversed.unwrap(), expected);
        }
        let b = tetra(3.0, 0.1);
        assert_eq!(
            classify_pair(&a, &b, true, MIN_CLEARANCE, &mut 0, &c)
                .unwrap_err()
                .code,
            ErrorCode::LimitExceeded
        );
        c.cancel();
        assert_eq!(
            classify_pair(
                &a,
                &b,
                true,
                MIN_CLEARANCE,
                &mut MAX_QUERY_STEPS.clone(),
                &c
            )
            .unwrap_err()
            .code,
            ErrorCode::Cancelled
        );
    }

    #[test]
    fn definite_crossing_takes_precedence_over_unproved_gap_in_either_order() {
        let c = CancelToken::default();
        let b0 = [[0., 0., 0.], [2., 0., 0.], [0., 2., 0.]];
        let b1 = b0.map(|[x, y, z]| [x + 8., y, z]);
        let near = b0.map(|[x, y, _]| [x, y, 1. / 2048.]);
        let crossing = [[8.25, 0.25, -1.], [8.75, 0.25, 1.], [8.25, 0.75, 1.]];
        assert_eq!(
            classify_pair(
                &[near],
                &[b0],
                false,
                MIN_CLEARANCE,
                &mut MAX_QUERY_STEPS.clone(),
                &c
            )
            .unwrap(),
            PairEvidence::ClearanceUnproved
        );
        for a in [[near, crossing], [crossing, near]] {
            for b in [[b0, b1], [b1, b0]] {
                assert_eq!(
                    classify_pair(
                        &a,
                        &b,
                        false,
                        MIN_CLEARANCE,
                        &mut MAX_QUERY_STEPS.clone(),
                        &c
                    )
                    .unwrap(),
                    PairEvidence::SurfaceConflict
                );
            }
        }
        let max = &mut 0;
        assert_eq!(
            classify_pair(&[near, crossing], &[b0, b1], false, MIN_CLEARANCE, max, &c)
                .unwrap_err()
                .code,
            ErrorCode::LimitExceeded
        );
    }

    #[test]
    fn contact_near_contact_and_query_budget_fail_closed() {
        let a = tetra(0.0, 1.0);
        let c = CancelToken::default();
        for p in [2.4, 8.0 / 3.0, 8.0 / 3.0 + 0.0001] {
            assert!(
                certify_pair(
                    &a,
                    &tetra(p, 0.1),
                    true,
                    MIN_CLEARANCE,
                    &mut MAX_QUERY_STEPS.clone(),
                    &c
                )
                .is_err()
            );
        }
        let e = certify_pair(&a, &tetra(3.0, 0.1), true, MIN_CLEARANCE, &mut 0, &c).unwrap_err();
        assert_eq!(e.code, ErrorCode::LimitExceeded);
        c.cancel();
        assert!(
            certify_pair(
                &a,
                &tetra(3.0, 0.1),
                true,
                MIN_CLEARANCE,
                &mut MAX_QUERY_STEPS.clone(),
                &c
            )
            .is_err()
        );
    }
}
