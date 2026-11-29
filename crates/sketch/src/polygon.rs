//! Editable polygon settings and the sketch entities that implement them.

use std::collections::{HashMap, HashSet};
use std::f64::consts::{PI, TAU};

use serde::{Deserialize, Serialize};
use solidcore_record::Vec2;
use solidcraft_geom::prelude::*;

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
            PolygonMode::Circumscribed => radius / (PI / sides as f64).cos(),
            PolygonMode::Inscribed | PolygonMode::Edge => radius,
        }
    }

    /// The direction from the centre to the first corner: `rotation` points at a corner of an
    /// inscribed or edge polygon and at the middle of the first side of a circumscribed one.
    fn first_corner_angle(sides: usize, mode: PolygonMode, rotation: f64) -> f64 {
        match mode {
            PolygonMode::Circumscribed => rotation + PI / sides as f64,
            PolygonMode::Inscribed | PolygonMode::Edge => rotation,
        }
    }

    /// The corners of a regular polygon round `center` whose support circle has `radius`, in
    /// drawing order (counter-clockwise).
    pub fn corners(center: Vec2, radius: f64, sides: usize, mode: PolygonMode, rotation: f64) -> Vec<Vec2> {
        let first = Self::first_corner_angle(sides, mode, rotation);
        let reach = Self::corner_radius(radius, sides, mode);
        (0..sides).map(|i| center + Vec2::from_angle(first + TAU * i as f64 / sides as f64) * reach).collect()
    }

    /// The support circle (centre and radius) and the rotation of the regular polygon with
    /// `sides` sides one of which runs from `a` to `b`, the polygon on its left. `None`: the
    /// points are less than 1e-9 apart.
    pub fn from_edge(a: Vec2, b: Vec2, sides: usize) -> Option<(Vec2, f64, f64)> {
        let length = a.dist(b);
        if length < 1e-9 {
            return None;
        }
        let dir = (b - a).normalized()?;
        let half = PI / sides as f64;
        let radius = length / (2.0 * half.sin());
        let center = (a + b) * 0.5 + dir.perp() * (radius * half.cos());
        Some((center, radius, (a - center).angle()))
    }

    /// Whether the outline in `sk` is turned as `rotation` says, within `tolerance`: the first
    /// corner lies in the direction from the support circle's centre that the rotation gives (the
    /// two unit directions at most `tolerance` apart). `None`: the outline or the support circle
    /// is missing, or the first corner is at the centre.
    pub fn turned_as_recorded(&self, sk: &Sketch, tolerance: f64) -> Option<bool> {
        let center = sk.center(sk.curve_index(&self.support_circle)?)?;
        let first = sk.curves.get(sk.curve_index(self.curves.first()?)?)?;
        let CurveKind::Line { a, .. } = first.kind else { return None };
        let toward = (sk.point(a)? - center).normalized()?;
        let expected = Vec2::from_angle(Self::first_corner_angle(self.sides, self.mode, self.rotation));
        Some(toward.dist(expected) <= tolerance)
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
