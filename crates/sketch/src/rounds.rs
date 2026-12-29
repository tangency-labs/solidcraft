//! Rounded corners asked for a larger radius than the lines beside them have room for.

use std::collections::BTreeMap;

use cad_values::Vec2;

use crate::shape::intersect_infinite_lines;
use crate::{ConstraintKind, CurveKind, Sketch};

/// A radius this close (mm) to its dimension is there already.
const SAME_RADIUS: f64 = 1e-9;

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
        // Per line end at a growing arc: the arc, the point its lines meet at and its radius.
        let mut ends: BTreeMap<usize, (usize, Vec2, f64)> = BTreeMap::new();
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
                ends.insert(p, (arc, corner, now));
            }
            lines.extend([first, second]);
        }
        let radius = radius?;
        let mut tight: Option<(usize, f64)> = None;
        for line in lines {
            let (a, b) = self.line_points(line)?;
            let rounds = [a, b].map(|p| ends.get(&p));
            let Some(&(arc, ..)) = rounds.into_iter().flatten().next() else { continue };
            let line = [self.point(a)?, self.point(b)?];
            let limit = cad_geom::sketch::radius_using_up_line(line, rounds.map(|r| r.map(|&(_, corner, now)| (corner, now))));
            if let Some(limit) = limit.filter(|l| *l < radius && tight.is_none_or(|(_, least)| *l < least)) {
                tight = Some((arc, limit));
            }
        }
        let (arc, largest) = tight?;
        Some(TightRound { arc: self.curves.get(arc)?.id.clone(), radius, largest })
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
