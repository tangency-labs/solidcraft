use super::Mesh;
use i_overlay::{core::fill_rule::FillRule, float::simplify::SimplifyShape};
use solidcore_kernel::math::det;
use std::collections::{BTreeMap, BTreeSet};

type Tri = [usize; 3];
type Edge = (usize, usize);
fn edge(a: usize, b: usize) -> Edge {
    (a.min(b), a.max(b))
}
fn sides(t: Tri) -> [Edge; 3] {
    [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
}
fn defects(faces: &[Tri]) -> Vec<Edge> {
    let mut edges = BTreeMap::new();
    for &t in faces {
        for (a, b) in sides(t) {
            let (count, orientation) = edges.entry(edge(a, b)).or_insert((0usize, 0i32));
            *count += 1;
            *orientation += if a < b { 1 } else { -1 };
        }
    }
    edges
        .into_iter()
        .filter(|(_, v)| *v != (2, 0))
        .map(|(k, _)| k)
        .collect()
}
fn root(parent: &mut [usize], mut i: usize) -> usize {
    while i != parent[i] {
        parent[i] = parent[parent[i]];
        i = parent[i];
    }
    i
}
fn xy(p: [f32; 3]) -> [f64; 2] {
    [p[0] as f64, p[1] as f64]
}
fn cross(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> f64 {
    (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])
}
fn contains(poly: &[usize], p: [f64; 2], mesh: &Mesh) -> bool {
    let mut inside = false;
    for (&a, &b) in poly.iter().zip(poly.iter().cycle().skip(1)) {
        let (a, b) = (xy(mesh.points[a]), xy(mesh.points[b]));
        if (a[1] > p[1]) != (b[1] > p[1])
            && p[0] < a[0] + (p[1] - a[1]) * (b[0] - a[0]) / (b[1] - a[1])
        {
            inside = !inside;
        }
    }
    inside
}
// Triangulate outer contours and their direct holes, keeping islands inside holes.
fn cap(mesh: &mut Mesh, contours: &[Vec<usize>]) -> Result<(), String> {
    let depth: Vec<_> = contours
        .iter()
        .enumerate()
        .map(|(i, c)| {
            contours
                .iter()
                .enumerate()
                .filter(|(j, other)| i != *j && contains(other, xy(mesh.points[c[0]]), mesh))
                .count()
        })
        .collect();
    for (i, c) in contours
        .iter()
        .enumerate()
        .filter(|(i, _)| depth[*i] % 2 == 0)
    {
        let mut ids = c.clone();
        let mut holes = Vec::new();
        for (j, h) in contours.iter().enumerate() {
            if depth[j] == depth[i] + 1 && contains(c, xy(mesh.points[h[0]]), mesh) {
                holes.push(ids.len());
                ids.extend(h);
            }
        }
        let coords: Vec<_> = ids.iter().flat_map(|&p| xy(mesh.points[p])).collect();
        for t in earcutr::earcut(&coords, &holes, 2)
            .map_err(|e| e.to_string())?
            .as_chunks::<3>()
            .0
        {
            let (a, b, c) = (ids[t[0]], ids[t[1]], ids[t[2]]);
            if cross(xy(mesh.points[a]), xy(mesh.points[b]), xy(mesh.points[c])) > 0. {
                mesh.triangle(a, b, c)
            } else {
                mesh.triangle(b, a, c)
            }
        }
    }
    Ok(())
}
// A tessellator may split one side of an edge at a midpoint and leave
// the opposite triangle unsplit. Reuse that vertex on the long side.
fn close_split_edges(mesh: &mut Mesh, faces: &[Tri], bad: &[Edge]) -> bool {
    let mut neighbors: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for &(a, b) in bad {
        neighbors.entry(a).or_default().push(b);
        neighbors.entry(b).or_default().push(a);
    }
    if neighbors.values().any(|v| v.len() != 2) {
        return false;
    }
    let mut splits = BTreeMap::new();
    for &(a, b) in bad {
        let start = mesh.points[a].map(f64::from);
        let end = mesh.points[b].map(f64::from);
        let v: [f64; 3] = std::array::from_fn(|i| end[i] - start[i]);
        let length2: f64 = v.iter().map(|x| x * x).sum();
        let mut previous = b;
        let mut current = a;
        let mut last_t = 0.;
        let mut chain = Vec::new();
        loop {
            let adjacent = &neighbors[&current];
            let next = if adjacent[0] == previous {
                adjacent[1]
            } else {
                adjacent[0]
            };
            if next == b {
                if !chain.is_empty() {
                    splits.insert((a, b), chain);
                }
                break;
            }
            let delta: [f64; 3] =
                std::array::from_fn(|i| f64::from(mesh.points[next][i]) - start[i]);
            let t = (0..3).map(|i| delta[i] * v[i]).sum::<f64>() / length2;
            if t <= last_t
                || t >= 1.
                || (0..3)
                    .map(|i| det::powi(delta[i] - t * v[i], 2))
                    .sum::<f64>()
                    > (0.002 * 0.002)
            {
                break;
            }
            chain.push(next);
            last_t = t;
            previous = current;
            current = next;
        }
    }
    let mut out = Vec::new();
    for &f in faces {
        let hits: Vec<_> = sides(f)
            .into_iter()
            .enumerate()
            .filter_map(|(i, (a, b))| splits.get(&edge(a, b)).map(|chain| (i, a, b, chain)))
            .collect();
        match hits.as_slice() {
            [] => out.push(f),
            &[(i, a, b, chain)] => {
                let c = f[(i + 2) % 3];
                let mut prev = a;
                for j in 0..chain.len() {
                    let next = chain[if a < b { j } else { chain.len() - 1 - j }];
                    out.push([prev, next, c]);
                    prev = next;
                }
                out.push([prev, b, c]);
            }
            _ => return false,
        }
    }
    if !defects(&out).is_empty() {
        return false;
    }
    mesh.indices = out.into_iter().flatten().collect();
    true
}
// Use a copy snapped to a 1-micron grid for topology checks. Mesh-only import stays unmodified.
pub fn prepare(source: &Mesh) -> Result<(Mesh, usize), String> {
    if source.indices.len() > 150000 {
        return Err("Solid conversion limit is 50000 triangles".into());
    }
    let mut mesh = welded(source);
    let faces: Vec<Tri> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [t[0], t[1], t[2]])
        .collect();
    let bad = defects(&faces);
    if faces.is_empty() {
        return Err("No triangles remain after solid-mode welding".into());
    }
    if bad.is_empty() || close_split_edges(&mut mesh, &faces, &bad) {
        return Ok((mesh, 0));
    }
    let mut low = f32::INFINITY;
    let mut high = f32::NEG_INFINITY;
    for &(a, b) in &bad {
        for i in [a, b] {
            low = low.min(mesh.points[i][2]);
            high = high.max(mesh.points[i][2]);
        }
    }
    if high - low <= 0. || high - low > 5. {
        return Err("Open edges are not confined to a shallow XY relief layer".into());
    }
    let mut above = Vec::new();
    let bad_edges: BTreeSet<_> = bad.iter().copied().collect();
    mesh.indices.clear();
    let mut parent: Vec<usize> = (0..mesh.points.len()).collect();
    for t in faces {
        let z = t.map(|i| mesh.points[i][2]);
        if z.iter().all(|&h| h == low) {
            continue;
        }
        if z.iter().all(|&h| h >= low) {
            let a = root(&mut parent, t[0]);
            for &i in &t[1..] {
                let b = root(&mut parent, i);
                parent[b] = a;
            }
            above.push(t);
        } else {
            mesh.indices.extend(t);
        }
    }
    let mut groups: BTreeMap<usize, Vec<Tri>> = BTreeMap::new();
    for t in above {
        groups.entry(root(&mut parent, t[0])).or_default().push(t);
    }
    let mut rebuilt = 0;
    for group in groups.into_values() {
        if !group.iter().any(|&t| {
            (t.iter().all(|&i| mesh.points[i][2] == high) && {
                let p = t.map(|i| xy(mesh.points[i]));
                cross(p[0], p[1], p[2]) < 0.
            }) || sides(t).iter().any(|&(a, b)| {
                bad_edges.contains(&edge(a, b))
                    && (mesh.points[a][2] > low || mesh.points[b][2] > low)
            })
        }) {
            mesh.indices.extend(group.into_iter().flatten());
            continue;
        }
        if group.iter().flatten().any(|&i| mesh.points[i][2] > high) {
            return Err("Open relief extends above its repair layer".into());
        }
        let mut projected = Vec::new();
        for t in group {
            if t.iter().all(|&i| mesh.points[i][2] == high) {
                let p = t.map(|i| xy(mesh.points[i]));
                if cross(p[0], p[1], p[2]) > 0. {
                    projected.push(p.to_vec());
                }
            }
        }
        let shapes = projected.simplify_shape(FillRule::NonZero);
        if shapes.is_empty() {
            return Err("Open relief has no horizontal top footprint".into());
        }
        for shape in shapes {
            let mut contours = Vec::new();
            for mut ring in shape {
                // Remove short numerical spurs and nearly collinear points (0.01 mm).
                let mut i = 0;
                while ring.len() > 3 && i < ring.len() {
                    let n = ring.len();
                    let (a, b, c) = (ring[(i + n - 1) % n], ring[i], ring[(i + 1) % n]);
                    let length = det::hypot(c[0] - a[0], c[1] - a[1]);
                    if det::hypot(b[0] - a[0], b[1] - a[1]) < 0.01
                        || ((b[0] - a[0]) * (b[0] - c[0]) + (b[1] - a[1]) * (b[1] - c[1]) <= 0.
                            && cross(a, b, c).abs() <= 0.01 * length)
                    {
                        ring.remove(i);
                        i = i.saturating_sub(1);
                    } else {
                        i += 1;
                    }
                }
                let top: Vec<_> = ring
                    .iter()
                    .map(|p| mesh.vertex([p[0] as f32, p[1] as f32, high]))
                    .collect();
                for (&a, &b) in top.iter().zip(top.iter().cycle().skip(1)) {
                    let [ax, ay, _] = mesh.points[a];
                    let [bx, by, _] = mesh.points[b];
                    let c = mesh.vertex([ax, ay, low]);
                    let d = mesh.vertex([bx, by, low]);
                    mesh.triangle(c, d, b);
                    mesh.triangle(c, b, a);
                }
                contours.push(top);
            }
            cap(&mut mesh, &contours)?;
        }
        rebuilt += 1;
    }
    let faces: Vec<Tri> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [t[0], t[1], t[2]])
        .collect();
    if rebuilt == 0 {
        return Err("No supported relief found at the open edges".into());
    }
    let mut adj: BTreeMap<usize, BTreeSet<usize>> = BTreeMap::new();
    for (a, b) in defects(&faces) {
        if mesh.points[a][2] != low || mesh.points[b][2] != low {
            return Err(format!(
                "Open relief away from the floor at {:?} {:?}",
                mesh.points[a], mesh.points[b]
            ));
        }
        adj.entry(a).or_default().insert(b);
        adj.entry(b).or_default().insert(a);
    }
    if adj.values().any(|v| v.len() != 2) {
        return Err("The relief floor contours branch or intersect".into());
    }
    let mut contours = Vec::new();
    while let Some((&start, _)) = adj.first_key_value() {
        let mut c = Vec::new();
        let mut current = start;
        loop {
            let neighbors = adj.remove(&current).ok_or("Incomplete floor contour")?;
            c.push(current);
            if let Some(&next) = neighbors.iter().find(|i| adj.contains_key(i)) {
                current = next
            } else {
                break;
            }
        }
        if c.len() < 3 {
            return Err("Degenerate floor contour".into());
        }
        contours.push(c);
    }
    cap(&mut mesh, &contours)?;
    let faces: Vec<Tri> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [t[0], t[1], t[2]])
        .collect();
    let remaining = defects(&faces);
    if !remaining.is_empty() {
        return Err(format!(
            "{} inconsistent edges after repair, first at {:?}",
            remaining.len(),
            mesh.points[remaining[0].0]
        ));
    }
    Ok((mesh, rebuilt))
}

fn welded(source: &Mesh) -> Mesh {
    let mut mesh = Mesh::default();
    let ids: Vec<_> = source
        .points
        .iter()
        .map(|p| mesh.vertex(p.map(|x| ((f64::from(x) * 1000.).round() / 1000.) as f32)))
        .collect();
    for (i, t) in source.indices.as_chunks::<3>().0.iter().enumerate() {
        let count = mesh.indices.len();
        mesh.triangle(ids[t[0]], ids[t[1]], ids[t[2]]);
        if count != mesh.indices.len() {
            mesh.colors.push(source.colors[i]);
        }
    }
    mesh
}

// A shared edge can belong to two touching parts. Only cross unambiguous,
// oppositely directed, two-face edges when identifying independent shells.
pub struct Part {
    pub mesh: Mesh,
    pub paint: super::attributes::Paint,
}
pub fn assembly(source: &Mesh) -> Option<Vec<Part>> {
    let mesh = welded(source);
    let faces: Vec<Tri> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [t[0], t[1], t[2]])
        .collect();
    let mut adjacency = BTreeMap::<Edge, Vec<(usize, bool)>>::new();
    for (i, &tri) in faces.iter().enumerate() {
        for (a, b) in sides(tri) {
            adjacency.entry(edge(a, b)).or_default().push((i, a < b));
        }
    }
    let mut parent: Vec<_> = (0..faces.len()).collect();
    for entries in adjacency.values() {
        if let &[(a, forward), (b, back)] = entries.as_slice()
            && forward != back
        {
            let x = root(&mut parent, a);
            let y = root(&mut parent, b);
            parent[x] = y;
        }
    }
    let mut groups = BTreeMap::<usize, Mesh>::new();
    for (i, t) in faces.into_iter().enumerate() {
        let group = groups.entry(root(&mut parent, i)).or_default();
        let [a, b, c] = t.map(|j| group.vertex(mesh.points[j]));
        group.triangle(a, b, c);
        group.colors.push(mesh.colors[i]);
    }
    if groups.len() < 2 {
        return None;
    }
    let mut parts = Vec::new();
    for mut group in groups.into_values() {
        let faces: Vec<Tri> = group
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| [t[0], t[1], t[2]])
            .collect();
        let paint = super::attributes::paint(&group);
        let bad = defects(&faces);
        if !bad.is_empty() && !close_split_edges(&mut group, &faces, &bad) {
            return None;
        }
        // An inward shell may define a cavity of another solid.
        let origin = group.points[0];
        let volume6: f64 = group
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let [a, b, c] = [t[0], t[1], t[2]].map(|j| {
                    std::array::from_fn::<_, 3, _>(|k| {
                        f64::from(group.points[j][k]) - f64::from(origin[k])
                    })
                });
                (0..3)
                    .map(|k| {
                        a[k] * (b[(k + 1) % 3] * c[(k + 2) % 3] - b[(k + 2) % 3] * c[(k + 1) % 3])
                    })
                    .sum::<f64>()
            })
            .sum();
        if volume6 <= 0. || group.indices.len() > 150000 {
            return None;
        }
        parts.push(Part { mesh: group, paint });
    }
    Some(parts)
}
