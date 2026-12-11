//! Manufacturing data of a design: the tool library and the setups with their operations.
//! Toolpaths are not stored; they are worked out from this and the evaluated model, so they
//! follow parameter changes.

use cad_values::Vec3;
use serde::{Deserialize, Serialize};
use solidcraft_cam::{Side, Tool};

use crate::Expr;
use crate::ProfileSel;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Manufacture {
    /// The tool library, by tool number.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<Tool>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub setups: Vec<Setup>,
}

impl Manufacture {
    pub fn is_empty(&self) -> bool {
        self.tools.is_empty() && self.setups.is_empty()
    }
    pub fn tool(&self, number: u32) -> Option<&Tool> {
        self.tools.iter().find(|t| t.number == number)
    }
}

/// One clamping of the part: which way the tool points, where the work origin is, the stock
/// the part is cut from, and what is cut in order.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Setup {
    pub id: u64,
    pub name: String,
    /// The tool axis: the setup's +Z as a direction in the world (the tool points along −Z).
    #[serde(default = "world_up")]
    pub axis: Vec3,
    pub origin: SetupOrigin,
    #[serde(default)]
    pub stock: StockDef,
    /// The built-in post processor programs are written with.
    pub post: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub operations: Vec<CamOperation>,
}

fn world_up() -> Vec3 {
    Vec3::new(0.0, 0.0, 1.0)
}

/// Where a setup's work origin is.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SetupOrigin {
    /// A fixed point in the world.
    Point { at: Vec3 },
    /// A point of the box around the stock or the part, in the setup's own axes: a corner, the
    /// middle of an edge or a face, or the centre. It follows the design.
    Box { of: BoxOf, x: Anchor, y: Anchor, z: Anchor },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoxOf {
    Stock,
    Part,
}

/// Where along one axis of a box.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    Min,
    Center,
    Max,
}

/// The stock: the box around the bodies (in the setup's axes) grown by these offsets (length expressions).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StockDef {
    /// Added on each of the four sides.
    pub side: String,
    /// Added above the part (towards the tool).
    pub top: String,
    /// Added below the part.
    pub bottom: String,
}

impl Default for StockDef {
    fn default() -> Self {
        StockDef { side: "0 mm".into(), top: "0 mm".into(), bottom: "0 mm".into() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CamOperation {
    pub id: u64,
    pub name: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    /// Tool number in the library.
    pub tool: u32,
    pub spindle_rpm: f64,
    #[serde(default)]
    pub coolant: bool,
    /// Feed rates (mm/min).
    pub cut_feed: f64,
    pub plunge_feed: f64,
    /// Heights in the setup's Z, as length expressions. One left out follows the geometry:
    /// the sketch plane or picked face, and the picked face's body (see the engine's `cam`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clearance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retract: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub top: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bottom: Option<String>,
    /// Depth per pass, as a length expression.
    pub stepdown: String,
    /// Where to cut.
    pub geometry: CamGeometry,
    pub kind: CamOperationKind,
}

/// What an operation's regions come from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CamGeometry {
    /// Profiles of a sketch.
    Sketch { sketch: u64, profiles: ProfileSel },
    /// The outlines of planar body faces (their inner loops are islands, or holes to drill).
    Faces { faces: Vec<FaceRef> },
    /// The stock's top, seen along the tool: what a facing operation covers.
    Stock,
    /// The box round the bodies, seen along the tool.
    Part,
}

/// A body face: the one with the persistent name `name` on `body`, else the piece of it nearest `at`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FaceRef {
    pub body: String,
    pub name: String,
    pub at: Vec3,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CamOperationKind {
    /// Faces the box around its boundary (profiles, faces, the stock or the part).
    Face {
        stepover: String,
        /// The tool stays inside the boundary; otherwise it cuts over it.
        #[serde(default)]
        inside: bool,
        /// How far inside or over the boundary (a length expression); left out: over by the tool's radius, inside by nothing.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        margin: Option<String>,
    },
    Contour {
        side: Side,
        climb: bool,
        stock_to_leave: String,
        /// Steepest descent into each depth pass (an angle expression; 0 plunges).
        #[serde(default = "default_ramp")]
        ramp_angle: String,
    },
    Pocket {
        stepover: String,
        climb: bool,
        stock_to_leave: String,
        #[serde(default = "default_ramp")]
        ramp_angle: String,
    },
    /// Clears the area a profile encloses by choosing each step from the measured engaged arc,
    /// not a fixed stepover. Only the parameters are saved; the path is worked out from them and
    /// the evaluated model when it is asked for.
    EngagementDriven {
        /// The engaged arc above which a step is refused (an angle expression, above 0 and at
        /// most 360 deg).
        max_arc: Expr,
        /// Shortest cut worth taking (a length expression, above 0).
        min_cut: Expr,
        /// Material deliberately left on the walls (a length expression, 0 or more).
        wall_allowance: Expr,
        /// Material deliberately left on the floor (a length expression, 0 or more).
        floor_allowance: Expr,
        /// Chord error allowed on curved boundaries (a length expression, above 0).
        tolerance: Expr,
        climb: bool,
        /// Hard bound on generated passes (a number expression, from 1 to the generator's cap).
        max_steps: Expr,
        /// Most feed any move may run at (mm/min, a number expression, above 0).
        max_feed: Expr,
        /// Steepest descent into each depth pass (an angle expression; 0 plunges).
        #[serde(default = "default_ramp_expr")]
        ramp_angle: Expr,
    },
    /// Drills at the centre of each profile.
    Drill {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        peck: Option<String>,
        #[serde(default)]
        dwell: f64,
    },
    /// V-carves the profiles with a conical bit: successive inward offsets at a depth that
    /// follows the distance to the boundary, down to a flat floor.
    VCarve {
        /// The flat floor depth (a length expression), required.
        depth_limit: Expr,
        /// Distance between the V rings (a length expression); left out: 0.2 mm.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<Expr>,
        /// Phase 2: the flat clearance tool number.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clearance_tool: Option<u32>,
        /// Phase 2: the stock the clearance tool leaves for the V bit.
        #[serde(default = "zero")]
        clearance_stock: Expr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clearance_stepover: Option<Expr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        clearance_stepdown: Option<Expr>,
        #[serde(default)]
        inlay: InlayMode,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        gap: Option<Expr>,
    },
}

fn default_ramp() -> String {
    "3 deg".into()
}

fn default_ramp_expr() -> Expr {
    "3 deg".into()
}

fn zero() -> Expr {
    "0 mm".into()
}

/// How a V-carve operation cuts its profile pair (phase 3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InlayMode {
    #[default]
    None,
    Female,
    Male,
}

impl CamOperationKind {
    pub fn label(&self) -> &'static str {
        match self {
            CamOperationKind::Face { .. } => "face",
            CamOperationKind::Contour { .. } => "contour",
            CamOperationKind::Pocket { .. } => "pocket",
            CamOperationKind::EngagementDriven { .. } => "engagement-driven",
            CamOperationKind::Drill { .. } => "drill",
            CamOperationKind::VCarve { .. } => "v-carve",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cam_disabled_operation_survives_saving_and_defaults_to_enabled() {
        let mut doc = crate::Document::default();
        doc.manufacture.setups.push(Setup {
            id: 1,
            name: "Top".into(),
            axis: world_up(),
            origin: SetupOrigin::Point { at: Vec3::ZERO },
            stock: StockDef::default(),
            post: "rs274".into(),
            operations: vec![CamOperation {
                id: 2,
                name: "Drill".into(),
                disabled: true,
                tool: 1,
                spindle_rpm: 12000.0,
                coolant: false,
                cut_feed: 500.0,
                plunge_feed: 100.0,
                clearance: None,
                retract: None,
                top: None,
                bottom: None,
                stepdown: "1 mm".into(),
                geometry: CamGeometry::Stock,
                kind: CamOperationKind::Drill { peck: None, dwell: 0.0 },
            }],
        });
        let saved = doc.to_json();
        assert!(crate::Document::from_json(&saved).unwrap().manufacture.setups[0].operations[0].disabled);
        doc.manufacture.setups[0].operations[0].disabled = false;
        let enabled = doc.to_json();
        assert!(!enabled.contains("\"disabled\""));
        assert!(!crate::Document::from_json(&enabled).unwrap().manufacture.setups[0].operations[0].disabled);
    }
}
