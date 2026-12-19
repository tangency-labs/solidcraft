use super::*;
use crate::bores::Circle;

// Two sides of a circular seam can sample different angles. Subdivide both
// sides in the same angular order using the existing rim vertices.
fn split(points: &[P], faces: &mut Vec<(T, Color)>, arcs: &[Circle]) -> Option<usize> {
    let edges = incidences(faces);
    let mut boundary = BTreeMap::<usize, Vec<usize>>::new();
    for (&(a, b), inc) in &edges {
        if inc.len() == 1 {
            boundary.entry(a).or_default().push(b);
            boundary.entry(b).or_default().push(a);
        }
    }
    if arcs.len().checked_mul(boundary.len())? > 4_000_000 {
        return None;
    }
    let mut splits = BTreeMap::new();
    for arc in arcs {
        let ring: HashSet<_> = boundary
            .keys()
            .copied()
            .filter(|&i| {
                let d = sub(points[i], arc.center);
                dot(d, arc.axis).abs() < 0.001 && (dot(d, d).sqrt() - arc.radius).abs() < 0.001
            })
            .collect();
        if ring.len() < 3 {
            continue;
        }
        let rim: Vec<_> = boundary
            .keys()
            .copied()
            .filter(|i| ring.contains(i) && boundary[i].iter().any(|j| ring.contains(j)))
            .collect();
        if rim.len().checked_mul(rim.len())? > 4_000_000 {
            return None;
        }
        for &lo in &rim {
            for &hi in &boundary[&lo] {
                if lo >= hi || !ring.contains(&hi) {
                    continue;
                }
                let (idx, forward) = edges[&(lo, hi)][0];
                if splits.contains_key(&idx) {
                    continue;
                }
                let (a, b) = if forward { (lo, hi) } else { (hi, lo) };
                let chord = sub(points[b], points[a]);
                let length2 = dot(chord, chord);
                if length2 > 0.25 * arc.radius * arc.radius {
                    continue;
                }
                let c = *faces[idx].0.iter().find(|&&i| i != a && i != b)?;
                let n = cross(chord, sub(points[c], points[a]));
                let mut interior = Vec::new();
                for &i in &rim {
                    if i == a || i == b || i == c {
                        continue;
                    }
                    let delta = sub(points[i], points[a]);
                    let t = dot(delta, chord) / length2;
                    if (0.00001..0.99999).contains(&t)
                        && dot(delta, delta) - length2 * t * t < 0.02 * length2
                    {
                        interior.push((t, i));
                    }
                }
                if interior.is_empty() {
                    continue;
                }
                interior.sort_by(|x, y| x.0.total_cmp(&y.0));
                let chain: Vec<_> = std::iter::once(a)
                    .chain(interior.into_iter().map(|x| x.1))
                    .chain(std::iter::once(b))
                    .collect();
                if chain.windows(2).all(|s| {
                    dot(
                        n,
                        cross(
                            sub(points[s[1]], points[s[0]]),
                            sub(points[c], points[s[0]]),
                        ),
                    ) > 0.
                }) {
                    splits.insert(idx, (c, chain));
                }
            }
        }
    }
    let count = splits.len();
    for (i, (c, chain)) in splits {
        let color = faces[i].1;
        let mut children = chain.windows(2).map(|p| ([p[0], p[1], c], color));
        faces[i] = children.next()?;
        faces.extend(children);
    }
    Some(count)
}

pub(super) fn recover(mesh: &Mesh, arcs: &[Circle]) -> Option<Vec<Part>> {
    if arcs.is_empty() {
        return None;
    }
    let mut remaining = MAX_STITCH_CANDIDATES;
    for eps in [0.001, 0.005] {
        let (points, mut faces) = weld(mesh, eps, 1e-8);
        stitch(&points, &mut faces, eps, &mut remaining)?;
        if split(&points, &mut faces, arcs)? == 0 {
            continue;
        }
        for _ in 1..4 {
            if split(&points, &mut faces, arcs)? == 0 {
                break;
            }
        }
        narrow::close_seams(&points, &mut faces, 0.005);
        stitch(&points, &mut faces, eps, &mut remaining)?;
        if let Some(result) = parts(&points, &faces) {
            return Some(result);
        }
    }
    None
}
