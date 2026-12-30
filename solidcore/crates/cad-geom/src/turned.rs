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

use crate::vec_geom::Vec3Geom;

/// A line in space, `direction` of length 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Axis {
    pub origin: Vec3,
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
    fn holds(&self, origin: Vec3, direction: Vec3, tol: f64, angle: f64) -> bool {
        self.direction.cross(direction).len() <= angle && self.section_point(origin).x <= tol
    }
}

/// What a face lies on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// `axis` of length 1; `outward` where the part's outward normal points away from the axis.
    Cylinder {
        origin: Vec3,
        axis: Vec3,
        radius: f64,
        outward: bool,
    },
    /// The part's outward `normal`, of length 1.
    Plane {
        point: Vec3,
        normal: Vec3,
    },
    Other,
}

/// A face of the part: what it lies on, its area and points of its edges.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub shape: Shape,
    pub area: f64,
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
    let total: f64 = faces.iter().map(|f| f.area).sum();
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
    for (i, axis) in order {
        match found.iter_mut().find(|s| {
            s.axis
                .holds(axis.origin, axis.direction, tol.length, tol.angle)
        }) {
            Some(s) => s.cylinders.push(i),
            None => found.push(Suggested {
                axis: Axis {
                    direction: upward(axis.direction),
                    ..axis
                },
                cylinders: vec![i],
                planes: Vec::new(),
                share: 0.0,
            }),
        }
    }
    for s in &mut found {
        s.cylinders.sort_unstable();
        s.planes = (0..faces.len())
            .filter(|&i| matches!(faces.get(i).map(|f| f.shape), Some(Shape::Plane { normal, .. }) if normal.cross(s.axis.direction).len() <= tol.angle))
            .collect();
        let on: f64 = s.cylinders.iter().chain(&s.planes).map(|&i| area(i)).sum();
        s.share = if total > 0.0 { on / total } else { 0.0 };
    }
    found.sort_by(|a, b| b.share.total_cmp(&a.share));
    found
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
    pub radius: f64,
    /// Where it starts and ends along the axis.
    pub span: [f64; 2],
    /// Whether the material is inside it (a shaft), not outside it (a bore).
    pub outward: bool,
    pub faces: Vec<usize>,
    /// The share of the whole ring its faces cover.
    pub covered: f64,
}

/// A plane square to the axis between two radii, the inner 0 for a disc.
#[derive(Clone, Debug, PartialEq)]
pub struct Shoulder {
    pub at: f64,
    pub radii: [f64; 2],
    /// Whether the outward normal points along the axis, not against it.
    pub up: bool,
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
    pub axis: Axis,
    pub lands: Vec<Land>,
    pub shoulders: Vec<Shoulder>,
    /// The closed outline, each point's radius (x) and place along the axis (y), once round with
    /// the material on its left.
    pub outline: Vec<Vec2>,
    /// What each edge of the outline is, from its point to the next.
    pub edges: Vec<Edge>,
    pub unresolved: Vec<(usize, Why)>,
}

/// An edge of the outline: a land or a shoulder by its index, or the stretch along the axis of a
/// part with no bore there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Land(usize),
    Shoulder(usize),
    Axis,
}

/// Which of two compared sections has a land or shoulder the other lacks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Only {
    First,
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

/// The closed half-section about `axis` that the coaxial cylinders and square planes of `faces`
/// bound, with every face it does not explain.
///
/// # Errors
/// [`Refused`] where they bound no single closed outline.
pub fn half_section(faces: &[Face], axis: Axis, tol: &Tolerance) -> Result<HalfSection, Refused> {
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
            Shape::Other => unresolved.push((i, Why::Kind)),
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
        return Err(Refused::NoLand);
    }
    for l in &mut lands {
        l.covered = share(l.covered, TAU * l.radius * (l.span[1] - l.span[0]));
        partial(&mut unresolved, &l.faces, l.covered, tol.area);
    }
    for s in &mut shoulders {
        s.covered = share(
            s.covered,
            PI * (s.radii[1] - s.radii[0]) * (s.radii[1] + s.radii[0]),
        );
        partial(&mut unresolved, &s.faces, s.covered, tol.area);
    }
    unresolved.sort_by_key(|u| u.0);
    let (outline, edges) = outline(&lands, &shoulders, tol.length)?;
    Ok(HalfSection {
        axis,
        lands,
        shoulders,
        outline,
        edges,
        unresolved,
    })
}

/// The least and the most of `values`; `None` for none, or one that is not finite.
fn reach(values: impl Iterator<Item = f64>) -> Option<[f64; 2]> {
    let [lo, hi] = values.fold([f64::INFINITY, f64::NEG_INFINITY], |[lo, hi], v| {
        if v.is_nan() {
            [f64::NAN; 2]
        } else {
            [lo.min(v), hi.max(v)]
        }
    });
    (lo.is_finite() && hi.is_finite()).then_some([lo, hi])
}

fn share(area: f64, whole: f64) -> f64 {
    if whole > 0.0 { area / whole } else { 0.0 }
}

fn partial(unresolved: &mut Vec<(usize, Why)>, faces: &[usize], covered: f64, slack: f64) {
    if !((covered - 1.0).abs() <= slack) {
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
    let on_axis = |k: usize| {
        runs.iter()
            .map(|r| r.0[k])
            .filter(|p| p.x == 0.0)
            .collect::<Vec<_>>()
    };
    match (on_axis(1).as_slice(), on_axis(0).as_slice()) {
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
