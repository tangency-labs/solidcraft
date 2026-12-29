//! The midsurface's (the document's) geometric questions of planes, cylinders and sheets, in
//! plain arrays, answered by scx (`scx_bodyq`'s face pairs, joints and sheets, `scx_planar`'s
//! regions). This module converts; scx decides. Every answer that depends on how near is near
//! takes a [`Near`]: a coincidence distance held over a reach (the body's size).

use scx_bodyq as bq;
use scx_num::budget::{Budget, Stop};
use scx_num::units::{Length, Resolution};
use scx_num::vector2d::Point2;
use scx_num::vector3d::{Point3, Vec3};
use solidcraft_values::{Region2, Vec2};

mod outline;
pub use outline::{ClosingWall, RimPiece, SharedEdge, SheetOutline, exact_outline, sides_of};

pub use scx_bodyq::Near;

/// The work one region question may do (scx's budget units).
const WORK: u64 = 1 << 28;

/// A refusal of one of these questions, in scx's words, or work stopped before it answered
/// (cancelled, out of budget): main's `MidRefused { words, stopped }`, so a caller tells a stop
/// from a refusal of the input.
#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    words: String,
    stopped: bool,
}

/// A refusal in `words` (the tuple form the module's own refusals are made with).
#[allow(non_snake_case)]
fn Error(words: String) -> Error {
    Error { words, stopped: false }
}

impl Error {
    /// A refusal of the input, in `words`.
    pub fn refusal(words: impl Into<String>) -> Error {
        Error { words: words.into(), stopped: false }
    }

    /// Work stopped before it answered, in `words`.
    pub fn stop(words: impl Into<String>) -> Error {
        Error { words: words.into(), stopped: true }
    }

    /// Whether the work was stopped (cancelled, out of budget), not refused.
    #[must_use]
    pub fn stopped(&self) -> bool {
        self.stopped
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.words)
    }
}

impl From<bq::BodyqError> for Error {
    fn from(e: bq::BodyqError) -> Self {
        let stopped = matches!(e, bq::BodyqError::Cancelled | bq::BodyqError::Exhausted { .. });
        Error { words: e.to_string(), stopped }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

fn fail(what: &str) -> Error {
    Error(what.to_owned())
}

/// `coincidence` mm held over `reach` mm.
pub fn near(coincidence: f64, reach: f64) -> Result<Near> {
    Ok(Near::new(Length::from_mm(coincidence), Length::from_mm(reach))?)
}

/// `body`'s zone tolerance (1e-5 mm at everyday sizes) held over its size: how near a side of a
/// sheet lies to a line to be on it already, as main's joints read it (solidcore's zone).
pub fn zone_near(body: &crate::Body) -> Result<Near> {
    let zone = body.scx().map_err(|e| fail(&e.to_string()))?.resolution().zone();
    Ok(Near::new(zone, Length::from_mm(body.size()))?)
}

fn p3(a: [f64; 3]) -> Point3 {
    Point3::new(a[0], a[1], a[2])
}

fn v3(a: [f64; 3]) -> Vec3 {
    Vec3::new(a[0], a[1], a[2])
}

fn ap(p: Point3) -> [f64; 3] {
    [p.x, p.y, p.z]
}

fn av(v: Vec3) -> [f64; 3] {
    [v.x, v.y, v.z]
}

// ---- Face pairs ----

/// A planar face's plane and its outward normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OutwardPlane {
    pub point: [f64; 3],
    pub outward: [f64; 3],
}

impl OutwardPlane {
    fn x(&self) -> bq::OutwardPlane {
        bq::OutwardPlane { point: p3(self.point), outward: v3(self.outward) }
    }

    fn of(p: &bq::OutwardPlane) -> Self {
        OutwardPlane { point: ap(p.point), outward: av(p.outward) }
    }
}

/// Two planar faces that face each other across material: the wall's thickness, a point of the
/// halfway plane, and the first plane's normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FacingPlanes {
    pub thickness: f64,
    pub mid_point: [f64; 3],
    pub toward_first: [f64; 3],
}

/// The wall between planes `a` and `b`; `None` where they do not face each other across
/// material (tilted, the same way, air or no thicker than coincidence).
pub fn facing_planes(a: &OutwardPlane, b: &OutwardPlane, near: &Near) -> Result<Option<FacingPlanes>> {
    Ok(match bq::facing_planes(&a.x(), &b.x(), near)? {
        bq::Facing::Pair(f) => Some(FacingPlanes { thickness: f.thickness.mm(), mid_point: ap(f.mid_point), toward_first: av(f.toward_first) }),
        _ => None,
    })
}

impl crate::Body {
    /// The middles of two walls' edges on the end between them and the radius of the round
    /// tangent to both walls, half the wall's thickness ([`facing_planes`] over the body's size).
    /// `walls` are the two (wall, edge) pairs and `caps` the faces at either end of those edges,
    /// by index. `None` for walls that are not flat or do not face each other across material,
    /// edges that are not straight, or caps that are not square to them.
    pub fn full_round_section(&self, walls: [(usize, usize); 2], caps: [usize; 2]) -> crate::Result<Option<([solidcraft_values::Vec3; 2], f64)>> {
        let wall = |(face, edge): (usize, usize)| -> crate::Result<Option<OutwardPlane>> {
            let (Some(line), Some(normal)) = (crate::edge_line(self, edge), self.face_plane_normal(face)?) else { return Ok(None) };
            let Some(middle) = crate::curvature_comb::edge_middle(self, edge)? else { return Ok(None) };
            for cap in caps {
                if self.face_square_level(cap, line.direction, middle)?.is_none() {
                    return Ok(None);
                }
            }
            Ok(Some(OutwardPlane { point: middle.into(), outward: normal.value }))
        };
        let [first, second] = walls;
        let (Some(a), Some(b)) = (wall(first)?, wall(second)?) else { return Ok(None) };
        let refused = |e: Error| crate::KernelError::Invalid(format!("full round: {e}"));
        let near = zone_near(self).map_err(refused)?;
        let facing = facing_planes(&a, &b, &near).map_err(refused)?;
        Ok(facing.map(|f| ([a.point.into(), b.point.into()], f.thickness * 0.5)))
    }
}

/// Two planes tilted apart across material: the draft between them (degrees), their bisector,
/// and the bisector's axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DraftedPlanes {
    pub draft_degrees: f64,
    pub bisector: OutwardPlane,
    pub x: [f64; 3],
    pub y: [f64; 3],
}

/// The drafted wall between planes `a` and `b`; `None` where they are no such wall (parallel
/// over the reach, or facing the same way).
pub fn drafted_planes(a: &OutwardPlane, b: &OutwardPlane, near: &Near) -> Result<Option<DraftedPlanes>> {
    Ok(match bq::drafted_planes(&a.x(), &b.x(), near)? {
        bq::Facing::Pair(d) => {
            Some(DraftedPlanes { draft_degrees: d.draft.to_degrees(), bisector: OutwardPlane::of(&d.bisector), x: av(d.x), y: av(d.y) })
        }
        _ => None,
    })
}

fn drafted(a: &OutwardPlane, b: &OutwardPlane, near: &Near) -> Result<bq::DraftedPlanes> {
    match bq::drafted_planes(&a.x(), &b.x(), near)? {
        bq::Facing::Pair(d) => Ok(d),
        bq::Facing::Apart(why) => Err(Error(format!("the planes are no drafted wall ({why:?})"))),
        _ => Err(fail("the planes are no drafted wall")),
    }
}

/// The drafted wall's thickness between planes `a` and `b` at each of `points`.
pub fn drafted_thickness(a: &OutwardPlane, b: &OutwardPlane, points: &[[f64; 3]], near: &Near) -> Result<Vec<f64>> {
    let d = drafted(a, b, near)?;
    points.iter().map(|p| Ok(d.thickness(p3(*p))?.mm())).collect()
}

/// How fast the drafted wall's thickness grows, per mm, along each direction.
pub fn drafted_thickness_gradient(a: &OutwardPlane, b: &OutwardPlane, near: &Near) -> Result<[f64; 3]> {
    Ok(av(drafted(a, b, near)?.gradient()))
}

/// How far apart a drafted wall's region and a neighbour's can stand where they only touch:
/// `thickest` times the draft (radians) over two.
pub fn drafted_contact_offset(thickest: f64, draft_degrees: f64) -> Result<f64> {
    if !(thickest.is_finite() && draft_degrees.is_finite() && thickest >= 0.0 && draft_degrees >= 0.0) {
        return Err(fail("the thickness and the draft must be finite and not negative"));
    }
    Ok(thickest * draft_degrees.to_radians() * 0.5)
}

/// Plane `p` moved `by` behind itself, against its outward normal.
pub fn inset(p: &OutwardPlane, by: f64) -> Result<OutwardPlane> {
    Ok(OutwardPlane::of(&p.x().inset(Length::from_mm(by))?))
}

/// A cylindrical face: its axis, radius and which side its material is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CylinderFace {
    pub axis_point: [f64; 3],
    pub axis: [f64; 3],
    pub radius: f64,
    pub material_toward_axis: bool,
}

impl CylinderFace {
    fn x(&self) -> bq::CylinderFace {
        bq::CylinderFace {
            axis_point: p3(self.axis_point),
            axis: v3(self.axis),
            radius: Length::from_mm(self.radius),
            material_toward_axis: self.material_toward_axis,
        }
    }
}

/// Two coaxial cylinders with material between them: the wall's thickness, the halfway radius
/// and the axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FacingCylinders {
    pub thickness: f64,
    pub mid_radius: f64,
    pub axis_point: [f64; 3],
    pub axis: [f64; 3],
}

/// The round wall between cylinders `a` and `b`; `None` where they make none.
pub fn facing_cylinders(a: &CylinderFace, b: &CylinderFace, near: &Near) -> Result<Option<FacingCylinders>> {
    Ok(match bq::facing_cylinders(&a.x(), &b.x(), near)? {
        bq::Facing::Pair(f) => {
            Some(FacingCylinders { thickness: f.thickness.mm(), mid_radius: f.mid_radius.mm(), axis_point: ap(f.axis_point), axis: av(f.axis) })
        }
        _ => None,
    })
}

/// Whether a cylinder's material lies toward its axis, from a point of it and the outward normal
/// there.
pub fn material_toward_axis(axis_point: [f64; 3], axis: [f64; 3], point: [f64; 3], outward: [f64; 3], near: &Near) -> Result<bool> {
    Ok(bq::material_toward_axis(p3(axis_point), v3(axis), p3(point), v3(outward), near)?)
}

/// The directions that stay on a cylinder from a point where a curve runs along `along`: along
/// the axis both ways, then round it both ways where the curve does not run along the axis.
pub fn round_directions(axis: [f64; 3], along: [f64; 3], near: &Near) -> Result<Vec<[f64; 3]>> {
    let d = bq::round_directions(v3(axis), v3(along), near)?;
    let mut out: Vec<[f64; 3]> = d.axial.iter().map(|v| av(*v)).collect();
    if let Some(round) = d.round {
        out.extend(round.iter().map(|v| av(*v)));
    }
    Ok(out)
}

/// Cylinder `a`'s axial range `range` in cylinder `b`'s axial coordinate.
pub fn axial_range_in(a: &CylinderFace, b: &CylinderFace, range: [f64; 2]) -> Result<[f64; 2]> {
    let [lo, hi] = bq::axial_range_in(&a.x(), &b.x(), range.map(Length::from_mm))?;
    Ok([lo.mm(), hi.mm()])
}

/// The unit directions that stay inside a round wall from one of its points, where `across` points
/// across the wall at right angles to `axis`: both ways along the axis, then both ways round it.
///
/// # Errors
/// A vector that is not finite, an axis of zero length or an `across` along the axis.
pub fn wall_steps(axis: [f64; 3], across: [f64; 3], near: &Near) -> Result<Vec<[f64; 3]>> {
    let _ = near;
    if !(axis.iter().chain(&across).all(|c| c.is_finite())) {
        return Err(fail("wall steps: the axis and the direction across the wall must be finite"));
    }
    // The shortest vector made unit (mm): a billionth.
    let unit = |v: Vec3| v.length_and_unit().filter(|(len, _)| *len > 1e-9).map(|(_, u)| *u);
    let u = unit(v3(axis)).ok_or_else(|| fail("wall steps: the axis must not be of zero length"))?;
    let round = unit(u.cross(v3(across))).ok_or_else(|| fail("wall steps: the direction across the wall must not run along the axis"))?;
    Ok(vec![av(u), av(-u), av(round), av(-round)])
}

// ---- Joints ----

/// A line in space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub point: [f64; 3],
    pub direction: [f64; 3],
}

/// The angle between two planes ([`planes_angle`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlanesAngle {
    /// The angle between the planes, radians, from 0 to a right angle.
    pub angle: f64,
    /// Whether they are square to each other within the angular tolerance (half a degree,
    /// `scx_num::consts::PARALLEL_ANGLE_RAD`).
    pub square: bool,
    /// Whether they are parallel to working precision (the angle effectively zero), not a slight
    /// kink.
    pub parallel: bool,
}

/// An angle no wider than this (radians) is no angle to working precision.
const NO_ANGLE_RAD: f64 = 1e-12 * std::f64::consts::PI / 180.0;

/// The angle between planes `a` and `b`, from 0 (parallel) to a right angle, and whether they are
/// square to each other within the angular tolerance.
///
/// # Errors
/// A normal that is not finite or of zero length.
pub fn planes_angle(a: &OutwardPlane, b: &OutwardPlane, near: &Near) -> Result<PlanesAngle> {
    let _ = near;
    if !(a.outward.iter().chain(&b.outward).all(|c| c.is_finite())) {
        return Err(fail("planes angle: a plane's normal must be finite"));
    }
    let unit = |v: [f64; 3]| v3(v).length_and_unit().map(|(_, u)| *u).ok_or_else(|| fail("planes angle: a plane's normal has zero length"));
    let (ua, ub) = (unit(a.outward)?, unit(b.outward)?);
    let between = scx_num::fmath::atan2(ua.cross(ub).length(), ua.dot(ub));
    let half = std::f64::consts::FRAC_PI_2;
    let angle = if between > half { std::f64::consts::PI - between } else { between };
    let square = ua.dot(ub).abs() <= scx_num::fmath::sin(scx_num::consts::PARALLEL_ANGLE_RAD);
    Ok(PlanesAngle { angle, square, parallel: angle <= NO_ANGLE_RAD })
}

/// A flat sheet as [`joint_lines`] reads it: its corners in order and the halfway plane it lies
/// in.
#[derive(Clone, Debug, PartialEq)]
pub struct SheetOnPlane {
    /// The polygon's corners, in order.
    pub corners: Vec<[f64; 3]>,
    /// The halfway plane the sheet lies in.
    pub plane: OutwardPlane,
}

/// Where two walls' sheets were joined, or tried: the line their halfway planes meet in
/// ([`planes_meeting`]) and the sheets of both walls there (indices into the sheets given).
#[derive(Clone, Debug, PartialEq)]
pub struct Meeting {
    /// The line the two halfway planes meet in.
    pub line: Line,
    /// The sheets of both walls, as indices into the sheets given.
    pub sheets: Vec<usize>,
}

/// How the walls on a joint line meet ([`joint_lines`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WallsMeet {
    /// Two walls, each ending on the line: a corner (an L).
    Corner,
    /// Two walls, one ending on the line and one running on past it on both sides: a T.
    Tee,
    /// Two walls, each running on past the line on both sides: an X.
    Cross,
    /// Three walls or more on the line.
    Star,
}

/// Sheets that meet on one joint line ([`joint_lines`]).
#[derive(Clone, Debug, PartialEq)]
pub struct JointLine {
    /// The sheets on the line, as indices into the sheets given, in increasing order.
    pub sheets: Vec<usize>,
    /// The line's two ends: where the stretch on which the same walls meet the same way starts
    /// and ends.
    pub ends: [[f64; 3]; 2],
    /// How the walls meet on it.
    pub meet: WallsMeet,
}

/// The most sheets or meetings [`joint_lines`] reads (each meeting is matched against the lines
/// found so far, so the work grows with the square of the meetings).
pub const MAX_SHEETS: usize = 10_000;
/// The most corners of one sheet [`joint_lines`] reads.
pub const MAX_CORNERS: usize = 100_000;

/// An edge of a sheet lying on a joint line: how far along the line its two ends lie, and the
/// direction into the sheet from it (in the sheet's plane, square to the edge).
#[derive(Clone, Copy, Debug)]
struct OnLine {
    from: f64,
    to: f64,
    inward: Vec3,
}

/// A sheet read against one joint line: its unit normal, its edges on the line, and the
/// stretches of the line inside it, each as distances along the line.
struct Reading {
    normal: Vec3,
    edges: Vec<OnLine>,
    inside: Vec<(f64, f64)>,
}

/// The unit direction of `v`, however long it is; `why` refuses the zero vector.
fn direction(v: Vec3, why: &str) -> Result<Vec3> {
    v.length_and_unit().map(|(_, u)| Vec3::from(u)).ok_or_else(|| fail(why))
}

/// Sheet `s` read against the line through `point` along the unit `along`; `None` when the line
/// does not lie in the sheet's plane, or the sheet has no area.
fn read_sheet(s: &SheetOnPlane, point: Vec3, along: Vec3, zone: f64, sine: f64) -> Result<Option<Reading>> {
    let normal = direction(v3(s.plane.outward), "joint lines: a sheet's plane has a normal of zero length")?;
    if normal.dot(along).abs() > sine || (v3(s.plane.point) - point).dot(normal).abs() > zone {
        return Ok(None);
    }
    let count = s.corners.len();
    let corner = |i: usize| {
        i.checked_rem(count).and_then(|j| s.corners.get(j)).map(|c| v3(*c)).ok_or_else(|| fail("joint lines: a sheet has three corners or more"))
    };
    // The polygon's own turn (Newell's normal), summed about the first corner: its interior lies
    // to the left of each edge seen from the side this points to.
    let first = corner(0)?;
    let mut turn = Vec3::new(0.0, 0.0, 0.0);
    for i in 0..count {
        turn += (corner(i)? - first).cross(corner(i + 1)? - first);
    }
    let sense = turn.dot(normal);
    if sense.abs() <= zone * zone {
        return Ok(None);
    }
    let sense = if sense > 0.0 { 1.0 } else { -1.0 };
    let across = normal.cross(along);
    let off_line = |p: Vec3| (p - point).cross(along).length();
    let mut edges = Vec::new();
    let mut crossings = Vec::new();
    for i in 0..count {
        let (a, b) = (corner(i)?, corner(i + 1)?);
        if off_line(a) <= zone && off_line(b) <= zone {
            if (b - a).length() > zone {
                edges.push(OnLine { from: (a - point).dot(along), to: (b - point).dot(along), inward: normal.cross(b - a) * sense });
            }
            continue;
        }
        // An end within the zone of the line is on it and counts with the side below it, so a
        // closed outline changes side an even number of times.
        let on_line = |h: f64| if h.abs() <= zone { 0.0 } else { h };
        let (ha, hb) = (on_line((a - point).dot(across)), on_line((b - point).dot(across)));
        if (ha > 0.0) != (hb > 0.0) {
            let t = ha / (ha - hb);
            crossings.push((a + (b - a) * t - point).dot(along));
        }
    }
    if crossings.len() % 2 != 0 {
        return Err(fail("joint lines: a sheet's outline crosses the line an odd number of times"));
    }
    crossings.sort_by(f64::total_cmp);
    let inside = crossings.as_chunks::<2>().0.iter().map(|[x, y]| (*x, *y)).collect();
    Ok(Some(Reading { normal, edges, inside }))
}

/// A wall on a stretch of a joint line: a unit normal of its plane, a point of it, and whether its
/// sheets there lie on the line's plus and minus sides.
#[derive(Clone, Copy, Debug)]
struct WallOn {
    normal: Vec3,
    point: Vec3,
    plus: bool,
    minus: bool,
}

impl WallOn {
    /// Whether the plane through `point` with unit normal `normal` is this wall's: parallel to it
    /// over `near`'s reach, as [`planes_meeting`] calls planes parallel, and within its
    /// coincidence of it. Two planes that meet in a line, at however slight an angle, are two walls.
    fn holds(&self, normal: Vec3, point: Vec3, near: &Near) -> bool {
        let zone = near.coincidence().mm();
        self.normal.cross(normal).length() * near.reach().mm() <= zone && (point - self.point).dot(self.normal).abs() <= zone
    }

    /// Whether the wall runs on past the line on both sides.
    fn through(&self) -> bool {
        self.plus && self.minus
    }
}

/// A stretch `[lo, hi]` of a joint line with the same walls on it all along.
struct Piece {
    lo: f64,
    hi: f64,
    walls: Vec<WallOn>,
    sheets: Vec<usize>,
    meet: WallsMeet,
}

/// Whether `a` and `b` are the same walls, each ending on the line or running on past it alike:
/// matched one to one (augmenting paths), since within `near` one wall can hold
/// two that do not hold each other.
fn same_walls(a: &[WallOn], b: &[WallOn], near: &Near) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let fits = |i: usize, j: usize| match (a.get(i), b.get(j)) {
        (Some(w), Some(v)) => v.holds(w.normal, w.point, near) && v.through() == w.through(),
        _ => false,
    };
    let mut of_b: Vec<Option<usize>> = vec![None; b.len()];
    let mut of_a: Vec<Option<usize>> = vec![None; a.len()];
    for start in 0..a.len() {
        let mut came: Vec<Option<usize>> = vec![None; b.len()];
        let mut queue = std::collections::VecDeque::from([start]);
        let mut free = None;
        'search: while let Some(i) = queue.pop_front() {
            for (j, from) in came.iter_mut().enumerate() {
                if from.is_some() || !fits(i, j) {
                    continue;
                }
                *from = Some(i);
                if let Some(k) = of_b.get(j).copied().flatten() {
                    queue.push_back(k);
                } else {
                    free = Some(j);
                    break 'search;
                }
            }
        }
        let Some(mut j) = free else { return false };
        loop {
            let Some(i) = came.get(j).copied().flatten() else { return false };
            let before = of_a.get(i).copied().flatten();
            if let (Some(x), Some(y)) = (of_b.get_mut(j), of_a.get_mut(i)) {
                *x = Some(i);
                *y = Some(j);
            }
            match before {
                Some(k) if i != start => j = k,
                _ => break,
            }
        }
    }
    true
}

/// The stretch `(lo, hi)` of the line through `point` along `along`, read from `read`: the
/// sheets with an edge all along it, or whose interior the line crosses all along it, grouped
/// into walls. `None` when no sheet has an edge there or fewer than two walls are on it.
fn piece(sheets: &[SheetOnPlane], read: &[(usize, Reading)], point: Vec3, along: Vec3, (lo, hi): (f64, f64), near: &Near) -> Option<Piece> {
    let mid = (lo + hi) * 0.5;
    let covers = |a: f64, b: f64| a.min(b) < mid && mid < a.max(b);
    let mut walls: Vec<WallOn> = Vec::new();
    let mut on: Vec<usize> = Vec::new();
    let mut edged = false;
    for (i, r) in read {
        let edges: Vec<&OnLine> = r.edges.iter().filter(|e| covers(e.from, e.to)).collect();
        let through = edges.is_empty() && r.inside.iter().any(|(a, b)| covers(*a, *b));
        if edges.is_empty() && !through {
            continue;
        }
        edged |= !edges.is_empty();
        let plane_point = sheets.get(*i).map_or(point, |s| v3(s.plane.point));
        let at = if let Some(w) = walls.iter().position(|w| w.holds(r.normal, plane_point, near)) {
            w
        } else {
            walls.push(WallOn { normal: r.normal, point: plane_point, plus: false, minus: false });
            walls.len() - 1
        };
        let Some(wall) = walls.get_mut(at) else { continue };
        let across = wall.normal.cross(along);
        if through {
            wall.plus = true;
            wall.minus = true;
        }
        for e in edges {
            if e.inward.dot(across) > 0.0 {
                wall.plus = true;
            } else {
                wall.minus = true;
            }
        }
        on.push(*i);
    }
    if !edged {
        return None;
    }
    let meet = match walls.as_slice() {
        [a, b] => match (a.through(), b.through()) {
            (false, false) => WallsMeet::Corner,
            (true, true) => WallsMeet::Cross,
            _ => WallsMeet::Tee,
        },
        [] | [_] => return None,
        _ => WallsMeet::Star,
    };
    Some(Piece { lo, hi, walls, sheets: on, meet })
}

/// The joint lines `meetings` make among `sheets` (main's `mid_joint::joint_lines`, plain
/// polygon and line maths): meetings on one line (within the angular tolerance, and within the
/// coincidence of `near` all along the stretch their sheets reach) are read together. The line
/// is cut wherever a sheet's edge on it, or a stretch of it inside a sheet, starts or ends, and
/// each stretch between two cuts is read on its own: a sheet is on it when one of its edges lies
/// all along it, or the line crosses its interior all along it. Sheets in one plane (parallel over
/// `near`'s reach and within its coincidence, as [`planes_meeting`] reads it) are one
/// wall; how the walls meet is read from the sides of the line they lie on ([`WallsMeet`]). A
/// stretch where no sheet has an edge, or with fewer than two walls, is left out. Neighbouring
/// stretches with the same walls meeting the same way are one joint line. The angular tolerance
/// is half a degree (`scx_num::consts::PARALLEL_ANGLE_RAD`), the distance `near`'s coincidence.
///
/// # Errors
/// More than [`MAX_SHEETS`] sheets or meetings, a meeting naming a sheet past those given, a
/// sheet with fewer than three or more than [`MAX_CORNERS`] corners, a corner, plane or line that
/// is not finite, a normal or direction of zero length; a stop (cancelled).
pub fn joint_lines(sheets: &[SheetOnPlane], meetings: &[Meeting], near: &Near) -> Result<Vec<JointLine>> {
    let stopped = || Error::stop("joint lines: cancelled");
    if crate::watch::cancelled() {
        return Err(stopped());
    }
    if sheets.len() > MAX_SHEETS || meetings.len() > MAX_SHEETS {
        return Err(fail("joint lines: too many sheets or meetings"));
    }
    let finite = |v: &[f64; 3]| v.iter().all(|c| c.is_finite());
    for s in sheets {
        if !(3..=MAX_CORNERS).contains(&s.corners.len()) {
            return Err(fail("joint lines: a sheet has three corners or more, and not too many"));
        }
        if !(s.corners.iter().all(finite) && finite(&s.plane.point) && finite(&s.plane.outward)) {
            return Err(fail("joint lines: corners and planes must be finite"));
        }
        direction(v3(s.plane.outward), "joint lines: a sheet's plane has a normal of zero length")?;
    }
    for m in meetings {
        if !(finite(&m.line.point) && finite(&m.line.direction)) {
            return Err(fail("joint lines: a line must be finite"));
        }
        if m.sheets.iter().any(|i| *i >= sheets.len()) {
            return Err(fail("joint lines: a meeting names a sheet past those given"));
        }
    }
    let zone = near.coincidence().mm();
    let sine = scx_num::fmath::sin(scx_num::consts::PARALLEL_ANGLE_RAD);
    // The meetings on one line, read together: a point, its unit direction and the sheets of
    // every meeting on it.
    let mut lines: Vec<(Vec3, Vec3, Vec<usize>)> = Vec::new();
    for m in meetings {
        if crate::watch::cancelled() {
            return Err(stopped());
        }
        let along = direction(v3(m.line.direction), "joint lines: a line's direction has zero length")?;
        let at = v3(m.line.point);
        let (lo, hi) = m
            .sheets
            .iter()
            .filter_map(|i| sheets.get(*i))
            .flat_map(|s| s.corners.iter())
            .map(|c| (v3(*c) - at).dot(along))
            .fold((0.0_f64, 0.0_f64), |(lo, hi), t| (lo.min(t), hi.max(t)));
        let reach = [at + along * lo, at + along * hi];
        let same = lines.iter_mut().find(|(p, d, _)| along.cross(*d).length() <= sine && reach.iter().all(|q| (*q - *p).cross(*d).length() <= zone));
        match same {
            Some((_, _, on)) => on.extend_from_slice(&m.sheets),
            None => lines.push((at, along, m.sheets.clone())),
        }
    }
    let mut out = Vec::new();
    for (point, along, mut candidates) in lines {
        if crate::watch::cancelled() {
            return Err(stopped());
        }
        candidates.sort_unstable();
        candidates.dedup();
        let mut read: Vec<(usize, Reading)> = Vec::new();
        for i in candidates {
            let Some(s) = sheets.get(i) else { continue };
            if let Some(r) = read_sheet(s, point, along, zone, sine)? {
                read.push((i, r));
            }
        }
        let mut cuts: Vec<f64> =
            read.iter().flat_map(|(_, r)| r.edges.iter().flat_map(|e| [e.from, e.to]).chain(r.inside.iter().flat_map(|(a, b)| [*a, *b]))).collect();
        cuts.sort_by(f64::total_cmp);
        cuts.dedup_by(|later, kept| *later - *kept <= zone);
        // Each edge and stretch inside a sheet starts and ends at the cut it was merged into.
        let snap = |t: f64| cuts.partition_point(|c| *c <= t).checked_sub(1).and_then(|i| cuts.get(i)).copied().unwrap_or(t);
        for (_, r) in &mut read {
            for e in &mut r.edges {
                (e.from, e.to) = (snap(e.from), snap(e.to));
            }
            for (a, b) in &mut r.inside {
                (*a, *b) = (snap(*a), snap(*b));
            }
        }
        let mut pieces: Vec<Piece> = Vec::new();
        for w in cuts.windows(2) {
            let [lo, hi] = w else { continue };
            let Some(p) = piece(sheets, &read, point, along, (*lo, *hi), near) else { continue };
            match pieces.last_mut() {
                Some(last) if p.lo <= last.hi + zone && last.meet == p.meet && same_walls(&last.walls, &p.walls, near) => {
                    last.hi = p.hi;
                    last.sheets.extend(p.sheets);
                }
                _ => pieces.push(p),
            }
        }
        for mut p in pieces {
            p.sheets.sort_unstable();
            p.sheets.dedup();
            out.push(JointLine { sheets: p.sheets, ends: [av(point + along * p.lo), av(point + along * p.hi)], meet: p.meet });
        }
    }
    Ok(out)
}

/// Where halfway planes `a` and `b` meet; `None` where they are parallel or meet nowhere either
/// plane's points can place.
pub fn planes_meeting(a: &OutwardPlane, b: &OutwardPlane, near: &Near) -> Result<Option<Line>> {
    Ok(match bq::planes_meeting(&a.x(), &b.x(), near)? {
        bq::Meeting::Line(l) => Some(Line { point: ap(l.point), direction: av(l.direction) }),
        _ => None,
    })
}

/// What [`move_edge_onto_line`] did with a side.
#[derive(Clone, Debug, PartialEq)]
pub enum EdgeMove {
    /// The side moved onto the line: the polygon's corners after it, as many as before.
    Moved(Vec<[f64; 3]>),
    /// The side is not parallel to the line, or a side beside it is parallel to the line (so it
    /// never crosses it, and the corner has nowhere to slide to).
    NotParallel,
    /// The move would turn side `side` (its first corner's index) round past its far corner,
    /// folding the polygon: not made.
    Folds {
        /// The side that would turn round.
        side: usize,
    },
    /// Side `side`, the one moved or one beside it, has no length: not moved.
    Collapsed {
        /// The side with no length.
        side: usize,
    },
    /// Moved, the side or one beside it would cross side `side`, one not beside it (the line
    /// runs through a notch): not made.
    Crosses {
        /// The side that would be crossed.
        side: usize,
    },
}

/// What [`sides_along`] looks for a polygon's sides along.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Along {
    /// A segment between two points: a side lies on its line, within its ends.
    Segment([[f64; 3]; 2]),
    /// A whole line: a side lies on it, anywhere.
    Line(Line),
}

/// `polygon` as scx's points: three corners or more, not too many, all finite.
fn corners_of(polygon: &[[f64; 3]]) -> Result<Vec<Point3>> {
    if !(3..=MAX_CORNERS).contains(&polygon.len()) {
        return Err(fail("a polygon has three or more corners, and not too many"));
    }
    if !polygon.iter().flatten().all(|c| c.is_finite()) {
        return Err(fail("a polygon's corners must be finite"));
    }
    Ok(polygon.iter().map(|p| p3(*p)).collect())
}

/// Side `k` of `corners` (going round), from its first corner to the next.
fn side_of(corners: &[Point3], k: usize) -> Option<(Point3, Point3)> {
    Some((*corners.get(k)?, *corners.get(k + 1).or_else(|| corners.first())?))
}

/// The sides of `polygon` (each by its first corner's index, in order) lying along `along` within
/// `slack`, parallel to it within the angular tolerance (`scx_num::consts::PARALLEL_ANGLE_RAD`),
/// and for a segment within its ends, `slack` past them allowed. A side or segment no longer than
/// `slack` has no direction to compare and lies along nothing.
///
/// # Errors
/// Fewer than three corners or too many, a corner, point or direction that is not finite, a line's
/// direction of zero length, or a slack that is negative or not finite.
pub fn sides_along(polygon: &[[f64; 3]], along: &Along, slack: f64) -> Result<Vec<usize>> {
    let corners = corners_of(polygon)?;
    if !(slack.is_finite() && slack >= 0.0) {
        return Err(fail("the slack is a finite length, zero or more"));
    }
    let finite = |v: &[f64; 3]| v.iter().all(|c| c.is_finite());
    let (origin, unit, extent) = match along {
        Along::Segment([s0, s1]) => {
            let d = p3(*s1) - p3(*s0);
            if !(finite(s0) && finite(s1) && finite(&av(d))) {
                return Err(fail("the segment's ends must be finite and near enough to measure"));
            }
            match d.length_and_unit() {
                Some((length, unit)) if length > slack => (p3(*s0), *unit, Some(length)),
                _ => return Ok(Vec::new()),
            }
        }
        Along::Line(line) => {
            if !(finite(&line.point) && finite(&line.direction)) {
                return Err(fail("the line must be finite"));
            }
            let unit = v3(line.direction).length_and_unit().map(|(_, u)| *u).ok_or_else(|| fail("the line's direction has zero length"))?;
            (p3(line.point), unit, None)
        }
    };
    let sine = scx_num::fmath::sin(scx_num::consts::PARALLEL_ANGLE_RAD);
    let on = |p: Point3| {
        let r = p - origin;
        let t = r.dot(unit);
        (r - unit * t).length() <= slack && extent.is_none_or(|length| t >= -slack && t <= length + slack)
    };
    Ok((0..corners.len())
        .filter(|&k| {
            side_of(&corners, k).is_some_and(|(a, b)| {
                (b - a).length_and_unit().is_some_and(|(length, side)| length > slack && side.cross(unit).length() <= sine && on(a) && on(b))
            })
        })
        .collect())
}

/// The sides of `polygon` that already lie on `line` within the coincidence of `near`.
///
/// # Errors
/// As [`sides_along`].
pub fn sides_on_line(polygon: &[[f64; 3]], line: &Line, near: &Near) -> Result<Vec<usize>> {
    sides_along(polygon, &Along::Line(*line), near.coincidence().mm())
}

/// `polygon` (a planar outline, no repeated closing point) without its slits: a slit is a side run
/// out along a line and back, as a wall that starts at a sheet's edge and stops inside it leaves.
/// `None` where there is none to take out.
///
/// scx has no such operation yet (PF9511), so none is ever taken out here: a sheet with a slit
/// goes on to be built from its outline as it is, and is refused there as before (#38185).
pub fn without_slits(_polygon: &[[f64; 3]]) -> Result<Option<Vec<[f64; 3]>>> {
    Ok(None)
}

/// `polygon` with its edge `edge` moved onto `line`, its neighbours stretched to meet it, or why
/// it was not moved ([`EdgeMove`]), as scx tells it (`scx_bodyq::move_edge_onto_line`).
///
/// # Errors
/// A polygon or line scx refuses.
pub fn move_edge_onto_line(polygon: &[[f64; 3]], edge: usize, line: &Line, near: &Near) -> Result<EdgeMove> {
    let corners = corners_of(polygon)?;
    let target = bq::Line3 { point: p3(line.point), direction: v3(line.direction) };
    Ok(match bq::move_edge_onto_line(&corners, edge, &target, near.coincidence())? {
        bq::Moved::Polygon(moved) => EdgeMove::Moved(moved.into_iter().map(ap).collect()),
        bq::Moved::EdgeNotParallel | bq::Moved::NeighbourParallel { .. } => EdgeMove::NotParallel,
        bq::Moved::Folds { edge } => EdgeMove::Folds { side: edge },
        bq::Moved::Collapsed { edge } => EdgeMove::Collapsed { side: edge },
        bq::Moved::Crosses { edge } => EdgeMove::Crosses { side: edge },
        // `TooFar` is the answer to a limit on the move, and none is given here.
        _ => return Err(fail("the kernel gave an answer this move doesn't ask for")),
    })
}

/// An ellipse in space: its centre and semi-axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ellipse {
    pub centre: [f64; 3],
    pub major: [f64; 3],
    pub minor: [f64; 3],
}

/// Where a plane meets a cylinder.
#[derive(Clone, Debug, PartialEq)]
pub enum PlaneCylinder {
    Lines(Vec<Line>),
    Ellipse { ellipse: Ellipse, square: bool, tilted: bool },
}

/// Where plane `on` meets the cylinder about `axis` through `axis_point`; `None` where it misses.
pub fn plane_meets_cylinder(on: &OutwardPlane, axis_point: [f64; 3], axis: [f64; 3], radius: f64, near: &Near) -> Result<Option<PlaneCylinder>> {
    Ok(match bq::plane_meets_cylinder(&on.x(), p3(axis_point), v3(axis), Length::from_mm(radius), near)? {
        bq::PlaneCylinder::Lines(lines) => {
            Some(PlaneCylinder::Lines(lines.iter().map(|l| Line { point: ap(l.point), direction: av(l.direction) }).collect()))
        }
        bq::PlaneCylinder::Ellipse { ellipse, square, tilted } => Some(PlaneCylinder::Ellipse {
            ellipse: Ellipse { centre: ap(ellipse.centre), major: av(ellipse.major), minor: av(ellipse.minor) },
            square,
            tilted,
        }),
        _ => None,
    })
}

/// A quarter of an ellipse in a plane, as a rational quadratic.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Conic {
    pub a: [f64; 2],
    pub apex: [f64; 2],
    pub b: [f64; 2],
    pub w: f64,
}

/// `ellipse` in `f`'s coordinates, as its four quarters counter-clockwise.
pub fn ellipse_in_frame(f: &Frame, ellipse: &Ellipse) -> Result<[Conic; 4]> {
    let e = bq::Ellipse3 { centre: p3(ellipse.centre), major: v3(ellipse.major), minor: v3(ellipse.minor) };
    let quarters = bq::ellipse_in_frame(&f.x()?, &e)?;
    Ok(quarters.map(|q| Conic { a: [q.a.x, q.a.y], apex: [q.apex.x, q.apex.y], b: [q.b.x, q.b.y], w: q.w }))
}

/// How far from `point` along `axis` plane `on` lies; `None` where the axis runs along it.
pub fn along_axis_to_plane(on: &OutwardPlane, point: [f64; 3], axis: [f64; 3], near: &Near) -> Result<Option<f64>> {
    Ok(bq::along_axis_to_plane(&on.x(), p3(point), v3(axis), near)?.map(Length::mm))
}

/// `point` moved square to the axis onto the cylinder about it.
pub fn onto_cylinder(axis_point: [f64; 3], axis: [f64; 3], radius: f64, point: [f64; 3]) -> Result<[f64; 3]> {
    Ok(ap(bq::onto_cylinder(p3(axis_point), v3(axis), Length::from_mm(radius), p3(point))?))
}

/// Whether an open circular edge of `sheet` (a rim: an edge one face uses) lies whole on plane
/// `on`, within the coincidence of `near`.
///
/// # Errors
/// A mesh body, or scx's refusal.
pub fn rim_on_plane(sheet: &crate::Body, on: &OutwardPlane, near: &Near) -> Result<bool> {
    let sheet = sheet.scx().map_err(|e| Error(e.to_string()))?;
    for edge in crate::surfaces::open_edges(sheet).into_iter().filter_map(|e| sheet.edge(e)) {
        let scx_brep::EdgeShape::Curve { curve: scx_curve::Curve::Circle(c), .. } = &edge.geometry().shape else { continue };
        let frame = c.frame();
        if bq::circle_on_plane(&on.x(), frame.origin(), frame.x().as_vec(), frame.y().as_vec(), c.radius(), near)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A circle a flat sheet is joined to a round wall on, in the sheet's coordinates: its centre,
/// radius, and the wall's inner and outer radii.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct JointCircle {
    pub centre: Vec2,
    pub radius: f64,
    pub inner: f64,
    pub outer: f64,
}

/// A flat sheet joined on circles: what is left of it, the area its filled parts still cover,
/// and which circles were joined whole or only in part.
#[derive(Clone, Debug, PartialEq)]
pub struct CircleJoints {
    pub shared: Vec<Region2>,
    pub filled_over: f64,
    pub joined: Vec<usize>,
    pub partial: Vec<usize>,
}

/// The sheet `shared` (with its filled parts `filled`, covering `filled_over`) joined on each of
/// `circles` in turn, at coincidence `tol`.
pub fn join_on_circles(shared: &[Region2], filled: &[Region2], filled_over: f64, circles: &[JointCircle], tol: f64) -> Result<CircleJoints> {
    let res = resolution(tol);
    let near = near(tol, tol)?;
    let shared = checked_regions(shared, res)?;
    let filled = checked_regions(filled, res)?;
    let circles: Vec<bq::JointCircle> = circles
        .iter()
        .map(|c| bq::JointCircle {
            centre: Point2::new(c.centre.x, c.centre.y),
            radius: Length::from_mm(c.radius),
            inner: Length::from_mm(c.inner),
            outer: Length::from_mm(c.outer),
        })
        .collect();
    let mut budget = Budget::new(WORK);
    let stop = Stop::new();
    let made = bq::join_on_circles(&shared, &filled, filled_over, &circles, res, &near, &mut budget, &stop)?;
    Ok(CircleJoints { shared: regions2(&made.shared)?, filled_over: made.filled_over, joined: made.joined, partial: made.partial })
}

// ---- Sheets ----

/// A wall a sheet stands in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wall {
    Flat { face: OutwardPlane, thickness: f64 },
    Drafted { first: OutwardPlane, second: OutwardPlane },
    Round { axis_point: [f64; 3], axis: [f64; 3], inner: f64, outer: f64 },
}

/// A plane's frame: its origin and two unit axes in it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub origin: [f64; 3],
    pub x: [f64; 3],
    pub y: [f64; 3],
}

impl Frame {
    fn x(&self) -> Result<scx_num::frame::Frame> {
        let (x, y) = (v3(self.x), v3(self.y));
        scx_num::frame::Frame::new(p3(self.origin), x.cross(y), x).ok_or_else(|| fail("the frame's axes make no plane"))
    }
}

/// Whether every one of `points` lies in `wall`, within `slack`.
pub fn wall_holds(wall: &Wall, points: &[[f64; 3]], slack: f64) -> Result<bool> {
    let wall = match *wall {
        Wall::Flat { face, thickness } => bq::Wall::Flat { face: face.x(), thickness: Length::from_mm(thickness) },
        Wall::Drafted { first, second } => bq::Wall::Drafted { first: first.x(), second: second.x() },
        Wall::Round { axis_point, axis, inner, outer } => {
            bq::Wall::Round { axis_point: p3(axis_point), axis: v3(axis), inner: Length::from_mm(inner), outer: Length::from_mm(outer) }
        }
    };
    let points: Vec<Point3> = points.iter().map(|p| p3(*p)).collect();
    Ok(matches!(bq::wall_holds(&wall, &points, Length::from_mm(slack))?, bq::Holds::Yes))
}

/// `regions` with every part narrower than `width` worn away, at `tolerance`.
pub fn eroded(regions: &[Region2], width: f64, tolerance: f64) -> Result<Vec<Region2>> {
    if regions.is_empty() {
        return Ok(Vec::new());
    }
    let res = resolution(tolerance);
    let checked = checked_regions(regions, res)?;
    let mut budget = Budget::new(WORK);
    let stop = Stop::new();
    let worn = scx_planar::eroded(&checked, width, res, &mut budget, &stop).map_err(|e| Error(e.to_string()))?;
    regions2(&worn.regions)
}

/// The area of the planar polygon through `corners`.
pub fn polygon_area(corners: &[[f64; 3]]) -> Result<f64> {
    let corners: Vec<Point3> = corners.iter().map(|p| p3(*p)).collect();
    Ok(bq::polygon_area(&corners)?)
}

/// `point` moved square onto plane `on`.
pub fn onto_plane(on: &OutwardPlane, point: [f64; 3]) -> Result<[f64; 3]> {
    Ok(ap(bq::onto_plane(&on.x(), p3(point))?))
}

/// `point` in `f`'s coordinates.
pub fn in_frame(f: &Frame, point: [f64; 3]) -> Result<[f64; 2]> {
    let q = bq::in_frame(&f.x()?, p3(point))?;
    Ok([q.x, q.y])
}

/// The point at `uv` in `f`'s coordinates.
pub fn from_frame(f: &Frame, uv: [f64; 2]) -> Result<[f64; 3]> {
    Ok(ap(bq::from_frame(&f.x()?, Point2::new(uv[0], uv[1]))?))
}

// ---- Regions ----

/// The resolution of coincidence `tol` (the default where `tol` makes none).
fn resolution(tol: f64) -> Resolution {
    Resolution::new(Length::from_mm(tol)).unwrap_or(Resolution::DEFAULT)
}

/// `regions` as scx's checked regions at `res` (the kernel's loose forms, checked here at the
/// sheet's own resolution).
fn checked_regions(regions: &[Region2], res: Resolution) -> Result<Vec<scx_planar::Region>> {
    regions
        .iter()
        .map(|r| {
            let loose = crate::scx_values::loose_region(r).ok_or_else(|| fail("a sheet's outline has a Bézier segment scx does not hold"))?;
            scx_planar::Region::from_loose(&loose, res).map_err(|e| Error(e.to_string()))
        })
        .collect()
}

fn regions2(regions: &[scx_planar::Region]) -> Result<Vec<Region2>> {
    regions
        .iter()
        .map(|r| {
            crate::scx_values::region2_of(r)
                .ok_or_else(|| fail("a region scx made has a curve a sheet's outline does not hold (an ellipse or Bézier arc)"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two sheets 10 x 4 that share the edge x = 0, y 0 to 10, the second tilted up `degrees`,
    /// each plane given by a point of that edge: they are two walls meeting in a corner at 0.3
    /// degrees as at 30, and one wall, so no joint, only when they lie in one plane.
    #[test]
    fn sheets_at_a_slight_angle_are_two_walls_and_sheets_in_one_plane_are_one() {
        let near = near(1e-5, 1e2).unwrap();
        let read = |degrees: f64| {
            let (sin, cos) =
                (scx_num::fmath::sin(degrees * std::f64::consts::PI / 180.0), scx_num::fmath::cos(degrees * std::f64::consts::PI / 180.0));
            let flat = SheetOnPlane {
                corners: vec![[-4.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 10.0, 0.0], [-4.0, 10.0, 0.0]],
                plane: OutwardPlane { point: [0.0, 5.0, 0.0], outward: [0.0, 0.0, 1.0] },
            };
            let tilted = SheetOnPlane {
                corners: vec![[0.0, 0.0, 0.0], [4.0 * cos, 0.0, 4.0 * sin], [4.0 * cos, 10.0, 4.0 * sin], [0.0, 10.0, 0.0]],
                plane: OutwardPlane { point: [0.0, 5.0, 0.0], outward: [-sin, 0.0, cos] },
            };
            let line = Line { point: [0.0, 0.0, 0.0], direction: [0.0, 1.0, 0.0] };
            joint_lines(&[flat, tilted], &[Meeting { line, sheets: vec![0, 1] }], &near).unwrap()
        };
        let corner = JointLine { sheets: vec![0, 1], ends: [[0.0, 0.0, 0.0], [0.0, 10.0, 0.0]], meet: WallsMeet::Corner };
        assert_eq!(read(30.0), vec![corner.clone()]);
        assert_eq!(read(0.3), vec![corner]);
        assert_eq!(read(0.0), vec![]);
    }

    /// A sheet's side read along an edge and moved onto a line (main's test of its shipped kernel,
    /// the lengths told apart as the mid-surface tells them).
    #[test]
    fn the_shipped_kernel_finds_and_moves_a_sheets_side() {
        let near = near(1e-5, 1e2).unwrap();
        let (x, y) = ([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let sheet = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 2.0, 0.0], [0.0, 2.0, 0.0]];
        let got = sides_along(&sheet, &Along::Segment([[-1.0, 0.0, 0.0], [5.0, 0.0, 0.0]]), 1e-9);
        assert_eq!(got, Ok(vec![0]));
        let at = |at: f64| Line { point: [at, 0.0, 0.0], direction: y };
        assert_eq!(sides_on_line(&sheet, &at(0.0), &near), Ok(vec![3]));
        assert_eq!(sides_on_line(&sheet, &at(5.0), &near), Ok(vec![]));
        assert_eq!(move_edge_onto_line(&sheet, 3, &at(5.0), &near), Ok(EdgeMove::Folds { side: 2 }));
        // A 10 x 10 sheet notched from its top down to y = 3 between x = 3 and 7: its bottom onto
        // y = 5 would run through the notch's sides at x = 7 and x = 3 (3 and 5); onto y = 2 it moves.
        let notched =
            [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [7.0, 10.0], [7.0, 3.0], [3.0, 3.0], [3.0, 10.0], [0.0, 10.0]].map(|[x, y]| [x, y, 0.0]);
        let level = |at: f64| Line { point: [0.0, at, 0.0], direction: x };
        let crossed = move_edge_onto_line(&notched, 0, &level(5.0), &near);
        assert!(matches!(crossed, Ok(EdgeMove::Crosses { side: 3 | 5 })), "{crossed:?}");
        assert!(matches!(move_edge_onto_line(&notched, 0, &level(2.0), &near), Ok(EdgeMove::Moved(_))));
        // The left side is square to the line.
        assert_eq!(move_edge_onto_line(&notched, 7, &level(2.0), &near), Ok(EdgeMove::NotParallel));
        // A side with no length can't be moved, nor one beside it.
        let closed_up = [[0.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 0.0, 0.0], [0.0, 2.0, 0.0]];
        assert_eq!(move_edge_onto_line(&closed_up, 0, &level(1.0), &near), Ok(EdgeMove::Collapsed { side: 1 }));
        // Trimmed to x = 1: the left side's corners slide along the top and bottom to it.
        let Ok(EdgeMove::Moved(trimmed)) = move_edge_onto_line(&sheet, 3, &at(1.0), &near) else { panic!("not moved") };
        let want = [[1.0, 0.0, 0.0], [4.0, 0.0, 0.0], [4.0, 2.0, 0.0], [1.0, 2.0, 0.0]];
        assert!(trimmed.iter().zip(want).all(|(p, w)| p.iter().zip(w).all(|(a, b)| (a - b).abs() < 1e-12)), "{trimmed:?}");
        assert!(sides_along(&sheet, &Along::Segment([x, y]), -1.0).is_err_and(|e| !e.stopped()));
    }
}
