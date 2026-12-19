use crate::Mesh;
use cad_geom::det;
use std::collections::BTreeMap;
type Color = [u8; 3];
type Key = [i64; 3];
pub fn key(p: [f64; 3]) -> Key {
    p.map(|x| (x * 1000.).round() as i64)
}
pub fn edge(a: Key, b: Key) -> (Key, Key) {
    (a.min(b), a.max(b))
}
pub fn unit(v: [f64; 3]) -> Option<[f32; 3]> {
    let len = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    (len.is_finite() && len > 1e-10).then(|| v.map(|x| (x / len) as f32))
}

#[derive(Default)]
pub struct Paint {
    pub base: Option<Color>,
    pub faces: Vec<([f64; 3], Color)>,
}
pub fn paint(mesh: &Mesh) -> Paint {
    let mut area = BTreeMap::<Option<Color>, f64>::new();
    for (tri, &color) in mesh.indices.as_chunks::<3>().0.iter().zip(&mesh.colors) {
        let [a, b, c] = [tri[0], tri[1], tri[2]].map(|i| mesh.points[i].map(f64::from));
        let v = std::array::from_fn::<_, 3, _>(|k| b[k] - a[k]);
        let w = std::array::from_fn::<_, 3, _>(|k| c[k] - a[k]);
        let twice_area = (0..3)
            .map(|k| det::powi(v[k] * w[(k + 1) % 3] - v[(k + 1) % 3] * w[k], 2))
            .sum::<f64>()
            .sqrt();
        *area.entry(color).or_default() += twice_area;
    }
    let base = if area.contains_key(&None) {
        None
    } else {
        area.into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .and_then(|x| x.0)
    };
    let mut faces = Vec::new();
    for (t, &color) in mesh.indices.as_chunks::<3>().0.iter().zip(&mesh.colors) {
        if let Some(rgb) = color.filter(|_| color != base) {
            faces.push((
                std::array::from_fn(|k| {
                    t.iter().map(|&j| f64::from(mesh.points[j][k])).sum::<f64>() / 3.
                }),
                rgb,
            ));
        }
    }
    Paint { base, faces }
}
pub fn unit_axis(v: [f64; 3]) -> [f64; 3] {
    let len = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    v.map(|x| x / len)
}
pub fn matching_plane_triangles(
    mesh: &Mesh,
    start: usize,
    origin: [f64; 3],
    n: [f64; 3],
    mut on_triangle: impl FnMut(usize, [f32; 3]),
) {
    let length = n.iter().map(|x| x * x).sum::<f64>().sqrt();
    if (length - 1.).abs() > 1e-5 {
        return;
    }
    let n = n.map(|x| x / length);
    // A plane record follows a draw group. Require agreement with both the
    // vertex positions and winding before using it as a shading fallback.
    for (i, t) in mesh.indices[start..].as_chunks::<3>().0.iter().enumerate() {
        let p = [t[0], t[1], t[2]].map(|j| mesh.points[j].map(f64::from));
        if !p
            .iter()
            .all(|q| (0..3).map(|k| (q[k] - origin[k]) * n[k]).sum::<f64>().abs() <= 0.002)
        {
            continue;
        }
        let [a, b, c] = p;
        let u = std::array::from_fn::<_, 3, _>(|k| b[k] - a[k]);
        let v = std::array::from_fn::<_, 3, _>(|k| c[k] - a[k]);
        let cross = std::array::from_fn(|k| {
            u[(k + 1) % 3] * v[(k + 2) % 3] - v[(k + 1) % 3] * u[(k + 2) % 3]
        });
        if !unit(cross)
            .is_some_and(|f| (0..3).map(|k| f64::from(f[k]) * n[k]).sum::<f64>() > 0.99999)
        {
            continue;
        }
        on_triangle(i, n.map(|x| x as f32));
    }
}
