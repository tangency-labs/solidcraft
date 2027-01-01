//! Body visibility from the model rasterizer, without shading or a color buffer.

use std::ops::Range;

use super::{MAX_DIM, SS, render_over};
use crate::{Camera, Rgb, Scene};

/// Which output pixels a mesh contributes to in the model render.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeshVisibility {
    /// A partially covered, antialiased pixel counts once.
    pub pixels: usize,
    /// A covered pixel at which a label can point. The image origin is the top left.
    pub anchor: Option<[u32; 2]>,
}

/// Visible coverage in `scene.meshes` order, including transparent meshes where they contribute
/// and opaque meshes that show through them. Output rows are tiled to bound the depth and ID
/// buffers without lowering the sample density at large picture sizes.
pub fn mesh_visibility(scene: &Scene, cam: &Camera, width: usize, height: usize) -> Result<Vec<MeshVisibility>, String> {
    if !(1..=MAX_DIM).contains(&width) || !(1..=MAX_DIM).contains(&height) {
        return Err(format!("a picture is 1 to {MAX_DIM} pixels a side, not {width} × {height}"));
    }
    if scene.meshes.len() > u32::MAX as usize {
        return Err("too many meshes to identify in a picture".into());
    }
    if scene.meshes.is_empty() {
        return Ok(Vec::new());
    }
    // Sections have extra per-sample state for cut faces. Give them smaller strips.
    let max_samples = if scene.clip.is_empty() { 2_097_152 } else { 524_288 };
    let rows_per_tile = (max_samples / (width * SS * SS)).max(1);
    let mut stats = vec![Coverage::default(); scene.meshes.len()];
    for start in (0..height).step_by(rows_per_tile) {
        let rows = start..height.min(start + rows_per_tile);
        let mut tile = CoverageTile::new([width, height], rows.clone(), &mut stats, !scene.clip.is_empty());
        render_over::<false>(scene, cam, [width, height], rows, (Rgb(0, 0, 0), Rgb(0, 0, 0)), None, Some(&mut tile), None);
    }
    Ok(stats.into_iter().map(|item| item.visible).collect())
}

#[derive(Clone, Copy, Default)]
struct Coverage {
    visible: MeshVisibility,
    last: Option<[u32; 2]>,
    run: u32,
    best_run: u32,
}

impl Coverage {
    /// Favor the middle of a wide covered span. Between spans of equal width, prefer the one
    /// closer to the center of the image. The anchor always remains on a covered pixel, even
    /// on a thin crescent or the rim of a ring.
    fn add(&mut self, x: u32, y: u32, center: [u32; 2]) {
        self.visible.pixels += 1;
        if self.last.is_some_and(|[last_x, last_y]| last_x + 1 == x && last_y == y) {
            self.run += 1;
        } else {
            self.run = 1;
        }
        self.last = Some([x, y]);
        let anchor = [x - (self.run - 1) / 2, y];
        let dist = |[x, y]: [u32; 2]| x.abs_diff(center[0]).pow(2) + y.abs_diff(center[1]).pow(2);
        if self.run > self.best_run || (self.run == self.best_run && self.visible.anchor.is_some_and(|p| dist(anchor) < dist(p))) {
            self.best_run = self.run;
            self.visible.anchor = Some(anchor);
        }
    }
}

pub(super) struct CoverageTile<'a> {
    width: usize,
    rows: Range<usize>,
    center: [u32; 2],
    stats: &'a mut [Coverage],
    /// One plus the mesh index. Zero is the background.
    opaque: Vec<u32>,
    cut: Vec<u32>,
    /// One mesh at a time is counted here. Its ID distinguishes new marks from earlier meshes.
    glass: Vec<u32>,
    glass_bounds: Option<([usize; 2], [usize; 2])>,
}

impl<'a> CoverageTile<'a> {
    fn new([width, height]: [usize; 2], rows: Range<usize>, stats: &'a mut [Coverage], section: bool) -> Self {
        let count = width * rows.len() * SS * SS;
        Self {
            width,
            rows,
            center: [(width / 2) as u32, (height / 2) as u32],
            stats,
            opaque: vec![0; count],
            cut: if section { vec![0; count] } else { Vec::new() },
            glass: Vec::new(),
            glass_bounds: None,
        }
    }

    pub(super) fn cut(&mut self, at: usize, mesh: usize) {
        self.cut[at] = mesh as u32 + 1;
    }

    pub(super) fn show_cut(&mut self, at: usize) {
        self.opaque[at] = self.cut[at];
    }

    pub(super) fn sample(&mut self, at: usize, mesh: usize, glass: bool) {
        let id = mesh as u32 + 1;
        if !glass {
            self.opaque[at] = id;
            return;
        }
        if self.glass.is_empty() {
            self.glass.resize(self.opaque.len(), 0);
        }
        if self.glass[at] == id {
            return;
        }
        self.glass[at] = id;
        let stride = self.width * SS;
        let p = [(at % stride) / SS, (at / stride) / SS];
        let bounds = self.glass_bounds.get_or_insert((p, p));
        for (axis, value) in p.into_iter().enumerate() {
            bounds.0[axis] = bounds.0[axis].min(value);
            bounds.1[axis] = bounds.1[axis].max(value);
        }
    }

    /// The four supersamples of one output pixel, indexed within the strip.
    fn samples(&self, x: usize, y: usize) -> [usize; 4] {
        let stride = self.width * SS;
        let i = y * SS * stride + x * SS;
        [i, i + 1, i + stride, i + stride + 1]
    }

    pub(super) fn finish_opaque(&mut self) {
        for y in 0..self.rows.len() {
            let output_y = (self.rows.start + y) as u32;
            for x in 0..self.width {
                let ids = self.samples(x, y).map(|i| self.opaque[i]);
                for (sample, &id) in ids.iter().enumerate() {
                    if id != 0 && !ids[..sample].contains(&id) {
                        self.stats[id as usize - 1].add(x as u32, output_y, self.center);
                    }
                }
            }
        }
    }

    pub(super) fn finish_glass(&mut self, mesh: usize) {
        let Some(([left, top], [right, bottom])) = self.glass_bounds.take() else { return };
        let id = mesh as u32 + 1;
        for y in top..=bottom {
            let output_y = (self.rows.start + y) as u32;
            for x in left..=right {
                let indices = self.samples(x, y);
                // The opaque pass may already have counted this mesh's section cap here.
                if indices.iter().any(|&i| self.glass[i] == id) && !indices.iter().any(|&i| self.opaque[i] == id) {
                    self.stats[mesh].add(x as u32, output_y, self.center);
                }
            }
        }
    }
}
