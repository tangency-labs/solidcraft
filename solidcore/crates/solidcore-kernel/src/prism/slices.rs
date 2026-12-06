//! A body's sections by a family of parallel planes, each one measured: its area, its perimeter,
//! its loops and islands, and the level along the planes' normal where each island starts (an
//! island with nothing of the section below it). The layers of an additive build are such a
//! family; so are the stations of any sweep of a body by a plane.
//!
//! Not upstream: SolidCraft's layer sections, built on the kernel's own plane section
//! ([`super::section::plane_section_regions`]), so the layers above compute no geometry
//! (docs/layers.md §1).
//!
//! References: Kulkarni & Dutta, "An accurate slicing procedure for layered manufacturing",
//! *Computer-Aided Design* 28(9), 1996 (slicing the exact surfaces rather than a tessellation);
//! Jamieson & Hacker, "Direct slicing of CAD models for rapid prototyping", *Rapid Prototyping
//! Journal* 1(2), 1995 (sections read from the B-rep at each layer). The length bound on a Bézier
//! (its chord below, its control polygon above) is Farin, *Curves and Surfaces for CAGD* (5th
//! ed.), §5 (the hodograph's Bernstein form); a conic arc with a positive weight is convex and lies
//! in the triangle of its control points, so the same two bound it.
//!
//! Deviations: none (no upstream counterpart). No recursion: a segment's length halves its spans on
//! an explicit stack of at most [`MAX_LENGTH_PIECES`] pieces; an island's start is found in at most
//! [`MAX_START_STEPS`] halvings.

#![allow(clippy::neg_cmp_op_on_partial_ord)] // NaN-refusing tests, kept as written

use super::profile::{gamma, halves, point_of, regions_overlap, to_world, Region2, Seg2, H2};
use super::section::plane_section_regions;
use crate::error::{Result, SolidError};
use crate::eval::Frame;
use crate::geom::vector3d::Point3;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Vec2};
use crate::topology::Brep;

const OP: &str = "prism::slices::slices_along";

/// The most levels one call sections.
pub const MAX_LEVELS: usize = 20_000;
/// The most island starts one call places by halving (the rest are given at their layer's
/// bracket).
pub const MAX_PLACED_STARTS: usize = 1_000;
/// The most halvings that place one island's start.
pub const MAX_START_STEPS: usize = 64;
/// The most pieces one segment's length halves its spans into.
pub const MAX_LENGTH_PIECES: usize = 1 << 16;
/// The relative width of the bound a segment's length is taken to.
pub const LENGTH_RELATIVE: f64 = 1e-7;

fn invalid(reason: &'static str) -> SolidError {
    SolidError::InvalidInput {
        operation: OP,
        reason,
    }
}

fn refused(reason: &'static str) -> SolidError {
    SolidError::Unsupported {
        operation: OP,
        reason,
    }
}

/// Where the planes lie, as levels along the frame's normal from its origin.
#[derive(Clone, Debug, PartialEq)]
pub enum Levels {
    /// `n` planes, one at the middle of each of `n` equal bands across the body's span.
    Count(usize),
    /// One plane at the middle of each band `step` thick from the body's lowest level up (the
    /// last band ends at its highest level), as an additive build's layers are.
    Step(f64),
    /// The levels given, in increasing order.
    At(Vec<f64>),
}

/// A value with a proved bound on its error: the exact value is in `[value - bound, value +
/// bound]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bounded {
    /// The value as computed.
    pub value: f64,
    /// The bound on its error.
    pub bound: f64,
}

/// One plane's section, measured.
#[derive(Clone, Debug, PartialEq)]
pub struct Slice {
    /// The plane's level along the normal.
    pub level: f64,
    /// The lower and upper level of the band the plane stands for (the plane's own level twice
    /// for [`Levels::At`]).
    pub band: [f64; 2],
    /// The section's regions (islands), in the frame's coordinates, in the section's canonical
    /// order.
    pub regions: Vec<Region2>,
    /// The section's area: its regions' summed.
    pub area: Bounded,
    /// The section's perimeter: the lengths of every loop, outer and hole, summed.
    pub perimeter: Bounded,
    /// Each region's area, in the order of [`Slice::regions`].
    pub region_areas: Vec<Bounded>,
    /// Each region's perimeter, in the order of [`Slice::regions`].
    pub region_perimeters: Vec<Bounded>,
    /// How many loops the section has, outer loops and holes.
    pub loops: usize,
}

/// Where along the normal an island starts: the lowest level of a region that shares no area
/// with any region of the slice below it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IslandStart {
    /// The slice the island is first seen in.
    pub slice: usize,
    /// The island's region in that slice.
    pub region: usize,
    /// The level the island starts at, within `level.bound`: the island is absent at
    /// `level.value - level.bound` (or that is the body's lowest level) and present just above
    /// `level.value + level.bound`.
    pub level: Bounded,
    /// The middle of the box of the island's lowest section found, in the frame's coordinates.
    pub at: Point2,
    /// [`IslandStart::at`] at the start's level, in the world.
    pub point: Point3,
}

/// A body's sections along a frame's normal.
#[derive(Clone, Debug, PartialEq)]
pub struct Slices {
    /// The body's lowest and highest level along the normal, as given.
    pub span: [f64; 2],
    /// Each plane's section, lowest first.
    pub slices: Vec<Slice>,
    /// Each island's start, lowest slice first.
    pub starts: Vec<IslandStart>,
}

/// The planes' levels and the band each stands for.
///
/// # Errors
///
/// `InvalidInput` for a span that is not finite and ordered, a count of zero, a step that is not
/// finite and positive, levels that are not finite or not increasing, or more than
/// [`MAX_LEVELS`] planes.
pub fn plan_levels(span: [f64; 2], levels: &Levels) -> Result<Vec<(f64, [f64; 2])>> {
    let [low, high] = span;
    if !(low.is_finite() && high.is_finite() && low <= high) {
        return Err(invalid("a span that is not finite and ordered"));
    }
    let width = high - low;
    let bands = |n: usize, step: f64| -> Vec<(f64, [f64; 2])> {
        (0..n)
            .map(|i| {
                #[allow(clippy::cast_precision_loss)] // i < MAX_LEVELS
                let lo = low + step * i as f64;
                let hi = (lo + step).min(high);
                (lo + (hi - lo) * 0.5, [lo, hi])
            })
            .collect()
    };
    match levels {
        Levels::Count(n) => {
            if *n == 0 || *n > MAX_LEVELS {
                return Err(invalid("a count of planes that is zero or too large"));
            }
            #[allow(clippy::cast_precision_loss)] // n <= MAX_LEVELS
            let step = width / *n as f64;
            Ok(bands(*n, step))
        }
        Levels::Step(step) => {
            if !(step.is_finite() && *step > 0.0) {
                return Err(invalid("a step that is not finite and positive"));
            }
            // a last band thinner than a billionth of a step is rounding of the span, not a band
            let count = (width / step - 1e-9).ceil().max(1.0);
            #[allow(clippy::cast_precision_loss)] // MAX_LEVELS is small
            if !(count <= MAX_LEVELS as f64) {
                return Err(invalid("more planes than the most one call sections"));
            }
            // a whole number in 1..=MAX_LEVELS (checked above)
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let n = count as usize;
            Ok(bands(n, *step))
        }
        Levels::At(at) => {
            if at.len() > MAX_LEVELS {
                return Err(invalid("more planes than the most one call sections"));
            }
            if at.iter().any(|l| !l.is_finite())
                || at.iter().zip(at.iter().skip(1)).any(|(a, b)| !(a < b))
            {
                return Err(invalid("levels that are not finite and increasing"));
            }
            Ok(at.iter().map(|&l| (l, [l, l])).collect())
        }
    }
}

/// `b`'s sections by planes parallel to `frame`, at the levels `levels` names across `span` (the
/// body's lowest and highest level along the frame's normal, measured from the frame's origin;
/// the caller reads it from the body's exact box in the frame), each measured, and the level
/// where each island starts.
///
/// Each section is the kernel's exact one ([`plane_section_regions`], loops joined within `tol`),
/// in the frame's own coordinates at every level, so the sections of two levels compare directly.
/// An island starts where a region of a slice shares no area with any region of the slice below
/// (every region of the lowest slice starts one): nothing of the body below holds it up, as an
/// additive build sees it. Its start is placed by halving the band between the two slices (from
/// the body's lowest level for the lowest slice), following the island down by overlap, until the
/// bracket is `level_tol` wide, [`MAX_START_STEPS`] halvings are spent, or the section refuses a
/// halving's plane (one within its tolerance of a face: the bracket so far is kept). Past
/// [`MAX_PLACED_STARTS`] starts, a start is given as the bracket of its two slices.
///
/// # Errors
///
/// `InvalidInput` for a `tol` or `level_tol` that is not finite and positive, a frame whose axes
/// are not orthonormal, and those of [`plan_levels`]; `Unsupported` for a region whose area or
/// perimeter is not measured (a malformed segment); those of [`plane_section_regions`] at any
/// level, the section's own refusal kept.
pub fn slices_along(
    k: &Kernel,
    b: &Brep,
    frame: &Frame,
    span: [f64; 2],
    levels: &Levels,
    tol: f64,
    level_tol: f64,
) -> Result<Slices> {
    if !(tol.is_finite() && tol > 0.0) {
        return Err(invalid("tol must be positive and finite"));
    }
    if !(level_tol.is_finite() && level_tol > 0.0) {
        return Err(invalid("level_tol must be positive and finite"));
    }
    if !super::profile::frame_is_orthonormal(frame) {
        return Err(invalid("a frame whose axes are not orthonormal"));
    }
    let plan = plan_levels(span, levels)?;
    let section_at = |level: f64| -> Result<Vec<Region2>> {
        let o = to_world(frame, Vec2::new(0.0, 0.0), level);
        let at = Frame {
            origin: [o.x, o.y, o.z],
            x_axis: frame.x_axis,
            y_axis: frame.y_axis,
        };
        plane_section_regions(k, b, &at, tol)
    };
    let mut slices: Vec<Slice> = Vec::new();
    for (level, band) in plan {
        let regions = section_at(level)?;
        slices.push(measure_slice(level, band, regions)?);
    }
    let mut starts: Vec<IslandStart> = Vec::new();
    for (i, slice) in slices.iter().enumerate() {
        let below = match i.checked_sub(1) {
            Some(j) => slices.get(j),
            None => None,
        };
        for (r, region) in slice.regions.iter().enumerate() {
            let held = match below {
                Some(s) => s.regions.iter().any(|q| share_area(q, region, tol)),
                None => false,
            };
            if held {
                continue;
            }
            let lo = below.map_or(span[0], |s| s.level);
            let place = starts.len() < MAX_PLACED_STARTS;
            let (level, at) = if place {
                place_start(&section_at, region, lo, slice.level, level_tol, tol)
            } else {
                (bracket(lo, slice.level), middle(region, tol))
            };
            starts.push(IslandStart {
                slice: i,
                region: r,
                level,
                at,
                point: to_world(frame, at, level.value),
            });
        }
    }
    Ok(Slices {
        span,
        slices,
        starts,
    })
}

/// Whether `a` and `b` (sections at two levels, in one frame) share area, an undecided answer
/// counting as sharing. First a point just inside each, off the middle of its first segment, is
/// placed in the other ([`in_material`]): inside settles it at once, as for the coincident sections
/// of a prism, which [`regions_overlap`]'s walk along their common boundary would take long over.
/// Else [`regions_overlap`] decides.
fn share_area(a: &Region2, b: &Region2, tol: f64) -> bool {
    for (x, y) in [(a, b), (b, a)] {
        if let Some(p) = just_inside(x, tol) {
            if in_material(std::slice::from_ref(y), p) == Some(true) {
                return true;
            }
        }
    }
    regions_overlap(a, b, tol) != Some(false)
}

/// A point in `region`'s material: the middle of its outer loop's first segment moved inward a
/// little (a hundred times `tol`), when the region holds it there.
fn just_inside(region: &Region2, tol: f64) -> Option<Point2> {
    let seg = region.outer.segs.first()?;
    let (p, t) = seg_point_tangent(seg, 0.5)?;
    let q = p + Vec2::new(-t.y, t.x) * (100.0 * tol);
    (in_material(std::slice::from_ref(region), q) == Some(true)).then_some(q)
}

fn bracket(lo: f64, hi: f64) -> Bounded {
    Bounded {
        value: lo + (hi - lo) * 0.5,
        bound: (hi - lo) * 0.5,
    }
}

/// The middle of `region`'s box in the frame (its outer loop's extent along each axis), or the
/// undefined point where the extent is not read.
fn middle(region: &Region2, tol: f64) -> Point2 {
    let x = region.extent_along(Vec2::new(1.0, 0.0), tol);
    let y = region.extent_along(Vec2::new(0.0, 1.0), tol);
    match (x, y) {
        (Some((x0, x1)), Some((y0, y1))) => Vec2::new(x0 + (x1 - x0) * 0.5, y0 + (y1 - y0) * 0.5),
        _ => Vec2::UNDEF,
    }
}

/// The start of the island `region` (present at `hi`), absent at `lo`: the band halved, the
/// island followed down through the region of each lower section that shares area with it.
fn place_start(
    section_at: &impl Fn(f64) -> Result<Vec<Region2>>,
    region: &Region2,
    mut lo: f64,
    mut hi: f64,
    level_tol: f64,
    tol: f64,
) -> (Bounded, Point2) {
    let mut track = region.clone();
    for _ in 0..MAX_START_STEPS {
        if !(hi - lo > level_tol) {
            break;
        }
        let mid = lo + (hi - lo) * 0.5;
        if !(lo < mid && mid < hi) {
            break; // the bracket is as narrow as its numbers
        }
        // a plane within the section's own tolerance of a face (the island's foot, most often)
        // is refused by the section: the halving ends there, with the bracket it has proved
        let Ok(probe) = section_at(mid) else {
            break;
        };
        let found = probe.into_iter().find(|q| share_area(q, &track, tol));
        match found {
            Some(q) => {
                hi = mid;
                track = q;
            }
            None => lo = mid,
        }
    }
    (bracket(lo, hi), middle(&track, tol))
}

/// The section at `level` measured: its area, its perimeter and its loops.
fn measure_slice(level: f64, band: [f64; 2], regions: Vec<Region2>) -> Result<Slice> {
    let mut region_areas = Vec::new();
    let mut region_perimeters = Vec::new();
    let mut loops = 0usize;
    for region in &regions {
        let a = region
            .signed_area()
            .map_err(|_| refused("a section region whose area is not measured"))?;
        region_areas.push(Bounded {
            value: a.value,
            bound: a.bound,
        });
        region_perimeters.push(region_perimeter(region)?);
        loops = loops.saturating_add(1 + region.holes.len());
    }
    let area = sum(&region_areas);
    let perimeter = sum(&region_perimeters);
    Ok(Slice {
        level,
        band,
        regions,
        area,
        perimeter,
        region_areas,
        region_perimeters,
        loops,
    })
}

/// The values summed, their bounds summed and the sum's own rounding added.
fn sum(parts: &[Bounded]) -> Bounded {
    let value: f64 = parts.iter().map(|p| p.value).sum();
    let size: f64 = parts.iter().map(|p| p.value.abs()).sum();
    let bound: f64 = parts.iter().map(|p| p.bound).sum::<f64>() + gamma(parts.len() + 1) * size;
    Bounded { value, bound }
}

/// The length of every loop of `region`, outer and holes, summed.
///
/// # Errors
///
/// `Unsupported` for a malformed segment or one whose length does not tighten within
/// [`MAX_LENGTH_PIECES`] pieces.
pub fn region_perimeter(region: &Region2) -> Result<Bounded> {
    let mut parts = Vec::new();
    for lp in region.loops() {
        for seg in &lp.segs {
            parts.push(
                seg_length(seg).ok_or_else(|| refused("a segment whose length is not measured"))?,
            );
        }
    }
    Ok(sum(&parts))
}

/// The length of `seg` with a proved bound: a line's and an arc's in closed form; a Bézier's or a
/// conic's between its chords and its control polygons, the spans halved until the two agree to
/// [`LENGTH_RELATIVE`], the value taken as two thirds of the chords and one of the polygons. `None` for a malformed segment or one that does not tighten within
/// [`MAX_LENGTH_PIECES`] pieces.
#[must_use]
pub fn seg_length(seg: &Seg2) -> Option<Bounded> {
    match *seg {
        Seg2::Line { a, b } => {
            let value = det::hypot(b.x - a.x, b.y - a.y);
            value.is_finite().then_some(Bounded {
                value,
                bound: 4.0 * f64::EPSILON * value,
            })
        }
        Seg2::Arc { radius, sweep, .. } => {
            let value = (radius * sweep).abs();
            (value.is_finite() && radius >= 0.0).then_some(Bounded {
                value,
                bound: 4.0 * f64::EPSILON * value,
            })
        }
        Seg2::Conic { w, .. } if !(w.is_finite() && w > 0.0) => None,
        _ => {
            let spans = seg.spans()?;
            let (mut lo, mut hi) = (0.0_f64, 0.0_f64);
            let mut stack: Vec<Vec<H2>> = spans;
            let mut pieces = 0usize;
            while let Some(span) = stack.pop() {
                let (chord, polygon) = chord_and_polygon(&span)?;
                if polygon - chord <= LENGTH_RELATIVE * polygon.max(f64::MIN_POSITIVE) {
                    lo += chord;
                    hi += polygon;
                    continue;
                }
                pieces = pieces.checked_add(1)?;
                if pieces > MAX_LENGTH_PIECES {
                    return None;
                }
                let (left, right) = halves(&span);
                // the right half below the left on the stack: the left is taken first
                stack.push(right);
                stack.push(left);
            }
            let rounding = gamma(pieces.saturating_mul(4).saturating_add(8)) * hi;
            // (2 chord + polygon) / 3 cancels the leading term of both errors (for a circular
            // arc of angle θ the error falls from O(θ²) to O(θ⁴)); the bound is still the bracket
            let value = (2.0 * lo + hi) / 3.0;
            let bound = (hi - value).max(value - lo) + rounding;
            (value.is_finite() && bound.is_finite()).then_some(Bounded { value, bound })
        }
    }
}

/// A span's chord (first to last point) and its control polygon's length, its points projected
/// from their homogeneous form. `None` for a weight that is not positive or a point not finite.
fn chord_and_polygon(span: &[H2]) -> Option<(f64, f64)> {
    if span.iter().any(|q| !(q[2] > 0.0)) {
        return None;
    }
    let points: Vec<Point2> = span.iter().map(|q| point_of(*q)).collect();
    if points.iter().any(|p| !(p.x.is_finite() && p.y.is_finite())) {
        return None;
    }
    let (first, last) = (points.first()?, points.last()?);
    let chord = det::hypot(last.x - first.x, last.y - first.y);
    let polygon: f64 = points
        .iter()
        .zip(points.iter().skip(1))
        .map(|(a, b)| det::hypot(b.x - a.x, b.y - a.y))
        .sum();
    Some((chord, polygon.max(chord)))
}

// ---- measures of one section: narrow stretches, gaps, sharp corners, reach past the one below ----

/// The most boundary samples one measure takes over all its loops.
pub const MAX_SAMPLES: usize = 200_000;
/// The most steps that shrink one ball ([`narrow_stretches`]).
pub const MAX_BALL_STEPS: usize = 64;

/// Which side of a section's boundary a width is measured on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// In the material: how wide the material is.
    Material,
    /// Outside it: how wide the empty space is (a slot, a slit, the gap between two islands).
    Gap,
}

/// A stretch of a section's boundary where the width on one side is under a limit
/// ([`narrow_stretches`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Narrow {
    /// The region the stretch's loop belongs to.
    pub region: usize,
    /// The loop in that region: 0 its outer loop, `1 + i` its hole `i`.
    pub loop_index: usize,
    /// The least width found along the stretch.
    pub min_width: f64,
    /// The greatest width found along the stretch (under the limit).
    pub max_width: f64,
    /// The centre of the narrowest ball: the middle of the narrow material (or gap).
    pub at: Point2,
    /// Where the narrowest ball touches the stretch.
    pub foot: Point2,
    /// The stretch's length along the boundary, to the sampling step.
    pub length: f64,
}

impl Narrow {
    /// Whether `other` is this stretch seen again: from the far side of the same material (or
    /// gap), or as another piece of the same stretch. Its narrowest ball's centre lies on this
    /// one's middle line (within `slack` of the line through [`Narrow::at`] square to the foot's
    /// normal), and along that line the two stretches meet within `slack`. Two walls side by side
    /// have their middle lines apart, so they stay two.
    pub fn same_place(&self, other: &Narrow, slack: f64) -> bool {
        let n = self.at - self.foot;
        let r = n.length_squared().sqrt();
        let d = other.at - self.at;
        if !(r > 0.0 && r.is_finite()) {
            return d.length_squared().sqrt() <= slack;
        }
        let n = n * (1.0 / r);
        let across = d.dot(n).abs();
        let along = (d.x * n.y - d.y * n.x).abs();
        across <= slack && along <= 0.5 * (self.length + other.length) + slack
    }
}

/// A corner of a section where the material's angle is under a limit ([`sharp_corners`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Corner {
    /// The region.
    pub region: usize,
    /// The loop in that region: 0 its outer loop, `1 + i` its hole `i`.
    pub loop_index: usize,
    /// The corner.
    pub at: Point2,
    /// The material's angle at the corner (radians, `0 ..= π` for a convex corner).
    pub angle: f64,
}

/// How far a stretch of one section's boundary reaches past the section below it
/// ([`reach_beyond`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Reach {
    /// The region of the upper section the stretch is on.
    pub region: usize,
    /// The loop in that region: 0 its outer loop, `1 + i` its hole `i`.
    pub loop_index: usize,
    /// The greatest distance from the section below found along the stretch.
    pub distance: f64,
    /// Where it is reached, on this section's boundary.
    pub at: Point2,
    /// The stretch's length along the boundary, to the sampling step.
    pub length: f64,
}

/// One boundary sample: its point, its unit tangent (material on the left) and the length of
/// boundary it stands for.
#[derive(Clone, Copy)]
struct Sample {
    region: usize,
    loop_index: usize,
    p: Point2,
    t: Vec2,
    len: f64,
}

fn unit2(v: Vec2) -> Option<Vec2> {
    let l = det::hypot(v.x, v.y);
    (l > 0.0 && l.is_finite()).then(|| Vec2::new(v.x / l, v.y / l))
}

/// The unit tangent of a homogeneous span at `t`, the way it runs: along the last de Casteljau
/// step's two points, projected (for positive weights the curve's tangent there).
fn span_tangent(span: &[H2], t: f64) -> Option<Vec2> {
    let mut q = span.to_vec();
    while q.len() > 2 {
        q = q
            .iter()
            .zip(q.iter().skip(1))
            .map(|(&[ax, ay, aw], &[bx, by, bw])| {
                [ax + (bx - ax) * t, ay + (by - ay) * t, aw + (bw - aw) * t]
            })
            .collect();
    }
    let (a, b) = (point_of(*q.first()?), point_of(*q.last()?));
    unit2(b - a)
}

/// The point and unit tangent of `seg` at the fraction `t` of its parameter.
fn seg_point_tangent(seg: &Seg2, t: f64) -> Option<(Point2, Vec2)> {
    match *seg {
        Seg2::Line { a, b } => Some((a + (b - a) * t, unit2(b - a)?)),
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            let ang = start + sweep * t;
            let (s, c) = (det::sin(ang), det::cos(ang));
            let dir = if sweep >= 0.0 {
                Vec2::new(-s, c)
            } else {
                Vec2::new(s, -c)
            };
            Some((center + Vec2::new(c, s) * radius, dir))
        }
        _ => {
            let spans = seg.spans()?;
            let span = spans.first()?;
            Some((seg.point_at(t), span_tangent(span, t)?))
        }
    }
}

/// Samples along every loop of `regions`, about `step` apart, each segment's at the middles of
/// equal parameter steps.
fn samples(regions: &[Region2], step: f64) -> Option<Vec<Sample>> {
    let mut out = Vec::new();
    for (r, region) in regions.iter().enumerate() {
        for (l, lp) in region.loops().enumerate() {
            for seg in &lp.segs {
                let len = seg_length(seg)?.value;
                let m = (len / step).ceil().max(1.0);
                #[allow(clippy::cast_precision_loss)] // MAX_SAMPLES is small
                if !(out.len() as f64 + m <= MAX_SAMPLES as f64) {
                    return None;
                }
                // a whole number in 1..=MAX_SAMPLES (checked above)
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let n = m as usize;
                for i in 0..n {
                    #[allow(clippy::cast_precision_loss)]
                    let t = (i as f64 + 0.5) / m;
                    let (p, tan) = seg_point_tangent(seg, t)?;
                    out.push(Sample {
                        region: r,
                        loop_index: l,
                        p,
                        t: tan,
                        len: len / m,
                    });
                }
            }
        }
    }
    Some(out)
}

/// The nearest point of `seg` to `p` and its distance: in closed form on a line or an arc; on a
/// Bézier or conic by halving its spans, a span skipped when the box of its control points (which
/// holds it) is no nearer than the best found less `tol`.
fn seg_nearest(seg: &Seg2, p: Point2, tol: f64) -> Option<(f64, Point2)> {
    match *seg {
        Seg2::Line { a, b } => {
            let d = b - a;
            let (along, l2) = ((p - a).dot(d), d.length_squared());
            let q = if !(along > 0.0 && l2 > 0.0) {
                a
            } else if along >= l2 {
                b
            } else {
                a + d * (along / l2)
            };
            Some((p.distance(q), q))
        }
        Seg2::Arc {
            center,
            radius,
            start,
            sweep,
        } => {
            let v = p - center;
            let ang = det::atan2(v.y, v.x);
            let within = (ang - start) * sweep.signum();
            let within = within.rem_euclid(std::f64::consts::TAU) <= sweep.abs();
            let (a, b) = (seg.start(), seg.end());
            let mut best = (p.distance(a), a);
            if p.distance(b) < best.0 {
                best = (p.distance(b), b);
            }
            if within && v.length_squared() > 0.0 {
                let q = center + v * (radius / v.length());
                if p.distance(q) < best.0 {
                    best = (p.distance(q), q);
                }
            }
            Some(best)
        }
        _ => {
            let spans = seg.spans()?;
            let (a, b) = (seg.start(), seg.end());
            let mut best = if p.distance(a) <= p.distance(b) {
                (p.distance(a), a)
            } else {
                (p.distance(b), b)
            };
            let mut stack = spans;
            let mut pieces = 0usize;
            while let Some(span) = stack.pop() {
                if span.iter().any(|q| !(q[2] > 0.0)) {
                    return None;
                }
                let pts: Vec<Point2> = span.iter().map(|q| point_of(*q)).collect();
                let (mut lo, mut hi) = (
                    Vec2::new(f64::INFINITY, f64::INFINITY),
                    Vec2::new(f64::NEG_INFINITY, f64::NEG_INFINITY),
                );
                for q in &pts {
                    lo = Vec2::new(lo.x.min(q.x), lo.y.min(q.y));
                    hi = Vec2::new(hi.x.max(q.x), hi.y.max(q.y));
                }
                let dx = (lo.x - p.x).max(p.x - hi.x).max(0.0);
                let dy = (lo.y - p.y).max(p.y - hi.y).max(0.0);
                if det::hypot(dx, dy) >= best.0 - tol {
                    continue;
                }
                let mid = point_of(super::profile::casteljau(&span, 0.5));
                if p.distance(mid) < best.0 {
                    best = (p.distance(mid), mid);
                }
                if det::hypot(hi.x - lo.x, hi.y - lo.y) <= tol {
                    continue;
                }
                pieces = pieces.checked_add(1)?;
                if pieces > MAX_LENGTH_PIECES {
                    return None;
                }
                let (left, right) = halves(&span);
                stack.push(right);
                stack.push(left);
            }
            Some(best)
        }
    }
}

/// The nearest point of every loop of `regions` to `p`.
fn boundary_nearest(regions: &[Region2], p: Point2, tol: f64) -> Option<(f64, Point2)> {
    let mut best: Option<(f64, Point2)> = None;
    for region in regions {
        for lp in region.loops() {
            for seg in &lp.segs {
                let n = seg_nearest(seg, p, tol)?;
                if best.is_none_or(|b| n.0 < b.0) {
                    best = Some(n);
                }
            }
        }
    }
    best
}

/// Whether `p` is in the material of `regions`: `None` on a boundary (or within rounding of it).
fn in_material(regions: &[Region2], p: Point2) -> Option<bool> {
    for region in regions {
        if region.outer.holds(p)? {
            let mut in_hole = false;
            for h in &region.holes {
                in_hole |= h.holds(p)?;
            }
            if !in_hole {
                return Some(true);
            }
        }
    }
    Some(false)
}

/// The radius of the largest ball on `side` of the boundary of `regions` touching it at `p` (unit
/// tangent `t`, material on its left), at most `cap`: the shrinking ball (Ma, Bae & Choi, "3D
/// medial axis point approximation using nearest neighbors and the normal field", *The Visual
/// Computer* 28, 2012, its §3 in the plane). The ball starts at `cap`; while a point `q` of the
/// boundary lies inside it, it shrinks to the ball through `p` and `q` tangent at `p`, radius
/// `|q - p|² / (2 n·(q - p))`. Returns the radius, the ball's centre and the other point it
/// touches (`None` when it kept the cap).
fn ball(
    regions: &[Region2],
    p: Point2,
    t: Vec2,
    side: Side,
    cap: f64,
    tol: f64,
) -> Option<(f64, Point2, Option<Point2>)> {
    let n = match side {
        Side::Material => Vec2::new(-t.y, t.x),
        Side::Gap => Vec2::new(t.y, -t.x),
    };
    let mut r = cap;
    let mut contact: Option<Point2> = None;
    for _ in 0..MAX_BALL_STEPS {
        let c = p + n * r;
        let (d, q) = boundary_nearest(regions, c, tol)?;
        if d >= r - tol {
            return Some((r, c, contact));
        }
        let qp = q - p;
        let den = 2.0 * n.dot(qp);
        if !(den > 0.0) {
            return Some((r, c, contact));
        }
        let next = qp.length_squared() / den;
        if !(next < r) {
            return Some((r, c, contact));
        }
        r = next.max(0.0);
        contact = Some(q);
        if r <= tol {
            return Some((0.0, p, contact));
        }
    }
    Some((r, p + n * r, contact))
}

/// The least angle at a ball's centre between the two points it touches for its width to count
/// as narrow ([`narrow_stretches`]): two opposite walls touch it at about π, a wedge of angle `a`
/// at `π - a`, and the two sides of a right-angled corner at π/2, which is not a narrow place.
/// The separation angle of the simplified medial axis (Foskey, Lin & Manocha, "Efficient
/// computation of a simplified medial axis", ACM Symposium on Solid Modeling and Applications,
/// 2003).
pub const NARROW_SEPARATION: f64 = 2.0 * std::f64::consts::FRAC_PI_3;

/// The angle at `c` between `p` and `q`, `None` when either is at `c`.
fn separation(c: Point2, p: Point2, q: Point2) -> Option<f64> {
    let (a, b) = (unit2(p - c)?, unit2(q - c)?);
    Some(det::atan2(a.x * b.y - a.y * b.x, a.dot(b)).abs())
}

/// The stretches of the boundary of `regions` (one section) where the width on `side` is under
/// `limit`: the material's width (a wall, a web, a rib) or the empty space's (a slot, a slit, the
/// gap between two islands). The width at a boundary point is the diameter of the largest ball on
/// that side touching it there ([`ball`]), read on the exact segments at samples about `step`
/// apart; it counts where the ball's two touching points are at least [`NARROW_SEPARATION`] apart
/// seen from its centre (walls facing each other, or a wedge sharper than 60°), so the corners of
/// a wide region are not narrow. Consecutive samples that count make one stretch. A loop's end and
/// start join.
///
/// # Errors
///
/// `InvalidInput` for a `limit`, `step` or `tol` that is not finite and positive; `Unsupported`
/// for a malformed segment, more than [`MAX_SAMPLES`] samples, or a nearest point not found.
pub fn narrow_stretches(
    regions: &[Region2],
    side: Side,
    limit: f64,
    step: f64,
    tol: f64,
) -> Result<Vec<Narrow>> {
    for x in [limit, step, tol] {
        if !(x.is_finite() && x > 0.0) {
            return Err(invalid(
                "a limit, step or tolerance that is not finite and positive",
            ));
        }
    }
    let all = samples(regions, step).ok_or_else(|| refused("a boundary not sampled"))?;
    let mut widths = Vec::new();
    for s in &all {
        let (r, c, contact) = ball(regions, s.p, s.t, side, limit * 0.5, tol)
            .ok_or_else(|| refused("a nearest point not found"))?;
        // a ball shrunk to nothing sits at a cusp: as narrow as can be
        let facing = r <= tol
            || contact
                .and_then(|q| separation(c, s.p, q))
                .is_some_and(|a| a >= NARROW_SEPARATION);
        widths.push((if facing { 2.0 * r } else { f64::INFINITY }, c));
    }
    let under = |w: f64| w < limit - tol;
    let mut out: Vec<Narrow> = Vec::new();
    // runs of samples under the limit, loop by loop
    let mut i = 0usize;
    while i < all.len() {
        let (region, loop_index) = match all.get(i) {
            Some(s) => (s.region, s.loop_index),
            None => break,
        };
        let mut j = i;
        while all
            .get(j)
            .is_some_and(|s| s.region == region && s.loop_index == loop_index)
        {
            j += 1;
        }
        let ids: Vec<usize> = (i..j).collect();
        out.extend(
            runs(&ids, |k| widths.get(k).is_some_and(|w| under(w.0)))
                .into_iter()
                .filter_map(|run| {
                    let mut best: Option<(f64, Point2, Point2)> = None;
                    let (mut max_w, mut length) = (0.0_f64, 0.0);
                    for &k in &run {
                        let (w, c) = *widths.get(k)?;
                        let s = all.get(k)?;
                        length += s.len;
                        max_w = max_w.max(w);
                        if best.is_none_or(|b| w < b.0) {
                            best = Some((w, c, s.p));
                        }
                    }
                    let (min_width, at, foot) = best?;
                    Some(Narrow {
                        region,
                        loop_index,
                        min_width,
                        max_width: max_w,
                        at,
                        foot,
                        length,
                    })
                }),
        );
        i = j;
    }
    Ok(out)
}

/// The runs of consecutive ids (a closed loop's, so a run through the end carries on at the start)
/// where `keep` holds.
fn runs(ids: &[usize], keep: impl Fn(usize) -> bool) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut cur: Vec<usize> = Vec::new();
    for &k in ids {
        if keep(k) {
            cur.push(k);
        } else if !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
    }
    if !cur.is_empty() {
        let wraps = ids.first().is_some_and(|&f| keep(f)) && !out.is_empty();
        match out.first_mut() {
            Some(first) if wraps => {
                cur.append(first);
                *first = cur;
            }
            _ => out.push(cur),
        }
    }
    out
}

/// The corners of the loops of `regions` where the material's angle is under `below` (radians):
/// at each join, π less the turn from the end tangent of one segment to the start tangent of the
/// next (material on the left of each loop, so a convex corner turns left).
///
/// # Errors
///
/// `InvalidInput` for a `below` that is not finite and positive; `Unsupported` for a segment
/// whose end tangent is not read.
pub fn sharp_corners(regions: &[Region2], below: f64) -> Result<Vec<Corner>> {
    if !(below.is_finite() && below > 0.0) {
        return Err(invalid("an angle that is not finite and positive"));
    }
    let mut out = Vec::new();
    for (r, region) in regions.iter().enumerate() {
        for (l, lp) in region.loops().enumerate() {
            let nexts = lp.segs.iter().cycle().skip(1);
            for (a, b) in lp.segs.iter().zip(nexts) {
                let (at, t_in) =
                    seg_point_tangent(a, 1.0).ok_or_else(|| refused("a tangent not read"))?;
                let (_, t_out) =
                    seg_point_tangent(b, 0.0).ok_or_else(|| refused("a tangent not read"))?;
                let turn = det::atan2(t_in.x * t_out.y - t_in.y * t_out.x, t_in.dot(t_out));
                let angle = std::f64::consts::PI - turn;
                if angle < below {
                    out.push(Corner {
                        region: r,
                        loop_index: l,
                        at,
                        angle,
                    });
                }
            }
        }
    }
    Ok(out)
}

/// The stretches of the boundary of `upper` (a section) lying outside the material of `lower`
/// (the section just below it) farther than `min` from it: at samples about `step` apart, each
/// sample's distance from `lower`'s boundary, consecutive samples past `min` one stretch, its
/// greatest distance and where. A sample in `lower`'s material or on its boundary reaches nothing.
/// Empty when `lower` is empty (the island starts there, [`IslandStart`]).
///
/// # Errors
///
/// As [`narrow_stretches`], `min` may be zero.
pub fn reach_beyond(
    upper: &[Region2],
    lower: &[Region2],
    min: f64,
    step: f64,
    tol: f64,
) -> Result<Vec<Reach>> {
    let positive = |x: f64| x.is_finite() && x > 0.0;
    if !(min.is_finite() && min >= 0.0 && positive(step) && positive(tol)) {
        return Err(invalid(
            "a limit, step or tolerance that is not finite and positive",
        ));
    }
    if lower.is_empty() {
        return Ok(Vec::new());
    }
    let all = samples(upper, step).ok_or_else(|| refused("a boundary not sampled"))?;
    let mut dist = Vec::new();
    for s in &all {
        let d = match in_material(lower, s.p) {
            Some(false) => {
                boundary_nearest(lower, s.p, tol)
                    .ok_or_else(|| refused("a nearest point not found"))?
                    .0
            }
            _ => 0.0,
        };
        dist.push(d);
    }
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < all.len() {
        let key = all.get(i).map(|s| (s.region, s.loop_index));
        let (region, loop_index) = key.unwrap_or((0, 0));
        let mut j = i;
        while all.get(j).map(|s| (s.region, s.loop_index)) == key {
            j += 1;
        }
        let ids: Vec<usize> = (i..j).collect();
        for run in runs(&ids, |k| dist.get(k).is_some_and(|&d| d > min)) {
            let mut best: Option<(f64, Point2)> = None;
            let mut length = 0.0;
            for &k in &run {
                if let (Some(&d), Some(s)) = (dist.get(k), all.get(k)) {
                    length += s.len;
                    if best.is_none_or(|b| d > b.0) {
                        best = Some((d, s.p));
                    }
                }
            }
            if let Some((distance, at)) = best {
                out.push(Reach {
                    region,
                    loop_index,
                    distance,
                    at,
                    length,
                });
            }
        }
        i = j;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f64::consts::PI;

    #[test]
    fn a_line_and_an_arc_have_their_closed_form_lengths() {
        let line = Seg2::Line {
            a: Vec2::new(0.0, 0.0),
            b: Vec2::new(3.0, 4.0),
        };
        let l = seg_length(&line).unwrap();
        assert!((l.value - 5.0).abs() <= l.bound + 1e-15);
        let arc = Seg2::Arc {
            center: Vec2::new(1.0, 1.0),
            radius: 2.0,
            start: 0.3,
            sweep: -PI,
        };
        let a = seg_length(&arc).unwrap();
        assert!((a.value - 2.0 * PI).abs() <= a.bound + 1e-15);
    }

    /// A conic of weight cos(θ/2) over the arc's tangent triangle is the arc itself, so its length
    /// is the arc's; a cubic that is a straight line evenly parametrised is the line's length.
    #[test]
    fn a_conic_quarter_circle_and_a_straight_cubic_have_their_lengths() {
        let w = det::cos(PI / 4.0);
        let conic = Seg2::Conic {
            a: Vec2::new(1.0, 0.0),
            apex: Vec2::new(1.0, 1.0),
            b: Vec2::new(0.0, 1.0),
            w,
        };
        let c = seg_length(&conic).unwrap();
        assert!((c.value - PI / 2.0).abs() <= c.bound + 1e-12, "{c:?}");
        assert!(c.bound < 1e-6);
        let cubic = Seg2::Cubic {
            p0: Vec2::new(0.0, 0.0),
            p1: Vec2::new(1.0, 0.0),
            p2: Vec2::new(2.0, 0.0),
            p3: Vec2::new(3.0, 0.0),
        };
        let q = seg_length(&cubic).unwrap();
        assert!((q.value - 3.0).abs() <= q.bound + 1e-15);
    }

    #[test]
    fn hostile_segments_and_plans_are_refused() {
        let conic = Seg2::Conic {
            a: Vec2::new(1.0, 0.0),
            apex: Vec2::new(1.0, 1.0),
            b: Vec2::new(0.0, 1.0),
            w: -1.0,
        };
        assert!(seg_length(&conic).is_none());
        let nan = Seg2::Line {
            a: Vec2::new(f64::NAN, 0.0),
            b: Vec2::new(1.0, 0.0),
        };
        assert!(seg_length(&nan).is_none());
        assert!(plan_levels([0.0, 1.0], &Levels::Count(0)).is_err());
        assert!(plan_levels([0.0, 1.0], &Levels::Step(0.0)).is_err());
        assert!(plan_levels([0.0, 1.0], &Levels::Step(f64::NAN)).is_err());
        assert!(plan_levels([0.0, 1e9], &Levels::Step(1e-6)).is_err());
        assert!(plan_levels([1.0, 0.0], &Levels::Count(3)).is_err());
        assert!(plan_levels([0.0, 1.0], &Levels::At(vec![0.5, 0.5])).is_err());
    }

    /// Layers 0.2 thick over a span of 1.0: five bands, each plane at its band's middle; over 1.1
    /// the sixth band is the 0.1 left, its plane at 1.05.
    #[test]
    fn layer_planes_stand_at_the_middle_of_their_bands() {
        let p = plan_levels([0.0, 1.0], &Levels::Step(0.2)).unwrap();
        assert_eq!(p.len(), 5);
        assert!((p[0].0 - 0.1).abs() < 1e-15 && (p[4].0 - 0.9).abs() < 1e-12);
        let p = plan_levels([0.0, 1.1], &Levels::Step(0.2)).unwrap();
        assert_eq!(p.len(), 6);
        assert!((p[5].0 - 1.05).abs() < 1e-12 && (p[5].1[1] - 1.1).abs() < 1e-15);
        let p = plan_levels([2.0, 4.0], &Levels::Count(4)).unwrap();
        assert_eq!(
            p.iter().map(|q| q.0).collect::<Vec<_>>(),
            vec![2.25, 2.75, 3.25, 3.75]
        );
    }

    fn rect(x0: f64, y0: f64, x1: f64, y1: f64) -> Region2 {
        let p = |x, y| Vec2::new(x, y);
        let pts = [p(x0, y0), p(x1, y0), p(x1, y1), p(x0, y1)];
        let segs = (0..4)
            .map(|i| Seg2::Line {
                a: pts[i],
                b: pts[(i + 1) % 4],
            })
            .collect();
        Region2 {
            outer: super::super::profile::Loop2 { segs },
            holes: vec![],
        }
    }

    /// A 10 × 0.4 strip is 0.4 wide along its long sides; a 10 × 5 block has no stretch under
    /// 0.8, its corners included; two blocks 0.2 apart leave a gap 0.2 wide between them.
    #[test]
    fn widths_and_gaps_of_rectangles_are_their_sides_apart() {
        let strip = [rect(0.0, 0.0, 10.0, 0.4)];
        let n = narrow_stretches(&strip, Side::Material, 0.8, 0.05, 1e-9).unwrap();
        assert!(!n.is_empty());
        for s in &n {
            assert!((s.min_width - 0.4).abs() < 1e-9, "{s:?}");
        }
        let long: f64 = n.iter().map(|s| s.length).sum();
        assert!(long > 19.0, "{long}");
        let block = [rect(0.0, 0.0, 10.0, 5.0)];
        assert!(narrow_stretches(&block, Side::Material, 0.8, 0.05, 1e-9)
            .unwrap()
            .is_empty());
        let pair = [rect(0.0, 0.0, 5.0, 5.0), rect(5.2, 0.0, 10.0, 5.0)];
        let g = narrow_stretches(&pair, Side::Gap, 0.4, 0.05, 1e-9).unwrap();
        assert_eq!(g.len(), 2, "{g:?}");
        for s in &g {
            assert!(
                (s.min_width - 0.2).abs() < 1e-9 && (s.at.x - 5.1).abs() < 1e-9,
                "{s:?}"
            );
            assert!((s.length - 5.0).abs() < 0.11, "{s:?}");
        }
        assert!(g[0].same_place(&g[1], 0.4) && g[1].same_place(&g[0], 0.4));
        for a in &n {
            assert!(n.iter().all(|b| a.same_place(b, 0.4)), "{n:?}");
        }
        let comb = [rect(0.0, 0.0, 0.4, 5.0), rect(2.0, 0.0, 2.4, 5.0)];
        let c = narrow_stretches(&comb, Side::Material, 0.8, 0.05, 1e-9).unwrap();
        let (left, right): (Vec<&Narrow>, Vec<&Narrow>) = c.iter().partition(|s| s.at.x < 1.0);
        assert!(!left.is_empty() && !right.is_empty(), "{c:?}");
        assert!(left
            .iter()
            .all(|a| right.iter().all(|b| !a.same_place(b, 0.4))));
    }

    /// A triangle with a 10° tip has one sharp corner under 20°; a rectangle has none.
    #[test]
    fn a_ten_degree_tip_is_a_sharp_corner() {
        let a = 10f64.to_radians();
        let tip = Vec2::new(10.0, 0.0);
        let top = Vec2::new(0.0, 10.0 * det::tan(a));
        let o = Vec2::new(0.0, 0.0);
        let tri = Region2 {
            outer: super::super::profile::Loop2 {
                segs: vec![
                    Seg2::Line { a: o, b: tip },
                    Seg2::Line { a: tip, b: top },
                    Seg2::Line { a: top, b: o },
                ],
            },
            holes: vec![],
        };
        let c = sharp_corners(&[tri], 20f64.to_radians()).unwrap();
        assert_eq!(c.len(), 1);
        assert!((c[0].angle - a).abs() < 1e-12 && c[0].at.distance(tip) < 1e-12);
        assert!(
            sharp_corners(&[rect(0.0, 0.0, 1.0, 1.0)], 20f64.to_radians())
                .unwrap()
                .is_empty()
        );
    }

    /// A 4 × 1 block over a 1 × 1 block: the upper reaches 3 past the lower at its far end; a
    /// block over itself reaches nothing.
    #[test]
    fn a_ledge_reaches_past_the_section_below_by_its_depth() {
        let upper = [rect(0.0, 0.0, 4.0, 1.0)];
        let lower = [rect(0.0, 0.0, 1.0, 1.0)];
        let r = reach_beyond(&upper, &lower, 0.1, 0.01, 1e-9).unwrap();
        assert_eq!(r.len(), 1, "{r:?}");
        assert!(
            (r[0].distance - 3.0).abs() < 0.01 && (r[0].at.x - 4.0).abs() < 0.01,
            "{r:?}"
        );
        assert!(reach_beyond(&lower, &lower, 0.1, 0.01, 1e-9)
            .unwrap()
            .is_empty());
        assert!(reach_beyond(&upper, &[], 0.1, 0.01, 1e-9)
            .unwrap()
            .is_empty());
        assert!(narrow_stretches(&upper, Side::Material, f64::NAN, 0.1, 1e-9).is_err());
    }
}
