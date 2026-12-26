//! Exact support extents, contact strips and the outline of a fabrication gusset.
//!
//! Not upstream: extracted from SolidCraft's attached gusset operation. Planar area
//! uses the existing certified profile integral; curved extents retain the bounded
//! positive-weight subdivision. The operation layer performs planar booleans.
//!
//! References: Farin, Curves and Surfaces for CAGD, sections 5.2 and 12.4;
//! Piegl and Tiller, The NURBS Book, sections 1.4 and 7.3.
//! Deviations: no upstream counterpart. Extent recursion is bounded to 24 halvings.

use cad_values::{Loop2, MAX_BEZIER_DEGREE, Plane, Region2, Seg2, Vec2, Vec3};
use solidcraft_math::prelude::*;

/// Exact material in the source face frame, and its placement in the author frame: the record's
/// support ([`crate::frame_data::SupportData`]).
pub use crate::frame_data::SupportData as Face;
pub use crate::frame_data::{Dimensions, Placement};
use crate::frames_api::GussetFailure;
use solidcraft_kernel::KernelError;

/// A gusset's refusal in its own words, or the kernel's error.
pub type Error = GussetFailure<KernelError>;
/// A gusset step's answer.
pub type Result<T> = std::result::Result<T, Error>;

fn invalid(reason: &'static str) -> Error {
    GussetFailure::Refused(reason.to_string())
}

/// The vector `v` under the row-vector affine map `m` (rows 0-2 the images of x, y and z).
fn map_vector(m: &[[f64; 4]; 4], v: Vec3) -> Vec3 {
    let [tx, ty, tz, _] = m;
    Vec3::new(v.x * tx[0] + v.y * ty[0] + v.z * tz[0], v.x * tx[1] + v.y * ty[1] + v.z * tz[1], v.x * tx[2] + v.y * ty[2] + v.z * tz[2])
}

/// The point `p` under the row-vector affine map `m` (row 3 the translation).
fn map_point(m: &[[f64; 4]; 4], p: Vec3) -> Vec3 {
    let [tx, ty, tz, td] = m;
    Vec3::new(
        td[0] + p.x * tx[0] + p.y * ty[0] + p.z * tz[0],
        td[1] + p.x * tx[1] + p.y * ty[1] + p.z * tz[1],
        td[2] + p.x * tx[2] + p.y * ty[2] + p.z * tz[2],
    )
}

/// A contact strip in one support's region coordinates.
pub struct Contact {
    /// The strip to subtract the support material from.
    pub region: Region2,
    /// Maximum uncovered area, including the existing numerical allowance.
    pub maximum_uncovered: f64,
}

/// Exact profile and extrusion levels, with the two required contacts.
pub struct Plan {
    /// The profile frame in author coordinates.
    pub plane: Plane,
    /// Plate outline.
    pub profile: Region2,
    /// Lower extrusion level.
    pub start: f64,
    /// Upper extrusion level.
    pub end: f64,
    /// Strips that must be covered by the two supports.
    pub contacts: [Contact; 2],
}

/// Check that split support faces share the first face's plane.
pub fn same_plane(first: &Plane, other: &Plane, size: f64, tolerance: f64) -> Result<()> {
    let (o, n) = (first.origin, first.normal());
    let (other_o, other_n) = (other.origin, other.normal());
    let tilt = other_n.cross(n).length() * size.max(1.0);
    if !tilt.is_finite() || tilt > tolerance || (other_o - o).dot(n).abs() > tolerance {
        return Err(invalid("gusset support's faces don't lie in one plane"));
    }
    Ok(())
}

/// Project a saved support pick onto the current exact support plane.
pub fn support_pick(plane: &Plane, at: Vec3) -> Vec3 {
    let normal = plane.normal();
    let k = (at - plane.origin).dot(normal) / normal.dot(normal);
    at - normal * k
}

/// Signed area from the kernel's existing certified Green integral.
pub fn loop_signed_area(lp: &Loop2) -> Result<f64> {
    solidcraft_kernel::affine::loop_signed_area(lp).map(|area| area.value).map_err(|e| GussetFailure::Refused(e.0))
}

/// Orient exact segments without replacing any curved boundary.
pub fn counter_clockwise(lp: Loop2) -> Result<Loop2> {
    Ok(if loop_signed_area(&lp)? >= 0.0 { lp } else { lp.reversed() })
}

/// Total material area with holes removed, preserving the operation's summation order.
pub fn regions_area(regions: &[Region2]) -> Result<f64> {
    let mut total = 0.0;
    for region in regions {
        let mut area = loop_signed_area(&region.outer)?.abs();
        for hole in &region.holes {
            area -= loop_signed_area(hole)?.abs();
        }
        total += area;
    }
    Ok(total)
}

/// Whether a piece touches the loop's open end, within `close` at either of its own ends.
fn touches(s: &Seg2, end: Vec2, close: f64) -> bool {
    #[cfg(test)]
    PREDICATE_CALLS.with(|c| c.set(c.get() + 1));
    s.start().distance(end) <= close || s.end().distance(end) <= close
}

#[cfg(test)]
thread_local! {
    /// Calls of [`touches`] on this thread, for the parity and count tests.
    static PREDICATE_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Largest cell coordinate the chaining grid accepts; anything beyond scans in full.
const GRID_LIMIT: f64 = 1e12;

/// A spatial index of the pieces still to chain, keyed by the cells of their two ends. It only
/// narrows the candidates: [`touches`] still decides, and the lowest remaining slot wins, exactly
/// as the linear scan's first match does.
struct EndGrid {
    cell: f64,
    cells: std::collections::HashMap<(i64, i64), Vec<usize>>,
    /// Each piece's current slot in the remaining list, `usize::MAX` once taken.
    slot: Vec<usize>,
}

impl EndGrid {
    /// `None` when any coordinate or `close` is not usable: the caller then scans in full.
    fn new(first: &Seg2, segs: &[Seg2], close: f64) -> Option<Self> {
        if !(close.is_finite() && close > 0.0) {
            return None;
        }
        // Twice the reach, so rounding in the distance can't move a match past a neighbour cell.
        let mut grid = Self { cell: close * 2.0, cells: std::collections::HashMap::new(), slot: (0..segs.len()).collect() };
        grid.cell_of(first.start())?;
        grid.cell_of(first.end())?;
        for (id, s) in segs.iter().enumerate() {
            let (a, b) = (grid.cell_of(s.start())?, grid.cell_of(s.end())?);
            grid.cells.entry(a).or_default().push(id);
            if b != a {
                grid.cells.entry(b).or_default().push(id);
            }
        }
        Some(grid)
    }

    fn cell_of(&self, p: Vec2) -> Option<(i64, i64)> {
        let (x, y) = (p.x / self.cell, p.y / self.cell);
        if !(x.is_finite() && y.is_finite() && x.abs() < GRID_LIMIT && y.abs() < GRID_LIMIT) {
            return None;
        }
        Some((x.floor() as i64, y.floor() as i64))
    }

    /// The lowest remaining slot whose piece touches `end`, or `None` when no piece does.
    fn first_match(&mut self, segs: &[Seg2], end: Vec2, close: f64) -> Option<usize> {
        let Some((cx, cy)) = self.cell_of(end) else {
            return segs.iter().position(|s| touches(s, end, close));
        };
        let mut best: Option<usize> = None;
        for dx in -1..=1_i64 {
            for dy in -1..=1_i64 {
                let Some(list) = self.cells.get_mut(&(cx + dx, cy + dy)) else { continue };
                let slots = &self.slot;
                list.retain(|id| slots.get(*id).is_some_and(|s| *s != usize::MAX));
                for id in list.iter() {
                    let Some(&at) = self.slot.get(*id) else { continue };
                    if best.is_some_and(|b| b <= at) {
                        continue;
                    }
                    if segs.get(at).is_some_and(|s| touches(s, end, close)) {
                        best = Some(at);
                    }
                }
            }
        }
        best
    }
}

/// Join the pieces of one trimmed loop in the recorded traversal order.
pub fn chain(segs: Vec<Seg2>, tolerance: f64) -> Result<Loop2> {
    let close = 10.0 * tolerance;
    let mut iter = segs.into_iter();
    let first = iter.next().ok_or_else(|| invalid("gusset support face has an empty loop"))?;
    let mut segs: Vec<_> = iter.collect();
    let mut grid = EndGrid::new(&first, &segs, close);
    // The piece id at each slot, kept in step with `segs` through the swap-removals.
    let mut ids: Vec<usize> = (0..segs.len()).collect();
    let mut out = vec![first];
    while !segs.is_empty() {
        let end = out.last().map(Seg2::end).ok_or_else(|| invalid("gusset support face has an empty loop"))?;
        let next = match grid.as_mut() {
            Some(g) => g.first_match(&segs, end, close),
            None => segs.iter().position(|s| touches(s, end, close)),
        };
        let i = next.ok_or_else(|| invalid("gusset support face has an open loop"))?;
        // Preserve swap_remove's traversal order, using checked accesses only.
        let s = *segs.get(i).ok_or_else(|| invalid("gusset support face has an open loop"))?;
        let last = segs.pop().ok_or_else(|| invalid("gusset support face has an open loop"))?;
        let last_id = ids.pop().ok_or_else(|| invalid("gusset support face has an open loop"))?;
        if let Some(slot) = segs.get_mut(i) {
            *slot = last;
            if let Some(id) = ids.get_mut(i) {
                if let Some(g) = grid.as_mut()
                    && let Some(at) = g.slot.get_mut(*id)
                {
                    *at = usize::MAX;
                }
                *id = last_id;
                if let Some(g) = grid.as_mut()
                    && let Some(at) = g.slot.get_mut(last_id)
                {
                    *at = i;
                }
            }
        } else if let Some(g) = grid.as_mut()
            && let Some(at) = g.slot.get_mut(last_id)
        {
            *at = usize::MAX;
        }
        out.push(if s.start().distance(end) <= close { s } else { s.reversed() });
    }
    if out.first().zip(out.last()).is_none_or(|(a, b)| a.start().distance(b.end()) > close) {
        return Err(invalid("gusset support face has an open loop"));
    }
    Ok(Loop2 { segs: out })
}

fn seg_ends(s: &Seg2) -> (Vec2, Vec2) {
    (s.start(), s.end())
}
/// A Bézier-form piece's control points with their weights (1 for a polynomial piece). A
/// rational piece needs positive weights: then it lies in its control points' convex hull, which
/// bounds its extent; any other weight is refused.
fn bezier_form(s: &Seg2) -> Result<Option<Vec<(Vec2, f64)>>> {
    let control = match s {
        Seg2::Cubic { p0, p1, p2, p3 } => [*p0, *p1, *p2, *p3].map(|p| (p, 1.)).to_vec(),
        Seg2::Conic { a, apex, b, w } => vec![(*a, 1.), (*apex, *w), (*b, 1.)],
        Seg2::Bezier { n, p } => {
            if usize::from(*n) > MAX_BEZIER_DEGREE {
                return Err(invalid("gusset support edge's Bézier degree is past 9"));
            }
            p.iter().take(usize::from(*n) + 1).map(|p| (*p, 1.)).collect()
        }
        Seg2::Line { .. } | Seg2::Arc { .. } => return Ok(None),
    };
    if control.iter().any(|(p, w)| !p.is_finite() || !w.is_finite() || *w <= 0.) {
        return Err(invalid("gusset support edge has a non-finite point or a weight that isn't positive"));
    }
    Ok(Some(control))
}

/// How closely a Bézier piece's extent is resolved, mm: well inside the contact check's
/// tolerance, so the joint's placement is never off by an unresolved bulge.
const EXTENT_TOLERANCE: f64 = 1e-9;

/// The least and greatest of `e · p` over the exact piece `s`: a line's at its ends, an arc's
/// also where its tangent is perpendicular to `e`, a Bézier piece's from [`scalar_extent`].
pub fn seg_extent(s: &Seg2, e: Vec2) -> Result<(f64, f64)> {
    let (a, b) = seg_ends(s);
    let (mut lo, mut hi) = (a.dot(e).min(b.dot(e)), a.dot(e).max(b.dot(e)));
    match s {
        Seg2::Line { .. } => {}
        Seg2::Arc { center, radius, start, sweep } => {
            let (t0, t1) = if *sweep >= 0. { (*start, start + sweep) } else { (start + sweep, *start) };
            for extreme in [e.angle(), e.angle() + std::f64::consts::PI] {
                let turns = ((t0 - extreme) / std::f64::consts::TAU).ceil();
                if extreme + turns * std::f64::consts::TAU <= t1 {
                    let v = (*center + Vec2::from_angle(extreme) * *radius).dot(e);
                    lo = lo.min(v);
                    hi = hi.max(v);
                }
            }
        }
        Seg2::Cubic { .. } | Seg2::Conic { .. } | Seg2::Bezier { .. } => {
            let control = bezier_form(s)?.unwrap_or_default();
            let (l, h) = scalar_extent(control.iter().map(|(p, w)| (p.dot(e) * w, *w)).collect(), 24)?;
            lo = lo.min(l);
            hi = hi.max(h);
        }
    }
    if !lo.is_finite() || !hi.is_finite() {
        return Err(invalid("gusset support edge can't be measured"));
    }
    Ok((lo, hi))
}

/// The extent of a 1D rational Bézier with homogeneous control values `(w·v, w)`, every `w > 0`
/// ([`bezier_form`]). With positive weights the curve lies within its control values, and
/// within its end values once no control value is past them; halving narrows the gap. Each
/// half is accepted when its control values are within [`EXTENT_TOLERANCE`] of its end values,
/// so the result is the true extent to within that; a piece not resolved in `depth` halvings
/// is an error, never its unrefined hull.
pub(crate) fn scalar_extent(h: Vec<(f64, f64)>, depth: u32) -> Result<(f64, f64)> {
    if h.iter().any(|(v, w)| !v.is_finite() || !w.is_finite() || *w <= 0.) {
        return Err(invalid("gusset support edge has a weight that isn't positive"));
    }
    let value = |p: &(f64, f64)| p.0 / p.1;
    let (lo, hi) = h.iter().map(value).fold((f64::INFINITY, f64::NEG_INFINITY), |(l, u), v| (l.min(v), u.max(v)));
    let (first, last) = (h.first().map(value), h.last().map(value));
    let (Some(first), Some(last)) = (first, last) else {
        return Err(invalid("gusset support edge has an empty Bézier piece"));
    };
    let (elo, ehi) = (first.min(last), first.max(last));
    if lo >= elo - EXTENT_TOLERANCE && hi <= ehi + EXTENT_TOLERANCE {
        return Ok((elo.min(lo.max(elo - EXTENT_TOLERANCE)), ehi.max(hi.min(ehi + EXTENT_TOLERANCE))));
    }
    let Some(depth) = depth.checked_sub(1) else {
        return Err(invalid("gusset support edge's extent couldn't be resolved"));
    };
    let (mut left, mut right) = (Vec::new(), Vec::new());
    let mut level = h;
    while let (Some(f), Some(l)) = (level.first().copied(), level.last().copied()) {
        left.push(f);
        right.push(l);
        level = level.windows(2).filter_map(|w| Some(((w.first()?.0 + w.get(1)?.0) * 0.5, (w.first()?.1 + w.get(1)?.1) * 0.5))).collect();
    }
    right.reverse();
    let (l1, h1) = scalar_extent(left, depth)?;
    let (l2, h2) = scalar_extent(right, depth)?;
    Ok((l1.min(l2), h1.max(h2)))
}

/// Where a support's material lies along a direction.
trait Along {
    fn along(&self, d: Vec3) -> (Vec2, f64);
    fn interval(&self, d: Vec3) -> Result<(f64, f64)>;
}

impl Along for Face {
    fn along(&self, d: Vec3) -> (Vec2, f64) {
        let ds = map_vector(&self.frames.to_source, d);
        let Plane { origin, x, y } = self.frames.source;
        let k = map_point(&self.frames.to_author, origin).dot(d);
        (Vec2::new(x.dot(ds), y.dot(ds)), k)
    }
    fn interval(&self, d: Vec3) -> Result<(f64, f64)> {
        let (e, k) = self.along(d);
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for s in self.regions.iter().flat_map(Region2::loops).flat_map(|l| &l.segs) {
            let (a, b) = seg_extent(s, e)?;
            lo = lo.min(a);
            hi = hi.max(b);
        }
        if !lo.is_finite() || !hi.is_finite() {
            return Err(invalid("gusset support face has no measurable extent"));
        }
        Ok((lo + k, hi + k))
    }
}

fn polygon(points: &[Vec2]) -> Loop2 {
    Loop2 { segs: points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| Seg2::Line { a: *a, b: *b }).collect() }
}

fn contact(face: &Face, origin: Vec3, leg: Vec3, direction: Vec3, along: [f64; 2], levels: [f64; 2]) -> Result<Contact> {
    let [from, to] = along;
    let [start, end] = levels;
    if to <= from {
        return Err(invalid("gusset contact was consumed by the relief/clipping"));
    }
    let to_uv = |p| face.frames.source.to_local(map_point(&face.frames.to_source, p));
    let points = [
        to_uv(origin + leg * from + direction * start),
        to_uv(origin + leg * to + direction * start),
        to_uv(origin + leg * to + direction * end),
        to_uv(origin + leg * from + direction * end),
    ];
    Ok(Contact {
        region: Region2 { outer: counter_clockwise(polygon(&points))?, holes: Vec::new() },
        maximum_uncovered: (to - from) * (end - start) * 1e-6 + 1e-8,
    })
}

/// Where a gusset stands on its two faces: the joint's origin and direction, each leg's direction,
/// the plate's sides along the joint, and the exact contact strips.
struct Stand {
    origin: Vec3,
    direction: Vec3,
    legs: [Vec3; 2],
    sides: [f64; 2],
    contacts: [Contact; 2],
}

/// The exact contact strips alone, also for sizes whose outline [`plan`] refuses.
pub fn contacts(faces: [&Face; 2], d: Dimensions, placement: Placement) -> Result<[Contact; 2]> {
    stand(faces, d, placement).map(|s| s.contacts)
}

fn stand([a, b]: [&Face; 2], d: Dimensions, placement: Placement) -> Result<Stand> {
    let Dimensions { leg1: l1, leg2: l2, thickness: t, relief: r, clip: c, offset } = d;
    for (value, positive) in [(l1, true), (l2, true), (t, true), (r, false), (c, false), (offset, false)] {
        if !value.is_finite() || value.abs() > 1e6 || (positive && value < 0.01) {
            return Err(invalid("gusset sizes must be 0.01…1e6 mm; offsets must be finite and within 1e6 mm"));
        }
    }
    if r < 0.0 || c < 0.0 || r + c >= l1 || r + c >= l2 {
        return Err(invalid("relief and clipping must be nonnegative and together shorter than each leg"));
    }
    let (ao, n1) = (a.frames.plane.origin, a.frames.plane.normal());
    let (bo, n2) = (b.frames.plane.origin, b.frames.plane.normal());
    let dot = n1.dot(n2);
    let denom = 1.0 - dot * dot;
    if !denom.is_finite() || denom < 1e-8 {
        return Err(invalid("gusset supports must not be parallel or nearly parallel"));
    }
    let direction = n1.cross(n2).normalized().ok_or_else(|| invalid("gusset joint has no direction"))?;
    let u = (n2 - n1 * dot).normalized().ok_or_else(|| invalid("gusset first leg is degenerate"))?;
    let v = (n1 - n2 * dot).normalized().ok_or_else(|| invalid("gusset second leg is degenerate"))?;
    let (h1, h2) = (n1.dot(ao), n2.dot(bo));
    let mut origin = n1 * ((h1 - dot * h2) / denom) + n2 * ((h2 - dot * h1) / denom);
    let (ia, ib) = (a.interval(direction)?, b.interval(direction)?);
    let (lo, hi) = (ia.0.max(ib.0), ia.1.min(ib.1));
    if hi - lo < 0.01 {
        return Err(invalid("support faces have no common joint span"));
    }
    origin += direction * ((lo + hi) * 0.5 - origin.dot(direction) + offset);
    if ![origin.x, origin.y, origin.z].iter().all(|v| v.is_finite()) || origin.length() > 1e9 {
        return Err(invalid("gusset joint exceeds the coordinate limit"));
    }
    let (start, end) = match placement {
        Placement::Center => (-t / 2.0, t / 2.0),
        Placement::Positive => (0.0, t),
        Placement::Negative => (-t, 0.0),
    };
    let contacts = [contact(a, origin, u, direction, [r, l1 - c], [start, end])?, contact(b, origin, v, direction, [r, l2 - c], [start, end])?];
    Ok(Stand { origin, direction, legs: [u, v], sides: [start, end], contacts })
}

/// Construct the profile and exact contact strips; ops checks each strip's remaining area.
pub fn plan(faces: [&Face; 2], d: Dimensions, placement: Placement) -> Result<Plan> {
    let Dimensions { leg1: l1, leg2: l2, relief: r, clip: c, .. } = d;
    let Stand { origin, direction, legs: [u, v], sides: [start, end], contacts } = stand(faces, d, placement)?;
    let x = u.normalized().ok_or_else(|| invalid("gusset plane is degenerate"))?;
    let n = x.cross(direction.cross(u)).normalized().ok_or_else(|| invalid("gusset plane is degenerate"))?;
    let y = n.cross(x).normalized().ok_or_else(|| invalid("gusset plane is degenerate"))?;
    let plane = Plane { origin, x, y };
    let (p1, p2) = (u * l1, v * l2);
    let diagonal = p2 - p1;
    let distance = diagonal.length();
    if distance <= 2.0 * c {
        return Err(invalid("outer clipping consumes the gusset diagonal"));
    }
    let mut points = vec![u * r];
    if c > 0.0 {
        points.extend([p1 - u * c, p1 + diagonal * (c / distance), p2 - diagonal * (c / distance), p2 - v * c]);
    } else {
        points.extend([p1, p2]);
    }
    if r > 0.0 {
        points.push(v * r);
    }
    let mut points: Vec<_> = points.into_iter().map(|p| Vec2::new(p.dot(x), p.dot(y))).collect();
    points.reverse();
    let outer = counter_clockwise(polygon(&points))?;
    if loop_signed_area(&outer)? < 1e-6 {
        return Err(invalid("gusset profile has no usable area"));
    }
    Ok(Plan { plane, profile: Region2 { outer, holes: Vec::new() }, start, end, contacts })
}

#[cfg(test)]
#[path = "gusset_tests.rs"]
mod tests;
