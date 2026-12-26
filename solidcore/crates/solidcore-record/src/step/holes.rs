//! The holes a STEP file describes (the hole records of ISO 10303-242), as plain values: what the
//! file states of each, in millimetres and radians, nothing worked out from the shape.
//! `solidcore-step`'s `holes` reads them. An [`ExportHole`] is one to write, which `write::holes`
//! there does.

use serde::{Deserialize, Serialize};

use super::protocol::Ap242Edition;

/// What the file says a hole is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoleKind {
    /// One round hole.
    Simple,
    /// A round hole with one or more wider ones at its entry.
    Counterbore,
    /// A round hole with a cone at its entry.
    Countersink,
    /// A round hole with a wider one at its entry and a cone between them.
    Counterdrill,
    /// A round hole with a flat seat at its entry.
    Spotface,
}

/// The tolerance a file gives a size, in one of the two forms the standard has for it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoleTolerance {
    /// `TOLERANCE_VALUE`: what the size may be below and above its nominal value, signed.
    Deviations {
        /// The lower one (normally negative).
        lower: f64,
        /// The upper one.
        upper: f64,
    },
    /// `LIMITS_AND_FITS`: a class such as H7, its four texts as the file gives them.
    Fit {
        /// The letters of the class (`H`).
        form: String,
        /// What the class is for (`hole`, `shaft`).
        zone: String,
        /// The number of the class (`7`).
        grade: String,
        /// The standard it is from; often empty.
        source: String,
    },
}

/// A length (mm) or an angle (radians) a file states, with its tolerance.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleSize {
    /// The nominal value.
    pub value: f64,
    /// Its tolerance; `None` when the file gives none.
    pub tolerance: Option<HoleTolerance>,
}

/// A stated length and one measured on the shape are the same to within this (mm): what files round
/// lengths to.
pub const SAME_LENGTH_MM: f64 = 1e-3;

impl HoleSize {
    /// Whether a length of `value` is this one: its nominal value, or one within its deviations.
    /// The nominal value need not lie within them (6 mm, +0.1/+0.3), and what is between the two
    /// is neither. A class of fit is not worked out.
    #[must_use]
    pub fn allows(&self, value: f64) -> bool {
        let within = |lower: f64, upper: f64| {
            (self.value + lower - SAME_LENGTH_MM..=self.value + upper + SAME_LENGTH_MM)
                .contains(&value)
        };
        within(0.0, 0.0)
            || matches!(self.tolerance, Some(HoleTolerance::Deviations { lower, upper }) if within(lower, upper))
    }
}

/// The shape of a hole's bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BottomKind {
    /// Flat.
    Flat,
    /// Flat with a round towards the wall.
    FlatWithRadius,
    /// Flat with a cone towards the wall.
    FlatWithTaper,
    /// Part of a sphere.
    Spherical,
    /// A cone, as a drill leaves it.
    Conical,
}

/// A hole's bottom, with the sizes its kind has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleBottom {
    /// Its shape.
    pub kind: BottomKind,
    /// The radius of the round, or of the sphere (mm).
    pub radius: Option<f64>,
    /// The diameter of the flat a cone ends in (mm).
    pub final_diameter: Option<f64>,
    /// The angle of that cone (radians).
    pub taper_angle: Option<f64>,
    /// The angle of the drill's tip (radians).
    pub tip_angle: Option<f64>,
    /// The radius of the drill's tip (mm).
    pub tip_radius: Option<f64>,
}

/// A wider hole at the entry of a hole: a counterbore or a spotface.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleStep {
    /// Its diameter.
    pub diameter: Option<HoleSize>,
    /// Its depth.
    pub depth: Option<HoleSize>,
    /// `spotface_radius` of a `SPOTFACE_DEFINITION`.
    pub spotface_radius: Option<HoleSize>,
}

/// How a hole narrows along its depth (`TAPER`), by an angle or by the diameter it ends in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleTaper {
    /// The angle (radians).
    pub angle: Option<f64>,
    /// The diameter at the end (mm).
    pub final_diameter: Option<f64>,
}

/// The cone of a countersink or a counterdrill.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleCone {
    /// The diameter at the entry; a counterdrill's record has none.
    pub diameter: Option<HoleSize>,
    /// `countersink_angle` or `counterdrill_angle`.
    pub angle: Option<HoleSize>,
    /// The cone's depth, which only the older form states.
    pub depth: Option<HoleSize>,
    /// How it narrows, which only the older form states.
    pub taper: Option<HoleTaper>,
}

/// Where a hole starts and which way it runs, in the part's own coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HolePlacement {
    /// The point (mm).
    pub point: [f64; 3],
    /// The z axis of its placement, a unit vector. The standard has it point into the material.
    pub axis: [f64; 3],
}

/// What is wrong with a hole's description.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HoleFindingKind {
    /// The file ties no face to the hole.
    NoFace,
    /// None of the hole's faces is on the body.
    FaceGone,
    /// A face of the hole is another hole's too.
    SharedFace,
    /// A size has no unit, or one that cannot be read: it is left out.
    NoUnit,
    /// The stated diameter is not that of the hole's cylinder.
    DiameterDiffers,
    /// Two statements of the file exclude each other.
    Contradiction,
    /// The file does not say where the hole is.
    NoPosition,
    /// No cylinder of the hole on the body is on the axis the file states.
    PositionDiffers,
    /// Something the hole's record names cannot be read: it is left out.
    NotRead,
    /// The file places the part scaled, so the stated sizes are not those of the body.
    ScaledPart,
}

/// One thing wrong with a hole's description, in words.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HoleFinding {
    /// What it is.
    pub kind: HoleFindingKind,
    /// The same, in a sentence.
    pub detail: String,
}

/// A hole as a STEP file describes it. What the file leaves out is `None`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StatedHole {
    /// The entity id of the hole on its part.
    pub id: u64,
    /// Its name in the file, or its definition's; empty when neither has one.
    pub name: String,
    /// The name of the record that defines it (`BASIC_ROUND_HOLE`), which tells the two forms
    /// the standard has for a hole apart.
    pub record: String,
    /// What it is.
    pub kind: HoleKind,
    /// The diameter of the hole itself, below any wider part.
    pub diameter: Option<HoleSize>,
    /// Its depth.
    pub depth: Option<HoleSize>,
    /// Whether it goes through.
    pub through: Option<bool>,
    /// Its bottom.
    pub bottom: Option<HoleBottom>,
    /// The wider parts of a counterbored, counterdrilled or spotfaced hole, in file order.
    pub steps: Vec<HoleStep>,
    /// The cone of a countersunk or counterdrilled hole.
    pub cone: Option<HoleCone>,
    /// How a simple hole narrows along its depth.
    pub taper: Option<HoleTaper>,
    /// Where it is.
    pub placement: Option<HolePlacement>,
    /// Its faces: the entity ids of the file's `ADVANCED_FACE`s, each once.
    pub faces: Vec<u64>,
    /// What is wrong with the description.
    pub findings: Vec<HoleFinding>,
}

impl StatedHole {
    /// Every diameter the file states for the hole and its wider parts.
    pub fn diameters(&self) -> impl Iterator<Item = &HoleSize> {
        self.diameter
            .iter()
            .chain(self.steps.iter().filter_map(|s| s.diameter.as_ref()))
    }
}

/// What a hole to write has at its entry.
#[derive(Clone, Debug, PartialEq)]
pub enum HoleEntry {
    /// Nothing: it is one round hole.
    Plain,
    /// A counterbore.
    Counterbore {
        /// Its diameter.
        diameter: HoleSize,
        /// Its depth (mm).
        depth: f64,
    },
    /// A countersink.
    Countersink {
        /// Its diameter on the face the hole starts on.
        diameter: HoleSize,
        /// The angle between its sides (radians).
        angle: f64,
    },
}

impl HoleEntry {
    /// The kind of hole it makes.
    pub fn kind(&self) -> HoleKind {
        match self {
            Self::Plain => HoleKind::Simple,
            Self::Counterbore { .. } => HoleKind::Counterbore,
            Self::Countersink { .. } => HoleKind::Countersink,
        }
    }
}

/// A hole to write to a STEP file as a hole: its lengths in millimetres, its angles in radians and
/// its place in the coordinates of its part.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportHole {
    /// Its name in the file.
    pub name: String,
    /// What it has at its entry.
    pub entry: HoleEntry,
    /// The diameter of the hole itself, below any wider part.
    pub diameter: HoleSize,
    /// Its depth, from where it starts to where its wall ends; `None` for one that goes through.
    pub depth: Option<f64>,
    /// The shape of a blind hole's bottom, where the file is to state it.
    pub bottom: Option<HoleBottom>,
    /// Where it starts, and which way it runs into the material.
    pub placement: HolePlacement,
    /// Its faces: the body's index in the part, and the face's in the body's record.
    pub faces: Vec<(usize, usize)>,
}

impl Ap242Edition {
    /// Whether a file of this edition can state a hole of `kind` on a part of a design. Edition 1
    /// can state none: its hole records (`INSTANCED_FEATURE`) may only be on the part's
    /// manufacturing planning view (its rule `machining_feature_life_cycle`), and it has no other.
    pub fn states_hole(self, kind: HoleKind) -> bool {
        match kind {
            HoleKind::Simple => self >= Self::Third,
            HoleKind::Counterbore
            | HoleKind::Countersink
            | HoleKind::Counterdrill
            | HoleKind::Spotface => self >= Self::Second,
        }
    }

    /// Whether a file of this edition can state the shape of a hole's bottom
    /// (`ROUND_HOLE_BOTTOM_CONDITION`).
    pub fn states_hole_bottom(self) -> bool {
        self >= Self::Fourth
    }
}
