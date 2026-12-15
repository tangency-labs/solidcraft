// Display only: drawing, colour and interaction maths that never reaches a design, so the
// platform's libm is fine here (the workspace bans it elsewhere, #13866).
#![allow(clippy::disallowed_methods)]
mod core {
    pub type V3 = [f32; 3];
}
mod certificate {
    use super::core::V3;
    #[cfg(test)]
    use robust::{Coord3D, orient3d};
    use solidcraft_geom::Vec3Geom;
    use solidcraft_kernel_api::Vec3;
    use solidcraft_render::{
        job::{CancelToken, ErrorCode, JobError, Result},
        optical_boundary::{ContactIndex, forbidden_contact},
    };
    use std::collections::{BTreeMap, BTreeSet};

    pub(super) const MAX_FACES: usize = 128;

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
        const INDEX_CAP: u64 = 32 * 1024;
        const BUILD_STEPS: usize = 4096;
        const QUERY_STEPS: usize = MAX_FACES * (2 * MAX_FACES);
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

    /// Plane identity only excludes a numerically re-hit interface after a bounce.
    /// It does not replace/interpolate any triangle or weld near-coplanar facets.
    #[cfg(test)]
    pub(super) fn plane_ids(input: &[[V3; 3]]) -> Vec<f32> {
        let point = |p: V3| Coord3D { x: f64::from(p[0]), y: f64::from(p[1]), z: f64::from(p[2]) };
        let mut planes: Vec<[Coord3D<f64>; 3]> = Vec::new();
        input
            .iter()
            .map(|vertices| {
                let v = vertices.map(point);
                let id = planes.iter().position(|&[a, b, c]| v.iter().all(|&p| orient3d(a, b, c, p) == 0.0)).unwrap_or_else(|| {
                    let i = planes.len();
                    planes.push(v);
                    i
                });
                (id + 1) as f32
            })
            .collect()
    }

    pub(super) fn certify(input: &[[V3; 3]], eye: V3, lo: V3, hi: V3, cancel: &CancelToken) -> Result<()> {
        cancel.check()?;
        if !(13..=MAX_FACES).contains(&input.len()) {
            return Err(invalid("requires 13..128 retained triangles"));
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
            assert_eq!(plane_ids(&[flat, coplanar, tilted]), [1.0, 1.0, 2.0]);
        }
        #[test]
        fn rejects_interior_camera() {
            let e = certify(&tetra(), [2.0; 3], [0.0; 3], [8.0; 3], &CancelToken::default()).unwrap_err();
            assert!(e.to_string().contains("camera outside bounds"));
        }
    }

    fn original_contact(t: &[[Vec3; 3]]) -> bool {
        t.iter().enumerate().any(|(i, &a)| t[..i].iter().any(|&b| forbidden_contact(a, b, true)))
    }
    pub fn proof() -> Result<()> {
        let c = CancelToken::default();
        let g = |v: [[f32; 3]; 3]| v.map(geometric);
        let central = g([[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]]);
        let crosses = g([[0., 0., -1.], [0., 0., 1.], [0.2, 0., 0.2]]);
        let shared = g([[-1., -1., 0.], [1., -1., 0.], [0., -2., 1.]]);
        let separate = g([[2., 2., 0.], [3., 2., 0.], [2., 3., 0.]]);
        let tiny = f32::from_bits(1);
        let near = g([[0., 0., tiny], [1., 0., tiny], [0., 1., tiny]]);
        for (case, expected) in
            [(vec![central, crosses], true), (vec![central, shared], false), (vec![central, separate], false), (vec![central, near], false)]
        {
            assert_eq!(first_contact(&case, &c)?.0, expected);
            assert_eq!(original_contact(&case), expected);
        }
        assert!(single_vertex_cycle(&[0, 1, 2], &[(0, 1), (1, 2), (2, 0)], &c)?);
        assert!(!single_vertex_cycle(&[0, 1, 2, 3, 4, 5], &[(0, 1), (1, 2), (2, 0), (3, 4), (4, 5), (5, 3)], &c)?);
        let mut ring = Vec::new();
        for i in 0..64 {
            let a = std::f64::consts::TAU * f64::from(i) / 64.;
            ring.push([(a.cos() * 8.) as f32, (a.sin() * 8.) as f32, 0.]);
        }
        let raw: Vec<_> = (0..64)
            .flat_map(|i| {
                let (a, b) = (ring[i], ring[(i + 1) % 64]);
                [[a, b, [0., 0., 3.]], [b, a, [0., 0., -3.]]]
            })
            .collect();
        certify(&raw, [12., 0., 0.], [-8., -8., -3.], [8., 8., 3.], &c)?;
        let result = first_contact(&raw.iter().copied().map(g).collect::<Vec<_>>(), &c)?;
        assert!(!result.0 && result.1 == 8128);
        assert!(!original_contact(&raw.iter().copied().map(g).collect::<Vec<_>>()));
        println!("bipyramid 128 triangles: {} exact pairs (brute 8128)", result.1);
        let mut seed = 0x9a8b7c6du32;
        let mut next = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            ((seed >> 17) as i32 - 16384) as f32 * (1. / 512.)
        };
        for i in 0..256 {
            let raw: Vec<_> = (0..16)
                .map(|j| {
                    let origin = if i % 2 == 0 { j as f32 * 15. - 110. } else { 0. };
                    g(std::array::from_fn(|_| [next() * 0.1 + origin, next() * 0.1, next() * 0.1]))
                })
                .collect();
            assert_eq!(first_contact(&raw, &c)?.0, original_contact(&raw));
        }
        println!("256 deterministic differential cases and near/crossing/shared/separate contacts matched");
        Ok(())
    }
}
fn main() -> Result<(), Box<dyn std::error::Error>> {
    Ok(certificate::proof()?)
}
