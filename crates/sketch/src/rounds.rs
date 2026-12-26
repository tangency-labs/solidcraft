//! Rounded corners whose radius changes: the arc grows or shrinks in its corner, and the lines
//! beside it stay on their supports.

use std::collections::BTreeMap;

use cad_values::Vec2;
use solidcraft_geom::prelude::*;

use crate::shape::intersect_infinite_lines;
use crate::{ConstraintKind, CurveKind, Sketch};

/// A radius this close (mm) to its dimension is there already.
const SAME_RADIUS: f64 = 1e-9;

/// How many radii the centre of a rounded corner may be from the point where its two lines meet for
/// the arc to be scaled about that point: lines at 29 degrees or more. The arc's centre moves by as
/// many times the change of the radius. The round end of a tab whose sides are nearly parallel would
/// slide far along it, the lines meeting far away.
const CORNER_REACH: f64 = 4.0;

/// A rounded corner asked for a larger radius than the lines beside it have room for.
#[derive(Clone, Debug, PartialEq)]
pub struct TightRound {
    /// The arc of the corner.
    pub arc: String,
    /// The radius it is asked for.
    pub radius: f64,
    /// The radius at which a line beside it has no length left.
    pub largest: f64,
}

impl Sketch {
    /// The rounded corner that has no room for the radius `asked` gives it, the lines of this solved
    /// sketch staying where they are. `asked` is the same sketch with new dimension values. `None`
    /// when every corner has room, or when the corners that change do not all grow to one radius:
    /// there is no single largest one then.
    ///
    /// An arc tangent to two lines scales about the point where they meet, so each end of a line
    /// moves along it in proportion to the radius: the length left is linear in the radius.
    pub fn round_without_room(&self, asked: &Sketch) -> Option<TightRound> {
        // Per line end at a growing arc: the arc and how far the end moves per mm of radius.
        let mut ends: BTreeMap<usize, (usize, f64, Vec2)> = BTreeMap::new();
        let mut lines = std::collections::BTreeSet::new();
        let mut radius: Option<f64> = None;
        for (arc, wanted) in asked.dimensioned_radii() {
            let Some(CurveKind::Arc { a, b, .. }) = self.curves.get(arc).map(|x| x.kind.clone()) else { continue };
            let Some(now) = self.radius(arc).filter(|r| *r > SAME_RADIUS) else { continue };
            if (wanted - now).abs() <= SAME_RADIUS {
                continue;
            }
            let (Some(first), Some(second)) = (self.tangent_line_at(arc, a), self.tangent_line_at(arc, b)) else { continue };
            let Some(corner) = self.lines_corner(first, second) else { continue };
            if wanted < now || radius.is_some_and(|r| (r - wanted).abs() > SAME_RADIUS) {
                return None;
            }
            radius = Some(wanted);
            for p in [a, b] {
                let per_mm = (self.point(p)? - corner) * (1.0 / now);
                ends.insert(p, (arc, now, per_mm));
            }
            lines.extend([first, second]);
        }
        let radius = radius?;
        let mut tight: Option<(usize, f64)> = None;
        for line in lines {
            let (a, b) = self.line_points(line)?;
            let (from, to) = (self.point(a)?, self.point(b)?);
            let Some(along) = (to - from).normalized() else { continue };
            // The length left at radius r is `left - r * used`.
            let (mut left, mut used, mut arc) = (from.dist(to), 0.0, None);
            for (p, outward) in [(a, -1.0), (b, 1.0)] {
                if let Some(&(at, now, per_mm)) = ends.get(&p) {
                    let shorter = -outward * per_mm.dot(along);
                    left += now * shorter;
                    used += shorter;
                    arc = arc.or(Some(at));
                }
            }
            let (Some(arc), true) = (arc, used > 0.0) else { continue };
            let limit = left / used;
            if limit.is_finite() && limit > 0.0 && limit < radius && tight.is_none_or(|(_, l)| limit < l) {
                tight = Some((arc, limit));
            }
        }
        let (arc, largest) = tight?;
        Some(TightRound { arc: self.curves.get(arc)?.id.clone(), radius, largest })
    }

    /// Puts each arc that rounds the corner of two lines, tangent to both at its ends, at the radius
    /// its dimension gives (its own, or through Equal constraints), and the ends of the two lines
    /// with it: the arc is scaled about the point where the lines meet, so the lines only get longer
    /// or shorter. An arc more than [`CORNER_REACH`] radii from that point is left as it is.
    /// Returns whether any arc changed. Where a line has no room for the new arc, or a
    /// point that would move is held, nothing does and the answer is `false`.
    ///
    /// Other constraints are not looked at: solve the sketch afterwards.
    pub fn fit_rounds_to_radii(&mut self) -> bool {
        let radii = self.dimensioned_radii();
        let locked = self.locked_points();
        let mut moved: BTreeMap<usize, Vec2> = BTreeMap::new();
        let mut lines = Vec::new();
        for (&arc, &radius) in &radii {
            let Some(CurveKind::Arc { c, a, b }) = self.curves.get(arc).map(|x| x.kind.clone()) else { continue };
            let Some(now) = self.radius(arc) else { continue };
            if (radius - now).abs() <= SAME_RADIUS || now <= SAME_RADIUS {
                continue;
            }
            let (Some(first), Some(second)) = (self.tangent_line_at(arc, a), self.tangent_line_at(arc, b)) else { continue };
            let Some(corner) = self.lines_corner(first, second) else { continue };
            if self.point(c).is_none_or(|at| at.dist(corner) > CORNER_REACH * now) {
                continue;
            }
            for p in [c, a, b] {
                let Some(at) = self.point(p) else { return false };
                let to = corner + (at - corner) * (radius / now);
                if locked.get(p) != Some(&false) || !to.is_finite() || moved.insert(p, to).is_some() {
                    return false;
                }
            }
            lines.extend([first, second]);
        }
        let new = |p: usize| moved.get(&p).copied().or_else(|| self.point(p));
        let room = lines.iter().all(|&l| {
            let Some((a, b)) = self.line_points(l) else { return false };
            matches!((self.point(a), self.point(b), new(a), new(b)), (Some(a), Some(b), Some(na), Some(nb)) if (nb - na).dot(b - a) > 0.0)
        });
        if moved.is_empty() || !room {
            return false;
        }
        for (p, to) in moved {
            if let Some(point) = self.points.get_mut(p) {
                point.pos = to;
            }
        }
        true
    }

    /// The radius of each curve a driving radius or diameter gives, directly or through Equal.
    fn dimensioned_radii(&self) -> BTreeMap<usize, f64> {
        let driving = || self.constraints.iter().filter(|c| !c.driven);
        let mut radii: BTreeMap<usize, f64> = driving()
            .filter_map(|c| match c.kind {
                ConstraintKind::Radius { c, value } => Some((c, value)),
                ConstraintKind::Diameter { c, value } => Some((c, value / 2.0)),
                _ => None,
            })
            .filter(|(_, r)| r.is_finite() && *r > 0.0)
            .collect();
        if radii.is_empty() {
            return radii;
        }
        let equal: Vec<(usize, usize)> =
            driving().filter_map(|c| if let ConstraintKind::Equal { a, b } = c.kind { Some((a, b)) } else { None }).collect();
        loop {
            let known = radii.len();
            for &(a, b) in &equal {
                match (radii.get(&a).copied(), radii.get(&b).copied()) {
                    (Some(r), None) => radii.insert(b, r),
                    (None, Some(r)) => radii.insert(a, r),
                    _ => None,
                };
            }
            if radii.len() == known {
                return radii;
            }
        }
    }

    /// The line that ends at `p`, an end of `arc`, tangent to it.
    fn tangent_line_at(&self, arc: usize, p: usize) -> Option<usize> {
        self.constraints.iter().filter(|c| !c.driven).find_map(|c| {
            let ConstraintKind::Tangent { a, b } = c.kind else { return None };
            let line = if a == arc { b } else { (b == arc).then_some(a)? };
            let (from, to) = self.line_points(line)?;
            (from == p || to == p).then_some(line)
        })
    }

    fn line_points(&self, line: usize) -> Option<(usize, usize)> {
        match self.curves.get(line)?.kind {
            CurveKind::Line { a, b } => Some((a, b)),
            _ => None,
        }
    }

    /// Where the supports of two lines meet.
    fn lines_corner(&self, first: usize, second: usize) -> Option<Vec2> {
        let ((a, b), (c, d)) = (self.line_points(first)?, self.line_points(second)?);
        let (a, b, c, d) = (self.point(a)?, self.point(b)?, self.point(c)?, self.point(d)?);
        intersect_infinite_lines(a, b - a, c, d - c)
    }
}
