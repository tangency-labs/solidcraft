//! Narrow five-plane optical prism certification in camera-relative millimetres.
pub type V3 = [f64; 3];
fn sub(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] - b[i])
}
fn add(a: V3, b: V3) -> V3 {
    std::array::from_fn(|i| a[i] + b[i])
}
fn scale(a: V3, s: f64) -> V3 {
    a.map(|x| x * s)
}
fn dot(a: V3, b: V3) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| x * y).sum()
}
fn cross(a: V3, b: V3) -> V3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}
fn unit(v: V3) -> Option<V3> {
    let l = dot(v, v).sqrt();
    (l.is_finite() && l > 1e-10).then(|| scale(v, 1. / l))
}

#[derive(Clone, Copy, Debug)]
struct Plane {
    outward: V3,
    offset: f64,
}
#[derive(Clone, Copy, Debug)]
pub struct Prism {
    planes: [Plane; 5],
}
/// Input is an ordered triangular CAD cross-section and a non-coplanar
/// extrusion. For general convex solid support, authoritatively match these
/// planes to the real closed B-rep before admitting transport.
impl Prism {
    pub fn from_extrusion(triangle: [V3; 3], sweep: V3) -> Option<Self> {
        if triangle
            .iter()
            .flatten()
            .chain(&sweep)
            .any(|x| !x.is_finite() || x.abs() > 1e6)
        {
            return None;
        }
        let n = unit(cross(
            sub(triangle[1], triangle[0]),
            sub(triangle[2], triangle[0]),
        ))?;
        if dot(n, sweep).abs() < 0.25 {
            return None;
        }
        let centroid = scale(add(add(triangle[0], triangle[1]), triangle[2]), 1. / 3.);
        let middle = add(centroid, scale(sweep, 0.5));
        let plane = |p: V3, n: V3| {
            let n = if dot(n, sub(middle, p)) > 0. {
                scale(n, -1.)
            } else {
                n
            };
            Plane {
                outward: n,
                offset: dot(n, p),
            }
        };
        let face = |i: usize, j: usize| {
            unit(cross(sub(triangle[j], triangle[i]), sweep)).map(|n| plane(triangle[i], n))
        };
        Some(Self {
            planes: [
                plane(triangle[0], n),
                plane(add(triangle[0], sweep), n),
                face(0, 1)?,
                face(1, 2)?,
                face(2, 0)?,
            ],
        })
    }
    pub(super) fn gpu_planes(&self, eye: [f32; 3]) -> Option<[[f32; 4]; 5]> {
        // Keep the eye away from the surface so the primary starts in vacuum.
        let eye = eye.map(f64::from);
        if self.planes.iter().all(|p| dot(eye, p.outward) <= p.offset + 1e-4) {
            return None;
        }
        Some(self.planes.map(|p| [p.outward[0] as f32, p.outward[1] as f32,
            p.outward[2] as f32, p.offset as f32]))
    }
}

/// Conservative mesh admission: eight outward triangles, six exact welded
/// positions, reciprocal manifold edges, five supporting planes, and matching
/// translated triangular caps. A visually similar wedge is not enough.
pub fn certify_prism_triangles(triangles: &[[V3; 3]]) -> Option<Prism> {
    if triangles.len() != 8 {
        return None;
    }
    let mut vertices: Vec<V3> = Vec::new();
    let mut faces = [[0usize; 3]; 8];
    let mut edges = [[0u8; 6]; 6];
    for (f, tri) in faces.iter_mut().zip(triangles) {
        for (i, p) in f.iter_mut().zip(tri) {
            if p.iter().any(|v| !v.is_finite() || v.abs() > 1e6) {
                return None;
            }
            *i = if let Some(index) = vertices.iter().position(|v| v == p) {
                index
            } else {
                if vertices.len() == 6 {
                    return None;
                }
                vertices.push(*p);
                vertices.len() - 1
            };
        }
        let [a, b, c] = *f;
        if a == b || b == c || c == a {
            return None;
        }
        for (u, v) in [(a, b), (b, c), (c, a)] {
            if edges[u][v] != 0 {
                return None;
            }
            edges[u][v] = 1;
        }
    }
    if vertices.len() != 6 || (0..6).any(|a| (0..6).any(|b| edges[a][b] != edges[b][a])) {
        return None;
    }
    let center = scale(vertices.iter().copied().fold([0.; 3], add), 1. / 6.);
    // Use local coordinates for the plane tests (large translated CAD is valid).
    let local: Vec<_> = vertices.iter().map(|p| sub(*p, center)).collect();
    let span = local.iter().flatten().map(|x| x.abs()).fold(1., f64::max);
    let tol = span * 2e-6;
    let mut planes: Vec<(V3, f64, usize, usize)> = Vec::new();
    for (f, [a, b, c]) in faces.iter().copied().enumerate() {
        let n = unit(cross(sub(local[b], local[a]), sub(local[c], local[a])))?;
        let offset = dot(n, local[a]);
        if offset <= tol || local.iter().any(|p| dot(n, *p) > offset + tol) {
            return None;
        }
        if let Some((_, _, count, _)) = planes
            .iter_mut()
            .find(|(axis, d, ..)| dot(*axis, n) > 1. - 1e-8 && (*d - offset).abs() < tol)
        {
            *count += 1;
        } else {
            planes.push((n, offset, 1, f));
        }
    }
    if planes.len() != 5 || planes.iter().filter(|x| x.2 == 2).count() != 3 {
        return None;
    }
    let mut caps = planes.iter().filter(|x| x.2 == 1);
    let a = caps.next()?;
    let b = caps.next()?;
    if caps.next().is_some() || dot(a.0, b.0) > -1. + 1e-8 {
        return None;
    }
    let source = faces[a.3].map(|i| vertices[i]);
    let target = faces[b.3].map(|i| vertices[i]);
    let centroid = |t: [V3; 3]| scale(t.into_iter().fold([0.; 3], add), 1. / 3.);
    let sweep = sub(centroid(target), centroid(source));
    let mut taken = [false; 3];
    for p in source {
        let q = add(p, sweep);
        let k = target
            .iter()
            .enumerate()
            .find(|(k, y)| {
                !taken[*k] && {
                    let d = sub(q, **y);
                    dot(d, d) <= tol * tol
                }
            })?
            .0;
        taken[k] = true;
    }
    Prism::from_extrusion(source, sweep)
}

