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
//! face: what a built weld shows.
//!
//! The passes are laid out in the weld's section, a plane square to the weld, with planar
//! booleans, and each pass's section is made a body once: extruded along a straight weld, turned
//! a whole turn for a ring round a tube or a stud, swept round a foot's loop for a weld all
//! around with its corners wrapped, or along an open run of a foot's edges (one curved edge, or
//! edges meeting tangent) ([`Section`]). Laid out as 3D bodies cut with 3D booleans, six
//! passes took 2.9 s in a test build (pg2 group 5b, task 1). A straight weld with tapered ends
//! is laid out in its middle's section, each pass then cut to the weld; with a rounded end, which
//! the kernel's boolean cannot cut a pass to, each pass shrinks to the root along the end as the weld
//! itself does ([`sweep_smooth`]).
//!
//! A groove whose walls drift along the joint, by more than the 0.1 mm a bead is built to (up to there its passes
//! are straight, in the section half way), is laid out at the places its bead is lofted through, in the
//! layout its widest and thickest place asks for, and each pass goes straight from its section at one to its
//! section at the next (`drifting`).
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
//! A weld along any other curved joint (an open run with tapered or rounded ends, on the other
//! side, in lengths, round an inside curve or a sharp corner), or one whose section changes along
//! it other than at a straight weld's ends or between flat walls that drift (one that twists or is round), is drawn
//! whole.

use std::f64::consts::{SQRT_2, TAU};

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::{PlaneGeom, Vec2Geom};
use solidcraft_kernel::profiles;
use solidcraft_kernel::{
    Body, BoolOp, KernelError, PLANAR_FIT_TOL, PathEnd, PathSeg, SweepOptions, affine, extrude_planar_regions, map_on_threads,
    planar_regions_boolean, plane_section_regions, revolve, sweep_smooth, sweep_with, transform_matrix,
};

use crate::weld_float::FloatRun;

mod drifting;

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
/// not cover (TIG, beams, …) or a SAW weld out of position (Table 5.2 is flat and horizontal only).
/// No process named (none or blank) is taken as [`DEFAULT_PROCESS`], the one the weld panel gives
/// a new fillet or groove, so passes are laid by themselves from the size alone (12 Dec) and a
/// weld made by command lays the passes the same weld made in the panel does.
#[must_use]
pub fn pass_limits(process: Option<&str>, position: Option<&str>, fillet: bool) -> Option<PassLimits> {
    let named = process.map(str::trim).filter(|p| !p.is_empty());
    let group = named.unwrap_or(DEFAULT_PROCESS).split(['+', '-']).next().unwrap_or("").trim();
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
    // the notice says the process was taken, not named
    let table = if named.is_some() { table } else { "AWS D1.1:2025 Table 5.3, no process set: 135 taken" };
    Some(PassLimits { root: root[at], fill, fillet: leg[at], width: width[at], table })
}

/// The process a fillet or groove with none named is laid in passes as (ISO 4063 135, MAG): the
/// weld panel's default for those types.
pub const DEFAULT_PROCESS: &str = "135";

/// How far a size read off a built weld may lie from the size it was made to (mm; of an area, the
/// part of it): the fit [`Section::same_at`] holds two sections to. A weld that stands at a limit is
/// within it, wherever the parts lie and however they are turned.
pub(crate) const READ_OFF: f64 = 1e-4;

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
    let count = |over: f64, each: f64| ((over - READ_OFF) / each).ceil();
    let layers = match (pass_height.filter(|h| h.is_finite() && *h > 0.0), limits) {
        (Some(h), _) => count(height, h),
        (None, None) => return None,
        (None, Some(l)) if fillet => {
            if leg <= l.fillet + READ_OFF {
                return None;
            }
            count(leg, l.fillet)
        }
        (None, Some(l)) => {
            if height <= l.root + READ_OFF {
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
    let least = per_pass.map(|a| count(area * (1.0 - READ_OFF), a)).filter(|n| n.is_finite()).map_or(0, |n| n.clamp(0.0, 400.0) as u32);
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
/// (along its x) and its area (cap included: a single V's g·h + h²·tan β plus the crown, "Weld
/// Bead Geometry" pp. 5 and 35), for a weld running straight along the frame's normal.
///
/// # Errors
/// As [`Section::straight`]'s.
pub fn section_size(weld: &Body, frame: &Plane) -> Result<(f64, f64, f64)> {
    Section::straight(weld, frame)?.size()
}

/// The planar booleans' tolerance: how far apart a loop's segments may end and still close it (mm).
const TOL: f64 = 1e-7;

/// How a weld's section runs along the weld, so each pass's section is made a body once.
#[derive(Debug, Clone)]
enum Run {
    /// Straight along the plane's normal, from `from` to `to` off the plane; `trim`: the weld
    /// each pass is cut to (its ends tapered).
    Straight { from: f64, to: f64, trim: Option<Box<Body>> },
    /// As `Straight`, the plane's origin on the weld's root, toward which the section shrinks along
    /// `ends`, one of them at least rounded.
    Shaped { from: f64, to: f64, ends: [PathEnd; 2] },
    /// A whole turn about the line through `origin` along `axis` (plane coordinates).
    Ring { origin: Vec2, axis: Vec2 },
    /// `sweep` (radians) about that line, from the plane on the way its normal points.
    Arc { origin: Vec2, axis: Vec2, sweep: f64 },
    /// Swept along `path`, which starts in the plane and leaves it along its normal.
    Swept { path: Vec<PathSeg> },
    /// Straight along the plane's normal from each of `places` to the next, its section another one there; the
    /// section's own regions are the first place's.
    /// `flat`: whether the walls beside it are flat.
    Drifting { places: Vec<drifting::Place>, flat: bool },
    /// As the floating weld `run` runs, its corners and ends too, its section read in `from`.
    Floating { from: Plane, run: Box<FloatRun> },
}

/// A weld's section in the plane its passes are laid out in (x across the joint, y up out of it,
/// as the module's notes read the frame), and how it runs.
#[derive(Debug, Clone)]
pub struct Section {
    plane: Plane,
    regions: Vec<Region2>,
    run: Run,
    /// Whether its layers are laid from its top down: a double groove's far side, whose root is
    /// above its face ([`Section::half`]).
    down: bool,
}

impl Section {
    /// The section of `weld`, a weld running straight along `frame`'s normal, half way along it.
    ///
    /// # Errors
    /// [`PassRefusal::Placement`] for a frame the kernel cannot place; [`PassRefusal::Invalid`]
    /// for a weld with no extent, or one whose section is not the same all along (its volume is
    /// not the section's area times its length, or its section a quarter of the way in from an end is
    /// another one: it does not run straight along the frame); the kernel's errors otherwise.
    pub fn straight(weld: &Body, frame: &Plane) -> Result<Self> {
        let w = in_frame(weld, frame)?;
        let bb = w.exact_bounds()?;
        let (z0, z1) = (bb.min.z, bb.max.z);
        if !(z1 > z0 && z0.is_finite()) {
            return bad("a weld with no extent in its frame");
        }
        let mid = (z0 + z1) / 2.0;
        let plane = frame.offset(mid);
        let mut section = Self {
            regions: plane_section_regions(weld, &plane, 1e-6)?,
            plane,
            run: Run::Straight { from: z0 - mid, to: z1 - mid, trim: None },
            down: false,
        };
        let volume = w.volume_at(1e-9).ok_or(PassRefusal::Invalid("a weld whose volume the kernel cannot measure"))?;
        let (_, _, area) = section.size()?;
        // (a bead the kernel fits is held to the weld's fit tolerance: 2e-5 of it measured on a
        // ring round a stud; tapered or rounded ends take a far larger share)
        let fit = 1e-4 * volume.abs().max(1e-9);
        // the middle's section a quarter of the way in from each end too: a bead that widens evenly from end
        // to end has the volume of its middle section as well (W25)
        let same_along = || [0.25, 0.75].iter().all(|k| section.same_at(weld, (z0 + (z1 - z0) * k) - mid, area));
        if (area * (z1 - z0) - volume).abs() <= fit && same_along() {
            return Ok(section);
        }
        if let Some(run) = section.rounded_run(weld, area, volume) {
            section.run = run;
            return Ok(section);
        }
        // tapered or rounded ends: less than the middle's section all along, and that section
        // the same a quarter of the way in from each end; each pass is then cut to the weld
        // (not a bead that turns a corner at its end: cut to this section, what runs on there would be lost, W964)
        if volume < area * (z1 - z0) - fit && same_along() && section.keeps(weld) {
            section.run = Run::Straight { from: z0 - mid, to: z1 - mid, trim: Some(Box::new(weld.clone())) };
            return Ok(section);
        }
        bad("a weld that does not run straight along its frame")
    }

    /// How `weld`, of volume `volume`, runs where an end of it is rounded and this section, of area
    /// `area`, shrinks toward the plane's origin along its ends: read off its edges. An edge from an
    /// end's tip on the root out to the whole section runs as long as that end; it is straight along a
    /// tapered end and a quarter of an ellipse along a rounded one. `None` for a weld with no rounded
    /// end, or whose volume is not that of its section so shrunk.
    fn rounded_run(&self, weld: &Body, area: f64, volume: f64) -> Option<Run> {
        // how far along the weld a point lies, and how far off the root
        let at = |p: Vec3| [self.plane.height(p), self.plane.to_local(p).len()];
        let edges = weld.edges(PLANAR_FIT_TOL).ok()?;
        let lines: Vec<[[f64; 2]; 3]> = edges.iter().filter_map(|e| Some([at(*e.points.first()?), at(e.mid), at(*e.points.last()?)])).collect();
        let (mut from, mut to) = (f64::INFINITY, f64::NEG_INFINITY);
        for [along, _] in lines.iter().flatten() {
            (from, to) = (from.min(*along), to.max(*along));
        }
        let ends = [from, to].map(|tip| {
            let mut both_ways = lines.iter().flat_map(|&[a, mid, b]| [[a, mid, b], [b, mid, a]]);
            let shape = |[a, mid, b]: [[f64; 2]; 3]| {
                let long = (b[0] - tip).abs();
                if (a[0] - tip).abs() > READ_OFF || a[1] > READ_OFF || long <= READ_OFF || b[1] <= READ_OFF {
                    return None;
                }
                // (how far the edge's middle stands off its chord, a part of the end: 0 for a line,
                // √2 − 1 for a quarter round)
                let bulge = mid[1] / b[1] - (mid[0] - tip).abs() / long;
                Some(if bulge > (SQRT_2 - 1.0) / 2.0 { PathEnd::Round(long) } else { PathEnd::Taper(long) })
            };
            both_ways.find_map(shape).unwrap_or(PathEnd::Square)
        });
        if !ends.iter().any(|end| matches!(end, PathEnd::Round(_))) {
            return None;
        }
        // the section's area goes by the square of its size: a third of a taper's length is kept, two
        // thirds of a round's (the ends are fitted faces: held to ten times the straight weld's fit)
        let lost = |end: PathEnd| match end {
            PathEnd::Square => 0.0,
            PathEnd::Taper(l) => l * 2.0 / 3.0,
            PathEnd::Round(l) => l / 3.0,
        };
        let want = area * (to - from - lost(ends[0]) - lost(ends[1]));
        if (want - volume).abs() > 1e-3 * volume.abs() {
            return None;
        }
        let [(a, first), (b, last)] = ends.map(PathEnd::stopped);
        Some(Run::Shaped { from: from + a, to: to - b, ends: [first, last] })
    }

    /// Whether every edge of `weld`, seen along the normal, lies in the box of one of this section's regions, to the
    /// 0.01 mm a bead is held to: no part of it runs off to the side.
    fn keeps(&self, weld: &Body) -> bool {
        const OFF: f64 = 0.01;
        let reach = |r: &Region2| {
            let one = std::slice::from_ref(r);
            Some((extent(one, Vec2::new(1.0, 0.0)).ok()?, extent(one, Vec2::new(0.0, 1.0)).ok()?))
        };
        let Some(boxes) = self.regions.iter().map(reach).collect::<Option<Vec<([f64; 2], [f64; 2])>>>() else { return false };
        let Ok(edges) = weld.edges(PLANAR_FIT_TOL) else { return false };
        edges.iter().flat_map(|e| e.points.iter().copied().chain([e.mid])).all(|p| {
            let Vec2 { x: u, y: v } = self.plane.to_local(p);
            boxes.iter().any(|&([x0, x1], [y0, y1])| u >= x0 - OFF && u <= x1 + OFF && v >= y0 - OFF && v <= y1 + OFF)
        })
    }

    /// Whether `weld`'s section `off` along the normal from this section's plane has its area
    /// `area` and its box, to the weld's fit tolerance.
    fn same_at(&self, weld: &Body, off: f64, area: f64) -> bool {
        let Ok(regions) = plane_section_regions(weld, &self.plane.offset(off), 1e-6) else { return false };
        let boxes = |r: &[Region2]| Some([extent(r, Vec2::new(1.0, 0.0)).ok()?, extent(r, Vec2::new(0.0, 1.0)).ok()?]);
        match (regions_area(&regions), boxes(&self.regions), boxes(&regions)) {
            (Ok(a), Some(b0), Some(b1)) => {
                (a - area).abs() <= 1e-4 * area.abs().max(1e-9) && b0.iter().flatten().zip(b1.iter().flatten()).all(|(p, q)| (p - q).abs() <= 1e-4)
            }
            _ => false,
        }
    }

    /// The section of the weld that is `region` (in `frame`'s coordinates) extruded along the
    /// frame's normal from `from` to `to`: what [`Section::straight`] reads back out of that weld's
    /// body with a cut, a volume and a move, known already.
    #[must_use]
    pub fn prism(frame: &Plane, region: &Region2, [from, to]: [f64; 2]) -> Self {
        let mid = (from + to) / 2.0;
        Self {
            plane: frame.offset(mid),
            regions: vec![region.clone()],
            run: Run::Straight { from: from - mid, to: to - mid, trim: None },
            down: false,
        }
    }

    /// The section of the floating weld that is `region`, in `from`'s coordinates, carried as `run`
    /// runs: laid out in `frame`, the same plane with its axes turned in it.
    #[must_use]
    pub(crate) fn floating(frame: &Plane, from: &Plane, region: &Region2, run: FloatRun) -> Self {
        Self { plane: *frame, regions: vec![turned_axes(region, from, frame)], run: Run::Floating { from: *from, run: Box::new(run) }, down: false }
    }

    /// The section of the weld that is `region` (in `plane`'s coordinates) turned a whole turn about
    /// the line through the plane's origin along `axis`: [`Section::ring`]'s, the ring not needed.
    #[must_use]
    pub fn turned(plane: &Plane, region: &Region2, axis: Vec2) -> Self {
        Self { plane: *plane, regions: vec![region.clone()], run: Run::Ring { origin: Vec2::new(0.0, 0.0), axis }, down: false }
    }

    /// The section of the weld that is `region` (in `plane`'s coordinates) swept along `path`, which starts
    /// in the plane and leaves it along its normal: [`Section::swept`]'s, the weld not needed.
    #[must_use]
    pub fn along(plane: &Plane, region: &Region2, path: Vec<PathSeg>) -> Self {
        Self { plane: *plane, regions: vec![region.clone()], run: Run::Swept { path }, down: false }
    }

    /// The section of `weld`, a weld swept along `path` (lines and arcs, as the kernel's bead
    /// runs round a foot's corners), cut by `frame`'s plane placed at `root`, the joint's root
    /// where the path starts; only the region at the root (the plane may cut the weld again
    /// further on). `path` leaves the plane along its normal.
    ///
    /// # Errors
    /// [`PassRefusal::Invalid`] for no path or no section at the root; the kernel's errors
    /// otherwise.
    pub fn swept(weld: &Body, frame: &Plane, root: Vec3, path: Vec<PathSeg>, margin: f64) -> Result<Self> {
        if path.is_empty() {
            return bad("a swept weld with no path");
        }
        let plane = Plane { origin: root, x: frame.x, y: frame.y };
        let at_root = |r: &Region2| {
            let reach = |d: Vec2| affine::region_extent_along(r, d, 1e-9).is_some_and(|(lo, hi)| lo <= margin && hi >= -margin);
            reach(Vec2::new(1.0, 0.0)) && reach(Vec2::new(0.0, 1.0))
        };
        let regions: Vec<Region2> = plane_section_regions(weld, &plane, 1e-6)?.into_iter().filter(at_root).collect();
        if regions.is_empty() {
            return bad("a swept weld with no section at its root");
        }
        Ok(Self { plane, regions, run: Run::Swept { path }, down: false })
    }

    /// This section laid in `plane` instead, its regions as they are in their own coordinates:
    /// read inside a swept weld whose section is the same all along, and laid where its path
    /// starts.
    #[must_use]
    pub fn placed(self, plane: Plane) -> Self {
        Self { plane, ..self }
    }

    /// This ring's section run only `sweep` (radians) round its axis, from `plane` on the way its
    /// normal points: a length of a ring that starts there, its regions as they are in their own
    /// coordinates (`plane` turned about the axis from the one read). Any other run is laid in `plane`.
    #[must_use]
    pub fn part_way(self, plane: Plane, sweep: f64) -> Self {
        let run = match self.run {
            Run::Ring { origin, axis } => Run::Arc { origin, axis, sweep },
            run => run,
        };
        Self { plane, run, ..self }
    }

    /// The section of `weld`, a ring round the axis through `origin` along `axis` (coordinates
    /// in `plane`, which holds the axis), on the side of the axis `out` (a direction in `plane`)
    /// points to.
    ///
    /// # Errors
    /// [`PassRefusal::Invalid`] for an axis or a side of no length, or no section on that side;
    /// the kernel's errors otherwise.
    pub fn ring(weld: &Body, plane: &Plane, origin: Vec2, axis: Vec2, out: Vec2) -> Result<Self> {
        let unit = |v: Vec2| {
            let len = v.length();
            (len > 1e-9).then(|| v / len)
        };
        let (Some(axis), Some(out)) = (unit(axis), unit(out)) else { return bad("a ring with an axis or a side of no length") };
        let from = cad_geom::section_points::leaning(origin, out);
        let regions: Vec<Region2> = plane_section_regions(weld, plane, 1e-6)?
            .into_iter()
            .filter(|r| affine::region_extent_along(r, out, 1e-9).is_some_and(|(lo, _)| lo >= from - 1e-6))
            .collect();
        if regions.is_empty() {
            return bad("a ring with no section on its side of the axis");
        }
        Ok(Self { plane: *plane, regions, run: Run::Ring { origin, axis }, down: false })
    }

    /// The part of this section above the level `root` (`up`) or below it: one side of a groove
    /// welded from both faces of the plates, whose passes are laid from the root out to that
    /// side's face.
    ///
    /// # Errors
    /// [`PassRefusal::Invalid`] where the section has nothing on that side; the kernel's errors
    /// otherwise.
    pub fn half(&self, root: f64, up: bool) -> Result<Self> {
        if let Run::Drifting { places, flat } = &self.run {
            return self.halves(places, *flat, root, up);
        }
        let ([x0, x1], [y0, y1]) = (extent(&self.regions, Vec2::new(1.0, 0.0))?, extent(&self.regions, Vec2::new(0.0, 1.0))?);
        if !(root > y0 && root < y1) {
            return bad("a groove whose root is not between its two faces");
        }
        let (lo, hi) = if up { (root, y1 + 1.0) } else { (y0 - 1.0, root) };
        let regions = planar_regions_boolean(&self.regions, &[rectangle([x0 - 1.0, lo], [x1 + 1.0, hi])], BoolOp::Intersect, TOL)?;
        if regions.is_empty() {
            return bad("a groove with nothing on one side of its root");
        }
        Ok(Self { regions, down: !up, ..self.clone() })
    }

    /// The body of the whole section: a weld, or one side of it, laid in one pass.
    ///
    /// # Errors
    /// The kernel's errors.
    pub fn body(&self) -> Result<Body> {
        if let Run::Drifting { places, .. } = &self.run {
            return self.body_along(places);
        }
        self.body_of(&self.regions)
    }

    /// Whether the point `at` (in the model; along a straight weld, anywhere along it) lies
    /// within `margin` of the section's box in its plane: the bead lies at that joint.
    #[must_use]
    pub fn near(&self, at: Vec3, margin: f64) -> bool {
        let Vec2 { x: u, y: v } = self.plane.to_local(at);
        match (extent(&self.regions, Vec2::new(1.0, 0.0)), extent(&self.regions, Vec2::new(0.0, 1.0))) {
            (Ok([x0, x1]), Ok([y0, y1])) => u >= x0 - margin && u <= x1 + margin && v >= y0 - margin && v <= y1 + margin,
            _ => false,
        }
    }

    /// The longer leg of a fillet of this section: from its corner at `root` (in the model; along a
    /// straight weld, anywhere along it) to the farther toe. Where the section has no corner within
    /// `margin` of `root` (across a gap, against a bar's side), or `root` is not known, how far apart two of its corners are
    /// at most. `None` for a section with no corners.
    #[must_use]
    pub fn longer_leg(&self, root: Option<Vec3>, margin: f64) -> Option<f64> {
        use cad_geom::profile::Seg2Geom as _;
        use cad_geom::vec_geom::Vec2Geom as _;
        let (o, x, y) = (self.plane.origin, self.plane.x, self.plane.y);
        let in_plane = |p: Vec3| Vec2::new(cad_geom::about_line::lean(p - o, x), cad_geom::about_line::lean(p - o, y));
        let corners: Vec<Vec2> = self.regions.iter().flat_map(|r| r.outer.segs.iter().map(|s| s.start())).collect();
        let farthest = |p: Vec2| corners.iter().map(|&q| p.dist(q)).reduce(f64::max);
        match root.map(in_plane).filter(|&root| corners.iter().any(|&p| p.dist(root) <= margin)) {
            Some(root) => farthest(root),
            None => corners.iter().filter_map(|&p| farthest(p)).reduce(f64::max),
        }
    }

    /// The lowest and the highest level the layers are laid between: the section's own, but where a blended face comes round
    /// onto a part, that face's middle; the toe that runs out beyond it is no height to weld. (What runs to a point at the
    /// plane's origin is the root of a flare groove, no toe.)
    fn levels(&self) -> Result<[f64; 2]> {
        use cad_geom::profile::Seg2Geom as _;
        let [y0, y1] = extent(&self.regions, Vec2::new(0.0, 1.0))?;
        let mut levels = [y0, y1];
        for segs in self.regions.iter().map(|r| &r.outer.segs) {
            let next = segs.iter().cycle().skip(1);
            let toes = segs.iter().zip(next).filter(|(_, t)| t.start().length() > READ_OFF);
            for [tip, middle] in toes.filter_map(|(s, t)| cad_geom::blended_curve::run_out(s, t)) {
                if tip >= y1 - TOL {
                    levels[1] = middle;
                } else if tip <= y0 + TOL {
                    levels[0] = middle;
                }
            }
        }
        Ok(levels)
    }

    /// Whether the weld runs along a straight line, so that no place along it reaches another: passes
    /// apart in the section are then apart all along. Where a run turns, one pass may meet another
    /// across the inside of the turn.
    pub fn runs_straight(&self) -> bool {
        matches!(self.run, Run::Straight { .. } | Run::Shaped { .. })
    }

    /// The section's height (along y, [`Section::levels`]), its width (along x) and its area; each the largest it is along
    /// walls that drift.
    ///
    /// # Errors
    /// [`PassRefusal::Invalid`] for a section of no regions or one the kernel cannot measure.
    pub fn size(&self) -> Result<(f64, f64, f64)> {
        if let Run::Drifting { places, .. } = &self.run {
            return self.largest(places);
        }
        let ([x0, x1], [y0, y1]) = (extent(&self.regions, Vec2::new(1.0, 0.0))?, self.levels()?);
        Ok((y1 - y0, x1 - x0, regions_area(&self.regions)?))
    }

    /// The passes of this section laid out as `layout` (passes per layer, root first), kept
    /// outside `parts`; with no `parts`, kept to the weld itself ([`weld_passes`]).
    ///
    /// # Errors
    /// As [`weld_passes`]'s.
    pub fn passes(&self, parts: &[&Body], layout: &[u32]) -> Result<Vec<Pass>> {
        let _span = solidcraft_profile::span("weld", "passes");
        check_layout(layout)?;
        if let Run::Drifting { places, flat } = &self.run {
            return self.passes_along(places, *flat, parts, layout);
        }
        // each pass is a body of its own, so they are made side by side (a round groove's took 50
        // to 60 ms each, one after another), and so are their boxes, which are kept with them: every
        // step after this one asks for them
        let sections = self.cells(parts, layout)?;
        let made = map_on_threads(&sections, 16, |(_, section)| {
            let body = self.body_of(section)?;
            let _ = body.exact_bounds();
            Ok::<Body, PassRefusal>(body)
        });
        let mut passes = Vec::with_capacity(sections.len());
        for (k, ((layer, _), body)) in sections.iter().zip(made).enumerate() {
            let body = body.ok_or(PassRefusal::Invalid("a pass the kernel did not make"))??;
            passes.push(Pass { layer: *layer, number: k + 1, body });
        }
        Ok(passes)
    }

    /// The layer and the section of each pass of [`Section::passes`], root first.
    fn cells(&self, parts: &[&Body], layout: &[u32]) -> Result<Vec<(usize, Vec<Region2>)>> {
        let ([x0, x1], [y0, y1]) = (extent(&self.regions, Vec2::new(1.0, 0.0))?, extent(&self.regions, Vec2::new(0.0, 1.0))?);
        let (dx, dy) = (x1 - x0, y1 - y0);
        if !(dx > 0.0 && dy > 0.0) {
            return bad("a weld with no extent in its frame");
        }
        // the room round the weld: a rectangle well past it, less the parts' sections; with
        // none, the weld's section itself
        let room = if parts.is_empty() {
            self.regions.clone()
        } else {
            let mut room = vec![rectangle([x0 - dx, y0 - dy], [x1 + dx, y1 + dy])];
            for part in parts {
                let cut = plane_section_regions(part, &self.plane, 1e-6)?;
                if !cut.is_empty() {
                    room = planar_regions_boolean(&room, &cut, BoolOp::Cut, TOL)?;
                }
            }
            if room.is_empty() {
                return bad("parts that leave no room round the weld");
            }
            room
        };
        let [from, to] = self.levels()?;
        let height = (to - from) / layout.len() as f64;
        let lost = || PassRefusal::Invalid("a pass the kernel did not make");
        // The layers, then the beads, then what the later ones leave of each: none of a lot asks for another of it, so
        // each lot is worked out side by side (36 passes took some 150 booleans of sections one after another, 2 s), and
        // the refusal given is the first in the order they are laid.
        let levels: Vec<[f64; 2]> = (0..layout.len())
            .map(|j| {
                let (near, far) = (j as f64 * height, (j + 1) as f64 * height);
                let [ya, yb] = if self.down { [to - far, to - near] } else { [from + near, from + far] };
                // (a toe's run-out goes with the layer at its end)
                [if ya <= from + TOL { y0 } else { ya }, if yb >= to - TOL { y1 } else { yb }]
            })
            .collect();
        let widths = map_on_threads(&levels, 16, |&[ya, yb]| -> Result<[f64; 2]> {
            let slab = rectangle([x0 - 1.0, ya], [x1 + 1.0, yb]);
            let layer = planar_regions_boolean(&self.regions, &[slab], BoolOp::Intersect, TOL)?;
            if layer.is_empty() {
                return bad("a layer the weld does not reach");
            }
            extent(&layer, Vec2::new(1.0, 0.0))
        });
        // each bead's layer and its ellipse: centre and semi-axes
        let mut ellipses: Vec<(usize, [f64; 2], [f64; 2])> = Vec::new();
        let mut refused = None;
        for (j, ((&m, &[ya, yb]), reach)) in layout.iter().zip(&levels).zip(widths).enumerate() {
            let [lx0, lx1] = match reach.unwrap_or_else(|| Err(lost())) {
                Ok(reach) => reach,
                Err(why) => {
                    refused = Some(why);
                    break;
                }
            };
            let width = (lx1 - lx0) / f64::from(m);
            for i in 0..m {
                let (hx, hy) = (SQRT_2 * width / 2.0, SQRT_2 * (yb - ya) / 2.0);
                let (cx, cy) = (lx0 + (f64::from(i) + 0.5) * width, (ya + yb) / 2.0);
                ellipses.push((j, [cx, cy], [hx, hy]));
            }
        }
        let laid = map_on_threads(&ellipses, 16, |&(_, c, r)| planar_regions_boolean(&room, &[ellipse(c, r)], BoolOp::Intersect, TOL));
        // each bead's layer, section and its ellipse's box (x from, x to, y from, y to)
        let mut beads: Vec<(usize, Vec<Region2>, [f64; 4])> = Vec::with_capacity(ellipses.len());
        for (&(j, [cx, cy], [hx, hy]), bead) in ellipses.iter().zip(laid) {
            let bead = bead.ok_or_else(lost)??;
            if bead.is_empty() {
                return Err(PassRefusal::Covered { number: beads.len() + 1 });
            }
            beads.push((j, bead, [cx - hx, cx + hx, cy - hy, cy + hy]));
        }
        // (a layer refused after the beads of the layers before it)
        if let Some(why) = refused {
            return Err(why);
        }
        // Each bead less the beads laid after it, so no material is counted twice (the passes add
        // up to the weld). Only beads whose ellipses can meet are cut: in its own layer its
        // neighbour, in the next layer the ones over it.
        let apart = |a: &[f64; 4], b: &[f64; 4]| a[1] <= b[0] || b[1] <= a[0] || a[3] <= b[2] || b[3] <= a[2];
        let places: Vec<usize> = (0..beads.len()).collect();
        let cut = map_on_threads(&places, 16, |&k| -> Result<(usize, Vec<Region2>)> {
            let (layer, bead, reach) = beads.get(k).ok_or_else(lost)?;
            let mut section = bead.clone();
            for (_, later, later_reach) in beads.iter().skip(k + 1) {
                if apart(reach, later_reach) {
                    continue;
                }
                section = planar_regions_boolean(&section, later, BoolOp::Cut, TOL)?;
                if section.is_empty() {
                    return Err(PassRefusal::Covered { number: k + 1 });
                }
            }
            Ok((*layer, section))
        });
        cut.into_iter().map(|section| section.unwrap_or_else(|| Err(lost()))).collect()
    }

    /// The body a pass's section `regions` makes, run as the weld runs.
    fn body_of(&self, regions: &[Region2]) -> Result<Body> {
        let joined = |made: Vec<Body>| {
            let mut made = made.into_iter();
            let first = made.next().ok_or(PassRefusal::Invalid("a pass the kernel did not make"))?;
            made.try_fold(first, |all, b| solidcraft_kernel::boolean(&all, &b, BoolOp::Union)?.ok_or(PassRefusal::Invalid("a pass of no material")))
        };
        match &self.run {
            Run::Straight { from, to, trim: None } => Ok(extrude_planar_regions(&self.plane, regions, *from, *to)?),
            Run::Straight { from, to, trim: Some(weld) } => {
                // (a rounded end's surface is one the boolean cannot classify the passes against:
                // "a classification found 0 nearest points on the face's surface", pg2-5c probe 1;
                // that weld runs as `Shaped`)
                let long = extrude_planar_regions(&self.plane, regions, *from, *to)?;
                solidcraft_kernel::boolean(&long, weld, BoolOp::Intersect)?.ok_or(PassRefusal::Invalid("a pass cut away by the weld's ends"))
            }
            Run::Shaped { from, to, ends } => {
                let [start, end] = [*from, *to].map(|off| self.plane.offset(off));
                let path = [PathSeg::Line { a: start.origin, b: end.origin }];
                let piece = |r: &Region2| {
                    sweep_smooth(&start, r, &path, PLANAR_FIT_TOL, *ends)?
                        .ok_or_else(|| KernelError::Failed("a pass the kernel does not sweep to a rounded end".to_owned()))
                };
                joined(regions.iter().map(piece).collect::<std::result::Result<Vec<Body>, KernelError>>()?)
            }
            Run::Drifting { .. } => bad("a drifting weld's section at one place makes no body"),
            Run::Ring { origin, axis } => joined(revolve(&self.plane, regions, *origin, *axis, TAU)?),
            Run::Arc { origin, axis, sweep } => joined(revolve(&self.plane, regions, *origin, *axis, *sweep)?),
            Run::Floating { from, run } => {
                let mut made = Vec::new();
                for region in regions {
                    let bodies = run.pass(&turned_axes(region, &self.plane, from));
                    made.extend(bodies.map_err(|e| KernelError::Failed(e.to_string()))?);
                }
                joined(made)
            }
            Run::Swept { path } => {
                joined(regions.iter().map(|r| sweep_with(&self.plane, r, path, &SweepOptions::default())).collect::<std::result::Result<_, _>>()?)
            }
        }
    }
}

/// `region`, in the coordinates of `from`, in those of `to`: one plane, its axes turned about its origin.
fn turned_axes(region: &Region2, from: &Plane, to: &Plane) -> Region2 {
    use cad_geom::profile::{ArcMap, Seg2Geom as _};
    use cad_geom::{about_line::lean, section_points::leaning};
    let [x, y] = [to.x, to.y].map(|axis| Vec2::new(lean(from.x, axis), lean(from.y, axis)));
    let map = |p: Vec2| Vec2::new(leaning(p, x), leaning(p, y));
    let turned = |l: &Loop2| Loop2 { segs: l.segs.iter().map(|s| s.mapped(map, ArcMap::rigid(map))).collect() };
    Region2 { outer: turned(&region.outer), holes: region.holes.iter().map(turned).collect() }
}

/// How far `regions` reach along the unit `d`, from and to.
fn extent(regions: &[Region2], d: Vec2) -> Result<[f64; 2]> {
    let mut reach = [f64::INFINITY, f64::NEG_INFINITY];
    for r in regions {
        let (lo, hi) = affine::region_extent_along(r, d, 1e-9).ok_or(PassRefusal::Invalid("a section the kernel cannot measure"))?;
        reach = [reach[0].min(lo), reach[1].max(hi)];
    }
    if reach[0] > reach[1] {
        return bad("a weld with no section in its frame");
    }
    Ok(reach)
}

/// The area of `regions`, their holes taken off.
fn regions_area(regions: &[Region2]) -> Result<f64> {
    let mut area = 0.0;
    for r in regions {
        for (k, lp) in std::iter::once(&r.outer).chain(&r.holes).enumerate() {
            let a = affine::loop_signed_area(lp)?.value.abs();
            area += if k == 0 { a } else { -a };
        }
    }
    Ok(area)
}

/// The rectangle from corner `lo` to corner `hi`.
fn rectangle(lo: [f64; 2], hi: [f64; 2]) -> Region2 {
    let p = [[lo[0], lo[1]], [hi[0], lo[1]], [hi[0], hi[1]], [lo[0], hi[1]]].map(|[x, y]| Vec2::new(x, y));
    Region2 { outer: Loop2::polygon(&p), holes: Vec::new() }
}

/// The ellipse about `c` of semi-axes `r` (along x, along y), exact: four conic quarters.
fn ellipse(c: [f64; 2], r: [f64; 2]) -> Region2 {
    let at = |k: usize| [(1.0, 0.0), (0.0, 1.0), (-1.0, 0.0), (0.0, -1.0)][k % 4];
    let segs = (0..4)
        .map(|k| {
            let ((ca, sa), (cb, sb)) = (at(k), at(k + 1));
            let p = |cos: f64, sin: f64| Vec2::new(c[0] + r[0] * cos, c[1] + r[1] * sin);
            // a quarter's control point is where the tangents at its ends meet
            Seg2::Conic { a: p(ca, sa), apex: p(ca + cb, sa + sb), b: p(cb, sb), w: std::f64::consts::FRAC_1_SQRT_2 }
        })
        .collect();
    Region2 { outer: Loop2 { segs }, holes: Vec::new() }
}

/// `weld` in `frame`'s own coordinates.
fn in_frame(weld: &Body, frame: &Plane) -> Result<Body> {
    let n = frame.normal();
    let row = |v: Vec3| [v.x, v.y, v.z, 0.0];
    let to_model = [row(frame.x), row(frame.y), row(n), [frame.origin.x, frame.origin.y, frame.origin.z, 1.0]];
    Ok(transform_matrix(weld, affine::inverse(&to_model)?)?)
}

/// The passes of the weld `weld` laid out as `layout` (passes per layer, root first), the weld
/// read in `frame` (see the module's notes), kept outside `parts`; with no `parts`, kept to the
/// weld itself. The weld and the parts are never changed.
///
/// # Errors
///
/// [`PassRefusal::Invalid`] for a layout out of range ([`check_layout`]), a frame the kernel
/// cannot place, a weld with no extent or not running straight along the frame, a layer the weld
/// does not reach, or parts that leave no room round the weld; [`PassRefusal::Covered`]; the
/// errors of the kernel calls otherwise.
pub fn weld_passes(weld: &Body, frame: &Plane, parts: &[&Body], layout: &[u32]) -> Result<Vec<Pass>> {
    check_layout(layout)?;
    Section::straight(weld, frame)?.passes(parts, layout)
}

#[cfg(test)]
#[path = "weld_passes_tests.rs"]
mod tests;
