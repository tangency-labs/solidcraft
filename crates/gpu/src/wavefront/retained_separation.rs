//! Conservative clearance and containment for the opt-in optical-array host.
//! The caller has already certified each dielectric shell and supplies the
//! exact camera-relative f32 coordinates that the GPU will traverse.
use super::optical_components::{MembershipBudget, Triangle, component_membership};
use super::{OpticalVolume, Triangle as PackedTriangle, scene_error};
use solidcraft_geom::Vec3Geom;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    job::{CancelToken, ErrorCode, JobError, Result},
    optical_boundary::{ContactIndex, forbidden_contact},
};

const MAX_QUERY_STEPS: usize = 8_000_000;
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

pub(super) struct SeparationBudget {
    queries: usize,
    membership: MembershipBudget,
}

impl Default for SeparationBudget {
    fn default() -> Self {
        Self {
            queries: MAX_QUERY_STEPS,
            membership: MembershipBudget::default(),
        }
    }
}

impl SeparationBudget {
    #[allow(dead_code, reason = "used by the standalone retained-clearance audit")]
    pub(super) fn remaining(&self) -> (usize, usize) {
        (self.queries, self.membership.remaining())
    }
}

fn outside(
    shell: &[Triangle],
    subject: &[Triangle],
    budget: &mut MembershipBudget,
    cancel: &CancelToken,
) -> Result<()> {
    let result = component_membership(shell, subject, budget, cancel)?;
    if result.outside == 0 || result.inside != 0 || result.unresolved != 0 {
        return Err(scene_error(
            "Penumbra optical separation cannot certify exterior-only components",
        ));
    }
    Ok(())
}

pub(super) fn certify_pair(
    a: &[Triangle],
    b: &[Triangle],
    both_shells: bool,
    clearance: f64,
    budget: &mut SeparationBudget,
    cancel: &CancelToken,
) -> Result<()> {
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
            if budget.queries == 0 {
                return Err(JobError::new(
                    ErrorCode::LimitExceeded,
                    "Penumbra retained optical contact query budget exceeded",
                ));
            }
            budget.queries -= 1;
            if let Some(i) = entry {
                let target =
                    load(i).ok_or_else(|| scene_error("invalid retained contact index"))?;
                if forbidden_contact(source, target, false) {
                    return Err(scene_error(
                        "Penumbra rejects touching or overlapping surfaces",
                    ));
                }
                if !proven_gap(source, target, clearance) {
                    return Err(scene_error(
                        "Penumbra cannot certify sufficient optical clearance",
                    ));
                }
            }
        }
    }
    outside(a, b, &mut budget.membership, cancel)?;
    if both_shells {
        outside(b, a, &mut budget.membership, cancel)?;
    }
    Ok(())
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

fn pair_context(mut error: JobError, optical: usize, other: usize) -> JobError {
    // The pair is meaningful for scene rejection; keep resource and
    // cancellation dispositions unchanged for the job supervisor.
    if error.code == ErrorCode::InvalidScene {
        error.message = format!(
            "{} (render.scene indices: optical body {optical}, other body {other})",
            error.message
        );
    }
    error
}

pub(super) fn validate(
    packed: &[PackedTriangle],
    glass: &[OpticalVolume],
    count: usize,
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
    let mut budget = SeparationBudget::default();
    for shell in glass.iter().filter(|s| s.mesh) {
        for (i, body) in bodies.iter().enumerate() {
            cancel.check()?;
            if i == shell.body || body.is_empty() {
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
                    &mut budget,
                    cancel,
                )
            };
            checked.map_err(|error| pair_context(error, shell.body, i))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pair_context_preserves_resource_and_cancellation_errors() {
        let rejected = pair_context(JobError::new(ErrorCode::InvalidScene, "contact"), 1, 7);
        assert_eq!(rejected.code, ErrorCode::InvalidScene);
        assert_eq!(
            rejected.message,
            "contact (render.scene indices: optical body 1, other body 7)"
        );
        for code in [ErrorCode::LimitExceeded, ErrorCode::Cancelled] {
            let error = pair_context(JobError::new(code, "stopped"), 1, 7);
            assert_eq!(error.code, code);
            assert_eq!(error.message, "stopped");
        }
    }

    fn tetra(offset: f64, scale: f64) -> [Triangle; 4] {
        let vertices = [[0., 0., 0.], [8., 0., 0.], [0., 8., 0.], [0., 0., 8.]]
            .map(|p| p.map(|x| x * scale + offset));
        [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]].map(|f| f.map(|i| vertices[i]))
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
                &mut SeparationBudget::default(),
                &c,
            )
            .unwrap();
            assert!(
                certify_pair(
                    &a,
                    &tetra(1.0, 0.01),
                    both,
                    MIN_CLEARANCE,
                    &mut SeparationBudget::default(),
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
                &mut SeparationBudget::default(),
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
            &mut SeparationBudget::default(),
            &c,
        )
        .unwrap();
    }
    #[test]
    fn membership_budget_is_shared_across_disjoint_pairs_and_shell_directions() {
        let a = tetra(0.0, 1.0);
        let b = tetra(3.0, 0.1);
        let c = CancelToken::default();
        let mut measured = SeparationBudget::default();
        let initial_membership = measured.remaining().1;
        certify_pair(&a, &b, false, MIN_CLEARANCE, &mut measured, &c).unwrap();
        let pair_cost = initial_membership - measured.remaining().1;
        // The probe lies inside the shell bounds but outside its slanted
        // face: contact checks pass, and membership really scans the shell.
        assert!(pair_cost > 3 * (a.len() + b.len()));
        let mut budget = SeparationBudget {
            membership: MembershipBudget::new(pair_cost),
            ..Default::default()
        };
        certify_pair(&a, &b, false, MIN_CLEARANCE, &mut budget, &c).unwrap();
        assert_eq!(budget.remaining().1, 0);
        let err =
            certify_pair(&a, &tetra(4.0, 0.1), false, MIN_CLEARANCE, &mut budget, &c).unwrap_err();
        assert_eq!(err.code, ErrorCode::LimitExceeded);
        assert!(err.message.contains("membership"));
        assert!(budget.remaining().0 > 0);

        let mut two_shells = SeparationBudget {
            membership: MembershipBudget::new(pair_cost),
            ..Default::default()
        };
        let err = certify_pair(&a, &b, true, MIN_CLEARANCE, &mut two_shells, &c).unwrap_err();
        assert_eq!(err.code, ErrorCode::LimitExceeded);
        assert!(err.message.contains("membership"));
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
                    &mut SeparationBudget::default(),
                    &c
                )
                .is_err()
            );
        }
        let e = certify_pair(
            &a,
            &tetra(3.0, 0.1),
            true,
            MIN_CLEARANCE,
            &mut SeparationBudget {
                queries: 0,
                ..Default::default()
            },
            &c,
        )
        .unwrap_err();
        assert_eq!(e.code, ErrorCode::LimitExceeded);
        c.cancel();
        assert!(
            certify_pair(
                &a,
                &tetra(3.0, 0.1),
                true,
                MIN_CLEARANCE,
                &mut SeparationBudget::default(),
                &c
            )
            .is_err()
        );
    }
}
