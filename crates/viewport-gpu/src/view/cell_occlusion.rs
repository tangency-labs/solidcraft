//! A conservative, current-frame coverage test for Coarse spatial cells. Only triangles
//! actually in an uploaded opaque draw can hide a cell. Sampling fewer faces only loses skips.
use super::{Batches, BlockBytes, FACE_SLOPE, PlacedBox, TRI_SIZE};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct View {
    pub vp: [[f32; 4]; 4],
    pub reversed: bool,
}

impl View {
    fn point(&self, clip: [f32; 4]) -> Option<[f64; 3]> {
        let [x, y, z, w] = clip.map(f64::from);
        if !clip.iter().all(|v| v.is_finite()) || w <= 1e-6 || z <= 0.0 || z >= w {
            return None;
        }
        Some([x / w, y / w, if self.reversed { -z / w } else { z / w }])
    }
}

type Point = [f64; 3];

fn edge(a: Point, b: Point, x: f64, y: f64) -> f64 {
    (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0])
}

pub(super) struct Face {
    points: [Point; 3],
    area: f64,
    far: f64,
}

impl Face {
    pub(super) fn new(view: View, vertices: [[f32; 3]; 3], size: [f32; 2]) -> Option<Self> {
        let project =
            |p: [f32; 3]| view.point(std::array::from_fn(|k| view.vp[0][k] * p[0] + view.vp[1][k] * p[1] + view.vp[2][k] * p[2] + view.vp[3][k]));
        let [Some(a), Some(mut b), Some(mut c)] = vertices.map(project) else { return None };
        let signed = edge(a, b, c[0], c[1]);
        if signed < 0.0 {
            std::mem::swap(&mut b, &mut c);
        }
        let area = signed.abs();
        if area < 1e-9 || [a, b, c].iter().any(|p| p[0].abs() > 8.0 || p[1].abs() > 8.0) {
            return None;
        }
        let dx = ((b[2] - a[2]) * (c[1] - a[1]) - (c[2] - a[2]) * (b[1] - a[1])) / area;
        let dy = ((b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2])) / area;
        let slope = (dx.abs() / f64::from(size[0])).max(dy.abs() / f64::from(size[1])) * 2.0;
        let far = a[2].max(b[2]).max(c[2]) + f64::from(FACE_SLOPE) * slope + 1e-5;
        Some(Self { points: [a, b, c], area, far })
    }
}

// Read only complete triangles from within one draw range, including on wasm32.
fn triangle(bytes: &BlockBytes, first: usize) -> Option<[[f32; 3]; 3]> {
    let start = first.checked_mul(TRI_SIZE)?;
    let data = bytes.vertices.get(start..)?.get(..3 * TRI_SIZE)?;
    let mut points = [[0.0; 3]; 3];
    for (vertex, point) in data.as_chunks::<TRI_SIZE>().0.iter().zip(&mut points) {
        for (word, coord) in vertex.as_chunks::<4>().0.iter().zip(point) {
            *coord = f32::from_le_bytes(*word);
        }
    }
    Some(points)
}

pub(super) fn faces(scene: &Batches, view: View, size: [f32; 2]) -> Vec<Face> {
    let mut faces = Vec::new();
    // Bound camera-update work independently of triangle count. Sample in stable scene order.
    for key in scene.block_order.iter().step_by(scene.block_order.len().div_ceil(64).max(1)) {
        let Some(block) = scene.blocks.get(key) else { continue };
        if block.vertices.is_none() || block.opaque.is_none() {
            continue;
        }
        let runs = &block.bytes.opaque;
        for run in runs.iter().step_by(runs.len().div_ceil(4).max(1)) {
            let count = run.len() / 3;
            for i in (0..count).step_by(count.div_ceil(8).max(1)) {
                if let Some(face) = triangle(&block.bytes, run.start as usize + i * 3).and_then(|t| Face::new(view, t, size)) {
                    faces.push(face);
                }
            }
        }
    }
    if faces.len() > 32 {
        faces.select_nth_unstable_by(32, |a, b| b.area.total_cmp(&a.area));
        faces.truncate(32);
    }
    faces
}

pub(super) fn hidden(faces: &[Face], view: View, bounds: &PlacedBox<'_>, size: [f32; 2]) -> bool {
    if faces.is_empty() {
        return false;
    }
    let Some(corners) = &bounds.corners else { return false };
    let mut lo = [f64::INFINITY; 3];
    let mut hi = [f64::NEG_INFINITY; 2];
    for corner in corners {
        let Some(p) = view.point(*corner) else { return false };
        for axis in 0..3 {
            lo[axis] = lo[axis].min(p[axis]);
        }
        for axis in 0..2 {
            hi[axis] = hi[axis].max(p[axis]);
        }
    }
    // Expand by one physical pixel on each side for rasterization and sample locations.
    for axis in 0..2 {
        let margin = 2.0 / f64::from(size[axis]);
        lo[axis] -= margin;
        hi[axis] += margin;
    }
    faces.iter().any(|f| {
        f.far < lo[2]
            && (0..3).all(|i| {
                let a = f.points[i];
                let b = f.points[(i + 1) % 3];
                // The rectangle corner with the smallest signed distance to this edge.
                edge(a, b, if b[1] > a[1] { hi[0] } else { lo[0] }, if b[0] < a[0] { hi[1] } else { lo[1] }) > 1e-10
            })
    })
}
