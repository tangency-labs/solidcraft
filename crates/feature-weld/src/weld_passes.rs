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
//! is laid out in its middle's section, each pass then cut to the weld; with rounded ends that
//! cut is refused by the kernel's boolean, and the weld is drawn whole.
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
//! it other than at a straight weld's ends, is drawn whole.

use std::f64::consts::{SQRT_2, TAU};

use cad_values::{Loop2, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_geom::PlaneGeom;
use solidcraft_kernel::affine::region_extent_along;
use solidcraft_kernel::profiles;
use solidcraft_kernel::{
    Body, BoolOp, KernelError, PathSeg, SweepOptions, affine, extrude_planar_regions, planar_regions_boolean, plane_section_regions, revolve,
    sweep_with, transform_matrix,
};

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

/// One pass's section in its weld's plane ([`Section::pass_sections`]): its layer (0 the root),
/// its number (1 the root pass, counting layer by layer) and its regions.
#[derive(Debug, Clone)]
pub struct PassSection {
    pub layer: usize,
    pub number: usize,
    pub regions: Vec<Region2>,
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
    /// each pass is cut to (its ends tapered or rounded).
    Straight { from: f64, to: f64, trim: Option<Box<Body>> },
    /// A whole turn about the line through `origin` along `axis` (plane coordinates).
    Ring { origin: Vec2, axis: Vec2 },
    /// Swept along `path`, which starts in the plane and leaves it along its normal.
    Swept { path: Vec<PathSeg> },
}

/// A weld's section in the plane its passes are laid out in (x across the joint, y up out of it,
/// as the module's notes read the frame), and how it runs.
#[derive(Debug, Clone)]
pub struct Section {
    plane: Plane,
    regions: Vec<Region2>,
    run: Run,
}

impl Section {
    /// The section of a weld that is the prism `region` (in `frame`'s coordinates) extruded from
    /// `along[0]` to `along[1]` along the frame's normal: [`Section::straight`]'s, taken as given
    /// with no body cut or measured.
    #[must_use]
    pub fn prism(frame: &Plane, region: &Region2, along: [f64; 2]) -> Self {
        let mid = (along[0] + along[1]) / 2.0;
        let run = Run::Straight { from: along[0] - mid, to: along[1] - mid, trim: None };
        Self { plane: frame.offset(mid), regions: vec![region.clone()], run }
    }

    /// The plane the section lies in.
    #[must_use]
    pub fn plane(&self) -> &Plane {
        &self.plane
    }

    /// The section's regions, in its plane's coordinates.
    #[must_use]
    pub fn regions(&self) -> &[Region2] {
        &self.regions
    }

    /// The section of `weld`, a weld running straight along `frame`'s normal, half way along it.
    ///
    /// # Errors
    /// [`PassRefusal::Placement`] for a frame the kernel cannot place; [`PassRefusal::Invalid`]
    /// for a weld with no extent, or one whose section is not the same all along (its volume is
    /// not the section's area times its length: it does not run straight along the frame); the
    /// kernel's errors otherwise.
    pub fn straight(weld: &Body, frame: &Plane) -> Result<Self> {
        let w = in_frame(weld, frame)?;
        let bb = w.exact_bounds()?;
        let (z0, z1) = (bb.min.z, bb.max.z);
        if !(z1 > z0 && z0.is_finite()) {
            return bad("a weld with no extent in its frame");
        }
        let (n, mid) = (frame.normal(), (z0 + z1) / 2.0);
        let o = frame.origin;
        let plane = Plane { origin: Vec3::new(o.x + n.x * mid, o.y + n.y * mid, o.z + n.z * mid), x: frame.x, y: frame.y };
        let mut section =
            Self { regions: plane_section_regions(weld, &plane, 1e-6)?, plane, run: Run::Straight { from: z0 - mid, to: z1 - mid, trim: None } };
        let volume = w.volume_at(1e-9).ok_or(PassRefusal::Invalid("a weld whose volume the kernel cannot measure"))?;
        let (_, _, area) = section.size()?;
        // (a bead the kernel fits is held to the weld's fit tolerance: 2e-5 of it measured on a
        // ring round a stud; tapered or rounded ends take a far larger share)
        let fit = 1e-4 * volume.abs().max(1e-9);
        if (area * (z1 - z0) - volume).abs() <= fit {
            return Ok(section);
        }
        // tapered or rounded ends: less than the middle's section all along, and that section
        // the same a quarter of the way in from each end; each pass is then cut to the weld
        if volume < area * (z1 - z0) - fit && [0.25, 0.75].iter().all(|k| section.same_at(weld, n, (z0 + (z1 - z0) * k) - mid, area)) {
            section.run = Run::Straight { from: z0 - mid, to: z1 - mid, trim: Some(Box::new(weld.clone())) };
            return Ok(section);
        }
        bad("a weld that does not run straight along its frame")
    }

    /// Whether `weld`'s section `off` along `n` from this section's plane has its area `area`
    /// and its box, to the weld's fit tolerance.
    fn same_at(&self, weld: &Body, n: Vec3, off: f64, area: f64) -> bool {
        let o = self.plane.origin;
        let plane = Plane { origin: Vec3::new(o.x + n.x * off, o.y + n.y * off, o.z + n.z * off), ..self.plane };
        let Ok(regions) = plane_section_regions(weld, &plane, 1e-6) else { return false };
        let boxes = |r: &[Region2]| Some([extent(r, Vec2::new(1.0, 0.0)).ok()?, extent(r, Vec2::new(0.0, 1.0)).ok()?]);
        match (regions_area(&regions), boxes(&self.regions), boxes(&regions)) {
            (Ok(a), Some(b0), Some(b1)) => {
                (a - area).abs() <= 1e-4 * area.abs().max(1e-9) && b0.iter().flatten().zip(b1.iter().flatten()).all(|(p, q)| (p - q).abs() <= 1e-4)
            }
            _ => false,
        }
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
        Ok(Self { plane, regions, run: Run::Swept { path } })
    }

    /// This section laid in `plane` instead, its regions as they are in their own coordinates:
    /// read inside a swept weld whose section is the same all along, and laid where its path
    /// starts.
    #[must_use]
    pub fn placed(self, plane: Plane) -> Self {
        Self { plane, ..self }
    }

    /// This section with `regions` in its plane instead: laid out turned, say.
    #[must_use]
    pub fn with_regions(self, regions: Vec<Region2>) -> Self {
        Self { regions, ..self }
    }

    /// The section's box: its lower-left and its upper-right corner.
    ///
    /// # Errors
    /// [`PassRefusal::Invalid`] for a section the kernel cannot measure.
    pub fn corners(&self) -> Result<[Vec2; 2]> {
        let ([x0, x1], [y0, y1]) = (extent(&self.regions, Vec2::new(1.0, 0.0))?, extent(&self.regions, Vec2::new(0.0, 1.0))?);
        Ok([Vec2::new(x0, y0), Vec2::new(x1, y1)])
    }

    /// `part` cut by the section's plane, kept to the box from `window[0]` to `window[1]` in it.
    ///
    /// # Errors
    /// The kernel's.
    pub fn part_within(&self, part: &Body, window: [Vec2; 2]) -> Result<Vec<Region2>> {
        let cut = plane_section_regions(part, &self.plane, 1e-6)?;
        if cut.is_empty() {
            return Ok(cut);
        }
        let [lo, hi] = window;
        Ok(planar_regions_boolean(&cut, &[rectangle([lo.x, lo.y], [hi.x, hi.y])], BoolOp::Intersect, TOL)?)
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
            let len = (v.x * v.x + v.y * v.y).sqrt();
            (len > 1e-9).then(|| Vec2::new(v.x / len, v.y / len))
        };
        let (Some(axis), Some(out)) = (unit(axis), unit(out)) else { return bad("a ring with an axis or a side of no length") };
        let from = origin.x * out.x + origin.y * out.y;
        let regions: Vec<Region2> = plane_section_regions(weld, plane, 1e-6)?
            .into_iter()
            .filter(|r| affine::region_extent_along(r, out, 1e-9).is_some_and(|(lo, _)| lo >= from - 1e-6))
            .collect();
        if regions.is_empty() {
            return bad("a ring with no section on its side of the axis");
        }
        Ok(Self { plane: *plane, regions, run: Run::Ring { origin, axis } })
    }

    /// Whether the point `at` (in the model; along a straight weld, anywhere along it) lies
    /// within `margin` of the section's box in its plane: the bead lies at that joint.
    #[must_use]
    pub fn near(&self, at: Vec3, margin: f64) -> bool {
        let (o, x, y) = (self.plane.origin, self.plane.x, self.plane.y);
        let d = [at.x - o.x, at.y - o.y, at.z - o.z];
        let (u, v) = (d[0] * x.x + d[1] * x.y + d[2] * x.z, d[0] * y.x + d[1] * y.y + d[2] * y.z);
        match (extent(&self.regions, Vec2::new(1.0, 0.0)), extent(&self.regions, Vec2::new(0.0, 1.0))) {
            (Ok([x0, x1]), Ok([y0, y1])) => u >= x0 - margin && u <= x1 + margin && v >= y0 - margin && v <= y1 + margin,
            _ => false,
        }
    }

    /// The section's height (along y), its width (along x) and its area.
    ///
    /// # Errors
    /// [`PassRefusal::Invalid`] for a section of no regions or one the kernel cannot measure.
    pub fn size(&self) -> Result<(f64, f64, f64)> {
        let ([x0, x1], [y0, y1]) = (extent(&self.regions, Vec2::new(1.0, 0.0))?, extent(&self.regions, Vec2::new(0.0, 1.0))?);
        Ok((y1 - y0, x1 - x0, regions_area(&self.regions)?))
    }

    /// The passes of this section laid out as `layout` (passes per layer, root first), kept
    /// outside `parts`; with no `parts`, kept to the weld itself ([`weld_passes`]).
    ///
    /// # Errors
    /// As [`weld_passes`]'s.
    pub fn passes(&self, parts: &[&Body], layout: &[u32]) -> Result<Vec<Pass>> {
        let _span = solidcraft_profile::span("weld", "passes");
        let sections = self.pass_sections(parts, layout)?;
        sections.into_iter().map(|p| Ok(Pass { layer: p.layer, number: p.number, body: self.body_of(&p.regions)? })).collect()
    }

    /// [`Section::passes`] as sections in the weld's plane, no body made.
    ///
    /// # Errors
    /// As [`weld_passes`]'s, less those of making a body.
    pub fn pass_sections(&self, parts: &[&Body], layout: &[u32]) -> Result<Vec<PassSection>> {
        check_layout(layout)?;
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
        let height = dy / layout.len() as f64;
        // (the kernel notes the operations a result rests on by thread, and the ones below run on
        // threads of their own)
        solidcraft_kernel::result_versions::mark_family(solidcraft_kernel::result_versions::Family::Boolean);
        // each layer's from, to, and its beads' width and first edge
        let levels: Vec<(usize, u32)> = layout.iter().copied().enumerate().collect();
        let layers = each_on_threads(&levels, |&(j, m)| {
            let (ya, yb) = (y0 + j as f64 * height, y0 + (j + 1) as f64 * height);
            let slab = rectangle([x0 - 1.0, ya], [x1 + 1.0, yb]);
            let layer = planar_regions_boolean(&self.regions, &[slab], BoolOp::Intersect, TOL)?;
            if layer.is_empty() {
                return bad("a layer the weld does not reach");
            }
            let [lx0, lx1] = extent(&layer, Vec2::new(1.0, 0.0))?;
            Ok((lx0, (lx1 - lx0) / f64::from(m), (ya + yb) / 2.0))
        })?;
        // each bead's number, layer, and its ellipse: centre and half axes
        let mut ellipses: Vec<(usize, usize, [f64; 2], [f64; 2])> = Vec::new();
        for (&(j, m), (lx0, width, cy)) in levels.iter().zip(layers) {
            for i in 0..m {
                let (hx, hy) = (SQRT_2 * width / 2.0, SQRT_2 * height / 2.0);
                ellipses.push((ellipses.len() + 1, j, [lx0 + (f64::from(i) + 0.5) * width, cy], [hx, hy]));
            }
        }
        let beads = each_on_threads(&ellipses, |&(number, _, centre, half)| {
            let bead = planar_regions_boolean(&room, &[ellipse(centre, half)], BoolOp::Intersect, TOL)?;
            if bead.is_empty() { Err(PassRefusal::Covered { number }) } else { Ok(bead) }
        })?;
        // Each bead less the beads laid after it, so no material is counted twice (the passes add
        // up to the weld). Only beads whose ellipses can meet are cut: in its own layer its
        // neighbour, in the next layer the ones over it.
        let meet =
            |(a, r): ([f64; 2], [f64; 2]), (b, q): ([f64; 2], [f64; 2])| (0..2).all(|k| a[k] + r[k] > b[k] - q[k] && b[k] + q[k] > a[k] - r[k]);
        each_on_threads(&ellipses, |&(number, layer, centre, half)| {
            let mut regions = beads.get(number - 1).cloned().unwrap_or_default();
            for (&(_, later_layer, later_centre, later_half), later) in ellipses.iter().zip(&beads).skip(number) {
                if later_layer > layer + 1 {
                    break;
                }
                if !meet((centre, half), (later_centre, later_half)) {
                    continue;
                }
                regions = planar_regions_boolean(&regions, later, BoolOp::Cut, TOL)?;
                if regions.is_empty() {
                    return Err(PassRefusal::Covered { number });
                }
            }
            Ok(PassSection { layer, number, regions })
        })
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
                // that bead is drawn whole, with the notice)
                let long = extrude_planar_regions(&self.plane, regions, *from, *to)?;
                solidcraft_kernel::boolean(&long, weld, BoolOp::Intersect)?.ok_or(PassRefusal::Invalid("a pass cut away by the weld's ends"))
            }
            Run::Ring { origin, axis } => joined(revolve(&self.plane, regions, *origin, *axis, TAU)?),
            Run::Swept { path } => {
                joined(regions.iter().map(|r| sweep_with(&self.plane, r, path, &SweepOptions::default())).collect::<std::result::Result<_, _>>()?)
            }
        }
    }
}

/// `f` of each of `items`, in their order, beside each other on threads: each is a few planar
/// booleans or cuts that share nothing. One that fails, or whose thread is lost, is made again on this
/// thread, where the kernel keeps its failure's code for the caller.
///
/// # Errors
/// The first item's that has one.
pub(crate) fn each_on_threads<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> Result<R> + Sync) -> Result<Vec<R>> {
    let made = solidcraft_kernel::map_on_threads(items, 16, &f);
    made.into_iter().zip(items).map(|(made, item)| made.and_then(Result::ok).map_or_else(|| f(item), Ok)).collect()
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

/// How far apart the planar booleans' loop ends may lie and still close a loop (mm).
const LOOP_GAP: f64 = 1e-6;

/// [`weld_passes`] of the weld `weld`, which is the prism `section` (a region in `frame`'s
/// coordinates) extruded from `along[0]` to `along[1]` along the frame's normal, each pass then
/// kept to the weld: the same cells, ellipses and cuts, worked as exact planar region booleans in
/// the frame, and each pass extruded once (a section's boolean costs a fraction of a millisecond,
/// where each body boolean of the passes' spline walls costs about 100 ms).
///
/// The room round the weld drops out: a pass kept to the weld is (its ellipse less the later
/// ones') ∩ room ∩ weld, and with the weld clear of every part (checked: each part's boolean with
/// the weld, plane-faced bodies, leaves nothing) the weld lies in the room. Where a pass keeps
/// nothing of the weld, [`weld_passes`] may refuse it as covered: that case is left to it.
/// `Ok(Err(why))` where the weld enters a part, a pass keeps nothing, or the planar work fails:
/// the caller then takes [`weld_passes`].
///
/// # Errors
///
/// As [`weld_passes`].
pub fn prism_weld_passes(
    weld: &Body,
    section: &Region2,
    along: [f64; 2],
    frame: &Plane,
    parts: &[&Body],
    layout: &[u32],
) -> Result<std::result::Result<Vec<Pass>, String>> {
    check_layout(layout)?;
    let [z0, z1] = along;
    let (Some((x0, x1)), Some((y0, y1))) =
        (region_extent_along(section, Vec2::new(1.0, 0.0), LOOP_GAP), region_extent_along(section, Vec2::new(0.0, 1.0), LOOP_GAP))
    else {
        return Ok(Err("the weld's section has no extent the kernel reads".into()));
    };
    let (dx, dy) = (x1 - x0, y1 - y0);
    if !(dx > 0.0 && dy > 0.0 && z1 > z0) {
        return bad("a weld with no extent in its frame");
    }
    // the weld clear of every part, so it lies in the room round it (a touch leaves no volume)
    let clear = |part: &Body| -> std::result::Result<bool, String> {
        let size = weld.volume_at(1e-9).ok_or("the weld has no volume")?;
        Ok(match solidcraft_kernel::boolean(weld, part, BoolOp::Intersect).map_err(|e| e.to_string())? {
            Some(shared) => shared.volume_at(1e-9).ok_or("the overlap has no volume")? <= 1e-9 * size,
            None => true,
        })
    };
    for (k, part) in parts.iter().enumerate() {
        match clear(part) {
            Ok(true) => {}
            Ok(false) => return Ok(Err(format!("the weld enters part {k}"))),
            Err(e) => return Ok(Err(format!("the weld's boolean with part {k}: {e}"))),
        }
    }
    let planar = |a: &[Region2], b: &[Region2], op: BoolOp, what: &str| {
        planar_regions_boolean(a, b, op, LOOP_GAP).map_err(|e| format!("the planar boolean of {what}: {e}"))
    };
    let height = dy / layout.len() as f64;
    let mut beads: Vec<(usize, Vec<Region2>)> = Vec::new();
    for (j, &m) in layout.iter().enumerate() {
        let (ya, yb) = (y0 + j as f64 * height, y0 + (j + 1) as f64 * height);
        let layer = match planar(std::slice::from_ref(section), &[rectangle([x0 - 1.0, ya], [x1 + 1.0, yb])], BoolOp::Intersect, "a layer") {
            Ok(layer) => layer,
            Err(why) => return Ok(Err(why)),
        };
        let mut extent: Option<(f64, f64)> = None;
        for r in &layer {
            let Some((a, b)) = region_extent_along(r, Vec2::new(1.0, 0.0), LOOP_GAP) else {
                return Ok(Err(format!("layer {j} has no extent the kernel reads")));
            };
            extent = Some(extent.map_or((a, b), |(lo, hi)| (lo.min(a), hi.max(b))));
        }
        let Some((lx0, lx1)) = extent else {
            return bad("a layer the weld does not reach");
        };
        let width = (lx1 - lx0) / f64::from(m);
        for i in 0..m {
            let (hx, hy) = (width / 2.0, height / 2.0);
            let (cx, cy) = (lx0 + (f64::from(i) + 0.5) * width, (ya + yb) / 2.0);
            beads.push((j, vec![ellipse([cx, cy], [SQRT_2 * hx, SQRT_2 * hy])]));
        }
    }
    let mut passes = Vec::with_capacity(beads.len());
    for (k, (layer, bead)) in beads.iter().enumerate() {
        let mut cut = bead.clone();
        // a bead reaches only into its own layer's later cells and the next layer's
        for (later_layer, later) in beads.iter().skip(k + 1) {
            if *later_layer > layer + 1 {
                break;
            }
            cut = match planar(&cut, later, BoolOp::Cut, "a pass less a later one") {
                Ok(rest) => rest,
                Err(why) => return Ok(Err(why)),
            };
            if cut.is_empty() {
                return Ok(Err(format!("pass {} lies under the later ones", k + 1)));
            }
        }
        let kept = match planar(&cut, std::slice::from_ref(section), BoolOp::Intersect, "a pass and the weld") {
            Ok(kept) => kept,
            Err(why) => return Ok(Err(why)),
        };
        if kept.is_empty() {
            return Ok(Err(format!("pass {} keeps nothing of the weld", k + 1)));
        }
        match extrude_planar_regions(frame, &kept, z0, z1) {
            Ok(body) => passes.push(Pass { layer: *layer, number: k + 1, body }),
            Err(e) => return Ok(Err(format!("pass {}'s extrude: {e}", k + 1))),
        }
    }
    Ok(Ok(passes))
}

#[cfg(test)]
#[path = "weld_passes_tests.rs"]
mod tests;
