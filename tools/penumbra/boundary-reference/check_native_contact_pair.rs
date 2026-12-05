//! Native predicate reference for two exact, closed, bonded triangle shells.
//! Each raw input is little-endian 9xf32 per triangle. The caller has
//! independently certified the last N triangles as the common CAD patch,
//! and has validated that the input shells are oriented outward.
use solidcraft_kernel_api::Vec3;
use solidcraft_render::optical_boundary::{forbidden_contact, origin_crossing};
use std::collections::{BTreeMap, BTreeSet};

type Key = [u32; 3];
type Face = [Key; 3];

struct Body {
    keys: Vec<Face>,
    points: Vec<[Vec3; 3]>,
    bounds: Vec<[[f64; 2]; 3]>,
}

fn xyz(p: Key) -> [f64; 3] {
    p.map(|v| f64::from(f32::from_bits(v)))
}

fn load(path: &str) -> Body {
    let raw = std::fs::read(path).expect("read shell");
    assert!(raw.len() % 36 == 0 && !raw.is_empty() && raw.len() / 36 <= 20_000);
    let keys = raw
        .chunks_exact(36)
        .map(|r| {
            std::array::from_fn(|i| {
                std::array::from_fn(|j| {
                    let k = (i * 3 + j) * 4;
                    let x = f32::from_le_bytes(r[k..k + 4].try_into().unwrap());
                    assert!(x.is_finite() && x.abs() <= 1e6);
                    if x == 0.0 { 0 } else { x.to_bits() }
                })
            })
        })
        .collect::<Vec<Face>>();
    let points = keys
        .iter()
        .map(|t| {
            t.map(|p| {
                let [x, y, z] = xyz(p);
                Vec3::new(x, y, z)
            })
        })
        .collect();
    let bounds = keys
        .iter()
        .map(|f| {
            std::array::from_fn(|a| {
                let [x, y, z] = f.map(|v| xyz(v)[a]);
                [x.min(y).min(z), x.max(y).max(z)]
            })
        })
        .collect();
    Body {
        keys,
        points,
        bounds,
    }
}

fn edge(a: Key, b: Key) -> [Key; 2] {
    if a < b { [a, b] } else { [b, a] }
}
const E: [(usize, usize); 3] = [(0, 1), (1, 2), (2, 0)];

fn check_shell(body: &Body) -> BTreeMap<[Key; 2], (usize, usize)> {
    let mut directed = BTreeMap::new();
    for (i, t) in body.keys.iter().enumerate() {
        let [a, b, c] = t.map(xyz);
        let x = std::array::from_fn::<_, 3, _>(|j| b[j] - a[j]);
        let y = std::array::from_fn::<_, 3, _>(|j| c[j] - a[j]);
        assert!(
            (0..3).any(|j| x[(j + 1) % 3] * y[(j + 2) % 3] != x[(j + 2) % 3] * y[(j + 1) % 3]),
            "degenerate triangle"
        );
        for (u, v) in E {
            assert!(
                directed.insert([t[u], t[v]], i).is_none(),
                "non-manifold directed edge"
            );
        }
    }
    let undirected = directed
        .iter()
        .filter(|(k, _)| k[0] < k[1])
        .map(|(k, i)| {
            let j = directed.get(&[k[1], k[0]]).expect("open shell");
            (*k, (*i, *j))
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(undirected.len() * 2, directed.len(), "open shell");
    undirected
}

fn probe_unshared_components(
    subject: &Body,
    other: &Body,
    patch_start: usize,
    shell_edges: &BTreeMap<[Key; 2], (usize, usize)>,
    shared: &BTreeSet<Key>,
) -> usize {
    let mut adj = vec![Vec::<usize>::new(); patch_start];
    for &(a, b) in shell_edges.values() {
        if a < patch_start && b < patch_start {
            adj[a].push(b);
            adj[b].push(a);
        }
    }
    let mut seen = vec![false; patch_start];
    let mut probes = 0;
    for i in 0..patch_start {
        if seen[i] {
            continue;
        }
        let mut todo = vec![i];
        let mut point = None;
        while let Some(k) = todo.pop() {
            if std::mem::replace(&mut seen[k], true) {
                continue;
            }
            if point.is_none() {
                point = subject.keys[k].into_iter().find(|p| !shared.contains(p));
            }
            todo.extend(&adj[k]);
        }
        let [x, y, z] = xyz(point.expect("no exterior test point"));
        let origin = Vec3::new(x, y, z);
        let sum: i64 = other
            .points
            .iter()
            .map(|t| i64::from(origin_crossing(*t, origin).expect("ambiguous component witness")))
            .sum();
        assert_eq!(
            sum, 0,
            "a noncontact shell component is inside the other body"
        );
        probes += 1;
    }
    probes
}

fn check_pair(a: &Body, b: &Body, n: usize) -> (usize, usize, usize) {
    assert!(n > 0 && n < a.keys.len() && n < b.keys.len());
    assert!(a.keys.len() * b.keys.len() <= 10_000_000);
    let a0 = a.keys.len() - n;
    let b0 = b.keys.len() - n;
    let ad = check_shell(a);
    let bd = check_shell(b);
    let mut patch = BTreeSet::<Face>::new();
    let mut vertices = BTreeSet::new();
    let mut edges = BTreeSet::new();
    for (left, right) in a.keys[a0..].iter().zip(&b.keys[b0..]) {
        let mut reversed = *right;
        reversed.reverse();
        assert!(
            (0..3).any(|k| left
                .iter()
                .enumerate()
                .all(|(i, x)| *x == reversed[(i + k) % 3])),
            "not an oppositely oriented shared facet"
        );
        let mut key = *left;
        key.sort();
        assert!(patch.insert(key), "duplicate shared facet");
        vertices.extend(left);
        edges.extend(E.map(|(i, j)| edge(left[i], left[j])));
    }
    let mut probes = 0;
    let mut seam = 0;
    for ai in 0..a.keys.len() {
        for bi in 0..b.keys.len() {
            let l = a.bounds[ai];
            let r = b.bounds[bi];
            if (0..3).any(|k| l[k][1] < r[k][0] || r[k][1] < l[k][0]) {
                continue;
            }
            probes += 1;
            let f = a.keys[ai];
            let g = b.keys[bi];
            let common = f
                .iter()
                .filter(|p| g.contains(p))
                .copied()
                .collect::<Vec<_>>();
            if common.len() == 3 && ai >= a0 && bi >= b0 && ai - a0 == bi - b0 {
                seam += 1;
                continue;
            }
            let allow = match common.as_slice() {
                [p] => vertices.contains(p),
                [u, v] => edges.contains(&edge(*u, *v)),
                _ => false,
            };
            assert!(
                !forbidden_contact(a.points[ai], b.points[bi], allow),
                "unauthorized contact or crossing at triangle slots {ai}/{bi}"
            );
        }
    }
    assert_eq!(seam, n);
    let exterior = probe_unshared_components(a, b, a0, &ad, &vertices)
        + probe_unshared_components(b, a, b0, &bd, &vertices);
    (probes, seam, exterior)
}

fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    assert_eq!(args.len(), 3);
    let (a, b) = (load(&args[0]), load(&args[1]));
    let (checks, paired, exterior) = check_pair(&a, &b, args[2].parse().unwrap());
    println!(
        r#"{{"candidate_pairs":{checks},"paired_facets":{paired},"exterior_components":{exterior}}}"#
    );
}
