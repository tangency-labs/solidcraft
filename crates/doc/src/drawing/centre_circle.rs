//! Associative pitch circles: a centre line circle through the centres of three or more holes
//! seen face-on in one view, with a radial centre line through each hole.

use std::collections::BTreeSet;
use std::sync::Arc;

use cad_geom::circle_points::{common_depth, first_off_circle, line_ends, spread_three};
use serde::{Deserialize, Serialize};
use solidcraft_geom::paper::MAX_SIDE_MM;
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::record::{Plane, Vec2, Vec3};
use solidcraft_kernel::planar;

use super::by_id::Record;
use super::dimension::{Lookup, ModelEdge, Status, check_edge, check_text};
use super::flat_ref::FlatRef;
use super::{Drawing, require};
use crate::{DocError, Document, Model, Result, ids};

/// Maximum number of pitch circles in one drawing.
pub const MAX_CENTRE_CIRCLES: usize = 10_000;
/// The fewest holes a pitch circle goes through: two holes make a centre line.
pub const MIN_CIRCLE_HOLES: usize = 3;
/// The most holes one pitch circle goes through.
pub const MAX_CIRCLE_HOLES: usize = 1024;
/// The text a new pitch circle dimension starts with unless the drawing sets its own: the
/// measured diameter (or radius), then PCD, the pitch circle diameter.
pub const DEFAULT_PITCH_TEXT: &str = "{value} PCD";

/// How near a flat's cut-out centre is to a line or a circle to lie on it, in millimetres: how near
/// `sheet.flat_pattern`'s outline points are to the flat.
const FLAT_TOLERANCE_MM: f64 = 1e-3;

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
    /// Finds each hole face-on, then the one circle through their centres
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

/// How the centres of holes lie in a view's plane, by the pitch circle's own test and tolerance
/// ([`circle_through`]): what the Center Line tool makes of the holes picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoleFit {
    /// On one line (two holes always are): a centre line between the two end holes, named by their
    /// place in the list.
    Line([usize; 2]),
    /// On one circle, and off one line: a pitch circle through them all.
    Circle,
    /// On neither.
    Neither,
}

impl Document {
    /// How the centres of `holes` lie in `view` ([`HoleFit`]). A line can also join projected
    /// arc centres, but a pitch circle needs face-on holes. `None` for an unresolved pick.
    pub fn hole_centres_fit(&self, model: &Model, drawing: &Drawing, view: u64, holes: &[ModelEdge]) -> Option<HoleFit> {
        let basis = drawing.resolve_view(view).ok()?.basis;
        let mut lookup = Lookup::new(self, model);
        let Ok(found) = find_holes(&mut lookup, holes, &basis) else {
            // A third mark on the line extends it. An off-line pick still needs a real pitch circle.
            let mut flat = Vec::with_capacity(holes.len());
            let mut tol = 0.0_f64;
            for edge in holes {
                let mark = lookup.mark_circle(edge, &basis).ok()?;
                flat.push(basis.to_local(mark.centre));
                tol = tol.max(lookup.tolerance(edge).ok()?);
            }
            if spread_three(&flat, tol).is_some() {
                return None;
            }
            return line_picks(&flat);
        };
        let flat: Vec<Vec2> = found.holes.iter().map(|(centre, _)| basis.to_local(*centre)).collect();
        Some(centres_fit(&flat, found.tol))
    }

    /// [`Document::hole_centres_fit`] for round cut-outs of the flat that flat pattern view `view` draws.
    pub fn flat_holes_fit(&self, model: &Model, drawing: &Drawing, view: u64, holes: &[FlatRef]) -> Option<HoleFit> {
        let view = drawing.resolve_view(view).ok()?;
        let mut lookup = Lookup::new(self, model);
        let centres = holes.iter().map(|hole| Some(view.basis.to_local(lookup.flat_hole(&view, hole).ok()?.0)));
        Some(centres_fit(&centres.collect::<Option<Vec<Vec2>>>()?, FLAT_TOLERANCE_MM))
    }
}

/// How `centres`, in a view's plane, lie to within `tol`.
fn centres_fit(centres: &[Vec2], tol: f64) -> HoleFit {
    match circle_through(centres, tol) {
        Ok(_) => HoleFit::Circle,
        Err(Off::Line) => line_picks(centres).unwrap_or(HoleFit::Neither),
        Err(Off::Circle(..)) => HoleFit::Neither,
    }
}

/// The farthest points can both name the last pick when every centre coincides.
/// Send two distinct picks in their original order so line resolution can report why.
fn line_picks(flat: &[Vec2]) -> Option<HoleFit> {
    let [a, b] = line_ends(flat)?;
    Some(HoleFit::Line(if a == b && flat.len() >= 2 { [0, 1] } else { [a, b] }))
}

/// Holes found face-on in a view's plane.
struct Found {
    /// Each hole's centre in the design frame and its radius.
    holes: Vec<(Vec3, f64)>,
    /// Whether every hole was found exactly.
    exact: bool,
    /// The largest of the holes' bodies' tolerances.
    tol: f64,
}

/// Finds each of `holes` face-on in the plane `basis` for a pitch circle.
fn find_holes(lookup: &mut Lookup<'_>, holes: &[ModelEdge], basis: &Plane) -> std::result::Result<Found, Status> {
    let mut found = Found { holes: Vec::with_capacity(holes.len()), exact: true, tol: 0.0 };
    for edge in holes {
        let (radius, points, found_exactly) = lookup.whole_arc(edge, basis)?;
        found.holes.push((points[0], radius));
        found.exact &= found_exactly;
        found.tol = found.tol.max(lookup.tolerance(edge)?);
    }
    Ok(found)
}

fn resolve(lookup: &mut Lookup<'_>, circle: &CentreCircle, basis: &Plane) -> std::result::Result<(Circle, bool), Status> {
    let Found { holes, exact, tol } = find_holes(lookup, &circle.holes, basis)?;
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

/// The pitch circle as a radial dimension reads a whole circle ([`Lookup::whole_arc`]): its radius,
/// its centre then its start, middle and end (the start and end meet, the middle is opposite them),
/// and whether every hole was found exactly.
pub(super) fn whole_circle(lookup: &mut Lookup<'_>, circle: &CentreCircle, basis: &Plane) -> std::result::Result<(f64, [Vec3; 4], bool), Status> {
    let (found, exact) = resolve(lookup, circle, basis)?;
    let (centre, radius) = (basis.to_local(found.centre), found.radius_mm);
    let rim = |side: f64| basis.to_world(centre + Vec2::new(side * radius, 0.0));
    Ok((radius, [found.centre, rim(1.0), rim(-1.0), rim(1.0)], exact))
}

/// The pitch circle's centre as a point of the part, for a distance from it, whether it is one,
/// and whether every hole was found exactly. Found in the view's plane, it is carried out to its
/// holes' depth when every hole lies at one depth (a bolt circle on one face); holes at different
/// depths have no one centre on the part, so the plane's is given, met only on paper.
pub(super) fn centre_on_part(lookup: &mut Lookup<'_>, circle: &CentreCircle, basis: &Plane) -> std::result::Result<(Vec3, bool, bool), Status> {
    let (found, exact) = resolve(lookup, circle, basis)?;
    let normal = basis.normal();
    let holes: Vec<Vec3> = found.holes.iter().map(|(at, _)| *at).collect();
    Ok(match common_depth(found.centre, normal, &holes, solidcraft_geom::LINEAR_TOL) {
        Some(depth) => (found.centre + normal * depth, true, exact),
        None => (found.centre, false, exact),
    })
}

/// Why points have no one circle through them.
#[derive(Debug, PartialEq)]
enum Off {
    /// They lie on one line (or on one point).
    Line,
    /// Point `.0` is `.1` off the circle through the others.
    Circle(usize, f64),
}

/// The circle through all of `points` to within `tol`: its centre and radius. It is the kernel's
/// circle through three of them spread as far apart as they go ([`spread_three`]), and every point
/// must lie on it ([`first_off_circle`]).
fn circle_through(points: &[Vec2], tol: f64) -> std::result::Result<(Vec2, f64), Off> {
    let [a, b, c] = spread_three(points, tol).ok_or(Off::Line)?;
    let point = |i: usize| points.get(i).map(|p| [p.x, p.y]).ok_or(Off::Line);
    let (centre, radius, _) = planar::three_point_circle(point(a)?, point(b)?, point(c)?).ok_or(Off::Line)?;
    let centre = Vec2::from(centre);
    match first_off_circle(points, centre, radius, tol) {
        Some((i, off)) => Err(Off::Circle(i, off)),
        None => Ok((centre, radius)),
    }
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

    /// The text a new pitch circle dimension starts with: the drawing's own, else
    /// [`DEFAULT_PITCH_TEXT`].
    pub fn pitch_text(&self) -> &str {
        self.pitch_text.as_deref().unwrap_or(DEFAULT_PITCH_TEXT)
    }

    /// Sets the text a new pitch circle dimension starts with; the default is saved as none, so
    /// the drawing saves as one that never set it. Dimensions placed before keep their own text.
    pub fn set_pitch_text(&mut self, text: &str) {
        self.pitch_text = (text != DEFAULT_PITCH_TEXT).then(|| text.to_owned());
    }

    pub(super) fn check_pitch_text(&self) -> Result<()> {
        let Some(text) = &self.pitch_text else { return Ok(()) };
        check_text(text, "the text of a new pitch circle dimension")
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
