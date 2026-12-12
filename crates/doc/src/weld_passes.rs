//! Pass layout: a weld body shown as its passes, round beads stacked in the joint, for a weld
//! whose "passes shown" is on ([`weld_passes`]). The layout is saved with the weld as passes per
//! layer, root first ([`crate::weld::WeldSettings::passes`]).
//!
//! SolidCraft's own, as the other welds in this crate are: every body is a kernel call that reads
//! the parts and the weld and never changes them; this module adds the passes' rules. For
//! display only: the weld's own body stays the one the weld table and the BOM measure.
//!
//! # The geometry
//!
//! The weld is read in its frame: the section in the frame's plane, `y` up out of the joint (the
//! way the weld is built up), `x` across it, the weld running along the frame's normal. Its
//! height is split into equal layers; each layer's width (where the weld is, at that layer) into
//! equal cells, one per pass. Each pass is the elliptic cylinder through its cell's corners (the
//! ellipse of semi-axes √2 times the cell's half sizes, about its middle), as long as the weld,
//! kept to the room outside the parts, less the passes laid after it. So every point of the weld
//! lies in a pass, the seams between passes are the later beads' round edges, and the cap passes
//! stand proud of the weld's face as real crowns do.
//!
//! Given no `parts`, each pass is kept to the weld itself, its cap passes flush with the weld's
//! face: what a built weld shows, and far fewer kernel calls than clipping to the room round the
//! parts (pg2 group 5, task 3).
//!
//! # Passes by themselves
//!
//! A weld taller than one pass can lay is laid in passes without being asked (12 Dec):
//! [`pass_limits`] gives the largest single pass of a prequalified procedure, AWS D1.1/D1.1M:2025
//! clause 5.8.2, Tables 5.1 to 5.4, by process and position; [`auto_layout`] the layers and passes.
//! ISO 15609-1:2019 4.4.5 leaves the run width to the WPS and gives no number, so the AWS tables
//! are the only limits held.
//!
//! # Not covered
//!
//! Welds along a straight joint only: the weld is taken as running straight along the frame's
//! normal over its whole length. Passes round a curved joint come later.

use std::f64::consts::{SQRT_2, TAU};

use cad_values::{Plane, Vec3};
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::profiles::{self, ProfileCurve as Curve};
use solidcraft_kernel::{Body, BoolOp, KernelError, affine, box_solid, transform_matrix};

/// The most layers a layout may have, and the most passes in one layer.
pub const MAX_LAYERS: usize = 20;
pub const MAX_PASSES_PER_LAYER: u32 = 20;

/// Why a weld's passes are refused.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum PassRefusal {
    /// Input the passes cannot take: a layout out of range, a weld or frame the kernel cannot read.
    #[error("{0}")]
    Invalid(&'static str),
    /// Pass `number` (counted from 1, root first) lies wholly under the passes laid after it.
    #[error("pass {number} lies wholly under the passes laid after it")]
    Covered { number: usize },
    /// The kernel refused a profile's body, in its words.
    #[error(transparent)]
    Profile(#[from] profiles::ProfileRefused),
    /// A kernel call on a body failed.
    #[error(transparent)]
    Kernel(#[from] KernelError),
    /// A placement call refused its numbers, in the kernel's words.
    #[error(transparent)]
    Placement(#[from] affine::AffineRefused),
}

type Result<T> = std::result::Result<T, PassRefusal>;

fn bad<T>(why: &'static str) -> Result<T> {
    Err(PassRefusal::Invalid(why))
}

/// One pass: its layer (0 the root), its number (1 the root pass, counting layer by layer) and
/// its body, for display only.
#[derive(Debug, Clone)]
pub struct Pass {
    pub layer: usize,
    pub number: usize,
    pub body: Body,
}

/// Whether `layout` (passes per layer, root first) is one the passes take.
///
/// # Errors
///
/// [`PassRefusal::Invalid`] for no layers, more than [`MAX_LAYERS`], or a layer of no passes or
/// more than [`MAX_PASSES_PER_LAYER`].
pub fn check_layout(layout: &[u32]) -> Result<()> {
    if layout.is_empty() || layout.len() > MAX_LAYERS || layout.iter().any(|&m| m == 0 || m > MAX_PASSES_PER_LAYER) {
        return bad("a pass layout of no layers or too many, or a layer of no passes or too many");
    }
    Ok(())
}

/// The largest single pass of a prequalified procedure, mm (AWS D1.1/D1.1M:2025 clause 5.8.2).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PassLimits {
    /// Root bead thickness: a groove of one pass is no taller.
    pub root: f64,
    /// Fill and cap bead thickness: no layer over the root is thicker.
    pub fill: f64,
    /// Single-pass fillet weld size (the leg).
    pub fillet: f64,
    /// Single-pass layer width w: a wider layer is split; none where the table gives none.
    pub width: Option<f64>,
    /// The table the numbers come from, for the notice.
    pub table: &'static str,
}

/// The single-pass limits for ISO 4063 process `process` (variants and hybrids by their first
/// process: "135-D", "522+15") in ISO 6947 position `position`, from AWS D1.1/D1.1M:2025
/// Tables 5.1 (111), 5.2 (12x, one electrode), 5.3 (131, 135) and 5.4 (132, 133, 136, 138). With
/// no position: PB for a fillet, PA for a groove (`fillet`). None for a process the tables do
/// not cover (TIG, beams, …), a SAW weld out of position (Table 5.2 is flat and horizontal only),
/// or no process.
#[must_use]
pub fn pass_limits(process: Option<&str>, position: Option<&str>, fillet: bool) -> Option<PassLimits> {
    let group = process?.split(['+', '-']).next().unwrap_or("").trim();
    // ISO 6947 to the tables' positions: 0 flat, 1 horizontal, 2 vertical, 3 overhead. PH/PJ are
    // a pipe's vertical up/down; PK runs round a fixed pipe through every position, so the
    // smallest of the four (overhead) holds.
    let at = match position.unwrap_or(if fillet { "PB" } else { "PA" }) {
        "PA" => 0,
        "PB" | "PC" => 1,
        "PF" | "PG" | "PH" | "PJ" => 2,
        _ => 3,
    };
    // root F/H/V/OH, fill, fillet F/H/V/OH, layer width F/H/V/OH (split past 5/8 in or 1 in)
    let root = [10.0, 8.0, 12.0, 8.0];
    let (w16, w25) = (Some(16.0), Some(25.0));
    let (root, fill, leg, width, table): ([f64; 4], f64, [f64; 4], [Option<f64>; 4], &'static str) = match group {
        "111" => (root, 5.0, [10.0, 8.0, 12.0, 8.0], [None; 4], "AWS D1.1:2025 Table 5.1"),
        "121" | "122" | "123" | "124" | "125" | "12" if at < 2 => ([f64::INFINITY; 4], 6.0, [8.0; 4], [w16; 4], "AWS D1.1:2025 Table 5.2"),
        "131" | "135" => (root, 6.0, [12.0, 10.0, 12.0, 8.0], [w16, w16, w25, w16], "AWS D1.1:2025 Table 5.3"),
        "132" | "133" | "136" | "138" => (root, 6.0, [12.0, 10.0, 12.0, 8.0], [w16, w25, w25, w25], "AWS D1.1:2025 Table 5.4"),
        _ => return None,
    };
    Some(PassLimits { root: root[at], fill, fillet: leg[at], width: width[at], table })
}

/// The layout (passes per layer, root first) for a weld `height` tall across its layers and
/// `width` wide at its top, a fillet of leg `leg` when `fillet`: none where one pass lays it.
/// A `pass_height` asked for sets the layers (each no taller); otherwise, with `limits`, a groove
/// taller than the root bead limit is laid in layers no thicker than the fill limit, and a fillet
/// whose leg passes the single-pass fillet size in as many layers as that size goes into the leg;
/// with neither, none. A fillet's layer has one pass more than the one under it (1, 2, 3, the
/// usual build-up); a layer wider than the single-pass layer width is split. And the passes are
/// at least the section's `area` over the largest pass's (number of passes ≈ area ÷ area per
/// pass): the fill thickness times the single-pass layer width (both from the table; none where
/// it gives no width), more passes going to the top layers, the widest.
///
/// The layer widths are taken as widening evenly from nothing at the root to `width` at the top
/// (a V); the area count makes up the passes a square groove's lower layers lack.
#[must_use]
pub fn auto_layout(
    fillet: bool,
    height: f64,
    width: f64,
    area: f64,
    leg: f64,
    limits: Option<&PassLimits>,
    pass_height: Option<f64>,
) -> Option<Vec<u32>> {
    let count = |over: f64, each: f64| (over / each).ceil();
    let layers = match (pass_height.filter(|h| h.is_finite() && *h > 0.0), limits) {
        (Some(h), _) => count(height, h),
        (None, None) => return None,
        (None, Some(l)) if fillet => {
            if leg <= l.fillet {
                return None;
            }
            count(leg, l.fillet)
        }
        (None, Some(l)) => {
            if height <= l.root {
                return None;
            }
            count(height, l.fill)
        }
    };
    if !layers.is_finite() {
        return None;
    }
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let layers = layers.clamp(1.0, MAX_LAYERS as f64) as usize;
    let per = |j: usize| -> u32 {
        let build_up = if fillet { j + 1 } else { 1 };
        let split = limits.and_then(|l| l.width).map_or(1.0, |w| count(width * (j + 1) as f64 / layers as f64, w));
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let split = if split.is_finite() { split.clamp(1.0, f64::from(MAX_PASSES_PER_LAYER)) as u32 } else { 1 };
        split.max(u32::try_from(build_up).unwrap_or(MAX_PASSES_PER_LAYER)).min(MAX_PASSES_PER_LAYER)
    };
    let mut layout: Vec<u32> = (0..layers).map(per).collect();
    // number of passes ≈ area ÷ area per pass, added a pass at a time from the top layer down
    let per_pass = limits.and_then(|l| l.width.map(|w| w * l.fill)).filter(|a| *a > 0.0);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let least = per_pass.map(|a| count(area, a)).filter(|n| n.is_finite()).map_or(0, |n| n.clamp(0.0, 400.0) as u32);
    let mut j = layers;
    while layout.iter().sum::<u32>() < least && layout.iter().any(|&m| m < MAX_PASSES_PER_LAYER) {
        j = if j == 0 { layers - 1 } else { j - 1 };
        if layout[j] < MAX_PASSES_PER_LAYER {
            layout[j] += 1;
        }
    }
    (layout.iter().sum::<u32>() > 1).then_some(layout)
}

/// The weld `weld`'s section as read in `frame`: its height (along the frame's y), its width
/// (along its x) and its area, the weld's volume over its length along the frame's normal (for a
/// straight weld its section exactly, cap included: a single V's g·h + h²·tan β plus the crown,
/// "Weld Bead Geometry" pp. 5 and 35).
///
/// # Errors
/// [`PassRefusal::Placement`] for a frame the kernel cannot place; [`PassRefusal::Invalid`] for a
/// weld whose volume cannot be measured; the kernel's errors otherwise.
pub fn section_size(weld: &Body, frame: &Plane) -> Result<(f64, f64, f64)> {
    let (w, _) = in_frame(weld, frame)?;
    let bb = w.exact_bounds()?;
    let length = bb.max.z - bb.min.z;
    let volume = w.volume_at(1e-9).ok_or(PassRefusal::Invalid("a weld whose volume the kernel cannot measure"))?;
    let area = if length > 0.0 { volume / length } else { 0.0 };
    Ok((bb.max.y - bb.min.y, bb.max.x - bb.min.x, area))
}

/// `weld` in `frame`'s own coordinates, and the map back into the model.
fn in_frame(weld: &Body, frame: &Plane) -> Result<(Body, [[f64; 4]; 4])> {
    let n = frame.normal();
    let row = |v: Vec3| [v.x, v.y, v.z, 0.0];
    let to_model = [row(frame.x), row(frame.y), row(n), [frame.origin.x, frame.origin.y, frame.origin.z, 1.0]];
    let to_frame = affine::inverse(&to_model)?;
    Ok((transform_matrix(weld, to_frame)?, to_model))
}

/// The passes of the weld `weld` laid out as `layout` (passes per layer, root first), the weld
/// read in `frame` (see the module's notes), kept outside `parts`; with no `parts`, kept to the
/// weld itself. The weld and the parts are never changed.
///
/// # Errors
///
/// [`PassRefusal::Invalid`] for a layout out of range ([`check_layout`]), a frame the kernel
/// cannot place, a weld with no extent, a layer the weld does not reach, or parts that leave no
/// room round the weld; [`PassRefusal::Covered`]; the errors of the kernel calls otherwise.
pub fn weld_passes(weld: &Body, frame: &Plane, parts: &[&Body], layout: &[u32]) -> Result<Vec<Pass>> {
    let _span = solidcraft_profile::span("weld", "passes");
    check_layout(layout)?;
    // the weld in the frame's own coordinates, and the map back into the model
    let (w, to_model) = in_frame(weld, frame)?;
    let to_frame = affine::inverse(&to_model)?;
    let bb = w.exact_bounds()?;
    let ([x0, y0, z0], [x1, y1, z1]) = ([bb.min.x, bb.min.y, bb.min.z], [bb.max.x, bb.max.y, bb.max.z]);
    let (dx, dy) = (x1 - x0, y1 - y0);
    if !(dx > 0.0 && dy > 0.0 && z1 > z0) {
        return bad("a weld with no extent in its frame");
    }
    // the room round the weld: a box well past it, less the parts; with none, the weld itself
    let room = if parts.is_empty() {
        w.clone()
    } else {
        let mut room = box_solid(Vec3::new(x0 - dx, y0 - dy, z0 - 1.0), Vec3::new(x1 + dx, y1 + dy, z1 + 1.0))?;
        for part in parts {
            let part = transform_matrix(part, to_frame)?;
            room = solidcraft_kernel::boolean(&room, &part, BoolOp::Cut)?.ok_or(PassRefusal::Invalid("parts that leave no room round the weld"))?;
        }
        room
    };
    // one round bar along the weld, of radius 1, scaled into each pass's ellipse
    let circle = [Curve::Arc { center: [0.0, 0.0, z0], axis: [0.0, 0.0, 1.0], reference: [1.0, 0.0, 0.0], radius: 1.0, start: 0.0, end: TAU }];
    let bar = profiles::extrude_curves(&circle, [0.0, 0.0, 1.0], z1 - z0, true)?;
    let height = dy / layout.len() as f64;
    // each bead's layer, body and its ellipse's box in the section (x from, x to, y from, y to)
    let mut beads: Vec<(usize, Body, [f64; 4])> = Vec::new();
    for (j, &m) in layout.iter().enumerate() {
        let (ya, yb) = (y0 + j as f64 * height, y0 + (j + 1) as f64 * height);
        let slab = box_solid(Vec3::new(x0 - 1.0, ya, z0 - 1.0), Vec3::new(x1 + 1.0, yb, z1 + 1.0))?;
        let layer = solidcraft_kernel::boolean(&w, &slab, BoolOp::Intersect)?.ok_or(PassRefusal::Invalid("a layer the weld does not reach"))?;
        let lb = layer.exact_bounds()?;
        let width = (lb.max.x - lb.min.x) / f64::from(m);
        for i in 0..m {
            let (hx, hy) = (width / 2.0, height / 2.0);
            let (cx, cy) = (lb.min.x + (f64::from(i) + 0.5) * width, (ya + yb) / 2.0);
            let ellipse = [[SQRT_2 * hx, 0.0, 0.0, 0.0], [0.0, SQRT_2 * hy, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [cx, cy, 0.0, 1.0]];
            let bead = solidcraft_kernel::boolean(&transform_matrix(&bar, ellipse)?, &room, BoolOp::Intersect)?;
            let number = beads.len() + 1;
            let reach = [cx - SQRT_2 * hx, cx + SQRT_2 * hx, cy - SQRT_2 * hy, cy + SQRT_2 * hy];
            beads.push((j, bead.ok_or(PassRefusal::Covered { number })?, reach));
        }
    }
    // Each bead less the beads laid after it, so no material is counted twice (the passes add up
    // to the weld). Only beads whose ellipses can meet are cut: in its own layer its neighbour,
    // in the next layer the ones over it; the rest would be kernel calls that remove nothing.
    let apart = |a: &[f64; 4], b: &[f64; 4]| a[1] <= b[0] || b[1] <= a[0] || a[3] <= b[2] || b[3] <= a[2];
    let mut passes = Vec::with_capacity(beads.len());
    for (k, (layer, bead, reach)) in beads.iter().enumerate() {
        let mut body = bead.clone();
        // a bead reaches only into its own layer's later cells and the next layer's
        for (later_layer, later, later_reach) in beads.iter().skip(k + 1) {
            if *later_layer > layer + 1 {
                break;
            }
            if apart(reach, later_reach) {
                continue;
            }
            body = solidcraft_kernel::boolean(&body, later, BoolOp::Cut)?.ok_or(PassRefusal::Covered { number: k + 1 })?;
        }
        passes.push(Pass { layer: *layer, number: k + 1, body: transform_matrix(&body, to_model)? });
    }
    Ok(passes)
}

#[cfg(test)]
#[path = "weld_passes_tests.rs"]
mod tests;
