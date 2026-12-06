//! Associative pitch circles: a centre line circle through the centres of three or more holes
//! seen face-on in one view, with a radial centre line through each hole.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use solidcraft_geom::paper::MAX_SIDE_MM;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::{Plane, Vec2, Vec3};
use solidcraft_kernel::{affine, planar};

use super::by_id::Record;
use super::dimension::{Lookup, ModelEdge, Status, check_edge};
use super::{Drawing, require};
use crate::{DocError, Document, Model, Result, ids};

/// Maximum number of pitch circles in one drawing.
pub const MAX_CENTRE_CIRCLES: usize = 10_000;
/// The fewest holes a pitch circle goes through: two holes make a centre line.
pub const MIN_CIRCLE_HOLES: usize = 3;
/// The most holes one pitch circle goes through.
pub const MAX_CIRCLE_HOLES: usize = 1024;

/// A centre line circle through the centres of `holes`, each a circular rim edge, in `view`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CentreCircle {
    #[serde(with = "crate::ids")]
    pub id: u64,
    #[serde(with = "crate::ids")]
    pub view: u64,
    pub holes: Vec<ModelEdge>,
    /// How far each radial line runs past its hole, in millimetres on paper.
    pub overshoot_mm: f64,
}

impl Record for CentreCircle {
    fn id(&self) -> u64 {
        self.id
    }
}

/// The circle as the model is now: its centre and each hole's centre in the design frame, and the
/// circle's and each hole's radius in model millimetres.
#[derive(Clone, Debug, PartialEq)]
pub struct Circle {
    pub centre: Vec3,
    pub radius_mm: f64,
    pub holes: Vec<(Vec3, f64)>,
}

/// Current geometry and status, derived from the model rather than saved.
#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub status: Status,
    pub circle: Option<Circle>,
    pub exact: bool,
}

impl Document {
    /// Finds each hole face-on, as a centre mark does, then the one circle through their centres
    /// in the view's plane. Never a best fit: a centre off the circle by more than the bodies'
    /// tolerance leaves it unmeasurable, naming that hole.
    pub fn resolve_centre_circles(&self, model: &Model, drawing: &Drawing, wanted: &[u64]) -> Result<Vec<Resolved>> {
        let mut lookup = Lookup::new(self, model);
        wanted
            .iter()
            .map(|id| {
                let circle = drawing.centre_circle(*id).ok_or_else(|| DocError::Unknown(format!("centre circle {}", ids::encode(*id))))?;
                let basis = drawing.resolve_view(circle.view)?.basis;
                Ok(match resolve(&mut lookup, circle, &basis) {
                    Ok((circle, exact)) => Resolved { status: Status::Ok, circle: Some(circle), exact },
                    Err(status) => Resolved { status, circle: None, exact: false },
                })
            })
            .collect()
    }
}

fn resolve(lookup: &mut Lookup<'_>, circle: &CentreCircle, basis: &Plane) -> std::result::Result<(Circle, bool), Status> {
    let (mut holes, mut exact, mut tol) = (Vec::with_capacity(circle.holes.len()), true, 0.0_f64);
    for edge in &circle.holes {
        let (radius, points, found_exactly) = lookup.whole_arc(edge, basis)?;
        holes.push((points[0], radius));
        exact &= found_exactly;
        tol = tol.max(lookup.tolerance(edge)?);
    }
    let flat: Vec<Vec2> = holes.iter().map(|(centre, _)| basis.to_local(*centre)).collect();
    let (centre, radius_mm) = circle_through(&flat, tol).map_err(|off| match off {
        Off::Line => Status::Unmeasurable("the hole centres lie on one line, not a circle".into()),
        Off::Circle(i, by) => Status::Unmeasurable(format!(
            "the hole centres don't lie on one circle: hole `{}` is {by:.3} mm off it",
            circle.holes.get(i).map_or("?", |edge| edge.name.as_str())
        )),
    })?;
    Ok((Circle { centre: basis.to_world(centre), radius_mm, holes }, exact))
}

/// Why points have no one circle through them.
#[derive(Debug, PartialEq)]
enum Off {
    /// They lie on one line (or on one point).
    Line,
    /// Point `.0` is `.1` off the circle through the others.
    Circle(usize, f64),
}

/// The circle through all of `points` to within `tol`: its centre and radius. It is the circle
/// through three of them spread as far apart as they go (the first, the farthest from it, and the
/// farthest from the line through those two), and every point must lie on it.
fn circle_through(points: &[Vec2], tol: f64) -> std::result::Result<(Vec2, f64), Off> {
    let a = *points.first().ok_or(Off::Line)?;
    let farthest = |key: &dyn Fn(Vec2) -> f64| points.iter().copied().max_by(|p, q| key(*p).total_cmp(&key(*q))).ok_or(Off::Line);
    let b = farthest(&|p| p.dist(a))?;
    let along = planar::unit_between([a.x, a.y], [b.x, b.y]).ok_or(Off::Line)?;
    let c = farthest(&|p| off_line(a, along, p).abs())?;
    if off_line(a, along, c).abs() <= tol {
        return Err(Off::Line);
    }
    let (centre, radius, _) = planar::three_point_circle([a.x, a.y], [b.x, b.y], [c.x, c.y]).ok_or(Off::Line)?;
    let centre = Vec2::from(centre);
    match points.iter().map(|p| (p.dist(centre) - radius).abs()).enumerate().find(|(_, off)| !(*off <= tol)) {
        Some((i, off)) => Err(Off::Circle(i, off)),
        None => Ok((centre, radius)),
    }
}

/// How far `p` stands off the line through `a` along the unit `along`, positive on its left: the
/// distance from `a` along the line's left normal.
fn off_line(a: Vec2, along: [f64; 2], p: Vec2) -> f64 {
    affine::distance_along([a.x, a.y, 0.0], [-along[1], along[0], 0.0], [p.x, p.y, 0.0])
}

/// Whether `holes` names one hole twice: the same edge of the same body, on the same occurrence.
pub fn names_a_hole_twice(holes: &[ModelEdge]) -> bool {
    let distinct: BTreeSet<_> = holes.iter().map(|e| (&e.body, e.origin_feature, &e.name, &e.path)).collect();
    distinct.len() != holes.len()
}

impl Drawing {
    pub fn add_centre_circles(&mut self, circles: impl IntoIterator<Item = Arc<CentreCircle>>) {
        self.centre_circles.add(circles);
    }

    pub fn centre_circle(&self, id: u64) -> Option<&CentreCircle> {
        self.centre_circles.by_id(id)
    }

    pub fn centre_circle_index(&self, id: u64) -> Option<usize> {
        self.centre_circles.index_of(id)
    }

    pub(super) fn check_centre_circles(&self) -> Result<()> {
        self.centre_circles.check(MAX_CENTRE_CIRCLES, "centre circle", |circle| {
            require(self.view(circle.view).is_some(), || format!("it is on view {}, which the drawing doesn't have", ids::encode(circle.view)))?;
            require((MIN_CIRCLE_HOLES..=MAX_CIRCLE_HOLES).contains(&circle.holes.len()), || {
                format!("a centre circle goes through {MIN_CIRCLE_HOLES} to {MAX_CIRCLE_HOLES} holes")
            })?;
            circle.holes.iter().try_for_each(check_edge)?;
            require(!names_a_hole_twice(&circle.holes), || "it names a hole twice".into())?;
            require(circle.overshoot_mm.is_finite() && (0.0..=MAX_SIDE_MM).contains(&circle.overshoot_mm), || {
                format!("its paper overshoot is 0 to {MAX_SIDE_MM} mm")
            })
        })
    }
}

#[cfg(test)]
#[path = "centre_circle_tests.rs"]
mod tests;
