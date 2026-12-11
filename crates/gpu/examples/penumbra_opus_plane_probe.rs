//! ContactIndex scale qualification over the exact retained FP32 Opus shells.
//! This is the self-contact phase only; not full topology or optical admission.
// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]
mod core {
    pub type V3 = [f32; 3];
}
mod certificate {
    use super::core::V3;
    use robust::{Coord3D, orient3d};
    use solidcraft_geom::Vec3Geom;
    use solidcraft_kernel_api::Vec3;
    use solidcraft_render::{
        job::{CancelToken, ErrorCode, JobError, Result},
        optical_boundary::{ContactIndex, forbidden_contact},
    };
    use std::collections::{BTreeMap, BTreeSet};

    pub(super) const MAX_FACES: usize = 5120;

    fn invalid(detail: &str) -> JobError {
        JobError::new(ErrorCode::InvalidScene, format!("Penumbra closed mesh: {detail}"))
    }
    fn key(p: V3) -> [u32; 3] {
        p.map(|x| if x == 0.0 { 0 } else { x.to_bits() })
    }
    fn geometric(p: V3) -> Vec3 {
        Vec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))
    }
    fn visit(edges: &[Vec<usize>], origin: usize) -> BTreeSet<usize> {
        let mut stack = vec![origin];
        let mut seen = BTreeSet::new();
        while let Some(i) = stack.pop() {
            if seen.insert(i) {
                stack.extend(edges[i].iter().copied());
            }
        }
        seen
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
    fn first_contact(raw: &[[Vec3; 3]], cancel: &CancelToken) -> Result<(bool, usize)> {
        const INDEX_SCALE: f64 = 16_777_216.0;
        const INDEX_CAP: u64 = 1024 * 1024;
        const BUILD_STEPS: usize = 120000;
        const QUERY_STEPS: usize = 2_000_000;
        let scale = |t: [Vec3; 3]| t.map(|p| p * INDEX_SCALE);
        let exhausted = || JobError::new(ErrorCode::LimitExceeded, "Penumbra closed mesh: contact index budget exhausted");
        if ContactIndex::required_bytes(raw.len())? > INDEX_CAP {
            return Err(exhausted());
        }
        let mut index = ContactIndex::new(raw.len())?;
        let mut ready = false;
        for _ in 0..BUILD_STEPS {
            if index.step(|i| raw.get(i).copied().map(scale), cancel)? {
                ready = true;
                break;
            }
        }
        if !ready {
            return Err(exhausted());
        }
        let mut budget = QUERY_STEPS;
        let mut exact_pairs = 0;
        for (i, &triangle) in raw.iter().enumerate() {
            let mut query = index.query(scale(triangle))?;
            loop {
                budget = budget.checked_sub(1).ok_or_else(exhausted)?;
                let Some(candidate) = index.query_step(&mut query, cancel)? else { break };
                if let Some(j) = candidate.filter(|j| *j < i) {
                    exact_pairs += 1;
                    if forbidden_contact(triangle, raw[j], true) {
                        return Ok((true, exact_pairs));
                    }
                }
            }
        }
        Ok((false, exact_pairs))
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
        // With at most 40 coordinate magnitude bits: edge < 2^41,
        // component of cross < 2^83, constant < 3*2^123. All fit i128.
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
            return Err(invalid("requires 13..5120 retained triangles"));
        }
        if (0..3).any(|k| lo[k] < -256.0 || hi[k] > 256.0 || hi[k] - lo[k] < 0.25) || !(0..3).any(|k| eye[k] < lo[k] - 0.01 || eye[k] > hi[k] + 0.01)
        {
            return Err(invalid("camera outside bounds and a bounded camera-relative shell are required"));
        }
        let mut raw = Vec::with_capacity(input.len());
        let mut corners = BTreeMap::new();
        let mut edges = BTreeMap::<(usize, usize), Vec<(usize, bool)>>::new();
        let mut incident = BTreeMap::<usize, Vec<usize>>::new();
        let mut volume6: f64 = 0.0;
        let center = geometric(lo);
        for (f, &p) in input.iter().enumerate() {
            cancel.check()?;
            if p.iter().any(|a| (0..3).any(|k| !a[k].is_finite() || !(lo[k]..=hi[k]).contains(&a[k]))) {
                return Err(invalid("nonfinite coordinate or inexact bounds"));
            }
            let [a, b, c] = p.map(geometric);
            if (b - a).cross(c - a).len() <= 1e-8 {
                return Err(invalid("degenerate or undersized retained triangle"));
            }
            raw.push([a, b, c]);
            volume6 += (a - center).dot((b - center).cross(c - center));
            let ids = p.map(|p| {
                let at = corners.len();
                *corners.entry(key(p)).or_insert(at)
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
        let mut faces = vec![Vec::new(); input.len()];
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
        if visit(&faces, 0).len() != input.len() {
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
        if first_contact(&raw, cancel)?.0 {
            return Err(invalid("self-intersection or non-topological contact"));
        }
        Ok(())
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
    pub(super) fn exact_ids(input: &[[V3; 3]], cancel: &CancelToken) -> Result<(Vec<f32>, bool)> {
        match lattice_plane_ids(input, cancel)? {
            Some(ids) => Ok((ids, true)),
            None => Ok((robust_plane_ids(input, cancel)?, false)),
        }
    }
    pub(super) fn reference(input: &[[V3; 3]], cancel: &CancelToken) -> Result<Vec<f32>> {
        robust_plane_ids(input, cancel)
    }
}
use serde_json::{Value, json};
use solidcraft_engine::{Session, product_scene};
use solidcraft_geom::MeshGeom;
use solidcraft_kernel_api::Vec3;
use solidcraft_render::job::CancelToken;
use std::{error::Error, fs, path::Path, time::Instant};

fn check(tris: &[[[f32; 3]; 3]], cancel: &CancelToken) -> Result<Value, Box<dyn Error>> {
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        v[v.len() / 2]
    };
    let mut time_old = Vec::new();
    let mut time_new = Vec::new();
    let mut got = None;
    for i in 0..9 {
        let start = Instant::now();
        let (reference, actual, used_lattice, old_ms, new_ms) = if i % 2 == 0 {
            let reference = certificate::reference(tris, cancel)?;
            let old_ms = start.elapsed().as_secs_f64() * 1000.;
            let start = Instant::now();
            let (actual, lattice) = certificate::exact_ids(tris, cancel)?;
            let new_ms = start.elapsed().as_secs_f64() * 1000.;
            (reference, actual, lattice, old_ms, new_ms)
        } else {
            let (actual, lattice) = certificate::exact_ids(tris, cancel)?;
            let new_ms = start.elapsed().as_secs_f64() * 1000.;
            let start = Instant::now();
            let reference = certificate::reference(tris, cancel)?;
            let old_ms = start.elapsed().as_secs_f64() * 1000.;
            (reference, actual, lattice, old_ms, new_ms)
        };
        assert_eq!(reference, actual);
        time_old.push(old_ms);
        time_new.push(new_ms);
        got = Some((actual, used_lattice));
    }
    let (actual, used_lattice) = got.unwrap();
    assert_eq!(actual, certificate::plane_ids(tris, cancel)?);
    let num = actual.into_iter().map(|x| x as usize).max().unwrap_or(0);
    let (mut lo, mut hi) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for &p in tris.iter().flatten() {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    let eye = [lo[0] - 24., 0., 0.];
    let begin = Instant::now();
    let topology = certificate::certify(tris, eye, lo, hi, cancel);
    let certificate_ms = begin.elapsed().as_secs_f64() * 1000.;
    let verdict = topology.map_or_else(|e| e.to_string(), |_| "admitted".to_string());
    Ok(json!({"first_appearance_ids_exact":true,"used_i128_lattice":used_lattice,"plane_groups":num,
              "triangles":tris.len(),"median_robust_ms":median(time_old),"median_indexed_ms":median(time_new),
              "repeat_per_arm":9,"cpu_certificate_experimental_5120":verdict,"cpu_certificate_wall_ms":certificate_ms,
              "render_supported":false,"cpu_certificate_hypothetical_limits":{"faces":5120,"index_bytes":1048576,
               "max_build_steps":120000,"max_query_steps":2_000_000}}))
}

fn main() -> Result<(), Box<dyn Error>> {
    solidcraft_engine_app::install();
    let a: Vec<_> = std::env::args_os().collect();
    if a.len() != 4 {
        return Err("usage: penumbra_opus_contact_probe OPUS.sc MASTER.json NEW_OUT_DIR".into());
    }
    let bytes = fs::read(&a[1])?;
    assert!(bytes.len() <= 64 << 20);
    let mut s = Session::new(solidcraft_io::read_design(&bytes)?);
    let original = s.doc.to_json();
    let inv = s.execute("render.scene", &json!({}))?;
    let meshes = product_scene::extract(&s)?;
    let rows = inv["bodies"].as_array().ok_or("inventory")?;
    assert_eq!(rows.len(), 511);
    let scene: Value = serde_json::from_slice(&fs::read(&a[2])?)?;
    let optics = scene["setup"]["optics"].as_array().ok_or("optics")?;
    assert_eq!(optics.len(), 30);
    let cancel = CancelToken::default();
    let mut reports = Vec::new();
    for binding in optics {
        let target = &binding["target"];
        let (i, row) = rows.iter().enumerate().find(|(_, x)| x["stable_target"] == *target).ok_or("native optical target")?;
        assert_eq!(rows.iter().filter(|x| x["stable_target"] == *target).count(), 1);
        let name = row["name"].as_str().ok_or("native title")?;
        let count = row["triangles"].as_u64().ok_or("native count")?;
        if count > 128 && !["Glass - smoked rounded toroid", "Glass - clear calibration sphere", "S2 - amber solid ellipsoid"].contains(&name) {
            continue;
        }
        let body = &meshes.meshes[i];
        assert_eq!(body.name, name);
        assert_eq!(count, body.mesh.triangles.len() as u64);
        let bounds = body.mesh.bounds();
        let center = (bounds.min + bounds.max) * 0.5;
        let rebased: Vec<_> = body
            .mesh
            .positions
            .iter()
            .map(|&p| {
                let p = p - center;
                Vec3::new(p.x as f32 as f64, p.y as f32 as f64, p.z as f32 as f64)
            })
            .collect();
        let tris: Vec<_> = body.mesh.triangles.iter().map(|t| t.map(|j| rebased[j as usize])).collect();
        let retained: Vec<_> = tris.iter().map(|t| t.map(|p| [p.x as f32, p.y as f32, p.z as f32])).collect();
        let mut r = check(&retained, &cancel)?;
        r["target"] = target.clone();
        r["triangles"] = json!(count);
        r["camera_relative_anchor_world_mm"] = json!(center);
        reports.push(r);
    }
    assert_eq!(s.doc.to_json(), original);
    let out = Path::new(&a[3]);
    fs::create_dir(out)?;
    fs::write(out.join("plane-proof.json"), serde_json::to_vec_pretty(&reports)?)?;
    println!("{}", serde_json::to_string(&reports)?);
    Ok(())
}
