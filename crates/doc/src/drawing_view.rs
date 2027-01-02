//! A drawing view's settings (W07, #5866): which way it looks, its scale and how it draws.
//! `drawing.view.snapshot` takes them whole; a saved view (W12) keeps the same fields, each one
//! optional so that a projected view can follow its parent.

use std::collections::BTreeMap;
use std::sync::Arc;

use cad_values::Plane;
use serde::{Deserialize, Deserializer, Serialize};
use solidcraft_feature_drawing::view_orientation::{match_named_view, rotated_looking};
use solidcraft_geom::drawing_view::{Invalid, NamedView, Scale, basis_looking};
use solidcraft_geom::paper::line::LineGroup;
use solidcraft_render::VisualStyle;

use crate::FeatureKind;
use crate::config::{Column, RowKey, RuleEffect, suppression_cell};
use crate::drawing::view::{kept_turn, turn_sin_cos};

/// The most of its reference parts a view shows, as a percent.
pub const MAX_REFERENCE_SHOWN_PERCENT: f64 = 100.0;

/// Occurrence paths from the design's root, each the subtree it places. Shared, so resolving a view
/// on every redraw copies none of them.
pub type OccurrencePaths = Arc<[Vec<u64>]>;

/// One body of a part a view leaves out (#22107): the occurrences that place it, from the design's
/// root (`[]` for the design's own bodies), and its definition's body name, the pair a view's shown
/// body carries. Matched by name, so a body rebuilt by its feature stays left out; a body renamed
/// since matches nothing and is drawn again.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HiddenBody {
    #[serde(default)]
    pub path: Vec<u64>,
    pub body: String,
}

/// The bodies a view leaves out, each on its own ([`HiddenBody`]). Shared, as [`OccurrencePaths`].
pub type HiddenBodies = Arc<[HiddenBody]>;

/// Which way a view looks: by name, or along any direction with an up.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum ViewDirection {
    Named(NamedView),
    Looking(Looking),
}

/// A view along `direction` with `up` toward the top of the paper, through `origin` (the world
/// origin when not given).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Looking {
    pub direction: [f64; 3],
    pub up: [f64; 3],
    #[serde(default)]
    pub origin: [f64; 3],
}

impl<'de> Deserialize<'de> for ViewDirection {
    /// One message for anything that is neither, rather than serde's "did not match any variant".
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<ViewDirection, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Either {
            Named(NamedView),
            Looking(Looking),
        }
        let message = "view is front, back, top, bottom, left, right, iso, iso_front_right, iso_front_left, iso_back_right, iso_back_left, or {direction, up, origin?}";
        Ok(match Either::deserialize(d).map_err(|_| serde::de::Error::custom(message))? {
            Either::Named(view) => ViewDirection::Named(view),
            Either::Looking(looking) => {
                // A design file holds no number larger than `MAX_REAL`: one given here was taken, and the
                // drawing then saved but did not open again.
                let numbers = [("direction", looking.direction), ("up", looking.up), ("origin", looking.origin)];
                for (name, values) in numbers {
                    if let Some((i, x)) = values.iter().enumerate().find(|(_, x)| !x.is_finite() || x.abs() > crate::format::MAX_REAL) {
                        return Err(serde::de::Error::custom(format!(
                            "`{name}[{i}]` is {x:e}, past what a design file holds ({:e} either way); a design with it would not open again",
                            crate::format::MAX_REAL
                        )));
                    }
                }
                ViewDirection::Looking(looking)
            }
        })
    }
}

impl Default for ViewDirection {
    fn default() -> Self {
        ViewDirection::Named(NamedView::Front)
    }
}

impl ViewDirection {
    /// The view's basis: a named view's exact one, or one built from the direction and up.
    pub fn basis(&self) -> Result<Plane, Invalid> {
        match *self {
            ViewDirection::Named(view) => Ok(view.basis()),
            ViewDirection::Looking(Looking { direction, up, origin }) => basis_looking(direction.into(), up.into(), origin.into()),
        }
    }

    /// `view` turned anticlockwise on paper by `degrees` (kept to 0.01° in 0..360°).
    /// Returns [`ViewDirection::Named`] at 0°, and [`ViewDirection::Looking`] with the same
    /// line of sight and rotated `up` otherwise, so views projected from it stay aligned.
    pub fn rotated(view: NamedView, degrees: f64) -> Self {
        let angle = kept_turn(degrees);
        if angle == 0.0 {
            return ViewDirection::Named(view);
        }
        let (sin, cos) = turn_sin_cos(angle);
        let (direction, up) = rotated_looking(view, sin, cos);
        ViewDirection::Looking(Looking { direction, up, origin: [0.0, 0.0, 0.0] })
    }

    /// Which [`NamedView`] this direction looks along and how far anticlockwise on paper it is
    /// turned (0 up to 360°, in steps of 0.01°), when its origin is at the world origin and its
    /// line of sight matches one of [`NamedView::ALL`].
    pub fn named_and_angle(&self) -> Option<(NamedView, f64)> {
        match *self {
            ViewDirection::Named(view) => Some((view, 0.0)),
            ViewDirection::Looking(Looking { origin, .. }) => {
                if origin.iter().any(|&c| !c.is_finite() || c.abs() > 1e-9) {
                    return None;
                }
                let basis = self.basis().ok()?;
                let (named, degrees) = match_named_view(basis.x, basis.y)?;
                Some((named, kept_turn(degrees)))
            }
        }
    }
}

/// Tangent edges, where faces meet smoothly: left out (the default) or drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TangentEdges {
    #[default]
    Hide,
    Show,
}

/// Which of the bodies its design places a view draws (#22107): every one (the default, whatever the
/// browser shows), or only those the design shows, as the browser's eyes leave them: a body's own,
/// its placements', its folders' and groups'. Its own `source`, `hide` and `hide_bodies` apply on top
/// of either.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shows {
    #[default]
    All,
    Design,
}

/// Which state of its assembly a view draws (#13048): as the design places its parts (the default),
/// or one of the design's exploded views, by its id. The design is never changed: the view draws a
/// copy. An id the design no longer has draws a placeholder, never refuses the file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Exploded {
    #[default]
    Assembled,
    View(u64),
}

/// Which configuration of the design a view draws (#13048): the design's active one, as the design
/// is now (the default), or a row of its configuration table by the row's id
/// ([`crate::config::ConfigRow`]), which a rename keeps. The design is never changed: the view draws a
/// copy. A row the design no longer has draws a placeholder, never refuses the file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ViewConfiguration {
    #[default]
    Active,
    Row(u64),
}

/// Most joints a view's position sets.
pub const MAX_POSE_JOINTS: usize = 64;
/// Most values one joint has in a position: at least as many as any joint kind has
/// ([`crate::joints::JointKind::dofs`]).
pub const MAX_JOINT_VALUES: usize = 6;
/// The largest value a position saves, either way, in radians or millimetres.
pub const MAX_POSE_VALUE: f64 = 1e9;
/// Most overlays a view draws over its own position.
pub const MAX_OVERLAYS: usize = 8;

/// One joint's values in a view's position, by the joint's id, in the units and order joints save them
/// ([`crate::joints::JointKind::dofs`]: angles in radians, distances in mm).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JointPose {
    pub joint: u64,
    pub values: Vec<f64>,
}

/// A step of one of the design's motion studies, by the study's id: a whole step, as studies count
/// them ([`crate::motion::MotionStudy::steps`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StudyStep {
    pub id: u64,
    pub step: u32,
}

impl StudyStep {
    /// Its study among `studies` and the step a view draws of it: a step past the study's end draws
    /// its last. None when the design no longer has the study.
    pub fn drawn<'a>(&self, studies: &'a [crate::motion::MotionStudy]) -> Option<(&'a crate::motion::MotionStudy, u32)> {
        studies.iter().find(|m| m.id == self.id).map(|m| (m, self.step.min(m.steps)))
    }
}

/// The position of its assembly a view draws (#13048): as the design places its parts (the
/// default), with some of its joints at values of its own, or at a step of one of its motion
/// studies. The design is never changed: the view draws a copy. A joint or study the design no
/// longer has is skipped, never refuses the file.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Pose {
    #[default]
    Designed,
    Joints(Arc<[JointPose]>),
    Study(StudyStep),
}

/// What a view shows and how. Every field has a default: the front view at the scale that fits
/// its page, visible lines only, tangent edges hidden.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ViewSettings {
    pub view: ViewDirection,
    /// None: the largest preset scale at which the view fits its page ([`Scale::fit`]). Not
    /// written when None: a snapshot refuses a null scale.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<Scale>,
    pub visual_style: VisualStyle,
    /// How reference parts draw (bill of materials type `reference`).
    pub reference_style: VisualStyle,
    /// Whether reference parts hide the model's lines behind them.
    pub reference_hides_model: bool,
    /// How far the view's boundary grows from the model's box towards the box that also holds its
    /// reference parts, each side on its own: 0 to [`MAX_REFERENCE_SHOWN_PERCENT`].
    pub reference_shown_percent: f64,
    pub tangent_edges: TangentEdges,
}

/// The settings a saved view sets itself, each on its own: one left out follows the view's parent,
/// then [`ViewSettings`]'s default ([`crate::drawing::Drawing::resolve_view`]). None is written.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ViewOverrides {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scale: Option<Scale>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visual_style: Option<VisualStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_style: Option<VisualStyle>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reference_hides_model: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tangent_edges: Option<TangentEdges>,
    /// The subtrees it draws, with `[]` for the design's own bodies: every body the design places
    /// when no view of its chain sets them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub occurrences: Option<OccurrencePaths>,
    /// The subtrees it leaves out: none when no view of its chain sets them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hide: Option<OccurrencePaths>,
    /// The bodies of its parts it leaves out, each on its own: none when no view of its chain sets
    /// them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hide_bodies: Option<HiddenBodies>,
    /// Which bodies it draws, every one or only those the design shows: every one when no view of
    /// its chain sets it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shows: Option<Shows>,
    /// Whether it leaves out the lines of the bodies whose edge lines the design hides
    /// ([`crate::Document::edgeless_bodies`]): it draws them when no view of its chain sets it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub follow_edge_lines: Option<bool>,
    /// The ISO 128 line group its lines are drawn in: its sheet's, then its drawing's, when no view
    /// of its chain sets one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub line_group: Option<LineGroup>,
    /// The state of its assembly it draws: assembled when no view of its chain sets one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exploded: Option<Exploded>,
    /// The position of its assembly it draws: the design's when no view of its chain sets one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pose: Option<Pose>,
    /// The other positions of its assembly it draws over its own, in phantom lines (#13048): none
    /// when no view of its chain sets them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub overlays: Option<Arc<[Pose]>>,
    /// The configuration of the design it draws: the active one when no view of its chain sets one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub configuration: Option<ViewConfiguration>,
    /// Whether it draws the design's modelled threads as thread symbols, as a cosmetic thread is
    /// drawn ([`crate::Document::threads_as_symbols`]), instead of the grooves cut into
    /// its bodies: the grooves when no view of its chain sets it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread_symbols: Option<bool>,
}

impl ViewOverrides {
    /// Sets nothing: every setting follows.
    pub fn is_empty(&self) -> bool {
        self == &ViewOverrides::default()
    }
}

impl crate::Document {
    /// Whether a feature of the design, as far as its history is played, cuts its thread into its body.
    pub fn has_modelled_threads(&self) -> bool {
        self.modelled_threads().any(|(_, suppressed)| !suppressed)
    }

    /// Whether a copy of the design in row `row` of its configuration table, or with its own values where that
    /// is none, can have a modelled thread ([`crate::Document::has_modelled_threads`]), read off the row's
    /// cells with nothing applied. A thread that a rule of the table can suppress counts as one: what the rule
    /// gives is only known once the row is applied or a parameter changed.
    pub fn can_have_modelled_threads(&self, row: Option<u64>) -> bool {
        let mut threads: BTreeMap<u64, bool> = self.modelled_threads().collect();
        let row = row.and_then(|row| self.configs.row(RowKey::Id(row)));
        // In the columns' order, as the row is applied: a later one wins.
        for (column, cell) in row.into_iter().flat_map(|row| self.configs.columns.iter().zip(&row.cells)) {
            let features = match column {
                Column::Suppress(feature) => vec![*feature],
                Column::SuppressFolder(folder) => self.timeline_group_contents(*folder).0,
                _ => continue,
            };
            let Ok(on) = suppression_cell(cell) else { continue };
            for feature in features {
                if let Some(suppressed) = threads.get_mut(&feature) {
                    *suppressed = on;
                }
            }
        }
        for rule in self.configs.rules.iter().filter(|rule| rule.enabled) {
            if let RuleEffect::DriveSuppression { feature, .. } = &rule.effect
                && let Some(suppressed) = threads.get_mut(feature)
            {
                *suppressed = false;
            }
        }
        threads.values().any(|suppressed| !suppressed)
    }

    /// The features that cut their thread into their body unless they are suppressed, as far as the design's
    /// history is played: each one's id, and whether it is suppressed.
    pub fn modelled_threads(&self) -> impl Iterator<Item = (u64, bool)> {
        let played = self.features.iter().take(self.marker.unwrap_or(usize::MAX));
        played
            .filter(|f| matches!(f.kind, FeatureKind::Thread { modeled: true, .. } | FeatureKind::Hole { modeled: true, .. }))
            .map(|f| (f.id, f.suppressed))
    }
}

impl ViewSettings {
    /// What reading alone can't check: the percent's range and the view's basis.
    pub fn validate(&self) -> Result<Plane, Invalid> {
        let percent = self.reference_shown_percent;
        if !(percent.is_finite() && (0.0..=MAX_REFERENCE_SHOWN_PERCENT).contains(&percent)) {
            return Err(Invalid("reference_shown_percent is a number from 0 to 100"));
        }
        self.view.basis()
    }
}

#[cfg(test)]
#[path = "drawing_view_tests.rs"]
mod tests;
