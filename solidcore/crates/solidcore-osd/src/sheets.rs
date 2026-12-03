use crate::Mesh;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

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

pub struct Sheet {
    pub color: Color,
    pub step: String,
    pub faces: usize,
}
pub fn extract(mesh: &Mesh, labels: &mut [usize]) -> Vec<Sheet> {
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
                    step: write_step(&points, &batch),
                });
            }
        }
    }
    sheets
}

fn write_step(points: &[Point], patches: &[Loops]) -> String {
    step_model(points, patches, false, false)
}

pub fn faceted_solid(mesh: &Mesh) -> Option<String> {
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
    Some(step_model(&points, &patches, true, false))
}

pub struct DrawnPolygons {
    points: Vec<Point>,
    patches: Vec<Loops>,
    pub closed: bool,
}

impl DrawnPolygons {
    pub fn to_step(&self, preserve_short_edges: bool) -> String {
        step_model(
            &self.points,
            &self.patches,
            self.closed,
            preserve_short_edges,
        )
    }
}

/// Recover polygon trim loops from ordered double-precision line records.
/// Only accept a complete set of faces. Each outline must close and account
/// for the plane, extents and signed area of its own triangle draw call.
pub fn drawn_polygons(mesh: &Mesh, attrs: &crate::attributes::Attributes) -> Option<DrawnPolygons> {
    if attrs.draw_ends.len() != attrs.polygon_edges.len() || attrs.draw_ends.is_empty() {
        return None;
    }
    let mut ids = HashMap::new();
    let mut points = Vec::new();
    let mut patches = Vec::new();
    let mut topology = BTreeMap::<(usize, usize), (usize, i64)>::new();
    let mut start = 0;
    for (&end, (marked, edges)) in attrs.draw_ends.iter().zip(&attrs.polygon_edges) {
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
            if dot(sub(a, origin), normal).abs() > eps {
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

fn step_model(points: &[Point], patches: &[Loops], closed: bool, precise_trims: bool) -> String {
    let mut text = String::from(
        "ISO-10303-21;\nHEADER;\nFILE_DESCRIPTION(('Planar OSD surfaces'),'2;1');\nFILE_NAME('','',(''),(''),'OSD Importer','','');\nFILE_SCHEMA(('AUTOMOTIVE_DESIGN'));\nENDSEC;\nDATA;\n#1=(LENGTH_UNIT()NAMED_UNIT(*)SI_UNIT(.MILLI.,.METRE.));\n#2=(NAMED_UNIT(*)PLANE_ANGLE_UNIT()SI_UNIT($,.RADIAN.));\n#3=(NAMED_UNIT(*)SI_UNIT($,.STERADIAN.)SOLID_ANGLE_UNIT());\n",
    );
    // The verified segment endpoints are f64. The default 0.001 mm STEP
    // uncertainty can remove short sides and open an otherwise closed shell.
    let mut id = if precise_trims {
        text.push_str("#5=UNCERTAINTY_MEASURE_WITH_UNIT(LENGTH_MEASURE(1.E-7),#1,'distance_accuracy_value','');\n");
        text.push_str("#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT((#5))GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3))REPRESENTATION_CONTEXT('',''));\n");
        6usize
    } else {
        text.push_str("#4=(GEOMETRIC_REPRESENTATION_CONTEXT(3)GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2,#3))REPRESENTATION_CONTEXT('',''));\n");
        5usize
    };
    let mut vertices = HashMap::new();
    let mut shells = Vec::new();
    for patch in patches {
        let mut bounds = Vec::new();
        for (k, ring) in patch.iter().enumerate() {
            let mut refs = Vec::new();
            for &v in ring {
                let tag = *vertices.entry(v).or_insert_with(|| {
                    let [x, y, z] = points[v];
                    let tag = id;
                    id += 1;
                    let _ = writeln!(text, "#{tag}=CARTESIAN_POINT('',({x:?},{y:?},{z:?}));");
                    tag
                });
                refs.push(format!("#{tag}"));
            }
            let _ = writeln!(text, "#{id}=POLY_LOOP('',({}));", refs.join(","));
            id += 1;
            let bound = if k == 0 {
                "FACE_OUTER_BOUND"
            } else {
                "FACE_BOUND"
            };
            let _ = writeln!(text, "#{id}={bound}('',#{},.T.);", id - 1);
            bounds.push(format!("#{id}"));
            id += 1;
        }
        let _ = writeln!(text, "#{id}=FACE('',({}));", bounds.join(","));
        id += 1;
        if closed {
            shells.push(format!("#{}", id - 1));
            continue;
        }
        let _ = writeln!(text, "#{id}=OPEN_SHELL('',(#{}));", id - 1);
        shells.push(format!("#{id}"));
        id += 1;
    }
    if closed {
        let _ = writeln!(text, "#{id}=CLOSED_SHELL('',({}));", shells.join(","));
        id += 1;
        let _ = writeln!(text, "#{id}=FACETED_BREP('Body',#{});", id - 1);
        id += 1;
        let _ = writeln!(
            text,
            "#{id}=FACETED_BREP_SHAPE_REPRESENTATION('',(#{}),#4);\nENDSEC;\nEND-ISO-10303-21;",
            id - 1
        );
        return text;
    }
    let _ = writeln!(
        text,
        "#{id}=SHELL_BASED_SURFACE_MODEL('Sheet',({}));",
        shells.join(",")
    );
    id += 1;
    let _ = writeln!(
        text,
        "#{id}=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#{}),#4);\nENDSEC;\nEND-ISO-10303-21;",
        id - 1
    );
    text
}
