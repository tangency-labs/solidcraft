mod narrow;
mod rings;
pub fn ring_seams(mesh: &Mesh, arcs: &[crate::bores::Circle]) -> Option<Vec<Part>> {
    rings::recover(mesh, arcs)
}
use crate::{Mesh, attributes, solid::Part};
use std::collections::{BTreeMap, HashMap, HashSet};

type P = [f64; 3];
type T = [usize; 3];
type E = (usize, usize);
type Color = Option<[u8; 3]>;
fn sub(a: P, b: P) -> P {
    std::array::from_fn(|k| a[k] - b[k])
}
fn dot(a: P, b: P) -> f64 {
    (0..3).map(|k| a[k] * b[k]).sum()
}
fn cross(a: P, b: P) -> P {
    std::array::from_fn(|k| a[(k + 1) % 3] * b[(k + 2) % 3] - a[(k + 2) % 3] * b[(k + 1) % 3])
}
fn edge(a: usize, b: usize) -> E {
    (a.min(b), a.max(b))
}
fn sides(t: T) -> [(usize, usize); 3] {
    [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
}
fn incidences(faces: &[(T, Color)]) -> BTreeMap<E, Vec<(usize, bool)>> {
    let mut edges = BTreeMap::<E, Vec<_>>::new();
    for (i, (t, _)) in faces.iter().enumerate() {
        for (a, b) in sides(*t) {
            edges.entry(edge(a, b)).or_default().push((i, a < b));
        }
    }
    edges
}
// Euclidean welding across bin boundaries. Keep an existing point, and never
// chain a sequence of short hops into a large displacement.
fn weld(mesh: &Mesh, eps: f64, min_height: f64) -> (Vec<P>, Vec<(T, Color)>) {
    let mut bins = HashMap::<[i64; 3], Vec<usize>>::new();
    let mut points: Vec<P> = Vec::new();
    let mut ids = Vec::new();
    for p in &mesh.points {
        let p = p.map(f64::from);
        let b = p.map(|x| (x / eps).floor() as i64);
        let mut nearest = None;
        let mut distance = eps * eps;
        for i in -1..=1 {
            for j in -1..=1 {
                for k in -1..=1 {
                    if let Some(bucket) = bins.get(&[b[0] + i, b[1] + j, b[2] + k]) {
                        for &v in bucket {
                            let d = sub(points[v], p);
                            let dist = dot(d, d);
                            if dist <= distance {
                                nearest = Some(v);
                                distance = dist;
                            }
                        }
                    }
                }
            }
        }
        ids.push(nearest.unwrap_or_else(|| {
            let id = points.len();
            points.push(p);
            bins.entry(b).or_default().push(id);
            id
        }));
    }
    let mut faces = Vec::new();
    let mut unique = HashSet::new();
    for (t, &color) in mesh.indices.as_chunks::<3>().0.iter().zip(&mesh.colors) {
        let t = [ids[t[0]], ids[t[1]], ids[t[2]]];
        let [a, b, c] = t.map(|i| points[i]);
        let ab = sub(a, b);
        let bc = sub(b, c);
        let ca = sub(c, a);
        let area = cross(ab, bc);
        if dot(area, area)
            <= min_height * min_height * dot(ab, ab).max(dot(bc, bc)).max(dot(ca, ca))
        {
            continue;
        }
        let mut key = t;
        key.sort_unstable();
        if unique.insert(key) {
            faces.push((t, color));
        }
    }
    (points, faces)
}
const MAX_STITCH_CANDIDATES: usize = 4_000_000;

// Split boundary triangles where another boundary vertex lies on their side.
// Charge every visit to the shared budget, including vertices rejected by the
// bounding box. Drawings with many overlapping bounds can still be expensive.
fn stitch(
    points: &[P],
    faces: &mut Vec<(T, Color)>,
    eps: f64,
    remaining: &mut usize,
) -> Option<()> {
    for _ in 0..8 {
        let edges = incidences(faces);
        let mut ids = Vec::new();
        for (&(a, b), v) in &edges {
            if v.len() == 1 {
                ids.extend([a, b]);
            }
        }
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return Some(());
        }
        let sorted: [Vec<usize>; 3] = std::array::from_fn(|k| {
            let mut v = ids.clone();
            v.sort_by(|&a, &b| points[a][k].total_cmp(&points[b][k]));
            v
        });
        let mut seen = HashSet::new();
        let mut add = Vec::new();
        for ((a, b), v) in edges {
            if v.len() != 1 || seen.contains(&v[0].0) {
                continue;
            }
            let delta = sub(points[b], points[a]);
            let l = dot(delta, delta);
            let min: P = std::array::from_fn(|k| points[a][k].min(points[b][k]) - eps);
            let max: P = std::array::from_fn(|k| points[a][k].max(points[b][k]) + eps);
            let windows = sorted
                .each_ref()
                .into_iter()
                .enumerate()
                .filter_map(|(k, order)| {
                    let start = order.partition_point(|&i| points[i][k] < min[k]);
                    let end = order.partition_point(|&i| points[i][k] <= max[k]);
                    order.get(start..end)
                });
            let candidates = windows.min_by_key(|window| window.len())?;
            if candidates.len() > *remaining {
                *remaining = 0;
                return None;
            }
            *remaining -= candidates.len();
            let mut chain = Vec::new();
            for &m in candidates {
                if m == a
                    || m == b
                    || (0..3).any(|k| points[m][k] < min[k] || points[m][k] > max[k])
                {
                    continue;
                }
                let d = sub(points[m], points[a]);
                let t = dot(d, delta) / l;
                if t <= 0. || t >= 1. {
                    continue;
                }
                let off = std::array::from_fn(|k| d[k] - delta[k] * t);
                if dot(off, off) <= eps * eps {
                    chain.push((t, m));
                }
            }
            if chain.is_empty() {
                continue;
            }
            let (idx, forward) = v[0];
            let (tri, color) = faces[idx];
            let Some(&c) = tri.iter().find(|&&x| x != a && x != b) else {
                continue;
            };
            chain.sort_by(|x, y| x.0.total_cmp(&y.0).then_with(|| x.1.cmp(&y.1)));
            let mut last = a;
            let mut replacement = Vec::new();
            for (_, m) in chain.into_iter().chain(std::iter::once((1., b))) {
                if m == c {
                    replacement.clear();
                    break;
                }
                replacement.push((if forward { [last, m, c] } else { [m, last, c] }, color));
                last = m;
            }
            if let Some(first) = replacement.pop() {
                faces[idx] = first;
                add.extend(replacement);
                seen.insert(idx);
            }
        }
        if add.is_empty() {
            return Some(());
        }
        faces.extend(add);
    }
    Some(())
}
fn parts(points: &[P], faces: &[(T, Color)]) -> Option<Vec<Part>> {
    if faces.is_empty() {
        return None;
    }
    let edges = incidences(faces);
    let mut adjacent = vec![Vec::new(); faces.len()];
    for v in edges.values() {
        match v.as_slice() {
            &[(a, x), (b, y)] => {
                adjacent[a].push((b, x == y));
                adjacent[b].push((a, x == y));
            }
            v if v.len() > 2 => (),
            _ => return None,
        }
    }
    let mut flips = vec![None; faces.len()];
    let mut parts = Vec::new();
    for seed in 0..faces.len() {
        if flips[seed].is_some() {
            continue;
        }
        let mut queue = vec![seed];
        flips[seed] = Some(false);
        let mut i = 0;
        while i < queue.len() {
            let a = queue[i];
            i += 1;
            for &(b, reverse) in &adjacent[a] {
                let value = flips[a]? ^ reverse;
                match flips[b] {
                    None => {
                        flips[b] = Some(value);
                        queue.push(b);
                    }
                    Some(f) if f != value => return None,
                    _ => (),
                }
            }
        }
        let mut m = Mesh::default();
        let mut balance = HashMap::<E, (usize, i32)>::new();
        let origin = points[faces[seed].0[0]];
        let mut vol = 0.;
        let mut flipped = 0;
        for &idx in &queue {
            let (mut t, col) = faces[idx];
            if flips[idx]? {
                t.swap(1, 2);
                flipped += 1;
            }
            let [a, b, c] = t.map(|v| sub(points[v], origin));
            vol += dot(a, cross(b, c));
            let local = t.map(|id| m.vertex(points[id].map(|x| x as f32)));
            for (a, b) in sides(local) {
                let ent = balance.entry(edge(a, b)).or_default();
                ent.0 += 1;
                ent.1 += if a < b { 1 } else { -1 };
            }
            m.indices.extend(local);
            m.colors.push(col);
        }
        if balance.values().any(|&v| v != (2, 0)) || vol.abs() < 1e-12 || queue.len() > 50000 {
            return None;
        }
        // The flood fill uses either orientation according to its seed. Recover
        // the orientation most input faces support before interpreting volume.
        let kept = queue.len() - flipped;
        if flipped == kept {
            return None;
        }
        let source_volume = if flipped > kept { -vol } else { vol };
        if source_volume < 0. && queue.len() != faces.len() {
            // A mostly inward shell may enclose a void. These parts are converted
            // independently, so emitting it here could fill a design's cavity.
            return None;
        }
        if vol < 0. {
            for t in m.indices.as_chunks_mut::<3>().0 {
                t.swap(1, 2);
            }
        }
        parts.push(Part {
            paint: attributes::paint(&m),
            mesh: m,
        });
    }
    Some(parts)
}
pub fn shells(mesh: &Mesh) -> Option<Vec<Part>> {
    let mut remaining = MAX_STITCH_CANDIDATES;
    shells_with_budget(mesh, &mut remaining)
}

fn shells_with_budget(mesh: &Mesh, remaining: &mut usize) -> Option<Vec<Part>> {
    // Vertex coincidence and triangle height have different meanings. A long,
    // very narrow facet may still be the only wall along a machined edge.
    for (eps, min_height) in [
        (0.001, 0.001),
        (0.005, 0.005),
        (0.0001, 1e-8),
        (0.001, 1e-8),
        (0.00001, 1e-8),
        (0.0005, 1e-8),
        (0.0025, 1e-8),
    ] {
        let (points, mut faces) = weld(mesh, eps, min_height);
        stitch(&points, &mut faces, eps, remaining)?;
        // A split can emit a collinear child even if its parent was sound.
        // On the narrow-facet path reject children too small for the kernel.
        if min_height < eps
            && faces.iter().any(|(t, _)| {
                let [a, b, c] = t.map(|i| points[i]);
                let ab = sub(a, b);
                let bc = sub(b, c);
                let area = cross(ab, bc);
                dot(area, area) <= 1e-18
            })
        {
            continue;
        }
        if let Some(result) = parts(&points, &faces) {
            return Some(result);
        }
    }
    None
}

// Adjacent planar fills can contain the same sliver with opposite winding.
// Only cancel exact pairs, never a repeated face with the same orientation.
fn cancel_pairs(mesh: &Mesh) -> Option<Mesh> {
    let triangles = mesh.indices.as_chunks::<3>().0;
    let mut seen = HashMap::new();
    let mut omit = vec![false; triangles.len()];
    for (i, &t) in triangles.iter().enumerate() {
        let mut key = t;
        key.sort_unstable();
        if let Some(j) = seen.insert(key, i) {
            let [a, b, c] = triangles[j];
            if omit[j] || ![[a, c, b], [c, b, a], [b, a, c]].contains(&t) {
                return None;
            }
            omit[j] = true;
            omit[i] = true;
        }
    }
    if !omit.contains(&true) {
        return None;
    }
    let mut out = Mesh {
        points: mesh.points.clone(),
        ..Mesh::default()
    };
    for (i, t) in triangles.iter().enumerate() {
        if !omit[i] {
            out.indices.extend_from_slice(t);
            out.colors.push(*mesh.colors.get(i)?);
        }
    }
    Some(out)
}

/// Recover a single drawing with verified closed plane boundaries. Preserve
/// disconnected shells as regions of the same body, with independent indices.
pub fn closed_drawing(mesh: &Mesh) -> Option<Part> {
    let mut remaining = MAX_STITCH_CANDIDATES;
    let parts = shells_with_budget(mesh, &mut remaining)
        .or_else(|| shells_with_budget(&cancel_pairs(mesh)?, &mut remaining))?;
    let mut joined = Mesh::default();
    for part in parts {
        let offset = joined.points.len();
        joined.points.extend(part.mesh.points);
        joined
            .indices
            .extend(part.mesh.indices.into_iter().map(|j| offset + j));
        joined.colors.extend(part.mesh.colors);
    }
    if joined.indices.is_empty() || joined.indices.len() > 150000 {
        return None;
    }
    Some(Part {
        paint: attributes::paint(&joined),
        mesh: joined,
    })
}

#[cfg(test)]
#[test]
fn closed_drawing_keeps_both_shells_and_cancels_only_opposite_pairs() {
    let mut mesh = Mesh::default();
    for x in [0., 4.] {
        let n = mesh.points.len();
        mesh.points
            .extend([[x, 0., 0.], [x + 1., 0., 0.], [x, 1., 0.], [x, 0., 1.]]);
        mesh.indices
            .extend([0, 2, 1, 0, 1, 3, 0, 3, 2, 1, 2, 3].map(|i| n + i));
        mesh.colors.extend([None; 4]);
    }
    let original = mesh.indices.clone();
    mesh.indices.extend([0, 1, 4, 1, 0, 4]);
    mesh.colors.extend([Some([255, 0, 0]); 2]);
    assert_eq!(cancel_pairs(&mesh).unwrap().indices, original);
    let part = closed_drawing(&mesh).unwrap();
    assert_eq!(part.mesh.indices.len(), 24);
    assert_eq!(part.mesh.colors, vec![None; 8]);
    assert!(part.mesh.indices[..12].iter().all(|&i| i < 4));
    assert!(part.mesh.indices[12..].iter().all(|&i| (4..8).contains(&i)));
    mesh.indices.swap(27, 28);
    assert!(cancel_pairs(&mesh).is_none());
}

#[cfg(test)]
#[test]
fn stitch_prunes_shared_coordinate_spans_and_charges_repeated_queries() {
    let mut points = Vec::new();
    let mut faces = Vec::new();
    for i in 0..128 {
        let y = f64::from(i) * 4.;
        let n = points.len();
        points.extend([[0., y, 0.], [100., y, 0.], [50., y + 1., 0.]]);
        faces.push(([n, n + 1, n + 2], None));
    }
    let original = faces.clone();
    let mut remaining = 9 * faces.len();
    assert_eq!(stitch(&points, &mut faces, 0.001, &mut remaining), Some(()));
    assert_eq!(faces, original);
    // Sharing this budget across a retry keeps the total number of visits
    // bounded even when several tolerances inspect the same drawing.
    assert_eq!(stitch(&points, &mut faces, 0.005, &mut remaining), None);
    assert_eq!(remaining, 0);
    assert_eq!(faces, original);
}

#[cfg(test)]
#[test]
fn shell_majority_keeps_a_cavity_from_becoming_a_solid_in_any_face_order() {
    let points = [
        [0., 0., 0.],
        [10., 0., 0.],
        [0., 10., 0.],
        [0., 0., 10.],
        [1., 1., 1.],
        [2., 1., 1.],
        [1., 2., 1.],
        [1., 1., 2.],
    ];
    let outward = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
    let outer = outward.map(|face| (face, None));
    let mut cavity = outward.map(|[a, b, c]| ([a + 4, c + 4, b + 4], None));
    cavity[0].0.swap(1, 2);
    let mut solid = outward.map(|face| (face, None));
    solid[0].0.swap(1, 2);
    for _ in 0..4 {
        let drawing: Vec<_> = outer.into_iter().chain(cavity).collect();
        assert!(parts(&points, &drawing).is_none());
        assert_eq!(parts(&points, &solid).unwrap().len(), 1);
        cavity.rotate_left(1);
        solid.rotate_left(1);
    }
    solid[1].0.swap(1, 2);
    assert!(parts(&points, &solid).is_none());
}

pub fn edge_defects(mesh: &Mesh) -> (usize, usize, Vec<[[f32; 3]; 2]>) {
    // Count exact source edge incidences with one packed key per triangle side.
    // The upper bits hold the lesser vertex index; the low bit holds direction.
    let mut keys = Vec::with_capacity(mesh.indices.len());
    for t in mesh.indices.as_chunks::<3>().0 {
        for (a, b) in sides([t[0], t[1], t[2]]) {
            let (lo, hi) = edge(a, b);
            keys.push(((lo as u64) << 33) | ((hi as u64) << 1) | u64::from(a < b));
        }
    }
    keys.sort_unstable();
    let mut open = 0;
    let mut ambiguous = 0;
    let mut samples = Vec::new();
    let mut i = 0;
    while i < keys.len() {
        let key = keys[i] >> 1;
        let mut j = i + 1;
        while j < keys.len() && keys[j] >> 1 == key {
            j += 1;
        }
        if j - i != 2 || keys[i] == keys[j - 1] {
            if j - i == 1 {
                open += 1;
            } else {
                ambiguous += 1;
            }
            if samples.len() < 6 {
                let [a, b] = [(key >> 32) as usize, (key & 0xffff_ffff) as usize]
                    .map(|idx| mesh.points[idx]);
                samples.push([a, b]);
            }
        }
        i = j;
    }
    (open, ambiguous, samples)
}
fn component_roots(mesh: &Mesh) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..mesh.points.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while parent[i] != i {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    for t in mesh.indices.as_chunks::<3>().0 {
        let a = root(&mut parent, t[0]);
        for &b in &t[1..] {
            let b = root(&mut parent, b);
            parent[b] = a;
        }
    }
    for i in 0..parent.len() {
        parent[i] = root(&mut parent, i);
    }
    parent
}
pub fn ambiguous_cavity(mesh: &Mesh) -> bool {
    let parent = component_roots(mesh);
    let mut groups = BTreeMap::new();
    for t in mesh.indices.as_chunks::<3>().0 {
        let id = parent[t[0]];
        let origin = mesh.points[id].map(f64::from);
        let (min, max, vol) = groups.entry(id).or_insert((origin, origin, 0.));
        let p = [t[0], t[1], t[2]].map(|j| mesh.points[j].map(f64::from));
        for v in p {
            for k in 0..3 {
                min[k] = min[k].min(v[k]);
                max[k] = max[k].max(v[k]);
            }
        }
        *vol += dot(
            sub(p[0], origin),
            cross(sub(p[1], origin), sub(p[2], origin)),
        );
    }
    groups.values().any(|(lo, hi, signed)| {
        *signed < 0.
            && groups
                .values()
                .filter(|(min, max, v)| {
                    *v > 0. && (0..3).all(|k| min[k] <= lo[k] && max[k] >= hi[k])
                })
                .count()
                != 1
    })
}

// Two shells can share a vertex or meet along a non-manifold edge. Cross
// only two-face edges to collect faces of a single source shell.
fn face_components(mesh: &Mesh) -> Vec<usize> {
    let mut parent: Vec<usize> = (0..mesh.colors.len()).collect();
    fn root(parent: &mut [usize], mut i: usize) -> usize {
        while i != parent[i] {
            parent[i] = parent[parent[i]];
            i = parent[i];
        }
        i
    }
    let mut edges = HashMap::<E, (usize, usize, u32)>::new();
    for (i, t) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
        for (a, b) in sides([t[0], t[1], t[2]]) {
            let e = edges.entry(edge(a, b)).or_insert((i, i, 0));
            e.1 = i;
            e.2 += 1;
        }
    }
    for (a, b, n) in edges.into_values() {
        if n == 2 {
            let x = root(&mut parent, a);
            let y = root(&mut parent, b);
            parent[x] = y;
        }
    }
    for i in 0..parent.len() {
        parent[i] = root(&mut parent, i);
    }
    parent
}

pub fn independent_solids(mesh: &Mesh) -> (Vec<usize>, BTreeMap<usize, Mesh>) {
    let mut repaired = BTreeMap::new();
    let roots = face_components(mesh);
    let mut groups = BTreeMap::<usize, (Vec<usize>, [f32; 3], [f32; 3])>::new();
    for (i, t) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
        let g = groups
            .entry(roots[i])
            .or_insert_with(|| (Vec::new(), mesh.points[t[0]], mesh.points[t[0]]));
        g.0.push(i);
        for &j in t {
            for k in 0..3 {
                g.1[k] = g.1[k].min(mesh.points[j][k]);
                g.2[k] = g.2[k].max(mesh.points[j][k]);
            }
        }
    }
    let mut labels = vec![0; mesh.colors.len()];
    if groups.len() < 2 || groups.len() > 4096 {
        return (labels, repaired);
    }
    let mut n = 0;
    let mut remaining = MAX_STITCH_CANDIDATES;
    for (&id, (faces, lo, hi)) in &groups {
        if faces.len() < 4
            || faces.len() > 50000
            || faces
                .iter()
                .any(|&i| mesh.colors[i] != mesh.colors[faces[0]])
        {
            continue;
        }
        let origin = lo.map(f64::from);
        let mut volume = 0.;
        let mut edges = HashMap::<E, (usize, i32)>::new();
        for &i in faces {
            let t = [
                mesh.indices[3 * i],
                mesh.indices[3 * i + 1],
                mesh.indices[3 * i + 2],
            ];
            let [a, b, c] = t.map(|v| sub(mesh.points[v].map(f64::from), origin));
            volume += dot(a, cross(b, c));
            for (a, b) in sides(t) {
                let entry = edges.entry(edge(a, b)).or_default();
                entry.0 += 1;
                entry.1 += if a < b { 1 } else { -1 };
            }
        }
        let closed = volume > 1e-9 && edges.values().all(|&x| x == (2, 0));
        if !closed && (volume <= 0. || edges.values().any(|e| e.0 > 2)) {
            continue;
        }
        let mut spans = [(f64::INFINITY, f64::NEG_INFINITY); 10];
        for &face in faces {
            for &i in &mesh.indices[3 * face..3 * face + 3] {
                for ((min, max), v) in spans.iter_mut().zip(diagonal(mesh.points[i])) {
                    *min = min.min(v);
                    *max = max.max(v);
                }
            }
        }
        // A whole-part bounding box can surround an adjacent fastener even when
        // all of its faces are outside the fastener. Check the actual facets.
        if groups.iter().any(|(&other, (triangles, a, b))| {
            if other == id || (0..3).any(|k| a[k] >= hi[k] || b[k] <= lo[k]) {
                return false;
            }
            triangles.iter().any(|&i| {
                let tri = &mesh.indices[3 * i..3 * i + 3];
                (0..3).all(|k| {
                    tri.iter().any(|&v| mesh.points[v][k] > lo[k])
                        && tri.iter().any(|&v| mesh.points[v][k] < hi[k])
                }) && {
                    let projections = [tri[0], tri[1], tri[2]].map(|i| diagonal(mesh.points[i]));
                    spans.iter().enumerate().all(|(k, &(lo, hi))| {
                        projections.iter().any(|p| p[k] > lo)
                            && projections.iter().any(|p| p[k] < hi)
                    })
                }
            })
        }) {
            continue;
        }
        if !closed {
            let mut local = Mesh::default();
            for &face in faces {
                for &i in &mesh.indices[3 * face..3 * face + 3] {
                    let v = local.vertex(mesh.points[i]);
                    local.indices.push(v);
                }
                local.colors.push(mesh.colors[face]);
            }
            let Some(mut parts) = shells_with_budget(&local, &mut remaining) else {
                continue;
            };
            if parts.len() != 1 {
                continue;
            }
            let Some(part) = parts.pop() else { continue };
            repaired.insert(n + 1, part.mesh);
        }
        n += 1;
        for &i in faces {
            labels[i] = n;
        }
    }
    (labels, repaired)
}

fn diagonal(p: [f32; 3]) -> [f64; 10] {
    let [x, y, z] = p.map(f64::from);
    [
        x + y,
        x - y,
        x + z,
        x - z,
        y + z,
        y - z,
        x + y + z,
        x + y - z,
        x - y + z,
        x - y - z,
    ]
}

// The two tessellations of a circular seam may use a chord and two shorter
// chords. Reuse the finer boundary only when the reference circle confirms all
// three vertices and the fully repaired component closes.
fn sampled_arc(points: &[P], a: usize, m: usize, b: usize) -> bool {
    let u = sub(points[m], points[a]);
    let v = sub(points[b], points[a]);
    let n = cross(u, v);
    let nn = dot(n, n);
    let ll = dot(v, v);
    if nn < 1e-6 * ll || nn > 0.0025 * ll * ll {
        return false;
    }
    let nu = cross(n, u);
    let vn = cross(v, n);
    let center: P =
        std::array::from_fn(|k| points[a][k] + (dot(u, u) * vn[k] + ll * nu[k]) / (2. * nn));
    let axis = n.map(|x| x / nn.sqrt());
    let start = sub(points[a], center);
    let r = dot(start, start).sqrt();
    if r < 0.01 {
        return false;
    }
    // Check independent samples along the same ring, beyond each end of the gap.
    let mut before = false;
    let mut after = false;
    let mut witnesses = Vec::new();
    for &p in points {
        let d = sub(p, center);
        if dot(d, axis).abs() > 0.001 || (dot(d, d).sqrt() - r).abs() > 0.001 {
            continue;
        }
        let along = dot(sub(p, points[a]), v) / ll;
        if along > -4. && along < -0.1 {
            before = true;
        } else if along > 1.1 && along < 5. {
            after = true;
        } else {
            continue;
        }
        if witnesses
            .iter()
            .all(|q: &P| dot(sub(p, *q), sub(p, *q)) > ll * 0.01)
        {
            witnesses.push(p);
        }
        if before && after && witnesses.len() >= 4 {
            return true;
        }
    }
    false
}
pub fn circular_seams(mesh: &Mesh, arcs: &[crate::bores::Circle]) -> Option<Vec<Part>> {
    let (points, mut faces) = weld(mesh, 0.001, 1e-8);
    let mut any = false;
    for _ in 0..4 {
        let edges = incidences(&faces);
        let mut neighbors = BTreeMap::<usize, Vec<usize>>::new();
        for (&(a, b), inc) in &edges {
            if inc.len() == 1 {
                neighbors.entry(a).or_default().push(b);
                neighbors.entry(b).or_default().push(a);
            }
        }
        let mut changed = HashSet::new();
        for (&(a, b), inc) in &edges {
            if inc.len() != 1 && inc.len() != 3 {
                continue;
            }
            let (Some(left), Some(right)) = (neighbors.get(&a), neighbors.get(&b)) else {
                continue;
            };
            let chord = sub(points[b], points[a]);
            let length2 = dot(chord, chord);
            let mut matches = left
                .iter()
                .copied()
                .filter(|m| right.contains(m))
                .filter(|&m| {
                    let d = sub(points[m], points[a]);
                    let t = dot(d, chord) / length2;
                    if !(0.1..0.9).contains(&t) {
                        return false;
                    }
                    arcs.iter().any(|arc| {
                        let axial = |p: P| dot(sub(p, arc.center), arc.axis);
                        let h = axial(points[a]);
                        if length2 >= 0.25 * arc.radius * arc.radius
                            || ![a, m, b].iter().all(|&v| {
                                let d = sub(points[v], arc.center);
                                let offset = axial(points[v]);
                                let radial: P =
                                    std::array::from_fn(|k| d[k] - offset * arc.axis[k]);
                                (offset - h).abs() < 0.001
                                    && (dot(radial, radial).sqrt() - arc.radius).abs() < 0.001
                            })
                        {
                            return false;
                        }
                        h.abs() < 0.001
                            || arcs.iter().any(|other| {
                                let d = sub(other.center, arc.center);
                                let span = dot(d, arc.axis);
                                let off: P = std::array::from_fn(|k| d[k] - span * arc.axis[k]);
                                (other.radius - arc.radius).abs() < 0.001
                                    && dot(off, off) < 1e-6
                                    && dot(other.axis, arc.axis).abs() > 0.999999
                                    && span.abs() > 0.001
                                    && (0.0..=1.0).contains(&(h / span))
                            })
                    }) || sampled_arc(&points, a, m, b)
                });
            let Some(m) = matches.next() else { continue };
            if matches.next().is_some() {
                return None;
            }
            let plane = cross(chord, sub(points[m], points[a]));
            let mut candidates = inc.iter().copied().filter(|&(i, _)| {
                let t = faces[i].0;
                if t.contains(&m) {
                    return false;
                }
                inc.len() == 1
                    || t.iter().any(|&v| {
                        dot(sub(points[v], points[a]), plane).abs()
                            > 0.001 * dot(plane, plane).sqrt()
                    })
            });
            let Some((i, forward)) = candidates.next() else {
                continue;
            };
            if candidates.next().is_some() || !changed.insert(i) {
                continue;
            }
            let (tri, color) = faces[i];
            let c = *tri.iter().find(|&&v| v != a && v != b)?;
            let (u, v) = if forward { (a, b) } else { (b, a) };
            let n =
                |x: usize, y: usize| cross(sub(points[y], points[x]), sub(points[c], points[x]));
            let before = n(u, v);
            if dot(before, n(u, m)) <= 0. || dot(before, n(m, v)) <= 0. {
                return None;
            }
            faces[i] = ([u, m, c], color);
            faces.push(([m, v, c], color));
        }
        if changed.is_empty() {
            break;
        }
        any = true;
    }
    if !any {
        return None;
    }
    parts(&points, &faces).or_else(|| {
        let mut m = Mesh::default();
        for (t, c) in faces {
            for i in t {
                let v = m.vertex(points[i].map(|x| x as f32));
                m.indices.push(v);
            }
            m.colors.push(c);
        }
        narrow::recover(&m)
    })
}

pub fn narrow_seams(mesh: &Mesh) -> Option<Vec<Part>> {
    narrow::recover(mesh)
}
