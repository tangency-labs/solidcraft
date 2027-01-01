//! The half-section of a turned part, read back from its faces: the axes its cylinders suggest
//! ([`suggest_axes`]) and, about one axis, the closed half-profile its coaxial cylinders (lands)
//! and square planes (shoulders) bound ([`half_section`]).
//!
//! A face takes part only by what can be shown of it. Faces of one cylinder or one plane that meet
//! are one land or shoulder (a file often splits a cylinder in halves), and that land or shoulder
//! must have the area of its whole ring: a keyway, a cross hole or a missing sector leaves less, and
//! it is then named in [`HalfSection::unresolved`], as is each face of another kind or place. The
//! section of a part with an unresolved face is that of the part without what the face belongs to.

use std::f64::consts::{PI, TAU};

use cad_values::{Plane, Vec2, Vec3};

use crate::det::DetMath;
use crate::vec_geom::Vec3Geom;

/// A line in space, `direction` of length 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    /// A point on it.
    pub origin: Vec3,
    /// Its direction.
    pub direction: Vec3,
}

impl Axis {
    /// The axis through `origin` along `direction` (any length but zero).
    #[must_use]
    pub fn new(origin: Vec3, direction: Vec3) -> Option<Axis> {
        let direction = direction.normalized()?;
        (origin.is_finite() && direction.is_finite()).then_some(Axis { origin, direction })
    }

    /// `p` by its distance from the axis (x) and its place along it (y).
    #[must_use]
    pub fn section_point(&self, p: Vec3) -> Vec2 {
        let v = p - self.origin;
        let along = v.dot(self.direction);
        Vec2::new((v - self.direction * along).len(), along)
    }

    /// Whether the line through `origin` along unit `direction` is this axis: parallel within
    /// `angle` (radians), and within `tol` of it at `origin`.
    pub(crate) fn holds(&self, origin: Vec3, direction: Vec3, tol: f64, angle: f64) -> bool {
        self.direction.cross(direction).len() <= angle && self.section_point(origin).x <= tol
    }
}

/// What a face lies on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// `axis` of length 1; `outward` where the part's outward normal points away from the axis.
    Cylinder {
        /// A point on it.
        origin: Vec3,
        /// Its direction.
        axis: Vec3,
        /// Its radius.
        radius: f64,
        /// Whether the material is inside it.
        outward: bool,
    },
    /// The part's outward `normal`, of length 1.
    Plane {
        /// A point on it.
        point: Vec3,
        /// The outward normal.
        normal: Vec3,
    },
    /// `axis` of length 1 points from the apex into the cone; `outward` as for a cylinder.
    Cone {
        /// Its apex.
        apex: Vec3,
        /// Its direction.
        axis: Vec3,
        /// The angle between the axis and its side, radians.
        half_angle: f64,
        /// Whether the material is inside it.
        outward: bool,
    },
    /// `outward` where the material is inside it.
    Sphere {
        /// Its centre.
        centre: Vec3,
        /// Its radius.
        radius: f64,
        /// Whether the material is inside it.
        outward: bool,
    },
    /// `axis` of length 1; `outward` where the material is inside the tube.
    Torus {
        /// The middle of the ring.
        centre: Vec3,
        /// The ring's direction.
        axis: Vec3,
        /// The ring's radius.
        major: f64,
        /// The tube's radius.
        minor: f64,
        /// Whether the material is inside the tube.
        outward: bool,
    },
    /// Any other surface.
    Other,
}

impl Shape {
    /// The cylinder of a face whose outward normal at its point `at` is `normal`.
    #[must_use]
    pub fn cylinder(origin: Vec3, axis: Vec3, radius: f64, at: Vec3, normal: Vec3) -> Shape {
        let from = at - origin;
        let away = from - axis * from.dot(axis);
        Shape::Cylinder {
            origin,
            axis,
            radius,
            outward: away.dot(normal) > 0.0,
        }
    }
}

/// A face of the part: what it lies on, its area and points of its edges.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    /// What it lies on.
    pub shape: Shape,
    /// Its area.
    pub area: f64,
    /// Points of its edges.
    pub rim: Vec<Vec3>,
}

/// How near things must be to count as one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tolerance {
    /// Lengths, mm.
    pub length: f64,
    /// Directions, radians.
    pub angle: f64,
    /// The share of a whole ring's area that may be missing or extra.
    pub area: f64,
}

/// An axis the part's cylinders share, with the faces that show it.
#[derive(Clone, Debug, PartialEq)]
pub struct Suggested {
    /// The axis.
    pub axis: Axis,
    /// The cylinders about the axis.
    pub cylinders: Vec<usize>,
    /// The planes square to it.
    pub planes: Vec<usize>,
    /// The share of the part's area on those faces, 0 to 1.
    pub share: f64,
}

/// The axes of the part's cylinders, that of the most area first. The cylinder of most area among
/// those on one line gives the line, pointing the way its largest coordinate is positive.
#[must_use]
pub fn suggest_axes(faces: &[Face], tol: &Tolerance) -> Vec<Suggested> {
    let mut order: Vec<(usize, Axis)> = Vec::new();
    for (i, f) in faces.iter().enumerate() {
        if let Shape::Cylinder { origin, axis, .. } = f.shape
            && let Some(axis) = Axis::new(origin, axis)
        {
            order.push((i, axis));
        }
    }
    let area = |i: usize| faces.get(i).map_or(0.0, |f| f.area);
    order.sort_by(|a, b| area(b.0).total_cmp(&area(a.0)).then(a.0.cmp(&b.0)));
    let mut found: Vec<Suggested> = Vec::new();
    for (_, axis) in order {
        if !found.iter().any(|s| {
            s.axis
                .holds(axis.origin, axis.direction, tol.length, tol.angle)
        }) {
            found.push(evidence(
                faces,
                Axis {
                    direction: upward(axis.direction),
                    ..axis
                },
                tol,
            ));
        }
    }
    found.sort_by(|a, b| b.share.total_cmp(&a.share));
    found
}

/// The faces about `axis`.
#[must_use]
pub fn evidence(faces: &[Face], axis: Axis, tol: &Tolerance) -> Suggested {
    let (mut cylinders, mut planes, mut on) = (Vec::new(), Vec::new(), 0.0);
    for (i, f) in faces.iter().enumerate() {
        match f.shape {
            Shape::Cylinder {
                origin, axis: line, ..
            } if axis.holds(origin, line, tol.length, tol.angle) => cylinders.push(i),
            Shape::Plane { normal, .. } if normal.cross(axis.direction).len() <= tol.angle => {
                planes.push(i);
            }
            _ => continue,
        }
        on += f.area;
    }
    let total: f64 = faces.iter().map(|f| f.area).sum();
    Suggested {
        axis,
        cylinders,
        planes,
        share: if total > 0.0 { on / total } else { 0.0 },
    }
}

/// `d` or its opposite, whichever has its largest coordinate positive.
fn upward(d: Vec3) -> Vec3 {
    let largest =
        [d.x, d.y, d.z].into_iter().fold(
            0.0,
            |m: f64, c| if c.abs() > m.abs() + 1e-9 { c } else { m },
        );
    if largest < 0.0 { d * -1.0 } else { d }
}

/// A run of one radius: a cylinder about the axis.
#[derive(Clone, Debug, PartialEq)]
pub struct Land {
    /// Its radius.
    pub radius: f64,
    /// Where it starts and ends along the axis.
    pub span: [f64; 2],
    /// Whether the material is inside it (a shaft), not outside it (a bore).
    pub outward: bool,
    /// Its faces, by index.
    pub faces: Vec<usize>,
    /// The share of the whole ring its faces cover.
    pub covered: f64,
}

/// A plane square to the axis between two radii, the inner 0 for a disc.
#[derive(Clone, Debug, PartialEq)]
pub struct Shoulder {
    /// Its place along the axis.
    pub at: f64,
    /// Its inner and outer radius.
    pub radii: [f64; 2],
    /// Whether the outward normal points along the axis, not against it.
    pub up: bool,
    /// Its faces, by index.
    pub faces: Vec<usize>,
    /// The share of the whole ring its faces cover.
    pub covered: f64,
}

/// Why a face is not explained by the section.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    /// A cylinder about another line.
    OffAxis,
    /// A plane that is not square to the axis.
    Oblique,
    /// Neither a cylinder nor a plane.
    Kind,
    /// Its land or shoulder covers this share of the whole ring only.
    Partial(f64),
}

/// The section of a turned part about an axis.
#[derive(Clone, Debug, PartialEq)]
pub struct HalfSection {
    /// The axis.
    pub axis: Axis,
    /// The cylinders.
    pub lands: Vec<Land>,
    /// The planes.
    pub shoulders: Vec<Shoulder>,
    /// The closed outline, each point's radius (x) and place along the axis (y), once round with
    /// the material on its left.
    pub outline: Vec<Vec2>,
    /// What each edge of the outline is, from its point to the next.
    pub edges: Vec<Edge>,
    /// The faces it does not explain, by index.
    pub unresolved: Vec<(usize, Why)>,
}

/// An edge of the outline: a land or a shoulder by its index, or the stretch along the axis of a
/// part with no bore there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    /// A land.
    Land(usize),
    /// A shoulder.
    Shoulder(usize),
    /// Along the axis.
    Axis,
}

/// Which of two compared sections has a land or shoulder the other lacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Only {
    /// The first section.
    First,
    /// The second section.
    Second,
}

impl HalfSection {
    /// The plane the outline is drawn in, its x away from the axis and its y along it, with the
    /// outline's lowest point at y = 0. Its x runs along world x, or y for an axis along x.
    #[must_use]
    pub fn plane(&self) -> Option<Plane> {
        let d = self.axis.direction;
        let [low, _] = reach(self.outline.iter().map(|p| p.y))?;
        let away = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
        let x = away
            .into_iter()
            .find(|a| a.cross(d).len() > 0.5)
            .and_then(|a| (a - d * a.dot(d)).normalized())?;
        Some(Plane {
            origin: self.axis.origin + d * low,
            x,
            y: d,
        })
    }

    /// The lands and shoulders one of two sections about one axis has and the other does not:
    /// another radius, place, side or reach.
    #[must_use]
    pub fn unmatched(&self, other: &HalfSection, tol: f64) -> Vec<(Only, Edge)> {
        let near =
            |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() <= tol && (a[1] - b[1]).abs() <= tol;
        let land = |a: &Land, b: &Land| {
            a.outward == b.outward && (a.radius - b.radius).abs() <= tol && near(a.span, b.span)
        };
        let shoulder = |a: &Shoulder, b: &Shoulder| {
            a.up == b.up && (a.at - b.at).abs() <= tol && near(a.radii, b.radii)
        };
        let mut out = Vec::new();
        for (side, a, b) in [(Only::First, self, other), (Only::Second, other, self)] {
            let lands = a
                .lands
                .iter()
                .enumerate()
                .filter(|(_, x)| !b.lands.iter().any(|y| land(x, y)));
            out.extend(lands.map(|(k, _)| (side, Edge::Land(k))));
            let shoulders = a
                .shoulders
                .iter()
                .enumerate()
                .filter(|(_, x)| !b.shoulders.iter().any(|y| shoulder(x, y)));
            out.extend(shoulders.map(|(k, _)| (side, Edge::Shoulder(k))));
        }
        out
    }
}

impl HalfSection {
    /// The lands and shoulders that lie elsewhere in `after`, about the same axis: at another
    /// radius or place. One that only ends elsewhere has not moved.
    #[must_use]
    pub fn moved(&self, after: &HalfSection, tol: f64) -> Vec<Edge> {
        let land = |a: &Land| {
            !after.lands.iter().any(|b| {
                a.outward == b.outward
                    && (a.radius - b.radius).abs() <= tol
                    && a.span[0].max(b.span[0]) < a.span[1].min(b.span[1])
            })
        };
        let shoulder = |a: &Shoulder| {
            !after
                .shoulders
                .iter()
                .any(|b| a.up == b.up && (a.at - b.at).abs() <= tol)
        };
        let lands = self.lands.iter().enumerate().filter(|(_, l)| land(l));
        let shoulders = self.shoulders.iter().enumerate();
        lands
            .map(|(k, _)| Edge::Land(k))
            .chain(
                shoulders
                    .filter(|(_, s)| shoulder(s))
                    .map(|(k, _)| Edge::Shoulder(k)),
            )
            .collect()
    }
}

/// Why no section could be made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// No cylinder lies about the axis.
    NoLand,
    /// The lands and shoulders leave the outline open.
    Open,
    /// They bound more than one outline.
    Several,
}

/// No section, with the faces that do not fit one.
#[derive(Clone, Debug, PartialEq)]
pub struct Unclosed {
    /// Why there is none.
    pub why: Refused,
    /// The faces no section about the axis explains, by index.
    pub unresolved: Vec<(usize, Why)>,
}

/// The closed half-section about `axis` that the coaxial cylinders and square planes of `faces`
/// bound, with every face it does not explain.
///
/// # Errors
/// [`Unclosed`] where they bound no single closed outline.
pub fn half_section(faces: &[Face], axis: Axis, tol: &Tolerance) -> Result<HalfSection, Unclosed> {
    let mut lands: Vec<Land> = Vec::new();
    let mut shoulders: Vec<Shoulder> = Vec::new();
    let mut unresolved = Vec::new();
    for (i, f) in faces.iter().enumerate() {
        let seen: Vec<Vec2> = f.rim.iter().map(|p| axis.section_point(*p)).collect();
        match f.shape {
            Shape::Cylinder {
                origin,
                axis: line,
                radius,
                outward,
            } => match reach(seen.iter().map(|p| p.y)) {
                Some(span) if axis.holds(origin, line, tol.length, tol.angle) => {
                    lands.push(Land {
                        radius,
                        span,
                        outward,
                        faces: vec![i],
                        covered: f.area,
                    });
                }
                _ => unresolved.push((i, Why::OffAxis)),
            },
            Shape::Plane { point, normal } => match reach(seen.iter().map(|p| p.x)) {
                Some([least, most]) if normal.cross(axis.direction).len() <= tol.angle => {
                    // One circle bounds a disc.
                    let inner = if least <= tol.length || most - least <= tol.length {
                        0.0
                    } else {
                        least
                    };
                    let up = normal.dot(axis.direction) > 0.0;
                    shoulders.push(Shoulder {
                        at: axis.section_point(point).y,
                        radii: [inner, most],
                        up,
                        faces: vec![i],
                        covered: f.area,
                    });
                }
                _ => unresolved.push((i, Why::Oblique)),
            },
            _ => unresolved.push((i, Why::Kind)),
        }
    }
    let mut lands = joined(
        lands,
        tol.length,
        |l| &mut l.span,
        |a, b| a.outward == b.outward && (a.radius - b.radius).abs() <= tol.length,
    );
    let mut shoulders = joined(
        shoulders,
        tol.length,
        |s| &mut s.radii,
        |a, b| a.up == b.up && (a.at - b.at).abs() <= tol.length,
    );
    if lands.is_empty() {
        return Err(Unclosed {
            why: Refused::NoLand,
            unresolved,
        });
    }
    for l in &mut lands {
        l.covered = share(l.covered, TAU * l.radius * (l.span[1] - l.span[0]));
        partial(&mut unresolved, &l.faces, l.covered, tol.area);
    }
    for s in &mut shoulders {
        // More than the ring between its edges: a disc, with a hole in it that is off the axis.
        if s.covered > PI * (s.radii[1] - s.radii[0]) * (s.radii[1] + s.radii[0]) * (1.0 + tol.area)
        {
            s.radii[0] = 0.0;
        }
        s.covered = share(
            s.covered,
            PI * (s.radii[1] - s.radii[0]) * (s.radii[1] + s.radii[0]),
        );
        partial(&mut unresolved, &s.faces, s.covered, tol.area);
    }
    unresolved.sort_by_key(|u| u.0);
    let (outline, edges) = match outline(&lands, &shoulders, tol.length) {
        Ok(closed) => closed,
        Err(why) => return Err(Unclosed { why, unresolved }),
    };
    Ok(HalfSection {
        axis,
        lands,
        shoulders,
        outline,
        edges,
        unresolved,
    })
}

/// The part of its axis beside the faces that show `candidate`; `None` with no rim to say.
#[must_use]
pub fn stretch(faces: &[Face], candidate: &Suggested) -> Option<[Vec3; 2]> {
    let shown = candidate.cylinders.iter().chain(&candidate.planes);
    let rims = shown
        .filter_map(|&i| faces.get(i))
        .flat_map(|f| f.rim.iter());
    let ends = reach(rims.map(|p| candidate.axis.section_point(*p).y))?;
    Some(ends.map(|along| candidate.axis.origin + candidate.axis.direction * along))
}

/// The least and the most of `values`; `None` for none, or one that is not finite.
pub(crate) fn reach(mut values: impl Iterator<Item = f64>) -> Option<[f64; 2]> {
    let none = [f64::INFINITY, f64::NEG_INFINITY];
    // Stops at the first: the least and the most of a NaN and a number are the number.
    let [lo, hi] = values.try_fold(none, |[lo, hi], v| {
        v.is_finite().then(|| [lo.min(v), hi.max(v)])
    })?;
    (lo.is_finite() && hi.is_finite()).then_some([lo, hi])
}

pub(crate) fn share(area: f64, whole: f64) -> f64 {
    if whole > 0.0 { area / whole } else { 0.0 }
}

fn partial(unresolved: &mut Vec<(usize, Why)>, faces: &[usize], covered: f64, slack: f64) {
    let whole = (covered - 1.0).abs() <= slack;
    if !whole {
        unresolved.extend(faces.iter().map(|&i| (i, Why::Partial(covered))));
    }
}

/// Lands or shoulders of one surface whose spans meet, as one. `covered` is an area here.
trait Ring {
    /// Where it starts: along the axis for a land, from it for a shoulder.
    fn start(&self) -> f64;
    fn take(&mut self, other: Self);
}

impl Ring for Land {
    fn start(&self) -> f64 {
        self.span[0]
    }

    fn take(&mut self, other: Self) {
        self.faces.extend(other.faces);
        self.covered += other.covered;
    }
}

impl Ring for Shoulder {
    fn start(&self) -> f64 {
        self.radii[0]
    }

    fn take(&mut self, other: Self) {
        self.faces.extend(other.faces);
        self.covered += other.covered;
    }
}

fn joined<T: Ring>(
    mut from: Vec<T>,
    tol: f64,
    span: impl Fn(&mut T) -> &mut [f64; 2],
    one: impl Fn(&T, &T) -> bool,
) -> Vec<T> {
    from.sort_by(|a, b| a.start().total_cmp(&b.start()));
    let mut out: Vec<T> = Vec::new();
    for mut next in from {
        let [lo, hi] = *span(&mut next);
        let mut met = None;
        for (k, had) in out.iter_mut().enumerate() {
            let [a, b] = *span(had);
            if one(had, &next) && lo <= b + tol && hi >= a - tol {
                met = Some(k);
            }
        }
        match met.and_then(|k| out.get_mut(k)) {
            Some(had) => {
                let s = span(had);
                *s = [s[0].min(lo), s[1].max(hi)];
                had.take(next);
            }
            None => out.push(next),
        }
    }
    out
}

/// The outline the lands and shoulders bound, walked from one to the next that starts where it ends.
fn outline(
    lands: &[Land],
    shoulders: &[Shoulder],
    tol: f64,
) -> Result<(Vec<Vec2>, Vec<Edge>), Refused> {
    // Each runs with the material on its left: a shaft's land up, a bore's down; a shoulder facing
    // up from the outside in, one facing down from the inside out.
    let mut runs: Vec<([Vec2; 2], Edge)> = Vec::new();
    for (k, l) in lands.iter().enumerate() {
        let [lo, hi] = l.span.map(|y| Vec2::new(l.radius, y));
        runs.push((if l.outward { [lo, hi] } else { [hi, lo] }, Edge::Land(k)));
    }
    for (k, s) in shoulders.iter().enumerate() {
        let [inner, outer] = s.radii.map(|x| Vec2::new(x, s.at));
        runs.push((
            if s.up { [outer, inner] } else { [inner, outer] },
            Edge::Shoulder(k),
        ));
    }
    // A part with no bore through an end closes along the axis, from the disc on top to the one below.
    let on_axis = |p: Vec2| (p.x == 0.0).then_some(p);
    let tops: Vec<Vec2> = runs.iter().filter_map(|r| on_axis(r.0[1])).collect();
    let bottoms: Vec<Vec2> = runs.iter().filter_map(|r| on_axis(r.0[0])).collect();
    match (tops.as_slice(), bottoms.as_slice()) {
        ([], []) => {}
        ([top], [bottom]) if top.y > bottom.y => runs.push(([*top, *bottom], Edge::Axis)),
        _ => return Err(Refused::Open),
    }
    let near = |a: Vec2, b: Vec2| (a.x - b.x).abs() <= tol && (a.y - b.y).abs() <= tol;
    let Some((mut run, edge)) = runs.pop() else {
        return Err(Refused::Open);
    };
    let first = run[0];
    let mut points = vec![run[0]];
    let mut edges = vec![edge];
    while !near(run[1], first) {
        let next: Vec<usize> = (0..runs.len())
            .filter(|&i| runs.get(i).is_some_and(|r| near(r.0[0], run[1])))
            .collect();
        let [k] = next.as_slice() else {
            return Err(Refused::Open);
        };
        let (to, edge) = runs.swap_remove(*k);
        edges.push(edge);
        points.push(corner(to[0], run));
        run = to;
    }
    // The first corner lies on the run that closed the outline too.
    if let Some(p) = points.first_mut() {
        *p = corner(*p, run);
    }
    if runs.is_empty() {
        Ok((points, edges))
    } else {
        Err(Refused::Several)
    }
}

/// The corner at the start `p` of a run where `before` ends: each run gives the coordinate it holds
/// still, a land its radius and a shoulder its place, so both stay as measured.
fn corner(p: Vec2, before: [Vec2; 2]) -> Vec2 {
    if before[0].x == before[1].x {
        Vec2::new(before[0].x, p.y)
    } else {
        Vec2::new(p.x, before[0].y)
    }
}

/// What a dimension of the section gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// A land's diameter.
    Diameter,
    /// A shoulder's distance from the lowest one.
    Position,
    /// The distance of the farthest shoulder from the lowest one.
    Length,
}

/// A dimension that holds one edge of the outline, from the axis or from the lowest shoulder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Dimension {
    /// What it gives.
    pub size: Size,
    /// The edge it holds.
    pub edge: Edge,
    /// Its value on the part.
    pub measured: f64,
}

impl HalfSection {
    /// The outline in [`HalfSection::plane`].
    #[must_use]
    pub fn drawn(&self) -> Vec<Vec2> {
        let low = reach(self.outline.iter().map(|p| p.y)).map_or(0.0, |r| r[0]);
        self.outline
            .iter()
            .map(|p| Vec2::new(p.x, p.y - low))
            .collect()
    }

    /// One dimension for each land and shoulder in the outline's order, those within `tol` of the
    /// lowest shoulder left out: they lie on it. No two depend on each other.
    #[must_use]
    pub fn dimensions(&self, tol: f64) -> Vec<Dimension> {
        let Some([low, high]) = reach(self.outline.iter().map(|p| p.y)) else {
            return Vec::new();
        };
        let of = |edge: &Edge| match *edge {
            Edge::Land(k) => self.lands.get(k).map(|l| (Size::Diameter, 2.0 * l.radius)),
            Edge::Shoulder(k) => self
                .shoulders
                .get(k)
                .map(|s| {
                    (
                        if s.at >= high - tol {
                            Size::Length
                        } else {
                            Size::Position
                        },
                        s.at - low,
                    )
                })
                .filter(|(_, at)| *at > tol),
            Edge::Axis => None,
        };
        self.edges
            .iter()
            .filter_map(|e| {
                of(e).map(|(size, measured)| Dimension {
                    size,
                    edge: *e,
                    measured,
                })
            })
            .collect()
    }

    /// How far a point of the half-plane (radius, place along the axis) is from the outline.
    #[must_use]
    pub fn off(&self, p: Vec2) -> f64 {
        let next = self.outline.iter().cycle().skip(1);
        let sides = self
            .outline
            .iter()
            .zip(next)
            .zip(&self.edges)
            .filter(|(_, e)| **e != Edge::Axis);
        sides
            .map(|((a, b), _)| to_segment(p, *a, *b))
            .fold(f64::INFINITY, f64::min)
    }
}

pub(crate) fn to_segment(p: Vec2, a: Vec2, b: Vec2) -> f64 {
    let (d, v) = (b - a, p - a);
    let long = d.x * d.x + d.y * d.y;
    let t = if long > 0.0 {
        ((v.x * d.x + v.y * d.y) / long).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let e = v - d * t;
    (e.x * e.x + e.y * e.y).sqrt()
}

/// The roundest value within `tol` of `measured`: a whole number, else a multiple of 0.5, 0.1, 0.05
/// or 0.01, else `measured`.
#[must_use]
pub fn nominal(measured: f64, tol: f64) -> f64 {
    // Per unit, so that 0.1's multiples are divided out, not summed.
    let steps = [1.0, 2.0, 10.0, 20.0, 100.0].map(|per| (measured * per).round() / per);
    steps
        .into_iter()
        .find(|v| (v - measured).abs() <= tol && *v > 0.0)
        .unwrap_or(measured)
}

/// What a mesh's corners show of one land.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Support {
    /// The land, by its index.
    pub land: usize,
    /// How many directions from the axis have a corner.
    pub directions: usize,
    /// The widest angle between two neighbouring ones, radians.
    pub gap: f64,
    /// How far the corners' distances from the axis are from the radius: the root mean square and
    /// the most.
    pub rms: f64,
    /// The largest distance.
    pub most: f64,
}

impl Support {
    /// Whether it goes all the way round: no angle wider than 30 degrees without a corner. An arc
    /// no wider than that still has corners of its own.
    #[must_use]
    pub fn enough(&self) -> bool {
        self.directions > 0 && self.gap <= PI / 6.0 + 1e-6
    }

    /// How far inside a circle of `radius` the middle of a flat facet over the widest gap lies.
    #[must_use]
    pub fn sag(&self, radius: f64) -> f64 {
        radius * (1.0 - (self.gap.min(PI) / 2.0).det_cos())
    }
}

/// What the corners of a mesh show of each land: those within `tol` of its radius, between its ends.
#[must_use]
pub fn support(section: &HalfSection, corners: &[Vec3], tol: f64) -> Vec<Support> {
    let Some(frame) = section.plane() else {
        return Vec::new();
    };
    let across = frame.y.cross(frame.x);
    let seen: Vec<(Vec2, f64)> = corners
        .iter()
        .map(|p| {
            let v = *p - frame.origin;
            (
                section.axis.section_point(*p),
                v.dot(across).det_atan2(v.dot(frame.x)),
            )
        })
        .collect();
    let of = |(land, l): (usize, &Land)| {
        let on = seen.iter().filter(|(p, _)| {
            (p.x - l.radius).abs() <= tol && p.y >= l.span[0] - tol && p.y <= l.span[1] + tol
        });
        let (mut angles, mut squares, mut most) = (Vec::new(), 0.0, 0.0_f64);
        for (p, angle) in on {
            angles.push(*angle);
            squares += (p.x - l.radius) * (p.x - l.radius);
            most = most.max((p.x - l.radius).abs());
        }
        let rms = if angles.is_empty() {
            0.0
        } else {
            (squares / angles.len() as f64).sqrt()
        };
        angles.sort_by(f64::total_cmp);
        // Corners over each other are one direction.
        angles.dedup_by(|b, a| (*b - *a) * l.radius <= tol.min(1e-4 * l.radius));
        let round = angles.first().map(|a| a + TAU);
        let gap = angles
            .iter()
            .zip(angles.iter().skip(1).copied().chain(round))
            .map(|(a, b)| b - a)
            .fold(0.0, f64::max);
        Support {
            land,
            directions: angles.len(),
            gap: if angles.is_empty() { TAU } else { gap },
            rms,
            most,
        }
    };
    section.lands.iter().enumerate().map(of).collect()
}

/// A mesh cut by one half-plane through the axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    /// Its angle about the axis from the section plane, radians.
    pub angle: f64,
    /// How far the cut runs from the outline, at most; infinite for no cut.
    pub off: f64,
    /// Its length as a share of the outline's.
    pub covered: f64,
}

/// A mesh's own triangles: its corners, and three of them for each.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Triangles {
    /// Where the corners are.
    pub corners: Vec<Vec3>,
    /// Each triangle's corners, by index.
    pub sides: Vec<[u32; 3]>,
}

impl Triangles {
    /// How many there are.
    #[must_use]
    pub fn count(&self) -> usize {
        self.sides.len()
    }

    /// The corners, and each triangle's three of them.
    #[must_use]
    pub fn parts(&self) -> (&[Vec3], &[[u32; 3]]) {
        (&self.corners, &self.sides)
    }
}

/// `count` half-planes evenly about the axis, each with the mesh's cut against the outline.
#[must_use]
pub fn angular_cuts(section: &HalfSection, mesh: &Triangles, count: usize) -> Vec<Cut> {
    let (corners, triangles) = mesh.parts();
    let Some(frame) = section.plane() else {
        return Vec::new();
    };
    let across = frame.y.cross(frame.x);
    let next = section.outline.iter().cycle().skip(1);
    let sides = section
        .outline
        .iter()
        .zip(next)
        .zip(&section.edges)
        .filter(|(_, e)| **e != Edge::Axis);
    let whole: f64 = sides.map(|((a, b), _)| to_segment(*a, *b, *b)).sum();
    // Between the corners of an evenly divided round, as half a step from the first.
    let angle = |i: usize| TAU * (i as f64 + 0.5) / count as f64;
    let cut = |angle: f64| {
        let out = frame.x * angle.det_cos() + across * angle.det_sin();
        let side = frame.y.cross(out);
        let (mut off, mut long) = (f64::NEG_INFINITY, 0.0);
        for t in triangles {
            let Some([a, b, c]) = corner_points(corners, *t) else {
                continue;
            };
            let height = |p: Vec3| (p - frame.origin).dot(side);
            let crossing = |p: Vec3, q: Vec3| {
                let (h, k) = (height(p), height(q));
                ((h < 0.0) != (k < 0.0)).then(|| p + (q - p) * (h / (h - k)))
            };
            let mut ends = [crossing(a, b), crossing(b, c), crossing(c, a)]
                .into_iter()
                .flatten();
            let (Some(p), Some(q)) = (ends.next(), ends.next()) else {
                continue;
            };
            let (r, s) = ((p - frame.origin).dot(out), (q - frame.origin).dot(out));
            if r.max(s) <= 0.0 {
                continue;
            }
            // Kept to this side of the axis.
            let kept = |p: Vec3, r: f64, q: Vec3, s: f64| {
                if r < 0.0 {
                    p + (q - p) * (r / (r - s))
                } else {
                    p
                }
            };
            let [p, q] =
                [kept(p, r, q, s), kept(q, s, p, r)].map(|p| section.axis.section_point(p));
            let middle = Vec2::new(0.5 * (p.x + q.x), 0.5 * (p.y + q.y));
            off = [p, middle, q]
                .into_iter()
                .map(|p| section.off(p))
                .fold(off, f64::max);
            long += to_segment(p, q, q);
        }
        Cut {
            angle,
            off: if long > 0.0 { off } else { f64::INFINITY },
            covered: share(long, whole),
        }
    };
    (0..count).map(|i| cut(angle(i))).collect()
}

pub(crate) fn corner_points(corners: &[Vec3], t: [u32; 3]) -> Option<[Vec3; 3]> {
    let at = |i: u32| {
        usize::try_from(i)
            .ok()
            .and_then(|i| corners.get(i))
            .copied()
    };
    Some([at(t[0])?, at(t[1])?, at(t[2])?])
}

/// Whether each of `points` lies on a cylinder or square face of `candidate`: the faces picked to
/// say which axis is meant. `sag` is how far inside a round a point may be, as a share of its
/// radius: a point picked on a mesh's flat facet.
#[must_use]
pub fn holds_points(
    faces: &[Face],
    candidate: &Suggested,
    points: &[Vec3],
    tol: f64,
    sag: f64,
) -> bool {
    let on = |p: Vec3, f: &Face| match f.shape {
        Shape::Cylinder { radius, .. } => {
            let at = candidate.axis.section_point(p);
            let ends = reach(f.rim.iter().map(|q| candidate.axis.section_point(*q).y));
            at.x <= radius + tol
                && at.x >= radius * (1.0 - sag) - tol
                && ends.is_some_and(|e| at.y >= e[0] - tol && at.y <= e[1] + tol)
        }
        Shape::Plane { point, normal } => {
            // Not past its outer round: the plane itself runs on.
            let out = reach(f.rim.iter().map(|q| candidate.axis.section_point(*q).x));
            (p - point).dot(normal).abs() <= tol
                && out.is_some_and(|r| candidate.axis.section_point(p).x <= r[1] + tol)
        }
        _ => false,
    };
    let of = || {
        candidate
            .cylinders
            .iter()
            .chain(&candidate.planes)
            .filter_map(|&i| faces.get(i))
    };
    points.iter().all(|p| of().any(|f| on(*p, f)))
}

/// The volume of the outline turned once round its axis: `π ∮ r² dz`, each edge a cone's frustum.
#[must_use]
pub fn turned_volume(outline: &[Vec2]) -> f64 {
    let next = outline.iter().cycle().skip(1);
    let sum: f64 = outline
        .iter()
        .zip(next)
        .map(|(a, b)| (a.x * a.x + a.x * b.x + b.x * b.x) * (b.y - a.y))
        .sum();
    PI / 3.0 * sum
}

#[cfg(test)]
#[path = "turned_tests.rs"]
mod tests;
