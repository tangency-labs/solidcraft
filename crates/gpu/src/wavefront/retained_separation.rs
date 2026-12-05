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
                    return Ok(PairEvidence::ClearanceUnproved);
                }
            }
        }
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
    match classify_pair(a, b, both_shells, clearance, steps, cancel)? {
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
fn add_convex_diagnosis(error: JobError, shell: &[Triangle], opaque: &[Triangle], cancel: &CancelToken) -> JobError {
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

pub(super) fn validate(
    packed: &[PackedTriangle],
    glass: &[OpticalVolume],
    count: usize,
    certified_curved_pair: Option<(usize, usize)>,
    cancel: &CancelToken,
) -> Result<()> {
    let mut bodies = vec![Vec::<Triangle>::new(); count];
    let mut bounds = vec![([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]); count];
    for tri in packed {
        cancel.check()?;
        let i = (tri.occurrence - 1) as usize;
        let vertices = tri.vertices.map(|p| p.map(f64::from));
        bodies[i].push(vertices);
        for p in vertices {
            for (axis, x) in p.into_iter().enumerate() {
                bounds[i].0[axis] = bounds[i].0[axis].min(x);
                bounds[i].1[axis] = bounds[i].1[axis].max(x);
            }
        }
    }
    let mut steps = MAX_QUERY_STEPS;
    for shell in glass.iter().filter(|s| s.mesh) {
        for (i, body) in bodies.iter().enumerate() {
            cancel.check()?;
            if i == shell.body || body.is_empty() || certified_curved_pair == Some((shell.body, i))
            {
                continue;
            }
            let other = glass.iter().find(|g| g.body == i);
            if other.is_some_and(|g| g.mesh && i < shell.body) {
                continue;
            }
            let Some(clearance) = clearance_if_close(bounds[shell.body], bounds[i]) else {
                continue;
            };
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
                        bounds[i],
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
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tetra(offset: f64, scale: f64) -> [Triangle; 4] {
        let vertices = [[0., 0., 0.], [8., 0., 0.], [0., 8., 0.], [0., 0., 8.]]
            .map(|p| p.map(|x| x * scale + offset));
        [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]].map(|f| f.map(|i| vertices[i]))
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
        let grazing = [[[0., 1., 1.], [-1., 1., 1.], [0., 3., 1.]]];
        assert!(transverse_box_evidence(grazing, &box_faces, eye, lo, hi, &c).is_err());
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
            error.clone(), &facet, &support, [0.;3], ([0.;3],[0.;3]), &c,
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
