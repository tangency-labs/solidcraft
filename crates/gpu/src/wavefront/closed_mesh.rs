//! Small exact-coordinate closed boundary certificate for the experimental
//! wavefront producer. Robust contact predicates are shared with GPU Path.
//! No tolerance welding, geometry repair, or fallback to an analytic proxy.
use super::core::V3;
use robust::{Coord3D, orient3d};
use solidcraft_kernel_api::Vec3;
use solidcraft_render::{
    job::{CancelToken, ErrorCode, JobError, Result},
    optical_boundary::{ContactIndex, forbidden_contact},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const MAX_FACES: usize = 128;
pub(super) const TILED_PLACEMENT_EXTENT_MM: f32 = 2048.0;
pub(super) const LARGE_FACES: usize = 5120;
pub(super) const AUDIT_MAX_FACES: usize = 100_000;

/// Receipt is for one retained shell only. It is not a render admission, an
/// inter-object separation test, or a nested optical-medium certificate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OpticalShellAudit {
    pub triangles: usize,
    pub positive_volume_mm3: f64,
    pub exact_plane_count: Option<usize>,
    pub used_robust_plane_fallback: bool,
    pub contact_index_bytes: u64,
    pub query_steps: usize,
    pub exact_pair_tests: usize,
}
#[derive(Clone, Copy)]
struct ContactResult {
    first_forbidden: Option<[usize; 2]>,
    index_bytes: u64,
    query_steps: usize,
    exact_pairs: usize,
}
// Includes up to 1 MiB for ContactIndex as well as positions, incidence,
// exact plane keys and traversal temporaries. Charged in the image admission.
pub(super) const LARGE_PREPARATION_BYTES: u64 = 8 << 20;

fn invalid(detail: &str) -> JobError {
    JobError::new(ErrorCode::InvalidScene, format!("Penumbra closed mesh: {detail}"))
}
fn geometric(p: V3) -> Vec3 {
    Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
}
fn visit(edges: &[Vec<usize>], origin: usize, cancel: &CancelToken) -> Result<BTreeSet<usize>> {
    let mut stack = vec![origin];
    let mut seen = BTreeSet::new();
    while let Some(i) = stack.pop() {
        cancel.check()?;
        if seen.insert(i) {
            stack.extend(edges[i].iter().copied());
        }
    }
    Ok(seen)
}

// The adjacency of a vertex link involves only the incident faces. Never
// allocate a shell-wide array for each vertex.
fn single_vertex_cycle(around: &[usize], edge_pairs: &[(usize, usize)], cancel: &CancelToken) -> Result<bool> {
    let mut link = BTreeMap::<usize, Vec<usize>>::new();
    for &(f, g) in edge_pairs {
        cancel.check()?;
        link.entry(f).or_default().push(g);
        link.entry(g).or_default().push(f);
    }
    if link.len() != around.len() || around.iter().any(|f| link.get(f).is_none_or(|n| n.len() != 2)) {
        return Ok(false);
    }
    let mut stack = vec![around[0]];
    let mut seen = BTreeSet::new();
    while let Some(face) = stack.pop() {
        cancel.check()?;
        if seen.insert(face) {
            stack.extend(link[&face].iter().copied());
        }
    }
    Ok(seen.len() == around.len())
}

// Widen only the search by an exact positive power-of-two transform. The
// shared index's exact-predicate domain excludes nonzero values below 2^-128;
// the smallest retained f32 scales from 2^-149 to 2^-125, and 256 mm scales
// below its 1e12 upper limit. Actual contact predicates see the original
// retained coordinates. Exact, inclusive boxes keep seam/vertex contacts.
#[cfg(test)]
fn first_contact(raw: &[[Vec3; 3]], cancel: &CancelToken) -> Result<(bool, usize)> {
    let checked = contact_budgeted(raw, false, cancel)?;
    Ok((checked.first_forbidden.is_some(), checked.exact_pairs))
}
fn contact_budgeted(raw: &[[Vec3; 3]], audit: bool, cancel: &CancelToken) -> Result<ContactResult> {
    const INDEX_SCALE: f64 = 16_777_216.0;
    let (index_cap, build_steps, query_steps) = if audit {
        // A separate budget, never inherited by rendering. Merge-sort depth
        // is under 18; 32 steps/triangle covers Morton keys, merge and tree.
        (32 << 20, raw.len() * 32 + 64, raw.len() * 768 + 64)
    } else if raw.len() > MAX_FACES {
        (1 << 20, 120_000, 2_000_000usize)
    } else {
        (32 * 1024, 4096, MAX_FACES * (2 * MAX_FACES))
    };
    let scale = |t: [Vec3; 3]| t.map(|p| p * INDEX_SCALE);
    let exhausted = || JobError::new(ErrorCode::LimitExceeded, "Penumbra closed mesh: contact index budget exhausted");
    let index_bytes = ContactIndex::required_bytes(raw.len())?;
    if index_bytes > index_cap {
        return Err(exhausted());
    }
    let mut index = ContactIndex::new(raw.len())?;
    let mut ready = false;
    for _ in 0..build_steps {
        if index.step(|i| raw.get(i).copied().map(scale), cancel)? {
            ready = true;
            break;
        }
    }
    if !ready {
        return Err(exhausted());
    }
    let mut budget = query_steps;
    let mut exact_pairs = 0;
    for (i, &triangle) in raw.iter().enumerate() {
        let mut query = index.query(scale(triangle))?;
        loop {
            budget = budget.checked_sub(1).ok_or_else(exhausted)?;
            let Some(candidate) = index.query_step(&mut query, cancel)? else { break };
            if let Some(j) = candidate.filter(|j| *j < i) {
                exact_pairs += 1;
                if forbidden_contact(triangle, raw[j], true) {
                    return Ok(ContactResult { first_forbidden: Some([j, i]), index_bytes, query_steps: query_steps - budget, exact_pairs });
                }
            }
        }
    }
    Ok(ContactResult { first_forbidden: None, index_bytes, query_steps: query_steps - budget, exact_pairs })
}

// Finite f32 values are signed dyadic rationals. Remove trailing zeroes so
// the common binary lattice is no finer than the shell actually needs.
fn dyadic(x: f32) -> Option<(i128, i32)> {
    let bits = x.to_bits();
    let exp = (bits >> 23) & 0xff;
    if exp == 255 {
        return None;
    }
    let fraction = bits & 0x7f_ffff;
    let m = if exp == 0 { fraction } else { fraction | (1 << 23) };
    if m == 0 {
        return Some((0, 0));
    } // merge +/- zero
    let shift = m.trailing_zeros();
    let signed = i128::from(m >> shift) * if bits >> 31 == 0 { 1 } else { -1 };
    Some((signed, (exp.max(1) as i32) - 150 + shift as i32))
}

fn lattice_point(p: V3, common_exp: i32) -> Option<[i128; 3]> {
    let mut out = [0; 3];
    for (slot, x) in out.iter_mut().zip(p) {
        let (m, exp) = dyadic(x)?;
        if m == 0 {
            continue;
        }
        let shift = u32::try_from(exp - common_exp).ok()?;
        let bits = i128::BITS - m.abs().leading_zeros();
        if shift > 40 || bits + shift > 40 {
            return None;
        }
        *slot = m << shift;
    }
    Some(out)
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

fn plane_key(points: [[i128; 3]; 3]) -> Option<[i128; 4]> {
    let [a, b, c] = points;
    let u: [i128; 3] = std::array::from_fn(|i| b[i] - a[i]);
    let v: [i128; 3] = std::array::from_fn(|i| c[i] - a[i]);
    // The calling lattice has proved the signed i128 bounds for the
    // cross components, homogeneous constant and their absolute values.
    let mut n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0], 0];
    let lead = *n.iter().find(|v| **v != 0)?;
    n[3] = -(n[0] * a[0] + n[1] * a[1] + n[2] * a[2]);
    let divisor = n.iter().fold(0, |d, v| gcd(d, v.abs()));
    let signed = if lead < 0 { -divisor } else { divisor };
    Some(n.map(|v| v / signed))
}

fn lattice_plane_ids(input: &[[V3; 3]], cancel: &CancelToken) -> Result<Option<Vec<f32>>> {
    let mut common = None;
    for vertices in input {
        cancel.check()?;
        for &x in vertices.iter().flatten() {
            let Some((m, e)) = dyadic(x) else { return Ok(None) };
            if m != 0 {
                common = Some(common.map_or(e, |best: i32| best.min(e)));
            }
        }
    }
    let mut planes = BTreeMap::new();
    let mut ids = Vec::with_capacity(input.len());
    let exp = common.unwrap_or(0);
    for &[a, b, c] in input {
        cancel.check()?;
        let (Some(a), Some(b), Some(c)) = (lattice_point(a, exp), lattice_point(b, exp), lattice_point(c, exp)) else { return Ok(None) };
        let Some(key) = plane_key([a, b, c]) else { return Ok(None) };
        let next = planes.len() + 1;
        ids.push(*planes.entry(key).or_insert(next) as f32);
    }
    Ok(Some(ids))
}

/// An exact axis-wise dyadic lattice preserves coplanarity and first-seen
/// plane IDs. Unlike equal scaling, one very fine axis does not consume all
/// three coordinate budgets. No floating-point coordinate is rounded.
fn axis_lattice_plane_ids(input: &[[V3; 3]], cancel: &CancelToken) -> Result<Option<Vec<f32>>> {
    let mut lo = [i32::MAX; 3];
    let mut hi = [i32::MIN; 3];
    for points in input {
        cancel.check()?;
        for p in points {
            for axis in 0..3 {
                let Some((m, e)) = dyadic(p[axis]) else {
                    return Ok(None);
                };
                if m != 0 {
                    let bits = (i128::BITS - m.abs().leading_zeros()) as i32;
                    lo[axis] = lo[axis].min(e);
                    hi[axis] = hi[axis].max(e + bits);
                }
            }
        }
    }
    let bits = std::array::from_fn::<_, 3, _>(|i| if hi[i] == i32::MIN { 0 } else { hi[i] - lo[i] });
    // For magnitudes < 2^bits[k], an edge is < 2^(bits[k]+1),
    // each cross component < 2^(bits[i]+bits[j]+3), and the homogeneous
    // constant < 2^(sum(bits)+5). Keep all intermediates below 2^126.
    if bits.into_iter().any(|b| b > 62) || bits.into_iter().sum::<i32>() > 121 {
        return Ok(None);
    }
    let point = |p: V3| -> Option<[i128; 3]> {
        let mut out = [0; 3];
        for i in 0..3 {
            let (m, e) = dyadic(p[i])?;
            if m != 0 {
                out[i] = m << u32::try_from(e - lo[i]).ok()?;
            }
        }
        Some(out)
    };
    let mut planes = BTreeMap::new();
    let mut ids = Vec::with_capacity(input.len());
    for &[a, b, c] in input {
        cancel.check()?;
        let (Some(a), Some(b), Some(c)) = (point(a), point(b), point(c)) else {
            return Ok(None);
        };
        let Some(key) = plane_key([a, b, c]) else {
            return Ok(None);
        };
        let next = planes.len() + 1;
        ids.push(*planes.entry(key).or_insert(next) as f32);
    }
    Ok(Some(ids))
}

fn robust_plane_ids(input: &[[V3; 3]], cancel: &CancelToken) -> Result<Vec<f32>> {
    let point = |p: V3| Coord3D { x: f64::from(p[0]), y: f64::from(p[1]), z: f64::from(p[2]) };
    let mut planes: Vec<[Coord3D<f64>; 3]> = Vec::new();
    let mut ids = Vec::with_capacity(input.len());
    for vertices in input {
        cancel.check()?;
        let v = vertices.map(point);
        let id = planes.iter().position(|&[a, b, c]| v.iter().all(|&p| orient3d(a, b, c, p) == 0.0)).unwrap_or_else(|| {
            let i = planes.len();
            planes.push(v);
            i
        });
        ids.push((id + 1) as f32);
    }
    Ok(ids)
}

/// Exact plane identity only excludes a numerically re-hit interface after a
/// bounce. Same first-encounter IDs and winding-independent equality as
/// orient3d. Fall back for the whole shell if the integer lattice does not fit;
/// never silently split coplanar faces or use a numeric tolerance.
pub(super) fn plane_ids(input: &[[V3; 3]], cancel: &CancelToken) -> Result<Vec<f32>> {
    cancel.check()?;
    match lattice_plane_ids(input, cancel)? {
        Some(ids) => Ok(ids),
        None => robust_plane_ids(input, cancel),
    }
}

pub(super) fn certify(input: &[[V3; 3]], eye: V3, lo: V3, hi: V3, cancel: &CancelToken) -> Result<()> {
    cancel.check()?;
    if !(13..=MAX_FACES).contains(&input.len()) {
        return Err(invalid("requires 13..128 retained triangles"));
    }
    certify_topology(input, eye, lo, hi, false, cancel).map(|_| ())
}

pub(super) fn certify_large(input: &[[V3; 3]], eye: V3, lo: V3, hi: V3, cancel: &CancelToken) -> Result<Vec<f32>> {
    cancel.check()?;
    if !(MAX_FACES + 1..=LARGE_FACES).contains(&input.len()) {
        return Err(invalid("large glass requires 129..5120 retained triangles"));
    }
    certify_topology(input, eye, lo, hi, false, cancel)?;
    lattice_plane_ids(input, cancel)?
        .ok_or_else(|| JobError::new(ErrorCode::LimitExceeded, "Penumbra large glass requires the bounded exact interface-plane lattice"))
}

/// An explicitly budgeted authoring-scale fixture. No approximate plane
/// keys or relaxed seam/contact policy. Not used by the production profiles.
pub(super) fn certify_authored_large_mesh(input: &[[V3; 3]], eye: V3, lo: V3, hi: V3, cancel: &CancelToken) -> Result<Vec<f32>> {
    if !(LARGE_FACES + 1..=AUDIT_MAX_FACES).contains(&input.len()) {
        return Err(invalid("authored-scale mesh requires 5121..100000 retained triangles"));
    }
    certify_topology(input, eye, lo, hi, true, cancel)?;
    lattice_plane_ids(input, cancel)?
        .ok_or_else(|| JobError::new(ErrorCode::LimitExceeded, "Penumbra authored-scale mesh requires bounded exact interface-plane keys"))
}

/// Audit a single retained-coordinate shell without lifting production
/// renderer limits. Bounds and eye use the same local coordinate origin.
pub fn audit_optical_shell(input: &[[[f32; 3]; 3]], eye: [f32; 3], lo: [f32; 3], hi: [f32; 3], cancel: &CancelToken) -> Result<OpticalShellAudit> {
    cancel.check()?;
    if !(13..=AUDIT_MAX_FACES).contains(&input.len()) {
        return Err(JobError::new(ErrorCode::LimitExceeded, "Penumbra optical shell audit requires 13 to 100000 retained triangles"));
    }
    let (positive_volume_mm3, contact) = certify_topology(input, eye, lo, hi, true, cancel)?;
    let mut planes = lattice_plane_ids(input, cancel)?;
    let used_robust_plane_fallback = planes.is_none() && input.len() <= 3000;
    if used_robust_plane_fallback {
        // At most 4,498,500 plane candidates. Preserve exact equality and
        // first encounter IDs rather than falling back to approximate keys.
        planes = Some(robust_plane_ids(input, cancel)?);
    }
    let exact_plane_count = planes.map(|planes| planes.into_iter().fold(0.0_f32, f32::max) as usize);
    Ok(OpticalShellAudit {
        triangles: input.len(),
        positive_volume_mm3,
        exact_plane_count,
        used_robust_plane_fallback,
        contact_index_bytes: contact.index_bytes,
        query_steps: contact.query_steps,
        exact_pair_tests: contact.exact_pairs,
    })
}
/// Bounded placement fixture. Keeps real GPU coordinates and the original
/// topology, contact, eye and plane requirements.
pub(super) fn certify_extended_placement(input: &[[V3; 3]], eye: V3, lo: V3, hi: V3, cancel: &CancelToken) -> Result<Vec<f32>> {
    certify_placement(input, eye, lo, hi, 512.0, cancel)
}

pub(super) fn certify_tiled_placement(input: &[[V3; 3]], eye: V3, lo: V3, hi: V3, cancel: &CancelToken) -> Result<Vec<f32>> {
    // Change placement, not shape size: keep the previous 1024 mm maximum
    // span. Retained f32 positions are not moved, rescaled or welded before
    // certification. 2048 × 2^24 stays below the index's 1e12 domain.
    if (0..3).any(|axis| hi[axis] - lo[axis] > 1024.0) {
        return Err(invalid("Penumbra tiled optical shell exceeds its 1024 mm local span"));
    }
    certify_placement(input, eye, lo, hi, TILED_PLACEMENT_EXTENT_MM, cancel)
}

fn certify_placement(input: &[[V3; 3]], eye: V3, lo: V3, hi: V3, extent: f32, cancel: &CancelToken) -> Result<Vec<f32>> {
    if !(13..=AUDIT_MAX_FACES).contains(&input.len()) {
        return Err(invalid("placed mesh requires 13..100000 retained triangles"));
    }
    certify_topology_in_extent(input, eye, lo, hi, true, extent, cancel)?;
    if input.len() <= MAX_FACES {
        return plane_ids(input, cancel);
    }
    if let Some(ids) = lattice_plane_ids(input, cancel)? {
        return Ok(ids);
    }
    axis_lattice_plane_ids(input, cancel)?
        .ok_or_else(|| JobError::new(ErrorCode::LimitExceeded, "Penumbra placed mesh requires bounded exact interface-plane keys"))
}

fn certify_topology(input: &[[V3; 3]], eye: V3, lo: V3, hi: V3, audit: bool, cancel: &CancelToken) -> Result<(f64, ContactResult)> {
    certify_topology_in_extent(input, eye, lo, hi, audit, 256.0, cancel)
}

fn certify_topology_in_extent(
    input: &[[V3; 3]],
    eye: V3,
    lo: V3,
    hi: V3,
    audit: bool,
    extent: f32,
    cancel: &CancelToken,
) -> Result<(f64, ContactResult)> {
    cancel.check()?;
    if !eye.into_iter().chain(lo).chain(hi).all(f32::is_finite)
        || (0..3).any(|k| lo[k] < -extent || hi[k] > extent || hi[k] - lo[k] < 0.25)
        || !(0..3).any(|k| eye[k] < lo[k] - 0.01 || eye[k] > hi[k] + 0.01)
    {
        return Err(invalid("camera outside bounds and a bounded camera-relative shell are required"));
    }
    certify_retained_topology(
        input.len(),
        input.iter().map(|p| {
            if p.iter().any(|a| (0..3).any(|k| !a[k].is_finite() || !(lo[k]..=hi[k]).contains(&a[k]))) {
                return Err(invalid("nonfinite coordinate or inexact bounds"));
            }
            Ok(p.map(geometric))
        }),
        geometric(lo),
        audit,
        cancel,
    )
}

/// Diagnose already placed coordinates in exactly the input precision,
/// without re-centering, tolerance welding or lifting render admission.
#[allow(dead_code, reason = "called by the standalone placed-shell audit example")]
pub fn certify_placed_optical_shell(input: &[[Vec3; 3]], cancel: &CancelToken) -> Result<()> {
    cancel.check()?;
    if !(13..=AUDIT_MAX_FACES).contains(&input.len()) {
        return Err(JobError::new(ErrorCode::LimitExceeded, "placed optical shell needs 13 to 100000 triangles"));
    }
    certify_retained_topology(
        input.len(),
        input.iter().map(|&p| {
            if p.iter().flat_map(|x| [x.x, x.y, x.z]).any(|v| !v.is_finite() || v.abs() > 8192.) {
                return Err(invalid("invalid placed-coordinate diagnostic domain"));
            }
            Ok(p)
        }),
        input[0][0],
        true,
        cancel,
    )
    .map(|_| ())
}

fn certify_retained_topology(
    count: usize,
    input: impl Iterator<Item = Result<[Vec3; 3]>>,
    center: Vec3,
    audit: bool,
    cancel: &CancelToken,
) -> Result<(f64, ContactResult)> {
    let mut raw = Vec::with_capacity(count);
    let mut corners = BTreeMap::new();
    let mut edges = BTreeMap::<(usize, usize), Vec<(usize, bool)>>::new();
    let mut incident = BTreeMap::<usize, Vec<usize>>::new();
    let mut volume6: f64 = 0.0;
    for (f, p) in input.enumerate() {
        cancel.check()?;
        let [a, b, c] = p?;
        let (area2, signed_volume6) = cad_geom::retained_triangle::area_and_signed_volume6([a, b, c], center);
        if area2 <= 1e-8 {
            return Err(invalid("degenerate or undersized retained triangle"));
        }
        raw.push([a, b, c]);
        volume6 += signed_volume6;
        let ids = [a, b, c].map(|p| {
            let at = corners.len();
            *corners.entry([p.x, p.y, p.z].map(|x| if x == 0. { 0 } else { x.to_bits() })).or_insert(at)
        });
        for i in ids {
            incident.entry(i).or_default().push(f);
        }
        for (u, v) in [(ids[0], ids[1]), (ids[1], ids[2]), (ids[2], ids[0])] {
            let sides = edges.entry((u.min(v), u.max(v))).or_default();
            if sides.len() == 2 {
                return Err(invalid("nonmanifold edge"));
            }
            sides.push((f, u < v));
        }
    }
    if raw.len() != count {
        return Err(invalid("placed shell triangle count changed"));
    }
    let mut faces = vec![Vec::new(); count];
    let mut vertex_links = BTreeMap::<usize, Vec<(usize, usize)>>::new();
    for ((a, b), sides) in edges {
        let [(f, a_dir), (g, b_dir)] = sides.as_slice() else {
            return Err(invalid("open or nonidentical triangle seam"));
        };
        if a_dir == b_dir {
            return Err(invalid("inconsistent boundary winding"));
        }
        faces[*f].push(*g);
        faces[*g].push(*f);
        for id in [a, b] {
            vertex_links.entry(id).or_default().push((*f, *g));
        }
    }
    if visit(&faces, 0, cancel)?.len() != count {
        return Err(invalid("more than one closed shell"));
    }
    for (v, around) in incident {
        if !single_vertex_cycle(&around, &vertex_links[&v], cancel)? {
            return Err(invalid("pinched boundary vertex"));
        }
    }
    if !volume6.is_finite() || volume6 <= 1e-6 {
        return Err(invalid("outward boundary with positive volume is required"));
    }
    let contact = contact_budgeted(&raw, audit, cancel)?;
    if let Some([a, b]) = contact.first_forbidden {
        return Err(invalid(&format!("self-intersection or non-topological contact between retained triangles {a} and {b}")));
    }
    Ok((volume6 / 6.0, contact))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tetra() -> Vec<[V3; 3]> {
        let v = [[0.0, 0.0, 0.0], [8.0, 0.0, 0.0], [0.0, 8.0, 0.0], [0.0, 0.0, 8.0]];
        let mid = |a: V3, b: V3| std::array::from_fn(|k| (a[k] + b[k]) * 0.5);
        let mut mesh = Vec::new();
        for tri in [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]] {
            let [a, b, c] = tri.map(|k| v[k]);
            let (ab, bc, ca) = (mid(a, b), mid(b, c), mid(c, a));
            mesh.extend([[a, ab, ca], [ab, b, bc], [ca, bc, c], [ab, bc, ca]]);
        }
        mesh
    }
    fn check(tris: &[[V3; 3]]) -> Result<()> {
        certify(tris, [-10.0, 3.0, 2.0], [0.0; 3], [8.0; 3], &CancelToken::default())
    }
    fn rejects(tris: &[[V3; 3]], detail: &str) {
        let msg = check(tris).unwrap_err().to_string();
        assert!(msg.contains(detail), "{msg}");
    }
    #[test]
    fn tiled_placement_preserves_plane_ids_but_not_unbounded_shells() {
        let c = CancelToken::default();
        let base = tetra();
        let placed = base.iter().map(|t| t.map(|[x, y, z]| [x - 1300., y + 500., z])).collect::<Vec<_>>();
        let lo = [-1300., 500., 0.];
        let hi = [-1292., 508., 8.];
        let eye = [-1280., 510., 20.];
        assert!(certify_extended_placement(&placed, eye, lo, hi, &c).is_err());
        let ids = certify_tiled_placement(&placed, eye, lo, hi, &c).unwrap();
        assert_eq!(ids, plane_ids(&base, &c).unwrap());
        assert!(certify_tiled_placement(&placed, [-1299., 501., 1.], lo, hi, &c).is_err());
        let mut far = placed.clone();
        for p in far.iter_mut().flatten() {
            p[0] -= 900.;
        }
        assert!(certify_tiled_placement(&far, eye, [-2200., 500., 0.], [-2192., 508., 8.], &c).is_err());
        let wide = base.iter().map(|t| t.map(|[x, y, z]| [x * 140., y, z])).collect::<Vec<_>>();
        assert!(certify_tiled_placement(&wide, eye, [0.; 3], [1120., 8., 8.], &c).is_err());
    }
    #[test]
    fn axis_lattice_handles_large_model_and_tiny_coordinates_exactly() {
        let c = CancelToken::default();
        let tiny = 2.0_f32.powi(-36);
        let a = [[448., 400., tiny], [449., 400., tiny], [448., 401., tiny]];
        let b = [[449., 401., tiny], [448., 401., tiny], [449., 400., tiny]];
        let d = [[448., 400., tiny], [449., 400., tiny], [448., 401., 2.0 * tiny]];
        let e = [[480., 440., 128.], [480., 441., 128.], [480., 440., 129.]];
        let t = [a, b, d, e];
        assert!(lattice_plane_ids(&t, &c).unwrap().is_none());
        assert_eq!(axis_lattice_plane_ids(&t, &c).unwrap().unwrap(), [1., 1., 2., 3.]);
        assert_eq!(axis_lattice_plane_ids(&t, &c).unwrap().unwrap(), robust_plane_ids(&t, &c).unwrap());
        let mut beyond = t;
        beyond[0][0][2] = f32::from_bits(1);
        assert!(axis_lattice_plane_ids(&beyond, &c).unwrap().is_none());
    }
    #[test]
    fn exact_closed_positive_shell() {
        let mut t = tetra();
        t[0][0][0] = -0.0;
        check(&t).unwrap();
    }
    #[test]
    fn open_shell_is_not_repaired() {
        let mut t = tetra();
        t.pop();
        rejects(&t, "open or nonidentical");
    }
    #[test]
    fn micrometer_crack_is_not_welded() {
        let mut t = tetra();
        t[0][0][0] = 0.0000005;
        rejects(&t, "open or nonidentical");
    }
    #[test]
    fn inverted_faces_or_shell_refused() {
        let mut t = tetra();
        t[0].swap(1, 2);
        rejects(&t, "inconsistent boundary winding");
        for face in &mut t[1..] {
            face.swap(1, 2);
        }
        rejects(&t, "positive volume");
    }
    #[test]
    fn overlapping_duplicate_face_refused() {
        let mut t = tetra();
        t.push(t[0]);
        rejects(&t, "nonmanifold edge");
    }
    #[test]
    fn assigns_exact_but_not_approximate_planes() {
        let flat = [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
        let coplanar = [[1.0, 0.0, -0.0], [1.0, 2.0, 0.0], [0.0, 2.0, 0.0]];
        let mut tilted = coplanar;
        tilted[1][2] = 0.0000005;
        assert_eq!(plane_ids(&[flat, coplanar, tilted], &CancelToken::default()).unwrap(), [1.0, 1.0, 2.0]);
    }
    #[test]
    fn rejects_interior_camera() {
        let e = certify(&tetra(), [2.0; 3], [0.0; 3], [8.0; 3], &CancelToken::default()).unwrap_err();
        assert!(e.to_string().contains("camera outside bounds"));
    }

    #[test]
    fn index_preserves_exact_contacts_and_tiny_coordinates() {
        let c = CancelToken::default();
        let g = |v: [[f32; 3]; 3]| v.map(geometric);
        let a = g([[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]]);
        let cases = [
            (g([[0., 0., -1.], [0., 0., 1.], [0.2, 0., 0.2]]), true),
            (g([[-1., -1., 0.], [1., -1., 0.], [0., -2., 1.]]), false),
            (g([[2., 2., 0.], [3., 2., 0.], [2., 3., 0.]]), false),
            (g([[0., 0., f32::from_bits(1)], [1., 0., f32::from_bits(1)], [0., 1., f32::from_bits(1)]]), false),
        ];
        for (b, expected) in cases {
            assert_eq!(forbidden_contact(a, b, true), expected);
            assert_eq!(first_contact(&[a, b], &c).unwrap().0, expected);
        }
        let separated: Vec<_> = (0..128)
            .map(|i| {
                let x = 4.0 * i as f32 - 256.0;
                g([[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.]])
            })
            .collect();
        assert_eq!(first_contact(&separated, &c).unwrap(), (false, 0));
        c.cancel();
        assert!(first_contact(&[a], &c).unwrap_err().to_string().contains("cancelled"));
    }
    #[test]
    fn sparse_vertex_link_requires_one_cycle() {
        let c = CancelToken::default();
        assert!(single_vertex_cycle(&[7, 33, 90], &[(7, 33), (33, 90), (90, 7)], &c).unwrap());
        assert!(!single_vertex_cycle(&[7, 33, 90, 11, 45, 91], &[(7, 33), (33, 90), (90, 7), (11, 45), (45, 91), (91, 11)], &c).unwrap());
        assert!(!single_vertex_cycle(&[7, 33, 90], &[(7, 33), (33, 90)], &c).unwrap());
    }

    #[test]
    fn exact_plane_keys_match_robust_and_keep_first_seen_ids() {
        let cancel = CancelToken::default();
        for exponent in [-149, -100, -16, -1, 0, 15, 60] {
            let scale = (2f64.powi(exponent)) as f32;
            let make = |x: f32, y: f32, z: f32| [x * scale, y * scale, z * scale];
            let p = |offset: f32, x: f32, y: f32| make(x, y, offset + x + 2. * y);
            let f = [p(3., 4., 5.), p(3., 5., 5.), p(3., 4., 6.)];
            let reverse = [p(3., 1., -9.), p(3., 3., -7.), p(3., 3., -9.)];
            let offset = [p(4., 4., 5.), p(4., 5., 5.), p(4., 4., 6.)];
            let tris = [offset, f, reverse, offset];
            assert_eq!(lattice_plane_ids(&tris, &cancel).unwrap().unwrap(), [1., 2., 2., 1.]);
            assert_eq!(plane_ids(&tris, &cancel).unwrap(), robust_plane_ids(&tris, &cancel).unwrap());
        }
    }
    #[test]
    fn exact_plane_key_fallback_for_wide_exponent_and_degeneracy() {
        let cancel = CancelToken::default();
        let tiny = f32::from_bits(1);
        let plane = [[0., 0., 0.], [8., 0., 0.], [0., 8., 0.]];
        let same = [[tiny, 1., -0.], [1., 2., 0.], [0., 2., 0.]];
        let distant = [[0., 0., tiny], [8., 0., tiny], [0., 8., tiny]];
        let tris = [plane, same, distant];
        assert!(lattice_plane_ids(&tris, &cancel).unwrap().is_none());
        assert_eq!(plane_ids(&tris, &cancel).unwrap(), [1., 1., 2.]);
        assert!(lattice_plane_ids(&[plane, [plane[0]; 3]], &cancel).unwrap().is_none());
        assert_eq!(plane_ids(&[plane, [plane[0]; 3]], &cancel).unwrap(), [1., 1.]);
        cancel.cancel();
        assert!(plane_ids(&tris, &cancel).is_err());
    }
}
