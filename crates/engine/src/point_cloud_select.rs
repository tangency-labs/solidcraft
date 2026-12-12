//! Brush selection of point-cloud samples (#14351): the samples a screen-space brush covers,
//! decided by the same visibility rules as a point-cloud pick (#8933), and the set they are
//! added to or taken from.
//!
//! A selection belongs to one cloud and to the arrays the cloud held when it was made. It is
//! transient: nothing in the design, the cloud or its source file records it. Reloading or
//! replacing the cloud's samples gives the cloud new arrays, and a selection made on the old
//! ones no longer [`fits`](SampleSelection::fits): its indices may name other samples. Undo back
//! to the old arrays makes it fit again, since they are the same samples.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use solidcraft_doc::point_cloud::PointCloud;
use solidcraft_geom::PointCloudIndex;
use solidcraft_kernel::api::record::Vec3;

use crate::SectionPlane;
use crate::point_cloud_pick::section_keeps;

/// Depth-band multiplier around the front-most sample in a brush cell, as for a pick: samples
/// on the front surface (slanted ones too) are kept, a back wall behind them is not.
const FRONT_BAND_FACTOR: f64 = 2.0;

/// A set of samples of one cloud, by index into the arrays the cloud held when it was made.
#[derive(Clone, Debug)]
pub struct SampleSelection {
    cloud: u64,
    /// The cloud's point array the indices refer to. Weak: a selection never keeps samples alive,
    /// and while it exists the allocation's address can't be reused for other samples.
    data: Weak<[f32]>,
    len: usize,
    bits: Vec<u64>,
    count: usize,
}

impl SampleSelection {
    /// An empty selection of `cloud`'s samples as they are now.
    pub fn new(cloud: &PointCloud) -> SampleSelection {
        let len = cloud.len();
        SampleSelection { cloud: cloud.id, data: Arc::downgrade(cloud.points.values()), len, bits: vec![0; len.div_ceil(64)], count: 0 }
    }

    /// The id of the cloud the selection belongs to.
    pub fn cloud(&self) -> u64 {
        self.cloud
    }

    /// How many samples are selected.
    pub fn count(&self) -> usize {
        self.count
    }

    /// How many samples the cloud had when the selection was made.
    pub fn sample_count(&self) -> usize {
        self.len
    }

    /// Whether the selection's indices still name `cloud`'s samples: the same cloud, holding the
    /// same arrays. A reload, a replacement or another cloud does not fit.
    pub fn fits(&self, cloud: &PointCloud) -> bool {
        cloud.id == self.cloud && cloud.len() == self.len && std::ptr::addr_eq(self.data.as_ptr(), Arc::as_ptr(cloud.points.values()))
    }

    /// Whether sample `i` is selected.
    pub fn contains(&self, i: usize) -> bool {
        self.bits.get(i / 64).is_some_and(|w| w & (1 << (i % 64)) != 0)
    }

    /// Select `indices`; an index already selected or out of range is passed over. Returns how
    /// many were newly selected.
    pub fn add(&mut self, indices: impl IntoIterator<Item = usize>) -> usize {
        let before = self.count;
        for i in indices.into_iter().filter(|&i| i < self.len) {
            if let Some(w) = self.bits.get_mut(i / 64) {
                let bit = 1 << (i % 64);
                if *w & bit == 0 {
                    *w |= bit;
                    self.count += 1;
                }
            }
        }
        self.count - before
    }

    /// Deselect `indices`. Returns how many were selected before.
    pub fn subtract(&mut self, indices: impl IntoIterator<Item = usize>) -> usize {
        let before = self.count;
        for i in indices.into_iter().filter(|&i| i < self.len) {
            if let Some(w) = self.bits.get_mut(i / 64) {
                let bit = 1 << (i % 64);
                if *w & bit != 0 {
                    *w &= !bit;
                    self.count -= 1;
                }
            }
        }
        before - self.count
    }

    /// Deselect every sample.
    pub fn clear(&mut self) {
        self.bits.fill(0);
        self.count = 0;
    }

    /// The selected indices, ascending.
    pub fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.bits.iter().enumerate().flat_map(|(w, &bits)| {
            let mut rest = bits;
            std::iter::from_fn(move || {
                (rest != 0).then(|| {
                    let b = rest.trailing_zeros() as usize;
                    rest &= rest - 1;
                    w * 64 + b
                })
            })
        })
    }
}

/// Where a brush lies: the ray through its centre, how far from that ray a sample may lie at
/// depth `t` and still be under the brush (`a + b·t`, wide enough for its whole radius), and the
/// same for half a screen cell (`cell_a + cell_b·t`), which sets the front band of each cell.
#[derive(Clone, Copy, Debug)]
pub struct BrushReach {
    pub o: Vec3,
    pub d: Vec3,
    pub a: f64,
    pub b: f64,
    pub cell_a: f64,
    pub cell_b: f64,
}

/// The samples of `cloud` a screen-space brush covers, ascending and without repeats.
///
/// A sample counts when it passes the cloud's filters and the section (as a pick does), lies
/// under the brush (`under` gives its screen cell when it does, `None` otherwise) and is visible
/// there: within the front band of the nearest such sample in its cell, and no deeper than
/// `cover` allows in that cell (the depth of whatever hides the cloud there, `None` when nothing
/// does). So a stroke takes the front surface it is drawn over, not the back of the scan behind
/// it, and not samples a body hides.
pub fn samples_under_brush(
    cloud: &PointCloud,
    index: Option<&PointCloudIndex>,
    reach: &BrushReach,
    section: &[SectionPlane],
    mut under: impl FnMut(Vec3) -> Option<(i32, i32)>,
    mut cover: impl FnMut((i32, i32)) -> Option<f64>,
) -> Vec<usize> {
    let BrushReach { o, d, a, b, cell_a, cell_b } = *reach;
    if cloud.is_empty() || ![a, b, cell_a, cell_b, o.x, o.y, o.z, d.x, d.y, d.z].iter().all(|v| v.is_finite()) {
        return Vec::new();
    }
    let (a, b) = (a.max(0.0), b.max(0.0));
    // The ray in the frame of the cloud's samples, its direction made unit.
    let Some((lo, ld)) = cloud.local_ray(o, d) else { return Vec::new() };
    let filter = cloud.point_filter();
    // Every sample under the brush, by cell: (index, depth along the centre ray).
    let mut cells: HashMap<(i32, i32), Vec<(usize, f64)>> = HashMap::new();
    let mut consider = |idx: u32, _: &mut f64| {
        let i = idx as usize;
        let Some(raw) = cloud.points.get(i) else { return };
        let lp = Vec3::new(f64::from(raw[0]), f64::from(raw[1]), f64::from(raw[2]));
        let Some(t) = cad_geom::vec_geom::ray_cone_depth(lo, ld, a, b, lp) else { return };
        let Some(world) = cloud.world_point(i) else { return };
        if !filter.keeps(i, world) || !section_keeps(section, world) {
            return;
        }
        if let Some(cell) = under(world) {
            cells.entry(cell).or_default().push((i, t));
        }
    };
    let mut all = f64::INFINITY;
    match index.filter(|ix| ix.point_count() == cloud.len()) {
        Some(ix) => ix.visit_near_ray(lo, ld, a, b, &mut all, &mut consider),
        None => {
            for i in 0..cloud.len() {
                consider(i as u32, &mut all);
            }
        }
    }
    let mut out = Vec::new();
    for (cell, samples) in cells {
        let front = samples.iter().map(|s| s.1).fold(f64::INFINITY, f64::min);
        let hidden = cover(cell);
        if hidden.is_some_and(|h| front > h) {
            continue;
        }
        let band = front + FRONT_BAND_FACTOR * (cell_a.max(0.0) + cell_b.max(0.0) * front);
        let limit = hidden.map_or(band, |h| band.min(h));
        out.extend(samples.into_iter().filter(|s| s.1 <= limit).map(|s| s.0));
    }
    out.sort_unstable();
    out.dedup();
    out
}

#[cfg(test)]
#[path = "point_cloud_select_tests.rs"]
mod tests;
