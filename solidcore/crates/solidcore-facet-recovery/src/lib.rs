//! Geometry recovery on indexed triangles; no stream opcodes or document schema.
use std::collections::HashMap;
pub mod attributes;
pub mod bores;
pub mod bosses;
pub mod export;
pub mod interface;
pub mod placement;
pub mod planar;
pub mod repair;
pub mod revolution;
pub mod rim;
pub mod sheets;
pub mod solid;
pub mod turned;
#[derive(Default)]
pub struct Mesh {
    pub points: Vec<[f32; 3]>,
    ids: HashMap<[u32; 3], usize>,
    pub indices: Vec<usize>,
    pub colors: Vec<Option<[u8; 3]>>,
}

impl Mesh {
    pub fn release_vertex_index(&mut self) {
        self.ids = HashMap::new();
    }
    fn vertex_key(p: [f32; 3]) -> [u32; 3] {
        p.map(|x| if x == 0.0 { 0 } else { x.to_bits() })
    }
    pub fn vertex(&mut self, p: [f32; 3]) -> usize {
        let key = Self::vertex_key(p);
        *self.ids.entry(key).or_insert_with(|| {
            self.points.push(p);
            self.points.len() - 1
        })
    }

    pub fn triangle(&mut self, a: usize, b: usize, c: usize) {
        let [p, q, r] = [self.points[a], self.points[b], self.points[c]].map(|v| v.map(f64::from));
        let u: [f64; 3] = std::array::from_fn(|i| q[i] - p[i]);
        let v: [f64; 3] = std::array::from_fn(|i| r[i] - p[i]);
        if (0..3).any(|i| u[i] * v[(i + 1) % 3] != u[(i + 1) % 3] * v[i]) {
            self.indices.extend([a, b, c]);
        }
    }
}
