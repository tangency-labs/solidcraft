use crate::Mesh;
use std::collections::{BTreeMap, HashMap};

type Point = [f64; 3];
type Color = Option<[u8; 3]>;
type Tri = [usize; 3];

/// Triangulate exact planar trim rings in their widest coordinate projection.
/// The fill keeps the original 3D endpoints at shared edges. Accept it only
/// when its triangles cover the outer loop minus the holes to roundoff.
pub fn triangulate_trims(
    rings: Vec<Vec<Point>>,
    normal: Point,
) -> Option<(Vec<Point>, Vec<[u32; 3]>)> {
    use i_overlay::{core::fill_rule::FillRule, float::simplify::SimplifyShape};
    let origin = *rings.first()?.first()?;
    if rings
        .iter()
        .any(|r| r.len() < 3 || !r.iter().flatten().all(|n| n.is_finite()))
    {
        return None;
    }
    let drop = (0..3).max_by(|&a, &b| normal[a].abs().total_cmp(&normal[b].abs()))?;
    if !normal.iter().all(|n| n.is_finite()) || normal[drop] == 0. {
        return None;
    }
    let (u, v) = ((drop + 1) % 3, (drop + 2) % 3);
    if let Some(fill) = simple_trims(&rings, normal, drop) {
        return Some(fill);
    }
    // A trim can double back over a previous side. Triangulating a crossing
    // as a simple polygon can fill far outside the original boundary.
    // Split at intersections and triangulate the odd-winding regions.
    let contours: Vec<Vec<[f64; 2]>> = rings
        .iter()
        .map(|r| {
            r.iter()
                .map(|p| [p[u] - origin[u], p[v] - origin[v]])
                .collect()
        })
        .collect();
    let mut points = Vec::new();
    let mut triangles = Vec::new();
    for region in contours.simplify_shape(FillRule::EvenOdd) {
        let lift = |xy: [f64; 2]| {
            let mut p = origin;
            p[u] += xy[0];
            p[v] += xy[1];
            p[drop] -= (normal[u] * xy[0] + normal[v] * xy[1]) / normal[drop];
            p
        };
        let region: Vec<Vec<_>> = region
            .into_iter()
            .map(|ring| ring.into_iter().map(lift).collect())
            .collect();
        let (vertices, fill) = simple_trims(&region, normal, drop)?;
        let base = u32::try_from(points.len()).ok()?;
        points.extend(vertices);
        for [a, b, c] in fill {
            triangles.push([
                base.checked_add(a)?,
                base.checked_add(b)?,
                base.checked_add(c)?,
            ]);
        }
    }
    (!triangles.is_empty()).then_some((points, triangles))
}

fn simple_trims(
    rings: &[Vec<Point>],
    normal: Point,
    drop: usize,
) -> Option<(Vec<Point>, Vec<[u32; 3]>)> {
    let origin = *rings.first()?.first()?;
    let (u, v) = ((drop + 1) % 3, (drop + 2) % 3);
    let mut rings: Vec<_> = rings.iter().map(Vec::as_slice).collect();
    let xy = |p: Point| [p[u] - origin[u], p[v] - origin[v]];
    let twice_area = |ring: &[Point]| {
        ring.iter()
            .zip(ring.iter().cycle().skip(1))
            .map(|(&a, &b)| {
                let ([x, y], [s, t]) = (xy(a), xy(b));
                x * t - y * s
            })
            .sum::<f64>()
            .abs()
    };
    rings.sort_by(|a, b| twice_area(b).total_cmp(&twice_area(a)));
    let expected =
        twice_area(rings.first()?) - rings.iter().skip(1).map(|r| twice_area(r)).sum::<f64>();
    if !expected.is_finite() || expected <= 0. {
        return None;
    }
    let mut points = Vec::new();
    let mut holes = Vec::new();
    for ring in rings {
        if !points.is_empty() {
            holes.push(points.len());
        }
        points.extend_from_slice(ring);
    }
    let coords: Vec<_> = points.iter().flat_map(|&p| xy(p)).collect();
    let indices = earcutr::earcut(&coords, &holes, 2).ok()?;
    let mut triangles = Vec::with_capacity(indices.len() / 3);
    let mut covered = 0.;
    for t in indices.as_chunks::<3>().0 {
        let [a, b, c] = [*points.get(t[0])?, *points.get(t[1])?, *points.get(t[2])?];
        let n = cross(sub(b, a), sub(c, a));
        covered += n[drop].abs();
        let mut tri = [
            u32::try_from(t[0]).ok()?,
            u32::try_from(t[1]).ok()?,
            u32::try_from(t[2]).ok()?,
        ];
        if dot(n, normal) < 0. {
            tri.swap(1, 2);
        }
        triangles.push(tri);
    }
    (covered > 0. && (covered - expected).abs() <= expected * 1e-8 + 1e-9)
        .then_some((points, triangles))
}
fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|k| a[k] - b[k])
}
fn dot(a: Point, b: Point) -> f64 {
    (0..3).map(|k| a[k] * b[k]).sum()
}
fn cross(a: Point, b: Point) -> Point {
    std::array::from_fn(|k| a[(k + 1) % 3] * b[(k + 2) % 3] - a[(k + 2) % 3] * b[(k + 1) % 3])
}
fn sides(t: Tri) -> [(usize, usize); 3] {
    [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])]
}
type Loops = Vec<Vec<usize>>;

fn boundary(group: &[usize], faces: &[Tri], points: &[Point], normal: Point) -> Option<Loops> {
    let mut edges = HashMap::<(usize, usize), (usize, usize, u32)>::new();
    let mut area = 0.;
    let origin = points[faces[group[0]][0]];
    for &i in group {
        let t = faces[i];
        let [a, b, c] = t.map(|v| points[v]);
        area += dot(cross(sub(b, a), sub(c, a)), normal);
        for (a, b) in sides(t) {
            let e = edges.entry((a.min(b), a.max(b))).or_insert((a, b, 0));
            if e.2 == 1 && e.0 == a || e.2 >= 2 {
                return None;
            }
            e.2 += 1;
        }
    }
    let mut next = BTreeMap::new();
    for (a, b, count) in edges.into_values() {
        if count == 1 && next.insert(a, b).is_some() {
            return None;
        }
    }
    let mut outer = None;
    let mut holes = vec![];
    let mut total = 0.;
    while let Some((&start, _)) = next.first_key_value() {
        let mut v = start;
        let mut ring = vec![];
        let mut signed = 0.;
        loop {
            ring.push(v);
            let b = next.remove(&v)?;
            let side = sub(points[b], points[v]);
            if dot(side, side) < 0.0004 {
                return None;
            }
            signed += dot(
                cross(sub(points[v], origin), sub(points[b], origin)),
                normal,
            );
            v = b;
            if v == start {
                break;
            }
        }
        if ring.len() < 3 || signed.abs() < 1e-8 {
            return None;
        }
        total += signed;
        if signed > 0. {
            if outer.replace(ring).is_some() {
                return None;
            }
        } else {
            holes.push(ring);
        }
    }
    if (total - area).abs() > 1e-8 * area.max(1.) {
        return None;
    }
    let mut loops = vec![outer?];
    loops.extend(holes);
    Some(loops)
}

pub struct Sheet<T> {
    pub color: Color,
    pub geometry: T,
    pub faces: usize,
}
pub fn extract<T>(
    mesh: &Mesh,
    labels: &mut [usize],
    make: impl Fn(&[Point], &[Loops]) -> T,
) -> Vec<Sheet<T>> {
    let points: Vec<_> = mesh.points.iter().map(|p| p.map(f64::from)).collect();
    let faces: Vec<Tri> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [t[0], t[1], t[2]])
        .collect();
    let mut edges = Vec::with_capacity(faces.len() * 3);
    let mut adj = vec![[u32::MAX; 3]; faces.len()];
    let mut normals = Vec::with_capacity(faces.len());
    for (i, &t) in faces.iter().enumerate() {
        let [a, b, c] = t.map(|v| points[v]);
        let n = cross(sub(b, a), sub(c, a));
        let len = dot(n, n).sqrt();
        normals.push(if len > 1e-10 {
            n.map(|v| v / len)
        } else {
            [0.; 3]
        });
        for (side, (a, b)) in sides(t).into_iter().enumerate() {
            let key = ((a.min(b) as u64) << 32) | a.max(b) as u64;
            edges.push((key, (3 * i + side) as u32));
        }
    }
    edges.sort_unstable();
    for group in edges.chunk_by(|a, b| a.0 == b.0) {
        if let [(_, a), (_, b)] = group {
            adj[*a as usize / 3][*a as usize % 3] = b / 3;
            adj[*b as usize / 3][*b as usize % 3] = a / 3;
        }
    }
    drop(edges);
    let mut seen = vec![false; faces.len()];
    let mut patches = BTreeMap::<Color, Vec<Loops>>::new();
    for seed in 0..faces.len() {
        if seen[seed] || labels[seed] != 0 {
            continue;
        }
        let normal = normals[seed];
        let origin = points[faces[seed][0]];
        let color = mesh.colors[seed];
        let mut group = vec![seed];
        seen[seed] = true;
        let mut index = 0;
        while index < group.len() {
            let i = group[index];
            index += 1;
            for &other in &adj[i] {
                if other == u32::MAX {
                    continue;
                }
                let j = other as usize;
                if !seen[j]
                    && labels[j] == 0
                    && mesh.colors[j] == color
                    && dot(normals[j], normal) > 1. - 1e-12
                    && faces[j]
                        .iter()
                        .all(|&v| dot(sub(points[v], origin), normal).abs() < 1e-7)
                {
                    seen[j] = true;
                    group.push(j);
                }
            }
        }
        // A single facet carries no evidence of a shared machined plane.
        if group.len() < 3 {
            continue;
        }
        if let Some(loops) = boundary(&group, &faces, &points, normal) {
            patches.entry(color).or_default().push(loops);
            for i in group {
                labels[i] = usize::MAX;
            }
        }
    }
    let mut sheets = Vec::new();
    for (color, regions) in patches {
        // A STEP reader may sew coincident edges even between distinct open
        // shells. Batch only spatially separate patches into a single body.
        let mut iter = regions.into_iter();
        loop {
            let block: Vec<_> = iter.by_ref().take(64).collect();
            if block.is_empty() {
                break;
            }
            type SheetBatch = (Vec<Loops>, Vec<(Point, Point)>);
            let mut batches: Vec<SheetBatch> = Vec::new();
            for region in block {
                let mut low = [f64::INFINITY; 3];
                let mut high = [f64::NEG_INFINITY; 3];
                for &v in region.iter().flatten() {
                    for k in 0..3 {
                        low[k] = low[k].min(points[v][k]);
                        high[k] = high[k].max(points[v][k]);
                    }
                }
                let index = batches
                    .iter()
                    .position(|(_, boxes)| {
                        boxes.iter().all(|(a, b)| {
                            (0..3).any(|k| high[k] + 0.001 < a[k] || b[k] + 0.001 < low[k])
                        })
                    })
                    .unwrap_or(batches.len());
                if index == batches.len() {
                    batches.push((Vec::new(), Vec::new()))
                }
                batches[index].0.push(region);
                batches[index].1.push((low, high));
            }
            for (batch, _) in batches {
                sheets.push(Sheet {
                    color,
                    faces: batch.len(),
                    geometry: make(&points, &batch),
                });
            }
        }
    }
    sheets
}

pub fn faceted_solid(mesh: &Mesh) -> Option<DrawnPolygons> {
    // Keep fine seams on the mesh-conversion path. Sewing a STEP shell can
    // join nearby vertices where the input has sub-0.02 mm edges.
    let points: Vec<_> = mesh.points.iter().map(|p| p.map(f64::from)).collect();
    let mut patches = Vec::new();
    for tri in mesh.indices.as_chunks::<3>().0 {
        for i in 0..3 {
            let d = sub(points[tri[i]], points[tri[(i + 1) % 3]]);
            if dot(d, d) < 0.0004 {
                return None;
            }
        }
        patches.push(vec![tri.to_vec()]);
    }
    Some(DrawnPolygons {
        points,
        patches,
        closed: true,
    })
}

pub struct DrawnPolygons {
    pub points: Vec<Point>,
    pub patches: Vec<Loops>,
    pub closed: bool,
}

type Boundary = BTreeMap<(usize, usize), i32>;

// Orient every triangle alike and cancel internal edges. The remaining
// contours have the same winding field as the union of the triangles.
fn fill_boundary(mesh: &Mesh, group: &[usize], project: impl Fn(Point) -> [f64; 2]) -> Boundary {
    let mut balance = Boundary::new();
    for tri in group.as_chunks::<3>().0 {
        let mut tri = *tri;
        let [a, b, c] = tri.map(|i| project(mesh.points[i].map(f64::from)));
        let area = (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]);
        if area == 0. {
            continue;
        }
        if area < 0. {
            tri.swap(1, 2);
        }
        for (a, b) in sides(tri) {
            *balance.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }

    balance.retain(|_, count| *count != 0);
    balance
}

// Most drawings encode exactly the same boundary at stream precision. Compare
// directed edges independently of loop start, without intersecting thousands
// of coincident segments or charging them to the overlay budget.
fn outline_boundary(
    mesh: &Mesh,
    points: &[Point],
    rings: &Loops,
    forward: bool,
) -> Option<Boundary> {
    let vertex = |i: usize| {
        let key = Mesh::vertex_key(points.get(i)?.map(|x| x as f32));
        mesh.ids.get(&key).copied()
    };
    let mut outline = Boundary::new();
    for ring in rings {
        for (&i, &j) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            let (a, b) = (vertex(i)?, vertex(j)?);
            if a == b {
                return None;
            }
            let sign = if (a < b) == forward { 1 } else { -1 };
            if outline.insert((a.min(b), a.max(b)), sign).is_some() {
                return None;
            }
        }
    }
    Some(outline)
}

fn projected_fill(
    mesh: &Mesh,
    balance: Boundary,
    project: impl Fn(Point) -> [f64; 2],
    edge_limit: usize,
) -> Option<(Vec<Vec<[f64; 2]>>, usize)> {
    let mut next = BTreeMap::<usize, Vec<usize>>::new();
    let mut edges = 0;
    for ((a, b), count) in balance {
        edges += count.unsigned_abs() as usize;
        if edges > edge_limit {
            return None;
        }
        let (from, to) = if count > 0 { (a, b) } else { (b, a) };
        next.entry(from)
            .or_default()
            .extend(std::iter::repeat_n(to, count.unsigned_abs() as usize));
    }
    let mut contours = Vec::new();
    while let Some((&start, _)) = next.first_key_value() {
        let mut contour = Vec::new();
        let mut a = start;
        loop {
            contour.push(project(mesh.points[a].map(f64::from)));
            let outgoing = next.get_mut(&a)?;
            let b = outgoing.pop()?;
            if outgoing.is_empty() {
                next.remove(&a);
            }
            a = b;
            if a == start {
                break;
            }
        }
        contours.push(contour);
    }
    (!contours.is_empty()).then_some((contours, edges))
}

fn twice_area_2d(ring: &[[f64; 2]]) -> f64 {
    let Some(&[x, y]) = ring.first() else {
        return 0.;
    };
    ring.iter()
        .zip(ring.iter().cycle().skip(1))
        .map(|(&[a, b], &[c, d])| (a - x) * (d - y) - (b - y) * (c - x))
        .sum()
}

/// Recover polygon trim loops from ordered double-precision line records.
/// Only accept a complete set of faces. Each outline must close and account
/// for the plane and covered region of its own triangle draw call.
pub fn drawn_polygons(
    mesh: &Mesh,
    draw_ends: &[usize],
    polygon_edges: &[(usize, Vec<[Point; 2]>)],
) -> Option<DrawnPolygons> {
    use i_overlay::{
        core::{fill_rule::FillRule, overlay_rule::OverlayRule},
        float::single::SingleFloatOverlay,
    };
    if draw_ends.len() != polygon_edges.len() || draw_ends.is_empty() {
        return None;
    }
    // Bound the worst-case pairwise intersections of overlapping contours.
    // Over-budget drawings can still use the original triangle geometry.
    const MAX_OVERLAY_EDGES: usize = 2048;
    let mut overlay_budget = 8 * MAX_OVERLAY_EDGES * MAX_OVERLAY_EDGES;
    let mut ids = HashMap::new();
    let mut points = Vec::new();
    let mut patches = Vec::new();
    let mut topology = BTreeMap::<(usize, usize), (usize, i64)>::new();
    let mut start = 0;
    for (&end, (marked, edges)) in draw_ends.iter().zip(polygon_edges) {
        if end != *marked || end <= start {
            return None;
        }
        let group = mesh.indices.get(3 * start..3 * end)?;
        start = end;
        let origin = edges.first()?[0];
        let mut area = [0.; 3];
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        for t in group.as_chunks::<3>().0 {
            let [a, b, c] = [t[0], t[1], t[2]].map(|i| mesh.points[i].map(f64::from));
            let n = cross(sub(b, a), sub(c, a));
            for k in 0..3 {
                area[k] += n[k];
                lo[k] = lo[k].min(a[k]).min(b[k]).min(c[k]);
                hi[k] = hi[k].max(a[k]).max(b[k]).max(c[k]);
            }
        }
        let length = dot(area, area).sqrt();
        if !length.is_finite() || length <= 0. {
            return None;
        }
        let normal = area.map(|x| x / length);
        let eps = lo.into_iter().chain(hi).map(f64::abs).fold(1., f64::max)
            * f64::from(f32::EPSILON)
            * 4.;
        let in_plane = |p| (-eps..=eps).contains(&dot(sub(p, origin), normal));
        if group
            .iter()
            .any(|&i| !in_plane(mesh.points[i].map(f64::from)))
        {
            return None;
        }
        let mut rings = Vec::new();
        let mut ring = Vec::new();
        let mut last = None;
        let mut perimeter = 0.;
        let mut low = [f64::INFINITY; 3];
        let mut high = [f64::NEG_INFINITY; 3];
        for &[a, b] in edges {
            for k in 0..3 {
                low[k] = low[k].min(a[k]);
                high[k] = high[k].max(a[k]);
            }
            if !in_plane(a) {
                return None;
            }
            let mut index = |p: Point| {
                let key = p.map(|x| if x == 0. { 0 } else { x.to_bits() });
                *ids.entry(key).or_insert_with(|| {
                    points.push(p);
                    points.len() - 1
                })
            };
            let (i, j) = (index(a), index(b));
            if i == j || last.is_some_and(|v| v != i) {
                return None;
            }
            ring.push(i);
            let d = sub(b, a);
            perimeter += dot(d, d).sqrt();
            if ring.first() == Some(&j) {
                if ring.len() < 3 {
                    return None;
                }
                rings.push(std::mem::take(&mut ring));
                last = None;
            } else {
                last = Some(j);
            }
        }
        if !ring.is_empty()
            || rings.is_empty()
            || (0..3).any(|k| (lo[k] - low[k]).abs() > eps || (hi[k] - high[k]).abs() > eps)
        {
            return None;
        }
        let signed = |r: &Vec<usize>| {
            r.iter()
                .zip(r.iter().cycle().skip(1))
                .map(|(&a, &b)| {
                    dot(
                        cross(sub(points[a], origin), sub(points[b], origin)),
                        normal,
                    )
                })
                .sum::<f64>()
        };
        rings.sort_by(|a, b| signed(b).abs().total_cmp(&signed(a).abs()));
        if signed(rings.first()?) < 0. {
            for ring in &mut rings {
                ring.reverse();
            }
        }
        if rings.iter().skip(1).any(|r| signed(r) >= 0.)
            || (rings.iter().map(signed).sum::<f64>() - length).abs() > eps * perimeter
        {
            return None;
        }
        let drop = (0..3).max_by(|&a, &b| normal[a].abs().total_cmp(&normal[b].abs()))?;
        let (u, v) = ((drop + 1) % 3, (drop + 2) % 3);
        let project = |p: Point| [p[u] - origin[u], p[v] - origin[v]];
        let boundary = fill_boundary(mesh, group, project);
        if outline_boundary(mesh, &points, &rings, normal[drop] > 0.).as_ref() != Some(&boundary) {
            let (fill, fill_edges) = projected_fill(
                mesh,
                boundary,
                project,
                MAX_OVERLAY_EDGES.checked_sub(edges.len())?,
            )?;
            let outline: Vec<Vec<_>> = rings
                .iter()
                .map(|ring| ring.iter().map(|&i| project(points[i])).collect())
                .collect();
            let overlay_edges = fill_edges + edges.len();
            overlay_budget = overlay_budget.checked_sub(overlay_edges * overlay_edges)?;
            let difference = fill.overlay_as::<i64>(&outline, OverlayRule::Xor, FillRule::NonZero);
            let twice_difference: f64 = difference
                .iter()
                .map(|shape| {
                    shape
                        .iter()
                        .map(|ring| twice_area_2d(ring))
                        .sum::<f64>()
                        .abs()
                })
                .sum();
            // Use the same f32 rounding allowance along each retained axis.
            // The offset along the dropped axis cannot change the footprint.
            let axis_eps =
                |k: usize| lo[k].abs().max(hi[k].abs()).max(1.) * f64::from(f32::EPSILON) * 4.;
            let (eps_u, eps_v) = (axis_eps(u), axis_eps(v));
            let tolerance: f64 = edges
                .iter()
                .map(|&[a, b]| (a[v] - b[v]).abs() * eps_u + (a[u] - b[u]).abs() * eps_v)
                .sum();
            if twice_difference > tolerance {
                return None;
            }
        }
        for r in &rings {
            for (&a, &b) in r.iter().zip(r.iter().cycle().skip(1)) {
                let e = topology.entry((a.min(b), a.max(b))).or_default();
                e.0 += 1;
                e.1 += if a < b { 1 } else { -1 };
            }
        }
        patches.push(rings);
    }
    if start != mesh.indices.len() / 3 {
        return None;
    }
    let closed = topology.values().all(|&(n, s)| n == 2 && s == 0);
    Some(DrawnPolygons {
        points,
        patches,
        closed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn triangle(mesh: &mut Mesh, points: [Point; 3]) {
        let [a, b, c] = points.map(|p| mesh.vertex(p.map(|x| x as f32)));
        mesh.triangle(a, b, c);
    }

    fn quad(mesh: &mut Mesh, [a, b, c, d]: [Point; 4]) {
        triangle(mesh, [a, b, c]);
        triangle(mesh, [a, c, d]);
    }

    fn draw(mesh: &Mesh, rings: &[&[Point]]) -> Option<DrawnPolygons> {
        let edges = rings
            .iter()
            .flat_map(|ring| ring.iter().zip(ring.iter().cycle().skip(1)))
            .map(|(&a, &b)| [a, b])
            .collect();
        let end = mesh.indices.len() / 3;
        drawn_polygons(mesh, &[end], &[(end, edges)])
    }

    #[test]
    fn verifies_a_long_matching_outline_without_a_quadratic_overlay() {
        let mut mesh = Mesh::default();
        let at = |i: i32, y| [f64::from(i), y, 0.];
        for i in 0..1439 {
            quad(
                &mut mesh,
                [at(i, 0.), at(i, 1.), at(i + 1, 1.), at(i + 1, 0.)],
            );
        }
        let mut ring: Vec<_> = (0..=1439)
            .map(|i| at(i, 0.))
            .chain((0..=1439).rev().map(|i| at(i, 1.)))
            .collect();
        ring.rotate_left(300);
        assert!(draw(&mesh, &[&ring]).is_some());
        ring[0][1] = 0.5;
        assert!(draw(&mesh, &[&ring]).is_none());
    }

    #[test]
    fn rejects_a_folded_fill_inside_a_planar_outline() {
        let outline = [[0., 0., 0.], [4., 0., 4.], [4., 4., 4.], [0., 4., 0.]];
        let mut mesh = Mesh::default();
        for (&a, &b) in outline.iter().zip(outline.iter().cycle().skip(1)) {
            triangle(&mut mesh, [a, b, [2., 2., 3.]]);
        }
        assert!(draw(&mesh, &[&outline]).is_none());
    }

    #[test]
    fn rejects_a_different_outline_with_the_same_area_and_bounds() {
        for z in [0., 100_000_000.] {
            let rect = |x, y| [[x, 0., z], [y, 0., z], [y, 4., z], [x, 4., z]];
            let mut mesh = Mesh::default();
            quad(&mut mesh, rect(0., 1.));
            quad(&mut mesh, rect(3., 4.));
            let diamond = [[0., 2., z], [2., 0., z], [4., 2., z], [2., 4., z]];
            assert!(draw(&mesh, &[&diamond]).is_none());
        }
    }

    #[test]
    fn accepts_the_same_holed_region_with_split_edges_and_rounding() {
        // Double-precision outline coordinates round on the triangle path.
        let point = |x, y| [12500.0002 + x, y, 0.];
        let rect = |l, b, r, t| [point(l, b), point(r, b), point(r, t), point(l, t)];
        let mut mesh = Mesh::default();
        for r in [
            rect(0., 0., 1., 4.),
            rect(3., 0., 4., 4.),
            rect(1., 0., 3., 1.),
            rect(1., 3., 3., 4.),
        ] {
            quad(&mut mesh, r);
        }
        let outline = rect(0., 0., 4., 4.);
        let mut hole = rect(1., 1., 3., 3.);
        hole.reverse();
        let face = draw(&mesh, &[&outline, &hole]).unwrap();
        assert_eq!(face.patches[0].len(), 2);
        assert!(!face.closed);
    }
}
