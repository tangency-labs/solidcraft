//! Disks that may overlap, taken once: perforation holes of two fields over one area, whose
//! material is gone once however many holes cover it. The disks are taken in one order, the fixed
//! ones first, then the widest first, and each answers for what the ones before it leave of it
//! ([`disk_shares`]). What a disk answers for is bounded by arcs of its own circle and of those
//! that bite into it ([`share_outline`]), and integrals over it go round those arcs (Green's
//! theorem, [`PlaneMoments`]), so nothing is tessellated and the shares add up to the union.

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::{PI, TAU};

use cad_values::Vec2;

use crate::bezier::GAUSS_8;
use crate::det::DetMath as _;
use crate::vec_geom::Vec2Geom as _;

/// A disk of the plane: its centre and its radius.
pub type Disk = (Vec2, f64);

/// How near two disks come and still touch (mm). A disk that stands out of another by no more
/// than this is inside it.
pub const TOUCH: f64 = 1e-6;

/// What a disk answers for among disks that may overlap.
#[derive(Clone, Debug, PartialEq)]
pub enum DiskShare {
    /// All of it: no disk before it overlaps it.
    Whole,
    /// Nothing: it lies inside another disk, or is the same disk again.
    Within,
    /// What these, the disks before it that overlap it, leave of it.
    Less(Vec<Disk>),
}

/// Whether a disk is one: its centre a point and its radius a positive number.
#[must_use]
pub fn is_disk(&(c, r): &Disk) -> bool {
    c.x.is_finite() && c.y.is_finite() && r.is_finite() && r > 0.0
}

/// What each of `disks` answers for, so that together they make their union: every disk with
/// whether it is fixed. A fixed one is whole whatever it overlaps (the caller's fixed disks are
/// apart), and so is every disk when one of them is none ([`is_disk`]).
#[must_use]
pub fn disk_shares(disks: &[(Disk, bool)]) -> Vec<DiskShare> {
    let mut out = vec![DiskShare::Whole; disks.len()];
    if !disks.iter().all(|(h, _)| is_disk(h)) {
        return out;
    }
    let circles: Vec<Disk> = disks.iter().map(|(h, _)| *h).collect();
    let mut near: Vec<Vec<usize>> = vec![Vec::new(); disks.len()];
    let Ok(()) = near_disks(&circles, |a, b| {
        for (one, other) in [(a, b), (b, a)] {
            if let Some(list) = near.get_mut(one) {
                list.push(other);
            }
        }
        Ok::<(), std::convert::Infallible>(())
    });
    if near.iter().all(Vec::is_empty) {
        return out;
    }
    let mut order: Vec<(usize, Disk, bool)> = disks
        .iter()
        .enumerate()
        .map(|(k, &(h, fixed))| (k, h, fixed))
        .collect();
    order.sort_by(|(i, (_, a), s), (j, (_, b), z)| z.cmp(s).then(b.total_cmp(a)).then(i.cmp(j)));
    // Which disks came before, and are not inside another.
    let mut kept = vec![false; disks.len()];
    for (k, (c, r), fixed) in order {
        let mut before: Vec<usize> = near
            .get(k)
            .into_iter()
            .flatten()
            .copied()
            .filter(|&o| kept.get(o) == Some(&true))
            .collect();
        before.sort_unstable();
        before.dedup();
        let bites: Vec<Disk> = before
            .iter()
            .filter_map(|&o| circles.get(o).copied())
            .filter(|(o, or)| c.dist(*o) < r + or)
            .collect();
        let share = if fixed || bites.is_empty() {
            DiskShare::Whole
        } else if bites.iter().any(|(o, or)| c.dist(*o) + r <= or + TOUCH) {
            DiskShare::Within
        } else {
            DiskShare::Less(bites)
        };
        if let Some(slot) = kept.get_mut(k) {
            *slot = share != DiskShare::Within;
        }
        if let Some(slot) = out.get_mut(k) {
            *slot = share;
        }
    }
    out
}

impl DiskShare {
    /// The area this share is of the disk `(c, r)`.
    #[must_use]
    pub fn area(&self, (c, r): Disk) -> f64 {
        match self {
            DiskShare::Whole => PI * r * r,
            DiskShare::Within => 0.0,
            DiskShare::Less(bites) => PlaneMoments::of(c, &share_outline((c, r), bites))
                .area
                .max(0.0),
        }
    }
}

/// One size of disk's grid in [`near_disks`]: its cells' width, and the disks in each cell.
type SizeGrid = (f64, HashMap<(i64, i64), Vec<usize>>);

/// Calls `meet` once for each two of `disks` that overlap, touch or come within [`TOUCH`] of each
/// other, and stops at its first error. Found from the narrower of the two: each disk is compared
/// with those of its own size and each wider one (radii within a factor of two) in its own and the
/// neighbouring cells of that size's grid. A size's cells are as wide as its widest disk and the
/// contact distance, so two disks that touch lie at most a cell apart.
pub fn near_disks<E>(
    disks: &[Disk],
    mut meet: impl FnMut(usize, usize) -> Result<(), E>,
) -> Result<(), E> {
    let size = |r: f64| r.det_log2().floor() as i32;
    let key = |p: Vec2, cell: f64| ((p.x / cell).floor() as i64, (p.y / cell).floor() as i64);
    let mut grids: BTreeMap<i32, SizeGrid> = BTreeMap::new();
    for h in disks {
        let (cell, _) = grids
            .entry(size(h.1))
            .or_insert_with(|| (TOUCH, HashMap::new()));
        *cell = cell.max(2.0 * h.1 + TOUCH);
    }
    for (k, h) in disks.iter().enumerate() {
        if let Some((cell, grid)) = grids.get_mut(&size(h.1)) {
            grid.entry(key(h.0, *cell)).or_default().push(k);
        }
    }
    for (k, &(c, r)) in disks.iter().enumerate() {
        let own = size(r);
        for (&wide, (cell, grid)) in grids.range(own..) {
            let (i, j) = key(c, *cell);
            for di in -1..=1 {
                for dj in -1..=1 {
                    for &o in grid
                        .get(&(i.saturating_add(di), j.saturating_add(dj)))
                        .into_iter()
                        .flatten()
                    {
                        let Some(&(oc, or)) = disks.get(o) else {
                            continue;
                        };
                        // Two disks of one size are compared once, from the first.
                        if (wide > own || o > k) && c.dist(oc) <= r + or + TOUCH {
                            meet(k, o)?;
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// A piece of a share's outline: round `centre` at `radius` from the angle `from` to `to`
/// (counter-clockwise, `from < to`). `sign` is 1 where the share lies inside the circle, −1 where
/// it lies outside, along a disk that bites into it (the outline runs the other way there).
#[derive(Clone, Copy, Debug)]
pub struct Arc {
    /// Its circle's centre.
    pub centre: Vec2,
    /// Its circle's radius.
    pub radius: f64,
    /// The angle it starts at.
    pub from: f64,
    /// The angle it ends at.
    pub to: f64,
    /// Which side of the circle the share lies on.
    pub sign: f64,
}

impl Arc {
    /// The point of the circle at the angle whose sine and cosine these are.
    #[must_use]
    pub fn at(&self, (sin, cos): (f64, f64)) -> Vec2 {
        Vec2::new(
            self.centre.x + self.radius * cos,
            self.centre.y + self.radius * sin,
        )
    }

    /// The ranges of its angle along which it runs between the lines y = `y0` and y = `y1`.
    #[must_use]
    pub fn between(&self, y0: f64, y1: f64) -> Vec<(f64, f64)> {
        let mut ends = vec![self.from, self.to];
        for y in [y0, y1] {
            let sin = (y - self.centre.y) / self.radius;
            if sin.abs() < 1.0 {
                let b = sin.det_asin();
                let met = [b, PI - b].map(|b| b.rem_euclid(TAU));
                ends.extend(met.into_iter().filter(|b| *b > self.from && *b < self.to));
            }
        }
        ends.sort_by(f64::total_cmp);
        let ranges = ends.iter().copied().zip(ends.iter().copied().skip(1));
        ranges
            .filter(|(from, to)| {
                // A range crosses neither line but may touch one, at its middle say: two points of
                // it say which side it is on.
                let y = |t: f64| self.at((from + (to - from) * t).det_sin_cos()).y;
                let y = (y(0.25) + y(0.75)) / 2.0;
                y > y0 && y < y1
            })
            .collect()
    }
}

/// The outline of what `bites` leave of `disk`: the arcs of its circle outside them all, and
/// those of theirs inside it and outside the other bites.
#[must_use]
pub fn share_outline(disk: Disk, bites: &[Disk]) -> Vec<Arc> {
    let mut out = Vec::new();
    let mut add = |(centre, radius): Disk, taken: Vec<(f64, f64)>, sign: f64| {
        out.extend(gaps(taken).into_iter().map(|(from, to)| Arc {
            centre,
            radius,
            from,
            to,
            sign,
        }));
    };
    add(
        disk,
        bites.iter().flat_map(|&b| inside(disk, b)).collect(),
        1.0,
    );
    for (k, &bite) in bites.iter().enumerate() {
        let mut taken: Vec<(f64, f64)> = bites
            .iter()
            .enumerate()
            .filter(|(o, _)| *o != k)
            .flat_map(|(_, &b)| inside(bite, b))
            .collect();
        taken.extend(gaps(inside(bite, disk)));
        add(bite, taken, -1.0);
    }
    out
}

/// Where the first circle runs inside the second: ranges of its angle within [0, 2π].
fn inside((c, r): Disk, (o, or): Disk) -> Vec<(f64, f64)> {
    let d = c.dist(o);
    if d + r <= or {
        return vec![(0.0, TAU)];
    }
    if d >= r + or || d + or <= r {
        return Vec::new();
    }
    let half = ((d * d + r * r - or * or) / (2.0 * d * r))
        .clamp(-1.0, 1.0)
        .det_acos();
    let middle = (o.y - c.y).det_atan2(o.x - c.x);
    let from = (middle - half).rem_euclid(TAU);
    let to = from + 2.0 * half;
    if to <= TAU {
        vec![(from, to)]
    } else {
        vec![(from, TAU), (0.0, to - TAU)]
    }
}

/// What `taken`, ranges within [0, 2π], leave of the whole turn.
fn gaps(mut taken: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    taken.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut out, mut at) = (Vec::new(), 0.0);
    for (from, to) in taken {
        if from > at {
            out.push((at, from));
        }
        at = to.max(at);
    }
    if at < TAU {
        out.push((at, TAU));
    }
    out
}

/// The moments of a region of the plane about a point, and its outline's length.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlaneMoments {
    /// Its area.
    pub area: f64,
    /// ∫ x and ∫ y.
    pub first: [f64; 2],
    /// ∫ x², ∫ x y and ∫ y².
    pub second: [f64; 3],
    /// Its outline's length, what lies along a disk that bites into it taken off: what a share
    /// adds to the outline of the union.
    pub length: f64,
}

impl PlaneMoments {
    /// Those of the region `outline` bounds, about `about`. Each is ∮ F dy with ∂F/∂x the
    /// integrand: a trigonometric polynomial of degree four at most along an arc, which eight Gauss
    /// points every eighth of a turn take to round-off.
    #[must_use]
    pub fn of(about: Vec2, outline: &[Arc]) -> PlaneMoments {
        let mut m = PlaneMoments::default();
        for arc in outline {
            let sweep = arc.to - arc.from;
            m.length += arc.sign * arc.radius * sweep;
            let n = (sweep / (PI / 4.0)).ceil().clamp(1.0, 8.0);
            let step = sweep / n;
            for k in 0..n as usize {
                let middle = arc.from + step * (k as f64 + 0.5);
                for (node, weight) in GAUSS_8 {
                    let (sin, cos) = (middle + step / 2.0 * node).det_sin_cos();
                    let Vec2 { x, y } = arc.at((sin, cos)) - about;
                    let dy = arc.sign * arc.radius * cos * weight * step / 2.0;
                    m.area += x * dy;
                    m.first[0] += x * x / 2.0 * dy;
                    m.first[1] += x * y * dy;
                    m.second[0] += x * x * x / 3.0 * dy;
                    m.second[1] += x * x * y / 2.0 * dy;
                    m.second[2] += x * y * y * dy;
                }
            }
        }
        m
    }

    /// The region's centroid from that point, and ∫ x², ∫ x y and ∫ y² about the centroid.
    #[must_use]
    pub fn central(&self) -> ([f64; 2], [f64; 3]) {
        let [x, y] = self.first.map(|f| f / self.area);
        let [xx, xy, yy] = self.second;
        (
            [x, y],
            [
                xx - self.first[0] * x,
                xy - self.first[0] * y,
                yy - self.first[1] * y,
            ],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() <= 1e-11 * b.abs().max(1.0), "{a} against {b}");
    }

    /// The area two circles of radii `r` and `s`, `d` apart, share.
    fn lens(r: f64, s: f64, d: f64) -> f64 {
        let part = |r: f64, s: f64| {
            let x = (d * d + r * r - s * s) / (2.0 * d);
            r * r * (x / r).det_acos() - x * (r * r - x * x).sqrt()
        };
        part(r, s) + part(s, r)
    }

    fn total(disks: &[(Disk, bool)]) -> f64 {
        disks
            .iter()
            .zip(disk_shares(disks))
            .map(|((h, _), share)| share.area(*h))
            .sum()
    }

    /// The same disk twice, and one inside another, count once whichever comes first; a fixed one
    /// is whole, and a wider one round it answers for the ring.
    #[test]
    fn a_disk_inside_another_answers_for_nothing() {
        let (small, big) = ((Vec2::new(3.2, 4.0), 1.0), (Vec2::new(3.0, 4.0), 2.0));
        assert_eq!(
            disk_shares(&[(big, false), (big, false)]),
            [DiskShare::Whole, DiskShare::Within]
        );
        assert_eq!(
            disk_shares(&[(big, false), (big, true)]),
            [DiskShare::Within, DiskShare::Whole]
        );
        assert_eq!(
            disk_shares(&[(small, false), (big, false)]),
            [DiskShare::Within, DiskShare::Whole]
        );
        assert_eq!(
            disk_shares(&[(small, true), (big, false)]),
            [DiskShare::Whole, DiskShare::Less(vec![small])]
        );
        close(total(&[(small, true), (big, false)]), 4.0 * PI);
        // Two that overlap, the first whole; and two that touch, both whole.
        let beside = (Vec2::new(5.0, 4.0), 1.0);
        assert_eq!(
            disk_shares(&[(small, false), (beside, false)]),
            [DiskShare::Whole, DiskShare::Less(vec![small])]
        );
        let touching = (Vec2::new(5.2, 4.0), 1.0);
        assert_eq!(
            disk_shares(&[(small, false), (touching, false)]),
            [DiskShare::Whole, DiskShare::Whole]
        );
        assert_eq!(
            disk_shares(&[((Vec2::new(f64::NAN, 0.0), 1.0), false); 2]),
            [DiskShare::Whole, DiskShare::Whole]
        );
    }

    /// Two disks that overlap make their two disks less the lens they share, at any angle, and
    /// three round a point the union inclusion and exclusion gives: three unit circles through a
    /// common point, their centres 120° apart, cover the disks less three lenses (the three share
    /// that point only).
    #[test]
    fn disks_that_overlap_make_their_union() {
        for k in 0..12 {
            let (sin, cos) = (f64::from(k) * 0.53).det_sin_cos();
            for (r, s, d) in [
                (2.0, 2.0, 1.0),
                (2.0, 1.0, 1.5),
                (1.0, 2.0, 2.9),
                (2.0, 1.0, 1.05),
                (2.5, 2.5, 0.001),
            ] {
                let disks = [
                    ((Vec2::new(7.0, -3.0), r), false),
                    ((Vec2::new(7.0 + d * cos, -3.0 + d * sin), s), false),
                ];
                close(total(&disks), PI * (r * r + s * s) - lens(r, s, d));
            }
        }
        let at = |k: f64| {
            let (sin, cos) = (0.3 + k * TAU / 3.0).det_sin_cos();
            ((Vec2::new(cos, sin), 1.0), false)
        };
        close(
            total(&[at(0.0), at(1.0), at(2.0)]),
            3.0 * PI - 3.0 * lens(1.0, 1.0, 3.0f64.sqrt()),
        );
    }

    /// Where a circle runs between two lines, also when it touches one of them at its top.
    #[test]
    fn an_arc_is_split_at_the_lines_it_crosses() {
        let disk = (Vec2::new(4.0, 1.0), 2.0);
        let [circle] = share_outline(disk, &[])[..] else {
            panic!("one circle")
        };
        let length = |y0: f64, y1: f64| -> f64 {
            circle
                .between(y0, y1)
                .iter()
                .map(|(from, to)| to - from)
                .sum()
        };
        close(length(2.0, 3.0), TAU / 3.0);
        close(length(-1.0, 2.0), TAU * 2.0 / 3.0);
        close(length(3.0, 9.0), 0.0);
        close(length(-9.0, 3.0), TAU);
    }

    /// The moments of a share: a disk less a smaller one off its centre, by subtraction.
    #[test]
    fn a_share_has_the_moments_of_the_disks_it_is_made_of() {
        let (c, r, o, s) = (Vec2::new(10.0, 5.0), 2.0, Vec2::new(10.7, 4.6), 0.8);
        let m = PlaneMoments::of(c, &share_outline((c, r), &[(o, s)]));
        let (big, small) = (PI * r * r, PI * s * s);
        close(m.area, big - small);
        close(m.first[0], -small * 0.7);
        close(m.first[1], small * 0.4);
        close(
            m.second[0],
            big * r * r / 4.0 - small * (s * s / 4.0 + 0.49),
        );
        close(m.second[1], small * 0.28);
        close(
            m.second[2],
            big * r * r / 4.0 - small * (s * s / 4.0 + 0.16),
        );
        close(m.length, TAU * (r - s));
        let ([x, y], [xx, xy, yy]) = m.central();
        close(x, m.first[0] / m.area);
        close(y, m.first[1] / m.area);
        close(xx + m.area * x * x, m.second[0]);
        close(xy + m.area * x * y, m.second[1]);
        close(yy + m.area * y * y, m.second[2]);
    }
}
