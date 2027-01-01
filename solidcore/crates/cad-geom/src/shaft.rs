//! Read a taper between two lands and a parallel V thread from exact face data.
//!
//! The caller groups adjacent faces and supplies their trims. No inference from a
//! tessellation, mass properties or a few points along a helical edge. A thread here
//! requires two ruled flanks sharing a cylindrical root, for every start.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_6, PI, TAU};

use cad_values::{Vec2, Vec3, threads::ThreadGroove};

use crate::about_line::off_line;
use crate::det::DetMath;
use crate::taper::Taper;
use crate::vec_geom::Vec3Geom;

/// Bounds from the part being read.
#[derive(Clone, Copy, Debug)]
pub struct Tolerance {
    /// Distances in mm.
    pub length: f64,
    /// Angles in radians.
    pub angle: f64,
    /// Relative error allowed in the area of a full band.
    pub area: f64,
}

impl Tolerance {
    fn valid(self) -> bool {
        self.length.is_finite()
            && self.length > 0.0
            && self.angle > 0.0
            && self.angle < FRAC_PI_6
            && (0.0..1.0).contains(&self.area)
    }

    fn whole(self, measured: f64, expected: f64) -> bool {
        expected.is_finite()
            && expected > 0.0
            && measured > 0.0
            && (measured - expected).abs() <= self.area * expected
    }
}

/// A cylindrical land or bore, including the part interrupted by a thread.
#[derive(Clone, Copy, Debug)]
pub struct Cylinder {
    /// Centres of the two limiting circles, in model coordinates.
    pub ends: [Vec3; 2],
    /// The actual radius, also the crest radius for a thread.
    pub radius: f64,
    /// True for a shaft, false for a bore.
    pub outward: bool,
}

impl Cylinder {
    fn axis(self, tol: Tolerance) -> Option<Vec3> {
        let [a, b] = self.ends;
        (self.radius.is_finite() && self.radius > tol.length && a.dist(b) > tol.length)
            .then(|| (b - a).normalized())?
    }
}

/// The four corners of two cylindrical lands joined by a cone. Each point gives
/// (radius, distance along the cone axis from its apex), small end first.
/// `span` is the cone's trimmed axial interval in that frame. `areas` are the
/// two land areas in input order and then the cone area, summing split faces.
/// Require a whole band at each step. An end bevel has no second land.
#[must_use]
pub fn taper(
    cone: Taper,
    span: [f64; 2],
    outward: bool,
    lands: [Cylinder; 2],
    areas: [f64; 3],
    tol: Tolerance,
) -> Option<[Vec2; 4]> {
    let [lo, hi] = span;
    if !(tol.valid()
        && cone.apex.is_finite()
        && lo > tol.length
        && hi - lo > tol.length
        && cone.half > tol.angle
        && cone.half < FRAC_PI_2 - tol.angle)
    {
        return None;
    }
    let axis = cone.axis.normalized()?;
    let [first, second, side] = areas;
    let land = |c: Cylinder, area: f64| {
        let d = c.axis(tol)?;
        let [a, b] = c.ends;
        if !(c.outward == outward
            && d.cross(axis).len() <= tol.angle.det_sin()
            && c.ends
                .iter()
                .all(|&p| off_line(p, cone.apex, axis).len() <= tol.length)
            && tol.whole(area, TAU * c.radius * a.dist(b)))
        {
            return None;
        }
        let mut at = c.ends.map(|p| (p - cone.apex).dot(axis));
        at.sort_by(f64::total_cmp);
        Some(at.map(|z| Vec2::new(c.radius, z)))
    };
    let [a, b] = lands;
    let mut runs = [land(a, first)?, land(b, second)?];
    runs.sort_by(|[a, _], [b, _]| a.y.total_cmp(&b.y));
    let [[start, small], [large, end]] = runs;
    let slope = cone.half.det_tan();
    let rise = large.x - small.x;
    let run = large.y - small.y;
    let expected = PI * (lo + hi) * slope * (hi - lo) / cone.half.det_cos();
    ((small.y - lo).abs() <= tol.length
        && (large.y - hi).abs() <= tol.length
        && (small.x - lo * slope).abs() <= tol.length
        && (large.x - hi * slope).abs() <= tol.length
        && run > tol.length
        && rise > tol.length
        && (rise.det_atan2(run) - cone.half).abs() <= tol.angle
        && tol.whole(side, expected))
    .then_some([start, small, large, end])
}

/// One column across the two ruled flanks of a groove. Supply the complete
/// rational quadratic spans in order, sharing their end columns. Both flanks
/// must have the same knots and weights. Points are Cartesian control points.
/// The outer ends of the generators can extend past the crest into air.
#[derive(Clone, Copy, Debug)]
pub struct Column {
    /// Points on the two root rails, lower axial coordinate first.
    pub roots: [Vec3; 2],
    /// Corresponding ends of the two generators on the air side.
    pub lips: [Vec3; 2],
    /// Common weight, normalized to one at span ends.
    pub weight: f64,
}

/// A measured parallel thread. Diameters are as cut, including any class allowance.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Thread {
    /// Axial spacing between teeth, in mm.
    pub pitch: f64,
    /// Number of equally phased grooves.
    pub starts: usize,
    /// True for negative signed lead about the cylinder axis.
    pub left_hand: bool,
    /// True in a bore.
    pub internal: bool,
    /// Major diameter in mm.
    pub diameter: f64,
    /// Minor diameter in mm.
    pub minor: f64,
    /// Width of the flat on a tooth, in mm.
    pub crest_flat: f64,
    /// Start and square stop along the axis from the first end, in mm.
    pub span: [f64; 2],
    /// Radial unit direction to the square stop of one of the starts.
    pub stop_direction: Vec3,
}

impl Thread {
    /// The length to the centre of the stopping section.
    pub fn length(self) -> f64 {
        let [a, b] = self.span;
        (a - b).abs()
    }

    /// Compare cuts in the same oriented cylinder frame. Start order does
    /// not matter. Check the phase at the stop and any accumulated lead
    /// error over the full length, even for equal-volume cuts.
    pub fn same_cut(self, other: Self, tol: Tolerance) -> bool {
        if !tol.valid()
            || self.starts == 0
            || self.starts != other.starts
            || self.left_hand != other.left_hand
            || self.internal != other.internal
        {
            return false;
        }
        let [a, b] = self.span;
        let [c, d] = other.span;
        let (u, v) = (self.stop_direction, other.stop_direction);
        let phase = u.cross(v).len().det_atan2(u.dot(v));
        let step = TAU / self.starts as f64;
        let drift = (self.pitch - other.pitch).abs() * self.length().max(other.length())
            / self.pitch.min(other.pitch);
        (a - c).abs() <= tol.length
            && (b - d).abs() <= tol.length
            && (self.diameter - other.diameter).abs() <= tol.length
            && (self.minor - other.minor).abs() <= tol.length
            && (self.crest_flat - other.crest_flat).abs() <= tol.length
            && (self.pitch - other.pitch).abs() <= tol.length
            && drift <= tol.length
            && (phase - (phase / step).round() * step).abs() <= tol.angle
    }

    /// Check a candidate from the thread service, at its modelled class.
    /// No nearest-size rounding. A caller can name a unique match or keep
    /// the measured profile as custom. Hand and starts are separate options.
    pub fn fits(self, groove: &ThreadGroove, tol: Tolerance) -> bool {
        let (major, minor) = if self.internal {
            (groove.root_r, groove.crest_r)
        } else {
            (groove.crest_r, groove.root_r)
        };
        tol.valid()
            && self.internal == groove.internal
            && groove.taper.is_none()
            && (self.pitch - groove.pitch).abs() <= tol.length
            && (self.diameter - 2.0 * major).abs() <= tol.length
            && (self.minor - 2.0 * minor).abs() <= tol.length
            && (self.crest_flat - groove.crest_flat).abs() <= tol.length
            && (groove.flank_lo - FRAC_PI_6).abs() <= tol.angle
            && (groove.flank_hi - FRAC_PI_6).abs() <= tol.angle
    }
}

// One meridian of the cutting profile. Its width at the crest comes from
// intersecting both straight flanks with the cylinder, including when their
// untrimmed control net reaches past the material.
struct Profile {
    root: f64,
    lip: f64,
    bottom: f64,
    mouth: f64,
    opening: f64,
}

impl Profile {
    fn read(c: Column, stock: Cylinder, axis: Vec3, tol: Tolerance) -> Option<Self> {
        let [origin, _] = stock.ends;
        let [a, b] = c.roots;
        let [p, q] = c.lips;
        let root = off_line(a, origin, axis).len();
        let lip = off_line(p, origin, axis).len();
        let bottom = (b - a).dot(axis);
        let mouth = (q - p).dot(axis);
        let sign = if stock.outward { 1.0 } else { -1.0 };
        let depth = sign * (stock.radius - root);
        let reach = sign * (lip - root);
        // Only the symmetric 60 degree family. A power screw or a worm
        // with trapezoidal flanks must not be inferred from its lead.
        if !(root > tol.length
            && lip > tol.length
            && depth > tol.length
            && reach > tol.length
            && reach + tol.length >= depth
            && bottom > tol.length
            && ((mouth - bottom).det_atan2(2.0 * reach) - FRAC_PI_6).abs() <= tol.angle)
        {
            return None;
        }
        let opening = bottom + (mouth - bottom) * (depth / reach);
        Some(Self {
            root,
            lip,
            bottom,
            mouth,
            opening,
        })
    }

    // Reconstruct all four poles. A single helical rail cannot establish a
    // thread. This also checks the section plane, symmetry and constant depth.
    fn holds(
        &self,
        c: Column,
        center: Vec3,
        radial: Vec3,
        axis: Vec3,
        w: f64,
        tol: Tolerance,
    ) -> bool {
        let rail = |[a, b]: [Vec3; 2], r: f64, width: f64| {
            let at = center + radial * (r / w);
            let half = axis * (width * 0.5);
            a.dist(at - half) <= tol.length && b.dist(at + half) <= tol.length
        };
        c.weight > 0.0
            && w > 0.0
            && (c.weight - w).abs() * self.root.max(self.lip) <= tol.length
            && rail(c.roots, self.root, self.bottom)
            && rail(c.lips, self.lip, self.mouth)
    }
}

struct Sweep {
    lo: f64,
    hi: f64,
    at_lo: Vec3,
    at_hi: Vec3,
    lead: f64,
}

fn angle(axis: Vec3, a: Vec3, b: Vec3) -> f64 {
    axis.dot(a.cross(b)).det_atan2(a.dot(b))
}

// The screw net in procedural-sweep §6. Each span is a rational circular arc
// in projection. Its middle pole is on the bisector at r / cos(half angle),
// its axial lift halfway between the ends. Check the entire net, including
// the intermediate knots against a single signed rise per radian.
fn sweep(
    net: &[Column],
    profile: &Profile,
    origin: Vec3,
    axis: Vec3,
    tol: Tolerance,
) -> Option<Sweep> {
    let way = |c: &Column| {
        let [p, _] = c.roots;
        off_line(p, origin, axis).normalized()
    };
    let height = |c: &Column| {
        let [a, b] = c.roots;
        ((a - origin).dot(axis) + (b - origin).dot(axis)) * 0.5
    };
    let a = net.first()?;
    let b = net.last()?;
    let (z0, z1) = (height(a), height(b));
    let (start, end) = (way(a)?, way(b)?);
    let mut turn = 0.0;
    let mut previous = start;
    for next in net.iter().step_by(2).skip(1) {
        let radial = way(next)?;
        let step = angle(axis, previous, radial);
        if !(step.abs() > 0.0 && step.abs() < PI - tol.angle && (turn == 0.0 || turn * step > 0.0))
        {
            return None;
        }
        turn += step;
        previous = radial;
    }
    if net.len().is_multiple_of(2) || turn.abs() < TAU - tol.angle {
        return None;
    }
    let rise = (z1 - z0) / turn;
    let at = |t: f64| origin + axis * (z0 + rise * t);
    if !profile.holds(*a, at(0.0), start, axis, 1.0, tol) {
        return None;
    }
    let mut t = 0.0;
    for span in net.windows(3).step_by(2) {
        let [p, mid, q] = span else { return None };
        let (u, v) = (way(p)?, way(q)?);
        let step = angle(axis, u, v);
        let w = (step * 0.5).det_cos();
        if !profile.holds(
            *mid,
            at(t + step * 0.5),
            (u + v).normalized()?,
            axis,
            w,
            tol,
        ) || !profile.holds(*q, at(t + step), v, axis, 1.0, tol)
        {
            return None;
        }
        t += step;
    }
    let (at_lo, at_hi) = if z0 < z1 { (start, end) } else { (end, start) };
    Some(Sweep {
        lo: z0.min(z1),
        hi: z0.max(z1),
        at_lo,
        at_hi,
        lead: rise * TAU,
    })
}

/// Read one pair of flanks per start, in any start order. The caller supplies
/// the complete set of grooves bounded by the same crest cylinder, with the
/// actual root and square stop at the trims. A free end may extend into air.
/// Through threads, interior bands, runouts and ambiguous cuts stay unclassified.
#[must_use]
pub fn thread(stock: Cylinder, grooves: &[&[Column]], tol: Tolerance) -> Option<Thread> {
    if !tol.valid() {
        return None;
    }
    let axis = stock.axis(tol)?;
    let [origin, end] = stock.ends;
    let length = end.dist(origin);
    let profile = Profile::read(*grooves.first()?.first()?, stock, axis, tol)?;
    let mut cuts = grooves
        .iter()
        .map(|g| sweep(g, &profile, origin, axis, tol));
    let first = cuts.next()??;
    let starts = grooves.len();
    let pitch = first.lead.abs() / starts as f64;
    let half = profile.opening * 0.5;
    // The width passes through half a pitch between the root and crest.
    // Neighbouring teeth must leave a real flat on the cylinder.
    if !(pitch.is_finite()
        && profile.bottom + tol.length < pitch * 0.5
        && profile.opening > pitch * 0.5 + tol.length
        && profile.opening + tol.length < pitch
        && first.hi - first.lo >= first.lead.abs() - tol.length)
    {
        return None;
    }
    let span = if first.lo <= tol.length
        && first.hi + half < length - tol.length
        && first.hi > half + tol.length
    {
        [0.0, first.hi]
    } else if first.hi >= length - tol.length
        && first.lo - half > tol.length
        && first.lo + half < length - tol.length
    {
        [length, first.lo]
    } else {
        return None;
    };
    let [from, stop] = span;
    if (stop - from).abs() < first.lead.abs() - tol.length
        || first.lo < -pitch - tol.length
        || first.hi > length + pitch + tol.length
    {
        return None;
    }
    let spacing = TAU / starts as f64;
    let mut phases = vec![0.0];
    for cut in cuts {
        let cut = cut?;
        let shift = angle(axis, first.at_lo, cut.at_lo);
        let tail = angle(axis, first.at_hi, cut.at_hi);
        if !((first.lead - cut.lead).abs() <= tol.length
            && (first.lo - cut.lo).abs() <= tol.length
            && (first.hi - cut.hi).abs() <= tol.length
            && (shift - tail).det_sin().abs() <= tol.angle.det_sin()
            && (shift - tail).det_cos() > 0.0)
        {
            return None;
        }
        phases.push(shift.rem_euclid(TAU));
    }
    phases.sort_by(f64::total_cmp);
    if spacing <= 2.0 * tol.angle
        || phases
            .iter()
            .enumerate()
            .any(|(i, phase)| (phase - i as f64 * spacing).abs() > tol.angle)
    {
        return None;
    }
    Some(Thread {
        pitch,
        starts,
        left_hand: first.lead < 0.0,
        internal: !stock.outward,
        diameter: 2.0 * stock.radius.max(profile.root),
        minor: 2.0 * stock.radius.min(profile.root),
        crest_flat: pitch - profile.opening,
        span,
        stop_direction: if from < stop {
            first.at_hi
        } else {
            first.at_lo
        },
    })
}

#[cfg(test)]
#[path = "shaft_tests.rs"]
mod tests;
