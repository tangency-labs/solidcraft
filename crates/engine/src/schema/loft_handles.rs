//! Contract and reply types for `solid.loft.handles` and `surface.loft.handles` in
//! `cmd/loft_handles.rs` (#16528): the reply is [`solidcraft_doc::LoftHandles`], described here for
//! its schema.

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// `solid.loft.handles` and `surface.loft.handles`: what the app draws to edit a loft's shape,
/// for an existing loft of the query's kind or for the loft its command would make.
#[derive(Debug, Deserialize, JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct LoftHandlesParams {
    /// An existing loft of the query's kind, by name (instead of `params`).
    #[serde(default)]
    pub feature: Option<String>,
    /// The loft command's own parameters, as its window's preview has them (instead of
    /// `feature`).
    #[serde(default)]
    #[schemars(schema_with = "loft_params_schema")]
    pub params: Option<Value>,
    /// A point of one section: the reply then proposes a new connector through it, where the
    /// loft's skin pairs that point.
    #[serde(default)]
    #[schemars(schema_with = "loft_at_schema")]
    pub at: Option<Value>,
}

fn loft_at_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({
        "description": "A point of one section, for a new connector through it (its points where the loft's skin pairs that point): the section's place from 0, a curve id of its sketch and the fraction of that curve's own parameter.",
        "type": ["object", "null"],
        "properties": {
            "section": {"type": "integer", "minimum": 0, "maximum": 49},
            "curve": {"type": "string", "minLength": 1, "maxLength": 256},
            "fraction": {"type": "number", "minimum": 0, "maximum": 1}
        },
        "required": ["section", "curve", "fraction"],
        "additionalProperties": false
    })
}

fn loft_params_schema(_: &mut SchemaGenerator) -> Schema {
    json_schema!({"description": "The loft command's own parameters, as it takes them.", "type": ["object", "null"]})
}

/// A point of a loft section: where it is, the sketch curve it lies on (`null` where its segment
/// lies on no one curve) and the fraction of that curve's parameter there; at a joint between two
/// curves, the point as the start of the curve that follows, and `before` as the end of the curve
/// before it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LoftHandlePoint {
    /// The point, mm, where the viewport draws it (through the loft's component placement).
    pub at: [f64; 3],
    /// The id of the sketch curve it lies on.
    pub curve: Option<String>,
    /// The fraction of that curve's own parameter in its drawn direction, 0 to 1 (0 with no
    /// curve).
    pub fraction: f64,
    /// At a joint between two curves, the same point on the curve before it in the section's
    /// order; left out elsewhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub before: Option<LoftHandleLabel>,
}

/// A point as a point of one sketch curve.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LoftHandleLabel {
    /// The sketch curve's id.
    pub curve: String,
    /// The fraction of its own parameter in its drawn direction, 0 to 1.
    pub fraction: f64,
}

/// A section's outline as a polyline.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LoftHandleSection {
    /// Its points, each placed on its curve.
    pub outline: Vec<LoftHandlePoint>,
    /// The length along the outline at each of its points, mm, from 0 at the first: a dot's
    /// place along the outline is in these units.
    pub lengths: Vec<f64>,
    /// Whether the outline closes (its last point is its first).
    pub closed: bool,
}

/// A connector the loft shows.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LoftHandleConnector {
    /// Its place in the loft's `connectors`; `null` for a pair of vertices the loft pairs by
    /// itself.
    pub stored: Option<usize>,
    /// Its point on every section, in order.
    pub points: Vec<LoftHandlePoint>,
    /// Each point's place along its section's outline, in the outline's `lengths`.
    pub places: Vec<f64>,
}

/// The arrows at the first or the last section.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LoftHandleEnd {
    /// On the section: the middle of its first curve as the loft takes it.
    pub foot: LoftHandlePoint,
    /// The unit direction the loft without end conditions leaves the section in, into the loft.
    pub leaving: Option<[f64; 3]>,
    /// The length of its derivative across the sections.
    pub speed: Option<f64>,
    /// The section's unit tangent.
    pub tangent: Option<[f64; 3]>,
    /// The section plane's unit normal towards the loft (`null` off a plane).
    pub normal: Option<[f64; 3]>,
    /// The section's unit outward normal in its plane (`null` off a plane).
    pub outward: Option<[f64; 3]>,
    /// The end's angle as stored, degrees (0 when none).
    pub angle: f64,
    /// The end's strength as stored (1 when none).
    pub strength: f64,
    /// Why this end takes no angle; `null` where it takes one.
    pub angle_refused: Option<String>,
    /// Why this end takes no strength; `null` where it takes one.
    pub strength_refused: Option<String>,
    /// The unit direction the strength arrow stands in at angle 0: `leaving`, but at a solid
    /// loft's end above g0 the section plane's normal, or the drafted walls beside the section,
    /// along which the loft leaves there.
    /// Without either, the normal of the section's outline, turned towards the other end.
    pub direction: Option<[f64; 3]>,
    /// The unit direction square to `direction` that a positive angle turns the strength arrow
    /// towards.
    pub side: Option<[f64; 3]>,
}

/// The reply of `solid.loft.handles` and `surface.loft.handles` ([`solidcraft_doc::LoftHandles`]):
/// points and directions where the viewport draws them, through the placement the loft's
/// component is shown at.
#[derive(Debug, Serialize, JsonSchema)]
pub struct LoftHandles {
    /// Each section's outline, in order.
    pub sections: Vec<LoftHandleSection>,
    /// Every connector the loft shows.
    pub connectors: Vec<LoftHandleConnector>,
    /// The first section's arrows, then the last's.
    pub ends: Vec<LoftHandleEnd>,
    /// A new connector through the point `at` asked for: its point on every section where the
    /// loft's skin pairs that point.
    pub proposed: Option<LoftHandleConnector>,
    /// Why connectors are missing, if any are.
    pub problems: Vec<String>,
}

impl From<solidcraft_doc::LoftHandlePoint> for LoftHandlePoint {
    fn from(p: solidcraft_doc::LoftHandlePoint) -> Self {
        let solidcraft_doc::LoftHandlePoint { at, curve, fraction, before } = p;
        let before = before.map(|b| {
            let solidcraft_doc::LoftHandleLabel { curve, fraction } = b;
            LoftHandleLabel { curve, fraction }
        });
        LoftHandlePoint { at, curve, fraction, before }
    }
}

impl From<solidcraft_doc::LoftHandles> for LoftHandles {
    fn from(h: solidcraft_doc::LoftHandles) -> Self {
        let solidcraft_doc::LoftHandles { sections, connectors, ends, proposed, problems } = h;
        let connector = |c: solidcraft_doc::LoftHandleConnector| LoftHandleConnector {
            stored: c.stored,
            points: c.points.into_iter().map(Into::into).collect(),
            places: c.places,
        };
        let section = |s: solidcraft_doc::LoftHandleSection| LoftHandleSection {
            outline: s.outline.into_iter().map(Into::into).collect(),
            lengths: s.lengths,
            closed: s.closed,
        };
        LoftHandles {
            sections: sections.into_iter().map(section).collect(),
            connectors: connectors.into_iter().map(connector).collect(),
            ends: ends
                .into_iter()
                .map(|e| {
                    let solidcraft_doc::LoftHandleEnd {
                        foot,
                        leaving,
                        speed,
                        tangent,
                        normal,
                        outward,
                        angle,
                        strength,
                        angle_refused,
                        strength_refused,
                        direction,
                        side,
                    } = e;
                    LoftHandleEnd {
                        foot: foot.into(),
                        leaving,
                        speed,
                        tangent,
                        normal,
                        outward,
                        angle,
                        strength,
                        angle_refused,
                        strength_refused,
                        direction,
                        side,
                    }
                })
                .collect(),
            proposed: proposed.map(connector),
            problems,
        }
    }
}
