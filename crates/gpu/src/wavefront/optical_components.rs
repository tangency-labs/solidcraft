//! Exact predicate membership witness for closed shells. Valid only after
//! separate shell certification and absence of inter-surface contact.
use robust::{Coord, Coord3D, orient2d, orient3d};
use solidcraft_render::job::{CancelToken, ErrorCode, JobError, Result};
use std::collections::BTreeMap;

pub type Triangle = [[f64; 3]; 3];
type Point = [f64; 3];
const MAX_TRIANGLES: usize = 100_000;
const MAX_COMPONENTS: usize = 16_384;
// Parity visits and linear preparation passes, shared by every retained pair
// in one scene. The former per-pair parity ceiling is now a scene ceiling.
const MAX_MEMBERSHIP_WORK: usize = 96_000_000;
const WITNESSES: usize = 4;
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ComponentMembership {
    pub outside: usize,
    pub inside: usize,
    pub unresolved: usize,
    pub visits: usize,
}

pub(super) struct MembershipBudget {
    remaining: usize,
}

impl Default for MembershipBudget {
    fn default() -> Self {
        Self::new(MAX_MEMBERSHIP_WORK)
    }
}

impl MembershipBudget {
    pub(super) fn new(remaining: usize) -> Self {
        Self { remaining }
    }

    pub(super) fn remaining(&self) -> usize {
        self.remaining
    }

    fn charge(&mut self, work: usize) -> Result<()> {
        self.remaining = self.remaining().checked_sub(work).ok_or_else(|| {
            error(
                ErrorCode::LimitExceeded,
                "Penumbra optical membership work budget exceeded",
            )
        })?;
        Ok(())
    }
}

fn error(code: ErrorCode, message: &'static str) -> JobError {
    JobError::new(code, message)
}

fn check_domain(mesh: &[Triangle], cancel: &CancelToken) -> Result<()> {
    if mesh.is_empty() || mesh.len() > MAX_TRIANGLES {
        return Err(error(
            ErrorCode::LimitExceeded,
            "component audit triangle limit",
        ));
    }
    let minimum = f64::from_bits((1023 - 128) << 52);
    for tri in mesh {
        cancel.check()?;
        if tri
            .iter()
            .flatten()
            .any(|&v| !v.is_finite() || v.abs() > 1e12 || (v != 0. && v.abs() < minimum))
        {
            return Err(error(
                ErrorCode::InvalidScene,
                "component audit exact-coordinate domain",
            ));
        }
    }
    Ok(())
}

fn key(p: Point) -> [u64; 3] {
    p.map(|x| if x == 0. { 0 } else { x.to_bits() })
}

fn root(parent: &mut [usize], mut i: usize) -> usize {
    while parent[i] != i {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}

fn components(mesh: &[Triangle], cancel: &CancelToken) -> Result<Vec<Vec<Point>>> {
    let mut keys = BTreeMap::new();
    let mut parent: Vec<_> = (0..mesh.len()).collect();
    let mut size = vec![1; mesh.len()];
    for (i, tri) in mesh.iter().enumerate() {
        cancel.check()?;
        for &p in tri {
            let other = *keys.entry(key(p)).or_insert(i);
            let (mut a, mut b) = (root(&mut parent, i), root(&mut parent, other));
            if a != b {
                if size[a] < size[b] {
                    std::mem::swap(&mut a, &mut b);
                }
                parent[b] = a;
                size[a] += size[b];
            }
        }
    }
    let mut pieces: BTreeMap<usize, Vec<Point>> = BTreeMap::new();
    for (i, tri) in mesh.iter().enumerate() {
        cancel.check()?;
        let piece = pieces.entry(root(&mut parent, i)).or_default();
        for p in tri {
            if piece.len() < WITNESSES && !piece.contains(p) {
                piece.push(*p);
            }
        }
        if pieces.len() > MAX_COMPONENTS {
            return Err(error(
                ErrorCode::LimitExceeded,
                "component audit connected-component limit",
            ));
        }
    }
    Ok(pieces.into_values().collect())
}

fn project(p: Point, axis: usize) -> Coord<f64> {
    Coord {
        x: p[(axis + 1) % 3],
        y: p[(axis + 2) % 3],
    }
}

fn xyz(p: Point) -> Coord3D<f64> {
    Coord3D {
        x: p[0],
        y: p[1],
        z: p[2],
    }
}

fn bounds(points: impl IntoIterator<Item = Point>) -> (Point, Point) {
    points.into_iter().fold(
        ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]),
        |(lo, hi), p| {
            (
                std::array::from_fn(|i| lo[i].min(p[i])),
                std::array::from_fn(|i| hi[i].max(p[i])),
            )
        },
    )
}

/// True means odd (inside). A ray grazing a projected edge/vertex is
/// ambiguous, not a counted hit and not permission to assume outside.
fn cast(
    shell: &[Triangle],
    boxes: &[(Point, Point)],
    p: Point,
    axis: usize,
    visits: &mut usize,
    budget: &mut MembershipBudget,
    cancel: &CancelToken,
) -> Result<Option<bool>> {
    let q = project(p, axis);
    let mut parity = false;
    for (t, &(lo, hi)) in shell.iter().zip(boxes) {
        budget.charge(1)?;
        *visits += 1;
        if *visits % 1024 == 0 {
            cancel.check()?;
        }
        if p[axis] > hi[axis] || (0..3).any(|k| k != axis && (p[k] < lo[k] || p[k] > hi[k])) {
            continue;
        }
        let [a, b, c] = t.map(|x| project(x, axis));
        let area = orient2d(a, b, c);
        if area == 0. {
            // Conservatively reject this ray if it can lie in the triangle
            // plane; a remote parallel face not on the projected line is OK.
            let (u, v) = [(a, b), (a, c), (b, c)]
                .into_iter()
                .find(|(u, v)| u.x != v.x || u.y != v.y)
                .unwrap_or((a, a));
            if orient2d(u, v, q) == 0. {
                return Ok(None);
            }
            continue;
        }
        let e = [orient2d(a, b, q), orient2d(b, c, q), orient2d(c, a, q)];
        if e.into_iter()
            .any(|s| s != 0. && s.is_sign_positive() != area.is_sign_positive())
        {
            continue;
        }
        let s = orient3d(xyz(t[0]), xyz(t[1]), xyz(t[2]), xyz(p));
        if s != 0. && s.is_sign_positive() != area.is_sign_positive() {
            continue;
        }
        if s == 0. || e.contains(&0.) {
            return Ok(None);
        }
        parity = !parity;
    }
    Ok(Some(parity))
}

fn classify(
    shell: &[Triangle],
    boxes: &[(Point, Point)],
    shell_bounds: (Point, Point),
    p: Point,
    visits: &mut usize,
    budget: &mut MembershipBudget,
    cancel: &CancelToken,
) -> Result<Option<bool>> {
    let (lo, hi) = shell_bounds;
    if (0..3).any(|k| p[k] < lo[k] || p[k] > hi[k]) {
        return Ok(Some(false));
    }
    let mut vote = None;
    for axis in 0..3 {
        if let Some(value) = cast(shell, boxes, p, axis, visits, budget, cancel)? {
            if vote.is_some_and(|past| past != value) {
                return Ok(None);
            }
            vote = Some(value);
        }
    }
    Ok(vote)
}

/// Counts exact-vertex connected components of a subject, never assuming
/// it is watertight. Separate surfaces by exact contact first; a certified
/// connected subject component cannot change side without touching a shell.
pub(super) fn component_membership(
    shell: &[Triangle],
    subject: &[Triangle],
    budget: &mut MembershipBudget,
    cancel: &CancelToken,
) -> Result<ComponentMembership> {
    cancel.check()?;
    // Three passes per input: domain, shell bounds/triangle boxes, or
    // domain, subject vertex connectivity/representative collection.
    // Charge before preparation, even where AABB rejects every ray.
    budget.charge(shell.len().saturating_add(subject.len()).saturating_mul(3))?;
    check_domain(shell, cancel)?;
    check_domain(subject, cancel)?;
    let shell_bounds = bounds(shell.iter().flatten().copied());
    let boxes: Vec<_> = shell.iter().map(|t| bounds(*t)).collect();
    let mut result = ComponentMembership::default();
    for piece in components(subject, cancel)? {
        cancel.check()?;
        let mut vote = None;
        let mut conflict = false;
        for p in piece {
            if let Some(value) =
                classify(shell, &boxes, shell_bounds, p, &mut result.visits, budget, cancel)?
            {
                if vote.is_some_and(|last| last != value) {
                    conflict = true;
                    break;
                }
                vote = Some(value);
            }
        }
        match (vote, conflict) {
            (Some(false), false) => result.outside += 1,
            (Some(true), false) => result.inside += 1,
            _ => result.unresolved += 1,
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tetra() -> [Triangle; 4] {
        let v = [[0., 0., 0.], [8., 0., 0.], [0., 8., 0.], [0., 0., 8.]];
        [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]].map(|f| f.map(|i| v[i]))
    }
    #[test]
    fn exact_inside_outside_and_edge_abstention() {
        let t = tetra();
        let b: Vec<_> = t.iter().map(|t| bounds(*t)).collect();
        let c = CancelToken::default();
        for axis in 0..3 {
            assert_eq!(cast(&t, &b, [1.; 3], axis, &mut 0, &mut MembershipBudget::default(), &c).unwrap(), Some(true));
            assert_eq!(
                cast(&t, &b, [3.; 3], axis, &mut 0, &mut MembershipBudget::default(), &c).unwrap(),
                Some(false)
            );
        }
        assert_eq!(cast(&t, &b, [1., 0., 2.], 0, &mut 0, &mut MembershipBudget::default(), &c).unwrap(), None);
    }
    #[test]
    fn detects_hidden_component_even_with_open_subject() {
        let a = [[1., 1., 1.], [2., 1., 1.], [1., 2., 1.]];
        let b = [a[2], a[1], [1., 1., 2.]];
        let c = [[3., 3., 3.], [4., 3., 3.], [3., 4., 3.]];
        let m = component_membership(&tetra(), &[a, b, c], &mut MembershipBudget::default(), &CancelToken::default()).unwrap();
        assert_eq!((m.inside, m.outside, m.unresolved), (1, 1, 0));
    }
    #[test]
    fn charges_preparation_even_without_parity_rays() {
        let subject = [[[20., 0., 0.], [21., 0., 0.], [20., 1., 0.]]];
        let cancel = CancelToken::default();
        let mut budget = MembershipBudget::new(29);
        let result = component_membership(&tetra(), &subject, &mut budget, &cancel).unwrap();
        assert_eq!((result.outside, result.visits, budget.remaining()), (1, 0, 14));
        assert_eq!(
            component_membership(&tetra(), &subject, &mut budget, &cancel)
                .unwrap_err()
                .code,
            ErrorCode::LimitExceeded
        );
    }

    #[test]
    fn pre_cancel_and_nonfinite_fail_without_certification() {
        let c = CancelToken::default();
        c.cancel();
        assert_eq!(
            component_membership(&tetra(), &tetra(), &mut MembershipBudget::default(), &c)
                .unwrap_err()
                .code,
            ErrorCode::Cancelled
        );
        let invalid = [[[f64::NAN; 3]; 3]];
        assert_eq!(
            component_membership(&tetra(), &invalid, &mut MembershipBudget::default(), &CancelToken::default())
                .unwrap_err()
                .code,
            ErrorCode::InvalidScene
        );
    }
}
