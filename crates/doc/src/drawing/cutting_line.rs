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

/// A section view's cutting line, checked: only [`CuttingLine::new`] makes one, and reading one
/// goes through it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "Stored", into = "Stored")]
pub struct CuttingLine {
    kind: SectionKind,
    points: Vec<Vec2>,
    arrows: ArrowSide,
    excluded_occurrences: Vec<Vec<u64>>,
    profiles_only: bool,
    depth_mm: Option<f64>,
}

/// A cutting line as it is saved, before its checks.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Stored {
    kind: SectionKind,
    points: Vec<Vec2>,
    arrows: ArrowSide,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    excluded_occurrences: Vec<Vec<u64>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    profiles_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    depth_mm: Option<f64>,
}

impl TryFrom<Stored> for CuttingLine {
    type Error = DocError;

    fn try_from(s: Stored) -> Result<CuttingLine> {
        let mut line = CuttingLine::new(s.kind, s.points, s.arrows)?;
        line.set_excluded_occurrences(s.excluded_occurrences)?;
        line.set_depth(s.profiles_only, s.depth_mm)?;
        Ok(line)
    }
}

impl From<CuttingLine> for Stored {
    fn from(line: CuttingLine) -> Stored {
        Stored {
            kind: line.kind,
            points: line.points,
            arrows: line.arrows,
            excluded_occurrences: line.excluded_occurrences,
            profiles_only: line.profiles_only,
            depth_mm: line.depth_mm,
        }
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

#[cfg(test)]
mod occurrence_exclusion_tests {
    use super::*;

    #[test]
    fn exclusion_follows_the_occurrence_subtree_and_survives_save() {
        let line = CuttingLine::new(SectionKind::Full, vec![Vec2::new(0.0, 0.0), Vec2::new(5.0, 0.0)], ArrowSide::Left).unwrap();
        let mut saved = serde_json::to_value(line).unwrap();
        assert!(saved.get("excluded_occurrences").is_none());
        assert!(saved.get("profiles_only").is_none());
        assert!(saved.get("depth_mm").is_none());
        saved["excluded_occurrences"] = serde_json::json!([[3, 7]]);
        saved["profiles_only"] = serde_json::json!(true);
        let loaded: CuttingLine = serde_json::from_value(saved.clone()).unwrap();
        assert!(loaded.excludes_occurrence(&[3, 7, 1]));
        assert!(loaded.excludes_occurrence(&[3, 7]));
        assert!(!loaded.excludes_occurrence(&[4, 7]));
        assert!(!loaded.excludes_occurrence(&[3]));
        assert!(loaded.profiles_only());
        assert_eq!(serde_json::to_value(loaded).unwrap(), saved);
    }

    #[test]
    fn finite_depth_round_trips_and_rejects_invalid_values() {
        let mut line = CuttingLine::new(SectionKind::Full, vec![Vec2::ZERO, Vec2::new(5.0, 0.0)], ArrowSide::Left).unwrap();
        for depth in [0.0, -1.0, f64::NAN, f64::INFINITY, 1e13] {
            assert!(line.set_depth(false, Some(depth)).is_err());
        }
        assert!(line.set_depth(true, Some(10.0)).is_err());
        line.set_depth(false, Some(10.0)).unwrap();
        let saved = serde_json::to_value(&line).unwrap();
        assert_eq!(saved["depth_mm"], 10.0);
        assert_eq!(serde_json::from_value::<CuttingLine>(saved).unwrap(), line);
    }
}

impl ArrowSide {
    pub const ALL: [ArrowSide; 2] = [ArrowSide::Left, ArrowSide::Right];
}

impl CuttingLine {
    pub fn profiles_only(&self) -> bool {
        self.profiles_only
    }

    /// A finite depth, in model millimetres behind the cutting plane.
    pub fn depth_mm(&self) -> Option<f64> {
        self.depth_mm
    }

    pub fn set_depth(&mut self, profiles_only: bool, depth_mm: Option<f64>) -> Result<()> {
        require(!(profiles_only || depth_mm.is_some()) || self.kind == SectionKind::Full, || {
            "section depth requires a straight full section".into()
        })?;
        require(!(profiles_only && depth_mm.is_some()), || "profiles only and finite depth are mutually exclusive".into())?;
        require(depth_mm.is_none_or(|depth| depth.is_finite() && depth > 0.0 && depth <= MAX_NUMBER), || {
            "section depth must be positive, finite and within 1e12 mm".into()
        })?;
        self.profiles_only = profiles_only;
        self.depth_mm = depth_mm;
        Ok(())
    }

    pub fn excluded_occurrences(&self) -> &[Vec<u64>] {
        &self.excluded_occurrences
    }

    pub fn set_excluded_occurrences(&mut self, paths: Vec<Vec<u64>>) -> Result<()> {
        require(paths.is_empty() || self.kind == SectionKind::Full, || "occurrence exclusions require a straight full section".into())?;
        require(paths.iter().all(|path| !path.is_empty()), || "excluded occurrences require a nonempty path".into())?;
        super::view::check_occurrence_paths(&[], &paths)?;
        self.excluded_occurrences = paths;
        Ok(())
    }

    /// Whether this occurrence or one of its parents was excluded from the cut.
    pub fn excludes_occurrence(&self, path: &[u64]) -> bool {
        self.excluded_occurrences.iter().any(|excluded| path.starts_with(excluded))
    }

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
                require(turns_left == (arrows == ArrowSide::Right), || "a half section's cutting line turns away from its arrows".into())?;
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
                require(along, || "an offset section's legs all run the same way as its first".into())?;
            }
            SectionKind::Aligned => {
                require(points.len() == 3, || "an aligned section's cutting line has 3 points, the centre in the middle".into())?;
                require(turns().all(|(sin, _)| sin.abs() >= PARALLEL), || {
                    "an aligned section's arms meet at an angle, not straight on or folded back".into()
                })?;
            }
        }
        Ok(CuttingLine { kind, points, arrows, excluded_occurrences: Vec::new(), profiles_only: false, depth_mm: None })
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
