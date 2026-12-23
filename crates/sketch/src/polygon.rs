//! Editable polygon settings and the sketch entities that implement them.

use std::collections::{HashMap, HashSet};
use std::f64::consts::{FRAC_PI_2, PI, TAU};

use cad_geom::det::DetMath;
use serde::{Deserialize, Serialize};
use solidcraft_geom::prelude::*;
use solidcraft_kernel::api::Vec2;
use solidcraft_kernel::planar;

use crate::{Constraint, ConstraintKind, Curve, CurveKind, Sketch, SketchError};

/// The three placement modes of a regular polygon.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PolygonMode {
    Inscribed,
    Circumscribed,
    Edge,
}

/// An editable polygon. The support circle owns the centre point and the driving size.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SketchPolygon {
    pub id: String,
    pub sides: usize,
    pub mode: PolygonMode,
    /// Radians from the sketch x axis to a vertex (inscribed and edge) or side midpoint (circumscribed).
    pub rotation: f64,
    pub support_circle: String,
    /// Outline ids, in drawing order.
    pub curves: Vec<String>,
    /// The construction circle through the corners of a circumscribed polygon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub corner_circle: Option<String>,
    /// The polygon's own geometry relations. Relations a person adds are not listed: they are
    /// ordinary constraints on the polygon's lines and points.
    pub constraints: Vec<String>,
}

impl SketchPolygon {
    pub const MIN_SIDES: usize = 3;
    pub const MAX_SIDES: usize = 200;

    fn geometry_ids(&self) -> impl Iterator<Item = &str> {
        self.curves.iter().map(String::as_str).chain([self.support_circle.as_str()]).chain(self.corner_circle.as_deref())
    }
}

struct Members<'a> {
    curves: HashMap<&'a str, (usize, &'a Curve)>,
    constraints: HashMap<&'a str, &'a Constraint>,
}

impl<'a> Members<'a> {
    fn new(sketch: &'a Sketch) -> Self {
        Self {
            curves: sketch.curves.iter().enumerate().map(|(i, curve)| (curve.id.as_str(), (i, curve))).collect(),
            constraints: sketch.constraints.iter().map(|constraint| (constraint.id.as_str(), constraint)).collect(),
        }
    }

    fn circle(&self, id: &str) -> Option<usize> {
        let (index, curve) = self.curves.get(id)?;
        (curve.construction && matches!(curve.kind, CurveKind::Circle { .. })).then_some(*index)
    }

    fn expected_relations(&self, polygon: &SketchPolygon) -> Option<Vec<ConstraintKind>> {
        let support = self.circle(&polygon.support_circle)?;
        let helper = polygon.corner_circle.as_ref().map(|id| self.circle(id));
        let on_circle = match (polygon.mode, helper) {
            (PolygonMode::Circumscribed, Some(Some(helper))) => helper,
            (PolygonMode::Inscribed | PolygonMode::Edge, None) => support,
            _ => return None,
        };
        let outline: Vec<_> = polygon
            .curves
            .iter()
            .map(|id| {
                let (index, curve) = self.curves.get(id.as_str())?;
                match curve.kind {
                    CurveKind::Line { a, b } => Some((*index, a, b)),
                    _ => None,
                }
            })
            .collect::<Option<_>>()?;
        if outline.iter().zip(outline.iter().cycle().skip(1)).any(|(&(_, _, b), &(_, a, _))| b != a) {
            return None;
        }
        let mut expected = Vec::new();
        for pair in outline.windows(2) {
            if let [(a, ..), (b, ..)] = pair {
                expected.push(ConstraintKind::Equal { a: *a, b: *b });
            }
        }
        if on_circle != support {
            expected.push(ConstraintKind::Concentric { a: support, b: on_circle });
        }
        expected.extend(outline.iter().map(|&(_, p, _)| ConstraintKind::PointOnCurve { p, c: on_circle }));
        if on_circle != support {
            let &(first, ..) = outline.first()?;
            expected.push(ConstraintKind::Tangent { a: first, b: support });
        }
        Some(expected)
    }

    fn contains(&self, polygon: &SketchPolygon) -> bool {
        let Some(expected) = self.expected_relations(polygon) else { return false };
        polygon.constraints.len() == expected.len()
            && polygon.constraints.iter().zip(expected).all(|(id, kind)| {
                self.constraints
                    .get(id.as_str())
                    .is_some_and(|constraint| !constraint.driven && constraint.param.is_none() && constraint.kind == kind)
            })
    }
}

impl SketchPolygon {
    /// The radius from the centre to the corners of a polygon whose support circle has `radius`:
    /// the support circle passes through the corners of an inscribed or edge polygon and touches
    /// the sides of a circumscribed one.
    pub fn corner_radius(radius: f64, sides: usize, mode: PolygonMode) -> f64 {
        match mode {
            PolygonMode::Circumscribed => radius / (PI / sides as f64).det_cos(),
            PolygonMode::Inscribed | PolygonMode::Edge => radius,
        }
    }

    /// `rotation` (radians) as the polygon keeps it: a rotation of less than a whole turn either
    /// way as it is, a larger one reduced exactly to `[0, TAU)`. Past a turn the spacing of the
    /// corners, `TAU / sides`, is lost in the rounding of `rotation + TAU * i / sides` (from 1e17
    /// every corner gets the same angle), so the corners are worked out from the reduced angle.
    pub fn wrapped_rotation(rotation: f64) -> f64 {
        if rotation.abs() < TAU { rotation } else { rotation.rem_euclid(TAU) }
    }

    /// [`SketchPolygon::wrapped_rotation`] for an angle in degrees, reduced exactly by 360 before
    /// it is turned into radians.
    pub fn wrapped_rotation_degrees(degrees: f64) -> f64 {
        if degrees.abs() < 360.0 { degrees.to_radians() } else { degrees.rem_euclid(360.0).to_radians() }
    }

    /// The direction from the centre to the first corner: `rotation` points at a corner of an
    /// inscribed or edge polygon and at the middle of the first side of a circumscribed one.
    fn first_corner_angle(sides: usize, mode: PolygonMode, rotation: f64) -> f64 {
        let rotation = Self::wrapped_rotation(rotation);
        match mode {
            PolygonMode::Circumscribed => rotation + PI / sides as f64,
            PolygonMode::Inscribed | PolygonMode::Edge => rotation,
        }
    }

    /// The directions from the centre to the corners, in drawing order (counter-clockwise).
    fn corner_directions(sides: usize, mode: PolygonMode, rotation: f64) -> impl Iterator<Item = Vec2> {
        let first = Self::first_corner_angle(sides, mode, rotation);
        (0..sides).map(move |i| Vec2::from_angle(first + TAU * i as f64 / sides as f64))
    }

    /// The corners of a regular polygon round `center` whose support circle has `radius`, in
    /// drawing order (counter-clockwise).
    pub fn corners(center: Vec2, radius: f64, sides: usize, mode: PolygonMode, rotation: f64) -> Vec<Vec2> {
        let reach = Self::corner_radius(radius, sides, mode);
        Self::corner_directions(sides, mode, rotation).map(|toward| center + toward * reach).collect()
    }

    /// Where a polygon placed from a first click at `first` toward `pointer` is drawn. With a
    /// typed `rotation` (radians) the polygon keeps the size the pointer gives and turns as
    /// typed; without one it turns toward the pointer. An inscribed or circumscribed polygon is
    /// centred on `first`, its support circle through `pointer`; an edge polygon's first side
    /// runs from `first`, as long as the pointer is far.
    pub fn placement(mode: PolygonMode, first: Vec2, pointer: Vec2, sides: usize, rotation: Option<f64>) -> PolygonPlacement {
        let size = first.dist(pointer);
        match mode {
            PolygonMode::Inscribed | PolygonMode::Circumscribed => {
                let rotation = rotation.map_or_else(|| (pointer - first).angle(), Self::wrapped_rotation);
                PolygonPlacement::Around { center: first, radius: size, rotation }
            }
            PolygonMode::Edge => {
                let end = match rotation {
                    Some(rotation) => first + Vec2::from_angle(Self::edge_direction(rotation, sides)) * size,
                    None => pointer,
                };
                PolygonPlacement::Edge { start: first, end }
            }
        }
    }

    /// The direction of the first side of an edge polygon whose first corner is at `rotation`
    /// from its centre: the inverse of [`SketchPolygon::from_edge`]. The side runs
    /// counter-clockwise, a right angle plus half the angle between corners past the radius.
    fn edge_direction(rotation: f64, sides: usize) -> f64 {
        Self::wrapped_rotation(rotation) + FRAC_PI_2 + PI / sides.max(1) as f64
    }
}

/// A polygon placement (see [`SketchPolygon::placement`]): what the polygon command takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PolygonPlacement {
    /// Centred on `center`, its support circle of `radius`, turned by `rotation` radians.
    Around { center: Vec2, radius: f64, rotation: f64 },
    /// The first side, from `start` to `end`.
    Edge { start: Vec2, end: Vec2 },
}

impl PolygonPlacement {
    /// The point the placement is drawn to: a point of the support circle at the rotation, or
    /// the end of the first side.
    pub fn end(&self) -> Vec2 {
        match *self {
            PolygonPlacement::Around { center, radius, rotation } => center + Vec2::from_angle(rotation) * radius,
            PolygonPlacement::Edge { end, .. } => end,
        }
    }
}

impl SketchPolygon {
    /// The support circle (centre and radius) and the rotation of the regular polygon with
    /// `sides` sides one of which runs from `a` to `b`, the polygon on its left. `None`: the
    /// points are less than 1e-9 apart.
    pub fn from_edge(a: Vec2, b: Vec2, sides: usize) -> Option<(Vec2, f64, f64)> {
        let (center, radius, angle) = planar::regular_polygon_on_edge(a.into(), b.into(), sides)?;
        Some((center.into(), radius, angle))
    }

    /// The rotation the outline in `sk` is drawn at, which a drag or a solve can leave apart
    /// from the saved `rotation`: the saved one while the corners agree with it, else the one
    /// the first corner gives (also the saved one if the outline cannot be read).
    pub fn current_rotation(&self, sk: &Sketch) -> f64 {
        let drawn = || {
            let center = sk.center(sk.curve_index(&self.support_circle)?)?;
            let CurveKind::Line { a, .. } = sk.curves.get(sk.curve_index(self.curves.first()?)?)?.kind else { return None };
            let toward = sk.point(a)? - center;
            (toward.len() > 0.0).then(|| toward.angle() - Self::first_corner_angle(self.sides, self.mode, 0.0))
        };
        match self.turned_as_recorded(sk, 1e-9) {
            Some(false) => drawn().unwrap_or(self.rotation),
            _ => self.rotation,
        }
    }

    /// Whether the outline in `sk` is turned as `rotation` says, within `tolerance`: every corner
    /// lies in the direction from the support circle's centre that the rotation gives it (the
    /// two unit directions at most `tolerance` apart), so corners that fell together fail too.
    /// `None`: the outline or the support circle is missing, or a corner is at the centre.
    pub fn turned_as_recorded(&self, sk: &Sketch, tolerance: f64) -> Option<bool> {
        let center = sk.center(sk.curve_index(&self.support_circle)?)?;
        if self.curves.len() != self.sides {
            return None;
        }
        let mut turned = true;
        for (id, expected) in self.curves.iter().zip(Self::corner_directions(self.sides, self.mode, self.rotation)) {
            let side = sk.curves.get(sk.curve_index(id)?)?;
            let CurveKind::Line { a, .. } = side.kind else { return None };
            turned &= planar::faces_direction(center.into(), sk.point(a)?.into(), expected.into(), tolerance)?;
        }
        Some(turned)
    }
}

impl Sketch {
    /// Retire every association that no longer matches the sketch: one whose outline, circles or
    /// relations were changed or deleted, or a record that is not well formed (an older build
    /// keeps the record without reading it, while it edits what the record names). Only the
    /// association goes: its geometry and relations stay as ordinary sketch entities. Returns
    /// the retired polygons' ids.
    pub fn prune_polygons(&mut self) -> Vec<String> {
        let stale = self.stale_polygons();
        if stale.is_empty() {
            return Vec::new();
        }
        let mut retired = Vec::new();
        let mut index = 0;
        self.polygons.retain(|polygon| {
            let keep = !stale.contains(&index);
            index += 1;
            if !keep {
                retired.push(polygon.id.clone());
            }
            keep
        });
        retired
    }

    /// Every association matches the sketch: [`Sketch::prune_polygons`] would retire none.
    pub fn validate_polygons(&self) -> Result<(), SketchError> {
        if self.stale_polygons().is_empty() { Ok(()) } else { Err(SketchError::Invalid("invalid sketch polygon".into())) }
    }

    /// The indices of the polygons that do not match the sketch. A record sharing its id, or a
    /// member, with one before it is stale too.
    fn stale_polygons(&self) -> HashSet<usize> {
        let mut stale = HashSet::new();
        if self.polygons.is_empty() {
            return stale;
        }
        let members = Members::new(self);
        let others: HashSet<&str> = self.non_polygon_ids().collect();
        let mut ids = HashSet::new();
        let mut owned = HashSet::new();
        for (index, polygon) in self.polygons.iter().enumerate() {
            let formed = !polygon.id.is_empty()
                && polygon.id.len() <= 512
                && !others.contains(polygon.id.as_str())
                && !ids.contains(polygon.id.as_str())
                && (SketchPolygon::MIN_SIDES..=SketchPolygon::MAX_SIDES).contains(&polygon.sides)
                && polygon.curves.len() == polygon.sides
                && polygon.rotation.is_finite()
                && polygon.constraints.len() == 2 * polygon.sides - 1 + 2 * usize::from(polygon.mode == PolygonMode::Circumscribed);
            let mut mine = HashSet::new();
            if formed
                && polygon.geometry_ids().chain(polygon.constraints.iter().map(String::as_str)).all(|id| !owned.contains(id) && mine.insert(id))
                && members.contains(polygon)
            {
                ids.insert(polygon.id.as_str());
                owned.extend(mine);
            } else {
                stale.insert(index);
            }
        }
        stale
    }
}
