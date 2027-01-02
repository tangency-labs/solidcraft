//! Ellipses drawn with their axes whose major end is moved while it is held, as one placed by a
//! parameter is: the solve keeps the centre where it was drawn (#44794).
//!
//! The centre bisects both axis lines, so a solve that moves everything as little as it can shares
//! the move of the held end out over the centre and the other ends: the centre drifts, and the
//! ellipse gets another size than it was given.

use cad_values::Vec2;
use solidcraft_geom::prelude::*;

use crate::{ConstraintKind, CurveKind, Sketch};

/// A point this near (mm) to its place is there.
const SAME_PLACE: f64 = 1e-6;

/// An ellipse whose held major end is no longer opposite the other end of its major axis line.
#[derive(Debug)]
pub(crate) struct MovedAxis {
    pub(crate) ellipse: usize,
    /// Its centre, and where that is.
    pub(crate) centre: (usize, Vec2),
    /// Its minor radius: the dimension's where it has one.
    pub(crate) radius: f64,
    /// The free ends of its axis lines, and where they belong about the centre.
    pub(crate) ends: Vec<(usize, Vec2)>,
}

impl Sketch {
    /// The ellipses whose held major end was moved and whose axis lines did not follow yet.
    pub(crate) fn moved_ellipse_axes(&self) -> Vec<MovedAxis> {
        let mut out = Vec::new();
        let mut locked = None;
        for (e, curve) in self.curves.iter().enumerate() {
            let CurveKind::Ellipse { c, m, r } = curve.kind else { continue };
            if curve.link.is_some() {
                continue;
            }
            let locked = locked.get_or_insert_with(|| self.locked_points());
            let free = |p: usize| locked.get(p) == Some(&false);
            if !free(c) || free(m) {
                continue;
            }
            let Some((Some((major, opposite)), minor)) = self.ellipse_axis_lines(e) else { continue };
            let (Some(centre), Some(end), Some(was)) = (self.point(c), self.point(m), self.point(opposite)) else { continue };
            let there = centre * 2.0 - end;
            if !(was.dist(there) > SAME_PLACE) {
                continue;
            }
            let radius = self.constraints.iter().filter(|k| !k.driven).find_map(|k| match k.kind {
                ConstraintKind::Radius { c, value } if c == e => Some(value),
                _ => None,
            });
            let radius = radius.unwrap_or(r);
            let mut ends = vec![(opposite, there)];
            // A diameter drawn at a slant is no minor axis: only a line held square is.
            let square = |l: usize| {
                let pair = |a: usize, b: usize| (a, b) == (l, major) || (a, b) == (major, l);
                self.constraints.iter().any(|k| !k.driven && matches!(k.kind, ConstraintKind::Perpendicular { a, b } if pair(a, b)))
            };
            let minor = minor.filter(|(l, ..)| square(*l));
            // With the major end on the centre there is no direction: the minor axis stays.
            if let (Some((_, a, b)), Some(direction)) = (minor, cad_geom::sketch::line_direction(centre, end))
                && let Some(at) = self.point(a)
            {
                // Each end stays on its side of the major axis.
                let across = direction.perp() * radius;
                let across = if cad_geom::sketch::along(at - centre, across) < 0.0 { -across } else { across };
                ends.extend([(a, centre + across), (b, centre - across)]);
            }
            ends.retain(|(p, _)| free(*p));
            out.push(MovedAxis { ellipse: e, centre: (c, centre), radius, ends });
        }
        out
    }
}
