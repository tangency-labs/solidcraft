use super::*;

// Distance to an original boundary segment. Its tolerance tube is convex:
// when all three corners lie inside, the whole new facet lies inside it.
fn offset2(p: P, a: P, b: P) -> f64 {
    let v = sub(b, a);
    let d = sub(p, a);
    let len = dot(v, v);
    if len == 0. {
        return dot(d, d);
    }
    let t = (dot(d, v) / len).clamp(0., 1.);
    let off = std::array::from_fn(|k| d[k] - v[k] * t);
    dot(off, off)
}

pub(super) fn close_seams(points: &[P], faces: &mut Vec<(T, Color)>, tol: f64) {
    let edges = incidences(faces);
    let mut next = BTreeMap::<usize, Vec<(usize, Color)>>::new();
    for (&(a, b), inc) in &edges {
        if let &[(i, fwd)] = inc.as_slice() {
            let (a, b) = if fwd { (b, a) } else { (a, b) };
            next.entry(a).or_default().push((b, faces[i].1));
        }
    }
    let mut visited = HashSet::new();
    for &seed in next.keys() {
        if visited.contains(&seed) {
            continue;
        }
        let mut ring = Vec::new();
        let mut v = seed;
        let color = next[&seed][0].1;
        while let Some(&[(b, c)]) = next.get(&v).map(Vec::as_slice) {
            if c != color || !visited.insert(v) || ring.len() > 128 {
                break;
            }
            ring.push(v);
            v = b;
            if v == seed {
                break;
            }
        }
        if v != seed || ring.len() < 3 || ring.len() > 128 {
            continue;
        }
        let original: Vec<_> = ring
            .iter()
            .enumerate()
            .map(|(i, &a)| (a, ring[(i + 1) % ring.len()]))
            .collect();
        let mut extra = Vec::new();
        while ring.len() >= 3 {
            let n = ring.len();
            let mut best = None;
            let mut error = tol * tol;
            for k in 0..n {
                let t = [ring[(k + n - 1) % n], ring[k], ring[(k + 1) % n]];
                if n > 3 && edges.contains_key(&edge(t[0], t[2])) {
                    continue;
                }
                let [a, b, c] = t.map(|i| points[i]);
                let area = cross(sub(b, a), sub(c, a));
                if dot(area, area) < 1e-16 {
                    continue;
                }
                // The diagonal is new. Require a source segment that supports the ear.
                for &(u, v) in &original {
                    if !t.contains(&u) || !t.contains(&v) {
                        continue;
                    }
                    let Some(&w) = t.iter().find(|&&x| x != u && x != v) else {
                        continue;
                    };
                    let d = offset2(points[w], points[u], points[v]);
                    if d < error {
                        error = d;
                        best = Some((k, t));
                    }
                }
            }
            let Some((k, t)) = best else { break };
            extra.push((t, color));
            ring.remove(k);
        }
        if ring.len() == 2 {
            faces.extend(extra)
        }
    }
}

pub(super) fn recover(mesh: &Mesh) -> Option<Vec<Part>> {
    let mut remaining = MAX_STITCH_CANDIDATES;
    for eps in [0.001, 0.005, 0.0001] {
        let (p, mut f) = weld(mesh, eps, 1e-8);
        close_seams(&p, &mut f, 0.005);
        stitch(&p, &mut f, eps, &mut remaining)?;
        close_seams(&p, &mut f, 0.005);
        if let Some(result) = parts(&p, &f) {
            return Some(result);
        }
    }
    None
}
