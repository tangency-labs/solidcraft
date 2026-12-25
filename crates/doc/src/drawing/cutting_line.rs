//! A section view's cutting line as data (#13046): the line a drafter draws on a parent view,
//! and what the section view takes from it. Nothing here cuts or draws; the section producers do.
//!
//! - A [`CuttingLine`] is a chain of points in the parent view's plane coordinates
//!   ([`Plane::to_local`] of its basis, model millimetres), so it stays put when the parent's scale
//!   or place changes. Its [`SectionKind`] says its shape, and its [`ArrowSide`] which side of the
//!   chain, walked from its first point, its arrows point to: the side that is kept and seen.
//! - The section view looks the arrows' way across the first segment ([`CuttingLine::basis`]).
//! - Each segment cuts along a plane through it and the parent's normal ([`CuttingLine::planes`]).
//! - The kept side is a region of the parent's plane ([`CuttingLine::kept`]), the shape a cutting
//!   tool is extruded from.

use cad_geom::det::DetMath;
use cad_geom::vec_geom::turned_quarters;
use cad_values::{Loop2, Plane, Region2, Seg2, Vec2};
use serde::{Deserialize, Serialize};
use solidcraft_geom::Aabb2;
use solidcraft_geom::cell::Projection;
use solidcraft_geom::drawing_view::ProjectedSide;
use solidcraft_geom::prelude::*;
use solidcraft_geom::section::validate_plane;

use super::require;
use crate::{DocError, Result};

/// How near square or parallel two of a cutting line's segments must be, by the cosine or sine of
/// their angle: a view's own test for parallel directions.
pub const PARALLEL: f64 = 1e-9;
/// The largest size of any coordinate of a cutting line, in millimetres: the section's cap.
const MAX_NUMBER: f64 = 1e12;

/// The most points a cutting line has.
pub const MAX_POINTS: usize = 32;
/// The shortest segment of a cutting line, in millimetres.
pub const MIN_LENGTH: f64 = 1e-6;

/// A cutting line's shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SectionKind {
    /// One straight cut: two points.
    Full,
    /// A cut to the middle that turns a quarter turn away from its arrows, taking away the quarter inside its corner:
    /// three points.
    Half,
    /// A stepped cut: legs that all run the first one's way, joined by square steps, four or more
    /// points, a leg first and last.
    Offset,
    /// Two arms about a centre, the middle of three points; the view turns the second arm into the
    /// first's plane ([`CuttingLine::turn`]).
    Aligned,
}

/// The side of a cutting line, walked from its first point, its arrows point to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArrowSide {
    Left,
    Right,
}

impl ArrowSide {
    /// The line's other side.
    #[must_use]
    pub fn other(self) -> ArrowSide {
        match self {
            ArrowSide::Left => ArrowSide::Right,
            ArrowSide::Right => ArrowSide::Left,
        }
    }
}

/// A section view's cutting line, checked: only [`CuttingLine::new`] makes one, and reading one
/// goes through it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Stored", into = "Stored")]
pub struct CuttingLine {
    kind: SectionKind,
    points: Vec<Vec2>,
    arrows: ArrowSide,
}

/// A cutting line as it is saved, before its checks.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    kind: SectionKind,
    points: Vec<Vec2>,
    arrows: ArrowSide,
}

impl TryFrom<Stored> for CuttingLine {
    type Error = DocError;

    fn try_from(s: Stored) -> Result<CuttingLine> {
        CuttingLine::new(s.kind, s.points, s.arrows)
    }
}

impl From<CuttingLine> for Stored {
    fn from(line: CuttingLine) -> Stored {
        Stored { kind: line.kind, points: line.points, arrows: line.arrows }
    }
}

/// The sine of the angle from `a` to `b`, and its cosine. Neither is zero length (each segment is
/// at least [`MIN_LENGTH`]).
fn sin_cos(a: Vec2, b: Vec2) -> (f64, f64) {
    let lengths = a.len() * b.len();
    (a.cross(b) / lengths, a.dot(b) / lengths)
}

impl SectionKind {
    pub const ALL: [SectionKind; 4] = [SectionKind::Full, SectionKind::Half, SectionKind::Offset, SectionKind::Aligned];

    /// Whether a line of this kind cuts by the region it keeps ([`CuttingLine::kept`]) rather than by
    /// one plane: a half line's turn and an offset line's steps are part of its cut.
    pub fn cuts_by_region(self) -> bool {
        matches!(self, SectionKind::Half | SectionKind::Offset)
    }
}

impl ArrowSide {
    pub const ALL: [ArrowSide; 2] = [ArrowSide::Left, ArrowSide::Right];
}

impl CuttingLine {
    /// The line through `points` of shape `kind`, its arrows to `arrows`. Every point is finite and
    /// within 1e12 mm, there are 2 to [`MAX_POINTS`] of them, and each segment is at least
    /// [`MIN_LENGTH`] long. A square turn and parallel legs are within [`PARALLEL`] (the cosine or
    /// sine of their angle): the same tolerance as a view's directions. A half line turns away from its
    /// arrows, so that it keeps three quarters. Within those rules no kind's
    /// line can cross itself, so none is checked for it.
    pub fn new(kind: SectionKind, points: Vec<Vec2>, arrows: ArrowSide) -> Result<CuttingLine> {
        require((2..=MAX_POINTS).contains(&points.len()), || "a cutting line has 2 to 32 points".into())?;
        let finite = points.iter().all(|p| p.is_finite() && p.x.abs() <= MAX_NUMBER && p.y.abs() <= MAX_NUMBER);
        require(finite, || "a cutting line's points are finite and within 1e12 mm".into())?;
        let segments: Vec<Vec2> = points.windows(2).map(|w| w[1] - w[0]).collect();
        require(segments.iter().all(|s| s.len() >= MIN_LENGTH), || "a cutting line's points are at least 0.000001 mm apart".into())?;
        let turns = || segments.windows(2).map(|w| sin_cos(w[0], w[1]));
        match kind {
            SectionKind::Full => require(points.len() == 2, || "a full section's cutting line has 2 points".into())?,
            SectionKind::Half => {
                require(points.len() == 3, || "a half section's cutting line has 3 points".into())?;
                require(turns().all(|(_, cos)| cos.abs() <= PARALLEL), || "a half section's cutting line turns a square corner".into())?;
                // Away from its arrows, so that it keeps three quarters: left (a positive sine) for arrows on its right.
                let turns_left = turns().all(|(sin, _)| sin > 0.0);
                require(turns_left == (arrows == ArrowSide::Right), || "a half section's cutting line must turn away from its arrows".into())?;
            }
            SectionKind::Offset => {
                require(points.len() >= 4 && points.len().is_multiple_of(2), || {
                    "an offset section's cutting line has an even number of points, 4 or more".into()
                })?;
                require(turns().all(|(_, cos)| cos.abs() <= PARALLEL), || "an offset section's cutting line turns only square corners".into())?;
                // Every leg (segments 0, 2, 4, …) runs the first one's way, so the line steps one way
                // along it and its ends, carried on, never meet it.
                let first = segments.first().copied().unwrap_or(Vec2::ZERO);
                let along = segments.iter().step_by(2).map(|leg| sin_cos(first, *leg)).all(|(sin, cos)| sin.abs() <= PARALLEL && cos > 0.0);
                require(along, || "every leg of an offset section must run the same way as its first one".into())?;
            }
            SectionKind::Aligned => {
                require(points.len() == 3, || "an aligned section's cutting line has 3 points, the centre in the middle".into())?;
                require(turns().all(|(sin, _)| sin.abs() >= PARALLEL), || {
                    "an aligned section's arms meet at an angle, not straight on or folded back".into()
                })?;
            }
        }
        Ok(CuttingLine { kind, points, arrows })
    }

    pub fn kind(&self) -> SectionKind {
        self.kind
    }

    pub fn points(&self) -> &[Vec2] {
        &self.points
    }

    pub fn arrows(&self) -> ArrowSide {
        self.arrows
    }

    /// Whether the line's last end carries an arrow and the section's letter, as its first end always
    /// does: an end does where its segment crosses the arrows' way. A half line's last segment turns
    /// square away from the arrows, so it runs along their way and carries neither.
    pub fn last_end_arrowed(&self) -> bool {
        self.kind != SectionKind::Half
    }

    /// The first segment's direction, and the arrows' direction square to it, in the parent's plane.
    pub fn first_way(&self) -> (Vec2, Vec2) {
        let (a, b) = match self.points.as_slice() {
            [a, b, ..] => (*a, *b),
            _ => (Vec2::ZERO, Vec2::X),
        };
        let along = (b - a).normalized().unwrap_or(Vec2::X);
        let arrows = match self.arrows {
            ArrowSide::Left => along.perp(),
            ArrowSide::Right => -along.perp(),
        };
        (along, arrows)
    }

    /// The line looking the other way, its arrows on its other side (#32740). A half line also mirrors
    /// its last leg through its turn, so that it still turns away from its arrows. Checked as a new
    /// line is.
    pub fn flipped(&self) -> Result<CuttingLine> {
        let mut points = self.points.clone();
        if let (SectionKind::Half, [_, turn, end]) = (self.kind, points.as_mut_slice()) {
            *end = turned_quarters(*end, *turn, 2);
        }
        CuttingLine::new(self.kind, points, self.arrows.other())
    }

    /// The line through the same model points once the view it is drawn on, seen on `was`, is seen on
    /// `now`, parallel to it. Its arrows still point the same way in the model, so they are on the
    /// line's other side when `now` looks from behind. Checked as a new line is.
    pub fn carried(&self, was: &Plane, now: &Plane) -> Result<CuttingLine> {
        let points = self.points.iter().map(|p| now.to_local(was.to_world(*p))).collect();
        let same_way = now.matches_oriented_face(now.origin, was.normal(), 0.0, 0.0);
        CuttingLine::new(self.kind, points, if same_way { self.arrows } else { self.arrows.other() })
    }

    /// The line as a `kind` line, full or half (#32740): a full line turns at its middle, its second
    /// half a quarter turn away from its arrows; a half line's first leg goes on through its turn as
    /// far again. The first segment keeps its way, so the section looks the same way, and there and
    /// back gives the line it started from. Checked as a new line is.
    pub fn switched(&self, kind: SectionKind) -> Result<CuttingLine> {
        let points = match (self.kind, kind, self.points.as_slice()) {
            (from, to, _) if from == to => return Ok(self.clone()),
            (SectionKind::Full, SectionKind::Half, [a, b]) => {
                let turn = a.lerp(*b, 0.5);
                // Away from its arrows: left (anticlockwise) for arrows on its right.
                let quarters = if self.arrows == ArrowSide::Right { 1 } else { 3 };
                vec![*a, turn, turned_quarters(*b, turn, quarters)]
            }
            (SectionKind::Half, SectionKind::Full, [a, turn, _]) => vec![*a, turned_quarters(*a, *turn, 2)],
            _ => return Err(DocError::Invalid("only a full or a half section's cutting line switches between the two".into())),
        };
        CuttingLine::new(kind, points, self.arrows)
    }

    /// The section view's basis, looking the arrows' way across the first segment: the parent's
    /// basis turned a quarter turn about the segment, through the parent's origin, as a projected
    /// view is turned about the edge it shares with its parent ([`solidcraft_geom::drawing_view::projected_basis`]).
    /// The turn keeps the segment's direction and takes the arrows' direction to the parent's normal
    /// (and the normal to against the arrows, the new view's viewer behind them). On a front view, a
    /// horizontal line with its arrows down gives the top view, one with its arrows up the bottom
    /// view, a vertical one with its arrows right the left view; which way the line was drawn
    /// doesn't matter.
    pub fn basis(&self, parent: &Plane) -> Result<Plane> {
        validate_plane(parent).map_err(|_| DocError::Invalid("a view's basis is finite and orthonormal".into()))?;
        let (along, arrows) = self.first_way();
        let (line, normal) = (parent.x * along.x + parent.y * along.y, parent.x.cross(parent.y));
        // Each paper axis of the parent is `along` and `arrows` in its parts; the turn moves the part
        // along the arrows onto the normal.
        let turned = |axis: Vec2| line * axis.dot(along) + normal * axis.dot(arrows);
        let basis = Plane { origin: parent.origin, x: turned(Vec2::X), y: turned(Vec2::Y) };
        validate_plane(&basis).map_err(|_| DocError::Invalid("a view's basis is finite and orthonormal".into()))?;
        Ok(basis)
    }

    /// The side of its parent the section view sits on in `projection`: where the projected view
    /// looking the arrows' way sits, as the projected basis of that side
    /// ([`solidcraft_geom::drawing_view::projected_basis`]) is [`Self::basis`]. That is away from the
    /// arrows in third angle and towards them in first. Slanted arrows go by the paper axis nearest
    /// them, the horizontal one when they are as near both.
    pub fn side(&self, projection: Projection) -> ProjectedSide {
        let (_, arrows) = self.first_way();
        let towards = match (arrows.x.abs() >= arrows.y.abs(), arrows.x > 0.0, arrows.y > 0.0) {
            (true, true, _) => ProjectedSide::Right,
            (true, false, _) => ProjectedSide::Left,
            (false, _, true) => ProjectedSide::Above,
            (false, _, false) => ProjectedSide::Below,
        };
        match (projection, towards) {
            (Projection::First, side) => side,
            (Projection::Third, ProjectedSide::Right) => ProjectedSide::Left,
            (Projection::Third, ProjectedSide::Left) => ProjectedSide::Right,
            (Projection::Third, ProjectedSide::Above) => ProjectedSide::Below,
            (Projection::Third, ProjectedSide::Below) => ProjectedSide::Above,
        }
    }

    /// The line a body is cut along when it cannot tell a step no longer than `tol` from none
    /// (`ModelBody::section_closing`, scaled to the part): this one with each such step closed
    /// (solidcore's [`solidcraft_feature_drawing::ops::section_reach::close_short_segments`]). The leg after it is
    /// moved onto the line of the leg before (by `tol` at most) and the cut is made as if the
    /// step were not there. A line closed to two points is one
    /// straight cut, a full section's. A line whose closed points no longer make a cutting line
    /// is refused, in those words.
    pub fn closed_within(&self, tol: f64) -> Result<CuttingLine> {
        let points: Vec<[f64; 2]> = self.points.iter().map(|p| [p.x, p.y]).collect();
        let closed = solidcraft_feature_drawing::ops::section_reach::close_short_segments(&points, tol);
        if closed == points {
            return Ok(self.clone());
        }
        let kind = if closed.len() == 2 { SectionKind::Full } else { self.kind };
        CuttingLine::new(kind, closed.into_iter().map(|[x, y]| Vec2::new(x, y)).collect(), self.arrows).map_err(|why| {
            DocError::Invalid(format!("a cutting line with its steps no longer than {tol:.3e} mm closed is no longer a cutting line: {why}"))
        })
    }

    /// Each segment's cutting plane in the model: through the segment and the parent's normal, its x
    /// along the segment and its normal toward the arrows. An offset line's steps have planes too.
    pub fn planes(&self, parent: &Plane) -> Result<Vec<Plane>> {
        validate_plane(parent).map_err(|_| DocError::Invalid("a view's basis is finite and orthonormal".into()))?;
        let normal = parent.x.cross(parent.y);
        // A segment's direction × the parent's normal points to its right.
        let side = match self.arrows {
            ArrowSide::Left => -normal,
            ArrowSide::Right => normal,
        };
        let world = |p: Vec2| parent.x * p.x + parent.y * p.y;
        let plane = |a: Vec2, b: Vec2| {
            let x = world(b - a).normalized().ok_or_else(|| DocError::Invalid("a cutting line's segment is too short".into()))?;
            Ok(Plane { origin: parent.origin + world(a), x, y: side })
        };
        self.points.windows(2).map(|w| plane(w[0], w[1])).collect()
    }

    /// A region of the parent's plane holding every point of `around` (in plane coordinates) on the
    /// arrows' side of the line and none on the other: the line with its ends carried straight on
    /// to a square around both it and `around`, closed along the square on the arrows' side. One
    /// anticlockwise outer loop of lines, no holes. A line that misses `around` keeps all of it or
    /// none.
    pub fn kept(&self, around: Aabb2) -> Result<Region2> {
        let finite = [around.min, around.max].iter().all(|p| p.is_finite() && p.x.abs() <= MAX_NUMBER && p.y.abs() <= MAX_NUMBER);
        require(!around.is_empty() && finite, || "the box a cutting line keeps from is finite, within 1e12 mm and not inside out".into())?;
        // Walked so the kept side is on the left: an anticlockwise loop has its inside there.
        let mut chain = self.points.clone();
        if self.arrows == ArrowSide::Right {
            chain.reverse();
        }
        let mut all = around;
        chain.iter().for_each(|p| all.add(*p));
        let centre = (all.min + all.max) * 0.5;
        // Half the square's side: past every point of the line and the box, by 1 mm at least.
        let half = (all.max - all.min).len() + 1.0;
        // Each end carried on along its own segment (for two points, the one segment both ways).
        let end_pair = |at: usize, next: usize| Some((*chain.get(at)?, *chain.get(next)?));
        let last = chain.len().saturating_sub(1);
        let (Some((first, second)), Some((end_point, before_end))) = (end_pair(0, 1), end_pair(last, last.saturating_sub(1))) else {
            return Err(DocError::Invalid("a cutting line has 2 to 32 points".into()));
        };
        let (start, start_round) = exit(first, first - second, centre, half)?;
        let (end, end_round) = exit(end_point, end_point - before_end, centre, half)?;
        let mut points = vec![start];
        points.extend(chain);
        points.push(end);
        points.extend(corners_between(end_round, start_round, centre, half));
        let segs = points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| Seg2::Line { a: *a, b: *b }).collect();
        Ok(Region2 { outer: Loop2 { segs }, holes: Vec::new() })
    }

    /// For an aligned section, the turn (radians, anticlockwise about the parent's normal through the
    /// centre) that lays the second arm onto the first arm carried on past the centre; for the
    /// other kinds, none.
    pub fn turn(&self) -> Option<f64> {
        match (self.kind, self.points.as_slice()) {
            (SectionKind::Aligned, [first, centre, second]) => {
                let (onto, arm) = (*centre - *first, *second - *centre);
                Some(arm.cross(onto).det_atan2(arm.dot(onto)))
            }
            _ => None,
        }
    }
}

/// Where the ray from `from` along `way` leaves the square of half side `half` about `centre`, and
/// how far round the square's edge that is, anticlockwise from its lower right corner (0 to 8 ×
/// `half`). `from` is inside the square.
fn exit(from: Vec2, way: Vec2, centre: Vec2, half: f64) -> Result<(Vec2, f64)> {
    let way = way.normalized().ok_or_else(|| DocError::Invalid("a cutting line's segment is too short".into()))?;
    let reach = |p: f64, w: f64, c: f64| match w {
        w if w > 0.0 => (c + half - p) / w,
        w if w < 0.0 => (c - half - p) / w,
        _ => f64::INFINITY,
    };
    let (across, up) = (reach(from.x, way.x, centre.x), reach(from.y, way.y, centre.y));
    let at = from + way * across.min(up) - centre;
    // Which edge it leaves by, its coordinate set exactly on it.
    let (point, round) = if across <= up {
        if way.x > 0.0 { (Vec2::new(half, at.y), half + at.y) } else { (Vec2::new(-half, at.y), 5.0 * half - at.y) }
    } else if way.y > 0.0 {
        (Vec2::new(at.x, half), 3.0 * half - at.x)
    } else {
        (Vec2::new(at.x, -half), 7.0 * half + at.x)
    };
    require(point.is_finite(), || "a cutting line's region is finite".into())?;
    Ok((centre + point, round))
}

/// The square's corners passed going anticlockwise round its edge from `from` to `to` (each how far
/// round, as [`exit`] gives it), in order.
fn corners_between(from: f64, to: f64, centre: Vec2, half: f64) -> Vec<Vec2> {
    let perimeter = 8.0 * half;
    let ahead = |at: f64| (at - from).rem_euclid(perimeter);
    let span = ahead(to);
    // The corners anticlockwise from the upper right, how far round each is.
    let corners = [(2.0, Vec2::new(half, half)), (4.0, Vec2::new(-half, half)), (6.0, Vec2::new(-half, -half)), (8.0, Vec2::new(half, -half))];
    let mut passed: Vec<(f64, Vec2)> = corners.iter().map(|(at, c)| (ahead(at * half), centre + *c)).filter(|(d, _)| *d > 0.0 && *d < span).collect();
    passed.sort_by(|a, b| a.0.total_cmp(&b.0));
    passed.into_iter().map(|(_, c)| c).collect()
}

#[cfg(test)]
#[path = "cutting_line_tests.rs"]
mod tests;
