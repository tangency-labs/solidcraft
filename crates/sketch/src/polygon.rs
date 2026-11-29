//! Editable polygon settings and the sketch entities that implement them.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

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
    /// The polygon's own geometry relations. Any manually added relations are independent.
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

impl Sketch {
    /// Retire an association whose outline, circles or relations were changed or deleted.
    /// Existing geometry and user relations survive as ordinary sketch entities.
    pub fn prune_polygons(&mut self) {
        if self.polygons.is_empty() {
            return;
        }
        let members = Members::new(self);
        let retired: HashSet<String> = self.polygons.iter().filter(|polygon| !members.contains(polygon)).map(|polygon| polygon.id.clone()).collect();
        if retired.is_empty() {
            return;
        }
        let relations: HashSet<String> =
            self.polygons.iter().filter(|polygon| retired.contains(&polygon.id)).flat_map(|polygon| polygon.constraints.iter().cloned()).collect();
        self.polygons.retain(|polygon| !retired.contains(&polygon.id));
        self.constraints.retain(|constraint| !relations.contains(&constraint.id));
    }

    /// Validate saved references before an editable polygon can own sketch entities.
    pub fn validate_polygons(&self) -> Result<(), SketchError> {
        if self.polygons.is_empty() {
            return Ok(());
        }
        if self.polygons.len() > self.curves.len() / (SketchPolygon::MIN_SIDES + 1) {
            return Err(SketchError::Invalid("too many sketch polygons".into()));
        }
        let members = Members::new(self);
        let mut ids = HashSet::new();
        let mut owned = HashSet::new();
        for polygon in &self.polygons {
            if polygon.id.is_empty()
                || polygon.id.len() > 512
                || !ids.insert(polygon.id.as_str())
                || !(SketchPolygon::MIN_SIDES..=SketchPolygon::MAX_SIDES).contains(&polygon.sides)
                || polygon.curves.len() != polygon.sides
                || !polygon.rotation.is_finite()
                || polygon.constraints.len() != 2 * polygon.sides - 1 + 2 * usize::from(polygon.mode == PolygonMode::Circumscribed)
                || !polygon.geometry_ids().chain(polygon.constraints.iter().map(String::as_str)).all(|id| owned.insert(id))
                || !members.contains(polygon)
            {
                return Err(SketchError::Invalid("invalid sketch polygon".into()));
            }
        }
        let mut seen = HashSet::new();
        if self.non_polygon_ids().any(|id| ids.contains(id) || (owned.contains(id) && !seen.insert(id))) {
            return Err(SketchError::Invalid("duplicate sketch polygon id".into()));
        }
        Ok(())
    }
}
