//! How far the mesh is from the surfaces it was painted onto: the studio's deviation views (js/studio/studio.js
//! measureTriangle, deviationBand), as numbers.
//!
//! Every corner's distance from its group's surface is measured, divided by the part's diagonal so parts of any size
//! compare. A group's verdict is its farthest corner's, on the export check's bars: up to PREFLIGHT_DEV (1e-5) it is on
//! its surface (or the part's tolerance, Mesh::on_rel); up to DOUBT_DEV (1e-3), or twice the tolerance when that is
//! more, doubtful; past that likely wrong. A group with no surface (freeform) has none.

use super::geom::{V3, cmp_f64};
use super::mesh::{Mesh, exact_key};
use super::paint::Painted;
use cad_geom::det::DetMath;
use solidcraft_math::sort::SliceSort as _;
use std::collections::HashSet;

/// Up to this (x the diagonal) a group is on its surface (the export's preflight bar).
pub const PREFLIGHT_DEV: f64 = 1e-5;
/// Past this a group is likely wrong (the export check's doubt bar; right 94-100% of the time on Onshape parts).
pub const DOUBT_DEV: f64 = 1e-3;
/// The most a tolerance may be (x the diagonal; Mesh::set_tolerance): past it a surface holds what it should not.
pub const MAX_TOL: f64 = 1e-2;

/// The bar past which a group is likely wrong, for a part on its surface up to `on_rel`: DOUBT_DEV, or twice the
/// tolerance when that is more (a tolerance raised past half of DOUBT_DEV keeps a doubtful band above it).
pub fn doubt_rel(on_rel: f64) -> f64 {
    DOUBT_DEV.max(2.0 * on_rel)
}
/// The heat map's log10 range per corner (an exact zero has no log).
pub const LEVEL_RANGE: (f64, f64) = (-12.0, 3.0);
/// A corner with no surface to measure against.
pub const NO_LEVEL: f64 = -100.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    On,
    Maybe,
    Off,
    None,
}

impl Verdict {
    /// The verdict of a farthest corner `worst_rel` x the diagonal off, on its surface up to `on_rel`.
    pub fn of(worst_rel: f64, on_rel: f64) -> Verdict {
        if worst_rel.is_nan() {
            Verdict::None
        } else if worst_rel <= on_rel {
            Verdict::On
        } else if worst_rel <= doubt_rel(on_rel) {
            Verdict::Maybe
        } else {
            Verdict::Off
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Verdict::On => "on",
            Verdict::Maybe => "maybe",
            Verdict::Off => "off",
            Verdict::None => "none",
        }
    }
}

/// One group's deviation: distances of its distinct vertices from its surface (absolute and x the diagonal).
#[derive(Clone, Copy, Debug)]
pub struct GroupDeviation {
    pub max: f64,
    pub rms: f64,
    pub p95: f64,
    pub mean: f64,
    pub max_rel: f64,
    pub verdict: Verdict,
}

/// The whole part's deviation.
pub struct Deviation {
    /// log10(distance / diagonal) of every corner (3 per triangle), clamped to LEVEL_RANGE; NO_LEVEL off any surface.
    pub levels: Vec<f32>,
    /// Each triangle's farthest corner, x the diagonal; NaN with no surface.
    pub triangle: Vec<f64>,
    /// Per group, in the order of `Painted::groups`.
    pub groups: Vec<GroupDeviation>,
    /// Area shares of the part on its surface, doubtful, likely wrong, with no surface (unpainted counts as none).
    pub share: [f64; 4],
    /// The part's farthest painted corner from its surface, x the diagonal.
    pub worst_rel: f64,
    /// Area-weighted RMS of the corners' distances, x the diagonal, over groups with a surface.
    pub rms_rel: f64,
}

pub fn measure(mesh: &Mesh, painted: &Painted) -> Deviation {
    let diag = if mesh.diagonal > 0.0 { mesh.diagonal } else { 1.0 };
    let mut levels = vec![NO_LEVEL as f32; mesh.count * 3];
    let mut triangle = vec![f64::NAN; mesh.count];
    let mut groups = Vec::with_capacity(painted.groups.len());
    let (mut share, mut total) = ([0.0f64; 4], 0.0);
    let (mut worst_rel, mut sq, mut sq_area) = (0.0f64, 0.0, 0.0);
    for g in &painted.groups {
        let area: f64 = g.tris.iter().map(|&t| mesh.areas[t]).sum();
        let freeform = g.freeform.as_ref().and_then(|f| f.surface.as_ref());
        let distance = |q: V3| -> f64 {
            match (&g.fit, freeform) {
                (Some(fit), _) => fit.surface.distance(q).abs(),
                (None, Some(s)) => s.distance(q),
                (None, None) => f64::NAN,
            }
        };
        if g.fit.is_none() && freeform.is_none() {
            groups.push(GroupDeviation { max: f64::NAN, rms: f64::NAN, p95: f64::NAN, mean: f64::NAN, max_rel: f64::NAN, verdict: Verdict::None });
            share[3] += area;
            continue;
        };
        let mut seen = HashSet::new();
        let mut d: Vec<f64> = Vec::new();
        for &t in &g.tris {
            let mut tw = 0.0f64;
            for k in 0..3 {
                let q = mesh.corner(t, k);
                let mut dist = distance(q);
                if dist.is_nan() {
                    dist = f64::INFINITY; // a NaN distance counts as far
                }
                let rel = dist / diag;
                levels[t * 3 + k] = rel.det_log10().clamp(LEVEL_RANGE.0, LEVEL_RANGE.1) as f32;
                tw = tw.max(rel);
                if seen.insert(exact_key(q)) {
                    d.push(dist);
                }
                sq += mesh.areas[t] / 3.0 * rel * rel;
            }
            sq_area += mesh.areas[t];
            triangle[t] = tw;
        }
        d.sort_by_erased(|a, b| cmp_f64(*a, *b));
        let n = d.len().max(1) as f64;
        let max = d.last().copied().unwrap_or(0.0);
        let gd = GroupDeviation {
            max,
            rms: (d.iter().map(|v| v * v).sum::<f64>() / n).sqrt(),
            p95: d.get(((0.95 * (d.len().max(1) - 1) as f64).round()) as usize).copied().unwrap_or(0.0),
            mean: d.iter().sum::<f64>() / n,
            max_rel: max / diag,
            verdict: Verdict::of(max / diag, mesh.on_rel),
        };
        worst_rel = worst_rel.max(gd.max_rel);
        share[match gd.verdict {
            Verdict::On => 0,
            Verdict::Maybe => 1,
            Verdict::Off => 2,
            Verdict::None => 3,
        }] += area;
        groups.push(gd);
    }
    for t in 0..mesh.count {
        total += mesh.areas[t];
        if painted.owner[t] < 0 {
            share[3] += mesh.areas[t];
        }
    }
    if total > 0.0 {
        for s in share.iter_mut() {
            *s /= total;
        }
    }
    let rms_rel = if sq_area > 0.0 { (sq / sq_area).sqrt() } else { f64::NAN };
    Deviation { levels, triangle, groups, share, worst_rel, rms_rel }
}
